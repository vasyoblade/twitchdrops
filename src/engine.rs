use std::time::SystemTime;

#[derive(Clone, Default, Debug, PartialEq, Eq)]
pub struct Reward {
    pub drop_id: String,
    pub name: String,
    pub campaign: String,
    pub window: campaign::Window,
    pub image_urls: Vec<String>,
    pub current: u64,
    pub required: u64,
    pub unlock: campaign::Unlock,
    pub claimed: bool,
    pub claim_id: Option<String>,
    pub needs_instance: bool,
}

impl Reward {
    pub fn ready(&self) -> bool {
        !self.claimed && self.claim_id.is_some()
    }

    // A new CDN address is not evidence that Twitch credited another minute.
    fn progress(&self) -> (&campaign::Window, &str, u64, u64, bool, bool) {
        (
            &self.window,
            &self.drop_id,
            self.current,
            self.required,
            self.claimed,
            self.ready(),
        )
    }
}

#[derive(Clone, Default, Debug)]
pub struct Snapshot {
    pub account: Option<String>,
    pub games: Option<std::result::Result<Arc<[twitch::DropGame]>, String>>,
    pub game_rewards: Arc<HashMap<String, Vec<Reward>>>,
    pub games_limited: bool,
    // A saved sign-in that Twitch hasn't confirmed, for example while offline.
    pub can_restore: bool,
    pub device_code: Option<String>,
    pub busy: bool,
    pub running: bool,
    pub stalled: bool,
    #[cfg(target_os = "macos")]
    pub sleep: crate::power::Status,
    // Identifies the game of these rewards even before Twitch returns its name.
    pub slug: String,
    pub category: String,
    pub channel: Option<String>,
    pub avatar_url: Option<String>,
    /// Suggestions only. Always recheck live status and offers before watching.
    pub channel_list: Option<std::result::Result<Arc<[Channel]>, String>>,
    pub channel_list_updated: Option<Instant>,
    pub viewers: u64,
    pub status: String,
    pub error: Option<String>,
    pub updated: Option<SystemTime>,
    pub next_check: Option<SystemTime>,
    pub bytes: u64,
    pub rewards: Vec<Reward>,
    // Past rewards can be claimed manually, but never drive channel selection.
    pub other_days: Arc<[campaign::Day]>,
    pub loading_day: Option<String>,
    pub limited_catalogue: bool,
    pub claiming: bool,
    pub claim_error: Option<String>,
    pub claim_notice: Option<(Instant, String)>,
}

impl Snapshot {
    fn update_game_rewards(&mut self, data: &serde_json::Value, now: SystemTime) {
        let mut next = campaign::inventory_progress(data, now.into());
        // A fresh inventory can still contain an instance we just claimed.
        for (slug, rewards) in &mut next {
            if let Some(old) = self.game_rewards.get(slug) {
                for reward in rewards.iter_mut().filter(|r| r.ready()) {
                    if old
                        .iter()
                        .any(|r| r.claimed && r.claim_id == reward.claim_id)
                    {
                        reward.claimed = true;
                    }
                }
            }
        }
        self.game_rewards = Arc::new(next);
    }

    fn remember_progress(&mut self) {
        if !self.slug.is_empty() && !self.rewards.is_empty() {
            Arc::make_mut(&mut self.game_rewards).insert(self.slug.clone(), self.rewards.clone());
        }
    }

    fn until_check(&self) -> Duration {
        self.next_check
            .and_then(|at| at.duration_since(SystemTime::now()).ok())
            .unwrap_or_default()
    }

    fn next_start(&self, now: SystemTime) -> Option<chrono::DateTime<chrono::Utc>> {
        self.other_days
            .iter()
            .filter(|day| day.period == Period::Upcoming)
            .filter_map(|day| day.window.start)
            .filter(|start| SystemTime::from(*start) > now)
            .min()
    }

    fn complete(&self) -> bool {
        !self.rewards.is_empty() && self.rewards.iter().all(|r| r.claimed)
    }

    pub fn past_days(&self) -> impl Iterator<Item = &campaign::Day> {
        self.other_days
            .iter()
            .filter(|day| day.period == Period::Past)
    }

    pub fn can_claim_all_days(&self) -> bool {
        self.ready_ids().next().is_some()
            || self
                .past_days()
                .any(|day| day.period.needs_preview(&day.rewards))
    }

    pub fn ready_ids(&self) -> impl Iterator<Item = &str> {
        self.rewards
            .iter()
            .chain(self.past_days().flat_map(|day| &day.rewards))
            .filter(|reward| reward.ready())
            .filter_map(|reward| reward.claim_id.as_deref())
    }

    fn fill_preview(&mut self, id: &str, detail: &serde_json::Value) {
        for day in Arc::make_mut(&mut self.other_days)
            .iter_mut()
            .filter(|day| day.window.campaign_id == id)
        {
            day.fill_preview(detail);
        }
    }

    // A collapsed day may have only a date, or earned drops with missing IDs.
    // Several days can share a campaign. Fetch its details once per click.
    fn load_past_days(
        &mut self,
        cancel: &AtomicBool,
        mut fetch: impl FnMut(&str) -> Result<serde_json::Value>,
    ) -> usize {
        let mut seen = HashSet::new();
        let pending: Vec<_> = self
            .past_days()
            .filter(|day| day.period.needs_preview(&day.rewards))
            .map(|day| day.window.campaign_id.as_str())
            .filter(|id| seen.insert(*id))
            .map(str::to_owned)
            .collect();
        let mut failed = 0;
        for id in pending {
            if cancel.load(Ordering::Acquire) {
                break;
            }
            match fetch(&id) {
                Ok(detail) => self.fill_preview(&id, &detail),
                Err(_) => failed += 1,
            }
        }
        failed
    }

    fn claim_all_days(
        &mut self,
        failed_previews: usize,
        cancel: &AtomicBool,
        mut claim: impl FnMut(&str) -> Result<()>,
    ) -> Result<()> {
        let ids: Vec<_> = self.ready_ids().map(str::to_owned).collect();
        let mut received = 0;
        let result = self.claim_selected(&ids, cancel, |id| {
            claim(id)?;
            received += 1;
            Ok(())
        });
        if !cancel.load(Ordering::Acquire) {
            let message = if received == 0 && failed_previews == 0 && result.is_ok() {
                "Доступных наград нет.".to_owned()
            } else {
                format!("Twitch подтвердил получение наград — {received}")
            };
            self.claim_notice = Some((Instant::now(), message));
        }
        if failed_previews > 0 {
            let message = format!(
                "Не удалось проверить кампании Twitch ({failed_previews}). Повторите сбор."
            );
            return Err(match result {
                Ok(()) => anyhow::anyhow!(message),
                Err(error) => error.context(message),
            });
        }
        result
    }

    fn claim_selected(
        &mut self,
        ids: &[String],
        cancel: &AtomicBool,
        claim: impl FnMut(&str) -> Result<()>,
    ) -> Result<()> {
        let past = Arc::make_mut(&mut self.other_days)
            .iter_mut()
            .filter(|day| day.period == Period::Past)
            .flat_map(|day| &mut day.rewards);
        let result = claim_rewards(self.rewards.iter_mut().chain(past), ids, cancel, claim);
        self.remember_progress();
        result
    }

