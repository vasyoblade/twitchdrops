use std::{
    path::PathBuf,
    process::Command,
    sync::mpsc::{self, Receiver, TryRecvError},
    time::Duration,
};

use eframe::egui::{
    Align2, Area, Button, Color32, Context, Frame, Order, ProgressBar, Sense, Shadow, Spinner,
    Stroke, Ui, ViewportCommand, vec2,
};

use super::{BORDER, CORAL, GREEN, LILAC, MUTED, PANEL, VIOLET, WHITE, primary, text};
use crate::{
    install,
    updates::{self, Release},
};

#[derive(Default)]
pub(super) struct Updater {
    open: bool,
    shown_at: Option<f64>,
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
        if self.open && matches!(self.state, State::Checking) {
            ui.horizontal(|ui| {
                ui.add(Spinner::new().size(14.).color(LILAC));
                ui.label(text("Проверяю обновления…", 13., LILAC));
            });
            return;
        }
        let label = match self.state {
            State::Available(_) => "Есть обновление",
            State::Downloading { .. } | State::Verifying | State::Installing(_) => "Обновление…",
            _ => "Проверить наличие обновлений",
        };
        if ui.link(text(label, 13., LILAC)).clicked() {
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
        self.shown_at = None;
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
        if !self.open || matches!(self.state, State::Checking | State::Idle) {
            return;
        }

        // Timers start when the result arrives, independent of network latency.
        let now = ctx.input(|i| i.time);
        let timeout = match self.state {
            State::Current => Some(4.0),
            State::Failed(_) if self.installing.is_none() => Some(10.0),
            _ => None,
        };
        let mut opacity = 1.0;
        if let Some(timeout) = timeout {
            let remaining = timeout - (now - *self.shown_at.get_or_insert(now));
            if remaining <= 0. {
                self.open = false;
                self.shown_at = None;
                return;
            }
            if remaining < 0.25 {
                opacity = (remaining / 0.25) as f32;
                ctx.request_repaint();
            } else {
                ctx.request_repaint_after(Duration::from_secs_f64(remaining - 0.25));
            }
        }

        let (title, subtitle, accent) = match &self.state {
            State::Current => (
                "Установлена последняя версия".to_owned(),
                concat!("Drops ", env!("CARGO_PKG_VERSION")).to_owned(),
                GREEN,
            ),
            State::Failed(error) => (
                if self.installing.is_some() {
                    "Не удалось обновить Drops"
                } else {
                    "Не удалось проверить обновления"
                }
                .to_owned(),
                error.clone(),
                CORAL,
            ),
            State::Available(release) => (
                format!("Доступна версия {}", release.version),
                format!(
                    "macOS · {:.1} МиБ. После перезапуска включите фарм вручную.",
                    mib(release.bytes)
                ),
                LILAC,
            ),
            _ => (
                self.installing.as_ref().map_or_else(
                    || "Обновление Drops".to_owned(),
                    |release| format!("Обновление до {}", release.version),
                ),
                "Приложение перезапустится автоматически.".to_owned(),
                LILAC,
            ),
        };
        let dismissible = matches!(
            self.state,
            State::Current | State::Available(_) | State::Failed(_)
        );
        let toast = Area::new("drops-update-toast".into())
            .order(Order::Foreground)
            .anchor(Align2::RIGHT_BOTTOM, [-22., -22. + 8. * (1. - opacity)])
            .movable(false)
            .show(ctx, |ui| {
                ui.multiply_opacity(opacity);
                Frame::new()
                    .fill(PANEL)
                    .stroke(Stroke::new(1., BORDER.lerp_to_gamma(accent, 0.38)))
                    .corner_radius(15)
                    .inner_margin(16)
                    .shadow(Shadow {
                        offset: [0, 6],
                        blur: 24,
                        spread: 1,
                        color: Color32::from_black_alpha(105),
                    })
                    .show(ui, |ui| {
                        ui.set_width(336.);
                        ui.horizontal_top(|ui| {
                            update_icon(ui, &self.state, accent);
                            ui.vertical(|ui| {
                                ui.set_width(258.);
                                ui.spacing_mut().item_spacing.y = 3.;
                                ui.label(text(title, 15., WHITE).strong());
                                ui.label(text(subtitle, 13., MUTED));
                            });
                            if dismissible {
                                ui.spacing_mut().button_padding = vec2(3., 0.);
                                let close = Button::new(text("×", 20., MUTED)).frame(false);
                                if ui.add(close).on_hover_text("Закрыть").clicked() {
                                    self.open = false;
                                    self.shown_at = None;
                                }
                            }
                        });
                        self.actions(ui);
                    });
            });
        if matches!(self.state, State::Failed(_)) && toast.response.contains_pointer() {
            self.shown_at = Some(now);
        }
    }

