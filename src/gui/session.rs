use std::time::SystemTime;

use eframe::egui::{
    Align, Align2, Color32, Frame, Label, Layout, Response, Sense, Stroke, Ui, Vec2, vec2,
};

use super::{
    BORDER, CORAL, GREEN, Icon, LILAC, MUTED, PANEL, Snapshot, VIOLET, WHITE, check_times,
    heading_font, text, title, traffic,
};

fn heading(ui: &mut Ui, state: &Snapshot) {
    let (badge, color) = if state.error.is_some() {
        ("Ошибка", CORAL)
    } else if state.running && state.channel.is_some() {
        ("Активно", GREEN)
    } else if state.running || state.busy {
        ("Ожидание", LILAC)
    } else if state.updated.is_some() {
        ("Остановлено", MUTED)
    } else {
        ("Не запущено", MUTED)
    };
    ui.horizontal(|ui| {
        ui.set_height(30.);
        ui.label(title("Сессия", 24., WHITE));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let label = ui
                .painter()
                .layout_no_wrap(badge.to_owned(), heading_font(13.), color);
            let (rect, _) = ui.allocate_exact_size(vec2(label.size().x + 36., 26.), Sense::hover());
            let p = ui.painter();
            p.rect_filled(rect, 13, color.gamma_multiply(0.11));
            p.circle_filled(rect.left_center() + vec2(14., 0.), 3.4, color);
            let bounds =
                Align2::LEFT_CENTER.anchor_size(rect.left_center() + vec2(25., 0.), label.size());
            p.galley(bounds.min, label, color);
        });
    });
}

fn channel(ui: &mut Ui, state: &Snapshot) {
    let live = state.running && state.channel.is_some();
    let idle = !state.running && state.channel.is_none() && state.category.is_empty();
    let name = state.channel.as_deref().unwrap_or(if idle {
        "Готово к старту"
    } else if state.running {
        "Ожидание канала"
    } else {
        "Канал не выбран"
    });
    ui.horizontal(|ui| {
        ui.set_height(50.);
        ui.spacing_mut().item_spacing.x = 12.;
        let (tile, _) = ui.allocate_exact_size(Vec2::splat(46.), Sense::hover());
        ui.painter()
            .circle_filled(tile.center(), 23., PANEL.lerp_to_gamma(VIOLET, 0.24));
        Icon::Broadcast.paint(ui.painter(), tile.center(), 27., LILAC);
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 3.;
            ui.allocate_ui_with_layout(
                vec2(ui.available_width(), 24.),
                Layout::right_to_left(Align::Center),
                |ui| {
                    if live {
                        ui.spacing_mut().item_spacing.x = 6.;
                        ui.label(text(state.viewers.to_string(), 14., MUTED))
                            .on_hover_text("Зрителей на канале");
                        let (eye, _) = ui.allocate_exact_size(Vec2::splat(17.), Sense::hover());
                        Icon::Eye.paint(ui.painter(), eye.center(), 17., MUTED);
                    }
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        ui.add(Label::new(title(name, 19., WHITE)).truncate())
                            .on_hover_text(name);
                    });
                },
            );
            let subtitle = if idle {
                "Подберём канал с Drops"
            } else if state.category.is_empty() {
                "Twitch"
            } else {
                &state.category
            };
            ui.add(Label::new(text(subtitle, 14., LILAC)).truncate())
                .on_hover_text(subtitle);
        });
    });
    if !idle && !state.status.is_empty() {
        ui.label(text(&state.status, 13.5, MUTED));
    }
}

fn metric(ui: &mut Ui, icon: Icon, label: &str, value: String, color: Color32) -> Response {
    ui.spacing_mut().item_spacing = vec2(6., 5.);
    ui.horizontal(|ui| {
        ui.set_height(18.);
        let (slot, _) = ui.allocate_exact_size(Vec2::splat(16.), Sense::hover());
        icon.paint(ui.painter(), slot.center(), 16., MUTED);
        ui.label(text(label, 13., MUTED));
    });
    ui.label(title(value, 15., color))
}

pub(super) fn show(ui: &mut Ui, state: &Snapshot, thumbnail_bytes: u64) {
    heading(ui, state);
    ui.add_space(6.);
    Frame::new()
        .fill(PANEL)
        .corner_radius(20)
        .inner_margin(18)
        .show(ui, |ui| {
            ui.take_available_width();
            channel(ui, state);
            if !state.running && state.updated.is_none() && state.bytes == 0 && thumbnail_bytes == 0
            {
                return;
            }
            ui.add_space(4.);
            ui.painter().hline(
                ui.max_rect().x_range(),
                ui.cursor().top(),
                Stroke::new(1.0_f32, BORDER),
            );
            ui.add_space(14.);
            let (last, next) = check_times(state, SystemTime::now());
            let traffic_column = if next.is_some() { 2 } else { 1 };
            let wide = ui.available_width() >= 520.;
            ui.columns(traffic_column + 1, |columns| {
                metric(
                    &mut columns[0],
                    Icon::Clock,
                    if wide {
                        "Последняя проверка"
                    } else {
                        "Проверка"
                    },
                    last,
                    WHITE,
                );
                if let Some(next) = next {
                    metric(
                        &mut columns[1],
                        Icon::Refresh,
                        if wide {
                            "Следующая проверка"
                        } else {
                            "Следующая"
                        },
                        next,
                        LILAC,
                    );
                }
                metric(
                    &mut columns[traffic_column],
                    Icon::Download,
                    "Трафик",
                    traffic(state.bytes.saturating_add(thumbnail_bytes)),
                    WHITE,
                )
                .on_hover_text(format!(
                    "Из них на картинки — {}. Без заголовков и служебного трафика.",
                    traffic(thumbnail_bytes)
                ));
            });
        });
}
