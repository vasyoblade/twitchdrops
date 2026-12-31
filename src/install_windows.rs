//! Update the running portable EXE, including when the user has renamed it.
//! No shell, elevated permissions or external installer are required.
use std::{
    env,
    ffi::c_void,
    fs::{self, File},
    io::{self, Read, Seek, SeekFrom},
    os::windows::{ffi::OsStrExt, fs::MetadataExt},
    path::{Path, PathBuf},
    process::Command,
};

use anyhow::{Context, Result, ensure};
use ring::rand::{SecureRandom, SystemRandom};
use semver::Version;

use crate::updates::sha256;

const HANDOFF: &str = "DROPS_UPDATE_HANDOFF";
const PREVIOUS: &str = "previous.bak";
const CANDIDATE: &str = "Drops.exe";
const REPARSE_POINT: u32 = 0x400;

#[link(name = "kernel32")]
unsafe extern "system" {
    fn MoveFileW(source: *const u16, dest: *const u16) -> i32;
    fn OpenProcess(access: u32, inherit: i32, pid: u32) -> *mut c_void;
    fn WaitForSingleObject(handle: *mut c_void, millis: u32) -> u32;
    fn CloseHandle(handle: *mut c_void) -> i32;
}

// Unlike std::fs::rename, MoveFileW never replaces an existing destination.
fn move_new(from: &Path, to: &Path) -> io::Result<()> {
    let wide = |path: &Path| {
        path.as_os_str()
            .encode_wide()
            .chain([0])
            .collect::<Vec<_>>()
    };
    let (from, to) = (wide(from), wide(to));
    // SAFETY: both NUL-terminated buffers are alive throughout the call.
    if unsafe { MoveFileW(from.as_ptr(), to.as_ptr()) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

fn regular(path: &Path) -> Result<()> {
    let meta = path.symlink_metadata()?;
    ensure!(
        meta.is_file() && meta.file_attributes() & REPARSE_POINT == 0,
        "Ожидался обычный файл Drops"
    );
    Ok(())
}

fn target() -> Result<PathBuf> {
    let exe = env::current_exe()?;
    regular(&exe)?;
    ensure!(
        exe.is_absolute()
            && exe
                .extension()
                .is_some_and(|s| s.eq_ignore_ascii_case("exe")),
        "Запустите установленный Drops.exe"
    );
    Ok(exe)
}

struct Staging {
    path: PathBuf,
    id: String,
}

impl Staging {
    fn new(exe: &Path) -> Result<Self> {
        let mut nonce = [0; 16];
        SystemRandom::new()
            .fill(&mut nonce)
            .ok()
            .context("Не удалось подготовить обновление")?;
        let id = format!("{:032x}", u128::from_le_bytes(nonce));
        let path = exe.with_file_name(format!(".drops-update-{id}"));
        fs::create_dir(&path).context(
            "Нет прав на запись рядом с Drops.exe. Установите Drops заново через установщик.",
        )?;
        Ok(Self { path, id })
    }
}

impl Drop for Staging {
    fn drop(&mut self) {
        // Never remove the old executable as part of error cleanup.
        if self
            .path
            .symlink_metadata()
            .is_ok_and(|m| m.is_dir() && m.file_attributes() & REPARSE_POINT == 0)
        {
            let _ = fs::remove_file(self.path.join(CANDIDATE));
            let _ = fs::remove_dir(&self.path);
        }
    }
}

pub fn preflight() -> Result<()> {
    Staging::new(&target()?)?;
    Ok(())
}

fn verify_candidate(path: &Path, expected: &str) -> Result<()> {
    regular(path)?;
    let mut file = File::open(path)?;
    ensure!(
        (128..=100 * 1024 * 1024).contains(&file.metadata()?.len()),
        "Неверный размер Drops.exe"
    );
    ensure!(
        sha256(path)? == expected,
        "Контрольная сумма Drops.exe изменилась"
    );
    let mut header = [0u8; 64];
    file.read_exact(&mut header)?;
    let offset = u32::from_le_bytes(header[60..64].try_into().unwrap());
    file.seek(SeekFrom::Start(offset.into()))?;
    let mut pe = [0u8; 94];
    file.read_exact(&mut pe)?;
    ensure!(
        &header[..2] == b"MZ"
            && &pe[..6] == b"PE\0\0\x64\x86"
            && pe[24..26] == 0x20bu16.to_le_bytes()
            && pe[92..94] == 2u16.to_le_bytes(),
        "Ожидалось приложение Drops для Windows x64"
    );
    Ok(())
}

pub struct Prepared {
    exe: PathBuf,
    old_hash: String,
    stage: Staging,
    new_hash: String,
    download: PathBuf,
}

pub fn prepare(download: &Path, version: &str, digest: &str) -> Result<Prepared> {
    let version = Version::parse(version)?;
    ensure!(
        version.pre.is_empty()
            && version.build.is_empty()
            && version > Version::parse(env!("CARGO_PKG_VERSION"))?,
        "Для установки нужна более новая стабильная версия"
    );
    let exe = target()?;
    let stage = Staging::new(&exe)?;
    let candidate = stage.path.join(CANDIDATE);
    regular(download)?;
    fs::copy(download, &candidate).context("Не удалось подготовить новый Drops.exe")?;
    verify_candidate(&candidate, digest)?;
    Ok(Prepared {
        old_hash: sha256(&exe)?,
        exe,
        stage,
        new_hash: digest.into(),
        download: download.into(),
    })
}

impl Prepared {
    pub fn install(self) -> Result<()> {
        self.replace(|cmd| cmd.spawn().map(|_| ()))
    }

    fn replace(self, launch: impl FnOnce(&mut Command) -> io::Result<()>) -> Result<()> {
        let candidate = self.stage.path.join(CANDIDATE);
        let backup = self.stage.path.join(PREVIOUS);
        ensure!(
            target()? == self.exe && sha256(&self.exe)? == self.old_hash,
            "Установленный Drops.exe изменился"
        );
        verify_candidate(&candidate, &self.new_hash)?;

        // Windows can rename a running image but cannot delete it until exit.
        move_new(&self.exe, &backup).context("Windows не разрешила заменить Drops.exe")?;
        let restore = || {
            move_new(&backup, &self.exe)
                .with_context(|| format!("Предыдущая версия сохранена в {}", backup.display()))
        };
        if let Err(err) = move_new(&candidate, &self.exe) {
            restore()?;
            return Err(err)
                .context("Не удалось установить обновление. Возвращена предыдущая версия");
        }
        let mut cmd = Command::new(&self.exe);
        cmd.env(
            HANDOFF,
            format!("{}:{}:{}", std::process::id(), self.stage.id, self.old_hash),
        );
        if let Err(err) = launch(&mut cmd) {
            move_new(&self.exe, &candidate)
                .with_context(|| format!("Предыдущая версия сохранена в {}", backup.display()))?;
            restore()?;
            return Err(err)
                .context("Не удалось запустить обновление. Возвращена предыдущая версия");
        }
        if sha256(&self.download).is_ok_and(|s| s == self.new_hash) {
            let _ = fs::remove_file(self.download);
        }
        Ok(())
    }
}

// Wait before opening the profile lock. The handoff never supplies a path.
pub fn finish_restart() {
    let Ok(marker) = env::var(HANDOFF) else {
        return;
    };
    let Some((pid, rest)) = marker.split_once(':') else {
        return;
    };
    let Some((id, hash)) = rest.split_once(':') else {
        return;
    };
    let Ok(pid) = pid.parse::<u32>() else { return };
    if pid == 0
        || pid == std::process::id()
        || id.len() != 32
        || !id.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return;
    }
    let Ok(exe) = target() else { return };
    let stage = exe.with_file_name(format!(".drops-update-{id}"));
    let backup = stage.join(PREVIOUS);
    if !stage
        .symlink_metadata()
        .is_ok_and(|m| m.is_dir() && m.file_attributes() & REPARSE_POINT == 0)
        || regular(&backup).is_err()
        || !sha256(&backup).is_ok_and(|s| s == hash)
    {
        return;
    }
    const SYNCHRONIZE: u32 = 0x0010_0000;
    // SAFETY: only wait on a handle we own and close it exactly once.
    unsafe {
        let handle = OpenProcess(SYNCHRONIZE, 0, pid);
        if !handle.is_null() {
            let status = WaitForSingleObject(handle, 15_000);
            CloseHandle(handle);
            if status != 0 {
                return;
            }
        }
    }
    if sha256(&backup).is_ok_and(|s| s == hash) {
        let _ = fs::remove_file(backup);
        let _ = fs::remove_dir(stage);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        process::Stdio,
        thread,
        time::{Duration, Instant},
    };

    #[test]
    fn rejects_old_versions_and_bad_executables() -> Result<()> {
        let dir = Staging::new(&env::temp_dir().join("test.exe"))?;
        let bad = dir.path.join(CANDIDATE);
        fs::write(&bad, [0u8; 512])?;
        assert!(verify_candidate(&bad, &sha256(&bad)?).is_err());
        assert!(verify_candidate(&bad, "not a digest").is_err());
        for version in ["0.0.1", env!("CARGO_PKG_VERSION"), "999.0.0-beta.1"] {
            assert!(prepare(&bad, version, "").is_err());
        }
        Ok(())
    }

    #[test]
    fn destination_is_never_overwritten() -> Result<()> {
        let dir = Staging::new(&env::temp_dir().join("test.exe"))?;
        let one = dir.path.join(CANDIDATE);
        let two = dir.path.join("existing.txt");
        fs::write(&one, b"new")?;
        fs::write(&two, b"old")?;
        assert!(move_new(&one, &two).is_err());
        assert_eq!(fs::read(&two)?, b"old");
        fs::remove_file(two)?;
        Ok(())
    }

    // Only run inside a private copy of the test process, never on the real app.
    #[test]
    #[ignore = "Invoked by the Windows update integration test"]
    fn replace_test_copy() -> Result<()> {
        let root = PathBuf::from(env::var_os("DROPS_TEST_ROOT").context("Missing test directory")?);
        let exe = target()?;
        // GetModuleFileNameW and the temporary folder may spell the same
        // path differently (verbatim prefix, short directory names).
        let expected = root.join("Drops CI app.exe");
        assert_eq!(exe.canonicalize()?, expected.canonicalize()?);
        let download = root.join("update.exe");
        let hash = sha256(&download)?;
        let original = sha256(&exe)?;
        let make = || prepare(&download, "999.0.0", &hash);
        // A failed launch must put the working binary back before retrying.
        let mut attempted = false;
        let rejected = make()?.replace(|_| {
            attempted = true;
            Err(io::Error::other("test launch failure"))
        });
        ensure!(
            attempted && rejected.is_err(),
            "Rollback was not exercised: {rejected:?}"
        );
        assert_eq!(sha256(&exe)?, original);
        make()?.replace(|cmd| {
            cmd.arg("--version")
                .stdin(Stdio::null())
                .stdout(File::create(root.join("restarted.txt"))?)
                .spawn()
                .map(|_| ())
        })
    }

    #[test]
    #[ignore = "GitHub Actions supplies the packaged Drops.exe"]
    fn update_running_exe_and_restart() -> Result<()> {
        let release =
            PathBuf::from(env::var_os("DROPS_VERIFY_EXE").context("Missing packaged EXE")?);
        let dir = Staging::new(&env::temp_dir().canonicalize()?.join("test.exe"))?;
        let exe = dir.path.join("Drops CI app.exe");
        fs::copy(env::current_exe()?, &exe)?;
        fs::copy(&release, dir.path.join("update.exe"))?;
        let child = Command::new(&exe)
            .env("DROPS_TEST_ROOT", &dir.path)
            .args([
                "--ignored",
                "--exact",
                "install::tests::replace_test_copy",
                "--nocapture",
            ])
            .status()?;
        ensure!(child.success(), "Update process failed");
        assert_eq!(sha256(&exe)?, sha256(&release)?);
        let start = Instant::now();
        let output = dir.path.join("restarted.txt");
        loop {
            let clean = fs::read_dir(&dir.path)?
                .flatten()
                .all(|e| !e.path().is_dir());
            if clean
                && fs::read_to_string(&output)
                    .is_ok_and(|v| v.trim() == concat!("drops ", env!("CARGO_PKG_VERSION")))
            {
                break;
            }
            ensure!(
                start.elapsed() < Duration::from_secs(25),
                "Restart check failed: clean={clean}, output={:?}",
                fs::read_to_string(&output)
            );
            thread::sleep(Duration::from_millis(100));
        }
        let _ = fs::remove_file(output);
        let _ = fs::remove_file(exe);
        Ok(())
    }

    // Installs into the real profile, so it is meant for a disposable machine.
    #[test]
    #[ignore = "GitHub Actions supplies the packaged Drops-Setup.exe"]
    fn setup_installs_repairs_and_uninstalls() -> Result<()> {
        const ENTRY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\{EB0B0521-BD35-4AB2-97E7-3C4E5121231E}_is1";
        let path = |name| {
            env::var_os(name)
                .map(PathBuf::from)
                .with_context(|| format!("Missing {name}"))
        };
        let (setup, release) = (path("DROPS_VERIFY_SETUP")?, path("DROPS_VERIFY_EXE")?);
        let data = crate::default_dir()?;
        let dir = path("LOCALAPPDATA")?.join(r"Programs\Drops");
        let shortcut = path("APPDATA")?.join(r"Microsoft\Windows\Start Menu\Programs\Drops.lnk");
        let (exe, uninstall) = (dir.join("Drops.exe"), dir.join("unins000.exe"));
        let run = |program: &Path| {
            Command::new(program)
                .args(["/VERYSILENT", "/SUPPRESSMSGBOXES"])
                .status()
                .map(|s| s.success())
        };
        let listed = || {
            Command::new("reg")
                .args(["query", ENTRY])
                .output()
                .map(|o| o.status.success())
        };
        ensure!(!dir.exists(), "Drops is already installed here");

        let open = crate::api::lock(&data)?;
        assert!(!run(&setup)? && !dir.exists(), "Ignored an open Drops");
        drop(open);
        assert!(run(&setup)?, "Installation failed");
        assert_eq!(sha256(&exe)?, sha256(&release)?);
        assert!(shortcut.is_file() && listed()?);

        // A damaged copy of the same version is repaired.
        let mut newer = fs::read(&exe)?;
        fs::write(&exe, [&newer[..], b"damaged"].concat())?;
        assert!(run(&setup)?, "Repair failed");
        assert_eq!(sha256(&exe)?, sha256(&release)?);

        // An old installer keeps what the app has updated itself to. The file
        // version follows the signature and the version of VS_FIXEDFILEINFO.
        let info = newer
            .windows(4)
            .rposition(|bytes| bytes == 0xfeef_04bd_u32.to_le_bytes())
            .context("Missing version information")?;
        newer[info + 8..info + 12].copy_from_slice(&(99_u32 << 16).to_le_bytes());
        fs::write(&exe, &newer)?;
        assert!(run(&setup)?, "Installation over a newer version failed");
        assert!(fs::read(&exe)? == newer, "Replaced a newer version");

        // An interrupted update leaves its folder next to the app.
        let stage = dir.join(".drops-update-interrupted");
        fs::create_dir(&stage)?;
        fs::write(stage.join(PREVIOUS), b"old")?;
        let open = crate::api::lock(&data)?;
        assert!(!run(&uninstall)? && exe.exists(), "Ignored an open Drops");
        drop(open);
        assert!(run(&uninstall)?, "Removal failed");
        // The uninstaller cannot delete its own EXE until that process has exited.
        let start = Instant::now();
        while dir.exists() || shortcut.exists() || listed()? {
            ensure!(
                start.elapsed() < Duration::from_secs(30),
                "Left after removal: {:?}",
                fs::read_dir(&dir)
                    .map(|files| files.flatten().map(|f| f.path()).collect::<Vec<_>>())
            );
            thread::sleep(Duration::from_millis(100));
        }
        assert!(
            data.join("session.lock").is_file(),
            "Removed the user's data"
        );
        Ok(())
    }
}
