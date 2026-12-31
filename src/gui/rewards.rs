//! Reward tiles of the current campaigns, then the days to come and the past ones.
use std::time::Duration;

use chrono::{DateTime, Datelike, Local, Utc};
use eframe::egui::{
    Align, Align2, Color32, CursorIcon, FontId, Image, Rect, Response, Sense, Spinner, Stroke,
    StrokeKind, TextureHandle, Ui, Vec2, WidgetInfo, WidgetType,
    collapsing_header::CollapsingState,
    pos2,
    text::{LayoutJob, TextWrapping},
    vec2,
};

use super::{
    BG, BORDER, CORAL, FAINT, GREEN, LILAC, LINE, MUTED, PANEL, RAISED, Thumbnails, VIOLET, WHITE,
    heading_font,
    icon::{Icon, chevron},
    text, title,
    widgets::{self, Tone, line},
};
use crate::campaign::{Day, Period, Window};
use crate::engine::{Command, Reward, Snapshot};

// The narrowest tile. Wider windows stretch it before adding another column.
const TILE: Vec2 = vec2(144., 180.);
const GAP: f32 = 10.;
const ART: f32 = 74.;
const CAMPAIGNS: &str = "https://www.twitch.tv/drops/campaigns";

pub(super) fn show(ui: &mut Ui, state: &Snapshot, thumbnails: &mut Thumbnails) -> Option<Command> {
    let mut action = heading(ui, state);
    if state.rewards.is_empty() && state.other_days.is_empty() {
        if state.running && state.updated.is_none() {
            placeholders(ui);
        } else {
            empty(ui, state);
        }
        return action;
    }
    for group in state
        .rewards
        .chunk_by(|a, b| a.campaign == b.campaign && a.window == b.window)
    {
        let first = &group[0];
        campaign(ui, &first.campaign, &until(&first.window));
        action = grid(ui, group, Period::Current, state, thumbnails).or(action);
        ui.add_space(6.);
    }
    let mut days = |ui: &mut Ui, upcoming: bool| {
        let mut action = None;
        for other in state.other_days.iter() {
            if upcoming == (other.period == Period::Upcoming) {
                action = day(ui, other, state, thumbnails).or(action);
            }
        }
        action
    };
    if (state.other_days.iter()).any(|day| day.period == Period::Upcoming) {
        section(ui, "Скоро", |_| ());
        action = days(ui, true).or(action);
    }
    if (state.other_days.iter()).any(|day| day.period != Period::Upcoming) {
        // Twitch lists some past days without details. They may still hold
        // rewards, which "Забрать всё" can't promise beforehand.
        let unknown = state.ready_ids().next().is_none() && state.can_claim_all_days();
        section(ui, "Прошлые дни", |ui| {
            let enabled = !state.claiming && !state.busy;
            if unknown
                && ui
                    .add_enabled_ui(enabled, |ui| {
                        let label = "Проверить и забрать";
                        widgets::button(ui, Tone::Quiet, None, label, vec2(0., 30.))
                            .on_hover_text("Узнать у Twitch, не осталось ли там наград")
                            .clicked()
                    })
                    .inner
            {
                action = Some(Command::ClaimAllDays);
            }
        });
        action = days(ui, false).or(action);
    }
    if state.limited_catalogue && state.other_days.is_empty() {
        ui.label(text(
            "Общий каталог Twitch недоступен, поэтому других дней не видно.",
            13.,
            FAINT,
        ));
        ui.hyperlink_to(text("Кампании Twitch", 13., LILAC), CAMPAIGNS);
    }
    action
}

