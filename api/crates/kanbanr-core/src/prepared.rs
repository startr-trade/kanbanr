//! Prepared records (FTR-034): the evidence for a decision, written by Claude with the CLI and
//! confirmed by the person with one click.
//!
//! A prepared record is evidence, never a decision: it changes no gate, no readiness and no
//! verdict record. Only a confirmation makes the decision, and it makes it through the verdict's
//! own route, with every check that route makes. Each record is a file of its own,
//! `prepared/<id>.yaml` in the project folder, written once; the person's answer is a second file,
//! `prepared/<id>.resolved.yaml`, written once. Neither is ever rewritten, and reading never
//! writes (ADR-0005): the state of a record is derived when it is listed.

use crate::error::{CoreError, Result};
use crate::models::Extra;
use crate::store::Store;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::path::PathBuf;

/// The longest label a source may have, in characters.
pub const MAX_LABEL: usize = 200;
/// The most sources one record may name.
pub const MAX_SOURCES: usize = 20;
/// The longest text field, in characters.
pub const MAX_TEXT: usize = 4000;

/// Evidence for one decision, prepared for the person to confirm.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Prepared {
    /// `<YYYYMMDDTHHMMSSZ>-<kind>`, with `-2`, `-3` … when taken.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub id: String,
    /// `signoff`, `promotion`, `gate-result`, `ratification`, … A string, so a kind a newer
    /// kanbanr adds is listed by an older one rather than failing to parse.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub kind: String,
    /// What the decision is about; keys per kind.
    #[serde(default)]
    pub subject: Subject,
    /// What the verdict will carry; keys per kind.
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub fields: Map<String, Value>,
    /// Where the evidence came from: at least one.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sources: Vec<Source>,
    /// `Claude` when prepared in the conversation; else the preparer's name.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub by: String,
    /// Stamped by the front end, never the request (DEF-028).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub origin: String,
    /// RFC 3339, UTC.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub at: String,
    /// What it was prepared against: the definition's revision, the release tip or the commit.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub rev: String,
    /// The batch it belongs to (FTR-037): a walkthrough run prepares its checks as one batch, named
    /// for the run, which the Review page confirms or rejects with one click. None for a record
    /// prepared alone; an older kanbanr keeps the key through `extra`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub batch: Option<String>,
    /// Keys this version does not know, kept and written back unchanged (FEAT-151).
    #[serde(flatten, default, skip_serializing_if = "Extra::is_empty")]
    #[cfg_attr(feature = "schema", schemars(with = "crate::models::ExtraSchema"))]
    pub extra: Extra,
}

/// What a decision is about. Which keys a kind needs is in [`KINDS`].
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(
    feature = "schema",
    derive(schemars::JsonSchema),
    schemars(rename = "PreparedSubject")
)]
pub struct Subject {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub item: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub signoff: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub requirement: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub test: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub release: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub stage: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub gate: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub commit: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub target: String,
    /// Keys this version does not know, kept and written back unchanged (FEAT-151).
    #[serde(flatten, default, skip_serializing_if = "Extra::is_empty")]
    #[cfg_attr(feature = "schema", schemars(with = "crate::models::ExtraSchema"))]
    pub extra: Extra,
}

impl Subject {
    /// The value of a known key; "" for an unknown or empty one.
    pub fn get(&self, key: &str) -> &str {
        match key {
            "item" => &self.item,
            "signoff" => &self.signoff,
            "requirement" => &self.requirement,
            "test" => &self.test,
            "release" => &self.release,
            "stage" => &self.stage,
            "gate" => &self.gate,
            "commit" => &self.commit,
            "target" => &self.target,
            _ => "",
        }
    }

    /// Set a known key; false for a key a subject does not have.
    pub fn set(&mut self, key: &str, value: String) -> bool {
        let slot = match key {
            "item" => &mut self.item,
            "signoff" => &mut self.signoff,
            "requirement" => &mut self.requirement,
            "test" => &mut self.test,
            "release" => &mut self.release,
            "stage" => &mut self.stage,
            "gate" => &mut self.gate,
            "commit" => &mut self.commit,
            "target" => &mut self.target,
            _ => return false,
        };
        *slot = value;
        true
    }
}

/// Where a piece of evidence came from: a link or a board reference.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(
    feature = "schema",
    derive(schemars::JsonSchema),
    schemars(rename = "PreparedSource")
)]
pub struct Source {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub label: String,
    /// Empty, `http(s)://…` with no user info, `doc:<path>`, `item:<CODE>` or `commit:<sha>`.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub url: String,
    /// Keys this version does not know, kept and written back unchanged (FEAT-151).
    #[serde(flatten, default, skip_serializing_if = "Extra::is_empty")]
    #[cfg_attr(feature = "schema", schemars(with = "crate::models::ExtraSchema"))]
    pub extra: Extra,
}

/// The person's answer to a prepared record.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Resolution {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub id: String,
    pub verdict: Answer,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub by: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub origin: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub at: String,
    /// Each field the person edited; empty when confirmed as prepared.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub changed: Vec<FieldChange>,
    /// A rejection's reason, optional.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub reason: String,
    /// The verdict route it made, `POST /projects/…`; empty on a rejection.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub made: String,
    /// Keys this version does not know, kept and written back unchanged (FEAT-151).
    #[serde(flatten, default, skip_serializing_if = "Extra::is_empty")]
    #[cfg_attr(feature = "schema", schemars(with = "crate::models::ExtraSchema"))]
    pub extra: Extra,
}

/// What the person answered.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum Answer {
    Confirmed,
    Rejected,
}

/// One field the person changed before confirming: both values are kept.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct FieldChange {
    pub field: String,
    pub prepared: Value,
    pub confirmed: Value,
    /// Keys this version does not know, kept and written back unchanged (FEAT-151).
    #[serde(flatten, default, skip_serializing_if = "Extra::is_empty")]
    #[cfg_attr(feature = "schema", schemars(with = "crate::models::ExtraSchema"))]
    pub extra: Extra,
}

/// Where a prepared record stands, derived when it is listed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(
    feature = "schema",
    derive(schemars::JsonSchema),
    schemars(rename = "PreparedState")
)]
#[serde(rename_all = "snake_case")]
pub enum State {
    /// Waiting for the person.
    Open,
    Confirmed,
    Rejected,
    /// A newer record for the same decision replaces it.
    Superseded,
    /// The decision no longer waits, or moved on since it was prepared.
    Stale,
    /// A kind this version of kanbanr does not know.
    UnknownKind,
}

// ---- kinds ---------------------------------------------------------------------------------

/// What a field holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FieldType {
    Text,
    Bool,
    /// A test state: `planned`, `red` or `green`.
    State,
}

/// One field a kind carries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FieldSpec {
    pub name: &'static str,
    pub ty: FieldType,
    pub required: bool,
    /// The person may change it before confirming.
    pub editable: bool,
}

/// What a record's `rev` is taken from when it is prepared.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RevOf {
    /// The item's `definition.content_rev()`.
    Definition,
    /// The release branch's tip, read with the repository; empty without one.
    ReleaseTip,
    /// The subject's commit.
    Commit,
    /// The commit the person checked, a field of the record (a manual test's result).
    CheckedRev,
    /// The system baseline's pins now (`systembaseline::pins_rev`), read without a code
    /// repository so the monitor and the terminal agree (FTR-006).
    SystemBaselinePins,
    /// The bulk recode plan's rev now (`aliases::recode_plan`), the hash of the renames it names
    /// (FTR-056).
    Recode,
}

/// A kind of prepared record: its subject's required keys, its fields and its `rev`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KindSpec {
    pub kind: &'static str,
    pub subject: &'static [&'static str],
    pub fields: &'static [FieldSpec],
    pub rev: RevOf,
}

const fn text(name: &'static str, required: bool) -> FieldSpec {
    FieldSpec {
        name,
        ty: FieldType::Text,
        required,
        editable: true,
    }
}

/// A field the caller sets once and the person never edits (a text check is never confirmed alone).
const fn fixed(name: &'static str, required: bool) -> FieldSpec {
    FieldSpec {
        name,
        ty: FieldType::Text,
        required,
        editable: false,
    }
}

/// Every kind this version knows.
pub const KINDS: &[KindSpec] = &[
    KindSpec {
        kind: "signoff",
        subject: &["item", "signoff"],
        fields: &[text("note", false), text("doc", false)],
        rev: RevOf::Definition,
    },
    KindSpec {
        kind: "promotion",
        subject: &["release", "stage"],
        fields: &[text("checked", true)],
        rev: RevOf::ReleaseTip,
    },
    KindSpec {
        kind: "gate-result",
        subject: &["gate", "commit"],
        fields: &[
            FieldSpec {
                name: "passed",
                ty: FieldType::Bool,
                required: true,
                editable: true,
            },
            text("url", false),
            text("note", false),
        ],
        rev: RevOf::Commit,
    },
    KindSpec {
        kind: "ratification",
        subject: &["item"],
        fields: &[text("reason", true)],
        rev: RevOf::Definition,
    },
    // Claude's check of one flagged text under an item's docs-folded sign-off (DEF-039). It is
    // settled by that sign-off, never confirmed alone; `covers` is set by kanbanr.
    KindSpec {
        kind: "text-check",
        subject: &["item", "target"],
        fields: &[
            fixed("outcome", true),
            fixed("why", false),
            fixed("correction", false),
        ],
        rev: RevOf::Commit,
    },
    KindSpec {
        kind: "manual-test",
        subject: &["item", "requirement", "test"],
        fields: &[
            FieldSpec {
                name: "state",
                ty: FieldType::State,
                required: true,
                editable: true,
            },
            text("note", false),
            FieldSpec {
                name: "checked_rev",
                ty: FieldType::Text,
                required: false,
                editable: false,
            },
            // The walkthrough check id (MT-6) the result came from, so the Review page can be
            // matched with the run log (DEF-089).
            fixed("check", false),
        ],
        rev: RevOf::CheckedRev,
    },
    // The person's acceptance of the system baseline (FTR-006): `target` is always
    // `system-baseline`, one record for the project's one baseline.
    KindSpec {
        kind: "system-baseline",
        subject: &["target"],
        fields: &[text("note", false)],
        rev: RevOf::SystemBaselinePins,
    },
    // The person's confirmation of a bulk recode of codes to their kinds' prefixes (FTR-056): the
    // project's one plan, so it names no subject. `plan` is the printed plan, set by kanbanr.
    KindSpec {
        kind: "recode",
        subject: &[],
        fields: &[fixed("plan", true)],
        rev: RevOf::Recode,
    },
];

/// The kind named `kind`, if this version knows it.
pub fn kind(kind: &str) -> Option<&'static KindSpec> {
    KINDS.iter().find(|k| k.kind == kind)
}

fn unsupported(msg: String) -> CoreError {
    CoreError::Unsupported(msg)
}

// ---- sources -------------------------------------------------------------------------------

fn is_board_ref(url: &str) -> bool {
    ["doc:", "item:", "commit:"]
        .iter()
        .any(|p| url.starts_with(p))
}

fn is_web(url: &str) -> bool {
    url.starts_with("http://") || url.starts_with("https://")
}

/// Is `url` one a source may hold? Returns why not.
pub fn check_url(url: &str) -> std::result::Result<(), String> {
    if url.is_empty() {
        return Ok(());
    }
    if is_web(url) {
        let rest = url.split_once("://").map(|(_, r)| r).unwrap_or("");
        let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
        if authority.is_empty() {
            return Err(format!("'{url}' names no host"));
        }
        if authority.contains('@') {
            return Err(format!(
                "'{url}' carries user info before its host: a source never stores a credential"
            ));
        }
        if url.chars().any(char::is_whitespace) {
            return Err(format!("'{url}' holds a space"));
        }
        return Ok(());
    }
    if let Some(path) = url.strip_prefix("doc:") {
        if path.trim().is_empty() || path.split('/').any(|s| s == "..") {
            return Err(format!("'{url}' does not name a board doc"));
        }
        return Ok(());
    }
    if let Some(code) = url.strip_prefix("item:") {
        let ok = !code.is_empty()
            && code
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
        return if ok {
            Ok(())
        } else {
            Err(format!("'{url}' does not name an item"))
        };
    }
    if let Some(sha) = url.strip_prefix("commit:") {
        let ok = (7..=40).contains(&sha.len()) && sha.chars().all(|c| c.is_ascii_hexdigit());
        return if ok {
            Ok(())
        } else {
            Err(format!(
                "'{url}' does not name a commit (7 to 40 hex digits)"
            ))
        };
    }
    Err(format!(
        "'{url}' is not a source: use an http(s) link, doc:<path>, item:<CODE> or commit:<sha>"
    ))
}

/// Is this source one a record may hold?
pub fn check_source(s: &Source) -> Result<()> {
    let n = s.label.trim().chars().count();
    if n == 0 || n > MAX_LABEL {
        return Err(unsupported(format!(
            "a source's label is 1 to {MAX_LABEL} characters: '{}'",
            s.label
        )));
    }
    check_url(&s.url).map_err(unsupported)
}

/// Read a source as the CLI takes it: `LABEL=URL`, a bare URL (labelled `link`, `commit`, or the
/// path or code of a board reference), or a bare label.
pub fn parse_source(s: &str) -> Result<Source> {
    let s = s.trim();
    let source = if is_web(s) || is_board_ref(s) {
        let label = if is_web(s) {
            "link".to_string()
        } else if s.starts_with("commit:") {
            "commit".to_string()
        } else {
            s.split_once(':').map(|(_, r)| r).unwrap_or(s).to_string()
        };
        Source {
            label,
            url: s.to_string(),
            ..Default::default()
        }
    } else if let Some((label, url)) = s.split_once('=')
        && !url.trim().is_empty()
    {
        Source {
            label: label.trim().to_string(),
            url: url.trim().to_string(),
            ..Default::default()
        }
    } else {
        Source {
            label: s.to_string(),
            ..Default::default()
        }
    };
    check_source(&source)?;
    Ok(source)
}

// ---- storage -------------------------------------------------------------------------------

/// The project folder that holds prepared evidence records.
pub const FOLDER: &str = "prepared";

fn dir(store: &Store, p: &str) -> PathBuf {
    store.project_dir(p).join(FOLDER)
}

const RESOLVED: &str = ".resolved.yaml";

/// Keep a prepared record as a new file. Its id is `<YYYYMMDDTHHMMSSZ>-<kind>` from `at` (or the
/// record's own id when it has one), with `-2`, `-3` … when taken. Written atomically; an existing
/// file is never replaced. Returns the path; the file's stem is the record's id.
pub fn write_record(store: &Store, p: &str, r: &Prepared) -> Result<PathBuf> {
    let folder = dir(store, p);
    std::fs::create_dir_all(&folder)?;
    let base = if r.id.is_empty() {
        let digits: String =
            r.at.chars()
                .filter(|c| c.is_ascii_digit())
                .take(14)
                .collect();
        if digits.len() != 14 {
            return Err(unsupported(format!("'{}' is not a time", r.at)));
        }
        format!("{}T{}Z-{}", &digits[..8], &digits[8..], r.kind)
    } else {
        r.id.clone()
    };
    let taken = |id: &str| {
        folder.join(format!("{id}.yaml")).exists()
            || folder.join(format!("{id}{RESOLVED}")).exists()
    };
    let mut id = base.clone();
    let mut n = 2;
    while taken(&id) {
        id = format!("{base}-{n}");
        n += 1;
    }
    let mut kept = r.clone();
    kept.id = id.clone();
    let path = folder.join(format!("{id}.yaml"));
    crate::atomic::write(&path, crate::yaml::to_string(&kept)?)?;
    Ok(path)
}

/// Every record with its answer, oldest first, and the names of the files that could not be read.
pub type Records = (Vec<(Prepared, Option<Resolution>)>, Vec<String>);

/// Every prepared record and its answer, oldest first. A file that cannot be read is skipped and
/// named in the second list.
pub fn read_all(store: &Store, p: &str) -> Result<Records> {
    let mut records: Vec<(PathBuf, Prepared)> = Vec::new();
    let mut answers: std::collections::BTreeMap<String, Resolution> = Default::default();
    let mut bad = Vec::new();
    let Ok(files) = std::fs::read_dir(dir(store, p)) else {
        return Ok((Vec::new(), bad));
    };
    for f in files.flatten() {
        let path = f.path();
        let name = f.file_name().to_string_lossy().to_string();
        if !name.ends_with(".yaml") {
            continue;
        }
        let text = std::fs::read_to_string(&path).ok();
        if let Some(id) = name.strip_suffix(RESOLVED) {
            match text.and_then(|s| crate::yaml::from_str::<Resolution>(&s).ok()) {
                Some(r) => {
                    answers.insert(id.to_string(), r);
                }
                None => bad.push(path.display().to_string()),
            }
            continue;
        }
        let id = name.trim_end_matches(".yaml").to_string();
        match text.and_then(|s| crate::yaml::from_str::<Prepared>(&s).ok()) {
            Some(mut r) => {
                // The file's name is the id: a record is found by it.
                r.id = id;
                records.push((path, r));
            }
            None => bad.push(path.display().to_string()),
        }
    }
    // Within one second, `<id>` before `<id>-2` before `<id>-10`.
    records.sort_by(|(_, a), (_, b)| {
        crate::cmp_instants(&a.at, &b.at)
            .then_with(|| a.id.len().cmp(&b.id.len()))
            .then_with(|| a.id.cmp(&b.id))
    });
    Ok((
        records
            .into_iter()
            .map(|(_, r)| {
                let answer = answers.remove(&r.id);
                (r, answer)
            })
            .collect(),
        bad,
    ))
}

/// Keep the person's answer to record `r.id`, once. Refused when the record does not exist or was
/// already answered.
pub fn resolve(store: &Store, p: &str, r: &Resolution) -> Result<()> {
    let folder = dir(store, p);
    if r.id.is_empty() || !folder.join(format!("{}.yaml", r.id)).exists() {
        return Err(unsupported(format!("there is no prepared record {}", r.id)));
    }
    let path = folder.join(format!("{}{RESOLVED}", r.id));
    if path.exists() {
        return Err(unsupported(format!("{} was already answered", r.id)));
    }
    crate::atomic::write(&path, crate::yaml::to_string(r)?)?;
    Ok(())
}

// ---- preparing -----------------------------------------------------------------------------

fn text_of(v: &Value) -> Option<&str> {
    v.as_str()
}

/// Is `v` a value field `f` may hold? Returns why not.
fn check_field(kind: &str, f: &FieldSpec, v: &Value) -> Result<()> {
    let ok = match f.ty {
        FieldType::Text => text_of(v).is_some_and(|t| t.chars().count() <= MAX_TEXT),
        FieldType::Bool => v.is_boolean(),
        FieldType::State => text_of(v).is_some_and(|t| {
            crate::models::TestState::parse(t).is_some()
                // A manual test's result may be a retirement too (DEF-113).
                || (kind == "manual-test" && t == crate::manual::RETIRED)
        }),
    };
    if ok {
        return Ok(());
    }
    let what = match f.ty {
        FieldType::Text => format!("text of at most {MAX_TEXT} characters"),
        FieldType::Bool => "true or false".to_string(),
        FieldType::State if kind == "manual-test" => {
            "passed (green), failed (red) or retired".to_string()
        }
        FieldType::State => "planned, red or green".to_string(),
    };
    Err(unsupported(format!(
        "a prepared {kind}'s '{}' is {what}",
        f.name
    )))
}

fn is_full_sha(s: &str) -> bool {
    s.len() == 40 && s.chars().all(|c| c.is_ascii_hexdigit())
}

