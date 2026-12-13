# Changelog

All notable changes to kanbanr are documented here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and the project aims to follow
[Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.9.2] - 2026-12-13

v0.9.0 and v0.9.1 were tagged but not published; this is the first published release of the 0.9 line and includes everything listed under 0.9.0 and 0.9.1.

### Fixed

- The release run can check the files it downloaded: the promotion script takes its options in any place among its arguments, as the release workflow calls it, and a test parses the workflow's own command lines (DEF-147).

## [0.9.1] - 2026-12-13

v0.9.0 was tagged but not published. v0.9.1 was tagged and not published either: its release run failed at its file check (fixed in 0.9.2). It includes everything listed under 0.9.0.

### Fixed

- The release legs no longer fail on macOS and Windows runners on time budgets measured on Linux: the three position budgets are asserted on Linux only, and every system still prints its measurement (DEF-144).
- The Intel macOS release leg no longer runs out of time: the macOS steps install cmake only where the runner has none, so its cmake is not upgraded from source (DEF-145).
- The release extras job can load the image it built on the hosted runner: the archive's image is loaded with skopeo, since the runner's docker does not read an OCI archive (DEF-146).
- A release moved to main without a pull request is verified before its tag: the contributing guide says to start CI on main with the release legs, and the release workflow still refuses a tag whose tree no run verified (DEF-143).

## [0.9.0] - 2026-12-13

### Added

- Retrospective onboarding: `kanbanr onboard import` brings a project's history onto a new board under its original dates, in previewed parts, then `kanbanr onboard close` ends it. Imported items, status moves and releases recorded from history keep their original dates beside the day of the import (`recorded_at`), are shown as imported in `feature show`, `activity`, `release list` and the monitor, and are left out of cycle times, rework and other measured figures. Dates are checked (full timestamps, not in the future, not before the code repository's first commit, in order), the import is one commit with its true time, and it is refused once work is recorded live; no other command takes an original date (FTR-131).

### Changed

- `make ci` compiles once: a build stage in the pinned builder image (`docker/builder.Dockerfile`) builds the release CLI and the test executables in one invocation, every later test step runs that build, and a later compile of a workspace package fails the gate by step and package. The tests run locally in the release profile only; the dev-profile tests stay in the hosted run. The image compiles nothing: `docker/Dockerfile` copies in the binary built and tested before it, and every image build checks that the binary inside has the tested binary's sha256. `kanbanr-core`'s `schema` feature is gone (the JSON Schema derives are always on) and the third-party features the tests turn on are aligned, so the shipped and tested builds are the same; the Linux x64 release binary grows by 473,008 bytes (about 1%), from 49,094,864 to 49,567,872, the two measured in different build environments (MNT-027).
- The pinned Rust toolchain is 1.99.0 in `rust-toolchain.toml`, every workflow and the container builder image; the declared minimum stays 1.89 (MNT-026).

### Fixed

- A build whose only untracked paths are cargo target folders is no longer stamped `-dirty`: the build stamp recognises build output by its `CACHEDIR.TAG`, wherever the folder sits (DEF-138).

### Security

- Dependencies raised past advisories published since v0.8.0: `serde_json` 1.0.157 (RUSTSEC-2026-0649, RUSTSEC-2026-0659), `dompurify` 3.5.1, and `react-router` and `react-router-dom` 7.18.7 in the monitor; `cargo deny`, `cargo audit` and `npm audit --omit=dev` report no finding (MNT-025).

## [0.8.0] - 2026-11-27

### Added

- A project can take its decisions in the conversation: Claude asks with the board's tagged question, the person's answer makes a one-time pass through a Claude Code hook, and the verdict is recorded only with that pass, keeping the question and answer on the record (FTR-035).
- **An optional link to katalogr (FTR-016).** A doc can hold a `katalogr-query` block; the monitor draws it from `katalogr api` at the current position and shows the source when katalogr is not running or too old; the cut saves `katalogr view snapshot` into `docs/releases/<V>/views` when katalogr is installed and names the repos it mentions; `kanbanr katalogr status`. Nothing needs katalogr, and the link stays outside the 1.0 promise until used (ADR-0014).
- Renaming an item's code keeps the old code as an alias: trailers, links, dependencies and records made under it still reach the item, and a code is never given to another item. `kanbanr feature recode` plans bringing old items to their kinds' prefixes, for the person to confirm as one change on the Review page; Claude prepares it (`kanbanr prepare recode`) and never applies it. The alias is an additive key in board schema 5, so put every machine that writes a board on 0.8.0 before a bulk recode (FTR-056).
- The Charter page is compact and visual: goals, non-goals, stakeholders and constraints as tables, each goal's items and proven requirements, the releases travelled with the goals each moved, lessons by theme with where each was learned and cited, and recent wins; every number links to its list (FTR-076).
- Docs are read at the position you pick: main, the working tree, an item, a sprint, a release or a commit, from git with nothing checked out; every doc page says what it read; `doctor` checks repository doc links at the item's position; an item's merge commit, a sprint's closing commit and the docs a sign-off read are recorded (FTR-004).
- Planning decisions from the monitor: the person plans items into a sprint or release from the Plan and Releases pages; the decision is recorded as theirs and shown pending until Claude carries it out with `--decision` or declines it with a reason and the nearest valid move (FTR-049).
- Each project opens on an Overview: what needs you, what is happening now, how much the board holds, the goals, recent decisions and activity, every number leading to its list; a Needs-you badge and drawer on every page; and an Items list filtered by kind, status, goal or evidence. The Board moves to `/p/<project>/board` (FTR-048).
- `kanbanr plan` and the Plan page's Flow panel: remaining work and the critical path in
  agent-hours, what runs, what is ready and what each blocked task waits on, and a forecast for 1,
  4 and 8 lanes bounded by build slots; every task state change is kept in a task log, with the
  tokens, cost and build time an agent reports; sprints can state their capacity as lanes and
  build slots (FTR-061).
- `kanbanr build`: build slots with a priority queue that serves critical-path tasks first, a
  per-project sccache server whose base directories make the vendored C build shareable across
  worktrees, an opt-in mold linker, a content-keyed cache of the built monitor, checks chosen by
  what a change touches, a merge queue that integrates one checked batch at a time, and a bench that
  keeps before-and-after timings (FTR-062).
- Tasks record the tasks they wait on, the files they write and read, and an estimate in
  agent-hours; `kanbanr ready --tasks --lanes N` lists what can start now and proposes
  conflict-free tasks, critical path first; a build scope can cover one task on its own branch;
  scope drift names a task whose commits touched files it did not declare (FTR-060).
- **A content catalog and the project's facts (FTR-005).** `kanbanr facts set` records what the
  project is; `kanbanr catalog init` lists what it must document, by question and perspective, each
  row with its source and drift protection, and a row that does not apply says why. The Catalog
  page shows the list, gaps first.
- A practice profile asks the stack and engineering questions once, at setup or at the first
  design that needs each; the answers form the project's engineering baseline, accepted by the
  person on the Baseline page, named by every design that touches an entry, and kept in step with
  its packs (FTR-033).
- **A system baseline before the first build, and design at three levels (FTR-006).**
  `kanbanr catalog baseline init` pins the catalog's system rows; the person accepts them on the
  Review page and the build stage waits until then (new projects by default, existing ones by
  opting in). A design starts from its kind's skeleton (`kanbanr feature design --template --kind
  defect`), the `design_sections` check asks for that kind's subsections, and a design names the
  views it changes, which the design review lists against the baseline.
- `kanbanr prepare signoff`, `promotion`, `gate` and `ratify` take `--batch`, so the person
  confirms several prepared decisions in one action (FTR-055).
- The monitor computes docs drift in the background after each board or code change and serves the
  latest result at once, with the revisions and the time it was computed at (FTR-045).
- `kanbanr walkthrough prepare --batch <name> <run>…` prepares one batch from several runs of one
  build, and `walkthrough run --no-batch` leaves it to that (DEF-089, for FTR-054).
- The monitor has one set of shared components (tabs with counts, accordion rows, a sortable table
  with CSV, stat tiles, progress bars, severity pills, a matrix, a timeline and a stage stepper) on
  one set of design tokens, shown together at /ui (FTR-046).
- A walkthrough step can press several buttons in turn on one page, such as a button that asks
  first and then its confirmation or Cancel (FTR-063).
- kanbanr keeps its rules beside other tools' hooks: a command run through a wrapper such as `rtk`
  is judged and captured as the bare command; `doctor`, `git status` and the session start name a
  kanbanr hook another tool replaced or a hook manager redirected, with the fix that keeps both;
  uninstalling removes only kanbanr's own entries (FTR-059).
- `affects_no_docs` in a definition records why an item changes no doc; the 'declares no docs'
  warning now shows in `kanbanr check` before the move and at the move, and names it (DEF-075).
- The Review page groups waiting decisions by the decision they need, as tabs with counts; the
  person selects within one group and records that decision for all of them with one confirmation,
  one verdict per item in one commit (FTR-038).
- `kanbanr serve --board <path>`, repeatable: one read-only server shows several boards' projects
  together, each read from its own board, with the boards listed at `/api/boards` and on the home
  page (FTR-040).
- A read-only site for Kubernetes, as an OpenTofu/Terraform module that serves a list of boards
  and keeps each current from its git remote, and a compose file for the same locally (FTR-030).
- `scripts/privacy_scan.py` lists names, accounts, home paths and other private text in a board, at
  HEAD and in its history, before the board is published (MNT-012).
- **Test durations are kept and shown (FTR-058).** Capture reads cargo-nextest's lines and keeps the
  duration Vitest, Playwright and nextest print, in one `timings/` file per run beside the results;
  `kanbanr capture --junit <report>` reads a nextest JUnit report, and `make ci` captures its own; `feature show`, `kanbanr check`
  and the item page show a test's last duration, and `kanbanr report --tests` lists the slowest
  tests and those that slowed most since the last release.

### Changed

- Specs, docs and notes use the page's full width; the 80-character measure is gone (FTR-046).
- One Plan page replaces the Gantt and Schedule pages: Current, Planned and Past tabs of sprints, releases and milestones on a timeline with today in focus; a row opens to its items placed by their sprint or their own moves, never at a made-up date; the portfolio shows one row per project (FTR-043).
- History questions (has a doc changed since its sign-off, what did an approval or a grant cover, past notes settings, the texts to settle) are answered from one walk of the board's history per revision, kept by the monitor and grown by each new commit, so `kanbanr check`, `kanbanr doctor` and the monitor's reads no longer slow down with every question asked (MNT-014).
- The Board no longer pages its lanes: each lane is grouped by what its items need next (waiting on you, ready, an agent on it, blocked or stalled, building, needs definition, waiting on another item), with a bar of its groups, its flow over the last 7 days and at most one insight; cards draw their tasks and the next stage's checks in words, and at most one curious fact. Open groups and the order are kept in the URL (FTR-078).
- The product guide moved from `docs/src` to `docs/guide`, and `docs/system` holds the system
  representation; published pages keep their URLs (MNT-002).
- ISO 25010 tags, Zachman columns and layers have one spelling: `feature define` and `adr new`
  store the canonical one and refuse an unknown one, ADRs are read in canonical form, and the
  doctor counts a quality once whatever its case (MNT-009).
- The Rust tests run through cargo-nextest when it is installed, locally and in CI, falling back
  to cargo test; doctests run apart; each run writes a JUnit report with every test's time, which
  CI uploads and `make ci` keeps with the step's log; a test running past 60 s is named in the
  output (MNT-010).
- The pipeline follows the shared Rust CI practices: dependency-only proofs run in their own tier
  on dependency changes, nightly and before a release; compiling jobs set the CI build
  environment, a timeout and a main-only cache; `make ci` takes the machine's build lock and a
  memory cap; one toolchain is named once (MNT-007).
- The monitor's tabs are grouped into areas (Overview, Work, Plan, Evidence, Architecture, Records),
  and on a narrow screen they collapse into one menu, so every page can be reached on a phone
  (FTR-047).
- **A manual test is a judgement test (FTR-039).** An item has at most one, named `manual: …` and
  saying what a person judges; `feature define` refuses a second one or one a run could check,
  naming the kind to use. A judgement test never holds an item back from Completed: it is asked at
  the release's cut. An approval of a change to tests only is marked so on the Review page and
  recorded with that scope.
- Manual checks on the Review page are grouped under their item, the release being shipped first
  under `Holding v<V>`, with the checks that hold its next promotion marked; one item's prepared
  results are confirmed together (FTR-057).
- `kanbanr tests` reconciles the board's evidence with the code: results whose test is gone (with
  the revision they were last green at and a likely rename), greens at a revision that never held
  the test, tests never run, open manual checks per item and per release, and finished items with
  no definition; `kanbanr doctor` and the monitor's Workflow page carry the counts (MNT-001).
- Review: nothing is preselected; a prepared batch has its own **Select these N** button; Select all shows part-selection and the count (FTR-038).
- The Releases page has Current, Planned and Released tabs, newest first; each release is an
  accordion whose header carries its chips, stage stepper and next step, and whose body is a
  full-width, sortable table of its items, loaded only when opened (FTR-041).
- Product text says "agent" where it said Claude: the monitor's strings, the CLI's messages and help, the read API's descriptions, the README, the guide and the skill's description. Claude Code is named only as the adapter it is (its skill, hooks, settings and CLAUDE.md block), and the adapter's commands say so first in their help. Records already on boards keep reading as written, and a scan in the docs checks that no bare "Claude" returns to product text (MNT-019).

### Fixed

- `kanbanr review --ui` serves the monitor built into the binary, not a `web/dist` found in the current folder; only `$KANBANR_UI_DIR` names another (DEF-120).
- In conversation mode the person's own answer in the question dialog makes the pass again. Claude Code now fills the payload's `tool_input.answers` with the person's choice, so the answer hook can no longer tell it from one the agent set: a second hook, `kanbanr decisions asked`, now sees each tagged question before it is shown, refuses one the agent answered itself and marks the rest, and `kanbanr decisions heard` makes a pass only for a marked question. When it makes no pass for a tagged question it says why, in one line. Run `kanbanr hooks install` once, then start a new session; `kanbanr doctor` warns a project in conversation mode without the new hook, and the session summary offers the refresh when kanbanr registers a hook the settings lack (DEF-126).
- No page scrolls sideways at 390 px: the top bar keeps one row, wide tables scroll inside their own frame, codes and status stay on one line and a title clamps at two lines with the full title on hover (FTR-047).
- The Overview names each milestone with its code and progress, and item codes no longer wrap (FTR-048).
- Review rows keep fixed columns and nothing is clipped (FTR-038).
- The Plan page's Flow panel draws its markdown and folds its long ID lists (FTR-061).
- A release's reason is shown once, and its filter has one style (FTR-041).
- The Board's Completed lane counts items finished on a config with no terminal states (FTR-078).
- The hosted-site module takes an optional image_pull_secret, the name of an existing Secret, so a site can pull its images from a private registry (FTR-030).
- The Review page's Manual checks group says what it is for and no longer mixes the release being cut with checks nobody will judge: a line on top ("A manual check is one only you can judge. An item ships when its check is recorded passed."), the release being shipped open first, then collapsed sections "Shipped without a judgement", "Later releases" and "Not planned". A check left on a release that has already shipped can be retired, several at once with one reason: a retirement is your own verdict on the Review page, is kept with its reason, never counts as passed, and takes the check out of the group. Claude can only prepare one (`kanbanr prepare test … --retired --note …`) for you to confirm (DEF-113).
- The Review page's Approve group draws a "tests only" pill on a row whose approval lapsed or grew through an edit to its tests alone, and offers "Select tests only (N)" to tick those rows together (DEF-111).
- A Review row names its state once: when its "approval lapsed", "added since approval" or "spec changed since sign-off" text is also one of its pills, the row draws the pill and leaves the text out; the served row and the What column are unchanged (DEF-112).
- A payload that approves one question and declines another no longer drops the declined one: the conversation hook makes the pass for the approved question and says, as it does for a declined question asked alone, that the person did not choose it and nothing is recorded or pending (DEF-110).
- The daemon's background warm-up covers every project the served boards hold, not the folder marker's project: a daemon started in a folder whose project the board lacks no longer warns `project not found`, and a daemon serving several boards warms them all (DEF-109).
- The session-start hook no longer stops on macOS's stock bash 3.2 when no project argument is passed: its empty project-argument array is expanded in a form bash 3.2 accepts under `set -u`, and a test lints the hook scripts for that and runs the hook on macOS too (DEF-101).
- `kanbanr signoff` and `kanbanr approve` name the record they wrote: a person's sign-off on an item whose latest earlier sign-off was delegated prints the person, not "under DLG-001" (DEF-107).
- A board write whose commit could not be made (another program held git's index) was reported as
  done and left its files uncommitted, so later agent writes were refused; a write now waits for
  git, and if it still cannot commit it changes nothing and says so. A write that dies part-way is
  put back by the next one. kanbanr's reads no longer lock git's index. A text checked for a
  docs-folded sign-off stays checked when its item records a task or a test, and lapses only when
  the text changes (DEF-102).
- The Review page draws its decision groups at once and fills their counts as they arrive, says how long a slow read has been working, and no longer starts a read that is already running. Its reads compute the review queue once per board revision and walk the board's history once, so the summary that took about a minute answers in a few seconds and is kept until the board or the code repository changes (DEF-106).
- `kanbanr check` and the docs-folded sign-off no longer report an item's repository docs as
  unchanged once its branch is merged into the sprint: a doc counts as written when any commit for
  the item (its `Refs:` trailer) or its branch touched it since the item entered In Progress, a doc
  listed under a path that was moved is judged at its path today, and a name that is no file says so
  (DEF-105).
- The monitor meets WCAG 2.1 AA contrast in both themes, draws no text under 13 px, always shows
  the keyboard focus ring, has one h1 per page and headings on cards and columns, and writes 'Live'
  or 'Reconnecting…' beside its live dot (DEF-082).
- A walkthrough's talk expectation can cover a span of steps (`since:`), so a question Claude asks
  while scoping counts for the check that expects it (DEF-087); both guide runbooks now check that
  they reach their cut (MT-10, for FTR-054).
- The monitor no longer loads the whole board on every page: pages read a compact index and their
  own slice, responses are gzipped and revalidated by board revision, and live updates re-read
  only what changed (DEF-081).
- `kanbanr release notes --changelog` keeps one `## [N]` section: a body's own heading is dropped,
  and copies already in the changelog are removed and counted (DEF-088).
