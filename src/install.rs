//! Replace the running macOS bundle or its verified, non-translocated copy.
use std::{
    env,
    ffi::{CString, c_char},
    fs::{self, File, OpenOptions},
    io::{self, Read},
    os::unix::{
        ffi::OsStrExt,
        fs::{DirBuilderExt, MetadataExt, OpenOptionsExt},
    },
    path::{Component, Path, PathBuf},
    process::{Command, Stdio},
};

use anyhow::{Context, Result, ensure};
use ring::rand::{SecureRandom, SystemRandom};
use semver::Version;

const VERSION: &str = env!("CARGO_PKG_VERSION");
const EXECUTABLE: &str = "Contents/MacOS/drops";
const TRANSLOCATION_HELP: &str = "macOS запустила временную копию Drops. Закройте её, оставьте одну копию Drops.app в «Программах» и откройте её оттуда через Finder.";

fn bundle(exe: &Path) -> Result<&Path> {
    let app = exe.ancestors().nth(3).filter(|p| {
        p.extension().is_some_and(|e| e.eq_ignore_ascii_case("app")) && exe.ends_with(EXECUTABLE)
    });
    app.context("Автоустановка доступна при запуске из Drops.app. Для командной строки обновите программу вручную.")
}

fn translocated(exe: &Path) -> bool {
    exe.components()
        .any(|c| c.as_os_str() == "AppTranslocation")
}

fn candidates() -> Result<[PathBuf; 2]> {
    let home = env::home_dir().context("Не найдена домашняя папка")?;
    Ok([
        PathBuf::from("/Applications/Drops.app"),
        home.join("Applications/Drops.app"),
    ])
}

// A missing directory is fine. Never follow a link, including a dangling one
// in the other location, or silently skip a path we cannot inspect.
fn unique_copy(paths: [PathBuf; 2]) -> Result<PathBuf> {
    let mut found = None;
    'candidate: for app in paths {
        ensure!(app.is_absolute(), "Нужен полный путь к Drops");
        let mut path = PathBuf::new();
        for part in app.components() {
            ensure!(
                matches!(part, Component::RootDir | Component::Normal(_)),
                "Недопустимый путь к Drops"
            );
            path.push(part);
            match path.symlink_metadata() {
                Ok(meta) => ensure!(meta.is_dir(), "Путь к Drops должен быть без ссылок"),
                Err(e) if e.kind() == io::ErrorKind::NotFound => continue 'candidate,
                Err(e) => return Err(e.into()),
            }
        }
        ensure!(found.is_none(), "Обнаружены две копии Drops");
        found = Some(app);
    }
    found.context("В «Программах» нет Drops.app")
}

fn check_contents(app: &Path) -> Result<()> {
    let mut dirs = vec![app.to_path_buf()];
    while let Some(dir) = dirs.pop() {
        for entry in fs::read_dir(dir)? {
            let entry = entry?;
            let kind = entry.file_type()?;
            if kind.is_dir() {
                dirs.push(entry.path());
            } else {
                ensure!(
                    kind.is_file(),
                    "Внутри Drops.app найдена ссылка или специальный файл"
                );
            }
        }
    }
    Ok(())
}

fn translocated_copy(
    exe: &Path,
    paths: [PathBuf; 2],
    check: impl FnOnce(&Path, &str) -> Result<()>,
) -> Result<(PathBuf, String)> {
    let target = unique_copy(paths)?;
    let original = identity(&target)?;
    check_contents(&target)?;
    check(&target, VERSION)?;
    ensure!(
        crate::updates::sha256(&target.join(EXECUTABLE))? == crate::updates::sha256(exe)?,
        "Установленная копия Drops отличается от запущенной"
    );
    ensure!(identity(&target)? == original, "Папка Drops изменилась");
    Ok((target, original))
}

