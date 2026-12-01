use super::*;
use nsh_engine::EngineConfig;
use nsh_testing::Headless;

#[component]
fn LinkFixture() -> impl IntoElement {
    let app = AppState::install(Form::Desktop);
    provide_styles(app);
    view().child(markdown(
        app,
        "[External](https://www.w3.org/TR/scxml/?a=1#x) [Unsafe](javascript:alert(1))",
        false,
    ))
}

#[test]
fn rendered_external_link_opens_once_and_unsafe_link_does_not() {
    let mut app = Headless::start(EngineConfig::new(nsh_testing::root::windowed_root::<
        LinkFixture,
    >()))
    .unwrap();
    app.wait_for("text:External").unwrap();
    app.press("text:External").unwrap();
    assert_eq!(
        app.screen().opened_urls(),
        ["https://www.w3.org/TR/scxml/?a=1#x"]
    );
    app.press("text:Unsafe").unwrap();
    assert_eq!(
        app.screen().opened_urls(),
        ["https://www.w3.org/TR/scxml/?a=1#x"]
    );
}

const MARKED: &str = "**Warning:** the dry run stays.\n\n```ts\nconst s = `héllo ${name} 🎉`;\n```";
const FENCE_LINE: &str = "const s = `héllo ${name} 🎉`;";

fn marked_app() -> AppState {
    let app = AppState::install(Form::Desktop);
    // Colorful Markdown draws the app's theme tokens, which a bare fixture otherwise lacks.
    app.reading.update(|choice| {
        choice.phrases = vec!["dry run".to_owned()];
        choice.markdown = crate::model::reading::MarkdownStyle::Colorful;
    });
    // No `provide_styles`: every Markdown view paints its marks on its own.
    app
}

#[component]
fn MarkedChat() -> impl IntoElement {
    view().child(chat_markdown(marked_app(), MARKED, false, None))
}

#[component]
fn MarkedArtifact() -> impl IntoElement {
    view().child(artifact_markdown(marked_app(), MARKED))
}

/// The styles of the cue, the prose, the mark, a keyword, a string and its interpolation;
/// waiting for the fence's line whole proves its text is unchanged.
fn marked_styles(mut app: Headless) -> Vec<nsh_core::ResolvedTextStyle> {
    app.wait_for(&format!("text:{FENCE_LINE}")).unwrap();
    let screen = app.screen();
    ["Warning:", "stays", "dry run", "const", "`héllo ", "${"]
        .into_iter()
        .map(|text| screen.span_style(&format!("text:{text}")).unwrap())
        .collect()
}

