//! Release flow measures (FTR-127): the nine release outcomes O1–O9, derived from a private folder
//! of raw records and the board's own history, and kept as one file per derivation in the
//! project's `measures/<version>/` folder, written once and never rewritten, as gate results and
//! test timings are (`gates.rs`, `timings.rs`).
//!
//! The raw folder is read only through [`read_raw`]; the board gets each record's kind, id and
//! sha256, and the derived numbers. Never the folder's path, a log's text, an account or a runner
//! name: `read_raw` keeps no field that could hold one. [`derive`] reads no file and no clock.

use crate::error::{CoreError, Result};
use crate::store::Store;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

/// The project folder that holds the measures config and the kept derivations.
pub const FOLDER: &str = "measures";
/// The config file's name inside [`FOLDER`].
pub const CONFIG_FILE: &str = "config.yaml";
/// The schema the config and the result files are written in.
pub const SCHEMA: u32 = 1;
/// The keys a release's targets may hold: one per outcome figure the page marks.
pub const TARGET_KEYS: &[&str] = &[
    "o1",
    "o2",
    "o3",
    "o4",
    "o5_hours",
    "o6_minutes",
    "o7_minutes",
    "o7_macos_minutes",
    "o8_builds_per_key",
    "o8_tag_build_minutes",
    "o9_reach_main",
    "o9_shipped_tested",
];
/// How many measured releases a check must have run in, catching nothing, to be listed for review.
pub const QUIET_RELEASES: usize = 5;

// ---------------------------------------------------------------------------------------------
// Config
// ---------------------------------------------------------------------------------------------

/// A job name's OS class: the first rule whose `match` finds the name wins.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct OsClass {
    #[serde(rename = "match", default)]
    pub pattern: String,
    #[serde(default)]
    pub class: String,
}

/// A step that builds a unit (O8): `step` is matched against the step's name.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct BuildRule {
    #[serde(default)]
    pub step: String,
    #[serde(default)]
    pub unit: String,
    #[serde(default)]
    pub profile: String,
}

/// How this project's pipeline is read, and the targets per release
/// (`projects/<id>/measures/config.yaml`).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct MeasuresConfig {
    #[serde(default)]
    pub schema: u32,
    /// The main pipeline's workflow name (O4, O6).
    #[serde(default)]
    pub pipeline: String,
    /// The release stage whose first entry is the release intent.
    #[serde(default)]
    pub intent_stage: String,
    #[serde(default)]
    pub os_classes: Vec<OsClass>,
    #[serde(default)]
    pub builds: Vec<BuildRule>,
    /// A job that produced a shipped binary; group 1 is the target.
    #[serde(default)]
    pub shipped_job: String,
    /// A job that tested a shipped binary on its own system; group 1 is the target.
    #[serde(default)]
    pub tested_job: String,
    /// Per release version, per key of [`TARGET_KEYS`], the target value.
    #[serde(default)]
    pub targets: BTreeMap<String, BTreeMap<String, f64>>,
}

impl MeasuresConfig {
    /// Every `match`, `step`, `shipped_job` and `tested_job` compiles, and every target key names
    /// an outcome. The error names the entry.
    pub fn validate(&self) -> Result<()> {
        let compiles = |entry: String, pattern: &str| -> Result<()> {
            regex::Regex::new(pattern).map(|_| ()).map_err(|e| {
                CoreError::Unsupported(format!(
                    "measures config: {entry} '{pattern}' is not a regular expression: {e}"
                ))
            })
        };
        for (i, c) in self.os_classes.iter().enumerate() {
            compiles(format!("os_classes[{i}].match"), &c.pattern)?;
        }
        for (i, b) in self.builds.iter().enumerate() {
            compiles(format!("builds[{i}].step"), &b.step)?;
        }
        compiles("shipped_job".into(), &self.shipped_job)?;
        compiles("tested_job".into(), &self.tested_job)?;
        for (version, keys) in &self.targets {
            for key in keys.keys() {
                if !TARGET_KEYS.contains(&key.as_str()) {
                    return Err(CoreError::Unsupported(format!(
                        "measures config: targets.{version}.{key} names no outcome (known: {})",
                        TARGET_KEYS.join(", ")
                    )));
                }
            }
        }
        Ok(())
    }
}

fn folder(store: &Store, id: &str) -> PathBuf {
    store.project_dir(id).join(FOLDER)
}

/// The project's measures config, or `None` when it has none.
pub fn config(store: &Store, id: &str) -> Result<Option<MeasuresConfig>> {
    let path = folder(store, id).join(CONFIG_FILE);
    match std::fs::read_to_string(&path) {
        Ok(text) => Ok(Some(crate::yaml::from_str(&text)?)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}

/// Validate `cfg` and write it as the project's measures config (the write route commits it).
pub fn set_config(store: &Store, id: &str, cfg: &MeasuresConfig) -> Result<()> {
    cfg.validate()?;
    let mut cfg = cfg.clone();
    if cfg.schema == 0 {
        cfg.schema = SCHEMA;
    }
    let dir = folder(store, id);
    std::fs::create_dir_all(&dir)?;
    crate::atomic::write(dir.join(CONFIG_FILE), crate::yaml::to_string(&cfg)?)?;
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// A derivation, as kept
// ---------------------------------------------------------------------------------------------

/// One raw file read: its kind, its id (a run id, a gate's time, or the kind's own name) and the
/// sha256 of its bytes. No path, no name.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Default)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct RecordDigest {
    pub kind: String,
    pub id: String,
    pub sha256: String,
}

/// The release window: from the first entry into the intent stage to the tag, or to the
/// derivation time for a release not yet tagged.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Window {
    #[serde(default)]
    pub intent_at: String,
    #[serde(default)]
    pub end_at: String,
    #[serde(default)]
    pub tagged: bool,
}

/// O1: person touches between release intent and tag.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct O1 {
    /// Board commits with a person origin.
    pub recorded: u64,
    /// Distinct pushes that started hosted runs.
    pub pushes: u64,
    /// Failures reported in a session.
    pub unrecorded: u64,
    pub total: u64,
}

/// O2: person touches inside the worst fix loop.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct O2 {
    /// The largest count of O1 events inside one fix loop.
    pub touches: u64,
    /// The item moves with an override inside that loop.
    pub overrides: u64,
}

/// O5: intent to tag, split three ways. Whole seconds.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct O5 {
    pub total_s: i64,
    pub machine_s: i64,
    pub waiting_s: i64,
    pub other_s: i64,
}

/// O6: the longest fix loop, in whole seconds, and how many are still open.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct O6 {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub longest_s: Option<i64>,
    pub loops: u64,
    pub open: u64,
}

/// O7: compute per release.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct O7 {
    /// Hosted billable minutes, each job's rounded up.
    pub minutes: u64,
    pub minutes_by_os: BTreeMap<String, u64>,
    /// List-price cost in US dollars; absent without prices.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cost_usd: Option<f64>,
    /// User plus system CPU minutes of the local gates; absent without gate times.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub local_cpu_minutes: Option<f64>,
}

/// O8: builds per key, and rerun waste.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct O8 {
    pub per_key_max: u64,
    pub tag_build_minutes: u64,
    pub rerun_minutes: u64,
}

/// O9: escaped failures, and the shipped targets tested on their own system.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct O9 {
    pub reach_main: u64,
    pub shipped: Vec<String>,
    pub tested: Vec<String>,
}

/// The nine outcomes. One whose inputs are missing is absent, and the run's notes say why.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Outcomes {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub o1: Option<O1>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub o2: Option<O2>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub o3: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub o4: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub o5: Option<O5>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub o6: Option<O6>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub o7: Option<O7>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub o8: Option<O8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub o9: Option<O9>,
}

/// A test a hosted job failed, with its OS class and the tier that caught it.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Default)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Escape {
    pub test: String,
    pub os: String,
    /// `main`, `pull-request`, `tag` or `branch`.
    pub tier: String,
    pub run: String,
}

/// How many times one (unit, target, profile) key was built.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Default)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct BuildCount {
    pub unit: String,
    pub target: String,
    pub profile: String,
    pub count: u64,
}

/// One check: how many times it ran in the window and how many times it failed.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Default)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct CheckCount {
    pub check: String,
    pub runs: u64,
    pub caught: u64,
}

/// One fix loop: a check's first red to its next green, with the touches inside it.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct FixLoop {
    pub check: String,
    pub opened_at: String,
    /// Empty while the loop is open.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub closed_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub length_s: Option<i64>,
    pub touches: u64,
    pub overrides: u64,
}

/// One derivation, as kept in `measures/<version>/<YYYYMMDDTHHMMSSZ>.yaml`.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct MeasureRun {
    #[serde(default)]
    pub schema: u32,
    #[serde(default)]
    pub version: String,
    /// RFC 3339, UTC.
    #[serde(default)]
    pub derived_at: String,
    #[serde(default)]
    pub window: Window,
    #[serde(default)]
    pub records: Vec<RecordDigest>,
    #[serde(default)]
    pub outcomes: Outcomes,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub loops: Vec<FixLoop>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub escapes: Vec<Escape>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub builds: Vec<BuildCount>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub checks: Vec<CheckCount>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
    /// Keys this version does not know — written by a newer kanbanr — kept (FEAT-151).
    #[serde(
        flatten,
        default,
        skip_serializing_if = "crate::models::Extra::is_empty"
    )]
    #[cfg_attr(feature = "schema", schemars(with = "crate::models::ExtraSchema"))]
    pub extra: crate::models::Extra,
}

/// A version is one path segment: no separator, no `..`, not empty.
fn check_version(version: &str) -> Result<()> {
    if version.is_empty()
        || version == "."
        || version == ".."
        || version.contains(['/', '\\'])
        || version.chars().any(char::is_control)
    {
        return Err(CoreError::Unsupported(format!(
            "'{version}' is not a release version"
        )));
    }
    Ok(())
}

/// `YYYYMMDDTHHMMSSZ` of an RFC 3339 time, or `None` when it is not one.
fn stamp_of(at: &str) -> Option<String> {
    let digits: String = at.chars().filter(|c| c.is_ascii_digit()).take(14).collect();
    (digits.len() == 14).then(|| format!("{}T{}Z", &digits[..8], &digits[8..]))
}

/// Keep a derivation as a new file, `measures/<version>/<stamp>.yaml`. A file already there is
/// never overwritten: the write is refused.
pub fn write(store: &Store, id: &str, run: &MeasureRun) -> Result<PathBuf> {
    check_version(&run.version)?;
    let stamp = stamp_of(&run.derived_at)
        .ok_or_else(|| CoreError::Unsupported(format!("'{}' is not a time", run.derived_at)))?;
    let dir = folder(store, id).join(&run.version);
    std::fs::create_dir_all(&dir)?;
    let path = dir.join(format!("{stamp}.yaml"));
    if path.exists() {
        return Err(CoreError::Unsupported(format!(
            "measures for {} derived at {} are already kept; a result is never rewritten",
            run.version, run.derived_at
        )));
    }
    let mut run = run.clone();
    if run.schema == 0 {
        run.schema = SCHEMA;
    }
    crate::atomic::write(&path, crate::yaml::to_string(&run)?)?;
    Ok(path)
}

/// Every kept derivation of `version`, oldest first by file name. A file that cannot be read is
/// skipped.
pub fn runs(store: &Store, id: &str, version: &str) -> Result<Vec<MeasureRun>> {
    check_version(version)?;
    let Ok(entries) = std::fs::read_dir(folder(store, id).join(version)) else {
        return Ok(Vec::new());
    };
    let mut paths: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("yaml") && p.is_file())
        .collect();
    paths.sort();
    Ok(paths
        .iter()
        .filter_map(|p| std::fs::read_to_string(p).ok())
        .filter_map(|s| crate::yaml::from_str::<MeasureRun>(&s).ok())
        .collect())
}

// ---------------------------------------------------------------------------------------------
// The raw folder
// ---------------------------------------------------------------------------------------------

/// One step of a hosted job.
#[derive(Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct HostedStep {
    #[serde(default)]
    pub name: String,
    #[serde(default, deserialize_with = "null_string")]
    pub conclusion: String,
    #[serde(default, deserialize_with = "null_string")]
    pub started_at: String,
    #[serde(default, deserialize_with = "null_string")]
    pub completed_at: String,
}

/// One job of a hosted run.
#[derive(Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct HostedJob {
    #[serde(default)]
    pub name: String,
    #[serde(default, deserialize_with = "null_string")]
    pub conclusion: String,
    #[serde(default, deserialize_with = "null_string")]
    pub started_at: String,
    #[serde(default, deserialize_with = "null_string")]
    pub completed_at: String,
    #[serde(default)]
    pub steps: Vec<HostedStep>,
}