fn heading(ui: &mut Ui, state: &Snapshot) -> Option<Command> {
    let mut action = None;
    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 32.), Sense::hover());
    let name = ui
        .painter()
        .layout_no_wrap("Награды".into(), heading_font(18.), WHITE);
    let count = pos2(row.left() + name.size().x + 10., row.center().y + 1.);
    ui.painter().galley(
        row.left_center() - vec2(0., name.size().y / 2.),
        name,
        WHITE,
    );
    if !state.rewards.is_empty() {
        let claimed = state.rewards.iter().filter(|r| r.claimed).count();
        ui.painter().text(
            count,
            Align2::LEFT_CENTER,
            format!("{claimed} из {}", state.rewards.len()),
            FontId::proportional(13.),
            FAINT,
        );
    }
    widgets::inside(ui, row, widgets::from_right(), |ui| {
        if state.claiming {
            ui.label(text("Забираю награды…", 13., MUTED));
            ui.add(Spinner::new().size(17.).color(LILAC));
        } else if state.ready_ids().next().is_some() {
            ui.add_enabled_ui(!state.busy, |ui| {
                if widgets::button(ui, Tone::Good, None, "Забрать всё", vec2(0., 30.))
                    .on_hover_text("Все готовые награды этой игры, включая прошлые дни")
                    .clicked()
                {
                    action = Some(Command::ClaimAllDays);
                }
            });
        }
    });
    if !state.claiming {
        if let Some((at, notice)) = &state.claim_notice
            && at.elapsed() < Duration::from_secs(8)
        {
            ui.label(text(notice, 13., GREEN));
        }
        if let Some(error) = &state.claim_error {
            ui.label(text(error, 13., CORAL));
        }
    }
    action
}

/// Shapes of the tiles to come, while Twitch is being asked for the first time.
fn placeholders(ui: &mut Ui) {
    let (columns, width) = columns(ui.available_width());
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), TILE.y), Sense::hover());
    for i in 0..columns {
        let fade = 1. - 0.7 * i as f32 / columns as f32;
        let left = rect.left() + i as f32 * (width + GAP);
        let cell = Rect::from_min_size(pos2(left, rect.top()), vec2(width, TILE.y));
        let p = ui.painter();
        p.rect_filled(cell, 14, PANEL.gamma_multiply(fade));
        let art = Rect::from_center_size(cell.center() - vec2(0., 32.), Vec2::splat(ART));
        p.rect_filled(art, 12, RAISED.gamma_multiply(fade));
        for (y, width) in [(28., 0.62), (66., 0.8)] {
            let bar = vec2(cell.width() * width, 8.);
            let bar = Rect::from_center_size(cell.center() + vec2(0., y), bar);
            p.rect_filled(bar, 4, RAISED.gamma_multiply(fade));
        }
    }
}

fn empty(ui: &mut Ui, state: &Snapshot) {
    widgets::card(24).show(ui, |ui| {
        ui.take_available_width();
        ui.vertical_centered(|ui| {
            let (rect, _) = ui.allocate_exact_size(Vec2::splat(44.), Sense::hover());
            let p = ui.painter();
            p.rect_filled(rect, 13, PANEL.lerp_to_gamma(VIOLET, 0.2));
            Icon::Gift.paint(p, rect.center(), 24., LILAC);
            ui.add_space(4.);
            ui.label(text(
                if state.updated.is_none() {
                    "Награды появятся после первой проверки."
                } else if state.limited_catalogue {
                    "Общий каталог Twitch недоступен, а в инвентаре наград этой игры нет."
                } else {
                    "Сейчас у этой игры нет наград за просмотр."
                },
                14.,
                MUTED,
            ));
            ui.hyperlink_to(text("Кампании Twitch", 13.5, LILAC), CAMPAIGNS);
        });
    });
}

fn section(ui: &mut Ui, name: &str, right: impl FnOnce(&mut Ui)) {
    ui.add_space(14.);
    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 30.), Sense::hover());
    ui.painter().text(
        row.left_center(),
        Align2::LEFT_CENTER,
        name,
        heading_font(15.),
        WHITE,
    );
    widgets::inside(ui, row, widgets::from_right(), right);
}

/// The name of a campaign on the left and its deadline on the right.
fn campaign(ui: &mut Ui, name: &str, dates: &str) {
    let (row, response) = ui.allocate_exact_size(vec2(ui.available_width(), 22.), Sense::hover());
    let dates = line(ui, dates, FontId::proportional(12.5), FAINT, f32::INFINITY);
    let room = row.width() - dates.size().x - 14.;
    let label = line(ui, name, FontId::proportional(13.5), MUTED, room);
    let y = row.center().y;
    if label.elided {
        response.on_hover_text(name);
    }
    let right = pos2(row.right() - dates.size().x, y - dates.size().y / 2.);
    let left = pos2(row.left(), y - label.size().y / 2.);
    ui.painter().galley(right, dates, FAINT);
    ui.painter().galley(left, label, MUTED);
}

