//! Insight › Documents: each project's owner-curated tree of folders and documents.
//!
//! IDs come from AUTOINCREMENT keys and are never reused, so `D-<n>` outlives renames and
//! moves. A revision stores one exact artifact reference and its links; nothing here
//! copies artifact bytes. Every operation is checked against the project that owns the
//! tree, so a folder, document, artifact, task or evidence of another project is refused.

use anyhow::{Context, Result};
use corral_types::{
    Actor, Document, DocumentDetail, DocumentFolder, DocumentLinks, DocumentOp, DocumentRevision,
    DocumentTree,
};
use jiff::Timestamp;
use rusqlite::{OptionalExtension, params};

use crate::{Engine, config::reserved_project_name, error::refuse, store::Store};

#[path = "project_placement.rs"]
mod placement;

pub(crate) const SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS document_folders(
        n INTEGER PRIMARY KEY AUTOINCREMENT, project TEXT NOT NULL,
        parent INTEGER REFERENCES document_folders(n), name TEXT NOT NULL, created TEXT NOT NULL);
    CREATE INDEX IF NOT EXISTS document_folders_by_project ON document_folders(project, parent);
    CREATE TABLE IF NOT EXISTS documents(
        n INTEGER PRIMARY KEY AUTOINCREMENT, project TEXT NOT NULL,
        folder INTEGER REFERENCES document_folders(n), title TEXT NOT NULL,
        doc_type TEXT NOT NULL, description TEXT, created TEXT NOT NULL, updated TEXT NOT NULL);
    CREATE INDEX IF NOT EXISTS documents_by_project ON documents(project, folder);
    CREATE TABLE IF NOT EXISTS document_revisions(
        document INTEGER NOT NULL REFERENCES documents(n), number INTEGER NOT NULL,
        artifact TEXT NOT NULL, note TEXT, at TEXT NOT NULL, actor TEXT NOT NULL,
        links TEXT NOT NULL, PRIMARY KEY(document, number));
    CREATE INDEX IF NOT EXISTS document_revisions_by_artifact ON document_revisions(artifact);";

const NAME_CHARS: usize = 120;
const TITLE_CHARS: usize = 200;
const TYPE_CHARS: usize = 40;
const DESCRIPTION_CHARS: usize = 280;
const NOTE_CHARS: usize = 500;
const LINKS_MAX: usize = 50;

const DOCUMENT_COLUMNS: &str = "d.n, d.project, d.folder, d.title, d.doc_type, d.description,
    d.created, d.updated, r.number, r.artifact
    FROM documents d JOIN document_revisions r ON r.document=d.n
    AND r.number=(SELECT max(number) FROM document_revisions WHERE document=d.n)";

impl Engine {
    /// Apply one owner curation step and return the ID of the folder or document it changed.
    pub fn apply_document(&self, op: DocumentOp) -> Result<String> {
        if self.actor != Actor::Owner {
            return Err(refuse(
                "only the owner curates Insight › Documents; use corral inbox propose to suggest a placement",
                vec![],
            ));
        }
        self.require_document_project(op.project())?;
        self.store
            .transaction(|store| self.apply_document_in(store, op))
    }

