//! Questions a session host holds as live cards. A task run's question is the task's block
//! bound to its card; a chat's or build's question is an item of its own (`card:<session>/<id>`).
//! Either is answered only through the card operation the host authorizes, and keeps one
//! outcome: the answer that operation confirmed, or how the session moved on without it.
use super::*;

/// A question a chat or build host shows now.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SessionCard {
    pub session: String,
    pub card: String,
    pub approval: bool,
    pub project: Option<String>,
    pub task: Option<String>,
    pub title: String,
    pub summary: Option<String>,
}

/// What one pass over the sessions' cards changes.
#[derive(Default)]
struct CardChanges<'a> {
    /// Open items whose card the session no longer holds.
    gone: Vec<InboxItem>,
    /// Cards held without an item.
    new: Vec<&'a SessionCard>,
    /// Items a pass closed as gone whose card the session still holds.
    back: Vec<InboxItem>,
}

impl CardChanges<'_> {
    fn is_empty(&self) -> bool {
        self.gone.is_empty() && self.new.is_empty() && self.back.is_empty()
    }
}

/// The task a run's session names (`T-12_R1`), if it is one.
fn run_task(session: &str) -> Option<&str> {
    let (task, run) = session.split_once('_')?;
    (task.starts_with("T-") && run.starts_with('R')).then_some(task)
}

impl SessionCard {
    fn source(&self) -> String {
        format!("card:{}/{}", self.session, self.card)
    }
}

impl Store {
    /// Refuse an answer bound to `block` unless it is still `task`'s current block.
    pub(crate) fn require_current_block(
        &self,
        task: &corral_types::Task,
        block: u64,
    ) -> Result<()> {
        if task.status != corral_types::Status::Blocked {
            return Err(refuse(
                format!(
                    "{}'s block {block} was already answered or cleared; nothing was sent",
                    task.id
                ),
                vec![],
            ));
        }
        let latest: Option<i64> = self
            .connection
            .query_row(
                "SELECT MAX(seq) FROM events WHERE task=?1 AND kind='blocked'",
                [&task.id],
                |row| row.get(0),
            )
            .context("read the task's current block")?;
        if latest != i64::try_from(block).ok() {
            return Err(refuse(
                format!(
                    "a newer block replaced block {block} of {}: answer that one; nothing was sent",
                    task.id
                ),
                task.blocked
                    .as_ref()
                    .map(|blocked| blocked.next.clone())
                    .unwrap_or_default(),
            ));
        }
        Ok(())
    }

    /// The card of `task`'s latest block question, answered or not: a sample taken before the
    /// host saw its answer must not ask the same card again.
    pub(crate) fn last_card(&self, task: &str) -> Result<Option<InboxCard>> {
        if !self.has_inbox()? {
            return Ok(None);
        }
        let document: Option<String> = self
            .connection
            .query_row(
                "SELECT document FROM inbox WHERE task=?1 AND kind='question'
                   AND substr(source,1,8)='blocked:' ORDER BY seq DESC LIMIT 1",
                [task],
                |row| row.get(0),
            )
            .optional()
            .context("read the task's latest question")?;
        Ok(document
            .map(|document| serde_json::from_str::<InboxItem>(&document))
            .transpose()
            .context("decode inbox item")?
            .and_then(|item| item.card))
    }

    /// The card that holds `task`'s open block, when a host asked it.
    pub(crate) fn open_card(&self, task: &str) -> Result<Option<InboxCard>> {
        Ok(self
            .open_questions(task)?
            .into_iter()
            .rev()
            .find_map(|item| item.card))
    }

    fn open_where(&self, condition: &str, params: impl rusqlite::Params) -> Result<Vec<InboxItem>> {
        if !self.has_inbox()? {
            return Ok(Vec::new());
        }
        let mut statement = self
            .connection
            .prepare_cached(&format!(
                "SELECT document FROM inbox WHERE open=1 AND {condition} ORDER BY seq"
            ))
            .context("prepare open inbox cards")?;
        documents(&mut statement, params)
    }

    /// The latest closed item of `card` unless it already holds an answer: a pass or a newer
    /// block may close it before its answer is confirmed, and the answer is still its outcome.
    fn unanswered_card(&self, session: &str, card: &str) -> Result<Option<InboxItem>> {
        let document: Option<String> = self
            .connection
            .query_row(
                "SELECT document FROM inbox WHERE open=0 AND card_session=?1 AND card=?2
                 ORDER BY seq DESC LIMIT 1",
                params![session, card],
                |row| row.get(0),
            )
            .optional()
            .context("read a closed card")?;
        Ok(document
            .map(|document| serde_json::from_str::<InboxItem>(&document))
            .transpose()
            .context("decode inbox item")?
            .filter(|item| {
                item.outcome
                    .as_ref()
                    .is_some_and(|outcome| outcome.resolution != InboxResolution::Answered)
            }))
    }

