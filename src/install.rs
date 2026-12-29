pub mod diagnostics;
mod release;
mod transaction;
pub mod uninstall;
pub mod update;

use std::{
    env,
    fs::{self, File, Metadata, OpenOptions},
    io::ErrorKind,
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::{Component, Path, PathBuf},
};

use anyhow::{Context, Result, bail, ensure};
use clap::Args;
use semver::Version;
use serde::{Deserialize, Serialize, de::DeserializeOwned};

use release::{Manifest, Release};
use transaction::Journal;

#[derive(Args)]
pub struct Install {
    /// Preview changes and conflicts without changing the installation
    #[arg(long)]
    dry_run: bool,
    /// Directory for the health-brain link (default: ~/.local/bin)
    #[arg(long)]
    bin_dir: Option<PathBuf>,
    /// Install only the executable, without the managed book and query assets
    #[arg(long)]
    cli_only: bool,
}

struct Layout {
    data: PathBuf,
    state: PathBuf,
    destination: PathBuf,
}

impl Layout {
    fn new(bin_dir: Option<PathBuf>) -> Result<Self> {
        let home = PathBuf::from(env::var_os("HOME").context("HOME not set")?);
        ensure!(home.is_absolute(), "HOME must be absolute");
        let xdg = |key, fallback| {
            env::var_os(key)
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
                .unwrap_or_else(|| home.join(fallback))
                .join("health-brain")
        };
        let bin = bin_dir.unwrap_or_else(|| home.join(".local/bin"));
        ensure!(!bin.as_os_str().is_empty(), "empty bin directory");
        let layout = Self {
            data: xdg("XDG_DATA_HOME", ".local/share"),
            state: xdg("XDG_STATE_HOME", ".local/state").join("install"),
            destination: std::path::absolute(bin)?.join("health-brain"),
        };
        for path in [&layout.state, &layout.data, &layout.destination] {
            ensure!(
                path.to_str().is_some() && !path.components().any(|c| c == Component::ParentDir),
                "expected a UTF-8 path without '..': {}",
                path.display()
            );
        }
        ensure!(
            !layout.destination.starts_with(&layout.state)
                && !layout.destination.starts_with(&layout.data)
                && !layout.data.starts_with(&layout.destination)
                && !layout.state.starts_with(&layout.destination),
            "conflict: bin destination overlaps managed paths: {}",
            layout.destination.display()
        );
        Ok(layout)
    }

    fn load(&self) -> Result<Plan> {
        let path = self.state.join("receipt.json");
        check_parents(&path)?;
        let receipt: Receipt = read_record(&path)?;
        let pack = match receipt.mode {
            Mode::Default => Some(read_record(&self.state.join("pack.json"))?),
            Mode::CliOnly => None,
        };
        let plan = Plan { receipt, pack };
        plan.validate(self)?;
        Ok(plan)
    }

    fn lock(&self) -> Result<File> {
        let path = self.state.join("lock");
        check_parents(&path)?;
        fs::create_dir_all(&self.state)?;
        if let Some(meta) = metadata(&path)? {
            ensure!(
                meta.is_file() && meta.nlink() == 1 && meta.len() == 0,
                "conflict: {}",
                path.display()
            );
        }
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .open(&path)?;
        file.try_lock()
            .context("another installation is in progress or locking failed")?;
        Ok(file)
    }
}

fn metadata(path: &Path) -> Result<Option<Metadata>> {
    match fs::symlink_metadata(path) {
        Ok(meta) => Ok(Some(meta)),
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(None),
        Err(err) => Err(err).with_context(|| format!("cannot inspect {}", path.display())),
    }
}

fn check_parents(path: &Path) -> Result<()> {
    for dir in path.ancestors().skip(1) {
        // These are system aliases on macOS, not user-managed directories.
        if cfg!(target_os = "macos") && (dir == Path::new("/var") || dir == Path::new("/tmp")) {
            continue;
        }
        if let Some(meta) = metadata(dir)? {
            ensure!(
                meta.is_dir(),
                "conflict: not a real directory: {}",
                dir.display()
            );
        }
    }
    Ok(())
}

fn read_record<T: DeserializeOwned>(path: &Path) -> Result<T> {
    let meta = fs::symlink_metadata(path)?;
    ensure!(
        meta.is_file() && meta.len() <= 1024 * 1024,
        "invalid record: {}",
        path.display()
    );
    serde_json::from_slice(&fs::read(path)?)
        .with_context(|| format!("unknown or invalid record: {}", path.display()))
}

