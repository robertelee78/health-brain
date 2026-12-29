use std::{
    fs::{self, File, Metadata, Permissions},
    os::unix::fs::{MetadataExt, PermissionsExt, symlink},
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use tempfile::{Builder, NamedTempFile, TempDir, TempPath};

use super::{Item, Layout, Plan, Release, check_parents, metadata, read_record, update::Previous};

#[derive(Serialize, Deserialize, PartialEq, Eq, Clone, Copy)]
#[serde(rename_all = "snake_case")]
enum Phase {
    Staged,
    Switched,
    Committed,
}

#[derive(Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub(super) struct Journal {
    schema: u32,
    phase: Phase,
    plan: Plan,
    entries: Vec<Entry>,
    #[serde(skip_serializing_if = "Option::is_none")]
    previous: Option<Previous>,
}

// If the process dies between publishing a name and advancing the journal,
// equality of contents alone is not enough to establish ownership. Moving
// within the same filesystem preserves the identity recorded at staging.
#[derive(Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Entry {
    item: Item,
    directory: String,
    directory_inode: u64,
    device: u64,
    inode: u64,
}

impl Entry {
    fn stage(plan: &Plan, state: &Path, item: Item, release: &Release) -> Result<(Self, TempDir)> {
        let destination = plan.path(state, item);
        let parent = destination.parent().unwrap();
        fs::create_dir_all(parent)?;
        let dir = Builder::new().prefix(".hb-").tempdir_in(parent)?;
        let path = dir.path().join("item");
        match item {
            Item::Book => release.fetch("book", &path, plan.pack.as_ref().unwrap().book.length)?,
            Item::Query => {
                release.fetch("query", &path, plan.pack.as_ref().unwrap().query.length)?
            }
            Item::Inventory => fs::write(
                &path,
                serde_json::to_vec_pretty(plan.pack.as_ref().unwrap())?,
            )?,
            Item::Cli => release.binary(&plan.receipt.target, &path, plan.receipt.cli.length)?,
            Item::Link => symlink(&plan.receipt.link_target, &path)?,
            Item::Receipt => fs::write(&path, serde_json::to_vec_pretty(&plan.receipt)?)?,
        }
        if item != Item::Link {
            let mode = if item == Item::Cli { 0o700 } else { 0o600 };
            fs::set_permissions(&path, Permissions::from_mode(mode))?;
            File::open(&path)?.sync_all()?;
        }
        let meta = fs::symlink_metadata(&path)?;
        plan.check(item, &path, &meta)?;
        sync(dir.path())?;
        sync(parent)?;
        let entry = Self {
            item,
            directory: dir.path().file_name().unwrap().to_str().unwrap().to_owned(),
            directory_inode: fs::symlink_metadata(dir.path())?.ino(),
            device: meta.dev(),
            inode: meta.ino(),
        };
        Ok((entry, dir))
    }

    fn staged_path(&self, destination: &Path) -> Result<PathBuf> {
        ensure!(
            self.directory
                .strip_prefix(".hb-")
                .is_some_and(|suffix| !suffix.is_empty()
                    && suffix.bytes().all(|b| b.is_ascii_alphanumeric())),
            "invalid journal staging directory"
        );
        Ok(destination
            .parent()
            .unwrap()
            .join(&self.directory)
            .join("item"))
    }

    fn check_directory(&self, stage: &Path) -> Result<bool> {
        let dir = stage.parent().unwrap();
        let Some(meta) = metadata(dir)? else {
            return Ok(false);
        };
        ensure!(
            meta.is_dir() && meta.dev() == self.device && meta.ino() == self.directory_inode,
            "conflict: foreign staging directory {}",
            dir.display()
        );
        Ok(true)
    }

    fn check_identity(&self, path: &Path, meta: &Metadata) -> Result<()> {
        ensure!(
            meta.dev() == self.device && meta.ino() == self.inode,
            "conflict: foreign path {}",
            path.display()
        );
        Ok(())
    }

