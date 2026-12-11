//! `kanbanr onboard import|close|status` (FTR-131): bring a project with history onto a board,
//! its items, moves and releases under their original dates, in previewed parts, then close the
//! import. Original dates go nowhere else.

use crate::backend::{Backend, Method};
use anyhow::anyhow;
use serde_json::{Value, json};
use std::path::Path;

/// The committer date of the code repository's root commit, as RFC 3339: no original date may
/// be earlier. `None` when `dir` is not in a git repository, or is in the board's own.
pub fn first_commit_date(dir: &Path, data_dir: &Path) -> Option<String> {
    let git = |args: &[&str]| -> Option<String> {
        let out = std::process::Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(args)
            .output()
            .ok()?;
        out.status
            .success()
            .then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
            .filter(|s| !s.is_empty())
    };
    let top = git(&["rev-parse", "--show-toplevel"])?;
    let same = |a: &Path, b: &Path| match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(x), Ok(y)) => x == y,
        _ => false,
    };
    if same(Path::new(&top), data_dir) {
        return None;
    }
    let roots = git(&["rev-list", "--max-parents=0", "HEAD"])?;
    roots
        .lines()
        .filter_map(|sha| git(&["show", "-s", "--format=%cI", sha.trim()]))
        .min_by(|a, b| kanbanr_core::cmp_instants(a, b))
}

/// One result line of an onboarding part, as `kanbanr batch` prints its own, with the original
/// date of an imported item or a release recorded from history.
fn describe(r: &Value) -> String {
    let s = |k: &str| r[k].as_str().unwrap_or("").to_string();
    match s("op").as_str() {
        "release.record" if r["skipped"] == true => format!(
            "  = skip {:<12} {} ({})",
            "release.record",
            s("version"),
            s("reason")
        ),
        "release.record" => format!(
            "  + {:<17} {} as {}, shipped {} (from history)",
            "release.record",
            s("version"),
            s("tag"),
            s("shipped_at").get(..10).unwrap_or("")
        ),
        "feature.add" if r["imported"] == true => format!(
            "  + {:<17} {} {} [{}] created {}, {} move(s) (imported)",
            "feature.add",
            s("code"),
            s("title"),
            s("status"),
            s("created_at").get(..10).unwrap_or(""),
            r["moves"].as_u64().unwrap_or(0)
        ),
        _ => crate::describe_batch_result(r),
    }
}

/// `kanbanr onboard import --file <F> [--dry-run] [--message <M>]`.
pub fn import(
    client: &Backend,
    json_out: bool,
    p: &str,
    file: Option<&str>,
    message: Option<&str>,
    dry_run: bool,
) -> anyhow::Result<()> {
    let raw = match file {
        Some(path) => std::fs::read_to_string(path)?,
        None => {
            use std::io::Read;
            let mut s = String::new();
            std::io::stdin().read_to_string(&mut s)?;
            s
        }
    };
    let value: Value =
        serde_json::from_str(&raw).map_err(|e| anyhow!("invalid JSON bundle: {e}"))?;
    let cwd = std::env::current_dir().ok();
    let home = kanbanr_core::project::home_dir();
    let mut body = kanbanr_core::batch::normalize(value, message, &|| {
        kanbanr_core::project::project_revision(cwd.as_deref()?, home.as_deref())
    });
    if let Some(floor) = cwd
        .as_deref()
        .and_then(|d| first_commit_date(d, client.store().data_dir()))
    {
        body["floor"] = json!(floor);
    }
    let path = format!("/projects/{p}/onboarding/import");
    let resp = if dry_run {
        body["dry_run"] = json!(true);
        client.preview(Method::Post, &path, Some(body))?
    } else {
        client.write(Method::Post, &path, Some(body))?
    };
    if json_out {
        println!("{}", crate::pretty(&resp));
        return Ok(());
    }
    let v: Value = serde_json::from_str(&resp)?;
    let n = |k: &str| v[k].as_u64().unwrap_or(0);
    let totals = format!(
        "{} item(s), {} move(s), {} release(s) from history, {} skipped (already imported)",
        n("items"),
        n("moves"),
        n("releases"),
        n("skipped")
    );
    if dry_run {
        for r in v["results"].as_array().into_iter().flatten() {
            println!("{}", describe(r));
        }
        println!("dry run: nothing written ({totals})");
    } else {
        println!("imported {totals}");
    }
    Ok(())
}

/// `kanbanr onboard close`.
pub fn close(client: &Backend, json_out: bool, p: &str) -> anyhow::Result<()> {
    let resp = client.write(
        Method::Post,
        &format!("/projects/{p}/onboarding/close"),
        Some(json!({})),
    )?;
    if json_out {
        println!("{}", crate::pretty(&resp));
        return Ok(());
    }
    let v: Value = serde_json::from_str(&resp)?;
    println!(
        "onboarding import closed on {}: a further import with original dates is refused",
        v["closed_at"]
            .as_str()
            .unwrap_or("")
            .get(..10)
            .unwrap_or("")
    );
    Ok(())
}

/// `kanbanr onboard status [--json]`.
pub fn status(client: &Backend, json_out: bool, p: &str) -> anyhow::Result<()> {
    let resp = client.get(&format!("/projects/{p}/onboarding"))?;
    if json_out {
        println!("{}", crate::pretty(&resp));
        return Ok(());
    }
    let v: Value = serde_json::from_str(&resp)?;
    let state = v["state"].as_str().unwrap_or("never");
    let parts = v["parts"].as_array().cloned().unwrap_or_default();
    match state {
        "never" => println!("onboarding import: never run"),
        "closed" => println!(
            "onboarding import: closed on {} ({} part(s))",
            v["closed_at"]
                .as_str()
                .unwrap_or("")
                .get(..10)
                .unwrap_or(""),
            parts.len()
        ),
        _ => println!("onboarding import: open ({} part(s))", parts.len()),
    }
    for part in &parts {
        println!(
            "  {}  {} item(s), {} move(s), {} release(s)  by {}",
            part["at"].as_str().unwrap_or("").get(..10).unwrap_or(""),
            part["items"],
            part["moves"],
            part["releases"],
            part["by"].as_str().unwrap_or("")
        );
    }
    if state != "closed"
        && let Some(reason) = v["live_work"].as_str()
    {
        println!("  a further part is refused: the project holds work recorded live: {reason}");
    }
    Ok(())
}
