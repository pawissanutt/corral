//! Review: the sheet over the Workspace sections that shows the draft's diff per file of the
//! set (`save_review`), open while the draft differs from the saved set. It holds which file it
//! shows; a hunk's Open field closes it and shows the key's field (`State::show_config`), or the
//! file as text when the form has no field for the key.

use super::super::State;
use super::super::document::Path;
use super::super::form;
use super::super::save_review;
use super::Part;
use crate::model::effect::Effect;

impl super::Editor {
    /// Whether Review shows: opened, and the draft still differs.
    pub fn reviewing(&self) -> bool {
        self.review.is_some() && self.dirty()
    }
}

impl State {
    /// Opens Review on the first changed file; nothing without unsaved edits.
    pub fn open_review(&mut self) -> Vec<Effect> {
        if !self.config.dirty() {
            return Vec::new();
        }
        let first = save_review::review(&self.config)
            .into_iter()
            .next()
            .map_or_else(|| super::MAIN.to_owned(), |file| file.name);
        self.config.review = Some(first);
        Vec::new()
    }

    pub fn close_review(&mut self) -> Vec<Effect> {
        self.config.review = None;
        Vec::new()
    }

    /// Shows another changed file in Review.
    pub fn review_file(&mut self, name: String) -> Vec<Effect> {
        if self.config.review.is_some() {
            self.config.review = Some(name);
        }
        Vec::new()
    }

    /// A hunk's Open field: closes Review and shows the field of `key`, else `file` as text.
    pub fn open_hunk(&mut self, file: String, key: Option<Path>) -> Vec<Effect> {
        self.config.review = None;
        if let Some(key) = key.filter(|key| form::locate(key).is_some()) {
            return self.show_config(&key);
        }
        self.show_file(file);
        self.config_part(Part::File);
        vec![Effect::ShowPart(Part::File)]
    }
}