/// A chat message and an artifact paint the same Markdown alike: its cue label and
/// personal phrase where they are, its fence in its syntax roles, its words as written
/// (`marks::tests` checks the text is unchanged).
#[test]
fn chat_and_artifact_paint_the_same_marks_and_code_roles() {
    let chat = marked_styles(
        Headless::start(EngineConfig::new(nsh_testing::root::windowed_root::<
            MarkedChat,
        >()))
        .unwrap(),
    );
    let [cue, prose, mark, keyword, string, interpolation] = &chat[..] else {
        panic!("six styles");
    };
    assert!(cue.font_weight > prose.font_weight && cue.color != prose.color);
    assert!(mark.background.is_some() && prose.background.is_none());
    assert_ne!(
        keyword.color, string.color,
        "the fence draws its syntax roles"
    );
    assert_ne!(
        string.color, interpolation.color,
        "an interpolation inside a non-ASCII string keeps its own role"
    );
    let artifact = marked_styles(
        Headless::start(EngineConfig::new(nsh_testing::root::windowed_root::<
            MarkedArtifact,
        >()))
        .unwrap(),
    );
    // Each paints from its own nodes; compare what is painted.
    let painted = |styles: &[nsh_core::ResolvedTextStyle]| {
        styles
            .iter()
            .map(|style| {
                let mut style = *style;
                let fill = style
                    .background
                    .take()
                    .map(|fill| (fill.color, fill.radius));
                (style, fill)
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(painted(&chat), painted(&artifact));
}

#[test]
fn selection_gesture_is_exact_and_clears_before_later_activation() {
    // The pointermove sample retains this collapse even if selectionchange is coalesced.
    let (collapsed, changed) = selection_change_state(Some(&1), None, false, false);
    assert!(collapsed && !changed);
    assert!(!selection_changed_now(Some(&1), None, collapsed));
    assert!(selection_changed_now(Some(&1), Some(&1), collapsed));
    let (_, restored) = selection_change_state(Some(&1), Some(&1), collapsed, changed);
    assert!(restored, "A -> collapsed -> A remains a selection gesture");

    let (_, selected) = selection_change_state(None, Some(&1), false, false);
    assert!(selected);
    let (_, moved_selection) = selection_change_state(Some(&1), Some(&2), false, false);
    assert!(moved_selection);
    assert!(!selection_changed_now(Some(&1), Some(&1), false));
    assert!(pointer_moved(0, 0, 1, 0));

    let stale = std::cell::Cell::new(true);
    clear_selection_gesture(&stale);
    assert!(!take_selection_gesture(&stale));
}

#[test]
fn link_activation_routes_external_and_internal_separately() {
    use std::cell::RefCell;
    let actions = RefCell::new(Vec::new());
    for url in [
        "https://www.w3.org/TR/scxml/?a=1#x",
        "http://example.org/",
        "cite:T-12",
        "javascript:alert(1)",
        "mailto:a@example.org",
        "//example.org",
    ] {
        activate_link(
            url,
            |s| actions.borrow_mut().push(("cite", s.to_owned())),
            |s| actions.borrow_mut().push(("external", s.to_owned())),
        );
    }
    assert_eq!(
        *actions.borrow(),
        vec![
            ("external", "https://www.w3.org/TR/scxml/?a=1#x".into()),
            ("external", "http://example.org/".into()),
            ("cite", "T-12".into())
        ]
    );
}

#[test]
fn record_image_cells_remain_standalone() {
    let document = Parser::new()
        .markdown("| Picture | Caption |\n| --- | --- |\n| ![shot](image.png) | example |\n");
    let blocks = records(document.blocks);
    assert!(blocks.iter().any(|block| matches!(block, Block::Paragraph { content } if matches!(content.as_slice(), [Inline::Image(_)]))));
    assert!(serde_json::to_string(&blocks).unwrap().contains("example"));
}

#[test]
fn a_mixed_image_cell_does_not_choose_a_grid_on_alt_text_width() {
    let document = parse(
        "| Label | Attachment |\n| --- | --- |\n| Wide | See **![x](image.png)** |",
        false,
    );
    assert_eq!(tables::minimums(&document), [f32::INFINITY]);
}

/// A stored note must not fetch a URL when shown: an image anywhere, a footnote's
/// included, is drawn as its alt text.
#[test]
fn a_note_without_images_keeps_no_image_url_in_its_body_or_footnotes() {
    let mut document = Parser::new().markdown(
        "**See ![shot](https://example.invalid/a.png)** and note[^1].\n\n\
         - > ![quoted](https://example.invalid/b.png)\n\n\
         [^1]: ![pixel](https://example.invalid/c.png)\n",
    );
    assert_eq!(document.footnotes.len(), 1, "the footnote is parsed apart");
    without_images(&mut document);
    let json = serde_json::to_string(&document).unwrap();
    assert!(!json.contains("example.invalid"), "{json}");
    assert!(json.contains("pixel") && json.contains("shot"), "{json}");
}

#[component]
fn UnstyledNote() -> impl IntoElement {
    let app = marked_app();
    view().child(markdown_without_images(app, "# Title\n\nPlain words."))
}

/// A reader that installs no type of its own (the SKILL.md preview's note) still draws the app's
/// Markdown roles: under Colorful its heading is in the heading accent, larger than the words.
#[test]
fn a_reader_without_its_own_styles_takes_the_apps_markdown_roles() {
    let mut app = Headless::start(EngineConfig::new(nsh_testing::root::windowed_root::<
        UnstyledNote,
    >()))
    .unwrap();
    app.wait_for("text:Plain words.").unwrap();
    let screen = app.screen();
    let heading = screen.span_style("text:Title").unwrap();
    let words = screen.span_style("text:Plain words.").unwrap();
    assert_ne!(heading.color, words.color);
    assert!(heading.font_size > words.font_size);
    assert_eq!(heading.font_weight, 600);
}
