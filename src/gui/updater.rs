//! Checks for a new version, installs it and reports what went wrong.
use std::{
    path::{Path, PathBuf},
    process::Command,
    sync::mpsc::{self, Receiver, TryRecvError},
    time::Duration,
};

use eframe::egui::{
    Align2, Area, Button, Color32, Context, FontId, Order, Rect, Sense, Spinner, Stroke,
    StrokeKind, Ui, ViewportCommand, pos2, vec2,
};

use super::{
    BORDER, CORAL, FAINT, GREEN, Icon, LILAC, MUTED, RAISED, VERSION, VIOLET, WHITE, heading_font,
    text,
    widgets::{self, Tone, line},
};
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
    installing: bool,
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

const RESTART: &str = "Drops перезапустится. Фарм потом нужно начать снова.";

fn prepare_update(release: &Release, emit: impl Fn(Event)) -> anyhow::Result<State> {
    // Check the installation before starting the download.
    install::preflight()?;
    let archive = updates::download(release, |done| {
        emit(Event::State(if done == release.bytes {
            State::Verifying
        } else {
            State::Downloading {
                done,
                total: release.bytes,
            }
        }));
    })?;
    emit(Event::Saved(archive.path.clone()));
    let prepared = install::prepare(&archive.path, &release.version.to_string(), &archive.sha256)?;
    Ok(State::Installing(prepared))
}

#[cfg(target_os = "macos")]
fn install_recovery(ui: &mut Ui, saved: Option<&Path>) {
    if let Some(path) = saved {
        ui.label(text(
            "Проверенный архив сохранён в «Загрузках».",
            13.,
            MUTED,
        ));
        if ui.button("Показать в Finder").clicked() {
            let _ = Command::new("/usr/bin/open").arg("-R").arg(path).status();
        }
    }
}

#[cfg(windows)]
fn install_recovery(ui: &mut Ui, saved: Option<&Path>) {
    if let Some(path) = saved {
        ui.label(text("Проверенный файл обновления сохранён.", 13., MUTED));
        if ui
            .button("Показать в папке")
            .on_hover_text(path.display().to_string())
            .clicked()
        {
            let root = std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
            let _ = Command::new(PathBuf::from(root).join("explorer.exe"))
                .arg("/select,")
                .arg(path)
                .spawn();
        }
    }
    ui.hyperlink_to(
        "Скачать установщик",
        "https://github.com/vasyoblade/twitchdrops/releases/latest/download/Drops-Setup.exe",
    );
}

impl Updater {
    pub(super) fn restarting(&self) -> bool {
        matches!(self.state, State::Restarting)
    }

    /// What is being done at the user's request and how much of it is complete.
    fn stage(&self) -> Option<(String, Option<f32>)> {
        Some(match &self.state {
            State::Checking if self.open => ("Проверяю обновления…".into(), None),
            State::Downloading { done: 0, .. } => ("Проверяю установленную копию…".into(), None),
            State::Downloading { done, total } => (
                format!("Скачано {:.1} из {:.1} МиБ", mib(*done), mib(*total)),
                Some(*done as f32 / *total as f32),
            ),
            State::Verifying => ("Проверяю скачанный файл…".into(), Some(1.)),
            State::Installing(_) => ("Устанавливаю обновление…".into(), None),
            State::Restarting => ("Перезапускаю Drops…".into(), None),
            _ => return None,
        })
    }

    /// Unlike the silent check at launch, this one reports the result.
    pub fn check(&mut self, ctx: &Context) {
        if self.stage().is_none() {
            self.open = true;
            self.start(ctx, None);
            ctx.request_repaint();
        }
    }

    fn update(&mut self, ctx: &Context) {
        if let State::Available(release) = &self.state {
            let release = release.clone();
            self.open = true;
            self.start(ctx, Some(release));
            ctx.request_repaint();
        }
    }

    /// One line about the installed version for the settings.
    pub fn caption(&self) -> String {
        match &self.state {
            State::Available(release) => format!(
                "Доступна версия {} · {:.1} МиБ",
                release.version,
                mib(release.bytes)
            ),
            State::Current => "Установлена последняя версия".into(),
            State::Failed(_) if self.installing => "Не удалось обновить Drops".into(),
            State::Failed(_) => "Не удалось проверить обновления".into(),
            _ => self
                .stage()
                .map_or_else(|| "Проверяю обновления…".into(), |(label, _)| label),
        }
    }

    /// The button that goes with the caption. Its place is laid out from the right.
    pub fn control(&mut self, ui: &mut Ui, height: f32) {
        let size = vec2(0., height);
        if self.stage().is_some() {
            ui.add(Spinner::new().size(20.).color(LILAC));
        } else if matches!(self.state, State::Available(_)) {
            if widgets::button(ui, Tone::Primary, Some(Icon::Download), "Обновить", size)
                .on_hover_text(RESTART)
                .clicked()
            {
                self.update(ui.ctx());
            }
        } else if widgets::button(ui, Tone::Quiet, None, "Проверить обновления", size).clicked()
        {
            self.check(ui.ctx());
        }
    }

