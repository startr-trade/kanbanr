//! The published read API (FEAT-177): the daemon's **public** read routes, and the OpenAPI 3.1
//! description of them, version 1.
//!
//! The public set is the routes the monitor uses, plus the obvious reads. Every other read route
//! the daemon answers is **internal**: served, but not covered, and free to change. Write routes
//! are never part of it. A breaking change to a public route means a v2, under `/api/v2/`, with v1
//! kept for a deprecation period (`docs/guide/project/stability.md`).
//!
//! The response schemas are derived from the Rust types the routes serialize (feature `schema`),
//! so a field cannot change without the description changing with it. [`document`] is
//! deterministic: `cargo run -p kanbanr-core --features schema --example openapi` writes it to
//! `docs/guide/reference/openapi.json`, the daemon serves those bytes, and the contract test fails
//! when the committed copy and the code disagree.

use schemars::generate::SchemaSettings;
use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde_json::{Map, Value, json};

/// The version of the read API this document describes.
pub const API_VERSION: &str = "1";

/// Where a parameter goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum In {
    Path,
    Query,
}

/// What a parameter holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    String,
    Integer,
    Boolean,
    /// One of these strings.
    OneOf(&'static [&'static str]),
}

/// One parameter of a route.
#[derive(Debug, Clone, Copy)]
pub struct Param {
    pub name: &'static str,
    pub location: In,
    pub required: bool,
    pub kind: Kind,
    pub description: &'static str,
}

