//! The one composer of a session page: who receives the message, the working indicator, the
//! draft, the model and effort the host reports, and the send controls. Enter sends; while the
//! agent works Enter steers the running turn and Queue holds the text for after it; while the
//! host compacts, Queue is the one submit (Enter too), since no turn can start or be steered.
//! The send's command id is the input id the host and the transcript keep (`echo`). A
//! capability the host declares unavailable shows its control muted with the host's reason; one
//! it does not declare is not drawn. While the dock asks for the owner's reason or answer, Enter
//! gives it instead.
//! A draft starting with `!` is a shell command the host runs for the owner (`!!`: its output
//! stays out of the agent's context), muted with why where the host does not run them; ↑ ↓ walk
//! the session's earlier owner messages (`prompt_history`); a last word starting with `@` opens
//! the file mention popup (`mention`).

use corral_protocol::session_host::SessionAction;
use corral_protocol::session_state::SendPolicy;

use crate::model::agents::{Control, acp_unavailable, is_acp};
use crate::model::daemon::{Feed, Link};
use crate::model::hue::Hue;

use super::actions::acp_send_unavailable;
use super::activity::{self, ActivityLine};
use super::dock::Compose;
use super::echo::{self, EchoState};
use super::mention::{self, MentionMenu};
use super::prompt_history::{self, HistoryKeys};
use super::{Action, Can, Cx, Host, SessionRole};

#[derive(Debug, Clone, PartialEq)]
pub struct SessionComposer {
    pub title: ComposerTitle,
    pub activity: Option<ActivityLine>,
    pub draft: String,
    pub mode: SendMode,
    pub model: Option<ModelPill>,
    pub effort: Option<EffortControl>,
    pub receiver: Option<ReceiverPill>,
    /// The attachment tray's `+`; absent where the host takes none, muted with its reason.
    pub attachments: Option<Option<String>>,
    pub send: SendButton,
    /// `Queue` (Alt+Enter) while the agent works.
    pub queue: Option<SendButton>,
    /// `Stop` while the agent works.
    pub stop: Option<StopButton>,
    /// The key line under the field: `⏎ steer  esc stop  Alt+⏎ queue`.
    pub keys: Vec<(&'static str, &'static str)>,
    /// While the draft is a `!command`: Enter runs it on the host instead of sending it.
    pub shell: Option<ShellMode>,
    /// What ↑ and ↓ do in the field: walk this session's earlier owner messages.
    pub history: HistoryKeys,
    /// The `@` file mention popup while the draft's last word is a mention.
    pub mention: Option<MentionMenu>,
}

/// `shell · output goes to the agent` (`!command`) or `shell · not in context` (`!!command`).
#[derive(Debug, Clone, PartialEq)]
pub struct ShellMode {
    pub hint: &'static str,
    /// Why the host cannot run it now; Enter then does nothing.
    pub unavailable: Option<String>,
    /// What Enter runs; none while the command is empty.
    pub run: Option<Action>,
}

/// The host action a `!command` draft runs: `!!` keeps its output out of the agent's context.
/// None when the draft is no shell command or names none.
pub fn shell_action(draft: &str) -> Option<SessionAction> {
    let rest = draft.trim().strip_prefix('!')?;
    let (command, exclude_from_context) = match rest.strip_prefix('!') {
        Some(command) => (command, true),
        None => (rest, false),
    };
    let command = command.trim();
    (!command.is_empty()).then(|| SessionAction::Shell {
        command: command.to_owned(),
        exclude_from_context,
    })
}

/// Whether the draft is a `!command`, leading spaces aside: the one test shell mode and the `@`
/// popup share.
pub(super) fn shell_typed(draft: &str) -> bool {
    draft.trim_start().starts_with('!')
}

/// Whether the host of `session` declares now that it runs owner shell commands: only then does
/// a `!command` leave, so one is never run on a host that has not said it takes them.
pub(super) fn shell_runs(feed: &Feed, session: &str) -> bool {
    feed.live
        .get(session)
        .and_then(|live| live.state.as_ref())
        .is_some_and(|state| {
            state
                .can
                .iter()
                .any(|capability| capability.id == "shell" && capability.unavailable.is_none())
        })
}

