//! Games farmed before, kept with their cover so the sidebar can list them at launch.
use std::{
    collections::HashSet,
    sync::mpsc::{self, Receiver, TryRecvError},
};

use eframe::egui::Context;
use serde::{Deserialize, Serialize};

use crate::search::{Game, Search};

const MAX: usize = 12;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Entry {
    pub name: String,
    pub slug: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cover: Option<String>,
}

impl Entry {
    // The file may come from an older version or have been edited by hand.
    fn valid(&self) -> bool {
        !self.name.trim().is_empty()
            && self.name.len() <= 200
            && !self.name.contains(char::is_control)
            && !self.slug.is_empty()
            && self.slug.len() <= 200
            && self.slug.chars().all(|c| c.is_alphanumeric() || c == '-')
            && self.cover.as_ref().is_none_or(|url| url.len() <= 4096)
    }
}

impl From<&Entry> for Game {
    fn from(entry: &Entry) -> Self {
        Self {
            name: entry.name.clone(),
            slug: entry.slug.clone(),
            cover_url: entry.cover.clone(),
        }
    }
}

#[derive(Default)]
pub(super) struct Games {
    pub list: Vec<Entry>,
    lookup: Option<(String, Receiver<Option<Game>>)>,
    asked: HashSet<String>,
}

impl Games {
    pub fn restore(entries: Vec<Entry>) -> Self {
        let mut seen = HashSet::new();
        let list = entries
            .into_iter()
            .filter(|entry| entry.valid() && seen.insert(entry.slug.clone()))
            .take(MAX)
            .collect();
        Self {
            list,
            ..Default::default()
        }
    }

    pub fn get(&self, slug: &str) -> Option<&Entry> {
        self.list.iter().find(|entry| entry.slug == slug)
    }

    /// New games go on top. Known ones keep their place, so rows don't jump on a click.
    pub fn add(&mut self, game: Game) {
        if let Some(entry) = self.list.iter_mut().find(|entry| entry.slug == game.slug) {
            if game.cover_url.is_some() {
                entry.name = game.name;
                entry.cover = game.cover_url;
            }
            return;
        }
        let entry = Entry {
            name: title(&game),
            slug: game.slug,
            cover: game.cover_url,
        };
        if entry.valid() {
            self.list.insert(0, entry);
            self.list.truncate(MAX);
        }
    }

    pub fn remove(&mut self, slug: &str) {
        self.list.retain(|entry| entry.slug != slug);
    }

    /// Find covers for games typed by hand or saved by an older version.
    /// One anonymous request at a time and one attempt per game and launch.
    pub fn poll(&mut self, ctx: &Context, search: &Search) {
        if let Some((slug, rx)) = &self.lookup {
            let found = match rx.try_recv() {
                Ok(game) => game,
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => None,
            };
            // The game may have been removed meanwhile, so don't add it back.
            if let Some(game) = found
                && let Some(entry) = self.list.iter_mut().find(|entry| entry.slug == *slug)
            {
                entry.name = game.name;
                entry.cover = game.cover_url;
                ctx.request_repaint();
            }
            self.lookup = None;
        }
        let Some(entry) = self
            .list
            .iter()
            .find(|entry| entry.cover.is_none() && !self.asked.contains(&entry.slug))
        else {
            return;
        };
        let (slug, name) = (entry.slug.clone(), entry.name.clone());
        self.asked.insert(slug.clone());
        let (tx, rx) = mpsc::channel();
        self.lookup = Some((slug.clone(), rx));
        let search = search.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let games = search.games(&name).unwrap_or_default();
            let _ = tx.send(games.into_iter().find(|game| game.slug == slug));
            ctx.request_repaint();
        });
    }
}

/// A pasted link has no name yet, so make one from its last part until Twitch replies.
pub(super) fn title(game: &Game) -> String {
    if !game.name.contains("://") {
        return game.name.clone();
    }
    let words = game.slug.replace('-', " ");
    let mut chars = words.trim().chars();
    chars
        .next()
        .into_iter()
        .flat_map(char::to_uppercase)
        .chain(chars)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn game(name: &str, slug: &str, cover: Option<&str>) -> Game {
        Game {
            name: name.into(),
            slug: slug.into(),
            cover_url: cover.map(str::to_owned),
        }
    }

    #[test]
    fn keeps_order_adds_new_games_on_top_and_fills_in_covers() {
        let mut games = Games::default();
        games.add(game("Rust", "rust", None));
        games.add(game("Dota 2", "dota-2", None));
        games.add(game("rust", "rust", None));
        let slugs = |games: &Games| {
            games
                .list
                .iter()
                .map(|e| e.slug.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(slugs(&games), ["dota-2", "rust"]);
        assert_eq!(games.get("rust").unwrap().name, "Rust");
        games.add(game("Rust", "rust", Some("https://cdn/rust.jpg")));
        assert_eq!(
            games.get("rust").unwrap().cover.as_deref(),
            Some("https://cdn/rust.jpg")
        );
        assert_eq!(slugs(&games), ["dota-2", "rust"]);
        games.remove("dota-2");
        assert_eq!(slugs(&games), ["rust"]);
        for i in 0..20 {
            games.add(game("Game", &format!("game-{i}"), None));
        }
        assert_eq!(games.list.len(), MAX);
        assert_eq!(games.list[0].slug, "game-19");
    }

    #[test]
    fn restores_only_sound_unique_entries_and_names_links_by_their_slug() {
        let entry = |name: &str, slug: &str| Entry {
            name: name.into(),
            slug: slug.into(),
            cover: None,
        };
        let games = Games::restore(vec![
            entry("Rust", "rust"),
            entry("Rust again", "rust"),
            entry(" ", "blank"),
            entry("Line\nbreak", "line"),
            entry("Path", "../login"),
            entry("Dots", "dots-2013"),
        ]);
        let names: Vec<_> = games.list.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["Rust", "Dots"]);

        let mut games = Games::default();
        games.add(game(
            "https://www.twitch.tv/directory/category/escape-from-tarkov",
            "escape-from-tarkov",
            None,
        ));
        assert_eq!(games.list[0].name, "Escape from tarkov");
        let saved = serde_json::to_string(&games.list).unwrap();
        assert!(!saved.contains("cover"));
        assert_eq!(
            serde_json::from_str::<Vec<Entry>>(&saved).unwrap(),
            games.list
        );
    }
}
