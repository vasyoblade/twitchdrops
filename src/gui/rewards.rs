use std::{
    f32::consts::{FRAC_PI_2, TAU},
    time::Duration,
};

use chrono::Local;
use eframe::egui::{
    Align, Align2, Button, CollapsingHeader, Color32, FontId, Frame, Image, Label, Layout, Margin,
    Rect, Sense, Stroke, TextureHandle, Ui, Vec2, WidgetInfo, WidgetType,
    collapsing_header::CollapsingState,
    text::{LayoutJob, TextWrapping},
    vec2,
};

use super::{BG, BORDER, CORAL, GREEN, LILAC, MUTED, PANEL, Thumbnails, VIOLET, WHITE, text};
use crate::campaign::{Period, Window};
use crate::engine::{Command, Reward, Snapshot};

const MIN_WIDTH: f32 = 192.;
const DIAMETER: f32 = 62.;
const GOLD: Color32 = Color32::from_rgb(255, 202, 109);

fn heading(ui: &mut Ui, state: &Snapshot) -> Option<Command> {
    let mut action = None;
    let has_past = state.past_days().next().is_some();
    ui.horizontal(|ui| {
        ui.label(text("Награды", 21., WHITE).strong());
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if has_past {
                let enabled = !state.claiming && !state.busy && state.can_claim_all_days();
                let button = Button::new(text("Забрать за все дни", 14., WHITE).strong())
                    .min_size(vec2(160., 34.))
                    .fill(VIOLET);
                if ui
                    .add_enabled(enabled, button)
                    .on_hover_text("Забрать награды этой игры за сегодня и все прошлые дни, включая свёрнутые.")
                    .on_disabled_hover_text("Нет доступных наград или сбор уже идёт.")
                    .clicked()
                {
                    action = Some(Command::ClaimAllDays);
                }
            }
            if !state.rewards.is_empty() {
                let claimed = state.rewards.iter().filter(|r| r.claimed).count();
                let label = if has_past { "Сегодня" } else { "Получено" };
                ui.label(text(
                    format!("{label} {claimed} из {}", state.rewards.len()),
                    14.,
                    MUTED,
                ));
            }
        });
    });
    if state.rewards.is_empty() && state.other_days.is_empty() {
        ui.label(text(
            if state.running || state.updated.is_some() {
                "Для этой категории пока нет данных о наградах."
            } else {
                "Укажите категорию и начните фарм, чтобы увидеть доступные награды."
            },
            15.,
            MUTED,
        ));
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
        CollapsingHeader::new(text("Другие дни", 16., LILAC).strong())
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

fn day(
    ui: &mut Ui,
    title: &str,
    window: &Window,
    period: Period,
    rewards: &[Reward],
    thumbnails: &mut Thumbnails,
    state: &Snapshot,
) -> Option<Command> {
    let id = ui.make_persistent_id(("drops-day", window, title, period));
    let current = period == Period::Current;
    let enabled = !state.claiming && !state.busy;
    let past_ready = if period == Period::Past {
        rewards.iter().filter(|r| r.ready()).count()
    } else {
        0
    };
    let mut section = CollapsingState::load_with_default_open(ui.ctx(), id, current);
    let dates = date_range(window);
    let height = if dates.is_empty() { 36. } else { 54. };
    let (_, rect) = ui.allocate_space(vec2(ui.available_width(), height));
    let response = ui.interact(rect, id, Sense::click());
    response.widget_info(|| WidgetInfo::labeled(WidgetType::CollapsingHeader, true, title));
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
    let (status, color) = match period {
        Period::Current => ("Сейчас", GREEN),
        Period::Upcoming => ("Скоро", LILAC),
        Period::Past if past_ready > 0 => ("Завершено", GOLD),
        Period::Past => ("Завершено", MUTED),
        Period::Received => ("Получено", GREEN),
    };
    let claimed = rewards.iter().filter(|r| r.claimed).count();
    let count = if past_ready > 0 {
        format!("{status}  ·  можно забрать {past_ready}")
    } else if rewards.is_empty() {
        status.to_owned()
    } else if matches!(period, Period::Upcoming | Period::Received) {
        format!("{status}  ·  {}", rewards.len())
    } else {
        format!("{status}  ·  {claimed}/{}", rewards.len())
    };
    let painter = ui.painter();
    let hover = response.hovered() || response.has_focus();
    painter.rect_filled(rect, 10, if hover { BORDER } else { PANEL });
    let arrow = rect.left_center() + vec2(18., 0.);
    let direction = Vec2::angled(FRAC_PI_2 * section.openness(ui.ctx()));
    let normal = vec2(-direction.y, direction.x);
    painter.line(
        vec![
            arrow - direction * 2.5 - normal * 4.5,
            arrow + direction * 2.5,
            arrow - direction * 2.5 + normal * 4.5,
        ],
        Stroke::new(2.0_f32, LILAC),
    );
    let badge = painter.text(
        rect.right_center() - vec2(14., 0.),
        Align2::RIGHT_CENTER,
        count,
        FontId::proportional(13.),
        color,
    );
    let x = rect.left() + 34.;
    let mut job = LayoutJob::simple_singleline(title.to_owned(), FontId::proportional(15.), WHITE);
    job.wrap = TextWrapping::truncate_at_width((badge.left() - x - 10.).max(1.));
    let name = painter.layout_job(job);
    if name.elided {
        response.on_hover_text(title);
    }
    let y = rect.center().y - if dates.is_empty() { 0. } else { 9. };
    painter.galley(eframe::egui::pos2(x, y - name.size().y / 2.), name, WHITE);
    if !dates.is_empty() {
        painter.text(
            eframe::egui::pos2(x, y + 19.),
            Align2::LEFT_CENTER,
            dates,
            FontId::proportional(12.),
            MUTED,
        );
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
        let button = Button::new(text("Забрать все", 14., WHITE).strong())
            .min_size(vec2(132., 34.))
            .fill(VIOLET);
        if ui.add_enabled(enabled, button).clicked() {
            let ids = rewards
                .iter()
                .filter(|r| r.ready())
                .filter_map(|r| r.claim_id.clone())
                .collect();
            action = Some(Command::Claim(ids));
        }
        if ready > 0 {
            ui.label(text(format!("Доступно — {ready}"), 13., GOLD));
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
    let accent = if reward.claimed {
        GREEN
    } else if ready {
        GOLD
    } else {
        VIOLET
    };
    let border = if reward.claimed || ready {
        BORDER.lerp_to_gamma(accent, 0.35)
    } else {
        BORDER
    };
    let mut clicked = false;
    Frame::new()
        .fill(PANEL)
        .stroke(Stroke::new(1.0_f32, border))
        .corner_radius(12)
        .inner_margin(Margin::symmetric(10, 9))
        .show(ui, |ui| {
            ui.take_available_width();
            ui.horizontal(|ui| {
                let has_image = progress_ring(ui, reward, accent, thumbnails);
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = if show_claim { 2. } else { 4. };
                    if !show_claim {
                        ui.add_space(if reward.claimed || has_image { 3. } else { 12. });
                    }
                    ui.add(Label::new(text(&reward.name, 15., WHITE).strong()).truncate());
                    if reward.required > 0 {
                        let minutes = format!("{} из {} мин", reward.current, reward.required);
                        ui.add(Label::new(text(minutes, 13., MUTED)).truncate());
                    }
                    if reward.claimed {
                        ui.label(text("Получено", 13., GREEN));
                    } else if show_claim {
                        ui.spacing_mut().button_padding = vec2(10., 3.);
                        let (fg, fill) = if ready { (BG, GOLD) } else { (WHITE, BORDER) };
                        let button = Button::new(text("Забрать", 13., fg).strong())
                            .min_size(vec2(84., 24.))
                            .corner_radius(7)
                            .stroke(Stroke::NONE)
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
                        ui.label(text(percent(reward), 13., LILAC).strong());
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

fn progress_ring(
    ui: &mut Ui,
    reward: &Reward,
    accent: Color32,
    thumbnails: &mut Thumbnails,
) -> bool {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(DIAMETER), Sense::hover());
    if !ui.is_rect_visible(rect) {
        return false;
    }
    let painter = ui.painter();
    let center = rect.center();
    let radius = DIAMETER / 2. - 2.;
    let stroke = Stroke::new(4.0_f32, accent);
    let current = reward.current.min(reward.required);
    if reward.claimed || reward.ready() || (reward.required > 0 && current == reward.required) {
        painter.circle_filled(center, radius, accent.gamma_multiply(0.10));
        painter.circle_stroke(center, radius, stroke);
    } else {
        painter.circle_stroke(center, radius, Stroke::new(4.0_f32, BORDER));
        if current > 0 {
            let fraction = current as f32 / reward.required as f32;
            let steps = (64. * fraction).ceil() as usize;
            let point = |i| {
                center + Vec2::angled(TAU * fraction * i as f32 / steps as f32 - FRAC_PI_2) * radius
            };
            painter.line((0..=steps).map(point).collect(), stroke);
            painter.circle_filled(point(0), 2., accent);
            painter.circle_filled(point(steps), 2., accent);
        }
    }

    let art = reward.image_urls.iter().find_map(|url| thumbnails.get(url));
    if let Some(texture) = &art {
        Image::from_texture(texture)
            .corner_radius(10)
            .paint_at(ui, Rect::from_center_size(center, fit(texture, 43.)));
        response.on_hover_ui(|ui| {
            ui.set_max_width(280.);
            ui.label(text(&reward.name, 15., WHITE).strong());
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
            painter.circle_filled(at, 10., GREEN);
            (at, 0.55)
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
                Stroke::new(3.0_f32, GREEN)
            },
        );
    } else if art.is_none() {
        painter.text(
            center,
            Align2::CENTER_CENTER,
            percent(reward),
            FontId::proportional(14.),
            if reward.ready() { GOLD } else { LILAC },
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