- A walkthrough's results name the commit of the build it ran, and a dirty or unknown build is
  refused unless `--rev` names one; the Review page shows each result's check id (DEF-089).
- A gate result prepared for a gate no release stage asks for is warned about and shown under
  Prepared, not required on the Releases page, and a prepared result goes stale once its release
  is cut or its branch moves on (DEF-095).
- A delegation whose grant cannot be checked, because the board's git history cannot be read (for
  example a folder owned by another user), now says so and why, instead of reading as not granted
  through kanbanr (DEF-080).
- `kanbanr claude permissions` no longer warns that `.claude/settings.local.json` is not ignored
  when a root-anchored or glob `.gitignore` line ignores it: it asks git (DEF-097).
- The image's health check names `localhost`, so docker and compose report a serving monitor
  healthy again; it had been refused by the host check since v0.5.0 (DEF-079).
- The default, design-control, PDCA and scheduled guides now say that a granted delegation does
  nothing until the mode is set to delegated on the Review page (DOC-011).
- An item whose branch is merged into its release still reads its changed docs as built, so
  docs-folded can be given after the merge (DEF-091).
- A commit on main that changes only another tool's generated block in CLAUDE.md, such as
  katalogr's, is let through like kanbanr's own block refresh (DEF-092).
- `kanbanr git tidy` lists a finished item's merged branch even while an agent scope issued for
  that item is still in force, and names the scope to revoke (DEF-096).
- The session start's recovered summary is sized to fit (8000 bytes by default): it leads with
  what is in progress, what waits for you and the sprint and release, and counts the rest, instead
  of printing every item (DEF-093).
- The skill no longer reads as ruling out walkthrough and manual tests when it says a test is
  never a kanbanr command (DEF-086).
- A refusal on the default branch no longer calls setup's commit the one exception when it also
  names the block refresh (DEF-085).
- `kanbanr doctor` no longer warns that an item names no docs when its kind's path leaves docs
  out (DEF-070).
- A docs-folded sign-off, and an item's text flags, no longer lapse on a commit that changes only
  tests or docs the item does not name (DEF-072).
- Rejecting a prepared result on the Review page shows that it was rejected and hides the form,
  and a second press while the call is in flight sends nothing (DEF-090).
- Releases list newest first by version on the Releases page and in `kanbanr release list`; a
  release button names the release and the stage and asks before it acts; `kanbanr release undo
  <V> --reason …` steps a mistaken stage back while nothing is pushed or tagged (DEF-034).
- A manual check opens only once its item reaches its build stage: before then the Review page
  offers no Passed or Failed and kanbanr refuses the result (DEF-076).
- A release is not ready for the stage that moves main, or the cut, while a planned item's branch
  is not merged into it, and integrating a planned item into its own release needs no override
  (DEF-077).
- A disabled release button says why beside it, and a promotion adopts an existing release branch
  that is exactly the line it would make it from instead of refusing (DEF-071).
- A patch's notes list only its own items, with one line that names its parent and links the
  parent's notes; its draft is written again when its fix merges, and the plan says when a draft
  no longer matches what ships (DEF-078).
- A patch of a release made before the docs move is prepared at the paths its branch has, and the
  plan says which earlier path it used (MNT-002).
- In delegated mode the board no longer says 'waiting on you' for a sign-off or approval a delegation holds: cards say 'Claude, under DLG-n' with a link, the Needs you badge, the Review page's counts and the session-start summary count only your own decisions, and Needs you reads in three parts — yours (with a delegation that ends within three days or was revoked), what Claude decided since you last looked, and what each delegation still holds (DEF-104).

## [0.7.0] - 2026-11-16

### Added

- **`kanbanr claude permissions [--write]`: the Claude Code allow rules for delegated commands
  (DEF-060).** In delegated mode it lists the rule each delegation in force needs
  (`Bash(kanbanr signoff:*)` and the like) as allowed or missing; `--write` adds the missing ones to
  the project's `.claude/settings.local.json`. The Review page and `kanbanr decisions grant` name
  the missing rule.
- **`kanbanr git tidy [--yes]` lists the merged branches that can go and deletes them locally
  after one confirmation.** It covers finished items' merged branches and finished agents'
  `worktree-agent-*` branches, never an unmerged or checked-out branch and never the remote, and
  prints each deleted branch's tip (DEF-051).
- **Walkthroughs run themselves (FTR-037).** `kanbanr walkthrough run <runbook>` follows a guide's
  runbook (a board doc under `walkthroughs/`) from an empty folder to a cut release with no person
  present: it drives a Claude Code session headlessly on a scratch project inside a fence, answers
  every question Claude asks from the runbook's rules (else the recommended option, else the first)
  and logs each in `questions.tsv`, takes each step's decision on the scratch board through the
  monitor's own write routes as the scripted person after checking the button the guide names is
  offered (or presses it on the rendered page, with a browser), pushes only to its own remotes,
  keeps every capture under `MANIFEST.sha256`, derives `decisions.tsv` and `metrics.md` from the
  captures alone, and prepares the run's checks on your board as one batch. The Review page offers
  **Confirm all N** and **Reject all N** for a batch beside the single buttons
  (`POST /projects/{p}/prepared/batch/{batch}/confirm|reject`; `kanbanr prepare test --batch`).
  A missing offer, a failed board claim or a mismatch with the remote is a finding, never a stop;
  `--pause-at-decisions` leaves each click to you. `kanbanr walkthrough lint|verify|derive|remotes`
  check a runbook, a run's manifest, its tables and the repositories runs created. A test of kind
  `walkthrough` is automated evidence a run proves, never a manual check. `kanbanr serve --bind
  127.0.0.1:0` now answers on the port it got and names it. Two runbooks, `walkthroughs/togaf.md`
  and `walkthroughs/agile.md`, ship on the board.
- **A shared position and a view ID (FTR-003).** `kanbanr position` prints the checkout's position
  (commit plus a hash of uncommitted changes), computed byte for byte as katalogr computes it;
  `kanbanr view docs` is the first view answered for a position, with an ID that repeats whenever
  the position, the board and the question repeat. `--at` answers a clean commit from the
  repository with nothing checked out (exit 6, HTTP 409, for a position no checkout holds). The
  daemon serves `GET /projects/{p}/position` and `GET /projects/{p}/views/docs`.
- The monitor shows the kanbanr version and commit it runs, and warns when the board was last
  written by a newer one (FTR-036).

### Changed

- The guides and the setup interview recommend agile for a new project, and every release guide says a patch release starts at candidate (DOC-009).
- **Milestones are listed newest first (FTR-031).** `kanbanr milestone list` (text and `--json`) and
  the monitor's Milestones page put the highest code first, so the milestone being worked on is at
  the top; `--oldest-first` gives the creation order. The Schedule view and a milestone's
  dependencies keep their dependency order.

### Fixed

- The fence check accepts a Windows folder in its verbatim form, so a walkthrough run is not refused
  on Windows; a test that needs a non-UTF-8 file name runs on Linux only (DEF-094).
- The skill asks the styling approach even when the person has already described the look, and
  records only what they said as theirs. It has build agents run the project's formatter and linter
  before each commit. It reads the queue and `kanbanr check` before saying what waits, gives page
  addresses with `/p/<project>/`, and never names a kanbanr command as a test (DEF-084).
- Claude keeps a test the person named with the kind and name they gave, uses `walkthrough:` tests
  only for what a kanbanr run can see on the board, the monitor or the remote, and settles test
  names in the runner's form before asking for approval, so its own corrections no longer lapse an
  approval (DEF-073).
- Claude proposes the release files, a CHANGELOG chore and the pipeline item when the first release
  is planned, before it names Promote to candidate; `release add` says what the first release still
  needs; an override a gate did not need is no longer recorded (DEF-056).
- `kanbanr capture` reads Vitest 5 verbose lines with their durations, pytest `-v` node ids and
  Playwright list-reporter lines (project, location and duration dropped); a name reported more
  than once in a run is green only if every line passed (DEF-061).
- The agile guide's chore path matches the process: a chore passes Review, where it merges after
  **docs-folded**. The agile and scrum guides now say that **docs-folded** waits for a passed manual
  check and that a granted delegation does nothing until the mode is set to delegated (DOC-010).
- The `docs_updated` gate also requires the board docs a Design links under Affects docs to have
  changed (DEF-047). A doc the Design only reads is marked `unchanged` on its line.
- A release whose tag stage is last now reads as tagged until its tag workflow's passed result is
  recorded, then ships (DEF-049).
- Sprint close no longer needs one answer per merged branch, and a revoked scope's merged agent
  branch is deleted (DEF-051).
- **A granted delegation can be used when Claude Code runs in auto mode (DEF-060).** The allow rule
  that lets the delegated command past auto mode's safety check is offered at the grant, and Claude
  asks once before `kanbanr claude permissions --write` adds it.
- **A board's README leads with the project it tracks, not with kanbanr (DEF-053).** The heading
  names the project, its line links the code repository recorded on the project (`kanbanr init`
  records the folder's remote; `kanbanr project edit --repository URL`, `--repository-private on`
  names a private one without a link), and kanbanr is named as the tool below. `kanbanr doctor`
  names a project with no recorded repository on a shared board, and a README whose generated
  block is out of date; `kanbanr readme` and `kanbanr claude sync` refresh it.
- The Releases page offers Promote to candidate again when a candidate's release-prepare
  configuration changed since it was prepared; `release promote --plan` says the same under
  `again:` (DEF-057).
- **A build in a linked git worktree is stamped with the commit it was built from (DEF-058).**
  `build.rs` watched `.git/HEAD` and `.git/refs/heads`, which exist only in a plain clone; in a
  worktree nothing was watched and `--version` kept the first build's commit. It now asks git where
  HEAD, the refs and `packed-refs` live (`git rev-parse --git-path`), so a checkout, a commit or a
  fast-forward in a worktree reruns it. A test checks the crate twice in a scratch worktree; the
  release gate runs it.
- A flagged text stays flagged after an edit, and the Review page shows the edit and its diff;
  Claude is refused an edit to another item's approved spec (DEF-050).
- **A sprint catch-up merge is no longer agent work ahead of the board (DEF-063).**
  `kanbanr scope drift`, the Stop hook, session start and `git doctor` count a build agent's own
  non-merge commits, not the merges that bring a sprint, release or main branch into its item
  branch, nor what those branches already hold.
- **Ratifying an override Claude made at a definition the person had already ratified now records
  it (DEF-064).** The repeat rule treated a second ratification at the same revision as already
  recorded, while the Review page kept asking for the open override; now a ratification is a
  repeat only when no override waits, so the second one is recorded, closes the override, and the
  page stops asking. A disabled Approve or Ratify button on the Review page now says beneath it
  what is missing and who provides it, instead of only in a tooltip.
- The Claude docs guard judges a file in a linked worktree by its own repository's path, so the
  book, the changelog and the skill are no longer refused there (DEF-065).
- **A checkout with line-ending conversion reads clean (DEF-066).** A position compares each
  working file as git would store it (`core.autocrlf`, `core.eol`, the `text`, `eol`, `crlf` and
  `ident` attributes), so a Windows or `core.autocrlf` checkout no longer reads as changed and
  kanbanr and katalogr give it the same position and view ID. Driver filters such as LFS are never
  run.
