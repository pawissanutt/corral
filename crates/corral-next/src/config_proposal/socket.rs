use std::{
    io,
    os::{fd::OwnedFd, unix::net::UnixStream},
    path::Path,
    time::{Duration, Instant},
};

use corral_protocol::{
    self as wire,
    config::CONFIG_CHANGE_SETS_V1,
    frame::{Frame, FrameKind, read_frame_until, write_frame_until},
    rpc::{self, ErrorCode},
};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::json;
use socket2::{Domain, SockAddr, Socket, Type};

use super::{Failure, ProposalResult};

pub(super) fn call<T: DeserializeOwned>(
    root: &Path,
    method: &str,
    params: impl Serialize,
) -> ProposalResult<T> {
    let deadline = Instant::now() + Duration::from_secs(30);
    let mut stream = connect(root, deadline).map_err(|_| {
        Failure::new(
            "unavailable",
            "Could not connect to the local workspace daemon.",
        )
    })?;
    let welcome: wire::Welcome = exchange(
        &mut stream,
        deadline,
        1,
        wire::HELLO,
        wire::Hello {
            proto: wire::Proto {
                major: wire::PROTO_MAJOR,
                minor: wire::PROTO_MINOR,
            },
            caps: vec![CONFIG_CHANGE_SETS_V1.into()],
            client: wire::ClientInfo {
                kind: "cli".into(),
                version: env!("CARGO_PKG_VERSION").into(),
            },
        },
    )?;
    if welcome.proto.major != wire::PROTO_MAJOR
        || !welcome.caps.iter().any(|cap| cap == CONFIG_CHANGE_SETS_V1)
    {
        return Err(Failure::unsupported());
    }
    exchange(&mut stream, deadline, 2, method, params)
}

fn connect(root: &Path, deadline: Instant) -> io::Result<UnixStream> {
    let address = SockAddr::unix(root.join(".corral-next/daemon.sock"))?;
    let socket = Socket::new(Domain::UNIX, Type::STREAM, None)?;
    socket.connect_timeout(&address, deadline.saturating_duration_since(Instant::now()))?;
    Ok(OwnedFd::from(socket).into())
}

fn exchange<T: DeserializeOwned>(
    stream: &mut UnixStream,
    deadline: Instant,
    id: u8,
    method: &str,
    params: impl Serialize,
) -> ProposalResult<T> {
    let id = json!(id);
    let payload = serde_json::to_vec(&rpc::Request {
        jsonrpc: rpc::JSONRPC.into(),
        id: id.clone(),
        method: method.into(),
        params,
    })
    .map_err(|_| Failure::invalid("Could not encode the config proposal request."))?;
    let interrupted = || {
        Failure::new(
            "unavailable",
            "The daemon did not confirm the request. For a submission, retry the same file to recover its outcome.",
        )
    };
    write_frame_until(
        stream,
        &Frame {
            kind: FrameKind::Control,
            stream: 0,
            payload,
        },
        deadline,
    )
    .map_err(|_| interrupted())?;
    let frame = read_frame_until(stream, deadline)
        .map_err(|_| interrupted())?
        .ok_or_else(interrupted)?;
    let unexpected = || {
        Failure::new(
            "unavailable",
            "Unexpected config proposal response from the daemon.",
        )
    };
    if frame.kind != FrameKind::Control || frame.stream != 0 {
        return Err(unexpected());
    }
    let reply: rpc::Response = serde_json::from_slice(&frame.payload).map_err(|_| unexpected())?;
    if reply.jsonrpc != rpc::JSONRPC || reply.id != id {
        return Err(unexpected());
    }
    match reply.outcome {
        rpc::ResponseOutcome::Result { result } => {
            serde_json::from_value(result).map_err(|_| unexpected())
        }
        rpc::ResponseOutcome::Error { error } => Err(failure(error)),
    }
}

fn failure(error: rpc::Error) -> Failure {
    match error.code {
        ErrorCode::UnsupportedVersion | ErrorCode::MethodNotFound => Failure::unsupported(),
        // Proposal validation and refusals use value-free messages. Do not forward
        // arbitrary error data or diagnostics from other failure classes.
        ErrorCode::InvalidParams | ErrorCode::TooLarge | ErrorCode::Refused => {
            let state = if error.code == ErrorCode::Refused {
                "refused"
            } else {
                "invalid"
            };
            let message: String = error
                .message
                .chars()
                .filter(|c| !c.is_control())
                .take(400)
                .collect();
            Failure::new(state, message)
        }
        ErrorCode::NotFound => Failure::new("not_found", "No retained proposal has that ID."),
        ErrorCode::Busy => {
            Failure::new("unavailable", "The workspace daemon is busy; retry later.")
        }
        ErrorCode::Unauthenticated | ErrorCode::Revoked => Failure::new(
            "refused",
            "The workspace daemon refused access to the proposal workflow.",
        ),
        _ => Failure::new(
            "unavailable",
            "The workspace daemon could not confirm the proposal outcome; do not treat it as saved.",
        ),
    }
}
