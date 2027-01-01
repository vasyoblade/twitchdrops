//! Reward tiles of the current campaigns, then the days to come and the past ones.
mod forecast;

use std::time::Duration;

use chrono::{DateTime, Datelike, Local, Utc};
use eframe::egui::{
    Align2, Color32, CursorIcon, FontId, Image, Rect, Response, Sense, Spinner, Stroke, StrokeKind,
    TextureHandle, Ui, Vec2, WidgetInfo, WidgetType,
    collapsing_header::CollapsingState,
    pos2,
    text::{LayoutJob, TextWrapping},
    vec2,
};

use super::{
    CORAL, FAINT, GREEN, LILAC, MUTED, TWITCH, TWITCH_LINE, TWITCH_PANEL, TWITCH_TEXT, Thumbnails,
    WHITE, heading_font,
    icon::{Icon, chevron},
    text, title,
    widgets::{self, Tone, line},
};
use crate::campaign::{Day, Period, Window};
use crate::engine::{Command, Reward, Snapshot};

// The narrowest tile. Wider windows stretch it before adding another column.
const TILE: Vec2 = vec2(144., 154.);
const GAP: f32 = 13.;
const ART: f32 = 74.;
const PICTURE: f32 = 86.;
const SURFACE: Color32 = Color32::from_rgb(24, 24, 27);
const CAMPAIGNS: &str = "https://www.twitch.tv/drops/campaigns";