    // Twitch may return a stale inventory or cached past day immediately after
    // a successful claim. Only carry acknowledgements across identical instances.
    fn refresh_rewards(&mut self, mut rewards: Vec<Reward>, mut days: Vec<campaign::Day>) -> bool {
        let confirmed: Vec<_> = self
            .rewards
            .iter()
            .chain(self.other_days.iter().flat_map(|day| &day.rewards))
            .filter(|r| r.claimed && r.claim_id.is_some())
            .collect();
        for reward in rewards.iter_mut().chain(
            days.iter_mut()
                .filter(|day| day.period == Period::Past)
                .flat_map(|day| &mut day.rewards),
        ) {
            if let Some(old) = confirmed.iter().find(|old| {
                old.claim_id == reward.claim_id
                    || (reward.needs_instance
                        && !reward.drop_id.is_empty()
                        && old.drop_id == reward.drop_id
                        && old.window == reward.window)
            }) {
                reward.claimed = true;
                reward.claim_id.clone_from(&old.claim_id);
                reward.needs_instance = false;
            }
        }
        let changed = self
            .rewards
            .iter()
            .map(Reward::progress)
            .ne(rewards.iter().map(Reward::progress));
        self.rewards = rewards;
        self.other_days = days.into();
        if !self.can_claim_all_days() {
            self.claim_error = None;
        }
        changed
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum ChannelChoice {
    #[default]
    Auto,
    Pool(Vec<String>),
    Manual(String),
}

impl ChannelChoice {
    fn allows(&self, login: &str) -> bool {
        match self {
            Self::Auto => true,
            Self::Pool(names) => names.iter().any(|name| name == login),
            Self::Manual(name) => name == login,
        }
    }
}

pub enum Command {
    Login,
    Logout,
    Restore,
    LoadGames,
    Start {
        category: String,
        claim: bool,
    },
    StartWithChannels {
        category: String,
        claim: bool,
        choice: ChannelChoice,
    },
    SetChannels {
        slug: String,
        choice: ChannelChoice,
    },
    NextChannel {
        slug: String,
        current: String,
    },
    LoadChannels(String),
    AutoClaim(bool),
    Refresh,
    Preview(String),
    Claim(Vec<String>),
    ClaimAllDays,
    Stop,
}

impl Command {
    fn is_claim(&self) -> bool {
        matches!(self, Self::Claim(_) | Self::ClaimAllDays)
    }

    // These leave the current session and channel in place.
    fn keeps_session(&self) -> bool {
        self.is_claim()
            || matches!(
                self,
                Self::AutoClaim(_)
                    | Self::Refresh
                    | Self::Preview(_)
                    | Self::LoadGames
                    | Self::SetChannels { .. }
                    | Self::NextChannel { .. }
                    | Self::LoadChannels(_)
            )
    }
}

use std::{
    collections::{HashMap, HashSet},
    fs::File,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, RecvTimeoutError, Sender},
    },
    time::{Duration, Instant},
};

use crate::{
    api::{Api, Challenge},
    campaign::{self, Campaign, Period},
    playlist::Playlist,
    twitch::{self, Channel},
};
use anyhow::{Result, ensure};

type Observer = Box<dyn Fn(&Snapshot) + Send>;

#[derive(Default)]
struct Session {
    snapshot: Snapshot,
    observer: Option<Observer>,
    #[cfg(target_os = "macos")]
    keep_awake: bool,
    #[cfg(target_os = "macos")]
    power: crate::power::Power,
}

impl Session {
    fn notify(&self) {
        if let Some(observer) = &self.observer {
            observer(&self.snapshot);
        }
    }
}

type Shared = Arc<Mutex<Session>>;

pub struct Engine {
    state: Shared,
    tx: Sender<Command>,
    cancel: Arc<AtomicBool>,
    claiming: Arc<AtomicBool>,
}

impl Engine {
    pub fn new(api: Api, lock: File) -> Result<Self> {
        let state = Arc::new(Mutex::new(Session {
            snapshot: Snapshot {
                busy: true,
                status: CHECKING.into(),
                ..Default::default()
            },
            ..Default::default()
        }));
        let (tx, rx) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let claiming = Arc::new(AtomicBool::new(false));
        let claim_pending = claiming.clone();
        let worker_state = state.clone();
        let interrupted = cancel.clone();
        std::thread::Builder::new()
            .name("drops-network".into())
            .spawn(move || {
                let _guard = lock;
                worker(api, rx, worker_state, &interrupted, &claim_pending);
            })?;
        Ok(Self {
            state,
            tx,
            cancel,
            claiming,
        })
    }

    /// Runs under the session lock. Only queue updates here, never wait for the UI.
    #[cfg(any(target_os = "macos", windows))]
    pub fn on_snapshot(&self, observer: impl Fn(&Snapshot) + Send + 'static) {
        let mut session = self.state.lock().unwrap();
        session.observer = Some(Box::new(observer));
        session.notify();
    }

    pub fn snapshot(&self) -> Snapshot {
        let pending = self.claiming.load(Ordering::Acquire);
        let session = self.state.lock().unwrap();
        let mut state = session.snapshot.clone();
        #[cfg(target_os = "macos")]
        {
            state.sleep = session.power.status();
        }
        state.claiming = pending;
        state
    }

    #[cfg(target_os = "macos")]
    pub fn keep_awake(&self, enabled: bool) {
        let mut session = self.state.lock().unwrap();
        session.keep_awake = enabled;
        let running = session.snapshot.running && !self.cancel.load(Ordering::Acquire);
        session.power.set_enabled(enabled && running);
    }

    pub fn send(&self, command: Command) {
        if command.is_claim() && self.claiming.swap(true, Ordering::AcqRel) {
            return;
        }
        if matches!(command, Command::Stop | Command::Logout) {
            self.cancel.store(true, Ordering::Release);
            #[cfg(target_os = "macos")]
            self.keep_awake(false);
        }
        if self.tx.send(command).is_err() {
            self.claiming.store(false, Ordering::Release);
            let mut session = self.state.lock().unwrap();
            #[cfg(target_os = "macos")]
            session.power.set_enabled(false);
            let s = &mut session.snapshot;
            s.running = false;
            s.stalled = false;
            s.next_check = None;
            s.busy = false;
            s.error = Some("Процесс подключения завершился. Перезапустите Drops.".into());
            session.notify();
        }
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
        self.state.lock().unwrap().observer = None;
        #[cfg(target_os = "macos")]
        self.keep_awake(false);
    }
}

enum Mode {
    Idle,
    Login(Challenge, Instant),
    Watch(Box<Job>),
}

impl Mode {
    fn campaign_details(&mut self, api: &mut Api, id: &str) -> Result<serde_json::Value> {
        let detail = api.campaign_details(id)?;
        ensure!(
            detail["timeBasedDrops"].is_array(),
            "Нет списка наград Twitch"
        );
        if let Self::Watch(job) = self
            && let Some(summary) = job.details.iter_mut().find(|s| {
                s["id"] == id
                    && matches!(s["status"].as_str(), Some("UPCOMING" | "EXPIRED" | "ENDED"))
            })
        {
            summary["timeBasedDrops"] = detail["timeBasedDrops"].clone();
        }
        Ok(detail)
    }
}

fn restore(state: &mut Snapshot, api: &mut Api) {
    state.error = api.restore().err().map(|e| format!("{e:#}"));
    state.busy = false;
    state.status = if api.account.is_some() {
        "Выберите игру и начните фарм."
    } else {
        "Войдите в Twitch."
    }
    .into();
}

fn publish(state: &mut Snapshot, shared: &Shared, api: &Api) {
    state.account = api.account.clone();
    state.can_restore = api.account.is_none() && api.has_token();
    state.bytes = api.bytes;
    let mut session = shared.lock().unwrap();
    #[cfg(target_os = "macos")]
    {
        // The worker publishes session transitions even while the window is minimized.
        let enabled = state.running && session.keep_awake;
        session.power.set_enabled(enabled);
    }
    session.snapshot = state.clone();
    session.notify();
}