/// Shell mode for the draft of `cx`, with why the host cannot run it: it runs only where the
/// host declares `shell` usable now.
fn shell(cx: &Cx<'_>, refused: Option<&String>) -> Option<ShellMode> {
    let draft = cx.ui.draft.trim_start();
    if !shell_typed(draft) || cx.ui.dock.compose.is_some() {
        return None;
    }
    let unavailable = refused
        .cloned()
        .or_else(|| {
            acp_unavailable(
                cx.feed,
                cx.id,
                "shell",
                "run shell commands in your own terminal; this ACP host accepts text only",
            )
        })
        .or_else(|| match cx.can("shell") {
            Can::Absent => Some("this session's host does not run owner shell commands".into()),
            Can::Unknown => {
                Some("this session's host has not said it runs owner shell commands".into())
            }
            Can::Unavailable(why) => Some(why),
            Can::Yes => match cx.host {
                Host::NotRunning | Host::Ended => Some("the host is not running".into()),
                Host::Unreachable => Some("corrald cannot reach the host".into()),
                Host::Running | Host::Unknown => None,
            },
        });
    let run = shell_action(draft).map(|_| Action::Shell {
        session: cx.id.clone(),
        text: draft.to_owned(),
    });
    Some(ShellMode {
        hint: if draft.starts_with("!!") {
            "shell · not in context"
        } else {
            "shell · output goes to the agent"
        },
        unavailable,
        run,
    })
}

/// Whether the `/` menu may be open over the draft: a one-line `/` command not closed on.
fn slash_typed(cx: &Cx<'_>) -> bool {
    let draft = &cx.ui.draft;
    draft.starts_with('/')
        && !draft.contains('\n')
        && cx.ui.picker.slash_closed.as_deref() != Some(draft.as_str())
}

/// `Message → parent · last input queued`; `Message → land on main · your reason` (Held) while
/// the composer gives a reason.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ComposerTitle {
    pub lead: &'static str,
    /// `→ parent`, `→ a2`, `→ assistant`, `→ a2 · answer`.
    pub to: String,
    /// The receiver's tone: Held in reason mode, You in answer mode.
    pub hue: Hue,
    /// The newest send's standing, while it is current: `last input queued`.
    pub last: Option<(Hue, String)>,
}

/// What Enter does: send a new message, steer the running turn, or give what the dock asked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SendMode {
    Idle,
    Working,
    /// Enter queues behind context compaction.
    Compacting,
    /// Enter chooses the docked option with the text as the owner's reason.
    Reason,
    /// Enter answers a child's question with the text.
    Answer,
}

/// `<provider>/<model> ▾`, as the host reports it; the picker that changes it is its own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelPill {
    pub label: String,
    /// `→ <model>` until the session takes the pending one.
    pub pending: Option<String>,
    /// The host serves model changes but cannot change it now.
    pub unavailable: Option<String>,
    /// While an agent's conversation is open, the pill is that agent's: pressing runs this
    /// (its model choices) instead of opening the session's model list, and nothing while
    /// `unavailable`. None for the session's own agent.
    pub opens: Option<Action>,
}

/// `· effort high`, with the levels the model reports.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EffortControl {
    pub level: Option<String>,
    pub levels: Vec<String>,
    /// An opened agent's effort, as reported: shown, not changed from the composer.
    pub fixed: bool,
}

