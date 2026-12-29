use std::{fs, os::unix::fs::MetadataExt, path::Path};

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};

use super::{
    Asset, Item, Journal, Layout, Manifest, Mode, Plan, Release, check_parents, metadata,
    read_record,
    release::{self, SignedManifest},
    transaction::sync,
};

fn proposal(layout: &Layout, manifest: Manifest, installed: &Plan) -> Result<Plan> {
    let cli_only = installed.receipt.mode == Mode::CliOnly;
    manifest.validate_update(release::target()?, cli_only)?;
    Plan::new(layout, manifest, cli_only)
}

fn changed(name: &str, old: &Asset, new: &Asset, report: bool) -> Result<bool> {
    let upgrade = new.version.cmp_precedence(&old.version).is_gt();
    ensure!(
        upgrade || new == old,
        "refusing {name} downgrade or changed artifact without a version increase: {} -> {}",
        old.version,
        new.version
    );
    if report {
        println!(
            "{name}: {} -> {} ({} bytes)",
            old.version,
            new.version,
            if upgrade { new.length } else { 0 }
        );
    }
    Ok(upgrade)
}

fn changes(old: &Plan, new: &Plan, report: bool) -> Result<Vec<Item>> {
    let mut items = Vec::new();
    let cli = changed("cli", &old.receipt.cli, &new.receipt.cli, report)?;
    if let (Some(old), Some(new)) = (&old.pack, &new.pack) {
        if changed("book", &old.book, &new.book, report)? {
            items.push(Item::Book);
        }
        if changed("query", &old.query, &new.query, report)? {
            items.push(Item::Query);
        }
        if !items.is_empty() {
            items.push(Item::Inventory);
        }
    }
    if cli {
        items.extend([Item::Cli, Item::Link, Item::Receipt]);
    }
    Ok(items)
}

// Only the two inventories, link and superseded executable can be replaced
// or removed. Keep old editions intact, including any revision a user pinned.
#[derive(Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub(super) struct Previous {
    plan: Plan,
    manifest: SignedManifest,
    identities: Vec<(Item, u64, u64)>,
}

impl Previous {
    fn capture(plan: Plan, state: &Path, changes: &[Item], release: &Release) -> Result<Self> {
        let mut identities = Vec::new();
        for &item in changes {
            if !matches!(item, Item::Book | Item::Query) {
                let meta = fs::symlink_metadata(plan.path(state, item))?;
                identities.push((item, meta.dev(), meta.ino()));
            }
        }
        Ok(Self {
            plan,
            manifest: release.retain_manifest()?,
            identities,
        })
    }

    pub(super) fn check(&self, state: &Path, item: Item) -> Result<()> {
        let path = self.plan.path(state, item);
        check_parents(&path)?;
        let meta = fs::symlink_metadata(&path)
            .with_context(|| format!("cannot inspect {}", path.display()))?;
        ensure!(
            self.identities.contains(&(item, meta.dev(), meta.ino())),
            "conflict: foreign path {}",
            path.display()
        );
        self.plan
            .check(item, &path, &meta)
            .with_context(|| format!("conflict: {}", path.display()))
    }

    pub(super) fn resume(
        &self,
        layout: &Layout,
        release: &Release,
        current: &Plan,
    ) -> Result<(Plan, Vec<Item>)> {
        self.plan.validate(layout)?;
        ensure!(
            self.plan.receipt.destination == current.receipt.destination
                && self.plan.receipt.mode == current.receipt.mode,
            "update destination or mode changed"
        );
        let new = proposal(layout, release.resume_manifest(&self.manifest)?, current)?;
        ensure!(
            (current.receipt == self.plan.receipt || current.receipt == new.receipt)
                && (current.pack == self.plan.pack || current.pack == new.pack),
            "unexpected active receipts"
        );
        let items = changes(&self.plan, &new, false)?;
        Ok((new, items))
    }

    pub(super) fn retire_runtime(&self, state: &Path, new: &Plan) -> Result<()> {
        let path = &self.plan.receipt.cli.path;
        if path != &new.receipt.cli.path && metadata(path)?.is_some() {
            self.check(state, Item::Cli)?;
            fs::remove_file(path)?;
            sync(path.parent().unwrap())?;
        }
        Ok(())
    }
}

pub fn update(check: bool) -> Result<()> {
    let mut layout = Layout::new(None)?;
    let state = &layout.state;
    let path = state.join("update.json");
    check_parents(&path)?;
    let _lock = if check { None } else { Some(layout.lock()?) };
    for (name, command) in [("journal.json", "install"), ("uninstall.json", "uninstall")] {
        ensure!(
            metadata(&state.join(name))?.is_none(),
            "interrupted {command}; rerun health-brain {command} first"
        );
    }
    let resume = metadata(&path)?.is_some();
    ensure!(
        !resume || !check,
        "interrupted update; rerun health-brain update"
    );
    let installed = layout.load()?;
    layout
        .destination
        .clone_from(&installed.receipt.destination);
    let release = Release::open()?;
    let journal = if resume {
        let journal: Journal = read_record(&path)?;
        journal
            .validate_update(&layout, &release, &installed)
            .context("interrupted update: resolve conflicts and retry health-brain update")?;
        journal
    } else {
        if let Some(item) = installed.preflight(state, false)?.first() {
            anyhow::bail!(
                "missing managed path: {}; repair with health-brain install",
                installed.path(state, *item).display()
            );
        }
        let new = proposal(&layout, release.manifest()?, &installed)?;
        let items = changes(&installed, &new, true)?;
        for &item in &items {
            if matches!(item, Item::Cli | Item::Book | Item::Query) {
                let path = new.path(state, item);
                check_parents(&path)?;
                ensure!(
                    metadata(&path)?.is_none(),
                    "conflict: unowned path {}",
                    path.display()
                );
            }
        }
        if items.is_empty() {
            println!("up to date: {}", layout.destination.display());
            return Ok(());
        }
        if check {
            return Ok(());
        }
        let previous = Previous::capture(installed, state, &items, &release)?;
        Journal::stage(new, state, &items, &release, Some(previous))?
    };
    drop(release);
    journal.commit(state)?;
    println!("updated {}", layout.destination.display());
    Ok(())
}
