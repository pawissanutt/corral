//! A session's Session menu, on its list row and its page head: Open beside (the desktop
//! pane), the run controls that apply to
//! it (Cancel turn, Pause, Resume, Rewind…, Terminate or Stop, Relaunch or Resume), then for a
//! run Reply (its task's engine operation) and its task's whole Actions menu. A chat's or a
//! build's menu holds its controls, and a build stopped here also Remove…, so removal never
//! depends on the row or the inspector having room for it.

use corral_protocol::rows::AssistantState;
use corral_protocol::session_host::SessionAction;
use corral_types::{Run, SessionRef, SessionStatus};

use crate::model::Id;
use crate::model::daemon::{self, Feed};
use crate::model::work::{Press, Record, Verb, VerbAction, loaded_task, session_task};

use super::control::{Control, control_verbs};

pub(super) const ACP_CONTROLS: &[Control] = &[
    Control::Cancel,
    Control::Pause,
    Control::Resume,
    Control::Rewinds,
    Control::Terminate,
    Control::Relaunch,
];

/// A session's reported or persisted runtime, never its role or current profile configuration.
/// A cold session need not have been watched yet.
pub(crate) fn is_acp(feed: &Feed, session: &str) -> bool {
    if feed
        .live
        .get(session)
        .and_then(|live| live.state.as_ref())
        .is_some_and(|state| {
            state.acp.is_some() || state.can.iter().any(|entry| entry.id == "acp_option")
        })
    {
        return true;
    }
    if crate::model::assistant::row(feed, session)
        .and_then(|row| row.build.as_ref())
        .is_some_and(|build| build.harness.as_deref() == Some("acp"))
    {
        return true;
    }
    let acp_run = |run: &Run| matches!(run.session, Some(SessionRef::Acp { .. }));
    if let Some(row) = feed.agents.get(session) {
        return acp_run(&row.run);
    }
    let Some(task) = session_task(session) else {
        return false;
    };
    let Some(run_id) = session
        .strip_prefix(task)
        .and_then(|tail| tail.strip_prefix('_'))
    else {
        return false;
    };
    feed.board.task(task).is_some_and(|task| {
        task.row
            .run
            .iter()
            .chain(&task.row.reviewer)
            .any(|run| run.id == run_id && acp_run(run))
    }) || loaded_task(feed, task)
        .is_some_and(|task| task.runs.iter().any(|run| run.id == run_id && acp_run(run)))
}

/// For ACP, an unreported capability never authorizes the operation. Prefer the host's reason
/// to the catalog's fallback; don't let retained state authorize a stopped host.
pub(crate) fn acp_unavailable(
    feed: &Feed,
    session: &str,
    capability: &str,
    absent: &str,
) -> Option<String> {
    if !is_acp(feed, session) {
        return None;
    }
    let declared = feed
        .live
        .get(session)
        .and_then(|live| live.state.as_ref())
        .and_then(|state| state.can.iter().find(|entry| entry.id == capability));
    match declared {
        Some(entry) if entry.unavailable.is_some() => entry.unavailable.clone(),
        Some(_) => {
            let stopped = crate::model::assistant::row(feed, session).is_some_and(|row| {
                matches!(
                    row.state,
                    AssistantState::Cold | AssistantState::Ended | AssistantState::Failed
                )
            }) || feed
                .agents
                .get(session)
                .is_some_and(|row| row.status == SessionStatus::Gone || row.run.ended.is_some());
            stopped.then(|| "the ACP host is not running; read the recorded transcript".into())
        }
        None => Some(absent.into()),
    }
}

/// Use the same host capabilities for both command dispatch and requests emitted by a part.
pub(crate) fn session_action_capability(action: &SessionAction) -> (&'static str, &'static str) {
    match action {
        SessionAction::ExitOpen => (
            "exit",
            "ACP does not support Pi's Finish flow; use Stop session in the Run menu",
        ),
        SessionAction::BoardRefresh => (
            "board",
            "this ACP host does not manage a board; open Tasks instead",
        ),
        SessionAction::Compact { .. } => ("compact", "ACP cannot compact context from Corral"),
        SessionAction::Export => (
            "export",
            "this ACP host does not export sessions; copy the transcript instead",
        ),
        SessionAction::Shell { .. } => (
            "shell",
            "run shell commands in your own terminal; this ACP host accepts text only",
        ),
        SessionAction::ModelFavorite { .. } => (
            "model_favorite",
            "use the ACP agent's startup configuration for model choices",
        ),
        SessionAction::PlanMode { .. } | SessionAction::PlanStatus { .. } => (
            "plan_mode",
            "ACP does not support Pi plan mode; ask for a plan in a message",
        ),
        SessionAction::Goal { .. } => ("goal", "ACP hosts hold no session goal"),
        SessionAction::Other => ("other", "this action is not supported by the ACP host"),
    }
}

