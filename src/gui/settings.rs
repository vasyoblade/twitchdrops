//! Preferences, the account and the application itself.
use eframe::egui::{
    Color32, FontId, Frame, Label, Rect, ScrollArea, Sense, Stroke, Ui, pos2, text::LayoutJob, vec2,
};

use super::{
    CORAL, Command, FAINT, Icon, LINE, MUTED, Snapshot, VERSION, View, WHITE, text, title,
    widgets::{self, Tone},
};

const BUTTON: f32 = 34.;
const NOT_SAVED: &str = "Не удалось сохранить, после перезапуска настройка сбросится";

/// An icon with a name and an explanation, and room for a control on the right.
fn row<R>(
    ui: &mut Ui,
    icon: Icon,
    name: &str,
    (caption, color): (&str, Color32),
    width: f32,
    control: impl FnOnce(&mut Ui, Rect) -> R,
) -> R {
    const LEFT: f32 = 48.;
    const RIGHT: f32 = 16.;
    let room = (ui.available_width() - LEFT - RIGHT - width - 14.).max(1.);
    let wrapped = |value: &str, size, color| {
        let font = FontId::proportional(size);
        ui.painter()
            .layout_job(LayoutJob::simple(value.to_owned(), font, color, room))
    };
    let name = wrapped(name, 14., WHITE);
    let caption = wrapped(caption, 12.5, color);
    let text = name.size().y + 3. + caption.size().y;
    let size = vec2(ui.available_width(), (text + 28.).max(62.));
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let p = ui.painter();
    icon.paint(p, rect.left_center() + vec2(26., 0.), 18., MUTED);
    let top = pos2(rect.left() + LEFT, rect.center().y - text / 2.);
    let below = top + vec2(0., name.size().y + 3.);
    p.galley(top, name, WHITE);
    p.galley(below, caption, color);
    let spot = Rect::from_min_max(
        pos2(rect.right() - RIGHT - width, rect.top()),
        pos2(rect.right() - RIGHT, rect.bottom()),
    );
    widgets::inside(ui, spot, widgets::from_right(), |ui| control(ui, rect))
}

fn group<R>(ui: &mut Ui, name: &str, add: impl FnOnce(&mut Ui) -> R) -> R {
    ui.add_space(20.);
    ui.horizontal(|ui| {
        ui.add_space(2.);
        ui.label(text(name, 13., FAINT));
    });
    ui.add_space(2.);
    widgets::card(0)
        .show(ui, |ui| {
            ui.take_available_width();
            ui.spacing_mut().item_spacing.y = 0.;
            add(ui)
        })
        .inner
}

fn rule(ui: &Ui) {
    let left = ui.max_rect().left() + 48.;
    ui.painter().hline(
        left..=ui.max_rect().right(),
        ui.cursor().top(),
        Stroke::new(1.0_f32, LINE),
    );
}

