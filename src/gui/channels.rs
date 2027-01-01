//! Per-game channel preferences. Twitch requests stay on the engine thread.
use std::collections::BTreeMap;

use eframe::egui::{self, Context, Modal, Rect, ScrollArea, TextEdit, Ui, vec2};
use serde::{Deserialize, Serialize};

use super::{
    CORAL, Command, Icon, MUTED, Snapshot, TWITCH_LINE, TWITCH_PANEL, WHITE, session, text, title,
    widgets::{self, Tone},
};
use crate::{engine::ChannelChoice, twitch};

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
enum Mode {
    #[default]
    Auto,
    Pool,
    Manual,
}

/// Switching to a single streamer must leave the saved pool intact.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
pub(super) struct Preference {
    mode: Mode,
    pool: String,
    manual: String,
}

pub(super) type Choices = BTreeMap<String, Preference>;

#[derive(Default)]
pub(super) struct Channels {
    pub(super) choices: Choices,
    editor: Option<(String, Preference)>,
    request_list: bool,
}

fn login(input: &str) -> Option<String> {
    let input = input.trim();
    if input.contains("://") {
        let url = url::Url::parse(input).ok()?;
        if url.scheme() != "https"
            || !matches!(
                url.host_str(),
                Some("www.twitch.tv" | "twitch.tv" | "m.twitch.tv")
            )
            || !url.username().is_empty()
            || url.password().is_some()
            || url.port().is_some()
        {
            return None;
        }
        let name = url.path().strip_prefix('/')?.trim_end_matches('/');
        return twitch::valid_login(name).then(|| name.to_ascii_lowercase());
    }
    let name = input.strip_prefix('@').unwrap_or(input);
    twitch::valid_login(name).then(|| name.to_ascii_lowercase())
}

fn pool(input: &str) -> Result<Vec<String>, &'static str> {
    let mut names = Vec::new();
    for user in input
        .split(|c: char| c.is_whitespace() || c == ',' || c == ';')
        .filter(|name| !name.is_empty())
    {
        let name = login(user).ok_or("Проверьте логины или ссылки на каналы Twitch")?;
        if !names.contains(&name) {
            names.push(name);
        }
    }
    Ok(names)
}

impl Preference {
    fn choice(&self) -> Result<ChannelChoice, &'static str> {
        match self.mode {
            Mode::Auto => Ok(ChannelChoice::Auto),
            Mode::Pool => {
                let names = pool(&self.pool)?;
                if names.is_empty() {
                    return Err("Добавьте хотя бы один канал");
                }
                Ok(ChannelChoice::Pool(names))
            }
            Mode::Manual => login(&self.manual)
                .map(ChannelChoice::Manual)
                .ok_or("Укажите логин или ссылку на канал Twitch"),
        }
    }

    fn pick(&mut self, name: &str) {
        if self.mode == Mode::Pool {
            if let Ok(mut names) = pool(&self.pool) {
                if names.iter().any(|n| n == name) {
                    names.retain(|n| n != name);
                } else {
                    names.push(name.into());
                }
                self.pool = names.join(", ");
            }
        } else {
            self.mode = Mode::Manual;
            self.manual = name.into();
        }
    }

    fn controls(&mut self, ui: &mut Ui) -> Result<ChannelChoice, &'static str> {
        ui.horizontal(|ui| {
            for (mode, label) in [
                (Mode::Auto, "Авто"),
                (Mode::Pool, "Мой пул"),
                (Mode::Manual, "Вручную"),
            ] {
                let tone = if self.mode == mode {
                    Tone::Twitch
                } else {
                    Tone::Stop
                };
                if widgets::button(ui, tone, None, label, vec2(139., 30.)).clicked() {
                    self.mode = mode;
                }
            }
        });

        let description = match self.mode {
            Mode::Auto => "Drops выберет эфир с наградами и сменит его при отключении.",
            Mode::Pool => "Только каналы из списка. Если все офлайн, Drops подождёт.",
            Mode::Manual => "Только этот канал. Drops дождётся эфира с наградами по игре.",
        };
        ui.label(text(description, 13., MUTED));
        let field = match self.mode {
            Mode::Auto => None,
            Mode::Pool => Some((&mut self.pool, "Логины через запятую")),
            Mode::Manual => Some((&mut self.manual, "Логин или ссылка на канал Twitch")),
        };
        if let Some((input, hint)) = field {
            ui.add(
                TextEdit::singleline(input)
                    .hint_text(hint)
                    .char_limit(1200)
                    .desired_width(f32::INFINITY)
                    .margin(8),
            );
        }
        let choice = self.choice();
        if let Err(reason) = choice {
            ui.label(text(reason, 12., CORAL));
        }
        choice
    }
    fn suggestions(
        &mut self,
        ui: &mut Ui,
        state: &Snapshot,
        choice: &Result<ChannelChoice, &'static str>,
    ) {
        ScrollArea::vertical()
            .max_height(120.)
            .auto_shrink([false, false])
            .show(ui, |ui| match &state.channel_list {
                Some(Ok(list)) if !list.is_empty() => {
                    ui.spacing_mut().item_spacing.y = 2.;
                    for channel in list.iter() {
                        let picked = match choice {
                            Ok(ChannelChoice::Manual(name)) => *name == channel.login,
                            Ok(ChannelChoice::Pool(names)) => names.contains(&channel.login),
                            _ => false,
                        };
                        let label = format!(
                            "{}  ·  {} зр.",
                            channel.login,
                            session::grouped(channel.viewers)
                        );
                        if ui
                            .add_sized(
                                [ui.available_width(), 30.],
                                egui::Button::selectable(picked, label),
                            )
                            .clicked()
                        {
                            self.pick(&channel.login);
                        }
                    }
                }
                Some(Ok(_)) => {
                    ui.label(text("Подходящих эфиров пока нет", 13., MUTED));
                }
                Some(Err(error)) => {
                    ui.label(text(error, 13., CORAL));
                }
                None => {
                    ui.label(text("Ищу эфиры…", 13., MUTED));
                }
            });
    }
    fn apply(&mut self, choice: &ChannelChoice) {
        match choice {
            ChannelChoice::Auto => self.mode = Mode::Auto,
            ChannelChoice::Pool(names) => {
                self.mode = Mode::Pool;
                self.pool = names.join(", ");
            }
            ChannelChoice::Manual(name) => {
                self.mode = Mode::Manual;
                self.manual.clone_from(name);
            }
        }
    }
}

