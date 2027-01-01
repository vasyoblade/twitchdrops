#![cfg_attr(
    all(windows, not(debug_assertions), not(test)),
    windows_subsystem = "windows"
)]

mod api;
mod campaign;
mod engine;
mod gui;
#[cfg(target_os = "macos")]
mod install;
#[cfg(windows)]
#[path = "install_windows.rs"]
mod install;
mod playlist;
#[cfg(target_os = "macos")]
mod power;
mod search;
mod twitch;
#[cfg(any(target_os = "macos", windows))]
mod updates;

use anyhow::{Context, Result, bail, ensure};
use api::Api;
use clap::{Parser, Subcommand};
use engine::{Command, Engine, Snapshot};
use signal_hook::{
    consts::{SIGINT, SIGTERM},
    flag,
};
use std::{
    env,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

#[derive(Parser)]
#[command(
    version,
    about,
    after_help = "Без подкоманды открывается окно Drops. Пример для терминала: drops watch \"Dota 2\" --claim"
)]
struct Cli {
    #[command(subcommand)]
    command: Option<Action>,
    /// Запустить приложение в фоне после входа в систему
    #[cfg(any(target_os = "macos", windows))]
    #[arg(long)]
    background: bool,
    /// Каталог локальной сессии
    #[arg(long, global = true)]
    data_dir: Option<PathBuf>,
    /// Публичный Client ID приложения Twitch для входа по коду устройства
    #[arg(long, global = true)]
    client_id: Option<String>,
}

#[derive(Subcommand)]
enum Action {
    /// Открыть окно с заполненным названием игры
    Gui {
        category: Option<String>,
        #[arg(long)]
        claim: bool,
    },
    /// Войти через twitch.tv/activate с другого устройства
    Login,
    /// Удалить локальную сессию
    Logout,
    /// Показать открытые каналы с Drops в категории
    List { category: String },
    /// Фармить без окна, видео и звука
    Watch {
        category: String,
        /// Получать готовые награды этой категории
        #[arg(long)]
        claim: bool,
        /// Лимит работы в минутах, включая поиск эфира
        #[arg(long,value_parser=clap::value_parser!(u32).range(1..))]
        minutes: Option<u32>,
    },
}

fn default_dir() -> Result<PathBuf> {
    let home = || env::home_dir().context("Укажите папку данных через --data-dir");
    #[cfg(target_os = "macos")]
    let base = home()?.join("Library/Application Support");
    #[cfg(windows)]
    let base = match env::var_os("LOCALAPPDATA") {
        Some(dir) => PathBuf::from(dir),
        None => home()?.join("AppData/Local"),
    };
    #[cfg(not(any(target_os = "macos", windows)))]
    let base = match env::var_os("XDG_DATA_HOME") {
        Some(dir) => PathBuf::from(dir),
        None => home()?.join(".local/share"),
    };
    Ok(base.join("drops"))
}

fn main() -> Result<()> {
    #[cfg(windows)]
    install::finish_restart();
    // Explorer launches the GUI without a console. Reuse the caller's console
    // for command-line invocations, including clap's --help and --version.
    #[cfg(all(windows, not(debug_assertions), not(test)))]
    if env::args_os().len() > 1 {
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn AttachConsole(process_id: u32) -> i32;
        }
        const ATTACH_PARENT_PROCESS: u32 = u32::MAX;
        // SAFETY: the API takes only a process selector. No console is also valid.
        unsafe { AttachConsole(ATTACH_PARENT_PROCESS) };
    } else {
        return run().inspect_err(show_startup_error);
    }
    run()
}

#[cfg(all(windows, not(debug_assertions), not(test)))]
fn show_startup_error(error: &anyhow::Error) {
    #[link(name = "user32")]
    unsafe extern "system" {
        fn MessageBoxW(
            owner: *mut std::ffi::c_void,
            text: *const u16,
            caption: *const u16,
            flags: u32,
        ) -> i32;
    }
    const MB_ICONERROR: u32 = 0x10;
    let title: Vec<_> = "Drops".encode_utf16().chain([0]).collect();
    let message: Vec<_> = format!("Не удалось запустить Drops.\n\n{error:#}")
        .encode_utf16()
        .chain([0])
        .collect();
    // SAFETY: both strings are NUL-terminated UTF-16 and live through the call.
    unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            message.as_ptr(),
            title.as_ptr(),
            MB_ICONERROR,
        );
    }
}