    fn actions(&mut self, ui: &mut Ui) {
        let width = ui.available_width();
        match &self.state {
            State::Idle | State::Checking | State::Current => {}
            State::Available(release) => {
                if ui.add(primary("Обновить", width)).clicked() {
                    self.start(ui.ctx(), Some(release.clone()));
                }
            }
            State::Downloading { done, total } => {
                let percent = done * 100 / total;
                let label = format!(
                    "Скачиваю · {percent}% · {:.1} из {:.1} МиБ",
                    mib(*done),
                    mib(*total)
                );
                progress(ui, *done as f32 / *total as f32, &label);
            }
            State::Verifying | State::Installing(_) | State::Restarting => {
                let label = match self.state {
                    State::Verifying => "Проверяю обновление…",
                    State::Installing(_) => "Устанавливаю…",
                    _ => "Перезапускаю Drops…",
                };
                progress(ui, 1., label);
            }
            State::Failed(_) => {
                if let Some(path) = &self.saved {
                    ui.label(text(
                        "Проверенный архив сохранён в «Загрузках».",
                        13.,
                        MUTED,
                    ));
                    if ui.button("Показать в Finder").clicked() {
                        let _ = Command::new("/usr/bin/open").arg("-R").arg(path).status();
                    }
                }
                if ui
                    .link(text("Повторить проверку", 14., LILAC).strong())
                    .clicked()
                {
                    self.start(ui.ctx(), None);
                }
            }
        }
    }
}

fn progress(ui: &mut Ui, fraction: f32, label: &str) {
    ui.add(
        ProgressBar::new(fraction)
            .desired_width(ui.available_width())
            .desired_height(42.)
            .corner_radius(9)
            .fill(VIOLET)
            .text(text(label, 15., WHITE).strong()),
    );
}

fn update_icon(ui: &mut Ui, state: &State, accent: Color32) {
    let (rect, _) = ui.allocate_exact_size(vec2(34., 34.), Sense::hover());
    let center = rect.center();
    let painter = ui.painter();
    painter.circle_filled(center, 17., accent.gamma_multiply(0.14));
    let stroke = Stroke::new(2.4, accent);
    let at = |x, y| center + vec2(x, y);
    match state {
        State::Current => painter.line(vec![at(-7., 0.), at(-2., 5.), at(7., -5.)], stroke),
        State::Failed(_) => {
            painter.line_segment([at(0., -7.), at(0., 1.)], stroke);
            painter.circle_filled(at(0., 6.), 1.5, accent)
        }
        _ => {
            painter.line_segment([at(0., -7.), at(0., 6.)], stroke);
            painter.line(vec![at(-6., 0.), at(0., 6.), at(6., 0.)], stroke)
        }
    };
}

fn mib(bytes: u64) -> f64 {
    bytes as f64 / 1_048_576.
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::{Pos2, RawInput, Rect, Shape};

    fn frame(ctx: &Context, updater: &mut Updater, time: f64) -> Vec<String> {
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(780., 600.))),
            time: Some(time),
            ..Default::default()
        };
        let output = ctx.run(input, |ctx| updater.show(ctx));
        output
            .shapes
            .into_iter()
            .filter_map(|s| match s.shape {
                Shape::Text(t) => Some(t.galley.text().to_owned()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn manual_check_shows_current_version_then_dismisses_without_a_window() {
        let ctx = Context::default();
        let mut updater = Updater {
            state: State::Current,
            ..Default::default()
        };
        assert!(frame(&ctx, &mut updater, 0.).is_empty());
        updater.open = true;
        frame(&ctx, &mut updater, 1.);
        let labels = frame(&ctx, &mut updater, 2.);
        assert!(labels.iter().any(|s| s == "Установлена последняя версия"));
        assert!(
            labels
                .iter()
                .any(|s| s == concat!("Drops ", env!("CARGO_PKG_VERSION")))
        );
        assert!(frame(&ctx, &mut updater, 5.1).is_empty());
        assert!(!updater.open);
    }

    #[test]
    fn failed_check_offers_retry_and_does_not_report_success() {
        let ctx = Context::default();
        let mut updater = Updater {
            open: true,
            state: State::Failed("Релиз недоступен".into()),
            ..Default::default()
        };
        frame(&ctx, &mut updater, 0.);
        let labels = frame(&ctx, &mut updater, 1.);
        assert!(labels.iter().any(|s| s == "Релиз недоступен"));
        assert!(labels.iter().any(|s| s == "Повторить проверку"));
        assert!(!labels.iter().any(|s| s.contains("последняя версия")));
        frame(&ctx, &mut updater, 11.);
        assert!(!updater.open);
    }
}
