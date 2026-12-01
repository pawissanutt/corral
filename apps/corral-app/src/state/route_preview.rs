//! Agents › Task routing's tester on this device: its inputs and last answer live in
//! `settings::State.route_tester` for the app's life (never stored); `config.route_preview`
//! goes to corrald, or the sample preview answers it with its mirror of the engine's order.

use nsh_core::prelude::*;

use super::AppState;
use crate::client::requests::{self, ClientRequest};
use crate::model::settings::route_preview::{self, Input};
use crate::model::{Id, daemon::Operation, preview};

impl AppState {
    /// Sets one of the tester's inputs; the screen's pause then asks again.
    pub fn route_input(&self, input: Input, value: String) {
        self.settings
            .update(|state| state.route_tester.inputs.set(input, value));
    }

    /// Asks for the current draft and inputs when they changed since the last request, or
    /// always when `again` (Test). A daemon that cannot answer is never asked.
    pub fn test_route(&self, again: bool) {
        if self
            .feed
            .with_untracked(|feed| route_preview::unavailable(feed).is_some())
        {
            return;
        }
        let mut wanted = None;
        self.settings.update(|state| {
            let request = route_preview::request(&state.config, &state.route_tester.inputs);
            wanted = state.route_tester.want(request, again);
        });
        let Some(request) = wanted else {
            return;
        };
        let request_id = requests::new_id();
        let key = Id::from(request_id.clone());
        let left = if self.fixture() {
            self.feed
                .update(|feed| preview::config_route_preview(feed, &key, &request));
            true
        } else {
            requests::send(ClientRequest::ConfigRoutePreview {
                request_id,
                request,
            })
        };
        self.settings
            .update(|state| state.route_tester.sent(key, left));
    }

    /// Settles the tester's request in flight once corrald answers it, while the tester shows.
    pub fn settle_route_preview(self) {
        effect(move || {
            let Some(key) = self
                .settings
                .with(|state| state.route_tester.pending().cloned())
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
                untracked(|| self.settings.update(|state| state.route_tester.lost()));
            } else if let Some(reply) = reply {
                untracked(|| {
                    self.settings
                        .update(|state| state.route_tester.settle(&key, &reply));
                });
            }
        });
    }
}
