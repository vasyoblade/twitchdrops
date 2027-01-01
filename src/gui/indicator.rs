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
    Idle,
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
    ctx: eframe::egui::Context,
    hidden: bool,
    quitting: bool,
}

// AppKit objects and the tray window stay on the application's event thread.
thread_local! {
    static DISPLAY: RefCell<Option<Display>> = const { RefCell::new(None) };
}

impl Display {
    fn refresh(&mut self) -> bool {
        let current = self.latest.lock().unwrap().clone();
        let item = current.or_else(|| {
            self.hidden.then(|| Item {
                stage: Stage::Idle,
                summary: "Нет активной сессии".into(),
                context: "Drops".into(),
            })
        });
        self.native.update(item.as_ref())
    }
}

// AppKit and Explorer can call back into us while changing menu contents.
// Use a short, non-recursive borrow, never a reference to the eframe app.
fn with_display<R>(f: impl FnOnce(&mut Display) -> R) -> Option<R> {
    DISPLAY.with(|slot| slot.try_borrow_mut().ok()?.as_mut().map(f))
}

fn refresh() {
    with_display(|display| {
        if !display.refresh() && display.hidden {
            // The shell may have been restarted. Never leave the user with
            // a hidden window and no way to reach it.
            display.hidden = false;
            display
                .ctx
                .send_viewport_cmd(eframe::egui::ViewportCommand::Visible(true));
        }
    });
}

fn reopened(quit: bool) {
    with_display(|display| {
        display.hidden = false;
        display.quitting |= quit;
        if quit {
            display
                .ctx
                .send_viewport_cmd(eframe::egui::ViewportCommand::Close);
        }
        display.ctx.request_repaint();
    });
    refresh();
}

fn should_hide(closing: bool, to_tray: bool, background: bool, exiting: bool) -> bool {
    !exiting && if closing { to_tray } else { background }
}

/// Cancel a real close request only after a working system icon exists.
/// Autostart is a one-shot request and does not change the user's close policy.
pub(super) fn handle_window(
    ctx: &eframe::egui::Context,
    to_tray: bool,
    background: bool,
    restarting: bool,
) {
    use eframe::egui::ViewportCommand;
    let closing = ctx.input(|i| i.viewport().close_requested());
    if !closing && !background {
        return;
    }
    with_display(|display| {
        if !should_hide(closing, to_tray, background, restarting || display.quitting) {
            return;
        }
        display.hidden = true;
        if !display.refresh() {
            display.hidden = false;
            return;
        }
        if closing {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
        }
        ctx.send_viewport_cmd(ViewportCommand::Visible(false));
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
        ctx: cc.egui_ctx.clone(),
        hidden: false,
        quitting: false,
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

    #[test]
    fn background_start_is_independent_of_close_and_never_blocks_exit() {
        assert!(should_hide(false, false, true, false));
        assert!(should_hide(true, true, false, false));
        assert!(!should_hide(true, false, true, false));
        assert!(!should_hide(false, true, false, false));
        assert!(!should_hide(true, true, false, true));
        assert!(!should_hide(false, true, true, true));
    }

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