impl Control {
    pub(crate) fn acp_unavailable(self, feed: &Feed, session: &str) -> Option<String> {
        let (capability, absent) = match self {
            Self::Cancel => (
                "cancel",
                "wait for the ACP host to report a cancellable turn",
            ),
            Self::Terminate => ("stop", "wait for the ACP host to report it can be stopped"),
            Self::Pause => ("pause", "ACP cannot hold input; cancel the turn instead"),
            Self::Resume | Self::ResumeCode => (
                "resume",
                "ACP resume is not available; read the recorded transcript",
            ),
            Self::Relaunch => (
                "relaunch",
                "ACP takeover is not available; read the recorded transcript",
            ),
            Self::Rewinds | Self::Rewind(..) => (
                "rewind",
                "ACP cannot rewind; read or copy the earlier messages",
            ),
        };
        acp_unavailable(feed, session, capability, absent)
    }
}

/// The Session menu trigger's words.
pub const SESSION_MENU_LABEL: &str = "Session";

/// The Session menu of session `session` (`T-42_R1`, `A-3`, `B-k3x9`).
pub fn session_verbs(feed: &daemon::Feed, session: &Id) -> Vec<VerbAction> {
    let mut verbs = vec![VerbAction {
        slug: "open-beside",
        label: crate::model::dock::OPEN_BESIDE.into(),
        enabled: true,
        reason: None,
        press: Press::OpenBeside(session.clone()),
    }];
    verbs.extend(control_verbs(feed, session));
    if super::removable(feed, session.as_str()) {
        verbs.push(VerbAction {
            slug: "remove",
            label: "Remove…".into(),
            enabled: true,
            reason: None,
            press: Press::Remove(session.clone()),
        });
    }
    let Some(task) = session_task(session).map(Id::new) else {
        return verbs;
    };
    let record = Record::Task(task.clone());
    // The ACP composer targets this exact run. A task-level Reply can address a later
    // worker, so don't offer that shortcut on a live or retained ACP run's Session menu.
    if !is_acp(feed, session.as_str()) {
        verbs.push(VerbAction {
            slug: Verb::Reply.slug(),
            label: Verb::Reply.label().into(),
            enabled: true,
            reason: None,
            press: Press::Verb {
                record: record.clone(),
                verb: Verb::Reply,
            },
        });
    }
    verbs.push(VerbAction {
        slug: "task-actions",
        label: format!("Task {task}"),
        enabled: true,
        reason: None,
        press: Press::Menu(record),
    });
    verbs
}

#[cfg(test)]
mod tests {
    use corral_protocol::rows::{AssistantKind, AssistantState};
    use corral_types::{Role, SessionStatus};

    use super::super::source_tests::{agent, assistant};
    use super::session_verbs;
    use crate::model::Id;
    use crate::model::daemon::Feed;

