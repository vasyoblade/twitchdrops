//! Anonymous Twitch category and channel search.
use crate::twitch::{Channel, channel_profile, valid_login};
use anyhow::{Context, Result, ensure};
use reqwest::blocking::Client;
use serde_json::{Value, json};
use std::{io::Read, time::Duration};

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Game {
    pub name: String,
    pub slug: String,
    #[serde(skip)]
    pub cover_url: Option<String>,
}

impl Game {
    pub(crate) fn from_twitch(item: &Value, slug: &str) -> Option<Self> {
        let name = ["displayName", "name"]
            .into_iter()
            .filter_map(|k| item[k].as_str().map(str::trim))
            .find(|s| !s.is_empty() && s.len() <= 200 && !s.contains(char::is_control))?;
        if slug.len() > 160
            || !slug.bytes().any(|b| b.is_ascii_alphanumeric())
            || !slug.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        {
            return None;
        }
        let cover_url = item["boxArtURL"]
            .as_str()
            .filter(|s| {
                s.len() <= 4096
                    && s.strip_prefix("https://static-cdn.jtvnw.net/ttv-boxart/")
                        .is_some_and(|file| {
                            !file.contains(['/', '\\', '?', '#'])
                                && !file.contains(char::is_control)
                                && (file.ends_with(".jpg") || file.ends_with(".png"))
                        })
            })
            .map(str::to_owned);
        Some(Self {
            name: name.into(),
            slug: slug.into(),
            cover_url,
        })
    }
}

#[derive(Clone)]
pub struct Search {
    pub http: Client,
    pub client_id: String,
}

const QUERY: &str = r#"
query GameNames($text: String!) {
    searchSuggestions(queryFragment: $text, withOfflineChannelContent: false) {
        edges { node { content { ... on SearchSuggestionCategory { game { displayName name slug __ART__ } } } } }
    }
    searchFor(userQuery: $text, platform: "web") {
        games { edges { item { ... on Game { displayName name slug __ART__ } } } }
    }
}"#;

const CHANNELS: &str = r#"
query ChannelNames($text: String!) {
    searchFor(userQuery: $text, platform: "web") {
        channels { edges { item { ... on User {
            id login displayName profileImageURL(width: 70)
            stream { viewersCount game { displayName } }
        } } } }
    }
}"#;

impl Search {
    pub fn games(&self, text: &str) -> Result<Vec<Game>> {
        let mut body = self.query(text, "boxArtURL(width: 54, height: 72)")?;
        // Keep text autocomplete usable if Twitch rejects the optional artwork field.
        if let Some(errors) = body["errors"].as_array()
            && !errors.is_empty()
            && errors.iter().all(|e| e.to_string().contains("boxArtURL"))
            && !body["data"]["searchFor"]["games"]["edges"].is_array()
        {
            body = self.query(text, "")?;
        }
        ensure!(
            body["errors"].as_array().is_none_or(Vec::is_empty)
                || body["data"]["searchFor"]["games"]["edges"].is_array(),
            "Twitch отклонил запрос поиска категорий"
        );
        let mut games = parse(&body["data"], text)?;
        games.truncate(8);
        Ok(games)
    }

    fn query(&self, text: &str, art: &str) -> Result<Value> {
        self.request("GameNames", &QUERY.replace("__ART__", art), text)
    }

    pub fn channels(&self, fragment: &str) -> Result<Vec<Channel>> {
        // Never send a pasted URL, URL parameters or the rest of a pool to Twitch.
        ensure!(
            valid_login(fragment) && fragment.len() >= 2,
            "Проверьте имя канала"
        );
        let body = self.request("ChannelNames", CHANNELS, fragment)?;
        parse_channels(&body["data"], fragment)
    }

    fn request(&self, name: &str, query: &str, text: &str) -> Result<Value> {
        let res = self
            .http
            .post("https://gql.twitch.tv/gql")
            .header("Client-Id", &self.client_id)
            .timeout(Duration::from_secs(4))
            .json(&json!({"operationName":name,"query":query,"variables":{"text":text}}))
            .send()?
            .error_for_status()?;
        Ok(serde_json::from_reader(res.take(256 * 1024))?)
    }
}

fn parse_channels(data: &Value, query: &str) -> Result<Vec<Channel>> {
    let edges = data["searchFor"]["channels"]["edges"]
        .as_array()
        .context("Нет списка каналов Twitch")?;
    let query = query.to_ascii_lowercase();
    let mut seen = std::collections::HashSet::new();
    Ok(edges
        .iter()
        .filter_map(|edge| {
            let user = &edge["item"];
            channel_profile(user, &user["stream"])
        })
        .filter(|c| c.login.contains(&query) && seen.insert(c.login.clone()))
        .take(20)
        .collect())
}

