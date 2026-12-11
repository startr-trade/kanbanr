//! YAML-backed store. Loads/saves projects and implements all mutating operations.
//! The CLI calls the mutating methods; the server only reads.

use crate::config::ProjectConfig;
use crate::docs::{DocFile, DocFolder, FOLDER_META, FolderMeta};
use crate::error::{CoreError, Result};
use crate::models::{FeatureItem, IndexEntry, Milestone, Task, TaskState, TodoList};
use crate::{docs, now_rfc3339, validate};
use serde::Serialize;
use serde::de::DeserializeOwned;
use std::path::{Path, PathBuf};

/// A fully-loaded project (config + all entities).
#[derive(Debug, Clone, Serialize, serde::Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Project {
    pub id: String,
    pub config: ProjectConfig,
    pub features: Vec<FeatureItem>,
    pub milestones: Vec<Milestone>,
}

impl Project {
    /// The item `code` names: its current code, else one of its earlier codes (FTR-056).
    pub fn feature(&self, code: &str) -> Result<&FeatureItem> {
        crate::aliases::find(self, code).ok_or_else(|| CoreError::FeatureNotFound(code.to_string()))
    }
    /// The same rule as `feature`: current code first, then aliases.
    pub(crate) fn feature_mut(&mut self, code: &str) -> Result<&mut FeatureItem> {
        let i = self
            .features
            .iter()
            .position(|f| f.code == code)
            .or_else(|| {
                self.features
                    .iter()
                    .position(|f| f.aliases.iter().any(|a| a == code))
            })
            .ok_or_else(|| CoreError::FeatureNotFound(code.to_string()))?;
        Ok(&mut self.features[i])
    }
    pub fn milestone(&self, code: &str) -> Result<&Milestone> {
        self.milestones
            .iter()
            .find(|m| m.code == code)
            .ok_or_else(|| CoreError::MilestoneNotFound(code.to_string()))
    }
}

/// What [`Store::apply_ops`] leaves for its caller to write: the per-op results, the project as
/// applied, and what to flush.
struct Applied {
    out: Vec<serde_json::Value>,
    project: Project,
    pending: Pending,
    deferred: Vec<DeferredDoc>,
}

/// The onboarding import's part of a bundle apply (FTR-131): the project's releases, which a
/// `release.record` adds to, and the one time the import is recorded at.
pub(crate) struct OnboardingApply<'a> {
    pub(crate) releases: &'a mut Vec<crate::releases::Release>,
    pub(crate) now: String,
}

/// Deferred-write tracker. A single op (or a whole `apply_batch`) loads the project **once**,
/// mutates it in memory, and records here which entities to (re)write and which stale feature
/// files to drop; `Store::flush` then performs the minimal set of disk writes. This replaces the
/// old reload-and-persist-per-mutation pattern (a K-op batch used to mean K+ full project loads).
#[derive(Default)]
pub(crate) struct Pending {
    /// Feature codes whose current in-memory state must be written.
    pub(crate) persist_features: std::collections::BTreeSet<String>,
    /// Stale on-disk feature locations `(status, code)` to remove (left by a move/rename).
    remove_features: std::collections::BTreeSet<(String, String)>,
    /// Milestone codes to (re)write.
    persist_milestones: std::collections::BTreeSet<String>,
    /// Spec pins to keep (FTR-023), by path: the normalised text a sign-off covered. Written
    /// before the feature files so a sign-off never points at text that wasn't kept.
    pins: std::collections::BTreeMap<PathBuf, String>,
    /// The timed rows a batch's `test.state` ops carried (FTR-058): kept as one `timings/` run
    /// file, written before the feature files.
    timings: Vec<crate::timings::TimingRow>,
    /// The project revision of that run: the first timed op's `checked_rev`.
    timings_rev: Option<String>,
    /// Task state changes to keep in the task log (FTR-061), appended after the item files.
    task_events: Vec<crate::tasklog::TaskEvent>,
}

/// What a task records besides its text and state (FTR-060), for [`Store::add_task`] and
/// [`Store::edit_task`]. `None` leaves a field as it is; `Some(vec![])` and `Some(None)` clear it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TaskFields {
    /// The tasks it waits on: `T3`, `TL-002/T3`, `CODE/TL-001/T3` or `project:CODE/TL-001/T3`.
    pub depends_on: Option<Vec<String>>,
    /// The files it writes: repository-relative, `/`-separated; a folder ends in `/`.
    pub writes: Option<Vec<String>>,
    /// The files it only reads, in the same form.
    pub reads: Option<Vec<String>>,
    /// Its estimate in agent-hours, more than 0.
    pub estimate_h: Option<Option<f64>>,
    /// Its text (edit only; on add the text is its own argument).
    pub text: Option<String>,
}

impl TaskFields {
    /// Check each field set and write it onto `task`, of item `code`, list `todo`, in `project`.
    /// Refs are normalised, paths and the estimate checked; whether a ref resolves is the task
    /// graph's question ([`Store::check_task_refs`]).
    fn apply(&self, task: &mut Task, project: &str, code: &str, todo: &str) -> Result<()> {
        if let Some(text) = &self.text {
            task.text = text.clone();
        }
        if let Some(refs) = &self.depends_on {
            task.depends_on = normalise_task_refs(refs, project, code, todo)?;
        }
        if let Some(paths) = &self.writes {
            task.writes = validate_paths(paths)?;
        }
        if let Some(paths) = &self.reads {
            task.reads = validate_paths(paths)?;
        }
        if let Some(estimate) = self.estimate_h {
            if let Some(h) = estimate
                && !(h.is_finite() && h > 0.0)
            {
                return Err(CoreError::Unsupported(format!(
                    "estimate {h}: an estimate is a number of agent-hours more than 0"
                )));
            }
            task.estimate_h = estimate;
        }
        Ok(())
    }
}

/// A task's refs as stored (FTR-060): trimmed; `T3` and `TL-002/T3` as given; another item's as
/// `CODE/TL-001/T3`, or `project:CODE/TL-001/T3` for another project; duplicates dropped, order
/// kept. A ref no form reads (such as `CODE/T3`, a requirement in the `Refs:` grammar) is refused.
fn normalise_task_refs(
    refs: &[String],
    project: &str,
    code: &str,
    todo: &str,
) -> Result<Vec<String>> {
    let mut out: Vec<String> = Vec::new();
    for r in refs {
        let r = r.trim();
        let Some((p, c, l, k)) = crate::taskgraph::parse_task_ref(r, project, code, todo) else {
            return Err(CoreError::UnknownDependency(format!(
                "{r}: a task is named T3, TL-002/T3, CODE/TL-001/T3 or project:CODE/TL-001/T3"
            )));
        };
        let stored = if p == project && c == code && r.split('/').count() <= 2 {
            r.to_string()
        } else {
            let list = l.unwrap_or_else(|| "?".to_string());
            if p == project {
                format!("{c}/{list}/{k}")
            } else {
                format!("{p}:{c}/{list}/{k}")
            }
        };
        if !out.contains(&stored) {
            out.push(stored);
        }
    }
    Ok(out)
}

/// The paths a task records (FTR-060), trimmed: each non-empty, `/`-separated (no `\`), relative
/// (no leading `/`, no drive), with no `..` component and no leading `./`. A folder ends in `/`.
pub fn validate_paths(paths: &[String]) -> Result<Vec<String>> {
    let mut out = Vec::new();
    for raw in paths {
        let p = raw.trim();
        let why = if p.is_empty() {
            Some("a path is not empty")
        } else if p.contains('\\') {
            Some("a path is `/`-separated, with no `\\`")
        } else if p.starts_with('/') || p.as_bytes().get(1) == Some(&b':') {
            Some("a path is relative to the repository, not absolute")
        } else if p.starts_with("./") {
            Some("a path has no leading `./`")
        } else if p.split('/').any(|c| c == "..") {
            Some("a path has no `..` component")
        } else {
            None
        };
        if let Some(why) = why {
            return Err(CoreError::Unsupported(format!("{p:?}: {why}")));
        }
        out.push(p.to_string());
    }
    Ok(out)
}

/// What an agent reports with a task state change (FTR-061): kept on the change's task log
/// event, never on the task.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TaskReport {
    pub tokens: Option<u64>,
    pub cost_usd: Option<f64>,
    pub model: Option<String>,
    pub build: Option<crate::tasklog::BuildTotals>,
}

pub struct Store {
    root: PathBuf,
    /// Project loads made through this store, for tests and the bench (DEF-106). Nothing reads it
    /// to decide anything.
    loads: std::sync::atomic::AtomicU64,
}