#[derive(Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Asset {
    path: PathBuf,
    version: Version,
    length: u64,
    sha256: String,
}

impl Asset {
    fn new(path: PathBuf, component: &release::Component) -> Self {
        Self {
            path,
            version: component.version.clone(),
            length: component.length,
            sha256: component.sha256.clone(),
        }
    }

    fn check(&self, path: &Path, meta: &Metadata, executable: bool) -> Result<()> {
        let mode = if executable { 0o700 } else { 0o600 };
        ensure!(
            meta.is_file() && meta.mode() & 0o7777 == mode,
            "unexpected file type or permissions"
        );
        ensure!(meta.len() == self.length, "artifact length mismatch");
        ensure!(
            release::digest(path)? == self.sha256,
            "artifact digest mismatch"
        );
        Ok(())
    }
}

#[derive(Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "kebab-case")]
enum Mode {
    Default,
    CliOnly,
}

#[derive(Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Receipt {
    schema: u32,
    mode: Mode,
    target: String,
    version: Version,
    destination: PathBuf,
    link_target: PathBuf,
    cli: Asset,
}

#[derive(Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Pack {
    schema: u32,
    book: Asset,
    query: Asset,
}

#[derive(Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Plan {
    receipt: Receipt,
    pack: Option<Pack>,
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Item {
    Book,
    Query,
    Inventory,
    Cli,
    Link,
    Receipt,
}

impl Plan {
    // Validate recorded ownership independently of the files' current health.
    // A moved or damaged file is a conflict, never a new source of path data.
    fn validate(&self, layout: &Layout) -> Result<()> {
        let r = &self.receipt;
        let bin = r
            .destination
            .parent()
            .context("missing destination parent")?;
        ensure!(
            bin.is_absolute() && Layout::new(Some(bin.to_owned()))?.destination == r.destination,
            "invalid recorded bin destination"
        );
        let runtime = layout
            .data
            .join("runtime")
            .join(r.version.to_string())
            .join("health-brain");
        ensure!(
            r.schema == 1
                && r.target == release::target()?
                && r.cli.version == r.version
                && r.link_target == runtime
                && r.cli.path == runtime,
            "invalid runtime receipt"
        );
        let valid = |a: &Asset| {
            a.length > 0
                && a.sha256.len() == 64
                && a.sha256
                    .bytes()
                    .all(|c| c.is_ascii_digit() || matches!(c, b'a'..=b'f'))
        };
        ensure!(valid(&r.cli), "invalid recorded runtime digest");
        ensure!(
            self.pack.is_some() == (r.mode == Mode::Default),
            "inconsistent pack mode"
        );
        if let Some(pack) = &self.pack {
            ensure!(pack.schema == 1, "unsupported pack inventory");
            for (name, a) in [("book", &pack.book), ("query", &pack.query)] {
                ensure!(
                    valid(a)
                        && a.path
                            == layout
                                .data
                                .join("pack")
                                .join(name)
                                .join(a.version.to_string()),
                    "invalid recorded {name} asset"
                );
            }
        }
        Ok(())
    }

    fn new(layout: &Layout, manifest: Manifest, cli_only: bool) -> Result<Self> {
        let pack = if cli_only {
            None
        } else {
            let (book, query) = manifest.pack()?;
            let asset = |name: &str, component: &release::Component| {
                Asset::new(
                    layout
                        .data
                        .join("pack")
                        .join(name)
                        .join(component.version.to_string()),
                    component,
                )
            };
            Some(Pack {
                schema: 1,
                book: asset("book", book),
                query: asset("query", query),
            })
        };
        let link_target = layout
            .data
            .join("runtime")
            .join(manifest.cli.version.to_string())
            .join("health-brain");
        let receipt = Receipt {
            schema: 1,
            mode: if cli_only {
                Mode::CliOnly
            } else {
                Mode::Default
            },
            target: manifest.target,
            version: manifest.version,
            destination: layout.destination.clone(),
            cli: Asset::new(link_target.clone(), &manifest.cli),
            link_target,
        };
        Ok(Self { receipt, pack })
    }