/// One hosted run. Only these fields are read: a run's link, its account and its runners are not.
#[derive(Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct HostedRun {
    /// The run id, as text; the file's own name when the record has none.
    #[serde(default, deserialize_with = "id_string")]
    pub database_id: String,
    #[serde(default)]
    pub workflow_name: String,
    #[serde(default)]
    pub event: String,
    #[serde(default)]
    pub head_branch: String,
    #[serde(default)]
    pub head_sha: String,
    #[serde(default, deserialize_with = "null_string")]
    pub conclusion: String,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub updated_at: String,
    #[serde(default)]
    pub jobs: Vec<HostedJob>,
}

fn null_string<'de, D: serde::Deserializer<'de>>(d: D) -> std::result::Result<String, D::Error> {
    Ok(Option::<String>::deserialize(d)?.unwrap_or_default())
}

fn id_string<'de, D: serde::Deserializer<'de>>(d: D) -> std::result::Result<String, D::Error> {
    Ok(match Option::<serde_json::Value>::deserialize(d)? {
        Some(serde_json::Value::Number(n)) => n.to_string(),
        Some(serde_json::Value::String(s)) => s,
        _ => String::new(),
    })
}

/// One local gate: its end, its resource use from `/usr/bin/time -v`, and its checks' lines.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct LocalGate {
    /// The gate's end, `YYYYMMDDTHHMMSSZ`, as its file names it.
    pub id: String,
    /// The same, as RFC 3339.
    pub end_at: String,
    pub user_s: f64,
    pub system_s: f64,
    pub elapsed_s: f64,
    pub max_rss_kb: u64,
    /// Whether its `.time` file was read.
    pub timed: bool,
    /// Each check line of its `.log`: the check and whether it passed.
    pub checks: Vec<(String, bool)>,
}

/// One session touch: a failure reported, or a failing log fetched, in a session.
#[derive(Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Touch {
    pub at: String,
    /// `log_fetch` or `report`.
    pub kind: String,
    #[serde(default, deserialize_with = "opt_id_string")]
    pub run: Option<String>,
}

fn opt_id_string<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> std::result::Result<Option<String>, D::Error> {
    Ok(match Option::<serde_json::Value>::deserialize(d)? {
        Some(serde_json::Value::Number(n)) => Some(n.to_string()),
        Some(serde_json::Value::String(s)) if !s.is_empty() => Some(s),
        _ => None,
    })
}

/// The list prices of hosted minutes, by OS class.
#[derive(Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Prices {
    #[serde(default)]
    pub as_of: String,
    #[serde(default)]
    pub usd_per_minute: BTreeMap<String, f64>,
}

/// What the raw folder held, as read; `records` lists every file read with its digest.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct RawFolder {
    pub hosted: Vec<HostedRun>,
    /// Per run id, the failing jobs' log text. Read for test names only; never kept.
    pub failed_logs: BTreeMap<String, String>,
    pub gates: Vec<LocalGate>,
    pub touches: Vec<Touch>,
    pub prices: Option<Prices>,
    pub records: Vec<RecordDigest>,
    /// Whether a `session/touches.jsonl` was there.
    pub has_touches: bool,
}

impl RawFolder {
    fn has_kind(&self, kind: &str) -> bool {
        self.records.iter().any(|r| r.kind == kind)
    }
}

fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// The error for a raw file that cannot be parsed: it names the file, relative to the folder.
fn unreadable(rel: &str, why: impl std::fmt::Display) -> CoreError {
    CoreError::Unsupported(format!(
        "the raw record {rel} cannot be read: {why}; nothing was written"
    ))
}

/// The files of `dir/sub` with their names, sorted; none when the folder is missing.
fn files_in(dir: &Path, sub: &str) -> Vec<(String, PathBuf)> {
    let Ok(entries) = std::fs::read_dir(dir.join(sub)) else {
        return Vec::new();
    };
    let mut out: Vec<(String, PathBuf)> = entries
        .flatten()
        .filter(|e| e.path().is_file())
        .map(|e| (e.file_name().to_string_lossy().to_string(), e.path()))
        .collect();
    out.sort();
    out
}

/// Is `s` a gate time, `YYYYMMDDTHHMMSSZ`?
fn is_stamp(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 16
        && b[8] == b'T'
        && b[15] == b'Z'
        && b[..8].iter().all(u8::is_ascii_digit)
        && b[9..15].iter().all(u8::is_ascii_digit)
}

/// `YYYYMMDDTHHMMSSZ` as RFC 3339.
fn stamp_rfc3339(s: &str) -> String {
    format!(
        "{}-{}-{}T{}:{}:{}Z",
        &s[..4],
        &s[4..6],
        &s[6..8],
        &s[9..11],
        &s[11..13],
        &s[13..15]
    )
}

/// `h:mm:ss` or `m:ss(.ss)` in seconds.
fn clock_seconds(s: &str) -> Option<f64> {
    let parts: Vec<&str> = s.trim().split(':').collect();
    let mut total = 0.0;
    for p in &parts {
        total = total * 60.0 + p.trim().parse::<f64>().ok()?;
    }
    (!parts.is_empty()).then_some(total)
}

/// The figures of one `/usr/bin/time -v` output: user, system, elapsed seconds and peak memory.
fn parse_time_v(text: &str) -> std::result::Result<(f64, f64, f64, u64), String> {
    let value = |label: &str| {
        text.lines().find_map(|l| {
            let l = l.trim();
            l.strip_prefix(label)
                .and_then(|r| r.rsplit_once(": ").map(|(_, v)| v.trim().to_string()))
        })
    };
    let user = value("User time (seconds)")
        .and_then(|v| v.parse::<f64>().ok())
        .ok_or("no 'User time (seconds)' line")?;
    let system = value("System time (seconds)")
        .and_then(|v| v.parse::<f64>().ok())
        .ok_or("no 'System time (seconds)' line")?;
    let elapsed = value("Elapsed (wall clock) time")
        .and_then(|v| clock_seconds(&v))
        .ok_or("no 'Elapsed (wall clock) time' line")?;
    let rss = value("Maximum resident set size (kbytes)")
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or(0);
    Ok((user, system, elapsed, rss))
}

/// A gate log's check lines: each line ending `ok` or `FAIL`, the rest of the line its check.
fn parse_gate_log(text: &str) -> Vec<(String, bool)> {
    text.lines()
        .filter_map(|l| {
            let l = l.trim();
            let (check, verdict) = l.rsplit_once(char::is_whitespace)?;
            let passed = match verdict {
                "ok" => true,
                "FAIL" => false,
                _ => return None,
            };
            let check = check.trim().trim_end_matches(['.', ':', '-']).trim();
            (!check.is_empty()).then(|| (check.to_string(), passed))
        })
        .collect()
}

/// Read the raw folder: the six kinds of file the Design names, each optional. A file it does not
/// know is ignored; one it knows but cannot parse stops the read, naming the file.
pub fn read_raw(dir: &Path) -> Result<RawFolder> {
    let mut raw = RawFolder::default();
    let read = |rel: &str, path: &Path| -> Result<Vec<u8>> {
        std::fs::read(path).map_err(|e| unreadable(rel, e))
    };
    // hosted/jobs/<run id>.json
    for (name, path) in files_in(dir, "hosted/jobs") {
        let Some(stem) = name.strip_suffix(".json") else {
            continue;
        };
        let rel = format!("hosted/jobs/{name}");
        let bytes = read(&rel, &path)?;
        let mut run: HostedRun = serde_json::from_slice(&bytes).map_err(|e| unreadable(&rel, e))?;
        if run.database_id.is_empty() {
            run.database_id = stem.to_string();
        }
        raw.records.push(RecordDigest {
            kind: "hosted_run".into(),
            id: stem.to_string(),
            sha256: sha256_hex(&bytes),
        });
        raw.hosted.push(run);
    }
    // hosted/failed-logs/run-<run id>.log
    for (name, path) in files_in(dir, "hosted/failed-logs") {
        let Some(id) = name
            .strip_prefix("run-")
            .and_then(|r| r.strip_suffix(".log"))
        else {
            continue;
        };
        let rel = format!("hosted/failed-logs/{name}");
        let bytes = read(&rel, &path)?;
        let text = String::from_utf8_lossy(&bytes).to_string();
        raw.records.push(RecordDigest {
            kind: "failed_log".into(),
            id: id.to_string(),
            sha256: sha256_hex(&bytes),
        });
        raw.failed_logs.insert(id.to_string(), text);
    }
    // local/gate-<time>.time and local/gate-<time>.log
    let mut gates: BTreeMap<String, LocalGate> = BTreeMap::new();
    for (name, path) in files_in(dir, "local") {
        let Some(rest) = name.strip_prefix("gate-") else {
            continue;
        };
        let (stamp, ext) = match rest.rsplit_once('.') {
            Some((s, e @ ("time" | "log"))) => (s, e),
            _ => continue,
        };
        let rel = format!("local/{name}");
        if !is_stamp(stamp) {
            return Err(unreadable(&rel, "its name holds no YYYYMMDDTHHMMSSZ time"));
        }
        let bytes = read(&rel, &path)?;
        let text = String::from_utf8_lossy(&bytes).to_string();
        let gate = gates.entry(stamp.to_string()).or_insert_with(|| LocalGate {
            id: stamp.to_string(),
            end_at: stamp_rfc3339(stamp),
            ..LocalGate::default()
        });
        if ext == "time" {
            let (u, s, e, rss) = parse_time_v(&text).map_err(|why| unreadable(&rel, why))?;
            gate.user_s = u;
            gate.system_s = s;
            gate.elapsed_s = e;
            gate.max_rss_kb = rss;
            gate.timed = true;
            raw.records.push(RecordDigest {
                kind: "gate_time".into(),
                id: stamp.to_string(),
                sha256: sha256_hex(&bytes),
            });
        } else {
            gate.checks = parse_gate_log(&text);
            raw.records.push(RecordDigest {
                kind: "gate_log".into(),
                id: stamp.to_string(),
                sha256: sha256_hex(&bytes),
            });
        }
    }
    raw.gates = gates.into_values().collect();
    // session/touches.jsonl
    let touches = dir.join("session").join("touches.jsonl");
    if touches.is_file() {
        let rel = "session/touches.jsonl";
        let bytes = read(rel, &touches)?;
        let text = String::from_utf8_lossy(&bytes);
        for (i, line) in text.lines().enumerate() {
            if line.trim().is_empty() {
                continue;
            }
            let t: Touch = serde_json::from_str(line)
                .map_err(|e| unreadable(rel, format!("line {}: {e}", i + 1)))?;
            if !matches!(t.kind.as_str(), "log_fetch" | "report") || parse_at(&t.at).is_none() {
                return Err(unreadable(
                    rel,
                    format!(
                        "line {}: a touch needs an RFC 3339 'at' and a kind of log_fetch or report",
                        i + 1
                    ),
                ));
            }
            raw.touches.push(t);
        }
        raw.has_touches = true;
        raw.records.push(RecordDigest {
            kind: "touches".into(),
            id: "touches".into(),
            sha256: sha256_hex(&bytes),
        });
    }
    // prices.yaml
    let prices = dir.join("prices.yaml");
    if prices.is_file() {
        let rel = "prices.yaml";
        let bytes = read(rel, &prices)?;
        let p: Prices =
            crate::yaml::parse(&String::from_utf8_lossy(&bytes)).map_err(|e| unreadable(rel, e))?;
        raw.prices = Some(p);
        raw.records.push(RecordDigest {
            kind: "prices".into(),
            id: "prices".into(),
            sha256: sha256_hex(&bytes),
        });
    }
    Ok(raw)
}

// ---------------------------------------------------------------------------------------------
// The board's own events
// ---------------------------------------------------------------------------------------------

/// A board commit made by a person: where it was made, when, and what it did.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct PersonEvent {
    pub at: String,
    /// `monitor`, `terminal` or `conversation`.
    pub origin: String,
    pub subject: String,
}

/// An item move that carried an override.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct OverrideMove {
    pub at: String,
    pub code: String,
    pub from: String,
    pub to: String,
}

/// The board's own events in a window.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct BoardEvents {
    pub person: Vec<PersonEvent>,
    pub overrides: Vec<OverrideMove>,
}

/// The origins that make a board commit a person's touch.
const PERSON_ORIGINS: &[&str] = &["monitor", "terminal", "conversation"];

