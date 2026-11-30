//! ACP host identity and retained data. A v2 socket is transport, not writer release.
use std::{
    collections::HashSet,
    fs::Metadata,
    io::{Read, Seek, SeekFrom},
    os::unix::{fs::MetadataExt, net::UnixStream},
    path::{Path, PathBuf},
    time::Instant,
};

use anyhow::{Context, Result, ensure};
use corral_engine::{
    Run, refuse,
    runner::{acp::verified_worker_connection, pi::Client},
};
use corral_protocol::{
    acp::{AcpPermissionReceipt, AcpSessionSettings},
    detail::CardKind,
    session_state::{Capability, HostNotice, SessionMode, SessionState, UsageBrief},
};
use corral_types::SessionRef;
use serde::Deserialize;
use serde_json::json;

use super::{forward, open_session_file, valid_input_id};

#[cfg(test)]
#[path = "acp_tests.rs"]
mod tests;

#[path = "acp_images.rs"]
mod images;
pub(crate) use images::{FRAME_REFUSED, attachments_allowed, submit};

pub(crate) const RECORD: &str = "acp-host.json";
pub(crate) const TRANSCRIPT: &str = "acp-transcript.jsonl";
const RECORD_BYTES: u64 = 64 * 1024;
pub(crate) const PERMISSION_PREFIX: &str = "acp-permission:";
pub(crate) const QUESTION_PREFIX: &str = "acp-question:";
pub(crate) const WORKBENCH_REQUIRED: &str = "acp.workbench.v1 required";
const WORKBENCH_CAPS: [&str; 5] = [
    "commands",
    "plan",
    "changes",
    "questions",
    "text_attachments",
];

pub(crate) fn workbench_part(part: &str) -> bool {
    matches!(part, "commands" | "plan" | "changes")
}

pub(crate) fn strip_workbench(state: &mut SessionState) {
    state.acp_observation = None;
    state
        .cards
        .retain(|card| !card.id.starts_with(QUESTION_PREFIX));
    state
        .can
        .retain(|cap| !WORKBENCH_CAPS.contains(&cap.id.as_str()));
}

#[derive(Clone, Copy)]
pub(crate) enum CardAnswerKind {
    Permission,
    Question,
}

pub(crate) enum HostAccess<'a> {
    Read(&'a str),
    Cards,
    CardAnswer(CardAnswerKind),
    Option,
}

#[derive(Deserialize, Default)]
#[serde(default)]
pub(crate) struct HostCapabilities {
    cards: bool,
    acp_option: bool,
    commands: bool,
    plan: bool,
    changes: bool,
    questions: bool,
    text_attachment: bool,
}

impl HostCapabilities {
    fn allows(&self, access: HostAccess<'_>) -> bool {
        match access {
            HostAccess::Read("commands") => self.commands,
            HostAccess::Read("plan") => self.plan,
            HostAccess::Read("changes" | "change_file") => self.changes,
            HostAccess::Read(_) => false,
            HostAccess::Cards => self.cards || self.questions,
            HostAccess::CardAnswer(CardAnswerKind::Permission) => self.cards,
            HostAccess::CardAnswer(CardAnswerKind::Question) => self.questions,
            HostAccess::Option => self.acp_option,
        }
    }

    fn workbench_cap(&self, id: &str) -> bool {
        match id {
            "commands" => self.commands,
            "plan" => self.plan,
            "changes" => self.changes,
            "questions" => self.questions,
            "text_attachments" => self.text_attachment,
            _ => false,
        }
    }
}
const TRANSCRIPT_BYTES: u64 = 16 * 1024 * 1024;
pub(crate) const RESUME_UNSAFE: &str =
    "ACP resume is unavailable: session restoration and checkout writer release cannot be verified";
pub(crate) const HOST_UNAVAILABLE: &str = "ACP host unavailable; retained history only";
const INITIAL_UNCONFIRMED: &str =
    "ACP worker's initial input is not confirmed; owner follow-up is unavailable";
pub(crate) const STOP_UNCERTAIN: &str =
    "ACP shutdown is unconfirmed; checkout writer release has not been established";

#[derive(Deserialize)]
struct Hello {
    protocol: u32,
    harness: String,
    session_id: String,
    role: String,
    profile: String,
    pid: u32,
    instance_id: String,
    cwd: Option<PathBuf>,
    generation: Option<String>,
    task: Option<String>,
    run: Option<String>,
    initial_admitted: Option<bool>,
    #[serde(default)]
    capabilities: HostCapabilities,
}