fn worker(
    mut api: Api,
    rx: Receiver<Command>,
    shared: Shared,
    cancel: &AtomicBool,
    claiming: &AtomicBool,
) {
    let mut state = Snapshot::default();
    let mut mode = Mode::Idle;
    let mut wait = Duration::ZERO;
    restore(&mut state, &mut api);
    publish(&mut state, &shared, &api);
    loop {
        let waiting_since = Instant::now();
        let command = match mode {
            Mode::Idle => match rx.recv() {
                Ok(cmd) => Some(cmd),
                Err(_) => break,
            },
            _ => match rx.recv_timeout(wait) {
                Ok(cmd) => Some(cmd),
                Err(RecvTimeoutError::Timeout) => None,
                Err(_) => break,
            },
        };
        if let Some(cmd) = command {
            if !cmd.keeps_session() {
                cancel.store(false, Ordering::Release);
                mode = Mode::Idle;
                state.busy = false;
                state.running = false;
                state.stalled = false;
                state.next_check = None;
                state.error = None;
                state.device_code = None;
                state.channel = None;
                state.avatar_url = None;
                state.viewers = 0;
            }
            match cmd {
                Command::AutoClaim(claim) => {
                    wait = wait.saturating_sub(waiting_since.elapsed());
                    if let Mode::Watch(job) = &mut mode {
                        job.claim = claim;
                        // Don't leave ready rewards until the next scheduled check.
                        if claim && state.rewards.iter().any(Reward::ready) {
                            wait = job.check_now(&mut state);
                        }
                    }
                }
                Command::Refresh => {
                    wait = wait.saturating_sub(waiting_since.elapsed());
                    if let Mode::Watch(job) = &mut mode {
                        wait = job.check_now(&mut state);
                    }
                }
                Command::SetChannels { slug, choice } => {
                    wait = wait.saturating_sub(waiting_since.elapsed());
                    if let Mode::Watch(job) = &mut mode
                        && job.slug == slug
                        && job.set_channels(choice, &mut state)
                    {
                        wait = Duration::ZERO;
                    }
                }
                Command::NextChannel { slug, current } => {
                    if let Mode::Watch(job) = &mut mode
                        && job.slug == slug
                        && state.channel.as_ref() == Some(&current)
                        && !cancel.load(Ordering::Acquire)
                    {
                        state.status = "Ищу другой эфир…".into();
                        publish(&mut state, &shared, &api);
                        // A failed search must not interrupt a working playlist.
                        state.status = match job.find(&mut api, &mut state, cancel) {
                            Ok(true) => "Канал изменён.".into(),
                            Ok(false) => "Других подходящих эфиров пока нет.".into(),
                            Err(_) => "Сменить канал не удалось. Продолжаю на текущем.".into(),
                        };
                    }
                    wait = wait.saturating_sub(waiting_since.elapsed());
                }
                Command::LoadChannels(slug) => {
                    if let Mode::Watch(job) = &mode
                        && job.slug == slug
                        && !cancel.load(Ordering::Acquire)
                    {
                        state.channel_list = None;
                        publish(&mut state, &shared, &api);
                        state.channel_list =
                            Some(job.directory(&mut api).map_err(|e| e.to_string()));
                        state.channel_list_updated = Some(Instant::now());
                    }
                    wait = wait.saturating_sub(waiting_since.elapsed());
                }
                Command::LoadGames => {
                    state.games = None;
                    state.games_limited = false;
                    publish(&mut state, &shared, &api);
                    state.games = Some(
                        match api.drop_games(!state.running, || cancel.load(Ordering::Acquire)) {
                            Ok(list) => {
                                state.games_limited = list.limited;
                                if let Some(data) = list.inventory {
                                    state.update_game_rewards(&data, SystemTime::now());
                                }
                                Ok(list.games.into())
                            }
                            Err(err) => Err(format!("{err:#}")),
                        },
                    );
                    wait = wait.saturating_sub(waiting_since.elapsed());
                }
                Command::Preview(id) => {
                    wait = wait.saturating_sub(waiting_since.elapsed());
                    if api.account.is_none()
                        || cancel.load(Ordering::Acquire)
                        || !state.other_days.iter().any(|d| {
                            d.window.campaign_id == id && d.period.needs_preview(&d.rewards)
                        })
                    {
                        continue;
                    }
                    let started = Instant::now();
                    state.loading_day = Some(id.clone());
                    publish(&mut state, &shared, &api);
                    if let Ok(detail) = mode.campaign_details(&mut api, &id) {
                        state.fill_preview(&id, &detail);
                    }
                    state.loading_day = None;
                    wait = wait.saturating_sub(started.elapsed());
                }
                Command::Claim(_) | Command::ClaimAllDays => {
                    if api.account.is_some() && !cancel.load(Ordering::Acquire) {
                        state.claim_notice = None;
                        let result = api.validate().and_then(|()| {
                            if let Command::Claim(ids) = cmd {
                                return state.claim_selected(&ids, cancel, |id| api.claim(id));
                            }
                            let failed = state
                                .load_past_days(cancel, |id| mode.campaign_details(&mut api, id));
                            state.claim_all_days(failed, cancel, |id| api.claim(id))
                        });
                        state.claim_error = result.err().map(|err| format!("{err:#}"));
                        if api.account.is_none() {
                            mode = Mode::Idle;
                            state = Snapshot {
                                error: state.claim_error.take(),
                                ..Default::default()
                            };
                        } else if let Mode::Watch(job) = &mut mode {
                            wait = job.check_now(&mut state);
                        }
                    }
                    publish(&mut state, &shared, &api);
                    claiming.store(false, Ordering::Release);
                    continue;
                }
                Command::Stop => {
                    state.status = "Twitch хранит набранные минуты до конца кампании.".into();
                }
                Command::Logout => {
                    state = Snapshot::default();
                    state.error = api
                        .logout()
                        .err()
                        .map(|e| format!("Ошибка выхода из профиля. {e}"));
                    state.status = "Выполнен выход".into();
                }
                Command::Restore => {
                    state = Snapshot {
                        busy: true,
                        status: CHECKING.into(),
                        ..Default::default()
                    };
                    publish(&mut state, &shared, &api);
                    restore(&mut state, &mut api);
                }
                Command::Login => {
                    state = Snapshot {
                        busy: true,
                        status: "Запрашиваю код Twitch…".into(),
                        ..Default::default()
                    };
                    publish(&mut state, &shared, &api);
                    match api.device() {
                        Ok(code) => {
                            wait = Duration::from_secs(code.interval.clamp(1, 60));
                            let expires =
                                Instant::now() + Duration::from_secs(code.expires_in.min(3600));
                            state.status = "Жду подтверждения на Twitch…".into();
                            state.device_code = Some(code.user_code.clone());
                            mode = Mode::Login(code, expires);
                        }
                        Err(err) => {
                            state.error = Some(format!("{err:#}"));
                            state.busy = false;
                        }
                    }
                }
                Command::Start {
                    ref category,
                    claim,
                }
                | Command::StartWithChannels {
                    ref category,
                    claim,
                    ..
                } => {
                    if api.account.is_none() {
                        state.error = Some("Сначала войдите в Twitch".into());
                    } else {
                        match twitch::category(category) {
                            Err(err) => state.error = Some(err.to_string()),
                            Ok(slug) => {
                                api.bytes = 0;
                                state = Snapshot {
                                    games: state.games.take(),
                                    game_rewards: std::mem::take(&mut state.game_rewards),
                                    games_limited: state.games_limited,
                                    slug: slug.clone(),
                                    category: category.clone(),
                                    running: true,
                                    next_check: Some(SystemTime::now()),
                                    status: "Ищу кампании и проверяю инвентарь…".into(),
                                    ..Default::default()
                                };
                                let mut job = Job::new(slug, claim);
                                if let Command::StartWithChannels { choice, .. } = cmd {
                                    job.choice = choice;
                                }
                                mode = Mode::Watch(Box::new(job));
                                wait = Duration::ZERO;
                            }
                        }
                    }
                }
            }
        } else {
            match &mut mode {
                Mode::Login(code, expires) => {
                    let result = if Instant::now() >= *expires {
                        Err(anyhow::anyhow!("Код истёк. Запросите новый код."))
                    } else {
                        api.confirm(code)
                    };
                    match result {
                        Ok(false) => wait = Duration::from_secs(code.interval.clamp(1, 60)),
                        result => {
                            state.busy = false;
                            state.device_code = None;
                            state.error = result.err().map(|e| format!("{e:#}"));
                            state.status = if state.error.is_none() {
                                "Вход выполнен. Выберите игру."
                            } else {
                                "Не удалось войти"
                            }
                            .into();
                            mode = Mode::Idle;
                        }
                    }
                }
                Mode::Watch(job) => {
                    let start = Instant::now();
                    state.error = None;
                    match job.tick(&mut api, &mut state, &shared, cancel) {
                        Ok(poll) => {
                            // Inventory checks have their own deadline independent
                            // of the playlist cadence and time spent on requests.
                            wait = state.until_check();
                            if let Some(delay) = poll {
                                wait = wait.min(
                                    delay
                                        .saturating_sub(start.elapsed())
                                        .max(Duration::from_secs(1)),
                                );
                            }
                        }
                        Err(err) => {
                            state.error = Some(format!("{err:#}"));
                            job.disconnect(&mut state);
                            state.status = "Повтор подключения через 30 секунд".into();
                            wait = Duration::from_secs(30);
                            if api.account.is_none() {
                                state.running = false;
                                state.next_check = None;
                            } else {
                                state.next_check =
                                    Some(SystemTime::now() + wait.max(state.until_check()));
                            }
                        }
                    }
                    if !state.running {
                        mode = Mode::Idle;
                    }
                }
                Mode::Idle => {}
            }
        }
        publish(&mut state, &shared, &api);
    }
}

