//! The live check on this device: a pause after the draft last changed, `config.check` goes to
//! corrald with the draft (or the sample preview answers it from its own check), and the
//! answer for the draft still current marks its fields (`settings::live_check`). Nothing is
//! asked of a daemon without `config.check.v1`.

use std::time::Duration;

use nsh_core::prelude::*;

use super::AppState;
use crate::client::requests::{self, ClientRequest};
use crate::model::settings::live_check;
use crate::model::{Id, daemon::Operation, preview};

impl AppState {
    /// Checks the draft once its edits rest, and settles each answer; mounted once.
    pub(super) fn follow_live_check(self) {
        let draft = computed(move || {
            self.settings
                .with(|state| live_check::request(&state.config))
        });
        let able = computed(move || self.feed.with(live_check::able));
        let timer = stored(None::<Spawned<()>>);
        effect(move || {
            let outdated = draft.with(|current| {
                self.settings
                    .with_untracked(|state| state.live_check.outdated(current.as_ref()))
            });
            if outdated {
                untracked(|| self.settings.update(|state| state.sync_live_check()));
            }
            let able = able.get();
            if let Some(old) = timer.replace(None) {
                old.cancel();
            }
            if !able {
                return;
            }
            let task = set_timeout(Duration::from_millis(live_check::PAUSE_MS), move || {
                self.check_draft();
            });
            let _ = timer.replace(Some(task));
        });
        effect(move || {
            let Some(key) = self
                .settings
                .with(|state| state.live_check.pending().cloned())
            else {
                return;
            };
            let (ready, reply): (bool, Option<Operation>) = self.feed.with(|feed| {
                let reply = feed
                    .operations
                    .get(&key)
                    .filter(|operation| !operation.loading)
                    .cloned();
                (feed.ready(), reply)
            });
            if !ready {
                untracked(|| self.settings.update(|state| state.live_check.lost()));
            } else if let Some(reply) = reply {
                untracked(|| {
                    self.settings
                        .update(|state| state.settle_live_check(&key, &reply));
                });
            }
        });
    }

    /// Asks about the draft as it is now, unless it was asked about already.
    fn check_draft(&self) {
        if !self.feed.with_untracked(live_check::able) {
            return;
        }
        let mut wanted = None;
        self.settings
            .update(|state| wanted = state.want_live_check());
        let Some(request) = wanted else {
            return;
        };
        let request_id = requests::new_id();
        let key = Id::from(request_id.clone());
        let left = if self.fixture() {
            self.feed
                .update(|feed| preview::config_check(feed, &key, &request));
            true
        } else {
            requests::send(ClientRequest::ConfigCheck {
                request_id,
                request,
            })
        };
        self.settings
            .update(|state| state.live_check.sent(key, left));
    }
}
