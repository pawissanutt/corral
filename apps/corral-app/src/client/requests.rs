//! UI intents only; each transport accepts its own device-management subset.
use corral_protocol::attachment::AttachmentKind;
use corral_protocol::build::{BUILD_START, BuildStart};
use corral_protocol::config::ConfigDocument;
use corral_protocol::device::{DeviceRevoke, PushKind};
use corral_protocol::op::OpSubmit;
use corral_protocol::session_host::SessionSend;
use corral_protocol::{app::*, assistant::*, detail::DetailGet};

#[derive(Debug)]
pub struct AttachRequest {
    pub upload: String,
    pub kind: AttachmentKind,
    pub name: String,
    pub media_type: String,
    pub bytes: nsh_core::image::ImageData,
}

#[cfg(not(target_arch = "wasm32"))]
#[derive(Debug)]
pub struct AttachPath {
    pub upload: String,
    pub kind: AttachmentKind,
    pub path: String,
}

#[derive(Debug)]
pub enum ClientRequest {
    Enrol {
        name: String,
    },
    Revoke {
        device: String,
    },
    PairBegin,
    PairConfirm {
        pair_id: String,
    },
    PairCancel {
        pair_id: String,
    },
    Pair {
        code: String,
        name: String,
        endpoint: Option<String>,
    },
    Forget,
    DetailWatch {
        target: corral_protocol::detail::DetailRef,
        open: bool,
    },
    Detail {
        request_id: String,
        request: DetailGet,
    },
    OpenHtml(super::html::OpenHtml),
    CancelHtml(String),
    TranscriptStep(crate::model::daemon::ReaderIntent),
    /// Local: the artifact finder shows `target`, so a read of it stops at the preview's head
    /// (`on`), or no longer does, and a head read for it alone is dropped (`!on`).
    ArtifactHead {
        target: corral_protocol::detail::DetailRef,
        on: bool,
    },
    SaveArtifact(super::download::SaveArtifact),
    CancelSave(String),
    /// Local, paired registration of a mounted view away from the transcript's end.
    TranscriptReading {
        scope: String,
        holder: u64,
        active: bool,
    },
    /// A mounted view returned to the end; try to rejoin a blocked automatic read.
    TranscriptTail {
        scope: String,
    },
    /// Explicitly return to the newest transcript after its older snapshot cannot be reconciled.
    LatestTranscript {
        session: String,
    },
    SessionItem {
        session: String,
        token: String,
    },
    Watch {
        session: String,
        on: bool,
    },
    /// `op.submit`, answered on the connection; never journaled or replayed.
    OpSubmit {
        request_id: String,
        request: OpSubmit,
    },
    /// `op.result` for an `op.submit` that answered `running`, under the submission's own
    /// request id so its outcome replaces the running reply.
    OpResult {
        request_id: String,
        operation: String,
    },
    PiSkills {
        request_id: String,
        request: crate::model::settings::skills::Request,
    },
    ConfigGet {
        request_id: String,
    },
    ConfigPut {
        request_id: String,
        request: ConfigDocument,
    },
    PiHostedTools {
        request_id: String,
        request: corral_protocol::config::PiHostedToolsRequest,
    },
    AcpProbe {
        request_id: String,
        request: corral_protocol::acp::HarnessAcpProbe,
    },
    PiHostedToolModels {
        request_id: String,
        request: corral_protocol::config::PiHostedToolModelsRequest,
    },
    /// Agents › Task routing's tester: a sample task routed against the draft.
    ConfigRoutePreview {
        request_id: String,
        request: corral_protocol::config::ConfigRoutePreviewRequest,
    },
    /// The app-managed Ask/Chat and Build startup defaults (`config.pi_app_startup`).
    PiAppStartup {
        request_id: String,
        request: corral_protocol::config::PiAppStartupRequest,
    },
    /// Owner input to a session (`session.send`), kept in this device's outbox until corrald
    /// answered it; its command id is its input id and the key its reply is read under.
    SessionSend(SessionSend),
    Attach(AttachRequest),
    AttachDiscard(String),
    #[cfg(not(target_arch = "wasm32"))]
    AttachPath(AttachPath),
    #[cfg(not(target_arch = "wasm32"))]
    AttachLoaded {
        upload: String,
        kind: AttachmentKind,
        name: String,
        result: Result<(Vec<u8>, String), crate::model::daemon::ClientError>,
    },
    AssistantWarm {
        request_id: String,
        request: AssistantWarm,
    },
    AssistantSession {
        request_id: String,
        request: AssistantSessionOp,
    },
    /// A session request addressed by the session's public id, read by `request_id`: a control
    /// (`session.cancel`, `.pause`, `.resume`, `.terminate`, `.relaunch`, `.rewind`), a card's
    /// answer (`session.card.answer`), a queue change (`session.queue.withdraw`, `.move`), a
    /// host action (`session.action`) or a build's start or removal (`build.start`,
    /// `build.remove`).
    Session {
        request_id: String,
        method: &'static str,
        params: serde_json::Value,
    },
    ChangesPage {
        request_id: String,
        request: ChangesQuery,
    },
    SeenAdvance {
        request_id: String,
        request: SeenAdvance,
    },
    /// The engine's predicted worker for a New or Edit form's draft (`route.preview`).
    RoutePreview {
        request_id: String,
        request: RoutePreviewQuery,
    },
    DeviceRevoke {
        request_id: String,
        request: DeviceRevoke,
    },
    BrowserPush {
        request_id: String,
        enabled: bool,
        kinds: Vec<PushKind>,
    },
    PushStatus {
        request_id: String,
    },
    RetryTopic(String),
    /// Close and reopen Tasks: a snapshot corrald takes after this request.
    RefreshTasks,
    Terminal {
        session: String,
        open: bool,
    },
    SaveDraft {
        thread: String,
        text: String,
    },
}

