use super::*;

fn doc(rules: &str) -> DocumentMut {
    format!("[automation.agents.ops]\nprofile = 'pi'\ninstructions = 'Inspect the board'\n{rules}")
        .parse()
        .unwrap()
}

fn rule(id: &str, trigger: &str, enabled: bool) -> String {
    format!("[automation.rules.{id}]\nagent = 'ops'\n{trigger}\nenabled = {enabled}\n")
}

fn second(text: &str) -> u64 {
    text.parse::<Timestamp>().unwrap().as_second() as u64
}

fn shown(week: &Week) -> Vec<(String, Vec<String>)> {
    week.days
        .iter()
        .map(|day| {
            (
                day.title.clone(),
                day.entries.iter().map(Entry::label).collect(),
            )
        })
        .collect()
}

fn minutes(week: &Week) -> Vec<i64> {
    week.days
        .iter()
        .flat_map(|day| day.entries.iter().map(|entry| entry.first().minute))
        .collect()
}

/// 02:30 UTC is 21:30 the evening before in New York: the slot belongs to the local day it falls
/// on, and the UTC view puts the same minute on the next day.
#[test]
fn a_slot_falls_on_its_local_day_across_the_utc_date_boundary() {
    let rules = rules(&doc(&rule("nightly", "cron = '30 2 * * *'", true)));
    let york = TimeZone::get("America/New_York").unwrap();
    let now = second("2026-12-01T12:00:00Z"); // Tuesday, 07:00 in New York
    let mut state = State::default();
    let local = week(&rules, &state, &york, now);
    assert_eq!(local.range, "30 Nov – 6 Dec 2026");
    assert!(local.zone.contains("America/New_York"));
    let days = shown(&local);
    assert_eq!(days[0], ("Mon 30 Nov".into(), vec![]), "before now");
    assert_eq!(days[1].1, ["21:30 nightly"]);
    state.act(Action::Zone(Zone::Utc));
    let utc = week(&rules, &state, &york, now);
    let days = shown(&utc);
    assert!(days[1].1.is_empty(), "02:30 UTC on Tuesday has passed");
    assert_eq!(days[2], ("Wed 2 Dec".into(), vec!["02:30 nightly".into()]));
    assert_eq!(
        local.days[1].entries[0].first().minute,
        utc.days[2].entries[0].first().minute
    );
    // Both zones list the same instants where their weeks overlap.
    let overlap = |week: &Week| {
        let end = second("2026-12-06T05:00:00Z") as i64 / 60;
        minutes(week)
            .into_iter()
            .filter(|m| *m < end)
            .collect::<Vec<_>>()
    };
    assert_eq!(overlap(&local), overlap(&utc));
}

/// New York leaves daylight saving on 1 Nov 2026: a fixed UTC slot moves an hour earlier on the
/// local clock, the local day holds 25 hourly slots, and the UTC view never moves.
#[test]
fn a_daylight_saving_change_moves_the_local_clock_not_the_schedule() {
    let rules = rules(&doc(&format!(
        "{}{}",
        rule("daily", "cron = '0 14 * * *'", true),
        rule("hourly", "cron = '0 * * * *'", true)
    )));
    let york = TimeZone::get("America/New_York").unwrap();
    let now = second("2026-10-28T12:00:00Z");
    let mut state = State::default();
    let local = week(&rules, &state, &york, now);
    let daily = |week: &Week, day: usize| {
        week.days[day]
            .entries
            .iter()
            .find(|entry| entry.first().rule == "daily")
            .map(Entry::label)
    };
    assert_eq!(
        daily(&local, 5).as_deref(),
        Some("10:00 daily"),
        "Sat 31 Oct, EDT"
    );
    assert_eq!(
        daily(&local, 6).as_deref(),
        Some("09:00 daily"),
        "Sun 1 Nov, EST"
    );
    let hourly = |day: &Day| {
        day.entries.iter().find_map(|entry| match entry {
            Entry::Dense { first, count, .. } if first.rule == "hourly" => Some(*count),
            _ => None,
        })
    };
    assert_eq!(hourly(&local.days[5]), Some(24));
    assert_eq!(hourly(&local.days[6]), Some(25));
    state.act(Action::Zone(Zone::Utc));
    let utc = week(&rules, &state, &york, now);
    for day in 3..7 {
        assert_eq!(daily(&utc, day).as_deref(), Some("14:00 daily"));
    }
}

