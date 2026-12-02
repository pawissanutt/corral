//! Activity › Timeline's filters, zoom and time guide on the sample preview.

use std::time::Duration;

use nsh_core::prelude::*;
use nsh_testing::Headless;

use super::{desktop, phone, preview};

/// What `id` reads, all its texts joined.
fn text_of(app: &Headless, id: &str) -> String {
    app.screen()
        .layout_nodes()
        .iter()
        .filter(|node| node.test_id.as_deref() == Some(id))
        .filter_map(|node| node.text.as_ref().map(|text| text.text.text.to_string()))
        .collect::<Vec<_>>()
        .join(" ")
}

fn bounds_of(app: &Headless, id: &str) -> Bounds<Points> {
    app.screen()
        .layout_nodes()
        .into_iter()
        .find(|node| node.test_id.as_deref() == Some(id))
        .unwrap_or_else(|| panic!("id:{id} is laid out"))
        .bounds
}

/// The guide's card stands a gap beside the instant pointed at: right of it, or left of it
/// when the plot has no room on the right.
fn assert_card_beside(app: &Headless, pointer: Point<Points>) {
    let card = bounds_of(app, "timeline-annotation");
    let right = (card.origin.x.0 - 12.0 - pointer.x.0).abs();
    let left = (card.origin.x.0 + card.size.width.0 + 12.0 - pointer.x.0).abs();
    // The guide stands at the whole minute nearest the pointer: within a few points of it.
    assert!(
        right.min(left) < 4.0,
        "card {card:?} is not beside the pointer at {pointer:?}"
    );
}

/// The journey: narrow the lanes by words and a phase, point at the plot and read the guide,
/// zoom and read it again at the new scale, leave the plot, then fit and clear.
#[test]
fn timeline_filters_zoom_and_the_hover_guide_stay_aligned_then_reset() {
    let mut app = preview(desktop(), &[("corral.destination", "timeline")]);
    // The sample follows the real clock: seven days hold its lanes just after midnight too.
    app.press("id:seg-range-1").unwrap();
    app.wait_for("id:lane-T-15").unwrap();
    app.wait_for("id:lane-T-11").unwrap();
    app.type_text("id:field-timeline", "T-11").unwrap();
    app.wait_for_gone("id:lane-T-15", Duration::from_secs(5))
        .unwrap();
    app.wait_for("id:lane-T-11").unwrap();
    assert!(text_of(&app, "timeline-filters").contains("“T-11”"));
    // A phase no lane of T-11 recorded leaves no lanes, which says so apart from no data.
    app.press("id:seg-phase-dropped").unwrap();
    app.wait_for("text:No lanes match these filters").unwrap();
    app.press("id:seg-phase-dropped").unwrap();
    app.wait_for("id:lane-T-11").unwrap();

    let plot = bounds_of(&app, "timeline-plot");
    app.hover("id:timeline-plot").unwrap();
    app.wait_for("id:timeline-annotation").unwrap();
    assert_card_beside(&app, plot.center());
    let before = text_of(&app, "timeline-readout");
    assert!(before.contains(':'), "the readout gives the time: {before}");

    app.press("id:btn-timeline-zoom-in").unwrap();
    app.wait_for("id:timeline-interval").unwrap();
    assert!(text_of(&app, "timeline-interval").contains(" of "));
    let typed = app.screen().input_text("id:field-timeline").unwrap();
    assert_eq!(typed, Some("T-11"), "zoom kept the words");
    assert!(
        text_of(&app, "timeline-filters").contains("“T-11”"),
        "zoom kept the filters"
    );
    app.hover("id:timeline-plot").unwrap();
    app.wait_for("id:timeline-annotation").unwrap();
    assert_card_beside(&app, bounds_of(&app, "timeline-plot").center());

    // A click pins the instant pointed at, and `=` zooms around it, so it stays read.
    let pointed = text_of(&app, "timeline-readout");
    let time = pointed.split(" · ").next().unwrap().to_owned();
    app.press("id:timeline-plot").unwrap();
    app.wait_for("id:btn-guide-unpin").unwrap();
    let interval = text_of(&app, "timeline-interval");
    app.press_key("=").unwrap();
    app.wait_for_gone(&format!("text:{interval}"), Duration::from_secs(5))
        .unwrap();
    assert!(
        text_of(&app, "timeline-readout").starts_with(&time),
        "{time}"
    );
    app.press_key("escape").unwrap();
    app.wait_for_gone("id:btn-guide-unpin", Duration::from_secs(5))
        .unwrap();
    // A press on the plot away from every lane's boxes pins the instant it lands on.
    let width = bounds_of(&app, "timeline-plot").size.width.0;
    app.press_at("id:timeline-plot", point(px(width * 0.9), px(5.0)))
        .unwrap();
    app.wait_for("id:btn-guide-unpin").unwrap();
    app.press_key("escape").unwrap();
    app.wait_for_gone("id:btn-guide-unpin", Duration::from_secs(5))
        .unwrap();
    // A reflow moves the plot under a still pointer: its reading goes until it moves.
    app.hover("id:timeline-plot").unwrap();
    app.wait_for("id:timeline-annotation").unwrap();
    app.set_viewport(Size::new(Points(1100.0), Points(900.0)))
        .unwrap();
    app.wait_for_gone("id:timeline-annotation", Duration::from_secs(5))
        .unwrap();
    app.hover("id:timeline-plot").unwrap();
    app.wait_for("id:timeline-annotation").unwrap();

    // Leaving the plot drops the guide's card.
    app.hover("id:page-title").unwrap();
    app.wait_for_gone("id:timeline-annotation", Duration::from_secs(5))
        .unwrap();

    app.press("id:btn-timeline-fit").unwrap();
    app.wait_for("text:/the whole range/").unwrap();
    app.press("id:btn-timeline-clear").unwrap();
    app.wait_for("id:lane-T-15").unwrap();
}

