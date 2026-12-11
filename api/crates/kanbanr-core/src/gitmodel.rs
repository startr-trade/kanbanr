//! The git model a project's cadence implies (FEAT-189).
//!
//! One vocabulary for where code goes, shared by `start`, the hooks, sprints and releases:
//! - **main**: `cadence.main_branch`, else the repository's default branch. Production is what
//!   main holds.
//! - **item branches**: `feat/<CODE>-<slug>` (the project's pattern), its `fix/` twin for defects,
//!   and `spike/*`.
//! - the **line of integration**, where finished items are merged, which follows the topology:
//!
//! | Topology | Cadence | Line | Production at |
//! |---|---|---|---|
//! | trunk | neither | main | the integrate merge |
//! | sprints | sprints only | `sprint/<SP>` of the active sprint | sprint close |
//! | releases | releases only | the integration branch (`integration`) | release cut |
//! | sprints and releases | both | `sprint/<SP>` of the active sprint | release cut |
//!
//! - **release branches**: `release/<V>`, made when a release reaches its first stage.
//! - **protected branches**: main, the integration branch, `sprint/*`, `release/*`: they take only
//!   merges that say which items they bring.
//!
//! The model is always derived and can always be shown. It changes what happens — where `start`
//! branches, sprint branches, protection of lines — only when `cadence.git_model` is on (Q1).
//! Nothing here ever pushes.

use crate::Store;
use crate::config::{Cadence, ProjectConfig, Role};
use crate::error::{CoreError, Result};
use crate::models::FeatureItem;
use crate::releases::Release;
use crate::scm::{RELEASE_PREFIX, SPIKE_PREFIX, SPRINT_PREFIX};
use crate::sprints::{Sprint, SprintState};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

/// The integration branch a releases-only project uses when it names none (Q5).
/// The prefix of the branch Claude Code makes for an agent's worktree (DEF-051).
pub const AGENT_BRANCH_PREFIX: &str = "worktree-agent-";

pub const DEFAULT_INTEGRATION_BRANCH: &str = "integration";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Topology {
    Trunk,
    Sprints,
    Releases,
    SprintsAndReleases,
}

/// Where production moves.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Production {
    IntegrateMerge,
    SprintClose,
    ReleaseCut,
}

/// Facts read from the code repository.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct BranchFacts {
    pub main: String,
    /// Local branch → tip.
    pub branches: BTreeMap<String, String>,
    /// Branches main already contains.
    pub merged_into_main: BTreeSet<String>,
    /// Sprint branches main does not contain, but whose every non-merge commit it has: bringing a
    /// release forward adds only merges, so such a sprint's work has shipped (DEF-059).
    pub work_in_main: BTreeSet<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct GitModel {
    pub topology: Topology,
    pub production: Production,
    /// `cadence.git_model`: whether the model drives branching, or only describes it.
    pub automated: bool,
    pub main: String,
    /// The releases topology's line.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub integration_branch: Option<String>,
    /// The current line; None with sprints on and no sprint running.
    pub line: Option<String>,
    pub item_patterns: Vec<String>,
    pub protected: Vec<String>,
}

pub fn topology(c: &Cadence) -> Topology {
    match (c.sprints, c.releases) {
        (false, false) => Topology::Trunk,
        (true, false) => Topology::Sprints,
        (false, true) => Topology::Releases,
        (true, true) => Topology::SprintsAndReleases,
    }
}

/// A sprint's branch.
pub fn sprint_branch(code: &str) -> String {
    format!("{SPRINT_PREFIX}{code}")
}

/// The model of a project, from its config, its sprints and what its repository holds.
pub fn derive(config: &ProjectConfig, sprints: &[Sprint], facts: &BranchFacts) -> GitModel {
    let c = &config.cadence;
    let topology = topology(c);
    let main = c
        .main_branch
        .clone()
        .filter(|m| !m.trim().is_empty())
        .unwrap_or_else(|| facts.main.clone());
    let integration_branch = (topology == Topology::Releases).then(|| {
        c.integration_branch
            .clone()
            .filter(|b| !b.trim().is_empty())
            .unwrap_or_else(|| DEFAULT_INTEGRATION_BRANCH.to_string())
    });
    let active = crate::sprints::active(sprints).map(|s| sprint_branch(&s.code));
    let line = match topology {
        Topology::Trunk => Some(main.clone()),
        Topology::Releases => integration_branch.clone(),
        Topology::Sprints | Topology::SprintsAndReleases => active,
    };
    let production = match topology {
        Topology::Trunk => Production::IntegrateMerge,
        Topology::Sprints => Production::SprintClose,
        Topology::Releases | Topology::SprintsAndReleases => Production::ReleaseCut,
    };
    let pattern = config.branch_pattern().to_string();
    let mut item_patterns = vec![pattern.clone()];
    item_patterns.extend(crate::scm::fix_twin(&pattern));
    item_patterns.push(format!("{SPIKE_PREFIX}*"));
    let automated = c.git_model;
    let mut protected = vec![main.clone()];
    if automated {
        protected.extend(integration_branch.clone());
        protected.push(format!("{SPRINT_PREFIX}*"));
        protected.push(format!("{RELEASE_PREFIX}*"));
    }
    GitModel {
        topology,
        production,
        automated,
        main,
        integration_branch,
        line,
        item_patterns,
        protected,
    }
}

/// The main branch: `cadence.main_branch` when set and not blank, else the repository's default
/// branch (DEF-063).
pub fn main_of(config: &ProjectConfig, repo: &Path) -> String {
    config
        .cadence
        .main_branch
        .clone()
        .filter(|m| !m.trim().is_empty())
        .unwrap_or_else(|| crate::coderepo::default_branch(repo))
}

/// The lines of the model among `branches`, in map order: main, the integration branch, every
/// sprint and release branch. By name, whatever the topology: a person can merge a line into an
/// item branch by hand under any model (DEF-063).
pub fn line_branches(
    config: &ProjectConfig,
    main: &str,
    branches: &BTreeMap<String, String>,
) -> Vec<String> {
    let integration = config
        .cadence
        .integration_branch
        .clone()
        .filter(|b| !b.trim().is_empty())
        .unwrap_or_else(|| DEFAULT_INTEGRATION_BRANCH.to_string());
    branches
        .keys()
        .filter(|b| {
            b.as_str() == main
                || **b == integration
                || b.starts_with(SPRINT_PREFIX)
                || b.starts_with(RELEASE_PREFIX)
        })
        .cloned()
        .collect()
}

/// The model and the facts it was derived from, for a project and its repository.
pub fn load(store: &Store, id: &str, repo: &Path) -> Result<(GitModel, BranchFacts)> {
    let config = store.load_meta(id)?.config;
    let sprints = crate::sprints::load(store, id)?;
    let main = main_of(&config, repo);
    let facts = crate::coderepo::branch_facts(repo, &main)?;
    Ok((derive(&config, &sprints, &facts), facts))
}

/// Who pushes the code repository: always the person, never kanbanr (FEAT-189 R-5).
pub const PUSHES: &str = "you";

/// A model in the words setup shows before it is applied (FEAT-194 R-2): where an item branches
/// from and merges into, where production moves, what kanbanr merges, and who pushes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ModelSummary {
    pub topology: Topology,
    /// Where finished items are merged: `sprint/<SP>` stands for the running sprint's branch.
    pub line: String,
    /// Where an item branch is made.
    pub branch_from: String,
    pub production_at: Production,
    /// The merges kanbanr makes in this model. They happen only when `automated` is on; off,
    /// kanbanr merges nothing and the model is a description.
    pub kanbanr_merges: Vec<String>,
    pub automated: bool,
    pub pushes: &'static str,
}

