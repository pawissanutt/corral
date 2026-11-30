//! T-2165: a paragraphs-long owner question in its answer card, in each form at a normal, a
//! narrow and a short size, and a phone with its keyboard up.

use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

use corral_protocol::detail::{DetailBody, DetailRef};
use nsh_core::platform::{Idiom, Os};
use nsh_core::{Command, Size};
use nsh_engine::{EngineConfig, Root};
use nsh_testing::{Headless, LayoutNode};

use super::*;
use crate::model::daemon::detail_key;
use crate::model::health::DataState;
use crate::model::session::{ChoiceOption, Focus, QuestionView, Review, ReviewRow, SendAnswers};
use crate::model::{Form, Id};
use crate::ui::ask::drawer::phone_panel;

/// A form at a size: a phone's software keyboard, once it rises, in points.
#[derive(Debug, Clone, Copy)]
struct Shape {
    name: &'static str,
    form: Form,
    os: Os,
    idiom: Idiom,
    width: f32,
    height: f32,
    keyboard: f32,
    /// Short or narrow enough that the long question scrolls in the card's body.
    scrolls: bool,
}

const fn shape(
    name: &'static str,
    form: Form,
    (width, height): (f32, f32),
    keyboard: f32,
    scrolls: bool,
) -> Shape {
    let (os, idiom) = match form {
        Form::Desktop => (Os::Linux, Idiom::Desktop),
        Form::Phone => (Os::Web, Idiom::Phone),
        Form::Terminal => (Os::Linux, Idiom::Terminal),
    };
    Shape {
        name,
        form,
        os,
        idiom,
        width,
        height,
        keyboard,
        scrolls,
    }
}

const DESKTOP: Shape = shape("desktop", Form::Desktop, (1280.0, 800.0), 0.0, false);
const NARROW: Shape = shape("narrow desktop", Form::Desktop, (360.0, 700.0), 0.0, true);
const SHORT: Shape = shape("short desktop", Form::Desktop, (900.0, 420.0), 0.0, true);
const PHONE: Shape = shape(
    "short phone, keyboard up",
    Form::Phone,
    (320.0, 568.0),
    253.0,
    true,
);
// 80 × 16 cells.
const TERMINAL: Shape = shape("short terminal", Form::Terminal, (640.0, 256.0), 0.0, true);

/// The shape the fixtures draw. The tests share it, so each holds [`one_at_a_time`] while it
/// runs: the fixtures read it as they mount, whatever thread the engine draws on.
static SHOWN: Mutex<Shape> = Mutex::new(DESKTOP);
static RUNNING: Mutex<()> = Mutex::new(());