const CHECKING: &str = "Проверяю вход в Twitch…";
const POLL: Duration = Duration::from_secs(20);
const SYNC: Duration = Duration::from_secs(85);
const DISCOVERY: Duration = Duration::from_secs(5 * 60);
const RECHECK: Duration = Duration::from_secs(10);
const STALL_WARNING: Duration = Duration::from_secs(5 * 60);
const STALL: Duration = Duration::from_secs(10 * 60);

// Only send IDs still present in the worker's current selection. A click can
// arrive after a refresh or an automatic claim of the same reward.
fn claim_rewards<'a>(
    rewards: impl IntoIterator<Item = &'a mut Reward>,
    ids: &[String],
    cancel: &AtomicBool,
    mut claim: impl FnMut(&str) -> Result<()>,
) -> Result<()> {
    let mut rewards: Vec<_> = rewards.into_iter().filter(|r| r.ready()).collect();
    let mut seen = HashSet::new();
    let mut failed = 0;
    let mut last_error = None;
    for id in ids {
        if !seen.insert(id)
            || !rewards
                .iter()
                .any(|r| r.ready() && r.claim_id.as_ref() == Some(id))
        {
            continue;
        }
        if cancel.load(Ordering::Acquire) {
            break;
        }
        match claim(id) {
            Ok(()) => {
                for reward in rewards
                    .iter_mut()
                    .filter(|r| r.claim_id.as_ref() == Some(id))
                {
                    reward.claimed = true;
                }
            }
            Err(err) => {
                failed += 1;
                last_error = Some(err);
            }
        }
    }
    if let Some(err) = last_error {
        return Err(err.context(format!("Ошибок при получении наград — {failed}")));
    }
    Ok(())
}

fn supplemental_campaigns(
    dashboard: Result<Option<Vec<serde_json::Value>>>,
    has_inventory: bool,
    from_channels: impl FnOnce() -> Result<Vec<serde_json::Value>>,
) -> Result<Vec<serde_json::Value>> {
    match dashboard {
        Ok(Some(details)) => Ok(details),
        // Keep the user's confirmed minutes and claim states even if the independent
        // dashboard request is unavailable. Only probe channels for a missing game.
        Ok(None) | Err(_) if has_inventory => Ok(Vec::new()),
        Ok(None) => from_channels(),
        Err(error) => Err(error),
    }
}

struct Job {
    slug: String,
    claim: bool,
    campaigns: Vec<Campaign>,
    next_discovery: SystemTime,
    details: Vec<serde_json::Value>,
    limited_catalogue: bool,
    stream: Option<Playlist>,
    choice: ChannelChoice,
    cooldown: HashMap<String, Instant>,
    last_change: Instant,
    unchanged_checks: u32,
    allowed_offset: usize,
}

impl Job {
    fn new(slug: String, claim: bool) -> Self {
        Self {
            slug,
            claim,
            campaigns: Vec::new(),
            next_discovery: SystemTime::now(),
            details: Vec::new(),
            limited_catalogue: false,
            stream: None,
            choice: ChannelChoice::Auto,
            cooldown: HashMap::new(),
            last_change: Instant::now(),
            unchanged_checks: 0,
            allowed_offset: 0,
        }
    }

    // Both queries are due at once. Returns how long the worker should wait.
    fn check_now(&mut self, state: &mut Snapshot) -> Duration {
        self.next_discovery = SystemTime::now();
        state.next_check = Some(self.next_discovery);
        Duration::ZERO
    }

    fn disconnect(&mut self, state: &mut Snapshot) {
        self.reset_progress(state, Instant::now());
        if let Some(channel) = state.channel.take() {
            self.cooldown
                .insert(channel, Instant::now() + Duration::from_secs(180));
        }
        state.avatar_url = None;
        state.viewers = 0;
        self.stream = None;
    }

    fn reset_progress(&mut self, state: &mut Snapshot, now: Instant) {
        state.stalled = false;
        self.last_change = now;
        self.unchanged_checks = 0;
    }

    // Count inventory replies, never playlist polls. One late reply after sleep
    // or an outage isn't enough evidence to mark a stream as stuck.
    fn record_check(&mut self, state: &mut Snapshot, changed: bool, now: Instant) {
        let earning = state.running
            && state.channel.is_some()
            && state.error.is_none()
            && state
                .rewards
                .iter()
                .any(|r| !r.claimed && !r.ready() && r.current < r.required);
        if changed || !earning {
            self.reset_progress(state, now);
        } else {
            self.unchanged_checks = self.unchanged_checks.saturating_add(1);
        }
    }

    fn stalled_for(&self, now: Instant, threshold: Duration) -> bool {
        self.unchanged_checks >= 3 && now.saturating_duration_since(self.last_change) >= threshold
    }

    fn set_channels(&mut self, choice: ChannelChoice, state: &mut Snapshot) -> bool {
        if self.choice == choice {
            return false;
        }
        self.choice = choice;
        self.allowed_offset = 0;
        if state
            .channel
            .as_deref()
            .is_some_and(|name| self.choice.allows(name))
        {
            return false;
        }
        self.disconnect(state);
        // An explicit selection can include a recently disconnected streamer.
        self.cooldown.clear();
        self.campaigns.iter().any(|campaign| campaign.active)
    }

    fn schedule(&mut self, state: &mut Snapshot, now: SystemTime) {
        // Refresh both queries at a window boundary. The catalogue may still
        // label tomorrow's campaign UPCOMING until its next network refresh.
        let next_start = state.next_start(now);
        if let Some(start) = next_start {
            self.next_discovery = self.next_discovery.min(start.into());
        }
        // A status change can lag the advertised start by a few seconds.
        if state.other_days.iter().any(|day| {
            day.period == Period::Upcoming
                && day.window.start.is_some_and(|start| {
                    now.duration_since(start.into())
                        .is_ok_and(|age| age < DISCOVERY)
                })
        }) {
            self.next_discovery = self.next_discovery.min(now + RECHECK);
        }
        if let Some(end) = state.rewards.iter().filter_map(|r| r.window.end).min() {
            // Twitch sometimes ends a window at hh:59:59.
            self.next_discovery = self
                .next_discovery
                .min(SystemTime::from(end) + Duration::from_secs(1));
        }
        let interval = if state.complete() || (state.rewards.is_empty() && next_start.is_some()) {
            DISCOVERY
        } else {
            SYNC
        };
        state.next_check = Some(self.next_discovery.min(now + interval));
    }

