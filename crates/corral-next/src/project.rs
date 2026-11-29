//! Project registration is performed only by the running workspace daemon.
use anyhow::{Context, Result};
use corral_engine::{Actor, actor_from_env, refuse};

use crate::{args::ProjectCommand, output::Output};

pub(crate) fn run(command: ProjectCommand, out: &mut Output<'_>) -> Result<u8> {
    let actor = actor_from_env();
    if !matches!(actor, Actor::Owner | Actor::Assistant) {
        return Err(refuse(
            "project add is available only to the owner or workspace assistant",
            vec![],
        ));
    }
    let binding = std::env::var_os("CORRAL_NEXT_ROOT").filter(|value| !value.is_empty());
    if actor == Actor::Assistant && binding.is_none() {
        return Err(refuse(
            "workspace assistant has no CORRAL_NEXT_ROOT binding",
            vec![],
        ));
    }
    let root = out.root.map(ToOwned::to_owned).or_else(|| binding.as_ref().map(Into::into))
        .context("project add requires --root or a nonempty CORRAL_NEXT_ROOT; use Settings if the daemon is unavailable")?;
    let root = root
        .canonicalize()
        .with_context(|| format!("resolve workspace root {}", root.display()))?;
    if actor == Actor::Assistant {
        let bound =
            std::path::PathBuf::from(binding.context("missing assistant workspace binding")?);
        let bound = bound
            .canonicalize()
            .with_context(|| format!("resolve assistant workspace binding {}", bound.display()))?;
        if root != bound {
            return Err(refuse(
                "workspace assistant cannot override its bound workspace",
                vec![],
            ));
        }
    }
    let ProjectCommand::Add {
        key,
        path,
        base,
        gate,
        reviewer,
        profile,
    } = command;
    let request = corral_protocol::config::ProjectAdd {
        key,
        path,
        base,
        gate,
        reviewer,
        profile,
    };
    let result = register(&root, request)?;
    out.value(&result, |out, result| {
        use corral_protocol::config::ProjectRegistrationStatus;
        use std::io::Write;
        match result.status {
            ProjectRegistrationStatus::Added => writeln!(out, "Added project {}", result.key)?,
            ProjectRegistrationStatus::AlreadyRegistered => writeln!(
                out,
                "Project {} is already registered; requested overrides were not applied",
                result.key
            )?,
        }
        writeln!(out, "  path: {}", result.path)?;
        writeln!(
            out,
            "  base: {}",
            result
                .base
                .as_deref()
                .unwrap_or("not configured or unavailable")
        )?;
        if result.gate.is_empty() {
            writeln!(out, "  gate: not configured")?;
        } else {
            for gate in &result.gate {
                writeln!(out, "  gate: {gate}")?;
            }
        }
        if let Some(reviewer) = &result.reviewer {
            writeln!(out, "  reviewer: {reviewer}")?;
        }
        if let Some(profile) = &result.profile {
            writeln!(out, "  profile: {profile}")?;
        }
        writeln!(out, "  auto dispatch: {}", result.auto_dispatch)?;
        writeln!(out, "  auto land: {}", result.auto_land)
    })?;
    Ok(0)
}

#[cfg(unix)]
fn register(
    root: &std::path::Path,
    request: corral_protocol::config::ProjectAdd,
) -> Result<corral_protocol::config::ProjectRegistration> {
    use anyhow::ensure;
    use corral_protocol::{
        self as wire,
        frame::{Frame, FrameKind, read_frame_until, write_frame_until},
        rpc,
    };
    use serde_json::{Value, json};
    use std::{
        os::unix::net::UnixStream,
        time::{Duration, Instant},
    };

    let path = root.join(".corral-next/daemon.sock");
    let mut stream = UnixStream::connect(&path).with_context(|| {
        format!(
            "connect to workspace daemon at {}; start or update the daemon, or use Settings",
            path.display()
        )
    })?;
    let deadline = Instant::now() + Duration::from_secs(30);
    let hello = json!(wire::Hello {
        proto: wire::Proto {
            major: wire::PROTO_MAJOR,
            minor: wire::PROTO_MINOR
        },
        caps: Vec::new(),
        client: wire::ClientInfo {
            kind: "cli".into(),
            version: env!("CARGO_PKG_VERSION").into()
        },
    });
    let calls = [
        (wire::HELLO, hello),
        (
            wire::config::PROJECT_ADD,
            serde_json::to_value(request).context("encode project registration")?,
        ),
    ];
    let mut result = Value::Null;
    for (index, (method, params)) in calls.into_iter().enumerate() {
        let id = json!(index + 1);
        let payload = serde_json::to_vec(&rpc::Request {
            jsonrpc: rpc::JSONRPC.into(),
            id: id.clone(),
            method: method.into(),
            params,
        })
        .with_context(|| format!("encode {method} request"))?;
        write_frame_until(
            &mut stream,
            &Frame {
                kind: FrameKind::Control,
                stream: 0,
                payload,
            },
            deadline,
        )
        .with_context(|| {
            format!("send {method} to daemon; update the daemon or use Settings if unsupported")
        })?;
        let frame = read_frame_until(&mut stream, deadline)
            .with_context(|| {
                format!(
                    "read {method} from daemon; update the daemon or use Settings if unsupported"
                )
            })?
            .context("daemon disconnected; update the daemon or use Settings")?;
        ensure!(
            frame.kind == FrameKind::Control && frame.stream == 0,
            "invalid daemon response frame for {method}"
        );
        let reply: rpc::Response = serde_json::from_slice(&frame.payload)
            .with_context(|| format!("decode daemon {method} response"))?;
        ensure!(
            reply.jsonrpc == rpc::JSONRPC && reply.id == id,
            "unexpected daemon response for {method}"
        );
        match reply.outcome {
            rpc::ResponseOutcome::Result { result: value } => result = value,
            rpc::ResponseOutcome::Error { error } => {
                if matches!(
                    error.code,
                    rpc::ErrorCode::MethodNotFound | rpc::ErrorCode::UnsupportedVersion
                ) {
                    anyhow::bail!(
                        "daemon {method}: {}; update the daemon or use Settings",
                        error.message
                    );
                }
                if error.code == rpc::ErrorCode::Refused {
                    if let Some(data) = error.data
                        && let Ok(refusal) = serde_json::from_value::<corral_engine::Refusal>(data)
                    {
                        return Err(refusal.into());
                    }
                }
                anyhow::bail!("daemon {method}: {}", error.message);
            }
        }
    }
    serde_json::from_value(result).context(
        "decode project registration returned by daemon; update the daemon or use Settings",
    )
}

#[cfg(not(unix))]
fn register(
    _root: &std::path::Path,
    _request: corral_protocol::config::ProjectAdd,
) -> Result<corral_protocol::config::ProjectRegistration> {
    anyhow::bail!("project add requires a Unix workspace daemon; use Settings instead")
}