fn moment(at: DateTime<Local>, now: DateTime<Local>) -> String {
    const MONTHS: [&str; 12] = [
        "янв", "фев", "мар", "апр", "мая", "июн", "июл", "авг", "сен", "окт", "ноя", "дек",
    ];
    let (day, month) = (at.day(), MONTHS[at.month0() as usize]);
    // Campaigns last for weeks, so a year only helps with distant dates.
    if (now - at).num_days().abs() > 180 {
        format!("{day} {month} {}, {}", at.year(), at.format("%H:%M"))
    } else {
        format!("{day} {month}, {}", at.format("%H:%M"))
    }
}

fn until(window: &Window) -> String {
    window.end.map_or_else(String::new, |end| {
        format!("до {}", moment(end.with_timezone(&Local), Local::now()))
    })
}

fn dates(window: &Window) -> String {
    let now = Local::now();
    let local = |at: Option<DateTime<Utc>>| at.map(|at| at.with_timezone(&Local));
    match (local(window.start), local(window.end)) {
        (Some(a), Some(b)) if a.date_naive() == b.date_naive() => {
            format!("{} – {}", moment(a, now), b.format("%H:%M"))
        }
        (Some(a), Some(b)) => format!("{} – {}", moment(a, now), moment(b, now)),
        (Some(a), None) => format!("с {}", moment(a, now)),
        (None, Some(b)) => format!("до {}", moment(b, now)),
        _ => String::new(),
    }
}

/// "1 награда", "2 награды", "5 наград".
fn counted(count: usize) -> String {
    let word = match (count % 10, count % 100) {
        (1, n) if n != 11 => "награда",
        (2..=4, n) if !(12..=14).contains(&n) => "награды",
        _ => "наград",
    };
    format!("{count} {word}")
}

/// A collapsed day of the same game. Its rewards may be loaded when it opens.
fn day(ui: &mut Ui, day: &Day, state: &Snapshot, thumbnails: &mut Thumbnails) -> Option<Command> {
    let Day {
        campaign,
        window,
        period,
        rewards,
    } = day;
    let id = ui.make_persistent_id(("drops-day", window, campaign, period));
    let mut open = CollapsingState::load_with_default_open(ui.ctx(), id, false);
    let loading = state.loading_day.as_deref() == Some(window.campaign_id.as_str());
    let mut action = None;
    widgets::card(0).show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 0.;
        let (_, rect) = ui.allocate_space(vec2(ui.available_width(), 54.));
        let response = ui
            .interact(rect, id, Sense::click())
            .on_hover_cursor(CursorIcon::PointingHand);
        response.widget_info(|| WidgetInfo::labeled(WidgetType::CollapsingHeader, true, campaign));
        if response.clicked() {
            open.toggle(ui);
            if open.is_open() && period.needs_preview(rewards) && !loading {
                action = Some(Command::Preview(window.campaign_id.clone()));
            }
        }
        let hover = response.hovered() || response.has_focus();
        let (label, color) = summary(*period, rewards);
        let p = ui.painter();
        let turn = 0.25 * open.openness(ui.ctx());
        let arrow = if hover { WHITE } else { FAINT };
        chevron(p, rect.left_center() + vec2(20., 0.), turn, arrow);
        let label = p.layout_no_wrap(label, FontId::proportional(12.5), color);
        let end = rect.right() - 16. - label.size().x;
        p.galley(
            pos2(end, rect.center().y - label.size().y / 2.),
            label,
            color,
        );

        let left = rect.left() + 36.;
        let dates = dates(window);
        let room = end - left - 12.;
        let name = line(ui, campaign, heading_font(13.5), WHITE, room);
        let dates = line(ui, &dates, FontId::proportional(12.), FAINT, room);
        let full = name.elided || dates.elided;
        let height = name.size().y
            + if dates.is_empty() {
                0.
            } else {
                dates.size().y + 2.
            };
        let top = rect.center().y - height / 2.;
        let below = top + name.size().y + 2.;
        ui.painter().galley(pos2(left, top), name, WHITE);
        ui.painter().galley(pos2(left, below), dates, FAINT);
        if full {
            response.on_hover_text(format!("{campaign}\n{}", self::dates(window)));
        }

        let body = |ui: &mut Ui| {
            eframe::egui::Frame::new()
                .inner_margin(eframe::egui::Margin {
                    left: 12,
                    right: 12,
                    top: 2,
                    bottom: 12,
                })
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 8.;
                    if loading || action.is_some() {
                        ui.horizontal(|ui| {
                            ui.add(Spinner::new().size(17.).color(LILAC));
                            ui.label(text("Загружаю награды…", 13., MUTED));
                        });
                    } else if rewards.is_empty() {
                        ui.label(text(
                            "Не удалось загрузить награды. Откройте день ещё раз, чтобы повторить.",
                            13.,
                            MUTED,
                        ));
                    }
                    grid(ui, rewards, *period, state, thumbnails)
                })
                .inner
        };
        let claim = open
            .show_body_unindented(ui, body)
            .and_then(|body| body.inner);
        action = claim.or(action.take());
    });
    action
}