/// The summary of `model` (FEAT-194 R-2). The same function serves the preview and the applied
/// model, so what setup shows is what the board then follows.
pub fn summary(model: &GitModel) -> ModelSummary {
    let line = model.line.clone().unwrap_or_else(|| sprint_branch("<SP>"));
    let main = &model.main;
    let mut merges = vec![format!(
        "each item branch into {line} when the item enters the integrate stage (--no-ff, naming \
         the item)"
    )];
    match model.topology {
        Topology::Trunk => {}
        Topology::Sprints => merges.push(format!(
            "{line} into {main} when the sprint closes (a fast-forward, tagged with the sprint's \
             code)"
        )),
        Topology::Releases | Topology::SprintsAndReleases => merges.push(format!(
            "{RELEASE_PREFIX}<V> into {main} at the release's last stage (tagged <V>, a \
             fast-forward)"
        )),
    }
    if matches!(
        model.topology,
        Topology::Sprints | Topology::SprintsAndReleases
    ) {
        merges.push(format!(
            "{line} into each item branch carried into that sprint (a catch-up merge; a conflict \
             is reported for that item)"
        ));
    }
    ModelSummary {
        topology: model.topology,
        branch_from: line.clone(),
        line,
        production_at: model.production,
        kanbanr_merges: merges,
        automated: model.automated,
        pushes: PUSHES,
    }
}

/// The model a cadence would give, before it is applied (FEAT-194 R-2): `config` (the board's,
/// or [`ProjectConfig::default_for`] when there is no board) with `sprints_on` and `releases_on`
/// put into its cadence. Reads the repository's branches when there is one, so the preview names
/// the main the board will; with none, or none readable yet, main is `main`.
pub fn preview(
    mut config: ProjectConfig,
    sprints_on: Option<bool>,
    releases_on: Option<bool>,
    sprints: &[Sprint],
    repo: Option<&Path>,
) -> GitModel {
    let before = config.cadence.clone();
    if let Some(on) = sprints_on {
        config.cadence.sprints = on;
    }
    if let Some(on) = releases_on {
        config.cadence.releases = on;
    }
    // DEF-042: the preview follows what setup will do, so it says `automation: on`.
    config.cadence.git_model = before.git_model_after(&config.cadence, None);
    let main = config
        .cadence
        .main_branch
        .clone()
        .filter(|m| !m.trim().is_empty())
        .or_else(|| repo.map(crate::coderepo::default_branch))
        .unwrap_or_else(|| "main".to_string());
    let facts = repo
        .and_then(|r| crate::coderepo::branch_facts(r, &main).ok())
        .unwrap_or_else(|| BranchFacts {
            main: main.clone(),
            ..Default::default()
        });
    derive(&config, sprints, &facts)
}

/// `git model --json`'s body (FEAT-194 R-2): the summary's fields, and the model under `model`.
pub fn view(model: &GitModel) -> serde_json::Value {
    let mut out = serde_json::to_value(summary(model)).unwrap_or_default();
    out["model"] = serde_json::to_value(model).unwrap_or_default();
    out
}

/// The line an item integrates into: its release's branch when it is planned into an unshipped
/// release that has one (a fix during test), else the current line.
pub fn line_for(model: &GitModel, item: &FeatureItem, releases: &[Release]) -> Option<String> {
    if let Some(version) = item.release.as_deref()
        && let Some(r) = releases.iter().find(|r| r.version == version)
        && r.state != crate::releases::ReleaseState::Shipped
        && !r.branch.is_empty()
    {
        return Some(r.branch.clone());
    }
    model.line.clone()
}

/// Where an item's branch starts, and what has to exist first (FEAT-189, R-2).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct StartBase {
    /// The branch to branch from.
    pub base: String,
    /// The line has not been made yet: make it from `main` first.
    pub create_from_main: bool,
    /// Something the person should know, e.g. that integrating will need a sprint.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// Where `item` starts: its line (its release's branch for a fix during test), made from main if
/// it is not there yet; with sprints on and none running, the sprint base, and a note that
/// integrating needs a sprint (Q2).
pub fn start_base(
    model: &GitModel,
    facts: &BranchFacts,
    item: &FeatureItem,
    releases: &[Release],
    sprints: &[Sprint],
) -> StartBase {
    match line_for(model, item, releases) {
        Some(line) => StartBase {
            create_from_main: line != model.main && !facts.branches.contains_key(&line),
            base: line,
            note: None,
        },
        None => StartBase {
            base: sprint_base(sprints, facts),
            create_from_main: false,
            note: Some(
                "no sprint is running: the item can be built, but integrating it needs a sprint                  (`kanbanr sprint start <SP>`)"
                    .into(),
            ),
        },
    }
}

/// A sprint branch that exists and main does not yet contain.
fn unreleased(sprint: &Sprint, facts: &BranchFacts) -> Option<String> {
    let b = sprint_branch(&sprint.code);
    let shipped = facts.merged_into_main.contains(&b) || facts.work_in_main.contains(&b);
    (facts.branches.contains_key(&b) && !shipped).then_some(b)
}

/// Where `sprint/<SP>` is made: the latest sprint branch that has not shipped (main lacks some of
/// its work), else main — so a sprint builds on work that has not shipped.
pub fn sprint_base(sprints: &[Sprint], facts: &BranchFacts) -> String {
    sprints
        .iter()
        .rev()
        .find_map(|s| unreleased(s, facts))
        .unwrap_or_else(|| facts.main.clone())
}

/// Where `release/<V>` is made: the releases topology's integration branch; with sprints, the most
/// recently closed sprint that has not shipped (main lacks some of its work), else the active
/// sprint's branch; trunk, main.
pub fn release_base(model: &GitModel, sprints: &[Sprint], facts: &BranchFacts) -> String {
    match model.topology {
        Topology::Trunk => model.main.clone(),
        Topology::Releases => model
            .integration_branch
            .clone()
            .unwrap_or_else(|| model.main.clone()),
        Topology::Sprints | Topology::SprintsAndReleases => sprints
            .iter()
            .rev()
            .filter(|s| s.state == SprintState::Closed)
            .find_map(|s| unreleased(s, facts))
            .or_else(|| crate::sprints::active(sprints).map(|s| sprint_branch(&s.code)))
            .unwrap_or_else(|| model.main.clone()),
    }
}

/// Does `branch` take merges only?
pub fn is_protected(model: &GitModel, branch: &str) -> bool {
    model.protected.iter().any(|p| match p.strip_suffix('*') {
        Some(prefix) => branch.starts_with(prefix),
        None => p == branch,
    })
}

/// What the hooks say about a commit on a branch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LineVerdict {
    /// Not a line of integration: the item-branch rules apply.
    NotALine,
    Allowed,
    Refused(String),
}

/// A commit on `branch`: a line of integration takes only merges, and a merge must say which
/// items it brings — in a `Refs:` trailer, or `[no-ref] <why>` on the record (Q4). `message` is
/// None where it is not known yet (pre-commit); commit-msg passes it.
pub fn line_commit_verdict(
    model: &GitModel,
    branch: &str,
    merging: bool,
    message: Option<&str>,
) -> LineVerdict {
    if !is_protected(model, branch) {
        return LineVerdict::NotALine;
    }
    if !merging {
        return LineVerdict::Refused(format!(
            "{branch} is a line of integration: work belongs on an item branch (kanbanr start \
             <CODE>); it receives merges only"
        ));
    }
    let Some(message) = message else {
        return LineVerdict::Allowed;
    };
    if !crate::scm::parse_refs(message).is_empty() || crate::scm::escape_reason(message).is_some() {
        return LineVerdict::Allowed;
    }
    LineVerdict::Refused(format!(
        "a merge into {branch} must say which items it brings: Refs: kanbanr:<CODE> (or \
         `[no-ref] <why>`)"
    ))
}

/// Is an item at `status` integrated? At the integrate or release stage, or at an end that is not
/// a no-op.
pub fn is_integrated(config: &ProjectConfig, status: &str) -> bool {
    let roles = config.roles();
    roles.status(Role::Integrate) == Some(status)
        || roles.status(Role::Release) == Some(status)
        || (crate::graph::is_terminal_status(config, status) && !config.is_no_op(status))
}

/// Could work at `status` have been integrated? True where `is_integrated`; and, on a workflow
/// with no integrate role, true for a status after the build stage, because nothing says where
/// merging happens and the workflow's own order is the only evidence. Used where a false
/// "not integrated" is the cost of guessing wrong (git doctor's commit check).
pub fn may_be_integrated(config: &ProjectConfig, status: &str) -> bool {
    if is_integrated(config, status) {
        return true;
    }
    let roles = config.roles();
    if roles.status(Role::Integrate).is_some() {
        return false;
    }
    let position = |s: &str| config.statuses.iter().position(|x| x == s);
    let Some(at) = position(status) else {
        return false;
    };
    match roles.status(Role::Build) {
        Some(build) => position(build).is_some_and(|b| at > b),
        None => !config.is_no_op(status),
    }
}

