//! kanbanr CLI — driven by the Claude skill. It talks to a kanbanr **server** (the default), or in
//! **local mode** operates on the data folder directly via `kanbanr-core` with no server running
//! (auto-detected when no server is configured but a data dir is present; forced with `--local`).

mod backend;
mod buildrun;
mod editor;
mod hookhealth;
mod hooks;
mod measurescmd;
mod mergequeue;
mod mirror;
mod onboardcmd;
mod recover;
mod scm;
mod self_update;
mod skill;
mod walkthrough;

use backend::{Backend, Method};
use clap::{Args, Parser, Subcommand};
use kanbanr_core::coderepo;
use kanbanr_core::docs::DocFolder;
use kanbanr_core::project::{DataDirSource, Marker};
// The words of one simple shell command, with quotes removed: core's reader (FTR-059).
use kanbanr_core::shellwrap::shell_words;
use kanbanr_core::{Project, project};
use serde_json::{Map, Value, json};
use std::io::{IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

/// What `--version` prints: the release, and the build that release was made from (FEAT-088).
///
/// The tag alone cannot distinguish two builds of the same release, which is precisely what happens
/// when an asset is re-uploaded under one tag. `self-update` answers that by checksum; a person
/// reading `--version` answers it by this.
const VERSION: &str = concat!(
    env!("CARGO_PKG_VERSION"),
    " (",
    env!("KANBANR_GIT_SHA"),
    ", built ",
    env!("KANBANR_BUILD_DATE"),
    ")"
);

#[derive(Parser)]
#[command(
    name = "kanbanr",
    version = VERSION,
    about = "A system of record for agent-driven development: the board's CLI (HTTP client)"
)]
struct Cli {
    /// Project to operate on (default: $KANBANR_PROJECT, .kanbanr marker, or cwd name).
    #[arg(long, global = true)]
    project: Option<String>,
    /// Data folder (default: $KANBANR_DATA_DIR, the nearest .kanbanr marker's data_dir, or ./data).
    #[arg(long, global = true)]
    data_dir: Option<String>,
    /// Emit machine-readable JSON instead of human text.
    #[arg(long, global = true)]
    json: bool,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Show the commit identity (name + email) of this data folder.
    Whoami,
    /// One-shot setup: create the local data dir + git repo, set the commit identity, scaffold a
    /// first project, and select it here. Gets you to a working board in one command.
    ///
    /// Without --data-dir it asks where to keep the board (in a terminal), recommending a folder
    /// next to the project's git repo named `<repo>.kanbanr`; non-interactively it uses that
    /// recommendation. The choice is recorded in the `.kanbanr` marker.
    Init {
        /// Project name to scaffold (default: the current directory's name).
        name: Option<String>,
        #[arg(long)]
        description: Option<String>,
        /// Commit identity name (e.g. "Ada Lovelace").
        #[arg(long)]
        author: Option<String>,
        /// Commit identity email.
        #[arg(long)]
        email: Option<String>,
        /// Don't register kanbanr's Claude Code hooks (they're added to the global Claude Code
        /// settings once, and act only in kanbanr-tracked folders).
        #[arg(long)]
        no_hooks: bool,
        /// Repoint a folder that already names a different board. Without it, init refuses rather
        /// than overwriting the only pointer this project has to its board (FEAT-085).
        #[arg(long)]
        force: bool,
        /// The code repository the board README names and links (default: the folder's git
        /// remote). `""` records none.
        #[arg(long)]
        repository: Option<String>,
        /// `on`: the repository is private, so the README names it and never links it.
        #[arg(long, value_parser = ["on", "off"])]
        repository_private: Option<String>,
    },
    /// Replace this binary with the one the release publishes.
    ///
    /// Notices two different things: a newer version, and the SAME version rebuilt after this copy
    /// was installed — the second is invisible to a version comparison and is how an interim fix
    /// ships. Never runs on its own; every download is checksum-verified before anything is
    /// replaced. (FEAT-088)
    SelfUpdate {
        /// Report whether an update is available and exit — download nothing, change nothing.
        #[arg(long)]
        check: bool,
        /// Install this tag instead of the newest release. Also how you roll back.
        #[arg(long = "version", value_name = "TAG")]
        tag: Option<String>,
    },
    /// Claude Code adapter: the skill this program carries (FEAT-141): install it into Claude Code's personal
    /// skills folder, check it matches this program, or remove it. The release installers run
    /// `install`, and `self-update` keeps an installed copy in step.
    #[command(subcommand)]
    Skill(SkillCmd),
    /// The optional link to katalogr (FTR-016): is a `katalogr api` running, does it know what a
    /// doc's query blocks ask, and at which position would they be asked. kanbanr works fully
    /// without it.
    #[command(subcommand)]
    Katalogr(KatalogrCmd),
    /// The VS Code extension in the editors on this machine (FEAT-158): install the one this
    /// release carries into VS Code, VSCodium, Cursor or Windsurf. The installers run it with
    /// `--vscode`; `self-update` keeps an installed copy in step.
    #[command(subcommand)]
    Editor(EditorCmd),
    /// Processes — a workflow with its gates, as a file (FEAT-168): check one before it is applied,
    /// and list what a gate can ask for. Neither needs a board, so a process can be designed before
    /// the project exists.
    #[command(subcommand)]
    Process(ProcessCmd),
    /// Practice packs (FTR-033): the stack and engineering questions a project answers once, at
    /// setup or at the first design that needs each. List, show, check and save packs in the
    /// three libraries; add, remove and update the packs a project follows; ask what is open.
    #[command(subcommand)]
    Profile(ProfileCmd),
    /// The project's engineering baseline (FTR-033): the answers its packs recorded, as proposed
    /// revisions the person accepts on the Baseline page.
    #[command(subcommand)]
    Baseline(BaselineCmd),
    /// The person's planning decisions from the monitor pages (FTR-049): list them, show one,
    /// check it, or decline it with a reason. Carry one out with the plan command and
    /// `--decision PD-n`. Only the person records one, on the Plan or Releases page.
    #[command(subcommand)]
    Planning(PlanningCmd),
    /// The project's facts (FTR-005): its languages, runtimes, where it runs, its parts and its
    /// data. With no subcommand, prints the record.
    Facts {
        #[command(subcommand)]
        cmd: Option<FactsCmd>,
    },
    /// The content catalog (FTR-005): what the project documents, by question and perspective,
    /// each row with its source and drift protection. With no subcommand, prints its status.
    Catalog {
        #[command(subcommand)]
        cmd: Option<CatalogCmd>,
    },
    /// Walkthroughs that run themselves (FTR-037): a guide's runbook driven through a headless
    /// Claude Code session on a scratch project, every decision taken on the scratch board by a
    /// scripted person, everything captured, and the run's checks prepared on this board as one batch.
    #[command(subcommand)]
    Walkthrough(walkthrough::WalkthroughCmd),
    /// Set the commit identity (name + email) on this data repo.
    Identity {
        #[arg(long)]
        name: String,
        #[arg(long)]
        email: String,
    },
    /// Run the view daemon over this data folder. Read-only by default (a live web monitor); pass
    /// `--allow-writes` to make it a single-writer daemon that also accepts mutations. (FEAT-034)
    Serve {
        /// Address to bind (default: $KANBANR_BIND or 127.0.0.1:8080).
        #[arg(long)]
        bind: Option<String>,
        /// Built SPA directory to serve (default: $KANBANR_UI_DIR; omit to serve /api only).
        #[arg(long)]
        ui_dir: Option<String>,
        /// Opt-in: expose write routes and serialize all mutations through this one process
        /// (single-writer daemon). OFF by default — the default daemon only reads. (FEAT-034)
        #[arg(long)]
        allow_writes: bool,
        /// Accept writes on an address other machines can reach (default: refused). Also
        /// $KANBANR_ALLOW_REMOTE_WRITES. (DEF-026)
        #[arg(long)]
        allow_remote_writes: bool,
        /// A board to serve, read-only (FTR-040). Repeat for several; their projects are served
        /// together. Replaces the data folder; refused with --data-dir and --allow-writes.
        #[arg(long = "board", value_name = "PATH")]
        board: Vec<PathBuf>,
        /// Where the daemon asks katalogr for a doc's query blocks (default:
        /// $KANBANR_KATALOGR_URL, else http://127.0.0.1:7878). (FTR-016)
        #[arg(long, value_name = "URL")]
        katalogr_url: Option<String>,
    },
    /// Push local commits to the configured git remotes now (FEAT-034). Writes commit locally and
    /// push is debounced off the hot path by default; this flushes anything pending immediately.
    Sync,
    /// Open the live monitor in your browser (warns if it isn't running).
    Open {
        /// Report whether the monitor is up and accepts writes, and its Review and Releases
        /// addresses; opens nothing.
        #[arg(long)]
        check: bool,
    },
    /// Print the data folder (board) this directory uses. With --json, also where that came from,
    /// the recommended `<repo>.kanbanr` folder, and existing kanbanr folders next to the project.
    Where,
    /// Print the checkout's position: its commit plus a hash of what is uncommitted (FTR-003), the
    /// text katalogr computes byte for byte. Needs no board; run it from the project folder.
    Position,
    /// A view of the project at a position (FTR-003). `kanbanr view docs` draws the markdown docs
    /// under a folder at the live checkout, or at `--at`, with an ID that repeats whenever the
    /// position, the board and the question repeat. Exits 2 for a position text that is not one
    /// and 6 for a position no checkout here holds.
    View {
        /// Which view: `docs`.
        op: String,
        /// The folder whose markdown files are drawn.
        #[arg(long, default_value = "docs")]
        root: String,
        /// The most files drawn.
        #[arg(long = "max-nodes", default_value_t = 60)]
        max_nodes: usize,
        /// A position text (`<commit>` or `<commit>+<dirty>`): a clean commit is answered from the
        /// repository with nothing checked out; a dirty position only while the checkout is at it.
        #[arg(long)]
        at: Option<String>,
    },
    /// Show recent activity for the project (from its changelog).
    Activity,
    /// Show / test the notification events log for the project (FEAT-036). Events are emitted
    /// best-effort on state changes (feature added/moved/completed, dependents becoming ready).
    #[command(subcommand)]
    Events(EventsCmd),
    /// Manage git remotes for the data repo (sharing/centralization is via the remote).
    #[command(subcommand)]
    Remote(RemoteCmd),
    /// Create / configure / list projects.
    #[command(subcommand)]
    Project(ProjectCmd),
    /// Manage feature items.
    #[command(subcommand)]
    Feature(FeatureCmd),
    /// Move a feature to a new status (validated against the workflow).
    Move {
        code: String,
        status: String,
        /// Pass a status's gate that is not met, recording why (FEAT-113). The reason is stored in
        /// the item's history — a bypass that leaves a trace beats one that is silent.
        /// `--unapproved` is the older name.
        #[arg(long = "override", alias = "unapproved", value_name = "REASON")]
        unapproved: Option<String>,
    },
    /// Move one test along the TDD lifecycle: planned | red | green. Flip it when the test
    /// actually runs, not when you intend to write it. (FEAT-051)
    Test {
        code: String,
        requirement: String,
        test: String,
        state: String,
        /// The project revision the result was observed at; a green older than HEAD is stale.
        #[arg(long)]
        rev: Option<String>,
        /// A note kept with a manual test's result.
        #[arg(long)]
        note: Option<String>,
    },
    /// What hangs off a goal, an item, a requirement or a doc — and what is missing from it.
    /// (FEAT-057, FEAT-181)
    Trace {
        /// `G-2`, `FEAT-046`, `FEAT-046/R-2`, `architecture/data.md`, or `R-2` when the branch says
        /// which item.
        subject: Option<String>,
        /// Render the derived Zachman view for a milestone or item instead.
        #[arg(long)]
        zachman: bool,
    },
    /// Why does this code exist? Answers from the annotation on the line, else the trailer of the
    /// commit that wrote it, printing requirement → goal → purpose. (FEAT-057)
    Why {
        /// `src/thing.rs` or `src/thing.rs:42`.
        target: String,
    },
    /// Claude Code adapter: put the board's reasoning in front of the agent working on this project (FEAT-065):
    /// writes a generated, regenerable block into the project's CLAUDE.md.
    #[command(subcommand)]
    Claude(ClaudeCmd),
    /// Architecture decisions: documents that join the graph. (FEAT-057)
    #[command(subcommand)]
    Adr(AdrCmd),
    /// Record a lesson, or judge one that is already recorded (FEAT-055).
    #[command(subcommand)]
    Lesson(LessonCmd),
    /// The lessons worth reading right now, most believed first. Read these BEFORE starting work.
    Lessons {
        /// Only those that bear on this item (its labels, kind and goals).
        #[arg(long = "for")]
        for_item: Option<String>,
        /// Include retired ones — kept as a record, normally not surfaced.
        #[arg(long)]
        all: bool,
    },
    /// How a wave actually went (FEAT-054): scope growth by recorded cause, defects and escapes,
    /// cycle time, rework, evidence at completion, estimate against actual. Facts only — the
    /// narrative is yours to write, and `--write` leaves a section for it.
    Retro {
        /// A milestone code. Omit to use `--since` / `--label`, or neither for the whole board.
        milestone: Option<String>,
        /// Window, e.g. `14d` or an RFC3339 timestamp.
        #[arg(long)]
        since: Option<String>,
        #[arg(long)]
        label: Option<String>,
        /// One sprint's retro: its items (including those it carried out) and its burndown.
        #[arg(long)]
        sprint: Option<String>,
        /// Store the facts as a document in the board's retros/ folder.
        #[arg(long)]
        write: bool,
        /// List finished milestones whose retro has not been written.
        #[arg(long)]
        due: bool,
    },
    /// Sprints: timeboxes with a goal, a capacity and a burndown (FEAT-119). Only for projects that
    /// switch them on: `kanbanr config cadence --sprints on`.
    #[command(subcommand)]
    Sprint(SprintCmd),
    /// Releases: planned up front, cut from finished work (FEAT-120). Only for projects that switch
    /// them on: `kanbanr config cadence --releases on`.
    #[command(subcommand)]
    Release(ReleaseCmd),
    /// Gate results (FTR-002): the verdict of your CI, or of `make ci`, recorded against one
    /// commit. kanbanr runs no gate and asks no server; a release stage that requires
    /// `gate_passed` reads what was recorded here.
    #[command(subcommand)]
    Gate(GateCmd),
    /// Prepare the evidence for a decision that waits on the person (FTR-034): a sign-off's note, a
    /// promotion's what-you-checked, a CI result with its run link, a ratification's reason. The
    /// monitor shows it filled in beside the decision's button; the person confirms, edits or
    /// rejects it there. Preparing is not the decision, and there is no confirm command.
    #[command(subcommand)]
    Prepare(PrepareCmd),
    /// Where this project's decisions are taken, and what an agent may decide under a delegation
    /// (FTR-028). `show`, `propose`, `revoke` and `defaults` are anyone's; `mode`, `grant` and
    /// `review` are the person's own, refused inside an agent's session.
    #[command(subcommand)]
    Decisions(DecisionsCmd),
    /// Record that an item was sliced out of another, so a wave's growth can be accounted for.
    SplitFrom {
        code: String,
        /// The item it came from; omit to clear.
        parent: Option<String>,
    },
    /// Record what a defect cost and where it came from (FEAT-053). Whether it *escaped* is
    /// derived — it escaped if the work that introduced it had already been called done.
    Defect {
        code: String,
        /// low | medium | high | critical.
        #[arg(long)]
        severity: Option<String>,
        /// The item whose work introduced it — a fix that caused this points at that fix.
        #[arg(long)]
        introduced_by: Option<String>,
        /// Where it was found: a status, an environment, or "production".
        #[arg(long)]
        found_in: Option<String>,
        #[arg(long)]
        root_cause: Option<String>,
        /// Found after the work was called done. Derived from `--introduced-by` when omitted.
        #[arg(long)]
        escaped: bool,
        /// The commit or test that proves it is fixed.
        #[arg(long)]
        fixed_by: Option<String>,
        /// Remove the defect record.
        #[arg(long)]
        clear: bool,
    },
    /// Flow and quality, derived from what the board already records: throughput, cycle time,
    /// rework, defect escape rate and requirement coverage. Nothing here is self-reported.
    Report {
        /// Window, e.g. `14d` or an RFC3339 timestamp. Items are counted by when they finished.
        #[arg(long)]
        since: Option<String>,
        /// The slowest tests and those that slowed most since the last shipped release, from the
        /// kept run durations (FTR-058), instead of the flow report.
        #[arg(long)]
        tests: bool,
        /// How many tests each list of `--tests` shows.
        #[arg(long, default_value_t = 10, requires = "tests")]
        top: usize,
    },
    /// Record test results from a real run (FEAT-053). Reads a Claude Code PostToolUse payload on
    /// stdin, finds the test names the board is tracking, and flips their state to match what
    /// actually happened — so evidence is measured, never claimed. With `--junit`, reads a
    /// cargo-nextest JUnit report instead (FTR-058). Durations the run printed are kept.
    Capture {
        /// A cargo-nextest JUnit report to read instead of a hook payload on stdin.
        #[arg(long, value_name = "FILE")]
        junit: Option<PathBuf>,
        /// The project revision the run tested; the folder's HEAD when omitted.
        #[arg(long, value_name = "REV")]
        rev: Option<String>,
    },
    /// Is this item actually ready? Reports what it has not said and what it cannot yet show:
    /// missing dimensions, requirements with no test, unproven requirements, approval state.
    Check {
        /// One item; omit for every item currently in scope.
        code: Option<String>,
        /// Check a definition in a file instead of on the board — what CI runs on a contribution
        /// from someone who has no board access. `-` reads stdin.
        #[arg(long)]
        file: Option<String>,
    },
    /// Print the one-screen decision brief for an item: what is proposed, why, and how it will be
    /// verified. Read this BEFORE the work, not after. (FEAT-048)
    Review {
        /// One item; omit with `--pending` for every item whose definition is not yet agreed.
        code: Option<String>,
        /// Every item awaiting agreement, in one pass. Approval has to be cheap or it becomes
        /// theatre, and eleven invocations is not cheap.
        #[arg(long)]
        pending: bool,
        /// Review in the browser instead: starts the monitor with writes enabled and opens the
        /// review page, where the brief is rendered and the approve button is beside it.
        #[arg(long)]
        ui: bool,
    },
    /// Agree to an item that was built under a recorded `--unapproved` start (FEAT-080).
    ///
    /// Recorded as its own verdict, not as an ordinary approval: the gate exists to tell "we
    /// agreed, then built" from "we built, then agreed", and one verdict cannot. Only for items
    /// that actually took the bypass — it is not a shortcut around review.
    Ratify {
        code: String,
        /// Anything worth saying about agreeing after the fact.
        #[arg(long, default_value = "")]
        reason: String,
        /// Who is agreeing (default: this data folder's commit identity).
        #[arg(long)]
        by: Option<String>,
        /// The definition revision the user was shown (`kanbanr check <CODE> --json` gives it as
        /// `rev`). Refused if the definition changed since — what an agent passes (FEAT-159).
        #[arg(long)]
        rev: Option<String>,
        /// Take it under this delegation (`DLG-001`): for an agent, within a delegation the person
        /// granted (FTR-028). A person needs none.
        #[arg(long, value_name = "DLG")]
        under: Option<String>,
        /// Record it from the person's answer in the conversation: the pass (`P-…`) the hook
        /// made from it (FTR-035). For an agent; a person needs none.
        #[arg(long, value_name = "P", conflicts_with = "under")]
        pass: Option<String>,
    },
    /// Take back an approval (FEAT-069). The agreement goes; the record of having given it stays,
    /// and the item returns to what is awaiting review.
    Unapprove {
        code: String,
        /// Why it is being withdrawn. An agreement needs no reason; taking one back does.
        #[arg(long)]
        reason: String,
        /// Who is withdrawing it (default: this data folder's commit identity).
        #[arg(long)]
        by: Option<String>,
    },
    /// Record agreement to an item's definition as it currently stands. Editing the definition
    /// afterwards lapses the approval. (FEAT-048)
    Approve {
        code: String,
        /// Who is approving (defaults to the data repo's commit identity).
        #[arg(long)]
        by: Option<String>,
        /// The definition revision the user was shown (`kanbanr check <CODE> --json` gives it as
        /// `rev`). Refused if the definition changed since — what an agent passes (FEAT-159).
        #[arg(long)]
        rev: Option<String>,
        /// Take it under this delegation (`DLG-001`): for an agent, within a delegation the person
        /// granted (FTR-028). A person needs none.
        #[arg(long, value_name = "DLG")]
        under: Option<String>,
        /// Record it from the person's answer in the conversation: the pass (`P-…`) the hook
        /// made from it (FTR-035). For an agent; a person needs none.
        #[arg(long, value_name = "P", conflicts_with = "under")]
        pass: Option<String>,
    },
    /// Record a named sign-off a stage can require — "design-review", "release" (FEAT-114). It covers
    /// the definition as it stands: change the definition and the sign-off lapses.
    Signoff {
        code: String,
        /// The sign-off's name, as the workflow's gate asks for it.
        name: String,
        /// What was agreed, or where it was agreed.
        #[arg(long)]
        note: Option<String>,
        /// A board doc holding the record (minutes, a checklist).
        #[arg(long)]
        doc: Option<String>,
        /// Who is signing off (defaults to the data repo's commit identity).
        #[arg(long)]
        by: Option<String>,
        /// The definition revision the user was shown (`kanbanr check <CODE> --json` gives it as
        /// `rev`). Refused if the definition changed since — what an agent passes (FEAT-159).
        #[arg(long, conflicts_with = "withdraw")]
        rev: Option<String>,
        /// The spec revision the user was shown (`kanbanr review --pending --json` gives it as
        /// `spec_rev`). Refused if the spec changed since (FTR-023).
        #[arg(long, conflicts_with = "withdraw")]
        spec_rev: Option<String>,
        /// Take back a sign-off given in error (FEAT-182). The earlier one stays as history and
        /// stops counting. Needs --reason.
        #[arg(long, requires = "reason", conflicts_with_all = ["note", "doc"])]
        withdraw: bool,
        /// Why the sign-off no longer stands (with --withdraw).
        #[arg(long, requires = "withdraw")]
        reason: Option<String>,
        /// Take it under this delegation (`DLG-001`): for an agent, within a delegation the person
        /// granted (FTR-028). A person needs none.
        #[arg(long, value_name = "DLG", conflicts_with = "withdraw")]
        under: Option<String>,
        /// Record it from the person's answer in the conversation: the pass (`P-…`) the hook
        /// made from it (FTR-035). For an agent; a person needs none.
        #[arg(long, value_name = "P", conflicts_with_all = ["withdraw", "under"])]
        pass: Option<String>,
    },
    /// Manage a feature's persistent todo-lists (an epic can hold many).
    #[command(subcommand)]
    Todo(TodoCmd),
    /// Manage tasks within a feature's todo-list.
    #[command(subcommand)]
    Task(TaskCmd),
    /// Manage milestones.
    #[command(subcommand)]
    Milestone(MilestoneCmd),
    /// View / edit the project workflow configuration.
    #[command(subcommand)]
    Config(ConfigCmd),
    /// Manage project documentation (a tree of markdown files under docs/).
    #[command(subcommand)]
    Doc(DocCmd),
    /// Apply a bundle of operations in ONE call (new/edited FIs, moves, todo-lists + items,
    /// task states, doc changes). Reads a JSON bundle from --file or stdin.
    Batch {
        /// Path to a JSON file; if omitted, reads the bundle from stdin.
        #[arg(long)]
        file: Option<String>,
        /// Commit message for this bundle (server frames one if omitted).
        #[arg(long)]
        message: Option<String>,
        /// Validate the bundle and report what it would create or skip, writing nothing.
        #[arg(long)]
        dry_run: bool,
    },
    /// Retrospective onboarding (FTR-131): bring a project with history onto its board, items,
    /// moves and releases under their original dates, in previewed parts, then close the import.
    /// Original dates are taken nowhere else.
    #[command(subcommand)]
    Onboard(OnboardCmd),
    /// The project charter: why this project exists, its goals, stakeholders and non-goals.
    /// Work items link goals by id, so the board can show what each item serves. (FEAT-046)
    #[command(subcommand)]
    Charter(CharterCmd),
    /// Claude Code adapter: register Kanbanr's hooks (SessionStart: recover the board; Stop: nudge to record
    /// work) in the global Claude Code settings. `kanbanr init` does this automatically.
    #[command(subcommand)]
    Hooks(HooksCmd),
    /// Mirror this project's features to GitHub issues via `gh` (kanbanr → GitHub, one way).
    #[command(subcommand)]
    Mirror(MirrorCmd),
    /// Tie the code repo to the board: hooks that require a reference, and the checks they run.
    #[command(subcommand)]
    Git(GitCmd),
    /// Begin work on an item: branch for it, and move it into an active status. The branch is how
    /// everything else knows what you are working on. (FEAT-056)
    Start {
        code: String,
        /// The status to move it to (default: the first active status on the board).
        #[arg(long)]
        to: Option<String>,
        /// Move the item without creating or switching a branch.
        #[arg(long)]
        no_branch: bool,
        /// Start past a gate that is not met, recording why. The reason stays on the item.
        /// `--unapproved` is the older name.
        #[arg(long = "override", alias = "unapproved", value_name = "REASON")]
        unapproved: Option<String>,
    },
    /// Finish an item: refuse while tasks are open or requirements are unproven, then move it to
    /// a terminal status. Merging stays yours. (FEAT-056)
    Finish {
        /// Defaults to the item this branch belongs to.
        code: Option<String>,
    },
    /// Commit with the board reference filled in from the current branch. (FEAT-056)
    Commit {
        #[arg(short, long)]
        message: String,
        /// Stage every tracked change first (`git commit -a`).
        #[arg(short, long)]
        all: bool,
        /// Reference something more precise than the item: `R-2`, `TL-001/T3`, or another item's
        /// code. Repeatable.
        #[arg(long = "ref")]
        refs: Vec<String>,
    },
    /// List the tests the board is tracking and check each name still exists in the project (run
    /// it in the project folder). `--write` returns a green whose test has vanished to `planned`,
    /// because evidence from a test nobody can run is not evidence. (FEAT-053)
    Tests {
        #[arg(long)]
        write: bool,
    },
    /// List imported features' sources and check whether file sources still exist in the project
    /// (run it in the project folder). `--write` records `missing_since` on sources that are gone
    /// (and clears it when they're back), so the monitor can label them. (FEAT-042)
    Sources {
        #[arg(long)]
        write: bool,
    },
    /// Export a feature item as markdown or JSON (agent-ready).
    Export {
        code: String,
        #[arg(long, default_value = "md")]
        format: String,
    },
    /// Print a text kanban board for the project.
    Board,
    /// The plan to resume from, sized for a session start (DEF-093): work in progress, what waits
    /// for you, the sprint and release, and where to read more.
    Recover {
        /// The most bytes to print (default: $KANBANR_SESSION_BUDGET, else 8000; never below 2000).
        #[arg(long)]
        budget: Option<usize>,
    },
    /// List features that are ready to work (all dependencies terminal). (FEAT-027)
    Ready {
        /// Span every project (portfolio-wide) instead of just the current one.
        #[arg(long)]
        all_projects: bool,
        /// List tasks instead of items: running, free to start now, and why the rest wait
        /// (FTR-060).
        #[arg(long, conflicts_with = "all_projects")]
        tasks: bool,
        /// With `--tasks`: propose up to N conflict-free tasks to start together, critical path
        /// first.
        #[arg(long, requires = "tasks")]
        lanes: Option<usize>,
    },
    /// List features that are blocked (a dependency is not yet terminal). (FEAT-027)
    Blocked {
        /// Span every project (portfolio-wide) instead of just the current one.
        #[arg(long)]
        all_projects: bool,
    },
    /// Print the dependency graph as Graphviz DOT or JSON. (FEAT-027)
    Graph {
        /// Output format: `json` (default) or `dot`.
        #[arg(long, default_value = "json")]
        format: String,
        /// Span every project (portfolio-wide) instead of just the current one.
        #[arg(long)]
        all_projects: bool,
    },
    /// List features downstream of (impacted by) a feature — its transitive dependents. (FEAT-027)
    Impact { code: String },
    /// Search features with rich filters + full-text, in one project or across all. (FEAT-032)
    Query(QueryArgs),
    /// Print a Mermaid `gantt` diagram of the schedule (dates/sequencing + critical path). (FEAT-035)
    Gantt {
        /// Span every project (portfolio-wide, sectioned by project) instead of just the current one.
        #[arg(long)]
        all_projects: bool,
    },
    /// Print the critical path (longest dependency chain) and per-task schedule offsets. (FEAT-035)
    CriticalPath {
        /// Span every project (portfolio-wide) instead of just the current one.
        #[arg(long)]
        all_projects: bool,
    },
    /// The flow plan in agent-hours (FTR-061): what is left and the critical path through the
    /// scope's tasks, what runs, what is ready and what each blocked task waits on, and how long
    /// the work takes with 1, 4 and 8 lanes, bounded by build slots. Never a calendar date: the
    /// only dates shown are those a person set. The running sprint, else every open item.
    Plan {
        /// Plan this sprint's items.
        #[arg(long, conflicts_with_all = ["release", "milestone", "open"])]
        sprint: Option<String>,
        /// Plan this release's items.
        #[arg(long, conflicts_with_all = ["milestone", "open"])]
        release: Option<String>,
        /// Plan this milestone's items.
        #[arg(long, conflicts_with = "open")]
        milestone: Option<String>,
        /// Plan every open item.
        #[arg(long)]
        open: bool,
        /// Lane counts to forecast, comma-separated (default 1,4,8 and the sprint's own lanes).
        #[arg(long, value_delimiter = ',')]
        lanes: Option<Vec<usize>>,
        /// Build slots (default: the sprint's, else the project's build settings here).
        #[arg(long)]
        slots: Option<usize>,
        /// The part of a task's time spent in builds, over 0 and at most 1 (default: measured
        /// once five tasks have builds, else 0.25).
        #[arg(long)]
        build_share: Option<f64>,
        /// Add each task's actuals from the task log: agent, build and wait time, rework, red
        /// builds, tokens and cost.
        #[arg(long)]
        actuals: bool,
    },
    /// Write or refresh the board's README: what this repository is, its projects, and how to
    /// install kanbanr and see it as a board (FEAT-201). Text outside its markers is kept.
    Readme,
    /// Bring a board written before schema 5 up to date, once (FEAT-187): every approval and
    /// sign-off is re-pinned to its canonical revision, read from the board's own history, and every
    /// file is rewritten, in one commit. Every other command refuses such a board until this has run.
    /// What history cannot vouch for reads as lapsed, and is reported.
    Migrate,
    /// Scan for integrity problems (dangling deps, unknown milestones, outdated schema). (FEAT-037)
    /// Defaults to the current/selected project; pass --all-projects for the whole portfolio.
    Doctor {
        /// Scan every project in the portfolio.
        #[arg(long)]
        all_projects: bool,
    },
    /// List the docs and items that name something work changed and have not changed since
    /// (FTR-013): for each item with commits since a date, the linked texts that hold a flag,
    /// route, setting, stage or file name it changed. It flags what to read and never judges it;
    /// it exits 0 whatever it finds. Run it from the project folder.
    Drift {
        /// Look at commits since this date (YYYY-MM-DD, from the start of that day, UTC) or date and
        /// time. Default: the latest shipped release's tag date, else 60 days back; with --item, all
        /// of that item's history.
        #[arg(long)]
        since: Option<String>,
        /// Only this item's commits.
        #[arg(long)]
        item: Option<String>,
    },
    /// Rebuild the per-project index cache (index.yaml) from the source-of-truth files. (FEAT-033)
    /// A maintenance command; defaults to the current/selected project, --all-projects for all.
    Index {
        /// Rebuild the index for every project in the portfolio.
        #[arg(long)]
        all_projects: bool,
    },
    /// Portfolio / program hierarchy: cross-project rollups & board. (FEAT-030)
    #[command(subcommand)]
    Portfolio(PortfolioCmd),
    /// Agent scopes (FEAT-214): what one sub-agent may do. The coordinator issues one per agent;
    /// the agent claims it in its own worktree; every board write, commit and push from there is
    /// checked against it.
    #[command(subcommand)]
    Scope(ScopeCmd),
    /// Builds shared across agents on one machine (FTR-062): a command run through `build run`
    /// waits for one of the project's build slots, a task on the critical path first, and its
    /// wait and run time go to the repository's build log. Nothing here writes the board.
    #[command(subcommand)]
    Build(BuildCmd),
}

#[derive(Subcommand)]
enum BuildCmd {
    /// Run a command once a build slot is free, and record it: `kanbanr build run -- cargo test
    /// -p kanbanr-core`. Exits with the command's status.
    Run {
        /// The task the build is for, `CODE/TL-001/T3`. Default: the task of the agent scope
        /// bound to this worktree, if any.
        #[arg(long)]
        task: Option<String>,
        /// What the command is: build | check | test.
        #[arg(long, default_value = "build", value_parser = ["build", "check", "test"])]
        kind: String,
        /// The command and its arguments, after `--`.
        #[arg(trailing_var_arg = true, allow_hyphen_values = true, required = true)]
        cmd: Vec<String>,
    },
    /// The build slots and who holds them, the builds waiting, and the waits that apply here.
    Status,
    /// The repository's build log, oldest first.
    Log {
        /// Only this task's runs, `CODE/TL-001/T3`.
        #[arg(long)]
        task: Option<String>,
        /// Only runs from this time on: a date (`2026-11-17`) or an RFC 3339 time.
        #[arg(long)]
        since: Option<String>,
    },
    /// Wait p50 and p90, and run p50 and red runs by kind, from the build log.
    Stats {
        /// Only runs from this time on: a date or an RFC 3339 time.
        #[arg(long)]
        since: Option<String>,
    },
    /// The checks a change needs, from the files it touches and cargo's dependency graph, and
    /// why: task (the changed modules), merge (the changed crates and their dependents) or line
    /// (the full suite).
    Affected {
        #[arg(long, default_value = "task", value_parser = ["task", "merge", "line"])]
        tier: String,
        /// Compare with this revision. Default: the item branch under a task scope, the item's
        /// line under an item scope, else main.
        #[arg(long)]
        base: Option<String>,
    },
    /// Run the checks `build affected` names, cheapest first, each through a build slot. Exits
    /// non-zero when any failed.
    Check {
        #[arg(long, default_value = "task", value_parser = ["task", "merge", "line"])]
        tier: String,
        /// Compare with this revision (see `build affected`).
        #[arg(long)]
        base: Option<String>,
    },
    /// The built web monitor for this worktree's web sources: the bundle kept on this machine
    /// for them, else built once (`npm ci` when needed, `npm run build`, through a build slot)
    /// and kept. Builds whose sources have a kept bundle get it as `KANBANR_UI_DIST`. Prints the
    /// bundle's folder.
    Web {
        /// Build again even when a bundle is kept for these sources.
        #[arg(long)]
        force: bool,
    },
    /// The merge queue: branches integrate into their target one checked batch at a time, each
    /// merged onto the last in the queue's own worktree, so parallel work does not break the line.
    #[command(subcommand)]
    Queue(QueueCmd),
    /// Time builds before (plain cargo) and after (slots, build environment, the project's cache
    /// server), each in a fresh worktree at HEAD, and keep every row in the build log: cold (check
    /// the core crate), warm (touch its lib.rs, check again), task (one module's tests), slots
    /// (three task checks at once under 2 slots × 5 jobs and 3 × 3). A heavy job: run it alone.
    Bench {
        /// cold | warm | task | slots; repeatable. Default: all. warm and task bring cold.
        #[arg(long, value_parser = ["cold", "warm", "task", "slots"])]
        scenario: Vec<String>,
    },
}

#[derive(Subcommand)]
enum QueueCmd {
    /// Queue a branch: `CODE/TL-001/T3` (the task branch, into its item branch), `CODE` (the item
    /// branch, into its line) or a branch name.
    Add { target: String },
    /// The queue's entries and their states.
    List,
    /// Integrate the queue, batch by batch: merge, check (`build check`), move the target only
    /// when green. Never pushes.
    Run {
        /// One batch only.
        #[arg(long)]
        once: bool,
    },
    /// Take an entry (`MQ-3`) out of the queue.
    Remove { id: String },
}

#[derive(Subcommand)]
enum ScopeCmd {
    /// Issue a scope for a sub-agent: prints its id, then the brief to paste at the top of the
    /// agent's brief. A build scope's item must be at the build stage; its branch is found or made.
    Issue {
        /// design (reads only) or build (its item's tasks and tests, commits on its branch).
        role: String,
        code: String,
        /// How long it lasts: `8h` (the default), `2d`; 72 hours at most.
        #[arg(long = "for", value_name = "DURATION")]
        duration: Option<String>,
        /// What the agent is for, shown in the brief.
        #[arg(long)]
        note: Option<String>,
        /// Bind it to this worktree at once, when it already exists.
        #[arg(long)]
        worktree: Option<PathBuf>,
        /// Cover one task of the item (`T3`, or `TL-001/T3`), on its own branch made from the
        /// item's: the agent records only that task's state (FTR-060).
        #[arg(long)]
        task: Option<String>,
    },
    /// Bind a scope to this worktree: the agent's first command. A build agent is switched to its
    /// item's branch.
    Claim { id: String },
    /// Which scope applies in this folder, and what it allows.
    Here,
    /// The project's scopes: those in force, or every one with --all.
    List {
        #[arg(long)]
        all: bool,
        /// Only this item's.
        #[arg(long)]
        item: Option<String>,
    },
    /// One scope, as recorded.
    Show { id: String },
    /// The brief of a scope, to paste into an agent's brief.
    Brief { id: String },
    /// Revoke a scope: nothing more is recorded under it.
    Revoke {
        id: String,
        #[arg(long)]
        reason: Option<String>,
    },
    /// Renew a scope for a while from now.
    Renew {
        id: String,
        #[arg(long = "for", value_name = "DURATION")]
        duration: String,
    },
    /// Build scopes whose branch has commits newer than their item's last task change. `--brief`
    /// prints one line each and nothing when there are none (for the session hooks).
    Drift {
        #[arg(long)]
        brief: bool,
    },
}

#[derive(Subcommand)]
enum PortfolioCmd {
    /// Show the portfolio index (workspace metadata + programs and their projects).
    Show,
    /// Show task-based rollups: milestone% → project% → program% → portfolio%.
    Rollups,
    /// Show the cross-project board (features grouped into normalized lanes).
    Board,
    /// Declare/replace a program in workspace.yaml (a write).
    AddProgram {
        /// Program id.
        id: String,
        /// Display name (defaults to the id).
        #[arg(long)]
        name: Option<String>,
        #[arg(long)]
        description: Option<String>,
        /// Comma-separated project ids belonging to this program.
        #[arg(long)]
        projects: Option<String>,
    },
}

#[derive(Subcommand)]
enum EventsCmd {
    /// List recent notification events for the project (newest first).
    List {
        /// Maximum number of events to show (default 25).
        #[arg(long)]
        limit: Option<usize>,
    },
    /// Emit a sample event to verify the log + any configured webhook delivery (FEAT-036). Writes a
    /// test event to the project's events log and POSTs it to every configured webhook.
    Test,
}

#[derive(Subcommand)]
enum KatalogrCmd {
    /// What a client finds at katalogr's address, in one sentence, and the position a doc's query
    /// blocks would be asked at. Exits 0 whatever it finds: an absent katalogr is not an error.
    Status {
        /// Print the answer as JSON.
        #[arg(long)]
        json: bool,
    },
}

#[derive(Subcommand)]
enum SkillCmd {
    /// Write the skill to `~/.claude/skills/kanbanr` (or `$CLAUDE_CONFIG_DIR/skills/kanbanr`),
    /// replacing a copy kanbanr installed earlier; a folder kanbanr did not write is left alone.
    Install {
        /// Only update a copy kanbanr already installed — what `self-update` runs.
        #[arg(long)]
        if_installed: bool,
    },
    /// Is the skill installed, and does it match this program?
    Status,
    /// Remove the copy kanbanr installed (never one it did not).
    Uninstall,
}

#[derive(Subcommand)]
enum EditorCmd {
    /// Download this release's .vsix, check it against SHA256SUMS, and install it into every editor
    /// found on PATH (code, codium, cursor, windsurf), or only the ones named.
    Install {
        /// An editor command to install into; repeatable. Default: every one found on PATH.
        #[arg(long = "editor")]
        editors: Vec<String>,
        /// Only where the extension is already installed — what `self-update` runs.
        #[arg(long)]
        if_installed: bool,
    },
}

#[derive(Subcommand)]
enum ProcessCmd {
    /// Every process this board can apply (FEAT-169): its own library, your personal one
    /// (`~/.kanbanr/processes`), and the built-in ones — with versions and the projects using each.
    List,
    /// A process's file, working agreement and diagram, found by name: the board's first, then
    /// yours, then the built-in one.
    Show { name: String },
    /// Save a process by name, to the board (shared through its remote; the default) or to your
    /// personal library with `--personal`. From a file, from a project's workflow, or by default
    /// from this project's. It must check clean; the version goes up only when the content changed.
    Save {
        name: String,
        /// A process file to save, or `-` to read it from stdin.
        #[arg(long, conflicts_with = "from_project")]
        from_file: Option<String>,
        /// Save this project's current workflow (default: the project here).
        #[arg(long)]
        from_project: Option<String>,
        /// Keep it in your personal library instead of on the board.
        #[arg(long)]
        personal: bool,
        /// What the process is for, in a sentence.
        #[arg(long)]
        description: Option<String>,
    },
    /// Which saved process this project uses, and whether it has moved on or the project's
    /// workflow was edited since (FEAT-170).
    Status {
        /// Print only what needs attention, and nothing when all is current — for the session hook.
        #[arg(long)]
        if_changed: bool,
    },
    /// What differs between this project's workflow and its saved process's current version, or
    /// the process named.
    Diff { name: Option<String> },
    /// Apply the saved process's current version to this project. Only when asked: a process
    /// change never reaches a project by itself. Refused while a status it would remove still
    /// holds items.
    Update,
    /// Every condition a gate can require, with when it passes and what it can be narrowed by —
    /// the choices to offer someone designing their process.
    Checks,
    /// Check a process without applying it: every problem the board would refuse it for, then its
    /// working agreement and diagram. Takes a file, or a process's name. Changes nothing; exits
    /// non-zero when there is a problem. Run where a board is, it also names statuses the file
    /// would remove that still hold this project's items.
    Check {
        /// A process file (as `config workflow --export` writes), `-` to read one from stdin, or a
        /// process's name.
        source: String,
    },
}

#[derive(Subcommand)]
enum ProfileCmd {
    /// Every practice pack this board can apply: its own library (`profiles/`), your personal one
    /// (`~/.kanbanr/profiles`), and the built-in ones, with versions and the projects following
    /// each.
    List,
    /// A pack's file, found by name: the board's first, then yours, then the built-in one.
    Show { name: String },
    /// Check a pack without applying it: its problems, then its warnings, or "checks clean".
    /// Takes a file, `-` to read one from stdin, or a pack's name. Changes nothing; exits non-zero
    /// when there is a problem.
    Check { source: String },
    /// Save a pack by name, to the board (the default) or to your personal library with
    /// `--personal`: from a file, or by default this project's applied copy of the pack. It must
    /// check clean; the version goes up only when the content changed.
    Save {
        name: String,
        /// A pack file to save, or `-` to read it from stdin.
        #[arg(long)]
        from_file: Option<String>,
        /// Keep it in your personal library instead of on the board.
        #[arg(long)]
        personal: bool,
        /// What the pack is for, in a sentence.
        #[arg(long)]
        description: Option<String>,
    },
    /// Follow a pack in this project: the board's, yours or the built-in one by that name.
    Add { name: String },
    /// Stop following a pack. Its answers and entries stay, and come back if it is added again.
    Remove { name: String },
    /// What to ask now, as JSON: the open areas of the packs this project follows, with the
    /// detected option first, else the recommended one, in dialogs of at most four. Changes
    /// nothing.
    Ask {
        /// `setup` (the default without an item) or `first_need`.
        #[arg(long)]
        at: Option<String>,
        /// The item whose Design is read for what it touches; implies `first_need`.
        #[arg(long)]
        item: Option<String>,
        /// An answers file (or `-`) whose answers count as given, so the next dialog is asked.
        #[arg(long)]
        answers: Option<String>,
        /// Explain an area instead: each option's `why`, `fits_when` and `costs`, with the facts
        /// and files that bear on it.
        #[arg(long)]
        explain: Option<String>,
    },
    /// The packs this project follows and whether their libraries have moved on.
    Status {
        /// Print only what needs attention, and nothing when all is current — for the session hook.
        #[arg(long)]
        if_changed: bool,
    },
    /// What differs between this project's applied copy of a pack and its library's current one:
    /// the pack named, or every pack it follows.
    Diff { name: Option<String> },
    /// Adopt the library's current copy of a pack (or of every pack the project follows). Only
    /// when asked; every answer is kept.
    Update {
        name: Option<String>,
        /// Say what it would change, and change nothing.
        #[arg(long)]
        dry_run: bool,
    },
}

#[derive(Subcommand)]
enum BaselineCmd {
    /// The baseline: the packs, each area with its status and entries, and every revision.
    Show,
    /// Propose answers as a revision. It is inert until the person accepts it on the Baseline page.
    Propose {
        /// The answers file (YAML: `item`, `note`, `answers: [{area, options: [..]}, {area,
        /// later: true}, {area, not_applicable: <reason>}]`), or `-` to read it from stdin.
        #[arg(long)]
        answers: String,
        /// The item whose design asked (overrides the file's `item`).
        #[arg(long)]
        item: Option<String>,
        /// A note kept with the revision (overrides the file's `note`).
        #[arg(long)]
        note: Option<String>,
    },
    /// Accept a proposed revision: the person's own, on the Baseline page or in their terminal.
    Accept {
        id: String,
        /// The revision's content hash as you saw it (default: as it stands now).
        #[arg(long)]
        rev: Option<String>,
    },
    /// Withdraw a proposed revision, with the reason. The record stays.
    Withdraw {
        id: String,
        #[arg(long)]
        reason: String,
    },
}

#[derive(Subcommand)]
enum PlanningCmd {
    /// The planning decisions, oldest first, one line each with its state.
    List {
        /// Only those in this state.
        #[arg(long, value_parser = ["pending", "carried", "declined"])]
        state: Option<String>,
    },
    /// One decision: what it plans, who made it, and what became of it.
    Show { id: String },
    /// Check a decision against frozen scope, closed sprints, dependencies, capacity and dates,
    /// changing nothing: its problems (reasons to decline), warnings and the nearest valid move.
    Check { id: String },
    /// Decline a pending decision, with the reason and the nearest valid move.
    Decline {
        id: String,
        #[arg(long)]
        reason: String,
        /// The nearest valid move, `ACTION:TARGET` (e.g. `into-release:v0.9.0`, `into-sprint:SP-004`,
        /// `out-of-sprint`).
        #[arg(long, value_name = "ACTION:TARGET")]
        nearest: Option<String>,
    },
}

#[derive(Subcommand)]
enum RemoteCmd {
    /// Add a git remote (commits are pulled+pushed to it after each write).
    Add { name: String, url: String },
    /// List configured remotes.
    List,
    /// Remove a git remote.
    Remove { name: String },
    /// Show or set when this board is pushed to its remotes (FEAT-142): `auto` after every change,
    /// `debounce[:N]` once it is N commits ahead (the default, 10), `off` only on `kanbanr sync`.
    /// Kept in the board's own git config, so it is this machine's choice; `KANBANR_PUSH`
    /// overrides it for one command.
    PushPolicy { policy: Option<String> },
}

#[derive(Subcommand)]
enum ProjectCmd {
    /// Create and configure a project.
    Init {
        name: String,
        #[arg(long)]
        description: Option<String>,
        #[arg(long, value_delimiter = ',')]
        statuses: Option<Vec<String>>,
        #[arg(long, value_delimiter = ',')]
        displayed_states: Option<Vec<String>>,
        #[arg(long)]
        default_state: Option<String>,
        /// Statuses that are functionally inert (no-op) dispositions; always non-displayed.
        #[arg(long, value_delimiter = ',')]
        no_op_states: Option<Vec<String>>,
        /// Use a named workflow preset instead of the default (FEAT-116): scheduled, togaf, pdca or
        /// design-control. `kanbanr config workflow --preset list` describes them.
        #[arg(long)]
        workflow: Option<String>,
    },
    /// Update a project's display name / description.
    Edit {
        name: String,
        #[arg(long = "name")]
        new_name: Option<String>,
        #[arg(long)]
        description: Option<String>,
        /// The code repository the board README names and links; `""` removes it.
        #[arg(long)]
        repository: Option<String>,
        /// `on`: the repository is private, so the README names it and never links it.
        #[arg(long, value_parser = ["on", "off"])]
        repository_private: Option<String>,
    },
    /// List all projects.
    List,
    /// Delete a project (only allowed when it has no feature items and no milestones).
    Delete { name: String },
    /// Write a .kanbanr marker in the current directory selecting this project.
    Use { name: String },
    /// Export the WHOLE project as a portable markdown bundle (board + milestones + every feature).
    Export {
        #[arg(long, default_value = "md")]
        format: String,
    },
}

#[derive(Subcommand)]
enum FeatureCmd {
    /// Record why an item exists, what must be true, and how it is verified (FEAT-047).
    /// Reads YAML or JSON from --file (or stdin). `--template` prints a skeleton for a kind
    /// instead of writing; `--clear` removes the block.
    Define {
        code: String,
        #[arg(long)]
        file: Option<String>,
        #[arg(long)]
        clear: bool,
        /// Print a skeleton for this kind and exit (feature | defect | chore | docs | recurring).
        #[arg(long)]
        template: bool,
        /// Which shape the template should take (default: feature, the strictest).
        #[arg(long)]
        kind: Option<String>,
    },
    /// Print the skeleton a kind's Design starts from, with the subsections its `design_sections`
    /// check asks for (FTR-006). Writes nothing.
    Design {
        /// Print the skeleton (the only thing this prints).
        #[arg(long)]
        template: bool,
        /// The kind: feature (default), defect, chore, docs or spike; bug, refactor and recurring
        /// are read as defect and chore.
        #[arg(long)]
        kind: Option<String>,
    },
    /// Add a feature item (a milestone is required; code auto-generates if omitted).
    Add {
        #[arg(long)]
        title: String,
        /// The milestone this feature belongs to (required).
        #[arg(long)]
        milestone: String,
        #[arg(long)]
        spec: Option<String>,
        #[arg(long)]
        spec_file: Option<String>,
        #[arg(long)]
        code: Option<String>,
        /// Work kind (feature / chore / bug / refactor / docs / recurring …), and, when the
        /// project maps kinds (`config codes`), the code's prefix: set it here, a later change
        /// does not rename.
        #[arg(long)]
        kind: Option<String>,
        /// Priority (low / medium / high …).
        #[arg(long)]
        priority: Option<String>,
        /// Planned start date (ISO date, e.g. 2026-07-01) for scheduling/Gantt.
        #[arg(long)]
        start: Option<String>,
        /// Due date (free text, e.g. an ISO date).
        #[arg(long)]
        due: Option<String>,
        /// Estimated effort in days (used as the Gantt/scheduling duration; default 1).
        #[arg(long)]
        estimate: Option<f64>,
        /// Estimated size in story points (FEAT-121; a value <= 0 clears it).
        #[arg(long)]
        points: Option<f64>,
        /// Feedback on a shipped release (FEAT-120): records the version it was found in, the
        /// same field a defect record uses.
        #[arg(long, value_name = "VERSION")]
        found_in: Option<String>,
        /// Assignee (the person/agent owning this feature).
        #[arg(long)]
        assignee: Option<String>,
        /// Owning team.
        #[arg(long)]
        team: Option<String>,
        /// Labels/tags (comma-separated).
        #[arg(long, value_delimiter = ',')]
        labels: Option<Vec<String>>,
        /// Feature codes this one is blocked by (comma-separated; must exist, no cycles).
        #[arg(long, value_delimiter = ',')]
        depends_on: Option<Vec<String>>,
    },
    /// List feature items (optionally filtered).
    List {
        #[arg(long)]
        status: Option<String>,
        #[arg(long)]
        milestone: Option<String>,
        /// Filter to features with this assignee.
        #[arg(long)]
        assignee: Option<String>,
        /// Filter to features with this team.
        #[arg(long)]
        team: Option<String>,
    },
    /// Show a single feature item (rendered markdown).
    Show { code: String },
    /// Edit a feature item.
    Edit {
        code: String,
        #[arg(long)]
        title: Option<String>,
        #[arg(long)]
        spec: Option<String>,
        #[arg(long)]
        spec_file: Option<String>,
        /// Rename the item; the old code is kept as an alias, so references to it still resolve.
        #[arg(long = "code")]
        new_code: Option<String>,
        /// Move the feature to a different (existing) milestone.
        #[arg(long)]
        milestone: Option<String>,
        /// Work kind (empty string clears).
        #[arg(long)]
        kind: Option<String>,
        /// Priority (empty string clears).
        #[arg(long)]
        priority: Option<String>,
        /// Planned start date (ISO date; empty string clears).
        #[arg(long)]
        start: Option<String>,
        /// Due date (empty string clears).
        #[arg(long)]
        due: Option<String>,
        /// Estimated effort in days (a value <= 0 clears it).
        #[arg(long)]
        estimate: Option<f64>,
        /// Estimated size in story points (FEAT-121; a value <= 0 clears it).
        #[arg(long)]
        points: Option<f64>,
        /// Assignee (empty string clears).
        #[arg(long)]
        assignee: Option<String>,
        /// Owning team (empty string clears).
        #[arg(long)]
        team: Option<String>,
        /// Replace labels (comma-separated).
        #[arg(long, value_delimiter = ',')]
        labels: Option<Vec<String>>,
        /// Replace blocked-by feature codes (comma-separated; must exist, no cycles).
        #[arg(long, value_delimiter = ',')]
        depends_on: Option<Vec<String>>,
    },
    /// Bring old items to their kinds' code prefixes (FTR-056): print the plan, one line per
    /// rename, with its rev. Writes nothing. `--apply --rev <REV>` is the person's own decision,
    /// refused to an agent in every mode: the agent shows the plan, then `kanbanr prepare recode`.
    Recode {
        /// Apply the plan named by `--rev`, as one board commit. Each item keeps its old code
        /// as an alias.
        #[arg(long, requires = "rev")]
        apply: bool,
        /// The plan's rev, as printed. A plan that changed since is refused.
        #[arg(long, value_name = "REV", requires = "apply")]
        rev: Option<String>,
    },
    // (Feature items are permanent — there is intentionally no `feature delete`.)
}

#[derive(Subcommand)]
enum TodoCmd {
    /// Add a todo-list to a feature (code auto-generates as TL-001, …).
    Add {
        feature: String,
        #[arg(long)]
        description: Option<String>,
        #[arg(long)]
        code: Option<String>,
    },
    /// List a feature's todo-lists (newest first).
    List { feature: String },
    /// Mirror the item's Design implementation tasks into a todo-list (FTR-060): a dry run lists
    /// each task as new, changed or unchanged; `--apply` adds and edits them in one batch. Never
    /// changes a task's state, and never deletes a task the Design no longer names.
    FromDesign {
        code: String,
        /// The list to mirror into. Default: the list whose description starts "Build (from the
        /// Design", else the newest list, else a new one.
        #[arg(long)]
        todo: Option<String>,
        /// Write the changes (one batch, one commit). Without it, only the plan is printed.
        #[arg(long)]
        apply: bool,
    },
}

#[derive(Subcommand)]
enum TaskCmd {
    /// Add a task to a feature's todo-list.
    Add {
        feature: String,
        todo: String,
        #[arg(long)]
        text: String,
        #[arg(long)]
        key: Option<String>,
        /// The tasks it waits on, comma-separated: `T1`, `TL-002/T2`, `FTR-041/TL-001/T1`
        /// (FTR-060).
        #[arg(long)]
        after: Option<String>,
        /// The files it writes, comma-separated, repository-relative; a folder ends in `/`.
        #[arg(long)]
        writes: Option<String>,
        /// The files it only reads, in the same form.
        #[arg(long)]
        reads: Option<String>,
        /// Its estimate in agent-hours: `90m`, `2h`, `1.5h` or a bare number of hours.
        #[arg(long)]
        estimate: Option<String>,
    },
    /// Change what a task records: its text, the tasks it waits on, its files, its estimate
    /// (FTR-060). An empty value (`--after ""`) clears that field. Never its state.
    Edit {
        feature: String,
        todo: String,
        key: String,
        #[arg(long)]
        text: Option<String>,
        #[arg(long)]
        after: Option<String>,
        #[arg(long)]
        writes: Option<String>,
        #[arg(long)]
        reads: Option<String>,
        #[arg(long)]
        estimate: Option<String>,
    },
    /// Set a task's state within a todo-list. On completion, what the build log on this machine
    /// holds for the task since it last went in progress is sent with it (FTR-061).
    State {
        feature: String,
        todo: String,
        key: String,
        state: String,
        /// The tokens the agent spent on the task, kept in the task log.
        #[arg(long)]
        tokens: Option<u64>,
        /// What the task cost in US dollars, kept in the task log.
        #[arg(long)]
        cost_usd: Option<f64>,
        /// The model that did the work, kept in the task log.
        #[arg(long)]
        model: Option<String>,
    },
    /// List tasks (optionally for a single todo-list).
    List {
        feature: String,
        todo: Option<String>,
    },
}

#[derive(Subcommand)]
enum MilestoneCmd {
    Add {
        #[arg(long)]
        name: String,
        #[arg(long)]
        description: Option<String>,
        #[arg(long, value_delimiter = ',')]
        depends_on: Option<Vec<String>>,
        #[arg(long)]
        code: Option<String>,
    },
    List {
        /// List in creation order, lowest code first, the order before v0.7.0
        #[arg(long)]
        oldest_first: bool,
    },
    Edit {
        code: String,
        #[arg(long)]
        name: Option<String>,
        #[arg(long)]
        description: Option<String>,
        #[arg(long, value_delimiter = ',')]
        depends_on: Option<Vec<String>>,
    },
    Delete {
        code: String,
    },
}

#[derive(Subcommand)]
enum ConfigCmd {
    Show,
    /// How the release flow measures read this project's pipeline, and the targets per release
    /// (FTR-127): `measures/config.yaml`. With no flag, prints it.
    Measures {
        /// Set it from this YAML file; a pattern that does not compile or a target that names no
        /// outcome is refused, naming the entry.
        #[arg(long)]
        from_file: Option<PathBuf>,
    },
    /// The method, on by default in every built-in process (FEAT-193): design before build, the
    /// docs it changes updated before it integrates, and broken references reported. With no flag,
    /// shows each part and where it is in force.
    Method {
        /// Turn the named parts (default: all) back on.
        #[arg(long, conflicts_with = "off")]
        on: bool,
        /// Turn the named parts (default: all) off; applying or updating a process keeps them off.
        #[arg(long)]
        off: bool,
        /// design | design-review | docs | docs-folded | links.
        parts: Vec<String>,
    },
    /// Whether a write carrying a Mermaid diagram the lint finds a problem in is refused
    /// (FEAT-200). Off by default: the write succeeds and the problems are printed as warnings.
    /// With no flag, shows the setting.
    Diagrams {
        /// Refuse writes whose diagrams have problems: on | off.
        #[arg(long, value_parser = ["on", "off"])]
        strict: Option<String>,
    },
    /// Which prefix an item's code gets from its kind (FEAT-217): `DEF-001` for a defect, with a
    /// counter per prefix. Unset: `FEAT-` for everything. Existing codes are never renamed. With
    /// no flag, shows each kind's prefix, the default and the next code per prefix.
    Codes {
        /// Map kinds to prefixes: `defect=DEF,chore=MNT`.
        #[arg(long, value_delimiter = ',')]
        set: Vec<String>,
        /// Remove kinds' entries: `chore,docs`.
        #[arg(long, value_delimiter = ',')]
        unset: Vec<String>,
        /// The prefix of a kind with no entry; `""` resets it to FEAT.
        #[arg(long)]
        default: Option<String>,
        /// Remove every entry and the default: back to FEAT for everything.
        #[arg(long, conflicts_with_all = ["set", "unset", "default"])]
        clear: bool,
    },
    /// How agents' builds share this machine (FTR-062): slots, jobs, the reserve kept free, the
    /// compiler cache, the linker, the merge queue's batch and line check. With no flag, shows the
    /// values builds use and where each came from. `""` clears a setting back to its default.
    Build {
        /// Builds that may run at once.
        #[arg(long)]
        slots: Option<String>,
        /// Jobs each build may use.
        #[arg(long)]
        jobs_per_slot: Option<String>,
        /// vCPUs kept free.
        #[arg(long)]
        reserve_cpus: Option<String>,
        /// GiB of memory a build waits for (Linux).
        #[arg(long)]
        reserve_mem_gib: Option<String>,
        /// The 1-minute load above which a build waits (Linux).
        #[arg(long)]
        max_load: Option<String>,
        /// The project's compiler cache: auto | off.
        #[arg(long)]
        sccache: Option<String>,
        /// The compiler cache's size in GiB.
        #[arg(long)]
        cache_gib: Option<String>,
        /// default | mold.
        #[arg(long)]
        linker: Option<String>,
        /// Cache the built monitor by its sources: on | off.
        #[arg(long)]
        web_cache: Option<String>,
        /// Branches the merge queue checks together.
        #[arg(long)]
        queue_batch: Option<String>,
        /// The command the merge queue's line check runs, e.g. "scripts/test.sh".
        #[arg(long)]
        line_check: Option<String>,
    },
    /// Architecture coverage rules (FEAT-197): every item at a stage, accepted ADR or doc under a
    /// folder is referenced from a view doc, or lists one. With no flag, shows each rule and how
    /// many of its subjects are uncovered.
    Coverage {
        /// Set the rules from a YAML file: a list, or a mapping with a `coverage:` key.
        #[arg(long, conflicts_with = "clear")]
        from_file: Option<PathBuf>,
        /// Remove every rule.
        #[arg(long)]
        clear: bool,
    },
    /// Whether this project works in sprints and releases, and what it estimates in (FEAT-121).
    /// Both are off unless switched on — most projects follow a different rhythm.
    Cadence {
        /// Use sprints (and burndown and velocity): on | off.
        #[arg(long, value_parser = ["on", "off"])]
        sprints: Option<String>,
        /// Use releases: on | off.
        #[arg(long, value_parser = ["on", "off"])]
        releases: Option<String>,
        /// Estimate in `days` or `points`.
        #[arg(long, value_parser = ["days", "points"])]
        unit: Option<String>,
        /// The sprint length `sprint add` uses by default, in days.
        #[arg(long)]
        sprint_length: Option<u32>,
        /// How often a release is cut: per_sprint | every_n | on_demand.
        #[arg(long)]
        release: Option<String>,
        /// The stages a release moves through, in order; the stage holding `tag` is the cut
        /// (FEAT-183). Turning releases on gives candidate,main,tag; a board from before 0.6 keeps
        /// candidate,test,staging,production.
        #[arg(long, value_delimiter = ',')]
        release_stages: Option<Vec<String>>,
        /// The branch a release branch is made from. Default: the repository's default branch
        /// (pass "" to go back to it).
        #[arg(long)]
        integration_branch: Option<String>,
        /// The branch production fast-forwards. Default: the repository's default branch (pass ""
        /// to go back to it).
        #[arg(long)]
        main_branch: Option<String>,
        /// Branch by the git model the cadence implies (FEAT-189): where `start` branches, sprint
        /// branches, lines taking merges only. on | off; off by default.
        #[arg(long, value_parser = ["on", "off"])]
        git_model: Option<String>,
        /// The project has CI (FTR-020): the recommended `tag` stage then also waits for a passed
        /// `ci` result for the release tip. on | off; off by default.
        #[arg(long, value_parser = ["on", "off"])]
        has_ci: Option<String>,
    },
    /// The gates a release stage needing `gate_passed` requires a passed result of for the release
    /// tip (FTR-002): `kanbanr config commit-gates ci`. With none given, clears them.
    CommitGates {
        names: Vec<String>,
    },
    /// The paths that count as documentation when a recorded gate pass is carried across a change
    /// (DEF-031): `kanbanr config gate-docs docs/ '*.md'`. A folder ends in `/`, a suffix starts
    /// with `*`. With none given, goes back to the default (`docs/` and `*.md`); `--none` says no
    /// path counts, so a pass carries across no change.
    GateDocs {
        entries: Vec<String>,
        #[arg(long, conflicts_with = "entries")]
        none: bool,
    },
    /// The commit gate whose result judges a release's tag (FTR-026): `kanbanr config tag-gate
    /// ci`. It must be one of the commit gates; with none given, the first commit gate judges.
    TagGate {
        name: Option<String>,
    },
    /// A release stage's gate (FEAT-212): what must hold before a release enters it, and what
    /// entering it does. Starts from the gate in force (`release stages`); `--clear` goes back to
    /// the default.
    ReleaseStage {
        stage: String,
        /// What the stage is for, in a sentence.
        #[arg(long)]
        purpose: Option<String>,
        /// Conditions: items_finished, prepared, main_at_release, pushed, gate_passed,
        /// items_merged ("" for none).
        #[arg(long, value_delimiter = ',')]
        requires: Option<Vec<String>>,
        /// Earlier stages the release must have been promoted into first ("" for none).
        #[arg(long, value_delimiter = ',')]
        after: Option<Vec<String>>,
        /// Actions, applied in this order whatever the order given: branch, prepare, move_main,
        /// tag ("" for none).
        #[arg(long, value_delimiter = ',')]
        on_enter: Option<Vec<String>>,
        /// Remove the stage's own gate: it acts as the default again.
        #[arg(long, conflicts_with_all = ["purpose", "requires", "after", "on_enter"])]
        clear: bool,
    },
    /// What a release's `prepare` action commits onto `release/<V>` (FEAT-212). With no flag,
    /// shows it. `{version}` (v0.3.0), `{number}` (0.3.0), `{name}` and `{date}` are filled in.
    ReleasePrepare {
        /// A file whose version is set: `PATH`, or `PATH=MATCH` with a template naming
        /// `{version}` once (`\n` for a newline). Added to the list; repeat for more. A path may
        /// appear more than once with different matches; each is applied, in order.
        #[arg(long = "version-file")]
        version_files: Vec<String>,
        /// Start the version file list afresh (with the --version-file given, or none).
        #[arg(long)]
        clear_version_files: bool,
        /// The changelog whose `## [Unreleased]` gets the dated heading ("" for none).
        #[arg(long)]
        changelog: Option<String>,
        /// A copy of the changelog to keep identical; repeat for more. Replaces the list ("" for
        /// none).
        #[arg(long = "changelog-copy")]
        changelog_copies: Vec<String>,
        /// Where the notes draft goes, e.g. `docs/guide/releases/{version}.md` ("" for none).
        #[arg(long)]
        notes: Option<String>,
        /// Where the notes are listed: `PATH::AFTER::ENTRY` puts ENTRY below the line AFTER in
        /// PATH (`\n` for a newline). Replaces the list; repeat for more ("" for none).
        #[arg(long = "notes-listing")]
        notes_listings: Vec<String>,
    },
    SetTransition(SetTransitionArgs),
    DisplayedStates {
        #[arg(value_delimiter = ',')]
        states: Vec<String>,
    },
    DefaultState {
        state: String,
    },
    /// Rename a status everywhere (config + transitions) and migrate the feature items in it.
    RenameStatus {
        from: String,
        to: String,
    },
    /// Set which statuses are functionally inert (no-op) dispositions (always non-displayed).
    NoOpStates {
        #[arg(value_delimiter = ',')]
        states: Vec<String>,
    },
    /// Reset/redefine the whole workflow at once: statuses, transitions, default/displayed/no-op states.
    Workflow {
        /// Start from a named process (FEAT-116): default, scheduled, togaf, pdca, design-control.
        /// Its statuses, transitions and gates replace the current ones; any flags below then
        /// override them. `--preset list` shows what each one is.
        #[arg(long, value_name = "NAME")]
        preset: Option<String>,
        /// Load a whole workflow — statuses, transitions and gates — from a YAML file, such as an
        /// organisation's own process. `--export` writes one to start from.
        #[arg(long, value_name = "FILE")]
        from_file: Option<String>,
        /// Print this project's workflow, gates included, as a file `--from-file` can load (a read).
        #[arg(long)]
        export: bool,
        /// Print the working agreement — each stage and what entering it asks — generated from the
        /// gates (a read). Under Scrum that is the Definition of Ready and of Done.
        #[arg(long)]
        agreement: bool,
        /// Write the working agreement to the board as `process/working-agreement.md`.
        #[arg(long)]
        write_agreement: bool,
        /// Same as `--preset default`.
        #[arg(long)]
        defaults: bool,
        /// Same as `--preset togaf`.
        #[arg(long)]
        togaf: bool,
        #[arg(long, value_delimiter = ',')]
        statuses: Option<Vec<String>>,
        /// Allowed transitions as `From>To` pairs, e.g. --transitions "Planned>Scheduled,Scheduled>Done".
        #[arg(long, value_delimiter = ',')]
        transitions: Option<Vec<String>>,
        #[arg(long)]
        default_state: Option<String>,
        #[arg(long, value_delimiter = ',')]
        displayed_states: Option<Vec<String>>,
        #[arg(long, value_delimiter = ',')]
        no_op_states: Option<Vec<String>>,
        /// Explicit terminal (end) states — a feature here is "done". (FEAT-039)
        #[arg(long, value_delimiter = ',')]
        terminal_states: Option<Vec<String>>,
        /// Print the workflow as a Mermaid `stateDiagram-v2` (a read; ignores the other flags).
        #[arg(long)]
        to_mermaid: bool,
        /// Import the workflow from a Mermaid `stateDiagram-v2` file (or `-` for stdin); replaces
        /// statuses/transitions/default/terminal from the diagram.
        #[arg(long, value_name = "FILE")]
        from_mermaid: Option<String>,
    },
}

#[derive(Subcommand)]
enum GateCmd {
    /// Record a gate's verdict for a commit, as a new result beside the earlier ones. Look at
    /// your CI first, then record what it said.
    Record {
        /// The gate: `ci`, `local`, `security`... (lowercase letters, digits, - and _).
        name: String,
        /// The run passed.
        #[arg(long, conflicts_with = "failed", required_unless_present = "failed")]
        passed: bool,
        /// The run failed.
        #[arg(long)]
        failed: bool,
        /// The commit the verdict is about (default: HEAD of this repository).
        #[arg(long, value_name = "REV")]
        commit: Option<String>,
        /// A link to the run, http or https.
        #[arg(long)]
        url: Option<String>,
        /// A note, such as what failed.
        #[arg(long)]
        note: Option<String>,
        /// Who gave the verdict (default: the board's commit identity).
        #[arg(long)]
        by: Option<String>,
        /// `local` for the project's own `make ci` run (default: person).
        #[arg(long, hide = true, value_parser = ["person", "local"])]
        source: Option<String>,
    },
    /// The recorded results, newest first.
    List {
        /// Only this gate.
        #[arg(long)]
        name: Option<String>,
        /// Only results for this commit.
        #[arg(long, value_name = "REV")]
        commit: Option<String>,
    },
}

#[derive(Subcommand)]
enum DecisionsCmd {
    /// The mode, every delegation, the delegated decisions to review, and what waits where.
    Show,
    /// Set where decisions are taken: monitor, delegated or conversation. The person's own.
    Mode {
        /// monitor | delegated | conversation
        mode: String,
        #[arg(long, default_value = "")]
        reason: String,
    },
    /// Propose a delegation. It does nothing until the person grants it on the Review page.
    Propose {
        /// A verdict it covers: approve, ratify or signoff:<name>. Repeat for more.
        #[arg(long = "verdict", required = true)]
        verdict: Vec<String>,
        /// A status the item is in when the verdict is taken; repeat for more. None: any.
        #[arg(long)]
        step: Vec<String>,
        /// An item it covers; repeat for more.
        #[arg(long)]
        item: Vec<String>,
        /// An item kind it covers (feature, defect, chore…); repeat for more.
        #[arg(long)]
        kind: Vec<String>,
        /// The milestone it covers.
        #[arg(long, default_value = "")]
        milestone: String,
        /// It covers every item, on purpose.
        #[arg(long)]
        all: bool,
        /// When it ends: YYYY-MM-DD (end of that day) or RFC 3339. Default: 14 days from now.
        #[arg(long, default_value = "")]
        until: String,
        #[arg(long, default_value = "")]
        note: String,
    },
    /// Grant a proposed delegation as it stands now. The person's own.
    Grant { id: String },
    /// Revoke a delegation, or discard a proposal.
    Revoke {
        id: String,
        #[arg(long)]
        reason: String,
    },
    /// Propose the process's default delegations (setup). With `--process` and `--dry-run` it
    /// needs no board: the proposal is worked out from the process alone.
    Defaults {
        /// The process to propose for (default: the project's own).
        #[arg(long)]
        process: Option<String>,
        /// Say what would be proposed; record nothing.
        #[arg(long)]
        dry_run: bool,
    },
    /// Keep or undo a decision an agent took under a delegation. The person's own.
    Review {
        /// The decision's reference, as `decisions show` lists it.
        decision: String,
        #[arg(long, conflicts_with = "undo", required_unless_present = "undo")]
        keep: bool,
        #[arg(long)]
        undo: bool,
        #[arg(long, default_value = "")]
        reason: String,
    },
    /// The question to ask the person for a verdict, in a project that takes its decisions in
    /// the conversation: ask it verbatim with AskUserQuestion (FTR-035).
    Question {
        /// approve | ratify | signoff
        verdict: String,
        /// The item.
        code: String,
        /// The sign-off's name (for `signoff`), as a gate asks for it.
        name: Option<String>,
    },
    /// Claude Code's PostToolUse hook on AskUserQuestion. Reads the payload on stdin; when the
    /// person chose the approving option of a tagged question, writes a one-time pass and tells
    /// the agent the command that records it. Never run by hand.
    Heard,
    /// Claude Code's PreToolUse hook on AskUserQuestion (DEF-126). Reads the payload on stdin;
    /// refuses a tagged question the agent answered itself and marks the rest, so the answer to
    /// one can make a pass. Never run by hand.
    #[command(hide = true)]
    Asked,
}

#[derive(Subcommand)]
enum PrepareCmd {
    /// Prepare a sign-off: the note and the doc the person confirms with one click.
    Signoff {
        code: String,
        /// The sign-off's name, as the workflow's gate asks for it.
        name: String,
        /// What was agreed, or where it was agreed.
        #[arg(long)]
        note: Option<String>,
        /// A board doc holding the record (minutes, a checklist).
        #[arg(long)]
        doc: Option<String>,
        /// Where the evidence came from: `LABEL=URL`, a link, `doc:<path>`, `item:<CODE>`,
        /// `commit:<sha>`, or a bare label such as what the person said. At least one.
        #[arg(long = "source", value_name = "S", required = true)]
        sources: Vec<String>,
        /// The batch this record belongs to (FTR-037, FTR-055): records prepared together, which the
        /// Review page confirms in one action. No slash or whitespace.
        #[arg(long, value_name = "NAME")]
        batch: Option<String>,
    },
    /// Prepare a promotion after the tag: what was checked, for the person to confirm.
    Promotion {
        version: String,
        /// The stage it confirms (default: the plan's next one).
        #[arg(long)]
        stage: Option<String>,
        /// What was checked before the stage is confirmed.
        #[arg(long)]
        checked: String,
        /// Where the evidence came from (see `prepare signoff --help`). At least one.
        #[arg(long = "source", value_name = "S", required = true)]
        sources: Vec<String>,
        /// The batch this record belongs to (FTR-037, FTR-055): records prepared together, which the
        /// Review page confirms in one action. No slash or whitespace.
        #[arg(long, value_name = "NAME")]
        batch: Option<String>,
    },
    /// Prepare a gate result: what the run said, read from the CI, for the person to confirm.
    Gate {
        /// The gate: `ci`, `local`, `security`... (lowercase letters, digits, - and _).
        name: String,
        /// The run passed.
        #[arg(long, conflicts_with = "failed", required_unless_present = "failed")]
        passed: bool,
        /// The run failed.
        #[arg(long)]
        failed: bool,
        /// The commit the result is about (default: HEAD of this repository).
        #[arg(long, value_name = "REV")]
        commit: Option<String>,
        /// A link to the run, http or https. It counts as a source.
        #[arg(long)]
        url: Option<String>,
        /// A note, such as what failed.
        #[arg(long)]
        note: Option<String>,
        /// Where else the evidence came from (see `prepare signoff --help`).
        #[arg(long = "source", value_name = "S")]
        sources: Vec<String>,
        /// The batch this record belongs to (FTR-037, FTR-055): records prepared together, which the
        /// Review page confirms in one action. No slash or whitespace.
        #[arg(long, value_name = "NAME")]
        batch: Option<String>,
    },
    /// Prepare a ratification: why the work went ahead, for the person to confirm.
    Ratify {
        code: String,
        /// Why agreeing after the fact is right.
        #[arg(long)]
        reason: String,
        /// Where the evidence came from (see `prepare signoff --help`). At least one.
        #[arg(long = "source", value_name = "S", required = true)]
        sources: Vec<String>,
        /// The batch this record belongs to (FTR-037, FTR-055): records prepared together, which the
        /// Review page confirms in one action. No slash or whitespace.
        #[arg(long, value_name = "NAME")]
        batch: Option<String>,
    },
    /// Prepare the acceptance of the system baseline, for the person to confirm on the Review page.
    /// An agent never accepts it itself.
    SystemBaseline {
        /// What was agreed, or where it was agreed.
        #[arg(long)]
        note: Option<String>,
        /// Where the evidence came from (see `prepare signoff --help`), such as
        /// `doc:architecture/context.md`. At least one.
        #[arg(long = "source", value_name = "S", required = true)]
        sources: Vec<String>,
        /// The batch this record belongs to (FTR-037, FTR-055): records prepared together, which the
        /// Review page confirms in one action. No slash or whitespace.
        #[arg(long, value_name = "NAME")]
        batch: Option<String>,
    },
    /// Prepare the bulk recode of codes to their kinds' prefixes (FTR-056), for the person to
    /// confirm on the Review page. Show them the plan first (`kanbanr feature recode`). An agent
    /// never applies it itself.
    Recode {
        /// Where the plan was agreed (see `prepare signoff --help`). Defaults to the plan itself.
        #[arg(long = "source", value_name = "S")]
        sources: Vec<String>,
        /// The batch this record belongs to (FTR-037, FTR-055): records prepared together, which the
        /// Review page confirms in one action. No slash or whitespace.
        #[arg(long, value_name = "NAME")]
        batch: Option<String>,
    },
    /// Settle one text to check under an item's docs-folded sign-off: the agent read it against the
    /// change and it is still right, or a correction is filed. Run it from the project folder.
    Text {
        code: String,
        /// The flagged text: `doc:<path>`, `adr:<id>` or `item:<CODE>`, as `kanbanr check` lists it.
        target: String,
        /// The text is still right as the code reads it. Needs --why.
        #[arg(
            long,
            requires = "why",
            conflicts_with = "correction",
            required_unless_present = "correction"
        )]
        still_right: bool,
        /// What was compared, for --still-right.
        #[arg(long)]
        why: Option<String>,
        /// The item that files the correction (any status).
        #[arg(long, value_name = "CODE")]
        correction: Option<String>,
        /// Where else the evidence came from (see `prepare signoff --help`). The text and the
        /// newest commit of the change are named already.
        #[arg(long = "source", value_name = "S")]
        sources: Vec<String>,
    },
    /// Prepare a manual test's result the person stated, for them to confirm on the Review page.
    Test {
        code: String,
        requirement: String,
        /// The manual test's name, as the definition has it.
        test: String,
        /// The check passed.
        #[arg(
            long,
            conflicts_with_all = ["failed", "retired"],
            required_unless_present_any = ["failed", "retired"]
        )]
        passed: bool,
        /// The check failed.
        #[arg(long)]
        failed: bool,
        /// The person retires this check of a shipped release without judging it; --note is their
        /// reason. It stays not proven, and the person confirms it on the Review page.
        #[arg(long, conflicts_with_all = ["passed", "failed", "rev"], requires = "note")]
        retired: bool,
        /// A note kept with the result.
        #[arg(long)]
        note: Option<String>,
        /// The code commit the person checked (default: HEAD of this repository).
        #[arg(long, value_name = "REV")]
        rev: Option<String>,
        /// Where the result came from, usually what the person said:
        /// `--source "conversation 12 Nov: the smoke test passed on staging"`. At least one.
        #[arg(long = "source", value_name = "S", required = true)]
        sources: Vec<String>,
        /// The batch this result belongs to (FTR-037): a walkthrough run prepares its checks as one
        /// batch, which the Review page confirms with one click. No slash or whitespace.
        #[arg(long, value_name = "NAME")]
        batch: Option<String>,
    },
    /// The prepared records waiting for the person, newest first.
    List {
        /// Every record: confirmed, rejected, superseded and stale ones too.
        #[arg(long)]
        all: bool,
        /// Only records about this item.
        #[arg(long)]
        item: Option<String>,
        /// Only records about this release.
        #[arg(long)]
        release: Option<String>,
    },
}

#[derive(Subcommand)]
enum ReleaseCmd {
    /// The release flow measures O1–O9 (FTR-127): derived from a folder of raw records (`--from`,
    /// else KANBANR_MEASURES_DIR) and the board's history, kept on the board as a new result
    /// (digests and numbers only, never the folder's path), and printed beside this release's
    /// targets and the previous release's values. With no folder, shows the newest kept result.
    Measures {
        version: String,
        /// The raw records folder (default: $KANBANR_MEASURES_DIR). Never written to the board.
        #[arg(long)]
        from: Option<PathBuf>,
        /// Derive and print; write nothing.
        #[arg(long)]
        dry_run: bool,
        /// List the checks that ran in each of the last five measured releases and caught nothing.
        #[arg(long)]
        checks: bool,
    },
    /// Add a planned release.
    Add {
        version: String,
        /// Target date, YYYY-MM-DD.
        #[arg(long)]
        target: Option<String>,
        #[arg(long)]
        name: Option<String>,
        /// A patch of this cut release: `release/<VERSION>` is made from its tag, and the patch
        /// starts at the first stage (FEAT-184). Run it from the project folder.
        #[arg(long)]
        patch_of: Option<String>,
        /// With --patch-of: the parent's tag has a failed CI result recorded (FTR-026). A defect
        /// is filed carrying the failed run's link and --notes, the defect and the parent's items
        /// are planned into the patch, and the parent is marked superseded. Your own verdict:
        /// An agent does not run it.
        #[arg(long, requires = "patch_of")]
        from_failed_tag: bool,
        /// With --from-failed-tag: the failed run's link (default: the link on the recorded
        /// result).
        #[arg(long, requires = "from_failed_tag")]
        link: Option<String>,
        /// With --from-failed-tag: what you saw, kept in the defect.
        #[arg(long, requires = "from_failed_tag")]
        notes: Option<String>,
    },
    /// Remove a release that holds nothing: planned, with no stage, branch, notes, patch or item.
    /// Anything else is refused, naming why.
    Remove { version: String },
    /// List the project's releases.
    List,
    /// Move a release to its next stage, or to the one named (FEAT-183), doing what the stages
    /// it enters say (FEAT-212, `release stages`). By default the first stage makes the branch
    /// `release/<VERSION>` and the last is the cut — it ships the finished items, fast-forwards the
    /// main branch to the release and tags it, refusing (and changing nothing) if main has commits
    /// the release lacks. Stages can instead prepare the release, move main at a stage of its own,
    /// and tag only once main is pushed. Run it from the project folder: the steps act on the code
    /// repository there. Nothing is pushed. A release with nothing planned into it is refused.
    Promote {
        version: String,
        /// The stage to move to (default: the next one). An earlier stage needs --reason.
        stage: Option<String>,
        /// Why the release moves back a stage (required for that, and recorded).
        #[arg(long)]
        reason: Option<String>,
        /// What you checked, kept on the stage change when you confirm a stage after the tag
        /// (FTR-026). The same field as --reason.
        #[arg(long, conflicts_with = "reason")]
        note: Option<String>,
        /// Who moved it (default: the board's commit identity).
        #[arg(long)]
        by: Option<String>,
        /// Print what the promotion would do — each step, each condition with its fix, and for
        /// the cut what ships — and change nothing.
        #[arg(long)]
        plan: bool,
        /// With --plan: fetch main from its remote first, so `pushed` reads what is there now.
        #[arg(long, requires = "plan")]
        fetch: bool,
        /// At the cut: the requirements you accept shipping with tests not run, exactly as the
        /// plan lists them (`FEAT-005/R-2,FEAT-005/R-3`). The notes name them (DEF-043).
        #[arg(long, value_delimiter = ',', value_name = "CODE/R-n,…")]
        accept_untested: Vec<String>,
    },
    /// Step a release's newest stage back, for a stage taken by mistake, while nothing is pushed
    /// or tagged (DEF-034). Undoing the change that made `release/<VERSION>` deletes the branch,
    /// only when every commit on it is kanbanr's and it is neither checked out nor on a remote.
    /// A stage that moved main or tagged is never undone: start a patch release instead. Only the
    /// newest change is undone; an earlier mistake is two undos. Your own verdict: an agent does not
    /// run it. Run it from the project folder.
    Undo {
        version: String,
        /// Why the stage is undone (required, and recorded).
        #[arg(long)]
        reason: String,
        /// Who undid it (default: the board's commit identity).
        #[arg(long)]
        by: Option<String>,
    },
    /// Each release stage: what it requires, what entering it does, and whether that is the
    /// project's own gate or the default (FEAT-212).
    Stages,
    /// Plan items into a release.
    Plan {
        version: String,
        #[arg(required = true)]
        items: Vec<String>,
        /// Carry out the person's planning decision `PD-n` (FTR-049): refused unless it is pending
        /// and names this release and exactly these items.
        #[arg(long, value_name = "PD-n")]
        decision: Option<String>,
    },
    /// A release's notes as they are on its branch `release/<VERSION>`, and where they are; with
    /// --file or --edit, commit new text there — nothing checked out — until the release is cut
    /// (FEAT-216). Run it from the project folder: the notes are in the code repository there.
    Notes {
        version: String,
        /// Commit this file's text as the notes (`-` for stdin).
        #[arg(long, value_name = "FILE", conflicts_with = "edit")]
        file: Option<String>,
        /// Open `$VISUAL` (or `$EDITOR`) on a copy of the notes, and commit it if it changed.
        #[arg(long)]
        edit: bool,
        /// Commit this file's text as the version's section of the changelog, in the same commit
        /// as the notes (or alone); `-` for stdin, for one of the two only (DEF-044).
        #[arg(long, value_name = "FILE")]
        changelog: Option<String>,
        /// Who edited them (default: the board's commit identity).
        #[arg(long)]
        by: Option<String>,
    },
    /// Date a release's notes and changelog today, in one commit onto `release/<VERSION>` —
    /// nothing checked out — for a release prepared on an earlier day. Main moves with it when it
    /// holds the release, and you push it again. Refused once the release has shipped (DEF-001).
    /// Run it from the project folder.
    Redate {
        version: String,
        /// Who dated it (default: the board's commit identity).
        #[arg(long)]
        by: Option<String>,
    },
    /// Cut a release: ship its finished items, write its notes, carry the rest.
    Cut {
        version: String,
        /// Also tag the code repository with the version: the same as `release promote <VERSION>
        /// production` (its last stage), so main is fast-forwarded to the release too (FEAT-183).
        #[arg(long)]
        tag: bool,
        /// The requirements you accept shipping with tests not run, exactly as the cut lists them
        /// (`FEAT-005/R-2,FEAT-005/R-3`). The notes name them (DEF-043).
        #[arg(long, value_delimiter = ',', value_name = "CODE/R-n,…")]
        accept_untested: Vec<String>,
    },
}

#[derive(Subcommand)]
enum SprintCmd {
    /// Add a sprint.
    Add {
        /// First day, YYYY-MM-DD, or `today`.
        #[arg(long)]
        start: String,
        /// Length, e.g. `2w` or `10d` (default: the project's cadence, else two weeks).
        #[arg(long)]
        length: Option<String>,
        /// What this sprint is for, in a sentence.
        #[arg(long)]
        goal: Option<String>,
        /// What it can take, in the project's estimate unit.
        #[arg(long)]
        capacity: Option<f64>,
        #[arg(long)]
        name: Option<String>,
        /// How many agent lanes can work at once: capacity for agent-built work (FTR-061).
        #[arg(long)]
        lanes: Option<u32>,
        /// How many builds can run at once (FTR-061).
        #[arg(long)]
        build_slots: Option<u32>,
    },
    /// List the project's sprints.
    List,
    /// A sprint's goal, dates, days left, committed against done, and burndown (default: the
    /// active one).
    Show { code: Option<String> },
    /// Plan items into a sprint; warns when it goes over capacity.
    Plan {
        code: String,
        #[arg(required = true)]
        items: Vec<String>,
        /// Carry out the person's planning decision `PD-n` (FTR-049): refused unless it is pending
        /// and names this sprint and exactly these items.
        #[arg(long, value_name = "PD-n")]
        decision: Option<String>,
    },
    /// Take items out of their sprint; each goes back to no sprint.
    Unplan {
        #[arg(required = true)]
        items: Vec<String>,
        /// Carry out the person's planning decision `PD-n` (FTR-049): refused unless it is pending
        /// and takes exactly these items out of their sprint.
        #[arg(long, value_name = "PD-n")]
        decision: Option<String>,
    },
    /// Change a sprint that has not started: name, goal, first day, length or last day, capacity.
    /// A started sprint is a record and is refused.
    Edit {
        code: String,
        #[arg(long)]
        name: Option<String>,
        #[arg(long)]
        goal: Option<String>,
        /// First day, YYYY-MM-DD, or `today`; the sprint keeps its length unless one is given.
        #[arg(long)]
        start: Option<String>,
        /// Length, e.g. `2w` or `10d`.
        #[arg(long, conflicts_with = "end")]
        length: Option<String>,
        /// Last day, YYYY-MM-DD.
        #[arg(long)]
        end: Option<String>,
        /// What it can take, in the project's estimate unit; 0 clears it.
        #[arg(long)]
        capacity: Option<f64>,
        /// How many agent lanes can work at once; 0 clears it (FTR-061).
        #[arg(long)]
        lanes: Option<u32>,
        /// How many builds can run at once; 0 clears it (FTR-061).
        #[arg(long)]
        build_slots: Option<u32>,
    },
    /// Remove a sprint that holds no item and has not started. A sprint with items is refused.
    Remove { code: String },
    /// Make a sprint the active one.
    Start { code: String },
    /// Close a sprint, carrying unfinished items to another sprint or back to the backlog. An
    /// empty sprint made by mistake is removed instead (`sprint remove`).
    Close {
        code: String,
        /// A sprint code, or `backlog` (the default).
        #[arg(long)]
        carry_to: Option<String>,
    },
}

#[derive(Subcommand)]
enum DocCmd {
    Add {
        path: String,
        #[arg(long)]
        file: Option<String>,
        #[arg(long)]
        content: Option<String>,
    },
    List,
    Tree,
    Folder {
        path: String,
        #[arg(long)]
        name: Option<String>,
        #[arg(long)]
        description: Option<String>,
    },
    Show {
        path: String,
        /// Read PATH from the code repository at this position (FTR-004): `main`, `worktree`, an
        /// item code, a sprint code, a release version or a commit. Without it, PATH is a board doc.
        #[arg(long)]
        at: Option<String>,
    },
    Rm {
        path: String,
    },
}

#[derive(Args)]
struct QueryArgs {
    /// Filter to this status.
    #[arg(long)]
    status: Option<String>,
    /// Filter to this milestone.
    #[arg(long)]
    milestone: Option<String>,
    /// Filter to this work kind.
    #[arg(long)]
    kind: Option<String>,
    /// Filter to this priority.
    #[arg(long)]
    priority: Option<String>,
    /// Filter to features carrying ANY of these labels (comma-separated).
    #[arg(long, value_delimiter = ',')]
    label: Option<Vec<String>>,
    /// Filter to this assignee.
    #[arg(long)]
    assignee: Option<String>,
    /// Filter to this team.
    #[arg(long)]
    team: Option<String>,
    /// Due on/before this date (string compare; ISO dates sort lexically).
    #[arg(long)]
    due_before: Option<String>,
    /// Due on/after this date (string compare).
    #[arg(long)]
    due_after: Option<String>,
    /// Only features that are ready (all dependencies terminal).
    #[arg(long)]
    ready: bool,
    /// Only features that are blocked (a dependency is not yet terminal).
    #[arg(long)]
    blocked: bool,
    /// Free-text term matched against the title (and spec body with --full-text).
    #[arg(long)]
    text: Option<String>,
    /// Also match --text against feature specification bodies (reads spec files).
    #[arg(long)]
    full_text: bool,
    /// Only items serving this charter goal id (e.g. G-2) — "what is this work for?".
    #[arg(long)]
    goal: Option<String>,
    /// Only items with this gap: why | test | approval. The troubleshooting filter.
    #[arg(long)]
    gap: Option<String>,
    /// Span every project (portfolio-wide) instead of just the current one.
    #[arg(long)]
    all_projects: bool,
}

#[derive(Subcommand)]
enum OnboardCmd {
    /// Import one part of the project's history from a JSON bundle (a batch bundle whose
    /// `feature.add` ops carry `source` and `history: {created_at, moves: [{to, at}]}`, and whose
    /// `release.record` ops record releases from history). Refused once the import is closed or
    /// the project holds work recorded live.
    Import {
        /// Path to a JSON file; if omitted, reads the bundle from stdin.
        #[arg(long)]
        file: Option<String>,
        /// Commit message for this part (one naming what it imported if omitted).
        #[arg(long)]
        message: Option<String>,
        /// Check the bundle and report what it would import or skip, writing nothing.
        #[arg(long)]
        dry_run: bool,
    },
    /// Close the onboarding import: a further import with original dates is refused.
    Close,
    /// Where the onboarding import stands: never run, open or closed, and its parts.
    Status,
}

#[derive(Subcommand)]
enum CharterCmd {
    /// Print the charter as markdown (or JSON with --json).
    Show,
    /// Replace the charter from a YAML or JSON file (or stdin when --file is omitted).
    /// Goals without an `id` are assigned one; an empty charter removes it.
    Set {
        #[arg(long)]
        file: Option<String>,
    },
}

#[derive(Subcommand)]
enum FactsCmd {
    /// Print the project's facts record (the default; JSON with --json).
    Show,
    /// Replace the whole facts record: each key a comma list of `kanbanr facts vocabulary` words
    /// or `other:<text>`, or the record from a YAML file. Refused, naming each problem, when a
    /// value is unknown or every list is empty.
    Set {
        /// The languages it is written in, e.g. rust,typescript.
        #[arg(long)]
        languages: Option<String>,
        /// The runtimes it runs on, e.g. native,browser.
        #[arg(long)]
        runtimes: Option<String>,
        /// Where the built thing runs, e.g. developer-machine,server.
        #[arg(long)]
        production: Option<String>,
        /// Its parts, e.g. cli,api,web-ui.
        #[arg(long)]
        parts: Option<String>,
        /// The data it keeps, e.g. files,sql.
        #[arg(long)]
        data: Option<String>,
        /// Take the record from this YAML (or JSON) file instead of the flags.
        #[arg(
            long,
            conflicts_with_all = ["languages", "runtimes", "production", "parts", "data"]
        )]
        from_file: Option<String>,
    },
    /// The five questions and the words that answer them.
    Vocabulary,
}

#[derive(Subcommand)]
enum CatalogCmd {
    /// Print the catalog's status (the default): the gaps first, then each row by level with
    /// whether it applies, its source's state and its protections. JSON with --json.
    Show,
    /// Write the starter catalog. Refused when the project has one, unless --force.
    Init {
        /// Replace the project's catalog with the starter.
        #[arg(long)]
        force: bool,
        /// Print the starter catalog and write nothing.
        #[arg(long)]
        print: bool,
    },
    /// Replace the catalog from a YAML file (a mapping with `rows`, or a bare list of rows).
    Set {
        #[arg(long)]
        from_file: String,
    },
    /// Copy one row of the starter catalog into the project's catalog.
    Add { id: String },
    /// Switch a row off, with the reason it does not apply.
    Off {
        id: String,
        #[arg(long)]
        why: String,
    },
    /// Switch a row back on: its `when` clause decides again.
    On { id: String },
    /// The system baseline (FTR-006): the catalog's system rows, pinned and accepted by the person
    /// before the first build. Without a subcommand, where it stands.
    Baseline {
        #[command(subcommand)]
        cmd: Option<SystemBaselineCmd>,
    },
}

#[derive(Subcommand)]
enum SystemBaselineCmd {
    /// Where the system baseline stands, and what changed since it was accepted (the default).
    Show,
    /// Write the baseline from the catalog's applying system rows and turn the build stage's wait
    /// for its acceptance on. New projects have the wait already; this is how an existing one opts in.
    Init,
    /// Accept the baseline as it stands: the person's own, on the Review page or in their terminal.
    /// The agent prepares it instead (`kanbanr prepare system-baseline`).
    Accept {
        /// What was agreed, kept with the acceptance.
        #[arg(long)]
        note: Option<String>,
    },
}

#[derive(Subcommand)]
enum HooksCmd {
    /// Add the hooks to this project (skipped if already there or provided by the kanbanr plugin).
    Install {
        /// Register them for every project on this machine instead of just this one.
        #[arg(long)]
        global: bool,
    },
    /// Show whether the hooks are registered and their scripts exist.
    Status {
        /// Look at the machine-wide settings instead of this project's.
        #[arg(long)]
        global: bool,
    },
    /// Remove kanbanr's hooks (other hooks are left alone).
    Uninstall {
        /// Remove them from the machine-wide settings instead of this project's.
        #[arg(long)]
        global: bool,
    },
}

#[derive(Subcommand)]
enum ClaudeCmd {
    /// Write (or refresh) the generated block in this project's CLAUDE.md.
    Sync {
        /// Where to write it (default: CLAUDE.md beside the project root).
        #[arg(long)]
        file: Option<PathBuf>,
        /// Print the block instead of writing it.
        #[arg(long)]
        show: bool,
    },
    /// The Claude Code allow rules the delegations in force need in delegated mode, each allowed
    /// or missing. With `--write`, add the missing ones to this project's
    /// `.claude/settings.local.json` (nothing else is touched or committed). Run it with the
    /// person's yes: it is the one sanctioned change kanbanr makes to Claude Code's settings.
    Permissions {
        /// Add the missing rules to `.claude/settings.local.json`.
        #[arg(long)]
        write: bool,
    },
    /// Decide whether a file write belongs on the board (run by the Claude Code hook).
    Guard,
}

#[derive(Subcommand)]
enum AdrCmd {
    /// Scaffold a decision: front-matter plus the five sections it has to answer.
    New {
        title: String,
        /// Items that will rest on it, comma-separated.
        #[arg(long, value_delimiter = ',')]
        affects: Vec<String>,
        /// Requirements that force it (`FEAT-046/R-2`), usually quality ones.
        #[arg(long, value_delimiter = ',')]
        driven_by: Vec<String>,
        /// ISO/IEC 25010 characteristics at stake.
        #[arg(long, value_delimiter = ',')]
        quality: Vec<String>,
        /// Zachman columns it answers (What, How, Where, Who, When, Why).
        #[arg(long, value_delimiter = ',')]
        zachman: Vec<String>,
        /// conceptual | logical | physical.
        #[arg(long)]
        layer: Option<String>,
        /// proposed | accepted | rejected.
        #[arg(long, default_value = "proposed")]
        status: String,
        #[arg(long, value_delimiter = ',')]
        deciders: Vec<String>,
    },
    /// Every decision, with what it affects and whether it still stands.
    List {
        /// Only those bearing on this item.
        #[arg(long = "for")]
        for_item: Option<String>,
    },
    /// Overturn a decision: writes both sides and lists what was resting on the old one.
    Supersede {
        /// The new decision.
        id: String,
        #[arg(long)]
        replaces: String,
    },
    /// Walk the lineage: 0001 → 0003 → 0007.
    History { id: String },
    /// Accept a proposed decision — the user's verdict, never an agent's (FEAT-153). Every section
    /// has to be answered first.
    Accept {
        id: String,
        /// Who decides (defaults to the data repo's commit identity).
        #[arg(long)]
        by: Option<String>,
    },
    /// Reject a proposed decision, saying why. The decision stays on the board as a record.
    Reject {
        id: String,
        #[arg(long)]
        reason: String,
        /// Who decides (defaults to the data repo's commit identity).
        #[arg(long)]
        by: Option<String>,
    },
}

#[derive(Subcommand)]
enum LessonCmd {
    /// Record what was learned. Recording one that already exists affirms it instead.
    Add {
        lesson: String,
        /// practice | pitfall | decision.
        #[arg(long, default_value = "pitfall")]
        kind: String,
        /// The item that taught it.
        #[arg(long = "from")]
        from_item: Option<String>,
        /// The retrospective that promoted it.
        #[arg(long)]
        from_retro: Option<String>,
        /// What actually happened — without this it is an opinion.
        #[arg(long)]
        evidence: Option<String>,
        /// Labels this applies to, comma-separated.
        #[arg(long, value_delimiter = ',')]
        tags: Vec<String>,
        /// Charter goals it bears on, comma-separated.
        #[arg(long, value_delimiter = ',')]
        goals: Vec<String>,
    },
    /// It held again: raise confidence and reset the clock.
    Affirm {
        id: String,
        #[arg(long)]
        note: Option<String>,
    },
    /// It did not hold: drop confidence further than an affirmation raises it.
    Contradict {
        id: String,
        #[arg(long)]
        note: Option<String>,
    },
}

#[derive(Subcommand)]
enum GitCmd {
    /// Install the commit-msg and pre-commit hooks in this repository.
    InstallHooks {
        /// Keep an existing hook (moved to `<name>.pre-kanbanr`) and chain it first.
        #[arg(long)]
        force: bool,
    },
    /// Remove kanbanr's hooks, restoring anything they replaced.
    UninstallHooks,
    /// Validate a commit message file (run by the commit-msg hook).
    CheckMsg { file: PathBuf },
    /// Check the current branch belongs to an item (run by the pre-commit hook).
    CheckBranch,
    /// Refuse a push from an agent's worktree (run by the pre-push hook; FEAT-214).
    CheckPush,
    /// What is installed, which branch this is, and which item it belongs to.
    Status,
    /// Check a `git commit` before it is attempted (run by the Claude Code PreToolUse hook).
    /// Reads the tool payload on stdin and answers with a decision and a reason.
    Guard,
    /// The git model this project's cadence implies (FEAT-189): main, the line finished items
    /// integrate into, item branches, and the branches that take merges only. With --sprints or
    /// --releases, the model that cadence would give, before it is applied (FEAT-194): over this
    /// board's cadence, or over all-off where there is no board yet.
    Model {
        /// Preview with sprints on or off.
        #[arg(long, value_parser = ["on", "off"])]
        sprints: Option<String>,
        /// Preview with releases on or off.
        #[arg(long, value_parser = ["on", "off"])]
        releases: Option<String>,
    },
    /// Merge a release's fixes forward into the current line, naming the items they serve
    /// (FEAT-190). Never automatic: the move that integrated the fix says when it is needed.
    Forward { version: String },
    /// List the merged branches that can go (finished items' branches and finished agents'
    /// `worktree-agent-*` branches), and with --yes delete them locally (DEF-051). The remote is
    /// never touched; each deleted branch prints its tip, so `git branch <name> <tip>` restores it.
    Tidy {
        /// Delete the listed branches. Without it nothing is deleted.
        #[arg(long)]
        yes: bool,
    },
    /// Compare the board with the branches (FEAT-191): integrated items not merged, commits on a
    /// line for unfinished work, branches naming nothing, release fixes not merged forward.
    /// Read-only; exits 1 when it finds an error.
    Doctor,
}

#[derive(Subcommand)]
enum MirrorCmd {
    /// Turn the mirror on for this project. Requires `gh` logged in; refuses a public repo unless
    /// --allow-public. Features created from now on get issues; `sync --all` backfills.
    Enable {
        /// GitHub repository, `owner/repo`.
        #[arg(long)]
        repo: String,
        /// Allow mirroring to a public repository (specs and notes become public).
        #[arg(long)]
        allow_public: bool,
    },
    /// Turn the mirror off (existing issue links are kept).
    Disable,
    /// Show the mirror settings and what a sync would do (no GitHub calls).
    Status {
        /// Include older open features that don't have an issue yet.
        #[arg(long)]
        all: bool,
    },
    /// Create/update issues for features that are missing or out of date.
    Sync {
        /// Also create issues for open features created before the mirror was enabled.
        #[arg(long)]
        all: bool,
    },
    /// Link a feature to an existing issue (its content is replaced on the next sync).
    Link { code: String, number: u64 },
    /// Show what changed on GitHub since the last sync: edits, state, new comments (read-only).
    Pull { code: String },
}

#[derive(Args)]
struct SetTransitionArgs {
    from: String,
    to: String,
    #[arg(long)]
    allow: bool,
    #[arg(long)]
    deny: bool,
}

/// The stack the command runs on (FEAT-129). Windows gives a program's main thread 1 MiB, Linux
/// 8 MiB; argument parsing alone needed more than 1 MiB in a debug build, so on Windows every
/// command — `--version` included — died with "has overflowed its stack". A thread of our own
/// gets the same, ample stack on every platform.
const MAIN_STACK_BYTES: usize = 16 * 1024 * 1024;

fn main() -> ExitCode {
    std::thread::Builder::new()
        .name("main".into())
        .stack_size(MAIN_STACK_BYTES)
        .spawn(real_main)
        .expect("start the main thread")
        .join()
        .unwrap_or(ExitCode::FAILURE)
}

fn real_main() -> ExitCode {
    kanbanr_core::writer::set_running(kanbanr_core::writer::Build {
        version: env!("CARGO_PKG_VERSION").to_string(),
        commit: env!("KANBANR_GIT_SHA").to_string(),
    });
    quiet_on_a_closed_pipe();
    let mut cli = Cli::parse();
    if is_identifying_hook(&cli.command) {
        apply_hook_board(&mut cli);
    }
    match run(&cli) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}

/// `kanbanr … | head` must end the way `git … | head` does: quietly (FEAT-110).
///
/// Rust ignores SIGPIPE, so a write to a pipe whose reader has gone fails with EPIPE, and
/// `println!` turns that into a panic and a stack trace — after a command that had succeeded. In an
/// agent's session the trace reads as the command failing. Restoring the default signal instead
/// would also kill `serve` whenever a browser drops a connection, so only this one panic is
/// recognised, and it becomes the exit status a SIGPIPE would have given (128 + 13).
fn quiet_on_a_closed_pipe() {
    let default = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let payload = info.payload();
        let message = payload
            .downcast_ref::<String>()
            .map(String::as_str)
            .or_else(|| payload.downcast_ref::<&str>().copied())
            .unwrap_or("");
        // "Broken pipe" on Unix; ERROR_NO_DATA (232) is what Windows says for the same thing.
        if message.starts_with("failed printing to stdout")
            && (message.contains("Broken pipe") || message.contains("os error 232"))
        {
            std::process::exit(141);
        }
        default(info);
    }));
}

/// The legacy `./data` path, when that fallback is all that resolved and nothing is there — the
/// one case where opening the board would *create* it. An explicit `--data-dir` or
/// `$KANBANR_DATA_DIR` is a request for that folder, so it is created as before.
fn no_board_here(cli: &Cli) -> Option<PathBuf> {
    let resolved = project::resolve_data_dir_detailed(cli.data_dir.as_deref());
    (resolved.source == project::DataDirSource::Default && !resolved.path.exists())
        .then_some(resolved.path)
}

/// The commands Claude Code and git hooks run on every tool call or commit, in any folder.
fn runs_from_a_hook(command: &Command) -> bool {
    matches!(
        command,
        Command::Capture { junit: None, .. }
            | Command::Git(
                GitCmd::Guard | GitCmd::CheckMsg { .. } | GitCmd::CheckBranch | GitCmd::CheckPush
            )
            | Command::Claude(ClaudeCmd::Guard)
            | Command::Walkthrough(walkthrough::WalkthroughCmd::Answer)
            | Command::Decisions(DecisionsCmd::Heard | DecisionsCmd::Asked)
    )
}

/// What a command does to the board, for agent scopes (FEAT-214).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Access {
    /// Reads only.
    Read,
    /// Writes through core's write path, which checks the scope itself.
    Core,
    /// Run by a hook, which checks the scope itself.
    Hook,
    /// Changes kanbanr itself or writes outside the board's write path: what it does, for M11.
    Outside(&'static str),
}

/// Every command, classified. Exhaustive, with no wildcard arm, so a new command does not compile
/// until someone says what it does to the board.
fn command_access(cmd: &Command) -> Access {
    use Access::*;
    match cmd {
        Command::Whoami
        | Command::Open { .. }
        | Command::Where
        | Command::Position
        | Command::View { .. }
        | Command::Activity
        | Command::Trace { .. }
        | Command::Why { .. }
        | Command::Lessons { .. }
        | Command::Report { .. }
        | Command::Export { .. }
        | Command::Board
        | Command::Recover { .. }
        | Command::Ready { .. }
        | Command::Blocked { .. }
        | Command::Graph { .. }
        | Command::Impact { .. }
        | Command::Query(_)
        | Command::Gantt { .. }
        | Command::CriticalPath { .. }
        | Command::Plan { .. }
        | Command::Doctor { .. }
        | Command::Drift { .. } => Read,
        Command::Init { .. } => Outside("`kanbanr init` changes kanbanr itself"),
        Command::SelfUpdate { check: true, .. } => Read,
        Command::SelfUpdate { .. } => Outside("`kanbanr self-update` changes kanbanr itself"),
        Command::Katalogr(KatalogrCmd::Status { .. }) => Read,
        Command::Skill(cmd) => match cmd {
            SkillCmd::Status => Read,
            SkillCmd::Install { .. } => Outside("`kanbanr skill install` changes kanbanr itself"),
            SkillCmd::Uninstall => Outside("`kanbanr skill uninstall` changes kanbanr itself"),
        },
        Command::Editor(cmd) => match cmd {
            EditorCmd::Install { .. } => Outside("`kanbanr editor install` changes kanbanr itself"),
        },
        Command::Process(cmd) => match cmd {
            ProcessCmd::List
            | ProcessCmd::Show { .. }
            | ProcessCmd::Status { .. }
            | ProcessCmd::Diff { .. }
            | ProcessCmd::Checks
            | ProcessCmd::Check { .. } => Read,
            ProcessCmd::Save { .. } => {
                Outside("`kanbanr process save` writes outside the board's write path")
            }
            ProcessCmd::Update => {
                Outside("`kanbanr process update` changes the project's workflow")
            }
        },
        Command::Profile(cmd) => match cmd {
            ProfileCmd::List
            | ProfileCmd::Show { .. }
            | ProfileCmd::Check { .. }
            | ProfileCmd::Ask { .. }
            | ProfileCmd::Status { .. }
            | ProfileCmd::Diff { .. }
            | ProfileCmd::Update { dry_run: true, .. } => Read,
            ProfileCmd::Save { .. } => {
                Outside("`kanbanr profile save` writes outside the board's write path")
            }
            ProfileCmd::Add { .. } | ProfileCmd::Remove { .. } | ProfileCmd::Update { .. } => {
                Outside("`kanbanr profile add|remove|update` changes the packs the project follows")
            }
        },
        Command::Facts { cmd } => match cmd {
            None | Some(FactsCmd::Show) | Some(FactsCmd::Vocabulary) => Read,
            Some(FactsCmd::Set { .. }) => Core,
        },
        Command::Catalog { cmd } => match cmd {
            None | Some(CatalogCmd::Show) | Some(CatalogCmd::Init { print: true, .. }) => Read,
            Some(CatalogCmd::Baseline {
                cmd: None | Some(SystemBaselineCmd::Show),
            }) => Read,
            Some(_) => Core,
        },
        Command::Planning(cmd) => match cmd {
            PlanningCmd::List { .. } | PlanningCmd::Show { .. } | PlanningCmd::Check { .. } => Read,
            PlanningCmd::Decline { .. } => Core,
        },
        Command::Baseline(cmd) => match cmd {
            BaselineCmd::Show => Read,
            BaselineCmd::Propose { .. }
            | BaselineCmd::Accept { .. }
            | BaselineCmd::Withdraw { .. } => Core,
        },
        Command::Onboard(OnboardCmd::Status) => Read,
        Command::Onboard(_) => Core,
        Command::Identity { .. } => Outside("`kanbanr identity` changes kanbanr itself"),
        Command::Walkthrough(cmd) => match cmd {
            walkthrough::WalkthroughCmd::Answer => Hook,
            walkthrough::WalkthroughCmd::Lint { .. }
            | walkthrough::WalkthroughCmd::Verify { .. }
            | walkthrough::WalkthroughCmd::Derive { .. }
            | walkthrough::WalkthroughCmd::Remotes(walkthrough::RemotesCmd::List { .. }) => Read,
            // Puts the runs' batch on the board through the prepared and tests routes (DEF-089).
            walkthrough::WalkthroughCmd::Prepare { .. } => Core,
            walkthrough::WalkthroughCmd::Run(_) => Outside(
                "`kanbanr walkthrough run` drives a session and a monitor outside the board's write path",
            ),
            walkthrough::WalkthroughCmd::Remotes(walkthrough::RemotesCmd::Clean { .. }) => Outside(
                "`kanbanr walkthrough remotes clean` deletes repositories on the remote server",
            ),
        },
        Command::Serve { allow_writes, .. } => {
            if *allow_writes {
                Outside("`kanbanr serve --allow-writes` writes outside the board's write path")
            } else {
                Read
            }
        }
        Command::Sync => Outside("`kanbanr sync` pushes the board"),
        Command::Events(cmd) => match cmd {
            EventsCmd::List { .. } => Read,
            EventsCmd::Test => {
                Outside("`kanbanr events test` writes outside the board's write path")
            }
        },
        Command::Remote(cmd) => match cmd {
            RemoteCmd::List | RemoteCmd::PushPolicy { policy: None } => Read,
            RemoteCmd::Add { .. } | RemoteCmd::Remove { .. } => {
                Outside("`kanbanr remote` changes where the board is pushed")
            }
            RemoteCmd::PushPolicy { policy: Some(_) } => {
                Outside("`kanbanr remote push-policy` changes when the board is pushed")
            }
        },
        Command::Project(cmd) => match cmd {
            ProjectCmd::List | ProjectCmd::Export { .. } => Read,
            ProjectCmd::Init { .. } | ProjectCmd::Edit { .. } | ProjectCmd::Delete { .. } => Core,
            ProjectCmd::Use { .. } => {
                Outside("`kanbanr project use` changes which board and project this folder uses")
            }
        },
        Command::Feature(_)
        | Command::Move { .. }
        | Command::Test { .. }
        | Command::Retro { .. }
        | Command::SplitFrom { .. }
        | Command::Defect { .. }
        | Command::Check { .. }
        | Command::Ratify { .. }
        | Command::Unapprove { .. }
        | Command::Approve { .. }
        | Command::Signoff { .. }
        | Command::Todo(_)
        | Command::Task(_)
        | Command::Milestone(_)
        | Command::Config(_)
        | Command::Doc(_)
        | Command::Batch { .. }
        | Command::Charter(_)
        | Command::Adr(_)
        | Command::Lesson(_)
        | Command::Sprint(_)
        | Command::Release(_)
        | Command::Gate(_)
        | Command::Prepare(_)
        | Command::Commit { .. }
        | Command::Tests { .. }
        | Command::Sources { .. }
        | Command::Readme
        | Command::Portfolio(_) => Core,
        Command::Review { ui: true, .. } => Outside(
            "`kanbanr review --ui` starts a monitor that writes outside the board's write path",
        ),
        Command::Review { .. } => Read,
        Command::Capture { .. } => Hook,
        // Makes a pass from the person's answer (FTR-035); every other decisions command writes
        // through core.
        Command::Decisions(DecisionsCmd::Heard | DecisionsCmd::Asked) => Hook,
        // Prints a question from what the board holds (FTR-035).
        Command::Decisions(DecisionsCmd::Question { .. }) => Read,
        Command::Decisions(_) => Core,
        Command::Claude(cmd) => match cmd {
            ClaudeCmd::Guard => Hook,
            ClaudeCmd::Sync { show: true, .. } => Read,
            ClaudeCmd::Sync { .. } => Outside("`kanbanr claude sync` changes kanbanr itself"),
            ClaudeCmd::Permissions { write: false } => Read,
            ClaudeCmd::Permissions { write: true } => Outside(
                "`kanbanr claude permissions --write` changes Claude Code's settings, outside the board",
            ),
        },
        Command::Hooks(cmd) => match cmd {
            HooksCmd::Status { .. } => Read,
            HooksCmd::Install { .. } => Outside("`kanbanr hooks install` changes kanbanr itself"),
            HooksCmd::Uninstall { .. } => {
                Outside("`kanbanr hooks uninstall` changes kanbanr itself")
            }
        },
        Command::Mirror(cmd) => match cmd {
            MirrorCmd::Status { .. } | MirrorCmd::Pull { .. } => Read,
            MirrorCmd::Enable { .. }
            | MirrorCmd::Disable
            | MirrorCmd::Sync { .. }
            | MirrorCmd::Link { .. } => {
                Outside("`kanbanr mirror` writes outside the board's write path")
            }
        },
        Command::Git(cmd) => match cmd {
            GitCmd::InstallHooks { .. } => {
                Outside("`kanbanr git install-hooks` changes kanbanr itself")
            }
            GitCmd::UninstallHooks => {
                Outside("`kanbanr git uninstall-hooks` changes kanbanr itself")
            }
            GitCmd::Forward { .. } => {
                Outside("`kanbanr git forward` merges outside the board's write path")
            }
            GitCmd::Tidy { .. } => {
                Outside("`kanbanr git tidy` deletes local branches outside the board's write path")
            }
            GitCmd::CheckMsg { .. } | GitCmd::CheckBranch | GitCmd::CheckPush | GitCmd::Guard => {
                Hook
            }
            GitCmd::Status | GitCmd::Model { .. } | GitCmd::Doctor => Read,
        },
        Command::Start { .. } => Outside("`kanbanr start` moves the item and its branch"),
        Command::Finish { .. } => Outside("`kanbanr finish` moves the item"),
        Command::Migrate => Outside("`kanbanr migrate` writes outside the board's write path"),
        Command::Index { .. } => Outside("`kanbanr index` writes outside the board's write path"),
        Command::Scope(cmd) => match cmd {
            ScopeCmd::Here
            | ScopeCmd::List { .. }
            | ScopeCmd::Show { .. }
            | ScopeCmd::Brief { .. }
            | ScopeCmd::Drift { .. } => Read,
            ScopeCmd::Issue { .. }
            | ScopeCmd::Claim { .. }
            | ScopeCmd::Revoke { .. }
            | ScopeCmd::Renew { .. } => Core,
        },
        // A queue run moves a line or main (update-ref, fast-forward, `move`): no agent scope's to
        // do (FTR-062 T7, Q1). Adding to, listing and taking from the queue touch only its file.
        Command::Build(BuildCmd::Queue(QueueCmd::Run { .. })) => Outside(
            "`kanbanr build queue run` moves the queue's targets (a line or main) outside the \
             board's write path",
        ),
        // Builds keep their state on the machine and in the git directory, never on the board,
        // and agents are meant to run them (FTR-062).
        Command::Build(_) => Read,
    }
}

/// The CLI's command gate (FEAT-214): in an agent's worktree, a command that changes kanbanr
/// itself or writes outside the board's write path is refused before it runs (M11). A board in
/// the temporary directory is never governed (D7).
fn scope_gate(cli: &Cli) -> anyhow::Result<()> {
    let Access::Outside(what) = command_access(&cli.command) else {
        return Ok(());
    };
    let Ok(cwd) = std::env::current_dir() else {
        return Ok(());
    };
    let board = project::resolve_data_dir(cli.data_dir.as_deref());
    if !kanbanr_core::agentscope::is_governed_board(&board) {
        return Ok(());
    }
    // A board outside the test fence is the fence's to refuse (FEAT-195), and it says why.
    if let Some(fence) = project::fence()
        && project::check_fence(&board, &fence).is_err()
    {
        return Ok(());
    }
    match kanbanr_core::agentscope::outside_core_refusal(
        &cwd,
        what,
        kanbanr_core::agentscope::Caller::of_process(),
    ) {
        Some(refusal) => anyhow::bail!("{refusal}"),
        None => Ok(()),
    }
}

/// The CLI is local-only: operate on the data folder directly (store + dispatch + git).
fn make_backend(cli: &Cli) -> Backend {
    Backend::new(project::resolve_data_dir(cli.data_dir.as_deref()))
}

/// The monitor URL (`$KANBANR_SERVER_URL` or the localhost default).
fn monitor_url() -> String {
    std::env::var("KANBANR_SERVER_URL")
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "http://localhost:8080".to_string())
}

/// Run the view daemon over this data folder — the single binary's serving mode (no Docker).
/// `allow_writes` opts into the single-writer daemon (write routes exposed); default OFF keeps the
/// historical read-only monitor unchanged. (FEAT-034)
fn run_serve(
    cli: &Cli,
    bind: Option<String>,
    ui_dir: Option<String>,
    allow_writes: bool,
    allow_remote_writes: bool,
    board: &[PathBuf],
    katalogr_url: Option<String>,
) -> anyhow::Result<()> {
    if !board.is_empty() {
        // Several boards, read-only by construction (FTR-040). Each refusal comes before anything
        // binds or is read; KANBANR_DATA_DIR is ignored, so an image's default does not count.
        if cli.data_dir.is_some() {
            anyhow::bail!(
                "--board and --data-dir cannot be used together: --board names every board this \
                 server shows"
            );
        }
        if allow_writes || allow_remote_writes {
            anyhow::bail!(
                "--board serves boards read-only; --allow-writes and --allow-remote-writes are \
                 refused with it"
            );
        }
        let bind = bind
            .or_else(|| std::env::var("KANBANR_BIND").ok().filter(|s| !s.is_empty()))
            .unwrap_or_else(|| "127.0.0.1:8080".to_string());
        let ui_dir = ui_dir.or_else(|| {
            std::env::var("KANBANR_UI_DIR")
                .ok()
                .filter(|s| !s.is_empty())
        });
        let rt = tokio::runtime::Runtime::new()?;
        return rt.block_on(kanbanr_server::run_boards(board.to_vec(), bind, ui_dir));
    }
    let dir = project::resolve_data_dir(cli.data_dir.as_deref());
    if allow_writes {
        backend::outside_core_refusal(
            &dir,
            "`kanbanr serve --allow-writes` writes outside the board's write path",
        )?;
    }
    let bind = bind
        .or_else(|| std::env::var("KANBANR_BIND").ok().filter(|s| !s.is_empty()))
        .unwrap_or_else(|| "127.0.0.1:8080".to_string());
    let ui_dir = ui_dir.or_else(|| {
        std::env::var("KANBANR_UI_DIR")
            .ok()
            .filter(|s| !s.is_empty())
    });
    // The code repository it is started in, when that folder's marker names a project (FEAT-183,
    // decided 19 Oct 2026): release promotion from the monitor acts on it for that project only.
    // A path in the project's config was the alternative, but a path belongs to one machine and
    // the config travels with the board.
    let code_repo = std::env::current_dir().ok().and_then(|cwd| {
        let project = project::find_marker(&cwd, project::home_dir().as_deref())?
            .marker
            .project?;
        let root = coderepo::repo_root_in(&cwd)?;
        Some((project, root))
    });
    if allow_writes && let Some((project, root)) = &code_repo {
        eprintln!(
            "kanbanr: release promotion for {project} uses the code repository {}",
            root.display()
        );
    }
    let rt = tokio::runtime::Runtime::new()?;
    rt.block_on(kanbanr_server::run_with(
        dir,
        bind,
        ui_dir,
        allow_writes,
        code_repo,
        allow_remote_writes,
        katalogr_url,
    ))
}

/// `kanbanr skill …` (FEAT-141): needs no board — it is about this machine's Claude Code.
fn run_skill(cli: &Cli, cmd: &SkillCmd) -> anyhow::Result<()> {
    let dir = skill::target()?;
    let message = match cmd {
        SkillCmd::Install { if_installed } => {
            if *if_installed && !matches!(skill::status_at(&dir), skill::Status::Installed { .. }) {
                return Ok(());
            }
            skill::install_at(&dir)?
        }
        SkillCmd::Status => skill::describe(&dir),
        SkillCmd::Uninstall => skill::uninstall_at(&dir)?,
    };
    if cli.json {
        let status = match skill::status_at(&dir) {
            skill::Status::Missing => json!({"state": "missing"}),
            skill::Status::Installed { version, current } => {
                json!({"state": "installed", "version": version, "current": current})
            }
            skill::Status::Foreign { link } => {
                json!({"state": "foreign", "link": link.map(|l| l.display().to_string())})
            }
        };
        println!(
            "{}",
            json!({"path": dir.display().to_string(), "message": message, "status": status})
        );
    } else {
        println!("{message}");
    }
    Ok(())
}

/// Set the commit identity on the data repo.
fn run_identity(cli: &Cli, name: &str, email: &str) -> anyhow::Result<()> {
    let dir = project::resolve_data_dir(cli.data_dir.as_deref());
    std::fs::create_dir_all(dir.join("projects"))?;
    // A new board's first commit is authored by the identity being set (FEAT-128).
    kanbanr_core::git::ensure_repo_as(&dir, Some((name, email)));
    backend::set_board_identity(&dir, name, email)?;
    println!(
        "local commit identity set: {name} <{email}>  (data dir: {})",
        dir.display()
    );
    Ok(())
}

/// The board's git repository, created with the identity its first commit is authored by
/// (FEAT-128): the one given, else the board's or the user's own git identity. With nobody to
/// author it, nothing is created and the error says what to pass.
fn prepare_board_repo(dir: &Path, given: Option<(&str, &str)>) -> anyhow::Result<(String, String)> {
    let who = match given {
        Some((name, email)) => (name.to_string(), email.to_string()),
        None => kanbanr_core::git::identity(dir).ok_or_else(|| {
            anyhow::anyhow!(
                "no commit identity, so no board was created: pass --author \"Your Name\" and \
                 --email you@example.com, or set git's user.name and user.email"
            )
        })?,
    };
    std::fs::create_dir_all(dir.join("projects"))?;
    kanbanr_core::git::ensure_repo_as(dir, given);
    Ok(who)
}

/// One-shot local setup: data dir + git repo + identity + a first project, selected here.
#[allow(clippy::too_many_arguments)]
fn run_init(
    cli: &Cli,
    name: Option<String>,
    description: Option<String>,
    author: Option<String>,
    email: Option<String>,
    no_hooks: bool,
    force: bool,
    repository: Option<String>,
    repository_private: Option<bool>,
) -> anyhow::Result<()> {
    let cwd = std::env::current_dir()?;
    let (dir, record) = choose_init_data_dir(cli, &cwd)?;
    if record
        && let Some(repo) = project::enclosing_git_worktree(&dir, project::home_dir().as_deref())
    {
        println!(
            "⚠ {} is inside the git repo at {}: the board would be nested in that repo \
                 (gitignore it, or pick a folder outside the repo)",
            dir.display(),
            repo.display()
        );
    }
    let given = author.as_deref().zip(email.as_deref());
    let (n, e) = prepare_board_repo(&dir, given)?;
    if record {
        println!("✓ board: {}", project::normalize(&dir).display());
    }
    println!("✓ commit identity: {n} <{e}>");

    let proj = name
        .or_else(|| project::resolve_project(None))
        .unwrap_or_else(|| "myproject".to_string());
    let backend = Backend::new(dir.clone());
    // The code folder's remote is recorded and linked by default (DEF-053); `--repository ""`
    // records none.
    let repository = repository.or_else(|| {
        kanbanr_core::git::remote_url(&project::project_root(&cwd, project::home_dir().as_deref()))
    });
    let body = obj(vec![
        ("name", Some(json!(proj))),
        ("description", description.map(|d| json!(d))),
        ("repository", repository.clone().map(|r| json!(r))),
        ("repository_private", repository_private.map(|p| json!(p))),
    ]);
    match backend.write(Method::Post, "/projects", Some(body)) {
        Ok(_) => {
            println!("✓ created project '{proj}'");
            if let Some(url) = repository.as_deref().filter(|u| !u.trim().is_empty()) {
                let repo = kanbanr_core::config::CodeRepository {
                    url: url.trim().to_string(),
                    private: repository_private.unwrap_or(false),
                    ..Default::default()
                };
                let how = match repo.web() {
                    Some(web) => format!("linked from the board README as {web}"),
                    None if repo.private => "named, not linked (private)".to_string(),
                    None => "named, not linked".to_string(),
                };
                println!("✓ code repository: {} — {how}", repo.url);
                println!(
                    "  change it: kanbanr project edit {proj} --repository <URL|\"\"> [--repository-private on|off]"
                );
            }
        }
        Err(e) if e.to_string().contains("already exists") => {
            println!("• project '{proj}' already exists — using it")
        }
        Err(e) => return Err(e),
    }
    // The marker is the ONLY pointer from this folder to its board, so it is data, not scratch
    // state (FEAT-085). Overwriting it makes a full board read as empty — the failure that cost
    // this repository its own pointer, recoverable only because FEAT-073 had made the file tracked.
    let wanted = Marker {
        project: Some(proj.clone()),
        data_dir: record.then(|| project::marker_path(&dir, &cwd)),
    };
    let existing = std::fs::read_to_string(cwd.join(project::MARKER_FILE))
        .ok()
        .map(|c| Marker::parse(&c));
    if let Some(current) = &existing {
        current.may_repoint(&wanted, force)?;
    }
    let replaced = existing.filter(|c| c != &wanted);
    project::write_marker(&cwd, &wanted)?;
    if let Some(old) = replaced {
        println!(
            "! replaced this folder's previous pointer ({})",
            old.summary()
        );
    }
    println!("✓ selected '{proj}' here (.kanbanr)");
    if !no_hooks {
        report_hooks_install();
    }
    println!();
    println!("Next:");
    println!("  kanbanr milestone add --name \"v1\" --code MS-001");
    println!("  kanbanr feature add --title \"First feature\" --milestone MS-001 --spec \"# …\"");
    println!("  kanbanr board                 # see the board");
    println!("  kanbanr open                  # watch it live in the browser");
    Ok(())
}

/// Which settings file `kanbanr hooks` acts on. Project scope is the default: the hooks exist to
/// serve a board, so a checkout with no board should carry none of them.
fn hooks_dir_for(global: bool) -> anyhow::Result<PathBuf> {
    if global {
        return hooks::claude_dir()
            .ok_or_else(|| anyhow::anyhow!("no home directory: set CLAUDE_CONFIG_DIR"));
    }
    let cwd = std::env::current_dir()?;
    let root = project::project_root(&cwd, project::home_dir().as_deref());
    Ok(hooks::project_config_dir(&root))
}

/// Register the Claude Code hooks during `init`; never fails `init`. (FEAT-044)
fn report_hooks_install() {
    let Ok(dir) = hooks_dir_for(false) else {
        println!("• Claude Code hooks not installed: could not resolve this project's .claude dir");
        return;
    };
    let settings = hooks::settings_path(&dir);
    let scripts = match hooks::claude_dir() {
        Some(home) => hooks::scripts_dir(&home),
        None => {
            println!("• Claude Code hooks not installed: no home directory found");
            return;
        }
    };
    match hooks::install_in(&dir, &scripts) {
        Ok(hooks::Installed::Added(events)) => println!(
            "✓ Claude Code hooks added to {} ({}) — this project only; `--global` for all of them",
            settings.display(),
            events.join(", ")
        ),
        Ok(hooks::Installed::AlreadyPresent) => println!("✓ Claude Code hooks already installed"),
        Ok(hooks::Installed::ProvidedByPlugin) => {
            println!("✓ Claude Code hooks provided by the kanbanr plugin")
        }
        Ok(hooks::Installed::SkillMissing(scripts)) => println!(
            "• Claude Code hooks not installed: the kanbanr skill isn't at {}. Install it \
             (`make install-skill` in the kanbanr repo), then run `kanbanr hooks install`.",
            scripts.display()
        ),
        Err(e) => println!("• Claude Code hooks not installed: {e}"),
    }
}

/// `kanbanr hooks …` (FEAT-044, scoped per project by FEAT-065).
fn run_hooks(cli: &Cli, cmd: &HooksCmd) -> anyhow::Result<()> {
    let global = matches!(
        cmd,
        HooksCmd::Install { global: true }
            | HooksCmd::Status { global: true }
            | HooksCmd::Uninstall { global: true }
    );
    let dir = hooks_dir_for(global)?;
    // The scripts are installed once per machine even when the settings belong to one project.
    let scripts = hooks::scripts_dir(
        &hooks::claude_dir()
            .ok_or_else(|| anyhow::anyhow!("no home directory: set CLAUDE_CONFIG_DIR"))?,
    );
    match cmd {
        HooksCmd::Install { .. } => match hooks::install_in(&dir, &scripts)? {
            hooks::Installed::Added(events) => println!(
                "added kanbanr hooks ({}) to {}. They take effect in new Claude Code sessions.",
                events.join(", "),
                hooks::settings_path(&dir).display()
            ),
            hooks::Installed::AlreadyPresent => println!("kanbanr hooks are already installed"),
            hooks::Installed::ProvidedByPlugin => {
                println!("the kanbanr plugin is enabled and provides the hooks; nothing to add")
            }
            hooks::Installed::SkillMissing(scripts) => anyhow::bail!(
                "the kanbanr skill isn't installed at {}: run `make install-skill` in the kanbanr repo first",
                scripts.display()
            ),
        },
        HooksCmd::Uninstall { .. } => {
            let n = hooks::uninstall(&dir)?;
            println!(
                "removed {n} kanbanr hook entr{}",
                if n == 1 { "y" } else { "ies" }
            );
        }
        HooksCmd::Status { .. } => {
            let st = hooks::status_in(&dir, &scripts)?;
            if cli.json {
                println!("{}", serde_json::to_string_pretty(&st)?);
                return Ok(());
            }
            println!("settings: {}", st.settings);
            println!(
                "skill installed: {}",
                if st.skill_installed { "yes" } else { "no" }
            );
            if st.plugin {
                println!("kanbanr plugin: enabled (provides the hooks)");
            }
            for h in &st.hooks {
                let event = h["event"].as_str().unwrap_or("");
                match h["command"].as_str() {
                    Some(c) if h["script_exists"] == true => println!("{event}: ✓ {c}"),
                    Some(c) => {
                        println!("{event}: ✗ script missing: {c} (run `kanbanr hooks install`)")
                    }
                    None => println!("{event}: not registered"),
                }
            }
            for line in &st.ask_user_question {
                println!("AskUserQuestion: {line}");
            }
        }
    }
    Ok(())
}

/// Pick the data folder for `init`. `--data-dir` or an existing marker wins (and is recorded in the
/// marker); `$KANBANR_DATA_DIR` or an existing `./data` board is used as-is (not recorded).
/// Otherwise ask in a terminal, or take the recommended `<repo>.kanbanr` sibling when there is no
/// terminal. Returns the folder and whether to record it in the marker.
fn choose_init_data_dir(cli: &Cli, cwd: &Path) -> anyhow::Result<(PathBuf, bool)> {
    let home = project::home_dir();
    let resolved = project::resolve_data_dir_detailed(cli.data_dir.as_deref());
    match resolved.source {
        DataDirSource::Flag | DataDirSource::Marker => return Ok((resolved.path, true)),
        DataDirSource::Env => return Ok((resolved.path, false)),
        DataDirSource::Default if resolved.path.join("projects").is_dir() => {
            println!("• using the existing data folder ./data");
            return Ok((resolved.path, false));
        }
        DataDirSource::Default => {}
    }

    let suggested =
        project::suggested_data_dir(cwd, home.as_deref()).unwrap_or_else(|| cwd.join("data"));
    if cli.json || !std::io::stdin().is_terminal() {
        println!(
            "• board folder: {} (pass --data-dir to choose another)",
            suggested.display()
        );
        return Ok((suggested, true));
    }

    let mut options = vec![suggested];
    for dir in project::nearby_data_dirs(cwd, home.as_deref()) {
        if !options.contains(&dir) {
            options.push(dir);
        }
    }
    println!("Where should kanbanr keep this project's board? (a separate git repo)");
    for (i, dir) in options.iter().enumerate() {
        let note = if dir.join("projects").is_dir() {
            "existing kanbanr folder, shared with its other projects"
        } else {
            "new folder next to the project, recommended"
        };
        println!("  {}) {}  ({note})", i + 1, dir.display());
    }
    print!("Choose a number or type a path [1]: ");
    std::io::stdout().flush()?;
    let mut line = String::new();
    std::io::stdin().read_line(&mut line)?;
    let answer = line.trim();
    let picked = answer
        .parse::<usize>()
        .ok()
        .and_then(|n| n.checked_sub(1))
        .and_then(|i| options.get(i));
    let chosen = match picked {
        _ if answer.is_empty() => options[0].clone(),
        Some(dir) => dir.clone(),
        None => cwd.join(project::expand_tilde(answer, home.as_deref())),
    };
    Ok((chosen, true))
}

/// One line of a `batch --dry-run` preview.
fn describe_batch_result(r: &Value) -> String {
    let s = |k: &str| r[k].as_str().unwrap_or("").to_string();
    let op = s("op");
    if r["skipped"] == true {
        return match op.as_str() {
            "feature.add" | "milestone.add" => format!(
                "  = skip {op:<12} {} {} ({})",
                s("code"),
                s("title"),
                s("reason")
            ),
            _ => format!(
                "  = skip {op:<12} (under already-imported '{}')",
                s("target")
            ),
        };
    }
    let detail = match op.as_str() {
        "feature.add" => format!("{} {} [{}]", s("code"), s("title"), s("status")),
        "milestone.add" => format!("{} {}", s("code"), s("title")),
        "todo.add" => format!("{} {}", s("feature"), s("code")),
        "task.add" => s("key"),
        "task.state" | "feature.move" => format!("{} {}", s("code"), s("status")),
        "doc.write" | "doc.folder" => s("path"),
        _ => s("code"),
    };
    format!("  + {op:<17} {}", detail.trim())
}

/// `kanbanr sources`: list imported features' provenance and check file sources against the
/// project folder. With `write`, record/clear `missing_since` in one commit. (FEAT-042)
fn run_sources(cli: &Cli, client: &Backend, write: bool) -> anyhow::Result<()> {
    let p = require_project(cli)?;
    let project = get_project(client, &p)?;
    let cwd = std::env::current_dir()?;
    let root = project::project_root(&cwd, project::home_dir().as_deref());
    let plan = kanbanr_core::evidence::plan_sources(
        &project,
        &|path| root.join(path).exists(),
        &kanbanr_core::now_rfc3339(),
    );
    let rows = serde_json::to_value(&plan.rows)?;
    let rows = rows.as_array().cloned().unwrap_or_default();

    if cli.json {
        println!("{}", serde_json::to_string_pretty(&rows)?);
    } else if rows.is_empty() {
        println!("(no imported features)");
    } else {
        for r in &rows {
            let state = match r["present"].as_bool() {
                Some(true) => "present".to_string(),
                Some(false) => format!(
                    "MISSING since {}",
                    r["missing_since"]
                        .as_str()
                        .unwrap_or("")
                        .get(..10)
                        .unwrap_or("now")
                ),
                None => "-".to_string(),
            };
            let rev = r["revision"]
                .as_str()
                .map(|v| format!(" @{}", v.get(..7).unwrap_or(v)))
                .unwrap_or_default();
            println!(
                "{:<12} {:<22} {} {}{rev}",
                r["code"].as_str().unwrap_or(""),
                state,
                r["system"].as_str().unwrap_or(""),
                r["ref"].as_str().unwrap_or(""),
            );
        }
    }

    if let Some(batch) = plan.batch() {
        if write {
            client.write(Method::Post, &format!("/projects/{p}/batch"), Some(batch))?;
            if !cli.json {
                println!("recorded {} source change(s)", plan.edits.len());
            }
        } else if !cli.json {
            println!(
                "{} source mark(s) out of date; run `kanbanr sources --write` to record them",
                plan.edits.len()
            );
        }
    }
    Ok(())
}

use kanbanr_core::report::duration;

/// Stale evidence, summarised. Every commit moves HEAD, so in an active repo this fires on nearly
/// everything and clears on the next full test run — enumerating it buries the cases that matter
/// and trains the reader to ignore the line entirely (FEAT-062).
fn stale_line(stale: &[String]) -> String {
    const SHOWN: usize = 3;
    let head = stale
        .iter()
        .take(SHOWN)
        .cloned()
        .collect::<Vec<_>>()
        .join(", ");
    if stale.len() <= SHOWN {
        format!("evidence recorded at an earlier revision: {head} — re-run the suite to refresh it")
    } else {
        format!(
            "evidence recorded at an earlier revision: {} requirement(s), e.g. {head} — re-run the \
             suite to refresh it",
            stale.len()
        )
    }
}

/// Trace (FEAT-057). The gaps print last and unindented, because they are what the command is
/// for: a chain that only lists what exists lets a requirement with no test read as fine.
fn run_trace(
    cli: &Cli,
    client: &Backend,
    subject: Option<&str>,
    zachman: bool,
) -> anyhow::Result<()> {
    let p = require_project(cli)?;
    // A bare `R-2` means the requirement of whatever item this branch belongs to.
    let branch_code = scm_context(cli, client)
        .ok()
        .and_then(|ctx| branch_item(&ctx));

    if zachman {
        let scope = subject.map(str::to_string);
        let resp = client.get(&format!(
            "/projects/{p}/zachman{}",
            scope
                .map(|s| format!("?scope={}", urlencode(&s)))
                .unwrap_or_default()
        ))?;
        if cli.json {
            println!("{}", pretty(&resp));
            return Ok(());
        }
        let view: kanbanr_core::trace::ZachmanView = serde_json::from_str(&resp)?;
        println!("# Zachman view — {}\n", view.scope);
        for cell in &view.cells {
            println!(
                "{:<6} {}/{} item(s){}",
                cell.column,
                cell.answered_by,
                cell.items,
                if cell.decisions.is_empty() {
                    String::new()
                } else {
                    format!("   decisions: {}", cell.decisions.join(", "))
                }
            );
        }
        print_gaps(&view.gaps);
        return Ok(());
    }

    let subject = subject
        .map(str::to_string)
        .or_else(|| branch_code.clone())
        .ok_or_else(|| {
            anyhow::anyhow!(
                "trace what? a goal (G-2), an item (FEAT-046) or a requirement (FEAT-046/R-2)"
            )
        })?;
    let mut query = format!("subject={}", urlencode(&subject));
    if let Some(code) = &branch_code {
        query.push_str(&format!("&item={}", urlencode(code)));
    }
    let resp = client.get(&format!("/projects/{p}/trace?{query}"))?;
    if cli.json {
        println!("{}", pretty(&resp));
        return Ok(());
    }
    let t: kanbanr_core::trace::Trace = serde_json::from_str(&resp)?;
    println!("# {}\n", t.heading);
    if let Some(goal) = &t.goal {
        println!("goal:    {goal}");
    }
    if let Some(purpose) = &t.purpose {
        println!("purpose: {purpose}");
    }
    for item in &t.items {
        println!("\n{} [{}] {}", item.code, item.status, item.title);
        for r in &item.requirements {
            println!("  {} ({}) {}", r.id, r.kind, r.text.trim());
            for (name, green) in &r.tests {
                println!("      {} {name}", if *green { "green" } else { "  —  " });
            }
        }
    }
    if !t.decisions.is_empty() {
        println!("\ndecisions: {}", t.decisions.join(", "));
    }
    if !t.documents.is_empty() {
        println!("documents: {}", t.documents.join(", "));
    }
    if !t.links_out.is_empty() {
        let out: Vec<String> = t.links_out.iter().map(ref_label).collect();
        println!("links to:  {}", out.join(", "));
    }
    if !t.links_in.is_empty() {
        println!("linked from: {}", t.links_in.join(", "));
    }
    print_gaps(&t.gaps);
    Ok(())
}

/// A reference as a person would write it: `FEAT-012/R-1`, `ADR-0005`, `architecture/data.md`.
fn ref_label(r: &kanbanr_core::refs::Ref) -> String {
    use kanbanr_core::refs::Ref;
    match r {
        Ref::Item {
            code,
            requirement: Some(req),
        } => format!("{code}/{req}"),
        Ref::Item { code, .. } | Ref::Milestone { code } => code.clone(),
        Ref::Adr { id } | Ref::Goal { id } => id.clone(),
        Ref::Doc { path } | Ref::RepoDoc { path } => path.clone(),
    }
}

fn print_gaps(gaps: &[String]) {
    if gaps.is_empty() {
        println!("\nno gaps");
        return;
    }
    println!("\ngaps ({}):", gaps.len());
    for gap in gaps {
        println!("  - {gap}");
    }
}

/// `kanbanr why` (FEAT-057) — the direct answer to "why does this code exist?".
///
/// Three sources, in order of how much they can be trusted: an annotation on the line names the
/// requirement outright; failing that, `git blame` finds the commit that wrote it and its trailer
/// names one; failing that, the line has no reference and the command says so rather than
/// guessing from the file's neighbours.
/// What `why` found, built once so the text and `--json` answers cannot disagree (DEF-009 R-2).
#[derive(serde::Serialize)]
struct WhyAnswer {
    target: String,
    /// Where the references came from; `None` when the code carries none.
    source: Option<String>,
    /// The line is not committed yet (DEF-011): `references` then holds the item its branch
    /// names, if it names one, and `branch` the branch.
    uncommitted: bool,
    branch: Option<String>,
    references: Vec<WhyRef>,
}

#[derive(serde::Serialize)]
struct WhyRef {
    reference: String,
    items: Vec<WhyItem>,
    goal: Option<String>,
    purpose: Option<String>,
    decisions: Vec<String>,
    documents: Vec<String>,
    /// Set when the trace for this reference could not be read.
    error: Option<String>,
}

#[derive(serde::Serialize)]
struct WhyItem {
    code: String,
    title: String,
    requirements: Vec<WhyRequirement>,
}

#[derive(serde::Serialize)]
struct WhyRequirement {
    id: String,
    text: String,
}

fn why_answer(cli: &Cli, client: &Backend, p: &str, target: &str) -> anyhow::Result<WhyAnswer> {
    let (path, line) = match target.rsplit_once(':') {
        Some((path, number)) if number.chars().all(|c| c.is_ascii_digit()) => {
            (path, number.parse::<usize>().ok())
        }
        _ => (target, None),
    };
    let root = scm::repo_root().ok_or_else(|| anyhow::anyhow!("not inside a git repository"))?;
    let full = root.join(path);
    if !full.exists() {
        anyhow::bail!("{path} is not in this repository");
    }

    // 1) The annotation on the line, or the nearest one above it — `(FEAT-046 R-2)`.
    let text = std::fs::read_to_string(&full).unwrap_or_default();
    let annotated = annotation_for(&text, line);
    // 2) The commit that last touched it, and what its trailer says.
    let blamed = line.and_then(|n| blame_refs(&root, path, n));

    // 3) A line not yet committed has no commit to ask. With no annotation, the branch is the
    // only witness: say so, and name the item it belongs to (DEF-011).
    if annotated.is_none()
        && line.is_some_and(|n| blame_sha(&root, path, n).is_some_and(|s| is_uncommitted(&s)))
    {
        let ctx = scm_context(cli, client)?;
        let refs = branch_item(&ctx).map(|code| vec![code]).unwrap_or_default();
        return Ok(WhyAnswer {
            target: target.to_string(),
            source: None,
            uncommitted: true,
            branch: ctx.branch.clone(),
            references: why_references(client, p, refs)?,
        });
    }

    let (source, refs) = match (&annotated, &blamed) {
        (Some(refs), _) => ("the annotation on the code".to_string(), refs.clone()),
        (None, Some((sha, refs))) if !refs.is_empty() => (format!("commit {sha}"), refs.clone()),
        _ => {
            return Ok(WhyAnswer {
                target: target.to_string(),
                source: None,
                uncommitted: false,
                branch: None,
                references: Vec::new(),
            });
        }
    };

    Ok(WhyAnswer {
        target: target.to_string(),
        source: Some(source),
        uncommitted: false,
        branch: None,
        references: why_references(client, p, refs)?,
    })
}

/// The trace of each reference; one that cannot be read carries its error instead.
fn why_references(client: &Backend, p: &str, refs: Vec<String>) -> anyhow::Result<Vec<WhyRef>> {
    let mut references = Vec::new();
    for reference in refs {
        let resp = client.get(&format!(
            "/projects/{p}/trace?subject={}",
            urlencode(&reference)
        ));
        let mut r = WhyRef {
            reference,
            items: Vec::new(),
            goal: None,
            purpose: None,
            decisions: Vec::new(),
            documents: Vec::new(),
            error: None,
        };
        match resp {
            Ok(resp) => {
                let t: kanbanr_core::trace::Trace = serde_json::from_str(&resp)?;
                r.items = t
                    .items
                    .iter()
                    .map(|item| WhyItem {
                        code: item.code.clone(),
                        title: item.title.clone(),
                        requirements: item
                            .requirements
                            .iter()
                            .map(|q| WhyRequirement {
                                id: q.id.clone(),
                                text: q.text.trim().to_string(),
                            })
                            .collect(),
                    })
                    .collect();
                r.goal = t.goal;
                r.purpose = t.purpose;
                r.decisions = t.decisions;
                r.documents = t.documents;
            }
            Err(e) => r.error = Some(e.to_string()),
        }
        references.push(r);
    }
    Ok(references)
}

fn run_why(cli: &Cli, client: &Backend, target: &str) -> anyhow::Result<()> {
    let p = require_project(cli)?;
    let answer = why_answer(cli, client, &p, target)?;
    if cli.json {
        println!("{}", serde_json::to_string_pretty(&answer)?);
        return Ok(());
    }
    if answer.uncommitted {
        match answer.references.first() {
            Some(r) => {
                println!(
                    "{target} is not committed yet, so no commit names a reference. \
                     The branch {} belongs to {}: that is the item this work is for.\n",
                    answer.branch.as_deref().unwrap_or(""),
                    r.reference
                );
                print_why_references(&answer.references);
            }
            None => println!(
                "{target} is not committed yet, so no commit names a reference, and this branch \
                 names no item. Commit it on an item's branch (kanbanr start <CODE>) and it will \
                 be traced."
            ),
        }
        return Ok(());
    }
    let Some(source) = &answer.source else {
        println!(
            "{target} carries no reference, and the commit that wrote it named none.\n\
             Nothing on the board explains this code — which is the finding, not an error."
        );
        return Ok(());
    };
    let names: Vec<&str> = answer
        .references
        .iter()
        .map(|r| r.reference.as_str())
        .collect();
    println!("{target} — from {source}: {}\n", names.join(", "));
    print_why_references(&answer.references);
    Ok(())
}

fn print_why_references(references: &[WhyRef]) {
    for r in references {
        if let Some(e) = &r.error {
            println!("  {}: {e}", r.reference);
            continue;
        }
        for item in &r.items {
            for q in &item.requirements {
                println!("  requirement  {}/{}: {}", item.code, q.id, q.text);
            }
            if item.requirements.is_empty() {
                println!("  item         {} — {}", item.code, item.title);
            }
        }
        if let Some(goal) = &r.goal {
            println!("  goal         {goal}");
        }
        if let Some(purpose) = &r.purpose {
            println!("  purpose      {purpose}");
        }
        if !r.decisions.is_empty() {
            println!("  decisions    {}", r.decisions.join(", "));
        }
        if !r.documents.is_empty() {
            println!("  Documented in: {}", r.documents.join(", "));
        }
    }
}

/// A code annotation: `(FEAT-046 R-2)` or `(FEAT-046)` in a comment. Looks at the line itself,
/// then upward — annotations sit on the unit that owns the behaviour, not on every line of it.
fn annotation_for(text: &str, line: Option<usize>) -> Option<Vec<String>> {
    let lines: Vec<&str> = text.lines().collect();
    let start = line
        .map(|n| n.min(lines.len()).saturating_sub(1))
        .unwrap_or(0);
    let search: Vec<&str> = match line {
        // Upward from the line, but not the whole file: 40 lines is about a function.
        Some(_) => lines[start.saturating_sub(40)..=start]
            .iter()
            .rev()
            .copied()
            .collect(),
        None => lines.clone(),
    };
    for candidate in search {
        if let Some(found) = parse_annotation(candidate) {
            return Some(found);
        }
    }
    None
}

fn parse_annotation(line: &str) -> Option<Vec<String>> {
    let open = line.find('(')?;
    let close = line[open..].find(')')? + open;
    let inside = line[open + 1..close].trim();
    let mut parts = inside.split_whitespace();
    let code = parts.next()?;
    // A code is `PREFIX-123`; anything else in parentheses is ordinary prose.
    let (prefix, number) = code.split_once('-')?;
    if prefix.is_empty()
        || !prefix.chars().all(|c| c.is_ascii_uppercase())
        || !number.chars().all(|c| c.is_ascii_digit())
    {
        return None;
    }
    match parts.next() {
        Some(requirement) if requirement.starts_with("R-") => {
            Some(vec![format!("{code}/{requirement}")])
        }
        _ => Some(vec![code.to_string()]),
    }
}

/// The id of the commit that last touched this line, or the all-zero id for a line not yet
/// committed. A file git does not track counts as uncommitted too.
fn blame_sha(root: &Path, path: &str, line: usize) -> Option<String> {
    // -C -M follow the line through moves and copies, which is what makes blame survive the
    // refactors that would otherwise lose the link.
    let range = format!("{line},{line}");
    match coderepo::git(
        root,
        &["blame", "-C", "-M", "-L", &range, "--porcelain", "--", path],
    ) {
        Ok(out) => Some(out.split_whitespace().next()?.to_string()),
        Err(_) => coderepo::git(root, &["ls-files", "--error-unmatch", "--", path])
            .is_err()
            .then(|| "0".repeat(40)),
    }
}

/// Whether blame's id is the placeholder git gives a line that is not in any commit.
fn is_uncommitted(sha: &str) -> bool {
    sha.chars().all(|c| c == '0')
}

/// The references in the trailer of the commit that last touched this line.
fn blame_refs(root: &Path, path: &str, line: usize) -> Option<(String, Vec<String>)> {
    let sha = blame_sha(root, path, line)?;
    let message = coderepo::git(root, &["log", "-1", "--format=%B", &sha]).ok()?;
    let refs: Vec<String> = kanbanr_core::scm::parse_refs(&message)
        .into_iter()
        .map(|r| r.as_token().trim_start_matches("kanbanr:").to_string())
        .collect();
    Some((sha.get(..8).unwrap_or(&sha).to_string(), refs))
}

/// The UI folder `review --ui` hands to `serve` (DEF-120): only an explicit `$KANBANR_UI_DIR`.
/// Otherwise `None`, so the server serves the monitor built into the binary, exactly as plain
/// `kanbanr serve` does. A `web/dist` in the current folder is never used: in a kanbanr checkout
/// it is whatever that branch last built, and it served the v0.7.0 monitor from an 0.8.0 binary.
fn review_ui_dir(env_ui_dir: Option<String>) -> Option<String> {
    env_ui_dir.filter(|d| !d.trim().is_empty())
}

/// Refresh the board README's generated block after `claude sync` (DEF-053). A failure is a
/// warning: the CLAUDE.md result stands.
fn refresh_readme(client: &Backend) {
    match client.write(Method::Post, "/readme", Some(json!({}))) {
        Ok(resp) => {
            if serde_json::from_str::<Value>(&resp).is_ok_and(|v| v["changed"] == true) {
                println!("readme: refreshed");
            }
        }
        Err(e) => eprintln!("warning: could not refresh the board README: {e}"),
    }
}

/// The board's reasoning, placed where the agent reads its instructions (FEAT-065).
fn run_claude(cli: &Cli, client: &Backend, cmd: &ClaudeCmd) -> anyhow::Result<()> {
    match cmd {
        ClaudeCmd::Sync { file, show } => {
            let p = require_project(cli)?;
            let resp = client.get(&format!("/projects/{p}/claude-block"))?;
            let block: Option<String> = serde_json::from_str(&resp)?;
            let Some(block) = block else {
                // A board with no charter still has a README (DEF-053).
                if !*show {
                    refresh_readme(client);
                }
                anyhow::bail!(
                    "this project has no charter, so there is nothing to put in front of anyone. \
                     Write one first: `kanbanr charter set --file charter.yaml`."
                );
            };
            if *show {
                print!("{block}");
                return Ok(());
            }
            let path = match file {
                Some(path) => path.clone(),
                None => {
                    let cwd = std::env::current_dir()?;
                    project::project_root(&cwd, project::home_dir().as_deref()).join("CLAUDE.md")
                }
            };
            let existing = std::fs::read_to_string(&path).unwrap_or_default();
            let merged = kanbanr_core::claude::merge(&existing, &block);
            if merged == existing {
                println!("{} is already current", path.display());
            } else {
                kanbanr_core::atomic::write(&path, &merged)?;
                println!(
                    "{} {} — regenerate it with `kanbanr claude sync` whenever the charter changes",
                    if existing.trim().is_empty() {
                        "wrote"
                    } else {
                        "refreshed the kanbanr block in"
                    },
                    path.display()
                );
            }
            refresh_readme(client);
            if let Ok(resp) = get_decisions(client, &format!("/projects/{p}/decisions"))
                && let Ok(view) = serde_json::from_str::<Value>(&resp)
                && let Some(line) = permission_hint(&view, None)
                    .into_iter()
                    .find(|l| !l.contains("are allowed"))
            {
                println!("{line}");
            }
            Ok(())
        }
        ClaudeCmd::Permissions { write } => run_claude_permissions(cli, client, *write),
        ClaudeCmd::Guard => run_docs_guard(cli, client),
    }
}

/// What auto mode needs for each granted delegation in delegated mode (DEF-060): the hint lines
/// `decisions grant|mode|show` and `claude sync` print. `id` limits it to one delegation. Nothing
/// is said for a delegation whose rules were not checked.
fn permission_hint(view: &Value, id: Option<&str>) -> Vec<String> {
    let mut out = Vec::new();
    if view["mode"] != "delegated" {
        return out;
    }
    for g in view["delegations"].as_array().into_iter().flatten() {
        let gid = g["id"].as_str().unwrap_or("");
        if g["state"] != "granted"
            || g["permission_rules_checked"] != true
            || id.is_some_and(|i| i != gid)
        {
            continue;
        }
        let missing: Vec<&str> = g["permission_rules_missing"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect();
        if missing.is_empty() {
            out.push(format!("auto mode: {gid}'s commands are allowed"));
        }
        for rule in missing {
            out.push(format!(
                "auto mode: {gid} needs `{rule}` in .claude/settings.local.json: ask your agent, or \
                 run `kanbanr claude permissions --write`"
            ));
        }
    }
    out
}

/// `GET /projects/{p}/decisions` with the code repository this folder belongs to, so the view can
/// say whether Claude Code's settings allow each delegated command (DEF-060).
fn get_decisions(client: &Backend, base: &str) -> anyhow::Result<String> {
    let cwd = std::env::current_dir()?;
    let root = project::project_root(&cwd, project::home_dir().as_deref());
    client.get_in(base, Some(&root))
}

/// Print the hint for the project's decisions as they stand now; silent when they cannot be read.
fn print_permission_hint(client: &Backend, base: &str, id: Option<&str>) {
    if let Ok(resp) = get_decisions(client, base)
        && let Ok(view) = serde_json::from_str::<Value>(&resp)
    {
        for line in permission_hint(&view, id) {
            println!("{line}");
        }
    }
}

/// `kanbanr claude permissions [--write]` (DEF-060).
fn run_claude_permissions(cli: &Cli, client: &Backend, write: bool) -> anyhow::Result<()> {
    let p = require_project(cli)?;
    let view: Value =
        serde_json::from_str(&get_decisions(client, &format!("/projects/{p}/decisions"))?)?;
    let mode = view["mode"].as_str().unwrap_or("monitor").to_string();
    let cwd = std::env::current_dir()?;
    let root = project::project_root(&cwd, project::home_dir().as_deref());
    let files = kanbanr_core::claude::settings_files(&root);
    let mut rules: Vec<String> = Vec::new();
    if mode == "delegated" {
        for g in view["delegations"].as_array().into_iter().flatten() {
            if g["in_force"] == true {
                rules.extend(
                    g["permission_rules"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|r| r.as_str().map(String::from)),
                );
            }
        }
    }
    rules.sort();
    rules.dedup();
    let allowed: Vec<(String, Option<PathBuf>)> = rules
        .iter()
        .map(|r| (r.clone(), kanbanr_core::claude::allowed_in(&files, r)))
        .collect();
    let missing: Vec<String> = allowed
        .iter()
        .filter(|(_, f)| f.is_none())
        .map(|(r, _)| r.clone())
        .collect();
    let local = root.join(".claude").join("settings.local.json");
    let mut added = Vec::new();
    if write && !missing.is_empty() {
        added = kanbanr_core::claude::add_permission_rules(&local, &missing)?;
    }
    if cli.json {
        let rules_json: Vec<Value> = allowed
            .iter()
            .map(|(r, f)| json!({"rule": r, "allowed_in": f.as_ref().map(|f| f.display().to_string())}))
            .collect();
        println!(
            "{}",
            serde_json::to_string_pretty(
                &json!({"mode": mode, "rules": rules_json, "added": added})
            )?
        );
        return Ok(());
    }
    println!("mode: {mode}");
    if allowed.is_empty() {
        println!("no delegation in force in delegated mode: no permission rule is needed");
    }
    for (rule, file) in &allowed {
        match file {
            Some(f) => println!("{rule}: allowed (in {})", f.display()),
            None if added.contains(rule) => {}
            None => println!("{rule}: missing"),
        }
    }
    // A verdict rule left in this project's file that no delegation in force names.
    if let Some(settings) = std::fs::read_to_string(&local)
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
    {
        for v in ["approve", "ratify", "signoff"] {
            let rule = format!("Bash(kanbanr {v}:*)");
            if !rules.contains(&rule) && kanbanr_core::claude::allows(&settings, &rule) {
                println!("{rule}: not needed now (no delegation in force names it)");
            }
        }
    }
    if write {
        for rule in &added {
            println!("added {rule} to .claude/settings.local.json");
        }
        if added.is_empty() {
            println!("every delegated command is allowed already");
        } else if !kanbanr_core::claude::gitignore_covers(&root, ".claude/settings.local.json") {
            println!(
                "warning: add `.claude/settings.local.json` to .gitignore: this file is this machine's"
            );
        }
    } else if !missing.is_empty() {
        println!(
            "add the missing rules: `kanbanr claude permissions --write` (writes \
             .claude/settings.local.json; nothing is committed)"
        );
    }
    Ok(())
}

/// The documentation rule, enforced rather than requested (FEAT-040, FEAT-065).
///
/// Every document a project produces belongs on its board unless it is part of what the repository
/// ships. That rule lived only in the skill's prose — which is to say, in good intentions — and an
/// agent that forgets it leaves the project's reasoning scattered through a codebase where nothing
/// can find it.
///
/// The decision is **mechanical**: a path, and whether a board is active. It never reads the file
/// and never weighs the charter's prose. A guard that has to interpret is a guard that misfires,
/// and one that misfires gets turned off (ADR-0004).
/// Why a Write or Edit of `target` is refused to every caller, or `None` (FTR-035): a file in the
/// board's pass folder (`passes`), which only kanbanr's hook writes, and a Claude Code settings
/// file (`.claude/settings.json` or `.claude/settings.local.json` of any project, or
/// `settings.json` in the user's Claude Code config dir `config_dir`), where a registered PreToolUse
/// hook could answer a question for the person. A mechanical test of the path, never of content.
fn protected_file_refusal(
    target: &Path,
    passes: &Path,
    config_dir: Option<&Path>,
) -> Option<String> {
    let target = project::normalize(target);
    if target.starts_with(project::normalize(passes)) {
        return Some(
            "refused: a pass is the person's answer, written only by kanbanr's hook from the \
             question the person answered; a verdict is recorded with `--pass`, never by writing \
             one."
                .to_string(),
        );
    }
    let name = target.file_name().and_then(|n| n.to_str()).unwrap_or("");
    let parent = target.parent();
    let project_settings = matches!(name, "settings.json" | "settings.local.json")
        && parent
            .and_then(Path::file_name)
            .is_some_and(|n| n == ".claude");
    let user_settings = name == "settings.json"
        && config_dir.is_some_and(|c| parent.is_some_and(|p| p == project::normalize(c)));
    if project_settings || user_settings {
        return Some(
            "refused: Claude Code's settings decide which hooks answer questions for the person, \
             so the person edits them by hand. To add an allow rule for a kanbanr command, run \
             `kanbanr claude permissions --write`."
                .to_string(),
        );
    }
    None
}

fn run_docs_guard(cli: &Cli, client: &Backend) -> anyhow::Result<()> {
    let payload: Value = serde_json::from_str(&hook_stdin()).unwrap_or(Value::Null);
    let path = payload["tool_input"]["file_path"]
        .as_str()
        .unwrap_or_default();
    if path.is_empty() {
        return Ok(());
    }
    // An agent edits files only in its own worktree and the temporary directory, never the board;
    // a design agent edits nothing outside the temporary directory (FEAT-214).
    let here = payload["cwd"]
        .as_str()
        .map(PathBuf::from)
        .or_else(|| std::env::current_dir().ok())
        .unwrap_or_default();
    // The decision mode and the delegations are written by kanbanr only, whoever edits (FTR-028).
    {
        let target = project::normalize(&here.join(path));
        let board = project::normalize(client.store().data_dir());
        let in_projects = target
            .parent()
            .and_then(Path::parent)
            .and_then(Path::file_name)
            .is_some_and(|n| n == "projects");
        if target.starts_with(&board)
            && in_projects
            && target
                .file_name()
                .is_some_and(|n| n == kanbanr_core::decisions::DECISIONS_FILE)
        {
            println!(
                "{}",
                json!({"hookSpecificOutput": {
                    "hookEventName": "PreToolUse",
                    "permissionDecision": "deny",
                    "permissionDecisionReason": "refused: decisions.yaml is where the person chose \
                        to take decisions and what they delegated, written only by kanbanr: the \
                        mode, a grant and a review are theirs, on the Review page.",
                }})
            );
            return Ok(());
        }
        // The baseline and the packs a project follows are written by kanbanr only (FTR-033):
        // `projects/<id>/baseline.yaml` and `projects/<id>/packs/<name>.yaml`.
        let parent_is = |levels: usize, name: &str| {
            let mut at = target.parent();
            for _ in 1..levels {
                at = at.and_then(Path::parent);
            }
            at.and_then(Path::file_name).is_some_and(|n| n == name)
        };
        let baseline_file = in_projects
            && target
                .file_name()
                .is_some_and(|n| n == kanbanr_core::baseline::BASELINE_FILE);
        // The system baseline is written by kanbanr only too (FTR-006).
        let system_baseline_file = in_projects
            && target
                .file_name()
                .is_some_and(|n| n == kanbanr_core::systembaseline::BASELINE_FILE);
        if target.starts_with(&board) && system_baseline_file {
            println!(
                "{}",
                json!({"hookSpecificOutput": {
                    "hookEventName": "PreToolUse",
                    "permissionDecision": "deny",
                    "permissionDecisionReason": SYSTEM_BASELINE_FILE_REFUSAL,
                }})
            );
            return Ok(());
        }
        let pack_file = parent_is(1, kanbanr_core::profile::APPLIED_DIR)
            && parent_is(3, "projects")
            && target.extension().is_some_and(|e| e == "yaml");
        if target.starts_with(&board) && (baseline_file || pack_file) {
            println!(
                "{}",
                json!({"hookSpecificOutput": {
                    "hookEventName": "PreToolUse",
                    "permissionDecision": "deny",
                    "permissionDecisionReason": BASELINE_FILES_REFUSAL,
                }})
            );
            return Ok(());
        }
    }
    // A pass and Claude Code's settings are kanbanr's and the person's, whoever edits (FTR-035).
    if let Some(why) = protected_file_refusal(
        &here.join(path),
        &kanbanr_core::passes::dir(client.store()),
        kanbanr_core::claude::claude_config_dir().as_deref(),
    ) {
        println!(
            "{}",
            json!({"hookSpecificOutput": {
                "hookEventName": "PreToolUse",
                "permissionDecision": "deny",
                "permissionDecisionReason": why,
            }})
        );
        return Ok(());
    }
    // A scope governs the agent it was issued to, never the coordinator (DEF-027).
    let caller = kanbanr_core::agentscope::Caller::of_hook(&payload);
    if caller == kanbanr_core::agentscope::Caller::Agent
        && let Some(wt) = kanbanr_core::agentscope::agent_context(&here)
    {
        let target = project::normalize(&here.join(path));
        let temp = project::normalize(&std::env::temp_dir());
        let board = project::normalize(client.store().data_dir());
        let id = kanbanr_core::agentscope::read_pointer(&wt.git_dir)
            .map(|p| p.scope)
            .unwrap_or_else(|| "none".to_string());
        let design = matches!(
            process_scope_as(client, &here, caller),
            kanbanr_core::agentscope::ProcessScope::Scoped(s)
                if s.role == kanbanr_core::agentscope::Role::Design
        );
        let why = if target.starts_with(&board) {
            Some(format!(
                "refused by agent scope {id}: the board is written only through kanbanr, never by \
                 editing its files."
            ))
        } else if design && !target.starts_with(&temp) {
            Some(format!(
                "refused by agent scope {id} (design): a design agent does not commit or edit code."
            ))
        } else if !target.starts_with(&wt.root) && !target.starts_with(&temp) {
            Some(format!(
                "refused by agent scope {id}: {} is outside this agent's worktree ({}).",
                target.display(),
                wt.root.display()
            ))
        } else {
            None
        };
        if let Some(why) = why {
            println!(
                "{}",
                json!({"hookSpecificOutput": {
                    "hookEventName": "PreToolUse",
                    "permissionDecision": "deny",
                    "permissionDecisionReason": why,
                }})
            );
            return Ok(());
        }
    }
    // Only a project that actually keeps a board has an alternative to offer.
    let Ok(p) = require_project(cli) else {
        return Ok(());
    };
    if client.get(&format!("/projects/{p}")).is_err() {
        return Ok(());
    }
    let Ok(cwd) = std::env::current_dir() else {
        return Ok(());
    };
    let root = project::project_root(&cwd, project::home_dir().as_deref());
    // Only markdown is the guard's business, so only markdown costs a `git rev-parse` (DEF-065).
    let markdown = Path::new(path)
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("md") || e.eq_ignore_ascii_case("markdown"));
    if !markdown {
        return Ok(());
    }
    let Some(suggestion) = kanbanr_core::claude::docs_guard_suggestion(path, &cwd, &root) else {
        return Ok(());
    };
    println!(
        "{}",
        json!({"hookSpecificOutput": {
            "hookEventName": "PreToolUse",
            "permissionDecision": "deny",
            "permissionDecisionReason": kanbanr_core::claude::docs_guard_reason(&suggestion),
        }})
    );
    Ok(())
}

/// Architecture decisions (FEAT-057).
fn run_adr(cli: &Cli, client: &Backend, cmd: &AdrCmd) -> anyhow::Result<()> {
    let p = require_project(cli)?;
    match cmd {
        AdrCmd::New {
            title,
            affects,
            driven_by,
            quality,
            zachman,
            layer,
            status,
            deciders,
        } => {
            let body = json!({
                "title": title,
                "status": status,
                "affects": affects,
                "driven_by": driven_by,
                "quality": quality,
                "zachman": zachman,
                "layer": layer.clone().unwrap_or_default(),
                "deciders": deciders,
            });
            let resp = client.write(Method::Post, &format!("/projects/{p}/adrs"), Some(body))?;
            let adr: kanbanr_core::adr::Adr = serde_json::from_str(&resp)?;
            print_write(
                cli,
                &resp,
                format!(
                    "{} scaffolded at {} — fill in Context, Decision, Alternatives, Consequences \
                     and Compliance (`kanbanr doc show {}`)",
                    adr.id, adr.path, adr.path
                ),
            );
            Ok(())
        }
        AdrCmd::List { for_item } => {
            let resp = client.get(&format!("/projects/{p}/adrs"))?;
            if cli.json {
                println!("{}", pretty(&resp));
                return Ok(());
            }
            let adrs: Vec<kanbanr_core::adr::Adr> = serde_json::from_str(&resp)?;
            let shown = kanbanr_core::adr::for_item_filter(&adrs, for_item.as_deref());
            if shown.is_empty() {
                println!("(no decisions recorded)");
            }
            for adr in shown {
                println!("{:<9} {:<11} {}", adr.id, adr.status, adr.title);
                let mut detail = Vec::new();
                if !adr.affects.is_empty() {
                    detail.push(format!("affects {}", adr.affects.join(", ")));
                }
                if !adr.driven_by.is_empty() {
                    detail.push(format!("driven by {}", adr.driven_by.join(", ")));
                }
                if !adr.superseded_by.is_empty() {
                    detail.push(format!("superseded by {}", adr.superseded_by));
                }
                let missing = adr.missing_sections();
                if !missing.is_empty() {
                    detail.push(format!("unwritten: {}", missing.join(", ")));
                }
                if !detail.is_empty() {
                    println!("          {}", detail.join(" · "));
                }
            }
            Ok(())
        }
        AdrCmd::Supersede { id, replaces } => {
            let resp = client.write(
                Method::Post,
                &format!("/projects/{p}/adrs/{id}/supersede"),
                Some(json!({ "replaces": replaces })),
            )?;
            let out: Value = serde_json::from_str(&resp)?;
            let affected = out["affected"]
                .as_array()
                .map(|a| {
                    a.iter()
                        .filter_map(|v| v.as_str())
                        .collect::<Vec<_>>()
                        .join(", ")
                })
                .unwrap_or_default();
            print_write(
                cli,
                &resp,
                format!(
                    "{id} supersedes {replaces}{}",
                    if affected.is_empty() {
                        String::new()
                    } else {
                        format!(
                            "\nthese rested on {replaces} and now stand on an overturned \
                             decision — review them: {affected}"
                        )
                    }
                ),
            );
            Ok(())
        }
        AdrCmd::History { id } => {
            let resp = client.get(&format!("/projects/{p}/adrs"))?;
            let adrs: Vec<kanbanr_core::adr::Adr> = serde_json::from_str(&resp)?;
            let chain = kanbanr_core::adr::lineage(&adrs, id);
            if cli.json {
                println!("{}", serde_json::to_string_pretty(&chain)?);
                return Ok(());
            }
            for (i, step) in chain.iter().enumerate() {
                let title = adrs
                    .iter()
                    .find(|a| &a.id == step)
                    .map(|a| a.title.clone())
                    .unwrap_or_default();
                println!("{}{step}  {title}", "  ".repeat(i));
            }
            Ok(())
        }
        AdrCmd::Accept { id, by } => {
            let who = verdict_author(cli, by.as_ref())?;
            let resp = client.write(
                Method::Post,
                &format!("/projects/{p}/adrs/{id}/accept"),
                Some(json!({ "by": who })),
            )?;
            print_write(cli, &resp, format!("{id} accepted by {who}"));
            Ok(())
        }
        AdrCmd::Reject { id, reason, by } => {
            let who = verdict_author(cli, by.as_ref())?;
            let resp = client.write(
                Method::Post,
                &format!("/projects/{p}/adrs/{id}/reject"),
                Some(json!({ "by": who, "reason": reason })),
            )?;
            print_write(cli, &resp, format!("{id} rejected by {who}"));
            Ok(())
        }
    }
}

/// The route `kanbanr lessons` reads.
fn lessons_path(p: &str, for_item: Option<&str>, all: bool) -> String {
    let mut query = Vec::new();
    if let Some(code) = for_item {
        query.push(format!("for={}", urlencode(code)));
    }
    if all {
        query.push("all=1".to_string());
    }
    format!(
        "/projects/{p}/lessons{}{}",
        if query.is_empty() { "" } else { "?" },
        query.join("&")
    )
}

/// The text `kanbanr lessons` prints, also gathered by `kanbanr recover` (DEF-093).
fn lessons_text(
    client: &Backend,
    p: &str,
    for_item: Option<&str>,
    all: bool,
) -> anyhow::Result<String> {
    let resp = client.get(&lessons_path(p, for_item, all))?;
    let lessons: Vec<kanbanr_core::lessons::Lesson> = serde_json::from_str(&resp)?;
    if lessons.is_empty() {
        return Ok("(nothing learned here yet)\n".to_string());
    }
    Ok(lessons.iter().map(lesson_line).collect())
}

/// Lessons (FEAT-055). Confidence is printed as a percentage, with what it came from, because a
/// lesson you cannot trace is advice — and advice with a number on it is worse than advice.
fn lesson_line(l: &kanbanr_core::lessons::Lesson) -> String {
    let mut out = format!(
        "{:<6} {:>3}%  {}\n",
        l.id,
        (l.confidence_now() * 100.0).round() as i64,
        l.lesson.trim()
    );
    let mut origin: Vec<String> = Vec::new();
    if !l.from_item.is_empty() {
        origin.push(format!("from {}", l.from_item));
    }
    if !l.from_retro.is_empty() {
        origin.push(format!("retro {}", l.from_retro));
    }
    if !l.evidence.is_empty() {
        origin.push(l.evidence.trim().to_string());
    }
    if !l.tags.is_empty() {
        origin.push(format!("tags: {}", l.tags.join(", ")));
    }
    if !origin.is_empty() {
        out.push_str(&format!("       {}\n", origin.join(" · ")));
    }
    out
}

fn run_lesson(cli: &Cli, client: &Backend, cmd: &LessonCmd) -> anyhow::Result<()> {
    let p = require_project(cli)?;
    match cmd {
        LessonCmd::Add {
            lesson,
            kind,
            from_item,
            from_retro,
            evidence,
            tags,
            goals,
        } => {
            let body = json!({
                "lesson": lesson,
                "kind": kind,
                "from_item": from_item.clone().unwrap_or_default(),
                "from_retro": from_retro.clone().unwrap_or_default(),
                "evidence": evidence.clone().unwrap_or_default(),
                "tags": tags,
                "goals": goals,
            });
            let resp = client.write(Method::Post, &format!("/projects/{p}/lessons"), Some(body))?;
            let recorded: kanbanr_core::lessons::Lesson = serde_json::from_str(&resp)?;
            print_write(cli, &resp, lesson_line(&recorded).trim_end().to_string());
            Ok(())
        }
        LessonCmd::Affirm { id, note } | LessonCmd::Contradict { id, note } => {
            let affirm = matches!(cmd, LessonCmd::Affirm { .. });
            let verdict = if affirm { "affirm" } else { "contradict" };
            let resp = client.write(
                Method::Post,
                &format!("/projects/{p}/lessons/{id}/{verdict}"),
                Some(json!({ "note": note.clone().unwrap_or_default() })),
            )?;
            let judged: kanbanr_core::lessons::Lesson = serde_json::from_str(&resp)?;
            let retired = judged.status == kanbanr_core::lessons::LessonStatus::Retired;
            print_write(
                cli,
                &resp,
                format!(
                    "{}{}",
                    lesson_line(&judged).trim_end(),
                    if retired {
                        "\n       retired — kept as a record, no longer surfaced"
                    } else {
                        ""
                    }
                ),
            );
            Ok(())
        }
    }
}

/// A wave's retrospective (FEAT-054). The printed form is deliberately plain: these are the
/// numbers a narrative has to be consistent with, and a chart would invite reading a trend into
/// five data points.
#[allow(clippy::too_many_arguments)]
fn run_retro(
    cli: &Cli,
    client: &Backend,
    milestone: Option<&str>,
    since: Option<&str>,
    label: Option<&str>,
    sprint: Option<&str>,
    write: bool,
    due: bool,
) -> anyhow::Result<()> {
    let p = require_project(cli)?;
    if due {
        let resp = client.get(&format!("/projects/{p}/retro/due"))?;
        if cli.json {
            println!("{}", pretty(&resp));
            return Ok(());
        }
        let waves: Vec<String> = serde_json::from_str(&resp)?;
        if waves.is_empty() {
            println!("no retro is due");
        } else {
            for wave in waves {
                println!("{wave} is finished and has no retro — `kanbanr retro {wave} --write`");
            }
        }
        return Ok(());
    }

    let since = since.map(kanbanr_core::report::parse_since);
    let mut query = Vec::new();
    for (key, value) in [
        ("milestone", milestone.map(str::to_string)),
        ("since", since.clone()),
        ("label", label.map(str::to_string)),
        ("sprint", sprint.map(str::to_string)),
    ] {
        if let Some(value) = value {
            query.push(format!("{key}={}", urlencode(&value)));
        }
    }
    let path = format!(
        "/projects/{p}/retro{}{}",
        if query.is_empty() { "" } else { "?" },
        query.join("&")
    );
    // From the project folder the retro also counts proofs that name a missing test (MNT-001).
    let resp = client.get_in(&path, code_repo().as_deref())?;
    if cli.json {
        println!("{}", pretty(&resp));
        return Ok(());
    }
    let retro: kanbanr_core::retro::Retro = serde_json::from_str(&resp)?;
    let facts = kanbanr_core::retro::markdown(&retro);
    print!("{facts}");

    if write {
        let wave = kanbanr_core::retro::Wave {
            milestone: milestone.map(str::to_string),
            since,
            label: label.map(str::to_string),
            sprint: sprint.map(str::to_string),
        };
        let doc = kanbanr_core::retro::document_path(&wave, milestone.or(sprint));
        let body = format!("{facts}{}", kanbanr_core::retro::scaffold());
        client.write(
            Method::Put,
            &format!("/projects/{p}/docs/content"),
            Some(json!({ "path": doc, "content": body })),
        )?;
        println!("\nwritten to {doc}");
    }
    Ok(())
}

/// The board, the repo and the branch, resolved together (FEAT-056). Every SCM command needs the
/// same three things, and needs to fail the same helpful way when one is missing.
struct Context {
    project: Project,
    root: PathBuf,
    branch: Option<String>,
}

fn scm_context(cli: &Cli, client: &Backend) -> anyhow::Result<Context> {
    let p = require_project(cli)?;
    let project = get_project(client, &p)?;
    let root = scm::repo_root().ok_or_else(|| {
        anyhow::anyhow!("not inside a git repository — run this in the code repo")
    })?;
    let branch = coderepo::current_branch(&root);
    Ok(Context {
        project,
        root,
        branch,
    })
}

/// [`scm_context`] for a directory other than the one this process runs in (FEAT-127): the repo
/// at `dir`, judged against the board *its* `.kanbanr` marker names. A folder with no marker is not
/// a kanbanr project, so this fails and the guard stays out of it.
fn scm_context_in(dir: &Path) -> anyhow::Result<Context> {
    // Resolved on disk first: the marker search walks up the path as written, and
    // `session/../other` passes through `session` — whose marker is the wrong one.
    let dir = &project::normalize(dir);
    let home = project::home_dir();
    project::find_marker(dir, home.as_deref())
        .ok_or_else(|| anyhow::anyhow!("{} is not tracked with kanbanr", dir.display()))?;
    let env_project = std::env::var("KANBANR_PROJECT").ok();
    let env_data = std::env::var("KANBANR_DATA_DIR").ok();
    let p = project::resolve_project_in(None, env_project.as_deref(), dir, home.as_deref())
        .ok_or_else(|| anyhow::anyhow!("could not determine the project of {}", dir.display()))?;
    let data_dir = project::resolve_data_dir_in(None, env_data.as_deref(), dir, home.as_deref());
    let project = get_project(&Backend::new(data_dir.path), &p)?;
    let root = coderepo::repo_root_in(dir)
        .ok_or_else(|| anyhow::anyhow!("{} is not inside a git repository", dir.display()))?;
    let branch = coderepo::current_branch(&root);
    Ok(Context {
        project,
        root,
        branch,
    })
}

/// The item the current branch is about (FEAT-056): core's rule, for this context.
fn branch_item(ctx: &Context) -> Option<String> {
    kanbanr_core::scm::branch_item(&ctx.project, ctx.branch.as_deref())
}

/// `sprints=on&releases=off`, from `git model`'s preview flags; None when neither is given.
fn cadence_query(sprints: &Option<String>, releases: &Option<String>) -> Option<String> {
    let parts: Vec<String> = [("sprints", sprints), ("releases", releases)]
        .into_iter()
        .filter_map(|(k, v)| v.as_ref().map(|v| format!("{k}={v}")))
        .collect();
    (!parts.is_empty()).then(|| parts.join("&"))
}

/// `git model --sprints/--releases` where there is no board yet (FEAT-194 R-2): the model that
/// cadence gives over all-off, so setup can show it before anything is written.
fn run_git_model_preview(
    cli: &Cli,
    sprints: &Option<String>,
    releases: &Option<String>,
) -> anyhow::Result<()> {
    let on = |v: &Option<String>| v.as_deref().map(|v| v == "on");
    let model = kanbanr_core::gitmodel::preview(
        kanbanr_core::config::ProjectConfig::default_for("preview"),
        on(sprints),
        on(releases),
        &[],
        scm::repo_root().as_deref(),
    );
    let resp = serde_json::to_string(&kanbanr_core::gitmodel::view(&model))?;
    print_git_model(cli, &resp)
}

/// Print `git model`'s answer: the JSON as it is, or the model in a few lines.
fn print_git_model(cli: &Cli, resp: &str) -> anyhow::Result<()> {
    if cli.json {
        println!("{}", pretty(resp));
        return Ok(());
    }
    let v: Value = serde_json::from_str(resp)?;
    let m = &v["model"];
    let s = |k: &str| m[k].as_str().unwrap_or_default().to_string();
    let list = |k: &str| -> String {
        m[k].as_array()
            .into_iter()
            .flatten()
            .filter_map(|x| x.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    };
    println!("topology:   {}", s("topology").replace('_', " "));
    println!("main:       {}", s("main"));
    println!(
        "line:       {}",
        m["line"]
            .as_str()
            .unwrap_or("none — start a sprint to have one")
    );
    println!(
        "branch at:  {}",
        v["branch_from"].as_str().unwrap_or_default()
    );
    println!("production: at the {}", s("production").replace('_', " "));
    println!("items:      {}", list("item_patterns"));
    println!("protected:  {}", list("protected"));
    let automated = m["automated"].as_bool().unwrap_or(false);
    println!(
        "kanbanr merges{}:",
        if automated {
            ""
        } else {
            " (once the model is on)"
        }
    );
    for merge in v["kanbanr_merges"].as_array().into_iter().flatten() {
        println!("  - {}", merge.as_str().unwrap_or_default());
    }
    println!("pushing:    never automatic — you review and push");
    println!(
        "automation: {}",
        if automated {
            "on — start, sprints and the hooks follow this model"
        } else {
            "off — a description only (`kanbanr config cadence --git-model on`)"
        }
    );
    Ok(())
}

fn run_git(cli: &Cli, client: &Backend, cmd: &GitCmd) -> anyhow::Result<()> {
    match cmd {
        GitCmd::InstallHooks { force } => {
            let root =
                scm::repo_root().ok_or_else(|| anyhow::anyhow!("not inside a git repository"))?;
            let installed = scm::install_hooks(&root, *force)?;
            println!(
                "installed {} in {}: a commit now has to say which item it serves",
                installed.join(" and "),
                root.display()
            );
            Ok(())
        }
        GitCmd::UninstallHooks => {
            let root =
                scm::repo_root().ok_or_else(|| anyhow::anyhow!("not inside a git repository"))?;
            let removed = scm::uninstall_hooks(&root)?;
            println!("removed {removed} kanbanr hook(s)");
            Ok(())
        }
        GitCmd::CheckMsg { file } => run_check_msg(cli, client, file),
        GitCmd::Guard => run_guard(cli, Some(client)),
        GitCmd::CheckBranch => run_check_branch(cli, client),
        GitCmd::CheckPush => run_check_push(Some(client)),
        GitCmd::Doctor => {
            let p = require_project(cli)?;
            let root =
                scm::repo_root().ok_or_else(|| anyhow::anyhow!("not inside a git repository"))?;
            let resp = client.get_in(&format!("/projects/{p}/git/doctor"), Some(&root))?;
            let issues: Vec<Value> = serde_json::from_str(&resp)?;
            let has_error = issues.iter().any(|i| i["severity"] == "error");
            if cli.json {
                println!("{}", pretty(&resp));
            } else {
                let model: Value = serde_json::from_str(
                    &client.get_in(&format!("/projects/{p}/git/model"), Some(&root))?,
                )?;
                let automated = model["model"]["automated"].as_bool().unwrap_or(false);
                println!(
                    "topology: {}; {}",
                    model["model"]["topology"]
                        .as_str()
                        .unwrap_or_default()
                        .replace('_', " "),
                    if automated {
                        "the git model is on"
                    } else {
                        "the git model is off: these findings are against the derived model"
                    }
                );
                for (label, severity) in [("Errors", "error"), ("Warnings", "warning")] {
                    let found: Vec<&Value> = issues
                        .iter()
                        .filter(|i| i["severity"] == severity)
                        .collect();
                    if found.is_empty() {
                        continue;
                    }
                    println!("{label} ({}):", found.len());
                    for i in found {
                        let code = i["code"]
                            .as_str()
                            .map(|c| format!("{c}: "))
                            .unwrap_or_default();
                        println!("  {code}{}", i["message"].as_str().unwrap_or_default());
                    }
                }
                if issues.is_empty() {
                    println!("clean: the board and the branches agree");
                }
            }
            if has_error {
                std::process::exit(1);
            }
            Ok(())
        }
        GitCmd::Forward { version } => {
            let p = require_project(cli)?;
            let root =
                scm::repo_root().ok_or_else(|| anyhow::anyhow!("not inside a git repository"))?;
            let resp = client.write_in(
                Method::Post,
                &format!("/projects/{p}/git/forward/{}", urlencode(version)),
                Some(json!({})),
                Some(&root),
            )?;
            let v: Value = serde_json::from_str(&resp)?;
            let (from, into) = (
                v["from"].as_str().unwrap_or_default(),
                v["into"].as_str().unwrap_or_default(),
            );
            let said = match v["sha"].as_str() {
                None => format!("{into} already has everything in {from}: nothing to forward"),
                Some(sha) => format!(
                    "merged {from} forward into {into} ({})",
                    &sha[..sha.len().min(12)]
                ),
            };
            print_write(cli, &resp, said);
            Ok(())
        }
        GitCmd::Tidy { yes } => {
            let p = require_project(cli)?;
            let root =
                scm::repo_root().ok_or_else(|| anyhow::anyhow!("not inside a git repository"))?;
            // A scope still in force for a finished item: name it so it can be revoked (DEF-096).
            let held_note = |c: &Value| -> Option<String> {
                let id = c["held_by"].as_str()?;
                Some(match c["item"].as_str() {
                    Some(item) => format!(
                        "  (scope {id} is still in force for {item}, which is finished: revoke it \
                         with kanbanr scope revoke {id} --reason \"{item} finished\")"
                    ),
                    None => format!(
                        "  (scope {id} is still in force for a finished item: revoke it with \
                         kanbanr scope revoke {id} --reason \"item finished\")"
                    ),
                })
            };
            if !*yes {
                let resp = client.get_in(&format!("/projects/{p}/git/tidy"), Some(&root))?;
                if cli.json {
                    println!("{}", pretty(&resp));
                    return Ok(());
                }
                let v: Value = serde_json::from_str(&resp)?;
                let list = v["candidates"].as_array().cloned().unwrap_or_default();
                if list.is_empty() {
                    println!("no merged branches to delete");
                    return Ok(());
                }
                for c in &list {
                    println!(
                        "  {}  ({}; tip {})",
                        c["branch"].as_str().unwrap_or_default(),
                        c["why"].as_str().unwrap_or_default(),
                        c["tip"]
                            .as_str()
                            .unwrap_or_default()
                            .get(..7)
                            .unwrap_or_default()
                    );
                    if let Some(note) = held_note(c) {
                        println!("{note}");
                    }
                }
                println!(
                    "nothing deleted; run `kanbanr git tidy --yes` to delete these {}",
                    list.len()
                );
                return Ok(());
            }
            // The outcome names no scope: read the listing first for the notes (DEF-096).
            let notes: std::collections::BTreeMap<String, String> = if cli.json {
                Default::default()
            } else {
                let listed: Value = serde_json::from_str(
                    &client.get_in(&format!("/projects/{p}/git/tidy"), Some(&root))?,
                )?;
                listed["candidates"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|c| Some((c["branch"].as_str()?.to_string(), held_note(c)?)))
                    .collect()
            };
            let resp = client.write_in(
                Method::Post,
                &format!("/projects/{p}/git/tidy"),
                Some(json!({})),
                Some(&root),
            )?;
            let v: Value = serde_json::from_str(&resp)?;
            if cli.json {
                println!("{}", pretty(&resp));
            } else {
                for d in v["deleted"].as_array().into_iter().flatten() {
                    let branch = d["branch"].as_str().unwrap_or_default();
                    println!(
                        "deleted {} (was {})",
                        branch,
                        d["tip"]
                            .as_str()
                            .unwrap_or_default()
                            .get(..7)
                            .unwrap_or_default()
                    );
                    if let Some(note) = notes.get(branch) {
                        println!("{note}");
                    }
                }
                for k in v["skipped"].as_array().into_iter().flatten() {
                    println!(
                        "kept {}: {}",
                        k["branch"].as_str().unwrap_or_default(),
                        k["why"].as_str().unwrap_or_default()
                    );
                }
                if v["deleted"].as_array().is_none_or(|d| d.is_empty())
                    && v["skipped"].as_array().is_none_or(|d| d.is_empty())
                {
                    println!("no merged branches to delete");
                }
            }
            if v["skipped"].as_array().is_some_and(|s| !s.is_empty()) {
                std::process::exit(1);
            }
            Ok(())
        }
        GitCmd::Model { sprints, releases } => {
            let p = require_project(cli)?;
            let preview = cadence_query(sprints, releases);
            let resp = match &preview {
                // A preview reads the repository when there is one, and needs none.
                Some(q) => client.get_in(
                    &format!("/projects/{p}/git/model?{q}"),
                    scm::repo_root().as_deref(),
                )?,
                None => {
                    let root = scm::repo_root()
                        .ok_or_else(|| anyhow::anyhow!("not inside a git repository"))?;
                    client.get_in(&format!("/projects/{p}/git/model"), Some(&root))?
                }
            };
            print_git_model(cli, &resp)
        }
        GitCmd::Status => {
            let ctx = scm_context(cli, client)?;
            let item = branch_item(&ctx);
            println!("repo:    {}", ctx.root.display());
            // FTR-059 R-1: each kanbanr git hook that does not run, with its fix.
            let findings = hookhealth::git_hook_findings(&ctx.root);
            if findings.is_empty() {
                println!("hooks:   installed");
            } else {
                println!("hooks:");
                for f in &findings {
                    println!("  {f}");
                }
            }
            println!("branch:  {}", ctx.branch.as_deref().unwrap_or("(detached)"));
            println!("default: {}", coderepo::default_branch(&ctx.root));
            match item {
                Some(code) => println!("item:    {code}"),
                None => println!("item:    (this branch belongs to no item)"),
            }
            Ok(())
        }
    }
}

/// The hooks that tell a sub-agent from the coordinator, and so read their payload before the
/// board is opened (DEF-027).
fn is_identifying_hook(command: &Command) -> bool {
    matches!(
        command,
        Command::Capture { junit: None, .. }
            | Command::Git(GitCmd::Guard)
            | Command::Claude(ClaudeCmd::Guard)
            | Command::Decisions(DecisionsCmd::Heard | DecisionsCmd::Asked)
    )
}

/// A hook's stdin, read once: the board lookup and the hook itself both need it.
static HOOK_STDIN: std::sync::OnceLock<String> = std::sync::OnceLock::new();

fn hook_stdin() -> String {
    HOOK_STDIN
        .get_or_init(|| {
            use std::io::Read;
            let mut raw = String::new();
            let _ = std::io::stdin().read_to_string(&mut raw);
            raw
        })
        .clone()
}

/// A hook finds its board from the folder it is registered for, not from the shell's working
/// folder (DEF-027): the shell may stand in a worktree outside the repository, or one whose copy
/// of the `.kanbanr` marker points nowhere. `--data-dir`, `--project` and the `KANBANR_*`
/// variables still win.
fn apply_hook_board(cli: &mut Cli) {
    let payload: Value = serde_json::from_str(&hook_stdin()).unwrap_or(Value::Null);
    let (data_dir, project) = hook_board_in(
        &payload,
        std::env::var("CLAUDE_PROJECT_DIR").ok(),
        std::env::var("KANBANR_DATA_DIR").ok().as_deref(),
        std::env::var("KANBANR_PROJECT").ok().as_deref(),
        project::home_dir().as_deref(),
    );
    if cli.data_dir.is_none() {
        cli.data_dir = data_dir.map(|d| d.display().to_string());
    }
    if cli.project.is_none() {
        cli.project = project;
    }
}

/// The data folder and project a hook belongs to, from the folder it is registered for. The data
/// folder is named only when that folder's `.kanbanr` marker names one; otherwise the process's
/// own lookup stands.
fn hook_board_in(
    payload: &Value,
    project_dir: Option<String>,
    env_data: Option<&str>,
    env_project: Option<&str>,
    home: Option<&Path>,
) -> (Option<PathBuf>, Option<String>) {
    let dir = hook_dir_in(payload, project_dir);
    let resolved = project::resolve_data_dir_in(None, env_data, &dir, home);
    let data = (resolved.source == project::DataDirSource::Marker).then_some(resolved.path);
    let project = if env_project.is_some_and(|p| !p.is_empty()) {
        None
    } else {
        project::resolve_project_in(None, None, &dir, home)
    };
    (data, project)
}

/// What the Bash guard decides about who is calling (DEF-027).
#[derive(Debug, PartialEq, Eq)]
enum GuardDecision {
    Allow,
    Deny(String),
}

/// The folder a hook belongs to: the project folder Claude Code started the session in
/// (`CLAUDE_PROJECT_DIR`, when it exists), else the payload's `cwd`, else this process's folder.
fn hook_dir_in(payload: &Value, project_dir: Option<String>) -> PathBuf {
    project_dir
        .filter(|d| !d.is_empty())
        .map(PathBuf::from)
        .filter(|d| d.is_dir())
        .or_else(|| payload["cwd"].as_str().map(PathBuf::from))
        .or_else(|| std::env::current_dir().ok())
        .unwrap_or_default()
}

/// Who is calling decides which rules apply to a Bash command (DEF-027). A sub-agent is held to
/// its scope's boundaries, and stopped outright once the scope is revoked or expired. The
/// coordinator is not governed by a scope, but is kept out of agent worktrees, with the way out
/// named. A hook call without a board (`board` is `None`) cannot read a scope: an agent's commit
/// is refused then, as before. Pure apart from reading the board and the folders it names.
fn bash_guard_decision(payload: &Value, board: Option<&Path>) -> GuardDecision {
    use kanbanr_core::agentscope::{self, Caller};
    let command = &without_heredoc_bodies(payload["tool_input"]["command"].as_str().unwrap_or(""));
    let base = payload["cwd"]
        .as_str()
        .map(PathBuf::from)
        .or_else(|| std::env::current_dir().ok())
        .unwrap_or_default();
    match Caller::of_hook(payload) {
        Caller::Agent => {
            let Some(wt) = agentscope::agent_context(&base) else {
                return GuardDecision::Allow;
            };
            if let Some(board) = board
                && let Some(why) =
                    agentscope::dead_scope(&kanbanr_core::store::Store::new(board), &base)
            {
                return GuardDecision::Deny(why);
            }
            if let Some(why) = scoped_command_refusal(command, &base, &wt, board) {
                return GuardDecision::Deny(why);
            }
            if is_git_commit(command)
                && board.is_none()
                && let Some(pointer) = agentscope::read_pointer(&wt.git_dir)
            {
                return GuardDecision::Deny(format!(
                    "refused: the scope file here names {}, but its board cannot be read, so \
                     nothing is committed under it until it can.",
                    pointer.scope
                ));
            }
            GuardDecision::Allow
        }
        Caller::Coordinator => coordinator_refusal(command, &base)
            .map(GuardDecision::Deny)
            .unwrap_or(GuardDecision::Allow),
        // A hook call is never a person's or an unidentified session's.
        Caller::Person | Caller::Session => GuardDecision::Allow,
    }
}

/// Keep the coordinator's shell out of an agent's worktree (DEF-027 R-4, R-5): refuse a kanbanr or
/// git command that would run in one, and a top-level `cd` or `pushd` into one. A command that
/// leaves first, or only leaves, passes, so the way out is never blocked; a subshell passes.
fn coordinator_refusal(command: &str, base: &Path) -> Option<String> {
    use kanbanr_core::agentscope;
    let main_root = coderepo::worktree_facts(base)
        .map(|w| w.main_root)
        .or_else(|| {
            std::env::var("CLAUDE_PROJECT_DIR")
                .ok()
                .filter(|d| !d.is_empty())
                .map(PathBuf::from)
        })?;
    let home = project::home_dir();
    let resolve = |from: &Path, to: &str| -> Option<PathBuf> {
        if to.contains('$') || to.contains('`') || to == "-" {
            return None;
        }
        if to == "~" {
            return home.clone();
        }
        if let Some(rest) = to.strip_prefix("~/") {
            return home.as_ref().map(|h| h.join(rest));
        }
        Some(from.join(to))
    };
    let in_agent = |p: &Path| {
        agentscope::agent_context(p).is_some() || agentscope::is_agent_worktree_path(p, &main_root)
    };
    let mut dir = Some(base.to_path_buf());
    for (_, words) in simple_commands(command) {
        let Some(first) = words.first() else {
            continue;
        };
        if first == "cd" || first == "pushd" {
            let target = words.get(1).and_then(|to| resolve(dir.as_deref()?, to));
            if let Some(t) = &target
                && agentscope::is_agent_worktree_path(t, &main_root)
            {
                return Some(format!(
                    "do not make an agent's worktree your shell's folder ({}): use `git -C <path>`, \
                     `make -C <path>`, `npm --prefix <path>`, `cargo --manifest-path \
                     <path>/Cargo.toml`, or a subshell `(cd <path> && ...)`.",
                    t.display()
                ));
            }
            dir = target;
            continue;
        }
        let Some(here) = dir.as_deref() else {
            continue;
        };
        // `git -C <path>` runs in <path>, not here: it is how to look inside a worktree.
        let runs_here = match git_call(&words) {
            Some(call) => call.dirs.is_empty(),
            None => is_kanbanr(&words),
        };
        if runs_here && in_agent(here) {
            return Some(format!(
                "your shell is standing in the agent worktree {}. Run `cd <project folder>` first \
                 (that command is allowed) and look inside with `git -C <path> ...`.",
                here.display()
            ));
        }
    }
    None
}

/// The Claude Code side of the commit guardrail (FEAT-056): the same rules as the git hooks, but
/// answered *before* the command runs, with the reference to use. Feedback that arrives as a
/// failed command teaches avoidance; feedback that arrives with the fix teaches the rule.
///
/// It only ever denies a `git commit`. Anything it cannot parse, and any repo without a board,
/// passes silently — a guard that blocks what it does not understand would be turned off.
///
/// `client` is the board of the folder the session runs in, or `None` where there is none.
fn run_guard(cli: &Cli, client: Option<&Backend>) -> anyhow::Result<()> {
    let payload: Value = serde_json::from_str(&hook_stdin()).unwrap_or(Value::Null);
    // A heredoc's body is data handed to another program, not shell the guard should read
    // (FEAT-108): a script that merely documents `git commit … -n` was refused as a commit.
    let command = &without_heredoc_bodies(payload["tool_input"]["command"].as_str().unwrap_or(""));
    let deny = |reason: String| {
        println!(
            "{}",
            json!({"hookSpecificOutput": {
                "hookEventName": "PreToolUse",
                "permissionDecision": "deny",
                "permissionDecisionReason": reason,
            }})
        );
    };
    // In an agent's worktree, what no scope allows is refused before any of it runs (FEAT-214):
    // pushing, syncing, leaving the worktree, another board, the hooks and the scope file.
    let base = payload["cwd"]
        .as_str()
        .map(PathBuf::from)
        .or_else(|| std::env::current_dir().ok())
        .unwrap_or_default();
    let caller = kanbanr_core::agentscope::Caller::of_hook(&payload);
    let board = client.map(|c| c.store().data_dir().to_path_buf());
    if let GuardDecision::Deny(why) = bash_guard_decision(&payload, board.as_deref()) {
        deny(why);
        return Ok(());
    }
    // Inside a walkthrough run, a push goes only to the run's own remotes (FTR-037 R-10): the run
    // exports them, and anything else is refused before it runs.
    if let Ok(allowed) = std::env::var(walkthrough::guard::REMOTES_VAR)
        && !allowed.trim().is_empty()
    {
        let allowed: Vec<String> = allowed
            .split(';')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .collect();
        if let Some(why) = walkthrough::guard::push_refusal(command, &base, &allowed) {
            deny(why);
            return Ok(());
        }
    }
    // A verdict is the person's, taken on the monitor: Claude never records one (FTR-024).
    if client.is_some() {
        let project = project::resolve_project(cli.project.as_deref());
        let review_url = format!(
            "{}/p/{}/review",
            monitor_url(),
            urlencode_segment(project.as_deref().unwrap_or("<project>"))
        );
        let mode = client
            .zip(project.as_deref())
            .and_then(|(c, p)| kanbanr_core::decisions::load(c.store(), p).ok())
            .map(|d| d.mode());
        if let Some(why) = verdict_refusal(command, &review_url, caller, mode) {
            deny(why);
            return Ok(());
        }
    }
    if !is_git_commit(command) {
        return Ok(());
    }
    // Tokens of the commit invocation, not substrings of the whole line (FEAT-082, again). The
    // first fix scoped `inline_message` and left this check beside it still scanning `command`, so
    // a message *explaining* the shell idiom was read as passing the flag and the commit was
    // refused. One instance of a bug fixed, its twin two lines above left standing.
    if skips_hooks(command) {
        deny(
            "This skips the commit hooks, which is how a reference gets lost. If the commit \
             genuinely serves no board item, say so on the record instead: put `[no-ref] <why>` \
             in the message."
                .to_string(),
        );
        return Ok(());
    }
    // Judge the repository the commit actually lands in (FEAT-127). `cd ../other && git commit`
    // was refused by the rules of the session's repository — its branch, its board. A directory
    // the guard cannot work out is left to the git hooks in whatever repository it turns out to be.
    let Some(target) = commit_directory(command, &base, project::home_dir().as_deref()) else {
        return Ok(());
    };
    // The session's context only for the session's own repository (DEF-065 R-4): the hook can run
    // in the main checkout while the commit lands in a scratch repository under the temporary
    // folder, which is then judged by its own marker, and one with none is left alone.
    let repo = |dir: &Path| coderepo::repo_root_in(dir).map(|r| project::normalize(&r));
    let in_session = project::normalize(&target) == project::normalize(&base)
        && std::env::current_dir()
            .ok()
            .and_then(|here| repo(&here))
            .is_some_and(|here| repo(&target) == Some(here));
    let ctx = if in_session {
        match client {
            Some(client) => scm_context(cli, client),
            None => return Ok(()),
        }
    } else {
        scm_context_in(&target)
    };
    let Ok(ctx) = ctx else {
        return Ok(()); // not a kanbanr project: not this guard's business
    };
    // The scope this commit is made under comes first (FEAT-214 R-5).
    if project::normalize(&target) == project::normalize(&base)
        && let Some(client) = client
        && let Some(why) = scoped_commit_refusal(client, &target, inline_message(command), caller)
    {
        deny(why);
        return Ok(());
    }
    // The message is only visible when it is given inline; a commit that opens an editor is
    // checked by the commit-msg hook instead.
    let facts = coderepo::repo_facts(&ctx.root, inline_message(command));
    if let Some(why) = kanbanr_core::scm::commit_verdict(&facts, &ctx.project).refusal {
        deny(why);
    }
    Ok(())
}

/// Why the hook refuses an edit of a project's baseline or applied pack files (FTR-033).
const BASELINE_FILES_REFUSAL: &str = "refused: baseline.yaml and packs/*.yaml are the project's \
    engineering baseline and the packs it follows, written only by kanbanr: read them, never \
    change them. Propose a revision with `kanbanr baseline propose`; the person accepts it on the \
    Baseline page.";

const SYSTEM_BASELINE_FILE_REFUSAL: &str = "refused: system-baseline.yaml is the project's \
    system baseline, written only by kanbanr: read it, never change it. The person accepts it on \
    the Review page; prepare it with `kanbanr prepare system-baseline`.";

/// Does a shell word name a project's system baseline file (`…/system-baseline.yaml`)? By path
/// components, never a substring (L-46).
fn names_system_baseline_file(word: &str) -> bool {
    word.split(['/', '\\'])
        .rfind(|s| !s.is_empty() && *s != ".")
        .is_some_and(|last| last == kanbanr_core::systembaseline::BASELINE_FILE)
}

/// Does a shell word name a project's baseline file (`…/baseline.yaml`) or an applied pack
/// (`…/packs/<name>.yaml`)? By path components, never a substring (L-46).
fn names_baseline_file(word: &str) -> bool {
    let parts: Vec<&str> = word
        .split(['/', '\\'])
        .filter(|s| !s.is_empty() && *s != ".")
        .collect();
    match parts.as_slice() {
        [.., last] if *last == kanbanr_core::baseline::BASELINE_FILE => true,
        [.., dir, last] => {
            *dir == kanbanr_core::profile::APPLIED_DIR
                && last.ends_with(".yaml")
                && last.len() > ".yaml".len()
        }
        _ => false,
    }
}

/// Why an agent may not write a pass (FTR-035).
const PASS_REFUSAL: &str = "refused: a pass is the person's answer, written only by kanbanr's \
                            hook: read the folder, never change it.";

/// The verdict commands an agent may not run (FTR-024): approving, ratifying, signing off or
/// withdrawing either, accepting or rejecting a decision, and promoting or cutting a release. A
/// verdict is the person's own, recorded on the monitor. Returns the refusal, naming the page
/// where the person decides (`review_url`, or its Releases sibling for a release).
///
/// Reads the tokens of each kanbanr invocation, not substrings of the line. `--help` is never
/// refused, and anything it can't parse passes (ADR-0004).
fn verdict_refusal(
    command: &str,
    review_url: &str,
    caller: kanbanr_core::agentscope::Caller,
    mode: Option<kanbanr_core::decisions::Mode>,
) -> Option<String> {
    let commands = simple_commands(command);
    let refused = |why: &str| {
        Some(format!(
            "refused: {why} It waits at: {review_url}. If no monitor accepts writes, offer \
             `kanbanr review --ui`."
        ))
    };
    // The monitor's page token is what makes a click the person's: never Claude's to send
    // (FTR-028).
    if command.to_ascii_lowercase().contains("x-kanbanr-token") {
        return refused(
            "the monitor's buttons are the person's; its page token is not an agent's to use.",
        );
    }
    // The decision mode and the delegations are written by kanbanr only: reading the file is
    // fine, anything else is not (FTR-028).
    let reader = |words: &[String]| {
        let first = words.first().map(String::as_str).unwrap_or("");
        let first = first.rsplit('/').next().unwrap_or(first);
        match first {
            "cat" | "head" | "tail" | "less" | "grep" | "rg" => true,
            "git" => git_call(words)
                .and_then(|c| c.sub)
                .is_some_and(|s| matches!(s, "log" | "show" | "diff" | "blame")),
            _ => false,
        }
    };
    if commands.iter().any(|(env, words)| {
        (env.iter()
            .chain(words)
            .any(|w| w.contains(kanbanr_core::decisions::DECISIONS_FILE)))
            && !reader(words)
    }) {
        return refused(
            "decisions.yaml is the person's choice of where decisions are taken, written only by \
             kanbanr: read it, never change it.",
        );
    }
    // A pass is the person's answer, made by the hook alone: reading the folder is fine, anything
    // else is not (FTR-035).
    if commands.iter().any(|(env, words)| {
        env.iter()
            .chain(words)
            .any(|w| w.replace('\\', "/").contains("kanbanr/passes"))
            && !reader(words)
            && words.first().map(|f| f.rsplit('/').next().unwrap_or(f)) != Some("ls")
    }) {
        return Some(PASS_REFUSAL.to_string());
    }
    // The baseline and the packs a project follows likewise (FTR-033).
    if commands.iter().any(|(env, words)| {
        env.iter().chain(words).any(|w| names_baseline_file(w)) && !reader(words)
    }) {
        return refused(BASELINE_FILES_REFUSAL.trim_start_matches("refused: "));
    }
    // The system baseline's file likewise (FTR-006).
    if commands.iter().any(|(env, words)| {
        env.iter()
            .chain(words)
            .any(|w| names_system_baseline_file(w))
            && !reader(words)
    }) {
        return refused(SYSTEM_BASELINE_FILE_REFUSAL.trim_start_matches("refused: "));
    }
    // Who is calling is how core tells the person's terminal from Claude: a kanbanr command that
    // changes it is refused to the coordinator too (FTR-028).
    let runs_kanbanr = commands.iter().any(|(_, words)| {
        words
            .iter()
            .any(|w| w == "kanbanr" || w.ends_with("/kanbanr"))
    });
    if runs_kanbanr && names_the_caller(&commands) {
        return refused(
            "who is calling is Claude Code's to say: a verdict never runs with CLAUDECODE or \
             KANBANR_CALLER set, cleared or exported.",
        );
    }
    for (_, words) in commands {
        if !is_kanbanr(&words) || words.iter().any(|w| w == "--help" || w == "-h") {
            continue;
        }
        let mut path: Vec<&str> = Vec::new();
        let mut it = words[1..].iter().map(String::as_str);
        while let Some(w) = it.next() {
            match w {
                "--data-dir" | "--project" => {
                    it.next();
                }
                _ if w.starts_with('-') => {}
                _ => {
                    path.push(w);
                    // `catalog baseline accept` is three words (FTR-006); the others, two.
                    let words_in_path = if path[0] == "catalog" { 3 } else { 2 };
                    if path.len() == words_in_path
                        || !matches!(
                            path[0],
                            "adr" | "release" | "gate" | "decisions" | "baseline" | "catalog"
                        )
                    {
                        break;
                    }
                }
            }
        }
        let rest = &words[1..];
        if matches!(path.as_slice(), ["decisions", "heard" | "asked"]) {
            return Some((
                "refused: a pass is made by Claude Code's hook from the person's answer, never by an \
                 agent: ask with `kanbanr decisions question <approve|ratify|signoff> <CODE>` and \
                 let the hook answer."
            ).to_string());
        }
        if matches!(path.as_slice(), ["decisions", "mode" | "grant" | "review"]) {
            return refused(
                "the decision mode, granting a delegation and reviewing a delegated decision are \
                 the person's own, on the Review page.",
            );
        }
        let Some(verdict) = kanbanr_core::origin::verdict_of_command(&path, rest) else {
            continue;
        };
        // Under a delegation or a pass, core decides; only the coordinator acts under one
        // (FTR-028, FTR-035).
        let passed = rest
            .iter()
            .any(|w| w == "--pass" || w.starts_with("--pass="));
        if (passed
            || rest
                .iter()
                .any(|w| w == "--under" || w.starts_with("--under=")))
            && matches!(
                verdict,
                kanbanr_core::origin::Verdict::Approve
                    | kanbanr_core::origin::Verdict::Ratify
                    | kanbanr_core::origin::Verdict::Signoff
            )
        {
            if caller == kanbanr_core::agentscope::Caller::Agent {
                return refused(if passed {
                    "only the coordinator records the person's answer, never a sub-agent: report \
                     it to the coordinator."
                } else {
                    "only the coordinator acts under a delegation, never a sub-agent: report it \
                     to the coordinator."
                });
            }
            continue;
        }
        let Some(why) = kanbanr_core::origin::verdict_refusal(
            verdict,
            kanbanr_core::origin::Taker::Claude,
            &kanbanr_core::origin::DecisionContext::monitor_mode(),
        ) else {
            continue;
        };
        // In conversation mode an item verdict is asked in the conversation, not on the page.
        let item_verb = match verdict {
            kanbanr_core::origin::Verdict::Approve => Some("approve <CODE>"),
            kanbanr_core::origin::Verdict::Ratify => Some("ratify <CODE>"),
            kanbanr_core::origin::Verdict::Signoff => Some("signoff <CODE> <NAME>"),
            _ => None,
        };
        if mode == Some(kanbanr_core::decisions::Mode::Conversation)
            && let Some(verb) = item_verb
        {
            return Some(format!(
                "refused: {why} This project takes decisions in the conversation: ask with \
                 `kanbanr decisions question {verb}`, then record the answer with `--pass`."
            ));
        }
        let page = if verdict.on_releases_page() {
            match review_url.strip_suffix("/review") {
                Some(base) => format!("{base}/releases"),
                None => review_url.to_string(),
            }
        } else if verdict == kanbanr_core::origin::Verdict::AcceptBaseline {
            // A baseline revision waits on the Baseline page (FTR-033).
            match review_url.strip_suffix("/review") {
                Some(base) => format!("{base}/baseline"),
                None => review_url.to_string(),
            }
        } else if verdict == kanbanr_core::origin::Verdict::AcceptSystemBaseline {
            // The system baseline waits as its own group on the Review page (FTR-006).
            format!("{review_url}?group=system-baseline")
        } else if verdict == kanbanr_core::origin::Verdict::PlanningDecision {
            // A planning decision is made on the Plan page (FTR-049).
            match review_url.strip_suffix("/review") {
                Some(base) => format!("{base}/plan"),
                None => review_url.to_string(),
            }
        } else {
            review_url.to_string()
        };
        return Some(format!(
            "refused: {why} It waits at: {page}. If no monitor accepts writes, offer \
             `kanbanr review --ui`."
        ));
    }
    None
}

/// The command line with every heredoc body removed, keeping the lines that introduce them.
///
/// `<<WORD`, `<<'WORD'`, `<<"WORD"` and `<<-WORD` open a body that runs until a line holding only
/// `WORD` (leading tabs allowed for `<<-`); several on one line are read in order. `<<<` is a
/// here-string, not a heredoc, and a `<<` inside quotes is text. The body is what the shell feeds a
/// program's stdin — a Python script, a JSON bundle, a document — so words in it are never a command
/// the guard should judge (FEAT-108). An unterminated body runs to the end, as it would in sh.
fn without_heredoc_bodies(command: &str) -> String {
    let mut out = String::new();
    let mut pending: std::collections::VecDeque<(String, bool)> = Default::default();
    for line in command.split_inclusive('\n') {
        if let Some((word, strip_tabs)) = pending.front() {
            let bare = line.trim_end_matches(['\n', '\r']);
            let bare = if *strip_tabs {
                bare.trim_start_matches('\t')
            } else {
                bare
            };
            if bare == word {
                pending.pop_front();
            }
            continue;
        }
        pending.extend(heredoc_delimiters(line));
        out.push_str(line);
    }
    out
}

/// The heredocs a single line opens, in order: `(delimiter, strips leading tabs)`.
fn heredoc_delimiters(line: &str) -> Vec<(String, bool)> {
    let chars: Vec<char> = line.chars().collect();
    let mut found = Vec::new();
    let mut quote: Option<char> = None;
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if let Some(q) = quote {
            if c == q && (i == 0 || chars[i - 1] != '\\') {
                quote = None;
            }
            i += 1;
            continue;
        }
        if c == '"' || c == '\'' {
            quote = Some(c);
            i += 1;
            continue;
        }
        if c == '<' && chars.get(i + 1) == Some(&'<') && chars.get(i + 2) != Some(&'<') {
            let mut j = i + 2;
            let strip_tabs = chars.get(j) == Some(&'-');
            if strip_tabs {
                j += 1;
            }
            while chars.get(j).is_some_and(|c| *c == ' ' || *c == '\t') {
                j += 1;
            }
            let mut word = String::new();
            let quoted = chars.get(j).copied().filter(|c| *c == '\'' || *c == '"');
            if let Some(q) = quoted {
                j += 1;
                while let Some(&c) = chars.get(j) {
                    j += 1;
                    if c == q {
                        break;
                    }
                    word.push(c);
                }
            } else {
                while let Some(&c) = chars.get(j) {
                    if c.is_whitespace() || ";&|<>()".contains(c) {
                        break;
                    }
                    word.push(c);
                    j += 1;
                }
            }
            if !word.is_empty() {
                found.push((word, strip_tabs));
            }
            i = j;
            continue;
        }
        if c == '<' && chars.get(i + 1) == Some(&'<') {
            i += 3; // `<<<`: a here-string, whose word stays on this line
            continue;
        }
        i += 1;
    }
    found
}

/// `part` from its first word past the leading wrappers [`kanbanr_core::shellwrap::command_start`]
/// sets aside (FTR-059 R-3): `rtk git commit -m x` reads as `git commit -m x`. Words are taken as
/// whitespace-separated, as [`commit_invocation`] reads them.
fn past_wrappers(part: &str) -> &str {
    let words: Vec<&str> = part.split_whitespace().collect();
    let (start, _) = kanbanr_core::shellwrap::command_start(&words);
    let mut rest = part;
    for word in &words[..start] {
        let at = rest.find(word).map_or(rest.len(), |i| i + word.len());
        rest = &rest[at..];
    }
    rest
}

/// Is this shell command a `git commit`? Deliberately narrow: `git -C x commit`, `git commit`, and
/// the same after a `&&`. Anything cleverer risks guessing wrong about someone's shell.
fn is_git_commit(command: &str) -> bool {
    commit_invocation(command).is_some()
}

/// The `&&`-separated part of a command line that invokes `git commit`, if any.
///
/// Split out from `is_git_commit` so the message can be read from **that part alone** (FEAT-082).
/// Scanning the whole command line for `-m` matched those two characters wherever they occurred —
/// in prose, in another flag, in a heredoc the guard was never given — and refused commits whose
/// message was perfectly correct.
///
/// The part is returned from its first word past any wrapper (`rtk`, `sudo`, `env A=1`, …,
/// FTR-059), so every reader of it ([`skips_hooks`], [`inline_message`]) judges the bare command.
fn commit_invocation(command: &str) -> Option<&str> {
    command.split("&&").map(past_wrappers).find(|part| {
        let mut words = part.split_whitespace();
        if words.next().is_none_or(|w| !w.ends_with("git")) {
            return false;
        }
        // Skip git's own options (`-C <dir>`, `-c k=v`) to reach the subcommand.
        let mut skip_next = false;
        for word in words {
            if skip_next {
                skip_next = false;
                continue;
            }
            if word == "-C" || word == "-c" {
                skip_next = true;
                continue;
            }
            if word.starts_with('-') {
                continue;
            }
            return word == "commit";
        }
        false
    })
}

/// The directory the `git commit` in this command line runs in (FEAT-127): `base`, moved by each
/// `cd <dir>` before the commit and by the commit's own `git -C <dir>` options, in order.
///
/// `None` when a step cannot be worked out without running the shell — a variable, a command
/// substitution, `cd -` — so the guard says nothing rather than judge the wrong repository.
fn commit_directory(command: &str, base: &Path, home: Option<&Path>) -> Option<PathBuf> {
    let resolve = |from: &Path, to: &str| -> Option<PathBuf> {
        if to == "-" || to.contains('$') || to.contains('`') {
            return None;
        }
        if to == "~" {
            return home.map(Path::to_path_buf);
        }
        if let Some(rest) = to.strip_prefix("~/") {
            return home.map(|h| h.join(rest));
        }
        Some(from.join(to))
    };
    let mut dir = base.to_path_buf();
    for part in command.split("&&") {
        let words = shell_words(part);
        let (start, _) = kanbanr_core::shellwrap::command_start(&words);
        let mut words = words[start..].iter().map(String::as_str);
        match words.next() {
            Some("cd") => {
                dir = match words.next() {
                    Some(to) => resolve(&dir, to)?,
                    None => home?.to_path_buf(),
                };
            }
            Some(git) if git.ends_with("git") => {
                let mut at = dir.clone();
                while let Some(word) = words.next() {
                    match word {
                        "-C" => at = resolve(&at, words.next()?)?,
                        "-c" => {
                            words.next();
                        }
                        "commit" => return Some(at),
                        w if w.starts_with('-') => {}
                        _ => break,
                    }
                }
            }
            _ => {}
        }
    }
    Some(dir)
}

/// Does this command line ask git to skip the commit hooks?
///
/// Named rather than inline so the test exercises **this** and not a copy of it: the first version
/// of that test carried its own reimplementation, passed against the production code being wrong,
/// and proved nothing (ADR-0008, and L-24 for the second time).
fn skips_hooks(command: &str) -> bool {
    commit_invocation(command).is_some_and(|part| {
        unquoted_tokens(part)
            .iter()
            .any(|t| t == "--no-verify" || t == "-n")
    })
}

/// The tokens of a command line that sit **outside** any quoted span.
///
/// Whitespace-splitting alone is not enough (FEAT-082): a commit whose MESSAGE explains a shell
/// idiom puts that idiom's text in the token stream, so a message about `[ -n "$x" ]` looked
/// exactly like passing the flag. Flags live outside quotes; message text lives inside them. This
/// is a heuristic, not a shell parser — and it only ever decides whether to *inspect* a command,
/// which is the direction where being wrong is cheap.
fn unquoted_tokens(part: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut quote: Option<char> = None;
    let mut prev = '\0';
    for c in part.chars() {
        match quote {
            Some(q) => {
                if c == q && prev != '\\' {
                    quote = None;
                }
            }
            None => {
                if c == '"' || c == '\'' {
                    quote = Some(c);
                    // A quoted value ends the token it was attached to (`-m"x"`, `--message=…`).
                    if !current.is_empty() {
                        tokens.push(std::mem::take(&mut current));
                    }
                } else if c.is_whitespace() {
                    if !current.is_empty() {
                        tokens.push(std::mem::take(&mut current));
                    }
                } else {
                    current.push(c);
                }
            }
        }
        prev = c;
    }
    if !current.is_empty() {
        tokens.push(current);
    }
    tokens
}

/// The message of a `git commit -m "…"`, when it is written inline.
///
/// The flag is matched as a **shell token** of the commit invocation, never as a substring
/// (FEAT-082): `-m`, `--message`, and the attached forms `-m"…"` / `--message=…`. A commit that
/// supplies its message by file or editor has no inline message, so this returns `None` and the
/// guard defers to the `commit-msg` hook, which reads the real thing.
fn inline_message(command: &str) -> Option<String> {
    let part = commit_invocation(command)?;
    // Byte offset just past the flag, wherever the value begins (detached or attached).
    let mut at = None;
    let mut cursor = 0usize;
    for token in part.split_whitespace() {
        let start = part[cursor..].find(token).map(|i| cursor + i)?;
        cursor = start + token.len();
        if token == "-m" || token == "--message" {
            at = Some(cursor); // detached: the value is the next token
            break;
        }
        if let Some(rest) = token.strip_prefix("--message=") {
            at = Some(cursor - rest.len());
            break;
        }
        // `-mMESSAGE` — but not `--mixed` or any other long flag that merely starts with `-m`.
        if token.len() > 2 && token.starts_with("-m") && !token.starts_with("--") {
            at = Some(start + 2);
            break;
        }
    }
    let rest = part[at?..].trim_start_matches(['=', ' ']);
    let quote = rest.chars().next()?;
    if quote != '"' && quote != '\'' {
        return Some(rest.split_whitespace().next()?.to_string());
    }
    closing_quoted(&rest[1..], quote).map(|m| m.replace("\\n", "\n"))
}

/// The text of a shell-quoted value up to its closing quote, or `None` when it never closes.
///
/// Inside double quotes the shell treats `\"` and `\\` as escapes, so an escaped quote is part of the
/// text, not its end (FEAT-098). Stopping at the first quote character cut a message short at
/// `\"Not started\"` and dropped the `Refs:` trailer after it, refusing a correct commit. Single
/// quotes have no escapes in sh, so for them the next `'` is the end.
///
/// `None` is the safe answer: with no message the guard defers to the `commit-msg` hook, which reads
/// the real one. It never decides on a message it could only read part of.
fn closing_quoted(body: &str, quote: char) -> Option<String> {
    if quote == '\'' {
        return body.find('\'').map(|end| body[..end].to_string());
    }
    let mut out = String::new();
    let mut chars = body.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => match chars.next() {
                Some(next @ ('"' | '\\')) => out.push(next),
                Some(other) => {
                    out.push('\\');
                    out.push(other);
                }
                None => return None,
            },
            '"' => return Some(out),
            other => out.push(other),
        }
    }
    None
}

/// The commit-msg hook. Every exit here is a decision about whether a commit happens, so each
/// refusal says what to write instead — a guardrail that only says "no" gets bypassed.
fn run_check_msg(cli: &Cli, client: &Backend, file: &Path) -> anyhow::Result<()> {
    let message = std::fs::read_to_string(file)
        .map_err(|e| anyhow::anyhow!("could not read the commit message ({e})"))?;
    // Comment lines are git's own; they are not part of the message.
    let message: String = message
        .lines()
        .filter(|l| !l.trim_start().starts_with('#'))
        .collect::<Vec<_>>()
        .join("\n");

    // The scope this commit is made under comes first (FEAT-214 R-5), and its commits carry its
    // trailer (R-7).
    if let Ok(cwd) = std::env::current_dir() {
        if let Some(why) =
            scoped_commit_refusal(client, &cwd, Some(message.clone()), process_caller())
        {
            anyhow::bail!("{why}");
        }
        if let kanbanr_core::agentscope::ProcessScope::Scoped(s) = process_scope(client, &cwd) {
            let with = kanbanr_core::agentscope::with_trailer(&message, &s);
            if with != message {
                kanbanr_core::atomic::write(file, &with)
                    .map_err(|e| anyhow::anyhow!("could not add the Agent-Scope trailer ({e})"))?;
            }
        }
    }

    // Not a kanbanr project (or no board reachable): say nothing, block nothing.
    let Ok(ctx) = scm_context(cli, client) else {
        return Ok(());
    };
    let facts = coderepo::repo_facts(&ctx.root, Some(message));
    // What `Docs:` and `ADR:` trailers resolve against (FEAT-057), fetched only if one names them.
    let p = require_project_quiet();
    let tree = std::cell::OnceCell::new();
    let doc_on_board = |path: &str| {
        tree.get_or_init(|| {
            client
                .get(&format!(
                    "/projects/{}/docs",
                    p.as_deref().unwrap_or_default()
                ))
                .unwrap_or_default()
        })
        .contains(path)
    };
    let adrs = || -> Vec<kanbanr_core::adr::Adr> {
        client
            .get(&format!(
                "/projects/{}/adrs",
                p.as_deref().unwrap_or_default()
            ))
            .ok()
            .and_then(|r| serde_json::from_str(&r).ok())
            .unwrap_or_default()
    };
    let board = kanbanr_core::scm::BoardRefs {
        doc_on_board: &doc_on_board,
        adrs: &adrs,
    };
    let verdict =
        kanbanr_core::scm::message_verdict(&facts, &ctx.project, p.as_ref().map(|_| &board));
    for note in &verdict.notes {
        eprintln!("kanbanr: {note}");
    }
    if let Some(why) = verdict.refusal {
        anyhow::bail!("{why}");
    }
    Ok(())
}

/// The active project, or `None` — used where a missing project means "not our business" rather
/// than an error the user should see.
fn require_project_quiet() -> Option<String> {
    kanbanr_core::project::resolve_project(None)
}

/// The pre-commit hook: work belongs on a branch that names the item it serves.
fn run_check_branch(cli: &Cli, client: &Backend) -> anyhow::Result<()> {
    // The scope this commit is made under comes first (FEAT-214 R-5).
    if let Ok(cwd) = std::env::current_dir()
        && let Some(why) = scoped_commit_refusal(client, &cwd, None, process_caller())
    {
        anyhow::bail!("{why}");
    }
    let Ok(ctx) = scm_context(cli, client) else {
        return Ok(());
    };
    let facts = coderepo::repo_facts_staged(&ctx.root, None);
    if let Some(why) = kanbanr_core::scm::branch_verdict(&facts, &ctx.project).refusal {
        anyhow::bail!("{why}");
    }
    Ok(())
}

fn run_start(
    cli: &Cli,
    client: &Backend,
    code: &str,
    to: Option<&str>,
    no_branch: bool,
    unapproved: Option<&str>,
) -> anyhow::Result<()> {
    let p = require_project(cli)?;
    let project = get_project(client, &p)?;
    // Branch only where there is a repository to branch in. A project need not be code; there the
    // item simply moves, and says so, rather than refusing to start at all.
    let root = if no_branch { None } else { scm::repo_root() };
    let facts = root.as_deref().map(|r| coderepo::repo_facts(r, None));
    let plan = kanbanr_core::flow::plan_start(&project, code, to, facts.as_ref())?;
    let status = plan.status;
    // Ask the gate before any git call: a refused start must leave the checkout where it was
    // (DEF-007). The dry run changes nothing, and its refusal is the one the move would give.
    if !plan.already {
        let mut body = json!({ "to": status, "dry_run": true });
        if let Some(reason) = unapproved {
            body["unapproved"] = json!(reason);
        }
        client.write_in(
            Method::Post,
            &format!("/projects/{p}/features/{code}/move"),
            Some(body),
            code_repo().as_deref(),
        )?;
    }
    if !no_branch && root.is_none() {
        println!("not a git repository: moving {code} without a branch");
    }
    if let (Some(root), Some(facts), Some(branch)) = (root, facts, plan.branch) {
        if facts.branch.as_deref() == Some(branch.as_str()) {
            println!("already on {branch}");
        } else if coderepo::git(&root, &["rev-parse", "--verify", "--quiet", &branch]).is_ok() {
            coderepo::git(&root, &["checkout", "-q", &branch])?;
            println!("switched to {branch}");
        } else {
            // Branch from the line the git model says (FEAT-189), else the default branch — never
            // from wherever you happen to be standing.
            let base = if project.config.cadence.git_model {
                let resp = client.get_in(
                    &format!("/projects/{p}/git/model?item={}", urlencode(code)),
                    Some(&root),
                )?;
                let v: Value = serde_json::from_str(&resp)?;
                let start = &v["start"];
                let base = start["base"].as_str().unwrap_or_default().to_string();
                if start["create_from_main"].as_bool().unwrap_or(false) {
                    let main = v["model"]["main"].as_str().unwrap_or_default();
                    coderepo::git(&root, &["branch", &base, main])?;
                    println!("created {base} from {main}");
                }
                if let Some(note) = start["note"].as_str() {
                    println!("note: {note}");
                }
                base
            } else {
                facts.default_branch
            };
            coderepo::git(&root, &["checkout", "-q", "-b", &branch, &base])
                .or_else(|_| coderepo::git(&root, &["checkout", "-q", "-b", &branch]))?;
            println!("created {branch} from {base}");
        }
    }

    if plan.already {
        println!("{code} is already {status}");
        return Ok(());
    }
    let mut body = json!({ "to": status });
    if let Some(reason) = unapproved {
        body["unapproved"] = json!(reason);
    }
    // Who moved it, for a release this move sends back (DEF-031).
    if let Ok(by) = verdict_author(cli, None) {
        body["by"] = json!(by);
    }
    let resp = client.write_in(
        Method::Post,
        &format!("/projects/{p}/features/{code}/move"),
        Some(body),
        code_repo().as_deref(),
    )?;
    print_write(cli, &resp, format!("{code} -> {status}"));
    print_merge(cli, &resp);
    print_gate_warnings(cli, &resp);
    Ok(())
}

/// The code repository this command runs in, if any: what the routes that merge, branch or tag
/// act on (FEAT-183, FEAT-189, FEAT-190).
fn code_repo() -> Option<PathBuf> {
    std::env::current_dir()
        .ok()
        .and_then(|cwd| coderepo::repo_root_in(&cwd))
}

/// What integrating an item merged, and whether its fix needs forwarding (FEAT-190).
fn print_merge(cli: &Cli, resp: &str) {
    if cli.json {
        return;
    }
    let Ok(v) = serde_json::from_str::<Value>(resp) else {
        return;
    };
    let m = &v["merged"];
    if let (Some(branch), Some(into)) = (m["branch"].as_str(), m["into"].as_str()) {
        if m["already"].as_bool().unwrap_or(false) {
            println!("{into} already has {branch}: nothing to merge");
        } else {
            let sha = m["sha"].as_str().unwrap_or_default();
            println!(
                "merged {branch} into {into} ({})",
                &sha[..sha.len().min(12)]
            );
        }
    }
    if let Some(note) = v["note"].as_str() {
        println!("note: {note}");
    }
    let sent = &v["release_sent_back"];
    if let (Some(version), Some(from), Some(to), Some(item)) = (
        sent["version"].as_str(),
        sent["from"].as_str(),
        sent["to"].as_str(),
        sent["item"].as_str(),
    ) {
        let steps: Vec<&str> = sent["steps"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect();
        println!(
            "{version} was at {from}; {item} is merged into it, so it is back at {to}. From here: {}",
            steps.join(", then ")
        );
    }
    if let Some(path) = v["notes_redrafted"].as_str() {
        let branch = m["into"].as_str().unwrap_or("the release branch");
        println!("draft notes on {branch} drafted again ({path})");
    }
    if let Some(next) = v["forward_next"].as_str() {
        println!("{next}");
    } else if let Some(version) = v["forward_needed"].as_str() {
        println!("release/{version} has a fix the line lacks: kanbanr git forward {version}");
    }
    print_drift(&v["drift"]);
}

/// The docs and items that name what a merged item changed (FTR-013), on stderr: they are to be
/// read, not acted on.
fn print_drift(flags: &Value) {
    let flags: Vec<kanbanr_core::docdrift::Flag> =
        serde_json::from_value(flags.clone()).unwrap_or_default();
    if flags.is_empty() {
        return;
    }
    eprintln!("These name something this change touched and have not changed since:");
    for flag in &flags {
        eprintln!("  {}", flag.heading());
        for line in flag.lines() {
            eprintln!("    {line}");
        }
    }
    eprintln!("Read these; `kanbanr drift` lists them again.");
}

/// Carried items brought up to date with a sprint's branch (FEAT-190).
fn print_catch_up(v: &Value) {
    for c in v["catch_up"].as_array().into_iter().flatten() {
        let code = c["code"].as_str().unwrap_or_default();
        let branch = c["branch"].as_str().unwrap_or_default();
        let detail = &c["outcome"]["detail"];
        match c["outcome"]["outcome"].as_str().unwrap_or_default() {
            "merged" => println!("caught up {branch} ({code})"),
            "up_to_date" => println!("{branch} ({code}) is up to date"),
            "conflicts" => {
                let paths: Vec<&str> = detail
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|p| p.as_str())
                    .collect();
                println!(
                    "{branch} ({code}) conflicts in {}: resolve by hand with `git checkout                      {branch} && git merge <the sprint branch>`",
                    paths.join(", ")
                );
            }
            _ => println!(
                "{branch} ({code}) not caught up: {}",
                detail.as_str().unwrap_or_default()
            ),
        }
    }
}

/// What a gate let through but reported (FEAT-113): its `warns`, a `warn` gate's gaps, or what an
/// override passed over. Said on stderr so a script reading the move's output is unaffected.
/// The diagram lint's findings on a write (FEAT-200), one per line on stderr: at the top level of
/// the response, and on each of a batch's results. Silent with `--json`, which carries them.
fn print_diagram_warnings(cli: &Cli, resp: &str) {
    if cli.json {
        return;
    }
    let Ok(v) = serde_json::from_str::<Value>(resp) else {
        return;
    };
    let results = v["results"].as_array().into_iter().flatten();
    for holder in std::iter::once(&v).chain(results) {
        let Some(found) = holder.get("diagram_warnings") else {
            continue;
        };
        let found: Vec<kanbanr_core::diagrams::DiagramFinding> =
            serde_json::from_value(found.clone()).unwrap_or_default();
        for f in found {
            eprintln!("  diagram: {}", f.describe());
        }
    }
}

/// A doc write's bad `katalogr-query` blocks (FTR-016), one per line on stderr after the diagram
/// warnings, at the top of the response and on each result of a batch. Silent with `--json`.
fn print_query_block_warnings(cli: &Cli, resp: &str) {
    if cli.json {
        return;
    }
    let Ok(v) = serde_json::from_str::<Value>(resp) else {
        return;
    };
    let results = v["results"].as_array().into_iter().flatten();
    for holder in std::iter::once(&v).chain(results) {
        for p in holder["query_block_warnings"]
            .as_array()
            .into_iter()
            .flatten()
        {
            eprintln!(
                "  query block: {}, line {}: {}",
                p["file"].as_str().unwrap_or_default(),
                p["line"],
                p["reason"].as_str().unwrap_or_default()
            );
        }
    }
}

fn print_gate_warnings(cli: &Cli, resp: &str) {
    if cli.json {
        return; // the warnings are in the JSON already
    }
    let Ok(v) = serde_json::from_str::<Value>(resp) else {
        return;
    };
    for warning in v["gate_warnings"].as_array().into_iter().flatten() {
        if let Some(w) = warning.as_str() {
            eprintln!("  gate: {w}");
        }
    }
}

fn run_finish(cli: &Cli, client: &Backend, code: Option<&str>) -> anyhow::Result<()> {
    let p = require_project(cli)?;
    let project = get_project(client, &p)?;
    let branch = scm::repo_root().and_then(|r| coderepo::current_branch(&r));
    let kanbanr_core::flow::FinishPlan { code, terminal } =
        kanbanr_core::flow::plan_finish(&project, code, branch.as_deref())?;

    let resp = client.write_in(
        Method::Post,
        &format!("/projects/{p}/features/{code}/move"),
        Some(json!({ "to": terminal })),
        code_repo().as_deref(),
    )?;
    let merged = serde_json::from_str::<Value>(&resp).is_ok_and(|v| v.get("merged").is_some());
    let done = if merged {
        format!("{code} -> {terminal}")
    } else {
        format!("{code} -> {terminal}. Merge when you are ready; the branch is not the archive.")
    };
    print_write(cli, &resp, done);
    print_merge(cli, &resp);
    Ok(())
}

fn run_commit(
    cli: &Cli,
    client: &Backend,
    message: &str,
    all: bool,
    refs: &[String],
) -> anyhow::Result<()> {
    let ctx = scm_context(cli, client)?;
    let item = branch_item(&ctx);
    // A `--ref` that starts with a code this board knows stands on its own (a cross-cutting
    // change may serve several items); anything else is read as part of the branch's item.
    let known = |value: &str| {
        value
            .split('/')
            .next()
            .is_some_and(|code| ctx.project.features.iter().any(|f| f.code == code))
    };
    let tokens: Vec<String> = if refs.is_empty() {
        item.iter().map(|c| format!("kanbanr:{c}")).collect()
    } else {
        refs.iter()
            .map(|r| match (&item, known(r)) {
                (_, true) => format!("kanbanr:{r}"),
                (Some(code), false) => format!("kanbanr:{code}/{r}"),
                (None, false) => format!("kanbanr:{r}"),
            })
            .collect()
    };
    if tokens.is_empty() {
        anyhow::bail!(
            "this branch names no item, so there is nothing to reference. \
             `kanbanr start <CODE>` first, or pass --ref."
        );
    }
    let parsed = kanbanr_core::scm::parse_refs(&tokens.join(" "));
    let problems = kanbanr_core::scm::validate_refs(&ctx.project, &parsed);
    if !problems.is_empty() {
        anyhow::bail!("{}", problems.join("\n"));
    }
    let mut message = format!("{}\n\nRefs: {}\n", message.trim_end(), tokens.join(", "));
    // Made under an agent scope, it says so (FEAT-214 R-7).
    if let kanbanr_core::agentscope::ProcessScope::Scoped(s) = process_scope(client, &ctx.root) {
        message = kanbanr_core::agentscope::with_trailer(&message, &s);
    }

    let mut args: Vec<&str> = vec!["commit"];
    if all {
        args.push("-a");
    }
    args.push("-m");
    args.push(&message);
    let out = std::process::Command::new("git")
        .args(&args)
        .current_dir(&ctx.root)
        .status()
        .map_err(|e| anyhow::anyhow!("could not run git: {e}"))?;
    if !out.success() {
        anyhow::bail!("git commit failed");
    }
    Ok(())
}

/// `kanbanr tests` (FEAT-053, MNT-001): the board's evidence reconciled with the code — results
/// whose test is gone (with the revision they were last green at and a likely rename), greens at
/// a revision that never held their test, tests never run or failing, open manual checks per item
/// and per release, and finished items with no definition. The core route answers; this prints
/// it. `--write` returns the vanished results to `planned` rather than deleting them — the
/// requirement still needs a test, it just no longer has one.
fn run_tests(cli: &Cli, client: &Backend, write: bool) -> anyhow::Result<()> {
    let p = require_project(cli)?;
    // The repository this runs in; outside one, the project folder, which the route walks
    // instead and says it checked no revision.
    let repo = code_repo().unwrap_or_else(|| {
        let cwd = std::env::current_dir().unwrap_or_default();
        project::project_root(&cwd, project::home_dir().as_deref())
    });
    let body = client.get_in(&format!("/projects/{p}/tests/reconcile"), Some(&repo))?;
    let plan: kanbanr_core::evidence::Reconciliation = serde_json::from_str(&body)?;

    if cli.json {
        println!("{}", pretty(&body));
    } else {
        print!("{}", plan.render());
    }

    if write && let Some(batch) = plan.batch() {
        let n = plan.ops.len();
        client.write(Method::Post, &format!("/projects/{p}/batch"), Some(batch))?;
        if !cli.json {
            println!("returned {n} result(s) to planned");
        }
    }
    Ok(())
}

/// `kanbanr charter …` (FEAT-046). The charter is the root of a project's reasoning: goals get
/// ids here, and work items link them.
fn run_charter(cli: &Cli, client: &Backend, cmd: &CharterCmd) -> anyhow::Result<()> {
    let p = require_project(cli)?;
    let path = format!("/projects/{p}/charter");
    match cmd {
        CharterCmd::Show => {
            let resp = client.get(&path)?;
            if cli.json {
                println!("{}", pretty(&resp));
            } else {
                let charter: kanbanr_core::Charter = serde_json::from_str(&resp)?;
                print!("{}", kanbanr_core::export::charter_to_markdown(&charter));
            }
        }
        CharterCmd::Set { file } => {
            let raw = match file {
                Some(path) => std::fs::read_to_string(path)?,
                None => {
                    use std::io::Read;
                    let mut s = String::new();
                    std::io::stdin().read_to_string(&mut s)?;
                    s
                }
            };
            // YAML is a superset of JSON, so one parser accepts either form.
            let charter: kanbanr_core::Charter = kanbanr_core::config::from_yaml(&raw)
                .map_err(|e| anyhow::anyhow!("invalid charter (YAML or JSON expected): {e}"))?;
            let resp = client.write(Method::Put, &path, Some(serde_json::to_value(charter)?))?;
            let saved: kanbanr_core::Charter = serde_json::from_str(&resp)?;
            if cli.json {
                println!("{}", pretty(&resp));
            } else if saved.is_empty() {
                println!("charter cleared for '{p}'");
            } else {
                println!(
                    "charter saved for '{p}': {} goal(s){}",
                    saved.goals.len(),
                    saved
                        .goals
                        .iter()
                        .map(|g| format!(" {}", g.id))
                        .collect::<String>()
                );
            }
        }
    }
    Ok(())
}

/// `kanbanr facts …` (FTR-005): the project's facts record. Parsing and printing only; core
/// validates and writes.
fn run_facts(cli: &Cli, client: &Backend, cmd: Option<&FactsCmd>) -> anyhow::Result<()> {
    let p = require_project(cli)?;
    let path = format!("/projects/{p}/facts");
    match cmd.unwrap_or(&FactsCmd::Show) {
        FactsCmd::Show => {
            let resp = client.get(&path)?;
            if cli.json {
                println!("{}", pretty(&resp));
                return Ok(());
            }
            let v: Value = serde_json::from_str(&resp)?;
            if v.as_object().is_none_or(|o| o.is_empty()) {
                println!(
                    "no project facts — `kanbanr facts set --languages … --runtimes … \
                     --production … --parts … --data …`"
                );
                return Ok(());
            }
            print_facts(&v);
        }
        FactsCmd::Set {
            languages,
            runtimes,
            production,
            parts,
            data,
            from_file,
        } => {
            let body = match from_file {
                Some(file) => {
                    let raw = std::fs::read_to_string(file)?;
                    // YAML is a superset of JSON, so one parser accepts either form.
                    let facts: kanbanr_core::facts::Facts = kanbanr_core::config::from_yaml(&raw)
                        .map_err(|e| {
                        anyhow::anyhow!("invalid facts record (YAML or JSON expected): {e}")
                    })?;
                    serde_json::to_value(facts)?
                }
                None => {
                    let list = |s: &Option<String>| -> Vec<String> {
                        s.as_deref()
                            .unwrap_or("")
                            .split(',')
                            .map(str::trim)
                            .filter(|x| !x.is_empty())
                            .map(String::from)
                            .collect()
                    };
                    json!({
                        "languages": list(languages),
                        "runtimes": list(runtimes),
                        "production": list(production),
                        "parts": list(parts),
                        "data": list(data),
                    })
                }
            };
            let resp = client.write(Method::Put, &path, Some(body))?;
            if cli.json {
                println!("{}", pretty(&resp));
            } else {
                println!("facts saved for '{p}'");
                print_facts(&serde_json::from_str(&resp)?);
            }
        }
        FactsCmd::Vocabulary => {
            if cli.json {
                let v: Vec<Value> = kanbanr_core::facts::VOCABULARY
                    .iter()
                    .map(|q| json!({ "key": q.key, "values": q.values, "means": q.means }))
                    .collect();
                println!("{}", serde_json::to_string_pretty(&v)?);
                return Ok(());
            }
            for q in &kanbanr_core::facts::VOCABULARY {
                println!("{:<11} {}", q.key, q.means);
                println!("            {}, or other:<text>", q.values.join(", "));
            }
        }
    }
    Ok(())
}

/// `kanbanr catalog baseline [init|accept]` (FTR-006): the system baseline. Parsing and printing
/// only; core pins the sources, judges what changed and records the acceptance.
fn run_system_baseline(
    cli: &Cli,
    client: &Backend,
    p: &str,
    cmd: Option<&SystemBaselineCmd>,
) -> anyhow::Result<()> {
    let base = format!("/projects/{p}/catalog/baseline");
    let repo = code_repo();
    let resp = match cmd.unwrap_or(&SystemBaselineCmd::Show) {
        SystemBaselineCmd::Show => client.get_in(&base, repo.as_deref())?,
        SystemBaselineCmd::Init => client.write_in(
            Method::Post,
            &format!("{base}/init"),
            Some(json!({})),
            repo.as_deref(),
        )?,
        SystemBaselineCmd::Accept { note } => {
            let who = verdict_author(cli, None)?;
            client.write_in(
                Method::Post,
                &format!("{base}/accept"),
                Some(json!({ "by": who, "note": note.clone().unwrap_or_default() })),
                repo.as_deref(),
            )?
        }
    };
    if cli.json {
        println!("{}", pretty(&resp));
        return Ok(());
    }
    let v: Value = serde_json::from_str(&resp)?;
    match cmd {
        Some(SystemBaselineCmd::Init) => println!(
            "system baseline initialised for '{p}': the build stage waits until the person accepts it"
        ),
        Some(SystemBaselineCmd::Accept { .. }) => println!("system baseline accepted for '{p}'"),
        _ => {}
    }
    print_system_baseline(p, &v);
    Ok(())
}

/// The system baseline's state in words (FTR-006): where it stands, then what changed, what is
/// missing and what cannot be pinned.
fn print_system_baseline(p: &str, v: &Value) {
    let s = &v["state"];
    let review = format!("{}/p/{p}/review?group=system-baseline", monitor_url());
    match s["kind"].as_str().unwrap_or("") {
        "not_initialised" => println!(
            "system baseline: not initialised (`kanbanr catalog baseline init` writes it from the catalog's system rows)"
        ),
        "awaiting" => println!("system baseline: awaiting acceptance by the person at {review}"),
        kind => {
            let a = &s["accepted"];
            let n = s["accepted_count"].as_u64().unwrap_or(0);
            let via = match a["origin"].as_str().unwrap_or("") {
                "monitor" => "the monitor",
                "terminal" | "cli" | "" => "the terminal",
                other => other,
            };
            println!(
                "system baseline: {} {} by {} via {via} ({n} acceptance{})",
                if kind == "changed" {
                    "accepted, then changed:"
                } else {
                    "accepted"
                },
                a["at"].as_str().unwrap_or("").get(..10).unwrap_or(""),
                a["by"].as_str().unwrap_or(""),
                if n == 1 { "" } else { "s" },
            );
        }
    }
    for c in s["changes"].as_array().into_iter().flatten() {
        let row = c["row"].as_str().unwrap_or("");
        if c["missing"].as_bool().unwrap_or(false) {
            println!(
                "missing: {} (row {row})",
                c["source"].as_str().unwrap_or("")
            );
        } else {
            println!(
                "changed since: {} (row {row})",
                c["source"].as_str().unwrap_or("")
            );
        }
    }
    let missing = strs(&s["missing"]);
    if !missing.is_empty() {
        println!(
            "missing: {} (write them before it can be accepted)",
            missing.join(", ")
        );
    }
    let unpinned = strs(&s["unpinned"]);
    if !unpinned.is_empty() {
        println!(
            "not pinned: {} (source kept by another tool)",
            unpinned.join(", ")
        );
    }
    if let Some(r) = v["prepared"].as_object() {
        let note = r
            .get("fields")
            .and_then(|f| f["note"].as_str())
            .filter(|n| !n.is_empty())
            .map(|n| format!(": {n}"))
            .unwrap_or_default();
        println!(
            "prepared acceptance {}{note}: waiting for the person at {review}",
            r.get("id").and_then(Value::as_str).unwrap_or("")
        );
    }
}

fn print_facts(v: &Value) {
    for q in &kanbanr_core::facts::VOCABULARY {
        let values: Vec<&str> = v[q.key]
            .as_array()
            .map(|a| a.iter().filter_map(|x| x.as_str()).collect())
            .unwrap_or_default();
        let shown = if values.is_empty() {
            "—".to_string()
        } else {
            values.join(", ")
        };
        println!("{:<11} {shown}", q.key);
    }
    if let Some(at) = v["set_at"].as_str().filter(|s| !s.is_empty()) {
        println!("{:<11} {at}", "set at");
    }
}

/// `kanbanr catalog …` (FTR-005): what the project documents, by question and perspective.
/// Parsing and printing only; the catalog file is sent as text and core parses it.
fn run_catalog(cli: &Cli, client: &Backend, cmd: Option<&CatalogCmd>) -> anyhow::Result<()> {
    let p = require_project(cli)?;
    let base = format!("/projects/{p}/catalog");
    let repo = code_repo();
    if let Some(CatalogCmd::Baseline { cmd }) = cmd {
        return run_system_baseline(cli, client, &p, cmd.as_ref());
    }
    let resp = match cmd.unwrap_or(&CatalogCmd::Show) {
        CatalogCmd::Show => client.get_in(&base, repo.as_deref())?,
        CatalogCmd::Init { print: true, .. } => {
            print!("{}", kanbanr_core::catalog::STARTER);
            return Ok(());
        }
        CatalogCmd::Init { force, .. } => client.write_in(
            Method::Post,
            &format!("{base}/init"),
            Some(json!({ "force": force })),
            repo.as_deref(),
        )?,
        CatalogCmd::Set { from_file } => client.write_in(
            Method::Put,
            &base,
            Some(json!({ "text": std::fs::read_to_string(from_file)? })),
            repo.as_deref(),
        )?,
        CatalogCmd::Add { id } => client.write_in(
            Method::Post,
            &format!("{base}/add"),
            Some(json!({ "id": id })),
            repo.as_deref(),
        )?,
        CatalogCmd::Off { id, why } => client.write_in(
            Method::Post,
            &format!("{base}/rows/{}", urlencode_segment(id)),
            Some(json!({ "applies": false, "why": why })),
            repo.as_deref(),
        )?,
        CatalogCmd::On { id } => client.write_in(
            Method::Post,
            &format!("{base}/rows/{}", urlencode_segment(id)),
            Some(json!({ "applies": true })),
            repo.as_deref(),
        )?,
        CatalogCmd::Baseline { .. } => unreachable!("handled above"),
    };
    if cli.json {
        println!("{}", pretty(&resp));
        return Ok(());
    }
    let v: Value = serde_json::from_str(&resp)?;
    match cmd {
        Some(CatalogCmd::Init { .. }) => {
            println!("catalog written for '{p}' (starter {})", v["starter"])
        }
        Some(CatalogCmd::Set { .. }) => println!("catalog saved for '{p}'"),
        Some(CatalogCmd::Add { id }) => println!("catalog row {id} added"),
        Some(CatalogCmd::Off { id, .. }) => println!("catalog row {id} switched off"),
        Some(CatalogCmd::On { id }) => println!("catalog row {id} switched back on"),
        _ => {}
    }
    print_catalog(&v);
    Ok(())
}

fn strs(v: &Value) -> Vec<&str> {
    v.as_array()
        .map(|a| a.iter().filter_map(|x| x.as_str()).collect())
        .unwrap_or_default()
}

fn print_catalog(v: &Value) {
    for problem in strs(&v["problems"]) {
        println!("problem: {problem}");
    }
    let rows = v["rows"].as_array().cloned().unwrap_or_default();
    if rows.is_empty() {
        if strs(&v["problems"]).is_empty() {
            println!("no catalog — `kanbanr catalog init` writes the starter");
        }
        return;
    }
    if v["facts_rev"].as_str().is_none_or(str::is_empty) {
        println!("no project facts — `kanbanr facts set …`");
    }
    for gap in v["gaps"].as_array().into_iter().flatten() {
        println!(
            "gap: {} × {} — no row answers it",
            gap["question"].as_str().unwrap_or(""),
            gap["perspective"].as_str().unwrap_or("")
        );
    }
    for level in ["system", "component", "item"] {
        for row in rows.iter().filter(|r| r["level"] == level) {
            let source = &row["source"];
            let kind = source["kind"].as_str().unwrap_or("");
            let target = ["path", "generator", "test"]
                .iter()
                .find_map(|k| source[*k].as_str().filter(|s| !s.is_empty()))
                .unwrap_or("");
            let state = match &row["state"] {
                Value::String(s) => s.replace('_', " "),
                Value::Object(o) => match o.get("folder") {
                    Some(f) => format!("folder ({} docs)", f["docs"]),
                    None => String::new(),
                },
                _ => String::new(),
            };
            let applies = &row["applies"];
            let off = if applies["applies"] == true {
                String::new()
            } else {
                let why = applies["why"].as_str().unwrap_or("");
                let word = if applies["by"] == "override" {
                    "off"
                } else {
                    "n/a"
                };
                format!("  {word} ({why})")
            };
            let protections: Vec<String> = row["protections"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|pr| {
                    let mark = if pr["in_force"] == true { "✓" } else { "✗" };
                    format!("{} {mark}", pr["name"].as_str().unwrap_or(""))
                })
                .collect();
            println!(
                "{:<16} {:<9} {:<12} {:<18} {:<8} {} {}  {}  {}{}",
                row["id"].as_str().unwrap_or(""),
                level,
                strs(&row["answers"]).join(","),
                strs(&row["for"]).join(","),
                row["notation"].as_str().unwrap_or(""),
                kind,
                target,
                state,
                protections.join(" "),
                off
            );
        }
    }
}

/// `kanbanr mirror …` (FEAT-043).
fn run_mirror(cli: &Cli, client: &Backend, cmd: &MirrorCmd) -> anyhow::Result<()> {
    let p = require_project(cli)?;
    let gh = mirror::GhCli::new();
    match cmd {
        MirrorCmd::Enable { repo, allow_public } => {
            mirror::enable(client, &gh, &p, repo, *allow_public)?;
            println!(
                "issue mirror enabled: new features in '{p}' will be mirrored to {repo}.\n\
                 Run `kanbanr mirror sync --all` to also create issues for existing open features."
            );
        }
        MirrorCmd::Disable => {
            mirror::disable(client, &p)?;
            println!("issue mirror disabled for '{p}' (issue links are kept)");
        }
        MirrorCmd::Status { all } => {
            let Some((cfg, actions, linked)) = mirror::status(client, &p, *all)? else {
                if cli.json {
                    println!("{}", json!({"enabled": false}));
                } else {
                    println!("issue mirror: off (kanbanr mirror enable --repo owner/repo)");
                }
                return Ok(());
            };
            let gh_ok = mirror::IssueTracker::check(&gh);
            if cli.json {
                let out = json!({
                    "enabled": true, "repo": cfg.repo, "enabled_at": cfg.enabled_at,
                    "gh": gh_ok.as_ref().map(|_| "ok").unwrap_or_else(|e| e.as_str()),
                    "linked": linked, "actions": actions,
                });
                println!("{}", serde_json::to_string_pretty(&out)?);
                return Ok(());
            }
            println!(
                "issue mirror: on → {} (since {})",
                cfg.repo,
                &cfg.enabled_at[..10.min(cfg.enabled_at.len())]
            );
            match gh_ok {
                Ok(()) => println!("gh: ok"),
                Err(e) => println!("gh: {e}"),
            }
            println!("{linked} feature(s) linked; {} pending:", actions.len());
            for a in &actions {
                match a.kind {
                    kanbanr_core::mirror::MirrorActionKind::Create => {
                        println!("  + create  {} {}", a.code, a.title)
                    }
                    kanbanr_core::mirror::MirrorActionKind::Update { number } => {
                        println!("  ~ update  {} #{number} {}", a.code, a.title)
                    }
                }
            }
        }
        MirrorCmd::Sync { all } => {
            let out = mirror::sync(client, &gh, &p, *all)?;
            if cli.json {
                println!("{}", serde_json::to_string_pretty(&out)?);
                return Ok(());
            }
            for (code, n) in &out.created {
                println!("  + {code} → {}#{n}", out.repo);
            }
            for (code, n) in &out.updated {
                println!("  ~ {code} → {}#{n}", out.repo);
            }
            for (code, e) in &out.failed {
                println!("  ! {code}: {e}");
            }
            println!(
                "created {}, updated {}, failed {}",
                out.created.len(),
                out.updated.len(),
                out.failed.len()
            );
        }
        MirrorCmd::Link { code, number } => {
            let url = mirror::link(client, &gh, &p, code, *number)?;
            println!(
                "linked {code} → {url}\nThe next sync replaces that issue's title and body with kanbanr's."
            );
        }
        MirrorCmd::Pull { code } => {
            let r = mirror::pull(client, &gh, &p, code)?;
            if cli.json {
                println!("{}", serde_json::to_string_pretty(&r)?);
                return Ok(());
            }
            let state = if r.remote.doc.open { "open" } else { "closed" };
            println!(
                "{} ↔ {}#{} ({state}) {}",
                r.code, r.repo, r.remote.number, r.remote.url
            );
            println!(
                "last synced: {}",
                r.last_synced_at.as_deref().unwrap_or("never")
            );
            println!(
                "edited on GitHub since then: {}",
                if r.edited_on_tracker { "yes" } else { "no" }
            );
            println!(
                "changed in kanbanr since then: {}{}",
                if r.changed_in_kanbanr { "yes" } else { "no" },
                if r.edited_on_tracker && r.changed_in_kanbanr {
                    " (a sync would overwrite the GitHub edits: bring them into kanbanr first)"
                } else {
                    ""
                }
            );
            if r.edited_on_tracker {
                println!("\nGitHub title: {}", r.remote.doc.title);
                println!("GitHub labels: {}", r.remote.doc.labels.join(", "));
                println!("GitHub body:\n{}", r.remote.doc.body.trim_end());
            }
            if r.comments.is_empty() {
                println!("\nno new comments");
            } else {
                println!("\n{} new comment(s):", r.comments.len());
                for c in &r.comments {
                    println!(
                        "  @{} ({}): {}",
                        c.author,
                        c.created_at.get(..10).unwrap_or(""),
                        c.body.trim()
                    );
                }
            }
        }
    }
    Ok(())
}

/// Print the data folder this directory resolves to (`--json`: provenance and suggestions too).
fn run_where(cli: &Cli) -> anyhow::Result<()> {
    let resolved = project::resolve_data_dir_detailed(cli.data_dir.as_deref());
    let data_dir = project::normalize(&resolved.path);
    if !cli.json {
        println!("{}", data_dir.display());
        return Ok(());
    }
    let cwd = std::env::current_dir()?;
    let home = project::home_dir();
    let home = home.as_deref();
    let show = |p: &Path| p.display().to_string();
    let suggested = project::suggested_data_dir(&cwd, home);
    // Git's own identity here, as git would use it (repository, then global).
    let git_get = |key: &str| {
        std::process::Command::new("git")
            .args(["config", "--get", key])
            .current_dir(&cwd)
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
            .filter(|v| !v.is_empty())
    };
    let (git_name, git_email) = (git_get("user.name"), git_get("user.email"));
    // The questions a setup here must put to the user (FEAT-171, FEAT-173). Said by the tool,
    // because a walkthrough showed Claude filling these in itself when the skill alone asked it to
    // ask: each has an obvious answer, and an obvious answer is still the user's to give.
    let tracked =
        resolved.source == project::DataDirSource::Marker && data_dir.join("projects").is_dir();
    let remote = kanbanr_core::git::remote_url(&project::project_root(&cwd, home));
    let ask = project::setup_questions(
        tracked,
        git_name.is_some() && git_email.is_some(),
        remote.is_some(),
    );
    let suggested_repository = remote.map(|url| {
        let repo = kanbanr_core::config::CodeRepository {
            url,
            ..Default::default()
        };
        json!({ "url": repo.url, "name": repo.name(), "web": repo.web() })
    });
    let out = json!({
        "data_dir": show(&data_dir),
        "source": resolved.source,
        "exists": data_dir.join("projects").is_dir(),
        "inside_git_repo": project::enclosing_git_worktree(&data_dir, home).map(|p| show(&p)),
        "marker": resolved.marker.as_ref().map(|m| show(&m.path)),
        "project": project::resolve_project(cli.project.as_deref()),
        "project_root": show(&project::project_root(&cwd, home)),
        // What the folder already says about the project: Claude asks only when these are null
        // or unclear (FTR-022).
        "suggested_name": project::project_root(&cwd, home)
            .file_name()
            .map(|n| n.to_string_lossy().to_string()),
        "suggested_description": project::suggested_description(&project::project_root(&cwd, home)),
        // FTR-005 R-3: the facts record the folder's manifests suggest, for setup's facts question.
        "suggested_facts": project::suggested_facts(&project::project_root(&cwd, home)),
        "suggested_data_dir": suggested.as_deref().map(show),
        "suggested_inside_git_repo": suggested
            .as_deref()
            .and_then(|s| project::enclosing_git_worktree(s, home))
            .map(|p| show(&p)),
        "existing_data_dirs": project::nearby_data_dirs(&cwd, home)
            .iter()
            .map(|p| show(p))
            .collect::<Vec<_>>(),
        "suggested_repository": suggested_repository,
        "git_identity": { "name": git_name, "email": git_email },
        "ask_the_user": ask,
    });
    println!("{}", serde_json::to_string_pretty(&out)?);
    Ok(())
}

/// What to do when the monitor isn't running. The monitor is built into the binary (FEAT-084), so
/// the answer is plain `serve`: naming `--ui-dir web/dist` here once sent a setup off to find a
/// development build in another checkout (FEAT-104).
fn monitor_down_hint(url: &str) -> String {
    format!(
        "monitor not reachable at {url}.\nStart it first (the monitor is built into this binary):\n  \
         kanbanr serve\nthen re-run `kanbanr open`."
    )
}

/// What `kanbanr open --check` reports about the monitor (FTR-024).
#[derive(serde::Serialize)]
struct MonitorStatus {
    url: String,
    up: bool,
    writes: bool,
    review: Option<String>,
    releases: Option<String>,
}

/// The monitor's status from its `/api/meta` answer (`None`: nothing answered) and the project.
fn monitor_status(url: &str, project: Option<&str>, meta: Option<&Value>) -> MonitorStatus {
    let page = |name: &str| project.map(|p| format!("{url}/p/{}/{name}", urlencode_segment(p)));
    MonitorStatus {
        url: url.to_string(),
        up: meta.is_some(),
        writes: meta.is_some_and(|m| m["writes"] == true),
        review: page("review"),
        releases: page("releases"),
    }
}

/// `kanbanr open --check`: ask the monitor, print its status, open nothing.
fn run_open_check(cli: &Cli) -> anyhow::Result<()> {
    let url = monitor_url();
    // A transport error, a non-2xx answer or a body that isn't JSON all count as down.
    let meta = ureq::get(&format!("{url}/api/meta"))
        .timeout(std::time::Duration::from_millis(800))
        .call()
        .ok()
        .and_then(|r| r.into_json::<Value>().ok());
    let project = project::resolve_project(cli.project.as_deref());
    let status = monitor_status(&url, project.as_deref(), meta.as_ref());
    if cli.json {
        println!("{}", serde_json::to_string_pretty(&status)?);
        return Ok(());
    }
    println!(
        "{}",
        match (status.up, status.writes) {
            (true, true) => format!("monitor at {url}: up, writes on"),
            (true, false) => format!(
                "monitor at {url}: up, read-only (start one with writes: kanbanr review --ui)"
            ),
            (false, _) => format!("monitor at {url}: not running (start it: kanbanr review --ui)"),
        }
    );
    if let Some(r) = &status.review {
        println!("Review: {r}");
    }
    if let Some(r) = &status.releases {
        println!("Releases: {r}");
    }
    Ok(())
}

/// Open the live monitor in the default browser (best-effort; warns if it isn't reachable).
fn run_open(cli: &Cli, check: bool) -> anyhow::Result<()> {
    if check {
        return run_open_check(cli);
    }
    let url = monitor_url();
    // Any HTTP status means the daemon is up; a transport error means it isn't.
    let up = !matches!(
        ureq::get(&format!("{url}/api/projects"))
            .timeout(std::time::Duration::from_millis(800))
            .call(),
        Err(ureq::Error::Transport(_))
    );
    if !up {
        println!("{}", monitor_down_hint(&url));
        return Ok(());
    }
    open_in_browser(&url);
    println!("opened {url}");
    Ok(())
}

/// Best-effort cross-platform "open this URL in the browser".
fn open_in_browser(url: &str) {
    use std::process::Command as P;
    let _ = if cfg!(target_os = "macos") {
        P::new("open").arg(url).spawn()
    } else if cfg!(target_os = "windows") {
        P::new("cmd").args(["/C", "start", "", url]).spawn()
    } else {
        P::new("xdg-open").arg(url).spawn()
    };
}

/// Who a verdict is attributed to when `--by` is not given (FEAT-077, completed in FEAT-080).
///
/// The data folder's commit identity — the same source the flag's help promises and the monitor
/// reads from `/api/meta`, so a verdict reads identically whichever surface recorded it.
///
/// This used to fall through `/auth/whoami` to the literal string `"unknown"`, which in local mode
/// is every time: there is no server to ask. FEAT-077 fixed the monitor and left this, so the CLI
/// went on writing `by: unknown` while the flag's own help said otherwise. Six ratifications were
/// recorded that way before it was noticed.
///
/// `None` means no identity is configured, and the caller must refuse rather than invent one: an
/// approval that cannot say who gave it is not evidence of agreement.
fn verdict_author(cli: &Cli, given: Option<&String>) -> anyhow::Result<String> {
    let dir = project::resolve_data_dir(cli.data_dir.as_deref());
    Ok(kanbanr_core::git::verdict_author(
        &dir,
        given.map(String::as_str),
    )?)
}

fn require_project(cli: &Cli) -> anyhow::Result<String> {
    project::resolve_project(cli.project.as_deref()).ok_or_else(|| {
        anyhow::anyhow!("could not determine project; pass --project or set KANBANR_PROJECT")
    })
}

/// Print recent activity (from the project's changelog file).
fn run_activity(cli: &Cli, client: &Backend) -> anyhow::Result<()> {
    let p = require_project(cli)?;
    if cli.json {
        let resp = client.get(&format!("/projects/{p}/activity"))?;
        println!("{}", pretty(&resp));
    } else {
        print!("{}", activity_text(client, &p)?);
    }
    Ok(())
}

/// The text `kanbanr activity` prints, also gathered by `kanbanr recover` (DEF-093).
fn activity_text(client: &Backend, p: &str) -> anyhow::Result<String> {
    use std::fmt::Write as _;
    let resp = client.get(&format!("/projects/{p}/activity"))?;
    let mut out = String::new();
    if let Some(arr) = serde_json::from_str::<Value>(&resp)?.as_array() {
        if arr.is_empty() {
            out.push_str("(no activity yet)\n");
        }
        for a in arr {
            // A write made under an agent scope says so, as the monitor does (FEAT-214 R-7).
            let by =
                serde_json::from_value::<kanbanr_core::agentscope::ByAgent>(a["by_agent"].clone())
                    .map(|b| format!(", {b}"))
                    .unwrap_or_default();
            // An entry the onboarding import recorded is dated by what it describes; it says the
            // day it was recorded too (FTR-131).
            let by = match a["recorded_at"].as_str().filter(|r| !r.is_empty()) {
                Some(r) => format!("{by}, recorded {}", r.get(..10).unwrap_or(r)),
                None => by,
            };
            let _ = writeln!(
                out,
                "{:<20} {:<14} {}{by}",
                a["time"].as_str().unwrap_or(""),
                a["actor"].as_str().unwrap_or(""),
                a["message"].as_str().unwrap_or("")
            );
        }
    }
    Ok(out)
}

/// Show / test the project's notification events log (FEAT-036).
fn run_events(cli: &Cli, client: &Backend, cmd: &EventsCmd) -> anyhow::Result<()> {
    let p = require_project(cli)?;
    match cmd {
        EventsCmd::List { limit } => {
            let limit = limit.unwrap_or(25);
            let resp = client.get(&format!("/projects/{p}/events?limit={limit}"))?;
            if cli.json {
                println!("{}", pretty(&resp));
            } else if let Some(arr) = serde_json::from_str::<Value>(&resp)?.as_array() {
                if arr.is_empty() {
                    println!("(no events yet)");
                }
                for e in arr {
                    println!(
                        "{:<20} {:<16} {}",
                        e["time"].as_str().unwrap_or(""),
                        e["kind"].as_str().unwrap_or(""),
                        e["message"].as_str().unwrap_or("")
                    );
                }
            }
            Ok(())
        }
        EventsCmd::Test => {
            let delivered = client.emit_test_event(&p)?;
            if cli.json {
                println!(
                    "{}",
                    json!({ "project": p, "webhook_configured": delivered })
                );
            } else if delivered {
                println!("test event emitted to '{p}' and POSTed to configured webhook(s)");
            } else {
                println!(
                    "test event emitted to '{p}' (log only — no webhook configured).\n\
                     Configure one via {} or a `webhooks:` list in {} at the data-dir root.",
                    kanbanr_core::eventing::WEBHOOK_ENV,
                    kanbanr_core::eventing::CONFIG_FILE
                );
            }
            Ok(())
        }
    }
}

fn run_remote(cli: &Cli, client: &Backend, cmd: &RemoteCmd) -> anyhow::Result<()> {
    match cmd {
        RemoteCmd::Add { name, url } => {
            client.write(
                Method::Post,
                "/remotes",
                Some(json!({ "name": name, "url": url })),
            )?;
            println!("added remote {name} -> {url}");
            Ok(())
        }
        RemoteCmd::List => {
            let resp = client.get_auth("/remotes")?;
            if cli.json {
                println!("{}", pretty(&resp));
            } else if let Some(arr) = serde_json::from_str::<Value>(&resp)?.as_array() {
                if arr.is_empty() {
                    println!("(no remotes)");
                }
                for r in arr {
                    println!(
                        "{}  {}",
                        r["name"].as_str().unwrap_or(""),
                        r["url"].as_str().unwrap_or("")
                    );
                }
            }
            Ok(())
        }
        RemoteCmd::PushPolicy { policy } => {
            let dir = project::resolve_data_dir(cli.data_dir.as_deref());
            if let Some(value) = policy {
                let parsed = kanbanr_core::git::PushPolicy::parse(value).ok_or_else(|| {
                    anyhow::anyhow!(
                        "unknown push policy '{value}': auto, off, debounce or debounce:N"
                    )
                })?;
                kanbanr_core::git::set_push_setting(&dir, parsed)
                    .map_err(|e| anyhow::anyhow!(e))?;
            }
            let (current, source) = kanbanr_core::git::PushPolicy::for_board(&dir);
            let from = match source {
                kanbanr_core::git::PolicySource::Environment => {
                    "KANBANR_PUSH, overriding the board"
                }
                kanbanr_core::git::PolicySource::Board => "this board's setting",
                kanbanr_core::git::PolicySource::Default => "the default",
            };
            let ahead = kanbanr_core::git::ahead_of_remotes(&dir)
                .map(|n| format!("; {n} commit(s) ahead of its remote"))
                .unwrap_or_else(|| "; no remote".into());
            if cli.json {
                println!(
                    "{}",
                    json!({"policy": current.to_string(), "source": from,
                           "ahead": kanbanr_core::git::ahead_of_remotes(&dir)})
                );
            } else {
                println!("push policy: {current} ({from}){ahead}");
            }
            Ok(())
        }
        RemoteCmd::Remove { name } => {
            client.write(Method::Delete, &format!("/remotes/{name}"), None)?;
            println!("removed remote {name}");
            Ok(())
        }
    }
}

fn read_spec(spec: Option<String>, spec_file: Option<String>) -> anyhow::Result<Option<String>> {
    if let Some(path) = spec_file {
        let text = std::fs::read_to_string(&path)?;
        // A failed export can leave an empty file; saving it would erase the spec.
        if text.trim().is_empty() {
            anyhow::bail!(
                "{path} is empty: nothing was changed. To clear a spec on purpose, pass --spec \"\""
            );
        }
        Ok(Some(text))
    } else {
        Ok(spec)
    }
}

/// Build a JSON object from (key, optional-value) pairs, omitting None entries.
fn obj(pairs: Vec<(&str, Option<Value>)>) -> Value {
    let mut m = Map::new();
    for (k, v) in pairs {
        if let Some(val) = v {
            m.insert(k.to_string(), val);
        }
    }
    Value::Object(m)
}

fn pretty(s: &str) -> String {
    serde_json::from_str::<Value>(s)
        .map(|v| serde_json::to_string_pretty(&v).unwrap())
        .unwrap_or_else(|_| s.to_string())
}

fn field(s: &str, key: &str) -> String {
    serde_json::from_str::<Value>(s)
        .ok()
        .and_then(|v| v.get(key).and_then(|x| x.as_str()).map(String::from))
        .unwrap_or_default()
}

/// The project repo's current short revision, for stamping test evidence.
fn project_head_rev() -> Option<String> {
    let cwd = std::env::current_dir().ok()?;
    project::project_revision(&cwd, project::home_dir().as_deref())
}

/// Record test results from a real run (FEAT-053).
///
/// Reads a Claude Code PostToolUse payload on stdin, extracts the test names that passed and
/// failed, and flips the state of every one the board is tracking. Matching by test NAME rather
/// than by "whatever item is in progress" is what makes this trustworthy: it records what ran,
/// not what someone meant to run, and it is silent when nothing it knows about ran.
fn run_capture(cli: &Cli, client: &Backend, rev: Option<&str>) -> anyhow::Result<()> {
    let payload: Value = serde_json::from_str(&hook_stdin()).unwrap_or(Value::Null);
    let caller = kanbanr_core::agentscope::Caller::of_hook(&payload);
    // The tool ran in the payload's folder; the hook's own process may stand in another session's
    // (MNT-006). Where it ran decides which scope its evidence belongs to.
    let cwd = kanbanr_core::agentscope::capture_dir(
        payload["cwd"].as_str(),
        &std::env::current_dir().unwrap_or_default(),
    );
    let text = capture_text(&payload);
    let command = payload["tool_input"]["command"].as_str().unwrap_or("");
    let commands: Vec<Vec<String>> = simple_commands(&without_heredoc_bodies(command))
        .into_iter()
        .map(|(_, rest)| rest)
        .collect();
    // A wrapper that rewrites the command's output may have cut results short (FTR-059 R-10).
    let condensed = kanbanr_core::shellwrap::condensing_wrapper(command);
    let notify = |notice: String| {
        println!(
            "{}",
            serde_json::json!({"hookSpecificOutput": {
                "hookEventName": "PostToolUse",
                "additionalContext": notice,
            }})
        );
    };
    if kanbanr_core::evidence::parse_results(&text).is_empty() {
        // Not a test run, or nothing recognizable: record nothing. A test run that printed
        // nothing readable is named to Claude in the hook's answer (DEF-068); never blocks.
        if require_project_quiet().is_some()
            && let Some(notice) = kanbanr_core::evidence::unread_run_notice(&commands, 0, condensed)
        {
            notify(notice);
        }
        return Ok(());
    }

    let p = require_project(cli)?;
    let project = get_project(client, &p)?;
    // The tests ran in the payload's folder, and an agent's worktree has its own HEAD.
    let rev = rev
        .map(str::to_string)
        .or_else(|| project::project_revision(&cwd, project::home_dir().as_deref()));
    let scope = process_scope_as(client, &cwd, caller);
    let ops = capture_plan(&payload, &project, &scope, caller, rev.as_deref());
    let (recorded, n) = (ops.len(), recorded_text(&ops));
    if !record_capture(client, &p, &cwd, caller, ops)? {
        return Ok(());
    }
    eprintln!("kanbanr: recorded {n} from this run");
    if condensed.is_some()
        && let Some(notice) =
            kanbanr_core::evidence::unread_run_notice(&commands, recorded, condensed)
    {
        notify(notice);
    }
    Ok(())
}

/// The tool output lives in different places depending on the tool; take the lot as text.
fn capture_text(payload: &Value) -> String {
    [
        payload["tool_response"]["stdout"].as_str(),
        payload["tool_response"]["stderr"].as_str(),
        payload["tool_response"]["output"].as_str(),
        payload["tool_response"].as_str(),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join("\n")
}

/// The board operations a test run earns (DEF-027): for the coordinator, every tracked test the
/// output shows, whatever folder it ran in; for an agent, only its scope's own item, and nothing
/// when its scope is dead or it has none. Pure.
fn capture_plan(
    payload: &Value,
    project: &kanbanr_core::Project,
    scope: &kanbanr_core::agentscope::ProcessScope,
    caller: kanbanr_core::agentscope::Caller,
    rev: Option<&str>,
) -> Vec<Value> {
    let results = kanbanr_core::evidence::parse_timed_results(&capture_text(payload));
    capture_ops(project, &results, scope, caller, rev)
}

/// The board operations timed results earn, for the coordinator or for an agent's scope, as
/// [`capture_plan`] says. Pure.
fn capture_ops(
    project: &kanbanr_core::Project,
    results: &std::collections::BTreeMap<String, kanbanr_core::evidence::Timed>,
    scope: &kanbanr_core::agentscope::ProcessScope,
    caller: kanbanr_core::agentscope::Caller,
    rev: Option<&str>,
) -> Vec<Value> {
    use kanbanr_core::agentscope::{Caller, ProcessScope};
    if results.is_empty() {
        return Vec::new();
    }
    let ops = kanbanr_core::evidence::plan_capture(project, results, rev);
    if caller != Caller::Agent {
        return ops;
    }
    match scope {
        // A scope issued under an earlier code of the item still covers it (FTR-056).
        ProcessScope::Scoped(s) => {
            kanbanr_core::agentscope::retain_permitted(&s.resolved(project), ops).0
        }
        ProcessScope::Refused { .. } => Vec::new(),
        ProcessScope::Unscoped => ops,
    }
}

/// "N test result(s) and M duration(s)": the ops recorded, and those of them that carry a
/// duration (FTR-058). The batch's reply carries no duration, so the ops are counted.
fn recorded_text(ops: &[Value]) -> String {
    let timed = ops.iter().filter(|op| op["ms"].is_u64()).count();
    format!("{} test result(s) and {timed} duration(s)", ops.len())
}

/// Write a capture's ops as one batch: the coordinator's unscoped, whatever folder its shell stood
/// in; an agent's from its folder, under its scope. `false` when there was nothing to write.
fn record_capture(
    client: &Backend,
    p: &str,
    cwd: &Path,
    caller: kanbanr_core::agentscope::Caller,
    ops: Vec<Value>,
) -> anyhow::Result<bool> {
    let Some(batch) = kanbanr_core::evidence::capture_batch(ops) else {
        return Ok(false);
    };
    let path = format!("/projects/{p}/batch");
    if caller == kanbanr_core::agentscope::Caller::Coordinator {
        client.as_unscoped(|| client.write(Method::Post, &path, Some(batch)))?;
    } else {
        client.write_from(cwd, Method::Post, &path, Some(batch))?;
    }
    Ok(true)
}

/// `kanbanr capture --junit <FILE> [--rev <REV>]` (FTR-058): record a cargo-nextest JUnit report's
/// results and durations. The caller is the coordinator unless this folder is an agent's worktree,
/// whose scope then keeps only its own item's; the revision is `--rev` or this folder's HEAD. A
/// report that cannot be read, is not one, or holds no testcase is an error naming the file.
fn run_capture_junit(
    cli: &Cli,
    client: &Backend,
    file: &Path,
    rev: Option<&str>,
) -> anyhow::Result<()> {
    use kanbanr_core::agentscope::{Caller, ProcessScope};
    let xml = std::fs::read_to_string(file)
        .map_err(|e| anyhow::anyhow!("could not read {}: {e}", file.display()))?;
    let results = kanbanr_core::evidence::parse_junit(&xml)
        .map_err(|e| anyhow::anyhow!("{}: {e}", file.display()))?;
    if results.is_empty() {
        anyhow::bail!("{} holds no testcase", file.display());
    }
    let p = require_project(cli)?;
    let project = get_project(client, &p)?;
    let cwd = std::env::current_dir().unwrap_or_default();
    let rev = rev
        .map(str::to_string)
        .or_else(|| project::project_revision(&cwd, project::home_dir().as_deref()));
    let scope = process_scope_as(client, &cwd, Caller::Agent);
    let caller = if scope == ProcessScope::Unscoped {
        Caller::Coordinator
    } else {
        Caller::Agent
    };
    let ops = capture_ops(&project, &results, &scope, caller, rev.as_deref());
    let n = recorded_text(&ops);
    record_capture(client, &p, &cwd, caller, ops)?;
    println!("kanbanr: recorded {n} from {}", file.display());
    Ok(())
}

/// An item's markdown brief with each timed test's last duration after its name and kind,
/// `` - [x] `name` (unit) · 4 ms `` (FTR-058). `timings` is `GET /projects/{p}/timings?code=`'s
/// answer; a test it does not list is left as it was.
fn with_durations(brief: &str, timings: &Value) -> String {
    let last: std::collections::BTreeMap<(&str, &str), u64> = timings["tests"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|t| {
            Some((
                (t["requirement"].as_str()?, t["test"].as_str()?),
                t["ms"].as_u64()?,
            ))
        })
        .collect();
    if last.is_empty() {
        return brief.to_string();
    }
    let mut out = String::with_capacity(brief.len());
    let (mut in_requirements, mut requirement) = (false, "");
    for line in brief.split_inclusive('\n') {
        let body = line.trim_end_matches('\n');
        if body.starts_with("## ") {
            in_requirements = body == "## Requirements";
        } else if in_requirements && let Some(head) = body.strip_prefix("### ") {
            requirement = head.split(" · ").next().unwrap_or("").trim();
        } else if in_requirements
            && body.starts_with("- [")
            && let Some((before, rest)) = body.split_once(" `")
            && let Some((name, after)) = rest.split_once('`')
            && let Some(ms) = last.get(&(requirement, name))
        {
            // After the kind, `(unit)`, when there is one; before any "— checked at …".
            let kind_len = if after.starts_with(" (") {
                after.find(')').map_or(0, |i| i + 1)
            } else {
                0
            };
            let (kind, tail) = after.split_at(kind_len);
            out.push_str(&format!(
                "{before} `{name}`{kind} · {}{tail}{}",
                duration_text(*ms),
                &line[body.len()..]
            ));
            continue;
        }
        out.push_str(line);
    }
    out
}

/// `slowest test: <name> <duration> (of N timed)`: an item's slowest test by its last duration,
/// ties by name, or `None` when none is timed (FTR-058).
fn slowest_line(view: &kanbanr_core::timings::TimingsView) -> Option<String> {
    let slowest = view
        .tests
        .iter()
        .max_by(|a, b| a.ms.cmp(&b.ms).then_with(|| b.test.cmp(&a.test)))?;
    Some(format!(
        "slowest test: {} {} (of {} timed)",
        slowest.test,
        duration_text(slowest.ms),
        view.tests.len()
    ))
}

/// `kanbanr report --tests` as text (FTR-058): "Slowest tests", then "Slowed most since <version>
/// (<date>)", or the sentence that says no release has shipped to compare with.
fn tests_report_text(report: &kanbanr_core::timings::TimingReport) -> String {
    let mut out = format!("Slowest tests (from {} kept run(s))\n", report.runs);
    if report.slowest.is_empty() {
        out.push_str("  No test has a kept duration yet.\n");
    }
    for row in &report.slowest {
        out.push_str(&format!(
            "  {:>12}  {} {}  {}\n",
            duration_text(row.ms),
            row.code,
            row.requirement,
            row.test
        ));
    }
    out.push('\n');
    let Some(baseline) = &report.baseline else {
        out.push_str("No release has shipped yet, so nothing to compare with.\n");
        return out;
    };
    let date: String = baseline.shipped_at.chars().take(10).collect();
    out.push_str(&format!(
        "Slowed most since {} ({date})\n",
        baseline.version
    ));
    if report.slowing.is_empty() {
        out.push_str("  No test slowed since then.\n");
    }
    for row in &report.slowing {
        out.push_str(&format!(
            "  {:>12}  {} -> {}  {} {}  {}\n",
            format!("+{}", duration_text(row.grew_ms)),
            duration_text(row.before_ms),
            duration_text(row.now_ms),
            row.code,
            row.requirement,
            row.test
        ));
    }
    out
}

/// A duration as `feature show`, `check` and the report print it (FTR-058): under 1 s `N ms`,
/// under 60 s `S.ss s`, else `M min S s`.
fn duration_text(ms: u64) -> String {
    if ms < 1_000 {
        format!("{ms} ms")
    } else if ms < 60_000 {
        format!("{}.{:02} s", ms / 1_000, (ms % 1_000) / 10)
    } else {
        format!("{} min {} s", ms / 60_000, (ms % 60_000) / 1_000)
    }
}

/// Check a definition that is not on a board (FEAT-052).
///
/// A contributor has no board access — the data folder is a separate repository — so the definition
/// travels with the pull request and CI validates it here. The rules are the same ones `check`
/// applies to an item: the goal link is the only thing that cannot be verified without a charter,
/// and it is reported as unverifiable rather than as absent.
fn check_definition_file(cli: &Cli, file: &str) -> anyhow::Result<()> {
    let raw = if file == "-" {
        use std::io::Read;
        let mut s = String::new();
        std::io::stdin().read_to_string(&mut s)?;
        s
    } else {
        std::fs::read_to_string(file).map_err(|e| anyhow::anyhow!("could not read {file}: {e}"))?
    };
    let checked = kanbanr_core::readiness::check_definition_text(&raw)?;
    if let Some(note) = &checked.note {
        println!("note: {note}");
    }
    let gaps = checked.gaps;

    if cli.json {
        println!(
            "{}",
            serde_json::to_string_pretty(&json!({ "ok": gaps.is_empty(), "gaps": gaps }))?
        );
    } else if gaps.is_empty() {
        println!("✓ the definition meets the bar: a reason, requirements, and green evidence");
    } else {
        println!("✗ {} thing(s) to fix:", gaps.len());
        for gap in &gaps {
            println!("    {gap}");
        }
    }
    if gaps.is_empty() {
        Ok(())
    } else {
        // A non-zero exit is what makes this useful in CI.
        std::process::exit(1);
    }
}

/// One feature, straight from the project payload.
fn get_feature(client: &Backend, p: &str, code: &str) -> anyhow::Result<kanbanr_core::FeatureItem> {
    get_project(client, p)?
        .features
        .into_iter()
        .find(|f| f.code == code)
        .ok_or_else(|| anyhow::anyhow!("feature '{code}' not found"))
}

/// `kanbanr process checks` (FEAT-168): the gate vocabulary, from the one list the board evaluates.
fn run_process_checks(cli: &Cli) -> anyhow::Result<()> {
    use kanbanr_core::readiness::Check;
    if cli.json {
        let checks: Vec<Value> = Check::GATEABLE
            .iter()
            .map(|c| {
                json!({ "check": c.name(), "passes_when": c.passes_when(), "parameters": c.parameters() })
            })
            .collect();
        let roles: Vec<Value> = kanbanr_core::config::Role::ALL
            .iter()
            .map(|r| json!({ "role": r.name(), "means": r.means() }))
            .collect();
        println!(
            "{}",
            serde_json::to_string_pretty(&json!({
                "checks": checks,
                "signoffs": "anything kanbanr cannot see is a named sign-off: `signoffs: [design-review]`",
                "roles": roles,
            }))?
        );
        return Ok(());
    }
    for c in Check::GATEABLE {
        println!("{:<14} {}", c.name(), c.passes_when());
        if let Some(p) = c.parameters() {
            println!("{:<14}   narrowed by {p}", "");
        }
    }
    println!(
        "\nAnything kanbanr cannot judge from the board is a named sign-off, recorded by a person: \
         `signoffs: [design-review]` in the stage's gate."
    );
    // The stage roles a gate can hold, or be addressed by (`@build`) (FEAT-188).
    println!("\nStage roles (`roles: [build]` on a gate, or a gate keyed `@build`):");
    for r in kanbanr_core::config::Role::ALL {
        println!("{:<14} {}", r.name(), r.means());
    }
    Ok(())
}

/// A process file's text, from a path or `-` for stdin (FEAT-171): in plan mode an agent may not write
/// a file, so a draft is checked from a heredoc.
fn read_process_text(src: &str) -> anyhow::Result<String> {
    if src == "-" {
        use std::io::Read;
        let mut text = String::new();
        std::io::stdin().read_to_string(&mut text)?;
        return Ok(text);
    }
    std::fs::read_to_string(src).map_err(|e| anyhow::anyhow!("could not read {src}: {e}"))
}

/// `kanbanr process check <file|name>` (FEAT-168): the board's own validator, run alone.
fn run_process_check(cli: &Cli, source: &str) -> anyhow::Result<()> {
    use kanbanr_core::config::{self, WorkflowFile};
    let (label, file): (String, WorkflowFile) =
        if source == "-" || std::path::Path::new(source).is_file() {
            let text = read_process_text(source)?;
            let label = if source == "-" { "the draft" } else { source };
            let file = WorkflowFile::from_yaml(&text)
                .map_err(|e| anyhow::anyhow!("{label} is not a process file: {e}"))?;
            (label.to_string(), file)
        } else {
            (source.to_string(), resolve_process(cli, source)?.0)
        };
    let mut problems: Vec<String> = file.problems().iter().map(|e| e.to_string()).collect();
    // Removing a status that still holds items is refused too, but that depends on a project: check
    // against this folder's, when there is a board here and the project is on it.
    let mut against = None;
    if no_board_here(cli).is_none()
        && let Ok(p) = require_project(cli)
        && let Ok(project) = get_project(&make_backend(cli), &p)
    {
        for (status, n) in kanbanr_core::Store::statuses_in_use(&project, &file.statuses) {
            problems.push(format!(
                "applied to {p}, it would remove '{status}', which still holds {n} item(s) — \
                 move them, or rename the status with `kanbanr config rename-status`"
            ));
        }
        against = Some(p);
    }
    let preview = file.clone().into_config(&label);
    // DEF-042: a path that never enters the integrate stage is a warning, not a refusal.
    let warnings: Vec<String> = preview
        .paths_skipping_integrate()
        .iter()
        .map(|(kind, stage)| config::skipped_integrate_warning(kind, stage))
        .collect();
    let agreement = config::working_agreement(&label, &preview);
    let diagram = kanbanr_core::mermaid::to_state_diagram(&preview);
    if cli.json {
        println!(
            "{}",
            serde_json::to_string_pretty(&json!({
                "source": label,
                "ok": problems.is_empty(),
                "problems": problems,
                "warnings": warnings,
                "checked_against": against,
                "agreement": agreement,
                "mermaid": diagram,
            }))?
        );
    } else if problems.is_empty() {
        println!("{label}: no problems");
        for w in &warnings {
            println!("warning: {w}");
        }
        if let Some(p) = &against {
            println!("(also checked against project {p})");
        }
        println!("\n{agreement}\n```mermaid\n{diagram}```");
    } else {
        eprintln!("{label}: {} problem(s)", problems.len());
        for problem in &problems {
            eprintln!("  - {problem}");
        }
    }
    if problems.is_empty() {
        Ok(())
    } else {
        Err(anyhow::anyhow!(
            "{label} would be refused; nothing was changed"
        ))
    }
}

/// The board here, if there is one. The process commands work without one (FEAT-169): a process
/// can be designed, checked and kept personally before any project exists.
fn board_here(cli: &Cli) -> Option<Backend> {
    no_board_here(cli).is_none().then(|| make_backend(cli))
}

/// The personal process library's folder.
fn personal_processes() -> Option<std::path::PathBuf> {
    kanbanr_core::library::personal_dir(project::home_dir().as_deref())
}

/// A process by name: the board's, then the personal one, then the built-in one (FEAT-169).
fn resolve_process(
    cli: &Cli,
    name: &str,
) -> anyhow::Result<(
    kanbanr_core::config::WorkflowFile,
    kanbanr_core::config::Library,
)> {
    let board = board_here(cli);
    Ok(kanbanr_core::library::resolve(
        board.as_ref().map(Backend::store),
        name,
        personal_processes().as_deref(),
    )?)
}

/// A personal process the board does not shadow, with where it came from (FEAT-169).
fn personal_only(
    client: &Backend,
    name: &str,
) -> anyhow::Result<
    Option<(
        kanbanr_core::config::WorkflowFile,
        kanbanr_core::config::ProcessSource,
    )>,
> {
    Ok(kanbanr_core::library::personal_only(
        client.store(),
        name,
        personal_processes().as_deref(),
    )?)
}

/// `kanbanr process list` (FEAT-169).
fn run_process_list(cli: &Cli) -> anyhow::Result<()> {
    let board = board_here(cli);
    let rows = kanbanr_core::library::list(
        board.as_ref().map(Backend::store),
        personal_processes().as_deref(),
    )?;
    if cli.json {
        println!("{}", serde_json::to_string_pretty(&rows)?);
        return Ok(());
    }
    for r in &rows {
        let library = match r.library.as_str() {
            "builtin" => "built-in",
            other => other,
        };
        let version = match r.version {
            Some(0) | None => String::new(),
            Some(v) => format!("v{v}"),
        };
        let mut note = String::new();
        if !r.used_by.is_empty() {
            note = format!("  (used by {})", r.used_by.join(", "));
        }
        if r.shadowed_by_board == Some(true) {
            note.push_str("  (the board's copy is used)");
        }
        // The first sentence: the built-in processes describe themselves at length.
        let about = r.description.as_deref().unwrap_or("");
        let about = about
            .split_once(". ")
            .map_or(about, |(first, _)| first)
            .trim_end_matches('.');
        println!(
            "{:<18} {:<9} {:<4} {}{}",
            r.name, library, version, about, note
        );
    }
    Ok(())
}

/// `kanbanr process show <name>` (FEAT-169).
fn run_process_show(cli: &Cli, name: &str) -> anyhow::Result<()> {
    let (file, library) = resolve_process(cli, name)?;
    let preview = file.clone().into_config(name);
    let agreement = kanbanr_core::config::working_agreement(name, &preview);
    let diagram = kanbanr_core::mermaid::to_state_diagram(&preview);
    if cli.json {
        println!(
            "{}",
            serde_json::to_string_pretty(&json!({
                "name": name, "library": library, "version": file.version(),
                "rev": file.content_rev(), "file": file,
                "agreement": agreement, "mermaid": diagram,
            }))?
        );
        return Ok(());
    }
    println!("# {name} ({})\n", library.as_str());
    println!("```yaml\n{}```\n", file.to_yaml()?);
    println!("{agreement}\n```mermaid\n{diagram}```");
    Ok(())
}

/// `kanbanr process save <name>` (FEAT-169).
fn run_process_save(
    cli: &Cli,
    name: &str,
    from_file: Option<&str>,
    from_project: Option<&str>,
    personal: bool,
    description: Option<String>,
) -> anyhow::Result<()> {
    let board = board_here(cli);
    let file: kanbanr_core::config::WorkflowFile = match from_file {
        Some(src) => kanbanr_core::config::WorkflowFile::from_yaml(&read_process_text(src)?)
            .map_err(|e| anyhow::anyhow!("{src} is not a process file: {e}"))?,
        None => {
            let client = board.as_ref().ok_or_else(|| {
                anyhow::anyhow!("no board here to take a project's workflow from; pass --from-file")
            })?;
            let p = match from_project {
                Some(p) => p.to_string(),
                None => require_project(cli)?,
            };
            kanbanr_core::config::WorkflowFile::from_config(&get_project(client, &p)?.config)
        }
    };
    let (saved, before, place) = if personal {
        let dir = personal_processes()
            .ok_or_else(|| anyhow::anyhow!("no home folder to keep a personal process in"))?;
        let before = kanbanr_core::library::get(&dir, name)?;
        let saved = kanbanr_core::library::save(&dir, name, file, description)?;
        (
            saved,
            before,
            format!("your personal library ({})", dir.display()),
        )
    } else {
        let client = board.as_ref().ok_or_else(|| {
            anyhow::anyhow!(
                "no kanbanr board here to save '{name}' to; save it to your personal library \
                 with --personal, or run this where the board is"
            )
        })?;
        let before = client.store().board_process(name).ok().flatten();
        let resp = client.write(
            Method::Put,
            &format!("/processes/{name}"),
            Some(json!({ "file": file, "description": description })),
        )?;
        (
            serde_json::from_str(&resp)?,
            before,
            "the board".to_string(),
        )
    };
    let unchanged = before.as_ref() == Some(&saved);
    // The projects on this board that are now behind (FEAT-171): said where it is acted on, so the
    // update is offered for each of them — not only for the project the save was made from.
    let library = if personal {
        kanbanr_core::config::Library::Personal
    } else {
        kanbanr_core::config::Library::Board
    };
    let behind = match &board {
        Some(client) => {
            kanbanr_core::library::behind(client.store(), name, library, &saved.content_rev())?
        }
        None => Vec::new(),
    };
    if cli.json {
        let behind: Vec<Value> = behind
            .iter()
            .map(|(p, v)| json!({ "project": p, "version": v }))
            .collect();
        println!(
            "{}",
            json!({ "name": name, "version": saved.version(), "rev": saved.content_rev(),
                    "personal": personal, "changed": !unchanged, "behind": behind })
        );
        return Ok(());
    }
    if unchanged {
        println!(
            "{name} v{} is already saved to {place}, unchanged",
            saved.version()
        );
    } else {
        println!("saved {name} v{} to {place}", saved.version());
    }
    if !behind.is_empty() {
        let list: Vec<String> = behind
            .iter()
            .map(|(p, v)| {
                if *v == 0 {
                    p.clone()
                } else {
                    format!("{p} (v{v})")
                }
            })
            .collect();
        println!(
            "\non an earlier version on this board: {}\n\
             Nothing changes for them until each takes it. Ask the user about each one, the \
             project you are in and every other: Update or Not now, showing in the question what \
             `kanbanr process diff --project <id>` says it would change (a project several \
             versions behind takes every change since). Update runs \
             `kanbanr process update --project <id>`.",
            list.join(", ")
        );
    }
    Ok(())
}

/// The current copy of the process a project was given, from the library it was given from
/// (FEAT-170).
fn current_copy(
    client: &Backend,
    config: &kanbanr_core::config::ProjectConfig,
    source: &kanbanr_core::config::ProcessSource,
) -> anyhow::Result<Option<kanbanr_core::config::WorkflowFile>> {
    Ok(kanbanr_core::library::current_copy(
        client.store(),
        config,
        source,
        personal_processes().as_deref(),
    )?)
}

/// How a project stands against its saved process, the personal case included — which only this
/// machine can judge.
fn project_drift(
    client: &Backend,
    project: &Project,
) -> anyhow::Result<Option<kanbanr_core::library::Drift>> {
    Ok(client
        .store()
        .process_drift(project, personal_processes().as_deref())?)
}

/// The text `kanbanr process status` prints, also gathered by `kanbanr recover` (DEF-093).
fn process_status_text(
    p: &str,
    drift: Option<&kanbanr_core::library::Drift>,
    if_changed: bool,
) -> String {
    use std::fmt::Write as _;
    let mut out = String::new();
    let Some(drift) = drift else {
        if !if_changed {
            let _ = writeln!(
                out,
                "{p} uses no saved process (`kanbanr process list` shows them)"
            );
        }
        return out;
    };
    if !if_changed {
        let s = &drift.source;
        let version = if s.version == 0 {
            String::new()
        } else {
            format!(" v{}", s.version)
        };
        let _ = writeln!(
            out,
            "{p} uses {}{version} ({}){}",
            s.name,
            s.library.as_str(),
            if drift.is_current() { ", current" } else { "" }
        );
    }
    for m in drift.messages() {
        let _ = writeln!(out, "{m}");
    }
    out
}

/// `process status`, `diff` and `update` (FEAT-170): these read a project, so they need a board.
fn run_process_drift(cli: &Cli, client: &Backend, cmd: &ProcessCmd) -> anyhow::Result<()> {
    let p = require_project(cli)?;
    let project = get_project(client, &p)?;
    let drift = project_drift(client, &project)?;
    match cmd {
        ProcessCmd::Status { if_changed } => {
            if cli.json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&json!({
                        "source": project.config.process,
                        "drift": drift,
                        "messages": drift.as_ref().map(|d| d.messages()).unwrap_or_default(),
                    }))?
                );
                return Ok(());
            }
            print!("{}", process_status_text(&p, drift.as_ref(), *if_changed));
            Ok(())
        }
        ProcessCmd::Diff { name } => {
            let mine = kanbanr_core::config::WorkflowFile::from_config(&project.config);
            let (label, theirs) = match name {
                Some(n) => (n.clone(), resolve_process(cli, n)?.0),
                None => {
                    let source = project.config.process.as_ref().ok_or_else(|| {
                        anyhow::anyhow!(
                            "{p} uses no saved process; name one to compare with: \
                             `kanbanr process diff <name>`"
                        )
                    })?;
                    let file = current_copy(client, &project.config, source)?.ok_or_else(|| {
                        anyhow::anyhow!(
                            "'{}' is no longer in the {} library",
                            source.name,
                            source.library.as_str()
                        )
                    })?;
                    let label = match file.version() {
                        0 => source.name.clone(),
                        v => format!("{} v{v}", source.name),
                    };
                    (label, file)
                }
            };
            let lines = kanbanr_core::library::diff(&mine, &theirs);
            if cli.json {
                println!(
                    "{}",
                    json!({ "project": p, "process": label, "changes": lines })
                );
            } else if lines.is_empty() {
                println!("{p}'s workflow is the same as {label}");
            } else {
                println!("{p}'s workflow → {label}:");
                for l in &lines {
                    println!("  {l}");
                }
            }
            Ok(())
        }
        ProcessCmd::Update => {
            let source = project.config.process.clone().ok_or_else(|| {
                anyhow::anyhow!(
                    "{p} uses no saved process; adopt one with `kanbanr config workflow --preset <name>`"
                )
            })?;
            let file = current_copy(client, &project.config, &source)?.ok_or_else(|| {
                anyhow::anyhow!(
                    "'{}' is no longer in the {} library",
                    source.name,
                    source.library.as_str()
                )
            })?;
            if drift.as_ref().is_some_and(|d| d.is_current()) {
                println!("{p} already has {} as saved", source.name);
                return Ok(());
            }
            let in_use = kanbanr_core::Store::statuses_in_use(&project, &file.statuses);
            if let Some((status, n)) = in_use.first() {
                anyhow::bail!(
                    "{} would remove '{status}', which still holds {n} item(s) on {p} — move them, \
                     or rename the status with `kanbanr config rename-status`, then update",
                    source.name
                );
            }
            let new_source = file.source(&source.name, source.library);
            let resp = client.write(
                Method::Put,
                &format!("/projects/{p}/config/workflow"),
                Some(file.to_request(Some(&new_source))),
            )?;
            let version = match file.version() {
                0 => String::new(),
                v => format!(" v{v}"),
            };
            print_write(cli, &resp, format!("{p} now has {}{version}", source.name));
            print_release_warnings(cli, &serde_json::from_str::<Value>(&resp)?["warnings"]);
            Ok(())
        }
        _ => unreachable!("handled before the board is opened"),
    }
}

// ---- practice packs and the engineering baseline (FTR-033) -----------------------------------

/// The personal pack library's folder (`KANBANR_PROFILES_DIR`, else `~/.kanbanr/profiles`).
fn personal_profiles() -> Option<std::path::PathBuf> {
    kanbanr_core::profile::personal_dir(project::home_dir().as_deref())
}

/// A pack by name: the board's, then the personal one, then the built-in one (FTR-033).
fn resolve_pack(
    cli: &Cli,
    name: &str,
) -> anyhow::Result<(
    kanbanr_core::profile::ProfileFile,
    kanbanr_core::config::Library,
)> {
    let board = board_here(cli);
    Ok(kanbanr_core::profile::resolve(
        board.as_ref().map(Backend::store),
        name,
        personal_profiles().as_deref(),
    )?)
}

/// The current copy of a pack in the library a project took it from: `None` when it is gone.
fn pack_library_copy(
    client: &Backend,
    source: &kanbanr_core::profile::ProfileSource,
) -> anyhow::Result<Option<kanbanr_core::profile::ProfileFile>> {
    use kanbanr_core::config::Library;
    Ok(match source.library {
        Library::Board => client.store().board_profile(&source.name)?,
        Library::Personal => match personal_profiles() {
            Some(dir) => kanbanr_core::profile::get(&dir, &source.name)?,
            None => None,
        },
        Library::Builtin => kanbanr_core::profile::builtin(&source.name),
    })
}

/// Who a pack or baseline write is by: the data folder's identity, else the default author (core stamps a
/// session's write with it whatever it says).
fn pack_author(cli: &Cli) -> String {
    verdict_author(cli, None).unwrap_or_else(|_| "Claude".into())
}

/// Where the person accepts a revision: the Baseline page.
fn baseline_page(p: &str, id: Option<&str>) -> String {
    let base = format!("{}/p/{}/baseline", monitor_url(), urlencode_segment(p));
    match id {
        Some(id) => format!("{base}#{id}"),
        None => base,
    }
}

/// An answers file (or `-`): `item`, `note` and `answers`, read as a proposal (`option: <id>` is
/// a one-element `options`).
fn read_answers(src: &str) -> anyhow::Result<kanbanr_core::baseline::Proposal> {
    let text = read_process_text(src)?;
    kanbanr_core::yaml::from_str(&text)
        .map_err(|e| anyhow::anyhow!("{src} is not an answers file: {e}"))
}

/// `kanbanr profile list` (FTR-033).
fn run_profile_list(cli: &Cli) -> anyhow::Result<()> {
    let board = board_here(cli);
    let rows = kanbanr_core::profile::list(
        board.as_ref().map(Backend::store),
        personal_profiles().as_deref(),
    )?;
    if cli.json {
        println!("{}", serde_json::to_string_pretty(&rows)?);
        return Ok(());
    }
    for r in &rows {
        let library = match r.library.as_str() {
            "builtin" => "built-in",
            other => other,
        };
        let version = match r.version {
            Some(0) | None => String::new(),
            Some(v) => format!("v{v}"),
        };
        let mut note = String::new();
        if !r.used_by.is_empty() {
            note = format!("  (followed by {})", r.used_by.join(", "));
        }
        if r.shadowed_by_board == Some(true) {
            note.push_str("  (the board's copy is used)");
        }
        if r.not_here == Some(true) {
            note.push_str("  (someone's personal pack, not in your library)");
        }
        let about = r.description.as_deref().unwrap_or("");
        println!(
            "{:<14} {:<9} {:<4} {}{}",
            r.name, library, version, about, note
        );
    }
    Ok(())
}

/// `kanbanr profile show <name>` (FTR-033).
fn run_profile_show(cli: &Cli, name: &str) -> anyhow::Result<()> {
    let (file, library) = resolve_pack(cli, name)?;
    if cli.json {
        println!(
            "{}",
            serde_json::to_string_pretty(&json!({
                "name": name, "library": library, "version": file.version(),
                "rev": file.content_rev(), "file": file,
            }))?
        );
        return Ok(());
    }
    println!("# {name} v{} ({})\n", file.version(), library.as_str());
    println!("```yaml\n{}```", file.to_yaml()?);
    Ok(())
}

/// `kanbanr profile check <file|-|name>` (FTR-033): the board's validator, run alone.
fn run_profile_check(cli: &Cli, source: &str) -> anyhow::Result<()> {
    use kanbanr_core::profile::{Asks, ProfileFile};
    let (label, file): (String, ProfileFile) =
        if source == "-" || std::path::Path::new(source).is_file() {
            let text = read_process_text(source)?;
            let label = if source == "-" { "the draft" } else { source };
            let file = ProfileFile::from_yaml(&text)
                .map_err(|e| anyhow::anyhow!("{label} is not a pack file: {e}"))?;
            (label.to_string(), file)
        } else {
            (source.to_string(), resolve_pack(cli, source)?.0)
        };
    let board = board_here(cli);
    let problems: Vec<String> = file
        .problems_in(
            board.as_ref().map(Backend::store),
            personal_profiles().as_deref(),
        )
        .iter()
        .map(|e| e.to_string())
        .collect();
    let warnings = file.warnings();
    let areas = file.areas.len();
    let at_setup = file.areas.iter().filter(|a| a.asks == Asks::Setup).count();
    let options: usize = file.areas.iter().map(|a| a.options.len()).sum();
    if cli.json {
        println!(
            "{}",
            serde_json::to_string_pretty(&json!({
                "source": label, "ok": problems.is_empty(), "problems": problems,
                "warnings": warnings, "areas": areas, "at_setup": at_setup, "options": options,
            }))?
        );
    } else if problems.is_empty() {
        println!("{label}: checks clean: {areas} areas ({at_setup} at setup), {options} options");
        for w in &warnings {
            println!("warning: {w}");
        }
    } else {
        eprintln!("{label}: {} problem(s)", problems.len());
        for problem in &problems {
            eprintln!("  - {problem}");
        }
        for w in &warnings {
            eprintln!("warning: {w}");
        }
    }
    if problems.is_empty() {
        Ok(())
    } else {
        Err(anyhow::anyhow!(
            "{label} would be refused; nothing was changed"
        ))
    }
}

/// `kanbanr profile save <name>` (FTR-033): from a file, or this project's applied copy.
fn run_profile_save(
    cli: &Cli,
    name: &str,
    from_file: Option<&str>,
    personal: bool,
    description: Option<String>,
) -> anyhow::Result<()> {
    use kanbanr_core::profile::ProfileFile;
    let board = board_here(cli);
    let file: ProfileFile = match from_file {
        Some(src) => ProfileFile::from_yaml(&read_process_text(src)?)
            .map_err(|e| anyhow::anyhow!("{src} is not a pack file: {e}"))?,
        None => {
            let client = board.as_ref().ok_or_else(|| {
                anyhow::anyhow!("no board here to take a project's pack from; pass --from-file")
            })?;
            let p = require_project(cli)?;
            kanbanr_core::baseline::applied_pack(client.store(), &p, name)?.ok_or_else(|| {
                anyhow::anyhow!(
                    "{p} has no applied copy of pack '{name}' to save; pass --from-file"
                )
            })?
        }
    };
    let (saved, before, place) = if personal {
        let dir = personal_profiles()
            .ok_or_else(|| anyhow::anyhow!("no home folder to keep a personal pack in"))?;
        let before = kanbanr_core::profile::get(&dir, name)?;
        let saved = kanbanr_core::profile::save(&dir, name, file, description)?;
        (
            saved,
            before,
            format!("your personal library ({})", dir.display()),
        )
    } else {
        let client = board.as_ref().ok_or_else(|| {
            anyhow::anyhow!(
                "no kanbanr board here to save '{name}' to; save it to your personal library \
                 with --personal, or run this where the board is"
            )
        })?;
        let before = client.store().board_profile(name).ok().flatten();
        let resp = client.write(
            Method::Put,
            &format!("/profiles/{}", urlencode_segment(name)),
            Some(json!({ "file": file, "description": description })),
        )?;
        let saved: ProfileFile = serde_json::from_str(&resp)?;
        (saved, before, "the board".to_string())
    };
    let unchanged = before.as_ref() == Some(&saved);
    if cli.json {
        println!(
            "{}",
            json!({ "name": name, "version": saved.version(), "rev": saved.content_rev(),
                    "personal": personal, "changed": !unchanged })
        );
        return Ok(());
    }
    if unchanged {
        println!(
            "{name} v{} is already saved to {place}, unchanged",
            saved.version()
        );
    } else {
        println!("saved pack {name} v{} to {place}", saved.version());
        println!(
            "A project that follows it sees the change in `kanbanr profile status`; it adopts it \
             only with `kanbanr profile update {name}`."
        );
    }
    Ok(())
}

/// The packs `profile diff` and `profile update` act on: the one named, or every one followed.
fn packs_named(
    p: &str,
    b: &kanbanr_core::baseline::Baseline,
    name: Option<&str>,
) -> anyhow::Result<Vec<kanbanr_core::profile::ProfileSource>> {
    let followed: Vec<_> = b
        .packs
        .iter()
        .filter(|r| r.removed.is_none())
        .map(|r| r.source.clone())
        .collect();
    match name {
        None => Ok(followed),
        Some(n) => match followed.into_iter().find(|s| s.name == n) {
            Some(s) => Ok(vec![s]),
            None => anyhow::bail!(
                "{p} does not follow pack '{n}': `kanbanr profile status` lists the packs it \
                 follows, `kanbanr profile add {n}` follows it"
            ),
        },
    }
}

/// `kanbanr profile add|remove|ask|status|diff|update` (FTR-033): these read a project.
fn run_profile(cli: &Cli, client: &Backend, cmd: &ProfileCmd) -> anyhow::Result<()> {
    use kanbanr_core::baseline;
    use kanbanr_core::config::Library;
    use kanbanr_core::profile::{self, Asks};
    let p = require_project(cli)?;
    let store = client.store();
    match cmd {
        ProfileCmd::Add { name } => {
            let (file, library) = resolve_pack(cli, name)?;
            let mut body = json!({ "name": name, "by": pack_author(cli) });
            // The daemon cannot see a personal library: the pack travels whole (as a process).
            if library == Library::Personal {
                body["file"] = serde_json::to_value(&file)?;
            }
            let resp = client.write(
                Method::Post,
                &format!("/projects/{p}/baseline/packs"),
                Some(body),
            )?;
            print_pack_change(cli, &p, &resp, false)
        }
        ProfileCmd::Remove { name } => {
            let resp = client.write(
                Method::Delete,
                &format!("/projects/{p}/baseline/packs/{}", urlencode_segment(name)),
                Some(json!({ "by": pack_author(cli) })),
            )?;
            if cli.json {
                println!("{}", pretty(&resp));
                return Ok(());
            }
            let v: Value = serde_json::from_str(&resp)?;
            println!(
                "{p} no longer follows pack {name}: its entries stay and come back if it is added \
                 again (answers kept: {})",
                v["answers_kept"].as_u64().unwrap_or(0)
            );
            Ok(())
        }
        ProfileCmd::Ask {
            at,
            item,
            answers,
            explain,
        } => {
            let b = baseline::load(store, &p)?;
            let mut packs = baseline::followed_packs(store, &p, &b)?;
            let at = match at.as_deref() {
                None if item.is_some() => Asks::FirstNeed,
                None | Some("setup") => Asks::Setup,
                Some("first_need" | "first-need") => Asks::FirstNeed,
                Some(other) => {
                    anyhow::bail!("--at takes `setup` or `first_need`, not '{other}'")
                }
            };
            // Setup follows the built-in core without a question when no pack is chosen yet.
            if packs.is_empty() && at == Asks::Setup {
                let (file, library) = resolve_pack(cli, "core")?;
                packs.push((file.source("core", library), file));
            }
            let facts = kanbanr_core::facts::load(store, &p)?;
            let root = code_repo().or_else(|| std::env::current_dir().ok());
            if let Some(area) = explain {
                let explained = profile::explain(&packs, area, facts.as_ref(), root.as_deref())?;
                println!("{}", serde_json::to_string_pretty(&explained)?);
                return Ok(());
            }
            let given = match answers {
                Some(src) => read_answers(src)?.answers,
                None => Vec::new(),
            };
            let design = match item {
                Some(code) => {
                    Some(baseline::design_text(&store.feature_spec(&p, code)?).to_string())
                }
                None => None,
            };
            let asked = profile::ask(
                &packs,
                &b,
                &given,
                at,
                root.as_deref(),
                facts.as_ref(),
                design.as_deref(),
                item.as_deref().unwrap_or(""),
            );
            println!("{}", serde_json::to_string_pretty(&asked)?);
            Ok(())
        }
        ProfileCmd::Status { if_changed } => {
            let status = baseline::profile_status(store, &p, personal_profiles().as_deref())?;
            if cli.json {
                println!("{}", serde_json::to_string_pretty(&status)?);
                return Ok(());
            }
            if status.packs.is_empty() && !*if_changed {
                println!(
                    "{p} follows no practice pack (`kanbanr profile list` shows them, \
                     `kanbanr profile add <pack>` follows one)"
                );
            }
            for s in &status.packs {
                if !*if_changed {
                    let state = if s.removed {
                        ", removed"
                    } else if s.drift.as_ref().is_some_and(|d| d.is_current()) {
                        ", current"
                    } else {
                        ""
                    };
                    println!(
                        "{p} follows {} v{} ({}){state}",
                        s.name,
                        s.version,
                        s.library.as_str()
                    );
                }
                for m in &s.messages {
                    println!("{m}");
                }
            }
            Ok(())
        }
        ProfileCmd::Diff { name } => {
            let b = baseline::load(store, &p)?;
            let mut rows = Vec::new();
            for source in packs_named(&p, &b, name.as_deref())? {
                let applied = baseline::applied_pack(store, &p, &source.name)?;
                let current = pack_library_copy(client, &source)?;
                let changes = match (&applied, &current) {
                    (Some(a), Some(c)) => profile::diff(a, c),
                    _ => Vec::new(),
                };
                rows.push(json!({
                    "pack": source.name, "library": source.library,
                    "applied": source.version,
                    "current": current.as_ref().map(|c| c.version()),
                    "gone": current.is_none(), "changes": changes,
                }));
            }
            if cli.json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&json!({ "project": p, "packs": rows }))?
                );
                return Ok(());
            }
            if rows.is_empty() {
                println!("{p} follows no practice pack");
            }
            for r in &rows {
                let n = r["pack"].as_str().unwrap_or("");
                let changes = r["changes"].as_array().cloned().unwrap_or_default();
                if r["gone"] == true {
                    println!(
                        "{n} is no longer in the {} library: save it again with `kanbanr \
                         profile save {n}`",
                        r["library"].as_str().unwrap_or("")
                    );
                } else if changes.is_empty() {
                    println!(
                        "{n}: the applied copy is the same as its library's v{}",
                        r["current"]
                    );
                } else {
                    println!("{n} v{} → v{}:", r["applied"], r["current"]);
                    for c in &changes {
                        println!("  {}", c.as_str().unwrap_or(""));
                    }
                }
            }
            Ok(())
        }
        ProfileCmd::Update { name, dry_run } => {
            let b = baseline::load(store, &p)?;
            let targets = packs_named(&p, &b, name.as_deref())?;
            if targets.is_empty() {
                println!("{p} follows no practice pack: nothing to update");
                return Ok(());
            }
            for source in targets {
                let current = pack_library_copy(client, &source)?.ok_or_else(|| {
                    anyhow::anyhow!(
                        "pack '{}' is no longer in the {} library: save it again with \
                         `kanbanr profile save {}`",
                        source.name,
                        source.library.as_str(),
                        source.name
                    )
                })?;
                if current.content_rev() == source.rev {
                    if !cli.json {
                        println!("{p} already follows {} as saved", source.name);
                    }
                    continue;
                }
                let mut body = json!({ "name": source.name, "by": pack_author(cli) });
                if source.library == Library::Personal {
                    body["file"] = serde_json::to_value(&current)?;
                }
                let path = format!("/projects/{p}/baseline/packs");
                let resp = if *dry_run {
                    body["dry_run"] = json!(true);
                    client.preview(Method::Post, &path, Some(body))?
                } else {
                    client.write(Method::Post, &path, Some(body))?
                };
                print_pack_change(cli, &p, &resp, *dry_run)?;
            }
            Ok(())
        }
        ProfileCmd::List
        | ProfileCmd::Show { .. }
        | ProfileCmd::Check { .. }
        | ProfileCmd::Save { .. } => unreachable!("handled before the board is opened"),
    }
}

/// What adding or updating a pack did: the diff it applied and the answers kept.
fn print_pack_change(cli: &Cli, p: &str, resp: &str, dry_run: bool) -> anyhow::Result<()> {
    if cli.json {
        println!("{}", pretty(resp));
        return Ok(());
    }
    let v: Value = serde_json::from_str(resp)?;
    let pack = &v["pack"];
    let name = pack["name"].as_str().unwrap_or("");
    let version = pack["version"].as_u64().unwrap_or(0);
    let library = pack["library"].as_str().unwrap_or("");
    let verb = match (v["updated"].as_bool() == Some(true), dry_run) {
        (true, false) => "now follows",
        (false, false) => "follows",
        (true, true) => "would update to",
        (false, true) => "would follow",
    };
    println!("{p} {verb} {name} v{version} ({library})");
    for line in v["diff"].as_array().into_iter().flatten() {
        println!("  {}", line.as_str().unwrap_or(""));
    }
    println!("answers kept: {}", v["answers_kept"].as_u64().unwrap_or(0));
    if dry_run {
        println!("(dry run: nothing changed)");
    }
    Ok(())
}

/// `kanbanr baseline show|propose|accept|withdraw` (FTR-033).
/// Who carries out or declines a planning decision (FTR-049): the default author in a Claude Code session, else
/// the board's identity, as the person carrying out their own decision in a terminal (R-9).
fn planning_by(cli: &Cli) -> anyhow::Result<String> {
    if kanbanr_core::Origin::of_cli() == kanbanr_core::Origin::Conversation {
        return Ok("Claude".into());
    }
    verdict_author(cli, None)
}

/// A plan command's body: its items, and with `--decision` the decision it carries out and who
/// carries it out (FTR-049). Core stamps the origin.
fn plan_body(cli: &Cli, items: &[String], decision: Option<&str>) -> anyhow::Result<Value> {
    Ok(match decision {
        Some(d) => json!({ "items": items, "decision": d, "by": planning_by(cli)? }),
        None => json!({ "items": items }),
    })
}

/// What a plan command's line adds when it carried out a decision.
fn carried_note(decision: Option<&str>) -> String {
    decision
        .map(|d| format!(", carrying out {d}"))
        .unwrap_or_default()
}

/// A decision's `at`, RFC 3339 in UTC, as `16 Nov 14:02`; anything else as it is.
fn planning_when(at: &str) -> String {
    let (date, time) = at.split_once('T').unwrap_or((at, ""));
    let day = plan_date(date);
    let day = day.rsplit_once(' ').map(|(d, _)| d).unwrap_or(&day);
    match time.get(..5) {
        Some(hm) => format!("{day} {hm}"),
        None => day.to_string(),
    }
}

fn planning_items(d: &Value) -> Vec<String> {
    d["items"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(String::from)
        .collect()
}

/// Where a decision puts its items, in words: `into SP-004`, or `out of their sprint`.
fn planning_where(d: &Value) -> String {
    match d["action"].as_str().unwrap_or_default() {
        "out-of-sprint" => "out of their sprint".to_string(),
        _ => format!("into {}", d["target"].as_str().unwrap_or_default()),
    }
}

/// The plan command that carries out decision `d`, naming it.
fn planning_command(d: &Value) -> String {
    let (id, target) = (
        d["id"].as_str().unwrap_or_default(),
        d["target"].as_str().unwrap_or_default(),
    );
    let items = planning_items(d).join(" ");
    match d["action"].as_str().unwrap_or_default() {
        "into-sprint" => format!("kanbanr sprint plan {target} {items} --decision {id}"),
        "into-release" => format!("kanbanr release plan {target} {items} --decision {id}"),
        _ => format!("kanbanr sprint unplan {items} --decision {id}"),
    }
}

/// One line for a decision view: `PD-3 pending: into-sprint SP-004 FTR-044, DEF-076 (by Ada,
/// 16 Nov 14:02, monitor)`.
fn planning_line(v: &Value) -> String {
    let d = &v["decision"];
    let target = d["target"].as_str().unwrap_or_default();
    let mut who = vec![format!("by {}", d["by"].as_str().unwrap_or_default())];
    who.push(planning_when(d["at"].as_str().unwrap_or_default()));
    if let Some(o) = d["origin"].as_str().filter(|o| !o.is_empty()) {
        who.push(o.to_string());
    }
    format!(
        "{} {}: {}{} {} ({})",
        d["id"].as_str().unwrap_or_default(),
        v["state"].as_str().unwrap_or_default(),
        d["action"].as_str().unwrap_or_default(),
        if target.is_empty() {
            String::new()
        } else {
            format!(" {target}")
        },
        planning_items(d).join(", "),
        who.join(", ")
    )
}

/// What `board` says about the person's planning decisions no one has carried out or declined
/// yet (FTR-049): one line, only when there are some. Nothing when they cannot be read.
fn planning_waiting_line(client: &Backend, p: &str) -> Option<String> {
    let v: Value = client
        .get(&format!("/projects/{p}/planning?state=pending"))
        .ok()
        .and_then(|r| serde_json::from_str(&r).ok())?;
    let each: Vec<String> = v
        .as_array()?
        .iter()
        .map(|view| {
            let d = &view["decision"];
            format!(
                "{} ({}: {})",
                d["id"].as_str().unwrap_or_default(),
                planning_where(d),
                planning_items(d).join(", ")
            )
        })
        .collect();
    if each.is_empty() {
        return None;
    }
    Some(format!(
        "Planning decisions waiting for the agent: {}. Check each with `kanbanr planning check`, then \
         carry it out or decline it.",
        each.join(", ")
    ))
}

/// The view of decision `id`, from the list.
fn planning_view(client: &Backend, p: &str, id: &str) -> anyhow::Result<Value> {
    let all: Value = serde_json::from_str(&client.get(&format!("/projects/{p}/planning"))?)?;
    all.as_array()
        .into_iter()
        .flatten()
        .find(|v| v["decision"]["id"] == id)
        .cloned()
        .ok_or_else(|| anyhow::anyhow!("there is no planning decision {id}"))
}

fn run_planning(cli: &Cli, client: &Backend, cmd: &PlanningCmd) -> anyhow::Result<()> {
    let p = require_project(cli)?;
    let base = format!("/projects/{p}/planning");
    match cmd {
        PlanningCmd::List { state } => {
            let path = match state {
                Some(s) => format!("{base}?state={s}"),
                None => base.clone(),
            };
            let resp = client.get(&path)?;
            if cli.json {
                println!("{}", pretty(&resp));
                return Ok(());
            }
            let v: Value = serde_json::from_str(&resp)?;
            let views = v.as_array().cloned().unwrap_or_default();
            if views.is_empty() {
                println!("(no planning decisions)");
            }
            for view in &views {
                println!("{}", planning_line(view));
            }
            Ok(())
        }
        PlanningCmd::Show { id } => {
            let view = planning_view(client, &p, id)?;
            if cli.json {
                println!("{}", serde_json::to_string_pretty(&view)?);
                return Ok(());
            }
            println!("{}", planning_line(&view));
            let d = &view["decision"];
            if let Some(note) = d["note"].as_str().filter(|n| !n.is_empty()) {
                println!("note: {note}");
            }
            let o = &view["outcome"];
            if o.is_object() {
                println!(
                    "{} by {}, {}{}",
                    o["outcome"].as_str().unwrap_or_default(),
                    o["by"].as_str().unwrap_or_default(),
                    planning_when(o["at"].as_str().unwrap_or_default()),
                    o["origin"]
                        .as_str()
                        .filter(|s| !s.is_empty())
                        .map(|s| format!(", {s}"))
                        .unwrap_or_default()
                );
                if let Some(r) = o["reason"].as_str().filter(|r| !r.is_empty()) {
                    println!("reason: {r}");
                }
                if o["nearest"].is_object() {
                    println!(
                        "nearest valid move: {} {}",
                        o["nearest"]["action"].as_str().unwrap_or_default(),
                        o["nearest"]["target"].as_str().unwrap_or_default()
                    );
                }
            } else {
                println!(
                    "pending: check it with `kanbanr planning check {id}`, then carry it out \
                     with `{}` or decline it",
                    planning_command(d)
                );
            }
            Ok(())
        }
        PlanningCmd::Check { id } => {
            let resp = client.get(&format!("{base}/{id}/check"))?;
            if cli.json {
                println!("{}", pretty(&resp));
                return Ok(());
            }
            let a: Value = serde_json::from_str(&resp)?;
            let view = planning_view(client, &p, id)?;
            println!("{}", planning_line(&view));
            let list = |k: &str| -> Vec<String> {
                a[k].as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .map(String::from)
                    .collect()
            };
            let (problems, warnings) = (list("problems"), list("warnings"));
            for x in &problems {
                println!("problem: {x}");
            }
            for x in &warnings {
                println!("warning: {x}");
            }
            let nearest = a["nearest"].is_object().then(|| {
                let (action, target) = (
                    a["nearest"]["action"].as_str().unwrap_or_default(),
                    a["nearest"]["target"].as_str().unwrap_or_default(),
                );
                if target.is_empty() {
                    action.to_string()
                } else {
                    format!("{action}:{target}")
                }
            });
            if let Some(n) = &nearest {
                println!("nearest valid move: {n}");
            }
            if let Some(first) = problems.first() {
                println!(
                    "decline it: kanbanr planning decline {id} --reason \"{first}\"{}",
                    nearest
                        .map(|n| format!(" --nearest {n}"))
                        .unwrap_or_default()
                );
            } else {
                println!(
                    "{}carry it out: {}",
                    if warnings.is_empty() {
                        ""
                    } else {
                        "judge the warnings; if it holds, "
                    },
                    planning_command(&view["decision"])
                );
            }
            Ok(())
        }
        PlanningCmd::Decline {
            id,
            reason,
            nearest,
        } => {
            let nearest = nearest.as_deref().map(|n| {
                let (action, target) = n.split_once(':').unwrap_or((n, ""));
                json!({ "action": action.trim(), "target": target.trim() })
            });
            let mut body = json!({ "by": planning_by(cli)?, "reason": reason });
            if let Some(n) = nearest {
                body["nearest"] = n;
            }
            let resp = client.write(Method::Post, &format!("{base}/{id}/decline"), Some(body))?;
            print_write(cli, &resp, format!("declined {id}: {reason}"));
            Ok(())
        }
    }
}

fn run_baseline(cli: &Cli, client: &Backend, cmd: &BaselineCmd) -> anyhow::Result<()> {
    let p = require_project(cli)?;
    let base = format!("/projects/{p}/baseline");
    match cmd {
        BaselineCmd::Show => {
            let resp = client.get(&base)?;
            if cli.json {
                println!("{}", pretty(&resp));
                return Ok(());
            }
            print!("{}", baseline_text(&p, &serde_json::from_str(&resp)?));
            Ok(())
        }
        BaselineCmd::Propose {
            answers,
            item,
            note,
        } => {
            let mut proposal = read_answers(answers)?;
            if let Some(item) = item {
                proposal.item = item.clone();
            }
            if let Some(note) = note {
                proposal.note = note.clone();
            }
            let mut body = serde_json::to_value(&proposal)?;
            body["by"] = json!(pack_author(cli));
            let resp = client.write(Method::Post, &format!("{base}/revisions"), Some(body))?;
            if cli.json {
                println!("{}", pretty(&resp));
                return Ok(());
            }
            let v: Value = serde_json::from_str(&resp)?;
            let id = v["id"].as_str().unwrap_or("");
            for e in v["entries"].as_array().into_iter().flatten() {
                let kind = e["kind"].as_str().unwrap_or("");
                let adr = if kind == "constraint" {
                    " (ADR on acceptance)"
                } else {
                    ""
                };
                println!(
                    "{} {kind}: {}{adr}",
                    e["id"].as_str().unwrap_or(""),
                    e["text"].as_str().unwrap_or("")
                );
            }
            for g in v["stage_gates"].as_array().into_iter().flatten() {
                println!(
                    "on acceptance, stage {} requires a passed `{}` result",
                    g[0].as_str().unwrap_or(""),
                    g[1].as_str().unwrap_or("")
                );
            }
            for w in v["warnings"].as_array().into_iter().flatten() {
                println!("warning: {}", w.as_str().unwrap_or(""));
            }
            println!(
                "{id} waits on the Baseline page: {}",
                baseline_page(&p, Some(id))
            );
            Ok(())
        }
        BaselineCmd::Accept { id, rev } => {
            // Accepted as it stands now, unless the rev seen is given: the one the view shows.
            let rev = match rev {
                Some(r) => r.clone(),
                None => {
                    let view: Value = serde_json::from_str(&client.get(&base)?)?;
                    view["revisions"]
                        .as_array()
                        .and_then(|a| a.iter().find(|r| r["id"] == id.as_str()))
                        .and_then(|r| r["rev"].as_str().map(String::from))
                        .ok_or_else(|| anyhow::anyhow!("there is no baseline revision {id}"))?
                }
            };
            let who = verdict_author(cli, None)?;
            let resp = client.write(
                Method::Post,
                &format!("{base}/revisions/{}/accept", urlencode_segment(id)),
                Some(json!({ "rev": rev, "by": who })),
            )?;
            if cli.json {
                println!("{}", pretty(&resp));
                return Ok(());
            }
            let v: Value = serde_json::from_str(&resp)?;
            let entries = v["entries"].as_array().cloned().unwrap_or_default();
            println!("{id} accepted by {who}: {} entries in force", entries.len());
            for e in &entries {
                if let Some(adr) = e["adr"].as_str().filter(|a| !a.is_empty()) {
                    println!("  {} recorded as {adr}", e["id"].as_str().unwrap_or(""));
                }
            }
            for g in v["stage_gates"].as_array().into_iter().flatten() {
                println!(
                    "  stage {} now requires a passed `{}` result",
                    g[0].as_str().unwrap_or(""),
                    g[1].as_str().unwrap_or("")
                );
            }
            for w in v["warnings"].as_array().into_iter().flatten() {
                println!("warning: {}", w.as_str().unwrap_or(""));
            }
            Ok(())
        }
        BaselineCmd::Withdraw { id, reason } => {
            let resp = client.write(
                Method::Post,
                &format!("{base}/revisions/{}/withdraw", urlencode_segment(id)),
                Some(json!({ "reason": reason, "by": pack_author(cli) })),
            )?;
            print_write(cli, &resp, format!("{id} withdrawn: {reason}"));
            Ok(())
        }
    }
}

/// `kanbanr baseline show` as text: the packs, the areas by status with their entries, the
/// revisions, and the charter's constraints.
fn baseline_text(p: &str, v: &Value) -> String {
    use std::fmt::Write as _;
    let mut out = String::new();
    let list = |key: &str| v[key].as_array().cloned().unwrap_or_default();
    let s = |x: &Value| x.as_str().unwrap_or("").to_string();
    let packs = list("packs");
    if packs.is_empty() {
        let _ = writeln!(
            out,
            "{p} follows no practice pack (`kanbanr profile add <pack>`, or ask setup's areas \
             with `kanbanr profile ask --json`)"
        );
    } else {
        let _ = writeln!(out, "Packs:");
    }
    for pk in &packs {
        let removed = if pk["removed"].is_object() {
            ", removed"
        } else {
            ""
        };
        let _ = writeln!(
            out,
            "  {} v{} ({}){removed}",
            s(&pk["name"]),
            pk["version"].as_u64().unwrap_or(0),
            s(&pk["library"])
        );
        for m in pk["messages"].as_array().into_iter().flatten() {
            let _ = writeln!(out, "    {}", s(m));
        }
    }
    let areas = list("areas");
    if !areas.is_empty() {
        let _ = writeln!(out, "Areas:");
    }
    for a in &areas {
        let status = s(&a["status"]);
        let chosen: Vec<String> = a["options"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|o| match o.as_str() {
                Some(id) => id.to_string(),
                None => s(&o["option"]),
            })
            .collect();
        let mut line = format!("  {} ({}): {status}", s(&a["id"]), s(&a["pack"]));
        if !chosen.is_empty() {
            let _ = write!(line, ": {}", chosen.join(", "));
        }
        if !s(&a["reason"]).is_empty() {
            let _ = write!(line, " — {}", s(&a["reason"]));
        }
        let _ = writeln!(out, "{line}");
        for e in a["entries"].as_array().into_iter().flatten() {
            let mut line = format!("    {} {}: {}", s(&e["id"]), s(&e["kind"]), s(&e["text"]));
            if !s(&e["adr"]).is_empty() {
                let _ = write!(line, " ({})", s(&e["adr"]));
            }
            if e["in_force"] != true {
                line.push_str(" [not in force]");
            }
            if e["pack_removed"] == true {
                line.push_str(" [pack removed]");
            }
            if e["not_accepted_through_kanbanr"] == true {
                line.push_str(" [not accepted through kanbanr]");
            }
            let _ = writeln!(out, "{line}");
        }
    }
    let revisions = list("revisions");
    if !revisions.is_empty() {
        let _ = writeln!(out, "Revisions:");
    }
    for r in &revisions {
        let id = s(&r["id"]);
        let item = if s(&r["item"]).is_empty() {
            "setup".to_string()
        } else {
            s(&r["item"])
        };
        let n = r["entries"].as_array().map_or(0, Vec::len);
        let _ = writeln!(out, "  {id} {} ({item}): {n} entries", s(&r["state"]));
        if s(&r["state"]) == "proposed" {
            let _ = writeln!(
                out,
                "    the person accepts it on the Baseline page: {}",
                baseline_page(p, Some(&id))
            );
        }
    }
    let charter = list("charter_constraints");
    if !charter.is_empty() {
        let _ = writeln!(out, "Also in the charter:");
        for c in &charter {
            let _ = writeln!(out, "  {}", s(c));
        }
    }
    out
}

/// `kanbanr build …` (FTR-062).
fn run_build(cli: &Cli, cmd: &BuildCmd) -> anyhow::Result<()> {
    let store = kanbanr_core::Store::new(project::resolve_data_dir(cli.data_dir.as_deref()));
    let p = project::resolve_project(cli.project.as_deref()).unwrap_or_default();
    let cwd = std::env::current_dir()?;
    let ms = |ms: u64| format!("{:.1} s", ms as f64 / 1000.0);
    match cmd {
        BuildCmd::Run { task, kind, cmd } => {
            let req = buildrun::RunRequest {
                cmd: cmd.clone(),
                task: task.clone(),
                kind: kind.clone(),
                tier: None,
            };
            let code = buildrun::run(&store, &p, &cwd, &req)?;
            if code != 0 {
                std::process::exit(code);
            }
            Ok(())
        }
        BuildCmd::Status => {
            let s = buildrun::status(&store, &p, &cwd)?;
            if cli.json {
                println!("{}", serde_json::to_string_pretty(&s)?);
                return Ok(());
            }
            let e = &s.effective;
            println!(
                "{} build slots × {} jobs ({} vCPUs kept free); state in {}",
                e.slots, e.jobs, e.reserve_cpus, s.machine_dir
            );
            for slot in &s.slots {
                let who = match (&slot.holder, slot.busy) {
                    (_, false) => "free".to_string(),
                    (None, true) => "busy".to_string(),
                    (Some(h), true) => format!(
                        "busy: {} {}{} since {} (pid {})",
                        h.worktree,
                        h.task
                            .as_deref()
                            .map(|t| format!("{t} "))
                            .unwrap_or_default(),
                        h.cmd.join(" "),
                        h.since,
                        h.pid
                    ),
                };
                println!("  slot {}: {who}", slot.slot);
            }
            if s.waiting.is_empty() {
                println!("no builds waiting");
            } else {
                println!("waiting, in the order they take a slot:");
                for w in &s.waiting {
                    let what = w
                        .holder
                        .as_ref()
                        .map(|h| {
                            format!(
                                "{} {}{}",
                                h.worktree,
                                h.task
                                    .as_deref()
                                    .map(|t| format!("{t} "))
                                    .unwrap_or_default(),
                                h.cmd.join(" ")
                            )
                        })
                        .unwrap_or_else(|| w.ticket.clone());
                    println!("  [{}] {what}", w.priority);
                }
            }
            for w in &s.waits {
                println!("{w}");
            }
            for l in buildrun::cache_lines(&s.cache) {
                println!("{l}");
            }
            Ok(())
        }
        BuildCmd::Log { task, since } => {
            let rows = buildrun::log(&cwd, task.as_deref(), since.as_deref().unwrap_or(""));
            if cli.json {
                println!("{}", serde_json::to_string_pretty(&rows)?);
                return Ok(());
            }
            if rows.is_empty() {
                println!("no builds recorded");
            }
            for r in &rows {
                println!(
                    "{}  {:<5} {:<18} slot {}  waited {}  ran {}  exit {}  {}",
                    r.at,
                    r.kind,
                    r.task.as_deref().unwrap_or("-"),
                    r.slot,
                    ms(r.queued_ms),
                    ms(r.run_ms),
                    r.exit,
                    r.cmd.join(" ")
                );
            }
            Ok(())
        }
        BuildCmd::Stats { since } => {
            let rows = buildrun::log(&cwd, None, since.as_deref().unwrap_or(""));
            let st = buildrun::stats(&rows);
            if cli.json {
                println!("{}", serde_json::to_string_pretty(&st)?);
                return Ok(());
            }
            println!(
                "{} runs, {} red; waited p50 {}, p90 {}",
                st.runs,
                st.red,
                ms(st.wait_p50_ms),
                ms(st.wait_p90_ms)
            );
            for k in &st.kinds {
                println!(
                    "  {:<6} {} runs, ran p50 {}, {} red",
                    k.kind,
                    k.runs,
                    ms(k.run_p50_ms),
                    k.red
                );
            }
            Ok(())
        }
        BuildCmd::Affected { tier, base } => {
            let tier = kanbanr_core::buildplan::Tier::parse(tier)
                .unwrap_or(kanbanr_core::buildplan::Tier::Task);
            let v = buildrun::affected_here(&store, &p, &cwd, tier, base.as_deref())?;
            if cli.json {
                println!("{}", serde_json::to_string_pretty(&v)?);
                return Ok(());
            }
            let a = &v.affected;
            println!("{} checks against {}: {}", tier.as_str(), v.base, a.reason);
            for c in &a.checks {
                println!("  {:<7} {}$ {}", c.name, c.dir, c.argv.join(" "));
            }
            Ok(())
        }
        BuildCmd::Check { tier, base } => {
            let tier = kanbanr_core::buildplan::Tier::parse(tier)
                .unwrap_or(kanbanr_core::buildplan::Tier::Task);
            let code = buildrun::check(&store, &p, &cwd, tier, base.as_deref())?;
            if code != 0 {
                std::process::exit(code);
            }
            Ok(())
        }
        BuildCmd::Web { force } => {
            let dist = buildrun::web(&store, &p, &cwd, *force)?;
            if cli.json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&serde_json::json!({ "dist": dist }))?
                );
            } else {
                println!("{}", dist.display());
            }
            Ok(())
        }
        BuildCmd::Queue(q) => match q {
            QueueCmd::Add { target } => {
                let e = mergequeue::add(&store, &p, &cwd, target)?;
                if cli.json {
                    println!("{}", serde_json::to_string_pretty(&e)?);
                } else {
                    println!(
                        "{} queued: {} into {} (priority {})",
                        e.id, e.branch, e.into, e.priority
                    );
                }
                Ok(())
            }
            QueueCmd::List => {
                let entries = mergequeue::list(&cwd);
                if cli.json {
                    println!("{}", serde_json::to_string_pretty(&entries)?);
                    return Ok(());
                }
                if entries.is_empty() {
                    println!("the merge queue is empty");
                }
                for e in &entries {
                    let why = if e.reason.is_empty() {
                        String::new()
                    } else {
                        format!(": {}", e.reason)
                    };
                    println!(
                        "{:<6} {:<9} {} → {} (priority {}){why}",
                        e.id,
                        format!("{:?}", e.state),
                        e.branch,
                        e.into,
                        e.priority
                    );
                }
                Ok(())
            }
            QueueCmd::Run { once } => mergequeue::run(&store, &p, &cwd, *once),
            QueueCmd::Remove { id } => {
                mergequeue::remove(&cwd, id)?;
                println!("{id} removed from the merge queue");
                Ok(())
            }
        },
        BuildCmd::Bench { scenario } => {
            let rows = buildrun::bench(&store, &p, &cwd, scenario)?;
            if cli.json {
                println!("{}", serde_json::to_string_pretty(&rows)?);
                return Ok(());
            }
            for r in &rows {
                let cache = match (r.cache_hits, r.cache_misses) {
                    (Some(h), Some(m)) => format!("  cache {h} hits, {m} misses"),
                    _ => String::new(),
                };
                println!(
                    "{:<14} waited {:>8}  ran {:>8}  exit {}{cache}  {}",
                    r.note.split(';').next().unwrap_or(""),
                    ms(r.queued_ms),
                    ms(r.run_ms),
                    r.exit,
                    r.worktree
                );
            }
            if let Some((wide, narrow, switch)) = buildrun::slots_rule(&rows) {
                println!(
                    "slots: median wall time {} under 2 × 5, {} under 3 × 3: {}",
                    ms(wide),
                    ms(narrow),
                    if switch {
                        "3 × 3 is at least 10 % faster, so jobs_per_slot 3 becomes the default"
                    } else {
                        "3 × 3 is not 10 % faster, so jobs_per_slot stays 5"
                    }
                );
            }
            Ok(())
        }
    }
}

fn get_project(client: &Backend, p: &str) -> anyhow::Result<Project> {
    let s = client.get(&format!("/projects/{p}"))?;
    Ok(serde_json::from_str(&s)?)
}

fn run(cli: &Cli) -> anyhow::Result<()> {
    scope_gate(cli)?;
    // Identity / setup / serve commands handled before constructing the store backend.
    match &cli.command {
        Command::Identity { name, email } => return run_identity(cli, name, email),
        Command::Init {
            name,
            description,
            author,
            email,
            no_hooks,
            force,
            repository,
            repository_private,
        } => {
            return run_init(
                cli,
                name.clone(),
                description.clone(),
                author.clone(),
                email.clone(),
                *no_hooks,
                *force,
                repository.clone(),
                repository_private.as_deref().map(|v| v == "on"),
            );
        }
        Command::SelfUpdate { check, tag } => {
            return self_update::run(*check, tag.as_deref(), cli.json);
        }
        Command::Hooks(cmd) => return run_hooks(cli, cmd),
        // Needs no backend: a build runs whether or not a board can be read (FTR-062).
        Command::Build(cmd) => return run_build(cli, cmd),
        Command::Skill(cmd) => return run_skill(cli, cmd),
        // The hook, a lint of a runbook file, a run folder's manifest or tables, and the remotes
        // list need no board; a run prepares its batch on this board, so it goes below (FTR-037).
        Command::Walkthrough(cmd) if !matches!(cmd, walkthrough::WalkthroughCmd::Run(_)) => {
            return walkthrough::run_command(cli, cmd);
        }
        Command::Editor(EditorCmd::Install {
            editors,
            if_installed,
        }) => {
            let said = editor::install(editors, *if_installed)?;
            if cli.json {
                println!("{}", json!({ "installed": said }));
            } else {
                for line in said {
                    println!("{line}");
                }
            }
            return Ok(());
        }
        Command::Process(ProcessCmd::Checks) => return run_process_checks(cli),
        Command::Process(ProcessCmd::Check { source }) => {
            return run_process_check(cli, source);
        }
        Command::Process(ProcessCmd::List) => return run_process_list(cli),
        // Packs are listed, shown, checked and saved before any board exists (FTR-033).
        Command::Profile(ProfileCmd::List) => return run_profile_list(cli),
        Command::Profile(ProfileCmd::Show { name }) => return run_profile_show(cli, name),
        Command::Profile(ProfileCmd::Check { source }) => return run_profile_check(cli, source),
        Command::Profile(ProfileCmd::Save {
            name,
            from_file,
            personal,
            description,
        }) => {
            return run_profile_save(
                cli,
                name,
                from_file.as_deref(),
                *personal,
                description.clone(),
            );
        }
        Command::Process(ProcessCmd::Show { name }) => return run_process_show(cli, name),
        // Setup asks before any board exists (FTR-028 R-5).
        Command::Decisions(DecisionsCmd::Defaults {
            process: Some(name),
            dry_run: true,
        }) => return run_defaults_preview(cli, name),
        Command::Process(ProcessCmd::Save {
            name,
            from_file,
            from_project,
            personal,
            description,
        }) => {
            return run_process_save(
                cli,
                name,
                from_file.as_deref(),
                from_project.as_deref(),
                *personal,
                description.clone(),
            );
        }
        Command::Serve {
            bind,
            ui_dir,
            allow_writes,
            allow_remote_writes,
            board,
            katalogr_url,
        } => {
            return run_serve(
                cli,
                bind.clone(),
                ui_dir.clone(),
                *allow_writes,
                *allow_remote_writes,
                board,
                katalogr_url.clone(),
            );
        }
        Command::Open { check } => return run_open(cli, *check),
        Command::Where => return run_where(cli),
        // A position needs no board (FTR-003).
        Command::Position => return run_position(cli),
        // A preview of the git model needs no board (FEAT-194): setup shows it before `init`.
        Command::Git(GitCmd::Model { sprints, releases })
            if cadence_query(sprints, releases).is_some() && no_board_here(cli).is_some() =>
        {
            return run_git_model_preview(cli, sprints, releases);
        }
        // A definition in a file is checked on its own: no board, no project, no network. That is
        // what lets CI hold a contributor to the same bar as the maintainer (FEAT-052) — so it runs
        // before any board is opened, and never creates one (FEAT-103).
        Command::Check {
            file: Some(file), ..
        } => return check_definition_file(cli, file),
        _ => {}
    }

    // Nothing configured a board here and there is no legacy ./data: say so, rather than creating
    // one as a side effect of looking (FEAT-103). A read that made `./data/projects` left a stray
    // board in a project during a read-only setup interview. Hooks stay silent instead — they run
    // in every folder, and one without a board is simply not their business.
    if let Some(dir) = no_board_here(cli) {
        // The commit guard still has a job here (FEAT-127): `cd ../repo && git commit` from a
        // folder with no board commits in a repository that may well have one.
        if matches!(cli.command, Command::Git(GitCmd::Guard)) {
            return run_guard(cli, None);
        }
        if matches!(cli.command, Command::Git(GitCmd::CheckPush)) {
            return run_check_push(None);
        }
        // A commit in an agent's worktree whose board cannot be read is refused (FEAT-214): the
        // scope it works under cannot be checked, so nothing is committed under it.
        if matches!(
            cli.command,
            Command::Git(GitCmd::CheckMsg { .. } | GitCmd::CheckBranch)
        ) && let Some(why) = unreadable_scope()
        {
            anyhow::bail!("{why}");
        }
        if runs_from_a_hook(&cli.command) {
            return Ok(());
        }
        anyhow::bail!(
            "no kanbanr board here: this folder has no .kanbanr marker, $KANBANR_DATA_DIR is not \
             set, and there is no {}.\nSet one up with `kanbanr init`, or point at an existing \
             board with --data-dir.",
            dir.display()
        );
    }
    let client = make_backend(cli);
    match &cli.command {
        Command::Identity { .. }
        | Command::Init { .. }
        | Command::Serve { .. }
        | Command::Open { .. }
        | Command::Where
        | Command::Position
        | Command::SelfUpdate { .. }
        | Command::Skill(_)
        | Command::Editor(_)
        | Command::Hooks(_)
        | Command::Build(_) => {
            unreachable!()
        }
        Command::View {
            op,
            root,
            max_nodes,
            at,
        } => run_view(cli, &client, op, root, *max_nodes, at.as_deref()),
        Command::Sync => {
            // Said as it is (FEAT-142): a failed push used to be followed by "nothing to sync".
            let (ahead, outcome) = client.sync()?;
            for w in &outcome.failures {
                eprintln!("kanbanr: {w}");
            }
            match ahead {
                None => {
                    println!("nothing to sync: this board has no remote (kanbanr remote add …)")
                }
                Some(n) if outcome.failures.is_empty() && n == 0 => {
                    println!("already up to date with {}", outcome.pushed.join(", "))
                }
                Some(n) if outcome.failures.is_empty() => {
                    println!("pushed {n} commit(s) to {}", outcome.pushed.join(", "))
                }
                Some(n) => anyhow::bail!(
                    "{n} commit(s) not pushed to {} of the board's remotes — see above; they are \
                     committed locally and nothing is lost",
                    outcome.failures.len()
                ),
            }
            Ok(())
        }
        Command::Whoami => {
            let resp = client.get("/auth/whoami")?;
            if cli.json {
                println!("{}", pretty(&resp));
            } else {
                let v: Value = serde_json::from_str(&resp)?;
                println!(
                    "{} <{}>",
                    v["full_name"].as_str().unwrap_or(""),
                    v["email"].as_str().unwrap_or("")
                );
            }
            Ok(())
        }
        Command::Process(cmd) => run_process_drift(cli, &client, cmd),
        Command::Profile(cmd) => run_profile(cli, &client, cmd),
        Command::Baseline(cmd) => run_baseline(cli, &client, cmd),
        Command::Planning(cmd) => run_planning(cli, &client, cmd),
        Command::Facts { cmd } => run_facts(cli, &client, cmd.as_ref()),
        Command::Catalog { cmd } => run_catalog(cli, &client, cmd.as_ref()),
        Command::Activity => run_activity(cli, &client),
        Command::Events(cmd) => run_events(cli, &client, cmd),
        Command::Remote(cmd) => run_remote(cli, &client, cmd),
        Command::Project(cmd) => run_project(cli, &client, cmd),
        Command::Feature(cmd) => run_feature(cli, &client, cmd),
        Command::Move {
            code,
            status,
            unapproved,
        } => {
            let p = require_project(cli)?;
            let mut body = json!({ "to": status });
            if let Some(reason) = unapproved {
                body["unapproved"] = json!(reason);
            }
            let resp = client.write_in(
                Method::Post,
                &format!("/projects/{p}/features/{code}/move"),
                Some(body),
                code_repo().as_deref(),
            )?;
            print_write(cli, &resp, format!("{code} -> {}", field(&resp, "status")));
            print_merge(cli, &resp);
            print_gate_warnings(cli, &resp);
            Ok(())
        }
        Command::Test {
            code,
            requirement,
            test,
            state,
            rev,
            note,
        } => {
            let p = require_project(cli)?;
            let mut body = json!({ "state": state });
            // `by` names the person for a manual test's kept result (DEF-040); any other test
            // ignores it, so a missing identity only matters when a manual result is recorded.
            if let Ok(by) = verdict_author(cli, None) {
                body["by"] = json!(by);
            }
            if let Some(rev) = rev {
                body["checked_rev"] = json!(rev);
            }
            if let Some(note) = note {
                body["note"] = json!(note);
            }
            let resp = client.write(
                Method::Put,
                &format!(
                    "/projects/{p}/features/{code}/tests/{}/{}",
                    urlencode_segment(requirement),
                    urlencode_segment(test)
                ),
                Some(body),
            )?;
            print_write(
                cli,
                &resp,
                format!("{code}/{requirement} · {test} -> {state}"),
            );
            Ok(())
        }
        Command::Trace { subject, zachman } => {
            run_trace(cli, &client, subject.as_deref(), *zachman)
        }
        Command::Why { target } => run_why(cli, &client, target),
        Command::Claude(cmd) => run_claude(cli, &client, cmd),
        Command::Adr(cmd) => run_adr(cli, &client, cmd),
        Command::Lesson(cmd) => run_lesson(cli, &client, cmd),
        Command::Lessons { for_item, all } => {
            let p = require_project(cli)?;
            if cli.json {
                let resp = client.get(&lessons_path(&p, for_item.as_deref(), *all))?;
                println!("{}", pretty(&resp));
                return Ok(());
            }
            print!("{}", lessons_text(&client, &p, for_item.as_deref(), *all)?);
            Ok(())
        }
        Command::Retro {
            milestone,
            since,
            label,
            sprint,
            write,
            due,
        } => run_retro(
            cli,
            &client,
            milestone.as_deref(),
            since.as_deref(),
            label.as_deref(),
            sprint.as_deref(),
            *write,
            *due,
        ),
        Command::SplitFrom { code, parent } => {
            let p = require_project(cli)?;
            let body = json!({ "parent": parent.clone().unwrap_or_default() });
            let resp = client.write(
                Method::Put,
                &format!("/projects/{p}/features/{code}/split-from"),
                Some(body),
            )?;
            let line = match parent {
                Some(parent) => format!("{code} is recorded as split out of {parent}"),
                None => format!("{code} is no longer recorded as a split"),
            };
            print_write(cli, &resp, line);
            Ok(())
        }
        Command::Defect {
            code,
            severity,
            introduced_by,
            found_in,
            root_cause,
            escaped,
            fixed_by,
            clear,
        } => {
            let p = require_project(cli)?;
            let body = if *clear {
                Value::Null
            } else {
                // Start from what is already recorded, so one flag at a time is enough.
                let change = kanbanr_core::models::DefectChange {
                    severity: severity.clone(),
                    introduced_by: introduced_by.clone(),
                    found_in: found_in.clone(),
                    root_cause: root_cause.clone(),
                    fixed_by: fixed_by.clone(),
                    escaped: *escaped,
                };
                let d = get_feature(&client, &p, code)?
                    .defect
                    .unwrap_or_default()
                    .merge(&change);
                serde_json::to_value(&d)?
            };
            let path = format!("/projects/{p}/features/{code}/defect");
            let resp = client.write(Method::Put, &path, Some(body))?;
            let f: kanbanr_core::FeatureItem = serde_json::from_str(&resp)?;
            let unset = |s: &String| {
                if s.is_empty() {
                    "unset".to_string()
                } else {
                    s.clone()
                }
            };
            let line = match &f.defect {
                None => format!("{code}: defect record cleared"),
                Some(d) => format!(
                    "{code}: severity {} · found in {} · {}",
                    unset(&d.severity),
                    unset(&d.found_in),
                    if d.escaped {
                        "escaped (the work it came from had already been called done)"
                    } else {
                        "caught before done"
                    }
                ),
            };
            print_write(cli, &resp, line);
            Ok(())
        }
        Command::Report {
            tests: true, top, ..
        } => {
            let p = require_project(cli)?;
            let resp = client.get(&format!("/projects/{p}/timings/report?top={top}"))?;
            if cli.json {
                println!("{}", pretty(&resp));
                return Ok(());
            }
            let report: kanbanr_core::timings::TimingReport = serde_json::from_str(&resp)?;
            print!("{}", tests_report_text(&report));
            Ok(())
        }
        Command::Report { since, .. } => {
            let p = require_project(cli)?;
            let since = since.as_deref().map(kanbanr_core::report::parse_since);
            let rev = project_head_rev();
            let mut query = Vec::new();
            if let Some(s) = &since {
                query.push(format!("since={}", urlencode(s)));
            }
            if let Some(r) = &rev {
                query.push(format!("rev={}", urlencode(r)));
            }
            let path = format!(
                "/projects/{p}/report{}{}",
                if query.is_empty() { "" } else { "?" },
                query.join("&")
            );
            let resp = client.get(&path)?;
            if cli.json {
                println!("{}", pretty(&resp));
                return Ok(());
            }
            let r: Value = serde_json::from_str(&resp)?;
            let n = |k: &str| r[k].as_u64().unwrap_or(0);
            println!(
                "window: {}",
                r["since"].as_str().unwrap_or("everything on the board")
            );
            println!(
                "completed: {}   in progress: {}",
                n("completed"),
                n("in_progress")
            );
            match r["cycle_time_days"].as_object() {
                Some(ct) => println!(
                    "cycle time: p50 {}   p90 {}   max {}",
                    duration(ct["p50"].as_f64().unwrap_or(0.0)),
                    duration(ct["p90"].as_f64().unwrap_or(0.0)),
                    duration(ct["max"].as_f64().unwrap_or(0.0))
                ),
                None => println!("cycle time: no completed item has a recorded history yet"),
            }
            println!("rework (done -> reopened): {}", n("rework"));
            let (d, e) = (n("defects"), n("escaped_defects"));
            println!(
                "defects: {d}   escaped: {e}{}",
                if d > 0 {
                    format!(" ({:.0}% escape rate)", (e as f64 / d as f64) * 100.0)
                } else {
                    String::new()
                }
            );
            let cov = &r["requirement_coverage"];
            let (proven, total) = (
                cov["proven"].as_u64().unwrap_or(0),
                cov["total"].as_u64().unwrap_or(0),
            );
            println!(
                "requirements proven by a green test: {proven}/{total}{}",
                if total > 0 {
                    format!(" ({:.0}%)", (proven as f64 / total as f64) * 100.0)
                } else {
                    String::new()
                }
            );
            let stale: Vec<String> = r["stale_evidence"]
                .as_array()
                .map(|a| {
                    a.iter()
                        .filter_map(|v| v.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default();
            if !stale.is_empty() {
                println!("{}", stale_line(&stale));
            }
            Ok(())
        }
        Command::Capture { junit, rev } => match junit {
            Some(file) => run_capture_junit(cli, &client, file, rev.as_deref()),
            None => run_capture(cli, &client, rev.as_deref()),
        },
        Command::Walkthrough(cmd) => walkthrough::run_command(cli, cmd),
        Command::Check { code, file } => {
            if let Some(file) = file {
                return check_definition_file(cli, file); // handled before the board opens
            }
            let p = require_project(cli)?;
            let report = kanbanr_core::readiness::check_board(
                client.store(),
                &p,
                code.as_deref(),
                scm::repo_root().as_deref(),
            )?;
            if cli.json {
                println!("{}", serde_json::to_string_pretty(&report)?);
                return Ok(());
            }
            let ready = report.ready();
            let board = client.store().load(&p)?;
            let reports: Vec<Value> = report
                .items
                .iter()
                .map(serde_json::to_value)
                .collect::<Result<_, _>>()?;
            for r in &reports {
                let gaps = r["gaps"].as_array().cloned().unwrap_or_default();
                if gaps.is_empty() {
                    println!(
                        "✓ {} {}",
                        r["code"].as_str().unwrap_or(""),
                        r["title"].as_str().unwrap_or("")
                    );
                } else {
                    println!(
                        "✗ {} {}",
                        r["code"].as_str().unwrap_or(""),
                        r["title"].as_str().unwrap_or("")
                    );
                    for gap in gaps {
                        println!("    {}", gap.as_str().unwrap_or(""));
                    }
                }
                // The item's slowest timed test, by its last duration (FTR-058): for one item.
                if code.is_some()
                    && let Some(line) = r["code"]
                        .as_str()
                        .and_then(|c| {
                            kanbanr_core::timings::last_view(client.store(), &p, Some(c)).ok()
                        })
                        .and_then(|v| slowest_line(&v))
                {
                    println!("  {line}");
                }
                // The documents `docs-folded` waits on (DEF-033): information, not a refusal.
                let unbuilt = r["docs_unbuilt"].as_array().cloned().unwrap_or_default();
                if !unbuilt.is_empty() {
                    println!("    Documents not built yet:");
                    for u in &unbuilt {
                        let kind = u["kind"].as_str().unwrap_or("");
                        let path = u["path"].as_str().unwrap_or("");
                        let at = if path.is_empty() {
                            String::new()
                        } else {
                            format!(" {path}")
                        };
                        println!("        {kind}{at}: {}", u["why"].as_str().unwrap_or(""));
                    }
                }
                // The texts Claude settles before `docs-folded` is offered (DEF-039).
                let to_settle = r["texts_to_settle"].as_array().cloned().unwrap_or_default();
                if !to_settle.is_empty() {
                    println!(
                        "    Texts to settle before docs-folded (kanbanr prepare text {} <TARGET> …):",
                        r["code"].as_str().unwrap_or("")
                    );
                    for t in &to_settle {
                        println!("        {}", t.as_str().unwrap_or(""));
                    }
                }
                // The baseline areas the design touches that are not answered (FTR-033 R-2).
                let open_areas = r["open_areas"].as_array().cloned().unwrap_or_default();
                if !open_areas.is_empty() {
                    println!(
                        "    Open questions of this design (ask the person, then `kanbanr baseline propose`):"
                    );
                    for a in &open_areas {
                        let tokens: Vec<&str> = a["tokens"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .filter_map(|t| t.as_str())
                            .collect();
                        println!(
                            "        {} ({}, pack {}): it says `{}`",
                            a["area"].as_str().unwrap_or(""),
                            a["title"].as_str().unwrap_or(""),
                            a["pack"].as_str().unwrap_or(""),
                            tokens.join("`, `")
                        );
                    }
                }
                // A judgement test not yet judged: a note, not a gap (DEF-003, FTR-039 R-3).
                for open in r["open_manual"].as_array().into_iter().flatten() {
                    println!(
                        "    judgement test open: {} (asked at the release's cut, or in a walkthrough)",
                        open.as_str().unwrap_or("")
                    );
                }
                // Manual tests that break the judgement rule (FTR-039): the doctor's warning, as a note.
                if let Some(line) = r["code"]
                    .as_str()
                    .and_then(|c| board.feature(c).ok())
                    .and_then(kanbanr_core::doctor::judgement_warning)
                {
                    println!("    {line}");
                }
                // The next stage: what it is for, and what moving on still needs.
                for next in r["next"].as_array().into_iter().flatten() {
                    let status = next["status"].as_str().unwrap_or("");
                    let lacks: Vec<&str> = next["gaps"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|g| g["message"].as_str())
                        .collect();
                    let purpose = next["purpose"].as_str().unwrap_or("");
                    let about = if purpose.is_empty() {
                        String::new()
                    } else {
                        format!(" ({purpose})")
                    };
                    if lacks.is_empty() {
                        println!("    → {status}{about}: ready to move on");
                    } else {
                        println!("    → to move to {status}{about}, still needed:");
                        for lack in lacks {
                            println!("        {lack}");
                        }
                    }
                }
            }
            // A baseline with nothing accepted yet: said once (FTR-033).
            if let Some(note) = reports.iter().find_map(|r| r["baseline_note"].as_str()) {
                println!("\nnote: {note}");
            }
            // A gate the baseline requires at a release stage that nothing records yet: said
            // once (FTR-033).
            if let Some(first) = reports.first() {
                for note in first["baseline_gates_unrecorded"]
                    .as_array()
                    .into_iter()
                    .flatten()
                {
                    println!("\nnote: {}", note.as_str().unwrap_or_default());
                }
            }
            println!("\n{ready}/{} ready", reports.len());
            Ok(())
        }
        Command::Review { code, pending, ui } => {
            let p = require_project(cli)?;
            if *ui {
                // Reading a page of prose belongs in something that renders prose. The daemon runs
                // with writes enabled so the button works, and stays on localhost.
                let bind =
                    std::env::var("KANBANR_BIND").unwrap_or_else(|_| "127.0.0.1:8080".to_string());
                let url = format!("http://{bind}/p/{}/review", urlencode(&p));
                println!("opening {url} — approve there, or Ctrl-C to stop the daemon");
                let opened = url.clone();
                std::thread::spawn(move || {
                    // The daemon needs a moment to bind before the browser asks for the page.
                    std::thread::sleep(std::time::Duration::from_millis(600));
                    open_in_browser(&opened);
                });
                return run_serve(
                    cli,
                    Some(bind),
                    review_ui_dir(std::env::var("KANBANR_UI_DIR").ok()),
                    true,
                    false,
                    &[],
                    None,
                );
            }
            // What is waiting is the daemon's answer, the one the Review page shows (FEAT-159):
            // never approved, lapsed, unratified, or waiting on a sign-off — and not live work
            // already agreed, ratified work, or finished work unless its approval lapsed
            // (DEF-013). The CLI used to keep its own copy of the rule, and listed ratified and
            // finished items as still waiting.
            let queue: Vec<Value> = if *pending && code.is_none() {
                serde_json::from_str(&client.get(&format!("/projects/{p}/review"))?)?
            } else {
                Vec::new()
            };
            let features: Vec<kanbanr_core::FeatureItem> = match (code, pending) {
                (Some(code), _) => vec![get_feature(&client, &p, code)?],
                (None, true) => queue
                    .iter()
                    .filter_map(|v| v["code"].as_str())
                    .map(|c| get_feature(&client, &p, c))
                    .collect::<anyhow::Result<_>>()?,
                (None, false) => anyhow::bail!(
                    "review what? an item code, or `--pending` for everything awaiting agreement"
                ),
            };
            if cli.json && code.is_none() {
                // The queue as the daemon gives it: each entry's verdict state, the sign-offs its
                // next stage needs, its definition, and the `rev` a verdict on it is pinned to.
                println!("{}", serde_json::to_string_pretty(&queue)?);
                return Ok(());
            }
            if cli.json {
                let briefs: Vec<Value> = features
                    .iter()
                    .map(|f| {
                        json!({
                            "code": f.code,
                            "approval": f.definition.as_ref().map(|d| d.approval_state()),
                            "definition": f.definition,
                            "rev": f.definition.as_ref().map(|d| d.content_rev()),
                        })
                    })
                    .collect();
                // One item asked for, one object back: a caller that asked about FEAT-053 should
                // not have to unwrap a list of one.
                println!(
                    "{}",
                    serde_json::to_string_pretty(&if code.is_some() {
                        briefs.into_iter().next().unwrap_or(Value::Null)
                    } else {
                        Value::Array(briefs)
                    })?
                );
                return Ok(());
            }
            // Where decisions are taken, and what Claude decided under a delegation (FTR-028).
            if *pending && code.is_none() {
                let (mode, review) = decisions_summary(&client, &p);
                if let Some(line) = mode {
                    println!("{line}");
                }
                if !review.is_empty() {
                    println!("delegated decisions to keep or undo on the Review page:");
                    for line in &review {
                        println!("  {line}");
                    }
                    println!();
                }
            }
            if features.is_empty() {
                println!("nothing is waiting for agreement");
                return Ok(());
            }
            for feature in &features {
                print!("{}", kanbanr_core::export::definition_brief(feature));
                // What was added since the last decision (FTR-018), from the queue's entry.
                if let Some(entry) = queue.iter().find(|v| v["code"] == feature.code.as_str()) {
                    let added: Vec<&str> = entry["changes"]["added"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|k| k.as_str())
                        .collect();
                    if !added.is_empty() {
                        let also = if entry["approval"] == "signoff" {
                            "also "
                        } else {
                            ""
                        };
                        println!("{also}added since approval: {}", added.join(", "));
                    }
                    // The spec a sign-off pinned changed since (FTR-023): what changed, at most 20 lines.
                    if entry["approval"] == "spec_changed" {
                        let spec = &entry["spec"];
                        let date = spec["signed_at"].as_str().unwrap_or("");
                        println!(
                            "{} {}: spec changed since sign-off '{}' ({}, {})",
                            feature.code,
                            feature.title,
                            spec["signoff"].as_str().unwrap_or(""),
                            spec["signed_by"].as_str().unwrap_or(""),
                            date.get(..10).unwrap_or(date)
                        );
                        if spec["previous_kept"] == false {
                            println!("the earlier text was not kept, so there is no diff");
                        }
                        let changed: Vec<String> = spec["diff"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .filter_map(|l| {
                                let text = l["text"].as_str().unwrap_or("");
                                match l["op"].as_str() {
                                    Some("added") => Some(format!("+{text}")),
                                    Some("removed") => Some(format!("-{text}")),
                                    _ => None,
                                }
                            })
                            .collect();
                        for line in changed.iter().take(20) {
                            println!("{line}");
                        }
                        if changed.len() > 20 {
                            println!("… {} more", changed.len() - 20);
                        }
                    }
                }
                println!();
            }
            // Agreed items whose one open question is which release they ship in (FEAT-185):
            // answered by planning them into a release, not by an approval.
            let which_release: Vec<&Value> = queue
                .iter()
                .filter(|v| v["approval"] == "release")
                .collect();
            let to_agree: Vec<&kanbanr_core::FeatureItem> = features
                .iter()
                .filter(|f| {
                    !which_release
                        .iter()
                        .any(|v| v["code"].as_str() == Some(f.code.as_str()))
                })
                .collect();
            if *pending && !to_agree.is_empty() {
                println!(
                    "{} item(s) awaiting agreement. Approve the ones you accept:\n\n    {}\n\n\
                     Leaving one unapproved is an answer. To change a definition first: \
                     `kanbanr feature define <CODE> --file …` — the approval stays off until you \
                     agree to the new version.",
                    to_agree.len(),
                    to_agree
                        .iter()
                        .map(|f| format!("kanbanr approve {}", f.code))
                        .collect::<Vec<_>>()
                        .join("\n    ")
                );
            }
            if *pending && !which_release.is_empty() {
                println!(
                    "{} item(s) ready for release and in none. Plan each into one:\n\n    {}",
                    which_release.len(),
                    which_release
                        .iter()
                        .map(|v| {
                            let choices: Vec<&str> = v["release_choices"]
                                .as_array()
                                .into_iter()
                                .flatten()
                                .filter_map(|c| c.as_str())
                                .collect();
                            format!(
                                "kanbanr release plan {} {}",
                                if choices.is_empty() {
                                    "<VERSION>".to_string()
                                } else {
                                    choices.join("|")
                                },
                                v["code"].as_str().unwrap_or_default()
                            )
                        })
                        .collect::<Vec<_>>()
                        .join("\n    ")
                );
            }
            Ok(())
        }
        Command::Unapprove { code, reason, by } => {
            let p = require_project(cli)?;
            let who = verdict_author(cli, by.as_ref())?;
            let resp = client.write(
                Method::Post,
                &format!("/projects/{p}/features/{code}/unapprove"),
                Some(json!({ "by": who, "reason": reason })),
            )?;
            print_write(
                cli,
                &resp,
                format!(
                    "{code}: approval withdrawn by {who} — it is waiting for review again                      (`kanbanr review {code}`)"
                ),
            );
            Ok(())
        }
        Command::Ratify {
            code,
            reason,
            by,
            rev,
            under,
            pass,
        } => {
            let p = require_project(cli)?;
            let who = verdict_author(cli, by.as_ref())?;
            let resp = client.write(
                Method::Post,
                &format!("/projects/{p}/features/{code}/ratify"),
                Some(json!({
                    "by": who, "reason": reason, "rev": rev, "delegation": under, "pass": pass
                })),
            )?;
            print_write(
                cli,
                &resp,
                format!(
                    "{code} ratified by {who} — built under a recorded bypass, agreed to after the fact{}",
                    heard_note(&resp)
                ),
            );
            Ok(())
        }
        Command::Approve {
            code,
            by,
            rev,
            under,
            pass,
        } => {
            let p = require_project(cli)?;
            let who = verdict_author(cli, by.as_ref())?;
            let resp = client.write(
                Method::Post,
                &format!("/projects/{p}/features/{code}/approve"),
                Some(json!({ "by": who, "rev": rev, "delegation": under, "pass": pass })),
            )?;
            let who = recorded_by(&resp, &who, Recorded::Approval);
            print_write(
                cli,
                &resp,
                format!("{code} approved by {who}{}", heard_note(&resp)),
            );
            Ok(())
        }
        Command::Signoff {
            code,
            name,
            note,
            doc,
            by,
            rev,
            spec_rev,
            withdraw,
            reason,
            under,
            pass,
        } => {
            let p = require_project(cli)?;
            let who = verdict_author(cli, by.as_ref())?;
            if *withdraw {
                let resp = client.write_in(
                    Method::Post,
                    &format!(
                        "/projects/{p}/features/{code}/signoff/{}/withdraw",
                        urlencode_segment(name)
                    ),
                    Some(json!({ "by": who, "reason": reason })),
                    scm::repo_root().as_deref(),
                )?;
                print_write(
                    cli,
                    &resp,
                    format!("{code}: sign-off '{name}' withdrawn by {who}"),
                );
                return Ok(());
            }
            let resp = client.write_in(
                Method::Post,
                &format!(
                    "/projects/{p}/features/{code}/signoff/{}",
                    urlencode_segment(name)
                ),
                Some(json!({
                    "by": who, "note": note, "doc": doc, "rev": rev, "spec_rev": spec_rev,
                    "delegation": under, "pass": pass
                })),
                scm::repo_root().as_deref(),
            )?;
            let who = recorded_by(&resp, &who, Recorded::Signoff(name));
            print_write(
                cli,
                &resp,
                format!(
                    "{code}: sign-off '{name}' recorded by {who}{}",
                    heard_note(&resp)
                ),
            );
            if !cli.json
                && let Some(held) = serde_json::from_str::<Value>(&resp)
                    .ok()
                    .and_then(|v| v["auto_advance_held"].as_str().map(str::to_string))
            {
                eprintln!("  {held}");
            }
            Ok(())
        }
        Command::Sprint(cmd) => run_sprint(cli, &client, cmd),
        Command::Release(cmd) => run_release(cli, &client, cmd),
        Command::Gate(cmd) => run_gate(cli, &client, cmd),
        Command::Prepare(cmd) => run_prepare(cli, &client, cmd),
        // The hook never fails the turn, so it runs before `run_decisions` asks for a project.
        Command::Decisions(DecisionsCmd::Heard) => run_decisions_heard(cli, Some(&client)),
        Command::Decisions(DecisionsCmd::Asked) => run_decisions_asked(Some(&client)),
        Command::Decisions(cmd) => run_decisions(cli, &client, cmd),
        Command::Todo(cmd) => run_todo(cli, &client, cmd),
        Command::Task(cmd) => run_task(cli, &client, cmd),
        Command::Milestone(cmd) => run_milestone(cli, &client, cmd),
        Command::Config(cmd) => run_config(cli, &client, cmd),
        Command::Doc(cmd) => run_doc(cli, &client, cmd),
        Command::Batch {
            file,
            message,
            dry_run,
        } => {
            let p = require_project(cli)?;
            let raw = match file {
                Some(path) => std::fs::read_to_string(path)?,
                None => {
                    use std::io::Read;
                    let mut s = String::new();
                    std::io::stdin().read_to_string(&mut s)?;
                    s
                }
            };
            let value: Value = serde_json::from_str(&raw)
                .map_err(|e| anyhow::anyhow!("invalid JSON bundle: {e}"))?;
            // A bare array or { "operations": [...] }; file sources stamped with the repo's HEAD.
            let mut body = kanbanr_core::batch::normalize(value, message.as_deref(), &|| {
                let cwd = std::env::current_dir().ok()?;
                project::project_revision(&cwd, project::home_dir().as_deref())
            });
            let path = format!("/projects/{p}/batch");
            let resp = if *dry_run {
                body["dry_run"] = json!(true);
                client.preview(Method::Post, &path, Some(body))?
            } else {
                client.write(Method::Post, &path, Some(body))?
            };
            print_diagram_warnings(cli, &resp);
            print_query_block_warnings(cli, &resp);
            print_coverage_warnings(cli, &resp);
            if cli.json {
                println!("{}", pretty(&resp));
                return Ok(());
            }
            let v: Value = serde_json::from_str(&resp)?;
            let results = v["results"].as_array().cloned().unwrap_or_default();
            let skipped = results.iter().filter(|r| r["skipped"] == true).count();
            let applied = results.len() - skipped;
            if *dry_run {
                for r in &results {
                    println!("{}", describe_batch_result(r));
                }
                println!("dry run: nothing written ({applied} to apply, {skipped} skipped)");
            } else if skipped > 0 {
                println!("applied {applied} operation(s), skipped {skipped} (already present)");
            } else {
                println!("applied {applied} operation(s)");
            }
            Ok(())
        }
        Command::Git(cmd) => run_git(cli, &client, cmd),
        Command::Scope(cmd) => run_scope(cli, &client, cmd),
        Command::Start {
            code,
            to,
            no_branch,
            unapproved,
        } => run_start(
            cli,
            &client,
            code,
            to.as_deref(),
            *no_branch,
            unapproved.as_deref(),
        ),
        Command::Finish { code } => run_finish(cli, &client, code.as_deref()),
        Command::Commit { message, all, refs } => run_commit(cli, &client, message, *all, refs),
        Command::Sources { write } => run_sources(cli, &client, *write),
        Command::Tests { write } => run_tests(cli, &client, *write),
        Command::Charter(cmd) => run_charter(cli, &client, cmd),
        Command::Onboard(cmd) => {
            let p = require_project(cli)?;
            match cmd {
                OnboardCmd::Import {
                    file,
                    message,
                    dry_run,
                } => onboardcmd::import(
                    &client,
                    cli.json,
                    &p,
                    file.as_deref(),
                    message.as_deref(),
                    *dry_run,
                ),
                OnboardCmd::Close => onboardcmd::close(&client, cli.json, &p),
                OnboardCmd::Status => onboardcmd::status(&client, cli.json, &p),
            }
        }
        Command::Mirror(cmd) => run_mirror(cli, &client, cmd),
        Command::Export { code, format } => {
            let p = require_project(cli)?;
            let resp = client.get(&format!(
                "/projects/{p}/features/{code}/export?format={format}"
            ))?;
            println!("{resp}");
            Ok(())
        }
        Command::Recover { budget } => recover::run_recover(cli, &client, *budget),
        Command::Board => {
            let p = require_project(cli)?;
            let project = get_project(&client, &p)?;
            if cli.json {
                println!("{}", serde_json::to_string_pretty(&board_json(&project))?);
            } else {
                print_board(&project);
                if let (Some(line), _) = decisions_summary(&client, &p) {
                    println!("{line}");
                }
                if let Some(line) = planning_waiting_line(&client, &p) {
                    println!("{line}");
                }
            }
            Ok(())
        }
        Command::Portfolio(cmd) => run_portfolio(cli, &client, cmd),
        Command::Ready {
            tasks: true, lanes, ..
        } => run_task_readiness(cli, &client, *lanes),
        Command::Ready { all_projects, .. } => run_readiness(cli, &client, "ready", *all_projects),
        Command::Blocked { all_projects } => run_readiness(cli, &client, "blocked", *all_projects),
        Command::Graph {
            format,
            all_projects,
        } => {
            let path = if *all_projects {
                format!("/graph?format={format}")
            } else {
                let p = require_project(cli)?;
                format!("/projects/{p}/graph?format={format}")
            };
            // Both DOT (raw text) and JSON come back as a body string; print it verbatim, except
            // pretty-print JSON when --json is set.
            let resp = client.get(&path)?;
            if cli.json && format != "dot" {
                println!("{}", pretty(&resp));
            } else {
                println!("{resp}");
            }
            Ok(())
        }
        Command::Impact { code } => {
            let p = require_project(cli)?;
            let resp = client.get(&format!("/projects/{p}/features/{code}/impact"))?;
            print_id_list(cli, &resp, "(nothing depends on it)");
            Ok(())
        }
        Command::Gantt { all_projects } => {
            let path = if *all_projects {
                "/gantt".to_string()
            } else {
                let p = require_project(cli)?;
                format!("/projects/{p}/gantt")
            };
            // Mermaid text comes back as a body string; print it verbatim.
            println!("{}", client.get(&path)?);
            Ok(())
        }
        Command::Plan {
            sprint,
            release,
            milestone,
            open,
            lanes,
            slots,
            build_share,
            actuals,
        } => run_plan(
            cli,
            &client,
            &PlanArgs {
                sprint: sprint.clone(),
                release: release.clone(),
                milestone: milestone.clone(),
                open: *open,
                lanes: lanes.clone(),
                slots: *slots,
                build_share: *build_share,
                actuals: *actuals,
            },
        ),
        Command::CriticalPath { all_projects } => {
            let path = if *all_projects {
                "/critical-path".to_string()
            } else {
                let p = require_project(cli)?;
                format!("/projects/{p}/critical-path")
            };
            let resp = client.get(&path)?;
            if cli.json {
                println!("{}", pretty(&resp));
            } else {
                // The critical path is the ordered list of qualified ids; surface it plainly.
                let v: serde_json::Value = serde_json::from_str(&resp).unwrap_or(json!({}));
                let path_ids = v
                    .get("critical_path")
                    .and_then(|c| c.as_array())
                    .map(|a| {
                        a.iter()
                            .filter_map(|x| x.as_str())
                            .collect::<Vec<_>>()
                            .join(" -> ")
                    })
                    .unwrap_or_default();
                if path_ids.is_empty() {
                    println!("(no critical path)");
                } else {
                    println!("{path_ids}");
                    if let Some(m) = v.get("makespan").and_then(|m| m.as_f64()) {
                        println!("makespan: {m} day(s)");
                    }
                }
            }
            Ok(())
        }
        Command::Doctor { all_projects } => run_doctor(cli, &client, *all_projects),
        Command::Katalogr(KatalogrCmd::Status { json }) => run_katalogr_status(cli, &client, *json),
        Command::Drift { since, item } => {
            run_drift(cli, &client, since.as_deref(), item.as_deref())
        }
        Command::Migrate => run_migrate(cli, &client),
        Command::Readme => {
            let resp = client.write(Method::Post, "/readme", Some(json!({})))?;
            let changed = serde_json::from_str::<Value>(&resp)?["changed"]
                .as_bool()
                .unwrap_or(false);
            print_write(
                cli,
                &resp,
                if changed {
                    "wrote the board README".to_string()
                } else {
                    "the board README is up to date".to_string()
                },
            );
            Ok(())
        }
        Command::Index { all_projects } => run_index(cli, &client, *all_projects),
        Command::Query(args) => run_query(cli, &client, args),
    }
}

// ---- agent scopes (FEAT-214) ------------------------------------------------------------------

/// `8h`, `2d`, `90m` rounded up to hours, or a bare number of hours.
fn parse_hours(s: &str) -> anyhow::Result<u32> {
    let t = s.trim().to_ascii_lowercase();
    let (num, unit) = match t.char_indices().find(|(_, c)| !c.is_ascii_digit()) {
        Some((i, _)) => (&t[..i], t[i..].trim()),
        None => (t.as_str(), "h"),
    };
    let n: u32 = num
        .parse()
        .map_err(|_| anyhow::anyhow!("'{s}' is not a duration: say `8h` or `2d`"))?;
    match unit {
        "h" | "hour" | "hours" => Ok(n),
        "d" | "day" | "days" => Ok(n * 24),
        "m" | "min" | "minutes" => Ok(n.div_ceil(60).max(1)),
        _ => anyhow::bail!("'{s}' is not a duration: say `8h` or `2d`"),
    }
}

fn process_caller() -> kanbanr_core::agentscope::Caller {
    kanbanr_core::agentscope::Caller::of_process()
}

/// The scope this process in `dir` works under, against the board of `client`.
fn process_scope(client: &Backend, dir: &Path) -> kanbanr_core::agentscope::ProcessScope {
    process_scope_as(client, dir, kanbanr_core::agentscope::Caller::of_process())
}

/// The scope `caller` works under in `dir`: a hook call names its caller from its payload.
fn process_scope_as(
    client: &Backend,
    dir: &Path,
    caller: kanbanr_core::agentscope::Caller,
) -> kanbanr_core::agentscope::ProcessScope {
    kanbanr_core::agentscope::resolve(client.store(), dir, caller)
}

/// Why a commit from `dir` is refused by the scope it works under, if it is (FEAT-214 R-5).
fn scoped_commit_refusal(
    client: &Backend,
    dir: &Path,
    message: Option<String>,
    caller: kanbanr_core::agentscope::Caller,
) -> Option<String> {
    let scope = process_scope_as(client, dir, caller);
    if scope == kanbanr_core::agentscope::ProcessScope::Unscoped {
        return None;
    }
    let root = coderepo::repo_root_in(dir).unwrap_or_else(|| dir.to_path_buf());
    let facts = coderepo::repo_facts(&root, message);
    let now = kanbanr_core::now_rfc3339();
    let board = match &scope {
        kanbanr_core::agentscope::ProcessScope::Scoped(s) => {
            client.store().load_meta(&s.project).ok()
        }
        _ => None,
    };
    match &board {
        Some(project) => {
            kanbanr_core::agentscope::commit_verdict_on(&scope, &facts, &now, project).refusal
        }
        None => kanbanr_core::agentscope::commit_verdict(&scope, &facts, &now).refusal,
    }
}

/// An agent's worktree whose board cannot be read: its scope cannot be checked, so a commit or a
/// push from it is refused (fail closed).
fn unreadable_scope() -> Option<String> {
    if !process_caller().is_governed() {
        return None;
    }
    let cwd = std::env::current_dir().ok()?;
    let wt = kanbanr_core::agentscope::agent_context(&cwd)?;
    let pointer = kanbanr_core::agentscope::read_pointer(&wt.git_dir)?;
    Some(format!(
        "refused: the scope file here names {}, but its board cannot be read, so nothing is \
         committed under it until it can.",
        pointer.scope
    ))
}

/// The pre-push hook (FEAT-214 R-6): nothing is pushed from an agent's worktree.
fn run_check_push(client: Option<&Backend>) -> anyhow::Result<()> {
    if !process_caller().is_governed() {
        return Ok(());
    }
    let Ok(cwd) = std::env::current_dir() else {
        return Ok(());
    };
    let Some(wt) = kanbanr_core::agentscope::agent_context(&cwd) else {
        return Ok(());
    };
    let id = match client.map(|c| process_scope(c, &cwd)) {
        Some(kanbanr_core::agentscope::ProcessScope::Scoped(s)) => s.id,
        _ => kanbanr_core::agentscope::read_pointer(&wt.git_dir)
            .map(|p| p.scope)
            .unwrap_or_else(|| "none".to_string()),
    };
    anyhow::bail!("{}", kanbanr_core::agentscope::push_refusal(&id))
}

/// The simple commands of a command line: split at `&&`, `||`, `;`, `|` and newlines (core's
/// [`kanbanr_core::shellwrap::simple_words`]), each as its words past every leading wrapper
/// [`kanbanr_core::shellwrap::command_start`] sets aside (FTR-059), and what those wrappers
/// carried, returned separately: their assignments (`A=1`) and their arguments (`-u CLAUDECODE`,
/// `-u alice`), without the wrappers' own names. A reader of the first word so sees the bare
/// command, and a reader of the assignments still sees `env -u CLAUDECODE`.
fn simple_commands(command: &str) -> Vec<(Vec<String>, Vec<String>)> {
    const WRAPPER_WORDS: [&str; 8] = [
        "sudo", "env", "command", "exec", "nohup", "time", "nice", "rtk",
    ];
    kanbanr_core::shellwrap::simple_words(command)
        .into_iter()
        .map(|mut words| {
            let (start, _) = kanbanr_core::shellwrap::command_start(&words);
            let rest = words.split_off(start);
            let mut env = Vec::new();
            let mut after_rtk = false;
            for w in words {
                let base = w.rsplit(['/', '\\']).next().unwrap_or(&w);
                let is_name = !w.contains('=')
                    && (WRAPPER_WORDS.contains(&base) || (after_rtk && w == "proxy"));
                after_rtk = is_name && base == "rtk";
                if !is_name {
                    env.push(w);
                }
            }
            (env, rest)
        })
        .filter(|(env, rest)| !env.is_empty() || !rest.is_empty())
        .collect()
}

/// git's subcommand and its arguments, past git's own options; with the directories `-C`,
/// `--git-dir` and `--work-tree` name, and any `-c key=value`.
struct GitCall<'a> {
    sub: Option<&'a str>,
    args: Vec<&'a str>,
    dirs: Vec<&'a str>,
    configs: Vec<&'a str>,
}

fn git_call(words: &[String]) -> Option<GitCall<'_>> {
    let first = words.first()?;
    if !(first == "git" || first.ends_with("/git")) {
        return None;
    }
    let mut call = GitCall {
        sub: None,
        args: Vec::new(),
        dirs: Vec::new(),
        configs: Vec::new(),
    };
    let mut it = words[1..].iter().map(String::as_str);
    while let Some(w) = it.next() {
        match w {
            "-C" | "--git-dir" | "--work-tree" => call.dirs.extend(it.next()),
            "-c" => call.configs.extend(it.next()),
            _ if w.starts_with("--git-dir=") || w.starts_with("--work-tree=") => call
                .dirs
                .push(w.split_once('=').map(|(_, d)| d).unwrap_or_default()),
            _ if w.starts_with('-') => {}
            _ => {
                call.sub = Some(w);
                call.args = it.collect();
                break;
            }
        }
    }
    Some(call)
}

/// Does any of `commands` set, clear or export `CLAUDECODE` or `KANBANR_CALLER`, by which kanbanr
/// tells who is calling (DEF-027, FTR-028)?
fn names_the_caller(commands: &[(Vec<String>, Vec<String>)]) -> bool {
    let names_caller = |w: &String| w.contains("CLAUDECODE") || w.contains("KANBANR_CALLER");
    commands.iter().any(|(env, words)| {
        env.iter().any(names_caller)
            || (words.first().is_some_and(|f| {
                ["export", "unset", "declare", "typeset", "readonly", "-u"].contains(&f.as_str())
            }) && words.iter().any(names_caller))
            || words
                .windows(2)
                .any(|w| w[0] == "-u" && names_caller(&w[1]))
    })
}

fn is_kanbanr(words: &[String]) -> bool {
    words
        .first()
        .is_some_and(|w| w == "kanbanr" || w.ends_with("/kanbanr"))
}

/// A path word the guard can resolve: a leading `$TMPDIR` or `${TMPDIR}` is the temporary
/// directory, `~` and `~/x` the home, anything else relative to `from`. `None` for any other `$`,
/// a backtick, an empty word or `-`: the guard cannot know where it points, so it fails closed.
fn expand_path_word(from: &Path, word: &str, temp: &Path, home: Option<&Path>) -> Option<PathBuf> {
    if word.is_empty() || word == "-" || word.contains('`') {
        return None;
    }
    let tmp_rest = word
        .strip_prefix("${TMPDIR}")
        .or_else(|| word.strip_prefix("$TMPDIR"));
    if let Some(rest) = tmp_rest {
        if rest.contains('$') || !(rest.is_empty() || rest.starts_with('/')) {
            return None;
        }
        return Some(temp.join(rest.trim_start_matches('/')));
    }
    if word.contains('$') {
        return None;
    }
    if word == "~" {
        return home.map(Path::to_path_buf);
    }
    if let Some(rest) = word.strip_prefix("~/") {
        return home.map(|h| h.join(rest));
    }
    Some(from.join(word))
}

/// The assignments one simple command carries that name `var`: a prefix assignment of a kanbanr
/// command or of nothing (`VAR=x` alone), and an `export` of it. Values unexpanded.
fn named_values(env: &[String], words: &[String], var: &str) -> Vec<String> {
    let prefix = format!("{var}=");
    let carries =
        words.is_empty() || is_kanbanr(words) || words.first().is_some_and(|w| w == "export");
    let mut out: Vec<String> = Vec::new();
    if carries {
        out.extend(
            env.iter()
                .filter_map(|e| e.strip_prefix(&prefix))
                .map(String::from),
        );
    }
    if words.first().is_some_and(|w| w == "export") {
        out.extend(
            words
                .iter()
                .filter_map(|w| w.strip_prefix(&prefix))
                .map(String::from),
        );
    }
    out
}

/// The data dirs one simple command names, unexpanded: `--data-dir X` / `--data-dir=X` on a
/// kanbanr command, `KANBANR_DATA_DIR=X` as a prefix assignment of a kanbanr command, and the same
/// assignment after `export`. A `--data-dir` with no value is named as an empty word.
fn named_data_dirs(env: &[String], words: &[String]) -> Vec<String> {
    let mut out = named_values(env, words, "KANBANR_DATA_DIR");
    if is_kanbanr(words) {
        let mut it = words.iter().skip(1);
        while let Some(w) = it.next() {
            if w == "--data-dir" {
                out.push(it.next().cloned().unwrap_or_default());
            } else if let Some(v) = w.strip_prefix("--data-dir=") {
                out.push(v.to_string());
            }
        }
    }
    out
}

/// Does the command name `KANBANR_PROJECT` (prefix assignment of a kanbanr command, or `export`)?
fn names_project(env: &[String], words: &[String]) -> bool {
    !named_values(env, words, "KANBANR_PROJECT").is_empty()
        || (words.first().is_some_and(|w| w == "export")
            && words.iter().any(|w| w == "KANBANR_PROJECT"))
}

/// What a Bash command in an agent's worktree may not do (FEAT-214): push, sync, point kanbanr at
/// another board or project, leave the worktree to run git or kanbanr, touch the scope file,
/// remove or move a worktree, redirect or skip the hooks, or write the board's files directly.
/// `base` is where the command runs; `board` the board's directory. Shell text is the front end's
/// concern, so these heuristics live here; core enforces the rest whatever the shell does.
fn scoped_command_refusal(
    command: &str,
    base: &Path,
    wt: &kanbanr_core::agentscope::WorktreeFacts,
    board: Option<&Path>,
) -> Option<String> {
    let id = kanbanr_core::agentscope::read_pointer(&wt.git_dir)
        .map(|p| p.scope)
        .unwrap_or_else(|| "none".to_string());
    let refuse = |what: &str| {
        Some(format!(
            "refused by agent scope {id}: {what}. Report what you needed to the coordinator; do \
             not work around it."
        ))
    };
    if command.contains("kanbanr-scope") {
        return refuse("the scope file is kanbanr's, never an agent's to read around or change");
    }
    let temp = kanbanr_core::agentscope::temp_root();
    let inside = |p: &Path| {
        let p = project::normalize(p);
        p.starts_with(&wt.root) || p.starts_with(&temp)
    };
    let home = project::home_dir();
    let resolve = |from: &Path, to: &str| -> Option<PathBuf> {
        expand_path_word(from, to, &temp, home.as_deref())
    };
    let temp_shown = temp.display();
    let folder_refusal = format!(
        "git and kanbanr run in this worktree or under {temp_shown}, never from another folder"
    );
    let board_refusal = format!(
        "kanbanr runs on the board and project this worktree names, or on a temporary board (a \
         folder under {temp_shown} that holds no agent scope, written as a literal path or \
         `$TMPDIR/…`, for example `kanbanr --data-dir {temp_shown}/walk init …`), never another"
    );
    let commands = simple_commands(command);
    // The caller is told apart by CLAUDECODE and the hook payload: an agent never sets, clears or
    // exports either, nor the coordinator's stamp (DEF-027).
    if names_the_caller(&commands) {
        return refuse("who is calling is Claude Code's to say, never set or cleared by an agent");
    }
    // `$TMPDIR` is where this guard reads the temporary directory from: an agent that reassigns it
    // would make the guard and the shell disagree about where `$TMPDIR/…` points (DEF-015).
    let names_tmpdir = |w: &String| w == "TMPDIR" || w.starts_with("TMPDIR=");
    if commands.iter().any(|(env, words)| {
        env.iter().any(names_tmpdir)
            || (words.first().is_some_and(|f| {
                ["export", "unset", "declare", "typeset", "readonly"].contains(&f.as_str())
            }) && words.iter().any(names_tmpdir))
    }) {
        return refuse(
            "$TMPDIR is what this guard reads the temporary directory from; do not change it",
        );
    }
    let runs_tool = commands
        .iter()
        .any(|(_, w)| is_kanbanr(w) || git_call(w).is_some());
    let mut dir = base.to_path_buf();
    let (mut temp_board, mut names_a_project) = (false, false);
    for (env, words) in &commands {
        if is_kanbanr(words) {
            let sub = words[1..].iter().find(|w| !w.starts_with('-'));
            if sub.is_some_and(|s| s == "sync") {
                return Some(kanbanr_core::agentscope::push_refusal(&id));
            }
        }
        for d in named_data_dirs(env, words) {
            if resolve(&dir, &d).is_some_and(|p| kanbanr_core::agentscope::is_temporary_board(&p)) {
                temp_board = true;
            } else {
                return refuse(&board_refusal);
            }
        }
        if names_project(env, words) {
            names_a_project = true;
        }
        if let Some(call) = git_call(words) {
            if call.sub == Some("push") {
                return Some(kanbanr_core::agentscope::push_refusal(&id));
            }
            if call.sub == Some("worktree")
                && call
                    .args
                    .first()
                    .is_some_and(|a| *a == "remove" || *a == "move" || *a == "prune")
            {
                return refuse("an agent's worktree is the coordinator's to remove or move");
            }
            let hooks_path = |s: &str| s.to_ascii_lowercase().contains("core.hookspath");
            if call.configs.iter().any(|c| hooks_path(c))
                || (call.sub == Some("config") && call.args.iter().any(|a| hooks_path(a)))
            {
                return refuse("the hooks that check this agent's commits stay where they are");
            }
            if call
                .args
                .iter()
                .any(|a| *a == "--no-verify" || (call.sub == Some("commit") && *a == "-n"))
            {
                return refuse("the hooks that check this agent's commits are never skipped");
            }
            for d in &call.dirs {
                if !resolve(&dir, d).is_some_and(|p| inside(&p)) {
                    return refuse(&format!(
                        "git runs in this worktree or under {temp_shown}, never in another \
                         repository or checkout"
                    ));
                }
            }
        }
        if let Some(first) = words.first()
            && (first == "cd" || first == "pushd")
            && runs_tool
        {
            match words.get(1) {
                Some(to) => match resolve(&dir, to) {
                    Some(next) if inside(&next) => dir = next,
                    _ => return refuse(&folder_refusal),
                },
                None => return refuse(&folder_refusal),
            }
        }
        if let Some(board) = board {
            let board = project::normalize(board);
            let verb = words.first().is_some_and(|w| {
                ["rm", "mv", "cp", "tee", "truncate", "touch", "dd"].contains(&w.as_str())
                    || (w == "sed" && words.iter().any(|a| a.starts_with("-i")))
            });
            // What the command writes: a write verb's arguments, and every redirection's target.
            let mut targets: Vec<&str> = Vec::new();
            if verb {
                targets.extend(
                    words[1..]
                        .iter()
                        .map(String::as_str)
                        .filter(|w| !w.starts_with('-')),
                );
            }
            for (i, w) in words.iter().enumerate() {
                if let Some(at) = w.find('>') {
                    let rest = w[at..].trim_start_matches('>');
                    if rest.is_empty() {
                        targets.extend(words.get(i + 1).map(String::as_str));
                    } else if !rest.starts_with('&') {
                        targets.push(rest);
                    }
                }
            }
            if targets.iter().any(|w| {
                resolve(&dir, w).is_some_and(|p| project::normalize(&p).starts_with(&board))
            }) {
                return refuse("the board is written only through kanbanr");
            }
        }
    }
    if names_a_project && !temp_board {
        return refuse(&format!(
            "{board_refusal}. `KANBANR_PROJECT` is for a temporary board: give `--data-dir \
             {temp_shown}/…` in the same command"
        ));
    }
    None
}

/// `kanbanr scope …` (FEAT-214).
fn run_scope(cli: &Cli, client: &Backend, cmd: &ScopeCmd) -> anyhow::Result<()> {
    use kanbanr_core::agentscope::{self, ProcessScope};
    let p = require_project(cli)?;
    let base = format!("/projects/{p}/scopes");
    let print_scope = |resp: &str, said: String| -> anyhow::Result<()> {
        if cli.json {
            println!("{}", pretty(resp));
        } else {
            println!("{said}");
        }
        Ok(())
    };
    match cmd {
        ScopeCmd::Issue {
            role,
            code,
            duration,
            note,
            worktree,
            task,
        } => {
            let root = code_repo();
            let hooks_ready = root
                .as_deref()
                .is_some_and(|r| scm::hooks_installed(r) && scm::push_hook_installed(r));
            let claude_hooks_ready = root
                .as_deref()
                .is_some_and(hooks::identifying_hooks_registered);
            let mut body = json!({
                "role": role,
                "item": code,
                "hooks_ready": hooks_ready,
                "claude_hooks_ready": claude_hooks_ready,
            });
            if let Some(d) = duration {
                body["hours"] = json!(parse_hours(d)?);
            }
            if let Some(n) = note {
                body["note"] = json!(n);
            }
            if let Some(w) = worktree {
                body["worktree"] = json!(project::normalize(w).to_string_lossy());
            }
            if let Some(t) = task {
                body["task"] = json!(t);
            }
            let resp = client.write_in(Method::Post, &base, Some(body), root.as_deref())?;
            if cli.json {
                println!("{}", pretty(&resp));
                return Ok(());
            }
            let v: Value = serde_json::from_str(&resp)?;
            let s = &v["scope"];
            let made = if v["branch_created"].as_bool().unwrap_or(false) {
                format!(" — created {}", s["branch"].as_str().unwrap_or_default())
            } else {
                String::new()
            };
            let task = s["task"]
                .as_str()
                .map(|t| format!(" {t}"))
                .unwrap_or_default();
            println!(
                "issued {} ({}, {}{task}){made}. Put this at the top of the agent's brief, \
                 verbatim:\n",
                s["id"].as_str().unwrap_or_default(),
                s["role"].as_str().unwrap_or_default(),
                s["item"].as_str().unwrap_or_default()
            );
            print!("{}", v["brief"].as_str().unwrap_or_default());
            Ok(())
        }
        ScopeCmd::Claim { id } => {
            let root = code_repo().ok_or_else(|| {
                anyhow::anyhow!("not inside a git repository: claim from the agent's worktree")
            })?;
            let resp = client.write_in(
                Method::Post,
                &format!("{base}/{id}/claim"),
                Some(json!({})),
                Some(&root),
            )?;
            let v: Value = serde_json::from_str(&resp)?;
            let on = v["branch"]
                .as_str()
                .map(|b| format!(", on {b}"))
                .unwrap_or_default();
            print_scope(
                &resp,
                format!(
                    "claimed {id}: this worktree works under it{on} until {}",
                    v["expires_at"].as_str().unwrap_or_default()
                ),
            )
        }
        ScopeCmd::Here => {
            let cwd = std::env::current_dir()?;
            let scope = process_scope(client, &cwd);
            if cli.json {
                let v = match &scope {
                    ProcessScope::Unscoped => json!({ "state": "unscoped" }),
                    ProcessScope::Scoped(s) => json!({
                        "state": "scoped",
                        "scope": agentscope::ScopeView::new(s, &kanbanr_core::now_rfc3339()),
                    }),
                    ProcessScope::Refused { why, may_claim } => {
                        json!({ "state": "refused", "why": why, "may_claim": may_claim })
                    }
                };
                println!("{}", serde_json::to_string_pretty(&v)?);
                return Ok(());
            }
            match scope {
                ProcessScope::Unscoped => println!("no agent scope applies here"),
                ProcessScope::Scoped(s) => {
                    println!(
                        "agent scope {} ({}, {}) applies here, until {}",
                        s.id,
                        s.role.name(),
                        s.item,
                        s.expires_at
                    );
                    let ops: Vec<&str> = s.operations.iter().map(|o| o.as_str()).collect();
                    println!(
                        "it allows: {}",
                        if ops.is_empty() {
                            "reading only".to_string()
                        } else {
                            ops.join(", ")
                        }
                    );
                    if let Some(b) = &s.branch {
                        println!("commits:   on {b}, each naming {}", s.item);
                    }
                }
                ProcessScope::Refused { why, .. } => println!("{why}"),
            }
            Ok(())
        }
        ScopeCmd::List { all, item } => {
            if cli.json {
                let scopes = scopes_listed(client, &p, *all, item.as_deref())?;
                println!("{}", serde_json::to_string_pretty(&scopes)?);
                return Ok(());
            }
            print!("{}", scope_list_text(client, &p, *all, item.as_deref())?);
            Ok(())
        }
        ScopeCmd::Show { id } => {
            let resp = client.get(&format!("{base}/{id}"))?;
            if cli.json {
                println!("{}", pretty(&resp));
                return Ok(());
            }
            let v: Value = serde_json::from_str(&resp)?;
            for k in [
                "id",
                "role",
                "item",
                "state",
                "operations",
                "branch",
                "base",
                "issued_by",
                "issued_at",
                "expires_at",
                "note",
                "worktree",
                "claimed_at",
                "revoked_by",
                "revoked_at",
                "revoked_reason",
            ] {
                let value = match &v[k] {
                    Value::Null => continue,
                    Value::String(s) if s.is_empty() => continue,
                    Value::String(s) => s.clone(),
                    Value::Array(a) => a
                        .iter()
                        .filter_map(|x| x.as_str())
                        .collect::<Vec<_>>()
                        .join(", "),
                    other => other.to_string(),
                };
                println!("{k:<15} {value}");
            }
            Ok(())
        }
        ScopeCmd::Brief { id } => {
            print!("{}", client.get(&format!("{base}/{id}/brief"))?);
            Ok(())
        }
        ScopeCmd::Revoke { id, reason } => {
            let repo = scm::repo_root();
            let resp = client.write_in(
                Method::Post,
                &format!("{base}/{id}/revoke"),
                Some(json!({ "reason": reason.clone().unwrap_or_default() })),
                repo.as_deref(),
            )?;
            let deleted = serde_json::from_str::<Value>(&resp)
                .ok()
                .and_then(|v| v["branch_deleted"].as_str().map(str::to_string))
                .map(|b| format!("\ndeleted its merged agent branch {b}"))
                .unwrap_or_default();
            print_scope(
                &resp,
                format!(
                    "revoked {id}: nothing more is recorded under it\nthe agent's next tool call is refused{deleted}"
                ),
            )
        }
        ScopeCmd::Renew { id, duration } => {
            let hours = parse_hours(duration)?;
            let resp = client.write(
                Method::Post,
                &format!("{base}/{id}/renew"),
                Some(json!({ "hours": hours })),
            )?;
            let v: Value = serde_json::from_str(&resp)?;
            print_scope(
                &resp,
                format!(
                    "renewed {id} until {}",
                    v["expires_at"].as_str().unwrap_or_default()
                ),
            )
        }
        ScopeCmd::Drift { brief } => {
            if cli.json {
                let drift = scope_drift(client, &p, *brief)?;
                println!("{}", serde_json::to_string_pretty(&drift)?);
                return Ok(());
            }
            print!("{}", scope_drift_text(client, &p, *brief)?);
            Ok(())
        }
    }
}

/// The scopes `kanbanr scope list` shows: those in force, or every one with `all`.
fn scopes_listed(
    client: &Backend,
    p: &str,
    all: bool,
    item: Option<&str>,
) -> anyhow::Result<Vec<Value>> {
    let resp = client.get(&format!("/projects/{p}/scopes"))?;
    let mut scopes: Vec<Value> = serde_json::from_str(&resp)?;
    scopes.retain(|s| {
        let state = s["state"].as_str().unwrap_or_default();
        (all || state == "issued" || state == "active") && item.is_none_or(|i| s["item"] == i)
    });
    Ok(scopes)
}

/// The text `kanbanr scope list` prints, also gathered by `kanbanr recover` (DEF-093).
fn scope_list_text(
    client: &Backend,
    p: &str,
    all: bool,
    item: Option<&str>,
) -> anyhow::Result<String> {
    use std::fmt::Write as _;
    let scopes = scopes_listed(client, p, all, item)?;
    let mut out = String::new();
    if scopes.is_empty() {
        let _ = writeln!(
            out,
            "(no agent scopes{})",
            if all { "" } else { " in force" }
        );
    }
    for s in &scopes {
        let f = |k: &str| s[k].as_str().unwrap_or_default().to_string();
        let tail = match f("state").as_str() {
            "revoked" => format!("revoked: {}", f("revoked_reason")),
            "expired" => format!("expired {}", f("expires_at")),
            _ => format!("until {}", f("expires_at")),
        };
        let _ = writeln!(
            out,
            "{}  {:<6} {:<10} {:<8} {}{}  {tail}",
            f("id"),
            f("role"),
            f("item"),
            f("state"),
            if f("branch").is_empty() {
                "-".to_string()
            } else {
                f("branch")
            },
            s["worktree"]
                .as_str()
                .map(|w| format!(" in {w}"))
                .unwrap_or_default(),
        );
    }
    Ok(out)
}

/// The agent work ahead of the board (`kanbanr scope drift`); with `brief`, nothing rather than
/// an error outside a repository or when the drift cannot be read.
fn scope_drift(
    client: &Backend,
    p: &str,
    brief: bool,
) -> anyhow::Result<Vec<kanbanr_core::agentscope::Drift>> {
    let Some(root) = scm::repo_root() else {
        if brief {
            return Ok(Vec::new());
        }
        anyhow::bail!("not inside a git repository: run it from the project folder");
    };
    match kanbanr_core::agentscope::drift(client.store(), p, &root, &kanbanr_core::now_rfc3339()) {
        Ok(d) => Ok(d),
        Err(_) if brief => Ok(Vec::new()),
        Err(e) => anyhow::bail!("{e}"),
    }
}

/// The text `kanbanr scope drift` prints, also gathered by `kanbanr recover` (DEF-093).
fn scope_drift_text(client: &Backend, p: &str, brief: bool) -> anyhow::Result<String> {
    use std::fmt::Write as _;
    let drift = scope_drift(client, p, brief)?;
    let footprints = scope_footprints(client, p);
    let mut out = String::new();
    if drift.is_empty() && footprints.is_empty() && !brief {
        out.push_str("no agent work is ahead of the board\n");
    }
    for d in &drift {
        let _ = writeln!(out, "{}", d.line());
    }
    // A task whose commits touched files it did not declare, or left its files untouched
    // (FTR-060): one line each under --brief, one per kind otherwise.
    for f in &footprints {
        if brief {
            let _ = writeln!(out, "{}", f.line());
        } else {
            for l in f.lines() {
                let _ = writeln!(out, "{l}");
            }
        }
    }
    Ok(out)
}

/// The task footprints that drifted (FTR-060); none outside a git repository or when git cannot
/// be read, as `scope drift --brief` treats branch drift.
fn scope_footprints(client: &Backend, p: &str) -> Vec<kanbanr_core::agentscope::Footprint> {
    scm::repo_root()
        .and_then(|root| kanbanr_core::agentscope::footprints(client.store(), p, &root).ok())
        .unwrap_or_default()
}

/// Search features with rich filters + full-text, in one project or across all. (FEAT-032)
fn run_query(cli: &Cli, client: &Backend, args: &QueryArgs) -> anyhow::Result<()> {
    // Assemble the query string from the set filters, percent-encoding each value.
    fn push(params: &mut Vec<String>, k: &str, v: &str) {
        params.push(format!("{k}={}", urlencode(v)));
    }
    let mut params: Vec<String> = Vec::new();
    if let Some(s) = &args.status {
        push(&mut params, "status", s);
    }
    if let Some(s) = &args.milestone {
        push(&mut params, "milestone", s);
    }
    if let Some(s) = &args.kind {
        push(&mut params, "kind", s);
    }
    if let Some(s) = &args.priority {
        push(&mut params, "priority", s);
    }
    if let Some(s) = &args.goal {
        push(&mut params, "goal", s);
    }
    if let Some(s) = &args.gap {
        push(&mut params, "gap", s);
    }
    if let Some(labels) = &args.label
        && !labels.is_empty()
    {
        push(&mut params, "label", &labels.join(","));
    }
    if let Some(s) = &args.assignee {
        push(&mut params, "assignee", s);
    }
    if let Some(s) = &args.team {
        push(&mut params, "team", s);
    }
    if let Some(s) = &args.due_before {
        push(&mut params, "due_before", s);
    }
    if let Some(s) = &args.due_after {
        push(&mut params, "due_after", s);
    }
    if args.ready {
        params.push("ready=1".to_string());
    }
    if args.blocked {
        params.push("blocked=1".to_string());
    }
    if let Some(s) = &args.text {
        push(&mut params, "text", s);
    }
    if args.full_text {
        params.push("full_text=1".to_string());
    }
    let qs = params.join("&");

    let path = if args.all_projects {
        format!("/query?{qs}")
    } else {
        let p = require_project(cli)?;
        format!("/projects/{p}/query?{qs}")
    };
    let resp = client.get(&path)?;
    if cli.json {
        println!("{}", pretty(&resp));
    } else if let Ok(Value::Array(arr)) = serde_json::from_str::<Value>(&resp) {
        if arr.is_empty() {
            println!("(no matching features)");
        }
        for h in arr {
            println!(
                "{:<22} {:<12} {:<10} {}",
                h["id"].as_str().unwrap_or(""),
                h["status"].as_str().unwrap_or(""),
                h["milestone"].as_str().unwrap_or(""),
                h["title"].as_str().unwrap_or("")
            );
        }
    }
    Ok(())
}

/// Rebuild the per-project index cache (FEAT-033). Maintenance write: rebuilds index.yaml from the
/// source-of-truth feature files for the selected project (or every project with --all-projects).
fn run_index(cli: &Cli, client: &Backend, all_projects: bool) -> anyhow::Result<()> {
    let ids = if all_projects {
        client.list_projects()?
    } else {
        vec![require_project(cli)?]
    };
    client.rebuild_index(&ids)?;
    if cli.json {
        println!("{}", json!({ "rebuilt": ids }));
    } else if ids.is_empty() {
        println!("(no projects)");
    } else {
        for id in &ids {
            println!("rebuilt index for {id}");
        }
    }
    Ok(())
}

/// `kanbanr plan`'s arguments (FTR-061).
struct PlanArgs {
    sprint: Option<String>,
    release: Option<String>,
    milestone: Option<String>,
    open: bool,
    lanes: Option<Vec<usize>>,
    slots: Option<usize>,
    build_share: Option<f64>,
    actuals: bool,
}

/// The query `GET /projects/{p}/plan/flow` takes for `args`: only what was given.
fn plan_flow_query(args: &PlanArgs) -> String {
    let mut q: Vec<String> = Vec::new();
    let scope = if let Some(c) = &args.sprint {
        Some(format!("sprint:{c}"))
    } else if let Some(v) = &args.release {
        Some(format!("release:{v}"))
    } else if let Some(m) = &args.milestone {
        Some(format!("milestone:{m}"))
    } else if args.open {
        Some("open".to_string())
    } else {
        None
    };
    if let Some(scope) = scope {
        q.push(format!("scope={}", urlencode(&scope)));
    }
    if let Some(lanes) = &args.lanes {
        let list: Vec<String> = lanes.iter().map(|n| n.to_string()).collect();
        q.push(format!("lanes={}", list.join(",")));
    }
    if let Some(n) = args.slots {
        q.push(format!("slots={n}"));
    }
    if let Some(f) = args.build_share {
        q.push(format!("build_share={f}"));
    }
    if q.is_empty() {
        String::new()
    } else {
        format!("?{}", q.join("&"))
    }
}

/// Agent-hours as the plan prints them: minutes under 1 h (`45 min`), else hours to one decimal.
fn plan_hours(h: f64) -> String {
    if h < 1.0 {
        format!("{} min", (h * 60.0).round() as u64)
    } else {
        format!("{h:.1} h")
    }
}

/// A date a person set, `YYYY-MM-DD`, as `4 Dec 2026`; anything else as it is.
fn plan_date(d: &str) -> String {
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let parts: Vec<&str> = d.splitn(3, '-').collect();
    match (
        parts.first().and_then(|y| y.parse::<u32>().ok()),
        parts.get(1).and_then(|m| m.parse::<usize>().ok()),
        parts
            .get(2)
            .and_then(|x| x.get(..2))
            .and_then(|x| x.parse::<u32>().ok()),
    ) {
        (Some(y), Some(m @ 1..=12), Some(day)) => format!("{day} {} {y}", MONTHS[m - 1]),
        _ => d.to_string(),
    }
}

/// What a blocked task waits on, in words (FTR-060's texts).
fn plan_wait_text(id: &str, w: &Value) -> String {
    if let Some(t) = w["Dependency"].as_str() {
        return format!("waits on {t}");
    }
    if let Some(c) = w.get("Conflict") {
        let task = c["task"].as_str().unwrap_or("?");
        let paths: Vec<&str> = c["paths"]
            .as_array()
            .map(|a| a.iter().filter_map(Value::as_str).collect())
            .unwrap_or_default();
        return if paths.is_empty() {
            format!("{task} is in progress in the same item, and its files are not recorded")
        } else {
            format!("writes {}, which {task} is writing", paths.join(", "))
        };
    }
    if let Some(status) = w["ItemNotAtBuild"].as_str() {
        let item = id.split('/').next().unwrap_or(id);
        return format!("{item} is in {status}, not at the build stage");
    }
    if let Some(t) = w["UnknownFootprint"].as_str() {
        return format!("it records no files, and {t} of its item is in progress");
    }
    w.to_string()
}

/// `kanbanr plan` (FTR-061): the flow plan the Plan page's Flow panel shows, as plain text, and
/// with `--actuals` each task's actuals from the task log.
fn run_plan(cli: &Cli, client: &Backend, args: &PlanArgs) -> anyhow::Result<()> {
    let p = require_project(cli)?;
    let resp = client.get(&format!("/projects/{p}/plan/flow{}", plan_flow_query(args)))?;
    let mut plan: Value = serde_json::from_str(&resp)?;
    let actuals = if args.actuals {
        let events = kanbanr_core::tasklog::read_all(client.store().data_dir(), &p);
        Some(kanbanr_core::tasklog::actuals(
            &events,
            &kanbanr_core::now_rfc3339(),
        ))
    } else {
        None
    };
    if cli.json {
        if let Some(a) = &actuals {
            plan["actuals"] = serde_json::to_value(a)?;
        }
        println!("{}", serde_json::to_string_pretty(&plan)?);
        return Ok(());
    }
    let f = |k: &str| plan[k].as_f64().unwrap_or(0.0);
    let list = |k: &str| plan[k].as_array().cloned().unwrap_or_default();
    let (running, ready, blocked) = (list("running"), list("ready"), list("blocked"));
    println!("Plan for {}", plan["scope"].as_str().unwrap_or("?"));
    if f("total_h") == 0.0 && running.is_empty() && ready.is_empty() && blocked.is_empty() {
        println!("No tasks to plan. Ask your agent to break the sprint's items into tasks.");
    } else {
        println!(
            "Remaining {:.1} agent-h · critical path {} over {} tasks · up to {} at once",
            f("remaining_h"),
            plan_hours(f("critical_h")),
            list("critical_path").len(),
            plan["widest"].as_u64().unwrap_or(0)
        );
        println!(
            "Done {} of {} in all",
            plan_hours(f("done_h")),
            plan_hours(f("total_h"))
        );
        let critical: Vec<&str> = plan["critical_path"]
            .as_array()
            .map(|a| a.iter().filter_map(Value::as_str).collect())
            .unwrap_or_default();
        if !critical.is_empty() {
            println!("Critical path: {}", critical.join(" → "));
        }
        println!("\nRunning");
        if running.is_empty() {
            println!("  (none)");
        }
        for r in &running {
            let elapsed = r["elapsed_h"].as_f64().unwrap_or(0.0);
            let time = match r["estimate_h"].as_f64() {
                Some(e) => format!("{} of {}", plan_hours(elapsed), plan_hours(e)),
                None => format!("{} so far", plan_hours(elapsed)),
            };
            let mut line = format!(
                "  {}  {}",
                r["id"].as_str().unwrap_or("?"),
                r["text"].as_str().unwrap_or("")
            );
            if let Some(scope) = r["scope"].as_str() {
                line.push_str(&format!("  {scope}"));
            }
            line.push_str(&format!("  {time}"));
            if r["over"].as_bool().unwrap_or(false) {
                line.push_str("  over");
            }
            println!("{line}");
        }
        println!("\nReady");
        if ready.is_empty() {
            println!("  (none)");
        }
        for r in &ready {
            println!(
                "  {} {}  {}  chain {}",
                if r["critical"].as_bool().unwrap_or(false) {
                    "*"
                } else {
                    " "
                },
                r["id"].as_str().unwrap_or("?"),
                r["text"].as_str().unwrap_or(""),
                plan_hours(r["chain_h"].as_f64().unwrap_or(0.0))
            );
        }
        println!("\nBlocked");
        if blocked.is_empty() {
            println!("  (none)");
        }
        for b in &blocked {
            let id = b["id"].as_str().unwrap_or("?");
            println!("  {id}");
            for w in b["waits"].as_array().into_iter().flatten() {
                println!("    {}", plan_wait_text(id, w));
            }
        }
        println!("\nForecast (hours from now)");
        for fc in list("forecasts") {
            let lanes = fc["lanes"].as_u64().unwrap_or(0);
            let slots = fc["slots"].as_u64().unwrap_or(0);
            let effective = fc["effective_lanes"].as_u64().unwrap_or(lanes);
            let mut line = format!(
                "  {lanes} {} · {slots} build {} → {}",
                if lanes == 1 { "lane" } else { "lanes" },
                if slots == 1 { "slot" } else { "slots" },
                plan_hours(fc["finish_h"].as_f64().unwrap_or(0.0))
            );
            if effective < lanes {
                line.push_str(&format!(" (slots allow {effective})"));
            }
            println!("{line}");
        }
        println!(
            "  critical path {}: the least it can take however many lanes run",
            plan_hours(f("critical_h"))
        );
    }
    let names = |k: &str| -> Vec<String> {
        list(k)
            .iter()
            .filter_map(|v| v.as_str().map(str::to_string))
            .collect()
    };
    let (unestimated, untasked, outside) = (
        names("unestimated"),
        names("untasked_items"),
        names("outside"),
    );
    let share = format!(
        "build share {} ({})",
        f("build_share"),
        if args.build_share.is_some() {
            "given"
        } else if plan["build_share_measured"].as_bool().unwrap_or(false) {
            "measured"
        } else {
            "assumed"
        }
    );
    println!("\nNotes");
    if !unestimated.is_empty() {
        println!(
            "  {} {} no estimate (counted as 1 h): {}",
            unestimated.len(),
            if unestimated.len() == 1 {
                "task has"
            } else {
                "tasks have"
            },
            unestimated.join(", ")
        );
    }
    if !untasked.is_empty() {
        println!(
            "  {} {} no tasks: {}",
            untasked.len(),
            if untasked.len() == 1 {
                "item has"
            } else {
                "items have"
            },
            untasked.join(", ")
        );
    }
    if !outside.is_empty() {
        println!(
            "  open tasks outside the scope that its tasks wait on ({}): {}",
            outside.len(),
            outside.join(", ")
        );
    }
    println!("  {share}");
    let dates = list("dates");
    if !dates.is_empty() {
        println!("\nDates a person set");
        for d in &dates {
            println!(
                "  {} {} (set by the person)",
                d["what"].as_str().unwrap_or("?"),
                plan_date(d["date"].as_str().unwrap_or(""))
            );
        }
    }
    if let Some(actuals) = actuals {
        println!("\nActuals (task log)");
        if actuals.is_empty() {
            println!("  (no task state changes recorded yet)");
        }
        let ms = |n: u64| plan_hours(n as f64 / 3_600_000.0);
        for (id, a) in &actuals {
            let mut line = format!(
                "  {id}  agent {}  build {}  wait {}  rework {}  red builds {}",
                ms(a.agent_ms),
                ms(a.build_ms),
                ms(a.wait_ms),
                a.rework,
                a.red_builds
            );
            if let Some(t) = a.tokens {
                line.push_str(&format!("  tokens {t}"));
            }
            if let Some(c) = a.cost_usd {
                line.push_str(&format!("  ${c:.2}"));
            }
            if a.running_since.is_some() {
                line.push_str("  running");
            }
            println!("{line}");
        }
    }
    Ok(())
}

/// Print a `ready`/`blocked` list (portfolio-wide or for the current project).
fn run_readiness(
    cli: &Cli,
    client: &Backend,
    which: &str,
    all_projects: bool,
) -> anyhow::Result<()> {
    let path = if all_projects {
        format!("/{which}")
    } else {
        let p = require_project(cli)?;
        format!("/projects/{p}/{which}")
    };
    let resp = client.get(&path)?;
    print_id_list(cli, &resp, &format!("(no {which} features)"));
    Ok(())
}

/// Print a JSON array of qualified ids as a list (or raw JSON under --json).
fn print_id_list(cli: &Cli, resp: &str, empty: &str) {
    if cli.json {
        println!("{}", pretty(resp));
    } else if let Ok(Value::Array(arr)) = serde_json::from_str::<Value>(resp) {
        if arr.is_empty() {
            println!("{empty}");
        }
        for id in arr {
            if let Some(s) = id.as_str() {
                println!("{s}");
            }
        }
    }
}

/// `kanbanr migrate` (FEAT-187): core migrates and commits; this says what it did.
fn run_migrate(cli: &Cli, client: &Backend) -> anyhow::Result<()> {
    let report = client.migrate()?;
    for w in &report.push_failures {
        eprintln!("kanbanr: {w}");
    }
    if cli.json {
        println!("{}", serde_json::to_string_pretty(&report)?);
        return Ok(());
    }
    if report.projects.is_empty() {
        println!(
            "the board is at schema {}: nothing to migrate",
            report.schema
        );
        return Ok(());
    }
    let ids: Vec<String> = report
        .projects
        .iter()
        .map(|p| format!("{} (from {})", p.id, p.from))
        .collect();
    println!(
        "migrated {} project(s) to schema {}: {}",
        report.projects.len(),
        report.schema,
        ids.join(", ")
    );
    if !report.history {
        println!("  the board has no git history to read, so no revision could be verified");
    }
    println!(
        "  {} revision(s) re-pinned from the board's history; {} file(s) rewritten",
        report.repinned, report.files_rewritten
    );
    let current: Vec<_> = report.unverified_current().collect();
    if !report.unverified.is_empty() {
        println!(
            "  {} revision(s) could not be verified and now read as lapsed; {} of them decide \
             something now:",
            report.unverified.len(),
            current.len()
        );
        for u in current {
            match &u.code {
                Some(code) => println!("    {}/{code}: {} — give it again", u.project, u.what),
                None => println!(
                    "    {}: its process — apply it again with `kanbanr process update`",
                    u.project
                ),
            }
        }
    }
    println!(
        "  {}",
        if report.committed {
            "committed: \"migrate board to schema 5: canonical revisions, files rewritten\""
        } else {
            "nothing changed on disk, so nothing was committed"
        }
    );
    Ok(())
}

/// `kanbanr drift` (FTR-013): every flag, grouped by linked text. A read; it reports and never
/// fails on what it finds.
/// `kanbanr position` (FTR-003): the checkout's live position, with no board needed. The repository
/// is named by the board's project id, or by the folder when there is no board.
fn run_position(cli: &Cli) -> anyhow::Result<()> {
    let root = code_repo().ok_or_else(|| anyhow::anyhow!("not inside a git repository"))?;
    let repo = if no_board_here(cli).is_some() {
        eprintln!("repo: named after the folder; no board here");
        root.file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "repo".to_string())
    } else {
        require_project(cli)?
    };
    let answer = kanbanr_core::position::position_answer(&root, &repo)?;
    if cli.json {
        println!("{}", serde_json::to_string(&answer)?);
        return Ok(());
    }
    let branch = coderepo::current_branch(&root).unwrap_or_else(|| "(detached)".to_string());
    println!("{}", answer.text);
    println!("repo:    {}", answer.live.repo);
    println!("branch:  {branch}");
    println!(
        "commit:  {}",
        answer
            .live
            .commit
            .as_deref()
            .unwrap_or("none (no commit yet)")
    );
    println!("changed: {} uncommitted path(s)", answer.changed.len());
    for c in answer.changed.iter().take(20) {
        let in_head = answer.live.commit.is_some()
            && coderepo::git(&root, &["cat-file", "-e", &format!("HEAD:{}", c.path)]).is_ok();
        let (mark, blob) = match (&c.blob, in_head) {
            (None, _) => ('D', String::new()),
            (Some(b), true) => ('M', format!("  <- blob {}", &b[..8.min(b.len())])),
            (Some(b), false) => ('A', format!("  <- blob {}", &b[..8.min(b.len())])),
        };
        println!("  {mark} {}{blob}", c.path);
    }
    if answer.changed.len() > 20 {
        println!("  ... and {} more", answer.changed.len() - 20);
    }
    Ok(())
}

/// `kanbanr view <op>` (FTR-003): exit 2 for a position text that is not one, 6 for a position no
/// checkout here holds.
fn run_view(
    cli: &Cli,
    client: &Backend,
    op: &str,
    root: &str,
    max_nodes: usize,
    at: Option<&str>,
) -> anyhow::Result<()> {
    if op != "docs" {
        eprintln!("kanbanr: unknown view '{op}' (the views are: docs)");
        std::process::exit(2);
    }
    let p = require_project(cli)?;
    if let Some(text) = at
        && let Err(e) = kanbanr_core::position::PositionRef::parse(&p, text)
    {
        eprintln!("kanbanr: {e}");
        std::process::exit(2);
    }
    let repo = code_repo().ok_or_else(|| {
        anyhow::anyhow!("a view reads the code repository: run it from the project folder")
    })?;
    let mut path = format!(
        "/projects/{p}/views/docs?root={}&max-nodes={max_nodes}",
        urlencode(root)
    );
    if let Some(text) = at {
        path.push_str(&format!("&at={}", urlencode(text)));
    }
    let resp = match client.get_in(&path, Some(&repo)) {
        Ok(r) => r,
        Err(e) => {
            if let Some(kanbanr_core::CoreError::PositionUnavailable { wanted, available }) =
                e.downcast_ref::<kanbanr_core::CoreError>()
            {
                if cli.json {
                    println!(
                        "{}",
                        serde_json::json!({
                            "error": "position-unavailable",
                            "wanted": wanted,
                            "available": available,
                        })
                    );
                } else {
                    eprintln!("kanbanr: {e}");
                }
                std::process::exit(6);
            }
            return Err(e);
        }
    };
    let answer: kanbanr_core::views::ViewAnswer = serde_json::from_str(&resp)?;
    if cli.json {
        println!("{resp}");
        return Ok(());
    }
    print!("{}", answer.mermaid);
    match (&answer.view_id, answer.exact) {
        (Some(id), true) => println!("view: {id}"),
        _ => {
            let why = answer.warnings.first().map_or("see the warnings", |w| w);
            println!("not exact ({why})");
        }
    }
    if let Some(pos) = answer.positions.first() {
        println!("at: {}", pos.text());
    }
    for w in &answer.warnings {
        eprintln!("warning: {w}");
    }
    Ok(())
}

fn run_drift(
    cli: &Cli,
    client: &Backend,
    since: Option<&str>,
    item: Option<&str>,
) -> anyhow::Result<()> {
    let p = require_project(cli)?;
    let mut query = Vec::new();
    if let Some(since) = since {
        query.push(format!("since={}", urlencode(since)));
    }
    if let Some(item) = item {
        query.push(format!("item={}", urlencode(item)));
    }
    let path = if query.is_empty() {
        format!("/projects/{p}/drift")
    } else {
        format!("/projects/{p}/drift?{}", query.join("&"))
    };
    let repo =
        code_repo().ok_or_else(|| anyhow::anyhow!("{}", kanbanr_core::docdrift::NEEDS_REPO))?;
    let resp = client.get_in(&path, Some(&repo))?;
    if cli.json {
        println!("{resp}");
        return Ok(());
    }
    let report: kanbanr_core::docdrift::Report = serde_json::from_str(&resp)?;
    let from = if report.since.is_empty() {
        "all history".to_string()
    } else {
        format!("since {}", report.since)
    };
    if report.flags.is_empty() {
        println!(
            "No linked doc or item names something changed ({from}); generated {}.",
            report.generated_at
        );
        return Ok(());
    }
    println!(
        "Docs and items that name something changed ({from}); generated {}.",
        report.generated_at
    );
    for flag in &report.flags {
        println!("\n{}", flag.heading());
        for line in flag.lines() {
            println!("  {line}");
        }
    }
    Ok(())
}

/// `kanbanr katalogr status` (FTR-016): the link's state as one sentence, and the position a
/// doc's query blocks would be asked at. Exits 0 whatever it finds.
fn run_katalogr_status(cli: &Cli, client: &Backend, json: bool) -> anyhow::Result<()> {
    let p = require_project(cli)?;
    let resp = client.get_in(&format!("/projects/{p}/katalogr"), code_repo().as_deref())?;
    let answer: Value = serde_json::from_str(&resp)?;
    if json {
        println!("{}", serde_json::to_string_pretty(&answer)?);
        return Ok(());
    }
    let state = &answer["state"];
    let url = state["url"].as_str().unwrap_or_default();
    let said = |key: &str| state[key].as_str().unwrap_or_default().to_string();
    let sentence = match state["state"].as_str() {
        Some("ready") => {
            let who = match said("katalogr").as_str() {
                "" => "katalogr".to_string(),
                v => format!("katalogr {v}"),
            };
            format!(
                "{who} is running at {url} (contract {})",
                state["contract"].as_u64().unwrap_or(0)
            )
        }
        Some("too_old") => format!("the katalogr at {url} is too old: {}", said("said")),
        _ => format!("katalogr is not running at {url}"),
    };
    println!("{sentence}");
    match answer["position"].as_str().filter(|s| !s.is_empty()) {
        Some(position) => println!(
            "position: {position} ({})",
            answer["position_from"].as_str().unwrap_or_default()
        ),
        None => println!(
            "position: none ({})",
            answer["position_from"].as_str().unwrap_or_default()
        ),
    }
    Ok(())
}

fn run_doctor(cli: &Cli, client: &Backend, all_projects: bool) -> anyhow::Result<()> {
    let (resp, scope) = if all_projects {
        let ids: Vec<Value> = serde_json::from_str(&client.get("/projects")?)?;
        let ids = ids
            .iter()
            .filter_map(|v| v["id"].as_str().or(v["name"].as_str()).map(String::from))
            .collect();
        (client.get("/doctor")?, ids)
    } else {
        let p = require_project(cli)?;
        // With the git model on, doctor checks the branches too, in this repository (FEAT-191).
        (
            client.get_in(&format!("/projects/{p}/doctor"), code_repo().as_deref())?,
            vec![p],
        )
    };
    let mut report: Value = serde_json::from_str(&resp)?;
    // FTR-059 R-1, R-8: in a tracked repository, a kanbanr hook that does not run is a warning.
    if !all_projects
        && let Some(p) = scope.first()
        && let Some(root) = code_repo()
        && project::find_marker(&root, project::home_dir().as_deref()).is_some()
        && let Some(issues) = report["issues"].as_array_mut()
    {
        let findings = hookhealth::git_hook_findings(&root)
            .into_iter()
            .chain(hookhealth::claude_hook_findings(&root));
        for f in findings {
            issues.push(
                json!({ "severity": "warning", "project": p, "code": null, "message": f.to_string() }),
            );
        }
    }
    // A project on a personal process: only this machine has the process to compare with (FEAT-170).
    for p in scope {
        let Ok(project) = get_project(client, &p) else {
            continue;
        };
        if !matches!(
            project.config.process.as_ref().map(|s| s.library),
            Some(kanbanr_core::config::Library::Personal)
        ) {
            continue;
        }
        if let Some(drift) = project_drift(client, &project)?
            && let Some(issues) = report["issues"].as_array_mut()
        {
            for m in drift.messages() {
                issues.push(
                    json!({ "severity": "warning", "project": p, "code": null, "message": m }),
                );
            }
        }
    }
    if cli.json {
        println!("{}", serde_json::to_string_pretty(&report)?);
        return Ok(());
    }
    let issues = report["issues"].as_array().cloned().unwrap_or_default();
    let errors: Vec<&Value> = issues.iter().filter(|i| i["severity"] == "error").collect();
    let warnings: Vec<&Value> = issues
        .iter()
        .filter(|i| i["severity"] == "warning")
        .collect();
    let print_issue = |i: &Value| {
        let proj = i["project"].as_str().unwrap_or("");
        let code = i["code"]
            .as_str()
            .map(|c| format!(" {c}"))
            .unwrap_or_default();
        let msg = i["message"].as_str().unwrap_or("");
        println!("  {proj}{code}: {msg}");
    };
    if !errors.is_empty() {
        println!("Errors ({}):", errors.len());
        for i in &errors {
            print_issue(i);
        }
    }
    if !warnings.is_empty() {
        println!("Warnings ({}):", warnings.len());
        for i in &warnings {
            print_issue(i);
        }
    }
    // What later stages will ask: counts, not warnings (DEF-021).
    let ahead = report["ahead"].as_array().cloned().unwrap_or_default();
    if !ahead.is_empty() {
        println!("Later stages will ask (not warnings; kanbanr check lists them):");
        for a in &ahead {
            println!(
                "  {} {}: {} item(s), {} thing(s)",
                a["project"].as_str().unwrap_or(""),
                a["stage"].as_str().unwrap_or(""),
                a["items"],
                a["things"]
            );
        }
    }
    if issues.is_empty() {
        println!("clean: no integrity issues found");
    }
    Ok(())
}

fn run_portfolio(cli: &Cli, client: &Backend, cmd: &PortfolioCmd) -> anyhow::Result<()> {
    match cmd {
        PortfolioCmd::Show => {
            let resp = client.get("/portfolio")?;
            if cli.json {
                println!("{}", pretty(&resp));
                return Ok(());
            }
            let v: Value = serde_json::from_str(&resp)?;
            println!("{}", v["name"].as_str().unwrap_or("Portfolio"));
            for prog in v["programs"].as_array().cloned().unwrap_or_default() {
                let projects = prog["projects"]
                    .as_array()
                    .map(|a| {
                        a.iter()
                            .filter_map(|p| p.as_str())
                            .collect::<Vec<_>>()
                            .join(", ")
                    })
                    .unwrap_or_default();
                println!(
                    "  {} [{}]: {projects}",
                    prog["name"].as_str().unwrap_or(""),
                    prog["id"].as_str().unwrap_or("")
                );
            }
            Ok(())
        }
        PortfolioCmd::Rollups => {
            let resp = client.get("/portfolio/rollups")?;
            if cli.json {
                println!("{}", pretty(&resp));
                return Ok(());
            }
            let v: Value = serde_json::from_str(&resp)?;
            let pct = |c: &Value| c["percent"].as_u64().unwrap_or(0);
            println!(
                "{} — {}% ({}/{} tasks)",
                v["portfolio"].as_str().unwrap_or("Portfolio"),
                pct(&v["counts"]),
                v["counts"]["tasks_done"].as_u64().unwrap_or(0),
                v["counts"]["tasks_total"].as_u64().unwrap_or(0),
            );
            for prog in v["programs"].as_array().cloned().unwrap_or_default() {
                println!(
                    "  {} — {}%",
                    prog["name"].as_str().unwrap_or(""),
                    pct(&prog["counts"])
                );
                for proj in prog["projects"].as_array().cloned().unwrap_or_default() {
                    println!(
                        "    {} — {}%",
                        proj["name"].as_str().unwrap_or(""),
                        pct(&proj["counts"])
                    );
                }
            }
            Ok(())
        }
        PortfolioCmd::Board => {
            let resp = client.get("/portfolio/board")?;
            if cli.json {
                println!("{}", pretty(&resp));
                return Ok(());
            }
            let v: Value = serde_json::from_str(&resp)?;
            for lane in v["lanes"].as_array().cloned().unwrap_or_default() {
                let cards = lane["cards"].as_array().cloned().unwrap_or_default();
                println!(
                    "[{}] ({})",
                    lane["disposition"].as_str().unwrap_or(""),
                    cards.len()
                );
                for c in cards {
                    println!(
                        "  {}:{} {} ({})",
                        c["project"].as_str().unwrap_or(""),
                        c["code"].as_str().unwrap_or(""),
                        c["title"].as_str().unwrap_or(""),
                        c["status"].as_str().unwrap_or("")
                    );
                }
            }
            Ok(())
        }
        PortfolioCmd::AddProgram {
            id,
            name,
            description,
            projects,
        } => {
            let project_list: Vec<&str> = projects
                .as_deref()
                .map(|s| {
                    s.split(',')
                        .map(|p| p.trim())
                        .filter(|p| !p.is_empty())
                        .collect()
                })
                .unwrap_or_default();
            let mut body = Map::new();
            body.insert("id".into(), json!(id));
            body.insert("projects".into(), json!(project_list));
            if let Some(n) = name {
                body.insert("name".into(), json!(n));
            }
            if let Some(d) = description {
                body.insert("description".into(), json!(d));
            }
            let resp = client.write(
                Method::Post,
                "/portfolio/programs",
                Some(Value::Object(body)),
            )?;
            print_write(cli, &resp, format!("program {id} saved"));
            Ok(())
        }
    }
}

fn print_write(cli: &Cli, resp: &str, human: String) {
    if cli.json {
        println!("{}", pretty(resp));
    } else if let Some(said) = already_recorded(resp) {
        // A verdict that repeats the latest one records nothing (DEF-028).
        println!("already {said}; nothing recorded");
    } else {
        println!("{human}");
    }
    print_coverage_warnings(cli, resp);
}

/// The sentence of an `already_recorded` answer: who recorded the verdict first, when and from
/// where (DEF-028).
fn already_recorded(resp: &str) -> Option<String> {
    if !resp.contains("already_recorded") {
        return None;
    }
    let v: Value = serde_json::from_str(resp).ok()?;
    v["already_recorded"]["sentence"].as_str().map(String::from)
}

/// The warnings a release-configuration write returned (FTR-020), one per line on stderr. Silent
/// with `--json`, which carries them as `warnings`.
fn print_release_warnings(cli: &Cli, warnings: &Value) {
    if cli.json {
        return;
    }
    for w in warnings
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
    {
        eprintln!("warning: {w}");
    }
}

/// The coverage rules a write now fails (FEAT-197), on stderr: the first ten, then how many more
/// and where to see them all. Silent with `--json`, which carries them as `coverage_warnings`.
fn print_coverage_warnings(cli: &Cli, resp: &str) {
    if cli.json {
        return;
    }
    let Ok(v) = serde_json::from_str::<Value>(resp) else {
        return;
    };
    let found: Vec<&str> = v["coverage_warnings"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|w| w["message"].as_str())
        .collect();
    for message in found.iter().take(10) {
        eprintln!("  coverage: {message}");
    }
    let more = found.len().saturating_sub(10) + v["coverage_more"].as_u64().unwrap_or(0) as usize;
    if more > 0 {
        eprintln!("  … and {more} more — kanbanr doctor");
    }
}

fn run_project(cli: &Cli, client: &Backend, cmd: &ProjectCmd) -> anyhow::Result<()> {
    match cmd {
        ProjectCmd::Init {
            name,
            description,
            statuses,
            displayed_states,
            default_state,
            no_op_states,
            workflow,
        } => {
            // A personal process goes as a file, with where it came from (FEAT-169).
            let personal = match workflow {
                Some(w) => personal_only(client, w)?,
                None => None,
            };
            let (workflow, workflow_file, process) = match personal {
                Some((file, source)) => (None, Some(json!(file)), Some(json!(source))),
                None => (workflow.clone().map(|w| json!(w)), None, None),
            };
            let body = obj(vec![
                ("name", Some(json!(name))),
                ("description", description.clone().map(|d| json!(d))),
                ("workflow", workflow),
                ("workflow_file", workflow_file),
                ("process", process),
                ("statuses", statuses.clone().map(|s| json!(s))),
                (
                    "displayed_states",
                    displayed_states.clone().map(|s| json!(s)),
                ),
                ("default_state", default_state.clone().map(|s| json!(s))),
                ("no_op_states", no_op_states.clone().map(|s| json!(s))),
            ]);
            let resp = client.write(Method::Post, "/projects", Some(body))?;
            print_write(cli, &resp, format!("created project '{name}'"));
            Ok(())
        }
        ProjectCmd::Edit {
            name,
            new_name,
            description,
            repository,
            repository_private,
        } => {
            let body = obj(vec![
                ("name", new_name.clone().map(|n| json!(n))),
                ("description", description.clone().map(|d| json!(d))),
                ("repository", repository.clone().map(|r| json!(r))),
                (
                    "repository_private",
                    repository_private.as_deref().map(|v| json!(v == "on")),
                ),
            ]);
            let resp = client.write(Method::Patch, &format!("/projects/{name}"), Some(body))?;
            print_write(cli, &resp, format!("updated project '{name}'"));
            Ok(())
        }
        ProjectCmd::List => {
            let resp = client.get("/projects")?;
            if cli.json {
                println!("{}", pretty(&resp));
            } else {
                let v: Value = serde_json::from_str(&resp)?;
                if let Some(arr) = v.as_array() {
                    if arr.is_empty() {
                        println!("(no projects)");
                    }
                    for p in arr {
                        println!(
                            "{:<20} {}",
                            p["id"].as_str().unwrap_or(""),
                            p["description"].as_str().unwrap_or("")
                        );
                    }
                }
            }
            Ok(())
        }
        ProjectCmd::Delete { name } => {
            client.write(Method::Delete, &format!("/projects/{name}"), None)?;
            println!("deleted project '{name}'");
            Ok(())
        }
        ProjectCmd::Use { name } => {
            // Keep (or record, with --data-dir) where the board lives alongside the project name.
            let cwd = std::env::current_dir()?;
            let resolved = project::resolve_data_dir_detailed(cli.data_dir.as_deref());
            let data_dir = matches!(resolved.source, DataDirSource::Flag | DataDirSource::Marker)
                .then(|| project::marker_path(&resolved.path, &cwd));
            project::write_marker(
                &cwd,
                &Marker {
                    project: Some(name.clone()),
                    data_dir,
                },
            )?;
            println!("selected project '{name}' (wrote .kanbanr)");
            Ok(())
        }
        ProjectCmd::Export { format } => {
            let p = require_project(cli)?;
            let resp = client.get(&format!("/projects/{p}/export?format={format}"))?;
            println!("{resp}");
            Ok(())
        }
    }
}

fn run_feature(cli: &Cli, client: &Backend, cmd: &FeatureCmd) -> anyhow::Result<()> {
    let p = require_project(cli)?;
    match cmd {
        FeatureCmd::Add {
            title,
            milestone,
            spec,
            spec_file,
            code,
            kind,
            priority,
            start,
            due,
            estimate,
            points,
            found_in,
            assignee,
            team,
            labels,
            depends_on,
        } => {
            let spec = read_spec(spec.clone(), spec_file.clone())?;
            let body = obj(vec![
                ("title", Some(json!(title))),
                ("milestone", Some(json!(milestone))),
                ("specification", spec.map(|s| json!(s))),
                ("code", code.clone().map(|c| json!(c))),
                ("kind", kind.clone().map(|k| json!(k))),
                ("priority", priority.clone().map(|x| json!(x))),
                ("start", start.clone().map(|s| json!(s))),
                ("due", due.clone().map(|d| json!(d))),
                ("estimate_days", estimate.map(|e| json!(e))),
                ("points", points.map(|e| json!(e))),
                ("assignee", assignee.clone().map(|a| json!(a))),
                ("team", team.clone().map(|t| json!(t))),
                ("labels", labels.clone().map(|l| json!(l))),
                ("depends_on", depends_on.clone().map(|d| json!(d))),
                // Feedback on a release: where it was found, recorded with it (FEAT-120).
                ("found_in", found_in.clone().map(|v| json!(v))),
            ]);
            let resp =
                client.write(Method::Post, &format!("/projects/{p}/features"), Some(body))?;
            print_write(
                cli,
                &resp,
                format!(
                    "created {} ({})",
                    field(&resp, "code"),
                    field(&resp, "status")
                ),
            );
            print_diagram_warnings(cli, &resp);
            print_query_block_warnings(cli, &resp);
            Ok(())
        }
        FeatureCmd::List {
            status,
            milestone,
            assignee,
            team,
        } => {
            let project = get_project(client, &p)?;
            let items: Vec<_> = project
                .features
                .iter()
                .filter(|f| status.as_ref().map(|s| &f.status == s).unwrap_or(true))
                .filter(|f| {
                    milestone
                        .as_ref()
                        .map(|m| &f.milestone == m)
                        .unwrap_or(true)
                })
                .filter(|f| {
                    assignee
                        .as_ref()
                        .map(|a| f.assignee.as_deref() == Some(a.as_str()))
                        .unwrap_or(true)
                })
                .filter(|f| {
                    team.as_ref()
                        .map(|t| f.team.as_deref() == Some(t.as_str()))
                        .unwrap_or(true)
                })
                .collect();
            if cli.json {
                println!("{}", serde_json::to_string_pretty(&items)?);
            } else {
                for f in items {
                    println!(
                        "{:<12} {:<10} {:<10} {}/{}  {}",
                        f.code,
                        f.status,
                        f.milestone,
                        f.done_count(),
                        f.task_count(),
                        f.title
                    );
                }
            }
            Ok(())
        }
        FeatureCmd::Design { template, kind } => {
            if !*template {
                anyhow::bail!(
                    "`kanbanr feature design` prints a skeleton and writes nothing: pass --template (and --kind <kind>)"
                );
            }
            print!("{}", kanbanr_core::design::skeleton(kind.as_deref()));
            Ok(())
        }
        FeatureCmd::Define {
            code,
            file,
            clear,
            template,
            kind,
        } => {
            if *template {
                print!(
                    "{}",
                    kanbanr_core::models::definition_template(kind.as_deref().unwrap_or("feature"))
                );
                return Ok(());
            }
            let path = format!("/projects/{p}/features/{code}/definition");
            let body = if *clear {
                Value::Null
            } else {
                let raw = match file {
                    Some(path) => std::fs::read_to_string(path)?,
                    None => {
                        use std::io::Read;
                        let mut s = String::new();
                        std::io::stdin().read_to_string(&mut s)?;
                        s
                    }
                };
                // YAML is a superset of JSON, so one parser accepts either form.
                let def: kanbanr_core::models::FeatureDefinition =
                    kanbanr_core::config::from_yaml(&raw).map_err(|e| {
                        anyhow::anyhow!("invalid definition (YAML or JSON expected): {e}")
                    })?;
                serde_json::to_value(def)?
            };
            let resp = client.write(Method::Put, &path, Some(body))?;
            print_coverage_warnings(cli, &resp);
            if cli.json {
                println!("{}", pretty(&resp));
            } else if *clear {
                println!("cleared the definition of {code}");
            } else {
                let f: kanbanr_core::FeatureItem = serde_json::from_str(&resp)?;
                let def = f.definition.as_ref();
                let reqs = def.map(|d| d.requirements.len()).unwrap_or(0);
                let missing = def.map(|d| d.zachman.missing()).unwrap_or_default();
                println!(
                    "defined {code}: {reqs} requirement(s){}",
                    if missing.is_empty() {
                        String::new()
                    } else {
                        format!(
                            "; gaps: {}",
                            missing
                                .iter()
                                .map(|c| format!("[MISSING: {c}]"))
                                .collect::<Vec<_>>()
                                .join(" ")
                        )
                    }
                );
            }
            Ok(())
        }
        FeatureCmd::Recode { apply, rev } => {
            if *apply {
                let rev = rev.clone().unwrap_or_default();
                let by = verdict_author(cli, None)?;
                let resp = client.write(
                    Method::Post,
                    &format!("/projects/{p}/recode"),
                    Some(json!({"rev": rev, "by": by})),
                )?;
                let n = serde_json::from_str::<Value>(&resp)
                    .ok()
                    .and_then(|v| v["renames"].as_array().map(Vec::len))
                    .unwrap_or(0);
                print_write(
                    cli,
                    &resp,
                    format!("recoded {n} item{}", if n == 1 { "" } else { "s" }),
                );
                return Ok(());
            }
            let resp = client.get(&format!("/projects/{p}/recode"))?;
            if cli.json {
                println!("{}", pretty(&resp));
            } else {
                let plan: kanbanr_core::aliases::RecodePlan = serde_json::from_str(&resp)?;
                print!("{}", plan.text());
            }
            Ok(())
        }
        FeatureCmd::Show { code } => {
            // --json prints the item as `export --format json` does (DEF-009 R-1).
            let format = if cli.json { "json" } else { "md" };
            let resp = client.get(&format!(
                "/projects/{p}/features/{code}/export?format={format}"
            ))?;
            if cli.json {
                println!("{}", pretty(&resp));
            } else {
                // Each timed test's last duration (FTR-058), from the kept runs.
                let timings: Value = client
                    .get(&format!("/projects/{p}/timings?code={}", urlencode(code)))
                    .ok()
                    .and_then(|t| serde_json::from_str(&t).ok())
                    .unwrap_or(Value::Null);
                println!("{}", with_durations(&resp, &timings));
            }
            Ok(())
        }
        FeatureCmd::Edit {
            code,
            title,
            spec,
            spec_file,
            new_code,
            milestone,
            kind,
            priority,
            start,
            due,
            estimate,
            points,
            assignee,
            team,
            labels,
            depends_on,
        } => {
            let spec = read_spec(spec.clone(), spec_file.clone())?;
            let body = obj(vec![
                ("title", title.clone().map(|t| json!(t))),
                ("specification", spec.map(|s| json!(s))),
                ("milestone", milestone.clone().map(|m| json!(m))),
                ("new_code", new_code.clone().map(|c| json!(c))),
                ("kind", kind.clone().map(|k| json!(k))),
                ("priority", priority.clone().map(|x| json!(x))),
                ("start", start.clone().map(|s| json!(s))),
                ("due", due.clone().map(|d| json!(d))),
                ("estimate_days", estimate.map(|e| json!(e))),
                ("points", points.map(|e| json!(e))),
                ("assignee", assignee.clone().map(|a| json!(a))),
                ("team", team.clone().map(|t| json!(t))),
                ("labels", labels.clone().map(|l| json!(l))),
                ("depends_on", depends_on.clone().map(|d| json!(d))),
            ]);
            let resp = client.write(
                Method::Patch,
                &format!("/projects/{p}/features/{code}"),
                Some(body),
            )?;
            print_write(cli, &resp, format!("updated {}", field(&resp, "code")));
            print_diagram_warnings(cli, &resp);
            print_query_block_warnings(cli, &resp);
            Ok(())
        }
    }
}

fn run_todo(cli: &Cli, client: &Backend, cmd: &TodoCmd) -> anyhow::Result<()> {
    let p = require_project(cli)?;
    match cmd {
        TodoCmd::Add {
            feature,
            description,
            code,
        } => {
            let body = obj(vec![
                ("description", description.clone().map(|d| json!(d))),
                ("code", code.clone().map(|c| json!(c))),
            ]);
            let resp = client.write(
                Method::Post,
                &format!("/projects/{p}/features/{feature}/todos"),
                Some(body),
            )?;
            print_write(
                cli,
                &resp,
                format!("added todo-list {} to {}", field(&resp, "code"), feature),
            );
            Ok(())
        }
        TodoCmd::List { feature } => {
            let project = get_project(client, &p)?;
            let f = project.feature(feature)?;
            let mut lists: Vec<_> = f.todo_lists.iter().collect();
            lists.sort_by(|a, b| b.created_at.cmp(&a.created_at).then(b.code.cmp(&a.code)));
            if cli.json {
                println!("{}", serde_json::to_string_pretty(&lists)?);
            } else {
                for l in lists {
                    println!(
                        "{:<10} {}/{}  {}",
                        l.code,
                        l.done_count(),
                        l.tasks.len(),
                        l.description
                    );
                }
            }
            Ok(())
        }
        TodoCmd::FromDesign { code, todo, apply } => {
            run_todo_from_design(cli, client, &p, code, todo.as_deref(), *apply)
        }
    }
}

/// `kanbanr todo from-design <CODE> [--todo TL] [--apply]` (FTR-060).
fn run_todo_from_design(
    cli: &Cli,
    client: &Backend,
    p: &str,
    code: &str,
    todo: Option<&str>,
    apply: bool,
) -> anyhow::Result<()> {
    use kanbanr_core::designtasks::{self, Change};
    let project = get_project(client, p)?;
    let f = project.feature(code)?;
    let mut tasks = designtasks::parse(&f.specification);
    if tasks.is_empty() {
        anyhow::bail!(
            "{code}'s spec has no `Implementation tasks` heading with `- **T<n>**` tasks"
        );
    }
    let unresolved = designtasks::resolve(&mut tasks, &project);
    tasks.retain(|t| !unresolved.iter().any(|(k, _)| *k == t.key));
    let list = match todo {
        Some(tl) => Some(
            f.todo_lists
                .iter()
                .find(|l| l.code == tl)
                .ok_or_else(|| anyhow::anyhow!("{code} has no todo-list {tl}"))?,
        ),
        None => f
            .todo_lists
            .iter()
            .find(|l| l.description.starts_with("Build (from the Design"))
            .or_else(|| {
                f.todo_lists
                    .iter()
                    .max_by(|a, b| a.created_at.cmp(&b.created_at).then(a.code.cmp(&b.code)))
            }),
    };
    let todo_code = match list {
        Some(l) => l.code.clone(),
        None => {
            let existing: Vec<String> = f.todo_lists.iter().map(|l| l.code.clone()).collect();
            kanbanr_core::validate::next_code("TL", &existing)
        }
    };
    let (plan, others) = designtasks::compare(&tasks, list);
    let ops = designtasks::batch_ops(code, &todo_code, list.is_some(), &plan);
    if cli.json {
        let rows: Vec<Value> = plan
            .iter()
            .map(|(t, c)| {
                let (change, fields) = match c {
                    Change::New => ("new", vec![]),
                    Change::Changed(fs) => ("changed", fs.clone()),
                    Change::Unchanged => ("unchanged", vec![]),
                };
                json!({"key": t.key, "change": change, "fields": fields, "text": t.text})
            })
            .collect();
        let unresolved: Vec<Value> = unresolved
            .iter()
            .map(|(k, m)| json!({"key": k, "reason": m}))
            .collect();
        println!(
            "{}",
            serde_json::to_string_pretty(&json!({
                "feature": code, "todo": todo_code, "list_exists": list.is_some(),
                "tasks": rows, "unresolved": unresolved, "not_in_design": others,
                "ops": ops, "applied": apply && !ops.is_empty(),
            }))?
        );
    } else {
        let list_note = if list.is_some() { "" } else { " (new list)" };
        println!(
            "{code}/{todo_code}{list_note}: {} task(s) in the Design",
            plan.len() + unresolved.len()
        );
        for (t, c) in &plan {
            let what = match c {
                Change::New => "new".to_string(),
                Change::Changed(fs) => format!("changed: {}", fs.join(", ")),
                Change::Unchanged => "unchanged".to_string(),
            };
            println!("  {:<6} {}", t.key, what);
        }
        for (k, m) in &unresolved {
            println!("  {k:<6} {m}; not applied");
        }
        for k in &others {
            println!("  {k:<6} on the board, not in the Design; kept");
        }
    }
    if ops.is_empty() {
        if !cli.json {
            println!("nothing to change");
        }
        return Ok(());
    }
    if !apply {
        if !cli.json {
            println!(
                "dry run: {} change(s); --apply writes them in one commit",
                ops.len()
            );
        }
        return Ok(());
    }
    client.write(
        Method::Post,
        &format!("/projects/{p}/batch"),
        Some(json!({
            "operations": ops,
            "message": format!("todo from-design {code}/{todo_code}: mirror the Design's implementation tasks"),
        })),
    )?;
    if !cli.json {
        println!(
            "applied {} change(s) to {code}/{todo_code} in one commit",
            ops.len()
        );
    }
    Ok(())
}

fn run_task(cli: &Cli, client: &Backend, cmd: &TaskCmd) -> anyhow::Result<()> {
    let p = require_project(cli)?;
    match cmd {
        TaskCmd::Add {
            feature,
            todo,
            text,
            key,
            after,
            writes,
            reads,
            estimate,
        } => {
            let body = obj(vec![
                ("text", Some(json!(text))),
                ("key", key.clone().map(|k| json!(k))),
                ("depends_on", after.as_deref().map(|v| json!(split_csv(v)))),
                ("writes", writes.as_deref().map(|v| json!(split_csv(v)))),
                ("reads", reads.as_deref().map(|v| json!(split_csv(v)))),
                ("estimate_h", estimate_json(estimate.as_deref())?),
            ]);
            let resp = client.write(
                Method::Post,
                &format!("/projects/{p}/features/{feature}/todos/{todo}/tasks"),
                Some(body),
            )?;
            print_write(
                cli,
                &resp,
                format!("added task {} to {}/{}", field(&resp, "key"), feature, todo),
            );
            Ok(())
        }
        TaskCmd::State {
            feature,
            todo,
            key,
            state,
            tokens,
            cost_usd,
            model,
        } => {
            let mut body = json!({ "state": state });
            if let Some(t) = tokens {
                body["tokens"] = json!(t);
            }
            if let Some(c) = cost_usd {
                body["cost_usd"] = json!(c);
            }
            if let Some(m) = model {
                body["model"] = json!(m);
            }
            if kanbanr_core::models::TaskState::parse(state)
                == Some(kanbanr_core::models::TaskState::Completed)
                && let Some(build) = task_build_totals(client, &p, feature, todo, key)
            {
                body["build"] = serde_json::to_value(build)?;
            }
            let resp = client.write(
                Method::Put,
                &format!("/projects/{p}/features/{feature}/todos/{todo}/tasks/{key}"),
                Some(body),
            )?;
            print_write(
                cli,
                &resp,
                format!(
                    "{feature}/{todo} {key} -> {state} (feature now {})",
                    field(&resp, "status")
                ),
            );
            if !cli.json
                && let Some(held) = serde_json::from_str::<Value>(&resp)
                    .ok()
                    .and_then(|v| v["auto_advance_held"].as_str().map(str::to_string))
            {
                eprintln!("  {held}");
            }
            Ok(())
        }
        TaskCmd::Edit {
            feature,
            todo,
            key,
            text,
            after,
            writes,
            reads,
            estimate,
        } => {
            let body = obj(vec![
                ("text", text.clone().map(|t| json!(t))),
                ("depends_on", after.as_deref().map(|v| json!(split_csv(v)))),
                ("writes", writes.as_deref().map(|v| json!(split_csv(v)))),
                ("reads", reads.as_deref().map(|v| json!(split_csv(v)))),
                ("estimate_h", estimate_json(estimate.as_deref())?),
            ]);
            let resp = client.write(
                Method::Patch,
                &format!("/projects/{p}/features/{feature}/todos/{todo}/tasks/{key}"),
                Some(body),
            )?;
            print_write(cli, &resp, format!("edited task {key} of {feature}/{todo}"));
            Ok(())
        }
        TaskCmd::List { feature, todo } => {
            let project = get_project(client, &p)?;
            let f = project.feature(feature)?;
            let lists: Vec<_> = f
                .todo_lists
                .iter()
                .filter(|l| todo.as_ref().map(|c| &l.code == c).unwrap_or(true))
                .collect();
            if cli.json {
                println!("{}", serde_json::to_string_pretty(&lists)?);
            } else {
                let scopes = task_scopes(client, &p);
                for l in lists {
                    println!("{} ({})", l.code, l.description);
                    println!(
                        "  {:<8} {:<12} {:<20} {:>6} {:>8} {:<8} TEXT",
                        "KEY", "STATE", "AFTER", "WRITES", "ESTIMATE", "SCOPE"
                    );
                    for t in &l.tasks {
                        let after = if t.depends_on.is_empty() {
                            "-".to_string()
                        } else {
                            t.depends_on.join(",")
                        };
                        let scope = scopes
                            .get(&format!("{}/{}/{}", f.code, l.code, t.key))
                            .map(String::as_str)
                            .unwrap_or("-");
                        println!(
                            "  {:<8} {:<12} {:<20} {:>6} {:>8} {:<8} {}",
                            t.key,
                            format!("{:?}", t.state),
                            after,
                            t.writes.len(),
                            t.estimate_h.map(fmt_hours).unwrap_or_else(|| "-".into()),
                            scope,
                            t.text
                        );
                    }
                }
            }
            Ok(())
        }
    }
}

/// A comma-separated flag value as a list (FTR-060): trimmed, empty parts dropped, so `""` is the
/// empty list that clears a field.
fn split_csv(v: &str) -> Vec<String> {
    v.split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from)
        .collect()
}

/// An estimate in agent-hours (FTR-060): `90m`, `2h`, `1.5h`, `2 h` or a bare number of hours.
fn parse_estimate(s: &str) -> anyhow::Result<f64> {
    let t = s.trim().to_ascii_lowercase();
    let (num, per_hour) = if let Some(m) = t.strip_suffix('m') {
        (m.trim(), 60.0)
    } else if let Some(h) = t.strip_suffix('h') {
        (h.trim(), 1.0)
    } else {
        (t.as_str(), 1.0)
    };
    match num.parse::<f64>() {
        Ok(n) if n.is_finite() => Ok(n / per_hour),
        _ => {
            anyhow::bail!("--estimate {s}: give agent-hours as 90m, 2h, 1.5h or a number of hours")
        }
    }
}

/// `--estimate` for a task write: absent leaves it, `""` clears it (`null`), else the hours.
fn estimate_json(v: Option<&str>) -> anyhow::Result<Option<Value>> {
    Ok(match v {
        None => None,
        Some(s) if s.trim().is_empty() => Some(Value::Null),
        Some(s) => Some(json!(parse_estimate(s)?)),
    })
}

/// Hours as the task commands print them: `1.5 h`.
fn fmt_hours(h: f64) -> String {
    format!("{} h", (h * 100.0).round() / 100.0)
}

/// The live scope working each task, `CODE/TL-001/T3` -> scope id (FTR-060): derived from the
/// project's scopes, never stored on the task. Empty when the scopes cannot be read.
fn task_scopes(client: &Backend, p: &str) -> std::collections::BTreeMap<String, String> {
    let mut out = std::collections::BTreeMap::new();
    let Ok(resp) = client.get(&format!("/projects/{p}/scopes")) else {
        return out;
    };
    let Ok(Value::Array(scopes)) = serde_json::from_str::<Value>(&resp) else {
        return out;
    };
    for s in scopes {
        let live = matches!(s["state"].as_str(), Some("issued" | "active"));
        if let (true, Some(item), Some(task), Some(id)) = (
            live,
            s["item"].as_str(),
            s["task"].as_str(),
            s["id"].as_str(),
        ) {
            out.insert(format!("{item}/{task}"), id.to_string());
        }
    }
    out
}

/// `kanbanr ready --tasks [--lanes N]` (FTR-060): what runs, what can start now (critical path
/// marked, with its chain), why the rest wait, and the tasks to start together.
fn run_task_readiness(cli: &Cli, client: &Backend, lanes: Option<usize>) -> anyhow::Result<()> {
    let p = require_project(cli)?;
    let path = match lanes {
        Some(n) => format!("/projects/{p}/ready/tasks?lanes={n}"),
        None => format!("/projects/{p}/ready/tasks"),
    };
    let resp = client.get(&path)?;
    if cli.json {
        println!("{}", pretty(&resp));
        return Ok(());
    }
    let v: Value = serde_json::from_str(&resp)?;
    let scopes = task_scopes(client, &p);
    let list = |k: &str| v[k].as_array().cloned().unwrap_or_default();
    let line = |t: &Value| {
        let id = t["id"].as_str().unwrap_or_default();
        let mark = if t["critical"].as_bool().unwrap_or(false) {
            "*"
        } else {
            " "
        };
        let chain = fmt_hours(t["chain_h"].as_f64().unwrap_or(0.0));
        let scope = scopes
            .get(id)
            .map(|s| format!("  [{s}]"))
            .unwrap_or_default();
        format!(
            "{mark} {id}  chain {chain}{scope}  {}",
            t["text"].as_str().unwrap_or_default()
        )
    };
    for (title, key) in [("Running", "running"), ("Ready", "ready")] {
        println!("{title}");
        let tasks = list(key);
        if tasks.is_empty() {
            println!("  (none)");
        }
        for t in &tasks {
            println!("{}", line(t));
        }
    }
    println!("Waiting");
    let waiting = list("waiting");
    if waiting.is_empty() {
        println!("  (none)");
    }
    for w in &waiting {
        let id = w["id"].as_str().unwrap_or_default();
        println!("  {id}");
        let item = id.split('/').next().unwrap_or(id);
        for reason in w["waits"].as_array().into_iter().flatten() {
            println!("    {}", wait_line(item, reason));
        }
    }
    if let Some(n) = lanes {
        let ids: Vec<&str> = v["lanes"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|t| t["id"].as_str())
            .collect();
        let s = if n == 1 { "" } else { "s" };
        if ids.is_empty() {
            println!("Start together ({n} lane{s}): nothing is free to start");
        } else {
            println!("Start together ({n} lane{s}): {}", ids.join(", "));
        }
    }
    Ok(())
}

/// One reason a task waits, as `ready --tasks` prints it. `item` is the waiting task's item.
fn wait_line(item: &str, w: &Value) -> String {
    if let Some(d) = w["Dependency"].as_str() {
        return format!("waits on {d}");
    }
    if let Some(status) = w["ItemNotAtBuild"].as_str() {
        return format!("{item} is in {status}, not at the build stage");
    }
    if let Some(t) = w["UnknownFootprint"].as_str() {
        return format!("records no files, and {t} of its item is in progress");
    }
    if let Some(c) = w.get("Conflict") {
        let task = c["task"].as_str().unwrap_or_default();
        let paths: Vec<&str> = c["paths"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|p| p.as_str())
            .collect();
        return if paths.is_empty() {
            format!("{task} of its item is in progress and records no files")
        } else {
            format!("writes {}, which {task} is writing", paths.join(", "))
        };
    }
    w.to_string()
}

/// What the build log in this code repository holds for task `feature/todo/key` since it last
/// went in progress (FTR-061): the last InProgress change in the task log, else the task's own
/// `changed_at` while it is in progress. None when there is no such time or no build since it.
fn task_build_totals(
    client: &Backend,
    p: &str,
    feature: &str,
    todo: &str,
    key: &str,
) -> Option<kanbanr_core::buildplan::BuildTotals> {
    use kanbanr_core::models::TaskState;
    let id = format!("{feature}/{todo}/{key}");
    let rows = buildrun::log(&code_repo()?, Some(&id), "");
    if rows.is_empty() {
        return None;
    }
    let logged = kanbanr_core::tasklog::read_all(client.store().data_dir(), p)
        .into_iter()
        .filter(|e| e.task_id() == id && e.to == TaskState::InProgress)
        .map(|e| e.at)
        .max_by(|a, b| kanbanr_core::cmp_instants(a, b));
    let since = match logged {
        Some(at) => at,
        None => get_feature(client, p, feature)
            .ok()?
            .todo_lists
            .iter()
            .find(|l| l.code == todo)?
            .tasks
            .iter()
            .find(|t| t.key == key && t.state == TaskState::InProgress)?
            .changed_at
            .clone()?,
    };
    let totals = kanbanr_core::buildplan::task_totals(&rows, &id, &since);
    (totals.runs > 0).then_some(totals)
}

fn run_milestone(cli: &Cli, client: &Backend, cmd: &MilestoneCmd) -> anyhow::Result<()> {
    let p = require_project(cli)?;
    match cmd {
        MilestoneCmd::Add {
            name,
            description,
            depends_on,
            code,
        } => {
            let body = obj(vec![
                ("name", Some(json!(name))),
                ("description", description.clone().map(|d| json!(d))),
                ("depends_on", depends_on.clone().map(|d| json!(d))),
                ("code", code.clone().map(|c| json!(c))),
            ]);
            let resp = client.write(
                Method::Post,
                &format!("/projects/{p}/milestones"),
                Some(body),
            )?;
            print_write(
                cli,
                &resp,
                format!("created milestone {}", field(&resp, "code")),
            );
            Ok(())
        }
        MilestoneCmd::List { oldest_first } => {
            let project = get_project(client, &p)?;
            let listed: Vec<&kanbanr_core::models::Milestone> = if *oldest_first {
                project.milestones.iter().collect()
            } else {
                kanbanr_core::models::Milestone::newest_first(&project.milestones)
            };
            if cli.json {
                println!("{}", serde_json::to_string_pretty(&listed)?);
            } else {
                for m in listed {
                    let deps = if m.depends_on.is_empty() {
                        String::new()
                    } else {
                        format!("  depends_on: {}", m.depends_on.join(", "))
                    };
                    println!("{:<10} {}{}", m.code, m.name, deps);
                }
            }
            Ok(())
        }
        MilestoneCmd::Edit {
            code,
            name,
            description,
            depends_on,
        } => {
            let body = obj(vec![
                ("name", name.clone().map(|n| json!(n))),
                ("description", description.clone().map(|d| json!(d))),
                ("depends_on", depends_on.clone().map(|d| json!(d))),
            ]);
            let resp = client.write(
                Method::Patch,
                &format!("/projects/{p}/milestones/{code}"),
                Some(body),
            )?;
            print_write(
                cli,
                &resp,
                format!("updated milestone {}", field(&resp, "code")),
            );
            Ok(())
        }
        MilestoneCmd::Delete { code } => {
            client.write(
                Method::Delete,
                &format!("/projects/{p}/milestones/{code}"),
                None,
            )?;
            println!("deleted milestone {code}");
            Ok(())
        }
    }
}

fn run_config(cli: &Cli, client: &Backend, cmd: &ConfigCmd) -> anyhow::Result<()> {
    let p = require_project(cli)?;
    match cmd {
        ConfigCmd::Measures { from_file } => {
            measurescmd::config_measures(client, cli.json, &p, from_file.as_deref())
        }
        ConfigCmd::Method { on, off, parts } => {
            let resp = if *on || *off {
                client.write(
                    Method::Put,
                    &format!("/projects/{p}/config/method"),
                    Some(json!({ "on": *on, "parts": parts })),
                )?
            } else {
                let parts = client.get(&format!("/projects/{p}/config/method"))?;
                format!("{{\"parts\": {parts}, \"notes\": []}}")
            };
            if cli.json {
                println!("{}", pretty(&resp));
                return Ok(());
            }
            let v: Value = serde_json::from_str(&resp)?;
            for note in v["notes"].as_array().into_iter().flatten() {
                println!("note: {}", note.as_str().unwrap_or_default());
            }
            for part in v["parts"].as_array().into_iter().flatten() {
                let name = part["part"].as_str().unwrap_or_default();
                let means = part["means"].as_str().unwrap_or_default();
                let line = match (
                    part["on"].as_bool().unwrap_or(true),
                    part["status"].as_str(),
                ) {
                    (false, _) => "off".to_string(),
                    (true, Some(status)) => format!("on: {status} {means}"),
                    (true, None) if name == "links" => format!("on: {means}"),
                    // Reaches an existing project only by opting in (FTR-006).
                    (true, None) if name == "system-baseline" => {
                        "off — not in this workflow: `kanbanr catalog baseline init`".to_string()
                    }
                    (true, None) => {
                        "on, but not in this workflow — `kanbanr config method --on` adds it"
                            .to_string()
                    }
                };
                println!("{name:<13} {line}");
            }
            Ok(())
        }
        ConfigCmd::Coverage { from_file, clear } => {
            let path = format!("/projects/{p}/coverage");
            let resp = match (from_file, clear) {
                (Some(file), _) => {
                    // Sent as text: the rules are YAML, and core is what reads board YAML.
                    let text = std::fs::read_to_string(file)?;
                    client.write(Method::Put, &path, Some(json!({ "text": text })))?
                }
                (None, true) => client.write(Method::Put, &path, Some(json!({ "rules": [] })))?,
                (None, false) => client.get(&path)?,
            };
            if cli.json {
                println!("{}", pretty(&resp));
                return Ok(());
            }
            let report: kanbanr_core::coverage::CoverageReport = serde_json::from_str(&resp)?;
            if report.rules.is_empty() {
                println!(
                    "{}",
                    if *clear {
                        "coverage rules cleared"
                    } else {
                        "no coverage rules — `kanbanr config coverage --from-file rules.yaml`"
                    }
                );
                return Ok(());
            }
            for r in &report.rules {
                match &r.problem {
                    Some(problem) => println!("{:<16} {problem}", r.id),
                    None => println!(
                        "{:<16} {}/{} uncovered  {}",
                        r.id,
                        r.uncovered.len(),
                        r.subjects,
                        r.source
                    ),
                }
            }
            Ok(())
        }
        ConfigCmd::Codes {
            set,
            unset,
            default,
            clear,
        } => {
            let mut pairs = Map::new();
            for entry in set.iter().map(|s| s.trim()).filter(|s| !s.is_empty()) {
                let Some((kind, prefix)) = entry.split_once('=') else {
                    anyhow::bail!("--set takes KIND=PREFIX pairs, like defect=DEF: got '{entry}'");
                };
                let (kind, prefix) = (kind.trim(), prefix.trim());
                if kind.is_empty() || prefix.is_empty() {
                    anyhow::bail!("--set takes KIND=PREFIX pairs, like defect=DEF: got '{entry}'");
                }
                pairs.insert(kind.to_string(), json!(prefix));
            }
            let unset: Vec<&str> = unset
                .iter()
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
                .collect();
            let changing = *clear || !pairs.is_empty() || !unset.is_empty() || default.is_some();
            let resp = if changing {
                let mut body = json!({ "set": pairs, "unset": unset, "clear": clear });
                if let Some(d) = default {
                    body["default"] = json!(d);
                }
                client.write(
                    Method::Put,
                    &format!("/projects/{p}/config/codes"),
                    Some(body),
                )?
            } else {
                client.get(&format!("/projects/{p}/config/codes"))?
            };
            let v: Value = serde_json::from_str(&resp)?;
            let default = v["default"].as_str().unwrap_or("FEAT").to_string();
            let next_of = |prefix: &str| {
                v["next"][prefix]
                    .as_str()
                    .map(str::to_string)
                    .unwrap_or_else(|| format!("{prefix}-001"))
            };
            let mut lines = Vec::new();
            if let Some(kinds) = v["kinds"].as_object() {
                for (kind, prefix) in kinds {
                    let prefix = prefix.as_str().unwrap_or_default();
                    lines.push(format!("{kind:<12} {prefix:<6} {}", next_of(prefix)));
                }
            }
            lines.push(format!(
                "{:<12} {default:<6} {}",
                "(other)",
                next_of(&default)
            ));
            let in_use: Vec<String> = v["in_use"]
                .as_object()
                .map(|m| {
                    m.iter()
                        .map(|(prefix, n)| format!("{prefix} ({})", n.as_u64().unwrap_or(0)))
                        .collect()
                })
                .unwrap_or_default();
            lines.push(if in_use.is_empty() {
                "in use: none yet".to_string()
            } else {
                format!("in use: {}", in_use.join(", "))
            });
            if changing {
                print_write(cli, &resp, lines.join("\n"));
            } else if cli.json {
                println!("{}", pretty(&resp));
            } else {
                println!("{}", lines.join("\n"));
            }
            Ok(())
        }
        ConfigCmd::Build {
            slots,
            jobs_per_slot,
            reserve_cpus,
            reserve_mem_gib,
            max_load,
            sccache,
            cache_gib,
            linker,
            web_cache,
            queue_batch,
            line_check,
        } => {
            let mut body = Map::new();
            // Whole numbers and the load go as JSON numbers; core checks each value's range.
            let counts = [
                ("slots", slots),
                ("jobs_per_slot", jobs_per_slot),
                ("reserve_cpus", reserve_cpus),
                ("reserve_mem_gib", reserve_mem_gib),
                ("cache_gib", cache_gib),
                ("queue_batch", queue_batch),
            ];
            for (k, v) in counts {
                let Some(v) = v else { continue };
                let v = v.trim();
                body.insert(
                    k.to_string(),
                    if v.is_empty() {
                        Value::Null
                    } else {
                        json!(v.parse::<u64>().map_err(|_| anyhow::anyhow!(
                            "--{} takes a whole number: got '{v}'",
                            k.replace('_', "-")
                        ))?)
                    },
                );
            }
            if let Some(v) = max_load {
                let v = v.trim();
                body.insert(
                    "max_load".into(),
                    if v.is_empty() {
                        Value::Null
                    } else {
                        json!(
                            v.parse::<f64>().map_err(|_| anyhow::anyhow!(
                                "--max-load takes a number: got '{v}'"
                            ))?
                        )
                    },
                );
            }
            for (k, v) in [("sccache", sccache), ("linker", linker)] {
                if let Some(v) = v {
                    body.insert(k.to_string(), json!(v.trim()));
                }
            }
            if let Some(v) = web_cache {
                body.insert(
                    "web_cache".into(),
                    match v.trim() {
                        "" => Value::Null,
                        "on" => json!(true),
                        "off" => json!(false),
                        other => anyhow::bail!("--web-cache takes on or off: got '{other}'"),
                    },
                );
            }
            if let Some(v) = line_check {
                let words = shell_words(v);
                body.insert(
                    "line_check".into(),
                    if words.is_empty() {
                        Value::Null
                    } else {
                        json!(words)
                    },
                );
            }
            let changing = !body.is_empty();
            let config: kanbanr_core::config::BuildConfig = if changing {
                let resp = client.write(
                    Method::Put,
                    &format!("/projects/{p}/config/build"),
                    Some(Value::Object(body)),
                )?;
                serde_json::from_str(&resp)?
            } else {
                get_project(client, &p)?.config.build
            };
            let cwd = std::env::current_dir()?;
            let main_root = coderepo::worktree_facts(&cwd)
                .map(|f| f.main_root)
                .unwrap_or(cwd);
            let cpus = std::thread::available_parallelism()
                .map(|n| u32::try_from(n.get()).unwrap_or(u32::MAX))
                .unwrap_or(1);
            let e = config.effective(cpus, &main_root);
            if cli.json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&json!({
                        "configured": config,
                        "effective": e,
                        "cpus": cpus,
                    }))?
                );
                return Ok(());
            }
            let from = |set: bool, default: String| {
                if set {
                    "set".to_string()
                } else {
                    format!("default: {default}")
                }
            };
            let c = &config;
            let rows = [
                (
                    "slots",
                    e.slots.to_string(),
                    from(
                        c.slots.is_some(),
                        format!(
                            "({cpus} vCPUs - {} kept free) / {} jobs, at least 1",
                            e.reserve_cpus, e.jobs
                        ),
                    ),
                ),
                (
                    "jobs_per_slot",
                    e.jobs.to_string(),
                    from(
                        c.jobs_per_slot.is_some(),
                        format!(
                            "{}, at most the vCPUs not kept free",
                            kanbanr_core::buildplan::DEFAULT_JOBS_PER_SLOT
                        ),
                    ),
                ),
                (
                    "reserve_cpus",
                    e.reserve_cpus.to_string(),
                    from(
                        c.reserve_cpus.is_some(),
                        format!(
                            "{}, at most vCPUs - 1",
                            kanbanr_core::buildplan::DEFAULT_RESERVE_CPUS
                        ),
                    ),
                ),
                (
                    "reserve_mem_gib",
                    e.reserve_mem_gib.to_string(),
                    from(c.reserve_mem_gib.is_some(), "6".into()),
                ),
                (
                    "max_load",
                    format!("{}", e.max_load),
                    from(c.max_load.is_some(), "vCPUs not kept free".into()),
                ),
                (
                    "sccache",
                    if e.sccache { "auto" } else { "off" }.to_string(),
                    from(c.sccache.is_some(), "auto".into()),
                ),
                (
                    "sccache_port",
                    e.sccache_port.to_string(),
                    from(
                        c.sccache_port.is_some(),
                        "derived from the main checkout's path".into(),
                    ),
                ),
                (
                    "cache_gib",
                    e.cache_gib.to_string(),
                    from(c.cache_gib.is_some(), "10".into()),
                ),
                (
                    "linker",
                    if e.mold { "mold" } else { "default" }.to_string(),
                    from(c.linker.is_some(), "the toolchain's own".into()),
                ),
                (
                    "web_cache",
                    if e.web_cache { "on" } else { "off" }.to_string(),
                    from(c.web_cache.is_some(), "on".into()),
                ),
                (
                    "queue_batch",
                    e.queue_batch.to_string(),
                    from(c.queue_batch.is_some(), "4".into()),
                ),
                (
                    "line_check",
                    e.line_check
                        .as_ref()
                        .map(|v| v.join(" "))
                        .unwrap_or_else(|| "-".into()),
                    from(
                        c.line_check.is_some(),
                        "scripts/test.sh when present, else cargo test --locked --workspace".into(),
                    ),
                ),
            ];
            let text = rows
                .iter()
                .map(|(k, v, src)| format!("{k:<16} {v:<10} {src}"))
                .collect::<Vec<_>>()
                .join("\n");
            println!("{text}");
            Ok(())
        }
        ConfigCmd::Diagrams { strict } => {
            let resp = match strict {
                Some(v) => client.write(
                    Method::Put,
                    &format!("/projects/{p}/config/diagrams"),
                    Some(json!({ "strict": v == "on" })),
                )?,
                None => client.get(&format!("/projects/{p}/config/diagrams"))?,
            };
            let v: Value = serde_json::from_str(&resp)?;
            let on = if v["strict"].as_bool().unwrap_or(false) {
                "on"
            } else {
                "off"
            };
            if strict.is_some() {
                print_write(cli, &resp, format!("diagrams strict: {on}"));
            } else if cli.json {
                println!("{}", pretty(&resp));
            } else {
                println!("strict: {on}");
            }
            Ok(())
        }
        ConfigCmd::CommitGates { names } => {
            let resp = client.write(
                Method::Put,
                &format!("/projects/{p}/config/commit-gates"),
                Some(json!({ "gates": names })),
            )?;
            let said = if names.is_empty() {
                "commit gates cleared".to_string()
            } else {
                format!("commit gates: {}", names.join(", "))
            };
            print_write(cli, &resp, said);
            Ok(())
        }
        ConfigCmd::GateDocs { entries, none } => {
            let resp = client.write(
                Method::Put,
                &format!("/projects/{p}/config/gate-docs"),
                Some(json!({ "paths": entries, "none": none })),
            )?;
            let said = if *none {
                "documentation paths: none, so a gate pass carries across no change".to_string()
            } else if entries.is_empty() {
                "documentation paths: the default (docs/, *.md)".to_string()
            } else {
                format!("documentation paths: {}", entries.join(", "))
            };
            print_write(cli, &resp, said);
            Ok(())
        }
        ConfigCmd::TagGate { name } => {
            let resp = client.write(
                Method::Put,
                &format!("/projects/{p}/config/tag-gate"),
                Some(json!({ "gate": name })),
            )?;
            let said = match name {
                Some(n) => format!("tag gate: {n}"),
                None => "tag gate cleared: the first commit gate judges".to_string(),
            };
            print_write(cli, &resp, said);
            Ok(())
        }
        ConfigCmd::ReleaseStage {
            stage,
            purpose,
            requires,
            after,
            on_enter,
            clear,
        } => {
            // `--requires ""` arrives as one blank entry: none.
            let list = |v: &Option<Vec<String>>| {
                v.as_ref().map(|items| {
                    json!(
                        items
                            .iter()
                            .map(|x| x.trim())
                            .filter(|x| !x.is_empty())
                            .collect::<Vec<_>>()
                    )
                })
            };
            let resp = client.write(
                Method::Put,
                &format!(
                    "/projects/{p}/config/release-stages/{}",
                    urlencode_segment(stage)
                ),
                Some(obj(vec![
                    ("purpose", purpose.clone().map(|x| json!(x))),
                    ("requires", list(requires)),
                    ("after", list(after)),
                    ("on_enter", list(on_enter)),
                    ("clear", clear.then(|| json!(true))),
                ])),
            )?;
            let said = if *clear {
                format!("release stage {stage}: back to the default")
            } else {
                format!("release stage {stage} set")
            };
            print_write(cli, &resp, said);
            if !cli.json {
                // The route returns the stages; the one just set says whether it does nothing.
                let rows: Vec<Value> = serde_json::from_str(&resp)?;
                if let Some(row) = rows
                    .iter()
                    .find(|r| r["name"] == stage.as_str() && r["inert"] == true)
                {
                    eprintln!(
                        "warning: {}",
                        kanbanr_core::config::Cadence::inert_warning(
                            row["name"].as_str().unwrap_or_default()
                        )
                    );
                }
                print_release_stages(cli, client, &p)?;
            }
            Ok(())
        }
        ConfigCmd::ReleasePrepare {
            version_files,
            clear_version_files,
            changelog,
            changelog_copies,
            notes,
            notes_listings,
        } => {
            let nothing = version_files.is_empty()
                && !clear_version_files
                && changelog.is_none()
                && changelog_copies.is_empty()
                && notes.is_none()
                && notes_listings.is_empty();
            let current =
                serde_json::to_value(&get_project(client, &p)?.config.cadence.release_prepare)?;
            if nothing {
                if cli.json {
                    println!("{}", serde_json::to_string_pretty(&current)?);
                } else if current.as_object().is_none_or(|o| o.is_empty()) {
                    println!(
                        "nothing to prepare — `kanbanr config release-prepare --version-file <path>`"
                    );
                } else {
                    println!("{}", kanbanr_core::yaml::to_string(&current)?);
                }
                return Ok(());
            }
            let unescape = |s: &str| s.replace("\\n", "\n");
            let mut body = Vec::new();
            if !version_files.is_empty() || *clear_version_files {
                let files = merge_version_files(
                    &current["version_files"],
                    version_files,
                    *clear_version_files,
                );
                body.push(("version_files", Some(json!(files))));
            }
            body.push(("changelog", changelog.clone().map(|c| json!(c))));
            if !changelog_copies.is_empty() {
                body.push(("changelog_copies", Some(json!(changelog_copies))));
            }
            body.push(("notes", notes.clone().map(|n| json!(n))));
            if !notes_listings.is_empty() {
                let mut listings = Vec::new();
                for l in notes_listings.iter().filter(|l| !l.trim().is_empty()) {
                    let parts: Vec<&str> = l.splitn(3, "::").collect();
                    let [path, after, entry] = parts[..] else {
                        anyhow::bail!("--notes-listing takes PATH::AFTER::ENTRY, not '{l}'");
                    };
                    listings.push(json!({
                        "path": path.trim(),
                        "after": unescape(after),
                        "entry": unescape(entry),
                    }));
                }
                body.push(("notes_listings", Some(json!(listings))));
            }
            let resp = client.write(
                Method::Put,
                &format!("/projects/{p}/config/release-prepare"),
                Some(obj(body)),
            )?;
            print_write(cli, &resp, "release preparation set".to_string());
            if !cli.json {
                println!(
                    "{}",
                    kanbanr_core::yaml::to_string(&serde_json::from_str::<Value>(&resp)?)?
                );
            }
            Ok(())
        }
        ConfigCmd::Cadence {
            sprints,
            releases,
            unit,
            sprint_length,
            release,
            release_stages,
            integration_branch,
            main_branch,
            git_model,
            has_ci,
        } => {
            let body = obj(vec![
                ("has_ci", has_ci.as_deref().map(|v| json!(v == "on"))),
                ("git_model", git_model.as_deref().map(|v| json!(v == "on"))),
                ("sprints", sprints.as_deref().map(|v| json!(v == "on"))),
                ("releases", releases.as_deref().map(|v| json!(v == "on"))),
                ("estimate_unit", unit.clone().map(|u| json!(u))),
                ("sprint_length_days", sprint_length.map(|d| json!(d))),
                ("release", release.clone().map(|r| json!(r))),
                (
                    "release_stages",
                    release_stages.as_ref().map(|s| {
                        // `--release-stages ""` arrives as one blank entry: an empty list, which
                        // the route refuses by name.
                        if s.iter().all(|x| x.trim().is_empty()) {
                            json!([])
                        } else {
                            json!(s)
                        }
                    }),
                ),
                (
                    "integration_branch",
                    integration_branch.clone().map(|b| json!(b)),
                ),
                ("main_branch", main_branch.clone().map(|b| json!(b))),
            ]);
            let resp = client.write(
                Method::Put,
                &format!("/projects/{p}/config/cadence"),
                Some(body),
            )?;
            let v: Value = serde_json::from_str(&resp)?;
            let c = &v["cadence"];
            print_write(
                cli,
                &resp,
                format!(
                    "sprints {}, releases {}, estimates in {}, git model {}",
                    if c["sprints"].as_bool().unwrap_or(false) {
                        "on"
                    } else {
                        "off"
                    },
                    if c["releases"].as_bool().unwrap_or(false) {
                        "on"
                    } else {
                        "off"
                    },
                    v["estimate_unit"].as_str().unwrap_or("days"),
                    if c["git_model"].as_bool().unwrap_or(false) {
                        "on"
                    } else {
                        "off"
                    }
                ),
            );
            print_release_warnings(cli, &v["warnings"]);
            Ok(())
        }
        ConfigCmd::Show => {
            let project = get_project(client, &p)?;
            let c = &project.config;
            if cli.json {
                println!("{}", serde_json::to_string_pretty(c)?);
            } else {
                println!("name: {}", c.name);
                println!("description: {}", c.description);
                println!("statuses: {}", c.statuses.join(", "));
                println!("default_state: {}", c.default_status());
                println!("displayed_states: {}", c.displayed_states.join(", "));
                println!("no_op_states: {}", c.no_op_states.join(", "));
                println!("terminal_states: {}", c.terminal_states.join(", "));
                println!("transitions:");
                for (from, tos) in &c.transitions {
                    println!("  {from} -> {}", tos.join(", "));
                }
            }
            Ok(())
        }
        ConfigCmd::SetTransition(args) => {
            if args.allow == args.deny {
                anyhow::bail!("pass exactly one of --allow or --deny");
            }
            let body = json!({ "from": args.from, "to": args.to, "allow": args.allow });
            let resp = client.write(
                Method::Post,
                &format!("/projects/{p}/config/transition"),
                Some(body),
            )?;
            print_write(
                cli,
                &resp,
                format!(
                    "{} {} -> {}",
                    if args.allow { "allowed" } else { "denied" },
                    args.from,
                    args.to
                ),
            );
            Ok(())
        }
        ConfigCmd::DisplayedStates { states } => {
            let body = json!({ "states": states });
            let resp = client.write(
                Method::Put,
                &format!("/projects/{p}/config/displayed-states"),
                Some(body),
            )?;
            print_write(
                cli,
                &resp,
                format!("displayed_states: {}", states.join(", ")),
            );
            Ok(())
        }
        ConfigCmd::DefaultState { state } => {
            let body = json!({ "state": state });
            let resp = client.write(
                Method::Put,
                &format!("/projects/{p}/config/default-state"),
                Some(body),
            )?;
            print_write(cli, &resp, format!("default_state: {state}"));
            Ok(())
        }
        ConfigCmd::RenameStatus { from, to } => {
            let body = json!({ "old": from, "new": to });
            let resp = client.write(
                Method::Post,
                &format!("/projects/{p}/config/rename-status"),
                Some(body),
            )?;
            print_write(
                cli,
                &resp,
                format!("renamed status '{from}' -> '{to}' (features migrated)"),
            );
            Ok(())
        }
        ConfigCmd::NoOpStates { states } => {
            let body = json!({ "states": states });
            let resp = client.write(
                Method::Put,
                &format!("/projects/{p}/config/no-op-states"),
                Some(body),
            )?;
            print_write(cli, &resp, format!("no_op_states: {}", states.join(", ")));
            Ok(())
        }
        ConfigCmd::Workflow {
            preset,
            from_file,
            export,
            agreement,
            write_agreement,
            defaults,
            togaf,
            statuses,
            transitions,
            default_state,
            displayed_states,
            no_op_states,
            terminal_states,
            to_mermaid,
            from_mermaid,
        } => {
            if preset.as_deref() == Some("list") {
                for (name, about) in kanbanr_core::config::presets() {
                    println!("{name:<15} {about}");
                }
                return Ok(());
            }
            // The working agreement, generated from the gates (FEAT-122).
            if *agreement || *write_agreement {
                let project = get_project(client, &p)?;
                let text = kanbanr_core::config::working_agreement(&p, &project.config);
                if *write_agreement {
                    let resp = client.write(
                        Method::Put,
                        &format!("/projects/{p}/docs/content"),
                        Some(json!({ "path": "process/working-agreement.md", "content": text })),
                    )?;
                    print_write(
                        cli,
                        &resp,
                        "wrote process/working-agreement.md from the gates".to_string(),
                    );
                } else {
                    print!("{text}");
                }
                return Ok(());
            }
            // Export: the workflow as a file another project, or `--from-file`, can take (a read).
            if *export {
                let project = get_project(client, &p)?;
                let file = kanbanr_core::config::WorkflowFile::from_config(&project.config);
                print!("{}", file.to_yaml()?);
                return Ok(());
            }
            // Import a whole workflow, gates included, from a file.
            if let Some(src) = from_file {
                let text = std::fs::read_to_string(src)
                    .map_err(|e| anyhow::anyhow!("could not read {src}: {e}"))?;
                let file = kanbanr_core::config::WorkflowFile::from_yaml(&text)
                    .map_err(|e| anyhow::anyhow!("{src} is not a workflow file: {e}"))?;
                let resp = client.write(
                    Method::Put,
                    &format!("/projects/{p}/config/workflow"),
                    Some(file.to_request(None)),
                )?;
                print_write(cli, &resp, format!("workflow loaded from {src}"));
                print_release_warnings(cli, &serde_json::from_str::<Value>(&resp)?["warnings"]);
                return Ok(());
            }
            // Export: print the workflow as a Mermaid state diagram (a read).
            if *to_mermaid {
                let diagram = client.get(&format!("/projects/{p}/workflow?format=mermaid"))?;
                print!("{diagram}");
                return Ok(());
            }
            // Import: parse a Mermaid diagram and feed its fields into the workflow write path.
            if let Some(src) = from_mermaid {
                let text = if src == "-" {
                    use std::io::Read;
                    let mut buf = String::new();
                    std::io::stdin().read_to_string(&mut buf)?;
                    buf
                } else {
                    std::fs::read_to_string(src)?
                };
                let def = kanbanr_core::mermaid::parse_state_diagram(&text)
                    .map_err(|e| anyhow::anyhow!(e))?;
                let body = obj(vec![
                    ("statuses", Some(json!(def.statuses))),
                    ("transitions", Some(json!(def.transitions))),
                    ("default_state", def.default_state.map(|s| json!(s))),
                    ("terminal_states", Some(json!(def.terminal_states))),
                ]);
                let resp = client.write(
                    Method::Put,
                    &format!("/projects/{p}/config/workflow"),
                    Some(body),
                )?;
                print_write(cli, &resp, "workflow imported from Mermaid".to_string());
                return Ok(());
            }
            // Parse "From>To" pairs into a { from: [to, ...] } map.
            let mut tmap: std::collections::BTreeMap<String, Vec<String>> = Default::default();
            if let Some(pairs) = transitions {
                for pair in pairs {
                    let (from, to) = pair.split_once('>').ok_or_else(|| {
                        anyhow::anyhow!("bad transition '{pair}', expected From>To")
                    })?;
                    tmap.entry(from.trim().to_string())
                        .or_default()
                        .push(to.trim().to_string());
                }
            }
            // A personal process the board can't see (FEAT-169): send the file and say where it came
            // from. Any flags given alongside still override it, as they do a preset.
            if let Some(name) = preset
                && let Some((file, source)) = personal_only(client, name)?
            {
                // Any flags given alongside still override the file's fields.
                let mut body = file.to_request(Some(&source));
                for (key, flag) in [
                    ("statuses", statuses),
                    ("displayed_states", displayed_states),
                    ("no_op_states", no_op_states),
                    ("terminal_states", terminal_states),
                ] {
                    if let Some(v) = flag {
                        body[key] = json!(v);
                    }
                }
                if let Some(v) = default_state {
                    body["default_state"] = json!(v);
                }
                let resp = client.write(
                    Method::Put,
                    &format!("/projects/{p}/config/workflow"),
                    Some(body),
                )?;
                print_write(
                    cli,
                    &resp,
                    format!("workflow set from your process '{name}'"),
                );
                print_release_warnings(cli, &serde_json::from_str::<Value>(&resp)?["warnings"]);
                return Ok(());
            }
            let body = obj(vec![
                ("preset", preset.clone().map(|s| json!(s))),
                ("defaults", Some(json!(defaults))),
                ("togaf", Some(json!(togaf))),
                ("statuses", statuses.clone().map(|s| json!(s))),
                ("transitions", transitions.as_ref().map(|_| json!(tmap))),
                ("default_state", default_state.clone().map(|s| json!(s))),
                (
                    "displayed_states",
                    displayed_states.clone().map(|s| json!(s)),
                ),
                ("no_op_states", no_op_states.clone().map(|s| json!(s))),
                ("terminal_states", terminal_states.clone().map(|s| json!(s))),
            ]);
            let resp = client.write(
                Method::Put,
                &format!("/projects/{p}/config/workflow"),
                Some(body),
            )?;
            print_write(cli, &resp, "workflow updated".to_string());
            print_release_warnings(cli, &serde_json::from_str::<Value>(&resp)?["warnings"]);
            Ok(())
        }
    }
}

/// `2w`, `10d` or a bare number of days.
fn parse_length(s: &str) -> anyhow::Result<u32> {
    let s = s.trim();
    let (n, per) = match s.strip_suffix('w') {
        Some(n) => (n, 7),
        None => (s.strip_suffix('d').unwrap_or(s), 1),
    };
    n.parse::<u32>()
        .map(|n| n * per)
        .map_err(|_| anyhow::anyhow!("'{s}' is not a length (e.g. 2w or 10d)"))
}

/// A number as a person writes it: `13`, not `13.0`.
fn num(v: &Value) -> String {
    match v.as_f64() {
        Some(x) if x.fract() == 0.0 => format!("{}", x as i64),
        Some(x) => format!("{x}"),
        None => v.to_string(),
    }
}

/// The version file list after `config release-prepare --version-file …`: each flag
/// (`PATH` or `PATH=MATCH`, `\n` a newline) is appended in order to `current` — or to nothing with
/// `clear` — so one path may carry several entries, each with its own match (FEAT-212: a lockfile
/// naming several crates). An entry with the same path and match as one already there is not
/// added twice.
fn merge_version_files(current: &Value, flags: &[String], clear: bool) -> Vec<Value> {
    let mut files: Vec<Value> = if clear {
        Vec::new()
    } else {
        current.as_array().cloned().unwrap_or_default()
    };
    for f in flags {
        let entry = match f.split_once('=') {
            Some((path, m)) => json!({ "path": path.trim(), "match": m.replace("\\n", "\n") }),
            None => json!({ "path": f.trim() }),
        };
        if !files
            .iter()
            .any(|x| x["path"] == entry["path"] && x["match"] == entry["match"])
        {
            files.push(entry);
        }
    }
    files
}

/// The full commit a gate result is about: `commit`, or HEAD of the code repository at `root`.
/// A pass with no commit named is refused on a dirty tree, which would make it untrue of HEAD.
fn gate_commit(
    root: Option<&std::path::Path>,
    commit: Option<&str>,
    passed: bool,
) -> anyhow::Result<String> {
    let root = root.ok_or_else(|| {
        anyhow::anyhow!("this is not inside a code repository, so there is no commit to record")
    })?;
    if passed && commit.is_none() && !coderepo::is_clean(root) {
        anyhow::bail!(
            "the working tree has uncommitted changes, so a pass would not be about HEAD: \
             commit them, or name the commit with --commit"
        );
    }
    let rev = commit.unwrap_or("HEAD");
    coderepo::rev_parse(root, rev).map_err(|e| anyhow::anyhow!("'{rev}' is not a commit here: {e}"))
}

/// `kanbanr prepare …` (FTR-034): write a prepared record, and say where it waits for the person.
/// The record a verdict's line names: the approval, or the sign-off with the asked name (DEF-107).
enum Recorded<'a> {
    Approval,
    Signoff(&'a str),
}

/// Who a verdict was recorded as given by: under a delegation it is the default author, whatever was asked
/// (FTR-028). The record is the answer itself, or else the item's approval or the sign-off with
/// the asked name (the latest one if a name repeats), never the item's last sign-off (DEF-107).
fn recorded_by(resp: &str, asked: &str, which: Recorded<'_>) -> String {
    let v: Value = serde_json::from_str(resp).unwrap_or(Value::Null);
    let under = |r: &Value| -> Option<String> {
        let d = r["delegation"].as_str().filter(|d| !d.is_empty())?;
        Some(format!(
            "{} under {d}",
            r["by"].as_str().unwrap_or("Claude")
        ))
    };
    under(&v)
        .or_else(|| {
            let def = &v["definition"];
            let record = match which {
                Recorded::Approval => Some(&def["approval"]),
                Recorded::Signoff(name) => def["signoffs"]
                    .as_array()
                    .and_then(|a| a.iter().rev().find(|r| r["id"].as_str() == Some(name))),
            };
            record.and_then(under)
        })
        .unwrap_or_else(|| asked.to_string())
}

/// The pass a verdict's answer says it was recorded from (FTR-035): the record itself, or the item
/// with the record last in its list.
fn heard_pass(resp: &str) -> Option<String> {
    let v: Value = serde_json::from_str(resp).ok()?;
    let pass = |r: &Value| -> Option<String> {
        r["heard"]["pass"]
            .as_str()
            .filter(|p| !p.is_empty())
            .map(String::from)
    };
    let def = &v["definition"];
    pass(&v)
        .or_else(|| {
            def["signoffs"]
                .as_array()
                .and_then(|a| a.last())
                .and_then(pass)
        })
        .or_else(|| {
            def["approvals"]
                .as_array()
                .and_then(|a| a.last())
                .and_then(pass)
        })
        .or_else(|| pass(&def["approval"]))
}

/// What a verdict recorded from the person's answer in the conversation adds to its sentence
/// (FTR-035); nothing for any other verdict.
fn heard_note(resp: &str) -> String {
    heard_pass(resp)
        .map(|p| format!(", recorded from the person's answer in the conversation (pass {p})"))
        .unwrap_or_default()
}

/// What `board` and `review --pending` say about decisions (FTR-028): the mode with the
/// delegations in force (`None` in plain monitor mode), and one line per delegated decision
/// waiting to be kept or undone. Nothing when the decisions cannot be read.
fn decisions_summary(client: &Backend, p: &str) -> (Option<String>, Vec<String>) {
    let Ok(v) = client
        .get(&format!("/projects/{p}/decisions"))
        .and_then(|r| Ok(serde_json::from_str::<Value>(&r)?))
    else {
        return (None, Vec::new());
    };
    let mode = v["mode"].as_str().unwrap_or("monitor");
    let month = |m: &str| {
        [
            "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
        ]
        .get(m.parse::<usize>().unwrap_or(0).wrapping_sub(1))
        .copied()
        .unwrap_or("")
    };
    let in_force: Vec<String> = v["delegations"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|g| g["in_force"] == true)
        .map(|g| {
            let words = |k: &str| {
                g[k].as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .map(String::from)
                    .collect::<Vec<_>>()
            };
            let mut what = words("verdicts");
            what.extend(words("kinds"));
            what.extend(words("items"));
            if let Some(m) = g["milestone"].as_str().filter(|m| !m.is_empty()) {
                what.push(m.to_string());
            }
            if g["all"] == true {
                what.push("every item".into());
            }
            let until = g["until"].as_str().unwrap_or("");
            let day = match (until.get(8..10), until.get(5..7)) {
                (Some(d), Some(m)) => format!("{} {}", d.trim_start_matches('0'), month(m)),
                _ => until.to_string(),
            };
            format!(
                "{} ({}, until {day})",
                g["id"].as_str().unwrap_or(""),
                what.join(", ")
            )
        })
        .collect();
    let line = if mode == "monitor" && in_force.is_empty() {
        None
    } else if in_force.is_empty() {
        Some(format!("Decisions: {mode}"))
    } else {
        Some(format!("Decisions: {mode} — {}", in_force.join("; ")))
    };
    let review = v["to_review"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|r| {
            format!(
                "{}  {}{}  under {}  ({})",
                r["code"].as_str().unwrap_or(""),
                r["verdict"].as_str().unwrap_or(""),
                r["signoff"]
                    .as_str()
                    .map(|s| format!(" {s}"))
                    .unwrap_or_default(),
                r["delegation"].as_str().unwrap_or(""),
                r["decision"].as_str().unwrap_or("")
            )
        })
        .collect();
    (line, review)
}

/// One line per delegation: what it covers and where it stands.
fn delegation_line(g: &Value) -> String {
    let list = |k: &str| {
        g[k].as_array()
            .map(|a| {
                a.iter()
                    .filter_map(Value::as_str)
                    .collect::<Vec<_>>()
                    .join(", ")
            })
            .unwrap_or_default()
    };
    let mut scope: Vec<String> = Vec::new();
    for (k, label) in [("steps", "at"), ("items", "items"), ("kinds", "kinds")] {
        let l = list(k);
        if !l.is_empty() {
            scope.push(format!("{label} {l}"));
        }
    }
    if let Some(m) = g["milestone"].as_str().filter(|m| !m.is_empty()) {
        scope.push(format!("milestone {m}"));
    }
    if g["all"].as_bool() == Some(true) {
        scope.push("every item".into());
    }
    format!(
        "{}  {}  {} ({}) until {}{}",
        g["id"].as_str().unwrap_or(""),
        g["state"].as_str().unwrap_or(""),
        list("verdicts"),
        scope.join("; "),
        g["until"].as_str().unwrap_or(""),
        g["note"]
            .as_str()
            .filter(|n| !n.is_empty())
            .map(|n| format!(" — {n}"))
            .unwrap_or_default()
    )
}

fn print_waiting(waiting: &Value) {
    for w in waiting.as_array().into_iter().flatten() {
        let place = w["place"].as_str().unwrap_or("");
        let at = match (place, w["delegation"].as_str(), w["url"].as_str()) {
            ("delegated", Some(d), _) => format!("for the agent under {d}"),
            (_, _, Some(u)) => format!("on the {place} ({u})"),
            _ => format!("on the {place}"),
        };
        println!(
            "  {}  {}  {at}",
            w["code"].as_str().unwrap_or(""),
            w["what"].as_str().unwrap_or("")
        );
    }
}

/// Print a proposal of default delegations (FTR-028 R-5): the mode and each delegation.
fn print_defaults(cli: &Cli, v: &Value) -> anyhow::Result<()> {
    if cli.json {
        println!("{}", serde_json::to_string_pretty(v)?);
        return Ok(());
    }
    println!(
        "Decisions: {} mode, proposed",
        v["mode"].as_str().unwrap_or("monitor")
    );
    let list = v["delegations"].as_array().cloned().unwrap_or_default();
    if list.is_empty() {
        println!("  no delegations: every decision stays the person's");
    }
    for g in &list {
        println!("  {}", delegation_line(g).trim_start());
    }
    if !list.is_empty() {
        println!("they wait on the Review page for the person to grant");
    }
    Ok(())
}

/// `kanbanr decisions defaults --process <name> --dry-run`: needs no board (FTR-028 R-5).
fn run_defaults_preview(cli: &Cli, name: &str) -> anyhow::Result<()> {
    let (file, _) = resolve_process(cli, name)?;
    let config = file.into_config(name);
    let (mode, delegations) = kanbanr_core::decisions::proposed_defaults(
        &config,
        Some(name),
        &kanbanr_core::now_rfc3339(),
    );
    print_defaults(cli, &json!({"mode": mode, "delegations": delegations}))
}

/// `kanbanr decisions heard`, Claude Code's PostToolUse hook on AskUserQuestion (FTR-035). Reads
/// the payload on stdin; for each tagged question the person answered with its approving option it
/// writes a one-time pass and tells the agent the command that records it. It never blocks and never
/// exits non-zero: every outcome is silence or one `additionalContext` answer.
fn run_decisions_heard(cli: &Cli, client: Option<&Backend>) -> anyhow::Result<()> {
    use kanbanr_core::passes::{self, Listened};
    let payload: Value = serde_json::from_str(&hook_stdin()).unwrap_or(Value::Null);
    // The marker `decisions asked` left when it saw the question before it was shown (DEF-126),
    // used once; none, or a board this hook cannot read, makes no pass.
    let marker = match (
        client.map(Backend::store),
        payload.get("tool_use_id").and_then(Value::as_str),
    ) {
        (Some(store), Some(id)) if !id.is_empty() && store.data_dir().is_dir() => {
            passes::take_marker(store, id, &kanbanr_core::now_rfc3339())
                .ok()
                .flatten()
        }
        _ => None,
    };
    let lines: Vec<String> = match passes::listen(&payload, marker.as_ref()) {
        // Silent unless the payload holds a tagged question: then one line says why (DEF-126).
        Listened::Quiet(why) => {
            let tagged = ["tool_response", "tool_input"].iter().any(|side| {
                payload[*side]["questions"].as_array().is_some_and(|qs| {
                    qs.iter().any(|q| {
                        q["question"]
                            .as_str()
                            .is_some_and(|t| passes::parse_tag(t).is_some())
                    })
                })
            });
            if !tagged {
                return Ok(());
            }
            vec![format!("kanbanr: no pass was made: {why}")]
        }
        Listened::Declined(declined) => declined
            .iter()
            .map(|(tag, answer)| passes::declined_line(tag, answer))
            .collect(),
        Listened::Answered(answers, declined) => {
            let Some(client) = client else {
                return Ok(());
            };
            let store = client.store();
            // No board here: nothing to say.
            if !store.data_dir().is_dir() {
                return Ok(());
            }
            let here = project::resolve_project(cli.project.as_deref());
            let now = kanbanr_core::now_rfc3339();
            // The passes come first, then what was refused (DEF-110).
            let mut lines: Vec<String> = answers
                .iter()
                .map(|a| match passes::issue(store, a, &now) {
                    Ok(Ok(pass)) => {
                        let mut command = match &a.tag.signoff {
                            name if !name.is_empty() => {
                                format!("kanbanr signoff {} {name}", pass.code)
                            }
                            _ => format!("kanbanr {} {}", pass.verdict, pass.code),
                        };
                        command.push_str(&format!(" --rev {} --pass {}", pass.rev, pass.id));
                        if here.as_deref() != Some(pass.project.as_str()) {
                            command.push_str(&format!(" --project {}", pass.project));
                        }
                        passes::context_line(&pass, &command)
                    }
                    Ok(Err(why)) => format!("kanbanr: no pass was made: {why}"),
                    Err(e) => format!("kanbanr: no pass was made: {e}"),
                })
                .collect();
            lines.extend(
                declined
                    .iter()
                    .map(|(tag, answer)| passes::declined_line(tag, answer)),
            );
            lines
        }
    };
    if !lines.is_empty() {
        println!(
            "{}",
            json!({"hookSpecificOutput": {
                "hookEventName": "PostToolUse",
                "additionalContext": lines.join("\n"),
            }})
        );
    }
    Ok(())
}

/// `kanbanr decisions asked`, Claude Code's PreToolUse hook on AskUserQuestion (DEF-126). Reads
/// the payload on stdin: a tagged question the agent answered itself is denied before the person
/// sees it; any other tagged question gets a one-time marker the answer hook reads. Prints nothing
/// else, and never exits non-zero (an unwritable pass folder leaves no marker, and the answer hook
/// says why it made no pass).
fn run_decisions_asked(client: Option<&Backend>) -> anyhow::Result<()> {
    use kanbanr_core::passes::{self, Seen};
    let payload: Value = serde_json::from_str(&hook_stdin()).unwrap_or(Value::Null);
    match passes::seen(&payload) {
        Seen::Quiet(_) => {}
        Seen::Refuse(_) => println!(
            "{}",
            json!({"hookSpecificOutput": {
                "hookEventName": "PreToolUse",
                "permissionDecision": "deny",
                "permissionDecisionReason":
                    "kanbanr: a decision question is answered by the person, not pre-filled",
            }})
        ),
        Seen::Mark(marker) => {
            if let Some(store) = client.map(Backend::store)
                && store.data_dir().is_dir()
            {
                let _ = passes::mark(store, &marker, &kanbanr_core::now_rfc3339());
            }
        }
    }
    Ok(())
}

/// The question to ask the person for a verdict, from the board (FTR-035): the text, header and
/// options for AskUserQuestion, the tag the hook reads back, and the command the pass stands in
/// for. Light checks only: the mode, the verdict, the item and its definition, a sign-off some
/// gate asks for, something to ratify.
fn conversation_question(
    store: &kanbanr_core::Store,
    project: &str,
    verdict: &str,
    code: &str,
    name: Option<&str>,
) -> anyhow::Result<Value> {
    use kanbanr_core::passes::{self, Tag};
    let mode = kanbanr_core::decisions::load(store, project)?.mode();
    if mode != kanbanr_core::decisions::Mode::Conversation {
        anyhow::bail!(
            "this project takes decisions on the monitor (mode: {}): say what waits there, \
             never ask for a verdict",
            mode.as_str()
        );
    }
    if !matches!(verdict, "approve" | "ratify" | "signoff") {
        anyhow::bail!("a question is asked for approve, ratify or signoff, not `{verdict}`");
    }
    let board = store.load(project)?;
    let feature = board.feature(code)?;
    let Some(definition) = feature.definition.as_ref() else {
        anyhow::bail!("{code} has no definition to ask about");
    };
    let signoff = match (verdict, name) {
        ("signoff", None) => anyhow::bail!("a sign-off question needs the sign-off's name"),
        ("signoff", Some(n)) => {
            if !board
                .config
                .effective_gates()
                .values()
                .any(|g| g.signoffs.iter().any(|x| x == n))
            {
                anyhow::bail!("no gate of project {project} asks for sign-off `{n}`");
            }
            n.to_string()
        }
        _ => String::new(),
    };
    if verdict == "ratify" && !kanbanr_core::doctor::awaiting_ratification(feature) {
        anyhow::bail!("{code} has nothing to ratify");
    }
    let rev = definition.content_rev();
    let tag = Tag {
        verdict: if verdict == "signoff" {
            format!("signoff:{signoff}")
        } else {
            verdict.to_string()
        },
        code: code.to_string(),
        signoff: signoff.clone(),
        rev: rev.clone(),
        project: project.to_string(),
    };
    let title = &feature.title;
    let rev8 = rev.get(..8).unwrap_or(&rev);
    let asked = match verdict {
        "approve" => format!("Approve {code} \"{title}\" 's definition"),
        "ratify" => format!("Ratify {code} \"{title}\", built under a recorded bypass,"),
        _ => format!("Sign off {signoff} on {code} \"{title}\""),
    };
    let label = passes::approving_label(&tag.verdict);
    let command = match verdict {
        "signoff" => format!("kanbanr signoff {code} {signoff} --rev {rev} --pass <ID>"),
        v => format!("kanbanr {v} {code} --rev {rev} --pass <ID>"),
    };
    Ok(json!({
        "question": format!(
            "{asked} as it stands (rev {rev8})? {}",
            passes::tag_text(&tag)
        ),
        "header": label,
        "options": [
            {
                "label": label,
                "description": "Record it now as your decision; kanbanr keeps this question and \
                                your answer on the record",
            },
            {
                "label": "Not yet",
                "description": "Record nothing; tell your agent what to change or what you need to \
                                see first",
            },
        ],
        "multiSelect": false,
        "tag": passes::tag_text(&tag),
        "rev": rev,
        "command": command,
    }))
}

/// `kanbanr decisions question`: print the board's question for a verdict, as text or `--json`.
fn run_decisions_question(
    cli: &Cli,
    client: &Backend,
    verdict: &str,
    code: &str,
    name: Option<&str>,
) -> anyhow::Result<()> {
    let p = require_project(cli)?;
    let q = conversation_question(client.store(), &p, verdict, code, name)?;
    if cli.json {
        println!("{}", serde_json::to_string_pretty(&q)?);
        return Ok(());
    }
    println!("Ask the person with AskUserQuestion, verbatim, one question:");
    println!("  question: {}", q["question"].as_str().unwrap_or(""));
    println!("  header:   {}", q["header"].as_str().unwrap_or(""));
    for o in q["options"].as_array().into_iter().flatten() {
        println!(
            "  option:   {} — {}",
            o["label"].as_str().unwrap_or(""),
            o["description"].as_str().unwrap_or("")
        );
    }
    println!(
        "A hook answers with the command to run; it stands for: {}",
        q["command"].as_str().unwrap_or("")
    );
    Ok(())
}

fn run_decisions(cli: &Cli, client: &Backend, cmd: &DecisionsCmd) -> anyhow::Result<()> {
    let p = require_project(cli)?;
    let base = format!("/projects/{p}/decisions");
    let show = |resp: &str, human: &dyn Fn(&Value)| -> anyhow::Result<()> {
        if cli.json {
            println!("{}", pretty(resp));
        } else {
            human(&serde_json::from_str::<Value>(resp)?);
        }
        Ok(())
    };
    match cmd {
        DecisionsCmd::Heard => run_decisions_heard(cli, Some(client)),
        DecisionsCmd::Asked => run_decisions_asked(Some(client)),
        DecisionsCmd::Question {
            verdict,
            code,
            name,
        } => run_decisions_question(cli, client, verdict, code, name.as_deref()),
        DecisionsCmd::Show => {
            let resp = get_decisions(client, &base)?;
            show(&resp, &|v| {
                println!("Decisions: {}", v["mode"].as_str().unwrap_or("monitor"));
                if v["mode"].as_str() == Some("conversation") {
                    println!(
                        "  item verdicts are asked in the conversation (`kanbanr decisions \
                         question <approve|ratify|signoff> <CODE> [<NAME>]`), not on the monitor"
                    );
                }
                let gs = v["delegations"].as_array().cloned().unwrap_or_default();
                if gs.is_empty() {
                    println!("no delegations");
                }
                for g in &gs {
                    println!("  {}", delegation_line(g));
                    // DEF-080: the board's history cannot be read, so the grant cannot be checked.
                    if let Some(why) = g["grant_unverifiable"].as_str() {
                        println!("    can't be checked: {why}");
                    }
                    for line in permission_hint(v, g["id"].as_str()) {
                        println!("    {line}");
                    }
                }
                let review = v["to_review"].as_array().cloned().unwrap_or_default();
                if !review.is_empty() {
                    println!("delegated decisions to review on the Review page:");
                    for r in &review {
                        println!(
                            "  {}  {} {}  under {}",
                            r["decision"].as_str().unwrap_or(""),
                            r["verdict"].as_str().unwrap_or(""),
                            r["signoff"].as_str().unwrap_or(""),
                            r["delegation"].as_str().unwrap_or("")
                        );
                    }
                }
                let waiting = &v["waiting"];
                if waiting.as_array().is_some_and(|a| !a.is_empty()) {
                    println!("waiting for a decision:");
                    print_waiting(waiting);
                }
            })
        }
        DecisionsCmd::Mode { mode, reason } => {
            let who = verdict_author(cli, None)?;
            let resp = client.write(
                Method::Put,
                &format!("{base}/mode"),
                Some(json!({"mode": mode, "reason": reason, "by": who})),
            )?;
            show(&resp, &|v| {
                if v["already_recorded"].as_bool() == Some(true) {
                    println!("decisions are already taken in {mode} mode; nothing recorded");
                } else {
                    println!("decisions: {mode} mode, set by {who}");
                }
                if v["waiting"].as_array().is_some_and(|a| !a.is_empty()) {
                    println!("waiting for a decision, in its place now:");
                    print_waiting(&v["waiting"]);
                }
            })?;
            if !cli.json && mode.as_str() == "delegated" {
                print_permission_hint(client, &base, None);
            }
            Ok(())
        }
        DecisionsCmd::Propose {
            verdict,
            step,
            item,
            kind,
            milestone,
            all,
            until,
            note,
        } => {
            let until = kanbanr_core::decisions::until_of(until, &kanbanr_core::now_rfc3339())?;
            let who = verdict_author(cli, None).unwrap_or_else(|_| "Claude".into());
            let resp = client.write(
                Method::Post,
                &format!("{base}/delegations"),
                Some(json!({
                    "verdicts": verdict, "steps": step, "items": item, "kinds": kind,
                    "milestone": milestone, "all": all, "until": until, "note": note, "by": who
                })),
            )?;
            show(&resp, &|g| {
                println!(
                    "{} proposed: the person grants it on the Review page before it covers \
                     anything",
                    g["id"].as_str().unwrap_or("")
                );
            })
        }
        DecisionsCmd::Grant { id } => {
            // Granted as it stands now: the rev read here is the one the grant is pinned to.
            let view: Value = serde_json::from_str(&client.get(&base)?)?;
            let rev = view["delegations"]
                .as_array()
                .and_then(|a| a.iter().find(|g| g["id"] == id.as_str()))
                .and_then(|g| g["rev"].as_str().map(String::from))
                .ok_or_else(|| anyhow::anyhow!("there is no delegation {id}"))?;
            let who = verdict_author(cli, None)?;
            let resp = client.write(
                Method::Post,
                &format!("{base}/delegations/{}/grant", urlencode_segment(id)),
                Some(json!({"rev": rev, "by": who})),
            )?;
            show(&resp, &|g| {
                println!("{} granted by {who}", delegation_line(g))
            })?;
            if !cli.json {
                print_permission_hint(client, &base, Some(id.as_str()));
            }
            Ok(())
        }
        DecisionsCmd::Revoke { id, reason } => {
            let who = verdict_author(cli, None).unwrap_or_else(|_| "Claude".into());
            let resp = client.write(
                Method::Post,
                &format!("{base}/delegations/{}/revoke", urlencode_segment(id)),
                Some(json!({"reason": reason, "by": who})),
            )?;
            show(&resp, &|_| println!("{id} revoked"))
        }
        DecisionsCmd::Defaults { process, dry_run } => {
            let who = verdict_author(cli, None).unwrap_or_else(|_| "Claude".into());
            let resp = client.write(
                Method::Post,
                &format!("{base}/defaults"),
                Some(json!({"process": process, "dry_run": dry_run, "by": who})),
            )?;
            let v: Value = serde_json::from_str(&resp)?;
            if *dry_run {
                return print_defaults(cli, &v);
            }
            if cli.json {
                println!("{}", pretty(&resp));
            } else {
                let made = v.as_array().cloned().unwrap_or_default();
                if made.is_empty() {
                    println!(
                        "no default delegations for this process: every decision stays the person's"
                    );
                }
                for g in &made {
                    println!(
                        "{} proposed: {}",
                        g["id"].as_str().unwrap_or(""),
                        delegation_line(g)
                    );
                }
                if !made.is_empty() {
                    println!("they wait on the Review page for the person to grant");
                }
            }
            Ok(())
        }
        DecisionsCmd::Review {
            decision,
            keep,
            undo: _,
            reason,
        } => {
            let who = verdict_author(cli, None)?;
            let verdict = if *keep { "keep" } else { "undo" };
            let resp = client.write(
                Method::Post,
                &format!("{base}/reviews"),
                Some(
                    json!({"decision": decision, "verdict": verdict, "reason": reason, "by": who}),
                ),
            )?;
            show(&resp, &|_| {
                println!(
                    "{decision}: {} by {who}",
                    if *keep { "kept" } else { "undone" }
                )
            })
        }
    }
}

fn run_prepare(cli: &Cli, client: &Backend, cmd: &PrepareCmd) -> anyhow::Result<()> {
    let p = require_project(cli)?;
    let sources = |given: &[String]| -> anyhow::Result<Vec<Value>> {
        given
            .iter()
            .map(|s| {
                let s = kanbanr_core::prepared::parse_source(s)?;
                Ok(json!({"label": s.label, "url": s.url}))
            })
            .collect()
    };
    let (body, what) = match cmd {
        PrepareCmd::List { all, item, release } => {
            let mut q = vec![format!("state={}", if *all { "all" } else { "open" })];
            if let Some(i) = item {
                q.push(format!("item={}", urlencode_segment(i)));
            }
            if let Some(r) = release {
                q.push(format!("release={}", urlencode_segment(r)));
            }
            let resp = client.get(&format!("/projects/{p}/prepared?{}", q.join("&")))?;
            // A file that cannot be read is skipped by the listing; name it here.
            let store =
                kanbanr_core::Store::new(project::resolve_data_dir(cli.data_dir.as_deref()));
            if let Ok((_, bad)) = kanbanr_core::prepared::read_all(&store, &p) {
                for b in bad {
                    eprintln!("warning: {b} could not be read, so it is not listed");
                }
            }
            let rows: Vec<Value> = serde_json::from_str(&resp)?;
            if cli.json {
                println!("{}", serde_json::to_string_pretty(&rows)?);
            } else if rows.is_empty() {
                println!(
                    "no prepared records{}",
                    if *all { "" } else { " wait for the person" }
                );
            } else {
                for r in &rows {
                    let state = r["state"].as_str().unwrap_or("");
                    let why = r["stale_why"].as_str().unwrap_or("");
                    println!(
                        "{}  {}  {}  by {}{}",
                        r["id"].as_str().unwrap_or(""),
                        r["kind"].as_str().unwrap_or(""),
                        state,
                        r["by"].as_str().unwrap_or(""),
                        if why.is_empty() {
                            String::new()
                        } else {
                            format!(" ({why})")
                        }
                    );
                }
            }
            return Ok(());
        }
        PrepareCmd::Signoff {
            code,
            name,
            note,
            doc,
            sources: s,
            batch: _,
        } => (
            json!({
                "kind": "signoff",
                "subject": {"item": code, "signoff": name},
                "fields": {"note": note.clone().unwrap_or_default(), "doc": doc.clone().unwrap_or_default()},
                "sources": sources(s)?,
            }),
            format!("sign-off {name} of {code}"),
        ),
        PrepareCmd::Promotion {
            version,
            stage,
            checked,
            sources: s,
            batch: _,
        } => (
            json!({
                "kind": "promotion",
                "subject": {"release": version, "stage": stage.clone().unwrap_or_default()},
                "fields": {"checked": checked},
                "sources": sources(s)?,
            }),
            format!("promotion of {version}"),
        ),
        PrepareCmd::Gate {
            name,
            passed,
            failed: _,
            commit,
            url,
            note,
            sources: s,
            batch: _,
        } => {
            let sha = gate_commit(code_repo().as_deref(), commit.as_deref(), *passed)?;
            let mut fields = json!({"passed": *passed});
            if let Some(u) = url {
                fields["url"] = json!(u);
            }
            if let Some(n) = note {
                fields["note"] = json!(n);
            }
            (
                json!({
                    "kind": "gate-result",
                    "subject": {"gate": name, "commit": sha},
                    "fields": fields,
                    "sources": sources(s)?,
                }),
                format!(
                    "gate {name} {} on {}",
                    if *passed { "passed" } else { "failed" },
                    &sha[..7]
                ),
            )
        }
        PrepareCmd::Text {
            code,
            target,
            still_right,
            why,
            correction,
            sources: s,
        } => {
            let fields = if *still_right {
                json!({"outcome": "confirmed", "why": why.clone().unwrap_or_default()})
            } else {
                json!({"outcome": "corrected", "correction": correction.clone().unwrap_or_default()})
            };
            (
                json!({
                    "kind": "text-check",
                    "subject": {"item": code, "target": target},
                    "fields": fields,
                    "sources": sources(s)?,
                }),
                format!("check of {target} for {code}"),
            )
        }
        PrepareCmd::Test {
            code,
            requirement,
            test,
            passed: _,
            failed,
            retired,
            note,
            rev,
            sources: s,
            batch: _,
        } => {
            let state = if *retired {
                "retired"
            } else if *failed {
                "red"
            } else {
                "green"
            };
            let mut fields = json!({"state": state});
            if let Some(note) = note {
                fields["note"] = json!(note);
            }
            if let Some(rev) = rev {
                fields["checked_rev"] = json!(rev);
            }
            (
                json!({
                    "kind": "manual-test",
                    "subject": {"item": code, "requirement": requirement, "test": test},
                    "fields": fields,
                    "sources": sources(s)?,
                }),
                if *retired {
                    format!("the retirement of {code} {requirement}")
                } else {
                    format!("the result of {code} {requirement}")
                },
            )
        }
        PrepareCmd::SystemBaseline {
            note,
            sources: s,
            batch: _,
        } => (
            json!({
                "kind": "system-baseline",
                "subject": {"target": "system-baseline"},
                "fields": {"note": note.clone().unwrap_or_default()},
                "sources": sources(s)?,
            }),
            "the acceptance of the system baseline".to_string(),
        ),
        PrepareCmd::Recode {
            sources: s,
            batch: _,
        } => {
            let mut given = sources(s)?;
            if given.is_empty() {
                given.push(json!({"label": "the plan from kanbanr feature recode", "url": ""}));
            }
            (
                json!({
                    "kind": "recode",
                    "subject": {},
                    "sources": given,
                }),
                "the recode of codes to their kinds' prefixes".to_string(),
            )
        }
        PrepareCmd::Ratify {
            code,
            reason,
            sources: s,
            batch: _,
        } => (
            json!({
                "kind": "ratification",
                "subject": {"item": code},
                "fields": {"reason": reason},
                "sources": sources(s)?,
            }),
            format!("ratification of {code}"),
        ),
    };
    let mut body = body;
    let batch = batch_of(cmd);
    if let Some(b) = batch {
        body["batch"] = json!(b);
    }
    body["by"] = json!(verdict_author(cli, None)?);
    let resp = client.write_in(
        Method::Post,
        &format!("/projects/{p}/prepared"),
        Some(body),
        scm::repo_root().as_deref(),
    )?;
    let v: Value = serde_json::from_str(&resp)?;
    // A gate result no release stage asks for is recorded, and said so (DEF-095).
    if let Some(w) = v["warning"].as_str().filter(|w| !w.is_empty()) {
        eprintln!("warning: {w}");
    }
    if cli.json {
        println!("{}", pretty(&resp));
        return Ok(());
    }
    if v["kind"] == "text-check" {
        println!(
            "recorded {what} ({}): the docs-folded sign-off takes it",
            v["id"].as_str().unwrap_or("")
        );
        return Ok(());
    }
    let page = kanbanr_core::prepared::page_of(v["kind"].as_str().unwrap_or(""));
    println!(
        "prepared {what} ({}): waiting for the person on {}/p/{p}/{page}{}",
        v["id"].as_str().unwrap_or(""),
        monitor_url(),
        batch.map(|b| format!(" in batch {b}")).unwrap_or_default()
    );
    Ok(())
}

/// The batch a prepare command names (FTR-037, FTR-055), for the seven that take one: one place
/// writes it to the record's body.
fn batch_of(cmd: &PrepareCmd) -> Option<&String> {
    match cmd {
        PrepareCmd::Signoff { batch, .. }
        | PrepareCmd::Promotion { batch, .. }
        | PrepareCmd::Gate { batch, .. }
        | PrepareCmd::Ratify { batch, .. }
        | PrepareCmd::SystemBaseline { batch, .. }
        | PrepareCmd::Recode { batch, .. }
        | PrepareCmd::Test { batch, .. } => batch.as_ref(),
        PrepareCmd::Text { .. } | PrepareCmd::List { .. } => None,
    }
}

fn run_gate(cli: &Cli, client: &Backend, cmd: &GateCmd) -> anyhow::Result<()> {
    let p = require_project(cli)?;
    match cmd {
        GateCmd::Record {
            name,
            passed,
            failed: _,
            commit,
            url,
            note,
            by,
            source,
        } => {
            let sha = gate_commit(code_repo().as_deref(), commit.as_deref(), *passed)?;
            let by = verdict_author(cli, by.as_ref())?;
            let resp = client.write(
                Method::Post,
                &format!("/projects/{p}/gate-results"),
                Some(obj(vec![
                    ("name", Some(json!(name))),
                    ("commit", Some(json!(sha))),
                    ("passed", Some(json!(*passed))),
                    ("by", Some(json!(by))),
                    ("url", url.clone().map(|u| json!(u))),
                    ("note", note.clone().map(|n| json!(n))),
                    ("source", source.clone().map(|s| json!(s))),
                ])),
            )?;
            let mut said = format!(
                "gate {name} {} on {}, recorded by {by}",
                if *passed { "passed" } else { "failed" },
                &sha[..7]
            );
            // The result shipped the release that waited on it (DEF-049).
            let settled = serde_json::from_str::<Value>(&resp)
                .ok()
                .and_then(|v| v["settled"].as_str().map(str::to_string));
            if let Some(version) = &settled {
                said.push_str(&format!("; {version} shipped"));
            }
            print_write(cli, &resp, said);
            Ok(())
        }
        GateCmd::List { name, commit } => {
            let sha = match commit {
                Some(rev) => {
                    let root = code_repo().ok_or_else(|| {
                        anyhow::anyhow!("--commit needs a code repository to resolve '{rev}' in")
                    })?;
                    Some(
                        coderepo::rev_parse(&root, rev)
                            .map_err(|e| anyhow::anyhow!("'{rev}' is not a commit here: {e}"))?,
                    )
                }
                None => None,
            };
            let mut q: Vec<String> = Vec::new();
            if let Some(n) = name {
                q.push(format!("name={}", urlencode_segment(n)));
            }
            if let Some(c) = &sha {
                q.push(format!("commit={c}"));
            }
            let path = if q.is_empty() {
                format!("/projects/{p}/gate-results")
            } else {
                format!("/projects/{p}/gate-results?{}", q.join("&"))
            };
            let resp = client.get(&path)?;
            let mut rows: Vec<Value> = serde_json::from_str(&resp)?;
            rows.reverse();
            if cli.json {
                println!("{}", serde_json::to_string_pretty(&rows)?);
            } else if rows.is_empty() {
                println!("(no gate results recorded)");
            } else {
                for r in &rows {
                    let g = |k: &str| r[k].as_str().unwrap_or("").to_string();
                    let commit = g("commit");
                    let mut line = format!(
                        "{:<10} {:<6} {}  {}  {}",
                        g("name"),
                        if r["passed"].as_bool().unwrap_or(false) {
                            "passed"
                        } else {
                            "FAILED"
                        },
                        &commit[..commit.len().min(7)],
                        g("at"),
                        g("by"),
                    );
                    if g("source") == "local" {
                        line.push_str("  (local)");
                    }
                    if !g("url").is_empty() {
                        line.push_str(&format!("  {}", g("url")));
                    }
                    if !g("note").is_empty() {
                        line.push_str(&format!("  - {}", g("note")));
                    }
                    println!("{line}");
                }
            }
            Ok(())
        }
    }
}

fn run_release(cli: &Cli, client: &Backend, cmd: &ReleaseCmd) -> anyhow::Result<()> {
    let p = require_project(cli)?;
    match cmd {
        ReleaseCmd::Measures {
            version,
            from,
            dry_run,
            checks,
        } => measurescmd::release_measures(
            client,
            cli.json,
            &p,
            version,
            from.as_deref(),
            *dry_run,
            *checks,
            code_repo().as_deref(),
        )?,
        ReleaseCmd::Add {
            version,
            target,
            name,
            patch_of: Some(parent),
            from_failed_tag: true,
            link,
            notes,
        } => {
            let _ = (target, name);
            let by = verdict_author(cli, None)?;
            let resp = client.write_in(
                Method::Post,
                &format!(
                    "/projects/{p}/releases/{}/patch-from-tag",
                    urlencode_segment(parent)
                ),
                Some(obj(vec![
                    ("version", Some(json!(version))),
                    ("by", Some(json!(by))),
                    ("link", link.clone().map(|l| json!(l))),
                    ("notes", notes.clone().map(|n| json!(n))),
                ])),
                code_repo().as_deref(),
            )?;
            let v: Value = serde_json::from_str(&resp)?;
            let said = format!(
                "added {version}, a patch of {parent}: defect {} filed, {} planned, {parent} superseded",
                v["defect"].as_str().unwrap_or_default(),
                v["planned"].as_array().map_or(0, Vec::len)
            );
            print_write(cli, &resp, said);
        }
        ReleaseCmd::Add {
            version,
            target,
            name,
            patch_of,
            ..
        } => {
            let by = match patch_of {
                Some(_) => Some(verdict_author(cli, None)?),
                None => None,
            };
            let resp = client.write_in(
                Method::Post,
                &format!("/projects/{p}/releases"),
                Some(obj(vec![
                    ("version", Some(json!(version))),
                    ("target", target.clone().map(|t| json!(t))),
                    ("name", name.clone().map(|n| json!(n))),
                    ("patch_of", patch_of.clone().map(|v| json!(v))),
                    ("by", by.map(|b| json!(b))),
                ])),
                code_repo().as_deref(),
            )?;
            let said = match patch_of {
                Some(parent) => {
                    let v: Value = serde_json::from_str(&resp)?;
                    format!(
                        "added {version}, a patch of {parent}: {} made from the {parent} tag, at {}",
                        v["branch"].as_str().unwrap_or_default(),
                        v["stage"].as_str().unwrap_or_default()
                    )
                }
                None => format!("added release {version}"),
            };
            print_write(cli, &resp, said);
            // What the first release still needs (DEF-056): said once, for Claude to act on.
            if patch_of.is_none()
                && !cli.json
                && let Ok(v) = serde_json::from_str::<Value>(&resp)
            {
                for line in v["next"].as_array().into_iter().flatten() {
                    println!("next, for the agent: {}", line.as_str().unwrap_or_default());
                }
            }
        }
        ReleaseCmd::Promote {
            version,
            stage,
            reason,
            by,
            plan: true,
            fetch,
            ..
        } => {
            let _ = by;
            print_release_plan(
                cli,
                client,
                &p,
                version,
                stage.as_deref(),
                reason.as_deref(),
                *fetch,
            )?;
        }
        ReleaseCmd::Stages => print_release_stages(cli, client, &p)?,
        ReleaseCmd::Notes {
            version,
            file,
            edit,
            changelog,
            by,
        } => release_notes(
            cli,
            client,
            &p,
            version,
            file.as_deref(),
            *edit,
            changelog.as_deref(),
            by.as_ref(),
        )?,
        ReleaseCmd::Redate { version, by } => {
            redate_release(cli, client, &p, version, by.as_ref())?
        }
        ReleaseCmd::Promote {
            version,
            stage,
            reason,
            note,
            by,
            plan: false,
            accept_untested,
            ..
        } => {
            promote_release(
                cli,
                client,
                &p,
                version,
                stage.as_deref(),
                reason.as_deref().or(note.as_deref()),
                by.as_ref(),
                accept_untested,
            )?;
        }
        ReleaseCmd::List => {
            let resp = client.get(&format!("/projects/{p}/releases"))?;
            if cli.json {
                println!("{}", pretty(&resp));
                return Ok(());
            }
            let releases: Vec<Value> = serde_json::from_str(&resp)?;
            if releases.is_empty() {
                println!("no releases yet — `kanbanr release add v0.1.0 --target YYYY-MM-DD`");
            }
            let project = get_project(client, &p)?;
            for r in releases {
                let version = r["version"].as_str().unwrap_or("");
                let planned = project
                    .features
                    .iter()
                    .filter(|f| f.release.as_deref() == Some(version))
                    .count();
                // The stage it is at (FEAT-183); none yet reads as not yet a candidate.
                let stage = r["stage"].as_str().filter(|s| !s.is_empty()).unwrap_or("—");
                // Tagged, not shipped: it waits for the workflow its tag started (DEF-049).
                let waiting = match project.config.cadence.tag_gate_name() {
                    Some(gate) if release_waits_on_tag(&r) => {
                        format!("  tagged, waiting for {gate}")
                    }
                    _ if release_waits_on_tag(&r) => "  tagged, not released yet".to_string(),
                    _ => String::new(),
                };
                // A shipped release says the day it shipped; one recorded from history says so
                // (FTR-131).
                let shipped = match r["shipped_at"].as_str().filter(|s| !s.is_empty()) {
                    Some(at) if r["state"] == "shipped" => {
                        let from_history = r["recorded_at"].as_str().is_some_and(|s| !s.is_empty());
                        format!(
                            "  shipped {}{}",
                            at.get(..10).unwrap_or(at),
                            if from_history { ", from history" } else { "" }
                        )
                    }
                    _ => String::new(),
                };
                println!(
                    "{:<12} {:<8} {:<12} target {:<10}  {planned} item(s){waiting}{shipped}",
                    version,
                    r["state"].as_str().unwrap_or(""),
                    stage,
                    r["target"].as_str().unwrap_or("—")
                );
                // A release recorded from history ran no stage, and says where it came from
                // (FTR-131).
                if r["recorded_at"].as_str().is_some_and(|s| !s.is_empty()) {
                    println!(
                        "{:<12} Recorded from history: no release stages were run.",
                        ""
                    );
                    if let Some(src) = r["source"].as_object() {
                        println!(
                            "{:<12} recorded from {} ({})",
                            "",
                            src.get("ref").and_then(Value::as_str).unwrap_or(""),
                            src.get("system").and_then(Value::as_str).unwrap_or("")
                        );
                    }
                }
            }
        }
        ReleaseCmd::Undo {
            version,
            reason,
            by,
        } => undo_release(cli, client, &p, version, reason, by.as_ref())?,
        ReleaseCmd::Remove { version } => {
            let resp = client.write(
                Method::Delete,
                &format!("/projects/{p}/releases/{}", urlencode_segment(version)),
                None,
            )?;
            print_write(cli, &resp, format!("removed {version}"));
        }
        ReleaseCmd::Plan {
            version,
            items,
            decision,
        } => {
            let resp = client.write(
                Method::Post,
                &format!("/projects/{p}/releases/{}/plan", urlencode_segment(version)),
                Some(plan_body(cli, items, decision.as_deref())?),
            )?;
            print_write(
                cli,
                &resp,
                format!(
                    "planned {} into {version}{}",
                    items.join(", "),
                    carried_note(decision.as_deref())
                ),
            );
            // The command's result, not a log (DEF-029): what the sprint is missing and how to add it.
            if !cli.json {
                let v: Value = serde_json::from_str(&resp)?;
                for o in v["not_in_sprint"].as_array().into_iter().flatten() {
                    let (code, sprint) = (
                        o["code"].as_str().unwrap_or_default(),
                        o["sprint"].as_str().unwrap_or_default(),
                    );
                    println!(
                        "{code} is in no sprint and {sprint} is running: kanbanr sprint plan {sprint} {code}"
                    );
                }
            }
        }
        // `cut --tag` is promotion to the last stage (FEAT-183): the tag comes with the main branch
        // fast-forwarded to the release, through the same preflight and rollback.
        ReleaseCmd::Cut {
            version,
            tag: true,
            accept_untested,
        } => {
            let project = get_project(client, &p)?;
            let last = project.config.cadence.stages().last().cloned();
            promote_release(
                cli,
                client,
                &p,
                version,
                last.as_deref(),
                None,
                None,
                accept_untested,
            )?;
        }
        ReleaseCmd::Cut {
            version,
            tag: false,
            accept_untested,
        } => {
            let by = verdict_author(cli, None)?;
            let resp = client.write(
                Method::Post,
                &format!("/projects/{p}/releases/{}/cut", urlencode_segment(version)),
                Some(obj(vec![
                    ("by", Some(json!(by))),
                    (
                        "accept_untested",
                        (!accept_untested.is_empty()).then(|| json!(accept_untested)),
                    ),
                ])),
            )?;
            let v: Value = serde_json::from_str(&resp)?;
            let release = &v["release"];
            let shipped: Vec<&str> = release["shipped"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|c| c.as_str())
                .collect();
            print_write(
                cli,
                &resp,
                format!(
                    "{version} shipped {} item(s); notes in {}",
                    shipped.len(),
                    release["notes_doc"].as_str().unwrap_or("")
                ),
            );
            if !cli.json {
                for c in release["carried"].as_array().into_iter().flatten() {
                    println!(
                        "  carried {} → {} ({})",
                        c["code"].as_str().unwrap_or(""),
                        c["to"].as_str().unwrap_or(""),
                        c["why"].as_str().unwrap_or("")
                    );
                }
            }
        }
    }
    Ok(())
}

/// Where a release's notes are, as `release notes` heads them: `release/v0.3.0 @ 8f995e1:
/// docs/guide/releases/v0.3.0.md`.
fn notes_where(notes: &Value) -> String {
    format!(
        "{} @ {}: {}",
        notes["branch"].as_str().unwrap_or_default(),
        notes["at"].as_str().unwrap_or_default(),
        notes["path"].as_str().unwrap_or_default()
    )
}

/// The text the person wrote in their editor, started on a copy of `text` (FEAT-216): `$VISUAL`,
/// then `$EDITOR`, then `vi`. The command may carry its own arguments (`code --wait`).
fn edit_in_editor(version: &str, text: &str) -> anyhow::Result<String> {
    let editor = ["VISUAL", "EDITOR"]
        .iter()
        .filter_map(|k| std::env::var(k).ok())
        .find(|v| !v.trim().is_empty())
        .unwrap_or_else(|| "vi".to_string());
    let dir = std::env::temp_dir().join(format!("kanbanr-notes-{}", std::process::id()));
    std::fs::create_dir_all(&dir)?;
    let copy = dir.join(format!("{version}.md"));
    std::fs::write(&copy, text)?;
    let mut words = editor.split_whitespace();
    let program = words.next().unwrap_or("vi");
    let status = std::process::Command::new(program)
        .args(words)
        .arg(&copy)
        .status()
        .map_err(|e| anyhow::anyhow!("could not start the editor `{editor}`: {e}"));
    let edited = status.and_then(|s| {
        if s.success() {
            Ok(std::fs::read_to_string(&copy)?)
        } else {
            Err(anyhow::anyhow!(
                "the editor `{editor}` exited with {s}: nothing was saved"
            ))
        }
    });
    let _ = std::fs::remove_dir_all(&dir);
    edited
}

/// `release notes` (FEAT-216): show the notes on `release/<V>`, or commit new text there.
#[allow(clippy::too_many_arguments)]
fn release_notes(
    cli: &Cli,
    client: &Backend,
    p: &str,
    version: &str,
    file: Option<&str>,
    edit: bool,
    changelog: Option<&str>,
    by: Option<&String>,
) -> anyhow::Result<()> {
    if file == Some("-") && changelog == Some("-") {
        anyhow::bail!("only one of --file and --changelog can read stdin (`-`)");
    }
    let route = format!(
        "/projects/{p}/releases/{}/notes",
        urlencode_segment(version)
    );
    let repo = code_repo();
    let current = || -> anyhow::Result<Value> {
        Ok(serde_json::from_str(
            &client.get_in(&route, repo.as_deref())?,
        )?)
    };
    let read_arg = |f: &str| -> anyhow::Result<String> {
        if f == "-" {
            use std::io::Read;
            let mut s = String::new();
            std::io::stdin().read_to_string(&mut s)?;
            Ok(s)
        } else {
            std::fs::read_to_string(f).map_err(|e| anyhow::anyhow!("could not read {f}: {e}"))
        }
    };
    let section = changelog.map(read_arg).transpose()?;
    let text = match (file, edit) {
        (None, false) if section.is_some() => None,
        (None, false) => {
            let notes = current()?;
            if cli.json {
                println!("{}", serde_json::to_string_pretty(&notes)?);
            } else {
                println!("{}", notes_where(&notes));
                if let Some(why) = notes["why_not"].as_str().filter(|w| !w.is_empty()) {
                    println!("({why})");
                }
                println!();
                print!("{}", notes["text"].as_str().unwrap_or_default());
                let missing: Vec<&str> = notes["unmentioned"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .collect();
                if !missing.is_empty() {
                    println!("\nNot mentioned yet: {}", missing.join(", "));
                }
            }
            return Ok(());
        }
        (Some(f), _) => Some(read_arg(f)?),
        (None, true) => {
            let notes = current()?;
            if !notes["editable"].as_bool().unwrap_or(false) {
                anyhow::bail!("{}", notes["why_not"].as_str().unwrap_or("not editable"));
            }
            let before = notes["text"].as_str().unwrap_or_default().to_string();
            let after = edit_in_editor(version, &before)?;
            if after == before && section.is_none() {
                println!("unchanged: nothing committed to {}", notes_where(&notes));
                return Ok(());
            }
            (after != before).then_some(after)
        }
    };
    let by = verdict_author(cli, by)?;
    let resp = client.write_in(
        Method::Put,
        &route,
        Some(json!({ "text": text, "changelog": section, "by": by })),
        repo.as_deref(),
    )?;
    let v: Value = serde_json::from_str(&resp)?;
    let sha = v["sha"].as_str().unwrap_or_default();
    let mut said = format!(
        "{version}'s notes at {}; {}",
        sha.get(..7).unwrap_or(sha),
        notes_where(&v["notes"])
    );
    if section.is_some() {
        let file = v["notes"]["changelog_path"]
            .as_str()
            .unwrap_or("the changelog");
        said.push_str(&format!(
            "\nchangelog: ## [{}] in {file} updated",
            version.trim_start_matches('v')
        ));
        // DEF-088: copies of the section already in the changelog were removed.
        let removed = v["changelog_copies_removed"].as_u64().unwrap_or(0);
        if removed > 0 {
            said.push_str(&format!(
                "\nchangelog: removed {removed} later {} of ## [{}] from {file}",
                if removed == 1 { "copy" } else { "copies" },
                version.trim_start_matches('v')
            ));
        }
    }
    if let Some(moved) = v["main_moved"].as_str().filter(|m| !m.is_empty()) {
        said.push_str(&format!("\n{moved}"));
    }
    print_write(cli, &resp, said);
    Ok(())
}

/// `release redate` (DEF-001): date the notes and the changelog today on `release/<V>`.
fn redate_release(
    cli: &Cli,
    client: &Backend,
    p: &str,
    version: &str,
    by: Option<&String>,
) -> anyhow::Result<()> {
    let by = verdict_author(cli, by)?;
    let resp = client.write_in(
        Method::Post,
        &format!(
            "/projects/{p}/releases/{}/redate",
            urlencode_segment(version)
        ),
        Some(json!({ "by": by })),
        code_repo().as_deref(),
    )?;
    let v: Value = serde_json::from_str(&resp)?;
    let sha = v["sha"].as_str().unwrap_or_default();
    let mut said = format!(
        "{version} dated at {}; {}",
        sha.get(..7).unwrap_or(sha),
        notes_where(&v["notes"])
    );
    if let Some(moved) = v["main_moved"].as_str().filter(|m| !m.is_empty()) {
        said.push_str(&format!("\n{moved}"));
    }
    print_write(cli, &resp, said);
    Ok(())
}

/// `release undo` (DEF-034): step the newest stage back through the same write path as a
/// promotion, and say where the release is now and what branch went.
fn undo_release(
    cli: &Cli,
    client: &Backend,
    p: &str,
    version: &str,
    reason: &str,
    by: Option<&String>,
) -> anyhow::Result<()> {
    let by = verdict_author(cli, by)?;
    let repo = code_repo();
    let resp = client.write_in(
        Method::Post,
        &format!("/projects/{p}/releases/{}/undo", urlencode_segment(version)),
        Some(json!({ "by": by, "reason": reason })),
        repo.as_deref(),
    )?;
    let v: Value = serde_json::from_str(&resp)?;
    let undone = &v["undone"];
    let now_at = v["now_at"]
        .as_str()
        .filter(|s| !s.is_empty())
        .unwrap_or("no stage");
    let date = undone["at"].as_str().unwrap_or_default();
    print_write(
        cli,
        &resp,
        format!(
            "{version}: undid {} (by {}, {}); now at {now_at}",
            undone["undoes"].as_str().unwrap_or_default(),
            undone["by"].as_str().unwrap_or_default(),
            date.get(..10).unwrap_or(date),
        ),
    );
    if cli.json {
        return Ok(());
    }
    // An adopted branch is kept (DEF-071).
    if let Some(kept) = v["branch_kept"].as_str().filter(|k| !k.is_empty()) {
        println!("{kept}");
    }
    if let Some(branch) = v["branch_deleted"].as_str().filter(|b| !b.is_empty()) {
        let subjects: Vec<&str> = v["commits_removed"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|c| c["subject"].as_str())
            .collect();
        println!(
            "deleted {branch} ({} commit(s) kanbanr wrote: {})",
            subjects.len(),
            if subjects.is_empty() {
                "none".to_string()
            } else {
                subjects.join("; ")
            }
        );
    }
    Ok(())
}

/// Promote a release (FEAT-183), with the code repository this command runs in. The stage is
/// worked out here when none is named, so the board's commit says where the release went.
#[allow(clippy::too_many_arguments)]
fn promote_release(
    cli: &Cli,
    client: &Backend,
    p: &str,
    version: &str,
    stage: Option<&str>,
    reason: Option<&str>,
    by: Option<&String>,
    accept_untested: &[String],
) -> anyhow::Result<()> {
    let by = verdict_author(cli, by)?;
    let stage = match stage {
        Some(s) => s.to_string(),
        None => next_release_stage(client, p, version)?,
    };
    let repo = code_repo();
    let resp = client.write_in(
        Method::Post,
        &format!(
            "/projects/{p}/releases/{}/promote",
            urlencode_segment(version)
        ),
        Some(obj(vec![
            ("stage", (!stage.is_empty()).then(|| json!(stage))),
            ("by", Some(json!(by))),
            ("reason", reason.map(|r| json!(r))),
            (
                "accept_untested",
                (!accept_untested.is_empty()).then(|| json!(accept_untested)),
            ),
        ])),
        repo.as_deref(),
    )?;
    let v: Value = serde_json::from_str(&resp)?;
    let mut said = if stage.is_empty() {
        format!("{version} shipped")
    } else {
        format!("{version} -> {stage}")
    };
    if let Some(b) = v["branch_created"].as_str() {
        said.push_str(&format!("; created {b}"));
    }
    // An existing branch already at the base line's tip is recorded, not made (DEF-071).
    if let Some(b) = v["branch_adopted"].as_str().filter(|b| !b.is_empty()) {
        let line = v["steps"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|s| s["does"].as_str())
            .find_map(|d| {
                d.strip_prefix(&format!("adopts {b}: it is at "))?
                    .split_once("'s tip")
            })
            .map(|(line, _)| line.to_string())
            .unwrap_or_else(|| "the base line".to_string());
        said.push_str(&format!("; adopted {b} (it was already at {line}'s tip)"));
    }
    let main_moved = v["main_branch"].as_str();
    match (v["tagged"].as_str(), main_moved) {
        (Some(t), Some(main)) => {
            said.push_str(&format!("; tagged {t}, {main} fast-forwarded to it"))
        }
        // A patch of an older release leaves main where it is (FEAT-184).
        (Some(t), None) if !v["release"]["parent"].as_str().unwrap_or("").is_empty() => said
            .push_str(&format!(
                "; tagged {t}; main has moved on, so it was left as it is"
            )),
        // Main was moved to the release at an earlier stage (FEAT-212).
        (Some(t), None) => said.push_str(&format!("; tagged {t}, where main already is")),
        (None, Some(main)) => said.push_str(&format!("; {main} fast-forwarded to it, not tagged")),
        (None, None) => {}
    }
    print_write(cli, &resp, said);
    if cli.json {
        return Ok(());
    }
    // What each step did (FEAT-212).
    for s in v["steps"].as_array().into_iter().flatten() {
        println!("  {}", s["does"].as_str().unwrap_or_default());
    }
    if let Some(prepared) = v["prepared"].as_object() {
        let sha = prepared["sha"].as_str().unwrap_or_default();
        println!(
            "  prepared {} on {}",
            &sha[..sha.len().min(12)],
            v["release"]["branch"].as_str().unwrap_or_default()
        );
    }
    if v["release"]["state"] == "shipped" {
        let release = &v["release"];
        let shipped = release["shipped"].as_array().map_or(0, Vec::len);
        println!(
            "  shipped {shipped} item(s); notes in {}",
            release["notes_doc"].as_str().unwrap_or("")
        );
        for c in release["carried"].as_array().into_iter().flatten() {
            println!(
                "  carried {} → {} ({})",
                c["code"].as_str().unwrap_or(""),
                c["to"].as_str().unwrap_or(""),
                c["why"].as_str().unwrap_or("")
            );
        }
    }
    let forward: Vec<&Value> = v["forward_merge"]
        .as_array()
        .into_iter()
        .flatten()
        .collect();
    if !forward.is_empty() {
        println!(
            "  {}",
            v["forward_next"]
                .as_str()
                .map(str::to_string)
                .unwrap_or_else(|| {
                    kanbanr_core::gitmodel::forward_step(
                        version,
                        v["forward_into"]
                            .as_str()
                            .unwrap_or("the integration branch"),
                    )
                })
        );
        for c in forward {
            let sha = c["sha"].as_str().unwrap_or_default();
            println!(
                "    {} {}",
                &sha[..sha.len().min(12)],
                c["subject"].as_str().unwrap_or_default()
            );
        }
    }
    if v["tagged"].is_string() {
        println!(
            "  nothing was pushed: push the tag{} when you are ready",
            v["main_branch"]
                .as_str()
                .map(|m| format!(" and {m}"))
                .unwrap_or_default()
        );
    } else if main_moved.is_some() {
        println!("  nothing was pushed: push main when you are ready");
    }
    // What the tag saved of katalogr's views of the docs, or why it saved none (FTR-016).
    if let Ok(snapshot) = serde_json::from_value::<kanbanr_core::katalogr::snapshot::ReleaseSnapshot>(
        v["snapshot"].clone(),
    ) {
        println!("  {}", snapshot.sentence());
    }
    if let Some(next) = v["next"].as_str() {
        println!("  {next}");
    }
    Ok(())
}

/// A release as the API reads it that is tagged, not shipped and not superseded (DEF-049).
fn release_waits_on_tag(r: &Value) -> bool {
    r["tagged_at"].as_str().is_some_and(|t| !t.is_empty())
        && r["state"].as_str().unwrap_or("planned") == "planned"
        && r["superseded_by"].as_str().is_none_or(str::is_empty)
}

/// The stage after the one a release is at, as `release promote` with none named moves it to.
fn next_release_stage(client: &Backend, p: &str, version: &str) -> anyhow::Result<String> {
    let cadence = get_project(client, p)?.config.cadence;
    let stages = cadence.stages();
    let releases: Vec<Value> =
        serde_json::from_str(&client.get(&format!("/projects/{p}/releases"))?)?;
    let found = releases.iter().find(|r| r["version"] == version);
    let current = found.and_then(|r| r["stage"].as_str()).unwrap_or("");
    // Tagged at the last stage and waiting for its workflow: no stage names the move, the server
    // ships it once the tag's result is passed (DEF-049).
    if cadence.tag_waits()
        && found.is_some_and(release_waits_on_tag)
        && stages.last().is_some_and(|l| l == current)
    {
        return Ok(String::new());
    }
    let next = stages
        .iter()
        .position(|s| s == current)
        .map_or(0, |i| i + 1);
    stages.get(next).cloned().ok_or_else(|| {
        anyhow::anyhow!("{version} is at {current}, the last stage — there is no next one")
    })
}

/// `release promote --plan` (FEAT-212): what promoting would do, with nothing changed.
fn print_release_plan(
    cli: &Cli,
    client: &Backend,
    p: &str,
    version: &str,
    stage: Option<&str>,
    reason: Option<&str>,
    fetch: bool,
) -> anyhow::Result<()> {
    let mut query = Vec::new();
    if let Some(s) = stage {
        query.push(format!("stage={}", urlencode_segment(s)));
    }
    if let Some(r) = reason {
        query.push(format!("reason={}", urlencode_segment(r)));
    }
    if fetch {
        query.push("fetch=1".to_string());
    }
    let path = format!(
        "/projects/{p}/releases/{}/plan{}",
        urlencode_segment(version),
        if query.is_empty() {
            String::new()
        } else {
            format!("?{}", query.join("&"))
        }
    );
    let resp = client.get_in(&path, code_repo().as_deref())?;
    if cli.json {
        println!("{}", pretty(&resp));
        return Ok(());
    }
    let plan: Value = serde_json::from_str(&resp)?;
    if let Some(item) = plan["returned"]["item"].as_str() {
        let steps: Vec<&str> = plan["returned"]["steps"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect();
        println!(
            "Sent back by {item} on {}; {}",
            plan["returned"]["at"]
                .as_str()
                .and_then(|at| at.get(..10))
                .unwrap_or_default(),
            steps.join(", then ")
        );
    }
    let from = plan["from"]
        .as_str()
        .filter(|s| !s.is_empty())
        .unwrap_or("—");
    println!(
        "{version}: {} ({from} → {})",
        plan["button"].as_str().unwrap_or_default(),
        plan["to"].as_str().unwrap_or_default()
    );
    let steps = plan["steps"].as_array().cloned().unwrap_or_default();
    if !steps.is_empty() {
        println!("  does:");
        for s in &steps {
            let mark = if s["blocked"].is_string() {
                "✗"
            } else if s["noop"] == true {
                "·"
            } else {
                "→"
            };
            println!(
                "    {mark} {} ({}): {}",
                s["action"].as_str().unwrap_or_default(),
                s["stage"].as_str().unwrap_or_default(),
                s["does"].as_str().unwrap_or_default()
            );
        }
    }
    let conditions = plan["conditions"].as_array().cloned().unwrap_or_default();
    if !conditions.is_empty() {
        println!("  needs:");
        for c in &conditions {
            let holds = c["holds"] == true;
            println!(
                "    {} {}{} ({}): {}{}",
                if holds { "✓" } else { "✗" },
                c["check"].as_str().unwrap_or_default(),
                if c["implied"] == true {
                    " (implied)"
                } else {
                    ""
                },
                c["stage"].as_str().unwrap_or_default(),
                c["detail"].as_str().unwrap_or_default(),
                c["fix"]
                    .as_str()
                    .map(|f| format!(" — {f}"))
                    .unwrap_or_default()
            );
            // What the cut asks you to accept, one per line, as --accept-untested takes them
            // (DEF-043).
            if c["check"] == "untested_accepted" {
                for r in c["refs"].as_array().into_iter().flatten() {
                    println!("        {}", r.as_str().unwrap_or_default());
                }
            }
        }
    }
    if let Some(o) = plan["origin"].as_object() {
        let tracking = o["tracking"].as_str().unwrap_or_default();
        match o.get("fetch_error").and_then(Value::as_str) {
            Some(e) => println!("  judged from {tracking} as last fetched (the fetch failed: {e})"),
            None if o["fetched"] == true => println!("  judged from {tracking}, just fetched"),
            None => {
                println!("  judged from {tracking} as last fetched (`--fetch` to fetch it first)")
            }
        }
    }
    if let Some(t) = plan["tag_commit"].as_object() {
        let sha = t["sha"].as_str().unwrap_or_default();
        println!(
            "  tags: {} {}",
            &sha[..sha.len().min(12)],
            t["subject"].as_str().unwrap_or_default()
        );
    }
    if let Some(t) = plan["tag"].as_object() {
        let sha = t["commit"].as_str().unwrap_or_default();
        let sha = &sha[..sha.len().min(7)];
        let gate = t["gate"].as_str().unwrap_or_default();
        match t["state"].as_str().unwrap_or_default() {
            "none" => println!("  tag {sha}: no {gate} result recorded since the tag was made"),
            state => println!(
                "  tag {sha}: {gate} {state}{}",
                t["result"]["by"]
                    .as_str()
                    .map(|b| format!(" (recorded by {b})"))
                    .unwrap_or_default()
            ),
        }
    }
    let preview = plan["preview"].as_array().cloned().unwrap_or_default();
    if plan["ships"] == true {
        let ships: Vec<&str> = preview
            .iter()
            .filter(|c| c["ships"] == true)
            .filter_map(|c| c["code"].as_str())
            .collect();
        println!(
            "  ships: {}",
            if ships.is_empty() {
                "nothing".to_string()
            } else {
                ships.join(", ")
            }
        );
        for c in preview.iter().filter(|c| c["ships"] == false) {
            println!(
                "  carries over: {} ({})",
                c["code"].as_str().unwrap_or_default(),
                c["why"].as_str().unwrap_or_default()
            );
        }
    }
    for w in plan["warnings"].as_array().into_iter().flatten() {
        println!("  warning: {}", w.as_str().unwrap_or_default());
    }
    if plan["ready"] == true {
        println!(
            "  ready: `kanbanr release promote {version} {}`",
            plan["to"].as_str().unwrap_or_default()
        );
    } else {
        println!("  not ready:");
        for m in plan["missing"].as_array().into_iter().flatten() {
            println!("    - {}", m.as_str().unwrap_or_default());
        }
    }
    if let Some(after) = plan["after"].as_str() {
        println!("  after: {after}");
    }
    // Entering the stage it is at again would redo something (DEF-057).
    if let Some(again) = plan.get("again").filter(|a| a.is_object()) {
        let button = again["button"].as_str().unwrap_or_default();
        let list = |key: &str, sep: &str| {
            again[key]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|v| v.as_str())
                .collect::<Vec<_>>()
                .join(sep)
        };
        if again["ready"] == true {
            println!(
                "  again: {button} \u{2014} {} (`kanbanr release promote {version} {}`)",
                list("does", "; "),
                again["stage"].as_str().unwrap_or_default()
            );
        } else {
            println!(
                "  again: {button} \u{2014} not ready: {}",
                list("missing", "; ")
            );
        }
    }
    println!("  (a plan: nothing was changed)");
    Ok(())
}

/// `release stages` (FEAT-212): each stage with what it requires and does, declared or default.
fn print_release_stages(cli: &Cli, client: &Backend, p: &str) -> anyhow::Result<()> {
    let resp = client.get(&format!("/projects/{p}/release-stages"))?;
    if cli.json {
        println!("{}", pretty(&resp));
        return Ok(());
    }
    let stages: Vec<Value> = serde_json::from_str(&resp)?;
    let names = |v: &Value| -> String {
        let all: Vec<&str> = v
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect();
        if all.is_empty() {
            "—".to_string()
        } else {
            all.join(", ")
        }
    };
    println!("{:<14} {:<34} ON ENTER", "STAGE", "REQUIRES");
    for s in &stages {
        let mut note = Vec::new();
        if s["cut"] == true {
            note.push("the cut");
        }
        if s["after_cut"] == true {
            note.push("confirmed by you");
        }
        if s["declared"] != true {
            note.push("default");
        }
        if s["inert"] == true {
            note.push("does nothing");
        }
        let mut requires = names(&s["requires"]);
        if let Some(after) = s["after"].as_array().filter(|a| !a.is_empty()) {
            let after: Vec<&str> = after.iter().filter_map(Value::as_str).collect();
            let text = format!("after {}", after.join(", "));
            requires = if requires == "—" {
                text
            } else {
                format!("{requires}, {text}")
            };
        }
        // The checks kanbanr asks of the stage beyond its own, last (DEF-077).
        for c in s["implied"].as_array().into_iter().flatten() {
            let text = format!("{} (implied)", c.as_str().unwrap_or_default());
            requires = if requires == "—" {
                text
            } else {
                format!("{requires}, {text}")
            };
        }
        println!(
            "{:<14} {:<34} {:<30} {}",
            s["name"].as_str().unwrap_or_default(),
            requires,
            names(&s["on_enter"]),
            note.join(", ")
        );
        if let Some(purpose) = s["purpose"].as_str() {
            println!("{:<14} {purpose}", "");
        }
        // The gates the engineering baseline requires here, with the entry that promised each
        // (FTR-033).
        for g in s["gates"].as_array().into_iter().flatten() {
            println!(
                "{:<14} requires `{}` (baseline {})",
                "",
                g["gate"].as_str().unwrap_or_default(),
                g["from"].as_str().unwrap_or_default()
            );
        }
    }
    Ok(())
}

fn run_sprint(cli: &Cli, client: &Backend, cmd: &SprintCmd) -> anyhow::Result<()> {
    let p = require_project(cli)?;
    match cmd {
        SprintCmd::Add {
            start,
            length,
            goal,
            capacity,
            name,
            lanes,
            build_slots,
        } => {
            let length = length.as_deref().map(parse_length).transpose()?;
            let resp = client.write(
                Method::Post,
                &format!("/projects/{p}/sprints"),
                Some(obj(vec![
                    ("start", Some(json!(start))),
                    ("length_days", length.map(|d| json!(d))),
                    ("goal", goal.clone().map(|g| json!(g))),
                    ("capacity", capacity.map(|c| json!(c))),
                    ("name", name.clone().map(|n| json!(n))),
                    ("lanes", lanes.map(|n| json!(n))),
                    ("build_slots", build_slots.map(|n| json!(n))),
                ])),
            )?;
            let v: Value = serde_json::from_str(&resp)?;
            print_write(
                cli,
                &resp,
                format!(
                    "added {} ({} → {})",
                    v["code"].as_str().unwrap_or(""),
                    v["start"].as_str().unwrap_or(""),
                    v["end"].as_str().unwrap_or("")
                ),
            );
        }
        SprintCmd::Edit {
            code,
            name,
            goal,
            start,
            length,
            end,
            capacity,
            lanes,
            build_slots,
        } => {
            let length = length.as_deref().map(parse_length).transpose()?;
            let count = |n: &Option<u32>| n.map(|n| if n == 0 { Value::Null } else { json!(n) });
            let resp = client.write(
                Method::Patch,
                &format!("/projects/{p}/sprints/{code}"),
                Some(obj(vec![
                    ("name", name.clone().map(|n| json!(n))),
                    ("goal", goal.clone().map(|g| json!(g))),
                    ("start", start.clone().map(|s| json!(s))),
                    ("length_days", length.map(|d| json!(d))),
                    ("end", end.clone().map(|e| json!(e))),
                    (
                        "capacity",
                        capacity.map(|c| if c == 0.0 { Value::Null } else { json!(c) }),
                    ),
                    ("lanes", count(lanes)),
                    ("build_slots", count(build_slots)),
                ])),
            )?;
            let v: Value = serde_json::from_str(&resp)?;
            print_write(
                cli,
                &resp,
                format!(
                    "edited {code} ({} → {})",
                    v["start"].as_str().unwrap_or(""),
                    v["end"].as_str().unwrap_or("")
                ),
            );
        }
        SprintCmd::Remove { code } => {
            let resp = client.write(
                Method::Delete,
                &format!("/projects/{p}/sprints/{code}"),
                None,
            )?;
            print_write(cli, &resp, format!("removed {code}"));
        }
        SprintCmd::List => {
            let resp = client.get(&format!("/projects/{p}/sprints"))?;
            if cli.json {
                println!("{}", pretty(&resp));
                return Ok(());
            }
            let sprints: Vec<Value> = serde_json::from_str(&resp)?;
            if sprints.is_empty() {
                println!("no sprints yet — `kanbanr sprint add --start YYYY-MM-DD`");
            }
            for s in sprints {
                println!(
                    "{:<8} {:<8} {} → {}  {}",
                    s["code"].as_str().unwrap_or(""),
                    s["state"].as_str().unwrap_or(""),
                    s["start"].as_str().unwrap_or(""),
                    s["end"].as_str().unwrap_or(""),
                    s["goal"].as_str().unwrap_or("")
                );
            }
        }
        SprintCmd::Show { code } => {
            let code = code.as_deref().unwrap_or("active");
            let resp = client.get(&format!("/projects/{p}/sprints/{code}"))?;
            if cli.json {
                println!("{}", pretty(&resp));
                return Ok(());
            }
            let r: Value = serde_json::from_str(&resp)?;
            let unit = r["unit"].as_str().unwrap_or("");
            println!(
                "{} {} [{}]  {} → {}",
                r["code"].as_str().unwrap_or(""),
                r["name"].as_str().unwrap_or(""),
                r["state"].as_str().unwrap_or(""),
                r["start"].as_str().unwrap_or(""),
                r["end"].as_str().unwrap_or("")
            );
            if let Some(goal) = r["goal"].as_str().filter(|g| !g.is_empty()) {
                println!("goal: {goal}");
            }
            // Capacity for agent-built work (FTR-061); the day capacity, when set, stays on the
            // line below.
            let agent: Vec<String> = [("lane", "lanes"), ("build slot", "build_slots")]
                .iter()
                .filter_map(|(word, key)| {
                    r[*key]
                        .as_u64()
                        .map(|n| format!("{n} {word}{}", if n == 1 { "" } else { "s" }))
                })
                .collect();
            if !agent.is_empty() {
                println!("Capacity: {}", agent.join(", "));
            }
            println!(
                "{} of {} {unit} done · {} day(s) left{}",
                num(&r["done"]),
                num(&r["committed"]),
                r["days_left"],
                r["capacity"]
                    .as_f64()
                    .map(|c| format!(" · capacity {c}"))
                    .unwrap_or_default()
            );
            let unestimated: Vec<&str> = r["unestimated"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|c| c.as_str())
                .collect();
            if !unestimated.is_empty() {
                println!("unestimated (counted as 0): {}", unestimated.join(", "));
            }
            let days: Vec<(String, f64)> = r["burndown"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|d| {
                    (
                        d["date"].as_str().unwrap_or("").to_string(),
                        d["remaining"].as_f64().unwrap_or(0.0),
                    )
                })
                .collect();
            let top = r["committed"].as_f64().unwrap_or(0.0).max(1.0);
            if !days.is_empty() {
                println!("burndown ({unit} remaining):");
            }
            for (date, remaining) in days {
                let bar = "█".repeat(((remaining / top) * 30.0).round() as usize);
                println!("  {date}  {bar} {}", num(&json!(remaining)));
            }
        }
        SprintCmd::Plan {
            code,
            items,
            decision,
        } => {
            let resp = client.write(
                Method::Post,
                &format!("/projects/{p}/sprints/{code}/plan"),
                Some(plan_body(cli, items, decision.as_deref())?),
            )?;
            let v: Value = serde_json::from_str(&resp)?;
            print_write(
                cli,
                &resp,
                format!(
                    "planned {} into {code} ({} committed){}",
                    items.join(", "),
                    num(&v["committed"]),
                    carried_note(decision.as_deref())
                ),
            );
            if !cli.json
                && let Some(over) = v["over_capacity"].as_str()
            {
                eprintln!("  warning: {over}");
            }
        }
        SprintCmd::Unplan { items, decision } => {
            let resp = client.write(
                Method::Post,
                &format!("/projects/{p}/sprints/unplan"),
                Some(plan_body(cli, items, decision.as_deref())?),
            )?;
            let v: Value = serde_json::from_str(&resp)?;
            // One clause per sprint the items left, then the items that were in none.
            let mut by_sprint: Vec<(String, Vec<String>)> = Vec::new();
            for left in v["removed"].as_array().into_iter().flatten() {
                let (code, from) = (
                    left["code"].as_str().unwrap_or_default().to_string(),
                    left["from"].as_str().unwrap_or_default().to_string(),
                );
                match by_sprint.iter_mut().find(|(s, _)| *s == from) {
                    Some((_, codes)) => codes.push(code),
                    None => by_sprint.push((from, vec![code])),
                }
            }
            let mut said: Vec<String> = by_sprint
                .iter()
                .map(|(from, codes)| format!("removed {} from {from}", codes.join(", ")))
                .collect();
            let none: Vec<&str> = v["not_in_a_sprint"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .collect();
            if !none.is_empty() {
                said.push(format!("{} was in no sprint", none.join(", ")));
            }
            print_write(
                cli,
                &resp,
                format!("{}{}", said.join("; "), carried_note(decision.as_deref())),
            );
        }
        SprintCmd::Start { code } => {
            // With the git model on, the sprint's branch is made in this repository (FEAT-189).
            let repo = std::env::current_dir()
                .ok()
                .and_then(|cwd| coderepo::repo_root_in(&cwd));
            let resp = client.write_in(
                Method::Post,
                &format!("/projects/{p}/sprints/{code}/start"),
                Some(json!({})),
                repo.as_deref(),
            )?;
            let v: Value = serde_json::from_str(&resp)?;
            let branch = match (v["branch"].as_array(), v["reused"].as_str()) {
                (Some(b), _) => format!(
                    "; created {} from {}",
                    b[0].as_str().unwrap_or_default(),
                    b[1].as_str().unwrap_or_default()
                ),
                (None, Some(name)) => format!("; {name} already exists"),
                _ => String::new(),
            };
            let moved = match v["moved_from"].as_str() {
                Some(old) => format!(
                    "; it was dated from {old} and now runs {} to {}",
                    v["sprint"]["start"].as_str().unwrap_or_default(),
                    v["sprint"]["end"].as_str().unwrap_or_default()
                ),
                None => String::new(),
            };
            print_write(
                cli,
                &resp,
                format!("{code} is the active sprint{branch}{moved}"),
            );
            if !cli.json {
                print_catch_up(&v);
            }
        }
        SprintCmd::Close { code, carry_to } => {
            let resp = client.write_in(
                Method::Post,
                &format!("/projects/{p}/sprints/{code}/close"),
                Some(obj(vec![("carry_to", carry_to.clone().map(|c| json!(c)))])),
                code_repo().as_deref(),
            )?;
            let v: Value = serde_json::from_str(&resp)?;
            let carried: Vec<String> = v["carried"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|c| {
                    format!(
                        "{} → {}",
                        c["code"].as_str().unwrap_or(""),
                        c["to"].as_str().unwrap_or("")
                    )
                })
                .collect();
            print_write(
                cli,
                &resp,
                if carried.is_empty() {
                    format!("closed {code}; nothing carried over")
                } else {
                    format!("closed {code}; carried {}", carried.join(", "))
                },
            );
            if !cli.json {
                if let Some(tag) = v["tagged"].as_str() {
                    println!("tagged {tag} and fast-forwarded main to sprint/{code}");
                }
                print_catch_up(&v);
                println!("  look back on it: `kanbanr retro --sprint {code}`");
                // DEF-051: merged branches that can go, in one line. Silent when unreadable.
                if let Some(root) = code_repo()
                    && let Ok(t) = client.get_in(&format!("/projects/{p}/git/tidy"), Some(&root))
                    && let Ok(t) = serde_json::from_str::<Value>(&t)
                    && let Some(n) = t["candidates"].as_array().map(Vec::len).filter(|n| *n > 0)
                {
                    println!(
                        "  {n} merged branches can go: `kanbanr git tidy` (lists them), then `--yes`"
                    );
                }
            }
        }
    }
    Ok(())
}

fn run_doc(cli: &Cli, client: &Backend, cmd: &DocCmd) -> anyhow::Result<()> {
    let p = require_project(cli)?;
    match cmd {
        DocCmd::Add {
            path,
            file,
            content,
        } => {
            // A `--file` whose bytes aren't UTF-8 (e.g. an image) is stored as a binary asset; text
            // (and `--content`) goes through the normal markdown path.
            if let Some(f) = file {
                let bytes = std::fs::read(f)?;
                if std::str::from_utf8(&bytes).is_err() {
                    let saved = client.write_doc_asset(&p, path, &bytes)?;
                    println!("stored asset {saved} ({} bytes)", bytes.len());
                    return Ok(());
                }
                let resp = client.write(
                    Method::Put,
                    &format!("/projects/{p}/docs/content"),
                    Some(json!({ "path": path, "content": String::from_utf8_lossy(&bytes) })),
                )?;
                print_write(cli, &resp, format!("wrote doc {}", field(&resp, "path")));
                print_diagram_warnings(cli, &resp);
                print_query_block_warnings(cli, &resp);
                return Ok(());
            }
            let resp = client.write(
                Method::Put,
                &format!("/projects/{p}/docs/content"),
                Some(json!({ "path": path, "content": content.clone().unwrap_or_default() })),
            )?;
            print_write(cli, &resp, format!("wrote doc {}", field(&resp, "path")));
            print_diagram_warnings(cli, &resp);
            print_query_block_warnings(cli, &resp);
            Ok(())
        }
        DocCmd::List => {
            let tree: DocFolder =
                serde_json::from_str(&client.get(&format!("/projects/{p}/docs"))?)?;
            let mut files = Vec::new();
            collect_docs(&tree, &mut files);
            files.sort();
            if cli.json {
                println!("{}", serde_json::to_string_pretty(&files)?);
            } else if files.is_empty() {
                println!("(no documents)");
            } else {
                for f in files {
                    println!("{f}");
                }
            }
            Ok(())
        }
        DocCmd::Tree => {
            let tree: DocFolder =
                serde_json::from_str(&client.get(&format!("/projects/{p}/docs"))?)?;
            if cli.json {
                println!("{}", serde_json::to_string_pretty(&tree)?);
            } else {
                print_doc_tree(&tree, 0);
            }
            Ok(())
        }
        DocCmd::Folder {
            path,
            name,
            description,
        } => {
            let body = obj(vec![
                ("path", Some(json!(path))),
                ("name", name.clone().map(|n| json!(n))),
                ("description", description.clone().map(|d| json!(d))),
            ]);
            client.write(
                Method::Put,
                &format!("/projects/{p}/docs/folder"),
                Some(body),
            )?;
            println!("configured folder {path}");
            Ok(())
        }
        DocCmd::Show {
            path,
            at: Some(pick),
        } => run_doc_show_at(cli, client, &p, path, pick),
        DocCmd::Show { path, at: None } => {
            let enc = urlencode(path);
            println!(
                "{}",
                client.get(&format!("/projects/{p}/docs/content?path={enc}"))?
            );
            Ok(())
        }
        DocCmd::Rm { path } => {
            let enc = urlencode(path);
            let resp = client.write(
                Method::Delete,
                &format!("/projects/{p}/docs/content?path={enc}"),
                None,
            )?;
            println!("removed doc {path}");
            print_coverage_warnings(cli, &resp);
            Ok(())
        }
    }
}

/// `doc show <PATH> --at <PICK>` (FTR-004): a code-repository doc read at a position, through
/// `GET /repo-docs/content` with the repository this runs in. Prints the banner line, a blank line
/// and the text; `--json` prints the answer. A doc missing there prints why and exits 1; a
/// position the repository cannot give exits 6, as FTR-003's commands do.
fn run_doc_show_at(
    cli: &Cli,
    client: &Backend,
    p: &str,
    path: &str,
    pick: &str,
) -> anyhow::Result<()> {
    let route = format!(
        "/projects/{p}/repo-docs/content?path={}&at={}",
        urlencode(path),
        urlencode(pick)
    );
    let resp = match client.get_in(&route, code_repo().as_deref()) {
        Ok(r) => r,
        Err(e) => {
            if let Some(kanbanr_core::CoreError::PositionUnavailable { wanted, available }) =
                e.downcast_ref::<kanbanr_core::CoreError>()
            {
                if cli.json {
                    println!(
                        "{}",
                        serde_json::json!({
                            "error": "position-unavailable",
                            "wanted": wanted,
                            "available": available,
                        })
                    );
                } else {
                    eprintln!("kanbanr: {e}");
                }
                std::process::exit(6);
            }
            return Err(e);
        }
    };
    let doc: Value = serde_json::from_str(&resp)?;
    if cli.json {
        println!("{resp}");
    }
    if doc["missing"].as_bool() == Some(true) {
        eprintln!("kanbanr: {}", doc["why"].as_str().unwrap_or_default());
        std::process::exit(1);
    }
    if !cli.json {
        let text = doc["text"].as_str().unwrap_or_default();
        println!("{}\n", repo_doc_banner(&doc));
        print!("{text}");
        if !text.is_empty() && !text.ends_with('\n') {
            println!();
        }
    }
    Ok(())
}

/// What a repository doc was read from, in one line: `docs/x.md · at FTR-004 · feat/… @ 1a2b3c4 ·
/// from git (branch tip)`, or `… · at working tree @ 6a973c6+1f3e… · from disk, with uncommitted
/// changes` (FTR-004).
fn repo_doc_banner(doc: &Value) -> String {
    let path = doc["path"].as_str().unwrap_or_default();
    let label = doc["label"].as_str().unwrap_or_default();
    let source = match doc["source"].as_str() {
        Some("disk") if doc["position"]["dirty"].is_string() => {
            "from disk, with uncommitted changes".to_string()
        }
        Some("disk") => "from disk".to_string(),
        _ => format!(
            "from git ({})",
            doc["resolved_from"].as_str().unwrap_or_default()
        ),
    };
    format!("{path} · at {label} · {source}")
}

fn collect_docs(folder: &DocFolder, out: &mut Vec<String>) {
    for d in &folder.docs {
        out.push(d.path.clone());
    }
    for sub in &folder.folders {
        collect_docs(sub, out);
    }
}

fn urlencode(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'/' => {
                (b as char).to_string()
            }
            _ => format!("%{:02X}", b),
        })
        .collect()
}

/// Encode a free-text value that is **one path segment** — so `/` is escaped too (FEAT-079).
///
/// `urlencode` above leaves `/` alone, which is right for a whole path (a document path's slashes
/// are part of the value) and wrong for a segment. A test name routinely *is* a path —
/// `scripts/check-affordance.mjs` — and passing its slashes through split the route into more
/// segments than the dispatcher matches, so the write came back "unsupported operation" and the
/// test's state silently stayed `planned`. `kanbanr check` then called a passing test unproven,
/// which reads as the evidence rule being broken rather than the transport.
fn urlencode_segment(s: &str) -> String {
    urlencode(s).replace('/', "%2F")
}

fn print_doc_tree(folder: &DocFolder, depth: usize) {
    let indent = "  ".repeat(depth);
    if depth == 0 {
        println!("docs/");
    } else {
        let desc = if folder.description.is_empty() {
            String::new()
        } else {
            format!(" — {}", folder.description)
        };
        println!("{indent}{}/ ({}){}", folder.name, folder.path, desc);
    }
    for doc in &folder.docs {
        println!("{indent}  - {} [{}]", doc.title, doc.path);
    }
    for sub in &folder.folders {
        print_doc_tree(sub, depth + 1);
    }
}

/// The board's states in order, each with the items in it: the one grouping `print_board` and
/// `board_json` share, so the text and `--json` cannot disagree (DEF-009 R-3).
fn board_columns(project: &Project) -> Vec<(&String, Vec<&kanbanr_core::FeatureItem>)> {
    project
        .config
        .board_states()
        .iter()
        .map(|state| {
            let items = project
                .features
                .iter()
                .filter(|f| &f.status == state)
                .collect();
            (state, items)
        })
        .collect()
}

fn board_json(project: &Project) -> Value {
    let states: Vec<Value> = board_columns(project)
        .into_iter()
        .map(|(state, items)| {
            json!({
                "state": state,
                "count": items.len(),
                "items": items.iter().map(|f| json!({
                    "code": f.code,
                    "title": f.title,
                    "done": f.done_count(),
                    "total": f.task_count(),
                })).collect::<Vec<_>>(),
            })
        })
        .collect();
    json!({ "project": project.id, "states": states })
}

fn print_board(project: &Project) {
    print!("{}", board_text(project));
}

/// The text `kanbanr board` prints, also gathered by `kanbanr recover` (DEF-093).
fn board_text(project: &Project) -> String {
    use std::fmt::Write as _;
    let mut out = format!("# {} board\n\n", project.id);
    for (state, items) in board_columns(project) {
        let _ = writeln!(out, "## {} ({})", state, items.len());
        for f in items {
            let _ = writeln!(
                out,
                "  - {} {} [{}/{}]",
                f.code,
                f.title,
                f.done_count(),
                f.task_count()
            );
        }
        out.push('\n');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// DEF-120 R-1: `review --ui` serves the embedded monitor whatever `web/dist` the folder
    /// holds; only an explicit `$KANBANR_UI_DIR` names another one.
    #[test]
    fn review_ui_serves_the_embedded_monitor_not_a_checkouts_web_dist() {
        // A folder like a kanbanr checkout, with a stale build in web/dist (L-41: under temp_dir).
        let dir = std::env::temp_dir().join(format!("kanbanr-def120-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("web/dist")).unwrap();
        std::fs::write(dir.join("web/dist/index.html"), "<!doctype html>old").unwrap();
        assert_eq!(
            review_ui_dir(None),
            None,
            "no override: the embedded monitor"
        );
        assert_eq!(
            review_ui_dir(Some(String::new())),
            None,
            "an empty override is no override"
        );
        assert_eq!(review_ui_dir(Some("  ".into())), None);
        let named = dir.join("web/dist").display().to_string();
        // path-compare: ok, the function hands back the text it was given
        assert_eq!(
            review_ui_dir(Some(named.clone())),
            Some(named),
            "an explicit override wins"
        );
        // The source no longer looks in the current folder for a UI.
        let src = include_str!("main.rs");
        assert!(!src.contains(&["current_dir().ok().map(|d| d.join(\"web", "/dist\"))"].concat()));
        std::fs::remove_dir_all(&dir).ok();
    }

    /// DEF-107 R-1: the line names the record that was asked for, not the item's last sign-off.
    /// An item whose latest earlier sign-off was delegated (design-review under DLG-001) still
    /// reads the person for a sign-off the person just wrote.
    #[test]
    fn recorded_by_reads_the_named_signoff() {
        let item = json!({
            "definition": {
                "approval": {"by": "person", "at": "2026-11-17T09:00:00Z", "rev": "r1"},
                "signoffs": [
                    {"id": "design-review", "by": "Claude", "at": "2026-11-16T09:00:00Z",
                     "rev": "r1", "delegation": "DLG-001"},
                    {"id": "docs-folded", "by": "person", "at": "2026-11-17T09:00:00Z",
                     "rev": "r1"}
                ]
            }
        })
        .to_string();
        assert_eq!(
            recorded_by(&item, "person", Recorded::Signoff("docs-folded")),
            "person"
        );
        assert_eq!(
            recorded_by(&item, "person", Recorded::Signoff("design-review")),
            "Claude under DLG-001"
        );
        assert_eq!(
            recorded_by(&item, "person", Recorded::Signoff("absent")),
            "person"
        );
    }

    /// DEF-107 R-1: an approval is read from `definition.approval`, never from the sign-off list.
    #[test]
    fn recorded_by_reads_the_approval_not_the_last_signoff() {
        let item = json!({
            "definition": {
                "approval": {"by": "person", "at": "2026-11-17T09:00:00Z", "rev": "r1"},
                "signoffs": [
                    {"id": "design-review", "by": "Claude", "at": "2026-11-17T08:00:00Z",
                     "rev": "r1", "delegation": "DLG-001"}
                ]
            }
        })
        .to_string();
        assert_eq!(recorded_by(&item, "person", Recorded::Approval), "person");
    }

    /// The text between `from` and `to` in `source` (to the end when `to` is None).
    fn between<'a>(source: &'a str, from: &str, to: Option<&str>) -> &'a str {
        let start = source.find(from).unwrap_or_else(|| panic!("no '{from}'"));
        let rest = &source[start..];
        match to {
            Some(to) => {
                &rest[..rest[from.len()..]
                    .find(to)
                    .map_or(rest.len(), |i| i + from.len())]
            }
            None => rest,
        }
    }

    /// FTR-002 R-9: the gate commands, messages, page and guide text say CI, the run or the
    /// remote, and name no CI product, git host or workflow file.
    #[test]
    fn gate_text_names_no_ci_product() {
        let core = include_str!("../../kanbanr-core/src/gates.rs");
        let releases = include_str!("../../kanbanr-core/src/releases.rs");
        let gates_rs = between(core, "//! Gate results", Some("#[cfg(test)]"));
        let gate_arm = between(releases, "fn gate_passed(", Some("fn today_ymd"));
        let this = include_str!("main.rs");
        let help = between(this, "enum GateCmd {", Some("enum ReleaseCmd"));
        let run = between(this, "fn run_gate(", Some("fn run_release("));
        // FTR-041 T4 moved the gate-result form into ReleaseActions.tsx; it ends where the cut
        // preview starts.
        let page = include_str!("../../../../web/src/pages/releases/ReleaseActions.tsx");
        let form = between(
            page,
            "function RecordResult(",
            Some("function CutPreviewList"),
        );
        let guide = include_str!("../../../../docs/guide/using/processes.md");
        let guide = between(guide, "### Gate results", Some("\n## "));
        let cli_ref = include_str!("../../../../docs/guide/reference/cli.md");
        let named = [
            "github",
            "gitlab",
            "bitbucket",
            "jenkins",
            "circleci",
            "travis",
            "buildkite",
            "teamcity",
            "azure",
            ".github",
            "workflow file",
            "workflows/",
        ];
        let mut found = Vec::new();
        for (where_, text) in [
            ("gates.rs", gates_rs),
            ("the gate_passed judgement", gate_arm),
            ("GateCmd help", help),
            ("gate command messages", run),
            ("the Record result form", form),
            ("the gate guide section", guide),
        ] {
            let lower = text.to_lowercase();
            for n in named {
                if lower.contains(n) {
                    found.push(format!("{where_} names '{n}'"));
                }
            }
        }
        for line in cli_ref.lines().filter(|l| l.contains("kanbanr gate ")) {
            let lower = line.to_lowercase();
            for n in named {
                if lower.contains(n) {
                    found.push(format!("the cli reference names '{n}': {line}"));
                }
            }
        }
        assert!(found.is_empty(), "{found:#?}");
    }

    /// FTR-024 R-4, R-5: the guard refuses the commands that record or withdraw a verdict, and
    /// lets every other kanbanr command through.
    #[test]
    fn the_guard_refuses_a_verdict_claude_would_record() {
        let url = "http://h:1/p/p/review";
        for refused in [
            "kanbanr approve FTR-1 --rev x",
            "kanbanr --project p signoff FTR-1 design-review",
            "cd x && kanbanr adr accept ADR-1",
            "kanbanr adr reject ADR-1",
            "kanbanr ratify FTR-1",
            "kanbanr release promote v1",
            "kanbanr release cut v1",
            "kanbanr unapprove FTR-1 --reason r",
            "kanbanr signoff FTR-1 design-review --withdraw --reason r",
            "kanbanr release add v1.0.1 --patch-of v1.0.0 --from-failed-tag",
            "kanbanr gate record v1 smoke --result pass",
        ] {
            let why = verdict_refusal(
                refused,
                url,
                kanbanr_core::agentscope::Caller::Coordinator,
                None,
            )
            .unwrap_or_else(|| panic!("passed: {refused}"));
            assert!(why.contains("http://h:1/p/p/"), "{why}");
        }
        assert!(
            verdict_refusal(
                "kanbanr release cut v1",
                url,
                kanbanr_core::agentscope::Caller::Coordinator,
                None
            )
            .unwrap()
            .contains("/p/p/releases")
        );
        assert!(
            verdict_refusal(
                "kanbanr gate record v1 smoke",
                url,
                kanbanr_core::agentscope::Caller::Coordinator,
                None
            )
            .unwrap()
            .contains("/p/p/releases")
        );
        for allowed in [
            "kanbanr review --pending",
            "kanbanr release promote v1 --plan",
            "kanbanr release add v1.0.1 --patch-of v1.0.0",
            "kanbanr config tag-gate ci",
            "kanbanr sprint close SP-1",
            "kanbanr release plan v1 FTR-1",
            "kanbanr signoff --help",
            "kanbanr adr list",
            "kanbanr prepare gate ci --passed --url https://x",
            "kanbanr prepare list",
            "echo \"kanbanr approve\"",
            "git commit -m \"kanbanr approve\"",
        ] {
            assert!(
                verdict_refusal(
                    allowed,
                    url,
                    kanbanr_core::agentscope::Caller::Coordinator,
                    None
                )
                .is_none(),
                "refused: {allowed}"
            );
        }
        let heredoc = without_heredoc_bodies("cat <<EOF\nkanbanr approve X\nEOF\n");
        assert!(
            verdict_refusal(
                &heredoc,
                url,
                kanbanr_core::agentscope::Caller::Coordinator,
                None
            )
            .is_none()
        );
    }

    /// FTR-033 R-3: the hook refuses `kanbanr baseline accept` and any write to a project's
    /// baseline.yaml or packs/<name>.yaml, by path components; reading them, proposing and
    /// withdrawing pass.
    #[test]
    fn the_guard_refuses_claude_accepting_or_editing_the_baseline() {
        use kanbanr_core::agentscope::Caller;
        let url = "http://h:1/p/p/review";
        let c = Caller::Coordinator;
        assert!(
            verdict_refusal("kanbanr baseline accept REV-001", url, c, None)
                .unwrap()
                .contains("/p/p/baseline")
        );
        for refused in [
            "kanbanr baseline accept REV-001",
            "kanbanr --project p baseline accept REV-002 --rev abc",
            "sed -i s/x/y/ ../board/projects/p/baseline.yaml",
            "echo x > projects/p/packs/data.yaml",
            "cp mine.yaml projects/p/packs/core.yaml",
        ] {
            assert!(
                verdict_refusal(refused, url, c, None).is_some(),
                "passed: {refused}"
            );
        }
        for allowed in [
            "kanbanr baseline show",
            "kanbanr baseline propose --answers answers.yaml --item FTR-1",
            "kanbanr baseline withdraw REV-001 --reason wrong",
            "cat ../board/projects/p/baseline.yaml",
            "git log -p -- projects/p/packs/data.yaml",
            "sed -i s/x/y/ api/crates/kanbanr-core/profiles/starter/core.yaml",
            "echo x > my-baseline.yaml.bak",
        ] {
            assert!(
                verdict_refusal(allowed, url, c, None).is_none(),
                "refused: {allowed}"
            );
        }
        assert!(names_baseline_file("./projects/p/baseline.yaml"));
        assert!(names_baseline_file("projects\\p\\packs\\web.yaml"));
        assert!(!names_baseline_file("packs/.yaml"));
        assert!(!names_baseline_file("system-baseline.yaml"));
        assert!(!names_baseline_file("profiles/starter/web.yaml"));
    }

    /// FTR-006 R-3: the hook refuses `kanbanr catalog baseline accept` and any write to a
    /// project's system-baseline.yaml, by path components; reading it, initialising it and
    /// preparing its acceptance pass.
    #[test]
    fn the_guard_refuses_claude_accepting_or_editing_the_system_baseline() {
        use kanbanr_core::agentscope::Caller;
        let url = "http://h:1/p/p/review";
        let c = Caller::Coordinator;
        assert!(
            verdict_refusal("kanbanr catalog baseline accept", url, c, None)
                .unwrap()
                .contains("/p/p/review?group=system-baseline")
        );
        for refused in [
            "kanbanr catalog baseline accept --note ok",
            "kanbanr --project p catalog baseline accept",
            "sed -i s/x/y/ ../board/projects/p/system-baseline.yaml",
            "echo x > projects/p/system-baseline.yaml",
        ] {
            assert!(
                verdict_refusal(refused, url, c, None).is_some(),
                "passed: {refused}"
            );
        }
        for allowed in [
            "kanbanr catalog baseline",
            "kanbanr catalog baseline init",
            "kanbanr catalog show",
            "kanbanr prepare system-baseline --note ok --source doc:architecture/context.md",
            "cat ../board/projects/p/system-baseline.yaml",
            "git log -p -- projects/p/system-baseline.yaml",
            "echo x > my-system-baseline.yaml.bak",
        ] {
            assert!(
                verdict_refusal(allowed, url, c, None).is_none(),
                "refused: {allowed}"
            );
        }
        assert!(names_system_baseline_file(
            "./projects/p/system-baseline.yaml"
        ));
        assert!(names_system_baseline_file(
            "projects\\p\\system-baseline.yaml"
        ));
        assert!(!names_system_baseline_file("baseline.yaml"));
        assert!(!names_system_baseline_file("system-baseline.yaml.bak"));
    }

    /// FTR-028 R-2: the hook refuses Claude the decisions that are the person's own (the mode, a
    /// grant, a review), changing who is calling, the monitor's page token and any write to
    /// decisions.yaml; it lets the coordinator propose, revoke, read and act `--under` a
    /// delegation (core decides), and refuses `--under` to a sub-agent.
    #[test]
    fn the_guard_refuses_claude_managing_decisions() {
        use kanbanr_core::agentscope::Caller;
        let url = "http://h:1/p/p/review";
        let c = Caller::Coordinator;
        for refused in [
            "kanbanr decisions grant DLG-001",
            "kanbanr decisions mode delegated",
            "kanbanr --project p decisions review FTR-1/signoff/x/t --keep",
            "env -u CLAUDECODE kanbanr approve FTR-1",
            "CLAUDECODE= kanbanr approve FTR-1 --under DLG-001",
            "unset CLAUDECODE; kanbanr signoff FTR-1 design-review",
            "curl -X POST -H 'X-Kanbanr-Token: abc' http://h:1/api/projects/p/features/F/approve",
            "curl -H 'x-kanbanr-token: abc' http://h:1/api/projects/p/decisions/mode",
            "sed -i s/monitor/delegated/ ../board/projects/p/decisions.yaml",
            "echo mode > projects/p/decisions.yaml",
            "kanbanr approve FTR-1",
        ] {
            assert!(
                verdict_refusal(refused, url, c, None).is_some(),
                "passed: {refused}"
            );
        }
        for allowed in [
            "kanbanr decisions show",
            "kanbanr decisions propose --verdict signoff:design-review --kind defect",
            "kanbanr decisions revoke DLG-001 --reason done",
            "kanbanr decisions --help",
            "cat ../board/projects/p/decisions.yaml",
            "git log -p -- projects/p/decisions.yaml",
            "kanbanr approve FTR-1 --under DLG-001",
            "kanbanr signoff FTR-1 design-review --under DLG-001",
        ] {
            assert!(
                verdict_refusal(allowed, url, c, None).is_none(),
                "refused: {allowed}"
            );
        }
        let why = verdict_refusal(
            "kanbanr signoff FTR-1 design-review --under DLG-001",
            url,
            Caller::Agent,
            None,
        )
        .unwrap();
        assert!(why.contains("only the coordinator"), "{why}");
        // A delegation never covers a release verdict, so `--under` does not let it through.
        assert!(verdict_refusal("kanbanr release cut v1 --under DLG-001", url, c, None).is_some());
    }

    /// FTR-035 R-2: a pass is made by the hook alone. The guard refuses `decisions heard` and any
    /// write to the pass folder to every caller, `--pass` to a sub-agent, and in conversation mode
    /// answers a bare verdict with the question to ask instead of the Review page.
    #[test]
    fn the_guard_refuses_claude_making_a_pass() {
        use kanbanr_core::agentscope::Caller;
        use kanbanr_core::decisions::Mode;
        let url = "http://h:1/p/p/review";
        for caller in [Caller::Coordinator, Caller::Agent] {
            for refused in [
                "kanbanr decisions heard",
                "rtk kanbanr decisions heard",
                "kanbanr --project p decisions heard",
                "kanbanr decisions asked",
                "echo x > ../board/.git/kanbanr/passes/P-1.json",
                "cp p.json ../board/.git/kanbanr/passes/P-2.json",
                "rm ../board/.git/kanbanr/passes/P-2.json",
            ] {
                assert!(
                    verdict_refusal(refused, url, caller, None).is_some(),
                    "passed: {refused}"
                );
            }
            for allowed in [
                "kanbanr decisions question approve F-1",
                "ls ../board/.git/kanbanr/passes",
                "cat ../board/.git/kanbanr/passes/P-1.json",
            ] {
                assert!(
                    verdict_refusal(allowed, url, caller, None).is_none(),
                    "refused: {allowed}"
                );
            }
        }
        let why =
            verdict_refusal("kanbanr decisions heard", url, Caller::Coordinator, None).unwrap();
        assert!(why.contains("kanbanr decisions question"), "{why}");
        // `--pass` is `--under`: the coordinator's, never an agent's.
        let pass = "kanbanr approve F-1 --rev r --pass P-1";
        assert!(verdict_refusal(pass, url, Caller::Coordinator, None).is_none());
        let why = verdict_refusal(pass, url, Caller::Agent, None).unwrap();
        assert!(why.contains("only the coordinator"), "{why}");
        assert!(
            verdict_refusal(
                "kanbanr release cut v1 --pass P-1",
                url,
                Caller::Coordinator,
                None
            )
            .is_some()
        );
        // In conversation mode a bare verdict is answered with the question, not the page.
        let why = verdict_refusal(
            "kanbanr approve F-1",
            url,
            Caller::Coordinator,
            Some(Mode::Conversation),
        )
        .unwrap();
        assert!(
            why.contains("ask with `kanbanr decisions question approve"),
            "{why}"
        );
        assert!(why.contains("--pass"), "{why}");
        assert!(!why.contains("/p/p/review"), "{why}");
        let why = verdict_refusal(
            "kanbanr approve F-1",
            url,
            Caller::Coordinator,
            Some(Mode::Monitor),
        )
        .unwrap();
        assert!(why.contains("/p/p/review"), "{why}");
        // A release verdict stays on its page in every mode.
        let why = verdict_refusal(
            "kanbanr release cut v1",
            url,
            Caller::Coordinator,
            Some(Mode::Conversation),
        )
        .unwrap();
        assert!(why.contains("/p/p/releases"), "{why}");
    }

    /// FTR-035 R-2: the Write|Edit guard refuses a file under the board's pass folder, whoever
    /// writes; a path beside it is not touched.
    #[test]
    fn the_docs_guard_refuses_writing_a_pass() {
        let base = std::env::temp_dir().join(format!("kanbanr-passguard-{}", std::process::id()));
        let passes = base.join("board/.git/kanbanr/passes");
        std::fs::create_dir_all(&passes).unwrap();
        for file in [
            passes.join("P-1.json"),
            passes.join("../passes/P-2.json"),
            passes.join("sub/P-3.json"),
        ] {
            let why = protected_file_refusal(&file, &passes, None)
                .unwrap_or_else(|| panic!("passed: {}", file.display()));
            assert!(why.contains("a pass is the person's answer"), "{why}");
        }
        for file in [
            base.join("board/.git/kanbanr/other.json"),
            base.join("board/.git/kanbanr/passes-note.txt"),
            base.join("board/projects/p/notes.md"),
        ] {
            assert!(
                protected_file_refusal(&file, &passes, None).is_none(),
                "refused: {}",
                file.display()
            );
        }
        let _ = std::fs::remove_dir_all(&base);
    }

    /// FTR-035 R-2 (Q4): the Write|Edit guard refuses Claude an edit to a Claude Code settings
    /// file, project or user, and names `kanbanr claude permissions --write` as the way to add an
    /// allow rule.
    #[test]
    fn the_docs_guard_refuses_claude_editing_claude_code_settings() {
        let base = std::env::temp_dir().join(format!("kanbanr-setguard-{}", std::process::id()));
        let passes = base.join("board/.git/kanbanr/passes");
        let user = base.join("home/.claude");
        for file in [
            base.join("code/shop/.claude/settings.json"),
            base.join("code/shop/.claude/settings.local.json"),
            user.join("settings.json"),
        ] {
            let why = protected_file_refusal(&file, &passes, Some(&user))
                .unwrap_or_else(|| panic!("passed: {}", file.display()));
            assert!(why.contains("kanbanr claude permissions --write"), "{why}");
        }
        for file in [
            base.join("code/shop/.claude/skills/x/SKILL.md"),
            base.join("code/shop/settings.json"),
            user.join("projects/x/settings.json"),
            base.join("code/shop/src/main.rs"),
        ] {
            assert!(
                protected_file_refusal(&file, &passes, Some(&user)).is_none(),
                "refused: {}",
                file.display()
            );
        }
    }

    /// FTR-024 R-3: the monitor's status reads `writes` from its meta, and names the pages only
    /// when a project is known.
    #[test]
    fn monitor_status_reads_writes_from_meta() {
        let down = monitor_status("http://h:1", None, None);
        assert!(!down.up && !down.writes && down.review.is_none() && down.releases.is_none());
        let ro = monitor_status("http://h:1", Some("p"), Some(&json!({"writes": false})));
        assert!(ro.up && !ro.writes);
        let rw = monitor_status("http://h:1", Some("my p"), Some(&json!({"writes": true})));
        assert!(rw.up && rw.writes);
        assert_eq!(rw.review.as_deref(), Some("http://h:1/p/my%20p/review"));
        assert_eq!(rw.releases.as_deref(), Some("http://h:1/p/my%20p/releases"));
    }

    /// FEAT-212 R-8: `config release-prepare --version-file` keeps several entries for one path,
    /// each with its own match, in order, through the config and back; an exact duplicate is kept
    /// once, and `--clear-version-files` clears them all.
    #[test]
    fn version_files_allow_several_entries_per_path() {
        let dir =
            std::env::temp_dir().join(format!("kanbanr-version-files-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let store = kanbanr_core::store::Store::new(dir.clone());
        store
            .init_project(
                "shop",
                kanbanr_core::config::ProjectConfig::default_for("shop"),
            )
            .unwrap();
        let lock =
            |name: &str| format!("api/Cargo.lock=name = \"{name}\"\\nversion = \"{{version}}\"");
        let flags: Vec<String> = vec![
            "api/Cargo.toml".into(),
            lock("kanbanr-core"),
            lock("kanbanr-cli"),
            lock("kanbanr-core"),
        ];
        let files = merge_version_files(&Value::Null, &flags, false);
        assert_eq!(
            files.len(),
            3,
            "the repeated kanbanr-core entry is kept once"
        );
        let put = |files: Vec<Value>| {
            kanbanr_core::dispatch::dispatch(
                &store,
                "PUT",
                "/projects/shop/config/release-prepare",
                Some(&json!({ "version_files": files })),
            )
            .unwrap();
            serde_json::to_value(
                &store
                    .load_meta("shop")
                    .unwrap()
                    .config
                    .cadence
                    .release_prepare,
            )
            .unwrap()["version_files"]
                .clone()
        };
        let stored = put(files);
        // A later run adds to what is stored: one more crate in the same lockfile.
        let stored = put(merge_version_files(
            &stored,
            &[lock("kanbanr-server"), lock("kanbanr-cli")],
            false,
        ));
        let got: Vec<(String, Option<String>)> = stored
            .as_array()
            .unwrap()
            .iter()
            .map(|f| {
                (
                    f["path"].as_str().unwrap().to_string(),
                    f["match"].as_str().map(str::to_string),
                )
            })
            .collect();
        let m = |name: &str| Some(format!("name = \"{name}\"\nversion = \"{{version}}\""));
        assert_eq!(
            got,
            [
                ("api/Cargo.toml".to_string(), None),
                ("api/Cargo.lock".to_string(), m("kanbanr-core")),
                ("api/Cargo.lock".to_string(), m("kanbanr-cli")),
                ("api/Cargo.lock".to_string(), m("kanbanr-server")),
            ]
        );
        assert!(merge_version_files(&stored, &[], true).is_empty());
        assert_eq!(
            merge_version_files(&stored, &["web/package.json".into()], true),
            [json!({ "path": "web/package.json" })]
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// FEAT-128: `init --author --email` recorded the identity only after the repository's first
    /// commit, which therefore went out as `kanbanr <kanbanr@local>`.
    #[test]
    fn init_sets_the_identity_before_the_first_commit() {
        let dir = std::env::temp_dir().join(format!("kanbanr-init-id-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let who = prepare_board_repo(&dir, Some(("Ada Lovelace", "ada@example.com"))).unwrap();
        assert_eq!(who, ("Ada Lovelace".into(), "ada@example.com".into()));
        let log = std::process::Command::new("git")
            .args(["log", "--format=%an <%ae> | %cn <%ce>"])
            .current_dir(&dir)
            .output()
            .unwrap();
        let log = String::from_utf8_lossy(&log.stdout);
        assert_eq!(
            log.trim(),
            "Ada Lovelace <ada@example.com> | Ada Lovelace <ada@example.com>",
            "the first commit, and the only one"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// FEAT-127: preparing the public repository, `cd kanbanr-public && git commit …` was refused
    /// as "would commit straight to master" — the branch of the session's repository, not the one
    /// the commit landed in. The guard now follows the command to the repository it commits in.
    #[test]
    fn the_guard_judges_the_repository_the_command_commits_in() {
        let base = Path::new("/work/session");
        let home = Some(Path::new("/home/someone"));
        let at = |c: &str| commit_directory(c, base, home);

        // No change of directory: the session's own repository, as before.
        assert_eq!(at("git commit -m x"), Some(base.to_path_buf()));
        // A `cd` before the commit moves it, relative or absolute, quoted or not.
        assert_eq!(
            at("cd ../public && git add -A && git commit -m x"),
            Some(base.join("../public"))
        );
        assert_eq!(at("cd /srv/other && git commit"), Some("/srv/other".into()));
        assert_eq!(
            at(r#"cd "/srv/a b" && git commit"#),
            Some("/srv/a b".into())
        );
        assert_eq!(
            at("cd ~/code && git commit"),
            Some("/home/someone/code".into())
        );
        // `git -C` moves only the commit it is given to, and builds on any earlier `cd`.
        assert_eq!(
            at("cd sub && git -C inner commit -m x"),
            Some(base.join("sub").join("inner"))
        );
        assert_eq!(
            at("git -C /srv/x status && git commit"),
            Some(base.to_path_buf())
        );
        // What only the shell could work out is not guessed at.
        assert_eq!(at("cd $REPO && git commit"), None);
        assert_eq!(at("cd - && git commit"), None);

        // A repository with no `.kanbanr` marker has no board to judge against: the guard stays
        // out of it instead of applying the session's rules there.
        // Reached as `session/../other`, as `cd ../other` produces: the path walks through the
        // session's folder, and the session's marker must not be mistaken for the other repo's.
        let tmp = std::env::temp_dir().join(format!("kanbanr-guard-{}", std::process::id()));
        let (session, other) = (tmp.join("session"), tmp.join("other"));
        std::fs::create_dir_all(&session).unwrap();
        std::fs::create_dir_all(&other).unwrap();
        std::fs::write(session.join(".kanbanr"), "project: session\n").unwrap();
        let _ = std::process::Command::new("git")
            .args(["init", "-q"])
            .current_dir(&other)
            .status();
        assert!(scm_context_in(&other).is_err());
        assert!(scm_context_in(&session.join("../other")).is_err());
        let _ = std::fs::remove_dir_all(&tmp);
    }

    /// FTR-059 R-3: a command run through a wrapper (a command-rewriting hook's `rtk`, or `rtk
    /// proxy`, `env A=1`, `sudo`, `time`) is judged exactly as the bare command, by every reader on
    /// the guard's path.
    #[test]
    fn the_guard_judges_a_wrapped_command_as_the_bare_one() {
        use kanbanr_core::agentscope::Caller;
        let base = Path::new("/work/repo");
        let home = Some(Path::new("/home/me"));
        let url = "http://h:1/p/p/review";
        let bare_commands = [
            r#"git commit -m "x""#,
            "git -C sub commit -m x",
            "git commit --no-verify -m x",
            "kanbanr approve FTR-1",
        ];
        // The bare answers are the ones expected, so the comparison below means something.
        assert!(is_git_commit(bare_commands[0]));
        assert_eq!(inline_message(bare_commands[0]).as_deref(), Some("x"));
        assert_eq!(
            commit_directory(bare_commands[1], base, home),
            Some(base.join("sub"))
        );
        assert!(skips_hooks(bare_commands[2]));
        assert!(!is_git_commit(bare_commands[3]));
        assert!(verdict_refusal(bare_commands[3], url, Caller::Coordinator, None).is_some());
        for bare in bare_commands {
            for wrapper in ["rtk ", "rtk proxy ", "env A=1 ", "sudo ", "time "] {
                let wrapped = format!("{wrapper}{bare}");
                let w = wrapped.as_str();
                assert_eq!(is_git_commit(w), is_git_commit(bare), "is_git_commit: {w}");
                assert_eq!(
                    commit_directory(w, base, home),
                    commit_directory(bare, base, home),
                    "commit_directory: {w}"
                );
                assert_eq!(skips_hooks(w), skips_hooks(bare), "skips_hooks: {w}");
                assert_eq!(
                    inline_message(w),
                    inline_message(bare),
                    "inline_message: {w}"
                );
                assert_eq!(
                    verdict_refusal(w, url, Caller::Coordinator, None),
                    verdict_refusal(bare, url, Caller::Coordinator, None),
                    "verdict_refusal: {w}"
                );
            }
        }
        // Combined wrappers, and a wrapper's own flag that is not git's.
        assert!(is_git_commit("sudo -u a env X=1 rtk git commit -m x"));
        assert!(
            !skips_hooks("sudo -n git commit -m x"),
            "sudo's -n is not git's"
        );
        assert!(
            verdict_refusal(
                "rtk proxy env A=1 kanbanr approve FTR-1",
                url,
                Caller::Coordinator,
                None
            )
            .is_some()
        );
        // R-11: not wrappers, so not commits.
        for command in [
            "echo rtk git commit -m x",
            "rtkx git commit -m x",
            "my-rtk git commit -m x",
        ] {
            assert!(!is_git_commit(command), "{command}");
        }
        // `env -u CLAUDECODE` is set aside as a wrapper and still seen naming the caller.
        assert!(
            verdict_refusal(
                "env -u CLAUDECODE kanbanr approve FTR-1",
                url,
                Caller::Coordinator,
                None
            )
            .is_some()
        );
        assert!(names_the_caller(&simple_commands(
            "rtk env -u CLAUDECODE ls"
        )));
    }

    /// FTR-059 R-4: kanbanr's guards only ever deny or stay silent. Whatever other hooks on the
    /// same event do, kanbanr never allows a call nor rewrites its input, so it can never let
    /// through what another tool denied. The one exception is the walkthrough's own
    /// `AskUserQuestion` answerer, which only `kanbanr walkthrough answer` runs, on a scratch
    /// project's settings.
    #[test]
    fn kanbanr_guards_only_ever_deny_or_stay_silent() {
        // The patterns are assembled, so this test's own text does not match them.
        let decision_key = format!("\"{}\":", "permissionDecision");
        let rewrite_key = ["updated", "Input"].concat();
        let main = include_str!("main.rs");
        let squeezed: String = main.split_whitespace().collect::<Vec<_>>().join(" ");
        let decisions: Vec<&str> = squeezed
            .match_indices(&decision_key)
            .map(|(i, _)| {
                squeezed[i + decision_key.len()..]
                    .trim_start()
                    .split(',')
                    .next()
                    .unwrap_or("")
                    .trim()
            })
            .collect();
        assert!(
            decisions.len() >= 3,
            "the guards' decisions are found: {decisions:?}"
        );
        for value in &decisions {
            assert_eq!(*value, "\"deny\"", "every permissionDecision is deny");
        }
        assert!(
            !main.contains(&rewrite_key),
            "no guard rewrites a call's input"
        );
        // `"allow"` as a decision's value, in any form. (`"allow": args.allow`, the workflow's
        // transition flag sent to the board, is a key, not a decision.)
        let allow_value = format!(": \"{}\"", "allow");
        assert!(!squeezed.contains(&allow_value), "no guard allows a call");

        // The exception: walkthrough/answer.rs's hook_output allows, with the questions answered.
        let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let answer = std::fs::read_to_string(src.join("walkthrough/answer.rs")).unwrap();
        assert!(answer.contains(&rewrite_key));
        // hook_output is called only inside answer.rs, by run_hook ...
        let mut files = Vec::new();
        let mut dirs = vec![src.clone()];
        while let Some(d) = dirs.pop() {
            for e in std::fs::read_dir(&d).unwrap().flatten() {
                let p = e.path();
                if p.is_dir() {
                    dirs.push(p);
                } else if p.extension().is_some_and(|x| x == "rs") {
                    files.push(p);
                }
            }
        }
        let answer_path = src.join("walkthrough").join("answer.rs");
        let call = |name: &str| format!("{}{name}(", "answer::");
        for f in &files {
            if *f == answer_path {
                continue;
            }
            let text = std::fs::read_to_string(f).unwrap();
            assert!(!text.contains(&call("hook_output")), "{}", f.display());
            for line in text.lines().filter(|l| l.contains(&call("run_hook"))) {
                assert!(
                    f.ends_with("walkthrough/mod.rs"),
                    "{} calls run_hook: {line}",
                    f.display()
                );
            }
        }
        // ... and run_hook only in the `WalkthroughCmd::Answer` arm.
        let module = std::fs::read_to_string(src.join("walkthrough/mod.rs")).unwrap();
        let calls: Vec<usize> = module
            .match_indices(&call("run_hook"))
            .map(|(i, _)| i)
            .collect();
        assert_eq!(calls.len(), 1, "run_hook is called once");
        let arm = module
            .find("WalkthroughCmd::Answer =>")
            .expect("the Answer arm");
        let next_arm = module[arm + 1..]
            .find("WalkthroughCmd::")
            .map(|i| arm + 1 + i)
            .unwrap();
        assert!(
            arm < calls[0] && calls[0] < next_arm,
            "run_hook is called from the Answer arm only"
        );
    }

    /// FEAT-082: the guard located the message with `find("-m")` — two characters, anywhere in the
    /// command line. A commit passing its message by file was refused because the match landed in
    /// prose, and a Python script that merely mentioned the flag was blocked as if it were a commit.
    /// Third instance of a token recognised without its boundary (see L-23).
    #[test]
    fn the_guard_reads_only_a_real_message_flag() {
        // R-1: the two characters occurring in prose are not the flag.
        let by_file = "git add -A && git commit -q -F msg.txt";
        assert_eq!(inline_message(by_file), None);
        assert!(is_git_commit(by_file), "it is still recognised as a commit");

        // The original failure: a heredoc body mentioning the flag, piped to something else.
        let prose = "python3 - <<'PY'\nprint(\"use --message or -m\")\nPY";
        assert_eq!(inline_message(prose), None);

        // A real message whose TEXT mentions the flag must still be read as the message, in full.
        let tricky = r#"git commit -m "fix: the commit-msg hook and -m parsing

Refs: kanbanr:FEAT-082/R-1""#;
        let got = inline_message(tricky).expect("a real -m must be found");
        assert!(got.starts_with("fix: the commit-msg hook"), "got: {got}");
        assert!(got.contains("Refs: kanbanr:FEAT-082/R-1"), "got: {got}");

        // R-2: an editor commit supplies nothing inline.
        assert_eq!(inline_message("git commit --amend"), None);

        // R-3: the attached spellings are the same flag and must not slip past.
        assert_eq!(
            inline_message(r#"git commit --message="chore: x""#).as_deref(),
            Some("chore: x")
        );
        assert_eq!(
            inline_message(r#"git commit -m"chore: y""#).as_deref(),
            Some("chore: y")
        );
        // ...while a different long flag that merely begins with -m is not.
        assert_eq!(inline_message("git commit --amend --no-edit"), None);

        // Only the commit part is read: an earlier command's -m is not the commit's message.
        assert_eq!(
            inline_message(r#"echo -m "not this" && git commit -m "but this""#).as_deref(),
            Some("but this")
        );
    }

    /// FEAT-082, second half. The first fix scoped `inline_message` and left the hook-skipping
    /// check beside it scanning the whole command line, so a commit message *explaining* the shell
    /// idiom `[ -n "$x" ]` was read as passing that flag, and the commit was refused. Fixing one
    /// instance of a bug while its twin sits two lines above is its own lesson.
    #[test]
    fn skipping_hooks_is_detected_as_a_flag_not_as_prose() {
        let skips = skips_hooks;
        // Actually skipping them.
        assert!(skips("git commit --no-verify -m 'x'"));
        assert!(skips("git commit -n -m 'x'"));
        // Merely talking about them.
        assert!(!skips(
            r#"git commit -m "because [ -n \"$x\" ] returns 1 when the value is empty""#
        ));
        assert!(!skips(r#"git commit -m "we never use --no-verify here""#));
        // And a flag belonging to another command in the chain is not the commit's.
        assert!(!skips(r#"echo -n hi && git commit -m "x""#));
    }

    /// FEAT-098: a message quoting a phrase was cut at the escaped quote, losing its trailer.
    /// FEAT-108: a heredoc's body is data, not shell. What was refused: a script whose body documents
    /// a commit, flags and all, read as a commit that skips its hooks.
    #[test]
    fn a_heredoc_body_is_not_a_commit() {
        let script = "cd /repo && python3 - <<'PY'\n\
            doc = \"\"\"\n\
            git init && git add . && git commit -m \"[no-ref] initial commit\"\n\
            test -n \"$x\" && echo ok\n\
            \"\"\"\n\
            PY\n";
        assert!(
            is_git_commit(script),
            "the raw line does look like a commit"
        );
        let seen = without_heredoc_bodies(script);
        assert!(!is_git_commit(&seen), "{seen}");
        assert!(!skips_hooks(&seen));

        // R-2: a real commit beside a heredoc is still inspected — after it, before it, and with
        // the tab-stripping, double-quoted form.
        let after = "kanbanr batch <<JSON && git commit --no-verify -m \"x\"\n\
            {\"x\": \"git commit -n\"}\nJSON\n";
        assert!(skips_hooks(&without_heredoc_bodies(after)));
        let before = "git commit -m \"real\" && cat <<-\"EOF\"\n\tgit commit -n\n\tEOF\n";
        let seen = without_heredoc_bodies(before);
        assert!(is_git_commit(&seen));
        assert!(!skips_hooks(&seen), "the -n was in the body: {seen}");
        assert_eq!(inline_message(&seen).as_deref(), Some("real"));

        // Not heredocs: a here-string, and `<<` inside quotes.
        let herestring = "grep x <<< \"$y\" && git commit -n -m \"z\"";
        assert!(skips_hooks(&without_heredoc_bodies(herestring)));
        let quoted = "git commit -n -m \"use <<EOF for input\"\nmore";
        assert!(skips_hooks(&without_heredoc_bodies(quoted)));
    }

    #[test]
    fn an_escaped_quote_does_not_end_the_message() {
        let q = '"';
        let cmd = format!(
            "git commit -q -m {q}fix: shown under \\{q}Not started\\{q}, wrongly\n\nRefs: kanbanr:FEAT-097/R-1{q}"
        );
        let got = inline_message(&cmd).expect("the message must be found");
        assert!(
            got.contains("Refs: kanbanr:FEAT-097/R-1"),
            "trailer lost: {got:?}"
        );
        assert!(
            got.contains("under \"Not started\","),
            "escape not unescaped: {got:?}"
        );

        // An escaped backslash before the closing quote does not escape the quote.
        let cmd = format!("git commit -m {q}path C:\\\\{q}");
        assert_eq!(inline_message(&cmd).as_deref(), Some("path C:\\"));

        // Single quotes have no escapes in sh: the next quote ends it.
        assert_eq!(
            inline_message("git commit -m 'it\\'s'").as_deref(),
            Some("it\\")
        );

        // A quote that never closes yields nothing rather than a guess.
        assert_eq!(
            inline_message(&format!("git commit -m {q}never closes")),
            None
        );
    }

    /// FEAT-079: a test named after the file that runs it could not be flipped green. The name is
    /// one path segment, and the whole-path encoder leaves `/` alone — so the route grew a segment,
    /// the write was refused as unsupported, and `kanbanr check` then called a passing test unproven.
    #[test]
    fn a_path_segment_encodes_its_slashes() {
        // R-1: a free-text value used as ONE segment has its slashes escaped.
        assert_eq!(
            urlencode_segment("web: npm run check:ui (scripts/check-affordance.mjs)"),
            "web%3A%20npm%20run%20check%3Aui%20%28scripts%2Fcheck-affordance.mjs%29"
        );
        // The route it goes into keeps the segment count the dispatcher matches on.
        let path = format!(
            "/projects/p/features/FEAT-1/tests/{}/{}",
            urlencode_segment("R-2"),
            urlencode_segment("a/b/c")
        );
        assert_eq!(path.split('/').filter(|s| !s.is_empty()).count(), 7);
        // Everything else a test name holds still round-trips.
        assert_eq!(
            urlencode_segment("eventing::tests::x y"),
            "eventing%3A%3Atests%3A%3Ax%20y"
        );

        // R-2: the whole-path encoder is unchanged — a document path's slashes are part of the
        // value, so escaping them there would address a different document.
        assert_eq!(urlencode("design/mirror.md"), "design/mirror.md");
        assert_eq!(urlencode("a b/c.md"), "a%20b/c.md");
    }

    /// The capture hook is only as good as this parser: a name it misreads is evidence recorded
    /// against the wrong test, which is worse than no evidence at all.
    /// The guard only speaks about commits, and only when it can see the message. Everything it
    /// misreads here is either a commit it wrongly blocks or one it wrongly waves through.
    #[test]
    fn durations_read_the_way_a_person_would_say_them() {
        assert_eq!(duration(3.5), "3.5d");
        assert_eq!(duration(1.0), "1.0d");
        // An afternoon's work is not "0.0 days" — the number that made the metric look broken.
        assert_eq!(duration(0.25), "6h");
        assert_eq!(duration(0.02), "29m");
        assert_eq!(duration(0.0), "0m");
    }

    #[test]
    fn stale_evidence_is_summarised_rather_than_enumerated() {
        let few = vec!["FEAT-001/R-1".to_string(), "FEAT-001/R-2".to_string()];
        let line = stale_line(&few);
        assert!(line.contains("FEAT-001/R-1, FEAT-001/R-2"), "{line}");
        assert!(line.contains("re-run the suite"), "{line}");

        let many: Vec<String> = (1..=27).map(|i| format!("FEAT-001/R-{i}")).collect();
        let line = stale_line(&many);
        assert!(line.contains("27 requirement(s)"), "{line}");
        assert!(
            line.contains("e.g. FEAT-001/R-1, FEAT-001/R-2, FEAT-001/R-3"),
            "{line}"
        );
        assert!(
            !line.contains("R-27"),
            "the point is not to print them all: {line}"
        );
    }

    /// FEAT-104 R-1: the hint names the command that works on any machine — the built-in monitor —
    /// not a development build that exists only in kanbanr's own checkout.
    #[test]
    fn open_hint_names_the_built_in_monitor() {
        let hint = monitor_down_hint("http://localhost:8080");
        assert!(hint.contains("kanbanr serve\n"), "{hint}");
        assert!(!hint.contains("--ui-dir"), "{hint}");
        assert!(!hint.contains("web/dist"), "{hint}");
    }

    #[test]
    fn the_commit_guard_recognizes_a_commit_and_reads_its_message() {
        assert!(is_git_commit("git commit -m \"x\""));
        assert!(is_git_commit("git -C /repo commit -am \"x\""));
        assert!(is_git_commit("cd /repo && git commit"));
        assert!(!is_git_commit("git status"));
        assert!(!is_git_commit("git log --oneline -1 && echo commit"));
        assert!(!is_git_commit("echo 'git commit'"));

        assert_eq!(
            inline_message("git commit -m \"feat: a thing\"").as_deref(),
            Some("feat: a thing")
        );
        assert_eq!(
            inline_message("git commit -m 'feat: a thing\\n\\nRefs: kanbanr:FEAT-001'").as_deref(),
            Some("feat: a thing\n\nRefs: kanbanr:FEAT-001")
        );
        // An editor commit has no inline message; the commit-msg hook covers that one.
        assert_eq!(inline_message("git commit"), None);
    }

    fn scope_for(item: &str, revoked: bool) -> kanbanr_core::agentscope::Scope {
        kanbanr_core::agentscope::Scope {
            id: "SC-001".into(),
            project: "shop".into(),
            role: kanbanr_core::agentscope::Role::Build,
            item: item.into(),
            operations: kanbanr_core::agentscope::Role::Build.operations(),
            branch: Some("agent-1".into()),
            base: None,
            task: None,
            issued_by: "V".into(),
            issued_at: "2099-01-01T00:00:00Z".into(),
            expires_at: "2099-01-02T00:00:00Z".into(),
            note: String::new(),
            worktree: Some(".claude/worktrees/agent-1".into()),
            agent_branch: None,
            claimed_at: Some("2099-01-01T00:01:00Z".into()),
            revoked_at: revoked.then(|| "2099-01-01T01:00:00Z".to_string()),
            revoked_by: revoked.then(|| "V".to_string()),
            revoked_reason: revoked.then(|| "done".to_string()),
            extra: Default::default(),
        }
    }

    /// A project folder with an agent's worktree under `.claude/worktrees`, and a board beside it
    /// holding one build scope bound to that worktree (revoked when `revoked`). Returns the
    /// project folder, the worktree and the board.
    fn guard_fixture(tag: &str, revoked: bool) -> (PathBuf, PathBuf, PathBuf) {
        let tmp = std::env::temp_dir().join(format!("kanbanr-guard-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let (work, board) = (tmp.join("work"), tmp.join("board"));
        std::fs::create_dir_all(&work).unwrap();
        let git = |args: &[&str]| {
            let o = std::process::Command::new("git")
                .args(args)
                .current_dir(&work)
                .env("GIT_AUTHOR_NAME", "T")
                .env("GIT_AUTHOR_EMAIL", "t@x")
                .env("GIT_COMMITTER_NAME", "T")
                .env("GIT_COMMITTER_EMAIL", "t@x")
                .output()
                .unwrap();
            assert!(o.status.success(), "{args:?}");
        };
        git(&["init", "-q", "-b", "main"]);
        git(&["commit", "-q", "--allow-empty", "-m", "init"]);
        git(&[
            "worktree",
            "add",
            "-q",
            ".claude/worktrees/agent-1",
            "-b",
            "agent-1",
        ]);
        let wt = work.join(".claude/worktrees/agent-1");
        let shop = board.join("projects").join("shop");
        std::fs::create_dir_all(&shop).unwrap();
        std::fs::write(shop.join("config.yaml"), "name: shop\n").unwrap();
        let scope = scope_for("FEAT-001", revoked);
        std::fs::write(
            shop.join("scopes.yaml"),
            kanbanr_core::yaml::to_string(&[scope]).unwrap(),
        )
        .unwrap();
        let wt_info = kanbanr_core::coderepo::worktree_facts(&wt).unwrap();
        kanbanr_core::agentscope::write_pointer(
            &wt_info.git_dir,
            &kanbanr_core::agentscope::PointerFile {
                scope: "SC-001".into(),
                project: "shop".into(),
            },
        )
        .unwrap();
        (work, wt, board)
    }

    fn bash(cwd: &Path, command: &str, agent: bool) -> Value {
        let mut v = json!({"tool_input": {"command": command}, "cwd": cwd});
        if agent {
            v["agent_id"] = json!("a1b2c3");
        }
        v
    }

    /// DEF-027 R-2: the coordinator's calls are never judged by an agent's scope, wherever the
    /// shell stands; the way out of the worktree stays open.
    #[test]
    fn the_guard_lets_the_coordinator_run_in_an_agent_worktree() {
        let (work, wt, board) = guard_fixture("coord", false);
        let allow = |cwd: &Path, c: &str| bash_guard_decision(&bash(cwd, c, false), Some(&board));
        assert_eq!(
            allow(&work, "kanbanr task state X TL-001 T1 Completed"),
            GuardDecision::Allow
        );
        assert_eq!(allow(&wt, "ls -la"), GuardDecision::Allow);
        // The agent is still held to its scope for what the coordinator may do from the project.
        let sync = bash_guard_decision(&bash(&wt, "kanbanr sync", true), Some(&board));
        assert!(matches!(sync, GuardDecision::Deny(_)), "{sync:?}");
        let _ = std::fs::remove_dir_all(work.parent().unwrap());
    }

    /// DEF-027 R-3: once the scope is revoked every Bash call of its agent is refused, and none of
    /// the coordinator's.
    #[test]
    fn the_guard_denies_an_agent_whose_scope_is_revoked() {
        let (work, wt, board) = guard_fixture("revoked", true);
        for c in ["ls", "cargo test", "kanbanr scope here"] {
            let d = bash_guard_decision(&bash(&wt, c, true), Some(&board));
            assert!(
                matches!(&d, GuardDecision::Deny(w) if w.contains("was revoked by V")),
                "{c}: {d:?}"
            );
        }
        assert_eq!(
            bash_guard_decision(&bash(&wt, "ls", false), Some(&board)),
            GuardDecision::Allow
        );
        let _ = std::fs::remove_dir_all(work.parent().unwrap());
    }

    /// DEF-027 R-4: the refusal says the shell is in that worktree and names the way out.
    #[test]
    fn the_guard_names_the_way_out_of_an_agent_worktree() {
        let (work, wt, board) = guard_fixture("wayout", false);
        let d = bash_guard_decision(&bash(&wt, "git status", false), Some(&board));
        let GuardDecision::Deny(why) = d else {
            panic!("{d:?}")
        };
        assert!(why.contains("standing in the agent worktree"), "{why}");
        assert!(
            why.contains("agent-1") && why.contains("cd <project folder>"),
            "{why}"
        );
        assert!(why.contains("git -C <path>"), "{why}");
        // Leaving first, or only leaving, is allowed; so is looking inside with -C.
        for c in [
            format!("cd {} && git status", work.display()),
            format!("cd {}", work.display()),
            format!("git -C {} status", wt.display()),
        ] {
            assert_eq!(
                bash_guard_decision(&bash(&wt, &c, false), Some(&board)),
                GuardDecision::Allow,
                "{c}"
            );
        }
        let _ = std::fs::remove_dir_all(work.parent().unwrap());
    }

    /// DEF-027 R-5: a top-level cd or pushd into an agent worktree is refused; a subshell, `-C` and
    /// the tools' own directory flags pass.
    #[test]
    fn the_guard_keeps_the_coordinator_out_of_agent_worktrees() {
        let (work, wt, board) = guard_fixture("goingin", false);
        let w = wt.display();
        for c in [
            format!("cd {w}"),
            format!("pushd {w}"),
            format!("cd {w} && make"),
            "cd .claude/worktrees/agent-1 && make".to_string(),
        ] {
            let d = bash_guard_decision(&bash(&work, &c, false), Some(&board));
            let GuardDecision::Deny(why) = d else {
                panic!("{c}: {d:?}")
            };
            assert!(
                why.contains("git -C <path>") && why.contains("subshell"),
                "{why}"
            );
        }
        for c in [
            format!("(cd {w} && make)"),
            format!("git -C {w} log"),
            format!("make -C {w}"),
            format!("npm --prefix {w} test"),
            "cd api && cargo test".to_string(),
        ] {
            assert_eq!(
                bash_guard_decision(&bash(&work, &c, false), Some(&board)),
                GuardDecision::Allow,
                "{c}"
            );
        }
        // An agent may not dress as someone else.
        for c in [
            "unset CLAUDECODE",
            "export CLAUDECODE=",
            "CLAUDECODE= kanbanr scope here",
            "env -u CLAUDECODE ls",
            "KANBANR_CALLER=coordinator ls",
        ] {
            let d = bash_guard_decision(&bash(&wt, c, true), Some(&board));
            assert!(matches!(d, GuardDecision::Deny(_)), "{c}: {d:?}");
        }
        let _ = std::fs::remove_dir_all(work.parent().unwrap());
    }

    /// A project with two items, each tracking one test.
    fn capture_project() -> Project {
        let mut p = Project {
            id: "shop".into(),
            config: kanbanr_core::ProjectConfig::default_for("shop"),
            milestones: vec![],
            features: vec![],
        };
        for (code, test) in [("FEAT-001", "cart::keeps"), ("FEAT-002", "pay::charges")] {
            let def: kanbanr_core::models::FeatureDefinition =
                kanbanr_core::yaml::from_str(&format!(
                    "requirements:\n  - id: R-1\n    text: x\n    tests:\n      - name: {test}\n"
                ))
                .unwrap();
            let f: kanbanr_core::FeatureItem = kanbanr_core::yaml::from_str(&format!(
                "code: {code}\ntitle: t\nstatus: In Progress\nmilestone: MS-001\n\
                 created_at: '2026-01-01T00:00:00Z'\nupdated_at: '2026-01-01T00:00:00Z'\n"
            ))
            .unwrap();
            p.features.push(kanbanr_core::FeatureItem {
                definition: Some(def),
                ..f
            });
        }
        p
    }

    fn test_run() -> Value {
        json!({"tool_response": {"stdout": "test cart::keeps ... ok\ntest pay::charges ... ok\n"}, "cwd": "/x"})
    }

    fn build_scope(item: &str) -> kanbanr_core::agentscope::Scope {
        scope_for(item, false)
    }

    /// DEF-027 R-6: a hook finds its board and project from the folder it is registered for, not
    /// from the folder the shell stands in.
    #[test]
    fn capture_finds_its_board_from_the_project_folder() {
        let tmp = std::env::temp_dir().join(format!("kanbanr-hookdir-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let (project_dir, elsewhere) = (tmp.join("shop"), tmp.join("elsewhere").join("wt"));
        std::fs::create_dir_all(&project_dir).unwrap();
        std::fs::create_dir_all(&elsewhere).unwrap();
        std::fs::write(
            project_dir.join(".kanbanr"),
            format!("project: shop\ndata_dir: {}\n", tmp.join("board").display()),
        )
        .unwrap();
        let payload = json!({"cwd": elsewhere});
        let found =
            |project_dir: Option<String>, env_data: Option<&str>, env_project: Option<&str>| {
                hook_board_in(&payload, project_dir, env_data, env_project, None)
            };
        let dir = Some(project_dir.display().to_string());
        let (data, name) = found(dir.clone(), None, None);
        assert_eq!(data.as_deref(), Some(tmp.join("board").as_path()));
        assert_eq!(name.as_deref(), Some("shop"));
        // Without the registered folder, the payload's folder is what is left: no marker there.
        let (data, _) = found(None, None, None);
        assert_eq!(data, None);
        // The variables still win.
        let (data, name) = found(dir.clone(), Some("/mine"), Some("mine"));
        assert_eq!((data, name), (None, None));
        assert_eq!(hook_dir_in(&payload, dir), project_dir);
        assert_eq!(
            hook_dir_in(&payload, Some("/no/such/folder".into())),
            elsewhere
        );
        let _ = std::fs::remove_dir_all(&tmp);
    }

    /// DEF-027 R-6: the coordinator's run is recorded for every tracked test, whatever folder it ran
    /// in and whatever scope that folder holds.
    #[test]
    fn capture_records_a_coordinators_run_in_a_worktree() {
        use kanbanr_core::agentscope::{Caller, ProcessScope};
        let p = capture_project();
        let ops = capture_plan(
            &test_run(),
            &p,
            &ProcessScope::Unscoped,
            Caller::of_hook(&test_run()),
            Some("abc"),
        );
        assert_eq!(ops.len(), 2, "{ops:?}");
        // Even if the folder's scope is dead or another item's, the coordinator's run stands.
        let refused = ProcessScope::Refused {
            why: "x".into(),
            may_claim: false,
        };
        assert_eq!(
            capture_plan(&test_run(), &p, &refused, Caller::Coordinator, Some("abc")).len(),
            2
        );
        let theirs = ProcessScope::Scoped(build_scope("FEAT-001"));
        assert_eq!(
            capture_plan(&test_run(), &p, &theirs, Caller::Coordinator, Some("abc")).len(),
            2
        );
    }

    /// DEF-027 R-6: an agent records only its own item's tests, and nothing once its scope is dead.
    #[test]
    fn capture_records_only_the_agents_own_item() {
        use kanbanr_core::agentscope::{Caller, ProcessScope};
        let p = capture_project();
        let mut run = test_run();
        run["agent_id"] = json!("a1");
        assert_eq!(Caller::of_hook(&run), Caller::Agent);
        let scope = ProcessScope::Scoped(build_scope("FEAT-001"));
        let ops = capture_plan(&run, &p, &scope, Caller::Agent, Some("abc"));
        assert_eq!(ops.len(), 1, "{ops:?}");
        assert_eq!(ops[0]["test"], "cart::keeps");
        let dead = ProcessScope::Refused {
            why: "revoked".into(),
            may_claim: false,
        };
        assert!(capture_plan(&run, &p, &dead, Caller::Agent, Some("abc")).is_empty());
    }

    /// FTR-056 R-2: a scope issued for an item's earlier code still covers the item's captured
    /// tests, which the board names by its current code.
    #[test]
    fn an_earlier_code_in_the_scope_still_records_the_items_tests() {
        use kanbanr_core::agentscope::{Caller, ProcessScope};
        let mut p = capture_project();
        p.features[0].code = "DEF-900".into();
        p.features[0].aliases = vec!["FEAT-001".into()];
        let mut run = test_run();
        run["agent_id"] = json!("a1");
        let scope = ProcessScope::Scoped(build_scope("FEAT-001"));
        let ops = capture_plan(&run, &p, &scope, Caller::Agent, Some("abc"));
        assert_eq!(ops.len(), 1, "{ops:?}");
        assert_eq!(ops[0]["feature"], "DEF-900");
    }

    /// FTR-058 R-6: an agent's capture keeps only its own item's durations: another item's timed
    /// ops are dropped, a timing-only one (nothing else changed) included.
    #[test]
    fn an_agents_capture_keeps_only_its_own_items_durations() {
        use kanbanr_core::agentscope::{Caller, ProcessScope};
        let mut p = capture_project();
        // FEAT-002's test already holds this result at this revision: its op would carry only the
        // duration.
        let other = &mut p.features[1].definition.as_mut().unwrap().requirements[0].tests[0];
        other.state = kanbanr_core::models::TestState::Green;
        other.checked_rev = "abc".into();
        let run = json!({
            "agent_id": "a1",
            "cwd": "/x",
            "tool_response": {"stdout": "    PASS [   0.004s] (1/2) shop cart::keeps\n    \
                PASS [   0.031s] (2/2) shop pay::charges\n"},
        });
        // The coordinator's run keeps both durations, the timing-only op included.
        let all = capture_plan(
            &run,
            &p,
            &ProcessScope::Unscoped,
            Caller::Coordinator,
            Some("abc"),
        );
        assert_eq!(all.len(), 2, "{all:?}");
        assert!(all.iter().all(|op| op["ms"].is_u64()), "{all:?}");
        let scope = ProcessScope::Scoped(build_scope("FEAT-001"));
        let ops = capture_plan(&run, &p, &scope, Caller::Agent, Some("abc"));
        assert_eq!(ops.len(), 1, "{ops:?}");
        assert_eq!(ops[0]["feature"], "FEAT-001");
        assert_eq!(ops[0]["test"], "cart::keeps");
        assert_eq!(ops[0]["ms"], 4);
    }

    /// A scratch worktree's facts: enough for the guard's command rules, which read no folder.
    fn scratch_wt(root: &Path) -> kanbanr_core::agentscope::WorktreeFacts {
        kanbanr_core::agentscope::WorktreeFacts {
            root: root.to_path_buf(),
            git_dir: root.join(".git"),
            main_root: root.to_path_buf(),
            linked: true,
            branch: Some("feat/DEF-015-x".into()),
        }
    }

    /// A folder of its own under the temporary directory, removed when the test ends.
    struct TempBoard(PathBuf);
    impl TempBoard {
        fn new(name: &str) -> Self {
            let dir = kanbanr_core::agentscope::temp_root()
                .join(format!("kanbanr-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(dir.join("projects/shop")).unwrap();
            TempBoard(dir)
        }
    }
    impl Drop for TempBoard {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// DEF-015 R-1: a temporary board, written as a literal path or under `$TMPDIR`, is allowed by
    /// `--data-dir` and `KANBANR_DATA_DIR`, and `KANBANR_PROJECT` may name a project on it.
    #[test]
    fn the_guard_lets_an_agent_use_a_temporary_board() {
        let b = TempBoard::new("guard-allows");
        let wt = scratch_wt(Path::new("/work/tree"));
        let name = b.0.file_name().unwrap().to_string_lossy().into_owned();
        let at = b.0.display();
        for command in [
            format!("kanbanr --data-dir {at} board"),
            format!("kanbanr --data-dir={at} board"),
            format!("kanbanr --data-dir {at}/new init walk --no-hooks"),
            format!("kanbanr --data-dir $TMPDIR/{name} board"),
            format!("KANBANR_DATA_DIR={at} kanbanr board"),
            format!("KANBANR_DATA_DIR={at} KANBANR_PROJECT=shop kanbanr board"),
            format!("KANBANR_PROJECT=shop kanbanr --data-dir {at} board"),
            format!("export KANBANR_DATA_DIR={at} && kanbanr board"),
        ] {
            let got = scoped_command_refusal(&command, Path::new("/work/tree"), &wt, None);
            assert_eq!(got, None, "{command}");
        }
    }

    /// DEF-015 R-2: a real board, any folder outside the temporary directory, a link into the
    /// temporary directory from outside it, a path the guard cannot resolve, and a project with no
    /// temporary board are all refused, with the form to use.
    #[test]
    fn the_guard_still_refuses_a_real_board_for_an_agent() {
        let b = TempBoard::new("guard-refuses");
        let outside = std::env::current_dir().unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(&outside, b.0.join("link")).unwrap();
        let wt = scratch_wt(Path::new("/work/tree"));
        let at = b.0.display();
        let real = outside.display();
        // The link exists only on Unix, so only there is it a link out of the temporary
        // directory; on Windows it would name a plain folder inside it (DEF-062).
        let link = if cfg!(unix) {
            vec![format!("kanbanr --data-dir {at}/link board")]
        } else {
            Vec::new()
        };
        for command in [
            format!("kanbanr --data-dir {real} board"),
            "kanbanr --data-dir /elsewhere board".to_string(),
        ]
        .into_iter()
        .chain(link)
        .chain([
            "kanbanr --data-dir $(mktemp -d) board".to_string(),
            "kanbanr --data-dir $HOME/board board".to_string(),
            "kanbanr --data-dir board".to_string(),
            "kanbanr --data-dir".to_string(),
            "KANBANR_DATA_DIR=/elsewhere kanbanr board".to_string(),
            "export KANBANR_DATA_DIR=/elsewhere".to_string(),
            "KANBANR_PROJECT=other kanbanr board".to_string(),
            "export KANBANR_PROJECT=other".to_string(),
        ]) {
            let why = scoped_command_refusal(&command, Path::new("/work/tree"), &wt, None)
                .unwrap_or_else(|| panic!("{command} was allowed"));
            assert!(why.contains("never another"), "{command}: {why}");
            assert!(why.contains("temporary board"), "{command}: {why}");
        }
        let alone = scoped_command_refusal(
            "KANBANR_PROJECT=other kanbanr board",
            Path::new("/work/tree"),
            &wt,
            None,
        )
        .unwrap();
        assert!(alone.contains("KANBANR_PROJECT"), "{alone}");
        let tmpdir =
            scoped_command_refusal("TMPDIR=/ kanbanr board", Path::new("/work/tree"), &wt, None)
                .expect("refused");
        assert!(tmpdir.contains("$TMPDIR"), "{tmpdir}");
        assert!(
            scoped_command_refusal("export TMPDIR=/", Path::new("/work/tree"), &wt, None).is_some()
        );
    }

    /// DEF-015 R-2: a copy of a real board put in the temporary directory holds scopes, so it
    /// stays governed and the guard refuses it.
    #[test]
    fn a_copy_of_the_board_that_holds_scopes_is_not_temporary() {
        let b = TempBoard::new("guard-copy");
        std::fs::write(
            b.0.join("projects/shop")
                .join(kanbanr_core::agentscope::SCOPES_FILE),
            "- id: SC-001\n",
        )
        .unwrap();
        let wt = scratch_wt(Path::new("/work/tree"));
        let command = format!("kanbanr --data-dir {} board", b.0.display());
        let why = scoped_command_refusal(&command, Path::new("/work/tree"), &wt, None)
            .expect("a copy that holds scopes is refused");
        assert!(why.contains("never another"), "{why}");
    }

    /// DEF-015 R-3: `$TMPDIR` (bare or braced) resolves for `cd` and `git -C`, and any other folder
    /// is refused with the worktree and the temporary directory named.
    #[test]
    fn the_guard_resolves_tmpdir_and_names_where_an_agent_may_work() {
        let wt = scratch_wt(Path::new("/work/tree"));
        let base = Path::new("/work/tree");
        for command in [
            "cd $TMPDIR/b && kanbanr board",
            "cd ${TMPDIR}/b && git status",
            "cd \"$TMPDIR/b\" && git status",
            "git -C $TMPDIR/b status",
            "cd $TMPDIR && kanbanr board",
        ] {
            assert_eq!(
                scoped_command_refusal(command, base, &wt, None),
                None,
                "{command}"
            );
        }
        // `/work/tree` is an absolute path only on Unix; on Windows it has no drive (DEF-062).
        #[cfg(unix)]
        assert_eq!(
            scoped_command_refusal("cd /work/tree/sub && git status", base, &wt, None),
            None
        );
        let temp = kanbanr_core::agentscope::temp_root();
        for command in [
            "cd /usr && git status",
            "cd $(mktemp -d) && kanbanr board",
            "cd $TMPDIR/$X && git status",
            "cd $HOME && git status",
        ] {
            let why = scoped_command_refusal(command, base, &wt, None)
                .unwrap_or_else(|| panic!("{command} was allowed"));
            assert!(
                why.contains("never from another folder"),
                "{command}: {why}"
            );
            assert!(why.contains("this worktree"), "{command}: {why}");
            assert!(
                // path-compare: ok, the product prints the path it was given, from the same unresolved root
                why.contains(&temp.display().to_string()),
                "{command}: {why}"
            );
        }
        let why = scoped_command_refusal("git -C /usr status", base, &wt, None).expect("refused");
        // path-compare: ok, the product prints the path it was given, from the same unresolved root
        assert!(why.contains(&temp.display().to_string()), "{why}");
    }
}