    fn wait_for_rewards(&mut self, state: &mut Snapshot) {
        self.reset_progress(state, Instant::now());
        // A completed day isn't a failing channel. Allow the next day to
        // pick the same streamer again, with freshly checked eligibility.
        state.channel = None;
        state.avatar_url = None;
        state.viewers = 0;
        self.stream = None;
        self.cooldown.clear();
        self.allowed_offset = 0;

        let next_start = state.next_start(SystemTime::now());
        if state.complete() || (state.rewards.is_empty() && next_start.is_some()) {
            let prefix = if state.complete() {
                "Все награды за этот период получены."
            } else {
                "Сейчас нет активных наград."
            };
            state.status = match next_start {
                Some(start) => format!(
                    "{prefix} Продолжу {}.",
                    start.with_timezone(&chrono::Local).format("%d.%m в %H:%M"),
                ),
                _ => format!("{prefix} Жду следующего периода Twitch."),
            };
        } else if state.rewards.iter().any(Reward::ready) {
            state.status = if self.claim {
                "Остались готовые награды. Продолжу автосбор при следующей проверке."
            } else {
                "Есть награды, которые можно забрать."
            }
            .into();
        } else if state.rewards.is_empty() && !state.other_days.is_empty() {
            state.status = "Сейчас нет активных наград. Проверяю расписание Twitch.".into();
        } else if state.rewards.is_empty() && self.limited_catalogue {
            state.status = "Общий каталог недоступен. Пока нет наград в инвентаре и на проверенных каналах. Продолжаю поиск.".into();
        } else if state.rewards.is_empty() {
            state.status = "Пока нет активных Drops за время просмотра. Продолжаю поиск.".into();
        } else {
            state.status = "Проверьте привязку аккаунта и условия кампании".into();
        }
    }

    fn update_inventory(
        &mut self,
        state: &mut Snapshot,
        catalogue: campaign::Catalogue,
        now: SystemTime,
    ) {
        let mut inventory = catalogue.current;
        state.limited_catalogue = self.limited_catalogue;
        inventory.sort_by(|a, b| a.id.cmp(&b.id));
        if let Some(c) = inventory.first() {
            state.category = c.game.clone();
        }
        let rewards = inventory
            .iter()
            .flat_map(|c| c.rewards.iter().cloned())
            .collect();
        let changed = state.refresh_rewards(rewards, catalogue.others);
        self.record_check(state, changed, Instant::now());
        state.updated = Some(now);
        self.campaigns = inventory;
        self.schedule(state, now);
    }

    fn sync(&mut self, api: &mut Api, state: &mut Snapshot, cancel: &AtomicBool) -> Result<()> {
        let data = api.inventory()?;
        if SystemTime::now() >= self.next_discovery {
            let discovery = api.discover(&self.slug, &self.details);
            self.limited_catalogue = !matches!(&discovery, Ok(Some(_)));
            // A completed entry without an end date must not suppress the
            // channel fallback forever when the dashboard is unavailable.
            let has_inventory = self.limited_catalogue
                && campaign::catalogue(&data, &[], &self.slug, chrono::Utc::now())
                    .current
                    .iter()
                    .flat_map(|c| &c.rewards)
                    .any(|r| !r.claimed || r.window.end.is_some());
            self.details = supplemental_campaigns(discovery, has_inventory, || {
                ensure!(!cancel.load(Ordering::Acquire), "Остановлено");
                api.channel_campaigns(&self.slug)
            })?;
            self.next_discovery = SystemTime::now() + DISCOVERY;
        }
        let now = SystemTime::now();
        let catalogue = campaign::catalogue(&data, &self.details, &self.slug, now.into());
        state.update_game_rewards(&data, now);
        self.update_inventory(state, catalogue, now);
        state.remember_progress();
        if self.claim
            && let Some(id) = state
                .rewards
                .iter()
                .find(|r| r.ready())
                .and_then(|r| r.claim_id.clone())
        {
            ensure!(!cancel.load(Ordering::Acquire), "Остановлено");
            claim_rewards(&mut state.rewards, &[id], cancel, |id| api.claim(id))?;
            state.remember_progress();
            state.status = "Twitch подтвердил получение награды. Обновляю инвентарь…".into();
            self.next_discovery = self.next_discovery.min(SystemTime::now() + RECHECK);
            state.next_check = Some(self.next_discovery);
        }
        Ok(())
    }

    fn directory_slug(&self) -> &str {
        self.campaigns
            .iter()
            .find(|c| c.active)
            .map(|c| c.slug.as_str())
            .unwrap_or(&self.slug)
    }

    fn accepts(&self, login: &str) -> bool {
        self.campaigns.iter().any(|c| {
            c.active && (c.channels.is_empty() || c.channels.iter().any(|name| name == login))
        })
    }

    fn directory(&self, api: &mut Api) -> Result<Arc<[Channel]>> {
        let mut list = api.directory(self.directory_slug())?;
        let active = self.campaigns.iter().any(|c| c.active);
        list.retain(|c| c.id != api.user_id && (!active || self.accepts(&c.login)));
        Ok(list.into())
    }

    /// Never leave a manually selected pool, even when all its streams are offline.
    /// Rotate through long Twitch allowlists over several scheduled checks.
    fn batch(&mut self, directory: &[Channel], current: Option<&str>) -> Vec<String> {
        const LIMIT: usize = 6;
        let mut names: Vec<_> = match &self.choice {
            ChannelChoice::Manual(name) => vec![name],
            ChannelChoice::Pool(names) => names.iter().collect(),
            ChannelChoice::Auto => directory
                .iter()
                .map(|channel| &channel.login)
                .chain(
                    self.campaigns
                        .iter()
                        .filter(|c| c.active)
                        .flat_map(|c| &c.channels),
                )
                .collect(),
        };
        let mut seen = HashSet::new();
        names.retain(|name| {
            Some(name.as_str()) != current
                && twitch::valid_login(name)
                && seen.insert(*name)
                && !self.cooldown.contains_key(*name)
                && self.accepts(name)
        });
        if names.len() > LIMIT {
            let start = self.allowed_offset % names.len();
            names.rotate_left(start);
            self.allowed_offset = (start + LIMIT) % names.len();
        }
        names.into_iter().take(LIMIT).cloned().collect()
    }

    fn find(&mut self, api: &mut Api, state: &mut Snapshot, cancel: &AtomicBool) -> Result<bool> {
        self.cooldown.retain(|_, t| *t > Instant::now());
        if self.choice == ChannelChoice::Auto {
            state.channel_list = Some(Ok(self.directory(api)?));
            state.channel_list_updated = Some(Instant::now());
        }
        let directory = state
            .channel_list
            .as_ref()
            .and_then(|list| list.as_deref().ok());
        let mut failure = None;
        for login in self.batch(directory.unwrap_or_default(), state.channel.as_deref()) {
            ensure!(!cancel.load(Ordering::Acquire), "Остановлено");
            let Some(channel) = api.live(&login, self.directory_slug())? else {
                continue;
            };
            ensure!(!cancel.load(Ordering::Acquire), "Остановлено");
            if api.user_id == channel.id || !api.eligible(&channel, &self.campaigns)? {
                continue;
            }
            ensure!(!cancel.load(Ordering::Acquire), "Остановлено");
            let stream = match api.open(&channel.login) {
                Ok(stream) => stream,
                Err(err) => {
                    self.cooldown
                        .insert(login, Instant::now() + Duration::from_secs(180));
                    failure = Some(err);
                    continue;
                }
            };
            let avatar = channel.avatar_url.or_else(|| {
                directory?
                    .iter()
                    .find(|entry| entry.id == channel.id)?
                    .avatar_url
                    .clone()
            });
            self.disconnect(state);
            state.avatar_url = avatar;
            state.channel = Some(channel.login.clone());
            state.viewers = channel.viewers;
            self.stream = Some(stream);
            self.allowed_offset = 0;
            return Ok(true);
        }
        failure.map_or(Ok(false), Err)
    }