/// Is an item at `status` finished (FEAT-191)? Done by the workflow's rule, or at the release-role
/// stage.
pub fn is_finished(config: &ProjectConfig, status: &str) -> bool {
    config.counts_as_done(status) || config.roles().status(Role::Release) == Some(status)
}

/// Is an item at `status` parked (FEAT-191)? A no-op status, or a status before the build stage —
/// work that has stopped, or never started.
pub fn is_parked(config: &ProjectConfig, status: &str) -> bool {
    if config.is_no_op(status) {
        return true;
    }
    let position = |s: &str| config.statuses.iter().position(|x| x == s);
    match (config.roles().status(Role::Build), position(status)) {
        (Some(build), Some(at)) => position(build).is_some_and(|b| at < b),
        _ => false,
    }
}

/// What starting a sprint did.
#[derive(Debug, Clone, Serialize)]
pub struct SprintStarted {
    pub sprint: Sprint,
    /// `(branch, base)` when a sprint branch was made; None when none was (automation off) or it
    /// already existed (`reused`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub branch: Option<(String, String)>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reused: Option<String>,
    /// Carried items brought up to date with the new sprint (FEAT-190).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub catch_up: Vec<CatchUp>,
    /// The sprint's old first day, when starting it moved its dates to today (DEF-041).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub moved_from: Option<String>,
}

/// Start a sprint, with its branch when the model is automated: preflight, then the branch, then
/// the board, taking the branch away again if the board step fails.
pub fn sprint_start(
    store: &Store,
    id: &str,
    code: &str,
    repo: Option<&Path>,
) -> Result<SprintStarted> {
    let config = store.load_meta(id)?.config;
    let first_day = crate::sprints::load(store, id)?
        .into_iter()
        .find(|s| s.code == code)
        .map(|s| s.start);
    let moved = |sprint: &Sprint| first_day.clone().filter(|old| *old != sprint.start);
    if !config.cadence.git_model {
        let sprint = crate::sprints::start(store, id, code)?;
        return Ok(SprintStarted {
            moved_from: moved(&sprint),
            sprint,
            branch: None,
            reused: None,
            catch_up: Vec::new(),
        });
    }
    let repo = repo.ok_or_else(|| {
        CoreError::Unsupported(format!(
            "starting {code} makes its branch, which needs the code repository: run it from the \
             project folder"
        ))
    })?;
    // Preflight the board before touching the repository.
    let sprints = crate::sprints::load(store, id)?;
    let sprint = sprints
        .iter()
        .find(|s| s.code == code)
        .ok_or_else(|| CoreError::Unsupported(format!("no sprint {code}")))?;
    if sprint.state == SprintState::Closed {
        return Err(CoreError::Unsupported(format!("{code} is already closed")));
    }
    if let Some(running) = crate::sprints::active(&sprints)
        && running.code != code
    {
        return Err(CoreError::Unsupported(format!(
            "{} is still active — close it first (`kanbanr sprint close {}`)",
            running.code, running.code
        )));
    }
    let (_, facts) = load(store, id, repo)?;
    let branch = sprint_branch(code);
    if facts.branches.contains_key(&branch) {
        let sprint = crate::sprints::start(store, id, code)?;
        return Ok(SprintStarted {
            moved_from: moved(&sprint),
            sprint,
            branch: None,
            reused: Some(branch),
            catch_up: catch_up(store, id, code, repo).unwrap_or_default(),
        });
    }
    let base = sprint_base(&sprints, &facts);
    crate::coderepo::create_branch_from(repo, &branch, &base)?;
    match crate::sprints::start(store, id, code) {
        Ok(sprint) => Ok(SprintStarted {
            moved_from: moved(&sprint),
            sprint,
            branch: Some((branch, base)),
            reused: None,
            catch_up: catch_up(store, id, code, repo).unwrap_or_default(),
        }),
        Err(e) => {
            let _ = crate::coderepo::delete_branch(repo, &branch);
            Err(e)
        }
    }
}

// ---- merges driven by the board (FEAT-190) ------------------------------------------------------

/// The local branches that name `code`, through the project's pattern or its `fix/` twin.
pub(crate) fn item_branches(
    config: &ProjectConfig,
    facts: &BranchFacts,
    code: &str,
) -> Vec<String> {
    facts
        .branches
        .keys()
        .filter(|b| {
            crate::scm::item_code_from_branch(config.branch_pattern(), b).as_deref() == Some(code)
        })
        .cloned()
        .collect()
}

/// A merge kanbanr made.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Merged {
    pub branch: String,
    pub into: String,
    pub sha: String,
    /// The line already held the branch: nothing was merged.
    pub already: bool,
}

/// A move, and the merge that integrating it made.
#[derive(Debug, Clone, Serialize)]
pub struct Moved {
    pub feature: FeatureItem,
    pub warnings: Vec<crate::readiness::Gap>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub merged: Option<Merged>,
    /// The item was integrated into `release/<V>`: the line lacks the fix until `kanbanr git
    /// forward <V>`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub forward_needed: Option<String>,
    /// What comes next when `forward_needed` is set: Claude's step, as [`forward_step`] words it
    /// (DEF-045).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub forward_next: Option<String>,
    /// The release the item was merged into was past its first stage, so it went back to it
    /// (DEF-031).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sent_back: Option<crate::releases::SentBack>,
    /// The release's draft notes were drafted again after the merge: the notes path (DEF-078).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub notes_redrafted: Option<String>,
    /// Something to know, e.g. that the item has no branch, so nothing was merged.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// The docs and items that name something the merged item changed and have not changed since
    /// (FTR-013): for the person to read, not a verdict. Nothing is written for them.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub drift: Vec<crate::docdrift::Flag>,
}