    fn apply_document_in(&self, store: &Store, op: DocumentOp) -> Result<String> {
        let at = Timestamp::now().to_string();
        let actor = self.actor;
        match op {
            DocumentOp::FolderCreate {
                project,
                parent,
                name,
            } => {
                let parent = parent
                    .map(|id| store.require_folder(&project, &id))
                    .transpose()?;
                let name = text("folder name", &name, NAME_CHARS)?;
                store.refuse_sibling(&project, parent, &name, None)?;
                store
                    .connection
                    .execute(
                        "INSERT INTO document_folders(project,parent,name,created) VALUES(?1,?2,?3,?4)",
                        params![project, parent, name, at],
                    )
                    .context("create document folder")?;
                Ok(folder_id(store.connection.last_insert_rowid()))
            }
            DocumentOp::FolderRename {
                project,
                folder,
                name,
            } => {
                let n = store.require_folder(&project, &folder)?;
                let name = text("folder name", &name, NAME_CHARS)?;
                store.refuse_sibling(&project, store.folder_parent(n)?, &name, Some(n))?;
                store
                    .connection
                    .execute(
                        "UPDATE document_folders SET name=?1 WHERE n=?2",
                        params![name, n],
                    )
                    .context("rename document folder")?;
                Ok(folder_id(n))
            }
            DocumentOp::FolderMove {
                project,
                folder,
                parent,
            } => {
                let n = store.require_folder(&project, &folder)?;
                let parent = parent
                    .map(|id| store.require_folder(&project, &id))
                    .transpose()?;
                // Walk up from the destination: meeting the folder itself would make a cycle.
                let mut ancestor = parent;
                while let Some(current) = ancestor {
                    if current == n {
                        return Err(refuse(
                            format!("cannot move {folder} into itself or one of its own folders"),
                            vec![],
                        ));
                    }
                    ancestor = store.folder_parent(current)?;
                }
                let name: String = store
                    .connection
                    .query_row("SELECT name FROM document_folders WHERE n=?1", [n], |row| {
                        row.get(0)
                    })
                    .context("read document folder name")?;
                store.refuse_sibling(&project, parent, &name, Some(n))?;
                store
                    .connection
                    .execute(
                        "UPDATE document_folders SET parent=?1 WHERE n=?2",
                        params![parent, n],
                    )
                    .context("move document folder")?;
                Ok(folder_id(n))
            }
            DocumentOp::Publish {
                project,
                folder,
                title,
                doc_type,
                artifact,
                description,
                links,
            } => {
                let folder = folder
                    .map(|id| store.require_folder(&project, &id))
                    .transpose()?;
                let title = text("document title", &title, TITLE_CHARS)?;
                let doc_type = text("document type", &doc_type, TYPE_CHARS)?.to_lowercase();
                let description = optional_text("description", description, DESCRIPTION_CHARS)?;
                let artifact = self.require_project_artifact(store, &project, &artifact)?;
                let links = self.validated_links(store, &project, links)?;
                if let Some(existing) = store.published_as(&project, &artifact)? {
                    return Err(refuse(
                        format!(
                            "artifact {artifact} is already published as {existing}; revise or move that document"
                        ),
                        vec![],
                    ));
                }
                store
                    .connection
                    .execute(
                        "INSERT INTO documents(project,folder,title,doc_type,description,created,updated)
                         VALUES(?1,?2,?3,?4,?5,?6,?6)",
                        params![project, folder, title, doc_type, description, at],
                    )
                    .context("publish document")?;
                let n = store.connection.last_insert_rowid();
                store.insert_revision(n, 1, &artifact, None, &at, actor, &links)?;
                Ok(document_id(n))
            }
            DocumentOp::Revise {
                project,
                document,
                artifact,
                note,
                base,
                links,
            } => {
                let n = store.require_document(&project, &document)?;
                let current: (u32, String) = store
                    .connection
                    .query_row(
                        "SELECT number, artifact FROM document_revisions WHERE document=?1
                         ORDER BY number DESC LIMIT 1",
                        [n],
                        |row| Ok((row.get(0)?, row.get(1)?)),
                    )
                    .context("read current document revision")?;
                if base.is_some_and(|base| base != current.0) {
                    return Err(refuse(
                        format!(
                            "{document} is now at revision {}; review it before revising again",
                            current.0
                        ),
                        vec![],
                    ));
                }
                // Compare canonical references: `T-7:01` names the same artifact as `T-7:1`.
                let artifact = self.require_project_artifact(store, &project, &artifact)?;
                if current.1 == artifact {
                    return Err(refuse(
                        format!(
                            "{document} revision {} already publishes {artifact}",
                            current.0
                        ),
                        vec![],
                    ));
                }
                let note = optional_text("revision note", note, NOTE_CHARS)?;
                let links = self.validated_links(store, &project, links)?;
                store.insert_revision(
                    n,
                    current.0 + 1,
                    &artifact,
                    note.as_deref(),
                    &at,
                    actor,
                    &links,
                )?;
                store.touch_document(n, &at)?;
                Ok(document_id(n))
            }
            DocumentOp::Move {
                project,
                document,
                folder,
            } => {
                let n = store.require_document(&project, &document)?;
                let folder = folder
                    .map(|id| store.require_folder(&project, &id))
                    .transpose()?;
                store
                    .connection
                    .execute(
                        "UPDATE documents SET folder=?1 WHERE n=?2",
                        params![folder, n],
                    )
                    .context("move document")?;
                store.touch_document(n, &at)?;
                Ok(document_id(n))
            }
            DocumentOp::Rename {
                project,
                document,
                title,
                doc_type,
                description,
            } => {
                let n = store.require_document(&project, &document)?;
                if title.is_none() && doc_type.is_none() && description.is_none() {
                    return Err(refuse(
                        "nothing to change; give a title, type or description",
                        vec![],
                    ));
                }
                if let Some(title) = title {
                    let title = text("document title", &title, TITLE_CHARS)?;
                    store
                        .connection
                        .execute(
                            "UPDATE documents SET title=?1 WHERE n=?2",
                            params![title, n],
                        )
                        .context("rename document")?;
                }
                if let Some(doc_type) = doc_type {
                    let doc_type = text("document type", &doc_type, TYPE_CHARS)?.to_lowercase();
                    store
                        .connection
                        .execute(
                            "UPDATE documents SET doc_type=?1 WHERE n=?2",
                            params![doc_type, n],
                        )
                        .context("change document type")?;
                }
                if let Some(description) = description {
                    // An empty description clears it.
                    let description =
                        optional_text("description", Some(description), DESCRIPTION_CHARS)?;
                    store
                        .connection
                        .execute(
                            "UPDATE documents SET description=?1 WHERE n=?2",
                            params![description, n],
                        )
                        .context("describe document")?;
                }
                store.touch_document(n, &at)?;
                Ok(document_id(n))
            }
        }
    }