#[derive(Deserialize)]
struct Record {
    version: u32,
    harness: String,
    session_id: String,
    role: String,
    profile: String,
    pid: u32,
    instance_id: String,
    generation: String,
    cwd: PathBuf,
    socket: PathBuf,
    status: Status,
    binding: Option<Binding>,
    active_input: Option<String>,
    last_input: Option<Receipt>,
    settings: Option<AcpSessionSettings>,
}

#[derive(Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Status {
    Starting,
    Ready,
    Stopping,
    Stopped,
    Lost,
}

#[derive(Deserialize)]
struct Binding {
    task: String,
    run: String,
}

#[derive(Deserialize)]
struct Receipt {
    cmd_id: String,
    status: String,
    turn: Option<u64>,
}

/// Invalid/missing identity withholds all controls without substituting a Pi host.
pub(crate) struct Retained {
    record: Option<Record>,
    bound: bool,
    worker_input_ready: bool,
    worker_run: Option<Run>,
    dir: PathBuf,
}

pub(crate) struct Expected<'a> {
    pub(crate) id: &'a str,
    pub(crate) role: &'a str,
    pub(crate) profile: Option<&'a str>,
    pub(crate) cwd: &'a Path,
    pub(crate) socket: Option<&'a Path>,
    pub(crate) pid: Option<u32>,
    pub(crate) instance_id: Option<&'a str>,
    pub(crate) binding: Option<(&'a str, &'a str)>,
}

impl Retained {
    pub(crate) fn read(dir: &Path, expected: Expected<'_>) -> Self {
        let record = read_record(dir).ok().filter(|record| {
            (expected.binding.is_none() || expected.role == "worker")
                && record.session_id == expected.id
                && record.role == expected.role
                && expected
                    .profile
                    .is_none_or(|profile| record.profile == profile)
                && record.cwd == expected.cwd
                && expected.socket.is_none_or(|socket| record.socket == socket)
                && expected.pid.is_none_or(|pid| record.pid == pid)
                && expected
                    .instance_id
                    .is_none_or(|id| record.instance_id == id)
                && record
                    .binding
                    .as_ref()
                    .map(|b| (b.task.as_str(), b.run.as_str()))
                    == expected.binding
        });
        Self {
            record,
            bound: expected.binding.is_some(),
            worker_input_ready: false,
            worker_run: None,
            dir: dir.to_owned(),
        }
    }

    pub(crate) fn with_worker_authority(mut self, run: Run, ready: bool) -> Self {
        self.worker_run = Some(run);
        self.worker_input_ready = ready;
        self
    }

    /// Build records store the private host identity beside the existing checkout facts.
    /// This is a reference even after host loss; no process signal may use this PID.
    pub(crate) fn placement(&self, dir: &Path) -> Option<SessionRef> {
        let record = self.record.as_ref()?;
        Some(SessionRef::Acp {
            dir: dir.to_owned(),
            socket: record.socket.clone(),
            inner: Box::new(SessionRef::Process {
                pid: record.pid,
                dir: dir.to_owned(),
            }),
        })
    }

    pub(crate) fn connect(&self, socket: &Path, deadline: Instant) -> Result<UnixStream> {
        Ok(self.verified(socket, deadline)?.0)
    }

    pub(crate) fn connect_for(
        &self,
        socket: &Path,
        deadline: Instant,
        access: HostAccess<'_>,
    ) -> Result<UnixStream> {
        let (stream, hello) = self.verified(socket, deadline)?;
        if !hello.capabilities.allows(access) {
            return Err(refuse(
                "This ACP host has not negotiated that control",
                vec![],
            ));
        }
        Ok(stream)
    }

    pub(crate) fn connect_live(
        &self,
        socket: &Path,
        deadline: Instant,
    ) -> Result<(UnixStream, bool, HostCapabilities)> {
        let (stream, hello) = self.verified(socket, deadline)?;
        Ok((
            stream,
            self.input_refusal(&hello).is_none(),
            hello.capabilities,
        ))
    }

    pub(crate) fn observe(&self, socket: &Path, deadline: Instant) -> Result<Option<String>> {
        let (_, hello) = self.verified(socket, deadline)?;
        Ok(self.input_refusal(&hello).map(str::to_owned))
    }

