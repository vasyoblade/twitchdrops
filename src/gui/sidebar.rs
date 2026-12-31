use eframe::egui::{
    self, Align, Align2, Color32, FontId, Label, Layout, Rect, Sense, Stroke, Ui, WidgetInfo,
    WidgetType, vec2,
};

use super::{
    CORAL, Command, GREEN, Icon, LILAC, MUTED, RAISED, SIDEBAR, Snapshot, VIOLET, View, WHITE,
    heading_font, text, title,
};

fn row(ui: &mut Ui, icon: Icon, label: &str, caption: Option<(&str, Color32)>) -> egui::Response {
    let height = if caption.is_some() { 54. } else { 40. };
    let (rect, response) =
        ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::click());
    let p = ui.painter();
    if response.hovered() || response.has_focus() {
        p.rect_filled(rect, 12, RAISED);
    }
    let center = rect.left_top() + vec2(20., 20.);
    icon.paint(p, center, 19., WHITE);
    p.text(
        center + vec2(19., 0.),
        Align2::LEFT_CENTER,
        label,
        FontId::proportional(14.),
        WHITE,
    );
    if let Some((caption, color)) = caption {
        p.text(
            center + vec2(19., 19.),
            Align2::LEFT_CENTER,
            caption,
            FontId::proportional(12.),
            color,
        );
    }
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn switch(
    ui: &mut Ui,
    value: &mut bool,
    icon: Icon,
    label: &str,
    caption: Option<(&str, Color32)>,
) -> egui::Response {
    let mut response = row(ui, icon, label, caption);
    if response.clicked() {
        *value = !*value;
        response.mark_changed();
    }
    response
        .widget_info(|| WidgetInfo::selected(WidgetType::Checkbox, ui.is_enabled(), *value, label));
    let t = ui.ctx().animate_bool_with_time(response.id, *value, 0.14);
    let track = Rect::from_center_size(response.rect.right_top() + vec2(-23., 20.), vec2(30., 18.));
    ui.painter().rect_filled(
        track,
        9,
        Color32::from_rgb(78, 78, 93).lerp_to_gamma(VIOLET, t),
    );
    ui.painter()
        .circle_filled(track.left_center() + vec2(9. + 12. * t, 0.), 6.5, WHITE);
    response
}

fn inventory(ui: &mut Ui) {
    let link = row(ui, Icon::Gift, "Инвентарь Twitch", None);
    link.widget_info(|| WidgetInfo::labeled(WidgetType::Link, true, "Инвентарь Twitch"));
    Icon::External.paint(
        ui.painter(),
        link.rect.right_center() - vec2(22., 0.),
        16.,
        MUTED,
    );
    if link
        .on_hover_text("Открыть в браузере по умолчанию")
        .clicked()
    {
        ui.ctx().open_url(egui::OpenUrl::new_tab(
            "https://www.twitch.tv/drops/inventory",
        ));
    }
}

