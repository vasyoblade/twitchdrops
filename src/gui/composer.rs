//! The page for choosing a game, built around one large field.
use eframe::egui::{Key, Label, Rect, Sense, Ui, Vec2, vec2};

use super::{
    CORAL, Command, Icon, MUTED, Page, Snapshot, VIOLET, View, WHITE, games, middle, text, title,
    widgets::{self, Tone},
};

const COVER: Vec2 = vec2(75., 100.);
// The field, the row of buttons and the margins of the card around them.
const HEIGHT: f32 = 44. + 8. + 36. + 18.;

impl View {
    /// Farm the game in the field, or explain why it can't be done.
    pub(super) fn start(&mut self) -> Option<Command> {
        match self.category.game() {
            Ok(game) => {
                let category = self.category.confirm();
                self.active = Some(game.slug.clone());
                self.games.add(game);
                self.page = Page::Session;
                Some(Command::Start {
                    category,
                    claim: self.claim,
                })
            }
            Err(error) => {
                self.problem = Some((self.category.text.clone(), error.to_string()));
                None
            }
        }
    }

    pub(super) fn composer(&mut self, ui: &mut Ui, state: &Snapshot) -> Option<Command> {
        middle(ui, |ui| {
            if let Some(error) = state.error.as_ref().filter(|_| !state.running) {
                super::alert(ui, error);
                ui.add_space(10.);
            }
            // The game in the field may be the one that is already running.
            let slug = self.category.game().ok().map(|game| game.slug);
            let current = self.active.clone().filter(|_| state.running);
            let same = current.is_some() && current == slug;
            self.hero(ui, current.as_deref().filter(|_| !same), same);
            ui.add_space(22.);

            let mut action = None;
            let size = vec2(ui.available_width(), HEIGHT);
            let card = Rect::from_min_size(ui.cursor().min, size);
            widgets::card(8).show(ui, |ui| {
                ui.set_height(HEIGHT - 18.);
                ui.spacing_mut().item_spacing.y = 8.;
                let submit = self
                    .category
                    .show(ui, !state.busy, card, &mut self.thumbnails)
                    // The game may be chosen without touching the field.
                    || (!self.engaged && ui.input(|i| i.key_pressed(Key::Enter)));
                action = self.toolbar(ui, state, current.is_some(), same, submit);
            });

            let problem = self
                .problem
                .as_ref()
                .filter(|(input, _)| *input == self.category.text)
                .map(|(_, reason)| reason.as_str())
                .or(self.category.save_failed.then_some(
                    "Не удалось запомнить игру. После перезапуска её придётся выбрать снова.",
                ));
            ui.add_space(8.);
            ui.vertical_centered(|ui| {
                if let Some(problem) = problem {
                    ui.label(text(problem, 13., CORAL));
                } else if self.games.list.is_empty() {
                    ui.hyperlink_to(
                        text("Посмотреть, где сейчас есть награды", 13., super::LILAC),
                        "https://www.twitch.tv/drops/campaigns",
                    );
                }
            });
            action
        })
    }

    fn hero(&mut self, ui: &mut Ui, other: Option<&str>, same: bool) {
        let game = self.category.selected().cloned();
        let name = game.as_ref().map(games::title);
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), COVER.y), Sense::hover());
        widgets::glow(ui, rect.center(), 150., VIOLET.gamma_multiply(0.2));
        if let (Some(game), Some(name)) = (&game, &name) {
            // The last game is remembered without its cover, but the list has it.
            let known = self.games.get(&game.slug).and_then(|e| e.cover.as_deref());
            let art = self
                .thumbnails
                .cover(game.cover_url.as_deref().or(known), true);
            let spot = Rect::from_center_size(rect.center(), COVER);
            widgets::cover(ui, spot, art.as_ref(), name, 10);
        } else {
            self.brand(ui, rect.center(), 76.);
        }
        ui.add_space(14.);
        ui.vertical_centered(|ui| {
            ui.spacing_mut().item_spacing.y = 5.;
            let name = name.as_deref().unwrap_or("Что будем фармить?");
            ui.add(Label::new(title(name, 26., WHITE)).truncate());
            let hint = if same {
                "Фарм этой игры уже идёт".to_owned()
            } else if let Some(other) = other {
                let other = self.games.get(other).map_or(other, |game| &game.name);
                format!("Фарм «{other}» остановится")
            } else {
                "Drops сам найдёт стрим. Видео и звук не загружаются.".to_owned()
            };
            ui.add(Label::new(text(hint, 14., MUTED)).truncate());
        });
    }

    fn toolbar(
        &mut self,
        ui: &mut Ui,
        state: &Snapshot,
        running: bool,
        same: bool,
        submit: bool,
    ) -> Option<Command> {
        let mut action = None;
        let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 36.), Sense::hover());
        widgets::inside(ui, row, widgets::from_left(), |ui| {
            ui.spacing_mut().item_spacing.x = 6.;
            widgets::chip(ui, &mut self.claim, Icon::Sparkles, "Автосбор")
                .on_hover_text("Забирать награды, как только Twitch их засчитает");
            #[cfg(target_os = "macos")]
            widgets::chip(ui, &mut self.keep_awake, Icon::Moon, "Не давать уснуть").on_hover_text(
                "Mac не заснёт во время фарма, пока подключён к питанию. Экран может гаснуть, крышку оставьте открытой.",
            );
        });
        widgets::inside(ui, row, widgets::from_right(), |ui| {
            if same {
                let open = widgets::button(ui, Tone::Quiet, None, "Открыть сессию", vec2(0., 36.));
                if open.clicked() || submit {
                    self.page = Page::Session;
                }
                return;
            }
            let ready = !state.busy && !state.claiming && !self.category.text.trim().is_empty();
            let label = if running {
                "Переключить"
            } else {
                "Начать фарм"
            };
            let clicked = ui
                .add_enabled_ui(ready, |ui| {
                    widgets::button(ui, Tone::Primary, Some(Icon::Play), label, vec2(0., 36.))
                        .on_disabled_hover_text(if state.claiming {
                            "Дождитесь, пока Twitch выдаст награды"
                        } else {
                            "Сначала выберите игру"
                        })
                        .clicked()
                })
                .inner;
            if ready && (clicked || submit) {
                action = self.start();
            }
        });
        action
    }
}
