//! Native desktop client. Networking and reward image decoding run off the UI thread.
use std::{
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant, SystemTime},
};

use eframe::egui::{
    self, Button, Color32, Context, FontFamily, FontId, Frame, Label, Margin, RichText, Sense,
    Stroke, Ui, vec2,
};

mod category;
mod icon;
mod rewards;
mod session;
mod sidebar;
mod thumbnails;
#[cfg(any(target_os = "macos", windows))]
mod updater;
use crate::engine::{Command, Engine, Snapshot};
use crate::search::Search;
use category::CategoryField;
use icon::Icon;
use thumbnails::Thumbnails;

const BG: Color32 = Color32::from_rgb(23, 23, 30);
const SIDEBAR: Color32 = Color32::from_rgb(15, 15, 21);
const PANEL: Color32 = Color32::from_rgb(32, 32, 42);
const RAISED: Color32 = Color32::from_rgb(42, 42, 54);
const BORDER: Color32 = Color32::from_rgb(58, 58, 72);
const WHITE: Color32 = Color32::from_rgb(246, 246, 253);
const MUTED: Color32 = Color32::from_rgb(175, 175, 195);
const VIOLET: Color32 = Color32::from_rgb(132, 74, 240);
const LILAC: Color32 = Color32::from_rgb(190, 168, 255);
const GREEN: Color32 = Color32::from_rgb(90, 222, 183);
const CORAL: Color32 = Color32::from_rgb(255, 142, 162);
const VERSION_LABEL: &str = concat!("Версия ", env!("CARGO_PKG_VERSION"));
const ICON_PNG: &[u8] = include_bytes!("../assets/drops.png");

pub fn run(
    engine: Engine,
    search: Search,
    initial_category: Option<String>,
    auto_claim: bool,
    category_path: PathBuf,
) -> anyhow::Result<()> {
    let icon = Arc::new(eframe::icon_data::from_png_bytes(ICON_PNG)?);
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_icon(icon.clone())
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
                    ..View::new(&cc.egui_ctx, &icon)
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
        }
        #[cfg(any(target_os = "macos", windows))]
        self.view.updater.show(ctx);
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
    let mut fonts = egui::FontDefinitions::default();
    let fallback = fonts.families[&FontFamily::Proportional].clone();
    for (family, name, data) in [
        (
            FontFamily::Proportional,
            "Inter",
            &include_bytes!("../assets/inter/Inter-Regular.ttf")[..],
        ),
        (
            semibold(),
            "Inter SemiBold",
            &include_bytes!("../assets/inter/Inter-SemiBold.ttf")[..],
        ),
    ] {
        fonts
            .font_data
            .insert(name.into(), egui::FontData::from_static(data).into());
        let mut names = fallback.clone();
        names.insert(0, name.into());
        fonts.families.insert(family, names);
    }
    ctx.set_fonts(fonts);
    ctx.style_mut(|style| {
        style.spacing.item_spacing = vec2(10., 8.);
        style.spacing.button_padding = vec2(12., 8.);
        style.spacing.interact_size.y = 26.;
        style.spacing.icon_width = 18.;
        style.spacing.icon_spacing = 8.;
        style
            .text_styles
            .insert(egui::TextStyle::Body, FontId::proportional(15.));
        style
            .text_styles
            .insert(egui::TextStyle::Button, heading_font(14.));
        style.visuals.override_text_color = Some(WHITE);
        style.visuals.weak_text_color = Some(MUTED);
        style.visuals.panel_fill = BG;
        style.visuals.text_edit_bg_color = Some(RAISED);
        style.visuals.hyperlink_color = LILAC;
        style.visuals.selection.bg_fill = VIOLET;
        style.visuals.selection.stroke = Stroke::new(1.5_f32, LILAC);
        style.visuals.interact_cursor = Some(egui::CursorIcon::PointingHand);
        let widgets = &mut style.visuals.widgets;
        widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, BORDER);
        widgets.inactive.bg_stroke = Stroke::NONE;
        widgets.inactive.weak_bg_fill = RAISED;
        widgets.hovered.weak_bg_fill = BORDER;
        widgets.active.weak_bg_fill = BORDER.lerp_to_gamma(VIOLET, 0.3);
        widgets.hovered.bg_stroke = Stroke::new(1.0_f32, LILAC);
        widgets.active.bg_stroke = Stroke::new(1.0_f32, LILAC);
        for widget in [
            &mut widgets.inactive,
            &mut widgets.hovered,
            &mut widgets.active,
        ] {
            widget.corner_radius = 24.into();
            widget.expansion = 0.;
            widget.fg_stroke = Stroke::new(1.8_f32, WHITE);
        }
    });
}

