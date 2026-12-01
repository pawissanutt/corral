//! One bounded exchange with the host of a resolved session.
use std::{
    fmt, io,
    os::unix::net::UnixStream,
    path::Path,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, ensure};
use corral_engine::{
    refuse,
    runner::pi::{Client, PiRefusal},
};
use corral_protocol::{
    acp::{AcpSessionSettings, SessionAcpOption},
    app::SESSION_PART_MAX,
    session_host::*,
};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::Map;

use super::{Session, acp, no_pi_host, resolve, resolve_for};
use crate::{state::Shared, views::json_len};

const OLDER_HOST_HINT: &str =
    "this session's host is older than the app; stop it and resume it on the current corral-pi";

pub(crate) enum HostCall {
    Read,
    Cards,
    CardAnswer(acp::CardAnswerKind),
    Act,
}

pub(crate) fn workbench_read(command: &str) -> bool {
    acp::workbench_part(command) || command == "change_file"
}

fn acp_access<'a>(command: &'a str, kind: &HostCall) -> Result<Option<acp::HostAccess<'a>>> {
    use acp::HostAccess;
    Ok(match (command, kind) {
        ("cards", HostCall::Cards) => Some(HostAccess::Cards),
        ("card_answer", HostCall::CardAnswer(kind)) => Some(HostAccess::CardAnswer(*kind)),
        ("acp_option", HostCall::Act) => Some(HostAccess::Option),
        ("cancel" | "queue_withdraw" | "shutdown", HostCall::Act) => None,
        (_, HostCall::Read) if workbench_read(command) => Some(HostAccess::Read(command)),
        _ => return Err(refuse(acp::unsupported(command), vec![])),
    })
}

pub(crate) fn host_call<R: DeserializeOwned + Serialize>(
    shared: &Shared,
    id: &str,
    command: &str,
    args: impl Serialize,
    kind: HostCall,
) -> Result<R> {
    host_call_on(&resolve(shared, id)?, command, args, kind)
}

pub(crate) fn host_call_on<R: DeserializeOwned + Serialize>(
    session: &Session,
    command: &str,
    args: impl Serialize,
    kind: HostCall,
) -> Result<R> {
    let access = if session.acp.is_some() {
        acp_access(command, &kind)?
    } else {
        None
    };
    let acp_control = matches!(command, "cards" | "card_answer" | "acp_option");
    let (socket, _) = session.host_endpoint()?;
    let deadline = Instant::now()
        + match kind {
            HostCall::Read | HostCall::Cards => Duration::from_secs(2),
            HostCall::Act if command == "acp_option" => Duration::from_secs(33),
            HostCall::Act | HostCall::CardAnswer(_) => Duration::from_secs(10),
        };
    let connection = match (&session.acp, access) {
        (Some(retained), Some(access)) => retained.connect_for(socket, deadline, access),
        _ => session.connect_host(deadline),
    };
    let stream = match connection {
        Err(error) if missing_host(&error) && session.acp.is_none() => return Err(no_pi_host()),
        Err(error) if session.acp.is_some() && crate::builds::disconnected(&error) => {
            return Err(refuse(acp::HOST_UNAVAILABLE, vec![]));
        }
        Err(error)
            if session.acp.is_some() && acp_control && !error.is::<corral_types::Refusal>() =>
        {
            return Err(AcpControlError::Unconfirmed.into());
        }
        result => {
            result.with_context(|| format!("connect to session socket {}", socket.display()))?
        }
    };
    if session.acp.is_some() {
        let reply = Client::request_on(stream, command, args, deadline).map_err(|error| {
            if acp_control {
                acp_control_error(error)
            } else if let Some(refusal) = error.downcast_ref::<PiRefusal>() {
                refuse(&refusal.reason, vec![])
            } else {
                error
            }
        })?;
        ensure!(json_len(&reply)? <= SESSION_PART_MAX, PartTooLarge);
        return Ok(reply);
    }
    exchange(stream, command, args, deadline)
}

