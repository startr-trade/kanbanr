// Every URL the shared cache keys a read by, spelled once (DEF-081), and the slice tags each read
// depends on, so a live change re-reads only what it touched.
import { apiUrl } from "../runtimeConfig.ts";
import type { ItemFilter, PlanScope, Scope } from "../types";

const enc = encodeURIComponent;
const project = (p: string) => `/projects/${enc(p)}`;

/** `?a=1&b=2` from the parameters that are set, in a fixed order; "" when none is. */
function query(params: [string, string | number | boolean | undefined][]): string {
  const kept = params.filter(([, v]) => v !== undefined && v !== "" && v !== false);
  if (kept.length === 0) return "";
  return "?" + kept.map(([k, v]) => `${enc(k)}=${enc(String(v))}`).join("&");
}

export const urls = {
  /** The compact index: items as cards, milestones, sprints, releases, ADRs, docs and goals. */
  index: (p: string) => apiUrl(`${project(p)}/index`),
  /** The project's configuration. */
  config: (p: string) => apiUrl(`${project(p)}/config`),
  /** One item, with its specification. */
  feature: (p: string, code: string) => apiUrl(`${project(p)}/features/${enc(code)}`),
  /** Items, without specifications, filtered by status and milestone when given. */
  features: (p: string, q: { status?: string; milestone?: string }) =>
    apiUrl(`${project(p)}/features${query([["milestone", q.milestone], ["status", q.status]])}`),
  readiness: (p: string) => apiUrl(`${project(p)}/readiness`),
  activity: (p: string, q: { ref?: string; ongoing?: boolean; limit?: number }) =>
    apiUrl(`${project(p)}/activity${query([["limit", q.limit], ["ongoing", q.ongoing], ["ref", q.ref]])}`),
  charter: (p: string) => apiUrl(`${project(p)}/charter`),
  /** The Charter page's derived read: goal progress, the way travelled, lessons by theme (FTR-076). */
  charterProgress: (p: string) => apiUrl(`${project(p)}/charter/progress`),
  sprints: (p: string) => apiUrl(`${project(p)}/sprints`),
  sprint: (p: string, s: string) => apiUrl(`${project(p)}/sprints/${enc(s)}`),
  gitModel: (p: string) => apiUrl(`${project(p)}/git/model`),
  docTree: (p: string) => apiUrl(`${project(p)}/docs`),
  /** One doc's markdown: text, not JSON. */
  doc: (p: string, path: string) => apiUrl(`${project(p)}/docs/content?path=${enc(path)}`),
  /** The positions the picker offers: main, the working tree, sprints, releases (FTR-004). */
  positions: (p: string) => apiUrl(`${project(p)}/positions`),
  /** Repository docs under `docs/` at a pick; no pick means main (FTR-004). */
  repoDocs: (p: string, at: string) => apiUrl(`${project(p)}/repo-docs${query([["at", at]])}`),
  /** One repository doc at a pick: its text and what was read (FTR-004). */
  repoDoc: (p: string, path: string, at: string) =>
    apiUrl(`${project(p)}/repo-docs/content${query([["path", path], ["at", at]])}`),
  /** A repository doc's bytes at a pick, for its images (FTR-004). */
  repoDocRaw: (p: string, path: string, at: string) =>
    apiUrl(`${project(p)}/repo-docs/raw${query([["path", path], ["at", at]])}`),
  /** The lessons in force, or those that bear on one item when `for` is given. */
  lessons: (p: string, q: { for?: string } = {}) => apiUrl(`${project(p)}/lessons${query([["for", q.for]])}`),
  /** The items on the longest dependency chain (FTR-078). */
  criticalPath: (p: string) => apiUrl(`${project(p)}/critical-path`),
  /** The project's agent scopes with their state (FEAT-214). */
  scopes: (p: string) => apiUrl(`${project(p)}/scopes`),
  /** Agent branches ahead of their items' tasks (FEAT-214); reads the code repository. */
  scopeDrift: (p: string) => apiUrl(`${project(p)}/scopes/drift`),
  /** The releases, newest first; only one Releases tab's when `scope` is given (FTR-041). */
  releases: (p: string, scope?: Scope) => apiUrl(`${project(p)}/releases${query([["scope", scope]])}`),
  /** The Releases page's counts per tab and the tab it opens on (FTR-041). */
  releasesSummary: (p: string) => apiUrl(`${project(p)}/releases/summary`),
  /** One release's item table, read when its accordion opens (FTR-041). */
  releaseItems: (p: string, v: string) => apiUrl(`${project(p)}/releases/${enc(v)}/items`),
  /** One release's flow measures, read when its accordion opens (FTR-127). */
  releaseMeasures: (p: string, v: string) => apiUrl(`${project(p)}/releases/${enc(v)}/measures`),
  /** What promoting a release to its next stage would do, nothing changed (FEAT-212). */
  releasePlan: (p: string, v: string) => apiUrl(`${project(p)}/releases/${enc(v)}/plan`),
  /** The workflow as a mermaid state diagram: text, not JSON. */
  workflowDiagram: (p: string) => apiUrl(`${project(p)}/workflow?format=mermaid`),
  process: (p: string) => apiUrl(`${project(p)}/process`),
  gates: (p: string) => apiUrl(`${project(p)}/gates`),
  /** The git model a cadence gives, with no repository read (FEAT-194). */
  gitModelPreview: (p: string, sprints: boolean, releases: boolean) =>
    apiUrl(`${project(p)}/git/model?sprints=${sprints ? "on" : "off"}&releases=${releases ? "on" : "off"}`),
  gitDoctor: (p: string) => apiUrl(`${project(p)}/git/doctor`),
  guards: (p: string) => apiUrl(`${project(p)}/guards`),
  /** Items whose definition is not currently agreed (FEAT-067). */
  pendingReviews: (p: string) => apiUrl(`${project(p)}/review`),
  /** What this daemon can do; a root read, so no board change re-reads it. */
  meta: () => apiUrl(`/meta`),
  /** The Review page's decision groups, counted (FTR-038). */
  reviewSummary: (p: string) => apiUrl(`${project(p)}/review/summary`),
  /** The Review page's decision groups from the process alone, before any is counted (DEF-106). */
  reviewOutline: (p: string) => apiUrl(`${project(p)}/review/outline`),
  /** The records Claude prepared for the person: the open ones, or every one (FTR-034). */
  prepared: (p: string, state: "open" | "all" = "open") => apiUrl(`${project(p)}/prepared?state=${state}`),
  /** Where this project's decisions are taken: mode, delegations, what waits (FTR-028). */
  decisions: (p: string) => apiUrl(`${project(p)}/decisions`),
  /** The manual tests waiting for a person (DEF-040). */
  manualTests: (p: string) => apiUrl(`${project(p)}/manual-tests`),
  /** An item's Mermaid blocks with the lint's findings (FEAT-200). */
  itemDiagrams: (p: string, c: string) => apiUrl(`${project(p)}/features/${enc(c)}/diagrams`),
  /** One review group's rows (FTR-038). */
  reviewGroup: (p: string, key: string) => apiUrl(`${project(p)}/review/groups/${enc(key)}`),
  /** One row's full evidence (FTR-038); a manual row's key `<CODE>/<R-n>/<test>` is one segment. */
  reviewRow: (p: string, key: string, row: string) =>
    apiUrl(`${project(p)}/review/groups/${enc(key)}/rows/${enc(row)}`),
  /** The latest background drift result, with the flags unless `flags` is false (FTR-045). */
  driftLatest: (p: string, flags = true) =>
    apiUrl(`${project(p)}/drift/latest${flags ? "" : "?flags=false"}`),
  /** What needs the person: review groups, releases at a stage, health and records (FTR-048). */
  attention: (p: string) => apiUrl(`${project(p)}/attention`),
  /** The project's Overview (FTR-048). */
  overview: (p: string) => apiUrl(`${project(p)}/overview`),
  /** Items as rows, filtered by every filter that is set (FTR-048). */
  items: (p: string, f: ItemFilter) =>
    apiUrl(
      `${project(p)}/items${query([
        ["kind", f.kind],
        ["status", f.status],
        ["milestone", f.milestone],
        ["goal", f.goal],
        ["sprint", f.sprint],
        ["release", f.release],
        ["evidence", f.evidence],
      ])}`,
    ),
  /** The person's planning decisions, oldest first, in one state when given (FTR-049). */
  planning: (p: string, state?: "pending" | "carried" | "declined") =>
    apiUrl(`${project(p)}/planning${query([["state", state]])}`),
  /** One planning decision checked against frozen scope, dependencies, capacity and dates (FTR-049). */
  planningCheck: (p: string, id: string) => apiUrl(`${project(p)}/planning/${enc(id)}/check`),
  /** The Plan page's counts per tab and the tab it opens on (FTR-043). */
  planSummary: (p: string) => apiUrl(`${project(p)}/plan/summary`),
  /** One Plan tab's timeline and rows (FTR-043). */
  plan: (p: string, scope: PlanScope) => apiUrl(`${project(p)}/plan?scope=${enc(scope)}`),
  /** One Plan row's items, read when the row is opened (FTR-043); the key `sprint:SP-004` is one segment. */
  planRow: (p: string, key: string) => apiUrl(`${project(p)}/plan/rows/${enc(key)}`),
  /** The system baseline: its state and the open prepared acceptance (FTR-006). */
  systemBaseline: (p: string) => apiUrl(`${project(p)}/catalog/baseline`),
  /** The last kept duration of each test, of one item when `code` is given (FTR-058). */
  timings: (p: string, code?: string) => apiUrl(`${project(p)}/timings${query([["code", code]])}`),
  /** The flow plan in agent-hours: the running sprint's, else the open work's, unless `scope` names one (FTR-061). */
  planFlow: (p: string, scope?: string) => apiUrl(`${project(p)}/plan/flow${query([["scope", scope]])}`),
  /** The portfolio's timeline, one row per project (FTR-043); a root read. */
  portfolioPlan: (board?: string | null) =>
    apiUrl(`/portfolio/plan${board ? `?board=${encodeURIComponent(board)}` : ""}`),
};

