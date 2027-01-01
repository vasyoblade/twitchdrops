//! Categories with live campaigns and games used on this device.
use std::time::{Duration, Instant};

use chrono::{DateTime, Local, Utc};
use eframe::egui::{
    Align2, Color32, CursorIcon, FontId, Key, Rect, Response, Sense, Stroke, StrokeKind, Ui, Vec2,
    WidgetInfo, WidgetType, pos2, vec2,
};

use super::{
    CORAL, Command, GREEN, Icon, LILAC, MUTED, Page, Snapshot, TWITCH, TWITCH_LINE, TWITCH_TEXT,
    View, WHITE, heading_font,
    icon::chevron,
    rewards, text,
    widgets::{self, Tone},
};
use crate::{engine::Reward, twitch::DropGame};

const COLUMNS: usize = 4;
const GAP: f32 = 13.;

pub(super) fn width(height: f32) -> f32 {
    // Keep the launch controls visible even on a wide, low window.
    ((height - 276.) * 3. + 3. * GAP).clamp(460., 632.)
}

#[derive(Default)]
pub(super) struct Catalog {
    recent: bool,
    page: usize,
    last_pick: Option<String>,
    requested: Option<Instant>,
}

impl Catalog {
    pub fn show_games(&mut self) {
        self.recent = false;
        self.page = 0;
        self.last_pick = None;
    }

    pub fn show_recent(&mut self) {
        self.show_games();
        self.recent = true;
    }

    // Called once per frame outside egui's layout passes. Only poll while
    // the catalogue is visible. Starting a session always takes priority.
    pub fn request_due(&mut self, state: &Snapshot) -> bool {
        if state.account.is_none() || state.busy || state.claiming || self.recent {
            return false;
        }
        if self
            .requested
            .is_some_and(|t| t.elapsed() < Duration::from_secs(300))
        {
            return false;
        }
        self.requested = Some(Instant::now());
        true
    }

    fn navigation(&mut self, ui: &mut Ui, count: usize, loading: bool, compact: bool) {
        let (bar, _) = ui.allocate_exact_size(
            vec2(ui.available_width(), if compact { 34. } else { 42. }),
            Sense::hover(),
        );
        let p = ui.painter().clone();
        p.hline(
            bar.x_range(),
            bar.bottom() - 0.5,
            Stroke::new(1.0_f32, TWITCH_LINE),
        );
        let mut x = bar.left();
        for (recent, name) in [(false, "Игры с Drops"), (true, "Недавние")] {
            let active = self.recent == recent;
            let title = p.layout_no_wrap(
                name.into(),
                heading_font(if compact { 15. } else { 17. }),
                Color32::PLACEHOLDER,
            );
            let rect = Rect::from_min_size(pos2(x, bar.top()), vec2(title.size().x, bar.height()));
            let tab = ui
                .interact(rect, ui.id().with(name), Sense::click())
                .on_hover_cursor(CursorIcon::PointingHand);
            tab.widget_info(|| WidgetInfo::selected(WidgetType::Button, true, active, name));
            let color = if active || tab.hovered() || tab.has_focus() {
                TWITCH_TEXT
            } else {
                WHITE
            };
            p.galley(pos2(x, bar.top() + 3.), title, color);
            if active {
                p.rect_filled(rect.with_min_y(bar.bottom() - 3.), 0, TWITCH_TEXT);
            }
            if tab.clicked() && !active {
                if recent {
                    self.show_recent()
                } else {
                    self.show_games()
                }
            }
            x = rect.right() + 23.;
        }
        let pages = count.div_ceil(COLUMNS);
        // The engine clears the results during refresh. Preserve the current
        // page until the new catalogue tells us how many pages remain.
        if !loading || self.recent {
            self.page = self.page.min(pages.saturating_sub(1));
        }
        let controls = bar.translate(vec2(0., -4.));
        widgets::inside(ui, controls, widgets::from_right(), |ui| {
            ui.spacing_mut().item_spacing.x = 4.;
            if !self.recent
                && !loading
                && widgets::icon_button(ui, Icon::Refresh, "Обновить каталог").clicked()
            {
                self.requested = None;
            }
            if pages > 1 {
                let next = arrow(ui, false, self.page + 1 < pages);
                ui.label(text(format!("{} / {pages}", self.page + 1), 12., MUTED));
                let back = arrow(ui, true, self.page > 0);
                if next {
                    self.page += 1;
                }
                if back {
                    self.page -= 1;
                }
                if next || back {
                    ui.ctx().request_repaint();
                }
            }
        });
    }
}

