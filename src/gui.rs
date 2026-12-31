//! Native desktop client. Networking and image decoding run off the UI thread.
use std::{
    path::PathBuf,
    time::{Duration, Instant, SystemTime},
};

use eframe::egui::{
    self, Align, Button, Color32, Context, FontId, Frame, Label, Layout, Margin, RichText, Sense,
    Stroke, Ui, vec2,
};

mod category;
mod rewards;
mod thumbnails;
#[cfg(target_os = "macos")]
mod updater;
use crate::engine::{Command, Engine, Snapshot};
use crate::search::Search;
use category::CategoryField;
use thumbnails::Thumbnails;

const BG: Color32 = Color32::from_rgb(16, 16, 23);
const PANEL: Color32 = Color32::from_rgb(25, 25, 35);
const BORDER: Color32 = Color32::from_rgb(53, 52, 68);
const WHITE: Color32 = Color32::from_rgb(247, 246, 255);
const MUTED: Color32 = Color32::from_rgb(168, 168, 189);
const VIOLET: Color32 = Color32::from_rgb(128, 78, 237);
const LILAC: Color32 = Color32::from_rgb(192, 164, 255);
const GREEN: Color32 = Color32::from_rgb(85, 222, 174);
const CORAL: Color32 = Color32::from_rgb(255, 144, 156);

pub fn run(
    engine: Engine,
    search: Search,
    initial_category: Option<String>,
    auto_claim: bool,
    category_path: PathBuf,
) -> anyhow::Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([960., 730.])
            .with_min_inner_size([780., 600.]),
        ..Default::default()
    };
    eframe::run_native(
        "Drops",
        options,
        Box::new(move |cc| {
            configure(&cc.egui_ctx);
            #[cfg(target_os = "macos")]
            let sleep_path = category_path.with_file_name("keep-awake.json");
            Ok(Box::new(App {
                engine,
                search,
                view: View {
                    category: CategoryField::restore(category_path, initial_category),
                    claim: auto_claim,
                    #[cfg(target_os = "macos")]
                    keep_awake: std::fs::read(&sleep_path)
                        .ok()
                        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
                        .unwrap_or(false),
                    ..Default::default()
                },
                #[cfg(target_os = "macos")]
                sleep_path,
            }))
        }),
    )
    .map_err(|e| anyhow::anyhow!("Не удалось открыть окно Drops. {e}"))
}

struct App {
    engine: Engine,
    search: Search,
    view: View,
    #[cfg(target_os = "macos")]
    sleep_path: PathBuf,
}

impl eframe::App for App {
    fn update(&mut self, ctx: &Context, _: &mut eframe::Frame) {
        let snapshot = self.engine.snapshot();
        #[cfg(target_os = "macos")]
        let previous = self.view.keep_awake;
        let action = self.view.show(ctx, &snapshot);
        #[cfg(target_os = "macos")]
        {
            if previous != self.view.keep_awake {
                self.view.sleep_save_failed =
                    crate::api::save_json(&self.sleep_path, &self.view.keep_awake).is_err();
            }
            if previous != self.view.keep_awake || matches!(action, Some(Command::Start { .. })) {
                self.engine.keep_awake(self.view.keep_awake);
            }
            self.view.updater.show(ctx);
        }
        if let Some(command) = action {
            if matches!(
                command,
                Command::Start { .. } | Command::Login | Command::Logout
            ) {
                self.view.thumbnails = Thumbnails::default();
            }
            self.engine.send(command);
            ctx.request_repaint();
        }
        self.view.thumbnails.poll(ctx, &self.search.http);
        self.view.category.poll(ctx, &self.search);
        ctx.request_repaint_after(Duration::from_millis(500));
    }
}

