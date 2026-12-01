//! Rule-owned chats. The scheduler's chat ID is a hint, never authority.
use super::*;
use corral_engine::runner::pi::{Disposition, SubmitReply};
use serde_json::Value;

#[derive(Clone, Debug, Deserialize, Serialize)]
pub(super) struct Binding {
    pub(super) rule: String,
    instructions: String,
    launch: Value,
    #[serde(default)]
    stopped: bool,
}

/// An intentionally dropped firing (not queued and not a delivery refusal).
#[derive(Debug)]
pub(crate) struct Skip(&'static str);

impl std::fmt::Display for Skip {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.0)
    }
}

impl std::error::Error for Skip {}

#[derive(Debug)]
pub(crate) struct Unknown;

impl std::fmt::Display for Unknown {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("no definitive acknowledgement for the submitted automation input")
    }
}

impl std::error::Error for Unknown {}

fn saved<'a>(config: &'a Config, rule: &str) -> Result<(&'a str, &'a str)> {
    let rule = config
        .automation
        .rules
        .get(rule)
        .filter(|rule| rule.enabled)
        .ok_or_else(|| refuse("automation rule is missing or disabled", vec![]))?;
    let agent = config
        .automation
        .agents
        .get(&rule.agent)
        .ok_or_else(|| refuse("automation agent no longer exists", vec![]))?;
    Ok((&agent.profile, &agent.instructions))
}

fn launch_settings(config: &Config, resolved: &ResolvedProfile) -> Result<Value> {
    let (harness, profile) = profile(config, &resolved.name)?;
    if resolved.config.is_some() {
        serde_json::to_value((harness, profile, &resolved.digest))
    } else {
        // Keep older bindings for profiles that have no standalone agent config.
        serde_json::to_value((harness, profile))
    }
    .context("serialize automation launch settings")
}

fn matches(
    chat: &Chat,
    binding: &Binding,
    profile: &str,
    instructions: &str,
    launch: &Value,
) -> bool {
    chat.meta.profile == profile
        && binding.instructions == instructions
        && binding.launch == *launch
}

pub(super) fn launch_policy<'a>(
    chat: &'a Chat,
    config: &Config,
) -> Result<Option<(&'a str, &'a str)>> {
    let Some(binding) = &chat.meta.automation else {
        return Ok(None);
    };
    let (profile, instructions) = saved(config, &binding.rule)?;
    config.check_job(profile, corral_engine::config::Job::Automation)?;
    if chat.meta.profile != profile
        || binding.instructions != instructions
        || (chat.meta.profile_snapshot.is_none()
            && binding.launch != launch_settings(config, &config.resolve_profile(profile)?)?)
    {
        return Err(refuse(
            "automation policy changed; the rule needs a fresh chat",
            vec![],
        ));
    }
    Ok(Some((&binding.rule, &binding.instructions)))
}

pub(super) fn require_resumed(chat: &Chat) -> Result<()> {
    if chat
        .meta
        .automation
        .as_ref()
        .is_some_and(|binding| binding.stopped)
    {
        return Err(refuse(
            "automation chat is stopped; resume it first",
            vec![],
        ));
    }
    Ok(())
}

pub(super) fn set_stopped(shared: &Shared, chat: &mut Chat, stopped: bool) -> Result<()> {
    if let Some(binding) = chat
        .meta
        .automation
        .as_mut()
        .filter(|binding| binding.stopped != stopped)
    {
        binding.stopped = stopped;
        chat.save()?;
        shared.publish();
    }
    Ok(())
}

fn belongs(chat: &Chat, rule: &str) -> bool {
    !chat.meta.quick
        && chat.meta.task.is_none()
        && chat
            .meta
            .automation
            .as_ref()
            .is_some_and(|binding| binding.rule == rule)
}

fn latest(shared: &Shared, rule: &str) -> Result<Option<Chat>> {
    Ok(records(shared)?
        .into_iter()
        .rev()
        .find(|chat| belongs(chat, rule)))
}

/// Discover the most recent allocation even if startup or submission failed.
pub(crate) fn allocated_chat(shared: &Shared, rule: &str) -> Result<Option<String>> {
    Ok(latest(shared, rule)?.map(|chat| chat.id()))
}

/// Check the actual socket, including a launch that has not saved a host record yet.
fn ready(shared: &Shared, chat: &Chat) -> Result<Option<SessionRef>> {
    // Only a matching live hello supplies process identity. Transcript metadata
    // can outlive the host; its saved PID is neither liveness nor stop authority.
    let session = pi::chat_session(&chat.dir, 0, socket_root(shared).as_deref())?;
    let client = Client::for_session(&session)?;
    let timeout = Duration::from_millis(250);
    let hello = match client.hello_with_timeout(timeout) {
        Ok(hello) => hello,
        Err(error)
            if error.downcast_ref::<std::io::Error>().is_some_and(|error| {
                matches!(
                    error.kind(),
                    ErrorKind::NotFound | ErrorKind::ConnectionRefused
                )
            }) =>
        {
            return Ok(None);
        }
        Err(_) => return Err(Skip("automation chat unavailable").into()),
    };
    ensure!(
        hello.session_id == chat.id(),
        "Pi socket answers for a different chat session"
    );
    let state: HostState = client
        .request_with_timeout("get_state", json!({}), timeout)
        .map_err(|_| Skip("automation chat unavailable"))?;
    if state.paused {
        return Err(Skip("automation chat paused").into());
    }
    if !state.owner_questions.is_empty() {
        return Err(Skip("automation chat waiting for owner").into());
    }
    if state.turn.open {
        return Err(Skip("automation chat busy").into());
    }
    Ok(Some(pi::chat_session(
        &chat.dir,
        hello.pid,
        socket_root(shared).as_deref(),
    )?))
}