/// What a route answers with when it succeeds.
#[derive(Clone, Copy)]
pub enum Response {
    /// `application/json`, with this schema.
    Json(fn(&mut SchemaGenerator) -> Schema),
    /// Text of this media type.
    Text(&'static str),
    /// A file's bytes, with the media type its name implies.
    Bytes,
    /// `text/event-stream`: event `changed`, data the project id that changed, or `*`.
    Sse,
    /// Text of this media type, or `application/json` with `?format=json`.
    TextOrJson(&'static str, fn(&mut SchemaGenerator) -> Schema),
}

/// One public route.
#[derive(Clone, Copy)]
pub struct RouteDoc {
    /// The path as served, with `{name}` for path parameters.
    pub path: &'static str,
    pub summary: &'static str,
    pub params: &'static [Param],
    pub response: Response,
}

impl RouteDoc {
    /// Whether the route answers about a project, and so can fail: an unknown project or item is
    /// a 404, a board newer than the daemon a 409, a malformed request a 400.
    pub fn can_fail(&self) -> bool {
        self.path.starts_with("/api/projects/") || self.path.starts_with("/api/portfolio")
    }
}

/// The status codes an error can carry, and what each means. Errors are `text/plain`.
pub const ERRORS: &[(u16, &str)] = &[
    (
        400,
        "The request is malformed: a missing or invalid parameter, or an unsupported format.",
    ),
    (404, "No such project, item, sprint or document."),
    (
        409,
        "The board was written by a newer kanbanr than this daemon; upgrade it. Or, for a view or \
         position read, no checkout here holds the position asked for: the body names the position \
         the checkout does hold.",
    ),
    (500, "The board could not be read."),
];

fn schema_of<T: JsonSchema>(g: &mut SchemaGenerator) -> Schema {
    g.subschema_for::<T>()
}

/// The project's facts record, or `{}` when it has none (FTR-005).
fn facts_or_empty(g: &mut SchemaGenerator) -> Schema {
    let facts = g.subschema_for::<crate::facts::Facts>();
    json_schema!({
        "anyOf": [
            facts,
            { "type": "object", "maxProperties": 0, "description": "No facts record is set." }
        ]
    })
}

fn any_object(_: &mut SchemaGenerator) -> Schema {
    json_schema!({ "type": "object", "description": "An OpenAPI 3.1 document: this one." })
}

const PROJECT: Param = Param {
    name: "project",
    location: In::Path,
    required: true,
    kind: Kind::String,
    description: "The project's id.",
};
const CODE: Param = Param {
    name: "code",
    location: In::Path,
    required: true,
    kind: Kind::String,
    description: "The item's code, such as FEAT-001.",
};
const GROUP: Param = Param {
    name: "key",
    location: In::Path,
    required: true,
    kind: Kind::String,
    description: "The review group's key, such as approve, docs-folded or manual.",
};
const ROW: Param = Param {
    name: "row",
    location: In::Path,
    required: true,
    kind: Kind::String,
    description: "The row's key, percent-encoded: an item's code, or for a manual check \
                  <CODE>/<R-n>/<test>.",
};
const PLAN_ROW: Param = Param {
    name: "key",
    location: In::Path,
    required: true,
    kind: Kind::String,
    description: "The Plan row's key: sprint:<code>, release:<version> or milestone:<code>.",
};
const DOC_PATH: Param = Param {
    name: "path",
    location: In::Query,
    required: true,
    kind: Kind::String,
    description: "The document's path under the project's docs, forward-slashed.",
};
const REPO_PATH: Param = Param {
    name: "path",
    location: In::Query,
    required: true,
    kind: Kind::String,
    description: "The file's path in the code repository, forward-slashed, such as \
                  docs/guide/intro.md.",
};
const AT_PICK: Param = Param {
    name: "at",
    location: In::Query,
    required: false,
    kind: Kind::String,
    description: "The position to read at: main (the default), worktree, an item code, a sprint \
                  code, a release version, a commit or a position text. One the repository \
                  cannot resolve is a 400 saying why; a commit it lacks, or no repository, a 409.",
};

/// The public v1 routes, in the order the document lists them.
pub fn public_routes() -> Vec<RouteDoc> {
    use crate::server::{Health, Meta};
    vec![
        // ---- meta and health ----
        RouteDoc {
            path: "/healthz",
            summary: "Liveness probe",
            params: &[],
            response: Response::Json(schema_of::<Health>),
        },
        RouteDoc {
            path: "/api/meta",
            summary: "What this daemon can do, and who an approval here would be attributed to",
            params: &[],
            response: Response::Json(schema_of::<Meta>),
        },
        RouteDoc {
            path: "/api/openapi.json",
            summary: "This description of the public read API",
            params: &[],
            response: Response::Json(any_object),
        },
        // ---- projects ----
        RouteDoc {
            path: "/api/projects",
            summary: "The projects on the board",
            params: &[],
            response: Response::Json(schema_of::<Vec<crate::dispatch::ProjectSummary>>),
        },
        // Several boards on one read-only server (FTR-040): a data folder is a list of one.
        RouteDoc {
            path: "/api/boards",
            summary: "The boards this server shows, in order, each with its projects",
            params: &[],
            response: Response::Json(schema_of::<Vec<crate::boards::BoardInfo>>),
        },
        RouteDoc {
            path: "/api/projects/{project}",
            summary: "A project: its configuration, milestones and items",
            params: &[PROJECT],
            response: Response::Json(schema_of::<crate::store::Project>),
        },
        // The monitor's reads (DEF-081): a page reads the index and its own slice, not the board.
        RouteDoc {
            path: "/api/projects/{project}/index",
            summary: "The project's compact index",
            params: &[PROJECT],
            response: Response::Json(schema_of::<crate::monitorindex::CompactIndex>),
        },
        RouteDoc {
            path: "/api/projects/{project}/config",
            summary: "The project's configuration",
            params: &[PROJECT],
            response: Response::Json(schema_of::<crate::config::ProjectConfig>),
        },
        RouteDoc {
            path: "/api/projects/{project}/features/{code}",
            summary: "One item, with its specification",
            params: &[PROJECT, CODE],
            response: Response::Json(schema_of::<crate::models::FeatureItem>),
        },
        RouteDoc {
            path: "/api/projects/{project}/features",
            summary: "Items, without specifications",
            params: &[
                PROJECT,
                Param {
                    name: "status",
                    location: In::Query,
                    required: false,
                    kind: Kind::String,
                    description: "Only the items in this status.",
                },
                Param {
                    name: "milestone",
                    location: In::Query,
                    required: false,
                    kind: Kind::String,
                    description: "Only the items in this milestone.",
                },
            ],
            response: Response::Json(schema_of::<Vec<crate::models::FeatureItem>>),
        },
        // ---- project views ----
        RouteDoc {
            path: "/api/projects/{project}/charter",
            summary: "The project's charter: purpose, goals, scope and constraints",
            params: &[PROJECT],
            response: Response::Json(schema_of::<crate::charter::Charter>),
        },
        RouteDoc {
            path: "/api/projects/{project}/charter/progress",
            summary: "The charter's progress: each goal's items and proven requirements, the \
                      releases travelled, the lessons by theme and cycle, and recent wins",
            params: &[PROJECT],
            response: Response::Json(schema_of::<crate::charterview::CharterProgress>),
        },
        RouteDoc {
            path: "/api/projects/{project}/facts",
            summary: "The project's facts (FTR-005): its languages, runtimes, where it runs, its \
                      parts and its data; `{}` when no facts record is set",
            params: &[PROJECT],
            response: Response::Json(facts_or_empty),
        },
        RouteDoc {
            path: "/api/projects/{project}/catalog",
            summary: "The project's content catalog (FTR-005): each row with whether it applies \
                      and why, its source's state and its protections, and the (question, \
                      perspective) cells no applying row fills; no rows with no catalog",
            params: &[PROJECT],
            response: Response::Json(schema_of::<crate::catalog::CatalogStatus>),
        },
        RouteDoc {
            path: "/api/projects/{project}/catalog/baseline",
            summary: "The system baseline (FTR-006): where it stands (not initialised, awaiting \
                      acceptance, accepted or changed since), the rows that changed against the \
                      latest acceptance, and the prepared acceptance waiting on the person",
            params: &[PROJECT],
            response: Response::Json(schema_of::<crate::review::SystemBaselineReview>),
        },
        RouteDoc {
            path: "/api/projects/{project}/readiness",
            summary: "What each live item is missing, and its next stages, keyed by code",
            params: &[PROJECT],
            response: Response::Json(schema_of::<crate::readiness::ProjectReadiness>),
        },
        RouteDoc {
            path: "/api/projects/{project}/features/{code}/readiness",
            summary: "What one item is missing, and what its next stages ask",
            params: &[PROJECT, CODE],
            response: Response::Json(schema_of::<crate::readiness::ReadinessView>),
        },
        RouteDoc {
            path: "/api/projects/{project}/features/{code}/diagrams",
            summary: "The Mermaid blocks of an item's spec and affects_docs, with the lint's findings",
            params: &[PROJECT, CODE],
            response: Response::Json(schema_of::<crate::diagrams::ItemDiagrams>),
        },
        RouteDoc {
            path: "/api/projects/{project}/review",
            summary: "What is waiting for a person's agreement, in the order to ask it",
            params: &[PROJECT],
            response: Response::Json(schema_of::<Vec<crate::review::ReviewEntry>>),
        },
        // The Review page's decision groups (FTR-038): counts first, then one group, then one row.
        RouteDoc {
            path: "/api/projects/{project}/review/outline",
            summary: "The Review page's decision groups from the process alone, before any is counted",
            params: &[PROJECT],
            response: Response::Json(schema_of::<Vec<crate::reviewgroups::GroupOutline>>),
        },
        RouteDoc {
            path: "/api/projects/{project}/review/summary",
            summary: "The decision groups waiting for the person, each counted, in the page's order",
            params: &[PROJECT],
            response: Response::Json(schema_of::<Vec<crate::reviewgroups::GroupCount>>),
        },
        RouteDoc {
            path: "/api/projects/{project}/review/groups/{key}",
            summary: "One decision group's rows, in the default order",
            params: &[PROJECT, GROUP],
            response: Response::Json(schema_of::<crate::reviewgroups::GroupSlice>),
        },
        RouteDoc {
            path: "/api/projects/{project}/review/groups/{key}/rows/{row}",
            summary: "One row's full evidence",
            params: &[PROJECT, GROUP, ROW],
            response: Response::Json(schema_of::<crate::reviewgroups::RowEvidence>),
        },
        RouteDoc {
            path: "/api/projects/{project}/releases",
            summary: "The project's releases, each with what it ships",
            params: &[
                PROJECT,
                Param {
                    name: "scope",
                    location: In::Query,
                    required: false,
                    kind: Kind::OneOf(&["current", "planned", "past"]),
                    description: "One Releases tab, newest first (FTR-041): current (at a stage, \
                                  not shipped), planned (not yet at a stage) or past (shipped or \
                                  superseded). Without it, every release.",
                },
            ],
            response: Response::Json(schema_of::<Vec<crate::releases::ReleaseReport>>),
        },
        // ---- the Releases page (FTR-041) ----
        RouteDoc {
            path: "/api/projects/{project}/releases/summary",
            summary: "The Releases page's counts per tab (current, planned, past) and the tab it opens on",
            params: &[PROJECT],
            response: Response::Json(schema_of::<crate::releases::ReleasesSummary>),
        },
        RouteDoc {
            path: "/api/projects/{project}/releases/{version}/items",
            summary: "One release's item table: each item's status, tests, approval and sign-offs",
            params: &[
                PROJECT,
                Param {
                    name: "version",
                    location: In::Path,
                    required: true,
                    kind: Kind::String,
                    description: "The release's version, such as 1.0.",
                },
            ],
            response: Response::Json(schema_of::<Vec<crate::releases::ReleaseItemRow>>),
        },
        RouteDoc {
            path: "/api/projects/{project}/releases/{version}/measures",
            summary: "One release's flow measures (FTR-127): the newest derivation of the nine outcomes, this release's targets, the previous measured release's outcomes and the checks that caught nothing in the last five measured releases",
            params: &[
                PROJECT,
                Param {
                    name: "version",
                    location: In::Path,
                    required: true,
                    kind: Kind::String,
                    description: "The release's version, such as 1.0.",
                },
            ],
            response: Response::Json(schema_of::<crate::measures::MeasuresView>),
        },
        RouteDoc {
            path: "/api/projects/{project}/sprints",
            summary: "The project's sprints",
            params: &[PROJECT],
            response: Response::Json(schema_of::<Vec<crate::sprints::Sprint>>),
        },
        RouteDoc {
            path: "/api/projects/{project}/sprints/{sprint}",
            summary: "One sprint's report",
            params: &[
                PROJECT,
                Param {
                    name: "sprint",
                    location: In::Path,
                    required: true,
                    kind: Kind::String,
                    description: "The sprint's code, or `active` for the sprint in progress.",
                },
            ],
            response: Response::Json(schema_of::<crate::sprints::SprintReport>),
        },
        RouteDoc {
            path: "/api/projects/{project}/adrs",
            summary: "The project's architecture decision records",
            params: &[PROJECT],
            response: Response::Json(schema_of::<Vec<crate::adr::Adr>>),
        },
        RouteDoc {
            path: "/api/projects/{project}/lessons",
            summary: "The lessons worth showing, most believed first",
            params: &[
                PROJECT,
                Param {
                    name: "for",
                    location: In::Query,
                    required: false,
                    kind: Kind::String,
                    description: "Only the lessons that bear on this item.",
                },
                Param {
                    name: "all",
                    location: In::Query,
                    required: false,
                    kind: Kind::String,
                    description: "Present: every lesson, retired ones included.",
                },
            ],
            response: Response::Json(schema_of::<Vec<crate::lessons::Lesson>>),
        },
        RouteDoc {
            path: "/api/projects/{project}/process",
            summary: "How the project's workflow stands against the process it was applied from",
            params: &[PROJECT],
            response: Response::Json(schema_of::<crate::library::ProcessStatus>),
        },
        RouteDoc {
            path: "/api/projects/{project}/manual-tests",
            summary: "The manual tests waiting for a person: each one not yet green, with its \
                      requirement and the check to make, live work first, then finished work",
            params: &[PROJECT],
            response: Response::Json(schema_of::<Vec<crate::manual::ManualWaiting>>),
        },
        RouteDoc {
            path: "/api/projects/{project}/gates",
            summary: "The gate each status's moves are judged by, keyed by status: role-addressed \
                      gates resolved, the built-in rule included",
            params: &[PROJECT],
            response: Response::Json(
                schema_of::<std::collections::BTreeMap<String, crate::config::Gate>>,
            ),
        },
        RouteDoc {
            path: "/api/projects/{project}/releases/{version}/cut-preview",
            summary: "What cutting a release now would ship and carry over, with nothing written",
            params: &[
                PROJECT,
                Param {
                    name: "version",
                    location: In::Path,
                    required: true,
                    kind: Kind::String,
                    description: "The release's version, such as 1.0.",
                },
            ],
            response: Response::Json(schema_of::<Vec<crate::releases::CutPreview>>),
        },
        RouteDoc {
            path: "/api/projects/{project}/gate-results",
            summary: "The gate results recorded for the project, oldest first: which gate, which \
                      commit, passed or failed, who and when",
            params: &[
                PROJECT,
                Param {
                    name: "name",
                    location: In::Query,
                    required: false,
                    kind: Kind::String,
                    description: "Only this gate's results.",
                },
                Param {
                    name: "commit",
                    location: In::Query,
                    required: false,
                    kind: Kind::String,
                    description: "Only results for the commit with this hash (or prefix).",
                },
            ],
            response: Response::Json(schema_of::<Vec<crate::gates::GateResult>>),
        },
        RouteDoc {
            path: "/api/projects/{project}/timings",
            summary: "Each test's last duration from the kept runs since the newest shipped \
                      release, or the newest 50 with none (FTR-058): with code, the item's tracked \
                      tests only, by requirement and test name; a test not timed in them is not \
                      listed",
            params: &[
                PROJECT,
                Param {
                    name: "code",
                    location: In::Query,
                    required: false,
                    kind: Kind::String,
                    description: "Only this item's tests.",
                },
            ],
            response: Response::Json(schema_of::<crate::timings::TimingsView>),
        },
        RouteDoc {
            path: "/api/projects/{project}/timings/report",
            summary: "The slowest tests by last duration, and those whose time grew most since \
                      the newest shipped release, derived from the kept runs since it (the newest \
                      50 with none)",
            params: &[
                PROJECT,
                Param {
                    name: "top",
                    location: In::Query,
                    required: false,
                    kind: Kind::Integer,
                    description: "How many rows each list gives: 10 by default, at most 100.",
                },
            ],
            response: Response::Json(schema_of::<crate::timings::TimingReport>),
        },
        RouteDoc {
            path: "/api/projects/{project}/decisions",
            summary: "Where the project's decisions are taken (FTR-028): the mode and its \
                      history, every delegation with where it stands, the decisions the agent took \
                      under one for the person to keep or undo, and what waits for a decision \
                      where",
            params: &[PROJECT],
            response: Response::Json(schema_of::<crate::decisions::DecisionsView>),
        },
        RouteDoc {
            path: "/api/projects/{project}/baseline",
            summary: "The project's engineering baseline (FTR-033): the packs it follows with \
                      their drift, every area with its standing answer and entries, every \
                      revision with what accepting it does, and the charter's constraints",
            params: &[PROJECT],
            response: Response::Json(schema_of::<crate::baseline::BaselineView>),
        },
        RouteDoc {
            path: "/api/projects/{project}/prepared",
            summary: "The records the agent prepared for the person to confirm (FTR-034), newest \
                      first: each with its sources, where it stands, the person's answer and the \
                      equivalent verdict command",
            params: &[
                PROJECT,
                Param {
                    name: "state",
                    location: In::Query,
                    required: false,
                    kind: Kind::String,
                    description: "open (the default): only those waiting; all: every record.",
                },
                Param {
                    name: "item",
                    location: In::Query,
                    required: false,
                    kind: Kind::String,
                    description: "Only records about this item.",
                },
                Param {
                    name: "release",
                    location: In::Query,
                    required: false,
                    kind: Kind::String,
                    description: "Only records about this release.",
                },
            ],
            response: Response::Json(schema_of::<Vec<crate::prepared::PreparedView>>),
        },
        RouteDoc {
            path: "/api/projects/{project}/planning",
            summary: "The person's planning decisions made on the monitor pages (FTR-049), oldest \
                      first: each with its derived state (pending until the agent carries it out or \
                      declines it) and its outcome",
            params: &[
                PROJECT,
                Param {
                    name: "state",
                    location: In::Query,
                    required: false,
                    kind: Kind::OneOf(&crate::planning::STATES),
                    description: "Only decisions in this state; every decision when absent.",
                },
            ],
            response: Response::Json(schema_of::<Vec<crate::planning::PlanningView>>),
        },
        RouteDoc {
            path: "/api/projects/{project}/planning/{id}/check",
            summary: "A planning decision checked, with nothing changed (FTR-049): the reasons to \
                      decline it, the warnings for the agent to judge, and the nearest valid move",
            params: &[
                PROJECT,
                Param {
                    name: "id",
                    location: In::Path,
                    required: true,
                    kind: Kind::String,
                    description: "The decision's id, such as PD-3.",
                },
            ],
            response: Response::Json(schema_of::<crate::planning::Assessment>),
        },
        RouteDoc {
            path: "/api/projects/{project}/recode",
            summary: "What a bulk recode would do, with nothing changed (FTR-056): each item whose \
                      code's prefix is not its kind's, with the code it would become, and the \
                      plan's revision. Applying it is the person's `POST` with that revision",
            params: &[PROJECT],
            response: Response::Json(schema_of::<crate::aliases::RecodePlan>),
        },
        RouteDoc {
            path: "/api/projects/{project}/releases/{version}/plan",
            summary: "What promoting a release would do, with nothing changed: the button, each \
                      step and condition, what is missing and, for the cut, what ships. The \
                      monitor reads the code repository only when started in the project folder",
            params: &[
                PROJECT,
                Param {
                    name: "version",
                    location: In::Path,
                    required: true,
                    kind: Kind::String,
                    description: "The release's version, such as 1.0.",
                },
                Param {
                    name: "stage",
                    location: In::Query,
                    required: false,
                    kind: Kind::String,
                    description: "The stage to plan a move to; the next one when absent.",
                },
                Param {
                    name: "reason",
                    location: In::Query,
                    required: false,
                    kind: Kind::String,
                    description: "Why the release moves back, for a move to an earlier stage.",
                },
            ],
            response: Response::Json(schema_of::<crate::releases::ReleasePlan>),
        },
        // ---- diagrams ----
        RouteDoc {
            path: "/api/projects/{project}/workflow",
            summary: "The workflow as a Mermaid state diagram",
            params: &[
                PROJECT,
                Param {
                    name: "format",
                    location: In::Query,
                    required: true,
                    kind: Kind::OneOf(&["mermaid"]),
                    description: "The diagram language; only `mermaid`.",
                },
            ],
            response: Response::Text("text/plain; charset=utf-8"),
        },
        RouteDoc {
            path: "/api/projects/{project}/gantt",
            summary: "The schedule as a Mermaid gantt diagram, by milestone",
            params: &[PROJECT],
            response: Response::Text("text/plain; charset=utf-8"),
        },
        RouteDoc {
            path: "/api/projects/{project}/ready/tasks",
            summary: "What can start now, task by task (FTR-060): the tasks in progress, the tasks \
                      free to start with their critical-path mark and remaining chain, why each \
                      other open task waits, and with lanes up to that many ready tasks that can \
                      start together, critical path first",
            params: &[
                PROJECT,
                Param {
                    name: "lanes",
                    location: In::Query,
                    required: false,
                    kind: Kind::Integer,
                    description: "Propose up to this many conflict-free ready tasks to start \
                                  together.",
                },
            ],
            response: Response::Json(schema_of::<crate::taskgraph::TaskReadiness>),
        },
        RouteDoc {
            path: "/api/projects/{project}/plan/flow",
            summary: "The flow plan (FTR-061): a scope's work in agent-hours over its task graph \
                      (total, done and remaining, the critical path and its length, the widest \
                      parallelism and its profile), what runs, what is ready and what each \
                      blocked task waits on, and a forecast in hours from now per lane count, \
                      bounded by build slots; the only dates are those a person set",
            params: &[
                PROJECT,
                Param {
                    name: "scope",
                    location: In::Query,
                    required: false,
                    kind: Kind::String,
                    description: "`sprint:<code>`, `release:<version>`, `milestone:<code>` or \
                                  `open`; the running sprint, else `open`, when absent.",
                },
                Param {
                    name: "lanes",
                    location: In::Query,
                    required: false,
                    kind: Kind::String,
                    description: "Lane counts to forecast, comma-separated (`1,4,8`); 1, 4 and \
                                  8 plus the sprint's own lanes when absent.",
                },
                Param {
                    name: "slots",
                    location: In::Query,
                    required: false,
                    kind: Kind::Integer,
                    description: "Build slots; the sprint's, else the project's build settings \
                                  on this machine, when absent.",
                },
                Param {
                    name: "build_share",
                    location: In::Query,
                    required: false,
                    kind: Kind::String,
                    description: "The part of a task's time spent in builds, over 0 and at \
                                  most 1; measured once five tasks have builds, else 0.25, when \
                                  absent.",
                },
            ],
            response: Response::Json(schema_of::<crate::forecast::FlowPlan>),
        },
        // ---- docs ----
        RouteDoc {
            path: "/api/projects/{project}/docs",
            summary: "The project's documentation tree",
            params: &[PROJECT],
            response: Response::Json(schema_of::<crate::docs::DocFolder>),
        },
        // ---- positions and views (FTR-003) ----
        RouteDoc {
            path: "/api/projects/{project}/position",
            summary: "The live position of the code repository the daemon was started in: its \
                      commit plus a hash of the uncommitted changes, and the changed paths",
            params: &[PROJECT],
            response: Response::Json(schema_of::<crate::position::PositionAnswer>),
        },
        RouteDoc {
            path: "/api/projects/{project}/views/docs",
            summary: "The markdown docs under a folder, drawn at the live position or at `at`, \
                      with an ID that repeats while the position, the board and the question \
                      repeat; an ID only when the answer is exact",
            params: &[
                PROJECT,
                Param {
                    name: "root",
                    location: In::Query,
                    required: false,
                    kind: Kind::String,
                    description: "The folder whose markdown files are drawn (default docs).",
                },
                Param {
                    name: "max-nodes",
                    location: In::Query,
                    required: false,
                    kind: Kind::Integer,
                    description: "The most files drawn (default 60).",
                },
                Param {
                    name: "at",
                    location: In::Query,
                    required: false,
                    kind: Kind::String,
                    description: "A position text: a commit, or a commit plus `+` and a dirty \
                                  hash. A clean commit is read from the repository; a dirty \
                                  position only while the checkout is at it, else a 409.",
                },
            ],
            response: Response::Json(schema_of::<crate::views::ViewAnswer>),
        },
        // ---- docs at a position you pick (FTR-004) ----
        RouteDoc {
            path: "/api/projects/{project}/positions",
            summary: "The positions the picker offers: main, the working tree, each sprint and \
                      each release, with whether each resolves in the code repository and why not",
            params: &[PROJECT],
            response: Response::Json(schema_of::<Vec<crate::picks::PickView>>),
        },
        RouteDoc {
            path: "/api/projects/{project}/positions/resolve",
            summary: "A pick resolved to a position: its commit, where a read takes its bytes \
                      from, the banner label and the rule used",
            params: &[PROJECT, AT_PICK],
            response: Response::Json(schema_of::<crate::picks::Picked>),
        },
        RouteDoc {
            path: "/api/projects/{project}/repo-docs",
            summary: "The markdown files under the code repository's docs/ at a pick, read with \
                      nothing checked out",
            params: &[PROJECT, AT_PICK],
            response: Response::Json(schema_of::<crate::repodocs::RepoTree>),
        },
        RouteDoc {
            path: "/api/projects/{project}/repo-docs/content",
            summary: "A repository doc at a pick: its text and blob, the position it was read at \
                      and from where, or why it is missing there and whether main has it",
            params: &[PROJECT, REPO_PATH, AT_PICK],
            response: Response::Json(schema_of::<crate::repodocs::RepoDoc>),
        },
        RouteDoc {
            path: "/api/projects/{project}/repo-docs/raw",
            summary: "A repository file's bytes at a pick, such as an image",
            params: &[PROJECT, REPO_PATH, AT_PICK],
            response: Response::Bytes,
        },
        RouteDoc {
            path: "/api/projects/{project}/docs/content",
            summary: "A document's text",
            params: &[PROJECT, DOC_PATH],
            response: Response::Text("text/markdown; charset=utf-8"),
        },
        RouteDoc {
            path: "/api/projects/{project}/docs/raw",
            summary: "A documentation file's bytes, such as an image",
            params: &[PROJECT, DOC_PATH],
            response: Response::Bytes,
        },
        // ---- drift (FTR-045) ----
        RouteDoc {
            path: "/api/projects/{project}/drift/latest",
            summary: "The latest background drift result, with its revisions and age",
            params: &[
                PROJECT,
                Param {
                    name: "flags",
                    location: In::Query,
                    required: false,
                    kind: Kind::Boolean,
                    description: "Include the flags; true when absent. With false, only the \
                                  state, revisions and count.",
                },
            ],
            response: Response::Json(schema_of::<crate::docdrift::Latest>),
        },
        // ---- what needs the person (FTR-048) ----
        RouteDoc {
            path: "/api/projects/{project}/attention",
            summary: "What needs the person, each kind counted, the person's own decisions totalled",
            params: &[PROJECT],
            response: Response::Json(schema_of::<crate::attention::Attention>),
        },
        // ---- the project Overview (FTR-048) ----
        RouteDoc {
            path: "/api/projects/{project}/overview",
            summary: "The project Overview: what needs the person, what is happening now, what the board holds, goals, recent decisions and activity",
            params: &[PROJECT],
            response: Response::Json(schema_of::<crate::overview::Overview>),
        },
        // ---- the Plan view (FTR-043) ----
        RouteDoc {
            path: "/api/projects/{project}/plan/summary",
            summary: "The Plan page's counts per tab (current, planned, past) and the tab it opens on",
            params: &[PROJECT],
            response: Response::Json(schema_of::<crate::planview::PlanSummary>),
        },
        RouteDoc {
            path: "/api/projects/{project}/plan",
            summary: "One Plan tab: its timeline's span and its rows of sprints, releases and milestones",
            params: &[
                PROJECT,
                Param {
                    name: "scope",
                    location: In::Query,
                    required: true,
                    kind: Kind::OneOf(&["current", "planned", "past"]),
                    description: "The tab: current (today's window), planned (a quarter ahead) or \
                                  past (closed sprints and shipped releases).",
                },
            ],
            response: Response::Json(schema_of::<crate::planview::PlanSlice>),
        },
        RouteDoc {
            path: "/api/projects/{project}/plan/rows/{key}",
            summary: "One Plan row's items, each placed on the timeline and marked on the critical path",
            params: &[PROJECT, PLAN_ROW],
            response: Response::Json(schema_of::<crate::planview::RowBody>),
        },
        // ---- items, filtered (FTR-048) ----
        RouteDoc {
            path: "/api/projects/{project}/items",
            summary: "Items, filtered",
            params: &[
                PROJECT,
                Param {
                    name: "kind",
                    location: In::Query,
                    required: false,
                    kind: Kind::String,
                    description: "Only items of this kind, compared lower-cased and trimmed; \
                                  `none` for items with no kind.",
                },
                Param {
                    name: "status",
                    location: In::Query,
                    required: false,
                    kind: Kind::String,
                    description: "Only items in this status.",
                },
                Param {
                    name: "milestone",
                    location: In::Query,
                    required: false,
                    kind: Kind::String,
                    description: "Only items in this milestone.",
                },
                Param {
                    name: "goal",
                    location: In::Query,
                    required: false,
                    kind: Kind::String,
                    description: "Only items whose definition serves this charter goal.",
                },
                Param {
                    name: "sprint",
                    location: In::Query,
                    required: false,
                    kind: Kind::String,
                    description: "Only items planned into this sprint.",
                },
                Param {
                    name: "release",
                    location: In::Query,
                    required: false,
                    kind: Kind::String,
                    description: "Only items assigned to this release.",
                },
                Param {
                    name: "evidence",
                    location: In::Query,
                    required: false,
                    kind: Kind::OneOf(crate::items::Evidence::VALUES),
                    description: "Only items whose evidence shows this: a red test, a planned \
                                  test, stale evidence, a requirement unproven, every \
                                  requirement proven, or a requirement with no test.",
                },
            ],
            response: Response::Json(schema_of::<Vec<crate::items::ItemRow>>),
        },
        // ---- activity ----
        RouteDoc {
            path: "/api/projects/{project}/activity",
            summary: "Recent changes to the project, newest first",
            params: &[
                PROJECT,
                Param {
                    name: "ref",
                    location: In::Query,
                    required: false,
                    kind: Kind::String,
                    description: "Only the changes to this item.",
                },
                Param {
                    name: "ongoing",
                    location: In::Query,
                    required: false,
                    kind: Kind::Boolean,
                    description: "Only changes to items in a status that is not a board column.",
                },
                Param {
                    name: "limit",
                    location: In::Query,
                    required: false,
                    kind: Kind::Integer,
                    description: "At most this many entries; 25 when absent.",
                },
            ],
            response: Response::Json(schema_of::<Vec<crate::activity::Activity>>),
        },
        // ---- export ----
        RouteDoc {
            path: "/api/projects/{project}/features/{code}/export",
            summary: "One item, as Markdown, or as JSON with `?format=json`",
            params: &[
                PROJECT,
                CODE,
                Param {
                    name: "format",
                    location: In::Query,
                    required: false,
                    kind: Kind::OneOf(&["md", "json"]),
                    description: "`json` for JSON; `md`, or none, for Markdown.",
                },
            ],
            response: Response::TextOrJson(
                "text/markdown; charset=utf-8",
                schema_of::<crate::export::FeatureExport<'static>>,
            ),
        },
        // ---- portfolio ----
        RouteDoc {
            path: "/api/portfolio",
            summary: "The workspace: its programs and their projects",
            params: &[],
            response: Response::Json(schema_of::<crate::portfolio::PortfolioView>),
        },
        RouteDoc {
            path: "/api/portfolio/rollups",
            summary: "Progress rolled up by program and project",
            params: &[],
            response: Response::Json(schema_of::<crate::portfolio::RollupReport>),
        },
        RouteDoc {
            path: "/api/portfolio/board",
            summary: "Every project's items on one board, in normalized lanes",
            params: &[],
            response: Response::Json(schema_of::<crate::portfolio::BoardReport>),
        },
        RouteDoc {
            path: "/api/portfolio/plan",
            summary: "The portfolio's timeline: one row per project with sprints or releases on",
            params: &[],
            response: Response::Json(schema_of::<crate::planview::PortfolioPlan>),
        },
        // ---- live updates ----
        RouteDoc {
            path: "/api/projects/{project}/events",
            summary: "Server-sent events: `changed` whenever this project changes",
            params: &[PROJECT],
            response: Response::Sse,
        },
        RouteDoc {
            path: "/api/events",
            summary: "Server-sent events: `changed` whenever anything on the board changes",
            params: &[],
            response: Response::Sse,
        },
    ]
}

/// The settings every schema here is generated with: JSON Schema 2020-12 (what OpenAPI 3.1
/// uses), definitions under `components/schemas`, and the shape a response is *serialized* in.
pub fn settings() -> SchemaSettings {
    SchemaSettings::draft2020_12()
        .with(|s| {
            s.definitions_path = "/components/schemas".into();
            s.meta_schema = None;
        })
        .for_serialize()
        .with_transform(absent_is_not_null as fn(&mut Schema))
}

/// A field a response may leave out is left out when it has nothing to say, never sent as null:
/// every optional field the responses can omit is an `Option` skipped when `None`
/// (`skip_serializing_if = "Option::is_none"`). The derived schema would otherwise also allow
/// null for it, and a client would have to handle a value it never receives. The contract test
/// validates real bodies against the result, so a field that did send null would fail there.
fn absent_is_not_null(schema: &mut Schema) {
    if let Some(obj) = schema.as_object_mut() {
        let required: Vec<String> = obj
            .get("required")
            .and_then(Value::as_array)
            .map(|r| {
                r.iter()
                    .filter_map(|v| v.as_str().map(String::from))
                    .collect()
            })
            .unwrap_or_default();
        if let Some(Value::Object(props)) = obj.get_mut("properties") {
            for (name, prop) in props.iter_mut() {
                if !required.contains(name) {
                    strip_null(prop);
                }
            }
        }
    }
    schemars::transform::transform_subschemas(&mut (absent_is_not_null as fn(&mut Schema)), schema);
}

/// `schema` without its null alternative.
fn strip_null(schema: &mut Value) {
    let Some(obj) = schema.as_object_mut() else {
        return;
    };
    let mut stripped = false;
    if let Some(Value::Array(types)) = obj.get_mut("type") {
        let before = types.len();
        types.retain(|t| t != "null");
        stripped = types.len() != before;
        if types.len() == 1 {
            let only = types[0].clone();
            obj.insert("type".into(), only);
        }
    }
    if let Some(Value::Array(alts)) = obj.get_mut("anyOf") {
        let before = alts.len();
        alts.retain(|a| a.get("type").and_then(Value::as_str) != Some("null"));
        stripped |= alts.len() != before;
        if alts.len() == 1 {
            let only = alts.remove(0);
            obj.remove("anyOf");
            if let Value::Object(fields) = only {
                for (k, v) in fields {
                    obj.entry(k).or_insert(v);
                }
            }
        }
    }
    if stripped && obj.get("default") == Some(&Value::Null) {
        obj.remove("default");
    }
}

fn param_schema(kind: Kind) -> Value {
    match kind {
        Kind::String => json!({ "type": "string" }),
        Kind::Integer => json!({ "type": "integer", "minimum": 0 }),
        Kind::Boolean => json!({ "type": "boolean" }),
        Kind::OneOf(values) => json!({ "type": "string", "enum": values }),
    }
}

fn sse() -> Value {
    json!({
        "description": "A stream of server-sent events. Each is `event: changed`, with `data:` the \
            id of the project that changed, or `*` for a change to the board as a whole.",
        "content": { "text/event-stream": { "schema": { "type": "string" } } },
    })
}

fn operation(route: &RouteDoc, g: &mut SchemaGenerator) -> Value {
    let params: Vec<Value> = route
        .params
        .iter()
        .map(|p| {
            json!({
                "name": p.name,
                "in": match p.location { In::Path => "path", In::Query => "query" },
                "required": p.required,
                "description": p.description,
                "schema": param_schema(p.kind),
            })
        })
        .collect();
    let ok = match route.response {
        Response::Json(schema) => json!({
            "description": "OK",
            "content": { "application/json": { "schema": schema(g) } },
        }),
        Response::Text(mime) => json!({
            "description": "OK",
            "content": { mime: { "schema": { "type": "string" } } },
        }),
        Response::Bytes => json!({
            "description": "The file's bytes; the media type follows its extension (png, jpg, \
                gif, svg, webp, pdf; md and txt as text/plain), application/octet-stream \
                otherwise.",
            "content": { "*/*": { "schema": { "type": "string", "contentMediaType": "application/octet-stream" } } },
        }),
        Response::Sse => sse(),
        Response::TextOrJson(mime, schema) => json!({
            "description": "OK: Markdown, or JSON with `?format=json`.",
            "content": {
                mime: { "schema": { "type": "string" } },
                "application/json": { "schema": schema(g) },
            },
        }),
    };
    let mut responses = Map::new();
    responses.insert("200".into(), ok);
    if route.can_fail() {
        for (code, _) in ERRORS {
            responses.insert(
                code.to_string(),
                json!({ "$ref": format!("#/components/responses/E{code}") }),
            );
        }
    }
    let mut op = json!({
        "summary": route.summary,
        "operationId": operation_id(route.path),
        "responses": responses,
    });
    if !params.is_empty() {
        op["parameters"] = Value::Array(params);
    }
    json!({ "get": op })
}

/// A stable operation id from a path: `/api/projects/{project}/docs/raw` → `getProjectDocsRaw`.
fn operation_id(path: &str) -> String {
    let mut id = String::from("get");
    for seg in path.split('/').filter(|s| !s.is_empty() && *s != "api") {
        if seg.starts_with('{') {
            continue;
        }
        for word in seg.split(['-', '.', '_']) {
            let mut chars = word.chars();
            if let Some(first) = chars.next() {
                id.extend(first.to_uppercase());
                id.push_str(chars.as_str());
            }
        }
    }
    // Two routes differing only in a parameter would collide; the one with the parameter says so.
    if path.ends_with('}') {
        id.push_str("One");
    }
    id
}

/// The OpenAPI 3.1 document for v1. Deterministic: every object's keys are sorted, so it can be
/// committed and diffed.
pub fn document() -> Value {
    let mut g = settings().into_generator();
    let mut paths = Map::new();
    for route in public_routes() {
        paths.insert(route.path.to_string(), operation(&route, &mut g));
    }
    let mut errors = Map::new();
    for (code, why) in ERRORS {
        errors.insert(
            format!("E{code}"),
            json!({
                "description": why,
                "content": { "text/plain; charset=utf-8": { "schema": { "type": "string" } } },
            }),
        );
    }
    let doc = json!({
        "openapi": "3.1.0",
        "jsonSchemaDialect": "https://json-schema.org/draft/2020-12/schema",
        "info": {
            "title": "kanbanr read API",
            "version": API_VERSION,
            "summary": "The view daemon's public read routes.",
            "description": "The read-only routes `kanbanr serve` answers for the monitor and for \
                tools built on the board. Version 1 stays at `/api/...`; a breaking change would \
                be published as v2 under `/api/v2/...`, with v1 kept for a deprecation period. \
                Routes the daemon serves that are not listed here are internal and may change. \
                Write routes (`serve --allow-writes`) are not part of this contract. Errors are \
                `text/plain`. The daemon answers only for its own host names and grants no \
                cross-origin access; there is no authentication.",
            "license": { "name": "MIT OR Apache-2.0", "identifier": "MIT OR Apache-2.0" },
        },
        "paths": paths,
        "components": {
            "schemas": g.take_definitions(true),
            "responses": errors,
        },
    });
    sorted(doc)
}

/// `value` with every object's keys in sorted order, whatever order the map type keeps.
fn sorted(value: Value) -> Value {
    match value {
        Value::Object(map) => {
            let mut entries: Vec<(String, Value)> = map.into_iter().collect();
            entries.sort_by(|a, b| a.0.cmp(&b.0));
            Value::Object(entries.into_iter().map(|(k, v)| (k, sorted(v))).collect())
        }
        Value::Array(items) => Value::Array(items.into_iter().map(sorted).collect()),
        other => other,
    }
}

/// The document as committed and served: pretty JSON with a final newline.
pub fn document_text() -> String {
    let mut text = serde_json::to_string_pretty(&document()).expect("a JSON value serializes");
    text.push('\n');
    text
}

/// Where the route table goes in `docs/guide/reference/http-api.md`: between these two lines.
pub const TABLE_START: &str = "<!-- generated from openapi.json: start -->";
pub const TABLE_END: &str = "<!-- generated from openapi.json: end -->";

/// The public routes as a Markdown table, generated from [`document`]: route, parameters, what
/// a success answers with, and what the route is for.
pub fn route_table() -> String {
    let doc = document();
    let mut out =
        String::from("| Route | Parameters | Answers | What it is |\n|---|---|---|---|\n");
    for route in public_routes() {
        let op = &doc["paths"][route.path]["get"];
        let params: Vec<String> = route
            .params
            .iter()
            .filter(|p| p.location == In::Query)
            .map(|p| {
                let values = match p.kind {
                    Kind::OneOf(v) => format!("={}", v.join("\\|")),
                    _ => String::new(),
                };
                let required = if p.required { "" } else { " (optional)" };
                format!("`{}{values}`{required}", p.name)
            })
            .collect();
        let content = op["responses"]["200"]["content"]
            .as_object()
            .cloned()
            .unwrap_or_default();
        let answers: Vec<String> = content
            .iter()
            .map(|(mime, c)| match mime.as_str() {
                "application/json" => format!("JSON `{}`", schema_label(&c["schema"])),
                "*/*" => "the file's bytes".to_string(),
                other => format!("`{}`", other.split(';').next().unwrap_or(other)),
            })
            .collect();
        out.push_str(&format!(
            "| `GET {}` | {} | {} | {} |\n",
            route.path,
            if params.is_empty() {
                "—".to_string()
            } else {
                params.join(", ")
            },
            answers.join(", or "),
            route.summary.replace('|', "\\|"),
        ));
    }
    out
}

/// A short name for a response schema: `ReviewEntry[]`, `Project`, `object`.
fn schema_label(schema: &Value) -> String {
    if let Some(r) = schema["$ref"].as_str() {
        return r.trim_start_matches("#/components/schemas/").to_string();
    }
    if schema["type"] == "array" {
        return format!("{}[]", schema_label(&schema["items"]));
    }
    schema["type"].as_str().unwrap_or("any").to_string()
}

/// `page` with the text between [`TABLE_START`] and [`TABLE_END`] replaced by [`route_table`];
/// `None` when the page lacks either marker.
pub fn with_route_table(page: &str) -> Option<String> {
    let start = page.find(TABLE_START)? + TABLE_START.len();
    let end = page[start..].find(TABLE_END)? + start;
    Some(format!(
        "{}\n\n{}\n{}",
        &page[..start],
        route_table(),
        &page[end..]
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// DEF-081 R-12: the monitor's four reads are public, each with a response schema; `/config`
    /// answers the whole `ProjectConfig`, so its shape is under the stability promise.
    #[test]
    fn the_monitor_read_routes_are_public_and_described() {
        let doc: Value = serde_json::from_str(&document_text()).unwrap();
        let want = [
            ("/api/projects/{project}/index", "CompactIndex"),
            ("/api/projects/{project}/config", "ProjectConfig"),
            ("/api/projects/{project}/features/{code}", "FeatureItem"),
            ("/api/projects/{project}/features", "FeatureItem[]"),
        ];
        let routes = public_routes();
        for (path, schema) in want {
            assert!(
                routes.iter().any(|r| r.path == path),
                "{path} is not a public route"
            );
            let ok = &doc["paths"][path]["get"]["responses"]["200"]["content"]["application/json"]
                ["schema"];
            assert!(ok.is_object(), "{path} has no JSON response schema");
            assert_eq!(schema_label(ok), schema, "{path}'s response schema");
        }
    }

    /// The committed copy is compared byte for byte, so two builds must produce the same bytes.
    #[test]
    fn document_is_deterministic() {
        let first = document_text();
        assert_eq!(first, document_text());
        // Sorted at every level, whatever order the generator inserted things in.
        fn check(v: &Value, at: &str) {
            match v {
                Value::Object(m) => {
                    let keys: Vec<&String> = m.keys().collect();
                    let mut want = keys.clone();
                    want.sort();
                    assert_eq!(keys, want, "keys out of order at {at}");
                    for (k, v) in m {
                        check(v, &format!("{at}/{k}"));
                    }
                }
                Value::Array(items) => items.iter().for_each(|v| check(v, at)),
                _ => {}
            }
        }
        let doc: Value = serde_json::from_str(&first).unwrap();
        check(&doc, "");
        // Every public route is there, and every schema a route names is defined.
        let paths = doc["paths"].as_object().unwrap();
        assert_eq!(paths.len(), public_routes().len());
        let defined = doc["components"]["schemas"].as_object().unwrap();
        for r in first.match_indices("#/components/schemas/") {
            let name: String = first[r.0 + r.1.len()..]
                .chars()
                .take_while(|c| *c != '"')
                .collect();
            assert!(
                defined.contains_key(&name),
                "{name} is referenced, not defined"
            );
        }
    }
}