fn configure(ctx: &Context) {
    ctx.set_theme(egui::Theme::Dark);
    ctx.style_mut(|style| {
        style.spacing.item_spacing = vec2(10., 8.);
        style.spacing.button_padding = vec2(12., 8.);
        style.spacing.interact_size.y = 26.;
        style.spacing.icon_width = 18.;
        style.spacing.icon_spacing = 8.;
        style
            .text_styles
            .insert(egui::TextStyle::Body, FontId::proportional(15.));
        style.visuals.override_text_color = Some(WHITE);
        style.visuals.panel_fill = BG;
        style.visuals.text_edit_bg_color = Some(BG);
        style.visuals.hyperlink_color = LILAC;
        style.visuals.selection.bg_fill = VIOLET;
        style.visuals.selection.stroke = Stroke::new(1.7_f32, Color32::WHITE);
        let widgets = &mut style.visuals.widgets;
        widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, BORDER);
        widgets.inactive.bg_stroke = Stroke::new(1.0_f32, BORDER);
        widgets.inactive.weak_bg_fill = BORDER;
        widgets.hovered.bg_stroke = Stroke::new(1.0_f32, LILAC);
        widgets.active.bg_stroke = Stroke::new(1.0_f32, LILAC);
        for widget in [
            &mut widgets.inactive,
            &mut widgets.hovered,
            &mut widgets.active,
        ] {
            widget.corner_radius = 8.into();
            widget.fg_stroke = Stroke::new(1.8_f32, WHITE);
        }
    });
}

fn text(s: impl Into<String>, size: f32, color: Color32) -> RichText {
    RichText::new(s).size(size).color(color)
}

fn card() -> Frame {
    Frame::new()
        .inner_margin(18)
        .fill(PANEL)
        .corner_radius(14)
        .stroke(Stroke::new(1.0_f32, BORDER))
}

fn primary(label: &str, width: f32) -> Button<'static> {
    Button::new(text(label, 15., Color32::WHITE).strong())
        .fill(VIOLET)
        .min_size(vec2(width, 42.))
        .corner_radius(9)
}

// A small vector mark that scales with the rest of the UI on high-DPI screens.
fn brand(ui: &mut Ui, size: f32) {
    let (rect, _) = ui.allocate_exact_size(vec2(size, size), Sense::hover());
    let at = |x, y| rect.min + vec2(x, y) * size;
    let painter = ui.painter();
    let mut points = vec![at(0.5, 0.01)];
    for i in 0..=24 {
        let angle = (-36. + i as f32 * 10.5).to_radians();
        points.push(at(0.5, 0.58) + egui::Vec2::angled(angle) * (0.39 * size));
    }
    painter.add(egui::Shape::convex_polygon(points, VIOLET, Stroke::NONE));
    painter.line(
        vec![at(0.32, 0.58), at(0.45, 0.71), at(0.68, 0.48)],
        Stroke::new(size * 0.083, WHITE),
    );
}

fn dot(ui: &mut Ui, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(vec2(10., 10.), Sense::hover());
    ui.painter().circle_filled(rect.center(), 4., color);
}

#[derive(Default)]
struct View {
    category: CategoryField,
    thumbnails: Thumbnails,
    claim: bool,
    copied: Option<Instant>,
    #[cfg(target_os = "macos")]
    keep_awake: bool,
    #[cfg(target_os = "macos")]
    sleep_save_failed: bool,
    #[cfg(target_os = "macos")]
    updater: updater::Updater,
}