fn installation() -> Result<(PathBuf, String)> {
    let exe = env::current_exe()?;
    let app = bundle(&exe)?;
    if translocated(&exe) {
        return candidates()
            .and_then(|paths| translocated_copy(&exe, paths, verify))
            .context(TRANSLOCATION_HELP);
    }
    let original = identity(app)?;
    verify(app, VERSION).context("Не удалось проверить установленную копию Drops")?;
    Ok((app.to_path_buf(), original))
}

pub fn preflight() -> Result<()> {
    installation().map(|_| ())
}

fn identity(dir: &Path) -> Result<String> {
    let meta = dir.symlink_metadata()?;
    ensure!(
        meta.is_dir(),
        "Ожидалась папка приложения без символьных ссылок"
    );
    Ok(format!("{}:{}", meta.dev(), meta.ino()))
}

fn verify(app: &Path, version: &str) -> Result<()> {
    for (key, expected) in [
        ("CFBundleIdentifier", "local.drops.desktop"),
        ("CFBundleVersion", version),
        ("CFBundleExecutable", "drops"),
    ] {
        let out = Command::new("/usr/bin/plutil")
            .args(["-extract", key, "raw", "-o", "-"])
            .arg(app.join("Contents/Info.plist"))
            .output()?;
        ensure!(
            out.status.success() && String::from_utf8_lossy(&out.stdout).trim_end() == expected,
            "Неверное поле {key} в приложении"
        );
    }
    let signed = Command::new("/usr/bin/codesign")
        .args([
            "--verify",
            "--strict",
            "--all-architectures",
            "-R=identifier \"local.drops.desktop\"",
        ])
        .arg(app)
        .output()?;
    ensure!(
        signed.status.success(),
        "macOS не подтвердила подпись Drops"
    );
    Ok(())
}

// Apple's mach-o/fat.h stores the architecture table in big-endian order.
// Check the two CPU types here, then codesign verifies every slice in verify().
fn universal_macho(mut input: impl Read) -> io::Result<bool> {
    let mut header = [0; 8];
    input.read_exact(&mut header)?;
    let width = match u32::from_be_bytes(header[..4].try_into().unwrap()) {
        0xcafe_babe => 20, // fat_arch
        0xcafe_babf => 32, // fat_arch_64
        _ => return Ok(false),
    };
    let count = u32::from_be_bytes(header[4..].try_into().unwrap());
    if !(2..=32).contains(&count) {
        return Ok(false);
    }
    let (mut intel, mut arm) = (false, false);
    for _ in 0..count {
        let mut entry = [0; 32];
        input.read_exact(&mut entry[..width])?;
        match u32::from_be_bytes(entry[..4].try_into().unwrap()) {
            0x0100_0007 => intel = true, // CPU_TYPE_X86_64
            0x0100_000c => arm = true,   // CPU_TYPE_ARM64
            _ => {}
        }
    }
    Ok(intel && arm)
}

// The workflow packages exactly these four files. Stream their contents to
// fixed new paths, so no ZIP entry (even a symlink) gets to choose a destination.
fn unpack(work: &Path, app: &Path) -> Result<()> {
    for (path, limit) in [
        ("Contents/Info.plist", 1),
        ("Contents/_CodeSignature/CodeResources", 2),
        ("Contents/Resources/Drops.icns", 8),
        (EXECUTABLE, 128),
    ] {
        let target = app.join(path);
        fs::create_dir_all(target.parent().unwrap())?;
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(if path == EXECUTABLE { 0o755 } else { 0o644 })
            .open(&target)?;
        let mut child = Command::new("/usr/bin/unzip")
            .current_dir(work)
            .env_clear()
            .args(["-p", "release.zip", &format!("Drops.app/{path}")])
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .stdout(Stdio::piped())
            .spawn()?;
        let max = limit * 1024 * 1024;
        let bytes = io::copy(&mut child.stdout.take().unwrap().take(max + 1), &mut file);
        if !matches!(bytes, Ok(n) if n > 0 && n <= max) {
            let _ = child.kill();
        }
        let result = child.wait()?;
        ensure!(
            result.success() && (1..=max).contains(&bytes?),
            "Повреждён файл {path}"
        );
        file.sync_all()?;
    }
    ensure!(
        universal_macho(File::open(app.join(EXECUTABLE))?)
            .context("Не удалось прочитать архитектуры приложения")?,
        "Обновление не поддерживает обе архитектуры Mac"
    );
    Ok(())
}

