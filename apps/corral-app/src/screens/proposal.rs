//! The one review sheet of an assistant's configuration proposal (`model::proposal`), over every
//! page while it is open: the daemon's state, a short summary, every change whole (an agent's
//! full instructions as text), what saving does, what is instructed against what is enforced,
//! the saved receipt, then Reject and Apply while it is pending. Scalars and automations share
//! it. A dialog on desktop, a sheet on the phone, the framed region over the page in a terminal;
//! mounted once by each shell. Escape, the scrim and Close close it; the proposal stays.
//! test ids `config-proposal`, `proposal-state`, `proposal-summary`, `proposal-change-<n>`,
//! `proposal-instructions-<n>`, `proposal-effects`, `proposal-scope`, `proposal-receipt`,
//! `btn-proposal-close`, `btn-proposal-refresh`, `btn-proposal-reject`, `btn-proposal-apply`.

use corral_protocol::config::OwnerDecision;
use nsh_core::prelude::*;

use crate::model::Form;
use crate::model::hue::Hue;
use crate::model::proposal::{Action, Change, Decide, Sheet, SheetBody, Shown, sheet as build};
use crate::model::text::span;
use crate::state::AppState;
use crate::ui::kit::button::{ButtonKind, ButtonOptions, button_with};
use crate::ui::kit::marks::hue_ink;
use crate::ui::kit::notice::{error, loading};
use crate::ui::kit::overlay::{self, Modal};
use crate::ui::kit::text::{h3, mono, plain};
use crate::ui::tokens::{Token, color};

/// Runs one of the proposal sheet's or a dock line's actions.
pub(crate) fn run(app: AppState, action: Action) {
    app.reduce(app.proposals, move |state, feed, _, _| {
        state.act(action, feed)
    });
}

/// The sheet, mounted once by each shell beside the confirm and refusal sheets.
pub fn sheet(app: AppState) -> AnyElement {
    overlay::modal_wide(
        app,
        720.0,
        move || app.proposals.with(|state| state.open.is_some()),
        move || run(app, Action::Close),
        move || modal(app),
    )
}

fn modal(app: AppState) -> Modal {
    let shown = computed(move || {
        app.proposals
            .with(|state| app.feed.with(|feed| build(state, feed)))
    });
    // A decision's answer reads the review again, once, for the receipt.
    effect(move || {
        let unsettled = app
            .proposals
            .with(|state| app.feed.with(|feed| state.unsettled(feed)));
        untracked(|| {
            for id in unsettled {
                run(app, Action::Settled(id));
            }
        });
    });
    let body = dynamic(move || shown.get().map(|sheet| untracked(|| body(app, sheet))));
    let foot = dynamic(move || shown.get().map(|sheet| untracked(|| foot(app, sheet))));
    Modal {
        test_id: String::from("config-proposal"),
        title: "Review configuration proposal".to_owned(),
        sub: Some(
            "An assistant proposed this. What follows is corrald's own review; only Apply saves it."
                .to_owned(),
        ),
        body: body.into_element(),
        foot: Some(foot.into_element()),
        done: None,
        confirm: None,
    }
}

fn gap(form: Form) -> f32 {
    if form == Form::Terminal { 0.0 } else { 10.0 }
}

fn body(app: AppState, sheet: Sheet) -> AnyElement {
    let form = app.form;
    let decision = sheet.decision.map(|(words, hue)| {
        plain(app, words)
            .text_color(hue_ink(hue))
            .test_id("proposal-decision")
            .into_element()
    });
    let content = match sheet.body {
        SheetBody::Loading => loading(
            app,
            "Reading the proposal from corrald…",
            &[(0.6, 10.0), (0.45, 10.0)],
        ),
        SheetBody::Failed(why) => error(app, &vec![span(why)], None),
        SheetBody::Shown(shown) => review(app, *shown),
    };
    view()
        .gap(px(gap(form)))
        .child(plain(app, format!("Proposal {}", sheet.id)).text_color(color(Token::Ink3)))
        .children(decision)
        .child(content)
        .into_element()
}

