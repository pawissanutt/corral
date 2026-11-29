//! Images an attended ACP Build/Code send carries: checked, retained in the session's private
//! store through no-follow descriptors, and removed again when the host refuses the send.
use std::{
    os::fd::{AsFd, OwnedFd},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use anyhow::{Context, Result, ensure};
use corral_engine::{
    refuse,
    runner::pi::{Client, Disposition, PiRefusal, SubmitReply},
};
use corral_protocol::{
    assistant::SendAttachment, attachment::AttachmentKind, session_host::SessionSend,
};
use serde_json::{Value, json};

use super::super::Session;
use super::HOST_UNAVAILABLE;
use crate::{
    assistant,
    state::{AcpSidecar, Shared},
};

#[cfg(test)]
#[path = "acp_images_tests.rs"]
mod tests;

/// What can be refused about an ACP send's attachments before touching any file.
pub(crate) fn attachments_allowed(request: &SessionSend, worker: bool) -> Result<()> {
    if request.attachments.is_empty() {
        return Ok(());
    }
    if worker {
        return Err(refuse("ACP task workers accept text only", vec![]));
    }
    if request
        .attachments
        .iter()
        .any(|entry| !matches!(entry, SendAttachment::Upload { .. }))
    {
        return Err(refuse("ACP sessions accept image attachments only", vec![]));
    }
    Ok(())
}

/// Room for at most four image records (escaped names included) in the input frame.
const ATTACHMENT_FRAME_BYTES: usize = 8 * 1024;
const INPUT_FRAME_BYTES: usize = 60 * 1024;

const DELIVERY_UNKNOWN: &str = "ACP input delivery unknown; do not resend automatically";

/// Submit an attended Build/Code input to its connected host. Its images are retained only
/// once the host is reachable; a send the host refuses outright removes the copies it made.
pub(crate) fn submit(
    shared: &Shared,
    device: &str,
    session: &Session,
    request: &SessionSend,
    mut args: Value,
) -> Result<SubmitReply> {
    let deadline = Instant::now() + Duration::from_secs(10);
    let stream = session.connect_host(deadline).map_err(|error| {
        if crate::builds::disconnected(&error) {
            refuse(HOST_UNAVAILABLE, vec![])
        } else {
            error
        }
    })?;
    let mut sidecars = attach(shared, device, session, request, &mut args)?;
    // From here the host may take it: only its own definite answer is a refusal.
    sidecars.refused = false;
    let reply: SubmitReply =
        Client::request_on(stream, "submit_input", args, deadline).map_err(|error| {
            match error.downcast_ref::<PiRefusal>() {
                Some(refusal) if refusal.code == "bad_input" => {
                    sidecars.refused = true;
                    refuse(&refusal.reason, vec![])
                }
                // The host may have admitted it; keep everything it could need.
                _ => refuse(DELIVERY_UNKNOWN, vec![]),
            }
        })?;
    sidecars.refused = definitely_rejected(&reply, &request.cmd_id);
    Ok(reply)
}

/// Whether `reply` refuses input `cmd_id` itself, with no doubt about its delivery: a reply
/// for another input is delivery unknown (`send_acp`), and so is a rejection that says so.
fn definitely_rejected(reply: &SubmitReply, cmd_id: &str) -> bool {
    reply.input.as_deref() == Some(cmd_id)
        && reply.disposition == Disposition::Rejected
        && !reply
            .reason
            .as_deref()
            .is_some_and(|reason| reason.contains("delivery unknown"))
}

/// The image copies one ACP send names in its session store, held while the host answers.
/// What its sends learn is kept per copy until the last of them settles (`release`).
struct Sidecars<'a> {
    shared: &'a Shared,
    keys: Vec<PathBuf>,
    store: Option<OwnedFd>,
    /// Whether the host certainly did not take this send: so until it is asked.
    refused: bool,
}

type Uses = std::collections::HashMap<PathBuf, AcpSidecar>;

fn uses(shared: &Shared) -> std::sync::MutexGuard<'_, Uses> {
    shared
        .acp_sidecars
        .lock()
        .unwrap_or_else(|error| error.into_inner())
}

/// Count one more in-flight send of each of `keys`.
fn hold(uses: &mut Uses, keys: &[PathBuf]) {
    for key in keys {
        uses.entry(key.clone()).or_default().holders += 1;
    }
}

/// Settle one send of `keys`. A send that was not refused needs its copies; once the last
/// sender settles, a copy one of them created that none needed is returned for removal.
fn release(uses: &mut Uses, keys: &[PathBuf], refused: bool) -> Vec<PathBuf> {
    let mut gone = Vec::new();
    for key in keys {
        let Some(entry) = uses.get_mut(key) else {
            continue;
        };
        entry.needed |= !refused;
        entry.holders = entry.holders.saturating_sub(1);
        if entry.holders == 0 {
            if entry.created && !entry.needed {
                gone.push(key.clone());
            }
            uses.remove(key);
        }
    }
    gone
}

impl<'a> Sidecars<'a> {
    fn hold(shared: &'a Shared, root: &Path, store: OwnedFd, sent: &[SendAttachment]) -> Self {
        let keys: Vec<PathBuf> = sent
            .iter()
            .filter_map(|entry| match entry {
                SendAttachment::Upload { sha256, .. } => Some(root.join(sha256)),
                _ => None,
            })
            .collect();
        hold(&mut uses(shared), &keys);
        Self {
            shared,
            keys,
            store: Some(store),
            refused: true,
        }
    }

