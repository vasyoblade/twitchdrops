//! Channel lookup never delays the playback worker. Match the game's directory
//! immediately and supplement it with one debounced anonymous Twitch request.
use std::{
    collections::HashSet,
    sync::mpsc::{self, Receiver, TryRecvError},
    time::{Duration, Instant},
};

use eframe::egui::{
    Align, Align2, Context, CursorIcon, FontId, Key, Margin, Rect, ScrollArea, Sense, StrokeKind,
    TextEdit, Ui, Vec2, WidgetInfo, WidgetType, pos2, vec2,
};

use super::{Preference, login};
use crate::{
    engine::{ChannelChoice, Snapshot},
    gui::{
        BORDER, CORAL, Icon, MUTED, TWITCH, TWITCH_BG, TWITCH_LINE, TWITCH_PANEL, TWITCH_TEXT,
        Thumbnails, WHITE, heading_font, session, text, widgets,
    },
    search::Search,
    twitch::Channel,
};

type Reply = (String, anyhow::Result<Vec<Channel>>);

/// Some Twitch stream responses omit the profile image. Try the public
/// directory once per channel in that case, without blocking the worker.
#[derive(Default)]
pub(in crate::gui) struct Profile {
    login: String,
    url: Option<String>,
    pending: Option<Receiver<Option<String>>>,
}

impl Profile {
    pub(in crate::gui) fn url(&self, state: &Snapshot) -> Option<&str> {
        if state.channel.as_ref() == Some(&self.login) {
            return self.url.as_deref();
        }
        None
    }

    pub(super) fn poll(&mut self, ctx: &Context, search: &Search, state: &Snapshot) {
        if let Some(rx) = &self.pending {
            match rx.try_recv() {
                Ok(url) => self.url = url,
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => {}
            }
            self.pending = None;
            ctx.request_repaint();
        }
        let Some(login) = &state.channel else {
            return;
        };
        if state.avatar_url.is_some() || self.login == *login || !state.running {
            return;
        }
        self.login.clone_from(login);
        self.url = None;
        let login = login.clone();
        let (tx, rx) = mpsc::channel();
        self.pending = Some(rx);
        let client = search.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let profile = client
                .channels(&login)
                .unwrap_or_default()
                .into_iter()
                .find(|channel| channel.login == login);
            let _ = tx.send(profile.and_then(|c| c.avatar_url));
            ctx.request_repaint();
        });
    }
}

#[derive(Default)]
pub(super) struct Lookup {
    input: String,
    query: String,
    due: Option<Instant>,
    response: Option<Receiver<Reply>>,
    results: Vec<Channel>,
    failed: bool,
    focus: bool,
}

impl Lookup {
    pub(super) fn reset(&mut self) {
        self.input.clear();
        self.changed();
        self.focus = true;
    }

    fn changed(&mut self) {
        self.query = login(&self.input).unwrap_or_default();
        self.results.clear();
        self.failed = false;
        self.due = (self.query.len() >= 2).then(|| Instant::now() + Duration::from_millis(250));
    }

    fn receive(&mut self, (query, reply): Reply) {
        if self.query == query {
            self.due = None;
            self.failed = reply.is_err();
            self.results = reply.unwrap_or_default();
        }
    }