/** What `/attention` reads (FTR-048): items, releases, prepared records, manual tests, decisions, gates, docs, ADRs and config. */
const ATTENTION = ["items", "releases", "prepared", "manual", "decisions", "gates", "docs", "adrs", "config"] as const;

/** The slice tags each read depends on (A1 shared API §2). */
export const TAGS = {
  index: ["items", "config", "milestones", "sprints", "releases", "adrs", "docs", "charter"],
  config: ["config"],
  feature: (c: string) => [`item:${c}`, `spec:${c}`],
  features: ["items"],
  readiness: ["items", "config", "gates", "prepared", "decisions"],
  activity: ["activity"],
  charter: ["charter"],
  /** The Charter page's progress read (FTR-076): charter, items, releases, lessons, sprints, milestones. */
  charterProgress: ["charter", "items", "releases", "lessons", "sprints", "milestones"],
  sprints: ["sprints", "items"],
  docTree: ["docs"],
  /** One doc: the watcher names each changed doc by its path under docs/. */
  doc: (path: string) => [`doc:${path}`],
  /** The picker lists sprints and releases; whether each resolves also reads the code repository. */
  positions: ["*"],
  /** Repository docs come from the code repository, which sends no events: re-read on every change. */
  repoDocs: ["*"],
  lessons: ["lessons"],
  /** `lessons?for=`: matched against the item's labels, kind and goals. */
  lessonsFor: (c: string) => ["lessons", `item:${c}`],
  scopes: ["scopes"],
  /** The dependency graph is the items' `depends_on` (FTR-078). */
  criticalPath: ["items"],
  releases: ["releases", "items"],
  workflowDiagram: ["config"],
  /** The config against the packs it follows. */
  process: ["config", "baseline"],
  gates: ["config"],
  gitModelPreview: ["config", "sprints"],
  /**
   * Reads that answer from the code repository, which sends no events: re-read on every change to
   * the board, as before DEF-081.
   */
  scopeDrift: ["*"],
  gitModel: ["*"],
  gitDoctor: ["*"],
  guards: ["*"],
  pendingReviews: ["*"],
  /** The outline is the config's groups alone (DEF-106). */
  reviewOutline: ["config"],
  /** A gate result's standing reads the code repository's branches, which send no events. */
  prepared: ["*"],
  /** Its `waiting` is the review queue, which reads the code repository. */
  decisions: ["*"],
  manualTests: ["items", "manual"],
  itemDiagrams: (c: string) => [`item:${c}`, `spec:${c}`],
  /** A release's plan reads the code repository (its branches, tags and CI) as well as the board. */
  releasePlan: ["*"],
  /** A root read: never invalidated by a project's change. */
  meta: [],
  /** Sent only by the daemon's background worker, after a drift run (FTR-045). */
  driftLatest: ["drift"],
  /** The Needs-you badge and drawer (FTR-048). */
  attention: ATTENTION,
  /** The Overview: what attention reads, plus sprints, milestones, the charter, lessons and activity (FTR-048). */
  overview: [...ATTENTION, "sprints", "milestones", "charter", "lessons", "activity"],
  /** The Items list (FTR-048). */
  items: ["items"],
  /** The planning decisions (FTR-049): `planning/*` in the watcher's table. */
  planning: ["planning"],
  /** A decision's check reads the items, sprints and releases it names. */
  planningCheck: ["planning", "items", "sprints", "releases"],
  /** The Plan page (FTR-043): its counts, tabs and rows read sprints, releases, milestones and items. */
  plan: ["sprints", "releases", "milestones", "items"],
  /** The Flow panel (FTR-061): the items' tasks, the sprints and releases it scopes by, and the task log. */
  planFlow: ["items", "sprints", "releases", "tasklog"],
  /** The kept test durations: the watcher maps `timings/*` to this tag (FTR-058). */
  timings: ["timings"],
  /** The system baseline hashes the catalog's sources, the docs and what the generated rows read: any change re-reads it (FTR-006). */
  systemBaseline: ["*"],
} as const;
