//! `corral doc`: the owner's Insight › Documents tree from the command line.

use std::{io::Write, path::Path};

use anyhow::Result;
use clap::{Args, Subcommand};
use corral_engine::{DocumentLinks, DocumentOp, Engine, error::refuse};

use serde_json::json;

use crate::{lens::terminal, output::Output};

#[derive(Subcommand)]
pub(crate) enum DocCommand {
    /// Show a project's folders and documents.
    List { project: String },
    /// Show one document and its revisions, newest first.
    Show { project: String, document: String },
    /// Create, rename or move folders.
    #[command(subcommand)]
    Folder(FolderCommand),
    /// Publish a new document from an exact artifact reference.
    Publish {
        project: String,
        artifact: String,
        #[arg(long)]
        title: String,
        /// Report, guide, decision, design or any other type; never a location.
        #[arg(long = "type")]
        doc_type: String,
        /// Destination folder ID (F-<n>); the root when absent.
        #[arg(long)]
        folder: Option<String>,
        #[arg(long)]
        description: Option<String>,
        #[command(flatten)]
        links: LinkArgs,
    },
    /// Add a revision publishing another exact artifact reference.
    Revise {
        project: String,
        document: String,
        artifact: String,
        /// What changed.
        #[arg(long)]
        note: Option<String>,
        /// The revision you reviewed; refuses if the document has moved on.
        #[arg(long)]
        base: Option<u32>,
        #[command(flatten)]
        links: LinkArgs,
    },
    /// Move a document to another folder (F-<n>) or, without --folder, the root.
    Move {
        project: String,
        document: String,
        #[arg(long)]
        folder: Option<String>,
    },
    /// Change a document's title, type or description (an empty description clears it).
    Rename {
        project: String,
        document: String,
        #[arg(long)]
        title: Option<String>,
        #[arg(long = "type")]
        doc_type: Option<String>,
        #[arg(long)]
        description: Option<String>,
    },
}

#[derive(Subcommand)]
pub(crate) enum FolderCommand {
    Create {
        project: String,
        name: String,
        #[arg(long)]
        parent: Option<String>,
    },
    Rename {
        project: String,
        folder: String,
        name: String,
    },
    /// Move a folder under another (F-<n>) or, without --parent, to the root.
    Move {
        project: String,
        folder: String,
        #[arg(long)]
        parent: Option<String>,
    },
}

#[derive(Args)]
pub(crate) struct LinkArgs {
    /// Related task of the same project (repeatable).
    #[arg(long = "task")]
    tasks: Vec<String>,
    /// Supporting artifact reference (repeatable).
    #[arg(long = "evidence")]
    evidence: Vec<String>,
    /// Related lens ID (repeatable).
    #[arg(long = "lens")]
    lenses: Vec<String>,
}

impl From<LinkArgs> for DocumentLinks {
    fn from(links: LinkArgs) -> Self {
        Self {
            tasks: links.tasks,
            evidence: links.evidence,
            lenses: links.lenses,
        }
    }
}

pub(crate) fn run(root: &Path, command: DocCommand, out: &mut Output<'_>) -> Result<u8> {
    let engine = Engine::open(root)?;
    let op = match command {
        DocCommand::List { project } => {
            let tree = engine.document_tree(&project)?;
            out.value(&tree, |out, tree| {
                if tree.folders.is_empty() && tree.documents.is_empty() {
                    return writeln!(out, "No documents in {}", terminal(&tree.project));
                }
                for folder in &tree.folders {
                    writeln!(
                        out,
                        "{}\tfolder\t{}\t{}",
                        folder.id,
                        folder.parent.as_deref().unwrap_or("-"),
                        terminal(&folder.name)
                    )?;
                }
                for document in &tree.documents {
                    writeln!(
                        out,
                        "{}\t{}\t{}\t{} r{} {}",
                        document.id,
                        terminal(&document.doc_type),
                        document.folder.as_deref().unwrap_or("-"),
                        terminal(&document.title),
                        document.revision,
                        document.artifact
                    )?;
                }
                Ok(())
            })?;
            return Ok(0);
        }
        DocCommand::Show { project, document } => {
            let detail = engine
                .document_detail(&project, &document)?
                .ok_or_else(|| {
                    refuse(
                        format!("project {project} has no document {document}"),
                        vec![],
                    )
                })?;
            out.value(&detail, |out, detail| {
                let path = detail
                    .path
                    .iter()
                    .map(|folder| terminal(&folder.name).into_owned())
                    .collect::<Vec<_>>()
                    .join(" › ");
                writeln!(
                    out,
                    "{} {} ({}) in /{path}",
                    detail.document.id,
                    terminal(&detail.document.title),
                    terminal(&detail.document.doc_type)
                )?;
                for revision in &detail.revisions {
                    writeln!(
                        out,
                        "  r{} {} {}",
                        revision.number,
                        if revision.withheld {
                            "(source moved to another project)"
                        } else {
                            revision.artifact.as_str()
                        },
                        terminal(revision.note.as_deref().unwrap_or(""))
                    )?;
                }
                Ok(())
            })?;
            return Ok(0);
        }
        DocCommand::Folder(FolderCommand::Create {
            project,
            name,
            parent,
        }) => DocumentOp::FolderCreate {
            project,
            parent,
            name,
        },
        DocCommand::Folder(FolderCommand::Rename {
            project,
            folder,
            name,
        }) => DocumentOp::FolderRename {
            project,
            folder,
            name,
        },
        DocCommand::Folder(FolderCommand::Move {
            project,
            folder,
            parent,
        }) => DocumentOp::FolderMove {
            project,
            folder,
            parent,
        },
        DocCommand::Publish {
            project,
            artifact,
            title,
            doc_type,
            folder,
            description,
            links,
        } => DocumentOp::Publish {
            project,
            folder,
            title,
            doc_type,
            artifact,
            description,
            links: links.into(),
        },
        DocCommand::Revise {
            project,
            document,
            artifact,
            note,
            base,
            links,
        } => DocumentOp::Revise {
            project,
            document,
            artifact,
            note,
            base,
            links: links.into(),
        },
        DocCommand::Move {
            project,
            document,
            folder,
        } => DocumentOp::Move {
            project,
            document,
            folder,
        },
        DocCommand::Rename {
            project,
            document,
            title,
            doc_type,
            description,
        } => DocumentOp::Rename {
            project,
            document,
            title,
            doc_type,
            description,
        },
    };
    let id = engine.apply_document(op)?;
    out.value(&json!({ "id": id }), |out, _| writeln!(out, "{id}"))?;
    Ok(0)
}
