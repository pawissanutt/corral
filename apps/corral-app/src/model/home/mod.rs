//! Home: what waits on the owner, then what is working, then what finished since the last
//! visit, tasks and sessions mixed. Needs you lists tasks with an attention reason, Blocked
//! tasks, ready reviews, and Blocked sessions that are not the run of a task already
//! listed. A task and a session share one row anatomy; the id's prefix and the role word tell
//! them apart.
//!
//! On a wide screen Home is a dashboard (`dash`, `cards`): numbers, what waits as cards, what
//! works as lanes and panels for the rest. On a phone and a narrow terminal it is the three
//! sections as one list ([`sections`]).

pub mod board;
mod cards;
mod dash;
mod digest;
mod lanes;

pub use cards::{Card, Decision, card, decision, watched_run};
pub use dash::{
    Cost, CostRow, ProjectLine, StatusBar, Tile, by_status, cost, cost_request, project_facts,
    projects, tiles,
};
pub use digest::{EventLine, Since, latest, since};
pub use lanes::{Key, Lane, Segment, Track, lanes, lanes_request, legend};

use corral_types::Status;

use crate::model::agents::{SessionLine, session_line, session_lines};
use crate::model::daemon::{Feed, Task};
use crate::model::list::{self, Section};
use crate::model::next::{NextStep, next_step, session_next_step};
use crate::model::pipeline::row_phrase;
use crate::model::projects::Scope;
use crate::model::status::{Look, SessionState, session_look, status_look, status_word};
use crate::model::tasks::{self, Board};
use crate::model::{Id, Live};

pub const TITLE: &str = "Home";
pub const NEEDS_YOU: &str = "Needs you";
pub const WORKING: &str = "Working";
pub const FINISHED: &str = "Just finished";
/// What Home says when nothing waits, nothing works and nothing finished.
pub const EMPTY: &str = "Nothing waits on you and nothing is working.";
/// What the Needs you cards say when nothing waits.
pub const NOTHING_WAITS: &str = "Nothing waits on you.";
/// What Home says while the board is not complete: what waits on the owner is not known.
pub const LOADING: &str = "Loading tasks: what waits on you is not known yet.";
pub const UNAVAILABLE: &str = "Tasks are unavailable, so what waits on you is not known.";
/// Ask opened with the project in scope as its context, and the sentence behind it.
pub const ASK_PROJECT: &str = "Ask about this project";
pub const ASK_PROJECT_HINT: &str = "Ask with this project as the context; ideas filed land in it";

/// Home's own state: the row or card the keys stand on, a task's id or a session's, and
/// whether Home shows as the dashboard, where the keys walk only the cards of Needs you.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct State {
    pub selected: Option<Id>,
    pub wide: bool,
}

/// The page a Home row opens: a session's when the daemon lists the id as a session, else the
/// task's (a finished task is off the open-task list but still has its page).
pub fn live_of(feed: &Feed, id: &Id) -> Live {
    if feed.board.task(id).is_none() && session_line(feed, id).is_some() {
        Live::Session(id.clone())
    } else {
        Live::Task(id.clone())
    }
}

/// The record whose More menu a Home row carries.
pub fn record_of(feed: &Feed, id: &Id) -> crate::model::work::Record {
    match live_of(feed, id) {
        Live::Session(id) => crate::model::work::Record::Session(id),
        Live::Task(id) | Live::Plan(id) | Live::Review(id) => crate::model::work::Record::Task(id),
    }
}

/// Whether the task needs the owner: an advisory alert, Blocked, or ready to land.
pub fn task_needs_you(task: &Task) -> bool {
    task.attention().is_some()
        || task.status() == Status::Blocked
        || (task.status() == Status::Review && task.row.ready)
}

/// Whether Corral or a worker is at the task without needing the owner.
pub fn task_working(task: &Task) -> bool {
    !task_needs_you(task) && matches!(task.status(), Status::Running | Status::Review)
}

fn tasks<'a>(feed: &'a Feed, scope: &'a Scope) -> impl Iterator<Item = &'a Task> {
    feed.board
        .tasks()
        .iter()
        .filter(move |task| scope.matches(task.project()))
}

