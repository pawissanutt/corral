//! Session details are host projections, with the host's own continuation tokens.
use anyhow::{Context, Result, ensure};
use corral_engine::{Engine, refuse};
use corral_protocol::detail::*;
use serde::{Deserialize, Serialize};
use serde_json::Map;

use super::{details, fingerprint};
use crate::{
    sessions::{
        self,
        acp::WORKBENCH_REQUIRED,
        forward::{HostCall, PartTooLarge, host_call, host_call_on, workbench_read},
    },
    state::Shared,
};

const PAGE_TOKEN_BYTES: usize = 128;
const BRIEF_PAGE_BYTES: usize = 40 * 1024;

#[derive(Default, Serialize)]
struct Args<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    after: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    job: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    comparison: Option<ChangesComparison>,
    #[serde(skip_serializing_if = "Option::is_none")]
    scope: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    path: Option<&'a str>,
}

#[derive(Deserialize, Serialize)]
struct Page<T> {
    #[serde(flatten)]
    body: T,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    next: Option<String>,
}

#[derive(Deserialize, Serialize)]
struct ChangeFile {
    path: String,
    patch: String,
    truncated: bool,
}

#[derive(Deserialize, Serialize)]
struct Events {
    #[serde(flatten)]
    body: SessionEventsPage,
    next: u64,
    more: bool,
}

/// What the engine's annotations may add to a host's bounded board part, keeping the whole
/// detail reply inside the CONTROL budget.
const ROUTE_ANNOTATION_BYTES: usize = 6 * 1024;
const ROUTE_REASON_CHARS: usize = 240;

/// Add the engine's route prediction to each proposed task and the menu it offers, so the
/// owner's confirmation shows the same decision a start would use. Within the budget, the menu
/// gives way first, then long reasons, then the routes; filing still checks every route.
fn annotate_routes(config: &corral_engine::Config, board: &mut BuildBoard) {
    let Some(plan) = &board.proposed else {
        return;
    };
    let budget = serde_json::to_vec(plan).map_or(0, |bytes| bytes.len()) + ROUTE_ANNOTATION_BYTES;
    let fits = |board: &BuildBoard| {
        board
            .proposed
            .as_ref()
            .and_then(|plan| serde_json::to_vec(plan).ok())
            .is_some_and(|plan| {
                plan.len()
                    + serde_json::to_vec(&board.routing_labels).map_or(usize::MAX, |m| m.len())
                    <= budget
            })
    };
    annotate(config, board);
    if fits(board) {
        return;
    }
    board.routing_labels = None;
    board.routing_omitted = true;
    let Some(plan) = &mut board.proposed else {
        return;
    };
    for task in &mut plan.tasks {
        if let Some(
            corral_types::WorkerRoutePreview::Blocked { reason }
            | corral_types::WorkerRoutePreview::Resolved { reason, .. },
        ) = &mut task.route
            && reason.chars().count() > ROUTE_REASON_CHARS
        {
            *reason = reason
                .chars()
                .take(ROUTE_REASON_CHARS)
                .chain(['…'])
                .collect();
        }
    }
    if !fits(board)
        && let Some(plan) = &mut board.proposed
    {
        for task in &mut plan.tasks {
            task.route = None;
        }
    }
}

fn annotate(config: &corral_engine::Config, board: &mut BuildBoard) {
    let Some(plan) = &mut board.proposed else {
        return;
    };
    board.routing_labels = config.routing_menu();
    for task in &mut plan.tasks {
        task.route = Some(config.draft_route_preview(&corral_engine::RouteDraft {
            title: task.title.clone(),
            project: task.project.clone().or_else(|| plan.project.clone()),
            kind: task.kind.clone(),
            size: task.size.clone(),
            difficulty: task.difficulty,
            tags: task.tags.clone(),
            profile: task.profile.clone(),
        }));
    }
}

fn read_part<R: serde::de::DeserializeOwned + Serialize>(
    shared: &Shared,
    id: &str,
    command: &str,
    args: impl Serialize,
    acp_workbench: bool,
) -> Result<R> {
    let session = sessions::resolve(shared, id)?;
    if session.acp.is_some() && workbench_read(command) && !acp_workbench {
        return Err(refuse(WORKBENCH_REQUIRED, vec![]));
    }
    host_call_on(&session, command, args, HostCall::Read)
}

