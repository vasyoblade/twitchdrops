use std::{
    fs,
    path::PathBuf,
    sync::mpsc::{self, Receiver, TryRecvError},
    time::{Duration, Instant},
};

use eframe::egui::{
    self, Align, Button, Context, Frame, Key, Layout, Margin, Modifiers, Popup, PopupCloseBehavior,
    Stroke, TextEdit, Ui,
    text::{CCursor, CCursorRange},
};

use super::{BORDER, LILAC, MUTED, PANEL, WHITE, text};
use crate::search::{Game, Search};
use crate::{api, twitch};

const DELAY: Duration = Duration::from_millis(250);
const CATEGORY_URL: &str = "https://twitch.tv/directory/category/";
type Reply = (String, anyhow::Result<Vec<Game>>);

#[derive(Default)]
pub(super) struct CategoryField {
    pub text: String,
    selected: Option<Game>,
    save_path: Option<PathBuf>,
    pub save_failed: bool,
    open: bool,
    highlighted: Option<usize>,
    games: Vec<Game>,
    loading: bool,
    failed: bool,
    due: Option<Instant>,
    response: Option<Receiver<Reply>>,
}

impl CategoryField {
    pub fn restore(path: PathBuf, initial: Option<String>) -> Self {
        let mut field = Self::default();
        if let Some(text) = initial {
            field.text = text;
        } else if let Ok(data) = fs::read(&path)
            && let Ok(game) = serde_json::from_slice::<Game>(&data)
            && !game.name.trim().is_empty()
            && game.name.len() <= 200
            && !game.name.contains(char::is_control)
        {
            field.text = game.name.clone();
            field.selected = Some(game);
            if twitch::category(&field.target()).ok().as_deref()
                != field.selected.as_ref().map(|g| g.slug.as_str())
            {
                field = Self::default();
            }
        }
        field.save_path = Some(path);
        field
    }

    fn select(&mut self, game: Game) {
        self.text = game.name.clone();
        self.selected = Some(game);
        self.remember();
    }

    pub fn confirm(&mut self) -> String {
        // An autocomplete choice is already saved, even before Start is clicked.
        if self.selected.is_none() || self.save_failed {
            self.remember();
        }
        self.target()
    }

    fn remember(&mut self) {
        let Some(path) = &self.save_path else { return };
        let Ok(slug) = twitch::category(&self.target()) else {
            return;
        };
        // Only keep the category path from pasted links, never a query or fragment.
        let name = if self.text.contains("://") {
            format!("{CATEGORY_URL}{slug}")
        } else {
            self.text.trim().to_owned()
        };
        self.save_failed = api::save_json(path, &Game { name, slug }).is_err();
    }

    fn target(&self) -> String {
        // Keep the exact Twitch slug, including distinguishing suffixes and double hyphens.
        match &self.selected {
            Some(game)
                if game.name == self.text
                    && crate::campaign::normalize(&game.name) != game.slug =>
            {
                format!("{CATEGORY_URL}{}", game.slug)
            }
            _ => self.text.trim().to_owned(),
        }
    }

    fn begin(&mut self) {
        self.highlighted = None;
        self.games.clear();
        self.failed = false;
        let s = self.text.trim();
        self.open =
            !s.is_empty() && s.len() <= 200 && !s.contains("://") && !s.contains(char::is_control);
        self.loading = self.open;
        self.due = self.open.then(|| Instant::now() + DELAY);
    }

    fn receive(&mut self, (query, reply): Reply) {
        if self.open && query == self.text.trim() {
            self.due = None;
            self.loading = false;
            self.failed = reply.is_err();
            self.games = reply.unwrap_or_default();
            self.highlighted = None;
        }
    }

    // Keep only the latest input and at most one outstanding request. Neither a slow
    // search nor a timeout should delay login, stopping or a manual category entry.
    pub fn poll(&mut self, ctx: &Context, search: &Search) {
        if let Some(rx) = &self.response {
            match rx.try_recv() {
                Ok(reply) => {
                    self.response = None;
                    self.receive(reply);
                    ctx.request_repaint();
                }
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => {
                    self.response = None;
                    if self.due.is_none() {
                        self.failed = true;
                        self.loading = false;
                    }
                }
            }
        }
        let Some(due) = self.due.filter(|_| self.open) else {
            return;
        };
        let wait = due.saturating_duration_since(Instant::now());
        if !wait.is_zero() {
            ctx.request_repaint_after(wait);
            return;
        }
        self.due = None;
        let (tx, rx) = mpsc::channel();
        self.response = Some(rx);
        let query = self.text.trim().to_owned();
        let client = search.clone();
        let repaint = ctx.clone();
        std::thread::spawn(move || {
            let reply = client.games(&query);
            let _ = tx.send((query, reply));
            repaint.request_repaint();
        });
    }

    fn keyboard(&mut self, ui: &Ui) -> Option<usize> {
        ui.input_mut(|input| {
            if input.key_pressed(Key::Tab) || input.consume_key(Modifiers::NONE, Key::Escape) {
                self.open = false;
                return None;
            }
            let count = self.games.len();
            if count > 0 {
                if input.consume_key(Modifiers::NONE, Key::ArrowDown) {
                    self.highlighted = Some(self.highlighted.map_or(0, |i| (i + 1) % count));
                }
                if input.consume_key(Modifiers::NONE, Key::ArrowUp) {
                    self.highlighted = Some(
                        self.highlighted
                            .map_or(count - 1, |i| (i + count - 1) % count),
                    );
                }
            }
            // Don't start a session with a partial name while Twitch is still replying.
            if self.loading {
                input.consume_key(Modifiers::NONE, Key::Enter);
                return None;
            }
            if count > 0 && input.consume_key(Modifiers::NONE, Key::Enter) {
                return Some(self.highlighted.unwrap_or(0));
            }
            None
        })
    }