impl Channels {
    /// Attach the saved selection to the start command atomically so that a
    /// restored session never briefly watches an automatic channel first.
    pub(super) fn prepare(&self, command: Command) -> Command {
        if let Command::Start {
            ref category,
            claim,
        } = command
            && let Ok(slug) = twitch::category(category)
            && let Some(saved) = self.choices.get(&slug)
            && let Ok(choice) = saved.choice()
            && choice != ChannelChoice::Auto
        {
            return Command::StartWithChannels {
                category: category.clone(),
                claim,
                choice,
            };
        }
        command
    }

    pub(super) fn button(&mut self, ui: &mut Ui, state: &Snapshot) -> Rect {
        let saved = self.choices.get(&state.slug);
        let mode = match saved.map(|p| p.mode).unwrap_or_default() {
            Mode::Auto => "Автовыбор",
            Mode::Pool => "Мой пул",
            Mode::Manual => "Вручную",
        };
        let label = if state.channel.is_some() {
            "Сменить"
        } else {
            "Каналы"
        };
        let button = widgets::button(ui, Tone::Stop, None, label, vec2(0., 28.))
            .on_hover_text(format!("Выбор стримера · {mode}"));
        if button.clicked() {
            let mut draft = saved.cloned().unwrap_or_default();
            if draft.manual.is_empty() {
                draft.manual = state.channel.clone().unwrap_or_default();
            }
            self.editor = Some((state.slug.clone(), draft));
            self.request_list = state.running
                && state
                    .channel_list_updated
                    .is_none_or(|at| at.elapsed().as_secs() >= 60);
        }
        button.rect
    }