/// The sessions Home lists beside the tasks: a run is listed by its task, so only chats and
/// builds stand for themselves.
fn sessions(feed: &Feed, scope: &Scope, state: SessionState) -> Vec<SessionLine> {
    session_lines(feed, &scope.filter())
        .into_iter()
        .filter(|session| session.task.is_none() && session.state == state)
        .collect()
}

/// What waits on the owner in scope, tasks first: the rows of Needs you and the cards.
pub fn needs_you(feed: &Feed, scope: &Scope) -> Vec<Id> {
    tasks(feed, scope)
        .filter(|task| task_needs_you(task))
        .map(|task| task.id.clone())
        .chain(
            sessions(feed, scope, SessionState::Blocked)
                .into_iter()
                .map(|session| session.id),
        )
        .collect()
}

/// What is working in scope, tasks first: the rows of Working and the lanes.
pub fn working(feed: &Feed, scope: &Scope) -> Vec<Id> {
    tasks(feed, scope)
        .filter(|task| task_working(task))
        .map(|task| task.id.clone())
        .chain(
            sessions(feed, scope, SessionState::Working)
                .into_iter()
                .map(|session| session.id),
        )
        .collect()
}

/// How many things wait on the owner in the whole workspace: the count on Home's place.
pub fn needs_you_count(feed: &Feed) -> usize {
    needs_you(feed, &Scope::All).len()
}

/// Home's sections as one list: Needs you, Working, then Just finished. A section with nothing
/// in it is left out.
pub fn sections(feed: &Feed, scope: &Scope) -> Vec<Section> {
    [
        ("needs-you", NEEDS_YOU, needs_you(feed, scope)),
        ("working", WORKING, working(feed, scope)),
        ("finished", FINISHED, since(feed, scope).finished),
    ]
    .into_iter()
    .filter(|(_, _, rows)| !rows.is_empty())
    .map(|(key, label, rows)| Section {
        key: key.to_owned(),
        label: label.to_owned(),
        look: None,
        count: rows.len(),
        note: None,
        fold: None,
        rows,
    })
    .collect()
}

/// Every row the keys walk: the cards of Needs you on the dashboard, the list's rows otherwise.
pub fn order(feed: &Feed, scope: &Scope, state: &State) -> Vec<Id> {
    if state.wide {
        needs_you(feed, scope)
    } else {
        list::order(&sections(feed, scope))
    }
}

/// What Home says in place of what it lists: `nothing` when the board is complete and Home
/// lists nothing, else, until the board is complete, that what waits is not known.
pub fn notice(feed: &Feed, empty: bool, nothing: &'static str) -> Option<&'static str> {
    unknown(feed).or_else(|| empty.then_some(nothing))
}

/// Why what waits on the owner is not known: the board is still coming or cannot come; none
/// once it is complete.
pub fn unknown(feed: &Feed) -> Option<&'static str> {
    match tasks::board(feed) {
        Board::Complete => None,
        Board::Loading => Some(LOADING),
        Board::Unavailable => Some(UNAVAILABLE),
    }
}

/// The head's word on what needs the owner, none while the board is not complete.
fn need_phrase(feed: &Feed, scope: &Scope) -> Option<String> {
    if !feed.board.complete {
        return None;
    }
    let need = needs_you(feed, scope).len();
    Some(if need == 0 {
        "nothing needs you".to_owned()
    } else {
        format!("{need} need you")
    })
}

/// Home's head: `3 need you · 4 working · 2 finished since 09:16`. While the board is not
/// complete it counts only what finished.
pub fn summary(feed: &Feed, scope: &Scope) -> String {
    let since = since(feed, scope);
    let finished = match &since.at {
        Some(at) => format!("{} finished since {at}", since.finished.len()),
        None => format!("{} finished since your last visit", since.finished.len()),
    };
    match need_phrase(feed, scope) {
        Some(need) => format!(
            "{need} · {} working · {finished}",
            working(feed, scope).len()
        ),
        None => finished,
    }
}

/// The dashboard's head: what needs the owner and since when the numbers count.
pub fn dash_summary(feed: &Feed, scope: &Scope) -> String {
    let Some(need) = need_phrase(feed, scope) else {
        return since(feed, scope)
            .at
            .map_or_else(String::new, |at| format!("since your last visit at {at}"));
    };
    match since(feed, scope).at {
        Some(at) => format!("{need} · since your last visit at {at}"),
        None => need,
    }
}