fn one_at_a_time() -> MutexGuard<'static, ()> {
    RUNNING
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn shown() -> Shape {
    *SHOWN
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

const OPENING: &str = "Before I change the release pipeline I need to know";
const URL_HOST: &str = "ci.example.org";

/// An `ask_user` question as corral-pi sends it: paragraphs and an unbroken URL, longer than
/// half of a 120 × 40 terminal at its full width.
fn prompt(lead: &str) -> String {
    let paragraph = format!(
        "{OPENING} which of these constraints still hold, because each one changes what the \
         gate must check and who has to sign off before the tag goes out. "
    );
    format!(
        "{lead}{}\n\n{}\n\nThe failing run is https://{URL_HOST}/{}",
        paragraph.repeat(6),
        paragraph.repeat(4),
        "a1b2c3d4e5f6".repeat(24)
    )
}

/// The headless engine's text is `1.2 ×` its size a line and `0.55 ×` a character: at its
/// default 14 points a terminal's one-row line takes two 16-point rows. At 13 points a line
/// takes one row, as on a terminal, and a character under one column.
fn on_rows(form: Form, root: View) -> View {
    root.when(form == Form::Terminal, |root| root.text_size(px(13.0)))
}

/// The longest prefix of `text` within `bytes` of UTF-8: corral-pi's card title.
fn utf8_prefix(text: &str, bytes: usize) -> String {
    let end = text
        .char_indices()
        .map(|(at, c)| at + c.len_utf8())
        .take_while(|&end| end <= bytes)
        .last()
        .unwrap_or(0);
    text[..end].to_owned()
}

// --- A card of several long questions --------------------------------------------------------

const QUESTIONS: usize = 5;
const REVIEW: usize = QUESTIONS;
const OPTIONS: usize = 8;

fn question_text(index: usize) -> String {
    prompt(&format!("Question {}. ", index + 1))
}

/// The card showing tab `place`: a question, or Review. Its tabs' headers are long, its title
/// the first question's cut, and its actions do nothing: the fixture's controls show a tab.
fn long_card(sending: bool, place: usize) -> AnswerCard {
    let none = || Action::Focus {
        session: Id::new("A-1"),
        focus: Focus::Composer,
    };
    let options = (0..OPTIONS)
        .map(|n| ChoiceOption {
            id: format!("opt-q-long-{n}"),
            option: format!("o{n}"),
            number: n + 1,
            label: format!("Choice {}", n + 1),
            detail: Some("keeps the constraint and says why in a sentence that wraps".into()),
            unavailable: None,
            needs_text: None,
            destructive: false,
            chosen: false,
            action: Some(none()),
        })
        .collect();
    let mut tabs: Vec<AnswerTab> = (0..QUESTIONS)
        .map(|at| AnswerTab {
            id: format!("seg-answer-{at}"),
            label: format!("Release pipeline constraint {} that still holds", at + 1),
            answered: false,
            selected: at == place,
            action: none(),
        })
        .collect();
    tabs.push(AnswerTab {
        id: "seg-answer-review".into(),
        label: "Review".into(),
        answered: false,
        selected: place == REVIEW,
        action: none(),
    });
    let question = (place < REVIEW).then(|| QuestionView {
        index: place,
        header: Some(format!("Constraint {}", place + 1)),
        text: question_text(place),
        multi: false,
        options,
        words: None,
        note: None,
    });
    let review = (place == REVIEW).then(|| Review {
        rows: (0..QUESTIONS)
            .map(|at| ReviewRow {
                question: question_text(at),
                answer: None,
                action: none(),
            })
            .collect(),
        unanswered: QUESTIONS,
    });
    AnswerCard {
        id: "dock-q-long".into(),
        card: "q-long".into(),
        title: utf8_prefix(&question_text(0), 160),
        meta: None,
        body: Some("The worker paused the release task to ask.".into()),
        more: false,
        tabs,
        question,
        review,
        send: Some(SendAnswers {
            id: "btn-send-answers",
            label: "Go to the first unanswered · 5 left".into(),
            note: Some("5 unanswered, not sent".into()),
            ready: false,
            action: none(),
        }),
        close: none(),
        decline: None,
        sending,
        inert: None,
        read: None,
    }
}

/// The card at the foot of a pane whose conversation takes what is left, lifted over a phone's
/// keyboard as a page is, under controls that show a tab or mark the answer as on its way.
#[component]
fn LongQuestions() -> impl IntoElement {
    let shape = shown();
    let app = AppState::install(shape.form);
    let sending = signal(false);
    let place = signal(0usize);
    let card = computed(move || Some(long_card(sending.get(), place.get())));
    let control = |id: String, label: &'static str, press: Box<dyn Fn()>| {
        view()
            .test_id(&id)
            .on_press(move || press())
            .child(text(label))
            .into_element()
    };
    let mut controls = vec![control(
        "mark-sending".into(),
        "S",
        Box::new(move || sending.set(true)),
    )];
    controls.extend(
        (0..=REVIEW).map(|at| control(format!("show-{at}"), "T", Box::new(move || place.set(at)))),
    );
    on_rows(shape.form, view())
        .w(px(shape.width))
        .h(px(shape.height))
        .flex_col()
        .pb_keyboard()
        .child(view().flex_row().gap(px(8.0)).children(controls))
        .child(view().flex_1().min_h(px(0.0)))
        .child(answer_card(app, card))
}

