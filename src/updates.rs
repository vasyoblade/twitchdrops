//! Anonymous GitHub Releases client. No Twitch cookies, SSH keys or Git installation.
use std::{
    env,
    fs::{self, File},
    io::{Read, Write},
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
#[cfg(unix)]
use std::{fs::DirBuilder, os::unix::fs::DirBuilderExt};

use anyhow::{Context, Result, bail, ensure};
use reqwest::{StatusCode, blocking::Client, redirect::Policy};
use ring::digest::{self, SHA256};
use semver::Version;
use serde::Deserialize;
use url::Url;

const REPO: &str = "vasyoblade/twitchdrops";
const PLATFORM: &str = if cfg!(windows) { "Windows" } else { "macOS" };
const ASSET: &str = if cfg!(windows) {
    "Drops.exe"
} else {
    "Drops-macOS-universal.zip"
};
const EXTENSION: &str = if cfg!(windows) { "exe" } else { "zip" };
const MAX_BYTES: u64 = 100 * 1024 * 1024;

#[derive(Clone, Debug)]
pub struct Release {
    pub version: Version,
    pub bytes: u64,
    digest: String,
}

#[cfg(test)]
impl Release {
    pub fn sample() -> Self {
        Self {
            version: Version::new(9, 10, 11),
            bytes: 13_800_000,
            digest: "a".repeat(64),
        }
    }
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
        .user_agent(format!("Drops-{PLATFORM}/{}", env!("CARGO_PKG_VERSION")))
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
        .find(|asset| asset.name == ASSET && asset.state == "uploaded")
        .with_context(|| format!("В релизе пока нет приложения для {PLATFORM}"))?;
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

#[cfg(windows)]
fn download_dir() -> Result<PathBuf> {
    let local = match env::var_os("LOCALAPPDATA").filter(|path| !path.is_empty()) {
        Some(path) => PathBuf::from(path),
        None => env::home_dir()
            .context("Нет домашней папки")?
            .join("AppData")
            .join("Local"),
    };
    ensure!(local.is_absolute(), "Неверный путь LOCALAPPDATA");
    let dir = local.join("drops").join("updates");
    fs::create_dir_all(&dir).context("Не удалось создать папку обновлений")?;
    Ok(dir)
}

#[cfg(not(windows))]
fn download_dir() -> Result<PathBuf> {
    Ok(env::home_dir()
        .context("Нет домашней папки")?
        .join("Downloads"))
}

struct Staging(PathBuf);

impl Staging {
    fn new(dir: &Path) -> Result<Self> {
        let stamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
        let path = dir.join(format!(".drops-{}-{stamp}", std::process::id()));
        #[cfg(unix)]
        let created = DirBuilder::new().mode(0o700).create(&path);
        #[cfg(not(unix))]
        let created = fs::create_dir(&path);
        created.with_context(|| format!("Нет доступа к папке «{}»", dir.display()))?;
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

fn save_download(file: &Path, downloads: &Path, release: &Release) -> Result<Archive> {
    let sha256 = sha256(file)?;
    ensure!(
        sha256 == release.digest,
        "Контрольная сумма SHA-256 не совпала. Обновление отклонено."
    );
    // Publish atomically on the same volume without replacing existing downloads.
    for i in 0..100 {
        let suffix = if i == 0 {
            String::new()
        } else {
            format!(" ({i})")
        };
        let target = downloads.join(format!(
            "Drops-{}-{PLATFORM}{suffix}.{EXTENSION}",
            release.version
        ));
        match fs::hard_link(file, &target) {
            Ok(()) => {
                return Ok(Archive {
                    path: target,
                    sha256,
                });
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e).context("Не удалось сохранить файл обновления"),
        }
    }
    bail!("В папке слишком много копий этого обновления")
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
    ensure!(received == size, "Обновление загружено не полностью");
    Ok(())
}

pub fn download(release: &Release, progress: impl FnMut(u64)) -> Result<Archive> {
    ensure!(
        release.version > Version::parse(env!("CARGO_PKG_VERSION"))?,
        "Версия уже установлена"
    );
    let downloads = download_dir()?;
    let dir = Staging::new(&downloads)?;
    let path = dir.0.join(ASSET);
    // Construct the URL from a validated version and the fixed repository.
    let url = format!(
        "https://github.com/{REPO}/releases/download/v{}/{ASSET}",
        release.version
    );
    let response = client()?
        .get(url)
        .send()
        .map_err(|e| e.without_url())
        .context("Не удалось скачать обновление")?;
    ensure!(
        response.status() == StatusCode::OK && github_asset(response.url()),
        "GitHub не вернул файл обновления"
    );
    ensure!(
        response
            .content_length()
            .is_none_or(|length| length == release.bytes),
        "Размер файла изменился. Проверьте обновления заново."
    );
    let mut file = File::create_new(&path)?;
    receive(response, &mut file, release.bytes, progress)?;
    file.sync_all()?;
    drop(file);
    save_download(&path, &downloads, release)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn release(tag: &str) -> Published {
        let asset = |name: &str, size, hash: &str| Asset {
            name: name.into(),
            size,
            state: "uploaded".into(),
            digest: Some(format!("sha256:{}", hash.repeat(64))),
        };
        Published {
            tag_name: tag.into(),
            draft: false,
            prerelease: false,
            assets: vec![
                asset("Drops-macOS-universal.zip", 100, "A"),
                asset("Drops.exe", 200, "B"),
            ],
        }
    }

    #[test]
    fn stable_newer_release_selects_the_platform_asset() {
        let local = Version::new(0, 2, 9);
        for tag in ["v0.2.8", "v0.2.9", "v0.3.0-beta.1", "v0.3.0+build"] {
            assert!(newer(release(tag), &local).unwrap().is_none());
        }
        let mut draft = release("v0.3.0");
        draft.draft = true;
        assert!(newer(draft, &local).unwrap().is_none());
        let mut prerelease = release("v0.3.0");
        prerelease.prerelease = true;
        assert!(newer(prerelease, &local).unwrap().is_none());
        let selected = newer(release("v0.2.10"), &local).unwrap().unwrap();
        assert_eq!(selected.version, Version::new(0, 2, 10));
        let (size, hash) = if cfg!(windows) {
            (200, "b")
        } else {
            (100, "a")
        };
        assert_eq!(selected.bytes, size);
        assert_eq!(selected.digest, hash.repeat(64));
    }

    #[test]
    fn invalid_platform_asset_never_falls_back_to_another_platform() {
        let rejected = |modify: fn(&mut Asset)| {
            let mut invalid = release("v0.3.0");
            let asset = invalid.assets.iter_mut().find(|a| a.name == ASSET).unwrap();
            modify(asset);
            assert!(newer(invalid, &Version::new(0, 2, 9)).is_err());
        };
        rejected(|a| a.name.push_str(".bak"));
        rejected(|a| a.state = "starter".into());
        rejected(|a| a.size = 0);
        rejected(|a| a.size = MAX_BYTES + 1);
        rejected(|a| a.digest = None);
        rejected(|a| a.digest = Some("sha256:1234".into()));
        rejected(|a| a.digest = Some(format!("sha256:{}", "x".repeat(64))));
        rejected(|a| a.digest = Some(format!("sha512:{}", "0".repeat(64))));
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
    fn only_verified_files_are_saved_and_existing_downloads_are_preserved() -> Result<()> {
        let dir = Staging::new(&env::temp_dir())?;
        let staging = Staging::new(&dir.0)?;
        let file = staging.0.join(ASSET);
        let release = Release {
            version: Version::new(1, 2, 3),
            bytes: 3,
            digest: "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad".into(),
        };
        let (first, second) = if cfg!(windows) {
            ("Drops-1.2.3-Windows.exe", "Drops-1.2.3-Windows (1).exe")
        } else {
            ("Drops-1.2.3-macOS.zip", "Drops-1.2.3-macOS (1).zip")
        };
        let existing = dir.0.join(first);
        fs::write(&file, b"bad")?;
        assert!(save_download(&file, &dir.0, &release).is_err());
        assert!(!existing.exists());
        fs::write(&existing, b"old")?;
        fs::write(&file, b"abc")?;
        let saved = save_download(&file, &dir.0, &release)?;
        drop(staging);
        assert_eq!(fs::read(existing)?, b"old");
        assert_eq!(saved.path, dir.0.join(second));
        assert_eq!(saved.sha256, release.digest);
        assert_eq!(sha256(&saved.path)?, release.digest);
        Ok(())
    }
}
