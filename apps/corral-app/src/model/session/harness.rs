//! An ACP agent's own commands: the catalog its host advertises (`DetailRef::SessionCommands`,
//! source Host) while this connection negotiated `acp.workbench.v1`. The `/` menu lists each as
//! a Harness command, apart from Corral's actions, and choosing one sends `/<name> <args>` as an
//! ordinary acknowledged message the agent reads as its command: never another request, never a
//! shell. The catalog grants nothing. Corral's own names (`KEPT`, `/corral-*`) keep their meaning
//! and are never offered from it; the history-changing `UNOFFERED` names are never a one-press
//! row (typed out, they go as text, as any `/text` does). At dispatch the session's generation,
//! the catalog's freshness and the idle send are checked again; a stale or refused command
//! keeps the draft and says why.

use corral_protocol::app::ACP_WORKBENCH_V1;
use corral_protocol::detail::{
    CommandSource, DetailBody, DetailRef, SessionCommands, SlashCommand,
};
use corral_protocol::session_state::SendPolicy;

use crate::model::Id;
use crate::model::agents::is_acp;
use crate::model::daemon::Feed;
use crate::model::effect::Effect;
use crate::model::hue::Hue;

use super::{Action, ReadState, State};

/// Names whose meaning is Corral's on every session; the agent's catalog never claims them.
const KEPT: &[&str] = &[
    "finish",
    "plan",
    "board",
    "questions",
    "rewind",
    "login",
    "settings",
    "model",
    "thinking",
];

/// Commands that rewrite or discard the conversation: never offered as a one-press row.
const UNOFFERED: &[&str] = &["undo", "redo", "fork", "clear"];

/// How the `/` menu names the two kinds of rows on an ACP session with the agent's catalog.
pub const HARNESS: &str = "Harness command";
pub const CORRAL: &str = "Corral action";

/// A harness command as chosen in the `/` menu, checked again when it runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HarnessSend {
    pub session: Id,
    /// The command's name as advertised, without the `/`.
    pub name: String,
    /// What goes out: `/<name>` and the typed argument text.
    pub text: String,
    /// The live session's generation the menu was drawn from.
    pub generation: Option<u32>,
}

/// Whether `name` (without the `/`) can never come from the agent's catalog as a menu row.
pub fn withheld(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    KEPT.contains(&name.as_str())
        || UNOFFERED.contains(&name.as_str())
        || name.starts_with("corral-")
}

/// Whether the agent's catalog applies to `session`: an ACP session on a connection that
/// negotiated the workbench. Anywhere else the `/` menu stays as it was.
pub fn applies(feed: &Feed, session: &str) -> bool {
    feed.capable(ACP_WORKBENCH_V1) && is_acp(feed, session)
}

fn target(session: &str) -> DetailRef {
    DetailRef::SessionCommands {
        id: session.to_owned(),
    }
}

/// The agent's served catalog and where its read stands.
pub fn catalog<'f>(feed: &'f Feed, session: &str) -> (Option<&'f SessionCommands>, ReadState) {
    let cache = feed.detail(&target(session));
    let served = match cache.and_then(|cache| cache.body()) {
        Some(DetailBody::SessionCommands(commands)) => Some(commands),
        _ => None,
    };
    (served, ReadState::of(cache, feed))
}

/// The commands the menu may offer: the host's own, none withheld, first of each name.
pub fn offered(commands: &SessionCommands) -> impl Iterator<Item = &SlashCommand> {
    commands
        .commands
        .iter()
        .enumerate()
        .filter_map(|(at, command)| {
            let first = !commands.commands[..at]
                .iter()
                .any(|earlier| earlier.name == command.name);
            (first
                && command.source == CommandSource::Host
                && !command.name.trim().is_empty()
                && !withheld(&command.name))
            .then_some(command)
        })
}

/// Whether the typed `text` is a command the agent's current catalog advertises, so it goes to
/// the agent as typed rather than to Corral's reading of the same name.
pub fn advertised(feed: &Feed, session: &str, text: &str) -> bool {
    let Some(name) = text
        .trim_start()
        .strip_prefix('/')
        .and_then(|rest| rest.split_whitespace().next())
    else {
        return false;
    };
    if !applies(feed, session) {
        return false;
    }
    match catalog(feed, session) {
        (Some(commands), ReadState::Read { .. }) => {
            offered(commands).any(|command| command.name == name)
        }
        _ => false,
    }
}

/// Why the harness command `name` cannot be sent to `session` now, by the same checks the menu
/// draws and the dispatch repeats. `to` is the composer's receiver.
pub fn refusal(feed: &Feed, session: &str, name: &str, to: Option<&str>) -> Option<String> {
    if !applies(feed, session) {
        return Some("this connection does not carry the agent's commands".into());
    }
    match catalog(feed, session) {
        (Some(commands), ReadState::Read { .. }) => {
            if !offered(commands).any(|command| command.name == name) {
                return Some(format!("the agent no longer offers /{name}"));
            }
        }
        (Some(_), _) => {
            return Some("the agent's command list is being refreshed; choose again".into());
        }
        (None, _) => return Some("the agent's commands are not read yet".into()),
    }
    if to.is_some() {
        return Some("harness commands go to the main ACP session".into());
    }
    let open = feed
        .live
        .get(session)
        .and_then(|live| live.state.as_ref())
        .is_some_and(|state| state.open);
    if open {
        return Some("harness commands run between turns; wait for this turn to end".into());
    }
    super::actions::acp_send_unavailable(feed, session, SendPolicy::Steer, None, false)
}

/// Runs a chosen harness command: checked again against the live session, then the ordinary
/// send of its text, which clears the draft only once it goes. A refused or stale one keeps the
/// draft and says why.
pub fn dispatch(state: &mut State, send: HarnessSend, feed: &Feed) -> Vec<Effect> {
    let HarnessSend {
        session,
        name,
        text,
        generation,
    } = send;
    let live = feed
        .live
        .get(session.as_str())
        .and_then(|live| live.generation);
    let to = state.ui(session.as_str()).to.clone();
    let why = if live != generation {
        Some("the session changed since the menu was drawn; choose again".into())
    } else {
        refusal(feed, session.as_str(), &name, to.as_deref())
    };
    if let Some(why) = why {
        state.ui_mut(&session).notices.push(
            Hue::Held,
            format!("/{name} not sent: {why}"),
            feed.now,
        );
        return Vec::new();
    }
    state.act(
        Action::Send {
            session,
            text,
            policy: SendPolicy::Steer,
            attachments: Vec::new(),
            restore: None,
        },
        feed,
    )
}