fn config(shape: Shape, root: Root) -> EngineConfig {
    *SHOWN
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner()) = shape;
    let mut config = EngineConfig::new(root);
    config.viewport = Size::new(px(shape.width), px(shape.height));
    config.environment.os = shape.os;
    config.environment.idiom = shape.idiom;
    if shape.idiom == Idiom::Terminal {
        config.environment.cell = Some(Size::new(px(8.0), px(16.0)));
    }
    config
}

fn start_long(shape: Shape) -> Headless {
    let mut app = Headless::start(config(
        shape,
        nsh_testing::root::windowed_root::<LongQuestions>(),
    ))
    .unwrap();
    app.wait_for("id:answer-body").unwrap();
    app
}

// --- What the tests read of the layout --------------------------------------------------------

fn region<'a>(nodes: &'a [LayoutNode], id: &str) -> &'a LayoutNode {
    nodes
        .iter()
        .find(|n| n.test_id.as_deref() == Some(id) && !n.hidden)
        .unwrap_or_else(|| panic!("missing {id}"))
}

fn drawn<'a>(nodes: &'a [LayoutNode], shows: impl Fn(&str) -> bool) -> Option<&'a LayoutNode> {
    nodes
        .iter()
        .find(|n| !n.hidden && n.text.as_ref().is_some_and(|t| shows(&t.text.text)))
}

/// Whether `node` is drawn inside `ancestor`.
fn inside(nodes: &[LayoutNode], node: &LayoutNode, ancestor: &LayoutNode) -> bool {
    let mut at = node;
    loop {
        if at.id == ancestor.id {
            return true;
        }
        match nodes.iter().find(|n| n.id == at.parent) {
            Some(parent) if parent.id != at.id => at = parent,
            _ => return false,
        }
    }
}

/// How far the card's body is scrolled: its content's top above its own.
fn scrolled(nodes: &[LayoutNode]) -> f32 {
    let body = region(nodes, "answer-body");
    let top = nodes
        .iter()
        .filter(|n| n.parent == body.id && !n.hidden)
        .map(|n| n.bounds.top().0)
        .fold(f32::INFINITY, f32::min);
    assert!(top.is_finite(), "the body holds its content");
    body.bounds.top().0 - top
}

/// What took the focus since the commands were last cleared.
fn focused(app: &Headless) -> Vec<nsh_core::NodeId> {
    app.screen()
        .commands()
        .iter()
        .filter(|(_, command)| *command == Command::Focus)
        .map(|(id, _)| *id)
        .collect()
}

/// Nothing in the body took the focus, so nothing there is scrolled to as a terminal does to
/// what takes it (whether or not this engine does too): the body itself, or a field outside
/// it, has the keys.
fn nothing_in_the_body_took_the_focus(app: &Headless, nodes: &[LayoutNode], what: &str) {
    let body = region(nodes, "answer-body");
    for id in focused(app) {
        if let Some(node) = nodes.iter().find(|n| n.id == id) {
            assert!(
                node.id == body.id || !inside(nodes, node, body),
                "{what}: {:?} in the body took the focus, which scrolls past the question",
                node.test_id
            );
        }
    }
}

fn line(form: Form) -> f32 {
    match form {
        Form::Desktop => 18.0,
        Form::Phone => 20.0,
        Form::Terminal => 16.0,
    }
}

/// The card's head, Close and Send on screen above `floor` (the keyboard's top), the body
/// between them, the question's opening at the body's top, and every row of the long URL within
/// the window's width.
fn controls_in_view(nodes: &[LayoutNode], shape: Shape, floor: f32, what: &str) {
    let body = region(nodes, "answer-body").bounds;
    let send = region(nodes, "btn-send-answers").bounds;
    let close = region(nodes, "btn-answer-close").bounds;
    assert!(close.top() >= px(0.0), "{what}: Close above the window");
    assert!(
        send.bottom() <= px(floor + 0.5),
        "{what}: Send at {} under the window's foot at {floor}",
        send.bottom().0
    );
    assert!(
        close.bottom() <= body.top() + px(0.5),
        "{what}: the head overlaps the body"
    );
    assert!(
        body.bottom() <= send.top() + px(0.5),
        "{what}: the body overlaps Send"
    );
    for node in nodes.iter().filter(|n| !n.hidden) {
        if node
            .text
            .as_ref()
            .is_some_and(|t| t.text.text.contains(URL_HOST))
        {
            assert!(
                node.bounds.right() <= px(shape.width + 0.5),
                "{what}: the unbroken URL runs past the window"
            );
        }
    }
}

