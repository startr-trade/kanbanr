//! Retrospective onboarding (FTR-131): the import that initialises a board with a project's
//! history under its original dates.
//!
//! The time fields keep meaning "when it happened". An imported entry puts its original date
//! there and gains `recorded_at`, the time of the import, beside it; `recorded_at` is present
//! only on imported entries, so it is also the label. The import runs while the project holds no
//! work recorded live, may take the history in several previewed parts, and is then closed. Its
//! state is `projects/<id>/onboarding.yaml`, beside `charter.yaml`.

use crate::batch::BatchOp;
use crate::error::{CoreError, Result};
use crate::models::FeatureItem;
use crate::releases::Release;
use crate::sprints::Sprint;
use crate::store::{Project, Store};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::path::PathBuf;

/// The state file's name, beside `charter.yaml`.
pub const ONBOARDING_FILE: &str = "onboarding.yaml";

/// Where a project's onboarding import stands: the parts imported, and when it was closed.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Onboarding {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub parts: Vec<Part>,
    /// When the import was closed; empty while it is open.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub closed_at: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub closed_by: String,
}

/// One imported part: when, by whom, from where, and what it held.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(
    feature = "schema",
    derive(schemars::JsonSchema),
    schemars(rename = "OnboardingPart")
)]
pub struct Part {
    pub at: String,
    #[serde(default)]
    pub by: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub origin: String,
    #[serde(default)]
    pub items: usize,
    #[serde(default)]
    pub moves: usize,
    #[serde(default)]
    pub releases: usize,
}

fn path(store: &Store, id: &str) -> PathBuf {
    store.project_dir(id).join(ONBOARDING_FILE)
}

/// A project's onboarding state; the default (never imported) when the file is absent.
pub fn load(store: &Store, id: &str) -> Result<Onboarding> {
    match std::fs::read_to_string(path(store, id)) {
        Ok(s) if !s.trim().is_empty() => Ok(crate::yaml::from_str(&s)?),
        _ => Ok(Onboarding::default()),
    }
}

fn save(store: &Store, id: &str, onboarding: &Onboarding) -> Result<()> {
    crate::atomic::write(path(store, id), crate::yaml::to_string(onboarding)?)?;
    Ok(())
}

/// An imported item's last original date: its last move's, else its creation.
fn last_original(f: &FeatureItem) -> &str {
    f.history
        .last()
        .map(|t| t.at.as_str())
        .unwrap_or(f.created_at.as_str())
}

/// The first piece of work recorded live, worded for the refusal, or `None`. In this order: an
/// item the import did not record; an imported item moved after its import; an imported item
/// edited after its import; a release the import did not record; any sprint.
pub fn live_work(project: &Project, releases: &[Release], sprints: &[Sprint]) -> Option<String> {
    if let Some(f) = project.features.iter().find(|f| !f.imported()) {
        return Some(format!("{} was recorded live, not imported", f.code));
    }
    if let Some(f) = project
        .features
        .iter()
        .find(|f| f.history.iter().any(|t| !t.imported()))
    {
        return Some(format!("{} was moved after its import", f.code));
    }
    if let Some(f) = project
        .features
        .iter()
        .find(|f| crate::cmp_instants(&f.updated_at, last_original(f)) != std::cmp::Ordering::Equal)
    {
        return Some(format!("{} was edited after its import", f.code));
    }
    if let Some(r) = releases.iter().find(|r| !r.from_history()) {
        return Some(format!(
            "release {} was made on the board, not recorded from history",
            r.version
        ));
    }
    if let Some(s) = sprints.first() {
        return Some(format!("sprint {} exists", s.code));
    }
    None
}

/// A full RFC 3339 timestamp with a time of day; a bare date is refused.
fn parses(date: &str) -> bool {
    time::OffsetDateTime::parse(date.trim(), &time::format_description::well_known::Rfc3339).is_ok()
}

