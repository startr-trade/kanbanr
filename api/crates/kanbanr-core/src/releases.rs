//! Releases: planned up front, cut from finished work (FEAT-120).
//!
//! Only for projects that switch them on (`cadence.releases`, FEAT-121). A release is planned —
//! items are assigned to it as they are to a sprint — and **cut**: its planned items that are
//! finished ship, its release notes are written from their definitions, and what did not make it
//! is carried to the next planned release. Feedback afterwards points back at the version
//! (`feature add --found-in <version>`).
//!
//! A release also has a **stage** (FEAT-183): one of `cadence.release_stages`, by default
//! `candidate → test → staging → production`, with each move recorded. `promote` moves it; the
//! first stage makes the release branch in the code repository, the last is the cut.
//!
//! Stored in `projects/<id>/releases.yaml`; notes go to the board doc `releases/<version>.md`.

use crate::coderepo;
use crate::config::Cadence;
use crate::error::{CoreError, Result};
use crate::models::{Extra, FeatureItem, TestState};
use crate::releasegates::{ReleaseAction, ReleaseCheck};
use crate::store::{Capability, Project, Store};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

const RELEASES_FILE: &str = "releases.yaml";

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum ReleaseState {
    #[default]
    Planned,
    Shipped,
}

/// A planned item that did not ship, and where it went.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(
    feature = "schema",
    derive(schemars::JsonSchema),
    schemars(rename = "ReleaseCarry")
)]
pub struct Carry {
    pub code: String,
    /// The release it moved to, or `unplanned`.
    pub to: String,
    /// Why it did not ship.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub why: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Release {
    pub version: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    /// Target date, `YYYY-MM-DD`.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub target: String,
    #[serde(default)]
    pub state: ReleaseState,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub shipped_at: String,
    /// What shipped in it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub shipped: Vec<String>,
    /// The board doc holding its release notes.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub notes_doc: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub carried: Vec<Carry>,
    /// Where the release is now, from `cadence.release_stages` (FEAT-183). Empty until first
    /// promoted: a release added before stages existed reads as "not yet a candidate".
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub stage: String,
    /// Every stage change, oldest first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stages: Vec<StageChange>,
    /// The code branch, set when promoted to the first stage (`release/<V>`).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub branch: String,
    /// The branch was adopted, not made: it existed already at the tip of the line kanbanr would
    /// have made it from (DEF-071). `release undo` keeps an adopted branch.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub branch_adopted: bool,
    /// The cut release this patches (FEAT-184); empty for an ordinary release.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub parent: String,
    /// When the stage holding the tag action was entered (FTR-026), RFC 3339. A release that is
    /// tagged and still `Planned` is waiting for the stages after the tag.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub tagged_at: String,
    /// The full sha the tag names (FTR-026).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub tag_commit: String,
    /// The patch release that replaced this one after its tag's CI run failed (FTR-026). The tag
    /// stays in git; the release never ships.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub superseded_by: String,
    /// What the cut saved of katalogr's views of the docs, or why it saved nothing (FTR-016). Empty
    /// on a release cut before this existed, or one never tagged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snapshot: Option<crate::katalogr::snapshot::ReleaseSnapshot>,
    /// Who cut the release, and from where (DEF-028). Empty on a release cut before origin existed.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub shipped_by: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub shipped_origin: String,
    /// The repository path the release's notes were first written to, already expanded (DEF-036).
    /// Set once; empty on a release whose notes were written before it was recorded.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub notes_path: String,
    /// When the onboarding import recorded this release from history (FTR-131); `shipped_at` is
    /// then its original date. Absent on every release made on the board.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub recorded_at: String,
    /// The tag the release shipped under, as recorded from history (FTR-131).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub tag: String,
    /// Where a release recorded from history was recorded from (FTR-131): the same provenance an
    /// imported item keeps, `imported_at` the import's time and `key` `"{system}:{ref}"`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<crate::models::Source>,
    /// Keys this version does not know, kept and written back unchanged, so an older binary never
    /// deletes what a newer one recorded (as `Cadence` does, FEAT-151).
    #[serde(flatten, default, skip_serializing_if = "Extra::is_empty")]
    #[cfg_attr(feature = "schema", schemars(with = "crate::models::ExtraSchema"))]
    pub extra: Extra,
}

impl Release {
    /// Recorded from history by the onboarding import (FTR-131): shipped before the board
    /// existed, without passing through the release stages.
    pub fn from_history(&self) -> bool {
        !self.recorded_at.is_empty()
    }

    /// Tagged, not shipped, and not given up: the release waits for what its tag started
    /// (DEF-049). Derived from `tagged_at`, `state` and `superseded_by`; nothing more is stored.
    pub fn waits_on_tag(&self) -> bool {
        !self.tagged_at.is_empty()
            && self.state == ReleaseState::Planned
            && self.superseded_by.is_empty()
    }
}

/// One move of a release between stages: where to, who moved it, and when (FEAT-183). A move back
/// carries the reason it was made.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct StageChange {
    pub stage: String,
    pub by: String,
    pub at: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub reason: String,
    /// The item whose merge into the release's branch caused this change (DEF-031); empty for
    /// every other change.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub item: String,
    /// Where it was made: `monitor`, `conversation`, `terminal` or `delegated` (DEF-028). Empty on a
    /// record written before origin existed.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub origin: String,
    /// The requirements the person accepted shipping untested at the cut, as `CODE/R-n`
    /// (DEF-043). Empty on every other change.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub accepted_untested: Vec<String>,
    /// The stage this change undid (`kanbanr release undo`, DEF-034); empty on every other change.
    /// An older binary keeps it in `extra` and reads the change as a move back to `stage`.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub undoes: String,
    /// Keys this version does not know, kept and written back unchanged (FEAT-151).
    #[serde(flatten, default, skip_serializing_if = "Extra::is_empty")]
    #[cfg_attr(feature = "schema", schemars(with = "crate::models::ExtraSchema"))]
    pub extra: Extra,
}

/// A release with what it holds and how much of that is finished, as the monitor shows it
/// (FEAT-138). Derived, never stored.
#[derive(Debug, Clone, Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ReleaseReport {
    #[serde(flatten)]
    pub release: Release,
    /// Planned into it, or shipped in it.
    pub items: Vec<String>,
    /// How many of `items` are finished, by the same rule as the sprint's: an end status, or a stage
    /// marked `done` (FEAT-137). The page used to keep its own copy of the rule, counting only the
    /// end status — a Done item in a planned scrum release read as unfinished.
    pub finished: usize,
    /// For a patch: what its parent shipped, which the patch keeps (FEAT-184).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub included: Vec<String>,
}

/// A release version as it sorts (DEF-034): its numeric parts, then its pre-release. Ordering:
/// `parts` as numbers, then a release above its pre-releases (1.0.0 is newer than 1.0.0-rc.1),
/// then pre-releases by text. A version that does not parse has no parts and sorts below every
/// one that does.
#[derive(Debug, Clone)]
pub struct VersionKey {
    parts: Vec<u64>,
    pre: Option<String>,
}

impl Ord for VersionKey {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        use std::cmp::Ordering;
        match (self.parts.is_empty(), other.parts.is_empty()) {
            (true, true) => Ordering::Equal,
            (true, false) => Ordering::Less,
            (false, true) => Ordering::Greater,
            (false, false) => {
                self.parts
                    .cmp(&other.parts)
                    .then_with(|| match (&self.pre, &other.pre) {
                        (None, None) => Ordering::Equal,
                        (None, Some(_)) => Ordering::Greater,
                        (Some(_), None) => Ordering::Less,
                        (Some(a), Some(b)) => a.cmp(b),
                    })
            }
        }
    }
}

impl PartialOrd for VersionKey {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl PartialEq for VersionKey {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == std::cmp::Ordering::Equal
    }
}

impl Eq for VersionKey {}

/// The sort key of a version or tag (DEF-034): a leading `v`/`V` is dropped; the part before the
/// first `-` is split on `.`, and every part must be an unsigned integer, at least two of them,
/// else the key has no parts; the text after the first `-` is the pre-release.
pub fn version_key(version: &str) -> VersionKey {
    let v = version.trim();
    let v = v
        .strip_prefix('v')
        .or_else(|| v.strip_prefix('V'))
        .unwrap_or(v);
    let (core, pre) = match v.split_once('-') {
        Some((core, pre)) => (core, Some(pre.to_string())),
        None => (v, None),
    };
    let parts: Option<Vec<u64>> = core.split('.').map(|p| p.parse::<u64>().ok()).collect();
    let parts = parts.filter(|p| p.len() >= 2).unwrap_or_default();
    VersionKey { parts, pre }
}

/// Releases newest first by version (DEF-034), the one order the page, `release list` and the API
/// show. Stable: a version that does not parse keeps its insertion order, after the rest.
pub fn newest_first(releases: &mut [ReleaseReport]) {
    releases.sort_by_cached_key(|r| std::cmp::Reverse(version_key(&r.release.version)));
}

/// Every release, reported, newest first by version (DEF-034). `releases.yaml` keeps the order
/// they were added in.
pub fn report_all(store: &Store, id: &str) -> Result<Vec<ReleaseReport>> {
    let project = store.load_meta(id)?;
    let all = load(store, id)?;
    let mut reports: Vec<ReleaseReport> = all
        .clone()
        .into_iter()
        .map(|release| {
            let items: Vec<&crate::FeatureItem> = project
                .features
                .iter()
                .filter(|f| {
                    f.release.as_deref() == Some(release.version.as_str())
                        || release.shipped.iter().any(|c| f.answers_to(c))
                })
                .collect();
            let finished = items
                .iter()
                .filter(|f| project.config.counts_as_done(&f.status))
                .count();
            let included = all
                .iter()
                .find(|r| !release.parent.is_empty() && r.version == release.parent)
                .map(|r| r.shipped.clone())
                .unwrap_or_default();
            ReleaseReport {
                items: items.iter().map(|f| f.code.clone()).collect(),
                finished,
                included,
                release,
            }
        })
        .collect();
    newest_first(&mut reports);
    Ok(reports)
}

/// The Releases page's tab a release falls in (FTR-041). The route names them `current`,
/// `planned` and `past`; the page labels `past` as Released.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "lowercase")]
pub enum Scope {
    /// At a stage and not yet shipped: a candidate, on main, tagged and waiting for its workflow
    /// (DEF-049), or a patch in progress.
    Current,
    /// Not yet at a stage.
    Planned,
    /// Shipped, or superseded by a patch.
    Past,
}

/// Which tab `r` is in (FTR-041): `Past` when shipped or superseded, else `Current` when it has a
/// stage, else `Planned`. A patch in progress has a stage (DEF-049), so it is `Current`.
pub fn scope_of(r: &Release) -> Scope {
    if r.state == ReleaseState::Shipped || !r.superseded_by.is_empty() {
        Scope::Past
    } else if !r.stage.is_empty() {
        Scope::Current
    } else {
        Scope::Planned
    }
}

/// How many releases each tab holds, and the tab the page opens on (FTR-041). Derived from
/// `releases.yaml` alone.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ReleasesSummary {
    pub current: usize,
    pub planned: usize,
    pub past: usize,
    /// `current` when any release is in flight, else `planned` when any is planned, else `past`.
    pub open: String,
}

/// The counts by [`scope_of`] (FTR-041). Reads the board's releases only: no item, no repository.
pub fn summary(store: &Store, id: &str) -> Result<ReleasesSummary> {
    if !store.project_exists(id) {
        return Err(CoreError::ProjectNotFound(id.to_string()));
    }
    let all = load(store, id)?;
    let count = |scope: Scope| all.iter().filter(|r| scope_of(r) == scope).count();
    let (current, planned, past) = (
        count(Scope::Current),
        count(Scope::Planned),
        count(Scope::Past),
    );
    let open = if current > 0 {
        "current"
    } else if planned > 0 {
        "planned"
    } else {
        "past"
    };
    Ok(ReleasesSummary {
        current,
        planned,
        past,
        open: open.to_string(),
    })
}

/// One tab's releases (FTR-041): [`report_all`] filtered by [`scope_of`], newest first by version
/// (DEF-034). Versions that do not parse keep their insertion order, after the rest.
pub fn slice(store: &Store, id: &str, scope: Scope) -> Result<Vec<ReleaseReport>> {
    let mut reports: Vec<ReleaseReport> = report_all(store, id)?
        .into_iter()
        .filter(|r| scope_of(&r.release) == scope)
        .collect();
    newest_first(&mut reports);
    Ok(reports)
}

/// One row of a release's item table (FTR-041). Derived, never stored.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ReleaseItemRow {
    pub code: String,
    pub title: String,
    pub kind: String,
    pub status: String,
    pub sprint: String,
    /// Tests named across the definition's requirements that are green.
    pub tests_green: usize,
    /// Every test named across the definition's requirements.
    pub tests_named: usize,
    /// `approved` (ratified counts), `lapsed`, `added` (approved, then only extended) or `none`.
    pub approval: String,
    /// `signed`, `lapsed`, or empty when never given (or withdrawn).
    pub design_review: String,
    /// `signed`, `lapsed`, or empty when never given (or withdrawn).
    pub docs_folded: String,
    /// The release a carried item moved to, or `unplanned`; empty for an item not carried.
    pub carried_to: String,
    /// An end status, or a stage marked `done` (FEAT-137), as [`ReleaseReport::finished`] counts.
    pub finished: bool,
}

/// The item table of release `version` (FTR-041), without the code repository: a docs-folded
/// sign-off is judged by the board alone. See [`items_table_in`].
pub fn items_table(store: &Store, id: &str, version: &str) -> Result<Vec<ReleaseItemRow>> {
    items_table_in(store, id, version, None)
}

/// [`items_table`] with the code repository, when the surface has one: a docs-folded sign-off
/// whose branch moved on reads `lapsed` (`docsbuilt::moved_on`, DEF-046). Rows are the release's
/// items as [`report_all`] lists them, then a patch's `included`, then its carried items, each code
/// once; a code no longer on the board is left out. An unknown version is a 404.
pub fn items_table_in(
    store: &Store,
    id: &str,
    version: &str,
    repo: Option<&Path>,
) -> Result<Vec<ReleaseItemRow>> {
    let project = store.load_meta(id)?;
    let all = load(store, id)?;
    let release = all
        .iter()
        .find(|r| r.version == version)
        .ok_or_else(|| CoreError::NoSuchRoute(format!("no release {version}")))?;
    // The same rule as `report_all`'s `items`, in board order.
    let mut codes: Vec<String> = project
        .features
        .iter()
        .filter(|f| {
            f.release.as_deref() == Some(release.version.as_str())
                || release.shipped.iter().any(|c| f.answers_to(c))
        })
        .map(|f| f.code.clone())
        .collect();
    let included = all
        .iter()
        .find(|r| !release.parent.is_empty() && r.version == release.parent)
        .map(|r| r.shipped.clone())
        .unwrap_or_default();
    for code in included
        .into_iter()
        .chain(release.carried.iter().map(|c| c.code.clone()))
    {
        if !codes.contains(&code) {
            codes.push(code);
        }
    }
    // Built only when a docs-folded sign-off pinned branches: the one judgement that reads git.
    let mut ctx: Option<crate::readiness::Context> = None;
    let mut rows = Vec::with_capacity(codes.len());
    for code in &codes {
        let Some(found) = project.features.iter().find(|f| &f.code == code) else {
            continue;
        };
        let def = found.definition.as_ref();
        // A sign-off that pinned the spec is judged against it (FTR-023); the meta load has none.
        let pinned = def.is_some_and(|d| {
            [crate::method::DESIGN_REVIEW, crate::method::DOCS_FOLDED]
                .iter()
                .any(|n| d.signoff_latest(n).is_some_and(|s| !s.spec_rev.is_empty()))
        });
        let mut item = found.clone();
        if pinned {
            item.specification = store.feature_spec(id, code)?;
        }
        let tests: Vec<&crate::models::TestRef> = def
            .map(|d| d.requirements.iter().flat_map(|r| &r.tests).collect())
            .unwrap_or_default();
        use crate::models::ApprovalState;
        let approval = match def.map(|d| d.approval_state()) {
            Some(ApprovalState::Current | ApprovalState::Ratified) => "approved",
            Some(ApprovalState::Lapsed) => "lapsed",
            Some(ApprovalState::Extended) => "added",
            Some(ApprovalState::Missing) | None => "none",
        };
        let design_review = signoff_pill(&item, crate::method::DESIGN_REVIEW, || false);
        let docs_folded = signoff_pill(&item, crate::method::DOCS_FOLDED, || {
            let ctx = ctx.get_or_insert_with(|| {
                crate::readiness::Context::load_in(store, id, &project.config, repo)
            });
            crate::docsbuilt::moved_on(&project, &item, ctx).is_some()
        });
        rows.push(ReleaseItemRow {
            code: item.code.clone(),
            title: item.title.clone(),
            kind: item.kind.clone().unwrap_or_default(),
            status: item.status.clone(),
            sprint: item.sprint.clone().unwrap_or_default(),
            tests_green: tests.iter().filter(|t| t.state == TestState::Green).count(),
            tests_named: tests.len(),
            approval: approval.to_string(),
            design_review: design_review.to_string(),
            docs_folded: docs_folded.to_string(),
            carried_to: release
                .carried
                .iter()
                .find(|c| &c.code == code)
                .map(|c| c.to.clone())
                .unwrap_or_default(),
            finished: project.config.counts_as_done(&item.status),
        });
    }
    Ok(rows)
}

/// A sign-off's pill (FTR-041): empty when the newest entry of `name` is missing or a withdrawal;
/// `lapsed` when it no longer covers the definition or the spec it pinned (FTR-023), or when
/// `moved` says its branch moved on; else `signed`.
fn signoff_pill(item: &FeatureItem, name: &str, moved: impl FnOnce() -> bool) -> &'static str {
    let given = item
        .definition
        .as_ref()
        .and_then(|d| d.signoff_latest(name))
        .is_some_and(|s| s.verdict.is_given());
    if !given {
        ""
    } else if item.signoff_current(name).is_none() || moved() {
        "lapsed"
    } else {
        "signed"
    }
}

fn path(store: &Store, id: &str) -> PathBuf {
    store.project_dir(id).join(RELEASES_FILE)
}

/// A project's releases, in the order they were added. None is a normal state.
pub fn load(store: &Store, id: &str) -> Result<Vec<Release>> {
    match std::fs::read_to_string(path(store, id)) {
        Ok(s) if !s.trim().is_empty() => Ok(crate::yaml::from_str(&s)?),
        _ => Ok(Vec::new()),
    }
}

/// Which release an item shipped in, or will (FTR-001). None when the project does not work in
/// releases. A release that shipped the item wins, the earliest one, so a patch's parent is named
/// rather than the patch that keeps it.
pub fn release_line(project: &Project, releases: &[Release], item: &FeatureItem) -> Option<String> {
    if !project.config.cadence.releases {
        return None;
    }
    if let Some(r) = releases
        .iter()
        .find(|r| r.shipped.iter().any(|c| item.answers_to(c)))
    {
        return Some(format!("Released in {}", r.version));
    }
    match item
        .release
        .as_deref()
        .and_then(|v| releases.iter().find(|r| r.version == v))
    {
        Some(r) if !r.superseded_by.is_empty() => {
            Some(format!("Superseded by {}", r.superseded_by))
        }
        Some(r) if !r.tagged_at.is_empty() => {
            Some(format!("Tagged in {}, not released yet", r.version))
        }
        Some(r) => Some(format!("Planned for {}, not released yet", r.version)),
        None => Some("Not in a release".to_string()),
    }
}

/// What starting a patch release from a failed tag did (FTR-026).
#[derive(Debug, Clone, Serialize)]
pub struct PatchFromTag {
    pub release: Release,
    /// The defect filed, carrying the failed run's link and the user's notes.
    pub defect: String,
    /// The items planned into the tagged release that moved into the patch, the defect first.
    pub planned: Vec<String>,
}

/// Start a patch release from a tag whose recorded result is failed (FTR-026): file a defect
/// carrying the failed run's link and the user's notes, plan it and the tagged release's items into
/// a new patch branched from the tag, and mark the tagged release as superseded by it (its tag
/// stays in the repository). Nothing is written unless the patch's branch is made; if a later
/// board write fails the patch is taken back.
#[allow(clippy::too_many_arguments)]
pub fn patch_from_failed_tag(
    store: &Store,
    id: &str,
    parent: &str,
    version: &str,
    by: &str,
    run_link: &str,
    notes: &str,
    repo: Option<&Path>,
    origin: &str,
) -> Result<PatchFromTag> {
    let project = cadence_on(store, id)?;
    let parent = parent.trim();
    let releases = load(store, id)?;
    let p = releases
        .iter()
        .find(|r| r.version == parent)
        .ok_or_else(|| CoreError::Unsupported(format!("no release {parent}")))?;
    if p.tagged_at.is_empty() || p.state == ReleaseState::Shipped || !p.superseded_by.is_empty() {
        return Err(CoreError::Unsupported(format!(
            "{parent} is not a tagged release waiting on its CI result, so there is no failed tag \
             to patch"
        )));
    }
    let failed = tag_result(store, id, &project.config.cadence, p)
        .and_then(|t| t.result)
        .filter(|r| !r.passed);
    let Some(failed) = failed else {
        return Err(CoreError::Unsupported(format!(
            "{parent}'s tag has no failed result recorded: record the failed run first \
             (kanbanr gate record <gate> --failed --commit <sha>)"
        )));
    };
    let link = if run_link.trim().is_empty() {
        failed.url.clone()
    } else {
        run_link.trim().to_string()
    };
    let moved: Vec<String> = {
        let mut codes: Vec<String> = project
            .features
            .iter()
            .filter(|f| f.release.as_deref() == Some(parent))
            .map(|f| f.code.clone())
            .collect();
        codes.sort();
        codes
    };
    let milestone = moved
        .first()
        .and_then(|c| project.features.iter().find(|f| f.code == *c))
        .map(|f| f.milestone.clone())
        .or_else(|| project.milestones.first().map(|m| m.code.clone()))
        .ok_or_else(|| {
            CoreError::Unsupported("the defect needs a milestone, and the project has none".into())
        })?;
    let patch = add_patch(store, id, version, "", "", parent, by, repo, origin)?;
    let undo = |store: &Store, e: CoreError| {
        let _ = remove_release(store, id, &patch.version);
        if let Some(repo) = repo {
            let _ = coderepo::delete_branch(repo, &format!("release/{}", patch.version));
        }
        e
    };
    let mut spec = format!("The CI run for the {parent} tag failed.\n");
    if !link.is_empty() {
        spec.push_str(&format!("\nRun: {link}\n"));
    }
    if !notes.trim().is_empty() {
        spec.push_str(&format!("\n{}\n", notes.trim()));
    }
    let defect = match store.add_feature_of_kind(
        id,
        &format!("Fix the failed CI run on {parent}"),
        &spec,
        &milestone,
        None,
        Some("defect"),
    ) {
        Ok(d) => d,
        Err(e) => return Err(undo(store, e)),
    };
    let mut planned = vec![defect.code.clone()];
    planned.extend(moved);
    for code in &planned {
        if let Err(e) = store.set_feature_release(id, code, Some(patch.version.clone())) {
            for c in planned.iter().skip(1) {
                let _ = store.set_feature_release(id, c, Some(parent.to_string()));
            }
            return Err(undo(store, e));
        }
    }
    let mut all = load(store, id)?;
    if let Some(r) = all.iter_mut().find(|r| r.version == parent) {
        r.superseded_by = patch.version.clone();
    }
    if let Err(e) = save(store, id, &all) {
        return Err(undo(store, e));
    }
    let release = load(store, id)?
        .into_iter()
        .find(|r| r.version == patch.version)
        .unwrap_or(patch);
    Ok(PatchFromTag {
        release,
        defect: defect.code,
        planned,
    })
}

fn remove_release(store: &Store, id: &str, version: &str) -> Result<()> {
    let mut all = load(store, id)?;
    all.retain(|r| r.version != version);
    save(store, id, &all)
}

pub(crate) fn save(store: &Store, id: &str, releases: &[Release]) -> Result<()> {
    crate::atomic::write(path(store, id), crate::yaml::to_string(releases)?)?;
    Ok(())
}

fn cadence_on(store: &Store, id: &str) -> Result<Project> {
    let project = store.load(id)?;
    Store::require_cadence(&project, Capability::Releases)?;
    Ok(project)
}

/// What the agent still prepares for a project's first release (DEF-056): the lines `release add`
/// says "next, for Claude". Empty for a later release, a patch, or when neither applies.
pub fn first_release_hints(config: &crate::ProjectConfig, releases: &[Release]) -> Vec<String> {
    if releases.iter().filter(|r| r.parent.is_empty()).count() != 1 {
        return Vec::new();
    }
    let mut hints = Vec::new();
    if config.cadence.release_prepare.writes_nothing() {
        hints.push(
            "no release files are configured: before Promote to candidate, propose them to the \
             person and run `kanbanr config release-prepare --notes <path with {version}> \
             --changelog CHANGELOG.md --version-file <manifest>`; the candidate drafts the \
             version, changelog and notes from it, and nothing without it"
                .to_string(),
        );
    }
    if config.cadence.has_ci {
        hints.push(
            "the project has CI: propose the pipeline item (CI stages, scanning, the release \
             workflow) planned into this release, before the cut"
                .to_string(),
        );
    }
    hints
}

/// Add a planned release.
pub fn add(store: &Store, id: &str, version: &str, target: &str, name: &str) -> Result<Release> {
    cadence_on(store, id)?;
    let version = version.trim();
    if version.is_empty() {
        return Err(CoreError::Unsupported(
            "a release needs a version (e.g. v1.2.0)".into(),
        ));
    }
    // `GET /projects/{p}/releases/summary` is the tab counts' route (FTR-041).
    if version == "summary" {
        return Err(CoreError::Unsupported(
            "a release cannot be called 'summary': the releases route uses that name".into(),
        ));
    }
    if !target.trim().is_empty() && crate::gantt::parse_ymd(target).is_none() {
        return Err(CoreError::Unsupported(format!(
            "'{target}' is not a date (YYYY-MM-DD)"
        )));
    }
    let mut releases = load(store, id)?;
    if releases.iter().any(|r| r.version == version) {
        return Err(CoreError::Unsupported(format!("{version} already exists")));
    }
    let release = Release {
        version: version.to_string(),
        name: name.trim().to_string(),
        target: target.trim().to_string(),
        ..Release::default()
    };
    releases.push(release.clone());
    save(store, id, &releases)?;
    Ok(release)
}

/// Record a release that shipped before the board existed (FTR-131): shipped on the bundle's
/// `shipped_at` under its tag, holding `codes`, stamped `recorded_at = now`, with no stage and no
/// stage history. Refused when the version exists, or when an item is not in a terminal status,
/// was not imported, or is already in a release. Each item's `release` is set; its `updated_at`
/// is left as its last original date. The caller writes `releases`.
pub(crate) fn record_from_history_on(
    releases: &mut Vec<Release>,
    project: &mut Project,
    pending: &mut crate::store::Pending,
    rec: &crate::batch::ReleaseRecord,
    codes: Vec<String>,
    now: &str,
) -> Result<Release> {
    let version = rec.version.trim();
    if version.is_empty() {
        return Err(CoreError::Unsupported(
            "a release needs a version (e.g. v1.2.0)".into(),
        ));
    }
    if version == "summary" {
        return Err(CoreError::Unsupported(
            "a release cannot be called 'summary': the releases route uses that name".into(),
        ));
    }
    if rec.tag.trim().is_empty() {
        return Err(CoreError::Unsupported(format!(
            "release {version}: a release recorded from history needs its tag"
        )));
    }
    if releases.iter().any(|r| r.version == version) {
        return Err(CoreError::Unsupported(format!("{version} already exists")));
    }
    let mut shipped: Vec<String> = Vec::new();
    for code in &codes {
        let f = project.feature(code)?;
        if !project.config.is_terminal(&f.status) {
            return Err(CoreError::Unsupported(format!(
                "release {version}: {} is in {}, not a terminal status",
                f.code, f.status
            )));
        }
        if !f.imported() {
            return Err(CoreError::Unsupported(format!(
                "release {version}: {} was not imported; only imported items ship in a release \
                 recorded from history",
                f.code
            )));
        }
        let in_release = f.release.clone().or_else(|| {
            releases
                .iter()
                .find(|r| r.shipped.contains(&f.code))
                .map(|r| r.version.clone())
        });
        if let Some(other) = in_release.filter(|r| !r.is_empty()) {
            return Err(CoreError::Unsupported(format!(
                "release {version}: {} is already in release {other}",
                f.code
            )));
        }
        if !shipped.contains(&f.code) {
            shipped.push(f.code.clone());
        }
    }
    for code in &shipped {
        let f = project.feature_mut(code)?;
        f.release = Some(version.to_string());
        pending.persist_features.insert(code.clone());
    }
    let release = Release {
        version: version.to_string(),
        name: rec.name.trim().to_string(),
        state: ReleaseState::Shipped,
        shipped_at: rec.shipped_at.clone(),
        shipped,
        tag_commit: rec.tag_commit.trim().to_string(),
        recorded_at: now.to_string(),
        tag: rec.tag.trim().to_string(),
        source: history_source(rec, now),
        ..Release::default()
    };
    releases.push(release.clone());
    Ok(release)
}

/// The provenance a release recorded from history keeps (FTR-131): the op's source, stamped with
/// the import's time, its key `"{system}:{ref}"` when not given.
pub(crate) fn history_source(
    rec: &crate::batch::ReleaseRecord,
    now: &str,
) -> Option<crate::models::Source> {
    rec.source.clone().map(|mut src| {
        if src.key.trim().is_empty() {
            src.key = src.derive_key(&rec.version);
        }
        if src.imported_at.trim().is_empty() {
            src.imported_at = now.to_string();
        }
        src
    })
}

/// Remove a release that holds nothing: planned, no stage, no branch, no notes, no patch of it and
/// no item planned into it. Anything else is a reference (an item's release, a branch, a stage
/// history), so it is refused and the reason named (FTR-022).
pub fn remove(store: &Store, id: &str, version: &str) -> Result<Release> {
    cadence_on(store, id)?;
    let mut releases = load(store, id)?;
    let at = releases
        .iter()
        .position(|r| r.version == version)
        .ok_or_else(|| CoreError::Unsupported(format!("no release {version}")))?;
    let r = &releases[at];
    let refuse = |why: String| {
        Err(CoreError::Unsupported(format!(
            "{version} cannot be removed: {why}; only an empty release that has not started is removed"
        )))
    };
    if r.state != ReleaseState::Planned {
        return refuse("it has shipped".into());
    }
    if !r.stage.is_empty() {
        return refuse(format!("it is at stage {}", r.stage));
    }
    if !r.branch.is_empty() {
        return refuse(format!("it has the branch {}", r.branch));
    }
    if !r.notes_doc.is_empty() {
        return refuse(format!("it has release notes ({})", r.notes_doc));
    }
    let patches: Vec<&str> = releases
        .iter()
        .filter(|o| o.parent == version)
        .map(|o| o.version.as_str())
        .collect();
    if !patches.is_empty() {
        return refuse(format!("{} patch it", patches.join(", ")));
    }
    let project = store.load_meta(id)?;
    let held: Vec<&str> = project
        .features
        .iter()
        .filter(|f| f.release.as_deref() == Some(version))
        .map(|f| f.code.as_str())
        .collect();
    if !held.is_empty() {
        let shown: Vec<&str> = held.iter().copied().take(10).collect();
        let more = held.len() - shown.len();
        return refuse(format!(
            "it holds {}{}",
            shown.join(", "),
            if more > 0 {
                format!(" and {more} more")
            } else {
                String::new()
            }
        ));
    }
    let removed = releases.remove(at);
    save(store, id, &releases)?;
    Ok(removed)
}

/// Add a patch of a cut release (FEAT-184): it records its parent, branches `release/<V>` from the
/// parent's tag, and starts at the first stage. Any cut release can be patched (Q1), an older
/// supported one included; the version is the user's to name.
#[allow(clippy::too_many_arguments)]
pub fn add_patch(
    store: &Store,
    id: &str,
    version: &str,
    target: &str,
    name: &str,
    parent: &str,
    by: &str,
    repo: Option<&Path>,
    origin: &str,
) -> Result<Release> {
    let project = cadence_on(store, id)?;
    let releases = load(store, id)?;
    let parent = parent.trim();
    let not_cut = || {
        CoreError::Unsupported(format!(
            "{parent} has not been cut (or has no tag), so there is nothing to patch"
        ))
    };
    let p = releases
        .iter()
        .find(|r| r.version == parent)
        .ok_or_else(not_cut)?;
    // A tag is a cut even before the release ships (FTR-026): a patch may start from it.
    if p.state != ReleaseState::Shipped && p.tagged_at.is_empty() {
        return Err(not_cut());
    }
    let first = project
        .config
        .cadence
        .stages()
        .first()
        .cloned()
        .unwrap_or_default();
    let repo = repo.ok_or_else(|| needs_repo(version, &first))?;
    if !coderepo::tag_exists(repo, parent) {
        return Err(not_cut());
    }
    let branch = format!("release/{}", version.trim());
    if coderepo::branch_exists(repo, &branch) {
        return Err(CoreError::Unsupported(format!(
            "{branch} already exists in {} — nothing was changed",
            repo.display()
        )));
    }
    // The board first refuses what it would (a duplicate version, a bad date), then the branch.
    let added = add(store, id, version, target, name)?;
    if let Err(e) = coderepo::create_branch_from(repo, &branch, &format!("refs/tags/{parent}")) {
        let mut all = load(store, id)?;
        all.retain(|r| r.version != added.version);
        save(store, id, &all)?;
        return Err(e);
    }
    let mut all = load(store, id)?;
    // The first stage's other actions run as they would on promotion (FEAT-212): a patch that
    // prepares itself commits its version, changelog and notes onto its branch now.
    let prepares = project
        .config
        .cadence
        .effective_release_gates()
        .first()
        .is_some_and(|(_, g)| g.on_enter.contains(&ReleaseAction::Prepare))
        && !project.config.cadence.release_prepare.writes_nothing();
    let mut prep_commit = None;
    if prepares {
        let undo_add = |all: &mut Vec<Release>| {
            let _ = coderepo::delete_branch(repo, &branch);
            all.retain(|r| r.version != added.version);
            let _ = save(store, id, all);
        };
        let index = all
            .iter()
            .position(|r| r.version == added.version)
            .ok_or_else(|| CoreError::Unsupported(format!("no release {version}")))?;
        all[index].parent = parent.to_string();
        let worked = coderepo::rev_parse(repo, &branch)
            .map_err(|e| e.to_string())
            .and_then(|tip| {
                work_prepare(
                    store,
                    id,
                    &project,
                    &all,
                    index,
                    repo,
                    &tip,
                    &branch,
                    &format!("kanbanr release add {version} --patch-of {parent}"),
                )
            });
        let made = match worked {
            Ok(w) if w.files.is_empty() => Ok(None),
            Ok(w) => coderepo::commit_files(repo, &branch, &w.files, &w.message).map(Some),
            Err(why) => Err(CoreError::Unsupported(format!(
                "{why} — nothing was changed"
            ))),
        };
        match made {
            Ok(m) => prep_commit = m,
            Err(e) => {
                undo_add(&mut all);
                return Err(e);
            }
        }
    }
    let r = all
        .iter_mut()
        .find(|r| r.version == added.version)
        .ok_or_else(|| CoreError::Unsupported(format!("no release {version}")))?;
    r.parent = parent.to_string();
    r.branch = branch.clone();
    r.stage = first.clone();
    r.stages.push(StageChange {
        stage: first,
        by: by.trim().to_string(),
        at: crate::now_rfc3339(),
        reason: "on creation, as a patch".to_string(),
        origin: origin.to_string(),
        ..Default::default()
    });
    let release = r.clone();
    if let Err(e) = save(store, id, &all) {
        if let Some((old, new)) = &prep_commit {
            let _ = coderepo::undo_commit(repo, &branch, old, new);
        }
        let _ = coderepo::delete_branch(repo, &branch);
        return Err(e);
    }
    Ok(release)
}

/// Plan items into a release.
pub fn plan(store: &Store, id: &str, version: &str, items: &[String]) -> Result<Release> {
    cadence_on(store, id)?;
    let releases = load(store, id)?;
    let release = releases
        .iter()
        .find(|r| r.version == version)
        .cloned()
        .ok_or_else(|| CoreError::Unsupported(format!("no release {version}")))?;
    if release.state == ReleaseState::Shipped {
        return Err(CoreError::Unsupported(format!(
            "{version} has shipped — plan into a coming release"
        )));
    }
    for item in items {
        store.set_feature_release(id, item, Some(version.to_string()))?;
    }
    Ok(release)
}

/// [`plan`], carrying out the person's planning decision `decision` (FTR-049). The decision must
/// be pending and name exactly this release and these items, checked before anything is written;
/// then the items are planned and the outcome `carried` is written, by `by` from `origin`, in the
/// same dispatch, so the change and its outcome land in one commit. If the outcome cannot be
/// written, the items' releases are put back and the error is returned.
pub fn plan_for_decision(
    store: &Store,
    id: &str,
    version: &str,
    items: &[String],
    decision: &str,
    by: &str,
    origin: &str,
) -> Result<Release> {
    use crate::planning;
    planning::check_carry(store, id, decision, planning::INTO_RELEASE, version, items)?;
    let before = planning::snapshot(store, id, items, |f| f.release.clone())?;
    let release = plan(store, id, version, items)
        .and_then(|release| {
            planning::carry(
                store,
                id,
                decision,
                planning::INTO_RELEASE,
                version,
                items,
                by,
                origin,
            )
            .map(|()| release)
        })
        .map_err(|e| {
            planning::restore(
                store,
                id,
                before,
                |f| f.release.clone(),
                Store::set_feature_release,
                e,
            )
        })?;
    Ok(release)
}

/// Whether an item can ship, and to which end status — or why not. It ships if it is already
/// finished, or if its work is done (every task complete) and the workflow allows it to an end
/// status whose gate it meets. A workflow that declares no gates holds it to what `finish` asks.
pub(crate) fn ship_to(
    project: &Project,
    charter: &crate::Charter,
    ctx: &crate::readiness::Context,
    f: &FeatureItem,
) -> std::result::Result<Option<String>, String> {
    let config = &project.config;
    let is_end = |s: &str| crate::graph::is_terminal_status(config, s) && !config.is_no_op(s);
    // An override Claude made ships only once the person ratifies it (DEF-043), finished or not.
    if let Some(t) = crate::readiness::open_overrides(f).first() {
        return Err(format!(
            "its override waits for the person to ratify on the Review page: {}",
            t.override_reason.as_deref().unwrap_or("").trim()
        ));
    }
    if is_end(&f.status) {
        return Ok(None); // already finished: it ships as it is
    }
    let open = f
        .todo_lists
        .iter()
        .flat_map(|l| &l.tasks)
        .filter(|t| t.state != crate::models::TaskState::Completed)
        .count();
    if open > 0 {
        return Err(format!("{open} task(s) still open"));
    }
    let Some(end) = config
        .statuses
        .iter()
        .find(|s| is_end(s) && config.transition_allowed_for(&f.status, s, f.kind.as_deref()))
    else {
        return Err(format!("not finished — it is at {}", f.status));
    };
    if !config.declares_gates() {
        let gaps = crate::readiness::evaluate(f, None, crate::readiness::CHECK);
        if let Some(first) = gaps.first() {
            return Err(first.message.clone());
        }
    }
    Store::check_gate(project, charter, ctx, &f.code, end, None).map_err(|e| e.to_string())?;
    Ok(Some(end.clone()))
}

/// An item planned into a release that has shipped and is not at an end status (DEF-029).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Stranded {
    pub code: String,
    pub release: String,
    /// The day the release shipped, `YYYY-MM-DD`.
    pub shipped_at: String,
    pub status: String,
    /// What holds it, in a sentence.
    pub why: String,
}

/// Items planned into a release that has shipped and are not at an end status, with what holds each.
/// An item the cut carried is planned into another release (or none), so it is not listed. Reads
/// only (ADR-0005).
pub fn stranded(
    project: &Project,
    charter: &crate::Charter,
    ctx: &crate::readiness::Context,
    releases: &[Release],
) -> Vec<Stranded> {
    let config = &project.config;
    let mut found: Vec<Stranded> = Vec::new();
    for f in &project.features {
        let Some(release) = f
            .release
            .as_deref()
            .and_then(|v| releases.iter().find(|r| r.version == v))
            .filter(|r| r.state == ReleaseState::Shipped)
        else {
            continue;
        };
        if crate::graph::is_terminal_status(config, &f.status) {
            continue;
        }
        let why = match ship_to(project, charter, ctx, f) {
            Err(why) => why,
            Ok(Some(end)) => format!("nothing holds it: move it to {end}"),
            Ok(None) => continue,
        };
        found.push(Stranded {
            code: f.code.clone(),
            release: release.version.clone(),
            shipped_at: release.shipped_at.chars().take(10).collect(),
            status: f.status.clone(),
            why,
        });
    }
    found.sort_by(|a, b| a.code.cmp(&b.code));
    found
}

/// What a cut did.
#[derive(Debug, Clone, Serialize)]
pub struct Cut {
    pub release: Release,
    pub notes: String,
}

/// Cut a release: its planned items that are finished ship (moving to their end status through its
/// gate), release notes are written from their definitions, and the rest is carried to the next
/// planned release — or back to unplanned — with the reason it did not make it.
pub fn cut(store: &Store, id: &str, version: &str) -> Result<Cut> {
    cut_as(store, id, version, "", "", &[])
}

/// As [`cut`], recording who cut the release and from where (DEF-028). A requirement that ships
/// with tests not run is refused unless `accept_untested` names exactly those (DEF-043); the
/// acceptance is recorded on the stage change and the notes name them.
pub fn cut_as(
    store: &Store,
    id: &str,
    version: &str,
    by: &str,
    origin: &str,
    accept_untested: &[String],
) -> Result<Cut> {
    let mut cut = ship_by_cut(store, id, version, by, origin, accept_untested)?;
    // The plain cut never tags, so there is no commit to snapshot: the release says so (FTR-016).
    if cut.release.snapshot.is_none() && cut.release.tag_commit.is_empty() {
        let record = crate::katalogr::snapshot::snapshot_at_tag(
            store,
            id,
            version,
            None,
            "",
            &crate::katalogr::snapshot::current_settings(),
        );
        let mut releases = load(store, id)?;
        if let Some(r) = releases.iter_mut().find(|r| r.version == version) {
            r.snapshot = Some(record);
            cut.release = r.clone();
            save(store, id, &releases)?;
        }
    }
    Ok(cut)
}

fn ship_by_cut(
    store: &Store,
    id: &str,
    version: &str,
    by: &str,
    origin: &str,
    accept_untested: &[String],
) -> Result<Cut> {
    let project = cadence_on(store, id)?;
    let shipping: Vec<String> = cut_preview(store, id, version)?
        .into_iter()
        .filter(|p| p.ships)
        .map(|p| p.code)
        .collect();
    let last = project.config.cadence.stages().len().saturating_sub(1);
    let mut refs: Vec<String> = untested(&project, &shipping, last)
        .iter()
        .map(Untested::reference)
        .collect();
    refs.sort();
    if refs.is_empty() {
        return ship_release(store, id, version, None, by, origin);
    }
    let mut given: Vec<String> = accept_untested
        .iter()
        .map(|a| a.trim().to_string())
        .collect();
    given.sort();
    given.dedup();
    if given.is_empty() {
        return Err(CoreError::Unsupported(format!(
            "{version} would ship {} with tests not run: run them and record the results, or \
             accept shipping them unverified (--accept-untested {}; the notes will name them)",
            refs.join(", "),
            refs.join(",")
        )));
    }
    if given != refs {
        return Err(CoreError::Unsupported(format!(
            "the untested requirements changed since the page showed them: now {}",
            refs.join(", ")
        )));
    }
    let change = StageChange {
        stage: project
            .config
            .cadence
            .stages()
            .last()
            .cloned()
            .unwrap_or_default(),
        by: by.trim().to_string(),
        at: crate::now_rfc3339(),
        origin: origin.to_string(),
        accepted_untested: refs,
        ..Default::default()
    };
    let mut cut = ship_release(store, id, version, Some(change), by, origin)?;
    let unverified = not_verified_section(&store.load_meta(id)?, &cut.release);
    cut.notes.push_str(&unverified);
    store.write_doc(id, &cut.release.notes_doc, &cut.notes)?;
    Ok(cut)
}

/// Record that the stage holding the tag action was entered (FTR-026): `tagged_at`, the commit the
/// tag names (read from the repository when there is one) and the stage change. Ships nothing: the
/// release stays `Planned` and its items stay where they are until the last stage is confirmed.
pub fn tag_release(
    store: &Store,
    id: &str,
    version: &str,
    repo: Option<&Path>,
    change: Option<StageChange>,
) -> Result<()> {
    cadence_on(store, id)?;
    let mut releases = load(store, id)?;
    let release = releases
        .iter_mut()
        .find(|r| r.version == version)
        .ok_or_else(|| CoreError::Unsupported(format!("no release {version}")))?;
    release.tagged_at = crate::now_rfc3339();
    release.tag_commit = repo
        .and_then(|r| coderepo::rev_parse(r, &format!("refs/tags/{version}")).ok())
        .unwrap_or_default();
    if let Some(change) = change {
        release.stage = change.stage.clone();
        release.stages.push(change);
    }
    save(store, id, &releases)
}

/// A release returned to its first stage by a merge (DEF-031).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct SentBack {
    pub version: String,
    pub from: String,
    pub to: String,
    pub item: String,
    /// What to do from there, in order (`returned_steps`).
    pub steps: Vec<String>,
}

/// The steps from the first stage after a release is sent back, in order, each only when this
/// project has it (DEF-031): notes, the gate again, the promotion to main, the push and CI, the cut.
pub fn returned_steps(cadence: &Cadence, version: &str) -> Vec<String> {
    let gates = cadence.effective_release_gates();
    let holding = |a: ReleaseAction| {
        gates
            .iter()
            .find(|(_, g)| g.on_enter.contains(&a))
            .map(|(s, _)| s.clone())
    };
    let main = cadence
        .main_branch
        .clone()
        .unwrap_or_else(|| "main".to_string());
    let mut steps = Vec::new();
    if cadence.release_prepare.notes.is_some() {
        steps.push("Update the release notes".to_string());
    }
    if !cadence.commit_gates.is_empty() {
        steps.push("Run the release gate again for the new tip and record the result".to_string());
    }
    if let Some(stage) = holding(ReleaseAction::MoveMain) {
        steps.push(format!("Promote {version} to {stage}"));
    }
    if !cadence.commit_gates.is_empty()
        || gates
            .iter()
            .any(|(_, g)| g.requires.contains(&ReleaseCheck::Pushed))
    {
        steps.push(format!("Push {main} and wait for CI"));
    }
    if holding(ReleaseAction::Tag).is_some() {
        steps.push(format!("Cut {version}"));
    }
    steps
}

/// A release sent back by a merge that has not been cut yet, as the plan shows it (DEF-031).
/// Derived, never stored.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Returned {
    /// The item whose merge sent it back.
    pub item: String,
    pub by: String,
    pub at: String,
    /// The stage it was at before.
    pub from: String,
    /// What to do from the first stage, in order (`returned_steps`).
    pub steps: Vec<String>,
}

/// The newest stage change made by a merge, unless a later change entered the cut stage or one
/// after it (`cut` is that stage's index): the release was cut since, so it is no longer returned.
fn open_return<'a>(release: &'a Release, stages: &[String], cut: usize) -> Option<&'a StageChange> {
    let at = release.stages.iter().rposition(|c| !c.item.is_empty())?;
    let cut_since = release.stages[at + 1..].iter().any(|c| {
        stages
            .iter()
            .position(|s| *s == c.stage)
            .is_some_and(|i| i >= cut)
    });
    (!cut_since).then(|| &release.stages[at])
}

/// Refuse a merge into the branch of a release that is tagged and has not shipped (DEF-031): its
/// tag names one commit and stays in git, so a change to it needs a patch release. Reads only.
pub fn open_for_merge(store: &Store, id: &str, branch: &str) -> Result<()> {
    let releases = load(store, id)?;
    match releases
        .iter()
        .find(|r| !branch.is_empty() && r.branch == branch)
    {
        Some(r) if r.state != ReleaseState::Shipped && !r.tagged_at.is_empty() => {
            Err(CoreError::Unsupported(format!(
                "{} is tagged at {} and waits for its later stages: a change to it needs a patch \
                 release (kanbanr release patch {}, or Start a patch release on the Releases page)",
                r.version,
                if r.tag_commit.is_empty() {
                    "its tag"
                } else {
                    short(&r.tag_commit)
                },
                r.version
            )))
        }
        _ => Ok(()),
    }
}

/// Return `version` to its first stage because `item` was merged into its branch (DEF-031), a
/// board-only stage change recording the item. `Ok(None)`: nothing to do (no stage yet, already at
/// the first stage, shipped, or a stage the project no longer lists). An error when the release is
/// tagged and not shipped, or the releases file cannot be written.
pub fn send_back(
    store: &Store,
    id: &str,
    version: &str,
    item: &str,
    by: &str,
) -> Result<Option<SentBack>> {
    let project = cadence_on(store, id)?;
    let cadence = &project.config.cadence;
    let stages = cadence.stages();
    let mut releases = load(store, id)?;
    let release = releases
        .iter_mut()
        .find(|r| r.version == version)
        .ok_or_else(|| CoreError::Unsupported(format!("no release {version}")))?;
    let at = stages.iter().position(|s| *s == release.stage);
    if release.state == ReleaseState::Shipped
        || release.stage.is_empty()
        || matches!(at, None | Some(0))
    {
        return Ok(None);
    }
    if !release.tagged_at.is_empty() {
        let branch = release.branch.clone();
        open_for_merge(store, id, &branch)?;
    }
    let first = stages[0].clone();
    let from = std::mem::replace(&mut release.stage, first.clone());
    let steps = returned_steps(cadence, version);
    release.stages.push(StageChange {
        stage: first.clone(),
        by: by.trim().to_string(),
        at: crate::now_rfc3339(),
        reason: format!(
            "{item} was merged into {} after the release left {first}; from here: {}",
            release.branch,
            steps.join(", then ")
        ),
        item: item.to_string(),
        ..Default::default()
    });
    save(store, id, &releases)?;
    Ok(Some(SentBack {
        version: version.to_string(),
        from,
        to: first,
        item: item.to_string(),
        steps,
    }))
}

/// Ship a release (FTR-026): its planned items that are finished move to their end status, the
/// notes are written, `shipped_at` is recorded and what could not ship is carried. Records the
/// stage change that made it when there is one (FEAT-183). Either way the release ends at the last
/// stage: a shipped release is in production, whichever command shipped it.
///
/// It carries every item that cannot ship. A merged item is held earlier, by promotion
/// (`merged_items_ship`); `cut` called directly has no plan to hold and keeps carrying.
fn ship_release(
    store: &Store,
    id: &str,
    version: &str,
    change: Option<StageChange>,
    by: &str,
    origin: &str,
) -> Result<Cut> {
    let project = cadence_on(store, id)?;
    let charter = crate::charter::load(store, id)?;
    let ctx = crate::readiness::Context::load(store, id, &project.config);
    let mut releases = load(store, id)?;
    let index = releases
        .iter()
        .position(|r| r.version == version)
        .ok_or_else(|| CoreError::Unsupported(format!("no release {version}")))?;
    if releases[index].state == ReleaseState::Shipped {
        let r = &releases[index];
        let by = if r.shipped_by.is_empty() {
            String::new()
        } else {
            let earlier = crate::origin::Earlier {
                what: "cut".into(),
                by: r.shipped_by.clone(),
                at: r.shipped_at.clone(),
                origin: r.shipped_origin.clone(),
            };
            format!(": {}", earlier.sentence())
        };
        return Err(CoreError::Unsupported(format!(
            "{version} has already shipped{by}"
        )));
    }
    let next = releases
        .iter()
        .skip(index + 1)
        .find(|r| r.state == ReleaseState::Planned)
        .map(|r| r.version.clone());

    let mut planned: Vec<FeatureItem> = project
        .features
        .iter()
        .filter(|f| f.release.as_deref() == Some(version))
        .cloned()
        .collect();
    // In code order, so the notes and the record read the same way every time.
    planned.sort_by(|a, b| a.code.cmp(&b.code));
    let mut shipped: Vec<FeatureItem> = Vec::new();
    let mut carried: Vec<Carry> = Vec::new();
    for f in &planned {
        match ship_to(&project, &charter, &ctx, f) {
            Ok(end) => {
                let moved = match end {
                    Some(end) => store.move_feature_for_cut(id, &f.code, &end)?,
                    None => f.clone(),
                };
                shipped.push(moved);
            }
            Err(why) => {
                store.set_feature_release(id, &f.code, next.clone())?;
                carried.push(Carry {
                    code: f.code.clone(),
                    to: next.clone().unwrap_or_else(|| "unplanned".to_string()),
                    why,
                });
            }
        }
    }

    let doc = format!("releases/{version}.md");
    let parent = releases
        .iter()
        .find(|r| !releases[index].parent.is_empty() && r.version == releases[index].parent);
    // The board doc links the parent's board doc, when it has one (DEF-078).
    let parent_link = parent
        .filter(|p| !p.notes_doc.is_empty())
        .map(|p| crate::releaseprep::relative_link(&doc, &p.notes_doc));
    let notes = notes(
        &releases[index],
        parent,
        parent_link.as_deref(),
        &shipped,
        &carried,
        &crate::gantt::fmt_date(crate::sprints::today()),
    );
    store.write_doc(id, &doc, &notes)?;
    let release = &mut releases[index];
    release.state = ReleaseState::Shipped;
    release.shipped_at = crate::now_rfc3339();
    // A cut made by promoting to the last stage carries that stage change's person and origin.
    (release.shipped_by, release.shipped_origin) = match &change {
        Some(c) => (c.by.clone(), c.origin.clone()),
        None => (by.trim().to_string(), origin.to_string()),
    };
    release.shipped = shipped.iter().map(|f| f.code.clone()).collect();
    release.notes_doc = doc;
    release.carried = carried;
    if let Some(last) = project.config.cadence.stages().last() {
        release.stage = last.clone();
    }
    if let Some(change) = change {
        release.stages.push(change);
    }
    let release = release.clone();
    save(store, id, &releases)?;
    Ok(Cut { release, notes })
}

/// What a cut would do with one planned item, worked out without writing anything (FEAT-183).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct CutPreview {
    pub code: String,
    /// It ships; otherwise it is carried over, for `why`.
    pub ships: bool,
    /// The end status it would move to, when it is not already at one.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub to: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub why: String,
}

/// What cutting `version` now would ship and carry over: the cut's own rule (`ship_to`), with
/// nothing written. Production promotion works it out before it touches anything.
pub fn cut_preview(store: &Store, id: &str, version: &str) -> Result<Vec<CutPreview>> {
    let project = cadence_on(store, id)?;
    let charter = crate::charter::load(store, id)?;
    let ctx = crate::readiness::Context::load(store, id, &project.config);
    if !load(store, id)?.iter().any(|r| r.version == version) {
        return Err(CoreError::Unsupported(format!("no release {version}")));
    }
    let mut planned: Vec<&FeatureItem> = project
        .features
        .iter()
        .filter(|f| f.release.as_deref() == Some(version))
        .collect();
    planned.sort_by(|a, b| a.code.cmp(&b.code));
    Ok(planned
        .into_iter()
        .map(|f| match ship_to(&project, &charter, &ctx, f) {
            Ok(end) => CutPreview {
                code: f.code.clone(),
                ships: true,
                to: end.unwrap_or_default(),
                why: String::new(),
            },
            Err(why) => CutPreview {
                code: f.code.clone(),
                ships: false,
                to: String::new(),
                why,
            },
        })
        .collect())
}

/// What a promotion did (FEAT-183).
#[derive(Debug, Clone, Serialize)]
pub struct Promoted {
    pub release: Release,
    /// The stage it left; empty when it had none yet.
    pub from: String,
    pub to: String,
    /// The release branch made on entering the first stage.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub branch_created: String,
    /// The existing release branch recorded instead of made, because it was already at the tip
    /// of the line kanbanr would make it from (DEF-071).
    #[serde(skip_serializing_if = "String::is_empty")]
    pub branch_adopted: String,
    /// The tag made at the cut.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub tagged: String,
    /// The main branch fast-forwarded to the release, at whichever stage moved it (FEAT-212).
    #[serde(skip_serializing_if = "String::is_empty")]
    pub main_branch: String,
    /// At the cut: what ships and what is carried over, as worked out before anything changed.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub preview: Vec<CutPreview>,
    /// At the cut: the release notes written.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
    /// The release's commits the integration branch lacks, once main has moved or the release is
    /// tagged (FEAT-184, FEAT-212). kanbanr lists them; `kanbanr git forward` or the user merges
    /// them.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub forward_merge: Vec<CommitLine>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub forward_into: String,
    /// What comes next when `forward_merge` is not empty: Claude's step, as
    /// [`crate::gitmodel::forward_step`] words it (DEF-045).
    #[serde(skip_serializing_if = "String::is_empty")]
    pub forward_next: String,
    /// The steps this promotion took, in the order it took them (FEAT-212).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub steps: Vec<PlanStep>,
    /// The release preparation commit, when one was made.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prepared: Option<Prepared>,
    /// Main's tips before and after it moved.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub main_moved: Option<(String, String)>,
    /// What to do next, in a sentence.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub next: String,
    /// What `pushed` was judged against, when a stage required it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub origin: Option<OriginState>,
    /// At the tag: what katalogr's snapshot saved, or why it did not (FTR-016).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub snapshot: Option<crate::katalogr::snapshot::ReleaseSnapshot>,
}

/// The release preparation commit a promotion made (FEAT-212).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Prepared {
    pub sha: String,
    pub files: Vec<String>,
    /// The notes draft written, if any.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub notes: String,
}

/// One commit, as a list shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct CommitLine {
    pub sha: String,
    pub subject: String,
}

fn needs_repo(version: &str, stage: &str) -> CoreError {
    CoreError::Unsupported(needs_repo_text(version, stage))
}

fn needs_repo_text(version: &str, stage: &str) -> String {
    format!(
        "promoting {version} to {stage} needs the code repository: use the CLI from the project \
         folder"
    )
}

/// Whether a promotion may fetch main's remote before judging `pushed` (FEAT-212).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fetch {
    /// Judge from the remote-tracking refs as they are.
    No,
    /// Fetch main first; if that fails, judge from the last-fetched refs and say so.
    Try,
}

/// One condition of a stage entered or passed, and whether it holds (FEAT-212).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct PlanCondition {
    pub check: ReleaseCheck,
    /// The stage that requires it.
    pub stage: String,
    pub holds: bool,
    /// What was found.
    pub detail: String,
    /// What to do about it, when it does not hold.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub fix: String,
    /// The requirements it names, as `CODE/R-n` (DEF-043): for `untested_accepted`, exactly what
    /// the person accepts; for `later_tests_green`, what is not green yet.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub refs: Vec<String>,
    /// kanbanr asks it of this stage beyond the stage's own `requires`
    /// ([`crate::releasegates::Cadence::implied_requires`], DEF-077), shown as "(implied)".
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub implied: bool,
}

/// One step a promotion takes, and what it will do (FEAT-212).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct PlanStep {
    pub action: ReleaseAction,
    /// The stage whose entry does it.
    pub stage: String,
    /// What it will do, in a sentence.
    pub does: String,
    /// It changes nothing (already done, or nothing to do).
    pub noop: bool,
    /// Why it cannot be taken, when it cannot.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blocked: Option<String>,
}

/// The remote-tracking branch `pushed` was judged against, and whether it was fetched first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct OriginState {
    pub tracking: String,
    pub fetched: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub fetch_error: String,
}

/// What promoting a release would do, worked out with nothing changed (FEAT-212): what the button
/// says, each step and condition, and — for the cut — what ships.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ReleasePlan {
    pub version: String,
    /// The stage it is at; empty when it has none yet.
    pub from: String,
    pub to: String,
    /// `forward`, `back` or `again`.
    pub direction: String,
    /// This promotion enters the stage that tags: the cut.
    pub cut: bool,
    /// This promotion enters a stage after the cut: a confirmation by the user (FTR-026).
    pub confirm: bool,
    /// This promotion enters the last stage: it ships the release (FTR-026).
    pub ships: bool,
    /// This plan is the release waiting at the last stage for its tag workflow's result: it
    /// ships once that is recorded as passed (DEF-049).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub awaiting: bool,
    /// The recorded CI result for the tag, once the release is tagged and not shipped (FTR-026).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tag: Option<TagResult>,
    /// The merge that sent the release back and the steps from there, until it is cut (DEF-031).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub returned: Option<Returned>,
    /// What the one button says: "Promote v0.2.0 to main", "Cut v0.2.1", "Promote v0.2.0 to main again".
    pub button: String,
    pub conditions: Vec<PlanCondition>,
    pub steps: Vec<PlanStep>,
    /// The cut only: what ships and what is carried over.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub preview: Vec<CutPreview>,
    /// The commit the tag will name, when this promotion tags.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tag_commit: Option<CommitLine>,
    /// The release branch's tip now (empty while it does not exist): `expect` on promote.
    pub release_tip: String,
    /// Each thing missing before it can go, as what to do about it.
    pub missing: Vec<String>,
    pub ready: bool,
    /// A move back, which needs a reason.
    pub needs_reason: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<OriginState>,
    /// What comes after this promotion, e.g. "push main, wait for CI, then Cut v0.2.1".
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub after: String,
    /// Whether the code repository was there to read.
    pub repo: bool,
    /// Nothing is planned into the release, so it cannot be promoted (R-17).
    pub empty: bool,
    /// Things worth knowing that do not stop the promotion, e.g. a stale release date (DEF-001).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
    /// The stage it is at can be entered again and would redo something (DEF-057). Only on the
    /// default plan (no stage asked for), for a stage before the cut whose gate prepares.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub again: Option<AgainOffer>,
}

/// Entering the stage the release is at again, when that would redo something (DEF-057): what the
/// second button says, what it would do, and whether it can go. Derived, never stored.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct AgainOffer {
    /// The stage entered again: `plan.from`.
    pub stage: String,
    /// What the button says: the Again plan's `button`, "Promote v0.2.0 to candidate again".
    pub button: String,
    /// What it would do, one sentence per step that runs: "commits the version 0.1.1 to release/v0.1.1".
    pub does: Vec<String>,
    pub ready: bool,
    /// What stands in the way, each as what to do about it (the Again plan's `missing`).
    pub missing: Vec<String>,
}

/// The newest result recorded for a release's tag (FTR-026), read from the board only.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct TagResult {
    /// The commit the tag names.
    pub commit: String,
    /// The gate that judges it (`cadence.tag_gate`, else the first commit gate).
    pub gate: String,
    /// `passed`, `failed` or `none`.
    pub state: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<crate::gates::GateResult>,
}

/// The tag's recorded result: the newest result of the tag gate for the tag commit, recorded since
/// the tag was made, so a pass from before the tag does not stand in for a run on the tagged
/// commit. A release not tagged yet has none. Results that cannot be read count as none.
pub fn tag_result(
    store: &Store,
    id: &str,
    cadence: &Cadence,
    release: &Release,
) -> Option<TagResult> {
    if release.tagged_at.is_empty() || release.state == ReleaseState::Shipped {
        return None;
    }
    let gate = cadence.tag_gate_name().unwrap_or_default();
    let result = if gate.is_empty() || release.tag_commit.is_empty() {
        None
    } else {
        crate::gates::results(store, id, None)
            .unwrap_or_default()
            .into_iter()
            .rfind(|r| {
                r.name == gate
                    && r.commit == release.tag_commit
                    && crate::cmp_instants(&r.at, &release.tagged_at) != std::cmp::Ordering::Less
            })
    };
    let state = match &result {
        None => "none",
        Some(r) if r.passed => "passed",
        Some(_) => "failed",
    };
    Some(TagResult {
        commit: release.tag_commit.clone(),
        gate,
        state: state.to_string(),
        result,
    })
}

/// Whether the tag's recorded result is passed: held, what was found and what to do.
fn tag_passed(
    store: &Store,
    id: &str,
    cadence: &Cadence,
    release: &Release,
) -> (bool, String, String) {
    let fix = "run your CI on the tag, then record its verdict (kanbanr gate record <gate> \
               --passed --commit <sha> [--url <link>]); if it failed: start a patch release"
        .to_string();
    let Some(t) = tag_result(store, id, cadence, release) else {
        return (
            false,
            "the release has not been tagged yet".to_string(),
            "promote the release to the stage that tags it first".to_string(),
        );
    };
    let sha = short(&t.commit).to_string();
    let fix = fix.replace("<sha>", &sha).replace("<gate>", &t.gate);
    match t.result {
        None => (
            false,
            "no result recorded for the tag since it was made".to_string(),
            fix,
        ),
        Some(r) if r.passed => (
            true,
            format!("{} passed on {sha} (recorded by {})", t.gate, r.by),
            String::new(),
        ),
        Some(r) => {
            let note = if r.note.is_empty() {
                String::new()
            } else {
                format!(": {}", r.note)
            };
            (false, format!("{} failed on {sha}{note}", t.gate), fix)
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Direction {
    Forward,
    Back,
    Again,
}

/// What `prepare` writes, worked out from the release tip.
#[derive(Debug, Clone, Default)]
struct PrepWork {
    files: Vec<(String, String)>,
    message: String,
    notes: String,
    /// The notes file the stage wrote or found, to be recorded on the release (DEF-036).
    notes_found: String,
    does: String,
}

/// A plan with what applying it needs.
struct Worked {
    plan: ReleasePlan,
    releases: Vec<Release>,
    index: usize,
    direction: Direction,
    stage: String,
    branch: String,
    /// Where the branch step makes the branch from, and the line to make first (git model).
    base: String,
    make_line: Option<(String, String)>,
    /// The branch step records an existing branch already at the base line's tip instead of
    /// making it (DEF-071).
    adopt: bool,
    main: String,
    prep: Option<PrepWork>,
    /// Refusals of the steps, in the order the cut always checked them.
    blocks: Vec<String>,
    /// Nothing is planned into it (R-17).
    empty: bool,
    patch: bool,
}

fn short(sha: &str) -> &str {
    &sha[..sha.len().min(7)]
}

/// Whether every gate in `commit_gates` has a passed result recorded for `tip` (FTR-002). Reads
/// the board's recorded results only: no server is asked. Returns held, the detail and the fix.
#[allow(clippy::too_many_arguments)]
fn gate_passed(
    store: &Store,
    id: &str,
    cadence: &Cadence,
    repo: &Path,
    tip: Option<&str>,
    prepares: bool,
    version: &str,
    branch: &str,
) -> (bool, String, String) {
    gates_passed(
        store,
        id,
        cadence,
        repo,
        tip,
        prepares,
        version,
        branch,
        &cadence.commit_gates,
    )
}

/// [`gate_passed`] for the gates named, rather than `commit_gates`.
#[allow(clippy::too_many_arguments)]
fn gates_passed(
    store: &Store,
    id: &str,
    cadence: &Cadence,
    repo: &Path,
    tip: Option<&str>,
    prepares: bool,
    version: &str,
    branch: &str,
    names: &[String],
) -> (bool, String, String) {
    let fix_for = |sha: &str| {
        format!(
            "look at your CI for {}, then record its verdict: kanbanr gate record <gate> \
             --passed --commit {sha} [--url <link>], or the Record result form on the Releases \
             page",
            short(sha)
        )
    };
    if prepares {
        return (
            false,
            "the preparation commit this promotion makes has no result yet".to_string(),
            format!(
                "promote {version} to the stage that prepares it first, and record the result \
                 once it is on the branch"
            ),
        );
    }
    let Some(tip) = tip else {
        return (
            false,
            format!("{branch} does not exist yet"),
            fix_for("<sha>"),
        );
    };
    let results = crate::gates::results(store, id, None).unwrap_or_default();
    let docs = cadence.gate_docs_patterns();
    let docs_ok = Cadence::validate_gate_docs(&docs).is_ok();
    let mut recorded = Vec::new();
    for name in names {
        match crate::gates::newest(&results, name, tip) {
            // A pass for an earlier commit stands when only documentation changed since (DEF-031).
            None => match crate::gates::carried(&results, name, tip, repo, &docs)
                .filter(|_| docs_ok)
            {
                Some((r, n)) => recorded.push(format!(
                    "{name} passed on {} (recorded by {}, {}); only documentation changed since \
                     ({n} file(s))",
                    short(&r.commit),
                    r.by,
                    r.at.get(..10).unwrap_or(&r.at)
                )),
                None => {
                    return (
                        false,
                        format!("{name} has no recorded result for {}", short(tip)),
                        fix_for(tip),
                    );
                }
            },
            Some(r) if !r.passed => {
                let note = if r.note.is_empty() {
                    String::new()
                } else {
                    format!(": {}", r.note)
                };
                return (
                    false,
                    format!("{name} failed on {}{note}", short(tip)),
                    fix_for(tip),
                );
            }
            Some(r) => recorded.push(format!(
                "{name} passed on {} (recorded by {}, {})",
                short(tip),
                r.by,
                r.at.get(..10).unwrap_or(&r.at)
            )),
        }
    }
    (true, recorded.join("; "), String::new())
}

/// A gate the engineering baseline requires at a release stage (FTR-033), judged like
/// [`gate_passed`] for that one gate. `on_tag`: a stage after the cut, or a last tag stage that
/// waits for its workflow, reads the tag commit as `tag_passed` does: the newest result of the
/// gate for the tag commit, recorded since the tag. The fix leads with the refusal: "stage main
/// requires a passed `sast` result for the release tip (B-007)".
#[allow(clippy::too_many_arguments)]
fn stage_gate_condition(
    store: &Store,
    id: &str,
    cadence: &Cadence,
    repo: Option<&Path>,
    tip: Option<&str>,
    prepares: bool,
    version: &str,
    branch: &str,
    release: &Release,
    gate: &crate::releasegates::StageGate,
    stage: &str,
    on_tag: bool,
) -> PlanCondition {
    let name = gate.gate.as_str();
    let (holds, detail, fix) = if on_tag {
        if release.tagged_at.is_empty() || release.tag_commit.is_empty() {
            (
                false,
                "the release has not been tagged yet".to_string(),
                "promote the release to the stage that tags it first".to_string(),
            )
        } else {
            let found = crate::gates::results(store, id, Some(name))
                .unwrap_or_default()
                .into_iter()
                .rfind(|r| {
                    r.name == name
                        && r.commit == release.tag_commit
                        && crate::cmp_instants(&r.at, &release.tagged_at)
                            != std::cmp::Ordering::Less
                });
            let sha = short(&release.tag_commit).to_string();
            let fix = format!(
                "run it on the tag, then record its verdict: kanbanr gate record {name} --passed \
                 --commit {sha} [--url <link>]"
            );
            match found {
                Some(r) if r.passed => (
                    true,
                    format!("{name} passed on {sha} (recorded by {})", r.by),
                    String::new(),
                ),
                Some(_) => (false, format!("{name} failed on {sha}"), fix),
                None => (
                    false,
                    format!("{name} has no result for the tag since it was made"),
                    fix,
                ),
            }
        }
    } else {
        match repo {
            None => (
                false,
                "needs the code repository, which is not here (the monitor reads it only when \
                 started in the project folder)"
                    .to_string(),
                needs_repo_text(version, stage),
            ),
            Some(repo) => gates_passed(
                store,
                id,
                cadence,
                repo,
                tip,
                prepares,
                version,
                branch,
                &[name.to_string()],
            ),
        }
    };
    let what = if on_tag {
        "the tag commit"
    } else {
        "the release tip"
    };
    PlanCondition {
        check: ReleaseCheck::GatePassed,
        stage: stage.to_string(),
        holds,
        detail,
        fix: if holds {
            String::new()
        } else {
            format!(
                "stage {stage} requires a passed `{name}` result for {what} ({}): {fix}",
                gate.from
            )
        },
        refs: Vec::new(),
        implied: false,
    }
}

/// The link from a patch's repository notes at `path` to its parent's (DEF-078): the parent's
/// recorded notes path, else the notes template `template` expanded for the parent.
/// `None` when the parent has no recorded notes and no template is configured.
fn parent_notes_link(
    template: Option<&str>,
    path: &str,
    parent: &Release,
) -> std::result::Result<Option<String>, String> {
    use crate::releaseprep as prep;
    let to = match template {
        _ if !parent.notes_path.is_empty() => parent.notes_path.clone(),
        Some(t) => {
            let ph = prep::Placeholders::new(&parent.version, &parent.name, &today_ymd())?;
            prep::expand(t, &ph)
        }
        None => return Ok(None),
    };
    Ok(Some(prep::relative_link(path, &to)))
}

/// The items cutting `version` now would ship, in code order: the cut's own rule (DEF-078).
fn shipping_items(
    store: &Store,
    id: &str,
    project: &Project,
    version: &str,
) -> Result<Vec<FeatureItem>> {
    let codes: Vec<String> = cut_preview(store, id, version)?
        .into_iter()
        .filter(|p| p.ships)
        .map(|p| p.code)
        .collect();
    let mut items: Vec<FeatureItem> = project
        .features
        .iter()
        .filter(|f| codes.contains(&f.code))
        .cloned()
        .collect();
    items.sort_by(|a, b| a.code.cmp(&b.code));
    Ok(items)
}

/// Draft `version`'s repository notes again (DEF-078) when they are an untouched draft whose
/// codes differ from what `cut_preview` says would ship: one commit onto the release branch,
/// without a checkout, naming `item`, whose merge asked for it. `Ok(None)` when there is nothing
/// to do: no notes configured or written, notes written by hand, the draft already current, the
/// release shipped or tagged. Refused, writing nothing, when the branch is checked out in a
/// worktree.
pub fn redraft_notes(
    store: &Store,
    id: &str,
    version: &str,
    repo: &Path,
    item: &str,
) -> Result<Option<String>> {
    let project = cadence_on(store, id)?;
    let releases = load(store, id)?;
    let release = releases
        .iter()
        .find(|r| r.version == version)
        .ok_or_else(|| CoreError::Unsupported(format!("no release {version}")))?;
    let Some(stale) = stale_draft(store, id, &project, &releases, release, repo)? else {
        return Ok(None);
    };
    if let Some(worktree) = coderepo::worktree_of(repo, &release.branch) {
        return Err(CoreError::Unsupported(format!(
            "{} is checked out in {}: kanbanr drafts the notes again without checking anything \
             out, so switch that worktree to another branch first",
            release.branch,
            worktree.display()
        )));
    }
    let StaleDraft {
        path,
        parent_link: link,
        ships,
        ..
    } = stale;
    let parent = releases
        .iter()
        .find(|r| !release.parent.is_empty() && r.version == release.parent);
    let codes: Vec<String> = ships.iter().map(|f| f.code.clone()).collect();
    let new = notes(
        release,
        parent,
        link.as_deref(),
        &ships,
        &[],
        &crate::gantt::fmt_date(crate::sprints::today()),
    );
    let from = if codes.is_empty() {
        "no finished item".to_string()
    } else {
        codes.join(", ")
    };
    let message = format!(
        "Release {version}: draft notes again\n\nDrafted from {from} after {item} merged.\n\n\
         [no-ref] release preparation, made by kanbanr\nKanbanr-Release: {version}\n"
    );
    coderepo::commit_files(repo, &release.branch, &[(path.clone(), new)], &message)?;
    Ok(Some(path))
}

/// A release's repository notes that are an untouched draft no longer naming what ships
/// (DEF-078).
struct StaleDraft {
    /// The notes path.
    path: String,
    parent_link: Option<String>,
    /// The codes the draft was written from.
    drafted: Vec<String>,
    /// What cutting now would ship, in code order.
    ships: Vec<FeatureItem>,
}

/// The plan's warning for a stale untouched draft (DEF-078 R-4).
fn stale_draft_warning(version: &str, branch: &str, stale: &StaleDraft) -> String {
    let ships: Vec<String> = stale.ships.iter().map(|f| f.code.clone()).collect();
    let list = |codes: &[String], none: &str| {
        if codes.is_empty() {
            none.to_string()
        } else {
            codes.join(", ")
        }
    };
    let missing: Vec<String> = ships
        .iter()
        .filter(|c| !stale.drafted.contains(c))
        .cloned()
        .collect();
    let gone: Vec<String> = stale
        .drafted
        .iter()
        .filter(|c| !ships.contains(c))
        .cloned()
        .collect();
    let mut differ: Vec<String> = Vec::new();
    if !missing.is_empty() {
        differ.push(format!("missing: {}", missing.join(", ")));
    }
    if !gone.is_empty() {
        differ.push(format!("no longer shipping: {}", gone.join(", ")));
    }
    format!(
        "the draft notes on {branch} name {}, but {} would ship ({}): they are drafted again when \
         an item merges, or when the release is prepared again; to write them yourself, \
         `kanbanr release notes {version} --file <file>`",
        list(&stale.drafted, "no item"),
        list(&ships, "nothing"),
        differ.join("; ")
    )
}

/// `release`'s notes at its branch tip, when they are a stale untouched draft (DEF-078). `None`
/// when there is nothing to draft again: no notes configured or written, notes written by hand,
/// the draft current, the release shipped or tagged.
fn stale_draft(
    store: &Store,
    id: &str,
    project: &Project,
    releases: &[Release],
    release: &Release,
    repo: &Path,
) -> Result<Option<StaleDraft>> {
    use crate::releaseprep as prep;
    let template = project.config.cadence.release_prepare.notes.clone();
    if release.state == ReleaseState::Shipped
        || !release.tagged_at.is_empty()
        || release.branch.is_empty()
        || (template.is_none() && release.notes_path.is_empty())
    {
        return Ok(None);
    }
    let ph = prep::Placeholders::new(&release.version, &release.name, &today_ymd())
        .map_err(CoreError::Unsupported)?;
    let src = notes_source(store, id, project, release, &ph, repo)?;
    let Some(text) = src.text else {
        return Ok(None);
    };
    let parent = releases
        .iter()
        .find(|r| !release.parent.is_empty() && r.version == release.parent);
    let parent_link = match parent {
        // From the template the draft's path came from, as `work_prepare` drafts it, so a
        // pre-move patch's draft is recognised (MNT-002); today's when none matches.
        Some(p) => {
            let from = notes_templates(store, id, project)
                .into_iter()
                .find(|t| prep::expand(t, &ph) == src.path)
                .or(template);
            parent_notes_link(from.as_deref(), &src.path, p).map_err(CoreError::Unsupported)?
        }
        None => None,
    };
    let Some(drafted) = draft_codes(&text, project, release, parent, parent_link.as_deref()) else {
        return Ok(None);
    };
    let ships = shipping_items(store, id, project, &release.version)?;
    if ships.iter().map(|f| &f.code).eq(drafted.iter()) {
        return Ok(None);
    }
    Ok(Some(StaleDraft {
        path: src.path,
        parent_link,
        drafted,
        ships,
    }))
}

fn today_ymd() -> String {
    let d = crate::sprints::today();
    format!("{:04}-{:02}-{:02}", d.year(), u8::from(d.month()), d.day())
}

/// The release's integration branch: where its fixes must be merged forward into.
fn integration_of(store: &Store, id: &str, project: &Project, repo: &Path, main: &str) -> String {
    if project.config.cadence.git_model {
        crate::gitmodel::load(store, id, repo)
            .ok()
            .and_then(|(m, _)| m.integration_branch.or(m.line))
            .unwrap_or_else(|| main.to_string())
    } else {
        project
            .config
            .cadence
            .integration_branch
            .clone()
            .filter(|b| !b.trim().is_empty())
            .unwrap_or_else(|| main.to_string())
    }
}

/// A warning for each decision Claude took under a delegation on an item planned into `version`
/// that the person has not kept or undone yet (FTR-028, Decision 5). It warns and never blocks.
/// Nothing when the decisions cannot be read.
pub fn delegated_waiting(store: &Store, id: &str, version: &str) -> Vec<String> {
    let (Ok(d), Ok(project)) = (crate::decisions::load(store, id), store.load(id)) else {
        return Vec::new();
    };
    let planned = |code: &str| {
        project
            .features
            .iter()
            .any(|f| f.code == code && f.release.as_deref() == Some(version))
    };
    crate::decisions::to_review(&project, &d)
        .into_iter()
        .filter(|x| planned(&x.code))
        .map(|x| {
            let what = match x.signoff.as_str() {
                "" => x.verdict.clone(),
                name => format!("{name} sign-off"),
            };
            format!(
                "{}: the {what} the agent took under {} is not kept or undone yet: review it on the \
                 Review page",
                x.code, x.delegation
            )
        })
        .collect()
}

/// What promoting `version` to `to` (default: the next stage) would do, with nothing changed
/// (FEAT-212): the stages it enters or passes, their conditions judged against the repository as
/// it is (a condition counts as met when an action of the same promotion makes it true), the
/// steps in the order they would be taken, and what is missing.
pub fn plan_promotion(
    store: &Store,
    id: &str,
    version: &str,
    to: Option<&str>,
    reason: &str,
    repo: Option<&Path>,
    fetch: Fetch,
) -> Result<ReleasePlan> {
    let mut plan = work_out(store, id, version, to, reason, repo, fetch, &[]).map(|w| w.plan)?;
    if to.map(str::trim).is_none_or(str::is_empty) {
        plan.again = again_offer(store, id, version, &plan, repo);
    }
    Ok(plan)
}

/// The offer to enter `plan.from` again, or `None` when there is nothing to offer (DEF-057). The
/// judgement is `work_out`'s for `Direction::Again`: a `prepare` step that is not a no-op.
fn again_offer(
    store: &Store,
    id: &str,
    version: &str,
    plan: &ReleasePlan,
    repo: Option<&Path>,
) -> Option<AgainOffer> {
    repo?;
    if plan.from.is_empty() || plan.awaiting || plan.empty {
        return None;
    }
    let project = cadence_on(store, id).ok()?;
    let cadence = &project.config.cadence;
    let stages = cadence.stages();
    let at = stages.iter().position(|s| *s == plan.from)?;
    if at >= cadence.cut_index() || cadence.release_prepare.writes_nothing() {
        return None;
    }
    let prepares = cadence
        .effective_release_gates()
        .iter()
        .any(|(name, g)| *name == plan.from && g.on_enter.contains(&ReleaseAction::Prepare));
    if !prepares {
        return None;
    }
    let w = work_out(
        store,
        id,
        version,
        Some(&plan.from),
        "",
        repo,
        Fetch::No,
        &[],
    )
    .ok()?;
    if w.plan.steps.iter().all(|s| s.noop) {
        return None;
    }
    Some(AgainOffer {
        stage: plan.from.clone(),
        button: w.plan.button,
        does: w
            .plan
            .steps
            .iter()
            .filter(|s| !s.noop && s.blocked.is_none())
            .map(|s| s.does.clone())
            .collect(),
        ready: w.plan.ready,
        missing: w.plan.missing,
    })
}

/// A test a forward promotion waits for (DEF-043, FTR-057): a not-green test of one of the
/// release's items, checked at or before a stage the promotion enters.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DueTest {
    /// The item's code.
    pub code: String,
    /// The requirement's id, `R-n`.
    pub requirement: String,
    /// The test's name.
    pub test: String,
    /// The index of the entered stage it holds.
    pub stage: usize,
    /// What the plan says of it: "<code> <R-n> (<test>) is checked at <stage> and is not green".
    pub detail: String,
}

/// The tests a forward promotion of `version` into the stages `entered` waits for (DEF-043): for
/// each stage entered other than the cut, every not-green test of the release's items checked at
/// it or before it (after the cut: at a stage after the cut, since the cut's own are accepted
/// there). A requirement that already has a green test is skipped. This is the one definition of
/// "this check holds a promotion": the plan's `later_tests_green` and the manual list's `holds`
/// both read it (FTR-057).
pub fn tests_due(
    project: &Project,
    cadence: &Cadence,
    version: &str,
    entered: &[usize],
    cut_stage: usize,
) -> Vec<DueTest> {
    let stages = cadence.stages();
    let index_of = |at: &str| {
        cadence
            .stage_for_check(at)
            .and_then(|n| stages.iter().position(|s| *s == n))
    };
    let mut due = Vec::new();
    for &s in entered.iter().filter(|&&s| s != cut_stage) {
        for f in project.features.iter().filter(|f| {
            f.release.as_deref() == Some(version) && !project.config.is_no_op(&f.status)
        }) {
            let Some(def) = f.definition.as_ref() else {
                continue;
            };
            for r in &def.requirements {
                if r.tests.iter().any(|t| t.state == TestState::Green) {
                    continue;
                }
                for t in &r.tests {
                    let Some(i) = index_of(&t.at) else { continue };
                    let held = if s < cut_stage {
                        i <= s
                    } else {
                        i > cut_stage && i <= s
                    };
                    if !held {
                        continue;
                    }
                    let named = if stages.iter().any(|x| x == t.at.trim())
                        || matches!(t.at.trim(), "pushed" | "cut")
                    {
                        stages[i].clone()
                    } else {
                        format!("{}, which is not a stage now: at the cut", t.at.trim())
                    };
                    due.push(DueTest {
                        code: f.code.clone(),
                        requirement: r.id.clone(),
                        test: t.name.clone(),
                        stage: s,
                        detail: format!(
                            "{} {} ({}) is checked at {named} and is not green",
                            f.code, r.id, t.name
                        ),
                    });
                }
            }
        }
    }
    due
}

/// The text of the button that moves `version` forward into stage `i` (DEF-034 T3): "Cut v1" at
/// the cut, "Confirm <stage>: ship v1" at a last stage after it, "Confirm <stage> for v1" between,
/// and "Promote v1 to <stage>" before the cut.
pub fn button_text(
    stages: &[String],
    cut_stage: usize,
    last: usize,
    version: &str,
    i: usize,
) -> String {
    if i == cut_stage {
        format!("Cut {version}")
    } else if i > cut_stage && i == last {
        format!("Confirm {}: ship {version}", stages[i])
    } else if i > cut_stage {
        format!("Confirm {} for {version}", stages[i])
    } else {
        format!("Promote {version} to {}", stages[i])
    }
}

/// `accept` is the untested requirements the person accepts shipping, as `CODE/R-n` (DEF-043).
#[allow(clippy::too_many_arguments)]
fn work_out(
    store: &Store,
    id: &str,
    version: &str,
    to: Option<&str>,
    reason: &str,
    repo: Option<&Path>,
    fetch: Fetch,
    accept: &[String],
) -> Result<Worked> {
    let project = cadence_on(store, id)?;
    let cadence = &project.config.cadence;
    let stages = cadence.stages();
    let gates = cadence.effective_release_gates();
    let releases = load(store, id)?;
    let index = releases
        .iter()
        .position(|r| r.version == version)
        .ok_or_else(|| CoreError::Unsupported(format!("no release {version}")))?;
    let release = releases[index].clone();
    if release.state == ReleaseState::Shipped {
        return Err(CoreError::Unsupported(format!(
            "{version} has shipped: a release never moves back from production"
        )));
    }
    if !release.superseded_by.is_empty() {
        return Err(CoreError::Unsupported(format!(
            "{version} was superseded by {}: it never ships, and its tag stays in the repository",
            release.superseded_by
        )));
    }
    let from = release.stage.clone();
    let current = stages.iter().position(|s| *s == from);
    // Tagged at the last stage and waiting for the tag workflow: asked for no stage, the plan is
    // the wait, and it ships once the result is passed (DEF-049).
    let awaiting = to.map(str::trim).is_none_or(str::is_empty)
        && release.waits_on_tag()
        && cadence.tag_waits()
        && current.is_some_and(|c| c + 1 == stages.len());
    let target = match to.map(str::trim).filter(|s| !s.is_empty()) {
        Some(name) => stages.iter().position(|s| s == name).ok_or_else(|| {
            CoreError::Unsupported(format!(
                "'{name}' is not a release stage — this project's are {}",
                stages.join(", ")
            ))
        })?,
        None if awaiting => current.unwrap_or(0),
        None => current.map_or(0, |c| c + 1),
    };
    let Some(stage) = stages.get(target).cloned() else {
        return Err(CoreError::Unsupported(format!(
            "{version} is at {from}, the last stage — there is no next one"
        )));
    };
    let direction = if current == Some(target) {
        Direction::Again
    } else if current.is_some_and(|c| target < c) {
        Direction::Back
    } else {
        Direction::Forward
    };
    let last = stages.len() - 1;
    let cut_stage = cadence.cut_index();
    let cut = direction == Direction::Forward
        && current.is_none_or(|c| c < cut_stage)
        && target >= cut_stage;
    let confirm = direction == Direction::Forward && target > cut_stage;
    // The cut into a last tag stage that a gate judges tags and waits: it ships on the result.
    let ships =
        (direction == Direction::Forward && target == last && !cadence.tag_waits()) || awaiting;
    let entered: Vec<usize> = match direction {
        Direction::Forward => (current.map_or(0, |c| c + 1)..=target).collect(),
        Direction::Again => vec![target],
        Direction::Back => vec![],
    };
    let mut actions: Vec<(ReleaseAction, String)> = Vec::new();
    let mut requires: Vec<(ReleaseCheck, String)> = Vec::new();
    // (the stage that must have been entered, the stage requiring it)
    let mut afters: Vec<(String, String)> = Vec::new();
    for &i in &entered {
        let (name, gate) = &gates[i];
        for a in &gate.on_enter {
            if !actions.iter().any(|(x, _)| x == a) {
                actions.push((*a, name.clone()));
            }
        }
        for c in &gate.requires {
            if !requires.iter().any(|(x, _)| x == c) {
                requires.push((*c, name.clone()));
            }
        }
        for a in &gate.after {
            if !afters.iter().any(|(x, _)| x == a) {
                afters.push((a.clone(), name.clone()));
            }
        }
    }
    // The gates the engineering baseline requires at the stages entered (FTR-033): (the gate, its
    // stage, judged on the tag commit). A last tag stage that waits for its workflow judges them
    // on the tag while it waits, not at the cut, since the tag does not exist before.
    let mut stage_gates: Vec<(crate::releasegates::StageGate, String, bool)> = Vec::new();
    for &i in &entered {
        let (name, gate) = &gates[i];
        let waits_at_tag = i == cut_stage && i == last && cadence.tag_waits();
        if waits_at_tag && !awaiting {
            continue;
        }
        let on_tag = i > cut_stage || waits_at_tag;
        for g in &gate.gates {
            if !stage_gates
                .iter()
                .any(|(x, s, _)| x.gate == g.gate && s == name)
            {
                stage_gates.push((g.clone(), name.clone(), on_tag));
            }
        }
    }
    // The checks kanbanr asks of a stage entered beyond its own `requires` (DEF-077): under the git
    // model, `items_merged` on the stage that moves main (or the cut). A move back enters nothing.
    let mut implied: Vec<ReleaseCheck> = Vec::new();
    for &i in &entered {
        for c in cadence.implied_requires(i) {
            if !requires.iter().any(|(x, _)| *x == c) {
                requires.push((c, gates[i].0.clone()));
                implied.push(c);
            }
        }
    }
    // A release sent back by a merge is not cut for a commit that main and the gate have not
    // reached, whatever its stages require (DEF-031). The stage's own `requires` stay as they are.
    let returned = open_return(&release, &stages, cut_stage).map(|c| {
        let prior = release
            .stages
            .iter()
            .position(|x| std::ptr::eq(x, c))
            .and_then(|i| i.checked_sub(1))
            .map(|i| release.stages[i].stage.clone())
            .unwrap_or_default();
        Returned {
            item: c.item.clone(),
            by: c.by.clone(),
            at: c.at.clone(),
            from: prior,
            steps: returned_steps(cadence, version),
        }
    });
    if returned.is_some() && entered.contains(&cut_stage) {
        let tag_stage = gates[cut_stage].0.clone();
        let holds_main = gates
            .iter()
            .any(|(_, g)| g.on_enter.contains(&ReleaseAction::MoveMain));
        let mut add = Vec::new();
        if holds_main {
            add.push(ReleaseCheck::MainAtRelease);
            add.push(ReleaseCheck::Pushed);
        }
        if !cadence.commit_gates.is_empty() {
            add.push(ReleaseCheck::GatePassed);
        }
        for c in add {
            if !requires.iter().any(|(x, _)| *x == c) {
                requires.push((c, tag_stage.clone()));
            }
        }
    }
    if awaiting {
        // Nothing runs: the one thing needed is the tag's passed result.
        actions.clear();
        afters.clear();
        requires = vec![(ReleaseCheck::TagPassed, stage.clone())];
    }
    // Every forward move needs the release's branch: a move that skipped the stage making it, or
    // a process whose one stage is also the cut, makes it first (FEAT-184, R-4).
    if direction == Direction::Forward
        && release.branch.is_empty()
        && !actions.iter().any(|(a, _)| *a == ReleaseAction::Branch)
    {
        actions.push((ReleaseAction::Branch, stage.clone()));
    }
    actions.sort_by_key(|(a, _)| *a);
    // A release with nothing planned into it is never promoted (FEAT-212 R-17): it would ship
    // nothing. A patch carries its parent's fixes, so it goes with none of its own.
    let empty = release.parent.is_empty()
        && !project
            .features
            .iter()
            .any(|f| f.release.as_deref() == Some(version));
    if empty {
        actions.clear();
        requires.clear();
        afters.clear();
        stage_gates.clear();
    }
    let has = |a: ReleaseAction| actions.iter().any(|(x, _)| *x == a);
    let stage_holding = |a: ReleaseAction| {
        gates
            .iter()
            .find(|(_, g)| g.on_enter.contains(&a))
            .map(|(s, _)| s.clone())
    };

    let branch = if release.branch.is_empty() {
        format!("release/{version}")
    } else {
        release.branch.clone()
    };
    let patch = !release.parent.is_empty();
    let main = match repo {
        Some(repo) => cadence
            .main_branch
            .clone()
            .unwrap_or_else(|| coderepo::default_branch(repo)),
        None => cadence
            .main_branch
            .clone()
            .unwrap_or_else(|| "main".to_string()),
    };
    let mut blocks: Vec<String> = Vec::new();
    let mut steps: Vec<PlanStep> = Vec::new();
    let mut base = String::new();
    let mut make_line = None;
    // The branch step adopts an existing branch at the base line's tip (DEF-071).
    let mut adopt = false;
    let mut prep = None;
    let mut release_tip = String::new();
    let mut origin = None;
    let mut warnings: Vec<String> = Vec::new();
    let mut conditions: Vec<PlanCondition> = Vec::new();
    let preview = cut_preview(store, id, version)?;

    let step =
        |action: ReleaseAction, does: String, noop: bool, blocked: Option<String>| PlanStep {
            action,
            stage: actions
                .iter()
                .find(|(a, _)| *a == action)
                .map(|(_, s)| s.clone())
                .unwrap_or_default(),
            does,
            noop,
            blocked,
        };

    match repo {
        None => {
            if !actions.is_empty() {
                blocks.push(needs_repo_text(version, &stage));
            }
            for (a, _) in &actions {
                let does = a.does().replace("release/<V>", &branch);
                steps.push(step(
                    *a,
                    does,
                    false,
                    Some(needs_repo_text(version, &stage)),
                ));
            }
            for (c, s) in &requires {
                let (holds, detail) = match c {
                    ReleaseCheck::ItemsFinished => items_finished(&preview),
                    ReleaseCheck::ItemsMerged => items_merged(&project, version),
                    ReleaseCheck::Prepared if cadence.release_prepare.writes_nothing() => {
                        (true, "nothing is configured to prepare".to_string())
                    }
                    ReleaseCheck::Prepared if has(ReleaseAction::Prepare) => {
                        (true, "this promotion prepares it".to_string())
                    }
                    ReleaseCheck::MainAtRelease if has(ReleaseAction::MoveMain) => (
                        true,
                        format!("this promotion fast-forwards {main} to {branch}"),
                    ),
                    ReleaseCheck::TagPassed => {
                        let (holds, detail, _) = tag_passed(store, id, cadence, &release);
                        (holds, detail)
                    }
                    _ => (
                        false,
                        "needs the code repository, which is not here (the monitor reads it only \
                         when started in the project folder)"
                            .to_string(),
                    ),
                };
                let fix = if holds {
                    String::new()
                } else if *c == ReleaseCheck::ItemsFinished {
                    carried_fix(&preview)
                } else if *c == ReleaseCheck::TagPassed {
                    tag_passed(store, id, cadence, &release).2
                } else if *c == ReleaseCheck::ItemsMerged {
                    merged_fix(&project, version, &branch)
                } else {
                    needs_repo_text(version, &stage)
                };
                conditions.push(PlanCondition {
                    check: *c,
                    stage: s.clone(),
                    holds,
                    detail,
                    fix,
                    refs: Vec::new(),
                    implied: implied.contains(c),
                });
            }
            for (g, s, on_tag) in &stage_gates {
                conditions.push(stage_gate_condition(
                    store, id, cadence, None, None, false, version, &branch, &release, g, s,
                    *on_tag,
                ));
            }
        }
        Some(repo) => {
            let branch_exists = coderepo::branch_exists(repo, &branch);
            if branch_exists {
                release_tip = coderepo::rev_parse(repo, &branch).unwrap_or_default();
            }
            let mut branch_made_here = false;
            // 1. The branch: made, adopted (DEF-071), or already the release's.
            if has(ReleaseAction::Branch) {
                // Where the branch comes from, worked out first: the make path makes it from
                // there, and an existing branch is judged against it (DEF-071). With the git
                // model on, from the line its topology says (FEAT-189); else from the integration
                // branch or the default branch, as before.
                let from_line: std::result::Result<String, String> = if cadence.git_model {
                    crate::gitmodel::load(store, id, repo)
                        .map(|(model, facts)| {
                            let sprints = crate::sprints::load(store, id).unwrap_or_default();
                            let base = crate::gitmodel::release_base(&model, &sprints, &facts);
                            // A line not made yet is made from main, as `start` makes it
                            // (FEAT-190).
                            if !facts.branches.contains_key(&base) && base != model.main {
                                make_line = Some((base.clone(), model.main.clone()));
                            }
                            base
                        })
                        .map_err(|e| e.to_string())
                } else {
                    Ok(cadence
                        .integration_branch
                        .clone()
                        .unwrap_or_else(|| coderepo::default_branch(repo)))
                };
                let mut made_from = String::new();
                let mut at = String::new();
                if let Ok(b) = &from_line {
                    base = b.clone();
                    made_from = match &make_line {
                        Some((line, from)) => format!("{line} (made from {from} first)"),
                        None => base.clone(),
                    };
                    at = match &make_line {
                        Some((_, from)) => from.clone(),
                        None => base.clone(),
                    };
                }
                let recorded = release.branch == branch && branch_exists;
                if recorded {
                    steps.push(step(
                        ReleaseAction::Branch,
                        format!("{branch} already exists"),
                        true,
                        None,
                    ));
                } else if branch_exists {
                    // An existing branch the release does not name: adopted when it is exactly
                    // where kanbanr would make it, else refused with how it differs (DEF-071).
                    let judged: std::result::Result<String, String> = from_line
                        .clone()
                        .and_then(|_| coderepo::rev_parse(repo, &at).map_err(|e| e.to_string()));
                    match judged {
                        Ok(base_tip) if base_tip == release_tip => {
                            adopt = true;
                            steps.push(step(
                                ReleaseAction::Branch,
                                format!(
                                    "adopts {branch}: it is at {at}'s tip {}",
                                    short(&base_tip)
                                ),
                                false,
                                None,
                            ));
                        }
                        Ok(_) => {
                            let ahead = coderepo::commits_between(repo, &at, &branch)
                                .map(|c| c.len())
                                .unwrap_or_default();
                            let behind = coderepo::commits_between(repo, &branch, &at)
                                .map(|c| c.len())
                                .unwrap_or_default();
                            let why = format!(
                                "{branch} already exists in {} and is not {at}'s tip: {ahead} \
                                 commit(s) ahead, {behind} behind. Delete it if it is a leftover \
                                 (`git branch -D {branch}`), or move it to {at} if it is what you \
                                 mean to release; nothing was changed",
                                repo.display()
                            );
                            blocks.push(why.clone());
                            steps.push(step(
                                ReleaseAction::Branch,
                                format!("makes {branch}"),
                                false,
                                Some(why),
                            ));
                        }
                        Err(why) => {
                            blocks.push(why.clone());
                            steps.push(step(
                                ReleaseAction::Branch,
                                format!("makes {branch}"),
                                false,
                                Some(why),
                            ));
                        }
                    }
                } else {
                    match from_line {
                        Ok(_) => match coderepo::rev_parse(repo, &at) {
                            Ok(sha) => {
                                branch_made_here = true;
                                steps.push(step(
                                    ReleaseAction::Branch,
                                    format!("makes {branch} from {made_from}"),
                                    false,
                                    None,
                                ));
                                // The tip the later steps see is where the branch will start.
                                release_tip = sha;
                            }
                            Err(e) => {
                                let why = e.to_string();
                                blocks.push(why.clone());
                                steps.push(step(
                                    ReleaseAction::Branch,
                                    format!("makes {branch} from {made_from}"),
                                    false,
                                    Some(why),
                                ));
                            }
                        },
                        Err(why) => {
                            blocks.push(why.clone());
                            steps.push(step(
                                ReleaseAction::Branch,
                                format!("makes {branch}"),
                                false,
                                Some(why),
                            ));
                        }
                    }
                }
            }
            // The tip the steps after the branch work from: the branch's, or where it will start.
            let tip_before: Option<String> = (!release_tip.is_empty()).then(|| release_tip.clone());
            if branch_made_here {
                // `release_tip` names the branch as it is now, which is not yet at all.
                release_tip.clear();
            }
            let will_have_branch = branch_exists || branch_made_here;

            // 2. The preparation.
            let mut prepares = false;
            if has(ReleaseAction::Prepare) {
                let cfg = &cadence.release_prepare;
                if cfg.writes_nothing() {
                    steps.push(step(
                        ReleaseAction::Prepare,
                        "nothing to prepare: no version files configured: `kanbanr config \
                         release-prepare --version-file <path>`"
                            .to_string(),
                        true,
                        None,
                    ));
                } else {
                    let worked = match (&tip_before, coderepo::worktree_of(repo, &branch)) {
                        (None, _) => Err(format!("{branch} does not exist to prepare")),
                        (Some(_), Some(wt)) if branch_exists => Err(format!(
                            "{branch} is checked out in {}: kanbanr commits the release \
                             preparation without checking anything out, so switch that worktree \
                             to another branch first",
                            wt.display()
                        )),
                        (Some(tip), _) => work_prepare(
                            store,
                            id,
                            &project,
                            &releases,
                            index,
                            repo,
                            tip,
                            &branch,
                            &format!("kanbanr release promote {version} {stage}"),
                        ),
                    };
                    match worked {
                        Ok(w) if w.files.is_empty() => {
                            steps.push(step(ReleaseAction::Prepare, w.does.clone(), true, None));
                        }
                        Ok(w) => {
                            prepares = true;
                            steps.push(step(ReleaseAction::Prepare, w.does.clone(), false, None));
                            prep = Some(w);
                        }
                        Err(why) => {
                            let why = format!("{why} — nothing was changed");
                            blocks.push(why.clone());
                            steps.push(step(
                                ReleaseAction::Prepare,
                                format!("commits the release preparation to {branch}"),
                                false,
                                Some(why),
                            ));
                        }
                    }
                }
            }

            // 3 and 4. Main and the tag, refused in the order the cut always checked them.
            let main_exists = coderepo::branch_exists(repo, &main);
            let main_rev = coderepo::rev_parse(repo, &main).ok();
            let main_at_tip = !prepares && main_rev.is_some() && main_rev == tip_before;
            let main_in_release = tip_before
                .as_deref()
                .is_some_and(|t| main_exists && coderepo::is_ancestor(repo, &main, t));
            let left_behind = patch && tip_before.is_some() && !main_in_release;
            let mut move_block: Option<String> = None;
            let mut tag_block: Option<String> = None;
            let moves = has(ReleaseAction::MoveMain);
            let tags = has(ReleaseAction::Tag);
            if moves && !main_at_tip && !coderepo::is_clean(repo) {
                let why = format!(
                    "{} has uncommitted changes: commit or stash them first — nothing was changed",
                    repo.display()
                );
                blocks.push(why.clone());
                move_block = Some(why);
            }
            if (moves || tags) && !will_have_branch {
                let why = format!(
                    "{branch} does not exist in {}: promote {version} to its first stage, which \
                     makes it — nothing was changed",
                    repo.display()
                );
                blocks.push(why.clone());
                move_block.get_or_insert(why.clone());
                tag_block.get_or_insert(why);
            }
            if tags && coderepo::tag_exists(repo, version) {
                let why = format!(
                    "the tag {version} already exists in {} — nothing was changed",
                    repo.display()
                );
                blocks.push(why.clone());
                tag_block.get_or_insert(why);
            }
            if moves && !main_exists {
                let why = format!(
                    "the main branch {main} does not exist in {} — nothing was changed",
                    repo.display()
                );
                blocks.push(why.clone());
                move_block.get_or_insert(why);
            }
            // main must fast-forward to the release, so its tip afterwards is exactly the release
            // (decided 19 Oct 2026). A release missing main's commits is refused, never merged here
            // — except a patch of an older release, which leaves main where it is (FEAT-184, R-5).
            if moves && main_exists && !patch && !main_in_release && will_have_branch {
                let missing = tip_before
                    .as_deref()
                    .and_then(|t| coderepo::log_between(repo, t, &main).ok())
                    .unwrap_or_default();
                let why = format!(
                    "{main} has commits {branch} lacks: merge {main} into the release branch first \
                     — nothing was changed{}",
                    if missing.is_empty() {
                        String::new()
                    } else {
                        format!("\n  {}", missing.join("\n  "))
                    }
                );
                blocks.push(why.clone());
                move_block.get_or_insert(why);
            }
            // The tag names main's commit when main moved at an earlier stage (FEAT-212): main
            // must still be at the release tip.
            let earlier_move = gates[..target.min(gates.len())]
                .iter()
                .any(|(_, g)| g.on_enter.contains(&ReleaseAction::MoveMain));
            if tags && !moves && earlier_move && !left_behind && will_have_branch && !main_at_tip {
                let why = if main_in_release || !main_exists {
                    format!(
                        "{main} is not at {branch}: fast-forward it (`git merge --ff-only \
                         {branch}` on {main}) — nothing was changed"
                    )
                } else {
                    format!(
                        "{main} has commits {branch} lacks: merge {main} into the release branch \
                         first — nothing was changed"
                    )
                };
                blocks.push(why.clone());
                tag_block.get_or_insert(why);
            }
            // The notes and changelog carry the date a candidate was prepared on; main moving is
            // when they are dated today (DEF-001). A promotion that prepares writes today's date.
            let today = today_ymd();
            let stale = match (&tip_before, will_have_branch && !prepares) {
                (Some(t), true) => {
                    stale_dates(store, id, &project, &releases[index], repo, t, &today)
                }
                _ => Vec::new(),
            };
            let redates = moves && !main_at_tip && !left_behind && !stale.is_empty();
            if moves {
                let (does, noop) = if main_at_tip {
                    (format!("{main} is already at {branch}"), true)
                } else if left_behind {
                    (
                        format!(
                            "{main} has moved on, so this patch of an older release leaves it \
                             where it is"
                        ),
                        true,
                    )
                } else if prepares {
                    (
                        format!("fast-forwards {main} to {branch} after its preparation commit"),
                        false,
                    )
                } else if redates {
                    (
                        format!("dates the release {today} and fast-forwards {main} to {branch}"),
                        false,
                    )
                } else {
                    (
                        format!(
                            "fast-forwards {main} to {branch} ({})",
                            short(tip_before.as_deref().unwrap_or_default())
                        ),
                        false,
                    )
                };
                steps.push(step(ReleaseAction::MoveMain, does, noop, move_block));
            }
            if cut && !stale.is_empty() && !redates {
                let mut dates = stale.clone();
                dates.sort();
                dates.dedup();
                warnings.push(format!(
                    "{version}'s notes and changelog are dated {}, and today is {today}: run \
                     `kanbanr release redate {version}` to date them today{}",
                    dates.join(" and "),
                    if main_at_tip {
                        format!(", then push {main} again")
                    } else {
                        String::new()
                    }
                ));
            }
            // Draft notes that no longer name what ships, said before main moves or the cut
            // (DEF-078). The plan only reads (ADR-0005).
            let enters_main_or_cut = entered
                .iter()
                .any(|&i| i == cut_stage || gates[i].1.on_enter.contains(&ReleaseAction::MoveMain));
            if direction == Direction::Forward
                && branch_exists
                && enters_main_or_cut
                && let Ok(Some(stale)) = stale_draft(store, id, &project, &releases, &release, repo)
            {
                warnings.push(stale_draft_warning(version, &branch, &stale));
            }
            if tags {
                let does = if prepares {
                    format!("tags the preparation commit \"Release {version}\" as {version}")
                } else {
                    format!(
                        "tags {} \"Release {version}\" as {version}",
                        short(tip_before.as_deref().unwrap_or_default())
                    )
                };
                steps.push(step(ReleaseAction::Tag, does, false, tag_block));
            }

            // The conditions, against the repository as it is before the move.
            let pushed_in_play = requires.iter().any(|(c, _)| *c == ReleaseCheck::Pushed);
            if pushed_in_play {
                let remote = coderepo::remote_of(repo, &main);
                let (fetched, fetch_error) = match fetch {
                    Fetch::Try => match coderepo::fetch_branch(repo, &remote, &main) {
                        Ok(()) => (true, String::new()),
                        Err(e) => (false, e.to_string()),
                    },
                    Fetch::No => (false, String::new()),
                };
                origin = Some(OriginState {
                    tracking: coderepo::upstream_of(repo, &main)
                        .unwrap_or_else(|| format!("{remote}/{main}")),
                    fetched,
                    fetch_error,
                });
            }
            let move_stage = stage_holding(ReleaseAction::MoveMain);
            for (c, s) in &requires {
                let (holds, detail, fix) = match c {
                    ReleaseCheck::ItemsFinished => {
                        let (holds, detail) = items_finished(&preview);
                        (holds, detail, carried_fix(&preview))
                    }
                    ReleaseCheck::ItemsMerged => {
                        let (holds, detail) = items_merged(&project, version);
                        (holds, detail, merged_fix(&project, version, &branch))
                    }
                    ReleaseCheck::Prepared => {
                        let fix = match stage_holding(ReleaseAction::Prepare) {
                            Some(p) => format!("promote {version} to {p}, which prepares it"),
                            None => "give a stage the prepare action: `kanbanr config \
                                     release-stage <stage> --on-enter prepare`"
                                .to_string(),
                        };
                        if cadence.release_prepare.writes_nothing() {
                            (true, "nothing is configured to prepare".to_string(), fix)
                        } else if has(ReleaseAction::Prepare) {
                            (true, "this promotion prepares it".to_string(), fix)
                        } else {
                            match &tip_before {
                                None => (false, format!("{branch} does not exist yet"), fix),
                                Some(tip) => {
                                    let recorded = with_recorded_notes(&project, &release);
                                    let (holds, detail) =
                                        prepared_at(repo, tip, &recorded, version, &branch);
                                    (holds, detail, fix)
                                }
                            }
                        }
                    }
                    ReleaseCheck::MainAtRelease => {
                        if moves {
                            (
                                true,
                                format!("this promotion fast-forwards {main} to {branch}"),
                                String::new(),
                            )
                        } else if main_at_tip {
                            (true, format!("{main} is at {branch}"), String::new())
                        } else if left_behind {
                            (
                                true,
                                format!("{main} has moved on; a patch leaves it where it is"),
                                String::new(),
                            )
                        } else if tip_before.is_some() && main_exists && !main_in_release {
                            let missing = tip_before
                                .as_deref()
                                .and_then(|t| coderepo::log_between(repo, t, &main).ok())
                                .unwrap_or_default();
                            (
                                false,
                                format!("{main} has commits {branch} lacks"),
                                format!(
                                    "merge {main} into {branch} first{}",
                                    if missing.is_empty() {
                                        String::new()
                                    } else {
                                        format!(": {}", missing.join("; "))
                                    }
                                ),
                            )
                        } else {
                            (
                                false,
                                format!("{main} is not at {branch}"),
                                match &move_stage {
                                    Some(m) => format!(
                                        "promote {version} to {m}, which fast-forwards {main}"
                                    ),
                                    None => format!("fast-forward {main} to {branch}"),
                                },
                            )
                        }
                    }
                    ReleaseCheck::Pushed => {
                        let remote = coderepo::remote_of(repo, &main);
                        let fix =
                            format!("push {main} (`git push {remote} {main}`), then wait for CI");
                        let tracking = origin
                            .as_ref()
                            .map(|o| o.tracking.clone())
                            .unwrap_or_default();
                        if prepares {
                            (
                                false,
                                "the preparation commit this promotion makes is not pushed"
                                    .to_string(),
                                fix,
                            )
                        } else {
                            match &tip_before {
                                None => (false, format!("{branch} does not exist yet"), fix),
                                Some(tip) if left_behind => {
                                    let on = coderepo::remote_branches_containing(repo, tip)
                                        .unwrap_or_default();
                                    match on.first() {
                                        Some(r) => (true, format!("{} is on {r}", short(tip)), fix),
                                        None => (
                                            false,
                                            format!("{} is on no remote branch", short(tip)),
                                            format!("push {branch} (`git push {remote} {branch}`)"),
                                        ),
                                    }
                                }
                                Some(tip) => match coderepo::upstream_of(repo, &main) {
                                    Some(up) if coderepo::is_ancestor(repo, tip, &up) => {
                                        (true, format!("{} is on {up}", short(tip)), fix)
                                    }
                                    Some(up) => {
                                        (false, format!("{} is not on {up}", short(tip)), fix)
                                    }
                                    None => (
                                        false,
                                        format!(
                                            "{main} has no remote-tracking branch ({tracking})"
                                        ),
                                        fix,
                                    ),
                                },
                            }
                        }
                    }
                    // Only a plan names it; the `after` conditions are added below.
                    ReleaseCheck::StagePassed => {
                        (true, "judged through after".to_string(), String::new())
                    }
                    // Only a plan names them; they are worked out after the checks.
                    ReleaseCheck::MergedItemsShip
                    | ReleaseCheck::LaterTestsGreen
                    | ReleaseCheck::UntestedAccepted => {
                        (true, "judged by the plan".to_string(), String::new())
                    }
                    ReleaseCheck::GatePassed => gate_passed(
                        store,
                        id,
                        cadence,
                        repo,
                        tip_before.as_deref(),
                        prepares,
                        version,
                        &branch,
                    ),
                    ReleaseCheck::TagPassed => tag_passed(store, id, cadence, &release),
                };
                conditions.push(PlanCondition {
                    check: *c,
                    stage: s.clone(),
                    holds,
                    detail,
                    fix: if holds { String::new() } else { fix },
                    refs: Vec::new(),
                    implied: implied.contains(c),
                });
            }
            for (g, s, on_tag) in &stage_gates {
                conditions.push(stage_gate_condition(
                    store,
                    id,
                    cadence,
                    Some(repo),
                    tip_before.as_deref(),
                    prepares,
                    version,
                    &branch,
                    &release,
                    g,
                    s,
                    *on_tag,
                ));
            }
        }
    }
    // `after`: read against the history before this move, so a promotion that enters the required
    // stage and the requiring one together does not count (FTR-021).
    if !afters.is_empty() {
        let done = entered_stages(&release, &stages);
        for (required, holder) in &afters {
            let (holds, detail, fix) = if done.contains(required) {
                let c = release.stages.iter().rev().find(|c| c.stage == *required);
                let when = c.map_or(String::new(), |c| {
                    format!(" on {} by {}", c.at.get(..10).unwrap_or(&c.at), c.by)
                });
                (true, format!("{required} was entered{when}"), String::new())
            } else {
                (
                    false,
                    format!(
                        "{required} has not been entered: the release is at {}",
                        if from.is_empty() { "no stage" } else { &from }
                    ),
                    format!(
                        "promote {version} to {required} first: kanbanr release promote {version} {required}"
                    ),
                )
            };
            conditions.push(PlanCondition {
                check: ReleaseCheck::StagePassed,
                stage: holder.clone(),
                holds,
                detail,
                fix,
                refs: Vec::new(),
                implied: false,
            });
        }
    }

    // Tests checked later (DEF-043): a stage the promotion enters, other than the cut, waits for
    // the tests of the release's items checked at it or before it (after the cut: at a stage after
    // the cut, since the cut's own are accepted there). The cut is R-3's.
    if direction == Direction::Forward && !empty {
        let due = tests_due(&project, cadence, version, &entered, cut_stage);
        for &s in entered.iter().filter(|&&s| s != cut_stage) {
            let found: Vec<(String, String)> = due
                .iter()
                .filter(|d| d.stage == s)
                .map(|d| (format!("{}/{}", d.code, d.requirement), d.detail.clone()))
                .collect();
            if found.is_empty() {
                continue;
            }
            let mut refs: Vec<String> = found.iter().map(|(r, _)| r.clone()).collect();
            refs.sort();
            refs.dedup();
            conditions.push(PlanCondition {
                check: ReleaseCheck::LaterTestsGreen,
                stage: stages[s].clone(),
                holds: false,
                detail: found
                    .iter()
                    .map(|(_, d)| d.as_str())
                    .collect::<Vec<_>>()
                    .join("; "),
                fix: "check them and record each result (kanbanr test <CODE> <R-n> <test> green \
                      --rev <sha>), then check again"
                    .to_string(),
                refs,
                implied: false,
            });
        }
    }
    // The cut names what ships untested, and waits for the person to accept exactly that
    // (DEF-043 R-3).
    if direction == Direction::Forward && cut && !empty {
        let shipping: Vec<String> = preview
            .iter()
            .filter(|p| p.ships)
            .map(|p| p.code.clone())
            .collect();
        let u = untested(&project, &shipping, cut_stage);
        let condition = if u.is_empty() {
            PlanCondition {
                check: ReleaseCheck::UntestedAccepted,
                stage: stages[cut_stage].clone(),
                holds: true,
                detail: "every shipping requirement has a green test".to_string(),
                fix: String::new(),
                refs: Vec::new(),
                implied: false,
            }
        } else {
            let mut refs: Vec<String> = u.iter().map(Untested::reference).collect();
            refs.sort();
            let mut accepted: Vec<String> = accept.iter().map(|a| a.trim().to_string()).collect();
            accepted.sort();
            accepted.dedup();
            let mut by_code: Vec<(String, Vec<String>)> = Vec::new();
            for x in &u {
                match by_code.iter_mut().find(|(c, _)| *c == x.code) {
                    Some((_, ids)) => ids.push(x.requirement.clone()),
                    None => by_code.push((x.code.clone(), vec![x.requirement.clone()])),
                }
            }
            let detail = by_code
                .iter()
                .map(|(c, ids)| {
                    format!(
                        "{c} {} {} tests not run: the cut ships {} unverified only if you accept \
                         that",
                        ids.join(", "),
                        if ids.len() == 1 { "has" } else { "have" },
                        if ids.len() == 1 { "it" } else { "them" }
                    )
                })
                .collect::<Vec<_>>()
                .join("; ");
            let holds = accepted == refs;
            PlanCondition {
                check: ReleaseCheck::UntestedAccepted,
                stage: stages[cut_stage].clone(),
                holds,
                detail,
                fix: if holds {
                    String::new()
                } else {
                    "run them and record the results, or accept shipping them unverified on the \
                     Releases page (the notes will name them)"
                        .to_string()
                },
                refs,
                implied: false,
            }
        };
        conditions.push(condition);
    }

    // A promotion that tags or ships never carries merged work away (DEF-029): the code is in the
    // tag. `items_finished`, where a stage names it, already refuses every carry.
    if direction == Direction::Forward
        && (cut || ships)
        && !requires
            .iter()
            .any(|(c, _)| *c == ReleaseCheck::ItemsFinished)
    {
        let held = merged_but_carried(&project, &preview);
        let holder = stages[if cut { cut_stage } else { last }].clone();
        let (holds, detail, fix) = if held.is_empty() {
            let n = preview.len();
            (
                true,
                format!("{n} planned item(s), no merged one would carry over"),
                String::new(),
            )
        } else {
            let detail = held
                .iter()
                .map(|(c, why)| format!("{c} is merged into {version} but would carry over: {why}"))
                .collect::<Vec<_>>()
                .join("; ");
            let fix = held
                .iter()
                .map(|(c, _)| {
                    format!(
                        "{c}: give what it lacks on the Review page (kanbanr check {c} lists it), or plan it into another release"
                    )
                })
                .collect::<Vec<_>>()
                .join("; ");
            (false, detail, fix)
        };
        conditions.push(PlanCondition {
            check: ReleaseCheck::MergedItemsShip,
            stage: holder,
            holds,
            detail,
            fix,
            refs: Vec::new(),
            implied: false,
        });
    }

    let reason = reason.trim();
    let needs_reason = direction == Direction::Back && reason.is_empty();
    let mut missing: Vec<String> = Vec::new();
    if empty {
        missing.push(empty_release(version));
    }
    if needs_reason {
        missing.push(format!(
            "moving {version} back from {from} to {stage} needs a reason (--reason)"
        ));
    }
    if direction == Direction::Again && !awaiting && steps.iter().all(|s| s.noop) && !empty {
        missing.push(format!("{version} is already at {stage}"));
    }
    for c in conditions.iter().filter(|c| !c.holds) {
        if !missing.contains(&c.fix) {
            missing.push(c.fix.clone());
        }
    }
    for b in &blocks {
        if !missing.contains(b) {
            missing.push(b.clone());
        }
    }
    let button_for = |i: usize| button_text(&stages, cut_stage, last, version, i);
    let tag_ready = missing.is_empty();
    let button = match direction {
        _ if awaiting && tag_ready => format!("Ship {version}"),
        _ if awaiting => "Waiting for the tag workflow".to_string(),
        Direction::Forward => button_for(target),
        Direction::Again => format!("Promote {version} to {stage} again"),
        Direction::Back => format!("Move {version} back to {stage}"),
    };
    let after = if direction == Direction::Back {
        String::new()
    } else if target == cut_stage {
        let push = if has(ReleaseAction::Tag) {
            format!("push the tag: `git push origin {version}`")
        } else {
            String::new()
        };
        if cut_stage < last {
            let then = format!(
                "run your CI on the tag and record the result, then {}",
                button_for(target + 1)
            );
            if push.is_empty() {
                then
            } else {
                format!("{push}, {then}")
            }
        } else if cadence.tag_waits() {
            let then = "let the tag workflow run, then confirm its result".to_string();
            if push.is_empty() {
                then
            } else {
                format!("{push}, {then}")
            }
        } else {
            push
        }
    } else if target == last {
        String::new()
    } else if target > cut_stage {
        format!("then {}", button_for(target + 1))
    } else {
        let next = &gates[target + 1].1;
        let push = if next.requires.contains(&ReleaseCheck::Pushed) {
            format!("push {main}, wait for CI, then ")
        } else {
            "then ".to_string()
        };
        format!("{push}{}", button_for(target + 1))
    };
    let tag_commit = match (repo, has(ReleaseAction::Tag)) {
        (Some(repo), true) => {
            if prep.is_some() {
                Some(CommitLine {
                    sha: String::new(),
                    subject: format!(
                        "Release {version}: version, changelog and notes (made by this promotion)"
                    ),
                })
            } else {
                let at = if release_tip.is_empty() {
                    base.clone()
                } else {
                    release_tip.clone()
                };
                coderepo::git(repo, &["log", "-1", "--format=%H%x1f%s", &at])
                    .ok()
                    .and_then(|l| {
                        let (sha, subject) = l.split_once('\u{1f}')?;
                        Some(CommitLine {
                            sha: sha.to_string(),
                            subject: subject.to_string(),
                        })
                    })
            }
        }
        _ => None,
    };
    warnings.extend(delegated_waiting(store, id, version));
    // At the tag: whether katalogr's views of the docs will be saved (FTR-016). Read-only.
    if cut {
        warnings.push(crate::katalogr::snapshot::cut_warning(
            store,
            id,
            version,
            &crate::katalogr::snapshot::current_settings(),
        ));
    }
    let plan = ReleasePlan {
        version: version.to_string(),
        from,
        to: stage.clone(),
        direction: match direction {
            Direction::Forward => "forward",
            Direction::Back => "back",
            Direction::Again => "again",
        }
        .to_string(),
        cut,
        confirm,
        ships,
        awaiting,
        tag: tag_result(store, id, cadence, &release),
        returned: returned.clone(),
        button,
        ready: missing.is_empty(),
        missing,
        conditions,
        steps,
        preview: if ships { preview } else { Vec::new() },
        tag_commit,
        release_tip,
        needs_reason,
        origin,
        after,
        repo: repo.is_some(),
        empty,
        warnings,
        again: None,
    };
    Ok(Worked {
        plan,
        releases,
        index,
        direction,
        stage,
        branch,
        base,
        make_line,
        adopt,
        main,
        prep,
        blocks,
        empty,
        patch,
    })
}

/// A shipping requirement whose tests have none green (DEF-043): what the cut asks the person to
/// accept, and what the notes name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Untested {
    pub code: String,
    pub requirement: String,
    pub text: String,
    /// Its tests, none of them green.
    pub tests: Vec<String>,
}

impl Untested {
    /// `FEAT-005/R-2`.
    pub fn reference(&self) -> String {
        format!("{}/{}", self.code, self.requirement)
    }
}

/// The requirements of `codes` (in `project`) that have tests and none green, except those whose
/// not-green tests all wait for a stage after `cut_stage`. Sorted by code, then requirement id.
pub fn untested(project: &Project, codes: &[String], cut_stage: usize) -> Vec<Untested> {
    let cadence = &project.config.cadence;
    let stages = cadence.stages();
    let after_cut = |at: &str| {
        cadence
            .stage_for_check(at)
            .and_then(|n| stages.iter().position(|s| *s == n))
            .is_some_and(|i| i > cut_stage)
    };
    let mut found: Vec<Untested> = Vec::new();
    for f in project.features.iter().filter(|f| codes.contains(&f.code)) {
        let Some(def) = f.definition.as_ref() else {
            continue;
        };
        for r in &def.requirements {
            if r.tests.is_empty()
                || r.tests.iter().any(|t| t.state == TestState::Green)
                || r.tests.iter().all(|t| after_cut(&t.at))
            {
                continue;
            }
            found.push(Untested {
                code: f.code.clone(),
                requirement: r.id.clone(),
                text: r.text.trim().to_string(),
                tests: r.tests.iter().map(|t| t.name.clone()).collect(),
            });
        }
    }
    // R-2 before R-10.
    let number = |id: &str| {
        id.trim_start_matches("R-")
            .parse::<u64>()
            .map_or((1, 0, id.to_string()), |n| (0, n, String::new()))
    };
    found.sort_by(|a, b| {
        a.code
            .cmp(&b.code)
            .then_with(|| number(&a.requirement).cmp(&number(&b.requirement)))
    });
    found
}

/// The "Not verified in this release" section of the notes (DEF-043): each requirement the person
/// accepted shipping untested at the cut, with its text and its tests not run. Empty when none was.
fn not_verified_section(project: &Project, release: &Release) -> String {
    let accepted: Vec<&String> = release
        .stages
        .iter()
        .flat_map(|c| &c.accepted_untested)
        .collect();
    if accepted.is_empty() {
        return String::new();
    }
    let mut out = String::from("\n## Not verified in this release\n\n");
    for reference in accepted {
        let (code, id) = reference.split_once('/').unwrap_or((reference, ""));
        let r = project
            .features
            .iter()
            .find(|f| f.code == code)
            .and_then(|f| f.definition.as_ref())
            .and_then(|d| d.requirements.iter().find(|r| r.id == id));
        let (text, tests) = match r {
            Some(r) => (
                r.text.trim().to_string(),
                r.tests
                    .iter()
                    .filter(|t| t.state != TestState::Green)
                    .map(|t| t.name.as_str())
                    .collect::<Vec<_>>()
                    .join(", "),
            ),
            None => (String::new(), String::new()),
        };
        out.push_str(&format!("- {code} {id}: {text} (not run: {tests})\n"));
    }
    out
}

/// Why a release with nothing planned into it cannot be promoted, and how to plan into it.
pub fn empty_release(version: &str) -> String {
    format!("{version} has no items: plan some in with `kanbanr release plan {version} <CODE>…`")
}

/// Items planned into the release whose code is merged but which the cut would carry over, with
/// what each lacks (DEF-029). Work not done or not merged is not listed: it is carried.
fn merged_but_carried(project: &Project, preview: &[CutPreview]) -> Vec<(String, String)> {
    preview
        .iter()
        .filter(|p| !p.ships)
        .filter(|p| {
            project.features.iter().any(|f| {
                f.code == p.code
                    && crate::gitmodel::is_integrated(&project.config, &f.status)
                    && !project.config.is_no_op(&f.status)
            })
        })
        .map(|p| (p.code.clone(), p.why.clone()))
        .collect()
}

fn items_finished(preview: &[CutPreview]) -> (bool, String) {
    let carried: Vec<&str> = preview
        .iter()
        .filter(|p| !p.ships)
        .map(|p| p.code.as_str())
        .collect();
    if carried.is_empty() {
        (
            true,
            format!("{} planned item(s), all finished", preview.len()),
        )
    } else {
        (false, format!("{} would carry over", carried.join(", ")))
    }
}

/// The planned items that are not merged yet, with the status each is at (the `items_merged`
/// check). An item in a no-op status is not counted.
fn unmerged(project: &Project, version: &str) -> (usize, Vec<(String, String)>) {
    let planned: Vec<_> = project
        .features
        .iter()
        .filter(|f| f.release.as_deref() == Some(version) && !project.config.is_no_op(&f.status))
        .collect();
    let behind = planned
        .iter()
        .filter(|f| !crate::gitmodel::is_integrated(&project.config, &f.status))
        .map(|f| (f.code.clone(), f.status.clone()))
        .collect();
    (planned.len(), behind)
}

fn items_merged(project: &Project, version: &str) -> (bool, String) {
    let (planned, behind) = unmerged(project, version);
    if behind.is_empty() {
        (true, format!("{planned} planned item(s), all merged"))
    } else {
        let list: Vec<String> = behind
            .iter()
            .map(|(c, s)| format!("{c} is at {s}"))
            .collect();
        (false, list.join(", "))
    }
}

/// What to do about each planned item not merged into `branch`, the release's branch (DEF-077):
/// the move that integrates it, from the project folder.
fn merged_fix(project: &Project, version: &str, branch: &str) -> String {
    let roles = project.config.roles();
    let target = roles
        .status(crate::config::Role::Integrate)
        .map(str::to_string)
        .or_else(|| {
            let c = &project.config;
            let end = |s: &&String| crate::graph::is_terminal_status(c, s) && !c.is_no_op(s);
            c.statuses.iter().rev().find(end).cloned()
        })
        .unwrap_or_default();
    unmerged(project, version)
        .1
        .iter()
        .map(|(c, status)| {
            format!(
                "{c} is at {status}: integrate it into {branch} with `kanbanr feature move {c} \"{target}\"` \
                 from the project folder (it merges {c}'s branch), or plan it into another release"
            )
        })
        .collect::<Vec<_>>()
        .join("; ")
}

/// The stages of `stages` (the project's, in order) the release has been moved forward into. The
/// stage changes are read oldest first: a change into a stage at or after the previous one counts,
/// a change back to an earlier stage does not, and a stage a named promotion jumped over leaves no
/// change (FTR-021). A change to a stage no longer in the list never counts. An undo (DEF-034)
/// takes the stage it undid back out of the set.
pub fn entered_stages(release: &Release, stages: &[String]) -> BTreeSet<String> {
    let mut entered = BTreeSet::new();
    let mut previous: Option<usize> = None;
    for c in &release.stages {
        if !c.undoes.is_empty() {
            entered.remove(&c.undoes);
            previous = stages.iter().position(|s| *s == c.stage);
            continue;
        }
        let Some(at) = stages.iter().position(|s| *s == c.stage) else {
            continue;
        };
        if previous.is_none_or(|p| at >= p) {
            entered.insert(c.stage.clone());
        }
        previous = Some(at);
    }
    entered
}

fn carried_fix(preview: &[CutPreview]) -> String {
    preview
        .iter()
        .filter(|p| !p.ships)
        .map(|p| {
            format!(
                "{} carries over: {}. Finish it, or plan it into another release",
                p.code, p.why
            )
        })
        .collect::<Vec<_>>()
        .join("; ")
}

/// Whether the release tip already carries what `prepare` writes (the `prepared` check).
fn prepared_at(
    repo: &Path,
    tip: &str,
    project: &Project,
    version: &str,
    branch: &str,
) -> (bool, String) {
    let cfg = &project.config.cadence.release_prepare;
    let ph = match crate::releaseprep::Placeholders::new(version, "", &today_ymd()) {
        Ok(p) => p,
        Err(e) => return (false, e),
    };
    let read = |path: &str| {
        coderepo::read_blob(repo, tip, path)
            .ok()
            .flatten()
            .map(|(_, t)| t)
    };
    let mut lacking = Vec::new();
    for f in &cfg.version_files {
        let ok = read(&f.path).is_some_and(|t| {
            crate::releaseprep::names_version(&t, &f.path, f.pattern.as_deref(), &ph.number)
        });
        // Several entries may name one file (a lockfile's crates); it is listed once.
        if !ok && !lacking.contains(&f.path) {
            lacking.push(f.path.clone());
        }
    }
    if let Some(c) = &cfg.changelog {
        match read(c) {
            Some(t) if crate::releaseprep::has_heading(&t, &ph.number) => {
                if crate::releaseprep::section_body(&t, &ph.number)
                    .is_some_and(|b| b.trim().is_empty())
                {
                    lacking.push(format!("{c} (## [{}] is empty)", ph.number));
                }
            }
            _ => lacking.push(format!("{c} (## [{}])", ph.number)),
        }
    }
    if let Some(n) = &cfg.notes {
        let path = crate::releaseprep::expand(n, &ph);
        if read(&path).is_none() {
            lacking.push(path);
        }
    }
    if lacking.is_empty() {
        (true, format!("{branch} carries {}", ph.number))
    } else {
        (
            false,
            format!(
                "{branch} does not carry {} yet: {}",
                ph.number,
                lacking.join(", ")
            ),
        )
    }
}

/// What `prepare` would commit onto `branch` at `tip`, worked out without writing anything: the
/// files that change and the commit message. A missing file or a match that finds nothing is a
/// refusal naming the file.
#[allow(clippy::too_many_arguments)]
fn work_prepare(
    store: &Store,
    id: &str,
    project: &Project,
    releases: &[Release],
    index: usize,
    repo: &Path,
    tip: &str,
    branch: &str,
    command: &str,
) -> std::result::Result<PrepWork, String> {
    use crate::releaseprep as prep;
    let cfg = &project.config.cadence.release_prepare;
    let release = &releases[index];
    let ph = prep::Placeholders::new(&release.version, &release.name, &today_ymd())?;
    // Where this branch has the book: today's paths, or earlier ones on an older branch (MNT-002).
    let paths = prepare_paths(store, id, project, release, &ph, repo, tip, branch)?;
    let mut files: Vec<(String, String)> = Vec::new();
    fn put(files: &mut Vec<(String, String)>, path: &str, content: String) {
        match files.iter_mut().find(|(p, _)| p == path) {
            Some(f) => f.1 = content,
            None => files.push((path.to_string(), content)),
        }
    }
    let read = |files: &Vec<(String, String)>, path: &str| -> std::result::Result<String, String> {
        prep::check_repo_path(path)?;
        if let Some((_, c)) = files.iter().find(|(p, _)| p == path) {
            return Ok(c.clone());
        }
        coderepo::read_blob(repo, tip, path)
            .map_err(|e| e.to_string())?
            .map(|(_, t)| t)
            .ok_or_else(|| format!("{path} does not exist on {branch}"))
    };
    let mut parts: Vec<String> = Vec::new();
    let mut notes_said: Vec<String> = Vec::new();
    let mut version_changed = false;
    for f in &cfg.version_files {
        let text = read(&files, &f.path)?;
        let set = prep::set_version(&text, &f.path, f.pattern.as_deref(), &ph.number)?;
        if set != text {
            version_changed = true;
            put(&mut files, &f.path, set);
        }
    }
    if version_changed {
        parts.push(format!("the version {}", ph.number));
    }
    if cfg.version_files.is_empty() {
        notes_said.push(
            "no version files configured: `kanbanr config release-prepare --version-file <path>`"
                .to_string(),
        );
    }
    // What ships, once: the changelog section and the draft notes are both written from it.
    let mut shipping: Vec<FeatureItem> = Vec::new();
    if cfg.changelog.is_some() || cfg.notes.is_some() {
        let shipping_codes: Vec<String> = cut_preview(store, id, &release.version)
            .map_err(|e| e.to_string())?
            .into_iter()
            .filter(|p| p.ships)
            .map(|p| p.code)
            .collect();
        shipping = project
            .features
            .iter()
            .filter(|f| shipping_codes.contains(&f.code))
            .cloned()
            .collect();
        shipping.sort_by(|a, b| a.code.cmp(&b.code));
    }
    if let Some(c) = &cfg.changelog {
        let text = read(&files, c)?;
        let is_empty =
            |t: &str| prep::section_body(t, &ph.number).is_some_and(|b| b.trim().is_empty());
        // The section's text from what ships, when it can be filled.
        let fill = |t: &str| -> std::result::Result<String, String> {
            let items: Vec<prep::ChangelogItem> = shipping
                .iter()
                .map(|f| prep::ChangelogItem {
                    kind: f.kind.clone().unwrap_or_default(),
                    code: f.code.clone(),
                    title: f.title.clone(),
                })
                .collect();
            prep::fill_section(t, &ph.number, &prep::changelog_entries(&items))
                .map_err(|e| format!("{c}: {e}"))
        };
        let from = shipping
            .iter()
            .map(|f| f.code.clone())
            .collect::<Vec<_>>()
            .join(", ");
        let write = |files: &mut Vec<(String, String)>, new: String| {
            for copy in &paths.changelog_copies {
                prep::check_repo_path(copy)?;
                put(files, copy, new.clone());
            }
            put(files, c, new);
            Ok::<(), String>(())
        };
        match prep::date_changelog(&text, &ph)? {
            Some(dated) if !is_empty(&dated) => {
                write(&mut files, dated)?;
                parts.push("the changelog heading".to_string());
            }
            Some(dated) if !shipping.is_empty() => {
                write(&mut files, fill(&dated)?)?;
                parts.push(format!("the changelog section (from {from})"));
            }
            Some(_) => notes_said.push(format!(
                "{c}: nothing to put under ## [{}] yet ([Unreleased] is empty and nothing planned \
                 has finished), so it is left as it is; write the section with \
                 `kanbanr release notes {} --changelog <file>`",
                ph.number, release.version
            )),
            None if prep::has_heading(&text, &ph.number) => {
                if is_empty(&text) && !shipping.is_empty() {
                    write(&mut files, fill(&text)?)?;
                    parts.push(format!("the changelog section (from {from})"));
                } else {
                    notes_said.push(format!("{c} already has ## [{}]", ph.number));
                }
            }
            None => notes_said.push(format!(
                "{c} has no ## [Unreleased] heading, so it is left as it is"
            )),
        }
    }
    let mut notes_path = String::new();
    let mut notes_found = String::new();
    let mut drafted_from: Vec<String> = Vec::new();
    if let (Some(n), Some(path)) = (&cfg.notes, paths.notes.clone()) {
        prep::check_repo_path(&path)?;
        notes_found = path.clone();
        let existing = match files.iter().find(|(p, _)| *p == path) {
            Some((_, t)) => Some(t.clone()),
            None => coderepo::read_blob(repo, tip, &path)
                .map_err(|e| e.to_string())?
                .map(|(_, t)| t),
        };
        let parent = releases
            .iter()
            .find(|r| !release.parent.is_empty() && r.version == release.parent);
        let link = match parent {
            // From the template this patch's notes came from, so an old branch links its
            // parent's notes beside them (MNT-002); today's when the path was recorded.
            Some(p) => {
                parent_notes_link(Some(paths.notes_template.as_deref().unwrap_or(n)), &path, p)?
            }
            None => None,
        };
        let ships: Vec<String> = shipping.iter().map(|f| f.code.clone()).collect();
        // An untouched draft that no longer names what ships is drafted again (DEF-078 R-3);
        // a current draft, and notes written by hand, are kept.
        let stale = existing.as_deref().is_some_and(|t| {
            draft_codes(t, project, release, parent, link.as_deref()).is_some_and(|c| c != ships)
        });
        if existing.is_some() && !stale {
            notes_said.push(format!("{path} is already written, so it is kept"));
        } else {
            drafted_from = ships;
            put(
                &mut files,
                &path,
                notes(
                    release,
                    parent,
                    link.as_deref(),
                    &shipping,
                    &[],
                    &crate::gantt::fmt_date(crate::sprints::today()),
                ),
            );
            parts.push(
                if stale {
                    "draft notes again"
                } else {
                    "draft notes"
                }
                .to_string(),
            );
            notes_path = path;
        }
    }
    let mut listed = false;
    for l in &paths.listings {
        let path = prep::expand(&l.path, &ph);
        let text = read(&files, &path)?;
        if let Some(new) = prep::add_listing(
            &text,
            &prep::expand(&l.after, &ph),
            &prep::expand(&l.entry, &ph),
        )
        .map_err(|e| format!("{path} {e}"))?
        {
            listed = true;
            put(&mut files, &path, new);
        }
    }
    if listed && notes_path.is_empty() {
        parts.push("the notes listing".to_string());
    }
    notes_said.extend(paths.said);
    let does = if files.is_empty() {
        let mut said = vec!["nothing to change: it is already prepared".to_string()];
        said.extend(notes_said);
        said.join("; ")
    } else {
        let joined = match parts.len() {
            0 => "its files".to_string(),
            1 => parts[0].clone(),
            n => format!("{} and {}", parts[..n - 1].join(", "), parts[n - 1]),
        };
        let mut s = format!("commits {joined} to {branch}");
        if !notes_said.is_empty() {
            s.push_str(&format!(" ({})", notes_said.join("; ")));
        }
        s
    };
    let mut message = format!(
        "Release {}: version, changelog and notes\n\nPrepared by `{command}`:\n",
        release.version
    );
    for (p, _) in &files {
        message.push_str(&format!("- {p}\n"));
    }
    if !notes_path.is_empty() {
        if drafted_from.is_empty() {
            message.push_str("Draft notes: nothing planned has finished yet.\n");
        } else {
            message.push_str(&format!("Draft notes from {}.\n", drafted_from.join(", ")));
        }
    }
    message.push_str(&format!(
        "\n[no-ref] release preparation, made by kanbanr\nKanbanr-Release: {}\n",
        release.version
    ));
    Ok(PrepWork {
        files,
        message,
        notes: notes_path,
        notes_found,
        does,
    })
}

/// How [`promote_with`] runs.
#[derive(Debug, Clone, Copy)]
pub struct PromoteOptions<'a> {
    /// The release tip the caller's plan showed: if the branch has moved since, the promotion is
    /// refused.
    pub expect_tip: Option<&'a str>,
    pub fetch: Fetch,
    /// Where the promotion was asked for (DEF-028), recorded on the stage change.
    pub origin: &'a str,
    /// The untested requirements the person accepts shipping at the cut, as `CODE/R-n`
    /// (DEF-043). Empty: none accepted.
    pub accept_untested: &'a [String],
}

/// A git step taken, and how to take it back.
enum Undo {
    DeleteBranch(String),
    RemoveCommit {
        branch: String,
        old: String,
        new: String,
    },
    ResetMain {
        branch: String,
        to: String,
    },
    DeleteTag(String),
}

/// Take back every step, newest first; the error that stopped the promotion says whether that
/// worked. With nothing taken, the error is as it was.
fn undo_all(repo: Option<&Path>, undo: Vec<Undo>, e: CoreError) -> CoreError {
    let Some(repo) = repo else {
        return e;
    };
    if undo.is_empty() {
        return e;
    }
    let mut first = None;
    for u in undo.into_iter().rev() {
        let r = match u {
            Undo::DeleteBranch(b) => coderepo::delete_branch(repo, &b),
            Undo::RemoveCommit { branch, old, new } => {
                coderepo::undo_commit(repo, &branch, &old, &new)
            }
            Undo::ResetMain { branch, to } => coderepo::reset_branch_to(repo, &branch, &to),
            Undo::DeleteTag(t) => coderepo::delete_tag(repo, &t),
        };
        if let Err(err) = r {
            first.get_or_insert(err);
        }
    }
    rolled_back(e, first)
}

/// Move a release to the next stage, or to the named one (FEAT-183), doing what the stages it
/// enters say (FEAT-212). See [`promote_with`]; this fetches main when `pushed` is in play and
/// does not compare the release tip with a plan.
pub fn promote(
    store: &Store,
    id: &str,
    version: &str,
    to: Option<&str>,
    by: &str,
    reason: &str,
    repo: Option<&Path>,
) -> Result<Promoted> {
    promote_with(
        store,
        id,
        version,
        to,
        by,
        reason,
        repo,
        PromoteOptions {
            expect_tip: None,
            fetch: Fetch::Try,
            origin: "",
            accept_untested: &[],
        },
    )
}

/// Move a release to the next stage, or to the named one (FEAT-183, FEAT-212).
///
/// A forward move takes the entry actions of every stage it passes or enters — `branch`,
/// `prepare`, `move_main`, `tag`, in that order — and needs every condition those stages require.
/// By default (no `cadence.release_gates`) the first stage makes the release branch and the last
/// fast-forwards main and tags the release, as before. The last stage is always the cut. A move to
/// an earlier stage needs a `reason` and is a board change only; nothing ever moves back from
/// production, and main never moves back. Promoting to the stage it is at takes that stage's
/// actions again, when any of them would change something.
///
/// **Nothing changes unless everything can**: the whole plan is worked out first and refused with
/// every missing condition if it is not ready; then the git steps; then the board — and if a step
/// or the board fails, every git step taken is undone, newest first.
#[allow(clippy::too_many_arguments)]
pub fn promote_with(
    store: &Store,
    id: &str,
    version: &str,
    to: Option<&str>,
    by: &str,
    reason: &str,
    repo: Option<&Path>,
    opts: PromoteOptions,
) -> Result<Promoted> {
    cadence_on(store, id)?;
    let by = by.trim();
    if by.is_empty() {
        return Err(CoreError::Unsupported(
            "a stage change must name who made it: pass `by` (the CLI defaults it to the board's \
             commit identity)"
                .into(),
        ));
    }
    let w = work_out(
        store,
        id,
        version,
        to,
        reason,
        repo,
        opts.fetch,
        opts.accept_untested,
    )?;
    // An acceptance is of exactly what the page showed (DEF-043): if the list moved since, the
    // person looks again. An acceptance given when nothing is untested is ignored.
    let untested_refs: Vec<String> = w
        .plan
        .conditions
        .iter()
        .find(|c| c.check == ReleaseCheck::UntestedAccepted && !c.refs.is_empty())
        .map(|c| c.refs.clone())
        .unwrap_or_default();
    if !opts.accept_untested.is_empty() && !untested_refs.is_empty() {
        let mut given: Vec<String> = opts
            .accept_untested
            .iter()
            .map(|a| a.trim().to_string())
            .collect();
        given.sort();
        given.dedup();
        if given != untested_refs {
            return Err(CoreError::Unsupported(format!(
                "the untested requirements changed since the page showed them: now {}",
                untested_refs.join(", ")
            )));
        }
    }
    if !w.plan.ready {
        return Err(refusal(&w));
    }
    if let Some(expect) = opts.expect_tip.map(str::trim).filter(|e| !e.is_empty())
        && expect != w.plan.release_tip
    {
        return Err(CoreError::Unsupported(format!(
            "{} moved since the plan you saw (now {}): look again",
            w.branch,
            if w.plan.release_tip.is_empty() {
                "gone"
            } else {
                short(&w.plan.release_tip)
            }
        )));
    }
    let taken: Vec<&PlanStep> = w.plan.steps.iter().filter(|s| !s.noop).collect();
    let reason = reason.trim();
    let change = StageChange {
        stage: w.stage.clone(),
        by: by.to_string(),
        at: crate::now_rfc3339(),
        origin: opts.origin.to_string(),
        accepted_untested: untested_refs,
        extra: Default::default(),
        reason: if w.direction == Direction::Again && !w.plan.awaiting {
            let names: Vec<&str> = taken.iter().map(|s| s.action.name()).collect();
            let again = format!("again: {}", names.join(", "));
            if reason.is_empty() {
                again
            } else {
                format!("{again} — {reason}")
            }
        } else if w.plan.awaiting && reason.is_empty() {
            // The evidence is on the board already: the passed result, with its run link.
            let found = w.plan.tag.as_ref().and_then(|t| t.result.as_ref());
            match found {
                Some(r) if !r.url.is_empty() => format!("tag workflow passed: {}", r.url),
                Some(r) => format!(
                    "tag workflow passed: {} on {} at {}",
                    r.name,
                    short(&r.commit),
                    r.at
                ),
                None => "tag workflow passed".to_string(),
            }
        } else {
            reason.to_string()
        },
        ..Default::default()
    };
    let mut releases = w.releases.clone();
    let index = w.index;
    let original = releases.clone();
    let mut done = Promoted {
        release: releases[index].clone(),
        from: w.plan.from.clone(),
        to: w.stage.clone(),
        branch_created: String::new(),
        branch_adopted: String::new(),
        tagged: String::new(),
        main_branch: String::new(),
        preview: Vec::new(),
        notes: None,
        forward_merge: Vec::new(),
        forward_into: String::new(),
        forward_next: String::new(),
        steps: Vec::new(),
        prepared: None,
        main_moved: None,
        next: String::new(),
        origin: w.plan.origin.clone(),
        snapshot: None,
    };

    // Back a stage: a decision someone made, so the reason is required (FEAT-183, Q2). Board only.
    if w.direction == Direction::Back {
        let r = &mut releases[index];
        r.stage = w.stage.clone();
        r.stages.push(change);
        done.release = r.clone();
        save(store, id, &releases)?;
        return Ok(done);
    }

    // The git steps, in order, each with its undo.
    let mut undo: Vec<Undo> = Vec::new();
    for step in &taken {
        let Some(repo) = repo else {
            return Err(needs_repo(version, &w.stage));
        };
        let r: Result<()> = match step.action {
            ReleaseAction::Branch if w.adopt => {
                // Adopted: the branch is already where kanbanr would make it, so nothing is
                // made and nothing is undone; only the board records it (DEF-071).
                releases[index].branch = w.branch.clone();
                releases[index].branch_adopted = true;
                done.branch_adopted = w.branch.clone();
                Ok(())
            }
            ReleaseAction::Branch => (|| {
                if let Some((line, from)) = &w.make_line {
                    coderepo::create_branch_from(repo, line, from)?;
                }
                coderepo::create_branch_from(repo, &w.branch, &w.base)?;
                undo.push(Undo::DeleteBranch(w.branch.clone()));
                done.branch_created = w.branch.clone();
                releases[index].branch = w.branch.clone();
                Ok(())
            })(),
            ReleaseAction::Prepare => (|| {
                let prep = w
                    .prep
                    .as_ref()
                    .ok_or_else(|| CoreError::Unsupported("nothing to prepare".into()))?;
                let (old, new) =
                    coderepo::commit_files(repo, &w.branch, &prep.files, &prep.message)?;
                undo.push(Undo::RemoveCommit {
                    branch: w.branch.clone(),
                    old,
                    new: new.clone(),
                });
                if releases[index].notes_path.is_empty() {
                    releases[index].notes_path = prep.notes_found.clone();
                }
                done.prepared = Some(Prepared {
                    sha: new,
                    files: prep.files.iter().map(|(p, _)| p.clone()).collect(),
                    notes: prep.notes.clone(),
                });
                Ok(())
            })(),
            ReleaseAction::MoveMain => (|| {
                // Main moves with the date of the day it moves (DEF-001).
                let project = with_recorded_notes(&store.load_meta(id)?, &releases[index]);
                let at = coderepo::rev_parse(repo, &w.branch)?;
                let ymd = today_ymd();
                let files = redate_files(store, id, &project, &releases[index], repo, &at, &ymd)?;
                if !files.is_empty() {
                    let message = redate_message(version, &ymd, by);
                    let (old, new) = coderepo::commit_files(repo, &w.branch, &files, &message)?;
                    undo.push(Undo::RemoveCommit {
                        branch: w.branch.clone(),
                        old,
                        new,
                    });
                }
                let tip = coderepo::rev_parse(repo, &w.branch)?;
                let previous = coderepo::fast_forward(repo, &w.main, &tip)?;
                undo.push(Undo::ResetMain {
                    branch: w.main.clone(),
                    to: previous.clone(),
                });
                done.main_moved = Some((previous, tip));
                done.main_branch = w.main.clone();
                Ok(())
            })(),
            ReleaseAction::Tag => (|| {
                let tip = coderepo::rev_parse(repo, &w.branch)?;
                coderepo::create_tag(repo, version, &tip, &format!("Release {version}"))?;
                undo.push(Undo::DeleteTag(version.to_string()));
                done.tagged = version.to_string();
                Ok(())
            })(),
        };
        if let Err(e) = r {
            return Err(undo_all(Some(repo), undo, e));
        }
        done.steps.push((*step).clone());
    }

    // What the release has that its integration branch lacks, once main moved or it was tagged.
    let mut forward: Vec<CommitLine> = Vec::new();
    let mut integration = String::new();
    if let Some(repo) = repo
        && (done.main_moved.is_some() || !done.tagged.is_empty())
    {
        let project = store.load_meta(id)?;
        integration = integration_of(store, id, &project, repo, &w.main);
        let main_at_tip =
            coderepo::rev_parse(repo, &w.main).ok() == coderepo::rev_parse(repo, &w.branch).ok();
        if !(integration == w.main && main_at_tip) {
            forward = coderepo::commits_between(repo, &integration, &w.branch)
                .unwrap_or_default()
                .into_iter()
                .map(|c| CommitLine {
                    sha: c.sha,
                    subject: c.subject,
                })
                .collect();
        }
    }

    // The board.
    if w.plan.ships || w.plan.cut {
        // Tagging and shipping read the release from the board, so a branch just made is recorded
        // first; if either is refused, the branch and the record are both taken back.
        let mut saved = false;
        if !done.branch_created.is_empty()
            || releases[index].notes_path != original[index].notes_path
        {
            if let Err(e) = save(store, id, &releases) {
                return Err(undo_all(repo, undo, e));
            }
            saved = true;
            done.release = releases[index].clone();
        }
        // The stage holding the tag action was entered: the tag is a fact about the code, and
        // the release is not shipped by it unless it is also the last stage (FTR-026).
        if w.plan.cut {
            let tag_change = (!w.plan.ships).then(|| change.clone());
            if let Err(e) = tag_release(store, id, version, repo, tag_change) {
                let err = undo_all(repo, undo, e);
                if saved {
                    let _ = save(store, id, &original);
                }
                return Err(err);
            }
            saved = true;
            // katalogr's views of the docs at the tagged commit, stored in this same board write
            // (FTR-016). Whatever happens to it, the tag stands and the promotion goes on.
            let mut tagged_now = load(store, id)?;
            if let Some(r) = tagged_now.iter_mut().find(|r| r.version == version) {
                let record = crate::katalogr::snapshot::snapshot_at_tag(
                    store,
                    id,
                    version,
                    repo,
                    &r.tag_commit.clone(),
                    &crate::katalogr::snapshot::current_settings(),
                );
                r.snapshot = Some(record.clone());
                done.snapshot = Some(record);
                if let Err(e) = save(store, id, &tagged_now) {
                    crate::katalogr::snapshot::remove_snapshot_folder(store, id, version);
                    let err = undo_all(repo, undo, e);
                    let _ = save(store, id, &original);
                    return Err(err);
                }
            }
            if !w.plan.ships {
                done.release = load(store, id)?
                    .into_iter()
                    .find(|r| r.version == version)
                    .unwrap_or_else(|| done.release.clone());
            }
        }
        if !w.plan.ships {
            done.forward_next = forward_next(version, &forward, &integration);
            done.forward_merge = forward;
            done.forward_into = integration;
            done.next = next_hint(store, id, version, repo, &done, &w.main);
            return Ok(done);
        }
        match ship_release(store, id, version, Some(change), by, opts.origin) {
            Ok(cut) => {
                let mut notes = cut.notes;
                // The notes that shipped, when there are some at the tip, replace the generated
                // text; a read that fails keeps the generated notes.
                let shipped_notes =
                    repo.and_then(|r| shipped_notes_at(r, store, id, &w.branch, &cut.release));
                let wrote = shipped_notes.is_some();
                if let Some(text) = shipped_notes {
                    notes = text;
                }
                if w.patch && !forward.is_empty() {
                    notes.push_str(&format!("\n## To merge forward into {integration}\n\n"));
                    for c in &forward {
                        notes.push_str(&format!(
                            "- {} {}\n",
                            &c.sha[..c.sha.len().min(12)],
                            c.subject
                        ));
                    }
                }
                // What shipped unverified, as the person accepted at the cut (DEF-043).
                let unverified = not_verified_section(&store.load_meta(id)?, &cut.release);
                notes.push_str(&unverified);
                // Where katalogr's views of the docs were saved at the cut (FTR-016).
                let system_views = crate::katalogr::snapshot::system_views_section(&cut.release);
                notes.push_str(&system_views);
                if wrote
                    || (w.patch && !forward.is_empty())
                    || !unverified.is_empty()
                    || !system_views.is_empty()
                {
                    store.write_doc(id, &cut.release.notes_doc, &notes)?;
                }
                done.release = cut.release;
                done.notes = Some(notes);
                done.preview = w.plan.preview.clone();
            }
            Err(e) => {
                if done.snapshot.as_ref().is_some_and(|s| s.is_saved()) {
                    crate::katalogr::snapshot::remove_snapshot_folder(store, id, version);
                }
                let err = undo_all(repo, undo, e);
                if saved {
                    let _ = save(store, id, &original);
                }
                return Err(err);
            }
        }
    } else {
        let r = &mut releases[index];
        r.stage = w.stage.clone();
        r.stages.push(change);
        done.release = r.clone();
        if let Err(e) = save(store, id, &releases) {
            return Err(undo_all(repo, undo, e));
        }
    }
    done.forward_next = forward_next(version, &forward, &integration);
    done.forward_merge = forward;
    done.forward_into = integration;
    done.next = next_hint(store, id, version, repo, &done, &w.main);
    Ok(done)
}

/// What `release undo` did (DEF-034).
#[derive(Debug, Clone, Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Undone {
    pub release: Release,
    /// The change pushed: `stage` is where the release is now, `undoes` the stage it undid.
    pub undone: StageChange,
    /// The stage the release is at now; empty for no stage.
    pub now_at: String,
    /// The branch deleted, when the undo took back the change that made it; else empty.
    pub branch_deleted: String,
    /// The commits the deleted branch held beyond main, every one kanbanr's.
    pub commits_removed: Vec<CommitLine>,
    /// Why the release branch was kept when the undo took back the change that recorded it: it
    /// was adopted, not made by kanbanr (DEF-071). Else empty.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub branch_kept: String,
}

/// Step a release's newest stage change back (DEF-034), while nothing has been pushed or tagged.
///
/// Only the newest change is ever undone; an earlier mistake is two undos. A change a merge sent
/// back (DEF-031), an undo, a stage that moved main or tagged, a tagged release, and a branch on a
/// remote, checked out, or holding a commit kanbanr did not write are refused, each with nothing
/// changed. Undoing the change that made the release branch deletes the branch. Raw data is kept:
/// the undo is a new change, and nothing is removed from `stages`.
pub fn undo_stage(
    store: &Store,
    id: &str,
    version: &str,
    by: &str,
    reason: &str,
    origin: &str,
    repo: Option<&Path>,
) -> Result<Undone> {
    let refuse = |m: String| Err(CoreError::Unsupported(m));
    // 1. The release, and who and why.
    let project = cadence_on(store, id)?;
    let cadence = &project.config.cadence;
    let mut releases = load(store, id)?;
    let Some(index) = releases.iter().position(|r| r.version == version) else {
        return refuse(format!("no release {version}"));
    };
    let release = releases[index].clone();
    if release.state != ReleaseState::Planned {
        return refuse(format!(
            "{version} has shipped: a release never moves back from production"
        ));
    }
    if !release.superseded_by.is_empty() {
        return refuse(format!(
            "{version} was superseded by {}: it never ships, and its tag stays in the repository",
            release.superseded_by
        ));
    }
    if !release.tagged_at.is_empty() {
        return refuse(format!(
            "{version} is tagged: a tag is never undone; start a patch release instead"
        ));
    }
    let by = by.trim();
    if by.is_empty() {
        return refuse(
            "a stage change must name who made it: pass `by` (the CLI defaults it to the board's \
             commit identity)"
                .into(),
        );
    }
    let reason = reason.trim();
    if reason.is_empty() {
        return refuse(format!(
            "undoing {version}'s newest stage needs a reason (--reason)"
        ));
    }
    // 2. The newest change.
    let Some(c) = release.stages.last().cloned() else {
        return refuse(format!("{version} has no stage change to undo"));
    };
    if !c.item.is_empty() {
        return refuse(format!(
            "{version}'s newest change is {}'s merge sending it back to {}: that is not undone",
            c.item, c.stage
        ));
    }
    if !c.undoes.is_empty() {
        return refuse(format!(
            "{version}'s newest change is already an undo (of {})",
            c.undoes
        ));
    }
    // 3. The stages that change entered: none may have moved main or tagged.
    let prev = release
        .stages
        .len()
        .checked_sub(2)
        .map(|i| release.stages[i].clone());
    let stages = cadence.stages();
    let gates = cadence.effective_release_gates();
    let from_index = prev
        .as_ref()
        .and_then(|p| stages.iter().position(|s| *s == p.stage));
    if let Some(to_index) = stages.iter().position(|s| *s == c.stage) {
        for i in from_index.map_or(0, |i| i + 1)..=to_index {
            let Some((name, gate)) = gates.get(i) else {
                continue;
            };
            let what = if gate.on_enter.contains(&ReleaseAction::MoveMain) {
                "moved main"
            } else if gate.on_enter.contains(&ReleaseAction::Tag) {
                "tagged"
            } else {
                continue;
            };
            return refuse(format!(
                "`{name}` {what}: main never moves back and a tag is never undone; start a patch \
                 release instead"
            ));
        }
    }
    // 4. The code repository: no tag, and a branch to delete only when it may go.
    let mut delete: Option<(String, String, Vec<CommitLine>)> = None;
    let mut branch_kept = String::new();
    match repo {
        Some(repo) => {
            if coderepo::tag_exists(repo, version) {
                return refuse(format!(
                    "{version} is tagged: a tag is never undone; start a patch release instead"
                ));
            }
            let main = cadence
                .main_branch
                .clone()
                .unwrap_or_else(|| coderepo::default_branch(repo));
            if release.branch_adopted && makes_branch(&release, prev.as_ref()) {
                // An adopted branch is kept: kanbanr did not make it (DEF-071, X18).
                branch_kept = format!(
                    "kept {}: it was adopted, not made by kanbanr",
                    release.branch
                );
            } else if let Some(branch) =
                branch_to_delete(&release, prev.as_ref(), repo, version, &main)?
            {
                let tip = coderepo::rev_parse(repo, &branch)?;
                let commits = coderepo::commits_between(repo, &main, &branch)?
                    .into_iter()
                    .map(|k| CommitLine {
                        sha: k.sha,
                        subject: k.subject,
                    })
                    .collect();
                delete = Some((branch, tip, commits));
            }
        }
        None => {
            if makes_branch(&release, prev.as_ref()) {
                return refuse(needs_repo_text(version, &c.stage));
            }
        }
    }
    // 5. The one git step.
    if let (Some(repo), Some((branch, _, _))) = (repo, &delete) {
        coderepo::delete_branch(repo, branch)?;
    }
    // 6. The board.
    let now_at = prev.map(|p| p.stage).unwrap_or_default();
    let change = StageChange {
        stage: now_at.clone(),
        by: by.to_string(),
        at: crate::now_rfc3339(),
        reason: reason.to_string(),
        origin: origin.to_string(),
        undoes: c.stage.clone(),
        ..Default::default()
    };
    {
        let r = &mut releases[index];
        r.stage = now_at.clone();
        r.stages.push(change.clone());
        if delete.is_some() || !branch_kept.is_empty() {
            r.branch.clear();
            r.branch_adopted = false;
        }
    }
    if let Err(e) = save(store, id, &releases) {
        if let (Some(repo), Some((branch, tip, _))) = (repo, &delete) {
            let back = coderepo::create_branch_from(repo, branch, tip).err();
            return Err(rolled_back(e, back));
        }
        return Err(e);
    }
    let (branch_deleted, commits_removed) = delete
        .map(|(b, _, commits)| (b, commits))
        .unwrap_or_default();
    Ok(Undone {
        release: releases[index].clone(),
        undone: change,
        now_at,
        branch_deleted,
        commits_removed,
        branch_kept,
    })
}

/// Whether the newest change is the one that made the release branch: the release has a branch and
/// was at no stage before that change (DEF-034).
fn makes_branch(release: &Release, prev: Option<&StageChange>) -> bool {
    !release.branch.is_empty() && prev.is_none_or(|p| p.stage.is_empty())
}

/// The whole decision "is there a branch to delete, and may it go" for `release undo` (DEF-034):
/// `None` when the undo leaves the branch alone; the branch when it goes; a refusal naming why it
/// may not. It goes only when every commit it has beyond `main` is kanbanr's (`Release <V>: …`),
/// and it is neither checked out nor on a remote.
fn branch_to_delete(
    release: &Release,
    prev: Option<&StageChange>,
    repo: &Path,
    version: &str,
    main: &str,
) -> Result<Option<String>> {
    let branch = release.branch.as_str();
    if !makes_branch(release, prev) || !coderepo::branch_exists(repo, branch) {
        return Ok(None);
    }
    if let Some(path) = coderepo::worktree_of(repo, branch) {
        return Err(CoreError::Unsupported(format!(
            "`{branch}` is checked out in {}: switch that worktree off it first",
            path.display()
        )));
    }
    // Only the release branch itself on a remote (its upstream, or `origin/<branch>`) keeps it: a
    // tip merely contained in a pushed main does not, so a candidate with no commits of its own
    // stays undoable after main is pushed (coordinator, 17 Nov 2026).
    if let Some(remote) = coderepo::upstream_of(repo, branch) {
        return Err(CoreError::Unsupported(format!(
            "`{branch}` is on {remote}: delete it there first"
        )));
    }
    let prefix = format!("Release {version}:");
    if let Some(k) = coderepo::commits_between(repo, main, branch)?
        .into_iter()
        .find(|k| !k.subject.starts_with(&prefix))
    {
        return Err(CoreError::Unsupported(format!(
            "`{branch}` has a commit kanbanr did not write: {} {}; delete the branch yourself if \
             you mean to",
            short(&k.sha),
            k.subject
        )));
    }
    Ok(Some(branch.to_string()))
}

/// The configured notes file at the release tip, when there is one to read (DEF-005).
fn shipped_notes_at(
    repo: &Path,
    store: &Store,
    id: &str,
    branch: &str,
    release: &Release,
) -> Option<String> {
    let project = with_recorded_notes(&store.load_meta(id).ok()?, release);
    let template = project.config.cadence.release_prepare.notes.as_ref()?;
    let ph = crate::releaseprep::Placeholders::new(&release.version, &release.name, &today_ymd())
        .ok()?;
    let path = crate::releaseprep::expand(template, &ph);
    crate::releaseprep::check_repo_path(&path).ok()?;
    let tip = coderepo::rev_parse(repo, branch).ok()?;
    coderepo::read_blob(repo, &tip, &path)
        .ok()
        .flatten()
        .map(|(_, t)| t)
}

/// A gate result was just recorded: ship the release that waits on it (DEF-049). It matches when
/// the result is a pass of the tag gate, for the tag's commit, recorded since the tag was made, and
/// the newest result the tag reads is that pass. Anything else is `None` and changes nothing. The
/// release ships as `by` (the person who confirmed the result), with the notes the promotion
/// writes, naming what was accepted untested at the cut. A failure leaves it tagged.
pub fn settle_tagged(
    store: &Store,
    id: &str,
    result: &crate::gates::GateResult,
    by: &str,
    origin: &str,
    repo: Option<&Path>,
) -> Result<Option<Cut>> {
    if !result.passed {
        return Ok(None);
    }
    // A project without releases has nothing to settle, and a gate result is no reason to refuse.
    let project = store.load_meta(id)?;
    let cadence = &project.config.cadence;
    if !cadence.releases
        || !cadence.tag_waits()
        || cadence.tag_gate_name().as_deref() != Some(result.name.as_str())
    {
        return Ok(None);
    }
    let Some(release) = load(store, id)?.into_iter().find(|r| {
        r.waits_on_tag()
            && r.tag_commit == result.commit
            && crate::cmp_instants(&result.at, &r.tagged_at) != std::cmp::Ordering::Less
    }) else {
        return Ok(None);
    };
    let passed = tag_result(store, id, cadence, &release).is_some_and(|t| t.state == "passed");
    if !passed {
        return Ok(None);
    }
    let version = release.version.clone();
    let mut cut = ship_release(store, id, &version, None, by, origin).map_err(|e| {
        CoreError::Unsupported(format!(
            "the result is recorded, but {version} did not ship: {e}; retry with `kanbanr release \
             promote {version}`"
        ))
    })?;
    let branch = if release.branch.is_empty() {
        format!("release/{version}")
    } else {
        release.branch.clone()
    };
    let shipped = repo.and_then(|r| shipped_notes_at(r, store, id, &branch, &cut.release));
    let wrote = shipped.is_some();
    if let Some(text) = shipped {
        cut.notes = text;
    }
    let unverified = not_verified_section(&store.load_meta(id)?, &cut.release);
    cut.notes.push_str(&unverified);
    // The snapshot the cut saved is named in the notes wherever the release ships (FTR-016).
    let system_views = crate::katalogr::snapshot::system_views_section(&cut.release);
    cut.notes.push_str(&system_views);
    if wrote || !unverified.is_empty() || !system_views.is_empty() {
        store.write_doc(id, &cut.release.notes_doc, &cut.notes)?;
    }
    Ok(Some(cut))
}

/// Why a plan that is not ready is refused: a back move's reason or an "already at" as before;
/// every missing condition with its fix when a stage requires something; else the first step's
/// refusal, word for word as the cut always gave it.
fn refusal(w: &Worked) -> CoreError {
    let p = &w.plan;
    if w.empty {
        return CoreError::Unsupported(empty_release(&p.version));
    }
    if p.needs_reason
        || (w.direction == Direction::Again && !p.awaiting && p.steps.iter().all(|s| s.noop))
    {
        let mut said = p.missing[0].clone();
        // Who moved it there first, when, and from where (DEF-028).
        if !p.needs_reason
            && let Some(c) = w.releases[w.index]
                .stages
                .iter()
                .rev()
                .find(|c| c.stage == w.stage)
        {
            let earlier = crate::origin::Earlier {
                what: "moved there".into(),
                by: c.by.clone(),
                at: c.at.clone(),
                origin: c.origin.clone(),
            };
            said.push_str(&format!(" ({})", earlier.sentence()));
        }
        return CoreError::Unsupported(said);
    }
    let failing: Vec<&PlanCondition> = p.conditions.iter().filter(|c| !c.holds).collect();
    if failing.is_empty()
        && let Some(first) = w.blocks.first()
    {
        return CoreError::Unsupported(first.clone());
    }
    let mut out = format!(
        "{} cannot go to {} yet — nothing was changed:",
        p.version, p.to
    );
    for c in failing {
        out.push_str(&format!(
            "\n  - {} ({}): {} — {}",
            c.check.name(),
            c.stage,
            c.detail,
            c.fix
        ));
    }
    for b in &w.blocks {
        out.push_str(&format!("\n  - {b}"));
    }
    CoreError::Unsupported(out)
}

/// The agent's next step when a promotion leaves commits the line lacks (DEF-045): empty when none.
fn forward_next(version: &str, forward: &[CommitLine], into: &str) -> String {
    if forward.is_empty() {
        String::new()
    } else {
        crate::gitmodel::forward_step(version, into)
    }
}

/// What to do after a promotion, in a sentence.
fn next_hint(
    store: &Store,
    id: &str,
    version: &str,
    repo: Option<&Path>,
    done: &Promoted,
    main: &str,
) -> String {
    let remote = repo.map_or_else(|| "origin".to_string(), |r| coderepo::remote_of(r, main));
    if done.release.state == ReleaseState::Shipped {
        return match (done.tagged.is_empty(), done.main_moved.is_some()) {
            (false, true) => {
                format!("push {main} and the tag: `git push {remote} {main} {version}`")
            }
            (false, false) => format!("push the tag: `git push {remote} {version}`"),
            _ => String::new(),
        };
    }
    // A tag just made is pushed first, then the stages after it are confirmed (FTR-026).
    let pushed = if done.tagged.is_empty() {
        String::new()
    } else if done.main_moved.is_some() {
        format!("push {main} and the tag: `git push {remote} {main} {version}`; ")
    } else {
        format!("push the tag: `git push {remote} {version}`; ")
    };
    match plan_promotion(store, id, version, None, "", repo, Fetch::No) {
        Ok(p) if p.ready => format!(
            "{pushed}next: `kanbanr release promote {version}` ({})",
            p.button
        ),
        Ok(p) => format!(
            "{pushed}next: {}, then {}",
            p.missing.first().cloned().unwrap_or_default(),
            p.button
        ),
        Err(_) => pushed.trim_end_matches("; ").to_string(),
    }
}

/// The error that stopped a promotion, saying whether undoing the repository steps worked too.
fn rolled_back(e: CoreError, undo: Option<CoreError>) -> CoreError {
    match undo {
        None => CoreError::Unsupported(format!("{e} — the code repository was put back as it was")),
        Some(u) => CoreError::Unsupported(format!(
            "{e} — and putting the code repository back failed too: {u}"
        )),
    }
}

/// Release notes, from what each shipped item said it was for and what it had to do. A patch's
/// parent is named in one line: "Patch of P. Everything in [P](LINK) is included; this patch
/// adds:" (with `parent_link` None: "Patch of P. Everything in P is included; this patch adds:").
/// The parent's items are never listed (DEF-078). `released` is the date text for the
/// `_Released …._` line.
fn notes(
    release: &Release,
    parent: Option<&Release>,
    parent_link: Option<&str>,
    shipped: &[FeatureItem],
    carried: &[Carry],
    released: &str,
) -> String {
    let mut out = format!("# {}", release.version);
    if !release.name.is_empty() {
        out.push_str(&format!(" — {}", release.name));
    }
    out.push_str(&format!("\n\n_Released {released}._\n\n"));
    // A patch says what it patches, in one line with a link, and what it adds to it (FEAT-184,
    // DEF-078). The parent's items are never listed.
    match parent {
        Some(p) => {
            let named = match parent_link {
                Some(link) => format!("[{}]({link})", p.version),
                None => p.version.clone(),
            };
            out.push_str(&format!(
                "Patch of {}. Everything in {named} is included; this patch adds:\n\n\
                 ## What this patch adds\n\n",
                p.version
            ));
        }
        None => out.push_str("## What shipped\n\n"),
    }
    if shipped.is_empty() {
        out.push_str("Nothing planned for this release was finished.\n");
    }
    for f in shipped {
        out.push_str(&format!("### {} — {}\n\n", f.code, f.title));
        if let Some(def) = &f.definition {
            if !def.statement.trim().is_empty() {
                out.push_str(&format!("{}\n\n", def.statement.trim()));
            }
            for r in &def.requirements {
                out.push_str(&format!("- {}\n", r.text.trim()));
            }
            if !def.requirements.is_empty() {
                out.push('\n');
            }
        }
    }
    if !carried.is_empty() {
        out.push_str("## Carried over\n\n");
        for c in carried {
            out.push_str(&format!("- {} → {} ({})\n", c.code, c.to, c.why));
        }
    }
    out
}

/// The codes an untouched kanbanr draft was written from, oldest first (DEF-078). `Some` only
/// when `text`, with its date line taken as it is, is exactly what `notes` would write today for
/// those codes and no carry, so any hand edit (or a later edit of an item's statement or
/// requirements) reads as not a draft. `None` for notes written by hand.
fn draft_codes(
    text: &str,
    project: &Project,
    release: &Release,
    parent: Option<&Release>,
    parent_link: Option<&str>,
) -> Option<Vec<String>> {
    let mut lines = text.lines();
    lines.find(|l| *l == "## What shipped" || *l == "## What this patch adds")?;
    let mut codes: Vec<String> = Vec::new();
    for l in lines {
        if l.starts_with("## ") {
            break;
        }
        if let Some(rest) = l.strip_prefix("### ") {
            // The code ends at the ` — ` separator, never at a substring (L-23).
            let (code, _) = rest.split_once(" — ")?;
            codes.push(code.to_string());
        }
    }
    let released = text
        .lines()
        .find_map(|l| l.strip_prefix("_Released ")?.strip_suffix("._"))?;
    let items = codes
        .iter()
        .map(|c| project.features.iter().find(|f| f.code == *c).cloned())
        .collect::<Option<Vec<FeatureItem>>>()?;
    let rebuilt = notes(release, parent, parent_link, &items, &[], released);
    (rebuilt.trim_end() == text.trim_end()).then_some(codes)
}

/// A release's notes as they are on its release branch (FEAT-216): where they are, what they say,
/// and whether they can still be edited. Derived, never stored.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ReleaseNotes {
    pub version: String,
    /// The release branch, `release/<V>`.
    pub branch: String,
    /// The notes file in the code repository: `release_prepare.notes` for this version.
    pub path: String,
    pub text: String,
    /// The release branch's tip the text was read at, seven characters.
    pub at: String,
    /// The release has a branch and has not shipped.
    pub editable: bool,
    /// Why not, when not editable.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub why_not: String,
    /// The items planned into the release whose code the notes do not mention (DEF-031).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unmentioned: Vec<String>,
    /// The changelog file, when one is configured (DEF-044). Derived, never stored.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub changelog_path: String,
    /// The text of this version's section in it, at the same tip; empty when there is none.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub changelog_section: String,
}

/// The release and the placeholders its notes path is expanded with, or why its notes cannot be
/// found. A shipped release's `{date}` is the day it shipped.
fn notes_target(
    store: &Store,
    id: &str,
    version: &str,
) -> Result<(Project, Release, crate::releaseprep::Placeholders)> {
    let project = cadence_on(store, id)?;
    let release = load(store, id)?
        .into_iter()
        .find(|r| r.version == version)
        .ok_or_else(|| CoreError::Unsupported(format!("no release {version}")))?;
    if project.config.cadence.release_prepare.notes.is_none() && release.notes_path.is_empty() {
        return Err(CoreError::Unsupported(
            "no release notes path is configured: `kanbanr config release-prepare --notes \
             <path with {version}>`"
                .into(),
        ));
    }
    if release.branch.is_empty() && release.state != ReleaseState::Shipped {
        return Err(CoreError::Unsupported(format!(
            "{version} has no release branch yet: promote it to candidate first"
        )));
    }
    let ymd = match release.shipped_at.get(..10) {
        Some(d) if release.state == ReleaseState::Shipped => d.to_string(),
        _ => today_ymd(),
    };
    let ph = crate::releaseprep::Placeholders::new(&release.version, &release.name, &ymd)
        .map_err(CoreError::Unsupported)?;
    Ok((project, release, ph))
}

/// `project` with `release`'s recorded notes path in place of the notes template, for the readers
/// that look only at a branch tip (DEF-036). A path with its placeholders already filled expands
/// to itself.
fn with_recorded_notes(project: &Project, release: &Release) -> Project {
    let mut p = project.clone();
    if !release.notes_path.is_empty() {
        p.config.cadence.release_prepare.notes = Some(release.notes_path.clone());
    }
    p
}

/// Where a release's notes were found, or every place looked (DEF-036).
struct NotesSource {
    /// The path read; when nothing was found, the path to write them to.
    path: String,
    /// The text, when a file was found.
    text: Option<String>,
    /// The commit it was read at, in full.
    rev: String,
    /// Every path and ref looked at, in order.
    tried: Vec<String>,
}

/// The release-prepare settings the board's config has had, newest first: today's, then each
/// distinct earlier one from the config file's history (MNT-002, from DEF-036's notes history).
/// When the history cannot be read, today's alone, with a note saying why (DEF-080).
fn past_prepare_configs(
    store: &Store,
    id: &str,
    project: &Project,
) -> Vec<crate::releasegates::ReleasePrepare> {
    let current = project.config.cadence.release_prepare.clone();
    let rel = format!("projects/{id}/config.yaml");
    let versions = match crate::git::file_versions(store.data_dir(), &rel) {
        Ok(v) => v,
        Err(e) => {
            crate::git::warn_once(
                &format!("notes-history:{}", e.repo.display()),
                &format!("{e}; using today's notes template only"),
            );
            return vec![current];
        }
    };
    let mut out = vec![current];
    for text in versions {
        let Some(past) = crate::yaml::from_str::<crate::ProjectConfig>(&text)
            .ok()
            .map(|c| c.cadence.release_prepare)
        else {
            continue;
        };
        if !out.contains(&past) {
            out.push(past);
        }
    }
    out
}

/// The notes templates the board's config has named, newest first: today's, then each earlier one
/// from the config file's history (DEF-036). Only when a template is configured today. When the
/// history cannot be read, today's alone, with a note saying why (DEF-080).
fn notes_templates(store: &Store, id: &str, project: &Project) -> Vec<String> {
    if project.config.cadence.release_prepare.notes.is_none() {
        return Vec::new();
    }
    let mut out: Vec<String> = Vec::new();
    for t in past_prepare_configs(store, id, project)
        .iter()
        .filter_map(|c| c.notes.clone())
    {
        if !out.contains(&t) {
            out.push(t);
        }
    }
    out
}

/// The paths `prepare` and the notes writers use on one release branch (MNT-002): today's
/// settings, each replaced by an earlier configured path when the branch has that one and not
/// today's, as a patch of a release made before the book moved does.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PreparePaths {
    pub changelog_copies: Vec<String>,
    /// The notes file, its placeholders filled; `None` when no notes are configured.
    pub notes: Option<String>,
    /// The notes template `notes` was expanded from: today's, or the earlier one the branch has;
    /// `None` when no notes are configured or the path is the one recorded on the release.
    pub notes_template: Option<String>,
    /// Today's listings, each at the path chosen for it.
    pub listings: Vec<crate::releasegates::NotesListing>,
    /// What the plan says about each earlier path used, and each earlier path skipped.
    pub said: Vec<String>,
}

/// Where `release`'s changelog copies, notes and notes listings are on `tip` (MNT-002). For each
/// setting the candidates are today's value, then the value at the same place in each earlier
/// config ([`past_prepare_configs`]), placeholders filled. Today's must pass `check_repo_path` (an
/// error); an earlier one that does not is skipped, said so. Changelog copies and listings must be
/// files on `tip`, the notes' folder a folder there; the first candidate found is used, and when
/// it is not today's, `said` names it. A notes path recorded on the release wins outright
/// (DEF-036). Nothing found: today's path, as before.
#[allow(clippy::too_many_arguments)]
fn prepare_paths(
    store: &Store,
    id: &str,
    project: &Project,
    release: &Release,
    ph: &crate::releaseprep::Placeholders,
    repo: &Path,
    tip: &str,
    _branch: &str,
) -> std::result::Result<PreparePaths, String> {
    use crate::releaseprep as prep;
    let cfg = &project.config.cadence.release_prepare;
    let mut said: Vec<String> = Vec::new();
    // Filled only when today's path is not on the branch, so a current branch reads no history.
    let mut history: Option<Vec<crate::releasegates::ReleasePrepare>> = None;
    let mut choose = |setting: &str,
                      today: &str,
                      earlier: &dyn Fn(&crate::releasegates::ReleasePrepare) -> Option<String>,
                      need: prep::Need,
                      said: &mut Vec<String>|
     -> std::result::Result<(String, String), String> {
        let now = prep::expand(today, ph);
        prep::check_repo_path(&now)?;
        // Each candidate path with the template it was expanded from.
        let mut candidates = vec![now.clone()];
        let mut templates = vec![today.to_string()];
        if prep::resolve_on_branch(repo, tip, &candidates, need).is_some() {
            return Ok((now, today.to_string()));
        }
        let past = history.get_or_insert_with(|| past_prepare_configs(store, id, project));
        for c in past.iter().skip(1) {
            let Some(t) = earlier(c) else { continue };
            let path = prep::expand(&t, ph);
            if candidates.contains(&path) {
                continue;
            }
            match prep::check_repo_path(&path) {
                Ok(()) => {
                    candidates.push(path);
                    templates.push(t);
                }
                Err(e) => {
                    let note = format!("`{setting}`: the earlier path {path} is skipped: {e}");
                    if !said.contains(&note) {
                        said.push(note);
                    }
                }
            }
        }
        // Today's is not on the branch: the earlier ones, newest first.
        match prep::resolve_on_branch(repo, tip, &candidates[1..], need) {
            Some((path, i)) => {
                said.push(format!(
                    "`{setting}` at `{path}`: the branch has the book at that path"
                ));
                Ok((path, templates[i + 1].clone()))
            }
            None => Ok((now, today.to_string())),
        }
    };
    let mut changelog_copies = Vec::new();
    for (i, copy) in cfg.changelog_copies.iter().enumerate() {
        changelog_copies.push(
            choose(
                "changelog_copies",
                copy,
                &|c| c.changelog_copies.get(i).cloned(),
                prep::Need::File,
                &mut said,
            )?
            .0,
        );
    }
    let (notes, notes_template) = match &cfg.notes {
        None => (None, None),
        Some(_) if !release.notes_path.is_empty() => {
            prep::check_repo_path(&release.notes_path)?;
            (Some(release.notes_path.clone()), None)
        }
        Some(n) => {
            let (path, template) =
                choose("notes", n, &|c| c.notes.clone(), prep::Need::Dir, &mut said)?;
            (Some(path), Some(template))
        }
    };
    let mut listings = Vec::new();
    for (i, l) in cfg.notes_listings.iter().enumerate() {
        let path = choose(
            "notes_listings",
            &l.path,
            &|c| c.notes_listings.get(i).map(|x| x.path.clone()),
            prep::Need::File,
            &mut said,
        )?
        .0;
        listings.push(crate::releasegates::NotesListing { path, ..l.clone() });
    }
    Ok(PreparePaths {
        changelog_copies,
        notes,
        notes_template,
        listings,
        said,
    })
}

/// Find a release's notes (DEF-036). Refs, first hit wins: a shipped release's tag (else its
/// branch), then main; an unshipped release's branch tip. At each ref: the recorded path alone, or
/// today's template and then every earlier one; after the release's own ref, a recorded path is
/// also tried at today's template's path on main, where the notes may have moved to. `repo` is
/// required by the caller. Refused only when an unshipped release's branch is not in `repo`.
fn notes_source(
    store: &Store,
    id: &str,
    project: &Project,
    release: &Release,
    ph: &crate::releaseprep::Placeholders,
    repo: &Path,
) -> Result<NotesSource> {
    use crate::releaseprep as prep;
    let shipped = release.state == ReleaseState::Shipped;
    let version = &release.version;
    let mut tried: Vec<String> = Vec::new();
    // (label, full sha, is main)
    let mut refs: Vec<(String, String, bool)> = Vec::new();
    if shipped {
        let tag = format!("refs/tags/{version}");
        match coderepo::tag_exists(repo, version)
            .then(|| coderepo::rev_parse(repo, &tag).ok())
            .flatten()
        {
            Some(sha) => refs.push((format!("tag {version}"), sha, false)),
            None => {
                tried.push(format!("tag {version}: not in this repository"));
                match coderepo::rev_parse(repo, &release.branch) {
                    Ok(sha) if !release.branch.is_empty() => {
                        refs.push((release.branch.clone(), sha, false))
                    }
                    _ => tried.push(format!("{}: not in this repository", release.branch)),
                }
            }
        }
        let main = project
            .config
            .cadence
            .main_branch
            .clone()
            .unwrap_or_else(|| coderepo::default_branch(repo));
        match coderepo::rev_parse(repo, &main) {
            Ok(sha) => refs.push((main, sha, true)),
            Err(_) => tried.push(format!("{main}: not in this repository")),
        }
    } else {
        refs.push((release.branch.clone(), branch_tip(repo, release)?, false));
    }
    let own_templates = |s: &mut Vec<String>| -> Result<Vec<String>> {
        let mut paths: Vec<String> = Vec::new();
        for (i, t) in notes_templates(store, id, project).iter().enumerate() {
            let path = prep::expand(t, ph);
            match prep::check_repo_path(&path) {
                Ok(()) => {
                    if !paths.contains(&path) {
                        paths.push(path)
                    }
                }
                // Today's template is the setting; an earlier one is only a place to look.
                Err(e) if i == 0 => return Err(CoreError::Unsupported(e)),
                Err(e) => s.push(format!("{path}: {e}")),
            }
        }
        Ok(paths)
    };
    let recorded = &release.notes_path;
    let searched = own_templates(&mut tried)?;
    let write_path = if recorded.is_empty() {
        searched.first().cloned().unwrap_or_default()
    } else {
        recorded.clone()
    };
    for (label, sha, is_main) in &refs {
        let paths: Vec<String> = match (recorded.is_empty(), is_main) {
            (true, _) => searched.clone(),
            (false, false) => vec![recorded.clone()],
            (false, true) => searched.iter().take(1).cloned().collect(),
        };
        for path in paths {
            prep::check_repo_path(&path).map_err(CoreError::Unsupported)?;
            match coderepo::read_blob(repo, sha, &path)? {
                Some((_, text)) => {
                    return Ok(NotesSource {
                        path,
                        text: Some(text),
                        rev: sha.clone(),
                        tried,
                    });
                }
                None => tried.push(format!("{path} on {label} at {}", short(sha))),
            }
        }
    }
    Ok(NotesSource {
        path: write_path,
        text: None,
        rev: refs.first().map(|r| r.1.clone()).unwrap_or_default(),
        tried,
    })
}

/// Set `release`'s notes path to `path` on the board when it has none (DEF-036).
fn record_notes_path(store: &Store, id: &str, version: &str, path: &str) -> Result<()> {
    if path.is_empty() {
        return Ok(());
    }
    let mut all = load(store, id)?;
    if let Some(r) = all
        .iter_mut()
        .find(|r| r.version == version && r.notes_path.is_empty())
    {
        r.notes_path = path.to_string();
        save(store, id, &all)?;
    }
    Ok(())
}

fn notes_need_repo(version: &str) -> CoreError {
    CoreError::Unsupported(format!(
        "{version}'s notes are on its release branch, in the code repository: use the CLI from \
         the project folder, or a monitor started there"
    ))
}

fn branch_tip(repo: &Path, release: &Release) -> Result<String> {
    coderepo::rev_parse(repo, &release.branch).map_err(|_| {
        CoreError::Unsupported(format!(
            "{} is not in this repository: run it from {}'s project folder",
            release.branch, release.version
        ))
    })
}

/// The notes of `release` as read at `tip`.
fn notes_at(
    project: &Project,
    release: &Release,
    repo: &Path,
    path: &str,
    text: String,
    tip: &str,
) -> ReleaseNotes {
    let changelog_path = project
        .config
        .cadence
        .release_prepare
        .changelog
        .clone()
        .unwrap_or_default();
    let changelog_section = if changelog_path.is_empty() {
        String::new()
    } else {
        crate::releaseprep::number_of(&release.version)
            .ok()
            .and_then(|n| {
                let (_, t) = coderepo::read_blob(repo, tip, &changelog_path)
                    .ok()
                    .flatten()?;
                crate::releaseprep::section_body(&t, &n).map(|b| b.trim().to_string())
            })
            .unwrap_or_default()
    };
    let shipped = release.state == ReleaseState::Shipped;
    let unmentioned = if shipped {
        Vec::new()
    } else {
        unmentioned(project, &release.version, &text)
    };
    ReleaseNotes {
        version: release.version.clone(),
        branch: release.branch.clone(),
        path: path.to_string(),
        text,
        at: short(tip).to_string(),
        editable: !shipped,
        why_not: if shipped {
            format!(
                "{} has shipped: its notes are as they shipped",
                release.version
            )
        } else {
            String::new()
        },
        unmentioned,
        changelog_path,
        changelog_section,
    }
}

/// Whether `text` names `code` as a whole code: the character before is not a letter, digit or
/// `-`, and the one after is not a letter or digit, so `DEF-03` is not found in `DEF-030` (DEF-031).
fn mentions(text: &str, code: &str) -> bool {
    text.match_indices(code).any(|(i, _)| {
        let before = text[..i].chars().next_back();
        let after = text[i + code.len()..].chars().next();
        !before.is_some_and(|c| c.is_ascii_alphanumeric() || c == '-')
            && !after.is_some_and(|c| c.is_ascii_alphanumeric())
    })
}

/// The codes of the items planned into `version` (not in a no-op status) that `text` does not
/// mention, sorted (DEF-031).
fn unmentioned(project: &Project, version: &str, text: &str) -> Vec<String> {
    let mut codes: Vec<String> = project
        .features
        .iter()
        .filter(|f| f.release.as_deref() == Some(version) && !project.config.is_no_op(&f.status))
        .filter(|f| !mentions(text, &f.code))
        .map(|f| f.code.clone())
        .collect();
    codes.sort();
    codes
}

/// A release's notes as they are at the tip of `release/<V>`, or at its tag once shipped, read
/// without checking anything out (FEAT-216), at the path they were written to however the notes
/// path is configured today (DEF-036). Refused, plainly, when no notes path is configured, the
/// release has no branch yet, there is no repository, or the file is not found, in which case
/// every path and ref looked at is named.
pub fn release_notes(
    store: &Store,
    id: &str,
    version: &str,
    repo: Option<&Path>,
) -> Result<ReleaseNotes> {
    let (project, release, ph) = notes_target(store, id, version)?;
    let repo = repo.ok_or_else(|| notes_need_repo(version))?;
    let src = notes_source(store, id, &project, &release, &ph, repo)?;
    let Some(text) = src.text else {
        return Err(CoreError::Unsupported(format!(
            "{version}'s notes were not found. Looked for: {}",
            src.tried.join("; ")
        )));
    };
    Ok(notes_at(
        &project, &release, repo, &src.path, text, &src.rev,
    ))
}

/// The dates before `today` on the lines of a release's notes and changelog that carry one, at
/// `tip`: what `redate_files` would change.
fn stale_dates(
    store: &Store,
    id: &str,
    project: &Project,
    release: &Release,
    repo: &Path,
    tip: &str,
    today: &str,
) -> Vec<String> {
    dated_lines(store, id, project, release, repo, tip)
        .into_iter()
        .filter(|l| l.date.as_str() < today)
        .map(|l| l.date)
        .collect()
}

/// A file of a release that carries its date.
struct DatedLine {
    path: String,
    text: String,
    /// `YYYY-MM-DD`.
    date: String,
    /// The changelog heading (else the notes line).
    changelog: bool,
}

/// The release notes and the changelog (with its copies) at `tip`, each with the date it carries;
/// a file that is missing or has no date line is left out.
fn dated_lines(
    store: &Store,
    id: &str,
    project: &Project,
    release: &Release,
    repo: &Path,
    tip: &str,
) -> Vec<DatedLine> {
    use crate::releaseprep as prep;
    let cfg = &project.config.cadence.release_prepare;
    let Ok(ph) = prep::Placeholders::new(&release.version, &release.name, &today_ymd()) else {
        return Vec::new();
    };
    // Where this branch has the book (MNT-002); a path today's config refuses dates nothing.
    let Ok(paths) = prepare_paths(store, id, project, release, &ph, repo, tip, &release.branch)
    else {
        return Vec::new();
    };
    let read = |path: &str| {
        prep::check_repo_path(path).ok()?;
        coderepo::read_blob(repo, tip, path)
            .ok()
            .flatten()
            .map(|(_, t)| t)
    };
    let mut out = Vec::new();
    if let Some(path) = paths.notes
        && let Some(text) = read(&path)
        && let Some(date) = prep::notes_date(&text)
    {
        out.push(DatedLine {
            path,
            text,
            date,
            changelog: false,
        });
    }
    for path in cfg.changelog.iter().chain(paths.changelog_copies.iter()) {
        if let Some(text) = read(path)
            && let Some(date) = prep::changelog_date(&text, &ph.number)
        {
            out.push(DatedLine {
                path: path.clone(),
                text,
                date,
                changelog: true,
            });
        }
    }
    out
}

/// The files of `release` at `tip` whose date is before `ymd`, with the text they should have:
/// the notes, the changelog and each of its copies. Empty when there is nothing to date.
fn redate_files(
    store: &Store,
    id: &str,
    project: &Project,
    release: &Release,
    repo: &Path,
    tip: &str,
    ymd: &str,
) -> Result<Vec<(String, String)>> {
    use crate::releaseprep as prep;
    let ph = prep::Placeholders::new(&release.version, &release.name, ymd)
        .map_err(CoreError::Unsupported)?;
    Ok(dated_lines(store, id, project, release, repo, tip)
        .into_iter()
        .filter(|l| l.date.as_str() < ymd)
        .filter_map(|l| {
            let new = if l.changelog {
                prep::redate_changelog(&l.text, &ph.number, ymd)
            } else {
                prep::redate_notes(&l.text, ymd)
            };
            new.map(|n| (l.path, n))
        })
        .collect())
}

fn redate_message(version: &str, ymd: &str, by: &str) -> String {
    let by = if by.trim().is_empty() {
        "someone"
    } else {
        by.trim()
    };
    format!(
        "Release {version}: dated {ymd}\n\nDated through kanbanr by {by}.\n\n\
         [no-ref] release date, written by kanbanr\nKanbanr-Release: {version}\n"
    )
}

/// Whether main holds the release at `tip` and so moves with a commit on `branch`; main past the
/// release cannot, and is refused before anything is committed. `carried` names what the commit
/// carries, for the message.
fn main_follows(repo: &Path, main: &str, branch: &str, tip: &str, carried: &str) -> Result<bool> {
    let main_tip = coderepo::rev_parse(repo, main).ok();
    let moves_main = main_tip.as_deref() == Some(tip);
    if let Some(at) = main_tip
        .as_deref()
        .filter(|at| !moves_main && coderepo::is_ancestor(repo, tip, at))
    {
        return Err(CoreError::Unsupported(format!(
            "{main} is at {}, past {branch} at {}: {carried} saved on {branch} would not reach the \
             commit to be tagged, so nothing was saved",
            short(at),
            short(tip)
        )));
    }
    Ok(moves_main)
}

/// Commit `files` onto `branch` and, when `moves_main`, fast-forward main to the commit. Returns
/// the new tip and what to tell the person about main.
#[allow(clippy::too_many_arguments)]
fn commit_and_follow(
    repo: &Path,
    main: &str,
    branch: &str,
    version: &str,
    tip: &str,
    moves_main: bool,
    files: &[(String, String)],
    message: &str,
    carried: &str,
) -> Result<(String, String)> {
    let (_, new) = coderepo::commit_files(repo, branch, files, message)?;
    let mut main_moved = String::new();
    if moves_main {
        if let Err(e) = coderepo::fast_forward(repo, main, &new) {
            // Leave both as they were rather than main behind the commit.
            let _ = coderepo::reset_branch_to(repo, branch, tip);
            return Err(CoreError::Unsupported(format!(
                "{main} held {version} but could not move with its {carried} ({e}), so nothing \
                 was saved"
            )));
        }
        main_moved = format!(
            "{main} held {version}, so it moved with the {carried} to {}: push {main} again and \
             wait for CI before the cut",
            short(&new)
        );
    }
    Ok((new, main_moved))
}

/// Date a release's notes and changelog today, in one commit onto `release/<V>`, without checking
/// it out (DEF-001). Main moves with it when it holds the release; `main_moved` then says to push
/// again. Nothing to date (no notes or changelog, no date line, already today's) is no commit.
/// Refused once the release has shipped.
pub fn redate_release(
    store: &Store,
    id: &str,
    version: &str,
    repo: Option<&Path>,
    by: &str,
) -> Result<NotesSaved> {
    use crate::releaseprep as prep;
    let project = cadence_on(store, id)?;
    let release = load(store, id)?
        .into_iter()
        .find(|r| r.version == version)
        .ok_or_else(|| CoreError::Unsupported(format!("no release {version}")))?;
    let project = with_recorded_notes(&project, &release);
    if release.state == ReleaseState::Shipped {
        return Err(CoreError::Unsupported(format!(
            "{version} has shipped: its notes and changelog are as they shipped, and are not \
             re-dated"
        )));
    }
    if release.branch.is_empty() {
        return Err(CoreError::Unsupported(format!(
            "{version} has no release branch yet: promote it to candidate first"
        )));
    }
    let repo = repo.ok_or_else(|| notes_need_repo(version))?;
    let branch = release.branch.clone();
    let tip = branch_tip(repo, &release)?;
    let ymd = today_ymd();
    let path = match &project.config.cadence.release_prepare.notes {
        Some(n) => {
            let ph = prep::Placeholders::new(&release.version, &release.name, &ymd)
                .map_err(CoreError::Unsupported)?;
            prep::expand(n, &ph)
        }
        None => String::new(),
    };
    let notes_now = |at: &str| {
        let text = coderepo::read_blob(repo, at, &path)
            .ok()
            .flatten()
            .map(|(_, t)| t)
            .unwrap_or_default();
        notes_at(&project, &release, repo, &path, text, at)
    };
    let files = redate_files(store, id, &project, &release, repo, &tip, &ymd)?;
    if files.is_empty() {
        return Ok(NotesSaved {
            sha: tip.clone(),
            notes: notes_now(&tip),
            main_moved: String::new(),
            changelog_copies_removed: 0,
        });
    }
    let main = project
        .config
        .cadence
        .main_branch
        .clone()
        .unwrap_or_else(|| coderepo::default_branch(repo));
    let moves_main = main_follows(repo, &main, &branch, &tip, "a new date")?;
    let (new, main_moved) = commit_and_follow(
        repo,
        &main,
        &branch,
        version,
        &tip,
        moves_main,
        &files,
        &redate_message(version, &ymd, by),
        "new date",
    )?;
    Ok(NotesSaved {
        sha: new.clone(),
        notes: notes_now(&new),
        main_moved,
        changelog_copies_removed: 0,
    })
}

/// What saving a release's notes did (FEAT-216).
#[derive(Debug, Clone, serde::Serialize)]
pub struct NotesSaved {
    /// The release branch's tip after the save: the tip as it was when nothing changed.
    pub sha: String,
    pub notes: ReleaseNotes,
    /// Set when main held the release and was moved with the notes: what to do next.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub main_moved: String,
    /// How many later copies of the version's `## [N]` changelog section the write removed
    /// (DEF-088); 0, and left out, when there were none.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub changelog_copies_removed: usize,
}

fn is_zero(n: &usize) -> bool {
    *n == 0
}

/// Commit `text` as a release's notes onto `release/<V>`, without checking it out (FEAT-216), and
/// re-apply the configured notes listings. `changelog` is the text of the version's changelog
/// section (DEF-044), committed in the same change (and to each changelog copy); `None` leaves the
/// changelog alone, and `text: None` keeps the notes as they are. Nothing to change (the same
/// text, every listing there) is no commit: the sha is then the tip as it was. Refused once the
/// release has shipped, and when the branch is checked out in a worktree.
///
/// When main already holds the release (the stage that moves main has run), main is moved with
/// the notes, so the commit to be tagged has them, and `main_moved` says to push it again; were
/// main past the release, the save is refused before anything is committed.
#[allow(clippy::too_many_arguments)]
pub fn set_release_notes(
    store: &Store,
    id: &str,
    version: &str,
    repo: Option<&Path>,
    text: Option<&str>,
    changelog: Option<&str>,
    by: &str,
) -> Result<NotesSaved> {
    use crate::releaseprep as prep;
    let (project, release, ph) = notes_target(store, id, version)?;
    if release.state == ReleaseState::Shipped {
        return Err(CoreError::Unsupported(format!(
            "{version} has shipped: its notes are as they shipped, and are not edited on its branch"
        )));
    }
    if text.is_none() && changelog.is_none() {
        return Err(CoreError::Unsupported(
            "nothing to save: give the notes, the changelog section, or both".to_string(),
        ));
    }
    let cfg = &project.config.cadence.release_prepare;
    if let Some(body) = changelog {
        if body.trim().is_empty() {
            return Err(CoreError::Unsupported(
                "a changelog section needs text; leave --changelog out to keep the section as it is"
                    .to_string(),
            ));
        }
        if cfg.changelog.is_none() {
            return Err(CoreError::Unsupported(
                "no changelog is configured: `kanbanr config release-prepare --changelog <path>`"
                    .to_string(),
            ));
        }
    }
    let repo = repo.ok_or_else(|| notes_need_repo(version))?;
    let branch = release.branch.clone();
    let tip = branch_tip(repo, &release)?;
    // Edited where the notes are, not duplicated at today's path; recorded once written.
    let path = notes_source(store, id, &project, &release, &ph, repo)?.path;
    // The listings and the changelog copies where this branch has the book (MNT-002).
    let paths = prepare_paths(store, id, &project, &release, &ph, repo, &tip, &branch)
        .map_err(CoreError::Unsupported)?;
    let read = |path: &str| -> Result<Option<String>> {
        Ok(coderepo::read_blob(repo, &tip, path)?.map(|(_, t)| t))
    };
    let main = project
        .config
        .cadence
        .main_branch
        .clone()
        .unwrap_or_else(|| coderepo::default_branch(repo));
    // Main at the tip holds the release and moves with the notes; main past it cannot.
    let moves_main = main_follows(repo, &main, &branch, &tip, "notes")?;
    let mut files: Vec<(String, String)> = Vec::new();
    let mut notes_changed = false;
    if let Some(text) = text
        && read(&path)?.as_deref() != Some(text)
    {
        notes_changed = true;
        files.push((path.clone(), text.to_string()));
    }
    for l in &paths.listings {
        if text.is_none() {
            break;
        }
        let listing = prep::expand(&l.path, &ph);
        prep::check_repo_path(&listing).map_err(CoreError::Unsupported)?;
        let current = match files.iter().find(|(p, _)| *p == listing) {
            Some((_, c)) => c.clone(),
            None => read(&listing)?.ok_or_else(|| {
                CoreError::Unsupported(format!("{listing} does not exist on {branch}"))
            })?,
        };
        if let Some(new) = prep::add_listing(
            &current,
            &prep::expand(&l.after, &ph),
            &prep::expand(&l.entry, &ph),
        )
        .map_err(|e| CoreError::Unsupported(format!("{listing} {e}")))?
        {
            notes_changed = true;
            match files.iter_mut().find(|(p, _)| *p == listing) {
                Some(f) => f.1 = new,
                None => files.push((listing, new)),
            }
        }
    }
    let mut changelog_changed = false;
    let mut copies_removed = 0;
    if let (Some(body), Some(c)) = (changelog, &cfg.changelog) {
        prep::check_repo_path(c).map_err(CoreError::Unsupported)?;
        let current = read(c)?
            .ok_or_else(|| CoreError::Unsupported(format!("{c} does not exist on {branch}")))?;
        let base = if prep::has_heading(&current, &ph.number) {
            current.clone()
        } else {
            prep::date_changelog(&current, &ph)
                .map_err(CoreError::Unsupported)?
                .ok_or_else(|| {
                    CoreError::Unsupported(format!(
                        "{c} has no ## [{}] or ## [Unreleased] heading to put the section under",
                        ph.number
                    ))
                })?
        };
        let (filled, removed) = prep::fill_section_counted(&base, &ph.number, body)
            .map_err(|e| CoreError::Unsupported(format!("{c}: {e}")))?;
        // The same text goes to each copy, so the count is the same for each (DEF-088).
        copies_removed = removed;
        for target in std::iter::once(c).chain(paths.changelog_copies.iter()) {
            prep::check_repo_path(target).map_err(CoreError::Unsupported)?;
            if read(target)?.as_deref() != Some(filled.as_str()) {
                changelog_changed = true;
                files.push((target.clone(), filled.clone()));
            }
        }
    }
    let shown = match text {
        Some(t) => t.to_string(),
        None => read(&path)?.unwrap_or_default(),
    };
    if files.is_empty() {
        record_notes_path(store, id, version, &path)?;
        return Ok(NotesSaved {
            sha: tip.clone(),
            notes: notes_at(&project, &release, repo, &path, shown, &tip),
            main_moved: String::new(),
            changelog_copies_removed: 0,
        });
    }
    let by = if by.trim().is_empty() {
        "someone"
    } else {
        by.trim()
    };
    let what = match (notes_changed, changelog_changed) {
        (true, true) => "notes and changelog",
        (false, true) => "changelog",
        _ => "notes",
    };
    let message = format!(
        "Release {version}: {what}\n\nEdited through kanbanr release notes by {by}.\n\n\
         [no-ref] release {what}, written by kanbanr\nKanbanr-Release: {version}\n"
    );
    let (new, main_moved) = commit_and_follow(
        repo, &main, &branch, version, &tip, moves_main, &files, &message, what,
    )?;
    if text.is_some() {
        record_notes_path(store, id, version, &path)?;
    }
    Ok(NotesSaved {
        sha: new.clone(),
        notes: notes_at(&project, &release, repo, &path, shown, &new),
        main_moved,
        changelog_copies_removed: copies_removed,
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use crate::{ProjectConfig, Store};

    /// A store with releases on and a milestone, for the removal tests.
    fn plain_board(tag: &str) -> (Store, std::path::PathBuf) {
        let dir = std::env::temp_dir().join(format!("kanbanr-relrm-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let store = Store::new(dir.clone());
        store
            .init_project("shop", ProjectConfig::default_for("shop"))
            .unwrap();
        crate::dispatch::dispatch(
            &store,
            "PUT",
            "/projects/shop/config/cadence",
            Some(&serde_json::json!({"releases": true})),
        )
        .unwrap();
        store
            .add_milestone("shop", "M", "", vec![], Some("M".into()))
            .unwrap();
        (store, dir)
    }

    /// DEF-056 R-1: the first release names the release files and the pipeline Claude prepares.
    #[test]
    fn the_first_release_names_the_release_files_and_the_pipeline_claude_prepares() {
        let (store, dir) = plain_board("hints");
        let first = super::add(&store, "shop", "v0.1.0", "", "").unwrap();
        let mut config = store.load("shop").unwrap().config;
        config.cadence.has_ci = true;
        let hints = super::first_release_hints(&config, std::slice::from_ref(&first));
        assert_eq!(hints.len(), 2, "{hints:?}");
        assert!(hints[0].contains("release-prepare"));
        assert!(hints[1].contains("pipeline item"));
        // Prepare configured, no CI: nothing.
        config.cadence.has_ci = false;
        config.cadence.release_prepare.changelog = Some("CHANGELOG.md".into());
        assert!(super::first_release_hints(&config, std::slice::from_ref(&first)).is_empty());
        // A second release, or a patch, is not the first.
        config.cadence.has_ci = true;
        let second = super::add(&store, "shop", "v0.2.0", "", "").unwrap();
        let both = [first.clone(), second];
        assert!(super::first_release_hints(&config, &both).is_empty());
        let mut patch = first;
        patch.parent = "v0.1.0".into();
        patch.version = "v0.1.1".into();
        assert!(super::first_release_hints(&config, &[patch]).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// FTR-041 R-1: a release falls in Past when shipped or superseded, else Current at a stage
    /// (a patch at candidate and a release tagged and waiting included), else Planned; the summary
    /// counts each and opens on Current, else Planned, else Past.
    #[test]
    fn releases_fall_into_current_planned_and_past() {
        use super::{Release, ReleaseState, Scope, scope_of};
        let planned = Release {
            version: "v0.9.0".into(),
            ..Release::default()
        };
        let candidate = Release {
            version: "v0.8.0".into(),
            stage: "candidate".into(),
            ..Release::default()
        };
        let waiting = Release {
            version: "v0.7.0".into(),
            stage: "production".into(),
            tagged_at: "2026-11-01T10:00:00Z".into(),
            ..Release::default()
        };
        assert!(waiting.waits_on_tag());
        let shipped = Release {
            version: "v0.6.0".into(),
            stage: "production".into(),
            state: ReleaseState::Shipped,
            ..Release::default()
        };
        let superseded = Release {
            version: "v0.5.0".into(),
            stage: "production".into(),
            tagged_at: "2026-10-01T10:00:00Z".into(),
            superseded_by: "v0.5.1".into(),
            ..Release::default()
        };
        let patch = Release {
            version: "v0.6.1".into(),
            parent: "v0.6.0".into(),
            stage: "candidate".into(),
            ..Release::default()
        };
        assert_eq!(scope_of(&planned), Scope::Planned);
        assert_eq!(scope_of(&candidate), Scope::Current);
        assert_eq!(
            scope_of(&waiting),
            Scope::Current,
            "tagged, waiting: DEF-049"
        );
        assert_eq!(scope_of(&shipped), Scope::Past);
        assert_eq!(scope_of(&superseded), Scope::Past, "superseded is Past");
        assert_eq!(scope_of(&patch), Scope::Current, "a patch in progress");
        assert_eq!(serde_json::to_value(Scope::Past).unwrap(), "past");

        let (store, dir) = plain_board("scope");
        let summary = |store: &Store| super::summary(store, "shop").unwrap();
        let none = summary(&store);
        assert_eq!(
            (none.current, none.planned, none.past, none.open.as_str()),
            (0, 0, 0, "past")
        );
        super::save(&store, "shop", &[shipped.clone(), superseded.clone()]).unwrap();
        assert_eq!(summary(&store).open, "past");
        super::save(
            &store,
            "shop",
            &[shipped.clone(), superseded.clone(), planned.clone()],
        )
        .unwrap();
        assert_eq!(summary(&store).open, "planned");
        super::save(
            &store,
            "shop",
            &[planned, candidate, waiting, shipped, superseded, patch],
        )
        .unwrap();
        let all = summary(&store);
        assert_eq!(
            (all.current, all.planned, all.past, all.open.as_str()),
            (3, 1, 2, "current")
        );
        let current: Vec<String> = super::slice(&store, "shop", Scope::Current)
            .unwrap()
            .into_iter()
            .map(|r| r.release.version)
            .collect();
        assert_eq!(current, ["v0.8.0", "v0.7.0", "v0.6.1"], "newest first");
        // No release can be called `summary`: the route takes that name (FTR-041).
        let err = super::add(&store, "shop", "summary", "", "").unwrap_err();
        assert!(err.to_string().contains("summary"), "{err}");
        assert!(matches!(
            super::summary(&store, "nope"),
            Err(crate::error::CoreError::ProjectNotFound(_))
        ));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// FTR-041 R-4: a release's item table has one row per item, with its tests green out of
    /// named, its approval and sign-off pills, where a carried item went, and a patch's included
    /// items; an unknown version is a 404.
    #[test]
    fn a_release_item_table_lists_its_items_with_tests_and_signoffs() {
        use crate::models::{FeatureDefinition, Requirement, TestRef, TestState};
        let (store, dir) = plain_board("items");
        let def = |statement: &str| FeatureDefinition {
            statement: statement.into(),
            requirements: vec![Requirement {
                id: "R-1".into(),
                text: "It works".into(),
                tests: vec![
                    TestRef {
                        name: "a::green".into(),
                        state: TestState::Green,
                        ..Default::default()
                    },
                    TestRef {
                        name: "a::planned".into(),
                        ..Default::default()
                    },
                ],
                ..Default::default()
            }],
            ..Default::default()
        };
        let item = |title: &str| {
            let code = store
                .add_feature("shop", title, "", "M", None)
                .unwrap()
                .code;
            store
                .set_feature_definition("shop", &code, Some(def(title)))
                .unwrap();
            code
        };
        super::add(&store, "shop", "v0.2.0", "", "").unwrap();
        super::add(&store, "shop", "v0.3.0", "", "").unwrap();
        // Approved, and finished.
        let approved = item("Approved");
        store.approve_feature("shop", &approved, "Ada").unwrap();
        for status in ["Scheduled", "Completed"] {
            store
                .move_feature_approved("shop", &approved, status, None)
                .unwrap();
        }
        // Approved, then its definition changed.
        let lapsed = item("Lapsed");
        store.approve_feature("shop", &lapsed, "Ada").unwrap();
        store
            .set_feature_definition("shop", &lapsed, Some(def("Lapsed, changed")))
            .unwrap();
        // A design review given on the definition as it stands.
        let reviewed = item("Reviewed");
        store
            .signoff_feature("shop", &reviewed, "design-review", "Ada", "", "")
            .unwrap();
        // Docs folded, then the definition changed: it no longer covers what is there.
        let folded = item("Folded");
        store
            .signoff_feature("shop", &folded, "docs-folded", "Ada", "", "")
            .unwrap();
        store
            .set_feature_definition("shop", &folded, Some(def("Folded, changed")))
            .unwrap();
        // Carried from v0.2.0 to v0.3.0.
        let carried = item("Carried");
        let planned = [
            approved.clone(),
            lapsed.clone(),
            reviewed.clone(),
            folded.clone(),
        ];
        super::plan(&store, "shop", "v0.2.0", &planned).unwrap();
        super::plan(&store, "shop", "v0.3.0", std::slice::from_ref(&carried)).unwrap();
        // A shipped v0.1.0 and its patch v0.1.1, which keeps what v0.1.0 shipped.
        let kept = item("Kept");
        let mut releases = super::load(&store, "shop").unwrap();
        releases[0].carried.push(super::Carry {
            code: carried.clone(),
            to: "v0.3.0".into(),
            why: String::new(),
        });
        releases.push(super::Release {
            version: "v0.1.0".into(),
            state: super::ReleaseState::Shipped,
            shipped: vec![kept.clone()],
            ..Default::default()
        });
        releases.push(super::Release {
            version: "v0.1.1".into(),
            parent: "v0.1.0".into(),
            stage: "candidate".into(),
            ..Default::default()
        });
        super::save(&store, "shop", &releases).unwrap();

        let rows = super::items_table(&store, "shop", "v0.2.0").unwrap();
        let codes: Vec<&str> = rows.iter().map(|r| r.code.as_str()).collect();
        // In the report's `items` order (the board's), then the carried one.
        let report = super::report_all(&store, "shop")
            .unwrap()
            .into_iter()
            .find(|r| r.release.version == "v0.2.0")
            .unwrap();
        let mut expected: Vec<&str> = report.items.iter().map(String::as_str).collect();
        let mut sorted = expected.clone();
        sorted.sort_unstable();
        let mut want: Vec<&str> = planned.iter().map(String::as_str).collect();
        want.sort_unstable();
        assert_eq!(sorted, want, "exactly its planned items");
        expected.push(carried.as_str());
        assert_eq!(codes, expected, "its items, then the carried one");
        let row = |code: &str| rows.iter().find(|r| r.code == code).unwrap();
        let a = row(&approved);
        assert_eq!(a.title, "Approved");
        assert_eq!((a.tests_green, a.tests_named), (1, 2));
        assert_eq!(a.approval, "approved");
        assert_eq!(a.status, "Completed");
        assert!(a.finished);
        assert_eq!((a.design_review.as_str(), a.docs_folded.as_str()), ("", ""));
        assert_eq!(a.carried_to, "");
        assert_eq!(row(&lapsed).approval, "lapsed");
        assert!(!row(&lapsed).finished);
        let r = row(&reviewed);
        assert_eq!(
            (r.approval.as_str(), r.design_review.as_str()),
            ("none", "signed")
        );
        assert_eq!(row(&folded).docs_folded, "lapsed");
        assert_eq!(row(&folded).design_review, "");
        assert_eq!(row(&carried).carried_to, "v0.3.0");

        let patch = super::items_table(&store, "shop", "v0.1.1").unwrap();
        let codes: Vec<&str> = patch.iter().map(|r| r.code.as_str()).collect();
        assert_eq!(codes, [kept.as_str()], "a patch lists what it keeps");

        let err = super::items_table(&store, "shop", "v9.9.9").unwrap_err();
        assert_eq!(err.status(), 404, "{err}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// FTR-022 R-10: an empty planned release can be removed, and the others stay.
    #[test]
    fn an_empty_unstarted_release_can_be_removed() {
        let (store, dir) = plain_board("ok");
        super::add(&store, "shop", "v0.1.0", "", "").unwrap();
        super::add(&store, "shop", "v0.2.0", "", "").unwrap();
        let gone = super::remove(&store, "shop", "v0.1.0").unwrap();
        assert_eq!(gone.version, "v0.1.0");
        let left = super::load(&store, "shop").unwrap();
        assert_eq!(left.len(), 1);
        assert_eq!(left[0].version, "v0.2.0");
        assert!(super::remove(&store, "shop", "v9").is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// DEF-034 R-1: releases are reported newest first by version; a pre-release sorts just
    /// before its release, and versions that do not parse keep their insertion order after the
    /// rest. `releases.yaml` keeps the order they were added in.
    #[test]
    fn releases_are_listed_newest_first_by_version() {
        use super::version_key as k;
        assert!(k("v0.10.0") > k("v0.9.0"));
        assert!(k("v0.9.0") > k("v0.5.1"));
        assert!(k("v0.5.1") > k("v0.5.0"));
        assert!(k("v0.5.0") > k("v0.5.0-rc.1"));
        assert!(k("v0.5.0-rc.2") > k("v0.5.0-rc.1"));
        assert!(k("V1.2") == k("1.2"));
        assert!(k("v0.0.1") > k("next"));
        assert!(k("v0.0.1") > k("2026-Q1"));
        assert!(k("v1") == k("next"), "one part does not parse");
        assert!(k("next") == k("2026-Q1"));

        let (store, dir) = plain_board("order");
        let added = [
            "v0.3.0",
            "v0.2.1",
            "v0.10.0",
            "v0.5.1",
            "next",
            "v0.5.0-rc.1",
            "v0.5.0",
            "2026-Q1",
        ];
        for v in added {
            super::add(&store, "shop", v, "", "").unwrap();
        }
        let shown: Vec<String> = super::report_all(&store, "shop")
            .unwrap()
            .into_iter()
            .map(|r| r.release.version)
            .collect();
        assert_eq!(
            shown,
            [
                "v0.10.0",
                "v0.5.1",
                "v0.5.0",
                "v0.5.0-rc.1",
                "v0.3.0",
                "v0.2.1",
                "next",
                "2026-Q1"
            ]
        );
        let stored: Vec<String> = super::load(&store, "shop")
            .unwrap()
            .into_iter()
            .map(|r| r.version)
            .collect();
        assert_eq!(stored, added, "load keeps the order they were added in");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// FTR-022 R-10: a release with an item, a stage, a branch or a patch stays, and says which.
    #[test]
    fn a_release_with_items_a_stage_or_a_patch_is_not_removed() {
        let (store, dir) = plain_board("no");
        for v in ["v1", "v2", "v3"] {
            super::add(&store, "shop", v, "", "").unwrap();
        }
        let item = store.add_feature("shop", "A", "", "M", None).unwrap();
        super::plan(&store, "shop", "v1", std::slice::from_ref(&item.code)).unwrap();
        let err = super::remove(&store, "shop", "v1").unwrap_err().to_string();
        assert!(err.contains(&item.code), "{err}");
        let mut all = super::load(&store, "shop").unwrap();
        all[1].stage = "rc".into();
        all[1].branch = "release/v2".into();
        all.push(super::Release {
            version: "v3.0.1".into(),
            parent: "v3".into(),
            ..Default::default()
        });
        super::save(&store, "shop", &all).unwrap();
        let err = super::remove(&store, "shop", "v2").unwrap_err().to_string();
        assert!(err.contains("stage rc"), "{err}");
        let err = super::remove(&store, "shop", "v3").unwrap_err().to_string();
        assert!(err.contains("v3.0.1"), "{err}");
        assert_eq!(super::load(&store, "shop").unwrap().len(), 4);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// FEAT-184 R-2: a patch's notes say what it patches, what it adds, and what it keeps from
    /// its parent.
    #[test]
    fn patch_release_notes_show_parent_and_additions() {
        let parent = super::Release {
            version: "v1.0.0".into(),
            shipped: vec!["FEAT-001".into(), "FEAT-002".into()],
            ..Default::default()
        };
        let patch = super::Release {
            version: "v1.0.1".into(),
            parent: "v1.0.0".into(),
            ..Default::default()
        };
        let fix: crate::FeatureItem = crate::yaml::from_str(
            "code: FEAT-007\ntitle: Cart loses items\nspecification: ''\nstatus: Completed\n\
             milestone: M\ncreated_at: '2026-10-19T00:00:00Z'\nupdated_at: '2026-10-19T00:00:00Z'\n",
        )
        .unwrap();
        // DEF-078: one line names the parent and links its notes; its items are never listed.
        let text = super::notes(
            &patch,
            Some(&parent),
            Some("v1.0.0.md"),
            std::slice::from_ref(&fix),
            &[],
            "16 Nov 2026",
        );
        assert!(
            text.lines().any(|l| l
                == "Patch of v1.0.0. Everything in [v1.0.0](v1.0.0.md) is included; this patch adds:"),
            "{text}"
        );
        assert!(text.contains("## What this patch adds"), "{text}");
        assert!(text.contains("### FEAT-007 — Cart loses items"), "{text}");
        assert!(!text.contains("Included from"), "{text}");
        assert!(!text.contains("- FEAT-001"), "{text}");
        let unlinked = super::notes(&patch, Some(&parent), None, &[fix], &[], "16 Nov 2026");
        assert!(
            unlinked
                .lines()
                .any(|l| l == "Patch of v1.0.0. Everything in v1.0.0 is included; this patch adds:"),
            "{unlinked}"
        );
        assert!(
            !unlinked.contains("](") && !unlinked.contains("Included from"),
            "{unlinked}"
        );
        let plain = super::notes(&parent, None, None, &[], &[], "16 Nov 2026");
        assert!(
            plain.contains("## What shipped") && !plain.contains("Patch of"),
            "{plain}"
        );
    }

    /// FEAT-138: a planned release's progress counts what is Done in a scrum project, as the sprint
    /// does — not only what has shipped.
    #[test]
    fn a_release_counts_done_items_as_finished() {
        let dir = std::env::temp_dir().join(format!("kanbanr-releases-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let store = Store::new(dir.clone());
        let scrum = crate::config::preset("scrum").unwrap();
        let mut config = ProjectConfig::default_for("shop");
        config.statuses = scrum.statuses;
        config.default_state = scrum.default_state;
        config.terminal_states = scrum.terminal_states;
        config.no_op_states = scrum.no_op_states;
        config.transitions = scrum.transitions;
        config.gates = scrum.gates;
        store.init_project("shop", config).unwrap();
        crate::dispatch::dispatch(
            &store,
            "PUT",
            "/projects/shop/config/cadence",
            Some(&serde_json::json!({"releases": true})),
        )
        .unwrap();
        store
            .add_milestone("shop", "M", "", vec![], Some("M".into()))
            .unwrap();
        let codes: Vec<String> = ["A", "B", "C"]
            .iter()
            .map(|t| store.add_feature("shop", t, "", "M", None).unwrap().code)
            .collect();
        super::add(&store, "shop", "v0.2.0", "", "").unwrap();
        super::plan(&store, "shop", "v0.2.0", &codes).unwrap();
        for stage in ["Ready", "In Progress", "Review", "Testing", "Done"] {
            store.move_feature("shop", &codes[0], stage).unwrap();
        }
        let reports = super::report_all(&store, "shop").unwrap();
        let r = reports
            .iter()
            .find(|r| r.release.version == "v0.2.0")
            .unwrap();
        assert_eq!(r.items.len(), 3);
        assert_eq!(r.finished, 1, "Done counts, as it does for the sprint");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A board with releases on and v1 added, beside a scratch code repository on `main`.
    pub(crate) fn board_and_repo(tag: &str) -> (Store, std::path::PathBuf, std::path::PathBuf) {
        let dir =
            std::env::temp_dir().join(format!("kanbanr-promote-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let store = Store::new(dir.clone());
        store
            .init_project("shop", ProjectConfig::default_for("shop"))
            .unwrap();
        crate::dispatch::dispatch(
            &store,
            "PUT",
            "/projects/shop/config/cadence",
            // Release tests here exercise the plain release path; DEF-042 turns the git model on
            // with the first cadence choice, so keep it off explicitly (DEF-048).
            Some(&serde_json::json!({
                "releases": true,
                "git_model": false,
                "release_stages": ["candidate", "test", "staging", "production"],
            })),
        )
        .unwrap();
        super::add(&store, "shop", "v1", "", "").unwrap();
        // A release with nothing planned into it is never promoted (FEAT-212 R-17).
        store
            .add_milestone("shop", "M", "", vec![], Some("M".into()))
            .unwrap();
        plan_done(&store, "v1");
        let repo = crate::coderepo::tests::scratch_repo(&format!("promote-{tag}"));
        (store, dir, repo)
    }

    /// A finished item planned into `version` (FEAT-212 R-17).
    fn plan_done(store: &Store, version: &str) -> String {
        let code = store
            .add_feature("shop", &format!("Ships in {version}"), "", "M", None)
            .unwrap()
            .code;
        for status in ["Scheduled", "Completed"] {
            store
                .move_feature_approved("shop", &code, status, None)
                .unwrap();
        }
        super::plan(store, "shop", version, std::slice::from_ref(&code)).unwrap();
        code
    }

    /// FEAT-183: the cut tags the release and fast-forwards main to exactly the tagged commit.
    #[test]
    fn promote_to_production_tags_and_fast_forwards_main() {
        use crate::coderepo::{self, tests::commit_file};
        let (store, dir, repo) = board_and_repo("prod");
        let promote =
            |to: &str| super::promote(&store, "shop", "v1", Some(to), "Ada", "", Some(&repo));
        let candidate = promote("candidate").unwrap();
        assert_eq!(candidate.branch_created, "release/v1");
        coderepo::git(&repo, &["checkout", "-q", "release/v1"]).unwrap();
        commit_file(&repo, "fix", "fixed\n", "fix on the release");
        coderepo::git(&repo, &["checkout", "-q", "main"]).unwrap();
        promote("staging").unwrap();
        let cut = promote("production").unwrap();
        assert_eq!(
            (cut.tagged.as_str(), cut.main_branch.as_str()),
            ("v1", "main")
        );
        assert_eq!(cut.release.state, super::ReleaseState::Shipped);
        let tip = coderepo::rev_parse(&repo, "release/v1").unwrap();
        assert_eq!(coderepo::rev_parse(&repo, "main").unwrap(), tip);
        assert_eq!(coderepo::rev_parse(&repo, "v1").unwrap(), tip);
        assert!(
            repo.join("fix").exists(),
            "the checked-out main moved with its files"
        );
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&repo);
    }

    /// FEAT-183: a board step that fails after the tag and the fast-forward puts the repository
    /// back — no tag, main where it was — and the release stays where it was.
    #[test]
    fn a_failed_cut_rolls_back_the_tag_and_main() {
        use crate::coderepo::{self, tests::commit_file};
        let (store, dir, repo) = board_and_repo("rollback");
        super::promote(
            &store,
            "shop",
            "v1",
            Some("candidate"),
            "Ada",
            "",
            Some(&repo),
        )
        .unwrap();
        coderepo::git(&repo, &["checkout", "-q", "release/v1"]).unwrap();
        commit_file(&repo, "fix", "fixed\n", "fix on the release");
        coderepo::git(&repo, &["checkout", "-q", "main"]).unwrap();
        let main_before = coderepo::rev_parse(&repo, "main").unwrap();
        // The notes go to the board doc releases/v1.md: a folder of that name where the file
        // belongs makes the board step fail after the repository steps have run.
        store
            .write_doc("shop", "releases/v1.md/in-the-way.md", "x")
            .unwrap();

        let err = super::promote(
            &store,
            "shop",
            "v1",
            Some("production"),
            "Ada",
            "",
            Some(&repo),
        )
        .unwrap_err()
        .to_string();
        assert!(err.contains("put back as it was"), "{err}");
        assert!(!coderepo::tag_exists(&repo, "v1"), "the tag was deleted");
        assert_eq!(coderepo::rev_parse(&repo, "main").unwrap(), main_before);
        assert!(!repo.join("fix").exists());
        assert!(coderepo::is_clean(&repo));
        let r = super::load(&store, "shop").unwrap();
        assert_eq!(
            (r[0].stage.as_str(), r[0].state),
            ("candidate", super::ReleaseState::Planned)
        );
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&repo);
    }

    // ---- FEAT-212: release stages that act ----

    use crate::coderepo::{self, tests::commit_file};
    use std::path::{Path, PathBuf};

    /// Set the release stages, gates and preparation from a cadence fragment.
    pub(crate) fn configure(store: &Store, yaml: &str) {
        let mut c = store.load_meta("shop").unwrap().config.cadence;
        let given: crate::config::Cadence = crate::yaml::from_str(yaml).unwrap();
        c.release_stages = given.release_stages;
        c.release_gates = given.release_gates;
        c.release_prepare = given.release_prepare;
        store.set_cadence("shop", None, c).unwrap();
    }

    /// The flow the user asked for: candidate makes the branch, main moves main, production tags.
    const THREE: &str = "release_stages: [candidate, main, production]\n\
         release_gates:\n  candidate: { on_enter: [branch, prepare] }\n  \
         main: { requires: [items_finished], on_enter: [move_main] }\n  \
         production: { requires: [main_at_release, pushed], on_enter: [tag] }\n";

    /// A bare remote beside `repo`, as `origin`, with main pushed to it by plain git.
    fn with_remote(repo: &Path) -> PathBuf {
        let bare = repo.with_extension("remote.git");
        let _ = std::fs::remove_dir_all(&bare);
        std::fs::create_dir_all(&bare).unwrap();
        coderepo::git(&bare, &["init", "-q", "--bare"]).unwrap();
        coderepo::git(repo, &["remote", "add", "origin", &bare.to_string_lossy()]).unwrap();
        plain_git(repo, &["push", "-q", "origin", "main"]);
        bare
    }

    /// git run by the test itself — kanbanr's own runner never pushes.
    fn plain_git(dir: &Path, args: &[&str]) -> String {
        let out = std::process::Command::new("git")
            .args(args)
            .current_dir(dir)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    fn on_release(repo: &Path, branch: &str, file: &str, text: &str) {
        coderepo::git(repo, &["checkout", "-q", branch]).unwrap();
        commit_file(repo, file, text, "fix on the release");
        coderepo::git(repo, &["checkout", "-q", "main"]).unwrap();
    }

    // ---- FTR-002: gate_passed ----

    /// Candidate makes the branch; production tags and needs `ci` to have passed on the tip.
    const GATED: &str = "release_stages: [candidate, production]\n\
         release_gates:\n  candidate: { on_enter: [branch] }\n  \
         production: { requires: [gate_passed], on_enter: [move_main, tag] }\n";

    fn gated(tag: &str, gates: &[&str]) -> (Store, PathBuf, PathBuf, String) {
        gated_after(tag, gates, |_| {})
    }

    /// [`gated`], with `before` run on the repository first (a commit the release branch starts from).
    fn gated_after(
        tag: &str,
        gates: &[&str],
        before: impl FnOnce(&Path),
    ) -> (Store, PathBuf, PathBuf, String) {
        let (store, dir, repo) = board_and_repo(tag);
        before(&repo);
        let mut c = store.load_meta("shop").unwrap().config.cadence;
        let given: crate::config::Cadence = crate::yaml::from_str(GATED).unwrap();
        c.release_stages = given.release_stages;
        c.release_gates = given.release_gates;
        c.commit_gates = gates.iter().map(|g| g.to_string()).collect();
        store.set_cadence("shop", None, c).unwrap();
        super::promote(
            &store,
            "shop",
            "v1",
            Some("candidate"),
            "Ada",
            "",
            Some(&repo),
        )
        .unwrap();
        let tip = coderepo::rev_parse(&repo, "release/v1").unwrap();
        (store, dir, repo, tip)
    }

    fn gate_condition(store: &Store, repo: &Path) -> super::PlanCondition {
        let plan = super::plan_promotion(
            store,
            "shop",
            "v1",
            Some("production"),
            "",
            Some(repo),
            super::Fetch::No,
        )
        .unwrap();
        plan.conditions
            .into_iter()
            .find(|c| c.check == crate::releasegates::ReleaseCheck::GatePassed)
            .unwrap()
    }

    pub(crate) fn record_gate(store: &Store, name: &str, commit: &str, passed: bool, at: &str) {
        let r = crate::gates::GateResult {
            name: name.into(),
            commit: commit.into(),
            passed,
            by: "Ada L".into(),
            at: at.into(),
            source: "person".into(),
            note: if passed { "" } else { "two tests red" }.into(),
            ..Default::default()
        };
        crate::gates::record(store, "shop", &r).unwrap();
    }

    #[test]
    fn gate_passed_holds_on_a_recorded_pass() {
        let (store, dir, repo, tip) = gated("gp-holds", &["ci"]);
        record_gate(&store, "ci", &tip, true, "2026-11-04T10:00:00Z");
        let c = gate_condition(&store, &repo);
        assert!(c.holds, "{c:?}");
        assert!(c.detail.contains("ci passed on"), "{}", c.detail);
        assert!(c.detail.contains("Ada L"), "{}", c.detail);
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&repo);
    }

    #[test]
    fn gate_passed_refuses_without_a_pass() {
        let (store, dir, repo, tip) = gated("gp-refuse", &["ci", "local"]);
        let c = gate_condition(&store, &repo);
        assert!(!c.holds);
        assert!(
            c.detail.contains("ci has no recorded result"),
            "{}",
            c.detail
        );
        assert!(c.fix.contains("kanbanr gate record"), "{}", c.fix);
        // a failure is named with its note
        record_gate(&store, "ci", &tip, false, "2026-11-04T10:00:00Z");
        let c = gate_condition(&store, &repo);
        assert!(!c.holds);
        assert!(c.detail.contains("ci failed on"), "{}", c.detail);
        assert!(c.detail.contains("two tests red"), "{}", c.detail);
        // every gate must pass: ci passed, local still has nothing
        record_gate(&store, "ci", &tip, true, "2026-11-04T11:00:00Z");
        let c = gate_condition(&store, &repo);
        assert!(!c.holds);
        assert!(
            c.detail.contains("local has no recorded result"),
            "{}",
            c.detail
        );
        record_gate(&store, "local", &tip, true, "2026-11-04T11:05:00Z");
        assert!(gate_condition(&store, &repo).holds);
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&repo);
    }

    #[test]
    fn a_pass_for_another_commit_does_not_count() {
        let (store, dir, repo, _tip) = gated("gp-other", &["ci"]);
        record_gate(&store, "ci", &"d".repeat(40), true, "2026-11-04T10:00:00Z");
        let c = gate_condition(&store, &repo);
        assert!(!c.holds);
        assert!(c.detail.contains("no recorded result"), "{}", c.detail);
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&repo);
    }

    #[test]
    fn gate_passed_does_not_cover_the_preparation_commit() {
        let (store, dir, repo, tip) = gated_after("gp-prep", &["ci"], |repo| {
            commit_file(
                repo,
                "Cargo.toml",
                "[package]\nversion = \"0.1.0\"\n",
                "manifest",
            );
        });
        record_gate(&store, "ci", &tip, true, "2026-11-04T10:00:00Z");
        // production now also prepares: the commit it adds cannot have a result yet
        let mut c = store.load_meta("shop").unwrap().config.cadence;
        c.release_gates.get_mut("production").unwrap().on_enter = vec![
            crate::releasegates::ReleaseAction::Prepare,
            crate::releasegates::ReleaseAction::MoveMain,
            crate::releasegates::ReleaseAction::Tag,
        ];
        c.release_prepare = crate::yaml::from_str::<crate::config::Cadence>(
            "release_prepare: { version_files: [{ path: Cargo.toml }] }\n",
        )
        .unwrap()
        .release_prepare;
        store.set_cadence("shop", None, c).unwrap();
        let c = gate_condition(&store, &repo);
        assert!(!c.holds);
        assert!(c.detail.contains("preparation commit"), "{}", c.detail);
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&repo);
    }

    #[test]
    fn no_gate_required_changes_nothing() {
        // No stage requires gate_passed and commit_gates is empty: the plan has no such
        // condition and the cadence reads and writes as before.
        let (store, dir, repo) = board_and_repo("gp-none");
        let plan = super::plan_promotion(
            &store,
            "shop",
            "v1",
            None,
            "",
            Some(&repo),
            super::Fetch::No,
        )
        .unwrap();
        assert!(
            plan.conditions
                .iter()
                .all(|c| c.check != crate::releasegates::ReleaseCheck::GatePassed)
        );
        let c = store.load_meta("shop").unwrap().config.cadence;
        assert!(c.commit_gates.is_empty());
        assert!(!crate::yaml::to_string(&c).unwrap().contains("commit_gates"));
        // and a stage cannot require it while no gate is named
        let mut c = c;
        c.release_gates.insert(
            "production".into(),
            crate::releasegates::ReleaseGate {
                requires: vec![crate::releasegates::ReleaseCheck::GatePassed],
                ..Default::default()
            },
        );
        let err = c.validate_release_gates().unwrap_err();
        assert!(err.contains("kanbanr config commit-gates"), "{err}");
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&repo);
    }

    #[test]
    fn gate_passed_reads_only_recorded_results() {
        // The judgement is a read of the board's own files: the same plan, with the repository's
        // remotes taken away and no network in reach, still judges from what was recorded.
        let (store, dir, repo, tip) = gated("gp-local", &["ci"]);
        assert!(!gate_condition(&store, &repo).holds);
        record_gate(&store, "ci", &tip, true, "2026-11-04T10:00:00Z");
        assert!(gate_condition(&store, &repo).holds);
        assert!(coderepo::git(&repo, &["remote"]).unwrap().trim().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&repo);
    }

    /// FEAT-212 R-4: a condition an action of the same promotion makes true counts as met —
    /// `prepare` makes `prepared`, `move_main` makes `main_at_release` — but nothing makes `pushed`
    /// true, so skipping to the cut still waits for the push. Planning changes nothing.
    #[test]
    fn condition_met_by_same_promotion_counts() {
        let (store, dir, repo) = board_and_repo("same-move");
        commit_file(
            &repo,
            "Cargo.toml",
            "[package]\nversion = \"0.1.0\"\n",
            "manifest",
        );
        configure(
            &store,
            "release_stages: [candidate, main, production]\n\
             release_gates:\n  candidate: { on_enter: [branch, prepare] }\n  \
             main: { requires: [prepared, main_at_release], on_enter: [move_main] }\n  \
             production: { requires: [main_at_release, pushed], on_enter: [tag] }\n\
             release_prepare: { version_files: [{ path: Cargo.toml }] }\n",
        );
        let plan = super::plan_promotion(
            &store,
            "shop",
            "v1",
            Some("main"),
            "",
            Some(&repo),
            super::Fetch::No,
        )
        .unwrap();
        assert!(plan.ready, "{:#?}", plan.missing);
        assert_eq!(plan.button, "Promote v1 to main");
        let held: Vec<(&str, bool)> = plan
            .conditions
            .iter()
            .map(|c| (c.check.name(), c.holds))
            .collect();
        assert_eq!(held, [("prepared", true), ("main_at_release", true)]);
        assert!(plan.conditions[0].detail.contains("this promotion"));
        let steps: Vec<&str> = plan.steps.iter().map(|s| s.action.name()).collect();
        assert_eq!(steps, ["branch", "prepare", "move_main"]);
        assert_eq!(plan.after, "push main, wait for CI, then Cut v1");

        // Straight to the cut: main_at_release is made by this move, pushed is not.
        let cut = super::plan_promotion(
            &store,
            "shop",
            "v1",
            Some("production"),
            "",
            Some(&repo),
            super::Fetch::No,
        )
        .unwrap();
        assert!(!cut.ready);
        assert_eq!(cut.button, "Cut v1");
        let pushed = cut
            .conditions
            .iter()
            .find(|c| c.check == crate::releasegates::ReleaseCheck::Pushed)
            .unwrap();
        assert!(!pushed.holds);
        assert!(pushed.fix.contains("push main"), "{}", pushed.fix);
        assert!(
            cut.conditions
                .iter()
                .any(|c| c.check.name() == "main_at_release" && c.holds)
        );
        assert!(
            !coderepo::branch_exists(&repo, "release/v1"),
            "a plan changes nothing"
        );
        assert!(super::load(&store, "shop").unwrap()[0].stage.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&repo);
    }

    /// FEAT-212 R-5: entering a stage with `move_main` fast-forwards main to the release tip and
    /// tags nothing; a release missing main's commits is refused and nothing changes.
    #[test]
    fn move_main_stage_fast_forwards_without_tagging() {
        let (store, dir, repo) = board_and_repo("move-main");
        configure(&store, THREE);
        let promote =
            |v: &str, to: &str| super::promote(&store, "shop", v, Some(to), "Ada", "", Some(&repo));
        promote("v1", "candidate").unwrap();
        on_release(&repo, "release/v1", "fix", "fixed\n");
        let moved = promote("v1", "main").unwrap();
        let tip = coderepo::rev_parse(&repo, "release/v1").unwrap();
        assert_eq!(coderepo::rev_parse(&repo, "main").unwrap(), tip);
        assert!(
            repo.join("fix").exists(),
            "the checked-out main moved with its files"
        );
        assert!(!coderepo::tag_exists(&repo, "v1"), "no tag at main");
        assert_eq!(moved.tagged, "");
        assert_eq!(moved.main_branch, "main");
        assert_eq!(
            moved.main_moved.as_ref().map(|m| m.1.as_str()),
            Some(tip.as_str())
        );
        assert_eq!(moved.release.stage, "main");
        assert_eq!(moved.release.state, super::ReleaseState::Planned);
        assert!(
            moved
                .next
                .contains("push main (`git push origin main`), then wait for CI")
                && moved.next.ends_with("then Cut v1"),
            "{}",
            moved.next
        );

        // Main with commits the release lacks: refused, nothing moves.
        super::add(&store, "shop", "v2", "", "").unwrap();
        plan_done(&store, "v2");
        promote("v2", "candidate").unwrap();
        on_release(&repo, "release/v2", "two", "two\n");
        commit_file(&repo, "hotfix", "on main\n", "hotfix on main");
        let main_before = coderepo::rev_parse(&repo, "main").unwrap();
        let err = promote("v2", "main").unwrap_err().to_string();
        assert!(err.contains("main has commits release/v2 lacks"), "{err}");
        assert!(err.contains("nothing was changed"), "{err}");
        assert_eq!(coderepo::rev_parse(&repo, "main").unwrap(), main_before);
        let r = super::load(&store, "shop").unwrap();
        assert_eq!(r[1].stage, "candidate");
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&repo);
    }

    /// FEAT-212 R-6: the cut tags only once main is at the release tip and that commit is on
    /// origin/main; until then it is refused with the push to make, and nothing is tagged. kanbanr
    /// never pushes: the remote has no tag afterwards.
    #[test]
    fn cut_tags_main_only_when_pushed() {
        let (store, dir, repo) = board_and_repo("cut-pushed");
        let bare = with_remote(&repo);
        configure(&store, THREE);
        let promote =
            |to: &str| super::promote(&store, "shop", "v1", Some(to), "Ada", "", Some(&repo));
        promote("candidate").unwrap();
        on_release(&repo, "release/v1", "fix", "fixed\n");
        promote("main").unwrap();
        let err = promote("production").unwrap_err().to_string();
        assert!(
            err.contains("pushed (production)")
                && err.contains("push main (`git push origin main`), then wait for CI"),
            "{err}"
        );
        assert!(err.contains("nothing was changed"), "{err}");
        assert!(!coderepo::tag_exists(&repo, "v1"));
        assert_eq!(super::load(&store, "shop").unwrap()[0].stage, "main");

        plain_git(&repo, &["push", "-q", "origin", "main"]);
        let plan = super::plan_promotion(
            &store,
            "shop",
            "v1",
            None,
            "",
            Some(&repo),
            super::Fetch::No,
        )
        .unwrap();
        assert!(plan.ready, "{:#?}", plan.missing);
        let tip = coderepo::rev_parse(&repo, "main").unwrap();
        assert_eq!(
            plan.tag_commit.as_ref().map(|c| c.sha.as_str()),
            Some(tip.as_str())
        );
        let cut = promote("production").unwrap();
        assert_eq!(cut.tagged, "v1");
        assert_eq!(cut.main_branch, "", "main was already there");
        assert_eq!(
            coderepo::rev_parse(&repo, "v1").unwrap(),
            tip,
            "main's tip is tagged"
        );
        assert_eq!(cut.release.state, super::ReleaseState::Shipped);
        assert_eq!(cut.next, "push the tag: `git push origin v1`");
        assert_eq!(
            plain_git(&repo, &["ls-remote", "--tags", &bare.to_string_lossy()]),
            "",
            "nothing was pushed"
        );
        for d in [&dir, &repo, &bare] {
            let _ = std::fs::remove_dir_all(d);
        }
    }

    /// FEAT-212 R-7: applying fetches main first, so a push made elsewhere counts; with the remote
    /// out of reach it judges from the last-fetched refs and says the fetch failed.
    #[test]
    fn promote_fetches_and_works_offline() {
        let (store, dir, repo) = board_and_repo("fetch");
        let bare = with_remote(&repo);
        configure(&store, THREE);
        let promote =
            |v: &str, to: &str| super::promote(&store, "shop", v, Some(to), "Ada", "", Some(&repo));
        promote("v1", "candidate").unwrap();
        on_release(&repo, "release/v1", "fix", "fixed\n");
        promote("v1", "main").unwrap();
        // Pushed, but not yet fetched: this clone's origin/main does not know yet. A push by path
        // leaves origin/main alone on Linux, but Windows's git matches the path to `origin` and
        // moves it (FEAT-219), so it is put back to where it was.
        let before = plain_git(&repo, &["rev-parse", "refs/remotes/origin/main"]);
        plain_git(&repo, &["push", "-q", &bare.to_string_lossy(), "main:main"]);
        plain_git(&repo, &["update-ref", "refs/remotes/origin/main", &before]);
        let stale = super::plan_promotion(
            &store,
            "shop",
            "v1",
            None,
            "",
            Some(&repo),
            super::Fetch::No,
        )
        .unwrap();
        assert!(
            !stale.ready,
            "the remote-tracking ref has not seen the push"
        );
        assert_eq!(stale.origin.as_ref().map(|o| o.fetched), Some(false));
        let cut = promote("v1", "production").unwrap();
        assert_eq!(cut.tagged, "v1");
        let origin = cut.origin.unwrap();
        assert!(
            origin.fetched && origin.fetch_error.is_empty(),
            "{origin:?}"
        );
        assert_eq!(origin.tracking, "origin/main");

        // Offline: the fetch fails, the last-fetched refs decide.
        super::add(&store, "shop", "v2", "", "").unwrap();
        plan_done(&store, "v2");
        promote("v2", "candidate").unwrap();
        on_release(&repo, "release/v2", "two", "two\n");
        promote("v2", "main").unwrap();
        plain_git(&repo, &["push", "-q", "origin", "main"]);
        plain_git(
            &repo,
            &[
                "remote",
                "set-url",
                "origin",
                "/nonexistent/kanbanr-offline.git",
            ],
        );
        let cut = promote("v2", "production").unwrap();
        assert_eq!(cut.tagged, "v2");
        let origin = cut.origin.unwrap();
        assert!(
            !origin.fetched && !origin.fetch_error.is_empty(),
            "{origin:?}"
        );
        for d in [&dir, &repo, &bare] {
            let _ = std::fs::remove_dir_all(d);
        }
    }

    /// The files a prepared release is made from, committed on main.
    fn prepare_fixture(repo: &Path) {
        std::fs::create_dir_all(repo.join("web")).unwrap();
        std::fs::create_dir_all(repo.join("docs")).unwrap();
        std::fs::write(
            repo.join("Cargo.toml"),
            "[package]\nname = \"x\"\nversion = \"0.1.0\"\n",
        )
        .unwrap();
        std::fs::write(
            repo.join("web/package.json"),
            "{\n  \"name\": \"w\",\n  \"version\": \"0.1.0\"\n}\n",
        )
        .unwrap();
        let changelog = "# Changelog\n\n## [Unreleased]\n\n### Added\n\n- Gates.\n\n\
                         [Unreleased]: https://example.com/r/compare/v0.1.0...HEAD\n";
        std::fs::write(repo.join("CHANGELOG.md"), changelog).unwrap();
        std::fs::write(repo.join("docs/changelog.md"), changelog).unwrap();
        std::fs::write(
            repo.join("docs/SUMMARY.md"),
            "- [Intro](intro.md)\n- [Release notes](releases/index.md)\n",
        )
        .unwrap();
        coderepo::git(repo, &["add", "-A"]).unwrap();
        coderepo::git(repo, &["commit", "-q", "-m", "files"]).unwrap();
    }

    const PREPARE: &str = "release_prepare:\n  version_files:\n    - path: Cargo.toml\n    \
         - path: web/package.json\n  changelog: CHANGELOG.md\n  changelog_copies: [docs/changelog.md]\n  \
         notes: docs/releases/{version}.md\n  notes_listings:\n    \
         - { path: docs/SUMMARY.md, after: '- [Release notes](releases/index.md)', entry: '  - [{number}](releases/{version}.md)' }\n";

    /// FEAT-212 R-8: entering the stage with `prepare` makes one commit on release/<V> with the
    /// version files, the dated changelog heading and its copy, the notes draft and its listing —
    /// nothing checked out, the working tree as it was — carrying `[no-ref]` and no `Refs`.
    #[test]
    fn prepare_commits_version_changelog_and_notes() {
        let (store, dir, repo) = board_and_repo("prepare");
        prepare_fixture(&repo);
        super::add(&store, "shop", "v0.2.0", "", "Gates").unwrap();
        plan_done(&store, "v0.2.0");
        configure(&store, &format!("{THREE}{PREPARE}"));
        let plan = super::plan_promotion(
            &store,
            "shop",
            "v0.2.0",
            None,
            "",
            Some(&repo),
            super::Fetch::No,
        )
        .unwrap();
        let prep = plan
            .steps
            .iter()
            .find(|s| s.action.name() == "prepare")
            .unwrap();
        assert_eq!(
            prep.does,
            "commits the version 0.2.0, the changelog heading and draft notes to release/v0.2.0"
        );
        let main_before = coderepo::rev_parse(&repo, "main").unwrap();
        let done = super::promote(&store, "shop", "v0.2.0", None, "Ada", "", Some(&repo)).unwrap();
        assert_eq!(done.branch_created, "release/v0.2.0");
        let prepared = done.prepared.clone().unwrap();
        assert_eq!(
            prepared.files,
            [
                "Cargo.toml",
                "web/package.json",
                "docs/changelog.md",
                "CHANGELOG.md",
                "docs/releases/v0.2.0.md",
                "docs/SUMMARY.md"
            ]
        );
        assert_eq!(prepared.notes, "docs/releases/v0.2.0.md");
        let tip = coderepo::rev_parse(&repo, "release/v0.2.0").unwrap();
        assert_eq!(tip, prepared.sha);
        assert_eq!(
            coderepo::git(
                &repo,
                &["rev-list", "--count", &format!("{main_before}..{tip}")]
            )
            .unwrap(),
            "1",
            "one commit"
        );
        let at = |path: &str| coderepo::read_blob(&repo, &tip, path).unwrap().unwrap().1;
        assert!(at("Cargo.toml").contains("version = \"0.2.0\""));
        assert!(at("web/package.json").contains("\"version\": \"0.2.0\""));
        let changelog = at("CHANGELOG.md");
        assert!(
            changelog.contains("## [Unreleased]\n\n## [0.2.0] - "),
            "{changelog}"
        );
        assert!(
            changelog.contains(
                "[Unreleased]: https://example.com/r/compare/v0.2.0...HEAD\n\
                 [0.2.0]: https://example.com/r/compare/v0.1.0...v0.2.0"
            ),
            "{changelog}"
        );
        assert_eq!(at("docs/changelog.md"), changelog);
        assert!(at("docs/releases/v0.2.0.md").starts_with("# v0.2.0 — Gates"));
        assert!(
            at("docs/SUMMARY.md").contains(
                "- [Release notes](releases/index.md)\n  - [0.2.0](releases/v0.2.0.md)\n"
            )
        );
        let message = coderepo::git(&repo, &["log", "-1", "--format=%B", &tip]).unwrap();
        assert!(
            message.starts_with("Release v0.2.0: version, changelog and notes"),
            "{message}"
        );
        assert!(message.contains("Prepared by `kanbanr release promote v0.2.0 candidate`:"));
        assert!(message.contains("Kanbanr-Release: v0.2.0"));
        assert!(crate::scm::escape_reason(&message).is_some(), "{message}");
        assert!(!message.contains("Refs:"));
        // Nothing checked out moved.
        assert_eq!(coderepo::current_branch(&repo).as_deref(), Some("main"));
        assert_eq!(coderepo::rev_parse(&repo, "main").unwrap(), main_before);
        assert!(
            std::fs::read_to_string(repo.join("Cargo.toml"))
                .unwrap()
                .contains("0.1.0")
        );
        assert!(coderepo::is_clean(&repo));
        // Prepared once: entering the stage again has nothing left to do.
        let err = super::promote(
            &store,
            "shop",
            "v0.2.0",
            Some("candidate"),
            "Ada",
            "",
            Some(&repo),
        )
        .unwrap_err()
        .to_string();
        assert!(err.contains("v0.2.0 is already at candidate"), "{err}");
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&repo);
    }

    /// DEF-057 R-1: a candidate whose release-prepare configuration changed since it entered
    /// candidate offers entering candidate again, on the default plan only.
    #[test]
    fn release_plan_offers_candidate_again_after_prepare_changes() {
        let (store, dir, repo) = board_and_repo("def057");
        prepare_fixture(&repo);
        super::add(&store, "shop", "v0.2.0", "", "Gates").unwrap();
        plan_done(&store, "v0.2.0");
        configure(&store, THREE);
        let plan = |to: Option<&str>, repo: Option<&Path>| {
            super::plan_promotion(&store, "shop", "v0.2.0", to, "", repo, super::Fetch::No).unwrap()
        };
        super::promote(
            &store,
            "shop",
            "v0.2.0",
            Some("candidate"),
            "Ada",
            "",
            Some(&repo),
        )
        .unwrap();
        let before = plan(None, Some(&repo));
        assert_eq!(before.to, "main");
        assert!(before.again.is_none(), "nothing configured");
        configure(&store, &format!("{THREE}{PREPARE}"));
        let after = plan(None, Some(&repo));
        assert_eq!(after.to, "main");
        let again = after.again.expect("offered");
        assert_eq!(again.stage, "candidate");
        assert_eq!(again.button, "Promote v0.2.0 to candidate again");
        assert_eq!(
            again.does,
            ["commits the version 0.2.0, the changelog heading and draft notes to release/v0.2.0"]
        );
        assert!(again.ready, "{:?}", again.missing);
        assert!(again.missing.is_empty());
        assert!(
            plan(Some("main"), Some(&repo)).again.is_none(),
            "only the default plan offers"
        );
        assert!(plan(None, None).again.is_none(), "no repository");
        super::promote(
            &store,
            "shop",
            "v0.2.0",
            Some("candidate"),
            "Ada",
            "",
            Some(&repo),
        )
        .unwrap();
        let releases = super::load(&store, "shop").unwrap();
        let last = releases
            .iter()
            .find(|r| r.version == "v0.2.0")
            .and_then(|r| r.stages.last())
            .unwrap();
        assert!(last.reason.starts_with("again: "), "{}", last.reason);
        assert!(
            plan(None, Some(&repo)).again.is_none(),
            "redone: nothing left"
        );
        let err = super::promote(
            &store,
            "shop",
            "v0.2.0",
            Some("candidate"),
            "Ada",
            "",
            Some(&repo),
        )
        .unwrap_err()
        .to_string();
        assert!(err.contains("already at candidate"), "{err}");
        super::promote(
            &store,
            "shop",
            "v0.2.0",
            Some("main"),
            "Ada",
            "",
            Some(&repo),
        )
        .unwrap();
        // Main does not prepare, whatever the configuration says.
        assert!(
            plan(None, Some(&repo)).again.is_none(),
            "main does not prepare"
        );
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&repo);
    }

    /// DEF-057 timing: the default plan of a candidate with release-prepare configured and the
    /// preparation changed, three runs, median printed. Run on demand: `-- --ignored --nocapture`.
    mod perf {
        use super::*;

        // time-budget: no, the time is printed, not asserted
        #[test]
        #[ignore]
        fn plan_promotion_on_a_candidate() {
            let (store, dir, repo) = board_and_repo("def057perf");
            prepare_fixture(&repo);
            super::super::add(&store, "shop", "v0.2.0", "", "Gates").unwrap();
            plan_done(&store, "v0.2.0");
            configure(&store, THREE);
            super::super::promote(
                &store,
                "shop",
                "v0.2.0",
                Some("candidate"),
                "Ada",
                "",
                Some(&repo),
            )
            .unwrap();
            configure(&store, &format!("{THREE}{PREPARE}"));
            let mut ms = Vec::new();
            for _ in 0..3 {
                let t = std::time::Instant::now();
                super::super::plan_promotion(
                    &store,
                    "shop",
                    "v0.2.0",
                    None,
                    "",
                    Some(&repo),
                    super::super::Fetch::No,
                )
                .unwrap();
                ms.push(t.elapsed().as_secs_f64() * 1000.0);
            }
            ms.sort_by(|a, b| a.partial_cmp(b).unwrap());
            println!("PERF plan_promotion median {:.1} ms (runs {:?})", ms[1], ms);
            let _ = std::fs::remove_dir_all(&dir);
            let _ = std::fs::remove_dir_all(&repo);
        }
    }

    /// A board and repo with a changelog configured and `changelog` committed on main; a finished
    /// feature and a finished defect planned into v0.1.0 when `ship` is set.
    fn changelog_fixture(tag: &str, changelog: &str, ship: bool) -> (Store, PathBuf, PathBuf) {
        let (store, dir, repo) = board_and_repo(tag);
        std::fs::write(repo.join("CHANGELOG.md"), changelog).unwrap();
        coderepo::git(&repo, &["add", "-A"]).unwrap();
        coderepo::git(&repo, &["commit", "-q", "-m", "changelog"]).unwrap();
        super::add(&store, "shop", "v0.1.0", "", "").unwrap();
        if ship {
            let feature = plan_done(&store, "v0.1.0");
            let defect = store
                .add_feature_of_kind("shop", "Mend it", "", "M", None, Some("defect"))
                .unwrap()
                .code;
            for status in ["Scheduled", "Completed"] {
                store
                    .move_feature_approved("shop", &defect, status, None)
                    .unwrap();
            }
            super::plan(&store, "shop", "v0.1.0", &[feature, defect]).unwrap();
        } else {
            let code = store
                .add_feature("shop", "Not done", "", "M", None)
                .unwrap()
                .code;
            super::plan(&store, "shop", "v0.1.0", &[code]).unwrap();
        }
        configure(
            &store,
            &format!("{THREE}release_prepare:\n  changelog: CHANGELOG.md\n"),
        );
        (store, dir, repo)
    }

    fn promote_candidate(store: &Store, repo: &Path) -> super::Promoted {
        super::promote(store, "shop", "v0.1.0", None, "Ada", "", Some(repo)).unwrap()
    }

    /// DEF-044 R-1: candidate fills the version's changelog section from what ships, grouped,
    /// leaving an empty Unreleased heading; entries already under Unreleased are kept as they are.
    #[test]
    fn candidate_fills_the_changelog_section() {
        let (store, dir, repo) = changelog_fixture(
            "cl-fill",
            "# Changelog\n\n## [Unreleased]\n\n## [0.0.1] - 2026-01-01\n- old\n",
            true,
        );
        promote_candidate(&store, &repo);
        let tip = coderepo::rev_parse(&repo, "release/v0.1.0").unwrap();
        let text = coderepo::read_blob(&repo, &tip, "CHANGELOG.md")
            .unwrap()
            .unwrap()
            .1;
        let want_head = format!(
            "# Changelog\n\n## [Unreleased]\n\n## [0.1.0] - {}\n\n### Added\n\n- Ships in v0.1.0 (",
            super::today_ymd()
        );
        assert!(text.starts_with(&want_head), "{text}");
        assert!(text.contains("\n\n### Fixed\n\n- Mend it ("), "{text}");
        assert!(
            text.ends_with(")\n\n## [0.0.1] - 2026-01-01\n- old\n"),
            "{text}"
        );
        let project = store.load_meta("shop").unwrap();
        let (ok, said) = super::prepared_at(&repo, &tip, &project, "v0.1.0", "release/v0.1.0");
        assert!(ok, "{said}");
        clean(&dir, &repo);

        // Entries already under Unreleased are the section, and nothing is added.
        let (store, dir, repo) = changelog_fixture(
            "cl-keep",
            "# Changelog\n\n## [Unreleased]\n\n- something\n\n## [0.0.1] - 2026-01-01\n- old\n",
            true,
        );
        promote_candidate(&store, &repo);
        let tip = coderepo::rev_parse(&repo, "release/v0.1.0").unwrap();
        let text = coderepo::read_blob(&repo, &tip, "CHANGELOG.md")
            .unwrap()
            .unwrap()
            .1;
        assert_eq!(
            text,
            format!(
                "# Changelog\n\n## [Unreleased]\n\n## [0.1.0] - {}\n\n- something\n\n## [0.0.1] - 2026-01-01\n- old\n",
                super::today_ymd()
            )
        );
        clean(&dir, &repo);
    }

    /// DEF-044 R-2: with nothing to put in the section the plan says so, the changelog is left
    /// alone, and `prepared` fails on it; an empty heading already on a branch reads as empty.
    #[test]
    fn candidate_reports_an_empty_changelog_section() {
        let original = "# Changelog\n\n## [Unreleased]\n\n## [0.0.1] - 2026-01-01\n- old\n";
        let (store, dir, repo) = changelog_fixture("cl-empty", original, false);
        let plan = super::plan_promotion(
            &store,
            "shop",
            "v0.1.0",
            None,
            "",
            Some(&repo),
            super::Fetch::No,
        )
        .unwrap();
        let prep = plan
            .steps
            .iter()
            .find(|s| s.action.name() == "prepare")
            .unwrap();
        assert!(
            prep.does.contains("nothing to put under ## [0.1.0]"),
            "{}",
            prep.does
        );
        promote_candidate(&store, &repo);
        let tip = coderepo::rev_parse(&repo, "release/v0.1.0").unwrap();
        let text = coderepo::read_blob(&repo, &tip, "CHANGELOG.md")
            .unwrap()
            .unwrap()
            .1;
        assert_eq!(text, original, "no empty section is written");
        let project = store.load_meta("shop").unwrap();
        let (ok, said) = super::prepared_at(&repo, &tip, &project, "v0.1.0", "release/v0.1.0");
        assert!(!ok && said.contains("CHANGELOG.md (## [0.1.0])"), "{said}");

        // An empty heading on the branch is not prepared either.
        coderepo::commit_files(
            &repo,
            "release/v0.1.0",
            &[(
                "CHANGELOG.md".to_string(),
                "# Changelog\n\n## [Unreleased]\n\n## [0.1.0] - 2026-11-12\n\n## [0.0.1] - 2026-01-01\n"
                    .to_string(),
            )],
            "empty",
        )
        .unwrap();
        let tip = coderepo::rev_parse(&repo, "release/v0.1.0").unwrap();
        let (ok, said) = super::prepared_at(&repo, &tip, &project, "v0.1.0", "release/v0.1.0");
        assert!(!ok && said.contains("is empty"), "{said}");
        clean(&dir, &repo);
    }

    /// DEF-005 R-1: the cut writes the notes file at the tagged commit to the board's release
    /// document; the generated text is only for a release with no such file.
    #[test]
    fn cut_copies_the_shipped_notes_to_the_board() {
        let (store, dir, repo) = board_and_repo("shipped-notes");
        prepare_fixture(&repo);
        super::add(&store, "shop", "v0.2.0", "", "Gates").unwrap();
        plan_done(&store, "v0.2.0");
        configure(
            &store,
            &format!(
                "release_stages: [candidate, production]\nrelease_gates:\n  \
                 candidate: {{ on_enter: [branch, prepare] }}\n  production: {{ on_enter: [tag] }}\n{PREPARE}"
            ),
        );
        super::promote(&store, "shop", "v0.2.0", None, "Ada", "", Some(&repo)).unwrap();
        // The notes are written by hand on the release branch before the cut.
        let written = "# v0.2.0 — Gates\n\nWritten by hand, and shipped.\n";
        coderepo::commit_files(
            &repo,
            "release/v0.2.0",
            &[("docs/releases/v0.2.0.md".to_string(), written.to_string())],
            "notes",
        )
        .unwrap();
        let done = super::promote(&store, "shop", "v0.2.0", None, "Ada", "", Some(&repo)).unwrap();
        assert_eq!(done.tagged, "v0.2.0");
        assert_eq!(done.notes.as_deref(), Some(written));
        assert_eq!(
            store.read_doc("shop", "releases/v0.2.0.md").unwrap(),
            written
        );
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&repo);
    }

    /// FEAT-212 R-9: a version file that is missing, or whose match finds nothing, refuses the
    /// promotion, naming the file, and changes nothing — not even the branch.
    #[test]
    fn prepare_refuses_unmatched_version_file() {
        let (store, dir, repo) = board_and_repo("prepare-refused");
        commit_file(
            &repo,
            "Cargo.toml",
            "[package]\nname = \"x\"\n",
            "no version",
        );
        configure(
            &store,
            &format!("{THREE}release_prepare: {{ version_files: [{{ path: Cargo.toml }}] }}\n"),
        );
        let err = super::promote(&store, "shop", "v1", None, "Ada", "", Some(&repo))
            .unwrap_err()
            .to_string();
        assert!(
            err.contains("Cargo.toml") && err.contains("matches nothing"),
            "{err}"
        );
        assert!(err.contains("nothing was changed"), "{err}");
        assert!(!coderepo::branch_exists(&repo, "release/v1"));
        assert!(super::load(&store, "shop").unwrap()[0].stage.is_empty());

        configure(
            &store,
            &format!("{THREE}release_prepare: {{ version_files: [{{ path: absent.toml }}] }}\n"),
        );
        let err = super::promote(&store, "shop", "v1", None, "Ada", "", Some(&repo))
            .unwrap_err()
            .to_string();
        assert!(
            err.contains("absent.toml does not exist on release/v1"),
            "{err}"
        );
        assert!(!coderepo::branch_exists(&repo, "release/v1"));
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&repo);
    }

    /// FEAT-212 R-8: a file listed several times, each with its own match — a lockfile naming
    /// three of the project's crates — gets every entry applied, in order, and is written once, in
    /// the one preparation commit; the `prepared` check then holds for each entry.
    #[test]
    fn prepare_applies_every_entry_for_a_file() {
        let (store, dir, repo) = board_and_repo("prepare-lockfile");
        let pkg = |name: &str, version: &str| {
            format!("[[package]]\nname = \"{name}\"\nversion = \"{version}\"\n\n")
        };
        let lock = format!(
            "version = 4\n\n{}{}{}{}",
            pkg("kanbanr-cli", "0.1.0"),
            pkg("kanbanr-core", "0.1.0"),
            pkg("kanbanr-server", "0.1.0"),
            pkg("serde", "0.1.0"),
        );
        commit_file(&repo, "Cargo.lock", &lock, "lockfile");
        let entry = |name: &str| {
            format!(
                "    - path: Cargo.lock\n      match: \"name = \\\"{name}\\\"\\nversion = \\\"{{version}}\\\"\"\n"
            )
        };
        configure(
            &store,
            &format!(
                "{THREE}release_prepare:\n  version_files:\n{}{}{}",
                entry("kanbanr-core"),
                entry("kanbanr-cli"),
                entry("kanbanr-server")
            ),
        );
        let main_before = coderepo::rev_parse(&repo, "main").unwrap();
        let done = super::promote(&store, "shop", "v1", None, "Ada", "", Some(&repo)).unwrap();
        let prepared = done.prepared.clone().unwrap();
        assert_eq!(prepared.files, ["Cargo.lock"], "written once");
        let tip = coderepo::rev_parse(&repo, "release/v1").unwrap();
        assert_eq!(tip, prepared.sha);
        assert_eq!(
            coderepo::git(
                &repo,
                &["rev-list", "--count", &format!("{main_before}..{tip}")]
            )
            .unwrap(),
            "1",
            "one commit"
        );
        let got = coderepo::read_blob(&repo, &tip, "Cargo.lock")
            .unwrap()
            .unwrap()
            .1;
        assert_eq!(
            got,
            format!(
                "version = 4\n\n{}{}{}{}",
                pkg("kanbanr-cli", "1"),
                pkg("kanbanr-core", "1"),
                pkg("kanbanr-server", "1"),
                pkg("serde", "0.1.0"),
            ),
            "every entry applied, nothing else touched"
        );
        let project = store.load_meta("shop").unwrap();
        let (ok, said) = super::prepared_at(&repo, &tip, &project, "v1", "release/v1");
        assert!(ok, "{said}");
        // Before preparation no entry is carried: the check fails, naming the file once.
        let (ok, said) = super::prepared_at(&repo, &main_before, &project, "v1", "release/v1");
        assert!(!ok);
        assert_eq!(said.matches("Cargo.lock").count(), 1, "{said}");
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&repo);
    }

    /// FEAT-212 R-10: with nothing configured to prepare, `prepare` bumps nothing, the plan says
    /// so, and no commit is made.
    #[test]
    fn prepare_with_nothing_configured_makes_no_commit() {
        let (store, dir, repo) = board_and_repo("prepare-nothing");
        configure(&store, THREE);
        let plan = super::plan_promotion(
            &store,
            "shop",
            "v1",
            None,
            "",
            Some(&repo),
            super::Fetch::No,
        )
        .unwrap();
        let prep = plan
            .steps
            .iter()
            .find(|s| s.action.name() == "prepare")
            .unwrap();
        assert!(prep.noop);
        assert!(
            prep.does.contains("no version files configured"),
            "{}",
            prep.does
        );
        let done = super::promote(&store, "shop", "v1", None, "Ada", "", Some(&repo)).unwrap();
        assert!(done.prepared.is_none());
        assert_eq!(
            coderepo::rev_parse(&repo, "release/v1").unwrap(),
            coderepo::rev_parse(&repo, "main").unwrap(),
            "no commit"
        );
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&repo);
    }

    /// FEAT-212 R-11: when the board step fails after every git step — branch, preparation,
    /// main, tag — each is undone, newest first: no branch, main and its files as they were, no
    /// tag, and the release where it was.
    #[test]
    fn failed_promotion_undoes_every_step() {
        let (store, dir, repo) = board_and_repo("undo-all");
        prepare_fixture(&repo);
        configure(
            &store,
            &format!(
                "release_stages: [ship]\nrelease_gates: {{ ship: {{ on_enter: [branch, prepare, \
                 move_main, tag] }} }}\n{PREPARE}"
            ),
        );
        let main_before = coderepo::rev_parse(&repo, "main").unwrap();
        let releases_before = super::load(&store, "shop").unwrap();
        // The notes go to the board doc releases/v1.md: a folder of that name where the file
        // belongs makes the board step fail after the repository steps have run.
        store
            .write_doc("shop", "releases/v1.md/in-the-way.md", "x")
            .unwrap();
        let err = super::promote(&store, "shop", "v1", None, "Ada", "", Some(&repo))
            .unwrap_err()
            .to_string();
        assert!(err.contains("put back as it was"), "{err}");
        assert!(
            !coderepo::branch_exists(&repo, "release/v1"),
            "the branch is gone"
        );
        assert!(!coderepo::tag_exists(&repo, "v1"), "the tag is gone");
        assert_eq!(coderepo::rev_parse(&repo, "main").unwrap(), main_before);
        assert!(
            std::fs::read_to_string(repo.join("Cargo.toml"))
                .unwrap()
                .contains("0.1.0")
        );
        assert!(!repo.join("docs/releases").exists());
        assert!(coderepo::is_clean(&repo));
        assert_eq!(super::load(&store, "shop").unwrap(), releases_before);
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&repo);
    }

    /// FEAT-212 R-14: a promotion carrying the release tip its caller's plan showed is refused if
    /// the branch has moved since.
    #[test]
    fn promote_refuses_when_release_moved_since_plan() {
        let (store, dir, repo) = board_and_repo("expect");
        super::promote(&store, "shop", "v1", None, "Ada", "", Some(&repo)).unwrap();
        let plan = super::plan_promotion(
            &store,
            "shop",
            "v1",
            Some("production"),
            "",
            Some(&repo),
            super::Fetch::No,
        )
        .unwrap();
        assert!(plan.ready && plan.cut, "{:#?}", plan.missing);
        on_release(&repo, "release/v1", "late", "late\n");
        let opts = super::PromoteOptions {
            expect_tip: Some(&plan.release_tip),
            fetch: super::Fetch::No,
            origin: "",
            accept_untested: &[],
        };
        let err = super::promote_with(
            &store,
            "shop",
            "v1",
            Some("production"),
            "Ada",
            "",
            Some(&repo),
            opts,
        )
        .unwrap_err()
        .to_string();
        assert!(
            err.contains("release/v1 moved since the plan you saw"),
            "{err}"
        );
        assert!(!coderepo::tag_exists(&repo, "v1"));
        assert_eq!(super::load(&store, "shop").unwrap()[0].stage, "candidate");
        // With the tip it shows now, it goes.
        let now = coderepo::rev_parse(&repo, "release/v1").unwrap();
        let opts = super::PromoteOptions {
            expect_tip: Some(&now),
            fetch: super::Fetch::No,
            origin: "",
            accept_untested: &[],
        };
        super::promote_with(
            &store,
            "shop",
            "v1",
            Some("production"),
            "Ada",
            "",
            Some(&repo),
            opts,
        )
        .unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&repo);
    }

    /// FEAT-212 R-4: a promotion whose stage requires what is not there is refused with every
    /// missing condition and its fix, before anything changes.
    #[test]
    fn promotion_refused_lists_every_missing_condition() {
        let (store, dir, repo) = board_and_repo("missing");
        commit_file(
            &repo,
            "Cargo.toml",
            "[package]\nversion = \"0.1.0\"\n",
            "manifest",
        );
        configure(
            &store,
            "release_stages: [candidate, production]\n\
             release_gates:\n  production: { requires: [items_finished, prepared, main_at_release, \
             pushed], on_enter: [tag] }\n\
             release_prepare: { version_files: [{ path: Cargo.toml }] }\n",
        );
        let code = store
            .add_feature("shop", "Unfinished", "", "M", None)
            .unwrap()
            .code;
        super::plan(&store, "shop", "v1", std::slice::from_ref(&code)).unwrap();
        super::promote(&store, "shop", "v1", None, "Ada", "", Some(&repo)).unwrap();
        on_release(&repo, "release/v1", "fix", "fixed\n");
        let err = super::promote(&store, "shop", "v1", None, "Ada", "", Some(&repo))
            .unwrap_err()
            .to_string();
        assert!(
            err.contains("v1 cannot go to production yet — nothing was changed:"),
            "{err}"
        );
        for want in [
            format!("items_finished (production): {code} would carry over — {code} carries over:"),
            "Finish it, or plan it into another release".to_string(),
            "prepared (production): release/v1 does not carry 1 yet: Cargo.toml — give a stage \
             the prepare action"
                .to_string(),
            "main_at_release (production): main is not at release/v1 — fast-forward main to \
             release/v1"
                .to_string(),
            "pushed (production): main has no remote-tracking branch".to_string(),
            "push main (`git push origin main`), then wait for CI".to_string(),
        ] {
            assert!(err.contains(&want), "missing {want:?} in\n{err}");
        }
        assert!(!coderepo::tag_exists(&repo, "v1"));
        assert_eq!(super::load(&store, "shop").unwrap()[0].stage, "candidate");
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&repo);
    }

    /// A board and repository of this test's own, by canonical path, under the system temporary
    /// directory — never a real board.
    fn assert_own(store: &Store, dir: &Path, repo: &Path) {
        let tmp = std::env::temp_dir().canonicalize().unwrap();
        let board = store.data_dir().canonicalize().unwrap();
        assert_eq!(board, dir.canonicalize().unwrap(), "the test's own board");
        assert!(board.starts_with(&tmp), "{}", board.display());
        assert!(repo.canonicalize().unwrap().starts_with(&tmp));
    }

    /// A release promoted to candidate with `prepare`, its notes drafted on release/v0.2.0.
    fn notes_fixture(tag: &str) -> (Store, PathBuf, PathBuf) {
        let (store, dir, repo) = board_and_repo(tag);
        assert_own(&store, &dir, &repo);
        prepare_fixture(&repo);
        super::add(&store, "shop", "v0.2.0", "", "Gates").unwrap();
        plan_done(&store, "v0.2.0");
        configure(&store, &format!("{THREE}{PREPARE}"));
        super::promote(&store, "shop", "v0.2.0", None, "Ada", "", Some(&repo)).unwrap();
        (store, dir, repo)
    }

    /// DEF-078: v0.2.0 promoted to candidate with `prepare` while the one item planned into it is
    /// not finished, so its draft notes name no item. Returns the item's code.
    fn unfinished_notes_fixture(tag: &str) -> (Store, PathBuf, PathBuf, String) {
        let (store, dir, repo) = board_and_repo(tag);
        assert_own(&store, &dir, &repo);
        prepare_fixture(&repo);
        super::add(&store, "shop", "v0.2.0", "", "Gates").unwrap();
        let code = store
            .add_feature("shop", "Ships later", "", "M", None)
            .unwrap()
            .code;
        super::plan(&store, "shop", "v0.2.0", std::slice::from_ref(&code)).unwrap();
        configure(&store, &format!("{THREE}{PREPARE}"));
        super::promote(&store, "shop", "v0.2.0", None, "Ada", "", Some(&repo)).unwrap();
        (store, dir, repo, code)
    }

    /// What `prepare` would write for v0.2.0 now, at its branch tip.
    fn prepare_now(store: &Store, repo: &Path) -> super::PrepWork {
        let project = store.load_meta("shop").unwrap();
        let releases = super::load(store, "shop").unwrap();
        let index = releases.iter().position(|r| r.version == "v0.2.0").unwrap();
        let tip = coderepo::rev_parse(repo, "release/v0.2.0").unwrap();
        super::work_prepare(
            store,
            "shop",
            &project,
            &releases,
            index,
            repo,
            &tip,
            "release/v0.2.0",
            "test",
        )
        .unwrap()
    }

    /// Finish an item already planned into a release, as the person would, with a reason.
    fn finish(store: &Store, code: &str) {
        for status in ["Scheduled", "Completed"] {
            store
                .move_feature_approved("shop", code, status, Some("finished in the test"))
                .unwrap();
        }
    }

    /// DEF-078 R-3: preparing again replaces an untouched draft that no longer names what ships;
    /// a current draft and notes written by hand are kept.
    #[test]
    fn preparing_again_replaces_a_stale_untouched_draft() {
        const NOTES: &str = "docs/releases/v0.2.0.md";
        let (store, dir, repo, code) = unfinished_notes_fixture("notes-stale-prep");
        let tip = coderepo::rev_parse(&repo, "release/v0.2.0").unwrap();
        let draft = coderepo::read_blob(&repo, &tip, NOTES).unwrap().unwrap().1;
        assert!(
            draft.contains("Nothing planned for this release was finished."),
            "{draft}"
        );
        // The draft names nothing and nothing ships: it is current, and kept.
        let current = prepare_now(&store, &repo);
        assert!(
            !current.files.iter().any(|(p, _)| p == NOTES),
            "{:?}",
            current.files
        );
        // The item finishes: the draft is stale and is written again, naming it.
        finish(&store, &code);
        let stale = prepare_now(&store, &repo);
        let (_, text) = stale
            .files
            .iter()
            .find(|(p, _)| p == NOTES)
            .unwrap_or_else(|| panic!("{:?}", stale.files));
        assert!(
            text.contains(&format!("### {code} — Ships later")),
            "{text}"
        );
        assert!(!text.contains("Nothing planned"), "{text}");
        assert!(stale.does.contains("draft notes again"), "{}", stale.does);
        // Notes written by hand are never replaced.
        super::set_release_notes(
            &store,
            "shop",
            "v0.2.0",
            Some(&repo),
            Some("# v0.2.0\n\nHand-written.\n"),
            None,
            "Ada",
        )
        .unwrap();
        let hand = prepare_now(&store, &repo);
        assert!(
            !hand.files.iter().any(|(p, _)| p == NOTES),
            "{:?}",
            hand.files
        );
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&repo);
    }

    /// DEF-078 R-4: the plan to the stage that moves main says when the draft notes no longer
    /// name what would ship; with a current draft it says nothing of them.
    #[test]
    fn the_plan_warns_when_the_draft_notes_are_stale() {
        let (store, dir, repo, code) = unfinished_notes_fixture("notes-stale-plan");
        let plan = || {
            super::plan_promotion(
                &store,
                "shop",
                "v0.2.0",
                Some("main"),
                "",
                Some(&repo),
                super::Fetch::No,
            )
            .unwrap()
        };
        let about_notes = |p: &super::ReleasePlan| -> Vec<String> {
            p.warnings
                .iter()
                .filter(|w| w.contains("draft notes"))
                .cloned()
                .collect()
        };
        let current = plan();
        assert!(about_notes(&current).is_empty(), "{:?}", current.warnings);
        finish(&store, &code);
        let stale = plan();
        let said = about_notes(&stale);
        assert_eq!(said.len(), 1, "{:?}", stale.warnings);
        assert!(said[0].contains(&format!("missing: {code}")), "{}", said[0]);
        assert!(
            said[0].contains("`kanbanr release notes v0.2.0 --file <file>`"),
            "{}",
            said[0]
        );
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&repo);
    }

    /// FEAT-216 R-1: a release's notes are read at the tip of release/<V>, from the path the
    /// config names, without checking it out; what is missing is said plainly.
    #[test]
    fn release_notes_read_from_the_release_branch() {
        let (store, dir, repo) = notes_fixture("notes-read");
        let tip = coderepo::rev_parse(&repo, "release/v0.2.0").unwrap();
        let notes = super::release_notes(&store, "shop", "v0.2.0", Some(&repo)).unwrap();
        assert_eq!(notes.path, "docs/releases/v0.2.0.md");
        assert_eq!(notes.branch, "release/v0.2.0");
        assert_eq!(notes.at, tip[..7]);
        assert!(notes.text.starts_with("# v0.2.0 — Gates"), "{}", notes.text);
        assert_eq!(
            notes.text,
            coderepo::read_blob(&repo, &tip, "docs/releases/v0.2.0.md")
                .unwrap()
                .unwrap()
                .1
        );
        assert!(notes.editable && notes.why_not.is_empty());
        // Nothing checked out: the notes are not in the working tree.
        assert_eq!(coderepo::current_branch(&repo).as_deref(), Some("main"));
        assert!(!repo.join("docs/releases/v0.2.0.md").exists());

        let err = |v: &str, r: Option<&Path>| {
            super::release_notes(&store, "shop", v, r)
                .unwrap_err()
                .to_string()
        };
        assert!(err("v9", Some(&repo)).contains("no release v9"));
        assert!(
            err("v0.2.0", None).contains("in the code repository"),
            "no repository"
        );
        super::add(&store, "shop", "v0.3.0", "", "").unwrap();
        assert!(
            err("v0.3.0", Some(&repo)).contains("promote it to candidate first"),
            "no branch yet"
        );
        // The file absent at the tip: a branch nothing has prepared.
        let mut rs = super::load(&store, "shop").unwrap();
        rs.iter_mut()
            .find(|r| r.version == "v0.3.0")
            .unwrap()
            .branch = "release/v0.3.0".into();
        super::save(&store, "shop", &rs).unwrap();
        coderepo::create_branch_from(&repo, "release/v0.3.0", "main").unwrap();
        let absent = err("v0.3.0", Some(&repo));
        assert!(
            absent.contains("docs/releases/v0.3.0.md on release/v0.3.0 at ")
                && !absent.contains("nothing has written"),
            "{absent}"
        );
        // No notes path configured, and none recorded (a board from before DEF-036).
        set_recorded(&store, "");
        let mut c = store.load_meta("shop").unwrap().config.cadence;
        c.release_prepare.notes = None;
        store.set_cadence("shop", None, c).unwrap();
        assert!(err("v0.2.0", Some(&repo)).contains("no release notes path is configured"));
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&repo);
    }

    /// DEF-036: the notes template changed to `template`, as the board's history records it.
    fn set_notes_template(store: &Store, dir: &Path, template: &str) {
        let mut c = store.load_meta("shop").unwrap().config.cadence;
        c.release_prepare.notes = Some(template.into());
        store.set_cadence("shop", None, c).unwrap();
        crate::git::commit(dir, "Ada", "ada@example.com", "notes path");
    }

    fn v2(store: &Store) -> super::Release {
        super::load(store, "shop")
            .unwrap()
            .into_iter()
            .find(|r| r.version == "v0.2.0")
            .unwrap()
    }

    /// Set v0.2.0's recorded notes path, as a board written before or after DEF-036 has it.
    fn set_recorded(store: &Store, path: &str) {
        let mut rs = super::load(store, "shop").unwrap();
        rs.iter_mut()
            .find(|r| r.version == "v0.2.0")
            .unwrap()
            .notes_path = path.into();
        super::save(store, "shop", &rs).unwrap();
    }

    /// A board that is a git repository, as a real one is, so its config has a history.
    fn board_history(dir: &Path) {
        crate::git::ensure_repo_as(dir, Some(("Ada", "ada@example.com")));
        crate::git::commit(dir, "Ada", "ada@example.com", "board");
    }

    /// DEF-036 R-1: a release's notes are read at the path they were written to, said so, after
    /// the configured path changes; the path is recorded when the notes are first written.
    #[test]
    fn notes_are_read_at_the_path_they_were_written_to_after_the_path_changes() {
        let (store, dir, repo) = notes_fixture("notes-moved");
        let before = super::release_notes(&store, "shop", "v0.2.0", Some(&repo)).unwrap();
        assert_eq!(before.path, "docs/releases/v0.2.0.md");
        set_notes_template(&store, &dir, "docs/guide/releases/{version}.md");
        let after = super::release_notes(&store, "shop", "v0.2.0", Some(&repo)).unwrap();
        assert_eq!(after.path, "docs/releases/v0.2.0.md");
        assert_eq!(after.text, before.text);
        assert_eq!(v2(&store).notes_path, "docs/releases/v0.2.0.md");
        // An edit lands where the notes are, not at the new path.
        let text = "# v0.2.0 — Gates\n\nEdited after the move.\n";
        let saved = super::set_release_notes(
            &store,
            "shop",
            "v0.2.0",
            Some(&repo),
            Some(text),
            None,
            "Ada",
        )
        .unwrap();
        assert_eq!(saved.notes.path, "docs/releases/v0.2.0.md");
        let tip = coderepo::rev_parse(&repo, "release/v0.2.0").unwrap();
        assert!(
            coderepo::read_blob(&repo, &tip, "docs/guide/releases/v0.2.0.md")
                .unwrap()
                .is_none()
        );
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&repo);
    }

    /// A release shipped from a two-stage flow, its notes at `docs/releases/v0.2.0.md`.
    fn shipped_fixture(tag: &str) -> (Store, PathBuf, PathBuf) {
        let (store, dir, repo) = board_and_repo(tag);
        assert_own(&store, &dir, &repo);
        prepare_fixture(&repo);
        super::add(&store, "shop", "v0.2.0", "", "Gates").unwrap();
        plan_done(&store, "v0.2.0");
        configure(
            &store,
            &format!(
                "release_stages: [candidate, production]\nrelease_gates:\n  \
                 candidate: {{ on_enter: [branch, prepare] }}\n  production: {{ on_enter: [tag] }}\n{PREPARE}"
            ),
        );
        super::promote(&store, "shop", "v0.2.0", None, "Ada", "", Some(&repo)).unwrap();
        super::promote(&store, "shop", "v0.2.0", None, "Ada", "", Some(&repo)).unwrap();
        (store, dir, repo)
    }

    /// DEF-036 R-2: a shipped release is read at its tag, even with its branch gone and the path
    /// changed; a tag without the file falls back to main at today's path.
    #[test]
    fn a_shipped_release_is_read_at_its_tag_then_main() {
        let (store, dir, repo) = shipped_fixture("notes-shipped");
        assert_eq!(v2(&store).state, super::ReleaseState::Shipped);
        coderepo::git(&repo, &["branch", "-q", "-D", "release/v0.2.0"]).unwrap();
        set_notes_template(&store, &dir, "docs/guide/releases/{version}.md");
        let tag = coderepo::rev_parse(&repo, "refs/tags/v0.2.0").unwrap();
        let read = super::release_notes(&store, "shop", "v0.2.0", Some(&repo)).unwrap();
        assert_eq!(read.path, "docs/releases/v0.2.0.md");
        assert_eq!(read.at, tag[..7]);
        assert!(!read.editable);

        // The tag lacks the recorded file; main has the notes at today's path.
        set_recorded(&store, "docs/gone/v0.2.0.md");
        std::fs::create_dir_all(repo.join("docs/guide/releases")).unwrap();
        std::fs::write(repo.join("docs/guide/releases/v0.2.0.md"), "# moved\n").unwrap();
        coderepo::git(&repo, &["add", "-A"]).unwrap();
        coderepo::git(&repo, &["commit", "-q", "-m", "moved"]).unwrap();
        let main = coderepo::rev_parse(&repo, "main").unwrap();
        let moved = super::release_notes(&store, "shop", "v0.2.0", Some(&repo)).unwrap();
        assert_eq!(moved.path, "docs/guide/releases/v0.2.0.md");
        assert_eq!(moved.text, "# moved\n");
        assert_eq!(moved.at, main[..7]);
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&repo);
    }

    /// DEF-080 R-3: with the board's history unreadable, the notes templates are today's alone.
    #[test]
    fn notes_templates_fall_back_to_todays_when_the_history_cannot_be_read() {
        let dir = std::env::temp_dir().join(format!("kanbanr-def080-notes-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let store = Store::new(dir.clone());
        store
            .init_project("shop", ProjectConfig::default_for("shop"))
            .unwrap();
        // path-compare: ok, the L-41 guard: the scratch folder is built from the same unresolved temp_dir()
        assert!(store.data_dir().starts_with(std::env::temp_dir()));
        board_history(&dir);
        set_notes_template(&store, &dir, "docs/book/{version}.md");
        set_notes_template(&store, &dir, "docs/guide/releases/{version}.md");
        let project = store.load_meta("shop").unwrap();
        assert_eq!(
            super::notes_templates(&store, "shop", &project),
            ["docs/guide/releases/{version}.md", "docs/book/{version}.md"]
        );
        std::fs::rename(dir.join(".git"), dir.join(".git-away")).unwrap();
        assert_eq!(
            super::notes_templates(&store, "shop", &project),
            ["docs/guide/releases/{version}.md"]
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// DEF-036 R-3: a release with no recorded path is found at a path the config named earlier.
    #[test]
    fn a_release_with_no_recorded_path_is_found_at_an_earlier_configured_path() {
        let (store, dir, repo) = notes_fixture("notes-history");
        board_history(&dir);
        set_recorded(&store, "");
        set_notes_template(&store, &dir, "docs/book/{version}.md");
        set_notes_template(&store, &dir, "docs/guide/releases/{version}.md");
        let read = super::release_notes(&store, "shop", "v0.2.0", Some(&repo)).unwrap();
        assert_eq!(read.path, "docs/releases/v0.2.0.md");
        assert!(read.text.starts_with("# v0.2.0"));
        // Reading recorded nothing.
        assert!(v2(&store).notes_path.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&repo);
    }

    /// DEF-036 R-4: missing notes name every path and ref looked at, and never say nothing has
    /// written them.
    #[test]
    fn missing_notes_name_every_path_tried() {
        let (store, dir, repo) = notes_fixture("notes-missing");
        board_history(&dir);
        set_recorded(&store, "");
        set_notes_template(&store, &dir, "docs/book/{version}.md");
        // Take the notes off the branch, so nothing has them anywhere.
        coderepo::git(&repo, &["checkout", "-q", "release/v0.2.0"]).unwrap();
        coderepo::git(&repo, &["rm", "-q", "docs/releases/v0.2.0.md"]).unwrap();
        coderepo::git(&repo, &["commit", "-q", "-m", "gone"]).unwrap();
        coderepo::git(&repo, &["checkout", "-q", "main"]).unwrap();
        let err = super::release_notes(&store, "shop", "v0.2.0", Some(&repo))
            .unwrap_err()
            .to_string();
        assert!(err.contains("v0.2.0's notes were not found"), "{err}");
        assert!(
            err.contains("docs/book/v0.2.0.md on release/v0.2.0 at "),
            "{err}"
        );
        assert!(
            err.contains("docs/releases/v0.2.0.md on release/v0.2.0 at "),
            "{err}"
        );
        assert!(!err.contains("nothing has written"), "{err}");
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&repo);
    }

    // ---- MNT-002: a patch of a release made before the book moved ----

    /// The book's folder before the move, built from two parts so the tree names it only in
    /// records (MNT-002 R-2).
    const OLD_BOOK: &str = concat!("docs/", "src");

    /// The release-prepare settings with the book at `book` ([`OLD_BOOK`] or `docs/guide`).
    fn book_prepare(book: &str) -> String {
        format!(
            "release_prepare:\n  version_files:\n    - path: Cargo.toml\n  changelog: CHANGELOG.md\n  \
             changelog_copies: [{book}/project/changelog.md]\n  \
             notes: {book}/releases/{{version}}.md\n  notes_listings:\n    \
             - {{ path: {book}/SUMMARY.md, after: '- [Release notes](releases/index.md)', \
             entry: '  - [{{number}}](releases/{{version}}.md)' }}\n    \
             - {{ path: {book}/releases/index.md, after: '# Release notes', \
             entry: '- [{{version}}]({{version}}.md)' }}\n"
        )
    }

    /// The files a prepared release is made from, with the book at `book`, committed on main.
    fn book_files(repo: &Path, book: &str) {
        let at = repo.join(book);
        std::fs::create_dir_all(at.join("project")).unwrap();
        std::fs::create_dir_all(at.join("releases")).unwrap();
        std::fs::write(
            repo.join("Cargo.toml"),
            "[package]\nname = \"x\"\nversion = \"0.1.0\"\n",
        )
        .unwrap();
        let changelog = "# Changelog\n\n## [Unreleased]\n\n### Added\n\n- Gates.\n\n\
                         [Unreleased]: https://example.com/r/compare/v0.1.0...HEAD\n";
        std::fs::write(repo.join("CHANGELOG.md"), changelog).unwrap();
        std::fs::write(at.join("project/changelog.md"), changelog).unwrap();
        std::fs::write(
            at.join("SUMMARY.md"),
            "- [Intro](intro.md)\n- [Release notes](releases/index.md)\n",
        )
        .unwrap();
        std::fs::write(at.join("releases/index.md"), "# Release notes\n").unwrap();
        coderepo::git(repo, &["add", "-A"]).unwrap();
        coderepo::git(repo, &["commit", "-q", "-m", "files"]).unwrap();
    }

    /// v0.2.0 shipped and tagged with the book at [`OLD_BOOK`]; then main moved the book to
    /// `docs/guide` and the board's config followed, each config its own board commit, so the
    /// history holds both (MNT-002).
    fn moved_book_board(tag: &str) -> (Store, PathBuf, PathBuf) {
        let (store, dir, repo) = board_and_repo(tag);
        assert_own(&store, &dir, &repo);
        board_history(&dir);
        book_files(&repo, OLD_BOOK);
        super::add(&store, "shop", "v0.2.0", "", "Gates").unwrap();
        plan_done(&store, "v0.2.0");
        configure(&store, &format!("{BOARD_SHAPE}{}", book_prepare(OLD_BOOK)));
        crate::git::commit(&dir, "Ada", "ada@example.com", "prepare at the old book");
        for to in ["candidate", "main", "production"] {
            super::promote(&store, "shop", "v0.2.0", Some(to), "Ada", "", Some(&repo)).unwrap();
        }
        assert!(coderepo::tag_exists(&repo, "v0.2.0"));
        coderepo::git(&repo, &["mv", OLD_BOOK, "docs/guide"]).unwrap();
        coderepo::git(&repo, &["commit", "-q", "-m", "the book moves"]).unwrap();
        configure(
            &store,
            &format!("{PREPARING_SHAPE}{}", book_prepare("docs/guide")),
        );
        crate::git::commit(&dir, "Ada", "ada@example.com", "prepare at docs/guide");
        (store, dir, repo)
    }

    /// What `prepare` would write for `version` now, at its branch tip.
    fn prepare_for(store: &Store, repo: &Path, version: &str) -> super::PrepWork {
        let project = store.load_meta("shop").unwrap();
        let releases = super::load(store, "shop").unwrap();
        let index = releases.iter().position(|r| r.version == version).unwrap();
        let branch = format!("release/{version}");
        let tip = coderepo::rev_parse(repo, &branch).unwrap();
        super::work_prepare(
            store, "shop", &project, &releases, index, repo, &tip, &branch, "test",
        )
        .unwrap()
    }

    /// The paths `prepare` would use for `version` at `rev` (a release added if it is not yet).
    fn paths_at(store: &Store, repo: &Path, version: &str, rev: &str) -> super::PreparePaths {
        if !super::load(store, "shop")
            .unwrap()
            .iter()
            .any(|r| r.version == version)
        {
            super::add(store, "shop", version, "", "").unwrap();
        }
        let project = store.load_meta("shop").unwrap();
        let release = super::load(store, "shop")
            .unwrap()
            .into_iter()
            .find(|r| r.version == version)
            .unwrap();
        let ph = crate::releaseprep::Placeholders::new(version, "", &super::today_ymd()).unwrap();
        let tip = coderepo::rev_parse(repo, rev).unwrap();
        super::prepare_paths(store, "shop", &project, &release, &ph, repo, &tip, rev).unwrap()
    }

    /// MNT-002 R-3: a patch of a release tagged before the book moved is prepared where its branch
    /// has the book (notes, changelog copy, both listings), nothing is written at today's paths,
    /// and the plan names each earlier path it used.
    #[test]
    fn a_patch_of_an_older_release_prepares_at_the_paths_its_branch_has() {
        let (store, dir, repo) = moved_book_board("mnt002-patch");
        super::add_patch(
            &store,
            "shop",
            "v0.2.1",
            "",
            "",
            "v0.2.0",
            "Ada",
            Some(&repo),
            "",
        )
        .unwrap();
        let tip = coderepo::rev_parse(&repo, "release/v0.2.1").unwrap();
        let at = |p: &str| coderepo::read_blob(&repo, &tip, p).unwrap().map(|(_, t)| t);
        let notes = at(format!("{OLD_BOOK}/releases/v0.2.1.md").as_str())
            .expect("the notes where the book is");
        assert!(notes.starts_with("# v0.2.1"), "{notes}");
        let copy = at(format!("{OLD_BOOK}/project/changelog.md").as_str()).unwrap();
        assert!(copy.contains("## [0.2.1]"), "{copy}");
        assert_eq!(Some(copy), at("CHANGELOG.md"));
        let summary = at(format!("{OLD_BOOK}/SUMMARY.md").as_str()).unwrap();
        assert!(
            summary.contains("  - [0.2.1](releases/v0.2.1.md)"),
            "{summary}"
        );
        let index = at(format!("{OLD_BOOK}/releases/index.md").as_str()).unwrap();
        assert!(index.contains("- [v0.2.1](v0.2.1.md)"), "{index}");
        for stray in [
            "docs/guide/releases/v0.2.1.md",
            "docs/guide/project/changelog.md",
            "docs/guide/SUMMARY.md",
            "docs/guide/releases/index.md",
        ] {
            assert!(at(stray).is_none(), "{stray} was written on the old branch");
        }
        // The plan names the earlier paths.
        let does = prepare_for(&store, &repo, "v0.2.1").does;
        for said in [
            format!("`changelog_copies` at `{OLD_BOOK}/project/changelog.md`: the branch has the book at that path").as_str(),
            format!("`notes` at `{OLD_BOOK}/releases/v0.2.1.md`: the branch has the book at that path").as_str(),
            format!("`notes_listings` at `{OLD_BOOK}/SUMMARY.md`: the branch has the book at that path").as_str(),
            format!("`notes_listings` at `{OLD_BOOK}/releases/index.md`: the branch has the book at that path").as_str(),
        ] {
            assert!(does.contains(said), "{does}");
        }
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&repo);
    }

    /// MNT-002 R-3: a patch whose notes are drafted at an earlier configured path links its
    /// parent's notes from that same template, beside them, when the parent has no notes path
    /// recorded; never today's template, which the old branch does not have.
    #[test]
    fn a_patch_links_its_parent_notes_from_the_template_its_own_notes_came_from() {
        let (store, dir, repo) = moved_book_board("mnt002-parent-link");
        // A parent shipped before DEF-036 recorded where its notes were written.
        let mut rs = super::load(&store, "shop").unwrap();
        rs.iter_mut()
            .find(|r| r.version == "v0.2.0")
            .unwrap()
            .notes_path
            .clear();
        super::save(&store, "shop", &rs).unwrap();
        super::add_patch(
            &store,
            "shop",
            "v0.2.1",
            "",
            "",
            "v0.2.0",
            "Ada",
            Some(&repo),
            "",
        )
        .unwrap();
        let tip = coderepo::rev_parse(&repo, "release/v0.2.1").unwrap();
        let notes = coderepo::read_blob(&repo, &tip, &format!("{OLD_BOOK}/releases/v0.2.1.md"))
            .unwrap()
            .map(|(_, t)| t)
            .expect("the notes where the book is");
        assert!(notes.contains("[v0.2.0](v0.2.0.md)"), "{notes}");
        assert!(!notes.contains("guide"), "{notes}");
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&repo);
    }

    /// MNT-002 R-3: a pre-move patch's untouched draft, its parent link made from the earlier
    /// template its notes came from, is recognised as kanbanr's draft and drafted again when it
    /// no longer names what ships; never left as if written by hand.
    #[test]
    fn a_pre_move_patch_draft_is_redrafted_when_stale() {
        let (store, dir, repo) = moved_book_board("mnt002-redraft");
        // A parent shipped before DEF-036 recorded where its notes were written.
        let mut rs = super::load(&store, "shop").unwrap();
        rs.iter_mut()
            .find(|r| r.version == "v0.2.0")
            .unwrap()
            .notes_path
            .clear();
        super::save(&store, "shop", &rs).unwrap();
        super::add_patch(
            &store,
            "shop",
            "v0.2.1",
            "",
            "",
            "v0.2.0",
            "Ada",
            Some(&repo),
            "",
        )
        .unwrap();
        let path = format!("{OLD_BOOK}/releases/v0.2.1.md");
        let read = || {
            let tip = coderepo::rev_parse(&repo, "release/v0.2.1").unwrap();
            coderepo::read_blob(&repo, &tip, &path)
                .unwrap()
                .map(|(_, t)| t)
                .expect("the notes where the book is")
        };
        let draft = read();
        assert!(draft.contains("[v0.2.0](v0.2.0.md)"), "{draft}");
        // A finished item now ships in the patch: the draft is stale.
        let code = plan_done(&store, "v0.2.1");
        let redrafted = super::redraft_notes(&store, "shop", "v0.2.1", &repo, &code).unwrap();
        assert_eq!(redrafted.as_deref(), Some(path.as_str()));
        let text = read();
        assert!(text.contains(&format!("### {code} — ")), "{text}");
        assert!(text.contains("[v0.2.0](v0.2.0.md)"), "{text}");
        assert!(!text.contains("guide"), "{text}");
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&repo);
    }

    /// MNT-002 R-3: a listing whose file the branch has only at an earlier configured path is
    /// listed there, keeping today's texts, and said so; one that is nowhere stays at today's path.
    #[test]
    fn a_listing_missing_on_the_branch_falls_back_to_an_earlier_configured_path() {
        let (store, dir, repo) = moved_book_board("mnt002-listing");
        std::fs::create_dir_all(repo.join(OLD_BOOK)).unwrap();
        coderepo::git(
            &repo,
            &[
                "mv",
                "docs/guide/SUMMARY.md",
                format!("{OLD_BOOK}/SUMMARY.md").as_str(),
            ],
        )
        .unwrap();
        coderepo::git(&repo, &["commit", "-q", "-m", "summary left behind"]).unwrap();
        let p = paths_at(&store, &repo, "v0.3.0", "main");
        assert_eq!(
            p.listings[0].path,
            format!("{OLD_BOOK}/SUMMARY.md").as_str()
        );
        assert_eq!(p.listings[0].after, "- [Release notes](releases/index.md)");
        assert_eq!(p.listings[0].entry, "  - [{number}](releases/{version}.md)");
        assert_eq!(p.listings[1].path, "docs/guide/releases/index.md");
        assert_eq!(p.changelog_copies, ["docs/guide/project/changelog.md"]);
        assert_eq!(p.notes.as_deref(), Some("docs/guide/releases/v0.3.0.md"));
        assert_eq!(
            p.said,
            [format!(
                "`notes_listings` at `{OLD_BOOK}/SUMMARY.md`: the branch has the book at that path"
            )
            .as_str()]
        );
        // Nowhere on the branch: today's path, which prepare then refuses by name, as before.
        coderepo::git(
            &repo,
            &["rm", "-q", format!("{OLD_BOOK}/SUMMARY.md").as_str()],
        )
        .unwrap();
        coderepo::git(&repo, &["commit", "-q", "-m", "summary gone"]).unwrap();
        let p = paths_at(&store, &repo, "v0.3.0", "main");
        assert_eq!(p.listings[0].path, "docs/guide/SUMMARY.md");
        assert!(p.said.is_empty(), "{:?}", p.said);
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&repo);
    }

    /// MNT-002 R-3: on a branch that has today's paths nothing falls back and nothing is said; a
    /// recorded notes path wins outright; on an old branch a changelog section written through
    /// `release notes` lands in the copy the branch has, not beside it.
    #[test]
    fn prepare_paths_fall_back_only_when_todays_path_is_absent_on_the_branch() {
        let (store, dir, repo) = moved_book_board("mnt002-current");
        let p = paths_at(&store, &repo, "v0.3.0", "main");
        assert_eq!(p.changelog_copies, ["docs/guide/project/changelog.md"]);
        assert_eq!(p.notes.as_deref(), Some("docs/guide/releases/v0.3.0.md"));
        let listed: Vec<&str> = p.listings.iter().map(|l| l.path.as_str()).collect();
        assert_eq!(
            listed,
            ["docs/guide/SUMMARY.md", "docs/guide/releases/index.md"]
        );
        assert!(p.said.is_empty(), "{:?}", p.said);
        // A recorded notes path wins (DEF-036).
        let mut rs = super::load(&store, "shop").unwrap();
        rs.iter_mut()
            .find(|r| r.version == "v0.3.0")
            .unwrap()
            .notes_path = "docs/elsewhere/v0.3.0.md".into();
        super::save(&store, "shop", &rs).unwrap();
        let p = paths_at(&store, &repo, "v0.3.0", "main");
        assert_eq!(p.notes.as_deref(), Some("docs/elsewhere/v0.3.0.md"));
        assert!(p.said.is_empty(), "{:?}", p.said);

        // An old branch: the changelog copy written by `release notes` is the one it has.
        super::add_patch(
            &store,
            "shop",
            "v0.2.1",
            "",
            "",
            "v0.2.0",
            "Ada",
            Some(&repo),
            "",
        )
        .unwrap();
        super::set_release_notes(
            &store,
            "shop",
            "v0.2.1",
            Some(&repo),
            Some("# v0.2.1\n\nA fix.\n"),
            Some("### Fixed\n\n- A fix written by hand.\n"),
            "Ada",
        )
        .unwrap();
        let tip = coderepo::rev_parse(&repo, "release/v0.2.1").unwrap();
        let at = |p: &str| coderepo::read_blob(&repo, &tip, p).unwrap().map(|(_, t)| t);
        let copy = at(format!("{OLD_BOOK}/project/changelog.md").as_str()).unwrap();
        assert!(copy.contains("- A fix written by hand."), "{copy}");
        assert_eq!(Some(copy), at("CHANGELOG.md"));
        assert_eq!(
            at(format!("{OLD_BOOK}/releases/v0.2.1.md").as_str()).as_deref(),
            Some("# v0.2.1\n\nA fix.\n")
        );
        assert!(at("docs/guide/project/changelog.md").is_none());
        assert!(at("docs/guide/SUMMARY.md").is_none());
        let summary = at(format!("{OLD_BOOK}/SUMMARY.md").as_str()).unwrap();
        assert_eq!(
            summary.matches("releases/v0.2.1.md").count(),
            1,
            "{summary}"
        );
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&repo);
    }

    /// DEF-088 R-2: a changelog with the version's section three times is repaired by one
    /// `release notes --changelog` write, which says how many copies it removed.
    #[test]
    fn a_changelog_write_repairs_a_tripled_section_and_says_so() {
        let (store, dir, repo) = notes_fixture("notes-tripled");
        let copy = "## [0.2.0] - 2026-11-16\n\n### Added\n\n- Gates.\n\n";
        let tripled = format!(
            "# Changelog\n\n## [Unreleased]\n\n{copy}{copy}{copy}## [0.1.0] - 2026-01-01\n\n- old\n\n\
             [Unreleased]: https://example.com/r/compare/v0.2.0...HEAD\n"
        );
        let files: Vec<(String, String)> = ["CHANGELOG.md", "docs/changelog.md"]
            .iter()
            .map(|p| (p.to_string(), tripled.clone()))
            .collect();
        coderepo::commit_files(&repo, "release/v0.2.0", &files, "three copies").unwrap();
        let saved = super::set_release_notes(
            &store,
            "shop",
            "v0.2.0",
            Some(&repo),
            None,
            Some("## [0.2.0] - 2026-11-16\n\n### Fixed\n- y\n"),
            "Ada",
        )
        .unwrap();
        assert_eq!(saved.changelog_copies_removed, 2);
        assert_eq!(
            coderepo::rev_parse(&repo, "release/v0.2.0").unwrap(),
            saved.sha
        );
        for c in ["CHANGELOG.md", "docs/changelog.md"] {
            let text = coderepo::read_blob(&repo, &saved.sha, c)
                .unwrap()
                .unwrap()
                .1;
            let headings = text.lines().filter(|l| l.starts_with("## [0.2.0]")).count();
            assert_eq!(headings, 1, "{c}: {text}");
            assert!(text.contains("### Fixed\n- y\n"), "{c}: {text}");
            assert!(
                text.contains("## [0.1.0] - 2026-01-01\n\n- old\n\n[Unreleased]:"),
                "{c}: {text}"
            );
        }
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&repo);
    }

    /// FEAT-216 R-2: edited notes are one commit onto release/<V>, nothing checked out; the same
    /// text is no commit; a listing added to the config later is applied; a shipped release is
    /// refused.
    #[test]
    fn set_release_notes_commits_onto_the_release_branch() {
        let (store, dir, repo) = notes_fixture("notes-set");
        let main_before = coderepo::rev_parse(&repo, "main").unwrap();
        let tip = coderepo::rev_parse(&repo, "release/v0.2.0").unwrap();
        let text = "# v0.2.0 — Gates\n\nRewritten by hand.\n";
        let saved = super::set_release_notes(
            &store,
            "shop",
            "v0.2.0",
            Some(&repo),
            Some(text),
            None,
            "Ada",
        )
        .unwrap();
        let (sha, notes) = (saved.sha, saved.notes);
        assert!(
            saved.main_moved.is_empty(),
            "main does not hold the release"
        );
        assert_eq!(coderepo::rev_parse(&repo, "release/v0.2.0").unwrap(), sha);
        assert_eq!(notes.at, sha[..7]);
        assert_eq!(notes.text, text);
        assert_eq!(
            coderepo::git(&repo, &["rev-list", "--count", &format!("{tip}..{sha}")]).unwrap(),
            "1",
            "one commit"
        );
        assert_eq!(
            coderepo::read_blob(&repo, &sha, "docs/releases/v0.2.0.md")
                .unwrap()
                .unwrap()
                .1,
            text
        );
        let message = coderepo::git(&repo, &["log", "-1", "--format=%B", &sha]).unwrap();
        assert!(message.starts_with("Release v0.2.0: notes\n"), "{message}");
        assert!(message.contains("Edited through kanbanr release notes by Ada."));
        assert!(message.contains("[no-ref] release notes, written by kanbanr"));
        assert!(message.contains("Kanbanr-Release: v0.2.0"));
        assert!(crate::scm::escape_reason(&message).is_some(), "{message}");
        assert_eq!(coderepo::current_branch(&repo).as_deref(), Some("main"));
        assert_eq!(coderepo::rev_parse(&repo, "main").unwrap(), main_before);
        assert!(coderepo::is_clean(&repo));

        // The same text: no commit.
        let again = super::set_release_notes(
            &store,
            "shop",
            "v0.2.0",
            Some(&repo),
            Some(text),
            None,
            "Ada",
        )
        .unwrap()
        .sha;
        assert_eq!(again, sha, "nothing to change");
        assert_eq!(coderepo::rev_parse(&repo, "release/v0.2.0").unwrap(), sha);

        // A listing added to the config later reaches the candidate on the next save.
        let mut c = store.load_meta("shop").unwrap().config.cadence;
        c.release_prepare
            .notes_listings
            .push(crate::releasegates::NotesListing {
                path: "docs/SUMMARY.md".into(),
                after: "- [Intro](intro.md)".into(),
                entry: "  - [Notes {number}](releases/{version}.md)".into(),
                ..Default::default()
            });
        store.set_cadence("shop", None, c).unwrap();
        let listed = super::set_release_notes(
            &store,
            "shop",
            "v0.2.0",
            Some(&repo),
            Some(text),
            None,
            "Ada",
        )
        .unwrap()
        .sha;
        assert_ne!(listed, sha);
        let summary = coderepo::read_blob(&repo, &listed, "docs/SUMMARY.md")
            .unwrap()
            .unwrap()
            .1;
        assert!(
            summary.contains("- [Intro](intro.md)\n  - [Notes 0.2.0](releases/v0.2.0.md)\n"),
            "{summary}"
        );
        assert_eq!(
            summary.matches("  - [0.2.0](releases/v0.2.0.md)").count(),
            1,
            "the first listing is not repeated: {summary}"
        );

        // Checked out in a worktree: refused, as the prepare commit is.
        let wt = repo.with_extension("wt");
        let _ = std::fs::remove_dir_all(&wt);
        coderepo::git(
            &repo,
            &[
                "worktree",
                "add",
                "-q",
                &wt.to_string_lossy(),
                "release/v0.2.0",
            ],
        )
        .unwrap();
        let busy = super::set_release_notes(
            &store,
            "shop",
            "v0.2.0",
            Some(&repo),
            Some("x\n"),
            None,
            "Ada",
        )
        .unwrap_err()
        .to_string();
        assert!(busy.contains("is checked out in"), "{busy}");
        coderepo::git(
            &repo,
            &["worktree", "remove", "--force", &wt.to_string_lossy()],
        )
        .unwrap();

        // Shipped: refused, and read as shipped.
        let mut rs = super::load(&store, "shop").unwrap();
        rs.iter_mut().find(|r| r.version == "v0.2.0").unwrap().state = super::ReleaseState::Shipped;
        super::save(&store, "shop", &rs).unwrap();
        let shipped = super::set_release_notes(
            &store,
            "shop",
            "v0.2.0",
            Some(&repo),
            Some("y\n"),
            None,
            "Ada",
        )
        .unwrap_err()
        .to_string();
        assert!(shipped.contains("has shipped"), "{shipped}");
        assert_eq!(
            coderepo::rev_parse(&repo, "release/v0.2.0").unwrap(),
            listed
        );
        let read = super::release_notes(&store, "shop", "v0.2.0", Some(&repo)).unwrap();
        assert!(!read.editable && read.why_not.contains("has shipped"));
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&repo);
    }

    /// FEAT-216 T6 (v0.3.0, 22 Oct 2026): notes saved once main holds the release move main with
    /// them, and say to push it again; with main past the release, nothing is saved.
    #[test]
    fn saving_notes_moves_main_that_holds_the_release() {
        let (store, dir, repo) = notes_fixture("notes-main");
        let tip = coderepo::rev_parse(&repo, "release/v0.2.0").unwrap();
        coderepo::fast_forward(&repo, "main", &tip).unwrap();
        let saved = super::set_release_notes(
            &store,
            "shop",
            "v0.2.0",
            Some(&repo),
            Some("# v0.2.0\n\nAfter main moved.\n"),
            None,
            "Ada",
        )
        .unwrap();
        assert_ne!(saved.sha, tip);
        assert_eq!(coderepo::rev_parse(&repo, "main").unwrap(), saved.sha);
        assert!(
            saved.main_moved.contains("main held v0.2.0")
                && saved.main_moved.contains("push main again"),
            "{}",
            saved.main_moved
        );
        assert!(
            coderepo::is_clean(&repo),
            "the checked-out main moved cleanly"
        );

        // Main past the release: refused, and neither branch moves.
        coderepo::git(&repo, &["commit", "-q", "--allow-empty", "-m", "on main"]).unwrap();
        let main_now = coderepo::rev_parse(&repo, "main").unwrap();
        let past = super::set_release_notes(
            &store,
            "shop",
            "v0.2.0",
            Some(&repo),
            Some("z\n"),
            None,
            "Ada",
        )
        .unwrap_err()
        .to_string();
        assert!(
            past.contains("past release/v0.2.0") && past.contains("nothing was saved"),
            "{past}"
        );
        assert_eq!(
            coderepo::rev_parse(&repo, "release/v0.2.0").unwrap(),
            saved.sha
        );
        assert_eq!(coderepo::rev_parse(&repo, "main").unwrap(), main_now);
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&repo);
    }

    /// DEF-031 R-8: saving notes moves main with them and leaves the release's stage alone.
    #[test]
    fn saving_notes_does_not_send_the_release_back() {
        let (store, dir, repo) = notes_fixture("notes-stays");
        let tip = coderepo::rev_parse(&repo, "release/v0.2.0").unwrap();
        coderepo::fast_forward(&repo, "main", &tip).unwrap();
        let mut all = super::load(&store, "shop").unwrap();
        let r = all.iter_mut().find(|r| r.version == "v0.2.0").unwrap();
        let at = super::Cadence::default().stages()[1].clone();
        r.stage = at.clone();
        super::save(&store, "shop", &all).unwrap();
        let before = super::load(&store, "shop").unwrap();
        super::set_release_notes(
            &store,
            "shop",
            "v0.2.0",
            Some(&repo),
            Some("# v0.2.0\n\nMore.\n"),
            None,
            "Ada",
        )
        .unwrap();
        assert_eq!(super::load(&store, "shop").unwrap(), before);
        let r = before.iter().find(|r| r.version == "v0.2.0").unwrap();
        assert_eq!(r.stage, at);
        assert!(r.stages.iter().all(|c| c.item.is_empty()));
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&repo);
    }

    /// The notes and both changelogs of v0.2.0 dated `ymd`, committed onto its release branch, as
    /// a candidate prepared on an earlier day has them.
    fn date_candidate(repo: &Path, ymd: &str) -> String {
        let tip = coderepo::rev_parse(repo, "release/v0.2.0").unwrap();
        let at = |path: &str| coderepo::read_blob(repo, &tip, path).unwrap().unwrap().1;
        let files: Vec<(String, String)> = vec![
            (
                "docs/releases/v0.2.0.md".to_string(),
                crate::releaseprep::redate_notes(&at("docs/releases/v0.2.0.md"), ymd).unwrap(),
            ),
            (
                "CHANGELOG.md".to_string(),
                crate::releaseprep::redate_changelog(&at("CHANGELOG.md"), "0.2.0", ymd).unwrap(),
            ),
            (
                "docs/changelog.md".to_string(),
                crate::releaseprep::redate_changelog(&at("docs/changelog.md"), "0.2.0", ymd)
                    .unwrap(),
            ),
        ];
        coderepo::commit_files(repo, "release/v0.2.0", &files, "an earlier day")
            .unwrap()
            .1
    }

    /// DEF-001 R-1: the stage that moves main dates the notes and the changelog today, in one
    /// commit onto the release branch, before main moves with it; the plan says so; the prepared
    /// check still holds afterwards.
    #[test]
    fn move_main_redates_the_release() {
        let (store, dir, repo) = notes_fixture("redate-move");
        let old = date_candidate(&repo, "2026-01-01");
        let plan = super::plan_promotion(
            &store,
            "shop",
            "v0.2.0",
            None,
            "",
            Some(&repo),
            super::Fetch::No,
        )
        .unwrap();
        let step = plan.steps.iter().find(|s| s.action.name() == "move_main");
        assert!(
            step.unwrap().does.starts_with("dates the release "),
            "{:?}",
            step
        );
        let done = super::promote(&store, "shop", "v0.2.0", None, "Ada", "", Some(&repo)).unwrap();
        let tip = coderepo::rev_parse(&repo, "release/v0.2.0").unwrap();
        assert_ne!(tip, old, "one commit dated the release");
        assert_eq!(
            coderepo::git(&repo, &["rev-list", "--count", &format!("{old}..{tip}")]).unwrap(),
            "1"
        );
        assert_eq!(coderepo::rev_parse(&repo, "main").unwrap(), tip);
        assert_eq!(done.main_moved.unwrap().1, tip);
        let today = super::today_ymd();
        let at = |path: &str| coderepo::read_blob(&repo, &tip, path).unwrap().unwrap().1;
        assert!(at("docs/releases/v0.2.0.md").contains(&format!("_Released {today}._")));
        for c in ["CHANGELOG.md", "docs/changelog.md"] {
            assert!(at(c).contains(&format!("## [0.2.0] - {today}")), "{c}");
        }
        let message = coderepo::git(&repo, &["log", "-1", "--format=%B", &tip]).unwrap();
        assert!(
            message.starts_with(&format!("Release v0.2.0: dated {today}\n")),
            "{message}"
        );
        assert!(message.contains("[no-ref]") && message.contains("Kanbanr-Release: v0.2.0"));
        assert!(crate::scm::escape_reason(&message).is_some(), "{message}");
        let project = store.load_meta("shop").unwrap();
        assert!(super::prepared_at(&repo, &tip, &project, "v0.2.0", "release/v0.2.0").0);
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&repo);
    }

    /// FTR-028 Decision 5: a delegated decision on a release's item that the person has not kept
    /// or undone shows as a warning on the promotion's plan, which still goes ahead; once
    /// reviewed, it is gone.
    #[test]
    fn a_promotion_plan_warns_of_delegated_decisions_not_reviewed() {
        let (store, dir, repo) = board_and_repo("delegated-warn");
        super::add(&store, "shop", "v0.2.0", "", "Gates").unwrap();
        let code = plan_done(&store, "v0.2.0");
        store
            .set_feature_definition(
                "shop",
                &code,
                Some(crate::models::FeatureDefinition {
                    statement: "Ship it".into(),
                    ..Default::default()
                }),
            )
            .unwrap();
        let plan = || {
            super::plan_promotion(
                &store,
                "shop",
                "v0.2.0",
                None,
                "",
                Some(&repo),
                super::Fetch::No,
            )
            .unwrap()
        };
        let before = plan();
        assert!(
            !before.warnings.iter().any(|w| w.contains("DLG-001")),
            "{:?}",
            before.warnings
        );
        store
            .signoff_feature_checked_as(
                "shop",
                &code,
                "design-review",
                "Claude",
                "",
                "",
                "delegated",
                "DLG-001",
                &[],
                None,
            )
            .unwrap();
        let warned = plan();
        let line = warned
            .warnings
            .iter()
            .find(|w| w.contains("DLG-001"))
            .unwrap_or_else(|| panic!("{:?}", warned.warnings));
        assert!(
            line.contains(&code) && line.contains("Review page"),
            "{line}"
        );
        assert_eq!(warned.ready, before.ready, "a warning never blocks");
        let decision = crate::decisions::to_review(
            &store.load("shop").unwrap(),
            &crate::decisions::load(&store, "shop").unwrap(),
        )[0]
        .decision
        .clone();
        crate::decisions::review(
            &store,
            "shop",
            &decision,
            true,
            "",
            crate::decisions::Stamp {
                by: "Ada".into(),
                at: crate::now_rfc3339(),
                origin: "monitor".into(),
                ..Default::default()
            },
        )
        .unwrap();
        assert!(!plan().warnings.iter().any(|w| w.contains("DLG-001")));
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&repo);
    }

    /// DEF-001 R-2: the cut's plan warns of a stale date, naming it and today and the command,
    /// without refusing; `redate` commits today's date, moves main with it and says to push
    /// again; with nothing stale it commits nothing; once shipped it refuses.
    #[test]
    fn cut_plan_warns_of_a_stale_date() {
        let (store, dir, repo) = notes_fixture("redate-warn");
        super::promote(&store, "shop", "v0.2.0", None, "Ada", "", Some(&repo)).unwrap();
        let today = super::today_ymd();
        let plan = |to: Option<&str>| {
            super::plan_promotion(
                &store,
                "shop",
                "v0.2.0",
                to,
                "",
                Some(&repo),
                super::Fetch::No,
            )
            .unwrap()
        };
        // The cut also says whether katalogr's views will be saved (FTR-016); this test is about dates.
        let about_dates = |p: &super::ReleasePlan| -> Vec<String> {
            p.warnings
                .iter()
                .filter(|w| !w.contains("katalogr") && !w.contains("query block"))
                .cloned()
                .collect()
        };
        assert!(about_dates(&plan(None)).is_empty(), "dated today");
        let old = date_candidate(&repo, "2026-01-01");
        // Main held the release; it follows the stale commit, as it would have in time.
        coderepo::fast_forward(&repo, "main", &old).unwrap();
        let cut = plan(None);
        assert!(
            cut.cut && about_dates(&cut).len() == 1,
            "{:?}",
            cut.warnings
        );
        let said = &about_dates(&cut)[0];
        assert!(
            said.contains("2026-01-01")
                && said.contains(&today)
                && said.contains("kanbanr release redate v0.2.0"),
            "{said}"
        );

        let saved = super::redate_release(&store, "shop", "v0.2.0", Some(&repo), "Ada").unwrap();
        assert_ne!(saved.sha, old);
        assert_eq!(
            coderepo::rev_parse(&repo, "release/v0.2.0").unwrap(),
            saved.sha
        );
        assert_eq!(coderepo::rev_parse(&repo, "main").unwrap(), saved.sha);
        assert!(
            saved.main_moved.contains("push main again"),
            "{}",
            saved.main_moved
        );
        assert!(saved.notes.text.contains(&format!("_Released {today}._")));
        assert!(about_dates(&plan(None)).is_empty(), "no longer stale");
        let again = super::redate_release(&store, "shop", "v0.2.0", Some(&repo), "Ada").unwrap();
        assert_eq!(again.sha, saved.sha, "nothing to date");

        let mut rs = super::load(&store, "shop").unwrap();
        rs.iter_mut().find(|r| r.version == "v0.2.0").unwrap().state = super::ReleaseState::Shipped;
        super::save(&store, "shop", &rs).unwrap();
        let shipped = super::redate_release(&store, "shop", "v0.2.0", Some(&repo), "Ada")
            .unwrap_err()
            .to_string();
        assert!(shipped.contains("has shipped"), "{shipped}");
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&repo);
    }
    // ---- FTR-026: release stages that follow the tag ----

    /// Candidate branches, main moves, `tag` tags; `staging` after it only confirms.
    pub(crate) const STAGED: &str = "release_stages: [candidate, main, tag, staging]\n\
         release_gates:\n  candidate: { on_enter: [branch] }\n  \
         main: { on_enter: [move_main] }\n  tag: { on_enter: [tag] }\n";

    /// The recommended shape: the tag stage is the last (DEF-049).
    pub(crate) const TAG_LAST: &str = "release_stages: [candidate, main, tag]\n\
         release_gates:\n  candidate: { on_enter: [branch] }\n  \
         main: { on_enter: [move_main] }\n  tag: { on_enter: [tag] }\n";

    pub(crate) fn staged(name: &str, yaml: &str) -> (Store, PathBuf, PathBuf) {
        let (store, dir, repo) = board_and_repo(name);
        configure(&store, yaml);
        let mut c = store.load_meta("shop").unwrap().config.cadence;
        c.commit_gates = vec!["ci".into()];
        store.set_cadence("shop", None, c).unwrap();
        (store, dir, repo)
    }

    pub(crate) fn go(store: &Store, repo: &Path, to: &str) -> super::Promoted {
        super::promote(store, "shop", "v1", Some(to), "Ada", "", Some(repo)).unwrap()
    }

    pub(crate) fn v1(store: &Store) -> super::Release {
        super::load(store, "shop")
            .unwrap()
            .into_iter()
            .find(|r| r.version == "v1")
            .unwrap()
    }

    pub(crate) fn tagged(name: &str, yaml: &str) -> (Store, PathBuf, PathBuf, String) {
        let (store, dir, repo) = staged(name, yaml);
        go(&store, &repo, "candidate");
        go(&store, &repo, "main");
        go(&store, &repo, "tag");
        let sha = v1(&store).tag_commit;
        (store, dir, repo, sha)
    }

    pub(crate) fn now_result(store: &Store, commit: &str, passed: bool) {
        record_gate(store, "ci", commit, passed, &crate::now_rfc3339());
    }

    fn plan_to(store: &Store, repo: &Path, to: &str) -> super::ReleasePlan {
        super::plan_promotion(
            store,
            "shop",
            "v1",
            Some(to),
            "",
            Some(repo),
            super::Fetch::No,
        )
        .unwrap()
    }

    pub(crate) fn clean(dir: &Path, repo: &Path) {
        let _ = std::fs::remove_dir_all(dir);
        let _ = std::fs::remove_dir_all(repo);
    }

    // ---- FTR-033: the gates the engineering baseline requires at a stage ----

    /// A gate a baseline entry promised at a stage refuses the stage, naming the gate and the
    /// entry, until a passed result is recorded for the release tip.
    #[test]
    fn a_stage_gate_from_the_baseline_refuses_the_stage_until_it_has_passed() {
        let (store, dir, repo) = staged("ftr033-stage-gate", THREE);
        go(&store, &repo, "candidate");
        let mut c = store.load_meta("shop").unwrap().config.cadence;
        c.add_stage_gate("main", "sast", "B-007").unwrap();
        store.set_cadence("shop", None, c).unwrap();
        let tip = coderepo::rev_parse(&repo, "release/v1").unwrap();
        let sast = |plan: &super::ReleasePlan| {
            plan.conditions
                .iter()
                .find(|c| c.stage == "main" && c.detail.contains("sast"))
                .cloned()
                .expect("main judges the sast gate")
        };
        let plan = plan_to(&store, &repo, "main");
        let c = sast(&plan);
        assert!(!c.holds);
        assert!(
            c.fix.starts_with(
                "stage main requires a passed `sast` result for the release tip (B-007)"
            ),
            "{}",
            c.fix
        );
        assert!(
            plan.missing.iter().any(|m| m.contains("(B-007)")),
            "{:?}",
            plan.missing
        );
        assert!(!plan.ready);
        record_gate(&store, "sast", &tip, true, "2026-11-04T10:00:00Z");
        let plan = plan_to(&store, &repo, "main");
        assert!(sast(&plan).holds, "{:?}", sast(&plan));
        assert!(!plan.missing.iter().any(|m| m.contains("(B-007)")));
        clean(&dir, &repo);
    }

    // ---- DEF-049: a release is shipped only once its tag workflow has passed ----

    /// The plan for the release as it waits, asked for no stage.
    fn awaiting_plan(store: &Store, repo: &Path) -> super::ReleasePlan {
        super::plan_promotion(store, "shop", "v1", None, "", Some(repo), super::Fetch::No).unwrap()
    }

    /// Record a result of gate `name` for `commit` as the route does, then settle: what shipped.
    fn record_and_settle(
        store: &Store,
        repo: &Path,
        name: &str,
        commit: &str,
        passed: bool,
        at: &str,
    ) -> Option<super::Cut> {
        let r = crate::gates::GateResult {
            name: name.into(),
            commit: commit.into(),
            passed,
            by: "Grace".into(),
            at: at.into(),
            source: "person".into(),
            origin: "monitor".into(),
            ..Default::default()
        };
        crate::gates::record(store, "shop", &r).unwrap();
        super::settle_tagged(store, "shop", &r, "Grace", "monitor", Some(repo)).unwrap()
    }

    /// DEF-049 R-1: the cut of a last tag stage that a gate judges tags and holds the release:
    /// nothing ships, the items stay, and the item reads as tagged.
    #[test]
    fn a_cut_release_reads_as_tagged_until_its_tag_workflow_passes() {
        let (store, dir, repo) = staged("def049-cut", TAG_LAST);
        go(&store, &repo, "candidate");
        go(&store, &repo, "main");
        let before = store.load("shop").unwrap().features.clone();
        let cut = go(&store, &repo, "tag");
        assert_eq!(cut.tagged, "v1");
        assert!(cut.notes.is_none() && cut.preview.is_empty());
        let r = v1(&store);
        assert_eq!(r.state, super::ReleaseState::Planned);
        assert!(r.waits_on_tag() && !r.tagged_at.is_empty());
        assert_eq!(r.tag_commit, coderepo::rev_parse(&repo, "v1").unwrap());
        assert_eq!((r.stage.as_str(), r.shipped_at.as_str()), ("tag", ""));
        assert!(r.shipped.is_empty() && r.notes_doc.is_empty());
        let project = store.load("shop").unwrap();
        let held = |fs: &[crate::FeatureItem]| {
            fs.iter()
                .map(|f| (f.code.clone(), f.status.clone(), f.release.clone()))
                .collect::<Vec<_>>()
        };
        assert_eq!(held(&before), held(&project.features));
        let item = project
            .features
            .iter()
            .find(|f| f.release.as_deref() == Some("v1"))
            .unwrap();
        let label = super::release_line(&project, &super::load(&store, "shop").unwrap(), item);
        assert_eq!(label.as_deref(), Some("Tagged in v1, not released yet"));
        // The tag workflow passes: recording its result ships the release, as the person who
        // confirmed it.
        let now = crate::now_rfc3339();
        let shipped = record_and_settle(&store, &repo, "ci", &r.tag_commit, true, &now).unwrap();
        let r = v1(&store);
        assert_eq!(r.state, super::ReleaseState::Shipped);
        assert_eq!(
            (r.shipped_by.as_str(), r.shipped_origin.as_str()),
            ("Grace", "monitor")
        );
        assert!(!r.shipped.is_empty() && !r.notes_doc.is_empty() && !shipped.notes.is_empty());
        let project = store.load("shop").unwrap();
        let item = project
            .features
            .iter()
            .find(|f| r.shipped.contains(&f.code))
            .unwrap();
        assert!(
            project.config.counts_as_done(&item.status),
            "{}",
            item.status
        );
        clean(&dir, &repo);
    }

    /// DEF-049 R-1: the rule names the last tag stage with a judging gate; the cut's plan tags and
    /// does not ship, while a project with no commit gate ships at the tag as before.
    #[test]
    fn a_tag_stage_that_is_last_waits_only_when_a_gate_judges_the_tag() {
        let waits = |store: &Store| store.load_meta("shop").unwrap().config.cadence.tag_waits();
        let (store, dir, repo) = staged("def049-rule-last", TAG_LAST);
        assert!(waits(&store));
        go(&store, &repo, "candidate");
        go(&store, &repo, "main");
        let plan = plan_to(&store, &repo, "tag");
        assert!(plan.cut && !plan.ships && !plan.awaiting, "{plan:#?}");
        assert!(plan.after.contains("tag workflow"), "{}", plan.after);
        clean(&dir, &repo);
        let (store, dir, repo) = staged("def049-rule-after", STAGED);
        assert!(!waits(&store), "a stage follows the tag");
        clean(&dir, &repo);
        let (store, dir, repo) = board_and_repo("def049-rule-nogate");
        configure(&store, TAG_LAST);
        assert!(!waits(&store), "no commit gate names the tag");
        let plan = plan_to(&store, &repo, "tag");
        assert!(plan.cut && plan.ships, "ships at the tag as before");
        clean(&dir, &repo);
    }

    /// DEF-049 R-1: a pass from before the tag, for another commit or of another gate does not
    /// ship the release; the right one does.
    #[test]
    fn a_passed_result_from_before_the_tag_or_for_another_commit_does_not_ship() {
        let (store, dir, repo, sha) = tagged("def049-stale", TAG_LAST);
        let other = "9f078bd0c1e2aaaaaaaaaaaaaaaaaaaaaaaaaaaa";
        let now = crate::now_rfc3339();
        for (name, commit, at) in [
            ("ci", sha.as_str(), "2020-01-01T00:00:00Z"),
            ("ci", other, now.as_str()),
            ("lint", sha.as_str(), now.as_str()),
        ] {
            assert!(record_and_settle(&store, &repo, name, commit, true, at).is_none());
            assert!(v1(&store).waits_on_tag(), "{name} {commit} {at}");
        }
        assert!(!awaiting_plan(&store, &repo).ready);
        assert!(record_and_settle(&store, &repo, "ci", &sha, true, &now).is_some());
        assert_eq!(v1(&store).state, super::ReleaseState::Shipped);
        clean(&dir, &repo);
    }

    /// DEF-049 R-1: the waiting release has a plan of its own; it is ready on a passed result and
    /// `promote` then ships it.
    #[test]
    fn the_awaiting_plan_ships_by_promote_when_the_result_is_passed() {
        let (store, dir, repo, sha) = tagged("def049-await", TAG_LAST);
        let plan = awaiting_plan(&store, &repo);
        assert!(
            plan.awaiting && !plan.confirm && plan.ships && !plan.cut,
            "{plan:#?}"
        );
        assert!(plan.steps.is_empty() && !plan.ready);
        assert_eq!(plan.button, "Waiting for the tag workflow");
        assert_eq!(plan.tag.as_ref().map(|t| t.state.as_str()), Some("none"));
        let refused = super::promote(&store, "shop", "v1", None, "Ada", "", Some(&repo))
            .unwrap_err()
            .to_string();
        assert!(refused.contains("tag_passed"), "{refused}");
        now_result(&store, &sha, true);
        let plan = awaiting_plan(&store, &repo);
        assert!(plan.ready, "{plan:#?}");
        assert_eq!(plan.button, "Ship v1");
        let done = super::promote(&store, "shop", "v1", None, "Ada", "", Some(&repo)).unwrap();
        assert_eq!(done.release.state, super::ReleaseState::Shipped);
        assert_eq!(done.release.stage, "tag");
        assert_eq!(done.release.shipped_by, "Ada");
        // One click, nothing typed: the reason is filled from the passed result.
        let reason = &done.release.stages.last().unwrap().reason;
        assert!(
            reason.starts_with("tag workflow passed: ci on "),
            "{reason}"
        );
        assert!(done.notes.is_some() && !done.release.notes_doc.is_empty());
        assert!(!done.release.shipped.is_empty());
        clean(&dir, &repo);
    }

    /// DEF-049 R-2: a failed result keeps the release tagged and names the patch release; a later
    /// pass for the same commit (a re-run) lets it ship.
    #[test]
    fn a_failed_tag_workflow_keeps_the_release_tagged_and_names_a_patch() {
        let (store, dir, repo, sha) = tagged("def049-failed", TAG_LAST);
        let now = crate::now_rfc3339();
        assert!(record_and_settle(&store, &repo, "ci", &sha, false, &now).is_none());
        let plan = awaiting_plan(&store, &repo);
        assert!(!plan.ready && plan.awaiting, "{plan:#?}");
        assert_eq!(plan.tag.as_ref().map(|t| t.state.as_str()), Some("failed"));
        assert!(
            plan.missing
                .iter()
                .any(|m| m.contains("start a patch release")),
            "{:?}",
            plan.missing
        );
        assert!(super::promote(&store, "shop", "v1", None, "Ada", "", Some(&repo)).is_err());
        assert!(v1(&store).waits_on_tag());
        // The re-run passes on the same commit: the newest result stands, and it ships.
        std::thread::sleep(std::time::Duration::from_millis(1100));
        let now = crate::now_rfc3339();
        assert!(record_and_settle(&store, &repo, "ci", &sha, true, &now).is_some());
        assert_eq!(v1(&store).state, super::ReleaseState::Shipped);
        clean(&dir, &repo);
        // And the way on from a failure is the patch release.
        let (store, dir, repo, sha) = tagged("def049-failed-patch", TAG_LAST);
        now_result(&store, &sha, false);
        let made = super::patch_from_failed_tag(
            &store,
            "shop",
            "v1",
            "v1.0.1",
            "Ada",
            "",
            "red on the tag",
            Some(&repo),
            "",
        )
        .unwrap();
        assert_eq!(made.release.parent, "v1");
        assert_eq!(v1(&store).superseded_by, "v1.0.1");
        clean(&dir, &repo);
    }

    /// FTR-039 R-4: a requirement whose only open test is a judgement (manual) test is asked at
    /// the cut, among the requirements accepted untested; once its judgement is green it is not.
    /// This was already true at main (981eec4): the test pins it, so it was not seen red first.
    #[test]
    fn an_open_judgement_test_is_asked_at_the_cut() {
        let (store, dir, repo) = board_and_repo("ftr039-judgement-cut");
        let code = store
            .add_feature("shop", "Notes", "", "M", None)
            .unwrap()
            .code;
        let judgement = "manual: the person judges whether the notes read clearly";
        store
            .set_feature_definition(
                "shop",
                &code,
                Some(crate::models::FeatureDefinition {
                    statement: "Write notes".into(),
                    requirements: vec![crate::models::Requirement {
                        text: "THE SYSTEM SHALL write release notes".into(),
                        tests: vec![crate::models::TestRef {
                            name: judgement.into(),
                            kind: "manual".into(),
                            ..Default::default()
                        }],
                        ..Default::default()
                    }],
                    ..Default::default()
                }),
            )
            .unwrap();
        // A manual check opens once the code it checks exists (at Scheduled).
        store
            .move_feature_approved("shop", &code, "Scheduled", None)
            .unwrap();
        let asked = |store: &Store| {
            let project = store.load("shop").unwrap();
            let cut = project.config.cadence.cut_index();
            super::untested(&project, std::slice::from_ref(&code), cut)
        };
        let u = asked(&store);
        assert_eq!(u.len(), 1, "{u:?}");
        assert_eq!(u[0].code, code);
        assert_eq!(u[0].requirement, "R-1");
        assert_eq!(u[0].tests, [judgement.to_string()]);
        store
            .set_test_state(
                "shop",
                &code,
                "R-1",
                judgement,
                crate::models::TestState::Green,
                None,
            )
            .unwrap();
        assert!(asked(&store).is_empty());
        clean(&dir, &repo);
    }

    // ---- DEF-043: tests checked later, and the cut's acceptance ----

    /// A finished item planned into v1 with R-1 proven and R-2's one test planned, checked `at`.
    fn later_item(store: &Store, at: &str) -> String {
        let code = store.add_feature("shop", "CI", "", "M", None).unwrap().code;
        let test = |name: &str, state: crate::models::TestState, at: &str| crate::models::TestRef {
            name: name.into(),
            state,
            at: at.into(),
            ..Default::default()
        };
        store
            .set_feature_definition(
                "shop",
                &code,
                Some(crate::models::FeatureDefinition {
                    statement: "Run CI".into(),
                    requirements: vec![
                        crate::models::Requirement {
                            text: "THE SYSTEM SHALL build".into(),
                            tests: vec![test("ci::builds", crate::models::TestState::Green, "")],
                            ..Default::default()
                        },
                        crate::models::Requirement {
                            text: "WHEN main is pushed, THE SYSTEM SHALL run CI".into(),
                            tests: vec![test("ci::runs", crate::models::TestState::Planned, at)],
                            ..Default::default()
                        },
                    ],
                    ..Default::default()
                }),
            )
            .unwrap();
        for status in ["Scheduled", "Completed"] {
            store
                .move_feature_approved("shop", &code, status, None)
                .unwrap();
        }
        super::plan(store, "shop", "v1", std::slice::from_ref(&code)).unwrap();
        code
    }

    fn condition(
        plan: &super::ReleasePlan,
        check: crate::releasegates::ReleaseCheck,
    ) -> Option<super::PlanCondition> {
        plan.conditions.iter().find(|c| c.check == check).cloned()
    }

    fn green(store: &Store, code: &str) {
        store
            .set_test_state(
                "shop",
                code,
                "R-2",
                "ci::runs",
                crate::models::TestState::Green,
                None,
            )
            .unwrap();
    }

    /// DEF-043 R-1: a test checked after main is pushed holds neither candidate nor main, and the
    /// cut names it until it is green; a test checked at main holds main until it is green.
    #[test]
    fn a_test_checked_after_push_does_not_hold_main_but_holds_the_cut() {
        use crate::releasegates::ReleaseCheck::{LaterTestsGreen, UntestedAccepted};
        let (store, dir, repo) = staged("def043-pushed", THREE);
        let code = later_item(&store, "pushed");
        go(&store, &repo, "candidate");
        on_release(&repo, "release/v1", "fix", "fixed\n");
        go(&store, &repo, "main");
        let plan = plan_to(&store, &repo, "production");
        let c = condition(&plan, UntestedAccepted).expect("the cut asks");
        assert!(!c.holds, "{c:?}");
        assert_eq!(c.refs, [format!("{code}/R-2")]);
        green(&store, &code);
        let plan = plan_to(&store, &repo, "production");
        let c = condition(&plan, UntestedAccepted).unwrap();
        assert!(c.holds, "{c:?}");
        assert!(c.refs.is_empty());
        clean(&dir, &repo);

        let (store, dir, repo) = staged("def043-at-main", THREE);
        let code = later_item(&store, "main");
        let plan = plan_to(&store, &repo, "main");
        let c = condition(&plan, LaterTestsGreen).expect("main waits for it");
        assert!(!c.holds);
        assert_eq!(c.stage, "main");
        assert_eq!(c.refs, [format!("{code}/R-2")]);
        assert!(
            c.detail.contains(&format!(
                "{code} R-2 (ci::runs) is checked at main and is not green"
            )),
            "{}",
            c.detail
        );
        assert!(!plan.ready);
        green(&store, &code);
        let plan = plan_to(&store, &repo, "main");
        assert!(condition(&plan, LaterTestsGreen).is_none());
        clean(&dir, &repo);
    }

    /// FTR-057 R-3: the tests a promotion waits for are one list, read by the plan's
    /// `later_tests_green` and by the manual list's `holds`. On a release at candidate with a
    /// manual test checked at main and not green, both name it, for "Promote v1 to main"; once it
    /// is green, neither does.
    #[test]
    fn the_tests_a_promotion_waits_for_are_the_same_for_the_plan_and_the_manual_list() {
        use crate::releasegates::ReleaseCheck::LaterTestsGreen;
        let (store, dir, repo) = staged("ftr057-due", THREE);
        let code = later_item(&store, "main");
        let mut def = store
            .load_meta("shop")
            .unwrap()
            .features
            .into_iter()
            .find(|f| f.code == code)
            .unwrap()
            .definition
            .unwrap();
        let judged = "manual: the CI summary reads clearly";
        def.requirements[1].tests[0].kind = "manual".into();
        def.requirements[1].tests[0].name = judged.into();
        store
            .set_feature_definition("shop", &code, Some(def))
            .unwrap();
        go(&store, &repo, "candidate");
        let due_refs = |store: &Store| -> Vec<String> {
            let project = store.load_meta("shop").unwrap();
            let cadence = &project.config.cadence;
            let mut refs: Vec<String> =
                super::tests_due(&project, cadence, "v1", &[1], cadence.cut_index())
                    .iter()
                    .map(|d| format!("{}/{}", d.code, d.requirement))
                    .collect();
            refs.sort();
            refs.dedup();
            refs
        };
        let held = |store: &Store| -> Vec<String> {
            let mut refs: Vec<String> = crate::manual::waiting(store, "shop")
                .unwrap()
                .into_iter()
                .filter(|w| w.holds == "Promote v1 to main")
                .map(|w| format!("{}/{}", w.code, w.requirement))
                .collect();
            refs.sort();
            refs
        };
        let plan = plan_to(&store, &repo, "main");
        assert_eq!(plan.button, "Promote v1 to main");
        let c = condition(&plan, LaterTestsGreen).expect("main waits for it");
        assert_eq!(c.refs, [format!("{code}/R-2")]);
        assert_eq!(due_refs(&store), c.refs);
        assert_eq!(
            held(&store),
            c.refs,
            "the manual list marks what the plan waits for"
        );
        let stages: Vec<String> = ["candidate", "main", "production"].map(String::from).into();
        assert_eq!(super::button_text(&stages, 2, 2, "v1", 1), plan.button);
        store
            .set_test_state(
                "shop",
                &code,
                "R-2",
                judged,
                crate::models::TestState::Green,
                None,
            )
            .unwrap();
        let plan = plan_to(&store, &repo, "main");
        assert!(condition(&plan, LaterTestsGreen).is_none());
        assert!(due_refs(&store).is_empty());
        assert!(held(&store).is_empty());
        clean(&dir, &repo);
    }

    /// DEF-043 R-3: the cut of an item whose test was never run is refused unless the person
    /// accepts exactly what is untested; the acceptance is recorded and the notes name it.
    #[test]
    fn the_cut_is_refused_for_an_item_with_an_unrun_test_unless_the_person_accepts_it() {
        use crate::releasegates::ReleaseCheck::UntestedAccepted;
        let (store, dir, repo) = staged("def043-cut", THREE);
        let bare = with_remote(&repo);
        let code = later_item(&store, "");
        go(&store, &repo, "candidate");
        on_release(&repo, "release/v1", "fix", "fixed\n");
        go(&store, &repo, "main");
        plain_git(&repo, &["push", "-q", &bare.to_string_lossy(), "main:main"]);
        plain_git(&repo, &["fetch", "-q", "origin"]);
        let plan = plan_to(&store, &repo, "production");
        let c = condition(&plan, UntestedAccepted).unwrap();
        assert!(!c.holds);
        let refs = vec![format!("{code}/R-2")];
        assert_eq!(c.refs, refs);
        let cut = |accept: &[String]| {
            super::promote_with(
                &store,
                "shop",
                "v1",
                Some("production"),
                "Ada",
                "",
                Some(&repo),
                super::PromoteOptions {
                    expect_tip: None,
                    fetch: super::Fetch::Try,
                    origin: "monitor",
                    accept_untested: accept,
                },
            )
        };
        let why = cut(&[]).unwrap_err().to_string();
        assert!(why.contains("accept shipping them unverified"), "{why}");
        assert!(v1(&store).tagged_at.is_empty(), "nothing tagged");
        let why = cut(&["FEAT-9/R-1".to_string()]).unwrap_err().to_string();
        assert!(why.contains("changed since the page showed them"), "{why}");
        assert!(v1(&store).tagged_at.is_empty(), "nothing tagged");
        let done = cut(&refs).unwrap();
        assert_eq!(done.tagged, "v1");
        let release = v1(&store);
        let change = release.stages.last().unwrap();
        assert_eq!(change.stage, "production");
        assert_eq!(change.accepted_untested, refs);
        // The cut of a last tag stage that a gate judges waits for the tag workflow (DEF-049): the
        // acceptance stays on the tag's stage change and the notes come when the release ships.
        assert!(release.waits_on_tag());
        now_result(&store, &release.tag_commit, true);
        let shipped = super::promote(&store, "shop", "v1", None, "Ada", "", Some(&repo)).unwrap();
        let release = v1(&store);
        assert_eq!(shipped.release.state, super::ReleaseState::Shipped);
        let notes = store.read_doc("shop", &release.notes_doc).unwrap();
        assert!(notes.contains("## Not verified in this release"), "{notes}");
        assert!(notes.contains(&format!("{code} R-2")), "{notes}");
        clean(&dir, &repo);
        let _ = std::fs::remove_dir_all(&bare);
    }

    /// DEF-043 through DEF-049: the notes written when the tag workflow's result ships the
    /// release still name what the person accepted untested at the cut.
    #[test]
    fn a_settled_release_names_the_requirements_accepted_untested_at_its_cut() {
        use crate::releasegates::ReleaseCheck::UntestedAccepted;
        let (store, dir, repo) = staged("def049-settle", THREE);
        let bare = with_remote(&repo);
        let code = later_item(&store, "");
        go(&store, &repo, "candidate");
        on_release(&repo, "release/v1", "fix", "fixed\n");
        go(&store, &repo, "main");
        plain_git(&repo, &["push", "-q", &bare.to_string_lossy(), "main:main"]);
        plain_git(&repo, &["fetch", "-q", "origin"]);
        let plan = plan_to(&store, &repo, "production");
        let c = condition(&plan, UntestedAccepted).unwrap();
        assert!(!c.holds);
        let refs = vec![format!("{code}/R-2")];
        assert_eq!(c.refs, refs);
        let cut = |accept: &[String]| {
            super::promote_with(
                &store,
                "shop",
                "v1",
                Some("production"),
                "Ada",
                "",
                Some(&repo),
                super::PromoteOptions {
                    expect_tip: None,
                    fetch: super::Fetch::Try,
                    origin: "monitor",
                    accept_untested: accept,
                },
            )
        };
        let done = cut(&refs).unwrap();
        assert_eq!(done.tagged, "v1");
        let release = v1(&store);
        assert_eq!(release.stages.last().unwrap().accepted_untested, refs);
        assert!(release.waits_on_tag());
        let now = crate::now_rfc3339();
        record_and_settle(&store, &repo, "ci", &release.tag_commit, true, &now).unwrap();
        let release = v1(&store);
        assert_eq!(release.state, super::ReleaseState::Shipped);
        let notes = store.read_doc("shop", &release.notes_doc).unwrap();
        assert!(notes.contains("## Not verified in this release"), "{notes}");
        assert!(notes.contains(&format!("{code} R-2")), "{notes}");
        clean(&dir, &repo);
        let _ = std::fs::remove_dir_all(&bare);
    }

    // ---- DEF-029: merged work is never carried away ----

    /// A TOGAF board with the staged release flow, v1 added and a charter adopted (so the gates
    /// are enforced), beside a scratch repository. It holds no items.
    fn togaf_staged(name: &str) -> (Store, PathBuf, PathBuf) {
        let dir =
            std::env::temp_dir().join(format!("kanbanr-def029-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let store = Store::new(dir.clone());
        store
            .init_project("shop", ProjectConfig::default_for("shop"))
            .unwrap();
        let put = |path: &str, body: serde_json::Value| {
            crate::dispatch::dispatch(&store, "PUT", path, Some(&body)).unwrap();
        };
        put(
            "/projects/shop/config/workflow",
            serde_json::json!({"preset": "togaf"}),
        );
        put(
            "/projects/shop/config/cadence",
            serde_json::json!({"releases": true}),
        );
        configure(&store, STAGED);
        let mut c = store.load_meta("shop").unwrap().config.cadence;
        c.commit_gates = vec!["ci".into()];
        store.set_cadence("shop", None, c).unwrap();
        crate::charter::save(
            &store,
            "shop",
            &crate::Charter {
                purpose: "Ship what was agreed".into(),
                adopted_at: "2000-01-01T00:00:00Z".into(),
                ..Default::default()
            },
        )
        .unwrap();
        store
            .add_milestone("shop", "M", "", vec![], Some("M".into()))
            .unwrap();
        super::add(&store, "shop", "v1", "", "").unwrap();
        let repo = crate::coderepo::tests::scratch_repo(&format!("def029-{name}"));
        (store, dir, repo)
    }

    /// An item planned into v1 and walked to `stage` (no gate is judged on the way).
    fn togaf_item(store: &Store, title: &str, stage: &str) -> String {
        let code = store
            .add_feature("shop", title, "", "M", None)
            .unwrap()
            .code;
        for s in [
            "Business Arch",
            "System Design",
            "Implementation",
            "Migration",
        ] {
            if stage == "Vision" {
                break;
            }
            store.move_feature("shop", &code, s).unwrap();
            if s == stage {
                break;
            }
        }
        super::plan(store, "shop", "v1", std::slice::from_ref(&code)).unwrap();
        code
    }

    fn merged_ship(plan: &super::ReleasePlan) -> super::PlanCondition {
        plan.conditions
            .iter()
            .find(|c| c.check == crate::releasegates::ReleaseCheck::MergedItemsShip)
            .cloned()
            .expect("the plan lists merged_items_ship")
    }

    /// DEF-029 R-1: the stage that tags holds an item whose code is merged and would be carried,
    /// naming it and what it lacks; unfinished work is not held.
    #[test]
    fn the_stage_that_tags_holds_a_merged_item_that_would_carry() {
        let (store, dir, repo) = togaf_staged("tag");
        let merged = togaf_item(&store, "Merged", "Migration");
        go(&store, &repo, "candidate");
        go(&store, &repo, "main");
        // Planned after main moved: main asks every planned item to be merged (DEF-077).
        let early = togaf_item(&store, "Early", "Implementation");
        let plan = plan_to(&store, &repo, "tag");
        let c = merged_ship(&plan);
        assert!(!c.holds && c.stage == "tag", "{c:?}");
        assert!(
            c.detail.contains(&merged) && !c.detail.contains(&early),
            "{c:?}"
        );
        assert!(
            c.detail.contains("release"),
            "names the sign-off: {}",
            c.detail
        );
        assert!(
            c.fix.contains("Review page") && c.fix.contains(&format!("kanbanr check {merged}")),
            "{}",
            c.fix
        );
        assert!(!plan.ready);
        let err = super::promote(&store, "shop", "v1", Some("tag"), "Ada", "", Some(&repo))
            .unwrap_err()
            .to_string();
        assert!(err.contains(&merged) && !err.contains(&early), "{err}");
        assert_eq!(v1(&store).stage, "main", "nothing moved");
        assert!(!coderepo::tag_exists(&repo, "v1"));
        clean(&dir, &repo);
    }

    /// DEF-029 R-1: so does the stage that ships, when the item reached the merged stage after the
    /// tag.
    #[test]
    fn the_stage_that_ships_holds_a_merged_item_that_would_carry() {
        let (store, dir, repo) = togaf_staged("ship");
        // Main asks every planned item to be merged (DEF-077): the release goes to main with only
        // an item set aside, and the late one is planned once main has moved.
        let dropped = togaf_item(&store, "Dropped", "Implementation");
        store.move_feature("shop", &dropped, "No Action").unwrap();
        go(&store, &repo, "candidate");
        go(&store, &repo, "main");
        let item = togaf_item(&store, "Late", "Implementation");
        go(&store, &repo, "tag");
        let sha = v1(&store).tag_commit;
        now_result(&store, &sha, true);
        assert!(merged_ship(&plan_to(&store, &repo, "staging")).holds);
        store.move_feature("shop", &item, "Migration").unwrap();
        let plan = plan_to(&store, &repo, "staging");
        let c = merged_ship(&plan);
        assert!(!c.holds && c.stage == "staging", "{c:?}");
        assert!(c.detail.contains(&item), "{c:?}");
        assert!(!plan.ready);
        let err = super::promote(
            &store,
            "shop",
            "v1",
            Some("staging"),
            "Ada",
            "",
            Some(&repo),
        )
        .unwrap_err()
        .to_string();
        assert!(err.contains(&item), "{err}");
        assert_eq!(v1(&store).state, super::ReleaseState::Planned);
        assert_eq!(
            store
                .load("shop")
                .unwrap()
                .feature(&item)
                .unwrap()
                .release
                .as_deref(),
            Some("v1"),
            "the item stays planned into the release"
        );
        clean(&dir, &repo);
    }

    /// DEF-029 R-2: work not done is still carried by the cut, and is not held.
    #[test]
    fn an_unfinished_item_is_still_carried_by_the_cut() {
        let (store, dir, repo) = togaf_staged("carry");
        let early = togaf_item(&store, "Early", "Implementation");
        let project = store.load("shop").unwrap();
        let preview = super::cut_preview(&store, "shop", "v1").unwrap();
        assert!(!preview[0].ships);
        assert!(super::merged_but_carried(&project, &preview).is_empty());
        let cut = super::cut(&store, "shop", "v1").unwrap();
        assert_eq!(cut.release.carried.len(), 1);
        assert_eq!(cut.release.carried[0].code, early);
        clean(&dir, &repo);
    }

    /// FTR-026 R-1: the stage that tags records `tagged_at` and the tag's commit, and ships nothing.
    #[test]
    fn the_tag_stage_tags_but_does_not_ship_when_stages_follow() {
        let (store, dir, repo) = staged("ftr026-tag", STAGED);
        go(&store, &repo, "candidate");
        go(&store, &repo, "main");
        let t = go(&store, &repo, "tag");
        assert_eq!(t.tagged, "v1");
        let r = v1(&store);
        assert_eq!(r.state, super::ReleaseState::Planned);
        assert!(!r.tagged_at.is_empty());
        assert_eq!(r.tag_commit, coderepo::rev_parse(&repo, "v1").unwrap());
        assert_eq!((r.stage.as_str(), r.shipped_at.as_str()), ("tag", ""));
        assert!(coderepo::tag_exists(&repo, "v1"));
        assert!(t.notes.is_none() && t.preview.is_empty());
        clean(&dir, &repo);
    }

    /// FTR-026 R-1: between the tag and the last stage the items stay where they are.
    #[test]
    fn items_stay_held_between_the_tag_and_the_last_stage() {
        let (store, dir, repo, sha) = tagged("ftr026-held", STAGED);
        let before = store.load("shop").unwrap().features.clone();
        let r = v1(&store);
        assert!(r.shipped.is_empty() && r.notes_doc.is_empty() && r.carried.is_empty());
        let after = store.load("shop").unwrap().features;
        assert_eq!(
            before
                .iter()
                .map(|f| (&f.code, &f.status, &f.release))
                .collect::<Vec<_>>(),
            after
                .iter()
                .map(|f| (&f.code, &f.status, &f.release))
                .collect::<Vec<_>>()
        );
        // The plan for the last stage is a confirmation that ships, and waits for a result.
        let plan = plan_to(&store, &repo, "staging");
        assert!(plan.confirm && plan.ships && !plan.cut && !plan.ready);
        assert_eq!(plan.button, "Confirm staging: ship v1");
        now_result(&store, &sha, true);
        assert!(plan_to(&store, &repo, "staging").ready);
        clean(&dir, &repo);
    }

    /// FTR-026 R-2: a confirmation is a stage change with who, when and the note, and runs nothing.
    #[test]
    fn a_confirmation_records_who_when_and_the_note() {
        let (store, dir, repo, sha) = tagged(
            "ftr026-note",
            "release_stages: [candidate, main, tag, test, staging]\n\
             release_gates:\n  candidate: { on_enter: [branch] }\n  \
             main: { on_enter: [move_main] }\n  tag: { on_enter: [tag] }\n",
        );
        now_result(&store, &sha, true);
        let plan = plan_to(&store, &repo, "test");
        assert!(
            plan.confirm && !plan.ships && plan.steps.is_empty(),
            "{plan:#?}"
        );
        assert_eq!(plan.button, "Confirm test for v1");
        let done = super::promote(
            &store,
            "shop",
            "v1",
            Some("test"),
            "Grace",
            "smoke test passed",
            Some(&repo),
        )
        .unwrap();
        assert!(done.steps.is_empty());
        let r = v1(&store);
        let last = r.stages.last().unwrap();
        assert_eq!(
            (last.stage.as_str(), last.by.as_str(), last.reason.as_str()),
            ("test", "Grace", "smoke test passed")
        );
        assert!(!last.at.is_empty());
        assert_eq!(r.state, super::ReleaseState::Planned);
        clean(&dir, &repo);
    }

    /// FTR-034 R-3: a prepared promotion after the tag, confirmed on the monitor, is the stage
    /// change the person would make, carrying what was checked; the prepared record is kept.
    #[test]
    fn a_confirmed_prepared_promotion_records_what_was_checked() {
        let (store, dir, repo, sha) = tagged(
            "ftr034-promote",
            "release_stages: [candidate, main, tag, test, staging]\n\
             release_gates:\n  candidate: { on_enter: [branch] }\n  \
             main: { on_enter: [move_main] }\n  tag: { on_enter: [tag] }\n",
        );
        now_result(&store, &sha, true);
        crate::git::ensure_repo_as(&dir, Some(("Grace", "grace@example.com")));
        // Claude prepares it with no stage: the plan's next one, the confirmation of `test`.
        let prepared = crate::prepared::prepare(
            &store,
            "shop",
            &serde_json::json!({
                "kind": "promotion",
                "subject": {"release": "v1"},
                "fields": {"checked": "smoke test passed on the test site"},
                "sources": [{"label": "smoke run", "url": "https://ci.example/smoke/7"}],
                "origin": "conversation",
            }),
            Some(&repo),
        )
        .unwrap();
        assert_eq!(prepared.subject.stage, "test");
        assert_eq!(prepared.by, "Claude");
        let plan = plan_to(&store, &repo, "test");
        assert_eq!(prepared.rev, plan.release_tip);
        let out = crate::write::apply_as(
            &store,
            &dir,
            crate::git::PushPolicy::Off,
            "POST",
            &format!("/projects/shop/prepared/{}/confirm", prepared.id),
            Some(&serde_json::json!({"by": "Grace", "expect": plan.release_tip})),
            Some(&repo),
            &crate::eventing::NullSender,
            &crate::agentscope::ProcessScope::Unscoped,
            crate::origin::Origin::Monitor,
        )
        .unwrap();
        assert!(out.body.contains(&prepared.id), "{}", out.body);
        let r = v1(&store);
        let last = r.stages.last().unwrap();
        assert_eq!(
            (
                last.stage.as_str(),
                last.by.as_str(),
                last.reason.as_str(),
                last.origin.as_str()
            ),
            (
                "test",
                "Grace",
                "smoke test passed on the test site",
                "monitor"
            )
        );
        let views = crate::prepared::list(
            &store,
            "shop",
            &crate::prepared::ListQuery {
                all: true,
                ..Default::default()
            },
            Some(&repo),
        )
        .unwrap();
        assert_eq!(views[0].state, crate::prepared::State::Confirmed);
        // The next move, to staging, is a confirmation too; a release at `test` no longer waits
        // for one to `test`.
        let again = crate::prepared::prepare(
            &store,
            "shop",
            &serde_json::json!({
                "kind": "promotion", "subject": {"release": "v1", "stage": "test"},
                "fields": {"checked": "x"}, "sources": [{"label": "x"}], "origin": "conversation",
            }),
            Some(&repo),
        );
        assert!(again.is_err(), "{again:?}");
        clean(&dir, &repo);
    }

    /// FTR-026 R-3: entering the last stage ships the release: items move, notes are written.
    #[test]
    fn the_last_stage_ships_the_release_and_moves_the_items() {
        let (store, dir, repo, sha) = tagged("ftr026-ship", STAGED);
        let code = store
            .load("shop")
            .unwrap()
            .features
            .iter()
            .find(|f| f.release.as_deref() == Some("v1"))
            .unwrap()
            .code
            .clone();
        now_result(&store, &sha, true);
        let done =
            super::promote(&store, "shop", "v1", None, "Ada", "all good", Some(&repo)).unwrap();
        assert_eq!(done.release.state, super::ReleaseState::Shipped);
        assert!(!done.release.shipped_at.is_empty());
        assert_eq!(done.release.shipped, vec![code]);
        assert_eq!(done.release.stage, "staging");
        assert!(done.notes.is_some() && !done.release.notes_doc.is_empty());
        assert_eq!(done.release.tag_commit, sha);
        clean(&dir, &repo);
    }

    /// FTR-026 R-3, R-8: a project whose tag stage is the last tags and ships in one move, as
    /// before.
    #[test]
    fn a_project_whose_tag_stage_is_last_ships_at_the_tag_as_before() {
        let (store, dir, repo) = board_and_repo("ftr026-asbefore");
        let plan = plan_to(&store, &repo, "production");
        assert!(plan.cut && plan.ships && !plan.confirm);
        go(&store, &repo, "candidate");
        let cut = go(&store, &repo, "production");
        assert_eq!(cut.release.state, super::ReleaseState::Shipped);
        assert_eq!(cut.tagged, "v1");
        assert!(coderepo::tag_exists(&repo, "v1"));
        assert_eq!(cut.release.shipped.len(), 1);
        clean(&dir, &repo);
    }

    // ---- DEF-031: a merge into a release past its first stage sends it back ----

    /// DEF-031 R-1: a release at main goes back to its first stage, recording the item and who.
    #[test]
    fn send_back_returns_a_promoted_release_to_its_first_stage_and_records_the_item() {
        let (store, dir, repo) = staged("def031-back", STAGED);
        go(&store, &repo, "candidate");
        go(&store, &repo, "main");
        let before = super::load(&store, "shop").unwrap();
        let sent = super::send_back(&store, "shop", "v1", "DEF-030", "Ada")
            .unwrap()
            .unwrap();
        assert_eq!(
            (sent.from.as_str(), sent.to.as_str(), sent.item.as_str()),
            ("main", "candidate", "DEF-030")
        );
        assert!(sent.steps.iter().any(|s| s == "Cut v1"), "{:?}", sent.steps);
        let r = v1(&store);
        assert_eq!(r.stage, "candidate");
        let last = r.stages.last().unwrap();
        assert_eq!(
            (last.stage.as_str(), last.by.as_str(), last.item.as_str()),
            ("candidate", "Ada", "DEF-030")
        );
        assert!(last.reason.contains("DEF-030") && last.reason.contains("release/v1"));
        assert!(!last.at.is_empty());
        // Nothing else in the file changed.
        let mut after = super::load(&store, "shop").unwrap();
        after[0].stage = before[0].stage.clone();
        after[0].stages.pop();
        assert_eq!(
            crate::yaml::to_string(&after).unwrap(),
            crate::yaml::to_string(&before).unwrap()
        );
        clean(&dir, &repo);
    }

    /// DEF-031 R-2: a candidate, a shipped release and one with no stage are left alone.
    #[test]
    fn send_back_leaves_a_candidate_a_shipped_release_and_a_release_without_a_stage() {
        let (store, dir, repo) = staged("def031-noop", STAGED);
        let bytes =
            |store: &Store| std::fs::read_to_string(super::path(store, "shop")).unwrap_or_default();
        let none = bytes(&store);
        assert!(
            super::send_back(&store, "shop", "v1", "DEF-030", "Ada")
                .unwrap()
                .is_none()
        );
        assert_eq!(bytes(&store), none, "no stage yet");
        go(&store, &repo, "candidate");
        let at_candidate = bytes(&store);
        assert!(
            super::send_back(&store, "shop", "v1", "DEF-030", "Ada")
                .unwrap()
                .is_none()
        );
        assert_eq!(bytes(&store), at_candidate, "already at the first stage");
        let mut all = super::load(&store, "shop").unwrap();
        all[0].stage = "staging".into();
        all[0].state = super::ReleaseState::Shipped;
        super::save(&store, "shop", &all).unwrap();
        let shipped = bytes(&store);
        assert!(
            super::send_back(&store, "shop", "v1", "DEF-030", "Ada")
                .unwrap()
                .is_none()
        );
        assert_eq!(bytes(&store), shipped, "shipped");
        clean(&dir, &repo);
    }

    /// DEF-031 R-3: a tagged release that has not shipped refuses a merge, naming the patch.
    #[test]
    fn a_tagged_unshipped_release_refuses_a_merge() {
        let (store, dir, repo, sha) = tagged("def031-tagged", STAGED);
        let err = super::open_for_merge(&store, "shop", "release/v1")
            .unwrap_err()
            .to_string();
        assert!(
            err.contains("v1") && err.contains(&sha[..7]) && err.contains("release patch"),
            "{err}"
        );
        let before = std::fs::read_to_string(super::path(&store, "shop")).unwrap();
        assert!(super::send_back(&store, "shop", "v1", "DEF-030", "Ada").is_err());
        assert_eq!(
            std::fs::read_to_string(super::path(&store, "shop")).unwrap(),
            before
        );
        // Another branch is open.
        assert!(super::open_for_merge(&store, "shop", "main").is_ok());
        clean(&dir, &repo);
    }

    /// DEF-031 R-4: the plan of a release sent back names the item and the steps, until it is cut.
    #[test]
    fn the_plan_of_a_returned_release_names_the_item_and_the_steps() {
        let (store, dir, repo) = staged("def031-plan", STAGED);
        with_remote(&repo);
        go(&store, &repo, "candidate");
        go(&store, &repo, "main");
        assert!(
            plan_to(&store, &repo, "tag").returned.is_none(),
            "not sent back"
        );
        super::send_back(&store, "shop", "v1", "DEF-030", "Ada").unwrap();
        let plan = plan_to(&store, &repo, "main");
        let r = plan.returned.expect("sent back");
        assert_eq!(
            (r.item.as_str(), r.by.as_str(), r.from.as_str()),
            ("DEF-030", "Ada", "main")
        );
        assert!(r.steps.iter().any(|s| s == "Cut v1") && !r.at.is_empty());
        // Cut: the plan stops naming it.
        let tip = coderepo::rev_parse(&repo, "release/v1").unwrap();
        plain_git(&repo, &["push", "-q", "origin", "main"]);
        now_result(&store, &tip, true);
        go(&store, &repo, "tag");
        assert!(plan_to(&store, &repo, "tag").returned.is_none(), "cut");
        clean(&dir, &repo);
    }

    /// DEF-031 R-7: the cut of a returned release needs main at the tip, a push and the gate,
    /// whatever its stages require.
    #[test]
    fn a_returned_release_needs_main_and_a_push_before_the_cut_whatever_its_stages_say() {
        use crate::releasegates::ReleaseCheck as C;
        let (store, dir, repo) = staged("def031-cut", STAGED);
        with_remote(&repo);
        go(&store, &repo, "candidate");
        go(&store, &repo, "main");
        // Not sent back: the tag stage requires nothing, so the cut is ready.
        let held =
            |p: &super::ReleasePlan, c: C| p.conditions.iter().find(|x| x.check == c).cloned();
        let plain = plan_to(&store, &repo, "tag");
        assert!(plain.ready, "{:#?}", plain.conditions);
        assert!(held(&plain, C::Pushed).is_none() && held(&plain, C::GatePassed).is_none());
        // The fix is merged into the release branch, after main held it.
        on_release(&repo, "release/v1", "fix", "fixed\n");
        super::send_back(&store, "shop", "v1", "DEF-030", "Ada").unwrap();
        let plan = plan_to(&store, &repo, "tag");
        assert!(!plan.ready, "{:#?}", plan.conditions);
        assert!(held(&plan, C::MainAtRelease).is_some_and(|c| c.holds && c.stage == "tag"));
        assert!(held(&plan, C::Pushed).is_some_and(|c| !c.holds));
        assert!(held(&plan, C::GatePassed).is_some_and(|c| !c.holds));
        assert!(super::promote(&store, "shop", "v1", Some("tag"), "Ada", "", Some(&repo)).is_err());
        assert!(!coderepo::tag_exists(&repo, "v1"));
        // Promoted to main again, pushed and green: ready.
        go(&store, &repo, "main");
        let tip = coderepo::rev_parse(&repo, "release/v1").unwrap();
        plain_git(&repo, &["push", "-q", "origin", "main"]);
        now_result(&store, &tip, true);
        let plan = plan_to(&store, &repo, "tag");
        assert!(plan.ready, "{:#?}", plan.missing);
        clean(&dir, &repo);
    }

    /// DEF-031 R-5: the notes name the planned items they do not mention.
    #[test]
    fn notes_list_the_items_they_do_not_mention() {
        let (store, dir, repo) = notes_fixture("def031-unmentioned");
        let project = store.load("shop").unwrap();
        let planned: Vec<String> = project
            .features
            .iter()
            .filter(|f| f.release.as_deref() == Some("v0.2.0"))
            .map(|f| f.code.clone())
            .collect();
        assert_eq!(planned.len(), 1, "{planned:?}");
        let mention = format!("# v0.2.0\n\n- {}: it\n", planned[0]);
        let saved = super::set_release_notes(
            &store,
            "shop",
            "v0.2.0",
            Some(&repo),
            Some("# v0.2.0\n\nNothing.\n"),
            None,
            "Ada",
        )
        .unwrap();
        assert_eq!(saved.notes.unmentioned, planned);
        let saved = super::set_release_notes(
            &store,
            "shop",
            "v0.2.0",
            Some(&repo),
            Some(&mention),
            None,
            "Ada",
        )
        .unwrap();
        assert!(saved.notes.unmentioned.is_empty());
        let read = super::release_notes(&store, "shop", "v0.2.0", Some(&repo)).unwrap();
        assert!(read.unmentioned.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&repo);
    }

    /// DEF-031 R-5: a code inside a longer code is not a mention.
    #[test]
    fn an_item_code_inside_a_longer_code_is_not_mentioned() {
        assert!(!super::mentions("fixes DEF-030 and DEF-0301", "DEF-03"));
        assert!(!super::mentions("see XDEF-030", "DEF-030"));
        assert!(!super::mentions("see FTR-DEF-030", "DEF-030"));
        assert!(!super::mentions("DEF-0301", "DEF-030"));
        assert!(super::mentions("DEF-030: the fix", "DEF-030"));
        assert!(super::mentions(
            "[DEF-030](/p/kanbanr/feature/DEF-030)",
            "DEF-030"
        ));
        assert!(super::mentions("DEF-0301 and DEF-030.", "DEF-030"));
        assert!(!super::mentions("", "DEF-030"));
    }

    /// DEF-031 R-4: the steps follow the stages this project has.
    #[test]
    fn returned_steps_follow_the_projects_stages() {
        let (store, dir, repo) = staged("def031-steps", STAGED);
        let mut c = store.load_meta("shop").unwrap().config.cadence;
        c.release_prepare.notes = Some("docs/{version}.md".into());
        assert_eq!(
            super::returned_steps(&c, "v1"),
            [
                "Update the release notes",
                "Run the release gate again for the new tip and record the result",
                "Promote v1 to main",
                "Push main and wait for CI",
                "Cut v1"
            ]
        );
        c.commit_gates.clear();
        assert_eq!(
            super::returned_steps(&c, "v1"),
            ["Update the release notes", "Promote v1 to main", "Cut v1"]
        );
        c.release_prepare.notes = None;
        assert_eq!(
            super::returned_steps(&c, "v1"),
            ["Promote v1 to main", "Cut v1"]
        );
        clean(&dir, &repo);
    }

    /// FTR-026 R-8: a release written before the tag fields existed reads and writes back unchanged.
    #[test]
    fn an_older_board_reads_without_change() {
        let old = "- version: v0.9.0\n  state: shipped\n  shipped_at: 2026-10-01T00:00:00Z\n  \
                   shipped:\n  - FEAT-001\n  stage: production\n";
        let releases: Vec<super::Release> = crate::yaml::from_str(old).unwrap();
        assert!(releases[0].tagged_at.is_empty() && releases[0].superseded_by.is_empty());
        assert_eq!(crate::yaml::to_string(&releases).unwrap(), old);
    }

    /// FTR-026 R-4: the plan carries the tag's newest recorded result since the tag.
    #[test]
    fn the_plan_carries_the_tag_result() {
        let (store, dir, repo, sha) = tagged("ftr026-result", STAGED);
        let tag = |store: &Store| plan_to(store, &repo, "staging").tag.unwrap();
        let t = tag(&store);
        assert_eq!(
            (t.state.as_str(), t.commit.as_str(), t.gate.as_str()),
            ("none", sha.as_str(), "ci")
        );
        // A pass from before the tag does not stand in for a run on the tagged commit.
        record_gate(&store, "ci", &sha, true, "2020-01-01T00:00:00Z");
        assert_eq!(tag(&store).state, "none");
        now_result(&store, &sha, false);
        let t = tag(&store);
        assert_eq!(t.state, "failed");
        assert_eq!(t.result.unwrap().note, "two tests red");
        now_result(&store, &sha, true);
        assert_eq!(tag(&store).state, "passed");
        // A release not tagged yet has none.
        let (store2, dir2, repo2) = staged("ftr026-untagged", STAGED);
        go(&store2, &repo2, "candidate");
        assert!(plan_to(&store2, &repo2, "main").tag.is_none());
        clean(&dir, &repo);
        clean(&dir2, &repo2);
    }

    /// FTR-026 R-5: a red or missing result withholds the next stage.
    #[test]
    fn a_red_tag_result_withholds_the_next_stage() {
        let (store, dir, repo, sha) = tagged("ftr026-red", STAGED);
        let err = super::promote(&store, "shop", "v1", None, "Ada", "", Some(&repo))
            .unwrap_err()
            .to_string();
        assert!(
            err.contains("no result recorded for the tag since it was made"),
            "{err}"
        );
        now_result(&store, &sha, false);
        let err = super::promote(&store, "shop", "v1", None, "Ada", "", Some(&repo))
            .unwrap_err()
            .to_string();
        assert!(
            err.contains("ci failed on") && err.contains("two tests red"),
            "{err}"
        );
        assert!(err.contains("start a patch release"), "{err}");
        assert_eq!(v1(&store).stage, "tag");
        clean(&dir, &repo);
    }

    /// FTR-026 R-6: a patch from a red tag files a defect, plans it and the items into the patch,
    /// and supersedes the parent.
    #[test]
    fn a_patch_from_a_red_tag_files_a_defect_and_supersedes_the_parent() {
        let (store, dir, repo, sha) = tagged("ftr026-patch", STAGED);
        let item = store.load("shop").unwrap().features[0].code.clone();
        let refused = super::patch_from_failed_tag(
            &store,
            "shop",
            "v1",
            "v1.0.1",
            "Ada",
            "",
            "",
            Some(&repo),
            "",
        )
        .unwrap_err()
        .to_string();
        assert!(refused.contains("no failed result"), "{refused}");
        now_result(&store, &sha, true);
        assert!(
            super::patch_from_failed_tag(
                &store,
                "shop",
                "v1",
                "v1.0.1",
                "Ada",
                "",
                "",
                Some(&repo),
                ""
            )
            .is_err()
        );
        now_result(&store, &sha, false);
        let made = super::patch_from_failed_tag(
            &store,
            "shop",
            "v1",
            "v1.0.1",
            "Ada",
            "https://ci.example/run/9",
            "two tests red on arm",
            Some(&repo),
            "",
        )
        .unwrap();
        assert_eq!(made.release.parent, "v1");
        assert!(coderepo::branch_exists(&repo, "release/v1.0.1"));
        assert_eq!(made.planned, vec![made.defect.clone(), item.clone()]);
        let board = store.load("shop").unwrap();
        let defect = board
            .features
            .iter()
            .find(|f| f.code == made.defect)
            .unwrap();
        assert_eq!(defect.release.as_deref(), Some("v1.0.1"));
        assert_eq!(defect.kind.as_deref(), Some("defect"));
        assert!(defect.specification.contains("https://ci.example/run/9"));
        assert!(defect.specification.contains("two tests red on arm"));
        let moved = board.features.iter().find(|f| f.code == item).unwrap();
        assert_eq!(moved.release.as_deref(), Some("v1.0.1"));
        let parent = v1(&store);
        assert_eq!(parent.superseded_by, "v1.0.1");
        assert!(coderepo::tag_exists(&repo, "v1"), "the tag stays");
        let err = super::promote(&store, "shop", "v1", None, "Ada", "", Some(&repo))
            .unwrap_err()
            .to_string();
        assert!(err.contains("superseded by v1.0.1"), "{err}");
        clean(&dir, &repo);
    }

    // ---- FTR-021: items_merged and after ----

    const MERGED: &str = "release_stages: [candidate, main]\n\
         release_gates:\n  candidate: { requires: [items_merged] }\n";

    /// The `items_merged` condition of the plan to candidate, judged with no repository.
    fn merged_condition(store: &Store) -> super::PlanCondition {
        let plan = super::plan_promotion(
            store,
            "shop",
            "v1",
            Some("candidate"),
            "",
            None,
            super::Fetch::No,
        )
        .unwrap();
        plan.conditions
            .into_iter()
            .find(|c| c.check == crate::releasegates::ReleaseCheck::ItemsMerged)
            .expect("the plan lists items_merged")
    }

    /// An item planned into v1 as well, left at `status`.
    fn plan_also(store: &Store, status: Option<&str>) -> String {
        let mut codes: Vec<String> = store
            .load("shop")
            .unwrap()
            .features
            .into_iter()
            .filter(|f| f.release.as_deref() == Some("v1"))
            .map(|f| f.code)
            .collect();
        let code = store
            .add_feature("shop", "Still going", "", "M", None)
            .unwrap()
            .code;
        if let Some(status) = status {
            store
                .move_feature_approved("shop", &code, status, None)
                .unwrap();
        }
        codes.push(code.clone());
        super::plan(store, "shop", "v1", &codes).unwrap();
        code
    }

    #[test]
    fn items_merged_holds_when_every_planned_item_is_integrated() {
        let (store, dir, repo) = board_and_repo("merged-holds");
        configure(&store, MERGED);
        let c = merged_condition(&store);
        assert!(c.holds, "{c:?}");
        assert_eq!(c.detail, "1 planned item(s), all merged");
        assert!(c.fix.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&repo);
    }

    #[test]
    fn items_merged_refuses_an_item_still_in_implementation() {
        let (store, dir, repo) = board_and_repo("merged-refuses");
        configure(&store, MERGED);
        let code = plan_also(&store, Some("Scheduled"));
        let c = merged_condition(&store);
        assert!(!c.holds);
        assert_eq!(c.detail, format!("{code} is at Scheduled"));
        assert!(
            c.fix.contains(&format!(
                "{code} is at Scheduled: integrate it into release/v1 with \
                 `kanbanr feature move {code} \"Completed\"`"
            )),
            "{}",
            c.fix
        );
        // and the promotion is refused, naming it
        let err = super::promote(&store, "shop", "v1", Some("candidate"), "Ada", "", None)
            .unwrap_err()
            .to_string();
        assert!(err.contains("items_merged") && err.contains(&code), "{err}");
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&repo);
    }

    #[test]
    fn items_merged_ignores_an_item_in_a_no_op_status() {
        let (store, dir, repo) = board_and_repo("merged-noop");
        configure(&store, MERGED);
        plan_also(&store, Some("No Action"));
        let c = merged_condition(&store);
        assert!(c.holds, "{c:?}");
        assert_eq!(c.detail, "1 planned item(s), all merged");
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&repo);
    }

    // ---- DEF-077: the stage that moves main implies items_merged under the git model ----

    /// This board's stage shape: candidate asks nothing, main moves main, production tags.
    const BOARD_SHAPE: &str = "release_stages: [candidate, main, production]\n\
         release_gates:\n  candidate: {}\n  \
         main: { requires: [items_finished], on_enter: [move_main] }\n  \
         production: { on_enter: [tag] }\n";

    /// The same, with `items_merged` declared on main.
    const BOARD_SHAPE_DECLARED: &str = "release_stages: [candidate, main, production]\n\
         release_gates:\n  candidate: {}\n  \
         main: { requires: [items_finished, items_merged], on_enter: [move_main] }\n  \
         production: { on_enter: [tag] }\n";

    /// v1 shipped, then its patch v1.0.1 at candidate under the git model, with one planned fix
    /// at Scheduled (no open task, so `items_finished` holds) whose branch is one commit ahead of
    /// `release/v1.0.1` and not merged into it: DEF-067 in v0.6.1 (DEF-077).
    fn unmerged_fix_board(tag: &str, shape: &str) -> (Store, PathBuf, PathBuf, String) {
        let (store, dir, repo) = board_and_repo(tag);
        // path-compare: ok, the L-41 guard: the scratch folder is built from the same unresolved temp_dir()
        assert!(store.data_dir().starts_with(std::env::temp_dir()));
        configure(&store, shape);
        for to in ["candidate", "main", "production"] {
            super::promote(&store, "shop", "v1", Some(to), "Ada", "", Some(&repo)).unwrap();
        }
        let mut c = store.load_meta("shop").unwrap().config.cadence;
        c.git_model = true;
        store.set_cadence("shop", None, c).unwrap();
        super::add_patch(
            &store,
            "shop",
            "v1.0.1",
            "",
            "",
            "v1",
            "Ada",
            Some(&repo),
            "",
        )
        .unwrap();
        // A declared gate on the end status, so the item is judged by it (it asks nothing) and
        // not by the readiness check a board with no gates applies.
        let mut gates = store.load("shop").unwrap().config.gates.clone();
        gates.insert(
            "Completed".to_string(),
            crate::config::Gate {
                purpose: "integrated and released".into(),
                roles: vec!["integrate".into(), "release".into()],
                ..Default::default()
            },
        );
        store.set_gates("shop", gates).unwrap();
        let code = store
            .add_feature("shop", "The fix", "", "M", None)
            .unwrap()
            .code;
        store
            .move_feature_approved("shop", &code, "Scheduled", None)
            .unwrap();
        super::plan(&store, "shop", "v1.0.1", std::slice::from_ref(&code)).unwrap();
        let project = store.load("shop").unwrap();
        let title = project.feature(&code).unwrap().title.clone();
        let name = crate::scm::branch_for(project.config.branch_pattern(), &code, &title);
        coderepo::git(&repo, &["checkout", "-q", "-b", &name, "release/v1.0.1"]).unwrap();
        commit_file(&repo, "fix.rs", "fixed\n", "the fix");
        coderepo::git(&repo, &["checkout", "-q", "main"]).unwrap();
        (store, dir, repo, code)
    }

    /// The plan to promote v1.0.1 to main.
    fn plan_to_main(store: &Store, repo: &Path) -> super::ReleasePlan {
        super::plan_promotion(
            store,
            "shop",
            "v1.0.1",
            Some("main"),
            "",
            Some(repo),
            super::Fetch::No,
        )
        .unwrap()
    }

    /// The plan's `items_merged` conditions.
    fn merged_conditions(plan: &super::ReleasePlan) -> Vec<super::PlanCondition> {
        plan.conditions
            .iter()
            .filter(|c| c.check == crate::releasegates::ReleaseCheck::ItemsMerged)
            .cloned()
            .collect()
    }

    // ---- DEF-078: a patch's draft notes are drafted again when its fix merges ----

    /// The stage shape of [`unmerged_fix_board`], with candidate preparing the release.
    const PREPARING_SHAPE: &str = "release_stages: [candidate, main, production]\n\
         release_gates:\n  candidate: { on_enter: [branch, prepare] }\n  \
         main: { requires: [items_finished], on_enter: [move_main] }\n  \
         production: { on_enter: [tag] }\n";

    /// v1 shipped, then its patch v1.0.1 added under the git model with `prepare` on, so its
    /// draft notes say nothing was finished; then one fix planned into it whose branch is one
    /// commit ahead of `release/v1.0.1` (as [`unmerged_fix_board`], DEF-078).
    fn drafted_patch_board(tag: &str) -> (Store, PathBuf, PathBuf, String) {
        let (store, dir, repo) = board_and_repo(tag);
        assert_own(&store, &dir, &repo);
        prepare_fixture(&repo);
        configure(&store, BOARD_SHAPE);
        for to in ["candidate", "main", "production"] {
            super::promote(&store, "shop", "v1", Some(to), "Ada", "", Some(&repo)).unwrap();
        }
        configure(&store, &format!("{PREPARING_SHAPE}{PREPARE}"));
        let mut c = store.load_meta("shop").unwrap().config.cadence;
        c.git_model = true;
        store.set_cadence("shop", None, c).unwrap();
        super::add_patch(
            &store,
            "shop",
            "v1.0.1",
            "",
            "",
            "v1",
            "Ada",
            Some(&repo),
            "",
        )
        .unwrap();
        let draft = patch_notes(&repo);
        assert!(
            draft.contains("Nothing planned for this release was finished."),
            "{draft}"
        );
        let mut gates = store.load("shop").unwrap().config.gates.clone();
        gates.insert(
            "Completed".to_string(),
            crate::config::Gate {
                purpose: "integrated and released".into(),
                roles: vec!["integrate".into(), "release".into()],
                ..Default::default()
            },
        );
        store.set_gates("shop", gates).unwrap();
        let code = store
            .add_feature("shop", "The fix", "", "M", None)
            .unwrap()
            .code;
        store
            .move_feature_approved("shop", &code, "Scheduled", None)
            .unwrap();
        super::plan(&store, "shop", "v1.0.1", std::slice::from_ref(&code)).unwrap();
        let project = store.load("shop").unwrap();
        let title = project.feature(&code).unwrap().title.clone();
        let name = crate::scm::branch_for(project.config.branch_pattern(), &code, &title);
        coderepo::git(&repo, &["checkout", "-q", "-b", &name, "release/v1.0.1"]).unwrap();
        commit_file(&repo, "fix.rs", "fixed\n", "the fix");
        coderepo::git(&repo, &["checkout", "-q", "main"]).unwrap();
        (store, dir, repo, code)
    }

    /// v1.0.1's notes at the tip of its branch.
    fn patch_notes(repo: &Path) -> String {
        let tip = coderepo::rev_parse(repo, "release/v1.0.1").unwrap();
        coderepo::read_blob(repo, &tip, "docs/releases/v1.0.1.md")
            .unwrap()
            .expect("v1.0.1's notes")
            .1
    }

    fn commits_on(repo: &Path, branch: &str) -> usize {
        coderepo::git(repo, &["rev-list", "--count", branch])
            .unwrap()
            .trim()
            .parse()
            .unwrap()
    }

    /// DEF-078 R-2: the fix merging into the patch's branch drafts its untouched notes again, in
    /// one more commit, naming the fix.
    #[test]
    fn a_merge_into_the_release_drafts_untouched_notes_again() {
        let (store, dir, repo, code) = drafted_patch_board("def078-redraft");
        let moved = crate::gitmodel::move_item(
            &store,
            "shop",
            &code,
            "Completed",
            None,
            Some(&repo),
            "Ada",
            "",
        )
        .unwrap();
        let merged_at = moved
            .merged
            .as_ref()
            .expect("its branch merged")
            .sha
            .clone();
        assert_eq!(
            moved.notes_redrafted.as_deref(),
            Some("docs/releases/v1.0.1.md"),
            "{:?}",
            moved.note
        );
        let text = patch_notes(&repo);
        assert!(text.contains(&format!("### {code} — The fix")), "{text}");
        assert!(!text.contains("Nothing planned"), "{text}");
        assert!(
            text.contains("Patch of v1. Everything in [v1](v1.md) is included; this patch adds:"),
            "{text}"
        );
        // One more commit after the merge, made by kanbanr.
        assert_eq!(
            commits_on(&repo, "release/v1.0.1"),
            commits_on(&repo, &merged_at) + 1
        );
        let message =
            coderepo::git(&repo, &["log", "-1", "--format=%B", "release/v1.0.1"]).unwrap();
        assert!(
            message.starts_with("Release v1.0.1: draft notes again"),
            "{message}"
        );
        clean(&dir, &repo);
    }

    /// DEF-078 R-2: notes written by hand are never drafted again.
    #[test]
    fn notes_written_by_hand_are_never_drafted_again() {
        let (store, dir, repo, code) = drafted_patch_board("def078-hand");
        let hand = "# v1.0.1\n\nHand-written.\n";
        super::set_release_notes(
            &store,
            "shop",
            "v1.0.1",
            Some(&repo),
            Some(hand),
            None,
            "Ada",
        )
        .unwrap();
        let moved = crate::gitmodel::move_item(
            &store,
            "shop",
            &code,
            "Completed",
            None,
            Some(&repo),
            "Ada",
            "",
        )
        .unwrap();
        assert!(moved.merged.is_some());
        assert_eq!(moved.notes_redrafted, None, "{:?}", moved.note);
        assert_eq!(patch_notes(&repo), hand);
        clean(&dir, &repo);
    }

    /// DEF-077 R-1: a finished fix whose branch is not merged into the patch's branch keeps the
    /// patch from main, although `items_finished` holds.
    #[test]
    fn promote_to_main_is_not_ready_while_a_finished_fix_is_unmerged() {
        let (store, dir, repo, code) = unmerged_fix_board("def077-unmerged", BOARD_SHAPE);
        let plan = plan_to_main(&store, &repo);
        let finished = plan
            .conditions
            .iter()
            .find(|c| c.check == crate::releasegates::ReleaseCheck::ItemsFinished)
            .expect("main requires items_finished");
        assert!(finished.holds, "{finished:?}");
        assert!(!plan.ready, "{:?}", plan.missing);
        let merged = merged_conditions(&plan);
        assert_eq!(merged.len(), 1, "{:?}", plan.conditions);
        assert_eq!(merged[0].stage, "main");
        assert!(!merged[0].holds);
        assert!(merged[0].detail.contains(&code), "{}", merged[0].detail);
        clean(&dir, &repo);
    }

    /// DEF-077 R-1: once the fix is integrated, the condition holds and the patch is ready.
    #[test]
    fn a_patch_with_its_fix_merged_is_ready_for_main() {
        let (store, dir, repo, code) = unmerged_fix_board("def077-merged", BOARD_SHAPE);
        let moved = crate::gitmodel::move_item(
            &store,
            "shop",
            &code,
            "Completed",
            None,
            Some(&repo),
            "Ada",
            "",
        )
        .unwrap();
        assert_eq!(
            moved.merged.expect("its branch merged").into,
            "release/v1.0.1"
        );
        let plan = plan_to_main(&store, &repo);
        let merged = merged_conditions(&plan);
        assert_eq!(merged.len(), 1, "{:?}", plan.conditions);
        assert!(merged[0].holds, "{:?}", merged[0]);
        assert!(plan.ready, "{:?}", plan.missing);
        clean(&dir, &repo);
    }

    /// DEF-077 R-2: the fix names the move that integrates the item into the release's branch.
    #[test]
    fn the_unmerged_fix_names_the_move_that_integrates_it() {
        let (store, dir, repo, code) = unmerged_fix_board("def077-fix", BOARD_SHAPE);
        let plan = plan_to_main(&store, &repo);
        let fix = &merged_conditions(&plan)[0].fix;
        assert!(
            fix.contains(&format!("kanbanr feature move {code} \"Completed\"")),
            "{fix}"
        );
        assert!(fix.contains("release/v1.0.1"), "{fix}");
        assert!(plan.missing.contains(fix), "{:?}", plan.missing);
        clean(&dir, &repo);
    }

    /// DEF-077 R-5: the implied condition is marked implied; declared on main, it is not, and it
    /// is listed once.
    #[test]
    fn an_implied_condition_is_marked_implied_on_the_plan() {
        let (store, dir, repo, _) = unmerged_fix_board("def077-implied", BOARD_SHAPE);
        let merged = merged_conditions(&plan_to_main(&store, &repo));
        assert_eq!(merged.len(), 1);
        assert!(merged[0].implied, "{:?}", merged[0]);
        let json = serde_json::to_value(&merged[0]).unwrap();
        assert_eq!(json["implied"], true);
        clean(&dir, &repo);

        let (store, dir, repo, _) = unmerged_fix_board("def077-declared", BOARD_SHAPE_DECLARED);
        let plan = plan_to_main(&store, &repo);
        let merged = merged_conditions(&plan);
        assert_eq!(merged.len(), 1, "not doubled: {:?}", plan.conditions);
        assert!(!merged[0].implied);
        assert!(
            serde_json::to_value(&merged[0])
                .unwrap()
                .get("implied")
                .is_none()
        );
        // Every other condition is the stage's own.
        assert!(plan.conditions.iter().all(|c| !c.implied));
        clean(&dir, &repo);
    }

    fn release_at(stages: &[&str]) -> super::Release {
        super::Release {
            version: "v1".into(),
            stages: stages
                .iter()
                .map(|s| super::StageChange {
                    stage: s.to_string(),
                    by: "Ada L".into(),
                    at: "2026-11-05T10:00:00Z".into(),
                    reason: String::new(),
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        }
    }

    fn order() -> Vec<String> {
        ["candidate", "ci", "tag"].map(String::from).to_vec()
    }

    #[test]
    fn after_holds_once_the_named_stage_was_entered() {
        let entered = super::entered_stages(&release_at(&["candidate", "ci"]), &order());
        assert!(entered.contains("ci") && entered.contains("candidate"));
        assert!(!entered.contains("tag"));
        assert!(super::entered_stages(&release_at(&[]), &order()).is_empty());
    }

    #[test]
    fn moving_back_to_a_stage_is_not_entering_it() {
        // ci, then back to candidate: candidate was not entered by moving back to it
        let entered = super::entered_stages(&release_at(&["ci", "candidate"]), &order());
        assert!(entered.contains("ci"));
        assert!(!entered.contains("candidate"), "{entered:?}");
        // a stage the project no longer has never counts
        let entered = super::entered_stages(&release_at(&["gone", "ci"]), &order());
        assert_eq!(entered.len(), 1);
    }

    /// A named promotion that jumps over a stage listed in `after` is refused until it is entered.
    #[test]
    fn a_named_promotion_cannot_jump_over_a_stage_listed_in_after() {
        let (store, dir, repo) = board_and_repo("after-jump");
        configure(
            &store,
            "release_stages: [candidate, ci, tag]\n\
             release_gates:\n  candidate: { on_enter: [branch] }\n  \
             tag: { after: [ci], on_enter: [move_main, tag] }\n",
        );
        let promote =
            |to: &str| super::promote(&store, "shop", "v1", Some(to), "Ada", "", Some(&repo));
        promote("candidate").unwrap();
        let err = promote("tag").unwrap_err().to_string();
        assert!(
            err.contains("stage_passed") && err.contains("ci has not been entered"),
            "{err}"
        );
        assert!(err.contains("kanbanr release promote v1 ci"), "{err}");
        // entering ci and the tag stage in one promotion is the same jump
        promote("ci").unwrap();
        let cut = promote("tag").unwrap();
        assert_eq!(cut.tagged, "v1");
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&repo);
    }

    #[test]
    fn items_merged_and_after_are_judged_without_a_repository() {
        let (store, dir, repo) = board_and_repo("no-repo");
        configure(
            &store,
            "release_stages: [candidate, ci, tag]\n\
             release_gates:\n  candidate: { requires: [items_merged] }\n  \
             tag: { after: [ci] }\n",
        );
        plan_also(&store, Some("Scheduled"));
        let plan = super::plan_promotion(
            &store,
            "shop",
            "v1",
            Some("tag"),
            "",
            None,
            super::Fetch::No,
        )
        .unwrap();
        let find = |check| plan.conditions.iter().find(|c| c.check == check).unwrap();
        let merged = find(crate::releasegates::ReleaseCheck::ItemsMerged);
        assert!(!merged.holds && merged.detail.contains("is at Scheduled"));
        assert!(!merged.detail.contains("repository"), "{}", merged.detail);
        let after = find(crate::releasegates::ReleaseCheck::StagePassed);
        assert_eq!(after.stage, "tag");
        assert!(!after.holds && after.detail.contains("ci has not been entered"));
        assert!(
            after.fix.contains("promote v1 to ci first"),
            "{}",
            after.fix
        );
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&repo);
    }

    // ---- DEF-034: the button names the release and the stage ----

    /// DEF-034 R-2: every stage button names the release it acts on and the stage — forward,
    /// again, back, a confirmation before the last stage and the one that ships — and the cut and
    /// the sent-back steps say the same.
    #[test]
    fn the_plan_button_names_the_release_and_the_stage() {
        let (store, dir, repo) = board_and_repo("def034-buttons");
        configure(
            &store,
            "release_stages: [candidate, review, main, tag, test, staging]\n\
             release_gates:\n  candidate: { on_enter: [branch] }\n  \
             main: { on_enter: [move_main] }\n  tag: { on_enter: [tag] }\n",
        );
        let button = |to: &str| plan_to(&store, &repo, to).button;
        assert_eq!(button("candidate"), "Promote v1 to candidate");
        assert_eq!(button("main"), "Promote v1 to main");
        assert_eq!(button("tag"), "Cut v1");
        assert_eq!(button("test"), "Confirm test for v1");
        assert_eq!(button("staging"), "Confirm staging: ship v1");

        let promote =
            |to: &str| super::promote(&store, "shop", "v1", Some(to), "Ada", "", Some(&repo));
        promote("candidate").unwrap();
        assert_eq!(button("candidate"), "Promote v1 to candidate again");
        promote("review").unwrap();
        assert_eq!(button("review"), "Promote v1 to review again");
        let back = plan_to(&store, &repo, "candidate");
        assert!(back.needs_reason, "{back:#?}");
        assert_eq!(back.button, "Move v1 back to candidate");

        let cadence = store.load_meta("shop").unwrap().config.cadence;
        assert_eq!(
            super::returned_steps(&cadence, "v1"),
            ["Promote v1 to main", "Cut v1"]
        );
        clean(&dir, &repo);
    }

    // ---- DEF-034: release undo ----

    /// Candidate makes the branch, review is a board-only stage, tag moves main and tags.
    const UNDO: &str = "release_stages: [candidate, review, tag]\n\
         release_gates:\n  candidate: { on_enter: [branch] }\n  \
         tag: { on_enter: [move_main, tag] }\n";

    fn undo(store: &Store, repo: Option<&Path>) -> crate::error::Result<super::Undone> {
        super::undo_stage(
            store,
            "shop",
            "v1",
            "Ada",
            "promoted by mistake",
            "terminal",
            repo,
        )
    }

    fn release_v1(store: &Store) -> super::Release {
        super::load(store, "shop")
            .unwrap()
            .into_iter()
            .find(|r| r.version == "v1")
            .unwrap()
    }

    fn stage_names(store: &Store) -> Vec<String> {
        store.load_meta("shop").unwrap().config.cadence.stages()
    }

    /// DEF-034 R-4: undo steps the newest stage back; undoing the change that made the release
    /// branch deletes it when every commit on it is kanbanr's, and a board-only stage keeps it.
    #[test]
    fn undo_steps_the_newest_stage_back_and_deletes_a_branch_only_kanbanr_wrote() {
        let (store, dir, repo) = board_and_repo("undo-ok");
        configure(&store, UNDO);
        let promote =
            |to: &str| super::promote(&store, "shop", "v1", Some(to), "Ada", "", Some(&repo));
        promote("candidate").unwrap();
        coderepo::git(&repo, &["checkout", "-q", "release/v1"]).unwrap();
        commit_file(&repo, "NOTES", "notes\n", "Release v1: notes");
        coderepo::git(&repo, &["checkout", "-q", "main"]).unwrap();

        let done = undo(&store, Some(&repo)).unwrap();
        assert_eq!(done.now_at, "");
        assert_eq!(done.undone.stage, "");
        assert_eq!(done.undone.undoes, "candidate");
        assert_eq!(done.undone.reason, "promoted by mistake");
        assert_eq!(done.undone.origin, "terminal");
        assert_eq!(done.branch_deleted, "release/v1");
        assert_eq!(done.commits_removed.len(), 1, "{:?}", done.commits_removed);
        assert_eq!(done.commits_removed[0].subject, "Release v1: notes");
        assert!(!coderepo::branch_exists(&repo, "release/v1"));
        let r = release_v1(&store);
        assert_eq!(r.stage, "");
        assert_eq!(r.branch, "");
        assert_eq!(r.stages.len(), 2, "raw data is kept: {:?}", r.stages);
        assert!(super::entered_stages(&r, &stage_names(&store)).is_empty());

        // Candidate again, then the board-only review: undo goes back to candidate, branch kept.
        promote("candidate").unwrap();
        promote("review").unwrap();
        let done = undo(&store, Some(&repo)).unwrap();
        assert_eq!(done.now_at, "candidate");
        assert_eq!(done.undone.undoes, "review");
        assert_eq!(done.branch_deleted, "");
        assert!(done.commits_removed.is_empty());
        assert!(coderepo::branch_exists(&repo, "release/v1"));
        let r = release_v1(&store);
        assert_eq!(r.stage, "candidate");
        assert_eq!(r.branch, "release/v1");
        let entered = super::entered_stages(&r, &stage_names(&store));
        assert_eq!(entered.into_iter().collect::<Vec<_>>(), ["candidate"]);

        // DEF-071 (X18): a branch kanbanr did not make, adopted at main's tip, is kept.
        super::add(&store, "shop", "v2", "", "").unwrap();
        plan_done(&store, "v2");
        coderepo::create_branch_from(&repo, "release/v2", "main").unwrap();
        let sha = coderepo::rev_parse(&repo, "release/v2").unwrap();
        let adopted = super::promote(
            &store,
            "shop",
            "v2",
            Some("candidate"),
            "Ada",
            "",
            Some(&repo),
        )
        .unwrap();
        assert_eq!(adopted.branch_adopted, "release/v2");
        let done = super::undo_stage(
            &store,
            "shop",
            "v2",
            "Ada",
            "promoted by mistake",
            "terminal",
            Some(&repo),
        )
        .unwrap();
        assert_eq!(done.branch_deleted, "");
        assert!(done.branch_kept.contains("it was adopted"), "{done:?}");
        assert_eq!(coderepo::rev_parse(&repo, "release/v2").unwrap(), sha);
        assert_eq!(done.release.branch, "");
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&repo);
    }

    /// DEF-034 R-4: a candidate branch with no commits of its own, whose tip a pushed main
    /// contains, is not on a remote: only the release branch itself there (its upstream or
    /// `origin/release/<V>`) keeps it, so the undo deletes it (coordinator, 17 Nov 2026).
    #[test]
    fn undo_deletes_a_candidate_branch_whose_tip_only_a_pushed_main_contains() {
        let (store, dir, repo) = board_and_repo("undo-main-pushed");
        configure(&store, UNDO);
        super::promote(
            &store,
            "shop",
            "v1",
            Some("candidate"),
            "Ada",
            "",
            Some(&repo),
        )
        .unwrap();
        let bare = with_remote(&repo);
        assert_eq!(
            coderepo::rev_parse(&repo, "release/v1").unwrap(),
            coderepo::rev_parse(&repo, "origin/main").unwrap(),
            "the candidate has no commits of its own and main is pushed"
        );
        assert!(coderepo::upstream_of(&repo, "release/v1").is_none());

        let done = undo(&store, Some(&repo)).unwrap();
        assert_eq!(done.now_at, "");
        assert_eq!(done.branch_deleted, "release/v1");
        assert!(done.commits_removed.is_empty());
        assert!(!coderepo::branch_exists(&repo, "release/v1"));
        assert_eq!(release_v1(&store).branch, "");

        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&repo);
        let _ = std::fs::remove_dir_all(&bare);
    }

    /// DEF-034 R-4: undo refuses a tagged release, a stage that moved main or tagged, a branch on
    /// a remote or checked out, a branch with a commit kanbanr did not write, a merge's send-back
    /// and an undo — each with nothing changed.
    #[test]
    fn undo_refuses_a_tagged_pushed_or_main_moving_stage_and_a_foreign_commit() {
        let (store, dir, repo) = board_and_repo("undo-no");
        configure(&store, UNDO);
        // Nothing to undo yet.
        let err = undo(&store, Some(&repo)).unwrap_err().to_string();
        assert!(err.contains("no stage change"), "{err}");
        super::promote(
            &store,
            "shop",
            "v1",
            Some("candidate"),
            "Ada",
            "",
            Some(&repo),
        )
        .unwrap();
        let before = super::load(&store, "shop").unwrap();
        let unchanged = |err: String, want: &str| {
            assert!(err.contains(want), "want `{want}` in: {err}");
            assert_eq!(super::load(&store, "shop").unwrap(), before, "{err}");
            assert!(coderepo::branch_exists(&repo, "release/v1"), "{err}");
        };

        // 1. Who and why.
        let no_reason = super::undo_stage(&store, "shop", "v1", "Ada", " ", "", Some(&repo));
        unchanged(no_reason.unwrap_err().to_string(), "needs a reason");
        let no_by = super::undo_stage(&store, "shop", "v1", "", "why", "", Some(&repo));
        unchanged(no_by.unwrap_err().to_string(), "must name who");

        // 4. A person's commit on the branch: kept, and named.
        on_release(&repo, "release/v1", "fix", "fixed\n");
        let err = undo(&store, Some(&repo)).unwrap_err().to_string();
        unchanged(err, "has a commit kanbanr did not write");
        let err = undo(&store, Some(&repo)).unwrap_err().to_string();
        assert!(err.contains("fix on the release"), "{err}");
        coderepo::git(&repo, &["branch", "-f", "release/v1", "main"]).unwrap();

        // 4. Tagged in the repository.
        coderepo::git(&repo, &["tag", "v1", "release/v1"]).unwrap();
        unchanged(
            undo(&store, Some(&repo)).unwrap_err().to_string(),
            "v1 is tagged",
        );
        coderepo::git(&repo, &["tag", "-d", "v1"]).unwrap();

        // 4. Checked out in a worktree.
        let wt = std::env::temp_dir().join(format!("kanbanr-undo-wt-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&wt);
        coderepo::git(
            &repo,
            &["worktree", "add", "-q", &wt.to_string_lossy(), "release/v1"],
        )
        .unwrap();
        unchanged(
            undo(&store, Some(&repo)).unwrap_err().to_string(),
            "is checked out in",
        );
        coderepo::git(
            &repo,
            &["worktree", "remove", "--force", &wt.to_string_lossy()],
        )
        .unwrap();

        // 4. Without the code repository, the branch cannot go.
        unchanged(
            undo(&store, None).unwrap_err().to_string(),
            "needs the code repository",
        );

        // 4. On a remote.
        let bare = with_remote(&repo);
        plain_git(&repo, &["push", "-q", "origin", "release/v1"]);
        unchanged(
            undo(&store, Some(&repo)).unwrap_err().to_string(),
            "is on origin",
        );

        // 1. Tagged on the board.
        let mut tagged = before.clone();
        tagged[0].tagged_at = "2026-11-08T10:00:00Z".into();
        super::save(&store, "shop", &tagged).unwrap();
        let err = undo(&store, None).unwrap_err().to_string();
        assert!(err.contains("v1 is tagged"), "{err}");
        assert_eq!(super::load(&store, "shop").unwrap(), tagged);

        // 2. A merge's send-back, and an undo, are not undone.
        let mut sent_back = before.clone();
        sent_back[0].stages.last_mut().unwrap().item = "FEAT-009".into();
        super::save(&store, "shop", &sent_back).unwrap();
        let err = undo(&store, None).unwrap_err().to_string();
        assert!(err.contains("FEAT-009's merge"), "{err}");
        let mut undone = before.clone();
        undone[0].stages.last_mut().unwrap().undoes = "review".into();
        super::save(&store, "shop", &undone).unwrap();
        let err = undo(&store, None).unwrap_err().to_string();
        assert!(err.contains("already an undo"), "{err}");

        // 3. A stage that moved main and tagged.
        let mut at_tag = before.clone();
        at_tag[0].stage = "tag".into();
        let mut to_tag = at_tag[0].stages[0].clone();
        to_tag.stage = "tag".into();
        at_tag[0].stages.push(to_tag);
        super::save(&store, "shop", &at_tag).unwrap();
        let err = undo(&store, None).unwrap_err().to_string();
        assert!(
            err.contains("`tag` moved main") && err.contains("patch release"),
            "{err}"
        );
        assert_eq!(super::load(&store, "shop").unwrap(), at_tag);
        assert!(coderepo::branch_exists(&repo, "release/v1"));

        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&repo);
        let _ = std::fs::remove_dir_all(&bare);
    }

    // ---- DEF-071: an existing release branch ----

    fn branch_step(plan: &super::ReleasePlan) -> &super::PlanStep {
        plan.steps
            .iter()
            .find(|s| s.action == super::ReleaseAction::Branch)
            .unwrap_or_else(|| panic!("no branch step: {plan:#?}"))
    }

    /// DEF-071 R-1: a hand-made release branch one commit ahead of main blocks the branch step,
    /// and that reason reaches the plan's `missing` list, so the plan is not ready.
    #[test]
    fn a_blocked_branch_step_reaches_the_plans_missing_list() {
        let (store, dir, repo) = board_and_repo("def071-blocked");
        assert!(
            // path-compare: ok, the L-41 guard: the scratch folder is built from the same unresolved temp_dir()
            dir.starts_with(std::env::temp_dir()),
            "the test's own board"
        );
        configure(&store, UNDO);
        coderepo::create_branch_from(&repo, "release/v1", "main").unwrap();
        on_release(&repo, "release/v1", "extra", "extra\n");
        let plan = plan_to(&store, &repo, "candidate");
        let why = branch_step(&plan)
            .blocked
            .clone()
            .unwrap_or_else(|| panic!("the branch step is blocked: {plan:#?}"));
        assert!(why.contains("release/v1 already exists"), "{why}");
        assert!(plan.missing.contains(&why), "{:#?}", plan.missing);
        assert!(!plan.ready);
        clean(&dir, &repo);
    }

    /// DEF-071 R-2: a branch made by hand at main's tip is adopted, not blocked: the plan says so
    /// and is ready; the promotion records the branch as adopted, makes nothing and leaves its sha
    /// where it was; a failed board save leaves the branch untouched.
    #[test]
    fn an_existing_branch_at_the_base_lines_tip_is_adopted_not_blocked() {
        let (store, dir, repo) = board_and_repo("def071-adopt");
        assert!(
            // path-compare: ok, the L-41 guard: the scratch folder is built from the same unresolved temp_dir()
            dir.starts_with(std::env::temp_dir()),
            "the test's own board"
        );
        configure(&store, UNDO);
        coderepo::create_branch_from(&repo, "release/v1", "main").unwrap();
        let sha = coderepo::rev_parse(&repo, "release/v1").unwrap();
        let plan = plan_to(&store, &repo, "candidate");
        let step = branch_step(&plan);
        assert_eq!(
            step.does,
            format!("adopts release/v1: it is at main's tip {}", &sha[..7])
        );
        assert!(step.blocked.is_none() && !step.noop, "{step:#?}");
        assert!(plan.ready, "{:#?}", plan.missing);
        assert_eq!(plan.release_tip, sha);

        // A failed board save: nothing was made, so nothing is undone, and the branch stays.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let before = super::load(&store, "shop").unwrap();
            let project = store.project_dir("shop");
            let mode = std::fs::metadata(&project).unwrap().permissions().mode();
            std::fs::set_permissions(&project, std::fs::Permissions::from_mode(0o555)).unwrap();
            let failed = super::promote(
                &store,
                "shop",
                "v1",
                Some("candidate"),
                "Ada",
                "",
                Some(&repo),
            );
            std::fs::set_permissions(&project, std::fs::Permissions::from_mode(mode)).unwrap();
            assert!(failed.is_err(), "{failed:?}");
            assert_eq!(coderepo::rev_parse(&repo, "release/v1").unwrap(), sha);
            assert_eq!(super::load(&store, "shop").unwrap(), before);
        }

        let done = super::promote(
            &store,
            "shop",
            "v1",
            Some("candidate"),
            "Ada",
            "",
            Some(&repo),
        )
        .unwrap();
        assert_eq!(done.branch_adopted, "release/v1");
        assert_eq!(done.branch_created, "");
        assert_eq!(coderepo::rev_parse(&repo, "release/v1").unwrap(), sha);
        let r = release_v1(&store);
        assert_eq!(r.branch, "release/v1");
        assert!(r.branch_adopted);
        assert_eq!(r.stage, "candidate");
        clean(&dir, &repo);
    }

    /// DEF-071 R-3: an existing branch one commit ahead of main, or one behind, is refused with
    /// the ahead and behind counts and both ways on; nothing changes in git or on the board.
    #[test]
    fn an_existing_branch_that_differs_from_the_base_is_refused_with_how_it_differs() {
        let (store, dir, repo) = board_and_repo("def071-differs");
        assert!(
            // path-compare: ok, the L-41 guard: the scratch folder is built from the same unresolved temp_dir()
            dir.starts_with(std::env::temp_dir()),
            "the test's own board"
        );
        configure(&store, UNDO);
        let refused = |ahead: usize, behind: usize| {
            let plan = plan_to(&store, &repo, "candidate");
            let why = branch_step(&plan)
                .blocked
                .clone()
                .unwrap_or_else(|| panic!("blocked: {plan:#?}"));
            let counts = format!(
                "release/v1 already exists in {} and is not main's tip: {ahead} commit(s) ahead, \
                 {behind} behind",
                repo.display()
            );
            // path-compare: ok, the product prints the path it was given, from the same unresolved root
            assert!(why.contains(&counts), "{why}");
            assert!(why.contains("`git branch -D release/v1`"), "{why}");
            assert!(why.contains("move it to main"), "{why}");
            assert!(why.ends_with("nothing was changed"), "{why}");
            assert!(plan.missing.contains(&why) && !plan.ready);
            let before = super::load(&store, "shop").unwrap();
            let sha = coderepo::rev_parse(&repo, "release/v1").unwrap();
            let main = coderepo::rev_parse(&repo, "main").unwrap();
            let err = super::promote(
                &store,
                "shop",
                "v1",
                Some("candidate"),
                "Ada",
                "",
                Some(&repo),
            )
            .unwrap_err()
            .to_string();
            assert!(err.contains("is not main's tip"), "{err}");
            assert_eq!(super::load(&store, "shop").unwrap(), before);
            assert_eq!(coderepo::rev_parse(&repo, "release/v1").unwrap(), sha);
            assert_eq!(coderepo::rev_parse(&repo, "main").unwrap(), main);
        };

        // One ahead: a commit main lacks.
        coderepo::create_branch_from(&repo, "release/v1", "main").unwrap();
        on_release(&repo, "release/v1", "extra", "extra\n");
        refused(1, 0);

        // One behind: main moved on after the branch was made.
        coderepo::git(&repo, &["branch", "-f", "release/v1", "main"]).unwrap();
        commit_file(&repo, "later", "later\n", "later on main");
        refused(0, 1);
        clean(&dir, &repo);
    }

    /// DEF-071 R-4: undoing the promotion that adopted a hand-made branch keeps the branch where
    /// it was, clears it from the release and says why; a branch kanbanr made is still deleted.
    #[test]
    fn undo_keeps_an_adopted_release_branch() {
        let (store, dir, repo) = board_and_repo("def071-undo");
        assert!(
            // path-compare: ok, the L-41 guard: the scratch folder is built from the same unresolved temp_dir()
            dir.starts_with(std::env::temp_dir()),
            "the test's own board"
        );
        configure(&store, UNDO);
        coderepo::create_branch_from(&repo, "release/v1", "main").unwrap();
        let sha = coderepo::rev_parse(&repo, "release/v1").unwrap();
        let promote =
            |to: &str| super::promote(&store, "shop", "v1", Some(to), "Ada", "", Some(&repo));
        assert_eq!(promote("candidate").unwrap().branch_adopted, "release/v1");
        assert!(release_v1(&store).branch_adopted);

        let done = undo(&store, Some(&repo)).unwrap();
        assert_eq!(done.undone.undoes, "candidate");
        assert_eq!(done.now_at, "");
        assert_eq!(done.branch_deleted, "");
        assert!(done.commits_removed.is_empty());
        assert_eq!(
            done.branch_kept,
            "kept release/v1: it was adopted, not made by kanbanr"
        );
        assert_eq!(coderepo::rev_parse(&repo, "release/v1").unwrap(), sha);
        let r = release_v1(&store);
        assert_eq!((r.stage.as_str(), r.branch.as_str()), ("", ""));
        assert!(!r.branch_adopted);
        assert_eq!(
            r.stages.len(),
            2,
            "the stage change is recorded: {:?}",
            r.stages
        );

        // A branch kanbanr made is still deleted (DEF-034).
        coderepo::git(&repo, &["branch", "-D", "release/v1"]).unwrap();
        let made = promote("candidate").unwrap();
        assert_eq!(made.branch_created, "release/v1");
        assert_eq!(made.branch_adopted, "");
        assert!(!release_v1(&store).branch_adopted);
        let done = undo(&store, Some(&repo)).unwrap();
        assert_eq!(done.branch_deleted, "release/v1");
        assert_eq!(done.branch_kept, "");
        assert!(!coderepo::branch_exists(&repo, "release/v1"));
        clean(&dir, &repo);
    }
    // ---- FTR-016: katalogr's snapshot at the tag ----

    /// What a stub `katalogr` does, as a POSIX `sh` body: it gets `view snapshot --docs D --at A
    /// --out O --json` and, like the real one, writes `O/index.json` and the view files.
    #[cfg(unix)]
    const STUB_GOOD: &str = r##"echo run >> "$(dirname "$0")/runs"
cat > "$out/index.json" <<EOF
{"schema":1,"positions":[{"repo":"shop","commit":"$at","dirty":null}],"repos":["shop","lib"],"blocks":[{"doc":"views.md","line":3,"source":"structure","view_id":"v1-aaaa"},{"doc":"views.md","line":9,"source":"cycles","view_id":"v1-bbbb"}]}
EOF
echo "# structure" > "$out/v1-aaaa.md"
echo "# cycles" > "$out/v1-bbbb.md"
"##;

    /// Writes the code repository's own absolute path into a view.
    #[cfg(unix)]
    const STUB_LEAKS: &str = r##"cat > "$out/index.json" <<EOF
{"schema":1,"repos":["shop"],"blocks":[{"doc":"views.md","line":3,"source":"structure","view_id":"v1-aaaa"}]}
EOF
echo "# structure of $PWD" > "$out/v1-aaaa.md"
"##;

    #[cfg(unix)]
    const STUB_FAILS: &str = "echo 'katalogr: warming up' >&2\necho 'position unavailable: no context holds it (available: none)' >&2\nexit 6\n";

    #[cfg(unix)]
    const STUB_SLOW: &str = "exec sleep 30\n";

    /// A stub `katalogr` in a private folder; the settings that find it.
    #[cfg(unix)]
    fn stub_settings(
        tag: &str,
        body: &str,
        snapshot_secs: u64,
    ) -> (PathBuf, crate::katalogr::Settings) {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("kanbanr-stub-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let bin = dir.join("katalogr");
        let script = format!(
            "#!/bin/sh\nout=''\nat=''\nwhile [ $# -gt 0 ]; do\n  case \"$1\" in\n    --out) out=\"$2\"; shift;;\n    --at) at=\"$2\"; shift;;\n  esac\n  shift\ndone\nmkdir -p \"$out\"\n{body}"
        );
        std::fs::write(&bin, script).unwrap();
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
        let settings = crate::katalogr::Settings {
            bin: bin.to_string_lossy().to_string(),
            snapshot_secs,
            ..crate::katalogr::Settings::from_env()
        };
        (dir, settings)
    }

    fn views_dir(store: &Store) -> PathBuf {
        store
            .project_dir("shop")
            .join("docs")
            .join("releases")
            .join("v1")
            .join("views")
    }

    /// FTR-016 R-7: the stage that tags saves katalogr's views into the board's docs and records
    /// them on the release, whether or not the same promotion ships; a later ship appends the
    /// "System views" section to the notes and runs katalogr no second time.
    #[cfg(unix)]
    #[test]
    fn the_cut_stores_a_katalogr_snapshot_in_the_cut_commit() {
        let (stub, settings) = stub_settings("cut", STUB_GOOD, 120);
        // The tag stage ships too: one promotion tags, snapshots and ships.
        let (store, dir, repo) = board_and_repo("ftr016-cut-ships");
        go(&store, &repo, "candidate");
        let cut = crate::katalogr::snapshot::with_test_settings(settings.clone(), || {
            go(&store, &repo, "production")
        });
        let snap = cut.snapshot.clone().expect("a snapshot record");
        assert_eq!(snap.state, "saved", "{snap:?}");
        assert_eq!(snap.at, cut.release.tag_commit);
        assert_eq!(snap.dir, "releases/v1/views");
        assert_eq!(snap.repos, vec!["shop".to_string(), "lib".to_string()]);
        assert_eq!((snap.blocks, snap.views), (2, 2));
        assert_eq!(cut.release.snapshot.as_ref(), Some(&snap));
        assert_eq!(
            v1(&store).snapshot.as_ref(),
            Some(&snap),
            "saved on the board"
        );
        for f in ["index.json", "v1-aaaa.md", "v1-bbbb.md"] {
            assert!(views_dir(&store).join(f).is_file(), "{f}");
        }
        let notes = store.read_doc("shop", &cut.release.notes_doc).unwrap();
        assert!(notes.contains("## System views"), "{notes}");
        assert!(
            notes.contains("docs/releases/v1/views") && notes.contains("shop, lib"),
            "{notes}"
        );
        clean(&dir, &repo);

        // A stage follows the tag: the snapshot is taken at the tag; the ship appends the section.
        let (store, dir, repo) = staged("ftr016-cut-then-ship", STAGED);
        go(&store, &repo, "candidate");
        go(&store, &repo, "main");
        let tagged = crate::katalogr::snapshot::with_test_settings(settings.clone(), || {
            go(&store, &repo, "tag")
        });
        assert_eq!(
            tagged.snapshot.as_ref().map(|s| s.state.as_str()),
            Some("saved")
        );
        assert_eq!(tagged.release.state, super::ReleaseState::Planned);
        assert!(views_dir(&store).join("index.json").is_file());
        let sha = v1(&store).tag_commit;
        now_result(&store, &sha, true);
        let shipped = crate::katalogr::snapshot::with_test_settings(settings, || {
            super::promote(&store, "shop", "v1", None, "Ada", "all good", Some(&repo)).unwrap()
        });
        assert_eq!(shipped.release.state, super::ReleaseState::Shipped);
        assert!(shipped.snapshot.is_none(), "no second snapshot");
        let runs = std::fs::read_to_string(stub.join("runs")).unwrap();
        assert_eq!(
            runs.lines().count(),
            2,
            "one run per cut (two cuts here): {runs:?}"
        );
        let notes = store.read_doc("shop", &shipped.release.notes_doc).unwrap();
        assert!(notes.contains("## System views"), "{notes}");
        clean(&dir, &repo);
        let _ = std::fs::remove_dir_all(stub);
    }

    /// FTR-016 R-7: a release that waits on its tag workflow and is shipped by the recorded result
    /// (`settle_tagged`) gets the section too.
    #[cfg(unix)]
    #[test]
    fn a_release_shipped_by_a_passed_tag_workflow_names_its_system_views() {
        let (stub, settings) = stub_settings("settle", STUB_GOOD, 120);
        let (store, dir, repo) = staged("ftr016-settle", TAG_LAST);
        go(&store, &repo, "candidate");
        go(&store, &repo, "main");
        crate::katalogr::snapshot::with_test_settings(settings, || go(&store, &repo, "tag"));
        let sha = v1(&store).tag_commit;
        assert!(v1(&store).waits_on_tag());
        let cut = record_and_settle(&store, &repo, "ci", &sha, true, &crate::now_rfc3339())
            .expect("the pass ships it");
        let notes = store.read_doc("shop", &cut.release.notes_doc).unwrap();
        assert!(notes.contains("## System views"), "{notes}");
        assert_eq!(
            cut.release.snapshot.as_ref().map(|s| s.state.as_str()),
            Some("saved")
        );
        clean(&dir, &repo);
        let _ = std::fs::remove_dir_all(stub);
    }

    /// FTR-016 R-8: with no katalogr the release is tagged and ships and says why there is no
    /// snapshot; the plain cut, which never tags, says so too.
    #[test]
    fn a_cut_without_katalogr_ships_and_records_why_there_is_no_snapshot() {
        let (store, dir, repo) = board_and_repo("ftr016-no-katalogr");
        go(&store, &repo, "candidate");
        let plan = plan_to(&store, &repo, "production");
        assert!(
            plan.warnings
                .iter()
                .any(|w| w == "katalogr is not installed: no system views are saved"),
            "{:?}",
            plan.warnings
        );
        let cut = go(&store, &repo, "production");
        assert_eq!(cut.release.state, super::ReleaseState::Shipped);
        assert_eq!(cut.tagged, "v1");
        let snap = cut.snapshot.expect("a record, even when skipped");
        assert_eq!(snap.state, "skipped");
        assert!(
            snap.reason.contains("katalogr is not installed"),
            "{}",
            snap.reason
        );
        assert_eq!(
            snap.sentence(),
            format!("no system views saved: {}", snap.reason)
        );
        assert_eq!(v1(&store).snapshot, Some(snap));
        assert!(!views_dir(&store).exists());
        let notes = store.read_doc("shop", &cut.release.notes_doc).unwrap();
        assert!(!notes.contains("System views"), "{notes}");
        clean(&dir, &repo);

        // The plain cut never tags: nothing to snapshot, and the release says why.
        let (store, dir, repo) = board_and_repo("ftr016-plain-cut");
        let cut = super::cut(&store, "shop", "v1").unwrap();
        let snap = cut.release.snapshot.expect("a record");
        assert_eq!(snap.state, "skipped");
        assert!(
            snap.reason.contains("tag") && snap.reason.contains("project folder"),
            "{}",
            snap.reason
        );
        clean(&dir, &repo);

        // And with no project folder at the tag step itself.
        let (store, dir, repo) = board_and_repo("ftr016-no-repo");
        let snap = crate::katalogr::snapshot::snapshot_at_tag(
            &store,
            "shop",
            "v1",
            None,
            "",
            &crate::katalogr::snapshot::current_settings(),
        );
        assert_eq!(snap.state, "skipped");
        assert!(snap.reason.contains("tag") && snap.reason.contains("project folder"));
        clean(&dir, &repo);
    }

    /// FTR-016 R-8: a snapshot that fails or runs past its time leaves the cut whole: the tag and
    /// the shipment stand, the reason is recorded, and no partial folder is left in the docs.
    #[cfg(unix)]
    // time-budget: a failing or slow snapshot ends within 20 s
    #[test]
    fn a_snapshot_that_fails_or_times_out_leaves_the_cut_whole() {
        for (name, body, secs, wants) in [
            (
                "fails",
                STUB_FAILS,
                120,
                "position unavailable: no context holds it",
            ),
            ("slow", STUB_SLOW, 1, "timed out after 1 s"),
        ] {
            let (stub, settings) = stub_settings(name, body, secs);
            let (store, dir, repo) = board_and_repo(&format!("ftr016-{name}"));
            go(&store, &repo, "candidate");
            let started = std::time::Instant::now();
            let cut = crate::katalogr::snapshot::with_test_settings(settings, || {
                go(&store, &repo, "production")
            });
            assert!(
                started.elapsed() < std::time::Duration::from_secs(20),
                "{name}"
            );
            assert_eq!(cut.release.state, super::ReleaseState::Shipped, "{name}");
            assert!(
                !cut.release.tag_commit.is_empty() && coderepo::tag_exists(&repo, "v1"),
                "{name}"
            );
            let snap = cut.snapshot.expect("a record");
            assert_eq!(snap.state, "skipped", "{name}");
            assert!(snap.reason.contains(wants), "{name}: {}", snap.reason);
            assert!(!views_dir(&store).exists(), "{name}: no partial folder");
            assert!(
                !std::env::temp_dir()
                    .join(format!("kanbanr-snapshot-{}-v1", std::process::id()))
                    .exists(),
                "{name}: the temp folder is removed"
            );
            clean(&dir, &repo);
            let _ = std::fs::remove_dir_all(stub);
        }
    }

    /// FTR-016 R-9: a view that names an absolute path of this machine is never stored; a clean
    /// snapshot lists the repos it names and holds no path of the code, docs or temp folder.
    #[cfg(unix)]
    #[test]
    fn a_stored_snapshot_holds_no_absolute_path_and_lists_its_repos() {
        let (stub, settings) = stub_settings("leaks", STUB_LEAKS, 120);
        let (store, dir, repo) = board_and_repo("ftr016-leak");
        go(&store, &repo, "candidate");
        let cut = crate::katalogr::snapshot::with_test_settings(settings, || {
            go(&store, &repo, "production")
        });
        let snap = cut.snapshot.expect("a record");
        assert_eq!(snap.state, "skipped");
        assert!(snap.reason.contains("absolute path"), "{}", snap.reason);
        assert!(!views_dir(&store).exists(), "nothing stored");
        assert_eq!(cut.release.state, super::ReleaseState::Shipped);
        clean(&dir, &repo);
        let _ = std::fs::remove_dir_all(stub);

        let (stub, settings) = stub_settings("clean", STUB_GOOD, 120);
        let (store, dir, repo) = board_and_repo("ftr016-clean");
        go(&store, &repo, "candidate");
        let cut = crate::katalogr::snapshot::with_test_settings(settings, || {
            go(&store, &repo, "production")
        });
        let snap = cut.snapshot.expect("a record");
        assert_eq!(snap.state, "saved", "{snap:?}");
        assert_eq!(snap.repos, vec!["shop".to_string(), "lib".to_string()]);
        let forbidden: Vec<String> = [
            repo.clone(),
            store.project_dir("shop").join("docs"),
            std::env::temp_dir().join(format!("kanbanr-snapshot-{}-v1", std::process::id())),
        ]
        .iter()
        .flat_map(|p| {
            [
                p.to_string_lossy().to_string(),
                std::fs::canonicalize(p)
                    .map(|r| r.to_string_lossy().to_string())
                    .unwrap_or_default(),
            ]
        })
        .filter(|s| !s.is_empty())
        .collect();
        let mut files = 0;
        for entry in std::fs::read_dir(views_dir(&store)).unwrap() {
            let text = std::fs::read_to_string(entry.unwrap().path()).unwrap();
            for f in &forbidden {
                assert!(!text.contains(f.as_str()), "{f} in {text}");
            }
            files += 1;
        }
        assert_eq!(files, 3);
        clean(&dir, &repo);
        let _ = std::fs::remove_dir_all(stub);
    }

    /// FTR-016: the plan at the cut says whether tagging saves system views, and says nothing at
    /// a stage that does not tag.
    #[cfg(unix)]
    #[test]
    fn the_cut_plan_says_whether_the_tag_saves_system_views() {
        let (stub, settings) = stub_settings("warn", STUB_GOOD, 120);
        let (store, dir, repo) = board_and_repo("ftr016-warn");
        go(&store, &repo, "candidate");
        let early = plan_to(&store, &repo, "test");
        assert!(
            !early.cut && !early.warnings.iter().any(|w| w.contains("katalogr")),
            "{:?}",
            early.warnings
        );
        let warnings = || {
            crate::katalogr::snapshot::with_test_settings(settings.clone(), || {
                plan_to(&store, &repo, "production").warnings
            })
        };
        let none = warnings();
        assert!(
            none.iter()
                .any(|w| w.starts_with("no query blocks in this project's docs")),
            "{none:?}"
        );
        store
            .write_doc(
                "shop",
                "views.md",
                "# V\n\n```katalogr-query\nstructure\n```\n",
            )
            .unwrap();
        let some = warnings();
        assert!(
            some.iter().any(|w| w.starts_with("katalogr found at ")
                && w.contains("1 query block(s)")
                && w.contains("docs/releases/v1/views")),
            "{some:?}"
        );
        clean(&dir, &repo);
        let _ = std::fs::remove_dir_all(stub);
    }
}