    /// The version and its button in the middle of a line, for pages without a sidebar.
    pub fn row(&mut self, ui: &mut Ui) {
        let update = matches!(self.state, State::Available(_));
        let (label, link) = match (self.stage(), &self.state) {
            (Some((label, _)), _) => (label, ""),
            (None, State::Available(release)) => {
                (format!("Доступна версия {}", release.version), "Обновить")
            }
            _ => (format!("Drops {VERSION}"), "Проверить обновления"),
        };
        let measure =
            |value: &str| line(ui, value, FontId::proportional(13.), FAINT, f32::INFINITY);
        let width = measure(&label).size().x + measure(link).size().x + 10.;
        let area = Rect::from_center_size(ui.max_rect().center(), vec2(width, 22.));
        widgets::inside(ui, area, widgets::from_left(), |ui| {
            ui.spacing_mut().item_spacing.x = 10.;
            ui.label(text(label, 13., FAINT));
            if !link.is_empty() && ui.link(text(link, 13., LILAC)).clicked() {
                if update {
                    self.update(ui.ctx());
                } else {
                    self.check(ui.ctx());
                }
            }
        });
    }

    /// A card in the sidebar while there is something to install.
    /// Returns the bottom of what is left above it.
    pub fn card(&mut self, ui: &mut Ui, bottom: f32) -> f32 {
        let (name, detail, fraction) = match (&self.state, self.stage()) {
            (State::Available(release), _) => (
                format!("Drops {}", release.version),
                "Новая версия".into(),
                None,
            ),
            (State::Checking, _) | (_, None) => return bottom,
            (_, Some((label, fraction))) => ("Обновление Drops".into(), label, fraction),
        };
        let area = ui.max_rect();
        let rect = Rect::from_min_max(
            pos2(area.left() + 8., bottom - 66.),
            pos2(area.right() - 9., bottom - 8.),
        );
        let p = ui.painter();
        p.rect(
            rect,
            12,
            RAISED,
            Stroke::new(1.0_f32, BORDER.lerp_to_gamma(VIOLET, 0.5)),
            StrokeKind::Inside,
        );
        let right = Rect::from_min_max(rect.min, rect.max - vec2(12., 0.));
        let edge = widgets::inside(ui, right, widgets::from_right(), |ui| {
            if matches!(self.state, State::Available(_)) {
                let update = widgets::button(ui, Tone::Primary, None, "Обновить", vec2(0., 30.));
                if update.on_hover_text(RESTART).clicked() {
                    self.update(ui.ctx());
                }
            } else {
                ui.add(Spinner::new().size(18.).color(LILAC));
            }
            ui.min_rect().left()
        });
        let room = edge - rect.left() - 24.;
        let name = line(ui, &name, heading_font(13.5), WHITE, room);
        let detail = line(ui, &detail, FontId::proportional(12.), MUTED, room);
        let left = rect.left() + 14.;
        let y = rect.center().y;
        ui.painter()
            .galley(pos2(left, y - name.size().y - 1.), name, WHITE);
        ui.painter().galley(pos2(left, y + 2.), detail, MUTED);
        if let Some(fraction) = fraction {
            let track = Rect::from_min_max(
                pos2(left, rect.bottom() - 8.),
                pos2(rect.right() - 14., rect.bottom() - 5.),
            );
            widgets::progress(ui, track, fraction, LILAC);
        }
        rect.top()
    }

    fn start(&mut self, ctx: &Context, release: Option<Release>) {
        if self.worker.is_some() {
            return;
        }
        self.shown_at = None;
        self.saved = None;
        self.installing = release.is_some();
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
                    prepare_update(&release, emit)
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
            // Let the app render "Установка" before handing off the prepared update.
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
        // One silent, anonymous check at launch. Only a click downloads an update.
        if matches!(self.state, State::Idle) {
            self.start(ctx, None);
        }
        self.poll(ctx);
        if !self.open {
            return;
        }
        let (title, subtitle, timeout) = match &self.state {
            State::Current => (
                "Установлена последняя версия",
                concat!("Drops ", env!("CARGO_PKG_VERSION")),
                Some(4.0),
            ),
            State::Failed(error) if self.installing => {
                ("Не удалось обновить Drops", error.as_str(), None)
            }
            State::Failed(error) => (
                "Не удалось проверить обновления",
                error.as_str(),
                Some(10.0),
            ),
            _ => return,
        };
        let success = matches!(self.state, State::Current);
        let accent = if success { GREEN } else { CORAL };
        let subtitle = subtitle.to_owned();

        // Timers start when the result arrives, independent of network latency.
        let now = ctx.input(|i| i.time);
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

        let toast = Area::new("drops-update-toast".into())
            .order(Order::Foreground)
            .anchor(Align2::RIGHT_BOTTOM, [-22., -22. + 8. * (1. - opacity)])
            .movable(false)
            .show(ctx, |ui| {
                ui.multiply_opacity(opacity);
                widgets::floating(16)
                    .stroke(Stroke::new(1.0_f32, BORDER.lerp_to_gamma(accent, 0.38)))
                    .show(ui, |ui| {
                        ui.set_width(336.);
                        ui.horizontal_top(|ui| {
                            update_icon(ui, success, accent);
                            ui.vertical(|ui| {
                                ui.set_width(258.);
                                ui.spacing_mut().item_spacing.y = 3.;
                                ui.label(text(title, 15., WHITE).strong());
                                ui.label(text(subtitle, 13., MUTED));
                            });
                            ui.spacing_mut().button_padding = vec2(3., 0.);
                            let close = Button::new(text("×", 20., MUTED)).frame(false);
                            if ui.add(close).on_hover_text("Закрыть").clicked() {
                                self.open = false;
                                self.shown_at = None;
                            }
                        });
                        if !success {
                            if self.installing {
                                install_recovery(ui, self.saved.as_deref());
                            }
                            if ui
                                .link(text("Повторить проверку", 14., LILAC).strong())
                                .clicked()
                            {
                                self.start(ui.ctx(), None);
                            }
                        }
                    });
            });
        if matches!(self.state, State::Failed(_)) && toast.response.contains_pointer() {
            self.shown_at = Some(now);
        }
    }
}

