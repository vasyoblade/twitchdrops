//! The left column: navigation, games farmed before and the account.
use eframe::egui::{
    Align, Align2, Color32, CursorIcon, FontId, Layout, Popup, PopupCloseBehavior, Rect, RectAlign,
    Response, ScrollArea, Sense, Stroke, Ui, Vec2, WidgetInfo, WidgetType, pos2, vec2,
};

use super::{
    BG, BORDER, CORAL, Command, FAINT, GREEN, Icon, LILAC, LINE, MUTED, Page, RAISED, SIDEBAR,
    Snapshot, VIOLET, View, WHITE, heading_font,
    icon::chevron,
    text,
    widgets::{self, line},
    window::{self, Strip},
};
use crate::engine::Reward;

pub(super) const WIDTH: f32 = 272.;
const ROW: f32 = 32.;
const FOOTER: f32 = 50.;

/// A row that highlights on hover and stays lit while its page is open.
fn row(ui: &mut Ui, label: &str, selected: bool) -> Response {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::click());
    response
        .widget_info(|| WidgetInfo::selected(WidgetType::Button, ui.is_enabled(), selected, label));
    // Unlike hovered(), this stays true over the button inside the row.
    if selected || response.contains_pointer() || response.has_focus() {
        let fill = if selected { BORDER } else { RAISED };
        ui.painter().rect_filled(rect, 9, fill);
    }
    response.on_hover_cursor(CursorIcon::PointingHand)
}

fn nav(ui: &mut Ui, icon: Icon, label: &str, selected: bool) -> Response {
    let response = row(ui, label, selected);
    let rect = response.rect;
    icon.paint(ui.painter(), rect.left_center() + vec2(18., 0.), 17., WHITE);
    ui.painter().text(
        rect.left_center() + vec2(36., 0.),
        Align2::LEFT_CENTER,
        label,
        FontId::proportional(14.),
        WHITE,
    );
    response
}

fn external(ui: &mut Ui, icon: Icon, label: &str, url: &str) {
    let link = nav(ui, icon, label, false);
    link.widget_info(|| WidgetInfo::labeled(WidgetType::Link, true, label));
    let color = if link.hovered() { WHITE } else { FAINT };
    Icon::External.paint(
        ui.painter(),
        link.rect.right_center() - vec2(17., 0.),
        14.,
        color,
    );
    if link.on_hover_text("Открыть в браузере").clicked() {
        ui.ctx().open_url(eframe::egui::OpenUrl::new_tab(url));
    }
}

/// Watched and required minutes of the current rewards.
pub(super) fn watched(rewards: &[Reward]) -> Option<f32> {
    let total: u64 = rewards.iter().map(|r| r.required).sum();
    let done: u64 = rewards.iter().map(|r| r.current.min(r.required)).sum();
    (total > 0).then(|| done as f32 / total as f32)
}

fn ring(ui: &Ui, center: eframe::egui::Pos2, radius: f32, fraction: f32, color: Color32) {
    let p = ui.painter();
    p.circle_stroke(center, radius, Stroke::new(2.0_f32, BORDER));
    if fraction > 0. {
        let point = |i| {
            let turn = fraction.min(1.) * i as f32 / 48. - 0.25;
            center + Vec2::angled(std::f32::consts::TAU * turn) * radius
        };
        p.line((0..=48).map(point).collect(), Stroke::new(2.0_f32, color));
    }
}

impl View {
    pub(super) fn sidebar(
        &mut self,
        ui: &mut Ui,
        strip: Strip,
        state: &Snapshot,
    ) -> Option<Command> {
        let area = ui.max_rect();
        let fill = if matches!(self.page, Page::New | Page::Session) {
            super::TWITCH_PANEL
        } else {
            SIDEBAR
        };
        ui.painter().rect_filled(area, 0, fill);
        ui.painter().vline(
            area.right() - 0.5,
            area.y_range(),
            Stroke::new(1.0_f32, LINE),
        );
        window::drag(
            ui,
            Rect::from_min_size(area.min, vec2(area.width(), strip.height)),
        );

        let footer = Rect::from_min_max(pos2(area.left(), area.bottom() - FOOTER), area.max);
        #[cfg(any(target_os = "macos", windows))]
        let bottom = self.updater.card(ui, footer.top());
        #[cfg(not(any(target_os = "macos", windows)))]
        let bottom = footer.top();
        let body = Rect::from_min_max(
            pos2(area.left() + 8., area.top() + strip.height + 2.),
            pos2(area.right() - 9., bottom - 4.),
        );
        widgets::inside(ui, body, Layout::top_down(Align::Min), |ui| {
            ui.spacing_mut().item_spacing.y = 2.;
            self.navigation(ui);
            self.games(ui, state);
        });
        widgets::inside(ui, footer, widgets::from_left(), |ui| {
            self.account(ui, state)
        })
    }

