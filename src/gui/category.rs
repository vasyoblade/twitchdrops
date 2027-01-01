use std::{
    fs,
    path::PathBuf,
    sync::mpsc::{self, Receiver, TryRecvError},
    time::{Duration, Instant},
};

use eframe::egui::{
    Align, Color32, Context, CornerRadius, CursorIcon, FontId, Id, Key, Label, Layout, Margin,
    Modifiers, Popup, PopupCloseBehavior, Rect, Response, ScrollArea, Sense, Stroke, StrokeKind,
    TextEdit, TextureHandle, Ui, WidgetInfo, WidgetType, pos2,
    text::{CCursor, CCursorRange, LayoutJob},
    vec2,
};

use super::{BORDER, Icon, LILAC, MUTED, TWITCH_BG, Thumbnails, VIOLET, WHITE, text, widgets};
use crate::search::{Game, Search};
use crate::{api, twitch};

const DELAY: Duration = Duration::from_millis(250);
const CATEGORY_URL: &str = "https://twitch.tv/directory/category/";
const HEIGHT: f32 = 36.;
const SEARCH_BORDER: Color32 = Color32::from_rgb(72, 72, 75);
const SEARCH_FILL: Color32 = Color32::from_rgb(50, 50, 53);
type Reply = (String, anyhow::Result<Vec<Game>>);

#[derive(Default)]
pub(super) struct CategoryField {
    pub text: String,
    selected: Option<Game>,
    focus: bool,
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
        field.focus = field.text.is_empty();
        field
    }

    pub fn select(&mut self, game: Game) {
        self.text = game.name.clone();
        self.selected = Some(game);
        self.open = false;
        self.remember();
    }

    /// The game picked from a list, unless its name has been edited since.
    pub fn selected(&self) -> Option<&Game> {
        self.selected
            .as_ref()
            .filter(|game| game.name == self.text.trim())
    }

    /// The game as it would be started now.
    pub fn game(&self) -> anyhow::Result<Game> {
        let slug = twitch::category(&self.target())?;
        Ok(Game {
            name: self.text.trim().to_owned(),
            cover_url: self.selected().and_then(|game| game.cover_url.clone()),
            slug,
        })
    }

    /// Start over with an empty, focused field.
    pub fn clear(&mut self) {
        self.text.clear();
        self.selected = None;
        self.open = false;
        self.save_failed = false;
        self.focus = true;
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
        self.save_failed = api::save_json(
            path,
            &Game {
                name,
                slug,
                cover_url: None,
            },
        )
        .is_err();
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

    /// Returns whether Enter was pressed to start the game.
    pub fn show(&mut self, ui: &mut Ui, editing: bool, thumbnails: &mut Thumbnails) -> bool {
        let id = Id::new("game-search");
        if !editing {
            self.open = false;
        }
        let mut choice = None;
        let previous = self.highlighted;
        if editing && ui.memory(|m| m.has_focus(id)) {
            if self.open {
                choice = self.keyboard(ui);
            } else if ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::ArrowDown)) {
                self.begin();
            }
        }
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), HEIGHT), Sense::hover());
        let field = rect.with_max_x(rect.right() - HEIGHT);
        let button = rect.with_min_x(field.right());
        let corners = CornerRadius {
            nw: 6,
            sw: 6,
            ..CornerRadius::ZERO
        };
        ui.painter().rect_filled(field, corners, TWITCH_BG);
        let input = widgets::inside(ui, field, widgets::from_left(), |ui| {
            if !editing {
                ui.disable();
            }
            let edit = TextEdit::singleline(&mut self.text)
                .id(id)
                .frame(false)
                .font(FontId::proportional(14.))
                .desired_width(f32::INFINITY)
                .min_size(vec2(0., HEIGHT))
                .vertical_align(Align::Center)
                .hint_text(text("Поиск игр", 14., MUTED))
                .char_limit(200)
                .margin(Margin {
                    left: 14,
                    right: 34,
                    ..Margin::ZERO
                })
                .show(ui);
            if edit.galley.size().x > edit.text_clip_rect.width()
                && !edit.response.has_focus()
                && !self.text.contains("://")
            {
                edit.response.on_hover_text(&self.text)
            } else {
                edit.response
            }
        });
        let search = widgets::inside(ui, button, widgets::from_left(), |ui| {
            if !editing {
                ui.disable();
            }
            search_button(ui)
        });
        if editing && (self.focus || search.clicked()) {
            self.focus = false;
            input.request_focus();
        }
        let border = if input.has_focus() || search.has_focus() {
            LILAC
        } else {
            SEARCH_BORDER
        };
        ui.painter().rect_stroke(
            field,
            corners,
            Stroke::new(2.0_f32, border),
            StrokeKind::Inside,
        );
        let clicked = input.clicked() || search.clicked();
        if input.changed() {
            self.selected = None;
            self.save_failed = false;
            self.begin();
            choice = None;
        } else if clicked && !self.open && editing {
            self.begin();
        }
        let submit = editing
            && input.lost_focus()
            && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter));
        if submit {
            self.open = false;
        }
        if editing && !self.text.is_empty() {
            let spot = Rect::from_center_size(field.right_center() - vec2(18., 0.), vec2(28., 28.));
            let clear = widgets::inside(ui, spot, widgets::from_left(), |ui| {
                widgets::icon_button(ui, Icon::Close, "Очистить")
            });
            if clear.clicked() {
                self.clear();
            }
        }
        let mut open = self.open;
        // Reserve space for the popup's gap, frame and bottom margin.
        let below = ui.ctx().content_rect().bottom() - rect.bottom() - 28.;
        let height = below.clamp(46., 4. * 48. - 2.);
        Popup::from_response(&input)
            .anchor(rect)
            .open_bool(&mut open)
            .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
            .frame(widgets::floating(5))
            .gap(6.)
            .width(rect.width())
            .layout(Layout::top_down_justified(Align::Min))
            .show(|ui| {
                ui.set_width(rect.width() - 12.);
                ui.spacing_mut().item_spacing.y = 2.;
                if self.games.is_empty() {
                    let label = if self.loading {
                        "Поиск игр…"
                    } else if self.failed {
                        "Поиск недоступен. Введите игру вручную."
                    } else {
                        "Совпадений нет"
                    };
                    ui.add_space(4.);
                    ui.horizontal(|ui| {
                        ui.add_space(8.);
                        ui.add(Label::new(text(label, 14., MUTED)).wrap());
                    });
                    ui.add_space(4.);
                }
                // Without a minimum it would stay as low as the line shown while loading.
                ScrollArea::vertical()
                    .max_height(height)
                    .min_scrolled_height(height)
                    .show(ui, |ui| {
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
                            let cover = game
                                .cover_url
                                .as_deref()
                                .and_then(|url| thumbnails.get(url));
                            let row = suggestion(ui, &label, cover.as_ref(), selected);
                            if selected && previous != self.highlighted {
                                row.scroll_to_me(None);
                            }
                            if row.clicked() {
                                choice = Some(i);
                            }
                        }
                    });
            });
        self.open = open || (self.open && clicked);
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

