//! Follow inventory transitions even while egui isn't painting the window.
use crate::{campaign::Window, engine::Snapshot};
use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

#[derive(Default)]
pub(super) struct Preferences {
    pub enabled: Arc<AtomicBool>,
    denied: Arc<AtomicBool>,
}

impl Preferences {
    pub fn is_enabled(&self) -> bool {
        self.enabled.load(Ordering::Relaxed)
    }

    pub fn denied(&self) -> bool {
        self.is_enabled() && self.denied.load(Ordering::Relaxed)
    }

    pub fn set(&self, enabled: bool) {
        self.enabled.store(enabled, Ordering::Relaxed);
        #[cfg(target_os = "macos")]
        if enabled && !cfg!(test) && bundled() {
            use objc2_user_notifications::{UNAuthorizationOptions, UNUserNotificationCenter};
            let denied = self.denied.clone();
            let callback = block2::RcBlock::new(
                move |granted: objc2::runtime::Bool, _error: *mut objc2_foundation::NSError| {
                    denied.store(!granted.as_bool(), Ordering::Relaxed);
                },
            );
            UNUserNotificationCenter::currentNotificationCenter()
                .requestAuthorizationWithOptions_completionHandler(
                    UNAuthorizationOptions::Alert,
                    &callback,
                );
        }
    }
}

// A successful claim can be followed by a stale inventory. Never move an
// individual reward backwards or announce it again when it enters the archive.
#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum Stage {
    Pending,
    Ready,
    Claimed,
}

#[derive(Default)]
struct Tracker {
    session: Option<(String, String)>,
    progress: HashMap<(Window, String), Stage>,
    active: HashSet<Window>,
    complete: HashSet<Window>,
    last_error: Option<Instant>,
    error_active: bool,
}

impl Tracker {
    fn update(&mut self, state: &Snapshot, now: Instant) -> Option<String> {
        let Some(account) = state.account.as_ref().filter(|_| state.running) else {
            let lost = self.session.is_some() && state.error.is_some();
            *self = Self::default();
            return lost.then(|| "Сессия остановлена. Проверьте вход в Twitch.".into());
        };
        if !self
            .session
            .as_ref()
            .is_some_and(|(user, slug)| user == account && slug == &state.slug)
        {
            *self = Self {
                session: Some((account.clone(), state.slug.clone())),
                ..Default::default()
            };
        }
        let mut ready = Vec::new();
        let mut claimed = Vec::new();
        let mut lines = Vec::new();
        let past = state.past_days().flat_map(|day| &day.rewards);
        for r in state.rewards.iter().chain(past) {
            let stage = if r.claimed {
                Stage::Claimed
            } else if r.ready() {
                Stage::Ready
            } else {
                Stage::Pending
            };
            let key = (r.window.clone(), r.drop_id.clone());
            let previous = self.progress.get(&key);
            if previous.is_some_and(|old| old >= &stage) {
                continue;
            }
            // First sightings are a baseline, except a claim acknowledged by
            // our worker on its very first inventory check.
            if previous.is_some() || (r.claimed && r.claim_id.is_some()) {
                if r.claimed {
                    claimed.push(r);
                } else if r.ready() {
                    ready.push(r);
                }
            }
            self.progress.insert(key, stage);
        }
        for (label, rewards) in [("Можно забрать", ready), ("Получено", claimed)]
        {
            match rewards.as_slice() {
                [] => {}
                [r] => lines.push(format!("{label} «{}»", r.name)),
                many => lines.push(format!("{label} наград — {}", many.len())),
            }
        }
        for group in state.rewards.chunk_by(|a, b| a.window == b.window) {
            let first = &group[0];
            let new = self.active.insert(first.window.clone());
            if group.iter().all(|r| r.claimed)
                && self.complete.insert(first.window.clone())
                && (!new || group.iter().any(|r| r.claim_id.is_some()))
            {
                lines.push(format!(
                    "Все награды кампании «{}» получены",
                    first.campaign
                ));
            }
        }
        for day in state.past_days() {
            if self.active.remove(&day.window) && self.complete.insert(day.window.clone()) {
                lines.push(format!("Кампания «{}» завершена", day.campaign));
            }
        }
        // The worker clears error during retries. Limit repeated alerts during
        // an outage and never copy raw errors (which can include URLs) to the lock screen.
        let error = state.error.is_some() || state.claim_error.is_some();
        if error
            && !self.error_active
            && self
                .last_error
                .is_none_or(|at| now.duration_since(at) >= Duration::from_secs(600))
        {
            self.last_error = Some(now);
            lines.push(if state.claim_error.is_some() {
                "Не удалось забрать награду. Проверьте инвентарь.".into()
            } else {
                "Ошибка фарма. Drops повторит подключение к Twitch.".into()
            });
        }
        self.error_active = error;
        (!lines.is_empty()).then(|| lines.join("\n"))
    }
}