fn summary(period: Period, rewards: &[Reward]) -> (String, Color32) {
    let claimed = rewards.iter().filter(|r| r.claimed).count();
    let ready = rewards.iter().filter(|r| r.ready()).count();
    match period {
        _ if rewards.is_empty() => (String::new(), FAINT),
        Period::Upcoming => (counted(rewards.len()), FAINT),
        _ if ready > 0 => (format!("Можно забрать: {ready}"), GREEN),
        _ if claimed == rewards.len() => ("Всё получено".into(), MUTED),
        _ => (format!("Получено {claimed} из {}", rewards.len()), FAINT),
    }
}

/// How many tiles fit in a row and how wide each of them is.
fn columns(width: f32) -> (usize, f32) {
    let count = ((width + GAP) / (TILE.x + GAP)).floor().max(1.);
    (count as usize, (width - GAP * (count - 1.)) / count)
}

fn grid(
    ui: &mut Ui,
    rewards: &[Reward],
    period: Period,
    state: &Snapshot,
    thumbnails: &mut Thumbnails,
) -> Option<Command> {
    if rewards.is_empty() {
        return None;
    }
    let (columns, width) = columns(ui.available_width());
    let rows = rewards.len().div_ceil(columns) as f32;
    let size = vec2(ui.available_width(), rows * (TILE.y + GAP) - GAP);
    let (rect, area) = ui.allocate_exact_size(size, Sense::hover());
    let mut action = None;
    for (i, reward) in rewards.iter().enumerate() {
        let (row, column) = ((i / columns) as f32, (i % columns) as f32);
        let corner = rect.min + vec2(column * (width + GAP), row * (TILE.y + GAP));
        let cell = Rect::from_min_size(corner, vec2(width, TILE.y));
        if !ui.is_rect_visible(cell) {
            continue;
        }
        let response = ui.interact(cell, area.id.with(i), Sense::hover());
        let enabled = !state.claiming && !state.busy;
        if tile(ui, response, reward, period, enabled, thumbnails)
            && let Some(id) = &reward.claim_id
        {
            action = Some(Command::Claim(vec![id.clone()]));
        }
    }
    action
}