fn text(s: impl Into<String>, size: f32, color: Color32) -> RichText {
    RichText::new(s).size(size).color(color)
}

fn heading_font(size: f32) -> FontId {
    FontId::new(size, semibold())
}

fn semibold() -> FontFamily {
    FontFamily::Name("semibold".into())
}

fn title(s: impl Into<String>, size: f32, color: Color32) -> RichText {
    RichText::new(s).font(heading_font(size)).color(color)
}

fn primary(label: &str, width: f32) -> Button<'static> {
    Button::new(title(label, 15., Color32::WHITE))
        .fill(VIOLET)
        .min_size(vec2(width, 42.))
        .corner_radius(22)
}

fn version_label(ui: &mut Ui) {
    let response = ui
        .add(Label::new(text(VERSION_LABEL, 13., MUTED)).sense(Sense::click()))
        .on_hover_text("О Drops и лицензия шрифта");
    egui::Popup::from_toggle_button_response(&response)
        .width(380.)
        .show(|ui| {
            ui.label(title(
                concat!("Drops ", env!("CARGO_PKG_VERSION")),
                17.,
                WHITE,
            ));
            ui.hyperlink_to("Шрифт Inter", "https://rsms.me/inter/");
            egui::ScrollArea::vertical()
                .max_height(250.)
                .show(ui, |ui| {
                    ui.label(text(
                        include_str!("../assets/inter/LICENSE.txt"),
                        13.,
                        MUTED,
                    ));
                });
        });
}

struct View {
    brand: egui::TextureHandle,
    category: CategoryField,
    thumbnails: Thumbnails,
    claim: bool,
    copied: Option<Instant>,
    #[cfg(target_os = "macos")]
    keep_awake: bool,
    #[cfg(target_os = "macos")]
    sleep_save_failed: bool,
    #[cfg(any(target_os = "macos", windows))]
    updater: updater::Updater,
}

impl View {
    fn new(ctx: &Context, icon: &egui::IconData) -> Self {
        let size = [icon.width as usize, icon.height as usize];
        let brand = ctx.load_texture(
            "drops-icon",
            egui::ColorImage::from_rgba_unmultiplied(size, &icon.rgba),
            egui::TextureOptions::LINEAR.with_mipmap_mode(Some(egui::TextureFilter::Linear)),
        );
        Self {
            brand,
            category: CategoryField::default(),
            thumbnails: Thumbnails::default(),
            claim: false,
            copied: None,
            #[cfg(target_os = "macos")]
            keep_awake: false,
            #[cfg(target_os = "macos")]
            sleep_save_failed: false,
            #[cfg(any(target_os = "macos", windows))]
            updater: updater::Updater::default(),
        }
    }

    fn brand(&self, ui: &mut Ui, size: f32) {
        let (rect, _) = ui.allocate_exact_size(vec2(size, size), Sense::hover());
        // Let the app icon's transparent margins extend into the existing spacing.
        egui::Image::from_texture(&self.brand).paint_at(ui, rect.expand(size * 0.1));
    }

