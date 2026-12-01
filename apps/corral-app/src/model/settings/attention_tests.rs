use super::*;
use corral_protocol::rows::{ExtensionHealth, SettingsSnapshot};

fn item(severity: Severity) -> Item {
    Item {
        severity,
        text: String::new(),
        key: None,
        home: Home::Overview,
        action: "Open",
    }
}

/// A setup note never raises the Overview badge, and a problem alone turns it to the fail tone.
#[test]
fn the_overview_badge_counts_only_what_needs_attention() {
    assert_eq!(Badge::of(&[item(Severity::Info)]), None);
    let warned = Badge::of(&[item(Severity::Info), item(Severity::Warning)]);
    assert_eq!(
        warned,
        Some(Badge {
            count: 1,
            problem: false
        })
    );
    let failed = Badge::of(&[item(Severity::Warning), item(Severity::Problem)]);
    assert_eq!(
        failed,
        Some(Badge {
            count: 2,
            problem: true
        })
    );
}

#[test]
fn an_unreachable_rule_warns_without_treating_its_pi_profile_as_a_worker() {
    let view = r#"
[projects.repo]
path = '.'
[profiles.worker]
harness = 'pi'
[profiles.stranded]
harness = 'pi'
[[routing]]
profile = 'worker'
[[routing]]
kind = ['bug']
profile = 'stranded'
"#
    .parse()
    .unwrap();
    let items = items(&view, &Feed::default());
    assert!(items.iter().any(|item| {
        item.severity == Severity::Warning
            && item.key == Some(Path(vec![Seg::Key("routing".into()), Seg::Index(1)]))
    }));
    let warns_about_capability_set = |name| {
        items.iter().any(|item| {
            item.severity == Severity::Warning
                && item.key == Some(Path::entry("profiles", name, "config"))
        })
    };
    assert!(warns_about_capability_set("worker"));
    assert!(!warns_about_capability_set("stranded"));
}

#[test]
fn a_skipped_extension_event_still_needs_attention_without_a_last_error() {
    let view = "[projects.repo]\npath = '.'\n[extensions.sync]\nrun = 'sync'"
        .parse()
        .unwrap();
    let feed = Feed {
        settings: Some(SettingsSnapshot {
            extensions: vec![ExtensionHealth {
                name: "sync".into(),
                shapes: vec![],
                enabled: true,
                last_error: None,
                skipped: 1,
            }],
            ..SettingsSnapshot::default()
        }),
        ..Feed::default()
    };
    let items = items(&view, &feed);
    assert_eq!(items[0].home, Home::Extensions);
    assert_eq!(items[0].severity, Severity::Warning);
    assert_eq!(count(&items), 1); // Build without a default is only a setup note.
}
