//! A single, per-user login entry. Read the actual OS registration rather
//! than mirroring a second copy of the switch in the preferences file.
use anyhow::{Context, Result, ensure};

#[cfg(target_os = "macos")]
use macos as platform;
#[cfg(windows)]
use windows as platform;

pub(super) fn enabled() -> Result<bool> {
    platform::enabled().context("Не удалось проверить автозапуск Drops")
}

pub(super) fn set_enabled(enabled: bool) -> Result<()> {
    platform::set_enabled(enabled).context("Не удалось изменить автозапуск Drops")
}

#[cfg(target_os = "macos")]
mod macos {
    use super::*;
    use std::{
        env, fs, io,
        path::{Path, PathBuf},
    };

    const LABEL: &str = "local.drops.desktop.login";
    const INSTALL: &str = "Перенесите Drops.app в «Программы» и откройте его оттуда";

    fn entry() -> Result<PathBuf> {
        Ok(env::home_dir()
            .context("Не найдена домашняя папка")?
            .join("Library/LaunchAgents")
            .join(format!("{LABEL}.plist")))
    }

    fn plist(exe: &Path) -> Result<String> {
        let app = exe.ancestors().nth(3).context(INSTALL)?;
        ensure!(
            app.is_absolute()
                && exe.ends_with("Contents/MacOS/drops")
                && app
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("app"))
                && !app.starts_with("/Volumes")
                && !app
                    .components()
                    .any(|c| c.as_os_str() == "AppTranslocation"),
            INSTALL
        );
        let path = app.to_str().context("Неподдерживаемое имя папки Drops")?;
        ensure!(
            !path.chars().any(char::is_control),
            "Недопустимый путь к приложению"
        );
        let path = path
            .replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;");
        // LaunchServices opens this exact bundle without stealing focus.
        // Register it for the next login only, never launch a second copy now.
        Ok(format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
    <key>Label</key><string>{LABEL}</string>
    <key>ProgramArguments</key>
    <array>
        <string>/usr/bin/open</string>
        <string>-g</string>
        <string>-a</string>
        <string>{path}</string>
        <string>--args</string>
        <string>--background</string>
    </array>
    <key>RunAtLoad</key><true/>
</dict></plist>
"#
        ))
    }

    fn read(file: &Path) -> Result<Option<String>> {
        match file.symlink_metadata() {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            meta => ensure!(meta?.is_file(), "Путь автозапуска занят"),
        }
        let data = fs::read_to_string(file)?;
        ensure!(
            data.contains(&format!("<key>Label</key><string>{LABEL}</string>")),
            "Файл автозапуска занят"
        );
        Ok(Some(data))
    }

    pub(super) fn enabled() -> Result<bool> {
        let Some(data) = read(&entry()?)? else {
            return Ok(false);
        };
        Ok(data == plist(&env::current_exe()?)?)
    }

    fn configure(file: &Path, exe: &Path, enabled: bool) -> Result<()> {
        let previous = read(file)?;
        if enabled {
            let content = plist(exe)?;
            if previous.as_ref() != Some(&content) {
                fs::create_dir_all(file.parent().context("Нет папки автозапуска")?)?;
                crate::api::save_bytes(file, content.as_bytes())?;
            }
        } else if previous.is_some() {
            fs::remove_file(file)?;
        }
        Ok(())
    }

    pub(super) fn set_enabled(enabled: bool) -> Result<()> {
        configure(&entry()?, &env::current_exe()?, enabled)
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn launch_agent_is_reversible_and_never_overwrites_another_agent() -> Result<()> {
            let dir = env::temp_dir().join(format!(
                "drops-startup-{}-{}",
                std::process::id(),
                chrono::Utc::now().timestamp_micros()
            ));
            let file = dir.join("test.plist");
            let exe = Path::new("/Applications/Games & <Stuff>/Drops.app/Contents/MacOS/drops");
            assert_eq!(read(&file)?, None);
            configure(&file, exe, true)?;
            let data = read(&file)?.unwrap();
            assert!(data.contains("Games &amp; &lt;Stuff&gt;/Drops.app"));
            assert!(data.contains("<string>--background</string>"));
            assert!(
                std::process::Command::new("/usr/bin/plutil")
                    .arg("-lint")
                    .arg(&file)
                    .output()?
                    .status
                    .success()
            );
            configure(&file, exe, false)?;
            configure(&file, exe, false)?;
            assert!(!file.exists());
            fs::write(&file, "external")?;
            assert!(configure(&file, exe, true).is_err());
            assert!(configure(&file, exe, false).is_err());
            assert_eq!(fs::read_to_string(&file)?, "external");
            fs::remove_file(file)?;
            fs::remove_dir(dir)?;
            Ok(())
        }

        #[test]
        fn refuses_disk_image_translocation_and_unbundled_executables() {
            for exe in [
                "/Volumes/Drops/Drops.app/Contents/MacOS/drops",
                "/private/tmp/AppTranslocation/random/Drops.app/Contents/MacOS/drops",
                "/Users/user/projects/drops/target/debug/drops",
            ] {
                assert!(plist(Path::new(exe)).is_err());
            }
        }
    }
}