/// Home's title: the project in scope, else Home.
pub fn title(scope: &Scope) -> String {
    scope
        .project()
        .map_or_else(|| TITLE.to_owned(), ToString::to_string)
}

/// One row of Home: a task or a session in the same anatomy.
#[derive(Debug, Clone, PartialEq)]
pub struct HomeRow {
    pub id: Id,
    /// The page the row opens.
    pub live: Live,
    pub look: Look,
    /// The status or state word: `Blocked`, `Working`.
    pub word: &'static str,
    /// The task's title, or a session's role and name.
    pub title: String,
    /// What is happening or asked, as one phrase.
    pub now: String,
    pub next: Option<NextStep>,
    /// A small thing answered in the list on a phone: a Blocked task whose next step is a
    /// reply, a chat's question. Anything else opens its page.
    pub in_place: bool,
}

impl HomeRow {
    /// What a screen reader hears for the row.
    pub fn spoken(&self) -> String {
        let mut spoken = format!("{} {}, {}", self.id, self.title, self.word);
        if !self.now.is_empty() {
            spoken.push_str(", ");
            spoken.push_str(&self.now);
        }
        spoken
    }
}

/// The role of a chat as the daemon names it; a build's choices open its page.
const CHAT_ROLE: &str = "assistant";

/// The row of a task or a session by its id, or of a task that finished since the last
/// visit; none once the daemon lists none of them.
pub fn row(feed: &Feed, id: &Id) -> Option<HomeRow> {
    if let Some(task) = feed.board.task(id) {
        let question = cards::question_step(feed, task);
        return Some(HomeRow {
            id: id.clone(),
            live: Live::Task(id.clone()),
            look: status_look(task.status()),
            word: status_word(task.status()),
            title: task.title().to_owned(),
            now: row_phrase(task, feed),
            in_place: question.is_none() && crate::model::work::reply_box(task).is_some(),
            next: question.or_else(|| next_step(task)),
        });
    }
    let Some(session) = session_line(feed, id) else {
        return digest::finished_row(feed, id);
    };
    let title = if session.name.is_empty() {
        session.role.clone()
    } else {
        format!("{} · {}", session.role, session.name)
    };
    Some(HomeRow {
        id: id.clone(),
        live: Live::Session(id.clone()),
        look: session_look(session.state),
        word: session.state.word(),
        in_place: session.state == SessionState::Blocked && session.role == CHAT_ROLE,
        title,
        now: session.doing.clone().unwrap_or_default(),
        next: session_next_step(&session),
    })
}

#[cfg(test)]
mod tests {
    use corral_protocol::rows::AssistantKind;
    use corral_protocol::rows::AssistantState;

    use super::*;
    use crate::model::agents::source_tests::assistant;
    use crate::model::daemon::{bare_task, task_row};

    fn task(id: &str, status: Status, ready: bool) -> Task {
        let mut row = task_row(bare_task(id, id, status, jiff::Timestamp::UNIX_EPOCH));
        row.ready = ready;
        Task::new(row)
    }

    /// A build waiting on an answer sat in the Agents roster while the home screen showed an
    /// idle loop: what waits on the owner is tasks and sessions alike, and a review still
    /// being verified is not the owner's move.
    #[test]
    fn needs_you_is_blocked_tasks_ready_reviews_and_blocked_sessions() {
        let mut feed = Feed::default();
        feed.board.apply_batch(
            1,
            vec![
                task("T-1", Status::Blocked, false),
                task("T-2", Status::Review, true),
                task("T-3", Status::Review, false),
                task("T-4", Status::Running, false),
                task("T-5", Status::Ready, false),
            ],
            &[],
        );
        let mut waiting = assistant("B-k3x9", AssistantKind::Build);
        waiting.state = AssistantState::Waiting;
        feed.assistants.insert("B-k3x9".into(), waiting);
        let mut working = assistant("B-p8d1", AssistantKind::Build);
        working.state = AssistantState::Working;
        feed.assistants.insert("B-p8d1".into(), working);
        let ids = |rows: &[Id]| rows.iter().map(ToString::to_string).collect::<Vec<_>>();
        assert_eq!(
            ids(&needs_you(&feed, &Scope::All)),
            ["T-1", "T-2", "B-k3x9"]
        );
        assert_eq!(needs_you_count(&feed), 3);
        let sections = sections(&feed, &Scope::All);
        assert_eq!(sections.len(), 2);
        assert_eq!(ids(&sections[1].rows), ["T-3", "T-4", "B-p8d1"]);
        let build = row(&feed, &Id::from("B-k3x9")).expect("the build's row");
        assert_eq!(build.word, "Blocked");
        assert_eq!(build.live, Live::Session(Id::from("B-k3x9")));
        assert_eq!(build.next.map(|step| step.label).as_deref(), Some("Answer"));
        // A build's choice is a big thing: it opens its page rather than being answered in
        // the phone's list.
        assert!(!build.in_place);
    }

