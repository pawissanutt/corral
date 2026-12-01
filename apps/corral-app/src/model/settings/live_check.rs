//! The live check: while the draft differs from the saved set, corrald checks it read-only
//! (`config.check`, under `config.check.v1`) a pause after the last edit, with the same
//! validation as `config.put` minus the revision. The request carries the draft as a save
//! would (corral.toml's draft, the set's changed files). A newer draft replaces the request in
//! flight, whose reply is then dropped. The answer's problems are placed on their fields as a
//! refused save's reasons are (`Editor::take_live`), marked as the live check's; while the
//! answer for the current draft has problems, Save is off ("Fix 2 problems first"). A pending,
//! failed or missing check never blocks Save: corrald still refuses a bad save. Without the
//! capability nothing is asked, as before. The sample preview answers from its own check
//! (`preview::config_check`).

use corral_protocol::config::{CONFIG_CHECK_V1, ConfigCheck, ConfigCheckRequest};

use super::State;
use super::editor::Editor;
use super::save_review::plural;
use crate::model::{
    Id,
    daemon::{Feed, Operation},
};

/// How long edits rest before the draft is checked.
pub const PAUSE_MS: u64 = 600;

/// Whether this connection checks drafts.
pub fn able(feed: &Feed) -> bool {
    feed.ready() && feed.capable(CONFIG_CHECK_V1)
}

/// The check the draft needs: none while it equals the saved set, before the set is read, or
/// while a number field holds text the draft cannot carry.
pub fn request(editor: &Editor) -> Option<ConfigCheckRequest> {
    let differs = editor.files_dirty()
        || editor
            .saved
            .as_ref()
            .is_some_and(|saved| *saved != editor.draft);
    (differs && editor.invalid.is_empty()).then(|| ConfigCheckRequest {
        toml: editor.draft.clone(),
        files: editor.changed_files(),
    })
}

/// Why Save is off: the current draft's check found `n` problems.
pub fn fix_first(n: usize) -> String {
    format!("Fix {} first", plural(n, "problem"))
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
enum Reply {
    #[default]
    Idle,
    Pending(Id),
    /// The request did not leave, or corrald answered with an error: no verdict.
    Failed,
}

/// The last draft asked about, the request in flight and the last answer with the draft it
/// is for.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Check {
    asked: Option<ConfigCheckRequest>,
    reply: Reply,
    answer: Option<(ConfigCheckRequest, ConfigCheck)>,
}

impl Check {
    /// Whether `request` needs asking: it is not the draft last asked about. It becomes that
    /// draft, so a reply about an earlier one is dropped.
    pub fn want(&mut self, request: ConfigCheckRequest) -> Option<ConfigCheckRequest> {
        if self.asked.as_ref() == Some(&request) {
            return None;
        }
        self.asked = Some(request.clone());
        self.reply = Reply::Idle;
        self.answer = None;
        Some(request)
    }

    /// Whether the check's request no longer describes the draft.
    pub fn outdated(&self, current: Option<&ConfigCheckRequest>) -> bool {
        self.asked
            .as_ref()
            .is_some_and(|asked| Some(asked) != current)
    }

    /// Records the request asked under `key`, and whether it left.
    pub fn sent(&mut self, key: Id, left: bool) {
        self.reply = if left {
            Reply::Pending(key)
        } else {
            Reply::Failed
        };
    }

    pub fn pending(&self) -> Option<&Id> {
        match &self.reply {
            Reply::Pending(key) => Some(key),
            _ => None,
        }
    }

    /// Takes the reply to the request in flight, the answer for the draft it asked about; any
    /// other reply is late and dropped (none).
    pub fn settle(&mut self, key: &Id, reply: &Operation) -> Option<&ConfigCheck> {
        if self.pending() != Some(key) {
            return None;
        }
        let asked = self.asked.clone()?;
        match reply.decode::<ConfigCheck>() {
            Some(answer) => {
                self.reply = Reply::Idle;
                self.answer = Some((asked, answer));
                self.answer.as_ref().map(|(_, answer)| answer)
            }
            None => {
                self.reply = Reply::Failed;
                self.answer = None;
                None
            }
        }
    }

    /// The connection closed with a request in flight: the next pause asks again.
    pub fn lost(&mut self) {
        if self.pending().is_some() {
            self.asked = None;
            self.reply = Reply::Failed;
        }
    }

    /// How many problems the answer for `current` (the draft as it is now) found; none for an
    /// answer about another draft, or while no answer is in.
    pub fn blocking(&self, current: Option<&ConfigCheckRequest>) -> usize {
        match (&self.answer, current) {
            (Some((asked, answer)), Some(current)) if asked == current && !answer.ok => {
                answer.problems.len().max(1)
            }
            _ => 0,
        }
    }

    /// Whether a check of the current draft is on its way.
    pub fn checking(&self) -> bool {
        self.pending().is_some()
    }
}

impl State {
    /// Clears the verdict and field marks as soon as they no longer describe the draft.
    pub(crate) fn sync_live_check(&mut self) {
        if self.live_check.asked.is_some() {
            self.keep_live_check(request(&self.config).as_ref());
        }
    }

    fn keep_live_check(&mut self, current: Option<&ConfigCheckRequest>) {
        if self.live_check.outdated(current) {
            self.live_check = Check::default();
            self.config.take_live(&[]);
        }
    }

    /// The check the draft needs now, recorded as asked; none when it was asked already.
    pub fn want_live_check(&mut self) -> Option<ConfigCheckRequest> {
        let current = request(&self.config);
        self.keep_live_check(current.as_ref());
        self.live_check.want(current?)
    }

    /// Places only the current draft's problems. A failed current check clears its marks.
    pub fn settle_live_check(&mut self, key: &Id, reply: &Operation) {
        if self.live_check.pending() != Some(key) {
            return;
        }
        self.sync_live_check();
        let problems = self
            .live_check
            .settle(key, reply)
            .map_or(&[][..], |answer| answer.problems.as_slice());
        self.config.take_live(problems);
    }

    /// How many problems hold Save off: those the current draft's check found.
    pub fn live_blocking(&self) -> usize {
        self.live_check.blocking(request(&self.config).as_ref())
    }
}

#[cfg(test)]
#[path = "live_check_tests.rs"]
mod tests;
