use super::*;

#[test]
fn exact_label_ranks_before_a_partial_match_in_another_fields_value() {
    let wanted = Path::of(&["limits", "running"]);
    let title = labels::label(&wanted).unwrap().title;
    let view = format!("[profiles.worker]\ndescription = '{title}'")
        .parse()
        .unwrap();
    let hits = search(&view, &title.to_uppercase());
    assert_eq!(hits.first().map(|hit| &hit.key), Some(&wanted));
    assert!(
        hits.iter()
            .any(|hit| hit.key == Path::entry("profiles", "worker", "description"))
    );
}

#[test]
fn a_named_entry_and_a_fixed_section_have_distinct_destinations() {
    let view = "[configs.trace]\nmcp = ['docs']".parse().unwrap();
    let hits = search(&view, "TRACE");
    assert_eq!(hits[0].key, Path::of(&["configs", "trace"]));
    let hits = search(&view, "Theme");
    assert_eq!(hits[0].home, Home::Appearance);
    assert!(hits[0].key.0.is_empty());
}