/// The person's board commits and the override moves between `from` and `to` (RFC 3339, both
/// included), oldest first.
pub fn board_events(store: &Store, id: &str, from: &str, to: &str) -> Result<BoardEvents> {
    let commits = crate::git::commits_between(store.data_dir(), from, to)
        .map_err(|e| CoreError::Git(e.to_string()))?;
    let mut person: Vec<PersonEvent> = commits
        .iter()
        .filter_map(|c| {
            let origin = c
                .trailers
                .iter()
                .find(|(k, _)| k == "Kanbanr-Origin")
                .map(|(_, v)| v.clone())?;
            PERSON_ORIGINS
                .contains(&origin.as_str())
                .then(|| PersonEvent {
                    at: c.at.clone(),
                    origin,
                    subject: c.subject.clone(),
                })
        })
        .collect();
    person.reverse();
    let mut overrides = Vec::new();
    if let Ok(project) = store.load_meta(id) {
        for f in &project.features {
            for t in &f.history {
                if t.override_reason.as_deref().is_some_and(|r| !r.is_empty())
                    && in_window(&t.at, from, to)
                {
                    overrides.push(OverrideMove {
                        at: t.at.clone(),
                        code: f.code.clone(),
                        from: t.from.clone(),
                        to: t.to.clone(),
                    });
                }
            }
        }
    }
    overrides.sort_by(|a, b| crate::cmp_instants(&a.at, &b.at));
    Ok(BoardEvents { person, overrides })
}

// ---------------------------------------------------------------------------------------------
// Times
// ---------------------------------------------------------------------------------------------

/// Unix seconds of an RFC 3339 time; `None` for an empty or unset one (hosted records write
/// `0001-01-01T00:00:00Z` for a step that never ran).
fn parse_at(at: &str) -> Option<i64> {
    let t = OffsetDateTime::parse(at.trim(), &Rfc3339).ok()?;
    (t.year() >= 1970).then(|| t.unix_timestamp())
}

/// RFC 3339 of unix seconds.
fn fmt_at(secs: i64) -> String {
    OffsetDateTime::from_unix_timestamp(secs)
        .ok()
        .and_then(|t| t.format(&Rfc3339).ok())
        .unwrap_or_default()
}

/// `at` lies in `[from, to]`.
fn in_window(at: &str, from: &str, to: &str) -> bool {
    match (parse_at(at), parse_at(from), parse_at(to)) {
        (Some(a), Some(f), Some(t)) => f <= a && a <= t,
        _ => false,
    }
}

// ---------------------------------------------------------------------------------------------
// The derivation (pure: no file, no clock)
// ---------------------------------------------------------------------------------------------

const IN_HOSTED: &str = "hosted runs (hosted/jobs)";
const IN_TOUCHES: &str = "session touches (session/touches.jsonl)";
const IN_GATE_TIMES: &str = "local gate times (local/gate-*.time)";
const IN_PRICES: &str = "prices (prices.yaml)";

/// A job name's OS class: the first rule that finds it, else `other`.
fn os_class(rules: &[(regex::Regex, String)], job: &str) -> String {
    rules
        .iter()
        .find(|(re, _)| re.is_match(job))
        .map(|(_, c)| c.clone())
        .unwrap_or_else(|| "other".into())
}

/// The text in a job name's first brackets: `binary (x86_64-unknown-linux-gnu)` gives the target.
fn bracketed(name: &str) -> String {
    let Some(open) = name.find(['(', '[']) else {
        return String::new();
    };
    let close = if name.as_bytes()[open] == b'(' {
        ')'
    } else {
        ']'
    };
    name[open + 1..]
        .split_once(close)
        .map(|(t, _)| t.trim().to_string())
        .unwrap_or_default()
}

/// Whole seconds between two RFC 3339 times, when both are set and in order.
fn span(start: &str, end: &str) -> Option<i64> {
    let (s, e) = (parse_at(start)?, parse_at(end)?);
    (e >= s).then_some(e - s)
}

/// Seconds as whole minutes, rounded up.
fn minutes_up(secs: i64) -> u64 {
    (secs.max(0) as u64).div_ceil(60)
}

/// A job's billable minutes: its run time rounded up.
fn job_minutes(job: &HostedJob) -> u64 {
    span(&job.started_at, &job.completed_at).map_or(0, minutes_up)
}

/// The tier that caught a run's failures: `main`, `pull-request`, `tag` or `branch`.
fn tier_of(run: &HostedRun, version: &str) -> &'static str {
    match run.event.as_str() {
        "pull_request" => "pull-request",
        "push" if run.head_branch == "main" => "main",
        "push" if !version.is_empty() && run.head_branch == version => "tag",
        _ => "branch",
    }
}

/// The length of the union of `intervals`.
fn union_len(intervals: &[(i64, i64)]) -> i64 {
    let mut v: Vec<(i64, i64)> = intervals.iter().copied().filter(|(s, e)| e > s).collect();
    v.sort();
    let mut total = 0;
    let mut cur: Option<(i64, i64)> = None;
    for (s, e) in v {
        cur = match cur {
            Some((cs, ce)) if s <= ce => Some((cs, ce.max(e))),
            Some((cs, ce)) => {
                total += ce - cs;
                Some((s, e))
            }
            None => Some((s, e)),
        };
    }
    if let Some((cs, ce)) = cur {
        total += ce - cs;
    }
    total
}

/// A failed log's lines, by the job they came from. A hosted log line is `job<TAB>step<TAB>time
/// text`; a line without the job's name belongs to `""`. The leading time is dropped.
fn log_by_job(text: &str) -> BTreeMap<String, String> {
    let mut out: BTreeMap<String, String> = BTreeMap::new();
    for line in text.lines() {
        let mut fields = line.splitn(3, '\t');
        let (job, rest) = match (fields.next(), fields.next(), fields.next()) {
            (Some(job), Some(_step), Some(rest)) => (job.to_string(), rest),
            _ => (String::new(), line),
        };
        let rest = match rest.split_once(' ') {
            Some((head, tail)) if parse_at(head).is_some() => tail,
            _ => rest,
        };
        let buf = out.entry(job).or_default();
        buf.push_str(rest);
        buf.push('\n');
    }
    out
}

/// The release window: from the first entry into the config's intent stage to the tag, or to
/// `now` for a release not yet tagged. `None` when the release never entered that stage.
pub fn window(
    cfg: &MeasuresConfig,
    release: &crate::releases::Release,
    now: &str,
) -> Option<Window> {
    let intent = release
        .stages
        .iter()
        .filter(|s| s.stage == cfg.intent_stage)
        .filter_map(|s| parse_at(&s.at))
        .min()?;
    let tagged = parse_at(&release.tagged_at);
    let end = tagged
        .or_else(|| parse_at(now))
        .unwrap_or(intent)
        .max(intent);
    Some(Window {
        intent_at: fmt_at(intent),
        end_at: fmt_at(end),
        tagged: tagged.is_some(),
    })
}

/// An outcome whose inputs are missing is absent: say which, and answer `true`.
fn absent(notes: &mut Vec<String>, outcome: &str, inputs: &[(&str, bool)]) -> bool {
    let missing: Vec<&str> = inputs
        .iter()
        .filter(|(_, ok)| !ok)
        .map(|(n, _)| *n)
        .collect();
    if missing.is_empty() {
        return false;
    }
    notes.push(format!(
        "{outcome}: no {}, so it is not derived",
        missing.join(" and no ")
    ));
    true
}