/// Record the evidence for a decision, as `POST /projects/{p}/prepared` takes it:
/// `{kind, subject: {…}, fields: {…}, sources: [{label, url}], by?}`, with `origin` stamped by the
/// front end. The kind must be known, its subject's keys present, its fields known and typed, and
/// at least one source named (a gate result's `url` counts as one). The decision must be one that
/// waits: the item and its definition exist; the release exists, is not shipped and its next move
/// is a confirmation after the tag; the gate's name and the full commit are well formed; a
/// ratification has a bypass to reconcile. `by` is `Claude` when the origin is the conversation.
/// Nothing a gate reads changes.
pub fn prepare(
    store: &Store,
    p: &str,
    body: &Value,
    repo: Option<&std::path::Path>,
) -> Result<Prepared> {
    let kind_name = body
        .get("kind")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim()
        .to_string();
    let spec = kind(&kind_name).ok_or_else(|| {
        unsupported(format!(
            "'{kind_name}' is not a kind of prepared record: it is one of {}",
            KINDS.iter().map(|k| k.kind).collect::<Vec<_>>().join(", ")
        ))
    })?;
    // The subject: only the keys the kind has, trimmed.
    let mut subject = Subject::default();
    if let Some(given) = body.get("subject") {
        let Some(given) = given.as_object() else {
            return Err(unsupported(
                "a prepared record's subject is an object".into(),
            ));
        };
        for (k, v) in given {
            if !spec.subject.contains(&k.as_str()) {
                return Err(unsupported(format!(
                    "a prepared {kind_name} has no subject '{k}': it names {}",
                    spec.subject.join(", ")
                )));
            }
            let v = v.as_str().unwrap_or_default().trim().to_string();
            subject.set(k, v);
        }
    }
    // A promotion with no stage is the plan's next one.
    let project = store.load(p)?;
    let mut plan = None;
    if kind_name == "promotion" && !subject.release.is_empty() {
        let releases = crate::releases::load(store, p)?;
        let release = releases
            .iter()
            .find(|r| r.version == subject.release)
            .ok_or_else(|| unsupported(format!("there is no release {}", subject.release)))?;
        if release.state == crate::releases::ReleaseState::Shipped {
            return Err(unsupported(format!(
                "{} has shipped: there is no promotion left to prepare",
                release.version
            )));
        }
        let to = (!subject.stage.is_empty()).then_some(subject.stage.as_str());
        let worked = crate::releases::plan_promotion(
            store,
            p,
            &subject.release,
            to,
            "",
            repo,
            crate::releases::Fetch::No,
        )?;
        if subject.stage.is_empty() {
            subject.stage = worked.to.clone();
        }
        plan = Some(worked);
    }
    // The system baseline is the project's one: its target is fixed (FTR-006).
    if kind_name == "system-baseline" {
        if subject.target.is_empty() {
            subject.target = "system-baseline".into();
        } else if subject.target != "system-baseline" {
            return Err(unsupported(
                "a prepared system-baseline's target is system-baseline".into(),
            ));
        }
    }
    let missing: Vec<&str> = spec
        .subject
        .iter()
        .copied()
        .filter(|k| subject.get(k).is_empty())
        .collect();
    if !missing.is_empty() {
        return Err(unsupported(format!(
            "a prepared {kind_name} names its {}",
            missing.join(" and ")
        )));
    }
    // The fields: known, typed, the required ones present.
    let mut fields = Map::new();
    if let Some(given) = body.get("fields") {
        let Some(given) = given.as_object() else {
            return Err(unsupported(
                "a prepared record's fields are an object".into(),
            ));
        };
        for (k, v) in given {
            let f = spec.fields.iter().find(|f| f.name == k).ok_or_else(|| {
                unsupported(format!(
                    "a prepared {kind_name} has no field '{k}': it carries {}",
                    spec.fields
                        .iter()
                        .map(|f| f.name)
                        .collect::<Vec<_>>()
                        .join(", ")
                ))
            })?;
            let v = match v {
                Value::String(t) => Value::String(t.trim().to_string()),
                other => other.clone(),
            };
            check_field(&kind_name, f, &v)?;
            if v.as_str().is_some_and(str::is_empty) {
                continue;
            }
            fields.insert(k.clone(), v);
        }
    }
    // The plan is the board's own, never the caller's words: what the person reads is what the
    // rev names (FTR-056).
    let recode = (kind_name == "recode").then(|| crate::aliases::recode_plan(&project));
    if let Some(plan) = &recode {
        if plan.renames.is_empty() {
            return Err(unsupported(
                "every code already fits its kind's prefix: there is nothing to recode".into(),
            ));
        }
        fields.insert("plan".into(), Value::String(plan.text()));
    }
    for f in spec.fields.iter().filter(|f| f.required) {
        if !fields.contains_key(f.name) {
            return Err(unsupported(format!(
                "a prepared {kind_name} needs '{}'",
                f.name
            )));
        }
    }
    // The sources: at least one, each a link or a board reference.
    let mut sources: Vec<Source> = match body.get("sources") {
        None | Some(Value::Null) => Vec::new(),
        Some(v) => {
            serde_json::from_value(v.clone()).map_err(|e| unsupported(format!("sources: {e}")))?
        }
    };
    for s in &mut sources {
        s.label = s.label.trim().to_string();
        s.url = s.url.trim().to_string();
        check_source(s)?;
    }
    if kind_name == "gate-result"
        && let Some(url) = fields.get("url").and_then(Value::as_str)
    {
        if !is_web(url) {
            return Err(unsupported(format!(
                "the link to the run must start with http:// or https://: '{url}'"
            )));
        }
        check_url(url).map_err(unsupported)?;
        if !sources.iter().any(|s| s.url == url) {
            sources.push(Source {
                label: "the run".into(),
                url: url.to_string(),
                ..Default::default()
            });
        }
    }
    let mut checked_rev = String::new();
    if kind_name == "text-check" {
        checked_rev = prepare_text_check(
            store,
            p,
            &project,
            &subject,
            &mut fields,
            &mut sources,
            repo,
        )?;
    }
    if sources.is_empty() {
        return Err(unsupported(format!(
            "a prepared {kind_name} names at least one source: the run's link, the commit, the \
             doc or what the person said"
        )));
    }
    if sources.len() > MAX_SOURCES {
        return Err(unsupported(format!(
            "a prepared record names at most {MAX_SOURCES} sources"
        )));
    }
    // The decision must be one that waits, and the record is pinned to what it was prepared on.
    let definition = |code: &str| -> Result<crate::models::FeatureDefinition> {
        project.feature(code)?.definition.clone().ok_or_else(|| {
            unsupported(format!(
                "{code} has no definition: there is no decision to prepare"
            ))
        })
    };
    let rev = match kind_name.as_str() {
        "signoff" => definition(&subject.item)?.content_rev(),
        "ratification" => {
            let def = definition(&subject.item)?;
            // An open override Claude made on an agreed item is ratified too (DEF-043).
            if def.started_unapproved.trim().is_empty()
                || !crate::doctor::awaiting_ratification(project.feature(&subject.item)?)
            {
                return Err(unsupported(format!(
                    "{} has no unreconciled bypass: there is nothing to ratify",
                    subject.item
                )));
            }
            def.content_rev()
        }
        "gate-result" => {
            crate::gates::check_name(&subject.gate).map_err(unsupported)?;
            if !is_full_sha(&subject.commit) {
                return Err(unsupported(format!(
                    "'{}' is not a full commit: a gate result names the 40-digit hash",
                    subject.commit
                )));
            }
            subject.commit.clone()
        }
        "manual-test" => {
            let state = fields.get("state").and_then(Value::as_str).unwrap_or("");
            if !matches!(state, "green" | "red" | crate::manual::RETIRED) {
                return Err(unsupported(
                    "a manual test's result is passed (green), failed (red) or retired".into(),
                ));
            }
            if !crate::dispatch::is_manual_test(
                store,
                p,
                &subject.item,
                &subject.requirement,
                &subject.test,
            ) {
                return Err(unsupported(format!(
                    "{} {} has no manual test '{}': only a manual test's result is prepared \
                     this way",
                    subject.item, subject.requirement, subject.test
                )));
            }
            // A retirement keeps the person's reason and is of a check left on a shipped release
            // (DEF-113); it records no code revision and needs no build stage.
            if state == crate::manual::RETIRED {
                if fields
                    .get("note")
                    .and_then(Value::as_str)
                    .is_none_or(|n| n.trim().is_empty())
                {
                    return Err(unsupported(
                        "a retirement keeps its reason: pass --note".into(),
                    ));
                }
                let releases = crate::releases::load(store, p)?;
                let kept = crate::manual::results(store, p, None)?;
                crate::manual::retirable(
                    &project,
                    &releases,
                    &kept,
                    &subject.item,
                    &subject.requirement,
                    &subject.test,
                )?;
                String::new()
            } else {
                // Not before the item's build stage (DEF-076).
                crate::manual::refuse_before_build(
                    &project,
                    &subject.item,
                    &subject.requirement,
                    &subject.test,
                    if state == "green" {
                        crate::models::TestState::Green
                    } else {
                        crate::models::TestState::Red
                    },
                )?;
                let checked = match fields.get("checked_rev").and_then(Value::as_str) {
                    Some(r) => r.to_string(),
                    None => repo
                        .and_then(|r| crate::coderepo::rev_parse(r, "HEAD").ok())
                        .unwrap_or_default(),
                };
                if !checked.is_empty() {
                    fields.insert("checked_rev".into(), Value::String(checked.clone()));
                }
                checked
            }
        }
        "promotion" => {
            let plan = plan
                .as_ref()
                .expect("a promotion's plan is worked out above");
            if !plan.confirm {
                return Err(unsupported(format!(
                    "promoting {} to {} is not a confirmation after the tag: it has one button \
                     and nothing to fill in, so there is nothing to prepare",
                    subject.release, subject.stage
                )));
            }
            plan.release_tip.clone()
        }
        "text-check" => checked_rev,
        "system-baseline" => {
            let st = crate::systembaseline::state(store, &project, None)?;
            match st.kind {
                crate::systembaseline::StateKind::NotInitialised => {
                    return Err(unsupported(
                        "no system baseline: `kanbanr catalog baseline init` first".into(),
                    ));
                }
                crate::systembaseline::StateKind::Accepted => {
                    return Err(unsupported(
                        "the system baseline is accepted and no source changed since: there is \
                         nothing to prepare"
                            .into(),
                    ));
                }
                _ => {}
            }
            if !st.can_accept {
                return Err(unsupported(st.cannot_accept_why));
            }
            st.pins_rev
        }
        "recode" => recode
            .as_ref()
            .map(|plan| plan.rev.clone())
            .unwrap_or_default(),
        _ => String::new(),
    };
    let origin = crate::origin::from_body(body);
    let by = if origin == crate::origin::Origin::Conversation.as_str() {
        "Claude".to_string()
    } else {
        body.get("by")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .trim()
            .to_string()
    };
    if by.is_empty() {
        return Err(unsupported(
            "a prepared record names who prepared it: pass `by`".into(),
        ));
    }
    // The batch, when the record is one of several prepared together (FTR-037).
    let batch = body
        .get("batch")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|b| !b.is_empty())
        .map(str::to_string);
    if let Some(b) = &batch {
        if b.chars().count() > MAX_LABEL {
            return Err(unsupported(format!(
                "a batch name is at most {MAX_LABEL} characters"
            )));
        }
        if b.contains('/') || b.contains(char::is_whitespace) {
            return Err(unsupported(
                "a batch name has no slash or whitespace: it is part of a route".into(),
            ));
        }
    }
    let record = Prepared {
        id: String::new(),
        kind: kind_name,
        subject,
        fields,
        sources,
        by,
        origin,
        at: crate::now_rfc3339(),
        rev,
        batch,
        extra: Default::default(),
    };
    let path = write_record(store, p, &record)?;
    let id = path
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_default();
    Ok(Prepared { id, ..record })
}

/// The checks of a `text-check` (DEF-039): the repository is there, the target is one of the
/// item's flags, the outcome has what it needs. Sets `covers` and the default sources, and
/// returns the newest commit of the flag, the record's `rev`.
fn prepare_text_check(
    store: &Store,
    p: &str,
    project: &crate::store::Project,
    subject: &Subject,
    fields: &mut Map<String, Value>,
    sources: &mut Vec<Source>,
    repo: Option<&std::path::Path>,
) -> Result<String> {
    let repo = repo.ok_or_else(|| {
        unsupported(
            "settling a text needs the code repository: run it from the project folder".into(),
        )
    })?;
    project.feature(&subject.item)?;
    let flags = crate::docdrift::flags_for_item(store, p, &subject.item, repo)?;
    let flag = flags
        .iter()
        .find(|f| f.target.key() == subject.target)
        .ok_or_else(|| {
            unsupported(format!(
                "{} is not flagged for {}: there is nothing to settle",
                subject.target, subject.item
            ))
        })?;
    let text_of = |name: &str| field_text_of(fields, name).to_string();
    match text_of("outcome").as_str() {
        "confirmed" => {
            if text_of("why").is_empty() {
                return Err(unsupported(
                    "a text confirmed as still right needs 'why': what was compared".into(),
                ));
            }
        }
        "corrected" => {
            let code = text_of("correction");
            if code.is_empty() {
                return Err(unsupported(
                    "a text settled by a correction needs 'correction': the item that files it"
                        .into(),
                ));
            }
            if project.feature(&code).is_err() {
                return Err(unsupported(format!(
                    "the correction {code} is not an item on the board"
                )));
            }
        }
        other => {
            return Err(unsupported(format!(
                "a text check's outcome is 'confirmed' or 'corrected': '{other}'"
            )));
        }
    }
    let newest = flag
        .commits
        .iter()
        .reduce(|a, b| {
            if crate::cmp_instants(&b.at, &a.at) == std::cmp::Ordering::Greater {
                b
            } else {
                a
            }
        })
        .map(|c| c.sha.clone())
        .unwrap_or_default();
    fields.insert(
        "covers".into(),
        serde_json::json!({
            "text_changed_at": flag.target_changed_at,
            "text_hash": flag.target_hash,
            "commits": flag.commits.iter().map(|c| c.sha.clone()).collect::<Vec<_>>(),
            "edits": flag.edits.iter().map(|e| e.sha.clone()).collect::<Vec<_>>(),
        }),
    );
    let mut defaults = Vec::new();
    let place = match flag.target.kind {
        crate::docdrift::TargetKind::Item => format!("item:{}", flag.target.id),
        _ => format!("doc:{}", flag.target.path),
    };
    defaults.push(Source {
        label: flag.target.title.clone().chars().take(MAX_LABEL).collect(),
        url: place,
        ..Default::default()
    });
    if !newest.is_empty() {
        defaults.push(Source {
            label: format!("{} change", subject.item),
            url: format!("commit:{newest}"),
            ..Default::default()
        });
    }
    for d in defaults {
        if d.label.trim().is_empty() || sources.iter().any(|s| s.url == d.url) {
            continue;
        }
        sources.push(d);
    }
    Ok(newest)
}

fn field_text_of<'a>(fields: &'a Map<String, Value>, name: &str) -> &'a str {
    fields.get(name).and_then(Value::as_str).unwrap_or("")
}

/// Does the check `r` cover `flag` (pure)? The same text (DEF-102: its hash; a record made before
/// hashes, a text not changed since the time it saw), and every commit the flag names was seen
/// when it was checked, and every edit of the text since the flag opened. A new commit naming the
/// text again, or a later edit of the text, makes the flag need settling again. A task, test,
/// history or status write to the item that holds the text does not.
pub fn settles(r: &Prepared, flag: &crate::docdrift::Flag) -> bool {
    if r.kind != "text-check" || r.subject.target != flag.target.key() {
        return false;
    }
    let Some(covers) = r.fields.get("covers") else {
        return false;
    };
    let same_text = match covers.get("text_hash").and_then(Value::as_str) {
        Some(hash) if !hash.is_empty() => hash == flag.target_hash,
        // Made before text hashes: the time it saw was the newest of the item's YAML and spec, so
        // it is never earlier than the text's own last change unless the text changed after it.
        _ => covers
            .get("text_changed_at")
            .and_then(Value::as_str)
            .is_some_and(|seen| {
                crate::cmp_instants(seen, &flag.target_changed_at) != std::cmp::Ordering::Less
            }),
    };
    if !same_text {
        return false;
    }
    let seen: Vec<&str> = covers
        .get("commits")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    if !flag.commits.iter().all(|c| seen.contains(&c.sha.as_str())) {
        return false;
    }
    // The edits the check saw (DEF-050). A record made before this version has none, and so
    // covers a flag with no edits and no other.
    let saw: Vec<&str> = covers
        .get("edits")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    flag.edits.iter().all(|e| saw.contains(&e.sha.as_str()))
}

/// The sign-off's record of a settlement `r` that `settles` `flag`.
pub fn checked_of(r: &Prepared, flag: &crate::docdrift::Flag) -> crate::models::Checked {
    let field = |k: &str| field_text_of(&r.fields, k).to_string();
    crate::models::Checked {
        target: flag.target.key(),
        outcome: if field("outcome") == "corrected" {
            crate::models::Outcome::Corrected
        } else {
            crate::models::Outcome::Confirmed
        },
        correction: field("correction"),
        by: r.by.clone(),
        origin: r.origin.clone(),
        at: r.at.clone(),
        rev: r.rev.clone(),
        text_changed_at: flag.target_changed_at.clone(),
        why: field("why"),
        prepared: r.id.clone(),
        edits: flag.edits.iter().map(|e| e.sha.clone()).collect(),
        ..Default::default()
    }
}

/// The open `text-check` records of `item`, newest first. A newer open one for the same target
/// supersedes an older one; none is deleted, and the drift check is not run here.
pub fn settlements(store: &Store, p: &str, item: &str) -> Result<Vec<Prepared>> {
    let all = read_all(store, p)?;
    let board = store.load_meta(p)?;
    Ok(settlements_in(&all, &board, item))
}

/// [`settlements`] over records and a project already read, so a queue judges every item against
/// one read (DEF-106).
pub fn settlements_in(all: &Records, board: &crate::store::Project, item: &str) -> Vec<Prepared> {
    // FTR-056: a record made under an earlier code of the item is the item's.
    let item = crate::aliases::current(board, item).unwrap_or(item);
    let mut out: Vec<Prepared> = Vec::new();
    for (r, answer) in all.0.iter().rev() {
        let of = crate::aliases::current(board, &r.subject.item).unwrap_or(&r.subject.item);
        if r.kind != "text-check" || of != item || answer.is_some() {
            continue;
        }
        if out.iter().any(|n| n.subject.target == r.subject.target) {
            continue;
        }
        out.push(r.clone());
    }
    out
}

/// Where a record stands (pure): answered; a kind this version does not know; replaced by a newer
/// open record for the same decision; no longer waiting (`waiting` says why); or open. The second
/// value says why when it is not open or answered.
pub fn state_of(
    record: &Prepared,
    resolution: Option<&Resolution>,
    newer_open: bool,
    waiting: std::result::Result<(), String>,
) -> (State, String) {
    if let Some(r) = resolution {
        return match r.verdict {
            Answer::Confirmed => (State::Confirmed, String::new()),
            Answer::Rejected => (State::Rejected, String::new()),
        };
    }
    if kind(&record.kind).is_none() {
        return (
            State::UnknownKind,
            format!(
                "'{}' is a kind this version of kanbanr does not know",
                record.kind
            ),
        );
    }
    if newer_open {
        return (
            State::Superseded,
            "a newer prepared record for the same decision replaces it".into(),
        );
    }
    match waiting {
        Err(why) => (State::Stale, why),
        Ok(()) => (State::Open, String::new()),
    }
}

// ---- listing -------------------------------------------------------------------------------

/// A prepared record as the monitor lists it: the record, where it stands, the answer if any, and
/// what the person would type in their own terminal instead.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct PreparedView {
    #[serde(flatten)]
    pub record: Prepared,
    pub state: State,
    pub resolution: Option<Resolution>,
    /// Why it no longer waits, when stale, superseded or of an unknown kind.
    pub stale_why: String,
    /// The monitor page its decision is taken on: `review` or `releases`.
    pub page: String,
    /// The equivalent verdict command, for a person's own terminal.
    pub command: String,
    /// The release the record is about (DEF-095), derived: a promotion's own; for a gate result,
    /// the release its commit belongs to. Empty when none.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub release: String,
    /// The release stages that ask for a gate result's gate (DEF-095), derived. Empty when none
    /// does, so the person sees it under "Prepared, not required".
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub required_by: Vec<String>,
}

