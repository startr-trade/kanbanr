//! The review queue (FEAT-067): what is waiting for a person's agreement, in the order to ask it.
//! `GET /projects/{p}/review` answers with [`pending`]; its entries are [`ReviewEntry`] (FEAT-177).

use crate::Store;
use crate::error::Result;
use crate::models::{ApprovalState, FeatureDefinition};
use serde::Serialize;

/// The question a review entry asks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "lowercase")]
pub enum ApprovalKind {
    /// Finished under a recorded bypass and never agreed to (FEAT-109): ratify it.
    Unratified,
    /// Agreed; the stage it reaches next waits on a sign-off (FEAT-117).
    Signoff,
    /// Agreed, and nothing to sign: which release it ships in (FEAT-185).
    Release,
    /// Defined, never approved.
    Missing,
    /// Approved, then the definition changed.
    Lapsed,
    /// Approved, then the definition gained parts that now need a decision (FTR-018): the item is
    /// at or past its build stage, or its next stage would refuse the additions.
    Added,
    /// The spec a sign-off pinned changed after it was given, and the item has passed the gate
    /// that asks for it (FTR-023).
    #[serde(rename = "spec_changed")]
    SpecChanged,
}

/// How a line stands in a [`line_diff`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "lowercase")]
pub enum DiffOp {
    Same,
    Added,
    Removed,
}

/// One line of a [`line_diff`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct DiffLine {
    pub op: DiffOp,
    pub text: String,
}

/// The spec a sign-off pins, as the person is shown it (FTR-023).
#[derive(Debug, Clone, Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct SpecBrief {
    /// The sign-off that pins it.
    pub signoff: String,
    /// The spec's current text, normalised as it is pinned.
    pub text: String,
    /// False when an earlier sign-off pinned the spec but its text is missing from the board.
    /// True otherwise, including a first sign-off with nothing earlier to keep.
    pub previous_kept: bool,
    /// Who gave the earlier sign-off, and when; empty on a first sign-off.
    pub signed_by: String,
    pub signed_at: String,
    /// The current text against the kept one; empty on a first sign-off, when the earlier text
    /// was not kept, or when nothing differs.
    pub diff: Vec<DiffLine>,
}

/// Above this many cells (`old lines x new lines`) [`line_diff`] stops looking for common lines.
const DIFF_CELL_CAP: usize = 2_000_000;

/// A line diff of `new` against `old`: the longest common run of lines kept as `Same`. Past
/// [`DIFF_CELL_CAP`] cells it gives up and returns every old line removed and every new one added,
/// which bounds the work for a pathological spec.
pub fn line_diff(old: &str, new: &str) -> Vec<DiffLine> {
    let a: Vec<&str> = old.lines().collect();
    let b: Vec<&str> = new.lines().collect();
    let line = |op, text: &str| DiffLine {
        op,
        text: text.to_string(),
    };
    if a.len().saturating_mul(b.len()) > DIFF_CELL_CAP {
        return a
            .iter()
            .map(|l| line(DiffOp::Removed, l))
            .chain(b.iter().map(|l| line(DiffOp::Added, l)))
            .collect();
    }
    // lcs[i][j]: the common length of a[i..] and b[j..], row-major.
    let w = b.len() + 1;
    let mut lcs = vec![0u32; (a.len() + 1) * w];
    for i in (0..a.len()).rev() {
        for j in (0..b.len()).rev() {
            lcs[i * w + j] = if a[i] == b[j] {
                lcs[(i + 1) * w + j + 1] + 1
            } else {
                lcs[(i + 1) * w + j].max(lcs[i * w + j + 1])
            };
        }
    }
    let (mut i, mut j) = (0, 0);
    let mut out = Vec::with_capacity(a.len().max(b.len()));
    while i < a.len() || j < b.len() {
        if i < a.len() && j < b.len() && a[i] == b[j] {
            out.push(line(DiffOp::Same, a[i]));
            i += 1;
            j += 1;
        } else if i < a.len() && (j == b.len() || lcs[(i + 1) * w + j] >= lcs[i * w + j + 1]) {
            out.push(line(DiffOp::Removed, a[i]));
            i += 1;
        } else {
            out.push(line(DiffOp::Added, b[j]));
            j += 1;
        }
    }
    out
}

/// What the Review entry says when no code repository is attached (FTR-013 R-9).
pub const DRIFT_SKIPPED: &str =
    "the drift check needs the code repository: start the monitor from the project folder";

/// One item waiting for agreement.
/// A flagged text and the check Claude recorded for it (DEF-039).
/// Split `flags` into those left and those a settlement Claude recorded still covers.
pub fn split_settled(
    store: &Store,
    p: &str,
    code: &str,
    flags: Vec<crate::docdrift::Flag>,
) -> (Vec<crate::docdrift::Flag>, Vec<SettledText>) {
    if flags.is_empty() {
        return (Vec::new(), Vec::new());
    }
    let records = crate::prepared::read_all(store, p).unwrap_or_default();
    match store.load_meta(p) {
        Ok(board) => split_settled_in(&records, &board, code, flags),
        Err(_) => split_with(Vec::new(), flags),
    }
}

/// [`split_settled`] over the prepared records and the project, read once by the caller (DEF-106).
pub fn split_settled_in(
    records: &crate::prepared::Records,
    board: &crate::store::Project,
    code: &str,
    flags: Vec<crate::docdrift::Flag>,
) -> (Vec<crate::docdrift::Flag>, Vec<SettledText>) {
    let settlements = if flags.is_empty() {
        Vec::new()
    } else {
        crate::prepared::settlements_in(records, board, code)
    };
    split_with(settlements, flags)
}

fn split_with(
    settlements: Vec<crate::prepared::Prepared>,
    flags: Vec<crate::docdrift::Flag>,
) -> (Vec<crate::docdrift::Flag>, Vec<SettledText>) {
    let mut left = Vec::new();
    let mut settled = Vec::new();
    for flag in flags {
        match settlements
            .iter()
            .find(|r| crate::prepared::settles(r, &flag))
        {
            Some(r) => settled.push(SettledText {
                check: crate::prepared::checked_of(r, &flag),
                flag,
            }),
            None => left.push(flag),
        }
    }
    (left, settled)
}

#[derive(Debug, Clone, Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct SettledText {
    pub flag: crate::docdrift::Flag,
    pub check: crate::models::Checked,
}