// Called under the engine lock. Send only short messages to the OS and
// never wait for permission or for the system notification service here.
pub(super) fn observer(
    _cc: &eframe::CreationContext<'_>,
    enabled: Arc<AtomicBool>,
) -> impl Fn(&Snapshot) + Send + 'static + use<> {
    let tracker = RefCell::new(Tracker::default());
    #[cfg(windows)]
    let hwnd = super::window::native(_cc).unwrap_or_default() as usize;
    move |state| {
        let Some(body) = tracker.borrow_mut().update(state, Instant::now()) else {
            return;
        };
        if !enabled.load(Ordering::Relaxed) {
            return;
        }
        let title = format!("Drops · {}", state.category);
        let enabled = enabled.clone();
        let _ = std::thread::Builder::new()
            .name("drops-notification".into())
            .spawn(move || {
                if enabled.load(Ordering::Relaxed) {
                    #[cfg(target_os = "macos")]
                    send(&title, &body);
                    #[cfg(windows)]
                    send(hwnd, &title, &body);
                }
            });
    }
}

#[cfg(target_os = "macos")]
fn bundled() -> bool {
    std::env::current_exe().is_ok_and(|exe| {
        exe.ends_with("Contents/MacOS/drops")
            && exe
                .ancestors()
                .nth(3)
                .and_then(|app| app.extension())
                .is_some_and(|ext| ext.eq_ignore_ascii_case("app"))
    })
}

#[cfg(target_os = "macos")]
fn send(title: &str, body: &str) {
    use objc2_foundation::NSString;
    use objc2_user_notifications::{
        UNMutableNotificationContent, UNNotificationRequest, UNUserNotificationCenter,
    };
    if !bundled() {
        // UNUserNotificationCenter raises an exception without an application
        // bundle (e.g. cargo run). No Twitch text is ever part of the script.
        let _ = std::process::Command::new("/usr/bin/osascript")
            .args(["-e", "on run argv\ndisplay notification (item 2 of argv) with title (item 1 of argv)\nend run", title, body])
            .output();
        return;
    }
    objc2::rc::autoreleasepool(|_| {
        let content = UNMutableNotificationContent::new();
        content.setTitle(&NSString::from_str(title));
        content.setBody(&NSString::from_str(body));
        let id = NSString::from_str(&format!("drops-{}", chrono::Utc::now().timestamp_micros()));
        let request =
            UNNotificationRequest::requestWithIdentifier_content_trigger(&id, &content, None);
        UNUserNotificationCenter::currentNotificationCenter()
            .addNotificationRequest_withCompletionHandler(&request, None);
    });
}

#[cfg(windows)]
fn send(hwnd: usize, title: &str, body: &str) {
    use windows_sys::Win32::UI::Shell::{
        NIF_INFO, NIIF_INFO, NIM_MODIFY, NOTIFYICONDATAW, Shell_NotifyIconW,
    };
    if hwnd == 0 {
        return;
    }
    let data = NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd as _,
        uID: 1,
        uFlags: NIF_INFO,
        dwInfoFlags: NIIF_INFO,
        szInfoTitle: wide(title),
        szInfo: wide(body),
        ..Default::default()
    };
    // SAFETY: the same HWND/ID as the session's tray icon. Shell copies the
    // fixed-size buffers during the call and fails if the icon is gone.
    unsafe {
        Shell_NotifyIconW(NIM_MODIFY, &data);
    }
}

