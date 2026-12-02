//! Desktop Timeline analytics strip: phase time breakdown bar and concurrency histogram
//! derived from the plotted lanes (`Shown::drawn`).

use nsh_core::prelude::*;

use super::shown::Shown;
use crate::model::Form;
use crate::model::timeline::{Kind, Plot};
use crate::state::AppState;
use crate::ui::chart::ink;
use crate::ui::tokens::{
    FONT_MONO, FONT_TEXT, RADIUS_MD, RADIUS_XS, TYPE_META, TYPE_MICRO, Token, color,
};

const BUCKETS: usize = 36;
const HIST_HEIGHT: f32 = 38.0;

#[derive(Clone, PartialEq)]
struct Summary {
    running: i64,
    review: i64,
    waiting: i64,
    idle: i64,
    total: i64,
    concurrency: Vec<u16>,
    peak: u16,
}

fn summarize(plot: &Plot) -> Option<Summary> {
    if plot.lanes.is_empty() {
        return None;
    }
    let mut running = 0_i64;
    let mut review = 0_i64;
    let mut waiting = 0_i64;
    let mut idle = 0_i64;
    for lane in &plot.lanes {
        for seg in &lane.segments {
            let mins = (seg.end - seg.start).max(0);
            match seg.kind {
                Kind::Run | Kind::Gate | Kind::Land => running += mins,
                Kind::Review => review += mins,
                Kind::Ask | Kind::Held => waiting += mins,
                Kind::Idle => idle += mins,
                Kind::Drop | Kind::Reopen => {}
            }
        }
    }
    let total = running + review + waiting + idle;
    let span = (plot.end - plot.start).max(1) as f64;
    let mut concurrency = vec![0_u16; BUCKETS];
    for lane in &plot.lanes {
        let mut active = [false; BUCKETS];
        for seg in &lane.segments {
            if !matches!(seg.kind, Kind::Run | Kind::Gate | Kind::Review) {
                continue;
            }
            let a = (((seg.start - plot.start) as f64 / span) * BUCKETS as f64)
                .floor()
                .clamp(0.0, (BUCKETS - 1) as f64) as usize;
            let b = (((seg.end - plot.start) as f64 / span) * BUCKETS as f64)
                .floor()
                .clamp(0.0, (BUCKETS - 1) as f64) as usize;
            for flag in active.iter_mut().take(b.max(a) + 1).skip(a) {
                *flag = true;
            }
        }
        for (bucket, hit) in active.into_iter().enumerate() {
            if hit {
                concurrency[bucket] = concurrency[bucket].saturating_add(1);
            }
        }
    }
    let peak = concurrency.iter().copied().max().unwrap_or(0);
    if total == 0 && peak == 0 {
        return None;
    }
    Some(Summary {
        running,
        review,
        waiting,
        idle,
        total,
        concurrency,
        peak,
    })
}

/// Phase breakdown bar + concurrency histogram above the desktop timeline lanes.
pub(super) fn strip(app: AppState, data: Memo<Shown>) -> AnyElement {
    if app.form != Form::Desktop {
        return view().into_element();
    }
    let model = computed(move || data.with(|shown| shown.drawn.as_ref().and_then(summarize)));
    dynamic(move || {
        let s = model.get()?;
        Some(untracked(|| card(s)))
    })
    .into_element()
}

fn card(summary: Summary) -> AnyElement {
    let phase_panel = view()
        .flex_1()
        .min_w(px(220.0))
        .gap(px(6.0))
        .child(
            view()
                .flex_row()
                .items_center()
                .justify_between()
                .child(
                    text("Phase breakdown")
                        .font_family(FONT_TEXT)
                        .text_size(px(TYPE_META))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(color(Token::Ink)),
                )
                .child(
                    text(format!("{}m plotted", summary.total))
                        .font_family(FONT_MONO)
                        .tabular_nums()
                        .text_size(px(TYPE_MICRO))
                        .text_color(color(Token::Ink3)),
                ),
        )
        .child(phase_bar(&summary))
        .child(phase_legend(&summary));

    let conc_panel = view()
        .w(px(260.0))
        .flex_shrink_0()
        .gap(px(6.0))
        .child(
            view()
                .flex_row()
                .items_center()
                .justify_between()
                .child(
                    text("Concurrency")
                        .font_family(FONT_TEXT)
                        .text_size(px(TYPE_META))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(color(Token::Ink)),
                )
                .child(
                    text(format!("peak {} active", summary.peak))
                        .font_family(FONT_MONO)
                        .tabular_nums()
                        .text_size(px(TYPE_MICRO))
                        .text_color(color(Token::AccentInk)),
                ),
        )
        .child(histogram(summary.concurrency, summary.peak));

    view()
        .test_id("timeline-summary")
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap(px(20.0))
        .p(px(12.0))
        .rounded(px(RADIUS_MD))
        .bg(color(Token::Surface))
        .border_1()
        .border_color(color(Token::Rule))
        .child(phase_panel)
        .child(conc_panel)
        .into_element()
}