pub(super) fn read(
    shared: &Shared,
    engine: &Engine,
    query: &DetailGet,
    acp_workbench: bool,
) -> Result<Option<DetailReply>> {
    let after = query.page.as_deref();
    let check_after = || {
        ensure!(
            after.is_none_or(|token| token.len() <= PAGE_TOKEN_BYTES),
            "invalid: session part page token exceeds its byte bound"
        );
        Ok::<(), anyhow::Error>(())
    };
    macro_rules! unpaged {
        ($id:expr, $method:literal, $args:expr, $body:path) => {{
            ensure!(
                after.is_none(),
                "invalid: this session part does not paginate"
            );
            (
                $body(read_part(shared, $id, $method, $args, acp_workbench)?),
                None,
            )
        }};
    }
    macro_rules! paged {
        ($id:expr, $method:literal, $args:expr, $convert:expr) => {{
            check_after()?;
            let Page { body, next } = read_part(shared, $id, $method, $args, acp_workbench)?;
            (($convert)(body), next)
        }};
    }
    let args = || Args {
        after,
        ..Args::default()
    };
    let (body, next) = match &query.target {
        DetailRef::SessionCards { id } => {
            check_after()?;
            let session = sessions::resolve(shared, id)?;
            let Page { mut body, next }: Page<SessionCards> =
                host_call_on(&session, "cards", args(), HostCall::Cards)?;
            body.cards.retain(|card| match &session.acp {
                Some(acp) => match card.kind {
                    CardKind::Permission => {
                        acp.permission_card(&card.id) && card.permission_choices().is_some()
                    }
                    CardKind::Question => acp_workbench && acp.valid_question_detail(card),
                    _ => false,
                },
                None => card.kind != CardKind::Permission,
            });
            (DetailBody::SessionCards(body), next)
        }
        DetailRef::SessionModels { id } => paged!(id, "models", args(), DetailBody::SessionModels),
        DetailRef::SessionChild { id, child } => {
            ensure!(
                after.is_none(),
                "invalid: this session part does not paginate"
            );
            let parent = sessions::resolve(shared, id)?;
            (
                DetailBody::SessionChild(sessions::children::detail(&parent, child)?),
                None,
            )
        }
        DetailRef::SessionJobs { id } => {
            unpaged!(id, "jobs", Map::new(), DetailBody::SessionJobs)
        }
        DetailRef::SessionJobOutput { id, job } => paged!(
            id,
            "job_output",
            Args {
                job: Some(job),
                ..args()
            },
            DetailBody::SessionJobOutput
        ),
        DetailRef::SessionChanges {
            id,
            comparison,
            scope,
        } => paged!(
            id,
            "changes",
            Args {
                comparison: Some(*comparison),
                scope: scope.as_deref(),
                ..args()
            },
            DetailBody::SessionChanges
        ),
        DetailRef::SessionChangeFile {
            id,
            comparison,
            scope,
            path,
        } => paged!(
            id,
            "change_file",
            Args {
                comparison: Some(*comparison),
                scope: scope.as_deref(),
                path: Some(path),
                ..args()
            },
            |ChangeFile {
                 path,
                 patch,
                 truncated,
             }| {
                DetailBody::SessionChangeFile(PatchPage {
                    path,
                    patch,
                    truncated,
                    candidate: None,
                    head: None,
                    base: None,
                    old_path: None,
                    project: None,
                })
            }
        ),
        DetailRef::SessionUsage { id } => {
            unpaged!(id, "usage", Map::new(), DetailBody::SessionUsage)
        }
        DetailRef::SessionContext { id } => {
            unpaged!(id, "context", Map::new(), DetailBody::SessionContext)
        }
        DetailRef::SessionPlan { id } => paged!(id, "plan", args(), DetailBody::SessionPlan),
        DetailRef::SessionEvents { id } => {
            check_after()?;
            events(shared, id, after)?
        }
        DetailRef::SessionCommands { id } => {
            unpaged!(id, "commands", Map::new(), DetailBody::SessionCommands)
        }
        DetailRef::BuildBoard { id } => {
            ensure!(
                after.is_none(),
                "invalid: this session part does not paginate"
            );
            let mut board: BuildBoard = host_call(shared, id, "board", Map::new(), HostCall::Read)?;
            annotate_routes(&engine.config, &mut board);
            (DetailBody::BuildBoard(board), None)
        }
        DetailRef::BuildPlanTask { id, key } => {
            check_after()?;
            let (page, next, etag) = board_plan_page(
                shared,
                &query.target,
                id,
                "board_plan_task",
                ("key", key),
                after,
            )?;
            return details::reply(
                query,
                engine.store.latest_seq()?,
                etag,
                DetailBody::BuildPlanTask(page),
                next,
            )
            .map(Some);
        }
        DetailRef::BuildPlanCard { id, card } => {
            check_after()?;
            let (page, next, etag) = board_plan_page(
                shared,
                &query.target,
                id,
                "board_plan_card",
                ("card", card),
                after,
            )?;
            return details::reply(
                query,
                engine.store.latest_seq()?,
                etag,
                DetailBody::BuildPlanTask(page),
                next,
            )
            .map(Some);
        }
        DetailRef::SessionPlanModeDoc { id, card } => {
            check_after()?;
            let (page, next, etag) = plan_mode_doc(shared, &query.target, id, card, after)?;
            return details::reply(
                query,
                engine.store.latest_seq()?,
                etag,
                DetailBody::SessionPlanModeDoc(page),
                next,
            )
            .map(Some);
        }
        DetailRef::BuildRecord { id } => {
            unpaged!(id, "record", Map::new(), DetailBody::BuildRecord)
        }
        _ => return Ok(None),
    };
    ensure!(
        next.as_ref()
            .is_none_or(|token| token.len() <= PAGE_TOKEN_BYTES),
        "Pi session part continuation exceeds its byte bound"
    );
    let etag = fingerprint(&(&query.target, after, &body, &next))?;
    details::reply(query, engine.store.latest_seq()?, etag, body, next).map(Some)
}