impl View {
    fn show(&mut self, ctx: &Context, state: &Snapshot) -> Option<Command> {
        let mut action = None;
        egui::SidePanel::left("controls")
            .resizable(false)
            .exact_width(258.)
            .frame(Frame::new().fill(PANEL).inner_margin(22))
            .show(ctx, |ui| {
                let height = (ui.available_height() - 42.).max(0.);
                ui.allocate_ui(vec2(ui.available_width(), height), |ui| {
                    egui::ScrollArea::vertical()
                        .id_salt("settings")
                        .auto_shrink([false, false])
                        .show(ui, |ui| action = self.controls(ui, state));
                });
                ui.horizontal(|ui| {
                    ui.label(text(
                        concat!("Версия ", env!("CARGO_PKG_VERSION")),
                        13.,
                        MUTED,
                    ));
                    #[cfg(target_os = "macos")]
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        self.updater.button(ui);
                    });
                });
            });

        egui::CentralPanel::default()
            .frame(Frame::new().fill(BG).inner_margin(26))
            .show(ctx, |ui| {
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        if let Some(error) = &state.error {
                            Frame::new()
                                .inner_margin(14)
                                .fill(Color32::from_rgb(57, 33, 46))
                                .corner_radius(9)
                                .show(ui, |ui| {
                                    ui.set_min_width(ui.available_width());
                                    ui.label(text(error, 14., CORAL));
                                });
                            ui.add_space(8.);
                        }

                        if state.account.is_none() || state.device_code.is_some() {
                            action = self.login(ui, state).or(action.take());
                        } else {
                            action = dashboard(ui, state, &mut self.thumbnails).or(action.take());
                        }
                    });
            });
        action
    }

    fn controls(&mut self, ui: &mut Ui, state: &Snapshot) -> Option<Command> {
        let mut action = None;
        ui.horizontal(|ui| {
            brand(ui, 36.);
            ui.label(text("Drops", 26., WHITE).strong());
        });
        ui.add_space(18.);
        ui.label(text("Категория Twitch", 15., WHITE).strong());
        let editing = !state.busy && !state.running && !state.claiming;
        let submit = self.category.show(ui, editing);
        if self.category.save_failed {
            ui.label(text("Не удалось сохранить категорию", 13., CORAL));
        } else {
            ui.label(text("Название игры или ссылка", 13., MUTED));
        }
        ui.add_space(6.);
        ui.add_enabled_ui(editing, |ui| {
            ui.checkbox(&mut self.claim, text("Автосбор наград", 15., WHITE))
                .on_hover_text("Забирать доступные награды выбранной категории.");
        });
        #[cfg(target_os = "macos")]
        {
            use crate::power::Status;
            ui.checkbox(&mut self.keep_awake, text("Не давать Mac уснуть", 15., WHITE))
                .on_hover_text("Действует во время фарма и ожидания следующего дня. Экран может гаснуть, крышку оставьте открытой.");
            let (label, color) = match state.sleep {
                _ if self.sleep_save_failed => ("Настройку не удалось сохранить", CORAL),
                Status::Active if self.keep_awake => ("От сети · автосон отключён", GREEN),
                Status::Battery => ("Без питания · сон разрешён", MUTED),
                Status::Error => ("Не удалось отключить сон", CORAL),
                _ => ("Только при питании от сети", MUTED),
            };
            ui.label(text(label, 13., color));
        }
        ui.add_space(8.);
        let width = ui.available_width();
        ui.vertical_centered(|ui| {
            if state.running {
                let stop = Button::new(text("Остановить", 15., CORAL).strong())
                    .fill(Color32::from_rgb(64, 35, 49))
                    .min_size(vec2(width, 42.));
                if ui.add(stop).clicked() {
                    action = Some(Command::Stop);
                }
            } else {
                let enabled =
                    editing && state.account.is_some() && !self.category.text.trim().is_empty();
                if ui
                    .add_enabled(enabled, primary("Начать фарм", width))
                    .clicked()
                    || enabled && submit
                {
                    action = Some(Command::Start {
                        category: self.category.confirm(),
                        claim: self.claim,
                    });
                }
            }
        });
        ui.add_space(12.);
        ui.separator();
        ui.add_space(6.);
        ui.label(text("Аккаунт Twitch", 14., MUTED));
        if let Some(user) = &state.account {
            ui.horizontal(|ui| {
                dot(ui, GREEN);
                ui.add(Label::new(text(user, 16., WHITE).strong()).truncate());
            });
            ui.hyperlink_to("Инвентарь Twitch", "https://www.twitch.tv/drops/inventory")
                .on_hover_text("Открыть в браузере по умолчанию");
            if ui
                .add_enabled(editing, Button::new("Выйти из аккаунта"))
                .clicked()
            {
                action = Some(Command::Logout);
            }
        } else {
            ui.label(text(
                if state.busy {
                    "Подключение…"
                } else {
                    "Не подключён"
                },
                15.,
                WHITE,
            ));
        }
        action
    }

    fn login(&mut self, ui: &mut Ui, state: &Snapshot) -> Option<Command> {
        let mut action = None;
        let height = if state.busy { 370. } else { 250. };
        ui.add_space(((ui.available_height() - height) * 0.5).max(0.));
        ui.vertical_centered(|ui| {
            brand(ui, 62.);
            ui.add_space(10.);
            if let Some(code) = &state.device_code {
                ui.label(text("Вход по коду Twitch TV", 26., WHITE).strong());
                ui.label(text(
                    "Введите этот код на twitch.tv/activate с любого устройства.",
                    15.,
                    MUTED,
                ));
                ui.label(text(
                    "Подтверждайте только код, который запросили сами.",
                    14.,
                    LILAC,
                ));
                ui.add_space(10.);
                Frame::new()
                    .fill(PANEL)
                    .corner_radius(10)
                    .inner_margin(Margin::symmetric(22, 12))
                    .show(ui, |ui| {
                        ui.label(text(code, 30., LILAC).monospace().extra_letter_spacing(3.));
                    });
                let copied = self
                    .copied
                    .is_some_and(|t| t.elapsed() < Duration::from_secs(2));
                if ui
                    .button(if copied {
                        "Код скопирован"
                    } else {
                        "Скопировать код"
                    })
                    .clicked()
                {
                    ui.ctx().copy_text(code.to_owned());
                    self.copied = Some(Instant::now());
                }
                ui.add_space(6.);
                if ui.add(primary("Открыть Twitch", 192.)).clicked() {
                    ui.ctx()
                        .open_url(egui::OpenUrl::new_tab("https://www.twitch.tv/activate"));
                }
            } else if !state.busy {
                ui.label(text("Подключите Twitch", 27., WHITE).strong());
                ui.label(text(
                    "Войдите по коду Twitch TV, чтобы отслеживать прогресс Drops.",
                    15.,
                    MUTED,
                ));
                ui.add_space(10.);
                if ui.add(primary("Получить код входа", 202.)).clicked() {
                    self.copied = None;
                    action = Some(Command::Login);
                }
                ui.add_space(8.);
                ui.label(text(
                    "Автоматизация может привести к ограничению аккаунта.",
                    13.,
                    MUTED,
                ));
                ui.hyperlink_to(
                    "Условия Twitch",
                    "https://legal.twitch.com/ru/legal/terms-of-service/",
                );
            }
            if state.busy {
                if state.device_code.is_none() {
                    ui.spinner();
                }
                ui.label(text(&state.status, 14., MUTED));
                if ui.add(Button::new("Отмена").frame(false)).clicked() {
                    action = Some(Command::Stop);
                }
            }
        });
        action
    }
}

