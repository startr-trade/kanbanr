//! `kanbanr release measures` and `kanbanr config measures` (FTR-127): derive a release's nine
//! outcomes from a private folder of raw records and the board's history, keep the result on the
//! board, and print it beside its targets and the previous release.
//!
//! The raw folder is read here, outside the board's write lock; only the derived result (digests
//! and numbers) is sent through the write path. The folder's path is never written anywhere.

use crate::backend::{Backend, Method};
use anyhow::{Context, anyhow};
use kanbanr_core::measures::{self, MeasuresView};
use std::path::{Path, PathBuf};

/// The environment variable naming the raw folder when `--from` is not given.
pub const MEASURES_DIR_ENV: &str = "KANBANR_MEASURES_DIR";

/// What to say when the project has no measures config.
fn no_config(p: &str) -> anyhow::Error {
    anyhow!(
        "project {p} has no measures config (measures/config.yaml): write one with `kanbanr \
         config measures --from-file <F>`"
    )
}

/// The raw folder: `--from`, else `KANBANR_MEASURES_DIR` when set and not empty.
fn raw_dir(from: Option<&Path>) -> Option<PathBuf> {
    from.map(Path::to_path_buf).or_else(|| {
        std::env::var_os(MEASURES_DIR_ENV)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    })
}

/// `kanbanr release measures <V> [--from <dir>] [--dry-run] [--json] [--checks]`.
#[allow(clippy::too_many_arguments)]
pub fn release_measures(
    client: &Backend,
    json: bool,
    p: &str,
    version: &str,
    from: Option<&Path>,
    dry_run: bool,
    checks: bool,
    repo: Option<&Path>,
) -> anyhow::Result<()> {
    let store = client.store();
    let cfg = measures::config(store, p)?.ok_or_else(|| no_config(p))?;
    let Some(dir) = raw_dir(from) else {
        // No folder: show the newest stored result.
        let view = measures::view(store, p, version)?;
        if json {
            println!("{}", serde_json::to_string_pretty(&view)?);
        } else {
            print_view(&view, checks);
        }
        return Ok(());
    };
    let release = kanbanr_core::releases::load(store, p)?
        .into_iter()
        .find(|r| r.version == version)
        .ok_or_else(|| anyhow!("project {p} has no release {version}"))?;
    let raw = measures::read_raw(&dir).map_err(|e| anyhow!(e.to_string()))?;
    let now = kanbanr_core::now_rfc3339();
    let board = match measures::window(&cfg, &release, &now) {
        Some(w) => measures::board_events(store, p, &w.intent_at, &w.end_at)?,
        None => measures::BoardEvents::default(),
    };
    let tree_of = |sha: &str| -> Option<String> {
        let root = repo?;
        if sha.is_empty() {
            return None;
        }
        kanbanr_core::coderepo::git(
            root,
            &[
                "rev-parse",
                "--verify",
                "--quiet",
                &format!("{sha}^{{tree}}"),
            ],
        )
        .ok()
        .map(|t| t.trim().to_string())
        .filter(|t| !t.is_empty())
    };
    let run = measures::derive(&cfg, &release, &board, &raw, &tree_of, &now);
    if !dry_run {
        let body = serde_json::to_value(&run)?;
        client
            .write(
                Method::Post,
                &format!(
                    "/projects/{p}/releases/{}/measures",
                    crate::urlencode_segment(version)
                ),
                Some(body),
            )
            .context("keeping the derived measures")?;
    }
    // What the page would show: this result, with the stored targets and previous release.
    let mut view = measures::view(store, p, version)?;
    view.rows = measures::outcome_rows(
        &run.outcomes,
        &view.targets,
        view.previous.as_ref().map(|p| &p.outcomes),
    );
    view.run = Some(run);
    if json {
        println!("{}", serde_json::to_string_pretty(&view)?);
        return Ok(());
    }
    print_view(&view, checks);
    if dry_run {
        println!("(dry run: nothing was written)");
    }
    Ok(())
}

/// `kanbanr config measures [--from-file F]`: set the config from a file, or print it.
pub fn config_measures(
    client: &Backend,
    json: bool,
    p: &str,
    from_file: Option<&Path>,
) -> anyhow::Result<()> {
    if let Some(file) = from_file {
        let text =
            std::fs::read_to_string(file).with_context(|| format!("reading {}", file.display()))?;
        let cfg: measures::MeasuresConfig = kanbanr_core::yaml::from_str(&text)
            .map_err(|e| anyhow!("{} is not a measures config: {e}", file.display()))?;
        // Refused here, naming the entry, before the write path is taken.
        cfg.validate().map_err(|e| anyhow!(e.to_string()))?;
        client.write(
            Method::Put,
            &format!("/projects/{p}/measures/config"),
            Some(serde_json::to_value(&cfg)?),
        )?;
        if !json {
            println!("measures config set for {p}");
            return Ok(());
        }
    }
    let cfg = measures::config(client.store(), p)?;
    match (cfg, json) {
        (None, true) => println!("null"),
        (None, false) => return Err(no_config(p)),
        (Some(c), true) => println!("{}", serde_json::to_string_pretty(&c)?),
        (Some(c), false) => print!("{}", kanbanr_core::yaml::to_string(&c)?),
    }
    Ok(())
}

/// The outcome table, O2 first, then O1, O3 to O9, as the view orders them, and what goes under it.
fn print_view(view: &MeasuresView, checks: bool) {
    let Some(run) = &view.run else {
        println!("No measures derived for {} yet.", view.version);
        if checks {
            print_quiet(&view.quiet_checks);
        }
        return;
    };
    let prev_name = view
        .previous
        .as_ref()
        .map(|p| p.version.clone())
        .unwrap_or_else(|| "previous".into());
    println!(
        "{:<4} {:<34} {:<50} {:<9} {:<20} {}",
        "", "outcome", "value", "target", "against target", prev_name
    );
    let dash = |s: &str| {
        if s.is_empty() {
            "-".to_string()
        } else {
            s.to_string()
        }
    };
    for r in &view.rows {
        println!(
            "{:<4} {:<34} {:<50} {:<9} {:<20} {}",
            r.key,
            r.name,
            r.value,
            dash(&r.target),
            r.state,
            dash(&r.previous),
        );
    }
    println!(
        "Derived {} from {} raw records.",
        minute_of(&run.derived_at),
        run.records.len()
    );
    for n in &run.notes {
        println!("note: {n}");
    }
    if checks || !view.quiet_checks.is_empty() {
        print_quiet(&view.quiet_checks);
    }
}

/// `2026-12-11 06:16 UTC` of an RFC 3339 time, as the monitor shows times to the minute.
fn minute_of(at: &str) -> String {
    if at.len() >= 16 && at.as_bytes()[10] == b'T' {
        format!("{} {} UTC", &at[..10], &at[11..16])
    } else {
        at.to_string()
    }
}

fn print_quiet(quiet: &[String]) {
    if quiet.is_empty() {
        println!(
            "No check has run in each of the last {} measured releases without catching anything.",
            measures::QUIET_RELEASES
        );
        return;
    }
    println!(
        "Caught nothing in the last {} measured releases (review them):",
        measures::QUIET_RELEASES
    );
    for c in quiet {
        println!("  {c}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn minute_of_drops_seconds_and_fractions() {
        assert_eq!(
            minute_of("2026-12-11T06:16:51.434161784Z"),
            "2026-12-11 06:16 UTC"
        );
        assert_eq!(minute_of("later"), "later");
    }
}