/// Move an item. With the git model on, a move that integrates it — into the integrate stage, or
/// past it — merges its branch into its line first, refusing before anything changes if the merge
/// would conflict (R-1, R-2). Preflight, then git, then the board, putting the line back if the
/// board step fails.
#[allow(clippy::too_many_arguments)]
pub fn move_item(
    store: &Store,
    id: &str,
    code: &str,
    to: &str,
    reason: Option<&str>,
    repo: Option<&Path>,
    by: &str,
    origin: &str,
) -> Result<Moved> {
    let project = store.load_meta(id)?;
    let config = &project.config;
    let feature = project.feature(code)?.clone();
    let integrates = config.cadence.git_model
        && !config.is_no_op(to)
        && !is_integrated(config, &feature.status)
        && is_integrated(config, to);
    let plain = |note: Option<String>| -> Result<Moved> {
        let (feature, warnings) =
            store.move_feature_gated_in_as(id, code, to, reason, repo, origin)?;
        Ok(Moved {
            feature,
            warnings,
            merged: None,
            forward_needed: None,
            forward_next: None,
            sent_back: None,
            notes_redrafted: None,
            note,
            drift: Vec::new(),
        })
    };
    if !integrates {
        return plain(None);
    }
    let repo = repo.ok_or_else(|| {
        CoreError::Unsupported(format!(
            "integrating {code} merges its branch: run it from the project folder"
        ))
    })?;
    // Preflight: nothing is written until every reason to refuse has been looked for.
    store.gate_preview_in(id, code, to, reason, Some(repo))?;
    let (model, facts) = load(store, id, repo)?;
    let branches = item_branches(config, &facts, code);
    let branch = match branches.as_slice() {
        [] => return plain(Some(format!("{code} has no branch: nothing merged"))),
        [one] => one.clone(),
        many => {
            return Err(CoreError::Unsupported(format!(
                "{code} has more than one branch ({}): keep one, then move it again",
                many.join(", ")
            )));
        }
    };
    let releases = crate::releases::load(store, id).unwrap_or_default();
    let line = line_for(&model, &feature, &releases).ok_or_else(|| {
        CoreError::Unsupported(format!(
            "no sprint is running, so {code} has no line to integrate into: start a sprint first \
             (`kanbanr sprint start <SP>`)"
        ))
    })?;
    // A release that is tagged and not shipped takes no change: refused before anything moves
    // (DEF-031).
    if line.starts_with(RELEASE_PREFIX) {
        crate::releases::open_for_merge(store, id, &line)?;
    }
    let make_line = !facts.branches.contains_key(&line);
    if make_line && line == model.main {
        return Err(CoreError::Unsupported(format!(
            "{line} does not exist in {}",
            repo.display()
        )));
    }
    let already = !make_line && crate::coderepo::is_ancestor(repo, &branch, &line);
    if !already {
        let into = if make_line {
            model.main.as_str()
        } else {
            line.as_str()
        };
        let preview = crate::coderepo::merge_preview(repo, into, &branch)?;
        if !preview.clean {
            return Err(CoreError::Unsupported(format!(
                "cannot integrate {code}: merging {branch} into {line} conflicts in: {}. Merge \
                 {line} into {branch}, resolve, commit, then move again.",
                preview.conflicts.join(", ")
            )));
        }
        if let Some(worktree) = crate::coderepo::worktree_of(repo, &line)
            && !crate::coderepo::is_clean(&worktree)
        {
            return Err(CoreError::Unsupported(format!(
                "{line} is checked out in {} with uncommitted changes: commit or stash them, then \
                 move again",
                worktree.display()
            )));
        }
    }

    // Git.
    if make_line {
        crate::coderepo::create_branch_from(repo, &line, &model.main)?;
    }
    let undo_line = |merged_from: Option<&str>| {
        if let Some(old) = merged_from {
            let _ = crate::coderepo::reset_branch_to(repo, &line, old);
        }
        if make_line {
            let _ = crate::coderepo::delete_branch(repo, &line);
        }
    };
    let (old, sha) = if already {
        (None, crate::coderepo::rev_parse(repo, &line)?)
    } else {
        let message = format!(
            "Merge {branch} into {line}\n\n{code}: {}\n\nRefs: kanbanr:{code}",
            feature.title
        );
        match crate::coderepo::merge_no_ff(repo, &line, &branch, &message) {
            Ok((old, new)) => (Some(old), new),
            Err(e) => {
                undo_line(None);
                return Err(e);
            }
        }
    };

    // Board.
    let (moved, warnings) =
        match store.move_feature_gated_in_as(id, code, to, reason, Some(repo), origin) {
            Ok(done) => done,
            Err(e) => {
                undo_line(old.as_deref());
                return Err(e);
            }
        };
    let forward_needed = line.strip_prefix(RELEASE_PREFIX).map(str::to_string);
    let forward_next = forward_needed.as_deref().map(|version| {
        forward_step(
            version,
            model.line.as_deref().unwrap_or("the line of integration"),
        )
    });
    // A real merge into a release past its first stage returns it there (DEF-031). The merge and
    // the move are done and consistent; if only the stage write fails, say how to finish it.
    let (mut sent_back, mut notes) = (None, Vec::new());
    // The merge commit goes on the move that integrated the item, so a position at the item
    // finds it once the branch is gone (FTR-004). The merge and the move are done: a failure
    // here is said, never an error.
    let mut moved = moved;
    if !already {
        match store.record_merge_commit(id, code, to, &sha) {
            Ok(()) => {
                if let Some(last) = moved.history.last_mut().filter(|t| t.to == to) {
                    last.merge_commit = sha.clone();
                }
            }
            Err(e) => notes.push(format!(
                "the merge commit was not recorded: {e}; positions find it by its Refs trailer"
            )),
        }
    }
    if let (Some(version), false) = (&forward_needed, already) {
        match crate::releases::send_back(store, id, version, code, by) {
            Ok(sent) => sent_back = sent,
            Err(e) => {
                let first = config.cadence.stages().first().cloned().unwrap_or_default();
                notes.push(format!(
                    "could not return {version} to {first}: {e}; do it with kanbanr release \
                     promote {version} {first} --reason \"{code} merged\""
                ));
            }
        }
    }
    // A real merge into a release drafts its untouched draft notes again (DEF-078). The merge and
    // the move are done: a failure here is said, never an error.
    let mut notes_redrafted = None;
    if let (Some(version), false) = (&forward_needed, already) {
        match crate::releases::redraft_notes(store, id, version, repo, code) {
            Ok(path) => notes_redrafted = path,
            Err(e) => {
                let first = config.cadence.stages().first().cloned().unwrap_or_default();
                notes.push(format!(
                    "the draft notes of {version} could not be drafted again: {e}; prepare it \
                     again with `kanbanr release promote {version} {first}`"
                ));
            }
        }
    }
    let note = (!notes.is_empty()).then(|| notes.join("; "));
    // What the merge brought in may be named by docs and items that did not change with it. A
    // failure to read the history is no reason to fail a move that is already done.
    let drift = crate::docdrift::flags_for_item(store, id, code, repo).unwrap_or_default();
    Ok(Moved {
        feature: moved,
        warnings,
        drift,
        merged: Some(Merged {
            branch,
            into: line,
            sha,
            already,
        }),
        forward_needed,
        forward_next,
        sent_back,
        notes_redrafted,
        note,
    })
}

/// Would this move merge a branch? A batch refuses those (they must run alone).
pub fn move_would_merge(config: &ProjectConfig, from: &str, to: &str) -> bool {
    config.cadence.git_model
        && !config.is_no_op(to)
        && !is_integrated(config, from)
        && is_integrated(config, to)
}

/// Would moving `feature` to `to` merge its branch into its own release's branch (DEF-077)? True
/// when the move integrates (`move_would_merge`), the item is planned into a release that is not
/// shipped, has a branch and is not tagged, and the item has a branch in `facts`. A move this
/// answers true for is the integration DEF-019's cut-wait reason does not cover.
pub fn integrates_into_release(
    config: &ProjectConfig,
    releases: &[crate::releases::Release],
    facts: Option<&BranchFacts>,
    feature: &FeatureItem,
    to: &str,
) -> bool {
    if !move_would_merge(config, &feature.status, to) {
        return false;
    }
    let Some(facts) = facts else {
        return false;
    };
    let Some(release) = feature
        .release
        .as_deref()
        .and_then(|v| releases.iter().find(|r| r.version == v))
    else {
        return false;
    };
    release.state != crate::releases::ReleaseState::Shipped
        && !release.branch.is_empty()
        && release.tagged_at.is_empty()
        && !item_branches(config, facts, &feature.code).is_empty()
}

