//! HLS metadata only. Use a client with redirects disabled and no default auth headers.
//! Signed URLs must never be included in diagnostics.
use std::{
    collections::VecDeque,
    io::Read,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, anyhow, ensure};
use reqwest::{blocking::Client, header::CONTENT_TYPE};
use url::Url;

const MAX_TEXT: u64 = 256 * 1024;
const MAX_HEADS: usize = 16;

pub struct Playlist {
    media: Url,
    recent: VecDeque<Url>,
    unchanged: u8,
}

impl Playlist {
    pub fn open(
        http: &Client,
        login: &str,
        token: &str,
        signature: &str,
        bytes: &mut u64,
    ) -> Result<Self> {
        ensure!(
            (1..=25).contains(&login.len())
                && login
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || c == b'_'),
            "Некорректный канал Twitch"
        );
        ensure!(
            !token.is_empty() && !signature.is_empty(),
            "Нет разрешения на просмотр"
        );
        let mut master = Url::parse(&format!(
            "https://usher.ttvnw.net/api/channel/hls/{login}.m3u8"
        ))?;
        master
            .query_pairs_mut()
            .append_pair("sig", signature)
            .append_pair("token", token)
            .append_pair("allow_audio_only", "true");
        let text = manifest(http, &master, bytes)?;
        Ok(Self {
            media: variant(&master, &text)?,
            recent: VecDeque::new(),
            unchanged: 0,
        })
    }

    pub fn poll(&mut self, http: &Client, bytes: &mut u64) -> Result<()> {
        let text = manifest(http, &self.media, bytes)?;
        let segments = self.fresh_segments(&text)?;
        if segments.is_empty() {
            self.unchanged = self.unchanged.saturating_add(1);
            ensure!(self.unchanged < 3, "Плейлист эфира перестал обновляться");
            return Ok(());
        }
        self.unchanged = 0;
        let deadline = Instant::now() + Duration::from_secs(10);
        for url in segments {
            // A media segment is never passed to manifest(), even after an HTTP error.
            let remaining = deadline.saturating_duration_since(Instant::now());
            ensure!(!remaining.is_zero(), "Истекло время проверки эфира");
            let response = http
                .head(url.clone())
                .timeout(remaining)
                .send()
                .map_err(|_| anyhow!("Не удалось проверить заголовки эфира"))?;
            ensure!(
                response.status().is_success(),
                "Заголовки эфира недоступны (HTTP {})",
                response.status().as_u16()
            );
            self.recent.push_back(url);
            if self.recent.len() > 4 * MAX_HEADS {
                self.recent.pop_front();
            }
        }
        Ok(())
    }

    fn fresh_segments(&self, text: &str) -> Result<VecDeque<Url>> {
        let mut fresh = VecDeque::new();
        let mut pending = false;
        let mut found = false;
        for line in text.lines().map(str::trim) {
            ensure!(line != "#EXT-X-ENDLIST", "Эфир завершён");
            if line.starts_with("#EXTINF:") {
                pending = true;
            } else if pending && !line.is_empty() && !line.starts_with('#') {
                pending = false;
                let segment = resolve(&self.media, line)?;
                found = true;
                if fresh.contains(&segment) {
                    continue;
                }
                if fresh.len() == MAX_HEADS {
                    fresh.pop_front();
                }
                fresh.push_back(segment);
            }
        }
        ensure!(found, "В плейлисте нет активных сегментов");
        fresh.retain(|url| !self.recent.contains(url));
        Ok(fresh)
    }
}

fn resolve(base: &Url, line: &str) -> Result<Url> {
    let url = base.join(line).context("Некорректная ссылка в плейлисте")?;
    ensure!(
        url.scheme() == "https"
            && url.port().is_none()
            && url.username().is_empty()
            && url.password().is_none()
            && url
                .host_str()
                .is_some_and(|h| h.ends_with(".ttvnw.net") || h.ends_with(".hls.live-video.net")),
        "Неизвестный сервер трансляции"
    );
    Ok(url)
}

// Only a URI explicitly introduced by EXT-X-STREAM-INF can be a child playlist.
fn variant(base: &Url, text: &str) -> Result<Url> {
    let mut best = None;
    let mut rank = None;
    for line in text.lines().map(str::trim) {
        if let Some(info) = line.strip_prefix("#EXT-X-STREAM-INF:") {
            let bandwidth = info
                .split(',')
                .find_map(|v| v.trim().strip_prefix("BANDWIDTH=")?.parse::<u64>().ok())
                .unwrap_or(u64::MAX);
            rank = Some((!info.contains("audio_only"), bandwidth));
        } else if let Some(score) = rank.take()
            && !line.is_empty()
            && !line.starts_with('#')
        {
            let url = resolve(base, line)?;
            let path = url.path().to_ascii_lowercase();
            // Twitch also uses opaque, signed /playlist/ paths without an extension.
            let signed = path.contains("/playlist/")
                && path
                    .rsplit('/')
                    .next()
                    .is_some_and(|p| !p.is_empty() && !p.contains('.'));
            if !path.ends_with(".m3u8") && !signed {
                continue;
            }
            if best.as_ref().is_none_or(|(current, _)| score < *current) {
                best = Some((score, url));
            }
        }
    }
    best.map(|(_, url)| url)
        .context("Нет доступных вариантов плейлиста")
}