impl Store {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        let root = root.into();
        // Every read and write of a board starts here: under test, one outside the temporary
        // directory stops the run before anything is touched (FEAT-195).
        crate::project::assert_inside_fence(&root);
        Store {
            root,
            loads: std::sync::atomic::AtomicU64::new(0),
        }
    }

    /// How many times a project has been loaded (`load`, `load_meta`, and `load_for_gates` through
    /// them) through this store.
    pub fn loads(&self) -> u64 {
        self.loads.load(std::sync::atomic::Ordering::Relaxed)
    }

    fn count_load(&self) {
        self.loads
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }

    /// The data folder this store owns. The activity and events logs live beside the projects
    /// rather than inside them, so callers that read those need it.
    pub fn data_dir(&self) -> &Path {
        &self.root
    }

    pub fn projects_dir(&self) -> PathBuf {
        self.root.join("projects")
    }

    pub fn project_dir(&self, id: &str) -> PathBuf {
        self.projects_dir().join(id)
    }
    fn milestones_dir(&self, id: &str) -> PathBuf {
        self.project_dir(id).join("milestones")
    }

    /// The board's process library (FEAT-169): one YAML file per saved process, beside the
    /// projects, so it travels with the board's remote.
    pub fn processes_dir(&self) -> PathBuf {
        self.root.join("processes")
    }

    /// The board's saved processes, by name.
    pub fn list_processes(&self) -> Result<Vec<(String, crate::config::WorkflowFile)>> {
        let dir = self.processes_dir();
        let mut out = Vec::new();
        if !dir.is_dir() {
            return Ok(out);
        }
        for entry in std::fs::read_dir(&dir)? {
            let path = entry?.path();
            let Some(name) = path
                .file_name()
                .and_then(|n| n.to_str())
                .and_then(|n| n.strip_suffix(".yaml"))
            else {
                continue;
            };
            out.push((name.to_string(), Self::read_yaml(&path)?));
        }
        out.sort_by(|a, b| a.0.cmp(&b.0));
        Ok(out)
    }

    /// A process saved on this board, if there is one by that name.
    pub fn board_process(&self, name: &str) -> Result<Option<crate::config::WorkflowFile>> {
        if crate::config::check_process_name(name).is_err() {
            return Ok(None);
        }
        let path = self.processes_dir().join(format!("{name}.yaml"));
        if !path.is_file() {
            return Ok(None);
        }
        Ok(Some(Self::read_yaml(&path)?))
    }

    /// Save a process to the board's library (FEAT-169), versioned by [`crate::config::versioned`].
    /// Returns the file as saved.
    pub fn save_process(
        &self,
        name: &str,
        file: crate::config::WorkflowFile,
        description: Option<String>,
    ) -> Result<crate::config::WorkflowFile> {
        let existing = self.board_process(name)?;
        let (file, changed) = crate::config::versioned(name, file, existing.as_ref(), description)?;
        if changed {
            Self::write_yaml(&self.processes_dir().join(format!("{name}.yaml")), &file)?;
        }
        Ok(file)
    }

    /// Look a process up by name (FEAT-169): the board's library first, then the built-in ones.
    /// The personal library is the CLI's to read — it is on the user's machine, not the board's.
    pub fn resolve_process(
        &self,
        name: &str,
    ) -> Result<(crate::config::WorkflowFile, crate::config::Library)> {
        if let Some(file) = self.board_process(name)? {
            return Ok((file, crate::config::Library::Board));
        }
        match crate::config::preset(name) {
            Ok(file) => Ok((file, crate::config::Library::Builtin)),
            Err(_) => {
                let mut known: Vec<String> =
                    self.list_processes()?.into_iter().map(|(n, _)| n).collect();
                known.extend(
                    crate::config::presets()
                        .into_iter()
                        .map(|(n, _)| n.to_string()),
                );
                Err(CoreError::Unsupported(format!(
                    "no process named '{name}' — this board has: {}",
                    known.join(", ")
                )))
            }
        }
    }

    /// How a project stands against its saved process (FEAT-170). `None` when it came from no
    /// saved process, or from a personal one and there is no `personal_dir` to look in: only the
    /// user's own kanbanr can see that library, so the daemon passes none.
    pub fn process_drift(
        &self,
        project: &Project,
        personal_dir: Option<&Path>,
    ) -> Result<Option<crate::library::Drift>> {
        let Some(source) = &project.config.process else {
            return Ok(None);
        };
        if source.library == crate::config::Library::Personal && personal_dir.is_none() {
            return Ok(None);
        }
        let current = crate::library::copy_in(self, source, personal_dir)?;
        Ok(crate::library::drift(&project.config, current.as_ref()))
    }

    /// The board's pack library (FTR-033): one YAML file per saved practice pack, beside
    /// `processes/`, so it travels with the board's remote.
    pub fn profiles_dir(&self) -> PathBuf {
        self.root.join(crate::profile::FOLDER)
    }

    /// The board's saved packs, by name.
    pub fn list_profiles(&self) -> Result<Vec<(String, crate::profile::ProfileFile)>> {
        crate::profile::list_dir(&self.profiles_dir())
    }

    /// A pack saved on this board, if there is one by that name.
    pub fn board_profile(&self, name: &str) -> Result<Option<crate::profile::ProfileFile>> {
        crate::profile::get_in(&self.profiles_dir(), name)
    }

    /// Save a pack to the board's library, checked against every library and versioned by
    /// [`crate::profile::versioned`]. Returns the file as saved.
    pub fn save_profile(
        &self,
        name: &str,
        file: crate::profile::ProfileFile,
        description: Option<String>,
    ) -> Result<crate::profile::ProfileFile> {
        crate::profile::save_in(
            &self.profiles_dir(),
            name,
            file,
            description,
            Some(self),
            None,
        )
    }

    /// Look a pack up by name: the board's library, then the personal one (when the caller can
    /// see it), then the built-in packs.
    pub fn resolve_profile(
        &self,
        name: &str,
        personal_dir: Option<&Path>,
    ) -> Result<(crate::profile::ProfileFile, crate::config::Library)> {
        crate::profile::resolve(Some(self), name, personal_dir)
    }

    /// How each pack a project follows (and has not removed) stands against its library's
    /// current copy. A personal pack is skipped when there is no `personal_dir` to look in: only
    /// the user's own kanbanr can see that library, so the daemon passes none.
    pub fn profile_drift(
        &self,
        project_id: &str,
        personal_dir: Option<&Path>,
    ) -> Result<Vec<crate::profile::Drift>> {
        let baseline = crate::baseline::load(self, project_id)?;
        let applied_dir = self
            .project_dir(project_id)
            .join(crate::profile::APPLIED_DIR);
        let mut out = Vec::new();
        for pack in baseline.packs.iter().filter(|p| p.removed.is_none()) {
            let source = &pack.source;
            if source.library == crate::config::Library::Personal && personal_dir.is_none() {
                continue;
            }
            let path = applied_dir.join(format!("{}.yaml", source.name));
            // Without its applied copy the pack is compared by rev alone.
            let applied = if path.is_file() {
                Self::read_yaml(&path)?
            } else {
                crate::profile::ProfileFile::default()
            };
            let current = crate::profile::copy_in(self, source, personal_dir)?;
            out.push(crate::profile::drift(source, &applied, current.as_ref()));
        }
        Ok(out)
    }

    /// Record which saved process a project's workflow came from, or that it came from none.
    pub fn set_process_source(
        &self,
        id: &str,
        source: Option<crate::config::ProcessSource>,
    ) -> Result<ProjectConfig> {
        let mut project = self.load(id)?;
        project.config.process = source;
        self.save_config(id, &project.config)?;
        Ok(project.config)
    }

    pub fn project_exists(&self, id: &str) -> bool {
        self.project_dir(id).join("config.yaml").is_file()
    }

    /// List project ids (folders containing a config.yaml), sorted.
    pub fn list_projects(&self) -> Result<Vec<String>> {
        let dir = self.projects_dir();
        let mut out = Vec::new();
        if !dir.is_dir() {
            return Ok(out);
        }
        for entry in std::fs::read_dir(&dir)? {
            let entry = entry?;
            if entry.path().is_dir()
                && let Some(name) = entry.file_name().to_str()
                && self.project_exists(name)
            {
                out.push(name.to_string());
            }
        }
        out.sort();
        Ok(out)
    }

    // ---- raw yaml helpers ----------------------------------------------------------------

    pub(crate) fn read_yaml<T: DeserializeOwned>(path: &Path) -> Result<T> {
        let text = std::fs::read_to_string(path)?;
        crate::yaml::from_str(&text)
    }

    pub(crate) fn write_yaml<T: Serialize>(path: &Path, value: &T) -> Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let text = crate::yaml::to_string(value)?;
        crate::atomic::write(path, text)?;
        Ok(())
    }

    fn read_dir_yaml<T: DeserializeOwned>(dir: &Path) -> Result<Vec<T>> {
        let mut out = Vec::new();
        if !dir.is_dir() {
            return Ok(out);
        }
        let mut paths: Vec<PathBuf> = std::fs::read_dir(dir)?
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| {
                p.extension()
                    .map(|e| e == "yaml" || e == "yml")
                    .unwrap_or(false)
            })
            .collect();
        paths.sort();
        for p in paths {
            out.push(Self::read_yaml(&p)?);
        }
        Ok(out)
    }

    // ---- load ----------------------------------------------------------------------------

    /// Load a project **fully**: every feature carries its `specification` body (read from the
    /// co-located `.md`). This is the canonical, spec-populated load — its public contract is
    /// relied on by dispatch (`GET project`), export, `feature show`, and the daemon, so it must
    /// not change. Cheap callers that never touch spec bodies should prefer `load_meta` (FEAT-033).
    pub fn load(&self, id: &str) -> Result<Project> {
        self.count_load();
        if !self.project_exists(id) {
            return Err(CoreError::ProjectNotFound(id.to_string()));
        }
        let config = self.read_config(id)?;
        let features = self.read_features(id, &config.statuses)?;
        let milestones = Self::read_dir_yaml(&self.milestones_dir(id))?;
        Ok(Project {
            id: id.to_string(),
            config,
            features,
            milestones,
        })
    }

    /// Read a project's config, refusing a board written by a newer kanbanr (FEAT-072).
    ///
    /// The refusal is the feature. An older reader cannot find files a newer layout has moved, so
    /// it reports an empty board — and an empty board reads as lost data, which is how this was
    /// found. Failing by name beats failing silently. The other direction stays permissive: an
    /// older board is read as it is and brought up to date on its next write.
    fn read_config(&self, id: &str) -> Result<ProjectConfig> {
        let config = self.read_config_unchecked(id)?;
        crate::config::check_schema(config.schema_version, crate::config::CURRENT_SCHEMA_VERSION)?;
        Ok(config)
    }

    /// A project's config as it is on disk, whatever its schema: for the migration (FEAT-187),
    /// which is what reads a board older than this build.
    pub(crate) fn read_config_unchecked(&self, id: &str) -> Result<ProjectConfig> {
        Self::read_yaml(&self.project_dir(id).join("config.yaml"))
    }

    /// Load a project's **metadata only**: every feature has `specification: String::new()` and no
    /// `.md` files are read. Use this for board/list/graph/rollup callers that never need spec
    /// bodies — it avoids one file read per feature. Pair with `feature_spec` to fetch a single
    /// spec on demand. The shape (`Project`) is identical to `load` so callers are interchangeable;
    /// the only difference is that feature spec bodies are empty (FEAT-033).
    pub fn load_meta(&self, id: &str) -> Result<Project> {
        self.count_load();
        if !self.project_exists(id) {
            return Err(CoreError::ProjectNotFound(id.to_string()));
        }
        let config = self.read_config(id)?;
        let features = self
            .read_feature_metas(id, &config.statuses)?
            .into_iter()
            .map(|(_status, meta)| FeatureItem::from_meta(meta, String::new()))
            .collect();
        let milestones = Self::read_dir_yaml(&self.milestones_dir(id))?;
        Ok(Project {
            id: id.to_string(),
            config,
            features,
            milestones,
        })
    }

    /// The project's config and milestones with one item, read from its own files with its spec
    /// ([`Store::load_feature`]), for answering that item alone (DEF-128). Not counted by
    /// [`Store::loads`], which counts whole-project loads. ProjectNotFound and FeatureNotFound as
    /// `load_feature` gives them; an earlier code is not found here (FTR-056).
    pub(crate) fn load_one(&self, id: &str, code: &str) -> Result<Project> {
        let feature = self.load_feature(id, code)?;
        Ok(Project {
            id: id.to_string(),
            config: self.read_config(id)?,
            features: vec![feature],
            milestones: Self::read_dir_yaml(&self.milestones_dir(id))?,
        })
    }

    /// Load a project for judging its gates: metadata only, unless a gate reads spec bodies
    /// (`spec_sections`, FEAT-179), which a metadata-only load leaves empty.
    pub fn load_for_gates(&self, id: &str) -> Result<Project> {
        let project = self.load_meta(id)?;
        if self.gates_read_specs(id, &project) {
            return self.load(id);
        }
        Ok(project)
    }

    /// [`Store::load_for_gates`]'s answer from a project already loaded in full: the whole project
    /// when a gate reads spec bodies, else the same project with its specs left out. It reads
    /// nothing from the board (DEF-106: one load shared by every read of a revision).
    pub fn gates_view(&self, id: &str, full: &Project) -> Project {
        let mut project = full.clone();
        if !self.gates_read_specs(id, &project) {
            for f in &mut project.features {
                f.specification = String::new();
            }
        }
        project
    }

    /// Does judging this project's gates need the spec bodies, which a metadata-only load leaves
    /// empty?
    fn gates_read_specs(&self, id: &str, project: &Project) -> bool {
        // A pinned sign-off needs the spec whatever the gates ask now: with the Design part turned
        // off, the empty spec would read every pinned sign-off as changed (FTR-023).
        let pinned = project.features.iter().any(|f| {
            f.definition
                .as_ref()
                .is_some_and(|d| d.signoffs.iter().any(|s| !s.spec_rev.is_empty()))
        });
        // `docs-folded` is held until the repository docs the spec's Design lists are built
        // (DEF-033), which reads the spec.
        let docs_folded = project
            .config
            .effective_gates()
            .values()
            .any(|g| g.signoffs.iter().any(|s| s == crate::method::DOCS_FOLDED));
        // `design-review` is held while the Design touches an unanswered baseline area
        // (FTR-033 R-2), which reads the spec.
        let design_review = self
            .project_dir(id)
            .join(crate::baseline::BASELINE_FILE)
            .exists()
            && project
                .config
                .effective_gates()
                .values()
                .any(|g| g.signoffs.iter().any(|s| s == crate::method::DESIGN_REVIEW));
        pinned
            || docs_folded
            || design_review
            || project
                .config
                .effective_gates()
                .values()
                .any(|g| g.reads_spec())
    }

    /// Where the spec a sign-off covered is kept (FTR-023): content-addressed, keyed by code.
    fn pin_path(&self, id: &str, code: &str, spec_rev: &str) -> PathBuf {
        self.project_dir(id)
            .join("pins")
            .join(code)
            .join(format!("{spec_rev}.md"))
    }

    /// The spec text kept for a sign-off, or `None` when it is missing (FTR-023).
    pub fn spec_pin_text(&self, id: &str, code: &str, spec_rev: &str) -> Option<String> {
        if let Ok(text) = std::fs::read_to_string(self.pin_path(id, code, spec_rev)) {
            return Some(text);
        }
        // FTR-056: a pin kept under an earlier code of the item is still its pin; new pins go
        // under the current code.
        let project = self.load_meta(id).ok()?;
        let item = crate::aliases::find(&project, code)?;
        item.codes()
            .filter(|c| *c != code)
            .find_map(|c| std::fs::read_to_string(self.pin_path(id, c, spec_rev)).ok())
    }

    /// Load a single feature's specification body on demand. Scans the configured status folders
    /// for the feature's metadata to discover which `<status>/features-spec/<code>.md` to read.
    /// Returns the feature-not-found error if no metadata file for `code` exists. (FEAT-033)
    pub fn feature_spec(&self, id: &str, code: &str) -> Result<String> {
        if !self.project_exists(id) {
            return Err(CoreError::ProjectNotFound(id.to_string()));
        }
        let config = self.read_config(id)?;
        for (status, meta) in self.read_feature_metas(id, &config.statuses)? {
            if meta.code == code {
                let spec_path = self.spec_path(id, &status, code);
                return Ok(std::fs::read_to_string(&spec_path).unwrap_or_default());
            }
        }
        Err(CoreError::FeatureNotFound(code.to_string()))
    }

    /// One item with its spec, reading only its own two files (DEF-081): the status comes from
    /// the `index.yaml` cache, falling back to looking for the item's file in each status folder
    /// when the index is absent or stale. Nothing is written, not even a missing index (ADR-0005).
    /// FeatureNotFound when absent.
    pub fn load_feature(&self, id: &str, code: &str) -> Result<FeatureItem> {
        if !self.project_exists(id) {
            return Err(CoreError::ProjectNotFound(id.to_string()));
        }
        let not_found = || CoreError::FeatureNotFound(code.to_string());
        let plain = !code.is_empty()
            && !code.contains(['/', '\\'])
            && Path::new(code)
                .components()
                .all(|c| matches!(c, std::path::Component::Normal(_)));
        if !plain {
            return Err(not_found());
        }
        let config = self.read_config(id)?;
        let indexed = Self::read_yaml::<Vec<IndexEntry>>(&self.index_path(id))
            .ok()
            .and_then(|rows| rows.into_iter().find(|r| r.code == code))
            .map(|r| r.status)
            .filter(|s| config.statuses.contains(s));
        for status in indexed.iter().chain(config.statuses.iter()) {
            let path = self.feature_path(id, status, code);
            if !path.is_file() {
                continue;
            }
            let meta: crate::models::FeatureMeta = Self::read_yaml(&path)?;
            if meta.code != code {
                continue;
            }
            let spec =
                std::fs::read_to_string(self.spec_path(id, status, code)).unwrap_or_default();
            return Ok(FeatureItem::from_meta(meta, spec));
        }
        Err(not_found())
    }

    // ---- per-project index cache (FEAT-033) ----------------------------------------------
    //
    // `<project>/index.yaml` is a compact, spec-free list of `IndexEntry` rows — one per feature.
    // It is a *cache*: the status-folder yaml/md files remain the source of truth, the index is
    // always rebuildable from them, and an absent/stale index is never fatal (callers fall back to
    // building it from `load_meta`). It is refreshed inside `flush` so it stays current after any
    // feature mutation, and it lives in the (committed) data repo, which is fine.

    fn index_path(&self, id: &str) -> PathBuf {
        self.project_dir(id).join("index.yaml")
    }

    /// Build the index rows for a project from its metadata (source of truth), ordered as
    /// `load_meta` returns features (configured-status order, then sorted within a status).
    fn build_index_entries(&self, id: &str) -> Result<Vec<IndexEntry>> {
        Ok(self
            .load_meta(id)?
            .features
            .iter()
            .map(IndexEntry::from_feature)
            .collect())
    }

    /// (Re)write `<project>/index.yaml` from the given rows.
    fn write_index(&self, id: &str, entries: &[IndexEntry]) -> Result<()> {
        Self::write_yaml(&self.index_path(id), &entries.to_vec())
    }

    /// Rebuild and persist the per-project index from the source-of-truth feature files. (FEAT-033)
    pub fn rebuild_index(&self, id: &str) -> Result<()> {
        if !self.project_exists(id) {
            return Err(CoreError::ProjectNotFound(id.to_string()));
        }
        let entries = self.build_index_entries(id)?;
        self.write_index(id, &entries)
    }

    /// Load the per-project index. Reads the single `index.yaml` if present; if it is missing it is
    /// built from `load_meta` and written, then returned. Treat the result as a cheap view — it
    /// carries no spec bodies. (FEAT-033)
    pub fn load_index(&self, id: &str) -> Result<Vec<IndexEntry>> {
        if !self.project_exists(id) {
            return Err(CoreError::ProjectNotFound(id.to_string()));
        }
        let path = self.index_path(id);
        if path.is_file() {
            // A corrupt/legacy index is non-fatal: fall back to rebuilding from the source of truth.
            if let Ok(entries) = Self::read_yaml::<Vec<IndexEntry>>(&path) {
                return Ok(entries);
            }
        }
        let entries = self.build_index_entries(id)?;
        // A board this process cannot write (a read-only mount) is served from the index built
        // in memory: a read never fails on a write (ADR-0005, FTR-030).
        if let Err(e) = self.write_index(id, &entries) {
            crate::git::warn_once(
                &format!("index-unwritable:{id}"),
                &format!(
                    "{id}/index.yaml could not be written ({e}); serving the index built in memory"
                ),
            );
        }
        Ok(entries)
    }

    // ---- project ops ---------------------------------------------------------------------

    pub fn init_project(&self, id: &str, config: ProjectConfig) -> Result<Project> {
        if !validate::valid_name(id) {
            return Err(CoreError::InvalidName(id.to_string()));
        }
        if self.project_exists(id) {
            return Err(CoreError::ProjectExists(id.to_string()));
        }
        if !config.default_state.is_empty() && !config.has_status(&config.default_state) {
            return Err(CoreError::UnknownStatus(config.default_state.clone()));
        }
        for s in &config.no_op_states {
            if !config.has_status(s) {
                return Err(CoreError::UnknownStatus(s.clone()));
            }
            if config.displayed_states.contains(s) {
                return Err(CoreError::DisplayedNoOp(s.clone()));
            }
        }
        std::fs::create_dir_all(self.milestones_dir(id))?;
        // A folder per status under `features/`, so the on-disk layout mirrors the kanban columns
        // without those columns crowding the project root (FEAT-071).
        for status in &config.statuses {
            std::fs::create_dir_all(self.features_dir(id).join(status))?;
        }
        self.save_config(id, &config)?;
        // The board says what it holds and how to see it (FEAT-201); in the same commit.
        crate::boardreadme::write(self)?;
        self.load(id)
    }

    pub fn save_config(&self, id: &str, config: &ProjectConfig) -> Result<()> {
        // Forward-stamp the schema version on every write (minimal, non-destructive migration): a
        // config that loaded as a legacy version (0) is brought up to current on its next save.
        let mut config = config.clone();
        // A board with gates is stamped with the version that knows them, so an older reader refuses
        // it rather than silently ignoring its guardrails; one without stays readable (FEAT-113).
        config.schema_version = config.required_schema_version();
        Self::write_yaml(&self.project_dir(id).join("config.yaml"), &config)
    }

    /// Where the status folders live: `projects/<id>/features/` (FEAT-071).
    ///
    /// They used to sit at the project root, which put nine states of one entity beside entirely
    /// different entities (`milestones/`, `docs/`, the log folders) and grew the root with the
    /// workflow rather than with the model.
    pub fn features_dir(&self, id: &str) -> PathBuf {
        self.project_dir(id).join("features")
    }

    /// The status folder, wherever it currently is: under `features/`, or at the project root on a
    /// board written before FEAT-071 and not yet written to since.
    fn status_dir(&self, id: &str, status: &str) -> PathBuf {
        let current = self.features_dir(id).join(status);
        if current.is_dir() {
            return current;
        }
        let legacy = self.project_dir(id).join(status);
        if legacy.is_dir() {
            return legacy;
        }
        current
    }

    /// Feature metadata yaml lives under `features/<status>/<code>.yaml`.
    pub(crate) fn feature_path(&self, id: &str, status: &str, code: &str) -> PathBuf {
        self.status_dir(id, status).join(format!("{code}.yaml"))
    }
    /// Feature specification markdown lives under `features/<status>/features-spec/<code>.md`,
    /// co-located within the status folder so it moves together with the metadata.
    fn spec_path(&self, id: &str, status: &str, code: &str) -> PathBuf {
        self.status_dir(id, status)
            .join("features-spec")
            .join(format!("{code}.md"))
    }

    /// Move status folders from the project root into `features/` (FEAT-071). Runs before a write,
    /// once: a folder is moved only after its destination is created, and a failure leaves the old
    /// one in place, so no item file exists in neither location.
    fn migrate_layout(&self, id: &str, statuses: &[String]) {
        let root = self.project_dir(id);
        let features = self.features_dir(id);
        for status in statuses {
            let legacy = root.join(status);
            if !legacy.is_dir() {
                continue;
            }
            let target = features.join(status);
            if target.is_dir() {
                // Both exist: merge the legacy files in rather than clobbering either side.
                if let Ok(entries) = std::fs::read_dir(&legacy) {
                    for entry in entries.flatten() {
                        let to = target.join(entry.file_name());
                        if !to.exists() {
                            let _ = std::fs::rename(entry.path(), to);
                        }
                    }
                }
                let _ = std::fs::remove_dir_all(&legacy);
                continue;
            }
            if std::fs::create_dir_all(&features).is_err() {
                return;
            }
            let _ = std::fs::rename(&legacy, &target);
        }
    }
    fn milestone_path(&self, id: &str, code: &str) -> PathBuf {
        self.milestones_dir(id).join(format!("{code}.yaml"))
    }

    /// Write a feature's metadata (yaml) and specification (md) under its current status folder.
    /// Write a feature exactly as given. Test-only: it exists so a test can reproduce a board
    /// written by an older version — an item finished before transitions were recorded, say.
    #[cfg(test)]
    pub fn persist_feature_for_test(&self, id: &str, f: &FeatureItem) -> Result<()> {
        self.persist_feature(id, f)
    }

    fn persist_feature(&self, id: &str, f: &FeatureItem) -> Result<()> {
        Self::write_yaml(&self.feature_path(id, &f.status, &f.code), &f.meta())?;
        let spec = self.spec_path(id, &f.status, &f.code);
        if let Some(parent) = spec.parent() {
            std::fs::create_dir_all(parent)?;
        }
        crate::atomic::write(&spec, &f.specification)?;
        Ok(())
    }

    /// Remove a feature's files at a given (status, code) location.
    fn remove_feature_files(&self, id: &str, status: &str, code: &str) {
        let _ = std::fs::remove_file(self.feature_path(id, status, code));
        let _ = std::fs::remove_file(self.spec_path(id, status, code));
    }

    /// Read feature **metadata only** by scanning each configured status folder `<status>/*.yaml`
    /// (the source of truth), returning each paired with the status folder it was found in. No
    /// `.md` spec files are read. Driving the scan from the configured status list keeps status
    /// folders from colliding with `milestones/`, `schedules/`, `docs/`, etc. (FEAT-033)
    pub(crate) fn read_feature_metas(
        &self,
        id: &str,
        statuses: &[String],
    ) -> Result<Vec<(String, crate::models::FeatureMeta)>> {
        let mut out = Vec::new();
        for status in statuses {
            let sdir = self.status_dir(id, status);
            if !sdir.is_dir() {
                continue;
            }
            let mut files: Vec<PathBuf> = std::fs::read_dir(&sdir)?
                .filter_map(|e| e.ok().map(|e| e.path()))
                .filter(|p| {
                    p.extension()
                        .map(|e| e == "yaml" || e == "yml")
                        .unwrap_or(false)
                })
                .collect();
            files.sort();
            for path in files {
                let meta: crate::models::FeatureMeta = Self::read_yaml(&path)?;
                out.push((status.clone(), meta));
            }
        }
        Ok(out)
    }

    /// Load all features by reading their metadata (`read_feature_metas`) and pairing each with its
    /// `<status>/features-spec/<code>.md` specification body. This is the spec-populated path used
    /// by `load`.
    fn read_features(&self, id: &str, statuses: &[String]) -> Result<Vec<FeatureItem>> {
        let mut out = Vec::new();
        for (status, meta) in self.read_feature_metas(id, statuses)? {
            let spec_path = self.spec_path(id, &status, &meta.code);
            let spec = std::fs::read_to_string(&spec_path).unwrap_or_default();
            out.push(FeatureItem::from_meta(meta, spec));
        }
        Ok(out)
    }

    /// Persist everything a (possibly batched) set of in-memory mutations changed: (re)write each
    /// touched feature/milestone from the in-memory `project`, then drop any stale feature files a
    /// move/rename left behind. Writes happen **before** removals so a status/code change never
    /// deletes the file it just wrote, and a stale location still occupied by a feature is skipped.
    fn flush(&self, id: &str, project: &Project, pending: &Pending) -> Result<()> {
        // Bring an older board's layout up to date before writing into it (FEAT-071), so the two
        // shapes never have to coexist in a single write.
        self.migrate_layout(id, &project.config.statuses);
        // A batch's durations are kept first, as one run file written once (FTR-058): a crash
        // after it leaves an observed duration and no state change, never the reverse.
        if !pending.timings.is_empty() {
            let run = crate::timings::TimingRun {
                at: now_rfc3339(),
                rev: pending.timings_rev.clone().unwrap_or_default(),
                tests: pending.timings.clone(),
                ..Default::default()
            };
            crate::timings::write(self, id, &run)?;
        }
        // Pins are content-addressed: written once, never changed (FTR-023).
        for (path, text) in &pending.pins {
            if path.exists() {
                continue;
            }
            if let Some(dir) = path.parent() {
                std::fs::create_dir_all(dir)?;
            }
            crate::atomic::write(path, text)?;
        }
        for code in &pending.persist_features {
            if let Some(f) = project.features.iter().find(|f| &f.code == code) {
                self.persist_feature(id, f)?;
            }
        }
        for (status, code) in &pending.remove_features {
            let occupied = project
                .features
                .iter()
                .any(|f| &f.code == code && &f.status == status);
            if !occupied {
                self.remove_feature_files(id, status, code);
            }
        }
        for code in &pending.persist_milestones {
            if let Some(m) = project.milestones.iter().find(|m| &m.code == code) {
                Self::write_yaml(&self.milestone_path(id, code), m)?;
            }
        }
        // Refresh the per-project index cache after feature/milestone files are written, so it
        // stays current following any mutation. The in-memory `project` is the just-applied state
        // (already reflecting moves/removals), so we derive the index from it directly rather than
        // re-reading from disk (FEAT-033).
        let entries: Vec<IndexEntry> = project
            .features
            .iter()
            .map(IndexEntry::from_feature)
            .collect();
        self.write_index(id, &entries)?;
        // The task log follows the item files it describes, in the same write, so both land in
        // one board commit; an append that fails never fails the write (FTR-061).
        for e in &pending.task_events {
            crate::tasklog::append(&self.root, id, e.clone());
        }
        Ok(())
    }

    // ---- feature ops ---------------------------------------------------------------------
    //
    // Each mutating op is split into a pure in-memory core (`*_on`, operating on `&mut Project` +
    // a `Pending`) and a thin public wrapper that loads once, applies the core, and flushes. The
    // cores are what `apply_batch` chains against a single loaded project (FEAT-028).

    pub fn add_feature(
        &self,
        id: &str,
        title: &str,
        specification: &str,
        milestone: &str,
        code: Option<String>,
    ) -> Result<FeatureItem> {
        self.add_feature_of_kind(id, title, specification, milestone, code, None)
    }

    /// Add an item of `kind` (FEAT-217): without an explicit code, its code's prefix comes from
    /// the project's codes, with a counter per prefix. The kind is recorded in the same write.
    pub fn add_feature_of_kind(
        &self,
        id: &str,
        title: &str,
        specification: &str,
        milestone: &str,
        code: Option<String>,
        kind: Option<&str>,
    ) -> Result<FeatureItem> {
        let mut project = self.load(id)?;
        let mut pending = Pending::default();
        let f = Self::add_feature_on(
            &mut project,
            &mut pending,
            title,
            specification,
            milestone,
            code,
            kind,
        )?;
        self.flush(id, &project, &pending)?;
        Ok(f)
    }

    fn add_feature_on(
        project: &mut Project,
        pending: &mut Pending,
        title: &str,
        specification: &str,
        milestone: &str,
        code: Option<String>,
        kind: Option<&str>,
    ) -> Result<FeatureItem> {
        // A milestone is required and must exist.
        if milestone.is_empty() {
            return Err(CoreError::MilestoneRequired);
        }
        project.milestone(milestone)?;
        // FTR-056: the counter sees earlier codes too, so a retired number is never given again.
        let existing: Vec<String> = crate::aliases::taken(project).into_iter().collect();
        let code = match code {
            Some(c) => c,
            None => {
                // FEAT-217: the prefix says the kind; codes a hand edit broke are refused, never
                // guessed around.
                let codes = &project.config.codes;
                let milestones = crate::config::milestone_prefixes(
                    project.milestones.iter().map(|m| m.code.as_str()),
                );
                if let Some(problem) = codes.problems(&milestones).into_iter().next() {
                    return Err(CoreError::Unsupported(format!(
                        "{problem} — fix with `kanbanr config codes`"
                    )));
                }
                validate::next_code(codes.prefix_for(kind), &existing)
            }
        };
        if !validate::valid_name(&code) {
            return Err(CoreError::InvalidName(code));
        }
        crate::aliases::check_free(project, &code, None)?;
        // FEAT-200: a strict project refuses a spec whose diagrams fail the lint, before anything
        // changes; otherwise the caller reports the findings as warnings.
        crate::diagrams::guard(
            &project.config.diagrams,
            &format!("{code} spec"),
            specification,
        )?;
        let now = now_rfc3339();
        let feature = FeatureItem {
            extra: Default::default(),
            code: code.clone(),
            aliases: Vec::new(),
            title: title.to_string(),
            specification: specification.to_string(),
            status: project.config.default_status(),
            milestone: milestone.to_string(),
            kind: kind
                .map(str::trim)
                .filter(|k| !k.is_empty())
                .map(str::to_string),
            priority: None,
            start: None,
            due: None,
            estimate_days: None,
            points: None,
            sprint: None,
            release: None,
            assignee: None,
            team: None,
            labels: Vec::new(),
            depends_on: Vec::new(),
            todo_lists: Vec::new(),
            source: None,
            issue: None,
            definition: None,
            defect: None,
            split_from: None,
            history: Vec::new(),
            created_at: now.clone(),
            recorded_at: String::new(),
            updated_at: now,
        };
        project.features.push(feature.clone());
        pending.persist_features.insert(code);
        Ok(feature)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn edit_feature(
        &self,
        id: &str,
        code: &str,
        title: Option<String>,
        specification: Option<String>,
        milestone: Option<Option<String>>,
        new_code: Option<String>,
    ) -> Result<FeatureItem> {
        let mut project = self.load(id)?;
        let old_code = project.feature(code)?.code.clone();
        let mut pending = Pending::default();
        let f = Self::edit_feature_on(
            &mut project,
            &mut pending,
            code,
            title,
            specification,
            milestone,
            new_code,
        )?;
        self.flush(id, &project, &pending)?;
        if old_code != f.code {
            self.rewrite_qualified_deps(id, &old_code, &f.code)?;
        }
        Ok(f)
    }

    /// FTR-056: another project's `depends_on: ["<id>:<old>"]` follows a rename to `<id>:<new>`.
    /// Runs after the item's own flush; a crash between leaves a dependency that still resolves
    /// through the alias.
    fn rewrite_qualified_deps(&self, id: &str, old: &str, new: &str) -> Result<()> {
        self.rewrite_qualified_deps_many(id, &[(old.to_string(), new.to_string())])
    }

    /// [`Self::rewrite_qualified_deps`] for several renames at once: one flush per project touched.
    fn rewrite_qualified_deps_many(&self, id: &str, renames: &[(String, String)]) -> Result<()> {
        let map: std::collections::BTreeMap<String, String> = renames
            .iter()
            .map(|(old, new)| (format!("{id}:{old}"), format!("{id}:{new}")))
            .collect();
        for q in self.list_projects()? {
            if q == id {
                continue;
            }
            let mut other = self.load(&q)?; // full: a flush rewrites each spec
            let mut pending = Pending::default();
            for f in other.features.iter_mut() {
                let mut changed = false;
                for d in f.depends_on.iter_mut() {
                    if let Some(to) = map.get(d.as_str()) {
                        *d = to.clone();
                        changed = true;
                    }
                }
                if changed {
                    pending.persist_features.insert(f.code.clone());
                }
            }
            if !pending.persist_features.is_empty() {
                self.flush(&q, &other, &pending)?;
            }
        }
        Ok(())
    }

    /// FTR-056: apply the bulk recode plan `rev` names, if it is still what
    /// [`crate::aliases::recode_plan`] gives: every mismatched item is renamed (its earlier code
    /// kept as an alias, dependencies rewritten) in one flush, then the other projects' qualified
    /// dependencies in one flush each. A stale plan is refused before any write.
    pub fn apply_recode(&self, id: &str, rev: &str) -> Result<crate::aliases::RecodePlan> {
        let mut project = self.load(id)?;
        let plan = crate::aliases::recode_plan(&project);
        if plan.rev != rev {
            return Err(CoreError::Refused(format!(
                "the board changed after the plan {rev} was made; print it again with kanbanr \
                 feature recode"
            )));
        }
        if plan.renames.is_empty() {
            return Ok(plan);
        }
        let mut pending = Pending::default();
        for r in &plan.renames {
            Self::edit_feature_on(
                &mut project,
                &mut pending,
                &r.from,
                None,
                None,
                None,
                Some(r.to.clone()),
            )?;
        }
        self.flush(id, &project, &pending)?;
        let pairs: Vec<(String, String)> = plan
            .renames
            .iter()
            .map(|r| (r.from.clone(), r.to.clone()))
            .collect();
        self.rewrite_qualified_deps_many(id, &pairs)?;
        Ok(plan)
    }

    #[allow(clippy::too_many_arguments)]
    fn edit_feature_on(
        project: &mut Project,
        pending: &mut Pending,
        code: &str,
        title: Option<String>,
        specification: Option<String>,
        milestone: Option<Option<String>>,
        new_code: Option<String>,
    ) -> Result<FeatureItem> {
        // Validate milestone reference up front. A feature must keep a milestone, so a
        // detach (Some(None)) is rejected.
        match &milestone {
            Some(Some(ms)) => {
                project.milestone(ms)?;
            }
            Some(None) => return Err(CoreError::MilestoneRequired),
            None => {}
        }
        // FTR-056: `code` may be an earlier code; the rename acts on the item it names.
        let old_code = project.feature(code)?.code.clone();
        let rename = match &new_code {
            Some(nc) if *nc != old_code => {
                if !validate::valid_name(nc) {
                    return Err(CoreError::InvalidName(nc.clone()));
                }
                crate::aliases::check_free(project, nc, Some(&old_code))?;
                Some(nc.clone())
            }
            _ => None,
        };
        let diagrams = project.config.diagrams.clone();
        let feature = project.feature_mut(code)?;
        // FEAT-200: checked against the code the item ends up with, before any change.
        if let Some(spec) = &specification {
            let final_code = rename.as_deref().unwrap_or(&old_code);
            crate::diagrams::guard(&diagrams, &format!("{final_code} spec"), spec)?;
        }
        if let Some(t) = title {
            feature.title = t;
        }
        if let Some(s) = specification {
            feature.specification = s;
        }
        if let Some(Some(ms)) = milestone {
            feature.milestone = ms;
        }
        if let Some(nc) = &rename {
            // The code given up is kept as an alias (nothing is removed); a code taken back
            // leaves the aliases.
            feature.aliases.retain(|a| a != nc);
            if !feature.aliases.contains(&old_code) {
                feature.aliases.push(old_code.clone());
            }
            feature.code = nc.clone();
        }
        feature.updated_at = now_rfc3339();
        let updated = feature.clone();
        pending.persist_features.insert(updated.code.clone());
        if let Some(nc) = &rename {
            // The renamed feature is written at its new code; drop the old-code files (same status).
            pending
                .remove_features
                .insert((updated.status.clone(), old_code.clone()));
            // Other items that depend on, or were split from, the old code now name the new one.
            for other in project.features.iter_mut().filter(|o| o.code != *nc) {
                let mut changed = false;
                for d in other.depends_on.iter_mut().filter(|d| **d == old_code) {
                    *d = nc.clone();
                    changed = true;
                }
                if other.split_from.as_deref() == Some(old_code.as_str()) {
                    other.split_from = Some(nc.clone());
                    changed = true;
                }
                if changed {
                    pending.persist_features.insert(other.code.clone());
                }
            }
        }
        Ok(updated)
    }

    // NOTE: there is intentionally no `delete_feature`. Feature items are the project's work and
    // are permanent; this is what locks a project that has any features from being deleted.

    /// Set a feature's optional attributes. Each `Some` replaces (for kind/priority/due an empty
    /// string clears the field); `None` leaves it unchanged. `depends_on` is validated: every
    /// referenced feature must exist and the cross-feature graph must stay acyclic.
    #[allow(clippy::too_many_arguments)]
    pub fn set_feature_attrs(
        &self,
        id: &str,
        code: &str,
        kind: Option<String>,
        priority: Option<String>,
        due: Option<String>,
        assignee: Option<String>,
        team: Option<String>,
        labels: Option<Vec<String>>,
        depends_on: Option<Vec<String>>,
    ) -> Result<FeatureItem> {
        let deps_changed = depends_on.is_some();
        let mut project = self.load(id)?;
        let mut pending = Pending::default();
        let f = Self::set_feature_attrs_on(
            &mut project,
            &mut pending,
            code,
            kind,
            priority,
            due,
            assignee,
            team,
            labels,
            depends_on,
        )?;
        // When dependencies changed, validate them across the whole portfolio (qualified
        // `project:code` refs must resolve and the global graph must stay acyclic) before persisting.
        if deps_changed {
            crate::graph::validate_feature_deps(self, &project, id, code)?;
        }
        self.flush(id, &project, &pending)?;
        Ok(f)
    }

    #[allow(clippy::too_many_arguments)]
    fn set_feature_attrs_on(
        project: &mut Project,
        pending: &mut Pending,
        code: &str,
        kind: Option<String>,
        priority: Option<String>,
        due: Option<String>,
        assignee: Option<String>,
        team: Option<String>,
        labels: Option<Vec<String>>,
        depends_on: Option<Vec<String>>,
    ) -> Result<FeatureItem> {
        project.feature(code)?; // ensure it exists

        if let Some(deps) = &depends_on {
            if deps.iter().any(|d| d == code) {
                return Err(CoreError::DependencyCycle(code.to_string()));
            }
            // Validate against the would-be graph before touching anything.
            let mut features = project.features.clone();
            if let Some(f) = features.iter_mut().find(|f| f.code == code) {
                f.depends_on = deps.clone();
            }
            validate::validate_feature_dependencies(&features, code)?;
        }

        let clean = |s: String| -> Option<String> {
            let t = s.trim();
            (!t.is_empty()).then(|| t.to_string())
        };
        let feature = project.feature_mut(code)?;
        if let Some(k) = kind {
            feature.kind = clean(k);
        }
        if let Some(p) = priority {
            feature.priority = clean(p);
        }
        if let Some(d) = due {
            feature.due = clean(d);
        }
        if let Some(a) = assignee {
            feature.assignee = clean(a);
        }
        if let Some(t) = team {
            feature.team = clean(t);
        }
        if let Some(l) = labels {
            feature.labels = l.into_iter().filter(|s| !s.trim().is_empty()).collect();
        }
        if let Some(deps) = depends_on {
            feature.depends_on = deps.into_iter().filter(|s| !s.trim().is_empty()).collect();
        }
        feature.updated_at = now_rfc3339();
        let updated = feature.clone();
        pending.persist_features.insert(updated.code.clone());
        Ok(updated)
    }

    /// Replace a feature's definition — why it exists, what must be true, how it is verified
    /// (FEAT-047). `None` clears it. Kept off `set_feature_attrs` for the same reason
    /// `set_feature_schedule` is: that signature is already wide, and this is a block, not an
    /// attribute. Requirement ids left blank are assigned here, so the CLI and the batch path
    /// behave identically.
    pub fn set_feature_definition(
        &self,
        id: &str,
        code: &str,
        definition: Option<crate::models::FeatureDefinition>,
    ) -> Result<FeatureItem> {
        let mut project = self.load(id)?;
        let mut pending = Pending::default();
        let f = Self::set_feature_definition_on(&mut project, &mut pending, code, definition)?;
        self.flush(id, &project, &pending)?;
        Ok(f)
    }

    /// Record what a defect cost and where it came from (FEAT-053). `None` clears the block.
    pub fn set_defect(
        &self,
        id: &str,
        code: &str,
        defect: Option<crate::models::Defect>,
    ) -> Result<FeatureItem> {
        let mut project = self.load(id)?;
        let mut pending = Pending::default();
        let f = Self::set_defect_on(&mut project, &mut pending, code, defect)?;
        self.flush(id, &project, &pending)?;
        Ok(f)
    }

    /// Record that an item was sliced out of another (FEAT-054). `None` clears it.
    pub fn set_split_from(
        &self,
        id: &str,
        code: &str,
        parent: Option<String>,
    ) -> Result<FeatureItem> {
        let mut project = self.load(id)?;
        let mut pending = Pending::default();
        // A parent that does not exist would make the wave's scope-growth account fiction.
        if let Some(parent) = parent.as_deref().filter(|p| !p.trim().is_empty()) {
            project.feature(parent)?;
        }
        let feature = project.feature_mut(code)?;
        feature.split_from = parent.filter(|p| !p.trim().is_empty());
        feature.updated_at = now_rfc3339();
        let updated = feature.clone();
        pending.persist_features.insert(updated.code.clone());
        self.flush(id, &project, &pending)?;
        Ok(updated)
    }

    fn set_defect_on(
        project: &mut Project,
        pending: &mut Pending,
        code: &str,
        defect: Option<crate::models::Defect>,
    ) -> Result<FeatureItem> {
        // Whether a defect escaped is a fact about the board, not an opinion: it escaped if the
        // work that introduced it had already been called done when this was recorded. Deriving it
        // keeps the one quality ratio the board publishes out of reach of wishful self-reporting;
        // an explicit `true` still stands, for a defect whose origin is outside the board.
        let defect = defect.map(|mut d| {
            if !d.escaped
                && !d.introduced_by.trim().is_empty()
                && let Ok(origin) = project.feature(d.introduced_by.trim())
            {
                d.escaped = crate::graph::is_terminal_status(&project.config, &origin.status);
            }
            d
        });
        let feature = project.feature_mut(code)?;
        feature.defect = defect;
        feature.updated_at = now_rfc3339();
        let updated = feature.clone();
        pending.persist_features.insert(updated.code.clone());
        Ok(updated)
    }

    fn set_feature_definition_on(
        project: &mut Project,
        pending: &mut Pending,
        code: &str,
        definition: Option<crate::models::FeatureDefinition>,
    ) -> Result<FeatureItem> {
        let previous = project.feature(code)?.definition.clone();
        // Declared docs are board paths (FEAT-180): `.md` appended, and nothing that could name a
        // file outside the doc tree.
        let mut definition = definition;
        if let Some(def) = definition.as_mut() {
            for doc in &mut def.affects_docs {
                let path = std::path::Path::new(doc.trim());
                if doc.trim().is_empty()
                    || path.is_absolute()
                    || path
                        .components()
                        .any(|c| !matches!(c, std::path::Component::Normal(_)))
                {
                    return Err(CoreError::InvalidDocPath(doc.clone()));
                }
                *doc = crate::refs::doc_key(doc);
            }
        }
        let definition = match definition {
            None => None,
            Some(mut def) => {
                assign_requirement_ids(&mut def);
                // One spelling per tag (MNT-009): a tag added or changed is stored canonical, one
                // carried unchanged is kept, so a change of case never lapses an approval.
                crate::vocab::canonicalise_iso(previous.as_ref(), &mut def)?;
                // A manual test is a judgement test (FTR-039): at most one per item, and only for
                // what a person must judge. Only a new or renamed one is checked.
                crate::judgement::check_write(previous.as_ref(), &def)?;
                // Carry the approval record forward: a redefinition must LAPSE the approval, not erase
                // it. Erasing would lose who agreed to what, and would report "never approved" for an
                // item whose scope simply changed after a yes — the exact distinction that matters.
                if let Some(prev) = previous.as_ref() {
                    if def.approval.is_none() {
                        def.approval = prev.approval.clone();
                    }
                    if def.started_unapproved.trim().is_empty() {
                        def.started_unapproved = prev.started_unapproved.clone();
                    }
                    // The history and the sign-offs are append-only logs, so they too are carried:
                    // each entry keeps its `rev`, which is what reads it as lapsed once the content
                    // changed.
                    def.approvals =
                        merge_history(&prev.approvals, std::mem::take(&mut def.approvals));
                    def.signoffs = merge_history(&prev.signoffs, std::mem::take(&mut def.signoffs));
                }
                Some(def)
            }
        };
        if let Some(def) = definition.as_ref() {
            check_test_stages(&project.config.cadence, code, def)?;
        }
        let feature = project.feature_mut(code)?;
        feature.definition = definition;
        feature.updated_at = now_rfc3339();
        let updated = feature.clone();
        pending.persist_features.insert(updated.code.clone());
        Ok(updated)
    }

    /// Set a feature's scheduling attributes (FEAT-035), kept on a dedicated path so the broad
    /// `set_feature_attrs` signature (and its many call sites) is left untouched. `start` is an ISO
    /// date string (a `Some("")` clears it). `estimate` is effort in days (`Some(<= 0)` clears it).
    /// Either argument being `None` leaves that field unchanged.
    pub fn set_feature_schedule(
        &self,
        id: &str,
        code: &str,
        start: Option<String>,
        estimate: Option<f64>,
    ) -> Result<FeatureItem> {
        let mut project = self.load(id)?;
        let mut pending = Pending::default();
        project.feature(code)?; // ensure it exists
        let feature = project.feature_mut(code)?;
        if let Some(s) = start {
            let t = s.trim();
            feature.start = (!t.is_empty()).then(|| t.to_string());
        }
        if let Some(e) = estimate {
            feature.estimate_days = (e > 0.0).then_some(e);
        }
        feature.updated_at = now_rfc3339();
        let updated = feature.clone();
        pending.persist_features.insert(updated.code.clone());
        self.flush(id, &project, &pending)?;
        Ok(updated)
    }

    /// Move one test along the TDD lifecycle: planned → red → green (FEAT-051).
    ///
    /// Small and targeted on purpose: flipping a state must not require re-sending the whole
    /// definition, or the prose gets rewritten (and garbled) on every red-to-green cycle.
    /// `checked_rev` records the project revision the result was observed at, so a green that has
    /// since gone stale can be told from one that still holds.
    pub fn set_test_state(
        &self,
        id: &str,
        code: &str,
        requirement: &str,
        test: &str,
        state: crate::models::TestState,
        checked_rev: Option<&str>,
    ) -> Result<FeatureItem> {
        let mut project = self.load(id)?;
        let mut pending = Pending::default();
        let f = Self::set_test_state_on(
            &mut project,
            &mut pending,
            code,
            requirement,
            test,
            state,
            checked_rev,
        )?;
        self.flush(id, &project, &pending)?;
        Ok(f)
    }

    #[allow(clippy::too_many_arguments)]
    fn set_test_state_on(
        project: &mut Project,
        pending: &mut Pending,
        code: &str,
        requirement: &str,
        test: &str,
        state: crate::models::TestState,
        checked_rev: Option<&str>,
    ) -> Result<FeatureItem> {
        // A manual result before the item's build stage checks nothing that exists (DEF-076).
        crate::manual::refuse_before_build(project, code, requirement, test, state)?;
        let feature = project.feature_mut(code)?;
        let definition = feature
            .definition
            .as_mut()
            .ok_or_else(|| CoreError::Unsupported(format!("{code} has no definition")))?;
        let requirement_entry = definition
            .requirements
            .iter_mut()
            .find(|r| r.id == requirement)
            .ok_or_else(|| {
                CoreError::Unsupported(format!("{code} has no requirement '{requirement}'"))
            })?;
        let test_entry = requirement_entry
            .tests
            .iter_mut()
            .find(|t| t.name == test)
            .ok_or_else(|| {
                CoreError::Unsupported(format!(
                    "requirement {requirement} of {code} has no test '{test}'"
                ))
            })?;
        test_entry.state = state;
        if let Some(rev) = checked_rev {
            test_entry.checked_rev = rev.trim().to_string();
        }
        feature.updated_at = now_rfc3339();
        let updated = feature.clone();
        pending.persist_features.insert(updated.code.clone());
        Ok(updated)
    }

    /// Record agreement to an item's definition as it currently stands (FEAT-048).
    pub fn approve_feature(&self, id: &str, code: &str, by: &str) -> Result<FeatureItem> {
        self.approve_feature_as(id, code, by, "", "", None)
    }

    /// As [`Store::approve_feature`], recording where it was taken (DEF-028).
    pub fn approve_feature_as(
        &self,
        id: &str,
        code: &str,
        by: &str,
        origin: &str,
        delegation: &str,
        heard: Option<&crate::models::Heard>,
    ) -> Result<FeatureItem> {
        let mut project = self.load(id)?;
        let mut pending = Pending::default();
        let feature = project.feature_mut(code)?;
        let status = feature.status.clone();
        let definition = feature.definition.as_mut().ok_or_else(|| {
            CoreError::Unsupported(format!(
                "{code} has no definition to approve — write one with `kanbanr feature define`"
            ))
        })?;
        let at = now_rfc3339();
        let rev = definition.content_rev();
        // What this agreement covers (FTR-039), judged against the decision it replaces: a change
        // to tests only is recorded so, the rest as the whole definition.
        let scope = if definition.tests_only_change() {
            "tests"
        } else {
            ""
        };
        definition.approval = Some(crate::models::Approval {
            extra: Default::default(),
            by: by.to_string(),
            at: at.clone(),
            rev: rev.clone(),
            parts: definition.part_revs(),
            origin: origin.to_string(),
            delegation: delegation.to_string(),
            heard: heard.cloned(),
        });
        definition.approvals.push(crate::models::ApprovalEvent {
            extra: Default::default(),
            origin: origin.to_string(),
            delegation: delegation.to_string(),
            heard: heard.cloned(),
            at: at.clone(),
            by: by.to_string(),
            verdict: "approved".to_string(),
            reason: String::new(),
            rev,
            status,
            scope: scope.to_string(),
        });
        feature.updated_at = at;
        let updated = feature.clone();
        pending.persist_features.insert(updated.code.clone());
        self.flush(id, &project, &pending)?;
        Ok(updated)
    }

    /// Agree to a definition **after** the work was built (FEAT-080).
    ///
    /// Recorded as its own verdict rather than as an ordinary approval, because the gate exists to
    /// tell "we agreed, then built" from "we built, then agreed". With one verdict the record
    /// could not: twenty-nine items on this board were reconciled that way before the distinction
    /// existed, and each looks exactly like prior agreement.
    ///
    /// It refuses an item that never took the bypass — ratification answers a question that was
    /// actually asked, and offering it as a general shortcut around review would make the gate
    /// optional rather than explicit.
    pub fn ratify_feature(
        &self,
        id: &str,
        code: &str,
        by: &str,
        reason: &str,
    ) -> Result<FeatureItem> {
        self.ratify_feature_as(id, code, by, reason, "", "", None)
    }

    /// As [`Store::ratify_feature`], recording where it was taken (DEF-028).
    #[allow(clippy::too_many_arguments)]
    pub fn ratify_feature_as(
        &self,
        id: &str,
        code: &str,
        by: &str,
        reason: &str,
        origin: &str,
        delegation: &str,
        heard: Option<&crate::models::Heard>,
    ) -> Result<FeatureItem> {
        let mut project = self.load(id)?;
        let mut pending = Pending::default();
        let feature = project.feature_mut(code)?;
        let status = feature.status.clone();
        let definition = feature.definition.as_mut().ok_or_else(|| {
            CoreError::Unsupported(format!(
                "{code} has no definition to ratify — write one with `kanbanr feature define`"
            ))
        })?;
        if definition.started_unapproved.trim().is_empty() {
            return Err(CoreError::Unsupported(format!(
                "{code} did not start under a recorded bypass, so there is nothing to ratify. \
                 Use `kanbanr approve {code}` to agree to it."
            )));
        }
        let at = now_rfc3339();
        let rev = definition.content_rev();
        definition.approval = Some(crate::models::Approval {
            extra: Default::default(),
            by: by.to_string(),
            at: at.clone(),
            rev: rev.clone(),
            parts: definition.part_revs(),
            origin: origin.to_string(),
            delegation: delegation.to_string(),
            heard: heard.cloned(),
        });
        definition.approvals.push(crate::models::ApprovalEvent {
            extra: Default::default(),
            origin: origin.to_string(),
            delegation: delegation.to_string(),
            heard: heard.cloned(),
            at: at.clone(),
            by: by.to_string(),
            verdict: "ratified".to_string(),
            reason: reason.trim().to_string(),
            rev,
            status,
            scope: String::new(),
        });
        feature.updated_at = at;
        let updated = feature.clone();
        pending.persist_features.insert(updated.code.clone());
        self.flush(id, &project, &pending)?;
        Ok(updated)
    }

    /// Take back an approval (FEAT-069). The agreement goes; the record of it does not — an
    /// approval given and later withdrawn says more than no approval ever having existed, and the
    /// item returns to what is awaiting review, start gate and all.
    pub fn unapprove_feature(
        &self,
        id: &str,
        code: &str,
        by: &str,
        reason: &str,
    ) -> Result<FeatureItem> {
        self.unapprove_feature_as(id, code, by, reason, "")
    }

    /// As [`Store::unapprove_feature`], recording where it was taken (DEF-028).
    pub fn unapprove_feature_as(
        &self,
        id: &str,
        code: &str,
        by: &str,
        reason: &str,
        origin: &str,
    ) -> Result<FeatureItem> {
        // Taking an agreement back needs a reason, wherever it is asked from (FEAT-182 R-5): the
        // monitor's button enforced this, the store did not.
        if reason.trim().is_empty() {
            return Err(CoreError::Unsupported(
                "withdrawing an approval needs a reason — say why it no longer stands".into(),
            ));
        }
        let mut project = self.load(id)?;
        let mut pending = Pending::default();
        let feature = project.feature_mut(code)?;
        let status = feature.status.clone();
        let definition = feature
            .definition
            .as_mut()
            .ok_or_else(|| CoreError::Unsupported(format!("{code} has no definition")))?;
        if definition.approval.is_none() {
            // When the last verdict was a withdrawal, say who made it, when and from where.
            let first = definition
                .approvals
                .last()
                .filter(|e| e.verdict == "withdrawn")
                .map(|e| {
                    let earlier = crate::origin::Earlier {
                        what: "withdrawn".into(),
                        by: e.by.clone(),
                        at: e.at.clone(),
                        origin: e.origin.clone(),
                    };
                    format!(" ({})", earlier.sentence())
                })
                .unwrap_or_default();
            return Err(CoreError::Unsupported(format!(
                "{code} is not approved, so there is nothing to withdraw{first}"
            )));
        }
        let at = now_rfc3339();
        let rev = definition.content_rev();
        definition.approval = None;
        definition.approvals.push(crate::models::ApprovalEvent {
            extra: Default::default(),
            delegation: String::new(),
            heard: None,
            origin: origin.to_string(),
            at: at.clone(),
            by: by.to_string(),
            verdict: "withdrawn".to_string(),
            reason: reason.trim().to_string(),
            rev,
            status,
            scope: String::new(),
        });
        feature.updated_at = at;
        let updated = feature.clone();
        pending.persist_features.insert(updated.code.clone());
        self.flush(id, &project, &pending)?;
        Ok(updated)
    }

    /// Record sign-off `signoff` on an item (FEAT-114): who gave it, when, and the definition it
    /// covered. Appended, never overwritten; a later one with the same name supersedes it for gates.
    pub fn signoff_feature(
        &self,
        id: &str,
        code: &str,
        signoff: &str,
        by: &str,
        note: &str,
        doc: &str,
    ) -> Result<FeatureItem> {
        self.signoff_feature_as(id, code, signoff, by, note, doc, "")
    }

    /// As [`Store::signoff_feature`], recording where it was taken (DEF-028).
    #[allow(clippy::too_many_arguments)]
    pub fn signoff_feature_as(
        &self,
        id: &str,
        code: &str,
        signoff: &str,
        by: &str,
        note: &str,
        doc: &str,
        origin: &str,
    ) -> Result<FeatureItem> {
        self.signoff_feature_reported_as(id, code, signoff, by, note, doc, origin)
            .map(|(f, _)| f)
    }

    /// As [`Store::signoff_feature`], also returning why the sign-off did not finish an item whose
    /// tasks are all done, when it did not (DEF-019): the same words `task` shows.
    pub fn signoff_feature_reported(
        &self,
        id: &str,
        code: &str,
        signoff: &str,
        by: &str,
        note: &str,
        doc: &str,
    ) -> Result<(FeatureItem, Option<String>)> {
        self.signoff_feature_reported_as(id, code, signoff, by, note, doc, "")
    }

    /// As [`Store::signoff_feature_reported`], recording where it was taken (DEF-028).
    #[allow(clippy::too_many_arguments)]
    pub fn signoff_feature_reported_as(
        &self,
        id: &str,
        code: &str,
        signoff: &str,
        by: &str,
        note: &str,
        doc: &str,
        origin: &str,
    ) -> Result<(FeatureItem, Option<String>)> {
        self.signoff_feature_checked_as(id, code, signoff, by, note, doc, origin, "", &[], None)
    }

    /// As [`Store::signoff_feature_reported_as`], recording the flagged texts the person settled
    /// (FTR-013).
    #[allow(clippy::too_many_arguments)]
    pub fn signoff_feature_checked_as(
        &self,
        id: &str,
        code: &str,
        signoff: &str,
        by: &str,
        note: &str,
        doc: &str,
        origin: &str,
        delegation: &str,
        checked: &[crate::models::Checked],
        heard: Option<&crate::models::Heard>,
    ) -> Result<(FeatureItem, Option<String>)> {
        self.signoff_feature_pinned_as(
            id,
            code,
            signoff,
            by,
            note,
            doc,
            origin,
            delegation,
            checked,
            &Default::default(),
            heard,
        )
    }

    /// As [`Store::signoff_feature_checked_as`], recording the item's branches and their tips
    /// (DEF-046): a `docs-folded` sign-off lapses when any of them moves on.
    #[allow(clippy::too_many_arguments)]
    pub fn signoff_feature_pinned_as(
        &self,
        id: &str,
        code: &str,
        signoff: &str,
        by: &str,
        note: &str,
        doc: &str,
        origin: &str,
        delegation: &str,
        checked: &[crate::models::Checked],
        branch_heads: &std::collections::BTreeMap<String, String>,
        heard: Option<&crate::models::Heard>,
    ) -> Result<(FeatureItem, Option<String>)> {
        self.signoff_feature_located_as(
            id,
            code,
            signoff,
            by,
            note,
            doc,
            origin,
            delegation,
            checked,
            branch_heads,
            "",
            &Default::default(),
            heard,
        )
    }

    /// As [`Store::signoff_feature_pinned_as`], recording the position the item resolved to and
    /// the blob id of each repository doc read there (FTR-004): what was signed can be opened
    /// again. Both are empty when the sign-off was given without the code repository.
    #[allow(clippy::too_many_arguments)]
    pub fn signoff_feature_located_as(
        &self,
        id: &str,
        code: &str,
        signoff: &str,
        by: &str,
        note: &str,
        doc: &str,
        origin: &str,
        delegation: &str,
        checked: &[crate::models::Checked],
        branch_heads: &std::collections::BTreeMap<String, String>,
        position: &str,
        docs_read: &std::collections::BTreeMap<String, String>,
        heard: Option<&crate::models::Heard>,
    ) -> Result<(FeatureItem, Option<String>)> {
        let signoff = signoff.trim();
        if signoff.is_empty() {
            return Err(CoreError::Unsupported(
                "a sign-off needs a name (e.g. design-review)".into(),
            ));
        }
        if by.trim().is_empty() {
            return Err(CoreError::Unsupported(
                "a sign-off must say who gave it — set a commit identity with `kanbanr identity`"
                    .into(),
            ));
        }
        let mut project = self.load(id)?;
        let mut pending = Pending::default();
        let pins_spec = project.config.signoff_pins_spec(signoff);
        let feature = project.feature_mut(code)?;
        let status = feature.status.clone();
        // A sign-off whose gate asks for spec sections pins the whole spec and keeps its text.
        let mut spec_rev = String::new();
        if pins_spec {
            let (text, rev) = crate::readiness::spec_pin(&feature.specification);
            if !rev.is_empty() {
                // New pins go under the item's current code (FTR-056).
                pending
                    .pins
                    .insert(self.pin_path(id, &feature.code, &rev), text);
                spec_rev = rev;
            }
        }
        let definition = feature.definition.as_mut().ok_or_else(|| {
            CoreError::Unsupported(format!(
                "{code} has no definition to sign off — a sign-off covers a definition, so write one \
                 with `kanbanr feature define`"
            ))
        })?;
        let at = now_rfc3339();
        let rev = definition.content_rev();
        definition.signoffs.push(crate::models::Signoff {
            extra: Default::default(),
            id: signoff.to_string(),
            by: by.trim().to_string(),
            at: at.clone(),
            rev,
            parts: definition.part_revs(),
            spec_rev,
            note: note.trim().to_string(),
            doc: doc.trim().to_string(),
            status,
            origin: origin.to_string(),
            delegation: delegation.to_string(),
            checked: checked.to_vec(),
            branch_heads: branch_heads.clone(),
            position: position.to_string(),
            docs_read: docs_read.clone(),
            heard: heard.cloned(),
            ..Default::default()
        });
        feature.updated_at = at;
        let mut updated = feature.clone();
        pending.persist_features.insert(updated.code.clone());
        // The sign-off may have been the last thing holding finished work (FEAT-204): finish it as
        // the last task would have, through the same gates and holds.
        let mut held = None;
        if updated.all_tasks_completed() {
            let charter = crate::charter::load(self, id)?;
            let ctx = crate::readiness::Context::load(self, id, &project.config);
            (updated, held) =
                Self::auto_advance_on(&mut project, &mut pending, &charter, &ctx, code)?;
        }
        self.flush(id, &project, &pending)?;
        Ok((updated, held))
    }

    /// Withdraw sign-off `signoff` on an item (FEAT-182): appends a withdrawal, keeping the earlier
    /// entry as history, after which the sign-off no longer counts. Needs a reason. A lapsed
    /// sign-off can be withdrawn too — that records that the agreement was wrong, not merely old.
    pub fn withdraw_signoff(
        &self,
        id: &str,
        code: &str,
        signoff: &str,
        by: &str,
        reason: &str,
    ) -> Result<FeatureItem> {
        self.withdraw_signoff_as(id, code, signoff, by, reason, "")
    }

    /// As [`Store::withdraw_signoff`], recording where it was taken (DEF-028).
    pub fn withdraw_signoff_as(
        &self,
        id: &str,
        code: &str,
        signoff: &str,
        by: &str,
        reason: &str,
        origin: &str,
    ) -> Result<FeatureItem> {
        let signoff = signoff.trim();
        if reason.trim().is_empty() {
            return Err(CoreError::Unsupported(
                "withdrawing a sign-off needs a reason — say why it no longer stands".into(),
            ));
        }
        if by.trim().is_empty() {
            return Err(CoreError::Unsupported(
                "a withdrawal must say who made it — set a commit identity with `kanbanr identity`"
                    .into(),
            ));
        }
        let mut project = self.load(id)?;
        let mut pending = Pending::default();
        let feature = project.feature_mut(code)?;
        let status = feature.status.clone();
        let definition = feature
            .definition
            .as_mut()
            .ok_or_else(|| CoreError::Unsupported(format!("{code} has no definition")))?;
        match definition.signoff_latest(signoff) {
            None => {
                return Err(CoreError::Unsupported(format!(
                    "{code} has no sign-off '{signoff}' to withdraw"
                )));
            }
            Some(s) if !s.verdict.is_given() => {
                let earlier = crate::origin::Earlier {
                    what: "withdrawn".into(),
                    by: s.by.clone(),
                    at: s.at.clone(),
                    origin: s.origin.clone(),
                };
                return Err(CoreError::Unsupported(format!(
                    "sign-off '{signoff}' on {code} is already withdrawn: {}",
                    earlier.sentence()
                )));
            }
            Some(_) => {}
        }
        let at = now_rfc3339();
        definition.signoffs.push(crate::models::Signoff {
            id: signoff.to_string(),
            by: by.trim().to_string(),
            at: at.clone(),
            rev: String::new(),
            status,
            verdict: crate::models::SignoffVerdict::Withdrawn,
            reason: reason.trim().to_string(),
            origin: origin.to_string(),
            ..Default::default()
        });
        feature.updated_at = at;
        let updated = feature.clone();
        pending.persist_features.insert(updated.code.clone());
        self.flush(id, &project, &pending)?;
        Ok(updated)
    }

    /// Move a feature through its target status's gate (FEAT-048, FEAT-113). `reason` overrides a
    /// blocking gate, and is recorded.
    pub fn move_feature_approved(
        &self,
        id: &str,
        code: &str,
        to: &str,
        reason: Option<&str>,
    ) -> Result<FeatureItem> {
        self.move_feature_gated(id, code, to, reason)
            .map(|(f, _)| f)
    }

    /// As [`Store::move_feature_approved`], also returning what a gate reported without blocking:
    /// its `warns`, a `warn`-enforced gate's gaps, or the gaps an override passed over.
    pub fn move_feature_gated(
        &self,
        id: &str,
        code: &str,
        to: &str,
        reason: Option<&str>,
    ) -> Result<(FeatureItem, Vec<crate::readiness::Gap>)> {
        self.move_feature_gated_in_as(id, code, to, reason, None, "")
    }

    /// As [`Store::move_feature_gated`], judged with the code repository (DEF-046), so a
    /// `docs-folded` sign-off the item's branch moved on from counts as lapsed.
    pub fn move_feature_gated_in(
        &self,
        id: &str,
        code: &str,
        to: &str,
        reason: Option<&str>,
        repo: Option<&std::path::Path>,
    ) -> Result<(FeatureItem, Vec<crate::readiness::Gap>)> {
        self.move_feature_gated_in_as(id, code, to, reason, repo, "")
    }

    /// As [`Store::move_feature_gated`], recording `origin` (`monitor`, `conversation`,
    /// `terminal`, `delegated`) on the transition an override marks (DEF-043), so an override
    /// Claude made waits for the person to ratify it.
    pub fn move_feature_gated_as(
        &self,
        id: &str,
        code: &str,
        to: &str,
        reason: Option<&str>,
        origin: &str,
    ) -> Result<(FeatureItem, Vec<crate::readiness::Gap>)> {
        self.move_feature_gated_in_as(id, code, to, reason, None, origin)
    }

    /// As [`Store::move_feature_gated_as`], judged with the code repository (DEF-046).
    pub fn move_feature_gated_in_as(
        &self,
        id: &str,
        code: &str,
        to: &str,
        reason: Option<&str>,
        repo: Option<&std::path::Path>,
        origin: &str,
    ) -> Result<(FeatureItem, Vec<crate::readiness::Gap>)> {
        let mut project = self.load(id)?;
        let mut pending = Pending::default();
        let charter = crate::charter::load(self, id)?;
        let ctx = crate::readiness::Context::load_in(self, id, &project.config, repo);
        let (f, warnings) = Self::gated_move_on(
            &mut project,
            &mut pending,
            &charter,
            &ctx,
            code,
            to,
            reason,
            false,
            origin,
        )?;
        self.flush(id, &project, &pending)?;
        Ok((f, warnings))
    }

    /// The move a cut makes: as [`Store::move_feature_gated`], through the same gate, but an item
    /// planned into the release being cut is not held for it (DEF-019). Only the cut calls this.
    pub(crate) fn move_feature_for_cut(
        &self,
        id: &str,
        code: &str,
        to: &str,
    ) -> Result<FeatureItem> {
        let mut project = self.load(id)?;
        let mut pending = Pending::default();
        let charter = crate::charter::load(self, id)?;
        let ctx = crate::readiness::Context::load(self, id, &project.config);
        let (f, _) = Self::gated_move_on(
            &mut project,
            &mut pending,
            &charter,
            &ctx,
            code,
            to,
            None,
            true,
            "",
        )?;
        self.flush(id, &project, &pending)?;
        Ok(f)
    }

    /// What moving `code` to `to` would meet, without moving it (FEAT-190): the status, the edge
    /// and the gate, judged exactly as the move judges them. A move that would merge a branch first
    /// asks this, so a refused move never leaves a merge behind.
    pub fn gate_preview(
        &self,
        id: &str,
        code: &str,
        to: &str,
        reason: Option<&str>,
    ) -> Result<Vec<crate::readiness::Gap>> {
        self.gate_preview_in(id, code, to, reason, None)
    }

    /// As [`Store::gate_preview`], judged with the code repository (DEF-046).
    pub fn gate_preview_in(
        &self,
        id: &str,
        code: &str,
        to: &str,
        reason: Option<&str>,
        repo: Option<&std::path::Path>,
    ) -> Result<Vec<crate::readiness::Gap>> {
        let project = self.load(id)?;
        if !project.config.has_status(to) {
            return Err(CoreError::UnknownStatus(to.to_string()));
        }
        let (from, kind) = {
            let f = project.feature(code)?;
            (f.status.clone(), f.kind.clone())
        };
        if !project
            .config
            .transition_allowed_for(&from, to, kind.as_deref())
        {
            return Err(CoreError::TransitionNotAllowed {
                via: project.config.path_note(code, &from, kind.as_deref()),
                from,
                to: to.to_string(),
            });
        }
        let charter = crate::charter::load(self, id)?;
        let ctx = crate::readiness::Context::load_in(self, id, &project.config, repo);
        let reason = reason.map(str::trim).filter(|r| !r.is_empty());
        Ok(Self::check_gate(&project, &charter, &ctx, code, to, reason)?.warnings)
    }

    /// The one gated move, shared by the route and the batch path — the batch is the primary way
    /// work is started, so exempting it would make every gate decorative.
    #[allow(clippy::too_many_arguments)]
    fn gated_move_on(
        project: &mut Project,
        pending: &mut Pending,
        charter: &crate::Charter,
        ctx: &crate::readiness::Context,
        code: &str,
        to: &str,
        reason: Option<&str>,
        cut: bool,
        origin: &str,
    ) -> Result<(FeatureItem, Vec<crate::readiness::Gap>)> {
        let reason = reason.map(str::trim).filter(|r| !r.is_empty());
        // A person's own move to an end status of an item that waits for its release's cut needs
        // a reason, as a gate override does (DEF-019). The cut itself is exempt, and so is
        // integrating the item into its own open release's branch: that is the step that makes the
        // release ready, not finishing the item ahead of the cut (DEF-077).
        let cut_wait = if !cut && crate::graph::is_finished_work(&project.config, to) {
            let feature = project.feature(code)?;
            crate::graph::waits_for_cut(&project.config, &ctx.unshipped_releases, feature).filter(
                |_| {
                    !crate::gitmodel::integrates_into_release(
                        &project.config,
                        &ctx.releases,
                        ctx.branch_facts(),
                        feature,
                        to,
                    )
                },
            )
        } else {
            None
        };
        if reason.is_none()
            && let Some(v) = cut_wait.as_ref()
        {
            return Err(CoreError::Unsupported(format!(
                "{code} is planned into {v}, which has not been cut: it reaches {to} when {v} \
                 ships. To move it yourself, give a reason (--override <reason>)"
            )));
        }
        let outcome = Self::check_gate(project, charter, ctx, code, to, reason)?;
        // A move made with a stated reason to override is a bypass, and stays one until someone
        // approves or ratifies what was built (FEAT-048, FEAT-080) — recorded only when a blocking
        // gate was overridden or the cut-wait needed the reason (DEF-056). An override a gate did
        // not need is said, not recorded.
        let reason_needed = outcome.overrode || cut_wait.is_some();
        let unneeded = reason.filter(|_| !reason_needed);
        let reason = reason.filter(|_| reason_needed);
        if let Some(reason) = reason
            && let Ok(feature) = project.feature_mut(code)
            && let Some(def) = feature.definition.as_mut()
        {
            def.started_unapproved = reason.to_string();
        }
        let f = Self::move_feature_on(project, pending, code, to)?;
        let mut warnings = outcome.warnings;
        if unneeded.is_some() {
            warnings.push(crate::readiness::Gap {
                check: crate::readiness::Check::Bypass,
                requirement: None,
                level: crate::readiness::Level::Warning,
                label: "override not needed".into(),
                message: format!(
                    "the gate was met: {code} moved to {to} without an override, and nothing \
                     waits to be ratified"
                ),
            });
        }
        let defaults = Self::add_default_docs(project, code, to);
        let f = match (reason, defaults) {
            (None, None) => f,
            (reason, defaults) => {
                let feature = project.feature_mut(code)?;
                if let Some(reason) = reason
                    && let Some(last) = feature.history.last_mut().filter(|t| t.to == to)
                {
                    last.override_reason = Some(reason.to_string());
                    last.origin = origin.to_string();
                }
                warnings.extend(defaults.and_then(|d| d.err()));
                feature.clone()
            }
        };
        Ok((f, warnings))
    }

    /// Add the docs every item entering `to` must list to `code`'s `affects_docs` (FEAT-197), so
    /// the stage's views are part of its fold-in. Approval does not lapse: which docs the work
    /// touches is not part of what was agreed. `None` when the stage names no docs; `Ok` when the
    /// item lists them now; `Err` with a warning when it has no definition to record them in.
    fn add_default_docs(
        project: &mut Project,
        code: &str,
        to: &str,
    ) -> Option<std::result::Result<(), crate::readiness::Gap>> {
        let defaults = project.config.default_affects_docs(to);
        if defaults.is_empty() {
            return None;
        }
        let feature = project.feature_mut(code).ok()?;
        let Some(def) = feature.definition.as_mut() else {
            return Some(Err(crate::readiness::Gap {
                check: crate::readiness::Check::DocsUpdated,
                requirement: None,
                level: crate::readiness::Level::Warning,
                label: "default docs not recorded".into(),
                message: format!(
                    "{code} has no definition: the stage's default docs ({}) are not recorded",
                    defaults.join(", ")
                ),
            }));
        };
        for doc in defaults {
            if !def
                .affects_docs
                .iter()
                .any(|d| crate::refs::doc_key(d) == doc)
            {
                def.affects_docs.push(doc);
            }
        }
        Some(Ok(()))
    }

    /// Evaluate the gate of `to` for `code` (FEAT-113). Adoption is never retroactive: a project with
    /// no charter has not taken up the method, and items created before the charter was adopted
    /// predate it — gating either would make upgrading kanbanr break every board in existence.
    pub(crate) fn check_gate(
        project: &Project,
        charter: &crate::Charter,
        ctx: &crate::readiness::Context,
        code: &str,
        to: &str,
        reason: Option<&str>,
    ) -> Result<GateOutcome> {
        let pass = GateOutcome::default();
        // With no adopted charter the gates are not enforced, but the project should learn that:
        // the gate is judged as usual and what it would have refused comes back as one warning.
        // Nothing is said when the move would have passed, so the warning never fires on everything.
        let no_charter = charter.adopted_at.trim().is_empty();
        let feature = project.feature(code)?;
        if !no_charter && crate::before(&feature.created_at, &charter.adopted_at) {
            return Ok(pass);
        }
        let gates = project.config.effective_gates();
        // A kind's path (FTR-019): the method parts it leaves out are not asked of it, and its
        // first move off the starting stage asks the path's own conditions as well.
        let path = project.config.path_for(feature.kind.as_deref());
        let mut gate = gates
            .get(to)
            .filter(|g| g.applies_to(feature.kind.as_deref()))
            .cloned();
        if let (Some(path), Some(gate)) = (path, gate.as_mut()) {
            crate::method::strip_gate(gate, &path.method_off);
        }
        let first_move = feature.status == project.config.default_state;
        if first_move {
            let extra = project
                .config
                .first_move_requires(feature.kind.as_deref(), to);
            if !extra.is_empty() {
                let gate = gate.get_or_insert_with(Default::default);
                for c in extra {
                    if !gate.requires.contains(&c) {
                        gate.requires.push(c);
                    }
                }
            }
        }
        let Some(gate) = gate else {
            return Ok(pass);
        };
        // There are no goals to judge against without a charter, so the goal checks are left out.
        let goal_ids = charter.goal_ids();
        let known = (!no_charter).then_some(&goal_ids);
        // Judged as if the item were already there (FEAT-197): what a stage asks of its items
        // applies to the item entering it.
        let mut failing =
            crate::readiness::evaluate_entering(feature, known, &gate.requires, ctx, to);
        // A system baseline changed since it was accepted warns, never blocks (FTR-006).
        let said = crate::readiness::never_blocks(&mut failing);
        failing.extend(crate::readiness::additions_gap(
            feature,
            &gate.requires,
            &gate.signoffs,
            ctx,
            to,
        ));
        failing.extend(crate::readiness::signoff_gaps_in(
            project,
            feature,
            &gate.signoffs,
            ctx,
        ));
        if no_charter {
            failing.retain(|g| {
                !matches!(
                    g.check,
                    crate::readiness::Check::Goals | crate::readiness::Check::GoalsKnown
                )
            });
            if failing.is_empty() {
                return Ok(pass);
            }
            let missing: Vec<&str> = failing.iter().map(|g| g.message.as_str()).collect();
            return Ok(GateOutcome {
                overrode: false,
                warnings: vec![crate::readiness::Gap {
                    check: crate::readiness::Check::Definition,
                    requirement: None,
                    level: crate::readiness::Level::Warning,
                    label: "no charter".into(),
                    message: format!(
                        "no charter, so gates are not enforced; this move would have needed: {}. \
                         Turn them on: kanbanr charter set",
                        missing.join("; ")
                    ),
                }],
            });
        }
        let mut warnings = said;
        warnings.extend(crate::readiness::evaluate_entering(
            feature,
            known,
            &gate.warns,
            ctx,
            to,
        ));
        // Said at the move, never enforced (DEF-075).
        warnings.extend(crate::readiness::undeclared_docs_warning(
            &project.id,
            feature,
            to,
            &gate,
        ));
        if failing.is_empty() {
            return Ok(GateOutcome {
                warnings,
                overrode: false,
            });
        }
        let blocks = gate.enforce == crate::config::Enforce::Block;
        if blocks && reason.is_none() {
            let missing: Vec<&str> = failing.iter().map(|g| g.message.as_str()).collect();
            return Err(CoreError::Unsupported(format!(
                "cannot move {code} to '{to}': {}. To proceed anyway, record why with \
                 --override \"<reason>\"",
                missing.join("; ")
            )));
        }
        warnings.extend(failing);
        // Only a blocking gate that was passed with a reason was overridden: a `warn` gate's
        // failing checks are reported and override nothing.
        Ok(GateOutcome {
            warnings,
            overrode: blocks && reason.is_some(),
        })
    }

    pub fn move_feature(&self, id: &str, code: &str, to: &str) -> Result<FeatureItem> {
        let mut project = self.load(id)?;
        let mut pending = Pending::default();
        let f = Self::move_feature_on(&mut project, &mut pending, code, to)?;
        self.flush(id, &project, &pending)?;
        Ok(f)
    }

    fn move_feature_on(
        project: &mut Project,
        pending: &mut Pending,
        code: &str,
        to: &str,
    ) -> Result<FeatureItem> {
        if !project.config.has_status(to) {
            return Err(CoreError::UnknownStatus(to.to_string()));
        }
        let config = project.config.clone();
        let feature = project.feature_mut(code)?;
        let from = feature.status.clone();
        if !config.transition_allowed_for(&from, to, feature.kind.as_deref()) {
            return Err(CoreError::TransitionNotAllowed {
                via: config.path_note(code, &from, feature.kind.as_deref()),
                from,
                to: to.to_string(),
            });
        }
        let at = now_rfc3339();
        if from != to {
            feature.history.push(crate::models::Transition {
                extra: Default::default(),
                at: at.clone(),
                from: from.clone(),
                to: to.to_string(),
                recorded_at: String::new(),
                override_reason: None,
                origin: String::new(),
                merge_commit: String::new(),
            });
        }
        feature.status = to.to_string();
        feature.updated_at = at;
        let updated = feature.clone();
        pending.persist_features.insert(updated.code.clone());
        if from != to {
            pending.remove_features.insert((from, code.to_string()));
        }
        Ok(updated)
    }

    // ---- todo-list & task ops ------------------------------------------------------------

    /// Add a persistent todo-list to a feature (codes auto-generate as TL-001, TL-002, …).
    pub fn add_todo_list(
        &self,
        id: &str,
        feature: &str,
        description: &str,
        todo_code: Option<String>,
    ) -> Result<TodoList> {
        let mut project = self.load(id)?;
        let mut pending = Pending::default();
        let l =
            Self::add_todo_list_on(&mut project, &mut pending, feature, description, todo_code)?;
        self.flush(id, &project, &pending)?;
        Ok(l)
    }

    fn add_todo_list_on(
        project: &mut Project,
        pending: &mut Pending,
        feature: &str,
        description: &str,
        todo_code: Option<String>,
    ) -> Result<TodoList> {
        let f = project.feature_mut(feature)?;
        let existing: Vec<String> = f.todo_lists.iter().map(|l| l.code.clone()).collect();
        let todo_code = match todo_code {
            Some(c) => c,
            None => validate::next_code("TL", &existing),
        };
        if !validate::valid_name(&todo_code) {
            return Err(CoreError::InvalidName(todo_code));
        }
        if existing.iter().any(|c| c == &todo_code) {
            return Err(CoreError::TodoListExists(todo_code, feature.to_string()));
        }
        let list = TodoList {
            extra: Default::default(),
            code: todo_code,
            description: description.to_string(),
            tasks: Vec::new(),
            created_at: now_rfc3339(),
        };
        f.todo_lists.push(list.clone());
        f.updated_at = now_rfc3339();
        pending.persist_features.insert(f.code.clone());
        Ok(list)
    }

    /// Add a task to a specific todo-list of a feature, with what `fields` records about it
    /// (FTR-060): the tasks it waits on, the files it writes and reads, its estimate. A ref that
    /// does not resolve, or that closes a cycle, is refused and nothing is written.
    pub fn add_task(
        &self,
        id: &str,
        feature: &str,
        todo: &str,
        text: &str,
        key: Option<String>,
        fields: &TaskFields,
    ) -> Result<Task> {
        let mut project = self.load(id)?;
        let mut pending = Pending::default();
        let t = Self::add_task_on(&mut project, &mut pending, feature, todo, text, key, fields)?;
        if fields.depends_on.as_ref().is_some_and(|d| !d.is_empty()) {
            self.check_task_refs(id, &project, &[(feature, todo, &t.key)])?;
        }
        self.flush(id, &project, &pending)?;
        Ok(t)
    }

    fn add_task_on(
        project: &mut Project,
        pending: &mut Pending,
        feature: &str,
        todo: &str,
        text: &str,
        key: Option<String>,
        fields: &TaskFields,
    ) -> Result<Task> {
        let pid = project.id.clone();
        let f = project.feature_mut(feature)?;
        let code = f.code.clone();
        let list = f
            .todo_lists
            .iter_mut()
            .find(|l| l.code == todo)
            .ok_or_else(|| CoreError::TodoListNotFound(todo.to_string(), feature.to_string()))?;
        let existing: Vec<String> = list.tasks.iter().map(|t| t.key.clone()).collect();
        let key = match key {
            Some(k) => k,
            None => validate::next_task_key(&existing),
        };
        if existing.iter().any(|k| k == &key) {
            return Err(CoreError::TaskExists(key, todo.to_string()));
        }
        let mut task = Task {
            extra: Default::default(),
            key,
            text: text.to_string(),
            state: TaskState::NotStarted,
            changed_at: None,
            depends_on: vec![],
            writes: vec![],
            reads: vec![],
            estimate_h: None,
        };
        let fields = TaskFields {
            text: None,
            ..fields.clone()
        };
        fields.apply(&mut task, &pid, &code, todo)?;
        list.tasks.push(task.clone());
        f.updated_at = now_rfc3339();
        pending.persist_features.insert(f.code.clone());
        Ok(task)
    }

    /// Change what a task records (FTR-060): its text, the tasks it waits on, the files it writes
    /// and reads, its estimate. A field `fields` leaves `None` stays; an empty value clears it. A
    /// Completed task may still be edited; its state is never changed here. Paths and the estimate
    /// are checked, and the refs resolved against the task graph: an unknown task or a cycle is
    /// refused and nothing is written.
    pub fn edit_task(
        &self,
        id: &str,
        feature: &str,
        todo: &str,
        key: &str,
        fields: &TaskFields,
    ) -> Result<Task> {
        let mut project = self.load(id)?;
        let mut pending = Pending::default();
        let t = Self::edit_task_on(&mut project, &mut pending, feature, todo, key, fields)?;
        if fields.depends_on.is_some() {
            self.check_task_refs(id, &project, &[(feature, todo, key)])?;
        }
        self.flush(id, &project, &pending)?;
        Ok(t)
    }

    fn edit_task_on(
        project: &mut Project,
        pending: &mut Pending,
        feature: &str,
        todo: &str,
        key: &str,
        fields: &TaskFields,
    ) -> Result<Task> {
        let pid = project.id.clone();
        let f = project.feature_mut(feature)?;
        let code = f.code.clone();
        let list = f
            .todo_lists
            .iter_mut()
            .find(|l| l.code == todo)
            .ok_or_else(|| CoreError::TodoListNotFound(todo.to_string(), feature.to_string()))?;
        let task = list
            .tasks
            .iter_mut()
            .find(|t| t.key == key)
            .ok_or_else(|| CoreError::TaskNotFound(key.to_string(), todo.to_string()))?;
        let mut edited = task.clone();
        fields.apply(&mut edited, &pid, &code, todo)?;
        *task = edited.clone();
        f.updated_at = now_rfc3339();
        pending.persist_features.insert(f.code.clone());
        Ok(edited)
    }

    /// The refs of each `(feature, todo, key)` task resolve in the task graph of `project` as it
    /// stands in memory, and no cycle runs through them (FTR-060).
    fn check_task_refs(
        &self,
        id: &str,
        project: &Project,
        tasks: &[(&str, &str, &str)],
    ) -> Result<()> {
        let graph = crate::taskgraph::TaskGraph::build(self, id, Some(project))?;
        for (feature, todo, key) in tasks {
            let code = project.feature(feature)?.code.clone();
            graph.validate_task(&crate::taskgraph::TaskId {
                project: id.to_string(),
                code,
                todo: todo.to_string(),
                key: key.to_string(),
            })?;
        }
        Ok(())
    }

    /// Set a task's state within a todo-list. When every task across all of the feature's
    /// todo-lists is Completed, auto-move the feature to a "Completed" status if allowed.
    pub fn set_task_state(
        &self,
        id: &str,
        feature: &str,
        todo: &str,
        key: &str,
        state: TaskState,
    ) -> Result<FeatureItem> {
        self.set_task_state_reported(id, feature, todo, key, state)
            .map(|(f, _)| f)
    }

    /// As [`Store::set_task_state`], also saying why a finished item did NOT advance, when its end
    /// status's gate held it back (FEAT-115).
    pub fn set_task_state_reported(
        &self,
        id: &str,
        feature: &str,
        todo: &str,
        key: &str,
        state: TaskState,
    ) -> Result<(FeatureItem, Option<String>)> {
        self.set_task_state_held(id, feature, todo, key, state, None)
    }

    /// [`Store::set_task_state_reported`], with the item's auto-advance held when `hold` is given
    /// (FEAT-214: under an agent scope the coordinator moves items). Held, the item stays where it
    /// is; when its tasks are all done, `hold` is returned as the reason it stayed.
    pub fn set_task_state_held(
        &self,
        id: &str,
        feature: &str,
        todo: &str,
        key: &str,
        state: TaskState,
        hold: Option<&str>,
    ) -> Result<(FeatureItem, Option<String>)> {
        self.set_task_state_reporting(id, feature, todo, key, state, hold, &TaskReport::default())
    }

    /// [`Store::set_task_state_held`], with what the agent reports kept on the change's task log
    /// event (FTR-061).
    #[allow(clippy::too_many_arguments)]
    pub fn set_task_state_reporting(
        &self,
        id: &str,
        feature: &str,
        todo: &str,
        key: &str,
        state: TaskState,
        hold: Option<&str>,
        report: &TaskReport,
    ) -> Result<(FeatureItem, Option<String>)> {
        let mut project = self.load(id)?;
        let mut pending = Pending::default();
        Self::set_task_state_on(
            &mut project,
            &mut pending,
            feature,
            todo,
            key,
            state,
            report,
        )?;
        let out = match hold {
            Some(hold) => Self::held_on(&project, feature, hold)?,
            None => {
                let charter = crate::charter::load(self, id)?;
                let ctx = crate::readiness::Context::load(self, id, &project.config);
                Self::auto_advance_on(&mut project, &mut pending, &charter, &ctx, feature)?
            }
        };
        self.flush(id, &project, &pending)?;
        Ok(out)
    }

    /// The item as it stands, with `hold` as why it stayed when its tasks are all done (FEAT-214).
    fn held_on(
        project: &Project,
        feature: &str,
        hold: &str,
    ) -> Result<(FeatureItem, Option<String>)> {
        let f = project.feature(feature)?.clone();
        let held = f.all_tasks_completed().then(|| hold.to_string());
        Ok((f, held))
    }

    /// Set one task's state. Whether the item then finishes is a separate step,
    /// [`Store::auto_advance_on`], so a batch can take it once, after its last operation
    /// (FEAT-156): judged between operations, a batch that ticks the last task and then adds open
    /// ones completed the item for a moment — long enough to move it.
    fn set_task_state_on(
        project: &mut Project,
        pending: &mut Pending,
        feature: &str,
        todo: &str,
        key: &str,
        state: TaskState,
        report: &TaskReport,
    ) -> Result<()> {
        let f = project.feature_mut(feature)?;
        let list = f
            .todo_lists
            .iter_mut()
            .find(|l| l.code == todo)
            .ok_or_else(|| CoreError::TodoListNotFound(todo.to_string(), feature.to_string()))?;
        let task = list
            .tasks
            .iter_mut()
            .find(|t| t.key == key)
            .ok_or_else(|| CoreError::TaskNotFound(key.to_string(), todo.to_string()))?;
        let from = task.state;
        task.state = state;
        // When it changed (FEAT-214): agent drift is the branch's commits after this.
        let now = now_rfc3339();
        task.changed_at = Some(now.clone());
        // Every change is kept in the task log (FTR-061); a state set to what it is is none.
        if from != state {
            pending.task_events.push(crate::tasklog::TaskEvent {
                at: now.clone(),
                item: f.code.clone(),
                todo: todo.to_string(),
                task: key.to_string(),
                from,
                to: state,
                tokens: report.tokens,
                cost_usd: report.cost_usd,
                model: report.model.clone(),
                build: report.build,
            });
        }
        f.updated_at = now;
        pending.persist_features.insert(f.code.clone());
        Ok(())
    }

    /// Finish the item if every task is done and it may end: the move a manual `finish` would
    /// make, through the same gate. Returns why it stayed, when it did.
    fn auto_advance_on(
        project: &mut Project,
        pending: &mut Pending,
        charter: &crate::Charter,
        ctx: &crate::readiness::Context,
        feature: &str,
    ) -> Result<(FeatureItem, Option<String>)> {
        let config = project.config.clone();
        let f = project.feature(feature)?;
        let from = f.status.clone();
        let kind = f.kind.clone();
        let done = f.all_tasks_completed();

        // Auto-complete the feature when every task (across all lists) is done — but NOT when
        // the feature sits in a no-op state (those are functionally inert dispositions). The end is
        // whatever terminal status the workflow allows next, not a status that happens to be named
        // "Completed", and it goes through that status's gate like any other move (FEAT-115).
        let at = now_rfc3339();
        let mut held = None;
        let target = if done && !config.is_no_op(&from) {
            config
                .statuses
                .iter()
                .find(|s| {
                    crate::graph::is_terminal_status(&config, s)
                        && !config.is_no_op(s)
                        && config.transition_allowed_for(&from, s, kind.as_deref())
                })
                .cloned()
        } else {
            None
        };
        // An item planned into a release that has not been cut ends only at the cut (DEF-019).
        let target = match target {
            Some(to) => {
                match crate::graph::waits_for_cut(
                    &config,
                    &ctx.unshipped_releases,
                    project.feature(feature)?,
                ) {
                    Some(v) => {
                        held = Some(format!(
                            "all tasks are done, but it stays in {from}: it is planned into {v}, \
                             which has not been cut. Cutting {v} moves it to {to}"
                        ));
                        None
                    }
                    None => Some(to),
                }
            }
            None => None,
        };
        // A finish that would merge the item's branch is a move made from the code repository,
        // never a side effect of a task write (FEAT-190, Q5).
        let target = match target {
            Some(to) if crate::gitmodel::move_would_merge(&config, &from, &to) => {
                held = Some(format!(
                    "all tasks are done, but it stays in {from}: finishing it merges its branch — \
                     run `kanbanr move {feature} {to}` from the project folder to integrate it"
                ));
                None
            }
            other => other,
        };
        let target = match target {
            Some(to) => match Self::check_gate(project, charter, ctx, feature, &to, None) {
                Ok(_) => match Self::unproven(project, charter, ctx, feature)? {
                    None => Some(to),
                    Some(gaps) => {
                        held = Some(format!(
                            "all tasks are done, but it stays in {from}: {gaps} — record the \
                             evidence with `kanbanr test`, or move it by hand if you disagree"
                        ));
                        None
                    }
                },
                Err(e) => {
                    held = Some(format!("all tasks are done, but it stays in {from}: {e}"));
                    None
                }
            },
            None => None,
        };
        let f = project.feature_mut(feature)?;
        if let Some(to) = target {
            // Auto-completion is how most items actually finish, so it has to leave the same
            // record a manual move does — otherwise cycle time is blind to the normal path and
            // reports numbers only for items someone moved by hand (FEAT-061).
            f.history.push(crate::models::Transition {
                extra: Default::default(),
                at: at.clone(),
                from: f.status.clone(),
                to: to.clone(),
                recorded_at: String::new(),
                override_reason: None,
                origin: String::new(),
                merge_commit: String::new(),
            });
            f.status = to;
        }
        f.updated_at = at;
        let updated = f.clone();
        pending.persist_features.insert(updated.code.clone());
        if updated.status != from {
            pending.remove_features.insert((from, feature.to_string()));
        }
        Ok((updated, held))
    }

    /// On a workflow that declares no gates, finishing the last task asks what `finish` asks of a
    /// defined item: every requirement proven by a green test (FEAT-156). Without this the two ways
    /// an item ends disagreed, and the common one — ticking the last task — completed items whose
    /// requirements were still planned. A declared end gate already says what it requires, and
    /// items with no definition, or from before the charter was adopted, keep the old rule.
    fn unproven(
        project: &Project,
        charter: &crate::Charter,
        ctx: &crate::readiness::Context,
        feature: &str,
    ) -> Result<Option<String>> {
        if project.config.declares_gates() || charter.adopted_at.trim().is_empty() {
            return Ok(None);
        }
        let f = project.feature(feature)?;
        if f.definition.is_none() || crate::before(&f.created_at, &charter.adopted_at) {
            return Ok(None);
        }
        let gaps = crate::readiness::evaluate_conditions(
            f,
            None,
            &[crate::readiness::Condition::Check(
                crate::readiness::Check::TestsGreen,
            )],
            ctx,
        );
        Ok((!gaps.is_empty()).then(|| {
            gaps.iter()
                .map(|g| g.message.as_str())
                .collect::<Vec<_>>()
                .join("; ")
        }))
    }

    // ---- milestone ops -------------------------------------------------------------------

    pub fn add_milestone(
        &self,
        id: &str,
        name: &str,
        description: &str,
        depends_on: Vec<String>,
        code: Option<String>,
    ) -> Result<Milestone> {
        let mut project = self.load(id)?;
        let mut pending = Pending::default();
        let m = Self::add_milestone_on(
            &mut project,
            &mut pending,
            name,
            description,
            depends_on,
            code,
        )?;
        self.flush(id, &project, &pending)?;
        Ok(m)
    }

    fn add_milestone_on(
        project: &mut Project,
        pending: &mut Pending,
        name: &str,
        description: &str,
        depends_on: Vec<String>,
        code: Option<String>,
    ) -> Result<Milestone> {
        let existing: Vec<String> = project.milestones.iter().map(|m| m.code.clone()).collect();
        let code = match code {
            Some(c) => c,
            None => validate::next_code("MS", &existing),
        };
        if !validate::valid_name(&code) {
            return Err(CoreError::InvalidName(code));
        }
        if existing.iter().any(|c| c == &code) {
            return Err(CoreError::MilestoneExists(code));
        }
        let milestone = Milestone {
            extra: Default::default(),
            code: code.clone(),
            name: name.to_string(),
            description: description.to_string(),
            depends_on,
        };
        project.milestones.push(milestone.clone());
        validate::validate_dependencies(&project.milestones, &code)?;
        pending.persist_milestones.insert(code);
        Ok(milestone)
    }

    pub fn edit_milestone(
        &self,
        id: &str,
        code: &str,
        name: Option<String>,
        description: Option<String>,
        depends_on: Option<Vec<String>>,
    ) -> Result<Milestone> {
        let mut project = self.load(id)?;
        {
            let m = project
                .milestones
                .iter_mut()
                .find(|m| m.code == code)
                .ok_or_else(|| CoreError::MilestoneNotFound(code.to_string()))?;
            if let Some(n) = name {
                m.name = n;
            }
            if let Some(d) = description {
                m.description = d;
            }
            if let Some(deps) = depends_on {
                m.depends_on = deps;
            }
        }
        validate::validate_dependencies(&project.milestones, code)?;
        let updated = project.milestone(code)?.clone();
        Self::write_yaml(&self.milestone_path(id, code), &updated)?;
        Ok(updated)
    }

    pub fn delete_milestone(&self, id: &str, code: &str) -> Result<()> {
        let project = self.load(id)?;
        project.milestone(code)?;
        // Referential integrity: a milestone in use by features cannot be deleted.
        let refs = project
            .features
            .iter()
            .filter(|f| f.milestone == code)
            .count();
        if refs > 0 {
            return Err(CoreError::MilestoneInUse(code.to_string(), refs));
        }
        std::fs::remove_file(self.milestone_path(id, code))?;
        Ok(())
    }

    // ---- batch ---------------------------------------------------------------------------

    /// Apply a bundle of operations in one call. Operations run in order; a `ref` alias given to
    /// a created item resolves to its assigned code for later operations in the bundle.
    ///
    /// The whole project is **loaded once**; every op mutates that single in-memory `Project`
    /// (chaining the `*_on` cores) and the resulting changes are flushed to disk at the end —
    /// instead of the old reload-and-persist-per-op cost (FEAT-028). On the first failing op the
    /// batch stops and returns `BatchOpFailed(index, msg)` and **nothing is written** — a bundle
    /// either commits whole or changes nothing (FEAT-093).
    ///
    /// Imports (FEAT-042): a `feature.add` whose source key already exists in the project is
    /// skipped (its `ref` resolves to the existing feature), and so is every later op that targets
    /// that `ref` as its feature (or a todo-list created under it), so re-running an import never
    /// duplicates work.
    pub fn apply_batch(
        &self,
        id: &str,
        ops: Vec<crate::batch::BatchOp>,
    ) -> Result<Vec<serde_json::Value>> {
        self.apply_batch_with(id, ops, false)
    }

    /// [`Store::apply_batch`], optionally as a **dry run**: every op is validated and reported
    /// exactly as it would apply, but nothing is written to disk.
    pub fn apply_batch_with(
        &self,
        id: &str,
        ops: Vec<crate::batch::BatchOp>,
        dry_run: bool,
    ) -> Result<Vec<serde_json::Value>> {
        self.apply_batch_held(id, ops, dry_run, None, "")
    }

    /// [`Store::apply_batch_with`], with every touched item's auto-advance held when `hold` is
    /// given (FEAT-214): the items stay where they are, and a finished one says why. `origin` is
    /// recorded on each `feature.move` an override marks (DEF-043).
    pub fn apply_batch_held(
        &self,
        id: &str,
        ops: Vec<crate::batch::BatchOp>,
        dry_run: bool,
        hold: Option<&str>,
        origin: &str,
    ) -> Result<Vec<serde_json::Value>> {
        // FTR-131: original dates are taken only by the onboarding import, before anything loads.
        if let Some(i) = crate::batch::carries_original_dates(&ops) {
            return Err(CoreError::BatchOpFailed(
                i,
                "an original date is taken only by the onboarding import (kanbanr onboard import)"
                    .to_string(),
            ));
        }
        let project = self.load(id)?;
        let applied = self.apply_ops(id, project, ops, dry_run, hold, origin, None)?;
        if !dry_run {
            let written = self.write_deferred_docs(id, applied.deferred)?;
            if let Err(e) = self.flush(id, &applied.project, &applied.pending) {
                return Err(Self::restore_docs(written, e));
            }
        }
        Ok(applied.out)
    }

    /// The onboarding import's apply (FTR-131): the bundle's ops run as a batch's do, with each
    /// `feature.add` given its original dates and each `release.record` recorded into `releases`,
    /// both stamped `now`. Items and documents are written unless `dry_run`; the caller writes
    /// `releases`. Returns the per-op results and the project as applied.
    pub(crate) fn apply_onboarding(
        &self,
        id: &str,
        project: Project,
        releases: &mut Vec<crate::releases::Release>,
        ops: Vec<crate::batch::BatchOp>,
        dry_run: bool,
        now: &str,
    ) -> Result<(Vec<serde_json::Value>, Project)> {
        let mut imported = OnboardingApply {
            releases,
            now: now.to_string(),
        };
        let applied = self.apply_ops(id, project, ops, dry_run, None, "", Some(&mut imported))?;
        if !dry_run {
            let written = self.write_deferred_docs(id, applied.deferred)?;
            if let Err(e) = self.flush(id, &applied.project, &applied.pending) {
                return Err(Self::restore_docs(written, e));
            }
        }
        Ok((applied.out, applied.project))
    }

    /// Every op of a bundle applied in memory, in order (FEAT-028, FEAT-093): the shared core of
    /// [`Store::apply_batch_held`] and [`Store::apply_onboarding`]. Nothing is written here.
    #[allow(clippy::too_many_arguments)]
    fn apply_ops(
        &self,
        id: &str,
        mut project: Project,
        ops: Vec<crate::batch::BatchOp>,
        dry_run: bool,
        hold: Option<&str>,
        origin: &str,
        mut onboarding: Option<&mut OnboardingApply<'_>>,
    ) -> Result<Applied> {
        use crate::batch::BatchOp::*;
        use std::collections::{HashMap, HashSet};

        fn resolve(aliases: &HashMap<String, String>, s: &str) -> String {
            aliases.get(s).cloned().unwrap_or_else(|| s.to_string())
        }
        fn skip(op: &str, target: &str) -> serde_json::Value {
            serde_json::json!({
                "op": op, "skipped": true, "target": target,
                "reason": "targets an already-imported feature",
            })
        }

        let charter = crate::charter::load(self, id)?;
        let ctx = crate::readiness::Context::load(self, id, &project.config);
        let mut pending = Pending::default();
        let mut aliases: HashMap<String, String> = HashMap::new();
        // `ref` aliases of skipped (already imported) features, and of todo-lists under them.
        let mut skipped: HashSet<String> = HashSet::new();
        let mut out = Vec::new();
        let mut deferred: Vec<DeferredDoc> = Vec::new();
        // Items a `task.state` touched, and the op that did, for the end-of-batch advance.
        let mut finishing: Vec<(usize, String)> = Vec::new();
        // Tasks whose refs a `task.add` or `task.edit` set, checked once every op has applied, so
        // a task may name one a later op adds (FTR-060).
        let mut task_refs: Vec<(usize, String, String, String)> = Vec::new();

        for (i, op) in ops.into_iter().enumerate() {
            let result: Result<serde_json::Value> = (|| match op {
                FeatureAdd {
                    alias,
                    title,
                    milestone,
                    spec,
                    code,
                    kind,
                    priority,
                    due,
                    assignee,
                    team,
                    labels,
                    depends_on,
                    source,
                    original,
                    issue,
                    definition,
                    defect,
                    split_from,
                    history,
                } => {
                    // Only the onboarding import reaches here with original dates (FTR-131).
                    let now = match (&history, onboarding.as_deref()) {
                        (Some(_), None) => {
                            return Err(CoreError::Unsupported(
                                "an original date is taken only by the onboarding import".into(),
                            ));
                        }
                        (_, Some(o)) => o.now.clone(),
                        (None, None) => now_rfc3339(),
                    };
                    let source = source.map(|mut src| {
                        if src.key.trim().is_empty() {
                            src.key = src.derive_key(&title);
                        }
                        if src.imported_at.trim().is_empty() {
                            src.imported_at = now.clone();
                        }
                        src
                    });
                    if let Some(src) = &source {
                        let existing = project
                            .features
                            .iter()
                            .find(|f| f.source.as_ref().is_some_and(|s| s.key == src.key));
                        if let Some(existing) = existing {
                            if let Some(a) = &alias {
                                aliases.insert(a.clone(), existing.code.clone());
                                skipped.insert(a.clone());
                            }
                            return Ok(serde_json::json!({
                                "op": "feature.add", "skipped": true, "reason": "already imported",
                                "code": existing.code, "title": existing.title, "key": src.key,
                            }));
                        }
                    }
                    let ms = resolve(&aliases, &milestone);
                    let mut spec_text = spec.unwrap_or_default();
                    if let (Some(src), Some(orig)) = (&source, &original) {
                        spec_text.push_str(&imported_section(src, orig));
                    }
                    let f = Self::add_feature_on(
                        &mut project,
                        &mut pending,
                        &title,
                        &spec_text,
                        &ms,
                        code,
                        kind.as_deref(),
                    )?;
                    let warnings =
                        crate::diagrams::lint_markdown(&format!("{} spec", f.code), &spec_text);
                    if source.is_some() || issue.is_some() {
                        let feature = project.feature_mut(&f.code)?;
                        feature.source = source;
                        feature.issue = issue;
                    }
                    if definition.is_some() {
                        Self::set_feature_definition_on(
                            &mut project,
                            &mut pending,
                            &f.code,
                            definition,
                        )?;
                    }
                    if defect.is_some() {
                        Self::set_defect_on(&mut project, &mut pending, &f.code, defect)?;
                    }
                    if let Some(parent) = split_from {
                        let parent = resolve(&aliases, &parent);
                        project.feature(&parent)?; // a parent that does not exist is fiction
                        let feature = project.feature_mut(&f.code)?;
                        feature.split_from = (!parent.trim().is_empty()).then_some(parent);
                        pending.persist_features.insert(f.code.clone());
                    }
                    if let Some(a) = &alias {
                        aliases.insert(a.clone(), f.code.clone());
                    }
                    let deps = depends_on.map(|d| d.iter().map(|x| resolve(&aliases, x)).collect());
                    let had_deps = deps.is_some();
                    let f = if kind.is_some()
                        || priority.is_some()
                        || due.is_some()
                        || assignee.is_some()
                        || team.is_some()
                        || labels.is_some()
                        || deps.is_some()
                    {
                        Self::set_feature_attrs_on(
                            &mut project,
                            &mut pending,
                            &f.code,
                            kind,
                            priority,
                            due,
                            assignee,
                            team,
                            labels,
                            deps,
                        )?
                    } else {
                        f
                    };
                    if had_deps {
                        crate::graph::validate_feature_deps(self, &project, id, &f.code)?;
                    }
                    let mut result = serde_json::json!({
                        "op": "feature.add", "code": f.code, "title": f.title,
                        "status": f.status,
                    });
                    if let Some(history) = &history {
                        let f = Self::add_imported_feature_on(
                            &mut project,
                            &mut pending,
                            &f.code,
                            history,
                            &now,
                        )?;
                        result["status"] = serde_json::json!(f.status);
                        result["created_at"] = serde_json::json!(f.created_at);
                        result["moves"] = serde_json::json!(f.history.len());
                        result["imported"] = serde_json::json!(true);
                    }
                    Ok(with_diagram_warnings(result, &warnings))
                }
                FeatureEdit {
                    code,
                    title,
                    spec,
                    milestone,
                    new_code,
                    kind,
                    priority,
                    due,
                    assignee,
                    team,
                    labels,
                    depends_on,
                    source,
                    issue,
                    definition,
                    defect,
                    split_from,
                } => {
                    if skipped.contains(&code) {
                        return Ok(skip("feature.edit", &code));
                    }
                    let ms = milestone.map(|m| Some(resolve(&aliases, &m)));
                    let written_spec = spec.clone();
                    let f = Self::edit_feature_on(
                        &mut project,
                        &mut pending,
                        &resolve(&aliases, &code),
                        title,
                        spec,
                        ms,
                        new_code,
                    )?;
                    let warnings = written_spec
                        .map(|s| crate::diagrams::lint_markdown(&format!("{} spec", f.code), &s))
                        .unwrap_or_default();
                    let deps = depends_on.map(|d| d.iter().map(|x| resolve(&aliases, x)).collect());
                    let had_deps = deps.is_some();
                    let f = if kind.is_some()
                        || priority.is_some()
                        || due.is_some()
                        || assignee.is_some()
                        || team.is_some()
                        || labels.is_some()
                        || deps.is_some()
                    {
                        Self::set_feature_attrs_on(
                            &mut project,
                            &mut pending,
                            &f.code,
                            kind,
                            priority,
                            due,
                            assignee,
                            team,
                            labels,
                            deps,
                        )?
                    } else {
                        f
                    };
                    if had_deps {
                        crate::graph::validate_feature_deps(self, &project, id, &f.code)?;
                    }
                    if definition.is_some() {
                        Self::set_feature_definition_on(
                            &mut project,
                            &mut pending,
                            &f.code,
                            definition,
                        )?;
                    }
                    if defect.is_some() {
                        Self::set_defect_on(&mut project, &mut pending, &f.code, defect)?;
                    }
                    if let Some(parent) = split_from {
                        let parent = resolve(&aliases, &parent);
                        project.feature(&parent)?; // a parent that does not exist is fiction
                        let feature = project.feature_mut(&f.code)?;
                        feature.split_from = (!parent.trim().is_empty()).then_some(parent);
                        pending.persist_features.insert(f.code.clone());
                    }
                    if source.is_some() || issue.is_some() {
                        let feature = project.feature_mut(&f.code)?;
                        if let Some(mut src) = source {
                            if src.key.trim().is_empty() {
                                src.key = src.derive_key(&feature.title);
                            }
                            feature.source = Some(src);
                        }
                        if issue.is_some() {
                            feature.issue = issue;
                        }
                        feature.updated_at = now_rfc3339();
                        pending.persist_features.insert(f.code.clone());
                    }
                    Ok(with_diagram_warnings(
                        serde_json::json!({"op":"feature.edit","code":f.code}),
                        &warnings,
                    ))
                }
                FeatureMove {
                    code,
                    to,
                    unapproved,
                } => {
                    if skipped.contains(&code) {
                        return Ok(skip("feature.move", &code));
                    }
                    let code = resolve(&aliases, &code);
                    // A move that integrates merges a branch, which a batch cannot undo: it runs
                    // on its own (FEAT-190).
                    if let Ok(f) = project.feature(&code)
                        && crate::gitmodel::move_would_merge(&project.config, &f.status, &to)
                    {
                        return Err(CoreError::Unsupported(format!(
                            "move {code} on its own: integrating it merges its branch"
                        )));
                    }
                    let (f, warnings) = Self::gated_move_on(
                        &mut project,
                        &mut pending,
                        &charter,
                        &ctx,
                        &code,
                        &to,
                        unapproved.as_deref(),
                        false,
                        origin,
                    )?;
                    if !warnings.is_empty() {
                        return Ok(serde_json::json!({
                            "op":"feature.move","code":f.code,"status":f.status,
                            "warnings": warnings.iter().map(|g| g.message.clone()).collect::<Vec<_>>(),
                        }));
                    }
                    Ok(serde_json::json!({"op":"feature.move","code":f.code,"status":f.status}))
                }
                TestState {
                    feature,
                    requirement,
                    test,
                    state,
                    checked_rev,
                    ms,
                } => {
                    if skipped.contains(&feature) {
                        return Ok(skip("test.state", &feature));
                    }
                    let parsed = crate::models::TestState::parse(&state)
                        .ok_or_else(|| CoreError::InvalidTaskState(state.clone()))?;
                    let code = resolve(&aliases, &feature);
                    // A result the item already holds, at the revision it already holds, changes
                    // nothing: the item is not rewritten and logs nothing (FTR-058). Only the
                    // duration is new, and it goes to the run file.
                    let stored = project.feature(&code).ok().and_then(|f| {
                        let def = f.definition.as_ref()?;
                        let r = def.requirements.iter().find(|r| r.id == requirement)?;
                        let t = r.tests.iter().find(|t| t.name == test)?;
                        Some((f.clone(), t.state, t.checked_rev.clone()))
                    });
                    let unchanged = stored.as_ref().is_some_and(|(_, s, rev)| {
                        *s == parsed
                            && checked_rev
                                .as_deref()
                                .is_none_or(|c| c.trim() == rev.as_str())
                    });
                    let f = match stored {
                        Some((f, _, _)) if unchanged => f,
                        _ => Self::set_test_state_on(
                            &mut project,
                            &mut pending,
                            &code,
                            &requirement,
                            &test,
                            parsed,
                            checked_rev.as_deref(),
                        )?,
                    };
                    if let Some(ms) = ms {
                        pending.timings.push(crate::timings::TimingRow {
                            code: f.code.clone(),
                            requirement: requirement.clone(),
                            test: test.clone(),
                            passed: parsed == crate::models::TestState::Green,
                            ms,
                            ..Default::default()
                        });
                        if pending.timings_rev.is_none() {
                            pending.timings_rev = checked_rev.clone();
                        }
                    }
                    Ok(serde_json::json!({
                        "op": "test.state", "code": f.code, "requirement": requirement,
                        "test": test, "state": state,
                    }))
                }
                LessonAdd {
                    lesson,
                    kind,
                    from_item,
                    from_retro,
                    evidence,
                    tags,
                    goals,
                } => {
                    // Lessons are a side file, so this writes immediately rather than through the
                    // pending set — it is still one git commit, because the batch commits once.
                    let kind = match kind.as_deref().map(str::to_lowercase).as_deref() {
                        Some("practice") => crate::lessons::LessonKind::Practice,
                        Some("decision") => crate::lessons::LessonKind::Decision,
                        _ => crate::lessons::LessonKind::Pitfall,
                    };
                    let recorded = crate::lessons::add(
                        self,
                        id,
                        crate::lessons::Lesson {
                            lesson,
                            kind,
                            from_item: from_item.map(|f| resolve(&aliases, &f)).unwrap_or_default(),
                            from_retro: from_retro.unwrap_or_default(),
                            evidence: evidence.unwrap_or_default(),
                            tags: tags.unwrap_or_default(),
                            goals: goals.unwrap_or_default(),
                            ..Default::default()
                        },
                    )?;
                    Ok(serde_json::json!({
                        "op": "lesson.add", "id": recorded.id, "confidence": recorded.confidence,
                    }))
                }
                FeatureApprove { code, by } => {
                    let resolved = resolve(&aliases, &code);
                    let feature = project.feature_mut(&resolved)?;
                    let definition = feature.definition.as_mut().ok_or_else(|| {
                        CoreError::Unsupported(format!("{resolved} has no definition to approve"))
                    })?;
                    definition.approval = Some(crate::models::Approval {
                        extra: Default::default(),
                        delegation: String::new(),
                        heard: None,
                        by: by.unwrap_or_else(|| "unknown".to_string()),
                        at: now_rfc3339(),
                        rev: definition.content_rev(),
                        parts: definition.part_revs(),
                        origin: String::new(),
                    });
                    feature.updated_at = now_rfc3339();
                    pending.persist_features.insert(resolved.clone());
                    Ok(serde_json::json!({"op":"feature.approve","code":resolved}))
                }
                MilestoneAdd {
                    alias,
                    name,
                    code,
                    description,
                    depends_on,
                } => {
                    // Idempotent re-runs (FEAT-042): a milestone with the same name (and the same
                    // code, when one is given) is reused instead of failing or duplicating.
                    let same = project
                        .milestones
                        .iter()
                        .find(|m| m.name == name && code.as_ref().is_none_or(|c| *c == m.code));
                    if let Some(m) = same {
                        if let Some(a) = alias {
                            aliases.insert(a, m.code.clone());
                        }
                        return Ok(serde_json::json!({
                            "op": "milestone.add", "skipped": true, "reason": "already exists",
                            "code": m.code, "title": m.name,
                        }));
                    }
                    let deps: Vec<String> = depends_on
                        .unwrap_or_default()
                        .iter()
                        .map(|d| resolve(&aliases, d))
                        .collect();
                    let m = Self::add_milestone_on(
                        &mut project,
                        &mut pending,
                        &name,
                        description.as_deref().unwrap_or(""),
                        deps,
                        code,
                    )?;
                    if let Some(a) = alias {
                        aliases.insert(a, m.code.clone());
                    }
                    Ok(serde_json::json!({"op":"milestone.add","code":m.code,"title":m.name}))
                }
                TodoAdd {
                    alias,
                    feature,
                    description,
                    code,
                } => {
                    if skipped.contains(&feature) {
                        if let Some(a) = alias {
                            skipped.insert(a);
                        }
                        return Ok(skip("todo.add", &feature));
                    }
                    let feat = resolve(&aliases, &feature);
                    let tl = Self::add_todo_list_on(
                        &mut project,
                        &mut pending,
                        &feat,
                        description.as_deref().unwrap_or(""),
                        code,
                    )?;
                    if let Some(a) = alias {
                        aliases.insert(a, tl.code.clone());
                    }
                    Ok(serde_json::json!({"op":"todo.add","feature":feat,"code":tl.code}))
                }
                TaskAdd {
                    feature,
                    todo,
                    text,
                    key,
                    depends_on,
                    writes,
                    reads,
                    estimate_h,
                } => {
                    if skipped.contains(&feature) || skipped.contains(&todo) {
                        return Ok(skip("task.add", &feature));
                    }
                    let (feature, todo) = (resolve(&aliases, &feature), resolve(&aliases, &todo));
                    let refs = depends_on.as_ref().is_some_and(|d| !d.is_empty());
                    let t = Self::add_task_on(
                        &mut project,
                        &mut pending,
                        &feature,
                        &todo,
                        &text,
                        key,
                        &TaskFields {
                            depends_on,
                            writes,
                            reads,
                            estimate_h: estimate_h.map(Some),
                            text: None,
                        },
                    )?;
                    if refs {
                        task_refs.push((i, feature, todo, t.key.clone()));
                    }
                    Ok(serde_json::json!({"op":"task.add","key":t.key}))
                }
                TaskEdit {
                    feature,
                    todo,
                    key,
                    text,
                    depends_on,
                    writes,
                    reads,
                    estimate_h,
                } => {
                    if skipped.contains(&feature) || skipped.contains(&todo) {
                        return Ok(skip("task.edit", &feature));
                    }
                    let (feature, todo) = (resolve(&aliases, &feature), resolve(&aliases, &todo));
                    let refs = depends_on.is_some();
                    let t = Self::edit_task_on(
                        &mut project,
                        &mut pending,
                        &feature,
                        &todo,
                        &key,
                        &TaskFields {
                            depends_on,
                            writes,
                            reads,
                            estimate_h,
                            text,
                        },
                    )?;
                    if refs {
                        task_refs.push((i, feature, todo, t.key.clone()));
                    }
                    Ok(serde_json::json!({"op":"task.edit","key":t.key}))
                }
                TaskState {
                    feature,
                    todo,
                    key,
                    state,
                    tokens,
                    cost_usd,
                    model,
                } => {
                    if skipped.contains(&feature) || skipped.contains(&todo) {
                        return Ok(skip("task.state", &feature));
                    }
                    let st = crate::models::TaskState::parse(&state)
                        .ok_or_else(|| CoreError::InvalidTaskState(state.clone()))?;
                    let code = resolve(&aliases, &feature);
                    Self::set_task_state_on(
                        &mut project,
                        &mut pending,
                        &code,
                        &resolve(&aliases, &todo),
                        &key,
                        st,
                        &TaskReport {
                            tokens,
                            cost_usd,
                            model,
                            build: None,
                        },
                    )?;
                    // Whether the item finishes is judged once the whole batch has applied.
                    finishing.push((i, code.clone()));
                    let status = project.feature(&code)?.status.clone();
                    Ok(serde_json::json!({"op":"task.state","status":status}))
                }
                // Doc ops write to disk directly (they don't touch the in-memory project); a dry
                // run only validates the path.
                // Documents are the only ops that touch disk directly, so they are validated here
                // and QUEUED, then written only once every op has succeeded (FEAT-093). Writing
                // them in place meant a later failure left them on disk and uncommitted.
                DocFolder {
                    path,
                    name,
                    description,
                } => {
                    if dry_run {
                        self.doc_path(id, &path)?;
                    } else {
                        self.folder_path(id, &path)?;
                        deferred.push(DeferredDoc::Folder {
                            path: path.clone(),
                            name,
                            description,
                        });
                    }
                    Ok(serde_json::json!({"op":"doc.folder","path":path}))
                }
                DocWrite { path, content } => {
                    // FEAT-200: a markdown doc's diagrams are linted as it is queued — refused on a
                    // strict project, dry run included; otherwise reported on this op.
                    let warnings = if crate::diagrams::is_markdown_path(&path) {
                        crate::diagrams::guard(
                            &project.config.diagrams,
                            &format!("docs/{path}"),
                            &content,
                        )?
                    } else {
                        Vec::new()
                    };
                    // FTR-016: a bad `katalogr-query` block is reported on this op, never refused.
                    let query_problems = if crate::diagrams::is_markdown_path(&path) {
                        crate::katalogr::query::problems(&format!("docs/{path}"), &content)
                    } else {
                        Vec::new()
                    };
                    let saved = if dry_run {
                        self.doc_path(id, &path)?;
                        path
                    } else {
                        let resolved = self.doc_path(id, &path)?;
                        deferred.push(DeferredDoc::Write {
                            path: path.clone(),
                            content,
                        });
                        Self::doc_rel_display(&self.docs_dir(id), &resolved)
                    };
                    let mut result = with_diagram_warnings(
                        serde_json::json!({"op":"doc.write","path":saved}),
                        &warnings,
                    );
                    if !query_problems.is_empty() {
                        result["query_block_warnings"] = serde_json::json!(query_problems);
                    }
                    Ok(result)
                }
                // FTR-131: a release shipped before the board existed, recorded on its own date.
                ReleaseRecord(rec) => {
                    let Some(o) = onboarding.as_deref_mut() else {
                        return Err(CoreError::Unsupported(
                            "an original date is taken only by the onboarding import".into(),
                        ));
                    };
                    let now = o.now.clone();
                    // A release already recorded from the same source is skipped, as a known
                    // item is, so rerunning a part is safe; another source under its version is
                    // still refused.
                    if let Some(key) = crate::releases::history_source(&rec, &now).map(|s| s.key)
                        && let Some(known) = o
                            .releases
                            .iter()
                            .find(|r| r.source.as_ref().is_some_and(|s| s.key == key))
                    {
                        return Ok(serde_json::json!({
                            "op": "release.record", "skipped": true, "reason": "already recorded",
                            "version": known.version, "key": key,
                        }));
                    }
                    let codes: Vec<String> =
                        rec.items.iter().map(|c| resolve(&aliases, c)).collect();
                    let r = crate::releases::record_from_history_on(
                        o.releases,
                        &mut project,
                        &mut pending,
                        &rec,
                        codes,
                        &now,
                    )?;
                    Ok(serde_json::json!({
                        "op": "release.record", "version": r.version, "tag": r.tag,
                        "shipped_at": r.shipped_at, "items": r.shipped, "imported": true,
                    }))
                }
            })();

            match result {
                Ok(v) => out.push(v),
                // All or nothing (FEAT-093). Every op so far mutated only the in-memory project
                // and the doc queue, so returning here leaves the data folder exactly as it was.
                // This used to flush the ops applied before the failure — and the caller commits
                // only on success, so those writes landed on disk OUTSIDE git, invisible to the
                // history and swept into whatever unrelated commit came next.
                Err(e) => return Err(CoreError::BatchOpFailed(i, e.to_string())),
            }
        }
        // Every ref a task op set resolves, and none closes a cycle (FTR-060); a refusal names
        // the op and changes nothing.
        if let Some((first, ..)) = task_refs.first() {
            let graph = crate::taskgraph::TaskGraph::build(self, id, Some(&project))
                .map_err(|e| CoreError::BatchOpFailed(*first, e.to_string()))?;
            for (i, feature, todo, key) in &task_refs {
                let checked = project.feature(feature).and_then(|f| {
                    graph.validate_task(&crate::taskgraph::TaskId {
                        project: id.to_string(),
                        code: f.code.clone(),
                        todo: todo.clone(),
                        key: key.clone(),
                    })
                });
                checked.map_err(|e| CoreError::BatchOpFailed(*i, e.to_string()))?;
            }
        }
        // The batch is one change, so it finishes items as one change would (FEAT-156): each
        // touched item is judged once, as it stands after the last operation. The result is
        // reported on the last `task.state` op that touched it.
        let mut judged = std::collections::HashSet::new();
        for (i, code) in finishing.iter().rev() {
            if !judged.insert(code.clone()) {
                continue;
            }
            let advanced = match hold {
                Some(hold) => Self::held_on(&project, code, hold),
                None => Self::auto_advance_on(&mut project, &mut pending, &charter, &ctx, code),
            };
            let (f, held) = advanced.map_err(|e| CoreError::BatchOpFailed(*i, e.to_string()))?;
            if let Some(entry) = out.get_mut(*i) {
                entry["status"] = serde_json::json!(f.status);
                if let Some(held) = held {
                    entry["held"] = serde_json::json!(held);
                }
            }
        }
        // FTR-131: what an onboarding bundle adds to an imported item (a todo-list, a task, its
        // release) is part of its import, not an edit: its `updated_at` stays its last original
        // date, so the next part does not read it as work recorded live.
        if onboarding.is_some() {
            for code in &pending.persist_features {
                if let Ok(f) = project.feature_mut(code)
                    && f.imported()
                {
                    f.updated_at = f
                        .history
                        .last()
                        .map(|t| t.at.clone())
                        .unwrap_or_else(|| f.created_at.clone());
                }
            }
        }
        Ok(Applied {
            out,
            project,
            pending,
            deferred,
        })
    }

    /// Give an item just added by a bundle its original dates (FTR-131): `created_at` and each
    /// move as given, each stamped `recorded_at = now` with origin `onboarding`, the status the
    /// last move entered, and `updated_at` its last original date. It is written under that
    /// status only. Each move names a status of the workflow; the allowed transitions are not
    /// consulted and no gate runs, since this records what happened rather than doing it.
    pub(crate) fn add_imported_feature_on(
        project: &mut Project,
        pending: &mut Pending,
        code: &str,
        history: &crate::batch::ImportedHistory,
        now: &str,
    ) -> Result<FeatureItem> {
        for m in &history.moves {
            if !project.config.has_status(&m.to) {
                return Err(CoreError::UnknownStatus(m.to.clone()));
            }
        }
        let feature = project.feature_mut(code)?;
        let mut from = feature.status.clone();
        feature.created_at = history.created_at.clone();
        feature.recorded_at = now.to_string();
        feature.history = history
            .moves
            .iter()
            .map(|m| {
                let t = crate::models::Transition {
                    at: m.at.clone(),
                    from: from.clone(),
                    to: m.to.clone(),
                    origin: "onboarding".to_string(),
                    recorded_at: now.to_string(),
                    ..Default::default()
                };
                from = m.to.clone();
                t
            })
            .collect();
        feature.status = from;
        feature.updated_at = history
            .moves
            .last()
            .map(|m| m.at.clone())
            .unwrap_or_else(|| history.created_at.clone());
        let f = feature.clone();
        pending.persist_features.insert(f.code.clone());
        Ok(f)
    }

    /// Write the documents a batch queued, snapshotting each target first. If any write fails,
    /// the ones already made are put back, so documents are all-or-nothing too.
    fn write_deferred_docs(&self, id: &str, docs: Vec<DeferredDoc>) -> Result<Vec<DocSnapshot>> {
        let mut written: Vec<DocSnapshot> = Vec::new();
        for doc in docs {
            let attempt = match doc {
                DeferredDoc::Write { path, content } => {
                    let target = self.doc_path(id, &path)?;
                    let before = std::fs::read(&target).ok();
                    written.push(DocSnapshot {
                        path: target,
                        before,
                    });
                    self.write_doc(id, &path, &content).map(|_| ())
                }
                DeferredDoc::Folder {
                    path,
                    name,
                    description,
                } => {
                    let target = self.folder_path(id, &path)?.join(FOLDER_META);
                    let before = std::fs::read(&target).ok();
                    written.push(DocSnapshot {
                        path: target,
                        before,
                    });
                    self.write_folder_meta(id, &path, name, description)
                }
            };
            if let Err(e) = attempt {
                return Err(Self::restore_docs(written, e));
            }
        }
        Ok(written)
    }

    /// Put documents back as they were before a failed batch, and turn the failure into an error
    /// that says whether that worked. A restore that cannot complete is named file by file rather
    /// than hidden behind the original error (FEAT-093/R-2): the caller needs to know the data
    /// folder is not in the state the error implies.
    fn restore_docs(written: Vec<DocSnapshot>, cause: CoreError) -> CoreError {
        let mut stuck: Vec<String> = Vec::new();
        for snap in written.into_iter().rev() {
            let restored = match &snap.before {
                Some(bytes) => crate::atomic::write(&snap.path, bytes),
                None => match std::fs::remove_file(&snap.path) {
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
                    other => other,
                },
            };
            if restored.is_err() {
                stuck.push(snap.path.display().to_string());
            }
        }
        if stuck.is_empty() {
            cause
        } else {
            CoreError::Unsupported(format!(
                "{cause}; and these files could not be put back, so they are changed on disk but \
                 NOT committed: {}",
                stuck.join(", ")
            ))
        }
    }

    /// Delete a project — only allowed when it has no features and no milestones.
    pub fn delete_project(&self, id: &str) -> Result<()> {
        let project = self.load(id)?;
        if !project.features.is_empty() || !project.milestones.is_empty() {
            return Err(CoreError::ProjectNotEmpty(
                id.to_string(),
                project.features.len(),
                project.milestones.len(),
            ));
        }
        std::fs::remove_dir_all(self.project_dir(id))?;
        crate::boardreadme::write(self)?;
        Ok(())
    }

    // ---- config ops ----------------------------------------------------------------------

    pub fn set_transition(
        &self,
        id: &str,
        from: &str,
        to: &str,
        allow: bool,
    ) -> Result<ProjectConfig> {
        let mut project = self.load(id)?;
        if !project.config.has_status(from) {
            return Err(CoreError::UnknownStatus(from.to_string()));
        }
        if !project.config.has_status(to) {
            return Err(CoreError::UnknownStatus(to.to_string()));
        }
        let entry = project
            .config
            .transitions
            .entry(from.to_string())
            .or_default();
        entry.retain(|t| t != to);
        if allow {
            entry.push(to.to_string());
        }
        self.save_config(id, &project.config)?;
        Ok(project.config)
    }

    /// Replace the whole workflow (statuses + transitions + default_state + displayed_states +
    /// terminal_states) in one shot, preserving the project's name/description. Validates that
    /// transitions, default_state, displayed_states, and terminal_states only reference the new
    /// status set.
    #[allow(clippy::too_many_arguments)]
    pub fn set_workflow(
        &self,
        id: &str,
        statuses: Vec<String>,
        transitions: std::collections::BTreeMap<String, Vec<String>>,
        default_state: Option<String>,
        displayed_states: Option<Vec<String>>,
        no_op_states: Option<Vec<String>>,
        terminal_states: Option<Vec<String>>,
    ) -> Result<ProjectConfig> {
        self.set_workflow_with_gates(
            id,
            statuses,
            transitions,
            default_state,
            displayed_states,
            no_op_states,
            terminal_states,
            None,
        )
    }

    /// As [`Store::set_workflow`], replacing the gates in the same write when `gates` is given
    /// (FEAT-116) — a preset's statuses and its gates arrive together, so neither is ever checked
    /// against the other one's predecessor.
    #[allow(clippy::too_many_arguments)]
    pub fn set_workflow_with_gates(
        &self,
        id: &str,
        statuses: Vec<String>,
        transitions: std::collections::BTreeMap<String, Vec<String>>,
        default_state: Option<String>,
        displayed_states: Option<Vec<String>>,
        no_op_states: Option<Vec<String>>,
        terminal_states: Option<Vec<String>>,
        gates: Option<std::collections::BTreeMap<String, crate::config::Gate>>,
    ) -> Result<ProjectConfig> {
        self.set_workflow_with_paths(
            id,
            statuses,
            transitions,
            default_state,
            displayed_states,
            no_op_states,
            terminal_states,
            gates,
            None,
        )
    }

    /// As [`Store::set_workflow_with_gates`], replacing the kind paths in the same write when
    /// `paths` is given (FTR-019): a path names stages, so it is checked against the statuses it
    /// arrives with.
    #[allow(clippy::too_many_arguments)]
    pub fn set_workflow_with_paths(
        &self,
        id: &str,
        statuses: Vec<String>,
        transitions: std::collections::BTreeMap<String, Vec<String>>,
        default_state: Option<String>,
        displayed_states: Option<Vec<String>>,
        no_op_states: Option<Vec<String>>,
        terminal_states: Option<Vec<String>>,
        gates: Option<std::collections::BTreeMap<String, crate::config::Gate>>,
        paths: Option<std::collections::BTreeMap<String, crate::config::KindPath>>,
    ) -> Result<ProjectConfig> {
        let mut project = self.load(id)?;
        // The gates this workflow will have must name its statuses: the new ones when given, or
        // the ones already declared, which a change of statuses must not orphan.
        let gates = gates.unwrap_or_else(|| project.config.gates.clone());
        let paths = paths.unwrap_or_else(|| project.config.paths.clone());
        let (workflow, problems) = crate::config::check_workflow(
            statuses,
            transitions,
            default_state,
            displayed_states,
            no_op_states,
            terminal_states,
            gates,
            paths,
        );
        if let Some(problem) = problems.into_iter().next() {
            return Err(problem);
        }
        // Referential integrity: a status being removed must not still hold feature items.
        if let Some((old, refs)) = Self::statuses_in_use(&project, &workflow.statuses).first() {
            return Err(CoreError::StatusInUse(old.clone(), *refs));
        }
        project.config.gates = workflow.gates;
        project.config.paths = workflow.paths;
        project.config.statuses = workflow.statuses;
        project.config.transitions = workflow.transitions;
        project.config.default_state = workflow.default_state;
        project.config.displayed_states = workflow.displayed_states;
        project.config.no_op_states = workflow.no_op_states;
        project.config.terminal_states = workflow.terminal_states;
        self.save_config(id, &project.config)?;
        Ok(project.config)
    }

    /// Replace a project's gates (FEAT-113). An empty map removes them, returning the board to the
    /// synthesised rules. Every gate must name a status of the workflow, and a Zachman condition
    /// only real columns — a gate that can never match is a guardrail that silently isn't there.
    pub fn set_gates(
        &self,
        id: &str,
        gates: std::collections::BTreeMap<String, crate::config::Gate>,
    ) -> Result<ProjectConfig> {
        let mut project = self.load(id)?;
        if let Some(problem) = crate::config::gate_problems(
            &project.config.statuses,
            &project.config.no_op_states,
            &project.config.terminal_states,
            &gates,
        )
        .into_iter()
        .next()
        {
            return Err(problem);
        }
        project.config.gates = gates;
        self.save_config(id, &project.config)?;
        Ok(project.config)
    }

    /// Turn parts of the method on or off for a project (FEAT-193). Off takes their fragments out
    /// of the workflow and records the choice, so applying or updating a process keeps them out;
    /// on puts them back. A workflow that matched its saved process still does afterwards — its
    /// record is re-stamped — and one already edited stays edited. Nothing is written if the result
    /// does not check. Returns the config and a note for each part that had nowhere to go.
    pub fn set_method(
        &self,
        id: &str,
        on: bool,
        parts: &[crate::method::Part],
    ) -> Result<(ProjectConfig, Vec<String>)> {
        let mut config = self.load_meta(id)?.config;
        let mut wf = crate::config::WorkflowFile::from_config(&config);
        let was_current = config
            .process
            .as_ref()
            .is_some_and(|s| s.rev == wf.content_rev());
        let notes = if on {
            let notes = crate::method::add(&mut wf, parts);
            config.method.off.retain(|p| !parts.contains(p));
            notes
        } else {
            crate::method::remove(&mut wf, parts);
            config.method.off.extend_from_slice(parts);
            config.method.off.sort();
            config.method.off.dedup();
            Vec::new()
        };
        if let Some(problem) = wf.problems().into_iter().next() {
            return Err(problem);
        }
        config.method.chosen_at = crate::now_rfc3339();
        config.gates = wf.gates;
        let rev = crate::config::WorkflowFile::from_config(&config).content_rev();
        if was_current && let Some(source) = config.process.as_mut() {
            source.rev = rev;
        }
        self.save_config(id, &config)?;
        Ok((config, notes))
    }

    /// The statuses a workflow of `statuses` would remove while items still sit in them, with how
    /// many (FEAT-168: `process check` reports these against a project, the store refuses them).
    pub fn statuses_in_use(project: &Project, statuses: &[String]) -> Vec<(String, usize)> {
        project
            .config
            .statuses
            .iter()
            .filter(|old| !statuses.contains(old))
            .map(|old| {
                let refs = project.features.iter().filter(|f| &f.status == old).count();
                (old.clone(), refs)
            })
            .filter(|(_, refs)| *refs > 0)
            .collect()
    }

    /// Plan an item into a release, or out of one (FEAT-120).
    pub fn set_feature_release(
        &self,
        id: &str,
        code: &str,
        release: Option<String>,
    ) -> Result<FeatureItem> {
        let mut project = self.load(id)?;
        let mut pending = Pending::default();
        let feature = project.feature_mut(code)?;
        feature.release = release.filter(|r| !r.trim().is_empty());
        feature.updated_at = now_rfc3339();
        let updated = feature.clone();
        pending.persist_features.insert(updated.code.clone());
        self.flush(id, &project, &pending)?;
        Ok(updated)
    }

    /// Plan an item into a sprint, or out of one (FEAT-119).
    pub fn set_feature_sprint(
        &self,
        id: &str,
        code: &str,
        sprint: Option<String>,
    ) -> Result<FeatureItem> {
        let mut project = self.load(id)?;
        let mut pending = Pending::default();
        let feature = project.feature_mut(code)?;
        feature.sprint = sprint.filter(|s| !s.trim().is_empty());
        feature.updated_at = now_rfc3339();
        let updated = feature.clone();
        pending.persist_features.insert(updated.code.clone());
        self.flush(id, &project, &pending)?;
        Ok(updated)
    }

    /// Record the merge commit of the move that integrated an item (FTR-004): `sha` goes on the
    /// newest transition when it moved the item into `to` and carries no merge commit yet.
    /// Anything else is refused, so a later move or a second call never rewrites what was
    /// recorded. One board write.
    pub fn record_merge_commit(&self, id: &str, code: &str, to: &str, sha: &str) -> Result<()> {
        let mut project = self.load(id)?;
        let mut pending = Pending::default();
        let feature = project.feature_mut(code)?;
        let key = feature.code.clone();
        let Some(last) = feature.history.last_mut() else {
            return Err(CoreError::Unsupported(format!(
                "{code} has no move to record a merge commit on"
            )));
        };
        if last.to != to {
            return Err(CoreError::Unsupported(format!(
                "{code}'s newest move went to {}, not {to}: the merge commit was not recorded",
                last.to
            )));
        }
        if !last.merge_commit.is_empty() {
            return Err(CoreError::Unsupported(format!(
                "{code}'s move to {to} already records the merge commit {}",
                last.merge_commit
            )));
        }
        last.merge_commit = sha.to_string();
        pending.persist_features.insert(key);
        self.flush(id, &project, &pending)?;
        Ok(())
    }

    /// Set an item's story-point estimate (FEAT-121); `0` or less clears it.
    pub fn set_feature_points(&self, id: &str, code: &str, points: f64) -> Result<FeatureItem> {
        let mut project = self.load(id)?;
        let mut pending = Pending::default();
        let feature = project.feature_mut(code)?;
        feature.points = (points > 0.0).then_some(points);
        feature.updated_at = now_rfc3339();
        let updated = feature.clone();
        pending.persist_features.insert(updated.code.clone());
        self.flush(id, &project, &pending)?;
        Ok(updated)
    }

    /// A project's config alone, without its items (FEAT-200): what a write path needs to know
    /// before it writes, such as whether diagrams are checked strictly.
    pub fn read_project_config(&self, id: &str) -> Result<ProjectConfig> {
        if !self.project_exists(id) {
            return Err(CoreError::ProjectNotFound(id.to_string()));
        }
        self.read_config(id)
    }

    /// Set how the project treats Mermaid diagrams the lint finds problems in (FEAT-200).
    pub fn set_diagrams(
        &self,
        id: &str,
        diagrams: crate::config::DiagramsConfig,
    ) -> Result<ProjectConfig> {
        let mut project = self.load(id)?;
        project.config.diagrams = diagrams;
        self.save_config(id, &project.config)?;
        Ok(project.config)
    }

    /// Change which prefix each kind's code gets (FEAT-217). An invalid result is refused with its
    /// first problem, naming the entry, and nothing changes. Existing codes are never renamed.
    pub fn set_codes(&self, id: &str, change: crate::config::CodesChange) -> Result<ProjectConfig> {
        let mut project = self.load_meta(id)?;
        let codes = project.config.codes.apply(&change);
        let milestones =
            crate::config::milestone_prefixes(project.milestones.iter().map(|m| m.code.as_str()));
        if let Some(problem) = codes.problems(&milestones).into_iter().next() {
            return Err(CoreError::Unsupported(problem));
        }
        project.config.codes = codes;
        self.save_config(id, &project.config)?;
        Ok(project.config)
    }

    /// Replace a project's coverage rules (FEAT-197). An invalid set is refused with its first
    /// problem, naming the rule; an empty one removes them. Paths are stored as the board stores
    /// them.
    pub fn set_coverage(
        &self,
        id: &str,
        rules: Vec<crate::coverage::CoverageRule>,
    ) -> Result<ProjectConfig> {
        let mut project = self.load_meta(id)?;
        if let Some(problem) = crate::coverage::rule_problems(&rules, &project.config)
            .into_iter()
            .next()
        {
            return Err(CoreError::Unsupported(problem));
        }
        project.config.coverage = rules.iter().map(|r| r.normalized()).collect();
        self.save_config(id, &project.config)?;
        Ok(project.config)
    }

    /// Set what a project estimates in and whether it has sprints and releases (FEAT-121).
    pub fn set_cadence(
        &self,
        id: &str,
        unit: Option<crate::config::EstimateUnit>,
        cadence: crate::config::Cadence,
    ) -> Result<ProjectConfig> {
        let mut project = self.load(id)?;
        let mut cadence = cadence;
        // FTR-020: the recommended stages and gates are written when the choice is made, never on
        // a read, and only over what the project did not choose itself.
        let previous = project.config.cadence.clone();
        if cadence.has_ci
            && !previous.has_ci
            && previous.is_recommended()
            && previous.commit_gates.is_empty()
            && cadence.release_stages == previous.release_stages
            && cadence.release_gates == previous.release_gates
            && cadence.commit_gates.is_empty()
        {
            // Still exactly the recommended stages: the tag now waits for CI.
            let (_, gates, commit_gates) = crate::config::Cadence::recommended(true);
            cadence.release_gates = gates;
            cadence.commit_gates = commit_gates;
        } else if cadence.releases
            && !previous.releases
            && cadence.release_stages.is_empty()
            && cadence.release_gates.is_empty()
        {
            let (stages, gates, commit_gates) = crate::config::Cadence::recommended(cadence.has_ci);
            cadence.release_stages = stages;
            cadence.release_gates = gates;
            if cadence.commit_gates.is_empty() {
                cadence.commit_gates = commit_gates;
            }
        } else if previous.is_recommended()
            && cadence.release_gates == previous.release_gates
            && cadence.release_stages != previous.release_stages
            && !cadence.release_stages.is_empty()
        {
            // The gates were never the project's choice: the new stages take the defaults.
            cadence.release_gates.clear();
        }
        if let Some(release) = cadence.release.as_deref()
            && !["per_sprint", "every_n", "on_demand"].contains(&release)
        {
            return Err(CoreError::Unsupported(format!(
                "release cadence '{release}' is not one of per_sprint, every_n, on_demand"
            )));
        }
        crate::config::Cadence::validate_stages(&cadence.release_stages)
            .map_err(CoreError::Unsupported)?;
        // FTR-033 P4 Q3: turning releases on writes the stage gates the accepted baseline promised
        // while they were off, by the function acceptance uses, so the waiting gates land now.
        if cadence.releases && !previous.releases {
            let b = crate::baseline::load(self, id)?;
            crate::baseline::apply_stage_gates(
                &mut cadence,
                &crate::baseline::followed_in_force(&b),
            )?;
        }
        // FEAT-212: the gates must fit the stages, so a stage with a gate is not renamed away.
        cadence
            .validate_release_gates()
            .map_err(CoreError::Unsupported)?;
        crate::config::Cadence::validate_gate_docs(&cadence.gate_docs_patterns())
            .map_err(CoreError::Unsupported)?;
        if let Some(unit) = unit {
            project.config.estimate_unit = unit;
        }
        project.config.cadence = cadence;
        self.save_config(id, &project.config)?;
        Ok(project.config)
    }

    /// Declare a release stage's gate, or clear it back to the default with `None` (FEAT-212).
    pub fn set_release_gate(
        &self,
        id: &str,
        stage: &str,
        gate: Option<crate::releasegates::ReleaseGate>,
    ) -> Result<ProjectConfig> {
        let mut project = self.load(id)?;
        let mut cadence = project.config.cadence.clone();
        let stage = stage.trim();
        match gate {
            Some(gate) => {
                let stages = cadence.stages();
                if !stages.iter().any(|s| s == stage) {
                    return Err(CoreError::Unsupported(format!(
                        "'{stage}' is not a release stage — this project's are {}",
                        stages.join(", ")
                    )));
                }
                cadence.release_gates.insert(stage.to_string(), gate);
            }
            None => {
                cadence.release_gates.remove(stage);
            }
        }
        cadence
            .validate_release_gates()
            .map_err(CoreError::Unsupported)?;
        project.config.cadence = cadence;
        self.save_config(id, &project.config)?;
        Ok(project.config)
    }

    /// Set what the `prepare` action writes onto `release/<V>` (FEAT-212).
    pub fn set_release_prepare(
        &self,
        id: &str,
        prepare: crate::releasegates::ReleasePrepare,
    ) -> Result<ProjectConfig> {
        let mut project = self.load(id)?;
        let mut cadence = project.config.cadence.clone();
        cadence.release_prepare = prepare;
        cadence
            .validate_release_gates()
            .map_err(CoreError::Unsupported)?;
        project.config.cadence = cadence;
        self.save_config(id, &project.config)?;
        Ok(project.config)
    }

    /// Refuse sprint or release work on a project that has not switched it on (FEAT-121). Most
    /// projects follow a different rhythm; the refusal names the one line that turns it on.
    pub fn require_cadence(project: &Project, what: Capability) -> Result<()> {
        let on = match what {
            Capability::Sprints => project.config.cadence.sprints,
            Capability::Releases => project.config.cadence.releases,
        };
        if on {
            return Ok(());
        }
        let (name, flag) = match what {
            Capability::Sprints => ("sprints", "--sprints on"),
            Capability::Releases => ("releases", "--releases on"),
        };
        Err(CoreError::Unsupported(format!(
            "{} does not use {name}. Switch them on with `kanbanr config cadence {flag}` \
             (the scrum and agile presets do this for you).",
            project.id
        )))
    }

    pub fn set_default_state(&self, id: &str, state: &str) -> Result<ProjectConfig> {
        let mut project = self.load(id)?;
        if !project.config.has_status(state) {
            return Err(CoreError::UnknownStatus(state.to_string()));
        }
        project.config.default_state = state.to_string();
        self.save_config(id, &project.config)?;
        Ok(project.config)
    }

    pub fn set_displayed_states(&self, id: &str, states: Vec<String>) -> Result<ProjectConfig> {
        let mut project = self.load(id)?;
        for s in &states {
            if !project.config.has_status(s) {
                return Err(CoreError::UnknownStatus(s.clone()));
            }
            // A no-op state can never be displayed.
            if project.config.is_no_op(s) {
                return Err(CoreError::DisplayedNoOp(s.clone()));
            }
        }
        project.config.displayed_states = states;
        self.save_config(id, &project.config)?;
        Ok(project.config)
    }

    /// Set which statuses are functionally inert (no-op) dispositions. No-op states are removed
    /// from `displayed_states` to keep the "no-op ⇒ non-displayed" invariant.
    pub fn set_no_op_states(&self, id: &str, states: Vec<String>) -> Result<ProjectConfig> {
        let mut project = self.load(id)?;
        for s in &states {
            if !project.config.has_status(s) {
                return Err(CoreError::UnknownStatus(s.clone()));
            }
        }
        project
            .config
            .displayed_states
            .retain(|s| !states.contains(s));
        project.config.no_op_states = states;
        self.save_config(id, &project.config)?;
        Ok(project.config)
    }

    /// Rename a status everywhere: across the workflow config (`statuses`, `displayed_states`,
    /// `no_op_states`, `default_state`, and `transitions` — both the `from` keys and the `to`
    /// lists) AND migrate every feature currently in it (moving its on-disk `<status>/` files into
    /// the new folder and updating its `status`). A single, safe operation.
    pub fn rename_status(&self, id: &str, old: &str, new: &str) -> Result<ProjectConfig> {
        let mut project = self.load(id)?;
        let new = new.trim().to_string();
        if new.is_empty() {
            return Err(CoreError::InvalidName(new));
        }
        if old == new {
            return Ok(project.config); // no-op
        }
        if !project.config.has_status(old) {
            return Err(CoreError::UnknownStatus(old.to_string()));
        }
        if project.config.has_status(&new) {
            return Err(CoreError::Unsupported(format!(
                "status '{new}' already exists"
            )));
        }

        // 1) Rename throughout the config.
        let swap = |s: &mut String| {
            if s == old {
                *s = new.clone();
            }
        };
        project.config.statuses.iter_mut().for_each(swap);
        project.config.displayed_states.iter_mut().for_each(swap);
        project.config.no_op_states.iter_mut().for_each(swap);
        swap(&mut project.config.default_state);
        let renamed: std::collections::BTreeMap<String, Vec<String>> = project
            .config
            .transitions
            .iter()
            .map(|(from, tos)| {
                let k = if from == old {
                    new.clone()
                } else {
                    from.clone()
                };
                let v = tos
                    .iter()
                    .map(|t| if t == old { new.clone() } else { t.clone() })
                    .collect();
                (k, v)
            })
            .collect();
        project.config.transitions = renamed;
        // Coverage rules name stages too (FEAT-197); a role (`@design`) follows on its own.
        for rule in &mut project.config.coverage {
            if let Some(from) = rule.from.as_mut() {
                swap(from);
            }
            rule.in_stages.iter_mut().for_each(swap);
        }

        // 2) Migrate features in the old status to the new status folder.
        let migrating: Vec<FeatureItem> = project
            .features
            .iter()
            .filter(|f| f.status == old)
            .cloned()
            .collect();
        for f in &migrating {
            let mut moved = f.clone();
            moved.status = new.clone();
            moved.updated_at = now_rfc3339();
            self.persist_feature(id, &moved)?;
            self.remove_feature_files(id, old, &f.code);
        }
        // Drop the now-emptied old status folder (only its migrated feature files lived there).
        let _ = std::fs::remove_dir_all(self.status_dir(id, old));

        // Migrated feature statuses changed on disk; refresh the index cache from the in-memory
        // (post-rename) project so it doesn't go stale (this op bypasses `flush`) (FEAT-033).
        let entries: Vec<IndexEntry> = project
            .features
            .iter()
            .map(IndexEntry::from_feature)
            .collect();
        self.write_index(id, &entries)?;

        self.save_config(id, &project.config)?;
        Ok(project.config)
    }

    // ---- documentation ops ---------------------------------------------------------------
    //
    // Per-project documentation is a tree of markdown files under `<project>/docs/`. Folders
    // are arbitrary and nestable (e.g. `design/customer/overview.md`). The server reads these;
    // only the CLI writes them.

    fn docs_dir(&self, id: &str) -> PathBuf {
        self.project_dir(id).join("docs")
    }

    /// Validate a relative doc path (no absolute, no `..`) and resolve it under `docs/`.
    /// Ensures a `.md` extension.
    fn doc_path(&self, id: &str, rel: &str) -> Result<PathBuf> {
        use std::path::Component;
        let rel_norm = rel.replace('\\', "/");
        let mut p = PathBuf::from(&rel_norm);
        if p.extension().is_none() {
            p.set_extension("md");
        }
        for comp in p.components() {
            match comp {
                Component::Normal(_) => {}
                _ => return Err(CoreError::InvalidDocPath(rel.to_string())),
            }
        }
        if p.as_os_str().is_empty() {
            return Err(CoreError::InvalidDocPath(rel.to_string()));
        }
        Ok(self.docs_dir(id).join(p))
    }

    /// Relative path (forward-slashed, sans the docs/ root) for display/listing.
    fn doc_rel_display(base: &Path, path: &Path) -> String {
        path.strip_prefix(base)
            .unwrap_or(path)
            .to_string_lossy()
            .replace('\\', "/")
    }

    /// List all documentation files (relative paths), sorted.
    pub fn list_docs(&self, id: &str) -> Result<Vec<String>> {
        if !self.project_exists(id) {
            return Err(CoreError::ProjectNotFound(id.to_string()));
        }
        let base = self.docs_dir(id);
        let mut out = Vec::new();
        fn walk(dir: &Path, base: &Path, out: &mut Vec<String>) -> Result<()> {
            if !dir.is_dir() {
                return Ok(());
            }
            for entry in std::fs::read_dir(dir)? {
                let path = entry?.path();
                if path.is_dir() {
                    walk(&path, base, out)?;
                } else if path.extension().map(|e| e == "md").unwrap_or(false) {
                    out.push(Store::doc_rel_display(base, &path));
                }
            }
            Ok(())
        }
        walk(&base, &base, &mut out)?;
        out.sort();
        Ok(out)
    }

    /// Read a documentation file's markdown content.
    pub fn read_doc(&self, id: &str, rel: &str) -> Result<String> {
        if !self.project_exists(id) {
            return Err(CoreError::ProjectNotFound(id.to_string()));
        }
        let path = self.doc_path(id, rel)?;
        if !path.is_file() {
            return Err(CoreError::DocNotFound(rel.to_string()));
        }
        Ok(std::fs::read_to_string(path)?)
    }

    /// Create or overwrite a documentation file (creating parent folders as needed).
    pub fn write_doc(&self, id: &str, rel: &str, content: &str) -> Result<String> {
        self.write_doc_bytes(id, rel, content.as_bytes())
    }

    /// Create or overwrite a documentation file from raw bytes (binary assets like images live in
    /// the docs tree alongside the markdown, so they travel inside the data repo).
    pub fn write_doc_bytes(&self, id: &str, rel: &str, bytes: &[u8]) -> Result<String> {
        if !self.project_exists(id) {
            return Err(CoreError::ProjectNotFound(id.to_string()));
        }
        let path = self.doc_path(id, rel)?;
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        crate::atomic::write(&path, bytes)?;
        Ok(Self::doc_rel_display(&self.docs_dir(id), &path))
    }

    /// Read a documentation file's raw bytes (used to serve binary assets like images).
    pub fn read_doc_bytes(&self, id: &str, rel: &str) -> Result<Vec<u8>> {
        if !self.project_exists(id) {
            return Err(CoreError::ProjectNotFound(id.to_string()));
        }
        let path = self.doc_path(id, rel)?;
        if !path.is_file() {
            return Err(CoreError::DocNotFound(rel.to_string()));
        }
        Ok(std::fs::read(path)?)
    }

    /// Delete a documentation file.
    pub fn delete_doc(&self, id: &str, rel: &str) -> Result<()> {
        let path = self.doc_path(id, rel)?;
        if !path.is_file() {
            return Err(CoreError::DocNotFound(rel.to_string()));
        }
        std::fs::remove_file(path)?;
        Ok(())
    }

    /// Resolve a relative folder path (no `..`/absolute) under `docs/`. Empty == docs root.
    fn folder_path(&self, id: &str, rel: &str) -> Result<PathBuf> {
        use std::path::Component;
        let rel_norm = rel.replace('\\', "/");
        let p = PathBuf::from(&rel_norm);
        for comp in p.components() {
            match comp {
                Component::Normal(_) | Component::CurDir => {}
                _ => return Err(CoreError::InvalidDocPath(rel.to_string())),
            }
        }
        Ok(self.docs_dir(id).join(p))
    }

    /// Create/update a documentation folder's metadata (name + short description),
    /// creating the folder if needed.
    pub fn write_folder_meta(
        &self,
        id: &str,
        rel: &str,
        name: Option<String>,
        description: Option<String>,
    ) -> Result<()> {
        if !self.project_exists(id) {
            return Err(CoreError::ProjectNotFound(id.to_string()));
        }
        let dir = self.folder_path(id, rel)?;
        std::fs::create_dir_all(&dir)?;
        let meta_path = dir.join(FOLDER_META);
        let mut meta: FolderMeta = if meta_path.is_file() {
            Self::read_yaml(&meta_path)?
        } else {
            FolderMeta::default()
        };
        if let Some(n) = name {
            meta.name = n;
        }
        if let Some(d) = description {
            meta.description = d;
        }
        Self::write_yaml(&meta_path, &meta)?;
        Ok(())
    }

    /// Build the documentation tree (folders carry name/description; markdown files are leaves).
    pub fn doc_tree(&self, id: &str) -> Result<DocFolder> {
        if !self.project_exists(id) {
            return Err(CoreError::ProjectNotFound(id.to_string()));
        }
        let base = self.docs_dir(id);
        build_folder(&base, &base, String::new())
    }

    pub fn set_project_meta(
        &self,
        id: &str,
        name: Option<String>,
        description: Option<String>,
        repository: Option<String>,
        repository_private: Option<bool>,
    ) -> Result<ProjectConfig> {
        let mut project = self.load(id)?;
        if repository_private.is_some()
            && project.config.repository.is_none()
            && repository.as_deref().is_none_or(|u| u.trim().is_empty())
        {
            return Err(CoreError::Unsupported(format!(
                "no code repository is recorded for '{id}': `kanbanr project edit {id} --repository <URL>` first"
            )));
        }
        if let Some(n) = name {
            project.config.name = n;
        }
        if let Some(d) = description {
            project.config.description = d;
        }
        match repository.as_deref().map(str::trim) {
            Some("") => project.config.repository = None,
            Some(url) => {
                let repo = project
                    .config
                    .repository
                    .get_or_insert_with(Default::default);
                repo.url = url.to_string();
            }
            None => {}
        }
        if let (Some(private), Some(repo)) =
            (repository_private, project.config.repository.as_mut())
        {
            repo.private = private;
        }
        self.save_config(id, &project.config)?;
        crate::boardreadme::write(self)?; // a renamed or re-described project (FEAT-201)
        Ok(project.config)
    }
}