/// Check every original date in the bundle, in bundle order: each is a full RFC 3339 timestamp,
/// none is after `now` or before `floor` (the project's first source commit, when known), an
/// item's dates are in order, and a release's `shipped_at` is not before the last original date
/// of any of its bundle items. The error names the op index, the item or release, the field and
/// the date.
pub fn check_dates(
    ops: &[BatchOp],
    now: &str,
    floor: Option<&str>,
) -> std::result::Result<(), (usize, String)> {
    use std::cmp::Ordering;
    let one = |i: usize,
               what: &str,
               field: &str,
               date: &str|
     -> std::result::Result<(), (usize, String)> {
        if !parses(date) {
            return Err((
                i,
                format!(
                    "{what}: {field} '{date}' is not a full RFC 3339 timestamp with a time of day"
                ),
            ));
        }
        if crate::cmp_instants(date, now) == Ordering::Greater {
            return Err((i, format!("{what}: {field} '{date}' is in the future")));
        }
        if let Some(floor) = floor.filter(|f| !f.trim().is_empty())
            && crate::before(date, floor)
        {
            return Err((
                i,
                format!("{what}: {field} '{date}' is before the project's first commit ({floor})"),
            ));
        }
        Ok(())
    };
    // The last original date of each item the bundle adds, by its ref and by its code.
    let mut last: std::collections::HashMap<String, String> = std::collections::HashMap::new();
    for (i, op) in ops.iter().enumerate() {
        match op {
            BatchOp::FeatureAdd {
                alias,
                code,
                title,
                history: Some(h),
                ..
            } => {
                let what = format!("feature.add '{title}'");
                one(i, &what, "history.created_at", &h.created_at)?;
                let mut prev = (String::from("history.created_at"), h.created_at.clone());
                for (k, m) in h.moves.iter().enumerate() {
                    let field = format!("history.moves[{k}].at");
                    one(i, &what, &field, &m.at)?;
                    if crate::before(&m.at, &prev.1) {
                        return Err((
                            i,
                            format!(
                                "{what}: {field} '{}' is before {} '{}': an item's dates must \
                                 be in order",
                                m.at, prev.0, prev.1
                            ),
                        ));
                    }
                    prev = (field, m.at.clone());
                }
                for key in alias.iter().chain(code.iter()) {
                    last.insert(key.clone(), prev.1.clone());
                }
            }
            BatchOp::ReleaseRecord(r) => {
                let what = format!("release.record {}", r.version);
                one(i, &what, "shipped_at", &r.shipped_at)?;
                for item in &r.items {
                    if let Some(date) = last.get(item)
                        && crate::before(&r.shipped_at, date)
                    {
                        return Err((
                            i,
                            format!(
                                "{what}: shipped_at '{}' is before {item}'s last date '{date}'",
                                r.shipped_at
                            ),
                        ));
                    }
                }
            }
            _ => {}
        }
    }
    Ok(())
}

/// The op name an onboarding bundle refuses because it records live work, or `None`.
fn records_live_work(op: &BatchOp) -> Option<&'static str> {
    Some(match op {
        BatchOp::FeatureMove { .. } => "feature.move",
        BatchOp::FeatureEdit { .. } => "feature.edit",
        BatchOp::FeatureApprove { .. } => "feature.approve",
        BatchOp::TestState { .. } => "test.state",
        BatchOp::TaskState { .. } => "task.state",
        BatchOp::TaskEdit { .. } => "task.edit",
        BatchOp::LessonAdd { .. } => "lesson.add",
        _ => return None,
    })
}

/// The day of an RFC 3339 timestamp, for messages.
fn day(at: &str) -> &str {
    at.get(..10).unwrap_or(at)
}

