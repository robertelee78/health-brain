mod anchors;
mod export;
mod graph;
mod install;
mod inventory;
mod navigation;
mod overlay;
mod resolution;
mod review;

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
    /// Verify the decision for every visual finding against the original bundle
    Resolve(Edition),
    /// Validate and atomically create a reviewed SQLite edition at a new path
    Export {
        #[command(flatten)]
        edition: Edition,
        #[arg(long)]
        output: PathBuf,
    },
    /// Install or repair a verified user-local runtime
    Install(install::Install),
    /// Show invoked and installed versions, paths and receipt
    Status,
    /// Check the managed installation without changing it
    Doctor,
    /// Check for or apply a compatible signed release
    Update {
        #[arg(long)]
        check: bool,
    },
    /// Remove unchanged managed runtime files; keep book data
    Uninstall {
        #[arg(long)]
        dry_run: bool,
    },
    /// Verify and inventory a source bundle, emitting JSON to stdout
    Import(Source),
    /// Build a local source directory for inspection, not a publication
    Index {
        #[command(flatten)]
        source: Source,
        #[arg(long)]
        overlay: PathBuf,
        #[arg(long)]
        output: PathBuf,
    },
    /// Reconcile original discovery hints or find an exact modern alias
    Hints(graph::hints::Args),
    /// Validate reviewed links or look up evidence grouped by contextual role
    Identity(graph::identity::Args),
    /// Build or query the reviewed historical and modern name index
    Names(graph::names::Args),
    /// Capture two independent readings, or compare frozen readings offline
    Readings(graph::readings::Args),
    /// Replay complete unit ledgers offline and freeze revision-qualified evidence
    Freeze(graph::freeze::Args),
    /// Show the next source dispute or record one evidence-backed decision
    Adjudicate(graph::cards::Args),
    /// Inspect reading links or table structure in source order
    Reading {
        file: PathBuf,
        #[arg(long)]
        tables: bool,
        /// Reviewed cell-to-scope links (JSON array)
        #[arg(long, requires = "tables")]
        reviews: Option<PathBuf>,
    },
    /// Export or check the compiled relationship contract and inspect typed proposals
    Registry(graph::registry::Args),
    /// Run the sealed offline pilot; never writes to the graph or reader inputs
    Shadow {
        #[arg(long)]
        db: PathBuf,
        /// Use the pinned blind section inventory instead of the original pilot
        #[arg(long)]
        inventory: Option<PathBuf>,
        /// Offline development screen: JSON list of unit IDs, expanded to complete articles.
        #[arg(long, conflicts_with = "inventory")]
        development: Option<PathBuf>,
        /// New private decision file (stdout contains only coverage and digests)
        #[arg(long)]
        output: PathBuf,
    },
    /// Replay a frozen private experiment offline; never invokes a reader
    Benchmark(graph::benchmark::Args),
    /// Reconcile private vocabulary decisions against frozen evidence, without adoption
    Vocabulary(graph::benchmark::Args),
    /// Inspect compact evidence or expand an assertion in an unverified snapshot
    Query(graph::query::Args),
    /// Compare frozen assertion sets offline, without inference
    Score(graph::score::Args),
    /// Validate source-anchored observation proposals, not editorial approval
    Claims { file: PathBuf, input: PathBuf },
    /// Inspect or verify ordered source evidence in a reviewed edition
    Evidence {
        file: PathBuf,
        #[arg(long, required_unless_present = "verify", conflicts_with = "verify")]
        unit: Option<String>,
        /// JSON evidence array previously returned by this command
        #[arg(long)]
        verify: Option<PathBuf>,
    },
    /// Open a section, original passage, unit or cited page
    Browse(navigation::Browse),
    /// Find an exact word in the installed edition, ten occurrences at a time
    Lookup {
        word: String,
        #[arg(long, default_value_t = 0)]
        after: u64,
    },
    /// Check the visual review ledger and list scans with open findings
    Review {
        #[command(flatten)]
        source: Source,
        #[arg(long)]
        ledger: PathBuf,
    },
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

#[derive(Args)]
struct Edition {
    #[command(flatten)]
    source: Source,
    #[arg(long)]
    overlay: PathBuf,
    #[arg(long)]
    ledger: PathBuf,
    #[arg(long)]
    resolutions: PathBuf,
}

