use super::*;
use crate::model::settings::document::Path;
use crate::model::settings::editor::{Edit, LIVE};
use corral_protocol::config::ConfigCheckProblem;
use serde_json::json;

const SAVED: &str = "[profiles.fast]\nharness = \"pi\"\n";

fn state() -> State {
    let mut state = State::default();
    state.config.saved = Some(SAVED.into());
    state.config.draft = SAVED.into();
    state
}

fn reply(problems: &[(&str, &str)]) -> Operation {
    let problems: Vec<ConfigCheckProblem> = problems
        .iter()
        .map(|(key, message)| ConfigCheckProblem {
            file: None,
            key: Some((*key).into()),
            message: (*message).into(),
        })
        .collect();
    Operation {
        method: "config.check".into(),
        loading: false,
        value: Some(json!({ "ok": problems.is_empty(), "problems": problems })),
        error: None,
        refusal: None,
    }
}

fn config_key() -> Path {
    Path::entry("profiles", "fast", "config")
}

/// Asks about the draft as it is now under `key`.
fn ask(state: &mut State, key: &str) {
    assert!(state.want_live_check().is_some());
    state.live_check.sent(Id::from(key), true);
}

/// A reply about a draft the owner has since changed lands after the newer request left: it
/// must neither mark fields nor hold Save off.
#[test]
fn a_reply_for_an_older_draft_is_dropped() {
    let mut state = state();
    state.edit_config(Edit::Text(config_key(), "nope".into()));
    ask(&mut state, "first");
    state.edit_config(Edit::Text(config_key(), "main".into()));
    ask(&mut state, "second");
    state.settle_live_check(
        &Id::from("first"),
        &reply(&[("profiles.fast.config", "unknown config")]),
    );
    assert_eq!(state.config.live_reasons().count(), 0);
    assert_eq!(state.live_blocking(), 0);
    assert!(state.live_check.checking());
    state.settle_live_check(&Id::from("second"), &reply(&[]));
    assert!(!state.live_check.checking());
    assert_eq!(state.live_blocking(), 0);
}

/// A problem the check names by key shows on that key's field, marked as the live check's.
#[test]
fn a_problem_lands_on_its_key() {
    let mut state = state();
    state.edit_config(Edit::Text(config_key(), "nope".into()));
    ask(&mut state, "check");
    state.settle_live_check(
        &Id::from("check"),
        &reply(&[("profiles.fast.config", "unknown config \"nope\"")]),
    );
    let key = config_key();
    let on_field: Vec<&str> = state.config.reasons_at(&key).collect();
    assert_eq!(on_field.len(), 1);
    assert!(on_field[0].starts_with(LIVE), "{on_field:?}");
}

/// Save is off while the check of the draft as it is now found problems; an edit since makes
/// that answer about another draft, so Save is on again until the next check answers.
#[test]
fn save_is_held_only_by_the_current_drafts_problems() {
    let mut state = state();
    state.edit_config(Edit::Text(config_key(), "nope".into()));
    ask(&mut state, "check");
    assert_eq!(state.live_blocking(), 0, "a pending check never blocks");
    state.settle_live_check(
        &Id::from("check"),
        &reply(&[("profiles.fast.config", "unknown config \"nope\"")]),
    );
    assert_eq!(state.live_blocking(), 1);
    state.edit_config(Edit::Text(config_key(), "nope2".into()));
    assert_eq!(state.live_blocking(), 0);
    // Back at the saved file: no check, no marks.
    state.discard_config();
    assert!(state.want_live_check().is_none());
    assert_eq!(state.config.live_reasons().count(), 0);
}

#[test]
fn edits_and_failed_checks_leave_no_stale_field_marks() {
    let mut state = state();
    state.edit_config(Edit::Text(config_key(), "first".into()));
    ask(&mut state, "first");
    let problem = reply(&[("profiles.fast.config", "unknown config")]);
    state.settle_live_check(&Id::from("first"), &problem);
    assert_eq!(state.config.live_reasons().count(), 1);

    let model = Path::entry("profiles", "fast", "model");
    state.edit_config(Edit::Text(model, "second".into()));
    let immediately = state.config.live_reasons().count();
    ask(&mut state, "second");
    // A direct draft writer, like a profile preset, can change it before the observer
    // or the next debounce runs. The reply must independently check its request.
    state.config.draft.push_str("\n[limits]\nrunning = 4\n");
    state.settle_live_check(&Id::from("second"), &problem);
    let after_old_reply = state.config.live_reasons().count();
    assert_eq!(state.live_blocking(), 0);
    ask(&mut state, "third");
    let failed = Operation {
        value: None,
        ..problem
    };
    state.settle_live_check(&Id::from("third"), &failed);
    assert!(!state.live_check.checking());
    assert_eq!(
        [
            immediately,
            after_old_reply,
            state.config.live_reasons().count()
        ],
        [0; 3]
    );
}