/// Returns whether the reward should be claimed.
fn tile(
    ui: &mut Ui,
    response: Response,
    reward: &Reward,
    period: Period,
    enabled: bool,
    thumbnails: &mut Thumbnails,
) -> bool {
    let rect = response.rect;
    let open = matches!(period, Period::Current | Period::Past);
    let ready = open && reward.ready();
    let p = ui.painter();
    let (fill, edge) = if ready {
        (
            PANEL.lerp_to_gamma(GREEN, 0.06),
            LINE.lerp_to_gamma(GREEN, 0.4),
        )
    } else if period == Period::Current {
        (PANEL, LINE)
    } else {
        // Other days are already inside a card.
        (RAISED.gamma_multiply(0.55), Color32::TRANSPARENT)
    };
    p.rect(
        rect,
        14,
        fill,
        Stroke::new(1.0_f32, edge),
        StrokeKind::Inside,
    );

    let center = pos2(rect.center().x, rect.top() + 14. + ART / 2.);
    let art = reward.image_urls.iter().find_map(|url| thumbnails.get(url));
    if let Some(texture) = &art {
        let fade = if reward.claimed { 0.5 } else { 1. };
        Image::from_texture(texture)
            .corner_radius(10)
            .tint(Color32::WHITE.gamma_multiply(fade))
            .paint_at(ui, Rect::from_center_size(center, fit(texture, ART)));
    } else {
        let slot = Rect::from_center_size(center, Vec2::splat(ART - 10.));
        p.rect_filled(slot, 14, fill.lerp_to_gamma(BORDER, 0.45));
        Icon::Gift.paint(p, center, 28., FAINT);
    }
    if reward.claimed {
        let at = center + Vec2::splat(ART / 2. - 8.);
        p.circle_filled(at, 11., PANEL);
        p.circle_filled(at, 9., GREEN);
        Icon::Check.paint(p, at, 12., BG);
    }

    let inner = rect.shrink2(vec2(12., 12.));
    let color = if reward.claimed { MUTED } else { WHITE };
    let mut job = LayoutJob::simple(reward.name.clone(), heading_font(13.), color, inner.width());
    job.halign = Align::Center;
    job.wrap = TextWrapping {
        max_width: inner.width(),
        max_rows: 2,
        overflow_character: Some('…'),
        ..Default::default()
    };
    let name = p.layout_job(job);
    let elided = name.elided;
    let y = rect.top() + 14. + ART + 25. - name.size().y / 2.;
    p.galley(pos2(rect.center().x, y), name, color);

    let foot = Rect::from_min_max(pos2(inner.left(), inner.bottom() - 28.), inner.max);
    let mut clicked = false;
    let complete = reward.required > 0 && reward.current >= reward.required;
    if reward.claimed {
        caption(ui, foot, "Получено", GREEN);
    } else if ready {
        widgets::inside(ui, foot, widgets::from_left(), |ui| {
            ui.add_enabled_ui(enabled, |ui| {
                clicked = widgets::button(ui, Tone::Good, None, "Забрать", foot.size()).clicked();
            });
        });
    } else if open && complete {
        caption(ui, foot, "Ждём Twitch", MUTED);
        ui.interact(foot, response.id.with("waiting"), Sense::hover())
            .on_hover_text(
                "Время набрано, но Twitch ещё не разрешил забрать награду. Проверьте её в инвентаре Twitch.",
            );
    } else if open && reward.required > 0 {
        progress(ui, foot, reward, period);
    } else if reward.required > 0 {
        caption(ui, foot, &format!("{} мин", reward.required), FAINT);
    }
    if art.is_some() || elided {
        response.on_hover_ui(|ui| preview(ui, reward, thumbnails));
    }
    clicked
}

fn caption(ui: &Ui, foot: Rect, label: &str, color: Color32) {
    ui.painter().text(
        foot.center(),
        Align2::CENTER_CENTER,
        label,
        heading_font(12.5),
        color,
    );
}

fn progress(ui: &Ui, foot: Rect, reward: &Reward, period: Period) {
    let bar = Rect::from_min_max(pos2(foot.left(), foot.bottom() - 6.), foot.max);
    let live = period == Period::Current;
    let color = if live {
        VIOLET.lerp_to_gamma(LILAC, 0.45)
    } else {
        FAINT
    };
    let fraction = reward.current as f32 / reward.required as f32;
    widgets::progress(ui, bar, fraction, color);
    let font = || FontId::proportional(12.);
    let y = foot.top() + 10.;
    let percent = line(ui, &percent(reward), font(), WHITE, foot.width());
    let minutes = format!("{} из {} мин", reward.current, reward.required);
    let minutes = line(ui, &minutes, font(), MUTED, foot.width());
    let fits = minutes.size().x + percent.size().x + 6. <= foot.width();
    let right = pos2(foot.right() - percent.size().x, y - percent.size().y / 2.);
    let left = pos2(foot.left(), y - minutes.size().y / 2.);
    ui.painter().galley(left, minutes, MUTED);
    if fits {
        ui.painter().galley(right, percent, WHITE);
    }
}

fn percent(reward: &Reward) -> String {
    if reward.required == 0 {
        return "—".to_owned();
    }
    let current = reward.current.min(reward.required);
    format!(
        "{}%",
        u128::from(current) * 100 / u128::from(reward.required)
    )
}

fn fit(texture: &TextureHandle, side: f32) -> Vec2 {
    let size = texture.size_vec2();
    size * (side / size.x.max(size.y))
}