    fn slugs(feed: &Feed, id: &str) -> Vec<&'static str> {
        session_verbs(feed, &Id::from(id))
            .iter()
            .map(|verb| verb.slug)
            .collect()
    }

    /// A working worker offers every control; a reviewer is never paused or rewound; a lost
    /// host is relaunched rather than terminated.
    #[test]
    fn each_role_offers_only_the_controls_that_apply() {
        let mut feed = Feed::default();
        let mut worker = agent("T-1", "R1", Role::Worker);
        worker.status = SessionStatus::Working;
        feed.agents.insert(Id::from("T-1_R1"), worker);
        let mut reviewer = agent("T-2", "R2", Role::Reviewer);
        reviewer.status = SessionStatus::Working;
        feed.agents.insert(Id::from("T-2_R2"), reviewer);
        let mut lost = agent("T-3", "R1", Role::Worker);
        lost.status = SessionStatus::Gone;
        feed.agents.insert(Id::from("T-3_R1"), lost);
        assert_eq!(
            slugs(&feed, "T-1_R1"),
            [
                "open-beside",
                "cancel-turn",
                "pause",
                "resume",
                "rewind",
                "terminate",
                "reply",
                "task-actions"
            ]
        );
        assert_eq!(slugs(&feed, "T-2_R2")[1..3], ["cancel-turn", "terminate"]);
        assert_eq!(slugs(&feed, "T-3_R1")[1], "relaunch");
    }

    #[test]
    fn a_cold_acp_build_lists_but_never_enables_resume() {
        let mut feed = Feed::default();
        let id = Id::from("B-acp");
        let mut build = assistant(&id, AssistantKind::Build);
        build.state = AssistantState::Cold;
        build.build = Some(
            serde_json::from_value(serde_json::json!({
                "harness": "acp", "name": "test", "worktree": "/tree", "repo_root": "/repo",
                "here": true, "children": {"live": 0, "waiting": 0, "total": 0}
            }))
            .unwrap(),
        );
        feed.assistants.insert(id.clone(), build);
        assert!(feed.live.is_empty());
        let rows = session_verbs(&feed, &id);
        for slug in ["pause", "resume", "rewind", "relaunch"] {
            let verb = rows.iter().find(|verb| verb.slug == slug).unwrap();
            assert!(!verb.enabled);
            assert!(verb.reason.is_some());
        }
        assert!(super::super::controls(&feed, &id).is_empty());
    }

    #[test]
    fn a_busy_acp_turn_only_sends_follow_up_and_offers_the_declared_controls() {
        use corral_protocol::session_state::{Capability, SendPolicy, SessionState};
        use corral_types::SessionRef;

        use crate::model::daemon::Link;
        use crate::model::effect::{Conn, Effect, Env};
        use crate::model::nav::Form;
        use crate::model::session::transcript::LiveSession;
        use crate::model::session::{Action, Cx, Facts, SessionRole, State, Ui, composer};

        let id = Id::from("T-1_R1");
        let mut feed = Feed {
            link: Link::Up,
            ..Feed::default()
        };
        let mut worker = agent("T-1", "R1", Role::Worker);
        worker.run.session = Some(SessionRef::Acp {
            socket: "/run/bridge.sock".into(),
            inner: Box::new(SessionRef::Process {
                pid: 7,
                dir: "/tree".into(),
            }),
            dir: "/tree".into(),
        });
        feed.agents.insert(id.clone(), worker);
        let mut live = LiveSession::default();
        live.replace_state(Some(Box::new(SessionState {
            open: true,
            can: [
                ("send", Some("wait for the active turn")),
                ("steer", Some("use a follow-up")),
                ("follow_up", None),
                ("cancel", Some("waiting for cancellation")),
                ("stop", None),
            ]
            .into_iter()
            .map(|(id, why)| Capability {
                id: id.into(),
                unavailable: why.map(str::to_owned),
            })
            .collect(),
            ..SessionState::default()
        })));
        feed.live.insert(id.clone(), live);
        let rows = session_verbs(&feed, &id);
        assert!(!rows.iter().any(|verb| verb.slug == "reply"));
        let cancel = rows.iter().find(|verb| verb.slug == "cancel-turn").unwrap();
        assert!(!cancel.enabled);
        assert_eq!(cancel.reason.as_deref(), Some("waiting for cancellation"));
        assert_eq!(
            super::super::controls(&feed, &id),
            [super::Control::Terminate]
        );

        let facts = Facts {
            role: SessionRole::Worker,
            task: None,
        };
        let ui = Ui::default();
        let cx = Cx::new(
            &feed,
            &ui,
            &id,
            Env {
                conn: Conn::Healthy,
                form: Form::Desktop,
            },
            &facts,
        );
        let composer = composer(&cx).unwrap();
        // No steer on this turn: Queue is the one submit, Enter included.
        assert_eq!(
            (composer.send.id, composer.send.policy),
            ("btn-queue", SendPolicy::FollowUp)
        );
        assert!(composer.send.unavailable.is_none());
        assert!(composer.queue.is_none());
        assert!(composer.stop.is_none());

        let mut state = State::default();
        let send = |text: &str, policy| Action::Send {
            session: id.clone(),
            text: text.into(),
            policy,
            attachments: Vec::new(),
            restore: None,
        };
        assert!(
            state
                .act(
                    Action::Control {
                        session: id.clone(),
                        control: super::Control::Pause
                    },
                    &feed
                )
                .is_empty()
        );
        assert!(
            state
                .act(send("/compact now", SendPolicy::FollowUp), &feed)
                .is_empty()
        );
        assert!(state.act(send("hi", SendPolicy::Steer), &feed).is_empty());
        assert!(matches!(
            state
                .act(send("hi", SendPolicy::FollowUp), &feed)
                .as_slice(),
            [Effect::SessionSend { .. }]
        ));
    }

    /// A stopped build is resumed or removed from its menu, wherever the row or inspector has
    /// no room for Remove…; it is never offered Terminate or a turn control.
    #[test]
    fn a_stopped_build_offers_resume_and_remove_only() {
        let mut feed = Feed::default();
        let mut build = assistant("B-k3x9", AssistantKind::Build);
        build.state = AssistantState::Cold;
        feed.assistants.insert("B-k3x9".into(), build);
        assert_eq!(
            slugs(&feed, "B-k3x9"),
            ["open-beside", "relaunch", "remove"]
        );
    }
}
