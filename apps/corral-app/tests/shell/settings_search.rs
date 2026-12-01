//! Settings search: a typed query and Enter open the field it names with the keys in it, on
//! the desktop's sidebar field and in a terminal's search in the page's place.

use super::*;

/// Opening a hit has to land in the field, not only on its page: the keys typed next edit it.
fn search_then_type(mut app: Headless) {
    app.wait_for("id:nav-settings").unwrap();
    app.press_key("/").unwrap();
    app.wait_for("id:field-settings-search").unwrap();
    app.type_text("id:field-settings-search", "Running tasks at once")
        .unwrap();
    app.wait_for("id:settings-hit-0").unwrap();
    app.press_key("enter").unwrap();
    let field = "id:field-config-limits.running";
    app.wait_for(field).unwrap();
    let before = app.screen().input_text(field).unwrap().map(str::to_owned);
    app.press_key("9").unwrap();
    let after = app.screen().input_text(field).unwrap().map(str::to_owned);
    assert_ne!(after, before, "the keys went elsewhere");
    assert!(after.is_some_and(|text| text.contains('9')));
}

#[test]
fn a_searched_setting_opens_with_the_keys_in_its_field() {
    let stored = [
        ("corral.destination", "settings"),
        ("corral.settings", "general"),
    ];
    search_then_type(preview(desktop(), &stored));
    search_then_type(preview(terminal_80(), &stored));
}
