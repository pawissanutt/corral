//! The Workspace sections' requests and their one question: `config.get` and `config.put` go
//! to corrald (or the sample preview's engine) under the editor's key, the answer settles the
//! editor, the editor shows the part the navigation shows, and leaving the Workspace sections
//! with unsaved edits asks once before they are dropped. Save is not sent while the live check
//! of the draft as it is now found problems (`state/live_check.rs`).

use nsh_core::prelude::*;

use super::AppState;
use crate::client::requests::{self, ClientRequest};
use crate::model::act::Confirming;
use crate::model::settings::editor::{Editor, Part};
use crate::model::settings::{acp::Preset, automation, document, used_by};
use crate::model::{Destination, Id, NavState, SettingsSection};

impl AppState {
    pub fn automation_preview(&self) -> bool {
        self.fixture()
    }

    pub fn automations_available(&self) -> bool {
        self.feed
            .with(|feed| automation::available(feed, self.automation_preview()))
    }

    pub fn save_config(&self) {
        let available = untracked(|| self.automations_available());
        self.act(self.settings, move |state, _| {
            if state.config.waiting.is_some() {
                return Vec::new();
            }
            if automation::save_blocked(
                available,
                state.config.saved_view().as_deref(),
                &state.config.view(),
            ) {
                return state.config_unsent(automation::UNAVAILABLE.into());
            }
            // The live check found problems in the draft as it is now: corrald would refuse it.
            let blocking = state.live_blocking();
            if blocking > 0 {
                return state.config_unsent(format!(
                    "Not sent: {}.",
                    crate::model::settings::live_check::fix_first(blocking)
                ));
            }
            state.save_config()
        });
    }

    /// Opens Review over the Workspace section; `Review`'s press and the phone's.
    pub fn open_review(&self) {
        self.act(self.settings, |state, _| state.open_review());
    }

    /// Closes Review; the keyboard returns to the control that opened it (the screen's).
    pub fn close_review(&self) {
        self.act(self.settings, |state, _| state.close_review());
    }

    /// Asks corrald for a hosted tool route's models: `None` when this connection cannot list
    /// them (the sample preview never claims a live list), else whether the request left.
    pub fn pi_hosted_tool_models(
        &self,
        request_id: String,
        request: corral_protocol::config::PiHostedToolModelsRequest,
    ) -> Option<bool> {
        let listable = self.feed.with_untracked(|feed| {
            feed.ready() && crate::model::settings::pi_hosted_tool_models::listable(feed)
        });
        (listable && !self.fixture()).then(|| {
            requests::send(ClientRequest::PiHostedToolModels {
                request_id,
                request,
            })
        })
    }

    pub fn add_acp_preset(&self, preset: Preset) {
        self.reduce(self.settings, |state, feed, _, _| {
            state.add_acp_preset(preset, feed);
            Vec::new()
        });
    }

    /// Only a press on the profile's Probe control calls this; saves have no probe side effect.
    pub fn probe_acp(&self, profile: &str) {
        let fixture = self.fixture();
        let mut request = None;
        self.reduce(self.settings, |state, feed, _, _| {
            request = state.begin_acp_probe(feed, profile, fixture);
            Vec::new()
        });
        if let Some((key, request)) = request
            && !requests::send(ClientRequest::AcpProbe {
                request_id: key.to_string(),
                request,
            })
        {
            self.settings.update(|state| state.acp_probe.unsent());
        }
    }

    /// Sends `config.get`, or `config.put` with `put`, under `key`; the sample preview answers
    /// it locally. One that cannot leave settles the editor with why.
    pub(super) fn send_config(
        &self,
        key: Id,
        put: Option<String>,
        files: Vec<corral_protocol::config::ConfigFileDocument>,
    ) {
        let unsent = if self.fixture() {
            self.feed
                .update(|feed| crate::model::preview::config(feed, &key, put.as_deref()));
            None
        } else if let Some(refusal) = self.link_refusal() {
            Some(refusal.to_owned())
        } else {
            let revision = self
                .settings
                .with_untracked(|state| state.config.save_revision(&key).map(str::to_owned));
            if put.is_some() && revision.is_none() {
                self.act(self.settings, |state, _| {
                    state.config_unsent("Not saved: the draft has no base revision. Copy edits you want to keep and read the file again.".into())
                });
                return;
            }
            let request_id = key.to_string();
            let sent = requests::send(match put {
                Some(toml) => ClientRequest::ConfigPut {
                    request_id,
                    request: corral_protocol::config::ConfigDocument {
                        toml,
                        revision,
                        files,
                    },
                },
                None => ClientRequest::ConfigGet { request_id },
            });
            (!sent).then(|| "Not sent: the app's connection task is not running.".to_owned())
        };
        if let Some(why) = unsent {
            self.act(self.settings, move |state, _| state.config_unsent(why));
        }
    }