/// What bringing a carried item's branch up to date did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "outcome", content = "detail", rename_all = "snake_case")]
pub enum CatchUpOutcome {
    Merged(String),
    UpToDate,
    Conflicts(Vec<String>),
    Skipped(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CatchUp {
    pub code: String,
    pub branch: String,
    pub outcome: CatchUpOutcome,
}

/// Bring the branches of the items carried into `sprint` up to date with `sprint/<SP>` (R-3): a
/// merge into each item branch, never a rebase, never a deletion. Each item is on its own; a
/// conflict is reported and leaves its branch as it was.
pub fn catch_up(store: &Store, id: &str, sprint: &str, repo: &Path) -> Result<Vec<CatchUp>> {
    let project = store.load_meta(id)?;
    let config = &project.config;
    let sprints = crate::sprints::load(store, id)?;
    let line = sprint_branch(sprint);
    let main = main_of(config, repo);
    let facts = crate::coderepo::branch_facts(repo, &main)?;
    if !facts.branches.contains_key(&line) {
        return Ok(Vec::new());
    }
    let mut codes: Vec<String> = sprints
        .iter()
        .filter(|s| s.state == SprintState::Closed)
        .flat_map(|s| s.carried.iter())
        .filter(|c| c.to == sprint)
        .map(|c| c.code.clone())
        .collect();
    codes.sort();
    codes.dedup();
    let mut out = Vec::new();
    for code in codes {
        let Ok(feature) = project.feature(&code) else {
            continue;
        };
        if is_integrated(config, &feature.status) {
            continue;
        }
        let branches = item_branches(config, &facts, &code);
        let (branch, outcome) = match branches.as_slice() {
            [] => continue,
            [one] => (one.clone(), catch_up_one(repo, &code, one, &line)),
            many => (
                many.join(", "),
                CatchUpOutcome::Skipped("more than one branch".into()),
            ),
        };
        out.push(CatchUp {
            code,
            branch,
            outcome,
        });
    }
    Ok(out)
}

fn catch_up_one(repo: &Path, code: &str, branch: &str, line: &str) -> CatchUpOutcome {
    if crate::coderepo::is_ancestor(repo, line, branch) {
        return CatchUpOutcome::UpToDate;
    }
    if let Some(worktree) = crate::coderepo::worktree_of(repo, branch)
        && !crate::coderepo::is_clean(&worktree)
    {
        return CatchUpOutcome::Skipped("uncommitted changes".into());
    }
    match crate::coderepo::merge_preview(repo, branch, line) {
        Ok(p) if !p.clean => return CatchUpOutcome::Conflicts(p.conflicts),
        Err(e) => return CatchUpOutcome::Skipped(e.to_string()),
        Ok(_) => {}
    }
    let message = format!("Merge {line} into {branch}\n\nRefs: kanbanr:{code}");
    match crate::coderepo::merge_no_ff(repo, branch, line, &message) {
        Ok((_, new)) => CatchUpOutcome::Merged(new),
        Err(e) => CatchUpOutcome::Skipped(e.to_string()),
    }
}

/// What closing a sprint did.
#[derive(Debug, Clone, Serialize)]
pub struct SprintClosed {
    pub sprint: Sprint,
    /// The tag made at the sprint's tip when its close moved production (sprints topology).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tagged: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub catch_up: Vec<CatchUp>,
}

/// Close a sprint. In the sprints topology with the model on, the close is production: main
/// fast-forwards to `sprint/<SP>`, tagged with the sprint's code (Q4) — refused before anything
/// changes if main has commits the sprint lacks. Then carried items catch up with the sprint they
/// went to, when its branch exists.
pub fn sprint_close(
    store: &Store,
    id: &str,
    code: &str,
    carry_to: Option<&str>,
    repo: Option<&Path>,
) -> Result<SprintClosed> {
    let config = store.load_meta(id)?.config;
    let automated = config.cadence.git_model;
    let line = sprint_branch(code);
    let mut tagged = None;
    let sprint = match repo {
        Some(repo)
            if automated
                && topology(&config.cadence) == Topology::Sprints
                && crate::coderepo::branch_exists(repo, &line) =>
        {
            let sprints = crate::sprints::load(store, id)?;
            match sprints.iter().find(|s| s.code == code) {
                None => return Err(CoreError::Unsupported(format!("no sprint {code}"))),
                Some(s) if s.state == SprintState::Closed => {
                    return Err(CoreError::Unsupported(format!("{code} is already closed")));
                }
                Some(_) => {}
            }
            let main = main_of(&config, repo);
            if !crate::coderepo::is_ancestor(repo, &main, &line) {
                return Err(CoreError::Unsupported(format!(
                    "main has commits {line} lacks, so closing {code} cannot fast-forward it: merge \
                     {main} into {line}, then close again"
                )));
            }
            if crate::coderepo::tag_exists(repo, code) {
                return Err(CoreError::Unsupported(format!(
                    "the tag {code} already exists — nothing was changed"
                )));
            }
            if let Some(worktree) = crate::coderepo::worktree_of(repo, &main)
                && !crate::coderepo::is_clean(&worktree)
            {
                return Err(CoreError::Unsupported(format!(
                    "{main} is checked out in {} with uncommitted changes: commit or stash them \
                     first",
                    worktree.display()
                )));
            }
            // Read before the fast-forward: the tip the sprint closed at (FTR-004).
            let closed_commit = crate::coderepo::rev_parse(repo, &line).ok();
            crate::coderepo::create_tag(repo, code, &line, &format!("sprint {code}"))?;
            let old = match crate::coderepo::fast_forward(repo, &main, &line) {
                Ok(old) => old,
                Err(e) => {
                    let _ = crate::coderepo::delete_tag(repo, code);
                    return Err(e);
                }
            };
            match crate::sprints::close_at(store, id, code, carry_to, closed_commit.as_deref()) {
                Ok(sprint) => {
                    tagged = Some(code.to_string());
                    sprint
                }
                Err(e) => {
                    let _ = crate::coderepo::reset_branch_to(repo, &main, &old);
                    let _ = crate::coderepo::delete_tag(repo, code);
                    return Err(e);
                }
            }
        }
        _ => {
            // Not automated, but the branch is there: its tip is still the sprint's closing
            // commit (FTR-004).
            let closed_commit = repo
                .filter(|repo| crate::coderepo::branch_exists(repo, &line))
                .and_then(|repo| crate::coderepo::rev_parse(repo, &line).ok());
            crate::sprints::close_at(store, id, code, carry_to, closed_commit.as_deref())?
        }
    };
    let catch_up = match (repo, carry_to.map(str::trim)) {
        (Some(repo), Some(next)) if automated && !next.is_empty() && next != "backlog" => {
            catch_up(store, id, next, repo).unwrap_or_default()
        }
        _ => Vec::new(),
    };
    Ok(SprintClosed {
        sprint,
        tagged,
        catch_up,
    })
}

/// What a forward merge did.
#[derive(Debug, Clone, Serialize)]
pub struct Forwarded {
    pub from: String,
    pub into: String,
    /// The merge commit; None when the line already had everything.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sha: Option<String>,
    pub refs: Vec<String>,
}

/// What comes next when `line` lacks commits of `release/<version>` (DEF-045): Claude's step,
/// named as such, and that it is a local merge with nothing pushed.
pub fn forward_step(version: &str, line: &str) -> String {
    format!(
        "next, for the agent: bring release/{version} into {line} with `kanbanr git forward {version}` \
         — a local merge, nothing is pushed; a conflict stops it with nothing changed"
    )
}

/// Merge a release's fixes forward into the current line (R-4), naming in `Refs:` every item the
/// release's own commits name. Asked for, never automatic (Q1).
pub fn forward(store: &Store, id: &str, version: &str, repo: &Path) -> Result<Forwarded> {
    let releases = crate::releases::load(store, id)?;
    let release = releases
        .iter()
        .find(|r| r.version == version)
        .ok_or_else(|| CoreError::Unsupported(format!("no release {version}")))?;
    if release.branch.is_empty() {
        return Err(CoreError::Unsupported(format!(
            "{version} has no branch yet: it is made when the release reaches its first stage"
        )));
    }
    let from = release.branch.clone();
    let (model, _) = load(store, id, repo)?;
    let into = model.line.clone().ok_or_else(|| {
        CoreError::Unsupported("no sprint is running, so there is no line to forward into".into())
    })?;
    let commits = crate::coderepo::commits_between(repo, &into, &from)?;
    if commits.is_empty() {
        return Ok(Forwarded {
            from,
            into,
            sha: None,
            refs: Vec::new(),
        });
    }
    let preview = crate::coderepo::merge_preview(repo, &into, &from)?;
    if !preview.clean {
        return Err(CoreError::Unsupported(format!(
            "merging {from} forward into {into} conflicts in: {}; nothing was changed. Merge it by hand with a Refs: \
             trailer naming the items, resolving those files",
            preview.conflicts.join(", ")
        )));
    }
    let mut refs: Vec<String> = commits
        .iter()
        .flat_map(|c| crate::scm::parse_refs(&c.message))
        .map(|r| format!("kanbanr:{}", r.code()))
        .collect();
    refs.sort();
    refs.dedup();
    let trailer = if refs.is_empty() {
        format!("[no-ref] forward merge of {from}")
    } else {
        format!("Refs: {}", refs.join(", "))
    };
    let message = format!("Merge {from} forward into {into}\n\n{trailer}");
    let (_, sha) = crate::coderepo::merge_no_ff(repo, &into, &from, &message)?;
    Ok(Forwarded {
        from,
        into,
        sha: Some(sha),
        refs,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(sprints: bool, releases: bool) -> ProjectConfig {
        let mut c = ProjectConfig::default_for("p");
        c.cadence.sprints = sprints;
        c.cadence.releases = releases;
        c.cadence.git_model = true;
        c
    }

    /// DEF-063 R-1: the lines of the model that exist, by name.
    #[test]
    fn line_branches_names_main_integration_sprints_and_releases_that_exist() {
        let map = |names: &[&str]| -> BTreeMap<String, String> {
            names.iter().map(|b| (b.to_string(), "0".into())).collect()
        };
        let all = map(&[
            "main",
            "develop",
            "integration",
            "sprint/SP-001",
            "release/v0.1.0",
            "feat/FEAT-001-x",
        ]);
        let mut c = ProjectConfig::default_for("p");
        assert_eq!(
            line_branches(&c, "main", &all),
            ["integration", "main", "release/v0.1.0", "sprint/SP-001"]
        );
        c.cadence.integration_branch = Some("develop".into());
        assert_eq!(
            line_branches(&c, "main", &all),
            ["develop", "main", "release/v0.1.0", "sprint/SP-001"]
        );
        assert_eq!(
            line_branches(&c, "main", &map(&["feat/A", "sprint/SP-001"])),
            ["sprint/SP-001"]
        );
        assert!(line_branches(&c, "main", &BTreeMap::new()).is_empty());
    }

    fn sprint(code: &str, state: SprintState) -> Sprint {
        Sprint {
            code: code.into(),
            state,
            ..Default::default()
        }
    }

    fn facts(branches: &[&str], merged: &[&str]) -> BranchFacts {
        BranchFacts {
            main: "main".into(),
            branches: branches
                .iter()
                .map(|b| (b.to_string(), "0".repeat(40)))
                .collect(),
            merged_into_main: merged.iter().map(|b| b.to_string()).collect(),
            work_in_main: Default::default(),
        }
    }

    /// DEF-059 R-1: a closed sprint whose work main has (only a release brought forward is
    /// missing) is skipped: the release and the next sprint come from the active sprint.
    #[test]
    fn release_base_skips_a_closed_sprint_whose_work_shipped() {
        let sprints = [
            sprint("SP-001", SprintState::Closed),
            sprint("SP-002", SprintState::Active),
        ];
        let mut f = facts(&["main", "sprint/SP-001", "sprint/SP-002"], &["main"]);
        f.work_in_main.insert("sprint/SP-001".into());
        let model = derive(&config(true, true), &sprints, &f);
        assert_eq!(release_base(&model, &sprints, &f), "sprint/SP-002");
        assert_eq!(sprint_base(&sprints, &f), "sprint/SP-002");
    }

    /// DEF-059 R-2: a closed sprint with work main lacks is still where the release comes from.
    #[test]
    fn release_base_keeps_a_closed_sprint_with_unshipped_work() {
        let sprints = [
            sprint("SP-001", SprintState::Closed),
            sprint("SP-002", SprintState::Active),
        ];
        let f = facts(&["main", "sprint/SP-001", "sprint/SP-002"], &["main"]);
        let model = derive(&config(true, true), &sprints, &f);
        assert_eq!(release_base(&model, &sprints, &f), "sprint/SP-001");
    }

    /// FEAT-189 R-1: the four cadences give their topology, line, production and protected
    /// branches; a sprint builds on the sprint that has not shipped; a release branches from the
    /// line its topology says.
    #[test]
    fn git_model_follows_cadence() {
        let f = facts(&["main"], &["main"]);
        let running = [sprint("SP-001", SprintState::Active)];

        let trunk = derive(&config(false, false), &[], &f);
        assert_eq!(trunk.topology, Topology::Trunk);
        assert_eq!(trunk.line.as_deref(), Some("main"));
        assert_eq!(trunk.production, Production::IntegrateMerge);

        let sprints = derive(&config(true, false), &running, &f);
        assert_eq!(sprints.topology, Topology::Sprints);
        assert_eq!(sprints.line.as_deref(), Some("sprint/SP-001"));
        assert_eq!(sprints.production, Production::SprintClose);
        assert_eq!(
            derive(&config(true, false), &[], &f).line,
            None,
            "no sprint running"
        );

        let releases = derive(&config(false, true), &[], &f);
        assert_eq!(releases.topology, Topology::Releases);
        assert_eq!(releases.line.as_deref(), Some("integration"));
        assert_eq!(releases.production, Production::ReleaseCut);
        assert!(is_protected(&releases, "integration"));
        assert!(is_protected(&releases, "release/1.0.0"));
        assert!(is_protected(&releases, "main"));
        assert!(!is_protected(&releases, "feat/FEAT-001-x"));

        let both = derive(&config(true, true), &running, &f);
        assert_eq!(both.topology, Topology::SprintsAndReleases);
        assert_eq!(both.line.as_deref(), Some("sprint/SP-001"));
        assert_eq!(both.production, Production::ReleaseCut);
        assert!(is_protected(&both, "sprint/SP-002"));

        // Off, the model describes but protects only main.
        let mut off = config(true, true);
        off.cadence.git_model = false;
        let described = derive(&off, &running, &f);
        assert!(!described.automated);
        assert!(!is_protected(&described, "sprint/SP-001"));
        assert!(is_protected(&described, "main"));

        // sprint_base: the unshipped sprint; once main has it, main.
        let history = [
            sprint("SP-001", SprintState::Closed),
            sprint("SP-002", SprintState::Planned),
        ];
        assert_eq!(
            sprint_base(&history, &facts(&["main", "sprint/SP-001"], &["main"])),
            "sprint/SP-001"
        );
        assert_eq!(
            sprint_base(
                &history,
                &facts(&["main", "sprint/SP-001"], &["main", "sprint/SP-001"])
            ),
            "main"
        );
        assert_eq!(sprint_base(&[], &f), "main");

        // release_base per topology.
        assert_eq!(release_base(&trunk, &[], &f), "main");
        assert_eq!(release_base(&releases, &[], &f), "integration");
        let closed = [
            sprint("SP-001", SprintState::Closed),
            sprint("SP-002", SprintState::Active),
        ];
        let model = derive(&config(true, true), &closed, &f);
        assert_eq!(
            release_base(
                &model,
                &closed,
                &facts(&["main", "sprint/SP-001", "sprint/SP-002"], &["main"])
            ),
            "sprint/SP-001",
            "the closed sprint that has not shipped"
        );
        assert_eq!(
            release_base(
                &model,
                &closed,
                &facts(
                    &["main", "sprint/SP-001", "sprint/SP-002"],
                    &["main", "sprint/SP-001"]
                )
            ),
            "sprint/SP-002",
            "else the active sprint's"
        );
    }

    #[test]
    fn line_commit_verdicts() {
        let model = derive(
            &config(true, false),
            &[sprint("SP-001", SprintState::Active)],
            &facts(&["main"], &[]),
        );
        assert_eq!(
            line_commit_verdict(&model, "feat/FEAT-001-x", false, None),
            LineVerdict::NotALine
        );
        assert!(matches!(
            line_commit_verdict(&model, "sprint/SP-001", false, None),
            LineVerdict::Refused(_)
        ));
        assert_eq!(
            line_commit_verdict(&model, "sprint/SP-001", true, None),
            LineVerdict::Allowed,
            "pre-commit does not know the message yet"
        );
        assert_eq!(
            line_commit_verdict(
                &model,
                "main",
                true,
                Some("Merge FEAT-001\n\nRefs: kanbanr:FEAT-001\n")
            ),
            LineVerdict::Allowed
        );
        assert_eq!(
            line_commit_verdict(
                &model,
                "main",
                true,
                Some("x\n\n[no-ref] hotfix, item filed after")
            ),
            LineVerdict::Allowed
        );
        assert!(matches!(
            line_commit_verdict(&model, "main", true, Some("Merge branch 'feat/FEAT-001-x'")),
            LineVerdict::Refused(_)
        ));
    }

    /// FEAT-189 R-5: kanbanr never pushes. The code repository wrapper refuses, and nothing here
    /// or there passes `push` to git.
    #[test]
    fn git_model_never_pushes() {
        let dir = std::env::temp_dir().join(format!("kanbanr-nopush-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let err = crate::coderepo::git(&dir, &["push", "origin", "main"])
            .unwrap_err()
            .to_string();
        assert!(err.contains("never pushes"), "{err}");
        for (name, source) in [
            ("coderepo.rs", include_str!("coderepo.rs")),
            ("gitmodel.rs", include_str!("gitmodel.rs")),
        ] {
            // The code, not its tests: the test above passes it on purpose, to see it refused.
            let code = source.split("#[cfg(test)]").next().unwrap_or(source);
            let call = concat!("[\"pu", "sh\"");
            assert!(!code.contains(call), "{name} passes push to git");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// DEF-012 R-3: a declared integrate role decides what is integrated; with none declared, a
    /// status after the build stage may be.
    #[test]
    fn a_declared_integrate_role_decides_what_is_integrated() {
        let gate = |role: &str| crate::config::Gate {
            roles: vec![role.into()],
            ..Default::default()
        };
        // Deferred, Planned, Scheduled, Completed, ...: build at Planned.
        let mut c = ProjectConfig::default_for("p");
        c.gates.insert("Planned".into(), gate("build"));
        assert!(c.roles().status(Role::Integrate).is_none());
        assert!(may_be_integrated(&c, "Scheduled"));
        assert!(!may_be_integrated(&c, "Planned"));
        assert!(!may_be_integrated(&c, "Deferred"));
        assert!(!may_be_integrated(&c, "Nowhere"));

        c.gates.insert("Completed".into(), gate("integrate"));
        assert!(may_be_integrated(&c, "Completed"));
        assert!(!may_be_integrated(&c, "Scheduled"));
        assert!(!may_be_integrated(&c, "Planned"));
    }

    /// DEF-046 R-2: with the repository, a move into the integrate stage after the branch moved on
    /// from a docs-folded sign-off is refused, and passes once it is signed again.
    #[test]
    fn a_move_after_the_branch_moves_on_needs_docs_folded_again() {
        let dir = std::env::temp_dir().join(format!("kanbanr-gm-lapse-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let store = Store::new(dir.clone());
        store
            .init_project("demo", ProjectConfig::default_for("demo"))
            .unwrap();
        store
            .add_milestone("demo", "M", "", vec![], Some("M".into()))
            .unwrap();
        let mut cadence = store.load("demo").unwrap().config.cadence;
        cadence.git_model = true;
        cadence.sprints = false;
        cadence.releases = false;
        store.set_cadence("demo", None, cadence).unwrap();
        crate::charter::save(
            &store,
            "demo",
            &crate::charter::Charter {
                purpose: "p".into(),
                ..Default::default()
            },
        )
        .unwrap();
        let gate = crate::config::Gate {
            signoffs: vec!["docs-folded".into()],
            ..Default::default()
        };
        store
            .set_gates("demo", [("Completed".to_string(), gate)].into())
            .unwrap();
        let f = store
            .add_feature("demo", "Lapse", "# x", "M", None)
            .unwrap();
        let code = f.code.clone();
        store
            .set_feature_definition(
                "demo",
                &code,
                Some(crate::models::FeatureDefinition {
                    statement: "s".into(),
                    ..Default::default()
                }),
            )
            .unwrap();
        store.approve_feature("demo", &code, "Ada").unwrap();
        store.move_feature("demo", &code, "Scheduled").unwrap();
        let list = store.add_todo_list("demo", &code, "work", None).unwrap();
        store
            .add_task(
                "demo",
                &code,
                &list.code,
                "one",
                None,
                &crate::store::TaskFields::default(),
            )
            .unwrap();
        store
            .set_task_state(
                "demo",
                &code,
                &list.code,
                "T1",
                crate::models::TaskState::Completed,
            )
            .unwrap();
        let repo = crate::coderepo::tests::scratch_repo("gm-lapse");
        let branch = crate::scm::branch_for(
            store.load("demo").unwrap().config.branch_pattern(),
            &code,
            &f.title,
        );
        crate::coderepo::git(&repo, &["checkout", "-q", "-b", &branch]).unwrap();
        crate::coderepo::tests::commit_file(&repo, "a.rs", "v1\n", "work");
        let sign = || {
            crate::dispatch::dispatch_in(
                &store,
                "POST",
                &format!("/projects/demo/features/{code}/signoff/docs-folded"),
                Some(&serde_json::json!({"by": "Ada L"})),
                Some(&repo),
            )
            .unwrap()
        };
        sign();
        assert_eq!(
            store.load("demo").unwrap().feature(&code).unwrap().status,
            "Scheduled"
        );
        crate::coderepo::tests::commit_file(&repo, "a.rs", "v2\n", "after the sign-off");

        let err = move_item(
            &store,
            "demo",
            &code,
            "Completed",
            None,
            Some(&repo),
            "Ada",
            "",
        )
        .unwrap_err()
        .to_string();
        assert!(err.contains("sign-off 'docs-folded' lapsed"), "{err}");
        assert!(err.contains(&branch), "{err}");
        assert_eq!(
            store.load("demo").unwrap().feature(&code).unwrap().status,
            "Scheduled"
        );

        sign();
        let moved = move_item(
            &store,
            "demo",
            &code,
            "Completed",
            None,
            Some(&repo),
            "Ada",
            "",
        )
        .unwrap();
        assert_eq!(moved.feature.status, "Completed");
        assert!(moved.merged.is_some());
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&repo);
    }

    /// A git-model project whose item sits in Scheduled, finished and on its branch, with the
    /// `docs-folded` sign-off required to complete and not given: the move to Completed integrates.
    fn gated_integrating(tag: &str) -> (Store, std::path::PathBuf, std::path::PathBuf, String) {
        let dir = std::env::temp_dir().join(format!("kanbanr-gm-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let store = Store::new(dir.clone());
        store
            .init_project("demo", ProjectConfig::default_for("demo"))
            .unwrap();
        store
            .add_milestone("demo", "M", "", vec![], Some("M".into()))
            .unwrap();
        let mut cadence = store.load("demo").unwrap().config.cadence;
        cadence.git_model = true;
        cadence.sprints = false;
        cadence.releases = false;
        store.set_cadence("demo", None, cadence).unwrap();
        crate::charter::save(
            &store,
            "demo",
            &crate::charter::Charter {
                purpose: "p".into(),
                ..Default::default()
            },
        )
        .unwrap();
        let gate = crate::config::Gate {
            signoffs: vec!["docs-folded".into()],
            ..Default::default()
        };
        store
            .set_gates("demo", [("Completed".to_string(), gate)].into())
            .unwrap();
        let f = store
            .add_feature("demo", "Gated", "# x", "M", None)
            .unwrap();
        let code = f.code.clone();
        store
            .set_feature_definition(
                "demo",
                &code,
                Some(crate::models::FeatureDefinition {
                    statement: "s".into(),
                    ..Default::default()
                }),
            )
            .unwrap();
        store.approve_feature("demo", &code, "Ada").unwrap();
        store.move_feature("demo", &code, "Scheduled").unwrap();
        let list = store.add_todo_list("demo", &code, "work", None).unwrap();
        store
            .add_task(
                "demo",
                &code,
                &list.code,
                "one",
                None,
                &crate::store::TaskFields::default(),
            )
            .unwrap();
        store
            .set_task_state(
                "demo",
                &code,
                &list.code,
                "T1",
                crate::models::TaskState::Completed,
            )
            .unwrap();
        let repo = crate::coderepo::tests::scratch_repo(tag);
        let branch = crate::scm::branch_for(
            store.load("demo").unwrap().config.branch_pattern(),
            &code,
            &f.title,
        );
        crate::coderepo::git(&repo, &["checkout", "-q", "-b", &branch]).unwrap();
        crate::coderepo::tests::commit_file(&repo, "a.rs", "v1\n", "work");
        (store, dir, repo, code)
    }

    /// DEF-054 R-1: an override made through a git-model move (the merge) records its origin, so it
    /// waits on the Review page for the person to ratify and the item does not ship until then.
    #[test]
    fn git_model_override_waits_for_ratification() {
        let (store, dir, repo, code) = gated_integrating("gm-ovr");
        let moved = move_item(
            &store,
            "demo",
            &code,
            "Completed",
            Some("the sign-off is not needed here"),
            Some(&repo),
            "Claude",
            "conversation",
        )
        .unwrap();
        assert_eq!(moved.feature.status, "Completed");
        assert!(moved.merged.is_some());
        let project = store.load("demo").unwrap();
        let f = project.feature(&code).unwrap();
        let last = f.history.last().unwrap();
        assert_eq!(last.origin, "conversation");
        assert_eq!(crate::readiness::open_overrides(f).len(), 1);
        let charter = crate::charter::load(&store, "demo").unwrap();
        let why =
            crate::releases::ship_to(&project, &charter, &crate::readiness::Context::default(), f)
                .unwrap_err();
        assert!(why.contains("ratify"), "{why}");
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&repo);
    }

    /// DEF-054 R-1: a git-model move that integrates records the origin it was given. The store
    /// records an origin only on an override (a plain move leaves it empty), so this is an override
    /// by a delegated agent: its origin is kept, and a person's own (empty origin) override is not
    /// held for ratification.
    #[test]
    fn git_model_move_records_its_origin() {
        let (store, dir, repo, code) = gated_integrating("gm-origin");
        let moved = move_item(
            &store,
            "demo",
            &code,
            "Completed",
            Some("the sign-off is not needed here"),
            Some(&repo),
            "Claude",
            "delegated",
        )
        .unwrap();
        assert!(moved.merged.is_some());
        let project = store.load("demo").unwrap();
        let f = project.feature(&code).unwrap();
        assert_eq!(f.history.last().unwrap().origin, "delegated");
        assert_eq!(crate::readiness::open_overrides(f).len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&repo);

        let (store, dir, repo, code) = gated_integrating("gm-origin-own");
        move_item(
            &store,
            "demo",
            &code,
            "Completed",
            Some("the sign-off is not needed here"),
            Some(&repo),
            "Ada",
            "",
        )
        .unwrap();
        let project = store.load("demo").unwrap();
        let f = project.feature(&code).unwrap();
        assert_eq!(f.history.last().unwrap().origin, "");
        assert!(crate::readiness::open_overrides(f).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&repo);
    }

    /// FTR-004 R-5: the move that integrates an item records its merge commit on the transition it
    /// appends, and the item answers it; a move whose branch the line already held merged nothing
    /// and records nothing.
    #[test]
    fn integrating_an_item_records_its_merge_commit_on_the_transition() {
        let (store, dir, repo, code) = gated_integrating("ftr004-merge");
        // path-compare: ok, the L-41 guard: the scratch folder is built from the same unresolved temp_dir()
        assert!(store.data_dir().starts_with(std::env::temp_dir()));
        let moved = move_item(
            &store,
            "demo",
            &code,
            "Completed",
            Some("the sign-off is not needed here"),
            Some(&repo),
            "Ada",
            "",
        )
        .unwrap();
        let merged = moved.merged.clone().unwrap();
        assert!(!merged.already);
        assert_eq!(
            merged.sha,
            crate::coderepo::rev_parse(&repo, "main").unwrap()
        );
        assert_eq!(moved.feature.merge_commit(), Some(merged.sha.as_str()));
        assert!(moved.note.is_none(), "{:?}", moved.note);
        let project = store.load("demo").unwrap();
        let f = project.feature(&code).unwrap();
        let last = f.history.last().unwrap();
        assert_eq!(last.to, "Completed");
        assert_eq!(last.merge_commit, merged.sha);
        assert_eq!(f.merge_commit(), Some(merged.sha.as_str()));
        // Only the integrating move carries it.
        assert!(
            f.history[..f.history.len() - 1]
                .iter()
                .all(|t| t.merge_commit.is_empty())
        );
        // Recorded once: a second record is refused and changes nothing.
        assert!(
            store
                .record_merge_commit("demo", &code, "Completed", "0".repeat(40).as_str())
                .is_err()
        );
        assert_eq!(
            store
                .load("demo")
                .unwrap()
                .feature(&code)
                .unwrap()
                .merge_commit(),
            Some(merged.sha.as_str())
        );
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&repo);

        // The line already holds the branch: nothing merged, nothing recorded.
        let (store, dir, repo, code) = gated_integrating("ftr004-already");
        let branch = crate::coderepo::current_branch(&repo).unwrap();
        crate::coderepo::git(&repo, &["checkout", "-q", "main"]).unwrap();
        crate::coderepo::git(&repo, &["merge", "-q", "--ff-only", &branch]).unwrap();
        let moved = move_item(
            &store,
            "demo",
            &code,
            "Completed",
            Some("the sign-off is not needed here"),
            Some(&repo),
            "Ada",
            "",
        )
        .unwrap();
        assert!(moved.merged.as_ref().unwrap().already);
        assert_eq!(moved.feature.merge_commit(), None);
        let project = store.load("demo").unwrap();
        let f = project.feature(&code).unwrap();
        assert_eq!(f.history.last().unwrap().to, "Completed");
        assert_eq!(f.merge_commit(), None);
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&repo);
    }

    /// A project with sprints on (git model as given) and SP-001 running, with `sprint/SP-001`
    /// one commit ahead of main and checked out.
    fn running_sprint(
        tag: &str,
        git_model: bool,
    ) -> (Store, std::path::PathBuf, std::path::PathBuf) {
        let dir = std::env::temp_dir().join(format!("kanbanr-gm-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let store = Store::new(dir.clone());
        // path-compare: ok, the L-41 guard: the scratch folder is built from the same unresolved temp_dir()
        assert!(store.data_dir().starts_with(std::env::temp_dir()));
        store
            .init_project("demo", ProjectConfig::default_for("demo"))
            .unwrap();
        let mut cadence = store.load("demo").unwrap().config.cadence;
        cadence.git_model = git_model;
        cadence.sprints = true;
        cadence.releases = false;
        store.set_cadence("demo", None, cadence).unwrap();
        let today = crate::gantt::fmt_date(crate::sprints::today());
        let sprint =
            crate::sprints::add(&store, "demo", &today, Some(14), "g", None, "", None, None)
                .unwrap();
        assert_eq!(sprint.code, "SP-001");
        crate::sprints::start(&store, "demo", "SP-001").unwrap();
        let repo = crate::coderepo::tests::scratch_repo(tag);
        crate::coderepo::git(&repo, &["checkout", "-q", "-b", "sprint/SP-001"]).unwrap();
        crate::coderepo::tests::commit_file(&repo, "a.rs", "v1\n", "sprint work");
        (store, dir, repo)
    }

    /// FTR-004 R-5: closing a sprint records the tip of `sprint/<SP>` as its closing commit, both
    /// when the git model closes it (tag and fast-forward) and when it only closes the record; a
    /// key this version does not know survives the load and save the close makes (FEAT-151).
    #[test]
    fn closing_a_sprint_records_its_closing_commit() {
        // Automated: the tip read before main is fast-forwarded to it.
        let (store, dir, repo) = running_sprint("ftr004-close-auto", true);
        let tip = crate::coderepo::rev_parse(&repo, "sprint/SP-001").unwrap();
        let file = store.project_dir("demo").join("sprints.yaml");
        let text = std::fs::read_to_string(&file).unwrap();
        let marked = text.replacen(
            "code: SP-001",
            "code: SP-001\n  from_a_newer_kanbanr: kept",
            1,
        );
        assert_ne!(marked, text);
        std::fs::write(&file, marked).unwrap();
        let closed = sprint_close(&store, "demo", "SP-001", None, Some(&repo)).unwrap();
        assert_eq!(closed.tagged.as_deref(), Some("SP-001"));
        assert_eq!(closed.sprint.closed_commit, tip);
        assert_eq!(crate::coderepo::rev_parse(&repo, "main").unwrap(), tip);
        let stored = crate::sprints::load(&store, "demo").unwrap();
        assert_eq!(stored[0].closed_commit, tip);
        assert_eq!(
            stored[0].extra.get("from_a_newer_kanbanr"),
            Some(&serde_json::json!("kept"))
        );
        assert!(
            std::fs::read_to_string(&file)
                .unwrap()
                .contains("from_a_newer_kanbanr: kept")
        );
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&repo);

        // Not automated, but the branch is there: its tip, and nothing in git changes.
        let (store, dir, repo) = running_sprint("ftr004-close-plain", false);
        let tip = crate::coderepo::rev_parse(&repo, "sprint/SP-001").unwrap();
        let main = crate::coderepo::rev_parse(&repo, "main").unwrap();
        let closed = sprint_close(&store, "demo", "SP-001", None, Some(&repo)).unwrap();
        assert!(closed.tagged.is_none());
        assert_eq!(closed.sprint.closed_commit, tip);
        assert_eq!(crate::coderepo::rev_parse(&repo, "main").unwrap(), main);
        assert_eq!(
            crate::sprints::load(&store, "demo").unwrap()[0].closed_commit,
            tip
        );
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&repo);

        // No repository: nothing to read, nothing recorded.
        let (store, dir, repo) = running_sprint("ftr004-close-norepo", false);
        let closed = sprint_close(&store, "demo", "SP-001", None, None).unwrap();
        assert!(closed.sprint.closed_commit.is_empty());
        assert!(
            !std::fs::read_to_string(store.project_dir("demo").join("sprints.yaml"))
                .unwrap()
                .contains("closed_commit")
        );
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&repo);
    }
}