    pub(super) fn poll(&mut self, ctx: &Context, client: &Search) {
        if let Some(rx) = &self.response {
            match rx.try_recv() {
                Ok(reply) => self.receive(reply),
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => self.failed = true,
            }
            self.response = None;
            ctx.request_repaint();
        }
        let Some(due) = self.due else { return };
        let remaining = due.saturating_duration_since(Instant::now());
        if !remaining.is_zero() {
            ctx.request_repaint_after(remaining);
            return;
        }
        self.due = None;
        let (tx, rx) = mpsc::channel();
        self.response = Some(rx);
        let query = self.query.clone();
        let client = client.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let result = client.channels(&query);
            let _ = tx.send((query, result));
            ctx.request_repaint();
        });
    }

    fn field(&mut self, ui: &mut Ui) -> bool {
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 36.), Sense::hover());
        ui.painter().rect_filled(rect, 6, TWITCH_BG);
        Icon::Search.paint(ui.painter(), rect.left_center() + vec2(18., 0.), 18., MUTED);
        let input = widgets::inside(ui, rect, widgets::from_left(), |ui| {
            ui.add(
                TextEdit::singleline(&mut self.input)
                    .id_salt("streamer-name")
                    .frame(false)
                    .desired_width(f32::INFINITY)
                    .min_size(vec2(0., 36.))
                    .vertical_align(Align::Center)
                    .hint_text(text("Поиск по нику или ссылке", 14., MUTED))
                    .char_limit(256)
                    .margin(Margin {
                        left: 36,
                        right: 36,
                        ..Margin::ZERO
                    }),
            )
        });
        if input.changed() {
            self.changed();
        }
        if !self.input.is_empty() {
            let clear =
                Rect::from_center_size(rect.right_center() - vec2(18., 0.), Vec2::splat(28.));
            if widgets::inside(ui, clear, widgets::from_left(), |ui| {
                widgets::icon_button(ui, Icon::Close, "Очистить поиск").clicked()
            }) {
                self.reset();
            }
        }
        if std::mem::take(&mut self.focus) {
            input.request_focus();
        }
        let color = if input.has_focus() {
            TWITCH_TEXT
        } else {
            BORDER
        };
        ui.painter()
            .rect_stroke(rect, 6, (1.5, color), StrokeKind::Inside);
        input.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter))
    }

    fn matches<'a>(&'a self, state: &'a Snapshot) -> Vec<&'a Channel> {
        let mut seen = HashSet::new();
        let directory = state
            .channel_list
            .as_ref()
            .and_then(|r| r.as_deref().ok())
            .unwrap_or_default();
        // The search response includes the avatar and display name even
        // when the game directory only returned a login.
        let mut items: Vec<_> = self
            .results
            .iter()
            .chain(directory)
            .filter(|c| {
                c.login.contains(&self.query)
                    && !state
                        .account
                        .as_ref()
                        .is_some_and(|me| me.eq_ignore_ascii_case(&c.login))
                    && seen.insert(&c.login)
            })
            .collect();
        if !self.query.is_empty() {
            items.sort_by_key(|c| (c.login != self.query, !c.login.starts_with(&self.query)));
        }
        items
    }

    pub(super) fn show(
        &mut self,
        ui: &mut Ui,
        state: &Snapshot,
        draft: &mut Preference,
        images: &mut Thumbnails,
    ) {
        let enter = self.field(ui);
        let invalid = self.query.is_empty() && !self.input.trim().is_empty();
        let own = state
            .account
            .as_ref()
            .is_some_and(|me| me.eq_ignore_ascii_case(&self.query));
        let pending = self.due.is_some() || self.response.is_some();
        let choice = draft.choice().ok();
        let items = self.matches(state);
        let hint = if invalid {
            "Проверьте логин или ссылку на Twitch"
        } else if own {
            "Нельзя выбрать собственный канал"
        } else if !self.query.is_empty() && pending {
            "Ищу каналы Twitch…"
        } else if self.failed {
            "Поиск Twitch недоступен. Можно указать точный логин."
        } else if !self.query.is_empty() {
            "Каналы Twitch"
        } else if matches!(state.channel_list, Some(Err(_))) {
            "Список эфиров недоступен. Введите ник."
        } else if state.channel_list.is_none() && state.running {
            "Ищу эфиры…"
        } else if items.is_empty() {
            "Введите ник, чтобы найти канал"
        } else {
            "Эфиры с Drops"
        };
        ui.label(text(hint, 12., if invalid || own { CORAL } else { MUTED }));
        let mut pick = None;
        let manual = !invalid
            && !own
            && !self.query.is_empty()
            && !items.iter().any(|c| c.login == self.query);
        let height = (ui.ctx().content_rect().height() - 340.).clamp(96., 240.);
        ScrollArea::vertical()
            .id_salt(("channels", &self.query))
            .max_height(height)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 2.;
                if invalid {
                    return;
                }
                for channel in &items {
                    if row(ui, channel, choice.as_ref(), images, false) {
                        pick = Some(channel.login.clone());
                    }
                }
                if manual && !pending {
                    let channel = Channel {
                        login: self.query.clone(),
                        ..Default::default()
                    };
                    if row(ui, &channel, choice.as_ref(), images, true) {
                        pick = Some(self.query.clone());
                    }
                }
            });
        if enter && !self.query.is_empty() && !own && !pending {
            pick = items
                .first()
                .map(|c| c.login.clone())
                .or_else(|| manual.then(|| self.query.clone()));
        }
        if let Some(name) = pick {
            draft.pick(&name);
            self.reset();
        }
    }
}