fn phase_bar(summary: &Summary) -> AnyElement {
    let total = summary.total.max(1) as f32;
    let items = [
        (summary.running, Token::Worker),
        (summary.review, Token::Corral),
        (summary.waiting, Token::Held),
        (summary.idle, Token::Rule2),
    ];
    view()
        .flex_row()
        .w_full()
        .h(px(8.0))
        .gap(px(2.0))
        .rounded(px(RADIUS_XS))
        .overflow_hidden()
        .bg(color(Token::BgSunk))
        .children(items.into_iter().filter(|(m, _)| *m > 0).map(|(m, tok)| {
            view()
                .h_full()
                .flex_grow((m as f32 / total).max(0.01))
                .rounded(px(2.0))
                .bg(color(tok))
                .into_element()
        }))
        .into_element()
}

fn phase_legend(summary: &Summary) -> AnyElement {
    let total = summary.total.max(1) as f32;
    let items = [
        ("Running", summary.running, Token::Worker),
        ("Review", summary.review, Token::Corral),
        ("Waiting", summary.waiting, Token::Held),
        ("Idle", summary.idle, Token::Rule2),
    ];
    view()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap(px(12.0))
        .children(
            items
                .into_iter()
                .filter(|(_, m, _)| *m > 0)
                .map(|(name, m, tok)| {
                    let pct = ((m as f32 / total) * 100.0).round() as u32;
                    view()
                        .flex_row()
                        .items_center()
                        .gap(px(5.0))
                        .child(view().size(px(7.0)).rounded_full().bg(color(tok)))
                        .child(
                            text(format!("{name} {pct}%"))
                                .font_family(FONT_TEXT)
                                .text_size(px(TYPE_MICRO))
                                .tabular_nums()
                                .text_color(color(Token::Ink2)),
                        )
                        .into_element()
                }),
        )
        .into_element()
}

fn histogram(counts: Vec<u16>, peak: u16) -> AnyElement {
    let width = signal(0.0_f32);
    view()
        .w_full()
        .h(px(HIST_HEIGHT))
        .on_layout(move |frame: &Bounds<Points>| {
            if width.get_untracked() != frame.size.width.0 {
                width.set(frame.size.width.0);
            }
        })
        .child(dynamic(move || {
            let w = width.get();
            let counts = counts.clone();
            (w > 0.0).then(|| {
                canvas(move || paint_histogram(&counts, peak, w))
                    .w(px(w))
                    .h(px(HIST_HEIGHT))
                    .into_element()
            })
        }))
        .into_element()
}

fn paint_histogram(counts: &[u16], peak: u16, width: f32) -> Painter {
    let n = counts.len().max(1) as f32;
    let slot = width / n;
    let bar_w = (slot - 1.5).max(1.5);
    let top = 2.0_f32;
    let base = HIST_HEIGHT - 2.0;
    let mut p = Painter::new()
        .stroke_color(ink(Token::Rule2))
        .line_width(1.0)
        .begin_path()
        .move_to(0.0, base + 0.5)
        .line_to(width, base + 0.5)
        .stroke();
    let max_val = peak.max(1) as f32;
    for (idx, &count) in counts.iter().enumerate() {
        if count == 0 {
            continue;
        }
        let h = ((count as f32 / max_val) * (base - top)).max(2.0);
        let x = idx as f32 * slot + (slot - bar_w) / 2.0;
        let fill = if count == peak {
            ink(Token::AccentInk)
        } else {
            ink(Token::Worker).opacity(0.75)
        };
        p = p
            .fill_color(fill)
            .begin_path()
            .round_rect(
                bounds(point(px(x), px(base - h)), size(px(bar_w), px(h))),
                px(1.5),
            )
            .fill();
    }
    p
}