/// Recursively build a `DocFolder` for `dir`. `base` is the docs root, `rel` is the
/// forward-slashed path of `dir` relative to `base` (empty at the root).
fn build_folder(dir: &Path, base: &Path, rel: String) -> Result<DocFolder> {
    // Folder display name/description from its `_folder.yaml` (falling back to the dir name).
    let meta_path = dir.join(FOLDER_META);
    let meta: FolderMeta = if meta_path.is_file() {
        Store::read_yaml(&meta_path).unwrap_or_default()
    } else {
        FolderMeta::default()
    };
    let default_name = dir
        .file_name()
        .and_then(|s| s.to_str())
        .map(docs::title_from_stem)
        .unwrap_or_default();
    let name = if meta.name.is_empty() {
        default_name
    } else {
        meta.name
    };

    let mut folders = Vec::new();
    let mut files = Vec::new();
    if dir.is_dir() {
        let mut entries: Vec<PathBuf> = std::fs::read_dir(dir)?
            .filter_map(|e| e.ok().map(|e| e.path()))
            .collect();
        entries.sort();
        for path in entries {
            let fname = path.file_name().and_then(|s| s.to_str()).unwrap_or("");
            if path.is_dir() {
                let child_rel = if rel.is_empty() {
                    fname.to_string()
                } else {
                    format!("{rel}/{fname}")
                };
                folders.push(build_folder(&path, base, child_rel)?);
            } else if fname == FOLDER_META {
                continue;
            } else if path.extension().map(|e| e == "md").unwrap_or(false) {
                let rel_path = Store::doc_rel_display(base, &path);
                let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("");
                files.push(DocFile {
                    path: rel_path,
                    title: docs::title_from_stem(stem),
                });
            }
        }
    }

    Ok(DocFolder {
        path: rel,
        name,
        description: meta.description,
        folders,
        docs: files,
    })
}