    /// A configured project's whole tree; empty until the owner curates it.
    pub fn document_tree(&self, project: &str) -> Result<DocumentTree> {
        self.require_document_project(project)?;
        let store = &self.store;
        if !store.has_documents()? {
            return Ok(DocumentTree {
                project: project.to_owned(),
                ..DocumentTree::default()
            });
        }
        let mut statement = store
            .connection
            .prepare(
                "SELECT n, project, parent, name, created FROM document_folders
                 WHERE project=?1 ORDER BY name COLLATE NOCASE, n",
            )
            .context("prepare document folder listing")?;
        let folders = statement
            .query_map([project], folder_row)
            .context("list document folders")?
            .collect::<rusqlite::Result<Vec<_>>>()
            .context("read document folders")?
            .into_iter()
            .collect::<Result<Vec<_>>>()?;
        let mut statement = store
            .connection
            .prepare(&format!(
                "SELECT {DOCUMENT_COLUMNS} WHERE d.project=?1 ORDER BY d.title COLLATE NOCASE, d.n"
            ))
            .context("prepare document listing")?;
        let documents = statement
            .query_map([project], document_row)
            .context("list documents")?
            .collect::<rusqlite::Result<Vec<_>>>()
            .context("read documents")?
            .into_iter()
            .collect::<Result<Vec<_>>>()?;
        let documents = documents
            .into_iter()
            .map(|document| self.withhold_source(store, document))
            .collect::<Result<Vec<_>>>()?;
        Ok(DocumentTree {
            project: project.to_owned(),
            folders,
            documents,
        })
    }

