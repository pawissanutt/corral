//! The owner's Inbox (`corral_types::inbox`): a thin durable index over explicit handoffs
//! and the engine's own required actions (task blocks), keeping their outcomes after the
//! live item is gone. Questions open and close with the task's block in the same
//! transaction, so Needs Me and Inbox read one underlying action.
use std::collections::BTreeMap;

use anyhow::{Context, Result};
use corral_types::{
    Actor, Blocked, EventKind, Next,
    inbox::{
        APPROVAL_SUMMARY, INBOX_ARTIFACTS_MAX, INBOX_KEY_MAX, INBOX_SUMMARY_MAX, INBOX_TITLE_MAX,
        InboxAttempt, InboxCard, InboxItem, InboxKind, InboxOutcome, InboxResolution, InboxView,
        NewHandoff, bounded,
    },
};
use jiff::Timestamp;
use rusqlite::{OptionalExtension, params};
use sha2::{Digest, Sha256};

use crate::{
    Engine,
    error::refuse,
    store::{Store, documents, encode},
};

#[path = "inbox_cards.rs"]
mod cards;
pub use cards::{AttemptEnd, CardScope, SessionCard, SessionSeen};

pub(crate) const SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS inbox (
        seq INTEGER PRIMARY KEY AUTOINCREMENT,
        source TEXT NOT NULL UNIQUE,
        kind TEXT NOT NULL,
        project TEXT,
        task TEXT,
        open INTEGER NOT NULL,
        unread INTEGER NOT NULL,
        resolved INTEGER,
        hash TEXT,
        search TEXT NOT NULL DEFAULT '',
        changed INTEGER NOT NULL DEFAULT 0,
        card_session TEXT,
        card TEXT,
        document TEXT NOT NULL);
    CREATE INDEX IF NOT EXISTS inbox_task_open ON inbox(task, open);
    CREATE INDEX IF NOT EXISTS inbox_project ON inbox(project, open, unread);
    CREATE INDEX IF NOT EXISTS inbox_open ON inbox(open, kind);";

/// Bring an Inbox table made before its card columns up to `SCHEMA`, then index them.
pub(crate) fn upgrade(connection: &rusqlite::Connection) -> Result<()> {
    for column in ["card_session", "card"] {
        let present: bool = connection
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM pragma_table_info('inbox') WHERE name=?1)",
                [column],
                |row| row.get(0),
            )
            .context("read inbox columns")?;
        if !present {
            connection
                .execute_batch(&format!("ALTER TABLE inbox ADD COLUMN {column} TEXT"))
                .context("add inbox card column")?;
        }
    }
    connection
        .execute_batch("CREATE INDEX IF NOT EXISTS inbox_card ON inbox(card_session, card, open)")
        .context("index inbox cards")
}

/// What a backfilled worker question keeps in place of its words.
const LEGACY_SUMMARY: &str =
    "The worker asked a question before this Inbox existed; read it on the task or its session.";

/// The most rows one Inbox read returns.
pub const INBOX_LIST_MAX: usize = 200;

/// Per project: (items in To review, unread items, the latest change to any of its items).
pub type InboxCounts = BTreeMap<String, (u64, u64, u64)>;

// Unrestricted reads must also work on old read-only stores without the card column.
fn card_column(excluded_prefix: Option<&str>) -> &'static str {
    if excluded_prefix.is_some() {
        "card"
    } else {
        "NULL"
    }
}