- `kanbanr capture` reads `python -m unittest -v` results as `module.Class.test` (Python 3.10's
  form and a docstring's two-line form too; a failed subtest turns its test red), and tells Claude
  when a test run printed nothing it can read, naming the forms it reads (DEF-068).
- `kanbanr doctor` judges an item at its current stage by its kind's path, as the move does: a chore
  is no longer warned that it has no Design section (DEF-069).
- doctor no longer warns that a doc folded just before a move has not changed: it re-judges the
  `docs_updated` gate an item has passed from when the item entered the stage it moved from, as the
  move did (DEF-074).
- Agreeing or changing the charter after setup no longer leaves `CLAUDE.md` modified on the
  default branch: the guard and the git hooks take one `[no-ref]` commit of `CLAUDE.md` that
  changes only its generated kanbanr block, with the git model on or off, so Promote to main is
  not refused for it (DEF-083).

## [0.6.1] - 2026-11-16

### Fixed

- Setup can commit its `.kanbanr` marker, `CLAUDE.md` and `.gitignore` on the default branch of a
  repository that already has commits: the guard and the git hooks take that one `[no-ref]`
  commit, with the git model on or off, until the marker is committed (DEF-067).

## [0.6.0] - 2026-11-14

### Added

- **Docs and items that fell behind the code are found as work lands (FTR-013).** When an item's
  `docs-folded` sign-off is offered, the Review page lists the docs and items linked to it (its
  `affects_docs`, a doc's front matter `items` or `refs`, an ADR's `affects`, and plain links) that
  name something the item changed, such as a flag, route, `KANBANR_` variable, setting, stage or
  status name, or file, and have not changed since. Each is confirmed as still right or settled by
  a filed correction before the sign-off is accepted, and the sign-off records which. When an item
  is merged, the same texts are listed on stderr. `kanbanr drift [--since DATE] [--item CODE]
  [--json]` lists them for the whole board, grouped by text, back to the latest release's tag
  date (else 60 days). It flags what to read and never judges prose. Without a code repository the
  check is skipped, and says so.
- **The board's Sprint filter offers Unscheduled**, the items in no sprint, for planning the next
  sprint (FTR-032).
- **Claude prepares a decision's evidence with `kanbanr prepare`** (a sign-off's note, a promotion's
  what-you-checked, a CI result with its run link, a ratification's reason); the monitor shows it
  filled in beside one button, and the person confirms, edits or rejects it. Both are kept
  (FTR-034).
- **A project chooses where decisions are taken, and can delegate chosen verdicts to Claude for a
  time; every delegated decision comes back on the Review page to keep or undo (FTR-028).**
  `kanbanr decisions show|mode|propose|grant|revoke|review` and `--under DLG-n` on `approve`,
  `ratify` and `signoff`; the mode, granting and reviewing are the person's own.

### Changed

- **A verdict command run inside a Claude session is refused by kanbanr itself, not only by the
  hook** (FTR-028).
- **A test can say it is checked after main is pushed, at the cut, or at a named release stage
  (DEF-043).** The item's gate doesn't wait for it, and that stage does: `at: pushed`, `at: cut` or
  `at: <stage>` on the test.

### Changed

- **`kanbanr sprint start` on a sprint dated later starts it today and keeps its length**, and
  `--start today` is accepted wherever a sprint's first day is (DEF-041).

### Changed

- **The process guides and the skill ask about a screen's look before it is built (DOC-008)**, give
  one order for a release (promote to main, push main, CI, record the result, cut, push the tag)
  with the Record result form shown where the Cut needs it, and design a staged pipeline whose
  stages rerun alone, with caches for the project's stack.
- **The TOGAF guide says when to approve, how to use a delegation, and what to set before a release
  (DOC-001).** You approve in Vision, a granted delegation needs Mode set to delegated, and the
  release files and CI workflows are set up before the first candidate. Under Claude Code's auto
  mode, a delegated sign-off also needs a permission rule for `kanbanr signoff`.

### Fixed

- **The monitor updates live for a board under a linked folder on macOS (DEF-062).** macOS
  reports a change under the folder's resolved path, which the watcher did not recognise.
- **A sprint's release is made from that sprint, even after an earlier release was brought forward
  into the previous one (DEF-059).** A closed sprint whose work is all in main no longer counts as
  unreleased because of the merges that brought a release forward, so the second sprint's release
  carries its own items.

- **An override Claude makes waits on the Review page for the person to ratify, and the item
  doesn't ship until it is; the cut names requirements whose tests were not run and waits for the
  person to accept them, and the notes list them (DEF-043).** `kanbanr release promote` and
  `release cut` take `--accept-untested`, and the Releases page asks with one checkbox.

- **The docs-folded sign-off no longer asks you to tick each text to check or type a defect
  code**: Claude settles each text, with why and the revision it checked, and the sign-off appears
  once none is left (DEF-039).
- **`kanbanr doctor` no longer calls a project's `gates/` folder, where recorded CI results are
  kept, a stray folder (DEF-038).** The `prepared/` and `manual/` folders are part of the layout too.
- **Promote to candidate fills the version's changelog section from what the release ships, or says
  why it cannot, instead of writing an empty heading; `kanbanr release notes <V> --changelog
  <file>` updates the section in the same commit as the notes (DEF-044).**
- **Manual tests waiting for a person are listed on the Review page, recorded there with Passed or
  Failed, and refused when Claude tries to record one (DEF-040).** The board keeps who checked, when,
  from where and any note; `kanbanr test` still records one from the person's own terminal, and
  `kanbanr prepare test` lets Claude prepare a result the person stated, to confirm on the page.
- **Choosing sprints or releases turns the git model on, and the setup preview says so; applying a
  process never turns it off.** The built-in agile and design-control processes send a chore through
  their integrate stage, so it merges before the release is cut; re-apply the process to take the new
  path. `process check` and `config workflow` warn of a path that skips the integrate stage
  (DEF-042).
- **After a fix merges into a release branch, kanbanr names `kanbanr git forward` as Claude's next
  step, and the skill has Claude run it and report the merge; the person is no longer handed the
  command (DEF-045).** The cut, `git doctor` and the move say it the same way, and a forward that
  would conflict says that nothing was changed. Pushing stays yours.
- **The docs-folded sign-off is offered only once every task is done and every document the Design
  links is folded, and lapses when the item's branch gets a commit after it (DEF-046).** The Review
  page says which branch moved on, and the move into the stage that asks for the sign-off is refused
  until it is given again.
- **`kanbanr drift --since DATE` starts at the beginning of that day (UTC)**, so its result no
  longer depends on the time it is run (DEF-037).
- **A release's notes are still found after the notes path is changed, and a missing notes file
  names every place looked (DEF-036).** The path is recorded on the release when its notes are
  first written; a shipped release is read at its tag; an older release is found at any path the
  setting has named. The error no longer says nothing has written the notes.

- **The docs gate no longer passes an item when two board commits share a second (DEF-035).**
  The history walk now orders commits of the same second child first, so the newest one is the
  baseline a declared doc is compared against.

- **A docs-folded sign-off is offered only once the work it confirms is done (DEF-033).** The
  Review page offered **Sign off docs-folded** on items still being built, because they named no
  board docs and the check had nothing to wait for. Now the sign-off waits until every board doc the
  item names has changed, every repository doc its Design lists under `Affects docs` has changed on
  its branch, and every task that writes docs is complete. An item that names no documents is
  offered it once its tasks are all done, with the line "changes no documents". `kanbanr check`
  prints `Documents not built yet:` and the sign-off request is refused naming them. A sign-off
  given earlier stays recorded.
- **The local release gate is no longer fooled by a cached image layer or by a build agent's
  capture records (MNT-006).** `make ci` built the release image from Docker's cache, so an old
  `apt-get upgrade` layer kept a package with a fixable HIGH finding; it now builds with `--pull` and
  a build argument, `KANBANR_APT_REFRESH`, that changes every run and is declared just before that
  layer (`make docker-build` does the same). The test-capture hook now takes the scope from the
  directory the tests ran in, not the one the hook started in, so a build agent's recorded results
  carry its `Agent-Scope` trailer, only for its own item, and the board check accepts them; an
  unmarked record still fails. A new check, `scripts/check-tracked-files.sh`, refuses a tracked
  `*.orig` or `*.rej` file, and the stray `local_mode.rs.orig` is removed.

- **A batch refuses a field its operation does not take, instead of ignoring it and reporting
  success (DEF-018).** `{"op":"feature.edit","code":"FEAT-001","sprint":""}` used to print
  `applied 1 operation(s)` and change nothing. Every operation now refuses an unknown field, naming
  the operation by position and kind and the field, in a dry run as in a real one, and writes
  nothing. A refusal for `sprint` points to `kanbanr sprint plan` and `kanbanr sprint unplan`. This
  includes `ref` on `feature.edit` and any other field never accepted: it is now a refusal where it
  was a silent ignore; removing the field restores the old result.

- **A crash while kanbanr writes can no longer leave a board file half-written (DEF-025).** Every
  file kanbanr writes, in a board and beside it (`CLAUDE.md`, the commit message, the Claude
  settings), is written to a temporary file and renamed into place, so a kill or a full disk leaves
  the old file and a reader that takes no lock never sees a short one. A leftover `.tmp` file is
  ignored by the board's git and named by `kanbanr doctor` after an hour; nothing deletes it.
- **A promotion no longer carries merged work out of its release, and doctor names what a release
  left behind (DEF-029).** Promoting into the stage that tags, or the last stage, is now held while
  an item planned into the release has its code merged but would be carried over because its end
  gate fails (usually a missing **Sign off release**). The plan names each such item, what it lacks
  and the way out (`merged_items_ship`); work that is not done or not merged is carried as before.
  `kanbanr doctor` warns about an item planned into a shipped release that is not at an end status,
  and about a live item planned into a release but into no sprint while a sprint runs.
  `kanbanr release plan` says which of the items it planned are in no sprint, with the
  `kanbanr sprint plan` line, and plans nothing into the sprint itself.
- **A change merged into a promoted release sends it back to candidate (DEF-031).** Merging an item
  into a release that is past its first stage and not cut returns the release to that stage,
  recording the item, and `kanbanr move` and Claude say what to do from there. The Releases page
  and `kanbanr release promote <V> --plan` show the item and the steps in order (notes, the gate,
  promote to main, push and wait for CI, cut), the release notes list the planned items they do not
  mention, and the cut of a returned release needs main at the tip, the tip pushed and the gate
  passed. A recorded gate pass now carries to a later commit when only documentation changed
  (`docs/` and `*.md` unless `kanbanr config gate-docs` says otherwise), and the plan names the
  commit it came from; a failed result never carries. A release that is tagged and not shipped
  refuses the merge and points to a patch release.
- **A decision records where it was taken, and a repeat records nothing (DEF-028).** Every approval,
  ratification, sign-off and its withdrawal, decision, promotion, confirmation after the tag, patch
  from a failed tag and cut now records its `origin`: `monitor` for a click on the monitor,
  `conversation` for a command run inside a Claude Code session, `terminal` otherwise. The front end
  names it; a request cannot. `feature show` ends each verdict line with it and `--json` carries
  it; a record from an earlier version reads as origin unknown and is not rewritten. A release's cut
  also records `shipped_by` and `shipped_origin`, and a decision `decided_origin`. The same
  approval, ratification or sign-off repeated on text that has not changed records nothing, with no
  activity entry, event or commit, and answers with `already_recorded` saying who recorded it first,
  when and from where; a decision, promotion or cut asked for twice is refused and now says the
  same. Release stage changes keep keys they do not know: a kanbanr older than this one that
  rewrites `releases.yaml` drops `origin` from them.
- **A scope issued with `--worktree` no longer tells its agent to claim it (DEF-023).** The scope
  is bound at once, so the brief's claim step was refused when the agent ran it. A bound scope's
  brief now says which worktree it is bound to and the branch it is on, and that nothing needs
  claiming; an unbound scope's brief is unchanged.
- **The monitor refuses to start with writes on at an address other machines can reach (DEF-026).**
  Accept it with `--allow-remote-writes` or `KANBANR_ALLOW_REMOTE_WRITES`; `KANBANR_ALLOWED_ORIGINS`
  lets a write come from an https origin through a proxy you name.
- **A scope binds the agent it was issued to, not whoever stands in its folder (DEF-027).** The
  coordinator's shell was trapped once it entered an agent's worktree, and revoking the scope
  trapped it further. A process outside Claude Code is a person, a hook call without an `agent_id`
  is the coordinator's, and one with an `agent_id` is that agent's; scopes govern agents only. A
  revoked or expired scope stops its agent's next tool call and frees every other shell. The Bash
  guard keeps the coordinator out of agents' worktrees and names the way out (`git -C <path>`),
  test capture finds its board from the project folder and records the coordinator's runs, and
  `kanbanr scope issue` needs the Claude Code hooks that tell the two apart (`kanbanr hooks install`).
- **A batch refuses a field its operation does not take, instead of ignoring it and reporting
  success (DEF-018).** `{"op":"feature.edit","code":"FEAT-001","sprint":""}` used to print
  `applied 1 operation(s)` and change nothing. Every operation now refuses a field it does not
  accept, in a dry run as in a real one, naming the operation by position and kind and the field
  (`operation 1 (feature.edit): unknown field ...`), and writes nothing. For `sprint` the refusal
  says sprint membership is changed with `kanbanr sprint plan` and `kanbanr sprint unplan`. A bundle
  that sent a field no operation ever took, such as `ref` on `feature.edit`, now fails where it was
  silently ignored; remove the field to get the old result.
- **A scope's brief allows temporary boards, and the guard now lets an agent use one (DEF-015).**
  Every brief said "Tests: temporary boards only", but the Bash guard refused `--data-dir`,
  `KANBANR_DATA_DIR`, `KANBANR_PROJECT` and `cd $TMPDIR/…` for any board, so agents could not walk a
  process through on a throwaway one. One rule in core now decides what a temporary board is (a
  folder under the temporary directory that holds no agent scope); the guard, the brief and the
  board-governing check all use it. A real board, a copy of it (it holds scopes), a link to it and a
  path the guard cannot resolve stay refused, and the refusal and the brief name the form to use.
  `$TMPDIR` cannot be reassigned in a command.
- **On a project with sprints, work waits for its sprint to start (DEF-041).** The first move into
  a working stage asks for the item to be in a sprint that has started, and a sprint dated in the
  future reads as planned until its first day. `kanbanr doctor` names a sprint an older version
  started early. Claude recommends starting a sprint today unless you name another day.

### Added

- **`kanbanr sprint unplan ITEM...` takes items out of their sprint (DEF-018).** Each goes back to
  no sprint, and the command says which items left which sprint and which were in none. An item in
  a closed sprint, or an unknown item, refuses the whole command and changes nothing. It needs
  sprints switched on, as `sprint plan` does. The new write route
  `POST /projects/{p}/sprints/unplan` is not in `openapi.json`, which lists read routes only, as
  `plan`, `start` and `close` are not.

- **TOGAF fits sprints and releases without changing it (FTR-025).** Migration counts as done for a
  sprint, so closing a sprint carries over only unmerged work. A project's sprints, releases, release
  stages, branches, git model, release gates and prepare steps no longer make it a different process.
- **Setup leaves no sprint or release you didn't need (FTR-022).** Setup now asks sprints and
  releases as one question, with no length, dates, capacity or version, and creates neither; the
  first is made when you ask for it. It reads the project's name and description from the README or
  manifest, asks for the commit identity once for the board and the repository, asks for the
  charter as one confirmation, and asks once whether the project has CI. A sprint that has not
  started can be changed (`kanbanr sprint edit`), and an empty unstarted sprint or release can be
  removed (`kanbanr sprint remove`, `kanbanr release remove`, and a Remove button on the Releases
  page).
- **Chores take a lighter path through a process (FTR-019).** A process can give a work kind its own
  `paths`: the stages an item of that kind passes through, the conditions its first move asks, and
  the method parts that do not apply to it. The built-in TOGAF, Scrum, agile and design-control
  processes give chores one, so a chore no longer goes through stages whose questions do not fit it,
  while it still records why it exists and how it is verified, and still needs your approval and
  sign-offs. Other kinds and boards without `paths` behave as before. A process file with `paths`
  needs this version; an older kanbanr does not know the key.
- **Release and install builds are locked, and releases carry SBOMs and attestations (MNT-004).**
  Every release, image and install build now passes `--locked` to cargo and uses `npm ci`, and
  `scripts/check_supply_chain.py` fails CI on any that does not. Each release attaches two
  CycloneDX SBOMs (Rust and monitor npm dependencies, listed in `SHA256SUMS`; `make sbom` builds
  them locally) and a build-provenance attestation for every asset and the image, with the image
  also carrying the builder's SBOM and provenance; setting the repository variable
  `ATTEST_RELEASE=false` skips the attestations and says so in the release notes. The Docker smoke
  test drives the `docker` CLI directly, so `testcontainers` and its advisory exception
  (RUSTSEC-2026-0440) are gone.
- **The guides cover the delivery pipeline and a product people use (DOC-007).** A new page,
  Designing CI and the release workflow, says what to settle before a first release (start small,
  check what the account's plan allows, take the release description from kanbanr's notes, run the
  release workflow without a tag, run each check once per commit, run the product the way a person
  will, check CI before the cut), and each guide with releases points to it. The with-Claude guides'
  first item now describes what a person does, not a capability, and the guides say Claude asks whether
  the product has a user interface when the technology is chosen. The skill has both rules.

## [0.5.1] - 2026-11-11

### Fixed

- **The monitor answers its own page on a published port (DEF-032).** v0.5.0 counted `localhost`,
  `127.0.0.1` and `[::1]` only on the port the monitor is bound to, so the documented Docker setup,
  which publishes 8080 as 18080, got a 403 on every page. Those three names are now answered on any
  port; every other host is checked exactly as before.

## [0.5.0] - 2026-11-06

### Added

- **An approval lapses only when the text you approved changes (FTR-018).** Adding to a definition
  no longer lapses its approval: each approval, ratification and sign-off now records a hash per
  part of the definition (`parts`), and an approval whose parts are all unchanged but which gained
  new ones reads `extended`. Before the build stage the additions wait for the next decision, such
  as `design-review`, which reviews them; from the build stage on a gate that asks for no sign-off
  refuses the move and names the additions, and the Review page lists the item as `added`. Changing
  or removing approved text still lapses it. The Review page shows the parts added or changed
  first, with the approved text collapsed. Additive to the API: the `extended` approval state, the
  `added` review entry, `changes` on review entries and `parts` on approvals and sign-offs.
  Records from an older kanbanr have no parts and lapse on any change, as before.

- **A changed design comes back for sign-off (FTR-023).** A sign-off whose gate asks for spec
  sections, such as `design-review`, now records a hash of the whole spec it was given on (`spec_rev`)
  and keeps the text under `pins/`. If the spec changes afterwards, even outside `## Design`, the
  sign-off reads changed since sign-off, and the item returns to the Review page as `spec_changed`
  with a line diff against the kept text; signing again pins the new text. Whitespace at line ends,
  line endings and outer blank lines don't count as changes. `kanbanr signoff --spec-rev` and the
  sign-off route refuse a sign-off given on a spec that moved on after it was shown. Additive to the
  API: the `spec_changed` review entry, `spec_rev` and `spec` on review entries, and `spec_rev` on
  sign-offs. The guide sentence that a sign-off doesn't lapse when the design changes is replaced.
  An older kanbanr on the same board ignores `spec_rev` and reads such a sign-off as current.
- **Turning releases on gives release stages that each do something (FTR-020).** A project that
  turns releases on, and names no stages and declares no stage gate, now gets `candidate` (branch
  and prepare), `main` (move main once the items are finished) and `tag` (the cut, needing main at
  the release and pushed), written into the board's config. `kanbanr config cadence --has-ci on`
  also makes `tag` require a passed `ci` result for the release tip, on a board whose stages are
  still the recommended ones. A board that has releases on already, or names its own stages, is left
  alone, and one with no stages named keeps reading `candidate`, `test`, `staging` and
  `production`. Changing the stages of a board whose gates are still the recommended ones drops
  those gates instead of refusing. A stage before the cut with no condition and no action is
  warned about when configured, and marked `does nothing` in `kanbanr release stages` and the
  `inert` field of the release-stages route.
- **Release stages can follow the tag, with the tag's CI result on the Releases page (FTR-026).**
  The stage holding the `tag` action is now the cut and tags the commit, recording `tagged_at` and
  the commit, but ships nothing unless it is also the last stage. Each later stage is a
  confirmation you give, with an optional note (`kanbanr release promote <V> --note …`), and
  confirming the last one ships the release and moves its items to their last status. The
  Releases page shows the result you recorded for the tag (`kanbanr config tag-gate`, else the
  first commit gate), offers **Check again** or **Start a patch release** when it is red, and the
  next confirmation when it is green. `kanbanr release add <V> --patch-of <T> --from-failed-tag`
  files a defect with the run's link and your notes, plans it and the release's items into a patch
  and supersedes the failed release. A project with no stage after the tag behaves as before.
- **A release stage can require merged items, or an earlier stage (FTR-021).** A new release
  check, `items_merged`, holds when every item planned into the release is at the integrate stage
  or later, judged from the board with no repository, so **Promote to candidate** can wait for
  merged work. A stage can also list `--after` stages (`kanbanr config release-stage tag --after ci`):
  the release must have been promoted into each first, so a named promotion cannot jump over
  them. Both appear in the promotion plan as conditions with what was found and what to do.
  A board that uses neither sees no change.

- **A release stage can require that the gate passed (FTR-002).** A new release check,
  `gate_passed`, needs a recorded passed result for the release tip from every gate named by
  `kanbanr config commit-gates`. You look at your CI and record its verdict with
  `kanbanr gate record <gate> --passed --url <link>` or the Releases page's Record result form;
  kanbanr never asks a server. A result is a file of its own and the newest for the commit decides,
  so a pass for another commit counts for nothing. `make ci` records its own run as the gate
  `local` (a pass only on a clean tree). A project that names no gate sees no change.
- **Claude takes decisions one way, and keeps quiet while it works (FTR-024).** Claude sends every
  verdict to the monitor's Review and Releases pages, says what is waiting there, and never
  records one or asks for one in a plan or a question. Plan mode is kept for setup and process
  changes, and never used while a sub-agent runs. Progress is reported as changes, not events, and
  rework goes on the item's todo-list before it starts. New: `kanbanr open --check` reports whether
  the monitor is up and accepts writes, with its Review and Releases addresses; the guard refuses
  verdict commands (`approve`, `ratify`, `unapprove`, `signoff`, `adr accept|reject`,
  `release promote` without `--plan`, `release cut`) run by Claude in a folder that keeps a board;
  and a build scope is refused for an item with no open task.

- **Guides for every built-in process (DOC-003).** The Process guides section now covers default,
  scheduled, PDCA, design control, Scrum and agile, each with Claude and from the command line, and
  Working with Claude links them from each process's row. Its table now lists what each process
  really asks for.

- **Process guides, starting with TOGAF, sprints and releases (DOC-001).** The book has a new
  Process guides section. Each process has a guide you follow by talking to Claude and deciding on
  the monitor, with no commands to learn, and a separate one from the command line. They also say
  what surprises people: gates need a charter, an item merged but not yet released carries over at a
  sprint close, and each item needs its `release` sign-off before main.
- **An item says which release shipped it (FTR-001).** On a project that works in releases, an
  item's page and `feature show` now say "Released in v0.4.0", "Planned for v0.5.0, not released
  yet" or "Not in a release", so a Completed item is not mistaken for a released one. The JSON
  export gains an optional `release_line` field.

- **The stability page matches 0.4 (DOC-002).** It no longer says the feature set is frozen: until
  1.0 nothing is promised and releases may add. It now lists `scopes.yaml`, the `codes`,
  `release_gates` and `release_prepare` settings, and the `Agent-Scope:` trailer and pre-push hook,
  and names agent scopes, release stages and kind codes as experimental in 1.0, stable from 1.1.

### Fixed

- **An item is no longer shown as released before its release is cut (DEF-019).** On a project
  that works in releases, an item planned into a release that has not been cut stays where it is
  when its last task is done or its `release` sign-off is given, in every process; `task` and
  `signoff` say which release it waits for, and the cut moves it to its end status. Moving it
  yourself to an end status now needs a reason. The TOGAF preset no longer offers a direct move from
  Implementation to Operations, so an item passes Migration; a board already running TOGAF keeps
  its own copy until `kanbanr process update`.
- **Dependencies with no open advisory (MNT-005).** libz-sys 1.1.32, tokio 1.54.1 and DOMPurify
  3.4.17 replace versions with advisories published after 0.4.0. `astral-tokio-tar`, unmaintained and
  reached only through a test-only dependency, is listed in `deny.toml` with its reason until 0.6.0
  replaces it.
- **The monitor answers only its own page and hosts (DEF-024).** The monitor serves and accepts
  requests only for its own page and the hosts it is bound to, so nothing else running in your
  browser can read the board through it or record a decision. A write needs the token its page was
  given at this start. `SECURITY.md` now describes write mode and how it is limited.
- **Doctor warns only about the stage an item is at (DEF-021).** On a healthy TOGAF project it
  showed 25 warnings, mostly the next stage's requirements on items still at Vision. It now warns
  about what the item's current stage asks, which an edit may have undone, and counts what the stage
  reached next still lacks, per stage, on a separate "Later stages will ask" line that is not a
  warning and does not change the exit status. This changes the wording of FEAT-117 R-2, which had
  doctor report the next stage's needs. The JSON report gains an optional `ahead` list.

- **The monitor's next-stage counts match `kanbanr check` (DEF-020).** A board card left sign-offs
  out of "Migration needs 4" and listed every stage the item could skip to. It now names only the
  stage reached next, counts every gap `check` counts, and says how many are yours: "Migration needs
  6, 1 yours", or "waiting on you: docs-folded" when only your part remains. The readiness answer
  gains `immediate` and `for_you` on each next stage.
- **The Review page no longer slows down as a board grows (DEF-022).** The `docs_updated` check
  opened the board's repository and walked its history again for every doc an item declares. It now
  opens it once and walks it once per request, and the Review page refetches once after a burst of
  board changes settles. On a generated board of 2,500 commits and 70 items naming 490 docs, the
  review queue went from 15.0 s to 0.05 s. `kanbanr check` and `doctor` share the check and gain
  too; their answers are unchanged.

- **The book and the skill match this release (DOC-006).** The no-charter warning, the date set when
  main moves, `why` on an uncommitted line, `git doctor` with no integrate stage and lapsed approvals
  on finished items are all described as they now behave, and the skill tells Claude about them.

- **doctor no longer reports a shipped release's book links as broken (DEF-016).** A release's board
  document is the notes as they shipped, and its relative links resolve in the book, not on the
  board. doctor now skips document links in `releases/` and still reports unknown items,
  requirements, milestones and goals there, and broken links in every other doc.
- **A worktree the coordinator makes under `.claude/worktrees` can commit (DEF-017).** kanbanr
  treated every worktree there as an agent's, so a coordinator resolving a merge in its own was
  refused, and could not be scoped at all once its item had finished. Now only a worktree named
  `agent-*`, the name Claude Code gives an agent's, is refused without a scope; a scope bound to a
  worktree still holds it whatever it is called.

- **Redefining an item from a file keeps its sign-offs and approval history (DEF-008).** `feature
  define` dropped the approval history and the sign-offs when the file held none, though a
  redefinition must lapse an agreement, not erase the record of who gave it. Both are now carried
  forward in order, each entry once, and read as lapsed if the content changed.
- **`scripts/ci_local.py --help` no longer starts the whole gate (DEF-010).** The script now reads its
  arguments first: `-h` and `--help` print the usage and exit 0, and any other argument is named,
  refused with exit 2 and runs no check. `make ci` passes none and is unchanged.
- **`git doctor` no longer calls merged work not integrated when no stage integrates (DEF-012).**
  On a workflow with no stage holding the integrate role, commits serving an item at a stage after
  build are left alone, since nothing else says where merging happens. Items at or before build, and
  workflows that declare an integrate stage, are judged as before.
- **`why` explains a line not yet committed (DEF-011).** A line that is still uncommitted, with no
  annotation, used to answer "Nothing on the board explains this code". It now says the line is not
  committed yet and names the item the current branch belongs to, or says the branch names none.

- **Gates say so when there is no charter (DEF-004).** On a project with no charter, a move a gate
  would have refused still goes through, but now warns what the gate would have needed and that
  `kanbanr charter set` turns the gates on. A move the gate would have passed says nothing.
- **The Review page lists finished items whose approval lapsed (DEF-013).** A Completed item whose
  definition changed after it was approved now appears in the review queue, after live work and
  labelled with its status, with the Approve button, so re-approving finished work needs no terminal.
  Never-approved finished items and no-op dispositions stay out.
- **`--json` works on `feature show`, `why` and `board` (DEF-009).** They printed text despite the
  flag, and a failed parse of that text is how an item's spec got blanked. They now print one JSON
  document, `feature show` the same as `export --format json`; a test parses every read command.

- **An empty spec file no longer blanks an item's spec (DEF-002).** `--spec-file` on `feature add`
  and `feature edit` refuses a file that is empty or only whitespace, names it, and changes
  nothing. To clear a spec on purpose, pass `--spec ""`.

- **`kanbanr check` names a manual test nobody ran (DEF-003).** A manual test that is not green is
  listed under its item as `manual test not run: R-4: <name>`, and as `open_manual` in `--json`.
  It is a note, not a gap: readiness and the exit status are unchanged.

- **The retro's proven count and defect lines read as they mean (DEF-006).** `requirements proven
  by a green test: 56/56` now adds `(1 with a test still open)` when a proven requirement also has
  a test that is not green; `--json` gains `evidence.proven_with_open_test` and `proven` is
  unchanged. The two defect lines are worded apart: `added as defect items` (scope that joined as
  a defect) and `defects recorded with their cause` (items carrying a cause).

- **`kanbanr start` no longer leaves you on a new branch when the gate refuses (DEF-007).** It asks
  the gate first, with a dry run of the move, and makes or switches to the branch only once the
  move would pass. A refused start says what is missing and leaves the checkout as it was.
  `--override` still branches and moves the item.

- **The board's copy of a release's notes is the notes that shipped (DEF-005).** At the cut, the
  `releases/<V>.md` board doc holds the written notes file at the tagged commit when the project
  configures one, instead of the generated requirements list. The generated text is used only
  when there is no such file or it cannot be read.

- **A release cut later no longer ships the date of its candidate (DEF-001).** v0.4.0 was prepared
  on 22 October and cut on 1 November, and shipped saying 22 October. The stage that moves main now
  dates the release notes and the changelog heading today, in one commit, before main moves. If main
  moved already, the cut's plan warns and names the dates, and the new `kanbanr release redate`
  dates them today.

## [0.4.0] - 2026-10-22

### Added

- **A release's notes are read and edited from the release (FEAT-216).** The notes `prepare`
  drafts live on `release/<V>`, not in your checkout. `kanbanr release notes <V>` shows them and
  where they are (`release/v0.3.0 @ 8f995e1: docs/src/releases/v0.3.0.md`, `--json` too);
  `--file F` (`-` for stdin) or `--edit` (`$VISUAL`/`$EDITOR` on a copy) commits new text onto the
  branch in one commit, nothing checked out, and applies the notes listings again, so a listing
  added later reaches a candidate already made. The same text makes no commit; once the release is
  cut the notes read as shipped and are not edited. The Releases page has a **Release notes**
  section for each release with a branch, and on a write-enabled monitor started in the project
  folder, **Edit notes** and **Save**. No separate item is needed to change a candidate's notes.
  Notes saved once main has moved to the release move main with them and say to push it again;
  with main past the release, nothing is saved.

- **An item's code says what kind of work it is (FEAT-217).** `kanbanr config codes --set
  feature=FTR,defect=DEF,bug=DEF,chore=MNT,docs=DOC,spike=SPK` maps kinds to prefixes, and a new
  item then takes its kind's prefix with a counter per prefix (`DEF-001`, `MNT-001`, `FTR-001`):
  pass `--kind` at `feature add` (or `kind` in a batch). With no flag, `config codes` shows each
  kind's prefix, the default and the next code per prefix. Existing codes are kept, and changing an
  item's kind never renames it. A prefix is 2–6 uppercase letters and may not be `MS`, `ADR`, `SC`,
  `SP`, `TL` or a milestone's; a bad one is refused naming the entry, and one a hand edit broke
  stops new items from being coded and is a `doctor` error. References are still recognised by
  this board's prefixes only — configured ones and those its items have — so `SHA-256` or
  `RFC-3339` in a spec is never taken for an item, in the monitor or in `doctor`. A project that
  sets no codes keeps `FEAT-` for everything, as before.

### Fixed

- **`make ci` lets an agent's own progress through (FEAT-218).** The release gate's check that the
  real board did not move during the run failed on a sub-agent's task and test updates made
  meanwhile. A commit carrying an `Agent-Scope:` trailer now passes when its scope, as the board
  held it at that commit, was an active build scope for the one item the commit records, and the
  commit touches only that item, the activity, the events and the index. Issuing, claiming and
  revoking a scope pass as your verdicts do. The run lists each by its scope; anything else still
  fails the check.

## [0.3.0] - 2026-10-21

### Added

- **Agent scopes: what a sub-agent may do, enforced by kanbanr (FEAT-214).** Before starting a
  sub-agent, Claude runs `kanbanr scope issue <design|build> <CODE>`: the scope is recorded on the
  board (who issued it, the item, what it allows, the item's branch, when it expires: 8 hours by
  default, 72 at most) and the command prints the boundary table to paste into the agent's brief.
  The agent, in its own worktree, runs `kanbanr scope claim SC-…` first; from then on every board
  write, commit and push from that worktree is checked against the scope, and anything outside it
  is refused, naming the scope and the boundary crossed. A build agent records its own item's task
  states and test evidence and commits only on its item's branch, each naming the item; a design
  agent only reads. An agent's worktree with no scope bound to it is refused, a revoked or expired
  scope refuses everything, nothing is pushed from an agent's worktree (a new `pre-push` hook:
  re-run `kanbanr git install-hooks`), and an agent finishing an item's last task leaves the item
  for the coordinator to move. Every write and commit an agent makes is recorded as the person, by
  the agent for its item: on the activity entry, the event, and an `Agent-Scope:` trailer on the
  board and code commits. `kanbanr scope drift`, `git doctor`, the Stop hook and session start name
  an agent's commits that are newer than its item's tasks. The monitor shows each item's agents and
  the scopes in force on the Workflow page. Also `scope here`, `list`, `show`, `brief`, `revoke`
  and `renew`. The main checkout, and a board with no scopes, behave as before.
- **Release stages that act: move main, then tag it (FEAT-212).** Each release stage can require
  conditions (`items_finished`, `prepared`, `main_at_release`, `pushed`) and do actions on entry
  (`branch`, `prepare`, `move_main`, `tag`), set under `cadence.release_gates` with
  `kanbanr config release-stage` and shown by `kanbanr release stages`; `release_stages` stays a
  list of names, and a stage with no gate acts as before. So a release can move main at a stage of
  its own and be tagged only once main holds it and is pushed. **A release prepares itself**: the
  `prepare` action commits the version files, the dated changelog heading, a notes draft and its
  listing onto `release/<V>` in one commit, nothing checked out (`kanbanr config release-prepare`;
  one file may be listed several times, each with its own match, as a lockfile naming several
  crates needs).
  A promotion is planned before anything changes — refused with every missing condition and its
  fix — and undone step by step if it fails part way. `kanbanr release promote <V> --plan [--fetch]`
  prints the plan; after a promotion kanbanr says what is next. The Releases page shows one button
  per release, named for its next step ("Cut v0.3.0"), with what it does and the cut's preview
  beside it; no second confirmation. A new read, `GET /api/projects/{project}/releases/{version}/plan`.
  kanbanr still never pushes. Use one kanbanr version per board: an older one ignores the gates.
- **A release with nothing planned into it is never promoted (FEAT-212).** Every stage refuses it,
  the first included, and the Releases page offers no button; a patch, which carries its parent's
  fixes, still goes. So `release add --branch`, which promoted a release as it was added, is gone:
  a release starts with `release add`, `release plan`, then promoting it to its first stage.

- **The skill says what each sub-agent may do (FEAT-215).** When Claude hands work to a sub-agent,
  the skill gives each role fixed boundaries, stated in the brief word for word: a build agent reads
  everything, records task states and test evidence on its own item, commits only on its item's
  branch and never pushes; a design agent is read-only. Claude keeps the board current as the agents
  work, and takes back every question.
- **The Workflow page shows the cadence, the git model and every guard rail (FEAT-213).** Below
  the stages: the sprint length and the running sprint; how often releases are cut, their stages
  with the cut marked, and each unshipped release at its stage; the git model in words (main, the
  line of integration, where items branch from, where production moves, protected branches, what
  kanbanr merges, and that pushing is yours), with what `git doctor` finds as a warning; and every
  guard rail: the method's parts, the commit rules and hooks, diagram strictness, coverage rules
  and the board's push policy. Each line names the command that changes it; the page stays
  read-only. A new internal read, `GET /api/projects/{project}/guards`, gives the guard rails in
  one answer. A monitor started in the project folder now answers the git model and git doctor
  from that repository; started elsewhere, the page shows the model from the cadence alone.

## [0.2.1] - 2026-10-21

### Added

- **`mermaid-lint` on crates.io (FEAT-200).** The diagram lint kanbanr runs on every write, as a
  standalone library with no dependencies: it finds the Mermaid diagrams in Markdown and reports
  each mistake Pele or Mermaid would reject, with its line and rule, and flags no diagram Pele
  draws. The release workflow publishes it beside `ears-classifier`.

### Fixed

- **A diagram opened from the book draws in its theme (FEAT-209).** The open-in-a-new-tab copy
  removed the SVG's style attribute, where Pele keeps the diagram's colour variables, so every
  shape drew black and the labels vanished, on a white page. It now keeps them, and the tab takes
  the diagram's own background and text colour.
- **The release's install check reads a relative bundle path (FEAT-210).** Since FEAT-178 the
  monitor's `index.html` names `./assets/…`; `scripts/verify-install.sh` and `.ps1` looked only for
  `/assets/…`, so 0.2.0's install checks failed though the binary was right.

## [0.2.0] - 2026-10-21

### Added

- **One method for every process, in the skill and the setup interview (FEAT-194).** The skill
  states the method once, by stage role rather than by stage name: the build-ready design and its
  hand-off tasks, `affects_docs` and live links at the design role; the item branch from the line
  of integration at the build role; the docs fold-in and the merge at the integrate role; release
  stages, the cut and patches at the release role; carry-over; who merges and who pushes for each
  cadence; and the milestone compliance review. Personal instruction files that restate it are no
  longer needed. Setup now asks, for every process, whether to work in sprints and releases
  (`where --json` names the question, after the process), and shows the git model that follows
  before the plan applies it: `kanbanr git model --sprints on|off --releases on|off` previews a
  cadence's model, needing no board, and `git model --json` now also gives `line`, `branch_from`,
  `production_at`, `kanbanr_merges` and `pushes`, the same for the preview and the applied model.
  [The method by stage role](https://kanbanr.startr.trade/using/the-method.html#the-method-by-stage-role).
- **Architecture coverage rules keep the cross-cutting views whole (FEAT-197).** A project can say
  what its views must reference — every item at Design or later in the Zachman matrix, every
  accepted ADR somewhere under `architecture/`, every component doc in the catalog — and kanbanr
  checks it whenever the board changes: adding, editing, defining or moving an item, accepting an
  ADR, writing or deleting a doc, closing a sprint, and cutting or promoting a release each print
  the rules the board now fails (`coverage: [zachman] FEAT-012 is not referenced from
  architecture/zachman.md — add a link to it there`), record a `coverage_gap` event, and carry them
  as `coverage_warnings` under `--json`. `kanbanr config coverage` sets, shows and clears the
  rules; `kanbanr doctor` lists every uncovered rule. A gate can require the new `docs_cover`
  check, judged as if the item were already in the stage it enters and narrowable to rule ids, and
  can name `affects_docs` that every item entering the stage must list — added by the move, so
  `docs_updated` checks the views too. With no rules configured, nothing changes.
- **Mermaid diagrams are checked when they are written (FEAT-200).** Every ```` ```mermaid ````
  block in a spec or a markdown doc is linted on `feature add`/`edit`, `doc add` and `batch`, and
  each problem is printed with its file, diagram number, line and rule — a `;` that cuts a sequence
  message short, punctuation in an unquoted flowchart label, `end` used as an id, a block never
  closed. The write still succeeds; `kanbanr config diagrams --strict on` makes a project refuse it
  instead. `kanbanr doctor` lists every diagram problem on the board, and a gate can require the
  new `diagrams_valid` check, judged when the item moves. The **Review** page parses every diagram
  an item's spec and its `affects_docs` carry with Pele and keeps Approve disabled until all of
  them parse; a doc that has a broken diagram shows its source with the error and its line. The
  lint flags only what Pele rejects, and is its own dependency-free crate, `mermaid-lint`.
- **Diagrams drawn by Pele, in the colours of the theme you read in (FEAT-203).** The book and the
  monitor draw ```` ```mermaid ```` blocks with [Pele](https://pele.run) 1.7.0 instead of Mermaid. A
  diagram takes its colours from the current theme — each of the book's five, and the monitor's
  light and dark — and follows a theme switch without a reload. The book no longer needs the
  `mdbook-mermaid` preprocessor, and loads one 680 kB script instead of Mermaid's 2.5 MB; the
  monitor loads Pele only on a page that has a diagram.
  `check:docs` draws every diagram with the same Pele.
- **A versioned read API, described in OpenAPI 3.1 (FEAT-177).** The daemon's public read routes —
  the ones the monitor uses, plus the obvious reads — are now version 1 of a documented contract
  for integrators and tools built on the board. `kanbanr serve` serves the description at
  `GET /api/openapi.json`; the [HTTP API](https://kanbanr.startr.trade/reference/http-api.html)
  page lists the public routes, the internal ones, errors, live updates and versioning, and
  includes the document. It is generated from the Rust response types, a contract test checks
  every public route against it, and the monitor's types are checked against it too. A breaking
  change to a public route would be published as v2 under `/api/v2/`. Other read routes stay
  served, as internal.
- **Every board explains how to view it (FEAT-201).** A board's `README.md` says what the repository
  is, lists its projects, and walks a reader from nothing to the board: install kanbanr, clone,
  `kanbanr serve --data-dir <clone>`, open the page. It is written with the board's first project
  and kept current as projects change; text outside its markers is never touched. `kanbanr readme`
  writes it on an existing board, and `kanbanr doctor` reminds you until then.
- **Release actions in the monitor (FEAT-185).** With releases on, the review queue asks which
  planned release an item belongs to once its next stage is the end (or a stage that asks for
  `in_release`) and it is in none. The Review page offers one button per planned release and
  **New release…**; `kanbanr review --pending` lists the matching `kanbanr release plan` command,
  and the skill has Claude ask the same question. The Releases page shows each release's stage and
  its history, and a **Promote to \<next stage\>** button, which asks for confirmation before the
  production cut, listing exactly what ships and what carries over (tag, and main fast-forwarded). Both use the same operations as the CLI, through the
  writes-enabled monitor.
- **The monitor as a standalone static bundle (FEAT-178).** Each release attaches
  `kanbanr-monitor-<tag>.tar.gz`, the monitor the binary embeds, for collaborators and reviewers to
  view a board from any static web host without running kanbanr. Unpack it, set `apiBase` in its
  `config.json` to a daemon's read API, and serve the folder. The bundle uses hash routing, so it
  needs no rewrite rule, and it is read-only: every decision shows its CLI command instead, and no
  write route is called. The embedded monitor reads the same `config.json` with defaults that keep
  today's behaviour. `kanbanr serve --ui-dir` now serves every file in the folder, so the favicon no
  longer falls back to the index. `make monitor-bundle` packs and checks the bundle locally. See
  [Hosting the monitor elsewhere](https://kanbanr.startr.trade/using/the-monitor.html#hosting-the-monitor-elsewhere).
- **`kanbanr git doctor`: the board and the branches agree (FEAT-191).** It reports integrated items
  whose branch never reached its line, commits on a line for unfinished work, branches that name
  nothing on the board, and release fixes not merged forward. It only reads, and exits 1 on an
  error. With the git model on, `kanbanr doctor` includes these findings.
- **Patch releases (FEAT-184).** `kanbanr release add v1.0.1 --patch-of v1.0.0` makes a patch of a
  cut release: `release/v1.0.1` from the parent's tag, starting at the first stage. Its notes name
  the parent, what the patch adds and what it keeps. At production a patch of an older release is
  tagged without moving main, and its commits the integration branch lacks are listed to merge
  forward. A release with no branch now gets one before any promotion, so a one-stage process and
  a skipped first stage both work.
- **The board makes the merges (FEAT-190).** With the git model on, moving an item into its
  integrate stage merges its branch into its line, with a merge commit naming it; a merge that
  would conflict refuses the move, naming the files, and changes nothing. In the sprints topology,
  `sprint close` fast-forwards main to the sprint and tags it with the sprint's code. Items carried
  into a sprint are brought up to date with its branch when it starts (a merge, never a rebase;
  conflicts are reported and left alone). A fix integrated into a release under test is flagged,
  and `kanbanr git forward <VERSION>` merges it forward into the line. Releases promoted to their
  first stage make the integration line from main when it is not there yet. Ticking an item's last task
  does not complete it when completing would merge its branch: the task write says which move to
  make from the project folder.
- **The git model follows the cadence (FEAT-189).** `kanbanr git model` shows how the code
  repository is laid out: main, the line finished items integrate into (main; `sprint/<SP>`; or an
  `integration` branch), item branches (`feat/`, `fix/` for defects, `spike/`), and the lines that
  take merges only. With `kanbanr config cadence --git-model on`, `start` branches from the line,
  `sprint start` makes the sprint's branch, a release branches from the line its cadence says, and
  the hooks refuse plain commits on a line and merges into one that name no item. Off by default.
  kanbanr's code-repository calls refuse to push.
- **The method, on by default in every built-in process (FEAT-193).** Design before build: the
  build stage asks for the spec's Design section and a `design-review` sign-off. Living docs: the
  integrate stage asks for `docs_updated` and a `docs-folded` sign-off. And `doctor` reports broken
  references. `kanbanr config method` shows each part and where it applies; `--off [part…]` and
  `--on [part…]` choose, and applying or updating a process honours the choice without reporting
  it as drift. Projects that predate it are unchanged until they choose; `doctor` asks once. New
  projects record that they use the built-in `default` process. A gate addressed to a role now adds
  to the built-in rule instead of replacing it. design-control's Verification sign-off is renamed
  `verification-review`, so `design-review` means the pre-build review everywhere. Upgrade every
  machine that shares a board.
- **Living architecture docs (FEAT-180).** An item can name the board docs its design changes,
  in `affects_docs`. A new gate check, `docs_updated`, passes once each has changed since the item
  entered its stage, judged from the board's git history (an uncommitted change counts). Naming the
  docs does not reopen the approval. `feature show` and the monitor list them; `doctor` reports a
  named doc the board does not have, and an item whose next stage asks for `docs_updated` but names
  none. A new chapter, "Living architecture docs", sets out the architecture repository, and the
  skill folds each design into its docs before release.
- **References between specs, docs and decisions are live and checked (FEAT-181).** In the
  monitor, `FEAT-012`, `FEAT-012/R-2`, `MS-004`, `ADR-0005`, `G-1` and doc paths in any spec or doc
  link to their pages, and a link into the monitor no longer reloads it. Only codes with this
  board's prefixes count, and code is never read. `kanbanr doctor` reports a reference to
  something the board does not have: an error for a link, a warning for prose. `kanbanr trace`
  follows these links both ways and takes a doc (`kanbanr trace architecture/data.md`);
  `kanbanr why` adds **Documented in**. The skill now asks for every reference to be written as a
  link.
- **Stage roles (FEAT-188).** A gate can say what its stage is for in any process: `roles:
  [design | build | integrate | release]`. A gate keyed `"@build"` applies to whichever status
  holds that role, so one rule works in every process. Every built-in process declares its roles,
  `process checks` lists them, and the working agreement names them. Boards without roles infer
  build and release from what they already do, and behave exactly as before. A board whose gates
  only name roles, or that addresses a gate to a role, is schema 4. Projects using a built-in
  process will see that process as changed (`kanbanr process diff`); take it with `process update`.
- **Release stages: a release moves through environments, and production is the cut (FEAT-183).**
  A release now has a stage — by default `candidate → test → staging → production`, or the
  project's own list from `kanbanr config cadence --release-stages …` — and every move is recorded
  with who made it and when. `kanbanr release promote <VERSION> [<stage>]` moves it. The first
  stage makes the branch `release/<VERSION>` from the integration branch (`release add --branch`
  does both). The last stage is the cut: it ships the finished items and writes the notes, tags the
  code repository with the version, and fast-forwards the main branch to the release. If main has
  commits the release lacks, or the tree has uncommitted changes, or the tag exists, it refuses and
  changes nothing; if the board step fails afterwards, the tag and main are put back. Moving back a
  stage needs `--reason`; nothing moves back from production. `release cut --tag` is now the same
  as promoting to production. The integration and main branches default to the repository's
  default branch (`--integration-branch`, `--main-branch`). The monitor's daemon promotes with the
  code repository it was started in, when that folder's marker names the project. Nothing is
  pushed. A 0.1.7 binary that rewrites `releases.yaml` drops the new `stage`, `stages` and `branch`
  fields.
- **A sign-off can be withdrawn, and is offered only when it means something (FEAT-182).**
  `kanbanr signoff <CODE> <name> --withdraw --reason "…"`, or **Withdraw** on the item's page, takes
  back a sign-off given in error. The earlier one stays on the record and stops counting. The
  review queue now offers a sign-off only for the stage an item reaches next, not a later stage it
  could skip to, and only once that stage's other requirements are met. `kanbanr unapprove` now
  refuses an empty reason, as the monitor always did. Giving and withdrawing a sign-off are events.
- **A design stage asks for the design itself (FEAT-179).** `spec_sections` is a new gate check: it
  passes when the spec has each named section, at any heading level, with content under it.
  `{spec_sections: [Design, Test plan]}` names the sections; plain `spec_sections` asks for
  `Design`. It appears in `process checks`, the guide's table and the working agreement. The review
  queue and readiness views load spec bodies when a gate reads them. The skill and the processes
  chapter say what a design-stage spec holds. It is written at implementation level, and it ends
  with a task list that a lower-cost subagent can build from without making design decisions. Pair
  the check with `signoffs: [design-review]` to have a person review the design before build.

### Changed

- **A maintained YAML library, and revisions that do not depend on it (FEAT-187). Run
  `kanbanr migrate` once.** Board files are read and written by
  [serde-saphyr](https://crates.io/crates/serde-saphyr), through one module that sets its options,
  instead of the deprecated `serde_yaml`. The content of each file is unchanged; mostly the quoting
  differs, with double quotes where single quotes were used before. The `rev` of an approval, a
  sign-off or a project's process record is now a hash of the record's canonical JSON, not of its
  YAML text, so a YAML writer can no longer lapse an approval. This is schema 5, and every board is
  stamped with it. A board from 0.1.7 or earlier is refused by every command until
  `kanbanr migrate` has run. The migration re-pins each stored revision to the content it was
  given for, read from the board's git history, rewrites every board file, and makes one commit.
  So what was current stays current, and what had lapsed stays lapsed. A revision that history
  cannot vouch for becomes `unverified` and reads as lapsed. The migration counts these, and
  `kanbanr doctor` names each one to give again. An older kanbanr refuses a migrated board.
  Building from source now needs Rust 1.89. See
  [Upgrading a board to schema 5](https://kanbanr.startr.trade/releases/schema-5.html).

- **One copy of every board rule, in core (FEAT-176).** The write recipe, code-repository git,
  commit and branch policy, workflow movement, test evidence, the process library, the issue
  mirror, `check`, and a dozen smaller rules moved from the CLI and the daemon into
  `kanbanr-core`; the front ends now parse arguments, collect facts and print. The CLI no longer
  depends on `serde_yaml`, and `architecture::front_ends_are_thin` keeps it that way. Behaviour is
  unchanged, with three small exceptions: `feature add --found-in` makes one commit instead of
  two, a few daemon write failures answer with the same HTTP status a read gets for the same
  error, and an unreadable saved process file is now reported rather than treated as gone.
- **The daemon's answers say what they are (FEAT-177).** A `GET` under `/api` that no route answers
  is now a `404`, not a `400` "unsupported operation". Mermaid diagrams (`workflow`, `gantt`) and
  the DOT graph are sent as `text/plain` and the project export as `text/markdown`, where they
  were labelled `application/json`.
- **Tests cannot reach a real board (FEAT-195).** For contributors: every process cargo runs in
  `api/` is fenced to the system temporary directory (`KANBANR_BOARD_FENCE`), so a test that
  drifts onto a real board stops before touching it, and `make ci` fails if your board changed
  during the run. Test scratch folders moved out of the build tree.
- **`make ci` lets your verdicts through (FEAT-198).** Approving, ratifying or signing off items
  on the board while `make ci` runs no longer fails its board check; any other change still does.

### Fixed

- **A sign-off that lifts the last hold finishes the item (FEAT-204).** An item whose tasks were all
  done but whose end stage waited for a sign-off stayed in progress after the sign-off was given;
  it now finishes then, through the same gates as ticking the last task.
- **Board cards say plainly what an item needs next (FEAT-205).** A card's next-stage pill read
  "→ In Progress ✓", which looked like the item's status and claimed ready while its tasks or a
  sign-off were still outstanding. A card now says "In Progress needs 2", "waiting for sign-off
  docs-folded", "ready for In Progress" or "ready to complete", and nothing while its tasks are
  open. The readiness route's next stages gain `signoffs`, `tasks_open` and `ends`; `missing`
  keeps its meaning.
- **A cached build no longer ships without the monitor or the skill (FEAT-202).** The build
  scripts found `web/dist` and `skill/kanbanr` through the folder they were compiled in; a build
  cache (sccache) reused one compiled in a deleted worktree, and the binary had neither. They now
  read the folder when they run, and a release build of a full checkout without a built monitor
  fails, naming the fix (`KANBANR_ALLOW_BARE_BUILD=1` builds without it; `make cli` does).
- **The Workflow page shows the method again (FEAT-199).** Its diagram failed ("No such shape") and
  its Stages panel showed no gates on projects with role-addressed gates; both now show the gates
  moves are judged by. A stage asking for `spec_sections` no longer crashes the page.
- **Deleting a project removes its folder for good (FEAT-196).** The delete's own activity entry
  recreated `projects/<id>/` and committed it; a log no longer writes into a project that is gone.
- **The board is found from inside a git worktree (FEAT-192).** A linked worktree inside the
  repository (`.claude/worktrees/w1`) has its own copy of the `.kanbanr` marker, so a relative board
  path pointed nowhere and commands needed `KANBANR_DATA_DIR`. When that path doesn't exist and
  the marker is in a linked worktree, kanbanr now resolves it from the main worktree.

### Security

- **No unmaintained YAML parser, and no advisory exception (FEAT-187).** `serde_yaml` and
  `unsafe-libyaml` are gone from the dependency tree, so `api/deny.toml` no longer lists
  RUSTSEC-2024-0449 as an exception and ignores no advisory. serde-saphyr and its parser forbid
  `unsafe` code.

- **Distrusted emSign intermediates no longer trusted (FEAT-206).** `webpki-roots` goes to 1.0.10
  (RUSTSEC-2026-0381) and `rustls-webpki` to 0.103.16 (RUSTSEC-2026-0382): the certificate checks
  behind kanbanr's self-update and release check could accept a path through intermediates whose
  private keys are now public.
- **rustls advisories; an unmaintained YAML parser recorded (FEAT-186).** rustls goes to 0.23.46
  (RUSTSEC-2026-0346, RUSTSEC-2026-0348). `unsafe-libyaml`, which `serde_yaml` uses to read and
  write every board file, is unmaintained with no safe upgrade (RUSTSEC-2024-0449); it is listed
  as a recorded exception in `api/deny.toml` until the YAML library is replaced (FEAT-187).

## [0.1.7] - 2026-10-07

Your own process, designed with Claude and shared on the board.
[Release notes](https://kanbanr.startr.trade/releases/v0.1.7.html).

### Added

- **Claude designs a process with you (FEAT-171).** At setup, or when you ask to change how you
  work, Claude offers the processes already saved on the board first. For a new one it starts from
  the closest built-in process, asks one question per stage using only the checks kanbanr can
  enforce, and turns anything else into a named sign-off. The plan shows the checked draft's working
  agreement and diagram (`kanbanr process check -` reads a draft from stdin, so this works in plan
  mode). Accepting the plan saves the process, with a description, on the board or in your personal
  library, and applies it. When a saved process changes, `process save` names the projects still on
  an earlier version, and Claude asks about each one. `kanbanr where --json` now lists the questions
  a setup must ask (`ask_the_user`) and git's identity (`git_identity`). The decision is ADR-0013;
  the process file, the board's `processes/` folder and each project's `process` record join the
  1.0 stability policy.
- **Projects are told when their saved process changes, and update when asked (FEAT-170).**
  `kanbanr process status` says which process a project uses and whether it has moved on;
  `process diff` shows what differs; `process update` takes the saved version, and is refused
  while a status it would remove still holds items. `doctor`, the session start and the monitor's
  Workflow page report a newer version, or a workflow edited after it was applied. Nothing is
  applied automatically.
- **Processes are saved by name and reused (FEAT-169).** `kanbanr process save <name>` keeps a
  process on the board, where the team gets it through the board's remote, or with `--personal` in
  `~/.kanbanr/processes`, for carrying it to another board. `process list` and `process show` find
  them, and `config workflow --preset <name>` and `project init --workflow <name>` apply them. A
  name is looked up on the board first, then in your library, then among the built-in ones. The
  version goes up only when the content changes. A project records which process it was given:
  name, library, version and content hash.
- **A process can be checked before it is applied (FEAT-168).** `kanbanr process check <file|name>`
  reports every problem the board would refuse a process for, all at once. That includes any
  status it would empty of the project's items. Then it shows the working agreement and a diagram,
  and changes nothing. It needs no board. `kanbanr process checks` lists what a gate can ask for
  and when each check passes. A misspelt check is now named, with the checks there are, instead of
  "did not match any variant". The board and `process check` share one validator.

### Security

- **KaTeX and rustls advisories (FEAT-174).** The monitor's KaTeX, which mermaid brings in for
  maths in diagrams, is pinned to 0.19.0 (GHSA-238p-pmpm-9mq7), since no mermaid release accepts
  the fixed version yet; diagrams with maths still render. The screenshot tool's rustls goes to
  0.23.45 (GHSA-2mjx-qc3c-rqvc); the kanbanr binary already had it.

### Changed

- **Setup works where git has no identity, and stops at its first failure (FEAT-173).** The
  setup's initial commit failed on a machine with no git user.name or email, and the setup carried
  on. Setup now asks whether to give the repository the identity you gave for the board (set for
  that repository only, never globally); if you say no, the first commit still uses it for that one
  commit. A failed setup step stops the rest.
- **The release looks for the monitor instead of weighing the binary (FEAT-172).** The check that
  the web monitor is embedded and compressed bracketed the binary between 12 and 20 MB. Code growth
  made both bounds wrong: a binary with no monitor is now about 19 MB, and new code alone went over
  20 MB with the assets compressed. It now checks that every monitor file is named in the binary,
  and that the largest script's text is not in it uncompressed.
- **Working with Claude shows what the conversation actually does (FEAT-166).** The chapter now says
  when Claude uses plan mode and when a question, and why, and gives the walkthroughs' outcomes: a
  request spanning two stages, choices asked before the plan, a drafted decision asked at once, a
  review where Change it restored an earlier approval, and a custom process asking *when* where
  TOGAF did not.

## [0.1.6] - 2026-10-05

Timestamps are compared as instants, and the release refuses a commit that has not passed CI.
[Release notes](https://kanbanr.startr.trade/releases/v0.1.6.html).

### Changed

- **The release refuses a commit that has not passed CI (FEAT-163).** v0.1.5 was tagged while CI
  was still running on its commit and was published before CI failed on macOS. The release's tag
  check now asks GitHub for CI's run on the tagged commit before anything is built: it waits while
  the run is in progress, proceeds when it passed, and refuses, naming the run, when it failed or
  never ran.

### Fixed

- **Timestamps were compared as text (FEAT-162).** They are written with trailing zeros of the
  fractional seconds dropped, so within one second `…05.12Z` sorted after `…05.1234Z`. An item
  created in the same second as the charter could be judged older than it and escape its gates;
  retrospectives and the issue mirror made the same comparison. Every comparison now orders by
  instant. CI caught it on macOS, whose clock makes the case common.

## [0.1.5] - 2026-10-04

Scope and decide work without leaving Claude Code: a plan to accept, one question per decision,
and your workflow deciding what is asked. [Release notes](https://kanbanr.startr.trade/releases/v0.1.5.html).

### Added

- **Scope and decide work inside Claude Code (FEAT-159).** Asked for new work, Claude scopes it in
  plan mode, and your acceptance of the plan creates the item and approves exactly that text.
  Waiting decisions are worked in the conversation, one question per item (Approve, Ratify, Sign
  off, Accept or Reject a decision, Change it, Skip), and the session start says when some are
  waiting. What Claude asks is read from your workflow's gates through `kanbanr check --json`, so
  any process, including your own file, drives the conversation. `approve`, `ratify` and `signoff`
  take `--rev`, and refuse if the definition changed after it was shown; the Review page sends it
  too. A new book chapter, *Working with Claude*, walks through it, with a TOGAF example.

### Fixed

- **`kanbanr review --pending` listed items that were not waiting** — ratified and finished ones —
  because it kept its own copy of the rule. It now shows the Review page's queue, and its `--json`
  carries each item's verdict state, needed sign-offs and `rev`.
- **The container image shipped Debian packages with published fixes, and an aging base (FEAT-161).**
  The release's pre-push scan refused CVE-2026-103111 in `libpcre2-8-0`: Debian had fixed it, but
  the bookworm base image had not been rebuilt. The image now builds and runs on Debian 13 "trixie",
  the current stable release (bookworm is oldstable, with LTS support only), and applies Debian's
  security updates when it is built. The downloadable binaries are unchanged and still run on
  bookworm and newer.

## [0.1.4] - 2026-10-03

Completed now means proven however an item finishes, and the installers can put the VS Code
extension into your editor. [Release notes](https://kanbanr.startr.trade/releases/v0.1.4.html).

### Added

- **The installers can install the VS Code extension too (FEAT-158).** `install.sh --vscode`
  (`$env:KANBANR_VSCODE = 1` on Windows) also installs the release's extension into every editor
  found — VS Code, VSCodium, Cursor, Windsurf — or `--vscode=codium` into one; without the option
  nothing touches an editor. The work is done by a new `kanbanr editor install`, which downloads
  the `.vsix` of the running version over https, checks it against `SHA256SUMS` and installs it;
  `self-update` keeps it in step wherever it is installed. The installation chapter now covers
  every way to install the extension, Open VSX included.

### Fixed

- **Ticking an item's last task completed it with its requirements unproven (FEAT-156).** On a
  workflow with no gates, auto-completion checked no evidence, though `kanbanr finish` refused the
  same move — and a batch that ticked the last task and then added open ones completed the item
  between its operations. Auto-completion now asks what `finish` asks of a defined item (every
  requirement proven by a green test) and says what is missing; a batch is judged once, after its
  last operation.

## [0.1.3] - 2026-10-02

Architecture decisions get a verdict, every release gets notes, and the release's installer check
runs correctly on every platform. [Release notes](https://kanbanr.startr.trade/releases/v0.1.3.html).

### Added

- **Accept or reject an architecture decision (FEAT-153).** A decision drafted as `proposed` had no
  way to be agreed except editing its file. `kanbanr adr accept` and `adr reject --reason` record
  the verdict, the decider and the date on the decision, and the Review page lists proposed
  decisions beside the definitions waiting for approval, with Accept and Reject. Accepting is
  refused while a section is unanswered; a rejection keeps its reason; the verdict appears in the
  activity log.

- **Release notes for every release (FEAT-154).** Each release has a notes page in the docs —
  highlights, what is new, changed and fixed, known limits, upgrade notes — and the same text opens
  its GitHub release page. A tag without notes is refused before anything is built. Notes are
  written back to 0.1.0.

### Fixed

- **The release's installer check failed on every platform, though every install worked
  (FEAT-155).** v0.1.2 installed and named its version and commit on Debian, Ubuntu, macOS and
  Windows; the check then ran `kanbanr init` in the repository checkout, whose `.kanbanr` marker
  made init refuse. The check now runs from a folder of its own, and `make ci` starts it from the
  repository root as the release does.

## [0.1.2] - 2026-10-02

**Features are frozen until 1.0.** The 0.1.x releases now take fixes, documentation, and the work
that makes the 1.0 promise checkable — no new features. What 1.0 will keep compatible is set out in
[Stability](https://kanbanr.startr.trade/project/stability.html).

### Added

- **The VS Code extension ships with every release (FEAT-152).** Each release attaches
  `kanbanr-vscode-<version>.vsix`, built from the tag, at the program's version and in
  `SHA256SUMS` — `code --install-extension` installs it. The release also publishes it to
  [Open VSX](https://open-vsx.org), for VSCodium, Cursor and Windsurf, once the repository enables
  it. CI packages the extension on every push and refuses a version that has drifted from the
  workspace's.
- **What 1.0 keeps compatible is written down (FEAT-148).** A new chapter,
  [Stability](https://kanbanr.startr.trade/project/stability.html), lists what stays stable from
  1.0 until 2.0 — the board format and `config.yaml`, the `.kanbanr` marker, CLI commands, flags,
  exit status and `--json`, the monitor's `/api/…`, the commit trailer and hooks — what is not
  covered, and how anything stable is deprecated before it is removed. Until 1.0 the feature set
  is frozen.

### Fixed

- **An older kanbanr no longer deletes fields a newer one wrote (FEAT-151).** Rewriting an item, a
  milestone, the project config or the charter dropped every key the running version did not
  know — so once a later version adds a field, an older binary sharing the board would have erased
  it on its next move or edit. Unknown keys are now kept and written back unchanged, nested ones
  (in a requirement, a task) included.
- **The VS Code extension packages (FEAT-014).** `vsce package` refused it — no repository, and
  a README link that only resolved inside this repository. It now names the repository and the
  docs site, carries its licence (MIT OR Apache-2.0), and installs and runs from the packaged
  `.vsix` in a clean VS Code.

### Changed

- **The release proves its installers on every system it publishes for (FEAT-149).** After a
  release is published, `install.sh` now runs on macOS and `install.ps1` on Windows — run as the
  docs tell a user to, `irm … | iex` included — beside the two Linux containers, and each install
  must name the release and its commit and serve the monitor. The checks live in
  `scripts/verify-install.sh` and its Windows twin, and `make ci` runs the first against the latest
  published release.

## [0.1.1] - 2026-10-02

The container image is the released program.

### Fixed

- **The container image's kanbanr could not say which build it is (FEAT-144).** `kanbanr --version`
  in the GHCR image printed `(unknown, built unknown)`: the image is built without `.git`, and nothing
  handed it the commit. The release now passes the commit and its date in as build arguments, and
  refuses to push an image whose binary does not name them — the check the archives already had.
  `make ci` builds the image the same way and runs the same check.
- **The container image's kanbanr carried no skill (FEAT-145).** The image's build stage copied only
  `api/`, so the program embedded no Claude Code skill and `kanbanr skill install` in the image
  refused — the same version as the archives, but not the same program. The build now copies
  `skill/`, and the check before the push (`scripts/check-image.sh`) also requires the image's
  kanbanr to install the repository's skill, file for file.

## [0.1.0] - 2026-10-01

The first public release.

### Added

#### One install: the program carries its skill (FEAT-141)

The `kanbanr` program embeds the Claude Code skill it matches — SKILL.md, the hook scripts and
their prompt — and `kanbanr skill install | status | uninstall` puts it in `~/.claude/skills/kanbanr`.
The release installers run it when Claude Code is on PATH (`--no-skill` to skip), so installing
kanbanr is one step, and the skill is always the release's, never a branch's. `self-update`
updates a skill kanbanr installed; a folder it did not write — a link to a clone, a plugin's copy —
is left alone. In a tracked project without the program, the session-start hook says how to
install it, and the setup interview checks for it first.

#### The kanbanr mark, and screenshots of the monitor as it is (FEAT-133)

kanbanr has a mark — a `k` whose stem is a kanban column and whose arms are the thread the work
runs along — in the startr.trade palette, with light and dark lockups, a favicon, an app icon and a
social preview in `assets/brand/`. The monitor's header, its favicon, the docs site, the VS Code
extension and the README use it. Every screenshot is retaken, and `make screenshots` now also builds
two demo boards — a portfolio, and a Scrum shop (`tools/demo/cadence.sh`) — to show the sprint
header with its burndown, the Releases page and the Gantt with sprints, which kanbanr's own board
does not use.

#### kanbanr's own board is public, and the code points at it (FEAT-136)

The board kanbanr is developed on is published at `startr-trade/kanbanr-board`, its history
sanitised first. The README gains "Developed with kanbanr" — the charter, an item's definition and
tests, the decisions, retros and lessons, commit trailers and `kanbanr why` — and the contributing
chapter shows how to read the board. A committed `.kanbanr` points at `../kanbanr-board`, so a clone
beside the board needs no setup, and `kanbanr claude sync` names the board's published address in
the CLAUDE.md block once the board has a remote.

#### Security scanning in CI, and one CI run per change (FEAT-130)

- **CodeQL** (`codeql.yml`) analyses the Rust, the TypeScript (monitor and VS Code extension) and
  the workflows themselves, on `main`, on pull requests and weekly.
- **Trivy** (`trivy.yml`) scans dependencies, committed secrets and the Dockerfile; `release.yml`
  scans the image before pushing it and stops on a fixable HIGH or CRITICAL finding.
- **Supply chain**: ci.yml's `supply-chain` job runs `cargo deny` (licence allowlist in
  `api/deny.toml`, sources, advisories), `cargo audit` and `npm audit --omit=dev`, and fails on a
  finding. A suppression needs a reason and an expiry (`.trivyignore.yaml`), checked in CI.
- Code-scanning uploads are skipped while the repository is private, rather than failing.
- Every action is pinned to a commit SHA of a Node 24 release (Node 20 actions are deprecated),
  runners name their image (`ubuntu-24.04`, `macos-15`, `windows-2025`) rather than `-latest`, and
  CI runs once per change — on a push to `main` or a pull request — cancelling superseded runs.
- Locally: `make audit`, `make scan-deps`, `make scan-image`, `make codeql`; `make ci` includes the
  audit and the Trivy scans.

#### `make ci`: every CI check, locally, before a push (FEAT-131)

`make ci` copies the tracked tree to a clean folder and runs every CI check that can run off
GitHub: actionlint over the workflows, a check that every action they use exists, and each
workflow step's own script read from the workflow file (web, Rust, installers, docs, the release
build and packaging, the Docker image). Every script step of every workflow must be classified as
run locally or GitHub-only, so a new CI check cannot go unverified unnoticed, and the run ends by
listing what only GitHub can verify. Its first run found the release workflow naming a retired
macOS runner.

#### Setup is a plan-mode interview, then one approved setup (FEAT-100)

Asking Claude to set up kanbanr in an untracked folder now starts in **plan mode**: board folder
and commit identity, a charter drafted from the repository and marked as a draft, and the process
(default kanban, TOGAF phases or custom, git hooks, remote, mirror, import). Exiting plan mode is
the approval; the whole setup then runs, is saved as a board doc and checked with `doctor` before
any other work starts.

#### Session summaries ship with kanbanr (FEAT-101)

The session-summary hooks (a compaction's summary, the end of a session, and a sweep at the next
start) moved from one checkout's ignored `.claude/` into `skill/kanbanr/hooks/`, and
`kanbanr hooks install` registers them for PostCompact, SessionEnd and SessionStart, as does the
plugin. They act only in folders with a `.kanbanr` marker, need `bash`, `jq` and `python3`, and
are not offered on Windows. A project's own `.claude/commands/create-summary.md` sets the
summary's shape when it has one. `.gitignore` now ignores only the machine-local parts of
`.claude/`.

#### One binary, installed in one line (FEAT-084)

The web monitor is now **compiled into the binary**, gzipped and decompressed once at startup, so
`kanbanr serve` shows it with no `--ui-dir` and nothing to build. An explicit `--ui-dir` still wins
for SPA development, and a build without `web/dist` embeds nothing, succeeds, and **says so** at
startup rather than serving a blank page. The binary grows 12 MB → 13 MB: the assets' compressed
size, asserted from both sides in CI.

`scripts/install.sh` and `install.ps1` install it in one line, verifying the download against the
release's own `SHA256SUMS`. They ship **as release assets**, so the documented one-liner comes from
the release host rather than a CDN of the default branch that could serve a mismatched script.
`GH_TOKEN` lifts the API rate limit, and is sent only to `api.github.com`. `release.yml` then proves
the whole thing: `verify-install` runs the published one-liner in clean Debian and Ubuntu containers
and asserts the monitor is actually served. See `docs/INSTALL.md` and `ADR-0009`.

kanbanr is **not** published to crates.io: a published crate cannot carry built assets without
committing generated files, so the archive and the installer are the supported way to get a
complete binary (ADR-0011). `ears-classifier` is the one published crate.

#### Reasoning, evidence and traceability (MS-006)

A board records *what* is being built; this milestone adds **why it exists, what must be true, and
what proves it** — and refuses to record anything it cannot derive. All of it is opt-in: a project
with no charter behaves exactly as before, and items created before a charter was adopted are never
reported against it.

- **Project charter** (FEAT-046): `charter.yaml` holds the purpose, vision, goals with ids,
  non-goals, stakeholders and constraints. Work items link goals; `kanbanr charter show|set` and a
  Charter tab in the monitor. A goal with no work behind it, and an item serving no goal, are both
  reported.
- **Feature definitions** (FEAT-047): why an item exists, the six Zachman dimensions in a line
  each, requirements in EARS form with the tests that prove them, and a design-doc pointer —
  inline on the item, so an older board still loads byte-identically. `kanbanr feature define
  [--template --kind defect]`.
- **Approval gates** (FEAT-048): `kanbanr review` renders a one-screen decision brief, `approve`
  records agreement pinned to a hash of the definition's *content*, and starting an item without a
  current approval is refused. Editing the definition afterwards **lapses** the approval rather
  than silently keeping it; the override (`--unapproved "<reason>"`) is recorded on the item.
- **EARS and ISO/IEC 25010 checks** (FEAT-049): requirements are classified into the five EARS
  patterns (never rejected), quality tags canonicalised against the nine 2023 characteristics, and
  `doctor` reports unsupported claims — a measured scenario whose measure names no test, a quality
  tag with no scenario, a blank dimension.
- **Surfacing and search** (FEAT-050): definitions render in `feature show`, `query --goal/--gap`
  searches them, and the monitor shows the definition grid, requirements with their evidence, and
  gap chips.
- **TDD test states** (FEAT-051): each requirement carries its tests through planned → red → green
  with the revision they were observed at; `kanbanr check` reports what an item has not said and
  cannot yet show. Optional TOGAF phase preset for the workflow.
- **Measurement** (FEAT-053): every status change appends to the item's history; a defect record
  whose *escaped* flag is derived (it escaped if the work that introduced it was already called
  done); a PostToolUse hook that reads real test output and records which tracked tests passed,
  stamped with the revision; `kanbanr report --since` for throughput, cycle time, rework, escape
  rate and requirement coverage; `kanbanr tests --write` returns a green whose test no longer
  exists to planned.
- **Wave retrospectives** (FEAT-054): `kanbanr retro <milestone|--since|--label> [--write]` reports
  scope growth split by what items record, self-inflicted defects, cycle time, rework, evidence at
  completion and estimate vs actual, and writes a document whose computed facts and narrative are
  separate sections. Finishing a milestone's last item emits an event; the Stop hook surfaces a
  retro that is due. `kanbanr split-from` records work sliced out of another item.
- **Lessons with confidence decay** (FEAT-055): recorded in flight with their evidence, deduplicated
  (saying one again affirms it), decaying unless reaffirmed, contradiction weighted heavier than
  affirmation, and retired rather than deleted below the threshold. Surfaced at session start, per
  item (`kanbanr lessons --for`), and on the Charter tab.
- **SCM traceability** (FEAT-056): one item, one branch, one reference per commit. `kanbanr start`
  branches and moves the item, `kanbanr commit` fills in `Refs: kanbanr:FEAT-046/R-2`, `finish`
  refuses while tasks are open or requirements unproven. `kanbanr git install-hooks` adds commit-msg
  and pre-commit checks that keep any hook already there, and a Claude Code guard answers the same
  rules *before* a commit is attempted. Escapes are explicit: `[no-ref] <why>` stays in git history.
- **Code tied to the why** (FEAT-057): `kanbanr trace` down from a goal, item or requirement —
  ending in the gaps — and `kanbanr why <file>:<line>` up through the annotation or the commit
  trailer to requirement, goal and purpose. Architecture decisions become documents with
  front-matter that joins them to the graph (`adr new|list|supersede|history`), with `Docs:` and
  `ADR:` commit trailers validated like any other reference, and `trace --zachman` reporting the
  columns nothing addresses.

### Added
- **Claude Code hooks set up automatically** (FEAT-044): `kanbanr init` registers the skill's
  SessionStart and Stop hooks in the global Claude Code settings (`$CLAUDE_CONFIG_DIR` or
  `~/.claude`), once per machine (`--no-hooks` to skip). The merge preserves existing keys and
  hooks in order, writes atomically, leaves invalid JSON untouched, repairs registrations whose
  script is gone, and defers to the kanbanr plugin when it is enabled. New
  `kanbanr hooks install | status | uninstall`.
- **GitHub issue mirror** (FEAT-043): `kanbanr mirror enable --repo owner/repo` keeps a project's
  features in step with GitHub issues through `gh`, one way (kanbanr is the source of truth).
  - After every write, changed features are pushed: new feature → issue; title/spec/labels/tasks
    → update; Completed → closed as completed; no-op state → closed as not planned. Change
    detection uses a stable hash of the rendered issue, so unchanged features make no calls, and
    failures never fail the write (`kanbanr mirror sync` catches up; `KANBANR_MIRROR=off` pauses).
  - Refuses public repos without `--allow-public`; existing features are backfilled only with
    `mirror sync --all`.
  - `mirror status` (plan, no calls), `mirror link` (existing issue), `mirror pull` (read-only:
    edits on GitHub since the last sync and new comments), `mirror disable`.
  - Imported GitHub issues keep their `issue` link, so they are updated rather than duplicated.
- **Import existing task trackers** (FEAT-042): at activation the skill offers to import work
  already tracked in `TODO.md`/`ROADMAP.md`, AI-tool plan files (Spec Kit, Kiro), GitHub issues or
  exports, after asking which sources to bring in (open items by default).
  - `feature.add` accepts `source` (provenance: system, ref, revision, url), `original` (preserved
    in the spec under "Imported from") and `issue`; kanbanr stamps `imported_at`, derives a stable
    re-import `key`, and the CLI fills the project commit for file sources. Sources are history,
    not live pointers, so deleted files or rewritten history leave nothing dangling.
  - Re-running an import skips known sources, same-named milestones, and the ops under skipped
    items.
  - `kanbanr batch --dry-run` previews a bundle without writing (no activity entry, no commit).
  - `kanbanr sources [--write]` checks whether file sources still exist and records
    `missing_since`; the monitor labels vanished sources and links mirrored issues.
- **Board next to the project** (FEAT-041): `kanbanr init` asks where to keep the board and
  recommends a sibling of the project's git repo named `<repo>.kanbanr`, or an existing kanbanr
  folder nearby so projects can share one. The choice is recorded in the `.kanbanr` marker
  (`project:` + `data_dir:`, relative to the marker), which is now found by walking up from the
  current directory. New `kanbanr where [--json]` shows the board folder in use. Data dir order:
  `--data-dir` → `$KANBANR_DATA_DIR` → marker `data_dir` → `./data`. Legacy one-line markers and
  `./data` boards keep working. The skill asks the user for the location on activation, and the
  Stop hook finds the board via `kanbanr where`.
- **Project docs default to kanbanr** (FEAT-040): the skill writes every document (requested or
  self-initiated) as a kanbanr doc, and into the project folder only when the user asks.
- **Enterprise-scale coordination (opt-in, milestone MS-005)** — kanbanr scales from a single
  project to a portfolio without losing the git-backed, file-per-entity model:
  - **Cross-project dependencies**: a `depends_on` entry may be qualified `"<project>:<code>"`; a
    portfolio-wide graph resolver validates existence + global acyclicity (FEAT-026).
  - **Derived dependency state**: `ready`/`blocked`/`graph`/`impact` (transitive downstream closure)
    over the dependency DAG, per-project or portfolio-wide, with a "blocked" chip on the board
    (FEAT-027).
  - **Critical path & scheduling**: `start`/`estimate_days` fields, longest-path schedule, and a
    **Mermaid Gantt** view (per-project + cross-project) (FEAT-035).
  - **Portfolio/program hierarchy**: optional `workspace.yaml`, cross-project board, and task-based
    rollups (milestone→project→program→portfolio) (FEAT-030).
  - **Ownership**: `assignee`/`team` fields + by-owner/by-team filters and badges (FEAT-031).
  - **Query**: rich filters (status/milestone/kind/priority/label/owner/due/dep-state) + full-text,
    one project or cross-project (FEAT-032).
  - **Workflow as a state chart**: explicit `terminal_states` + Mermaid `stateDiagram-v2` import /
    export (YAML stays the source of truth) and a web Workflow page (FEAT-039).
  - **`doctor`**: portfolio integrity scan (dangling deps, unknown milestones, schema drift) +
    `schema_version` on project config (FEAT-037).
  - **Scale & safety**: lazy spec loading + a per-project `index.yaml` cache (FEAT-033); a
    cross-process advisory **write lock** (FEAT-029); batch ops load the project once (FEAT-028);
    **debounced git push** + an opt-in single-writer daemon (`serve --allow-writes`) (FEAT-034).
  - **Eventing**: per-project event log + opt-in webhooks, emitting `FeatureMoved`/`Completed` and
    **`DependentReady`** (cross-team handoff) notifications on state change (FEAT-036).
- Dashboard: reverse-chronological ordering + per-page pagination (default 10) (FEAT-038).
- Documentation viewer renders **Mermaid** diagrams (fenced ```mermaid blocks) and **embedded
  images** with per-folder relative resolution (any PNG/SVG asset; PlantUML/Graphviz/D2/Excalidraw
  export to an image and embed).
