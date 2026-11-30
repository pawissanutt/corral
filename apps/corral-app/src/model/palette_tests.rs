use super::*;

fn vars(json: &str, slot: &str) -> Map<String, Value> {
    let theme: Value = serde_json::from_str(json).unwrap();
    theme["cssVars"][slot].as_object().unwrap().clone()
}

#[test]
fn an_owner_who_never_picked_a_palette_keeps_the_original_theme() {
    assert_eq!(
        theme(&Palettes::default(), Look::Catalog, MarkdownStyle::Quiet),
        None
    );
    assert_eq!(parse_slot(None), None);
    assert_eq!(parse_slot(Some(ORIGINAL)), None);
}

#[test]
fn every_original_colour_is_replaced_by_a_role_every_preset_has() {
    let base = vars(BASE_THEME, "dark");
    let mapped: Vec<&str> = ROLES.iter().map(|(token, _)| *token).collect();
    let left: Vec<&String> = base
        .keys()
        .filter(|key| !mapped.contains(&key.as_str()))
        .collect();
    assert!(
        left.is_empty(),
        "original colours left under a palette: {left:?}"
    );
    for (id, preset) in &theme_catalog::catalog().unwrap().presets {
        for (_, role) in ROLES.iter().filter(|(_, role)| !role.starts_with('#')) {
            assert!(preset.roles.contains_key(*role), "{id} lacks {role}");
        }
    }
}

#[test]
fn a_named_slot_replaces_only_its_appearance() {
    let palettes = Palettes {
        light: None,
        dark: Some("dracula-dark".to_owned()),
    };
    let json = theme(&palettes, Look::Catalog, MarkdownStyle::Quiet).unwrap();
    let dracula = drawn(Some("dracula-dark"), Appearance::Dark).unwrap().1;
    assert_eq!(
        vars(&json, "dark")["background"],
        dracula.roles["background"]
    );
    assert_eq!(vars(&json, "light"), vars(BASE_THEME, "light"));
}

#[test]
fn a_wrong_appearance_or_unknown_slot_draws_the_slot_default() {
    assert_eq!(
        drawn(Some("dracula-dark"), Appearance::Light).unwrap().0,
        "corral-light"
    );
    assert_eq!(
        drawn(Some("from-a-newer-build"), Appearance::Dark)
            .unwrap()
            .0,
        "corral-dark"
    );
}

/// The original theme draws the tokens palettes added exactly as it drew before: the word tint
/// and the shell controls' ring as they were, the underline and preview fills clear.
#[test]
fn the_tokens_palettes_added_keep_the_original_look() {
    for slot in ["light", "dark"] {
        let base = vars(BASE_THEME, slot);
        assert_eq!(base["diff-add-word"], base["ok"]);
        assert_eq!(base["diff-del-word"], base["fail"]);
        assert_eq!(base["shell-control-focus"], base["focus"]);
    }
    let tokens = nsh_base::tokens_of(Some(BASE_THEME)).unwrap();
    for key in [
        "diff-add-mark",
        "diff-del-mark",
        "diff-line-add",
        "diff-line-del",
    ] {
        let colour = tokens.color(key).unwrap();
        assert!(
            colour.light.is_transparent() && colour.dark.is_transparent(),
            "{key}"
        );
    }
}

/// A terminal cannot paint a palette's pairs, so a named slot there draws every ink as the
/// terminal's own foreground (or a fade of it) and every fill as its own ground: no status,
/// diff or focus hue is left for NSH to turn into an ANSI colour.
#[test]
fn a_terminal_draws_a_named_slot_in_its_own_default_colours() {
    let palettes = Palettes {
        light: None,
        dark: Some("dracula-dark".to_owned()),
    };
    let json = theme(&palettes, Look::TerminalDefault, MarkdownStyle::Quiet).unwrap();
    let dark = vars(&json, "dark");
    let [ink, quiet, ground] = terminal_default_colours(Appearance::Dark);
    for key in [
        "ok",
        "fail",
        "you",
        "held",
        "diff-add-ink",
        "diff-del-text",
        "focus",
    ] {
        assert_eq!(dark[key], ink, "{key}");
    }
    for key in ["background", "ok-bg", "diff-add", "sel", "shell", "primary"] {
        assert_eq!(dark[key], ground, "{key}");
    }
    assert_eq!(dark["ink-3"], quiet);
    assert_eq!(vars(&json, "light"), vars(BASE_THEME, "light"));
    let base = vars(BASE_THEME, "dark");
    for key in FILLS.iter().chain(QUIET) {
        assert!(base.contains_key(*key), "no {key} in theme.json");
    }
}

/// The diagram viewer is told the app's appearance and roles only while the app's slot draws
/// a palette; under the original theme it is told nothing, so it follows the device as before.
#[test]
fn the_diagram_viewer_is_told_only_a_named_slots_roles() {
    let palettes = Palettes {
        light: None,
        dark: Some("nord-dark".to_owned()),
    };
    let light: Value = serde_json::from_str(&viewer_look(&palettes, false)).unwrap();
    assert_eq!(light, serde_json::json!({}));
    let dark: Value = serde_json::from_str(&viewer_look(&palettes, true)).unwrap();
    let nord = drawn(Some("nord-dark"), Appearance::Dark).unwrap().1;
    assert_eq!(dark["dark"], true);
    assert_eq!(dark["roles"]["accent"], nord.roles["accent"]);
}

/// Colorful Markdown alone draws Corral's Markdown accents over the original theme and nothing
/// else; Quiet draws the original theme's own ink, so switching back restores it exactly.
#[test]
fn colorful_markdown_changes_only_the_markdown_tokens() {
    let json = theme(&Palettes::default(), Look::Catalog, MarkdownStyle::Colorful).unwrap();
    for (slot, appearance) in [("light", Appearance::Light), ("dark", Appearance::Dark)] {
        let base = vars(BASE_THEME, slot);
        let drawn = vars(&json, slot);
        let corral = theme_catalog::catalog()
            .unwrap()
            .resolve(None, appearance)
            .unwrap()
            .1;
        assert_eq!(drawn["md-heading"], corral.roles["markdown_heading"]);
        for (key, value) in &base {
            if !COLORFUL.iter().any(|(token, _)| token == key) {
                assert_eq!(&drawn[key], value, "{slot} {key}");
            }
        }
        assert_eq!(
            base["md-heading"], base["foreground"],
            "Quiet keeps the body ink"
        );
        assert_eq!(
            base["code-bg"], base["bg-sunk"],
            "Original keeps its code fill"
        );
    }
    let named = Palettes {
        light: None,
        dark: Some("nord-dark".to_owned()),
    };
    let quiet = vars(
        &theme(&named, Look::Catalog, MarkdownStyle::Quiet).unwrap(),
        "dark",
    );
    let nord = drawn(Some("nord-dark"), Appearance::Dark).unwrap().1;
    assert_eq!(quiet["md-heading"], nord.roles["text"]);
    assert_eq!(quiet["syn-keyword"], nord.roles["syntax_keyword"]);
}