    fn tick(
        &mut self,
        api: &mut Api,
        state: &mut Snapshot,
        shared: &Shared,
        cancel: &AtomicBool,
    ) -> Result<Option<Duration>> {
        api.validate()?;
        let sync = state.until_check().is_zero();
        if sync {
            self.sync(api, state, cancel)?;
        }
        ensure!(!cancel.load(Ordering::Acquire), "Остановлено");
        if !self.campaigns.iter().any(|c| c.active) {
            self.wait_for_rewards(state);
            return Ok(None);
        }
        if sync && let Some(login) = state.channel.clone() {
            publish(state, shared, api);
            let current = api.live(&login, self.directory_slug())?;
            let mut suitable = false;
            if let Some(c) = current
                && self.accepts(&login)
                && !self.stalled_for(Instant::now(), STALL)
            {
                suitable = api.eligible(&c, &self.campaigns)?;
                state.viewers = c.viewers;
                if c.avatar_url.is_some() {
                    state.avatar_url = c.avatar_url;
                }
            }
            if !suitable {
                self.disconnect(state);
            }
        }
        if self.stream.is_none() {
            state.status = "Ищу подходящий канал…".into();
            publish(state, shared, api);
            if !self.find(api, state, cancel)? {
                state.status = match &self.choice {
                    ChannelChoice::Auto => {
                        "Нет подходящего эфира. Проверю ещё раз через минуту.".into()
                    }
                    ChannelChoice::Pool(_) => {
                        "В пуле нет подходящих эфиров. Проверю через минуту.".into()
                    }
                    ChannelChoice::Manual(name) => {
                        format!("Жду эфир {name} с Drops по этой игре. Проверю через минуту.")
                    }
                };
                return Ok(Some(Duration::from_secs(60)));
            }
        }
        ensure!(!cancel.load(Ordering::Acquire), "Остановлено");
        if let Some(playlist) = &mut self.stream {
            playlist.poll(&api.http, &mut api.bytes)?;
        }
        self.report_progress(state, sync, Instant::now());
        Ok(Some(POLL))
    }