- Light/dark theme toggle (persisted; honors OS preference) plus mobile-responsive layout and
  accessibility improvements (focus-visible, reduced-motion, ARIA labels).
- VS Code extension scaffold under `editor/vscode/` (thin viewer + command layer over the local
  data folder).
- Packaging as a Claude Code plugin (`.claude-plugin/`) bundling the skill and enforcement hooks,
  with cross-platform (PowerShell) hook variants.
- Open-source scaffolding: dual `LICENSE-MIT`/`LICENSE-APACHE`, `CONTRIBUTING`, `SECURITY`,
  `CODE_OF_CONDUCT`, `THIRD_PARTY` notices, GitHub issue/PR templates, Dependabot, and a release
  workflow.

### Fixed

- **The release reported a correct binary as wrong, and skipped crates.io (FEAT-143).** The installer
  check ran in a container, where steps run under `sh` (dash), and cut the commit to 12 characters
  with a bash-only expansion — so v0.1.0 published correctly and then said its binary did not name
  its commit. The check is POSIX now. `make ci` shellchecks every container-job step as `sh`, and
  fails when a workflow reads a `vars.` setting the repository holds only as a secret, which is how
  the crates.io publish was skipped without a word.
- **A board could not reach GitHub, and its batched push never fired (FEAT-142).** The git library
  was built without its network transports, so `kanbanr sync` to an SSH or HTTPS remote failed with
  "unsupported URL protocol" — and then reported "nothing to sync", because a failed push cleared
  its marker. The batched push counted commits in memory, so the CLI, a new process every command,
  never reached the threshold. Remotes over SSH (agent or `~/.ssh` key) and HTTPS (git's credential
  helper) now work; the count comes from git; a failed push is reported, stays pending and makes
  `sync` fail; the policy is a board setting (`kanbanr remote push-policy`) with `KANBANR_PUSH` as an
  override; and `kanbanr doctor` warns when a board is too far behind its remote.