fn parse(data: &Value, text: &str) -> Result<Vec<Game>> {
    let suggestions = data["searchSuggestions"]["edges"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|v| &v["node"]["content"]["game"]);
    let edges = data["searchFor"]["games"]["edges"]
        .as_array()
        .context("Нет списка категорий Twitch")?;
    let mut games: Vec<Game> = Vec::new();
    for item in suggestions.chain(edges.iter().map(|v| &v["item"])) {
        let Some(game) = item["slug"]
            .as_str()
            .and_then(|slug| Game::from_twitch(item, slug))
        else {
            continue;
        };
        if let Some(existing) = games.iter_mut().find(|g| g.slug == game.slug) {
            if existing.cover_url.is_none() {
                existing.cover_url = game.cover_url;
            }
            continue;
        }
        games.push(game);
    }
    let key = text.trim().to_lowercase();
    games.sort_by_key(|g| {
        let name = g.name.to_lowercase();
        if name == key {
            0
        } else if name.starts_with(&key) {
            1
        } else if name.contains(&key) {
            2
        } else {
            3
        }
    });
    Ok(games)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn anonymous_channels_include_offline_logins_and_optional_profile_metadata() {
        let user = json!({"id":"1", "login":"foo", "displayName":"FoO", "profileImageURL":"https://static-cdn.jtvnw.net/avatar.png",
            "stream":{"viewersCount":170, "game":{"displayName":"Rust"}}});
        let results = parse_channels(
            &json!({"searchFor":{"channels":{"edges":[
                {"item":user},{"item":user}, {"item":{"id":"2","login":"food","stream":null}},
                {"item":{"id":"3","login":"foo.invalid"}}, {"item":{"id":"4","login":"other"}}
            ]}}}),
            "FO",
        )
        .unwrap();
        assert_eq!(results.len(), 2);
        assert!(results[0].live);
        assert_eq!(results[0].login, "foo");
        assert_eq!(results[0].display_name.as_deref(), Some("FoO"));
        assert_eq!(results[0].viewers, 170);
        assert_eq!(results[0].game.as_deref(), Some("Rust"));
        assert_eq!(
            results[0].avatar_url.as_deref(),
            Some("https://static-cdn.jtvnw.net/avatar.png")
        );
        assert!(!results[1].live);
        assert!(results[1].avatar_url.is_none());
        assert!(parse_channels(&Value::Null, "foo").is_err());
    }

    #[test]
    fn cover_art_is_optional_merged_by_slug_and_never_persisted() {
        let url = "https://static-cdn.jtvnw.net/ttv-boxart/491931_IGDB-54x72.jpg";
        let other = "https://static-cdn.jtvnw.net/ttv-boxart/380978759_IGDB-54x72.jpg";
        let data = json!({
            "searchSuggestions": {"edges": [
                {"node":{"content":{"game":{"slug":"eft","name":"Tarkov","boxArtURL":null}}}},
                {"node":{"content":{"game":{"slug":"arena","name":"Tarkov: Arena","boxArtURL":other}}}}
            ]},
            "searchFor": {"games":{"edges":[
                {"item":{"slug":"eft","name":"Tarkov","boxArtURL":url}},
                {"item":{"slug":"other","name":"Other","boxArtURL":"https://example.org/image.png"}}
            ]}}
        });
        let games = parse(&data, "Tarkov").unwrap();
        assert_eq!(games.len(), 3);
        assert_eq!(games[0].cover_url.as_deref(), Some(url));
        assert_eq!(games[1].cover_url.as_deref(), Some(other));
        assert!(games[2].cover_url.is_none());
        let saved = serde_json::to_value(&games[0]).unwrap();
        assert_eq!(saved, json!({"name":"Tarkov","slug":"eft"}));
        assert!(
            serde_json::from_value::<Game>(saved)
                .unwrap()
                .cover_url
                .is_none()
        );
    }
    #[test]
    fn names_and_slugs() {
        let data = json!([
          {"item":{"name":"Test","slug":"test"}},
          {"item":{"name":"Test duplicate","slug":"test"}},
          {"item":{"displayName":"Dota 2","slug":"dota-2"}},
          {"item":{"name":"Wrong URL","slug":"../login"}}, {"item":null}]);
        let games = parse(&json!({"searchFor":{"games":{"edges":data}}}), "t").unwrap();
        assert_eq!(games.len(), 2);
        assert_eq!(games[1].name, "Dota 2");
        assert!(parse(&Value::Null, "dot").is_err());
        assert!(
            parse(&json!({"searchFor":{"games":{"edges":[]}}}), "dot")
                .unwrap()
                .is_empty()
        );
    }
    #[test]
    #[ignore = "Проверка публичного поиска Twitch без входа"]
    fn twitch_search() -> Result<()> {
        let api = crate::api::Api::new(&std::env::temp_dir(), crate::api::TV_CLIENT_ID.into())?;
        for (query, slug) in [("dot", "dota-2"), ("rus", "rust")] {
            let games = api.search().games(query)?;
            println!("{query} → {games:?}");
            assert!(games.iter().any(|game| game.slug == slug));
        }
        Ok(())
    }

    #[test]
    #[ignore = "Проверка публичного поиска каналов и аватаров Twitch без входа"]
    fn twitch_channel_search() -> Result<()> {
        let api = crate::api::Api::new(&std::env::temp_dir(), crate::api::TV_CLIENT_ID.into())?;
        let matches = api.search().channels("dundu")?;
        assert!(matches.iter().any(|c| {
            c.login.starts_with("dundu")
                && c.avatar_url
                    .as_deref()
                    .is_some_and(|url| url.starts_with("https://static-cdn.jtvnw.net/"))
        }));
        Ok(())
    }
}
