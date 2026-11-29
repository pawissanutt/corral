//! Manual compaction can outlast many connection-loop turns.

use std::{
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
        mpsc::{self, Receiver, TryRecvError},
    },
    thread,
};

use anyhow::{Context, Result};
use corral_protocol::{
    rpc::ErrorCode,
    session_host::{SessionActionDone, SessionActionRequest},
};
use serde_json::Value;

use crate::{conn::Conn, sessions::forward, state::Shared, wake::Waker};

use super::{Failure, respond};

// A host exchange may still be running after its client disconnects. Bound these
// exchanges independently of the connection count and of ordinary daemon operations.
const MAX_RUNNING: usize = crate::server::MAX_CONNECTIONS;
static RUNNING: AtomicUsize = AtomicUsize::new(0);

struct Permit;

impl Permit {
    fn acquire() -> Option<Self> {
        RUNNING
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |n| {
                (n < MAX_RUNNING).then_some(n + 1)
            })
            .ok()
            .map(|_| Self)
    }
}

impl Drop for Permit {
    fn drop(&mut self) {
        RUNNING.fetch_sub(1, Ordering::Relaxed);
    }
}

#[derive(Default)]
pub(crate) struct Pending(Option<(Value, Receiver<Result<SessionActionDone>>)>);

impl Pending {
    pub(super) fn start(
        &mut self,
        shared: &Arc<Shared>,
        waker: Arc<Waker>,
        id: Value,
        request: SessionActionRequest,
    ) -> Result<(), Failure> {
        let busy = || Failure::new(ErrorCode::Busy, "a compaction request is already pending");
        if self.0.is_some() || shared.lock().stop {
            return Err(busy());
        }
        let permit = Permit::acquire().ok_or_else(busy)?;
        let (send, receive) = mpsc::sync_channel(1);
        let shared = Arc::clone(shared);
        thread::Builder::new()
            .name("corrald-compact".into())
            .spawn(move || {
                let result = forward::action(&shared, request);
                drop(permit);
                let _ = send.send(result);
                waker.wake();
            })
            .context("start compaction worker")?;
        self.0 = Some((id, receive));
        Ok(())
    }

    pub(crate) fn flush(&mut self, conn: &mut dyn Conn) -> Result<()> {
        let Some((id, receive)) = self.0.take() else {
            return Ok(());
        };
        match receive.try_recv() {
            Ok(result) => respond(conn, id, result.map_err(Into::into)),
            Err(TryRecvError::Disconnected) => respond::<()>(
                conn,
                id,
                Err(Failure::new(
                    ErrorCode::Internal,
                    "compaction worker stopped without replying",
                )),
            ),
            Err(TryRecvError::Empty) => {
                self.0 = Some((id, receive));
                Ok(())
            }
        }
    }
}
