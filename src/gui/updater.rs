use std::{
    f32::consts::{FRAC_PI_2, TAU},
    path::{Path, PathBuf},
    process::Command,
    sync::mpsc::{self, Receiver, TryRecvError},
    time::Duration,
};

use eframe::egui::{
    Align, Align2, Area, Button, Color32, Context, CursorIcon, FontId, Frame, Layout, Order, Rect,
    Response, Sense, Shadow, Stroke, Ui, Vec2, ViewportCommand, WidgetInfo, WidgetType, vec2,
};

use super::{BORDER, CORAL, GREEN, LILAC, MUTED, PANEL, VERSION_LABEL, VIOLET, WHITE, text};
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
        "Скачать Drops.exe",
        "https://github.com/vasyoblade/twitchdrops/releases/latest/download/Drops.exe",
    );
}

impl Updater {
    pub fn footer(&mut self, ui: &mut Ui) {
        let (label, hint, busy, fraction) = match &self.state {
            State::Checking if self.open => (
                "Проверка".into(),
                "Проверяю наличие обновлений…".into(),
                true,
                None,
            ),
            State::Available(release) => (
                "Обновить".into(),
                format!(
                    "Обновить до {} · {:.1} МиБ. После перезапуска включите фарм вручную.",
                    release.version,
                    mib(release.bytes)
                ),
                false,
                None,
            ),
            State::Downloading { done: 0, .. } => (
                "Проверка".into(),
                "Проверяю установленную копию и подключение…".into(),
                true,
                None,
            ),
            State::Downloading { done, total } => (
                format!("{}%", done * 100 / total),
                format!("Скачано {:.1} из {:.1} МиБ", mib(*done), mib(*total)),
                true,
                Some(*done as f32 / *total as f32),
            ),
            State::Verifying => ("100%".into(), "Проверяю обновление…".into(), true, Some(1.)),
            State::Installing(_) => (
                "Установка".into(),
                "Устанавливаю обновление…".into(),
                true,
                None,
            ),
            State::Restarting => (
                "Перезапуск".into(),
                "Перезапускаю Drops…".into(),
                true,
                None,
            ),
            _ => (
                "Проверить".into(),
                "Проверить наличие обновлений".into(),
                false,
                None,
            ),
        };
        let available = matches!(self.state, State::Available(_));
        let response = ui
            .allocate_ui_with_layout(
                vec2(ui.available_width(), 32.),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.label(text(VERSION_LABEL, 13., MUTED));
                    update_button(ui, &label, busy, fraction, available).on_hover_text(hint)
                },
            )
            .inner;
        if response.clicked() && !busy {
            self.open = true;
            let release = match &self.state {
                State::Available(release) => Some(release.clone()),
                _ => None,
            };
            self.start(ui.ctx(), release);
            ui.ctx().request_repaint();
        }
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
                    prepare_update(&release, &emit)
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
                Frame::new()
                    .fill(PANEL)
                    .stroke(Stroke::new(1.0_f32, BORDER.lerp_to_gamma(accent, 0.38)))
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

// The idle button and progress indicator share a fixed slot in the sidebar.
fn update_button(
    ui: &mut Ui,
    label: &str,
    busy: bool,
    fraction: Option<f32>,
    available: bool,
) -> Response {
    let sense = if busy { Sense::hover() } else { Sense::click() };
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 32.), sense);
    let kind = if busy {
        WidgetType::ProgressIndicator
    } else {
        WidgetType::Button
    };
    response.widget_info(|| WidgetInfo::labeled(kind, !busy, label));
    let t = ui.ctx().animate_bool_with_time(response.id, busy, 0.16);
    let painter = ui.painter();
    let hover = !busy && (response.hovered() || response.has_focus());
    let fill = if available {
        VIOLET
    } else if hover {
        BORDER.lerp_to_gamma(VIOLET, 0.25)
    } else {
        PANEL.lerp_to_gamma(BORDER, 0.55)
    };
    let center = rect.right_center() - vec2(16., 0.);
    let width = rect.width() * (1. - t) + 32. * t;
    let pill = Rect::from_min_size(rect.right_top() - vec2(width, 0.), vec2(width, 32.));
    painter.rect_filled(pill, 16, fill.gamma_multiply(1. - t));
    if !busy {
        let fg = if available || hover { WHITE } else { LILAC }.gamma_multiply(1. - t);
        let bounds = painter.text(
            rect.center() + vec2(10., 0.),
            Align2::CENTER_CENTER,
            label,
            FontId::proportional(13.),
            fg,
        );
        let icon = bounds.left_center() - vec2(13., 0.);
        let stroke = Stroke::new(1.6_f32, fg);
        if available {
            painter.line_segment([icon - vec2(0., 6.), icon + vec2(0., 3.)], stroke);
            painter.line(
                vec![
                    icon - vec2(4., 1.),
                    icon + vec2(0., 3.),
                    icon + vec2(4., -1.),
                ],
                stroke,
            );
            painter.line_segment([icon + vec2(-6., 6.), icon + vec2(6., 6.)], stroke);
        } else {
            let arc = |i: i32| icon + Vec2::angled(0.26 + 5.42 * i as f32 / 28.) * 5.8;
            let tip = arc(28);
            painter.line((0..=28).map(arc).collect(), stroke);
            painter.line(vec![tip - vec2(4., 0.), tip, tip - vec2(0., 4.)], stroke);
        }
        return response.on_hover_cursor(CursorIcon::PointingHand);
    }

    let radius = 11.;
    let stroke = Stroke::new(2.0_f32, LILAC.gamma_multiply(t));
    painter.circle_stroke(
        center,
        radius,
        Stroke::new(2.0_f32, BORDER.gamma_multiply(t)),
    );
    let (start, sweep) = if let Some(fraction) = fraction {
        (-FRAC_PI_2, TAU * fraction.clamp(0., 1.))
    } else {
        ui.ctx().request_repaint_after(Duration::from_millis(16));
        let phase = ui.input(|i| i.time.fract() as f32);
        (TAU * phase - FRAC_PI_2, TAU * 0.28)
    };
    let arc = (0..=64)
        .map(|i| center + Vec2::angled(start + sweep * i as f32 / 64.) * radius)
        .collect();
    painter.line(arc, stroke);
    painter.text(
        center - vec2(20., 0.),
        Align2::RIGHT_CENTER,
        label,
        FontId::proportional(13.),
        WHITE.gamma_multiply(t),
    );
    response
}

