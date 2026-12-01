//! The owner's curation forms: one draft per operation, the fields each shows, and the
//! `DocumentOp` it sends. Nothing is checked here: an empty name, an artifact of another project
//! or a folder moved into itself goes out as typed and the engine's refusal says why.

use corral_types::{DocumentLinks, DocumentOp, Op};

/// The operation a form sends.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FormKind {
    NewFolder,
    RenameFolder {
        folder: String,
    },
    MoveFolder {
        folder: String,
    },
    Publish,
    /// Publish the artifact the owner chose in Artifacts: its exact reference is bound, never
    /// typed.
    AddArtifact {
        reference: String,
    },
    /// `base`: the revision the owner saw, so a newer one refuses rather than being overtaken.
    Revise {
        document: String,
        base: u32,
    },
    MoveDocument {
        document: String,
    },
    /// The document's words as they were, so only what changed is sent.
    RenameDocument {
        document: String,
        title: String,
        doc_type: String,
        description: String,
    },
}

/// A field a form shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Field {
    Name,
    Title,
    Type,
    Artifact,
    Description,
    Note,
    Tasks,
    Evidence,
    Lenses,
}

impl Field {
    pub const fn label(self) -> &'static str {
        match self {
            Field::Name => "Name",
            Field::Title => "Title",
            Field::Type => "Type",
            Field::Artifact => "Artifact reference",
            Field::Description => "Description (optional)",
            Field::Note => "What changed (optional)",
            Field::Tasks => "Related tasks (optional)",
            Field::Evidence => "Evidence artifacts (optional)",
            Field::Lenses => "Lenses (optional)",
        }
    }

    pub const fn placeholder(self) -> &'static str {
        match self {
            Field::Name => "Folder name",
            Field::Title => "Document title",
            Field::Type => "report, guide, decision, design, reference…",
            Field::Artifact => "Exact reference, such as T-12:3 or corral:4",
            Field::Description => "One line on what it is",
            Field::Note => "A line for the revision list",
            Field::Tasks => "T-12, T-15",
            Field::Evidence => "T-12:2, T-15:1",
            Field::Lenses => "Lens IDs",
        }
    }

    pub const fn slug(self) -> &'static str {
        match self {
            Field::Name => "name",
            Field::Title => "title",
            Field::Type => "type",
            Field::Artifact => "artifact",
            Field::Description => "description",
            Field::Note => "note",
            Field::Tasks => "tasks",
            Field::Evidence => "evidence",
            Field::Lenses => "lenses",
        }
    }
}

/// An open form and what is typed in it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Draft {
    pub kind: FormKind,
    /// A folder's name or a document's title.
    pub name: String,
    pub doc_type: String,
    pub artifact: String,
    pub description: String,
    pub note: String,
    pub tasks: String,
    pub evidence: String,
    pub lenses: String,
    /// The destination folder; none for the root.
    pub place: Option<String>,
}

impl Draft {
    /// A form for `kind` with nothing typed, its destination `place`.
    pub fn new(kind: FormKind, place: Option<String>) -> Draft {
        let mut draft = Draft {
            kind,
            name: String::new(),
            doc_type: String::new(),
            artifact: String::new(),
            description: String::new(),
            note: String::new(),
            tasks: String::new(),
            evidence: String::new(),
            lenses: String::new(),
            place,
        };
        if let FormKind::AddArtifact { reference } = &draft.kind {
            draft.artifact = reference.clone();
        }
        if let FormKind::RenameDocument {
            title,
            doc_type,
            description,
            ..
        } = &draft.kind
        {
            draft.name = title.clone();
            draft.doc_type = doc_type.clone();
            draft.description = description.clone();
        }
        draft
    }