/// Which records [`list`] answers.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ListQuery {
    /// Every record, not only the open ones.
    pub all: bool,
    /// Only records about this item.
    pub item: Option<String>,
    /// Only records about this release.
    pub release: Option<String>,
}

/// The monitor page a kind's decision is taken on.
pub fn page_of(kind: &str) -> &'static str {
    match kind {
        "promotion" | "gate-result" => "releases",
        _ => "review",
    }
}

/// `s` as one shell word.
fn quote(s: &str) -> String {
    let plain = !s.is_empty()
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || "._/:@=+-,".contains(c));
    if plain {
        s.to_string()
    } else {
        format!("'{}'", s.replace('\'', "'\\''"))
    }
}

fn field_text<'a>(r: &'a Prepared, name: &str) -> &'a str {
    r.fields.get(name).and_then(Value::as_str).unwrap_or("")
}

/// The verdict command a person would run in their own terminal to take the decision `r`
/// prepares, with what it prepared. Empty for a kind with no command.
pub fn equivalent_command(r: &Prepared) -> String {
    let mut words: Vec<String> = vec!["kanbanr".into()];
    let flag = |words: &mut Vec<String>, name: &str, value: &str| {
        if !value.is_empty() {
            words.push(format!("--{name}"));
            words.push(quote(value));
        }
    };
    match r.kind.as_str() {
        "signoff" => {
            words.extend([
                "signoff".into(),
                quote(&r.subject.item),
                quote(&r.subject.signoff),
            ]);
            flag(&mut words, "note", field_text(r, "note"));
            flag(&mut words, "doc", field_text(r, "doc"));
            flag(&mut words, "rev", &r.rev);
        }
        "ratification" => {
            words.extend(["ratify".into(), quote(&r.subject.item)]);
            flag(&mut words, "reason", field_text(r, "reason"));
            flag(&mut words, "rev", &r.rev);
        }
        "gate-result" => {
            let passed = r
                .fields
                .get("passed")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            words.extend([
                "gate".into(),
                "record".into(),
                quote(&r.subject.gate),
                if passed { "--passed" } else { "--failed" }.into(),
            ]);
            flag(&mut words, "commit", &r.subject.commit);
            flag(&mut words, "url", field_text(r, "url"));
            flag(&mut words, "note", field_text(r, "note"));
        }
        // A retirement is the person's, on the Review page: no terminal command (DEF-113).
        "manual-test" if field_text(r, "state") == crate::manual::RETIRED => return String::new(),
        "manual-test" => {
            words.extend([
                "test".into(),
                quote(&r.subject.item),
                quote(&r.subject.requirement),
                quote(&r.subject.test),
                quote(field_text(r, "state")),
            ]);
            flag(&mut words, "rev", field_text(r, "checked_rev"));
            flag(&mut words, "note", field_text(r, "note"));
        }
        "promotion" => {
            words.extend([
                "release".into(),
                "promote".into(),
                quote(&r.subject.release),
                quote(&r.subject.stage),
            ]);
            flag(&mut words, "note", field_text(r, "checked"));
        }
        "system-baseline" => {
            words.extend(["catalog".into(), "baseline".into(), "accept".into()]);
            flag(&mut words, "note", field_text(r, "note"));
        }
        "recode" => {
            words.extend(["feature".into(), "recode".into(), "--apply".into()]);
            flag(&mut words, "rev", &r.rev);
        }
        _ => return String::new(),
    }
    words.join(" ")
}