#[derive(Debug, Clone, Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ReviewEntry {
    pub code: String,
    pub title: String,
    pub status: String,
    /// What is being asked.
    pub approval: ApprovalKind,
    /// The sign-offs the next stage still needs, by name; empty unless `approval` is `signoff`.
    pub signoffs_needed: Vec<String>,
    /// `docs-folded` is among them and the item lists no documents: the sign-off confirms that it
    /// changes none (DEF-033).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub changes_no_documents: bool,
    /// `docs-folded` is asked again because the item's branch got a commit after the earlier one
    /// (DEF-046): why, naming the branch.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub signoff_lapsed: Option<String>,
    /// `docs-folded` is among them: the texts that name something the item changed since they
    /// last changed and that the agent has not yet settled (FTR-013, DEF-039). The sign-off is not
    /// offered while any is left. `None` when the check was skipped (see `drift_skipped`) or the
    /// sign-off is not asked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to_check: Option<Vec<crate::docdrift::Flag>>,
    /// The flagged texts the agent settled, with what it recorded, for the page to show (DEF-039).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub settled: Vec<SettledText>,
    /// Why the drift check did not run: no code repository is attached. The sign-off is offered
    /// all the same, and this is never read as "no drift" (FTR-013).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub drift_skipped: Option<String>,
    pub started_unapproved: String,
    pub definition: FeatureDefinition,
    /// What a verdict given from this brief is pinned to (FEAT-159).
    pub rev: String,
    /// What the ordering keys on, and useful to a client besides.
    pub in_progress: bool,
    /// The item is finished work (DEF-013): listed only because its approval lapsed.
    pub finished: bool,
    /// The parts added, changed and removed since the last decision (FTR-018); present on
    /// `lapsed`, `added` and `signoff` entries that have a baseline to compare with.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub changes: Option<crate::models::PartChanges>,
    /// The planned releases it could ship in, in file order (FEAT-185). Present whenever the
    /// release question is due, so a surface asking another question first can ask this one too.
    /// Empty: only a new release to choose.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub release_choices: Option<Vec<String>>,
    /// The hash of the spec's current text, when the sign-off asked pins the spec (FTR-023): what
    /// the verdict is pinned to, sent back with it.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub spec_rev: String,
    /// The spec the sign-off asked pins, with what changed since the last sign-off (FTR-023).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub spec: Option<SpecBrief>,
    /// The agent's overrides on the item that wait for the person to ratify (DEF-043), oldest first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub overrides: Vec<OverrideView>,
    /// The release the item is planned into (FTR-038); empty when none.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub release: String,
    /// The sprint the item is in (FTR-038); empty when none.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub sprint: String,
    /// When the item last changed: its `updated_at` (FTR-038).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub changed_at: String,
    /// The change since the last decision touched only tests (FTR-039): set on `lapsed` and
    /// `added` entries, so a grouped approval of tests-only edits can be told apart.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub tests_only: bool,
    /// The system-baseline rows this design changes, when `design-review` is among
    /// `signoffs_needed` and the project has a system baseline (FTR-006).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub system_baseline_rows: Vec<SystemBaselineRow>,
    /// The catalog rows the design changes: its `affects_docs` and the docs linked under its
    /// Affects docs heading, and the rows its `affects_views` names (FTR-006).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub views_changed: Vec<String>,
    /// The verdicts this entry asks that the agent holds under a delegation in force, in the order
    /// `asked` lists them (DEF-104).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub held: Vec<Held>,
    /// Nothing in this entry is the person's: every verdict it asks is held and no release is
    /// asked (DEF-104).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub claudes: bool,
}

/// A verdict the agent holds under a delegation in force (DEF-104).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Held {
    /// `approve`, `ratify` or `signoff:<name>`.
    pub verdict: String,
    /// The delegation that holds it, `DLG-001`.
    pub delegation: String,
    /// When the delegation ends (RFC 3339).
    pub until: String,
}

impl ReviewEntry {
    /// The item verdicts this entry asks, in order: an approval for `missing`, `lapsed` and
    /// `added`; a ratification for `unratified`; one sign-off per name for `signoff` and
    /// `spec_changed`. The release question is never a verdict (DEF-104).
    pub fn asked(&self) -> Vec<crate::decisions::Verdict> {
        use crate::decisions::{Verdict, VerdictKind};
        let of = |kind, signoff: &str| Verdict {
            kind,
            code: self.code.clone(),
            signoff: signoff.to_string(),
        };
        match self.approval {
            ApprovalKind::Missing | ApprovalKind::Lapsed | ApprovalKind::Added => {
                vec![of(VerdictKind::Approve, "")]
            }
            ApprovalKind::Unratified => vec![of(VerdictKind::Ratify, "")],
            ApprovalKind::Signoff | ApprovalKind::SpecChanged => self
                .signoffs_needed
                .iter()
                .map(|n| of(VerdictKind::Signoff, n))
                .collect(),
            ApprovalKind::Release => Vec::new(),
        }
    }
}

/// One system-baseline row a design changes, as the design-review entry lists it (FTR-006): what
/// the latest acceptance pinned for the row and what its source reads now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct SystemBaselineRow {
    pub row: String,
    pub source: String,
    /// The pin of the latest acceptance; empty when none was given or the row was not in it.
    pub pinned: String,
    /// The source's hash now; empty when it cannot be pinned or is missing.
    pub now: String,
    /// The doc page of a written source on the board; `None` for the rest.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub href: Option<String>,
}

/// One override the agent made, as the Review page shows it (DEF-043).
#[derive(Debug, Clone, Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct OverrideView {
    pub at: String,
    pub from: String,
    pub to: String,
    pub reason: String,
    pub origin: String,
}

/// The spec a sign-off `name` pins, for the brief: its current text, and the diff against the text
/// kept at the last sign-off that pinned it (FTR-023).
fn spec_brief(
    store: &Store,
    p: &str,
    f: &crate::models::FeatureItem,
    definition: &FeatureDefinition,
    name: &str,
) -> (String, SpecBrief) {
    let (text, rev) = crate::readiness::spec_pin(&f.specification);
    let previous = definition
        .signoffs
        .iter()
        .rev()
        .find(|s| s.id == name && s.verdict.is_given() && !s.spec_rev.is_empty());
    let mut brief = SpecBrief {
        signoff: name.to_string(),
        text: text.clone(),
        previous_kept: true,
        signed_by: String::new(),
        signed_at: String::new(),
        diff: Vec::new(),
    };
    if let Some(prev) = previous {
        brief.signed_by = prev.by.clone();
        brief.signed_at = prev.at.clone();
        match store.spec_pin_text(p, &f.code, &prev.spec_rev) {
            Some(old) => {
                let diff = line_diff(&old, &text);
                if diff.iter().any(|l| l.op != DiffOp::Same) {
                    brief.diff = diff;
                }
            }
            None => brief.previous_kept = false,
        }
    }
    (rev, brief)
}

/// The review queue for project `p`.
///
/// `repo` is the project's code repository when the caller has one: the repository docs an item
/// lists are judged against it before `docs-folded` is offered (DEF-033).
pub fn pending(store: &Store, p: &str, repo: Option<&std::path::Path>) -> Result<Vec<ReviewEntry>> {
    pending_with(store, p, repo, None)
}

/// [`pending`] over a project already loaded in full (DEF-106): the board is read once for the
/// queue, its gates and its drift.
pub fn pending_in(
    store: &Store,
    p: &str,
    repo: Option<&std::path::Path>,
    full: &crate::Project,
) -> Result<Vec<ReviewEntry>> {
    pending_with(store, p, repo, Some(full))
}

fn pending_with(
    store: &Store,
    p: &str,
    repo: Option<&std::path::Path>,
    full: Option<&crate::Project>,
) -> Result<Vec<ReviewEntry>> {
    let inputs = match full {
        Some(full) => Inputs::load_from(store, p, repo, store.gates_view(p, full))?,
        None => Inputs::load(store, p, repo)?,
    };
    // Whether an approval is current or has lapsed depends on a hash of the definition's
    // content, so it is decided here rather than in each caller: the CLI, the monitor and
    // any future client all get the same answer to "is this agreed?".
    let mut pending: Vec<ReviewEntry> = inputs
        .project
        .features
        .iter()
        .filter_map(|f| inputs.entry_for(store, p, f))
        .collect();
    // Pass 2 (DEF-106): the drift of every item waiting on `docs-folded`, from one shared context.
    if let Some(repo) = repo {
        let wanting: Vec<usize> = (0..pending.len())
            .filter(|i| inputs.needs_drift(&pending[*i]))
            .collect();
        fill_drift(store, p, repo, &mut pending, &wanting, full);
    }
    // Work already built without agreement comes first (FEAT-109), then work being built
    // without it, then work that has not started (FEAT-078 R-2). Finished work whose approval
    // lapsed follows all live decisions (DEF-013). The release question comes after every
    // approval and sign-off (FEAT-185).
    pending.sort_by_key(|e| {
        (
            e.approval == ApprovalKind::Release,
            e.approval != ApprovalKind::Unratified,
            e.finished,
            !e.in_progress,
            e.code.clone(),
        )
    });
    Ok(pending)
}

