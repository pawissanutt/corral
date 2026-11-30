//! Settings › General's appearance editor: a change shows at once, Cancel puts back the prior
//! look and words, Apply stores them, and a restart draws what was applied.

use super::*;

fn stored(storage: &MemoryStorage, key: &str) -> Option<String> {
    storage.entries().get(key).cloned()
}

/// Cancel must restore the palette and the phrase list without storing either; Apply must
/// store both, so the next launch draws them.
#[test]
fn appearance_cancel_restores_and_apply_survives_a_restart() {
    let storage = MemoryStorage::new([
        ("corral.destination".to_owned(), "settings".to_owned()),
        ("corral.settings".to_owned(), "general".to_owned()),
        ("corral.theme".to_owned(), "dark".to_owned()),
    ]);
    let start = || {
        let mut config = desktop();
        config.storage = Some(storage.clone());
        Headless::start(config).unwrap()
    };
    let mut app = start();
    app.wait_for("id:seg-palette-dark-0").unwrap();
    // The chosen theme option's words are drawn in the theme's body ink, which they read as
    // they draw; a row's label reads its ink once, when it is built.
    let fill = |screen: &nsh_testing::Screen| {
        ["id:seg-theme-2 >> text:Dark", "text:Light palette"].map(|span| {
            screen
                .span_style(span)
                .ok()
                .map(|style| format!("{:?}", style.color))
        })
    };
    // The editor sits under This device's rows, below the fold of a desktop window.
    app.scroll("id:appearance-editor", Points(300.0)).unwrap();
    let original = fill(app.screen());
    assert!(original.iter().all(Option::is_some), "{original:?}");
    let edit = |app: &mut Headless| {
        app.press("text:Dracula Dark").unwrap();
        app.wait_for("id:btn-appearance-apply").unwrap();
        app.wait_until("the palette's fill", Duration::from_secs(5), |screen| {
            let now = fill(screen);
            now[0] != original[0] && now[1] != original[1]
        })
        .unwrap();
        app.type_text("id:field-phrase", "retry test").unwrap();
        app.press("id:btn-phrase-add").unwrap();
        app.wait_for("id:phrase-0").unwrap();
    };

    edit(&mut app);
    assert_eq!(
        stored(&storage, "corral.palette.dark").as_deref(),
        Some("original")
    );
    app.press("id:btn-appearance-cancel").unwrap();
    app.wait_until("the original fill", Duration::from_secs(5), |screen| {
        fill(screen) == original
    })
    .unwrap();
    app.wait_for_gone("id:phrase-0", Duration::from_secs(5))
        .unwrap();
    assert_eq!(
        stored(&storage, "corral.reading.phrases").as_deref(),
        Some("[]")
    );

    edit(&mut app);
    app.press("id:btn-appearance-apply").unwrap();
    app.wait_for_gone("id:btn-appearance-apply", Duration::from_secs(5))
        .unwrap();
    assert_eq!(
        stored(&storage, "corral.palette.dark").as_deref(),
        Some("dracula-dark")
    );
    assert_eq!(
        stored(&storage, "corral.reading.phrases").as_deref(),
        Some(r#"["retry test"]"#)
    );
    drop(app);

    let mut app = start();
    app.wait_for("id:phrase-0").unwrap();
    app.wait_until("the applied fill", Duration::from_secs(5), |screen| {
        let now = fill(screen);
        now[0] != original[0] && now[1] != original[1]
    })
    .unwrap();
}

/// A palette redraws the phone without taking it back to the root of its tab: Settings ›
/// General, where the palette was picked, stays open over the Settings list, and Apply there
/// stores it.
#[test]
fn a_palette_picked_on_the_phone_keeps_its_page_open() {
    let storage = MemoryStorage::new([("corral.theme".to_owned(), "dark".to_owned())]);
    let mut config = phone();
    config.storage = Some(storage.clone());
    let mut app = Headless::start(config).unwrap();
    app.wait_for("id:nav-settings").unwrap();
    app.press("id:nav-settings").unwrap();
    app.wait_for("id:settings-general").unwrap();
    // A press landing while Settings is still being pushed can be lost (also before this
    // editor), so the section is pressed again until its page shows.
    let general = |screen: &nsh_testing::Screen| screen.shows("Raw tool details");
    for _ in 0..3 {
        app.press("id:settings-general").unwrap();
        if app
            .wait_until("General", Duration::from_secs(1), general)
            .is_ok()
        {
            break;
        }
    }
    for selector in ["text:Dracula Dark", "id:btn-appearance-apply"] {
        app.wait_for(selector).unwrap();
        app.press(selector).unwrap();
    }
    app.wait_until("the stored palette", Duration::from_secs(5), |_| {
        stored(&storage, "corral.palette.dark").as_deref() == Some("dracula-dark")
    })
    .unwrap();
    app.wait(Duration::from_millis(500)).unwrap();
    app.wait_for("id:seg-palette-dark-0").unwrap();
}

/// A palette builds the shell again in its tokens; the keyboard must stay on the chosen
/// option, so the arrow keys go on choosing from the same row.
#[test]
fn a_palette_change_keeps_the_keyboard_on_its_option() {
    let storage = MemoryStorage::new([
        ("corral.destination".to_owned(), "settings".to_owned()),
        ("corral.settings".to_owned(), "general".to_owned()),
        ("corral.theme".to_owned(), "dark".to_owned()),
    ]);
    let mut config = desktop();
    config.storage = Some(storage.clone());
    let mut app = Headless::start(config).unwrap();
    app.wait_for("id:seg-palette-dark-0").unwrap();
    app.scroll("id:appearance-editor", Points(300.0)).unwrap();
    app.press("text:Dracula Dark").unwrap();
    app.wait_for("id:btn-appearance-apply").unwrap();
    // The option takes the focus once the rebuilt shell has answered.
    app.wait(Duration::from_millis(300)).unwrap();
    app.press_key("left").unwrap();
    app.press_key("space").unwrap();
    app.press("id:btn-appearance-apply").unwrap();
    app.wait_until("the option left of Dracula", Duration::from_secs(5), |_| {
        stored(&storage, "corral.palette.dark").as_deref() == Some("catppuccin-mocha")
    })
    .unwrap();
}
