//! Settings › General's appearance editor: a change shows at once, Cancel puts back the prior
//! look and words, Apply stores them, and a restart draws what was applied.

use super::*;

fn stored(storage: &MemoryStorage, key: &str) -> Option<String> {
    storage.entries().get(key).cloned()
}

/// Waits until the editor stops being built again: at launch the data state settles late on a
/// loaded host and Settings is built anew, and a press on a view being replaced is lost.
fn settle(app: &mut Headless) {
    let editor = |app: &Headless| {
        app.screen()
            .layout_nodes()
            .iter()
            .find(|node| node.test_id.as_deref() == Some("appearance-editor"))
            .map(|node| node.id)
    };
    app.wait_for("id:appearance-editor").unwrap();
    for _ in 0..20 {
        let before = editor(app);
        app.wait(Duration::from_millis(250)).unwrap();
        if before.is_some() && editor(app) == before {
            return;
        }
    }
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
    settle(&mut app);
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
    open_general_on_the_phone(&mut app);
    scroll_to_the_editor(&mut app);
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
    settle(&mut app);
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
    settle(&mut app);
    app.scroll("id:appearance-editor", Points(300.0)).unwrap();
    app.press("text:Dracula Dark").unwrap();
    app.wait_for("id:btn-appearance-apply").unwrap();
    let mocha = |screen: &nsh_testing::Screen| {
        screen
            .span_style("text:Catppuccin Mocha")
            .ok()
            .map(|style| format!("{:?}", style.color))
    };
    let unpressed = mocha(app.screen());
    // The option takes the focus once the rebuilt shell has answered, which a loaded host
    // can delay; without it the keys reach no option at all.
    for _ in 0..10 {
        app.press_key("left").unwrap();
        app.press_key("space").unwrap();
        if app
            .wait_until("Mocha pressed", Duration::from_millis(500), |screen| {
                mocha(screen) != unpressed
            })
            .is_ok()
        {
            break;
        }
    }
    app.press("id:btn-appearance-apply").unwrap();
    app.wait_until("the option left of Dracula", Duration::from_secs(5), |_| {
        stored(&storage, "corral.palette.dark").as_deref() == Some("catppuccin-mocha")
    })
    .unwrap();
}