/// A rule firing every minute folds into one bounded entry a day; coincident rules stay two
/// entries; paused and event rules never show as upcoming.
#[test]
fn dense_coincident_paused_and_event_rules() {
    let rules = rules(&doc(&[
        rule("every", "cron = '* * * * *'", true),
        rule("weekday", "cron = '0 9 * * 1-5'", true),
        rule("monday", "cron = '0 9 * * 1'", true),
        rule("paused", "cron = '0 10 * * *'", false),
        rule("block", "event = 'blocked'", true),
        rule("broken", "cron = '0 9 * *'", true),
    ]
    .concat()));
    let state = State {
        week: 1,
        zone: Zone::Utc,
        ..State::default()
    };
    let next = week(
        &rules,
        &state,
        &TimeZone::UTC,
        second("2026-12-01T12:00:00Z"),
    );
    assert_eq!(next.range, "7 Dec – 13 Dec 2026");
    let monday = shown(&next).remove(0).1;
    assert_eq!(
        monday,
        [
            "From 00:00 every · at least 288 slots",
            "09:00 monday",
            "09:00 weekday"
        ]
    );
    assert!(next.days.iter().all(|day| day.entries.len() <= 3));
    let quiet: Vec<_> = next.quiet.iter().map(|quiet| quiet.rule.as_str()).collect();
    assert_eq!(quiet, ["paused", "block", "broken"]);
    assert!(
        next.quiet[2]
            .words
            .starts_with("No slots: This cron cannot be scheduled")
    );
}

#[test]
fn a_draft_preview_is_labelled_and_reads_the_scheduler() {
    let york = TimeZone::get("America/New_York").unwrap();
    let now = second("2026-12-01T12:00:00Z");
    let saved = doc(&rule("review", "cron = '0 9 * * 1-5'", true));
    let unchanged = preview(Some(&saved), &saved, "review", &TimeZone::UTC, now);
    let Preview::Dates {
        draft: false,
        paused: false,
        dates,
    } = unchanged
    else {
        panic!("{unchanged:?}")
    };
    assert_eq!(dates[0], "Wed 2 Dec 2026, 09:00 UTC");
    let edited = doc(&rule("review", "cron = '30 1 * * *'", true));
    let draft = preview(Some(&saved), &edited, "review", &york, now);
    assert_eq!(
        draft,
        Preview::Dates {
            draft: true,
            paused: false,
            dates: vec![
                "Tue 1 Dec 2026, 20:30 EST".into(),
                "Wed 2 Dec 2026, 20:30 EST".into(),
                "Thu 3 Dec 2026, 20:30 EST".into(),
            ],
        }
    );
    assert!(draft.title().starts_with("Draft preview, not saved"));
    let interval = doc(&rule(
        "review",
        "interval = { every_hours = 48, anchor = '2026-11-30T09:00:00Z' }",
        true,
    ));
    let Preview::Dates { dates, .. } =
        preview(Some(&saved), &interval, "review", &TimeZone::UTC, now)
    else {
        panic!()
    };
    assert_eq!(dates[0], "Wed 2 Dec 2026, 09:00 UTC");
    for bad in [
        "cron = '0 9 * *'",
        "cron = '@daily'",
        "interval = { every_hours = 0, anchor = '2026-11-30T09:00:00Z' }",
    ] {
        let shown = preview(
            Some(&saved),
            &doc(&rule("review", bad, true)),
            "review",
            &TimeZone::UTC,
            now,
        );
        assert!(matches!(shown, Preview::Unsupported(_)), "{bad}: {shown:?}");
    }
    let event = doc(&rule("review", "event = 'blocked'", true));
    assert_eq!(
        preview(Some(&saved), &event, "review", &TimeZone::UTC, now),
        Preview::None
    );
}