    fn navigation(&mut self, ui: &mut Ui) {
        // A game picked in the list below is highlighted there instead.
        let listed = self
            .category
            .selected()
            .is_some_and(|game| self.games.get(&game.slug).is_some());
        let new = self.page == Page::New && !listed;
        if nav(ui, Icon::Plus, "Новая игра", new)
            .on_hover_text(super::shortcut("K"))
            .clicked()
        {
            self.new_game();
        }
        external(
            ui,
            Icon::Calendar,
            "Кампании Twitch",
            "https://www.twitch.tv/drops/campaigns",
        );
        external(
            ui,
            Icon::Gift,
            "Инвентарь Twitch",
            "https://www.twitch.tv/drops/inventory",
        );
        if nav(ui, Icon::Sliders, "Настройки", self.page == Page::Settings)
            .on_hover_text(super::shortcut(","))
            .clicked()
        {
            self.page = Page::Settings;
        }
    }

    fn games(&mut self, ui: &mut Ui, state: &Snapshot) {
        if self.games.list.is_empty() {
            return;
        }
        ui.add_space(20.);
        ui.horizontal(|ui| {
            ui.add_space(10.);
            ui.label(text("Игры", 12.5, FAINT));
        });
        ui.add_space(4.);
        let mut open = None;
        let mut remove = None;
        ScrollArea::vertical()
            .id_salt("games")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 2.;
                for entry in &self.games.list {
                    let active = self.active.as_deref() == Some(entry.slug.as_str());
                    let selected = match self.page {
                        Page::Session => active,
                        Page::New => self
                            .category
                            .selected()
                            .is_some_and(|game| game.slug == entry.slug),
                        Page::Settings => false,
                    };
                    let row = row(ui, &entry.name, selected);
                    let rect = row.rect;
                    let art =
                        Rect::from_center_size(rect.left_center() + vec2(18., 0.), vec2(18., 24.));
                    let texture = entry
                        .cover
                        .as_deref()
                        .filter(|_| ui.is_rect_visible(art))
                        .and_then(|url| self.thumbnails.get(url));
                    widgets::cover(ui, art, texture.as_ref(), &entry.name, 4);
                    let mut right = rect.right() - 10.;
                    if active && (state.running || !row.contains_pointer()) {
                        right = badge(ui, right, rect.center().y, state);
                    } else if row.contains_pointer() {
                        // Shown on hover only, so the list stays calm.
                        let spot = Rect::from_center_size(
                            rect.right_center() - vec2(17., 0.),
                            Vec2::splat(22.),
                        );
                        let close = ui
                            .interact(spot, row.id.with("remove"), Sense::click())
                            .on_hover_cursor(CursorIcon::PointingHand)
                            .on_hover_text("Убрать из списка");
                        close.widget_info(|| {
                            WidgetInfo::labeled(WidgetType::Button, true, "Убрать из списка")
                        });
                        let color = if close.hovered() { WHITE } else { FAINT };
                        Icon::Close.paint(ui.painter(), spot.center(), 14., color);
                        if close.clicked() {
                            remove = Some(entry.slug.clone());
                        }
                        right = spot.left();
                    }
                    let left = rect.left() + 36.;
                    let name = line(
                        ui,
                        &entry.name,
                        FontId::proportional(14.),
                        WHITE,
                        right - left - 6.,
                    );
                    let elided = name.elided;
                    ui.painter().galley(
                        pos2(left, rect.center().y - name.size().y / 2.),
                        name,
                        WHITE,
                    );
                    if row.clicked() && remove.is_none() {
                        open = Some((entry.into(), active));
                    }
                    if elided {
                        row.on_hover_text(&entry.name);
                    }
                }
            });
        if let Some(slug) = remove {
            if self.active.as_ref() == Some(&slug) {
                self.active = None;
            }
            if self
                .category
                .selected()
                .is_some_and(|game| game.slug == slug)
            {
                self.category.clear();
            }
            self.games.remove(&slug);
        } else if let Some((game, active)) = open {
            if active {
                self.page = Page::Session;
            } else {
                self.category.select(game);
                self.catalog.show_recent();
                self.page = Page::New;
            }
        }
    }

    fn account(&mut self, ui: &mut Ui, state: &Snapshot) -> Option<Command> {
        let area = ui.max_rect();
        ui.painter()
            .hline(area.x_range(), area.top(), Stroke::new(1.0_f32, LINE));
        let name = state.account.as_deref().unwrap_or_default();
        let mut right = area.right() - 9.;
        if let Some(fraction) = watched(&state.rewards).filter(|_| self.active.is_some()) {
            let center = pos2(area.right() - 24., area.center().y);
            let done = state.rewards.iter().all(|r| r.claimed);
            ring(ui, center, 7., fraction, if done { GREEN } else { LILAC });
            let claimed = state.rewards.iter().filter(|r| r.claimed).count();
            ui.interact(
                Rect::from_center_size(center, Vec2::splat(26.)),
                ui.id().with("day"),
                Sense::hover(),
            )
            .on_hover_text(format!(
                "Набрано {} % времени · получено наград: {claimed} из {}",
                (fraction * 100.).floor(),
                state.rewards.len()
            ));
            right -= 32.;
        }

        let spot = Rect::from_min_max(
            pos2(area.left() + 8., area.top() + 7.),
            pos2(right, area.bottom() - 7.),
        );
        let button = ui
            .interact(spot, ui.id().with("menu"), Sense::click())
            .on_hover_cursor(CursorIcon::PointingHand);
        button.widget_info(|| {
            WidgetInfo::labeled(WidgetType::Button, true, format!("Аккаунт {name}"))
        });
        let p = ui.painter();
        if button.hovered() || button.has_focus() || Popup::is_id_open(ui.ctx(), menu_id()) {
            p.rect_filled(spot, 9, RAISED);
        }
        let avatar = spot.left_center() + vec2(18., 0.);
        p.circle_filled(avatar, 11., VIOLET);
        p.text(
            avatar,
            Align2::CENTER_CENTER,
            name.chars()
                .take(1)
                .flat_map(char::to_uppercase)
                .collect::<String>(),
            heading_font(11.),
            WHITE,
        );
        let left = spot.left() + 38.;
        let suffix = line(ui, "· Twitch", FontId::proportional(13.), FAINT, 80.);
        let room = spot.right() - left - 26.;
        let title = line(
            ui,
            name,
            FontId::proportional(14.),
            WHITE,
            room - suffix.size().x - 5.,
        );
        let end = left + title.size().x + 5.;
        let y = spot.center().y;
        p.galley(pos2(left, y - title.size().y / 2.), title, WHITE);
        p.galley(pos2(end, y - suffix.size().y / 2. + 0.5), suffix, FAINT);
        chevron(p, pos2(spot.right() - 14., y), 0.25, MUTED);

        let mut action = None;
        let editing = !state.busy && !state.running && !state.claiming;
        Popup::menu(&button)
            .id(menu_id())
            .align(RectAlign::TOP_START)
            .gap(6.)
            .width(WIDTH - 17.)
            .close_behavior(PopupCloseBehavior::CloseOnClick)
            .frame(widgets::floating(6))
            .show(|ui| {
                ui.set_width(WIDTH - 31.);
                ui.spacing_mut().item_spacing.y = 2.;
                #[cfg(any(target_os = "macos", windows))]
                {
                    if entry(ui, Icon::Refresh, "Проверить обновления", WHITE).clicked()
                    {
                        self.updater.check(ui.ctx());
                    }
                    let rule = ui.available_rect_before_wrap();
                    ui.painter().hline(
                        rule.x_range().shrink(4.),
                        rule.top() + 3.,
                        Stroke::new(1.0_f32, BORDER),
                    );
                    ui.add_space(7.);
                }
                ui.add_enabled_ui(editing, |ui| {
                    if entry(ui, Icon::Exit, "Выйти из аккаунта", CORAL)
                        .on_disabled_hover_text("Остановите фарм, чтобы выйти из аккаунта")
                        .clicked()
                    {
                        action = Some(Command::Logout);
                    }
                });
            });
        action
    }
}

