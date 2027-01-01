//! Twitch's persisted query identifiers are versioned by Twitch and can change.
//! Source for operation names and identifiers: TwitchDropsMiner/constants.py.
use std::collections::{BTreeMap, HashSet};

use anyhow::{Context, Result, ensure};
use chrono::{DateTime, Utc};
use serde_json::{Value, json};

use crate::{
    api::Api,
    campaign::{Campaign, normalize, within},
    playlist::Playlist,
    search::Game,
};

type Operation = (&'static str, &'static str);
const DIRECTORY: Operation = (
    "DirectoryPage_Game",
    "86bcceb4e8b1a51256ff8eed8bd8aae4acacf80d737efe904f84f3aeadf8cafd",
);
const STREAM: Operation = (
    "VideoPlayerStreamInfoOverlayChannel",
    "198492e0857f6aedead9665c81c5a06d67b25b58034649687124083ff288597d",
);
const PLAYBACK: Operation = (
    "PlaybackAccessToken",
    "ed230aa1e33e07eebb8928504583da78a5173989fadfb1ac94be06a04f3cdbe9",
);
const INVENTORY: Operation = (
    "Inventory",
    "8337eb8541b314040b0edde0c09c5c7a2783ba1960aa9edfbf3bac16d0fec404",
);
const DASHBOARD: Operation = (
    "ViewerDropsDashboard",
    "c16bb890cc8ce7647a96ee69cd313d423a378a3dedadf630a1017cde18975feb",
);
const DETAILS: Operation = (
    "DropCampaignDetails",
    "039277bf98f3130929262cc7c6efd9c141ca3749cb6dca442fc8ead9a53f77c1",
);
const AVAILABLE: Operation = (
    "DropsHighlightService_AvailableDrops",
    "782dad0f032942260171d2d80a654f88bdd0c5a9dddc392e9bc92218a0f42d20",
);
const CLAIM: Operation = (
    "DropsPage_ClaimDropRewards",
    "a455deea71bdc9015b78eb49f4acfbce8baa7ccbedd28e549bb025bd0f751930",
);

pub fn category(input: &str) -> Result<String> {
    let name = input.trim();
    ensure!(
        name.len() <= 200 && !name.contains(char::is_control),
        "Проверьте название игры"
    );
    if name.contains("://") {
        let url = url::Url::parse(name).context("Проверьте ссылку на категорию Twitch")?;
        ensure!(
            url.scheme() == "https"
                && matches!(url.host_str(), Some("www.twitch.tv" | "twitch.tv")),
            "Нужна ссылка на категорию Twitch"
        );
        let slug = url
            .path()
            .trim_end_matches('/')
            .strip_prefix("/directory/category/")
            .context("Нужна ссылка на категорию Twitch")?;
        ensure!(
            !normalize(slug).is_empty()
                && slug.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'),
            "Неверная категория"
        );
        return Ok(slug.to_lowercase());
    }
    let slug = normalize(name);
    ensure!(!slug.is_empty(), "Укажите категорию Twitch");
    Ok(slug)
}

#[derive(Clone, Debug, Default)]
pub struct Channel {
    pub id: String,
    pub login: String,
    pub display_name: Option<String>,
    pub avatar_url: Option<String>,
    pub live: bool,
    pub game: Option<String>,
    pub viewers: u64,
}