    #[test]
    fn attention_follows_the_latest_row_without_changing_status_or_next_step() {
        let mut feed = Feed::default();
        let id = Id::from("T-1");
        let mut current = task(id.as_str(), Status::Running, false).row;
        current.run = Some(
            crate::model::agents::source_tests::agent("T-1", "R1", corral_types::Role::Worker).run,
        );
        let next = next_step(&Task::new(current.clone()));
        let reason = "Check the worker session";
        for (rev, alert) in [(1, Some(reason)), (2, None)] {
            current.task.attention = alert.map(str::to_owned);
            feed.board
                .apply_batch(rev, vec![Task::new(current.clone())], &[]);
            assert_eq!(needs_you(&feed, &Scope::All).contains(&id), alert.is_some());
            assert_eq!(working(&feed, &Scope::All).contains(&id), alert.is_none());
            let home = row(&feed, &id).expect("Home row");
            assert_eq!(home.now.contains(reason), alert.is_some());
            assert_eq!(home.next, next);
            assert_eq!(
                card(&feed, &id).expect("Home card").attention.as_deref(),
                alert
            );
            let line = tasks::line(&feed, id.as_str()).expect("Tasks row");
            assert_eq!(line.status, Status::Running);
            assert_eq!(line.now.contains(reason), alert.is_some());
            let band = tasks::band::band(&feed, id.as_str()).expect("task band");
            assert_eq!(band.status, Status::Running);
            assert_eq!(band.attention.as_deref(), alert);
        }
    }

    /// A cold start or a failed tasks topic left Home saying nothing waits and its tiles
    /// counting 0: until the board is complete Home's empty state and the board's tiles read
    /// as unknown, whether the board is still coming or cannot come.
    #[test]
    fn home_reads_unknown_not_empty_until_the_board_is_complete() {
        use crate::model::daemon::{ClientError, TopicState};

        let loading = Feed::default();
        let mut failed = Feed::default();
        failed.topics.insert(
            "tasks".into(),
            TopicState {
                loading: false,
                stale: true,
                error: Some(ClientError {
                    code: "unavailable".into(),
                    message: "board unavailable".into(),
                }),
            },
        );
        for feed in [&loading, &failed] {
            assert_ne!(notice(feed, true, EMPTY), Some(EMPTY));
            let since = since(feed, &Scope::All);
            let tiles = tiles(feed, &Scope::All, &since, &cost(feed));
            for key in ["needs", "working", "ready"] {
                let tile = tiles.iter().find(|tile| tile.key == key);
                assert!(
                    tile.is_some_and(|tile| tile.value.parse::<usize>().is_err()),
                    "{key} counts from a board that is not complete"
                );
            }
        }
        assert_ne!(notice(&loading, true, EMPTY), notice(&failed, true, EMPTY));
        let mut complete = Feed::default();
        complete.board.apply_batch(1, Vec::new(), &[]);
        assert_eq!(notice(&complete, true, EMPTY), Some(EMPTY));
    }

    /// On the dashboard `j` walked from the last card into the lanes, which show no
    /// selection, so Enter opened a page the owner could not see chosen.
    #[test]
    fn the_dashboards_keys_walk_only_the_cards() {
        let mut feed = Feed::default();
        feed.board.apply_batch(
            1,
            vec![
                task("T-1", Status::Blocked, false),
                task("T-4", Status::Running, false),
            ],
            &[],
        );
        let wide = State {
            selected: None,
            wide: true,
        };
        assert_eq!(order(&feed, &Scope::All, &wide), [Id::from("T-1")]);
        let list = State::default();
        assert_eq!(
            order(&feed, &Scope::All, &list),
            [Id::from("T-1"), Id::from("T-4")]
        );
    }

