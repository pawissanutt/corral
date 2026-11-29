use std::io::Write;

use anyhow::{Context, Result};
use corral_engine::{Actor, Applied, ArtifactKind, Engine, artifacts::ArtifactNote, refuse};

use crate::{
    args::{self, ArtifactCommand},
    output::{self, Output},
};

pub(crate) fn artifact(
    engine: &Engine,
    out: &mut Output<'_>,
    command: ArtifactCommand,
) -> Result<()> {
    match command {
        ArtifactCommand::Add {
            owner,
            path,
            kind,
            title,
            replaces,
            description,
            featured,
        } => {
            let kind = match kind {
                Some(kind) => kind,
                None if engine.actor == Actor::Owner => ArtifactKind::Reference,
                None => {
                    let allowed = args::artifact_kinds()
                        .map(ArtifactKind::as_str)
                        .collect::<Vec<_>>()
                        .join(", ");
                    return Err(refuse(
                        format!("--kind is required; allowed values: {allowed}"),
                        vec![],
                    ));
                }
            };
            let artifact = engine.add_artifact_noted(
                &owner,
                &path,
                kind,
                title.as_deref(),
                replaces.as_deref(),
                ArtifactNote {
                    description: description.as_deref(),
                    featured,
                },
            )?;
            out.applied(&Applied {
                task: engine.store.get_task(&owner)?,
                artifact: Some(artifact),
                seq: engine.store.latest_seq()?,
                ..Applied::default()
            })
        }
        ArtifactCommand::List { owner, all } => {
            let artifacts = engine.list_artifacts(owner.as_deref())?;
            out.value(&artifacts, |out, artifacts| {
                artifacts
                    .iter()
                    .filter(|artifact| all || artifact.replaced_by.is_none())
                    .try_for_each(|artifact| output::artifact_line(out, artifact))
            })
        }
        ArtifactCommand::Show { reference } if out.json => {
            let artifact = engine.require_artifact_citation(&reference)?;
            out.value(&artifact, output::artifact_line)
        }
        ArtifactCommand::Show { reference } => out
            .stdout
            .write_all(&engine.show_artifact(&reference)?)
            .context("write artifact contents"),
        ArtifactCommand::ValidateDiagram { .. } => unreachable!("handled offline"),
    }
}
