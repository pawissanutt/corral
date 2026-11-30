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

/// A session a pass read completely: every card it holds is among the pass's cards.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SessionSeen {
    pub session: String,
    /// The owner ended it: its cards will never be answered.
    pub ended: bool,
}

/// What a session's host says became of one answer attempt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AttemptEnd {
    /// The host started it: the decision stands.
    Started,
    /// The host did not start it: no decision; the card may be answered again.
    NotStarted,
    /// The session ended and its host can no longer tell: never answered.
    Ended,
}

/// Where a card's session belongs, for an answer recorded before any pass saw the card.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CardScope {
    pub project: Option<String>,
    pub task: Option<String>,
}

/// What one pass over the sessions' cards changes.
#[derive(Default)]
struct CardChanges<'a> {
    /// Open items whose card the session no longer holds, and how they ended.
    gone: Vec<(InboxItem, InboxOutcome)>,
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

fn settled(resolution: InboxResolution) -> InboxOutcome {
    InboxOutcome {
        resolution,
        at: Timestamp::now(),
        by: Actor::Auto,
        seq: None,
        note: None,
        placement: None,
    }
}

/// How an open item ends when its session no longer holds its card. An answer attempt still
/// unresolved waits for its host's word (`inbox_attempt_settled`): absence proves nothing.
fn departure(seen: &SessionSeen, item: &InboxItem) -> Option<InboxOutcome> {
    if item.attempt.is_some() {
        return None;
    }
    Some(settled(if seen.ended {
        InboxResolution::Stopped
    } else {
        InboxResolution::Resumed
    }))
}

/// Whether `epoch` of `host` is older than the attempt already kept: a late reply for an
/// earlier attempt never replaces a later one.
fn older(kept: Option<&InboxAttempt>, host: &str, epoch: &str) -> bool {
    kept.is_some_and(|kept| {
        kept.host == host
            && epoch.parse::<u64>().ok() <= kept.epoch.parse::<u64>().ok()
            && kept.epoch != epoch
    })
}