impl View {
    pub(super) fn settings(&mut self, ui: &mut Ui, state: &Snapshot) -> Option<Command> {
        ui.add_space(8.);
        ui.label(title("Настройки", 26., WHITE));
        group(ui, "Фарм", |ui| {
            let name = "Автосбор наград";
            let caption = if self.save_failed {
                (NOT_SAVED, CORAL)
            } else {
                (
                    "Забирать награды текущего дня, как только Twitch их засчитает",
                    MUTED,
                )
            };
            row(ui, Icon::Sparkles, name, caption, 36., |ui, rect| {
                widgets::switch(ui, rect, &mut self.claim, name)
            });
            #[cfg(target_os = "macos")]
            {
                rule(ui);
                let name = "Не давать Mac уснуть";
                row(ui, Icon::Moon, name, self.sleep(state), 36., |ui, rect| {
                    widgets::switch(ui, rect, &mut self.keep_awake, name)
                });
            }
            rule(ui);
            let name = "Восстанавливать сессию";
            let caption = if self.save_failed {
                (NOT_SAVED, CORAL)
            } else {
                (
                    "При запуске продолжать фарм или ожидание следующего дня",
                    MUTED,
                )
            };
            row(ui, Icon::Refresh, name, caption, 36., |ui, rect| {
                widgets::switch(ui, rect, &mut self.restore_session, name)
            });
        });

        let mut action = None;
        group(ui, "Аккаунт", |ui| {
            let name = state.account.as_deref().unwrap_or_default();
            let (caption, enabled) = if state.running {
                ("Twitch · чтобы выйти, остановите фарм", false)
            } else {
                ("Twitch", !state.busy && !state.claiming)
            };
            row(ui, Icon::User, name, (caption, MUTED), 96., |ui, _| {
                ui.add_enabled_ui(enabled, |ui| {
                    if widgets::button(ui, Tone::Danger, None, "Выйти", vec2(0., BUTTON)).clicked()
                    {
                        action = Some(Command::Logout);
                    }
                });
            });
        });

        #[cfg(any(target_os = "macos", windows))]
        group(ui, "В фоне", |ui| {
            let name = "Системные уведомления";
            let mut enabled = self.notifications.is_enabled();
            let caption = if self.save_failed {
                (NOT_SAVED, CORAL)
            } else if self.notifications.denied() {
                ("Разрешите уведомления для Drops в настройках macOS", CORAL)
            } else {
                ("Новые награды, завершение кампании и ошибки фарма", MUTED)
            };
            row(ui, Icon::Bell, name, caption, 36., |ui, rect| {
                widgets::switch(ui, rect, &mut enabled, name)
            });
            if enabled != self.notifications.is_enabled() {
                self.notifications.set(enabled);
            }
            rule(ui);
            let name = "Автозапуск";
            let caption = self.startup_error.as_deref().map_or(
                ("Открывать Drops в фоне при входе в систему", MUTED),
                |error| (error, CORAL),
            );
            row(ui, Icon::Power, name, caption, 36., |ui, rect| {
                widgets::switch(ui, rect, &mut self.autostart, name)
            });
            rule(ui);
            let name = "Работать после закрытия окна";
            #[cfg(target_os = "macos")]
            let hint = "Открыть Drops или завершить работу можно из строки меню";
            #[cfg(windows)]
            let hint = "Открыть Drops или завершить работу можно из меню значка в трее";
            let caption = if self.save_failed {
                (NOT_SAVED, CORAL)
            } else {
                (hint, MUTED)
            };
            row(ui, Icon::Tray, name, caption, 36., |ui, rect| {
                widgets::switch(ui, rect, &mut self.close_to_tray, name)
            });
        });

        group(ui, "О приложении", |ui| {
            let name = format!("Drops {VERSION}");
            #[cfg(any(target_os = "macos", windows))]
            {
                let caption = self.updater.caption();
                row(
                    ui,
                    Icon::Download,
                    &name,
                    (&caption, MUTED),
                    190.,
                    |ui, _| {
                        self.updater.control(ui, BUTTON);
                    },
                );
            }
            #[cfg(not(any(target_os = "macos", windows)))]
            row(
                ui,
                Icon::Download,
                &name,
                ("Twitch Drops без видео", MUTED),
                0.,
                |_, _| (),
            );
            rule(ui);
            let id = ui.id().with("license");
            let mut open = ui.data(|d| d.get_temp(id)).unwrap_or(false);
            let caption = ("Открытая лицензия SIL OFL 1.1 · rsms.me/inter", MUTED);
            row(
                ui,
                Icon::Font,
                "Шрифт Inter",
                caption,
                120.,
                |ui, _| {
                    let label = if open {
                        "Скрыть"
                    } else {
                        "Лицензия"
                    };
                    if widgets::button(ui, Tone::Quiet, None, label, vec2(0., BUTTON)).clicked() {
                        open = !open;
                    }
                },
            );
            ui.data_mut(|d| d.insert_temp(id, open));
            if open {
                rule(ui);
                let license = include_str!("../../assets/inter/LICENSE.txt");
                ScrollArea::vertical().max_height(240.).show(ui, |ui| {
                    Frame::new().inner_margin(16).show(ui, |ui| {
                        ui.add(Label::new(text(license, 12.5, MUTED)).selectable(true));
                    });
                });
            }
        });
        action
    }

    #[cfg(target_os = "macos")]
    pub(super) fn sleep(&self, state: &Snapshot) -> (&'static str, Color32) {
        use crate::power::Status;
        match state.sleep {
            _ if self.sleep_save_failed => (NOT_SAVED, CORAL),
            Status::Active if self.keep_awake => {
                ("Сейчас действует. Экран может гаснуть", super::GREEN)
            }
            Status::Battery if self.keep_awake => {
                ("Mac работает от батареи, поэтому может уснуть", MUTED)
            }
            Status::Error if self.keep_awake => ("macOS не дала отключить сон", CORAL),
            _ if self.page == super::Page::New => {
                ("Только при питании от сети и открытой крышке", MUTED)
            }
            _ => (
                "Во время фарма и только от сети. Крышку MacBook оставьте открытой",
                MUTED,
            ),
        }
    }
}