/// Does the decision `r` prepares still wait, as prepared? `Err` says why not. `project` is the
/// project loaded once for the request, with its specs.
pub fn still_waiting(
    store: &Store,
    p: &str,
    project: &crate::store::Project,
    r: &Prepared,
    repo: Option<&std::path::Path>,
) -> std::result::Result<(), String> {
    let changed = "the definition changed after it was prepared";
    match r.kind.as_str() {
        "signoff" => {
            let item = project
                .feature(&r.subject.item)
                .map_err(|_| format!("{} no longer exists", r.subject.item))?;
            if let Some(s) = item.signoff_current(&r.subject.signoff) {
                return Err(format!(
                    "{} was signed off by {} on {}",
                    r.subject.signoff,
                    s.by,
                    s.at.chars().take(10).collect::<String>()
                ));
            }
            let now = item.definition.as_ref().map(|d| d.content_rev());
            if now.as_deref() != Some(r.rev.as_str()) {
                return Err(changed.into());
            }
            Ok(())
        }
        "ratification" => {
            let item = project
                .feature(&r.subject.item)
                .map_err(|_| format!("{} no longer exists", r.subject.item))?;
            let Some(def) = item.definition.as_ref() else {
                return Err(changed.into());
            };
            // The doctor's and the review queue's predicate, so an open override Claude made on
            // an agreed item can be ratified too (DEF-043).
            if def.started_unapproved.trim().is_empty()
                || !crate::doctor::awaiting_ratification(item)
            {
                return Err(format!("{} has no bypass left to ratify", r.subject.item));
            }
            if def.content_rev() != r.rev {
                return Err(changed.into());
            }
            Ok(())
        }
        "gate-result" => {
            let results = crate::gates::results(store, p, Some(&r.subject.gate))
                .map_err(|e| e.to_string())?;
            let since = results.iter().find(|g| {
                g.commit == r.subject.commit
                    && crate::cmp_instants(&g.at, &r.at) == std::cmp::Ordering::Greater
            });
            if let Some(g) = since {
                return Err(format!(
                    "{} {} was recorded for {} by {} since",
                    g.name,
                    if g.passed { "passed" } else { "failed" },
                    g.commit.chars().take(7).collect::<String>(),
                    g.by
                ));
            }
            // DEF-095: the release the commit belongs to was cut since, or its branch moved on.
            // Releases or git that cannot be read leave the record as it is.
            let releases = crate::releases::load(store, p).unwrap_or_default();
            let Some(release) = gate_release(&releases, repo, &r.subject.commit)
                .and_then(|v| releases.iter().find(|x| x.version == v))
            else {
                return Ok(());
            };
            if release.state == crate::releases::ReleaseState::Shipped {
                if crate::cmp_instants(&release.shipped_at, &r.at) == std::cmp::Ordering::Greater {
                    return Err(format!(
                        "{} was cut on {} after this was prepared",
                        release.version,
                        release.shipped_at.chars().take(10).collect::<String>()
                    ));
                }
                return Ok(());
            }
            if let Some(repo) = repo {
                let branch = branch_of(release);
                if let Ok(tip) = crate::coderepo::rev_parse(repo, &branch)
                    && tip != r.subject.commit
                    && release.tag_commit != r.subject.commit
                {
                    return Err(format!(
                        "{branch} has moved past {} since this was prepared",
                        r.subject.commit.chars().take(7).collect::<String>()
                    ));
                }
            }
            Ok(())
        }
        "manual-test" => {
            if !crate::manual::is_manual_test_in(
                project,
                &r.subject.item,
                &r.subject.requirement,
                &r.subject.test,
            ) {
                return Err(format!(
                    "'{}' is no longer a manual test of {} {}",
                    r.subject.test, r.subject.item, r.subject.requirement
                ));
            }
            let now = project
                .feature(&r.subject.item)
                .ok()
                .and_then(|f| f.definition.as_ref())
                .and_then(|d| {
                    d.requirements
                        .iter()
                        .find(|q| q.id == r.subject.requirement)
                })
                .and_then(|q| q.tests.iter().find(|t| t.name == r.subject.test))
                .map(|t| t.state);
            if field_text(r, "state") == crate::manual::RETIRED {
                let releases = crate::releases::load(store, p).map_err(|e| e.to_string())?;
                let kept = crate::manual::results(store, p, None).map_err(|e| e.to_string())?;
                return crate::manual::retirable(
                    project,
                    &releases,
                    &kept,
                    &r.subject.item,
                    &r.subject.requirement,
                    &r.subject.test,
                )
                .map_err(|e| match e {
                    CoreError::Unsupported(m) => m,
                    other => other.to_string(),
                });
            }
            let prepared = crate::models::TestState::parse(field_text(r, "state"));
            if now.is_some() && now == prepared {
                return Err(format!("the test is already {}", field_text(r, "state")));
            }
            Ok(())
        }
        "promotion" => {
            let releases = crate::releases::load(store, p).map_err(|e| e.to_string())?;
            let Some(release) = releases.iter().find(|x| x.version == r.subject.release) else {
                return Err(format!("{} no longer exists", r.subject.release));
            };
            if release.state == crate::releases::ReleaseState::Shipped {
                return Err(format!("{} has shipped", release.version));
            }
            let stages = project.config.cadence.stages();
            let at = stages.iter().position(|s| *s == release.stage);
            let to = stages.iter().position(|s| *s == r.subject.stage);
            if let (Some(at), Some(to)) = (at, to)
                && at >= to
            {
                return Err(format!(
                    "{} is already at {}",
                    release.version, release.stage
                ));
            }
            if let Some(repo) = repo
                && !r.rev.is_empty()
            {
                let branch = if release.branch.is_empty() {
                    format!("release/{}", release.version)
                } else {
                    release.branch.clone()
                };
                let tip = crate::coderepo::rev_parse(repo, &branch).unwrap_or_default();
                if tip != r.rev {
                    return Err("the release branch moved after it was prepared".into());
                }
            }
            Ok(())
        }
        "system-baseline" => {
            // Read without a repository, as the record was pinned (FTR-006).
            let st =
                crate::systembaseline::state(store, project, None).map_err(|e| e.to_string())?;
            if st.kind == crate::systembaseline::StateKind::NotInitialised {
                return Err("the project no longer has a system baseline".into());
            }
            if let Some(a) = &st.accepted
                && crate::cmp_instants(&a.at, &r.at) == std::cmp::Ordering::Greater
            {
                return Err(format!(
                    "the system baseline was accepted by {} on {} after this was prepared",
                    a.by,
                    a.at.chars().take(10).collect::<String>()
                ));
            }
            if st.pins_rev != r.rev {
                return Err("a pinned source changed after it was prepared".into());
            }
            if st.kind == crate::systembaseline::StateKind::Accepted {
                return Err("the system baseline is already accepted as prepared".into());
            }
            Ok(())
        }
        "recode" => {
            if crate::aliases::recode_plan(project).rev != r.rev {
                return Err(
                    "the board changed after the plan was prepared; prepare it again".into(),
                );
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

/// The warning for preparing `gate` when no stage asks for it (DEF-095), naming each stage with
/// what it requires, e.g. "no release stage asks for gate local (candidate: nothing; main:
/// items_finished; production: main_at_release, pushed): it is recorded, and shows under
/// Prepared, not required on the Releases page until the person confirms or rejects it". None
/// when a stage asks, or the project does not work in releases.
pub fn unrequired_gate_warning(project: &crate::store::Project, gate: &str) -> Option<String> {
    let cadence = &project.config.cadence;
    if !cadence.releases || !cadence.stages_asking_gate(gate).is_empty() {
        return None;
    }
    let stages = cadence
        .effective_release_gates()
        .into_iter()
        .map(|(stage, g)| {
            let requires = if g.requires.is_empty() {
                "nothing".to_string()
            } else {
                g.requires
                    .iter()
                    .map(|c| c.name())
                    .collect::<Vec<_>>()
                    .join(", ")
            };
            format!("{stage}: {requires}")
        })
        .collect::<Vec<_>>()
        .join("; ");
    Some(format!(
        "no release stage asks for gate {gate} ({stages}): it is recorded, and shows under \
         Prepared, not required on the Releases page until the person confirms or rejects it"
    ))
}

/// A release's code branch: the one it was given, else `release/<V>`.
fn branch_of(release: &crate::releases::Release) -> String {
    if release.branch.is_empty() {
        format!("release/{}", release.version)
    } else {
        release.branch.clone()
    }
}

/// The release a gate result's commit belongs to: the release whose `tag_commit` is `sha`; else,
/// with a repository, the first unshipped release (in board order) whose branch tip is `sha`,
/// then the first whose branch contains it. None otherwise (DEF-095). A branch git cannot read
/// names nothing.
fn gate_release(
    releases: &[crate::releases::Release],
    repo: Option<&std::path::Path>,
    sha: &str,
) -> Option<String> {
    if sha.is_empty() {
        return None;
    }
    if let Some(r) = releases.iter().find(|r| r.tag_commit == sha) {
        return Some(r.version.clone());
    }
    let repo = repo?;
    let tips: Vec<(&crate::releases::Release, String)> = releases
        .iter()
        .filter(|r| r.state != crate::releases::ReleaseState::Shipped)
        .filter_map(|r| {
            crate::coderepo::rev_parse(repo, &branch_of(r))
                .ok()
                .map(|tip| (r, tip))
        })
        .collect();
    if let Some((r, _)) = tips.iter().find(|(_, tip)| tip == sha) {
        return Some(r.version.clone());
    }
    tips.iter()
        .find(|(_, tip)| crate::coderepo::is_ancestor(repo, sha, tip))
        .map(|(r, _)| r.version.clone())
}

/// Every record with where it stands, oldest first.
fn standing(store: &Store, p: &str, repo: Option<&std::path::Path>) -> Result<Vec<PreparedView>> {
    let project = store.load(p)?;
    standing_in(store, p, repo, &project)
}

/// [`standing`] over a project already loaded in full (DEF-106).
fn standing_in(
    store: &Store,
    p: &str,
    repo: Option<&std::path::Path>,
    project: &crate::store::Project,
) -> Result<Vec<PreparedView>> {
    let (all, _) = read_all(store, p)?;
    let releases = crate::releases::load(store, p).unwrap_or_default();
    let cadence = &project.config.cadence;
    let mut out = Vec::with_capacity(all.len());
    for (i, (r, answer)) in all.iter().enumerate() {
        let newer_open = all[i + 1..]
            .iter()
            .any(|(n, a)| a.is_none() && n.kind == r.kind && n.subject == r.subject);
        // Only an unanswered record of a known kind needs the decision looked up.
        let waiting = if answer.is_none() && !newer_open && kind(&r.kind).is_some() {
            still_waiting(store, p, project, r, repo)
        } else {
            Ok(())
        };
        let (state, stale_why) = state_of(r, answer.as_ref(), newer_open, waiting);
        // Derived, never stored (ADR-0005). An answered record asks git nothing: only its tag
        // commit names its release, which keeps the listing cheap (DEF-095).
        let (release, required_by) = match r.kind.as_str() {
            "gate-result" => (
                gate_release(
                    &releases,
                    if answer.is_none() { repo } else { None },
                    &r.subject.commit,
                )
                .unwrap_or_default(),
                cadence.stages_asking_gate(&r.subject.gate),
            ),
            "promotion" => (r.subject.release.clone(), Vec::new()),
            _ => (String::new(), Vec::new()),
        };
        out.push(PreparedView {
            record: r.clone(),
            state,
            resolution: answer.clone(),
            stale_why,
            page: page_of(&r.kind).to_string(),
            command: equivalent_command(r),
            release,
            required_by,
        });
    }
    Ok(out)
}

/// The prepared records `query` asks for, newest first (`GET /projects/{p}/prepared`).
pub fn list(
    store: &Store,
    p: &str,
    query: &ListQuery,
    repo: Option<&std::path::Path>,
) -> Result<Vec<PreparedView>> {
    let project = store.load(p)?;
    list_in(store, p, query, repo, &project)
}

/// [`list`] over a project already loaded in full: the board is not read again for each record or
/// for the aliases (DEF-106).
pub fn list_in(
    store: &Store,
    p: &str,
    query: &ListQuery,
    repo: Option<&std::path::Path>,
    project: &crate::store::Project,
) -> Result<Vec<PreparedView>> {
    let mut views = standing_in(store, p, repo, project)?;
    // FTR-056: an item named by an earlier code is the item that carries it.
    let current = |c: &str| crate::aliases::current(project, c).map(str::to_string);
    views.retain(|v| {
        (query.all || v.state == State::Open)
            && query.item.as_ref().is_none_or(|i| {
                current(&v.record.subject.item).unwrap_or_else(|| v.record.subject.item.clone())
                    == current(i).unwrap_or_else(|| i.clone())
            })
            && query
                .release
                .as_ref()
                .is_none_or(|x| &v.record.subject.release == x || &v.release == x)
    });
    views.reverse();
    Ok(views)
}

// ---- confirming and rejecting -----------------------------------------------------------------

/// `(project, id, "confirm" | "reject")` for a route that answers a prepared record.
pub fn answer_route(method: &str, path: &str) -> Option<(String, String, String)> {
    if !method.eq_ignore_ascii_case("POST") {
        return None;
    }
    let seg: Vec<&str> = path
        .split('?')
        .next()
        .unwrap_or("")
        .split('/')
        .filter(|s| !s.is_empty())
        .collect();
    match seg.as_slice() {
        [
            "projects",
            p,
            "prepared",
            id,
            action @ ("confirm" | "reject"),
        ] => Some((p.to_string(), id.to_string(), action.to_string())),
        _ => None,
    }
}

/// The verdict a confirmation makes, and the answer to keep once it is made.
#[derive(Debug, Clone, PartialEq)]
pub struct Expanded {
    pub method: String,
    pub path: String,
    pub body: Value,
    pub resolution: Resolution,
}

/// The open record `id`, or why it cannot be answered.
fn open_record(
    store: &Store,
    p: &str,
    id: &str,
    repo: Option<&std::path::Path>,
) -> Result<Prepared> {
    let views = standing(store, p, repo)?;
    let Some(v) = views.into_iter().find(|v| v.record.id == id) else {
        return Err(unsupported(format!("there is no prepared record {id}")));
    };
    match v.state {
        State::Open => Ok(v.record),
        State::Confirmed | State::Rejected => {
            let a = v.resolution.unwrap_or_else(|| unreachable!("answered"));
            Err(unsupported(format!(
                "{id} was already {} by {} on {}",
                if a.verdict == Answer::Confirmed {
                    "confirmed"
                } else {
                    "rejected"
                },
                a.by,
                a.at.chars().take(19).collect::<String>().replace('T', " ")
            )))
        }
        _ => Err(unsupported(format!(
            "{id} no longer waits: {}. Ask your agent to prepare it again",
            v.stale_why
        ))),
    }
}

/// What a confirmation makes (FTR-034): the guard first, then the record must be open and of a
/// kind confirmed alone; `edits` may change only the kind's editable fields, each to a value of its
/// type, and each change is kept; the verdict body is built from the record, with `by` and the
/// pins (`rev`, `spec_rev`, `expect`) from the confirmation. Called by the write path before the
/// origin is stamped, so the verdict then goes through its own route exactly as a direct one does.
pub fn expand(
    store: &Store,
    p: &str,
    id: &str,
    body: &Value,
    origin: crate::origin::Origin,
) -> Result<Expanded> {
    use crate::origin::{DecisionContext, Taker, Verdict, verdict_refusal};
    if let Some(why) = verdict_refusal(
        Verdict::ConfirmPrepared,
        Taker::of_origin(origin),
        &DecisionContext::monitor_mode(),
    ) {
        return Err(CoreError::Refused(why));
    }
    let record = open_record(store, p, id, None)?;
    if record.kind == "text-check" {
        return Err(unsupported(
            "a text check is confirmed by the docs-folded sign-off".into(),
        ));
    }
    let spec = kind(&record.kind)
        .ok_or_else(|| unsupported(format!("{id} is a kind this version does not know")))?;
    let by = body
        .get("by")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|b| !b.is_empty())
        .ok_or_else(|| {
            unsupported(
                "a confirmation must name who gave it: pass `by` (the monitor sends the board's \
                 commit identity)"
                    .into(),
            )
        })?
        .to_string();
    let mut fields = record.fields.clone();
    let mut changed = Vec::new();
    if let Some(edits) = body.get("edits").filter(|e| !e.is_null()) {
        let Some(edits) = edits.as_object() else {
            return Err(unsupported("edits are an object of field: value".into()));
        };
        for (k, v) in edits {
            let f = spec
                .fields
                .iter()
                .find(|f| f.name == k && f.editable)
                .ok_or_else(|| {
                    unsupported(format!(
                        "'{k}' is not a field the person can change on a prepared {}: they are {}",
                        record.kind,
                        spec.fields
                            .iter()
                            .filter(|f| f.editable)
                            .map(|f| f.name)
                            .collect::<Vec<_>>()
                            .join(", ")
                    ))
                })?;
            let v = match v {
                Value::String(t) => Value::String(t.trim().to_string()),
                other => other.clone(),
            };
            check_field(&record.kind, f, &v)?;
            let before = fields.get(k.as_str()).cloned().unwrap_or(Value::Null);
            let same = before == v || (before.is_null() && v.as_str() == Some(""));
            if same {
                continue;
            }
            if f.required && v.as_str() == Some("") {
                return Err(unsupported(format!(
                    "a {}'s '{k}' cannot be emptied",
                    record.kind
                )));
            }
            changed.push(FieldChange {
                field: k.clone(),
                prepared: before,
                confirmed: v.clone(),
                extra: Default::default(),
            });
            fields.insert(k.clone(), v);
        }
    }
    let text = |k: &str| {
        fields
            .get(k)
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string()
    };
    let pin = |k: &str| {
        body.get(k)
            .and_then(Value::as_str)
            .filter(|v| !v.is_empty())
    };
    let s = &record.subject;
    let (path, mut verdict) = match record.kind.as_str() {
        "signoff" => (
            format!("/projects/{p}/features/{}/signoff/{}", s.item, s.signoff),
            serde_json::json!({"by": by, "note": text("note"), "doc": text("doc")}),
        ),
        "ratification" => (
            format!("/projects/{p}/features/{}/ratify", s.item),
            serde_json::json!({"by": by, "reason": text("reason")}),
        ),
        "gate-result" => {
            let mut v = serde_json::json!({
                "name": s.gate, "commit": s.commit,
                "passed": fields.get("passed").and_then(Value::as_bool).unwrap_or(false),
                "by": by,
            });
            for k in ["url", "note"] {
                if !text(k).is_empty() {
                    v[k] = Value::String(text(k));
                }
            }
            (format!("/projects/{p}/gate-results"), v)
        }
        "manual-test" => {
            if text("state") == crate::manual::RETIRED {
                if text("note").trim().is_empty() {
                    return Err(unsupported(
                        "a retirement keeps its reason: give one".into(),
                    ));
                }
                let v = serde_json::json!({
                    "by": by, "note": text("note"), "prepared": id,
                });
                return finish_manual(p, s, v, id, by, origin, changed, "POST", "/retire");
            }
            if !matches!(text("state").as_str(), "green" | "red") {
                return Err(unsupported(
                    "a manual test's result is passed (green) or failed (red)".into(),
                ));
            }
            let mut v = serde_json::json!({
                "state": text("state"), "by": by, "prepared": id,
            });
            for k in ["checked_rev", "note"] {
                if !text(k).is_empty() {
                    v[k] = Value::String(text(k));
                }
            }
            return finish_manual(p, s, v, id, by, origin, changed, "PUT", "");
        }
        "system-baseline" => (
            format!("/projects/{p}/catalog/baseline/accept"),
            serde_json::json!({"by": by, "note": text("note"), "prepared": id}),
        ),
        "recode" => (
            format!("/projects/{p}/recode"),
            serde_json::json!({"by": by, "rev": record.rev}),
        ),
        "promotion" => (
            format!("/projects/{p}/releases/{}/promote", s.release),
            serde_json::json!({"by": by, "stage": s.stage, "reason": text("checked")}),
        ),
        other => {
            return Err(unsupported(format!(
                "a prepared {other} is not confirmed on its own"
            )));
        }
    };
    for k in ["rev", "spec_rev", "expect"] {
        if let Some(v) = pin(k) {
            verdict[k] = Value::String(v.to_string());
        }
    }
    let resolution = Resolution {
        id: id.to_string(),
        verdict: Answer::Confirmed,
        by,
        origin: origin.as_str().to_string(),
        at: crate::now_rfc3339(),
        changed,
        reason: String::new(),
        made: format!("POST {path}"),
        extra: Default::default(),
    };
    Ok(Expanded {
        method: "POST".into(),
        path,
        body: verdict,
        resolution,
    })
}

/// A confirmed manual result goes to the tests route, as `kanbanr test` does (DEF-040): a PUT,
/// with none of the pins a verdict route reads, and the record's id so the kept result names it.
/// A retirement (DEF-113) is a POST to the same path with `/retire` after it.
#[allow(clippy::too_many_arguments)]
fn finish_manual(
    p: &str,
    s: &Subject,
    body: Value,
    id: &str,
    by: String,
    origin: crate::origin::Origin,
    changed: Vec<FieldChange>,
    method: &str,
    suffix: &str,
) -> Result<Expanded> {
    let path = format!(
        "/projects/{p}/features/{}/tests/{}/{}{suffix}",
        s.item,
        percent_encode(&s.requirement),
        percent_encode(&s.test)
    );
    let resolution = Resolution {
        id: id.to_string(),
        verdict: Answer::Confirmed,
        by,
        origin: origin.as_str().to_string(),
        at: crate::now_rfc3339(),
        changed,
        reason: String::new(),
        made: format!("{method} {path}"),
        extra: Default::default(),
    };
    Ok(Expanded {
        method: method.into(),
        path,
        body,
        resolution,
    })
}

/// `s` as one path segment: everything but unreserved characters percent-encoded.
fn percent_encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

// ---- batches (FTR-037) ----------------------------------------------------------------------

/// `(project, batch, "confirm" | "reject")` for a route that answers a whole batch.
pub fn batch_route(method: &str, path: &str) -> Option<(String, String, String)> {
    if !method.eq_ignore_ascii_case("POST") {
        return None;
    }
    let seg: Vec<&str> = path
        .split('?')
        .next()
        .unwrap_or("")
        .split('/')
        .filter(|s| !s.is_empty())
        .collect();
    match seg.as_slice() {
        [
            "projects",
            p,
            "prepared",
            "batch",
            batch,
            action @ ("confirm" | "reject"),
        ] => Some((p.to_string(), batch.to_string(), action.to_string())),
        _ => None,
    }
}

/// The open records of a batch, oldest first.
pub fn open_in_batch(
    store: &Store,
    p: &str,
    batch: &str,
    repo: Option<&std::path::Path>,
) -> Result<Vec<PreparedView>> {
    let mut views = standing(store, p, repo)?;
    views.retain(|v| v.state == State::Open && v.record.batch.as_deref() == Some(batch));
    Ok(views)
}

/// What answering one record of a batch did.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Resolved {
    pub id: String,
    pub kind: String,
    pub verdict: Answer,
    /// The verdict route it made; empty on a rejection or a failure.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub made: String,
    /// Why this one could not be answered, when it could not; the rest of the batch still was.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// Keep the same answer for every open record of `batch`, each as its own `.resolved.yaml` with
/// the record's id: how a batch is rejected, and how a batch's confirmations are kept once each
/// verdict went through. Refused when the batch has no open record.
pub fn resolve_batch(
    store: &Store,
    p: &str,
    batch: &str,
    resolution: &Resolution,
) -> Result<Vec<Resolved>> {
    let open = open_in_batch(store, p, batch, None)?;
    if open.is_empty() {
        return Err(unsupported(format!(
            "no prepared record of batch {batch} waits for the person"
        )));
    }
    let mut out = Vec::with_capacity(open.len());
    for v in open {
        let r = Resolution {
            id: v.record.id.clone(),
            ..resolution.clone()
        };
        let error = resolve(store, p, &r).err().map(|e| e.to_string());
        out.push(Resolved {
            id: v.record.id.clone(),
            kind: v.record.kind.clone(),
            verdict: resolution.verdict,
            made: r.made.clone(),
            error,
        });
    }
    Ok(out)
}

/// Reject every open record of a batch (`POST /projects/{p}/prepared/batch/{batch}/reject`,
/// `{by, reason?}`): the guard, then each record's answer is kept; nothing else changes.
pub fn reject_batch(store: &Store, p: &str, batch: &str, body: &Value) -> Result<Vec<Resolved>> {
    use crate::origin::{DecisionContext, Origin, Taker, Verdict, verdict_refusal};
    let origin = Origin::parse(&crate::origin::from_body(body));
    let taker = origin.map(Taker::of_origin).unwrap_or(Taker::Claude);
    if let Some(why) = verdict_refusal(
        Verdict::RejectPrepared,
        taker,
        &DecisionContext::monitor_mode(),
    ) {
        return Err(CoreError::Refused(why));
    }
    let by = body
        .get("by")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|b| !b.is_empty())
        .ok_or_else(|| unsupported("a rejection must name who gave it: pass `by`".into()))?
        .to_string();
    let reason = body
        .get("reason")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim()
        .to_string();
    if reason.chars().count() > MAX_TEXT {
        return Err(unsupported(format!(
            "a rejection's reason is at most {MAX_TEXT} characters"
        )));
    }
    resolve_batch(
        store,
        p,
        batch,
        &Resolution {
            id: String::new(),
            verdict: Answer::Rejected,
            by,
            origin: origin.map(|o| o.as_str().to_string()).unwrap_or_default(),
            at: crate::now_rfc3339(),
            changed: Vec::new(),
            reason,
            made: String::new(),
            extra: Default::default(),
        },
    )
}

/// Reject an open record (`POST /projects/{p}/prepared/{id}/reject`, `{by, reason?}`): the guard,
/// then the record must be open; the answer is kept and nothing else changes. `body` carries the
/// origin the front end stamped; a body with none is not taken as the person's.
pub fn reject(store: &Store, p: &str, id: &str, body: &Value) -> Result<Resolution> {
    use crate::origin::{DecisionContext, Origin, Taker, Verdict, verdict_refusal};
    let origin = Origin::parse(&crate::origin::from_body(body));
    let taker = origin.map(Taker::of_origin).unwrap_or(Taker::Claude);
    if let Some(why) = verdict_refusal(
        Verdict::RejectPrepared,
        taker,
        &DecisionContext::monitor_mode(),
    ) {
        return Err(CoreError::Refused(why));
    }
    let by = body
        .get("by")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|b| !b.is_empty())
        .ok_or_else(|| unsupported("a rejection must name who gave it: pass `by`".into()))?
        .to_string();
    let reason = body
        .get("reason")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim()
        .to_string();
    if reason.chars().count() > MAX_TEXT {
        return Err(unsupported(format!(
            "a rejection's reason is at most {MAX_TEXT} characters"
        )));
    }
    open_record(store, p, id, None)?;
    let resolution = Resolution {
        id: id.to_string(),
        verdict: Answer::Rejected,
        by,
        origin: origin.map(|o| o.as_str().to_string()).unwrap_or_default(),
        at: crate::now_rfc3339(),
        changed: Vec::new(),
        reason,
        made: String::new(),
        extra: Default::default(),
    };
    resolve(store, p, &resolution)?;
    Ok(resolution)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHA: &str = "9f078bd0c1e2aaaaaaaaaaaaaaaaaaaaaaaaaaaa";

    pub(crate) fn scratch() -> (Store, PathBuf) {
        static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "kanbanr-prepared-{}-{}",
            std::process::id(),
            N.fetch_add(1, std::sync::atomic::Ordering::SeqCst)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let store = Store::new(dir.clone());
        store
            .init_project("demo", crate::config::ProjectConfig::default_for("demo"))
            .unwrap();
        (store, dir)
    }

    fn gate_record(at: &str) -> Prepared {
        let mut fields = Map::new();
        fields.insert("passed".into(), Value::Bool(true));
        Prepared {
            kind: "gate-result".into(),
            subject: Subject {
                gate: "ci".into(),
                commit: SHA.into(),
                ..Default::default()
            },
            fields,
            sources: vec![Source {
                label: "CI run 4512".into(),
                url: "https://ci.example/run/4512".into(),
                ..Default::default()
            }],
            by: "Claude".into(),
            origin: "conversation".into(),
            at: at.into(),
            rev: SHA.into(),
            ..Default::default()
        }
    }

    fn apply(
        store: &Store,
        dir: &std::path::Path,
        method: &str,
        path: &str,
        body: Value,
        origin: crate::origin::Origin,
    ) -> std::result::Result<Value, crate::write::WriteError> {
        crate::write::apply_as(
            store,
            dir,
            crate::git::PushPolicy::Off,
            method,
            path,
            Some(&body),
            None,
            &crate::eventing::NullSender,
            &crate::agentscope::ProcessScope::Unscoped,
            origin,
        )
        .map(|a| serde_json::from_str(&a.body).unwrap())
    }

    /// A board under git with an author, and an item with a definition (with `bypass`, a recorded
    /// unapproved start).
    pub(crate) fn board_with_item(bypass: bool) -> (Store, PathBuf, String) {
        let (store, dir) = scratch();
        crate::git::ensure_repo_as(&dir, Some(("Ada L", "ada@example.com")));
        store
            .add_milestone("demo", "M", "", vec![], Some("M".into()))
            .unwrap();
        let f = store
            .add_feature("demo", "Cart", "spec", "M", None)
            .unwrap();
        store
            .set_feature_definition(
                "demo",
                &f.code,
                Some(crate::models::FeatureDefinition {
                    statement: "Keep a cart for 7 days".into(),
                    started_unapproved: if bypass {
                        "urgent".into()
                    } else {
                        String::new()
                    },
                    ..Default::default()
                }),
            )
            .unwrap();
        (store, dir, f.code)
    }

    /// FTR-034 R-1: Claude records a prepared CI result with its run link, commit and conclusion;
    /// the file says it is Claude's, from the conversation, and names the run as a source.
    #[test]
    fn claude_records_a_prepared_ci_result_with_its_run_link_commit_and_conclusion() {
        let (store, dir, _) = board_with_item(false);
        let out = apply(
            &store,
            &dir,
            "POST",
            "/projects/demo/prepared",
            serde_json::json!({
                "kind": "gate-result",
                "subject": {"gate": "ci", "commit": SHA},
                "fields": {"passed": true, "url": "https://ci.example/run/4512",
                           "note": "all 412 tests passed"},
                "by": "Ada L",
                "origin": "monitor",
            }),
            crate::origin::Origin::Conversation,
        )
        .unwrap();
        let id = out["id"].as_str().unwrap().to_string();
        assert!(id.ends_with("-gate-result"), "{id}");
        let file = store
            .project_dir("demo")
            .join(format!("prepared/{id}.yaml"));
        let kept: Prepared =
            crate::yaml::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
        assert_eq!(kept.by, "Claude");
        assert_eq!(kept.origin, "conversation");
        assert_eq!(kept.subject.commit, SHA);
        assert_eq!(kept.rev, SHA);
        assert_eq!(kept.fields["passed"], Value::Bool(true));
        assert!(
            kept.sources
                .iter()
                .any(|s| s.url == "https://ci.example/run/4512"),
            "{:?}",
            kept.sources
        );
        // Preparing is not a verdict: no gate result was recorded.
        assert!(
            crate::gates::results(&store, "demo", None)
                .unwrap()
                .is_empty()
        );
    }

    /// FTR-034 R-1: a prepared record needs a source, a known kind, its subject and only the
    /// fields its kind carries, each of its type.
    #[test]
    fn a_prepared_record_needs_a_source_and_known_fields() {
        let (store, _dir, code) = board_with_item(true);
        let go = |body: Value| {
            let mut b = body;
            b["origin"] = Value::String("conversation".into());
            prepare(&store, "demo", &b, None)
        };
        let src = serde_json::json!([{"label": "the conversation"}]);
        let refused = |body: Value, words: &str| {
            let e = go(body).unwrap_err().to_string();
            assert!(e.contains(words), "{e}");
        };
        refused(
            serde_json::json!({"kind": "signoff", "subject": {"item": code, "signoff": "design-review"}}),
            "at least one source",
        );
        refused(
            serde_json::json!({"kind": "verdict", "subject": {}, "sources": src}),
            "not a kind",
        );
        refused(
            serde_json::json!({"kind": "signoff", "subject": {"item": code}, "sources": src}),
            "names its signoff",
        );
        refused(
            serde_json::json!({"kind": "signoff", "subject": {"item": code, "signoff": "x"},
                               "fields": {"passed": true}, "sources": src}),
            "no field 'passed'",
        );
        refused(
            serde_json::json!({"kind": "gate-result", "subject": {"gate": "ci", "commit": SHA},
                               "fields": {"passed": "yes"}, "sources": src}),
            "true or false",
        );
        refused(
            serde_json::json!({"kind": "gate-result", "subject": {"gate": "ci", "commit": "9f078bd"},
                               "fields": {"passed": true}, "sources": src}),
            "full commit",
        );
        refused(
            serde_json::json!({"kind": "ratification", "subject": {"item": code}, "sources": src}),
            "needs 'reason'",
        );
        refused(
            serde_json::json!({"kind": "signoff", "subject": {"item": code, "signoff": "x"},
                               "fields": {"note": "x".repeat(MAX_TEXT + 1)}, "sources": src}),
            "at most",
        );
        refused(
            serde_json::json!({"kind": "signoff", "subject": {"item": code, "signoff": "x"},
                               "sources": [{"label": "run", "url": "javascript:alert(1)"}]}),
            "not a source",
        );
        // A good one is kept, pinned to the definition it was prepared on.
        let r = go(
            serde_json::json!({"kind": "ratification", "subject": {"item": code},
                                      "fields": {"reason": "built under the outage"},
                                      "sources": src}),
        )
        .unwrap();
        let def = store
            .load("demo")
            .unwrap()
            .feature(&code)
            .unwrap()
            .definition
            .clone()
            .unwrap();
        assert_eq!(r.rev, def.content_rev());
        assert_eq!(r.by, "Claude");
        // Preparing changed nothing the gates read.
        assert!(!def.approval_state().is_agreed());
    }

    /// A prepared CI result for `SHA`, written as Claude would; its id.
    fn prepared_gate(store: &Store, dir: &std::path::Path) -> String {
        let out = apply(
            store,
            dir,
            "POST",
            "/projects/demo/prepared",
            serde_json::json!({
                "kind": "gate-result",
                "subject": {"gate": "ci", "commit": SHA},
                "fields": {"passed": true, "url": "https://ci.example/run/4512",
                           "note": "all 412 tests passed"},
            }),
            crate::origin::Origin::Conversation,
        )
        .unwrap();
        out["id"].as_str().unwrap().to_string()
    }

    /// Every file under `dir`, with its bytes.
    fn files(dir: &std::path::Path) -> Vec<(PathBuf, Vec<u8>)> {
        let mut out = Vec::new();
        let mut stack = vec![dir.to_path_buf()];
        while let Some(d) = stack.pop() {
            for e in std::fs::read_dir(&d).unwrap().flatten() {
                let p = e.path();
                if p.file_name().is_some_and(|n| n == ".git") {
                    continue;
                }
                if p.is_dir() {
                    stack.push(p);
                } else if !p.to_string_lossy().contains(".lock") {
                    out.push((p.clone(), std::fs::read(&p).unwrap()));
                }
            }
        }
        out.sort();
        out
    }

    /// FTR-034 R-4: Claude can neither confirm nor reject a prepared record; nothing is written.
    #[test]
    fn claudes_confirmation_of_a_prepared_record_is_refused() {
        let (store, dir, _) = board_with_item(false);
        let id = prepared_gate(&store, &dir);
        let before = files(&dir);
        for (action, body) in [
            ("confirm", serde_json::json!({"by": "Ada L"})),
            ("reject", serde_json::json!({"by": "Ada L", "reason": "no"})),
        ] {
            let path = format!("/projects/demo/prepared/{id}/{action}");
            match apply(
                &store,
                &dir,
                "POST",
                &path,
                body,
                crate::origin::Origin::Conversation,
            ) {
                Err(crate::write::WriteError::Refused(why)) => {
                    assert!(why.contains("never by an agent"), "{why}")
                }
                other => panic!("{action} was not refused: {other:?}"),
            }
        }
        assert_eq!(
            files(&dir),
            before,
            "a refused confirmation wrote something"
        );
        assert!(
            crate::gates::results(&store, "demo", None)
                .unwrap()
                .is_empty()
        );
    }

    /// FTR-034 R-1: a source is a link with no user info or a board reference, and nothing else.
    #[test]
    fn sources_are_links_or_board_references_only() {
        let s = parse_source("CI run 4512=https://ci.example/run/4512").unwrap();
        assert_eq!(
            (s.label.as_str(), s.url.as_str()),
            ("CI run 4512", "https://ci.example/run/4512")
        );
        // A bare link keeps its query, `=` and all.
        let s = parse_source("https://ci.example/run?id=4512").unwrap();
        assert_eq!(
            (s.label.as_str(), s.url.as_str()),
            ("link", "https://ci.example/run?id=4512")
        );
        let s = parse_source(&format!("commit:{SHA}")).unwrap();
        assert_eq!(s.label, "commit");
        let s = parse_source("doc:design/data-model.md").unwrap();
        assert_eq!(s.label, "design/data-model.md");
        let s = parse_source("item:FTR-034").unwrap();
        assert_eq!(s.label, "FTR-034");
        let s = parse_source("what the person said in the conversation").unwrap();
        assert_eq!(s.url, "");
        for refused in [
            "run=javascript:alert(1)",
            "run=https://user:token@ci.example/run/1",
            "https://token@ci.example/",
            "run=ftp://x/y",
            "doc=doc:../secrets",
            "c=commit:xyz",
            "",
        ] {
            assert!(parse_source(refused).is_err(), "accepted: {refused}");
        }
        assert!(parse_source(&"x".repeat(MAX_LABEL + 1)).is_err());
        assert!(parse_source(&"x".repeat(MAX_LABEL)).is_ok());
    }

    /// FTR-034 R-3: a newer open record for the same decision supersedes an older one; an answered
    /// record reads as its answer, and one whose decision moved on reads stale with why.
    #[test]
    fn a_newer_record_supersedes_an_open_one_and_a_decided_one_reads_stale() {
        let (store, _dir) = scratch();
        let first = write_record(&store, "demo", &gate_record("2026-11-12T10:15:00Z")).unwrap();
        let second = write_record(&store, "demo", &gate_record("2026-11-12T10:15:00Z")).unwrap();
        let stem = |p: &PathBuf| p.file_stem().unwrap().to_string_lossy().to_string();
        assert_eq!(stem(&first), "20261112T101500Z-gate-result");
        assert_eq!(stem(&second), "20261112T101500Z-gate-result-2");
        let (all, bad) = read_all(&store, "demo").unwrap();
        assert!(bad.is_empty());
        assert_eq!(all.len(), 2);
        assert_eq!(all[0].0.id, stem(&first));
        let (older, newer) = (&all[0].0, &all[1].0);
        assert_eq!(state_of(older, None, true, Ok(())).0, State::Superseded);
        assert_eq!(state_of(newer, None, false, Ok(())).0, State::Open);
        let (state, why) = state_of(
            newer,
            None,
            false,
            Err("a result was recorded since".into()),
        );
        assert_eq!(
            (state, why.as_str()),
            (State::Stale, "a result was recorded since")
        );
        // An answer wins over everything else, and is written once.
        let answer = Resolution {
            id: newer.id.clone(),
            verdict: Answer::Rejected,
            by: "Ada".into(),
            origin: "monitor".into(),
            at: "2026-11-12T10:20:00Z".into(),
            changed: vec![],
            reason: String::new(),
            made: String::new(),
            extra: Default::default(),
        };
        resolve(&store, "demo", &answer).unwrap();
        assert!(resolve(&store, "demo", &answer).is_err());
        let (all, _) = read_all(&store, "demo").unwrap();
        let (r, a) = &all[1];
        assert_eq!(
            state_of(r, a.as_ref(), false, Err("x".into())).0,
            State::Rejected
        );
        // A kind a newer kanbanr added is listed, not refused.
        let mut other = gate_record("2026-11-12T10:16:00Z");
        other.kind = "from-the-future".into();
        assert_eq!(state_of(&other, None, false, Ok(())).0, State::UnknownKind);
        // An unreadable file is skipped and named.
        std::fs::write(
            store.project_dir("demo").join("prepared/broken.yaml"),
            "id: [",
        )
        .unwrap();
        let (all, bad) = read_all(&store, "demo").unwrap();
        assert_eq!((all.len(), bad.len()), (2, 1));

        // Listed against the board: a decision taken some other way leaves the record stale.
        let (store, dir, code) = board_with_item(true);
        let gate = prepared_gate(&store, &dir);
        let signoff = prepare_as_claude(
            &store,
            serde_json::json!({"kind": "signoff", "subject": {"item": code, "signoff": "design-review"},
                               "fields": {"note": "held on Tuesday"},
                               "sources": [{"label": "minutes", "url": "doc:minutes/tuesday.md"}]}),
        );
        let ratify = prepare_as_claude(
            &store,
            serde_json::json!({"kind": "ratification", "subject": {"item": code},
                               "fields": {"reason": "built in the outage"},
                               "sources": [{"label": "what the person said"}]}),
        );
        let open = list(&store, "demo", &ListQuery::default(), None).unwrap();
        assert_eq!(open.len(), 3, "{open:#?}");
        // Newest first, each naming its page and its command.
        assert_eq!(open[0].record.id, ratify);
        assert_eq!(open[2].page, "releases");
        assert!(
            open[2]
                .command
                .starts_with(&format!("kanbanr gate record ci --passed --commit {SHA}")),
            "{}",
            open[2].command
        );
        // The person records the result in their own terminal; the sign-off is given; the
        // definition changes, so the ratification was prepared on other text.
        let mut r = crate::gates::GateResult {
            name: "ci".into(),
            commit: SHA.into(),
            passed: true,
            by: "Ada L".into(),
            at: "2999-01-01T00:00:00Z".into(),
            source: "person".into(),
            ..Default::default()
        };
        crate::gates::record(&store, "demo", &r).unwrap();
        r.at = String::new();
        store
            .signoff_feature_checked_as(
                "demo",
                &code,
                "design-review",
                "Ada L",
                "",
                "",
                "terminal",
                "",
                &[],
                None,
            )
            .unwrap();
        let stale = |id: &str| {
            let all = list(
                &store,
                "demo",
                &ListQuery {
                    all: true,
                    ..Default::default()
                },
                None,
            )
            .unwrap();
            let v = all.iter().find(|v| v.record.id == id).unwrap().clone();
            assert_eq!(v.state, State::Stale, "{v:#?}");
            v.stale_why
        };
        assert!(stale(&gate).contains("recorded"), "{}", stale(&gate));
        assert!(
            stale(&signoff).contains("signed off by Ada L"),
            "{}",
            stale(&signoff)
        );
        let mut def = store
            .load("demo")
            .unwrap()
            .feature(&code)
            .unwrap()
            .definition
            .clone()
            .unwrap();
        def.statement = "Keep a cart for 30 days".into();
        store
            .set_feature_definition("demo", &code, Some(def))
            .unwrap();
        assert!(
            list(&store, "demo", &ListQuery::default(), None)
                .unwrap()
                .is_empty()
        );
        assert!(
            stale(&ratify).contains("definition changed"),
            "{}",
            stale(&ratify)
        );
        // Filters.
        let q = ListQuery {
            all: true,
            item: Some(code.clone()),
            release: None,
        };
        assert_eq!(list(&store, "demo", &q, None).unwrap().len(), 2);
    }

    /// Prepare `body` as Claude would, through the route; the record's id.
    fn prepare_as_claude(store: &Store, mut body: Value) -> String {
        body["origin"] = Value::String("conversation".into());
        prepare(store, "demo", &body, None).unwrap().id
    }

    fn confirm(
        store: &Store,
        dir: &std::path::Path,
        id: &str,
        body: Value,
    ) -> std::result::Result<Value, crate::write::WriteError> {
        apply(
            store,
            dir,
            "POST",
            &format!("/projects/demo/prepared/{id}/confirm"),
            body,
            crate::origin::Origin::Monitor,
        )
    }

    fn resolution_of(store: &Store, id: &str) -> Resolution {
        let path = store
            .project_dir("demo")
            .join(format!("prepared/{id}.resolved.yaml"));
        crate::yaml::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
    }

    /// FTR-056 R-7: a prepared `recode` record carries the printed plan and pins its rev; it goes
    /// stale when the plan changes; confirming it applies the recode as the person, in one commit;
    /// Claude cannot confirm it.
    #[test]
    fn confirming_a_recode_plan_applies_it_as_the_person() {
        let (store, dir, _code) = board_with_item(false);
        // path-compare: ok, the L-41 guard: the scratch folder is built from the same unresolved temp_dir()
        assert!(store.data_dir().starts_with(std::env::temp_dir()));
        let t = crate::origin::Origin::Terminal;
        for title in ["one", "two"] {
            apply(
                &store,
                &dir,
                "POST",
                "/projects/demo/features",
                serde_json::json!({"title": title, "milestone": "M", "kind": "bug"}),
                t,
            )
            .unwrap();
        }
        let body = || {
            serde_json::json!({"kind": "recode",
                "sources": [{"label": "the plan the person was shown", "url": ""}]})
        };
        // Nothing mismatched yet: nothing to prepare.
        let mut b = body();
        b["origin"] = Value::String("conversation".into());
        let e = prepare(&store, "demo", &b, None).unwrap_err().to_string();
        assert!(e.contains("nothing to recode"), "{e}");
        apply(
            &store,
            &dir,
            "PUT",
            "/projects/demo/config/codes",
            serde_json::json!({"set": {"bug": "DEF"}}),
            t,
        )
        .unwrap();
        let plan = crate::aliases::recode_plan(&store.load("demo").unwrap());
        assert_eq!(plan.renames.len(), 2, "{plan:?}");
        let id = prepare_as_claude(&store, body());
        let view = list(&store, "demo", &ListQuery::default(), None).unwrap();
        assert_eq!(view[0].state, State::Open, "{view:#?}");
        assert_eq!(view[0].page, "review");
        assert_eq!(view[0].record.rev, plan.rev);
        assert_eq!(
            view[0].command,
            format!("kanbanr feature recode --apply --rev {}", plan.rev)
        );
        let text = view[0].record.fields["plan"].as_str().unwrap();
        assert_eq!(text, plan.text());
        assert!(text.contains("FEAT-002 \u{2192} DEF-001"), "{text}");

        // The plan changes after it was prepared: stale, and it cannot be confirmed.
        apply(
            &store,
            &dir,
            "PATCH",
            "/projects/demo/features/FEAT-002",
            serde_json::json!({"title": "one, renamed"}),
            t,
        )
        .unwrap();
        let all = ListQuery {
            all: true,
            ..Default::default()
        };
        let v = list(&store, "demo", &all, None).unwrap();
        assert_eq!(v[0].state, State::Stale, "{v:#?}");
        assert!(
            v[0].stale_why
                .contains("the board changed after the plan was prepared"),
            "{}",
            v[0].stale_why
        );
        assert!(confirm(&store, &dir, &id, serde_json::json!({"by": "Ada L"})).is_err());

        let fresh = prepare_as_claude(&store, body());
        let head = |d: &std::path::Path| crate::coderepo::git(d, &["rev-parse", "HEAD"]).unwrap();
        let before = head(&dir);
        // Claude cannot confirm it.
        assert!(
            apply(
                &store,
                &dir,
                "POST",
                &format!("/projects/demo/prepared/{fresh}/confirm"),
                serde_json::json!({"by": "Ada L"}),
                crate::origin::Origin::Conversation,
            )
            .is_err()
        );
        assert_eq!(head(&dir), before);
        confirm(&store, &dir, &fresh, serde_json::json!({"by": "Ada L"})).unwrap();
        let project = store.load("demo").unwrap();
        assert!(project.features.iter().any(|f| f.code == "DEF-001"));
        assert_eq!(project.feature("FEAT-002").unwrap().code, "DEF-001");
        let r = resolution_of(&store, &fresh);
        assert_eq!(r.verdict, Answer::Confirmed);
        assert_eq!(r.made, "POST /projects/demo/recode");
        assert_eq!(r.origin, "monitor");
        let log = crate::coderepo::git(&dir, &["log", "-1", "--format=%B"]).unwrap();
        assert!(
            log.contains("recode 2 items to their kinds' prefixes"),
            "{log}"
        );
        assert!(log.contains("kanbanr:DEF-001"), "{log}");
        // Applied: no plan is left to prepare.
        let mut again = body();
        again["origin"] = Value::String("conversation".into());
        assert!(prepare(&store, "demo", &again, None).is_err());
    }

    /// FTR-006 R-3: a prepared system baseline carries the project's one target, reads open while
    /// the baseline waits, confirms into the acceptance route as the person with `prepared` set,
    /// and reads stale once a pinned source changes after it was prepared (or once the baseline
    /// is accepted some other way). Claude is refused the acceptance itself.
    #[test]
    fn a_prepared_system_baseline_confirms_into_the_acceptance_route_and_goes_stale_when_a_source_changes()
     {
        use crate::catalog::{Catalog, Level, Row, Source as CatSource, SourceKind};
        let (store, dir, _code) = board_with_item(false);
        // path-compare: ok, the L-41 guard: the scratch folder is built from the same unresolved temp_dir()
        assert!(store.data_dir().starts_with(std::env::temp_dir()));
        let body = |note: &str| {
            serde_json::json!({"kind": "system-baseline", "fields": {"note": note},
                "sources": [{"label": "the context doc", "url": "doc:architecture/context.md"}]})
        };
        // No baseline yet: nothing to prepare.
        let mut b = body("agreed in the call");
        b["origin"] = Value::String("conversation".into());
        let e = prepare(&store, "demo", &b, None).unwrap_err().to_string();
        assert!(e.contains("catalog baseline init"), "{e}");
        crate::catalog::save(
            &store,
            "demo",
            &Catalog {
                schema: crate::catalog::SCHEMA,
                rows: vec![Row {
                    id: "context".into(),
                    title: "context".into(),
                    answers: vec!["what".into()],
                    for_: vec!["architect".into()],
                    level: Level::System,
                    source: CatSource {
                        kind: SourceKind::Written,
                        path: "architecture/context.md".into(),
                        ..CatSource::default()
                    },
                    ..Row::default()
                }],
                ..Catalog::default()
            },
        )
        .unwrap();
        crate::systembaseline::init(&store, "demo").unwrap();
        // The doc is missing: the baseline cannot be accepted, so it is not prepared either.
        let e = prepare(&store, "demo", &b, None).unwrap_err().to_string();
        assert!(e.contains("context"), "{e}");
        store
            .write_doc(
                "demo",
                "architecture/context.md",
                "# Context\n\nThe system.\n",
            )
            .unwrap();
        // A wrong target is refused; the right one is the default.
        let mut wrong = body("x");
        wrong["origin"] = Value::String("conversation".into());
        wrong["subject"] = serde_json::json!({"target": "elsewhere"});
        assert!(prepare(&store, "demo", &wrong, None).is_err());

        let id = prepare_as_claude(&store, body("agreed in the call"));
        let view = list(&store, "demo", &ListQuery::default(), None).unwrap();
        assert_eq!(view[0].state, State::Open, "{view:#?}");
        assert_eq!(view[0].record.subject.target, "system-baseline");
        assert_eq!(view[0].page, "review");
        assert!(
            view[0]
                .command
                .starts_with("kanbanr catalog baseline accept --note"),
            "{}",
            view[0].command
        );
        // Preparing changed nothing the gates read.
        let st = crate::systembaseline::state(&store, &store.load("demo").unwrap(), None).unwrap();
        assert_eq!(st.kind, crate::systembaseline::StateKind::Awaiting);
        assert_eq!(view[0].record.rev, st.pins_rev);

        // A pinned source changes after it was prepared: the record is stale and cannot be
        // confirmed; a fresh one supersedes it and confirms.
        store
            .write_doc(
                "demo",
                "architecture/context.md",
                "# Context\n\nThe system, changed.\n",
            )
            .unwrap();
        let all = ListQuery {
            all: true,
            ..Default::default()
        };
        let v = list(&store, "demo", &all, None).unwrap();
        assert_eq!(v[0].state, State::Stale, "{v:#?}");
        assert!(
            v[0].stale_why.contains("pinned source changed"),
            "{}",
            v[0].stale_why
        );
        assert!(confirm(&store, &dir, &id, serde_json::json!({"by": "Ada L"})).is_err());

        let fresh = prepare_as_claude(&store, body("agreed again"));
        // Claude cannot confirm it, nor accept the baseline itself.
        assert!(
            apply(
                &store,
                &dir,
                "POST",
                &format!("/projects/demo/prepared/{fresh}/confirm"),
                serde_json::json!({"by": "Ada L"}),
                crate::origin::Origin::Conversation,
            )
            .is_err()
        );
        assert!(
            apply(
                &store,
                &dir,
                "POST",
                "/projects/demo/catalog/baseline/accept",
                serde_json::json!({"by": "Claude"}),
                crate::origin::Origin::Conversation,
            )
            .is_err()
        );
        assert!(
            crate::systembaseline::load(&store, "demo")
                .unwrap()
                .unwrap()
                .accepted
                .is_empty()
        );
        confirm(&store, &dir, &fresh, serde_json::json!({"by": "Ada L"})).unwrap();
        let file = crate::systembaseline::load(&store, "demo")
            .unwrap()
            .unwrap();
        assert_eq!(file.accepted.len(), 1);
        let a = &file.accepted[0];
        assert_eq!(
            (
                a.by.as_str(),
                a.origin.as_str(),
                a.prepared.as_str(),
                a.note.as_str()
            ),
            ("Ada L", "monitor", fresh.as_str(), "agreed again")
        );
        assert_eq!(a.pins.len(), 1);
        let r = resolution_of(&store, &fresh);
        assert_eq!(r.verdict, Answer::Confirmed);
        assert_eq!(r.made, "POST /projects/demo/catalog/baseline/accept");
        // Accepted as it stands: nothing is left to prepare.
        let e = prepare(
            &store,
            "demo",
            &{
                let mut b = body("again");
                b["origin"] = Value::String("conversation".into());
                b
            },
            None,
        )
        .unwrap_err()
        .to_string();
        assert!(e.contains("nothing to prepare"), "{e}");
    }

    /// FTR-037 R-5: records prepared together carry their batch; the listing shows it; one
    /// `POST …/prepared/batch/{batch}/confirm` as the person makes every record's verdict in one
    /// board commit and keeps each answer; `…/reject` turns them all down and records nothing; a
    /// record prepared alone is untouched by either; Claude cannot confirm a batch.
    #[test]
    fn a_batch_of_results_is_confirmed_or_rejected_at_once() {
        use crate::models::{Requirement, TestRef, TestState};
        let (store, dir, code) = board_with_item(false);
        // An item has at most one judgement test (FTR-039): each test is on an item of its own,
        // "one" on the board's item.
        let names = ["one", "two", "three", "alone"];
        let mut codes = std::collections::HashMap::new();
        for n in names {
            let item = if n == "one" {
                code.clone()
            } else {
                store
                    .add_feature("demo", &format!("Cart {n}"), "spec", "M", None)
                    .unwrap()
                    .code
            };
            store
                .set_feature_definition(
                    "demo",
                    &item,
                    Some(crate::models::FeatureDefinition {
                        statement: "Keep a cart".into(),
                        requirements: vec![Requirement {
                            id: "R-1".into(),
                            text: "x".into(),
                            tests: vec![TestRef {
                                name: format!("manual: check {n} reads clearly"),
                                kind: "manual".into(),
                                ..Default::default()
                            }],
                            ..Default::default()
                        }],
                        ..Default::default()
                    }),
                )
                .unwrap();
            // A manual check opens at the build stage (DEF-076).
            store.move_feature("demo", &item, "Scheduled").unwrap();
            codes.insert(n, item);
        }
        let body = |test: &str, batch: Option<&str>| {
            let mut b = serde_json::json!({"kind": "manual-test",
                "subject": {"item": codes[test], "requirement": "R-1", "test": format!("manual: check {test} reads clearly")},
                "fields": {"state": "green", "checked_rev": "abc1234"},
                "sources": [{"label": format!("walkthrough run togaf-1 step {test}")}]});
            if let Some(name) = batch {
                b["batch"] = Value::String(name.into());
            }
            b
        };
        let one = prepare_as_claude(&store, body("one", Some("togaf-1")));
        let two = prepare_as_claude(&store, body("two", Some("togaf-1")));
        let three = prepare_as_claude(&store, body("three", Some("agile-1")));
        let alone = prepare_as_claude(&store, body("alone", None));
        // A batch name is part of a route.
        let mut bad = body("one", Some("has space"));
        bad["origin"] = Value::String("conversation".into());
        assert!(prepare(&store, "demo", &bad, None).is_err());
        // The listing carries the batch.
        let views = list(&store, "demo", &ListQuery::default(), None).unwrap();
        let batch_of = |id: &str| {
            views
                .iter()
                .find(|v| v.record.id == id)
                .unwrap()
                .record
                .batch
                .clone()
        };
        assert_eq!(batch_of(&one).as_deref(), Some("togaf-1"));
        assert_eq!(batch_of(&two).as_deref(), Some("togaf-1"));
        assert_eq!(batch_of(&alone), None);
        assert_eq!(
            open_in_batch(&store, "demo", "togaf-1", None)
                .unwrap()
                .len(),
            2
        );
        // Claude cannot confirm a batch.
        assert!(
            apply(
                &store,
                &dir,
                "POST",
                "/projects/demo/prepared/batch/togaf-1/confirm",
                serde_json::json!({"by": "Ada L"}),
                crate::origin::Origin::Conversation,
            )
            .is_err()
        );
        let commits = || {
            let out = std::process::Command::new("git")
                .args(["log", "--oneline"])
                .current_dir(&dir)
                .output()
                .unwrap();
            String::from_utf8_lossy(&out.stdout).lines().count()
        };
        let before = commits();
        // The person confirms the batch with one click: every record's verdict, one commit.
        let out = apply(
            &store,
            &dir,
            "POST",
            "/projects/demo/prepared/batch/togaf-1/confirm",
            serde_json::json!({"by": "Ada L"}),
            crate::origin::Origin::Monitor,
        )
        .unwrap();
        assert_eq!(out["batch"], "togaf-1");
        let results = out["results"].as_array().unwrap();
        assert_eq!(results.len(), 2, "{out}");
        assert!(results.iter().all(|r| r["error"].is_null()), "{out}");
        assert!(results.iter().all(|r| r["verdict"] == "confirmed"));
        assert_eq!(
            commits(),
            before + 1,
            "one board commit for the whole batch"
        );
        let state_of = |name: &str| {
            let p = store.load("demo").unwrap();
            p.feature(&codes[name])
                .unwrap()
                .definition
                .as_ref()
                .unwrap()
                .requirements[0]
                .tests
                .iter()
                .find(|t| t.name == format!("manual: check {name} reads clearly"))
                .unwrap()
                .state
        };
        assert_eq!(state_of("one"), TestState::Green);
        assert_eq!(state_of("two"), TestState::Green);
        assert_eq!(state_of("three"), TestState::Planned, "another batch");
        assert_eq!(state_of("alone"), TestState::Planned, "prepared alone");
        for id in [&one, &two] {
            let a = resolution_of(&store, id);
            assert_eq!(a.verdict, Answer::Confirmed);
            assert_eq!(a.by, "Ada L");
            assert!(
                a.made.starts_with("PUT /projects/demo/features/"),
                "{}",
                a.made
            );
        }
        let kept = crate::manual::results(&store, "demo", None).unwrap();
        assert_eq!(kept.len(), 2);
        assert!(
            kept.iter()
                .all(|k| k.origin == "monitor" && k.by == "Ada L")
        );
        // An answered batch is gone; confirming it again finds nothing.
        assert!(
            apply(
                &store,
                &dir,
                "POST",
                "/projects/demo/prepared/batch/togaf-1/confirm",
                serde_json::json!({"by": "Ada L"}),
                crate::origin::Origin::Monitor,
            )
            .is_err()
        );
        // The other batch is rejected at once: answers kept, nothing recorded.
        let out = apply(
            &store,
            &dir,
            "POST",
            "/projects/demo/prepared/batch/agile-1/reject",
            serde_json::json!({"by": "Ada L", "reason": "the run was not representative"}),
            crate::origin::Origin::Monitor,
        )
        .unwrap();
        assert_eq!(out["results"].as_array().unwrap().len(), 1);
        let a = resolution_of(&store, &three);
        assert_eq!(
            (a.verdict, a.reason.as_str()),
            (Answer::Rejected, "the run was not representative")
        );
        assert_eq!(state_of("three"), TestState::Planned);
        // The record prepared alone still waits, for its own button.
        let views = list(&store, "demo", &ListQuery::default(), None).unwrap();
        assert_eq!(
            views
                .iter()
                .map(|v| v.record.id.as_str())
                .collect::<Vec<_>>(),
            [alone.as_str()]
        );
    }

    /// FTR-055 R-2: two ratifications prepared with one batch are confirmed in one action: the
    /// person's `POST …/prepared/batch/{batch}/confirm` ratifies both items in one board commit and
    /// resolves both records; Claude's confirmation of the batch is refused.
    #[test]
    fn a_batch_of_ratifications_is_confirmed_in_one_action() {
        // Two items, each started unapproved: each has an open bypass to ratify.
        let (store, dir, first) = board_with_item(true);
        let second = store
            .add_feature("demo", "Till", "spec", "M", None)
            .unwrap()
            .code;
        store
            .set_feature_definition(
                "demo",
                &second,
                Some(crate::models::FeatureDefinition {
                    statement: "Take the money".into(),
                    started_unapproved: "urgent".into(),
                    ..Default::default()
                }),
            )
            .unwrap();
        let ratify = |code: &str| {
            prepare_as_claude(
                &store,
                serde_json::json!({"kind": "ratification", "subject": {"item": code},
                                   "fields": {"reason": "built in the outage"},
                                   "sources": [{"label": "what the person said"}],
                                   "batch": "ratify-1"}),
            )
        };
        let ids = [ratify(&first), ratify(&second)];
        assert_eq!(
            open_in_batch(&store, "demo", "ratify-1", None)
                .unwrap()
                .len(),
            2
        );
        // Claude cannot confirm the batch.
        assert!(
            apply(
                &store,
                &dir,
                "POST",
                "/projects/demo/prepared/batch/ratify-1/confirm",
                serde_json::json!({"by": "Ada L"}),
                crate::origin::Origin::Conversation,
            )
            .is_err()
        );
        let commits = || {
            let out = std::process::Command::new("git")
                .args(["log", "--oneline"])
                .current_dir(&dir)
                .output()
                .unwrap();
            String::from_utf8_lossy(&out.stdout).lines().count()
        };
        let before = commits();
        let out = apply(
            &store,
            &dir,
            "POST",
            "/projects/demo/prepared/batch/ratify-1/confirm",
            serde_json::json!({"by": "Ada L"}),
            crate::origin::Origin::Monitor,
        )
        .unwrap();
        assert_eq!(out["batch"], "ratify-1");
        let results = out["results"].as_array().unwrap();
        assert_eq!(results.len(), 2, "{out}");
        assert!(results.iter().all(|r| r["error"].is_null()), "{out}");
        assert!(results.iter().all(|r| r["verdict"] == "confirmed"), "{out}");
        assert_eq!(
            commits(),
            before + 1,
            "one board commit for the whole batch"
        );
        let project = store.load("demo").unwrap();
        for code in [&first, &second] {
            let item = project.feature(code).unwrap();
            let last = item
                .definition
                .as_ref()
                .unwrap()
                .approvals
                .last()
                .unwrap_or_else(|| panic!("{code} not ratified"));
            assert_eq!(
                (
                    last.verdict.as_str(),
                    last.by.as_str(),
                    last.origin.as_str()
                ),
                ("ratified", "Ada L", "monitor")
            );
            assert!(
                !crate::doctor::awaiting_ratification(item),
                "{code} still waits"
            );
        }
        for id in &ids {
            let a = resolution_of(&store, id);
            assert_eq!((a.verdict, a.by.as_str()), (Answer::Confirmed, "Ada L"));
        }
        assert!(
            list(&store, "demo", &ListQuery::default(), None)
                .unwrap()
                .is_empty()
        );
    }

    /// DEF-076 R-2: a manual-test record is not prepared for an item before its build stage; at
    /// the build stage it is.
    #[test]
    fn a_manual_test_record_is_not_prepared_for_an_item_before_its_build_stage() {
        use crate::models::{Requirement, TestRef};
        let (store, _dir, code) = board_with_item(false);
        store
            .set_feature_definition(
                "demo",
                &code,
                Some(crate::models::FeatureDefinition {
                    statement: "Keep a cart".into(),
                    requirements: vec![Requirement {
                        id: "R-1".into(),
                        text: "x".into(),
                        tests: vec![TestRef {
                            name: "manual: the cart looks right".into(),
                            kind: "manual".into(),
                            ..Default::default()
                        }],
                        ..Default::default()
                    }],
                    ..Default::default()
                }),
            )
            .unwrap();
        let body = serde_json::json!({"kind": "manual-test",
            "subject": {"item": code, "requirement": "R-1", "test": "manual: the cart looks right"},
            "fields": {"state": "green", "checked_rev": "abc1234"},
            "sources": [{"label": "what the person said"}],
            "origin": "conversation"});
        // The default workflow builds at Scheduled; the item is at Planned.
        let refused = prepare(&store, "demo", &body, None)
            .unwrap_err()
            .to_string();
        assert!(
            refused.contains(&format!(
                "{code} is at Planned: its manual check opens at Scheduled, once the code it \
                 checks exists. Record it then."
            )),
            "{refused}"
        );
        assert!(
            list(&store, "demo", &ListQuery::default(), None)
                .unwrap()
                .is_empty()
        );
        store.move_feature("demo", &code, "Scheduled").unwrap();
        assert!(prepare(&store, "demo", &body, None).is_ok());
    }

    /// DEF-040 R-2: a result the person states in the conversation is prepared as a manual-test
    /// record, refused to confirm from the conversation, and confirmed from the monitor; the test
    /// takes the state, and the kept result names the person, the origin and the record.
    #[test]
    fn a_manual_result_stated_in_conversation_is_prepared_and_confirmed_by_the_person() {
        use crate::models::{Requirement, TestRef, TestState};
        let (store, dir, code) = board_with_item(false);
        store
            .set_feature_definition(
                "demo",
                &code,
                Some(crate::models::FeatureDefinition {
                    statement: "Keep a cart".into(),
                    requirements: vec![Requirement {
                        id: "R-1".into(),
                        text: "x".into(),
                        tests: vec![
                            TestRef {
                                name: "manual: the cart looks right".into(),
                                kind: "manual".into(),
                                ..Default::default()
                            },
                            TestRef {
                                name: "cart::unit".into(),
                                kind: "unit".into(),
                                ..Default::default()
                            },
                        ],
                        ..Default::default()
                    }],
                    ..Default::default()
                }),
            )
            .unwrap();
        // A manual check opens at the build stage (DEF-076).
        store.move_feature("demo", &code, "Scheduled").unwrap();
        let body = |test: &str, state: &str| {
            serde_json::json!({"kind": "manual-test",
                "subject": {"item": code, "requirement": "R-1", "test": test},
                "fields": {"state": state, "note": "on staging", "checked_rev": "abc1234"},
                "sources": [{"label": "what the person said", "url": ""}]})
        };
        // Only a manual test, and only passed or failed, is prepared.
        for bad in [
            body("cart::unit", "green"),
            body("manual: the cart looks right", "planned"),
        ] {
            let mut b = bad;
            b["origin"] = Value::String("conversation".into());
            assert!(prepare(&store, "demo", &b, None).is_err());
        }
        let id = prepare_as_claude(&store, body("manual: the cart looks right", "green"));
        let view = list(&store, "demo", &ListQuery::default(), None).unwrap();
        assert_eq!(view[0].state, State::Open);
        assert_eq!(view[0].record.rev, "abc1234");
        assert!(
            view[0].command.starts_with(&format!(
                "kanbanr test {code} R-1 'manual: the cart looks right' green"
            )),
            "{}",
            view[0].command
        );
        // Claude cannot confirm it; the person can.
        let by_claude = apply(
            &store,
            &dir,
            "POST",
            &format!("/projects/demo/prepared/{id}/confirm"),
            serde_json::json!({"by": "Ada L"}),
            crate::origin::Origin::Conversation,
        );
        assert!(by_claude.is_err());
        let state_of = || {
            let p = store.load("demo").unwrap();
            p.feature(&code)
                .unwrap()
                .definition
                .clone()
                .unwrap()
                .requirements[0]
                .tests[0]
                .state
        };
        assert_eq!(state_of(), TestState::Planned);
        confirm(&store, &dir, &id, serde_json::json!({"by": "Ada L"})).unwrap();
        assert_eq!(state_of(), TestState::Green);
        let kept = crate::manual::results(&store, "demo", Some(&code)).unwrap();
        assert_eq!(kept.len(), 1);
        let k = &kept[0];
        assert_eq!(
            (
                k.by.as_str(),
                k.origin.as_str(),
                k.state.as_str(),
                k.note.as_str()
            ),
            ("Ada L", "monitor", "green", "on staging")
        );
        assert_eq!(
            (k.prepared.as_str(), k.checked_rev.as_str()),
            (id.as_str(), "abc1234")
        );
        assert_eq!(resolution_of(&store, &id).verdict, Answer::Confirmed);
        // The decision is made: a second record for the same state is stale.
        let again = prepare_as_claude(&store, body("manual: the cart looks right", "green"));
        let v = list(
            &store,
            "demo",
            &ListQuery {
                all: true,
                ..Default::default()
            },
            None,
        )
        .unwrap();
        assert_eq!(
            v.iter().find(|x| x.record.id == again).unwrap().state,
            State::Stale
        );
    }

    /// DEF-113 R-6: a retirement is prepared with its reason, only for a check left on a shipped
    /// release, and confirmed by the person: the kept result is retired and the test's state stays.
    #[test]
    fn a_retirement_is_prepared_with_its_reason_and_confirmed_by_the_person() {
        use crate::models::{Requirement, TestRef, TestState};
        let (store, dir, shipped) = board_with_item(false);
        let mut c = store.load_meta("demo").unwrap().config.cadence;
        c.releases = true;
        store.set_cadence("demo", None, c).unwrap();
        crate::releases::add(&store, "demo", "v0.6.0", "", "").unwrap();
        crate::releases::add(&store, "demo", "v0.8.0", "", "").unwrap();
        let manual = |name: &str| {
            Some(crate::models::FeatureDefinition {
                statement: "Keep a cart".into(),
                requirements: vec![Requirement {
                    id: "R-1".into(),
                    text: "x".into(),
                    tests: vec![TestRef {
                        name: name.into(),
                        kind: "manual".into(),
                        ..Default::default()
                    }],
                    ..Default::default()
                }],
                ..Default::default()
            })
        };
        store
            .set_feature_definition("demo", &shipped, manual("manual: the cart looks right"))
            .unwrap();
        let open = store
            .add_feature("demo", "Till", "", "M", None)
            .unwrap()
            .code;
        store
            .set_feature_definition("demo", &open, manual("manual: the till looks right"))
            .unwrap();
        let second = store
            .add_feature("demo", "Till2", "", "M", None)
            .unwrap()
            .code;
        store
            .set_feature_definition("demo", &second, manual("manual: the till feels right"))
            .unwrap();
        crate::releases::plan(&store, "demo", "v0.6.0", &[shipped.clone(), second.clone()])
            .unwrap();
        crate::releases::plan(&store, "demo", "v0.8.0", std::slice::from_ref(&open)).unwrap();
        let file = store.project_dir("demo").join("releases.yaml");
        let mut all = crate::releases::load(&store, "demo").unwrap();
        for r in &mut all {
            if r.version == "v0.6.0" {
                r.state = crate::releases::ReleaseState::Shipped;
            }
        }
        std::fs::write(&file, crate::yaml::to_string(&all).unwrap()).unwrap();

        let body = |item: &str, test: &str, note: Option<&str>| {
            let mut fields = serde_json::json!({"state": "retired"});
            if let Some(n) = note {
                fields["note"] = Value::String(n.into());
            }
            serde_json::json!({"kind": "manual-test",
                "subject": {"item": item, "requirement": "R-1", "test": test},
                "fields": fields,
                "sources": [{"label": "conversation 17 Nov", "url": ""}],
                "origin": "conversation"})
        };
        let test = "manual: the cart looks right";
        // No reason, or an item that has not shipped, is refused.
        let no_note = prepare(&store, "demo", &body(&shipped, test, None), None)
            .unwrap_err()
            .to_string();
        assert!(
            no_note.contains("a retirement keeps its reason: pass --note"),
            "{no_note}"
        );
        let blank = prepare(&store, "demo", &body(&shipped, test, Some("  ")), None);
        assert!(blank.is_err());
        let unshipped = prepare(
            &store,
            "demo",
            &body(&open, "manual: the till looks right", Some("why")),
            None,
        )
        .unwrap_err()
        .to_string();
        assert!(unshipped.contains("which has not shipped"), "{unshipped}");
        // Passed and failed still say what they say.
        let mut bad = body(&shipped, test, Some("why"));
        bad["fields"]["state"] = Value::String("planned".into());
        assert!(prepare(&store, "demo", &bad, None).is_err());

        let id = prepare_as_claude(
            &store,
            body(&shipped, test, Some("shipped in v0.6.0; not judged")),
        );
        let view = list(&store, "demo", &ListQuery::default(), None).unwrap();
        assert_eq!(view[0].state, State::Open);
        // No terminal command: the person retires on the Review page.
        assert_eq!(view[0].command, "");
        let e = expand(
            &store,
            "demo",
            &id,
            &serde_json::json!({"by": "Ada L"}),
            crate::origin::Origin::Monitor,
        )
        .unwrap();
        assert_eq!(e.method, "POST");
        assert_eq!(
            e.path,
            format!(
                "/projects/demo/features/{shipped}/tests/R-1/manual%3A%20the%20cart%20looks%20right/retire"
            )
        );
        assert_eq!(e.body["note"], "shipped in v0.6.0; not judged");
        assert_eq!(e.body["prepared"], id.as_str());
        assert_eq!(e.body["by"], "Ada L");
        assert_eq!(e.resolution.made, format!("POST {}", e.path));
        // Claude cannot confirm it; the person can.
        let by_claude = apply(
            &store,
            &dir,
            "POST",
            &format!("/projects/demo/prepared/{id}/confirm"),
            serde_json::json!({"by": "Ada L"}),
            crate::origin::Origin::Conversation,
        );
        assert!(by_claude.is_err());
        confirm(&store, &dir, &id, serde_json::json!({"by": "Ada L"})).unwrap();
        let kept = crate::manual::results(&store, "demo", Some(&shipped)).unwrap();
        assert_eq!(kept.len(), 1);
        let k = &kept[0];
        assert_eq!(
            (
                k.state.as_str(),
                k.by.as_str(),
                k.origin.as_str(),
                k.note.as_str(),
                k.prepared.as_str()
            ),
            (
                "retired",
                "Ada L",
                "monitor",
                "shipped in v0.6.0; not judged",
                id.as_str()
            )
        );
        let state = store
            .load("demo")
            .unwrap()
            .feature(&shipped)
            .unwrap()
            .definition
            .clone()
            .unwrap()
            .requirements[0]
            .tests[0]
            .state;
        assert_eq!(state, TestState::Planned);
        assert_eq!(resolution_of(&store, &id).verdict, Answer::Confirmed);
        // A second record for the same check is stale.
        let again = prepare(&store, "demo", &body(&shipped, test, Some("again")), None)
            .unwrap_err()
            .to_string();
        assert!(again.contains("was retired by Ada L"), "{again}");
        // A record waiting on another check goes stale when that check is retired first.
        let later = prepare_as_claude(
            &store,
            body(&second, "manual: the till feels right", Some("not judged")),
        );
        crate::manual::retire(
            &store,
            "demo",
            &crate::manual::ManualResult {
                code: second.clone(),
                requirement: "R-1".into(),
                test: "manual: the till feels right".into(),
                state: crate::manual::RETIRED.into(),
                by: "Ada L".into(),
                at: crate::now_rfc3339(),
                note: "retired on the terminal".into(),
                ..Default::default()
            },
        )
        .unwrap();
        let v = list(
            &store,
            "demo",
            &ListQuery {
                all: true,
                ..Default::default()
            },
            None,
        )
        .unwrap();
        let stale = v.iter().find(|x| x.record.id == later).unwrap();
        assert_eq!(stale.state, State::Stale);
        assert!(
            stale.stale_why.contains("was retired by Ada L"),
            "{}",
            stale.stale_why
        );
    }

    /// DEF-089 R-3: a manual-test record keeps the walkthrough check id it was prepared with; the
    /// person cannot edit it, and the confirmed verdict carries the checked revision and not the id.
    #[test]
    fn a_manual_test_record_carries_its_check_id() {
        use crate::models::{Requirement, TestRef};
        let (store, _dir, code) = board_with_item(false);
        store
            .set_feature_definition(
                "demo",
                &code,
                Some(crate::models::FeatureDefinition {
                    statement: "Keep a cart".into(),
                    requirements: vec![Requirement {
                        id: "R-1".into(),
                        text: "x".into(),
                        tests: vec![TestRef {
                            name: "manual: the cart looks right".into(),
                            kind: "manual".into(),
                            ..Default::default()
                        }],
                        ..Default::default()
                    }],
                    ..Default::default()
                }),
            )
            .unwrap();
        store.move_feature("demo", &code, "Scheduled").unwrap();
        let sha = "0123456789abcdef0123456789abcdef01234567";
        let id = prepare_as_claude(
            &store,
            serde_json::json!({"kind": "manual-test",
                "subject": {"item": code, "requirement": "R-1", "test": "manual: the cart looks right"},
                "fields": {"state": "green", "check": "MT-6", "checked_rev": sha},
                "sources": [{"label": "walkthrough run b1 step 6.20a, check MT-6"}]}),
        );
        let view = list(&store, "demo", &ListQuery::default(), None).unwrap();
        let rec = &view.iter().find(|v| v.record.id == id).unwrap().record;
        assert_eq!(rec.fields["check"], Value::String("MT-6".into()));
        assert_eq!(rec.fields["checked_rev"], Value::String(sha.into()));
        // The check id is not the person's to change.
        let refused = expand(
            &store,
            "demo",
            &id,
            &serde_json::json!({"by": "Ada L", "edits": {"check": "MT-7"}}),
            crate::origin::Origin::Monitor,
        )
        .expect_err("an edit of the check id is refused")
        .to_string();
        assert!(
            refused.contains("'check' is not a field the person can change"),
            "{refused}"
        );
        // The verdict names the revision, not the check id.
        let e = expand(
            &store,
            "demo",
            &id,
            &serde_json::json!({"by": "Ada L"}),
            crate::origin::Origin::Monitor,
        )
        .unwrap();
        assert_eq!(e.body["checked_rev"], Value::String(sha.into()));
        assert!(e.body.get("check").is_none(), "{}", e.body);
    }

    /// FTR-034 R-3: confirming a prepared sign-off, ratification and gate result makes the same
    /// record its verdict route makes, as the person, from the monitor.
    #[test]
    fn confirming_each_kind_makes_the_same_record_as_its_verdict_route() {
        let (store, dir, code) = board_with_item(true);
        let signoff = prepare_as_claude(
            &store,
            serde_json::json!({"kind": "signoff", "subject": {"item": code, "signoff": "design-review"},
                               "fields": {"note": "held on Tuesday", "doc": "minutes/tuesday.md"},
                               "sources": [{"label": "minutes", "url": "doc:minutes/tuesday.md"}]}),
        );
        let ratify = prepare_as_claude(
            &store,
            serde_json::json!({"kind": "ratification", "subject": {"item": code},
                               "fields": {"reason": "built in the outage"},
                               "sources": [{"label": "what the person said"}]}),
        );
        let gate = prepared_gate(&store, &dir);
        let rev = store
            .load("demo")
            .unwrap()
            .feature(&code)
            .unwrap()
            .definition
            .clone()
            .unwrap()
            .content_rev();

        let out = confirm(
            &store,
            &dir,
            &signoff,
            serde_json::json!({"by": "Ada L", "rev": rev}),
        )
        .unwrap();
        assert_eq!(out["prepared"], Value::String(signoff.clone()));
        let item = store.load("demo").unwrap().feature(&code).unwrap().clone();
        let s = item.signoff_current("design-review").unwrap();
        assert_eq!(
            (
                s.by.as_str(),
                s.note.as_str(),
                s.doc.as_str(),
                s.origin.as_str()
            ),
            ("Ada L", "held on Tuesday", "minutes/tuesday.md", "monitor")
        );
        let a = resolution_of(&store, &signoff);
        assert_eq!(
            (a.verdict, a.made.as_str()),
            (
                Answer::Confirmed,
                format!("POST /projects/demo/features/{code}/signoff/design-review").as_str()
            )
        );

        confirm(
            &store,
            &dir,
            &ratify,
            serde_json::json!({"by": "Ada L", "rev": rev}),
        )
        .unwrap();
        let def = store
            .load("demo")
            .unwrap()
            .feature(&code)
            .unwrap()
            .definition
            .clone()
            .unwrap();
        let last = def.approvals.last().unwrap();
        assert_eq!(
            (
                last.verdict.as_str(),
                last.by.as_str(),
                last.origin.as_str()
            ),
            ("ratified", "Ada L", "monitor")
        );

        confirm(&store, &dir, &gate, serde_json::json!({"by": "Ada L"})).unwrap();
        let results = crate::gates::results(&store, "demo", None).unwrap();
        assert_eq!(results.len(), 1);
        let g = &results[0];
        assert_eq!(
            (
                g.name.as_str(),
                g.commit.as_str(),
                g.passed,
                g.by.as_str(),
                g.url.as_str(),
                g.origin.as_str()
            ),
            (
                "ci",
                SHA,
                true,
                "Ada L",
                "https://ci.example/run/4512",
                "monitor"
            )
        );
        assert_eq!(g.note, "all 412 tests passed");
        // Each is answered now, and asked for no more.
        assert!(
            list(&store, "demo", &ListQuery::default(), None)
                .unwrap()
                .is_empty()
        );
        let again = confirm(&store, &dir, &gate, serde_json::json!({"by": "Ada L"})).unwrap_err();
        assert!(
            again.to_string().contains("already confirmed by Ada L"),
            "{again}"
        );
        // A pin the verdict route checks still holds: a stale `rev` is that route's refusal.
        let (store, dir, code) = board_with_item(false);
        let s2 = prepare_as_claude(
            &store,
            serde_json::json!({"kind": "signoff", "subject": {"item": code, "signoff": "design-review"},
                               "sources": [{"label": "the conversation"}]}),
        );
        let e = confirm(
            &store,
            &dir,
            &s2,
            serde_json::json!({"by": "Ada L", "rev": "not-it"}),
        )
        .unwrap_err();
        assert!(e.to_string().contains("changed after it was shown"), "{e}");
        assert!(
            !store
                .project_dir("demo")
                .join(format!("prepared/{s2}.resolved.yaml"))
                .exists()
        );
    }

    /// FTR-034 R-3: only the kind's editable fields can be changed, each to a value of its type,
    /// and each change is kept beside what was prepared; the prepared file is never rewritten.
    #[test]
    fn only_a_kinds_editable_fields_can_be_changed_and_each_change_is_kept() {
        let (store, dir, _) = board_with_item(false);
        let id = prepared_gate(&store, &dir);
        let file = store
            .project_dir("demo")
            .join(format!("prepared/{id}.yaml"));
        let before = std::fs::read(&file).unwrap();
        for (edits, words) in [
            (
                serde_json::json!({"commit": SHA}),
                "'commit' is not a field",
            ),
            (
                serde_json::json!({"gate": "smoke"}),
                "'gate' is not a field",
            ),
            (serde_json::json!({"passed": "no"}), "true or false"),
        ] {
            let e = confirm(
                &store,
                &dir,
                &id,
                serde_json::json!({"by": "Ada L", "edits": edits}),
            )
            .unwrap_err();
            assert!(e.to_string().contains(words), "{e}");
        }
        assert!(
            crate::gates::results(&store, "demo", None)
                .unwrap()
                .is_empty()
        );
        confirm(
            &store,
            &dir,
            &id,
            serde_json::json!({"by": "Ada L", "edits": {
                "note": "all 412 tests passed; checked the smoke run too",
                "url": "https://ci.example/run/4512",
            }}),
        )
        .unwrap();
        assert_eq!(
            std::fs::read(&file).unwrap(),
            before,
            "the prepared file was rewritten"
        );
        let a = resolution_of(&store, &id);
        assert_eq!(a.changed.len(), 1, "{:?}", a.changed);
        assert_eq!(a.changed[0].field, "note");
        assert_eq!(
            a.changed[0].prepared,
            Value::String("all 412 tests passed".into())
        );
        assert_eq!(
            a.changed[0].confirmed,
            Value::String("all 412 tests passed; checked the smoke run too".into())
        );
        let g = &crate::gates::results(&store, "demo", None).unwrap()[0];
        assert_eq!(g.note, "all 412 tests passed; checked the smoke run too");
    }

    /// FTR-034 R-3: rejecting keeps the record and the reason, and makes no verdict.
    #[test]
    fn rejecting_keeps_the_record_and_makes_no_verdict() {
        let (store, dir, _) = board_with_item(false);
        let id = prepared_gate(&store, &dir);
        let out = apply(
            &store,
            &dir,
            "POST",
            &format!("/projects/demo/prepared/{id}/reject"),
            serde_json::json!({"by": "Ada L", "reason": "that run was on another branch"}),
            crate::origin::Origin::Monitor,
        )
        .unwrap();
        assert_eq!(out["verdict"], "rejected");
        let a = resolution_of(&store, &id);
        assert_eq!(
            (
                a.by.as_str(),
                a.origin.as_str(),
                a.reason.as_str(),
                a.made.as_str()
            ),
            ("Ada L", "monitor", "that run was on another branch", "")
        );
        assert!(
            store
                .project_dir("demo")
                .join(format!("prepared/{id}.yaml"))
                .exists()
        );
        assert!(
            crate::gates::results(&store, "demo", None)
                .unwrap()
                .is_empty()
        );
        let all = list(
            &store,
            "demo",
            &ListQuery {
                all: true,
                ..Default::default()
            },
            None,
        )
        .unwrap();
        assert_eq!(all[0].state, State::Rejected);
        // A reason is optional; an answered record is not answered twice.
        let e = apply(
            &store,
            &dir,
            "POST",
            &format!("/projects/demo/prepared/{id}/reject"),
            serde_json::json!({"by": "Ada L"}),
            crate::origin::Origin::Monitor,
        )
        .unwrap_err();
        assert!(e.to_string().contains("already rejected"), "{e}");
        let id2 = prepared_gate(&store, &dir);
        apply(
            &store,
            &dir,
            "POST",
            &format!("/projects/demo/prepared/{id2}/reject"),
            serde_json::json!({"by": "Ada L"}),
            crate::origin::Origin::Terminal,
        )
        .unwrap();
    }

    // ---- DEF-039: Claude settles the texts to check -----------------------------------------

    fn settle_body(code: &str, target: &str, outcome: &str) -> Value {
        let mut fields = serde_json::json!({"outcome": outcome});
        if outcome == "confirmed" {
            fields["why"] =
                "the --since flag is still described as a date, as the code reads it".into();
        } else {
            fields["correction"] = "DEF-040".into();
        }
        serde_json::json!({
            "kind": "text-check",
            "subject": {"item": code, "target": target},
            "fields": fields,
            "origin": "conversation",
        })
    }

    /// DEF-039 R-2: Claude's settlement records which (still right, with why, or a correction),
    /// by whom, at which revision, and what it covers.
    #[test]
    fn claude_settling_a_text_records_which_by_whom_and_at_which_revision() {
        let (store, _d, code, repo) = crate::tests::drift_board();
        let flags = crate::docdrift::flags_for_item(&store, "demo", &code, &repo).unwrap();
        assert_eq!(flags.len(), 1);
        let got = prepare(
            &store,
            "demo",
            &settle_body(&code, "doc:design/data.md", "confirmed"),
            Some(&repo),
        )
        .unwrap();
        assert_eq!(got.kind, "text-check");
        assert_eq!(got.by, "Claude");
        assert_eq!(got.origin, "conversation");
        assert_eq!(got.fields["outcome"], "confirmed");
        assert!(got.fields["why"].as_str().unwrap().contains("--since"));
        assert_eq!(got.rev, flags[0].commits[0].sha);
        assert_eq!(
            got.fields["covers"]["text_changed_at"],
            flags[0].target_changed_at.as_str()
        );
        assert_eq!(
            got.fields["covers"]["commits"][0],
            flags[0].commits[0].sha.as_str()
        );
        assert!(got.sources.iter().any(|s| s.url == "doc:design/data.md"));
        assert!(got.sources.iter().any(|s| s.url.starts_with("commit:")));
        assert!(settles(&got, &flags[0]));
        let open = settlements(&store, "demo", &code).unwrap();
        assert_eq!(open.len(), 1);
        assert_eq!(open[0].id, got.id);
        // A correction names an item on the board; a confirmation needs its why.
        let mut fix = settle_body(&code, "doc:design/data.md", "corrected");
        fix["fields"]["correction"] = code.as_str().into();
        let fixed = prepare(&store, "demo", &fix, Some(&repo)).unwrap();
        assert_eq!(fixed.fields["correction"], code.as_str());
        assert_eq!(settlements(&store, "demo", &code).unwrap()[0].id, fixed.id);
        let mut bad = settle_body(&code, "doc:design/data.md", "corrected");
        bad["fields"]["correction"] = "DEF-999".into();
        let e = prepare(&store, "demo", &bad, Some(&repo))
            .unwrap_err()
            .to_string();
        assert!(e.contains("not an item on the board"), "{e}");
        let mut bad = settle_body(&code, "doc:design/data.md", "confirmed");
        bad["fields"].as_object_mut().unwrap().remove("why");
        let e = prepare(&store, "demo", &bad, Some(&repo))
            .unwrap_err()
            .to_string();
        assert!(e.contains("needs 'why'"), "{e}");
    }

    /// DEF-039 R-2: only a flagged text can be settled, and only with the code repository.
    #[test]
    fn a_text_not_flagged_cannot_be_settled() {
        let (store, _d, code, repo) = crate::tests::drift_board();
        let e = prepare(
            &store,
            "demo",
            &settle_body(&code, "doc:design/other.md", "confirmed"),
            Some(&repo),
        )
        .unwrap_err()
        .to_string();
        assert!(e.contains("is not flagged"), "{e}");
        let e = prepare(
            &store,
            "demo",
            &settle_body(&code, "doc:design/data.md", "confirmed"),
            None,
        )
        .unwrap_err()
        .to_string();
        assert!(e.contains("needs the code repository"), "{e}");
        assert!(settlements(&store, "demo", &code).unwrap().is_empty());
    }

    /// DEF-039 R-2: a settlement covers the commits seen; a new commit naming the text again
    /// puts the text back among those left.
    #[test]
    fn a_settlement_stops_covering_a_flag_when_a_new_commit_names_it() {
        use crate::docdrift::testkit::code_commit;
        let (store, _d, code, repo) = crate::tests::drift_board();
        let got = prepare(
            &store,
            "demo",
            &settle_body(&code, "doc:design/data.md", "confirmed"),
            Some(&repo),
        )
        .unwrap();
        code_commit(
            &repo,
            "src/b.rs",
            "let b = \"--since\";\n",
            &format!("again\n\nRefs: kanbanr:{code}"),
            "2099-01-02T00:00:00+00:00",
        );
        let flags = crate::docdrift::flags_for_item(&store, "demo", &code, &repo).unwrap();
        assert_eq!(flags.len(), 1);
        assert!(flags[0].commits.len() >= 2, "{:?}", flags[0].commits);
        assert!(!settles(&got, &flags[0]));
    }

    /// Edit the flagged doc and commit it to the board at `when` (after the change at 2099-01-01).
    fn edit_doc(store: &Store, board: &std::path::Path, text: &str, when: &str) {
        use crate::docdrift::testkit::git_env;
        store.write_doc("demo", "design/data.md", text).unwrap();
        git_env(board, &["add", "-A"], None);
        git_env(board, &["commit", "-q", "-m", "edit doc"], Some(when));
    }

    /// DEF-050 R-1: a settlement covers the edits it saw; a later edit opens the flag again.
    #[test]
    fn a_settlement_covers_the_edits_it_saw_and_a_later_edit_reopens_the_flag() {
        let (store, d, code, repo) = crate::tests::drift_board();
        edit_doc(
            &store,
            &d.path,
            &format!("---\nitems: [{code}]\n---\n\n# Data\n\nRun with --since, reworded.\n"),
            "2099-06-01T00:00:00+00:00",
        );
        let flags = crate::docdrift::flags_for_item(&store, "demo", &code, &repo).unwrap();
        assert_eq!(flags.len(), 1, "{flags:?}");
        assert_eq!(flags[0].edits.len(), 1, "{:?}", flags[0].edits);
        let got = prepare(
            &store,
            "demo",
            &settle_body(&code, "doc:design/data.md", "confirmed"),
            Some(&repo),
        )
        .unwrap();
        assert_eq!(
            got.fields["covers"]["edits"][0],
            flags[0].edits[0].sha.as_str()
        );
        assert!(settles(&got, &flags[0]));
        let checked = checked_of(&got, &flags[0]);
        assert_eq!(checked.edits, vec![flags[0].edits[0].sha.clone()]);
        edit_doc(
            &store,
            &d.path,
            &format!("---\nitems: [{code}]\n---\n\n# Data\n\nRun with --since, reworded again.\n"),
            "2099-07-01T00:00:00+00:00",
        );
        let later = crate::docdrift::flags_for_item(&store, "demo", &code, &repo).unwrap();
        assert_eq!(later.len(), 1, "{later:?}");
        assert_eq!(later[0].edits.len(), 2);
        assert!(!settles(&got, &later[0]));
    }

    /// DEF-050 R-1: a settlement made before edits were recorded still covers a flag with none.
    #[test]
    fn a_settlement_made_before_this_version_covers_a_flag_with_no_edits() {
        let (store, d, code, repo) = crate::tests::drift_board();
        let mut got = prepare(
            &store,
            "demo",
            &settle_body(&code, "doc:design/data.md", "confirmed"),
            Some(&repo),
        )
        .unwrap();
        got.fields["covers"]
            .as_object_mut()
            .unwrap()
            .remove("edits");
        let flags = crate::docdrift::flags_for_item(&store, "demo", &code, &repo).unwrap();
        assert!(flags[0].edits.is_empty());
        assert!(settles(&got, &flags[0]));
        assert!(checked_of(&got, &flags[0]).edits.is_empty());
        edit_doc(
            &store,
            &d.path,
            &format!("---\nitems: [{code}]\n---\n\n# Data\n\nRun with --since, edited.\n"),
            "2099-06-01T00:00:00+00:00",
        );
        let edited = crate::docdrift::flags_for_item(&store, "demo", &code, &repo).unwrap();
        assert_eq!(edited[0].edits.len(), 1);
        assert!(!settles(&got, &edited[0]));
    }

    // ---- DEF-102: a text check covers the text ------------------------------------------------

    /// Commit everything on the board at `when` (before the code change of 2099-01-01).
    fn commit_board(board: &std::path::Path, msg: &str, when: &str) {
        use crate::docdrift::testkit::git_env;
        git_env(board, &["add", "-A"], None);
        git_env(board, &["commit", "-q", "-m", msg], Some(when));
    }

    /// `drift_board`, plus an item whose spec names `--since` and links the changed item, so that
    /// the item's text is flagged. The store, the folder, the changed item, the code repository,
    /// the flagged item, and its target key. The folder is removed when the first part drops.
    #[allow(clippy::type_complexity)]
    fn item_drift_board() -> (
        (Box<dyn std::any::Any>, PathBuf),
        Store,
        String,
        PathBuf,
        String,
        String,
    ) {
        let (store, d, code, repo) = crate::tests::drift_board();
        let board = d.path.clone();
        let other = store
            .add_feature(
                "demo",
                "Other",
                &format!("Run with --since, as [{code}](/p/demo/feature/{code}) reads it.\n"),
                "M",
                None,
            )
            .unwrap()
            .code;
        commit_board(&board, "other", "2098-01-01T00:00:00+00:00");
        let target = format!("item:{other}");
        ((Box::new(d), board), store, code, repo, other, target)
    }

    fn item_flag(
        store: &Store,
        code: &str,
        repo: &std::path::Path,
        target: &str,
    ) -> crate::docdrift::Flag {
        crate::docdrift::flags_for_item(store, "demo", code, repo)
            .unwrap()
            .into_iter()
            .find(|f| f.target.key() == target)
            .unwrap_or_else(|| panic!("{target} is flagged"))
    }

    /// A task write and a test-result write on the target item, each committed.
    fn task_and_test_writes(store: &Store, board: &std::path::Path, other: &str) {
        let list = store.add_todo_list("demo", other, "work", None).unwrap();
        store
            .add_task(
                "demo",
                other,
                &list.code,
                "one",
                None,
                &crate::store::TaskFields::default(),
            )
            .unwrap();
        store
            .set_task_state(
                "demo",
                other,
                &list.code,
                "T1",
                crate::models::TaskState::InProgress,
            )
            .unwrap();
        commit_board(board, "update task T1", "2098-02-01T00:00:00+00:00");
        let def: crate::models::FeatureDefinition = crate::yaml::from_str(
            "statement: s\nrequirements:\n  - kind: functional\n    text: THE SYSTEM SHALL x.\n    \
             tests:\n      - name: t::x\n        kind: unit\n        state: planned\n",
        )
        .unwrap();
        store
            .set_feature_definition("demo", other, Some(def))
            .unwrap();
        store
            .set_test_state(
                "demo",
                other,
                "R-1",
                "t::x",
                crate::models::TestState::Green,
                None,
            )
            .unwrap();
        commit_board(board, "test t::x is now green", "2098-03-01T00:00:00+00:00");
    }

    /// DEF-102 R-8: task and test writes on the target item leave its text check settling.
    #[test]
    fn a_text_check_still_settles_after_a_task_or_test_write_on_its_target() {
        let (d, store, code, repo, other, target) = item_drift_board();
        let got = prepare(
            &store,
            "demo",
            &settle_body(&code, &target, "confirmed"),
            Some(&repo),
        )
        .unwrap();
        assert!(settles(&got, &item_flag(&store, &code, &repo, &target)));
        task_and_test_writes(&store, &d.1, &other);
        let flag = item_flag(&store, &code, &repo, &target);
        assert!(
            settles(&got, &flag),
            "covers {:?}, flag {}",
            got.fields["covers"],
            flag.target_changed_at
        );
    }

    /// DEF-102 R-8: an edit of the target's text makes its check lapse.
    #[test]
    fn a_text_check_lapses_when_its_target_text_changes() {
        let (d, store, code, repo, other, target) = item_drift_board();
        let got = prepare(
            &store,
            "demo",
            &settle_body(&code, &target, "confirmed"),
            Some(&repo),
        )
        .unwrap();
        store
            .edit_feature(
                "demo",
                &other,
                None,
                Some(format!(
                    "Run with --since, reworded, as [{code}](/p/demo/feature/{code}) reads it.\n"
                )),
                None,
                None,
            )
            .unwrap();
        commit_board(&d.1, "edit the spec", "2098-02-01T00:00:00+00:00");
        assert!(!settles(&got, &item_flag(&store, &code, &repo, &target)));
    }

    /// DEF-102 R-8: a status move of the target (its YAML and spec renamed) leaves its check
    /// settling.
    #[test]
    fn a_text_check_still_settles_after_its_target_item_moves() {
        let (d, store, code, repo, other, target) = item_drift_board();
        let def: crate::models::FeatureDefinition = crate::yaml::from_str(
            "statement: s\nrequirements:\n  - kind: functional\n    text: THE SYSTEM SHALL x.\n",
        )
        .unwrap();
        store
            .set_feature_definition("demo", &other, Some(def))
            .unwrap();
        store.approve_feature("demo", &other, "Ada").unwrap();
        commit_board(&d.1, "approve", "2098-01-10T00:00:00+00:00");
        let got = prepare(
            &store,
            "demo",
            &settle_body(&code, &target, "confirmed"),
            Some(&repo),
        )
        .unwrap();
        let spec_of = |store: &Store| {
            let f = store.load("demo").unwrap().feature(&other).unwrap().clone();
            store
                .feature_path("demo", &f.status, &f.code)
                .parent()
                .unwrap()
                .join("features-spec")
                .join(format!("{other}.md"))
        };
        let spec_before = spec_of(&store);
        assert!(spec_before.is_file(), "{spec_before:?}");
        store.move_feature("demo", &other, "Scheduled").unwrap();
        let spec_after = spec_of(&store);
        assert_ne!(spec_before, spec_after, "the spec moved with the item");
        assert!(spec_after.is_file());
        commit_board(&d.1, "move", "2098-02-01T00:00:00+00:00");
        assert!(settles(&got, &item_flag(&store, &code, &repo, &target)));
    }

    /// DEF-102 R-9: a record made before text hashes (its time from the YAML or the spec, the
    /// newer) settles after a task write on its target, and stops settling after a spec edit.
    #[test]
    fn a_record_made_before_text_hashes_settles_while_the_text_is_unchanged() {
        let (d, store, code, repo, other, target) = item_drift_board();
        let mut got = prepare(
            &store,
            "demo",
            &settle_body(&code, &target, "confirmed"),
            Some(&repo),
        )
        .unwrap();
        let covers = got.fields["covers"].as_object_mut().unwrap();
        covers.remove("text_hash");
        covers.insert(
            "text_changed_at".into(),
            Value::String("2098-01-01T00:00:00+00:00".into()),
        );
        task_and_test_writes(&store, &d.1, &other);
        assert!(settles(&got, &item_flag(&store, &code, &repo, &target)));
        store
            .edit_feature(
                "demo",
                &other,
                None,
                Some(format!(
                    "Run with --since, reworded, as [{code}](/p/demo/feature/{code}) reads it.\n"
                )),
                None,
                None,
            )
            .unwrap();
        commit_board(&d.1, "edit the spec", "2098-04-01T00:00:00+00:00");
        assert!(!settles(&got, &item_flag(&store, &code, &repo, &target)));
    }

    // ---- DEF-095: a prepared gate result no stage asks for -----------------------------------

    /// A board in releases whose production stage asks for `ci` through `gate_passed`, with v1
    /// added, beside a scratch code repository whose `release/v1` is one commit past `main`. The
    /// store, its folder, the repository, and the shas of `main` and of `release/v1`'s tip.
    fn release_board(tag: &str) -> (Store, PathBuf, PathBuf, String, String) {
        let (store, dir) = scratch();
        let cadence: crate::config::Cadence = crate::yaml::from_str(
            "releases: true\nrelease_stages: [candidate, main, production]\nrelease_gates:\n  \
             candidate: {}\n  main: { requires: [items_finished], on_enter: [move_main] }\n  \
             production: { requires: [main_at_release, pushed, gate_passed], on_enter: [tag] }\n\
             commit_gates: [ci]\n",
        )
        .unwrap();
        store.set_cadence("demo", None, cadence).unwrap();
        let stored = store.load("demo").unwrap().config.cadence;
        assert_eq!(stored.stages_asking_gate("ci"), ["production"]);
        crate::releases::add(&store, "demo", "v1", "", "").unwrap();
        let repo = crate::coderepo::tests::scratch_repo(&format!("def095-{tag}"));
        let base = crate::coderepo::rev_parse(&repo, "main").unwrap();
        crate::coderepo::git(&repo, &["checkout", "-q", "-b", "release/v1"]).unwrap();
        crate::coderepo::tests::commit_file(&repo, "fix", "fixed\n", "fix on the release");
        crate::coderepo::git(&repo, &["checkout", "-q", "main"]).unwrap();
        let tip = crate::coderepo::rev_parse(&repo, "release/v1").unwrap();
        (store, dir, repo, base, tip)
    }

    /// A prepared gate result for `gate` on `commit`, written at `at`; its id.
    fn gate_on(store: &Store, gate: &str, commit: &str, at: &str) -> String {
        let mut r = gate_record(at);
        r.subject.gate = gate.into();
        r.subject.commit = commit.into();
        r.rev = commit.into();
        let path = write_record(store, "demo", &r).unwrap();
        path.file_stem().unwrap().to_string_lossy().to_string()
    }

    fn every(
        store: &Store,
        release: Option<&str>,
        repo: Option<&std::path::Path>,
    ) -> Vec<PreparedView> {
        list(
            store,
            "demo",
            &ListQuery {
                all: true,
                release: release.map(str::to_string),
                ..Default::default()
            },
            repo,
        )
        .unwrap()
    }

    /// DEF-095 R-2: a gate result's view names the release its commit belongs to (the branch tip,
    /// else a branch that contains it, else the tag commit) and the stages that ask for its gate;
    /// `list`'s release filter finds it by that release.
    #[test]
    fn a_gate_result_is_listed_with_its_release_and_the_stages_that_ask_for_it() {
        let (store, _dir, repo, base, tip) = release_board("listed");
        let ci = gate_on(&store, "ci", &tip, "2026-11-16T10:00:00Z");
        let local = gate_on(&store, "local", &tip, "2026-11-16T10:01:00Z");
        let older = gate_on(&store, "ci", &base, "2026-11-16T10:02:00Z");
        let view = |views: &[PreparedView], id: &str| {
            views.iter().find(|v| v.record.id == id).cloned().unwrap()
        };
        let views = every(&store, None, Some(&repo));
        let v = view(&views, &ci);
        assert_eq!(v.release, "v1", "{v:#?}");
        assert_eq!(v.required_by, ["production"]);
        let v = view(&views, &local);
        assert_eq!(v.release, "v1");
        assert!(v.required_by.is_empty(), "{v:#?}");
        // A commit the branch contains belongs to the release too.
        assert_eq!(view(&views, &older).release, "v1");
        // The release filter matches the derived release.
        let mut ids: Vec<String> = every(&store, Some("v1"), Some(&repo))
            .into_iter()
            .map(|v| v.record.id)
            .collect();
        ids.sort();
        let mut want = vec![ci.clone(), local.clone(), older.clone()];
        want.sort();
        assert_eq!(ids, want);
        assert!(every(&store, Some("v2"), Some(&repo)).is_empty());
        // The open listing serializes both fields; an empty one is left out.
        let json = serde_json::to_value(view(&views, &local)).unwrap();
        assert_eq!(json["release"], "v1");
        assert!(json.get("required_by").is_none(), "{json}");
        // Without a repository only the tag commit names a release.
        assert_eq!(view(&every(&store, None, None), &ci).release, "");
        let path = store.project_dir("demo").join("releases.yaml");
        let mut releases = crate::releases::load(&store, "demo").unwrap();
        releases[0].tag_commit = tip.clone();
        std::fs::write(&path, crate::yaml::to_string(&releases).unwrap()).unwrap();
        let none = every(&store, None, None);
        assert_eq!(view(&none, &ci).release, "v1");
        assert_eq!(view(&none, &older).release, "");
        // A promotion's view carries its own release.
        let mut promo = gate_record("2026-11-16T10:03:00Z");
        promo.kind = "promotion".into();
        promo.subject = Subject {
            release: "v1".into(),
            stage: "main".into(),
            ..Default::default()
        };
        promo.fields = Map::new();
        let promo = write_record(&store, "demo", &promo).unwrap();
        let promo = promo.file_stem().unwrap().to_string_lossy().to_string();
        let v = view(&every(&store, None, None), &promo);
        assert_eq!(v.release, "v1");
        assert!(v.required_by.is_empty());
    }

    /// DEF-095 R-1, R-4: preparing a gate result for a gate no release stage asks for is recorded
    /// and answered with a warning naming each stage and what it requires; a gate a stage asks for
    /// gets no warning.
    #[test]
    fn preparing_a_gate_no_stage_asks_for_warns_and_names_the_stages() {
        let (store, dir, _repo, _base, tip) = release_board("warns");
        crate::git::ensure_repo_as(&dir, Some(("Ada L", "ada@example.com")));
        let post = |gate: &str| {
            apply(
                &store,
                &dir,
                "POST",
                "/projects/demo/prepared",
                serde_json::json!({
                    "kind": "gate-result",
                    "subject": {"gate": gate, "commit": tip},
                    "fields": {"passed": true},
                    "sources": [{"label": "make ci on the release tip"}],
                    "origin": "conversation",
                }),
                crate::origin::Origin::Conversation,
            )
            .unwrap()
        };
        let out = post("local");
        let warning = out["warning"].as_str().unwrap_or_default();
        assert!(
            warning.starts_with("no release stage asks for gate local ("),
            "{out:#}"
        );
        for stage in [
            "candidate: nothing",
            "main: items_finished",
            "production: main_at_release, pushed, gate_passed",
            "Prepared, not required",
        ] {
            assert!(warning.contains(stage), "{stage}: {warning}");
        }
        // The record is written all the same (R-4).
        let id = out["id"].as_str().unwrap();
        assert!(
            store
                .project_dir("demo")
                .join(format!("prepared/{id}.yaml"))
                .is_file()
        );
        // A gate a stage asks for: no warning.
        let out = post("ci");
        assert!(out.get("warning").is_none(), "{out:#}");
        assert_ne!(out["id"].as_str().unwrap(), id);
    }

    /// The view of record `id` among every record.
    fn view_of(store: &Store, id: &str, repo: Option<&std::path::Path>) -> PreparedView {
        every(store, None, repo)
            .into_iter()
            .find(|v| v.record.id == id)
            .unwrap()
    }

    /// DEF-095 R-3: a gate result prepared before its release was cut reads as stale, saying so;
    /// one prepared after the cut is not made stale by that rule.
    #[test]
    fn a_gate_result_from_before_the_cut_reads_as_stale() {
        let (store, _dir, _repo, _base, tip) = release_board("cut");
        let before = gate_on(&store, "local", &tip, "2026-11-16T10:00:00Z");
        let after = gate_on(&store, "local", &tip, "2026-11-16T12:00:00Z");
        let path = store.project_dir("demo").join("releases.yaml");
        let mut releases = crate::releases::load(&store, "demo").unwrap();
        releases[0].tag_commit = tip.clone();
        std::fs::write(&path, crate::yaml::to_string(&releases).unwrap()).unwrap();
        // Tagged, not yet cut: both wait.
        assert_eq!(view_of(&store, &before, None).state, State::Superseded);
        assert_eq!(view_of(&store, &after, None).state, State::Open);
        let before = gate_on(&store, "ci", &tip, "2026-11-16T10:00:00Z");
        assert_eq!(view_of(&store, &before, None).state, State::Open);
        releases[0].state = crate::releases::ReleaseState::Shipped;
        releases[0].shipped_at = "2026-11-16T11:00:00Z".into();
        std::fs::write(&path, crate::yaml::to_string(&releases).unwrap()).unwrap();
        let v = view_of(&store, &before, None);
        assert_eq!(v.state, State::Stale, "{v:#?}");
        assert!(
            v.stale_why.contains("v1 was cut on 2026-11-16"),
            "{}",
            v.stale_why
        );
        assert_eq!(v.release, "v1");
        let v = view_of(&store, &after, None);
        assert_eq!(v.state, State::Open, "{v:#?}");
        // The open listing leaves the stale one out.
        let open = list(&store, "demo", &ListQuery::default(), None).unwrap();
        assert_eq!(
            open.iter()
                .map(|v| v.record.id.as_str())
                .collect::<Vec<_>>(),
            [after.as_str()]
        );
    }

    /// DEF-095 R-3: a gate result for a commit its release branch has moved past reads as stale;
    /// without a repository nothing can say so, and it stays open.
    #[test]
    fn a_gate_result_for_a_commit_the_branch_moved_past_reads_as_stale() {
        let (store, _dir, repo, _base, tip) = release_board("moved");
        let id = gate_on(&store, "local", &tip, "2026-11-16T10:00:00Z");
        assert_eq!(view_of(&store, &id, Some(&repo)).state, State::Open);
        crate::coderepo::git(&repo, &["checkout", "-q", "release/v1"]).unwrap();
        crate::coderepo::tests::commit_file(&repo, "fix2", "again\n", "another fix");
        crate::coderepo::git(&repo, &["checkout", "-q", "main"]).unwrap();
        let v = view_of(&store, &id, Some(&repo));
        assert_eq!(v.state, State::Stale, "{v:#?}");
        let sha7: String = tip.chars().take(7).collect();
        assert!(
            v.stale_why
                .contains(&format!("release/v1 has moved past {sha7}")),
            "{}",
            v.stale_why
        );
        assert_eq!(view_of(&store, &id, None).state, State::Open);
    }

    /// DEF-106 R-7: judging every record of a board loads the board once, however many manual
    /// tests wait.
    #[test]
    fn judging_every_record_loads_the_board_once() {
        use crate::models::{Requirement, TestRef};
        let (store, dir, first) = board_with_item(false);
        let mut subjects = vec![(first, "manual: check 1 reads clearly".to_string())];
        for n in 2..=4 {
            let code = store
                .add_feature("demo", &format!("Cart {n}"), "spec", "M", None)
                .unwrap()
                .code;
            subjects.push((code, format!("manual: check {n} reads clearly")));
        }
        for (code, name) in &subjects {
            store
                .set_feature_definition(
                    "demo",
                    code,
                    Some(crate::models::FeatureDefinition {
                        statement: "Keep a cart".into(),
                        requirements: vec![Requirement {
                            id: "R-1".into(),
                            text: "x".into(),
                            tests: vec![TestRef {
                                name: name.clone(),
                                kind: "manual".into(),
                                ..Default::default()
                            }],
                            ..Default::default()
                        }],
                        ..Default::default()
                    }),
                )
                .unwrap();
            // A manual check opens at the build stage (DEF-076).
            store.move_feature("demo", code, "Scheduled").unwrap();
            prepare_as_claude(
                &store,
                serde_json::json!({"kind": "manual-test",
                    "subject": {"item": code, "requirement": "R-1", "test": name},
                    "fields": {"state": "green", "checked_rev": "abc1234"},
                    "sources": [{"label": "what the person said"}]}),
            );
        }
        let before = store.loads();
        let views = standing(&store, "demo", None).unwrap();
        assert_eq!(views.len(), subjects.len());
        assert!(views.iter().all(|v| v.state == State::Open), "{views:?}");
        assert_eq!(
            store.loads() - before,
            1,
            "one load of the board for {} records",
            subjects.len()
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