fn arrow(ui: &mut Ui, back: bool, enabled: bool) -> bool {
    ui.add_enabled_ui(enabled, |ui| {
        let (rect, response) = ui.allocate_exact_size(Vec2::splat(28.), Sense::click());
        let hint = if back {
            "Предыдущие игры"
        } else {
            "Следующие игры"
        };
        response.widget_info(|| WidgetInfo::labeled(WidgetType::Button, enabled, hint));
        let active = response.hovered() || response.has_focus();
        if active {
            ui.painter().rect_filled(rect, 6, TWITCH_LINE);
        }
        chevron(
            ui.painter(),
            rect.center(),
            if back { 0.5 } else { 0. },
            if active { WHITE } else { MUTED },
        );
        response
            .on_hover_cursor(CursorIcon::PointingHand)
            .on_hover_text(hint)
            .clicked()
    })
    .inner
}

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

    pub(super) fn categories(&mut self, ui: &mut Ui, state: &Snapshot) -> Option<Command> {
        ui.spacing_mut().item_spacing.y = 0.;
        let compact = ui.clip_rect().height() < 550.;
        let width = ui.available_width();
        let (header, _) = ui.allocate_exact_size(vec2(width, 38.), Sense::hover());
        ui.painter().text(
            header.left_center(),
            Align2::LEFT_CENTER,
            "Категории",
            heading_font(if compact { 27. } else { 32. }),
            WHITE,
        );
        let field = header.with_min_x(header.right() - (width * 0.49).max(216.));
        let submit = widgets::inside(ui, field, widgets::from_left(), |ui| {
            self.category.show(ui, !state.busy, &mut self.thumbnails)
        }) || (!self.engaged && ui.input(|i| i.key_pressed(Key::Enter)));

        ui.add_space(if compact { 11. } else { 23. });
        let active = state
            .games
            .as_ref()
            .and_then(|r| r.as_deref().ok())
            .unwrap_or_default();
        let count = if self.catalog.recent {
            self.games.list.len()
        } else {
            active.len()
        };
        self.catalog
            .navigation(ui, count, state.games.is_none(), compact);
        ui.add_space(if compact { 16. } else { 25. });

        let recent;
        let games = if self.catalog.recent {
            recent = self
                .games
                .list
                .iter()
                .map(|entry| {
                    let current = active.iter().find(|g| g.game.slug == entry.slug);
                    DropGame {
                        game: current.map_or_else(|| entry.into(), |g| g.game.clone()),
                        ends: current.and_then(|g| g.ends),
                    }
                })
                .collect::<Vec<_>>();
            recent.as_slice()
        } else {
            active
        };
        // Jump to the selected cover once, keeping manual pagination independent.
        let selected = self.category.selected().map(|game| game.slug.as_str());
        if selected != self.catalog.last_pick.as_deref() && !games.is_empty() {
            if let Some(i) = games
                .iter()
                .position(|g| Some(g.game.slug.as_str()) == selected)
            {
                self.catalog.page = i / COLUMNS;
            }
            self.catalog.last_pick = selected.map(str::to_owned);
        }
        let item_width = (width + GAP) / COLUMNS as f32 - GAP;
        let art_height = (item_width * 4. / 3.).round();
        let (shelf, _) = ui.allocate_exact_size(
            vec2(width, art_height + if compact { 51. } else { 59. }),
            Sense::hover(),
        );
        let mut choice = None;
        let mut in_view = false;
        let now = Utc::now();
        if games.is_empty() {
            empty(ui, shelf, state, self.catalog.recent);
        } else {
            for (column, game) in games
                .iter()
                .skip(self.catalog.page * COLUMNS)
                .take(COLUMNS)
                .enumerate()
            {
                let rect = Rect::from_min_size(
                    shelf.min + vec2(column as f32 * (item_width + GAP), 0.),
                    vec2(item_width, art_height),
                );
                let picked = Some(game.game.slug.as_str()) == selected;
                in_view |= picked;
                let live =
                    !self.catalog.recent || active.iter().any(|g| g.game.slug == game.game.slug);
                let cover = game.game.cover_url.as_deref().or_else(|| {
                    self.games
                        .get(&game.game.slug)
                        .and_then(|e| e.cover.as_deref())
                });
                let texture = self.thumbnails.cover(cover, true);
                let details = Poster {
                    picked,
                    live,
                    compact,
                    reward: cover_reward(state, &game.game.slug, now),
                };
                if poster(ui, rect, game, texture.as_ref(), details).clicked() && !state.busy {
                    choice = Some(game.game.clone());
                }
            }
        }
        if let Some(game) = choice {
            self.category.select(game);
            self.problem = None;
            in_view = true;
            ui.ctx().request_repaint();
        }
        ui.add_space(if compact { 15. } else { 27. });
        let y = ui.cursor().top();
        ui.painter()
            .hline(shelf.x_range(), y, Stroke::new(1.0_f32, TWITCH_LINE));
        ui.add_space(if compact { 12. } else { 21. });
        let result = self.controls(ui, state, submit);
        ui.add_space(if compact { 10. } else { 18. });
        self.explain(ui, state, in_view);
        result
    }

    fn controls(&mut self, ui: &mut Ui, state: &Snapshot, submit: bool) -> Option<Command> {
        let height = if cfg!(target_os = "macos") { 58. } else { 40. };
        let (area, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
        let first = area.with_max_x(area.left() + 220.);
        #[cfg(target_os = "macos")]
        let first = first.with_max_y(area.top() + 26.);
        #[cfg(target_os = "macos")]
        {
            let second = first.translate(vec2(0., 32.));
            let (caption, _) = self.sleep(state);
            toggle(ui, second, "Не давать Mac уснуть", &mut self.keep_awake).on_hover_text(caption);
        }
        toggle(ui, first, "Автосбор наград", &mut self.claim)
            .on_hover_text("Забирать награды текущего дня по мере готовности");
        let current = self.active.as_deref().filter(|_| state.running);
        let open =
            current.is_some_and(|slug| self.category.game().is_ok_and(|game| game.slug == slug));
        let label = if open {
            "Открыть сессию"
        } else if current.is_some() {
            "Переключить"
        } else {
            "Начать фарм"
        };
        let ready =
            open || (!state.busy && !state.claiming && !self.category.text.trim().is_empty());
        let clicked = widgets::inside(ui, area, widgets::from_right(), |ui| {
            ui.add_enabled_ui(ready, |ui| {
                let icon = (!open).then_some(Icon::Play);
                widgets::button(ui, Tone::Twitch, icon, label, vec2(157., 39.))
                    .on_disabled_hover_text(if state.claiming {
                        "Дождитесь, пока Twitch выдаст награды"
                    } else {
                        "Сначала выберите игру"
                    })
                    .clicked()
            })
            .inner
        });
        if ready && (clicked || submit) {
            if open {
                self.page = Page::Session;
            } else {
                return self.start();
            }
        }
        None
    }

    fn explain(&self, ui: &mut Ui, state: &Snapshot, in_view: bool) {
        let error = self
            .problem
            .as_ref()
            .filter(|(value, _)| *value == self.category.text)
            .map(|(_, msg)| msg.as_str())
            .or(state.error.as_deref().filter(|_| !state.running))
            .or(self
                .category
                .save_failed
                .then_some("Не удалось запомнить игру."))
            .or(self
                .save_failed
                .then_some("Не удалось сохранить настройки."));
        if let Some(message) = error {
            ui.label(text(message, 13., CORAL));
            return;
        }
        if state.running
            && let Some(slug) = &self.active
        {
            let name = self.games.get(slug).map_or(slug, |g| &g.name);
            let message = if self.category.game().is_ok_and(|g| g.slug == *slug) {
                "Фарм этой игры уже идёт".to_owned()
            } else {
                format!("При смене игры фарм «{name}» остановится.")
            };
            ui.label(text(message, 13., LILAC));
            return;
        }
        let hint = if !in_view && let Some(game) = self.category.selected() {
            format!("Выбрана игра «{}»", super::games::title(game))
        } else {
            "Drops сам подберёт канал с наградами.".to_owned()
        };
        ui.horizontal(|ui| {
            let (space, _) = ui.allocate_exact_size(Vec2::splat(16.), Sense::hover());
            Icon::Gift.paint(ui.painter(), space.center(), 16., TWITCH_TEXT);
            ui.label(text(hint, 13., MUTED));
        });
        if !self.catalog.recent
            && state.games_limited
            && state
                .games
                .as_ref()
                .is_some_and(|r| r.as_ref().is_ok_and(|g| !g.is_empty()))
        {
            ui.label(text(
                "Twitch показал только игры из вашего инвентаря.",
                12.5,
                MUTED,
            ));
        }
    }
}