/// Derive the nine outcomes of `release` from the board's events and the raw records. Reads no
/// file and no clock: `tree_of` gives a commit's tree from the code repository, `now` stands for
/// the end of a release not yet tagged.
pub fn derive(
    cfg: &MeasuresConfig,
    release: &crate::releases::Release,
    board: &BoardEvents,
    raw: &RawFolder,
    tree_of: &dyn Fn(&str) -> Option<String>,
    now: &str,
) -> MeasureRun {
    let mut run = MeasureRun {
        schema: SCHEMA,
        version: release.version.clone(),
        derived_at: now.to_string(),
        records: raw.records.clone(),
        ..MeasureRun::default()
    };
    let mut notes: Vec<String> = Vec::new();

    // The window.
    let Some(w) = window(cfg, release, now) else {
        notes.push(format!(
            "{} has not entered the {} stage, so there is no window to measure",
            release.version, cfg.intent_stage
        ));
        run.notes = notes;
        return run;
    };
    let (Some(intent), Some(end)) = (parse_at(&w.intent_at), parse_at(&w.end_at)) else {
        run.notes = notes;
        return run;
    };
    run.window = w;
    let inside = |t: i64| intent <= t && t <= end;

    let has_hosted = raw.has_kind("hosted_run");
    let has_touches = raw.has_touches;
    let has_gate_times = raw.has_kind("gate_time");

    let os_rules: Vec<(regex::Regex, String)> = cfg
        .os_classes
        .iter()
        .filter_map(|c| {
            regex::Regex::new(&c.pattern)
                .ok()
                .map(|re| (re, c.class.clone()))
        })
        .collect();
    let mut runs: Vec<&HostedRun> = raw
        .hosted
        .iter()
        .filter(|r| parse_at(&r.created_at).is_some_and(inside))
        .collect();
    runs.sort_by_key(|r| parse_at(&r.created_at));
    let pipeline: Vec<&HostedRun> = runs
        .iter()
        .copied()
        .filter(|r| r.workflow_name == cfg.pipeline)
        .collect();
    let gates: Vec<&LocalGate> = raw
        .gates
        .iter()
        .filter(|g| parse_at(&g.end_at).is_some_and(inside))
        .collect();

    // O1's events: the person's board commits, the pushes that started runs, the failures
    // reported in a session. Each with its time.
    let mut recorded: Vec<i64> = board
        .person
        .iter()
        .filter(|e| PERSON_ORIGINS.contains(&e.origin.as_str()))
        .filter_map(|e| parse_at(&e.at))
        .filter(|t| inside(*t))
        .collect();
    recorded.sort();
    let mut pushes: BTreeMap<(String, String, String), i64> = BTreeMap::new();
    for r in &runs {
        if matches!(r.event.as_str(), "push" | "pull_request")
            && let Some(t) = parse_at(&r.created_at)
        {
            let key = (r.event.clone(), r.head_branch.clone(), r.head_sha.clone());
            let first = pushes.entry(key).or_insert(t);
            *first = (*first).min(t);
        }
    }
    let reports: Vec<i64> = raw
        .touches
        .iter()
        .filter(|t| t.kind == "report")
        .filter_map(|t| parse_at(&t.at))
        .filter(|t| inside(*t))
        .collect();
    let mut events: Vec<i64> = recorded
        .iter()
        .chain(pushes.values())
        .chain(reports.iter())
        .copied()
        .collect();
    events.sort();

    // O1
    if !absent(
        &mut notes,
        "O1",
        &[(IN_HOSTED, has_hosted), (IN_TOUCHES, has_touches)],
    ) {
        let (rec, push, unrec) = (
            recorded.len() as u64,
            pushes.len() as u64,
            reports.len() as u64,
        );
        run.outcomes.o1 = Some(O1 {
            recorded: rec,
            pushes: push,
            unrecorded: unrec,
            total: rec + push + unrec,
        });
    }

    // O6's loops: a pipeline job's failure opens one, the next success of that job closes it.
    let mut finished: Vec<(i64, &str, &str)> = pipeline
        .iter()
        .flat_map(|r| r.jobs.iter())
        .filter_map(|j| {
            parse_at(&j.completed_at).map(|t| (t, j.name.as_str(), j.conclusion.as_str()))
        })
        .collect();
    finished.sort();
    let mut open: BTreeMap<&str, i64> = BTreeMap::new();
    let mut loops: Vec<(String, i64, Option<i64>)> = Vec::new();
    for (t, name, conclusion) in finished {
        match conclusion {
            "failure" => {
                open.entry(name).or_insert(t);
            }
            "success" => {
                if let Some(opened) = open.remove(name) {
                    loops.push((name.to_string(), opened, Some(t)));
                }
            }
            _ => {}
        }
    }
    loops.extend(open.into_iter().map(|(n, o)| (n.to_string(), o, None)));
    loops.sort_by(|a, b| (a.1, &a.0).cmp(&(b.1, &b.0)));
    let override_times: Vec<i64> = board
        .overrides
        .iter()
        .filter_map(|o| parse_at(&o.at))
        .filter(|t| inside(*t))
        .collect();
    run.loops = loops
        .iter()
        .map(|(check, opened, closed)| {
            let until = closed.unwrap_or(end);
            let within = |t: &&i64| *opened < **t && **t <= until;
            FixLoop {
                check: check.clone(),
                opened_at: fmt_at(*opened),
                closed_at: closed.map(fmt_at).unwrap_or_default(),
                length_s: closed.map(|c| c - opened),
                touches: events.iter().filter(within).count() as u64,
                overrides: override_times.iter().filter(within).count() as u64,
            }
        })
        .collect();

    // O2
    if !absent(
        &mut notes,
        "O2",
        &[(IN_HOSTED, has_hosted), (IN_TOUCHES, has_touches)],
    ) {
        run.outcomes.o2 = Some(
            run.loops
                .iter()
                .max_by_key(|l| (l.touches, l.overrides))
                .map(|l| O2 {
                    touches: l.touches,
                    overrides: l.overrides,
                })
                .unwrap_or_default(),
        );
    }

    // O3
    if !absent(&mut notes, "O3", &[(IN_TOUCHES, has_touches)]) {
        run.outcomes.o3 = Some(
            raw.touches
                .iter()
                .filter(|t| t.kind == "log_fetch")
                .filter(|t| parse_at(&t.at).is_some_and(inside))
                .count() as u64,
        );
    }

    // O4
    if !absent(&mut notes, "O4", &[(IN_HOSTED, has_hosted)]) {
        run.outcomes.o4 = Some(
            pipeline
                .iter()
                .filter(|r| {
                    r.event == "push" && r.head_branch == "main" && r.conclusion == "failure"
                })
                .count() as u64,
        );
    }

    // O5
    if !absent(
        &mut notes,
        "O5",
        &[
            (IN_HOSTED, has_hosted),
            (IN_TOUCHES, has_touches),
            (IN_GATE_TIMES, has_gate_times),
        ],
    ) {
        let clip = |(s, e): (i64, i64)| (s.max(intent), e.min(end));
        let mut machine: Vec<(i64, i64)> = runs
            .iter()
            .filter_map(|r| Some((parse_at(&r.created_at)?, parse_at(&r.updated_at)?)))
            .map(clip)
            .collect();
        machine.extend(gates.iter().filter(|g| g.timed).filter_map(|g| {
            let e = parse_at(&g.end_at)?;
            Some(clip((e - g.elapsed_s.round() as i64, e)))
        }));
        machine.retain(|(s, e)| e > s);
        let machine_s = union_len(&machine);
        let mut waiting_s = 0;
        let mut previous = intent;
        for &t in &events {
            let covered = machine.iter().any(|(s, e)| *s <= t && t <= *e);
            if !covered {
                let last_machine = machine
                    .iter()
                    .filter(|(_, e)| *e <= t)
                    .map(|(_, e)| *e)
                    .max()
                    .unwrap_or(intent);
                let from = previous.max(last_machine);
                waiting_s += (t - from).max(0);
            }
            previous = previous.max(t);
        }
        let total_s = end - intent;
        run.outcomes.o5 = Some(O5 {
            total_s,
            machine_s,
            waiting_s,
            other_s: (total_s - machine_s - waiting_s).max(0),
        });
    }

    // O6
    if !absent(&mut notes, "O6", &[(IN_HOSTED, has_hosted)]) {
        run.outcomes.o6 = Some(O6 {
            longest_s: run.loops.iter().filter_map(|l| l.length_s).max(),
            loops: run.loops.len() as u64,
            open: run.loops.iter().filter(|l| l.length_s.is_none()).count() as u64,
        });
    }

    // O7
    if !absent(&mut notes, "O7", &[(IN_HOSTED, has_hosted)]) {
        let mut by_os: BTreeMap<String, u64> = BTreeMap::new();
        for j in runs.iter().flat_map(|r| r.jobs.iter()) {
            let m = job_minutes(j);
            if m > 0 {
                *by_os.entry(os_class(&os_rules, &j.name)).or_default() += m;
            }
        }
        let minutes = by_os.values().sum();
        let cost_usd = match &raw.prices {
            None => {
                notes.push(format!("O7: no {IN_PRICES}, so no cost"));
                None
            }
            Some(p) => {
                let unpriced: Vec<&str> = by_os
                    .keys()
                    .filter(|c| !p.usd_per_minute.contains_key(*c))
                    .map(String::as_str)
                    .collect();
                if unpriced.is_empty() {
                    let cost: f64 = by_os
                        .iter()
                        .map(|(c, m)| *m as f64 * p.usd_per_minute[c])
                        .sum();
                    Some((cost * 100.0).round() / 100.0)
                } else {
                    notes.push(format!(
                        "O7: prices.yaml has no rate for {}, so no cost",
                        unpriced.join(", ")
                    ));
                    None
                }
            }
        };
        let local_cpu_minutes = if has_gate_times {
            let secs: f64 = gates
                .iter()
                .filter(|g| g.timed)
                .map(|g| g.user_s + g.system_s)
                .sum();
            Some((secs / 60.0 * 10.0).round() / 10.0)
        } else {
            notes.push(format!("O7: no {IN_GATE_TIMES}, so no local CPU minutes"));
            None
        };
        run.outcomes.o7 = Some(O7 {
            minutes,
            minutes_by_os: by_os,
            cost_usd,
            local_cpu_minutes,
        });
    }

    // O8
    let build_rules: Vec<(regex::Regex, &BuildRule)> = cfg
        .builds
        .iter()
        .filter_map(|b| regex::Regex::new(&b.step).ok().map(|re| (re, b)))
        .collect();
    let is_tag = |r: &HostedRun| tier_of(r, &release.version) == "tag";
    if !absent(&mut notes, "O8", &[(IN_HOSTED, has_hosted)]) {
        let mut counts: BTreeMap<(String, String, String), u64> = BTreeMap::new();
        for r in &runs {
            for j in &r.jobs {
                for s in j.steps.iter().filter(|s| s.conclusion == "success") {
                    for (re, rule) in &build_rules {
                        if re.is_match(&s.name) {
                            *counts
                                .entry((
                                    rule.unit.clone(),
                                    bracketed(&j.name),
                                    rule.profile.clone(),
                                ))
                                .or_default() += 1;
                        }
                    }
                }
            }
        }
        let mut tag_build_s = 0;
        for r in raw.hosted.iter().filter(|r| is_tag(r)) {
            for s in r.jobs.iter().flat_map(|j| j.steps.iter()) {
                if build_rules.iter().any(|(re, _)| re.is_match(&s.name)) {
                    tag_build_s += span(&s.started_at, &s.completed_at).unwrap_or(0);
                }
            }
        }
        let mut verified: BTreeSet<String> = BTreeSet::new();
        let mut rerun_minutes = 0;
        for r in &pipeline {
            let tree = tree_of(&r.head_sha);
            if let Some(t) = &tree
                && verified.contains(t)
            {
                rerun_minutes += r.jobs.iter().map(job_minutes).sum::<u64>();
            }
            if r.conclusion == "success"
                && let Some(t) = tree
            {
                verified.insert(t);
            }
        }
        run.builds = counts
            .iter()
            .map(|((unit, target, profile), count)| BuildCount {
                unit: unit.clone(),
                target: target.clone(),
                profile: profile.clone(),
                count: *count,
            })
            .collect();
        run.outcomes.o8 = Some(O8 {
            per_key_max: counts.values().copied().max().unwrap_or(0),
            tag_build_minutes: minutes_up(tag_build_s),
            rerun_minutes,
        });
    }

    // O9
    if !absent(&mut notes, "O9", &[(IN_HOSTED, has_hosted)]) {
        let mut escapes: BTreeSet<Escape> = BTreeSet::new();
        let mut unlogged: Vec<&str> = Vec::new();
        for r in &runs {
            let failed: Vec<&HostedJob> = r
                .jobs
                .iter()
                .filter(|j| j.conclusion == "failure")
                .collect();
            if failed.is_empty() {
                continue;
            }
            let Some(log) = raw.failed_logs.get(&r.database_id) else {
                unlogged.push(&r.database_id);
                continue;
            };
            let tier = tier_of(r, &release.version);
            for (job, text) in log_by_job(log) {
                let os = if !job.is_empty() {
                    os_class(&os_rules, &job)
                } else if failed.len() == 1 {
                    os_class(&os_rules, &failed[0].name)
                } else {
                    "unknown".to_string()
                };
                for (test, passed) in crate::evidence::parse_results(&text) {
                    if !passed {
                        escapes.insert(Escape {
                            test,
                            os: os.clone(),
                            tier: tier.to_string(),
                            run: r.database_id.clone(),
                        });
                    }
                }
            }
        }
        if unlogged.is_empty() {
            run.escapes = escapes.into_iter().collect();
            let tag_tree = (!release.tag_commit.is_empty())
                .then(|| tree_of(&release.tag_commit))
                .flatten();
            let verifies = |r: &HostedRun| {
                is_tag(r)
                    || (r.workflow_name == cfg.pipeline
                        && r.conclusion == "success"
                        && tag_tree.is_some()
                        && tree_of(&r.head_sha) == tag_tree)
            };
            let targets_of = |pattern: &str| -> BTreeSet<String> {
                let Ok(re) = regex::Regex::new(pattern) else {
                    return BTreeSet::new();
                };
                raw.hosted
                    .iter()
                    .filter(|r| verifies(r))
                    .flat_map(|r| r.jobs.iter())
                    .filter(|j| j.conclusion == "success")
                    .filter_map(|j| re.captures(&j.name)?.get(1).map(|m| m.as_str().to_string()))
                    .collect()
            };
            let shipped = targets_of(&cfg.shipped_job);
            let tested_on_own = targets_of(&cfg.tested_job);
            run.outcomes.o9 = Some(O9 {
                reach_main: run.escapes.iter().filter(|e| e.tier == "main").count() as u64,
                tested: shipped.intersection(&tested_on_own).cloned().collect(),
                shipped: shipped.into_iter().collect(),
            });
        } else {
            notes.push(format!(
                "O9: no failed log (hosted/failed-logs) for run {}, so it is not derived",
                unlogged.join(", ")
            ));
        }
    }

    // The checks: each hosted job and each local gate line, how often it ran and failed.
    let mut checks: BTreeMap<String, (u64, u64)> = BTreeMap::new();
    for r in &runs {
        for j in &r.jobs {
            if matches!(j.conclusion.as_str(), "success" | "failure") {
                let c = checks
                    .entry(format!("{}: {}", r.workflow_name, j.name))
                    .or_default();
                c.0 += 1;
                c.1 += u64::from(j.conclusion == "failure");
            }
        }
    }
    for g in &gates {
        for (check, passed) in &g.checks {
            let c = checks.entry(format!("gate: {check}")).or_default();
            c.0 += 1;
            c.1 += u64::from(!passed);
        }
    }
    run.checks = checks
        .into_iter()
        .map(|(check, (runs, caught))| CheckCount {
            check,
            runs,
            caught,
        })
        .collect();
    run.notes = notes;
    run
}

// ---------------------------------------------------------------------------------------------
// The view
// ---------------------------------------------------------------------------------------------

/// The previous measured release's newest outcomes.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct PreviousMeasures {
    pub version: String,
    pub derived_at: String,
    pub outcomes: Outcomes,
}

/// What the Releases page shows for one release: the newest derivation, this release's targets,
/// the previous measured release's outcomes, and the checks that caught nothing lately.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct MeasuresView {
    pub version: String,
    pub run: Option<MeasureRun>,
    pub targets: BTreeMap<String, f64>,
    pub previous: Option<PreviousMeasures>,
    pub quiet_checks: Vec<String>,
    /// The nine outcomes as the page and the CLI show them, O2 first, then O1, O3 to O9; empty with
    /// no derivation.
    pub rows: Vec<OutcomeRow>,
}

/// How an outcome stands against its target.
pub const WITHIN_TARGET: &str = "within target";
pub const OVER_TARGET: &str = "over target";
/// A target is set for none of this outcome.
pub const NO_TARGET: &str = "no target";
/// The outcome is absent: a raw record it needs was missing.
pub const NOT_DERIVED: &str = "not derived";
/// The outcome's rule had nothing to count in this release: O2 and O6 with no closed fix loop.
pub const NOTHING_TO_MEASURE: &str = "nothing to measure";

/// One outcome as shown: its key (`O1`), name, value with its unit, this release's target with its
/// unit, the previous release's value, and its state against the target.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct OutcomeRow {
    pub key: String,
    pub name: String,
    /// The value with its unit, or `not derived`.
    pub value: String,
    /// The target with its unit, or empty when none is set.
    pub target: String,
    /// The previous measured release's value, or empty when there is none.
    pub previous: String,
    /// One of `within target`, `over target`, `no target`, `not derived`, `nothing to measure`.
    pub state: String,
}

/// An outcome's figure: its text with units, the number compared with the target (in the target's
/// unit), and whether its rule had anything to count.
struct Figure {
    text: String,
    n: f64,
    measured: bool,
}