/// The shown question's opening is at the top of the body, in view.
fn opens_at_its_opening(nodes: &[LayoutNode], question: &str, what: &str) {
    assert!(
        scrolled(nodes).abs() < 0.5,
        "{what}: the body opens at its top"
    );
    let body = region(nodes, "answer-body").bounds;
    let opening = region(nodes, question).bounds;
    assert!(
        opening.top() >= body.top() - px(0.5) && opening.top() < body.bottom(),
        "{what}: the question's opening {opening:?} is out of view of {body:?}"
    );
}

// --- The tests on the card of several questions ------------------------------------------------

/// A paragraphs-long `ask_user` question grew its card past a short window, Send and Close with
/// it; the first option took the focus as it opened, which a terminal scrolls to, past the
/// question's opening. The question scrolls whole in the card's body, opening at its top, the
/// body holding the keys, and the last option is reached by scrolling it.
#[test]
fn a_long_question_opens_at_its_opening_and_scrolls_in_its_card() {
    let _one = one_at_a_time();
    for shape in [DESKTOP, NARROW, SHORT, TERMINAL] {
        let what = shape.name;
        let mut app = start_long(shape);
        let nodes = app.screen().layout_nodes();
        controls_in_view(&nodes, shape, shape.height, what);
        opens_at_its_opening(&nodes, "question-0", what);
        nothing_in_the_body_took_the_focus(&app, &nodes, what);
        let body = region(&nodes, "answer-body");
        assert!(
            focused(&app).contains(&body.id),
            "{what}: the body takes the keys"
        );
        let asked = region(&nodes, "question-0");
        assert_eq!(
            asked.text.as_ref().map(|t| t.text.text.as_str()),
            Some(question_text(0).as_str()),
            "{what}: the question is drawn whole"
        );
        if shape.scrolls {
            assert!(
                asked.bounds.size.height > body.bounds.size.height,
                "{what}: the question is longer than the body shows, so the body scrolls"
            );
        }

        app.scroll("id:answer-body", px(100_000.0)).unwrap();
        let nodes = app.screen().layout_nodes();
        let body = region(&nodes, "answer-body").bounds;
        let last = region(&nodes, &format!("opt-q-long-{}", OPTIONS - 1)).bounds;
        assert!(
            last.top() >= body.top() - px(0.5) && last.bottom() <= body.bottom() + px(0.5),
            "{what}: the last option is reached by scrolling the body"
        );
        controls_in_view(&nodes, shape, shape.height, what);

        // A change within the question (as a pick or a word typed is) keeps the scroll.
        let at_end = scrolled(&nodes);
        app.press("id:mark-sending").unwrap();
        app.wait_for("text:sending…").unwrap();
        let nodes = app.screen().layout_nodes();
        assert!(
            (scrolled(&nodes) - at_end).abs() < 0.5,
            "{what}: a change within the question moved the body's scroll"
        );
    }
}