    // Publication order is significant: complete the pack before a repaired
    // executable can become reachable through an already existing link.
    fn items(&self) -> &'static [Item] {
        use Item::*;
        if self.pack.is_some() {
            &[Book, Query, Inventory, Cli, Link, Receipt]
        } else {
            &[Cli, Link, Receipt]
        }
    }

    fn path(&self, state: &Path, item: Item) -> PathBuf {
        match item {
            Item::Book => self.pack.as_ref().unwrap().book.path.clone(),
            Item::Query => self.pack.as_ref().unwrap().query.path.clone(),
            Item::Inventory => state.join("pack.json"),
            Item::Cli => self.receipt.cli.path.clone(),
            Item::Link => self.receipt.destination.clone(),
            Item::Receipt => state.join("receipt.json"),
        }
    }

    fn check(&self, item: Item, path: &Path, meta: &Metadata) -> Result<()> {
        match item {
            Item::Book => self.pack.as_ref().unwrap().book.check(path, meta, false)?,
            Item::Query => self.pack.as_ref().unwrap().query.check(path, meta, false)?,
            Item::Cli => self.receipt.cli.check(path, meta, true)?,
            Item::Link => ensure!(
                meta.is_symlink()
                    && fs::read_link(path)?.as_os_str() == self.receipt.link_target.as_os_str(),
                "unexpected link target"
            ),
            Item::Receipt => ensure!(
                read_record::<Receipt>(path)? == self.receipt,
                "unknown receipt or install settings differ"
            ),
            Item::Inventory => ensure!(
                read_record::<Pack>(path)? == *self.pack.as_ref().unwrap(),
                "unknown or incompatible pack inventory"
            ),
        }
        Ok(())
    }

    fn preflight(&self, state: &Path, preview: bool) -> Result<Vec<Item>> {
        let receipt = metadata(&state.join("receipt.json"))?.is_some();
        let inventory = self.pack.is_some() && metadata(&state.join("pack.json"))?.is_some();
        let mut missing = Vec::new();
        let mut conflicts = Vec::new();
        for &item in self.items() {
            let path = self.path(state, item);
            let inspect = || -> Result<bool> {
                check_parents(&path)?;
                let Some(meta) = metadata(&path)? else {
                    ensure!(
                        item != Item::Inventory || !receipt,
                        "missing managed pack inventory"
                    );
                    return Ok(false);
                };
                match item {
                    Item::Book | Item::Query => ensure!(inventory, "unowned pack file"),
                    Item::Cli | Item::Link => ensure!(receipt, "unowned runtime path"),
                    _ => (),
                }
                self.check(item, &path, &meta)?;
                Ok(true)
            };
            match inspect() {
                Ok(true) => (),
                Ok(false) => {
                    missing.push(item);
                    if preview {
                        match item {
                            Item::Link => println!(
                                "would link {} -> {}",
                                path.display(),
                                self.receipt.link_target.display()
                            ),
                            Item::Receipt | Item::Inventory => {
                                println!("would write {}", path.display())
                            }
                            _ => println!("would install {}", path.display()),
                        }
                    }
                }
                Err(err) => conflicts.push(format!("conflict: {}: {err:#}", path.display())),
            }
        }
        if !conflicts.is_empty() {
            bail!("{}", conflicts.join("\n"));
        }
        Ok(missing)
    }
}

pub fn installed_pack() -> Result<(PathBuf, PathBuf)> {
    let layout = Layout::new(None)?;
    let pack = layout
        .load()?
        .pack
        .context("no book installed; this is a CLI-only installation")?;
    Ok((pack.book.path, pack.query.path))
}

pub fn install(args: Install) -> Result<()> {
    let host = release::target()?;
    let layout = Layout::new(args.bin_dir)?;
    let _lock = if args.dry_run {
        None
    } else {
        Some(layout.lock()?)
    };
    for pending in ["update", "uninstall"] {
        ensure!(
            metadata(&layout.state.join(format!("{pending}.json")))?.is_none(),
            "interrupted {pending}: resume with health-brain {pending}"
        );
    }
    let release = Release::open()?;
    let manifest = release.manifest()?;
    manifest.validate(host, args.cli_only)?;
    let plan = Plan::new(&layout, manifest, args.cli_only)?;
    let state = &layout.state;
    let journal_path = state.join("journal.json");
    check_parents(&journal_path)?;
    let journal = if metadata(&journal_path)?.is_some() {
        let journal: Journal = read_record(&journal_path)?;
        journal.validate(&plan, state).context("interrupted installation: resolve conflicts and retry with the original install options")?;
        if args.dry_run {
            println!("would resume {}", journal_path.display());
            return Ok(());
        }
        journal
    } else {
        let missing = plan.preflight(state, args.dry_run)?;
        if missing.is_empty() {
            println!("up to date: {}", layout.destination.display());
            return Ok(());
        }
        if args.dry_run {
            return Ok(());
        }
        Journal::prepare(plan, state, &missing, &release)?
    };
    drop(release);
    journal.commit(state)?;
    println!("installed {}", layout.destination.display());
    Ok(())
}
