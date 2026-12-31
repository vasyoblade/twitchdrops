//! Anonymous GitHub Releases client. No Twitch cookies, SSH keys or Git installation.
use std::{
    env,
    fs::{self, DirBuilder, File},
    io::{Read, Write},
    os::unix::fs::DirBuilderExt,
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use anyhow::{Context, Result, bail, ensure};
use reqwest::{StatusCode, blocking::Client, redirect::Policy};
use ring::digest::{self, SHA256};
use semver::Version;
use serde::Deserialize;
use url::Url;

const REPO: &str = "vasyoblade/twitchdrops";
const ZIP: &str = "Drops-macOS-universal.zip";
const MAX_BYTES: u64 = 100 * 1024 * 1024;

#[derive(Clone, Debug)]
pub struct Release {
    pub version: Version,
    pub bytes: u64,
    digest: String,
}

pub struct Archive {
    pub path: PathBuf,
    pub sha256: String,
}

#[derive(Deserialize)]
struct Published {
    tag_name: String,
    draft: bool,
    prerelease: bool,
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    size: u64,
    state: String,
    digest: Option<String>,
}

fn github_asset(url: &Url) -> bool {
    url.scheme() == "https"
        && url.port_or_known_default() == Some(443)
        && url.username().is_empty()
        && url.password().is_none()
        && matches!(
            url.host_str(),
            Some(
                "github.com"
                    | "release-assets.githubusercontent.com"
                    | "objects.githubusercontent.com"
                    | "github-releases.githubusercontent.com"
            )
        )
}

fn client() -> Result<Client> {
    Ok(Client::builder()
        .user_agent(concat!("Drops-macOS/", env!("CARGO_PKG_VERSION")))
        .https_only(true)
        .connect_timeout(Duration::from_secs(12))
        .timeout(Duration::from_secs(300))
        .redirect(Policy::custom(|attempt| {
            if attempt.previous().len() < 4 && github_asset(attempt.url()) {
                attempt.follow()
            } else {
                attempt.stop()
            }
        }))
        .build()?)
}

fn newer(release: Published, local: &Version) -> Result<Option<Release>> {
    if release.draft || release.prerelease {
        return Ok(None);
    }
    let tag = release
        .tag_name
        .strip_prefix('v')
        .context("Неверный тег релиза")?;
    let version = Version::parse(tag)?;
    if !version.pre.is_empty() || !version.build.is_empty() || &version <= local {
        return Ok(None);
    }
    let asset = release
        .assets
        .into_iter()
        .find(|asset| asset.name == ZIP && asset.state == "uploaded")
        .context("В релизе пока нет приложения для macOS")?;
    ensure!(
        (1..=MAX_BYTES).contains(&asset.size),
        "Неверный размер обновления"
    );
    let digest = asset
        .digest
        .as_deref()
        .and_then(|s| s.strip_prefix("sha256:"))
        .filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        .context("GitHub не передал SHA-256 для файла обновления")?;
    Ok(Some(Release {
        version,
        bytes: asset.size,
        digest: digest.to_ascii_lowercase(),
    }))
}

pub fn check() -> Result<Option<Release>> {
    let response = client()?
        .get(format!(
            "https://api.github.com/repos/{REPO}/releases/latest"
        ))
        .header("Accept", "application/vnd.github+json")
        .timeout(Duration::from_secs(20))
        .send()
        .context("Не удалось связаться с GitHub")?;
    match response.status() {
        StatusCode::OK => (),
        StatusCode::NOT_FOUND => bail!("Релиз недоступен. Проверьте, что репозиторий открыт."),
        StatusCode::FORBIDDEN | StatusCode::TOO_MANY_REQUESTS => {
            bail!("GitHub ограничил частоту проверок. Попробуйте позже.")
        }
        code => bail!("Не удалось проверить обновления (HTTP {code})."),
    }
    let release = serde_json::from_reader(response.take(1024 * 1024))
        .context("Не удалось прочитать данные релиза")?;
    newer(release, &Version::parse(env!("CARGO_PKG_VERSION"))?)
}

struct Staging(PathBuf);

impl Staging {
    fn new(dir: &Path) -> Result<Self> {
        let stamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
        let path = dir.join(format!(".drops-{}-{stamp}", std::process::id()));
        DirBuilder::new()
            .mode(0o700)
            .create(&path)
            .context("Нет доступа к папке «Загрузки»")?;
        Ok(Self(path))
    }
}

impl Drop for Staging {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

pub fn sha256(path: &Path) -> Result<String> {
    let mut file = File::open(path)?;
    let mut context = digest::Context::new(&SHA256);
    let mut buffer = [0; 64 * 1024];
    loop {
        let n = file.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        context.update(&buffer[..n]);
    }
    Ok(context
        .finish()
        .as_ref()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect())
}

fn save_zip(file: &Path, downloads: &Path, version: &Version) -> Result<PathBuf> {
    // Publish atomically on the same volume without replacing existing downloads.
    for i in 0..100 {
        let suffix = if i == 0 {
            String::new()
        } else {
            format!(" ({i})")
        };
        let target = downloads.join(format!("Drops-{version}-macOS{suffix}.zip"));
        match fs::hard_link(file, &target) {
            Ok(()) => return Ok(target),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e).context("Не удалось сохранить ZIP в «Загрузки»"),
        }
    }
    bail!("В «Загрузках» слишком много копий этого обновления")
}

fn receive(
    mut input: impl Read,
    mut output: impl Write,
    size: u64,
    mut progress: impl FnMut(u64),
) -> Result<()> {
    let mut received = 0;
    let mut buffer = [0; 64 * 1024];
    let mut last_percent = 0;
    loop {
        let n = input.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        received += n as u64;
        ensure!(
            received <= size,
            "Размер загрузки превышает указанный в релизе"
        );
        output.write_all(&buffer[..n])?;
        let percent = received * 100 / size;
        if percent > last_percent {
            progress(received);
            last_percent = percent;
        }
    }
    ensure!(received == size, "Архив загружен не полностью");
    Ok(())
}

pub fn download(release: &Release, progress: impl FnMut(u64)) -> Result<Archive> {
    ensure!(
        release.version > Version::parse(env!("CARGO_PKG_VERSION"))?,
        "Версия уже установлена"
    );
    let downloads = env::home_dir()
        .context("Нет домашней папки")?
        .join("Downloads");
    let dir = Staging::new(&downloads)?;
    let path = dir.0.join(ZIP);
    // Construct the URL from a validated version and the fixed repository.
    let url = format!(
        "https://github.com/{REPO}/releases/download/v{}/{ZIP}",
        release.version
    );
    let response = client()?
        .get(url)
        .send()
        .map_err(|e| e.without_url())
        .context("Не удалось скачать обновление")?;
    ensure!(
        response.status() == StatusCode::OK && github_asset(response.url()),
        "GitHub не вернул ZIP обновления"
    );
    ensure!(
        response
            .content_length()
            .is_none_or(|length| length == release.bytes),
        "Размер ZIP изменился. Проверьте обновления заново."
    );
    let mut file = File::create_new(&path)?;
    receive(response, &mut file, release.bytes, progress)?;
    file.sync_all()?;
    drop(file);
    let sha256 = sha256(&path)?;
    ensure!(
        sha256 == release.digest,
        "Контрольная сумма SHA-256 не совпала. Обновление отклонено."
    );
    Ok(Archive {
        path: save_zip(&path, &downloads, &release.version)?,
        sha256,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_complete_stable_newer_mac_releases() {
        let release = |tag: &str| Published {
            tag_name: tag.into(),
            draft: false,
            prerelease: false,
            assets: vec![Asset {
                name: ZIP.into(),
                size: 100,
                state: "uploaded".into(),
                digest: Some(format!("sha256:{}", "1".repeat(64))),
            }],
        };
        let local = Version::new(0, 2, 9);
        for tag in ["v0.2.8", "v0.2.9", "v0.3.0-beta.1"] {
            assert!(newer(release(tag), &local).unwrap().is_none());
        }
        assert_eq!(
            newer(release("v0.2.10"), &local).unwrap().unwrap().version,
            Version::new(0, 2, 10)
        );
        let mut invalid = release("v0.3.0");
        invalid.assets[0].digest = None;
        assert!(newer(invalid, &local).is_err());
    }

    #[test]
    fn download_is_bounded_and_progress_uses_received_bytes() {
        let mut output = Vec::new();
        let mut progress = vec![];
        receive(&b"hello"[..], &mut output, 5, |n| progress.push(n)).unwrap();
        assert_eq!(progress, [5]);
        assert_eq!(output, b"hello");
        assert!(receive(&b"partial"[..], std::io::sink(), 50, |_| {}).is_err());
        assert!(receive(&b"too much"[..], std::io::sink(), 2, |_| {}).is_err());
        for url in [
            "http://github.com",
            "https://github.com.example.org",
            "https://github.com@evil.invalid",
        ] {
            assert!(!github_asset(&Url::parse(url).unwrap()));
        }
        assert!(github_asset(
            &Url::parse("https://release-assets.githubusercontent.com/abc").unwrap()
        ));
    }

    #[test]
    fn existing_download_is_never_replaced() -> Result<()> {
        let dir = Staging::new(&env::temp_dir())?;
        let file = dir.0.join("source");
        fs::write(&file, b"abc")?;
        let version = Version::new(1, 2, 3);
        let existing = dir.0.join("Drops-1.2.3-macOS.zip");
        fs::write(&existing, b"old")?;
        let zip = save_zip(&file, &dir.0, &version)?;
        assert_eq!(fs::read(existing)?, b"old");
        assert_eq!(
            sha256(&zip)?,
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        Ok(())
    }
}
