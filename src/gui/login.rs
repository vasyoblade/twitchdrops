//! Signing in with a Twitch device code. There is no sidebar until it's done.
use std::time::{Duration, Instant};

use eframe::egui::{
    Align2, FontId, OpenUrl, Rect, ScrollArea, Sense, Spinner, Stroke, StrokeKind, Ui, UiBuilder,
    WidgetInfo, WidgetType, pos2, vec2,
};

use super::{
    BORDER, Command, FAINT, Icon, LILAC, MUTED, PANEL, Snapshot, Strip, VIOLET, View, WHITE,
    middle, text, title,
    widgets::{self, Tone},
    window,
};

const ACTIVATE: &str = "https://www.twitch.tv/activate";
const WIDTH: f32 = 460.;
const FOOTER: f32 = 56.;

impl View {
    pub(super) fn login(&mut self, ui: &mut Ui, strip: Strip, state: &Snapshot) -> Option<Command> {
        let area = ui.max_rect();
        let (bar, body) = area.split_top_bottom_at_y(area.top() + strip.height);
        window::drag(ui, bar);
        let (body, footer) = body.split_top_bottom_at_y(area.bottom() - FOOTER);
        #[cfg(any(target_os = "macos", windows))]
        widgets::inside(
            ui,
            footer.shrink2(vec2(24., 12.)),
            widgets::from_left(),
            |ui| {
                self.updater.row(ui);
            },
        );
        #[cfg(not(any(target_os = "macos", windows)))]
        ui.painter().text(
            footer.center(),
            Align2::CENTER_CENTER,
            format!("Drops {}", super::VERSION),
            FontId::proportional(13.),
            FAINT,
        );
        ui.scope_builder(UiBuilder::new().id_salt("login").max_rect(body), |ui| {
            // A long error does not fit above the footer of a low window.
            let scroll = ScrollArea::vertical().auto_shrink([false, false]);
            let content = scroll.show(ui, |ui| {
                let area = ui.max_rect();
                let column = Rect::from_center_size(area.center(), vec2(WIDTH, area.height()));
                let column = UiBuilder::new().max_rect(column);
                ui.scope_builder(column, |ui| {
                    middle(ui, |ui| {
                        if let Some(error) = &state.error {
                            super::alert(ui, error);
                            ui.add_space(12.);
                        }
                        ui.vertical_centered(|ui| self.sign_in(ui, state)).inner
                    })
                })
                .inner
            });
            content.inner
        })
        .inner
    }

    fn sign_in(&mut self, ui: &mut Ui, state: &Snapshot) -> Option<Command> {
        let mut action = None;
        ui.spacing_mut().item_spacing.y = 6.;
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 96.), Sense::hover());
        widgets::glow(ui, rect.center(), 150., VIOLET.gamma_multiply(0.24));
        self.brand(ui, rect.center(), 76.);
        ui.add_space(12.);
        if let Some(value) = &state.device_code {
            ui.label(title("Введите код на Twitch", 26., WHITE));
            ui.label(text(
                "Откройте twitch.tv/activate и введите этот код.",
                14.,
                MUTED,
            ));
            ui.add_space(16.);
            code(ui, value);
            ui.add_space(16.);
            let copied = self
                .copied
                .is_some_and(|at| at.elapsed() < Duration::from_secs(3));
            let (icon, label) = if copied {
                (Icon::Check, "Код скопирован")
            } else {
                (Icon::Copy, "Скопировать и открыть Twitch")
            };
            if widgets::button(ui, Tone::Primary, Some(icon), label, vec2(266., 42.)).clicked() {
                ui.ctx().copy_text(value.clone());
                ui.ctx().open_url(OpenUrl::new_tab(ACTIVATE));
                self.copied = Some(Instant::now());
            }
            ui.add_space(4.);
            if quiet(ui, "Отмена") {
                action = Some(Command::Stop);
            }
            ui.add_space(12.);
            waiting(ui, &state.status);
            ui.label(text(
                "Подтверждайте только код, который запросили сами.",
                13.,
                FAINT,
            ));
        } else if state.busy {
            ui.add_space(4.);
            waiting(ui, &state.status);
        } else {
            ui.label(title("Подключите Twitch", 26., WHITE));
            ui.label(text(
                "Drops будет смотреть стримы за вас и следить за наградами.",
                14.,
                MUTED,
            ));
            ui.add_space(16.);
            let size = vec2(230., 42.);
            // A saved sign-in usually fails only because the network was down.
            if state.can_restore {
                let retry = "Повторить подключение";
                if widgets::button(ui, Tone::Primary, Some(Icon::Refresh), retry, size).clicked() {
                    action = Some(Command::Restore);
                }
                ui.add_space(4.);
                if quiet(ui, "Войти заново") {
                    self.copied = None;
                    action = Some(Command::Login);
                }
            } else if widgets::button(ui, Tone::Primary, None, "Получить код входа", size).clicked()
            {
                self.copied = None;
                action = Some(Command::Login);
            }
            ui.add_space(18.);
            ui.label(text(
                "Автоматизация может привести к ограничению аккаунта.",
                13.,
                FAINT,
            ));
            ui.hyperlink_to(
                text("Условия Twitch", 13., LILAC),
                "https://legal.twitch.com/ru/legal/terms-of-service/",
            );
        }
        action
    }
}

fn quiet(ui: &mut Ui, label: &str) -> bool {
    ui.link(text(label, 14., MUTED)).clicked()
}

fn waiting(ui: &mut Ui, status: &str) {
    let label = ui
        .painter()
        .layout_no_wrap(status.to_owned(), FontId::proportional(13.), MUTED);
    let (row, _) = ui.allocate_exact_size(vec2(label.size().x + 24., 20.), Sense::hover());
    let spinner = Rect::from_center_size(row.left_center() + vec2(8., 0.), vec2(17., 17.));
    Spinner::new().color(LILAC).paint_at(ui, spinner);
    let origin = pos2(row.left() + 24., row.center().y - label.size().y / 2.);
    ui.painter().galley(origin, label, MUTED);
}

/// One box per character, so the code is easy to retype on a phone or a TV.
fn code(ui: &mut Ui, value: &str) {
    const GAP: f32 = 7.;
    let count = value.chars().count().max(1) as f32;
    let width = ((ui.available_width() + GAP) / count - GAP).min(42.);
    let size = vec2(count * (width + GAP) - GAP, 52.);
    let (rect, response) = ui.allocate_exact_size(size, Sense::hover());
    response.widget_info(|| WidgetInfo::labeled(WidgetType::Label, true, value));
    let p = ui.painter();
    for (i, letter) in value.chars().enumerate() {
        let corner = rect.min + vec2(i as f32 * (width + GAP), 0.);
        let cell = Rect::from_min_size(corner, vec2(width, rect.height()));
        if letter != '-' {
            p.rect(
                cell,
                11,
                PANEL.lerp_to_gamma(VIOLET, 0.12),
                Stroke::new(1.0_f32, BORDER.lerp_to_gamma(VIOLET, 0.4)),
                StrokeKind::Inside,
            );
        }
        p.text(
            cell.center(),
            Align2::CENTER_CENTER,
            letter,
            super::heading_font(24.),
            LILAC,
        );
    }
}
