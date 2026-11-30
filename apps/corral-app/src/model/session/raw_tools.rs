//! A transcript row opening and folding, and this device's choice to allow raw tool details.
//! A tool row's own disclosures (`<key>#more-output`, `<key>#raw-details`) close with the row
//! and with Expand all, and raw details close everywhere when the device stops allowing them,
//! so allowing them again never opens one by itself.

use super::transcript::{EXPAND_ALL, MORE_OUTPUT, RAW_DETAILS};
use super::{State, Ui};

fn disclosure(key: &str) -> bool {
    key.ends_with(MORE_OUTPUT) || key.ends_with(RAW_DETAILS)
}

impl State {
    /// Allows or stops raw tool details on every session page of this device.
    pub fn set_raw_tools(&mut self, allowed: bool) {
        self.raw_tools = allowed;
        for ui in self.sessions.values_mut() {
            ui.raw_tools = allowed;
            if !allowed {
                ui.expanded.retain(|key| !key.ends_with(RAW_DETAILS));
            }
        }
    }
}

impl Ui {
    /// Opens or folds the row `key` as it shows: while Expand all is on, a row's key in the set
    /// folds it, so a press flips what shows rather than the key. Whether it now shows.
    pub(super) fn toggle_row(&mut self, key: String) -> bool {
        let inner = disclosure(&key);
        // Expand all inverts rows, never itself nor a row's own disclosures.
        let inverted = !inner && key != EXPAND_ALL && self.expanded.contains(EXPAND_ALL);
        let listed = self.expanded.remove(&key);
        if !listed {
            self.expanded.insert(key.clone());
        }
        let shown = !listed != inverted;
        if key == EXPAND_ALL {
            self.expanded.retain(|key| !disclosure(key));
        } else if !shown && !inner {
            let own = [format!("{key}{MORE_OUTPUT}"), format!("{key}{RAW_DETAILS}")];
            self.expanded.retain(|key| !own.contains(key));
        }
        shown
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stopping_raw_details_closes_them_and_allowing_them_again_opens_none() {
        let mut state = State::default();
        state.set_raw_tools(true);
        let ui = state.ui_mut(&"A-1".into());
        assert!(ui.raw_tools, "a page opened after the choice follows it");
        ui.toggle_row("call:c1".into());
        ui.toggle_row(format!("call:c1{RAW_DETAILS}"));
        state.set_raw_tools(false);
        let ui = state.ui("A-1");
        assert!(!ui.raw_tools);
        assert!(ui.expanded.contains("call:c1"));
        assert!(!ui.expanded.contains(&format!("call:c1{RAW_DETAILS}")));
        state.set_raw_tools(true);
        assert!(
            !state
                .ui("A-1")
                .expanded
                .contains(&format!("call:c1{RAW_DETAILS}"))
        );
    }

    #[test]
    fn folding_a_row_or_expand_all_closes_its_own_disclosures() {
        let mut ui = Ui::default();
        ui.toggle_row("call:c1".into());
        ui.toggle_row(format!("call:c1{MORE_OUTPUT}"));
        ui.toggle_row(format!("call:c1{RAW_DETAILS}"));
        ui.toggle_row("call:c1".into());
        assert!(ui.expanded.is_empty());
        ui.toggle_row("call:c2".into());
        ui.toggle_row(format!("call:c2{RAW_DETAILS}"));
        ui.toggle_row(EXPAND_ALL.into());
        assert_eq!(
            ui.expanded.iter().collect::<Vec<_>>(),
            [EXPAND_ALL, "call:c2"]
        );
    }

    #[test]
    fn under_expand_all_folding_then_reopening_a_row_opens_none_of_its_disclosures() {
        let mut ui = Ui::default();
        ui.toggle_row(EXPAND_ALL.into());
        assert!(
            ui.toggle_row(format!("call:c1{RAW_DETAILS}")),
            "raw details open"
        );
        assert!(
            !ui.toggle_row("call:c1".into()),
            "the first press folds the shown row"
        );
        assert!(!ui.expanded.contains(&format!("call:c1{RAW_DETAILS}")));
        assert!(
            ui.toggle_row("call:c1".into()),
            "the second press shows it again"
        );
        assert!(!ui.expanded.contains(&format!("call:c1{RAW_DETAILS}")));
    }
}
