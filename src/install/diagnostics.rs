use std::{env, fs, os::unix::fs::MetadataExt, path::Path};

use anyhow::{Context, Result, bail, ensure};
use serde::Deserialize;

use super::{Item, Layout, Mode, Plan, check_parents, metadata, read_record};

pub fn status() -> Result<()> {
    inspect(false)
}

pub fn doctor() -> Result<()> {
    inspect(true)
}

// An interruption can precede the very first receipt, or leave an old receipt
// alongside a new runtime. Never describe either as a settled installation.
fn check_transactions(state: &Path) -> Result<()> {
    #[derive(Deserialize)]
    struct Progress {
        phase: String,
    }

    for (name, operation) in [
        ("journal.json", "install"),
        ("update.json", "update"),
        ("uninstall.json", "uninstall"),
    ] {
        let path = state.join(name);
        if metadata(&path)
            .context("restore access to the installation state directory")?
            .is_some()
        {
            let progress: Progress = read_record(&path).with_context(|| {
                format!(
                    "unfinished {operation}: cannot read phase in {}; preserve the journal and restore it from a matching backup before retrying health-brain {operation}",
                    path.display()
                )
            })?;
            bail!(
                "unfinished {operation} (recorded phase: {:?}) at {}; wait for any running operation to finish, then retry health-brain {operation} with the original options; keep the journal in place",
                progress.phase,
                path.display()
            );
        }
    }
    Ok(())
}

fn inspect(verify: bool) -> Result<()> {
    let running =
        env::current_exe().context("cannot locate running binary; invoke it by absolute path")?;
    println!(
        "running: health-brain {} at {}",
        env!("CARGO_PKG_VERSION"),
        running.display()
    );
    let layout =
        Layout::new(None).context("check HOME and XDG paths against the installation settings")?;
    let receipt = layout.state.join("receipt.json");
    println!("receipt: {}", receipt.display());
    check_parents(&receipt)
        .context("restore the original installation state directory and access permissions")?;
    check_transactions(&layout.state)?;
    ensure!(
        metadata(&receipt)
            .context("restore access to the installation state directory")?
            .is_some(),
        "no managed receipt; check HOME and XDG_STATE_HOME, restore a missing receipt from backup or run health-brain install for a new installation"
    );
    let plan = layout.load().context("check the original HOME and XDG paths; restore read access or recover receipt.json and any required pack.json from a matching backup")?;
    let active = &plan.receipt;
    let mode = match active.mode {
        Mode::Default => "default",
        Mode::CliOnly => "cli-only",
    };
    println!(
        "recorded: health-brain {} ({}, {mode})",
        active.version, active.target
    );
    println!(
        "managed link: {} -> {}",
        active.destination.display(),
        active.link_target.display()
    );
    if let Some(pack) = &plan.pack {
        println!(
            "pack: book {}, query {}",
            pack.book.version, pack.query.version
        );
    }

    // Compare file identities, not the argument spelling or just the version:
    // a second copy on PATH can have exactly the same bytes.
    let invoked =
        fs::metadata(&running).context("cannot inspect running binary; check PATH and retry")?;
    check_parents(&active.cli.path)
        .context("restore the original runtime directory and access permissions")?;
    if !metadata(&active.cli.path)
        .context("restore access to the recorded runtime directory")?
        .is_some_and(|m| m.dev() == invoked.dev() && m.ino() == invoked.ino())
    {
        println!(
            "running binary differs from the recorded runtime; check PATH and the managed link"
        );
    }
    if verify {
        verify_files(&plan, &layout.state)?;
        println!("managed installation healthy");
    }
    Ok(())
}

fn verify_files(plan: &Plan, state: &Path) -> Result<()> {
    for &item in plan.items() {
        let path = plan.path(state, item);
        verify_item(plan, item, &path).with_context(|| path.display().to_string())?;
    }
    Ok(())
}

fn verify_item(plan: &Plan, item: Item, path: &Path) -> Result<()> {
    check_parents(path).context("restore the original directories and access permissions")?;
    let meta = metadata(path)
        .context("restore access to the parent directory")?
        .context(
            "missing; rerun health-brain install with the original options to repair missing files",
        )?;
    if item == Item::Link {
        return plan.check(item, path, &meta).context(
            "preserve the conflicting entry outside the managed path, then rerun health-brain install with the original options",
        );
    }
    ensure!(
        meta.is_file() && meta.nlink() == 1,
        "expected a regular file without aliases; preserve the conflict and restore the original file from backup"
    );
    let mode = if item == Item::Cli { 0o700 } else { 0o600 };
    ensure!(
        meta.mode() & 0o7777 == mode,
        "incorrect permissions; restore mode {mode:o} on this file"
    );
    // Layout::load already validated the contents of both records.
    if !matches!(item, Item::Receipt | Item::Inventory) {
        plan.check(item, path, &meta).context(
            "preserve local changes by moving the modified file aside, then rerun health-brain install with the original options",
        )?;
    }
    Ok(())
}