    /// A card answered before any pass saw it: an item of its own, so its answer is in History.
    /// None once any item names the card (answered already, or a duplicate).
    fn unseen_card(&self, session: &str, card: &str) -> Result<Option<InboxItem>> {
        let named: bool = self
            .connection
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM inbox WHERE card_session=?1 AND card=?2)",
                params![session, card],
                |row| row.get(0),
            )
            .context("check an answered card")?;
        if named {
            return Ok(None);
        }
        let task = run_task(session).map(str::to_owned);
        let project = match &task {
            Some(task) => self.get_task(task)?.and_then(|task| task.project),
            None => None,
        };
        let mut item = InboxItem {
            id: String::new(),
            kind: InboxKind::Question,
            source: format!("card:{session}/{card}"),
            project,
            task,
            run: None,
            title: bounded(&format!("{session} asked you"), INBOX_TITLE_MAX),
            // Nothing classified it: keep it as an approval would be kept.
            summary: Some(APPROVAL_SUMMARY.to_owned()),
            artifacts: Vec::new(),
            from: Actor::Auto,
            created: Timestamp::now(),
            read: None,
            outcome: None,
            card: Some(InboxCard {
                session: session.to_owned(),
                id: card.to_owned(),
                approval: true,
            }),
        };
        self.insert_inbox(&mut item, None)?;
        Ok(Some(item))
    }

    /// The item of a card a pass closed as gone (`Resumed` by Corral) with no answer of its own.
    fn passed_card(&self, session: &str, card: &str) -> Result<Option<InboxItem>> {
        let mut statement = self
            .connection
            .prepare_cached(
                "SELECT document FROM inbox WHERE open=0 AND card_session=?1 AND card=?2 ORDER BY seq DESC",
            )
            .context("prepare passed inbox cards")?;
        let items: Vec<InboxItem> = documents(&mut statement, params![session, card])?;
        Ok(items.into_iter().find(|item| {
            item.outcome.as_ref().is_some_and(|outcome| {
                outcome.resolution == InboxResolution::Resumed && outcome.by == Actor::Auto
            })
        }))
    }

    fn has_source(&self, source: &str) -> Result<bool> {
        self.connection
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM inbox WHERE source=?1)",
                [source],
                |row| row.get(0),
            )
            .context("check inbox source")
    }

    /// What `inbox_session_cards` would change: open items whose card the session no longer
    /// shows, and shown cards without an item.
    fn card_changes<'a>(
        &self,
        sessions: &[String],
        current: &'a [SessionCard],
    ) -> Result<CardChanges<'a>> {
        let mut changes = CardChanges::default();
        for session in sessions {
            changes.gone.extend(
                self.open_where("card_session=?1 AND substr(source,1,5)='card:'", [session])?
                    .into_iter()
                    .filter(|item| {
                        !current.iter().any(|card| {
                            &card.session == session
                                && item.card.as_ref().is_some_and(|held| held.id == card.card)
                        })
                    }),
            );
        }
        for card in current {
            if !self.has_source(&card.source())? {
                changes.new.push(card);
            } else if let Some(item) = self.passed_card(&card.session, &card.card)? {
                changes.back.push(item);
            }
        }
        Ok(changes)
    }

    /// Whether `card` of `session` was already answered through its card operation: a host
    /// that has not caught up yet must not ask it again.
    pub(crate) fn answered_card(&self, card: &InboxCard) -> Result<bool> {
        self.card_answered(&card.session, &card.id)
    }

    /// Whether any item of `card` holds its confirmed answer.
    fn card_answered(&self, session: &str, card: &str) -> Result<bool> {
        let mut statement = self
            .connection
            .prepare_cached(
                "SELECT document FROM inbox WHERE open=0 AND card_session=?1 AND card=?2",
            )
            .context("prepare answered cards")?;
        let items: Vec<InboxItem> = documents(&mut statement, params![session, card])?;
        Ok(items.iter().any(|item| {
            item.outcome
                .as_ref()
                .is_some_and(|outcome| outcome.resolution == InboxResolution::Answered)
        }))
    }
}

