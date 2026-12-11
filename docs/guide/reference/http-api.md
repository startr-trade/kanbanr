# HTTP API

`kanbanr serve` runs the view daemon: a small HTTP server over the board folder that answers the
monitor and any tool built on the board. It **reads only** — writes happen in the CLI — has no
login, and binds localhost by default.

Its read routes come in two kinds:

- **Public** routes are the read API, version 1. They are described by an
  [OpenAPI 3.1 document](#the-openapi-document), which the daemon also serves at
  `GET /api/openapi.json`, and they are covered by the [stability promise](../project/stability.md):
  a route, a field or a value documented there keeps its meaning in every 1.x.
- **Internal** routes are the other reads the daemon answers. They work, the CLI and the monitor
  use some of them, and they may change in any release. Build on them at your own risk.

Write routes, which exist only on a daemon started with `--allow-writes`, are part of neither.

## Public routes (v1)

The project views are all under `/api/projects/{project}`; `{code}` is an item's code, such as
`FEAT-001`. The table is generated from the OpenAPI document, which is generated from the Rust
types the routes answer with, so it cannot fall behind them.

<!-- generated from openapi.json: start -->

| Route | Parameters | Answers | What it is |
|---|---|---|---|
| `GET /healthz` | — | JSON `Health` | Liveness probe |
| `GET /api/meta` | — | JSON `Meta` | What this daemon can do, and who an approval here would be attributed to |
| `GET /api/openapi.json` | — | JSON `object` | This description of the public read API |
| `GET /api/projects` | — | JSON `ProjectSummary[]` | The projects on the board |
| `GET /api/boards` | — | JSON `BoardInfo[]` | The boards this server shows, in order, each with its projects |
| `GET /api/projects/{project}` | — | JSON `Project` | A project: its configuration, milestones and items |
| `GET /api/projects/{project}/index` | — | JSON `CompactIndex` | The project's compact index |
| `GET /api/projects/{project}/config` | — | JSON `ProjectConfig` | The project's configuration |
| `GET /api/projects/{project}/features/{code}` | — | JSON `FeatureItem` | One item, with its specification |
| `GET /api/projects/{project}/features` | `status` (optional), `milestone` (optional) | JSON `FeatureItem[]` | Items, without specifications |
| `GET /api/projects/{project}/charter` | — | JSON `Charter` | The project's charter: purpose, goals, scope and constraints |
| `GET /api/projects/{project}/charter/progress` | — | JSON `CharterProgress` | The charter's progress: each goal's items and proven requirements, the releases travelled, the lessons by theme and cycle, and recent wins |
| `GET /api/projects/{project}/facts` | — | JSON `any` | The project's facts (FTR-005): its languages, runtimes, where it runs, its parts and its data; `{}` when no facts record is set |
| `GET /api/projects/{project}/catalog` | — | JSON `CatalogStatus` | The project's content catalog (FTR-005): each row with whether it applies and why, its source's state and its protections, and the (question, perspective) cells no applying row fills; no rows with no catalog |
| `GET /api/projects/{project}/catalog/baseline` | — | JSON `SystemBaselineReview` | The system baseline (FTR-006): where it stands (not initialised, awaiting acceptance, accepted or changed since), the rows that changed against the latest acceptance, and the prepared acceptance waiting on the person |
| `GET /api/projects/{project}/readiness` | — | JSON `ProjectReadiness` | What each live item is missing, and its next stages, keyed by code |
| `GET /api/projects/{project}/features/{code}/readiness` | — | JSON `ReadinessView` | What one item is missing, and what its next stages ask |
| `GET /api/projects/{project}/features/{code}/diagrams` | — | JSON `ItemDiagrams` | The Mermaid blocks of an item's spec and affects_docs, with the lint's findings |
| `GET /api/projects/{project}/review` | — | JSON `ReviewEntry[]` | What is waiting for a person's agreement, in the order to ask it |
| `GET /api/projects/{project}/review/outline` | — | JSON `GroupOutline[]` | The Review page's decision groups from the process alone, before any is counted |
| `GET /api/projects/{project}/review/summary` | — | JSON `GroupCount[]` | The decision groups waiting for the person, each counted, in the page's order |
| `GET /api/projects/{project}/review/groups/{key}` | — | JSON `GroupSlice` | One decision group's rows, in the default order |
| `GET /api/projects/{project}/review/groups/{key}/rows/{row}` | — | JSON `RowEvidence` | One row's full evidence |
| `GET /api/projects/{project}/releases` | `scope=current\|planned\|past` (optional) | JSON `ReleaseReport[]` | The project's releases, each with what it ships |
| `GET /api/projects/{project}/releases/summary` | — | JSON `ReleasesSummary` | The Releases page's counts per tab (current, planned, past) and the tab it opens on |
| `GET /api/projects/{project}/releases/{version}/items` | — | JSON `ReleaseItemRow[]` | One release's item table: each item's status, tests, approval and sign-offs |
| `GET /api/projects/{project}/releases/{version}/measures` | — | JSON `MeasuresView` | One release's flow measures (FTR-127): the newest derivation of the nine outcomes, this release's targets, the previous measured release's outcomes and the checks that caught nothing in the last five measured releases |
| `GET /api/projects/{project}/sprints` | — | JSON `Sprint[]` | The project's sprints |
| `GET /api/projects/{project}/sprints/{sprint}` | — | JSON `SprintReport` | One sprint's report |
| `GET /api/projects/{project}/adrs` | — | JSON `Adr[]` | The project's architecture decision records |
| `GET /api/projects/{project}/lessons` | `for` (optional), `all` (optional) | JSON `Lesson[]` | The lessons worth showing, most believed first |
| `GET /api/projects/{project}/process` | — | JSON `ProcessStatus` | How the project's workflow stands against the process it was applied from |
| `GET /api/projects/{project}/manual-tests` | — | JSON `ManualWaiting[]` | The manual tests waiting for a person: each one not yet green, with its requirement and the check to make, live work first, then finished work |
| `GET /api/projects/{project}/gates` | — | JSON `object` | The gate each status's moves are judged by, keyed by status: role-addressed gates resolved, the built-in rule included |
| `GET /api/projects/{project}/releases/{version}/cut-preview` | — | JSON `CutPreview[]` | What cutting a release now would ship and carry over, with nothing written |
| `GET /api/projects/{project}/gate-results` | `name` (optional), `commit` (optional) | JSON `GateResult[]` | The gate results recorded for the project, oldest first: which gate, which commit, passed or failed, who and when |
| `GET /api/projects/{project}/timings` | `code` (optional) | JSON `TimingsView` | Each test's last duration from the kept runs since the newest shipped release, or the newest 50 with none (FTR-058): with code, the item's tracked tests only, by requirement and test name; a test not timed in them is not listed |
| `GET /api/projects/{project}/timings/report` | `top` (optional) | JSON `TimingReport` | The slowest tests by last duration, and those whose time grew most since the newest shipped release, derived from the kept runs since it (the newest 50 with none) |
| `GET /api/projects/{project}/decisions` | — | JSON `DecisionsView` | Where the project's decisions are taken (FTR-028): the mode and its history, every delegation with where it stands, the decisions the agent took under one for the person to keep or undo, and what waits for a decision where |
| `GET /api/projects/{project}/baseline` | — | JSON `BaselineView` | The project's engineering baseline (FTR-033): the packs it follows with their drift, every area with its standing answer and entries, every revision with what accepting it does, and the charter's constraints |
| `GET /api/projects/{project}/prepared` | `state` (optional), `item` (optional), `release` (optional) | JSON `PreparedView[]` | The records the agent prepared for the person to confirm (FTR-034), newest first: each with its sources, where it stands, the person's answer and the equivalent verdict command |
| `GET /api/projects/{project}/planning` | `state=pending\|carried\|declined` (optional) | JSON `PlanningView[]` | The person's planning decisions made on the monitor pages (FTR-049), oldest first: each with its derived state (pending until the agent carries it out or declines it) and its outcome |
| `GET /api/projects/{project}/planning/{id}/check` | — | JSON `Assessment` | A planning decision checked, with nothing changed (FTR-049): the reasons to decline it, the warnings for the agent to judge, and the nearest valid move |
| `GET /api/projects/{project}/recode` | — | JSON `RecodePlan` | What a bulk recode would do, with nothing changed (FTR-056): each item whose code's prefix is not its kind's, with the code it would become, and the plan's revision. Applying it is the person's `POST` with that revision |
| `GET /api/projects/{project}/releases/{version}/plan` | `stage` (optional), `reason` (optional) | JSON `ReleasePlan` | What promoting a release would do, with nothing changed: the button, each step and condition, what is missing and, for the cut, what ships. The monitor reads the code repository only when started in the project folder |
| `GET /api/projects/{project}/workflow` | `format=mermaid` | `text/plain` | The workflow as a Mermaid state diagram |
| `GET /api/projects/{project}/gantt` | — | `text/plain` | The schedule as a Mermaid gantt diagram, by milestone |
| `GET /api/projects/{project}/ready/tasks` | `lanes` (optional) | JSON `TaskReadiness` | What can start now, task by task (FTR-060): the tasks in progress, the tasks free to start with their critical-path mark and remaining chain, why each other open task waits, and with lanes up to that many ready tasks that can start together, critical path first |
| `GET /api/projects/{project}/plan/flow` | `scope` (optional), `lanes` (optional), `slots` (optional), `build_share` (optional) | JSON `FlowPlan` | The flow plan (FTR-061): a scope's work in agent-hours over its task graph (total, done and remaining, the critical path and its length, the widest parallelism and its profile), what runs, what is ready and what each blocked task waits on, and a forecast in hours from now per lane count, bounded by build slots; the only dates are those a person set |
| `GET /api/projects/{project}/docs` | — | JSON `DocFolder` | The project's documentation tree |
| `GET /api/projects/{project}/position` | — | JSON `PositionAnswer` | The live position of the code repository the daemon was started in: its commit plus a hash of the uncommitted changes, and the changed paths |
| `GET /api/projects/{project}/views/docs` | `root` (optional), `max-nodes` (optional), `at` (optional) | JSON `ViewAnswer` | The markdown docs under a folder, drawn at the live position or at `at`, with an ID that repeats while the position, the board and the question repeat; an ID only when the answer is exact |
| `GET /api/projects/{project}/positions` | — | JSON `PickView[]` | The positions the picker offers: main, the working tree, each sprint and each release, with whether each resolves in the code repository and why not |
| `GET /api/projects/{project}/positions/resolve` | `at` (optional) | JSON `Picked` | A pick resolved to a position: its commit, where a read takes its bytes from, the banner label and the rule used |
| `GET /api/projects/{project}/repo-docs` | `at` (optional) | JSON `RepoTree` | The markdown files under the code repository's docs/ at a pick, read with nothing checked out |
| `GET /api/projects/{project}/repo-docs/content` | `path`, `at` (optional) | JSON `RepoDoc` | A repository doc at a pick: its text and blob, the position it was read at and from where, or why it is missing there and whether main has it |
| `GET /api/projects/{project}/repo-docs/raw` | `path`, `at` (optional) | the file's bytes | A repository file's bytes at a pick, such as an image |
| `GET /api/projects/{project}/docs/content` | `path` | `text/markdown` | A document's text |
| `GET /api/projects/{project}/docs/raw` | `path` | the file's bytes | A documentation file's bytes, such as an image |
| `GET /api/projects/{project}/drift/latest` | `flags` (optional) | JSON `Latest` | The latest background drift result, with its revisions and age |
| `GET /api/projects/{project}/attention` | — | JSON `Attention` | What needs the person, each kind counted, the person's own decisions totalled |
| `GET /api/projects/{project}/overview` | — | JSON `Overview` | The project Overview: what needs the person, what is happening now, what the board holds, goals, recent decisions and activity |
| `GET /api/projects/{project}/plan/summary` | — | JSON `PlanSummary` | The Plan page's counts per tab (current, planned, past) and the tab it opens on |
| `GET /api/projects/{project}/plan` | `scope=current\|planned\|past` | JSON `PlanSlice` | One Plan tab: its timeline's span and its rows of sprints, releases and milestones |
| `GET /api/projects/{project}/plan/rows/{key}` | — | JSON `RowBody` | One Plan row's items, each placed on the timeline and marked on the critical path |
| `GET /api/projects/{project}/items` | `kind` (optional), `status` (optional), `milestone` (optional), `goal` (optional), `sprint` (optional), `release` (optional), `evidence=red\|planned\|stale\|unproven\|proven\|untested` (optional) | JSON `ItemRow[]` | Items, filtered |
| `GET /api/projects/{project}/activity` | `ref` (optional), `ongoing` (optional), `limit` (optional) | JSON `Activity[]` | Recent changes to the project, newest first |
| `GET /api/projects/{project}/features/{code}/export` | `format=md\|json` (optional) | JSON `FeatureExport`, or `text/markdown` | One item, as Markdown, or as JSON with `?format=json` |
| `GET /api/portfolio` | — | JSON `PortfolioView` | The workspace: its programs and their projects |
| `GET /api/portfolio/rollups` | — | JSON `RollupReport` | Progress rolled up by program and project |
| `GET /api/portfolio/board` | — | JSON `BoardReport` | Every project's items on one board, in normalized lanes |
| `GET /api/portfolio/plan` | — | JSON `PortfolioPlan` | The portfolio's timeline: one row per project with sprints or releases on |
| `GET /api/projects/{project}/events` | — | `text/event-stream` | Server-sent events: `changed` whenever this project changes |
| `GET /api/events` | — | `text/event-stream` | Server-sent events: `changed` whenever anything on the board changes |

<!-- generated from openapi.json: end -->

The monitor reads four of these instead of the whole project (DEF-081):

- `GET /api/projects/{project}/index` is the compact index: every item as a card (code, title,
  status, milestone, kind, sprint, release, priority, owner, labels, dependencies, goals,
  requirement ids, task counts and when it was created), the milestones, sprints and releases, and
  the ids of the ADRs, docs and goals. It carries no specifications, history or todo-lists, so it
  stays small: about 23 KB gzipped on kanbanr's own board of 400 items, where the whole project is
  4 MB.
- `GET /api/projects/{project}/config` is the project's configuration, and nothing else. Its whole
  `ProjectConfig` shape is part of the read API v1 and covered by the
  [stability promise](../project/stability.md).
- `GET /api/projects/{project}/features/{code}` is one item with its specification. It reads only
  that item's own files.
- `GET /api/projects/{project}/features` is every item without its specification, or only those in
  `status` or `milestone` when they are given. Any other query parameter is a `400`.

The Overview reads three more (FTR-048), each cached and warmed like the four above:

- `GET /api/projects/{project}/overview` is everything the Overview page draws in one answer: the
  attention lines, the running sprint, releases in flight and open milestones, the counts the
  board holds, each goal's facts, recent decisions in words and recent activity.
- `GET /api/projects/{project}/attention` is what waits on the person: lines in the sections
  `decisions`, `releases`, `health` and `records`, each with a count, a monitor path in `to` (or
  an `ask` for the agent when no page shows it) and `yours` when it counts toward `total`. The
  Review groups come from `reviewgroups::summary`, so a new group appears with no change here.
- `GET /api/projects/{project}/items` is items as rows with their evidence, filtered by `kind`
  (`none` for untyped), `status`, `milestone`, `goal`, `sprint`, `release` and `evidence` (`red`,
  `planned`, `stale`, `unproven`, `proven` or `untested`). An unknown parameter or evidence value
  is a `400`.

## Several boards

A daemon started with `kanbanr serve --board A --board B` serves several boards read-only
([Several boards on one server](../using/the-monitor.md#several-boards-on-one-server)). A daemon
over one data folder answers as a list of one board, named after its folder, so a client needs no
second code path.

- `GET /api/boards` lists the boards in the order they were given. Each `BoardInfo` has the
  board's `name`, its `projects`, and, when the board is a git repository, its `head` commit and
  `head_at`, the commit's time in RFC 3339 UTC. `writer` is the kanbanr that last wrote the board.
  `history_unreadable` says why the board's history cannot be read, such as "it is not a git
  repository". `shadowed` lists the projects also on an earlier board, which this one does not
  serve. No field names a path on the server or a remote URL. A daemon older than v0.8.0 answers
  `404`; treat that as one board.
- `GET /api/projects` lists every board's projects, board by board in order. Each
  `ProjectSummary` has `board`, the name of the board it is served from. A client must ignore the
  field when it is absent.
- Every route under `/api/projects/{project}` answers from that project's own board, including
  its history, approvals, drift and retrospective. A project id is on one board only: the daemon
  refuses to start over two boards that hold the same project, and a project added later to a
  second board is still served from the first.
- The reads that are not about one project (`/api/portfolio`, `/api/portfolio/rollups`,
  `/api/portfolio/board`, and the internal `/api/doctor`, `/api/processes`, `/api/critical-path`,
  `/api/gantt`, `/api/ready`, `/api/blocked`, `/api/graph` and `/api/query`) take
  `?board=<name>` and answer that board only. With no `board` parameter they answer the first
  board. A name no board has is `404 no board named '<name>'`. Nothing merges across boards. In
  v0.8.0 `board` is not yet a parameter in the OpenAPI document.
- A dependency on a project of another board, `<project>:<code>`, is never resolved. It is treated
  as not done, so the item that names it shows as blocked on its own board, whatever the other
  board says.

## Versioning

Version 1 is the paths in use today, under `/api/...`. Additions — a new route, a new field, a new
value where the document lists the values — come in minor releases and do not change the version:
a client must ignore fields it does not know. A change that would break a client is published as a
new version under `/api/v2/...`, with v1 still served for a deprecation period, as the
[stability policy](../project/stability.md) describes. `info.version` in the document names the
version it describes.

## Errors

A failed request answers with a status and a one-line, plain-text reason
(`text/plain; charset=utf-8`):

| Status | When |
|---|---|
| `400` | The request is malformed: a missing or invalid parameter (including a query parameter the route does not take), an `at` that is not a position, or an unsupported `format`. |
| `404` | No such project, item, sprint or document — or no route answers the path. |
| `409` | The board was written by a newer kanbanr than the daemon. Upgrade the binary and restart `kanbanr serve`. Or, for a position or view read, no checkout here holds the position asked for: the body reads `position <wanted> is not here: this checkout is at <position>` (or `… no checkout on this machine`). The CLI exits 6 for the same case and with `--json` prints `{"error":"position-unavailable","wanted":…,"available":[{repo,commit,dirty}]}`. |
| `500` | The board could not be read. |

A `GET` of a path under `/api` that no route answers is a `404`; releases before the read API was
published answered `400`, "unsupported operation". Any other method on a read route is a `405`.

## Live updates

`GET /api/events` and `GET /api/projects/{project}/events` are
[server-sent event](https://html.spec.whatwg.org/multipage/server-sent-events.html) streams
(`text/event-stream`). Each event is `changed`, and its data is the id of the project whose files
changed, or `*` for a change to the board as a whole (a project added or removed). The
project stream sends only that project's events and `*`. The daemon sends a keep-alive comment
now and then; a client re-reads what it shows when an event arrives.

Beside each burst of `changed` events, both streams also send one `slices` event. It says what
changed, so a client re-reads only that. Its data is JSON:

```json
{"project": "kanbanr", "gen": 42, "tags": ["item:FEAT-012", "items", "spec:FEAT-012"]}
```

`gen` is the project's generation when the event was sent. `tags` names the parts of the board
that changed, taken from the paths of the changed files:

| Changed file, under `projects/{project}/` | Tags |
|---|---|
| `features/<status>/<CODE>.yaml` | `item:<CODE>`, `items` |
| `features/<status>/features-spec/<CODE>.md` | `spec:<CODE>` |
| `index.yaml` | `items` |
| `config.yaml`, `releases.yaml`, `sprints.yaml`, `charter.yaml`, `lessons.yaml`, `decisions.yaml`, `scopes.yaml` | `config`, `releases`, `sprints`, `charter`, `lessons`, `decisions`, `scopes` |
| `system-baseline.yaml` | `catalog` |
| `baseline.yaml`, `packs/…` | `baseline` |
| `milestones/…` | `milestones` |
| `prepared/…`, `manual/…`, `gates/…`, `pins/…`, `activity/…`, `events/…`, `timings/…` | the folder's name |
| `docs/<path>` | `doc:<path>`, `docs`, and `adrs` under `docs/decisions/` |
| anything else | `*`, meaning everything |

The changes to a project within 150 ms of its first one are sent as one event, with the tags
combined. A write the monitor makes itself sends `*`. The per-project stream sends only that
project's `slices`. A client that knows no `slices` event ignores it, as `EventSource` ignores
event names it has no listener for. A client that gets a `changed` with no `slices` after it
should re-read everything: a stream that falls behind drops events.

## Caching and compression

Every `GET` under `/api`, except the event streams and `drift/latest`, is answered once per
revision of the board and kept in the daemon's memory, up to 64 MB. The revision is made of:

- a counter per project, moved by every change to its files;
- the board's HEAD commit;
- the date (UTC), because some reads depend on today, such as which sprint is running;
- for the reads that look at the code repository (readiness, review, drift, the git model, release
  plans and notes, positions, views and the like), that repository's HEAD commit and the current
  30-second interval, so an uncommitted edit there shows within 30 seconds.

A body computed while a change landed is kept under the revision it started from, so it is never
served after that change.

Each `200` carries a weak `ETag` naming that revision and `Cache-Control: no-cache`. A request
whose `If-None-Match` names the current `ETag` is answered `304 Not Modified`, with no body. A
browser therefore asks every time and is sent nothing new while the board has not changed. A
restarted daemon sends new `ETag`s. An error answer carries no `ETag` and is not kept.

A client that sends `Accept-Encoding: gzip` gets JSON, text and the monitor's own files gzipped
(`Content-Encoding: gzip`). The event streams, images and bodies under 32 bytes are sent as they
are. The monitor's built files under `/assets/`, whose names change with their content, are sent
with `Cache-Control: public, max-age=31536000, immutable`.

## Background drift

`GET /api/projects/{project}/drift/latest` never computes drift. The daemon started in a code
repository computes the project's docs drift in the background, a couple of seconds after the
board's files change or within 30 seconds of a new commit in the code repository, one run at a time,
and keeps the latest result in memory. The route answers that result at once:

- `state` is `fresh` when the result is at the board's and the code repository's current commits,
  `stale` when a change came after it, `computing` before the first run has finished, `failed` when
  the run failed and there is no result yet, and `unavailable` when the daemon has no code
  repository (`reason` says so; no run is ever started);
- `as_of` names the board and code commits the result was computed at, when it finished
  (`finished_at`) and how long it took (`took_ms`); `recomputing` is `true` while a newer run goes;
- `count` is the number of flags, and `report` the flags themselves, as `/drift` gives them;
  `?flags=false` leaves `report` out;
- after a failed run the previous result is kept, and `reason` and `failed_at` name the error and
  when it happened.

Nothing is written to the board or anywhere else: a restarted daemon answers `computing` until its
first run finishes. When a run finishes, the `slices` stream names the `drift` tag, so a page
re-reads the route. `kanbanr drift` still computes on demand, and `GET /api/projects/{project}/drift`
is unchanged.

## CORS and access

The daemon sends no cross-origin headers, so a page from another origin cannot read the API or its
SSE streams. It answers only for the loopback names, its bound address and the hosts in
`KANBANR_ALLOWED_HOSTS`, and a write needs the token its own page was given at this start. Anyone who
can reach the daemon with an accepted host can read the board. A write from a page behind a TLS
proxy is accepted only when its origin is named in `KANBANR_ALLOWED_ORIGINS`. See
[Hosting the monitor elsewhere](../using/the-monitor.md#hosting-the-monitor-elsewhere).

## Internal routes

Served, not covered by the contract, and free to change: the doctor (`/api/doctor`,
`/api/projects/{project}/doctor`), query (`/api/query`, `/api/projects/{project}/query`), the
dependency views (`/ready`, `/blocked`, `/graph`, `/critical-path`, `/features/{code}/impact`, and
their portfolio-wide forms), the portfolio Gantt (`/api/gantt`), trace and Zachman coverage, the
retrospective and report, the issue mirror's settings, the CLAUDE.md block, the process library
(`/api/processes`), the project-wide export (`/api/projects/{project}/export`), `/git/model`,
`/git/doctor`, `/git/tidy` (GET lists the merged branches that can go; POST deletes them locally; DEF-051), `/config/method`, the guard rails (`/api/projects/{project}/guards`) and the agent
scopes (`/api/projects/{project}/scopes`, `/scopes/{id}`, `/scopes/{id}/brief` in Markdown, and
`/scopes/drift`, which reads the code repository; FEAT-214), and the optional katalogr link (FTR-016):
`/api/projects/{project}/docs/views?path=` (what a doc's `katalogr-query` blocks show, asked of
katalogr at the current position; it writes nothing) and `/api/projects/{project}/katalogr` (whether
katalogr answers, and the position a block would be asked at). Each answers JSON, except the DOT graph (`?format=dot`) and the Markdown
project export, which are text.

## Writes happen in the CLI (`dispatch`)

All mutations go through `kanbanr-core::dispatch` from the CLI (and the same `(method, path,
body)` shapes the daemon would *read*): create/edit projects, features (never deletable), tasks,
todo-lists, milestones, config, docs — plus `POST /projects/:p/batch` for a bundle in one commit.
Each write appends to the activity log and commits the data repo. The **batch** body is
`{ "operations": [ { "op": "...", ... } ] }` with op types `feature.add`, `feature.edit`,
`feature.move`, `milestone.add`, `todo.add`, `task.add`, `task.edit`, `task.state`, `doc.folder`,
`doc.write`; created items may carry a `ref` alias later ops reference; the first failure names
its index. A batch carrying an original date (a `feature.add` with `history`, or a
`release.record`) is refused: those go only to the onboarding import.

Retrospective onboarding (FTR-131) has three routes, under the write lock like every other write:

- `POST /projects/{p}/onboarding/import`, body `{operations, message, dry_run, floor}`: one part of
  the project's history under its original dates. The bundle is a batch bundle whose `feature.add`
  ops carry `source` and `history: {created_at, moves: [{to, at}]}`, and whose `release.record` ops
  (`version`, `name`, `shipped_at`, `tag`, `tag_commit`, `items`, `source`) record releases shipped
  before the board; `floor` is the earliest date allowed (the CLI sends the code repository's first
  commit). Answers `{results, items, moves, releases, skipped}`; the commit message is the
  bundle's, else `onboarding import: N item(s), M release(s)`. Refused, changing nothing, once the
  import is closed or the project holds work recorded live, or when a date fails its checks (the
  refusal names the op).
- `POST /projects/{p}/onboarding/close`: close the import; answers `onboarding.yaml`.
- `GET /projects/{p}/onboarding`: `{state: never|open|closed, parts, closed_at, closed_by,
  live_work}`, `live_work` naming the first piece of work recorded live, or null. Internal.

`POST /projects/{p}/features/{code}/todos/{todo}/tasks` (and the batch op `task.add`) takes, beside
`text` and `key`, what the task records (FTR-060), each optional: `depends_on` (task refs: `T3`,
`TL-002/T3`, `CODE/TL-001/T3`, `project:CODE/TL-001/T3`), `writes` and `reads` (repository-relative
paths, a folder ending in `/`) and `estimate_h` (agent-hours, more than 0).
`PATCH /projects/{p}/features/{code}/todos/{todo}/tasks/{key}` (and the batch op `task.edit`)
changes them and `text`: a field not named stays, an empty list or a `null` estimate clears it; it
never changes the state, and a Completed task can still be edited. An unknown or cyclic dependency,
a bad path or an estimate of 0 is refused and changes nothing; in a batch the refs are checked once
every op has applied. It answers the task.

`PUT /projects/{p}/features/{code}/todos/{todo}/tasks/{key}` sets a task's state (`state`, and
`hold_advance`). It also takes what the agent reports with the change (FTR-061), each optional and
kept in the task log entry the change writes: `tokens`, `cost_usd`, `model`, and `build`
(`{ "runs", "red", "run_ms", "wait_ms" }`, the task's builds since it last went in progress); a
malformed `build` is refused. The batch op `task.state` takes `tokens`, `cost_usd` and `model` the
same way. A kanbanr older than 0.8.0 ignores these fields.

`PUT /projects/{p}/config/build` sets how agents' builds share the machine (FTR-062): a JSON
object of the `build` settings (`slots`, `jobs_per_slot`, `reserve_cpus`, `reserve_mem_gib`,
`max_load`, `sccache`, `sccache_port`, `cache_gib`, `linker`, `web_cache`, `queue_batch`,
`line_check`). Each key named is set, or cleared by `null` or `""`; keys not named are kept; a bad
value is refused, naming the key. It answers the project's `build` settings, which
`GET /api/projects/{project}/config` also carries. The slots, the build log and the merge queue
are the machine's and the repository's, not the board's, and have no route.

A daemon started with `--allow-writes` takes the same writes over HTTP, under `/api/write/...`,
for the monitor's approval and release actions. Those routes are not part of the read API.

A verdict route (approve, ratify, unapprove, sign-off and its withdrawal, accepting or rejecting a
decision, promote, cut, patch-from-tag) records where it was taken. The daemon stamps `monitor`
itself and ignores an `origin` in the request. When the same approval, ratification or sign-off
repeats the latest one on text that has not changed, nothing is recorded, no activity entry, event
or commit is made, and the answer is the item with an `already_recorded` object: `what`, `by`, `at`,
`origin` and a `sentence` saying who recorded it first, when and from where. A sign-off repeated
with a new note or doc is recorded. A ratification repeated while an override an agent made waits
for one is recorded, not answered as `already_recorded`. A decision, promotion or cut asked for a second time is
refused as before, and the refusal now names who did it first.

The Review page reads its decision groups through three public routes (FTR-038):
`GET /api/projects/{project}/review/summary` counts each group, `…/review/groups/{key}` answers
one group's rows, and `…/review/groups/{key}/rows/{row}` one row's full evidence. A group decision
is one write, `POST /api/write/projects/{project}/review/decide`, with the body
`{group, action, by, target, reason, items: [{key, code, rev, spec_rev, signoff, requirement,
test, prepared}]}` (at most 200 items). It records one verdict per item, each through the route
that item's single button posts and pinned to the `rev` and `spec_rev` the page showed, all in one
commit, and answers `{group, action, results: [{key, made?, error?}]}`. An item that is no longer
in the group refuses the whole request by name; a verdict the board refuses for one item (a
changed definition, a duplicate) is that item's `error`, and the rest still land. A decision that
mixes verdicts, or one from an agent in any mode, is refused. The route exists only on the write
path: `kanbanr` dispatch refuses it with "a group decision is taken through the write path, which
records each verdict as the person".

The person's planning decisions (FTR-049) have four routes. `GET /api/projects/{project}/planning`
and `GET …/planning/{id}/check` are public and listed above. `POST /api/write/projects/{project}/planning`,
body `{action, target, items, by, note?}` with `action` one of `into-sprint`, `into-release` or
`out-of-sprint`, records one decision as `planning/PD-n.yaml`; it is a verdict route, so the daemon
stamps `monitor`, ignores an `origin` in the body, and refuses it to an agent in every mode. It
validates the items and the target and judges nothing: no plan changes. `POST …/planning/{id}/decline`,
body `{by, reason, nearest?}`, records the agent's decline; it is not a verdict, and an empty reason or
a decision that is not pending is refused. The sprint plan, sprint unplan and release plan routes
take an optional `decision: "PD-n"` in their body: the plan and the decision's outcome are one
commit, and a decision that is not pending, or whose action, target and items differ, is refused
with nothing written.

The Releases page reads its releases through three public routes (FTR-041), so it never reads the
whole board: `GET /api/projects/{project}/releases/summary` counts the releases in each tab
(`current`, `planned`, `past`) and names the tab the page opens on (`open`: `current` when a release
is at a stage and not shipped, else `planned`, else `past`). It reads `releases.yaml` alone.
`GET /api/projects/{project}/releases?scope=current|planned|past` answers one tab's releases, newest
first by version; any other `scope` is a `400`, and without `scope` the route answers every release
as before. `GET /api/projects/{project}/releases/{version}/items` answers one release's item table,
read when its row is opened: each item's code, title, kind, status, sprint, tests green out of
named, approval (`approved`, `lapsed`, `added` or `none`), its design-review and docs-folded
sign-offs (`signed`, `lapsed` or empty) and where a carried item went. An unknown version is a
`404`. Because `summary` is a route, no release can be called `summary`: `kanbanr release add
summary` is refused.

## The OpenAPI document

The document is generated, never edited by hand:

```sh
cargo run -p kanbanr-core --features schema --example openapi          # write it
cargo run -p kanbanr-core --features schema --example openapi -- --check  # CI: fail if stale
```

It is committed as `docs/guide/reference/openapi.json`, and the daemon serves those same bytes. A
contract test starts a daemon on a fixture board and checks every public route against it: the
status, the media type, and that each JSON body validates against its schema.

<details>
<summary>openapi.json (v1)</summary>

```json
{{#include openapi.json}}
```

</details>