/// A write's result with the diagram lint's findings attached as `diagram_warnings` (FEAT-200),
/// only when there are any.
fn with_diagram_warnings(
    mut v: serde_json::Value,
    warnings: &[crate::diagrams::DiagramFinding],
) -> serde_json::Value {
    if !warnings.is_empty() {
        v["diagram_warnings"] = serde_json::json!(warnings);
    }
    v
}

/// The "Imported from" spec section that preserves an imported item's original text (FEAT-042),
/// so the content outlives its source.
fn imported_section(src: &crate::models::Source, original: &str) -> String {
    let mut origin = format!("`{}` ({})", src.reference, src.system);
    if let Some(rev) = &src.revision {
        origin.push_str(&format!(" at commit `{rev}`"));
    }
    if let Some(url) = &src.url {
        origin.push_str(&format!(", <{url}>"));
    }
    let date = src.imported_at.get(..10).unwrap_or(&src.imported_at);
    // A fence longer than any backtick run in the original, so it can't close early.
    let longest = original
        .split(|c| c != '`')
        .map(str::len)
        .max()
        .unwrap_or(0);
    let fence = "`".repeat(longest.max(2) + 1);
    format!(
        "\n\n## Imported from\n\n{origin}, imported {date}.\n\n{fence}text\n{}\n{fence}\n",
        original.trim_end()
    )
}

