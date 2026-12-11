//! Agent scopes (FEAT-214): what one sub-agent may do, recorded on the board and enforced by
//! kanbanr.
//!
//! A scope is issued by the coordinator for one item and one role, and bound to the agent's own
//! git worktree by the agent's first command (`kanbanr scope claim`). From then on every kanbanr
//! process, git hook and Claude Code guard started in that worktree resolves it, and anything
//! outside it is refused with the boundary it crossed named.
//!
//! The board is the authority: `projects/<id>/scopes.yaml` holds every scope, oldest first, never
//! trimmed. The worktree holds only a pointer, `<git-dir>/kanbanr-scope.yaml`, private to that
//! worktree: it cannot be committed, survives `git clean`, and goes when the worktree goes.
//! Resolution fails closed: an agent worktree with no valid scope bound to it is refused.
//!
//! A board inside the system temporary directory is never governed (D7): build agents run the
//! test suite in their worktrees, and its scratch boards live there.

use crate::coderepo::{self, Commit};
use crate::error::{CoreError, Result};
use crate::gitmodel;
use crate::models::FeatureItem;
use crate::scm::{RepoFacts, Verdict};
use crate::store::{Project, Store};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::{Path, PathBuf};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

/// Every scope of a project, in `projects/<id>/`.
pub const SCOPES_FILE: &str = "scopes.yaml";
/// The pointer in a worktree's own git directory.
pub const POINTER_FILE: &str = "kanbanr-scope.yaml";
/// The trailer on every board and code commit made under a scope.
pub const TRAILER: &str = "Agent-Scope";
/// Where Claude Code makes an agent's worktree, relative to the main worktree.
pub const AGENT_WORKTREES: &str = ".claude/worktrees";
/// The name Claude Code gives an agent's worktree under [`AGENT_WORKTREES`]. A worktree there with
/// another name is a person's or a coordinator's own.
pub const AGENT_WORKTREE_PREFIX: &str = "agent-";
/// How long a scope lasts unless the coordinator says otherwise (Q3).
pub const DEFAULT_HOURS: u32 = 8;
/// The longest a scope may last; it is renewable (Q3).
pub const MAX_HOURS: u32 = 72;

// ---- the model ------------------------------------------------------------------------------

/// What kind of agent a scope is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    /// Reads only: every board write and every commit is refused.
    Design,
    /// Records its own item's task and test states, and commits on its item's branch.
    Build,
}

impl Role {
    pub fn parse(s: &str) -> Option<Role> {
        match s.trim().to_ascii_lowercase().as_str() {
            "design" => Some(Role::Design),
            "build" => Some(Role::Build),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Role::Design => "design",
            Role::Build => "build",
        }
    }

    /// The operations the role is issued with.
    pub fn operations(self) -> Vec<Operation> {
        match self {
            Role::Design => Vec::new(),
            Role::Build => vec![
                Operation::TaskState,
                Operation::TestState,
                Operation::Commit,
            ],
        }
    }
}

/// An operation a scope may allow. The names are the batch op names, so a batch is checked by
/// the same vocabulary as a single write.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Operation {
    #[serde(rename = "task.state")]
    TaskState,
    #[serde(rename = "test.state")]
    TestState,
    #[serde(rename = "commit")]
    Commit,
}

impl Operation {
    pub fn as_str(self) -> &'static str {
        match self {
            Operation::TaskState => "task.state",
            Operation::TestState => "test.state",
            Operation::Commit => "commit",
        }
    }

    pub fn parse(s: &str) -> Option<Operation> {
        match s.trim() {
            "task.state" => Some(Operation::TaskState),
            "test.state" => Some(Operation::TestState),
            "commit" => Some(Operation::Commit),
            _ => None,
        }
    }
}

/// Where a scope is in its life. Derived, never stored.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ScopeState {
    /// Issued, not yet claimed by a worktree.
    Issued,
    /// Claimed and not expired.
    Active,
    /// Its expiry has passed.
    Expired,
    /// Revoked; wins over expired.
    Revoked,
}

impl ScopeState {
    pub fn as_str(self) -> &'static str {
        match self {
            ScopeState::Issued => "issued",
            ScopeState::Active => "active",
            ScopeState::Expired => "expired",
            ScopeState::Revoked => "revoked",
        }
    }

    /// Issued or active: a scope still in force.
    pub fn is_live(self) -> bool {
        matches!(self, ScopeState::Issued | ScopeState::Active)
    }
}

/// One scope, as `scopes.yaml` holds it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Scope {
    pub id: String,
    /// The project whose `scopes.yaml` holds it: filled in when read, never written.
    #[serde(skip)]
    pub project: String,
    pub role: Role,
    pub item: String,
    #[serde(default)]
    pub operations: Vec<Operation>,
    /// The item branch (build only).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    /// The tip of `branch` at issue; drift counts `base..branch`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base: Option<String>,
    /// The one task a build scope covers, `TL-001/T3` (FTR-060); none for an item-wide scope.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task: Option<String>,
    pub issued_by: String,
    pub issued_at: String,
    pub expires_at: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub note: String,
    /// The bound worktree, relative to the main worktree's root, `/`-separated.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worktree: Option<String>,
    /// The `worktree-agent-*` branch Claude Code made for the agent's worktree, recorded when the
    /// claim switched off it; revoke deletes it when merged (DEF-051).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_branch: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub claimed_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revoked_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revoked_by: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revoked_reason: Option<String>,
    /// Keys a newer kanbanr wrote, kept (FEAT-151).
    #[serde(
        flatten,
        default,
        skip_serializing_if = "crate::models::Extra::is_empty"
    )]
    pub extra: crate::models::Extra,
}

impl Scope {
    /// Revoked wins over expired; expired over claimed.
    pub fn state(&self, now: &str) -> ScopeState {
        if self.revoked_at.is_some() {
            ScopeState::Revoked
        } else if !crate::before(now, &self.expires_at) {
            ScopeState::Expired
        } else if self.worktree.is_some() {
            ScopeState::Active
        } else {
            ScopeState::Issued
        }
    }

    pub fn by_agent(&self) -> ByAgent {
        ByAgent {
            scope: self.id.clone(),
            role: self.role.name().to_string(),
            item: self.item.clone(),
        }
    }

    /// This scope with its item as the item's current code (FTR-056): a scope issued for an
    /// item that was renamed since still covers it. A code no item answers to is kept as it is.
    pub fn resolved(&self, project: &Project) -> Scope {
        let mut s = self.clone();
        if let Some(c) = crate::aliases::current(project, &self.item) {
            s.item = c.to_string();
        }
        s
    }

    /// Does this scope allow `op` on `item`? Pure: the caller passes the item's current code and
    /// a scope [`resolved`](Scope::resolved) against the board (FTR-056).
    pub fn allows(&self, op: Operation, item: &str) -> bool {
        self.operations.contains(&op) && self.item == item
    }

    /// What the scope allows, in words for a refusal.
    fn allowed_text(&self) -> String {
        if self.operations.is_empty() {
            return "nothing but reading the board and the code".to_string();
        }
        let mut parts = Vec::new();
        if self.operations.contains(&Operation::TaskState) {
            match self.task.as_deref().and_then(|t| t.split_once('/')) {
                Some((todo, key)) => {
                    parts.push(format!("`kanbanr task state {} {todo} {key} …`", self.item))
                }
                None => parts.push(format!("`kanbanr task state {} …`", self.item)),
            }
        }
        if self.operations.contains(&Operation::TestState) {
            parts.push(format!("`kanbanr test {} …`", self.item));
        }
        if self.operations.contains(&Operation::Commit) {
            parts.push(format!(
                "commits on {} naming {}",
                self.branch.as_deref().unwrap_or("its branch"),
                self.item
            ));
        }
        parts.join(", ")
    }
}

/// Who a write under a scope was made by: the person, by the agent for the item. Recorded on the
/// activity entry and the event.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ByAgent {
    /// The scope it was made under, `SC-007`.
    pub scope: String,
    /// `design` or `build`.
    pub role: String,
    /// The item the scope is for.
    pub item: String,
}

impl std::fmt::Display for ByAgent {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "by the agent for {} ({})", self.item, self.scope)
    }
}

/// A scope as the routes answer with it: the record, its project and its derived state.
#[derive(Debug, Clone, Serialize)]
pub struct ScopeView {
    #[serde(flatten)]
    pub scope: Scope,
    pub project: String,
    pub state: ScopeState,
    /// The merged agent branch a revoke deleted (DEF-051).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub branch_deleted: Option<String>,
}

impl ScopeView {
    pub fn new(scope: &Scope, now: &str) -> ScopeView {
        ScopeView {
            scope: scope.clone(),
            project: scope.project.clone(),
            state: scope.state(now),
            branch_deleted: None,
        }
    }
}

/// The pointer in a worktree's git directory. Nothing else: the board holds the rest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PointerFile {
    pub scope: String,
    pub project: String,
}

/// What resolution reads about the working tree a process runs in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorktreeFacts {
    /// This worktree's root.
    pub root: PathBuf,
    /// This worktree's own git directory (`.git/worktrees/<name>` for a linked one).
    pub git_dir: PathBuf,
    /// The main worktree's root.
    pub main_root: PathBuf,
    /// A linked worktree, not the main checkout.
    pub linked: bool,
    /// The checked-out branch; `None` when detached.
    pub branch: Option<String>,
}

impl WorktreeFacts {
    /// This worktree's path relative to the main worktree, `/`-separated; its full path when it
    /// lies elsewhere.
    pub fn rel(&self) -> String {
        match self.root.strip_prefix(&self.main_root) {
            Ok(rel) => rel
                .components()
                .map(|c| c.as_os_str().to_string_lossy().into_owned())
                .collect::<Vec<_>>()
                .join("/"),
            Err(_) => self.root.to_string_lossy().replace('\\', "/"),
        }
    }

    /// Is this a worktree Claude Code made for an agent? It lies under `.claude/worktrees/` and its
    /// folder name starts with `agent-`; a worktree with a scope bound to it is an agent's whatever
    /// its name, which `resolve_with` checks apart from this.
    pub fn under_agent_worktrees(&self) -> bool {
        self.linked
            && self.root.starts_with(self.main_root.join(AGENT_WORKTREES))
            && self
                .root
                .file_name()
                .is_some_and(|n| n.to_string_lossy().starts_with(AGENT_WORKTREE_PREFIX))
    }
}

/// The scope a process works under.
#[derive(Debug, Clone, PartialEq)]
#[allow(clippy::large_enum_variant)] // one per process, resolved once: boxing buys nothing
pub enum ProcessScope {
    /// No scope applies: the main checkout, a board with no scopes, a temporary board.
    Unscoped,
    Scoped(Scope),
    /// An agent context with no valid scope: every write and commit is refused. `may_claim` lets
    /// `scope claim` through.
    Refused {
        why: String,
        may_claim: bool,
    },
}

/// One thing a write asks to do, in the scope vocabulary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Requested {
    /// The operation, when the write is one a scope can allow.
    pub op: Option<Operation>,
    pub project: String,
    pub item: Option<String>,
    /// The task a `task.state` write names, `TL-001/T3` (FTR-060).
    pub task: Option<String>,
    /// What to call it in a refusal.
    pub label: String,
}

impl Requested {
    /// This request with its item as the item's current code (FTR-056), so a write addressed by
    /// an earlier code is judged as the item it names.
    pub fn resolved(mut self, project: &Project) -> Requested {
        if self.project == project.id
            && let Some(c) = self
                .item
                .as_deref()
                .and_then(|i| crate::aliases::current(project, i))
        {
            self.item = Some(c.to_string());
        }
        self
    }
}

/// Why a scope refused something. Its text is the message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal(pub String);

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

// ---- time -----------------------------------------------------------------------------------

fn add_hours(now: &str, hours: u32) -> Result<String> {
    let at = OffsetDateTime::parse(now.trim(), &Rfc3339)
        .map_err(|e| CoreError::Unsupported(format!("'{now}' is not a timestamp: {e}")))?;
    (at + time::Duration::hours(i64::from(hours)))
        .format(&Rfc3339)
        .map_err(|e| CoreError::Unsupported(format!("timestamp: {e}")))
}

/// `2026-10-21 18:00 UTC`, for a brief.
fn readable(at: &str) -> String {
    match OffsetDateTime::parse(at.trim(), &Rfc3339) {
        Ok(t) => {
            let t = t.to_offset(time::UtcOffset::UTC);
            format!(
                "{:04}-{:02}-{:02} {:02}:{:02} UTC",
                t.year(),
                u8::from(t.month()),
                t.day(),
                t.hour(),
                t.minute()
            )
        }
        Err(_) => at.to_string(),
    }
}

// ---- storage --------------------------------------------------------------------------------

fn path(store: &Store, id: &str) -> PathBuf {
    store.project_dir(id).join(SCOPES_FILE)
}

/// A project's scopes, oldest first. None is a normal state.
pub fn load(store: &Store, id: &str) -> Result<Vec<Scope>> {
    let mut scopes: Vec<Scope> = match std::fs::read_to_string(path(store, id)) {
        Ok(s) if !s.trim().is_empty() => crate::yaml::from_str(&s)?,
        _ => Vec::new(),
    };
    for s in &mut scopes {
        s.project = id.to_string();
    }
    Ok(scopes)
}

/// Every project's scopes. A project that cannot be read contributes none.
pub fn load_all(store: &Store) -> Result<Vec<Scope>> {
    let mut out = Vec::new();
    for id in store.list_projects()? {
        out.extend(load(store, &id).unwrap_or_default());
    }
    Ok(out)
}

fn save(store: &Store, id: &str, scopes: &[Scope]) -> Result<()> {
    crate::atomic::write(path(store, id), crate::yaml::to_string(scopes)?)?;
    Ok(())
}

fn find_mut<'a>(scopes: &'a mut [Scope], id: &str) -> Result<&'a mut Scope> {
    scopes
        .iter_mut()
        .find(|s| s.id == id)
        .ok_or_else(|| CoreError::Unsupported(format!("no agent scope {id}")))
}

fn next_id(scopes: &[Scope]) -> String {
    let n = scopes
        .iter()
        .filter_map(|s| s.id.strip_prefix("SC-")?.parse::<u32>().ok())
        .max()
        .unwrap_or(0)
        + 1;
    format!("SC-{n:03}")
}

/// Scopes still in force: issued or active. Expiry is derived; nothing is rewritten.
pub fn active<'a>(scopes: &'a [Scope], now: &str) -> Vec<&'a Scope> {
    scopes.iter().filter(|s| s.state(now).is_live()).collect()
}

// ---- lifecycle ------------------------------------------------------------------------------

/// What `POST /projects/:p/scopes` asks for.
#[derive(Debug, Clone)]
pub struct IssueRequest {
    pub role: Role,
    pub item: String,
    /// The one task a build scope covers: `T3` or `TL-001/T3` (FTR-060).
    pub task: Option<String>,
    /// Default [`DEFAULT_HOURS`], at most [`MAX_HOURS`].
    pub hours: Option<u32>,
    pub note: String,
    /// Bind at once, when the coordinator already knows the agent's worktree.
    pub worktree: Option<PathBuf>,
    /// The CLI's word that the commit hooks and the pre-push hook are installed in the repository:
    /// the hooks are its to write and read.
    pub hooks_ready: bool,
    /// The CLI's word that the Claude Code hooks that tell an agent from the coordinator (the Bash
    /// and Write guards, the capture hook) are registered for the project or the user (DEF-027).
    pub claude_hooks_ready: bool,
}

/// What issuing made: the scope, the brief for the agent, and whether the branch was created.
#[derive(Debug, Clone, Serialize)]
pub struct Issued {
    pub scope: ScopeView,
    pub brief: String,
    pub branch_created: bool,
}

fn check_hours(hours: u32) -> Result<()> {
    if hours == 0 || hours > MAX_HOURS {
        return Err(CoreError::Unsupported(format!(
            "a scope lasts between 1 and {MAX_HOURS} hours; renew it to go on"
        )));
    }
    Ok(())
}

/// The item's branch: the one that exists, or one made for it now. Returns it and whether it was
/// made.
fn item_branch(
    store: &Store,
    project: &Project,
    item: &FeatureItem,
    root: &Path,
) -> Result<(String, bool)> {
    let config = &project.config;
    let pattern = config.branch_pattern();
    let main = gitmodel::main_of(config, root);
    let facts = coderepo::branch_facts(root, &main)?;
    if let Some(existing) = facts.branches.keys().find(|b| {
        crate::scm::task_of_branch(b).is_none()
            && crate::scm::item_code_from_branch(pattern, b).as_deref() == Some(item.code.as_str())
    }) {
        return Ok((existing.clone(), false));
    }
    let name = crate::scm::branch_for(pattern, &item.code, &item.title);
    let base = if config.cadence.git_model {
        let (model, facts) = crate::gitmodel::load(store, &project.id, root)?;
        let releases = crate::releases::load(store, &project.id).unwrap_or_default();
        let sprints = crate::sprints::load(store, &project.id)?;
        let start = crate::gitmodel::start_base(&model, &facts, item, &releases, &sprints);
        if start.create_from_main {
            coderepo::create_branch_from(root, &start.base, &model.main)?;
        }
        start.base
    } else {
        coderepo::default_branch(root)
    };
    coderepo::create_branch_from(root, &name, &base)?;
    Ok((name, true))
}