fn host_skip(reason: Option<&str>) -> Option<Skip> {
    match reason {
        Some("paused") => Some(Skip("automation chat paused")),
        Some("waiting") => Some(Skip("automation chat waiting for owner")),
        Some("busy") => Some(Skip("automation chat busy")),
        _ => None,
    }
}

fn unavailable(error: anyhow::Error) -> anyhow::Error {
    if builds::disconnected(&error) {
        Skip("automation chat unavailable").into()
    } else {
        error
    }
}

fn retire(shared: &Shared, chat: &mut Chat, active: Option<SessionRef>) -> Result<()> {
    if let Some(session) = &active {
        // Serialize the final idle check with the host's own admission machinery.
        #[derive(Deserialize)]
        struct Retirement {
            retired: bool,
            reason: Option<String>,
        }
        let result: Retirement = Client::for_session(session)?
            .request("retire_automation", json!({}))
            .map_err(unavailable)?;
        if !result.retired {
            if let Some(skip) = host_skip(result.reason.as_deref()) {
                return Err(skip.into());
            }
            return Err(refuse(
                result
                    .reason
                    .unwrap_or_else(|| "Pi refused automation retirement".into()),
                vec![],
            ));
        }
    }
    chat.meta.ended = true;
    chat.save()?;
    shared.publish();
    if let Some(session) = active {
        PiRunner::new(shared.chat_placement().as_ref()).stop(&session)?;
    }
    Ok(())
}

/// A single-use grant owned by this fenced RPC. The host can consume it first.
struct Permit(std::path::PathBuf);

impl Permit {
    fn issue(shared: &Shared) -> Result<(Self, String)> {
        use std::{fmt::Write as _, os::unix::fs::OpenOptionsExt as _};

        let mut bytes = [0u8; 16];
        getrandom::fill(&mut bytes).context("generate automation admission nonce")?;
        let mut nonce = String::with_capacity(32);
        for byte in bytes {
            write!(nonce, "{byte:02x}")?;
        }
        let dir = shared.root().join(crate::STATE_DIR).join("automation");
        ensure!(
            std::fs::symlink_metadata(&dir)?.is_dir(),
            "invalid automation state directory"
        );
        let path = dir.join(format!(".admit-{nonce}"));
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path)
            .context("create exclusive automation admission permit")?;
        Ok((Self(path), nonce))
    }
}

impl Drop for Permit {
    fn drop(&mut self) {
        // A failed unlink is independently retried on the next fence acquisition.
        let _ = std::fs::remove_file(&self.0);
    }
}

/// The scheduler holds its workspace fence through this admission.
pub(crate) fn deliver(
    shared: &Shared,
    rule: &str,
    policy: &str,
    chat: Option<&str>,
    input_id: &str,
    text: &str,
) -> Result<String> {
    let _lock = shared
        .chat
        .mutation
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    // Automation is itself explicit opt-in; it need not also enable the quick thread.
    let config = load_config(shared)?;
    let (profile, instructions) = saved(&config, rule)?;
    if crate::automation::effective(&config, rule)? != policy {
        return Err(refuse(
            "automation policy changed since firing was scheduled",
            vec![],
        ));
    }
    config.check_job(profile, corral_engine::config::Job::Automation)?;
    let resolved = config.resolve_profile(profile)?;
    let launch = launch_settings(&config, &resolved)?;
    if let Some(id) = chat {
        ensure!(number(id).is_some(), "invalid automation chat id");
        if lookup(shared, id)?.is_some_and(|chat| !belongs(&chat, rule)) {
            return Err(refuse(
                "chat does not belong to this automation rule",
                vec![],
            ));
        }
    }
    let mut current = None;
    if let Some(mut chat) = latest(shared, rule)?.filter(|chat| !chat.meta.ended) {
        let binding = chat
            .meta
            .automation
            .as_ref()
            .context("missing automation binding")?;
        if binding.stopped {
            return Err(Skip("automation chat stopped by owner").into());
        }
        let active = ready(shared, &chat)?;
        if matches(&chat, binding, profile, instructions, &launch) {
            current = Some((chat, active));
        } else {
            retire(shared, &mut chat, active)?;
        }
    }
    let (chat, active) = match current {
        Some(current) => current,
        None => (
            create(
                shared,
                false,
                None,
                profile.into(),
                serde_json::to_value(resolved).context("record automation chat profile")?,
                Some(Binding {
                    rule: rule.into(),
                    instructions: instructions.into(),
                    launch,
                    stopped: false,
                }),
            )?,
            None,
        ),
    };
    let session = match active {
        Some(session) => session,
        None => chat.start(shared, &config)?,
    };
    let client = Client::for_session(&session)?;
    let (permit, nonce) = Permit::issue(shared)?;
    let result = client.request("submit_automation_v2", json!({
        "nonce": nonce,
        "origin": corral_types::Origin::Auto, "busy_policy": "steer", "input_id": input_id, "text": text,
    }));
    drop(permit);
    let reply: SubmitReply = result.map_err(|error| {
        if error.is::<pi::PiRefusal>() {
            error
        } else {
            error.context(Unknown)
        }
    })?;
    if reply.disposition == Disposition::Rejected {
        if let Some(skip) = host_skip(reply.reason.as_deref()) {
            return Err(skip.into());
        }
        return Err(refuse(
            reply
                .reason
                .unwrap_or_else(|| "Pi rejected automation input".into()),
            vec![],
        ));
    }
    if reply.input.as_deref() != Some(input_id) || reply.disposition != Disposition::Started {
        return Err(Unknown.into());
    }
    shared.publish();
    Ok(chat.id())
}

#[cfg(test)]
#[path = "automation_tests.rs"]
mod tests;
