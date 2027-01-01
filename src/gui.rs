//! Native desktop client. Networking and reward image decoding run off the UI thread.
use std::{
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant, SystemTime},
};

use eframe::egui::{
    self, Color32, Context, FontFamily, FontId, Frame, Id, Key, Modifiers, Popup, Rect, RichText,
    ScrollArea, Shadow, Stroke, Ui, UiBuilder, Vec2, emath::easing, pos2, vec2,
};
use serde::{Deserialize, Serialize};

mod catalog;
mod category;
mod channels;
mod games;
mod icon;
#[cfg(any(target_os = "macos", windows))]
mod indicator;
mod login;
#[cfg(any(target_os = "macos", windows))]
mod notifications;
mod recovery;
mod rewards;
mod session;
mod settings;
mod sidebar;
#[cfg(any(target_os = "macos", windows))]
mod startup;
mod thumbnails;
#[cfg(any(target_os = "macos", windows))]
mod updater;
mod widgets;
mod window;
use crate::api;
use crate::engine::{Command, Engine, Snapshot};
use crate::search::Search;
use category::CategoryField;
use games::Games;
use icon::Icon;
use thumbnails::Thumbnails;
use window::Strip;

const TWITCH_BG: Color32 = Color32::from_rgb(14, 14, 16);
const TWITCH_PANEL: Color32 = Color32::from_rgb(31, 31, 35);
const TWITCH_LINE: Color32 = Color32::from_rgb(48, 48, 54);
const TWITCH_TEXT: Color32 = Color32::from_rgb(191, 148, 255);
const TWITCH: Color32 = Color32::from_rgb(145, 71, 255);
const BG: Color32 = Color32::from_rgb(23, 23, 30);
const SIDEBAR: Color32 = Color32::from_rgb(34, 34, 45);
const PANEL: Color32 = Color32::from_rgb(31, 31, 40);
const RAISED: Color32 = Color32::from_rgb(45, 45, 58);
const BORDER: Color32 = Color32::from_rgb(62, 62, 77);
const LINE: Color32 = Color32::from_rgb(46, 46, 59);
const WHITE: Color32 = Color32::from_rgb(246, 246, 253);
const MUTED: Color32 = Color32::from_rgb(175, 175, 195);
const FAINT: Color32 = Color32::from_rgb(142, 142, 163);
const VIOLET: Color32 = Color32::from_rgb(132, 74, 240);
const LILAC: Color32 = Color32::from_rgb(190, 168, 255);
const GREEN: Color32 = Color32::from_rgb(90, 222, 183);
const CORAL: Color32 = Color32::from_rgb(255, 142, 162);
const VERSION: &str = env!("CARGO_PKG_VERSION");
const ICON_PNG: &[u8] = include_bytes!("../assets/drops.png");

pub fn run(
    engine: Engine,
    search: Search,
    initial_category: Option<String>,
    auto_claim: bool,
    category_path: PathBuf,
    #[cfg(any(target_os = "macos", windows))] background: bool,
) -> anyhow::Result<()> {
    let icon = Arc::new(eframe::icon_data::from_png_bytes(ICON_PNG)?);
    let options = eframe::NativeOptions {
        viewport: window::viewport(egui::ViewportBuilder::default().with_icon(icon.clone())),
        ..Default::default()
    };
    eframe::run_native(
        "Drops",
        options,
        Box::new(move |cc| {
            configure(&cc.egui_ctx);
            // The page is always dark, so the window around it should be too.
            let theme = egui::ViewportCommand::SetTheme(egui::SystemTheme::Dark);
            cc.egui_ctx.send_viewport_cmd(theme);
            #[cfg(any(target_os = "macos", windows))]
            window::place(cc);
            #[cfg(windows)]
            window::shadow(cc);
            let path = category_path.with_file_name("interface.json");
            #[cfg(target_os = "macos")]
            let sleep_path = category_path.with_file_name("keep-awake.json");
            let explicit_category = initial_category.is_some();
            let mut view = View {
                category: CategoryField::restore(category_path, initial_category),
                #[cfg(target_os = "macos")]
                keep_awake: load(&sleep_path).unwrap_or(false),
                ..View::new(&cc.egui_ctx, &icon)
            };
            #[cfg(any(target_os = "macos", windows))]
            match startup::enabled() {
                Ok(value) => view.autostart = value,
                Err(error) => view.startup_error = Some(format!("{error:#}")),
            }
            view.restore(load(&path));
            view.claim |= auto_claim;
            let saved = view.saved();
            if explicit_category {
                view.clear_session();
            }
            Ok(Box::new(App {
                #[cfg(any(target_os = "macos", windows))]
                background,
                #[cfg(any(target_os = "macos", windows))]
                _indicator: indicator::attach(cc, &engine, view.notifications.enabled.clone()),
                engine,
                search,
                saved,
                view,
                path,
                #[cfg(target_os = "macos")]
                sleep_path,
                #[cfg(target_os = "macos")]
                toolbar: window::Toolbar::attach(cc),
            }))
        }),
    )
    .map_err(|e| anyhow::anyhow!("Не удалось открыть окно Drops. {e}"))
}

fn load<T: serde::de::DeserializeOwned>(path: &std::path::Path) -> Option<T> {
    serde_json::from_slice(&std::fs::read(path).ok()?).ok()
}

/// Kept between launches in `interface.json`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Saved {
    #[cfg(any(target_os = "macos", windows))]
    notifications: bool,
    #[cfg(any(target_os = "macos", windows))]
    close_to_tray: bool,
    auto_claim: bool,
    restore_session: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    session: Option<recovery::Session>,
    sidebar: bool,
    games: Vec<games::Entry>,
    channels: channels::Choices,
}

impl Default for Saved {
    fn default() -> Self {
        Self {
            #[cfg(any(target_os = "macos", windows))]
            notifications: false,
            #[cfg(any(target_os = "macos", windows))]
            close_to_tray: false,
            auto_claim: false,
            restore_session: true,
            session: None,
            sidebar: true,
            games: Vec::new(),
            channels: channels::Choices::default(),
        }
    }
}

struct App {
    engine: Engine,
    #[cfg(any(target_os = "macos", windows))]
    background: bool,
    #[cfg(any(target_os = "macos", windows))]
    _indicator: indicator::Registration,
    search: Search,
    view: View,
    saved: Saved,
    path: PathBuf,
    #[cfg(target_os = "macos")]
    sleep_path: PathBuf,
    #[cfg(target_os = "macos")]
    toolbar: Option<window::Toolbar>,
}