fn menu_id() -> eframe::egui::Id {
    eframe::egui::Id::new("account-menu")
}

fn entry(ui: &mut Ui, icon: Icon, label: &str, color: Color32) -> Response {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::click());
    response.widget_info(|| WidgetInfo::labeled(WidgetType::Button, ui.is_enabled(), label));
    let p = ui.painter();
    if response.hovered() || response.has_focus() {
        p.rect_filled(rect, 8, BORDER);
    }
    icon.paint(p, rect.left_center() + vec2(17., 0.), 16., color);
    p.text(
        rect.left_center() + vec2(35., 0.),
        Align2::LEFT_CENTER,
        label,
        FontId::proportional(14.),
        color,
    );
    response.on_hover_cursor(CursorIcon::PointingHand)
}

/// What needs attention in the game being farmed. Returns its left edge.
fn badge(ui: &Ui, right: f32, y: f32, state: &Snapshot) -> f32 {
    let p = ui.painter();
    let ready = state.rewards.iter().filter(|r| r.ready()).count();
    if ready > 0 {
        let count = p.layout_no_wrap(ready.to_string(), heading_font(11.), BG);
        let width = (count.size().x + 11.).max(18.);
        let pill = Rect::from_center_size(pos2(right - width / 2., y), vec2(width, 18.));
        p.rect_filled(pill, 9, GREEN);
        p.galley(pill.center() - count.size() / 2., count, BG);
        return pill.left();
    }
    let color = if state.error.is_some() {
        CORAL
    } else if !state.running {
        FAINT
    } else if state.channel.is_some() {
        GREEN
    } else {
        LILAC
    };
    let center = pos2(right - 6., y);
    p.circle_filled(center, 6.5, color.gamma_multiply(0.22));
    p.circle_filled(center, 3.2, color);
    right - 14.
}