/// Why a build scope can't be issued for `item` (FTR-024 R-9): it has no task that is not
/// completed, so the board would read it as finished while an agent works on it.
fn open_task_refusal(item: &FeatureItem) -> Option<String> {
    let open = item
        .todo_lists
        .iter()
        .flat_map(|l| &l.tasks)
        .any(|t| t.state != crate::models::TaskState::Completed);
    (!open).then(|| {
        format!(
            "{code} has no open task, so the board would read it as finished while an agent works \
             on it: add the work as tasks first (`kanbanr todo add {code} …`, `kanbanr task add \
             …`), then issue the scope",
            code = item.code
        )
    })
}

/// The task `task` names on `item` (FTR-060), as `(todo, key)`: `T3` across the item's lists (in
/// none, `TaskNotFound`; in two, refused naming both), or `TL-001/T3`.
fn resolve_task(item: &FeatureItem, task: &str) -> Result<(String, String)> {
    let task = task.trim();
    if let Some((todo, key)) = task.split_once('/') {
        let list = item
            .todo_lists
            .iter()
            .find(|l| l.code == todo)
            .ok_or_else(|| CoreError::TodoListNotFound(todo.to_string(), item.code.clone()))?;
        if !list.tasks.iter().any(|t| t.key == key) {
            return Err(CoreError::TaskNotFound(key.to_string(), todo.to_string()));
        }
        return Ok((todo.to_string(), key.to_string()));
    }
    let lists: Vec<&str> = item
        .todo_lists
        .iter()
        .filter(|l| l.tasks.iter().any(|t| t.key == task))
        .map(|l| l.code.as_str())
        .collect();
    match lists.as_slice() {
        [] => {
            let all: Vec<&str> = item.todo_lists.iter().map(|l| l.code.as_str()).collect();
            Err(CoreError::TaskNotFound(
                task.to_string(),
                if all.is_empty() {
                    format!("any list of {}", item.code)
                } else {
                    all.join(", ")
                },
            ))
        }
        [one] => Ok((one.to_string(), task.to_string())),
        many => Err(CoreError::Unsupported(format!(
            "{} has a task {task} in {}: name the list, `--task {}/{task}`",
            item.code,
            many.join(" and "),
            many[0]
        ))),
    }
}

/// Why a scope for task `todo/key` of `item` can't be issued now (FTR-060): the task is
/// Completed, a task it waits on is not, a live task scope's task writes its files (or is this
/// task), or a live item-wide build scope holds the item.
#[allow(clippy::too_many_arguments)]
fn task_scope_refusal(
    store: &Store,
    id: &str,
    project: &Project,
    item: &FeatureItem,
    todo: &str,
    key: &str,
    scopes: &[Scope],
    now: &str,
) -> Result<Option<String>> {
    let graph = crate::taskgraph::TaskGraph::build(store, id, Some(project))?;
    let node_of = |code: &str, todo: &str, key: &str| {
        let tid = crate::taskgraph::TaskId {
            project: id.to_string(),
            code: code.to_string(),
            todo: todo.to_string(),
            key: key.to_string(),
        };
        graph.nodes.get(&tid.to_string())
    };
    let task = format!("{todo}/{key}");
    let Some(node) = node_of(&item.code, todo, key) else {
        return Err(CoreError::TaskNotFound(key.to_string(), todo.to_string()));
    };
    if node.state == crate::models::TaskState::Completed {
        return Ok(Some(format!(
            "{} {task} is Completed: there is nothing left to build under a scope for it",
            item.code
        )));
    }
    let label = |t: &crate::taskgraph::TaskId| {
        if t.project == id {
            t.local()
        } else {
            t.to_string()
        }
    };
    let waiting: Vec<String> =
        node.depends_on
            .iter()
            .chain(node.implicit.iter())
            .filter(|d| {
                graph.nodes.get(&d.to_string()).is_none_or(|n| {
                    n.state != crate::models::TaskState::Completed && !n.item_terminal
                })
            })
            .map(label)
            .collect();
    if !waiting.is_empty() {
        return Ok(Some(format!(
            "{} {task} waits on {}: issue its scope once they are Completed",
            item.code,
            waiting.join(", ")
        )));
    }
    let append_only = &project.config.tasks.append_only;
    for s in active(scopes, now) {
        if s.role != Role::Build {
            continue;
        }
        match s.task.as_deref() {
            None if item.answers_to(&s.item) => {
                return Ok(Some(format!(
                    "agent scope {} is live for the whole of {}: one agent holds the item, so                      revoke it before issuing a scope for one of its tasks",
                    s.id, item.code
                )));
            }
            None => {}
            Some(t) if item.answers_to(&s.item) && t == task => {
                return Ok(Some(format!(
                    "{} {task} is already worked under agent scope {}",
                    item.code, s.id
                )));
            }
            Some(t) => {
                let Some((other_todo, other_key)) = t.split_once('/') else {
                    continue;
                };
                let Some(other) = node_of(&s.item, other_todo, other_key) else {
                    continue;
                };
                let paths = crate::taskgraph::overlaps(&node.writes, &other.writes, append_only);
                if !paths.is_empty() {
                    return Ok(Some(format!(
                        "{} {task} writes {}, which {}/{t} is writing under agent scope {}: issue                          it once that scope is revoked",
                        item.code,
                        paths.join(", "),
                        s.item,
                        s.id
                    )));
                }
            }
        }
    }
    Ok(None)
}

/// Issue a scope (R-1): record it with its issuer, item, operations, branch, issue time and
/// expiry, and return the brief. A build scope's item must be at the build stage, and its branch
/// is found or made, never checked out.
pub fn issue(
    store: &Store,
    id: &str,
    req: &IssueRequest,
    by: &str,
    repo: Option<&Path>,
    now: &str,
) -> Result<Issued> {
    let hours = req.hours.unwrap_or(DEFAULT_HOURS);
    check_hours(hours)?;
    let project = store.load_meta(id)?;
    let item = project.feature(&req.item)?.clone();
    let root = repo.ok_or_else(|| {
        CoreError::Unsupported(
            "issuing an agent scope reads the code repository: run it from the project folder"
                .into(),
        )
    })?;
    if !req.hooks_ready {
        return Err(CoreError::Unsupported(
            "an agent scope is enforced by kanbanr's git hooks, and they are not all installed \
             here: run `kanbanr git install-hooks` (it adds the pre-push hook) and issue again"
                .into(),
        ));
    }
    if !req.claude_hooks_ready {
        return Err(CoreError::Unsupported(
            "an agent scope is told apart from you by Claude Code's hooks, and they are not \
             registered here: run `kanbanr hooks install`"
                .into(),
        ));
    }
    if req.role == Role::Build {
        match project.config.role_status(crate::config::Role::Build) {
            Some(build) if build == item.status => {}
            Some(build) => {
                return Err(CoreError::Unsupported(format!(
                    "{} is in {}, and a build agent works on an item at the build stage: move it \
                     first: `kanbanr move {} \"{build}\"`",
                    item.code, item.status, item.code
                )));
            }
            None => {
                return Err(CoreError::Unsupported(
                    "this workflow has no build stage, so there is nothing to build under a scope"
                        .into(),
                ));
            }
        }
        if let Some(why) = open_task_refusal(&item) {
            return Err(CoreError::Unsupported(why));
        }
    }
    let mut scopes = load(store, id)?;
    // A task scope (FTR-060): its task must be free to start, and no other scope may hold it.
    let task = match (&req.task, req.role) {
        (None, _) => None,
        (Some(t), Role::Build) => Some(resolve_task(&item, t)?),
        (Some(_), Role::Design) => {
            return Err(CoreError::Unsupported(
                "a design scope reads the whole item; only a build scope covers one task".into(),
            ));
        }
    };
    if let Some((todo, key)) = &task {
        if let Some(why) = task_scope_refusal(store, id, &project, &item, todo, key, &scopes, now)?
        {
            return Err(CoreError::Unsupported(why));
        }
    } else if req.role == Role::Build
        && let Some(s) = active(&scopes, now)
            .into_iter()
            .find(|s| s.role == Role::Build && item.answers_to(&s.item) && s.task.is_some())
    {
        return Err(CoreError::Unsupported(format!(
            "agent scope {} is live for {} {}: while a task of {} is worked under its own scope,              a scope for the whole item is refused; revoke the task scopes first",
            s.id,
            item.code,
            s.task.as_deref().unwrap_or_default(),
            item.code
        )));
    }
    let mut made: Vec<String> = Vec::new();
    let (branch, base, created) = if req.role == Role::Build {
        let (item_branch, item_created) = item_branch(store, &project, &item, root)?;
        if item_created {
            made.push(item_branch.clone());
        }
        let (branch, created) = match &task {
            Some((todo, key)) => {
                let name = crate::scm::task_branch_for(&item_branch, todo, key);
                if coderepo::branch_exists(root, &name) {
                    (name, false)
                } else {
                    if let Err(e) = coderepo::create_branch_from(root, &name, &item_branch) {
                        for b in &made {
                            let _ = coderepo::delete_branch(root, b);
                        }
                        return Err(e);
                    }
                    made.insert(0, name.clone());
                    (name, true)
                }
            }
            None => (item_branch, item_created),
        };
        if let Some(at) = coderepo::worktree_of(root, &branch) {
            let main_root = coderepo::worktree_facts(root).map(|w| w.main_root);
            let agent = main_root.as_ref().is_some_and(|m| {
                crate::project::normalize(&at).starts_with(m.join(AGENT_WORKTREES))
            });
            if !agent {
                return Err(CoreError::Unsupported(format!(
                    "{branch} is checked out at {}: the agent switches to it in its own worktree, \
                     so switch that checkout off it first",
                    at.display()
                )));
            }
        }
        let base = coderepo::rev_parse(root, &branch).ok();
        (Some(branch), base, created)
    } else {
        (None, None, false)
    };
    let scope = Scope {
        id: next_id(&scopes),
        project: id.to_string(),
        role: req.role,
        item: item.code.clone(),
        operations: req.role.operations(),
        branch,
        base,
        task: task.map(|(todo, key)| format!("{todo}/{key}")),
        issued_by: by.to_string(),
        issued_at: now.to_string(),
        expires_at: add_hours(now, hours)?,
        note: req.note.trim().to_string(),
        worktree: None,
        agent_branch: None,
        claimed_at: None,
        revoked_at: None,
        revoked_by: None,
        revoked_reason: None,
        extra: Default::default(),
    };
    scopes.push(scope.clone());
    if let Err(e) = save(store, id, &scopes) {
        for b in &made {
            let _ = coderepo::delete_branch(root, b);
        }
        return Err(e);
    }
    let scope = match &req.worktree {
        Some(path) => {
            let wt = coderepo::worktree_facts(path).ok_or_else(|| {
                CoreError::Unsupported(format!("{} is not a git worktree", path.display()))
            })?;
            claim(store, id, &scope.id, &wt, now)?
        }
        None => scope,
    };
    Ok(Issued {
        brief: brief(&scope, &project),
        scope: ScopeView::new(&scope, now),
        branch_created: created,
    })
}

/// Bind a scope to the worktree it is claimed from (R-2): the build agent's worktree switches to
/// the item branch, the board records the worktree, and the pointer is written into the worktree's
/// git directory — in that order, undoing the switch if the board write fails (FEAT-183).
/// Claiming again from the same worktree rewrites a lost pointer.
pub fn claim(
    store: &Store,
    id: &str,
    scope_id: &str,
    wt: &WorktreeFacts,
    now: &str,
) -> Result<Scope> {
    let mut scopes = load(store, id)?;
    let rel = wt.rel();
    let scope = find_mut(&mut scopes, scope_id)?.clone();
    match scope.state(now) {
        ScopeState::Revoked => return Err(CoreError::Unsupported(revoked_message(&scope))),
        ScopeState::Expired => return Err(CoreError::Unsupported(expired_message(&scope))),
        ScopeState::Active if scope.worktree.as_deref() != Some(rel.as_str()) => {
            return Err(CoreError::Unsupported(format!(
                "agent scope {scope_id} is already bound to {}: one scope, one worktree",
                scope.worktree.as_deref().unwrap_or_default()
            )));
        }
        _ => {}
    }
    if !wt.linked {
        return Err(CoreError::Unsupported(
            "a scope is claimed from the agent's own worktree (a linked git worktree), never from \
             the main checkout"
                .into(),
        ));
    }
    let mut switched_from = None;
    let mut agent_branch = None;
    if let Some(branch) = &scope.branch
        && wt.branch.as_deref() != Some(branch.as_str())
    {
        if !coderepo::is_clean(&wt.root) {
            return Err(CoreError::Unsupported(format!(
                "this worktree has uncommitted changes, so it cannot switch to {branch}: commit \
                 or discard them, then claim again"
            )));
        }
        coderepo::git(&wt.root, &["switch", "-q", branch])?;
        switched_from = Some(wt.branch.clone());
        agent_branch = wt
            .branch
            .clone()
            .filter(|b| b.starts_with(crate::gitmodel::AGENT_BRANCH_PREFIX));
    }
    let undo = |from: &Option<Option<String>>| {
        if let Some(Some(b)) = from {
            let _ = coderepo::git(&wt.root, &["switch", "-q", b]);
        }
    };
    {
        let s = find_mut(&mut scopes, scope_id)?;
        if s.worktree.is_none() {
            s.worktree = Some(rel.clone());
            s.claimed_at = Some(now.to_string());
        }
        if agent_branch.is_some() {
            s.agent_branch = agent_branch;
        }
    }
    if let Err(e) = save(store, id, &scopes) {
        undo(&switched_from);
        return Err(e);
    }
    write_pointer(
        &wt.git_dir,
        &PointerFile {
            scope: scope_id.to_string(),
            project: id.to_string(),
        },
    )
    .map_err(|e| {
        CoreError::Unsupported(format!(
            "the board records the claim, but the pointer could not be written into {}: {e} — \
             claim again from this worktree",
            wt.git_dir.display()
        ))
    })?;
    Ok(find_mut(&mut scopes, scope_id)?.clone())
}

/// Revoke a scope (R-8): nothing more is recorded under it.
pub fn revoke(
    store: &Store,
    id: &str,
    scope_id: &str,
    by: &str,
    reason: &str,
    now: &str,
) -> Result<Scope> {
    let mut scopes = load(store, id)?;
    let s = find_mut(&mut scopes, scope_id)?;
    if s.revoked_at.is_some() {
        return Err(CoreError::Unsupported(format!(
            "agent scope {scope_id} is already revoked"
        )));
    }
    s.revoked_at = Some(now.to_string());
    s.revoked_by = Some(by.to_string());
    s.revoked_reason = Some(
        Some(reason.trim())
            .filter(|r| !r.is_empty())
            .unwrap_or("revoked")
            .to_string(),
    );
    let out = s.clone();
    save(store, id, &scopes)?;
    Ok(out)
}

/// Delete the scope's recorded agent branch when it is merged into `main` and free (DEF-051).
/// Any refusal (unmerged, checked out, gone) returns `None` and leaves the branch.
pub fn delete_agent_branch(scope: &Scope, repo: &Path, main: &str) -> Option<String> {
    let branch = scope.agent_branch.as_deref()?;
    if !branch.starts_with(crate::gitmodel::AGENT_BRANCH_PREFIX) {
        return None;
    }
    coderepo::delete_merged_branch(repo, branch, main)
        .ok()
        .map(|_| branch.to_string())
}

/// Renew a scope for `hours` from now. A revoked scope stays revoked.
pub fn renew(store: &Store, id: &str, scope_id: &str, hours: u32, now: &str) -> Result<Scope> {
    check_hours(hours)?;
    let mut scopes = load(store, id)?;
    let s = find_mut(&mut scopes, scope_id)?;
    if s.revoked_at.is_some() {
        return Err(CoreError::Unsupported(format!(
            "agent scope {scope_id} is revoked: issue a new one"
        )));
    }
    s.expires_at = add_hours(now, hours)?;
    let out = s.clone();
    save(store, id, &scopes)?;
    Ok(out)
}

// ---- resolution -----------------------------------------------------------------------------

/// The pointer in a worktree's git directory, if there is a readable one.
pub fn read_pointer(git_dir: &Path) -> Option<PointerFile> {
    let raw = std::fs::read_to_string(git_dir.join(POINTER_FILE)).ok()?;
    crate::yaml::from_str(&raw).ok()
}

pub fn write_pointer(git_dir: &Path, p: &PointerFile) -> std::io::Result<()> {
    let yaml = crate::yaml::to_string(p).map_err(|e| std::io::Error::other(e.to_string()))?;
    crate::atomic::write(git_dir.join(POINTER_FILE), yaml)
}

/// The closing sentence of a refusal, for a reader who is not the agent it was meant for (DEF-027).
const NOT_THE_AGENT: &str = "If you are the coordinator, your shell is standing in an agent's \
     worktree: `cd` to the project folder and use `git -C <path>` to look inside it.";