- **The Releases page counted Done items as unfinished (FEAT-138).** It kept its own copy of the
  "finished" rule and counted only the end status, so a planned scrum release read 0% while items in
  it were Done. The daemon now reports each release's items and finished count by the sprint's rule
  (FEAT-137), and the page shows what it reports.
- **The Claude Code plugin failed validation (FEAT-139).** Its skill path used
  `${CLAUDE_PLUGIN_ROOT}`, which Claude Code expands only in hook commands, so `claude plugin
  validate` failed and the plugin could not load its skill. The path is `./skill/` now, the
  manifests carry no comment keys (the notes are in `.claude-plugin/README.md`), the description no
  longer points at crates.io, the licence reads `MIT OR Apache-2.0`, and `make ci` validates the
  plugin wherever `claude` is installed. The README and the installation chapter now say how to
  install the skill — as a plugin, or from a clone.
- **The monitor rendered board markdown unsanitised (FEAT-140).** CodeQL's first run on the public
  repository flagged a Mermaid diagram inserted as raw HTML; behind it, every spec and board
  document went into the page as `marked` produced it. A shared board's documents are written by
  whoever can push to it, and with `--allow-writes` the page can approve, ratify and sign off, so a
  pushed document could act as the viewer. Markdown and diagrams now pass through DOMPurify, and
  `npm run check:markdown` (in CI) renders a hostile document through the same code.