/// The full name and larger pictures of everything in the reward.
fn preview(ui: &mut Ui, reward: &Reward, thumbnails: &mut Thumbnails) {
    ui.set_max_width(280.);
    ui.label(title(&reward.name, 14., WHITE));
    let side = if reward.image_urls.len() > 1 {
        80.
    } else {
        160.
    };
    ui.horizontal_wrapped(|ui| {
        for url in &reward.image_urls {
            if let Some(texture) = thumbnails.get(url) {
                ui.add(
                    Image::from_texture(&texture)
                        .fit_to_exact_size(fit(&texture, side))
                        .corner_radius(8),
                );
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gui::probe::{Probe, click, labels};
    use eframe::egui::{CentralPanel, Pos2};

    fn with_yesterday(rewards: Vec<Reward>) -> Snapshot {
        Snapshot {
            other_days: vec![Day {
                period: Period::Past,
                campaign: "Yesterday".into(),
                window: Window {
                    campaign_id: "past".into(),
                    ..Default::default()
                },
                rewards,
            }]
            .into(),
            ..Default::default()
        }
    }

    fn press(state: &Snapshot, expanded: bool, at: Option<Pos2>) -> Option<Command> {
        let mut probe = Probe::new(680., 900.);
        probe
            .ctx
            .memory_mut(|m| m.set_everything_is_visible(expanded));
        let mut action = None;
        for events in [vec![], at.map_or_else(Vec::new, click)] {
            assert!(action.is_none());
            probe.frame(events, |ctx| {
                CentralPanel::default().show(ctx, |ui| {
                    let next = show(ui, state, &mut Thumbnails::default());
                    action = next.or(action.take());
                });
            });
        }
        action
    }

    fn buttons(state: &Snapshot, expanded: bool, label: &str) -> Vec<Pos2> {
        let mut probe = Probe::new(680., 900.);
        probe
            .ctx
            .memory_mut(|m| m.set_everything_is_visible(expanded));
        let output = probe.frame(vec![], |ctx| {
            CentralPanel::default().show(ctx, |ui| {
                assert!(show(ui, state, &mut Thumbnails::default()).is_none());
            });
        });
        labels(&output, label)
            .iter()
            .map(|rect| rect.center())
            .collect()
    }

    #[test]
    fn unknown_past_days_can_be_checked_even_without_current_rewards() {
        let check = |state: &Snapshot| {
            assert!(buttons(state, false, "Забрать всё").is_empty());
            let found = buttons(state, false, "Проверить и забрать");
            assert_eq!(found.len(), 1);
            press(state, false, Some(found[0]))
        };
        let mut state = with_yesterday(vec![]);
        assert!(matches!(check(&state), Some(Command::ClaimAllDays)));
        state.claiming = true;
        assert!(check(&state).is_none());
        state.claiming = false;
        state.busy = true;
        assert!(check(&state).is_none());
        let claimed = Reward {
            claimed: true,
            ..Default::default()
        };
        let state = with_yesterday(vec![claimed]);
        assert!(buttons(&state, false, "Проверить и забрать").is_empty());
    }

    #[test]
    fn everything_and_single_rewards_are_claimed_separately() {
        let reward = |id: &str| Reward {
            name: id.to_owned(),
            current: 60,
            required: 60,
            claim_id: (!id.is_empty()).then(|| id.to_owned()),
            ..Default::default()
        };
        let mut state = with_yesterday(vec![reward("first"), reward("second"), reward("")]);
        // A ready reward is offered at the top even while its day is collapsed.
        assert_eq!(buttons(&state, false, "Забрать всё").len(), 1);
        assert!(buttons(&state, false, "Забрать").is_empty());
        state.rewards = vec![reward("today")];
        let all = buttons(&state, true, "Забрать всё");
        let single = buttons(&state, true, "Забрать");
        assert_eq!((all.len(), single.len()), (1, 3));
        assert_eq!(buttons(&state, true, "Ждём Twitch").len(), 1);
        let press = |at| press(&state, true, Some(at));
        assert!(matches!(press(all[0]), Some(Command::ClaimAllDays)));
        for (at, id) in single.into_iter().zip(["today", "first", "second"]) {
            assert!(matches!(press(at), Some(Command::Claim(ids)) if ids == [id]));
        }
    }

    #[test]
    fn dates_and_counts_read_naturally() {
        let at = |s: &str| {
            let naive = chrono::NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M").unwrap();
            naive.and_local_timezone(Local).unwrap()
        };
        let now = at("2027-01-01 12:00");
        assert_eq!(moment(at("2026-12-31 20:05"), now), "31 дек, 20:05");
        assert_eq!(moment(at("2026-05-09 10:00"), now), "9 мая 2026, 10:00");
        for (count, label) in [
            (1, "1 награда"),
            (3, "3 награды"),
            (5, "5 наград"),
            (11, "11 наград"),
            (21, "21 награда"),
        ] {
            assert_eq!(counted(count), label);
        }
    }
}