fn expired_message(s: &Scope) -> String {
    format!(
        "refused: agent scope {} expired at {}. The coordinator renews it (`kanbanr scope renew {} \
         --for 4h`) or issues a new one. {NOT_THE_AGENT}",
        s.id,
        readable(&s.expires_at),
        s.id
    )
}

fn revoked_message(s: &Scope) -> String {
    format!(
        "refused: agent scope {} was revoked by {} at {} ({}). Nothing more is recorded under it. \
         {NOT_THE_AGENT}",
        s.id,
        s.revoked_by.as_deref().unwrap_or("the coordinator"),
        readable(s.revoked_at.as_deref().unwrap_or_default()),
        s.revoked_reason.as_deref().unwrap_or("revoked")
    )
}

fn unbound_message(wt: &WorktreeFacts) -> String {
    format!(
        "refused: this is an agent worktree ({}) and no agent scope is bound to it. If you are the \
         agent, run the claim command from your brief (`kanbanr scope claim SC-…`); otherwise ask \
         the coordinator to issue one (`kanbanr scope issue <design|build> <CODE>`). \
         {NOT_THE_AGENT}",
        wt.root.display()
    )
}

/// Who is calling, as far as kanbanr can tell (DEF-027). A scope governs an agent, never the
/// person at a terminal or the coordinator, wherever their shell stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Caller {
    /// A process outside a Claude Code session.
    Person,
    /// A hook call from the main session: the payload has no `agent_id`.
    Coordinator,
    /// A hook call from a sub-agent: the payload has an `agent_id`.
    Agent,
    /// A process inside a Claude Code session that is not a hook call: it cannot tell which.
    Session,
}

impl Caller {
    /// A process: `Person` when the environment has no non-empty `CLAUDECODE`, else `Session`.
    pub fn of_process() -> Caller {
        Caller::of_process_in(|k| std::env::var(k).ok())
    }

    /// As `of_process`, with the environment passed in (no environment mutation in tests).
    pub fn of_process_in(env: impl Fn(&str) -> Option<String>) -> Caller {
        match env("CLAUDECODE") {
            Some(v) if !v.is_empty() => Caller::Session,
            _ => Caller::Person,
        }
    }

    /// A hook call, from its stdin payload: a non-empty string `agent_id` is `Agent`, else
    /// `Coordinator`.
    pub fn of_hook(payload: &Value) -> Caller {
        match payload.get("agent_id").and_then(Value::as_str) {
            Some(id) if !id.is_empty() => Caller::Agent,
            _ => Caller::Coordinator,
        }
    }

    /// Do scopes govern this caller? `Agent` and `Session` only.
    pub fn is_governed(self) -> bool {
        matches!(self, Caller::Agent | Caller::Session)
    }
}

/// The scope a process works under, from the board's scopes, the worktree it runs in and the
/// pointer there. Pure. Rules, in order: a caller scopes do not govern, no scopes on the board, or
/// no work tree, is unscoped; a
/// pointer naming a scope here must match it and it must be in force; an agent worktree with no
/// valid pointer is refused; anything else is unscoped.
pub fn resolve_with(
    scopes: &[Scope],
    wt: Option<&WorktreeFacts>,
    pointer: Option<&PointerFile>,
    now: &str,
    caller: Caller,
) -> ProcessScope {
    if !caller.is_governed() || scopes.is_empty() {
        return ProcessScope::Unscoped;
    }
    let Some(wt) = wt else {
        return ProcessScope::Unscoped;
    };
    let rel = wt.rel();
    if let Some(p) = pointer
        && let Some(s) = scopes.iter().find(|s| s.id == p.scope)
    {
        if s.project != p.project {
            return ProcessScope::Refused {
                why: format!(
                    "refused: the scope file here names {} of {}, which is bound to {} of {}.",
                    p.scope, p.project, s.id, s.project
                ),
                may_claim: false,
            };
        }
        match s.worktree.as_deref() {
            None => {
                return ProcessScope::Refused {
                    why: format!(
                        "refused: the scope file here names {}, which is bound to no worktree yet \
                         — claim it (`kanbanr scope claim {}`).",
                        s.id, s.id
                    ),
                    may_claim: true,
                };
            }
            Some(bound) if bound != rel => {
                return ProcessScope::Refused {
                    why: format!(
                        "refused: the scope file here names {}, which is bound to {bound}.",
                        s.id
                    ),
                    may_claim: false,
                };
            }
            Some(_) => {}
        }
        // A dead scope stops its agent (whose hook calls say so); it frees every other shell.
        return match s.state(now) {
            ScopeState::Revoked | ScopeState::Expired if caller != Caller::Agent => {
                ProcessScope::Unscoped
            }
            ScopeState::Revoked => ProcessScope::Refused {
                why: revoked_message(s),
                may_claim: false,
            },
            ScopeState::Expired => ProcessScope::Refused {
                why: expired_message(s),
                may_claim: false,
            },
            _ => ProcessScope::Scoped(s.clone()),
        };
    }
    let bound_here = scopes
        .iter()
        .any(|s| s.worktree.as_deref() == Some(rel.as_str()));
    let branch_here = wt.branch.as_deref().is_some_and(|b| {
        scopes
            .iter()
            .any(|s| s.revoked_at.is_none() && s.branch.as_deref() == Some(b))
    });
    if wt.linked && (wt.under_agent_worktrees() || bound_here || branch_here) {
        return ProcessScope::Refused {
            why: unbound_message(wt),
            may_claim: true,
        };
    }
    ProcessScope::Unscoped
}

/// Is this board one scopes govern? A board that holds scopes always is, wherever it lives: the
/// temporary directory comes from `TMPDIR`, which an agent can set, so its location alone must never
/// lift a scope. A board inside the temporary directory that holds none is not (D7): test boards
/// live there, and build agents run the tests in their worktrees. The opposite of
/// [`is_temporary_board`], which is the one rule for both.
pub fn is_governed_board(data_dir: &Path) -> bool {
    !is_temporary_board(data_dir)
}

/// The system temporary directory as scopes read it: `std::env::temp_dir()`, normalised.
pub fn temp_root() -> PathBuf {
    crate::project::normalize(&std::env::temp_dir())
}

/// Is `data_dir` a temporary board: inside the system temporary directory and holding no agent
/// scope record? One rule for the guard, the brief and [`is_governed_board`] (DEF-015). The path is
/// normalised first (symlinks resolved as far as they exist), so a link inside the temporary
/// directory to a real board is that board. A folder that does not exist yet counts if its nearest
/// existing parent is inside the temporary directory. A folder that exists but cannot be read is
/// not a temporary board: it fails closed.
pub fn is_temporary_board(data_dir: &Path) -> bool {
    let board = crate::project::normalize(data_dir);
    if !board.starts_with(temp_root()) || holds_scopes(&board) {
        return false;
    }
    let projects = board.join("projects");
    !projects.exists() || std::fs::read_dir(&projects).is_ok()
}

/// Whether any project on the board at `data_dir` has a scope record.
fn holds_scopes(data_dir: &Path) -> bool {
    std::fs::read_dir(data_dir.join("projects"))
        .into_iter()
        .flatten()
        .flatten()
        .any(|p| {
            std::fs::metadata(p.path().join(SCOPES_FILE))
                .map(|m| m.len() > 0)
                .unwrap_or(false)
        })
}

/// The scope a process in `cwd` writes `store` under.
pub fn resolve(store: &Store, cwd: &Path, caller: Caller) -> ProcessScope {
    if !caller.is_governed() || !is_governed_board(store.data_dir()) {
        return ProcessScope::Unscoped;
    }
    let scopes = load_all(store).unwrap_or_default();
    let wt = coderepo::worktree_facts(cwd);
    let pointer = wt.as_ref().and_then(|w| read_pointer(&w.git_dir));
    resolve_with(
        &scopes,
        wt.as_ref(),
        pointer.as_ref(),
        &crate::now_rfc3339(),
        caller,
    )
}

/// The directory a test-capture hook's evidence belongs to (MNT-006): the `cwd` its payload names
/// when that is an absolute path to an existing directory, else the directory this process runs in.
/// The hook is started by the session that owns it, while the tool ran in the agent's worktree.
pub fn capture_dir(payload_cwd: Option<&str>, process_cwd: &Path) -> PathBuf {
    match payload_cwd.map(Path::new) {
        Some(p) if p.is_absolute() && p.is_dir() => p.to_path_buf(),
        _ => process_cwd.to_path_buf(),
    }
}

/// Why the agent in `cwd` must stop: its worktree's pointer names a scope that is revoked or
/// expired. `None` for a live scope, for no scope and for a board that holds none. A hook asks it
/// for every call of an agent, so a revoke takes effect at once (DEF-027).
pub fn dead_scope(store: &Store, cwd: &Path) -> Option<String> {
    match resolve(store, cwd, Caller::Agent) {
        ProcessScope::Refused { why, .. } if why.contains("was revoked by") => Some(why),
        ProcessScope::Refused { why, .. } if why.contains(" expired at ") => Some(why),
        _ => None,
    }
}

/// Is `path` inside an agent's worktree of the project at `main_root`: under
/// `main_root/.claude/worktrees/` with a first component starting `agent-`, or a worktree whose
/// pointer names a scope. Pure on strings when the folder does not exist.
pub fn is_agent_worktree_path(path: &Path, main_root: &Path) -> bool {
    let path = crate::project::normalize(path);
    let root = crate::project::normalize(main_root);
    let base = root.join(".claude").join("worktrees");
    if let Ok(rest) = path.strip_prefix(&base)
        && let Some(first) = rest.components().next()
    {
        if first.as_os_str().to_string_lossy().starts_with("agent-") {
            return true;
        }
        if path.exists() {
            return agent_context(&path).is_some_and(|w| w.git_dir.join(POINTER_FILE).is_file());
        }
        return false;
    }
    path.exists() && agent_context(&path).is_some_and(|w| w.git_dir.join(POINTER_FILE).is_file())
}

/// The worktree `cwd` is in, when it is an agent's: it has a pointer, or Claude Code made it under
/// `.claude/worktrees/`. Needs no board.
pub fn agent_context(cwd: &Path) -> Option<WorktreeFacts> {
    let wt = coderepo::worktree_facts(cwd)?;
    (wt.git_dir.join(POINTER_FILE).is_file() || wt.under_agent_worktrees()).then_some(wt)
}

/// M11 when `cwd` is an agent context: `what` is the command and what it does, e.g.
/// "`kanbanr identity` changes kanbanr itself".
pub fn outside_core_refusal(cwd: &Path, what: &str, caller: Caller) -> Option<String> {
    if !caller.is_governed() {
        return None;
    }
    let wt = agent_context(cwd)?;
    let id = read_pointer(&wt.git_dir)
        .map(|p| p.scope)
        .unwrap_or_else(|| "none".to_string());
    Some(format!(
        "refused by agent scope {id}: {what}, which no agent scope allows."
    ))
}

// ---- checking -------------------------------------------------------------------------------

/// What a data-route write asks to do, in scope terms. A read asks nothing.
pub fn requested(method: &str, path: &str, body: Option<&Value>) -> Vec<Requested> {
    if !crate::dispatch::is_mutation(method) {
        return Vec::new();
    }
    let project = crate::write::project_of(path).unwrap_or_default();
    let bare = path.split('?').next().unwrap_or(path);
    let segs: Vec<&str> = bare.split('/').filter(|s| !s.is_empty()).collect();
    let one = |op: Option<Operation>, item: Option<String>, label: String| Requested {
        op,
        project: project.clone(),
        item,
        task: None,
        label,
    };
    match (method.to_ascii_uppercase().as_str(), segs.as_slice()) {
        ("PUT", ["projects", _, "features", code, "todos", todo, "tasks", key]) => {
            vec![Requested {
                task: Some(format!("{todo}/{key}")),
                ..one(
                    Some(Operation::TaskState),
                    Some(code.to_string()),
                    "task.state".into(),
                )
            }]
        }
        ("PUT", ["projects", _, "features", code, "tests", _, _]) => vec![one(
            Some(Operation::TestState),
            Some(code.to_string()),
            "test.state".into(),
        )],
        ("POST", ["projects", _, "scopes", _, "claim"]) => {
            vec![one(None, None, "scope.claim".into())]
        }
        ("POST", ["projects", _, "batch"]) => {
            let ops = body
                .and_then(|b| b.get("operations"))
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            if ops.is_empty() {
                return vec![one(None, None, "batch".into())];
            }
            ops.iter()
                .map(|op| {
                    let name = op.get("op").and_then(Value::as_str).unwrap_or_default();
                    let item = op.get("feature").and_then(Value::as_str).map(String::from);
                    match Operation::parse(name).filter(|o| *o != Operation::Commit) {
                        Some(o) => {
                            let field = |k: &str| op.get(k).and_then(Value::as_str);
                            let task = match (o, field("todo"), field("key")) {
                                (Operation::TaskState, Some(todo), Some(key)) => {
                                    Some(format!("{todo}/{key}"))
                                }
                                _ => None,
                            };
                            Requested {
                                task,
                                ..one(Some(o), item, o.as_str().to_string())
                            }
                        }
                        None => one(None, item, format!("batch op {name}")),
                    }
                })
                .collect()
        }
        _ => vec![one(
            None,
            crate::write::item_of(path),
            crate::dispatch::commit_message(method, path, body),
        )],
    }
}

/// Is a write under `scope` within it? The first boundary crossed is named (R-3).
pub fn check(scope: &Scope, req: &[Requested], now: &str) -> std::result::Result<(), Refusal> {
    match scope.state(now) {
        ScopeState::Revoked => return Err(Refusal(revoked_message(scope))),
        ScopeState::Expired => return Err(Refusal(expired_message(scope))),
        _ => {}
    }
    let head = format!(
        "refused by agent scope {} ({}, {})",
        scope.id,
        scope.role.name(),
        scope.item
    );
    for r in req {
        let allowed = r.op.is_some_and(|op| scope.operations.contains(&op));
        if !allowed {
            return Err(Refusal(format!(
                "{head}: `{}` is not one of its operations. Under this scope you may: {}. Report \
                 what you needed to the coordinator; do not work around it.",
                r.label,
                scope.allowed_text()
            )));
        }
        let other = if r.project != scope.project {
            Some(format!("project {}", r.project))
        } else if r.item.as_deref() != Some(scope.item.as_str()) {
            Some(r.item.clone().unwrap_or_else(|| "no item".into()))
        } else {
            None
        };
        if let Some(other) = other {
            return Err(Refusal(format!(
                "{head}: `{}` is on {other}; this scope covers {} only.",
                r.label, scope.item
            )));
        }
        // A task scope records its own task's state only (FTR-060).
        if let Some(task) = scope.task.as_deref()
            && r.op == Some(Operation::TaskState)
            && r.task.as_deref() != Some(task)
        {
            return Err(Refusal(format!(
                "{head}: `{}` is on {} {}; this scope covers {} {task} only.",
                r.label,
                scope.item,
                r.task.as_deref().unwrap_or("no named task"),
                scope.item
            )));
        }
    }
    Ok(())
}

/// A commit under `p` (R-5): on the scope's branch, naming its item, under a build scope in force.
/// The message is judged where it is known; `None` leaves it to the commit-msg hook.
pub fn commit_verdict(p: &ProcessScope, facts: &RepoFacts, now: &str) -> Verdict {
    commit_verdict_with(p, facts, now, None)
}

/// [`commit_verdict`] with the board at hand: a commit naming an earlier code of the scope's item,
/// or a scope issued under one, still names the item (FTR-056).
pub fn commit_verdict_on(
    p: &ProcessScope,
    facts: &RepoFacts,
    now: &str,
    project: &Project,
) -> Verdict {
    commit_verdict_with(p, facts, now, Some(project))
}

fn commit_verdict_with(
    p: &ProcessScope,
    facts: &RepoFacts,
    now: &str,
    project: Option<&Project>,
) -> Verdict {
    let s = match p {
        ProcessScope::Unscoped => return Verdict::allow(),
        ProcessScope::Refused { why, .. } => return Verdict::refuse(why.clone()),
        ProcessScope::Scoped(s) => s,
    };
    match s.state(now) {
        ScopeState::Revoked => return Verdict::refuse(revoked_message(s)),
        ScopeState::Expired => return Verdict::refuse(expired_message(s)),
        _ => {}
    }
    if !s.operations.contains(&Operation::Commit) {
        return Verdict::refuse(format!(
            "refused by agent scope {} ({}, {}): a design agent does not commit or edit code.",
            s.id,
            s.role.name(),
            s.item
        ));
    }
    let want = s.branch.as_deref().unwrap_or_default();
    if facts.branch.as_deref() != Some(want) {
        return Verdict::refuse(format!(
            "refused by agent scope {} (build, {}): this commit is on {}; this agent commits only \
             on {want}.",
            s.id,
            s.item,
            facts.branch.as_deref().unwrap_or("a detached head")
        ));
    }
    if let Some(message) = facts.message.as_deref() {
        let current = |code: &str| {
            project
                .and_then(|pr| crate::aliases::current(pr, code))
                .unwrap_or(code)
                .to_string()
        };
        let item = current(&s.item);
        let names = crate::scm::parse_refs(message)
            .iter()
            .any(|r| r.code() == s.item || current(r.code()) == item);
        if !names {
            return Verdict::refuse(format!(
                "refused by agent scope {} (build, {}): a commit under this scope must name {} \
                 (`Refs: kanbanr:{}/R-n`); use `kanbanr commit -m \"…\"`.",
                s.id, s.item, s.item, s.item
            ));
        }
        if let Some(other) = trailer_scope(message).filter(|id| *id != s.id) {
            return Verdict::refuse(format!(
                "refused by agent scope {}: this message carries the trailer of {other}, another \
                 scope.",
                s.id
            ));
        }
    }
    Verdict::allow()
}