- **A Scrum sprint burned down nothing until release day (FEAT-137).** The burndown counted an item
  finished only at the workflow's end status, which in the `scrum` preset is Released. A stage's
  gate can now say `done: true`; the `scrum` preset marks Done, its Definition of Done, so items
  burn down as they are done, and a closing sprint no longer carries over work that is Done but not
  yet released.
- **Session summaries were committed with the board (FEAT-135).** A summary is a condensed
  conversation, and it was written as a board document, so it was committed and pushed with
  everything else. Summaries now go to `<board>/.sessions/<project>/`, beside the board, and every
  board ignores `.sessions/`, existing ones from their next write.
- **Dependency advisories in what kanbanr ships (FEAT-132).** The first supply-chain scans found
  a TLS 1.3 handshake flaw in `rustls` (now 0.23.45), an unsound `anyhow` API (now 1.0.104), three
  unsound `git2` APIs (now `git2` 0.21, which also brings a newer libgit2), and advisories in the
  monitor's `dompurify`, `mermaid` and `react-router` (the monitor now uses React Router 7.18).
  The tests' `testcontainers` moved to 0.28, dropping a vulnerable `tokio-tar` and an unmaintained
  crate, and the screenshot tool's lockfile took a fixed `quinn-proto`. The Docker image now runs as
  an unprivileged user and declares a `HEALTHCHECK` against `/healthz`.