impl App {
    fn send(&mut self, command: Command, running: bool) {
        match command {
            Command::Start { .. } => {
                // Interrupt the previous game first. Otherwise the switch would
                // wait until all of its pending requests are done.
                if running {
                    self.engine.send(Command::Stop);
                }
                self.view.thumbnails.bytes = 0;
                #[cfg(target_os = "macos")]
                self.engine.keep_awake(self.view.keep_awake);
            }
            Command::Login | Command::Logout => self.view.thumbnails = Thumbnails::default(),
            _ => {}
        }
        self.engine.send(self.view.channels.prepare(command));
    }
}

// Let eframe show the first frame and the worker restore the saved login.
// A failed sign-in consumes the launch request too, so a later manual login
// can never make the window disappear unexpectedly.
#[cfg(any(target_os = "macos", windows))]
fn take_background(pending: &mut bool, frame: u64, state: &Snapshot) -> bool {
    frame > 0 && !state.busy && std::mem::take(pending) && state.account.is_some()
}

impl eframe::App for App {
    fn update(&mut self, ctx: &Context, _: &mut eframe::Frame) {
        #[cfg(target_os = "macos")]
        if let Some(toolbar) = &mut self.toolbar {
            toolbar.sync(ctx.input(|i| i.viewport().fullscreen.unwrap_or(false)));
        }
        let snapshot = self.engine.snapshot();
        let claim = self.view.claim;
        #[cfg(target_os = "macos")]
        let awake = self.view.keep_awake;
        #[cfg(any(target_os = "macos", windows))]
        let autostart = self.view.autostart;
        let resume = self.view.resume_session(&snapshot);
        let action = self.view.show(ctx, &snapshot).or(resume);
        if let Some(command) = &action {
            self.view.remember_command(command, &snapshot);
        }
        #[cfg(any(target_os = "macos", windows))]
        if autostart != self.view.autostart {
            self.view.startup_error =
                startup::set_enabled(self.view.autostart)
                    .err()
                    .map(|error| {
                        self.view.autostart = autostart;
                        format!("{error:#}")
                    });
        }
        #[cfg(target_os = "macos")]
        if awake != self.view.keep_awake {
            self.view.sleep_save_failed =
                api::save_json(&self.sleep_path, &self.view.keep_awake).is_err();
            self.engine.keep_awake(self.view.keep_awake);
        }
        if claim != self.view.claim && snapshot.running {
            self.engine.send(Command::AutoClaim(self.view.claim));
        }
        let saved = self.view.saved();
        if saved != self.saved {
            self.view.save_failed = api::save_json(&self.path, &saved).is_err();
            self.saved = saved;
        }
        #[cfg(any(target_os = "macos", windows))]
        {
            self.view.updater.show(ctx);
            let background =
                take_background(&mut self.background, ctx.cumulative_frame_nr(), &snapshot);
            indicator::handle_window(
                ctx,
                self.view.close_to_tray,
                background,
                self.view.updater.restarting(),
            );
        }
        if let Some(command) = action {
            self.send(command, snapshot.running);
            ctx.request_repaint();
        } else if self.view.page == Page::New && self.view.catalog.request_due(&snapshot) {
            self.engine.send(Command::LoadGames);
        }
        self.view.thumbnails.poll(ctx, &self.search.http);
        self.view.category.poll(ctx, &self.search);
        self.view.channels.poll(ctx, &self.search, &snapshot);
        self.view.games.poll(ctx, &self.search);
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
        style.spacing.menu_margin = 9.into();
        style
            .text_styles
            .insert(egui::TextStyle::Body, FontId::proportional(14.));
        style
            .text_styles
            .insert(egui::TextStyle::Button, heading_font(14.));
        // Labels are part of the controls here. Only errors are worth copying.
        style.interaction.selectable_labels = false;
        let visuals = &mut style.visuals;
        visuals.override_text_color = Some(WHITE);
        visuals.weak_text_color = Some(MUTED);
        visuals.panel_fill = BG;
        visuals.window_fill = RAISED;
        visuals.window_stroke = Stroke::new(1.0_f32, BORDER);
        visuals.menu_corner_radius = 10.into();
        visuals.popup_shadow = Shadow {
            offset: [0, 6],
            blur: 20,
            spread: 0,
            color: Color32::from_black_alpha(90),
        };
        visuals.text_edit_bg_color = Some(RAISED);
        visuals.hyperlink_color = LILAC;
        visuals.selection.bg_fill = VIOLET;
        visuals.selection.stroke = Stroke::new(1.5_f32, LILAC);
        visuals.interact_cursor = Some(egui::CursorIcon::PointingHand);
        let widgets = &mut visuals.widgets;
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
            widget.corner_radius = 9.into();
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

/// How a shortcut is written on this system.
fn shortcut(key: &str) -> String {
    if cfg!(target_os = "macos") {
        format!("⌘{key}")
    } else {
        format!("Ctrl+{key}")
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Page {
    New,
    Session,
    Settings,
}

struct View {
    brand: egui::TextureHandle,
    page: Page,
    /// Slug of the game started last. The engine may still be catching up.
    active: Option<String>,
    sidebar: bool,
    category: CategoryField,
    catalog: catalog::Catalog,
    games: Games,
    channels: channels::Channels,
    thumbnails: Thumbnails,
    claim: bool,
    restore_session: bool,
    session: Option<recovery::Session>,
    resume_pending: bool,
    copied: Option<Instant>,
    /// Input that can't be started and the reason.
    problem: Option<(String, String)>,
    /// A field or a menu was in use, so Esc belongs to it.
    engaged: bool,
    save_failed: bool,
    #[cfg(target_os = "macos")]
    keep_awake: bool,
    #[cfg(target_os = "macos")]
    sleep_save_failed: bool,
    #[cfg(any(target_os = "macos", windows))]
    updater: updater::Updater,
    #[cfg(any(target_os = "macos", windows))]
    notifications: notifications::Preferences,
    #[cfg(any(target_os = "macos", windows))]
    autostart: bool,
    #[cfg(any(target_os = "macos", windows))]
    close_to_tray: bool,
    #[cfg(any(target_os = "macos", windows))]
    startup_error: Option<String>,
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
            page: Page::New,
            active: None,
            sidebar: true,
            category: CategoryField::default(),
            catalog: catalog::Catalog::default(),
            games: Games::default(),
            channels: channels::Channels::default(),
            thumbnails: Thumbnails::default(),
            claim: false,
            restore_session: true,
            session: None,
            resume_pending: false,
            copied: None,
            problem: None,
            engaged: false,
            save_failed: false,
            #[cfg(target_os = "macos")]
            keep_awake: false,
            #[cfg(target_os = "macos")]
            sleep_save_failed: false,
            #[cfg(any(target_os = "macos", windows))]
            updater: updater::Updater::default(),
            #[cfg(any(target_os = "macos", windows))]
            notifications: notifications::Preferences::default(),
            #[cfg(any(target_os = "macos", windows))]
            autostart: false,
            #[cfg(any(target_os = "macos", windows))]
            close_to_tray: false,
            #[cfg(any(target_os = "macos", windows))]
            startup_error: None,
        }
    }

    fn restore(&mut self, saved: Option<Saved>) {
        let first = saved.is_none();
        let saved = saved.unwrap_or_default();
        self.claim = saved.auto_claim;
        #[cfg(any(target_os = "macos", windows))]
        {
            self.notifications.set(saved.notifications);
            self.close_to_tray = saved.close_to_tray;
        }
        self.restore_session = saved.restore_session;
        self.session = saved.session.filter(|_| self.restore_session);
        self.resume_pending = self.session.is_some();
        self.sidebar = saved.sidebar;
        self.games = Games::restore(saved.games);
        self.channels.choices = saved.channels;
        // Older versions remembered only the last game.
        if first && let Some(game) = self.category.selected() {
            self.games.add(game.clone());
        }
    }

    fn saved(&self) -> Saved {
        Saved {
            auto_claim: self.claim,
            #[cfg(any(target_os = "macos", windows))]
            notifications: self.notifications.is_enabled(),
            restore_session: self.restore_session,
            session: self.session.clone().filter(|_| self.restore_session),
            #[cfg(any(target_os = "macos", windows))]
            close_to_tray: self.close_to_tray,
            sidebar: self.sidebar,
            games: self.games.list.clone(),
            channels: self.channels.choices.clone(),
        }
    }

    fn brand(&self, ui: &Ui, center: egui::Pos2, size: f32) {
        // The icon has transparent margins of its own.
        let rect = Rect::from_center_size(center, Vec2::splat(size * 1.2));
        egui::Image::from_texture(&self.brand).paint_at(ui, rect);
    }

    fn new_game(&mut self) {
        self.page = Page::New;
        self.category.clear();
        self.catalog.show_games();
    }

    fn show(&mut self, ctx: &Context, state: &Snapshot) -> Option<Command> {
        let strip = Strip::new(ctx);
        let signed_in = state.account.is_some() && state.device_code.is_none();
        if signed_in {
            self.keys(ctx);
        } else {
            self.active = None;
            self.catalog = catalog::Catalog::default();
            self.page = Page::New;
        }
        let mut action = None;
        let background = if signed_in && matches!(self.page, Page::New | Page::Session) {
            TWITCH_BG
        } else {
            BG
        };
        egui::CentralPanel::default()
            .frame(Frame::new().fill(background))
            .show(ctx, |ui| {
                let area = ui.max_rect();
                action = if signed_in {
                    // Don't show the previous game's rewards under the new title
                    // while the engine is finishing its last request.
                    let starting = self.active.as_ref().is_some_and(|slug| {
                        *slug != state.slug && (state.running || state.error.is_none())
                    });
                    if starting {
                        let state = Snapshot {
                            account: state.account.clone(),
                            running: true,
                            status: "Запускаю фарм…".into(),
                            ..Default::default()
                        };
                        self.pages(ui, strip, &state)
                    } else {
                        self.pages(ui, strip, state)
                    }
                } else {
                    self.login(ui, strip, state)
                };
                window::captions(ui, area);
                window::borders(ui, area);
            });
        self.engaged = ctx.memory(|m| m.focused().is_some()) || Popup::is_any_open(ctx);
        action
    }

    fn keys(&mut self, ctx: &Context) {
        let pressed = |modifiers, key| ctx.input_mut(|i| i.consume_key(modifiers, key));
        if pressed(Modifiers::COMMAND, Key::K) {
            self.new_game();
        }
        if pressed(Modifiers::COMMAND, Key::Comma) {
            self.page = Page::Settings;
        }
        if pressed(Modifiers::COMMAND, Key::B) {
            self.sidebar = !self.sidebar;
        }
        if !self.engaged && self.page != Page::Session && pressed(Modifiers::NONE, Key::Escape) {
            self.page = if self.active.is_some() {
                Page::Session
            } else {
                Page::New
            };
        }
    }

    /// The sidebar slides over the edge of the page, and the button for it stays put.
    fn pages(&mut self, ui: &mut Ui, strip: Strip, state: &Snapshot) -> Option<Command> {
        let area = ui.max_rect();
        let shown = ui.ctx().animate_bool_with_time_and_easing(
            Id::new("sidebar"),
            self.sidebar,
            0.2,
            easing::cubic_out,
        );
        let edge = area.left() + sidebar::WIDTH * shown;
        let main = Rect::from_min_max(pos2(edge, area.top()), area.max);
        let mut action = {
            let mut ui = ui.new_child(UiBuilder::new().id_salt("page").max_rect(main));
            ui.shrink_clip_rect(main);
            self.page(&mut ui, strip, state)
        };
        if shown > 0. {
            let side = Rect::from_min_max(
                pos2(edge - sidebar::WIDTH, area.top()),
                pos2(edge, area.bottom()),
            );
            let mut ui = ui.new_child(UiBuilder::new().id_salt("sidebar").max_rect(side));
            ui.shrink_clip_rect(side);
            action = self.sidebar(&mut ui, strip, state).or(action);
        }
        let spot = Rect::from_center_size(
            area.left_top() + vec2(strip.leading + 14., strip.center),
            Vec2::splat(28.),
        );
        let label = if self.sidebar {
            "Скрыть боковую панель"
        } else {
            "Показать боковую панель"
        };
        let toggle = widgets::inside(ui, spot, widgets::from_left(), |ui| {
            widgets::icon_button(ui, Icon::Sidebar, &format!("{label}  {}", shortcut("B")))
        });
        if toggle.clicked() {
            self.sidebar = !self.sidebar;
        }
        action
    }

    fn page(&mut self, ui: &mut Ui, strip: Strip, state: &Snapshot) -> Option<Command> {
        let area = ui.max_rect();
        if self.page == Page::Session && self.active.is_none() {
            self.page = Page::New;
        }
        let top_pad = if self.page == Page::Session { 12. } else { 0. };
        let (bar, body) = area.split_top_bottom_at_y(area.top() + top_pad + strip.height);
        window::drag(ui, bar);
        let mut action = None;
        if self.page == Page::Session {
            // Stay clear of the sidebar button and the window buttons.
            let margin = ((area.width() - 780.) / 2.).max(24.);
            let left =
                (area.left() + margin).max(ui.ctx().content_rect().left() + strip.leading + 40.);
            let right = bar.right() - (strip.trailing + 12.).max(margin);
            let y = bar.top() + top_pad + strip.center;
            let bar = Rect::from_min_max(pos2(left, y - 16.), pos2(right, y + 16.));
            action = widgets::inside(ui, bar, widgets::from_right(), |ui| {
                self.session_bar(ui, state)
            });
        }
        let page = self.page;
        ui.scope_builder(UiBuilder::new().id_salt(page as u8).max_rect(body), |ui| {
            let divider = Stroke::new(1.0_f32, LINE);
            let scroll = ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    // ScrollArea adds a paint margin that would bleed into the fixed header.
                    ui.shrink_clip_rect(body.with_min_y(body.top() + divider.width));
                    let width: f32 = match page {
                        Page::Session => 780.,
                        Page::New => catalog::width(body.height()),
                        Page::Settings => 640.,
                    };
                    let width = width.min(ui.available_width() - 48.);
                    let column = Rect::from_center_size(
                        ui.max_rect().center(),
                        vec2(width, ui.max_rect().height()),
                    );
                    let next = ui.scope_builder(UiBuilder::new().max_rect(column), |ui| {
                        let next = match page {
                            Page::New => self.categories(ui, state),
                            Page::Session => self.session(ui, state),
                            Page::Settings => self.settings(ui, state),
                        };
                        ui.add_space(28.);
                        next
                    });
                    action = next.inner.or(action.take());
                });
            if scroll.state.offset.y > 0. {
                ui.painter()
                    .hline(body.x_range(), body.top() + divider.width / 2., divider);
            }
        });
        action
    }
}