/// A push from an agent context (R-6): never.
pub fn push_verdict(p: &ProcessScope) -> Verdict {
    let id = match p {
        ProcessScope::Unscoped => return Verdict::allow(),
        ProcessScope::Scoped(s) => s.id.clone(),
        ProcessScope::Refused { .. } => "none".to_string(),
    };
    Verdict::refuse(push_refusal(&id))
}

/// M10.
pub fn push_refusal(id: &str) -> String {
    format!(
        "refused by agent scope {id}: agents never push. The coordinator reviews the branch and \
         pushes it."
    )
}

/// The ops of a batch a scope permits, and how many it dropped: what capture records under a
/// scope (D5).
pub fn retain_permitted(scope: &Scope, ops: Vec<Value>) -> (Vec<Value>, usize) {
    let before = ops.len();
    let kept: Vec<Value> = ops
        .into_iter()
        .filter(|op| {
            let name = op.get("op").and_then(Value::as_str).unwrap_or_default();
            let item = op
                .get("feature")
                .and_then(Value::as_str)
                .unwrap_or_default();
            Operation::parse(name)
                .filter(|o| *o != Operation::Commit)
                .is_some_and(|o| scope.allows(o, item))
        })
        .collect();
    let dropped = before - kept.len();
    (kept, dropped)
}

/// `Agent-Scope: SC-007 (build, by the agent for FEAT-214)`.
pub fn trailer(scope: &Scope) -> String {
    format!(
        "{TRAILER}: {} ({}, by the agent for {})",
        scope.id,
        scope.role.name(),
        scope.item
    )
}

/// The scope id an `Agent-Scope:` trailer names, if the message has one.
pub fn trailer_scope(message: &str) -> Option<&str> {
    message.lines().find_map(|l| {
        l.trim()
            .strip_prefix(TRAILER)?
            .strip_prefix(':')?
            .split_whitespace()
            .next()
    })
}

/// `message` with the scope's trailer, once. It joins a trailer block that ends the message, so
/// `Refs:` and `Agent-Scope:` stay together where git reads trailers.
pub fn with_trailer(message: &str, scope: &Scope) -> String {
    if trailer_scope(message).is_some() {
        return message.to_string();
    }
    let line = trailer(scope);
    let (key, value) = line.split_once(": ").unwrap_or((TRAILER, ""));
    with_trailers(message, &[(key, value)])
}

/// `message` with each `(key, value)` added as a git trailer: joined to its last paragraph when
/// that is already a trailer block, else after a blank line (FTR-028).
pub fn with_trailers(message: &str, trailers: &[(&str, &str)]) -> String {
    if trailers.is_empty() {
        return message.to_string();
    }
    let body = message.trim_end();
    let last = body.rsplit("\n\n").next().unwrap_or(body);
    let is_trailer = |l: &str| {
        l.split_once(": ").is_some_and(|(k, _)| {
            !k.is_empty() && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
        })
    };
    let joins = body.contains("\n\n") && !last.trim().is_empty() && last.lines().all(is_trailer);
    let sep = if joins { "\n" } else { "\n\n" };
    let lines: Vec<String> = trailers.iter().map(|(k, v)| format!("{k}: {v}")).collect();
    format!("{body}{sep}{}\n", lines.join("\n"))
}

/// The boundary table for the agent's brief (R-1), with the claim command for an unbound scope.
pub fn brief(scope: &Scope, project: &Project) -> String {
    brief_in(scope, project, &temp_root())
}

/// The brief with the temporary directory named in its Tests row (a parameter, for tests).
pub fn brief_in(scope: &Scope, project: &Project, temp: &Path) -> String {
    let temp = temp.display();
    let item = &scope.item;
    let mut out = format!(
        "## Your boundaries — kanbanr agent scope {} ({}, {item}), enforced by kanbanr\n\n",
        scope.id,
        scope.role.name()
    );
    // The brief tells an agent only what it still has to do: a bound scope has nothing to claim,
    // and a claim from its agent is refused.
    match (&scope.worktree, &scope.branch, scope.role) {
        (Some(rel), Some(branch), Role::Build) => out.push_str(&format!(
            "Your worktree ({rel}) is already bound to this scope and is on {branch}. Do not run \
             `kanbanr scope claim`: nothing needs claiming, and a bound scope refuses it.\n\n"
        )),
        (Some(rel), _, _) => out.push_str(&format!(
            "Your worktree ({rel}) is already bound to this scope. Do not run `kanbanr scope \
             claim`: nothing needs claiming, and a bound scope refuses it.\n\n"
        )),
        (None, Some(branch), Role::Build) => out.push_str(&format!(
            "First, in your worktree: `kanbanr scope claim {}` (switches you to {branch})\n\n",
            scope.id
        )),
        (None, _, _) => out.push_str(&format!(
            "First, in your worktree: `kanbanr scope claim {}`\n\n",
            scope.id
        )),
    }
    // A task scope (FTR-060): the task, its files and its branch.
    let task = scope
        .task
        .as_deref()
        .map(|t| t.split_once('/').unwrap_or(("", t)));
    if let Some((todo, key)) = task {
        let found = project
            .features
            .iter()
            .find(|f| f.code == *item)
            .and_then(|f| f.todo_lists.iter().find(|l| l.code == todo))
            .and_then(|l| l.tasks.iter().find(|t| t.key == key));
        let text = found
            .map(|t| format!(": {}", t.text.trim()))
            .unwrap_or_default();
        out.push_str(&format!(
            "This scope covers one task of {item}, {todo}/{key}{text}\n"
        ));
        let quoted = |v: &[String]| {
            v.iter()
                .map(|p| format!("`{p}`"))
                .collect::<Vec<_>>()
                .join(", ")
        };
        match found {
            Some(t) if !t.writes.is_empty() => {
                out.push_str(&format!("Its files: {}.\n", quoted(&t.writes)))
            }
            _ => out.push_str(&format!(
                "Its files: none recorded, so it works alone within {item}.\n"
            )),
        }
        if let Some(t) = found.filter(|t| !t.reads.is_empty()) {
            out.push_str(&format!("It reads: {}.\n", quoted(&t.reads)));
        }
        if let Some(branch) = &scope.branch {
            out.push_str(&format!("Its branch: {branch}.\n"));
        }
        out.push('\n');
    }
    out.push_str("| Area | Allowed | Refused |\n|---|---|---|\n");
    out.push_str("| Read the board and the code | everything | — |\n");
    match scope.role {
        Role::Build => {
            let branch = scope.branch.as_deref().unwrap_or_default();
            match task {
                Some((todo, key)) => out.push_str(&format!(
                    "| {item}'s record | `kanbanr task state {item} {todo} {key} <state>` as the \
                     task starts and lands; `kanbanr test {item} R-n \"<name>\" green --rev <sha>` \
                     | other tasks, moves, approvals, sign-offs, definitions, specs, docs, config, \
                     other items |\n"
                )),
                None => out.push_str(&format!(
                    "| {item}'s record | `kanbanr task state {item} <TL> <T> <state>` as each task \
                     starts and lands; `kanbanr test {item} R-n \"<name>\" green --rev <sha>` | \
                     moves, approvals, sign-offs, definitions, specs, docs, config, other items |\n"
                )),
            }
            out.push_str(&format!(
                "| Code | commits on {branch}, each naming {item} (`kanbanr commit`) | commits on \
                 any other branch |\n"
            ));
        }
        Role::Design => {
            out.push_str(&format!("| {item}'s record | nothing | every write |\n"));
            out.push_str("| Code | nothing | every commit, every file edit |\n");
        }
    }
    out.push_str("| Remote | nothing | `git push`, `kanbanr sync` |\n");
    out.push_str(&format!(
        "| Tests | on a temporary board: a folder under `{temp}` that holds no agent scope, named by \
         a literal path or `$TMPDIR/…` (`kanbanr --data-dir {temp}/walk init …`, `cd {temp}/walk`) \
         | a real board; any data dir outside `{temp}` |\n\n"
    ));
    if !scope.note.is_empty() {
        out.push_str(&format!("Note: {}\n\n", scope.note));
    }
    out.push_str(&format!(
        "Expires {}. A refusal names the boundary it crossed: report it to the coordinator, never \
         work around it.\n",
        readable(&scope.expires_at)
    ));
    out
}

// ---- drift ----------------------------------------------------------------------------------

/// A build scope whose branch has commits newer than its item's last task change (R-9).
#[derive(Debug, Clone, Serialize)]
pub struct Drift {
    pub scope: String,
    pub item: String,
    pub branch: String,
    /// The later of the item's last task change and the scope's issue time.
    pub since: String,
    pub commits: Vec<Commit>,
}

impl Drift {
    /// One line, for the Stop hook and `git doctor`.
    pub fn line(&self) -> String {
        let commits: Vec<String> = self
            .commits
            .iter()
            .map(|c| format!("{} {}", &c.sha[..c.sha.len().min(7)], c.subject))
            .collect();
        format!(
            "{}: {} commit(s) on {} since its tasks last changed at {} (agent scope {}): {}",
            self.item,
            self.commits.len(),
            self.branch,
            self.since,
            self.scope,
            commits.join("; ")
        )
    }
}

/// When the item's tasks last changed: the latest `changed_at`.
pub fn last_task_change(item: &FeatureItem) -> Option<String> {
    item.todo_lists
        .iter()
        .flat_map(|l| l.tasks.iter())
        .filter_map(|t| t.changed_at.clone())
        .max_by(|a, b| crate::cmp_instants(a, b))
}

/// A scope's drift is its branch's own non-merge commits that no line (main, the integration
/// branch, a sprint or a release branch) holds, committed after the later of its item's last task
/// change and the scope's issue. A catch-up merge, and what it brings in, is never drift
/// (DEF-063). Every non-revoked build scope counts; expired ones too: their work may still be
/// unrecorded.
pub fn drift(store: &Store, id: &str, root: &Path, now: &str) -> Result<Vec<Drift>> {
    let _ = now;
    let project = store.load_meta(id)?;
    let candidates: Vec<(Scope, String, &FeatureItem)> = load(store, id)?
        .into_iter()
        .filter(|s| s.role == Role::Build && s.revoked_at.is_none())
        .filter_map(|s| {
            let branch = s.branch.clone()?;
            let item = project.feature(&s.item).ok()?;
            Some((s, branch, item))
        })
        .collect();
    if candidates.is_empty() {
        return Ok(Vec::new());
    }
    let branches = coderepo::local_branches(root)?;
    let main = gitmodel::main_of(&project.config, root);
    let lines = gitmodel::line_branches(&project.config, &main, &branches);
    let mut out = Vec::new();
    for (s, branch, item) in candidates {
        if !branches.contains_key(&branch) {
            continue;
        }
        let since = match last_task_change(item) {
            Some(t) if crate::before(&s.issued_at, &t) => t,
            _ => s.issued_at.clone(),
        };
        let mut excluding = lines.clone();
        excluding.extend(s.base.clone());
        let commits = coderepo::work_since(root, &branch, &excluding, &since)?;
        if !commits.is_empty() {
            out.push(Drift {
                scope: s.id.clone(),
                item: s.item.clone(),
                branch,
                since,
                commits,
            });
        }
    }
    Ok(out)
}

/// `git doctor`'s warnings: each drifting scope, and each active scope whose worktree is gone.
pub fn drift_issues(store: &Store, id: &str, root: &Path, now: &str) -> Vec<crate::doctor::Issue> {
    let warn = |code: &str, message: String| crate::doctor::Issue {
        severity: crate::doctor::Severity::Warning,
        project: id.to_string(),
        code: Some(code.to_string()),
        message,
    };
    let mut out: Vec<crate::doctor::Issue> = drift(store, id, root, now)
        .unwrap_or_default()
        .iter()
        .map(|d| warn(&d.item, d.line()))
        .collect();
    out.extend(
        footprints(store, id, root)
            .unwrap_or_default()
            .iter()
            .map(|f| warn(&f.item, f.line())),
    );
    if let Some(main_root) = coderepo::worktree_facts(root).map(|w| w.main_root) {
        for s in load(store, id).unwrap_or_default() {
            if s.state(now) == ScopeState::Active
                && let Some(rel) = &s.worktree
                && !main_root.join(rel).is_dir()
            {
                out.push(warn(
                    &s.item,
                    format!(
                        "agent scope {} is active but its worktree {rel} no longer exists: revoke \
                         it (`kanbanr scope revoke {} --reason done`)",
                        s.id, s.id
                    ),
                ));
            }
        }
    }
    out
}

// ---- task footprints (FTR-060) --------------------------------------------------------------

/// A task whose commits and recorded files disagree (FTR-060 R-6): the paths its commits touched
/// that its `writes` do not cover, and, once it is Completed, the `writes` no commit touched.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Footprint {
    /// The task scope its commits were made under, when a trailer names one.
    pub scope: Option<String>,
    pub item: String,
    /// `TL-001/T3`.
    pub task: String,
    pub undeclared: Vec<String>,
    pub untouched: Vec<String>,
    /// The task's commits, newest first.
    pub commits: Vec<String>,
}

impl Footprint {
    /// What `scope drift` prints: one line per kind of drift.
    pub fn lines(&self) -> Vec<String> {
        let id = format!("{}/{}", self.item, self.task);
        let mut out = Vec::new();
        if !self.undeclared.is_empty() {
            out.push(format!(
                "{id} touched {}, not in its files",
                self.undeclared.join(", ")
            ));
        }
        if !self.untouched.is_empty() {
            out.push(format!(
                "{id} is Completed and never touched {}",
                self.untouched.join(", ")
            ));
        }
        out
    }

    /// One line, for `--brief`, the Stop hook and `git doctor`.
    pub fn line(&self) -> String {
        self.lines().join("; ")
    }
}

