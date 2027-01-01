//! What the engine is doing now and how soon the next reward comes.
use std::time::SystemTime;

use eframe::egui::{
    Align, Align2, Color32, CursorIcon, FontId, Label, Layout, OpenUrl, Rect, Sense, Stroke, Ui,
    Vec2, WidgetInfo, WidgetType, pos2, vec2,
};

use super::{
    CORAL, Command, FAINT, GREEN, Icon, LILAC, MUTED, Snapshot, TWITCH, TWITCH_LINE, TWITCH_TEXT,
    View, WHITE, check_seconds, check_times, heading_font, rewards, text, traffic,
    widgets::{self, Tone, line},
};
use crate::engine::Reward;

const COVER: Vec2 = vec2(84., 112.);

fn badge(state: &Snapshot) -> (&'static str, Color32) {
    if state.error.is_some() {
        ("Ошибка", CORAL)
    } else if !state.running {
        ("Остановлен", FAINT)
    } else if state.channel.is_some() && state.stalled {
        ("Нет прогресса", CORAL)
    } else if state.channel.is_some() {
        ("Идёт фарм", GREEN)
    } else if state.updated.is_none() {
        ("Запуск", LILAC)
    } else {
        ("Ожидание", LILAC)
    }
}

/// The reward that needs the least time. Twitch counts all of them at once.
pub(super) fn nearest(rewards: &[Reward]) -> Option<&Reward> {
    rewards
        .iter()
        .filter(|r| !r.claimed && !r.ready() && r.current < r.required)
        .min_by_key(|r| r.required - r.current)
}

pub(super) fn minutes(value: u64) -> String {
    match (value / 60, value % 60) {
        (0, minutes) => format!("{minutes} мин"),
        (hours, 0) => format!("{hours} ч"),
        (hours, minutes) => format!("{hours} ч {minutes} мин"),
    }
}