#[cfg(any(windows, test))]
fn windows_command(path: &str) -> Result<String> {
    ensure!(!path.contains(['"', '\0']), "Недопустимый путь к Drops");
    let command = format!(r#""{path}" --background"#);
    ensure!(
        command.encode_utf16().count() <= 260,
        "Для автозапуска Windows выберите более короткий путь к Drops"
    );
    Ok(command)
}

#[cfg(windows)]
mod windows {
    use super::*;
    use windows_sys::{
        Win32::{
            Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS},
            System::Registry::{
                HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ, RegDeleteKeyValueW, RegGetValueW,
                RegSetKeyValueW,
            },
        },
        core::{PCWSTR, w},
    };
    // The uninstaller checks both this value and its command before deleting it.
    const KEY: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
    const NAME: PCWSTR = w!("TwitchDrops");

    fn command() -> Result<String> {
        let exe = std::env::current_exe()?;
        windows_command(exe.to_str().context("Неизвестная кодировка пути к Drops")?)
    }

    fn read() -> Result<Option<String>> {
        let mut data = [0u16; 261];
        let mut size = size_of_val(&data) as u32;
        // SAFETY: pointers reference static nul-terminated names and a writable
        // buffer whose full size is passed in bytes. REG_SZ is nul-terminated.
        let result = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                KEY,
                NAME,
                RRF_RT_REG_SZ,
                std::ptr::null_mut(),
                data.as_mut_ptr().cast(),
                &mut size,
            )
        };
        match result {
            ERROR_FILE_NOT_FOUND => Ok(None),
            ERROR_SUCCESS => {
                let end = data.iter().position(|v| *v == 0).unwrap_or(data.len());
                Ok(Some(String::from_utf16(&data[..end])?))
            }
            code => Err(std::io::Error::from_raw_os_error(code as i32).into()),
        }
    }

    pub(super) fn enabled() -> Result<bool> {
        let Some(value) = read()? else {
            return Ok(false);
        };
        Ok(value.eq_ignore_ascii_case(&command()?))
    }

    pub(super) fn set_enabled(enabled: bool) -> Result<()> {
        let result = if enabled {
            if let Some(old) = read()? {
                ensure!(
                    old.starts_with('"') && old.ends_with("\" --background"),
                    "Имя TwitchDrops уже занято в автозапуске"
                );
            }
            let value: Vec<_> = command()?.encode_utf16().chain([0]).collect();
            // SAFETY: key/value names and data remain valid through this call,
            // and the byte count includes the trailing nul.
            unsafe {
                RegSetKeyValueW(
                    HKEY_CURRENT_USER,
                    KEY,
                    NAME,
                    REG_SZ,
                    value.as_ptr().cast(),
                    size_of_val(value.as_slice()) as u32,
                )
            }
        } else if self::enabled()? {
            // SAFETY: static names, only our own matching command is removed.
            unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, KEY, NAME) }
        } else {
            return Ok(());
        };
        if result != ERROR_SUCCESS {
            return Err(std::io::Error::from_raw_os_error(result as i32).into());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn windows_uses_a_quoted_path_and_limits_utf16_length() {
        assert_eq!(
            windows_command(r"C:\Путь к программе\Drops.exe").unwrap(),
            r#""C:\Путь к программе\Drops.exe" --background"#
        );
        assert!(windows_command(&"🎁".repeat(128)).is_err());
        assert!(windows_command("a\"b").is_err());
    }
}