/// Every task whose footprint drifted (FTR-060): for each task of each item, its commits are the
/// non-merge commits on the item's branches (the item branch and its task branches) that no line
/// holds, whose `Agent-Scope` trailer names a scope covering that task or whose refs name
/// `CODE/TL/T`. Git is only read; a branch or commit that cannot be read is skipped.
pub fn footprints(store: &Store, id: &str, root: &Path) -> Result<Vec<Footprint>> {
    let project = store.load_meta(id)?;
    let config = &project.config;
    let branches = coderepo::local_branches(root)?;
    let main = gitmodel::main_of(config, root);
    let lines = gitmodel::line_branches(config, &main, &branches);
    let scopes: std::collections::BTreeMap<String, Scope> = load(store, id)?
        .into_iter()
        .map(|s| (s.id.clone(), s))
        .collect();
    let pattern = config.branch_pattern();
    let mut out = Vec::new();
    for item in &project.features {
        if item.todo_lists.iter().all(|l| l.tasks.is_empty()) {
            continue;
        }
        let mine: Vec<&String> = branches
            .keys()
            .filter(|b| {
                crate::scm::item_code_from_branch(pattern, b).as_deref() == Some(item.code.as_str())
            })
            .collect();
        if mine.is_empty() {
            continue;
        }
        let mut args = vec![
            "log".to_string(),
            "--no-merges".to_string(),
            "--format=%H%x1f%B%x1e".to_string(),
        ];
        args.extend(mine.iter().map(|b| b.to_string()));
        args.extend(lines.iter().map(|l| format!("^{l}")));
        args.push("--".to_string());
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        let Ok(log) = coderepo::git(root, &args) else {
            continue;
        };
        let commits: Vec<(String, String)> = log
            .split('\u{1e}')
            .map(str::trim)
            .filter(|r| !r.is_empty())
            .filter_map(|r| {
                let (sha, msg) = r.split_once('\u{1f}')?;
                Some((sha.to_string(), msg.to_string()))
            })
            .collect();
        for list in &item.todo_lists {
            for task in &list.tasks {
                let key = format!("{}/{}", list.code, task.key);
                let mut scope = None;
                let mut shas = Vec::new();
                let mut touched: std::collections::BTreeSet<String> = Default::default();
                for (sha, msg) in &commits {
                    let by_scope = trailer_scope(msg).and_then(|s| scopes.get(s)).filter(|s| {
                        item.answers_to(&s.item) && s.task.as_deref() == Some(key.as_str())
                    });
                    let by_ref = crate::scm::parse_refs(msg).iter().any(|r| {
                        matches!(r, crate::scm::ItemRef::Task { code, todo, task: t }
                            if *code == item.code && *todo == list.code && *t == task.key)
                    });
                    if by_scope.is_none() && !by_ref {
                        continue;
                    }
                    if scope.is_none() {
                        scope = by_scope.map(|s| s.id.clone());
                    }
                    let Ok(paths) = coderepo::commit_paths(root, sha) else {
                        continue;
                    };
                    shas.push(sha.clone());
                    touched.extend(paths);
                }
                if shas.is_empty() {
                    continue;
                }
                let undeclared: Vec<String> = touched
                    .iter()
                    .filter(|p| {
                        crate::taskgraph::overlaps(std::slice::from_ref(*p), &task.writes, &[])
                            .is_empty()
                    })
                    .cloned()
                    .collect();
                let touched: Vec<String> = touched.into_iter().collect();
                let untouched: Vec<String> = if task.state == crate::models::TaskState::Completed {
                    task.writes
                        .iter()
                        .filter(|w| {
                            crate::taskgraph::overlaps(std::slice::from_ref(*w), &touched, &[])
                                .is_empty()
                        })
                        .cloned()
                        .collect()
                } else {
                    Vec::new()
                };
                if undeclared.is_empty() && untouched.is_empty() {
                    continue;
                }
                out.push(Footprint {
                    scope,
                    item: item.code.clone(),
                    task: key,
                    undeclared,
                    untouched,
                    commits: shas,
                });
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    /// FTR-024 R-9: a build scope needs a task that is not completed; one with an open task, even
    /// beside completed ones, is issued.
    #[test]
    fn a_build_scope_needs_an_open_task() {
        let item = |states: &[&str]| -> FeatureItem {
            let tasks: Vec<_> = states
                .iter()
                .enumerate()
                .map(|(i, s)| serde_json::json!({"key": format!("T{i}"), "text": "t", "state": s}))
                .collect();
            serde_json::from_value(serde_json::json!({
                "code": "FTR-9", "title": "x", "status": "In Progress", "milestone": "MS-1", "specification": "", "created_at": "2026-11-06T00:00:00Z", "updated_at": "2026-11-06T00:00:00Z",
                "todo_lists": [{"code": "TL-001", "tasks": tasks, "created_at": "2026-11-06T00:00:00Z"}],
            }))
            .unwrap()
        };
        let why = open_task_refusal(&item(&["Completed", "Completed"])).expect("refused");
        assert!(why.contains("add the work as tasks first"), "{why}");
        assert!(open_task_refusal(&item(&[])).is_some());
        assert!(open_task_refusal(&item(&["Completed", "InProgress"])).is_none());
        assert!(open_task_refusal(&item(&["NotStarted"])).is_none());
    }

    /// FEAT-214 R-4, the TMPDIR hole: a board that holds scopes is governed even when the
    /// temporary directory is made to cover it; one that holds none, inside it, is not (D7).
    #[test]
    fn a_board_holding_scopes_is_governed_wherever_it_is() {
        let dir =
            std::env::temp_dir().join(format!("kanbanr-scope-governed-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("projects").join("shop")).unwrap();
        assert!(
            !is_governed_board(&dir),
            "a temp board with no scopes is a test board"
        );
        std::fs::write(
            dir.join("projects").join("shop").join(SCOPES_FILE),
            "- id: SC-001\n",
        )
        .unwrap();
        assert!(
            is_governed_board(&dir),
            "holding scopes, it is governed although it is in temp"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// DEF-015 R-5: one rule says what a temporary board is; the board-governing check is its
    /// opposite on every kind of folder.
    #[test]
    fn a_temporary_board_is_one_rule() {
        let temp = temp_root();
        let dir = temp.join(format!("kanbanr-temp-rule-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("projects").join("shop")).unwrap();
        let missing = dir.join("not-yet");
        let holds = dir.join("holds");
        std::fs::create_dir_all(holds.join("projects").join("shop")).unwrap();
        std::fs::write(
            holds.join("projects").join("shop").join(SCOPES_FILE),
            "- id: SC-001\n",
        )
        .unwrap();
        let outside = std::env::current_dir().unwrap();
        for (what, path, temporary) in [
            ("a board inside", dir.clone(), true),
            ("the temporary directory itself", temp.clone(), true),
            ("a folder that does not exist yet", missing, true),
            ("a board that holds scopes", holds, false),
            ("a folder outside", outside, false),
            ("the filesystem root", PathBuf::from("/"), false),
        ] {
            assert_eq!(is_temporary_board(&path), temporary, "{what}: {path:?}");
            assert_eq!(is_governed_board(&path), !temporary, "{what}: {path:?}");
        }
        // A link inside the temporary directory to a folder outside it is that folder.
        #[cfg(unix)]
        {
            let link = dir.join("link");
            std::os::unix::fs::symlink(std::env::current_dir().unwrap(), &link).unwrap();
            assert!(
                !is_temporary_board(&link),
                "a link out of the temporary directory"
            );
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// DEF-015 R-4: the Tests row says what a temporary board is and the form to name one, with the
    /// temporary directory the guard reads.
    #[test]
    fn the_brief_says_what_a_temporary_board_is() {
        let project = Project {
            id: "kanbanr".into(),
            config: crate::ProjectConfig::for_new_project("kanbanr"),
            features: Vec::new(),
            milestones: Vec::new(),
        };
        let b = brief_in(&scope(Role::Build), &project, Path::new("/scratch/tmp"));
        let row = "| Tests | on a temporary board: a folder under `/scratch/tmp` that holds no agent \
                   scope, named by a literal path or `$TMPDIR/…` (`kanbanr --data-dir \
                   /scratch/tmp/walk init …`, `cd /scratch/tmp/walk`) | a real board; any data dir \
                   outside `/scratch/tmp` |";
        assert!(b.contains(row), "the Tests row:\n{b}");
        assert!(!b.contains("temporary boards only"), "{b}");
    }

    use super::*;
    use serde_json::json;

    const NOW: &str = "2026-10-21T10:00:00Z";
    const LATER: &str = "2026-10-21T19:00:00Z";

    fn scope(role: Role) -> Scope {
        Scope {
            id: "SC-007".into(),
            project: "kanbanr".into(),
            role,
            item: "FEAT-214".into(),
            operations: role.operations(),
            branch: (role == Role::Build).then(|| "feat/FEAT-214-agent-scopes".to_string()),
            base: None,
            task: None,
            issued_by: "Venkatraman B".into(),
            issued_at: "2026-10-21T09:00:00Z".into(),
            expires_at: "2026-10-21T17:00:00Z".into(),
            note: String::new(),
            worktree: Some(".claude/worktrees/agent-x".into()),
            agent_branch: None,
            claimed_at: Some("2026-10-21T09:01:00Z".into()),
            revoked_at: None,
            revoked_by: None,
            revoked_reason: None,
            extra: Default::default(),
        }
    }

    fn wt(rel: &str, branch: Option<&str>) -> WorktreeFacts {
        let main_root = PathBuf::from("/repo");
        WorktreeFacts {
            root: if rel.is_empty() {
                main_root.clone()
            } else {
                main_root.join(rel)
            },
            git_dir: PathBuf::from("/repo/.git/worktrees/x"),
            main_root,
            linked: !rel.is_empty(),
            branch: branch.map(String::from),
        }
    }

    fn pointer(id: &str) -> PointerFile {
        PointerFile {
            scope: id.into(),
            project: "kanbanr".into(),
        }
    }

    /// FEAT-214 R-8: issued, active, expired and revoked are derived from the record and the
    /// clock; revoked wins over expired.
    #[test]
    fn scope_state_derives_issued_active_expired_revoked() {
        let mut s = scope(Role::Build);
        assert_eq!(s.state(NOW), ScopeState::Active);
        assert_eq!(
            s.state("2026-10-21T17:00:00Z"),
            ScopeState::Expired,
            "at expiry"
        );
        assert_eq!(s.state(LATER), ScopeState::Expired);
        s.worktree = None;
        assert_eq!(s.state(NOW), ScopeState::Issued);
        s.revoked_at = Some(NOW.into());
        assert_eq!(s.state(NOW), ScopeState::Revoked);
        assert_eq!(
            s.state(LATER),
            ScopeState::Revoked,
            "revoked wins over expired"
        );
        assert!(ScopeState::Issued.is_live() && ScopeState::Active.is_live());
        assert!(!ScopeState::Expired.is_live() && !ScopeState::Revoked.is_live());
    }

    /// FEAT-214 R-3: writes map onto the scope vocabulary — task and test routes, every op of a
    /// batch, and any other route by its commit message.
    #[test]
    fn requested_maps_routes_and_batch_ops() {
        let task = requested(
            "PUT",
            "/projects/kanbanr/features/FEAT-214/todos/TL-001/tasks/T1",
            Some(&json!({"state": "Completed"})),
        );
        assert_eq!(task.len(), 1);
        assert_eq!(task[0].op, Some(Operation::TaskState));
        assert_eq!(task[0].item.as_deref(), Some("FEAT-214"));
        assert_eq!(task[0].project, "kanbanr");

        let test = requested(
            "PUT",
            "/projects/kanbanr/features/FEAT-9/tests/R-1/a%3A%3Ab",
            Some(&json!({"state": "green"})),
        );
        assert_eq!(test[0].op, Some(Operation::TestState));
        assert_eq!(test[0].item.as_deref(), Some("FEAT-9"));

        let moved = requested("POST", "/projects/kanbanr/features/FEAT-214/move", None);
        assert_eq!(moved[0].op, None);
        assert_eq!(moved[0].label, "move feature FEAT-214");
        assert_eq!(moved[0].item.as_deref(), Some("FEAT-214"));

        let batch = requested(
            "POST",
            "/projects/kanbanr/batch",
            Some(&json!({"operations": [
                {"op": "test.state", "feature": "FEAT-214", "requirement": "R-1", "test": "t", "state": "green"},
                {"op": "task.state", "feature": "FEAT-1", "todo": "TL-001", "key": "T1", "state": "Completed"},
                {"op": "feature.move", "code": "FEAT-214", "to": "Done"},
                {"op": "commit"},
            ]})),
        );
        assert_eq!(batch.len(), 4);
        assert_eq!(batch[0].op, Some(Operation::TestState));
        assert_eq!(batch[1].op, Some(Operation::TaskState));
        assert_eq!(batch[1].item.as_deref(), Some("FEAT-1"));
        assert_eq!(batch[2].op, None);
        assert_eq!(batch[2].label, "batch op feature.move");
        assert_eq!(batch[3].op, None, "a commit is never a board op");

        assert!(requested("GET", "/projects/kanbanr/features/FEAT-214", None).is_empty());
        let claim = requested("POST", "/projects/kanbanr/scopes/SC-007/claim", None);
        assert_eq!(claim[0].label, "scope.claim");
    }

    /// FEAT-214 R-3: a build scope allows its own item's task and test states, and nothing else —
    /// another item, another project, a move, an approval, a doc are each refused by name.
    #[test]
    fn build_scope_allows_only_own_item_task_and_test_states() {
        let s = scope(Role::Build);
        let ok = |m: &str, p: &str, b: Value| check(&s, &requested(m, p, Some(&b)), NOW);
        assert!(
            ok(
                "PUT",
                "/projects/kanbanr/features/FEAT-214/todos/TL-001/tasks/T1",
                json!({"state": "Completed"})
            )
            .is_ok()
        );
        assert!(
            ok(
                "PUT",
                "/projects/kanbanr/features/FEAT-214/tests/R-1/x",
                json!({"state": "green"})
            )
            .is_ok()
        );
        assert!(
            ok(
                "POST",
                "/projects/kanbanr/batch",
                json!({"operations": [{"op": "test.state", "feature": "FEAT-214", "requirement": "R-1", "test": "x", "state": "green"}]})
            )
            .is_ok(),
            "a batch of in-scope ops (D5)"
        );

        let other = ok(
            "PUT",
            "/projects/kanbanr/features/FEAT-1/todos/TL-001/tasks/T1",
            json!({"state": "Completed"}),
        )
        .unwrap_err();
        assert!(
            other
                .0
                .starts_with("refused by agent scope SC-007 (build, FEAT-214)"),
            "{other}"
        );
        assert!(
            other
                .0
                .contains("is on FEAT-1; this scope covers FEAT-214 only"),
            "{other}"
        );

        let project = ok(
            "PUT",
            "/projects/other/features/FEAT-214/todos/TL-001/tasks/T1",
            json!({"state": "Completed"}),
        )
        .unwrap_err();
        assert!(project.0.contains("is on project other"), "{project}");

        for (m, p, label) in [
            (
                "POST",
                "/projects/kanbanr/features/FEAT-214/move",
                "move feature FEAT-214",
            ),
            (
                "POST",
                "/projects/kanbanr/features/FEAT-214/approve",
                "approve definition of FEAT-214",
            ),
            ("PUT", "/projects/kanbanr/docs/content", "update document"),
            (
                "PATCH",
                "/projects/kanbanr/features/FEAT-214",
                "edit feature FEAT-214",
            ),
        ] {
            let e = ok(m, p, json!({})).unwrap_err();
            assert!(
                e.0.contains(&format!("`{label}` is not one of its operations")),
                "{e}"
            );
            assert!(
                e.0.contains("Under this scope you may: `kanbanr task state FEAT-214 …`"),
                "{e}"
            );
            assert!(e.0.ends_with("do not work around it."), "{e}");
        }
        let smuggled = ok(
            "POST",
            "/projects/kanbanr/batch",
            json!({"operations": [
                {"op": "task.state", "feature": "FEAT-214", "todo": "TL-001", "key": "T1", "state": "Completed"},
                {"op": "feature.move", "code": "FEAT-214", "to": "Done"},
            ]}),
        )
        .unwrap_err();
        assert!(smuggled.0.contains("`batch op feature.move`"), "{smuggled}");
        assert!(s.allows(Operation::TaskState, "FEAT-214"));
        assert!(!s.allows(Operation::TaskState, "FEAT-1"));
    }

    /// FEAT-214 R-3: a design scope is read-only: every write is refused; reads are not.
    #[test]
    fn design_scope_refuses_every_write() {
        let s = scope(Role::Design);
        assert!(s.operations.is_empty());
        for (m, p) in [
            (
                "PUT",
                "/projects/kanbanr/features/FEAT-214/todos/TL-001/tasks/T1",
            ),
            ("PUT", "/projects/kanbanr/features/FEAT-214/tests/R-1/x"),
            ("POST", "/projects/kanbanr/features/FEAT-214/move"),
            ("PUT", "/projects/kanbanr/features/FEAT-214/definition"),
        ] {
            let e = check(&s, &requested(m, p, Some(&json!({}))), NOW).unwrap_err();
            assert!(
                e.0.starts_with("refused by agent scope SC-007 (design, FEAT-214)"),
                "{e}"
            );
            assert!(e.0.contains("nothing but reading"), "{e}");
        }
        assert!(check(&s, &requested("GET", "/projects/kanbanr", None), NOW).is_ok());
        let v = commit_verdict(&ProcessScope::Scoped(s), &RepoFacts::default(), NOW);
        assert!(
            v.refusal
                .unwrap()
                .contains("a design agent does not commit or edit code")
        );
    }

    /// FEAT-214 R-1: the brief names the scope, the item, its branch, the claim command, what is
    /// allowed and refused, and the expiry.
    #[test]
    fn brief_names_item_branch_and_claim() {
        let project = Project {
            id: "kanbanr".into(),
            config: crate::ProjectConfig::for_new_project("kanbanr"),
            features: Vec::new(),
            milestones: Vec::new(),
        };
        let unbound = |role| Scope {
            worktree: None,
            claimed_at: None,
            ..scope(role)
        };
        let b = brief(&unbound(Role::Build), &project);
        for want in [
            "## Your boundaries — kanbanr agent scope SC-007 (build, FEAT-214), enforced by kanbanr",
            "`kanbanr scope claim SC-007` (switches you to feat/FEAT-214-agent-scopes)",
            "| FEAT-214's record | `kanbanr task state FEAT-214 <TL> <T> <state>`",
            "`kanbanr test FEAT-214 R-n \"<name>\" green --rev <sha>`",
            "moves, approvals, sign-offs, definitions, specs, docs, config, other items",
            "| Code | commits on feat/FEAT-214-agent-scopes, each naming FEAT-214 (`kanbanr commit`)",
            "| Remote | nothing | `git push`, `kanbanr sync` |",
            "| Tests | on a temporary board: a folder under `",
            "` that holds no agent scope, named by a literal path or `$TMPDIR/…`",
            "| a real board; any data dir outside `",
            "Expires 2026-10-21 17:00 UTC.",
            "never work around it.",
        ] {
            assert!(b.contains(want), "the brief says {want:?}:\n{b}");
        }
        let d = brief(&unbound(Role::Design), &project);
        assert!(d.contains("(design, FEAT-214)"), "{d}");
        assert!(
            d.contains("| FEAT-214's record | nothing | every write |"),
            "{d}"
        );
        assert!(
            d.contains("| Code | nothing | every commit, every file edit |"),
            "{d}"
        );
        assert!(!d.contains("switches you"), "{d}");
    }

    /// DEF-023 R-1, R-3: a bound scope's brief has no claim step; it names the worktree and branch.
    #[test]
    fn a_bound_scopes_brief_has_no_claim_step() {
        let project = Project {
            id: "kanbanr".into(),
            config: crate::ProjectConfig::for_new_project("kanbanr"),
            features: Vec::new(),
            milestones: Vec::new(),
        };
        let b = brief(&scope(Role::Build), &project);
        assert!(!b.contains("scope claim SC-007"), "{b}");
        assert!(!b.contains("First, in your worktree"), "{b}");
        assert!(
            b.contains("Your worktree (.claude/worktrees/agent-x) is already bound to this scope and is on feat/FEAT-214-agent-scopes."),
            "{b}"
        );
        assert!(b.contains("nothing needs claiming"), "{b}");
        assert!(b.contains("| Remote | nothing |"), "{b}");
        let d = brief(&scope(Role::Design), &project);
        assert!(!d.contains("scope claim SC-007"), "{d}");
        assert!(
            d.contains("Your worktree (.claude/worktrees/agent-x) is already bound to this scope. Do not run"),
            "{d}"
        );
        let unbound = Scope {
            worktree: None,
            claimed_at: None,
            ..scope(Role::Build)
        };
        assert!(brief(&unbound, &project).contains("`kanbanr scope claim SC-007`"));
    }

    /// FEAT-214 R-4: every `resolve_with` rule, and that it fails closed — a missing, foreign,
    /// mismatched, expired or revoked pointer in an agent worktree is refused, never unscoped.
    #[test]
    fn resolve_fails_closed() {
        let s = scope(Role::Build);
        let scopes = vec![s.clone()];
        let here = wt(
            ".claude/worktrees/agent-x",
            Some("feat/FEAT-214-agent-scopes"),
        );
        let refused = |p: &ProcessScope| matches!(p, ProcessScope::Refused { .. });

        // 1. No scopes on the board: unscoped, even in an agent worktree with a pointer.
        assert_eq!(
            resolve_with(
                &[],
                Some(&here),
                Some(&pointer("SC-007")),
                NOW,
                Caller::Session
            ),
            ProcessScope::Unscoped
        );
        // 2. No work tree.
        assert_eq!(
            resolve_with(&scopes, None, None, NOW, Caller::Session),
            ProcessScope::Unscoped
        );
        // 3. A pointer naming this worktree's scope, in force.
        assert_eq!(
            resolve_with(
                &scopes,
                Some(&here),
                Some(&pointer("SC-007")),
                NOW,
                Caller::Session
            ),
            ProcessScope::Scoped(s.clone())
        );
        // 3. A pointer naming a scope bound elsewhere (an altered pointer).
        let elsewhere = wt(".claude/worktrees/agent-y", None);
        let r = resolve_with(
            &scopes,
            Some(&elsewhere),
            Some(&pointer("SC-007")),
            NOW,
            Caller::Session,
        );
        assert!(refused(&r), "{r:?}");
        if let ProcessScope::Refused { why, may_claim } = &r {
            assert!(why.contains("bound to .claude/worktrees/agent-x"), "{why}");
            assert!(!may_claim);
        }
        // 3. Project mismatch.
        let foreign = PointerFile {
            scope: "SC-007".into(),
            project: "other".into(),
        };
        assert!(refused(&resolve_with(
            &scopes,
            Some(&here),
            Some(&foreign),
            NOW,
            Caller::Session
        )));
        // 3. Not yet claimed: refused, and it may claim.
        let mut unclaimed = s.clone();
        unclaimed.worktree = None;
        let r = resolve_with(
            &[unclaimed],
            Some(&here),
            Some(&pointer("SC-007")),
            NOW,
            Caller::Session,
        );
        assert!(
            matches!(
                r,
                ProcessScope::Refused {
                    may_claim: true,
                    ..
                }
            ),
            "{r:?}"
        );
        // 3. Expired and revoked.
        let r = resolve_with(
            &scopes,
            Some(&here),
            Some(&pointer("SC-007")),
            LATER,
            Caller::Agent,
        );
        assert!(
            matches!(&r, ProcessScope::Refused { why, .. } if why.contains("expired at 2026-10-21 17:00 UTC")),
            "{r:?}"
        );
        let mut revoked = s.clone();
        revoked.revoked_at = Some(NOW.into());
        revoked.revoked_by = Some("V".into());
        revoked.revoked_reason = Some("done".into());
        let r = resolve_with(
            &[revoked],
            Some(&here),
            Some(&pointer("SC-007")),
            NOW,
            Caller::Agent,
        );
        assert!(
            matches!(&r, ProcessScope::Refused { why, .. } if why.contains("was revoked by V") && why.contains("(done)")),
            "{r:?}"
        );
        // 4. A deleted pointer: the worktree is recorded, so refused (M3), and it may re-claim.
        let r = resolve_with(&scopes, Some(&here), None, NOW, Caller::Session);
        assert!(
            matches!(&r, ProcessScope::Refused { why, may_claim: true } if why.contains("no agent scope is bound to it")),
            "{r:?}"
        );
        // 4. A pointer naming a scope not on this board, under .claude/worktrees: refused.
        let fresh = wt(".claude/worktrees/agent-z", Some("main"));
        assert!(refused(&resolve_with(
            &scopes,
            Some(&fresh),
            Some(&pointer("SC-999")),
            NOW,
            Caller::Session
        )));
        assert!(refused(&resolve_with(
            &scopes,
            Some(&fresh),
            None,
            NOW,
            Caller::Session
        )));
        // 4. A linked worktree elsewhere on the scope's branch.
        let other = WorktreeFacts {
            root: PathBuf::from("/elsewhere/wt"),
            ..wt("x", Some("feat/FEAT-214-agent-scopes"))
        };
        assert!(refused(&resolve_with(
            &scopes,
            Some(&other),
            None,
            NOW,
            Caller::Session
        )));
        // 5. The person's own linked worktree elsewhere, and the main checkout: unscoped.
        let mine = WorktreeFacts {
            root: PathBuf::from("/elsewhere/wt"),
            ..wt("x", Some("feat/FEAT-1-other"))
        };
        assert_eq!(
            resolve_with(&scopes, Some(&mine), None, NOW, Caller::Session),
            ProcessScope::Unscoped
        );
        assert_eq!(
            resolve_with(
                &scopes,
                Some(&wt("", Some("main"))),
                None,
                NOW,
                Caller::Session
            ),
            ProcessScope::Unscoped
        );
    }

    /// DEF-017 R-3 (and R-1, R-2 at the resolver): only a worktree named `agent-*` is an agent's
    /// by its place; a scope bound to a worktree holds it whatever it is called.
    #[test]
    fn a_bound_scope_holds_whatever_the_worktree_is_called() {
        let refused = |p: &ProcessScope| matches!(p, ProcessScope::Refused { .. });
        let mut s = scope(Role::Build);
        s.worktree = Some(".claude/worktrees/coordinator".into());
        let scopes = [s];
        let coord = wt(".claude/worktrees/coordinator", Some("main"));
        assert!(!coord.under_agent_worktrees());
        // Bound, the pointer gone: still refused.
        assert!(refused(&resolve_with(
            &scopes,
            Some(&coord),
            None,
            NOW,
            Caller::Session
        )));
        // Unbound and not named agent-*: the ordinary hooks.
        let free = wt(".claude/worktrees/merge-v05", Some("main"));
        assert_eq!(
            resolve_with(&scopes, Some(&free), None, NOW, Caller::Session),
            ProcessScope::Unscoped
        );
        // Named agent-*, unbound: refused.
        let agent = wt(".claude/worktrees/agent-q", Some("main"));
        assert!(agent.under_agent_worktrees());
        assert!(refused(&resolve_with(
            &scopes,
            Some(&agent),
            None,
            NOW,
            Caller::Session
        )));
    }

    /// DEF-027 R-1: a process outside a Claude Code session is a person, and no scope governs a
    /// person wherever their shell stands.
    #[test]
    fn a_person_outside_a_session_is_never_scoped() {
        let env = |set: Option<&'static str>| {
            move |k: &str| {
                (k == "CLAUDECODE")
                    .then_some(set)
                    .flatten()
                    .map(String::from)
            }
        };
        assert_eq!(Caller::of_process_in(env(None)), Caller::Person);
        assert_eq!(Caller::of_process_in(env(Some(""))), Caller::Person);
        assert_eq!(Caller::of_process_in(env(Some("1"))), Caller::Session);
        let s = scope(Role::Build);
        let here = wt(
            ".claude/worktrees/agent-x",
            Some("feat/FEAT-214-agent-scopes"),
        );
        let mut revoked = s.clone();
        revoked.revoked_at = Some(NOW.into());
        let unbound = wt(".claude/worktrees/agent-new", None);
        for (scopes, w, ptr) in [
            (vec![s.clone()], &here, Some(pointer("SC-007"))),
            (vec![revoked], &here, Some(pointer("SC-007"))),
            (vec![s], &unbound, None),
        ] {
            assert_eq!(
                resolve_with(&scopes, Some(w), ptr.as_ref(), NOW, Caller::Person),
                ProcessScope::Unscoped
            );
        }
        assert_eq!(
            outside_core_refusal(Path::new("/nowhere"), "x", Caller::Person),
            None
        );
    }

    /// DEF-027 R-2: a hook call without a (non-empty, string) agent_id is the coordinator's.
    #[test]
    fn a_hook_call_without_agent_id_is_the_coordinator() {
        assert_eq!(Caller::of_hook(&json!({"cwd": "/x"})), Caller::Coordinator);
        assert_eq!(
            Caller::of_hook(&json!({"agent_id": ""})),
            Caller::Coordinator
        );
        assert_eq!(
            Caller::of_hook(&json!({"agent_id": 7})),
            Caller::Coordinator
        );
        assert_eq!(Caller::of_hook(&Value::Null), Caller::Coordinator);
        assert_eq!(Caller::of_hook(&json!({"agent_id": "a1b2"})), Caller::Agent);
        assert!(Caller::Agent.is_governed() && Caller::Session.is_governed());
        assert!(!Caller::Coordinator.is_governed() && !Caller::Person.is_governed());
        let here = wt(
            ".claude/worktrees/agent-x",
            Some("feat/FEAT-214-agent-scopes"),
        );
        let scopes = vec![scope(Role::Build)];
        assert_eq!(
            resolve_with(&scopes, Some(&here), None, NOW, Caller::Coordinator),
            ProcessScope::Unscoped
        );
    }

    /// DEF-027 R-3: a dead scope stops its agent and frees every other shell; a live one still
    /// governs a session.
    #[test]
    fn a_dead_scope_stops_its_agent_and_frees_every_other_shell() {
        let here = wt(
            ".claude/worktrees/agent-x",
            Some("feat/FEAT-214-agent-scopes"),
        );
        let ptr = pointer("SC-007");
        let live = scope(Role::Build);
        let mut revoked = live.clone();
        revoked.revoked_at = Some(NOW.into());
        revoked.revoked_by = Some("V".into());
        for (dead, at) in [(revoked, NOW), (live.clone(), LATER)] {
            let scopes = vec![dead];
            assert!(matches!(
                resolve_with(&scopes, Some(&here), Some(&ptr), at, Caller::Agent),
                ProcessScope::Refused { .. }
            ));
            for c in [Caller::Session, Caller::Coordinator, Caller::Person] {
                assert_eq!(
                    resolve_with(&scopes, Some(&here), Some(&ptr), at, c),
                    ProcessScope::Unscoped,
                    "{c:?}"
                );
            }
        }
        assert_eq!(
            resolve_with(
                std::slice::from_ref(&live),
                Some(&here),
                Some(&ptr),
                NOW,
                Caller::Session
            ),
            ProcessScope::Scoped(live)
        );
    }

    /// DEF-027 R-7: a refusal tells someone who is not the agent how to get out of it.
    #[test]
    fn refusals_name_the_way_out_for_someone_who_is_not_the_agent() {
        let mut s = scope(Role::Build);
        s.revoked_at = Some(NOW.into());
        let here = wt(".claude/worktrees/agent-x", None);
        let unbound = resolve_with(&[scope(Role::Build)], Some(&here), None, NOW, Caller::Agent);
        let expired = resolve_with(
            &[scope(Role::Build)],
            Some(&here),
            Some(&pointer("SC-007")),
            LATER,
            Caller::Agent,
        );
        let revoked = resolve_with(
            &[s],
            Some(&here),
            Some(&pointer("SC-007")),
            NOW,
            Caller::Agent,
        );
        for r in [unbound, expired, revoked] {
            let ProcessScope::Refused { why, .. } = r else {
                panic!("{r:?}")
            };
            assert!(why.contains("If you are the coordinator"), "{why}");
            assert!(
                why.contains("git -C <path>") && why.contains("project folder"),
                "{why}"
            );
        }
    }

    /// MNT-006 R-2: capture work belongs to the directory its payload names, when that exists.
    #[test]
    fn capture_runs_in_the_directory_the_payload_names() {
        let process = Path::new("/process/dir");
        let here = std::env::temp_dir();
        let named = here.to_str().unwrap();
        // path-compare: ok, the function hands back the text it was given
        assert_eq!(capture_dir(Some(named), process), here);
        assert_eq!(capture_dir(None, process), process);
        assert_eq!(capture_dir(Some("relative/dir"), process), process);
        assert_eq!(capture_dir(Some("/no/such/dir/anywhere"), process), process);
        assert_eq!(capture_dir(Some(""), process), process);
    }

    /// DEF-027: which paths are an agent's worktree, without touching the disk.
    #[test]
    fn agent_worktree_paths_are_told_by_name() {
        let root = Path::new("/repo");
        assert!(is_agent_worktree_path(
            Path::new("/repo/.claude/worktrees/agent-1/api"),
            root
        ));
        assert!(!is_agent_worktree_path(
            Path::new("/repo/.claude/worktrees/def-1"),
            root
        ));
        assert!(!is_agent_worktree_path(Path::new("/repo/api"), root));
        assert!(!is_agent_worktree_path(
            Path::new("/other/.claude/worktrees/agent-1"),
            root
        ));
    }

    /// FTR-056 R-2: a commit under a scope issued for an item's earlier code, or naming it, still
    /// names the item the scope covers.
    #[test]
    fn commit_verdict_accepts_an_earlier_code_of_the_scoped_item() {
        let item: crate::FeatureItem = serde_json::from_value(serde_json::json!({
            "code": "DEF-214", "aliases": ["FEAT-214"], "title": "t", "status": "Planned",
            "milestone": "MS-001", "created_at": "2026-10-21T00:00:00Z",
            "updated_at": "2026-10-21T00:00:00Z"
        }))
        .unwrap();
        let project = Project {
            id: "demo".into(),
            config: crate::ProjectConfig::default_for("demo"),
            features: vec![item],
            milestones: Vec::new(),
        };
        let on = "feat/DEF-214-agent-scopes";
        let facts = |msg: &str| RepoFacts {
            branch: Some(on.to_string()),
            default_branch: "main".into(),
            merging: false,
            has_commits: true,
            message: Some(msg.to_string()),
            setup_pending: false,
            staged: None,
            block_refresh: false,
        };
        let mut s = scope(Role::Build);
        s.item = "FEAT-214".into();
        s.branch = Some(on.to_string());
        let p = ProcessScope::Scoped(s);
        for refs in ["FEAT-214/R-5", "DEF-214/R-5"] {
            let v = commit_verdict_on(
                &p,
                &facts(&format!("x\n\nRefs: kanbanr:{refs}")),
                NOW,
                &project,
            );
            assert!(v.is_allowed(), "{refs}: {:?}", v.refusal);
        }
    }

    /// FEAT-214 R-5: a commit under a build scope lands only on its branch, names its item, and
    /// only while the scope is in force; a foreign trailer is refused.
    #[test]
    fn commit_verdict_scoped() {
        let s = scope(Role::Build);
        let p = ProcessScope::Scoped(s.clone());
        let facts = |branch: &str, msg: Option<&str>| RepoFacts {
            branch: Some(branch.to_string()),
            default_branch: "main".into(),
            merging: false,
            has_commits: true,
            message: msg.map(String::from),
            setup_pending: false,
            staged: None,
            block_refresh: false,
        };
        let on = "feat/FEAT-214-agent-scopes";
        assert!(commit_verdict(&p, &facts(on, None), NOW).is_allowed());
        assert!(
            commit_verdict(&p, &facts(on, Some("x\n\nRefs: kanbanr:FEAT-214/R-5")), NOW)
                .is_allowed()
        );
        let off = commit_verdict(&p, &facts("main", None), NOW)
            .refusal
            .unwrap();
        assert!(
            off.contains(
                "this commit is on main; this agent commits only on feat/FEAT-214-agent-scopes"
            ),
            "{off}"
        );
        let unnamed = commit_verdict(&p, &facts(on, Some("x\n\nRefs: kanbanr:FEAT-1")), NOW)
            .refusal
            .unwrap();
        assert!(unnamed.contains("must name FEAT-214"), "{unnamed}");
        let escaped = commit_verdict(&p, &facts(on, Some("[no-ref] chore")), NOW);
        assert!(!escaped.is_allowed(), "[no-ref] is refused under a scope");
        let foreign = commit_verdict(
            &p,
            &facts(
                on,
                Some(
                    "x\n\nRefs: kanbanr:FEAT-214\nAgent-Scope: SC-001 (build, by the agent for FEAT-214)",
                ),
            ),
            NOW,
        );
        assert!(foreign.refusal.unwrap().contains("another scope"));
        assert!(
            commit_verdict(&p, &facts(on, None), LATER)
                .refusal
                .unwrap()
                .contains("expired")
        );
        let mut revoked = s.clone();
        revoked.revoked_at = Some(NOW.into());
        assert!(
            commit_verdict(&ProcessScope::Scoped(revoked), &facts(on, None), NOW)
                .refusal
                .unwrap()
                .contains("revoked")
        );
        let refused = ProcessScope::Refused {
            why: "M3".into(),
            may_claim: true,
        };
        assert_eq!(
            commit_verdict(&refused, &facts(on, None), NOW)
                .refusal
                .as_deref(),
            Some("M3")
        );
        assert!(commit_verdict(&ProcessScope::Unscoped, &facts("main", None), NOW).is_allowed());
        assert!(
            push_verdict(&p)
                .refusal
                .unwrap()
                .contains("agents never push")
        );
        assert!(push_verdict(&ProcessScope::Unscoped).is_allowed());
    }

    /// FEAT-214 R-9: drift is the scope branch's commits made after the later of its item's last
    /// task change and the scope's issue; a revoked scope and a design scope have none.
    #[test]
    fn drift_counts_commits_after_last_task_change() {
        let dir = std::env::temp_dir().join(format!("kanbanr-scope-drift-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (board, repo) = (dir.join("board"), dir.join("repo"));
        std::fs::create_dir_all(&board).unwrap();
        std::fs::create_dir_all(&repo).unwrap();
        let store = Store::new(board);
        store
            .init_project("demo", crate::ProjectConfig::default_for("demo"))
            .unwrap();
        store
            .add_milestone("demo", "M", "", vec![], Some("M".into()))
            .unwrap();
        let f = store.add_feature("demo", "Cart", "", "M", None).unwrap();
        let list = store.add_todo_list("demo", &f.code, "w", None).unwrap();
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
                crate::models::TaskState::InProgress,
            )
            .unwrap();
        let changed = last_task_change(
            &store
                .load("demo")
                .unwrap()
                .feature(&f.code)
                .unwrap()
                .clone(),
        )
        .expect("the change is stamped");

        let at = |hours: i64| {
            (OffsetDateTime::parse(&changed, &Rfc3339).unwrap() + time::Duration::hours(hours))
                .format(&Rfc3339)
                .unwrap()
        };
        let git = |date: &str, args: &[&str]| {
            let out = std::process::Command::new("git")
                .args(args)
                .current_dir(&repo)
                .env("GIT_AUTHOR_NAME", "T")
                .env("GIT_AUTHOR_EMAIL", "t@x")
                .env("GIT_COMMITTER_NAME", "T")
                .env("GIT_COMMITTER_EMAIL", "t@x")
                .env("GIT_COMMITTER_DATE", date)
                .env("GIT_AUTHOR_DATE", date)
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "{}",
                String::from_utf8_lossy(&out.stderr)
            );
        };
        git(&at(-3), &["init", "-q", "-b", "main"]);
        git(&at(-3), &["commit", "-q", "--allow-empty", "-m", "base"]);
        let base = coderepo::rev_parse(&repo, "main").unwrap();
        git(&at(-3), &["switch", "-q", "-c", "feat/FEAT-001-cart"]);
        git(
            &at(-1),
            &[
                "commit",
                "-q",
                "--allow-empty",
                "-m",
                "before the task changed",
            ],
        );
        git(
            &at(1),
            &[
                "commit",
                "-q",
                "--allow-empty",
                "-m",
                "after the task changed",
            ],
        );

        let mut s = scope(Role::Build);
        s.project = "demo".into();
        s.item = f.code.clone();
        s.branch = Some("feat/FEAT-001-cart".into());
        s.base = Some(base);
        s.issued_at = at(-2);
        let mut design = scope(Role::Design);
        design.id = "SC-008".into();
        design.item = f.code.clone();
        save(&store, "demo", &[s.clone(), design]).unwrap();

        let found = drift(&store, "demo", &repo, NOW).unwrap();
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(
            found[0].since, changed,
            "since the task changed, after the issue"
        );
        let subjects: Vec<&str> = found[0]
            .commits
            .iter()
            .map(|c| c.subject.as_str())
            .collect();
        assert_eq!(subjects, ["after the task changed"]);
        let line = found[0].line();
        assert!(
            line.starts_with(
                "FEAT-001: 1 commit(s) on feat/FEAT-001-cart since its tasks last changed at"
            ),
            "{line}"
        );
        assert!(
            line.contains("(agent scope SC-007)") && line.contains("after the task changed"),
            "{line}"
        );
        let issues = drift_issues(&store, "demo", &repo, NOW);
        assert!(issues.iter().any(|i| i.message == line), "{issues:?}");

        // Issued after both commits: nothing is ahead of it.
        s.issued_at = at(2);
        save(&store, "demo", std::slice::from_ref(&s)).unwrap();
        assert!(drift(&store, "demo", &repo, NOW).unwrap().is_empty());
        // Revoked: its work is the coordinator's to look at, not drift.
        s.issued_at = at(-2);
        s.revoked_at = Some(NOW.into());
        save(&store, "demo", &[s]).unwrap();
        assert!(drift(&store, "demo", &repo, NOW).unwrap().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// DEF-063 R-1, R-2, R-3: a catch-up merge, and what it brings in, is not agent work ahead of
    /// the board; a commit of the agent's own after it is.
    #[test]
    fn a_catch_up_merge_is_not_agent_work_ahead_of_the_board() {
        let dir =
            std::env::temp_dir().join(format!("kanbanr-scope-catchup-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (board, repo) = (dir.join("board"), dir.join("repo"));
        std::fs::create_dir_all(&board).unwrap();
        std::fs::create_dir_all(&repo).unwrap();
        let store = Store::new(board);
        store
            .init_project("demo", crate::ProjectConfig::default_for("demo"))
            .unwrap();
        store
            .add_milestone("demo", "M", "", vec![], Some("M".into()))
            .unwrap();
        let f = store.add_feature("demo", "Cart", "", "M", None).unwrap();
        let list = store.add_todo_list("demo", &f.code, "w", None).unwrap();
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
                crate::models::TaskState::InProgress,
            )
            .unwrap();
        let changed = last_task_change(store.load("demo").unwrap().feature(&f.code).unwrap())
            .expect("the change is stamped");
        let at = |hours: i64| {
            (OffsetDateTime::parse(&changed, &Rfc3339).unwrap() + time::Duration::hours(hours))
                .format(&Rfc3339)
                .unwrap()
        };
        let git = |date: &str, args: &[&str]| {
            let out = std::process::Command::new("git")
                .args(args)
                .current_dir(&repo)
                .env("GIT_AUTHOR_NAME", "T")
                .env("GIT_AUTHOR_EMAIL", "t@x")
                .env("GIT_COMMITTER_NAME", "T")
                .env("GIT_COMMITTER_EMAIL", "t@x")
                .env("GIT_COMMITTER_DATE", date)
                .env("GIT_AUTHOR_DATE", date)
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "{}",
                String::from_utf8_lossy(&out.stderr)
            );
        };
        git(&at(-3), &["init", "-q", "-b", "main"]);
        git(&at(-3), &["commit", "-q", "--allow-empty", "-m", "base"]);
        git(&at(-3), &["branch", "sprint/SP-001", "main"]);
        git(&at(-3), &["switch", "-q", "-c", "feat/FEAT-001-cart"]);
        git(&at(-1), &["commit", "-q", "--allow-empty", "-m", "before"]);
        let base = coderepo::rev_parse(&repo, "feat/FEAT-001-cart").unwrap();
        git(&at(1), &["switch", "-q", "sprint/SP-001"]);
        git(
            &at(1),
            &["commit", "-q", "--allow-empty", "-m", "sprint one"],
        );
        git(
            &at(1),
            &["commit", "-q", "--allow-empty", "-m", "sprint two"],
        );
        git(&at(1), &["switch", "-q", "feat/FEAT-001-cart"]);
        git(
            &at(1),
            &[
                "merge",
                "-q",
                "--no-ff",
                "-m",
                "Merge sprint/SP-001 into feat/FEAT-001-cart\n\nRefs: kanbanr:FEAT-001",
                "sprint/SP-001",
            ],
        );

        let mut s = scope(Role::Build);
        s.project = "demo".into();
        s.item = f.code.clone();
        s.branch = Some("feat/FEAT-001-cart".into());
        s.base = Some(base);
        s.issued_at = at(-2);
        save(&store, "demo", std::slice::from_ref(&s)).unwrap();

        assert!(drift(&store, "demo", &repo, NOW).unwrap().is_empty());
        let issues = drift_issues(&store, "demo", &repo, NOW);
        assert!(
            issues.iter().all(|i| !i.message.contains("commit(s)")),
            "{issues:?}"
        );

        git(
            &at(2),
            &["commit", "-q", "--allow-empty", "-m", "after the catch-up"],
        );
        let found = drift(&store, "demo", &repo, NOW).unwrap();
        assert_eq!(found.len(), 1, "{found:?}");
        let subjects: Vec<&str> = found[0]
            .commits
            .iter()
            .map(|c| c.subject.as_str())
            .collect();
        assert_eq!(subjects, ["after the catch-up"]);
        assert!(
            found[0].line().starts_with(
                "FEAT-001: 1 commit(s) on feat/FEAT-001-cart since its tasks last changed at"
            ),
            "{}",
            found[0].line()
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The trailer is added once and joins a trailer block.
    #[test]
    fn trailer_joins_the_trailer_block_once() {
        let s = scope(Role::Build);
        let t = trailer(&s);
        assert_eq!(t, "Agent-Scope: SC-007 (build, by the agent for FEAT-214)");
        assert_eq!(
            with_trailer("update task T1", &s),
            format!("update task T1\n\n{t}\n")
        );
        let code = with_trailer("work\n\nRefs: kanbanr:FEAT-214\n", &s);
        assert_eq!(code, format!("work\n\nRefs: kanbanr:FEAT-214\n{t}\n"));
        assert_eq!(with_trailer(&code, &s), code, "idempotent");
        assert_eq!(trailer_scope(&code), Some("SC-007"));
        let (kept, dropped) = retain_permitted(
            &s,
            vec![
                json!({"op": "test.state", "feature": "FEAT-214"}),
                json!({"op": "test.state", "feature": "FEAT-1"}),
            ],
        );
        assert_eq!((kept.len(), dropped), (1, 1));
        assert_eq!(
            s.by_agent().to_string(),
            "by the agent for FEAT-214 (SC-007)"
        );
    }

    // ---- DEF-051: the agent branch ------------------------------------------------------

    /// A board, a repository on `main` and an unclaimed build scope on `feat/FEAT-001-cart`.
    fn agent_fixture(name: &str) -> (PathBuf, Store, PathBuf) {
        let dir =
            std::env::temp_dir().join(format!("kanbanr-def051-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (board, repo) = (dir.join("board"), dir.join("repo"));
        std::fs::create_dir_all(&board).unwrap();
        std::fs::create_dir_all(&repo).unwrap();
        for args in [
            &["init", "-q", "--initial-branch=main"][..],
            &["config", "user.email", "t@example.com"],
            &["config", "user.name", "T"],
            &["config", "commit.gpgsign", "false"],
            &["commit", "-q", "--allow-empty", "-m", "base"],
            &["branch", "feat/FEAT-001-cart"],
        ] {
            coderepo::git(&repo, args).unwrap();
        }
        let store = Store::new(board);
        store
            .init_project("demo", crate::ProjectConfig::default_for("demo"))
            .unwrap();
        let mut sc = scope(Role::Build);
        sc.project = "demo".into();
        sc.item = "FEAT-001".into();
        sc.branch = Some("feat/FEAT-001-cart".into());
        sc.worktree = None;
        sc.claimed_at = None;
        sc.expires_at = "2099-01-01T00:00:00Z".into();
        save(&store, "demo", &[sc]).unwrap();
        (dir, store, repo)
    }

    /// Make a linked worktree on a new branch `branch` and claim the scope from it.
    fn claim_from(store: &Store, repo: &Path, dir: &Path, branch: &str) -> Scope {
        let wt_path = dir.join("wt");
        coderepo::git(
            repo,
            &[
                "worktree",
                "add",
                "-q",
                "-b",
                branch,
                wt_path.to_str().unwrap(),
            ],
        )
        .unwrap();
        let facts = coderepo::worktree_facts(&wt_path).unwrap();
        claim(store, "demo", "SC-007", &facts, NOW).unwrap()
    }

    /// DEF-051 R-2: claim records the branch it switched off only when Claude Code made it.
    #[test]
    fn claim_records_the_agent_branch_only_for_a_worktree_agent_name() {
        let (dir, store, repo) = agent_fixture("claim-records");
        let s = claim_from(&store, &repo, &dir, "worktree-agent-a1");
        assert_eq!(s.agent_branch.as_deref(), Some("worktree-agent-a1"));
        assert_eq!(
            load(&store, "demo").unwrap()[0].agent_branch,
            s.agent_branch
        );
        let _ = std::fs::remove_dir_all(&dir);

        let (dir, store, repo) = agent_fixture("claim-other-name");
        let s = claim_from(&store, &repo, &dir, "my-own-branch");
        assert_eq!(s.agent_branch, None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// DEF-051 R-2: revoke deletes the recorded agent branch once it is merged and free.
    #[test]
    fn revoking_a_scope_deletes_its_merged_agent_branch() {
        let (dir, store, repo) = agent_fixture("revoke-deletes");
        let s = claim_from(&store, &repo, &dir, "worktree-agent-a1");
        // the worktree now holds the item branch; the agent branch is free and merged into main
        let revoked = revoke(&store, "demo", "SC-007", "me", "done", NOW).unwrap();
        assert_eq!(revoked.agent_branch, s.agent_branch);
        assert_eq!(
            delete_agent_branch(&revoked, &repo, "main").as_deref(),
            Some("worktree-agent-a1")
        );
        assert!(!coderepo::branch_exists(&repo, "worktree-agent-a1"));
        // nothing recorded: nothing deleted
        assert_eq!(
            delete_agent_branch(&scope(Role::Build), &repo, "main"),
            None
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// DEF-051 R-2: an agent branch with work main lacks is kept.
    #[test]
    fn revoking_a_scope_keeps_an_unmerged_agent_branch() {
        let (dir, store, repo) = agent_fixture("revoke-keeps");
        claim_from(&store, &repo, &dir, "worktree-agent-a1");
        coderepo::git(&repo, &["switch", "-q", "worktree-agent-a1"]).unwrap();
        coderepo::git(
            &repo,
            &["commit", "-q", "--allow-empty", "-m", "agent work"],
        )
        .unwrap();
        coderepo::git(&repo, &["switch", "-q", "main"]).unwrap();
        let revoked = revoke(&store, "demo", "SC-007", "me", "done", NOW).unwrap();
        assert_eq!(delete_agent_branch(&revoked, &repo, "main"), None);
        assert!(coderepo::branch_exists(&repo, "worktree-agent-a1"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    // ---- FTR-060: task scopes -----------------------------------------------------------

    /// A board under the temp dir (L-41) with FEAT-001 "Cart" at the build stage holding `tasks`
    /// in TL-001, and a repository on `main` whose item branch `feat/FEAT-001-cart` is one commit
    /// ahead of it.
    fn task_fixture(name: &str, tasks: Vec<crate::models::Task>) -> (PathBuf, Store, PathBuf) {
        let dir =
            std::env::temp_dir().join(format!("kanbanr-ftr060-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (board, repo) = (dir.join("board"), dir.join("repo"));
        std::fs::create_dir_all(&board).unwrap();
        std::fs::create_dir_all(&repo).unwrap();
        assert!(
            // path-compare: ok, the L-41 guard: the scratch folder is built from the same unresolved temp_dir()
            board.starts_with(std::env::temp_dir()),
            "the test's own board"
        );
        for args in [
            &["init", "-q", "--initial-branch=main"][..],
            &["config", "user.email", "t@example.com"],
            &["config", "user.name", "T"],
            &["config", "commit.gpgsign", "false"],
            &["commit", "-q", "--allow-empty", "-m", "base"],
            &["switch", "-q", "-c", "feat/FEAT-001-cart"],
            &["commit", "-q", "--allow-empty", "-m", "cart work"],
            &["switch", "-q", "main"],
        ] {
            coderepo::git(&repo, args).unwrap();
        }
        let store = Store::new(board);
        let config = crate::ProjectConfig::default_for("demo");
        let build = config
            .role_status(crate::config::Role::Build)
            .expect("a build stage");
        store.init_project("demo", config).unwrap();
        store
            .add_milestone("demo", "M", "", vec![], Some("M".into()))
            .unwrap();
        let mut f = store
            .add_feature("demo", "Cart", "", "M", Some("FEAT-001".into()))
            .unwrap();
        // Remove the item's files at its first status, then write it at the build stage.
        fn remove_item_files(dir: &Path, code: &str) {
            for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
                let p = e.path();
                if p.is_dir() {
                    remove_item_files(&p, code);
                } else if p.file_stem().is_some_and(|s| s.to_string_lossy() == code) {
                    let _ = std::fs::remove_file(&p);
                }
            }
        }
        remove_item_files(&store.features_dir("demo"), &f.code);
        f.status = build;
        f.todo_lists = vec![crate::models::TodoList {
            code: "TL-001".into(),
            description: String::new(),
            tasks,
            created_at: crate::now_rfc3339(),
            extra: Default::default(),
        }];
        store.persist_feature_for_test("demo", &f).unwrap();
        (dir, store, repo)
    }

    fn task(
        key: &str,
        state: crate::models::TaskState,
        deps: &[&str],
        writes: &[&str],
    ) -> crate::models::Task {
        crate::models::Task {
            key: key.into(),
            text: format!("task {key}"),
            state,
            changed_at: None,
            depends_on: deps.iter().map(|d| d.to_string()).collect(),
            writes: writes.iter().map(|w| w.to_string()).collect(),
            reads: vec![],
            estimate_h: None,
            extra: Default::default(),
        }
    }

    fn issue_req(task: Option<&str>) -> IssueRequest {
        IssueRequest {
            role: Role::Build,
            item: "FEAT-001".into(),
            task: task.map(String::from),
            hours: None,
            note: String::new(),
            worktree: None,
            hooks_ready: true,
            claude_hooks_ready: true,
        }
    }

    /// FTR-060 R-5: a task scope records its task and works on its own branch,
    /// `<item-branch>--tl-001-t2`, made from the item branch's tip; `item_branch` never takes a
    /// task branch for the item's.
    #[test]
    fn a_task_scope_records_its_task_on_its_own_branch() {
        use crate::models::TaskState::NotStarted as Open;
        assert_eq!(
            crate::scm::task_branch_for("feat/FTR-060-tasks-carry", "TL-001", "T3"),
            "feat/FTR-060-tasks-carry--tl-001-t3"
        );
        assert_eq!(
            crate::scm::task_of_branch("feat/FTR-060-tasks-carry--tl-001-t3"),
            Some(("TL-001".to_string(), "T3".to_string()))
        );
        for not_a_task in [
            "feat/FTR-060-tasks-carry",
            "feat/FTR-060-tasks-carry--notes",
            "feat/x--tl-1-3",
            "--tl-001-t3",
        ] {
            assert_eq!(crate::scm::task_of_branch(not_a_task), None, "{not_a_task}");
        }

        let (dir, store, repo) = task_fixture(
            "records",
            vec![
                task("T1", Open, &[], &["src/a.rs"]),
                task("T2", Open, &[], &["src/b.rs"]),
            ],
        );
        let now = crate::now_rfc3339();
        let issued = issue(
            &store,
            "demo",
            &issue_req(Some("T2")),
            "me",
            Some(&repo),
            &now,
        )
        .unwrap();
        let s = &issued.scope.scope;
        assert_eq!(s.task.as_deref(), Some("TL-001/T2"));
        assert_eq!(s.branch.as_deref(), Some("feat/FEAT-001-cart--tl-001-t2"));
        assert!(issued.branch_created);
        assert_eq!(
            coderepo::rev_parse(&repo, "feat/FEAT-001-cart--tl-001-t2").unwrap(),
            coderepo::rev_parse(&repo, "feat/FEAT-001-cart").unwrap(),
            "made from the item branch's tip"
        );
        assert_eq!(
            s.base,
            coderepo::rev_parse(&repo, "feat/FEAT-001-cart").ok()
        );
        // Recorded on the board, and in the view the routes answer with.
        assert_eq!(
            load(&store, "demo").unwrap()[0].task.as_deref(),
            Some("TL-001/T2")
        );
        let view = serde_json::to_value(&issued.scope).unwrap();
        assert_eq!(view["task"], "TL-001/T2");
        // The brief names the task, its files and its branch.
        for want in [
            "This scope covers one task of FEAT-001, TL-001/T2: task T2",
            "Its files: `src/b.rs`.",
            "Its branch: feat/FEAT-001-cart--tl-001-t2.",
            "`kanbanr task state FEAT-001 TL-001 T2 <state>`",
            "| Code | commits on feat/FEAT-001-cart--tl-001-t2, each naming FEAT-001",
        ] {
            assert!(
                issued.brief.contains(want),
                "the brief says {want:?}:\n{}",
                issued.brief
            );
        }
        // The task the graph reads it from is the scope's.
        let graph = crate::taskgraph::TaskGraph::build(&store, "demo", None).unwrap();
        assert_eq!(
            graph.nodes["demo:FEAT-001/TL-001/T2"].scope.as_deref(),
            Some(s.id.as_str())
        );
        assert_eq!(graph.nodes["demo:FEAT-001/TL-001/T1"].scope, None);

        // With only a task branch left, the item's branch is made afresh, never the task's.
        coderepo::git(&repo, &["branch", "-D", "feat/FEAT-001-cart"]).unwrap();
        let project = store.load_meta("demo").unwrap();
        let item = project.feature("FEAT-001").unwrap().clone();
        assert_eq!(
            item_branch(&store, &project, &item, &repo).unwrap(),
            ("feat/FEAT-001-cart".to_string(), true)
        );
        // A key in no list, and a list that does not exist, are named.
        assert!(matches!(
            resolve_task(&item, "T9"),
            Err(CoreError::TaskNotFound(k, _)) if k == "T9"
        ));
        assert!(matches!(
            resolve_task(&item, "TL-002/T1"),
            Err(CoreError::TodoListNotFound(..))
        ));
        assert_eq!(
            resolve_task(&item, "TL-001/T1").unwrap(),
            ("TL-001".to_string(), "T1".to_string())
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// FTR-060 R-5: a task scope allows its own task's state, and refuses another task's —
    /// through the route and in a batch — naming the task.
    #[test]
    fn a_task_scope_allows_only_its_own_task_state() {
        let s = Scope {
            task: Some("TL-001/T3".into()),
            ..scope(Role::Build)
        };
        let put = |key: &str| {
            requested(
                "PUT",
                &format!("/projects/kanbanr/features/FEAT-214/todos/TL-001/tasks/{key}"),
                Some(&json!({"state": "InProgress"})),
            )
        };
        assert_eq!(put("T3")[0].task.as_deref(), Some("TL-001/T3"));
        assert!(check(&s, &put("T3"), NOW).is_ok());
        let other = check(&s, &put("T2"), NOW).unwrap_err();
        assert!(
            other
                .0
                .starts_with("refused by agent scope SC-007 (build, FEAT-214)"),
            "{other}"
        );
        assert!(
            other.0.contains(
                "`task.state` is on FEAT-214 TL-001/T2; this scope covers FEAT-214 TL-001/T3 only."
            ),
            "{other}"
        );
        let batch = |key: &str| {
            requested(
                "POST",
                "/projects/kanbanr/batch",
                Some(&json!({"operations": [
                    {"op": "task.state", "feature": "FEAT-214", "todo": "TL-001", "key": key, "state": "Completed"},
                    {"op": "test.state", "feature": "FEAT-214", "requirement": "R-1", "test": "x", "state": "green"},
                ]})),
            )
        };
        assert!(check(&s, &batch("T3"), NOW).is_ok(), "its task and a test");
        let smuggled = check(&s, &batch("T1"), NOW).unwrap_err();
        assert!(
            smuggled.0.contains("is on FEAT-214 TL-001/T1"),
            "{smuggled}"
        );
        // An item-wide scope still records any of its item's tasks.
        assert!(check(&scope(Role::Build), &put("T2"), NOW).is_ok());
        // What it may do names the task.
        let refused = check(
            &s,
            &requested("POST", "/projects/kanbanr/features/FEAT-214/move", None),
            NOW,
        )
        .unwrap_err();
        assert!(
            refused
                .0
                .contains("Under this scope you may: `kanbanr task state FEAT-214 TL-001 T3 …`"),
            "{refused}"
        );
    }

    /// FTR-060 R-5: a task scope is refused while its task waits on another, while a live task
    /// scope writes its files or works it, while an item-wide build scope holds the item, and for
    /// a Completed task; an item-wide scope is refused while a task scope lives.
    #[test]
    fn a_task_scope_is_refused_while_its_task_waits_or_conflicts() {
        use crate::models::TaskState::{Completed as Done, NotStarted as Open};
        let (dir, store, repo) = task_fixture(
            "refused",
            vec![
                task("T1", Open, &[], &["src/a.rs"]),
                task("T2", Open, &["T1"], &["src/b.rs"]),
                task("T3", Open, &[], &["src/"]),
                task("T4", Done, &[], &["src/d.rs"]),
                task("T5", Open, &[], &["docs/x.md", "CHANGELOG.md"]),
                task("T6", Open, &[], &["CHANGELOG.md"]),
            ],
        );
        let now = crate::now_rfc3339();
        let go = |t: Option<&str>| issue(&store, "demo", &issue_req(t), "me", Some(&repo), &now);
        let refused = |t: Option<&str>| match go(t) {
            Err(CoreError::Unsupported(why)) => why,
            other => panic!("{t:?} was not refused: {other:?}"),
        };

        let why = refused(Some("T2"));
        assert!(
            why.contains("FEAT-001 TL-001/T2 waits on FEAT-001/TL-001/T1"),
            "{why}"
        );
        let why = refused(Some("T4"));
        assert!(why.contains("FEAT-001 TL-001/T4 is Completed"), "{why}");
        assert!(
            load(&store, "demo").unwrap().is_empty(),
            "a refusal records nothing"
        );
        assert!(
            !coderepo::branch_exists(&repo, "feat/FEAT-001-cart--tl-001-t2"),
            "nor makes a branch"
        );

        let first = go(Some("T1")).unwrap().scope.scope;
        let why = refused(Some("T3"));
        assert!(
            why.contains(&format!(
                "FEAT-001 TL-001/T3 writes src/a.rs, which FEAT-001/TL-001/T1 is writing under agent scope {}",
                first.id
            )),
            "{why}"
        );
        let why = refused(Some("TL-001/T1"));
        assert!(
            why.contains(&format!("is already worked under agent scope {}", first.id)),
            "{why}"
        );
        // An append-only file never conflicts.
        go(Some("T5")).unwrap();
        go(Some("T6")).unwrap();
        // The whole item, while a task scope lives.
        let why = refused(None);
        assert!(
            why.contains("a scope for the whole item is refused; revoke the task scopes first"),
            "{why}"
        );

        for s in load(&store, "demo").unwrap() {
            revoke(&store, "demo", &s.id, "me", "done", &now).unwrap();
        }
        let whole = go(None).unwrap().scope.scope;
        assert_eq!(whole.task, None);
        assert_eq!(whole.branch.as_deref(), Some("feat/FEAT-001-cart"));
        let why = refused(Some("T3"));
        assert!(
            why.contains(&format!(
                "agent scope {} is live for the whole of FEAT-001",
                whole.id
            )),
            "{why}"
        );
        // A design scope covers no task.
        let design = issue(
            &store,
            "demo",
            &IssueRequest {
                role: Role::Design,
                ..issue_req(Some("T3"))
            },
            "me",
            Some(&repo),
            &now,
        );
        assert!(
            matches!(design, Err(CoreError::Unsupported(_))),
            "{design:?}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// DEF-051 compat: `agent_branch` and a key a newer kanbanr wrote survive a rewrite.
    #[test]
    fn an_older_scopes_file_keeps_agent_branch_through_a_rewrite() {
        let (dir, store, _repo) = agent_fixture("compat");
        let mut raw = std::fs::read_to_string(path(&store, "demo")).unwrap();
        raw.push_str("  agent_branch: worktree-agent-zz\n  from_the_future: 1\n");
        std::fs::write(path(&store, "demo"), raw).unwrap();
        let scopes = load(&store, "demo").unwrap();
        assert_eq!(scopes[0].agent_branch.as_deref(), Some("worktree-agent-zz"));
        save(&store, "demo", &scopes).unwrap();
        let again = std::fs::read_to_string(path(&store, "demo")).unwrap();
        assert!(again.contains("agent_branch: worktree-agent-zz"), "{again}");
        assert!(again.contains("from_the_future"), "{again}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// FTR-060 R-6: a task's commits are found by its scope's trailer and by a `Refs:` naming it;
    /// the paths they touched outside its files are undeclared, its files no commit touched are
    /// untouched once it is Completed, and a merge commit is never counted.
    #[test]
    fn a_tasks_undeclared_and_untouched_files_are_named() {
        use crate::models::TaskState::{Completed, InProgress, NotStarted};
        let (dir, store, repo) = task_fixture(
            "footprints",
            vec![
                task("T1", Completed, &[], &["src/a.rs", "src/c.rs"]),
                task("T2", NotStarted, &[], &["src/b.rs"]),
                task("T3", InProgress, &[], &["docs/"]),
                task("T4", NotStarted, &[], &[]),
            ],
        );
        let now = crate::now_rfc3339();
        let issued = issue(
            &store,
            "demo",
            &issue_req(Some("T2")),
            "me",
            Some(&repo),
            &now,
        )
        .unwrap();
        let sc = issued.scope.scope.id.clone();
        let write = |file: &str| {
            let p = repo.join(file);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(&p, format!("{file}\n")).unwrap();
            coderepo::git(&repo, &["add", file]).unwrap();
        };
        let commit = |msg: &str| {
            coderepo::git(&repo, &["commit", "-q", "-m", msg]).unwrap();
        };
        // T1 by `Refs:` on the item branch: a.rs is its own, x.rs is not; c.rs never touched.
        coderepo::git(&repo, &["switch", "-q", "feat/FEAT-001-cart"]).unwrap();
        write("src/a.rs");
        write("src/x.rs");
        commit("t1 work\n\nRefs: kanbanr:FEAT-001/TL-001/T1");
        // A merge naming T1 brings in z.rs: the merge is not T1's commit, nor is the side one.
        coderepo::git(&repo, &["switch", "-q", "-c", "side", "main"]).unwrap();
        write("src/z.rs");
        commit("side work");
        coderepo::git(&repo, &["switch", "-q", "feat/FEAT-001-cart"]).unwrap();
        coderepo::git(
            &repo,
            &[
                "merge",
                "-q",
                "--no-ff",
                "side",
                "-m",
                "merge\n\nRefs: kanbanr:FEAT-001/TL-001/T1",
            ],
        )
        .unwrap();
        // T3 by `Refs:`, inside its folder: no drift, and it is not Completed.
        write("docs/guide.md");
        commit("t3 work\n\nRefs: kanbanr:FEAT-001/TL-001/T3");
        // T2 by its scope's trailer on its task branch: b.rs is its own, y.rs is not.
        coderepo::git(&repo, &["switch", "-q", "feat/FEAT-001-cart--tl-001-t2"]).unwrap();
        write("src/b.rs");
        write("src/y.rs");
        commit(&format!(
            "t2 work\n\nAgent-Scope: {sc} (build, by the agent for FEAT-001)"
        ));
        coderepo::git(&repo, &["switch", "-q", "main"]).unwrap();

        let found = footprints(&store, "demo", &repo).unwrap();
        let by_task = |t: &str| found.iter().find(|f| f.task == t).cloned();
        let t1 = by_task("TL-001/T1").expect("T1 drifted");
        assert_eq!(t1.undeclared, ["src/x.rs"]);
        assert_eq!(t1.untouched, ["src/c.rs"]);
        assert_eq!(t1.commits.len(), 1, "the merge is not counted: {t1:?}");
        assert_eq!(t1.scope, None);
        assert_eq!(
            t1.lines(),
            [
                "FEAT-001/TL-001/T1 touched src/x.rs, not in its files",
                "FEAT-001/TL-001/T1 is Completed and never touched src/c.rs",
            ]
        );
        let t2 = by_task("TL-001/T2").expect("T2 drifted");
        assert_eq!(t2.undeclared, ["src/y.rs"]);
        assert!(t2.untouched.is_empty(), "untouched only once Completed");
        assert_eq!(t2.scope.as_deref(), Some(sc.as_str()));
        assert!(by_task("TL-001/T3").is_none(), "{found:?}");
        assert!(by_task("TL-001/T4").is_none(), "{found:?}");
        assert_eq!(found.len(), 2, "{found:?}");

        // Each is a warning in `git doctor`'s drift issues.
        let issues = drift_issues(&store, "demo", &repo, &now);
        for f in &found {
            assert!(issues.iter().any(|i| i.message == f.line()), "{issues:?}");
        }

        // A task with commits and no files: every path is undeclared.
        coderepo::git(&repo, &["switch", "-q", "feat/FEAT-001-cart"]).unwrap();
        write("src/w.rs");
        commit("t4 work\n\nRefs: kanbanr:FEAT-001/TL-001/T4");
        let found = footprints(&store, "demo", &repo).unwrap();
        let t4 = found.iter().find(|f| f.task == "TL-001/T4").unwrap();
        assert_eq!(t4.undeclared, ["src/w.rs"]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