    fn publish(&self, destination: &Path) -> Result<()> {
        let staged = self.staged_path(destination)?;
        ensure!(
            self.check_directory(&staged)?,
            "missing stage {}",
            staged.display()
        );
        if let Some(meta) = metadata(destination)? {
            self.check_identity(destination, &meta)?;
        } else {
            self.check_identity(&staged, &fs::symlink_metadata(&staged)?)?;
            // NOREPLACE works for symlinks too, unlike link(2) on macOS.
            // A failed publish must leave the stage available for recovery.
            let mut source = TempPath::try_from_path(&staged)?;
            source.disable_cleanup(true);
            source
                .persist_noclobber(destination)
                .with_context(|| format!("cannot publish {}", destination.display()))?;
            self.check_identity(destination, &fs::symlink_metadata(destination)?)?;
        }
        sync(destination.parent().unwrap())?;
        sync(staged.parent().unwrap())
    }

    fn clean(&self, destination: &Path) -> Result<()> {
        let staged = self.staged_path(destination)?;
        if !self.check_directory(&staged)? {
            return Ok(());
        }
        if let Some(meta) = metadata(&staged)? {
            self.check_identity(&staged, &meta)?;
            fs::remove_file(&staged)?;
        }
        fs::remove_dir(staged.parent().unwrap())?;
        sync(destination.parent().unwrap())
    }
}

pub(super) fn sync(directory: &Path) -> Result<()> {
    File::open(directory)?
        .sync_all()
        .with_context(|| format!("cannot sync {}", directory.display()))
}

impl Journal {
    pub fn prepare(plan: Plan, state: &Path, missing: &[Item], release: &Release) -> Result<Self> {
        Self::stage(plan, state, missing, release, None)
    }

    pub fn stage(
        plan: Plan,
        state: &Path,
        missing: &[Item],
        release: &Release,
        previous: Option<Previous>,
    ) -> Result<Self> {
        let mut entries = Vec::with_capacity(missing.len());
        let mut dirs = Vec::with_capacity(missing.len());
        for &item in missing {
            let (entry, guard) = Entry::stage(&plan, state, item, release)
                .with_context(|| format!("cannot stage {}", plan.path(state, item).display()))?;
            entries.push(entry);
            dirs.push(guard);
        }
        let journal = Self {
            schema: 1,
            phase: Phase::Staged,
            plan,
            entries,
            previous,
        };
        if journal.previous.is_some() {
            journal.validate_entries(&journal.plan, state)?;
        }
        let file = journal.record(state)?;
        file.persist_noclobber(journal.path(state))?;
        for dir in dirs {
            let _ = dir.keep();
        }
        sync(state)?;
        Ok(journal)
    }

    fn path(&self, state: &Path) -> PathBuf {
        state.join(if self.previous.is_some() {
            "update.json"
        } else {
            "journal.json"
        })
    }

    fn record(&self, state: &Path) -> Result<NamedTempFile> {
        let file = NamedTempFile::new_in(state)?;
        serde_json::to_writer(file.as_file(), self)?;
        ensure!(
            file.as_file().metadata()?.len() <= 1024 * 1024,
            "journal too large to recover"
        );
        file.as_file().sync_all()?;
        Ok(file)
    }

    fn check_record(&self, state: &Path) -> Result<()> {
        ensure!(
            *self == read_record::<Self>(&self.path(state))?,
            "conflict: journal changed during installation"
        );
        Ok(())
    }

    fn advance(&mut self, state: &Path, phase: Phase) -> Result<()> {
        self.check_record(state)?;
        self.phase = phase;
        self.record(state)?.persist(self.path(state))?;
        sync(state)
    }

    pub fn validate(&self, expected: &Plan, state: &Path) -> Result<()> {
        ensure!(self.previous.is_none(), "unexpected update journal");
        self.validate_entries(expected, state)
    }

    pub fn validate_update(
        &self,
        layout: &Layout,
        release: &Release,
        current: &Plan,
    ) -> Result<()> {
        let previous = self.previous.as_ref().context("not an update journal")?;
        let (expected, changes) = previous.resume(layout, release, current)?;
        ensure!(
            changes.into_iter().eq(self.entries.iter().map(|e| e.item)),
            "unexpected update items"
        );
        self.validate_entries(&expected, &layout.state)
    }