/// From System, either slot must be previewable without storing a Theme: showing a slot, or
/// choosing Theme while an edit is unapplied, stores nothing, and Cancel draws the starting
/// appearance again. Each choice group is named by its field for assistive technology.
#[test]
fn either_slot_previews_from_system_and_cancel_keeps_the_theme() {
    let storage = MemoryStorage::new([
        ("corral.destination".to_owned(), "settings".to_owned()),
        ("corral.settings".to_owned(), "general".to_owned()),
    ]);
    let mut config = desktop();
    config.storage = Some(storage.clone());
    let mut app = Headless::start(config).unwrap();
    app.wait_for("id:seg-palette-dark-0").unwrap();
    settle(&mut app);
    for name in [
        "Light palette",
        "Dark palette",
        "Preview in",
        "Markdown",
        "Review cues",
    ] {
        // The field's name, around the options' own toolbar.
        let group = format!("role:group[{name}] >> role:toolbar");
        app.wait_for(&group).unwrap();
    }
    app.scroll("id:appearance-editor", Points(300.0)).unwrap();
    let fill = |screen: &nsh_testing::Screen| {
        screen
            .span_style("text:Light palette")
            .ok()
            .map(|style| format!("{:?}", style.color))
    };
    let system = |screen: &nsh_testing::Screen| {
        screen
            .span_style("id:seg-theme-0 >> text:System")
            .ok()
            .map(|style| format!("{:?}", style.color))
    };
    let original = fill(app.screen());
    let pressed_system = system(app.screen());
    assert!(original.is_some() && pressed_system.is_some());
    app.press("text:Catppuccin Latte").unwrap();
    app.wait_for("id:btn-appearance-apply").unwrap();
    app.press("text:Dracula Dark").unwrap();
    let mut seen = Vec::new();
    // Dark first: System draws light here, so showing Light first would change nothing.
    for slot in ["id:seg-preview-slot-2", "id:seg-preview-slot-1"] {
        let before = fill(app.screen());
        app.press(slot).unwrap();
        app.wait_until("the slot's fill", Duration::from_secs(5), |screen| {
            fill(screen) != before
        })
        .unwrap();
        seen.push(fill(app.screen()));
    }
    assert_ne!(seen[0], seen[1], "both slots drew alike");
    app.press("id:seg-theme-1").unwrap();
    app.wait_until("Light chosen", Duration::from_secs(5), |screen| {
        system(screen) != pressed_system
    })
    .unwrap();
    assert_eq!(stored(&storage, "corral.theme").as_deref(), Some("system"));

    app.press("id:btn-appearance-cancel").unwrap();
    app.wait_until("the starting fill", Duration::from_secs(5), |screen| {
        fill(screen) == original
    })
    .unwrap();
    for (key, value) in [
        ("corral.theme", "system"),
        ("corral.palette.light", "original"),
        ("corral.palette.dark", "original"),
    ] {
        assert_eq!(stored(&storage, key).as_deref(), Some(value), "{key}");
    }
    // The live Theme is System again: its option draws in the pressed ink it had at launch.
    assert_eq!(system(app.screen()), pressed_system);

    // A slot shown alone, then General left: the slot ends with it, and nothing is unapplied.
    app.press("id:seg-preview-slot-2").unwrap();
    app.wait_for("id:btn-appearance-apply").unwrap();
    app.press("id:nav-home").unwrap();
    app.wait_for_gone("id:appearance-editor", Duration::from_secs(5))
        .unwrap();
    app.press("id:nav-settings").unwrap();
    app.wait_for("id:appearance-editor").unwrap();
    app.wait_until("the theme's fill", Duration::from_secs(5), |screen| {
        fill(screen) == original
    })
    .unwrap();
    assert!(
        !app.shows("Apply"),
        "a slot shown for a look stayed unapplied"
    );
}

/// On a phone a palette builds the page again: the owner's place must stay, and the wrapped
/// palette rows must sit far enough apart that one row's touch targets miss the next's.
#[test]
fn a_phone_palette_redraw_keeps_its_place_and_rows_apart() {
    let storage = MemoryStorage::new([("corral.theme".to_owned(), "dark".to_owned())]);
    let mut config = phone();
    config.viewport = Size::new(Points(390.0), Points(844.0));
    config.storage = Some(storage);
    let mut app = Headless::start(config).unwrap();
    open_general_on_the_phone(&mut app);
    let top = |app: &Headless, id: &str| {
        app.screen()
            .layout_nodes()
            .iter()
            .find(|node| node.test_id.as_deref() == Some(id))
            .map(|node| node.bounds.origin.y.0)
    };
    let option = |screen: &nsh_testing::Screen| {
        screen
            .layout_nodes()
            .iter()
            .find(|node| node.test_id.as_deref() == Some("seg-palette-dark-6"))
            .map(|node| node.bounds.origin.y.0)
    };
    scroll_to_the_editor(&mut app);
    let rows: std::collections::BTreeSet<i32> = (0..9)
        .filter_map(|at| top(&app, &format!("seg-palette-dark-{at}")))
        .map(|y| y.round() as i32)
        .collect();
    let rows: Vec<i32> = rows.into_iter().collect();
    assert!(rows.len() > 1, "{rows:?}");
    // 44 pt targets: a pitch under that overlaps rows.
    assert!(
        rows.windows(2).all(|pair| pair[1] - pair[0] >= 44),
        "{rows:?}"
    );
    let before = top(&app, "seg-palette-dark-6");
    app.press("id:seg-palette-dark-6").unwrap();
    app.wait_for("id:btn-appearance-apply").unwrap();
    let kept = app.wait_until("the same place", Duration::from_secs(5), |screen| {
        option(screen) == before
    });
    assert!(
        kept.is_ok(),
        "{before:?} moved to {:?}",
        top(&app, "seg-palette-dark-6")
    );
}

