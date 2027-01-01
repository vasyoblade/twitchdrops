//! The system indicator follows the worker, even when the window is minimized.
use std::{
    cell::RefCell,
    sync::{Arc, Mutex, atomic::AtomicBool},
};

use super::{
    Engine, Snapshot, rewards,
    session::{minutes, nearest},
};

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
use macos::Indicator;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
use windows::Indicator;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stage {
    Watching(u64),
    Ready,
    Waiting,
    Error,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Item {
    stage: Stage,
    summary: String,
    context: String,
}

impl Item {
    fn tooltip(&self) -> String {
        format!("Drops · {}\n{}", self.summary, self.context)
    }

    fn from_snapshot(state: &Snapshot) -> Option<Self> {
        if !state.running || state.account.is_none() {
            return None;
        }
        let ready = state.rewards.iter().filter(|r| r.ready()).count();
        let (stage, mut text) = if state.error.is_some() {
            (Stage::Error, "Повторное подключение к Twitch".into())
        } else if state.stalled && state.channel.is_some() {
            (Stage::Error, "Прогресс не меняется уже 5 минут".into())
        } else if let Some(reward) = nearest(&state.rewards) {
            let left = reward.required - reward.current;
            let stage = if state.channel.is_some() {
                Stage::Watching(left)
            } else {
                Stage::Waiting
            };
            let text = format!(
                "{} до «{}» · {}",
                minutes(left),
                reward.name,
                rewards::percent(reward)
            );
            (stage, text)
        } else if ready > 0 {
            (Stage::Ready, format!("Готово к получению — {ready}"))
        } else {
            (Stage::Waiting, state.status.clone())
        };
        if ready > 0 && stage != Stage::Ready {
            text.push_str(&format!(" · Готово {ready}"));
        }
        let mut context = state.category.clone();
        if let Some(channel) = &state.channel {
            context.push_str(" · ");
            context.push_str(channel);
        } else if stage == Stage::Waiting && !state.status.is_empty() && state.status != text {
            context.push_str(" · ");
            context.push_str(&state.status);
        }
        Some(Self {
            stage,
            summary: text,
            context,
        })
    }
}

type Latest = Arc<Mutex<Option<Item>>>;

struct Display {
    native: Indicator,
    latest: Latest,
}

// AppKit objects and the tray window stay on the application's event thread.
thread_local! {
    static DISPLAY: RefCell<Option<Display>> = const { RefCell::new(None) };
}

fn refresh() {
    DISPLAY.with(|slot| {
        if let Ok(mut slot) = slot.try_borrow_mut()
            && let Some(display) = slot.as_mut()
        {
            let item = display.latest.lock().unwrap().clone();
            display.native.update(item.as_ref());
        }
    });
}

pub(super) struct Registration;

pub(super) fn attach(
    cc: &eframe::CreationContext<'_>,
    engine: &Engine,
    notifications_enabled: Arc<AtomicBool>,
) -> Registration {
    let on_notification = super::notifications::observer(cc, notifications_enabled);
    let native = Indicator::new(cc);
    #[cfg(windows)]
    let notify = native.notifier();
    #[cfg(target_os = "macos")]
    let notify = || dispatch2::DispatchQueue::main().exec_async(refresh);
    let latest = Latest::default();
    DISPLAY.set(Some(Display {
        native,
        latest: latest.clone(),
    }));
    engine.on_snapshot(move |state| {
        let item = Item::from_snapshot(state);
        let mut previous = latest.lock().unwrap();
        if *previous != item {
            *previous = item;
            drop(previous);
            notify();
        }
        on_notification(state);
    });
    Registration
}

impl Drop for Registration {
    fn drop(&mut self) {
        DISPLAY.take();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::Reward;

    fn session() -> Snapshot {
        Snapshot {
            account: Some("account".into()),
            running: true,
            channel: Some("streamer".into()),
            category: "Rust".into(),
            rewards: vec![Reward {
                name: "Crate".into(),
                current: 45,
                required: 60,
                ..Default::default()
            }],
            ..Default::default()
        }
    }

    #[test]
    fn shows_the_next_drop_even_when_another_one_is_ready() {
        let mut s = session();
        s.rewards.insert(
            0,
            Reward {
                claim_id: Some("ready".into()),
                ..Default::default()
            },
        );
        let item = Item::from_snapshot(&s).unwrap();
        assert_eq!(item.stage, Stage::Watching(15));
        let tip = item.tooltip();
        assert!(tip.contains("15 мин до «Crate» · 75%"));
        assert!(tip.contains("Готово 1"));
        assert!(tip.contains("Rust · streamer"));
        s.rewards[1].current = 60;
        assert_eq!(Item::from_snapshot(&s).unwrap().stage, Stage::Ready);
        s.rewards[0].claimed = true;
        // Reaching 100% alone does not make a drop claimable.
        assert_eq!(Item::from_snapshot(&s).unwrap().stage, Stage::Waiting);
    }

    #[test]
    fn stalled_stream_replaces_the_timer_until_progress_returns() {
        let mut s = session();
        s.stalled = true;
        let item = Item::from_snapshot(&s).unwrap();
        assert_eq!(item.stage, Stage::Error);
        assert!(item.tooltip().contains("Прогресс не меняется"));
        s.stalled = false;
        assert_eq!(Item::from_snapshot(&s).unwrap().stage, Stage::Watching(15));
    }

    #[test]
    fn a_disconnection_or_stopped_session_never_shows_a_stale_timer() {
        let mut s = session();
        s.channel = None;
        s.status = "Ищу подходящий канал…".into();
        let item = Item::from_snapshot(&s).unwrap();
        assert_eq!(item.stage, Stage::Waiting);
        assert!(item.tooltip().contains(&s.status));
        s.error = Some("offline".into());
        assert_eq!(Item::from_snapshot(&s).unwrap().stage, Stage::Error);
        s.running = false;
        assert!(Item::from_snapshot(&s).is_none());
        s.running = true;
        s.account = None;
        assert!(Item::from_snapshot(&s).is_none());
    }
}
