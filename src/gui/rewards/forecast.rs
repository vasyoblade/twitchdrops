//! Local time estimates for one campaign window.
use chrono::{DateTime, Local, Utc};
use eframe::egui::{Id, Rect, Sense, Ui, vec2};

use super::{CORAL, GREEN, Icon, MUTED, Period, Reward, Snapshot, heading_font, line, moment};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Estimate {
    At { time: DateTime<Utc>, last: bool },
    TooLate(DateTime<Utc>),
    AwaitingUpdate,
}

/// A group shares a viewing window, which can be shorter than the campaign.
/// Use the time of the inventory reading so the prediction stays steady
/// between checks. Twitch stops crediting minutes at the exact closing instant.
pub(super) fn for_group(
    state: &Snapshot,
    rewards: &[Reward],
    period: Period,
    now: DateTime<Utc>,
) -> Vec<Option<Estimate>> {
    if period != Period::Current
        || !state.running
        || state.stalled
        || state.error.is_some()
        || state.channel.as_deref().is_none_or(str::is_empty)
    {
        return vec![];
    }
    let (Some(first), Some(updated)) = (rewards.first(), state.updated) else {
        return vec![];
    };
    let window = &first.window;
    if window.end.is_some_and(|end| now >= end) || window.start.is_some_and(|start| now < start) {
        return vec![];
    }
    let observed = DateTime::<Utc>::from(updated).min(now);
    let mut estimates: Vec<_> = rewards
        .iter()
        .map(|reward| {
            let time = reward.estimated_at(observed)?;
            Some(if window.end.is_some_and(|end| time >= end) {
                Estimate::TooLate(time)
            } else if time <= now {
                // Do not infer a claim or 100% completion from a local clock.
                Estimate::AwaitingUpdate
            } else {
                Estimate::At { time, last: false }
            })
        })
        .collect();
    if estimates.iter().all(Option::is_none) {
        return vec![];
    }
    if window.end.is_some()
        && let Some((_, last)) = estimates
            .iter_mut()
            .flatten()
            .filter_map(|estimate| match estimate {
                Estimate::At { time, last } => Some((*time, last)),
                _ => None,
            })
            .max_by_key(|(time, _)| *time)
    {
        *last = true;
    }
    estimates
}

fn clock(at: DateTime<Local>, now: DateTime<Local>) -> String {
    let format = if at.date_naive() == now.date_naive() {
        "%H:%M"
    } else {
        "%d.%m %H:%M"
    };
    at.format(format).to_string()
}

impl Estimate {
    pub(super) fn show(self, ui: &mut Ui, rect: Rect, id: Id) {
        let now = Local::now();
        let (icon, color, label, hint) = match self {
            Self::At { time, last } => {
                let time = time.with_timezone(&Local);
                let clock = clock(time, now);
                let (color, label, note) = if last {
                    (
                        GREEN,
                        format!("Успеете · {clock}"),
                        " Это последняя награда, на которую хватит времени.",
                    )
                } else {
                    (MUTED, format!("≈ {clock}"), "")
                };
                let hint = format!(
                    "Прогноз на {} при непрерывном фарме и своевременном сборе наград.{note}",
                    moment(time, now)
                );
                (Icon::Clock, color, label, hint)
            }
            Self::TooLate(time) => (
                Icon::Alert,
                CORAL,
                "Не хватит времени".to_owned(),
                format!(
                    "Прогноз на {}. К этому моменту Twitch уже перестанет засчитывать просмотр.",
                    moment(time.with_timezone(&Local), now)
                ),
            ),
            Self::AwaitingUpdate => (
                Icon::Clock,
                MUTED,
                "Ждём Twitch".to_owned(),
                "Расчётное время прошло. Прогресс уточнится при следующей проверке.".into(),
            ),
        };
        let label = line(ui, &label, heading_font(11.5), color, rect.width());
        let mut left = rect.left_center() + vec2(0., 1.);
        if label.size().x + 17. <= rect.width() {
            icon.paint(ui.painter(), left + vec2(6., 0.), 12., color);
            left.x += 17.;
        }
        ui.painter()
            .galley(left - vec2(0., label.size().y / 2.), label, color);
        ui.interact(rect, id, Sense::hover()).on_hover_text(hint);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        campaign::Window,
        gui::{
            Thumbnails,
            probe::{Probe, labels},
            rewards,
        },
    };
    use chrono::TimeDelta;
    use eframe::egui::{CentralPanel, Frame};

