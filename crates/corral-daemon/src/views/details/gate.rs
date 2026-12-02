use super::*;

/// Observe process liveness outside a SQLite snapshot: reconciliation may commit.
pub(super) fn read(
    engine: &Engine,
    query: &DetailGet,
    task: &str,
    attempt: &str,
    before: Option<u64>,
) -> Result<DetailReply> {
    ensure!(
        query.page.is_none(),
        "invalid: gate output uses the before offset"
    );
    let page = engine
        .gate_attempt_page(task, attempt, before)?
        .ok_or(NotFound("gate attempt not found"))?;
    let seq = engine.store.latest_seq()?;
    let etag = fingerprint(&(&query.target, &page))?;
    reply(query, seq, etag, DetailBody::GateAttempt(page), None)
}

pub(super) fn task_or_plan(
    engine: &Engine,
    query: &DetailGet,
    omit_kind: Option<EventKind>,
) -> Result<DetailReply> {
    let (seq, mut model) = engine.store.read_snapshot(|| {
        Ok((
            engine.store.latest_seq()?,
            body(engine, &query.target, omit_kind)?,
        ))
    })?;
    let stable = fingerprint(&(&query.target, &model))?;
    let attempts = match &mut model {
        DetailBody::Task(model) => {
            model.gate_attempt = engine.latest_gate_attempt(&model.task.id)?;
            model.gate_attempt.iter().collect::<Vec<_>>()
        }
        DetailBody::Plan(model) => {
            if let Some(rows) = &mut model.child_rows {
                rows::observe_gate_attempts(engine, rows)?;
            }
            model
                .child_rows
                .iter()
                .flatten()
                .filter_map(|row| row.gate_attempt.as_ref())
                .collect()
        }
        _ => Vec::new(),
    };
    // A heartbeat or log write must not invalidate an in-progress task/plan page walk.
    // Conditional live readers use the dedicated GateAttempt detail's full observation.
    let lifecycle: Vec<_> = attempts
        .iter()
        .map(|a| {
            (
                &a.id,
                a.state,
                a.step,
                a.command_started,
                a.command_deadline,
                a.cleanup_pending,
                a.can_cancel,
                a.finished,
            )
        })
        .collect();
    let etag = fingerprint(&(stable, lifecycle))?;
    paginate_reply(query, seq, etag, model)
}