/// The user has already allowed Drops, and this version comes from its release.
/// With the mark of a download macOS would block every update until the user
/// allows it in System Settings again.
fn release_from_quarantine(app: &Path) {
    // If this fails, macOS only asks once more.
    let _ = Command::new("/usr/bin/xattr")
        .args(["-dr", "com.apple.quarantine"])
        .arg(app)
        .output();
}

pub struct Prepared {
    target: PathBuf,
    original: String,
    staging: PathBuf,
    staging_id: String,
    cleanup: bool,
}

impl Drop for Prepared {
    fn drop(&mut self) {
        if self.cleanup && identity(&self.staging).is_ok_and(|id| id == self.staging_id) {
            let _ = fs::remove_dir_all(&self.staging);
        }
    }
}

pub fn prepare(archive: &Path, version: &str, sha256: &str) -> Result<Prepared> {
    let version = version.strip_prefix('v').unwrap_or(version);
    let release = Version::parse(version).context("Неверный номер версии")?;
    ensure!(
        release.pre.is_empty() && release.build.is_empty() && release > Version::parse(VERSION)?,
        "Для установки нужна более новая стабильная версия"
    );
    let (target, original) = installation()?;
    let mut nonce = [0; 16];
    SystemRandom::new()
        .fill(&mut nonce)
        .ok()
        .context("Не удалось создать временное имя")?;
    let staging = target
        .parent()
        .context("Нет папки приложения")?
        .join(format!(".drops-update-{:032x}", u128::from_ne_bytes(nonce)));
    fs::DirBuilder::new().mode(0o700).create(&staging).context(
        "Нет прав на установку рядом с приложением. Перенесите Drops в доступную для записи папку.",
    )?;
    let update = Prepared {
        target,
        original,
        staging_id: identity(&staging)?,
        staging,
        cleanup: true,
    };

    // Hash and unpack the same private copy, leaving the downloaded ZIP intact.
    const NOFOLLOW: i32 = 0x100; // Darwin O_NOFOLLOW
    const MAX: u64 = 100 * 1024 * 1024;
    let mut source = File::options()
        .read(true)
        .custom_flags(NOFOLLOW)
        .open(archive)?;
    ensure!(source.metadata()?.is_file(), "Ожидался обычный ZIP-файл");
    let zip = update.staging.join("release.zip");
    let bytes = io::copy(
        &mut source.by_ref().take(MAX + 1),
        &mut File::create_new(&zip)?,
    )?;
    ensure!(
        bytes <= MAX
            && crate::updates::sha256(&zip)?
                .eq_ignore_ascii_case(sha256.strip_prefix("sha256:").unwrap_or(sha256)),
        "Контрольная сумма ZIP изменилась. Скачайте обновление заново."
    );
    let app = update.staging.join("Drops.app");
    unpack(&update.staging, &app).context("Не удалось распаковать обновление")?;
    verify(&app, version).context("Не удалось проверить обновление")?;
    release_from_quarantine(&app);
    fs::remove_file(zip)?;
    Ok(update)
}

fn swap(a: &Path, b: &Path) -> Result<()> {
    unsafe extern "C" {
        fn renamex_np(a: *const c_char, b: *const c_char, flags: u32) -> i32;
    }
    const RENAME_SWAP: u32 = 2;
    let a = CString::new(a.as_os_str().as_bytes())?;
    let b = CString::new(b.as_os_str().as_bytes())?;
    // SAFETY: Both absolute paths are NUL-terminated and live throughout the call.
    if unsafe { renamex_np(a.as_ptr(), b.as_ptr(), RENAME_SWAP) } != 0 {
        return Err(io::Error::last_os_error()).context("macOS не разрешила заменить приложение");
    }
    Ok(())
}