    /// One document of `project`; `None` when it does not exist or belongs elsewhere.
    pub fn document_detail(&self, project: &str, id: &str) -> Result<Option<DocumentDetail>> {
        self.require_document_project(project)?;
        let store = &self.store;
        let Some(n) = parse_id(id, 'D') else {
            return Ok(None);
        };
        if !store.has_documents()? {
            return Ok(None);
        }
        let Some(document) = store.document_head(project, n)? else {
            return Ok(None);
        };
        let document = self.withhold_source(store, document)?;
        let path = store.document_folder_path(project, document.folder.as_deref())?;
        let mut statement = store
            .connection
            .prepare(
                "SELECT number, artifact, note, at, actor, links FROM document_revisions
                 WHERE document=?1 ORDER BY number DESC",
            )
            .context("prepare document revisions")?;
        let revisions = statement
            .query_map([n], |row| {
                Ok((
                    row.get::<_, u32>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, Option<String>>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, String>(4)?,
                    row.get::<_, String>(5)?,
                ))
            })
            .context("list document revisions")?
            .map(|row| {
                let (number, artifact, note, at, actor, links) =
                    row.context("read document revision")?;
                let links: DocumentLinks =
                    serde_json::from_str(&links).context("decode revision links")?;
                let (links, withheld_links) = self.served_links(store, project, links)?;
                let withheld = !self.serves(store, project, &artifact)?;
                Ok(DocumentRevision {
                    document: document.id.clone(),
                    number,
                    artifact: if withheld { String::new() } else { artifact },
                    withheld,
                    note,
                    at: at.parse().context("parse document revision time")?,
                    by: serde_json::from_str(&actor).context("decode revision actor")?,
                    links,
                    withheld_links,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        Ok(Some(DocumentDetail {
            document,
            path,
            revisions,
        }))
    }

    /// What revision `revision` of document `id` may open now, checked against `project` at
    /// this read: its source (no `reference`), else `reference` when it is that source or a
    /// linked task or evidence still in the project. `None` when it may not.
    pub fn document_opens(
        &self,
        project: &str,
        id: &str,
        revision: u32,
        reference: Option<&str>,
    ) -> Result<Option<String>> {
        Ok(self
            .document_detail(project, id)?
            .and_then(|detail| detail.opens(revision, reference)))
    }

    fn require_document_project(&self, project: &str) -> Result<()> {
        if project.trim().is_empty()
            || reserved_project_name(project)
            || !self.config.projects.contains_key(project)
        {
            return Err(refuse(
                format!("unknown project {project:?}; use corral config to list projects"),
                vec![],
            ));
        }
        Ok(())
    }

    /// Whether `reference` exists and belongs to `project` or one of its tasks, as every write
    /// requires. A task moved to another project takes its artifacts with it, so reads serve
    /// only what this check still allows.
    fn serves(&self, store: &Store, project: &str, reference: &str) -> Result<bool> {
        let Some(artifact) = store.get_artifact(reference)? else {
            return Ok(false);
        };
        Ok(artifact.task == project
            || store
                .get_task(&artifact.task)?
                .is_some_and(|task| task.project.as_deref() == Some(project)))
    }

    fn withhold_source(&self, store: &Store, mut document: Document) -> Result<Document> {
        if !self.serves(store, &document.project, &document.artifact)? {
            document.artifact.clear();
            document.withheld = true;
        }
        Ok(document)
    }

    /// The links still in `project`, and how many were left out.
    fn served_links(
        &self,
        store: &Store,
        project: &str,
        links: DocumentLinks,
    ) -> Result<(DocumentLinks, u32)> {
        let mut withheld = 0;
        let mut tasks = Vec::new();
        for task in links.tasks {
            if store
                .get_task(&task)?
                .is_some_and(|found| found.project.as_deref() == Some(project))
            {
                tasks.push(task);
            } else {
                withheld += 1;
            }
        }
        let mut evidence = Vec::new();
        for reference in links.evidence {
            if self.serves(store, project, &reference)? {
                evidence.push(reference);
            } else {
                withheld += 1;
            }
        }
        let links = DocumentLinks {
            tasks,
            evidence,
            lenses: links.lenses,
        };
        Ok((links, withheld))
    }

    /// The artifact must exist and be owned by the project or one of its tasks. Returns its
    /// canonical reference, which every stored revision and link uses.
    fn require_project_artifact(
        &self,
        store: &Store,
        project: &str,
        reference: &str,
    ) -> Result<String> {
        let Some(artifact) = store.get_artifact(reference)? else {
            return Err(refuse(
                format!("artifact {reference} does not exist; use corral artifact list"),
                vec![],
            ));
        };
        if !self.serves(store, project, reference)? {
            return Err(refuse(
                format!("artifact {reference} does not belong to project {project}"),
                vec![],
            ));
        }
        Ok(artifact.reference())
    }

    fn validated_links(
        &self,
        store: &Store,
        project: &str,
        links: DocumentLinks,
    ) -> Result<DocumentLinks> {
        let DocumentLinks {
            tasks,
            evidence,
            lenses,
        } = links;
        let tasks = distinct(tasks, "task")?;
        for task in &tasks {
            let found = store.get_task(task)?;
            if found.is_none_or(|found| found.project.as_deref() != Some(project)) {
                return Err(refuse(
                    format!("task {task} is not a task of project {project}"),
                    vec![],
                ));
            }
        }
        let evidence = distinct(evidence, "evidence")?;
        let evidence = evidence
            .iter()
            .map(|reference| self.require_project_artifact(store, project, reference))
            .collect::<Result<Vec<_>>>()?;
        let evidence = distinct(evidence, "evidence")?;
        let lenses = distinct(lenses, "lens")?;
        if let Some(lens) = lenses.iter().find(|lens| {
            !lens
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '/'))
        }) {
            return Err(refuse(
                format!("lens link {lens:?} is not a lens ID or file; use corral-next lens list"),
                vec![],
            ));
        }
        Ok(DocumentLinks {
            tasks,
            evidence,
            lenses,
        })
    }
}

impl Store {
    fn has_documents(&self) -> Result<bool> {
        self.connection
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM main.sqlite_schema WHERE type='table' AND name='documents')",
                [],
                |row| row.get(0),
            )
            .context("check for document tables")
    }