    fn input_refusal(&self, hello: &Hello) -> Option<&'static str> {
        (self.bound && !(self.worker_input_ready && hello.initial_admitted == Some(true)))
            .then_some(INITIAL_UNCONFIRMED)
    }

    fn verified(&self, socket: &Path, deadline: Instant) -> Result<(UnixStream, Hello)> {
        let record = self.record.as_ref().ok_or_else(|| {
            refuse(
                "ACP host identity could not be verified; retained history only",
                vec![],
            )
        })?;
        if record.status != Status::Ready || record.socket != socket {
            return Err(refuse(HOST_UNAVAILABLE, vec![]));
        }
        let stream = if self.bound {
            let run = self
                .worker_run
                .as_ref()
                .context("ACP worker has no committed run")?;
            // Share the engine's verifier for the private launch intent and exact worker binding.
            // The extra hello below reads daemon-specific capabilities on that same connection.
            verified_worker_connection(run, deadline.saturating_duration_since(Instant::now()))?.0
        } else {
            forward::connect(socket, deadline)?
        };
        // Use the same connection after hello: a socket path can be rebound between requests.
        let hello: Hello = Client::request_on(stream.try_clone()?, "hello", json!({}), deadline)?;
        if hello.protocol != 2
            || hello.harness != "acp"
            || hello.session_id != record.session_id
            || hello.role != record.role
            || hello.profile != record.profile
            || hello.pid != record.pid
            || hello.instance_id != record.instance_id
            || record.binding.as_ref().is_some_and(|binding| {
                hello.task.as_deref() != Some(binding.task.as_str())
                    || hello.run.as_deref() != Some(binding.run.as_str())
                    || hello.cwd.as_ref() != Some(&record.cwd)
                    || hello.generation.as_deref() != Some(record.generation.as_str())
                    || hello.initial_admitted.is_none()
            })
        {
            return Err(refuse(
                "ACP socket identity does not match its private session record",
                vec![],
            ));
        }
        Ok((stream, hello))
    }

    pub(crate) fn permission_card(&self, id: &str) -> bool {
        self.card_nonce(id, PERMISSION_PREFIX).is_some_and(uuid)
    }

    pub(crate) fn question_card(&self, id: &str) -> bool {
        self.card_nonce(id, QUESTION_PREFIX).is_some_and(|nonce| {
            uuid(nonce) && nonce.as_bytes()[14] == b'4' && b"89abAB".contains(&nonce.as_bytes()[19])
        })
    }

    fn card_nonce<'a>(&self, id: &'a str, prefix: &str) -> Option<&'a str> {
        let (generation, nonce) = id.strip_prefix(prefix)?.rsplit_once(':')?;
        (generation == self.record.as_ref()?.generation).then_some(nonce)
    }

    pub(crate) fn valid_question_detail(
        &self,
        card: &corral_protocol::detail::SessionCard,
    ) -> bool {
        let [question] = card.questions.as_slice() else {
            return false;
        };
        card.kind == CardKind::Question
            && self.question_card(&card.id)
            && card.permission.is_none()
            && !question.multi
            && !question.note_on_picks
            && question.initial.is_none()
            && (if question.free_text {
                question.options.is_empty()
            } else {
                let mut choices = HashSet::new();
                (1..=8).contains(&question.options.len())
                    && question.options.iter().all(|option| {
                        !option.id.is_empty()
                            && option.unavailable.is_none()
                            && option.needs_text.is_none()
                            && choices.insert(&option.id)
                    })
            })
    }

    pub(crate) fn instance(&self) -> Option<&str> {
        self.record
            .as_ref()
            .map(|record| record.instance_id.as_str())
    }

    pub(crate) fn stopped(&self) -> bool {
        self.record
            .as_ref()
            .is_some_and(|record| record.status == Status::Stopped)
    }

    pub(crate) fn confirmed_stop(&self, dir: &Path) -> bool {
        let Some(previous) = self.record.as_ref() else {
            return false;
        };
        read_record(dir).is_ok_and(|current| {
            current.session_id == previous.session_id
                && current.role == previous.role
                && current.profile == previous.profile
                && current.cwd == previous.cwd
                && current.socket == previous.socket
                && current.pid == previous.pid
                && current.instance_id == previous.instance_id
                && current.status == Status::Stopped
        })
    }

    pub(crate) fn transcript(dir: &Path) -> Option<PathBuf> {
        let path = dir.join(TRANSCRIPT);
        let file = open_session_file(dir, &path).ok()?;
        validate_transcript(&file.metadata().ok()?).ok()?;
        Some(path)
    }

    pub(crate) fn live_state(
        &self,
        mut state: SessionState,
        input_ready: bool,
        host: &HostCapabilities,
    ) -> SessionState {
        state.usage = unknown_usage();
        // This host does not provide Pi provider routing, boards or child/session jobs.
        state.model = None;
        state.pending_model = None;
        state.effort = None;
        state.effort_levels.clear();
        state.acp = state.acp.take().filter(valid_settings);
        state.acp_observation = state
            .acp_observation
            .take()
            .filter(|observation| observation.is_valid());
        state
            .acp_permission_receipts
            .retain(|receipt| self.valid_receipt(receipt));
        let skip = state.acp_permission_receipts.len().saturating_sub(8);
        state.acp_permission_receipts.drain(..skip);
        let available = |id: &str| {
            state
                .can
                .iter()
                .any(|cap| cap.id == id && cap.unavailable.is_none())
        };
        let cards_supported = host.cards && available("cards");
        let questions_supported = host.questions && available("questions");
        state.cards.retain(|card| match card.kind {
            CardKind::Permission => cards_supported && self.permission_card(&card.id),
            CardKind::Question => questions_supported && self.question_card(&card.id),
            _ => false,
        });
        for cap in &mut state.can {
            if !matches!(
                cap.id.as_str(),
                "send"
                    | "follow_up"
                    | "queue"
                    | "cancel"
                    | "stop"
                    | "cards"
                    | "acp_option"
                    | "attachments"
            ) && !host.workbench_cap(&cap.id)
            {
                cap.unavailable.get_or_insert_with(|| unsupported(&cap.id));
            }
            if matches!(cap.id.as_str(), "attachments" | "text_attachments")
                && (self.bound || self.worker_run.is_some())
            {
                cap.unavailable = Some("ACP task workers accept text only".into());
            }
            if cap.id == "acp_option"
                && state
                    .acp
                    .as_ref()
                    .is_none_or(|settings| settings.options.is_empty())
            {
                cap.unavailable
                    .get_or_insert_with(|| "No ACP option catalog is available".into());
            }
            if !input_ready && matches!(cap.id.as_str(), "send" | "follow_up" | "queue") {
                cap.unavailable
                    .get_or_insert_with(|| INITIAL_UNCONFIRMED.into());
            }
        }
        // Older hosts do not emit these entries; absence is not availability.
        for id in WORKBENCH_CAPS {
            if !state.can.iter().any(|cap| cap.id == id) {
                state.can.push(Capability {
                    id: id.into(),
                    unavailable: Some(unsupported(id)),
                });
            }
        }
        state
    }

    pub(crate) fn offline_state(&self) -> SessionState {
        let description = match self.record.as_ref() {
            Some(record) if record.active_input.is_some() => {
                if let Some(id) = record
                    .active_input
                    .as_deref()
                    .filter(|id| valid_input_id(id))
                {
                    format!(
                        "ACP turn interrupted; delivery unknown for input {id}. No input will be replayed."
                    )
                } else {
                    "ACP turn interrupted; delivery unknown. No input will be replayed.".into()
                }
            }
            Some(record) if record.status == Status::Stopped => {
                "ACP host stopped; retained history only".into()
            }
            _ => HOST_UNAVAILABLE.into(),
        };
        let last = self
            .record
            .as_ref()
            .and_then(|record| record.last_input.as_ref());
        let notice = last
            .filter(|r| r.status == "delivery_unknown" && valid_input_id(&r.cmd_id))
            .map(|r| HostNotice {
                id: "acp-delivery-unknown".into(),
                tone: "warning".into(),
                text: format!(
                    "Delivery unknown for ACP input {}; it will not be replayed.",
                    r.cmd_id
                ),
                until: None,
            });
        SessionState {
            mode: SessionMode::Headless,
            turn: last.and_then(|r| r.turn).unwrap_or(0),
            last_error: Some(description),
            usage: unknown_usage(),
            acp: self
                .record
                .as_ref()
                .and_then(|record| record.settings.as_ref())
                .filter(|settings| valid_settings(settings))
                .cloned(),
            acp_permission_receipts: self.retained_receipts().unwrap_or_default(),
            can: [
                "send",
                "follow_up",
                "queue",
                "cancel",
                "stop",
                "resume",
                "relaunch",
                "pause",
                "steer",
                "attachments",
                "rewind",
                "children",
                "child_control",
                "plan_mode",
                "compact",
                "usage",
                "model",
                "cards",
                "acp_option",
            ]
            .into_iter()
            .chain(WORKBENCH_CAPS)
            .map(|id| Capability {
                id: id.into(),
                unavailable: Some(match id {
                    "resume" | "relaunch" => RESUME_UNSAFE.into(),
                    "send" | "follow_up" | "queue" | "cancel" | "stop" => HOST_UNAVAILABLE.into(),
                    _ if WORKBENCH_CAPS.contains(&id) => HOST_UNAVAILABLE.into(),
                    _ => unsupported(id),
                }),
            })
            .collect(),
            notices: notice.into_iter().collect(),
            ..SessionState::default()
        }
    }

    fn valid_receipt(&self, receipt: &AcpPermissionReceipt) -> bool {
        self.permission_card(&receipt.card_id)
            && receipt.timestamp.len() <= 40
            && receipt.timestamp.parse::<jiff::Timestamp>().is_ok()
    }

    fn retained_receipts(&self) -> Result<Vec<AcpPermissionReceipt>> {
        #[derive(Deserialize)]
        struct Entry {
            #[serde(rename = "type")]
            kind: String,
            #[serde(rename = "acpPermissionReceipt")]
            receipt: AcpPermissionReceipt,
        }
        if self.record.is_none() {
            return Ok(Vec::new());
        }
        let path = self.dir.join(TRANSCRIPT);
        let mut file = open_session_file(&self.dir, &path)?;
        let metadata = file.metadata()?;
        validate_transcript(&metadata)?;
        let start = metadata.len().saturating_sub(128 * 1024);
        file.seek(SeekFrom::Start(start))?;
        let mut tail = Vec::new();
        file.take(metadata.len() - start).read_to_end(&mut tail)?;
        let mut lines = tail.split_inclusive(|byte| *byte == b'\n');
        if start > 0 {
            lines.next();
        }
        let mut receipts = lines
            .filter(|line| line.last() == Some(&b'\n'))
            .filter_map(|line| serde_json::from_slice::<Entry>(line).ok())
            .filter(|entry| entry.kind == "session_info" && self.valid_receipt(&entry.receipt))
            .map(|entry| entry.receipt)
            .collect::<Vec<_>>();
        receipts.drain(..receipts.len().saturating_sub(8));
        Ok(receipts)
    }
}

