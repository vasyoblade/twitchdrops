//! The release workflow mirrors each published ZIP into an isolated tag.
//! Read just that tag over SSH, never a working tree or the Twitch client.
use std::{
    env,
    fs::{self, DirBuilder, File},
    io::Read,
    os::unix::fs::DirBuilderExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use anyhow::{Context, Result, bail, ensure};
use ring::digest::{self, SHA256};
use semver::Version;

const ORIGIN: &str = "git@github-second:vasyoblade/twitchdrops.git";
const PREFIX: &str = "refs/tags/macos/v";
const ZIP: &str = "Drops-macOS-universal.zip";
const MAX_BYTES: u64 = 100 * 1024 * 1024;
const SSH: &str = "/usr/bin/ssh -oBatchMode=yes -oStrictHostKeyChecking=yes -oConnectTimeout=12 -oServerAliveInterval=10 -oServerAliveCountMax=2";

#[derive(Clone, Debug)]
pub struct Release {
    pub version: Version,
    pub bytes: u64,
    commit: String,
}

pub struct Archive {
    pub path: PathBuf,
    pub sha256: String,
}

fn git(dir: &Path) -> Command {
    let mut cmd = Command::new("/usr/bin/git");
    // Keep the user's SSH config and agent, without inheriting a workspace,
    // Git URL rewrites, hooks, askpass prompts or interactive credentials.
    for (key, _) in env::vars_os() {
        if key.as_encoded_bytes().starts_with(b"GIT_") {
            cmd.env_remove(key);
        }
    }
    cmd.current_dir(dir)
        .stdin(Stdio::null())
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_SSH_COMMAND", SSH)
        .env("GIT_SSH_VARIANT", "ssh")
        .args([
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "fetch.fsckObjects=true",
        ]);
    cmd
}

fn read_git(dir: &Path, args: &[&str]) -> Result<String> {
    let output = git(dir)
        .args(args)
        .output()
        .context("Не удалось запустить системный Git")?;
    ensure!(
        output.status.success(),
        "Ошибка Git. Проверьте подключение, доступ к репозиторию и SSH-профиль github-second."
    );
    Ok(String::from_utf8(output.stdout)?)
}

fn newest(refs: &str) -> Option<Release> {
    refs.lines()
        .filter_map(|line| {
            let (commit, tag) = line.split_once('\t')?;
            let (version, bytes) = tag.strip_prefix(PREFIX)?.split_once('/')?;
            let version = Version::parse(version).ok()?;
            let bytes = bytes.parse::<u64>().ok()?;
            if !version.pre.is_empty()
                || !version.build.is_empty()
                || !(1..=MAX_BYTES).contains(&bytes)
                || commit.len() != 40
                || !commit.bytes().all(|b| b.is_ascii_hexdigit())
            {
                return None;
            }
            Some(Release {
                version,
                bytes,
                commit: commit.to_owned(),
            })
        })
        .max_by(|a, b| a.version.cmp(&b.version))
}

pub fn check() -> Result<Option<Release>> {
    let refs = read_git(
        Path::new("/"),
        &[
            "ls-remote",
            "--refs",
            "--tags",
            ORIGIN,
            &format!("{PREFIX}*/*"),
        ],
    )?;
    let local = Version::parse(env!("CARGO_PKG_VERSION"))?;
    Ok(newest(&refs).filter(|r| r.version > local))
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

// Use a dedicated pack for this one shallow fetch. Its on-disk byte count
// tracks network progress, including Git compression and framing overhead.
fn fetch(repo: &Path, release: &Release, mut progress: impl FnMut(u64)) -> Result<()> {
    let tag = format!("{PREFIX}{}/{}", release.version, release.bytes);
    let mut child = git(repo)
        .args([
            "-c",
            "fetch.unpackLimit=1",
            "fetch",
            "--quiet",
            "--no-tags",
            "--no-auto-maintenance",
            "--depth=1",
            ORIGIN,
            &tag,
        ])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    let started = Instant::now();
    let mut previous = 0;
    loop {
        if let Some(status) = child.try_wait()? {
            ensure!(
                status.success(),
                "Не удалось скачать обновление через github-second."
            );
            progress(release.bytes);
            return Ok(());
        }
        let bytes = fs::read_dir(repo.join("objects/pack"))
            .into_iter()
            .flatten()
            .filter_map(|file| file.ok()?.metadata().ok().map(|m| m.len()))
            .max()
            .unwrap_or(0);
        if bytes > MAX_BYTES + 1024 * 1024 || started.elapsed() > Duration::from_secs(300) {
            let _ = child.kill();
            let _ = child.wait();
            bail!("Скачивание остановлено. Превышен лимит времени или размера обновления.");
        }
        if bytes > previous {
            previous = bytes;
            progress(bytes.min(release.bytes - 1));
        }
        std::thread::sleep(Duration::from_millis(120));
    }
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
    let repo = &dir.0;
    read_git(repo, &["init", "--bare", "--quiet", "--template="])?;
    fetch(repo, release, progress)?;
    let commit = read_git(repo, &["rev-parse", "--verify", "FETCH_HEAD^{commit}"])?;
    ensure!(
        commit.trim() == release.commit,
        "Релиз изменился. Проверьте обновления ещё раз."
    );

    // Never check out, run scripts or trust paths from the fetched tree.
    let blob = format!("FETCH_HEAD:{ZIP}");
    let hash_file = format!("{blob}.sha256");
    let size = |object: &str| -> Result<u64> {
        Ok(read_git(repo, &["cat-file", "-s", object])?
            .trim()
            .parse()?)
    };
    let length = size(&blob)?;
    ensure!(
        length == release.bytes && size(&hash_file)? <= 256,
        "Неверный размер файлов обновления"
    );
    let checksum = read_git(repo, &["cat-file", "blob", &hash_file])?;
    let path = repo.join(ZIP);
    let result = git(repo)
        .args(["cat-file", "blob", &blob])
        .stdout(File::create_new(&path)?)
        .stderr(Stdio::null())
        .status()?;
    ensure!(
        result.success() && path.metadata()?.len() == length,
        "Архив загружен не полностью"
    );
    let sha256 = sha256(&path)?;
    ensure!(
        checksum.trim_end() == format!("{sha256}  {ZIP}"),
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
    fn only_complete_macos_releases_in_numeric_order() {
        let commit = "1".repeat(40);
        let tags = format!(
            "{commit}\t{PREFIX}0.2.9/123\n{commit}\t{PREFIX}0.2.10/456\n{commit}\t{PREFIX}0.3.0-beta.1/321\n{commit}\trefs/tags/v1.0.0\nbad\t{PREFIX}2.0.0/555\n{commit}\t{PREFIX}3.0.0/0"
        );
        assert_eq!(newest(&tags).unwrap().version, Version::new(0, 2, 10));
        assert!(newest("").is_none());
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