    pub(super) fn show(&mut self, ctx: &Context, state: &Snapshot) -> Option<Command> {
        let (slug, draft) = self.editor.as_mut()?;
        if slug != &state.slug {
            self.editor = None;
            return None;
        }
        let original = self.choices.get(slug).cloned().unwrap_or_default();
        let mut action =
            std::mem::take(&mut self.request_list).then(|| Command::LoadChannels(slug.clone()));
        let mut close = false;
        let modal = Modal::new("streamer-picker".into())
            .frame(
                widgets::floating(18)
                    .fill(TWITCH_PANEL)
                    .stroke((1., TWITCH_LINE)),
            )
            .show(ctx, |ui| {
                ui.set_width(438.);
                ui.horizontal(|ui| {
                    ui.label(title("Выбор стримера", 19., WHITE));
                    ui.with_layout(widgets::from_right(), |ui| {
                        close = widgets::icon_button(ui, Icon::Close, "Закрыть").clicked();
                    });
                });
                let choice = draft.controls(ui);
                if state.running {
                    ui.horizontal(|ui| {
                        ui.label(title("Эфиры с Drops", 14., WHITE));
                        ui.with_layout(widgets::from_right(), |ui| {
                            if state.channel_list.is_some()
                                && widgets::icon_button(ui, Icon::Refresh, "Обновить список эфиров")
                                    .clicked()
                            {
                                action = Some(Command::LoadChannels(slug.clone()));
                            }
                        });
                    });
                    draft.suggestions(ui, state, &choice);
                }
                ui.horizontal(|ui| {
                    if state.running
                        && let Some(current) = &state.channel
                        && choice == original.choice()
                        && (matches!(&choice, Ok(ChannelChoice::Auto))
                            || matches!(&choice, Ok(ChannelChoice::Pool(names)) if names.len() > 1))
                        && widgets::button(
                            ui,
                            Tone::Stop,
                            Some(Icon::Refresh),
                            "Другой эфир",
                            vec2(0., 32.),
                        )
                        .clicked()
                    {
                        action = Some(Command::NextChannel {
                            slug: slug.clone(),
                            current: current.clone(),
                        });
                        close = true;
                    }
                    ui.with_layout(widgets::from_right(), |ui| {
                        ui.add_enabled_ui(choice.is_ok(), |ui| {
                            if widgets::button(ui, Tone::Twitch, None, "Применить", vec2(116., 32.))
                                .clicked()
                                && let Ok(choice) = choice
                            {
                                let mut saved = original;
                                saved.apply(&choice);
                                self.choices.insert(slug.clone(), saved);
                                if state.running {
                                    action = Some(Command::SetChannels {
                                        slug: slug.clone(),
                                        choice,
                                    });
                                }
                                close = true;
                            }
                        });
                    });
                });
            });
        if close || modal.should_close() {
            self.editor = None;
        }
        action
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gui::{
        Page, Saved, View,
        probe::{Probe, labels},
    };
    use std::time::Instant;

    #[test]
    fn accepts_only_twitch_logins_and_saves_the_pool_separately_per_game() {
        assert_eq!(
            pool("foo, @FOO, https://www.twitch.tv/Bar_1/?x=2; foo").unwrap(),
            ["foo", "bar_1"]
        );
        for bad in [
            "not-a-user",
            "https://example.org/a",
            "https://twitch.tv/a/videos",
            "https://user@twitch.tv/foo",
            "@",
            "a.b",
            "abcdefghijklmnopqrstuvwxyz",
        ] {
            assert!(pool(bad).is_err(), "{bad}");
        }
        let mut saved = Saved::default();
        let preference = saved.channels.entry("rust".into()).or_default();
        preference.mode = Mode::Pool;
        preference.pick("foo");
        preference.pick("bar");
        preference.pick("foo");
        preference.apply(&ChannelChoice::Manual("alpha".into()));
        assert_eq!(preference.pool, "bar");
        let serialized = serde_json::to_string(&saved).unwrap();
        let saved: Saved = serde_json::from_str(&serialized).unwrap();
        let channels = Channels {
            choices: saved.channels,
            ..Default::default()
        };
        let start = |category: &str| {
            channels.prepare(Command::Start {
                category: category.into(),
                claim: true,
            })
        };
        assert!(
            matches!(start("https://www.twitch.tv/directory/category/rust"), Command::StartWithChannels{choice:ChannelChoice::Manual(name), claim: true, ..} if name=="alpha")
        );
        assert!(matches!(start("Dota 2"), Command::Start { .. }));
    }

    #[test]
    fn picker_on_minimum_window_lists_channels_and_applies_a_pool() {
        let mut probe = Probe::new(780., 492.);
        let mut view = View::new(
            &probe.ctx,
            &egui::IconData {
                rgba: vec![0; 4],
                width: 1,
                height: 1,
            },
        );
        view.page = Page::Session;
        view.active = Some("rust".into());
        let state = Snapshot {
            account: Some("me".into()),
            slug: "rust".into(),
            category: "Rust".into(),
            running: true,
            channel: Some("example_channel".into()),
            channel_list: Some(Ok(vec![twitch::Channel {
                login: "foo".into(),
                viewers: 42,
                ..Default::default()
            }]
            .into())),
            channel_list_updated: Some(Instant::now()),
            ..Default::default()
        };
        let mut click = |label: &str| {
            let mut action = None;
            let mut draw = |ctx: &Context| action = view.show(ctx, &state);
            probe.frame(vec![], &mut draw);
            let output = probe.frame(vec![], &mut draw);
            let rect = labels(&output, label);
            assert_eq!(rect.len(), 1, "{label}");
            assert!(
                rect[0].bottom() < 492. && rect[0].right() < 780.,
                "{label}: {rect:?}"
            );
            probe.click(label, draw);
            action
        };
        assert!(click("Сменить").is_none());
        assert!(
            matches!(click("Другой эфир"),Some(Command::NextChannel {slug,current}) if slug=="rust" && current=="example_channel")
        );
        assert!(click("Сменить").is_none());
        assert!(click("Мой пул").is_none());
        assert!(click("foo  ·  42 зр.").is_none());
        assert!(
            matches!(click("Применить"),Some(Command::SetChannels{slug,choice:ChannelChoice::Pool(names)}) if slug=="rust" && names==["foo"])
        );
        assert_eq!(view.saved().channels["rust"].pool, "foo");
    }
}
