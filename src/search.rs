//! Small anonymous requests for Twitch game names. The lookup has no OAuth credentials.
use anyhow::{Context, Result, ensure};
use reqwest::blocking::Client;
use serde_json::{Value, json};
use std::{io::Read, time::Duration};

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Game {
    pub name: String,
    pub slug: String,
}

#[derive(Clone)]
pub struct Search {
    pub http: Client,
    pub client_id: String,
}

const QUERY: &str = r#"
query GameNames($text: String!) {
    searchSuggestions(queryFragment: $text, withOfflineChannelContent: false) {
        edges { node { content { ... on SearchSuggestionCategory { game { displayName name slug } } } } }
    }
    searchFor(userQuery: $text, platform: "web") {
        games { edges { item { ... on Game { displayName name slug } } } }
    }
}"#;

impl Search {
    pub fn games(&self, text: &str) -> Result<Vec<Game>> {
        let res = self
            .http
            .post("https://gql.twitch.tv/gql")
            .header("Client-Id", &self.client_id)
            .timeout(Duration::from_secs(4))
            .json(&json!({"operationName":"GameNames","query":QUERY,"variables":{"text":text}}))
            .send()?
            .error_for_status()?;
        let body: Value = serde_json::from_reader(res.take(256 * 1024))?;
        ensure!(
            body["errors"].as_array().is_none_or(Vec::is_empty),
            "Twitch отклонил запрос поиска категорий"
        );
        let mut games = parse(&body["data"], text)?;
        games.truncate(8);
        Ok(games)
    }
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
    let mut games = Vec::new();
    for item in suggestions.chain(edges.iter().map(|v| &v["item"])) {
        let Some(name) = ["displayName", "name"]
            .into_iter()
            .filter_map(|k| item[k].as_str().map(str::trim))
            .find(|s| !s.is_empty() && s.len() <= 200 && !s.contains(char::is_control))
        else {
            continue;
        };
        let Some(slug) = item["slug"].as_str() else {
            continue;
        };
        if slug.is_empty()
            || slug.len() > 160
            || !slug.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
            || games.iter().any(|g: &Game| g.slug == slug)
        {
            continue;
        }
        games.push(Game {
            name: name.into(),
            slug: slug.into(),
        });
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
}