pub fn valid_login(login: &str) -> bool {
    (1..=25).contains(&login.len())
        && login
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

/// Anonymous search can also return offline users. Only make_channel accepts
/// an entry for use in a playback session.
pub(crate) fn channel_profile(user: &Value, stream: &Value) -> Option<Channel> {
    let login = user["login"].as_str()?.to_ascii_lowercase();
    let id = user["id"].as_str()?;
    if !valid_login(&login) || id.is_empty() {
        return None;
    }
    Some(Channel {
        id: id.into(),
        display_name: user["displayName"]
            .as_str()
            .filter(|name| {
                !name.is_empty() && name.len() <= 100 && !name.contains(char::is_control)
            })
            .map(str::to_owned),
        login,
        avatar_url: user["profileImageURL"]
            .as_str()
            .filter(|url| !url.is_empty() && url.len() <= 4096)
            .map(str::to_owned),
        live: stream.is_object(),
        game: stream["game"]["displayName"]
            .as_str()
            .filter(|s| !s.is_empty() && s.len() <= 200 && !s.contains(char::is_control))
            .map(str::to_owned),
        viewers: stream["viewersCount"].as_u64().unwrap_or(0),
    })
}

fn make_channel(user: &Value, stream: &Value) -> Option<Channel> {
    channel_profile(user, stream).filter(|channel| channel.live)
}

fn live_channel(user: &Value, login: &str, slug: &str) -> Option<Channel> {
    let stream = &user["stream"];
    let channel = make_channel(user, stream)?;
    // A saved category can be out of date. Prefer the game of the live stream.
    let game = stream
        .get("game")
        .filter(|game| game.is_object())
        .unwrap_or(&user["broadcastSettings"]["game"]);
    (channel.login.eq_ignore_ascii_case(login) && same_game(game, slug)).then_some(channel)
}

fn same_game(game: &Value, slug: &str) -> bool {
    ["slug", "name", "displayName"]
        .iter()
        .filter_map(|k| game[*k].as_str())
        .any(|s| normalize(s) == normalize(slug))
}

// A TV session may see Inventory and channel offers but no global catalogue.
// An empty array is a valid catalogue. An explicit null means it is unavailable.
fn dashboard_rows(data: &Value) -> Result<Option<&[Value]>> {
    match data["currentUser"].get("dropCampaigns") {
        Some(Value::Array(rows)) => Ok(Some(rows.as_slice())),
        Some(Value::Null) => Ok(None),
        _ => anyhow::bail!("Не удалось прочитать формат каталога кампаний Twitch"),
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DropGame {
    pub game: Game,
    pub ends: Option<DateTime<Utc>>,
}

fn campaign_game(item: &Value) -> Option<Game> {
    // Some inventory rows have only the Twitch game name and ID.
    let slug = if item["slug"].is_null() {
        let name = item["name"]
            .as_str()
            .filter(|name| !name.trim().is_empty())
            .or_else(|| item["displayName"].as_str())?;
        normalize(name)
    } else {
        item["slug"].as_str()?.to_ascii_lowercase()
    };
    let mut game = Game::from_twitch(item, &slug)?;
    if game.cover_url.is_none() {
        let id = &item["id"];
        if let Some(id) = id.as_u64().or_else(|| id.as_str()?.parse::<u64>().ok())
            && id > 0
        {
            game.cover_url = Some(format!(
                "https://static-cdn.jtvnw.net/ttv-boxart/{id}_IGDB-188x250.jpg"
            ));
        }
    }
    Some(game)
}

fn active_games(rows: &[Value], in_progress: bool, now: DateTime<Utc>) -> Vec<DropGame> {
    let mut games = BTreeMap::<String, DropGame>::new();
    for row in rows {
        // Only the inventory's in-progress list can omit the status.
        let active = row["status"] == "ACTIVE" || (in_progress && row["status"].is_null());
        if !active || !within(row, now) {
            continue;
        }
        let Some(game) = campaign_game(&row["game"]) else {
            continue;
        };
        let ends = row["endAt"].as_str().and_then(|s| s.parse().ok());
        if let Some(entry) = games.get_mut(&game.slug) {
            // We only know the last end date when every active campaign has one.
            entry.ends = entry.ends.zip(ends).map(|(a, b)| a.max(b));
            if entry.game.cover_url.is_none() {
                entry.game.cover_url = game.cover_url;
            }
        } else {
            games.insert(game.slug.clone(), DropGame { game, ends });
        }
    }
    let mut games: Vec<_> = games.into_values().collect();
    games.sort_by_cached_key(|entry| entry.game.name.to_lowercase());
    games
}

pub struct GameList {
    pub games: Vec<DropGame>,
    pub limited: bool,
    pub inventory: Option<Value>,
}

fn games_from_catalogue(
    dashboard: Result<Value>,
    load_progress: bool,
    inventory: impl FnOnce() -> Result<Value>,
) -> Result<GameList> {
    if let Ok(data) = dashboard
        && let Ok(Some(rows)) = dashboard_rows(&data)
    {
        let games = active_games(rows, false, Utc::now());
        // A running session already refreshes the inventory. At launch an
        // optional single request fills all covers, even for the recent tab.
        let inventory = if load_progress && !games.is_empty() {
            inventory().ok()
        } else {
            None
        };
        return Ok(GameList {
            games,
            limited: false,
            inventory,
        });
    }
    let data = inventory()?;
    let rows = data["currentUser"]["inventory"]["dropCampaignsInProgress"]
        .as_array()
        .context("Twitch не вернул список кампаний в инвентаре")?;
    Ok(GameList {
        games: active_games(rows, true, Utc::now()),
        limited: true,
        inventory: Some(data),
    })
}

fn has_drops(item: &Value) -> bool {
    item["timeBasedDrops"]
        .as_array()
        .is_some_and(|drops| !drops.is_empty())
}

fn discover_rows(
    rows: &[Value],
    slug: &str,
    previous: &[Value],
    mut fetch: impl FnMut(&str) -> Result<Value>,
) -> Result<Vec<Value>> {
    let mut campaigns = Vec::new();
    let mut optional = Vec::new();
    for item in rows {
        let Some(id) = item["id"].as_str() else {
            continue;
        };
        if !same_game(&item["game"], slug) {
            continue;
        }
        match item["status"].as_str() {
            Some("ACTIVE") => {
                // Always refresh eligibility and progress before loading other days.
                let mut detail = fetch(id)?;
                if !detail.is_object() {
                    continue;
                }
                for key in [
                    "id", "game", "name", "status", "self", "allow", "startAt", "endAt",
                ] {
                    if detail[key].is_null() && !item[key].is_null() {
                        detail[key] = item[key].clone();
                    }
                }
                campaigns.push(detail);
            }
            Some("UPCOMING" | "EXPIRED" | "ENDED") => optional.push((id, item)),
            _ => {}
        }
    }

    // Fetch missing details on expansion. Keep a previously opened day's
    // drops until its status changes; the dashboard owns its current dates.
    for (id, item) in optional {
        let mut summary = item.clone();
        if !has_drops(item)
            && let Some(old) = previous
                .iter()
                .find(|old| old["id"] == id && old["status"] == item["status"] && has_drops(old))
        {
            summary["timeBasedDrops"] = old["timeBasedDrops"].clone();
        }
        campaigns.push(summary);
    }
    Ok(campaigns)
}

impl Api {
    pub fn directory(&mut self, slug: &str) -> Result<Vec<Channel>> {
        let data=self.gql(DIRECTORY,json!({
            "slug":slug, "limit":30, "imageWidth":50, "includeCostreaming":false, "sortTypeIsRecency":false,
            "options":{"broadcasterLanguages":[],"freeformTags":null,"includeRestricted":[],
                "recommendationsContext":{"platform":"web"},"sort":"VIEWER_COUNT",
                "systemFilters":["DROPS_ENABLED"],"tags":[]}
        }))?;
        let streams = data["game"]["streams"]["edges"]
            .as_array()
            .context("Twitch не нашёл категорию или изменил формат каталога")?;
        let mut seen = HashSet::new();
        Ok(streams
            .iter()
            .filter_map(|edge| {
                let node = &edge["node"];
                make_channel(&node["broadcaster"], node)
            })
            .filter(|channel| seen.insert(channel.login.clone()))
            .collect())
    }

    pub fn live(&mut self, login: &str, slug: &str) -> Result<Option<Channel>> {
        let data = self.gql(STREAM, json!({"channel":login}))?;
        Ok(live_channel(&data["user"], login, slug))
    }

    fn offers(&mut self, channel: &Channel) -> Result<Vec<Value>> {
        let mut available = self.gql(AVAILABLE, json!({"channelID":channel.id}))?;
        match available["channel"]
            .get_mut("viewerDropCampaigns")
            .map(Value::take)
        {
            Some(Value::Array(offers)) => Ok(offers),
            Some(Value::Null) | None => Ok(Vec::new()),
            _ => anyhow::bail!("Не удалось прочитать кампании канала"),
        }
    }

    pub fn eligible(&mut self, channel: &Channel, campaigns: &[Campaign]) -> Result<bool> {
        let offers = self.offers(channel)?;
        Ok(campaigns.iter().any(|c| {
            c.active
                && (c.channels.is_empty() || c.channels.contains(&channel.login))
                && offers.iter().any(|v| v["id"] == c.id)
        }))
    }

    // Newly started campaigns may not be in the user's inventory yet. Keep the
    // search bounded and recheck the actual channel in eligible() before use.
    pub fn channel_campaigns(&mut self, slug: &str) -> Result<Vec<Value>> {
        let mut found = Vec::new();
        for channel in self.directory(slug)?.iter().take(3) {
            for offer in self.offers(channel)? {
                if offer["id"].is_string()
                    && same_game(&offer["game"], slug)
                    && !found.iter().any(|item: &Value| item["id"] == offer["id"])
                {
                    found.push(offer);
                }
            }
        }
        Ok(found)
    }

    pub fn open(&mut self, login: &str) -> Result<Playlist> {
        let data = self.gql(
            PLAYBACK,
            json!({"isLive":true,"isVod":false,"login":login,
            "platform":"web","playerType":"site","vodID":""}),
        )?;
        let grant = &data["streamPlaybackAccessToken"];
        let token = grant["value"]
            .as_str()
            .context("Twitch не разрешил доступ к трансляции")?;
        let sig = grant["signature"]
            .as_str()
            .context("Нет подписи плейлиста Twitch")?;
        Playlist::open(&self.http, login, token, sig, &mut self.bytes)
    }

    pub fn inventory(&mut self) -> Result<Value> {
        let data = self.gql(INVENTORY, json!({"fetchRewardCampaigns":false}))?;
        ensure!(
            data["currentUser"]["inventory"].is_object(),
            "Нет доступа к инвентарю. Проверьте вход в Twitch."
        );
        Ok(data)
    }

    fn dashboard(&mut self) -> Result<Value> {
        self.gql(DASHBOARD, json!({"fetchRewardCampaigns":false}))
    }

    pub fn drop_games(
        &mut self,
        load_progress: bool,
        cancelled: impl Fn() -> bool,
    ) -> Result<GameList> {
        let check = || {
            ensure!(!cancelled(), "Загрузка списка игр остановлена");
            Ok(())
        };
        ensure!(self.account.is_some(), "Сначала войдите в Twitch");
        check()?;
        self.validate()?;
        check()?;
        games_from_catalogue(self.dashboard(), load_progress, || {
            check()?;
            self.inventory()
        })
    }

    pub fn discover(&mut self, slug: &str, previous: &[Value]) -> Result<Option<Vec<Value>>> {
        let data = self.dashboard()?;
        let Some(list) = dashboard_rows(&data)? else {
            return Ok(None);
        };
        discover_rows(list, slug, previous, |id| self.campaign_details(id)).map(Some)
    }

    pub fn campaign_details(&mut self, id: &str) -> Result<Value> {
        let mut data = self.gql(DETAILS, json!({"channelLogin":self.user_id,"dropID":id}))?;
        let detail = data
            .get_mut("user")
            .and_then(|user| user.get_mut("dropCampaign"))
            .map(Value::take)
            .unwrap_or_default();
        ensure!(
            detail["id"].is_null() || detail["id"] == id,
            "Twitch вернул другую кампанию"
        );
        Ok(detail)
    }

    pub fn claim(&mut self, id: &str) -> Result<()> {
        let result = self.gql(CLAIM, json!({"input":{"dropInstanceID":id}}))?;
        ensure!(
            matches!(
                result["claimDropRewards"]["status"].as_str(),
                Some("ELIGIBLE_FOR_ALL" | "DROP_INSTANCE_ALREADY_CLAIMED")
            ),
            "Twitch не подтвердил получение награды. Проверьте инвентарь."
        );
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn distinguishes_unavailable_catalogue_from_empty() {
        let tv = json!({"currentUser":{"dropCampaigns":null}});
        let empty = json!({"currentUser":{"dropCampaigns":[]}});
        assert!(dashboard_rows(&tv).unwrap().is_none());
        assert!(dashboard_rows(&empty).unwrap().unwrap().is_empty());
        assert!(dashboard_rows(&json!({"currentUser":null})).is_err());
    }

    fn summary(id: &str, status: &str) -> Value {
        json!({"id":id, "name":id, "game":{"name":"Rust"}, "status":status})
    }

    #[test]
    fn game_catalogue_groups_only_open_campaigns_and_keeps_the_last_end() {
        let now = "2026-01-01T00:00:00Z";
        let url = "https://static-cdn.jtvnw.net/ttv-boxart/263490_IGDB-54x72.jpg";
        let rows = [
            json!({"status":"ACTIVE", "game":{"name":"Rust","slug":"RUST"},
                   "startAt":now, "endAt":"2026-01-02T00:00:00Z"}),
            json!({"status":"ACTIVE", "game":{"name":"Rust","boxArtURL":url},
                   "endAt":"2026-01-03T00:00:00Z"}),
            json!({"status":"ACTIVE", "game":{"id":"570", "name":"Dota 2", "displayName":"Dota"}}),
            json!({"status":"ACTIVE", "game":{"slug":"dota-2","name":"Dota"},
                   "endAt":"2026-01-02T00:00:00Z"}),
            json!({"status":"ACTIVE","game":{"name":"Closed"},"endAt":now}),
            json!({"status":"ACTIVE","game":{"name":"Later"},"startAt":"2026-01-01T00:00:01Z"}),
            json!({"status":"ACTIVE","game":{"name":"Invalid"},"endAt":"bad"}),
            json!({"status":"ACTIVE","game":{"name":"Bad slug","slug":"../login"}}),
            json!({"status":"EXPIRED","game":{"name":"Past"}}),
            json!({"status":"UPCOMING","game":{"name":"Future"}}),
            json!({"game":{"name":"Unknown"}}),
        ];
        let games = active_games(&rows, false, now.parse().unwrap());
        assert_eq!(games.len(), 2);
        assert_eq!(games[0].game.name, "Dota");
        assert_eq!(games[0].game.slug, "dota-2");
        assert_eq!(games[0].ends, None);
        assert_eq!(
            games[0].game.cover_url.as_deref(),
            Some("https://static-cdn.jtvnw.net/ttv-boxart/570_IGDB-188x250.jpg")
        );
        assert_eq!(games[1].game.slug, "rust");
        assert_eq!(games[1].game.cover_url.as_deref(), Some(url));
        assert_eq!(games[1].ends, Some("2026-01-03T00:00:00Z".parse().unwrap()));
    }

    #[test]
    fn game_catalogue_falls_back_to_inventory_only_when_unavailable() {
        let dashboard = json!({"currentUser":{"dropCampaigns":[]}});
        let list = games_from_catalogue(Ok(dashboard), true, || unreachable!()).unwrap();
        assert!(list.games.is_empty() && !list.limited);

        let dashboard = json!({"currentUser":{"dropCampaigns":[
            {"game":{"name":"Rust"},"status":"ACTIVE"}
        ]}});
        let list = games_from_catalogue(Ok(dashboard.clone()), false, || unreachable!()).unwrap();
        assert_eq!(list.games.len(), 1);
        assert!(list.inventory.is_none());
        let list =
            games_from_catalogue(Ok(dashboard.clone()), true, || anyhow::bail!("timeout")).unwrap();
        assert_eq!(list.games.len(), 1);
        assert!(list.inventory.is_none());
        let list =
            games_from_catalogue(Ok(dashboard), true, || Ok(json!({"inventory":{}}))).unwrap();
        assert!(list.inventory.is_some() && !list.limited);

        let tv = json!({"currentUser":{"dropCampaigns":null}});
        let data = json!({"currentUser":{"inventory":{"dropCampaignsInProgress":[
            {"game":{"displayName":"Test Game", "id":"../bad",
                     "boxArtURL":"https://static-cdn.jtvnw.net/ttv-boxart/../other.jpg"}},
            {"game":{"name":"Expired"}, "status":"EXPIRED"},
            {"game":{"name":"Past"}, "endAt":"2000-01-01T00:00:00Z"}
        ]}}});
        for dashboard in [Ok(tv), Err(anyhow::anyhow!("unavailable"))] {
            let list = games_from_catalogue(dashboard, true, || Ok(data.clone())).unwrap();
            assert!(list.limited);
            assert_eq!(list.inventory.as_ref(), Some(&data));
            assert_eq!(list.games.len(), 1);
            assert_eq!(list.games[0].game.slug, "test-game");
            assert_eq!(list.games[0].game.cover_url, None);
        }
        assert!(games_from_catalogue(Ok(Value::Null), false, || Ok(Value::Null)).is_err());
    }

    #[test]
    fn only_fetches_active_days_in_the_background() {
        let rows = [
            summary("past", "EXPIRED"),
            summary("next", "UPCOMING"),
            summary("older", "ENDED"),
            summary("today", "ACTIVE"),
            summary("other", "DRAFT"),
            json!({"id":"wrong-game","game":{"name":"Dota 2"},"status":"ACTIVE"}),
        ];
        let mut requests = Vec::new();
        let campaigns = discover_rows(&rows, "rust", &[], |id| {
            requests.push(id.to_owned());
            Ok(json!({"self":{"isAccountConnected":true}}))
        })
        .unwrap();
        assert_eq!(requests, ["today"]);
        assert_eq!(campaigns.len(), 4);
        assert_eq!(campaigns[0]["id"], "today");
        assert_eq!(campaigns[0]["self"]["isAccountConnected"], true);
        assert_eq!(campaigns[1], rows[0]);
        assert_eq!(campaigns[2]["status"], "UPCOMING");
        assert!(!has_drops(&campaigns[2]));
        assert_eq!(campaigns[3], rows[2]);
        assert!(discover_rows(&rows, "rust", &[], |_| anyhow::bail!("active failed")).is_err());
    }

    #[test]
    fn optional_days_use_summary_or_same_status_cache() {
        let mut rows = [
            summary("one", "ENDED"),
            summary("two", "UPCOMING"),
            summary("three", "EXPIRED"),
        ];
        rows[0]["timeBasedDrops"] = json!([{"id":"fresh"}]);
        rows[1]["startAt"] = json!("2026-04-02T00:00:00Z");
        let previous = [
            json!({"id":"one", "status":"ENDED", "timeBasedDrops":[{"id":"old"}]}),
            json!({"id":"two", "status":"UPCOMING", "timeBasedDrops":[{"id":"cached"}]}),
            json!({"id":"three", "status":"ACTIVE", "timeBasedDrops":[{"id":"stale"}]}),
        ];
        let campaigns = discover_rows(&rows, "rust", &previous, |_| unreachable!()).unwrap();
        assert_eq!(campaigns[0], rows[0]);
        assert_eq!(campaigns[1]["timeBasedDrops"][0]["id"], "cached");
        assert_eq!(campaigns[1]["startAt"], rows[1]["startAt"]);
        assert_eq!(campaigns[2], rows[2]);
    }

    #[test]
    fn live_selection_requires_the_exact_channel_stream_and_category() {
        let mut user = json!({
            "id": "1", "login":"Some_Streamer",
            "broadcastSettings":{"game":{"slug":"rust"}},
            "stream":{"viewersCount": 23, "game":{"slug":"dota-2"}}
        });
        assert!(live_channel(&user, "some_streamer", "rust").is_none());
        assert!(live_channel(&user, "other", "dota-2").is_none());
        assert_eq!(
            live_channel(&user, "some_streamer", "dota-2")
                .unwrap()
                .viewers,
            23
        );
        user["stream"]["game"] = Value::Null;
        assert!(live_channel(&user, "some_streamer", "rust").is_some());
        user["stream"] = Value::Null;
        assert!(live_channel(&user, "some_streamer", "rust").is_none());
    }

    #[test]
    fn category_names_and_links() {
        assert_eq!(category(" Dota 2 ").unwrap(), "dota-2");
        assert_eq!(
            category("https://www.twitch.tv/directory/category/a--b?tl=DropsEnabled").unwrap(),
            "a--b"
        );
        assert!(category("https://example.org/directory/category/rust").is_err());
        assert!(category("https://twitch.tv/login").is_err());
        assert!(category("  ").is_err());
    }

    #[test]
    #[ignore = "Открытый каталог и HLS Twitch, без входа и получения наград"]
    fn public_metadata() -> Result<()> {
        let mut api = Api::new(&std::env::temp_dir(), crate::api::TV_CLIENT_ID.into())?;
        let list = api.directory("rust")?;
        println!("Каналов с Drops — {}", list.len());
        if let Some(channel) = list.first() {
            println!("Проверяю {}", channel.login);
            ensure!(
                api.live(&channel.login, "rust")?.is_some(),
                "Канал уже недоступен"
            );
            let mut pl = api.open(&channel.login)?;
            pl.poll(&api.http, &mut api.bytes)?;
            println!("Ответы с метаданными — {} байт", api.bytes);
        }
        Ok(())
    }

    #[test]
    #[ignore = "Запрос одноразового кода без подтверждения входа"]
    fn device_login() -> Result<()> {
        let mut api = Api::new(&std::env::temp_dir(), crate::api::TV_CLIENT_ID.into())?;
        let mut code = api.device()?;
        assert!(code.expires_in > 0);
        std::thread::sleep(std::time::Duration::from_secs(code.interval.clamp(1, 60)));
        assert!(!api.confirm(&mut code)?);
        Ok(())
    }
}