fn update_icon(ui: &mut Ui, success: bool, accent: Color32) {
    let (rect, _) = ui.allocate_exact_size(vec2(34., 34.), Sense::hover());
    let center = rect.center();
    let painter = ui.painter();
    painter.circle_filled(center, 17., accent.gamma_multiply(0.14));
    let stroke = Stroke::new(2.4_f32, accent);
    let at = |x, y| center + vec2(x, y);
    if success {
        painter.line(vec![at(-7., 0.), at(-2., 5.), at(7., -5.)], stroke);
    } else {
        painter.line_segment([at(0., -7.), at(0., 1.)], stroke);
        painter.circle_filled(at(0., 6.), 1.5, accent);
    }
}

fn mib(bytes: u64) -> f64 {
    bytes as f64 / 1_048_576.
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::{CentralPanel, Pos2, RawInput, Shape};

    #[test]
    fn footer_fits_version_and_action_or_progress_on_one_sidebar_row() {
        let render = |state, time, label: &str| {
            let ctx = Context::default();
            super::super::configure(&ctx);
            let mut updater = Updater {
                state,
                open: true,
                ..Default::default()
            };
            let input = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(214., 60.))),
                time: Some(time),
                ..Default::default()
            };
            let output = ctx.run(input, |ctx| {
                CentralPanel::default()
                    .frame(Frame::NONE)
                    .show(ctx, |ui| updater.footer(ui));
                // The idle state would start a network check in show().
                if !matches!(updater.state, State::Idle) {
                    updater.show(ctx);
                }
            });
            let mut version = None;
            let mut action = None;
            let mut arc = Vec::new();
            for s in output.shapes {
                match s.shape {
                    Shape::Path(path) => arc = path.points,
                    Shape::Text(t) => {
                        let bounds = t.visual_bounding_rect();
                        if t.galley.text() == concat!("Версия ", env!("CARGO_PKG_VERSION")) {
                            version = Some(bounds);
                        } else {
                            assert_eq!(t.galley.text(), label);
                            action = Some(bounds);
                        }
                    }
                    _ => {}
                }
            }
            let version = version.expect("missing version");
            let action = action.expect("missing action");
            assert!(version.left() >= -1. && action.right() <= 215.);
            assert!(version.right() < action.left());
            assert!((version.center().y - action.center().y).abs() < 4.);
            assert!(
                arc.iter()
                    .all(|p| p.x > version.right() && p.x <= 214. && !action.contains(*p))
            );
            assert!(updater.shown_at.is_none());
            arc
        };
        render(State::Idle, 0., "Проверить");
        let start = render(State::Checking, 0., "Проверка");
        let later = render(State::Checking, 0.25, "Проверка");
        assert_ne!(start[0], later[0]);
        let arc = render(
            State::Downloading {
                done: 1024,
                total: 4096,
            },
            0.5,
            "25%",
        );
        // A quarter turn clockwise, from twelve to three o'clock.
        let end = *arc.last().unwrap();
        assert!(arc[0].x < end.x && arc[0].y < end.y);
        let complete = render(State::Verifying, 0.75, "100%");
        assert!(complete[0].distance(*complete.last().unwrap()) < 0.01);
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
        assert!(!labels.iter().any(|s| s.contains("Скачать Drops.exe")));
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
            assert!(labels.iter().any(|s| s.contains("Скачать Drops.exe")));
            assert_eq!(
                labels.iter().any(|s| s == "Показать в папке"),
                updater.saved.is_some()
            );
        }
    }
}
