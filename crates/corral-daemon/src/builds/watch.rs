//! Read-only Build watch resolution: a Pi host can prove its identity and return both rings
//! on one connection. Other callers keep the standalone Build lifecycle resolution.
use super::{Hello, Path, PathBuf, Result, Session, Shared, disconnected, ensure, probe};
use corral_engine::runner::pi::PiRefusal;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::json;

#[derive(Deserialize)]
struct WatchHello {
    #[serde(flatten)]
    hello: Hello,
    #[serde(default)]
    watch_since: bool,
}

#[derive(Deserialize)]
struct WatchReply<L, R> {
    hello: Hello,
    instance: String,
    lifecycle: L,
    live: R,
}

pub(crate) struct WatchRings<L, R> {
    pub instance: String,
    pub lifecycle: L,
    pub live: R,
}

pub(crate) fn resolve_watch<L: DeserializeOwned, R: DeserializeOwned, A: Serialize>(
    shared: &Shared,
    id: &str,
    legacy_socket: &mut Option<PathBuf>,
    args: impl FnOnce(&Path) -> A,
) -> Result<(Session, Option<WatchRings<L, R>>)> {
    let build = super::require(shared, id)?;
    if let Some(session) = build.acp_session() {
        return Ok((session, None));
    }
    let mut rings = None;
    let observed = (|| {
        let socket = build.socket(shared)?;
        if legacy_socket.as_deref() == Some(socket.as_ref()) {
            // Still validate identity every pass. The same path may now serve a newer host.
            match probe::<WatchHello>(&socket, "hello", json!({})) {
                Ok(hello) if hello.watch_since => {
                    if build.observe(&socket, Ok(hello.hello))?.is_none() {
                        return Ok(None);
                    }
                }
                legacy => return build.observe(&socket, legacy.map(|hello| hello.hello)),
            }
        }
        let reply: WatchReply<L, R> = match probe(&socket, "watch_since", args(&socket)) {
            Ok(reply) => reply,
            Err(error) if disconnected(&error) => return Ok(None),
            Err(error)
                if error
                    .downcast_ref::<PiRefusal>()
                    .is_some_and(|refusal| refusal.code == "unknown_command") =>
            {
                *legacy_socket = Some(socket.clone().into_owned());
                return build.observe(&socket, probe(&socket, "hello", json!({})));
            }
            Err(error) => return Err(error),
        };
        *legacy_socket = None;
        let observed = build.observe(&socket, Ok(reply.hello))?;
        if observed.is_some() {
            ensure!(
                !reply.instance.is_empty() && reply.instance.len() <= 128,
                "invalid Pi watch instance"
            );
            rings = Some(WatchRings {
                instance: reply.instance,
                lifecycle: reply.lifecycle,
                live: reply.live,
            });
        }
        Ok(observed)
    })();
    Ok((build.resolve_pi(observed), rings))
}