pub(super) fn show(ui: &mut Ui, state: &Snapshot, thumbnails: &mut Thumbnails) -> Option<Command> {
    let mut action = heading(ui, state);
    let mut upcoming = state
        .other_days
        .iter()
        .filter(|day| day.period == Period::Upcoming)
        .peekable();
    let mut past = state
        .past_days()
        .filter(|day| day.rewards.iter().any(Reward::ready))
        .peekable();
    let no_days = upcoming.peek().is_none() && past.peek().is_none();
    if state.rewards.is_empty() && no_days {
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
    if upcoming.peek().is_some() {
        section(ui, "Скоро");
        for other in upcoming {
            action = day(ui, other, state, thumbnails).or(action);
        }
    }
    if past.peek().is_some() {
        section(ui, "Прошлые дни");
        for other in past {
            action = day(ui, other, state, thumbnails).or(action);
        }
    }
    if state.limited_catalogue && no_days {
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
    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 34.), Sense::hover());
    let name = ui
        .painter()
        .layout_no_wrap("Награды".into(), heading_font(22.), WHITE);
    let count = pos2(row.left() + name.size().x + 10., row.center().y + 1.);
    ui.painter().galley(
        row.left_center() - vec2(0., name.size().y / 2.),
        name,
        WHITE,
    );
    if !state.rewards.is_empty() {
        let claimed = state.rewards.iter().filter(|r| r.claimed).count();
        let label = ui.painter().layout_no_wrap(
            format!("{claimed} из {}", state.rewards.len()),
            heading_font(12.),
            MUTED,
        );
        let badge = Rect::from_center_size(
            count + vec2(label.size().x / 2. + 9., 0.),
            vec2(label.size().x + 18., 22.),
        );
        ui.painter().rect_filled(badge, 11, TWITCH_PANEL);
        ui.painter()
            .galley(badge.center() - label.size() / 2., label, MUTED);
    }
    widgets::inside(ui, row, widgets::from_right(), |ui| {
        if state.claiming {
            ui.label(text("Забираю награды…", 13., MUTED));
            ui.add(Spinner::new().size(17.).color(LILAC));
        } else if state.can_claim_all_days() {
            // A hidden day can still need a Twitch lookup for missing claim IDs.
            let (tone, icon, label, hint) = if state.ready_ids().next().is_some() {
                (
                    Tone::Twitch,
                    Some(Icon::Gift),
                    "Забрать всё",
                    "Все готовые награды этой игры, включая прошлые дни",
                )
            } else {
                (
                    Tone::Quiet,
                    None,
                    "Проверить и забрать",
                    "Проверить у Twitch, остались ли награды за прошлые дни",
                )
            };
            ui.add_enabled_ui(!state.busy, |ui| {
                if widgets::button(ui, tone, icon, label, vec2(0., 31.))
                    .on_hover_text(hint)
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
        let art = cell.with_max_y(cell.top() + PICTURE);
        p.rect_filled(art, 0, TWITCH_PANEL.gamma_multiply(fade));
        for (y, width) in [(12., 0.65), (36., 0.45)] {
            let bar = Rect::from_min_size(
                art.left_bottom() + vec2(0., y),
                vec2(cell.width() * width, 9.),
            );
            p.rect_filled(bar, 3, TWITCH_LINE.gamma_multiply(fade));
        }
    }
}

fn empty(ui: &mut Ui, state: &Snapshot) {
    eframe::egui::Frame::new().inner_margin(24).show(ui, |ui| {
        ui.take_available_width();
        ui.vertical_centered(|ui| {
            let (rect, _) = ui.allocate_exact_size(Vec2::splat(44.), Sense::hover());
            let p = ui.painter();
            p.rect_filled(rect, 6, TWITCH_PANEL.lerp_to_gamma(TWITCH, 0.15));
            Icon::Gift.paint(p, rect.center(), 24., LILAC);
            ui.add_space(4.);
            ui.label(text(
                if state.can_claim_all_days() {
                    "Twitch ещё не подтвердил доступность наград за прошлые дни."
                } else if state.updated.is_none() {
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

fn section(ui: &mut Ui, name: &str) {
    ui.add_space(14.);
    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 30.), Sense::hover());
    ui.painter().text(
        row.left_center(),
        Align2::LEFT_CENTER,
        name,
        heading_font(15.),
        WHITE,
    );
}

/// The name of a campaign on the left and its deadline on the right.
fn campaign(ui: &mut Ui, name: &str, dates: &str) {
    let (row, response) = ui.allocate_exact_size(vec2(ui.available_width(), 26.), Sense::hover());
    let dates = line(ui, dates, FontId::proportional(12.5), FAINT, f32::INFINITY);
    let room = row.width() - dates.size().x - 14.;
    let label = line(ui, name, heading_font(14.), TWITCH_TEXT, room);
    let y = row.center().y;
    if label.elided {
        response.on_hover_text(name);
    }
    let right = pos2(row.right() - dates.size().x, y - dates.size().y / 2.);
    let left = pos2(row.left(), y - label.size().y / 2.);
    ui.painter().galley(right, dates, FAINT);
    ui.painter().galley(left, label, TWITCH_TEXT);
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
    eframe::egui::Frame::new()
        .fill(SURFACE)
        .corner_radius(6)
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.;
            let (_, rect) = ui.allocate_space(vec2(ui.available_width(), 54.));
            let response = ui
                .interact(rect, id, Sense::click())
                .on_hover_cursor(CursorIcon::PointingHand);
            response
                .widget_info(|| WidgetInfo::labeled(WidgetType::CollapsingHeader, true, campaign));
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
            let arrow = if hover || open.is_open() {
                TWITCH_TEXT
            } else {
                MUTED
            };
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
    if period == Period::Past {
        let ready = rewards.iter().filter(|r| r.ready()).count();
        (format!("Можно забрать: {ready}"), GREEN)
    } else if rewards.is_empty() {
        (String::new(), FAINT)
    } else {
        (counted(rewards.len()), FAINT)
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
    // Short titles can share a tighter grid. Reserve a second line for the
    // whole campaign when needed so the claim buttons stay aligned.
    let multiline = rewards.iter().any(|r| {
        r.name.contains('\n') || line(ui, &r.name, heading_font(13.5), WHITE, width).elided
    });
    let height = if multiline { TILE.y } else { TILE.y - 13. };
    let forecasts = forecast::for_group(state, rewards, period, Utc::now());
    let row_height = height + if forecasts.is_empty() { 0. } else { 21. };
    let rows = rewards.len().div_ceil(columns) as f32;
    let size = vec2(ui.available_width(), rows * (row_height + GAP) - GAP);
    let (rect, area) = ui.allocate_exact_size(size, Sense::hover());
    let mut action = None;
    for (i, reward) in rewards.iter().enumerate() {
        let (row, column) = ((i / columns) as f32, (i % columns) as f32);
        let corner = rect.min + vec2(column * (width + GAP), row * (row_height + GAP));
        let cell = Rect::from_min_size(corner, vec2(width, row_height));
        if !ui.is_rect_visible(cell) {
            continue;
        }
        let id = area.id.with(i);
        let tile_bottom = cell.top() + height;
        if let Some(Some(estimate)) = forecasts.get(i) {
            estimate.show(ui, cell.with_min_y(tile_bottom), id.with("estimate"));
        }
        let response = ui.interact(cell.with_max_y(tile_bottom), id, Sense::hover());
        if tile(ui, response, reward, period, state, thumbnails)
            && let Some(id) = &reward.claim_id
        {
            action = Some(Command::Claim(vec![id.clone()]));
        }
    }
    action
}

#[derive(Clone, Copy)]
struct ClaimPulse {
    frame: u64,
    claimed: bool,
    started: Option<f64>,
}

// The first frame already contains the user's inventory. Animate only a
// visible transition, including an automatic claim between two polls.
fn claim_pulse(ui: &Ui, state: &Snapshot, reward: &Reward) -> f32 {
    if reward.drop_id.is_empty() {
        return 0.;
    }
    let id = ui.make_persistent_id((
        "claim-pulse",
        &state.account,
        &state.slug,
        &reward.window,
        &reward.drop_id,
    ));
    let frame = ui.ctx().cumulative_frame_nr();
    let now = ui.input(|i| i.time);
    let intensity = ui.data_mut(|data| {
        let pulse = data.get_temp_mut_or(
            id,
            ClaimPulse {
                frame,
                claimed: reward.claimed,
                started: None,
            },
        );
        if !reward.claimed || frame.saturating_sub(pulse.frame) > 1 {
            pulse.started = None;
        } else if !pulse.claimed {
            pulse.started = Some(now);
        }
        pulse.frame = frame;
        pulse.claimed = reward.claimed;
        let Some(start) = pulse.started else {
            return 0.;
        };
        let t = ((now - start) / 0.85).clamp(0., 1.) as f32;
        if t >= 1. {
            pulse.started = None;
        }
        (1. - t).powi(2)
    });
    if intensity > 0. {
        ui.ctx().request_repaint();
    }
    intensity
}

/// Returns whether the reward should be claimed.
fn tile(
    ui: &mut Ui,
    response: Response,
    reward: &Reward,
    period: Period,
    state: &Snapshot,
    thumbnails: &mut Thumbnails,
) -> bool {
    let rect = response.rect;
    let open = matches!(period, Period::Current | Period::Past);
    let ready = open && reward.ready();
    let pulse = if open {
        claim_pulse(ui, state, reward)
    } else {
        0.
    };
    let p = ui.painter();
    // Keep the controls still when hovering. Only the artwork is raised.
    let base = rect.with_max_y(rect.top() + PICTURE);
    let hit = ui.interact(base, response.id.with("art"), Sense::hover());
    let raised = ready || hit.hovered();
    let panel = if raised {
        widgets::lift(ui, base, 4.)
    } else {
        base
    };
    let fill = if ready {
        TWITCH_PANEL.lerp_to_gamma(TWITCH, 0.16)
    } else if period == Period::Current {
        SURFACE
    } else {
        TWITCH_PANEL
    };
    p.rect_filled(panel, 0, fill.lerp_to_gamma(GREEN, 0.23 * pulse));
    p.rect_stroke(
        panel,
        0,
        Stroke::new(
            1. + pulse,
            Color32::from_white_alpha(14).lerp_to_gamma(GREEN, pulse),
        ),
        StrokeKind::Inside,
    );
    let center = panel.center();
    let art = reward.image_urls.iter().find_map(|url| thumbnails.get(url));
    if let Some(texture) = &art {
        let fade = if reward.claimed && !hit.hovered() {
            0.68 + 0.32 * pulse
        } else {
            1.
        };
        Image::from_texture(texture)
            .tint(Color32::WHITE.gamma_multiply(fade))
            .paint_at(
                ui,
                Rect::from_center_size(center, fit(texture, ART + 7. * pulse)),
            );
    } else {
        let tint = if ready {
            TWITCH_TEXT
        } else {
            FAINT.lerp_to_gamma(GREEN, pulse)
        };
        Icon::Gift.paint(p, center, 30. + 5. * pulse, tint);
    }
    let color = if reward.claimed { MUTED } else { WHITE };
    let mut job = LayoutJob::simple(reward.name.clone(), heading_font(13.5), color, rect.width());
    job.wrap = TextWrapping {
        max_width: rect.width(),
        max_rows: 2,
        overflow_character: Some('…'),
        ..Default::default()
    };
    let name = p.layout_job(job);
    let elided = name.elided;
    let title = Rect::from_min_size(base.left_bottom() + vec2(0., 6.), name.size());
    p.galley(title.min, name, color);
    if elided {
        ui.interact(title, response.id.with("title"), Sense::hover())
            .on_hover_text(&reward.name);
    }
    if art.is_some() {
        hit.on_hover_ui(|ui| preview(ui, reward, thumbnails));
    }
    let foot = rect.with_min_y(rect.bottom() - 27.);
    let mut clicked = false;
    let complete = reward.required > 0 && reward.current >= reward.required;
    if reward.claimed {
        Icon::Check.paint(
            ui.painter(),
            foot.left_center() + vec2(7., 0.),
            15. + 5. * pulse,
            GREEN,
        );
        caption(ui, foot.with_min_x(foot.left() + 20.), "Получено", GREEN);
    } else if ready {
        widgets::inside(ui, foot, widgets::from_left(), |ui| {
            ui.add_enabled_ui(!state.claiming && !state.busy, |ui| {
                clicked = widgets::button(ui, Tone::Twitch, None, "Забрать", foot.size()).clicked();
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
    clicked
}

fn caption(ui: &Ui, foot: Rect, label: &str, color: Color32) {
    ui.painter().text(
        foot.left_center(),
        Align2::LEFT_CENTER,
        label,
        heading_font(12.5),
        color,
    );
}

fn progress(ui: &Ui, foot: Rect, reward: &Reward, period: Period) {
    let bar = foot.with_min_y(foot.bottom() - 5.);
    let live = period == Period::Current;
    let color = if live { TWITCH } else { FAINT };
    let fraction = reward.current as f32 / reward.required as f32;
    widgets::progress(ui, bar, fraction, color);
    let font = || FontId::proportional(12.);
    let y = foot.top() + 10.;
    let percent = line(
        ui,
        &percent(reward),
        heading_font(12.),
        TWITCH_TEXT,
        foot.width(),
    );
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

pub(super) fn percent(reward: &Reward) -> String {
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
    ui.set_max_width(216.);
    ui.label(title(&reward.name, 14., WHITE));
    let side = if reward.image_urls.len() > 1 {
        72.
    } else {
        112.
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
    fn past_days_disappear_after_the_last_available_claim() {
        let missed = Reward {
            current: 525,
            required: 540,
            ..Default::default()
        };
        let mut state = with_yesterday(vec![
            missed.clone(),
            Reward {
                claim_id: Some("available".into()),
                current: 60,
                required: 60,
                ..Default::default()
            },
        ]);
        let past = state.other_days[0].clone();
        state.other_days = vec![
            Day {
                campaign: "Missed".into(),
                rewards: vec![missed],
                ..past.clone()
            },
            Day {
                campaign: "Received".into(),
                period: Period::Received,
                rewards: vec![Reward {
                    claimed: true,
                    ..Default::default()
                }],
                ..past.clone()
            },
            past,
        ]
        .into();
        state.updated = Some(std::time::SystemTime::now());
        let visible = |state: &Snapshot, label| !buttons(state, true, label).is_empty();
        assert!(visible(&state, "Прошлые дни") && visible(&state, "Yesterday"));
        assert!(!visible(&state, "Missed") && !visible(&state, "Received"));
        assert!(visible(&state, "Забрать"));

        std::sync::Arc::make_mut(&mut state.other_days)[2].rewards[1].claimed = true;
        assert!(!visible(&state, "Прошлые дни") && !visible(&state, "Yesterday"));
        assert!(!visible(&state, "Забрать всё"));
        assert!(visible(
            &state,
            "Сейчас у этой игры нет наград за просмотр."
        ));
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
        assert!(buttons(&state, false, "Прошлые дни").is_empty());
        assert!(buttons(&state, false, "Yesterday").is_empty());
        assert!(matches!(check(&state), Some(Command::ClaimAllDays)));
        state.claiming = true;
        assert!(buttons(&state, false, "Проверить и забрать").is_empty());
        assert_eq!(buttons(&state, false, "Забираю награды…").len(), 1);
        state.claiming = false;
        state.busy = true;
        assert!(check(&state).is_none());
        let state = with_yesterday(vec![Reward {
            current: 60,
            required: 60,
            needs_instance: true,
            ..Default::default()
        }]);
        assert!(buttons(&state, true, "Yesterday").is_empty());
        assert!(matches!(check(&state), Some(Command::ClaimAllDays)));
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
    fn pulse_needs_a_visible_confirmation_and_expires_without_restarting() {
        let mut probe = Probe::new(460., 320.);
        let state = Snapshot {
            account: Some("viewer".into()),
            ..Default::default()
        };
        let mut draw = |state: &Snapshot, id: &str, claimed, ready: bool| {
            let reward = Reward {
                drop_id: id.into(),
                claimed,
                claim_id: ready.then(|| "claim".into()),
                ..Default::default()
            };
            let mut value = 0.;
            probe.frame(vec![], |ctx| {
                CentralPanel::default().show(ctx, |ui| value = claim_pulse(ui, state, &reward));
            });
            value
        };
        assert_eq!(draw(&state, "already", true, false), 0.);
        assert_eq!(draw(&state, "manual", false, false), 0.);
        assert_eq!(draw(&state, "manual", false, true), 0.);
        assert!(draw(&state, "manual", true, true) > 0.);
        assert_eq!(draw(&state, "manual", true, false), 0.);
        assert_eq!(draw(&state, "auto", false, false), 0.);
        assert!(draw(&state, "auto", true, true) > 0.);
        assert_eq!(draw(&state, "hidden", false, true), 0.);
        assert_eq!(draw(&state, "different", true, true), 0.);
        assert_eq!(draw(&state, "hidden", true, true), 0.);
        assert_eq!(draw(&state, "other-account", false, true), 0.);
        assert_eq!(draw(&Snapshot::default(), "other-account", true, true), 0.);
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
