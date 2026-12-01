use std::io::Write;

use anyhow::{Result, bail};
use clap::{Args as ClapArgs, Subcommand};
use serde::Serialize;

use crate::output::Output;

#[derive(ClapArgs)]
pub(crate) struct Args {
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// List built-in guides and their IDs.
    List,
    /// Search built-in guide sections for words or a phrase.
    Search {
        #[arg(required = true, value_name = "QUERY", num_args = 1..)]
        query: Vec<String>,
    },
    /// Open a guide introduction or section by ID (guide or guide#section).
    Open {
        #[arg(value_name = "GUIDE[#SECTION]")]
        id: String,
    },
}

#[derive(Serialize)]
struct List<'a> {
    build: &'a corral_guides::Build,
    guides: Vec<&'a corral_guides::Section>,
}

#[derive(Serialize)]
struct Search<'a> {
    build: &'a corral_guides::Build,
    query: &'a str,
    results: Vec<&'a corral_guides::Section>,
}

#[derive(Serialize)]
struct Open<'a> {
    build: &'a corral_guides::Build,
    section: &'a corral_guides::Section,
}

pub(crate) fn run(args: Args, out: &mut Output<'_>) -> Result<u8> {
    let bundle = corral_guides::bundle();
    match args.command {
        None | Some(Command::List) => {
            let result = List {
                build: bundle.build(),
                guides: bundle.guides(),
            };
            let program = out.program;
            out.value(&result, |out, result| {
                writeln!(out, "Built-in guides (version {}, schema {}, digest {}):", result.build.version, result.build.schema, result.build.digest)?;
                for guide in &result.guides {
                    writeln!(out, "  {}  {}", guide.id, guide.guide_title)?;
                }
                writeln!(out, "\nSearch: {program} guide search <query>\nOpen: {program} guide open <guide[#section]>")
            })?;
        }
        Some(Command::Search { query }) => {
            let query = query.join(" ");
            let result = Search {
                build: bundle.build(),
                query: &query,
                results: bundle.search(&query),
            };
            let program = out.program;
            out.value(&result, |out, result| {
                if result.results.is_empty() {
                    writeln!(out, "No guide sections match {:?}. Try fewer words or browse with `{program} guide list`.", result.query)?;
                } else {
                    for section in &result.results {
                        writeln!(
                            out,
                            "{}  {} — {}",
                            section.id, section.guide_title, section.title
                        )?;
                    }
                    writeln!(
                        out,
                        "\nOpen a result: {program} guide open '<guide[#section]>'"
                    )?;
                }
                Ok(())
            })?;
        }
        Some(Command::Open { id }) => {
            let Some(section) = bundle.open(&id) else {
                bail!(
                    "unknown guide or section {id:?}; use `{} guide list` or `{} guide search <query>`",
                    out.program,
                    out.program
                );
            };
            let result = Open {
                build: bundle.build(),
                section,
            };
            let program = out.program;
            out.value(&result, |out, result| {
                let section = result.section;
                writeln!(out, "# {}\n\n{}", section.title, section.markdown)?;
                if !section.id.contains('#') {
                    let sections = bundle.sections(&section.id);
                    if sections.len() > 1 {
                        writeln!(out, "\nIn this guide:")?;
                        for heading in sections.into_iter().skip(1) {
                            writeln!(
                                out,
                                "  {}: {program} guide open '{}'",
                                heading.title, heading.id
                            )?;
                        }
                    }
                }
                if !section.links.is_empty() {
                    writeln!(out, "\nReferences:")?;
                    for link in &section.links {
                        if link.local {
                            writeln!(
                                out,
                                "  {}: {program} guide open '{}'",
                                link.label, link.target
                            )?;
                        } else {
                            writeln!(out, "  {}: {} (external)", link.label, link.target)?;
                        }
                    }
                }
                Ok(())
            })?;
        }
    }
    Ok(0)
}