/// The review entry of one item (FTR-038), as [`pending`] would list it; `None` when the item asks
/// nothing. A row's evidence reads this, never the whole queue.
pub fn entry(
    store: &Store,
    p: &str,
    code: &str,
    repo: Option<&std::path::Path>,
) -> Result<Option<ReviewEntry>> {
    // The item alone, from its own files (DEF-128); an earlier code is found only over every
    // item (FTR-056).
    let project = match store.load_one(p, code) {
        Err(crate::CoreError::FeatureNotFound(_)) => store.load_for_gates(p)?,
        other => other?,
    };
    let inputs = Inputs::load_from(store, p, repo, project)?;
    let f = inputs.project.feature(code)?;
    let mut entries: Vec<ReviewEntry> = inputs.entry_for(store, p, f).into_iter().collect();
    if let Some(repo) = repo
        && entries.first().is_some_and(|e| inputs.needs_drift(e))
    {
        fill_drift(store, p, repo, &mut entries, &[0], None);
    }
    Ok(entries.pop())
}

/// Fill `to_check` and `settled` (or `drift_skipped`) of the entries at `which`, which wait on
/// `docs-folded` with a code repository: one [`crate::docdrift::drift_ctx`] for all of them.
fn fill_drift(
    store: &Store,
    p: &str,
    repo: &std::path::Path,
    entries: &mut [ReviewEntry],
    which: &[usize],
    full: Option<&crate::Project>,
) {
    if which.is_empty() {
        return;
    }
    let codes: Vec<String> = which.iter().map(|i| entries[*i].code.clone()).collect();
    let refs: Vec<&str> = codes.iter().map(String::as_str).collect();
    let ctx = match full {
        Some(full) => crate::docdrift::drift_ctx_in(store, p, &refs, repo, full.clone()),
        None => crate::docdrift::drift_ctx(store, p, &refs, repo),
    };
    let ctx = match ctx {
        Ok(ctx) => ctx,
        Err(e) => {
            for i in which {
                entries[*i].drift_skipped = Some(format!("the drift check failed: {e}"));
            }
            return;
        }
    };
    for i in which {
        let code = entries[*i].code.clone();
        match crate::docdrift::flags_for_item_in(&ctx, &code) {
            Ok(flags) => {
                let (left, settled) = split_settled_in(ctx.records(), ctx.board(), &code, flags);
                entries[*i].to_check = Some(left);
                entries[*i].settled = settled;
            }
            Err(e) => entries[*i].drift_skipped = Some(format!("the drift check failed: {e}")),
        }
    }
}

/// How many flagged texts a docs-folded sign-off still waits on Claude to settle (FTR-038): the
/// twin of the page's `docsFoldedOffer` (`textsToCheck.ts`). A skipped check counts none.
pub fn docs_folded_left(entry: &ReviewEntry) -> usize {
    entry.to_check.as_ref().map_or(0, Vec::len)
}

/// The system baseline as the Review page and `GET /projects/{p}/catalog/baseline` show it
/// (FTR-006): where it stands, and the prepared acceptance waiting on the person, if one is.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct SystemBaselineReview {
    pub state: crate::systembaseline::State,
    /// The open `system-baseline` prepared record, newest first; `None` when none waits.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prepared: Option<crate::prepared::Prepared>,
}

/// The system baseline's state with its open prepared record (`repo` is the code repository the
/// surface has). Reads only.
pub fn system_baseline_review(
    store: &Store,
    p: &str,
    repo: Option<&std::path::Path>,
) -> Result<SystemBaselineReview> {
    let project = store.load_meta(p)?;
    let state = crate::systembaseline::state(store, &project, repo)?;
    let prepared = crate::prepared::list(store, p, &crate::prepared::ListQuery::default(), repo)?
        .into_iter()
        .find(|v| v.record.kind == "system-baseline")
        .map(|v| v.record);
    Ok(SystemBaselineReview { state, prepared })
}

/// What every entry of one project is judged with, loaded once per request.
struct Inputs {
    project: crate::Project,
    charter: crate::Charter,
    ctx: crate::readiness::Context,
    gates: std::collections::BTreeMap<String, crate::config::Gate>,
    release_choices: Vec<String>,
    /// The project's catalog, when it has one (FTR-006).
    catalog: Option<crate::catalog::Catalog>,
    /// The system baseline and the pins now, read once; `None` without a baseline file.
    baseline: Option<(
        crate::systembaseline::Baseline,
        Vec<crate::systembaseline::Pin>,
    )>,
    /// The project's decisions, read once; unreadable reads as nothing delegated (DEF-104).
    decisions: crate::decisions::Decisions,
    now: String,
}

impl Inputs {
    fn load(store: &Store, p: &str, repo: Option<&std::path::Path>) -> Result<Inputs> {
        Self::load_from(store, p, repo, store.load_for_gates(p)?)
    }

    /// The inputs over `project`, which is what `load_for_gates` answers.
    fn load_from(
        store: &Store,
        p: &str,
        repo: Option<&std::path::Path>,
        project: crate::Project,
    ) -> Result<Inputs> {
        let charter = crate::charter::load(store, p)?;
        let ctx = crate::readiness::Context::load_in(store, p, &project.config, repo);
        // The planned releases, in file order: the choices of the which-release question
        // (FEAT-185). Only loaded when the project works in releases.
        let release_choices: Vec<String> = if project.config.cadence.releases {
            crate::releases::load(store, p)?
                .into_iter()
                .filter(|r| r.state == crate::releases::ReleaseState::Planned)
                .map(|r| r.version)
                .collect()
        } else {
            Vec::new()
        };
        let gates = project.config.effective_gates();
        let catalog = crate::catalog::load(store, p).ok().flatten();
        let baseline = if catalog.is_some() {
            crate::systembaseline::load(store, p)
                .ok()
                .flatten()
                .and_then(|b| {
                    crate::systembaseline::pins_now(store, &project, repo)
                        .ok()
                        .map(|now| (b, now))
                })
        } else {
            None
        };
        Ok(Inputs {
            project,
            charter,
            ctx,
            gates,
            release_choices,
            catalog,
            baseline,
            decisions: crate::decisions::load(store, p).unwrap_or_default(),
            now: crate::now_rfc3339(),
        })
    }

    /// Whether `e` waits on `docs-folded` with a code repository, so its drift is read in the
    /// second pass.
    fn needs_drift(&self, e: &ReviewEntry) -> bool {
        self.ctx.code_repo.is_some()
            && e.signoffs_needed
                .iter()
                .any(|s| s == crate::method::DOCS_FOLDED)
    }