impl Engine {
    /// The owner answered `card` of `session` through the host's card operation: close the one
    /// open item it holds, keeping the owner's words (only the chosen option of an approval).
    /// None when no open item holds it: already answered, or never brought to the Inbox.
    pub fn inbox_card_answered(
        &self,
        session: &str,
        card: &str,
        choices: &[String],
        text: Option<&str>,
    ) -> Result<Option<InboxItem>> {
        self.store.transaction(|store| {
            // A replayed confirmation finds this card answered on any item, however many a
            // flapping observation opened for it.
            if store.card_answered(session, card)? {
                return Ok(None);
            }
            let open = store
                .open_where("card_session=?1 AND card=?2", params![session, card])?
                .into_iter()
                .next();
            let found = match open.or(store.unanswered_card(session, card)?) {
                Some(item) => Some(item),
                None => store.unseen_card(session, card)?,
            };
            let Some(mut item) = found else {
                return Ok(None);
            };
            let approval = item.card.as_ref().is_some_and(|card| card.approval);
            let mut words = choices.join(", ");
            if !approval && let Some(text) = text.map(str::trim).filter(|text| !text.is_empty()) {
                if !words.is_empty() {
                    words.push_str(": ");
                }
                words.push_str(text);
            }
            item.outcome = Some(InboxOutcome {
                resolution: InboxResolution::Answered,
                at: Timestamp::now(),
                by: self.actor,
                seq: None,
                note: Some(bounded(&words, INBOX_SUMMARY_MAX)).filter(|note| !note.is_empty()),
            });
            store.write_inbox(&item)?;
            self.end_card_block(store, &item)?;
            Ok(Some(item))
        })
    }

    /// The task's block that `item`'s card held is over once its answer is confirmed: the
    /// worker goes on whether or not a later poll sees it working. A newer block stays.
    fn end_card_block(&self, store: &Store, item: &InboxItem) -> Result<()> {
        let (Some(task), Some(seq)) = (
            item.task.as_deref(),
            item.source
                .strip_prefix("blocked:")
                .and_then(|seq| seq.parse::<u64>().ok()),
        ) else {
            return Ok(());
        };
        let mut task = store.require_task(task)?;
        if store.require_current_block(&task, seq).is_err() {
            return Ok(());
        }
        crate::tasks::set_lifecycle(&mut task, corral_types::Status::Running);
        store.update_task(&task)?;
        store.append_event(&crate::events::NewEvent {
            task: Some(task.id.clone()),
            run: item.run.clone(),
            kind: EventKind::Resumed,
            actor: self.actor,
            detail: serde_json::json!({ "card": item.card.as_ref().map(|card| &card.id) }),
        })?;
        Ok(())
    }

    /// Bring the chats' and builds' current questions to the Inbox: open an item for each card
    /// `current` shows, and close the open items of `sessions` whose card is gone (answered in
    /// the session itself, cancelled or ended). Writes only when something changed.
    pub fn inbox_session_cards(&self, sessions: &[String], current: &[SessionCard]) -> Result<()> {
        if self.store.card_changes(sessions, current)?.is_empty() {
            return Ok(());
        }
        self.store.transaction(|store| {
            let CardChanges { gone, new, back } = store.card_changes(sessions, current)?;
            for mut item in back {
                item.outcome = None;
                store.write_inbox(&item)?;
            }
            for mut item in gone {
                item.outcome = Some(InboxOutcome {
                    resolution: InboxResolution::Resumed,
                    at: Timestamp::now(),
                    by: Actor::Auto,
                    seq: None,
                    note: None,
                });
                store.write_inbox(&item)?;
            }
            for card in new {
                let project = match (&card.project, &card.task) {
                    (Some(project), _) => Some(project.clone()),
                    (None, Some(task)) => store.get_task(task)?.and_then(|task| task.project),
                    (None, None) => None,
                };
                let mut item = InboxItem {
                    id: String::new(),
                    kind: InboxKind::Question,
                    source: card.source(),
                    project,
                    task: card.task.clone(),
                    run: None,
                    title: bounded(&card.title, INBOX_TITLE_MAX),
                    summary: if card.approval {
                        Some(APPROVAL_SUMMARY.to_owned())
                    } else {
                        card.summary
                            .as_deref()
                            .map(|summary| bounded(summary, INBOX_SUMMARY_MAX))
                            .filter(|summary| !summary.is_empty())
                    },
                    artifacts: Vec::new(),
                    from: Actor::Auto,
                    created: Timestamp::now(),
                    read: None,
                    outcome: None,
                    card: Some(InboxCard {
                        session: card.session.clone(),
                        id: card.card.clone(),
                        approval: card.approval,
                    }),
                };
                store.insert_inbox(&mut item, None)?;
            }
            Ok(())
        })
    }
}