/// Scrolls the phone's General 400 pt down, to the editor, as a finger does before choosing.
/// A loaded host can still be building the page at launch, which starts it at the top again,
/// so the scroll is repeated until it holds.
fn scroll_to_the_editor(app: &mut Headless) {
    let top = |screen: &nsh_testing::Screen| {
        screen
            .layout_nodes()
            .iter()
            .find(|node| node.test_id.as_deref() == Some("appearance-editor"))
            .map(|node| node.bounds.origin.y.0)
    };
    for _ in 0..5 {
        let Some(unscrolled) = top(app.screen()) else {
            continue;
        };
        let moved =
            move |screen: &nsh_testing::Screen| top(screen).is_some_and(|y| y < unscrolled - 300.0);
        app.scroll("id:appearance-editor", Points(400.0)).unwrap();
        if app
            .wait_until("the scroll", Duration::from_secs(1), moved)
            .is_ok()
        {
            app.wait(Duration::from_millis(300)).unwrap();
            if moved(app.screen()) {
                return;
            }
        }
    }
    panic!("the phone's General never held its scroll");
}

/// Opens Settings › General on the phone. A press landing while Settings is still being
/// pushed can be lost (also before this editor), so the section is pressed until it shows.
fn open_general_on_the_phone(app: &mut Headless) {
    app.wait_for("id:nav-settings").unwrap();
    app.press("id:nav-settings").unwrap();
    app.wait_for("id:settings-general").unwrap();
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
    settle(app);
}

/// Colorful Markdown stored on this device must colour inline code in the Ask transcript on the
/// first launch's view, with no redraw: a reload drew the transcript without the app's Markdown
/// type until a Settings change built the shell again.
#[test]
fn stored_colorful_markdown_draws_the_transcript_on_launch() {
    let mut app = preview(
        desktop(),
        &[
            ("corral.destination", "tasks"),
            ("corral.theme", "dark"),
            ("corral.palette.dark", "corral-dark"),
            ("corral.reading.markdown", "colorful"),
        ],
    );
    app.wait_for("id:list-tasks").unwrap();
    app.press_key("/").unwrap();
    app.wait_for("id:ask-transcript").unwrap();
    app.type_text("id:ask-input", "check `zorkel` now").unwrap();
    app.press("id:btn-send").unwrap();
    app.wait_for("text:check zorkel now").unwrap();
    let ink = |screen: &nsh_testing::Screen, span: &str| {
        screen
            .span_style(&format!("id:ask-transcript >> {span}"))
            .ok()
            .map(|style| format!("{:?}", style.color))
    };
    app.wait_until(
        "inline code in its own ink",
        Duration::from_secs(5),
        |screen| match (ink(screen, "text:zorkel"), ink(screen, "text:check")) {
            (Some(code), Some(prose)) => code != prose,
            _ => false,
        },
    )
    .unwrap();
}

/// The Light palette's choices wrap inside the controls column instead of running under the
/// Preview that sits beside it (the editor is just past its side-by-side width here).
#[test]
fn light_palette_choices_stay_clear_of_the_beside_preview() {
    let storage = MemoryStorage::new([
        ("corral.destination".to_owned(), "settings".to_owned()),
        ("corral.settings".to_owned(), "general".to_owned()),
    ]);
    let mut config = desktop_sized(1140.0, 900.0);
    config.storage = Some(storage);
    let mut app = Headless::start(config).unwrap();
    app.wait_for("id:seg-palette-light-0").unwrap();
    settle(&mut app);
    let nodes = app.screen().layout_nodes();
    let find = |id: &str| nodes.iter().find(|n| n.test_id.as_deref() == Some(id));
    let preview = find("appearance-preview").unwrap().bounds.origin.x.0;
    let right = (0..4)
        .filter_map(|at| find(&format!("seg-palette-light-{at}")))
        .map(|n| n.bounds.origin.x.0 + n.bounds.size.width.0)
        .fold(0.0_f32, f32::max);
    assert!(
        right + 8.0 <= preview,
        "light choices end at {right}, Preview starts at {preview}"
    );
}
