//! What the engine is doing now and how soon the next reward comes.
use std::time::SystemTime;

use eframe::egui::{
    Align, Align2, Color32, CursorIcon, FontId, Label, Layout, OpenUrl, Rect, Sense, Stroke, Ui,
    Vec2, WidgetInfo, WidgetType, pos2, vec2,
};

use super::{
    CORAL, Command, FAINT, GREEN, Icon, LILAC, LINE, MUTED, Snapshot, VIOLET, View, WHITE,
    check_times, heading_font, rewards, text, traffic,
    widgets::{self, Tone, line},
};
use crate::engine::Reward;

const COVER: Vec2 = vec2(84., 112.);

fn badge(state: &Snapshot) -> (&'static str, Color32) {
    if state.error.is_some() {
        ("Ошибка", CORAL)
    } else if !state.running {
        ("Остановлен", FAINT)
    } else if state.channel.is_some() {
        ("Идёт фарм", GREEN)
    } else if state.updated.is_none() {
        ("Запуск", LILAC)
    } else {
        ("Ожидание", LILAC)
    }
}

/// The reward that needs the least time. Twitch counts all of them at once.
fn nearest(rewards: &[Reward]) -> Option<&Reward> {
    rewards
        .iter()
        .filter(|r| !r.claimed && !r.ready() && r.current < r.required)
        .min_by_key(|r| r.required - r.current)
}

fn minutes(value: u64) -> String {
    match (value / 60, value % 60) {
        (0, minutes) => format!("{minutes} мин"),
        (hours, 0) => format!("{hours} ч"),
        (hours, minutes) => format!("{hours} ч {minutes} мин"),
    }
}

/// Digits in groups of three, as in 12 480.
fn grouped(value: u64) -> String {
    let digits = value.to_string();
    let mut out = String::new();
    for (i, digit) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push('\u{a0}');
        }
        out.push(digit);
    }
    out
}

impl View {
    fn game_name<'a>(&'a self, state: &'a Snapshot) -> &'a str {
        self.active
            .as_deref()
            .and_then(|slug| self.games.get(slug))
            .map_or(&state.category, |game| &game.name)
    }

    /// The strip above the page. Laid out from the right edge.
    pub(super) fn session_bar(&mut self, ui: &mut Ui, state: &Snapshot) -> Option<Command> {
        let mut action = None;
        let size = vec2(0., 30.);
        if state.running {
            if widgets::button(ui, Tone::Danger, Some(Icon::Stop), "Остановить", size).clicked()
            {
                action = Some(Command::Stop);
            }
        } else {
            let enabled = !state.busy && !state.claiming;
            ui.add_enabled_ui(enabled, |ui| {
                let label = "Продолжить";
                if widgets::button(ui, Tone::Primary, Some(Icon::Play), label, size).clicked()
                    && let Some(game) = self.active.as_deref().and_then(|slug| self.games.get(slug))
                {
                    self.category.select(game.into());
                    action = self.start();
                }
            });
        }
        ui.with_layout(widgets::from_left(), |ui| {
            let (label, color) = badge(state);
            let pill = ui
                .painter()
                .layout_no_wrap(label.to_owned(), heading_font(12.), color);
            let room = ui.available_width() - pill.size().x - 40.;
            let name = line(ui, self.game_name(state), heading_font(15.), WHITE, room);
            let (rect, title) = ui.allocate_exact_size(name.size(), Sense::hover());
            if name.elided {
                title.on_hover_text(self.game_name(state));
            }
            ui.painter().galley(rect.min, name, WHITE);
            let (rect, _) = ui.allocate_exact_size(vec2(pill.size().x + 27., 22.), Sense::hover());
            let p = ui.painter();
            p.rect_filled(rect, 11, color.gamma_multiply(0.13));
            p.circle_filled(rect.left_center() + vec2(11., 0.), 3., color);
            let origin = rect.left_center() + vec2(19., -pill.size().y / 2.);
            p.galley(origin, pill, color);
        });
        action
    }