pub(crate) fn option_id(value: &str) -> bool {
    !value.is_empty() && value.len() <= 4096 && !value.chars().any(|c| {
        c.is_control() || matches!(c, '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
    })
}

pub(crate) fn valid_settings(settings: &AcpSessionSettings) -> bool {
    let mut options = HashSet::new();
    crate::views::json_len(settings).is_ok_and(|bytes| bytes <= 5 * 1024)
        && [
            &settings.requested.mode,
            &settings.requested.model,
            &settings.requested.effort,
        ]
        .into_iter()
        .flatten()
        .all(|id| option_id(id))
        && settings.options.iter().all(|option| {
            let mut values = HashSet::new();
            option_id(&option.id)
                && options.insert(&option.id)
                && option
                    .values
                    .iter()
                    .all(|value| option_id(&value.id) && values.insert(&value.id))
                && values.contains(&option.current_value)
        })
}

pub(crate) fn uuid(value: &str) -> bool {
    value.len() == 36
        && value.bytes().enumerate().all(|(i, byte)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                byte == b'-'
            } else {
                byte.is_ascii_hexdigit()
            }
        })
}

pub(crate) fn unsupported(command: &str) -> String {
    format!("{command} is not available on this ACP session")
}

fn unknown_usage() -> UsageBrief {
    UsageBrief {
        reported: Some(false),
        cost_partial: true,
        ..UsageBrief::default()
    }
}