fn hm(secs: i64) -> String {
    let m = secs.max(0) / 60;
    format!("{} h {:02} min", m / 60, m % 60)
}

/// The nine outcomes in the order shown, O2 (the number to watch) first, then O1, O3 to O9: key, name, target key, the target's unit, and the figure.
#[allow(clippy::type_complexity)]
fn outcome_table() -> Vec<(
    &'static str,
    &'static str,
    &'static str,
    &'static str,
    fn(&Outcomes) -> Option<Figure>,
)> {
    vec![
        ("O2", "Person touches per CI failure", "o2", "", |o| {
            let loops = o.o6.as_ref().map_or(1, |l| l.loops);
            o.o2.as_ref().map(|x| Figure {
                text: if loops == 0 {
                    "no fix loop".to_string()
                } else {
                    format!("{} ({} overrides)", x.touches, x.overrides)
                },
                n: x.touches as f64,
                measured: loops > 0,
            })
        }),
        ("O1", "Person touches per release", "o1", "", |o| {
            o.o1.as_ref().map(|x| Figure {
                text: format!(
                    "{} ({} recorded, {} pushes, {} unrecorded)",
                    x.total, x.recorded, x.pushes, x.unrecorded
                ),
                n: x.total as f64,
                measured: true,
            })
        }),
        ("O3", "Log transfers through the session", "o3", "", |o| {
            o.o3.map(|x| Figure {
                text: x.to_string(),
                n: x as f64,
                measured: true,
            })
        }),
        ("O4", "Red runs on main", "o4", "", |o| {
            o.o4.map(|x| Figure {
                text: x.to_string(),
                n: x as f64,
                measured: true,
            })
        }),
        ("O5", "Intent to tag", "o5_hours", "h", |o| {
            o.o5.as_ref().map(|x| Figure {
                text: format!(
                    "{} (machine {}, waiting {})",
                    hm(x.total_s),
                    hm(x.machine_s),
                    hm(x.waiting_s)
                ),
                n: x.total_s as f64 / 3600.0,
                measured: true,
            })
        }),
        ("O6", "Fix-loop length", "o6_minutes", "min", |o| {
            o.o6.as_ref().map(|x| {
                let open = if x.open > 0 {
                    format!(", {} open", x.open)
                } else {
                    String::new()
                };
                match x.longest_s {
                    Some(s) => Figure {
                        text: format!("{} min{open}", (s.max(0) as u64).div_ceil(60)),
                        n: s as f64 / 60.0,
                        measured: true,
                    },
                    None => Figure {
                        text: format!("no loop closed{open}"),
                        n: 0.0,
                        measured: false,
                    },
                }
            })
        }),
        ("O7", "Compute per release", "o7_minutes", "min", |o| {
            o.o7.as_ref().map(|x| {
                let by: Vec<String> = x
                    .minutes_by_os
                    .iter()
                    .map(|(c, m)| format!("{c} {m}"))
                    .collect();
                let by = if by.is_empty() {
                    String::new()
                } else {
                    format!(" ({})", by.join(", "))
                };
                let cost = x.cost_usd.map(|c| format!(", ${c:.2}")).unwrap_or_default();
                Figure {
                    text: format!("{} min{by}{cost}", x.minutes),
                    n: x.minutes as f64,
                    measured: true,
                }
            })
        }),
        ("O8", "Builds per key", "o8_builds_per_key", "", |o| {
            o.o8.as_ref().map(|x| Figure {
                text: format!(
                    "{} (tag build {} min, reruns {} min)",
                    x.per_key_max, x.tag_build_minutes, x.rerun_minutes
                ),
                n: x.per_key_max as f64,
                measured: true,
            })
        }),
        (
            "O9",
            "Escaped failures reaching main",
            "o9_reach_main",
            "",
            |o| {
                o.o9.as_ref().map(|x| Figure {
                    text: format!(
                        "{} ({} of {} shipped tested)",
                        x.reach_main,
                        x.tested.len(),
                        x.shipped.len()
                    ),
                    n: x.reach_main as f64,
                    measured: true,
                })
            },
        ),
    ]
}

/// A target with its unit: `12 h`, `90 min`, `1`.
fn target_text(t: f64, unit: &str) -> String {
    let n = if t.fract() == 0.0 {
        format!("{t:.0}")
    } else {
        format!("{t}")
    };
    if unit.is_empty() {
        n
    } else {
        format!("{n} {unit}")
    }
}

/// The nine rows, O2 first, then O1, O3 to O9, for `outcomes` against `targets`, beside the previous release's.
pub fn outcome_rows(
    outcomes: &Outcomes,
    targets: &BTreeMap<String, f64>,
    previous: Option<&Outcomes>,
) -> Vec<OutcomeRow> {
    outcome_table()
        .into_iter()
        .map(|(key, name, target_key, unit, figure)| {
            let target = targets.get(target_key).copied();
            let f = figure(outcomes);
            let state = match (&f, target) {
                (None, _) => NOT_DERIVED,
                (Some(f), _) if !f.measured => NOTHING_TO_MEASURE,
                (Some(_), None) => NO_TARGET,
                (Some(f), Some(t)) if f.n <= t => WITHIN_TARGET,
                (Some(_), Some(_)) => OVER_TARGET,
            };
            OutcomeRow {
                key: key.into(),
                name: name.into(),
                value: f.map_or_else(|| NOT_DERIVED.to_string(), |f| f.text),
                target: target.map(|t| target_text(t, unit)).unwrap_or_default(),
                previous: previous
                    .map(|p| figure(p).map_or_else(|| NOT_DERIVED.to_string(), |f| f.text))
                    .unwrap_or_default(),
                state: state.into(),
            }
        })
        .collect()
}

/// The releases up to and including `version`, in the order they were added, each with its newest
/// derivation, for those measured. A version the board does not list stands alone.
fn measured_up_to(store: &Store, id: &str, version: &str) -> Result<Vec<(String, MeasureRun)>> {
    let releases = crate::releases::load(store, id)?;
    let mut versions: Vec<String> = releases.iter().map(|r| r.version.clone()).collect();
    match versions.iter().position(|v| v == version) {
        Some(i) => versions.truncate(i + 1),
        None => versions = vec![version.to_string()],
    }
    let mut out = Vec::new();
    for v in versions {
        if check_version(&v).is_err() {
            continue;
        }
        if let Some(newest) = runs(store, id, &v)?.pop() {
            out.push((v, newest));
        }
    }
    Ok(out)
}

/// The checks that ran in each of the last [`QUIET_RELEASES`] measured releases, up to and
/// including `version`, and caught nothing in any of them. Empty with fewer measured releases.
pub fn quiet_checks(store: &Store, id: &str, version: &str) -> Result<Vec<String>> {
    let measured = measured_up_to(store, id, version)?;
    if measured.len() < QUIET_RELEASES {
        return Ok(Vec::new());
    }
    let last = &measured[measured.len() - QUIET_RELEASES..];
    let quiet_in = |run: &MeasureRun| -> BTreeSet<String> {
        run.checks
            .iter()
            .filter(|c| c.runs > 0 && c.caught == 0)
            .map(|c| c.check.clone())
            .collect()
    };
    let mut quiet = quiet_in(&last[0].1);
    for (_, run) in &last[1..] {
        let here = quiet_in(run);
        quiet.retain(|c| here.contains(c));
    }
    Ok(quiet.into_iter().collect())
}