    fn report_progress(&self, state: &mut Snapshot, checked: bool, now: Instant) {
        // Only show a warning after Twitch confirmed that the channel is
        // still eligible and its playlist is reachable.
        if checked {
            state.stalled = self.stalled_for(now, STALL_WARNING);
        }
        state.status = if state.stalled {
            let pinned = matches!(self.choice, ChannelChoice::Manual(_))
                || matches!(&self.choice, ChannelChoice::Pool(names) if names.len() == 1);
            let minutes = now.saturating_duration_since(self.last_change).as_secs() / 60;
            let action = if pinned {
                "переподключусь"
            } else {
                "сменю канал"
            };
            format!("Прогресс не меняется {minutes} мин. После 10 мин {action}.")
        } else {
            "Прогресс обновляется по данным Twitch.".into()
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn available(id: &str) -> Reward {
        Reward {
            name: "Common".into(),
            current: 60,
            required: 60,
            claim_id: Some(id.into()),
            ..Default::default()
        }
    }

    #[test]
    fn only_confirmed_inventory_checks_can_flag_stalled_progress() {
        let mut job = Job::new("rust".into(), false);
        let start = job.last_change;
        let mut state = Snapshot {
            running: true,
            channel: Some("live".into()),
            rewards: vec![Reward {
                current: 8,
                required: 60,
                ..Default::default()
            }],
            ..Default::default()
        };
        // One late response and many playlist polls are not enough.
        for i in 1..=2 {
            let now = start + STALL_WARNING + SYNC * i;
            job.record_check(&mut state, false, now);
            job.report_progress(&mut state, true, now);
            assert!(!state.stalled);
        }
        let now = start + STALL_WARNING + SYNC * 3;
        job.record_check(&mut state, false, now);
        job.report_progress(&mut state, false, now);
        assert!(!state.stalled);
        job.report_progress(&mut state, true, now);
        assert!(state.stalled && state.status.contains("сменю канал"));
        assert!(!job.stalled_for(now, STALL));
        assert!(job.stalled_for(start + STALL, STALL));
        job.choice = ChannelChoice::Manual("live".into());
        job.report_progress(&mut state, true, now);
        assert!(state.status.contains("переподключусь"));

        state.rewards[0].current += 1;
        job.record_check(&mut state, true, now + SYNC);
        assert!(!state.stalled);
        for i in 1..=4 {
            job.record_check(&mut state, false, now + SYNC + POLL * i);
        }
        job.report_progress(&mut state, true, now + SYNC + POLL * 4);
        assert!(
            !state.stalled,
            "manual refresh cannot bypass the five-minute minimum"
        );
        job.report_progress(&mut state, true, now + SYNC + STALL_WARNING);
        assert!(state.stalled);
        job.disconnect(&mut state);
        assert!(!state.stalled && job.unchanged_checks == 0);
    }

    #[test]
    fn waiting_ready_rewards_and_failed_checks_do_not_count_as_stalls() {
        let mut job = Job::new("rust".into(), false);
        let now = job.last_change + STALL;
        let mut state = Snapshot {
            running: true,
            rewards: vec![Reward {
                required: 60,
                ..Default::default()
            }],
            ..Default::default()
        };
        job.record_check(&mut state, false, now);
        state.channel = Some("live".into());
        state.error = Some("offline".into());
        job.record_check(&mut state, false, now);
        state.error = None;
        state.rewards[0] = available("a");
        job.record_check(&mut state, false, now);
        assert_eq!(job.unchanged_checks, 0);
        state.stalled = true;
        job.wait_for_rewards(&mut state);
        assert!(!state.stalled);
    }

    #[test]
    fn channel_candidates_respect_choice_access_cooldown_and_current_stream() {
        let mut job = Job::new("rust".into(), false);
        let mut state = Snapshot {
            channel: Some("live".into()),
            viewers: 12,
            ..Default::default()
        };
        job.campaigns.push(Campaign {
            id: "id".into(),
            name: "Rust".into(),
            game: "Rust".into(),
            slug: "rust".into(),
            active: true,
            channels: vec!["live".into(), "two".into(), "three".into()],
            rewards: vec![],
        });
        let channels = [Channel {
            login: "live".into(),
            ..Default::default()
        }];
        assert_eq!(job.batch(&channels, None), ["live", "two", "three"]);
        let pool = ChannelChoice::Pool(vec![
            "two".into(),
            "live".into(),
            "banned".into(),
            "two".into(),
        ]);
        assert!(!job.set_channels(pool, &mut state));
        assert_eq!(job.batch(&channels, state.channel.as_deref()), ["two"]);
        job.cooldown.insert("two".into(), Instant::now() + POLL);
        assert!(job.batch(&channels, state.channel.as_deref()).is_empty());
        assert!(job.set_channels(ChannelChoice::Manual("two".into()), &mut state));
        assert!(state.channel.is_none() && state.viewers == 0);
        assert_eq!(job.batch(&channels, None), ["two"]);
        job.set_channels(ChannelChoice::Manual("banned".into()), &mut state);
        assert!(job.batch(&channels, None).is_empty());
        job.campaigns[0].channels.clear();
        job.set_channels(
            ChannelChoice::Pool((1..=10).map(|i| format!("channel{i}")).collect()),
            &mut state,
        );
        assert_eq!(job.batch(&channels, None).len(), 6);
        assert_eq!(job.batch(&channels, None)[0], "channel7");
        job.campaigns[0].active = false;
        assert!(!job.set_channels(ChannelChoice::Auto, &mut state));
        assert!(job.batch(&channels, None).is_empty());
    }

    #[test]
    fn completed_day_waits_for_twitch_start_then_selects_the_next_campaign() {
        let now = SystemTime::now();
        let start = now + Duration::from_secs(42);
        let boundary = chrono::DateTime::<chrono::Utc>::from(start).to_rfc3339();
        let events = [json!({
            "id":"winter", "game":{"slug":"rust"}, "status":"ACTIVE",
            "timeBasedDrops":[
                {"id":"d1", "requiredMinutesWatched":60, "endAt":boundary,
                 "self":{"isClaimed":true}},
                {"id":"d2", "requiredMinutesWatched":60, "startAt":boundary}
            ]
        })];
        let mut job = Job::new("rust".into(), true);
        job.next_discovery = now + DISCOVERY;
        let mut state = Snapshot {
            running: true,
            channel: Some("streamer".into()),
            viewers: 42,
            ..Default::default()
        };
        let at = |time: SystemTime| campaign::catalogue(&json!({}), &events, "rust", time.into());
        job.update_inventory(&mut state, at(now), now);
        assert!(!job.accepts("streamer"));
        job.wait_for_rewards(&mut state);
        assert!(state.complete() && state.running && job.claim);
        assert!(state.channel.is_none() && state.viewers == 0 && job.cooldown.is_empty());
        assert_eq!(state.next_check, Some(start));
        assert_eq!(job.next_discovery, start);

        job.next_discovery = start + DISCOVERY;
        job.update_inventory(&mut state, at(start), start);
        assert!(state.running && job.accepts("streamer"));
        assert_eq!(state.rewards[0].drop_id, "d2");
        assert_eq!(state.other_days[0].period, Period::Past);
        assert_eq!(state.next_check, Some(start + SYNC));
    }

    #[test]
    fn a_requested_check_repeats_both_queries_at_once() {
        let mut job = Job::new("rust".into(), false);
        job.next_discovery = SystemTime::now() + DISCOVERY;
        let mut state = Snapshot {
            running: true,
            next_check: Some(SystemTime::now() + SYNC),
            ..Default::default()
        };
        assert!(job.check_now(&mut state).is_zero());
        assert!(state.until_check().is_zero());
        assert!(job.next_discovery <= SystemTime::now());
    }

    #[test]
    fn worker_restores_and_ignores_session_commands_without_a_session() -> Result<()> {
        // No saved sign-in, so nothing here reaches the network.
        let dir = std::env::temp_dir().join(format!(
            "drops-worker-{}-{}",
            std::process::id(),
            chrono::Utc::now().timestamp_nanos_opt().unwrap()
        ));
        let lock = crate::api::lock(&dir)?;
        let engine = Engine::new(Api::new(&dir, "test".into())?, lock)?;
        for command in [Command::Refresh, Command::AutoClaim(true), Command::Restore] {
            assert!(command.keeps_session() != matches!(command, Command::Restore));
            engine.send(command);
        }
        engine.send(Command::Start {
            category: "Rust".into(),
            claim: false,
        });
        assert!(Command::LoadGames.keeps_session());
        engine.send(Command::LoadGames);
        let start = Instant::now();
        let state = loop {
            let state = engine.snapshot();
            if state.games.is_some() || start.elapsed() > Duration::from_secs(10) {
                break state;
            }
            std::thread::sleep(Duration::from_millis(5));
        };
        assert_eq!(state.error.as_deref(), Some("Сначала войдите в Twitch"));
        assert_eq!(state.games, Some(Err("Сначала войдите в Twitch".into())));
        assert!(!state.busy && !state.running && !state.can_restore);
        drop(engine);
        // The worker may hold its lock file a moment longer, so this is best effort.
        let _ = std::fs::remove_dir_all(dir);
        Ok(())
    }

    #[test]
    fn no_start_keeps_checking_and_late_status_retries_soon() {
        let now = SystemTime::now();
        let mut job = Job::new("rust".into(), false);
        job.next_discovery = now + DISCOVERY;
        let mut state = Snapshot {
            running: true,
            rewards: vec![Reward {
                claimed: true,
                ..available("one")
            }],
            ..Default::default()
        };
        job.schedule(&mut state, now);
        job.wait_for_rewards(&mut state);
        assert!(state.running);
        assert_eq!(state.next_check, Some(now + DISCOVERY));
        state.other_days = vec![campaign::Day {
            campaign: "day two".into(),
            period: Period::Upcoming,
            window: campaign::Window {
                start: Some(now.into()),
                ..Default::default()
            },
            rewards: vec![],
        }]
        .into();
        job.schedule(&mut state, now);
        assert_eq!(state.next_check, Some(now + RECHECK));
        assert_eq!(job.next_discovery, now + RECHECK);
    }

    #[test]
    fn past_claims_are_scoped_and_stay_confirmed_across_a_stale_refresh() {
        let day = |period, id: &str| campaign::Day {
            period,
            campaign: id.to_owned(),
            window: campaign::Window::default(),
            rewards: vec![available(id)],
        };
        let days = vec![
            day(Period::Past, "past"),
            day(Period::Upcoming, "future"),
            day(Period::Received, "receipt"),
        ];
        let mut state = Snapshot {
            rewards: vec![available("today")],
            other_days: days.clone().into(),
            ..Default::default()
        };
        let ids = ["future", "past", "past", "receipt", "gone"].map(str::to_owned);
        let mut requests = vec![];
        state
            .claim_selected(&ids, &AtomicBool::new(false), |id| {
                requests.push(id.to_owned());
                Ok(())
            })
            .unwrap();
        assert_eq!(requests, ["past"]);
        assert!(state.rewards[0].ready());
        assert!(state.other_days[0].rewards[0].claimed);
        assert!(!state.refresh_rewards(vec![available("today")], days));
        assert!(state.other_days[0].rewards[0].claimed);
        assert!(!state.other_days[0].rewards[0].ready());
    }

    fn day(period: Period, id: &str, rewards: Vec<Reward>) -> campaign::Day {
        campaign::Day {
            period,
            campaign: id.into(),
            window: campaign::Window {
                campaign_id: id.into(),
                ..Default::default()
            },
            rewards,
        }
    }

    #[test]
    fn all_days_resolves_collapsed_campaigns_once_and_claims_unique_earned_instances() {
        let missing = Reward {
            drop_id: "r".into(),
            claim_id: None,
            needs_instance: true,
            ..available("unused")
        };
        let mut state = Snapshot {
            rewards: vec![
                available("now"),
                Reward {
                    claimed: true,
                    ..available("done")
                },
            ],
            other_days: vec![
                day(Period::Past, "known", vec![available("old")]),
                day(Period::Past, "hidden", vec![]),
                day(Period::Past, "hidden", vec![missing]),
                day(Period::Upcoming, "future", vec![available("future")]),
                day(Period::Received, "receipts", vec![available("receipt")]),
            ]
            .into(),
            ..Default::default()
        };
        let cancel = AtomicBool::new(false);
        let mut fetches = Vec::new();
        let failed = state.load_past_days(&cancel, |id| {
            fetches.push(id.to_owned());
            Ok(json!({"id":id, "status":"ENDED", "timeBasedDrops":[
                {"id":"r", "requiredMinutesWatched":60,
                 "self":{"currentMinutesWatched":60,"isClaimed":false,"dropInstanceID":"earned"}},
                {"id":"s", "requiredMinutesWatched":60,
                 "self":{"currentMinutesWatched":20,"isClaimed":false,"dropInstanceID":"short"}}
            ]}))
        });
        assert_eq!(fetches, ["hidden"]);
        let mut requests = Vec::new();
        state
            .claim_all_days(failed, &cancel, |id| {
                requests.push(id.to_owned());
                Ok(())
            })
            .unwrap();
        assert_eq!(requests, ["now", "old", "earned"]);
        assert!(state.other_days[1].rewards[0].claimed);
        assert!(state.other_days[2].rewards[0].claimed);
        assert!(!state.can_claim_all_days());
        assert!(state.claim_notice.unwrap().1.ends_with('3'));
    }

    #[test]
    fn all_days_keeps_partial_success_and_retries_only_unresolved_campaigns() {
        let mut state = Snapshot {
            other_days: vec![
                day(Period::Past, "failed", vec![]),
                day(Period::Past, "loaded", vec![available("old")]),
            ]
            .into(),
            ..Default::default()
        };
        let cancel = AtomicBool::new(false);
        let failed = state.load_past_days(&cancel, |_| anyhow::bail!("offline"));
        assert_eq!(failed, 1);
        assert!(state.claim_all_days(failed, &cancel, |_| Ok(())).is_err());
        assert!(state.other_days[1].rewards[0].claimed);
        assert!(state.can_claim_all_days());
        let failed = state.load_past_days(&cancel, |id| {
            assert_eq!(id, "failed");
            Ok(json!({"id":id, "timeBasedDrops":[
                {"id":"r","requiredMinutesWatched":60,"self":{"isClaimed":true}}
            ]}))
        });
        state
            .claim_all_days(failed, &cancel, |_| panic!("duplicate claim"))
            .unwrap();
        assert!(!state.can_claim_all_days());
    }

    #[test]
    fn stop_during_all_days_lookup_skips_remaining_requests() {
        let mut state = Snapshot {
            rewards: vec![available("now")],
            other_days: vec![
                day(Period::Past, "a", vec![]),
                day(Period::Past, "b", vec![]),
            ]
            .into(),
            ..Default::default()
        };
        let cancel = AtomicBool::new(false);
        let failed = state.load_past_days(&cancel, |id| {
            assert_eq!(id, "a");
            cancel.store(true, Ordering::Release);
            Ok(json!({"id":id, "timeBasedDrops":[]}))
        });
        state
            .claim_all_days(failed, &cancel, |_| panic!("cancelled"))
            .unwrap();
        assert!(state.rewards[0].ready() && state.claim_notice.is_none());
    }

    #[test]
    fn only_one_manual_claim_is_queued_at_a_time() {
        let (tx, rx) = mpsc::channel();
        let engine = Engine {
            state: Arc::new(Mutex::new(Session::default())),
            tx,
            cancel: Arc::new(AtomicBool::new(false)),
            claiming: Arc::new(AtomicBool::new(false)),
        };
        engine.send(Command::Claim(vec!["a".into()]));
        engine.send(Command::Claim(vec!["a".into(), "b".into()]));
        engine.send(Command::ClaimAllDays);
        assert!(engine.snapshot().claiming);
        assert!(matches!(rx.try_recv(), Ok(Command::Claim(ids)) if ids == ["a"]));
        assert!(rx.try_recv().is_err());
        engine.claiming.store(false, Ordering::Release);
        engine.send(Command::Claim(vec!["b".into()]));
        assert!(matches!(rx.try_recv(), Ok(Command::Claim(ids)) if ids == ["b"]));
        engine.claiming.store(false, Ordering::Release);
        engine.send(Command::ClaimAllDays);
        engine.send(Command::Claim(vec!["b".into()]));
        assert!(matches!(rx.try_recv(), Ok(Command::ClaimAllDays)));
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn single_claim_matches_the_instance_not_the_name() {
        let mut rewards = [available("a"), available("b")];
        let ids = ["gone".into(), "b".into()];
        let mut requests = Vec::new();
        for _ in 0..2 {
            claim_rewards(&mut rewards, &ids, &AtomicBool::new(false), |id| {
                requests.push(id.to_owned());
                Ok(())
            })
            .unwrap();
        }
        assert_eq!(requests, ["b"]);
        assert!(rewards[0].ready());
        assert!(rewards[1].claimed && !rewards[1].ready());
    }

    #[test]
    fn batch_claims_keep_partial_success_and_allow_retry() {
        let mut rewards = [available("a"), available("b"), Reward::default()];
        let ids = ["a".into(), "a".into(), "b".into()];
        let mut requests = Vec::new();
        let result = claim_rewards(&mut rewards, &ids, &AtomicBool::new(false), |id| {
            requests.push(id.to_owned());
            ensure!(id != "a", "offline");
            Ok(())
        });
        assert!(result.is_err());
        assert_eq!(requests, ["a", "b"]);
        assert!(rewards[0].ready() && rewards[1].claimed && !rewards[2].claimed);
        claim_rewards(&mut rewards, &ids, &AtomicBool::new(false), |id| {
            assert_eq!(id, "a");
            Ok(())
        })
        .unwrap();
        assert!(rewards[0].claimed);
    }

    #[test]
    fn stop_interrupts_batch_before_next_request() {
        let mut rewards = [available("a"), available("b")];
        let cancel = AtomicBool::new(false);
        claim_rewards(&mut rewards, &["a".into(), "b".into()], &cancel, |_| {
            cancel.store(true, Ordering::Release);
            Ok(())
        })
        .unwrap();
        assert!(rewards[0].claimed && rewards[1].ready());
    }

    #[test]
    fn catalogue_remembers_confirmed_claims_on_stop_and_switch_but_not_logout() {
        let mut state = Snapshot {
            slug: "rust".to_owned(),
            rewards: vec![available("claim")],
            ..Default::default()
        };
        state
            .claim_selected(&["claim".into()], &AtomicBool::new(false), |_| Ok(()))
            .unwrap();
        assert!(state.game_rewards["rust"][0].claimed);
        state.slug = "dota-2".into();
        let data = serde_json::json!({"currentUser":{"inventory":{"dropCampaignsInProgress":[
            {"id":"winter","game":{"slug":"rust"},"timeBasedDrops":[
                {"id":"one","requiredMinutesWatched":60,
                 "self":{"isClaimed":false,"currentMinutesWatched":60,"dropInstanceID":"claim"}}
            ]}
        ]}}});
        state.update_game_rewards(&data, SystemTime::now());
        assert!(state.game_rewards["rust"][0].claimed);
        assert!(Snapshot::default().game_rewards.is_empty());
    }

    #[test]
    fn tv_inventory_survives_a_missing_dashboard() {
        let data = json!({"currentUser":{"inventory":{"dropCampaignsInProgress":[{
            "id":"eft", "status":"ACTIVE", "game":{"name":"Escape from Tarkov"},
            "timeBasedDrops":[{"id":"timed","requiredMinutesWatched":60,
                "self":{"isClaimed":false,"currentMinutesWatched":17}}]
        }]}}});
        let now = chrono::Utc::now();
        let slug = "escape-from-tarkov";
        let known = campaign::catalogue(&data, &[], slug, now).current;
        for result in [Ok(None), Err(anyhow::anyhow!("dashboard unavailable"))] {
            let extra =
                supplemental_campaigns(result, !known.is_empty(), || unreachable!()).unwrap();
            let campaigns = campaign::catalogue(&data, &extra, slug, now).current;
            assert!(campaigns[0].active);
            assert_eq!(campaigns[0].rewards[0].current, 17);
        }
    }

    #[test]
    fn missing_game_and_null_dashboard_use_channel_offers() {
        let offers =
            supplemental_campaigns(Ok(None), false, || Ok(vec![json!({"id":"offer"})])).unwrap();
        assert_eq!(offers[0]["id"], "offer");
    }
}
