//! Restore an active session once, after Twitch confirms the same account.
use serde::{Deserialize, Serialize};

use super::{Command, Snapshot, View};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(super) struct Session {
    account: String,
    slug: String,
}

impl View {
    pub(super) fn clear_session(&mut self) {
        self.resume_pending = false;
        self.session = None;
    }

    // Persist user intent in the same frame as the command. A delayed snapshot
    // from the old game or a Stop in flight must never overwrite it.
    pub(super) fn remember_command(&mut self, command: &Command, state: &Snapshot) {
        match command {
            Command::Start { category, .. } => {
                self.resume_pending = false;
                self.session = state.account.as_ref().and_then(|account| {
                    Some(Session {
                        account: account.clone(),
                        slug: crate::twitch::category(category).ok()?,
                    })
                });
            }
            Command::Stop | Command::Logout => self.clear_session(),
            _ => {}
        }
    }

    pub(super) fn resume_session(&mut self, state: &Snapshot) -> Option<Command> {
        let session = self.session.as_ref()?;
        // An offline startup may be retried using the saved Twitch sign-in.
        if state.busy
            || state.device_code.is_some()
            || (state.can_restore && state.account.is_none())
        {
            return None;
        }
        if !state
            .account
            .as_deref()
            .is_some_and(|account| account.eq_ignore_ascii_case(&session.account))
        {
            self.clear_session();
            return None;
        }
        if !std::mem::take(&mut self.resume_pending) || !self.restore_session || state.running {
            return None;
        }

        // Only start a game that was actually launched. A search suggestion
        // or a legacy last-category.json is never evidence of a live session.
        let Some(game) = self.games.get(&session.slug) else {
            self.clear_session();
            return None;
        };
        self.category.select(game.into());
        self.start()
    }
}
