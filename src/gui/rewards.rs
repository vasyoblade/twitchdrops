use std::{
    f32::consts::{FRAC_PI_2, TAU},
    time::Duration,
};

use chrono::Local;
use eframe::egui::{
    Align, Align2, Button, CollapsingHeader, CursorIcon, FontId, Frame, Image, Label, Layout,
    Margin, Rect, Sense, Stroke, TextureHandle, Ui, Vec2, WidgetInfo, WidgetType,
    collapsing_header::CollapsingState,
    pos2,
    text::{LayoutJob, TextWrapping},
    vec2,
};

use super::{
    BG, BORDER, CORAL, GREEN, LILAC, MUTED, PANEL, RAISED, Thumbnails, VIOLET, WHITE, heading_font,
    icon::Icon, text, title,
};
use crate::campaign::{Period, Window};
use crate::engine::{Command, Reward, Snapshot};

const MIN_WIDTH: f32 = 192.;
const DIAMETER: f32 = 62.;
const RING_WIDTH: f32 = 2.5;

fn empty_rewards(ui: &mut Ui, checked: bool) {
    Frame::new()
        .fill(PANEL)
        .corner_radius(14)
        .inner_margin(16)
        .show(ui, |ui| {
            ui.take_available_width();
            ui.vertical_centered(|ui| {
                let (rect, _) = ui.allocate_exact_size(Vec2::splat(46.), Sense::hover());
                let painter = ui.painter();
                painter.circle_filled(rect.center(), 23., PANEL.lerp_to_gamma(VIOLET, 0.18));
                Icon::Gift.paint(painter, rect.center(), 26., LILAC);
                let message = if checked {
                    "Для этой игры пока нет данных о наградах."
                } else {
                    "Выберите игру и начните фарм, чтобы увидеть награды."
                };
                ui.label(text(message, 14., MUTED));
            });
        });
}

fn claim_button(label: &str, width: f32, enabled: bool) -> Button<'static> {
    Button::new(title(label, 14., WHITE))
        .min_size(vec2(width, 34.))
        .corner_radius(18)
        .fill(if enabled { VIOLET } else { BORDER })
}

fn heading(ui: &mut Ui, state: &Snapshot) -> Option<Command> {
    let mut action = None;
    let has_past = state.past_days().next().is_some();
    ui.horizontal(|ui| {
        if has_past {
            ui.set_height(34.);
        }
        ui.label(title("Награды", 21., WHITE));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if has_past {
                let enabled = !state.claiming && !state.busy && state.can_claim_all_days();
                let button = Button::new(title("Забрать за все дни", 14., LILAC))
                    .min_size(vec2(166., 34.))
                    .corner_radius(18)
                    .fill(PANEL.lerp_to_gamma(VIOLET, 0.18));
                if ui
                    .add_enabled(enabled, button)
                    .on_hover_text("Забрать награды этой игры за сегодня и все прошлые дни, включая свёрнутые.")
                    .on_disabled_hover_text("Нет доступных наград или сбор уже идёт.")
                    .clicked()
                {
                    action = Some(Command::ClaimAllDays);
                }
            }
            // A single campaign already has its own count directly below the heading.
            if state.rewards.windows(2).any(|pair| {
                pair[0].campaign != pair[1].campaign || pair[0].window != pair[1].window
            }) {
                let claimed = state.rewards.iter().filter(|r| r.claimed).count();
                let label = if has_past { "Сегодня" } else { "Получено" };
                ui.label(text(
                    format!("{label} {claimed} из {}", state.rewards.len()),
                    13.,
                    MUTED,
                ));
            }
        });
    });
    if state.rewards.is_empty() && state.other_days.is_empty() {
        empty_rewards(ui, state.running || state.updated.is_some());
    }
    if state.claiming {
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label(text("Получаем награды…", 13., LILAC));
        });
    } else {
        if let Some((at, notice)) = &state.claim_notice
            && at.elapsed() < Duration::from_secs(8)
        {
            ui.label(text(notice, 13., LILAC));
        }
        if let Some(error) = &state.claim_error {
            ui.label(text(error, 13., CORAL));
        }
    }
    action
}

