//! Document placement: proposals are inert Inbox records. A decision and its Documents
//! writes share the same transaction, including the recorded destination and retry receipt.

use anyhow::{Context, Result};
use corral_types::{
    DocumentLinks, DocumentOp,
    inbox::{InboxItem, InboxKind, InboxOutcome, InboxResolution},
    placement::{
        NewPlacement, PlacementDecision, PlacementDestination, PlacementPage, PlacementResult,
        PlacementTarget,
    },
};
use rusqlite::{OptionalExtension, params};
use sha2::{Digest, Sha256};

use super::{
    Engine, NAME_CHARS, NOTE_CHARS, Store, TITLE_CHARS, Timestamp, document_id, folder_id,
    optional_text, parse_id, refuse, text,
};
use crate::{error::as_refusal, store::encode};

impl Engine {
    pub fn inbox_propose_placement(&self, mut proposal: NewPlacement) -> Result<InboxItem> {
        self.require_document_project(&proposal.project)?;
        proposal.title = text("document title", &proposal.title, TITLE_CHARS)?;
        proposal.reason = optional_text("placement reason", Some(proposal.reason), NOTE_CHARS)?
            .ok_or_else(|| refuse("a placement needs a reason or change summary", vec![]))?;
        proposal.destination = canonical_destination(proposal.destination)?;
        self.store.transaction(|store| {
            proposal.artifact =
                self.require_project_artifact(store, &proposal.project, proposal.artifact.trim())?;
            let source = format!("proposal:{}", digest(&proposal)?);
            if let Some(id) = store.placement_id(&source)? {
                return store.require_inbox(&id);
            }
            let target = store.placement_target(&proposal.project, proposal.destination)?;
            store.check_new_placement(&proposal.project, &proposal.title, &target)?;
            let mut item = InboxItem {
                id: String::new(),
                kind: InboxKind::DocumentPlacement,
                source,
                project: Some(proposal.project),
                task: None,
                run: None,
                title: proposal.title,
                summary: Some(proposal.reason),
                artifacts: vec![proposal.artifact],
                from: self.actor,
                created: Timestamp::now(),
                read: None,
                outcome: None,
                card: None,
                attempt: None,
                placement: Some(target),
            };
            store.insert_inbox(&mut item, None)?;
            Ok(item)
        })
    }

    pub fn inbox_decide_placement(
        &self,
        id: &str,
        decision: PlacementDecision,
    ) -> Result<InboxItem> {
        self.require_owner("deciding a document placement")?;
        let hash = digest(&decision)?;
        self.store.transaction(|store| {
            let mut item = store.require_inbox(id)?;
            let proposed = item
                .placement
                .as_ref()
                .filter(|_| item.kind == InboxKind::DocumentPlacement)
                .ok_or_else(|| refuse(format!("{id} is not a document placement"), vec![]))?;
            if !item.open() {
                return if store.placement_decided_as(&item.source, &hash)? {
                    Ok(item)
                } else {
                    Err(refuse(
                        format!("{id} already has a different decision; see Inbox History"),
                        vec![],
                    ))
                };
            }
            let (resolution, target) = match &decision {
                PlacementDecision::Accept => (InboxResolution::Accepted, Some(proposed)),
                PlacementDecision::Redirect { target } => {
                    (InboxResolution::Redirected, Some(target))
                }
                PlacementDecision::Dismiss => (InboxResolution::Dismissed, None),
            };
            let result = target
                .map(|target| self.place_document(store, &item, target))
                .transpose()
                .map_err(placement_conflict)?;
            item.outcome = Some(InboxOutcome {
                resolution,
                at: Timestamp::now(),
                by: self.actor,
                seq: None,
                note: None,
                placement: result,
            });
            store.write_inbox(&item)?;
            store.record_placement_decision(&item.source, &hash)?;
            Ok(item)
        })
    }

    fn place_document(
        &self,
        store: &Store,
        item: &InboxItem,
        target: &PlacementTarget,
    ) -> Result<PlacementResult> {
        let project = item.project.as_deref().context("placement project")?;
        self.require_document_project(project)?;
        let artifact = item.artifacts.first().context("placement artifact")?;
        let artifact = self.require_project_artifact(store, project, artifact)?;
        let current =
            store.placement_target(project, canonical_destination(target.destination.clone())?)?;
        if current != *target {
            let path = current
                .path
                .iter()
                .map(|folder| folder.name.as_str())
                .collect::<Vec<_>>()
                .join(" / ");
            let path = if path.is_empty() {
                "project root"
            } else {
                &path
            };
            let destination = current.document.as_ref().map_or_else(
                || path.to_owned(),
                |page| format!("{path} / {}", page.title),
            );
            return Err(refuse(
                format!("the destination changed; its current location is {destination}"),
                vec![],
            ));
        }
        store.check_new_placement(project, &item.title, target)?;
        let operation = match target.destination.clone() {
            PlacementDestination::Create {
                mut folder,
                new_folder,
            } => {
                if let Some(name) = new_folder {
                    folder = Some(self.apply_document_in(
                        store,
                        DocumentOp::FolderCreate {
                            project: project.to_owned(),
                            parent: folder,
                            name,
                        },
                    )?);
                }
                DocumentOp::Publish {
                    project: project.to_owned(),
                    folder,
                    artifact,
                    title: item.title.clone(),
                    doc_type: "document".into(),
                    description: None,
                    links: DocumentLinks::default(),
                }
            }
            PlacementDestination::Update { document, revision } => {
                let n = store.require_document(project, &document)?;
                let links: String = store
                    .connection
                    .query_row(
                        "SELECT links FROM document_revisions WHERE document=?1 AND number=?2",
                        params![n, revision],
                        |row| row.get(0),
                    )
                    .context("read links of document being revised")?;
                let links = serde_json::from_str(&links).context("decode revision links")?;
                let (links, _) = self.served_links(store, project, links)?;
                DocumentOp::Revise {
                    project: project.to_owned(),
                    document,
                    artifact,
                    note: item.summary.clone(),
                    base: Some(revision),
                    links,
                }
            }
        };
        let document = self.apply_document_in(store, operation)?;
        let n = store.require_document(project, &document)?;
        let head = store
            .document_head(project, n)?
            .context("read accepted document head")?;
        Ok(PlacementResult {
            document,
            revision: head.revision,
            title: head.title,
            path: store.document_folder_path(project, head.folder.as_deref())?,
        })
    }
}