    pub fn fields(&self) -> &'static [Field] {
        match self.kind {
            FormKind::NewFolder | FormKind::RenameFolder { .. } => &[Field::Name],
            FormKind::MoveFolder { .. } | FormKind::MoveDocument { .. } => &[],
            FormKind::Publish => &[
                Field::Artifact,
                Field::Title,
                Field::Type,
                Field::Description,
                Field::Tasks,
                Field::Evidence,
                Field::Lenses,
            ],
            FormKind::AddArtifact { .. } => &[
                Field::Title,
                Field::Type,
                Field::Description,
                Field::Tasks,
                Field::Evidence,
                Field::Lenses,
            ],
            FormKind::Revise { .. } => &[
                Field::Artifact,
                Field::Note,
                Field::Tasks,
                Field::Evidence,
                Field::Lenses,
            ],
            FormKind::RenameDocument { .. } => &[Field::Title, Field::Type, Field::Description],
        }
    }

    /// Whether the form chooses a destination folder.
    pub fn places(&self) -> bool {
        matches!(
            self.kind,
            FormKind::NewFolder
                | FormKind::MoveFolder { .. }
                | FormKind::Publish
                | FormKind::AddArtifact { .. }
                | FormKind::MoveDocument { .. }
        )
    }

    pub fn value(&self, field: Field) -> &str {
        match field {
            Field::Name | Field::Title => &self.name,
            Field::Type => &self.doc_type,
            Field::Artifact => &self.artifact,
            Field::Description => &self.description,
            Field::Note => &self.note,
            Field::Tasks => &self.tasks,
            Field::Evidence => &self.evidence,
            Field::Lenses => &self.lenses,
        }
    }

    pub fn set(&mut self, field: Field, value: String) {
        let slot = match field {
            Field::Name | Field::Title => &mut self.name,
            Field::Type => &mut self.doc_type,
            Field::Artifact => &mut self.artifact,
            Field::Description => &mut self.description,
            Field::Note => &mut self.note,
            Field::Tasks => &mut self.tasks,
            Field::Evidence => &mut self.evidence,
            Field::Lenses => &mut self.lenses,
        };
        *slot = value;
    }

    pub fn title(&self) -> String {
        match &self.kind {
            FormKind::NewFolder => "New folder".into(),
            FormKind::RenameFolder { folder } => format!("Rename folder {folder}"),
            FormKind::MoveFolder { folder } => format!("Move folder {folder}"),
            FormKind::Publish => "Publish a document".into(),
            FormKind::AddArtifact { reference } => format!("Add {reference} to Documents"),
            FormKind::Revise { document, base } => {
                format!("Revise {document} (current revision {base})")
            }
            FormKind::MoveDocument { document } => format!("Move document {document}"),
            FormKind::RenameDocument { document, .. } => format!("Rename document {document}"),
        }
    }

    /// A line under the title saying what the form does.
    pub fn lead(&self) -> &'static str {
        match self.kind {
            FormKind::NewFolder => "A folder holds documents and other folders.",
            FormKind::RenameFolder { .. } => "Links to the documents inside stay as they are.",
            FormKind::MoveFolder { .. } => {
                "Everything inside moves with it; corrald refuses a move into the folder itself or one of its subfolders."
            }
            FormKind::Publish => {
                "The document shows the artifact the reference names; it is linked, never copied. Related tasks, evidence and lenses are linked by reference only."
            }
            FormKind::AddArtifact { .. } => {
                "The document shows this exact artifact revision; it is linked, never copied, and stays in Artifacts and its task's history."
            }
            FormKind::Revise { .. } => {
                "The new revision becomes current; older ones stay listed and readable."
            }
            FormKind::MoveDocument { .. } => "Its address and revisions stay as they are.",
            FormKind::RenameDocument { .. } => {
                "Its address stays as it is. An emptied description is cleared."
            }
        }
    }

    pub fn submit(&self) -> &'static str {
        match self.kind {
            FormKind::NewFolder => "Create folder",
            FormKind::RenameFolder { .. } | FormKind::RenameDocument { .. } => "Rename",
            FormKind::MoveFolder { .. } | FormKind::MoveDocument { .. } => "Move here",
            FormKind::Publish => "Publish",
            FormKind::AddArtifact { .. } => "Add to Documents",
            FormKind::Revise { .. } => "Add revision",
        }
    }

    /// The operation the form sends for `project`, as typed.
    pub fn op(&self, project: &str) -> Op {
        let project = project.to_owned();
        let trimmed = |text: &str| text.trim().to_owned();
        let optional = |text: &str| Some(text.trim().to_owned()).filter(|text| !text.is_empty());
        let links = || DocumentLinks {
            tasks: list(&self.tasks),
            evidence: list(&self.evidence),
            lenses: list(&self.lenses),
        };
        Op::Document(match &self.kind {
            FormKind::NewFolder => DocumentOp::FolderCreate {
                project,
                parent: self.place.clone(),
                name: trimmed(&self.name),
            },
            FormKind::RenameFolder { folder } => DocumentOp::FolderRename {
                project,
                folder: folder.clone(),
                name: trimmed(&self.name),
            },
            FormKind::MoveFolder { folder } => DocumentOp::FolderMove {
                project,
                folder: folder.clone(),
                parent: self.place.clone(),
            },
            FormKind::Publish | FormKind::AddArtifact { .. } => DocumentOp::Publish {
                project,
                folder: self.place.clone(),
                title: trimmed(&self.name),
                doc_type: trimmed(&self.doc_type),
                artifact: match &self.kind {
                    FormKind::AddArtifact { reference } => reference.clone(),
                    _ => trimmed(&self.artifact),
                },
                description: optional(&self.description),
                links: links(),
            },
            FormKind::Revise { document, base } => DocumentOp::Revise {
                project,
                document: document.clone(),
                artifact: trimmed(&self.artifact),
                note: optional(&self.note),
                base: Some(*base),
                links: links(),
            },
            FormKind::MoveDocument { document } => DocumentOp::Move {
                project,
                document: document.clone(),
                folder: self.place.clone(),
            },
            FormKind::RenameDocument {
                document,
                title,
                doc_type,
                description,
            } => {
                let changed = |now: &str, was: &str| (now.trim() != was).then(|| trimmed(now));
                DocumentOp::Rename {
                    project,
                    document: document.clone(),
                    title: changed(&self.name, title),
                    doc_type: changed(&self.doc_type, doc_type),
                    description: changed(&self.description, description),
                }
            }
        })
    }
}