impl Store {
    fn has_inbox(&self) -> Result<bool> {
        self.connection
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM main.sqlite_schema WHERE type='table' AND name='inbox')",
                [],
                |row| row.get(0),
            )
            .context("check for inbox table")
    }

    pub(crate) fn insert_inbox(&self, item: &mut InboxItem, hash: Option<&str>) -> Result<()> {
        self.connection
            .execute(
                "INSERT INTO inbox(source,kind,project,task,open,unread,hash,card_session,card,document)
                 VALUES(?1,?2,?3,?4,1,1,?5,?6,?7,'{}')",
                params![
                    item.source,
                    item.kind.as_str(),
                    item.project,
                    item.task,
                    hash,
                    item.card.as_ref().map(|card| &card.session),
                    item.card.as_ref().map(|card| &card.id)
                ],
            )
            .context("insert inbox item")?;
        item.id = format!("I-{}", self.connection.last_insert_rowid());
        self.write_inbox(item)
    }

    pub(crate) fn write_inbox(&self, item: &InboxItem) -> Result<()> {
        let seq = seq_of(&item.id)?;
        self.connection
            .execute(
                "UPDATE inbox SET open=?2,unread=?3,resolved=?4,search=?5,document=?6,
                   changed=MAX(changed+1, ?7) WHERE seq=?1",
                params![
                    seq,
                    item.open(),
                    item.read.is_none(),
                    // Whole nanoseconds sort exactly; a timestamp's text varies in precision.
                    item.outcome.as_ref().map(|outcome| {
                        i64::try_from(outcome.at.as_nanosecond()).unwrap_or(i64::MAX)
                    }),
                    search_text(item),
                    encode(item)?,
                    i64::try_from(Timestamp::now().as_nanosecond()).unwrap_or(i64::MAX)
                ],
            )
            .context("update inbox item")?;
        Ok(())
    }

    pub fn inbox_item(&self, id: &str) -> Result<Option<InboxItem>> {
        if !self.has_inbox()? {
            return Ok(None);
        }
        let Ok(seq) = seq_of(id) else {
            return Ok(None);
        };
        self.connection
            .query_row("SELECT document FROM inbox WHERE seq=?1", [seq], |row| {
                row.get::<_, String>(0)
            })
            .optional()
            .context("read inbox item")?
            .map(|document| serde_json::from_str(&document).context("decode inbox item"))
            .transpose()
    }

    /// The handoff first created under `key`, when the request matches it; a different
    /// request under the same key is refused.
    fn handoff_by_key(&self, key: &str, hash: &str) -> Result<Option<InboxItem>> {
        let existing: Option<(i64, Option<String>)> = self
            .connection
            .query_row(
                "SELECT seq, hash FROM inbox WHERE source=?1",
                [format!("handoff:{key}")],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()
            .context("read handoff by key")?;
        let Some((seq, stored)) = existing else {
            return Ok(None);
        };
        if stored.as_deref() != Some(hash) {
            return Err(refuse(
                format!("handoff key {key} was already used for a different handoff"),
                vec![],
            ));
        }
        self.require_inbox(&format!("I-{seq}")).map(Some)
    }

    pub(crate) fn require_inbox(&self, id: &str) -> Result<InboxItem> {
        self.inbox_item(id)?.ok_or_else(|| {
            refuse(
                format!("inbox item {id} does not exist; use corral inbox list"),
                vec![],
            )
        })
    }

    /// One Inbox list, newest first (History by resolution time), every word matching
    /// case-insensitively somewhere in the item.
    pub fn inbox_items(
        &self,
        view: InboxView,
        project: Option<&str>,
        words: Option<&str>,
        limit: usize,
    ) -> Result<Vec<InboxItem>> {
        self.inbox_items_excluding_card_prefix(view, project, words, limit, None)
    }

    /// An Inbox list that omits card ids starting with `excluded_prefix` before search or
    /// limiting the result. Items without a card are always eligible.
    pub fn inbox_items_excluding_card_prefix(
        &self,
        view: InboxView,
        project: Option<&str>,
        words: Option<&str>,
        limit: usize,
        excluded_prefix: Option<&str>,
    ) -> Result<Vec<InboxItem>> {
        if !self.has_inbox()? {
            return Ok(Vec::new());
        }
        let words: Vec<String> = words
            .unwrap_or_default()
            .split_whitespace()
            .map(str::to_lowercase)
            .collect();
        let order = match view {
            InboxView::ToReview => "open=1 ORDER BY seq DESC",
            InboxView::History => "open=0 ORDER BY resolved DESC, seq DESC",
        };
        let card = card_column(excluded_prefix);
        let sql = format!(
            "SELECT document FROM inbox WHERE (?1 IS NULL OR project=?1)
               AND instr({card}, ?4) IS NOT 1
               AND NOT EXISTS (SELECT 1 FROM json_each(?2) AS word
                               WHERE instr(search, word.value) = 0)
               AND {order} LIMIT ?3"
        );
        let mut statement = self
            .connection
            .prepare(&sql)
            .context("prepare inbox list")?;
        documents(
            &mut statement,
            params![
                project,
                encode(&words)?,
                limit.min(INBOX_LIST_MAX) as i64,
                excluded_prefix
            ],
        )
    }

    pub fn inbox_counts(&self) -> Result<InboxCounts> {
        self.inbox_counts_excluding_card_prefix(None)
    }

    /// Aggregate only visible items, including when choosing each project's latest change.
    pub fn inbox_counts_excluding_card_prefix(
        &self,
        excluded_prefix: Option<&str>,
    ) -> Result<InboxCounts> {
        if !self.has_inbox()? {
            return Ok(InboxCounts::new());
        }
        let card = card_column(excluded_prefix);
        let mut statement = self
            .connection
            .prepare_cached(&format!(
                "SELECT project, SUM(open), SUM(unread), MAX(changed) FROM inbox
                 WHERE project IS NOT NULL AND instr({card}, ?1) IS NOT 1 GROUP BY project"
            ))
            .context("prepare inbox counts")?;
        let rows = statement
            .query_map([excluded_prefix], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    (
                        row.get::<_, i64>(1)? as u64,
                        row.get::<_, i64>(2)? as u64,
                        row.get::<_, i64>(3)? as u64,
                    ),
                ))
            })
            .context("count inbox items")?;
        rows.collect::<rusqlite::Result<_>>()
            .context("read inbox counts")
    }

    fn open_questions(&self, task: &str) -> Result<Vec<InboxItem>> {
        if !self.has_inbox()? {
            return Ok(Vec::new());
        }
        let mut statement = self
            .connection
            .prepare_cached(
                "SELECT document FROM inbox WHERE task=?1 AND open=1 AND kind='question'
                   AND substr(source,1,8)='blocked:' ORDER BY seq",
            )
            .context("prepare open inbox questions")?;
        documents(&mut statement, [task])
    }

    /// Open the question for a block just recorded as event `seq`; any earlier open
    /// question on the task is superseded by it. `card` binds it to the host's own card.
    pub(crate) fn open_question(
        &self,
        task: &corral_types::Task,
        run: Option<&str>,
        seq: u64,
        blocked: &Blocked,
        actor: Actor,
        card: Option<InboxCard>,
    ) -> Result<()> {
        let now = Timestamp::now();
        self.resolve_questions(
            &task.id,
            InboxResolution::Superseded,
            actor,
            Some(seq),
            None,
        )?;
        let mut item = InboxItem {
            id: String::new(),
            kind: InboxKind::Question,
            source: format!("blocked:{seq}"),
            project: task.project.clone(),
            task: Some(task.id.clone()),
            run: run.map(str::to_owned),
            title: bounded(
                &format!("{}: {}", task.title, blocked.reason),
                INBOX_TITLE_MAX,
            ),
            // The block's own words (a worker's question, a gate line); its next steps and
            // any payload they carry stay on the task. An approval keeps only what it is.
            summary: if card.as_ref().is_some_and(|card| card.approval) {
                Some(APPROVAL_SUMMARY.to_owned())
            } else {
                blocked
                    .detail
                    .as_deref()
                    .map(|detail| bounded(detail, INBOX_SUMMARY_MAX))
                    .filter(|detail| !detail.is_empty())
            },
            artifacts: Vec::new(),
            from: actor,
            attempt: None,
            created: now,
            read: None,
            outcome: None,
            card,
            placement: None,
        };
        self.insert_inbox(&mut item, None)
    }

    /// Close every open question on `task` with one outcome.
    pub(crate) fn resolve_questions(
        &self,
        task: &str,
        resolution: InboxResolution,
        by: Actor,
        seq: Option<u64>,
        note: Option<&str>,
    ) -> Result<()> {
        for mut item in self.open_questions(task)? {
            item.outcome = Some(InboxOutcome {
                resolution,
                at: Timestamp::now(),
                by,
                seq,
                note: note
                    .map(|note| bounded(note, INBOX_SUMMARY_MAX))
                    .filter(|note| !note.is_empty()),
                placement: None,
            });
            self.write_inbox(&item)?;
        }
        Ok(())
    }

    /// Close every open question whose task is no longer Blocked, by the latest event since
    /// its block that settled it. `Store::transaction` calls this just before it commits, when
    /// all of the operation's events are written, so the order in which a path appends its
    /// events and updates the task cannot mislabel the outcome or leave a stale action.
    pub(crate) fn settle_questions(&self) -> Result<()> {
        if !self.has_inbox()? {
            return Ok(());
        }
        let mut statement = self
            .connection
            .prepare_cached(
                "SELECT i.task, MIN(CAST(substr(i.source, 9) AS INTEGER)) FROM inbox i
                   JOIN tasks t ON t.id=i.task
                 WHERE i.open=1 AND i.kind='question' AND t.status!='blocked'
                   AND substr(i.source,1,8)='blocked:'
                 GROUP BY i.task",
            )
            .context("prepare settled inbox questions")?;
        let settled: Vec<(String, i64)> = statement
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
            .context("find settled inbox questions")?
            .collect::<rusqlite::Result<_>>()
            .context("read settled inbox questions")?;
        for (task, since) in settled {
            let latest: Option<(i64, String, String)> = self
                .connection
                .query_row(
                    "SELECT seq, kind, actor FROM events WHERE task=?1 AND seq>?2
                       AND kind IN ('replied','resumed','dispatched','stopped','dropped','moved','landed','reopened','done')
                     ORDER BY seq DESC LIMIT 1",
                    params![task, since],
                    |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
                )
                .optional()
                .context("read the event that settled a block")?;
            let (seq, resolution, by) = match latest {
                Some((seq, kind, actor)) => (
                    Some(seq as u64),
                    match kind.as_str() {
                        k if k == EventKind::Replied.as_str() => InboxResolution::Answered,
                        k if k == EventKind::Resumed.as_str() => InboxResolution::Resumed,
                        k if k == EventKind::Dispatched.as_str() => InboxResolution::Retried,
                        k if k == EventKind::Stopped.as_str() => InboxResolution::Stopped,
                        k if k == EventKind::Dropped.as_str() => InboxResolution::Dropped,
                        _ => InboxResolution::Cleared,
                    },
                    serde_json::from_str(&actor).unwrap_or(Actor::Auto),
                ),
                None => (None, InboxResolution::Cleared, Actor::Auto),
            };
            self.resolve_questions(&task, resolution, by, seq, None)?;
        }
        Ok(())
    }

    /// Blocked tasks recorded before the Inbox existed get their open question once. Candidates
    /// are chosen and opened under one write lock, so a concurrent reply or newer block cannot
    /// be overtaken by a stale question.
    pub(crate) fn backfill_questions(&self) -> Result<()> {
        const CANDIDATES: &str = "SELECT t.document, (SELECT MAX(e.seq) FROM events e WHERE e.task=t.id AND e.kind='blocked')
             FROM tasks t WHERE t.status='blocked'
               AND NOT EXISTS (SELECT 1 FROM inbox i WHERE i.task=t.id AND i.open=1 AND i.kind='question'
                               AND substr(i.source,1,8)='blocked:')";
        let any: bool = self
            .connection
            .query_row(&format!("SELECT EXISTS({CANDIDATES})"), [], |row| {
                row.get(0)
            })
            .context("look for blocked tasks without an inbox question")?;
        if !any {
            return Ok(());
        }
        self.transaction(|store| {
            let mut statement = store
                .connection
                .prepare(CANDIDATES)
                .context("prepare inbox backfill")?;
            let rows: Vec<(String, Option<i64>)> = statement
                .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
                .context("find blocked tasks without an inbox question")?
                .collect::<rusqlite::Result<_>>()
                .context("read blocked tasks without an inbox question")?;
            for (document, seq) in rows {
                let task: corral_types::Task =
                    serde_json::from_str(&document).context("decode blocked task")?;
                let (Some(blocked), Some(seq)) = (task.blocked.as_ref(), seq) else {
                    continue;
                };
                // A worker's words recorded before approvals were told apart may be one's
                // command or file preview: keep what the block is, not what it said.
                let redacted;
                let blocked = if blocked.reason == crate::review::WORKER_BLOCKED {
                    redacted = Blocked {
                        detail: Some(LEGACY_SUMMARY.to_owned()),
                        ..blocked.clone()
                    };
                    &redacted
                } else {
                    blocked
                };
                let exists: bool = store
                    .connection
                    .query_row(
                        "SELECT EXISTS(SELECT 1 FROM inbox WHERE source=?1)",
                        [format!("blocked:{seq}")],
                        |row| row.get(0),
                    )
                    .context("check backfilled block")?;
                if !exists {
                    store.open_question(&task, None, seq as u64, blocked, Actor::Auto, None)?;
                }
            }
            Ok(())
        })
    }
}