fn search_button(ui: &mut Ui) -> Response {
    let (rect, response) = ui.allocate_exact_size(vec2(HEIGHT, HEIGHT), Sense::click());
    response.widget_info(|| WidgetInfo::labeled(WidgetType::Button, ui.is_enabled(), "Поиск игр"));
    let fill = if response.hovered() || response.has_focus() {
        SEARCH_BORDER
    } else {
        SEARCH_FILL
    };
    let corners = CornerRadius {
        ne: 6,
        se: 6,
        ..CornerRadius::ZERO
    };
    ui.painter().rect_filled(rect, corners, fill);
    Icon::Search.paint(ui.painter(), rect.center(), 18., WHITE);
    response.on_hover_cursor(CursorIcon::PointingHand)
}

fn suggestion(ui: &mut Ui, title: &str, cover: Option<&TextureHandle>, selected: bool) -> Response {
    // Keep the hit area and text still when artwork arrives or is unavailable.
    let (rect, row) = ui.allocate_exact_size(vec2(ui.available_width(), 46.), Sense::click());
    row.widget_info(|| WidgetInfo::selected(WidgetType::Button, ui.is_enabled(), selected, title));
    if selected || row.hovered() || row.has_focus() {
        let fill = if selected {
            VIOLET.gamma_multiply(0.3)
        } else {
            BORDER
        };
        ui.painter().rect_filled(rect, 9, fill);
    }
    let art = Rect::from_min_size(rect.min + vec2(6., 5.), vec2(27., 36.));
    widgets::cover(ui, art, cover, title, 4);
    let left = art.right() + 9.;
    let color = if selected { LILAC } else { WHITE };
    let mut job = LayoutJob::simple(
        title.to_owned(),
        FontId::proportional(14.),
        color,
        (rect.right() - left - 5.).max(1.),
    );
    job.wrap.max_rows = 2;
    let label = ui.fonts_mut(|f| f.layout_job(job));
    let elided = label.elided;
    let origin = pos2(left, rect.center().y - label.size().y / 2.);
    ui.painter().galley(origin, label, color);
    let row = row.on_hover_cursor(CursorIcon::PointingHand);
    if elided {
        row.on_hover_text(title)
    } else {
        row
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gui::probe::{Probe, click, labels};
    use eframe::egui::{
        CentralPanel, ColorImage, Event, Frame, Pos2, RawInput, Shape, TextureOptions,
    };

    #[test]
    fn compact_header_reopens_search_and_clears_a_long_game_name() {
        let mut probe = Probe::new(210., 320.);
        let mut field = CategoryField::default();
        let mut thumbnails = Thumbnails::default();
        let mut frame = |field: &mut CategoryField, events| {
            probe.frame(events, |ctx| {
                CentralPanel::default().frame(Frame::NONE).show(ctx, |ui| {
                    let header = Rect::from_min_size(Pos2::ZERO, vec2(210., 36.));
                    widgets::inside(ui, header, widgets::from_left(), |ui| {
                        assert!(!field.show(ui, true, &mut thumbnails));
                        assert_eq!(ui.min_rect(), header);
                    });
                });
            })
        };
        let output = frame(&mut field, vec![]);
        assert_eq!(labels(&output, "Поиск игр").len(), 1);
        let game = Game {
            name: "Escape from Tarkov: Arena".into(),
            slug: "escape-from-tarkov-arena".into(),
            cover_url: None,
        };
        field.select(game.clone());
        let output = frame(&mut field, vec![]);
        assert!(output.shapes.iter().any(
            |s| matches!(&s.shape, Shape::Text(t) if t.galley.text() == game.name)
                && s.clip_rect.right() < 142.
        ));
        frame(&mut field, click(pos2(192., 18.)));
        assert!(field.open && field.loading);
        assert_eq!(field.selected(), Some(&game));
        frame(&mut field, vec![]);
        frame(&mut field, click(pos2(156., 18.)));
        assert!(field.text.is_empty() && field.selected().is_none() && !field.open);
        frame(&mut field, vec![]);
        assert!(probe.ctx.memory(|m| m.has_focus(Id::new("game-search"))));
    }

    #[test]
    fn keyboard_scrolls_to_the_choice_and_enter_selects_before_submitting() {
        let mut probe = Probe::new(360., 230.);
        let mut field = CategoryField {
            text: "Dot".into(),
            focus: true,
            ..Default::default()
        };
        field.begin();
        let key = |key| Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        };
        let mut thumbnails = Thumbnails::default();
        let mut frame = |field: &mut CategoryField, events| {
            let mut submit = false;
            let output = probe.frame(events, |ctx| {
                CentralPanel::default().show(ctx, |ui| {
                    submit |= field.show(ui, true, &mut thumbnails);
                    assert!(!ui.input(|i| i.key_pressed(Key::Enter)));
                });
            });
            (submit, output)
        };
        frame(&mut field, vec![]);
        assert!(!frame(&mut field, vec![key(Key::Enter)]).0);
        let mut games: Vec<_> = (1..=6)
            .map(|i| Game {
                name: format!("Dot {i}"),
                slug: format!("dot-{i}"),
                cover_url: None,
            })
            .collect();
        games.push(game());
        field.receive(("Dot".into(), Ok(games)));
        let visible = |output: &eframe::egui::FullOutput| {
            output.shapes.iter().any(|s| {
                matches!(&s.shape, Shape::Text(t) if t.galley.text() == "Dots")
                    && s.clip_rect.contains_rect(s.shape.visual_bounding_rect())
            })
        };
        assert!(!visible(&frame(&mut field, vec![]).1));
        frame(&mut field, vec![key(Key::ArrowUp)]);
        assert_eq!(field.highlighted, Some(6));
        frame(&mut field, vec![]); // Finish the scroll animation.
        assert!(visible(&frame(&mut field, vec![]).1));
        assert!(!frame(&mut field, vec![key(Key::Enter)]).0);
        assert_eq!(field.selected(), Some(&game()));
        assert!(!field.open);
        assert!(frame(&mut field, vec![key(Key::Enter)]).0);
    }

    #[test]
    fn suggestions_keep_titles_aligned_and_paint_the_cover() {
        let ctx = Context::default();
        super::super::configure(&ctx);
        let art = ctx.load_texture(
            "cover",
            ColorImage::filled([54, 72], VIOLET),
            TextureOptions::LINEAR,
        );
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(202., 120.))),
            ..Default::default()
        };
        let frame = ctx.run(input, |ctx| {
            CentralPanel::default().frame(Frame::NONE).show(ctx, |ui| {
                let a = suggestion(ui, "Escape from Tarkov", None, false);
                let b = suggestion(ui, "Escape from Tarkov: Arena", Some(&art), true);
                assert_eq!(a.rect.size(), b.rect.size());
                assert!(b.rect.top() >= a.rect.bottom());
            });
        });
        let mut titles = 0;
        for shape in &frame.shapes {
            if let Shape::Text(t) = &shape.shape {
                // A game without art shows its first letter instead.
                if t.galley.text() == "E" {
                    assert!(t.pos.x < 40.);
                    continue;
                }
                titles += 1;
                assert!(t.pos.x >= 40. && t.pos.x + t.galley.size().x <= 202.);
                assert!(!t.galley.elided);
            }
        }
        assert_eq!(titles, 2);
        assert!(ctx.tessellate(frame.shapes, frame.pixels_per_point).iter().any(|p|
            matches!(&p.primitive, eframe::egui::epaint::Primitive::Mesh(mesh) if mesh.texture_id == art.id())
        ));
    }

    fn game() -> Game {
        Game {
            name: "Dots".into(),
            slug: "dots-2013".into(),
            cover_url: None,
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