- **CI failed on `main` on all three platforms (FEAT-129).** The `rust` job tested a binary with
  no monitor inside, because it never built `web/dist`; it now builds the web app first. The docs
  guard compared a file path it had not resolved against a repository root it had, so on macOS —
  where the temp folder is a symlink — a loose note inside the repository was let through; both are
  now resolved on disk before comparing. And every binary that links libgit2 now also links
  Windows' `advapi32`, which the vendored libgit2 needs and the current MSVC no longer adds itself. With that
  linked, every command then overflowed the 1 MiB stack Windows gives a program's main thread
  (`--version` included, in a debug build); the CLI now runs on a thread with a 16 MiB stack on
  every platform.
  With that, three Windows-only defects surfaced: a `.kanbanr` marker written on Windows stored
  `..\app.kanbanr`, which Linux and macOS cannot read — markers now always use forward slashes —
  and messages named paths in Windows' verbatim form (`\\?\C:\…`), which is now dropped.
  CI's test step now runs with `--no-fail-fast`, so one platform's failures all show in one run
  rather than one test binary at a time.
  The release workflow also named the retired `macos-13` runner for the Intel macOS build, which
  would have left that job waiting for a runner that no longer exists; it now uses `macos-15-intel`.
- **Board commits went out as `kanbanr <kanbanr@local>` (FEAT-128).** A new data repository was
  given that placeholder identity in its own git config and committed with it before
  `init --author/--email` recorded anyone, so every board's first commit was nobody's; a board set
  up without those flags kept committing as nobody, because the placeholder also hid the user's own
  git identity. Now the identity is recorded before the first commit, the user's git identity is
  used when the board has none, and with no identity at all `init` creates nothing and writes are
  refused with the command that fixes it. `doctor` reports a board still carrying the placeholder.
- **The commit guard judged the wrong repository (FEAT-127).** `cd ../other && git commit …` (or
  `git -C ../other commit …`) was judged by the branch and board of the session's folder, so a
  correct commit elsewhere could be refused as "straight to master". The guard now follows the
  command to the repository it commits in and uses that repository's board; a folder without one,
  or a directory only the shell could work out (`cd $X`), is left to that repository's git hooks.
- **The shipped session-start and stop-check hooks were empty (FEAT-102).** A commit on 28 Sep
  replaced both with `exit 0` stubs, so sessions stopped recovering the board and turns stopped
  being nudged to record work, while `hooks status` still reported them healthy. Both are
  restored, and a test now fails if a shipped hook script is a stub.
- **Looking in a folder with no board created one (FEAT-103).** Any read (`whoami`, `board`,
  `doctor` and so on) run with no marker and no `$KANBANR_DATA_DIR` left a stray `./data/`
  behind. Reads now say there is no board and point at `kanbanr init`. Hook commands stay silent
  there, and an existing legacy `./data` board still works.
- **`kanbanr open` suggested `serve --ui-dir web/dist` (FEAT-104).** The monitor has been built
  into the binary since FEAT-084. The hint, the skill and the docs now say `kanbanr serve`.
- **A fresh repository could not make its first commit (FEAT-105).** With no commits, the git
  hooks called the default branch `main` while HEAD was an unborn `master`, then refused the root
  commit. An unborn HEAD is now the default branch, the root commit may land on it, `start`
  refuses until a first commit exists, and `init.defaultBranch` only counts when that branch
  exists.
- **Board columns scrolled inside a 1200px page (FEAT-107).** The board now uses the window's
  width, so a six-status TOGAF board fits. Reading pages keep their 1200px measure.
- **Cadence in the monitor (FEAT-123).** Where a project uses sprints:
  - the board has a sprint selector, defaulting to the active sprint;
  - it shows a header with the goal, dates, days left, done against committed, and capacity;
  - it shows a burndown: one accent line against a dashed ideal, a tooltip on every day, and a
    table view.

  Where it uses releases, a **Releases** tab lists each release's scope, how much is finished, its
  target and its notes. The project Gantt draws sprints as bars and releases as milestones. A
  project that uses neither sees none of it.