fn traffic(bytes: u64) -> String {
    match bytes {
        0..=1023 => format!("{bytes} Б"),
        1024..=1048575 => format!("{:.1} КиБ", bytes as f64 / 1024.),
        _ => format!("{:.2} МиБ", bytes as f64 / 1_048_576.),
    }
}

fn check_interval(seconds: u64) -> String {
    match seconds {
        0..60 => format!("{seconds} с"),
        60..3600 => format!("{} мин {:02} с", seconds / 60, seconds % 60),
        _ => format!("{} ч {:02} мин", seconds / 3600, seconds / 60 % 60),
    }
}

fn check_times(state: &Snapshot, now: SystemTime) -> (String, Option<String>) {
    let last = match state.updated {
        None => "пока не было".into(),
        Some(at) => match now.duration_since(at).unwrap_or_default().as_secs() {
            0 => "только что".into(),
            seconds => format!("{} назад", check_interval(seconds)),
        },
    };
    let next = state.running.then(|| {
        let Some(at) = state.next_check else {
            return "—".into();
        };
        let left = at.duration_since(now).unwrap_or_default();
        if left.is_zero() {
            return "идёт сейчас".into();
        }
        // Round the countdown up so it never reads "через 0 с".
        let seconds = left
            .as_secs()
            .saturating_add(u64::from(left.subsec_nanos() > 0));
        format!("через {}", check_interval(seconds))
    });
    (last, next)
}