#[test]
fn details_name_the_rule_and_only_observed_outcomes() {
    let saved = doc(&rule("review", "cron = '0 9 * * 1-5'", true));
    let rules = rules(&saved);
    let pick = Pick {
        rule: "review".into(),
        minute: second("2026-12-02T09:00:00Z") as i64 / 60,
    };
    let now = second("2026-12-01T12:00:00Z");
    let none = detail(&saved, &rules, &pick, &TimeZone::UTC, now, None).unwrap();
    assert_eq!(none.at, "Scheduled for Wed 2 Dec 2026, 09:00 UTC");
    assert_eq!(none.agent, "ops");
    assert_eq!(none.instructions, "Inspect the board");
    assert_eq!(none.next.len(), NEXT);
    assert_eq!(none.observed, ["No outcome observed yet."]);
    let health = AutomationHealth {
        rule: "review".into(),
        last_at: Some("2026-12-01T09:00:00Z".into()),
        outcome: Some("sent".into()),
        error: None,
        chat: Some("A-7".into()),
        next_run_utc: None,
    };
    let seen = detail(&saved, &rules, &pick, &TimeZone::UTC, now, Some(&health)).unwrap();
    assert_eq!(
        seen.observed,
        ["Last observed: sent at Tue 1 Dec 2026, 09:00 UTC"]
    );
    assert_eq!(seen.chat.as_deref(), Some("A-7"));
}

#[test]
fn picking_a_slot_again_closes_it() {
    let mut state = State::default();
    let pick = Pick {
        rule: "r".into(),
        minute: 5,
    };
    state.act(Action::Pick(pick.clone()));
    assert_eq!(state.picked.as_ref(), Some(&pick));
    state.act(Action::Pick(pick));
    assert_eq!(state.picked, None);
    assert_eq!(state.layout(true), Layout::Agenda);
    assert_eq!(state.layout(false), Layout::Week);
}

/// A pattern the parser accepts but no date matches, and an interval past the calendar, are
/// told as having no upcoming slot rather than drawn with empty dates.
#[test]
fn a_trigger_with_no_upcoming_slot_says_so() {
    let now = second("2026-12-01T12:00:00Z");
    let never = doc(&format!(
        "{}{}",
        rule("never", "cron = '0 9 31 2 *'", true),
        rule(
            "far",
            "interval = { every_hours = 4294967295, anchor = '2026-11-30T09:00:00Z' }",
            true
        )
    ));
    let rules = rules(&never);
    let week = week(&rules, &State::default(), &TimeZone::UTC, now);
    assert!(week.is_empty());
    let quiet: Vec<_> = week.quiet.iter().map(|quiet| quiet.rule.as_str()).collect();
    assert_eq!(quiet, ["never", "far"]);
    assert!(week.quiet.iter().all(|quiet| quiet.words.ends_with(NEVER)));
    for id in ["never", "far"] {
        let shown = preview(None, &never, id, &TimeZone::UTC, now);
        assert_eq!(shown, Preview::Unsupported(NEVER.into()), "{id}");
    }
}

/// A slot picked before the rule was saved with another time no longer has details.
#[test]
fn a_pick_the_saved_rule_no_longer_has_shows_nothing() {
    let now = second("2026-12-01T12:00:00Z");
    let pick = Pick {
        rule: "review".into(),
        minute: second("2026-12-02T09:00:00Z") as i64 / 60,
    };
    let moved = doc(&rule("review", "cron = '30 9 * * *'", true));
    assert_eq!(
        detail(&moved, &rules(&moved), &pick, &TimeZone::UTC, now, None),
        None
    );
    let paused = doc(&rule("review", "cron = '0 9 * * *'", false));
    assert_eq!(
        detail(&paused, &rules(&paused), &pick, &TimeZone::UTC, now, None),
        None
    );
    let mut state = State {
        picked: Some(pick),
        ..State::default()
    };
    state.act(Action::Later);
    assert_eq!(state.picked, None);
}

#[test]
fn an_untimed_report_is_not_called_an_observed_firing() {
    let saved = doc(&rule("review", "cron = '0 9 * * *'", true));
    let pick = Pick {
        rule: "review".into(),
        minute: second("2026-12-02T09:00:00Z") as i64 / 60,
    };
    let health = AutomationHealth {
        rule: "review".into(),
        last_at: None,
        outcome: Some("blocked".into()),
        error: None,
        chat: None,
        next_run_utc: None,
    };
    let now = second("2026-12-01T12:00:00Z");
    let shown = detail(
        &saved,
        &rules(&saved),
        &pick,
        &TimeZone::UTC,
        now,
        Some(&health),
    );
    assert_eq!(
        shown.unwrap().observed,
        ["Host reports: blocked. No firing observed."]
    );
}