/// The full prompt and controls must remain reachable when tabs, card controls and the
/// software keyboard leave no room for the normal inner viewport.
#[test]
fn a_tall_phone_keyboard_leaves_the_whole_answer_surface_scrollable() {
    let _one = one_at_a_time();
    let mut app = start_long(PHONE);
    let keyboard = 320.0;
    app.set_environment("the tall keyboard rises", |e| {
        e.keyboard_height = px(keyboard)
    })
    .unwrap();
    let nodes = app.screen().layout_nodes();
    let surface = region(&nodes, "answer-surface").bounds;
    assert!(surface.size.height >= px(20.0));
    assert!(surface.bottom() <= px(PHONE.height - keyboard + 0.5));
    let close = region(&nodes, "btn-answer-close").bounds;
    assert!(close.top() >= surface.top() && close.bottom() <= surface.bottom());

    let prompt = region(&nodes, "question-0");
    assert_eq!(prompt.text.as_ref().unwrap().text.text, question_text(0));
    assert!(prompt.bounds.bottom() > surface.bottom());
    app.scroll(
        "id:answer-surface",
        prompt.bounds.bottom() - surface.bottom() + px(1.0),
    )
    .unwrap();
    let nodes = app.screen().layout_nodes();
    let end = region(&nodes, "question-0").bounds.bottom();
    assert!(end >= surface.top() + px(20.0) && end <= surface.bottom());

    let choice = format!("opt-q-long-{}", OPTIONS - 1);
    for id in [choice.as_str(), "btn-send-answers"] {
        let nodes = app.screen().layout_nodes();
        let delta = region(&nodes, id).bounds.bottom() - surface.bottom() + px(1.0);
        app.scroll("id:answer-surface", delta).unwrap();
        let nodes = app.screen().layout_nodes();
        let bounds = region(&nodes, id).bounds;
        assert!(
            bounds.top() >= surface.top() && bounds.bottom() <= surface.bottom() + px(0.5),
            "{id} not reachable: {bounds:?} in {surface:?}"
        );
    }
    app.press("id:btn-send-answers").unwrap();
    app.scroll("id:answer-surface", px(-100_000.0)).unwrap();
    app.press("id:btn-answer-close").unwrap();
}

/// The tabs wrapped onto rows of their long headers, and the card's title, the first
/// question's cut, was drawn over every question: going on to the next question left its
/// opening under them, or the body where the last one was scrolled to. The tabs keep to one
/// row, scrolled to the shown one; the title to two lines (one in a terminal); and each
/// question and Review opens at the body's top, the body taking the keys.
#[test]
fn each_question_and_review_open_at_their_top_under_one_row_of_tabs() {
    let _one = one_at_a_time();
    for shape in [NARROW, TERMINAL] {
        let what = shape.name;
        let mut app = start_long(shape);
        let nodes = app.screen().layout_nodes();
        let row = region(&nodes, "answer-tabs").bounds;
        let tab = region(&nodes, "seg-answer-0").bounds;
        assert!(
            row.size.height <= tab.size.height + px(1.0),
            "{what}: the tabs wrapped onto more than one row"
        );
        let title = utf8_prefix(&question_text(0), 160);
        let head = drawn(&nodes, |t| t == title)
            .expect("the title is drawn")
            .bounds;
        let lines = if shape.form == Form::Terminal {
            1.0
        } else {
            2.0
        };
        assert!(
            head.size.height <= px(lines * line(shape.form) + 0.5),
            "{what}: the title takes more than {lines} lines"
        );

        for at in [1, QUESTIONS - 1] {
            app.scroll("id:answer-body", px(100_000.0)).unwrap();
            assert!(
                scrolled(&app.screen().layout_nodes()) > 0.0,
                "{what}: the question before {at} scrolled"
            );
            app.clear_commands();
            app.press(&format!("id:show-{at}")).unwrap();
            app.wait_for(&format!("id:question-{at}")).unwrap();
            let nodes = app.screen().layout_nodes();
            let question = format!("question-{at}");
            opens_at_its_opening(&nodes, &question, what);
            controls_in_view(&nodes, shape, shape.height, what);
            nothing_in_the_body_took_the_focus(&app, &nodes, what);
            assert!(
                focused(&app).contains(&region(&nodes, "answer-body").id),
                "{what}: the body takes the keys at question {at}"
            );
            let row = region(&nodes, "answer-tabs").bounds;
            let tab = region(&nodes, &format!("seg-answer-{at}")).bounds;
            assert!(
                tab.left() >= row.left() - px(0.5) && tab.right() <= row.right() + px(0.5),
                "{what}: the shown tab {at} is scrolled out of the tabs' row"
            );
        }

        app.scroll("id:answer-body", px(100_000.0)).unwrap();
        app.press(&format!("id:show-{REVIEW}")).unwrap();
        app.wait_for("id:review-0").unwrap();
        let nodes = app.screen().layout_nodes();
        assert!(
            scrolled(&nodes).abs() < 0.5,
            "{what}: Review opens at its top"
        );
        controls_in_view(&nodes, shape, shape.height, what);
    }
}