fn dashboard(ui: &mut Ui, state: &Snapshot, thumbnails: &mut Thumbnails) -> Option<Command> {
    let live = state.running && state.channel.is_some();
    let (badge, color) = if state.error.is_some() {
        ("Ошибка", CORAL)
    } else if live {
        ("Активно", GREEN)
    } else if state.running || state.busy {
        ("Ожидание", LILAC)
    } else {
        ("Остановлено", MUTED)
    };

    ui.horizontal(|ui| {
        ui.label(text("Сессия", 26., WHITE).strong());
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.label(text(badge, 14., color));
            dot(ui, color);
        });
    });
    ui.add_space(8.);
    card().show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        if let Some(channel) = &state.channel {
            ui.label(text(
                if live {
                    "Канал"
                } else {
                    "Последний канал"
                },
                13.,
                MUTED,
            ));
            ui.add(Label::new(text(channel, 23., WHITE).strong()).truncate());
        } else {
            ui.label(text("Канал не выбран", 20., WHITE).strong());
        }
        if !state.category.is_empty() || live {
            ui.horizontal_wrapped(|ui| {
                if !state.category.is_empty() {
                    ui.label(text(&state.category, 16., LILAC));
                }
                if live {
                    ui.label(text(format!("Зрителей — {}", state.viewers), 14., MUTED));
                }
            });
        }
        ui.label(text(&state.status, 14., MUTED));
        ui.add_space(6.);
        ui.separator();
        ui.add_space(6.);
        let (last, next) = check_times(state, SystemTime::now());
        let traffic_column = if next.is_some() { 2 } else { 1 };
        ui.columns(traffic_column + 1, |columns| {
            columns[0].label(text("Последняя проверка", 13., MUTED));
            columns[0].label(text(last, 15., WHITE));
            if let Some(next) = next {
                columns[1].label(text("Следующая проверка", 13., MUTED));
                columns[1].label(text(next, 15., LILAC));
            }
            columns[traffic_column].label(text("Получено данных", 13., MUTED));
            columns[traffic_column]
                .label(text(
                    traffic(state.bytes.saturating_add(thumbnails.bytes)),
                    15.,
                    WHITE,
                ))
                .on_hover_text(format!(
                    "Из них на картинки наград — {}. Без заголовков и служебного трафика.",
                    traffic(thumbnails.bytes)
                ));
        });
    });
    ui.add_space(16.);
    ui.horizontal(|ui| {
        ui.label(text("Награды", 21., WHITE).strong());
        if !state.rewards.is_empty() {
            let claimed = state.rewards.iter().filter(|r| r.claimed).count();
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.label(text(
                    format!("Получено {claimed} из {}", state.rewards.len()),
                    14.,
                    MUTED,
                ));
            });
        }
    });
    if state.rewards.is_empty() && state.other_days.is_empty() {
        ui.label(text(
            if state.running || state.updated.is_some() {
                "Для этой категории пока нет данных о наградах."
            } else {
                "Укажите категорию и начните фарм, чтобы увидеть доступные награды."
            },
            15.,
            MUTED,
        ));
    }
    rewards::show(ui, state, thumbnails)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::campaign::{Day, Period, Window};
    use crate::engine::Reward;

    #[test]
    fn progress_check_timers_follow_the_worker_schedule() {
        let now = SystemTime::UNIX_EPOCH + Duration::from_secs(10_000);
        let mut state = Snapshot::default();
        assert_eq!(check_times(&state, now), ("пока не было".into(), None));
        state.running = true;
        state.updated = Some(now);
        state.next_check = Some(now + Duration::from_secs(85));
        assert_eq!(
            check_times(&state, now),
            ("только что".into(), Some("через 1 мин 25 с".into()))
        );
        let (last, next) = check_times(&state, now + Duration::from_millis(84_900));
        assert_eq!(last, "1 мин 24 с назад");
        assert_eq!(next.as_deref(), Some("через 1 с"));
        for elapsed in [85, 86] {
            let (_, next) = check_times(&state, now + Duration::from_secs(elapsed));
            assert_eq!(next.as_deref(), Some("идёт сейчас"));
        }
        state.running = false;
        assert_eq!(
            check_times(&state, now + Duration::from_secs(3900)),
            ("1 ч 05 мин назад".into(), None)
        );
    }

    #[test]
    fn other_days_are_collapsed_even_without_current_rewards() {
        let ctx = Context::default();
        configure(&ctx);
        let mut thumbnails = Thumbnails::default();
        let state = Snapshot {
            other_days: vec![Day {
                campaign: "Winter Drops day 6".into(),
                window: Window {
                    campaign_id: "day6".into(),
                    ..Default::default()
                },
                period: Period::Upcoming,
                rewards: vec![Reward {
                    name: "Hidden reward".into(),
                    required: 60,
                    ..Default::default()
                }],
            }]
            .into(),
            ..Default::default()
        };
        let output = ctx.run(Default::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                assert!(dashboard(ui, &state, &mut thumbnails).is_none());
            });
        });
        let visible = |label: &str| {
            output.shapes.iter().any(|s| {
                matches!(
                    &s.shape, egui::Shape::Text(t) if t.galley.text() == label
                )
            })
        };
        assert!(visible("Другие дни") && visible("Winter Drops day 6"));
        assert!(!visible("Hidden reward") && !visible("Забрать все"));
    }

    #[test]
    fn reward_grid_reflows_and_groups_campaigns() {
        let mut rewards = vec![
            Reward {
                name: "Common".into(),
                campaign: "Winter Drops".into(),
                current: 55,
                required: 60,
                ..Default::default()
            };
            4
        ];
        for claimed in [false, true] {
            rewards.push(Reward {
                name: "Длинное название награды ".repeat(4),
                campaign: "Bonus".into(),
                current: 60,
                required: 60,
                claim_id: (!claimed).then(|| "available".into()),
                claimed,
                ..Default::default()
            });
        }
        let state = Snapshot {
            rewards,
            ..Default::default()
        };
        let mut thumbnails = Thumbnails::default();
        for (width, columns) in [(470., 2), (650., 3)] {
            let ctx = Context::default();
            configure(&ctx);
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    vec2(width, 600.),
                )),
                ..Default::default()
            };
            let output = ctx.run(input, |ctx| {
                egui::CentralPanel::default()
                    .frame(Frame::NONE)
                    .show(ctx, |ui| {
                        assert!(rewards::show(ui, &state, &mut thumbnails).is_none());
                        assert!(ui.min_rect().width() <= width + 1.);
                    });
            });
            let positions = |label: &str| {
                output
                    .shapes
                    .iter()
                    .filter_map(|s| match &s.shape {
                        egui::Shape::Text(t) if t.galley.text() == label => Some(t.pos),
                        _ => None,
                    })
                    .collect::<Vec<_>>()
            };
            for label in [
                "Winter Drops",
                "Bonus",
                "Забрать",
                "Получено",
                "Забрать все",
            ] {
                assert_eq!(positions(label).len(), 1, "{label}");
            }
            let rings = positions("91%");
            assert_eq!(rings.len(), 4);
            assert!(
                rings[..columns]
                    .windows(2)
                    .all(|w| w[0].x < w[1].x && w[0].y == w[1].y)
            );
            assert_eq!(rings[columns].x, rings[0].x);
            assert!(rings[columns].y > rings[0].y);
        }
    }

    #[test]
    fn login_and_progress_render_without_side_effects() {
        let ctx = Context::default();
        configure(&ctx);
        let mut view = View::default();
        let login = Snapshot {
            busy: true,
            device_code: Some("TESTCODE".into()),
            ..Default::default()
        };
        let active = Snapshot {
            account: Some("viewer".into()),
            running: true,
            channel: Some("example_channel".into()),
            category: "Rust".into(),
            rewards: vec![Reward {
                name: "Награда".into(),
                campaign: "Кампания".into(),
                current: 15,
                required: 60,
                ..Default::default()
            }],
            ..Default::default()
        };
        for (snapshot, labels) in [
            (login, ["TESTCODE", "Открыть Twitch"]),
            (active, ["example_channel", "25%"]),
        ] {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    vec2(780., 600.),
                )),
                ..Default::default()
            };
            let output = ctx.run(input, |ctx| {
                assert!(view.show(ctx, &snapshot).is_none());
            });
            assert!(output.platform_output.commands.is_empty());
            for expected in labels {
                assert!(
                    output.shapes.iter().any(|s| matches!(
                        &s.shape, egui::Shape::Text(t) if t.galley.text() == expected
                    )),
                    "missing label {expected}"
                );
            }
        }
    }
}
