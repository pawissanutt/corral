//! Settings › Configuration › Automations' schedule over the sample's rules: find a slot, open
//! it, edit the rule's time, read the draft's dates, discard, and find the saved slots unchanged.

use std::time::Duration;

use nsh_engine::EngineConfig;
use nsh_testing::{Headless, Screen};

use super::{desktop, phone, preview};

/// Every slot the schedule draws, by test id.
fn slots(screen: &Screen) -> Vec<String> {
    let mut ids: Vec<String> = screen
        .layout_nodes()
        .iter()
        .filter_map(|node| node.test_id.as_deref().map(str::to_owned))
        .filter(|id| id.starts_with("slot-"))
        .collect();
    ids.sort();
    ids.dedup();
    ids
}

fn texts_of(screen: &Screen, id: &str) -> Vec<String> {
    screen
        .layout_nodes()
        .iter()
        .filter(|node| node.test_id.as_deref() == Some(id))
        .filter_map(|node| node.text.as_ref().map(|text| text.text.text.clone()))
        .collect()
}

fn joined(screen: &Screen, id: &str) -> String {
    texts_of(screen, id).join("\n")
}

/// Waits until the words under `id` satisfy `done`, then returns them.
fn settled(app: &mut Headless, id: &str, done: impl Fn(&str) -> bool) -> String {
    app.wait_until(id, Duration::from_secs(5), |screen| {
        done(&joined(screen, id))
    })
    .unwrap();
    joined(app.screen(), id)
}

fn journey(config: EngineConfig, view: &str) {
    let mut app = preview(config, &[]);
    app.press("id:nav-settings").unwrap();
    app.press("id:settings-config").unwrap();
    app.press("id:tab-config-8").unwrap();
    app.wait_for(&format!("id:{view}")).unwrap();
    // Next week lies wholly ahead of now, whenever the test runs.
    let this_week = settled(&mut app, "schedule-range", |range| !range.is_empty());
    app.press("id:btn-schedule-later").unwrap();
    settled(&mut app, "schedule-range", |range| range != this_week);
    let saved = slots(app.screen());
    let slot_of = |rule: &str| {
        saved
            .iter()
            .filter(|id| id.starts_with(&format!("slot-{rule}-")))
            .min_by_key(|id| id.rsplit('-').next().unwrap().parse::<i64>().unwrap())
            .cloned()
            .unwrap()
    };
    // The two rules due at 09:00 UTC on Monday are both there, at the same minute.
    let monday = slot_of("monday-plan");
    let minute = monday.rsplit('-').next().unwrap();
    assert!(
        saved.contains(&format!("slot-weekday-review-{minute}")),
        "{saved:?}"
    );
    assert!(saved.iter().any(|id| id.starts_with("slot-board-sweep-")));
    // Event-driven rules have no slot but stay listed.
    assert!(!saved.iter().any(|id| id.starts_with("slot-on-block-")));
    app.wait_for("id:schedule-quiet-on-block").unwrap();

    app.press(&format!("id:{monday}")).unwrap();
    let detail = settled(&mut app, "schedule-detail-line", |words| {
        words.contains("Agent:")
    });
    for words in [
        "Agent: triage",
        "Instructions: Read each blocked task",
        "Recurrence: UTC: At 09:00, on Monday",
        "No outcome observed yet.",
    ] {
        assert!(detail.contains(words), "{words} in {detail}");
    }

    let preview_id = "config-automation-preview-monday-plan-line";
    settled(&mut app, preview_id, |words| {
        words.starts_with("Next 3 scheduled slots:")
    });
    let field = "id:field-config-automation.rules.monday-plan.cron";
    app.clear(field).unwrap();
    app.type_text(field, "30 14 * * 2").unwrap();
    let draft = settled(&mut app, preview_id, |words| {
        words.starts_with("Draft preview, not saved")
    });
    assert_eq!(draft.matches("• ").count(), 3, "{draft}");
    assert_eq!(
        slots(app.screen()),
        saved,
        "a draft never moves the saved schedule"
    );

    app.clear(field).unwrap();
    app.type_text(field, "0 9 * *").unwrap();
    settled(&mut app, preview_id, |words| {
        words.starts_with("No preview:")
    });

    app.press("id:btn-config-discard").unwrap();
    settled(&mut app, preview_id, |words| {
        words.starts_with("Next 3 scheduled slots:")
    });
    assert_eq!(slots(app.screen()), saved);
}

#[test]
fn wide_schedule_journey_keeps_the_saved_slots() {
    journey(desktop(), "schedule-week");
}

#[test]
fn narrow_schedule_journey_uses_the_agenda() {
    journey(phone(), "schedule-agenda");
}
