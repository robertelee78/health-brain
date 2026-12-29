use std::{
    fs::{self, Metadata},
    os::unix::fs::MetadataExt,
    path::Path,
};

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use tempfile::NamedTempFile;

use super::{Item, Layout, Plan, check_parents, metadata, read_record, transaction};

// An interrupted unlink must not turn a newly created file (even a copy
// with the same digest) into an owned path. Include ctime for inode reuse.
#[derive(Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Identity {
    device: u64,
    inode: u64,
    changed: i64,
    nanos: i64,
}

impl Identity {
    fn of(meta: &Metadata) -> Self {
        Self {
            device: meta.dev(),
            inode: meta.ino(),
            changed: meta.ctime(),
            nanos: meta.ctime_nsec(),
        }
    }

    fn verify(&self, path: &Path) -> Result<()> {
        check_parents(path)?;
        ensure!(
            *self == Self::of(&fs::symlink_metadata(path)?),
            "conflict: changed during uninstall: {}",
            path.display()
        );
        Ok(())
    }
}

// Never take paths from the journal. They must come from the validated
// live receipt, which is removed last, after both unlinks are durable.
#[derive(Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Removal {
    schema: u32,
    receipt: Identity,
    link: Option<Identity>,
    cli: Option<Identity>,
    committed: bool,
}

impl Removal {
    fn prepare(plan: &Plan, receipt: Identity, pending: Option<&Self>) -> (Self, bool) {
        let mut conflicts = false;
        let mut inspect = |item, path: &Path, expected: Option<&Identity>| {
            let check = || -> Result<Option<Identity>> {
                check_parents(path)?;
                let Some(meta) = metadata(path)? else {
                    return Ok(None);
                };
                let id = Identity::of(&meta);
                ensure!(
                    pending.is_none() || Some(&id) == expected,
                    "foreign or replaced path"
                );
                plan.check(item, path, &meta)?;
                Ok(Some(id))
            };
            match check() {
                Ok(id) => id,
                Err(err) => {
                    eprintln!("conflict: preserved {}: {err:#}", path.display());
                    conflicts = true;
                    None
                }
            }
        };
        let link = inspect(
            Item::Link,
            &plan.receipt.destination,
            pending.and_then(|r| r.link.as_ref()),
        );
        let cli = inspect(
            Item::Cli,
            &plan.receipt.cli.path,
            pending.and_then(|r| r.cli.as_ref()),
        );
        (
            Self {
                schema: 1,
                receipt,
                link,
                cli,
                committed: false,
            },
            conflicts,
        )
    }

    fn verify(&self, journal: &Path) -> Result<()> {
        ensure!(
            *self == read_record::<Self>(journal)?,
            "conflict: uninstall journal changed: {}",
            journal.display()
        );
        Ok(())
    }

    fn save(&self, journal: &Path) -> Result<()> {
        let state = journal.parent().unwrap();
        let file = NamedTempFile::new_in(state)?;
        serde_json::to_writer(file.as_file(), self)?;
        file.as_file().sync_all()?;
        if self.committed {
            file.persist(journal)?;
        } else {
            file.persist_noclobber(journal)?;
        }
        transaction::sync(state)
    }
}

fn remove(path: &Path, dry_run: bool) -> Result<()> {
    if dry_run {
        println!("would remove {}", path.display());
    } else {
        fs::remove_file(path).with_context(|| format!("cannot remove {}", path.display()))?;
        transaction::sync(path.parent().unwrap())?;
        println!("removed {}", path.display());
    }
    Ok(())
}

pub fn uninstall(dry_run: bool) -> Result<()> {
    let layout = Layout::new(None)?;
    let state = &layout.state;
    let journal = state.join("uninstall.json");
    let receipt = state.join("receipt.json");
    check_parents(&journal)?;
    let _lock = if dry_run { None } else { Some(layout.lock()?) };
    for (file, command) in [("journal.json", "install"), ("update.json", "update")] {
        ensure!(
            metadata(&state.join(file))?.is_none(),
            "interrupted {command}: finish {command} before uninstalling"
        );
    }
    let pending = metadata(&journal)?
        .map(|_| read_record::<Removal>(&journal))
        .transpose()?;
    if let Some(saved) = &pending {
        ensure!(
            saved.schema == 1,
            "unknown uninstall journal: {}",
            journal.display()
        );
        if saved.committed && metadata(&receipt)?.is_none() {
            saved.verify(&journal)?;
            return remove(&journal, dry_run);
        }
    }

    let receipt_id =
        Identity::of(&fs::symlink_metadata(&receipt).context("missing install receipt")?);
    if let Some(saved) = &pending {
        ensure!(
            saved.receipt == receipt_id,
            "conflict: replaced receipt: {}",
            receipt.display()
        );
    }
    let plan = layout.load()?;
    let (mut removal, conflicts) = Removal::prepare(&plan, receipt_id, pending.as_ref());
    removal.receipt.verify(&receipt)?;
    if let Some(saved) = &pending {
        saved.verify(&journal)?;
    } else if !dry_run {
        removal.save(&journal)?;
    }
    if let Some(id) = &removal.link {
        let link = &plan.receipt.destination;
        id.verify(link)?;
        remove(link, dry_run)?;
    }
    #[cfg(feature = "fixture")]
    if !dry_run {
        transaction::interrupt("uninstall-link");
    }
    if let Some(id) = &removal.cli {
        let cli = &plan.receipt.cli.path;
        id.verify(cli)?;
        remove(cli, dry_run)?;
    }
    if !dry_run {
        pending.as_ref().unwrap_or(&removal).verify(&journal)?;
        removal.committed = true;
        removal.save(&journal)?;
    }
    removal.receipt.verify(&receipt)?;
    remove(&receipt, dry_run)?;
    #[cfg(feature = "fixture")]
    if !dry_run {
        transaction::interrupt("uninstall-receipt");
    }
    if !dry_run {
        removal.verify(&journal)?;
        fs::remove_file(&journal)?;
        transaction::sync(state)?;
    }
    ensure!(
        !conflicts,
        "resolve preserved conflicts before reusing these paths"
    );
    Ok(())
}