fn session_button(ui: &mut Ui, running: bool) -> egui::Response {
    let (label, fill, fg) = if running {
        ("Остановить", SIDEBAR.lerp_to_gamma(CORAL, 0.14), CORAL)
    } else {
        ("Начать фарм", VIOLET, Color32::WHITE)
    };
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 44.), Sense::click());
    response.widget_info(|| WidgetInfo::labeled(WidgetType::Button, ui.is_enabled(), label));
    let tint = if response.is_pointer_button_down_on() {
        0.19
    } else if response.hovered() || response.has_focus() {
        0.1
    } else {
        0.
    };
    let p = ui.painter();
    p.rect_filled(rect, 22, fill.lerp_to_gamma(fg, tint));
    let bounds = p.text(
        rect.center() + vec2(10., 0.),
        Align2::CENTER_CENTER,
        label,
        heading_font(15.),
        fg,
    );
    let c = bounds.left_center() - vec2(15., 0.);
    if running {
        p.rect_filled(Rect::from_center_size(c, vec2(11., 11.)), 2, fg);
    } else {
        p.add(egui::Shape::convex_polygon(
            vec![c + vec2(-4., -6.), c + vec2(6., 0.), c + vec2(-4., 6.)],
            fg,
            Stroke::NONE,
        ));
    }
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn account(ui: &mut Ui, state: &Snapshot, editing: bool) -> bool {
    ui.separator();
    ui.add_space(6.);
    let connected = state.account.is_some();
    let name = state.account.as_deref().unwrap_or(if state.busy {
        "Подключение…"
    } else {
        "Не подключён"
    });
    let mut logout = false;
    ui.horizontal(|ui| {
        let (avatar, _) = ui.allocate_exact_size(vec2(36., 36.), Sense::hover());
        let p = ui.painter();
        p.circle_filled(avatar.center(), 18., SIDEBAR.lerp_to_gamma(VIOLET, 0.22));
        Icon::User.paint(p, avatar.center(), 21., LILAC);
        if connected {
            p.circle(
                avatar.right_bottom() - vec2(4., 5.),
                4.5,
                GREEN,
                Stroke::new(2.0_f32, SIDEBAR),
            );
        }
        let width = ui.available_width() - if connected { 38. } else { 0. };
        ui.allocate_ui_with_layout(vec2(width, 38.), Layout::top_down(Align::Min), |ui| {
            ui.set_width(width);
            ui.spacing_mut().item_spacing.y = 3.;
            ui.add(Label::new(title(name, 14., WHITE)).truncate())
                .on_hover_text(name);
            ui.label(text("Аккаунт Twitch", 12., MUTED));
        });
        if connected {
            logout = ui
                .add_enabled_ui(editing, |ui| {
                    let (rect, button) = ui.allocate_exact_size(vec2(28., 32.), Sense::click());
                    button.widget_info(|| {
                        WidgetInfo::labeled(WidgetType::Button, editing, "Выйти из аккаунта")
                    });
                    let color = if button.hovered() || button.has_focus() {
                        ui.painter().circle_filled(rect.center(), 16., RAISED);
                        CORAL
                    } else {
                        MUTED
                    };
                    Icon::Exit.paint(ui.painter(), rect.center(), 18., color);
                    button
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .on_hover_text("Выйти из аккаунта")
                        .on_disabled_hover_text("Остановите сессию, чтобы выйти из аккаунта")
                        .clicked()
                })
                .inner;
        }
    });
    logout
}

impl View {
    pub(super) fn controls(&mut self, ui: &mut Ui, state: &Snapshot) -> Option<Command> {
        let mut action = None;
        ui.horizontal(|ui| {
            ui.add_space(6.);
            self.brand(ui, 30.);
            ui.label(title("Drops", 21., WHITE));
        });
        ui.add_space(18.);
        ui.horizontal(|ui| {
            ui.add_space(7.);
            ui.label(text("Категория Twitch", 13., MUTED));
        });
        let editing = !state.busy && !state.running && !state.claiming;
        let submit = self.category.show(ui, editing, &mut self.thumbnails);
        if self.category.save_failed {
            ui.label(text("Не удалось сохранить категорию", 13., CORAL));
        }
        ui.add_space(4.);
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 2.;
            ui.add_enabled_ui(editing, |ui| {
                switch(ui, &mut self.claim, Icon::Sparkles, "Автосбор наград", None)
                    .on_hover_text("Забирать доступные награды выбранной категории.");
            });
            #[cfg(target_os = "macos")]
            {
                use crate::power::Status;
                let caption = match state.sleep {
                    _ if self.sleep_save_failed => ("Не удалось сохранить", CORAL),
                    Status::Active if self.keep_awake => ("От сети · автосон отключён", GREEN),
                    Status::Battery => ("Без питания · сон разрешён", MUTED),
                    Status::Error => ("Не удалось отключить сон", CORAL),
                    _ => ("Только при питании от сети", MUTED),
                };
                switch(ui, &mut self.keep_awake, Icon::Moon, "Не давать Mac уснуть", Some(caption))
                    .on_hover_text("Действует во время фарма и ожидания следующего дня. Экран может гаснуть, крышку оставьте открытой.");
            }
        });
        ui.add_space(10.);
        let enabled = editing && state.account.is_some() && !self.category.text.trim().is_empty();
        let clicked = ui
            .add_enabled_ui(enabled || state.running, |ui| {
                session_button(ui, state.running).clicked()
            })
            .inner;
        if state.running && clicked {
            action = Some(Command::Stop);
        } else if enabled && (clicked || submit) {
            action = Some(Command::Start {
                category: self.category.confirm(),
                claim: self.claim,
            });
        }

        if state.account.is_some() {
            ui.add_space(4.);
            inventory(ui);
        }
        ui.add_space((ui.available_height() - 78.).max(16.));
        if account(ui, state, editing) {
            action = Some(Command::Logout);
        }
        action
    }
}