    fn validate_entries(&self, expected: &Plan, state: &Path) -> Result<()> {
        ensure!(
            self.schema == 1 && self.plan == *expected && !self.entries.is_empty(),
            "unknown journal or different signed installation"
        );
        // Derive every destination from verified inputs, never journal paths.
        let mut pending = self.entries.iter().peekable();
        for &item in expected.items() {
            let path = expected.path(state, item);
            check_parents(&path)?;
            let active = metadata(&path)?;
            if let Some(entry) = pending.next_if(|e| e.item == item) {
                let stage = entry.staged_path(&path)?;
                check_parents(&stage)?;
                ensure!(
                    entry.check_directory(&stage)? || self.phase == Phase::Committed,
                    "missing stage {}",
                    stage.display()
                );
                if let Some(meta) = metadata(&stage)? {
                    entry.check_identity(&stage, &meta)?;
                    expected
                        .check(item, &stage, &meta)
                        .with_context(|| format!("conflict: {}", stage.display()))?;
                    if self.phase == Phase::Staged
                        || (self.phase == Phase::Switched && item == Item::Receipt)
                    {
                        if let Some(previous) = self.replacement(item) {
                            previous.check(state, item)?;
                            continue;
                        }
                        if active.is_none() {
                            continue;
                        }
                    }
                }
                if let Some(meta) = &active {
                    entry.check_identity(&path, meta)?;
                }
            }
            let meta = active.with_context(|| format!("conflict: missing {}", path.display()))?;
            expected
                .check(item, &path, &meta)
                .with_context(|| format!("conflict: {}", path.display()))?;
        }
        ensure!(
            pending.next().is_none(),
            "invalid or duplicate journal item"
        );
        Ok(())
    }

    // Versioned files are always NOREPLACE. Only the previously owned
    // activation records and executable link may be atomically replaced.
    fn replacement(&self, item: Item) -> Option<&Previous> {
        match item {
            Item::Inventory | Item::Link | Item::Receipt => self.previous.as_ref(),
            _ => None,
        }
    }

    fn publish(&self, state: &Path, entry: &Entry) -> Result<()> {
        let path = self.plan.path(state, entry.item);
        if let Some(previous) = self.replacement(entry.item) {
            let staged = entry.staged_path(&path)?;
            ensure!(
                entry.check_directory(&staged)?,
                "missing stage {}",
                staged.display()
            );
            if let Some(meta) = metadata(&staged)? {
                entry.check_identity(&staged, &meta)?;
                previous.check(state, entry.item)?;
                fs::rename(&staged, &path)?;
            }
        }
        entry.publish(&path)
    }

    pub fn commit(mut self, state: &Path) -> Result<()> {
        if self.phase == Phase::Staged {
            for entry in &self.entries {
                if entry.item != Item::Receipt {
                    self.publish(state, entry)?;
                }
            }
            #[cfg(feature = "fixture")]
            interrupt("switch");
            self.advance(state, Phase::Switched)?;
        }
        if self.phase == Phase::Switched {
            if let Some(entry) = self.entries.iter().find(|e| e.item == Item::Receipt) {
                self.publish(state, entry)?;
            }
            #[cfg(feature = "fixture")]
            interrupt("receipt");
            self.advance(state, Phase::Committed)?;
        }
        for entry in &self.entries {
            entry.clean(&self.plan.path(state, entry.item))?;
        }
        self.check_record(state)?;
        if let Some(previous) = &self.previous {
            previous.retire_runtime(state, &self.plan)?;
        }
        fs::remove_file(self.path(state))?;
        sync(state)
    }
}

#[cfg(feature = "fixture")]
pub(super) fn interrupt(phase: &str) {
    if std::env::var("HB_INSTALL_INTERRUPT").as_deref() == Ok(phase) {
        std::process::exit(86);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resume_refuses_same_bytes_from_another_inode() -> Result<()> {
        let root = tempfile::tempdir()?;
        let dir = root.path().join(".hb-example");
        fs::create_dir(&dir)?;
        let source = dir.join("item");
        let destination = root.path().join("health-brain");
        fs::write(&source, b"signed")?;
        let meta = fs::metadata(&source)?;
        let mut entry = Entry {
            item: Item::Cli,
            directory: ".hb-example".into(),
            directory_inode: fs::metadata(&dir)?.ino(),
            device: meta.dev(),
            inode: meta.ino(),
        };
        fs::copy(&source, &destination)?;
        assert!(entry.publish(&destination).is_err());
        assert_ne!(fs::metadata(&destination)?.ino(), meta.ino());
        fs::remove_file(&destination)?;
        entry.publish(&destination)?;
        entry.publish(&destination)?;
        assert_eq!(fs::metadata(&destination)?.ino(), meta.ino());
        entry.directory = ".hb-example/../../foreign".into();
        assert!(entry.clean(&destination).is_err());
        assert_eq!(fs::read(&destination)?, b"signed");
        Ok(())
    }
}
