use super::*;

fn vars(json: &str, slot: &str) -> Map<String, Value> {
    let theme: Value = serde_json::from_str(json).unwrap();
    theme["cssVars"][slot].as_object().unwrap().clone()
}

#[test]
fn an_owner_who_never_picked_a_palette_keeps_the_original_theme() {
    assert_eq!(theme(&Palettes::default(), true), None);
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
        for (_, role) in ROLES {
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
    let json = theme(&palettes, true).unwrap();
    let dracula = drawn(Some("dracula-dark"), Appearance::Dark).unwrap().1;
    assert_eq!(
        vars(&json, "dark")["background"],
        dracula.roles["background"]
    );
    assert_eq!(vars(&json, "light"), vars(BASE_THEME, "light"));
    assert_eq!(theme(&palettes, false), None);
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
