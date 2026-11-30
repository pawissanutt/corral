//! The lanes' filters and zoom, over the chart on every form: the filter field
//! (`field-timeline`), a toggle per recorded phase (`seg-phase-<slug>`), the active filters with
//! Clear filters (`btn-timeline-clear`) and the words saying which sections they narrow
//! (`timeline-filter-scope`); then Earlier, Zoom out, Zoom in, Fit range and Later
//! (`btn-timeline-<earlier|zoom-out|zoom-in|fit|later>`) beside the interval shown
//! (`timeline-interval`). The controls are built once and read the state reactively, so a
//! press keeps the keyboard on its control. They write `timeline::State` only: the range,
//! grouping, selection and burn-up scope stay as they are.

use nsh_core::prelude::*;

use super::shown::Shown;
use crate::model::Form;
use crate::model::timeline::{FILTER_LABEL, FILTER_SCOPE, Lens, PHASES, State};
use crate::state::AppState;
use crate::ui::kit::button::{ButtonKind, button};
use crate::ui::kit::filters::{Size, option, search_field, track};
use crate::ui::kit::notice::empty;
use crate::ui::kit::text::dim;
use crate::ui::term;

/// A zoom control's change, given the range's bounds.
type Change = fn(&mut State, (i64, i64));

/// Runs `change` with the range's bounds, once the reply is drawn.
fn zoom(app: AppState, data: Memo<Shown>, change: Change) {
    let bounds = untracked(|| data.with(|shown| shown.lens.as_ref().map(|lens| lens.bounds)));
    if let Some(bounds) = bounds {
        app.act(app.timeline, move |state, _| {
            change(state, bounds);
            Vec::new()
        });
    }
}

/// The filter row, the scope line and the zoom row.
pub(super) fn bar(app: AppState, data: Memo<Shown>) -> AnyElement {
    let form = app.form;
    let lens = computed(move || data.with(|shown| shown.lens.clone()));
    let field = search_field(
        app,
        "field-timeline",
        FILTER_LABEL,
        move || app.timeline.with(|state| state.search.clone()),
        move |typed| {
            let typed = typed.to_owned();
            app.act(app.timeline, move |state, _| state.set_search(&typed));
        },
    );
    // The toolbar's options wrap on a narrow page, so every phase stays in reach.
    let phases = track(
        app,
        Size::Bar,
        "Recorded phases",
        PHASES
            .into_iter()
            .map(|kind| {
                option(
                    app,
                    Size::Bar,
                    kind.label().to_owned(),
                    None,
                    move || app.timeline.with(|state| state.phases.contains(&kind)),
                    format!("seg-phase-{}", kind.slug()),
                    move || app.act(app.timeline, move |state, _| state.toggle_phase(kind)),
                )
            })
            .collect(),
    );
    let active = dynamic(move || {
        let summary = lens.with(|lens| lens.as_ref().and_then(|lens| lens.summary.clone()))?;
        Some(untracked(move || {
            view()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap(px(8.0))
                .child(dim(app, format!("Showing {summary}")).test_id("timeline-filters"))
                .child(button(
                    app,
                    "Clear filters",
                    ButtonKind::Ghost,
                    "btn-timeline-clear",
                    move || app.act(app.timeline, |state, _| state.clear_filters()),
                ))
                .into_element()
        }))
    });
    let scope = dim(app, FILTER_SCOPE).test_id("timeline-filter-scope");
    // On the phone each part takes the page's width, so the phases wrap inside it.
    let filters = match form {
        Form::Phone => view().flex_col().gap(px(8.0)),
        Form::Desktop | Form::Terminal => row(form),
    }
    .child(field)
    .child(phases)
    .child(active);
    view()
        .flex_col()
        .gap(px(if form == Form::Terminal { 0.0 } else { 6.0 }))
        .test_id("timeline-lens")
        .child(filters)
        .child(scope)
        .child(zoom_row(app, data, lens))
        .into_element()
}

fn row(form: Form) -> View {
    view()
        .flex_row()
        .flex_wrap()
        .items_center()
        .when(form == Form::Terminal, |row| row.gap_x(term::cells(2.0)))
        .when(form != Form::Terminal, |row| row.gap(px(8.0)))
}

/// Earlier, Zoom out, Zoom in, Fit range, Later and the interval they show.
fn zoom_row(app: AppState, data: Memo<Shown>, lens: Memo<Option<Lens>>) -> AnyElement {
    let form = app.form;
    let controls: [(&str, &str, Change); 5] = [
        ("◀ Earlier", "btn-timeline-earlier", |state, bounds| {
            state.pan(bounds, false);
        }),
        ("Zoom out −", "btn-timeline-zoom-out", |state, bounds| {
            state.zoom_out(bounds);
        }),
        ("Zoom in +", "btn-timeline-zoom-in", |state, bounds| {
            state.zoom_in(bounds);
        }),
        ("Fit range", "btn-timeline-fit", |state, _| {
            state.fit();
        }),
        ("Later ▶", "btn-timeline-later", |state, bounds| {
            state.pan(bounds, true);
        }),
    ];
    let buttons = controls.into_iter().map(|(label, id, change)| {
        button(app, label, ButtonKind::Ghost, id, move || {
            zoom(app, data, change)
        })
    });
    let interval = dynamic(move || {
        let words = lens.with(|lens| lens.as_ref().map(|lens| lens.interval.clone()))?;
        Some(untracked(|| {
            dim(app, words).test_id("timeline-interval").into_element()
        }))
    });
    row(form)
        .test_id("timeline-zoom")
        .role(AccessibilityRole::Toolbar)
        .label("Zoom")
        .children(buttons.collect::<Vec<_>>())
        .child(interval)
        .into_element()
}

/// Says why the lanes chart is empty when the reply has lanes: no lane matches the filters,
/// or none the filters keep falls in the zoomed interval; each with the one step back.
pub(super) fn emptiness(app: AppState, lens: &Lens) -> Option<AnyElement> {
    if lens.total == 0 {
        return None;
    }
    if lens.matched == 0 {
        let clear = button(
            app,
            "Clear filters",
            ButtonKind::Ghost,
            "btn-timeline-clear-empty",
            move || app.act(app.timeline, |state, _| state.clear_filters()),
        );
        let words = format!(
            "{} lanes were recorded in this range; none matches the filters.",
            lens.total
        );
        return Some(empty(
            app,
            "No lanes match these filters",
            words,
            Some(clear),
        ));
    }
    if lens.in_view == 0 {
        let fit = button(
            app,
            "Fit range",
            ButtonKind::Ghost,
            "btn-timeline-fit-empty",
            move || app.act(app.timeline, |state, _| state.fit()),
        );
        let words = format!(
            "{} matching lanes have nothing recorded in the zoomed interval.",
            lens.matched
        );
        return Some(empty(app, "Nothing in this interval", words, Some(fit)));
    }
    None
}