pub(super) fn show(ui: &mut Ui, state: &Snapshot, thumbnails: &mut Thumbnails) -> Option<Command> {
    let mut action = heading(ui, state);
    for group in state
        .rewards
        .chunk_by(|a, b| a.campaign == b.campaign && a.window == b.window)
    {
        if let Some(cmd) = day(
            ui,
            &group[0].campaign,
            &group[0].window,
            Period::Current,
            group,
            thumbnails,
            state,
        ) {
            action = Some(cmd);
        }
    }
    if !state.rewards.is_empty() {
        action = claim_all(ui, &state.rewards, state).or(action);
    }

    let has_days = !state.other_days.is_empty();
    if has_days || state.updated.is_some() {
        ui.add_space(6.);
        CollapsingHeader::new(title("Другие дни", 16., WHITE))
            .id_salt(("other-days", &state.category, has_days))
            .default_open(has_days)
            .show_unindented(ui, |ui| {
                if !has_days {
                    ui.label(text(
                        if state.limited_catalogue {
                            "Общий каталог недоступен. В инвентаре нет других дней для этой игры."
                        } else {
                            "Twitch пока не передал другие дни для этой игры."
                        },
                        14.,
                        MUTED,
                    ));
                    ui.hyperlink_to("Кампании Twitch", "https://www.twitch.tv/drops/campaigns");
                }
                for other in state.other_days.iter() {
                    if let Some(cmd) = day(
                        ui,
                        &other.campaign,
                        &other.window,
                        other.period,
                        &other.rewards,
                        thumbnails,
                        state,
                    ) {
                        action = Some(cmd);
                    }
                }
            });
    }
    action
}

fn date_range(window: &Window) -> String {
    let start = window.start.map(|date| date.with_timezone(&Local));
    let end = window.end.map(|date| date.with_timezone(&Local));
    match (start, end) {
        (Some(a), Some(b)) if a.date_naive() == b.date_naive() => {
            format!("{} – {}", a.format("%d.%m.%Y   %H:%M"), b.format("%H:%M"))
        }
        (Some(a), Some(b)) => format!(
            "{} — {}",
            a.format("%d.%m.%Y %H:%M"),
            b.format("%d.%m.%Y %H:%M")
        ),
        (Some(a), None) => format!("С {}", a.format("%d.%m.%Y %H:%M")),
        (None, Some(b)) => format!("До {}", b.format("%d.%m.%Y %H:%M")),
        _ => String::new(),
    }
}

fn day_badge(ui: &Ui, rect: Rect, period: Period, rewards: &[Reward], past_ready: usize) -> Rect {
    let (status, color) = match period {
        Period::Current => ("Сейчас", GREEN),
        Period::Upcoming => ("Скоро", LILAC),
        Period::Past if past_ready > 0 => ("Завершено", GREEN),
        Period::Past => ("Завершено", MUTED),
        Period::Received => ("Получено", GREEN),
    };
    let count = if past_ready > 0 {
        format!("{status}  ·  доступно {past_ready}")
    } else if rewards.is_empty() {
        status.to_owned()
    } else if matches!(period, Period::Upcoming | Period::Received) {
        format!("{status}  ·  {}", rewards.len())
    } else {
        let claimed = rewards.iter().filter(|r| r.claimed).count();
        format!("{status}  ·  {claimed}/{}", rewards.len())
    };
    let painter = ui.painter();
    let label = painter.layout_no_wrap(count, FontId::proportional(12.), color);
    let padding = vec2(10., 4.);
    let badge = Align2::RIGHT_CENTER.anchor_size(
        rect.right_center() - vec2(12., 0.),
        label.size() + 2. * padding,
    );
    painter.rect_filled(badge, 12, color.gamma_multiply(0.10));
    painter.galley(badge.min + padding, label, color);
    badge
}