    /// A Blocked task whose Pi worker asked a structured question showed only the generic
    /// Reply box on Home, and a reply never answers the question's card. Once the run host's
    /// state briefs the card, Answer opens it by its id (the oldest owner question, not the
    /// first card); a run of another harness keeps the engine's Reply.
    #[test]
    fn a_pi_runs_question_is_answered_by_its_card_and_another_harness_keeps_reply() {
        use corral_protocol::detail::CardKind;
        use corral_protocol::rows::AgentRow;
        use corral_protocol::session_state::{CardBrief, SessionState as HostState};
        use corral_types::{Blocked, Next, Op, Role, SessionRef, SessionStatus};

        use crate::model::agents::source_tests::agent;
        use crate::model::session::Asked;
        use crate::model::session::transcript::LiveSession;
        use crate::model::work::Press;

        let blocked = |id: &str| -> (Task, AgentRow) {
            let mut row = task_row(bare_task(
                id,
                id,
                Status::Blocked,
                jiff::Timestamp::UNIX_EPOCH,
            ));
            row.task.blocked = Some(Blocked {
                reason: "worker needs a reply".into(),
                detail: Some("Which clock should the axes use?".into()),
                next: vec![
                    Next::run(Op::Reply {
                        id: id.into(),
                        text: String::new(),
                        block: None,
                    }),
                    Next::run(Op::Stop { id: id.into() }),
                ],
            });
            let mut run = agent(id, "R1", Role::Worker);
            run.status = SessionStatus::Blocked {
                excerpt: "Which clock should the axes use?".into(),
            };
            row.run = Some(run.run.clone());
            (Task::new(row), run)
        };
        let (pi, mut pi_run) = blocked("T-1");
        pi_run.run.session = Some(SessionRef::Pi {
            socket: "/run/T-1-R1.sock".into(),
            inner: Box::new(SessionRef::Herdr {
                workspace: "w1".into(),
                pane: "w1:p1".into(),
            }),
            dir: "/runs/T-1/R1".into(),
        });
        let (other, other_run) = blocked("T-2");
        let mut feed = Feed::default();
        feed.board.apply_batch(1, vec![pi, other], &[]);
        feed.agents.insert(Id::from("T-1_R1"), pi_run);
        feed.agents.insert(Id::from("T-2_R1"), other_run);
        let (t1, t2) = (Id::from("T-1"), Id::from("T-2"));
        assert_eq!(watched_run(&feed, &t1), Some(Id::from("T-1_R1")));
        // Until the host's state is read nothing says the excerpt is a card: Reply stands.
        assert!(decision(&feed, &t1).is_some_and(|d| d.reply.is_some()));

        let brief = |id: &str, kind: CardKind| CardBrief {
            id: id.into(),
            kind,
            title: "Which clock should the axes use?".into(),
            child: None,
            expires_at: None,
        };
        let mut live = LiveSession::default();
        live.replace_state(Some(Box::new(HostState {
            cards: vec![
                brief("edit-1", CardKind::Confirm),
                brief("q-7", CardKind::Question),
            ],
            ..HostState::default()
        })));
        feed.live.insert(Id::from("T-1_R1"), live);
        let answer = Press::Question {
            session: Id::from("T-1_R1"),
            asked: Asked::Card("q-7".into()),
        };
        let next = card(&feed, &t1).and_then(|card| card.next);
        assert_eq!(
            next.map(|step| (step.label, step.press)),
            Some(("Answer".into(), answer.clone()))
        );
        let decided = decision(&feed, &t1).expect("the task is Blocked");
        assert_eq!(decided.reply, None);
        assert_eq!(
            decided.steps.first().and_then(|step| step.action.clone()),
            Some(answer)
        );
        assert!(row(&feed, &t1).is_some_and(|row| !row.in_place));

        assert_eq!(watched_run(&feed, &t2), None);
        assert!(decision(&feed, &t2).is_some_and(|d| d.reply.is_some()));
    }
}