fn missing_host(error: &anyhow::Error) -> bool {
    use rustix::io::Errno;

    matches!(
        error.downcast_ref::<Errno>(),
        Some(&Errno::NOENT | &Errno::CONNREFUSED)
    ) || error.downcast_ref::<io::Error>().is_some_and(|error| {
        matches!(
            error.kind(),
            io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused
        )
    })
}

fn exchange<R: DeserializeOwned + Serialize>(
    stream: UnixStream,
    command: &str,
    args: impl Serialize,
    deadline: Instant,
) -> Result<R> {
    let reply = Client::request_on(stream, command, args, deadline)
        .map_err(|error| host_error(command, error))?;
    ensure!(
        json_len(&reply).context("sizing typed Pi reply")? <= SESSION_PART_MAX,
        PartTooLarge
    );
    Ok(reply)
}

#[derive(Serialize)]
#[serde(untagged)]
enum ActArgs<'a> {
    QueueKey {
        key: String,
    },
    QueueMove {
        key: String,
        delta: i8,
    },
    Model {
        model: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        effort: Option<String>,
    },
    Card {
        card: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        expected_model: Option<String>,
        answers: Vec<CardAnswer>,
        dismiss: bool,
        device: &'a str,
    },
    Child {
        child: String,
        #[serde(flatten)]
        action: ChildAction,
    },
    Job {
        job: String,
        action: JobAction,
    },
    Compact {
        #[serde(skip_serializing_if = "Option::is_none")]
        instructions: Option<String>,
    },
    Shell {
        command: String,
        exclude_from_context: bool,
    },
    ModelFavorite {
        model: String,
        favorite: bool,
    },
    PlanMode {
        enabled: bool,
    },
    Goal {
        command: String,
    },
}

pub(crate) fn queue_withdraw(shared: &Shared, request: SessionQueueKey) -> Result<QueueWithdrawn> {
    let SessionQueueKey { id, key } = request;
    host_call(
        shared,
        &id,
        "queue_withdraw",
        ActArgs::QueueKey { key },
        HostCall::Act,
    )
}

pub(crate) fn queue_move(shared: &Shared, request: SessionQueueMove) -> Result<QueueMoved> {
    let SessionQueueMove { id, key, delta } = request;
    host_call(
        shared,
        &id,
        "queue_move",
        ActArgs::QueueMove { key, delta },
        HostCall::Act,
    )
}

pub(crate) fn model(shared: &Shared, request: SessionModel) -> Result<SessionModelSet> {
    let SessionModel { id, model, effort } = request;
    host_call(
        shared,
        &id,
        "set_model",
        ActArgs::Model { model, effort },
        HostCall::Act,
    )
}