/// A test's `at` names when it is checked (DEF-043): `pushed`, `cut` or one of the project's
/// release stages, and only on a project with releases.
fn check_test_stages(
    cadence: &crate::config::Cadence,
    code: &str,
    def: &crate::models::FeatureDefinition,
) -> Result<()> {
    let stages = cadence.stages();
    for r in &def.requirements {
        for t in &r.tests {
            let at = t.at.trim();
            if at.is_empty() {
                continue;
            }
            let id = &r.id;
            let name = &t.name;
            if !cadence.releases {
                return Err(CoreError::Refused(format!(
                    "{code} {id} test {name}: at '{at}' waits for a release stage, but this \
                     project has no releases"
                )));
            }
            if at != "pushed" && at != "cut" && !stages.iter().any(|s| s == at) {
                return Err(CoreError::Refused(format!(
                    "{code} {id} test {name}: at '{at}' is not a release stage — use pushed, cut \
                     or one of: {}",
                    stages.join(", ")
                )));
            }
        }
    }
    Ok(())
}

/// Give every requirement an id, leaving existing ones alone, so an author can write requirements
/// without inventing identifiers and still get stable link targets for tests, commits and ADRs.
/// Ids are handed out above the highest in use: a lower free id may belong to a deleted
/// requirement that a commit trailer still references.
fn assign_requirement_ids(definition: &mut crate::models::FeatureDefinition) {
    let mut taken: Vec<String> = definition
        .requirements
        .iter()
        .map(|r| r.id.trim().to_string())
        .filter(|id| !id.is_empty())
        .collect();
    for requirement in &mut definition.requirements {
        if requirement.id.trim().is_empty() {
            let id = validate::next_key("R-", &taken);
            taken.push(id.clone());
            requirement.id = id;
        } else {
            requirement.id = requirement.id.trim().to_string();
        }
    }
}

