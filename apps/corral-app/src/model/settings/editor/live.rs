//! The live check's problems on the draft's fields: placed as a refused save's reasons are
//! (`place`), each marked as the live check's in its words and by `Reason::live`, so the top of
//! the page can list them apart from a refusal and a newer answer replaces only them.

use corral_protocol::config::ConfigCheckProblem;
use corral_types::ConfigProblem;

use super::super::{State, document, form};
use super::{Editor, Reason, place};

/// Before a live check's words on a field.
pub const LIVE: &str = "Live check: ";

impl Editor {
    /// Replaces the live check's marks with `problems`, each on the field its key names, else
    /// at the top; a refusal's reasons stay.
    pub(in crate::model::settings) fn take_live(&mut self, problems: &[ConfigCheckProblem]) {
        self.reasons.retain(|reason| !reason.live);
        if problems.is_empty() {
            return;
        }
        let anchors = document::parse(&self.view())
            .map(|doc| form::anchors(&doc))
            .unwrap_or_default();
        for problem in problems {
            let problem = ConfigProblem {
                file: problem.file.clone(),
                key: problem.key.clone(),
                message: problem.message.clone(),
                line: None,
                column: None,
            };
            let mut reason = place(&problem, &anchors);
            reason.line = format!("{LIVE}{}", reason.line);
            reason.live = true;
            self.reasons.push(reason);
        }
    }

    /// The live check's marks, placed and not.
    pub fn live_reasons(&self) -> impl Iterator<Item = &Reason> {
        self.reasons.iter().filter(|reason| reason.live)
    }
}

impl State {
    /// Clears all reasons when a new saved set arrives or edits are discarded.
    pub(super) fn clear_config_reasons(&mut self) {
        self.config.reasons.clear();
        self.sync_live_check();
    }
}