fn day(
    ui: &mut Ui,
    campaign: &str,
    window: &Window,
    period: Period,
    rewards: &[Reward],
    thumbnails: &mut Thumbnails,
    state: &Snapshot,
) -> Option<Command> {
    let id = ui.make_persistent_id(("drops-day", window, campaign, period));
    let current = period == Period::Current;
    let enabled = !state.claiming && !state.busy;
    let past_ready = if period == Period::Past {
        rewards.iter().filter(|r| r.ready()).count()
    } else {
        0
    };
    let mut section = CollapsingState::load_with_default_open(ui.ctx(), id, current);
    let dates = date_range(window);
    let height = if dates.is_empty() { 40. } else { 56. };
    let (_, rect) = ui.allocate_space(vec2(ui.available_width(), height));
    let response = ui
        .interact(rect, id, Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand);
    response.widget_info(|| WidgetInfo::labeled(WidgetType::CollapsingHeader, true, campaign));
    let mut action = None;
    if response.clicked() {
        section.toggle(ui);
        if section.is_open()
            && period.needs_preview(rewards)
            && state.loading_day.as_deref() != Some(window.campaign_id.as_str())
        {
            action = Some(Command::Preview(window.campaign_id.clone()));
        }
    }
    let painter = ui.painter();
    let hover = response.hovered() || response.has_focus();
    painter.rect_filled(rect, 15, if hover { BORDER } else { RAISED });
    let arrow = rect.left_center() + vec2(18., 0.);
    let direction = Vec2::angled(FRAC_PI_2 * section.openness(ui.ctx()));
    let normal = vec2(-direction.y, direction.x);
    painter.line(
        vec![
            arrow - direction * 2.5 - normal * 4.5,
            arrow + direction * 2.5,
            arrow - direction * 2.5 + normal * 4.5,
        ],
        Stroke::new(
            1.8_f32,
            if hover || section.is_open() {
                LILAC
            } else {
                MUTED
            },
        ),
    );
    let badge = day_badge(ui, rect, period, rewards, past_ready);
    let x = rect.left() + 34.;
    let line = |value: &str, font, color, y| {
        let mut job = LayoutJob::simple_singleline(value.to_owned(), font, color);
        job.wrap = TextWrapping::truncate_at_width((badge.left() - x - 10.).max(1.));
        let label = painter.layout_job(job);
        let elided = label.elided;
        painter.galley(pos2(x, y - label.size().y / 2.), label, color);
        elided
    };
    let y = rect.center().y - if dates.is_empty() { 0. } else { 9. };
    let name_elided = line(campaign, heading_font(15.), WHITE, y);
    if !dates.is_empty() && line(&dates, FontId::proportional(12.), MUTED, y + 19.) {
        response.on_hover_text(format!("{campaign}\n{dates}"));
    } else if name_elided {
        response.on_hover_text(campaign);
    }
    let _ = section.show_body_unindented(ui, |ui| {
        if state.loading_day.as_deref() == Some(window.campaign_id.as_str())
            || matches!(action, Some(Command::Preview(_)))
        {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(text(
                    if rewards.is_empty() {
                        "Загружаю награды…"
                    } else {
                        "Проверяю доступность наград…"
                    },
                    13.,
                    MUTED,
                ));
            });
        } else if rewards.is_empty() {
            ui.label(text(
                "Не удалось загрузить награды. Откройте день ещё раз, чтобы повторить.",
                13.,
                MUTED,
            ));
        }
        let gap = ui.spacing().item_spacing.x;
        let columns = ((ui.available_width() + gap) / (MIN_WIDTH + gap))
            .floor()
            .max(1.) as usize;
        for row in rewards.chunks(columns) {
            ui.columns(columns, |cells| {
                for (cell, reward) in cells.iter_mut().zip(row) {
                    if reward_card(cell, reward, thumbnails, period, enabled)
                        && let Some(id) = &reward.claim_id
                    {
                        action = Some(Command::Claim(vec![id.clone()]));
                    }
                }
            });
        }
        if past_ready > 0
            && let Some(cmd) = claim_all(ui, rewards, state)
        {
            action = Some(cmd);
        }
    });
    action
}

fn claim_all(ui: &mut Ui, rewards: &[Reward], state: &Snapshot) -> Option<Command> {
    let mut action = None;
    let ready = rewards.iter().filter(|r| r.ready()).count();
    let enabled = !state.claiming && !state.busy && ready > 0;
    ui.add_space(4.);
    ui.horizontal(|ui| {
        let button = claim_button("Забрать все", 132., enabled);
        if ui.add_enabled(enabled, button).clicked() {
            let ids = rewards
                .iter()
                .filter(|r| r.ready())
                .filter_map(|r| r.claim_id.clone())
                .collect();
            action = Some(Command::Claim(ids));
        }
        if ready > 0 {
            ui.label(text(format!("Доступно — {ready}"), 13., GREEN));
        }
    });
    action
}