    pub(super) fn session(&mut self, ui: &mut Ui, state: &Snapshot) -> Option<Command> {
        ui.add_space(6.);
        if let Some(error) = &state.error {
            super::alert(ui, error);
            ui.add_space(4.);
        }
        let mut action = None;
        widgets::card(0).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.;
            self.now(ui, state);
            if state.updated.is_some() {
                action = self.checks(ui, state);
            }
        });
        ui.add_space(18.);
        rewards::show(ui, state, &mut self.thumbnails).or(action)
    }

    fn now(&mut self, ui: &mut Ui, state: &Snapshot) {
        let size = vec2(ui.available_width(), COVER.y + 28.);
        let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
        let art = Rect::from_min_size(rect.min + Vec2::splat(14.), COVER);
        let name = self.game_name(state).to_owned();
        let cover = self
            .active
            .as_deref()
            .and_then(|slug| self.games.get(slug))
            .and_then(|game| game.cover.as_deref());
        let texture = self.thumbnails.cover(cover, true);
        widgets::cover(ui, art, texture.as_ref(), &name, 8);

        let left = art.right() + 18.;
        let right = rect.right() - 18.;
        let viewers = state.channel.is_some().then(|| {
            ui.painter()
                .layout_no_wrap(grouped(state.viewers), FontId::proportional(13.), MUTED)
        });
        let taken = viewers.as_ref().map_or(0., |v| v.size().x + 34.);
        let top = art.top() + 3.;
        let heading = state.channel.as_deref().unwrap_or(if !state.running {
            "Фарм остановлен"
        } else if state.updated.is_none() {
            "Подключаюсь"
        } else if state.rewards.iter().any(|r| !r.claimed && !r.ready()) {
            "Ищу стрим"
        } else {
            "Жду награды"
        });
        let icon = if state.channel.is_some() { 20. } else { 0. };
        let heading = line(
            ui,
            heading,
            heading_font(18.),
            WHITE,
            right - left - taken - icon,
        );
        let spot = Rect::from_min_size(pos2(left, top), heading.size() + vec2(icon, 0.));
        if let Some(login) = &state.channel {
            let link = ui
                .interact(spot.expand(3.), ui.id().with("channel"), Sense::click())
                .on_hover_cursor(CursorIcon::PointingHand);
            link.widget_info(|| WidgetInfo::labeled(WidgetType::Link, true, login));
            let color = if link.hovered() || link.has_focus() {
                WHITE
            } else {
                FAINT
            };
            let at = pos2(spot.right() - 7., spot.center().y + 1.);
            Icon::External.paint(ui.painter(), at, 13., color);
            if link.on_hover_text("Открыть канал на Twitch").clicked() {
                let url = format!("https://www.twitch.tv/{login}");
                ui.ctx().open_url(OpenUrl::new_tab(url));
            }
        }
        ui.painter().galley(spot.min, heading, WHITE);
        if let Some(viewers) = viewers {
            let y = spot.center().y;
            let at = pos2(right - viewers.size().x, y - viewers.size().y / 2.);
            Icon::Eye.paint(ui.painter(), pos2(at.x - 14., y), 16., FAINT);
            let hint = Rect::from_min_max(at - vec2(24., 0.), at + viewers.size());
            ui.painter().galley(at, viewers, MUTED);
            ui.interact(hint, ui.id().with("viewers"), Sense::hover())
                .on_hover_text("Зрителей на канале");
        }

        // Two lines at most. The bottom of the card belongs to the progress.
        let status = Rect::from_min_max(
            pos2(left, spot.bottom() + 4.),
            pos2(right, art.bottom() - 30.),
        );
        widgets::inside(ui, status, Layout::top_down(Align::Min), |ui| {
            ui.shrink_clip_rect(status.expand(1.));
            ui.add(Label::new(text(&state.status, 13., MUTED)).wrap())
                .on_hover_text(&state.status);
        });
        let track = Rect::from_min_max(
            pos2(left, art.bottom() - 7.),
            pos2(right, art.bottom() - 1.),
        );
        let above = |value: &str, color, align: Align2, width| {
            let label = line(ui, value, FontId::proportional(12.5), color, width);
            let at = align.anchor_size(
                if align == Align2::LEFT_BOTTOM {
                    track.left_top()
                } else {
                    track.right_top()
                } - vec2(0., 6.),
                label.size(),
            );
            let width = label.size().x;
            ui.painter().galley(at.min, label, color);
            width
        };
        if let Some(reward) = nearest(&state.rewards) {
            let left = minutes(reward.required - reward.current);
            let taken = above(
                &format!("ещё {left}"),
                MUTED,
                Align2::RIGHT_BOTTOM,
                f32::INFINITY,
            );
            above(
                &reward.name,
                WHITE,
                Align2::LEFT_BOTTOM,
                track.width() - taken - 14.,
            );
            let fraction = reward.current as f32 / reward.required as f32;
            widgets::progress(ui, track, fraction, VIOLET.lerp_to_gamma(LILAC, 0.45));
        } else if !state.rewards.is_empty() {
            let ready = state.rewards.iter().any(|r| !r.claimed);
            let label = if ready {
                "Всё время набрано"
            } else {
                "Все награды получены"
            };
            above(label, GREEN, Align2::LEFT_BOTTOM, track.width());
            widgets::progress(ui, track, 1., GREEN);
        }
    }

    /// When Twitch was asked last and how much was downloaded.
    fn checks(&mut self, ui: &mut Ui, state: &Snapshot) -> Option<Command> {
        let mut action = None;
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 40.), Sense::hover());
        ui.painter()
            .hline(rect.x_range(), rect.top(), Stroke::new(1.0_f32, LINE));
        let row = Rect::from_min_max(rect.min + vec2(14., 0.), rect.max - vec2(18., 0.));
        let y = row.center().y;
        let font = || FontId::proportional(12.5);

        let pictures = self.thumbnails.bytes;
        let used = traffic(state.bytes.saturating_add(pictures));
        let used = line(ui, &used, font(), MUTED, f32::INFINITY);
        let start = row.right() - used.size().x;
        Icon::Download.paint(ui.painter(), pos2(start - 13., y), 14., FAINT);
        let hint = Rect::from_min_max(pos2(start - 22., rect.top()), row.right_bottom());
        ui.interact(hint, ui.id().with("traffic"), Sense::hover())
            .on_hover_text(format!(
                "Скачано за сессию, из них картинки — {}",
                traffic(pictures)
            ));
        ui.painter()
            .galley(pos2(start, y - used.size().y / 2.), used, MUTED);

        let now = SystemTime::now();
        let (last, next) = check_times(state, now);
        let last = format!("Проверено {last}");
        let full = next.map(|next| format!("{last}, следующая проверка {next}"));
        let left = row.left() + 22.;
        Icon::Clock.paint(ui.painter(), pos2(row.left() + 8., y), 15., FAINT);
        let room = start - left - 62.;
        let mut label = line(ui, full.as_ref().unwrap_or(&last), font(), MUTED, room);
        if label.elided {
            // A narrow window keeps the second half for the hint.
            label = line(ui, &last, font(), MUTED, room);
            let spot = Rect::from_min_max(
                pos2(row.left(), rect.top()),
                pos2(left + label.size().x, rect.bottom()),
            );
            ui.interact(spot, ui.id().with("checked"), Sense::hover())
                .on_hover_text(full.as_ref().unwrap_or(&last));
        }
        let end = left + label.size().x;
        ui.painter()
            .galley(pos2(left, y - label.size().y / 2.), label, MUTED);
        if state.running {
            // Twitch updates minutes slowly, so checking more often shows nothing new.
            let recent = state
                .updated
                .and_then(|at| now.duration_since(at).ok())
                .is_some_and(|age| age.as_secs() < 15);
            let checking = state.next_check.is_none_or(|at| at <= now);
            let spot = Rect::from_center_size(pos2(end + 20., y), Vec2::splat(28.));
            widgets::inside(ui, spot, widgets::from_left(), |ui| {
                ui.add_enabled_ui(!recent && !checking, |ui| {
                    if widgets::icon_button(ui, Icon::Refresh, "Проверить сейчас").clicked()
                    {
                        action = Some(Command::Refresh);
                    }
                });
            });
        }
        action
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn next_reward_is_the_one_that_needs_the_least_time() {
        let reward = |name: &str, current, required| Reward {
            name: name.into(),
            current,
            required,
            ..Default::default()
        };
        let mut rewards = vec![
            reward("later", 20, 120),
            reward("soon", 45, 60),
            reward("unconfirmed", 30, 30),
        ];
        assert_eq!(nearest(&rewards).unwrap().name, "soon");
        rewards[1].claimed = true;
        assert_eq!(nearest(&rewards).unwrap().name, "later");
        rewards[0].claimed = true;
        assert!(nearest(&rewards).is_none());
    }

    #[test]
    fn numbers_are_easy_to_read() {
        assert_eq!(minutes(36), "36 мин");
        assert_eq!(minutes(120), "2 ч");
        assert_eq!(minutes(135), "2 ч 15 мин");
        assert_eq!(grouped(0), "0");
        assert_eq!(grouped(999), "999");
        assert_eq!(grouped(1_234_567), "1\u{a0}234\u{a0}567");
    }
}