fn toggle(ui: &mut Ui, area: Rect, label: &str, on: &mut bool) -> Response {
    let mut response = ui
        .interact(area, ui.id().with(label), Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand);
    if response.clicked() {
        *on = !*on;
        response.mark_changed();
    }
    response.widget_info(|| WidgetInfo::selected(WidgetType::Checkbox, true, *on, label));
    let t = ui.ctx().animate_bool_with_time(response.id, *on, 0.13);
    let track = Rect::from_center_size(area.left_center() + vec2(16.5, 0.), vec2(33., 19.));
    let p = ui.painter();
    let color = if response.hovered() || response.has_focus() {
        WHITE
    } else {
        MUTED.lerp_to_gamma(TWITCH_TEXT, t)
    };
    p.rect_stroke(track, 10, Stroke::new(2.0_f32, color), StrokeKind::Inside);
    if t > 0.5 {
        Icon::Check.paint(p, track.left_center() + vec2(10., 0.), 12., color);
    }
    p.circle_filled(track.left_center() + vec2(9.5 + 14. * t, 0.), 4.5, color);
    p.text(
        area.left_center() + vec2(44., 0.),
        Align2::LEFT_CENTER,
        label,
        FontId::proportional(14.),
        WHITE,
    );
    response
}

fn empty(ui: &mut Ui, area: Rect, state: &Snapshot, recent: bool) {
    let (label, hint) = if recent {
        (
            "Здесь появятся недавние игры",
            "Выберите игру в поиске и запустите фарм.",
        )
    } else {
        match state.games.as_ref() {
            None => (
                "Загружаем игры с Drops…",
                "Уже можно искать по названию или ссылке Twitch.",
            ),
            Some(Err(_)) => (
                "Не удалось загрузить каталог",
                "Попробуйте обновить список или найдите игру в поиске.",
            ),
            Some(Ok(_)) if state.games_limited => (
                "В инвентаре нет активных кампаний",
                "Twitch не вернул общий каталог. Найдите игру в поиске.",
            ),
            Some(Ok(_)) => (
                "Сейчас нет игр с Drops",
                "Проверьте список кампаний на Twitch.",
            ),
        }
    };
    let center = area.center();
    let p = ui.painter();
    Icon::Gamepad.paint(p, center - vec2(0., 37.), 36., TWITCH_TEXT);
    p.text(
        center,
        Align2::CENTER_CENTER,
        label,
        heading_font(16.),
        WHITE,
    );
    p.text(
        center + vec2(0., 26.),
        Align2::CENTER_CENTER,
        hint,
        FontId::proportional(13.),
        MUTED,
    );
    if !recent && state.games.is_some() {
        let link = Rect::from_center_size(center + vec2(0., 55.), vec2(180., 26.));
        widgets::inside(
            ui,
            link,
            eframe::egui::Layout::centered_and_justified(eframe::egui::Direction::LeftToRight),
            |ui| {
                ui.hyperlink_to(
                    text("Кампании Twitch ↗", 13., TWITCH_TEXT),
                    "https://www.twitch.tv/drops/campaigns",
                );
            },
        );
    }
}