    fn show(&mut self, ctx: &Context, state: &Snapshot) -> Option<Command> {
        let mut action = None;
        egui::SidePanel::left("controls")
            .resizable(false)
            .exact_width(274.)
            .frame(
                Frame::new()
                    .fill(SIDEBAR)
                    .inner_margin(Margin::symmetric(15, 18)),
            )
            .show(ctx, |ui| {
                ui.visuals_mut().disabled_alpha = 0.74;
                let height = (ui.available_height() - 32. - ui.spacing().item_spacing.y).max(0.);
                ui.allocate_ui(vec2(ui.available_width(), height), |ui| {
                    egui::ScrollArea::vertical()
                        .id_salt("settings")
                        .auto_shrink([false, false])
                        .show(ui, |ui| action = self.controls(ui, state));
                });
                #[cfg(any(target_os = "macos", windows))]
                self.updater.footer(ui);
                #[cfg(not(any(target_os = "macos", windows)))]
                version_label(ui);
            });

        egui::CentralPanel::default()
            .frame(Frame::new().fill(BG).inner_margin(24))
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

    fn login(&mut self, ui: &mut Ui, state: &Snapshot) -> Option<Command> {
        let mut action = None;
        let height = if state.busy { 410. } else { 290. };
        ui.add_space(((ui.available_height() - height) * 0.5).max(0.));
        ui.vertical_centered(|ui| {
            let center = ui.available_rect_before_wrap().center_top() + vec2(0., 48.);
            let painter = ui.painter();
            for i in 0..18 {
                let radius = 40. + i as f32 * 2.5;
                painter.circle_filled(center, radius, VIOLET.gamma_multiply(0.012));
            }
            for (x, y, r) in [
                (-58., -13., 5.),
                (-49., 27., 2.),
                (50., -30., 3.),
                (62., 9., 5.),
            ] {
                let c = center + vec2(x, y);
                for d in [vec2(r, 0.), vec2(0., r)] {
                    painter.line_segment([c - d, c + d], Stroke::new(1.5_f32, LILAC));
                }
            }
            ui.add_space(14.);
            self.brand(ui, 68.);
            ui.add_space(10.);
            if let Some(code) = &state.device_code {
                ui.label(title("Вход по коду Twitch TV", 26., WHITE));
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
                    .fill(PANEL.lerp_to_gamma(VIOLET, 0.12))
                    .stroke(Stroke::new(1.0_f32, BORDER.lerp_to_gamma(VIOLET, 0.35)))
                    .corner_radius(14)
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
                ui.label(title("Подключите Twitch", 27., WHITE));
                ui.label(text(
                    "Войдите по коду, чтобы следить за прогрессом наград.",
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
    session::show(ui, state, thumbnails.bytes);
    ui.add_space(16.);
    rewards::show(ui, state, thumbnails)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::campaign::{Day, Period, Window};
    use crate::engine::Reward;

    #[test]
    fn sidebar_controls_work_at_minimum_window_size() {
        use egui::{Event, PointerButton, Pos2, RawInput, Rect, Shape};
        let ctx = Context::default();
        configure(&ctx);
        let mut view = View::new(&ctx, &eframe::icon_data::from_png_bytes(ICON_PNG).unwrap());
        view.category.text = "Escape from Tarkov".into();
        let mut state = Snapshot {
            account: Some("a_long_twitch_username".into()),
            ..Default::default()
        };
        let mut frame = |state: &Snapshot, events| {
            let mut action = None;
            let out = ctx.run(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(780., 600.))),
                    events,
                    ..Default::default()
                },
                |ctx| action = view.show(ctx, state),
            );
            (out, action)
        };
        let mut click = |state: &Snapshot, label: &str| {
            let (out, _) = frame(state, vec![]);
            let pos = out
                .shapes
                .iter()
                .find_map(|s| match &s.shape {
                    Shape::Text(t) if t.galley.text() == label => {
                        Some(t.visual_bounding_rect().center())
                    }
                    _ => None,
                })
                .expect("missing control");
            let button = |pressed| Event::PointerButton {
                pos,
                pressed,
                button: PointerButton::Primary,
                modifiers: Default::default(),
            };
            frame(
                state,
                vec![Event::PointerMoved(pos), button(true), button(false)],
            )
            .1
        };
        assert!(click(&state, "Автосбор наград").is_none());
        assert!(
            matches!(click(&state, "Начать фарм"), Some(Command::Start { category, claim: true }) if category == "Escape from Tarkov")
        );
        state.running = true;
        assert!(click(&state, "Автосбор наград").is_none());
        assert!(matches!(click(&state, "Остановить"), Some(Command::Stop)));
        assert!(view.claim);
    }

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
        let icon = eframe::icon_data::from_png_bytes(ICON_PNG).unwrap();
        assert_eq!((icon.width, icon.height), (512, 512));
        assert_eq!(icon.rgba[3], 0);
        let mut view = View::new(&ctx, &icon);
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