/// `→ parent ▾`: who the message goes to; the parent or a child that can take a message.
#[derive(Debug, Clone, PartialEq)]
pub struct ReceiverPill {
    pub label: String,
    pub choices: Vec<ReceiverChoice>,
    /// The host serves its children but cannot take a message for them now: muted, this reason.
    pub unavailable: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ReceiverChoice {
    /// None for the parent.
    pub child: Option<String>,
    /// `parent`, `a2 · running`.
    pub label: String,
    pub selected: bool,
    pub action: Action,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SendButton {
    /// `btn-send`, `btn-steer`, `btn-queue`.
    pub id: &'static str,
    pub label: &'static str,
    pub policy: SendPolicy,
    /// Muted with this reason; pressing it does nothing.
    pub unavailable: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct StopButton {
    pub label: &'static str,
    pub action: Action,
    /// The phone's icon-only Stop beside the draft is safe only in the parent's own composer.
    pub inline_on_phone: bool,
}

/// What the composer's place shows when the session takes no message now.
#[derive(Debug, Clone, PartialEq)]
pub struct HostBar {
    /// `The host is not running. Its transcript is kept.`
    pub text: String,
    /// `Resume` (build) or `Relaunch` (assistant, run), when it can be started again here.
    pub action: Option<(&'static str, Action)>,
}

/// Whether the receiver has an active turn to steer.
pub fn working(cx: &Cx<'_>) -> bool {
    let Some(id) = cx.ui.to.as_deref() else {
        return parent_working(cx);
    };
    cx.live
        .and_then(|live| live.fleet.as_ref())
        .is_some_and(|fleet| {
            fleet
                .children
                .iter()
                .any(|child| child.id == id && child.steerable)
        })
}

/// Whether the session's own agent works now, regardless of the receiver.
pub(super) fn parent_working(cx: &Cx<'_>) -> bool {
    cx.state.is_some_and(|state| state.open)
        || (!is_acp(cx.feed, cx.id) && cx.live.is_some_and(|live| live.open))
}

/// The bar in the composer's place, when the session takes no message: a child transcript, an
/// ended session, a stopped host that must be started first, a session without a Pi host.
pub fn host_bar(cx: &Cx<'_>) -> Option<HostBar> {
    if *cx.role == SessionRole::Child {
        return Some(HostBar {
            text:
                "A child agent's conversation is read-only here; steer it from its parent's page."
                    .into(),
            action: None,
        });
    }
    if is_acp(cx.feed, cx.id) && matches!(cx.host, Host::NotRunning | Host::Ended) {
        return Some(HostBar {
            text: "The ACP host is not running. Read the recorded transcript; this session cannot be resumed here.".into(),
            action: None,
        });
    }
    if cx.log_only() {
        return Some(HostBar {
            text: "This session has no Pi host; its log is read-only.".into(),
            action: None,
        });
    }
    let relaunch = |label: &'static str| {
        Some((
            label,
            Action::Control {
                session: cx.id.clone(),
                control: Control::Relaunch,
            },
        ))
    };
    match cx.host {
        Host::Ended => Some(HostBar {
            text: if cx.role.task_bound() {
                "This run has ended.".into()
            } else {
                "This session has ended.".into()
            },
            action: None,
        }),
        Host::NotRunning if *cx.role == SessionRole::Code => Some(HostBar {
            text: if cx.elsewhere() {
                format!(
                    "Continue in its terminal with corral code --resume {}.",
                    cx.id
                )
            } else {
                "The Code host is not running. Its transcript is kept.".into()
            },
            action: (!cx.elsewhere()).then(|| {
                (
                    "Resume",
                    Action::Control {
                        session: cx.id.clone(),
                        control: Control::ResumeCode,
                    },
                )
            }),
        }),
        Host::NotRunning if cx.elsewhere() => Some(HostBar {
            text:
                "This build runs in another terminal that corrald cannot reach; continue it there."
                    .into(),
            action: None,
        }),
        // A message to a stopped chat starts its host; any other role is started first.
        Host::NotRunning if *cx.role == SessionRole::Assistant => None,
        Host::NotRunning => Some(HostBar {
            text: "The host is not running. Its transcript is kept.".into(),
            action: relaunch(if *cx.role == SessionRole::Build {
                "Resume"
            } else {
                "Relaunch"
            }),
        }),
        Host::Running | Host::Unreachable | Host::Unknown => None,
    }
}

/// Why the composer cannot send yet.
fn refusal(cx: &Cx<'_>) -> Option<String> {
    if cx.env.conn.refuses() || cx.feed.link != Link::Up {
        return Some("corrald is unreachable".into());
    }
    if super::actions::model_changing(cx) {
        return Some("Waiting for the model change to finish".into());
    }
    if is_acp(cx.feed, cx.id) {
        // `send` can be unavailable during an open ACP turn that allows follow-ups.
        return (cx.host == Host::Unreachable).then(|| "corrald cannot reach the ACP host".into());
    }
    match cx.can("send") {
        Can::Unavailable(why) => return Some(why),
        Can::Absent => return Some("this session takes no messages".into()),
        Can::Yes | Can::Unknown => {}
    }
    cx.page.filter(|page| !page.replyable).map(|page| {
        page.reply_refusal
            .clone()
            .unwrap_or_else(|| "this session takes no messages now".into())
    })
}

fn receiver(cx: &Cx<'_>) -> Option<ReceiverPill> {
    let steerable: Vec<_> = cx
        .live
        .and_then(|live| live.fleet.as_ref())
        .into_iter()
        .flat_map(|fleet| &fleet.children)
        .filter(|child| child.steerable)
        .collect();
    let to = cx.ui.to.as_deref();
    // Even when nobody can be steered, the owner must be able to leave a stale receiver.
    let stale = to.is_some_and(|id| !steerable.iter().any(|child| child.id == id));
    let children = cx.can("children");
    if !stale && (steerable.is_empty() || matches!(children, Can::Absent)) {
        return None;
    }
    let parent = if *cx.role == SessionRole::Build {
        "parent"
    } else {
        "agent"
    };
    let mut choices = vec![ReceiverChoice {
        child: None,
        label: parent.into(),
        selected: to.is_none(),
        action: Action::Receiver {
            session: cx.id.clone(),
            to: None,
        },
    }];
    if !stale || matches!(children, Can::Yes | Can::Unknown) {
        choices.extend(steerable.iter().map(|child| ReceiverChoice {
            child: Some(child.id.clone()),
            label: format!("{} · {}", child.id, child.state),
            selected: to == Some(child.id.as_str()),
            action: Action::Receiver {
                session: cx.id.clone(),
                to: Some(child.id.clone()),
            },
        }));
    }
    let label = match &cx.ui.dock.compose {
        Some(Compose::Answer { child, .. }) => {
            format!("→ {} · answer ▾", child.as_deref().unwrap_or(parent))
        }
        _ => format!("→ {} ▾", to.unwrap_or(parent)),
    };
    Some(ReceiverPill {
        label,
        choices,
        unavailable: if stale { None } else { unavailable(children) },
    })
}

fn receiver_word(cx: &Cx<'_>) -> String {
    if let Some(child) = &cx.ui.to {
        return child.clone();
    }
    match cx.role {
        SessionRole::Build => "parent".into(),
        SessionRole::Assistant => "assistant".into(),
        role => role.label(),
    }
}

/// The newest send's standing while it is not served yet.
fn last(cx: &Cx<'_>) -> Option<(Hue, String)> {
    let page = cx.page;
    let sent = cx.ui.echoes.iter().rev().find(|sent| {
        (cx.ui.to.is_none() || sent.to == cx.ui.to)
            && !echo::retired(sent, cx.id.as_str(), page, cx.feed)
    })?;
    match echo::state(sent, cx.id.as_str(), cx.feed) {
        EchoState::Pending => Some((Hue::Neutral, "last input pending admission".into())),
        EchoState::Queued { .. } => Some((Hue::Neutral, "last input queued".into())),
        EchoState::Refused(why) => Some((Hue::Fail, format!("last input refused: {why}"))),
        EchoState::Sending | EchoState::Started | EchoState::Withdrawn => None,
    }
}

/// The composer's keys while the host compacts: Enter queues, Esc stops an open turn, and there
/// is no steer and no second queue key.
fn compacting_legend(stops: bool) -> Vec<(&'static str, &'static str)> {
    let mut legend = super::keys::legend(super::Focus::Composer, super::Tab::Chat, false);
    for key in &mut legend {
        if key.0 == "⏎" {
            key.1 = "queue";
        }
    }
    if stops {
        legend.insert(1, ("esc", "stop"));
    }
    legend
}

fn unavailable(can: Can) -> Option<String> {
    match can {
        Can::Unavailable(why) => Some(why),
        _ => None,
    }
}

/// The composer of the session `cx` reads; none where the session takes no message (see
/// [`host_bar`]).
pub fn composer(cx: &Cx<'_>) -> Option<SessionComposer> {
    if host_bar(cx).is_some() {
        return None;
    }
    let working = working(cx);
    let refused = refusal(cx);
    let acp = is_acp(cx.feed, cx.id);
    let acp_policy =
        |policy| acp_send_unavailable(cx.feed, cx.id, policy, cx.ui.to.as_deref(), false);
    let child = cx.ui.to.is_some();
    let compacting = !child && activity::compacting(cx.state);
    let opened = super::fleet::opened_agent(cx);
    let activity = match &opened {
        Some(agent) => agent.activity.clone(),
        None => activity::line(cx.state, cx.live, cx.feed),
    };
    let compose = cx.ui.dock.compose.as_ref();
    let unreachable = (cx.env.conn.refuses() || cx.feed.link != Link::Up)
        .then(|| "corrald is unreachable".to_owned());
    let shell = shell(cx, unreachable.as_ref());
    let (send, queue) = match (compose, &shell) {
        (None, Some(shell)) => {
            let run = SendButton {
                id: "btn-send",
                label: "Run",
                policy: SendPolicy::Steer,
                unavailable: shell.unavailable.clone(),
            };
            (run, None)
        }
        (Some(mode), _) => {
            let send = SendButton {
                id: "btn-send",
                label: match mode {
                    Compose::Reason { .. } => "Send reason",
                    Compose::Answer { .. } => "Send answer",
                },
                policy: SendPolicy::Steer,
                unavailable: refused.or_else(|| {
                    acp_unavailable(
                        cx.feed,
                        cx.id,
                        "cards",
                        "this ACP host has no owner question cards",
                    )
                }),
            };
            (send, None)
        }
        (None, None) if child => (
            SendButton {
                id: "btn-steer",
                label: "Steer",
                policy: SendPolicy::Steer,
                unavailable: refused
                    .or_else(|| acp_policy(SendPolicy::Steer))
                    .or_else(|| unavailable(cx.can("steer")))
                    .or_else(|| (!working).then(|| "This agent is not accepting messages".into())),
            },
            None,
        ),
        // The host takes no prompt while it compacts, turn open or not, so nothing can be steered
        // or started: Queue is the one submit, and the host delivers it once compaction ends.
        (None, None) if compacting => (
            SendButton {
                id: "btn-queue",
                label: "Queue",
                policy: SendPolicy::FollowUp,
                unavailable: refused
                    .or_else(|| acp_policy(SendPolicy::FollowUp))
                    .or_else(|| unavailable(cx.can("follow_up"))),
            },
            None,
        ),
        // An ACP turn takes no steer unless its host says so: Queue is then the one submit on
        // every form, Enter included, as on the phone, whose queue always shows instead.
        (None, None)
            if working
                && acp
                && (cx.env.form == crate::model::nav::Form::Phone
                    || acp_policy(SendPolicy::Steer).is_some()) =>
        {
            (
                SendButton {
                    id: "btn-queue",
                    label: "Queue",
                    policy: SendPolicy::FollowUp,
                    unavailable: refused.or_else(|| acp_policy(SendPolicy::FollowUp)),
                },
                None,
            )
        }
        (None, None) if working => {
            let steer = SendButton {
                id: "btn-steer",
                label: "Steer",
                policy: SendPolicy::Steer,
                unavailable: refused
                    .clone()
                    .or_else(|| acp_policy(SendPolicy::Steer))
                    .or_else(|| unavailable(cx.can("steer"))),
            };
            // A non-ACP phone shows no queue, so it offers nothing to queue and Steer still
            // reaches the working agent; an ACP session's queue does show there, which is why the
            // phone offers it Queue instead of Steer.
            let queues = (acp || !matches!(cx.can("follow_up"), Can::Absent))
                && cx.env.form != crate::model::nav::Form::Phone;
            let queue = queues.then(|| SendButton {
                id: "btn-queue",
                label: "Queue",
                policy: SendPolicy::FollowUp,
                unavailable: refused
                    .or_else(|| acp_policy(SendPolicy::FollowUp))
                    .or_else(|| unavailable(cx.can("follow_up"))),
            });
            (steer, queue)
        }
        (None, None) => {
            let send = SendButton {
                id: "btn-send",
                label: "Send",
                policy: SendPolicy::Steer,
                unavailable: refused.or_else(|| acp_policy(SendPolicy::Steer)),
            };
            (send, None)
        }
    };
    let child_context = opened.is_some() || child;
    let stop =
        (parent_working(cx) && cx.controls().contains(&Control::Cancel)).then(|| StopButton {
            label: if child_context { "Stop parent" } else { "Stop" },
            action: Action::Control {
                session: cx.id.clone(),
                control: Control::Cancel,
            },
            inline_on_phone: !child_context,
        });
    // An open agent conversation shows that agent's model and effort, not the parent's.
    let (model, effort) = match opened {
        Some(agent) => (
            Some(agent.model),
            agent.effort.map(|level| EffortControl {
                level: Some(level),
                levels: Vec::new(),
                fixed: true,
            }),
        ),
        None => (
            cx.model()
                .or_else(|| {
                    // A new thread's list is the chat profiles, even when its default names none.
                    super::actions::start_offered(cx.feed, cx.id.as_str())
                        .then(|| "harness default".to_owned())
                })
                .map(|label| ModelPill {
                    label,
                    pending: cx.state.and_then(|state| state.pending_model.clone()),
                    // An ACP agent's pill opens its negotiated model setting, or says why not.
                    unavailable: if acp {
                        super::acp_options::model_unavailable(cx)
                    } else {
                        unavailable(cx.can("model"))
                    },
                    opens: acp
                        .then(|| Action::Command(super::CommandAction::AcpModel(cx.id.clone()))),
                }),
            cx.state
                .filter(|state| !state.effort_levels.is_empty())
                .map(|state| EffortControl {
                    level: state.effort.clone(),
                    levels: state.effort_levels.clone(),
                    fixed: false,
                }),
        ),
    };
    // An ACP host that takes text files offers File even while it takes no images.
    let attachments = match cx.can("attachments") {
        _ if acp && crate::model::assistant::acp_takes(cx.feed, cx.id).1 => Some(None),
        Can::Yes => Some(None),
        Can::Unavailable(why) => Some(Some(why)),
        Can::Absent | Can::Unknown => acp_unavailable(
            cx.feed,
            cx.id,
            "attachments",
            "this ACP host does not accept attachments",
        )
        .map(Some),
    };
    let (to, hue, mode, mut keys) = match compose {
        Some(Compose::Reason { label, .. }) => (
            format!("→ {} · your reason", label.to_lowercase()),
            Hue::Held,
            SendMode::Reason,
            vec![("⏎", "send reason"), ("esc", "leave")],
        ),
        Some(Compose::Answer { child, .. }) => (
            format!(
                "→ {} · answer",
                child.clone().unwrap_or_else(|| receiver_word(cx))
            ),
            Hue::You,
            SendMode::Answer,
            vec![("⏎", "send answer"), ("esc", "leave")],
        ),
        None => (
            format!("→ {}", receiver_word(cx)),
            Hue::Neutral,
            if compacting && shell.is_none() {
                SendMode::Compacting
            } else if working || child {
                SendMode::Working
            } else {
                SendMode::Idle
            },
            if child {
                send.unavailable
                    .is_none()
                    .then_some(("⏎", "steer"))
                    .into_iter()
                    .collect()
            } else if (compacting || send.id == "btn-queue") && shell.is_none() {
                compacting_legend(stop.is_some())
            } else {
                super::keys::legend(super::Focus::Composer, super::Tab::Chat, working)
            },
        ),
    };
    if acp && compose.is_none() {
        keys.retain(|&(key, _)| match key {
            "⏎" => send.unavailable.is_none(),
            "esc" => stop.is_some(),
            "Alt+⏎" => queue
                .as_ref()
                .is_some_and(|queue| queue.unavailable.is_none()),
            _ => true,
        });
    }
    let mention = mention::menu(cx);
    let menus = cx.ui.picker.open.is_some() || slash_typed(cx) || mention.is_some();
    Some(SessionComposer {
        shell,
        history: prompt_history::keys(cx, menus),
        mention,
        title: ComposerTitle {
            lead: "Message",
            to,
            hue,
            last: last(cx),
        },
        activity,
        draft: cx.ui.draft.clone(),
        mode,
        model,
        effort,
        receiver: receiver(cx),
        attachments,
        keys,
        send,
        queue,
        stop,
    })
}

#[cfg(test)]
mod tests {
    use corral_protocol::session_host::SessionActionRequest;
    use corral_protocol::session_state::{Capability, SessionState};

    use super::*;
    use crate::model::Id;
    use crate::model::effect::Effect;
    use crate::model::session::State;
    use crate::model::session::transcript::LiveSession;

    /// While Pi compacted, the composer read `Working · working` and Enter or Send tried to start
    /// or steer a turn, which the host refused, so the owner had to retry by hand. While the host
    /// reports compaction, with a turn open or not, every form shows `Compacting` and offers Queue
    /// as its one submit (follow-up), never Steer; once compaction ends Send, Steer and Queue are
    /// as before.
    #[test]
    fn a_message_typed_while_compacting_queues_for_after_it() {
        use corral_protocol::session_state::Activity;

        use crate::model::Form;
        use crate::model::effect::{Conn, Env};
        use crate::model::session::{Facts, Ui};

        let id = Id::from("B-1");
        let facts = Facts {
            role: SessionRole::Build,
            task: None,
        };
        let ui = Ui::default();
        let composed = |open: bool, phase: Option<&str>, form: Form| {
            let mut feed = Feed {
                link: Link::Up,
                ..Feed::default()
            };
            let mut live = LiveSession::default();
            live.replace_state(Some(Box::new(SessionState {
                open,
                activity: phase.map(|phase| Activity {
                    phase: phase.into(),
                    since: "2026-01-01T00:00:00Z".into(),
                    retry_at: None,
                }),
                can: ["send", "steer", "follow_up", "queue"]
                    .into_iter()
                    .map(|id| Capability {
                        id: id.into(),
                        unavailable: None,
                    })
                    .collect(),
                ..SessionState::default()
            })));
            feed.live.insert(id.clone(), live);
            let env = Env {
                conn: Conn::Healthy,
                form,
            };
            composer(&Cx::new(&feed, &ui, &id, env, &facts)).expect("a running build composes")
        };
        for form in [Form::Desktop, Form::Terminal, Form::Phone] {
            for open in [false, true] {
                let shown = composed(open, Some("compacting"), form);
                assert_eq!(
                    (shown.send.id, shown.send.policy),
                    ("btn-queue", SendPolicy::FollowUp),
                    "{form:?}, turn open: {open}"
                );
                assert!(shown.send.unavailable.is_none());
                assert!(shown.queue.is_none(), "no second submit while compacting");
                let activity = shown.activity.expect("compaction is shown");
                assert_eq!(activity.phase, "Compacting");
            }
        }
        let idle = composed(false, None, Form::Desktop);
        assert_eq!(idle.send.policy, SendPolicy::Steer);
        let working = composed(true, Some("running bash"), Form::Desktop);
        assert_eq!(
            (working.send.id, working.send.policy),
            ("btn-steer", SendPolicy::Steer)
        );
        assert_eq!(
            working.queue.map(|queue| queue.policy),
            Some(SendPolicy::FollowUp)
        );
    }

    /// `!!ls` went to the agent as a message, so a command the owner meant to keep out of the
    /// agent's context was put in it; and a `!command` ran on a host that never declared
    /// `shell`, clearing the draft.
    #[test]
    fn double_bang_runs_the_shell_command_kept_out_of_context() {
        let id = Id::from("B-1");
        let shell = |state: &mut State, feed: &Feed| {
            state.act(
                Action::Draft {
                    session: id.clone(),
                    text: "!!ls -la".into(),
                },
                feed,
            );
            state.act(
                Action::Shell {
                    session: id.clone(),
                    text: "!!ls -la".into(),
                },
                feed,
            )
        };
        let mut state = State::default();
        assert!(shell(&mut state, &Feed::default()).is_empty());
        assert_eq!(state.ui(id.as_str()).draft, "!!ls -la");

        let mut feed = Feed::default();
        let mut live = LiveSession::default();
        live.replace_state(Some(Box::new(SessionState {
            can: vec![Capability {
                id: "shell".into(),
                unavailable: None,
            }],
            ..SessionState::default()
        })));
        feed.live.insert(id.clone(), live);
        let effects = shell(&mut state, &feed);
        let sent: Vec<&SessionAction> = effects
            .iter()
            .filter_map(|effect| match effect {
                Effect::SessionAction {
                    request: SessionActionRequest { action, .. },
                    ..
                } => Some(action),
                _ => None,
            })
            .collect();
        assert_eq!(
            sent,
            [&SessionAction::Shell {
                command: "ls -la".into(),
                exclude_from_context: true,
            }]
        );
        assert!(
            !effects
                .iter()
                .any(|effect| matches!(effect, Effect::SessionSend { .. }))
        );
    }
}