// The session includes confirmed local claims and newly opened drops that
// may not be in the inventory yet. Otherwise use the last inventory snapshot.
fn cover_reward<'a>(state: &'a Snapshot, slug: &str, now: DateTime<Utc>) -> Option<&'a Reward> {
    let rewards = if slug == state.slug && state.running && !state.rewards.is_empty() {
        &state.rewards
    } else {
        state.game_rewards.get(slug)?
    };
    let current = rewards.iter().filter(|r| {
        r.required > 0
            && r.window.start.is_none_or(|start| start <= now)
            && r.window.end.is_none_or(|end| now < end)
    });
    // A claim takes priority. Otherwise show progress toward the nearest
    // reward, never an average of overlapping watch-time requirements.
    current.min_by_key(|r| {
        let priority = if r.ready() {
            0
        } else if r.claimed {
            2
        } else {
            1
        };
        (priority, r.required.saturating_sub(r.current))
    })
}

struct Poster<'a> {
    picked: bool,
    live: bool,
    compact: bool,
    reward: Option<&'a Reward>,
}

fn poster(
    ui: &mut Ui,
    cover: Rect,
    game: &DropGame,
    texture: Option<&eframe::egui::TextureHandle>,
    details: Poster<'_>,
) -> Response {
    let Poster {
        picked,
        live,
        compact,
        reward,
    } = details;
    let bounds = cover.with_max_y(cover.bottom() + if compact { 51. } else { 59. });
    let title = &game.game.name;
    let r = ui
        .interact(
            bounds,
            ui.id().with(("cover", &game.game.slug)),
            Sense::click(),
        )
        .on_hover_cursor(CursorIcon::PointingHand);
    r.widget_info(|| WidgetInfo::selected(WidgetType::Button, true, picked, title));
    let p = ui.painter();
    let raised = picked || r.hovered() || r.has_focus();
    let art = if raised {
        widgets::lift(ui, cover, 5.)
    } else {
        cover
    };
    widgets::cover(ui, art, texture, title, 0);
    p.rect_stroke(
        art,
        0,
        Stroke::new(1.0_f32, Color32::from_white_alpha(22)),
        StrokeKind::Inside,
    );
    if picked {
        let check = Rect::from_center_size(art.right_top() + vec2(-18., 18.), Vec2::splat(22.));
        p.rect_filled(check, 4, TWITCH);
        Icon::Check.paint(p, check.center(), 16., Color32::WHITE);
    }
    if let Some(reward) = reward {
        let (icon, color, label) = if reward.claimed {
            (Icon::Check, GREEN, "Получено".to_owned())
        } else if reward.ready() {
            (Icon::Gift, GREEN, "Готово".to_owned())
        } else {
            (Icon::Clock, WHITE, rewards::percent(reward))
        };
        let label = p.layout_no_wrap(label, heading_font(11.), color);
        let badge = Rect::from_min_size(
            art.left_bottom() + vec2(6., -30.),
            vec2(label.size().x + 30., 20.),
        );
        p.rect_filled(badge, 4, Color32::from_black_alpha(212));
        icon.paint(p, badge.left_center() + vec2(11., 0.), 13., color);
        p.galley(
            badge.left_center() + vec2(21., -label.size().y / 2.),
            label,
            color,
        );
        let track = art.with_min_y(art.bottom() - 4.);
        let fraction = (reward.current.min(reward.required) as f32) / reward.required as f32;
        let fill = if reward.ready() || reward.claimed {
            GREEN
        } else {
            TWITCH
        };
        p.rect_filled(track, 0, TWITCH_LINE);
        p.rect_filled(
            track.with_max_x(track.left() + track.width() * fraction),
            0,
            fill,
        );
    }
    let color = if r.hovered() { TWITCH_TEXT } else { WHITE };
    let text = widgets::line(
        ui,
        title,
        heading_font(if compact { 13. } else { 14. }),
        color,
        cover.width(),
    );
    let elided = text.elided;
    let top = cover.bottom() + if compact { 7. } else { 11. };
    p.galley(pos2(cover.left(), top), text, color);
    let tag = if let Some(end) = game.ends {
        format!("до {}", end.with_timezone(&Local).format("%d.%m"))
    } else if live {
        "Drops".into()
    } else {
        "Недавняя".into()
    };
    let tag = p.layout_no_wrap(tag, heading_font(11.), Color32::from_rgb(193, 193, 203));
    let pill = Rect::from_min_size(
        pos2(cover.left(), top + if compact { 22. } else { 25. }),
        vec2(tag.size().x + 17., 21.),
    );
    p.rect_filled(pill, 11, Color32::from_rgb(41, 41, 46));
    p.galley(pill.center() - tag.size() / 2., tag, MUTED);
    if !elided && reward.is_none() && game.ends.is_none() {
        return r;
    }
    let mut hint = title.clone();
    if let Some(reward) = reward {
        hint.push_str(&format!(
            "\n{} · {} из {} мин",
            reward.name, reward.current, reward.required
        ));
    }
    if let Some(end) = game.ends {
        hint.push_str(&format!(
            "\nDrops до {}",
            end.with_timezone(&Local).format("%d.%m.%Y %H:%M")
        ));
    }
    r.on_hover_text(hint)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        campaign::{self, Window},
        gui::probe::{Probe, labels},
        search::Game,
    };
    use eframe::egui::{CentralPanel, Pos2};
    use serde_json::json;

    #[test]
    fn both_shelves_show_inventory_progress_and_ignore_ended_days() {
        let now = Utc::now();
        let data = json!({"currentUser":{"inventory":{"dropCampaignsInProgress":[
            {"id":"game1", "game":{"name":"Rust"},"timeBasedDrops":[
                {"id":"current","requiredMinutesWatched":60,"self":{"currentMinutesWatched":25}},
                {"id":"next","requiredMinutesWatched":120,"self":{"currentMinutesWatched":25}},
                {"id":"old","endAt":now.to_rfc3339(),"requiredMinutesWatched":26,"self":{"currentMinutesWatched":25}}
            ]},
            {"id":"game2","game":{"slug":"dota-2"},"timeBasedDrops":[
                {"id":"dota","requiredMinutesWatched":10,"self":{"isClaimed":true}}
            ]},
            {"id":"game3","game":{"name":"Earlier"},"status":"EXPIRED","timeBasedDrops":[
                {"id":"old","requiredMinutesWatched":1}
            ]}
        ]}}});
        let state = Snapshot {
            game_rewards: campaign::inventory_progress(&data, now).into(),
            ..Default::default()
        };
        assert_eq!(state.game_rewards.len(), 2);
        assert_eq!(state.game_rewards["rust"].len(), 2);
        assert!(cover_reward(&state, "unknown", now).is_none());
        assert!(cover_reward(&state, "dota-2", now).unwrap().claimed);
        let reward = cover_reward(&state, "rust", now);
        assert_eq!(reward.unwrap().drop_id, "current");
        for live in [false, true] {
            let output = Probe::new(140., 240.).frame(vec![], |ctx| {
                CentralPanel::default().show(ctx, |ui| {
                    let game = DropGame {
                        game: Game {
                            name: "Rust".into(),
                            slug: "rust".into(),
                            cover_url: None,
                        },
                        ends: None,
                    };
                    let rect = Rect::from_min_size(Pos2::new(10., 10.), vec2(105., 140.));
                    poster(
                        ui,
                        rect,
                        &game,
                        None,
                        Poster {
                            picked: true,
                            live,
                            compact: true,
                            reward,
                        },
                    );
                });
            });
            assert_eq!(labels(&output, "41%").len(), 1);
        }
    }

    #[test]
    fn current_session_claim_has_priority_and_cover_expires_on_time() {
        let now = Utc::now();
        let mut state = Snapshot {
            running: true,
            slug: "rust".into(),
            rewards: vec![
                Reward {
                    required: 60,
                    current: 60,
                    claim_id: Some("id".into()),
                    window: Window {
                        end: Some(now),
                        ..Default::default()
                    },
                    ..Default::default()
                },
                Reward {
                    required: 120,
                    current: 30,
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        let before = now - chrono::TimeDelta::seconds(1);
        assert!(cover_reward(&state, "rust", before).unwrap().ready());
        state.rewards[0].claimed = true;
        assert_eq!(cover_reward(&state, "rust", before).unwrap().current, 30);
        state.rewards[0].claimed = false;
        assert_eq!(cover_reward(&state, "rust", now).unwrap().current, 30);
        assert!(cover_reward(&state, "dota", now).is_none());
    }
}