/// One byte range of a host text a board part pages: a proposed task's brief (`key`) or a
/// board-plan confirmation's whole text (`card`), each page's `key` naming it.
fn board_plan_page(
    shared: &Shared,
    target: &DetailRef,
    id: &str,
    method: &'static str,
    (field, key): (&'static str, &str),
    after: Option<&str>,
) -> Result<(BuildPlanTaskPage, Option<String>, String)> {
    let mut task = Map::new();
    task.insert(field.into(), key.into());
    if let Some(after) = after {
        task.insert("after".into(), after.into());
    }
    let previous = after
        .map(|token| brief_cursor(token).context("invalid: malformed board task brief cursor"))
        .transpose()?;
    let Page { body, next }: Page<BuildPlanTaskPage> =
        host_call(shared, id, method, task, HostCall::Read)?;
    ensure!(body.key == key, "invalid Pi board task brief range");
    let range = (body.body.len(), body.bytes, body.offset);
    // A cursor binds to the host's fingerprint of the whole brief. Only a complete
    // one-page brief has no cursor on either side, and can be fingerprinted directly.
    let etag = match brief_range("board task brief", range, previous, next.as_deref())? {
        Some(stamp) => fingerprint(&(target, body.bytes, stamp))?,
        None => fingerprint(&(target, &body.body))?,
    };
    Ok((body, next, etag))
}

fn plan_mode_doc(
    shared: &Shared,
    target: &DetailRef,
    id: &str,
    card: &str,
    after: Option<&str>,
) -> Result<(PlanModeDocPage, Option<String>, String)> {
    #[derive(Serialize)]
    struct Doc<'a> {
        card: &'a str,
        #[serde(skip_serializing_if = "Option::is_none")]
        after: Option<&'a str>,
    }
    let previous = after
        .map(|token| brief_cursor(token).context("invalid: malformed plan document cursor"))
        .transpose()?;
    let Page { body, next }: Page<PlanModeDocPage> = host_call(
        shared,
        id,
        "plan_mode_doc",
        Doc { card, after },
        HostCall::Read,
    )?;
    let range = (body.body.len(), body.bytes, body.offset);
    let head = (target, &body.title, body.revision);
    let etag = match brief_range("plan document", range, previous, next.as_deref())? {
        Some(stamp) => fingerprint(&(head, body.bytes, stamp))?,
        None => fingerprint(&(head, &body.body))?,
    };
    Ok((body, next, etag))
}

/// Checks one `(len, bytes, offset)` page against its cursors, returning their shared stamp.
fn brief_range<'a>(
    what: &str,
    (len, bytes, offset): (usize, u64, u64),
    previous: Option<(&'a str, u64)>,
    next: Option<&'a str>,
) -> Result<Option<&'a str>> {
    ensure!(len <= BRIEF_PAGE_BYTES, PartTooLarge);
    let end = offset.checked_add(len as u64);
    ensure!(
        offset == previous.map_or(0, |(_, offset)| offset)
            && end.is_some_and(|end| end <= bytes)
            && (offset < bytes || bytes == 0),
        "invalid Pi {what} range"
    );
    let following = next
        .map(|token| brief_cursor(token).with_context(|| format!("invalid Pi {what} continuation")))
        .transpose()?;
    if let Some((stamp, start)) = following {
        ensure!(
            Some(start) == end
                && start > offset
                && start < bytes
                && previous.is_none_or(|(prior, _)| prior == stamp),
            "invalid Pi {what} continuation"
        );
    } else {
        ensure!(end == Some(bytes), "incomplete Pi {what}");
    }
    Ok(previous.or(following).map(|(stamp, _)| stamp))
}