fn row(
    ui: &mut Ui,
    channel: &Channel,
    choice: Option<&ChannelChoice>,
    images: &mut Thumbnails,
    manual: bool,
) -> bool {
    let selected = match choice {
        Some(ChannelChoice::Manual(name)) => *name == channel.login,
        Some(ChannelChoice::Pool(names)) => names.contains(&channel.login),
        _ => false,
    };
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 48.), Sense::click());
    if !ui.is_rect_visible(rect) {
        return false;
    }
    response.widget_info(|| {
        WidgetInfo::selected(WidgetType::SelectableLabel, true, selected, &channel.login)
    });
    let active = response.hovered() || response.has_focus();
    if active || selected {
        let fill = if selected {
            TWITCH_PANEL.lerp_to_gamma(TWITCH, 0.23)
        } else {
            TWITCH_LINE
        };
        ui.painter().rect_filled(rect, 6, fill);
    }
    let avatar = Rect::from_center_size(rect.left_center() + vec2(25., 0.), Vec2::splat(34.));
    images.avatar(ui, avatar, channel.avatar_url.as_deref());
    let p = ui.painter();
    let mut right = rect.right() - 12.;
    if selected {
        let center = pos2(right - 9., rect.center().y);
        p.rect_filled(Rect::from_center_size(center, Vec2::splat(18.)), 4, TWITCH);
        Icon::Check.paint(p, center, 14., WHITE);
        right -= 30.;
    }
    if channel.live {
        let count = p.text(
            pos2(right, rect.center().y),
            Align2::RIGHT_CENTER,
            session::grouped(channel.viewers),
            FontId::proportional(13.),
            MUTED,
        );
        Icon::Eye.paint(p, count.left_center() - vec2(13., 0.), 15., CORAL);
        right = count.left() - 30.;
    }
    let left = avatar.right() + 11.;
    let detail = if manual {
        "Указать логин".into()
    } else if channel.live {
        channel
            .game
            .as_ref()
            .map_or_else(|| "В эфире".into(), |game| format!("В эфире · {game}"))
    } else {
        "Канал".into()
    };
    let display = channel.display_name.as_deref().unwrap_or(&channel.login);
    let detail = if display.eq_ignore_ascii_case(&channel.login) {
        detail
    } else {
        format!("@{} · {detail}", channel.login)
    };
    let name = widgets::line(ui, display, heading_font(14.), WHITE, right - left);
    let status = widgets::line(ui, &detail, FontId::proportional(12.), MUTED, right - left);
    p.galley(pos2(left, rect.top() + 6.), name, WHITE);
    p.galley(pos2(left, rect.top() + 25.), status, MUTED);
    response.on_hover_cursor(CursorIcon::PointingHand).clicked()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lookup_debounces_rejects_late_replies_and_keeps_local_results_on_failure() {
        let channel = |name: &str| Channel {
            login: name.into(),
            ..Default::default()
        };
        let state = Snapshot {
            account: Some("foot".into()),
            channel_list: Some(Ok(vec![
                channel("alice_foo"),
                channel("foos"),
                channel("foot"),
            ]
            .into())),
            ..Default::default()
        };
        let mut lookup = Lookup {
            input: "f".into(),
            ..Default::default()
        };
        lookup.changed();
        assert!(lookup.due.is_none());
        lookup.input = "https://www.twitch.tv/Foo?x=opaque".into();
        lookup.changed();
        assert_eq!(lookup.query, "foo");
        assert!(lookup.due.is_some());
        lookup.receive(("fo".into(), Ok(vec![channel("forest")])));
        assert!(lookup.results.is_empty() && lookup.due.is_some());
        lookup.receive(("foo".into(), Ok(vec![channel("foo"), channel("foos")])));
        let logins = |l: &Lookup| {
            l.matches(&state)
                .iter()
                .map(|c| c.login.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(logins(&lookup), ["foo", "foos", "alice_foo"]);
        lookup.receive(("foo".into(), Err(anyhow::anyhow!("offline"))));
        assert!(lookup.failed && lookup.due.is_none());
        assert_eq!(logins(&lookup), ["foos", "alice_foo"]);
    }

    #[test]
    fn typed_logins_are_selectable_when_twitch_fails_or_returns_no_matches() {
        use crate::gui::{channels::Mode, probe::Probe};
        use eframe::egui::{CentralPanel, Event};

        for mode in [Mode::Manual, Mode::Pool] {
            let mut probe = Probe::new(480., 492.);
            let mut lookup = Lookup::default();
            lookup.reset();
            let state = Snapshot::default();
            let mut draft = Preference {
                mode,
                ..Default::default()
            };
            let mut images = Thumbnails::default();
            let mut draw = |lookup: &mut Lookup, ctx: &Context| {
                CentralPanel::default().show(ctx, |ui| {
                    lookup.show(ui, &state, &mut draft, &mut images);
                });
            };
            probe.frame(vec![], |ctx| draw(&mut lookup, ctx));
            probe.frame(vec![Event::Text("@New_User".into())], |ctx| {
                draw(&mut lookup, ctx)
            });
            assert_eq!(lookup.query, "new_user");
            let reply = if mode == Mode::Manual {
                Err(anyhow::anyhow!("offline"))
            } else {
                Ok(vec![])
            };
            lookup.receive(("new_user".into(), reply));
            probe.click("Указать логин", |ctx| draw(&mut lookup, ctx));
            let expected = if mode == Mode::Manual {
                ChannelChoice::Manual("new_user".into())
            } else {
                ChannelChoice::Pool(vec!["new_user".into()])
            };
            assert_eq!(draft.choice(), Ok(expected));
        }
    }

    #[test]
    fn delayed_avatar_does_not_follow_a_streamer_switch() {
        let profile = Profile {
            login: "one".into(),
            url: Some("first".into()),
            ..Default::default()
        };
        let mut state = Snapshot {
            channel: Some("one".into()),
            ..Default::default()
        };
        assert_eq!(profile.url(&state), Some("first"));
        state.channel = Some("two".into());
        assert!(profile.url(&state).is_none());
    }
}
