use std::{
    path::PathBuf,
    process::Command,
    sync::mpsc::{self, Receiver, TryRecvError},
};

use eframe::egui::{Align2, Button, Context, ProgressBar, Ui, ViewportCommand, Window};

use super::{CORAL, GREEN, LILAC, MUTED, VIOLET, WHITE, primary, text};
use crate::{
    install,
    updates::{self, Release},
};

#[derive(Default)]
pub(super) struct Updater {
    open: bool,
    state: State,
    worker: Option<Receiver<Event>>,
    saved: Option<PathBuf>,
    installing: Option<Release>,
}

#[derive(Default)]
enum State {
    #[default]
    Idle,
    Checking,
    Current,
    Available(Release),
    Downloading {
        done: u64,
        total: u64,
    },
    Verifying,
    Installing(install::Prepared),
    Restarting,
    Failed(String),
}

enum Event {
    State(State),
    Saved(PathBuf),
}

impl Updater {
    pub fn button(&mut self, ui: &mut Ui) {
        let label = match self.state {
            State::Available(_) => "Есть обновление",
            State::Downloading { .. } | State::Verifying | State::Installing(_) => "Обновление…",
            _ => "Обновления",
        };
        if ui
            .add(Button::new(text(label, 13., LILAC)).frame(false))
            .clicked()
        {
            self.open = true;
            if matches!(self.state, State::Idle | State::Current | State::Failed(_)) {
                self.start(ui.ctx(), None);
            }
        }
    }

    fn start(&mut self, ctx: &Context, release: Option<Release>) {
        if self.worker.is_some() {
            return;
        }
        self.saved = None;
        self.installing = release.clone();
        self.state = match &release {
            None => State::Checking,
            Some(r) => State::Downloading {
                done: 0,
                total: r.bytes,
            },
        };
        let (tx, rx) = mpsc::channel();
        let ctx = ctx.clone();
        let task = std::thread::Builder::new()
            .name("drops-update".into())
            .spawn(move || {
                let emit = |event| {
                    let _ = tx.send(event);
                    ctx.request_repaint();
                };
                let result = if let Some(release) = release {
                    updates::download(&release, |done| {
                        emit(Event::State(if done == release.bytes {
                            State::Verifying
                        } else {
                            State::Downloading {
                                done,
                                total: release.bytes,
                            }
                        }));
                    })
                    .and_then(|archive| {
                        emit(Event::Saved(archive.path.clone()));
                        install::prepare(
                            &archive.path,
                            &release.version.to_string(),
                            &archive.sha256,
                        )
                        .map(State::Installing)
                    })
                } else {
                    updates::check().map(|r| r.map_or(State::Current, State::Available))
                };
                emit(Event::State(
                    result.unwrap_or_else(|e| State::Failed(format!("{e:#}"))),
                ));
            });
        if task.is_ok() {
            self.worker = Some(rx);
        } else {
            self.state = State::Failed("Не удалось запустить обновление.".into());
        }
    }

    fn poll(&mut self, ctx: &Context) {
        if matches!(self.state, State::Installing(_)) {
            // Wait until the application has rendered "Устанавливаю" before
            // performing the short atomic swap. Preparation was off-thread.
            if let State::Installing(prepared) =
                std::mem::replace(&mut self.state, State::Restarting)
            {
                match prepared.install() {
                    Ok(()) => ctx.send_viewport_cmd(ViewportCommand::Close),
                    Err(error) => self.state = State::Failed(format!("{error:#}")),
                }
            }
            return;
        }
        while let Some(rx) = &self.worker {
            match rx.try_recv() {
                Ok(Event::Saved(path)) => self.saved = Some(path),
                Ok(Event::State(state)) => {
                    let finished = !matches!(state, State::Downloading { .. } | State::Verifying);
                    self.state = state;
                    if finished {
                        self.worker = None;
                        ctx.request_repaint();
                        return;
                    }
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    self.worker = None;
                    self.state = State::Failed("Обновление прервано.".into());
                }
            }
        }
    }

    pub fn show(&mut self, ctx: &Context) {
        // One silent, anonymous check at launch. Only a click downloads a ZIP.
        if matches!(self.state, State::Idle) {
            self.start(ctx, None);
        }
        self.poll(ctx);
        if !self.open {
            return;
        }
        let mut open = true;
        let mut dialog = Window::new("Обновления Drops")
            .anchor(Align2::CENTER_CENTER, [0., 0.])
            .collapsible(false)
            .resizable(false)
            .default_width(360.);
        if !matches!(
            self.state,
            State::Downloading { .. } | State::Verifying | State::Installing(_) | State::Restarting
        ) {
            dialog = dialog.open(&mut open);
        }
        dialog.show(ctx, |ui| {
            ui.set_width(360.);
            ui.label(text(concat!("Установлена версия ", env!("CARGO_PKG_VERSION")), 14., MUTED));
            ui.add_space(6.);
            let width = ui.available_width();
            let info = match &self.state {
                State::Available(release) => Some(release),
                State::Failed(_) => None,
                _ => self.installing.as_ref(),
            };
            if let Some(release) = info {
                ui.label(text(format!("Доступна версия {}", release.version), 19., WHITE).strong());
                ui.label(text(format!("macOS · Intel и Apple Silicon · {:.1} МиБ", mib(release.bytes)), 14., MUTED));
                ui.label("Drops перезапустится. Запущенный фарм нужно будет включить снова.");
                ui.add_space(6.);
            }
            match &self.state {
                State::Idle | State::Checking => {
                    ui.horizontal(|ui| { ui.spinner(); ui.label("Проверяю обновления…"); });
                }
                State::Current => { ui.label(text("У вас последняя версия Drops.", 16., GREEN)); }
                State::Available(release) => {
                    if ui.add(primary("Обновить", width)).clicked() {
                        self.start(ctx, Some(release.clone()));
                    }
                }
                State::Downloading { done, total } => {
                    let percent = done * 100 / total;
                    ui.add(ProgressBar::new(*done as f32 / *total as f32)
                        .desired_width(width).desired_height(42.).corner_radius(9).fill(VIOLET)
                        .text(text(format!("Скачиваю · {percent}% · {:.1} из {:.1} МиБ", mib(*done), mib(*total)), 15., WHITE).strong()));
                }
                State::Verifying | State::Installing(_) | State::Restarting => {
                    let label = match self.state {
                        State::Verifying => "Проверяю обновление…",
                        State::Installing(_) => "Устанавливаю…",
                        _ => "Перезапускаю Drops…",
                    };
                    ui.add(ProgressBar::new(1.).desired_width(width).desired_height(42.)
                        .corner_radius(9).fill(VIOLET).text(text(label, 15., WHITE).strong()));
                }
                State::Failed(message) => {
                    ui.label(text(message, 14., CORAL));
                    if let Some(path) = &self.saved {
                        ui.label("Проверенный архив остался в «Загрузках». Можно установить обновление вручную.");
                        if ui.button("Показать в Finder").clicked() {
                            let _ = Command::new("/usr/bin/open").arg("-R").arg(path).status();
                        }
                    }
                    if ui.button("Проверить снова").clicked() { self.start(ctx, None); }
                }
            }
        });
        self.open = open;
    }
}

fn mib(bytes: u64) -> f64 {
    bytes as f64 / 1_048_576.
}