impl Engine {
    pub fn inbox_handoff(&self, handoff: NewHandoff) -> Result<InboxItem> {
        let title = bounded(&handoff.title, INBOX_TITLE_MAX);
        if title.is_empty() {
            return Err(refuse("a handoff needs a title", vec![]));
        }
        if handoff.artifacts.len() > INBOX_ARTIFACTS_MAX {
            return Err(refuse(
                format!("a handoff links at most {INBOX_ARTIFACTS_MAX} artifacts"),
                vec![],
            ));
        }
        if let Some(key) = &handoff.key
            && (key.is_empty()
                || key.len() > INBOX_KEY_MAX
                || !key
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.')))
        {
            return Err(refuse(
                format!("a handoff key is 1-{INBOX_KEY_MAX} letters, digits, '-', '_' or '.'"),
                vec![],
            ));
        }
        // The request as given, in full: clipping or validation must not make two different
        // handoffs look alike, or a retry look different.
        let hash = {
            let mut digest = Sha256::new();
            digest.update(encode(&(
                handoff.project.as_deref().map(str::trim),
                handoff.task.as_deref().map(str::trim),
                handoff.title.trim(),
                handoff.summary.as_deref().map(str::trim),
                &handoff.artifacts,
            ))?);
            format!("{:x}", digest.finalize())
        };
        self.store.transaction(|store| {
            // A retry returns its first item even if its task or project has moved on since.
            if let Some(key) = &handoff.key
                && let Some(item) = store.handoff_by_key(key, &hash)?
            {
                return Ok(item);
            }
            let task = handoff
                .task
                .as_deref()
                .map(|id| store.require_task(id))
                .transpose()?;
            let project = handoff
                .project
                .clone()
                .or_else(|| task.as_ref().and_then(|task| task.project.clone()))
                .ok_or_else(|| {
                    refuse("a handoff needs a project (-p) or a task with one", vec![])
                })?;
            if !self.config.projects.contains_key(&project) {
                return Err(refuse(format!("unknown project {project:?}"), vec![]));
            }
            if let Some(task) = &task
                && task.project.as_deref().is_some_and(|own| own != project)
            {
                return Err(refuse(
                    format!("task {} belongs to another project", task.id),
                    vec![],
                ));
            }
            let mut artifacts = Vec::with_capacity(handoff.artifacts.len());
            for reference in &handoff.artifacts {
                let Some(artifact) = store.get_artifact(reference)? else {
                    return Err(refuse(
                        format!("artifact {reference} does not exist; use corral artifact list"),
                        vec![],
                    ));
                };
                let canonical = artifact.reference();
                if !artifacts.contains(&canonical) {
                    artifacts.push(canonical);
                }
            }
            let summary = handoff
                .summary
                .as_deref()
                .map(|summary| bounded(summary, INBOX_SUMMARY_MAX))
                .filter(|summary| !summary.is_empty());
            let key = match &handoff.key {
                Some(key) => key.clone(),
                None => {
                    let mut digest = Sha256::new();
                    digest.update(hash.as_bytes());
                    digest.update(Timestamp::now().as_nanosecond().to_le_bytes());
                    digest.update(std::process::id().to_le_bytes());
                    format!("{:x}", digest.finalize())[..32].to_owned()
                }
            };
            let source = format!("handoff:{key}");
            let mut item = InboxItem {
                id: String::new(),
                kind: InboxKind::Handoff,
                source,
                project: Some(project),
                task: task.as_ref().map(|task| task.id.clone()),
                run: None,
                title,
                summary,
                artifacts,
                from: self.actor,
                attempt: None,
                created: Timestamp::now(),
                read: None,
                outcome: None,
                card: None,
                placement: None,
            };
            store.insert_inbox(&mut item, Some(&hash))?;
            Ok(item)
        })
    }

    pub fn inbox_read(&self, id: &str, read: bool) -> Result<InboxItem> {
        self.require_owner("marking an Inbox item read")?;
        self.store.transaction(|store| {
            let mut item = store.require_inbox(id)?;
            if item.read.is_some() != read {
                item.read = read.then(Timestamp::now);
                store.write_inbox(&item)?;
            }
            Ok(item)
        })
    }

    /// Acknowledge a handoff. Acknowledging never answers a question: the owner answers it
    /// through its task's own steps, which the refusal names.
    pub fn inbox_acknowledge(&self, id: &str) -> Result<InboxItem> {
        self.require_owner("acknowledging a handoff")?;
        self.store.transaction(|store| {
            let mut item = store.require_inbox(id)?;
            if item.kind == InboxKind::DocumentPlacement {
                return Err(refuse(
                    format!("{id} is a document placement: accept, redirect or dismiss it in the Inbox"),
                    vec![],
                ));
            }
            if item.kind != InboxKind::Handoff {
                let next: Vec<Next> = item
                    .task
                    .as_deref()
                    .map(|task| store.get_task(task))
                    .transpose()?
                    .flatten()
                    .and_then(|task| task.blocked)
                    .map(|blocked| blocked.next)
                    .unwrap_or_default();
                return Err(refuse(
                    format!("{id} is a required action: answer it through its task, not by acknowledging it"),
                    next,
                ));
            }
            if item.open() {
                item.outcome = Some(InboxOutcome {
                    resolution: InboxResolution::Acknowledged,
                    at: Timestamp::now(),
                    by: self.actor,
                    seq: None,
                    note: None,
                    placement: None,
                });
                store.write_inbox(&item)?;
            }
            Ok(item)
        })
    }

    /// Only the owner may read or resolve Inbox items; agents can bring them to the Inbox.
    pub(crate) fn require_owner(&self, action: &str) -> Result<()> {
        if self.actor != Actor::Owner {
            return Err(refuse(format!("{action} is the owner's"), vec![]));
        }
        Ok(())
    }
}

/// What a search matches: the item's shown words, outcome and note included, lowercased so
/// every word matches case-insensitively beyond ASCII.
fn search_text(item: &InboxItem) -> String {
    let outcome = item.outcome.as_ref();
    [
        Some(item.id.as_str()),
        Some(item.kind.as_str()),
        Some(item.source.as_str()),
        item.project.as_deref(),
        item.task.as_deref(),
        item.run.as_deref(),
        Some(item.title.as_str()),
        item.summary.as_deref(),
        outcome.map(|outcome| outcome.resolution.as_str()),
        outcome.and_then(|outcome| outcome.note.as_deref()),
        outcome
            .and_then(|outcome| outcome.placement.as_ref())
            .map(|result| result.document.as_str()),
        outcome
            .and_then(|outcome| outcome.placement.as_ref())
            .map(|result| result.title.as_str()),
    ]
    .into_iter()
    .flatten()
    .chain(item.artifacts.iter().map(String::as_str))
    .chain(
        item.placement
            .iter()
            .flat_map(|target| target.search_words()),
    )
    .chain(
        outcome
            .and_then(|outcome| outcome.placement.as_ref())
            .into_iter()
            .flat_map(|result| {
                result
                    .path
                    .iter()
                    .flat_map(|folder| [folder.id.as_str(), folder.name.as_str()])
            }),
    )
    .collect::<Vec<_>>()
    .join("\n")
    .to_lowercase()
}

fn seq_of(id: &str) -> Result<i64> {
    id.strip_prefix("I-")
        .and_then(|seq| seq.parse().ok())
        .ok_or_else(|| refuse(format!("inbox item IDs look like I-12, not {id:?}"), vec![]))
}