fn manifest(http: &Client, url: &Url, bytes: &mut u64) -> Result<String> {
    let response = http
        .get(url.clone())
        .send()
        .map_err(|_| anyhow!("Не удалось загрузить плейлист Twitch"))?;
    ensure!(
        response.status().is_success(),
        "Плейлист недоступен (HTTP {})",
        response.status().as_u16()
    );
    if let Some(kind) = response.headers().get(CONTENT_TYPE) {
        let mime = kind
            .to_str()
            .unwrap_or_default()
            .split(';')
            .next()
            .unwrap_or_default()
            .trim()
            .to_ascii_lowercase();
        ensure!(
            matches!(
                mime.as_str(),
                "application/vnd.apple.mpegurl"
                    | "application/x-mpegurl"
                    | "application/mpegurl"
                    | "audio/mpegurl"
                    | "audio/x-mpegurl"
                    | "text/plain"
            ),
            "Сервер вернул другой тип файла вместо плейлиста"
        );
    }
    let mut data = Vec::new();
    let result = response.take(MAX_TEXT + 1).read_to_end(&mut data);
    *bytes += data.len() as u64;
    result.map_err(|_| anyhow!("Не удалось прочитать плейлист"))?;
    ensure!(data.len() as u64 <= MAX_TEXT, "Слишком большой плейлист");
    let text = String::from_utf8(data).map_err(|_| anyhow!("Некорректный текст плейлиста"))?;
    ensure!(
        text.lines().next() == Some("#EXTM3U"),
        "Некорректный заголовок HLS"
    );
    Ok(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base() -> Url {
        Url::parse("https://video-weaver.test.hls.ttvnw.net/v1/playlist/meta.m3u8").unwrap()
    }

    #[test]
    fn picks_audio_or_smallest_playlist_only() {
        let text = "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=900\nhigh.m3u8\n#EXT-X-STREAM-INF:BANDWIDTH=200\nlow.m3u8?sig=q";
        assert_eq!(
            variant(&base(), text).unwrap(),
            base().join("low.m3u8?sig=q").unwrap()
        );
        let audio = format!(
            "{text}\n#EXT-X-STREAM-INF:BANDWIDTH=300,VIDEO=\"audio_only\"\n/v1/playlist/signed?x=y"
        );
        assert_eq!(
            variant(&base(), &audio).unwrap().path(),
            "/v1/playlist/signed"
        );
        for bad in [
            "#EXTINF:2,\nchunk.m3u8",
            "#EXT-X-STREAM-INF:BANDWIDTH=1\nfile.ts",
            "#EXT-X-STREAM-INF:BANDWIDTH=1\n/v1/segment/signed",
            "#EXT-X-STREAM-INF:BANDWIDTH=1\n#EXTINF:2,\nchunk.m3u8",
        ] {
            assert!(variant(&base(), bad).is_err());
        }
    }

    #[test]
    fn rejects_foreign_hosts_and_insecure_or_credentialed_urls() {
        for bad in [
            "http://stream.ttvnw.net/file",
            "//evil-ttvnw.net/path",
            "https://a.ttvnw.net.evil.example/file",
            "https://name@cdn.ttvnw.net/",
            "https://cdn.ttvnw.net:9999/",
            "file:///secret",
        ] {
            assert!(resolve(&base(), bad).is_err());
        }
    }

    #[test]
    fn limits_new_segments_and_skips_duplicates() {
        let mut playlist = Playlist {
            media: base(),
            recent: VecDeque::new(),
            unchanged: 0,
        };
        let mut text = String::from("#EXTM3U\n");
        for i in 0..20 {
            text.push_str(&format!("#EXTINF:2,\n{i}.ts\n"));
        }
        text.push_str("#EXTINF:2,\n19.ts\n");
        let segments = playlist.fresh_segments(&text).unwrap();
        assert_eq!(segments.len(), MAX_HEADS);
        assert!(segments.front().unwrap().path().ends_with("/4.ts"));
        playlist.recent = segments;
        assert!(playlist.fresh_segments(&text).unwrap().is_empty());
        assert!(
            playlist
                .fresh_segments("#EXTM3U\n#EXTINF:2,\n19.ts")
                .unwrap()
                .is_empty()
        );
        assert!(
            playlist
                .fresh_segments(&format!("{text}#EXT-X-ENDLIST"))
                .is_err()
        );
        assert!(
            playlist
                .fresh_segments("#EXTM3U\n#EXTINF:2,\n//bad.example/chunk")
                .is_err()
        );
    }
}