/// A document write a batch has validated but not yet made (FEAT-093).
enum DeferredDoc {
    Write {
        path: String,
        content: String,
    },
    Folder {
        path: String,
        name: Option<String>,
        description: Option<String>,
    },
}

/// What a document held before a batch wrote it, so a failure can put it back. `None` means it did
/// not exist, and restoring means removing it.
struct DocSnapshot {
    path: std::path::PathBuf,
    before: Option<Vec<u8>>,
}

/// What a gate decided about a move that it lets through (FEAT-113).
#[derive(Debug, Default)]
pub(crate) struct GateOutcome {
    /// Reported, not enforced: the gate's `warns`, a `warn` gate's gaps, or what an override passed.
    warnings: Vec<crate::readiness::Gap>,
    /// A blocking gate was passed over with a stated reason (DEF-056).
    overrode: bool,
}

/// A part of the cadence a project can switch on (FEAT-121).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Capability {
    Sprints,
    Releases,
}

/// The earlier entries of an append-only log in their order, then each incoming entry not already
/// among them, in its order. Nothing is removed; an entry the incoming list repeats is kept once.
fn merge_history<T: PartialEq + Clone>(previous: &[T], incoming: Vec<T>) -> Vec<T> {
    let mut merged = previous.to_vec();
    for entry in incoming {
        if !merged.contains(&entry) {
            merged.push(entry);
        }
    }
    merged
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn atomic_board(name: &str) -> (Store, PathBuf) {
        let dir = std::env::temp_dir().join(format!("kanbanr-store-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let store = Store::new(dir.clone());
        store
            .init_project("demo", ProjectConfig::default_for("demo"))
            .unwrap();
        store
            .add_milestone("demo", "M", "", vec![], Some("M".into()))
            .unwrap();
        (store, dir)
    }

    fn tmp_files(dir: &Path) -> Vec<PathBuf> {
        let mut found = Vec::new();
        for e in std::fs::read_dir(dir).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                found.extend(tmp_files(&p));
            } else if p.to_string_lossy().ends_with(crate::atomic::TEMP_SUFFIX) {
                found.push(p);
            }
        }
        found
    }

    /// DEF-043 R-1: a test's `at` must be `pushed`, `cut` or a release stage, and only on a
    /// project with releases.
    #[test]
    fn a_checked_at_value_must_name_a_release_stage() {
        let (store, dir) = atomic_board("checked-at");
        let f = store.add_feature("demo", "A", "spec", "M", None).unwrap();
        let def = |at: &str| crate::models::FeatureDefinition {
            statement: "s".into(),
            requirements: vec![crate::models::Requirement {
                text: "THE SYSTEM SHALL run CI".into(),
                tests: vec![crate::models::TestRef {
                    name: "ci::runs".into(),
                    at: at.into(),
                    ..Default::default()
                }],
                ..Default::default()
            }],
            ..Default::default()
        };
        let err = store
            .set_feature_definition("demo", &f.code, Some(def("pushed")))
            .unwrap_err()
            .to_string();
        assert!(err.contains("this project has no releases"), "{err}");
        let mut cadence = store.load("demo").unwrap().config.cadence;
        cadence.releases = true;
        store.set_cadence("demo", None, cadence).unwrap();
        let err = store
            .set_feature_definition("demo", &f.code, Some(def("staging-2")))
            .unwrap_err()
            .to_string();
        assert!(
            err.contains("at 'staging-2' is not a release stage — use pushed, cut or one of: "),
            "{err}"
        );
        let stages = store.load("demo").unwrap().config.cadence.stages();
        assert!(err.contains(&stages.join(", ")), "{err}");
        for at in ["pushed", "cut", stages[0].as_str(), ""] {
            store
                .set_feature_definition("demo", &f.code, Some(def(at)))
                .unwrap();
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// FTR-039 R-5: approving a change to tests only records `scope: tests` on its event; a later
    /// change beyond the tests, approved, records no scope.
    #[test]
    fn approving_a_tests_only_change_records_its_scope() {
        let (store, dir) = atomic_board("tests-only-scope");
        // path-compare: ok, the L-41 guard: the scratch folder is built from the same unresolved temp_dir()
        assert!(dir.starts_with(std::env::temp_dir()));
        let f = store.add_feature("demo", "A", "spec", "M", None).unwrap();
        let mut def = crate::models::FeatureDefinition {
            statement: "s".into(),
            requirements: vec![crate::models::Requirement {
                id: "R-1".into(),
                text: "THE SYSTEM SHALL run CI".into(),
                tests: vec![crate::models::TestRef {
                    name: "ci::runs".into(),
                    kind: "unit".into(),
                    ..Default::default()
                }],
                ..Default::default()
            }],
            ..Default::default()
        };
        store
            .set_feature_definition("demo", &f.code, Some(def.clone()))
            .unwrap();
        let first = store.approve_feature("demo", &f.code, "Ada").unwrap();
        let events = &first.definition.as_ref().unwrap().approvals;
        assert_eq!(
            events.last().unwrap().scope,
            "",
            "the first approval covers everything"
        );

        def.requirements[0].tests[0].name = "ci::runs_on_every_push".into();
        store
            .set_feature_definition("demo", &f.code, Some(def.clone()))
            .unwrap();
        let second = store.approve_feature("demo", &f.code, "Ada").unwrap();
        let events = &second.definition.as_ref().unwrap().approvals;
        assert_eq!(events.len(), 2);
        assert_eq!(events[1].verdict, "approved");
        assert_eq!(events[1].scope, "tests");
        // Written to the file, and read back.
        let read = store.load("demo").unwrap();
        let def_read = read.feature(&f.code).unwrap().definition.clone().unwrap();
        assert_eq!(def_read.approvals[1].scope, "tests");
        // `feature show` says so.
        let shown = crate::export::to_markdown(&second, None, None);
        assert!(shown.contains("**Approved** by Ada on "), "{shown}");
        assert!(shown.contains(" (tests only)"), "{shown}");

        def.requirements[0].text.push_str(" on every push");
        store
            .set_feature_definition("demo", &f.code, Some(def.clone()))
            .unwrap();
        let third = store.approve_feature("demo", &f.code, "Ada").unwrap();
        let events = &third.definition.as_ref().unwrap().approvals;
        assert_eq!(events[2].scope, "");
        assert!(!crate::export::to_markdown(&third, None, None).contains("(tests only)"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// DEF-025 R-3: a save replaces the item's file instead of writing into it.
    #[cfg(unix)]
    #[test]
    fn an_item_is_saved_by_replacing_its_files() {
        use std::os::unix::fs::MetadataExt;
        let (store, dir) = atomic_board("replace");
        let f = store.add_feature("demo", "A", "spec", "M", None).unwrap();
        let path = store.feature_path("demo", &f.status, &f.code);
        let before = std::fs::metadata(&path).unwrap().ino();
        store.set_feature_points("demo", &f.code, 3.0).unwrap();
        let after = std::fs::metadata(&path).unwrap().ino();
        assert_ne!(before, after, "the file was written in place");
        assert!(tmp_files(&dir).is_empty(), "{:?}", tmp_files(&dir));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// FTR-030 R-5: a board the monitor cannot write, with no `index.yaml`, still lists its
    /// items: the index is built in memory and nothing is written (ADR-0005).
    #[cfg(unix)]
    #[test]
    fn a_missing_index_on_a_read_only_board_is_built_in_memory() {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        let (store, dir) = atomic_board("ro-index");
        // The board is this test's own, under the temp dir (L-41).
        // path-compare: ok, the L-41 guard: the scratch folder is built from the same unresolved temp_dir()
        assert!(dir.starts_with(std::env::temp_dir()));
        if std::fs::metadata(&dir).unwrap().uid() == 0 {
            // Root writes through a read-only mode; the case cannot be made here.
            let _ = std::fs::remove_dir_all(&dir);
            return;
        }
        let f = store.add_feature("demo", "A", "spec", "M", None).unwrap();
        let index = store.index_path("demo");
        let _ = std::fs::remove_file(&index);
        let project = store.project_dir("demo");
        std::fs::set_permissions(&project, std::fs::Permissions::from_mode(0o555)).unwrap();
        let got = store.load_index("demo");
        std::fs::set_permissions(&project, std::fs::Permissions::from_mode(0o755)).unwrap();
        let entries = got.expect("a read-only board's index is served from memory");
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].code, f.code);
        assert!(!index.exists(), "nothing was written into the board");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// DEF-025 R-6: a leftover temporary file is not board data.
    #[test]
    fn a_leftover_temporary_file_is_not_read_as_board_data() {
        let (store, dir) = atomic_board("leftover");
        let f = store.add_feature("demo", "A", "spec", "M", None).unwrap();
        let before = store.load("demo").unwrap().features;
        let path = store.feature_path("demo", &f.status, &f.code);
        let folder = path.parent().unwrap();
        std::fs::write(folder.join(".F-1.1.1.tmp"), "{ not yaml").unwrap();
        std::fs::create_dir_all(folder.join("features-spec")).unwrap();
        std::fs::write(folder.join("features-spec").join(".F-1.1.1.tmp"), "garbage").unwrap();
        let after = store.load("demo").unwrap().features;
        assert_eq!(before.len(), after.len());
        assert_eq!(before[0].code, after[0].code);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// FTR-061 R-3: every task state change is kept in the task log with what the agent
    /// reported, by task write and by batch alike, in the same flush as the item; a state set to
    /// what it already is writes no event.
    #[test]
    fn a_task_state_change_is_logged_with_its_reported_cost() {
        let (store, dir) = atomic_board("tasklog");
        assert!(
            // path-compare: ok, the L-41 guard: the scratch folder is built from the same unresolved temp_dir()
            dir.starts_with(std::env::temp_dir()),
            "the board is the test's own"
        );
        let f = store.add_feature("demo", "Logged", "", "M", None).unwrap();
        store.move_feature("demo", &f.code, "Scheduled").unwrap();
        let list = store.add_todo_list("demo", &f.code, "work", None).unwrap();
        for text in ["one", "two"] {
            store
                .add_task(
                    "demo",
                    &f.code,
                    &list.code,
                    text,
                    None,
                    &TaskFields::default(),
                )
                .unwrap();
        }
        let hold = Some("the coordinator moves it");
        let none = TaskReport::default();
        store
            .set_task_state_reporting(
                "demo",
                &f.code,
                &list.code,
                "T1",
                TaskState::InProgress,
                hold,
                &none,
            )
            .unwrap();
        // Already in progress: no change, so no event.
        store
            .set_task_state_reporting(
                "demo",
                &f.code,
                &list.code,
                "T1",
                TaskState::InProgress,
                hold,
                &none,
            )
            .unwrap();
        let build = crate::tasklog::BuildTotals {
            runs: 2,
            red: 1,
            run_ms: 90_000,
            wait_ms: 30_000,
        };
        let (item, _) = store
            .set_task_state_reporting(
                "demo",
                &f.code,
                &list.code,
                "T1",
                TaskState::Completed,
                hold,
                &TaskReport {
                    tokens: Some(1200),
                    cost_usd: Some(0.3),
                    model: Some("sonnet".into()),
                    build: Some(build),
                },
            )
            .unwrap();

        let events = crate::tasklog::read_all(store.data_dir(), "demo");
        assert_eq!(events.len(), 2, "{events:?}");
        assert_eq!(
            (events[0].from, events[0].to),
            (TaskState::NotStarted, TaskState::InProgress)
        );
        assert_eq!(events[0].tokens, None);
        let done = &events[1];
        assert_eq!(
            (done.item.as_str(), done.todo.as_str(), done.task.as_str()),
            (f.code.as_str(), list.code.as_str(), "T1")
        );
        assert_eq!(
            (done.from, done.to),
            (TaskState::InProgress, TaskState::Completed)
        );
        assert_eq!(done.tokens, Some(1200));
        assert_eq!(done.cost_usd, Some(0.3));
        assert_eq!(done.model.as_deref(), Some("sonnet"));
        assert_eq!(done.build, Some(build));
        // One flush: the event's time is the `changed_at` the task write recorded, and the item
        // on disk holds the state the event names.
        let task = &item.todo_lists[0].tasks[0];
        assert_eq!(task.changed_at.as_deref(), Some(done.at.as_str()));
        let on_disk = store.load("demo").unwrap();
        let disk_task = &on_disk.feature(&f.code).unwrap().todo_lists[0].tasks[0];
        assert_eq!(disk_task.state, TaskState::Completed);

        // A batch's task.state carries tokens, cost and model to its event.
        let ops: Vec<crate::batch::BatchOp> = serde_json::from_value(json!([
            {"op": "task.state", "feature": f.code, "todo": list.code, "key": "T2",
             "state": "InProgress", "tokens": 50, "cost_usd": 0.01, "model": "haiku"}
        ]))
        .unwrap();
        store
            .apply_batch_held("demo", ops, false, hold, "")
            .unwrap();
        let events = crate::tasklog::read_all(store.data_dir(), "demo");
        assert_eq!(events.len(), 3, "{events:?}");
        let batched = &events[2];
        assert_eq!(batched.task, "T2");
        assert_eq!((batched.tokens, batched.cost_usd), (Some(50), Some(0.01)));
        assert_eq!(batched.model.as_deref(), Some("haiku"));
        assert_eq!(batched.build, None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// FEAT-214 R-14: a held task change leaves a finished item where it is and says why, by task
    /// write and by batch alike; unheld, the same change finishes it. Every state change is
    /// stamped with when it happened.
    #[test]
    fn hold_skips_auto_advance() {
        let dir = std::env::temp_dir().join(format!("kanbanr-store-hold-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let store = Store::new(dir.clone());
        store
            .init_project("demo", ProjectConfig::default_for("demo"))
            .unwrap();
        store
            .add_milestone("demo", "M", "", vec![], Some("M".into()))
            .unwrap();
        let item = |title: &str| {
            let f = store.add_feature("demo", title, "", "M", None).unwrap();
            store.move_feature("demo", &f.code, "Scheduled").unwrap();
            let list = store.add_todo_list("demo", &f.code, "work", None).unwrap();
            store
                .add_task(
                    "demo",
                    &f.code,
                    &list.code,
                    "one",
                    None,
                    &TaskFields::default(),
                )
                .unwrap();
            (f.code, list.code)
        };
        let hold = "all of the item's tasks are done, but it stays: the coordinator moves it";

        let (held_code, list) = item("Held");
        let (f, held) = store
            .set_task_state_held(
                "demo",
                &held_code,
                &list,
                "T1",
                TaskState::Completed,
                Some(hold),
            )
            .unwrap();
        assert_eq!(f.status, "Scheduled", "held: it stays where it is");
        assert_eq!(held.as_deref(), Some(hold), "and says why");
        let task = &f.todo_lists[0].tasks[0];
        assert!(task.changed_at.is_some(), "the change is stamped");

        let (batched, list2) = item("Batched");
        let ops: Vec<crate::batch::BatchOp> = serde_json::from_value(json!([
            {"op": "task.state", "feature": batched, "todo": list2, "key": "T1", "state": "Completed"}
        ]))
        .unwrap();
        let out = store
            .apply_batch_held("demo", ops, false, Some(hold), "")
            .unwrap();
        assert_eq!(out[0]["status"], "Scheduled", "{out:?}");
        assert_eq!(out[0]["held"], hold);

        let (free, list3) = item("Free");
        let (f, held) = store
            .set_task_state_reported("demo", &free, &list3, "T1", TaskState::Completed)
            .unwrap();
        assert_eq!(
            (f.status.as_str(), held),
            ("Completed", None),
            "unheld, it finishes"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A scratch board under the temp dir with project `demo` and milestone `M`, diagrams strict.
    fn strict_board(tag: &str) -> (Store, PathBuf) {
        let dir = std::env::temp_dir().join(format!("kanbanr-store-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let store = Store::new(dir.clone());
        store
            .init_project("demo", ProjectConfig::default_for("demo"))
            .unwrap();
        store
            .add_milestone("demo", "M", "", vec![], Some("M".into()))
            .unwrap();
        let strict = crate::config::DiagramsConfig {
            strict: true,
            ..Default::default()
        };
        store.set_diagrams("demo", strict).unwrap();
        (store, dir)
    }

    const BROKEN: &str = "# Spec\n\n```mermaid\nsequenceDiagram\n  A->>B: one; two\n```\n";
    const FINE: &str = "# Spec\n\n```mermaid\nsequenceDiagram\n  A->>B: one, two\n```\n";

    /// FEAT-200 R-3: on a strict project a spec or doc whose diagram fails the lint is refused,
    /// nothing changes, and the refusal names the file, block, line and rule.
    #[test]
    fn strict_diagrams_refuse_the_write() {
        let (store, dir) = strict_board("strict-write");
        let err = store
            .add_feature("demo", "Broken", BROKEN, "M", None)
            .unwrap_err();
        assert!(matches!(err, CoreError::InvalidDiagram(_)), "{err}");
        let msg = err.to_string();
        assert!(
            msg.contains("FEAT-001 spec, diagram #1, line 5") && msg.contains("semicolon_in_text"),
            "{msg}"
        );
        assert!(
            msg.contains("kanbanr config diagrams --strict off"),
            "{msg}"
        );
        assert!(
            store.load("demo").unwrap().features.is_empty(),
            "no item made"
        );

        // An edit is checked against the item's code, and leaves the spec as it was.
        let f = store.add_feature("demo", "Fine", FINE, "M", None).unwrap();
        let err = store
            .edit_feature("demo", &f.code, None, Some(BROKEN.into()), None, None)
            .unwrap_err();
        assert!(
            err.to_string().contains(&format!("{} spec", f.code)),
            "{err}"
        );
        assert_eq!(store.feature_spec("demo", &f.code).unwrap(), FINE);
        // A rename checks the code the item ends up with.
        let err = store
            .edit_feature(
                "demo",
                &f.code,
                None,
                Some(BROKEN.into()),
                None,
                Some("FEAT-900".into()),
            )
            .unwrap_err();
        assert!(err.to_string().contains("FEAT-900 spec"), "{err}");

        // A markdown doc written through the route is refused before it is written.
        let err = crate::dispatch::dispatch(
            &store,
            "PUT",
            "/projects/demo/docs/content",
            Some(&json!({ "path": "design/flow.md", "content": BROKEN })),
        )
        .unwrap_err();
        assert!(
            err.to_string().contains("docs/design/flow.md, diagram #1"),
            "{err}"
        );
        assert_eq!(err.status(), 400);
        assert!(
            store.read_doc("demo", "design/flow.md").is_err(),
            "not written"
        );
        // A file that is not markdown is not linted.
        crate::dispatch::dispatch(
            &store,
            "PUT",
            "/projects/demo/docs/content",
            Some(&json!({ "path": "notes.txt", "content": BROKEN })),
        )
        .unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// FEAT-200 R-3: a strict refusal anywhere in a batch changes nothing at all — dry run included.
    #[test]
    fn strict_diagrams_refuse_the_whole_batch() {
        let (store, dir) = strict_board("strict-batch");
        let batch = |ops: serde_json::Value, dry_run: bool| {
            crate::dispatch::dispatch(
                &store,
                "POST",
                "/projects/demo/batch",
                Some(&json!({ "operations": ops, "dry_run": dry_run })),
            )
        };
        let ops = json!([
            { "op": "feature.add", "title": "Fine", "milestone": "M", "spec": FINE },
            { "op": "doc.write", "path": "a.md", "content": FINE },
            { "op": "doc.write", "path": "b.md", "content": BROKEN },
        ]);
        for dry_run in [true, false] {
            let err = batch(ops.clone(), dry_run).unwrap_err();
            let msg = err.to_string();
            assert!(matches!(err, CoreError::BatchOpFailed(2, _)), "{msg}");
            assert!(msg.contains("docs/b.md, diagram #1, line 5"), "{msg}");
        }
        assert!(
            store.load("demo").unwrap().features.is_empty(),
            "nothing at all"
        );
        assert!(store.read_doc("demo", "a.md").is_err());

        let ops = json!([
            { "op": "feature.add", "ref": "x", "title": "Fine", "milestone": "M", "spec": FINE },
            { "op": "feature.edit", "code": "x", "spec": BROKEN },
        ]);
        let err = batch(ops, false).unwrap_err();
        assert!(matches!(err, CoreError::BatchOpFailed(1, _)), "{err}");
        assert!(err.to_string().contains("FEAT-001 spec"), "{err}");
        assert!(store.load("demo").unwrap().features.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// FTR-058 R-4: a batch whose `test.state` carries a duration keeps it in one `timings/` run
    /// file, and an op whose state and revision are what the item already holds (a timing-only
    /// op) leaves the item's file byte-identical, its `updated_at` and the activity log alone. A
    /// dry run writes nothing.
    #[test]
    fn a_timed_result_is_kept_in_a_run_file_and_an_unchanged_state_leaves_the_item_alone() {
        let (store, dir) = atomic_board("timed-result");
        assert!(
            // path-compare: ok, the L-41 guard: the scratch folder is built from the same unresolved temp_dir()
            dir.starts_with(std::env::temp_dir()),
            "the board is the test's own"
        );
        let f = store.add_feature("demo", "A", "spec", "M", None).unwrap();
        let def = crate::models::FeatureDefinition {
            statement: "s".into(),
            requirements: vec![crate::models::Requirement {
                id: "R-1".into(),
                text: "THE SYSTEM SHALL run CI".into(),
                tests: vec![crate::models::TestRef {
                    name: "ci::runs".into(),
                    kind: "unit".into(),
                    ..Default::default()
                }],
                ..Default::default()
            }],
            ..Default::default()
        };
        store
            .set_feature_definition("demo", &f.code, Some(def))
            .unwrap();
        let op = |state: &str, rev: &str, ms: u64| -> Vec<crate::batch::BatchOp> {
            serde_json::from_value(json!([{
                "op": "test.state", "feature": f.code, "requirement": "R-1",
                "test": "ci::runs", "state": state, "checked_rev": rev, "ms": ms,
            }]))
            .unwrap()
        };
        let timings = || crate::timings::runs(&store, "demo").unwrap();

        // A dry run writes no run file.
        store
            .apply_batch_with("demo", op("green", "abc1234", 7), true)
            .unwrap();
        assert!(timings().is_empty(), "a dry run writes nothing");

        // A changed state is recorded, and its duration kept in a run file at the op's revision.
        store
            .apply_batch_with("demo", op("green", "abc1234", 7), false)
            .unwrap();
        let runs = timings();
        assert_eq!(runs.len(), 1, "{runs:?}");
        assert_eq!(runs[0].rev, "abc1234");
        assert!(!runs[0].at.is_empty());
        assert_eq!(
            runs[0].tests,
            vec![crate::timings::TimingRow {
                code: f.code.clone(),
                requirement: "R-1".into(),
                test: "ci::runs".into(),
                passed: true,
                ms: 7,
                ..Default::default()
            }]
        );
        let item = store
            .load("demo")
            .unwrap()
            .feature(&f.code)
            .unwrap()
            .clone();
        let test = &item.definition.as_ref().unwrap().requirements[0].tests[0];
        assert_eq!(
            (test.state, test.checked_rev.as_str()),
            (crate::models::TestState::Green, "abc1234")
        );

        // The same state at the same revision, with a new duration: a timing-only op.
        let path = store.feature_path("demo", &item.status, &f.code);
        let before = std::fs::read(&path).unwrap();
        let activity = crate::activity::read_all(&dir, "demo").len();
        std::thread::sleep(std::time::Duration::from_millis(1100));
        store
            .apply_batch_with("demo", op("green", "abc1234", 9), false)
            .unwrap();
        assert_eq!(
            std::fs::read(&path).unwrap(),
            before,
            "an unchanged state leaves the item's file byte-identical"
        );
        assert_eq!(
            store
                .load("demo")
                .unwrap()
                .feature(&f.code)
                .unwrap()
                .updated_at,
            item.updated_at
        );
        assert_eq!(crate::activity::read_all(&dir, "demo").len(), activity);
        let runs = timings();
        assert_eq!(runs.len(), 2, "a second run file: {runs:?}");
        assert_eq!(runs[1].tests[0].ms, 9);
        assert!(runs[1].tests[0].passed);

        // A red is a change: recorded, and its row says it failed.
        store
            .apply_batch_with("demo", op("red", "abc1234", 3), false)
            .unwrap();
        let runs = timings();
        assert_eq!(runs.len(), 3);
        assert!(!runs[2].tests[0].passed);
        let item = store
            .load("demo")
            .unwrap()
            .feature(&f.code)
            .unwrap()
            .clone();
        assert_eq!(
            item.definition.as_ref().unwrap().requirements[0].tests[0].state,
            crate::models::TestState::Red
        );

        // An op with no duration writes no run file.
        let untimed: Vec<crate::batch::BatchOp> = serde_json::from_value(json!([{
            "op": "test.state", "feature": f.code, "requirement": "R-1",
            "test": "ci::runs", "state": "green", "checked_rev": "def5678",
        }]))
        .unwrap();
        store.apply_batch_with("demo", untimed, false).unwrap();
        assert_eq!(timings().len(), 3, "no duration, no run file");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// FTR-060 R-1: a task records the tasks it waits on, the files it writes and reads, and an
    /// estimate, on add and on edit; each is cleared by an empty value; a Completed task may still
    /// be edited; a bad path, an estimate of 0 and an unknown ref are refused and change nothing.
    #[test]
    fn a_tasks_dependencies_footprint_and_estimate_are_recorded() {
        let (store, dir) = atomic_board("taskfields");
        assert!(
            // path-compare: ok, the L-41 guard: the scratch folder is built from the same unresolved temp_dir()
            dir.starts_with(std::env::temp_dir()),
            "the board is the test's own"
        );
        let a = store.add_feature("demo", "A", "", "M", None).unwrap();
        let b = store.add_feature("demo", "B", "", "M", None).unwrap();
        let la = store.add_todo_list("demo", &a.code, "work", None).unwrap();
        let lb = store.add_todo_list("demo", &b.code, "work", None).unwrap();
        store
            .add_task(
                "demo",
                &a.code,
                &la.code,
                "first",
                None,
                &TaskFields::default(),
            )
            .unwrap();
        let other = store
            .add_task(
                "demo",
                &b.code,
                &lb.code,
                "other",
                None,
                &TaskFields::default(),
            )
            .unwrap();
        assert!(other.depends_on.is_empty() && !other.has_footprint());

        // Added with every field; another item's ref is stored as CODE/TL/T, duplicates dropped.
        let cross = format!("{}/{}/T1", b.code, lb.code);
        let t2 = store
            .add_task(
                "demo",
                &a.code,
                &la.code,
                "second",
                None,
                &TaskFields {
                    depends_on: Some(vec![" T1 ".into(), format!("demo:{cross}"), "T1".into()]),
                    writes: Some(vec!["api/src/store.rs".into(), "docs/".into()]),
                    reads: Some(vec!["api/src/models.rs".into()]),
                    estimate_h: Some(Some(1.5)),
                    text: None,
                },
            )
            .unwrap();
        assert_eq!(t2.key, "T2");
        assert_eq!(t2.depends_on, vec!["T1".to_string(), cross.clone()]);
        assert_eq!(t2.writes, vec!["api/src/store.rs", "docs/"]);
        assert_eq!(t2.reads, vec!["api/src/models.rs"]);
        assert_eq!(t2.estimate_h, Some(1.5));
        let stored = || {
            store
                .load("demo")
                .unwrap()
                .feature(&a.code)
                .unwrap()
                .todo_lists[0]
                .tasks[1]
                .clone()
        };
        assert_eq!(stored().depends_on, t2.depends_on, "written to the board");

        // Each field edited on its own; the others are left as they were.
        let edit = |fields: TaskFields| store.edit_task("demo", &a.code, &la.code, "T2", &fields);
        let t = edit(TaskFields {
            text: Some("second, renamed".into()),
            ..Default::default()
        })
        .unwrap();
        assert_eq!(t.text, "second, renamed");
        assert_eq!(t.writes, t2.writes, "an untouched field stays");
        let t = edit(TaskFields {
            depends_on: Some(vec!["TL-001/T1".into()]),
            ..Default::default()
        })
        .unwrap();
        assert_eq!(
            t.depends_on,
            vec!["TL-001/T1"],
            "a ref in this item is kept as given"
        );
        let t = edit(TaskFields {
            writes: Some(vec!["web/src/types.ts".into()]),
            ..Default::default()
        })
        .unwrap();
        assert_eq!(t.writes, vec!["web/src/types.ts"]);
        let t = edit(TaskFields {
            reads: Some(vec!["README.md".into()]),
            ..Default::default()
        })
        .unwrap();
        assert_eq!(t.reads, vec!["README.md"]);
        let t = edit(TaskFields {
            estimate_h: Some(Some(2.0)),
            ..Default::default()
        })
        .unwrap();
        assert_eq!(t.estimate_h, Some(2.0));
        assert_eq!(stored().estimate_h, Some(2.0));

        // A Completed task may still be edited.
        store
            .set_task_state("demo", &a.code, &la.code, "T2", TaskState::Completed)
            .unwrap();
        let t = edit(TaskFields {
            estimate_h: Some(Some(3.0)),
            ..Default::default()
        })
        .unwrap();
        assert_eq!(t.estimate_h, Some(3.0));
        assert_eq!(t.state, TaskState::Completed, "editing leaves the state");

        // Refused, and the board unchanged: bad paths, an estimate of 0, an unknown ref.
        let path = store.feature_path(
            "demo",
            &store.load("demo").unwrap().feature(&a.code).unwrap().status,
            &a.code,
        );
        let before = std::fs::read(&path).unwrap();
        for bad in [
            "../up.rs",
            "/abs.rs",
            "./here.rs",
            "a\\b.rs",
            "",
            "a/../b.rs",
        ] {
            let e = edit(TaskFields {
                writes: Some(vec![bad.into()]),
                ..Default::default()
            });
            assert!(e.is_err(), "{bad:?} is refused");
            let e = edit(TaskFields {
                reads: Some(vec![bad.into()]),
                ..Default::default()
            });
            assert!(e.is_err(), "{bad:?} is refused as a read too");
        }
        for bad in [0.0, -1.0, f64::NAN] {
            assert!(
                edit(TaskFields {
                    estimate_h: Some(Some(bad)),
                    ..Default::default()
                })
                .is_err(),
                "estimate {bad} is refused"
            );
        }
        assert!(
            edit(TaskFields {
                depends_on: Some(vec!["T9".into()]),
                ..Default::default()
            })
            .is_err(),
            "an unknown task is refused"
        );
        assert!(
            store
                .add_task(
                    "demo",
                    &a.code,
                    &la.code,
                    "bad",
                    None,
                    &TaskFields {
                        writes: Some(vec!["../x".into()]),
                        ..Default::default()
                    },
                )
                .is_err(),
            "a bad path is refused on add"
        );
        assert_eq!(std::fs::read(&path).unwrap(), before, "nothing was written");

        // Each field cleared by an empty value.
        let t = edit(TaskFields {
            depends_on: Some(vec![]),
            writes: Some(vec![]),
            reads: Some(vec![]),
            estimate_h: Some(None),
            text: None,
        })
        .unwrap();
        assert!(t.depends_on.is_empty() && t.writes.is_empty() && t.reads.is_empty());
        assert_eq!(t.estimate_h, None);
        let s = stored();
        assert!(s.depends_on.is_empty() && !s.has_footprint() && s.estimate_h.is_none());

        // The batch: task.add with fields, then task.edit, in one change.
        let ops: Vec<crate::batch::BatchOp> = serde_json::from_value(json!([
            {"op": "task.add", "feature": a.code, "todo": la.code, "text": "third",
             "depends_on": ["T2"], "writes": ["CHANGELOG.md"], "estimate_h": 0.5},
            {"op": "task.edit", "feature": a.code, "todo": la.code, "key": "T1",
             "depends_on": ["T3"], "reads": ["Makefile"]},
        ]))
        .unwrap();
        store.apply_batch("demo", ops).unwrap();
        let f = store
            .load("demo")
            .unwrap()
            .feature(&a.code)
            .unwrap()
            .clone();
        let tasks = &f.todo_lists[0].tasks;
        assert_eq!(tasks[2].depends_on, vec!["T2"]);
        assert_eq!(tasks[2].writes, vec!["CHANGELOG.md"]);
        assert_eq!(tasks[2].estimate_h, Some(0.5));
        assert_eq!(tasks[0].depends_on, vec!["T3"]);
        assert_eq!(tasks[0].reads, vec!["Makefile"]);
        // A cycle made by a batch is refused, and the batch changes nothing.
        let before = std::fs::read(store.feature_path("demo", &f.status, &f.code)).unwrap();
        let ops: Vec<crate::batch::BatchOp> = serde_json::from_value(json!([
            {"op": "task.edit", "feature": a.code, "todo": la.code, "key": "T2",
             "depends_on": ["T1"]},
        ]))
        .unwrap();
        assert!(
            store.apply_batch("demo", ops).is_err(),
            "T1 -> T3 -> T2 -> T1"
        );
        assert_eq!(
            std::fs::read(store.feature_path("demo", &f.status, &f.code)).unwrap(),
            before
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    // ---- FTR-056: a rename keeps the old code as an alias ------------------------------------

    fn rename(store: &Store, from: &str, to: &str) -> Result<FeatureItem> {
        store.edit_feature("demo", from, None, None, None, Some(to.to_string()))
    }

    fn item_file(dir: &Path, status: &str, code: &str) -> PathBuf {
        dir.join("projects/demo/features")
            .join(status)
            .join(format!("{code}.yaml"))
    }

    #[test]
    fn a_renamed_item_keeps_its_old_code_as_an_alias() {
        let (store, dir) = atomic_board("alias-keep");
        let f = store.add_feature("demo", "A", "spec", "M", None).unwrap();
        assert_eq!(f.code, "FEAT-001");
        let r = rename(&store, "FEAT-001", "DEF-001").unwrap();
        assert_eq!(r.code, "DEF-001");
        assert_eq!(r.aliases, ["FEAT-001"]);
        let p = store.load("demo").unwrap();
        assert_eq!(p.features.len(), 1);
        assert_eq!(p.feature("FEAT-001").unwrap().code, "DEF-001");
        assert_eq!(p.feature("DEF-001").unwrap().specification, "spec");
        let status = &p.features[0].status;
        assert!(item_file(&dir, status, "DEF-001").exists());
        assert!(!item_file(&dir, status, "FEAT-001").exists());
        let text = std::fs::read_to_string(item_file(&dir, status, "DEF-001")).unwrap();
        let (code_at, alias_at) = (text.find("code: DEF-001"), text.find("aliases:"));
        assert!(code_at < alias_at && alias_at.is_some(), "{text}");
        let spec = |c: &str| {
            dir.join("projects/demo/features")
                .join(status)
                .join("features-spec")
                .join(format!("{c}.md"))
        };
        assert!(spec("DEF-001").exists() && !spec("FEAT-001").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_rename_rewrites_dependencies_on_the_old_code_across_the_board() {
        let (store, dir) = atomic_board("alias-deps");
        store.add_feature("demo", "A", "", "M", None).unwrap();
        store.add_feature("demo", "B", "", "M", None).unwrap();
        store
            .set_feature_attrs(
                "demo",
                "FEAT-002",
                None,
                None,
                None,
                None,
                None,
                None,
                Some(vec!["FEAT-001".into()]),
            )
            .unwrap();
        store
            .init_project("other", ProjectConfig::default_for("other"))
            .unwrap();
        store
            .add_milestone("other", "M", "", vec![], Some("M".into()))
            .unwrap();
        store
            .add_feature("other", "C", "other spec", "M", None)
            .unwrap();
        store
            .set_feature_attrs(
                "other",
                "FEAT-001",
                None,
                None,
                None,
                None,
                None,
                None,
                Some(vec!["demo:FEAT-001".into()]),
            )
            .unwrap();
        rename(&store, "FEAT-001", "DEF-001").unwrap();
        let demo = store.load("demo").unwrap();
        assert_eq!(demo.feature("FEAT-002").unwrap().depends_on, ["DEF-001"]);
        let other = store.load("other").unwrap();
        let c = other.feature("FEAT-001").unwrap();
        assert_eq!(c.depends_on, ["demo:DEF-001"]);
        assert_eq!(c.specification, "other spec", "the spec is not blanked");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn renaming_back_to_an_earlier_code_keeps_every_code() {
        let (store, dir) = atomic_board("alias-back");
        store.add_feature("demo", "A", "", "M", None).unwrap();
        rename(&store, "FEAT-001", "DEF-001").unwrap();
        let back = rename(&store, "DEF-001", "FEAT-001").unwrap();
        assert_eq!(back.code, "FEAT-001");
        assert_eq!(back.aliases, ["DEF-001"]);
        // By an earlier code too: it acts on the item it names.
        let again = rename(&store, "DEF-001", "MNT-001").unwrap();
        assert_eq!(again.code, "MNT-001");
        assert_eq!(again.aliases, ["DEF-001", "FEAT-001"]);
        let p = store.load("demo").unwrap();
        assert_eq!(p.features.len(), 1);
        assert_eq!(crate::aliases::taken(&p).len(), 3);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_rename_keeps_the_items_approval_and_sign_offs_current() {
        let (store, dir) = atomic_board("alias-approval");
        store.add_feature("demo", "A", "spec", "M", None).unwrap();
        let def = crate::models::FeatureDefinition {
            statement: "s".into(),
            requirements: vec![crate::models::Requirement {
                text: "THE SYSTEM SHALL run CI".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        store
            .set_feature_definition("demo", "FEAT-001", Some(def))
            .unwrap();
        store.approve_feature("demo", "FEAT-001", "Ada").unwrap();
        store
            .signoff_feature("demo", "FEAT-001", "design-review", "Ada", "", "")
            .unwrap();
        let before = store.load("demo").unwrap();
        let d0 = before
            .feature("FEAT-001")
            .unwrap()
            .definition
            .clone()
            .unwrap();
        rename(&store, "FEAT-001", "DEF-001").unwrap();
        let after = store.load("demo").unwrap();
        let d1 = after
            .feature("DEF-001")
            .unwrap()
            .definition
            .clone()
            .unwrap();
        assert_eq!(d1.content_rev(), d0.content_rev());
        let approval = d1.approval.as_ref().expect("approval kept");
        assert_eq!(approval.rev, d1.content_rev(), "approval is still current");
        assert_eq!(d1.signoffs.len(), 1);
        assert_eq!(d1.signoffs[0].rev, d1.content_rev());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_sign_off_pin_kept_under_an_earlier_code_is_found() {
        let (store, dir) = atomic_board("alias-pin");
        store.add_feature("demo", "A", "spec", "M", None).unwrap();
        let path = store.pin_path("demo", "FEAT-001", "abc123");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, "the pinned text").unwrap();
        rename(&store, "FEAT-001", "DEF-001").unwrap();
        for code in ["DEF-001", "FEAT-001"] {
            assert_eq!(
                store.spec_pin_text("demo", code, "abc123").as_deref(),
                Some("the pinned text"),
                "{code}"
            );
        }
        assert!(store.spec_pin_text("demo", "DEF-001", "zzz").is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_earlier_code_is_never_given_to_a_new_item() {
        let (store, dir) = atomic_board("alias-noreuse");
        store.add_feature("demo", "A", "", "M", None).unwrap();
        rename(&store, "FEAT-001", "DEF-001").unwrap();
        let err = store
            .add_feature("demo", "B", "", "M", Some("FEAT-001".into()))
            .unwrap_err()
            .to_string();
        assert!(err.contains("was an earlier code of DEF-001"), "{err}");
        let err = store
            .add_feature("demo", "B", "", "M", Some("DEF-001".into()))
            .unwrap_err()
            .to_string();
        assert!(err.contains("DEF-001 is DEF-001's code"), "{err}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_counter_skips_numbers_held_as_aliases() {
        let (store, dir) = atomic_board("alias-counter");
        for t in ["A", "B", "C"] {
            store.add_feature("demo", t, "", "M", None).unwrap();
        }
        rename(&store, "FEAT-003", "DEF-003").unwrap();
        let next = store.add_feature("demo", "D", "", "M", None).unwrap();
        assert_eq!(next.code, "FEAT-004");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn renaming_to_another_items_earlier_code_is_refused() {
        let (store, dir) = atomic_board("alias-refuse");
        store.add_feature("demo", "A", "", "M", None).unwrap();
        store.add_feature("demo", "B", "", "M", None).unwrap();
        rename(&store, "FEAT-001", "DEF-001").unwrap();
        let err = rename(&store, "FEAT-002", "FEAT-001")
            .unwrap_err()
            .to_string();
        assert!(err.contains("was an earlier code of DEF-001"), "{err}");
        let err = rename(&store, "FEAT-002", "DEF-001")
            .unwrap_err()
            .to_string();
        assert!(err.contains("DEF-001 is DEF-001's code"), "{err}");
        let p = store.load("demo").unwrap();
        assert_eq!(p.feature("FEAT-002").unwrap().code, "FEAT-002");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A board of three mismatched items (a bug, a chore, a feature), a dependency among them and
    /// one from another project, under this board's kind prefixes.
    fn recode_board(name: &str) -> (Store, PathBuf) {
        let (store, dir) = atomic_board(name);
        for (title, kind) in [("A", "bug"), ("B", "chore"), ("C", "feature")] {
            store
                .add_feature_of_kind("demo", title, "spec", "M", None, Some(kind))
                .unwrap();
        }
        store
            .set_codes(
                "demo",
                crate::config::CodesChange {
                    set: [("feature", "FTR"), ("bug", "DEF"), ("chore", "MNT")]
                        .into_iter()
                        .map(|(k, v)| (k.to_string(), v.to_string()))
                        .collect(),
                    ..Default::default()
                },
            )
            .unwrap();
        store
            .set_feature_attrs(
                "demo",
                "FEAT-003",
                None,
                None,
                None,
                None,
                None,
                None,
                Some(vec!["FEAT-001".into()]),
            )
            .unwrap();
        store
            .init_project("other", ProjectConfig::default_for("other"))
            .unwrap();
        store
            .add_milestone("other", "M", "", vec![], Some("M".into()))
            .unwrap();
        store.add_feature("other", "D", "", "M", None).unwrap();
        store
            .set_feature_attrs(
                "other",
                "FEAT-001",
                None,
                None,
                None,
                None,
                None,
                None,
                Some(vec!["demo:FEAT-002".into()]),
            )
            .unwrap();
        (store, dir)
    }

    /// R-7: every mismatched item is renamed with its alias, dependencies follow, in one write.
    #[test]
    fn applying_a_recode_plan_renames_every_item_in_one_write() {
        let (store, dir) = recode_board("recode-apply");
        let plan = crate::aliases::recode_plan(&store.load("demo").unwrap());
        assert_eq!(plan.renames.len(), 3);
        let applied = store.apply_recode("demo", &plan.rev).unwrap();
        assert_eq!(applied, plan);
        let p = store.load("demo").unwrap();
        for (old, new) in [
            ("FEAT-001", "DEF-001"),
            ("FEAT-002", "MNT-001"),
            ("FEAT-003", "FTR-001"),
        ] {
            let f = p.feature(new).unwrap();
            assert_eq!(f.code, new);
            assert_eq!(f.aliases, [old]);
            assert_eq!(p.feature(old).unwrap().code, new, "{old} still resolves");
            assert_eq!(f.specification, "spec");
            assert!(item_file(&dir, &f.status, new).exists());
            assert!(!item_file(&dir, &f.status, old).exists());
        }
        assert_eq!(p.feature("FTR-001").unwrap().depends_on, ["DEF-001"]);
        let other = store.load("other").unwrap();
        assert_eq!(
            other.feature("FEAT-001").unwrap().depends_on,
            ["demo:MNT-001"]
        );
        // Nothing is left to do.
        let again = crate::aliases::recode_plan(&p);
        assert!(again.renames.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_stale_recode_plan_is_refused_and_changes_nothing() {
        let (store, dir) = recode_board("recode-stale");
        let plan = crate::aliases::recode_plan(&store.load("demo").unwrap());
        store
            .add_feature_of_kind("demo", "E", "", "M", None, Some("bug"))
            .unwrap();
        let tree = |d: &Path| {
            let mut out = Vec::new();
            let mut stack = vec![d.to_path_buf()];
            while let Some(dir) = stack.pop() {
                for e in std::fs::read_dir(&dir).unwrap().flatten() {
                    let p = e.path();
                    if p.is_dir() {
                        stack.push(p);
                    } else {
                        out.push((p.clone(), std::fs::read(&p).unwrap()));
                    }
                }
            }
            out.sort();
            out
        };
        let before = tree(&dir);
        let err = store.apply_recode("demo", &plan.rev).unwrap_err();
        assert!(matches!(err, CoreError::Refused(_)), "{err:?}");
        assert!(
            err.to_string().contains("the board changed after the plan"),
            "{err}"
        );
        assert_eq!(tree(&dir), before, "no file changed");
        assert!(store.apply_recode("demo", "").is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