struct Reviewed {
    book: inventory::Inventory,
    anchors: anchors::Anchors,
    structure: overlay::Structure,
    review: review::Review,
    register: resolution::Register,
}

impl Edition {
    fn load(&self) -> Result<Reviewed> {
        let root = &self.source.root;
        let book = inventory::import(root, &self.source.manifest)?;
        let anchors = anchors::build(root, &book)?;
        let structure = overlay::apply(root, &book, &anchors, overlay::read(&self.overlay)?)?;
        let review = review::Review::read(&self.ledger, &book)?;
        let register = resolution::Register::read(&self.resolutions)?;
        register.validate(root, &book, &review, &structure)?;
        Ok(Reviewed {
            book,
            anchors,
            structure,
            review,
            register,
        })
    }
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
        Command::Export { edition, output } => {
            export::export(&output, &edition.source.root, &edition.load()?)
        }
        Command::Resolve(edition) => {
            let r = edition.load()?;
            emit(&serde_json::json!({
                "revision": r.book.revision,
                "scans": r.review.scans.len(),
                "segments": r.anchors.segments.len(),
                "units": r.structure.units.len(),
                "decisions": r.register.decisions.len(),
            }))
        }
        Command::Install(args) => install::install(args),
        Command::Status => install::diagnostics::status(),
        Command::Doctor => install::diagnostics::doctor(),
        Command::Update { check } => install::update::update(check),
        Command::Uninstall { dry_run } => install::uninstall::uninstall(dry_run),
        Command::Import(source) => emit(&inventory::import(&source.root, &source.manifest)?),
        Command::Hints(args) => graph::hints::run(args),
        Command::Identity(args) => graph::identity::run(args),
        Command::Names(args) => graph::names::run(args),
        Command::Readings(args) => graph::readings::run(args),
        Command::Freeze(args) => graph::freeze::run(args),
        Command::Adjudicate(args) => emit(&graph::readings::adjudicate(args)?),
        Command::Registry(args) => emit(&graph::registry::run(args)?),
        Command::Benchmark(args) => emit(&graph::benchmark::run(args)?),
        Command::Vocabulary(args) => emit(&graph::benchmark::vocabulary::run(args)?),
        Command::Query(args) => emit(&graph::query::run(args)?),
        Command::Score(args) => emit(&graph::score::run(args)?),
        Command::Shadow {
            db,
            inventory,
            development,
            output,
        } => match development {
            Some(selection) => graph::readings::screen(&db, &selection, &output),
            None => graph::shadow::run(&db, &output, inventory.as_deref()),
        },
        Command::Reading {
            file,
            tables,
            reviews,
        } => {
            let source = graph::Source::open(&file)?;
            graph::reading(&source, tables, reviews.as_deref())
        }
        Command::Claims { file, input } => {
            let source = graph::Source::open(&file)?;
            emit(&graph::claims::inspect(&source, &input)?)
        }
        Command::Evidence {
            mut file,
            unit,
            verify,
        } => {
            if file == std::path::Path::new("@book") {
                file = install::installed_pack()?.0;
            }
            let source = graph::Source::open(&file)?;
            if let Some(input) = verify {
                let evidence: Vec<graph::Evidence> =
                    serde_json::from_reader(std::io::BufReader::new(std::fs::File::open(input)?))?;
                source.verify(&evidence)?;
                emit(&evidence)
            } else {
                emit(&source.evidence(&unit.expect("clap requires a unit"))?)
            }
        }
        Command::Browse(mut query) => {
            if query.file == std::path::Path::new("@book") {
                query.file = install::installed_pack()?.0;
            }
            emit(&navigation::browse(query)?)
        }
        Command::Lookup { word, after } => {
            let (book, index) = install::installed_pack()?;
            emit(&navigation::lookup(&book, &index, &word, after)?)
        }
        Command::Index {
            source,
            overlay,
            output,
        } => {
            let book = inventory::import(&source.root, &source.manifest)?;
            let index = anchors::build(&source.root, &book)?;
            let structure = overlay::apply(&source.root, &book, &index, overlay::read(&overlay)?)?;
            navigation::create(&output, |db| {
                navigation::index(db, &source.root, &book, &structure)
            })
        }
        Command::Review { source, ledger } => {
            let book = inventory::import(&source.root, &source.manifest)?;
            emit(&review::Review::read(&ledger, &book)?.summary())
        }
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
