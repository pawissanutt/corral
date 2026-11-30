use super::*;

const EXAMPLES: &str = include_str!("../../../../docs/contracts/reading-marks-v1/examples.json");

/// The shared fixture's settings cases: trimming, refusals, the 32-entry window and keeping
/// the first of each case-folded phrase, in the owner's casing.
#[test]
fn stored_phrase_lists_load_as_the_shared_fixture_says() {
    let examples: serde_json::Value = serde_json::from_str(EXAMPLES).unwrap();
    let lists = examples["phraseLists"].as_array().unwrap();
    assert!(!lists.is_empty());
    for case in lists {
        let effective: Vec<String> = case["effective"]
            .as_array()
            .unwrap()
            .iter()
            .map(|entry| entry.as_str().unwrap().to_owned())
            .collect();
        assert_eq!(
            effective_phrases(&case["input"]),
            effective,
            "{}",
            case["id"]
        );
    }
}

/// The editor refuses what loading would skip, and never truncates a long phrase.
#[test]
fn the_editor_refuses_invalid_duplicate_and_excess_phrases() {
    assert_eq!(add_phrase(&[], "  café "), Ok(vec!["café".to_owned()]));
    let list = vec!["Café".to_owned()];
    assert_eq!(add_phrase(&list, "CAFÉ"), Err(PhraseError::Duplicate));
    assert_eq!(add_phrase(&list, "   "), Err(PhraseError::Empty));
    assert_eq!(add_phrase(&list, "a\tb"), Err(PhraseError::Control));
    assert_eq!(
        add_phrase(&list, &"x".repeat(MAX_PHRASE_SCALARS + 1)),
        Err(PhraseError::TooLong)
    );
    let full: Vec<String> = (0..MAX_PHRASES).map(|n| format!("p{n}")).collect();
    assert_eq!(add_phrase(&full, "new"), Err(PhraseError::Full));
}

/// Folding is locale-free simple folding: an accented capital matches, a dotless i, a
/// decomposed accent or a sharp s's expansion does not.
#[test]
fn folding_is_simple_and_locale_free() {
    assert_eq!(marks::folded("CAFÉ"), marks::folded("café"));
    assert_eq!(marks::fold('\u{212a}'), marks::fold('k'));
    assert_ne!(marks::fold('ı'), marks::fold('i'));
    assert_ne!(marks::folded("cafe\u{301}"), marks::folded("café"));
    assert_ne!(marks::folded("STRASSE"), marks::folded("Straße"));
}
