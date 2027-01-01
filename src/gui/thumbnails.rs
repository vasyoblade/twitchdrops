use std::{
    collections::HashMap,
    io::{Cursor, Read},
    sync::mpsc::{self, Receiver, TryRecvError},
    time::{Duration, Instant},
};

use eframe::egui::{ColorImage, Context, Image, Rect, TextureHandle, TextureOptions, Ui};
use image::{ImageFormat, ImageReader, Limits};
use reqwest::blocking::Client;
use url::Url;

const MAX_DOWNLOADS: usize = 3;
const MAX_BYTES: u64 = 2 * 1024 * 1024;
const MAX_ENTRIES: usize = 64;
const RETRY_AFTER: Duration = Duration::from_secs(120);
const SIDE: u32 = 256;
type Reply = (u64, Option<ColorImage>);

#[derive(Default)]
pub(super) struct Thumbnails {
    cache: HashMap<String, (Option<TextureHandle>, Instant)>,
    loading: HashMap<String, Receiver<Reply>>,
    pending: Vec<String>,
    pub(super) bytes: u64,
}

impl Thumbnails {
    /// Shared by the active stream and the visible rows of the channel picker.
    pub(super) fn avatar(&mut self, ui: &Ui, rect: Rect, url: Option<&str>) {
        if !ui.is_rect_visible(rect) {
            return;
        }
        let radius = rect.width() / 2.;
        if let Some(url) = url.filter(|url| cdn_url(url).is_some())
            && let Some(texture) = self.get(url)
        {
            Image::from_texture(&texture)
                .corner_radius(radius)
                .paint_at(ui, rect);
        } else {
            ui.painter()
                .circle_filled(rect.center(), radius, super::BORDER);
            super::Icon::User.paint(ui.painter(), rect.center(), radius * 1.22, super::LILAC);
        }
    }

    pub(super) fn get(&mut self, url: &str) -> Option<TextureHandle> {
        if let Some((texture, touched)) = self.cache.get_mut(url) {
            if texture.is_some() {
                *touched = Instant::now();
                return texture.clone();
            }
            if touched.elapsed() < RETRY_AFTER {
                return None;
            }
        }
        // Only queue what we can start this frame. Scrolling won't build a backlog.
        if self.loading.len() + self.pending.len() < MAX_DOWNLOADS
            && !self.loading.contains_key(url)
            && !self.pending.iter().any(|queued| queued == url)
            && url.len() <= 4096
        {
            self.pending.push(url.to_owned());
        }
        None
    }

    /// Box art of a game. The search returns a tiny copy, and the size is part of the address.
    pub(super) fn cover(&mut self, url: Option<&str>, large: bool) -> Option<TextureHandle> {
        let url = url?;
        if large {
            let full = url.replace("-54x72.", "-188x250.");
            return self.get(&full).or_else(|| self.get(url));
        }
        self.get(url)
    }

    pub(super) fn poll(&mut self, ctx: &Context, http: &Client) {
        self.loading.retain(|url, rx| {
            let (size, image) = match rx.try_recv() {
                Ok(reply) => reply,
                Err(TryRecvError::Empty) => return true,
                Err(TryRecvError::Disconnected) => (0, None),
            };
            self.bytes = self.bytes.saturating_add(size);
            let texture =
                image.map(|img| ctx.load_texture("twitch-thumbnail", img, TextureOptions::LINEAR));
            self.cache.insert(url.clone(), (texture, Instant::now()));
            if self.cache.len() > MAX_ENTRIES
                && let Some((oldest, _)) = self.cache.iter().min_by_key(|(_, (_, t))| *t)
            {
                self.cache.remove(&oldest.clone());
            }
            ctx.request_repaint();
            false
        });
        for url in self.pending.drain(..) {
            let (tx, rx) = mpsc::channel();
            self.loading.insert(url.clone(), rx);
            let http = http.clone();
            let ctx = ctx.clone();
            std::thread::spawn(move || {
                let mut bytes = Vec::new();
                let image = load(&http, &url, &mut bytes);
                if tx.send((bytes.len() as u64, image)).is_ok() {
                    ctx.request_repaint();
                }
            });
        }
    }
}

fn cdn_url(value: &str) -> Option<Url> {
    let url = Url::parse(value).ok()?;
    (url.scheme() == "https"
        && url.host_str() == Some("static-cdn.jtvnw.net")
        && url.port().is_none()
        && url.username().is_empty()
        && url.password().is_none())
    .then_some(url)
}

fn load(http: &Client, url: &str, bytes: &mut Vec<u8>) -> Option<ColorImage> {
    let response = http
        .get(cdn_url(url)?)
        .header(reqwest::header::ACCEPT, "image/png, image/jpeg")
        .send()
        .ok()?;
    if !response.status().is_success() || response.content_length().is_some_and(|n| n > MAX_BYTES) {
        return None;
    }
    response.take(MAX_BYTES + 1).read_to_end(bytes).ok()?;
    if bytes.len() as u64 > MAX_BYTES {
        return None;
    }
    decode(bytes)
}

fn decode(bytes: &[u8]) -> Option<ColorImage> {
    let mut reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    if !matches!(reader.format(), Some(ImageFormat::Png | ImageFormat::Jpeg)) {
        return None;
    }
    let mut limits = Limits::default();
    limits.max_image_width = Some(2048);
    limits.max_image_height = Some(2048);
    limits.max_alloc = Some(32 * 1024 * 1024);
    reader.limits(limits);
    let mut image = reader.decode().ok()?;
    if image.width().max(image.height()) > SIDE {
        image = image.thumbnail(SIDE, SIDE);
    }
    let rgba = image.into_rgba8();
    Some(ColorImage::from_rgba_unmultiplied(
        [rgba.width() as usize, rgba.height() as usize],
        rgba.as_raw(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_only_https_on_the_twitch_image_host() {
        assert!(cdn_url("https://static-cdn.jtvnw.net/a.png").is_some());
        for url in [
            "http://static-cdn.jtvnw.net/a.png",
            "https://static-cdn.jtvnw.net.example.org/a.png",
            "https://static-cdn.jtvnw.net:444/a.png",
            "https://user@static-cdn.jtvnw.net/a.png",
            "https://static-cdn.jtvnw.net@example.org/a.png",
        ] {
            assert!(cdn_url(url).is_none());
        }
    }

    #[test]
    fn bounds_and_deduplicates_visible_requests() {
        let mut cache = Thumbnails::default();
        cache.cache.insert("failed".into(), (None, Instant::now()));
        for url in ["failed", "a", "a", "b", "c", "d"] {
            assert!(cache.get(url).is_none());
        }
        assert_eq!(cache.pending, ["a", "b", "c"]);
    }

    #[test]
    fn decodes_by_content_and_preserves_aspect_ratio() {
        for format in [ImageFormat::Png, ImageFormat::Jpeg] {
            let mut buf = Cursor::new(Vec::new());
            image::DynamicImage::new_rgb8(512, 128)
                .write_to(&mut buf, format)
                .unwrap();
            assert_eq!(decode(buf.get_ref()).unwrap().size, [256, 64]);
        }
        assert!(decode(b"<html>error</html>").is_none());
        let mut buf = Cursor::new(Vec::new());
        image::DynamicImage::new_rgb8(2049, 1)
            .write_to(&mut buf, ImageFormat::Png)
            .unwrap();
        assert!(decode(buf.get_ref()).is_none());
    }
}