/// Digits in groups of three, as in 12 480.
pub(super) fn grouped(value: u64) -> String {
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
            if widgets::button(ui, Tone::Stop, Some(Icon::Stop), "Остановить", size).clicked()
            {
                action = Some(Command::Stop);
            }
        } else {
            let enabled = !state.busy && !state.claiming;
            ui.add_enabled_ui(enabled, |ui| {
                let label = "Продолжить";
                if widgets::button(ui, Tone::Twitch, Some(Icon::Play), label, size).clicked()
                    && let Some(game) = self.active.as_deref().and_then(|slug| self.games.get(slug))
                {
                    self.category.select(game.into());
                    action = self.start();
                }
            });
        }
        ui.with_layout(widgets::from_left(), |ui| {
            let (label, color) = badge(state);
            let status = ui
                .painter()
                .layout_no_wrap(label.to_owned(), heading_font(12.), color);
            let room = ui.available_width() - status.size().x - 40.;
            let name = line(ui, self.game_name(state), heading_font(16.), WHITE, room);
            let (rect, title) = ui.allocate_exact_size(name.size(), Sense::hover());
            if name.elided {
                title.on_hover_text(self.game_name(state));
            }
            ui.painter().galley(rect.min, name, WHITE);
            let (rect, _) =
                ui.allocate_exact_size(vec2(status.size().x + 27., 22.), Sense::hover());
            let p = ui.painter();
            p.circle_filled(rect.left_center() + vec2(11., 0.), 3., color);
            let origin = rect.left_center() + vec2(19., -status.size().y / 2.);
            p.galley(origin, status, color);
        });
        action
    }

    pub(super) fn session(&mut self, ui: &mut Ui, state: &Snapshot) -> Option<Command> {
        ui.add_space(6.);
        if let Some(error) = &state.error {
            super::alert(ui, error);
            ui.add_space(4.);
        }
        self.now(ui, state);
        let channel_action = self.channels.show(ui.ctx(), state, &mut self.thumbnails);
        let action = if state.updated.is_some() {
            self.checks(ui, state, SystemTime::now())
        } else {
            None
        };
        let y = ui.cursor().top();
        ui.painter().hline(
            ui.max_rect().x_range(),
            y,
            Stroke::new(1.0_f32, TWITCH_LINE),
        );
        ui.add_space(18.);
        let rewards_action = rewards::show(ui, state, &mut self.thumbnails);
        channel_action.or(action).or(rewards_action)
    }

    fn now(&mut self, ui: &mut Ui, state: &Snapshot) {
        let size = vec2(ui.available_width(), COVER.y + 10.);
        let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
        let base = Rect::from_min_size(rect.min + vec2(0., 10.), COVER);
        let art = widgets::lift(ui, base, 4.);
        let name = self.game_name(state).to_owned();
        let cover = self
            .active
            .as_deref()
            .and_then(|slug| self.games.get(slug))
            .and_then(|game| game.cover.as_deref());
        let texture = self.thumbnails.cover(cover, true);
        widgets::cover(ui, art, texture.as_ref(), &name, 0);
        if state.running && state.channel.is_some() {
            let live = Rect::from_min_size(art.min + Vec2::splat(5.), vec2(59., 17.));
            ui.painter()
                .rect_filled(live, 3, Color32::from_rgb(213, 0, 0));
            ui.painter().text(
                live.center(),
                Align2::CENTER_CENTER,
                "В ЭФИРЕ",
                heading_font(10.5),
                Color32::WHITE,
            );
        }

        let left = art.right() + 18.;
        let right = rect.right();
        let viewers = state.channel.is_some().then(|| {
            ui.painter()
                .layout_no_wrap(grouped(state.viewers), FontId::proportional(13.), MUTED)
        });
        let top = art.top() - 1.;
        let toolbar = Rect::from_min_max(pos2(left, top - 2.), pos2(right, top + 28.));
        let name_end = if state.slug.is_empty() {
            right
        } else {
            widgets::inside(ui, toolbar, widgets::from_right(), |ui| {
                self.channels.button(ui, state).left() - 14.
            })
        };
        // On narrow windows keep room for the login and the channel selector.
        let compact = name_end - left < 330.;
        let taken = viewers
            .as_ref()
            .filter(|_| !compact)
            .map_or(0., |v| v.size().x + 34.);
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
        let name_start = if state.channel.is_some() {
            let avatar = Rect::from_min_size(pos2(left, top - 1.), Vec2::splat(28.));
            let url = state
                .avatar_url
                .as_deref()
                .or_else(|| self.channels.profile.url(state));
            self.thumbnails.avatar(ui, avatar, url);
            avatar.right() + 8.
        } else {
            left
        };
        let heading = line(
            ui,
            heading,
            heading_font(21.),
            WHITE,
            name_end - name_start - taken - icon,
        );
        let spot = Rect::from_min_size(pos2(name_start, top), heading.size() + vec2(icon, 0.));
        if let Some(login) = &state.channel {
            let link = ui
                .interact(spot.expand(3.), ui.id().with("channel"), Sense::click())
                .on_hover_cursor(CursorIcon::PointingHand);
            link.widget_info(|| WidgetInfo::labeled(WidgetType::Link, true, login));
            let color = if link.hovered() || link.has_focus() {
                TWITCH_TEXT
            } else {
                MUTED
            };
            let at = pos2(spot.right() - 7., spot.center().y + 1.);
            Icon::External.paint(ui.painter(), at, 13., color);
            if link
                .on_hover_text(format!("Открыть {login} на Twitch"))
                .clicked()
            {
                let url = format!("https://www.twitch.tv/{login}");
                ui.ctx().open_url(OpenUrl::new_tab(url));
            }
        }
        ui.painter().galley(spot.min, heading, WHITE);
        if let Some(viewers) = viewers {
            let (end, y) = if compact {
                let badge =
                    Rect::from_min_size(art.left_bottom() - vec2(0., 21.), vec2(art.width(), 21.));
                ui.painter()
                    .rect_filled(badge, 0, Color32::from_black_alpha(195));
                (badge.right() - 5., badge.center().y)
            } else {
                (name_end, spot.center().y)
            };
            let at = pos2(end - viewers.size().x, y - viewers.size().y / 2.);
            Icon::Eye.paint(ui.painter(), pos2(at.x - 14., y), 16., CORAL);
            let hint = Rect::from_min_max(at - vec2(24., 0.), at + viewers.size());
            ui.painter().galley(at, viewers, MUTED);
            ui.interact(hint, ui.id().with("viewers"), Sense::hover())
                .on_hover_text("Зрителей на канале");
        }

        // Two lines at most. The bottom of the card belongs to the progress.
        let reserve = if state.rewards.is_empty() { 0. } else { 33. };
        let status = Rect::from_min_max(
            pos2(left, spot.bottom() + 4.),
            pos2(right, art.bottom() - reserve),
        );
        widgets::inside(ui, status, Layout::top_down(Align::Min), |ui| {
            ui.shrink_clip_rect(status.expand(1.));
            let color = if state.stalled { CORAL } else { MUTED };
            ui.add(Label::new(text(&state.status, 13., color)).wrap())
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
            let available = track.width() - taken - 14.;
            let name_width = above(
                &reward.name,
                WHITE,
                Align2::LEFT_BOTTOM,
                (available - 47.).max(1.),
            );
            let percent = rewards::percent(reward);
            if name_width + 47. <= available {
                ui.painter().text(
                    track.left_top() + vec2(name_width + 10., -6.),
                    Align2::LEFT_BOTTOM,
                    percent,
                    heading_font(12.5),
                    TWITCH_TEXT,
                );
            }
            let fraction = reward.current as f32 / reward.required as f32;
            widgets::progress(ui, track, fraction, TWITCH);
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
    fn checks(&self, ui: &mut Ui, state: &Snapshot, now: SystemTime) -> Option<Command> {
        let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 40.), Sense::hover());
        let y = row.center().y;
        let p = ui.painter();
        let font = || FontId::proportional(12.5);
        let traffic_left = row.right() - 104.;
        let pictures = self.thumbnails.bytes;
        Icon::Download.paint(p, pos2(traffic_left + 8., y), 14., FAINT);
        let used = traffic(state.bytes.saturating_add(pictures));
        p.text(
            row.right_center(),
            Align2::RIGHT_CENTER,
            used,
            font(),
            MUTED,
        );
        ui.interact(
            row.with_min_x(traffic_left),
            ui.id().with("traffic"),
            Sense::hover(),
        )
        .on_hover_text(format!(
            "Скачано за сессию, из них картинки — {}",
            traffic(pictures)
        ));

        // Only the window width decides which labels fit. Neither a tick nor
        // changing traffic units may move the separator or the refresh target.
        Icon::Clock.paint(p, pos2(row.left() + 8., y), 15., FAINT);
        let label = |x, value: &str| {
            p.text(pos2(x, y), Align2::LEFT_CENTER, value, font(), MUTED)
                .right()
        };
        let timer = |x, seconds: u64| {
            let value = if seconds < 3600 {
                format!("{:02}:{:02}", seconds / 60, seconds % 60)
            } else {
                format!(
                    "{}:{:02}:{:02}",
                    seconds / 3600,
                    seconds / 60 % 60,
                    seconds % 60
                )
            };
            p.text(
                pos2(x, y),
                Align2::LEFT_CENTER,
                value,
                FontId::monospace(13.),
                MUTED,
            )
            .right()
        };
        let (elapsed, remaining) = check_seconds(state, now);
        let last = label(row.left() + 22., "Проверено") + 5.;
        match elapsed {
            None => {
                label(last, "пока не было");
            }
            Some(0) => {
                label(last, "только что");
            }
            Some(seconds) => {
                label(timer(last, seconds) + 4., "назад");
            }
        }
        if !state.running {
            return None;
        }

        let separator = last + 98.;
        let next = if row.width() >= 600. {
            label(separator, "·   следующая проверка") + 4.
        } else {
            label(separator, "·") + 13.
        };
        match remaining {
            Some(0) => {
                label(next, "идёт сейчас");
            }
            Some(seconds) => {
                timer(label(next, "через") + 5., seconds);
            }
            None => {
                label(next, "—");
            }
        }
        let spot = Rect::from_center_size(pos2(next + 107., y), Vec2::splat(28.));
        ui.interact(
            row.with_max_x(spot.left()),
            ui.id().with("checked"),
            Sense::hover(),
        )
        .on_hover_ui(|ui| {
            let (last, next) = check_times(state, now);
            ui.label(format!(
                "Проверено {last} · следующая проверка {}",
                next.unwrap_or_default()
            ));
        });

        // Twitch updates minutes slowly, so checking more often shows nothing new.
        let recent = elapsed.is_some_and(|age| age < 15);
        let checking = remaining.is_none_or(|seconds| seconds == 0);
        widgets::inside(ui, spot, widgets::from_left(), |ui| {
            ui.add_enabled_ui(!recent && !checking, |ui| {
                widgets::icon_button(ui, Icon::Refresh, "Проверить сейчас")
                    .clicked()
                    .then_some(Command::Refresh)
            })
            .inner
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn check_row_stays_in_place_for_a_whole_refresh_cycle() {
        use super::super::probe::{Probe, click, labels};
        use eframe::egui::{CentralPanel, Frame, Shape};
        use std::time::Duration;

        let start = SystemTime::UNIX_EPOCH;
        for (width, scale) in [460., 599., 600., 780.]
            .into_iter()
            .flat_map(|w| [(w, 1.), (w, 2.)])
        {
            let mut probe = Probe::new(width, 40.);
            probe.ctx.set_pixels_per_point(scale);
            probe.frame(vec![], |_| {});
            let view = View::new(
                &probe.ctx,
                &eframe::icon_data::from_png_bytes(super::super::ICON_PNG).unwrap(),
            );
            let mut state = Snapshot {
                running: true,
                updated: Some(start),
                next_check: Some(start + Duration::from_secs(85)),
                ..Default::default()
            };
            let mut reference = None;
            let mut refresh = None;
            let mut suffix = None;
            for second in 0..=85 {
                let now = start + Duration::from_secs(second);
                state.bytes = [0, 1023, 1024, 1_048_575, 1_048_576][second as usize % 5];
                let events = match (second, refresh) {
                    // egui hit-tests against the preceding frame. Allow one
                    // frame after the 15-second cooldown to enable the button.
                    (14 | 16 | 85, Some(pos)) => click(pos),
                    _ => vec![],
                };
                let mut action = None;
                let output = probe.frame(events, |ctx| {
                    CentralPanel::default().frame(Frame::NONE).show(ctx, |ui| {
                        action = view.checks(ui, &state, now);
                    });
                });
                assert_eq!(output.pixels_per_point, scale);
                assert_eq!(matches!(action, Some(Command::Refresh)), second == 16);
                let icons: Vec<_> = output
                    .shapes
                    .iter()
                    .filter(|s| matches!(s.shape, Shape::Path(_) | Shape::CubicBezier(_)))
                    .map(|s| s.shape.visual_bounding_rect())
                    .collect();
                // Click the same point on the refresh arrow before, during and
                // after the interval in which manual refresh is allowed.
                refresh.get_or_insert(icons.last().unwrap().center());
                let marker = if width < 600. {
                    "·"
                } else {
                    "·   следующая проверка"
                };
                let geometry = (icons, labels(&output, marker)[0]);
                assert_eq!(&geometry, reference.get_or_insert_with(|| geometry.clone()));
                if second > 0 {
                    let x = labels(&output, "назад")[0].left();
                    assert_eq!(x, *suffix.get_or_insert(x));
                }
            }
        }
    }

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
