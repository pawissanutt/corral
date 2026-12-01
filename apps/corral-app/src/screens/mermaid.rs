//! A Mermaid fence in an artifact's Markdown or a chat reply: on desktop, web and phone its
//! diagram, read by `model::artifacts::mermaid` and drawn on the lens canvas (no script, no
//! fetch, no markup), with View source and Copy for its original text; in a terminal, which has
//! no canvas, or when the app cannot read it, why it is not drawn over the fence's source.
//!
//! test ids: "mermaid-diagram", "mermaid-source", "btn-mermaid-source", "btn-mermaid-copy",
//! "mermaid-code".

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::rc::Rc;

use nsh_core::prelude::*;

use crate::model::Form;
use crate::model::artifacts::mermaid;
use crate::screens::markdown::plain_code;
use crate::screens::system::lens_canvas;
use crate::state::AppState;
use crate::ui::kit::button::{ButtonKind, ButtonOptions, button_with};
use crate::ui::kit::text::dim;

const ELSEWHERE: &str =
    "A Mermaid diagram, drawn in the desktop, web and phone app; its source follows.";

/// Which drawn diagrams of one text view show their source, by their code: the text view may
/// make a diagram's row again (when a block follows it), and the choice outlives that.
pub(crate) type Opened = Rc<RefCell<BTreeSet<String>>>;

/// The diagrams of a whole reader that show their source, by their code, provided around it:
/// a row off screen is unmounted and drawn again, and the choice outlives that too.
#[derive(Clone, Default)]
pub(crate) struct Kept(pub(crate) Opened);

/// The fence's `code` drawn: its diagram, else a note and its source as a code block.
pub(crate) fn block(
    app: AppState,
    code: &str,
    language: Option<&str>,
    opened: &Opened,
) -> AnyElement {
    let language = language.map(str::to_owned);
    let source = {
        let (code, language) = (code.to_owned(), language.clone());
        move || plain_code(app, language.as_deref(), &code)
    };
    let note = match (app.form, mermaid::parse(code)) {
        (Form::Desktop | Form::Phone, Ok(diagram)) => {
            return drawn(app, diagram, code.to_owned(), source, opened.clone());
        }
        (_, Ok(_)) => ELSEWHERE.to_owned(),
        (_, Err(why)) => format!("This Mermaid diagram is not drawn: {why}. Its source follows."),
    };
    view()
        .test_id("mermaid-source")
        .gap(px(if app.form == Form::Terminal { 0.0 } else { 4.0 }))
        .child(dim(app, note))
        .child(source())
        .into_element()
}

/// The diagram, then View source (the fence as written, folded until asked) and Copy.
fn drawn(
    app: AppState,
    diagram: crate::model::system::lens::Diagram,
    code: String,
    source: impl Fn() -> AnyElement + 'static,
    opened: Opened,
) -> AnyElement {
    let shown = computed(move || Some(diagram.clone()));
    let picked = computed(|| None);
    let open = signal(opened.borrow().contains(&code));
    let copy = crate::ui::composer::copier(app);
    let compact = ButtonOptions {
        compact: true,
        ..ButtonOptions::default()
    };
    let remembered = code.clone();
    let toggle = dynamic(move || {
        let label = if open.get() {
            "Hide source"
        } else {
            "View source"
        };
        Some(untracked(|| {
            button_with(
                app,
                label,
                ButtonKind::Quiet,
                compact,
                "btn-mermaid-source",
                {
                    let (opened, code) = (opened.clone(), remembered.clone());
                    move || {
                        open.update(|open| *open = !*open);
                        let mut opened = opened.borrow_mut();
                        if !opened.remove(&code) {
                            opened.insert(code.clone());
                        }
                    }
                },
            )
        }))
    });
    let copied = button_with(
        app,
        "Copy",
        ButtonKind::Quiet,
        compact,
        "btn-mermaid-copy",
        move || {
            copy(&code);
            app.toast("Mermaid source copied");
        },
    );
    view()
        .test_id("mermaid-diagram")
        .w_full()
        .min_w(px(0.0))
        .gap(px(4.0))
        .child(lens_canvas::diagram(app, shown, picked, Rc::new(|_| {})))
        .child(view().flex_row().gap(px(4.0)).child(toggle).child(copied))
        .child(when(
            move || open.get(),
            move || {
                view()
                    .test_id("mermaid-code")
                    .child(source())
                    .into_element()
            },
        ))
        .into_element()
}