/// What an item keeps of a card answer: the chosen options and, except for an approval, the
/// owner's words.
fn answer_note(item: &InboxItem, choices: &[String], text: Option<&str>) -> Option<String> {
    let approval = item.card.as_ref().is_some_and(|card| card.approval);
    let mut words = choices.join(", ");
    if !approval && let Some(text) = text.map(str::trim).filter(|text| !text.is_empty()) {
        if !words.is_empty() {
            words.push_str(": ");
        }
        words.push_str(text);
    }
    Some(bounded(&words, INBOX_SUMMARY_MAX)).filter(|note| !note.is_empty())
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
    fn unseen_card(
        &self,
        session: &str,
        card: &str,
        scope: &CardScope,
    ) -> Result<Option<InboxItem>> {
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
        // The session's own scope, as a pass would have found it, so a project's History
        // holds the answer whichever came first.
        let task = scope
            .task
            .clone()
            .or_else(|| run_task(session).map(str::to_owned));
        let project = match (&scope.project, &task) {
            (Some(project), _) => Some(project.clone()),
            (None, Some(task)) => self.get_task(task)?.and_then(|task| task.project),
            (None, None) => None,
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
            attempt: None,
            created: Timestamp::now(),
            read: None,
            outcome: None,
            card: Some(InboxCard {
                session: session.to_owned(),
                id: card.to_owned(),
                approval: true,
            }),
            placement: None,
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
        sessions: &[SessionSeen],
        current: &'a [SessionCard],
    ) -> Result<CardChanges<'a>> {
        let mut changes = CardChanges::default();
        for seen in sessions {
            let open = self.open_where(
                "card_session=?1 AND substr(source,1,5)='card:'",
                [&seen.session],
            )?;
            for item in open {
                let held = current.iter().any(|card| {
                    card.session == seen.session
                        && item.card.as_ref().is_some_and(|held| held.id == card.card)
                });
                if !held && let Some(outcome) = departure(seen, &item) {
                    changes.gone.push((item, outcome));
                }
            }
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

    /// The one item an answer to `card` of `session` belongs to: its open item, one a pass or a
    /// newer block closed first, or a new one for a card answered before any pass saw it. None
    /// once any item holds its answer, however many a flapping observation opened.
    fn card_to_answer(
        &self,
        session: &str,
        card: &str,
        scope: &CardScope,
    ) -> Result<Option<InboxItem>> {
        if self.card_answered(session, card)? {
            return Ok(None);
        }
        let open = self
            .open_where("card_session=?1 AND card=?2", params![session, card])?
            .into_iter()
            .next();
        match open.or(self.unanswered_card(session, card)?) {
            Some(item) => Ok(Some(item)),
            None => self.unseen_card(session, card, scope),
        }
    }

    /// The answer attempts still waiting for their host's word, as (session, card, attempt).
    pub fn inbox_open_attempts(&self) -> Result<Vec<(String, String, InboxAttempt)>> {
        if !self.has_inbox()? {
            return Ok(Vec::new());
        }
        Ok(self
            .open_where("card IS NOT NULL", [])?
            .into_iter()
            .filter_map(|item| {
                let card = item.card?;
                Some((card.session, card.id, item.attempt?))
            })
            .collect())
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
        scope: &CardScope,
    ) -> Result<Option<InboxItem>> {
        self.store.transaction(|store| {
            let Some(mut item) = store.card_to_answer(session, card, scope)? else {
                return Ok(None);
            };
            item.attempt = None;
            item.outcome = Some(InboxOutcome {
                resolution: InboxResolution::Answered,
                at: Timestamp::now(),
                by: self.actor,
                seq: None,
                note: answer_note(&item, choices, text),
                placement: None,
            });
            store.write_inbox(&item)?;
            self.end_card_block(store, &item)?;
            Ok(Some(item))
        })
    }

    /// The host took an answer to `card` it is still carrying out (`preparing`, attempt `epoch`
    /// of `host`): keep it on the open item until the host reports how that attempt ended.
    #[allow(clippy::too_many_arguments)]
    pub fn inbox_card_attempt(
        &self,
        session: &str,
        card: &str,
        host: &str,
        epoch: &str,
        choices: &[String],
        text: Option<&str>,
        scope: &CardScope,
    ) -> Result<Option<InboxItem>> {
        self.store.transaction(|store| {
            let Some(mut item) = store.card_to_answer(session, card, scope)? else {
                return Ok(None);
            };
            if older(item.attempt.as_ref(), host, epoch) {
                return Ok(None);
            }
            item.outcome = None;
            item.attempt = Some(InboxAttempt {
                host: host.to_owned(),
                epoch: epoch.to_owned(),
                by: self.actor,
                at: Timestamp::now(),
                note: answer_note(&item, choices, text),
            });
            store.write_inbox(&item)?;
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

    /// The host's word on attempt `epoch` of `host` for `card`: it started, which makes it the
    /// outcome; it did not, which drops it and leaves the card to be answered again; or its
    /// session ended first, which stops the card. Nothing else settles an attempt.
    pub fn inbox_attempt_settled(
        &self,
        session: &str,
        card: &str,
        host: &str,
        epoch: &str,
        end: AttemptEnd,
    ) -> Result<Option<InboxItem>> {
        self.store.transaction(|store| {
            let Some(mut item) = store
                .open_where("card_session=?1 AND card=?2", params![session, card])?
                .into_iter()
                .find(|item| {
                    item.attempt
                        .as_ref()
                        .is_some_and(|attempt| attempt.host == host && attempt.epoch == epoch)
                })
            else {
                return Ok(None);
            };
            let attempt = item.attempt.take();
            match end {
                AttemptEnd::Started => {
                    let attempt = attempt.context("an attempt to settle")?;
                    item.outcome = Some(InboxOutcome {
                        resolution: InboxResolution::Answered,
                        at: Timestamp::now(),
                        by: attempt.by,
                        seq: None,
                        note: attempt.note,
                        placement: None,
                    });
                }
                AttemptEnd::NotStarted => {}
                AttemptEnd::Ended => item.outcome = Some(settled(InboxResolution::Stopped)),
            }
            store.write_inbox(&item)?;
            if end == AttemptEnd::Started {
                self.end_card_block(store, &item)?;
            }
            Ok(Some(item))
        })
    }

    /// Bring the chats' and builds' current questions to the Inbox: open an item for each card
    /// `current` shows, and close the open items of `sessions` whose card is gone (answered in
    /// the session itself, cancelled or ended). Writes only when something changed.
    pub fn inbox_session_cards(
        &self,
        sessions: &[SessionSeen],
        current: &[SessionCard],
    ) -> Result<()> {
        if self.store.card_changes(sessions, current)?.is_empty() {
            return Ok(());
        }
        self.store.transaction(|store| {
            let CardChanges { gone, new, back } = store.card_changes(sessions, current)?;
            for mut item in back {
                item.outcome = None;
                store.write_inbox(&item)?;
            }
            for (mut item, outcome) in gone {
                item.outcome = Some(outcome);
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
                    attempt: None,
                    created: Timestamp::now(),
                    read: None,
                    outcome: None,
                    card: Some(InboxCard {
                        session: card.session.clone(),
                        id: card.card.clone(),
                        approval: card.approval,
                    }),
                    placement: None,
                };
                store.insert_inbox(&mut item, None)?;
            }
            Ok(())
        })
    }
}