    pub fn show(&mut self, ui: &mut Ui, editing: bool) -> bool {
        let id = ui.make_persistent_id("game-search");
        if !editing {
            self.open = false;
        }
        let mut choice = None;
        if editing && ui.memory(|m| m.has_focus(id)) {
            if self.open {
                choice = self.keyboard(ui);
            } else if ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::ArrowDown)) {
                self.begin();
            }
        }
        let input = ui.add_enabled(
            editing,
            TextEdit::singleline(&mut self.text)
                .id(id)
                .desired_width(f32::INFINITY)
                .hint_text("Например, Dota 2")
                .char_limit(200)
                .margin(Margin::symmetric(11, 10)),
        );
        if input.changed() {
            self.selected = None;
            self.save_failed = false;
            self.begin();
            choice = None;
        } else if input.clicked() && !self.open && editing {
            self.begin();
        }
        let submit = input.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
        if submit {
            self.open = false;
        }
        let mut open = self.open;
        Popup::from_response(&input)
            .open_bool(&mut open)
            .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
            .frame(
                Frame::popup(ui.style())
                    .inner_margin(5)
                    .corner_radius(8)
                    .fill(PANEL)
                    .stroke(Stroke::new(1.0_f32, BORDER)),
            )
            .gap(4.)
            .width(input.rect.width())
            .layout(Layout::top_down_justified(Align::Min))
            .show(|ui| {
                ui.set_width(input.rect.width() - 12.);
                ui.spacing_mut().item_spacing.y = 2.;
                if self.games.is_empty() {
                    let label = if self.loading {
                        "Поиск игр…"
                    } else if self.failed {
                        "Поиск недоступен. Введите игру вручную."
                    } else {
                        "Совпадений нет"
                    };
                    ui.label(text(label, 14., MUTED));
                }
                for (i, game) in self.games.iter().enumerate() {
                    let selected = self.highlighted == Some(i);
                    let duplicate = self
                        .games
                        .iter()
                        .any(|g| g.name == game.name && g.slug != game.slug);
                    let label = if duplicate {
                        format!("{} · {}", game.name, game.slug)
                    } else {
                        game.name.clone()
                    };
                    let row = ui
                        .add(
                            Button::selectable(
                                selected,
                                text(label, 14., if selected { LILAC } else { WHITE }),
                            )
                            .truncate()
                            .min_size(egui::vec2(0., 32.)),
                        )
                        .on_hover_text(&game.name);
                    if row.clicked() {
                        choice = Some(i);
                    }
                }
            });
        self.open = open || (self.open && input.clicked());
        if let Some(game) = choice.and_then(|i| self.games.get(i)).cloned() {
            self.select(game);
            self.open = false;
            input.request_focus();
            let mut edit = TextEdit::load_state(ui.ctx(), id).unwrap_or_default();
            edit.cursor
                .set_char_range(Some(CCursorRange::one(CCursor::new(
                    self.text.chars().count(),
                ))));
            TextEdit::store_state(ui.ctx(), id, edit);
            ui.ctx().request_repaint();
            return false;
        }
        submit
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn game() -> Game {
        Game {
            name: "Dots".into(),
            slug: "dots-2013".into(),
        }
    }

    #[test]
    fn restores_confirmed_categories_and_respects_explicit_input() -> anyhow::Result<()> {
        let dir = std::env::temp_dir().join(format!(
            "drops-category-{}-{}",
            std::process::id(),
            chrono::Utc::now().timestamp_nanos_opt().unwrap()
        ));
        fs::create_dir(&dir)?;
        let path = dir.join("last-category.json");
        let restore = || CategoryField::restore(path.clone(), None);
        let mut field = restore();
        assert!(field.text.is_empty());
        field.select(game());
        let restored = restore();
        assert_eq!(restored.text, "Dots");
        assert_eq!(twitch::category(&restored.target())?, "dots-2013");
        assert!(!restored.open && restored.due.is_none());

        let mut manual = CategoryField::restore(path.clone(), Some("Rust".into()));
        assert_eq!(manual.text, "Rust");
        assert_eq!(restore().text, "Dots");
        assert_eq!(manual.confirm(), "Rust");
        assert_eq!(restore().text, "Rust");
        manual.text = "https://example.org/invalid".into();
        manual.confirm();
        assert_eq!(restore().text, "Rust");

        manual.text = "https://www.twitch.tv/directory/category/a--b?ref=extra#fragment".into();
        manual.confirm();
        let restored = restore();
        assert_eq!(restored.text, format!("{CATEGORY_URL}a--b"));
        assert_eq!(twitch::category(&restored.target())?, "a--b");
        fs::write(&path, b"broken")?;
        assert!(restore().text.is_empty());
        fs::remove_file(&path)?;
        fs::remove_dir(dir)?;
        Ok(())
    }

    #[test]
    fn ignores_late_results_and_skips_links() {
        let mut field = CategoryField {
            text: "dot".into(),
            ..Default::default()
        };
        field.begin();
        field.receive(("do".into(), Ok(vec![game()])));
        assert!(field.loading && field.games.is_empty());
        field.receive(("dot".into(), Ok(vec![game()])));
        assert_eq!(field.games, [game()]);
        field.text = "https://www.twitch.tv/directory/category/rust".into();
        field.begin();
        assert!(!field.open && field.due.is_none());
    }

    #[test]
    fn passes_exact_selected_category_until_edited() {
        let mut field = CategoryField::default();
        field.select(game());
        assert_eq!(
            crate::twitch::category(&field.target()).unwrap(),
            "dots-2013"
        );
        field.text = "Rust".into();
        assert_eq!(field.target(), "Rust");
    }
}