- **A gate that didn't name `definition` let an undefined item through (FEAT-125).** The scrum
  Ready gate passed items with no definition at all. A missing definition now fails every check
  that reads it.
- **Scrum and agile, ready to use (FEAT-122).**
  - Two new presets:
    - `scrum`: Backlog → Ready → In Progress → Review → Testing → Done → Released. Ready is the
      Definition of Ready, and work starts only inside the active sprint.
    - `agile`: Plan → Design → Develop → Test → Review → Released.
  - Both switch sprints and releases on, with their defaults. Other presets leave the cadence
    alone, and a workflow file can carry its own.
  - `kanbanr config workflow --write-agreement` writes the working agreement to the board,
    generated from the gates.
  - The setup interview asks for sprint length, first start, capacity, release cadence and first
    version when the chosen process uses sprints.
- **Releases (FEAT-120).** For projects that switch them on: `kanbanr release add | plan | list |
  cut`. A release is planned up front, in `projects/<id>/releases.yaml`, and items carry `release`.
  - `release cut` ships the planned items that are finished. An item whose work is done is moved
    to its end status through that status's gate.
  - It writes release notes from the shipped items' statements and requirements to
    `releases/<version>.md` on the board.
  - Anything that didn't make it is carried to the next planned release, or back to unplanned,
    with the reason. `--tag` also tags the code repository.
  - `feature add --found-in <version>` records feedback against a shipped release.
  - A new `in_release` check lets a gate require an item to be planned into a release.
- **Sprints (FEAT-119).** For projects that switch them on: `kanbanr sprint add | plan | start |
  show | list | close`.
  - A sprint (SP-001) has a goal, dates and a capacity, and lives in `projects/<id>/sprints.yaml`.
    Items carry `sprint`.
  - Planning past capacity warns but still plans.
  - Only one sprint is active at a time.
  - Closing a sprint carries unfinished items to the next sprint or the backlog, and records what
    was carried.
  - `sprint show` gives the burndown, derived day by day from the moves items recorded. Nothing
    is stored for it.
  - `kanbanr report` includes velocity per closed sprint only where sprints are on.
  - `retro --sprint` covers one sprint.
  - A new `in_sprint` check lets a gate require an item to be in the active sprint.
- **Story points and cadence switches (FEAT-121).**
  - Items can carry `points` beside `estimate_days` (`--points` on `feature add` and `feature
    edit`).
  - A project chooses its unit with `kanbanr config cadence --unit points`. A new `estimated`
    check judges estimates in that unit, and a Definition of Ready can require it.
  - Sprints and releases are **off unless switched on** (`kanbanr config cadence --sprints on
    --releases on`), because most projects follow a different rhythm. A project that never
    switches them on carries no cadence at all on disk.
- **Processes are documented, and the decision recorded (FEAT-118).** A new book chapter,
  *Processes: presets, gates and sign-offs*, covers the presets, the gate fields, every check, how
  sign-offs work, how a definition grows stage by stage, a worked PDCA example, and how to write
  your own process file. ADR-0010, *Process is configuration: kanbanr owns the checks, the project
  owns the process*, is on the board. The skill teaches stage-by-stage definitions, and that
  sign-offs belong to the user.
- **Every surface says what the next stage needs (FEAT-117).**
  - `kanbanr check` lists, for each stage an item can move on to, what that stage is for and what
    is still missing.
  - `doctor` is stage-aware on workflows that declare gates. It reports what the next stage asks,
    not what a later stage will ask.
  - The Review page offers **Sign off** buttons for sign-offs a next stage is waiting on.
  - Board cards show the next stage and how much it still lacks.
  - The Workflow page draws the daemon's diagram, gates included, instead of a hand-kept copy of
    the exporter, and lists each stage's requirements.
  - `kanbanr claude sync` writes each stage's purpose into CLAUDE.md, so the agent grows a
    definition one stage at a time.
- **Workflow presets are data, and a project can load its own process (FEAT-116).**
  - Presets are YAML files shipped in the binary:
    - `default`: this board's shape, Planned → In Progress → Completed plus Deferred and Ongoing.
      This is now what a **new** project gets.
    - `scheduled`: the old default, Planned → Scheduled → Completed.
    - `togaf`: the definition grows phase by phase, with the branch at Implementation, a release
      sign-off, and a direct Implementation → Operations edge.
    - `pdca`.
    - `design-control`: modelled on ISO 9001 §8.3, not claimed compliant.
  - `kanbanr config workflow --preset <name>` applies one, and `--preset list` describes them.
    `--from-file` loads an organisation's own process, and `--export` writes a project's workflow,
    gates included.
  - An unknown preset name is refused with the list of known ones. `project init --workflow` used
    to fall back silently.
  - A preset's statuses and gates are replaced in one write.
  - The Mermaid export shows each declared gate as a note.
  - Existing boards keep their own workflow.
- **start, finish and auto-advance follow the workflow (FEAT-115).**
  - `start` goes to the status whose gate makes the branch: Implementation under TOGAF, not the
    phase after Vision. A jump the workflow doesn't allow is refused, naming the stages in between.
    In a folder that isn't a git repository, the item moves without a branch.
  - `finish` ends at a terminal status reachable from where the item is. It used to take the
    first terminal regardless.
  - When every task is done, the item advances to that terminal status only if its gate is met.
    Otherwise it stays and `task state` says why. It no longer depends on a status literally named
    "Completed".
- **Sign-offs (FEAT-114).** `kanbanr signoff <CODE> <name>` records a named agreement a stage can
  require, such as a design review held or a release approved: who, when, in which status, with an
  optional note and doc. A gate lists them as `signoffs: [design-review]`.
  - A sign-off is tied to the definition it covered, so changing the definition lapses it and the
    gate asks again. Earlier sign-offs are kept.
  - Approvals now also record the status they were given in.
  - `feature show` lists each sign-off and says whether it has lapsed.
- **Declarable gates (FEAT-113).** A workflow can say, per status, what an item must show before
  it enters that status. The config's `gates` map takes `purpose`, `requires`, `warns`,
  `enforce: block|warn`, `kinds` and `on_enter`, and a Zachman condition can name only the columns
  a stage needs. Unknown statuses, checks or columns are refused when the workflow is saved.
  - **No existing board changes.** With no gates declared, today's rule is synthesised exactly:
    entering a status that means "working on it" needs a definition and a current approval.
  - **Overrides are recorded.** `--override "<reason>"` (formerly `--unapproved`, which still
    works) passes a blocking gate, and the reason is kept in the move's history.
  - **Schema 3, only when needed.** A board that declares gates is stamped `schema_version: 3`, so
    an older kanbanr refuses it instead of ignoring its guardrails. Boards without gates stay at 2.
  - **Terminal statuses.** A status named "Completed" counts as terminal only where the workflow
    declares no terminal states.
- **"What is this item missing?" has one answer (FEAT-112).** `check`, `finish`, `doctor`,
  `check --file`, `query --gap` and the monitor's board cards now share one readiness engine,
  instead of five copies that had drifted apart. Each surface still asks its own set of checks,
  but a rule means the same thing and reads the same everywhere. Two drifts are corrected: the
  query no longer counts a ratified item as unapproved, and an exempt item has no gaps anywhere.
  New read routes serve the monitor: `…/features/{code}/readiness` and `…/readiness` (per live
  item).
- **Session summaries can keep private topics off the board (FEAT-124).** A private exclusion list,
  kept outside every repository, names terms that must never appear. Transcript messages that
  mention one are dropped before summarising, and summary lines that mention one are removed
  before anything is written.
- **The docs guard refused files outside the repository (FEAT-111).** It blocked Claude Code's
  own plan file in `~/.claude/plans` and suggested an unusable `notes//home/…` board path. It now
  judges only files inside the tracked repository, and suggests a path relative to it.
- **Piping output into `head` printed a panic (FEAT-110).** `kanbanr git status | head -1` ended
  with a stack trace after a command that had succeeded. A closed pipe now ends the command
  quietly with status 141, as it does for `git`.
- **Work finished under a recorded bypass couldn't be ratified from the monitor (FEAT-109).**
  `doctor` was the only place it appeared, and `kanbanr ratify` the only way to agree to it. It now
  heads the Review page with a **Ratify** button, chosen with the same rule `doctor` uses.
- **The commit guard read heredoc bodies as commands (FEAT-108).** A script that only *mentioned*
  `git commit` was refused. Heredoc bodies are now skipped. A real commit on the same line is
  still checked.
- **Setup interview gaps from its first real run (FEAT-106).** The skill now gives the charter's
  exact fields (`statement`, not `outcome`), checks that non-goals are non-goals, plans
  `git init` plus an initial commit for a folder that isn't a repository, and ends by saying how
  to open the monitor.

- **The released Linux binary would not have run on Debian stable** (FEAT-087): a `-gnu` target
  links the build runner's glibc, and the release matrix built on the newest one — so the binaries
  required glibc 2.39 and would have died on bookworm (2.36) with `libc.so.6: version GLIBC_2.39
  not found`. `docker/Dockerfile` already carried a comment describing this exact failure from when
  it bit the image; nothing carried that note to the workflow that makes what people download. The
  Linux legs now build on Ubuntu 22.04 (glibc 2.35), `verify-install` brackets the claimed range,
  and `docs/INSTALL.md` states the floor and quotes the error.
- **An approval named a place, not a person** (FEAT-077): the monitor recorded verdicts as
  `by: "reviewed in the monitor"`, naming the surface the click happened on. FEAT-069 already
  required the record to carry *who*. `/api/meta` now reports the board's commit identity and the
  monitor attributes a verdict to the same name `kanbanr approve` would; a verdict with no named
  approver is refused rather than attributed to `"unknown"`. Approving and withdrawing also emit
  events now — a withdrawal means work already in flight lost its mandate, and the only trace used
  to be inside the item's own file.
- **The review queue asked for agreement on finished work** (FEAT-078): `doctor` and the queue
  answered the same question differently — 2 items against 6, the extras Completed or deliberately
  Deferred. Approving merged work records a signature that changes nothing, and a gate that asks
  for those gets rubber-stamped. Both now read one `graph::is_live_work` gate, and in-flight work
  is asked about first.
- **A test named after a file could not be recorded** (FEAT-079): a test name is one path segment,
  and the CLI's encoder leaves `/` alone — right for a whole path, wrong for a segment. The write
  was refused and the state silently stayed `planned`, so `kanbanr check` called a passing test
  unproven, which reads as the evidence rule being broken rather than the transport.
- **A control that did not look like one** (FEAT-076, FEAT-081): the review queue ran its briefs
  together as one column and its approve action used the label style. Briefs are now collapsible
  cards, and `.btn` has its own raised surface — it had been declared with the *same* background as
  `.chip`, so changing the class satisfied the requirement while the button still read as a tag.
  `npm run check:ui` asserts both the class rule and that the two surfaces differ. See ADR-0008.
- **A published snippet carried a local path** (FEAT-024): `skill/kanbanr/hooks/settings.snippet.json`
  registered its hooks by an absolute path into the author's home directory — one that had not
  existed since the repository moved, so anyone following it registered two hooks that silently did
  nothing. Now a placeholder, leading with `kanbanr hooks install`, which resolves the paths itself.
- **Auto-completion left no transition behind** (FEAT-061): ticking an item's last task completed it
  by assigning the status directly, so cycle time was blind to the normal way items finish and
  reported only on hand-moved ones.
- **The retrospective over-claimed** (FEAT-060, FEAT-063): it counted items planned together as
  scope growth, required evidence to match the current revision in a historical account, demanded
  retrospectives for waves the board never watched, and reported changelog timestamps — which time
  board writes, not work — as cycle time.
- **Report warnings that fired on everything** (FEAT-062): sub-day cycle times printed as `0.0`
  days, and every green recorded before the last commit was listed as stale evidence.
- **A guardrail that matched its own explanation** (FEAT-056): a commit message explaining the
  `[no-ref]` escape was read as taking it, waving through a commit that had a valid reference.
- **A mermaid diagram in DESIGN.md that rendered as nothing** — a `;` inside a sequence-diagram
  message is a statement separator. `npm run check:docs` now parses every diagram in CI with the
  same library the monitor renders them with.
- The Stop hook's record-your-work reminder never reached Claude: it went to stderr with exit 0,
  which Claude Code doesn't pass to the model (FEAT-045). It now answers with a block-once
  `{"decision":"block","reason":…}` only when the board is stale, the project changed since the
  last board update, no reminder was given in this session within the window, and Claude isn't
  already continuing because of a Stop hook.

### Changed
- **The README describes kanbanr as it now is (FEAT-134).** It leads with why kanbanr exists and
  what it gives you — the method, processes and gates, sprints and releases, traceability, the
  monitor, local-first — each linked to its chapter, then the screenshots, a quick start, how kanbanr
  is developed with kanbanr, and how it works. The screenshot gallery moved to the monitor chapter,
  the command reference now lists every command, the architecture chapter covers the readiness
  engine, gates and cadence, and the quick start no longer says hooks are installed machine-wide.
- Relicensed the workspace to **MIT OR Apache-2.0** (was MIT) — the Rust-ecosystem norm.
- **kanbanr is not published to crates.io (FEAT-024, ADR-0011).** It ships only as the GitHub
  release archives, the `install.sh` / `install.ps1` installers and the GHCR image; `kanbanr-cli`,
  `kanbanr-core` and `kanbanr-server` now declare `publish = false`. `ears-classifier` is the one
  published crate. The open-sourcing guide, the release workflow's notes and the VS Code
  extension's install hint no longer point at `cargo install kanbanr`, and `.github/CODEOWNERS`
  asks the `kanbanr-maintainers` team to review every pull request.
- **Releases and the docs site come from `main` only (FEAT-024).** The release workflow refuses a
  version tag whose commit is not on `main`, before anything is built or published, and the docs
  site deploys only from `main` (a manual run elsewhere builds the book without deploying it).
- **No Dependabot version updates (FEAT-024).** `.github/dependabot.yml` is removed: on the first
  push it opened eighteen pull requests, one per major bump across cargo, the web app, the VS Code
  extension and the workflows. Dependencies are updated deliberately, and major upgrades are
  planned as board items.

### Added: the foundation
- One binary `kanbanr`: a local, git-backed CLI **writer** plus `kanbanr serve`, a read-only
  view daemon (localhost, no accounts) over the same folder.
- `kanbanr-core` engine: YAML/markdown store, `dispatch` router, vendored-libgit2 commits +
  optional remote pull/push, per-project activity changelog, markdown/JSON export, validation
  (workflow transitions, milestone + cross-feature dependency DAG cycle detection, task
  auto-complete).
- Feature items with code/specification/status/milestone, persistent todo-lists, and fields for
  kind, priority, due date, labels, and cross-feature dependencies.
- React + Vite read-only monitor: project tiles, kanban board, status/feature/milestone/schedule
  pages, documentation viewer (with image assets), filter/search, filterable activity streams, and
  live SSE updates.
- Claude **skill** + enforcement hooks (SessionStart/Stop) making kanbanr the project's system of
  record.
- Optional Docker image and a two-layer test story (Docker-less integration + a testcontainers
  packaging smoke).

[Unreleased]: https://github.com/startr-trade/kanbanr/compare/v0.9.2...HEAD
[0.9.2]: https://github.com/startr-trade/kanbanr/compare/v0.9.1...v0.9.2
[0.9.1]: https://github.com/startr-trade/kanbanr/compare/v0.9.0...v0.9.1
[0.9.0]: https://github.com/startr-trade/kanbanr/compare/v0.8.0...v0.9.0
[0.8.0]: https://github.com/startr-trade/kanbanr/compare/v0.7.0...v0.8.0
[0.7.0]: https://github.com/startr-trade/kanbanr/compare/v0.6.1...v0.7.0
[0.6.1]: https://github.com/startr-trade/kanbanr/compare/v0.6.0...v0.6.1
[0.6.0]: https://github.com/startr-trade/kanbanr/compare/v0.5.1...v0.6.0
[0.5.1]: https://github.com/startr-trade/kanbanr/compare/v0.5.0...v0.5.1
[0.5.0]: https://github.com/startr-trade/kanbanr/compare/v0.4.0...v0.5.0
[0.4.0]: https://github.com/startr-trade/kanbanr/compare/v0.3.0...v0.4.0
[0.3.0]: https://github.com/startr-trade/kanbanr/compare/v0.2.1...v0.3.0
[0.2.1]: https://github.com/startr-trade/kanbanr/compare/v0.2.0...v0.2.1
[0.2.0]: https://github.com/startr-trade/kanbanr/compare/v0.1.7...v0.2.0
[0.1.7]: https://github.com/startr-trade/kanbanr/compare/v0.1.6...v0.1.7
[0.1.6]: https://github.com/startr-trade/kanbanr/compare/v0.1.5...v0.1.6
[0.1.5]: https://github.com/startr-trade/kanbanr/compare/v0.1.4...v0.1.5
[0.1.4]: https://github.com/startr-trade/kanbanr/compare/v0.1.3...v0.1.4
[0.1.3]: https://github.com/startr-trade/kanbanr/compare/v0.1.2...v0.1.3
[0.1.2]: https://github.com/startr-trade/kanbanr/compare/v0.1.1...v0.1.2
[0.1.1]: https://github.com/startr-trade/kanbanr/compare/v0.1.0...v0.1.1
[0.1.0]: https://github.com/startr-trade/kanbanr/releases/tag/v0.1.0