impl Store {
    fn placement_id(&self, source: &str) -> Result<Option<String>> {
        self.connection
            .query_row("SELECT seq FROM inbox WHERE source=?1", [source], |row| {
                let seq: i64 = row.get(0)?;
                Ok(format!("I-{seq}"))
            })
            .optional()
            .context("find document placement by source")
    }

    // The source already contains the proposal digest; this column is its decision receipt.
    fn record_placement_decision(&self, source: &str, hash: &str) -> Result<()> {
        self.connection
            .execute(
                "UPDATE inbox SET hash=?2 WHERE source=?1",
                params![source, hash],
            )
            .context("record document placement decision")?;
        Ok(())
    }

    fn placement_decided_as(&self, source: &str, hash: &str) -> Result<bool> {
        self.connection
            .query_row(
                "SELECT hash IS ?2 FROM inbox WHERE source=?1",
                params![source, hash],
                |row| row.get(0),
            )
            .context("read document placement decision")
    }

    fn placement_target(
        &self,
        project: &str,
        destination: PlacementDestination,
    ) -> Result<PlacementTarget> {
        let (path, document) = match &destination {
            PlacementDestination::Create { folder, .. } => {
                (self.document_folder_path(project, folder.as_deref())?, None)
            }
            PlacementDestination::Update { document, revision } => {
                let n = self.require_document(project, document)?;
                let head = self
                    .document_head(project, n)?
                    .context("read placement target head")?;
                if head.revision != *revision {
                    return Err(refuse(
                        format!(
                            "{document} is now at revision {0}, not revision {revision}",
                            head.revision
                        ),
                        vec![],
                    ));
                }
                (
                    self.document_folder_path(project, head.folder.as_deref())?,
                    Some(PlacementPage {
                        title: head.title,
                        updated: head.updated,
                    }),
                )
            }
        };
        Ok(PlacementTarget {
            destination,
            path,
            document,
        })
    }

    fn check_new_placement(
        &self,
        project: &str,
        title: &str,
        target: &PlacementTarget,
    ) -> Result<()> {
        let PlacementDestination::Create { folder, new_folder } = &target.destination else {
            return Ok(());
        };
        let folder = folder.as_deref().and_then(|id| parse_id(id, 'F'));
        if let Some(name) = new_folder {
            return self.refuse_sibling(project, folder, name, None);
        }
        let existing: Option<i64> = self.connection.query_row(
            "SELECT n FROM documents WHERE project=?1 AND folder IS ?2 AND title=?3 COLLATE NOCASE LIMIT 1",
            params![project, folder, title], |row| row.get(0),
        ).optional().context("check for an existing page with the proposed title")?;
        if let Some(n) = existing {
            return Err(refuse(
                format!(
                    "{} already has this title at the destination; consider updating that page",
                    document_id(n)
                ),
                vec![],
            ));
        }
        Ok(())
    }
}

fn canonical_destination(destination: PlacementDestination) -> Result<PlacementDestination> {
    let id = |value: &str, prefix| {
        parse_id(value.trim(), prefix)
            .ok_or_else(|| refuse(format!("invalid Documents ID {value:?}"), vec![]))
    };
    Ok(match destination {
        PlacementDestination::Create { folder, new_folder } => PlacementDestination::Create {
            folder: folder
                .as_deref()
                .map(|folder| id(folder, 'F').map(folder_id))
                .transpose()?,
            new_folder: new_folder
                .as_deref()
                .map(|name| text("new folder name", name, NAME_CHARS))
                .transpose()?,
        },
        PlacementDestination::Update { document, revision } => PlacementDestination::Update {
            document: document_id(id(&document, 'D')?),
            revision,
        },
    })
}

fn placement_conflict(error: anyhow::Error) -> anyhow::Error {
    match as_refusal(&error) {
        Some(conflict) => refuse(
            format!(
                "Placement not applied: {}. Review the current destination and use Redirect for a fresh decision, or dismiss the proposal.",
                conflict.reason
            ),
            vec![],
        ),
        None => error,
    }
}

fn digest(value: &impl serde::Serialize) -> Result<String> {
    Ok(format!("{:x}", Sha256::digest(encode(value)?)))
}