pub(crate) fn card_answer(
    shared: &Shared,
    device: Option<&str>,
    workbench: bool,
    request: SessionCardAnswer,
) -> Result<SessionCardAnswered> {
    if request.card.starts_with(acp::QUESTION_PREFIX) {
        if !workbench {
            return Err(refuse(acp::WORKBENCH_REQUIRED, vec![]));
        }
        return answer_question(shared, device, request);
    }
    let SessionCardAnswer {
        id,
        card,
        expected_model,
        answers,
        dismiss,
    } = request;
    let exit = card.strip_prefix("exit-").is_some_and(acp::uuid);
    let session = resolve_for(shared, &id, exit)?;
    if let Some(retained) = &session.acp {
        let device = device.ok_or_else(|| {
            refuse(
                "An enrolled owner is required for ACP permission decisions",
                vec![],
            )
        })?;
        ensure!(
            expected_model.is_none()
                && !dismiss
                && matches!(answers.as_slice(), [answer]
            if answer.text.is_none() && matches!(answer.options.as_slice(), [choice]
                if matches!(choice.as_str(), "allow_once" | "deny"))),
            "invalid: give exactly one offered ACP permission choice"
        );
        if !retained.permission_card(&card) {
            return Err(AcpControlError::Stale.into());
        }
        // The host matches the exact held request and offered choice atomically. A
        // prior read (even of the full card) could not authorize this operation.
        let reply: SessionCardAnswered = host_call_on(
            &session,
            "card_answer",
            serde_json::json!({ "card": card, "answers": answers, "device": device }),
            HostCall::CardAnswer(acp::CardAnswerKind::Permission),
        )?;
        ensure!(
            matches!(reply.status.as_str(), "answered" | "missing" | "expired")
                && reply.approval_epoch.is_none()
                && reply.approval_host.is_none(),
            AcpControlError::Unconfirmed
        );
        // The ACP host matched this exact request and choice before answering `answered`.
        let confirmed = SessionCardAnswered {
            accepted: Some(reply.status == "answered"),
            ..reply.clone()
        };
        let _ = crate::inbox_cards::answered(shared, &session, &card, &answers, false, &confirmed);
        return Ok(reply);
    }
    // Never let a stale ACP card fall through to an unrelated Pi session with a
    // colliding session identifier.
    if card.starts_with(acp::PERMISSION_PREFIX) {
        return Err(AcpControlError::Stale.into());
    }
    let reply: SessionCardAnswered = host_call_on(
        &session,
        "card_answer",
        ActArgs::Card {
            card: card.clone(),
            expected_model,
            answers: answers.clone(),
            dismiss,
            device: device.unwrap_or("local"),
        },
        HostCall::Act,
    )?;
    // The host's confirmation is the answer; recording it afterwards cannot undo or repeat it.
    let _ = crate::inbox_cards::answered(shared, &session, &card, &answers, dismiss, &reply);
    Ok(reply)
}

fn answer_question(
    shared: &Shared,
    device: Option<&str>,
    request: SessionCardAnswer,
) -> Result<SessionCardAnswered> {
    let device =
        device.ok_or_else(|| refuse("An enrolled owner is required for ACP questions", vec![]))?;
    let session = resolve(shared, &request.id)?;
    if !session
        .acp
        .as_ref()
        .is_some_and(|retained| retained.question_card(&request.card))
    {
        return Err(AcpControlError::Stale.into());
    }
    ensure!(
        valid_question_answer(&request),
        "invalid: give one ACP question answer or dismiss it"
    );
    // The host checks the held question, including its offered option and expiry, atomically.
    let reply: SessionCardAnswered = host_call_on(
        &session,
        "card_answer",
        serde_json::json!({ "card": request.card, "answers": request.answers, "dismiss": request.dismiss, "device": device }),
        HostCall::CardAnswer(acp::CardAnswerKind::Question),
    )?;
    ensure!(
        matches!(
            reply.status.as_str(),
            "answered" | "dismissed" | "missing" | "expired"
        ) && reply.approval_epoch.is_none()
            && reply.approval_host.is_none(),
        AcpControlError::Unconfirmed
    );
    let confirmed = SessionCardAnswered {
        accepted: Some(reply.status == "answered"),
        ..reply.clone()
    };
    let _ = crate::inbox_cards::answered(
        shared,
        &session,
        &request.card,
        &request.answers,
        request.dismiss,
        &confirmed,
    );
    Ok(reply)
}

fn valid_question_answer(request: &SessionCardAnswer) -> bool {
    request.expected_model.is_none()
        && if request.dismiss {
            request.answers.is_empty()
        } else {
            matches!(request.answers.as_slice(), [answer] if match (answer.options.as_slice(), &answer.text) {
                ([], Some(text)) => !text.is_empty() && text.len() <= 1024,
                ([choice], None) => !choice.is_empty(),
                _ => false,
            })
        }
}