/// A phone has no hover: a tap on a lane reads that instant on it and selects it, a second tap
/// reads another instant rather than leaving the page, and Unpin lets the instant go while the
/// lane stays selected.
#[test]
fn timeline_phone_taps_pin_an_instant_on_the_lane() {
    let mut app = preview(phone(), &[]);
    app.press("id:tab-activity").unwrap();
    app.press("id:nav-timeline").unwrap();
    app.press("id:seg-range-1").unwrap();
    app.wait_for("id:lane-T-11").unwrap();
    app.press_at("id:lane-T-11", point(px(200.0), px(30.0)))
        .unwrap();
    app.wait_for("id:btn-guide-unpin").unwrap();
    let first = text_of(&app, "timeline-readout");
    assert!(first.contains("T-11"), "{first}");
    app.press_at("id:lane-T-11", point(px(120.0), px(30.0)))
        .unwrap();
    assert_eq!(app.screen().count("id:task-page").unwrap(), 0);
    assert_ne!(text_of(&app, "timeline-readout"), first);
    app.press("id:btn-guide-unpin").unwrap();
    app.wait_for_gone("id:btn-guide-unpin", Duration::from_secs(5))
        .unwrap();
    app.wait_for("id:inspector").unwrap();
}

#[test]
fn timeline_mouse_wheel_zooms_and_drag_pans_without_pinning() {
    let mut app = preview(desktop(), &[("corral.destination", "timeline")]);
    app.press("id:seg-range-1").unwrap();
    app.wait_for("id:lane-T-11").unwrap();
    app.wait_for("text:/the whole range/").unwrap();

    // Vertical scroll up zooms into the timeline.
    app.wheel("id:timeline-plot", point(px(0.0), px(-120.0)))
        .unwrap();
    app.wait_for("text:/ of /").unwrap();
    let after_zoom = text_of(&app, "timeline-interval");
    assert!(after_zoom.contains(" of "), "{after_zoom}");

    // Horizontal drag pans the zoomed window without triggering a pin/open press.
    app.drag(
        "id:timeline-plot",
        point(px(140.0), px(0.0)),
        nsh_testing::DragOptions::default(),
    )
    .unwrap();
    let after_drag = text_of(&app, "timeline-interval");
    assert_ne!(after_drag, after_zoom, "horizontal drag panned interval");
    assert_eq!(
        app.screen().count("id:btn-guide-unpin").unwrap(),
        0,
        "drag must not pin an instant"
    );

    // Horizontal wheel pans later again.
    app.wheel("id:timeline-plot", point(px(120.0), px(0.0)))
        .unwrap();
    let after_hwheel = text_of(&app, "timeline-interval");
    assert_ne!(after_hwheel, after_drag, "horizontal wheel panned interval");

    // Scrolling down repeatedly returns smoothly to the full range.
    for _ in 0..6 {
        app.wheel("id:timeline-plot", point(px(0.0), px(360.0)))
            .unwrap();
    }
    app.wait_for("text:/the whole range/").unwrap();
}