fn review(app: AppState, shown: Shown) -> AnyElement {
    let form = app.form;
    let (state, hue) = shown.state;
    let section = |title: &str, id: &str, lines: Vec<String>, ink: Option<Hue>| {
        (!lines.is_empty()).then(|| {
            view()
                .test_id(id)
                .gap(px(if form == Form::Terminal { 0.0 } else { 3.0 }))
                .child(h3(app, title.to_owned(), None))
                .children(
                    lines
                        .into_iter()
                        .map(|line| {
                            let text = plain(app, line);
                            match ink {
                                Some(hue) => text.text_color(hue_ink(hue)),
                                None => text,
                            }
                            .into_element()
                        })
                        .collect::<Vec<_>>(),
                )
                .into_element()
        })
    };
    let changes: Vec<AnyElement> = shown
        .changes
        .into_iter()
        .enumerate()
        .map(|(n, change)| change_block(app, n, change))
        .collect();
    view()
        .gap(px(gap(form)))
        .child(
            plain(app, state)
                .text_color(hue_ink(hue))
                .test_id("proposal-state")
                .into_element(),
        )
        .children(section(
            "Receipt",
            "proposal-receipt",
            shown.receipt,
            Some(Hue::Ok),
        ))
        .children(section("Summary", "proposal-summary", shown.summary, None))
        .child(
            view()
                .gap(px(if form == Form::Terminal { 0.0 } else { 6.0 }))
                .child(h3(app, format!("Changes to {}", shown.file), None))
                .children(changes),
        )
        .children(section(
            "What saving does",
            "proposal-effects",
            shown.effects,
            None,
        ))
        .children(section(
            "Instructed and enforced",
            "proposal-scope",
            shown.scope,
            None,
        ))
        .child(plain(app, shown.revisions).text_color(color(Token::Ink3)))
        .into_element()
}

fn change_block(app: AppState, n: usize, change: Change) -> AnyElement {
    let form = app.form;
    let facts: Vec<AnyElement> = change
        .facts
        .into_iter()
        .map(|(label, value)| plain(app, format!("{label}: {value}")).into_element())
        .collect();
    let instructions = change.instructions.map(|text| {
        view()
            .test_id(&format!("proposal-instructions-{n}"))
            .gap(px(if form == Form::Terminal { 0.0 } else { 3.0 }))
            .child(
                plain(
                    app,
                    "Full instructions (text the agent is given, not a permission):",
                )
                .text_color(color(Token::Ink2)),
            )
            .child(mono(app, text).text_color(color(Token::Ink)))
            .into_element()
    });
    let block = view()
        .test_id(&format!("proposal-change-{n}"))
        .gap(px(if form == Form::Terminal { 0.0 } else { 3.0 }))
        .child(
            plain(app, change.title)
                .font_weight(FontWeight::BOLD)
                .into_element(),
        )
        .children(facts)
        .children(instructions);
    match form {
        Form::Terminal => block.pl(crate::ui::term::cells(2.0)).into_element(),
        Form::Desktop | Form::Phone => block
            .px(px(10.0))
            .py(px(8.0))
            .rounded(px(8.0))
            .border_1()
            .border_color(color(Token::Rule2))
            .into_element(),
    }
}

/// Close and Check again, then Reject and Apply while the proposal is pending.
fn foot(app: AppState, sheet: Sheet) -> AnyElement {
    let phone = app.form == Form::Phone;
    let options = |disabled: bool, danger: bool| ButtonOptions {
        wide: phone,
        disabled,
        danger,
        ..ButtonOptions::default()
    };
    let close = button_with(
        app,
        "Close",
        ButtonKind::Ghost,
        ButtonOptions {
            wide: phone,
            key_hint: Some("Esc"),
            ..ButtonOptions::default()
        },
        "btn-proposal-close",
        move || run(app, Action::Close),
    );
    let refresh = button_with(
        app,
        "Check again",
        ButtonKind::Quiet,
        options(false, false),
        "btn-proposal-refresh",
        move || run(app, Action::Refresh),
    );
    let deciding = (sheet.decide != Decide::Closed).then(|| {
        let busy = sheet.decide == Decide::Sending;
        let (rejecting, applying) = (sheet.id.clone(), sheet.id.clone());
        let reject = button_with(
            app,
            "Reject",
            ButtonKind::Ghost,
            options(busy, true),
            "btn-proposal-reject",
            move || {
                run(
                    app,
                    Action::Decide(rejecting.clone(), OwnerDecision::Reject),
                )
            },
        );
        let apply = button_with(
            app,
            if busy { "Applying…" } else { "Apply" },
            ButtonKind::Primary,
            options(busy, false),
            "btn-proposal-apply",
            move || run(app, Action::Decide(applying.clone(), OwnerDecision::Apply)),
        );
        [reject, apply]
    });
    view()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap(px(8.0))
        .when(!phone, |row| row.justify_end())
        .child(close)
        .child(refresh)
        .children(deciding.into_iter().flatten())
        .into_element()
}