    fn document_head(&self, project: &str, n: i64) -> Result<Option<Document>> {
        self.connection
            .query_row(
                &format!("SELECT {DOCUMENT_COLUMNS} WHERE d.n=?1 AND d.project=?2"),
                params![n, project],
                document_row,
            )
            .optional()
            .context("read document")?
            .transpose()
    }

    fn document_folder_path(
        &self,
        project: &str,
        folder: Option<&str>,
    ) -> Result<Vec<DocumentFolder>> {
        let mut path = Vec::new();
        let mut folder = folder
            .map(|id| self.require_folder(project, id))
            .transpose()?;
        while let Some(current) = folder {
            let row = self.connection.query_row(
                "SELECT n, project, parent, name, created FROM document_folders WHERE n=?1 AND project=?2",
                params![current, project],
                folder_row,
            ).context("read document folder path")??;
            folder = row.parent.as_deref().and_then(|id| parse_id(id, 'F'));
            path.push(row);
        }
        path.reverse();
        Ok(path)
    }

    fn require_folder(&self, project: &str, id: &str) -> Result<i64> {
        parse_id(id, 'F')
            .map(|n| {
                self.connection
                    .query_row(
                        "SELECT n FROM document_folders WHERE n=?1 AND project=?2",
                        params![n, project],
                        |row| row.get(0),
                    )
                    .optional()
                    .context("look up document folder")
            })
            .transpose()?
            .flatten()
            .ok_or_else(|| refuse(format!("project {project} has no folder {id}"), vec![]))
    }

    fn require_document(&self, project: &str, id: &str) -> Result<i64> {
        parse_id(id, 'D')
            .map(|n| {
                self.connection
                    .query_row(
                        "SELECT n FROM documents WHERE n=?1 AND project=?2",
                        params![n, project],
                        |row| row.get(0),
                    )
                    .optional()
                    .context("look up document")
            })
            .transpose()?
            .flatten()
            .ok_or_else(|| refuse(format!("project {project} has no document {id}"), vec![]))
    }

    fn folder_parent(&self, n: i64) -> Result<Option<i64>> {
        self.connection
            .query_row(
                "SELECT parent FROM document_folders WHERE n=?1",
                [n],
                |row| row.get(0),
            )
            .context("read document folder parent")
    }