#[cfg(any(windows, test))]
fn wide<const N: usize>(value: &str) -> [u16; N] {
    let mut buffer = [0; N];
    let mut pos = 0;
    for ch in value.chars() {
        if pos + ch.len_utf16() >= N {
            break;
        }
        pos += ch.encode_utf16(&mut buffer[pos..]).len();
    }
    buffer
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        campaign::{Day, Period},
        engine::Reward,
    };

    fn watching() -> Snapshot {
        Snapshot {
            account: Some("viewer".into()),
            running: true,
            slug: "rust".into(),
            rewards: vec![Reward {
                drop_id: "one".into(),
                name: "Box".into(),
                campaign: "Event".into(),
                required: 60,
                ..Default::default()
            }],
            ..Default::default()
        }
    }

    #[test]
    fn only_alerts_on_confirmed_transitions_even_if_inventory_rolls_back() {
        let mut tracker = Tracker::default();
        let now = Instant::now();
        let mut s = watching();
        assert!(tracker.update(&s, now).is_none());
        s.rewards[0].current = 60;
        assert!(tracker.update(&s, now).is_none());
        s.rewards[0].claim_id = Some("earned".into());
        assert!(
            tracker
                .update(&s, now)
                .unwrap()
                .contains("Можно забрать «Box»")
        );
        assert!(tracker.update(&s, now).is_none());
        s.rewards[0].claimed = true;
        let alert = tracker.update(&s, now).unwrap();
        assert!(alert.contains("Получено «Box»"));
        assert!(alert.contains("Все награды кампании"));
        s.rewards[0].claimed = false;
        assert!(tracker.update(&s, now).is_none());
        s.rewards[0].claimed = true;
        assert!(tracker.update(&s, now).is_none());
    }

    #[test]
    fn old_receipts_are_silent_but_a_fresh_auto_claim_is_announced() {
        let mut tracker = Tracker::default();
        let now = Instant::now();
        let mut s = watching();
        s.rewards[0].claimed = true;
        assert!(tracker.update(&s, now).is_none());
        s.rewards[0].window.campaign_id = "tomorrow".into();
        s.rewards[0].claim_id = Some("new".into());
        assert!(tracker.update(&s, now).unwrap().contains("Получено"));
    }

    #[test]
    fn reports_a_campaign_ending_only_once_and_ignores_older_days() {
        let now = Instant::now();
        let mut tracker = Tracker::default();
        let mut state = watching();
        assert!(tracker.update(&state, now).is_none());
        state.other_days = Arc::new([Day {
            campaign: "Event".into(),
            window: Window::default(),
            period: Period::Past,
            rewards: std::mem::take(&mut state.rewards),
        }]);
        assert!(tracker.update(&state, now).unwrap().contains("завершена"));
        assert!(tracker.update(&state, now).is_none());
        assert!(Tracker::default().update(&state, now).is_none());
    }

    #[test]
    fn suppresses_retry_spam_and_never_echoes_raw_errors() {
        let mut tracker = Tracker::default();
        let mut s = watching();
        let now = Instant::now();
        s.error = Some("sensitive".into());
        assert!(!tracker.update(&s, now).unwrap().contains("sensitive"));
        assert!(tracker.update(&s, now + Duration::from_secs(900)).is_none());
        s.error = None;
        assert!(tracker.update(&s, now + Duration::from_secs(901)).is_none());
        s.error = Some("again".into());
        assert!(tracker.update(&s, now + Duration::from_secs(902)).is_some());
        s.running = false;
        assert!(tracker.update(&s, now + Duration::from_secs(902)).is_some());
        assert!(tracker.update(&s, now + Duration::from_secs(902)).is_none());
    }

    #[test]
    fn leaves_space_for_nul_and_whole_surrogate_pairs() {
        assert_eq!(wide::<4>("а🎁")[3], 0);
        assert_eq!(wide::<4>("аб🎁"), [1072, 1073, 0, 0]);
    }
}
