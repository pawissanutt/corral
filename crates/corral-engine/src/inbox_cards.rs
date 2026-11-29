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
    ) -> Result<(Vec<InboxItem>, Vec<&'a SessionCard>)> {
        let mut gone = Vec::new();
        for session in sessions {
            let shown = current.iter().find(|card| &card.session == session);
            gone.extend(
                self.open_where("card_session=?1 AND substr(source,1,5)='card:'", [session])?
                    .into_iter()
                    .filter(|item| {
                        item.card.as_ref().map(|card| &card.id) != shown.map(|card| &card.card)
                    }),
            );
        }
        let mut new = Vec::new();
        for card in current {
            if !self.has_source(&card.source())? {
                new.push(card);
            }
        }
        Ok((gone, new))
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
            let open = store
                .open_where("card_session=?1 AND card=?2", params![session, card])?
                .into_iter()
                .next();
            let Some(mut item) = open.or(store.passed_card(session, card)?) else {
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
            Ok(Some(item))
        })
    }

    /// Bring the chats' and builds' current questions to the Inbox: open an item for each card
    /// `current` shows, and close the open items of `sessions` whose card is gone (answered in
    /// the session itself, cancelled or ended). Writes only when something changed.
    pub fn inbox_session_cards(&self, sessions: &[String], current: &[SessionCard]) -> Result<()> {
        let (gone, new) = self.store.card_changes(sessions, current)?;
        if gone.is_empty() && new.is_empty() {
            return Ok(());
        }
        self.store.transaction(|store| {
            let (gone, new) = store.card_changes(sessions, current)?;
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