#[cfg(unix)]
static SENDER: std::sync::OnceLock<
    std::sync::Mutex<Option<std::sync::mpsc::Sender<ClientRequest>>>,
> = std::sync::OnceLock::new();

#[cfg(unix)]
pub(super) fn install(sender: std::sync::mpsc::Sender<ClientRequest>) {
    *SENDER
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|error| error.into_inner()) = Some(sender);
}

pub fn send(request: ClientRequest) -> bool {
    #[cfg(unix)]
    {
        SENDER
            .get()
            .and_then(|sender| {
                sender
                    .lock()
                    .unwrap_or_else(|error| error.into_inner())
                    .as_ref()
                    .map(|sender| sender.send(request).is_ok())
            })
            .unwrap_or(false)
    }
    #[cfg(any(target_arch = "wasm32", windows))]
    {
        super::web::send(request)
    }
}

/// Allocated once per user intent; reconnect recovery never replaces command identities.
pub fn new_id() -> String {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let sequence = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    #[cfg(unix)]
    let random = {
        use std::io::Read;
        let mut bytes = [0u8; 16];
        let read =
            std::fs::File::open("/dev/urandom").and_then(|mut file| file.read_exact(&mut bytes));
        if read.is_ok() {
            u128::from_ne_bytes(bytes)
        } else {
            jiff::Timestamp::now().as_nanosecond() as u128 ^ u128::from(std::process::id())
        }
    };
    #[cfg(windows)]
    let random = {
        let mut bytes = [0u8; 16];
        if getrandom::fill(&mut bytes).is_ok() {
            u128::from_ne_bytes(bytes)
        } else {
            jiff::Timestamp::now().as_nanosecond() as u128 ^ u128::from(std::process::id())
        }
    };
    #[cfg(target_arch = "wasm32")]
    let random = {
        let mut bytes = [0u8; 16];
        let filled = web_sys::window()
            .and_then(|window| window.crypto().ok())
            .is_some_and(|crypto| crypto.get_random_values_with_u8_array(&mut bytes).is_ok());
        if filled {
            u128::from_ne_bytes(bytes)
        } else {
            (js_sys::Date::now().to_bits() as u128) << 64 | js_sys::Math::random().to_bits() as u128
        }
    };
    format!("app-{random:032x}-{sequence:x}")
}

