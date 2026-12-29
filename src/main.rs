mod inventory;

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
    /// Verify and inventory a source bundle, emitting JSON to stdout
    Import(Source),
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
        Command::Import(source) => emit(&inventory::import(&source.root, &source.manifest)?),
    }
}