/// A block in the middle of the page, or from its top when the window is too low.
fn middle<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    let id = ui.id().with("middle");
    let height = ui.data(|d| d.get_temp(id)).unwrap_or(0_f32);
    ui.add_space(((ui.available_height() - height) * 0.4).max(0.));
    let block = ui.scope(add);
    let measured = block.response.rect.height();
    if (measured - height).abs() > 0.5 {
        ui.data_mut(|d| d.insert_temp(id, measured));
        ui.ctx()
            .request_discard("The height of the page has changed");
    }
    block.inner
}

/// An error in a tinted box. Its text can be selected to look it up.
fn alert(ui: &mut Ui, message: &str) {
    Frame::new()
        .inner_margin(egui::Margin::symmetric(14, 12))
        .fill(BG.lerp_to_gamma(CORAL, 0.13))
        .corner_radius(12)
        .show(ui, |ui| {
            ui.horizontal_top(|ui| {
                let (slot, _) = ui.allocate_exact_size(Vec2::splat(18.), egui::Sense::hover());
                Icon::Alert.paint(ui.painter(), slot.center(), 17., CORAL);
                let width = ui.available_width();
                ui.vertical(|ui| {
                    ui.set_width(width);
                    ui.add(
                        egui::Label::new(text(message, 13.5, CORAL))
                            .selectable(true)
                            .wrap(),
                    );
                });
            });
        });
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

fn check_seconds(state: &Snapshot, now: SystemTime) -> (Option<u64>, Option<u64>) {
    let elapsed = state
        .updated
        .map(|at| now.duration_since(at).unwrap_or_default().as_secs());
    let remaining = state.next_check.map(|at| {
        let left = at.duration_since(now).unwrap_or_default();
        // Round up so a future check never reads "00:00".
        left.as_secs()
            .saturating_add(u64::from(left.subsec_nanos() > 0))
    });
    (elapsed, remaining)
}

fn check_times(state: &Snapshot, now: SystemTime) -> (String, Option<String>) {
    let (elapsed, remaining) = check_seconds(state, now);
    let last = match elapsed {
        None => "пока не было".into(),
        Some(0) => "только что".into(),
        Some(seconds) => format!("{} назад", check_interval(seconds)),
    };
    let next = state.running.then(|| match remaining {
        None => "—".into(),
        Some(0) => "идёт сейчас".into(),
        Some(seconds) => format!("через {}", check_interval(seconds)),
    });
    (last, next)
}

/// Draws and clicks through the interface without a window.
#[cfg(test)]
mod probe {
    use super::*;
    use eframe::egui::{Event, FullOutput, PointerButton, Pos2, RawInput, Shape};

    pub(super) struct Probe {
        pub ctx: Context,
        size: Vec2,
        time: f64,
    }

    impl Probe {
        pub fn new(width: f32, height: f32) -> Self {
            let ctx = Context::default();
            configure(&ctx);
            Self {
                ctx,
                size: vec2(width, height),
                time: 0.,
            }
        }

        pub fn frame(&mut self, events: Vec<Event>, draw: impl FnMut(&Context)) -> FullOutput {
            // Longer than any animation.
            self.time += 1.;
            let input = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, self.size)),
                time: Some(self.time),
                events,
                ..Default::default()
            };
            self.ctx.run(input, draw)
        }

        /// Press the only control with this text.
        pub fn click(&mut self, label: &str, mut draw: impl FnMut(&Context)) {
            let output = self.frame(vec![], &mut draw);
            let found = labels(&output, label);
            assert_eq!(found.len(), 1, "{label}: {found:?}");
            self.frame(click(found[0].center()), &mut draw);
        }
    }

    pub(super) fn labels(output: &FullOutput, label: &str) -> Vec<Rect> {
        let visible = |s: &egui::epaint::ClippedShape| match &s.shape {
            Shape::Text(t) if t.galley.text() == label => Some(t.visual_bounding_rect()),
            _ => None,
        };
        output.shapes.iter().filter_map(visible).collect()
    }

    pub(super) fn click(pos: Pos2) -> Vec<Event> {
        let button = |pressed| Event::PointerButton {
            pos,
            pressed,
            button: PointerButton::Primary,
            modifiers: Modifiers::NONE,
        };
        vec![Event::PointerMoved(pos), button(true), button(false)]
    }
}

