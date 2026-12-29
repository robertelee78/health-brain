mod anchors;
mod install;
mod inventory;
mod overlay;

use anyhow::Result;
use clap::{Args, Parser, Subcommand};
use std::{
    io::{self, BufWriter, Write},
    path::PathBuf,
};

#[derive(Parser)]
#[command(version, about = "Inspect and compile historical source evidence")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Args)]
struct Source {
    /// Directory containing the immutable input bundle
    #[arg(long, default_value = ".")]
    root: PathBuf,
    /// Edition manifest (relative to the current directory)
    #[arg(long)]
    manifest: PathBuf,
}

#[derive(Subcommand)]
enum Command {
    /// Install or repair a verified user-local runtime
    Install(install::Install),
    /// Verify and inventory a source bundle, emitting JSON to stdout
    Import(Source),
    /// Apply reviewed subject boundaries without modifying the transcription
    Structure {
        #[command(flatten)]
        source: Source,
        #[arg(long)]
        overlay: PathBuf,
    },
    /// Emit exact segment offsets and residual text spans, or look up one word
    Anchors {
        #[command(flatten)]
        source: Source,
        #[arg(long)]
        word: Option<String>,
    },
}

fn emit(value: &impl serde::Serialize) -> Result<()> {
    let mut out = BufWriter::new(io::stdout().lock());
    serde_json::to_writer(&mut out, value)?;
    writeln!(out)?;
    out.flush()?;
    Ok(())
}

fn main() -> Result<()> {
    match Cli::parse().command {
        Command::Install(args) => install::install(args),
        Command::Import(source) => emit(&inventory::import(&source.root, &source.manifest)?),
        Command::Structure { source, overlay } => {
            let book = inventory::import(&source.root, &source.manifest)?;
            let index = anchors::build(&source.root, &book)?;
            emit(&overlay::apply(
                &source.root,
                &book,
                &index,
                overlay::read(&overlay)?,
            )?)
        }
        Command::Anchors { source, word } => {
            let book = inventory::import(&source.root, &source.manifest)?;
            let index = anchors::build(&source.root, &book)?;
            match word {
                Some(word) => emit(&index.lookup(&word)),
                None => emit(&index),
            }
        }
    }
}