/// An artifact the owner is adding to Documents from its preview: the exact reference and the
/// project that owns it, with what its catalog row says to start the form from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Adding {
    pub project: String,
    pub reference: String,
    pub title: String,
    pub doc_type: String,
    pub description: Option<String>,
}

impl Adding {
    /// `artifact` in `project`, its type prefilled only where its kind is one of the usual types.
    pub fn of(artifact: &corral_types::Artifact, project: &str) -> Adding {
        let kind = artifact.kind.as_str();
        Adding {
            project: project.to_owned(),
            reference: artifact.reference(),
            title: artifact.title.clone(),
            doc_type: if super::TYPES.contains(&kind) {
                kind.to_owned()
            } else {
                String::new()
            },
            description: artifact.description.clone(),
        }
    }

    /// The form that publishes it at the root, prefilled and open to edit.
    pub fn draft(&self) -> Draft {
        let mut draft = Draft::new(
            FormKind::AddArtifact {
                reference: self.reference.clone(),
            },
            None,
        );
        draft.name = self.title.clone();
        draft.doc_type = self.doc_type.clone();
        draft.description = self.description.clone().unwrap_or_default();
        draft
    }
}

/// References typed as a list: separated by commas or white space.
fn list(text: &str) -> Vec<String> {
    text.split(|c: char| c == ',' || c.is_whitespace())
        .filter(|part| !part.is_empty())
        .map(str::to_owned)
        .collect()
}

/// The words a sent operation's buttons and receipts use.
pub fn op_label(op: &DocumentOp) -> &'static str {
    match op {
        DocumentOp::FolderCreate { .. } => "New folder",
        DocumentOp::FolderRename { .. } => "Rename folder",
        DocumentOp::FolderMove { .. } => "Move folder",
        DocumentOp::Publish { .. } => "Publish document",
        DocumentOp::Revise { .. } => "Revise document",
        DocumentOp::Move { .. } => "Move document",
        DocumentOp::Rename { .. } => "Rename document",
    }
}