fn run() -> Result<()> {
    let cli = Cli::parse();
    let dir = cli.data_dir.map_or_else(default_dir, Ok)?;
    let mut api = Api::new(
        &dir,
        cli.client_id.unwrap_or_else(|| api::TV_CLIENT_ID.into()),
    )?;
    let action = cli.command.unwrap_or(Action::Gui {
        category: None,
        claim: false,
    });
    if let Action::List { category } = action {
        let channels = api.directory(&twitch::category(&category)?)?;
        println!("Найдено каналов — {}", channels.len());
        for ch in channels {
            println!("{:<26} {} зрителей", ch.login, ch.viewers);
        }
        return Ok(());
    }
    let guard = api::lock(&dir)?;
    if matches!(action, Action::Logout) {
        api.logout()?;
        println!("Локальная сессия удалена.");
        return Ok(());
    }
    let search = api.search();
    let engine = Engine::new(api, guard)?;
    match action {
        Action::Gui { category, claim } => gui::run(
            engine,
            search,
            category,
            claim,
            dir.join("last-category.json"),
            #[cfg(any(target_os = "macos", windows))]
            cli.background,
        ),
        Action::Login => terminal(engine, Command::Login, None),
        Action::Watch {
            category,
            claim,
            minutes,
        } => terminal(engine, Command::Start { category, claim }, minutes),
        _ => unreachable!(),
    }
}

fn print_state(s: &Snapshot) {
    println!(
        "{}   {}   {:.1} КиБ",
        s.channel.as_deref().unwrap_or("—"),
        s.status,
        s.bytes as f64 / 1024.
    );
    if let Some(error) = &s.error {
        eprintln!("{error}");
    }
    for reward in &s.rewards {
        let text = if reward.claimed {
            "получено"
        } else if reward.ready() {
            "готово"
        } else {
            ""
        };
        println!(
            "  {} • {}   {}/{} мин   {}",
            reward.campaign, reward.name, reward.current, reward.required, text
        );
    }
}

fn terminal(engine: Engine, command: Command, minutes: Option<u32>) -> Result<()> {
    let interrupted = Arc::new(AtomicBool::new(false));
    for sig in [SIGINT, SIGTERM] {
        flag::register(sig, interrupted.clone())?;
    }
    let login = matches!(command, Command::Login);
    let start = Instant::now();
    let mut requested = false;
    let mut previous = Snapshot::default();
    while !interrupted.load(Ordering::Relaxed)
        && minutes.is_none_or(|m| start.elapsed().as_secs() < u64::from(m) * 60)
    {
        let s = engine.snapshot();
        if !requested && !s.busy {
            if login && s.account.is_some() {
                println!(
                    "Вы уже вошли в Twitch как {}",
                    s.account.unwrap_or_default()
                );
                return Ok(());
            }
            if !login {
                if let Some(err) = s.error {
                    bail!("{err}")
                }
                ensure!(s.account.is_some(), "Сначала выполните drops login");
            }
            match &command {
                Command::Login => engine.send(Command::Login),
                Command::Start { category, claim } => engine.send(Command::Start {
                    category: category.clone(),
                    claim: *claim,
                }),
                _ => unreachable!(),
            }
            requested = true;
        } else if requested {
            if login {
                if let Some(name) = s.account {
                    println!("Вход выполнен. Аккаунт {name}");
                    return Ok(());
                }
                if let Some(code) = &s.device_code
                    && previous.device_code != s.device_code
                {
                    println!(
                        "Откройте https://www.twitch.tv/activate и введите ваш код Twitch TV — {code}"
                    );
                }
            } else if s.status != previous.status
                || s.channel != previous.channel
                || s.updated != previous.updated
                || s.error != previous.error
            {
                print_state(&s);
            }
            if !s.busy && !s.running {
                if let Some(error) = s.error {
                    bail!("{error}")
                }
                if previous.running {
                    return Ok(());
                }
            }
        }
        previous = s;
        thread::sleep(Duration::from_millis(250));
    }
    engine.send(Command::Stop);
    println!("Остановлено.");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cli() {
        use clap::CommandFactory;
        Cli::command().debug_assert();
        #[cfg(any(target_os = "macos", windows))]
        {
            let args = Cli::try_parse_from(["drops", "--background"]).unwrap();
            assert!(args.command.is_none() && args.background);
            assert!(!Cli::try_parse_from(["drops"]).unwrap().background);
        }
        assert!(Cli::try_parse_from(["drops", "watch", "Dota 2", "--minutes", "0"]).is_err());
        assert!(Cli::try_parse_from(["drops", "watch", "Dota 2", "--claim"]).is_ok());
        assert!(Cli::try_parse_from(["drops"]).unwrap().command.is_none());
    }
}