#[cfg(test)]
mod tests {
    use super::{
        probe::{Probe, labels},
        *,
    };
    use crate::campaign::{Day, Period, Window};
    use crate::engine::Reward;
    use crate::search::Game;

    fn view(probe: &Probe) -> View {
        let icon = eframe::icon_data::from_png_bytes(ICON_PNG).unwrap();
        assert_eq!((icon.width, icon.height), (512, 512));
        assert_eq!(icon.rgba[3], 0);
        View::new(&probe.ctx, &icon)
    }

    fn signed_in() -> Snapshot {
        Snapshot {
            account: Some("a_long_twitch_username".into()),
            ..Default::default()
        }
    }

    fn running(slug: &str) -> Snapshot {
        Snapshot {
            running: true,
            slug: slug.into(),
            updated: Some(SystemTime::now()),
            ..signed_in()
        }
    }

    fn click(probe: &mut Probe, view: &mut View, state: &Snapshot, label: &str) -> Option<Command> {
        let mut action = None;
        probe.click(label, |ctx| {
            action = view.show(ctx, state).or(action.take())
        });
        action
    }

    #[test]
    fn category_tabs_and_pages_select_the_exact_game_before_starting() {
        let mut probe = Probe::new(780., 492.);
        let mut view = view(&probe);
        let game = |n: u8| crate::twitch::DropGame {
            game: Game {
                name: format!("Game {n}"),
                slug: format!("game--{n}"),
                cover_url: None,
            },
            ends: None,
        };
        let mut state = signed_in();
        state.games = Some(Ok((1..=5).map(game).collect::<Vec<_>>().into()));
        view.games.add(game(8).game);
        assert!(click(&mut probe, &mut view, &state, "Недавние").is_none());
        let recent = probe.frame(vec![], |ctx| assert!(view.show(ctx, &state).is_none()));
        assert!(labels(&recent, "Game 1").is_empty());
        assert_eq!(labels(&recent, "Game 8").len(), 2);
        assert!(click(&mut probe, &mut view, &state, "Игры с Drops").is_none());
        let first = probe.frame(vec![], |ctx| assert!(view.show(ctx, &state).is_none()));
        assert_eq!(labels(&first, "Game 1").len(), 1);
        let arrow = labels(&first, "1 / 2")[0].right_center() + vec2(18., 0.);
        probe.frame(probe::click(arrow), |ctx| {
            assert!(view.show(ctx, &state).is_none())
        });
        assert!(click(&mut probe, &mut view, &state, "Game 5").is_none());
        assert_eq!(view.category.selected(), Some(&game(5).game));
        assert!(view.active.is_none());
        let start = click(&mut probe, &mut view, &state, "Начать фарм");
        assert!(
            matches!(start, Some(Command::Start{category,..}) if crate::twitch::category(&category).unwrap()=="game--5")
        );
        assert_eq!(view.games.list[0].slug, "game--5");

        state.running = true;
        state.slug = "game--5".into();
        view.page = Page::New;
        assert!(click(&mut probe, &mut view, &state, "Открыть сессию").is_none());
        assert_eq!(view.page, Page::Session);
    }