    /// The entry for `f`, or `None` when it asks nothing.
    // Only where agreement can still change what happens (FEAT-078). Approving a
    // Completed item that was never agreed to records a signature, pinned to a definition
    // hash, for work already merged; a deliberately Deferred one is not going to start.
    // The same gate the doctor applies, so the two surfaces cannot give different answers
    // to one question. The exception is finished work whose approval lapsed (DEF-013): it
    // was agreed once and the text has changed since, which nothing else on the board shows.
    fn entry_for(
        &self,
        store: &Store,
        p: &str,
        f: &crate::models::FeatureItem,
    ) -> Option<ReviewEntry> {
        let Inputs {
            project,
            charter,
            ctx,
            gates,
            release_choices,
            catalog,
            baseline,
            decisions,
            now,
        } = self;
        {
            let definition = f.definition.as_ref()?;
            let live = crate::graph::is_live_work(&project.config, &f.status);
            // Work finished under a recorded bypass and never agreed to is still a
            // question for a person, however done it is — the one the doctor reports.
            // It is asked here too (FEAT-109), with the predicate the doctor uses, so the
            // two surfaces cannot disagree about which items need a ratification.
            // An override Claude made waits too, live or finished (DEF-043).
            let open_overrides = crate::readiness::open_overrides(f);
            let unratified =
                crate::doctor::awaiting_ratification(f) && (!live || !open_overrides.is_empty());
            let finished_lapsed = !live
                && !unratified
                && crate::graph::is_finished_work(&project.config, &f.status)
                && matches!(
                    definition.approval_state(),
                    ApprovalState::Lapsed | ApprovalState::Extended
                );
            // A sign-off that pinned the spec, which then changed, for an item that has passed the
            // gate asking for it (FTR-023). Finished work is admitted as DEF-013 admits a lapsed
            // approval: nothing else on the board shows the change.
            let spec_changed: Option<String> = {
                let position = |s: &str| project.config.statuses.iter().position(|x| x == s);
                let here = position(&f.status);
                definition
                    .signoffs
                    .iter()
                    .map(|s| s.id.as_str())
                    .filter(|name| {
                        gates.iter().any(|(status, g)| {
                            g.signoffs.iter().any(|s| s == name)
                                && matches!((position(status), here), (Some(t), Some(h)) if t <= h)
                        })
                    })
                    .find(|name| f.signoff_spec_changed(name).is_some())
                    .map(String::from)
            };
            let finished_spec_changed = !live
                && !unratified
                && spec_changed.is_some()
                && crate::graph::is_finished_work(&project.config, &f.status);
            if !live && !unratified && !finished_lapsed && !finished_spec_changed {
                return None;
            }
            // Sign-offs the next stage asks for are the same kind of question: a person's
            // agreement, recorded before the item can move on (FEAT-117). Only the stage
            // the item reaches next, not every stage it could skip to, and only once that
            // stage's other requirements are met (FEAT-182): a sign-off offered before the
            // work exists records agreement to work that has not happened.
            let next = if live {
                crate::readiness::immediate_next_gate(project, Some(charter), f, ctx)
            } else {
                None
            };
            // Which release it ships in (FEAT-185): asked of live work not yet planned
            // into one, once the stage it reaches next is the end, or asks for a release.
            let asks_release = project.config.cadence.releases
                && f.release.as_deref().is_none_or(|r| r.trim().is_empty())
                && next.as_ref().is_some_and(|n| {
                    project.config.is_terminal(&n.status)
                        || gates.get(&n.status).is_some_and(|g| {
                            g.requires.contains(&crate::readiness::Condition::Check(
                                crate::readiness::Check::InRelease,
                            ))
                        })
                });
            // Text added to an approval needs a decision at once from the build stage on (a
            // finished item is always past it), or when the next stage would refuse it
            // (FTR-018). Before that the additions wait inside the sign-off that stage asks for.
            let extended = definition.approval_state() == ApprovalState::Extended;
            let additions_due = extended
                && (!live
                    || ctx.builds(&f.status)
                    || next.as_ref().is_some_and(|n| {
                        n.requires_gaps
                            .iter()
                            .any(|g| g.label == "added since approval")
                    }));
            let next = next.filter(|n| n.requires_gaps.is_empty());
            let changes_no_documents = next.as_ref().is_some_and(|n| {
                n.signoffs_needed
                    .iter()
                    .any(|s| s == crate::method::DOCS_FOLDED)
                    && n.docs_built
                        .as_ref()
                        .is_some_and(|d| d.changes_no_documents)
            });
            let signoff_lapsed = next
                .as_ref()
                .filter(|n| {
                    n.signoffs_needed
                        .iter()
                        .any(|s| s == crate::method::DOCS_FOLDED)
                })
                .and_then(|_| crate::docsbuilt::moved_on(project, f, ctx));
            let signoffs_needed: Vec<String> = next.map(|n| n.signoffs_needed).unwrap_or_default();
            let approval = match definition.approval_state() {
                _ if unratified => ApprovalKind::Unratified,
                // Agreed is agreed, however late — a ratified item is not still a
                // decision waiting to be made, so it leaves the queue (FEAT-080) — unless
                // its next stage is waiting on a sign-off.
                ApprovalState::Current | ApprovalState::Ratified | ApprovalState::Extended
                    if !signoffs_needed.is_empty() =>
                {
                    ApprovalKind::Signoff
                }
                // The design was signed off, then the spec moved on (FTR-023). Asked after the
                // next stage's sign-off and before the definition's additions: one signature on
                // the page settles both.
                ApprovalState::Current | ApprovalState::Ratified | ApprovalState::Extended
                    if spec_changed.is_some() =>
                {
                    ApprovalKind::SpecChanged
                }
                ApprovalState::Extended if additions_due => ApprovalKind::Added,
                // Agreed, and nothing to sign: the one question left is the release.
                ApprovalState::Current | ApprovalState::Ratified | ApprovalState::Extended
                    if asks_release =>
                {
                    ApprovalKind::Release
                }
                ApprovalState::Current | ApprovalState::Ratified | ApprovalState::Extended => {
                    return None;
                }
                ApprovalState::Missing => ApprovalKind::Missing,
                ApprovalState::Lapsed => ApprovalKind::Lapsed,
            };
            // The first sign-off asked that pins the spec brings the spec's text (FTR-023).
            let (spec_rev, spec) = match approval {
                ApprovalKind::Signoff => signoffs_needed
                    .iter()
                    .find(|n| project.config.signoff_pins_spec(n))
                    .map(|n| spec_brief(store, p, f, definition, n)),
                ApprovalKind::SpecChanged => spec_changed
                    .as_deref()
                    .map(|n| spec_brief(store, p, f, definition, n)),
                _ => None,
            }
            .map_or((String::new(), None), |(rev, brief)| (rev, Some(brief)));
            let signoffs_needed = if approval == ApprovalKind::SpecChanged {
                spec_changed.clone().into_iter().collect()
            } else {
                signoffs_needed
            };
            let changes = matches!(
                approval,
                ApprovalKind::Lapsed | ApprovalKind::Added | ApprovalKind::Signoff
            )
            .then(|| definition.part_changes())
            .flatten();
            let (to_check, settled, drift_skipped) = if signoffs_needed
                .iter()
                .any(|s| s == crate::method::DOCS_FOLDED)
            {
                match ctx.code_repo.as_deref() {
                    None => (None, Vec::new(), Some(DRIFT_SKIPPED.to_string())),
                    // Left to the second pass of `pending`/`entry`, which reads the drift of
                    // every such item once (DEF-106).
                    Some(_) => (None, Vec::new(), None),
                }
            } else {
                (None, Vec::new(), None)
            };
            let views_changed = catalog.as_ref().map_or_else(Vec::new, |c| {
                crate::catalog::views_changed_of(c, p, &f.specification, definition)
            });
            let system_baseline_rows = match (catalog, baseline) {
                (Some(c), Some((b, now)))
                    if signoffs_needed
                        .iter()
                        .any(|s| s == crate::method::DESIGN_REVIEW) =>
                {
                    let latest = b.latest();
                    views_changed
                        .iter()
                        .filter(|v| b.rows.contains(v))
                        .map(|v| {
                            let now_pin = now.iter().find(|n| &n.row == v);
                            let written = c.row(v).filter(|r| {
                                r.source.kind == crate::catalog::SourceKind::Written
                                    && !r
                                        .source
                                        .path
                                        .trim()
                                        .starts_with(crate::catalog::REPO_PREFIX)
                            });
                            SystemBaselineRow {
                                row: v.clone(),
                                source: now_pin.map(|n| n.source.clone()).unwrap_or_default(),
                                pinned: latest
                                    .and_then(|a| a.pins.iter().find(|n| &n.row == v))
                                    .map(|n| n.rev.clone())
                                    .unwrap_or_default(),
                                now: now_pin.map(|n| n.rev.clone()).unwrap_or_default(),
                                href: written.map(|r| {
                                    format!(
                                        "/p/{p}/docs/file/{}",
                                        crate::refs::doc_key(&r.source.path)
                                    )
                                }),
                            }
                        })
                        .collect()
                }
                _ => Vec::new(),
            };
            let mut entry = ReviewEntry {
                system_baseline_rows,
                views_changed,
                to_check,
                settled,
                drift_skipped,
                changes,
                code: f.code.clone(),
                title: f.title.clone(),
                status: f.status.clone(),
                approval,
                changes_no_documents: changes_no_documents
                    && signoffs_needed
                        .iter()
                        .any(|s| s == crate::method::DOCS_FOLDED),
                signoff_lapsed: signoff_lapsed.filter(|_| {
                    signoffs_needed
                        .iter()
                        .any(|s| s == crate::method::DOCS_FOLDED)
                }),
                signoffs_needed,
                started_unapproved: definition.started_unapproved.clone(),
                definition: definition.clone(),
                rev: definition.content_rev(),
                in_progress: f.status != project.config.default_state,
                finished: !live,
                release_choices: asks_release.then(|| release_choices.clone()),
                spec_rev,
                spec,
                overrides: open_overrides
                    .iter()
                    .map(|t| OverrideView {
                        at: t.at.clone(),
                        from: t.from.clone(),
                        to: t.to.clone(),
                        reason: t.override_reason.clone().unwrap_or_default(),
                        origin: t.origin.clone(),
                    })
                    .collect(),
                release: f.release.clone().unwrap_or_default(),
                sprint: f.sprint.clone().unwrap_or_default(),
                changed_at: f.updated_at.clone(),
                tests_only: matches!(approval, ApprovalKind::Lapsed | ApprovalKind::Added)
                    && definition.tests_only_change(),
                held: Vec::new(),
                claudes: false,
            };
            // Which of the verdicts it asks Claude holds under a delegation in force (DEF-104).
            let asked = entry.asked();
            entry.held = asked
                .iter()
                .filter_map(|v| {
                    crate::decisions::holder(decisions, v, f, now).map(|g| Held {
                        verdict: v.name(),
                        delegation: g.id.clone(),
                        until: g.until.clone(),
                    })
                })
                .collect();
            entry.claudes = !entry.held.is_empty()
                && entry.held.len() == asked.len()
                && entry.release_choices.is_none();
            Some(entry)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ops(d: &[DiffLine]) -> String {
        d.iter()
            .map(|l| match l.op {
                DiffOp::Same => format!(" {}", l.text),
                DiffOp::Added => format!("+{}", l.text),
                DiffOp::Removed => format!("-{}", l.text),
            })
            .collect::<Vec<_>>()
            .join("|")
    }

    /// FTR-023 R-5: a changed line is one removal and one addition, the rest unchanged.
    #[test]
    fn line_diff_marks_added_and_removed_lines() {
        assert_eq!(ops(&line_diff("a\nb\nc", "a\nb\nc")), " a| b| c");
        assert_eq!(ops(&line_diff("a\nb\nc", "a\nB\nc")), " a|-b|+B| c");
        assert_eq!(ops(&line_diff("a\nc", "a\nb\nc\nd")), " a|+b| c|+d");
        assert_eq!(ops(&line_diff("a\nb", "")), "-a|-b");
        assert_eq!(ops(&line_diff("", "a")), "+a");
        // Past the cell cap: every old line removed, every new line added.
        let old = (0..1500)
            .map(|i| format!("o{i}"))
            .collect::<Vec<_>>()
            .join("\n");
        let new = (0..1500)
            .map(|i| format!("n{i}"))
            .collect::<Vec<_>>()
            .join("\n");
        let d = line_diff(&old, &new);
        assert_eq!(d.len(), 3000);
        assert!(d[..1500].iter().all(|l| l.op == DiffOp::Removed));
        assert!(d[1500..].iter().all(|l| l.op == DiffOp::Added));
    }

    /// FTR-039 R-5: a finished item edited in its tests only is listed Lapsed (a test renamed) or
    /// Added (a test added) with `tests_only: true`; an edit beyond its tests is listed without it.
    #[test]
    fn a_tests_only_change_is_marked_on_its_review_entry() {
        use crate::models::{FeatureDefinition, Requirement, TestRef, TestState};
        let dir =
            std::env::temp_dir().join(format!("kanbanr-review-tests-only-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // path-compare: ok, the L-41 guard: the scratch folder is built from the same unresolved temp_dir()
        assert!(dir.starts_with(std::env::temp_dir()));
        let store = Store::new(dir.clone());
        store
            .init_project("demo", crate::config::ProjectConfig::default_for("demo"))
            .unwrap();
        store
            .add_milestone("demo", "M", "", vec![], Some("M".into()))
            .unwrap();
        let def = |test: &str, text: &str| FeatureDefinition {
            statement: "s".into(),
            requirements: vec![Requirement {
                id: "R-1".into(),
                text: text.into(),
                tests: vec![TestRef {
                    name: test.into(),
                    kind: "unit".into(),
                    state: TestState::Green,
                    ..Default::default()
                }],
                ..Default::default()
            }],
            ..Default::default()
        };
        let item = |title: &str, edit: FeatureDefinition| {
            let code = store
                .add_feature("demo", title, "spec", "M", None)
                .unwrap()
                .code;
            store
                .set_feature_definition("demo", &code, Some(def("a::t", "THE SYSTEM SHALL x")))
                .unwrap();
            store.approve_feature("demo", &code, "Ada").unwrap();
            store
                .set_feature_definition("demo", &code, Some(edit))
                .unwrap();
            store.move_feature("demo", &code, "Scheduled").unwrap();
            store.move_feature("demo", &code, "Completed").unwrap();
            code
        };
        let renamed = item("Renamed", def("a::t_renamed", "THE SYSTEM SHALL x"));
        let mut grown = def("a::t", "THE SYSTEM SHALL x");
        grown.requirements[0].tests.push(TestRef {
            name: "a::u".into(),
            kind: "unit".into(),
            state: TestState::Green,
            ..Default::default()
        });
        let added = item("Added", grown);
        let reworded = item("Reworded", def("a::t_renamed", "THE SYSTEM SHALL y"));

        let queue = pending(&store, "demo", None).unwrap();
        let entry = |code: &str| {
            queue
                .iter()
                .find(|e| e.code == code)
                .unwrap_or_else(|| panic!("{code} not in the queue"))
        };
        assert_eq!(entry(&renamed).approval, ApprovalKind::Lapsed);
        assert!(entry(&renamed).tests_only);
        assert_eq!(entry(&added).approval, ApprovalKind::Added);
        assert!(entry(&added).tests_only);
        assert_eq!(entry(&reworded).approval, ApprovalKind::Lapsed);
        assert!(!entry(&reworded).tests_only);
        // On the wire: present when true, absent when false.
        let wire = serde_json::to_value(entry(&renamed)).unwrap();
        assert_eq!(wire["tests_only"], true);
        let wire = serde_json::to_value(entry(&reworded)).unwrap();
        assert!(wire.get("tests_only").is_none(), "{wire}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// DEF-039 R-1: the Review entry lists only the texts still left, and shows what Claude
    /// settled; once none is left `to_check` is empty. `kanbanr check` lists the same texts.
    #[test]
    fn the_review_entry_lists_only_the_texts_left_and_what_claude_settled() {
        let (store, _d, code, repo) = crate::tests::drift_board();
        let entry = || {
            let out = crate::dispatch::dispatch_in(
                &store,
                "GET",
                "/projects/demo/review",
                None,
                Some(&repo),
            )
            .unwrap();
            let q: Vec<serde_json::Value> = serde_json::from_str(&out).unwrap();
            q.into_iter().find(|e| e["code"] == code).unwrap()
        };
        let e = entry();
        assert_eq!(e["to_check"].as_array().unwrap().len(), 1, "{e}");
        assert!(e.get("settled").is_none(), "{e}");
        let report =
            crate::readiness::check_board(&store, "demo", Some(&code), Some(&repo)).unwrap();
        assert_eq!(report.items[0].texts_to_settle, vec!["doc:design/data.md"]);

        crate::prepared::prepare(
            &store,
            "demo",
            &serde_json::json!({
                "kind": "text-check",
                "subject": {"item": code, "target": "doc:design/data.md"},
                "fields": {"outcome": "confirmed", "why": "--since is still a date"},
                "origin": "conversation",
            }),
            Some(&repo),
        )
        .unwrap();
        let e = entry();
        assert_eq!(e["to_check"], serde_json::json!([]), "{e}");
        let settled = e["settled"].as_array().expect("settled");
        assert_eq!(settled.len(), 1);
        assert_eq!(settled[0]["flag"]["target"]["id"], "design/data.md");
        assert_eq!(settled[0]["check"]["by"], "Claude");
        assert_eq!(settled[0]["check"]["why"], "--since is still a date");
        let report =
            crate::readiness::check_board(&store, "demo", Some(&code), Some(&repo)).unwrap();
        assert!(report.items[0].texts_to_settle.is_empty());
    }

    /// DEF-106 R-5: three items waiting on `docs-folded`, each linking four texts that name
    /// something it changed, cost one walk of the board's history and one log of the code
    /// repository, not one of each per item and per text.
    #[test]
    fn the_queue_walks_board_history_once_for_every_docs_folded_item() {
        use crate::docdrift::testkit::{code_commit, scratch};
        let dir = scratch("queue-walk");
        crate::git::ensure_repo_as(&dir, Some(("Ada", "ada@example.com")));
        let store = Store::new(dir.clone());
        store
            .init_project("demo", crate::config::ProjectConfig::default_for("demo"))
            .unwrap();
        store
            .add_milestone("demo", "M", "", vec![], Some("M".into()))
            .unwrap();
        crate::charter::save(
            &store,
            "demo",
            &crate::charter::Charter {
                purpose: "p".into(),
                ..Default::default()
            },
        )
        .unwrap();
        let mut gates = std::collections::BTreeMap::new();
        gates.insert(
            "Completed".to_string(),
            crate::config::Gate {
                signoffs: vec!["docs-folded".into()],
                ..Default::default()
            },
        );
        store.set_gates("demo", gates).unwrap();
        let mut codes = Vec::new();
        for i in 0..3 {
            let f = store
                .add_feature("demo", &format!("Item {i}"), "# x", "M", None)
                .unwrap();
            let def: crate::models::FeatureDefinition = crate::yaml::from_str(
                "statement: s\nrequirements:\n  - kind: functional\n    text: THE SYSTEM SHALL x.\n    tests:\n      - name: t::x\n        kind: unit\n        state: planned\n",
            )
            .unwrap();
            store
                .set_feature_definition("demo", &f.code, Some(def))
                .unwrap();
            store.approve_feature("demo", &f.code, "Ada").unwrap();
            store.move_feature("demo", &f.code, "Scheduled").unwrap();
            let list = store.add_todo_list("demo", &f.code, "work", None).unwrap();
            store
                .add_task(
                    "demo",
                    &f.code,
                    &list.code,
                    "one",
                    None,
                    &crate::store::TaskFields::default(),
                )
                .unwrap();
            store
                .set_task_state(
                    "demo",
                    &f.code,
                    &list.code,
                    "T1",
                    crate::models::TaskState::Completed,
                )
                .unwrap();
            for j in 0..4 {
                store
                    .write_doc(
                        "demo",
                        &format!("design/d{i}-{j}.md"),
                        &format!(
                            "---\nitems: [{}]\n---\n\n# D\n\nRun with --flag-{i}-{j}.\n",
                            f.code
                        ),
                    )
                    .unwrap();
            }
            codes.push(f.code);
        }
        assert!(crate::git::commit(&dir, "Ada", "ada@example.com", "board"));
        let repo = scratch("queue-walk-code");
        crate::docdrift::testkit::git_env(&repo, &["init", "-q", "-b", "main"], None);
        for (i, code) in codes.iter().enumerate() {
            let body: String = (0..4)
                .map(|j| format!("let a{j} = \"--flag-{i}-{j}\";\n"))
                .collect();
            code_commit(
                &repo,
                &format!("src/f{i}.rs"),
                &body,
                &format!("add\n\nRefs: kanbanr:{code}"),
                "2099-01-01T00:00:00+00:00",
            );
        }

        let walks = crate::git::path_history_walks_here();
        let logs = crate::docdrift::items_logs_here();
        let queue = pending(&store, "demo", Some(&repo)).unwrap();
        let mine: Vec<&ReviewEntry> = queue.iter().filter(|e| codes.contains(&e.code)).collect();
        assert_eq!(mine.len(), 3, "{queue:?}");
        for e in &mine {
            assert_eq!(e.to_check.as_ref().map(Vec::len), Some(4), "{}", e.code);
        }
        assert_eq!(crate::git::path_history_walks_here() - walks, 1);
        assert_eq!(crate::docdrift::items_logs_here() - logs, 1);
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&repo);
    }

    /// FTR-006 R-9: an item at the design role naming `architecture/context.md` gets the baseline
    /// row with its pinned and current hashes; an item changing no baseline row gets none, and its
    /// `views_changed` is empty.
    /// A board with a catalog, an accepted system baseline whose `context` doc changed since, a
    /// design-review gate, and two approved items in Scheduled: `touches` names the changed doc,
    /// `apart` another. Returns the store, its folder, the two codes and the `context` pin.
    fn baseline_board(tag: &str) -> (Store, std::path::PathBuf, String, String, String) {
        use crate::catalog::{Catalog, Level, Row, Source, SourceKind};
        let dir = std::env::temp_dir().join(format!("kanbanr-review-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // path-compare: ok, the L-41 guard: the scratch folder is built from the same unresolved temp_dir()
        assert!(dir.starts_with(std::env::temp_dir()));
        let store = Store::new(dir.clone());
        store
            .init_project("demo", crate::config::ProjectConfig::default_for("demo"))
            .unwrap();
        store
            .add_milestone("demo", "M", "", vec![], Some("M".into()))
            .unwrap();
        let row = |id: &str| Row {
            id: id.into(),
            title: id.into(),
            answers: vec!["what".into()],
            for_: vec!["architect".into()],
            level: Level::System,
            source: Source {
                kind: SourceKind::Written,
                path: format!("architecture/{id}.md"),
                ..Source::default()
            },
            ..Row::default()
        };
        crate::catalog::save(
            &store,
            "demo",
            &Catalog {
                schema: crate::catalog::SCHEMA,
                rows: vec![row("context"), row("security")],
                ..Catalog::default()
            },
        )
        .unwrap();
        for id in ["context", "security"] {
            store
                .write_doc(
                    "demo",
                    &format!("architecture/{id}.md"),
                    &format!("# {id}\n\n{}\n", "The system as it stands. ".repeat(4)),
                )
                .unwrap();
        }
        crate::systembaseline::init(&store, "demo").unwrap();
        crate::systembaseline::accept(&store, "demo", "Ada", "monitor", "", "", None).unwrap();
        let project = store.load_meta("demo").unwrap();
        let pins = crate::systembaseline::pins_now(&store, &project, None).unwrap();
        let pinned = pins
            .iter()
            .find(|p| p.row == "context")
            .unwrap()
            .rev
            .clone();
        // The design role asks design-review of the next stage.
        let gate = crate::config::Gate {
            signoffs: vec!["design-review".into()],
            ..Default::default()
        };
        store
            .set_gates("demo", [("Completed".to_string(), gate)].into())
            .unwrap();
        let item = |title: &str, docs: &[&str]| {
            let code = store
                .add_feature("demo", title, "spec", "M", None)
                .unwrap()
                .code;
            let def = FeatureDefinition {
                statement: "s".into(),
                affects_docs: docs.iter().map(|d| d.to_string()).collect(),
                ..Default::default()
            };
            store
                .set_feature_definition("demo", &code, Some(def))
                .unwrap();
            store.approve_feature("demo", &code, "Ada").unwrap();
            store.move_feature("demo", &code, "Scheduled").unwrap();
            code
        };
        let touches = item("Touches", &["architecture/context.md"]);
        let apart = item("Apart", &["design/other.md"]);
        // The doc changes after the acceptance.
        store
            .write_doc(
                "demo",
                "architecture/context.md",
                &format!("# context, revised\n\n{}\n", "It moved. ".repeat(6)),
            )
            .unwrap();
        (store, dir, touches, apart, pinned)
    }

    /// DEF-128 R-1: one item's entry reads that item's own files and the config, never the whole
    /// project.
    #[test]
    fn one_items_entry_loads_no_project() {
        let (store, dir, touches, _apart, _) = baseline_board("one-load");
        let loads = store.loads();
        let e = entry(&store, "demo", &touches, None).unwrap().unwrap();
        assert_eq!(e.code, touches);
        assert_eq!(
            store.loads(),
            loads,
            "one item's entry loaded the whole project"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// DEF-128 R-1: the entry read alone is the entry the queue gives for that item, for an item
    /// waiting on design-review with system baseline rows, one apart from them, one whose approval
    /// lapsed, and one never approved; an earlier code still finds its item (FTR-056).
    #[test]
    fn one_items_entry_equals_its_entry_in_the_queue() {
        let (store, dir, touches, apart, _) = baseline_board("one-equal");
        let def = |statement: &str| FeatureDefinition {
            statement: statement.into(),
            ..Default::default()
        };
        let lapsed = store
            .add_feature("demo", "Lapsed", "spec", "M", None)
            .unwrap()
            .code;
        store
            .set_feature_definition("demo", &lapsed, Some(def("first")))
            .unwrap();
        store.approve_feature("demo", &lapsed, "Ada").unwrap();
        store
            .set_feature_definition("demo", &lapsed, Some(def("second")))
            .unwrap();
        let unapproved = store
            .add_feature("demo", "New", "spec", "M", None)
            .unwrap()
            .code;
        store
            .set_feature_definition("demo", &unapproved, Some(def("new")))
            .unwrap();
        let queue = pending(&store, "demo", None).unwrap();
        let codes = [&touches, &apart, &lapsed, &unapproved];
        assert!(
            codes
                .iter()
                .filter(|c| queue.iter().any(|e| &e.code == **c))
                .count()
                >= 3,
            "the fixture puts most items in the queue: {:?}",
            queue.iter().map(|e| &e.code).collect::<Vec<_>>()
        );
        for code in codes {
            let alone = entry(&store, "demo", code, None).unwrap();
            let queued = queue.iter().find(|e| &e.code == code);
            assert_eq!(
                serde_json::to_value(&alone).unwrap(),
                serde_json::to_value(queued).unwrap(),
                "{code}"
            );
        }
        // An earlier code: the item is found over every item, as before.
        let renamed = format!("{unapproved}X");
        store
            .edit_feature("demo", &unapproved, None, None, None, Some(renamed.clone()))
            .unwrap();
        let by_old = entry(&store, "demo", &unapproved, None).unwrap().unwrap();
        assert_eq!(by_old.code, renamed);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_design_review_entry_names_the_system_baseline_rows_the_item_changes() {
        let (store, dir, touches, apart, pinned) = baseline_board("baseline");
        let queue = pending(&store, "demo", None).unwrap();
        let entry = |code: &str| queue.iter().find(|e| e.code == code).unwrap();
        assert_eq!(entry(&touches).signoffs_needed, ["design-review"]);
        let rows = &entry(&touches).system_baseline_rows;
        assert_eq!(rows.len(), 1, "{rows:?}");
        assert_eq!(rows[0].row, "context");
        assert_eq!(rows[0].source, "architecture/context.md");
        assert_eq!(rows[0].pinned, pinned);
        assert!(!rows[0].now.is_empty() && rows[0].now != pinned, "{rows:?}");
        assert_eq!(
            rows[0].href.as_deref(),
            Some("/p/demo/docs/file/architecture/context.md")
        );
        assert_eq!(entry(&touches).views_changed, ["context"]);
        assert!(entry(&apart).system_baseline_rows.is_empty());
        assert!(entry(&apart).views_changed.is_empty());
        let wire = serde_json::to_value(entry(&apart)).unwrap();
        assert!(wire.get("system_baseline_rows").is_none(), "{wire}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A board in delegated mode with DLG-001 granted for `verdicts` until 2099, and a defined,
    /// unapproved feature (so it asks an approval).
    fn delegated_review_board(tag: &str, verdicts: &[&str]) -> (Store, std::path::PathBuf, String) {
        use crate::decisions::{Decisions, Delegation, Mode, ModeChange, Stamp};
        let dir =
            std::env::temp_dir().join(format!("kanbanr-review-held-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // path-compare: ok, the L-41 guard: the scratch folder is built from the same unresolved temp_dir()
        assert!(dir.starts_with(std::env::temp_dir()));
        let store = Store::new(dir.clone());
        store
            .init_project("demo", crate::config::ProjectConfig::default_for("demo"))
            .unwrap();
        store
            .add_milestone("demo", "M", "", vec![], Some("M".into()))
            .unwrap();
        let code = store
            .add_feature("demo", "Cart", "spec", "M", None)
            .unwrap()
            .code;
        store
            .set_feature_definition(
                "demo",
                &code,
                Some(FeatureDefinition {
                    statement: "Keep a cart".into(),
                    ..Default::default()
                }),
            )
            .unwrap();
        let stamp = |origin: &str| Stamp {
            by: "Ada".into(),
            at: "2026-11-01T00:00:00+00:00".into(),
            origin: origin.into(),
            ..Default::default()
        };
        let d = Decisions {
            modes: vec![ModeChange {
                mode: Mode::Delegated,
                by: "Ada".into(),
                at: "2026-11-01T00:00:00+00:00".into(),
                origin: "monitor".into(),
                reason: String::new(),
                extra: Default::default(),
            }],
            delegations: vec![Delegation {
                id: "DLG-001".into(),
                verdicts: verdicts.iter().map(|v| v.to_string()).collect(),
                until: "2099-01-01T00:00:00+00:00".into(),
                proposed: stamp("conversation"),
                granted: Some(stamp("monitor")),
                ..Default::default()
            }],
            ..Default::default()
        };
        std::fs::write(
            store.project_dir("demo").join("decisions.yaml"),
            crate::yaml::to_string(&d).unwrap(),
        )
        .unwrap();
        (store, dir, code)
    }

    /// DEF-104 (supports R-4): an entry says which of its verdicts a delegation holds, and is
    /// Claude's only when it holds all of them and no release is asked.
    #[test]
    fn an_entry_says_which_of_its_decisions_a_delegation_holds() {
        let (store, dir, code) = delegated_review_board("held", &["approve"]);
        let held = |e: &ReviewEntry| -> Vec<(String, String)> {
            e.held
                .iter()
                .map(|h| (h.verdict.clone(), h.delegation.clone()))
                .collect()
        };
        // Approval held: Claude's.
        let e = entry(&store, "demo", &code, None).unwrap().unwrap();
        assert_eq!(e.approval, ApprovalKind::Missing);
        assert_eq!(
            held(&e),
            vec![("approve".to_string(), "DLG-001".to_string())]
        );
        assert!(e.held[0].until.starts_with("2099"));
        assert!(e.claudes);

        // Held approval, but a release is asked too: not wholly Claude's.
        let mut config = store.load_meta("demo").unwrap().config;
        config.cadence.releases = true;
        let mut gates = std::collections::BTreeMap::new();
        gates.insert(
            "Scheduled".to_string(),
            crate::config::Gate {
                requires: vec![crate::readiness::Condition::Check(
                    crate::readiness::Check::InRelease,
                )],
                ..Default::default()
            },
        );
        config.gates = gates;
        store.save_config("demo", &config).unwrap();
        let e = entry(&store, "demo", &code, None).unwrap().unwrap();
        assert!(e.release_choices.is_some(), "a release is asked");
        assert_eq!(held(&e).len(), 1);
        assert!(!e.claudes);
        let _ = std::fs::remove_dir_all(&dir);

        // Two sign-offs asked, the delegation names one: Claude holds one, not all.
        let (store, dir, code) = delegated_review_board("two", &["signoff:design-review"]);
        store.approve_feature("demo", &code, "Ada").unwrap();
        let mut config = store.load_meta("demo").unwrap().config;
        config.gates.insert(
            "Scheduled".into(),
            crate::config::Gate {
                signoffs: vec!["design-review".into(), "security".into()],
                ..Default::default()
            },
        );
        store.save_config("demo", &config).unwrap();
        let e = entry(&store, "demo", &code, None).unwrap().unwrap();
        assert_eq!(e.approval, ApprovalKind::Signoff);
        assert_eq!(e.signoffs_needed.len(), 2, "{:?}", e.signoffs_needed);
        assert_eq!(
            held(&e),
            vec![("signoff:design-review".to_string(), "DLG-001".to_string())]
        );
        assert!(!e.claudes);
        // The queue agrees with the single entry.
        let q = pending(&store, "demo", None).unwrap();
        assert_eq!(q[0].held, e.held);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod perf {
    //! DEF-022: the review queue on a board whose history and doc references have grown.
    use super::*;
    use crate::models::FeatureDefinition;
    use crate::readiness::{Check, Condition};

    /// The first commit's time and the gap between commits, in seconds.
    const T0: i64 = 1_700_000_000;
    const STEP: i64 = 60;
    const DOCS: usize = 40;

    fn rfc3339(secs: i64) -> String {
        use time::format_description::well_known::Rfc3339;
        time::OffsetDateTime::from_unix_timestamp(secs)
            .unwrap()
            .format(&Rfc3339)
            .unwrap()
    }

    /// A board in a temp git repository: `items` items waiting at the first stage, each declaring
    /// `refs_per_item` of `DOCS` docs, with a gate on the next stage that asks for `docs_updated`,
    /// and `commits` commits to the docs, made with git2 at increasing times. Each item's entry time
    /// is spread across that history.
    fn generated_board(
        commits: usize,
        items: usize,
        refs_per_item: usize,
    ) -> (crate::Store, std::path::PathBuf) {
        let dir = std::env::temp_dir().join(format!("kanbanr-perf-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        crate::git::ensure_repo_as(&dir, Some(("Ada", "ada@example.com")));
        let store = crate::Store::new(dir.clone());
        store
            .init_project("demo", crate::ProjectConfig::default_for("demo"))
            .unwrap();
        store
            .add_milestone("demo", "M", "", vec![], Some("M".into()))
            .unwrap();
        let mut gates = std::collections::BTreeMap::new();
        gates.insert(
            "Scheduled".to_string(),
            crate::config::Gate {
                warns: vec![Condition::Check(Check::DocsUpdated)],
                ..Default::default()
            },
        );
        store.set_gates("demo", gates).unwrap();
        let docs = store.project_dir("demo").join("docs").join("architecture");
        std::fs::create_dir_all(&docs).unwrap();
        for d in 0..DOCS {
            std::fs::write(docs.join(format!("d{d}.md")), "v0").unwrap();
        }
        let span = (commits as i64 * STEP).max(1);
        for i in 0..items {
            let item = store
                .add_feature("demo", &format!("Item {i}"), "", "M", None)
                .unwrap();
            let affects_docs = (0..refs_per_item)
                .map(|j| format!("architecture/d{}.md", (i * refs_per_item + j) % DOCS))
                .collect();
            store
                .set_feature_definition(
                    "demo",
                    &item.code,
                    Some(FeatureDefinition {
                        statement: format!("Item {i}"),
                        affects_docs,
                        ..Default::default()
                    }),
                )
                .unwrap();
            // Entry times from before the first commit to the last, spread evenly.
            let entered = rfc3339(T0 - STEP + span * i as i64 / items as i64);
            let path = store.feature_path("demo", &item.status, &item.code);
            let text = std::fs::read_to_string(&path).unwrap();
            let text: Vec<String> = text
                .lines()
                .map(|l| {
                    if l.starts_with("created_at:") {
                        format!("created_at: {entered}")
                    } else {
                        l.to_string()
                    }
                })
                .collect();
            std::fs::write(&path, text.join("\n") + "\n").unwrap();
        }

        let repo = git2::Repository::open(&dir).unwrap();
        let mut index = repo.index().unwrap();
        index
            .add_all(["*"].iter(), git2::IndexAddOption::DEFAULT, None)
            .unwrap();
        index.write().unwrap();
        // The board's own first commit stays the root; the generated history grows from it.
        let mut parent = repo.head().ok().and_then(|h| h.peel_to_commit().ok());
        for i in 0..commits {
            let rel = store
                .project_dir("demo")
                .join("docs")
                .join(format!("architecture/d{}.md", i % DOCS));
            std::fs::write(&rel, format!("v{}", i + 1)).unwrap();
            let rel = rel
                .strip_prefix(repo.workdir().unwrap())
                .unwrap()
                .to_owned();
            index.add_path(&rel).unwrap();
            let tree = repo.find_tree(index.write_tree().unwrap()).unwrap();
            let sig = git2::Signature::new(
                "Ada",
                "ada@example.com",
                &git2::Time::new(T0 + i as i64 * STEP, 0),
            )
            .unwrap();
            let parents: Vec<&git2::Commit> = parent.iter().collect();
            let oid = repo
                .commit(Some("HEAD"), &sig, &sig, "docs", &tree, &parents)
                .unwrap();
            parent = Some(repo.find_commit(oid).unwrap());
        }
        index.write().unwrap();
        (store, dir)
    }

    /// The most the queue may take on the generated board: under a third of the 15.0 s measured
    /// before DEF-022, and under a second.
    const BUDGET: std::time::Duration = std::time::Duration::from_secs(1);

    /// DEF-022 R-4: the review queue on 2,500 commits, 70 items and 490 doc references.
    /// Run: `cargo test -p kanbanr-core --release review::perf -- --ignored --nocapture`
    // time-budget: the review queue on a long history
    #[test]
    #[ignore = "a timing measure; run it on its own in release"]
    fn review_on_a_board_with_many_commits_and_doc_refs() {
        let (store, dir) = generated_board(2_500, 70, 7);
        let counts = || {
            (
                crate::git::path_history_walks_of(&dir),
                crate::git::path_history_extends_of(&dir),
            )
        };
        let before = counts();
        let started = std::time::Instant::now();
        let queue = pending(&store, "demo", None).unwrap();
        let elapsed = started.elapsed();
        // MNT-014: the queue's history questions are answered from one shared walk of this HEAD.
        let after_queue = counts();
        assert_eq!(
            (after_queue.0 - before.0, after_queue.1 - before.1),
            (1, 0),
            "the queue walks the history once and extends nothing"
        );
        eprintln!("review::pending: {} entries in {elapsed:?}", queue.len());
        assert_eq!(queue.len(), 70);
        assert!(
            elapsed <= BUDGET,
            "{elapsed:?} is over the budget {BUDGET:?}"
        );

        // The shared history answers as the walk of each doc alone does.
        let project = store.load("demo").unwrap();
        let docs = store.project_dir("demo").join("docs");
        let history = crate::git::DocHistory::default();
        for f in &project.features {
            let since = f.entered_status_at();
            for doc in &f.definition.as_ref().unwrap().affects_docs {
                let path = docs.join(crate::readiness::affects_doc_key(doc));
                assert_eq!(
                    history.changed_since(&path, since),
                    crate::git::doc_changed_since_single_walk(&path, since),
                    "{} {doc}",
                    f.code
                );
            }
        }
        eprintln!("history: {:?}", history.stats());
        // MNT-014: the walk the queue made at this HEAD is kept, so this history opens the
        // repository and walks nothing, and nothing is extended (no commit came in between).
        assert_eq!(
            history.stats(),
            crate::git::HistoryStats { opens: 1, walks: 0 }
        );
        assert_eq!(counts(), after_queue, "the doc checks reuse the kept walk");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
