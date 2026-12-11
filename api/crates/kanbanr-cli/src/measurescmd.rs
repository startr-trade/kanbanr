//! `kanbanr release measures` and `kanbanr config measures` (FTR-127): derive a release's nine
//! outcomes from a private folder of raw records and the board's history, keep the result on the
//! board, and print it beside its targets and the previous release.
//!
//! The raw folder is read here, outside the board's write lock; only the derived result (digests
//! and numbers) is sent through the write path. The folder's path is never written anywhere.

use crate::backend::{Backend, Method};
use anyhow::{Context, anyhow};
use kanbanr_core::measures::{self, MeasuresView, Outcomes};
use std::collections::BTreeMap;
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

/// One row of the outcome table: its key, its name, its value as text, the value compared with
/// the target, and the target key.
struct Row {
    key: &'static str,
    name: &'static str,
    value: Option<String>,
    number: Option<f64>,
    target_key: &'static str,
}

fn hm(secs: i64) -> String {
    let m = secs.max(0) / 60;
    format!("{} h {:02} min", m / 60, m % 60)
}

/// The nine rows, O2 first: the number to watch.
fn rows(o: &Outcomes) -> Vec<Row> {
    let row = |key, name, target_key, v: Option<(String, f64)>| Row {
        key,
        name,
        value: v.as_ref().map(|(s, _)| s.clone()),
        number: v.map(|(_, n)| n),
        target_key,
    };
    vec![
        row(
            "o2",
            "Person touches per CI failure",
            "o2",
            o.o2.as_ref().map(|x| {
                (
                    format!("{} ({} overrides)", x.touches, x.overrides),
                    x.touches as f64,
                )
            }),
        ),
        row(
            "o1",
            "Person touches per release",
            "o1",
            o.o1.as_ref().map(|x| {
                (
                    format!(
                        "{} ({} recorded, {} pushes, {} unrecorded)",
                        x.total, x.recorded, x.pushes, x.unrecorded
                    ),
                    x.total as f64,
                )
            }),
        ),
        row(
            "o3",
            "Log transfers through the session",
            "o3",
            o.o3.map(|x| (x.to_string(), x as f64)),
        ),
        row(
            "o4",
            "Red runs on main",
            "o4",
            o.o4.map(|x| (x.to_string(), x as f64)),
        ),
        row(
            "o5",
            "Intent to tag",
            "o5_hours",
            o.o5.as_ref().map(|x| {
                (
                    format!(
                        "{} (machine {}, waiting {})",
                        hm(x.total_s),
                        hm(x.machine_s),
                        hm(x.waiting_s)
                    ),
                    x.total_s as f64 / 3600.0,
                )
            }),
        ),
        row(
            "o6",
            "Fix-loop length",
            "o6_minutes",
            o.o6.as_ref().and_then(|x| {
                let open = if x.open > 0 {
                    format!(", {} open", x.open)
                } else {
                    String::new()
                };
                match x.longest_s {
                    Some(s) => Some((format!("{}{open}", hm(s)), s as f64 / 60.0)),
                    None => Some((format!("no loop closed{open}"), 0.0)),
                }
            }),
        ),
        row(
            "o7",
            "Compute per release",
            "o7_minutes",
            o.o7.as_ref().map(|x| {
                let by: Vec<String> = x
                    .minutes_by_os
                    .iter()
                    .map(|(c, m)| format!("{c} {m}"))
                    .collect();
                let cost = x.cost_usd.map(|c| format!(", ${c:.2}")).unwrap_or_default();
                (
                    format!("{} min ({}){cost}", x.minutes, by.join(", ")),
                    x.minutes as f64,
                )
            }),
        ),
        row(
            "o8",
            "Builds per key",
            "o8_builds_per_key",
            o.o8.as_ref().map(|x| {
                (
                    format!(
                        "{} (tag build {} min, reruns {} min)",
                        x.per_key_max, x.tag_build_minutes, x.rerun_minutes
                    ),
                    x.per_key_max as f64,
                )
            }),
        ),
        row(
            "o9",
            "Escaped failures reaching main",
            "o9_reach_main",
            o.o9.as_ref().map(|x| {
                (
                    format!(
                        "{} ({} of {} shipped tested)",
                        x.reach_main,
                        x.tested.len(),
                        x.shipped.len()
                    ),
                    x.reach_main as f64,
                )
            }),
        ),
    ]
}

fn fmt_target(t: f64) -> String {
    if t.fract() == 0.0 {
        format!("{t:.0}")
    } else {
        format!("{t}")
    }
}

/// The outcome table and what goes under it.
fn print_view(view: &MeasuresView, checks: bool) {
    let Some(run) = &view.run else {
        println!("No measures derived for {} yet.", view.version);
        if checks {
            print_quiet(&view.quiet_checks);
        }
        return;
    };
    let previous: BTreeMap<&str, String> = view
        .previous
        .as_ref()
        .map(|p| {
            rows(&p.outcomes)
                .into_iter()
                .filter_map(|r| Some((r.key, r.value?)))
                .collect()
        })
        .unwrap_or_default();
    let prev_name = view
        .previous
        .as_ref()
        .map(|p| p.version.clone())
        .unwrap_or_else(|| "previous".into());
    println!(
        "{:<4} {:<34} {:<52} {:<8} {}",
        "", "outcome", "value", "target", prev_name
    );
    for r in rows(&run.outcomes) {
        let target = view.targets.get(r.target_key).copied();
        let mark = match (r.number, target) {
            (Some(n), Some(t)) if n <= t => "ok",
            (Some(_), Some(_)) => "OVER",
            _ => "",
        };
        println!(
            "{:<4} {:<34} {:<52} {:<8} {}",
            r.key.to_uppercase(),
            r.name,
            format!(
                "{}{}",
                r.value.unwrap_or_else(|| "absent".into()),
                if mark.is_empty() {
                    String::new()
                } else {
                    format!("  [{mark}]")
                }
            ),
            target.map(fmt_target).unwrap_or_else(|| "-".into()),
            previous.get(r.key).cloned().unwrap_or_else(|| "-".into()),
        );
    }
    println!(
        "Derived {} from {} raw records.",
        run.derived_at,
        run.records.len()
    );
    for n in &run.notes {
        println!("note: {n}");
    }
    if checks || !view.quiet_checks.is_empty() {
        print_quiet(&view.quiet_checks);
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
    fn rows_put_the_fix_loop_touches_first() {
        let r = rows(&Outcomes::default());
        assert_eq!(r.len(), 9);
        assert_eq!(r[0].key, "o2");
        assert!(r.iter().all(|r| r.value.is_none()));
    }
}