    #[test]
    fn catalogue_polling_is_throttled_and_failure_does_not_block_manual_start() {
        let mut probe = Probe::new(960., 666.);
        let mut view = view(&probe);
        let mut state = signed_in();
        assert!(!view.catalog.request_due(&Snapshot::default()));
        assert!(view.catalog.request_due(&state));
        assert!(!view.catalog.request_due(&state));
        state.games = Some(Err("offline".into()));
        view.catalog.show_recent();
        assert!(!view.catalog.request_due(&state));
        view.catalog.show_games();
        view.category.text = "Rust".into();
        let start = click(&mut probe, &mut view, &state, "Начать фарм");
        assert!(matches!(start,Some(Command::Start{category,..}) if category=="Rust"));
    }

    #[test]
    fn a_game_can_be_started_switched_and_stopped_at_minimum_window_size() {
        let mut probe = Probe::new(window::MIN_SIZE.x, window::MIN_SIZE.y);
        let mut view = view(&probe);
        let probe = &mut probe;
        view.category.text = "Escape from Tarkov".into();
        assert!(click(probe, &mut view, &signed_in(), "Автосбор наград").is_none());
        assert!(view.claim);
        let started = click(probe, &mut view, &signed_in(), "Начать фарм");
        assert!(
            matches!(started, Some(Command::Start { category, claim: true }) if category == "Escape from Tarkov")
        );
        assert_eq!(view.page, Page::Session);
        assert_eq!(view.games.list[0].slug, "escape-from-tarkov");

        let state = running("escape-from-tarkov");
        assert!(click(probe, &mut view, &state, "Новая игра").is_none());
        assert!(view.page == Page::New && view.category.text.is_empty());
        view.category.text = "Rust".into();
        let output = probe.frame(vec![], |ctx| assert!(view.show(ctx, &state).is_none()));
        let label = labels(&output, "Переключить")[0];
        let visible = output.shapes.iter().any(|s| {
            matches!(&s.shape, egui::Shape::Rect(r) if r.fill == TWITCH && r.rect.contains_rect(label)
                && s.clip_rect.contains_rect(r.rect))
        });
        assert!(visible, "The switch button is cut off");
        let switched = click(probe, &mut view, &state, "Переключить");
        assert!(matches!(switched, Some(Command::Start { category, .. }) if category == "Rust"));
        assert_eq!(view.active.as_deref(), Some("rust"));

        let state = running("rust");
        assert!(click(probe, &mut view, &state, "Настройки").is_none());
        assert_eq!(view.page, Page::Settings);
        assert!(click(probe, &mut view, &state, "Выйти").is_none());
        assert!(click(probe, &mut view, &state, "Rust").is_none());
        assert_eq!(view.page, Page::Session);
        let stopped = click(probe, &mut view, &state, "Остановить");
        assert!(matches!(stopped, Some(Command::Stop)));

        let state = Snapshot {
            running: false,
            ..state
        };
        let resumed = click(probe, &mut view, &state, "Продолжить");
        assert!(matches!(resumed, Some(Command::Start { category, .. }) if category == "Rust"));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn farm_switches_are_independent_and_shared_with_settings() {
        let mut probe = Probe::new(window::MIN_SIZE.x, window::MIN_SIZE.y);
        let mut view = view(&probe);
        for (label, claim, awake) in [
            ("Не давать Mac уснуть", false, true),
            ("Автосбор наград", true, true),
            ("Настройки", true, true),
            ("Не давать Mac уснуть", true, false),
            ("Автосбор наград", false, false),
        ] {
            assert!(click(&mut probe, &mut view, &signed_in(), label).is_none());
            assert_eq!((view.claim, view.keep_awake), (claim, awake), "{label}");
        }
    }

    #[cfg(any(target_os = "macos", windows))]
    #[test]
    fn hidden_launch_is_consumed_once_after_restoring_login() {
        let mut pending = true;
        assert!(!take_background(&mut pending, 0, &signed_in()));
        assert!(!take_background(
            &mut pending,
            1,
            &Snapshot {
                busy: true,
                ..Default::default()
            }
        ));
        assert!(take_background(&mut pending, 2, &signed_in()));
        assert!(!take_background(&mut pending, 3, &signed_in()));
        pending = true;
        assert!(!take_background(&mut pending, 2, &Snapshot::default()));
        assert!(!take_background(&mut pending, 3, &signed_in()));
    }

    #[cfg(any(target_os = "macos", windows))]
    #[test]
    fn closing_to_tray_is_opt_in_and_independent_of_autostart() {
        let mut probe = Probe::new(960., 950.);
        let mut screen = view(&probe);
        screen.restore(serde_json::from_str(r#"{"auto_claim":true}"#).ok());
        assert!(!screen.close_to_tray);
        let state = signed_in();
        click(&mut probe, &mut screen, &state, "Настройки");
        click(
            &mut probe,
            &mut screen,
            &state,
            "Работать после закрытия окна",
        );
        let mut restored = view(&probe);
        restored.restore(Some(screen.saved()));
        assert!(restored.close_to_tray);
        assert!(!restored.autostart);
        click(
            &mut probe,
            &mut screen,
            &state,
            "Работать после закрытия окна",
        );
        assert!(!screen.saved().close_to_tray);
    }

    #[cfg(any(target_os = "macos", windows))]
    #[test]
    fn autostart_needs_an_explicit_click_and_is_not_a_saved_preference() {
        let mut probe = Probe::new(960., 850.);
        let mut screen = view(&probe);
        screen.restore(serde_json::from_str(r#"{"autostart":true}"#).ok());
        assert!(!screen.autostart);
        let state = signed_in();
        click(&mut probe, &mut screen, &state, "Настройки");
        let before = screen.saved();
        click(&mut probe, &mut screen, &state, "Автозапуск");
        assert!(screen.autostart);
        assert_eq!(screen.saved(), before);
        click(&mut probe, &mut screen, &state, "Автозапуск");
        assert!(!screen.autostart);
    }

    #[cfg(any(target_os = "macos", windows))]
    #[test]
    fn system_notifications_are_opt_in_and_persist_independently() {
        let mut probe = Probe::new(960., 840.);
        let mut screen = view(&probe);
        screen.restore(serde_json::from_str(r#"{"auto_claim":true}"#).ok());
        assert!(!screen.notifications.is_enabled());
        let state = signed_in();
        click(&mut probe, &mut screen, &state, "Настройки");
        click(&mut probe, &mut screen, &state, "Системные уведомления");
        let json = serde_json::to_vec(&screen.saved()).unwrap();
        let mut restored = view(&probe);
        restored.restore(serde_json::from_slice(&json).ok());
        assert!(restored.notifications.is_enabled());
        assert!(restored.claim);
        click(&mut probe, &mut screen, &state, "Системные уведомления");
        assert!(!screen.saved().notifications);
    }

    #[test]
    fn a_listed_game_starts_with_enter_and_can_be_removed_once_stopped() {
        let mut probe = Probe::new(780., 600.);
        let mut view = view(&probe);
        for (name, slug) in [("Rust", "rust"), ("Overwatch 2", "overwatch-2")] {
            view.games.add(Game {
                name: name.into(),
                slug: slug.into(),
                cover_url: None,
            });
        }
        assert!(click(&mut probe, &mut view, &signed_in(), "Rust").is_none());
        assert_eq!(view.page, Page::New);
        let enter = egui::Event::Key {
            key: Key::Enter,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        };
        let mut action = None;
        probe.frame(vec![enter], |ctx| {
            action = view.show(ctx, &signed_in()).or(action.take());
        });
        assert!(matches!(action, Some(Command::Start { category, .. }) if category == "Rust"));

        // The cross lies at the right end of the row and shows up under the pointer.
        let mut state = running("rust");
        let output = probe.frame(vec![], |ctx| _ = view.show(ctx, &state));
        // The name is also in the strip above the page, to the right of the sidebar.
        let row = labels(&output, "Rust")
            .into_iter()
            .find(|label| label.left() < sidebar::WIDTH)
            .unwrap();
        let cross = pos2(sidebar::WIDTH - 26., row.center().y);
        let mut press = |view: &mut View, state: &Snapshot| {
            for events in [vec![egui::Event::PointerMoved(cross)], probe::click(cross)] {
                probe.frame(events, |ctx| assert!(view.show(ctx, state).is_none()));
            }
        };
        press(&mut view, &state);
        assert!(view.games.get("rust").is_some() && view.page == Page::Session);
        state.running = false;
        press(&mut view, &state);
        assert!(view.games.get("rust").is_none() && view.games.get("overwatch-2").is_some());
        assert!(view.active.is_none() && view.category.text.is_empty());
    }

    #[test]
    fn sign_in_never_runs_into_the_version_at_minimum_window_size() {
        let mut probe = Probe::new(window::MIN_SIZE.x, window::MIN_SIZE.y);
        let mut view = view(&probe);
        let code = Snapshot {
            busy: true,
            device_code: Some("KXTRWQPL".into()),
            ..Default::default()
        };
        let output = probe.frame(vec![], |ctx| _ = view.show(ctx, &code));
        let last = "Подтверждайте только код, который запросили сами.";
        let whole = output.shapes.iter().any(|s| {
            matches!(&s.shape, egui::Shape::Text(t) if t.galley.text() == last)
                && s.clip_rect.contains_rect(s.shape.visual_bounding_rect())
        });
        assert!(whole, "The page with the code is cut off");

        // A long error pushes the page down, but not over the version.
        let failed = Snapshot {
            can_restore: true,
            error: Some("Нет ответа от Twitch. ".repeat(12)),
            ..Default::default()
        };
        let output = probe.frame(vec![], |ctx| _ = view.show(ctx, &failed));
        let version = labels(&output, &format!("Drops {VERSION}"))[0];
        let over = output.shapes.iter().filter(|s| {
            let shown = s.shape.visual_bounding_rect().intersect(s.clip_rect);
            matches!(s.shape, egui::Shape::Text(_)) && shown.intersects(version)
        });
        assert_eq!(over.count(), 1);
    }

    #[test]
    fn a_wrong_link_is_explained_instead_of_starting() {
        let mut probe = Probe::new(780., 600.);
        let mut view = view(&probe);
        view.category.text = "https://example.org/rust".into();
        assert!(click(&mut probe, &mut view, &signed_in(), "Начать фарм").is_none());
        assert!(view.page == Page::New && view.active.is_none() && view.games.list.is_empty());
        let reason = "Нужна ссылка на категорию Twitch";
        let output = probe.frame(vec![], |ctx| _ = view.show(ctx, &signed_in()));
        assert_eq!(labels(&output, reason).len(), 1);
        view.category.text = "Rust".into();
        let output = probe.frame(vec![], |ctx| _ = view.show(ctx, &signed_in()));
        assert!(labels(&output, reason).is_empty());
    }

    #[test]
    fn scrolled_channel_is_clipped_below_the_session_divider() {
        let mut probe = Probe::new(780., 492.);
        let mut view = view(&probe);
        view.active = Some("rust".into());
        view.page = Page::Session;
        let state = Snapshot {
            channel: Some("example_channel".into()),
            rewards: vec![Reward::default(); 10],
            ..running("rust")
        };
        let mut draw = |ctx: &Context| assert!(view.show(ctx, &state).is_none());
        let first = probe.frame(vec![], &mut draw);
        let cursor = labels(&first, "example_channel")[0].center();
        for _ in 0..4 {
            let wheel = egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: vec2(0., -6.),
                modifiers: Modifiers::NONE,
            };
            probe.frame(vec![egui::Event::PointerMoved(cursor), wheel], &mut draw);
        }
        let output = probe.frame(vec![], draw);
        let divider = output
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                egui::Shape::LineSegment { points, stroke }
                    if points[0].x == sidebar::WIDTH && points[0].y == points[1].y =>
                {
                    Some(points[0].y + stroke.width / 2.)
                }
                _ => None,
            })
            .expect("scroll divider");
        let channel = output.shapes.iter().find(|s| {
            matches!(&s.shape, egui::Shape::Text(t) if t.galley.text() == "example_channel")
        }).expect("channel still partly visible");
        let bounds = channel.shape.visual_bounding_rect();
        assert!(bounds.top() < divider && bounds.bottom() > divider);
        assert!(channel.clip_rect.top() >= divider);
    }

    #[test]
    fn rewards_of_the_previous_game_are_hidden_until_the_engine_switches() {
        let mut probe = Probe::new(780., 600.);
        let mut view = view(&probe);
        view.active = Some("rust".into());
        view.page = Page::Session;
        let mut state = Snapshot {
            rewards: vec![Reward {
                name: "Аптечка".into(),
                required: 60,
                ..Default::default()
            }],
            ..running("escape-from-tarkov")
        };
        let mut shown = |state: &Snapshot| {
            let output = probe.frame(vec![], |ctx| assert!(view.show(ctx, state).is_none()));
            // Once above the progress bar and once on its tile.
            labels(&output, "Аптечка").len()
        };
        assert_eq!(shown(&state), 0);
        state.slug = "rust".into();
        assert_eq!(shown(&state), 2);
        // A dead worker never switches. Its message must stay visible.
        state.slug.clear();
        state.running = false;
        assert_eq!(shown(&state), 0);
        state.error = Some("Процесс подключения завершился".into());
        assert_ne!(shown(&state), 0);
    }

    #[test]
    fn shortcuts_and_escape_move_between_pages() {
        let mut probe = Probe::new(780., 600.);
        let mut view = view(&probe);
        let state = running("rust");
        view.active = Some("rust".into());
        view.page = Page::Session;
        let mut press = |view: &mut View, key, modifiers| {
            let event = egui::Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers,
            };
            probe.frame(vec![event], |ctx| assert!(view.show(ctx, &state).is_none()));
            probe.frame(vec![], |ctx| assert!(view.show(ctx, &state).is_none()));
        };
        press(&mut view, Key::Comma, Modifiers::COMMAND);
        assert_eq!(view.page, Page::Settings);
        press(&mut view, Key::Escape, Modifiers::NONE);
        assert_eq!(view.page, Page::Session);
        press(&mut view, Key::B, Modifiers::COMMAND);
        assert!(!view.sidebar);
        press(&mut view, Key::K, Modifiers::COMMAND);
        assert!(view.page == Page::New && view.engaged);
        // The first Esc only leaves the search field.
        press(&mut view, Key::Escape, Modifiers::NONE);
        assert_eq!(view.page, Page::New);
        press(&mut view, Key::Escape, Modifiers::NONE);
        assert_eq!(view.page, Page::Session);
    }

    #[test]
    fn interface_is_restored_and_the_last_game_of_older_versions_is_listed_once() {
        let probe = Probe::new(780., 600.);
        let mut view = view(&probe);
        view.category.select(Game {
            name: "Rust".into(),
            slug: "rust".into(),
            cover_url: None,
        });
        view.restore(None);
        assert!(view.sidebar && !view.claim);
        assert_eq!(view.games.list[0].slug, "rust");
        let saved = serde_json::to_vec(&view.saved()).unwrap();
        assert_eq!(
            serde_json::from_slice::<Saved>(&saved).unwrap(),
            view.saved()
        );

        // An emptied list stays empty, and fields added later get their defaults.
        view.restore(serde_json::from_str(r#"{"auto_claim":true,"games":[]}"#).ok());
        assert!(view.claim && view.sidebar && view.games.list.is_empty());
    }

    #[test]
    fn restored_start_keeps_the_pool_and_desktop_preferences() {
        let probe = Probe::new(780., 492.);
        let mut first = view(&probe);
        let previous: Saved = serde_json::from_value(serde_json::json!({
            "auto_claim": true,
            "channels": {"rust": {"mode":"Pool", "pool":"one, two", "manual":""}}
        }))
        .unwrap();
        #[cfg(any(target_os = "macos", windows))]
        assert!(!previous.notifications && !previous.close_to_tray);
        first.restore(Some(previous));
        first.category.select(Game {
            name: "Rust".into(),
            slug: "rust".into(),
            cover_url: None,
        });
        let start = first.start().unwrap();
        first.remember_command(&start, &signed_in());
        let mut reopened = view(&probe);
        reopened.restore(Some(first.saved()));
        let resume = reopened.resume_session(&signed_in()).unwrap();
        assert!(matches!(reopened.channels.prepare(resume),
            Command::StartWithChannels { claim:true, choice:crate::engine::ChannelChoice::Pool(names), .. }
            if names == ["one", "two"]));
        assert!(reopened.resume_session(&signed_in()).is_none());
    }

    #[test]
    fn recovery_waits_for_sign_in_and_starts_the_exact_session_once() {
        let probe = Probe::new(780., 600.);
        let mut first = view(&probe);
        first.claim = true;
        first.category.select(Game {
            name: "Example".into(),
            slug: "example--3".into(),
            cover_url: None,
        });
        let start = first.start().unwrap();
        first.remember_command(&start, &signed_in());
        first.category.text = "Unrelated search".into();
        let saved = serde_json::to_vec(&first.saved()).unwrap();

        let mut reopened = view(&probe);
        reopened.restore(serde_json::from_slice(&saved).ok());
        let busy = Snapshot {
            busy: true,
            ..Default::default()
        };
        let offline = Snapshot {
            can_restore: true,
            error: Some("Offline".into()),
            ..Default::default()
        };
        for state in [busy, offline] {
            assert!(reopened.resume_session(&state).is_none());
            assert_eq!(reopened.saved(), first.saved());
        }
        let action = reopened.resume_session(&signed_in());
        assert!(
            matches!(action, Some(Command::Start { category, claim: true })
            if crate::twitch::category(&category).unwrap() == "example--3")
        );
        assert_eq!(reopened.active.as_deref(), Some("example--3"));
        assert_eq!(reopened.page, Page::Session);
        assert!(reopened.resume_session(&signed_in()).is_none());
        // No channel is live while waiting for the next day.
        assert!(reopened.resume_session(&running("example--3")).is_none());
        assert_eq!(reopened.saved(), first.saved());
    }

    #[test]
    fn recovery_ignores_stale_worker_frames_on_switch_stop_and_logout() {
        let probe = Probe::new(780., 600.);
        let mut first = view(&probe);
        let old = running("rust");
        for title in ["Rust", "Dota 2"] {
            first.category.text = title.into();
            let action = first.start().unwrap();
            first.remember_command(&action, &old);
        }
        assert!(first.resume_session(&old).is_none());
        let saved = first.saved();
        let mut reopened = view(&probe);
        reopened.restore(Some(saved.clone()));
        assert!(
            matches!(reopened.resume_session(&signed_in()), Some(Command::Start { category, .. })
            if crate::twitch::category(&category).unwrap() == "dota-2")
        );

        for action in [Command::Stop, Command::Logout] {
            reopened.restore(Some(saved.clone()));
            reopened.remember_command(&action, &old);
            assert!(reopened.resume_session(&old).is_none());
            assert!(reopened.saved().session.is_none());
            reopened.restore(Some(reopened.saved()));
            assert!(reopened.resume_session(&signed_in()).is_none());
        }
        reopened.restore(Some(saved.clone()));
        let other = Snapshot {
            account: Some("other".into()),
            ..Default::default()
        };
        assert!(reopened.resume_session(&other).is_none());
        assert!(reopened.saved().session.is_none());
        assert!(reopened.resume_session(&signed_in()).is_none());
        reopened.restore(Some(saved));
        reopened.clear_session(); // Explicit category from the command line.
        assert!(reopened.resume_session(&signed_in()).is_none());
    }

    #[test]
    fn recovery_setting_can_be_disabled_and_never_starts_a_legacy_search() {
        let mut probe = Probe::new(780., 640.);
        let mut first = view(&probe);
        first.category.select(Game {
            name: "Rust".into(),
            slug: "rust".into(),
            cover_url: None,
        });
        first.restore(None);
        assert!(first.restore_session);
        assert!(first.resume_session(&signed_in()).is_none());
        let start = first.start().unwrap();
        first.remember_command(&start, &signed_in());
        first.page = Page::Settings;
        assert!(
            click(
                &mut probe,
                &mut first,
                &running("rust"),
                "Восстанавливать сессию"
            )
            .is_none()
        );
        let saved = first.saved();
        assert!(!saved.restore_session && saved.session.is_none());
        let mut reopened = view(&probe);
        reopened.restore(Some(saved));
        assert!(reopened.resume_session(&signed_in()).is_none());
        assert!(
            click(
                &mut probe,
                &mut first,
                &running("rust"),
                "Восстанавливать сессию"
            )
            .is_none()
        );
        assert!(first.saved().session.is_some());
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
        let output = Probe::new(700., 600.).frame(vec![], |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                assert!(rewards::show(ui, &state, &mut Thumbnails::default()).is_none());
            });
        });
        let visible = |label| !labels(&output, label).is_empty();
        assert!(visible("Скоро") && visible("Winter Drops day 6") && visible("1 награда"));
        assert!(!visible("Прошлые дни") && !visible("Hidden reward") && !visible("Забрать всё"));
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
            5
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
        for (width, columns) in [(460., 3), (632., 4)] {
            let output = Probe::new(width, 900.).frame(vec![], |ctx| {
                egui::CentralPanel::default()
                    .frame(Frame::NONE)
                    .show(ctx, |ui| {
                        assert!(rewards::show(ui, &state, &mut Thumbnails::default()).is_none());
                        assert!(ui.min_rect().width() <= width + 1.);
                    });
            });
            for label in [
                "Winter Drops",
                "Bonus",
                "Забрать",
                "Получено",
                "Забрать всё",
            ] {
                assert_eq!(labels(&output, label).len(), 1, "{label}");
            }
            let tiles = labels(&output, "55 из 60 мин");
            assert_eq!(tiles.len(), 5);
            assert_eq!(labels(&output, "91%").len(), 5);
            assert!(
                tiles[..columns]
                    .windows(2)
                    .all(|w| w[0].right() < w[1].left() && w[0].top() == w[1].top())
            );
            assert_eq!(tiles[columns].left(), tiles[0].left());
            assert!(tiles[columns].top() > tiles[0].bottom());
        }
    }

    #[test]
    fn sign_in_and_progress_render_without_side_effects() {
        let code = Snapshot {
            busy: true,
            device_code: Some("TESTCODE".into()),
            ..Default::default()
        };
        let offline = Snapshot {
            can_restore: true,
            error: Some("Нет ответа от Twitch".into()),
            ..Default::default()
        };
        let active = Snapshot {
            channel: Some("example_channel".into()),
            rewards: vec![Reward {
                name: "Награда".into(),
                campaign: "Кампания".into(),
                current: 15,
                required: 60,
                ..Default::default()
            }],
            ..running("rust")
        };
        for (state, expected) in [
            (code, &["S", "Скопировать и открыть Twitch", "Отмена"][..]),
            (
                offline,
                &[
                    "Нет ответа от Twitch",
                    "Повторить подключение",
                    "Войти заново",
                ],
            ),
            (Snapshot::default(), &["Получить код входа"]),
            (
                active,
                &["example_channel", "Идёт фарм", "В ЭФИРЕ", "ещё 45 мин"],
            ),
        ] {
            let mut probe = Probe::new(780., 600.);
            let mut view = view(&probe);
            view.active = Some("rust".into());
            view.page = Page::Session;
            let output = probe.frame(vec![], |ctx| {
                assert!(view.show(ctx, &state).is_none());
            });
            assert!(output.platform_output.commands.is_empty());
            if state.running {
                // Both the channel summary and the reward tile show progress.
                assert_eq!(labels(&output, "25%").len(), 2);
            }
            for label in expected {
                assert_eq!(labels(&output, label).len(), 1, "{label}");
            }
        }
    }

    #[test]
    fn a_failed_sign_in_can_be_retried_without_a_new_code() {
        let mut probe = Probe::new(780., 600.);
        let mut view = view(&probe);
        let state = Snapshot {
            can_restore: true,
            ..Default::default()
        };
        let retry = click(&mut probe, &mut view, &state, "Повторить подключение");
        assert!(matches!(retry, Some(Command::Restore)));
        let again = click(&mut probe, &mut view, &state, "Войти заново");
        assert!(matches!(again, Some(Command::Login)));
    }
}