fn reward_card(
    ui: &mut Ui,
    reward: &Reward,
    thumbnails: &mut Thumbnails,
    period: Period,
    enabled: bool,
) -> bool {
    let show_claim = matches!(period, Period::Current | Period::Past)
        && !reward.claimed
        && (reward.ready() || (reward.required > 0 && reward.current >= reward.required));
    let ready = show_claim && reward.ready();
    let mut clicked = false;
    Frame::new()
        .fill(PANEL)
        .corner_radius(16)
        .inner_margin(Margin::symmetric(12, 11))
        .show(ui, |ui| {
            ui.take_available_width();
            ui.horizontal(|ui| {
                let has_image = progress_ring(ui, reward, thumbnails);
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = if show_claim { 2. } else { 3. };
                    if !show_claim {
                        ui.add_space(if reward.claimed || has_image { 4. } else { 13. });
                    }
                    ui.add(Label::new(title(&reward.name, 14., WHITE)).truncate());
                    if reward.required > 0 {
                        let minutes = format!("{} из {} мин", reward.current, reward.required);
                        ui.add(Label::new(text(minutes, 12.5, MUTED)).truncate());
                    }
                    if reward.claimed {
                        ui.label(text("Получено", 13., GREEN));
                    } else if show_claim {
                        ui.spacing_mut().interact_size.y = 24.;
                        ui.spacing_mut().button_padding = vec2(10., 3.);
                        let (fg, fill) = if ready { (BG, GREEN) } else { (WHITE, BORDER) };
                        let button = Button::new(title("Забрать", 13., fg))
                            .min_size(vec2(84., 24.))
                            .corner_radius(12)
                            .fill(fill);
                        let response = ui.add_enabled(enabled && ready, button);
                        if ready {
                            clicked = response.clicked();
                        } else {
                            response.on_disabled_hover_text(
                                "Время набрано. Twitch пока не подтвердил возможность получения. Проверьте награду в инвентаре Twitch.",
                            );
                        }
                    } else if has_image {
                        ui.label(title(percent(reward), 13., LILAC));
                    }
                });
            });
        });
    clicked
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