fn update_icon(ui: &mut Ui, success: bool, accent: Color32) {
    let (rect, _) = ui.allocate_exact_size(vec2(34., 34.), Sense::hover());
    let p = ui.painter();
    p.circle_filled(rect.center(), 17., accent.gamma_multiply(0.14));
    let icon = if success { Icon::Check } else { Icon::Alert };
    icon.paint(p, rect.center(), 20., accent);
}

fn mib(bytes: u64) -> f64 {
    bytes as f64 / 1_048_576.
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gui::probe::{Probe, labels};
    use eframe::egui::{CentralPanel, Pos2, RawInput, Shape};

    #[test]
    fn sidebar_card_appears_only_while_there_is_something_to_install() {
        let render = |state| {
            let mut updater = Updater {
                state,
                open: true,
                ..Default::default()
            };
            let mut top = 0.;
            let output = Probe::new(272., 200.).frame(vec![], |ctx| {
                let frame = eframe::egui::Frame::NONE;
                CentralPanel::default().frame(frame).show(ctx, |ui| {
                    top = updater.card(ui, 150.);
                });
            });
            for shape in &output.shapes {
                if let Shape::Text(t) = &shape.shape {
                    let bounds = t.visual_bounding_rect();
                    assert!(bounds.left() >= 8. && bounds.right() <= 263., "{bounds:?}");
                    assert!(bounds.top() >= top && bounds.bottom() <= 142., "{bounds:?}");
                }
            }
            (top, output)
        };
        for state in [
            State::Idle,
            State::Checking,
            State::Current,
            State::Failed("offline".into()),
        ] {
            let (top, output) = render(state);
            assert_eq!(top, 150.);
            assert!(!(output.shapes.iter()).any(|s| matches!(s.shape, Shape::Text(_))));
        }
        let (top, output) = render(State::Available(Release::sample()));
        assert!(top < 150.);
        assert_eq!(labels(&output, "Drops 9.10.11").len(), 1);
        assert_eq!(labels(&output, "Обновить").len(), 1);
        for state in [
            State::Downloading {
                done: 1_048_576,
                total: 4_194_304,
            },
            State::Verifying,
            State::Restarting,
        ] {
            let (top, output) = render(state);
            assert!(top < 150.);
            assert!(labels(&output, "Обновить").is_empty());
        }
    }

    #[test]
    fn progress_is_described_in_words() {
        let stage = |state, open| {
            let updater = Updater {
                state,
                open,
                ..Default::default()
            };
            updater.stage()
        };
        assert!(stage(State::Checking, false).is_none());
        assert!(stage(State::Checking, true).is_some());
        let quarter = State::Downloading {
            done: 1_048_576,
            total: 4_194_304,
        };
        assert_eq!(
            stage(quarter, true),
            Some(("Скачано 1.0 из 4.0 МиБ".into(), Some(0.25)))
        );
        assert_eq!(stage(State::Verifying, true).unwrap().1, Some(1.));
    }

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
        assert!(!labels.iter().any(|s| s == "Скачать установщик"));
        frame(&ctx, &mut updater, 11.);
        assert!(!updater.open);
    }

    #[cfg(windows)]
    #[test]
    fn failed_install_offers_manual_download_and_reveals_only_verified_files() {
        for saved in [
            None,
            Some(PathBuf::from(r"C:\My Updates\Drops-1.2.3-Windows.exe")),
        ] {
            let ctx = Context::default();
            let mut updater = Updater {
                open: true,
                installing: true,
                state: State::Failed("Установка прервана".into()),
                saved,
                ..Default::default()
            };
            frame(&ctx, &mut updater, 0.);
            let labels = frame(&ctx, &mut updater, 12.);
            assert!(labels.iter().any(|s| s == "Скачать установщик"));
            assert_eq!(
                labels.iter().any(|s| s == "Показать в папке"),
                updater.saved.is_some()
            );
        }
    }
}
