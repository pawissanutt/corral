use super::*;

fn doc(text: &str) -> DocumentMut {
    document::parse(text).expect("fixture parses")
}

const SETS: &str = r#"
[profiles.worker]
harness = "pi"
config = "coding"

[profiles.child]
extends = "worker"

[configs.coding]
mcp = []

[configs.coding.delegation]
children = ["worker"]

[[configs.coding.delegation.routes]]
match = "docs"
kind = "explore"
profile = "default"
strategy = "when_delegating"

[configs.plain]
mcp = []
"#;

#[test]
fn a_set_without_a_delegation_table_is_told_apart() {
    let doc = doc(SETS);
    assert!(has_delegation(&doc, "coding"));
    assert!(!has_delegation(&doc, "plain"));
}

#[test]
fn the_listing_names_the_profiles_using_each_set() {
    let rows = summaries(&doc(SETS));
    let coding = rows.iter().find(|row| row.name == "coding");
    let plain = rows.iter().find(|row| row.name == "plain");
    assert_eq!(
        coding.map(|row| row.used_by.clone()),
        Some(vec!["worker".to_owned(), "child".to_owned()])
    );
    assert_eq!(plain.map(|row| row.used_by.len()), Some(0));
}

#[test]
fn hints_are_titled_as_hints_and_keep_their_place_for_removal() {
    let groups = groups(&doc(SETS), "coding");
    let hint = groups.iter().find(|group| group.rule == Some(0));
    assert!(
        hint.and_then(|group| group.title.as_deref())
            .is_some_and(|title| title.starts_with("Hint"))
    );
}