    /// Note the copies this send made: only those are ever removed.
    fn created(&self, digests: &[String]) {
        let mut uses = uses(self.shared);
        for key in &self.keys {
            let made = key
                .file_name()
                .is_some_and(|name| digests.iter().any(|digest| name == digest.as_str()));
            if let Some(entry) = uses.get_mut(key).filter(|_| made) {
                entry.created = true;
            }
        }
    }
}

impl Drop for Sidecars<'_> {
    fn drop(&mut self) {
        // Held across the removals, so no other send can start relying on a copy meanwhile.
        let mut uses = uses(self.shared);
        let gone = release(&mut uses, &self.keys, self.refused);
        let Some(store) = self.store.as_ref() else {
            return;
        };
        for name in gone.iter().filter_map(|key| key.file_name()) {
            // Best effort: a copy left behind is bounded and reused by its digest.
            let _ = rustix::fs::unlinkat(store, name, rustix::fs::AtFlags::empty());
        }
    }
}

/// Retain the send's images in the session's store and name them in `args`, for a frame
/// that fits. Anything refused before the host sees it removes the copies this send made.
fn attach<'a>(
    shared: &'a Shared,
    device: &str,
    session: &Session,
    request: &SessionSend,
    args: &mut Value,
) -> Result<Sidecars<'a>> {
    if request.attachments.is_empty() {
        return Ok(Sidecars {
            shared,
            keys: Vec::new(),
            store: None,
            refused: true,
        });
    }
    let dir = session
        .dir
        .as_ref()
        .ok_or_else(|| refuse(HOST_UNAVAILABLE, vec![]))?;
    if crate::views::json_len(args)? + ATTACHMENT_FRAME_BYTES > INPUT_FRAME_BYTES {
        return Err(refuse(FRAME_REFUSED, vec![]));
    }
    // A digest names a file in the store, and keys what its sends share: only a well-formed one.
    let digest = |sha256: &str| {
        sha256.len() == 64
            && sha256
                .bytes()
                .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    };
    if request
        .attachments
        .iter()
        .any(|entry| matches!(entry, SendAttachment::Upload { sha256, .. } if !digest(sha256)))
    {
        return Err(refuse("ACP image digest is not a SHA-256", vec![]));
    }
    // Each directory is opened without following links and used only through its descriptor.
    let session = private_dir(rustix::fs::CWD, dir.as_path())?;
    let runtime = private_dir(&session, Path::new("runtime"))?;
    let store = private_dir(&runtime, Path::new("attachments"))?;
    let root = dir.join("runtime/attachments");
    let sidecars = Sidecars::hold(shared, &root, store, &request.attachments);
    let Some(store) = sidecars.store.as_ref() else {
        return Ok(sidecars);
    };
    // The whole batch is checked under the upload lock before anything is retained.
    let mut created = Vec::new();
    let files = assistant::attachments::retain_checked(
        shared,
        device,
        &request.attachments,
        store.as_fd(),
        &mut created,
        |uploads| {
            if uploads
                .iter()
                .any(|upload| upload.kind != AttachmentKind::Image)
            {
                return Err(refuse("ACP sessions accept image attachments only", vec![]));
            }
            if uploads.len() > IMAGE_MAX_COUNT
                || uploads.iter().map(|upload| upload.bytes).sum::<u64>() > IMAGE_TOTAL_BYTES
            {
                return Err(refuse(
                    "ACP accepts at most 4 images, 6 MiB in total",
                    vec![],
                ));
            }
            Ok(())
        },
    );
    sidecars.created(&created);
    args["attachments"] = json!(files?);
    if crate::views::json_len(args)? > INPUT_FRAME_BYTES {
        return Err(refuse(FRAME_REFUSED, vec![]));
    }
    Ok(sidecars)
}

/// A typed refusal: nothing reached the host, so the app may put the batch back.
pub(crate) const FRAME_REFUSED: &str = "ACP input exceeds v2 framing bound";

const IMAGE_MAX_COUNT: usize = 4;
const IMAGE_TOTAL_BYTES: u64 = 6 * 1024 * 1024;

/// Open `name` under `parent` as this user's directory, mode 0700, creating it when missing.
/// A symlink is refused, never followed.
fn private_dir(parent: impl AsFd, name: &Path) -> Result<OwnedFd> {
    use rustix::{fs, io::Errno};
    match fs::mkdirat(&parent, name, fs::Mode::from_raw_mode(0o700)) {
        Ok(()) | Err(Errno::EXIST) => {}
        Err(error) => return Err(error).context("create ACP attachment directory"),
    }
    let fd = fs::openat(
        &parent,
        name,
        fs::OFlags::RDONLY | fs::OFlags::DIRECTORY | fs::OFlags::NOFOLLOW | fs::OFlags::CLOEXEC,
        fs::Mode::empty(),
    )
    .context("open ACP attachment directory without following links")?;
    let stat = fs::fstat(&fd).context("inspect ACP attachment directory")?;
    ensure!(
        stat.st_uid == rustix::process::geteuid().as_raw(),
        "invalid: ACP attachment directory is not this user's"
    );
    if stat.st_mode & 0o777 != 0o700 {
        fs::fchmod(&fd, fs::Mode::from_raw_mode(0o700))
            .context("secure ACP attachment directory")?;
    }
    Ok(fd)
}