/// With the body holding the keys and no option focused, Down went to option 2, as if option 1
/// had the focus. The first Down reaches option 1, the next option 2; Up from the body the
/// last.
#[test]
fn the_first_down_from_the_body_reaches_option_one() {
    let _one = one_at_a_time();
    for shape in [DESKTOP, TERMINAL] {
        let what = shape.name;
        let mut app = start_long(shape);
        let option = |app: &Headless, n: usize| {
            region(&app.screen().layout_nodes(), &format!("opt-q-long-{n}")).id
        };
        app.clear_commands();
        app.press_key("down").unwrap();
        assert!(
            focused(&app).contains(&option(&app, 0)),
            "{what}: the first Down reaches option 1"
        );
        app.clear_commands();
        app.press_key("down").unwrap();
        assert!(
            focused(&app).contains(&option(&app, 1)),
            "{what}: the next Down reaches option 2"
        );
        drop(app);
        let mut app = start_long(shape);
        app.clear_commands();
        app.press_key("up").unwrap();
        assert!(
            focused(&app).contains(&option(&app, OPTIONS - 1)),
            "{what}: Up from the body reaches the last option"
        );
    }
}

// --- The sample's own question, in Ask's pane, answered ------------------------------------------

/// The sample chat waiting on an `ask_user` question, and the question that follows its answer.
const CHAT: &str = "A-15";
const ASKED: &str = "q-1";
const NEXT: &str = "q-2";

/// The sample chat as Ask's pane draws it (its conversation, the dock, the answer card in the
/// composer's place, the status row) on the sample's data, under a control that makes its question
/// paragraphs long, lifted over a phone's keyboard as Ask's drawer is.
#[component]
fn AskedInPane() -> impl IntoElement {
    let shape = shown();
    let app = AppState::install(shape.form);
    // The sample chosen before the pane is built, as the app builds its views again for a new
    // source, and Ask keyed to the sample chat, as choosing it in Ask's switcher keys it: Ask
    // takes input only for the chat it is keyed to.
    app.set_data(DataState::Fixture);
    app.session.update(|state| state.ask = Some(Id::from(CHAT)));
    on_rows(shape.form, view())
        .w(px(shape.width))
        .h(px(shape.height))
        .flex_col()
        .justify_end()
        .child(
            view()
                .flex_row()
                .gap(px(8.0))
                .child(
                    view()
                        .test_id("lengthen")
                        .on_press(move || lengthen(app, ASKED))
                        .child(text("L")),
                )
                .child(
                    view()
                        .test_id("lengthen-next")
                        .on_press(move || lengthen(app, NEXT))
                        .child(text("N")),
                ),
        )
        .child(phone_panel(app))
}

const FINAL_SENTENCE: &str = "Please confirm the week preset before continuing.";

fn served_prompt() -> String {
    format!(
        "{OPENING} which of these constraints still hold, because each one changes what the gate must check and who has to sign off before the tag goes out.\n\nThe failing run is https://{URL_HOST}/{}\n\n{FINAL_SENTENCE}",
        "a1b2c3d4e5f6".repeat(40)
    )
}

/// The question the sample asks, as read, made paragraphs long, its brief's and card's title its
/// 160-byte cut, as corral-pi titles it. The host still holds the card by its id, so the answer
/// goes to it as it would.
fn lengthen(app: AppState, id: &'static str) {
    let long = served_prompt();
    let title = utf8_prefix(&long, 160);
    app.feed.update(move |feed| {
        let target = DetailRef::SessionCards { id: CHAT.into() };
        if let Some(cache) = feed.details.get_mut(&detail_key(&target))
            && let Some(DetailBody::SessionCards(cards)) = cache.merged.as_mut()
            && let Some(card) = cards.cards.iter_mut().find(|card| card.id == id)
        {
            card.title.clone_from(&title);
            if let Some(question) = card.questions.first_mut() {
                question.text.clone_from(&long);
            }
        }
        if let Some(state) = feed.live.get_mut(CHAT).and_then(|live| live.state.as_mut()) {
            for brief in &mut state.cards {
                if brief.id == id {
                    brief.title.clone_from(&title);
                }
            }
        }
    });
}