impl Prepared {
    pub fn install(mut self) -> Result<()> {
        let app = self.staging.join("Drops.app");
        // Unpacking took place off-thread. Recheck both locations before the
        // swap in case another copy or a link appeared during that time.
        if translocated(&env::current_exe()?) {
            let current = candidates()
                .and_then(unique_copy)
                .context(TRANSLOCATION_HELP)?;
            ensure!(current == self.target, TRANSLOCATION_HELP);
            check_contents(&current).context(TRANSLOCATION_HELP)?;
        }
        ensure!(
            identity(&self.target)? == self.original && identity(&self.staging)? == self.staging_id,
            "Папка приложения изменилась во время обновления"
        );
        let replacement = identity(&app)?;
        swap(&self.target, &app)?;
        // From this point staging contains the only backup of the running app.
        self.cleanup = false;
        let helper = Command::new("/bin/sh")
            .env_clear()
            .args([
                "-c",
                include_str!("../scripts/install-macos.sh"),
                "drops-relaunch",
            ])
            .arg(std::process::id().to_string())
            .arg(&self.target)
            .arg(&self.staging)
            .arg(replacement)
            .arg(&self.original)
            .arg(&self.staging_id)
            .current_dir("/")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
        if let Err(error) = helper {
            swap(&self.target, &app)
                .with_context(|| format!("Предыдущая версия сохранена в {}", app.display()))?;
            self.cleanup = true;
            return Err(error)
                .context("Не удалось запланировать перезапуск. Возвращена прежняя версия.");
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "GitHub Actions supplies a freshly packaged universal ZIP"]
    fn packaged_update_is_installable() -> Result<()> {
        let work = PathBuf::from(env::var_os("DROPS_VERIFY").context("Нет папки проверки")?);
        let work = work.canonicalize()?;
        let app = work.join("Drops.app");
        ensure!(!app.exists(), "Папка проверки должна быть пустой");
        unpack(&work, &app)?;
        verify(&app, VERSION)?;
        // Exercise the actual codesign and digest checks on two independent
        // copies of the signed release, without touching /Applications.
        let running = work.join("AppTranslocation/id/d/Drops.app");
        unpack(&work, &running)?;
        let (target, _) = translocated_copy(
            &running.join(EXECUTABLE),
            [app.clone(), work.join("other/Drops.app")],
            verify,
        )?;
        assert_eq!(target, app);
        Ok(())
    }

    #[test]
    fn both_macho_table_formats_require_intel_and_apple_silicon() {
        for (magic, width) in [(0xcafe_babe_u32, 20), (0xcafe_babf, 32)] {
            let mut table = vec![0; 8 + 2 * width];
            table[..4].copy_from_slice(&magic.to_be_bytes());
            table[4..8].copy_from_slice(&2_u32.to_be_bytes());
            table[8..12].copy_from_slice(&0x0100_0007_u32.to_be_bytes());
            table[8 + width..12 + width].copy_from_slice(&0x0100_000c_u32.to_be_bytes());
            assert!(universal_macho(&table[..]).unwrap());
            assert!(universal_macho(&table[..table.len() - 1]).is_err());
            table[8..12].copy_from_slice(&0x0100_000c_u32.to_be_bytes());
            assert!(!universal_macho(&table[..]).unwrap());
        }
        assert!(!universal_macho(&[0; 8][..]).unwrap());
    }

    #[test]
    fn only_replace_the_running_bundle_even_when_renamed() {
        let app = Path::new("/Users/me/Apps/My Drops.app");
        assert_eq!(bundle(&app.join(EXECUTABLE)).unwrap(), app);
        assert!(!translocated(&app.join(EXECUTABLE)));
        assert!(!translocated(Path::new(
            "/tmp/AppTranslocation-copy/Drops.app"
        )));
        assert!(translocated(Path::new(
            "/private/var/folders/user/AppTranslocation/id/d/Drops.app/Contents/MacOS/drops"
        )));
        for path in [
            "/target/release/drops",
            "/tmp/Drops.app/Contents/MacOS/other",
            "/tmp/NotAnApp/Contents/MacOS/drops",
        ] {
            assert!(bundle(Path::new(path)).is_err());
        }
    }

    fn fake_installation(test: impl FnOnce(&Path, [PathBuf; 2]) -> Result<()>) -> Result<()> {
        // Parallel tests can see the same timestamp on macOS.
        use std::sync::atomic::{AtomicUsize, Ordering};
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let root = env::temp_dir().canonicalize()?.join(format!(
            "drops-install-{}-{}-{}",
            std::process::id(),
            chrono::Utc::now().timestamp_nanos_opt().unwrap(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::DirBuilder::new().mode(0o700).create(&root)?;
        let exe = root
            .join("AppTranslocation/id/d/Drops.app")
            .join(EXECUTABLE);
        fs::create_dir_all(exe.parent().unwrap())?;
        fs::write(&exe, b"running")?;
        let paths = [
            root.join("Applications/Drops.app"),
            root.join("Users/me/Applications/Drops.app"),
        ];
        let result = test(&exe, paths);
        fs::remove_dir_all(root)?;
        result
    }

    #[test]
    fn a_checked_update_is_not_marked_as_a_download() -> Result<()> {
        fake_installation(|exe, _| {
            let app = bundle(exe)?;
            let xattr = |args: &[&str]| Command::new("/usr/bin/xattr").args(args).arg(app).output();
            let marked = || -> Result<bool> {
                let names = xattr(&["-r"])?.stdout;
                Ok(String::from_utf8(names)?.contains("com.apple.quarantine"))
            };
            xattr(&["-wr", "com.apple.quarantine", "0081;00000000;Drops;"])?;
            assert!(marked()?);
            release_from_quarantine(app);
            assert!(!marked()?);
            // Usually there is nothing to remove.
            release_from_quarantine(app);
            assert_eq!(fs::read(exe)?, b"running");
            Ok(())
        })
    }

    #[test]
    fn translocation_requires_one_verified_identical_installation() -> Result<()> {
        fake_installation(|exe, paths| {
            let resolve = || {
                translocated_copy(exe, paths.clone(), |_, version| {
                    assert_eq!(version, VERSION);
                    Ok(())
                })
            };
            assert!(resolve().is_err());
            for app in &paths {
                let installed = app.join(EXECUTABLE);
                fs::create_dir_all(installed.parent().unwrap())?;
                fs::write(&installed, b"different")?;
                assert!(resolve().is_err());
                fs::copy(exe, &installed)?;
                assert!(
                    translocated_copy(exe, paths.clone(), |_, _| {
                        anyhow::bail!("Invalid signature")
                    })
                    .is_err()
                );
                assert_eq!(resolve()?, (app.clone(), identity(app)?));
                fs::remove_dir_all(app)?;
            }
            for app in &paths {
                let installed = app.join(EXECUTABLE);
                fs::create_dir_all(installed.parent().unwrap())?;
                fs::copy(exe, installed)?;
            }
            assert!(resolve().is_err());
            Ok(())
        })
    }

    #[test]
    fn translocation_rejects_links_even_in_the_other_location() -> Result<()> {
        use std::os::unix::fs::symlink;

        fake_installation(|exe, paths| {
            let resolve = || translocated_copy(exe, paths.clone(), |_, _| Ok(()));
            let installed = paths[0].join(EXECUTABLE);
            fs::create_dir_all(installed.parent().unwrap())?;
            symlink(exe, &installed)?;
            assert!(resolve().is_err());
            fs::remove_file(&installed)?;
            fs::copy(exe, installed)?;
            let apps = paths[1].parent().unwrap();
            fs::create_dir_all(apps.parent().unwrap())?;
            symlink("missing", apps)?;
            assert!(resolve().is_err());
            fs::remove_file(apps)?;
            fs::create_dir(apps)?;
            symlink(bundle(exe)?, &paths[1])?;
            assert!(resolve().is_err());
            fs::remove_dir_all(&paths[0])?;
            assert!(resolve().is_err());
            Ok(())
        })
    }
}