    /// Settles the editor once corrald answers the request it waits on.
    pub(super) fn settle_config(self) {
        effect(move || {
            let key = self
                .settings
                .with(|state| state.acp_probe.pending().cloned());
            let Some(key) = key else { return };
            let answered = self.feed.with(|feed| {
                !feed.ready() || feed.operations.get(&key).is_some_and(|op| !op.loading)
            });
            if answered {
                untracked(|| {
                    self.reduce(self.settings, |state, feed, _, _| {
                        state.acp_probe.settle(feed);
                        Vec::new()
                    });
                });
            }
        });
        effect(move || {
            let Some(key) = self.settings.with(|state| {
                state
                    .config
                    .waiting
                    .as_ref()
                    .map(|waiting| waiting.key.clone())
            }) else {
                return;
            };
            let answered = self.feed.with(|feed| {
                feed.operations
                    .get(&key)
                    .is_some_and(|operation| !operation.loading)
            });
            if answered {
                untracked(|| {
                    self.reduce(self.settings, |state, feed, _, _| state.settle_config(feed));
                });
            }
        });
    }

    /// Shows a part of a Workspace section: a sub-tab, the phone's push of it, or the editor
    /// moving to a refused key's field. Moving between Workspace sections never asks.
    pub fn show_part(&self, part: Part) {
        self.change(|nav| nav.show_part(part));
    }

    /// Opens a Settings section at the list of its parts: the phone's root row, whose pushed
    /// page lists Agents' or Advanced's parts before one is pushed.
    pub fn go_settings_list(&self, section: SettingsSection) {
        self.change(|nav| nav.go_settings_at(section, None));
    }

    /// The editor shows the part the navigation is about to show, so the part's form is built
    /// for it from the first draw.
    pub(super) fn follow_part(&self, nav: &NavState) {
        if nav.destination != Destination::Settings {
            return;
        }
        let Some(part) = nav.settings_part() else {
            return;
        };
        if self
            .settings
            .with_untracked(|state| state.config.part != part)
        {
            self.act(self.settings, move |state, _| state.config_part(part));
        }
    }

    /// Whether `next` leaves the Workspace sections, where the owner is, while they hold
    /// unsaved edits; if so the confirm sheet asks first and holds where the owner was going.
    pub(super) fn asks_to_leave(&self, next: &NavState) -> bool {
        if on_config(next) || !self.settings.with_untracked(|state| state.config.dirty()) {
            return false;
        }
        self.defer_pane_cite();
        self.refusal.set(None);
        self.confirm
            .set(Some(Confirming::Leave(Box::new(next.clone()))));
        true
    }

    /// The phone's back from a pushed Workspace section to the Settings list, whose leaving the
    /// model's navigation does not see: with unsaved edits the confirm sheet asks first, and
    /// its Discard lands on the Settings list (a `go`, which the phone's stack follows).
    pub fn asks_before_leaving_config(&self) -> bool {
        if !self.settings.with_untracked(|state| state.config.dirty()) {
            return false;
        }
        let mut next = self.nav.get_untracked();
        next.go(Destination::Settings);
        self.defer_pane_cite();
        self.refusal.set(None);
        self.confirm.set(Some(Confirming::Leave(Box::new(next))));
        true
    }

    /// Renames the profile `from` to `to` in the draft, with every setting that names it, as
    /// one change (`used_by::rename`, `Editor::rename_profile`); a name the plan refuses
    /// changes nothing.
    pub fn rename_profile(&self, from: String, to: String) {
        self.act(self.settings, move |state, _| {
            let Ok(view) = document::parse(&state.config.view()) else {
                return Vec::new();
            };
            let Some(plan) = used_by::rename(&view, &from, to.trim()) else {
                return Vec::new();
            };
            // A search the new name does not match would hide the renamed profile.
            state.config.profile_query.clear();
            state.rename_profile(&plan)
        });
    }

    /// Tracked: whether one profile shows alone in the Profiles part, in its list's place (on
    /// the phone, and wherever the list has no room beside it): Back returns to the list.
    pub fn profile_alone(&self) -> bool {
        self.settings.with(|state| alone(&state.config))
    }

    /// Back from a profile shown alone: the list shows again and the draft stays as it is;
    /// whether it did.
    pub fn back_to_profiles(&self) -> bool {
        if !untracked(|| self.profile_alone()) {
            return false;
        }
        self.act(self.settings, |state, _| {
            state.config.profile_focus = false;
            Vec::new()
        });
        true
    }

    /// Escape on Agents › Profiles with a profile shown alone, once nothing stands over the page (a
    /// sheet, an overlay, a menu, the sidebar's labels): back to the list; whether it did.
    pub(super) fn escape_profile(&self) -> bool {
        let covered = untracked(|| self.sheet_open() || self.dock_overlays_page())
            // Ask's pane set aside for this page does not stand over it.
            || self.overlay_over_page().is_some()
            || self.work.with_untracked(|state| state.menu.is_some())
            || self.menus.get_untracked() > 0
            || self.sidebar_peek.get_untracked();
        !covered
            && self.nav.with_untracked(|nav| {
                nav.pages.is_empty()
                    && on_config(nav)
                    && nav.settings_part() == Some(Part::Profiles)
            })
            && self.back_to_profiles()
    }
}

/// Whether the navigation shows a Workspace section, which share the one draft.
pub(super) fn on_config(nav: &NavState) -> bool {
    nav.destination == Destination::Settings && nav.settings.is_workspace()
}

/// The Profiles part shows the chosen profile without its list: it is open, the screen has no
/// room for the list beside it, and the draft has a profile to show.
fn alone(editor: &Editor) -> bool {
    editor.part == Part::Profiles
        && editor.profile_focus
        && !editor.profile_beside
        && document::parse(&editor.view())
            .is_ok_and(|doc| !document::names(&doc, "profiles").is_empty())
}