fn start_pane(shape: Shape) -> Headless {
    let mut app = Headless::start(config(
        shape,
        nsh_testing::root::windowed_root::<AskedInPane>(),
    ))
    .unwrap();
    app.wait_for("id:lengthen").unwrap();
    app
}

/// Brings the dock's card `card` into the composer's place, read.
fn bring(app: &mut Headless, card: &str, read: &str) {
    app.wait_for_within(&format!("id:dock-{card}"), Duration::from_secs(20))
        .unwrap();
    app.press(&format!("id:dock-{card}")).unwrap();
    app.wait_for_within(&format!("id:{read}"), Duration::from_secs(20))
        .unwrap();
}

/// The owner answers the sample's long `ask_user` question in a short Ask pane: the whole
/// question scrolls in the card, its options and Send stay reachable (above a
/// tiny phone's keyboard once its note takes words), 1 picks the first option and Send sends
/// it, and the host takes it: the card goes and the answer is in the conversation. On a phone
/// and in a short terminal the question that follows takes only words: its field takes the keys
/// outside the body, which opens at the question's top, and its words are sent.
#[test]
fn a_long_ask_user_question_is_answered_in_a_short_pane() {
    let _one = one_at_a_time();
    let long = served_prompt();
    let shape = PHONE;
    let what = shape.name;
    let floor = shape.height - shape.keyboard;
    let mut app = start_pane(shape);
    bring(&mut app, ASKED, &format!("opt-{ASKED}-0"));
    app.clear_commands();
    app.press("id:lengthen").unwrap();
    app.wait_for(&format!("text:/^{OPENING}/")).unwrap();

    let nodes = app.screen().layout_nodes();
    controls_in_view(&nodes, shape, shape.height, what);
    let asked = region(&nodes, "question-0");
    assert_eq!(
        asked.text.as_ref().map(|t| t.text.text.as_str()),
        Some(long.as_str()),
        "{what}: the question is drawn whole, as received"
    );
    let body = region(&nodes, "answer-body").bounds;
    assert!(
        asked.bounds.top() < body.bottom(),
        "{what}: the question's opening is out of view"
    );
    nothing_in_the_body_took_the_focus(&app, &nodes, what);
    let delta = (asked.bounds.bottom() - body.bottom()).0.max(0.0);
    app.scroll("id:answer-body", px(delta + 1.0)).unwrap();
    let nodes = app.screen().layout_nodes();
    let end = region(&nodes, "question-0");
    let body = region(&nodes, "answer-body").bounds;
    assert!(
        end.text
            .as_ref()
            .unwrap()
            .text
            .text
            .ends_with(FINAL_SENTENCE)
    );
    assert!(end.bounds.bottom() <= body.bottom() + px(0.5));

    // Continue down from the end of the prompt to the answer choices.
    if shape.scrolls {
        app.scroll("id:answer-body", px(100_000.0)).unwrap();
    }
    let nodes = app.screen().layout_nodes();
    let body = region(&nodes, "answer-body");
    let words = region(&nodes, &format!("field-answer-{ASKED}-0"));
    assert!(!inside(&nodes, words, body));
    controls_in_view(&nodes, shape, shape.height, what);

    app.press_key("1").unwrap();
    app.wait_for("text:Send answers").unwrap();
    if shape.keyboard > 0.0 {
        let note_id = format!("field-answer-{ASKED}-0-note");
        let note = format!("id:{note_id}");
        app.wait_for_within(&note, Duration::from_secs(5)).unwrap();
        app.type_text(&note, "keep the week preset").unwrap();
        let before = region(&app.screen().layout_nodes(), &note_id).id;
        app.set_environment("the keyboard rises", |e| {
            e.keyboard_height = px(shape.keyboard);
        })
        .unwrap();
        let nodes = app.screen().layout_nodes();
        let note = region(&nodes, &note_id);
        assert_eq!(
            note.id, before,
            "resizing must not remount the editing field"
        );
        let body = region(&nodes, "answer-body");
        let surface = region(&nodes, "answer-surface");
        assert!(!inside(&nodes, note, body));
        if body.bounds.size.height > surface.bounds.size.height {
            app.scroll("id:answer-surface", px(100_000.0)).unwrap();
        } else {
            controls_in_view(&nodes, shape, floor, what);
        }
        let nodes = app.screen().layout_nodes();
        assert!(region(&nodes, &note_id).bounds.bottom() <= px(floor + 0.5));
        assert!(region(&nodes, "btn-send-answers").bounds.bottom() <= px(floor + 0.5));
    }
    app.press("id:btn-send-answers").unwrap();
    app.wait_for_gone("id:btn-send-answers", Duration::from_secs(10))
        .unwrap_or_else(|e| panic!("{what}: the answer was not taken: {e}"));
    app.wait_for_within("text:/This device's zone/", Duration::from_secs(20))
        .unwrap_or_else(|e| panic!("{what}: the answer is not in the conversation: {e}"));

    if shape.keyboard > 0.0 {
        app.set_environment("the keyboard falls", |e| e.keyboard_height = px(0.0))
            .unwrap();
    }
    let field = format!("field-answer-{NEXT}-0");
    app.wait_for_within(&format!("id:dock-{NEXT}"), Duration::from_secs(20))
        .unwrap();
    app.press("id:lengthen-next").unwrap();
    app.clear_commands();
    bring(&mut app, NEXT, &field);
    let nodes = app.screen().layout_nodes();
    let field_node = region(&nodes, &field);
    let body = region(&nodes, "answer-body");
    assert!(
        !inside(&nodes, field_node, body),
        "{what}: the words-only field is in the body, scrolled to as it takes the keys"
    );
    assert!(
        focused(&app).contains(&field_node.id),
        "{what}: the words-only field takes the keys"
    );
    nothing_in_the_body_took_the_focus(&app, &nodes, what);
    opens_at_its_opening(&nodes, "question-0", what);
    if shape.keyboard > 0.0 {
        app.set_environment("the keyboard rises", |e| {
            e.keyboard_height = px(shape.keyboard);
        })
        .unwrap();
    }
    let nodes = app.screen().layout_nodes();
    let question = region(&nodes, "question-0");
    let body = region(&nodes, "answer-body").bounds;
    let surface = region(&nodes, "answer-surface").bounds;
    let viewport = if body.size.height > surface.size.height {
        "answer-surface"
    } else {
        "answer-body"
    };
    let visible = region(&nodes, viewport).bounds;
    assert!(question.bounds.top() < visible.bottom());
    assert_eq!(question.text.as_ref().unwrap().text.text, long);
    assert!(question.bounds.bottom() > visible.bottom());
    let scroller = format!("id:{viewport}");
    app.scroll(
        &scroller,
        question.bounds.bottom() - visible.bottom() + px(1.0),
    )
    .unwrap();
    let nodes = app.screen().layout_nodes();
    assert!(region(&nodes, "question-0").bounds.bottom() <= visible.bottom() + px(0.5));
    if viewport == "answer-surface" {
        app.scroll(&scroller, px(100_000.0)).unwrap();
    }
    app.type_text(&format!("id:{field}"), "Mention the week preset")
        .unwrap();
    let nodes = app.screen().layout_nodes();
    if viewport == "answer-body" {
        controls_in_view(&nodes, shape, floor, what);
    }
    assert!(region(&nodes, "btn-send-answers").bounds.bottom() <= px(floor + 0.5));
    let typed = region(&nodes, &field).bounds;
    assert!(
        typed.bottom() <= px(floor + 0.5),
        "{what}: the field taking words is under the keyboard"
    );
    app.press("id:btn-send-answers").unwrap();
    app.wait_for_gone("id:btn-send-answers", Duration::from_secs(10))
        .unwrap_or_else(|e| panic!("{what}: the words were not taken: {e}"));
    app.wait_for_within("text:/Mention the week preset/", Duration::from_secs(20))
        .unwrap_or_else(|e| panic!("{what}: the words are not in the conversation: {e}"));
}