fn private(meta: &Metadata) -> bool {
    meta.uid() == rustix::process::geteuid().as_raw() && meta.mode() & 0o777 == 0o600
}

pub(crate) fn validate_transcript(meta: &Metadata) -> Result<()> {
    ensure!(private(meta), "ACP transcript is not private");
    ensure!(
        meta.len() <= TRANSCRIPT_BYTES,
        "ACP transcript exceeds byte bound"
    );
    Ok(())
}

fn read_record(dir: &Path) -> Result<Record> {
    let file = open_session_file(dir, &dir.join(RECORD))?;
    let meta = file.metadata().context("inspect ACP session record")?;
    ensure!(private(&meta), "ACP record is not private");
    let mut bytes = Vec::new();
    file.take(RECORD_BYTES + 1).read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() <= RECORD_BYTES as usize,
        "ACP session record exceeds byte bound"
    );
    let record: Record = serde_json::from_slice(&bytes).context("decode ACP session record")?;
    ensure!(
        record.version == 1
            && record.harness == "acp"
            && record.pid > 0
            && record.cwd.is_absolute()
            && record.socket.is_absolute()
            && !record.instance_id.is_empty()
            && record.instance_id.len() <= 128
            && record.instance_id == record.generation,
        "unsupported ACP session record"
    );
    Ok(record)
}