fn progress_ring(ui: &mut Ui, reward: &Reward, thumbnails: &mut Thumbnails) -> bool {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(DIAMETER), Sense::hover());
    if !ui.is_rect_visible(rect) {
        return false;
    }
    let painter = ui.painter();
    let center = rect.center();
    let radius = (DIAMETER - RING_WIDTH) / 2.;
    let accent = if reward.claimed {
        BORDER.lerp_to_gamma(GREEN, 0.45)
    } else if reward.ready() {
        GREEN
    } else {
        VIOLET.lerp_to_gamma(LILAC, 0.4)
    };
    let stroke = Stroke::new(RING_WIDTH, accent);
    let current = reward.current.min(reward.required);
    painter.circle_filled(center, radius, BG.lerp_to_gamma(accent, 0.06));
    if reward.claimed || reward.ready() || (reward.required > 0 && current == reward.required) {
        painter.circle_stroke(center, radius, stroke);
    } else {
        painter.circle_stroke(center, radius, Stroke::new(RING_WIDTH, BORDER));
        if current > 0 {
            let fraction = current as f32 / reward.required as f32;
            let steps = (64. * fraction).ceil() as usize;
            let point = |i| {
                center + Vec2::angled(TAU * fraction * i as f32 / steps as f32 - FRAC_PI_2) * radius
            };
            painter.line((0..=steps).map(point).collect(), stroke);
            painter.circle_filled(point(0), RING_WIDTH / 2., accent);
            painter.circle_filled(point(steps), RING_WIDTH / 2., accent);
        }
    }

    let art = reward.image_urls.iter().find_map(|url| thumbnails.get(url));
    if let Some(texture) = &art {
        Image::from_texture(texture)
            .corner_radius(10)
            .paint_at(ui, Rect::from_center_size(center, fit(texture, 43.)));
        response.on_hover_ui(|ui| {
            ui.set_max_width(280.);
            ui.label(title(&reward.name, 15., WHITE));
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
        });
    }
    if reward.claimed {
        let (at, scale) = if art.is_some() {
            let at = center + vec2(20., 20.);
            painter.circle_filled(at, 11., PANEL);
            painter.circle_filled(at, 9., GREEN);
            (at, 0.5)
        } else {
            (center, 1.)
        };
        painter.line(
            vec![
                at + vec2(-9., 0.) * scale,
                at + vec2(-3., 6.) * scale,
                at + vec2(10., -7.) * scale,
            ],
            if art.is_some() {
                Stroke::new(2.0_f32, BG)
            } else {
                Stroke::new(2.5_f32, GREEN)
            },
        );
    } else if art.is_none() {
        painter.text(
            center,
            Align2::CENTER_CENTER,
            percent(reward),
            heading_font(14.),
            if reward.ready() { GREEN } else { LILAC },
        );
    }
    art.is_some()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::campaign::Day;
    use eframe::egui::{
        CentralPanel, Context, Event, FullOutput, PointerButton, Pos2, RawInput, Shape,
    };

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

    fn render(
        state: &Snapshot,
        expanded: bool,
    ) -> (FullOutput, impl Fn(Pos2) -> Option<Command> + '_) {
        let ctx = Context::default();
        super::super::configure(&ctx);
        ctx.memory_mut(|m| m.set_everything_is_visible(expanded));
        let frame = move |events| {
            let input = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(680., 640.))),
                events,
                ..Default::default()
            };
            let mut action = None;
            let output = ctx.run(input, |ctx| {
                CentralPanel::default().show(ctx, |ui| {
                    action = show(ui, state, &mut Thumbnails::default());
                });
            });
            (output, action)
        };
        let (output, action) = frame(vec![]);
        assert!(action.is_none());
        let click = move |pos| {
            let button = |pressed| Event::PointerButton {
                pos,
                pressed,
                button: PointerButton::Primary,
                modifiers: Default::default(),
            };
            frame(vec![Event::PointerMoved(pos), button(true), button(false)]).1
        };
        (output, click)
    }

    fn buttons(output: &FullOutput, label: &str) -> Vec<Pos2> {
        output
            .shapes
            .iter()
            .filter_map(|s| match &s.shape {
                Shape::Text(t) if t.galley.text() == label => {
                    Some(t.visual_bounding_rect().center())
                }
                _ => None,
            })
            .collect()
    }

    #[test]
    fn all_days_checks_collapsed_campaigns_even_without_current_rewards() {
        let click_global = |state: &Snapshot| {
            let (output, click) = render(state, false);
            assert!(buttons(&output, "Забрать все").is_empty());
            let global = buttons(&output, "Забрать за все дни");
            assert_eq!(global.len(), 1);
            click(global[0])
        };
        let mut state = with_yesterday(vec![]);
        assert!(matches!(click_global(&state), Some(Command::ClaimAllDays)));
        state.claiming = true;
        assert!(click_global(&state).is_none());
        state.claiming = false;
        state.busy = true;
        assert!(click_global(&state).is_none());
        let claimed = Reward {
            claimed: true,
            ..Default::default()
        };
        assert!(click_global(&with_yesterday(vec![claimed])).is_none());
    }

    #[test]
    fn all_days_and_individual_day_buttons_have_distinct_scopes() {
        let reward = |id: &str| Reward {
            name: id.to_owned(),
            current: 60,
            required: 60,
            claim_id: (!id.is_empty()).then(|| id.to_owned()),
            ..Default::default()
        };
        let mut state = with_yesterday(vec![reward("first"), reward("second"), reward("")]);
        state.rewards = vec![reward("today")];
        let (output, click) = render(&state, true);
        let global = buttons(&output, "Забрать за все дни");
        let all = buttons(&output, "Забрать все");
        let single = buttons(&output, "Забрать");
        assert_eq!(global.len(), 1);
        assert_eq!(all.len(), 2);
        assert_eq!(single.len(), 4);
        assert!(matches!(click(global[0]), Some(Command::ClaimAllDays)));
        assert!(matches!(click(all[0]), Some(Command::Claim(ids)) if ids == ["today"]));
        assert!(matches!(click(all[1]), Some(Command::Claim(ids)) if ids == ["first", "second"]));
        assert!(matches!(click(single[1]), Some(Command::Claim(ids)) if ids == ["first"]));
        assert!(click(single[3]).is_none());
    }
}