fn brief_cursor(token: &str) -> Option<(&str, u64)> {
    let (stamp, offset) = token.split_once('.')?;
    if stamp.len() != 22
        || !stamp
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        || offset.starts_with('0')
        || !offset.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    Some((stamp, offset.parse().ok()?))
}

fn events(shared: &Shared, id: &str, after: Option<&str>) -> Result<(DetailBody, Option<String>)> {
    #[derive(Serialize)]
    struct Since {
        seq: u64,
        detail: bool,
    }
    let seq = match after {
        Some(after) => {
            ensure!(
                after.bytes().all(|byte| byte.is_ascii_digit()),
                "invalid: session event cursor"
            );
            after.parse().context("invalid: session event cursor")?
        }
        None => 0,
    };
    let Events { body, next, more } = host_call(
        shared,
        id,
        "events_since",
        Since { seq, detail: true },
        HostCall::Read,
    )?;
    Ok((
        DetailBody::SessionEvents(body),
        more.then(|| next.to_string()),
    ))
}

#[cfg(test)]
mod tests {
    use corral_types::{TaskDifficulty, WorkerRoutePreview};

    use super::*;

    #[test]
    fn proposed_tasks_carry_the_engine_route_and_menu() {
        let config = corral_engine::Config::parse(
            r#"
[profiles.pi-opus]
harness = 'pi'
[profiles.pi-sonnet]
harness = 'pi'
[routing_labels.general]
description = 'General work'
[routing_labels.ui]
description = 'Interface work'
[[routing]]
label = 'ui'
difficulty = ['routine']
profile = 'pi-sonnet'
[[routing]]
label = 'ui'
profile = 'pi-opus'
"#,
        )
        .unwrap();
        let task = |key: &str, difficulty, tags: &[&str]| BoardTaskPlan {
            key: key.into(),
            project: None,
            title: "Wrap long owner questions".into(),
            kind: None,
            size: Some("s".into()),
            difficulty,
            tags: tags.iter().map(|tag| (*tag).into()).collect(),
            profile: None,
            depends: vec![],
            body: String::new(),
            body_bytes: 0,
            route: None,
        };
        let mut board = BuildBoard {
            tasks: vec![],
            proposed: Some(BoardPlan {
                title: "Plan".into(),
                project: None,
                why: String::new(),
                tasks: vec![
                    task("standard", Some(TaskDifficulty::Standard), &["ui", "bug"]),
                    task("routine", Some(TaskDifficulty::Routine), &["ui"]),
                    task("bug", None, &["bug"]),
                ],
            }),
            unavailable: None,
            routing_labels: None,
            routing_omitted: false,
        };
        let fresh = board.clone();
        annotate_routes(&config, &mut board);
        assert!(!board.routing_omitted);
        let routes = board
            .proposed
            .unwrap()
            .tasks
            .into_iter()
            .map(|task| task.route.unwrap())
            .collect::<Vec<_>>();
        assert!(
            matches!(&routes[0], WorkerRoutePreview::Resolved { profile, .. } if profile == "pi-opus")
        );
        assert!(
            matches!(&routes[1], WorkerRoutePreview::Resolved { profile, .. } if profile == "pi-sonnet")
        );
        assert!(
            matches!(&routes[2], WorkerRoutePreview::Blocked { reason } if reason.contains("missing routing label"))
        );
        assert_eq!(board.routing_labels.unwrap().len(), 2);

        // A valid menu too large for the reply is left out, and the reply says so: the owner
        // reads it whole from the confirmation's text instead.
        let menu: String = (0..8)
            .map(|n| {
                format!(
                    "[routing_labels.l{n}]\ndescription = '{}'\n",
                    "d".repeat(1200)
                )
            })
            .collect();
        let large = corral_engine::Config::parse(&format!(
            "[profiles.pi-opus]\nharness = 'pi'\n[routing_labels.general]\ndescription = 'General'\n{menu}"
        ))
        .unwrap();
        let mut bounded = fresh.clone();
        annotate_routes(&large, &mut bounded);
        assert!(bounded.routing_omitted && bounded.routing_labels.is_none());
        let added =
            serde_json::to_vec(&bounded).unwrap().len() - serde_json::to_vec(&fresh).unwrap().len();
        assert!(added <= ROUTE_ANNOTATION_BYTES, "{added}");
    }
}