    fn active(now: DateTime<Utc>) -> Snapshot {
        Snapshot {
            running: true,
            channel: Some("example".into()),
            updated: Some(now.into()),
            ..Default::default()
        }
    }

    fn reward(required: u64, end: Option<DateTime<Utc>>) -> Reward {
        Reward {
            name: "Drop".into(),
            current: 55,
            required,
            window: Window {
                end,
                ..Default::default()
            },
            ..Default::default()
        }
    }

    #[test]
    fn last_reachable_drop_is_by_time_not_display_order_and_end_is_exclusive() {
        let now = Utc::now();
        let at = |n| now + TimeDelta::minutes(n);
        let end = at(125);
        let rewards = [120, 60, 180].map(|n| reward(n, Some(end)));
        let state = active(now);
        let expected = [
            Some(Estimate::At {
                time: at(65),
                last: true,
            }),
            Some(Estimate::At {
                time: at(5),
                last: false,
            }),
            Some(Estimate::TooLate(end)),
        ];
        assert_eq!(for_group(&state, &rewards, Period::Current, now), expected);
        assert_eq!(
            for_group(&state, &rewards, Period::Current, at(1)),
            expected
        );
        assert!(for_group(&state, &rewards, Period::Current, end).is_empty());
        let future = [reward(180, Some(end + TimeDelta::seconds(1)))];
        assert_eq!(
            for_group(&state, &future, Period::Current, now),
            [Some(Estimate::At {
                time: end,
                last: true
            })]
        );
    }

    #[test]
    fn no_deadline_means_time_only_and_no_credit_is_guessed() {
        let now = Utc::now();
        let mut state = active(now);
        let rewards = [
            reward(60, None),
            Reward {
                claimed: true,
                ..reward(120, None)
            },
            Reward {
                claim_id: Some("id".into()),
                ..reward(180, None)
            },
            reward(55, None),
            reward(u64::MAX, None),
        ];
        let eta = now + TimeDelta::minutes(5);
        let forecast = |state: &Snapshot, period, at| for_group(state, &rewards, period, at);
        assert_eq!(
            forecast(&state, Period::Current, now),
            [
                Some(Estimate::At {
                    time: eta,
                    last: false
                }),
                None,
                None,
                None,
                None
            ]
        );
        assert_eq!(
            forecast(&state, Period::Current, eta)[0],
            Some(Estimate::AwaitingUpdate)
        );
        for period in [Period::Past, Period::Upcoming, Period::Received] {
            assert!(forecast(&state, period, now).is_empty());
        }
        let hidden = |state: &Snapshot| forecast(state, Period::Current, now).is_empty();
        state.running = false;
        assert!(hidden(&state));
        state.running = true;
        state.stalled = true;
        assert!(hidden(&state));
        state.stalled = false;
        state.error = Some("offline".into());
        assert!(hidden(&state));
        state.error = None;
        state.channel = None;
        assert!(hidden(&state));
    }

    #[test]
    fn forecast_labels_fit_a_three_column_grid_and_mark_each_campaign_separately() {
        let now = Utc::now();
        let mut state = active(now);
        let end = now + TimeDelta::minutes(90);
        state.rewards = vec![
            reward(60, Some(end)),
            reward(120, Some(end)),
            reward(180, Some(end)),
            reward(1495, Some(now + TimeDelta::minutes(1500))),
        ];
        let output = Probe::new(460., 690.).frame(vec![], |ctx| {
            CentralPanel::default().frame(Frame::NONE).show(ctx, |ui| {
                assert!(rewards::show(ui, &state, &mut Thumbnails::default()).is_none());
                assert!(ui.min_rect().width() <= 461.);
            });
        });
        let visible = |name: &str| {
            let found = labels(&output, name);
            assert_eq!(found.len(), 1, "{name}");
            found[0]
        };
        let caption = |n| {
            format!(
                "Успеете · {}",
                clock(
                    (now + TimeDelta::minutes(n)).with_timezone(&Local),
                    now.with_timezone(&Local)
                )
            )
        };
        let first = visible(&caption(65));
        let next = visible(&caption(1440));
        assert!(first.right() < visible("Не хватит времени").left());
        assert!(next.top() > first.bottom());
    }
}