pub(crate) fn acp_option(
    shared: &Shared,
    device: &str,
    request: SessionAcpOption,
) -> Result<AcpSessionSettings> {
    let SessionAcpOption {
        id,
        config_id,
        value,
        expected_value,
    } = request;
    ensure!(
        [&config_id, &value, &expected_value]
            .into_iter()
            .all(|id| acp::option_id(id)),
        "invalid: invalid ACP option identifiers"
    );
    let session = resolve(shared, &id)?;
    if session.acp.is_none() {
        return Err(refuse("The session is not hosted by ACP", vec![]));
    }
    let settings: AcpSessionSettings = host_call_on(
        &session,
        "acp_option",
        serde_json::json!({ "config_id": config_id, "value": value, "expected_value": expected_value, "device": device }),
        HostCall::Act,
    )?;
    ensure!(
        acp::valid_settings(&settings)
            && settings
                .options
                .iter()
                .any(|option| option.id == config_id && option.current_value == value),
        AcpControlError::Unconfirmed
    );
    Ok(settings)
}

#[derive(Debug)]
pub(crate) enum AcpControlError {
    Stale,
    Busy,
    Unconfirmed,
}

impl fmt::Display for AcpControlError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Stale => "ACP session controls changed; refresh before trying again",
            Self::Busy => "Wait until the ACP session is idle before changing an option",
            Self::Unconfirmed => {
                "The ACP host could not confirm this action; refresh session state"
            }
        })
    }
}
impl std::error::Error for AcpControlError {}

fn acp_control_error(error: anyhow::Error) -> anyhow::Error {
    let Some(refusal) = error.downcast_ref::<PiRefusal>() else {
        return AcpControlError::Unconfirmed.into();
    };
    // Do not expose arbitrary upstream transport/server text, do not infer success.
    let code = if refusal.code == "refused" {
        refusal.reason.as_str()
    } else {
        refusal.code.as_str()
    };
    match code {
        "option_busy" => AcpControlError::Busy.into(),
        "option_stale" => AcpControlError::Stale.into(),
        "option_not_advertised" => refuse(
            "That option value is not advertised by the ACP session",
            vec![],
        ),
        "option_invalid" | "invalid_params" | "invalid_card_answer" => {
            refuse("Invalid or unavailable ACP action", vec![])
        }
        "unknown_command" | "unavailable" => {
            refuse("This ACP host does not support that control", vec![])
        }
        "agent_rejected" => refuse("The ACP agent rejected the option change", vec![]),
        "option_timeout" => refuse(
            "The ACP agent did not confirm the option change in time; refresh session state",
            vec![],
        ),
        "option_audit_failed" => refuse(
            "Could not record the option change; inspect session state",
            vec![],
        ),
        _ => AcpControlError::Unconfirmed.into(),
    }
}

pub(crate) fn child(shared: &Shared, request: SessionChildAct) -> Result<SessionActed> {
    let SessionChildAct { id, child, action } = request;
    ensure!(
        action != ChildAction::Other,
        "invalid: unknown child action"
    );
    host_call(
        shared,
        &id,
        "child_act",
        ActArgs::Child { child, action },
        HostCall::Act,
    )
}

pub(crate) fn job(shared: &Shared, request: SessionJobAct) -> Result<SessionJobActed> {
    let SessionJobAct { id, job, action } = request;
    ensure!(action != JobAction::Other, "invalid: unknown job action");
    host_call(
        shared,
        &id,
        "job_act",
        ActArgs::Job { job, action },
        HostCall::Act,
    )
}

pub(crate) fn action(shared: &Shared, request: SessionActionRequest) -> Result<SessionActionDone> {
    let SessionActionRequest { id, action } = request;
    let (command, args) = match action {
        SessionAction::ExitOpen => {
            let session = resolve_for(shared, &id, true)?;
            return host_call_on(&session, "exit_open", Map::new(), HostCall::Act);
        }
        SessionAction::BoardRefresh => ("board_refresh", None),
        SessionAction::Compact { instructions } => {
            ("compact", Some(ActArgs::Compact { instructions }))
        }
        SessionAction::Export => ("export", None),
        SessionAction::Shell {
            command,
            exclude_from_context,
        } => (
            "owner_bash",
            Some(ActArgs::Shell {
                command,
                exclude_from_context,
            }),
        ),
        SessionAction::ModelFavorite { model, favorite } => (
            "model_favorite",
            Some(ActArgs::ModelFavorite { model, favorite }),
        ),
        SessionAction::PlanMode { enabled } => ("plan_mode", Some(ActArgs::PlanMode { enabled })),
        SessionAction::PlanStatus { card } => return plan_status(shared, &id, &card),
        SessionAction::Goal { command } => ("goal", Some(ActArgs::Goal { command })),
        SessionAction::Other => anyhow::bail!("invalid: unknown session action"),
    };
    match args {
        Some(args) => host_call(shared, &id, command, args, HostCall::Act),
        None => host_call(shared, &id, command, Map::new(), HostCall::Act),
    }
}