macro_rules! operation {
    ($fn:ident, $ty:ty, $variant:ident) => {
        pub fn $fn(request: $ty) -> String {
            let request_id = new_id();
            send(ClientRequest::$variant {
                request_id: request_id.clone(),
                request,
            });
            request_id
        }
    };
}
operation!(detail, DetailGet, Detail);
operation!(assistant_warm, AssistantWarm, AssistantWarm);
operation!(assistant_session, AssistantSessionOp, AssistantSession);
operation!(changes_page, ChangesQuery, ChangesPage);
operation!(seen_advance, SeenAdvance, SeenAdvance);
operation!(route_preview, RoutePreviewQuery, RoutePreview);
pub fn device_revoke(device: String) -> String {
    let request_id = new_id();
    send(ClientRequest::DeviceRevoke {
        request_id: request_id.clone(),
        request: DeviceRevoke { device },
    });
    request_id
}
pub fn terminal(session: String, open: bool) -> bool {
    send(ClientRequest::Terminal { session, open })
}
/// Sends the operation under `request_id`, the key its status is read by.
pub fn submit(request_id: String, request: OpSubmit) -> bool {
    send(ClientRequest::OpSubmit {
        request_id,
        request,
    })
}
/// Follows a running operation to its outcome, read under `request_id` as its submission was.
pub fn op_result(request_id: String, operation: String) -> bool {
    send(ClientRequest::OpResult {
        request_id,
        operation,
    })
}
/// Call once when a view starts reading away from the end, and release that registration
/// with `false` on return, scope change or disposal if the acquire was sent successfully.
pub fn transcript_reading(scope: String, holder: u64, active: bool) -> bool {
    send(ClientRequest::TranscriptReading {
        scope,
        holder,
        active,
    })
}

pub fn transcript_tail(scope: String) -> bool {
    send(ClientRequest::TranscriptTail { scope })
}

pub fn latest_transcript(session: String) -> bool {
    send(ClientRequest::LatestTranscript { session })
}

pub fn session_item(session: String, token: String) -> bool {
    send(ClientRequest::SessionItem { session, token })
}
pub fn watch(session: String, on: bool) -> bool {
    send(ClientRequest::Watch { session, on })
}
/// Owner input to a session under its command id, which is also the input id the host and the
/// transcript keep and the key its acknowledgement is read under.
pub fn session_send(request: SessionSend) -> bool {
    send(ClientRequest::SessionSend(request))
}
/// A build session's start under `request_id`; the started row or the host's refusal is read
/// under it.
pub fn build_start(request_id: String, request: BuildStart) -> bool {
    send(ClientRequest::Session {
        request_id,
        method: BUILD_START,
        params: serde_json::to_value(request).unwrap_or(serde_json::Value::Null),
    })
}
/// Any other session or build request (`session.card.answer`, `session.queue.*`,
/// `session.action`, `build.remove`) under `request_id`, whose reply is read under it.
pub fn session_request(
    request_id: String,
    method: &'static str,
    request: impl serde::Serialize,
) -> bool {
    send(ClientRequest::Session {
        request_id,
        method,
        params: serde_json::to_value(request).unwrap_or(serde_json::Value::Null),
    })
}
pub fn save_draft(thread: String, text: String) -> bool {
    send(ClientRequest::SaveDraft { thread, text })
}
pub fn attach(request: AttachRequest) -> bool {
    send(ClientRequest::Attach(request))
}
pub fn attach_discard(upload: String) -> bool {
    send(ClientRequest::AttachDiscard(upload))
}
#[cfg(not(target_arch = "wasm32"))]
pub fn attach_path(request: AttachPath) -> bool {
    send(ClientRequest::AttachPath(request))
}

/// Full jitter in the upper half of a capped exponential reconnect window.
pub(super) fn reconnect_delay_ms(failures: usize) -> u64 {
    let cap = match failures {
        0 => 1_000,
        1 => 2_000,
        2 => 5_000,
        _ => 10_000,
    };
    let entropy = new_id().bytes().fold(0u64, |seed, byte| {
        seed.wrapping_mul(31).wrapping_add(u64::from(byte))
    });
    cap / 2 + entropy % (cap / 2 + 1)
}
