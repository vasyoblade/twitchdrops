//! Convert the two Twitch campaign response shapes to the same timed rewards.
use std::collections::{HashMap, HashSet};

use chrono::{DateTime, Local, Utc};
use serde_json::Value;

use crate::engine::Reward;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Period {
    Current,
    Upcoming,
    Past,
    Received,
}

impl Period {
    pub fn needs_preview(self, rewards: &[Reward]) -> bool {
        match self {
            Self::Upcoming => rewards.is_empty(),
            Self::Past => rewards.is_empty() || rewards.iter().any(|r| r.needs_instance),
            _ => false,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct Window {
    pub campaign_id: String,
    pub start: Option<DateTime<Utc>>,
    pub end: Option<DateTime<Utc>>,
}

/// The earliest a timed drop can start earning minutes, assuming earlier
/// rewards are claimed promptly. This never authorizes a claim.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Unlock {
    #[default]
    Now,
    After(DateTime<Utc>),
    Blocked,
}

impl Reward {
    pub fn estimated_at(&self, observed: DateTime<Utc>) -> Option<DateTime<Utc>> {
        if self.claimed || self.ready() || self.current >= self.required {
            return None;
        }
        let start = match self.unlock {
            Unlock::Now => observed,
            Unlock::After(at) => observed.max(at),
            Unlock::Blocked => return None,
        };
        let minutes = i64::try_from(self.required - self.current).ok()?;
        start.checked_add_signed(chrono::TimeDelta::try_minutes(minutes)?)
    }
}

// Independent drops earn minutes together. Only explicit dependencies delay
// the start, and parallel prerequisites take as long as the slowest one.
fn resolve_unlocks(rewards: &mut [Reward], waiting: &HashMap<&str, Vec<&str>>, now: DateTime<Utc>) {
    let mut available = HashMap::new();
    loop {
        let before = available.len();
        for reward in rewards.iter_mut() {
            let id = reward.drop_id.as_str();
            if available.contains_key(id) {
                continue;
            }
            if reward.claimed || reward.ready() {
                available.insert(id.to_owned(), now);
                continue;
            }
            if let Some(ids) = waiting.get(id) {
                let Some(start) = ids
                    .iter()
                    .try_fold(now, |at, id| Some(at.max(*available.get(*id)?)))
                else {
                    continue;
                };
                reward.unlock = Unlock::After(start);
            }
            if let Some(at) = reward.estimated_at(now)
                && reward.window.end.is_none_or(|end| at < end)
            {
                available.insert(id.to_owned(), at);
            }
        }
        // Missing, expired or circular prerequisites stay blocked.
        if available.len() == before {
            break;
        }
    }
}

impl Window {
    // A drop can occupy just one day of a longer campaign. Respect both limits.
    fn intersect(&self, item: &Value) -> Option<Self> {
        let mut window = self.clone();
        if !item["startAt"].is_null() {
            let start = item["startAt"].as_str()?.parse().ok()?;
            window.start = Some(self.start.map_or(start, |t| t.max(start)));
        }
        if !item["endAt"].is_null() {
            let end = item["endAt"].as_str()?.parse().ok()?;
            window.end = Some(self.end.map_or(end, |t| t.min(end)));
        }
        if matches!((window.start, window.end), (Some(a), Some(b)) if a >= b) {
            return None;
        }
        Some(window)
    }

    fn period(&self, status: Option<&str>, now: DateTime<Utc>) -> Option<Period> {
        match status {
            None | Some("ACTIVE" | "UPCOMING" | "EXPIRED" | "ENDED") => {}
            _ => return None,
        }
        if self.end.is_some_and(|end| now >= end) || matches!(status, Some("EXPIRED" | "ENDED")) {
            Some(Period::Past)
        } else if self.start.is_some_and(|start| start > now) || status == Some("UPCOMING") {
            Some(Period::Upcoming)
        } else {
            Some(Period::Current)
        }
    }
}

#[derive(Clone, Debug)]
pub struct Day {
    pub campaign: String,
    pub window: Window,
    pub period: Period,
    pub rewards: Vec<Reward>,
}

#[derive(Default)]
pub struct Catalogue {
    pub current: Vec<Campaign>,
    pub others: Vec<Day>,
}

#[derive(Clone)]
pub struct Campaign {
    pub id: String,
    pub name: String,
    pub game: String,
    pub slug: String,
    pub channels: Vec<String>,
    pub rewards: Vec<Reward>,
    pub active: bool,
}

pub fn normalize(name: &str) -> String {
    name.to_lowercase()
        .replace(['\'', '’'], "")
        .split(|c: char| !c.is_alphanumeric())
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("-")
}

fn list(value: &Value) -> &[Value] {
    value.as_array().map(Vec::as_slice).unwrap_or_default()
}

fn image_url(edge: &Value) -> Option<&str> {
    let url = edge["benefit"]["imageAssetURL"].as_str()?.trim();
    (!url.is_empty()).then_some(url)
}

fn reward_images(drop: &Value, detail: Option<&Value>) -> Vec<String> {
    let edges = list(&drop["benefitEdges"]);
    let fallback = detail.map(|d| list(&d["benefitEdges"])).unwrap_or_default();
    // Only supplement artwork. Keep the inventory's benefit order and claim state.
    let primary = if edges.is_empty() { fallback } else { edges };
    let mut seen = HashSet::new();
    primary
        .iter()
        .filter_map(|edge| {
            image_url(edge).or_else(|| {
                let benefit = &edge["benefit"];
                let key = if benefit["id"].is_string() {
                    "id"
                } else {
                    "name"
                };
                let value = benefit[key].as_str()?;
                fallback
                    .iter()
                    .find(|other| other["benefit"][key] == value)
                    .and_then(image_url)
            })
        })
        .filter(|url| seen.insert(*url))
        .map(str::to_owned)
        .collect()
}

fn reward_card(
    drop: &Value,
    detail: Option<&Value>,
    campaign: &str,
    window: &Window,
    required: u64,
    claimed: bool,
) -> Reward {
    let labels: Vec<_> = list(&drop["benefitEdges"])
        .iter()
        .filter_map(|e| e["benefit"]["name"].as_str())
        .collect();
    Reward {
        drop_id: drop["id"].as_str().unwrap_or_default().to_owned(),
        name: if labels.is_empty() {
            drop["name"]
                .as_str()
                .or(drop["id"].as_str())
                .unwrap_or("Награда")
                .into()
        } else {
            labels.join(", ")
        },
        campaign: campaign.to_owned(),
        window: window.clone(),
        image_urls: reward_images(drop, detail),
        current: if claimed {
            required
        } else {
            drop["self"]["currentMinutesWatched"]
                .as_u64()
                .unwrap_or_default()
                .min(required)
        },
        required,
        unlock: Unlock::Now,
        claimed,
        claim_id: None,
        needs_instance: false,
    }
}

fn unlocked(drop: &Value, claimed: &HashSet<&str>) -> bool {
    list(&drop["preconditionDrops"])
        .iter()
        .all(|p| p["id"].as_str().is_some_and(|id| claimed.contains(id)))
}

fn instance_id(drop: &Value) -> Option<&str> {
    drop["self"]["dropInstanceID"]
        .as_str()
        .filter(|id| !id.trim().is_empty())
}

// The end of viewing and the end of claiming need not coincide. Twitch still
// has to report an actual earned, unclaimed instance for the signed-in viewer.
fn assign_instance(
    drop: &Value,
    reward: &mut Reward,
    claimed: &HashSet<&str>,
    fallback: Option<&Value>,
) {
    if reward.claimed
        || reward.current < reward.required
        || drop["self"]["isClaimed"] != false
        || !unlocked(drop, claimed)
    {
        return;
    }
    reward.claim_id = instance_id(drop).map(str::to_owned);
    reward.needs_instance = reward.claim_id.is_none();
    if let Some(other) = fallback {
        supplement_instance(reward, other, claimed);
    }
}

// Only fill a missing ID. Never borrow progress from a cached detail.
fn supplement_instance(reward: &mut Reward, other: &Value, claimed: &HashSet<&str>) {
    let state = &other["self"];
    if !reward.needs_instance
        || other["id"] != reward.drop_id
        || (!state["isClaimed"].is_null() && state["isClaimed"] != false)
        || reward.window.intersect(other).is_none()
        || (!state["currentMinutesWatched"].is_null()
            && state["currentMinutesWatched"].as_u64().unwrap_or_default() < reward.required)
        || (!other["requiredMinutesWatched"].is_null()
            && other["requiredMinutesWatched"] != reward.required)
        || other["requiredSubs"].as_u64().unwrap_or_default() > 0
        || !unlocked(other, claimed)
    {
        return;
    }
    reward.claim_id = instance_id(other).map(str::to_owned);
    reward.needs_instance = reward.claim_id.is_none();
}

impl Day {
    pub fn fill_preview(&mut self, detail: &Value) {
        if !self.period.needs_preview(&self.rewards)
            || (!detail["id"].is_null() && detail["id"] != self.window.campaign_id)
        {
            return;
        }
        let Some(span) = self.window.intersect(detail) else {
            return;
        };
        let drops = list(&detail["timeBasedDrops"]);
        let claimed = drops
            .iter()
            .filter(|drop| drop["self"]["isClaimed"] == true)
            .filter_map(|drop| drop["id"].as_str())
            .collect();
        if !self.rewards.is_empty() {
            // The inventory sometimes lists a completed drop without an
            // instance. On expansion, match by drop ID, never by name.
            if detail["status"] != "UPCOMING" {
                for reward in self.rewards.iter_mut().filter(|r| r.needs_instance) {
                    if let Some(other) = drops.iter().find(|drop| drop["id"] == reward.drop_id) {
                        supplement_instance(reward, other, &claimed);
                    }
                }
            }
            return;
        }
        for drop in drops {
            let required = drop["requiredMinutesWatched"].as_u64().unwrap_or_default();
            if required == 0 || drop["requiredSubs"].as_u64().unwrap_or_default() > 0 {
                continue;
            }
            let Some(window) = span.intersect(drop) else {
                continue;
            };
            let mut reward = reward_card(
                drop,
                None,
                &self.campaign,
                &window,
                required,
                drop["self"]["isClaimed"] == true,
            );
            if self.period == Period::Past
                && detail["status"] != "UPCOMING"
                && drop["id"].is_string()
            {
                assign_instance(drop, &mut reward, &claimed, None);
            }
            self.rewards.push(reward);
        }
    }
}

pub(crate) fn within(item: &Value, at: DateTime<Utc>) -> bool {
    let time = |field: &str| item[field].as_str()?.parse::<DateTime<Utc>>().ok();
    (item["startAt"].is_null() || time("startAt").is_some_and(|start| start <= at))
        && (item["endAt"].is_null() || time("endAt").is_some_and(|end| at < end))
}

fn matches_game(game: &Value, target: &str) -> bool {
    !target.is_empty()
        && ["name", "displayName", "slug"].iter().any(|key| {
            game[*key]
                .as_str()
                .is_some_and(|value| normalize(value) == target)
        })
}

// Some inventory responses have receipts for campaigns that have disappeared
// from the catalogue. Only attribute them to a game with a verifiable match.
fn received_days(inventory: &Value, details: &[Value], slug: &str, now: DateTime<Utc>) -> Vec<Day> {
    let target = normalize(slug);
    let known: Vec<_> = list(&inventory["dropCampaignsInProgress"])
        .iter()
        .chain(details)
        .filter(|item| matches_game(&item["game"], &target))
        .collect();
    let mut days = std::collections::BTreeMap::new();
    let mut seen = HashSet::new();
    let today = now.with_timezone(&Local).date_naive();
    for entry in list(&inventory["gameEventDrops"]) {
        let (Some(id), Some(name), Some(at)) = (
            entry["id"].as_str(),
            entry["name"].as_str(),
            entry["lastAwardedAt"]
                .as_str()
                .and_then(|s| s.parse::<DateTime<Utc>>().ok()),
        ) else {
            continue;
        };
        let date = at.with_timezone(&Local).date_naive();
        if date >= today || name.is_empty() || !seen.insert((id, date)) {
            continue;
        }
        let game_id = entry["game"]["id"].as_str().or(entry["gameID"].as_str());
        let mut matched = matches_game(&entry["game"], &target)
            || game_id.is_some_and(|g| known.iter().any(|c| c["game"]["id"] == g));
        let already_shown = known.iter().any(|c| {
            list(&c["timeBasedDrops"]).iter().any(|d| {
                let related = list(&d["benefitEdges"])
                    .iter()
                    .any(|e| e["benefit"]["id"] == id);
                matched |= related;
                related && within(c, at) && within(d, at)
            })
        });
        if !matched || already_shown {
            continue;
        }
        let day = days.entry(date).or_insert_with(|| Day {
            campaign: format!("Инвентарь Twitch · {}", date.format("%d.%m.%Y")),
            window: Window {
                campaign_id: format!("inventory-{date}"),
                ..Default::default()
            },
            period: Period::Received,
            rewards: Vec::new(),
        });
        day.rewards.push(Reward {
            name: name.to_owned(),
            campaign: day.campaign.clone(),
            window: day.window.clone(),
            image_urls: entry["imageURL"]
                .as_str()
                .or(entry["imageAssetURL"].as_str())
                .filter(|url| !url.is_empty())
                .map(str::to_owned)
                .into_iter()
                .collect(),
            claimed: true,
            ..Default::default()
        });
    }
    days.into_values().rev().collect()
}

fn receipts(inventory: &Value) -> HashMap<&str, DateTime<Utc>> {
    list(&inventory["gameEventDrops"])
        .iter()
        .filter_map(|v| {
            Some((
                v["id"].as_str()?,
                v["lastAwardedAt"].as_str()?.parse().ok()?,
            ))
        })
        .collect()
}

/// Reuse the inventory response for all posters, without looking up each game.
/// No past days, future drops or image downloads are needed for this preview.
pub fn inventory_progress(data: &Value, now: DateTime<Utc>) -> HashMap<String, Vec<Reward>> {
    let inventory = &data["currentUser"]["inventory"];
    let awarded = receipts(inventory);
    let mut games = HashMap::<String, Vec<Reward>>::new();
    for item in list(&inventory["dropCampaignsInProgress"]) {
        let Some(name) = ["slug", "name", "displayName"]
            .iter()
            .filter_map(|key| item["game"][key].as_str())
            .find(|name| !name.trim().is_empty())
        else {
            continue;
        };
        if within(item, now)
            && let Some(c) = campaign(item, name, now, &awarded, None, &mut Vec::new())
            && !c.rewards.is_empty()
        {
            games.entry(c.slug).or_default().extend(c.rewards);
        }
    }
    games
}

pub fn catalogue(data: &Value, details: &[Value], slug: &str, now: DateTime<Utc>) -> Catalogue {
    let inventory = &data["currentUser"]["inventory"];
    let awarded = receipts(inventory);
    // Inventory is authoritative for progress. Preserve a campaign's detail
    // response separately so only matching drops may supply a missing ID.
    let current = list(&inventory["dropCampaignsInProgress"]);
    let mut result = Catalogue::default();
    for entry in current {
        let mut merged = entry.clone();
        let detail = details.iter().find(|d| d["id"] == entry["id"]);
        if let Some(detail) = detail {
            // The inventory can lag the dashboard at the start of a new day.
            // Require an explicit active status and a window that has opened.
            if merged["status"] == "UPCOMING"
                && detail["status"] == "ACTIVE"
                && detail["startAt"].is_string()
                && within(detail, now)
            {
                merged["status"] = detail["status"].clone();
                merged["startAt"] = detail["startAt"].clone();
            }
            for key in ["allow", "game", "startAt", "endAt", "status", "self"] {
                if merged[key].is_null() && !detail[key].is_null() {
                    merged[key] = detail[key].clone();
                }
            }
        }
        let detail_drops = detail
            .map(|d| list(&d["timeBasedDrops"]))
            .unwrap_or_default();
        if let Some(drops) = merged
            .get_mut("timeBasedDrops")
            .and_then(Value::as_array_mut)
        {
            for drop in drops {
                if let Some(other) = detail_drops.iter().find(|d| d["id"] == drop["id"]) {
                    for key in ["startAt", "endAt"] {
                        if drop[key].is_null() && !other[key].is_null() {
                            drop[key] = other[key].clone();
                        }
                    }
                }
            }
        }
        if let Some(c) = campaign(&merged, slug, now, &awarded, detail, &mut result.others) {
            result.current.push(c);
        }
    }
    for detail in details {
        if !current.iter().any(|i| i["id"] == detail["id"])
            && let Some(c) = campaign(detail, slug, now, &awarded, None, &mut result.others)
        {
            result.current.push(c);
        }
    }
    result.others.sort_by(|a, b| match (a.period, b.period) {
        (Period::Upcoming, Period::Upcoming) => a.window.start.cmp(&b.window.start),
        (Period::Past, Period::Past) => b.window.end.cmp(&a.window.end),
        _ => (a.period == Period::Past).cmp(&(b.period == Period::Past)),
    });
    result
        .others
        .extend(received_days(inventory, details, slug, now));
    result
}

fn campaign(
    item: &Value,
    target: &str,
    now: DateTime<Utc>,
    awarded: &HashMap<&str, DateTime<Utc>>,
    detail: Option<&Value>,
    others: &mut Vec<Day>,
) -> Option<Campaign> {
    let game = &item["game"];
    let title = game["displayName"]
        .as_str()
        .or(game["name"].as_str())
        .or(game["slug"].as_str())?;
    let slug = game["slug"]
        .as_str()
        .filter(|s| !s.is_empty())
        .map(str::to_lowercase)
        .unwrap_or_else(|| normalize(title));
    let target = normalize(target);
    if !matches_game(game, &target) {
        return None;
    }

    let status = item["status"].as_str();
    let span = Window {
        campaign_id: item["id"].as_str()?.into(),
        ..Default::default()
    }
    .intersect(item)?;
    let campaign_period = span.period(status, now)?;
    let allow = &item["allow"];
    let mut channels = Vec::new();
    if allow["isEnabled"] != false {
        for user in list(&allow["channels"]) {
            let login = user["name"].as_str().or(user["login"].as_str())?;
            channels.push(login.to_ascii_lowercase());
        }
    }
    let mut result = Campaign {
        id: span.campaign_id.clone(),
        name: item["name"].as_str().unwrap_or(title).into(),
        slug,
        game: title.into(),
        channels,
        rewards: Vec::new(),
        active: false,
    };
    let drops = list(&item["timeBasedDrops"]);
    let detail_drops = detail
        .map(|d| list(&d["timeBasedDrops"]))
        .unwrap_or_default();
    let active_detail = status == Some("ACTIVE")
        && detail.is_some_and(|d| {
            matches!(d["status"].as_str(), None | Some("ACTIVE")) && within(d, now)
        });
    let previous_days = others.len();
    // A prerequisite may precede the current window, or appear later in the array.
    let has_receipt = |drop: &Value| {
        let edges = list(&drop["benefitEdges"]);
        !edges.is_empty()
            && edges.iter().all(|edge| {
                edge["benefit"]["id"]
                    .as_str()
                    .and_then(|id| awarded.get(id))
                    .is_some_and(|at| within(item, *at) && within(drop, *at))
            })
    };
    // Several drops may grant the same benefit. A receipt identifies a
    // benefit, so prefer the explicit claim status of each individual drop.
    let is_claimed = |drop: &Value| {
        drop["self"]["isClaimed"]
            .as_bool()
            .unwrap_or_else(|| has_receipt(drop))
    };
    let claimed: HashSet<_> = drops
        .iter()
        .filter(|d| is_claimed(d))
        .filter_map(|drop| drop["id"].as_str())
        .collect();
    let missing = detail_drops
        .iter()
        .filter(|d| !drops.iter().any(|i| i["id"] == d["id"]));
    let prerequisites: HashSet<_> = drops
        .iter()
        .chain(missing.clone())
        .flat_map(|drop| list(&drop["preconditionDrops"]))
        .filter_map(|p| p["id"].as_str())
        .collect();
    let mut past_claimed = claimed.clone();
    past_claimed.extend(
        missing
            .clone()
            .filter(|d| is_claimed(d))
            .filter_map(|d| d["id"].as_str()),
    );
    let mut has_current_inventory = false;
    let mut waiting = HashMap::new();
    for (index, drop) in drops.iter().chain(missing).enumerate() {
        let Some(id) = drop["id"].as_str() else {
            continue;
        };
        let required = drop["requiredMinutesWatched"].as_u64().unwrap_or_default();
        if required == 0 || drop["requiredSubs"].as_u64().unwrap_or_default() > 0 {
            continue;
        }
        let Some(window) = span.intersect(drop) else {
            continue;
        };
        let period = window.period(status, now)?;
        // A dated drop can become current before it appears in inventory.
        // Only fill undated rows when inventory has no current cards at all.
        let supplemental = index >= drops.len();
        if supplemental
            && period == Period::Current
            && (!active_detail
                || (has_current_inventory && drop["startAt"].is_null() && drop["endAt"].is_null()))
        {
            continue;
        }
        let edges = list(&drop["benefitEdges"]);
        let linked = item["self"]["isAccountConnected"] != false
            || edges.iter().any(|e| {
                matches!(
                    e["benefit"]["distributionType"].as_str(),
                    Some("EMOTE" | "BADGE")
                )
            });
        let detail = detail_drops.iter().find(|d| d["id"] == id);
        let done = if period == Period::Current && !supplemental {
            claimed.contains(id)
        } else {
            past_claimed.contains(id)
        };
        let mut reward = reward_card(drop, detail, &result.name, &window, required, done);
        let useful =
            !edges.is_empty() || prerequisites.contains(id) || drop.get("benefitEdges").is_none();
        if period == Period::Current {
            // A cached schedule can start viewing, but cannot enable a
            // current claim until inventory confirms the new instance.
            if !supplemental {
                has_current_inventory = true;
                assign_instance(drop, &mut reward, &claimed, None);
            }
            let received = if supplemental {
                &past_claimed
            } else {
                &claimed
            };
            let prerequisites_met = unlocked(drop, received);
            if !linked || !useful {
                reward.unlock = Unlock::Blocked;
            } else if !prerequisites_met {
                reward.unlock = Unlock::Blocked;
                let ids = list(&drop["preconditionDrops"])
                    .iter()
                    .map(|p| p["id"].as_str().unwrap_or_default())
                    .filter(|id| !received.contains(id))
                    .collect();
                waiting.insert(id, ids);
            }
            result.active |= linked && useful && prerequisites_met && reward.current < required;
            result.rewards.push(reward);
            continue;
        }
        if period == Period::Past
            && status != Some("UPCOMING")
            && window.start.is_none_or(|s| s <= now)
        {
            assign_instance(drop, &mut reward, &past_claimed, detail);
        }
        if let Some(day) = others[previous_days..]
            .iter_mut()
            .find(|d| d.window == window)
        {
            day.rewards.push(reward);
        } else {
            others.push(Day {
                campaign: result.name.clone(),
                window,
                period,
                rewards: vec![reward],
            });
        }
    }
    if campaign_period != Period::Current && others.len() == previous_days && drops.is_empty() {
        others.push(Day {
            campaign: result.name.clone(),
            window: span,
            period: campaign_period,
            rewards: Vec::new(),
        });
    }
    if !waiting.is_empty() {
        resolve_unlocks(&mut result.rewards, &waiting, now);
    }
    result
        .rewards
        .sort_by_key(|r| (r.window.start, r.window.end));
    (campaign_period == Period::Current).then_some(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn parse(data: &Value, details: &[Value], slug: &str, now: DateTime<Utc>) -> Vec<Campaign> {
        catalogue(data, details, slug, now).current
    }

    fn now() -> DateTime<Utc> {
        "2026-04-02T00:00:00Z".parse().unwrap()
    }

    fn sample() -> Value {
        json!({
            "id":"a", "name":"Spring", "status":"ACTIVE",
            "game":{"displayName":"Baldur’s Gate 3","slug":"bg3"},
            "startAt":"2026-04-01T00:00:00Z", "endAt":"2026-04-03T00:00:00Z",
            "allow":{"channels":[{"name":"Test_TV"}]},
            "timeBasedDrops":[
                {"id":"second","requiredMinutesWatched":30,"preconditionDrops":[{"id":"first"}]},
                {"id":"first","requiredMinutesWatched":10,"benefitEdges":[{"benefit":{"id":"b","name":"Boots"}}],
                 "self":{"currentMinutesWatched":10,"isClaimed":false,"dropInstanceID":"claim"}},
                {"id":"not-timed","requiredMinutesWatched":0}
            ]
        })
    }

    #[test]
    fn match_category_and_time_exactly() {
        let data = json!({});
        let items = [sample()];
        let c = parse(&data, &items, "Baldur's Gate 3", now())
            .pop()
            .unwrap();
        assert_eq!(c.slug, "bg3");
        assert_eq!(c.channels, ["test_tv"]);
        assert!(parse(&data, &items, "bg", now()).is_empty());
        assert!(parse(&data, &items, "bg3", now() + chrono::Duration::days(1)).is_empty());
        assert!(parse(&data, &items, "bg3", now() - chrono::Duration::days(2)).is_empty());
    }

    #[test]
    fn inventory_progress_takes_precedence_and_other_campaigns_remain() {
        let mut fresh = sample();
        fresh["timeBasedDrops"][1]["self"]["currentMinutesWatched"] = json!(5);
        let data = json!({"currentUser":{"inventory":{"dropCampaignsInProgress":[fresh]}}});
        let mut other = sample();
        other["id"] = json!("b");
        let items = [sample(), other];
        let result = parse(&data, &items, "bg3", now());
        assert_eq!(result.len(), 2);
        assert_eq!(result[0].rewards[1].current, 5);
        assert!(result[0].rewards.iter().all(|r| r.claim_id.is_none()));
        assert_eq!(result[1].id, "b");
    }

    #[test]
    fn collects_unique_nonempty_benefit_images_in_order() {
        let mut item = sample();
        item["timeBasedDrops"][1]["benefitEdges"] = json!([
            {"benefit":{"imageAssetURL":"https://static-cdn.jtvnw.net/one.png"}},
            {"benefit":{"imageAssetURL":"  "}},
            {"benefit":{"imageAssetURL":null}},
            {"benefit":{"imageAssetURL":"https://static-cdn.jtvnw.net/two.jpeg"}},
            {"benefit":{"imageAssetURL":"https://static-cdn.jtvnw.net/one.png"}}
        ]);
        let c = parse(&json!({}), &[item], "bg3", now()).pop().unwrap();
        assert!(c.rewards[0].image_urls.is_empty());
        assert_eq!(
            c.rewards[1].image_urls,
            [
                "https://static-cdn.jtvnw.net/one.png",
                "https://static-cdn.jtvnw.net/two.jpeg",
            ]
        );
    }

    #[test]
    fn details_fill_missing_images_by_drop_and_benefit_id_only() {
        let mut fresh = sample();
        fresh["timeBasedDrops"][1]["self"]["currentMinutesWatched"] = json!(5);
        fresh["timeBasedDrops"][1]["benefitEdges"] = json!([
            {"benefit":{"id":"a","imageAssetURL":"inventory.png"}},
            {"benefit":{"id":"b"}}
        ]);
        let data = json!({"currentUser":{"inventory":{"dropCampaignsInProgress":[fresh]}}});
        let mut detail = sample();
        detail["timeBasedDrops"][0]["benefitEdges"] = json!([
            {"benefit":{"id":"b","imageAssetURL":"other-drop.png"}}
        ]);
        detail["timeBasedDrops"][1]["benefitEdges"] = json!([
            {"benefit":{"id":"b","imageAssetURL":"missing.png"}},
            {"benefit":{"id":"a","imageAssetURL":"stale.png"}}
        ]);
        detail["timeBasedDrops"].as_array_mut().unwrap().reverse();
        let c = parse(&data, &[detail], "bg3", now()).pop().unwrap();
        assert_eq!(c.rewards[0].image_urls, ["other-drop.png"]);
        assert_eq!(c.rewards[1].image_urls, ["inventory.png", "missing.png"]);
        assert_eq!(c.rewards[1].current, 5);
        assert_eq!(c.rewards[1].claim_id, None);
    }

    #[test]
    fn rejects_blank_and_locked_claim_ids_even_at_full_progress() {
        let mut item = sample();
        item["timeBasedDrops"][0]["self"] = json!({
            "isClaimed": false, "dropInstanceID": "locked", "currentMinutesWatched": 30
        });
        item["timeBasedDrops"][1]["self"]["dropInstanceID"] = json!(" ");
        let c = parse(&json!({}), &[item], "bg3", now()).pop().unwrap();
        assert!(c.rewards.iter().all(|r| r.claim_id.is_none()));
    }

    #[test]
    fn claim_unlocks_next_reward() {
        let mut data = json!({"currentUser":{"inventory":{"dropCampaignsInProgress":[sample()]}}});
        let c = parse(&data, &[], "bg3", now()).pop().unwrap();
        assert_eq!(c.rewards.len(), 2);
        assert_eq!(c.rewards[1].name, "Boots");
        assert!(c.rewards[1].ready() && !c.active);
        assert_eq!(c.rewards[0].claim_id, None);
        assert_eq!(c.rewards[1].claim_id.as_deref(), Some("claim"));
        let path = "/currentUser/inventory/dropCampaignsInProgress/0/timeBasedDrops/1/self";
        data.pointer_mut(path).unwrap()["currentMinutesWatched"] = json!(7);
        let c = parse(&data, &[], "bg3", now()).pop().unwrap();
        assert!(c.active && !c.rewards[1].ready());
        assert_eq!(c.rewards[1].current, 7);
        data.pointer_mut(path).unwrap()["isClaimed"] = json!(true);
        let c = parse(&data, &[], "bg3", now()).pop().unwrap();
        assert!(c.active && !c.rewards[1].ready() && c.rewards[1].claimed);
        assert_eq!(c.rewards[1].current, 10);
    }

    #[test]
    fn forecast_resolves_out_of_order_chains_without_summing_parallel_drops() {
        let mut item = sample();
        item["timeBasedDrops"] = json!([
            {"id":"final", "requiredMinutesWatched":5, "preconditionDrops":[{"id":"second"}]},
            {"id":"second", "requiredMinutesWatched":30, "preconditionDrops":[{"id":"a"},{"id":"b"}]},
            {"id":"a", "requiredMinutesWatched":10, "self":{"currentMinutesWatched":6}},
            {"id":"b", "requiredMinutesWatched":20, "self":{"currentMinutesWatched":13}},
            {"id":"loop", "requiredMinutesWatched":1, "preconditionDrops":[{"id":"loop"}]},
            {"id":"missing", "requiredMinutesWatched":1, "preconditionDrops":[{"id":"absent"}]}
        ]);
        let items = parse(&json!({}), &[item], "bg3", now());
        let rewards = &items[0].rewards;
        let minutes = |index: usize| {
            rewards[index]
                .estimated_at(now())
                .map(|at| (at - now()).num_minutes())
        };
        assert_eq!([minutes(2), minutes(3)], [Some(4), Some(7)]);
        assert_eq!([minutes(1), minutes(0)], [Some(37), Some(42)]);
        assert_eq!([minutes(4), minutes(5)], [None, None]);
        assert!(rewards.iter().all(|r| !r.ready() && !r.claimed));
    }

    #[test]
    fn forecast_does_not_unlock_a_chain_when_the_first_drop_expires_too_soon() {
        let mut item = sample();
        item["timeBasedDrops"][1]["self"]["currentMinutesWatched"] = json!(5);
        item["timeBasedDrops"][1]["endAt"] = json!("2026-04-02T00:05:00Z");
        let items = parse(&json!({}), &[item], "bg3", now());
        let second = items[0]
            .rewards
            .iter()
            .find(|r| r.drop_id == "second")
            .unwrap();
        assert_eq!(second.estimated_at(now()), None);
    }

    #[test]
    fn use_benefit_receipts_only_inside_the_campaign_window() {
        let mut item = sample();
        item["timeBasedDrops"][1]["self"] = Value::Null;
        item["allow"]["isEnabled"] = json!(false);
        let mut data = json!({"currentUser":{"inventory":{
            "dropCampaignsInProgress":[item],
            "gameEventDrops":[{"id":"b", "lastAwardedAt":"2026-04-01T12:00:00Z"}]
        }}});
        let c = parse(&data, &[], "bg3", now()).pop().unwrap();
        assert!(c.rewards[1].claimed && c.channels.is_empty());
        data["currentUser"]["inventory"]["gameEventDrops"][0]["lastAwardedAt"] =
            json!("2025-01-01T00:00:00Z");
        assert!(!parse(&data, &[], "bg3", now())[0].rewards[1].claimed);
    }
}

#[cfg(test)]
mod schedule_tests {
    use super::*;
    use serde_json::json;

    fn day(n: u8) -> DateTime<Utc> {
        format!("2026-04-{n:02}T00:00:00Z").parse().unwrap()
    }

    fn event(drops: Value) -> Value {
        json!({
            "id":"spring", "game":{"slug":"rust"}, "status":"ACTIVE",
            "startAt":day(1).to_rfc3339(), "endAt":day(4).to_rfc3339(),
            "timeBasedDrops":drops
        })
    }

    #[test]
    fn drop_windows_split_one_campaign_at_exact_day_boundary() {
        let item = event(json!([
            {"id":"old","requiredMinutesWatched":10,"endAt":day(2).to_rfc3339()},
            {"id":"now","requiredMinutesWatched":10,"startAt":day(2).to_rfc3339(),
             "endAt":day(3).to_rfc3339(),"self":{"currentMinutesWatched":6}},
            {"id":"next","requiredMinutesWatched":10,"startAt":day(3).to_rfc3339()},
            {"id":"bonus","requiredMinutesWatched":20,"startAt":day(3).to_rfc3339(),
             "endAt":day(5).to_rfc3339()}
        ]));
        let c = catalogue(&Value::Null, &[item], "rust", day(2));
        assert_eq!(c.current.len(), 1);
        assert!(c.current[0].active);
        let rewards = &c.current[0].rewards;
        assert_eq!(rewards.len(), 1);
        assert_eq!(rewards[0].current, 6);
        assert_eq!(rewards[0].window.start, Some(day(2)));
        assert_eq!(c.others.len(), 2);
        let past = c.others.iter().find(|d| d.period == Period::Past).unwrap();
        assert_eq!(past.window.end, Some(day(2)));
        assert_eq!(past.rewards[0].name, "old");
        let next = c
            .others
            .iter()
            .find(|d| d.period == Period::Upcoming)
            .unwrap();
        assert_eq!(next.window.start, Some(day(3)));
        assert_eq!(next.window.end, Some(day(4)));
        assert_eq!(next.rewards.len(), 2);
    }

    #[test]
    fn next_day_opens_before_inventory_includes_its_new_drop() {
        let item = event(json!([
            {"id":"old","requiredMinutesWatched":10,"endAt":day(2).to_rfc3339(),"self":{"isClaimed":true}}
        ]));
        let data = json!({"currentUser":{"inventory":{"dropCampaignsInProgress":[item]}}});
        let details = [event(json!([
            {"id":"new","requiredMinutesWatched":10,"startAt":day(2).to_rfc3339(),
             "preconditionDrops":[{"id":"old"}]},
            {"id":"undated","requiredMinutesWatched":20,
             "self":{"isClaimed":false,"currentMinutesWatched":20,"dropInstanceID":"cached"}}
        ]))];
        let before = catalogue(&data, &details, "rust", day(1));
        assert!(!before.current[0].active);
        assert_eq!(before.others[0].period, Period::Upcoming);
        let after = catalogue(&data, &details, "rust", day(2));
        assert!(after.current[0].active);
        assert_eq!(after.current[0].rewards.len(), 2);
        assert!(after.current[0].rewards.iter().all(|r| !r.ready()));
        assert_eq!(after.others[0].period, Period::Past);
    }

    #[test]
    fn dated_supplements_require_an_active_campaign_and_an_open_window() {
        let mut item =
            event(json!([{"id":"one","requiredMinutesWatched":10,"self":{"isClaimed":true}}]));
        item["status"] = json!("UPCOMING");
        item["startAt"] = json!(day(3).to_rfc3339());
        let data = json!({"currentUser":{"inventory":{"dropCampaignsInProgress":[item]}}});
        let mut detail = event(json!([
            {"id":"two","startAt":day(2).to_rfc3339(),"requiredMinutesWatched":10}
        ]));
        detail["startAt"] = json!(day(2).to_rfc3339());
        let details = std::slice::from_ref(&detail);
        assert!(catalogue(&data, details, "rust", day(1)).current.is_empty());
        let opened = catalogue(&data, details, "rust", day(2));
        assert!(opened.current[0].active);
        assert_eq!(opened.current[0].rewards.len(), 2);
        detail["status"] = json!("UPCOMING");
        assert!(
            catalogue(&data, &[detail], "rust", day(3))
                .current
                .is_empty()
        );
    }

    #[test]
    fn dashboard_summaries_belong_only_to_the_selected_game() {
        let items = [
            json!({"id":"a","status":"UPCOMING","game":{"slug":"rust"}}),
            json!({"id":"b","status":"EXPIRED","game":{"slug":"rust"}}),
            json!({"id":"c","status":"UPCOMING","game":{"slug":"rust-mobile"}}),
        ];
        let c = catalogue(&Value::Null, &items, "rust", day(2));
        assert!(c.current.is_empty());
        assert_eq!(c.others.len(), 2);
        assert!(c.others.iter().all(|d| d.rewards.is_empty()));
        assert!(c.others.iter().any(|d| d.period == Period::Past));
        assert!(c.others.iter().any(|d| d.period == Period::Upcoming));
    }

    #[test]
    fn upcoming_preview_cannot_enable_claims_or_duplicate_cards() {
        let summary = json!({"id":"next","game":{"slug":"rust"},"status":"UPCOMING"});
        let mut preview = catalogue(&Value::Null, &[summary], "rust", day(2))
            .others
            .pop()
            .unwrap();
        let detail = json!({"timeBasedDrops":[
            {"id":"item","requiredMinutesWatched":10,
             "self":{"isClaimed":false,"currentMinutesWatched":10,"dropInstanceID":"ignore"}},
            {"id":"paid","requiredMinutesWatched":20,"requiredSubs":1}
        ]});
        preview.fill_preview(&detail);
        preview.fill_preview(&detail);
        assert_eq!(preview.rewards.len(), 1);
        assert!(!preview.rewards[0].ready());
    }

    #[test]
    fn previous_receipts_stay_scoped_and_do_not_duplicate_known_drops() {
        let at = day(2).to_rfc3339();
        let data = json!({"currentUser":{"inventory":{"gameEventDrops":[
            {"id":"known","name":"Common","lastAwardedAt":at,"game":{"slug":"rust"}},
            {"id":"other","name":"Common","lastAwardedAt":at,"game":{"slug":"another-game"}},
            {"id":"unknown","name":"Common","lastAwardedAt":at},
            {"id":"earned","name":"Rare","lastAwardedAt":at,"game":{"slug":"rust"}}
        ]}}});
        let item = event(json!([{
            "id":"earlier","requiredMinutesWatched":10,
            "benefitEdges":[{"benefit":{"id":"known","name":"Common"}}]
        }]));
        let result = catalogue(&data, &[item], "rust", day(5));
        assert!(result.current.is_empty());
        assert_eq!(result.others.len(), 2);
        assert!(result.others[0].rewards[0].claimed);
        let received = &result.others[1];
        assert_eq!(received.period, Period::Received);
        assert_eq!(received.rewards.len(), 1);
        assert_eq!(received.rewards[0].name, "Rare");
        assert!(received.rewards[0].claimed && !received.rewards[0].ready());
    }

    #[test]
    fn only_earned_past_days_can_claim_without_changing_todays_inventory() {
        let today =
            event(json!([{"id":"now","requiredMinutesWatched":10,"self":{"isClaimed":true}}]));
        let data = json!({"currentUser":{"inventory":{"dropCampaignsInProgress":[today]}}});
        let stale = json!({"currentMinutesWatched":10,"isClaimed":false,"dropInstanceID":"stale"});
        let detail = event(json!([
            {"id":"now","requiredMinutesWatched":10,"self":stale},
            {"id":"unlisted","requiredMinutesWatched":10},
            {"id":"old","requiredMinutesWatched":10,"endAt":day(2).to_rfc3339(),
             "self":{"currentMinutesWatched":10,"isClaimed":false,"dropInstanceID":"yesterday"}},
            {"id":"next","requiredMinutesWatched":10,"startAt":day(3).to_rfc3339(),"self":stale}
        ]));
        let c = catalogue(&data, &[detail], "rust", day(2));
        assert!(!c.current[0].active);
        assert_eq!(c.current[0].rewards.len(), 1);
        assert!(c.current[0].rewards[0].claimed);
        assert_eq!(c.others.len(), 2);
        let past = c.others.iter().find(|d| d.period == Period::Past).unwrap();
        assert_eq!(past.rewards[0].claim_id.as_deref(), Some("yesterday"));
        let next = c
            .others
            .iter()
            .find(|d| d.period == Period::Upcoming)
            .unwrap();
        assert!(!next.rewards[0].ready());
    }

    #[test]
    fn expired_inventory_claims_need_actual_progress_and_a_matching_instance() {
        let mut item = event(json!([
            {"id":"earned","requiredMinutesWatched":10,
             "self":{"isClaimed":false,"currentMinutesWatched":10,"dropInstanceID":"direct"}},
            {"id":"missing","requiredMinutesWatched":10,
             "self":{"isClaimed":false,"currentMinutesWatched":10}},
            {"id":"partial","requiredMinutesWatched":10,
             "self":{"isClaimed":false,"currentMinutesWatched":9}},
            {"id":"stale","requiredMinutesWatched":10,
             "self":{"isClaimed":false,"currentMinutesWatched":10}},
            {"id":"unrelated","requiredMinutesWatched":10,
             "self":{"isClaimed":false,"currentMinutesWatched":10}}
        ]));
        item["status"] = json!("EXPIRED");
        let data = json!({"currentUser":{"inventory":{"dropCampaignsInProgress":[item]}}});
        let mut other =
            event(json!([{"id":"unrelated","self":{"dropInstanceID":"wrong-campaign"}}]));
        other["id"] = json!("other");
        let detail = event(json!([
            {"id":"partial","self":{"isClaimed":false,"currentMinutesWatched":10,"dropInstanceID":"old"}},
            {"id":"missing","self":{"isClaimed":false,"dropInstanceID":"matched"}},
            {"id":"stale","self":{"isClaimed":true,"dropInstanceID":"already-claimed"}},
            {"id":"earned","self":{"dropInstanceID":"superseded"}}
        ]));
        let c = catalogue(&data, &[other, detail], "rust", day(5));
        assert!(c.current.is_empty());
        let past = c
            .others
            .iter()
            .find(|d| d.window.campaign_id == "spring")
            .unwrap();
        assert_eq!(past.rewards[0].claim_id.as_deref(), Some("direct"));
        assert_eq!(past.rewards[1].claim_id.as_deref(), Some("matched"));
        assert!(past.rewards[2..].iter().all(|r| !r.ready()));
    }

    #[test]
    fn expanding_a_past_day_fills_only_the_matching_missing_instance() {
        let item = event(json!([
            {"id":"one","requiredMinutesWatched":10,"benefitEdges":[{"benefit":{"id":"common"}}],
             "self":{"isClaimed":true}},
            {"id":"two","requiredMinutesWatched":20,"benefitEdges":[{"benefit":{"id":"common"}}],
             "self":{"isClaimed":false,"currentMinutesWatched":20}}
        ]));
        let data = json!({"currentUser":{"inventory":{
            "dropCampaignsInProgress":[item],
            "gameEventDrops":[{"id":"common","lastAwardedAt":day(2).to_rfc3339()}]
        }}});
        let mut past = catalogue(&data, &[], "rust", day(5)).others.remove(0);
        assert!(past.period.needs_preview(&past.rewards));
        assert!(past.rewards[0].claimed);
        assert!(!past.rewards[1].ready() && !past.rewards[1].claimed);
        let detail = event(json!([
            {"id":"two","self":{"dropInstanceID":"second","isClaimed":false}},
            {"id":"one","self":{"dropInstanceID":"first","isClaimed":false}}
        ]));
        past.fill_preview(&detail);
        assert_eq!(past.rewards.len(), 2);
        assert!(!past.rewards[0].ready());
        assert_eq!(past.rewards[1].claim_id.as_deref(), Some("second"));
        assert!(!past.period.needs_preview(&past.rewards));
    }

    #[test]
    fn past_preview_checks_campaign_prerequisites_and_earned_state() {
        let summary = json!({"id":"spring","game":{"slug":"rust"},"status":"ENDED"});
        let mut preview = catalogue(&Value::Null, &[summary], "rust", day(5))
            .others
            .pop()
            .unwrap();
        let complete =
            json!({"currentMinutesWatched":10,"isClaimed":false,"dropInstanceID":"earned"});
        let mut detail = event(json!([
            {"id":"ok","requiredMinutesWatched":10,"preconditionDrops":[{"id":"first"}],"self":complete},
            {"id":"first","requiredMinutesWatched":10,"self":{"isClaimed":true}},
            {"id":"locked","requiredMinutesWatched":10,"preconditionDrops":[{"id":"ok"}],"self":complete},
            {"id":"partial","requiredMinutesWatched":30,"self":complete},
            {"id":"unknown","requiredMinutesWatched":10,
             "self":{"currentMinutesWatched":10,"dropInstanceID":"unknown"}},
            {"id":"blank","requiredMinutesWatched":10,
             "self":{"isClaimed":false,"currentMinutesWatched":10,"dropInstanceID":" "}}
        ]));
        detail["id"] = json!("wrong");
        preview.fill_preview(&detail);
        assert!(preview.rewards.is_empty());
        detail["id"] = json!("spring");
        preview.fill_preview(&detail);
        assert_eq!(preview.rewards.len(), 6);
        assert_eq!(preview.rewards[0].claim_id.as_deref(), Some("earned"));
        assert!(preview.rewards[1..].iter().all(|r| !r.ready()));
    }
}