/// What the page shows for `version`.
pub fn view(store: &Store, id: &str, version: &str) -> Result<MeasuresView> {
    check_version(version)?;
    let run = runs(store, id, version)?.pop();
    let targets = config(store, id)?
        .and_then(|c| c.targets.get(version).cloned())
        .unwrap_or_default();
    let measured = measured_up_to(store, id, version)?;
    let previous = measured
        .iter()
        .rev()
        .find(|(v, _)| v != version)
        .map(|(v, r)| PreviousMeasures {
            version: v.clone(),
            derived_at: r.derived_at.clone(),
            outcomes: r.outcomes.clone(),
        });
    let rows = run
        .as_ref()
        .map(|r| {
            outcome_rows(
                &r.outcomes,
                &targets,
                previous.as_ref().map(|p| &p.outcomes),
            )
        })
        .unwrap_or_default();
    Ok(MeasuresView {
        version: version.to_string(),
        run,
        targets,
        previous,
        quiet_checks: quiet_checks(store, id, version)?,
        rows,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(crate) fn scratch(name: &str) -> (Store, PathBuf) {
        static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "kanbanr-measures-{}-{name}-{}",
            std::process::id(),
            N.fetch_add(1, std::sync::atomic::Ordering::SeqCst)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("projects").join("demo")).unwrap();
        (Store::new(&dir), dir)
    }

    /// A scratch raw folder, outside the repository, with the given files.
    pub(crate) fn raw_folder(name: &str, files: &[(&str, &str)]) -> PathBuf {
        static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "kanbanr-measures-raw-{}-{name}-{}",
            std::process::id(),
            N.fetch_add(1, std::sync::atomic::Ordering::SeqCst)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        for (rel, text) in files {
            let p = dir.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, text).unwrap();
        }
        dir
    }

    pub(crate) fn sample_config() -> MeasuresConfig {
        MeasuresConfig {
            schema: 1,
            pipeline: "CI".into(),
            intent_stage: "candidate".into(),
            os_classes: vec![
                OsClass {
                    pattern: "windows".into(),
                    class: "windows".into(),
                },
                OsClass {
                    pattern: "macos|apple-darwin".into(),
                    class: "macos".into(),
                },
                OsClass {
                    pattern: "".into(),
                    class: "linux".into(),
                },
            ],
            builds: vec![
                BuildRule {
                    step: "Build CLI".into(),
                    unit: "cli".into(),
                    profile: "release".into(),
                },
                BuildRule {
                    step: "^Test$".into(),
                    unit: "tests".into(),
                    profile: "dev".into(),
                },
            ],
            shipped_job: r"binary \((.+)\)".into(),
            tested_job: r"release-legs \((.+)\)".into(),
            targets: BTreeMap::from([(
                "v0.9.0".to_string(),
                BTreeMap::from([("o1".to_string(), 8.0), ("o2".to_string(), 1.0)]),
            )]),
        }
    }

    /// FTR-127 R-6: a pattern that does not compile, or a target key that names no outcome, is
    /// refused, naming the entry; nothing is written.
    #[test]
    fn a_config_with_a_bad_pattern_or_an_unknown_target_is_refused() {
        let (store, dir) = scratch("config");
        let mut bad = sample_config();
        bad.os_classes[1].pattern = "macos(".into();
        let err = set_config(&store, "demo", &bad).unwrap_err().to_string();
        assert!(err.contains("os_classes[1].match"), "{err}");
        let mut bad = sample_config();
        bad.builds[0].step = "[".into();
        let err = set_config(&store, "demo", &bad).unwrap_err().to_string();
        assert!(err.contains("builds[0].step"), "{err}");
        let mut bad = sample_config();
        bad.tested_job = "(".into();
        let err = set_config(&store, "demo", &bad).unwrap_err().to_string();
        assert!(err.contains("tested_job"), "{err}");
        let mut bad = sample_config();
        bad.targets
            .get_mut("v0.9.0")
            .unwrap()
            .insert("o10".into(), 1.0);
        let err = set_config(&store, "demo", &bad).unwrap_err().to_string();
        assert!(err.contains("targets.v0.9.0.o10"), "{err}");
        assert_eq!(config(&store, "demo").unwrap(), None);
        // A good one is kept and read back.
        set_config(&store, "demo", &sample_config()).unwrap();
        assert_eq!(config(&store, "demo").unwrap(), Some(sample_config()));
        let _ = std::fs::remove_dir_all(dir);
    }

    fn run_at(version: &str, at: &str, o3: u64) -> MeasureRun {
        MeasureRun {
            schema: 1,
            version: version.into(),
            derived_at: at.into(),
            outcomes: Outcomes {
                o3: Some(o3),
                ..Outcomes::default()
            },
            ..MeasureRun::default()
        }
    }

    /// FTR-127 R-2: a derivation is kept as a new file that is never rewritten; the newest is
    /// the one shown.
    #[test]
    fn a_result_is_written_once_and_the_newest_is_shown() {
        let (store, dir) = scratch("once");
        let first = write(&store, "demo", &run_at("v0.9.0", "2026-12-18T10:02:11Z", 1)).unwrap();
        let before = std::fs::read_to_string(&first).unwrap();
        assert_eq!(
            first.file_name().unwrap().to_string_lossy(),
            "20261218T100211Z.yaml"
        );
        // The same second again is refused, and the kept file is untouched.
        let err = write(&store, "demo", &run_at("v0.9.0", "2026-12-18T10:02:11Z", 9))
            .unwrap_err()
            .to_string();
        assert!(err.contains("never rewritten"), "{err}");
        assert_eq!(std::fs::read_to_string(&first).unwrap(), before);
        write(&store, "demo", &run_at("v0.9.0", "2026-12-18T11:00:00Z", 2)).unwrap();
        let all = runs(&store, "demo", "v0.9.0").unwrap();
        assert_eq!(all.len(), 2);
        assert_eq!(all[0].outcomes.o3, Some(1));
        assert_eq!(all.last().unwrap().outcomes.o3, Some(2));
        let shown = view(&store, "demo", "v0.9.0").unwrap();
        assert_eq!(shown.run.unwrap().outcomes.o3, Some(2));
        // The view orders the rows O2 first, then O1, O3 to O9; an outcome not derived says so.
        let keys: Vec<&str> = shown.rows.iter().map(|r| r.key.as_str()).collect();
        assert_eq!(keys, ["O2", "O1", "O3", "O4", "O5", "O6", "O7", "O8", "O9"]);
        assert_eq!(
            (shown.rows[2].value.as_str(), shown.rows[2].state.as_str()),
            ("2", NO_TARGET)
        );
        assert_eq!(
            (shown.rows[0].value.as_str(), shown.rows[0].state.as_str()),
            (NOT_DERIVED, NOT_DERIVED)
        );
        // A version that is not one path segment is refused.
        assert!(write(&store, "demo", &run_at("../x", "2026-12-18T11:00:00Z", 2)).is_err());
        let _ = std::fs::remove_dir_all(dir);
    }

    pub(crate) fn hosted_json(id: &str, extra: &str) -> String {
        format!(
            r#"{{"databaseId": {id}, "workflowName": "CI", "event": "push", "headBranch": "main",
              "headSha": "abc", "conclusion": "failure", "url": "https://example.invalid/run/{id}",
              "createdAt": "2026-12-01T10:00:00Z", "updatedAt": "2026-12-01T10:20:00Z",
              "jobs": [{{"name": "test (windows-2025)", "conclusion": "failure",
                "runnerName": "a-runner-name", "startedAt": "2026-12-01T10:01:00Z",
                "completedAt": "2026-12-01T10:10:30Z", "steps": []}}]{extra}}}"#
        )
    }

    const TIME_V: &str = "\tCommand being timed: \"make ci\"\n\tUser time (seconds): 600.50\n\tSystem time (seconds): 59.50\n\tElapsed (wall clock) time (h:mm:ss or m:ss): 0:20:00\n\tMaximum resident set size (kbytes): 2048000\n";

    /// FTR-127 R-3: a raw file that kanbanr knows but cannot parse stops the read, naming the
    /// file; one it does not know is ignored.
    #[test]
    fn an_unreadable_record_stops_the_derivation_naming_the_file() {
        let dir = raw_folder(
            "unreadable",
            &[
                ("hosted/jobs/111.json", "{ not json"),
                ("notes.txt", "ignored"),
            ],
        );
        let err = read_raw(&dir).unwrap_err().to_string();
        assert!(err.contains("hosted/jobs/111.json"), "{err}");
        let _ = std::fs::remove_dir_all(&dir);
        for (rel, text) in [
            ("local/gate-20261201T100000Z.time", "no figures here"),
            (
                "session/touches.jsonl",
                "{\"at\": \"2026-12-01T10:00:00Z\", \"kind\": \"chat\"}",
            ),
            ("prices.yaml", "usd_per_minute: [1, 2"),
            ("local/gate-yesterday.time", TIME_V),
        ] {
            let dir = raw_folder("unreadable-kind", &[(rel, text)]);
            let err = read_raw(&dir).unwrap_err().to_string();
            assert!(err.contains(rel), "{rel}: {err}");
            let _ = std::fs::remove_dir_all(&dir);
        }
        // Unknown files only: nothing read, no error.
        let dir = raw_folder(
            "unknown",
            &[("hosted/other.txt", "x"), ("local/notes.md", "y")],
        );
        let raw = read_raw(&dir).unwrap();
        assert!(raw.records.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// FTR-127 R-2: every raw file read is listed by kind, id and sha256, and the kept result
    /// holds no path, link or log text from the raw folder, and no runner name.
    #[test]
    fn a_result_lists_every_record_read_by_digest_and_holds_no_path_url_or_log_text() {
        let log = "test (windows-2025)\tRun tests\t2026-12-01T10:09:00.0000000Z        FAIL [   0.010s] (1/2) kanbanr-core paths::tests::secret_log_line\n";
        let dir = raw_folder(
            "digest",
            &[
                ("hosted/jobs/111.json", &hosted_json("111", "")),
                ("hosted/failed-logs/run-111.log", log),
                ("local/gate-20261201T103000Z.time", TIME_V),
                ("local/gate-20261201T103000Z.log", "fmt ok\nclippy FAIL\n"),
                (
                    "session/touches.jsonl",
                    "{\"at\": \"2026-12-01T10:15:00Z\", \"kind\": \"report\", \"run\": 111}\n",
                ),
                (
                    "prices.yaml",
                    "as_of: 2026-11-01\nusd_per_minute: {linux: 0.008, windows: 0.016}\n",
                ),
            ],
        );
        let raw = read_raw(&dir).unwrap();
        let kinds: Vec<(&str, &str)> = raw
            .records
            .iter()
            .map(|r| (r.kind.as_str(), r.id.as_str()))
            .collect();
        assert_eq!(
            kinds,
            vec![
                ("hosted_run", "111"),
                ("failed_log", "111"),
                ("gate_log", "20261201T103000Z"),
                ("gate_time", "20261201T103000Z"),
                ("touches", "touches"),
                ("prices", "prices"),
            ]
        );
        let digest = sha256_hex(log.as_bytes());
        assert!(raw.records.iter().any(|r| r.sha256 == digest));
        assert!(raw.records.iter().all(|r| r.sha256.len() == 64));
        assert_eq!(raw.hosted[0].database_id, "111");
        assert_eq!(
            raw.gates[0].checks,
            vec![("fmt".to_string(), true), ("clippy".to_string(), false)]
        );
        assert!((raw.gates[0].user_s - 600.5).abs() < 1e-9);
        assert_eq!(raw.gates[0].elapsed_s, 1200.0);
        assert_eq!(raw.touches[0].run.as_deref(), Some("111"));

        let release = crate::releases::Release {
            version: "v0.9.0".into(),
            stages: vec![crate::releases::StageChange {
                stage: "candidate".into(),
                at: "2026-12-01T09:00:00Z".into(),
                ..Default::default()
            }],
            tagged_at: "2026-12-01T12:00:00Z".into(),
            ..Default::default()
        };
        let run = derive(
            &sample_config(),
            &release,
            &BoardEvents::default(),
            &raw,
            &|_| None,
            "2026-12-02T00:00:00Z",
        );
        assert_eq!(run.records, raw.records);
        let text = crate::yaml::to_string(&run).unwrap();
        let folder = dir.to_string_lossy().to_string();
        // path-compare: ok, a negative assertion that the raw folder's path, as it was given, is not kept
        assert!(!text.contains(&folder), "{text}");
        assert!(!text.contains("kanbanr-measures-raw"), "{text}");
        assert!(!text.contains("http"), "{text}");
        assert!(!text.contains("a-runner-name"), "{text}");
        assert!(!text.contains("FAIL ["), "{text}");
        assert!(!text.contains("2026-12-01T10:09:00.0000000Z"), "{text}");
        // The test's name is kept: it is what the escape is about.
        assert!(text.contains("secret_log_line"), "{text}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    // ---- derive, on built values ----

    fn job(name: &str, conclusion: &str, start: &str, end: &str) -> HostedJob {
        HostedJob {
            name: name.into(),
            conclusion: conclusion.into(),
            started_at: start.into(),
            completed_at: end.into(),
            steps: Vec::new(),
        }
    }

    fn step(name: &str, conclusion: &str, start: &str, end: &str) -> HostedStep {
        HostedStep {
            name: name.into(),
            conclusion: conclusion.into(),
            started_at: start.into(),
            completed_at: end.into(),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn hrun(
        id: &str,
        workflow: &str,
        event: &str,
        branch: &str,
        sha: &str,
        conclusion: &str,
        created: &str,
        updated: &str,
        jobs: Vec<HostedJob>,
    ) -> HostedRun {
        HostedRun {
            database_id: id.into(),
            workflow_name: workflow.into(),
            event: event.into(),
            head_branch: branch.into(),
            head_sha: sha.into(),
            conclusion: conclusion.into(),
            created_at: created.into(),
            updated_at: updated.into(),
            jobs,
        }
    }

    fn t(hm: &str) -> String {
        format!("2026-12-01T{hm}:00Z")
    }

    fn release(stages: &[(&str, &str)], tagged_at: &str) -> crate::releases::Release {
        crate::releases::Release {
            version: "v0.9.0".into(),
            stages: stages
                .iter()
                .map(|(stage, at)| crate::releases::StageChange {
                    stage: stage.to_string(),
                    at: at.to_string(),
                    ..Default::default()
                })
                .collect(),
            tagged_at: tagged_at.into(),
            ..Default::default()
        }
    }

    fn touch(at: &str, kind: &str) -> Touch {
        Touch {
            at: at.into(),
            kind: kind.into(),
            run: None,
        }
    }

    /// A raw folder holding every kind of record: these runs, touches and gates, and prices.
    fn complete(hosted: Vec<HostedRun>, touches: Vec<Touch>, gates: Vec<LocalGate>) -> RawFolder {
        let mut records: Vec<RecordDigest> = hosted
            .iter()
            .map(|r| RecordDigest {
                kind: "hosted_run".into(),
                id: r.database_id.clone(),
                sha256: "0".repeat(64),
            })
            .collect();
        for (kind, id) in [
            ("gate_time", "g"),
            ("touches", "touches"),
            ("prices", "prices"),
        ] {
            records.push(RecordDigest {
                kind: kind.into(),
                id: id.into(),
                sha256: "0".repeat(64),
            });
        }
        RawFolder {
            hosted,
            failed_logs: BTreeMap::new(),
            gates,
            touches,
            prices: Some(Prices {
                as_of: "2026-11-01".into(),
                usd_per_minute: BTreeMap::from([
                    ("linux".to_string(), 0.008),
                    ("windows".to_string(), 0.016),
                    ("macos".to_string(), 0.08),
                ]),
            }),
            records,
            has_touches: true,
        }
    }

    fn person(at: &str, origin: &str) -> PersonEvent {
        PersonEvent {
            at: at.into(),
            origin: origin.into(),
            subject: "s".into(),
        }
    }

    fn gate(end: &str, elapsed_s: f64, user_s: f64, system_s: f64) -> LocalGate {
        LocalGate {
            id: end.into(),
            end_at: end.into(),
            user_s,
            system_s,
            elapsed_s,
            timed: true,
            ..LocalGate::default()
        }
    }

    fn no_tree(_: &str) -> Option<String> {
        None
    }

    /// FTR-127 R-1: the window runs from the first entry into the intent stage to the tag, or to
    /// the derivation time for a release not yet tagged; what lies outside it is not counted.
    #[test]
    fn the_window_runs_from_the_first_intent_stage_entry_to_the_tag() {
        let cfg = sample_config();
        let runs = vec![
            hrun(
                "1",
                "CI",
                "push",
                "main",
                "a",
                "failure",
                &t("08:00"),
                &t("08:10"),
                vec![],
            ),
            hrun(
                "2",
                "CI",
                "push",
                "main",
                "b",
                "failure",
                &t("12:00"),
                &t("12:10"),
                vec![],
            ),
            hrun(
                "3",
                "CI",
                "push",
                "main",
                "c",
                "failure",
                &t("16:00"),
                &t("16:10"),
                vec![],
            ),
        ];
        let raw = complete(runs, vec![], vec![]);
        let stages = [
            ("main", t("08:30")),
            ("candidate", t("09:00")),
            ("main", t("10:00")),
            ("candidate", t("11:00")),
        ];
        let stages: Vec<(&str, &str)> = stages.iter().map(|(s, a)| (*s, a.as_str())).collect();
        let tagged = derive(
            &cfg,
            &release(&stages, &t("15:00")),
            &BoardEvents::default(),
            &raw,
            &no_tree,
            &t("23:00"),
        );
        assert_eq!(
            tagged.window,
            Window {
                intent_at: t("09:00"),
                end_at: t("15:00"),
                tagged: true
            }
        );
        assert_eq!(tagged.outcomes.o4, Some(1));
        assert_eq!(tagged.outcomes.o5.as_ref().unwrap().total_s, 6 * 3600);
        // Not tagged yet: the window ends at the derivation time.
        let open = derive(
            &cfg,
            &release(&stages, ""),
            &BoardEvents::default(),
            &raw,
            &no_tree,
            &t("17:00"),
        );
        assert_eq!(open.window.end_at, t("17:00"));
        assert!(!open.window.tagged);
        assert_eq!(open.outcomes.o4, Some(2));
        // Never in the intent stage: no window, nothing derived, and a note says why.
        let none = derive(
            &cfg,
            &release(&[("main", &t("10:00"))], ""),
            &BoardEvents::default(),
            &raw,
            &no_tree,
            &t("17:00"),
        );
        assert_eq!(none.outcomes, Outcomes::default());
        assert!(none.notes[0].contains("candidate"), "{:?}", none.notes);
    }

    /// FTR-127 R-1 (O1, O3): person-origin board commits, distinct pushes and reported failures
    /// in the window are the person's touches; a fetched log is O3's, not O1's.
    #[test]
    fn person_touches_count_person_origin_commits_pushes_and_reported_failures() {
        let board = BoardEvents {
            person: vec![
                person(&t("08:00"), "monitor"),
                person(&t("10:00"), "monitor"),
                person(&t("10:30"), "terminal"),
                person(&t("11:00"), "conversation"),
                person(&t("11:10"), "delegated"),
            ],
            overrides: vec![],
        };
        let runs = vec![
            hrun(
                "1",
                "CI",
                "push",
                "main",
                "s1",
                "success",
                &t("10:05"),
                &t("10:20"),
                vec![],
            ),
            hrun(
                "2",
                "Docs",
                "push",
                "main",
                "s1",
                "success",
                &t("10:06"),
                &t("10:09"),
                vec![],
            ),
            hrun(
                "3",
                "CI",
                "pull_request",
                "fix",
                "s2",
                "success",
                &t("11:30"),
                &t("11:50"),
                vec![],
            ),
            hrun(
                "4",
                "Nightly",
                "schedule",
                "main",
                "s3",
                "success",
                &t("11:40"),
                &t("12:30"),
                vec![],
            ),
        ];
        let touches = vec![
            touch(&t("12:00"), "report"),
            touch(&t("12:05"), "log_fetch"),
            touch(&t("16:00"), "report"),
        ];
        let raw = complete(runs, touches, vec![]);
        let run = derive(
            &sample_config(),
            &release(&[("candidate", &t("09:00"))], &t("15:00")),
            &board,
            &raw,
            &no_tree,
            &t("23:00"),
        );
        assert_eq!(
            run.outcomes.o1,
            Some(O1 {
                recorded: 3,
                pushes: 2,
                unrecorded: 1,
                total: 6
            })
        );
        assert_eq!(run.outcomes.o3, Some(1));
    }

    /// FTR-127 R-1 (O2, O6): a loop opens at a pipeline job's first failure and closes at the
    /// next success of that job; it counts the touches and the override moves inside it.
    #[test]
    fn a_loop_runs_from_a_checks_first_red_to_its_next_green_and_counts_its_touches_and_overrides()
    {
        let w = "test (windows-2025)";
        let runs = vec![
            hrun(
                "1",
                "CI",
                "push",
                "main",
                "s1",
                "failure",
                &t("10:00"),
                &t("10:20"),
                vec![job(w, "failure", &t("10:01"), &t("10:20"))],
            ),
            hrun(
                "2",
                "CI",
                "push",
                "main",
                "s2",
                "failure",
                &t("11:00"),
                &t("11:20"),
                vec![job(w, "failure", &t("11:01"), &t("11:20"))],
            ),
            hrun(
                "3",
                "CI",
                "push",
                "main",
                "s3",
                "failure",
                &t("12:00"),
                &t("12:50"),
                vec![
                    job(w, "success", &t("12:01"), &t("12:40")),
                    job("lint", "failure", &t("12:01"), &t("12:50")),
                ],
            ),
            // Another workflow's failures open no loop.
            hrun(
                "4",
                "Docs",
                "workflow_dispatch",
                "main",
                "s3",
                "failure",
                &t("12:00"),
                &t("12:05"),
                vec![job(w, "failure", &t("12:01"), &t("12:05"))],
            ),
        ];
        let board = BoardEvents {
            person: vec![person(&t("12:10"), "monitor")],
            overrides: vec![
                OverrideMove {
                    at: t("11:30"),
                    code: "DEF-1".into(),
                    from: "Build".into(),
                    to: "Review".into(),
                },
                OverrideMove {
                    at: t("13:00"),
                    code: "DEF-1".into(),
                    from: "Review".into(),
                    to: "Done".into(),
                },
            ],
        };
        let raw = complete(runs, vec![touch(&t("10:30"), "report")], vec![]);
        let run = derive(
            &sample_config(),
            &release(&[("candidate", &t("09:00"))], &t("14:00")),
            &board,
            &raw,
            &no_tree,
            &t("23:00"),
        );
        assert_eq!(run.loops.len(), 2, "{:?}", run.loops);
        let first = &run.loops[0];
        assert_eq!(first.check, w);
        assert_eq!(
            (first.opened_at.as_str(), first.closed_at.as_str()),
            (t("10:20").as_str(), t("12:40").as_str())
        );
        assert_eq!(first.length_s, Some(8400));
        // The report, the pushes of runs 2 and 3 and the commit at 12:10; the override at 11:30.
        assert_eq!((first.touches, first.overrides), (4, 1));
        let open = &run.loops[1];
        assert_eq!((open.check.as_str(), open.length_s), ("lint", None));
        assert_eq!(
            run.outcomes.o2,
            Some(O2 {
                touches: 4,
                overrides: 1
            })
        );
        assert_eq!(
            run.outcomes.o6,
            Some(O6 {
                longest_s: Some(8400),
                loops: 2,
                open: 1
            })
        );
    }

    /// FTR-127 R-1 (O5): intent to tag split into machine time (the union of hosted runs and
    /// local gates), waiting for a person, and the rest.
    #[test]
    fn intent_to_tag_splits_machine_time_waiting_and_the_rest() {
        let runs = vec![hrun(
            "1",
            "CI",
            "push",
            "main",
            "s1",
            "success",
            &t("10:30"),
            &t("11:00"),
            vec![],
        )];
        let gates = vec![
            gate(&t("12:00"), 1800.0, 10.0, 2.0),
            gate(&t("11:50"), 600.0, 1.0, 1.0),
        ];
        let board = BoardEvents {
            person: vec![person(&t("13:00"), "monitor")],
            overrides: vec![],
        };
        let raw = complete(runs, vec![touch(&t("11:10"), "report")], gates);
        let run = derive(
            &sample_config(),
            &release(&[("candidate", &t("10:00"))], &t("14:00")),
            &board,
            &raw,
            &no_tree,
            &t("23:00"),
        );
        // The push at 10:30 is inside the run; the report waits from 11:00 and the commit from
        // 12:00.
        assert_eq!(
            run.outcomes.o5,
            Some(O5 {
                total_s: 14400,
                machine_s: 3600,
                waiting_s: 600 + 3600,
                other_s: 14400 - 3600 - 4200,
            })
        );
    }

    /// FTR-127 R-1 (O7): each hosted job's minutes are rounded up, added by OS class and priced
    /// at that class's rate; local CPU minutes are the gates' user plus system time.
    #[test]
    fn hosted_minutes_are_rounded_up_per_job_and_priced_by_os_class() {
        let runs = vec![hrun(
            "1",
            "CI",
            "push",
            "main",
            "s1",
            "success",
            &t("10:00"),
            &t("10:30"),
            vec![
                job(
                    "test (ubuntu-24.04)",
                    "success",
                    "2026-12-01T10:00:00Z",
                    "2026-12-01T10:01:01Z",
                ),
                job(
                    "test (windows-2025)",
                    "success",
                    "2026-12-01T10:00:00Z",
                    "2026-12-01T10:01:00Z",
                ),
                job(
                    "test (macos-15)",
                    "failure",
                    "2026-12-01T10:00:00Z",
                    "2026-12-01T10:01:59Z",
                ),
                job(
                    "binary (aarch64-apple-darwin)",
                    "success",
                    "2026-12-01T10:00:00Z",
                    "2026-12-01T10:00:01Z",
                ),
                job(
                    "skipped",
                    "skipped",
                    "0001-01-01T00:00:00Z",
                    "0001-01-01T00:00:00Z",
                ),
            ],
        )];
        let gates = vec![
            gate(&t("11:00"), 900.0, 600.5, 59.5),
            gate(&t("20:00"), 900.0, 6000.0, 0.0),
        ];
        let raw = complete(runs, vec![], gates);
        let run = derive(
            &sample_config(),
            &release(&[("candidate", &t("09:00"))], &t("14:00")),
            &BoardEvents::default(),
            &raw,
            &no_tree,
            &t("23:00"),
        );
        let o7 = run.outcomes.o7.unwrap();
        assert_eq!(o7.minutes, 6);
        assert_eq!(
            o7.minutes_by_os,
            BTreeMap::from([
                ("linux".to_string(), 2),
                ("macos".to_string(), 3),
                ("windows".to_string(), 1)
            ])
        );
        assert_eq!(o7.cost_usd, Some(0.27));
        assert_eq!(o7.local_cpu_minutes, Some(11.0));
    }

    /// FTR-127 R-1 (O8): successful build steps are counted per (unit, target, profile); the
    /// tag's build minutes and the pipeline's minutes on a tree it had already verified are
    /// waste.
    #[test]
    fn builds_are_counted_per_unit_target_and_profile_and_reruns_of_a_verified_tree_are_waste() {
        let linux = "binary (x86_64-unknown-linux-gnu)";
        let build = |c: &str| step("Build CLI", c, &t("10:00"), "2026-12-01T10:01:30Z");
        let mut j1 = job(linux, "success", &t("10:00"), &t("10:05"));
        j1.steps = vec![
            build("success"),
            step("Test", "success", &t("10:02"), &t("10:04")),
        ];
        let mut j2 = job(
            "binary (x86_64-pc-windows-msvc)",
            "success",
            &t("10:00"),
            &t("10:05"),
        );
        j2.steps = vec![build("success"), build("failure")];
        let mut j3 = job(linux, "success", &t("11:00"), &t("11:03"));
        j3.steps = vec![step("Build CLI", "success", &t("11:00"), &t("11:02"))];
        let mut j4 = job(linux, "success", &t("12:00"), &t("12:03"));
        j4.steps = vec![step(
            "Build CLI",
            "success",
            &t("12:00"),
            "2026-12-01T12:01:30Z",
        )];
        let runs = vec![
            hrun(
                "1",
                "CI",
                "push",
                "main",
                "sha1",
                "success",
                &t("10:00"),
                &t("10:05"),
                vec![j1, j2],
            ),
            hrun(
                "2",
                "CI",
                "push",
                "main",
                "sha2",
                "success",
                &t("11:00"),
                &t("11:03"),
                vec![j3],
            ),
            hrun(
                "3",
                "Release",
                "push",
                "v0.9.0",
                "sha3",
                "success",
                &t("12:00"),
                &t("12:03"),
                vec![j4],
            ),
        ];
        let raw = complete(runs, vec![], vec![]);
        let tree = |sha: &str| match sha {
            "sha1" | "sha2" => Some("T1".to_string()),
            "sha3" => Some("T3".to_string()),
            _ => None,
        };
        let run = derive(
            &sample_config(),
            &release(&[("candidate", &t("09:00"))], &t("14:00")),
            &BoardEvents::default(),
            &raw,
            &tree,
            &t("23:00"),
        );
        let count = |unit: &str, target: &str, profile: &str| {
            run.builds
                .iter()
                .find(|b| b.unit == unit && b.target == target && b.profile == profile)
                .map(|b| b.count)
        };
        assert_eq!(count("cli", "x86_64-unknown-linux-gnu", "release"), Some(3));
        assert_eq!(count("cli", "x86_64-pc-windows-msvc", "release"), Some(1));
        assert_eq!(count("tests", "x86_64-unknown-linux-gnu", "dev"), Some(1));
        assert_eq!(run.builds.len(), 3);
        assert_eq!(
            run.outcomes.o8,
            Some(O8 {
                per_key_max: 3,
                tag_build_minutes: 2,
                rerun_minutes: 3
            })
        );
    }

    /// FTR-127 R-1 (O9): each test a hosted job failed is an escape, with the job's OS class and
    /// the tier of the run that caught it; those caught on main reached main.
    #[test]
    fn an_escape_names_its_test_os_and_the_tier_that_caught_it() {
        let w = "test (windows-2025)";
        let runs = vec![
            hrun(
                "201",
                "CI",
                "push",
                "main",
                "s1",
                "failure",
                &t("10:00"),
                &t("10:30"),
                vec![
                    job(w, "failure", &t("10:01"), &t("10:20")),
                    job("test (ubuntu-24.04)", "success", &t("10:01"), &t("10:20")),
                ],
            ),
            hrun(
                "202",
                "CI",
                "pull_request",
                "fix",
                "s2",
                "failure",
                &t("11:00"),
                &t("11:30"),
                vec![job("test (macos-15)", "failure", &t("11:01"), &t("11:20"))],
            ),
        ];
        let mut raw = complete(runs, vec![], vec![]);
        raw.failed_logs.insert(
            "201".into(),
            format!(
                "{w}\tRun tests\t2026-12-01T10:10:00.0000000Z        PASS [   0.010s] (1/2) kanbanr-core paths::tests::b\n\
                 {w}\tRun tests\t2026-12-01T10:10:01.0000000Z        FAIL [   0.010s] (2/2) kanbanr-core paths::tests::a\n"
            ),
        );
        raw.failed_logs.insert(
            "202".into(),
            "        FAIL [   0.200s] (1/1) kanbanr-cli::local_mode capture_x\n".into(),
        );
        let run = derive(
            &sample_config(),
            &release(&[("candidate", &t("09:00"))], &t("14:00")),
            &BoardEvents::default(),
            &raw,
            &no_tree,
            &t("23:00"),
        );
        assert_eq!(
            run.escapes,
            vec![
                Escape {
                    test: "local_mode::capture_x".into(),
                    os: "macos".into(),
                    tier: "pull-request".into(),
                    run: "202".into()
                },
                Escape {
                    test: "paths::tests::a".into(),
                    os: "windows".into(),
                    tier: "main".into(),
                    run: "201".into()
                },
            ]
        );
        assert_eq!(run.outcomes.o9.unwrap().reach_main, 1);
        let check = |name: &str| run.checks.iter().find(|c| c.check == name).cloned();
        assert_eq!(
            check(&format!("CI: {w}")),
            Some(CheckCount {
                check: format!("CI: {w}"),
                runs: 1,
                caught: 1
            })
        );
    }

    /// FTR-127 R-1 (O9): a shipped target counts as tested only when a test job for that same
    /// target passed in the tag's run or the run that verified the tagged tree.
    #[test]
    fn a_shipped_target_counts_as_tested_only_with_a_test_job_on_its_own_system() {
        let runs = vec![
            hrun(
                "1",
                "Release",
                "push",
                "v0.9.0",
                "tagsha",
                "failure",
                &t("12:00"),
                &t("12:30"),
                vec![
                    job(
                        "binary (x86_64-unknown-linux-gnu)",
                        "success",
                        &t("12:00"),
                        &t("12:10"),
                    ),
                    job(
                        "binary (aarch64-apple-darwin)",
                        "success",
                        &t("12:00"),
                        &t("12:10"),
                    ),
                    job(
                        "release-legs (x86_64-unknown-linux-gnu)",
                        "success",
                        &t("12:10"),
                        &t("12:20"),
                    ),
                    job(
                        "release-legs (aarch64-apple-darwin)",
                        "failure",
                        &t("12:10"),
                        &t("12:20"),
                    ),
                ],
            ),
            hrun(
                "2",
                "CI",
                "push",
                "main",
                "cisha",
                "success",
                &t("11:00"),
                &t("11:30"),
                vec![
                    job(
                        "binary (x86_64-pc-windows-msvc)",
                        "success",
                        &t("11:00"),
                        &t("11:10"),
                    ),
                    job(
                        "release-legs (x86_64-pc-windows-msvc)",
                        "success",
                        &t("11:10"),
                        &t("11:20"),
                    ),
                ],
            ),
            // A run on another tree proves nothing about the tagged one.
            hrun(
                "3",
                "CI",
                "push",
                "main",
                "other",
                "success",
                &t("10:00"),
                &t("10:30"),
                vec![job(
                    "release-legs (aarch64-apple-darwin)",
                    "success",
                    &t("10:10"),
                    &t("10:20"),
                )],
            ),
        ];
        let mut raw = complete(runs, vec![], vec![]);
        raw.failed_logs.insert("1".into(), String::new());
        let mut rel = release(&[("candidate", &t("09:00"))], &t("12:00"));
        rel.tag_commit = "tagsha".into();
        let tree = |sha: &str| match sha {
            "tagsha" | "cisha" => Some("T".to_string()),
            _ => Some(format!("tree-of-{sha}")),
        };
        let run = derive(
            &sample_config(),
            &rel,
            &BoardEvents::default(),
            &raw,
            &tree,
            &t("23:00"),
        );
        let o9 = run.outcomes.o9.unwrap();
        assert_eq!(
            o9.shipped,
            vec![
                "aarch64-apple-darwin",
                "x86_64-pc-windows-msvc",
                "x86_64-unknown-linux-gnu"
            ]
        );
        assert_eq!(
            o9.tested,
            vec!["x86_64-pc-windows-msvc", "x86_64-unknown-linux-gnu"]
        );
    }

    /// FTR-127 R-5: the rows run O2 first (touches per CI failure), then O1, O3 to O9; an absent outcome is "not derived" whatever its target;
    /// O2 and O6 with no closed fix loop have nothing to measure; targets and values carry the unit
    /// the Design gives them.
    #[test]
    fn outcome_rows_order_states_and_units() {
        let outcomes = Outcomes {
            o1: Some(O1 {
                recorded: 2,
                pushes: 1,
                unrecorded: 0,
                total: 3,
            }),
            o2: Some(O2::default()),
            o3: Some(1),
            o6: Some(O6 {
                longest_s: None,
                loops: 0,
                open: 0,
            }),
            o7: Some(O7 {
                minutes: 200,
                ..O7::default()
            }),
            ..Outcomes::default()
        };
        let targets = BTreeMap::from([
            ("o1".to_string(), 8.0),
            ("o3".to_string(), 0.0),
            ("o5_hours".to_string(), 12.0),
            ("o6_minutes".to_string(), 90.0),
            ("o7_minutes".to_string(), 170.0),
        ]);
        let rows = outcome_rows(&outcomes, &targets, None);
        let at = |k: &str| rows.iter().find(|r| r.key == k).unwrap();
        assert_eq!(
            rows.iter().map(|r| r.key.as_str()).collect::<Vec<_>>(),
            ["O2", "O1", "O3", "O4", "O5", "O6", "O7", "O8", "O9"]
        );
        assert_eq!(at("O1").state, WITHIN_TARGET);
        assert_eq!(at("O3").state, OVER_TARGET);
        assert_eq!(
            (
                at("O5").value.as_str(),
                at("O5").state.as_str(),
                at("O5").target.as_str()
            ),
            (NOT_DERIVED, NOT_DERIVED, "12 h")
        );
        assert_eq!(
            (at("O6").state.as_str(), at("O6").target.as_str()),
            (NOTHING_TO_MEASURE, "90 min")
        );
        assert_eq!(at("O2").state, NOTHING_TO_MEASURE);
        assert_eq!(
            (
                at("O7").value.as_str(),
                at("O7").target.as_str(),
                at("O7").state.as_str()
            ),
            ("200 min", "170 min", OVER_TARGET)
        );
        assert_eq!(
            (at("O8").state.as_str(), at("O8").target.as_str()),
            (NOT_DERIVED, "")
        );
        let closed = Outcomes {
            o6: Some(O6 {
                longest_s: Some(3000),
                loops: 1,
                open: 0,
            }),
            o2: Some(O2 {
                touches: 2,
                overrides: 0,
            }),
            ..Outcomes::default()
        };
        let rows = outcome_rows(&closed, &targets, Some(&outcomes));
        let at = |k: &str| rows.iter().find(|r| r.key == k).unwrap();
        assert_eq!(
            (at("O6").value.as_str(), at("O6").state.as_str()),
            ("50 min", WITHIN_TARGET)
        );
        assert_eq!(
            (at("O2").state.as_str(), at("O1").previous.as_str()),
            (NO_TARGET, "3 (2 recorded, 1 pushes, 0 unrecorded)")
        );
        assert_eq!(at("O5").previous, NOT_DERIVED);
    }

    /// FTR-127 R-3: an outcome whose input is missing is absent, and a note names the input;
    /// nothing is estimated.
    #[test]
    fn an_outcome_with_a_missing_input_is_absent_with_a_note() {
        let runs = vec![hrun(
            "9",
            "CI",
            "push",
            "main",
            "s",
            "failure",
            &t("10:00"),
            &t("10:10"),
            vec![job(
                "test (ubuntu-24.04)",
                "failure",
                &t("10:00"),
                &t("10:10"),
            )],
        )];
        let raw = RawFolder {
            records: vec![RecordDigest {
                kind: "hosted_run".into(),
                id: "9".into(),
                sha256: "0".repeat(64),
            }],
            hosted: runs,
            ..RawFolder::default()
        };
        let rel = release(&[("candidate", &t("09:00"))], &t("14:00"));
        let run = derive(
            &sample_config(),
            &rel,
            &BoardEvents::default(),
            &raw,
            &no_tree,
            &t("23:00"),
        );
        let o = &run.outcomes;
        assert!(o.o1.is_none() && o.o2.is_none() && o.o3.is_none() && o.o5.is_none());
        assert!(o.o9.is_none());
        assert_eq!(o.o4, Some(1));
        assert!(o.o6.is_some() && o.o8.is_some());
        let o7 = o.o7.as_ref().unwrap();
        assert_eq!(
            (o7.minutes, o7.cost_usd, o7.local_cpu_minutes),
            (10, None, None)
        );
        let has = |s: &str| run.notes.iter().any(|n| n.contains(s));
        assert!(
            has("O3: no session touches (session/touches.jsonl)"),
            "{:?}",
            run.notes
        );
        assert!(has("O5: no session touches"), "{:?}", run.notes);
        assert!(
            has("O7: no prices (prices.yaml), so no cost"),
            "{:?}",
            run.notes
        );
        assert!(has("O7: no local gate times"), "{:?}", run.notes);
        assert!(
            has("O9: no failed log (hosted/failed-logs) for run 9"),
            "{:?}",
            run.notes
        );
        // An empty folder: nothing derived, each outcome noted.
        let empty = derive(
            &sample_config(),
            &rel,
            &BoardEvents::default(),
            &RawFolder::default(),
            &no_tree,
            &t("23:00"),
        );
        assert_eq!(empty.outcomes, Outcomes::default());
        for o in ["O1", "O2", "O3", "O4", "O5", "O6", "O7", "O8", "O9"] {
            assert!(
                empty
                    .notes
                    .iter()
                    .any(|n| n.starts_with(&format!("{o}: no "))),
                "{o}: {:?}",
                empty.notes
            );
        }
    }

    /// FTR-127 R-4: a check that ran in each of the last five measured releases and caught
    /// nothing in any of them is listed for review.
    #[test]
    fn a_check_that_caught_nothing_in_five_releases_is_listed() {
        let (store, dir) = scratch("quiet");
        let versions = ["v1", "v2", "v3", "v4", "v5", "v6"];
        let releases: Vec<crate::releases::Release> = versions
            .iter()
            .map(|v| crate::releases::Release {
                version: v.to_string(),
                ..Default::default()
            })
            .collect();
        std::fs::write(
            store.project_dir("demo").join("releases.yaml"),
            crate::yaml::to_string(&releases).unwrap(),
        )
        .unwrap();
        let check = |name: &str, caught: u64| CheckCount {
            check: name.into(),
            runs: 2,
            caught,
        };
        for (i, v) in versions.iter().enumerate().skip(1) {
            let mut checks = vec![
                check("CI: fmt", 0),
                check("CI: test", u64::from(*v == "v3")),
            ];
            if *v != "v4" {
                checks.push(check("gate: clippy", 0));
            }
            let mut run = run_at(v, &format!("2026-12-0{i}T10:00:00Z"), i as u64);
            run.checks = checks;
            write(&store, "demo", &run).unwrap();
        }
        assert_eq!(quiet_checks(&store, "demo", "v6").unwrap(), vec!["CI: fmt"]);
        // Only four measured releases up to v5.
        assert!(quiet_checks(&store, "demo", "v5").unwrap().is_empty());
        let shown = view(&store, "demo", "v6").unwrap();
        assert_eq!(shown.quiet_checks, vec!["CI: fmt"]);
        assert_eq!(shown.previous.unwrap().version, "v5");
        let _ = std::fs::remove_dir_all(dir);
    }
}