/// Import one part of a project's history (FTR-131). Refused, changing nothing, once the import
/// was closed or the project holds work recorded live; when an op is one an onboarding bundle
/// does not take, or lacks its `history` or `source`; or when a date fails [`check_dates`]. Then
/// the ops apply as a batch's do, every imported entry stamped with one `now`; one activity entry
/// is kept per item creation, per move and per release, under its original date. A dry run
/// returns the per-op results and writes nothing. The caller commits.
pub fn import(
    store: &Store,
    id: &str,
    ops: Vec<BatchOp>,
    dry_run: bool,
    floor: Option<&str>,
    by: &str,
    origin: &str,
) -> Result<Vec<Value>> {
    let project = store.load(id)?;
    let mut releases = crate::releases::load(store, id)?;
    let sprints = crate::sprints::load(store, id)?;
    let mut onboarding = load(store, id)?;
    if !onboarding.closed_at.is_empty() {
        return Err(CoreError::Refused(format!(
            "the onboarding import was closed on {}",
            day(&onboarding.closed_at)
        )));
    }
    if let Some(reason) = live_work(&project, &releases, &sprints) {
        return Err(CoreError::Refused(format!(
            "the project holds work recorded live: {reason}"
        )));
    }
    for (i, op) in ops.iter().enumerate() {
        if let Some(name) = records_live_work(op) {
            return Err(CoreError::BatchOpFailed(
                i,
                format!("{name} records live work; an onboarding bundle does not take it"),
            ));
        }
        match op {
            BatchOp::FeatureAdd {
                title,
                history,
                source,
                ..
            } => {
                if history.is_none() {
                    return Err(CoreError::BatchOpFailed(
                        i,
                        format!("feature.add '{title}' has no history (created_at and moves)"),
                    ));
                }
                if source.is_none() {
                    return Err(CoreError::BatchOpFailed(
                        i,
                        format!(
                            "feature.add '{title}' has no source: an imported item names where it came from"
                        ),
                    ));
                }
            }
            BatchOp::ReleaseRecord(r) if r.source.is_none() => {
                return Err(CoreError::BatchOpFailed(
                    i,
                    format!(
                        "release.record {} has no source: a recorded release names where it came from",
                        r.version
                    ),
                ));
            }
            _ => {}
        }
    }
    let now = crate::now_rfc3339();
    check_dates(&ops, &now, floor).map_err(|(i, why)| CoreError::BatchOpFailed(i, why))?;

    let (out, project) = store.apply_onboarding(id, project, &mut releases, ops, dry_run, &now)?;

    let items: Vec<&FeatureItem> = project
        .features
        .iter()
        .filter(|f| f.recorded_at == now)
        .collect();
    let recorded: Vec<&Release> = releases.iter().filter(|r| r.recorded_at == now).collect();
    let moves: usize = items.iter().map(|f| f.history.len()).sum();
    if dry_run {
        return Ok(out);
    }

    let entry = |time: &str, message: String, item: Option<&str>| crate::activity::Activity {
        time: time.to_string(),
        actor: by.to_string(),
        message,
        item: item.map(String::from),
        by_agent: None,
        origin: "onboarding".to_string(),
        recorded_at: now.clone(),
    };
    let mut activity = Vec::new();
    for f in &items {
        activity.push(entry(
            &f.created_at,
            format!("{} added: {} (imported)", f.code, f.title),
            Some(&f.code),
        ));
        for t in &f.history {
            activity.push(entry(
                &t.at,
                format!("{} {} -> {} (imported)", f.code, t.from, t.to),
                Some(&f.code),
            ));
        }
    }
    for r in &recorded {
        activity.push(entry(
            &r.shipped_at,
            format!("release {} shipped as {} (imported)", r.version, r.tag),
            None,
        ));
    }
    onboarding.parts.push(Part {
        at: now.clone(),
        by: by.to_string(),
        origin: origin.to_string(),
        items: items.len(),
        moves,
        releases: recorded.len(),
    });
    if !recorded.is_empty() {
        crate::releases::save(store, id, &releases)?;
    }
    save(store, id, &onboarding)?;
    crate::daylog::append_many(store.data_dir(), id, "activity", activity)?;
    Ok(out)
}

/// Close the onboarding import (FTR-131): after this, a further import with original dates is
/// refused. Refused when it is closed already or when no part was imported.
pub fn close(store: &Store, id: &str, by: &str) -> Result<Onboarding> {
    store.load_meta(id)?;
    let mut onboarding = load(store, id)?;
    if !onboarding.closed_at.is_empty() {
        return Err(CoreError::Refused(format!(
            "the onboarding import was closed on {} already",
            day(&onboarding.closed_at)
        )));
    }
    if onboarding.parts.is_empty() {
        return Err(CoreError::Refused(
            "no part was imported, so there is no onboarding import to close".into(),
        ));
    }
    onboarding.closed_at = crate::now_rfc3339();
    onboarding.closed_by = by.to_string();
    save(store, id, &onboarding)?;
    Ok(onboarding)
}