pub(crate) fn plan_status(shared: &Shared, id: &str, card: &str) -> Result<SessionActionDone> {
    ensure!(valid_plan_card(card), "invalid: invalid plan review card");
    let reply = host_call(
        shared,
        id,
        "plan_status",
        serde_json::json!({ "card": card }),
        HostCall::Read,
    )?;
    check_plan_status_reply(card, reply)
}

fn valid_plan_card(card: &str) -> bool {
    (1..=160).contains(&card.len())
        && card
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"._:-".contains(&byte))
}

fn check_plan_status_reply(card: &str, reply: SessionActionDone) -> Result<SessionActionDone> {
    let status = reply
        .plan_status
        .as_ref()
        .context("the session host did not return plan status")?;
    ensure!(
        status.card == card,
        "the session host returned status for a different plan review card"
    );
    Ok(reply)
}

fn host_error(command: &str, error: anyhow::Error) -> anyhow::Error {
    match error.downcast::<PiRefusal>() {
        Ok(error) if error.code == "unknown_command" => refuse(OLDER_HOST_HINT, vec![]),
        Ok(error)
            if matches!(
                (command, error.code.as_str()),
                ("board_plan_task", "stale_page" | "board_plan_task_missing")
                    | ("board_plan_card", "stale_page" | "board_plan_card_missing")
                    | ("plan_mode_doc", "stale_page" | "plan_mode_doc_missing")
            ) =>
        {
            error.into()
        }
        Ok(error) => refuse(error.reason, vec![]),
        Err(error) => error,
    }
}

#[derive(Debug)]
pub(crate) struct PartTooLarge;

impl fmt::Display for PartTooLarge {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("session part exceeds its byte bound")
    }
}

impl std::error::Error for PartTooLarge {}

pub(crate) fn connect(socket: &Path, deadline: Instant) -> Result<UnixStream> {
    use rustix::io::Errno;
    use rustix::net::{self, AddressFamily, SocketAddrUnix, SocketType};

    // A blocking connect can wait indefinitely when the listen queue is full.
    #[cfg(any(target_os = "linux", target_os = "android"))]
    let stream = net::socket_with(
        AddressFamily::UNIX,
        SocketType::STREAM,
        net::SocketFlags::CLOEXEC | net::SocketFlags::NONBLOCK,
        None,
    )?;
    #[cfg(not(any(target_os = "linux", target_os = "android")))]
    let stream = {
        let fd = net::socket(AddressFamily::UNIX, SocketType::STREAM, None)?;
        rustix::io::fcntl_setfd(&fd, rustix::io::FdFlags::CLOEXEC)?;
        fd
    };
    let stream = UnixStream::from(stream);
    #[cfg(not(any(target_os = "linux", target_os = "android")))]
    stream.set_nonblocking(true)?;
    let address = SocketAddrUnix::new(socket)?;
    match net::connect(&stream, &address) {
        Ok(()) => {}
        Err(Errno::INPROGRESS) => {
            use rustix::event::{PollFd, PollFlags, Timespec, poll};
            let remaining = deadline.saturating_duration_since(Instant::now());
            let mut fds = [PollFd::new(&stream, PollFlags::OUT)];
            let timeout = Timespec {
                tv_sec: remaining
                    .as_secs()
                    .try_into()
                    .context("Pi connect timeout overflow")?,
                tv_nsec: remaining.subsec_nanos().into(),
            };
            ensure!(
                poll(&mut fds, Some(&timeout))? != 0,
                "Pi connect deadline elapsed"
            );
            if let Some(error) = stream.take_error()? {
                return Err(error.into());
            }
        }
        Err(error) => return Err(error.into()),
    }
    stream.set_nonblocking(false)?;
    Ok(stream)
}