    fn refuse_sibling(
        &self,
        project: &str,
        parent: Option<i64>,
        name: &str,
        except: Option<i64>,
    ) -> Result<()> {
        let taken: bool = self
            .connection
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM document_folders WHERE project=?1 AND parent IS ?2
                    AND name=?3 COLLATE NOCASE AND n IS NOT ?4)",
                params![project, parent, name, except],
                |row| row.get(0),
            )
            .context("check sibling folder names")?;
        if taken {
            return Err(refuse(
                format!("a folder named {name:?} already exists there"),
                vec![],
            ));
        }
        Ok(())
    }

    fn published_as(&self, project: &str, artifact: &str) -> Result<Option<String>> {
        self.connection
            .query_row(
                "SELECT d.n FROM document_revisions r JOIN documents d ON d.n=r.document
                 WHERE r.artifact=?1 AND d.project=?2 LIMIT 1",
                params![artifact, project],
                |row| row.get::<_, i64>(0),
            )
            .optional()
            .context("look up published artifact")
            .map(|n| n.map(document_id))
    }

    #[allow(clippy::too_many_arguments)]
    fn insert_revision(
        &self,
        document: i64,
        number: u32,
        artifact: &str,
        note: Option<&str>,
        at: &str,
        actor: Actor,
        links: &DocumentLinks,
    ) -> Result<()> {
        self.connection
            .execute(
                "INSERT INTO document_revisions(document,number,artifact,note,at,actor,links)
                 VALUES(?1,?2,?3,?4,?5,?6,?7)",
                params![
                    document,
                    number,
                    artifact,
                    note,
                    at,
                    serde_json::to_string(&actor).context("encode revision actor")?,
                    serde_json::to_string(links).context("encode revision links")?,
                ],
            )
            .context("record document revision")?;
        Ok(())
    }

    fn touch_document(&self, n: i64, at: &str) -> Result<()> {
        self.connection
            .execute("UPDATE documents SET updated=?1 WHERE n=?2", params![at, n])
            .context("update document time")?;
        Ok(())
    }
}

fn folder_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Result<DocumentFolder>> {
    let created: String = row.get(4)?;
    Ok(Ok(DocumentFolder {
        id: folder_id(row.get(0)?),
        project: row.get(1)?,
        parent: row.get::<_, Option<i64>>(2)?.map(folder_id),
        name: row.get(3)?,
        created: match created.parse().context("parse folder creation time") {
            Ok(at) => at,
            Err(error) => return Ok(Err(error)),
        },
    }))
}

fn document_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Result<Document>> {
    let created: String = row.get(6)?;
    let updated: String = row.get(7)?;
    let (created, updated) = match (created.parse(), updated.parse()) {
        (Ok(created), Ok(updated)) => (created, updated),
        (Err(error), _) | (_, Err(error)) => {
            return Ok(Err(anyhow::Error::new(error).context("parse document time")));
        }
    };
    Ok(Ok(Document {
        id: document_id(row.get(0)?),
        project: row.get(1)?,
        folder: row.get::<_, Option<i64>>(2)?.map(folder_id),
        title: row.get(3)?,
        doc_type: row.get(4)?,
        description: row.get(5)?,
        created,
        updated,
        revision: row.get(8)?,
        artifact: row.get(9)?,
        withheld: false,
    }))
}

fn folder_id(n: i64) -> String {
    format!("F-{n}")
}

fn document_id(n: i64) -> String {
    format!("D-{n}")
}

fn parse_id(id: &str, prefix: char) -> Option<i64> {
    let digits = id.strip_prefix(prefix)?.strip_prefix('-')?;
    (!digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()))
        .then(|| digits.parse().ok())
        .flatten()
        .filter(|&n| n > 0)
}

fn text(what: &str, value: &str, max: usize) -> Result<String> {
    let value = value.trim();
    if value.is_empty() {
        return Err(refuse(format!("{what} must not be empty"), vec![]));
    }
    if value.chars().count() > max || value.chars().any(char::is_control) {
        return Err(refuse(
            format!("{what} must be one line of at most {max} characters"),
            vec![],
        ));
    }
    Ok(value.to_owned())
}

fn optional_text(what: &str, value: Option<String>, max: usize) -> Result<Option<String>> {
    let Some(value) = value.map(|value| value.trim().to_owned()) else {
        return Ok(None);
    };
    if value.is_empty() {
        return Ok(None);
    }
    if value.chars().count() > max {
        return Err(refuse(
            format!("{what} must be at most {max} characters"),
            vec![],
        ));
    }
    Ok(Some(value))
}

fn distinct(values: Vec<String>, what: &str) -> Result<Vec<String>> {
    let mut seen = Vec::new();
    for value in values {
        let value = value.trim().to_owned();
        if !value.is_empty() && !seen.contains(&value) {
            seen.push(value);
        }
    }
    if seen.len() > LINKS_MAX {
        return Err(refuse(
            format!("link at most {LINKS_MAX} {what} references"),
            vec![],
        ));
    }
    Ok(seen)
}

#[cfg(test)]
#[path = "project_documents_tests.rs"]
mod tests;