/// Where the onboarding import stands: `never`, `open` or `closed`, its parts, and the first
/// piece of work recorded live (which would refuse a further part), or null.
pub fn status(store: &Store, id: &str) -> Result<Value> {
    let project = store.load(id)?;
    let releases = crate::releases::load(store, id)?;
    let sprints = crate::sprints::load(store, id)?;
    let onboarding = load(store, id)?;
    let state = if !onboarding.closed_at.is_empty() {
        "closed"
    } else if onboarding.parts.is_empty() {
        "never"
    } else {
        "open"
    };
    Ok(json!({
        "state": state,
        "parts": onboarding.parts,
        "closed_at": onboarding.closed_at,
        "closed_by": onboarding.closed_by,
        "live_work": live_work(&project, &releases, &sprints),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::ProjectConfig;

    /// A store in its own temp dir, removed on drop, holding project `demo` with milestone M.
    struct Board {
        store: Store,
        dir: PathBuf,
    }
    impl Drop for Board {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }
    fn board(name: &str) -> Board {
        let dir =
            std::env::temp_dir().join(format!("kanbanr-onboarding-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let store = Store::new(dir.clone());
        store
            .init_project("demo", ProjectConfig::default_for("demo"))
            .unwrap();
        store
            .add_milestone("demo", "M", "", vec![], Some("M".into()))
            .unwrap();
        Board { store, dir }
    }
    fn ops(v: Value) -> Vec<BatchOp> {
        serde_json::from_value(v).unwrap()
    }
    fn src(n: usize) -> Value {
        json!({ "system": "github", "ref": format!("owner/repo#{n}") })
    }

    /// R-1: the original creation date is `created_at`; the import's own time is `recorded_at`
    /// (and the source's `imported_at`), never one shown as the other.
    #[test]
    fn an_imported_item_keeps_its_original_creation_date_beside_the_import_date() {
        let b = board("r1");
        let results = import(
            &b.store,
            "demo",
            ops(json!([
                { "op": "feature.add", "ref": "a", "title": "Old work", "milestone": "M",
                  "source": src(12), "original": "the issue text",
                  "history": { "created_at": "2026-03-02T09:14:00Z" } },
            ])),
            false,
            None,
            "T <t@example.com>",
            "terminal",
        )
        .unwrap();
        assert_eq!(results[0]["imported"], true);
        let p = b.store.load("demo").unwrap();
        let f = &p.features[0];
        assert_eq!(f.created_at, "2026-03-02T09:14:00Z");
        assert!(f.imported());
        assert_ne!(f.recorded_at, f.created_at);
        assert!(crate::before(&f.created_at, &f.recorded_at));
        assert_eq!(f.source.as_ref().unwrap().imported_at, f.recorded_at);
        // No moves: the item stays in the default status, last touched on its creation date.
        assert_eq!(f.status, "Planned");
        assert_eq!(f.updated_at, f.created_at);
        assert!(f.history.is_empty());
        // The file on disk holds both, as two fields.
        let yaml = std::fs::read_to_string(
            b.store
                .project_dir("demo")
                .join("features/Planned")
                .join(format!("{}.yaml", f.code)),
        )
        .unwrap_or_else(|_| {
            // The layout of the feature folder is the store's to choose; find the file.
            let mut found = String::new();
            for e in walk(&b.store.project_dir("demo")) {
                if e.file_name()
                    .is_some_and(|n| n == format!("{}.yaml", f.code).as_str())
                {
                    found = std::fs::read_to_string(&e).unwrap();
                }
            }
            found
        });
        assert!(yaml.contains("created_at: 2026-03-02T09:14:00Z"), "{yaml}");
        assert!(
            yaml.contains(&format!("recorded_at: {}", f.recorded_at)),
            "{yaml}"
        );
        // The creation is in the activity log under its original day, labelled.
        let log = crate::daylog::read_all::<crate::activity::Activity>(
            b.store.data_dir(),
            "demo",
            "activity",
        );
        let added = log
            .iter()
            .find(|a| a.item.as_deref() == Some(f.code.as_str()))
            .unwrap();
        assert_eq!(added.time, "2026-03-02T09:14:00Z");
        assert_eq!(added.recorded_at, f.recorded_at);
        assert!(added.message.contains("(imported)"), "{}", added.message);
        // The part is recorded, and the project's state says it is open.
        let st = status(&b.store, "demo").unwrap();
        assert_eq!(st["state"], "open");
        assert_eq!(st["parts"][0]["items"], 1);
        assert_eq!(st["live_work"], Value::Null);
    }

    fn walk(dir: &std::path::Path) -> Vec<PathBuf> {
        let mut out = Vec::new();
        if let Ok(entries) = std::fs::read_dir(dir) {
            for e in entries.flatten() {
                let p = e.path();
                if p.is_dir() {
                    out.extend(walk(&p));
                } else {
                    out.push(p);
                }
            }
        }
        out
    }

    /// R-2: each imported move keeps its original date and is marked imported; the item sits in
    /// the status its last move entered. A history of 500 items with three moves each is one
    /// load and one flush: one file per item, under its final status only, and each activity day
    /// file written once.
    // time-budget: an import of many moves
    #[test]
    fn imported_moves_carry_their_original_dates_in_history() {
        let b = board("r2");
        import(
            &b.store,
            "demo",
            ops(json!([
                { "op": "feature.add", "ref": "a", "title": "Shipped work", "milestone": "M",
                  "source": src(1),
                  "history": { "created_at": "2026-03-02T09:14:00Z",
                               "moves": [{ "to": "Scheduled", "at": "2026-03-05T10:00:00Z" },
                                         { "to": "Completed", "at": "2026-04-20T16:02:00Z" }] } },
            ])),
            false,
            None,
            "T <t@example.com>",
            "terminal",
        )
        .unwrap();
        let p = b.store.load("demo").unwrap();
        let f = &p.features[0];
        assert_eq!(f.status, "Completed");
        assert_eq!(f.updated_at, "2026-04-20T16:02:00Z");
        let moves: Vec<(&str, &str, &str)> = f
            .history
            .iter()
            .map(|t| (t.from.as_str(), t.to.as_str(), t.at.as_str()))
            .collect();
        assert_eq!(
            moves,
            [
                ("Planned", "Scheduled", "2026-03-05T10:00:00Z"),
                ("Scheduled", "Completed", "2026-04-20T16:02:00Z"),
            ]
        );
        assert!(
            f.history
                .iter()
                .all(|t| t.imported() && t.origin == "onboarding")
        );
        assert!(f.history.iter().all(|t| t.recorded_at == f.recorded_at));
        // A status the workflow does not have is refused, the whole bundle with it.
        let bad = import(
            &b.store,
            "demo",
            ops(json!([
                { "op": "feature.add", "title": "x", "milestone": "M", "source": src(2),
                  "history": { "created_at": "2026-03-02T09:14:00Z",
                               "moves": [{ "to": "Nowhere", "at": "2026-03-05T10:00:00Z" }] } },
            ])),
            false,
            None,
            "T",
            "",
        )
        .unwrap_err();
        assert!(matches!(bad, CoreError::BatchOpFailed(0, _)), "{bad}");
        assert_eq!(b.store.load("demo").unwrap().features.len(), 1);

        // 500 items, three moves each, one part.
        let many: Vec<Value> = (0..500)
            .map(|n| {
                let d = 1 + n % 28;
                json!({ "op": "feature.add", "title": format!("item {n}"), "milestone": "M",
                        "source": src(1000 + n),
                        "history": { "created_at": format!("2025-01-{d:02}T09:00:00Z"),
                                     "moves": [
                                         { "to": "Scheduled", "at": format!("2025-02-{d:02}T09:00:00Z") },
                                         { "to": "Planned", "at": format!("2025-03-{d:02}T09:00:00Z") },
                                         { "to": "Completed", "at": format!("2025-04-{d:02}T09:00:00Z") }] } })
            })
            .collect();
        let started = std::time::Instant::now();
        let results = import(&b.store, "demo", ops(json!(many)), false, None, "T", "").unwrap();
        let took = started.elapsed();
        assert_eq!(results.len(), 500);
        let p = b.store.load("demo").unwrap();
        assert_eq!(p.features.len(), 501);
        assert!(
            p.features
                .iter()
                .filter(|f| f.title.starts_with("item "))
                .all(|f| f.status == "Completed" && f.history.len() == 3)
        );
        // One file per item, under its final status only.
        let files = walk(&b.store.project_dir("demo"))
            .into_iter()
            .filter(|p| {
                p.extension().is_some_and(|x| x == "yaml")
                    && p.file_stem()
                        .is_some_and(|s| s.to_string_lossy().starts_with("FEAT-"))
            })
            .count();
        assert_eq!(files, 501);
        // The moves are in the activity log on their original days: 28 days a month, four months
        // of the big part plus the first item's three days.
        let days = std::fs::read_dir(b.store.project_dir("demo").join("activity"))
            .unwrap()
            .count();
        assert_eq!(days, 4 * 28 + 3);
        let st = status(&b.store, "demo").unwrap();
        assert_eq!(st["parts"].as_array().unwrap().len(), 2);
        assert_eq!(st["parts"][1]["moves"], 1500);
        // Well inside the board's write budget on any machine that runs the suite.
        assert!(took < std::time::Duration::from_secs(30), "{took:?}");
    }
}