#[cfg(test)]
#[path = "forward_acp_tests.rs"]
mod acp_tests;

#[cfg(test)]
mod tests {
    use std::io::{BufRead, BufReader, Write};

    use super::*;
    use corral_protocol::detail::JobOutputPage;
    use corral_types::Refusal;
    use serde_json::{Value, json};

    fn exchange_with_reply<R: DeserializeOwned + Serialize>(
        command: &str,
        reply: Value,
    ) -> Result<R> {
        let (client, server) = UnixStream::pair().unwrap();
        std::thread::scope(|scope| {
            scope.spawn(move || {
                let mut server = BufReader::new(server);
                let mut line = String::new();
                server.read_line(&mut line).unwrap();
                let request: Value = serde_json::from_str(&line).unwrap();
                assert_eq!(request["command"], command);
                let mut reply = reply;
                reply["id"] = request["id"].clone();
                reply["version"] = json!(2);
                let stream = server.get_mut();
                serde_json::to_writer(&mut *stream, &reply).unwrap();
                stream.write_all(b"\n").unwrap();
            });
            exchange(
                client,
                command,
                Map::new(),
                Instant::now() + Duration::from_secs(2),
            )
        })
    }

    #[test]
    fn an_older_host_is_refused_with_a_restart_hint() {
        for command in ["compact", "plan_status"] {
            let error = exchange_with_reply::<SessionActionDone>(
                command,
                json!({ "ok": false, "error": { "code": "unknown_command", "reason": "unsupported" } }),
            )
            .unwrap_err();
            assert_eq!(error.downcast::<Refusal>().unwrap().reason, OLDER_HOST_HINT);
        }
    }

    #[test]
    fn plan_status_card_is_bounded_and_reply_must_echo_it() {
        assert!(valid_plan_card("plan-1-aB_0.x:y"));
        assert!(valid_plan_card(&"x".repeat(160)));
        for card in ["", "card\n", "card/1", "🦀", &"x".repeat(161)] {
            assert!(!valid_plan_card(card));
        }
        let reply = exchange_with_reply::<SessionActionDone>(
            "plan_status",
            json!({ "ok": true, "result": {"plan_status": {
                "card": "card-1", "host": "host-1", "epoch": "0", "pending": false,
                "failures": [], "open": false
            }} }),
        )
        .unwrap();
        assert!(check_plan_status_reply("card-2", reply.clone()).is_err());
        assert_eq!(
            check_plan_status_reply("card-1", reply)
                .unwrap()
                .plan_status
                .unwrap()
                .host,
            "host-1"
        );
        let missing = exchange_with_reply::<SessionActionDone>(
            "plan_status",
            json!({ "ok": true, "result": {} }),
        )
        .unwrap();
        assert!(check_plan_status_reply("card-1", missing).is_err());
    }

    #[test]
    fn a_part_over_the_bound_is_refused_not_truncated() {
        let mut reply = JobOutputPage {
            text: String::new(),
            offset: 0,
            bytes: SESSION_PART_MAX as u64,
            live: false,
        };
        let len = SESSION_PART_MAX - json_len(&reply).unwrap();
        reply.text = "x".repeat(len);
        let response = |reply: &JobOutputPage| {
            let mut result = serde_json::to_value(reply).unwrap();
            // The typed bound is measured after dropping unknown fields.
            result["future_field"] = json!(true);
            json!({ "ok": true, "result": result })
        };
        let exact = exchange_with_reply::<JobOutputPage>("job_output", response(&reply)).unwrap();
        assert_eq!(exact, reply);
        reply.text.push('x');
        let error =
            exchange_with_reply::<JobOutputPage>("job_output", response(&reply)).unwrap_err();
        assert!(error.is::<PartTooLarge>());
    }
}
