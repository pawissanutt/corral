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
use crate::{assistant, state::Shared};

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
    sidecars.refused = matches!(reply.disposition, Disposition::Rejected);
    Ok(reply)
}

/// The image copies one ACP send placed in its session store, held while the host answers.
/// Every in-flight send of a digest counts, so a refusal removes only the copies this send
/// created that no other send is still waiting on. Delivery-unknown and admitted sends keep all.
struct Sidecars<'a> {
    shared: &'a Shared,
    root: PathBuf,
    keys: Vec<PathBuf>,
    store: Option<OwnedFd>,
    created: Vec<String>,
    refused: bool,
}

impl<'a> Sidecars<'a> {
    fn hold(shared: &'a Shared, root: PathBuf, attachments: &[SendAttachment]) -> Self {
        let keys: Vec<PathBuf> = attachments
            .iter()
            .filter_map(|entry| match entry {
                SendAttachment::Upload { sha256, .. } => Some(root.join(sha256)),
                _ => None,
            })
            .collect();
        let mut held = shared
            .acp_sidecars
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        for key in &keys {
            *held.entry(key.clone()).or_default() += 1;
        }
        drop(held);
        Self {
            shared,
            root,
            keys,
            store: None,
            created: Vec::new(),
            refused: false,
        }
    }
}

impl Drop for Sidecars<'_> {
    fn drop(&mut self) {
        // Held across the removals, so no other send can start relying on a copy meanwhile.
        let mut held = self
            .shared
            .acp_sidecars
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        for key in &self.keys {
            if let Some(count) = held.get_mut(key) {
                *count -= 1;
                if *count == 0 {
                    held.remove(key);
                }
            }
        }
        let Some(store) = self.store.as_ref().filter(|_| self.refused) else {
            return;
        };
        for digest in &self.created {
            if !held.contains_key(&self.root.join(digest)) {
                // Best effort: a copy left behind is bounded and reused by its digest.
                let _ = rustix::fs::unlinkat(store, digest.as_str(), rustix::fs::AtFlags::empty());
            }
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
        return Ok(Sidecars::hold(shared, PathBuf::new(), &[]));
    }
    let dir = session
        .dir
        .as_ref()
        .ok_or_else(|| refuse(HOST_UNAVAILABLE, vec![]))?;
    ensure!(
        crate::views::json_len(args)? + ATTACHMENT_FRAME_BYTES <= INPUT_FRAME_BYTES,
        "invalid: ACP input exceeds v2 framing bound"
    );
    let mut sidecars = Sidecars::hold(
        shared,
        dir.join("runtime/attachments"),
        &request.attachments,
    );
    // Each directory is opened without following links and used only through its descriptor.
    let session = private_dir(rustix::fs::CWD, dir.as_path())?;
    let runtime = private_dir(&session, Path::new("runtime"))?;
    let store = private_dir(&runtime, Path::new("attachments"))?;
    // The whole batch is checked under the upload lock before anything is retained.
    let files = assistant::attachments::retain_checked(
        shared,
        device,
        &request.attachments,
        store.as_fd(),
        &mut sidecars.created,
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
    sidecars.store = Some(store);
    sidecars.refused = true;
    args["attachments"] = json!(files?);
    ensure!(
        crate::views::json_len(args)? <= INPUT_FRAME_BYTES,
        "invalid: ACP input exceeds v2 framing bound"
    );
    sidecars.refused = false;
    Ok(sidecars)
}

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
