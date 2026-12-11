# On-disk layout

## On-disk layout

The board is a git repository **beside** the code repository, not inside it — `<repo>.kanbanr` as
a sibling (FEAT-041). A board inside a checkout is one `git add -A` away from being committed; a
sibling cannot be.

```
<repo>.kanbanr/                         # a git repository (every write is a commit); no accounts/secrets
├── profiles/<name>.yaml                # the board's practice packs (FTR-033), beside processes/
└── projects/
    └── <project>/
        ├── config.yaml                 # statuses, default_state, transitions, displayed/no-op/terminal states, branch_pattern
        ├── activity/                   # the activity changelog, one file per day (FEAT-066)
        │   └── 2026-09-28.yaml          # {time, actor, message, item}, appended in order
        ├── events/                     # the notification event log, one file per day (FEAT-036, FEAT-066)
        │   └── 2026-09-28.yaml
        ├── tasklog/                    # every task state change, one file per day, never trimmed (FTR-061)
        │   └── 2026-11-17.yaml          # {at, item, todo, task, from, to, tokens?, cost_usd?, model?, build?}
        ├── gates/                      # recorded gate results, a new file per run, never rewritten (FTR-002)
        │   └── <name>/20261112T100000Z-<sha7>.yaml
        ├── prepared/                   # evidence prepared for a decision, each file written once (FTR-034)
        │   ├── <id>.yaml
        │   └── <id>.resolved.yaml
        ├── planning/                   # the person's planning decisions, each file written once (FTR-049)
        │   ├── PD-<n>.yaml              # {id, action, target, items, by, origin, at, note?}
        │   └── PD-<n>.outcome.yaml      # {decision, outcome: carried|declined, by, origin, at, reason?, nearest?}
        ├── manual/                     # manual test results, one file per result, written once (DEF-040)
        │   └── <time>-<CODE>-<R-n>.yaml
        ├── timings/                    # each captured run's test durations, one file per run, written once (FTR-058)
        │   └── <time>-<sha7>.yaml       # {at, rev, tests: [{code, requirement, test, ms}]}; a last duration is derived on read
        ├── measures/                   # the release flow measures O1–O9 (FTR-127)
        │   ├── config.yaml              # how the pipeline is read, and the targets per release (`kanbanr config measures`)
        │   └── <version>/<time>.yaml    # one derivation, written once: window, record digests, outcomes, notes; the newest is shown
        ├── pins/<CODE>/<rev>.md        # a spec as a design sign-off saw it, written once (FTR-023)
        ├── charter.yaml                # purpose, goals, non-goals, stakeholders, adopted_at (FEAT-046)
        ├── onboarding.yaml             # the onboarding import's parts and when it was closed (FTR-131)
        ├── baseline.yaml               # the engineering baseline: packs followed, areas, entries, revisions (FTR-033)
        ├── packs/<name>.yaml           # the applied copy of each practice pack the project follows (FTR-033)
        ├── facts.yaml                  # the project's facts: languages, runtimes, production, parts, data (FTR-005)
        ├── catalog.yaml                # the content catalog: what the project must document, row by row (FTR-005)
        ├── system-baseline.yaml        # the system rows pinned, and each acceptance of them, append-only (FTR-006)
        ├── lessons.yaml                # what was learned, with decaying confidence (FEAT-055)
        ├── mirror.yaml                 # GitHub issue mirror config, when enabled (FEAT-043)
        ├── scopes.yaml                 # agent scopes, oldest first, never trimmed (FEAT-214)
        ├── index.yaml                  # derived cache of item metadata, rebuildable (FEAT-033)
        ├── features/                   # every item, filed under its status (FEAT-071)
        │   └── <Status>/                # e.g. Planned/  In Progress/  Completed/
        │       ├── FEAT-001.yaml         # item METADATA only — including definition, defect, history
        │       └── features-spec/
        │           └── FEAT-001.md       # the specification markdown
        ├── milestones/MS-001.yaml       # code, name, description, depends_on[]
        └── docs/                        # documentation tree (markdown)
            ├── decisions/               # ADRs: front-matter + prose (FEAT-057)
            ├── retros/                  # wave retrospectives (FEAT-054)
            └── design/
                ├── _folder.yaml         # folder name + short description
                └── overview.md
```

**How a file is written** (DEF-025). kanbanr never edits a board file in place. It writes the new
content to a temporary file in the same folder (`.<name>.<pid>.<n>.tmp`), syncs it, and renames it
over the old file, so a file is always whole: the old content or the new, even if kanbanr is killed
or the disk fills mid-write. An interrupted write can leave its `.tmp` file behind. The board's
`.gitignore` ignores `*.tmp`, nothing reads it as board data, and `kanbanr doctor` warns about one
older than an hour; it is safe to delete. A file's permissions are kept, and a symbolic link is
written through.

**Item codes** (FEAT-217). An item's file is named by its code. Where the project maps kinds to
prefixes (`codes:` in `config.yaml`, set with `kanbanr config codes`), a new item's code says its
kind — `DEF-001`, `MNT-004`, `FTR-012` — with a counter per prefix; otherwise every code is
`FEAT-<n>`. Both kinds of code live side by side. A code does not change when its item's kind
changes by itself; renaming one is a deliberate act that keeps the old code (see below).

```yaml
codes:
  default: FEAT        # optional; absent = FEAT
  kinds:               # kind (lowercase) -> prefix
    bug: DEF
    defect: DEF
    feature: FTR
```

**Earlier codes: the alias format, version 1** (FTR-056). A rename (`kanbanr feature edit <CODE>
--code <NEW>`, or the bulk `kanbanr feature recode`) keeps the code given up on the item, so
nothing that names it stops resolving. This is the board's data contract with katalogr's index
(ADR-0014); the rules below are what a reader can rely on.

- **Where.** In the item's own file, `projects/<project>/features/<Status>/<CODE>.yaml`, the file
  katalogr's board extractor already reads `code` from. It is a top-level key, `aliases`, written
  directly after `code`.
- **Type.** A YAML sequence of strings. When the key is absent or the list is empty, the item has no
  earlier code.
- **Each entry** is an earlier code of this item, in the same project, matching
  `^[A-Z][A-Z0-9]*-[0-9]+$` (the shape of `code`). Entries are listed in the order the codes were
  given up, oldest first.
- **Rules.**
  1. *A code names one item for ever.* Within a project, every item's `code` and every entry of every
     item's `aliases` are distinct.
  2. *Nothing is removed.* An item's set of codes (`code` plus `aliases`) only grows. Renaming back
     to an earlier code moves that code out of `aliases` into `code`, and puts the code given up
     into `aliases`.
  3. *A reference to an alias means the item that carries it:* `kanbanr:<ALIAS>`,
     `kanbanr:<ALIAS>/R-n`, `kanbanr:<ALIAS>/TL-n/Tn`, `<ALIAS> R-n`, and
     `/p/<project>/feature/<ALIAS>`. Requirement, todo-list and task ids do not change in a rename.
  4. *Scoped to the project.* `<project>:<ALIAS>` in another project's `depends_on`, or in a
     qualified reference, resolves within `<project>`.
  5. *The file is named by the current code.* The spec file is `features-spec/<code>.md`. Nothing
     else in the item file changes meaning.
  6. *`index.yaml`* rows carry the same `aliases` list, as a cache that is rebuilt from the item
     files. Readers should take the item file as the source.
- **Example.**

  ```yaml
  code: DEF-095
  aliases:
  - FEAT-150
  title: The board drops a field
  status: Completed
  ```

  `Refs: kanbanr:FEAT-150/R-1` means `DEF-095/R-1`.
- **Versioning.** An additive key within board schema 5, with no `schema_version` bump (ADR-0012:
  additions in a minor version). A reader that does not know `aliases` sees an earlier code as
  unresolved, as before. A 0.7.0 kanbanr keeps the key when it writes the item back, but its code
  counter does not see aliases, so it could give a retired number again to an item made with an
  explicit `--code`. Put every machine that writes the board on 0.8.0 before a bulk recode.
- **The example board for readers** is `api/crates/kanbanr-core/src/testdata/aliases-v1/`: two
  items, one renamed twice, and `expected.json`, which maps each reference text to the current code
  it means. katalogr's side can test against the same files.

What kanbanr does with an earlier code, as built:
- `Project::feature` and every route, `feature show`, `export`, `kanbanr why` and readiness answer
  to it, and a write addressed by an earlier code acts on the item.
- A rename rewrites the structured references the board owns in the same write: other items'
  `depends_on` and `split_from` (and `<project>:<CODE>` ones in other projects). Spec texts and
  other prose are not rewritten, since that would lapse a sign-off pinned to the text; an earlier
  code in a link or a trailer resolves through the alias.
- Records written once are kept as written (manual and prepared records, activity, events, pins,
  scopes, delegations, release and sprint lists) and count for the item through its earlier codes.
- The code counter skips numbers held as aliases, an explicit `--code` that is anyone's earlier code
  is refused, and `kanbanr doctor` checks the contract (`aliases`).

**Agent scopes** (FEAT-214). `scopes.yaml` holds every scope issued for the project: `id`, `role`
(`design` or `build`), `item`, `operations`, `branch` and `base` (build), `issued_by`, `issued_at`,
`expires_at`, `note`, and once claimed `worktree` (relative to the main worktree, so the board
carries no home paths) and `claimed_at`; a revoked one adds `revoked_at`, `revoked_by` and
`revoked_reason`. Its state (issued, active, expired, revoked) is derived, never stored. The agent's
worktree holds only a pointer, `kanbanr-scope.yaml` with `{scope, project}`, in the worktree's own
git directory (`.git/worktrees/<name>/`): it cannot be committed, survives `git clean`, and goes
with the worktree. A task records when its state last changed (`changed_at`), which agent drift is
measured from.

**What a task records** (FTR-060). Beside `key`, `text`, `state` and `changed_at`, a task may
record, each absent when empty:
- `depends_on`: the tasks it waits on, as written after trimming: `T3` (its own list),
  `TL-002/T3` (another list of its item), `CODE/TL-001/T3` (another item), or
  `project:CODE/TL-001/T3` (another project); duplicates dropped, order kept;
- `writes` and `reads`: the files it writes and only reads, repository-relative and
  `/`-separated, with no `..`, no leading `/` or `./`, and a folder ending in `/`. A task with no
  `writes` has an unknown footprint: it runs alone within its item;
- `estimate_h`: its estimate in agent-hours, more than 0.

The project's `config.yaml` may carry `tasks: {append_only: [...]}`: the files every item appends
to, which never make two tasks conflict (absent, it reads as `["CHANGELOG.md"]`). A build scope in
`scopes.yaml` that covers one task records it as `task` (`TL-001/T3`), and its `branch` is the item
branch with `--tl-001-t3` added. Which scope works a task is read from `scopes.yaml`, never stored
on the task. A kanbanr older than 0.8.0 keeps these keys and writes them back unchanged; it reads
a task scope as covering the whole item, so install 0.8.0 before issuing one.

**Builds** (FTR-062). How agents' builds share the machine is the project's `build:` key in
`config.yaml`, absent until something is set (`kanbanr config build`); every field is optional
and falls back to its default: `slots`, `jobs_per_slot` (5), `reserve_cpus` (2), `reserve_mem_gib`
(6), `max_load` (vCPUs less the reserve), `sccache` (`auto` or `off`), `sccache_port` (derived from
the main checkout's path), `cache_gib` (10), `linker` (`default` or `mold`), `web_cache` (on),
`queue_batch` (4) and `line_check` (a command). A kanbanr older than 0.8.0 keeps the key as it is.
Everything else about builds stays off the board:

```
<machine>/                              # $KANBANR_BUILD_DIR, else $XDG_CACHE_HOME/kanbanr/build,
│                                       # ~/.cache/kanbanr/build (Linux), ~/Library/Caches/kanbanr/build
│                                       # (macOS), %LOCALAPPDATA%\kanbanr\build (Windows)
├── slots/slot-<n>.lock, slot-<n>.json  # a held lock is a busy slot; the .json names its holder
├── queue/<prio>-<arrival-ns>-<pid>.ticket   # a waiting build, locked by its owner (+ .json)
├── web/<key>/dist/                     # a built monitor, kept under its sources' key
└── sccache/<project>-<hash8>/          # the project's compiler cache
<git-common-dir>/kanbanr/               # inside the git directory, never committed
├── builds/<YYYY-MM-DD>.jsonl           # the build log: one row per run (wait, run, exit), never trimmed
├── queue.yaml, queue.lock              # the merge queue and the lock its runner holds
└── queue-logs/<MQ-n>.log               # each batch's check output, named by its first entry
```

**The task log and sprint capacity** (FTR-061). A task's own record keeps only its current `state`
and `changed_at`; `tasklog/` keeps every change, appended in the same write as the task, so the
change and its log entry land in one board commit. An entry is `at` (the `changed_at` written),
`item`, `todo`, `task`, `from` and `to`, and, when the agent reported them on `kanbanr task state`,
`tokens`, `cost_usd`, `model` and `build` (`{runs, red, run_ms, wait_ms}`, the task's rows of the
machine-local build log since it last went in progress). Setting a task to the state it already
has writes no entry. A task's time in progress, its rework (Completed back to an open state), its
build time and its cost are derived from these entries on every read, never stored; a malformed
day file is skipped. A kanbanr older than 0.8.0 ignores the folder (its `doctor` calls it stray,
a warning only).

A sprint in `sprints.yaml` can state its capacity for agent-built work as `lanes` (agents working
at once) and `build_slots` (builds at once), beside or instead of the day or point `capacity`;
both are absent when not set. A sprint also keeps keys it does not know. A kanbanr older than
0.8.0 drops `lanes` and `build_slots` when it rewrites `sprints.yaml` (`sprint edit`, `start`,
`close`), so set them with 0.8.0 installed.

**Where a verdict was taken** (DEF-028). Every approval event and standing approval, every
sign-off entry (given or withdrawn) and every release stage change carries an optional `origin`:
`monitor` for a click on the monitor, `conversation` for a command that ran inside a Claude Code
session (`CLAUDECODE` set), `terminal` for any other, and `delegated`, reserved. The front end
that received the verdict sets it; a value in the request is ignored. A release also records
`shipped_by` and `shipped_origin` when it is cut, and a decision records `decided_origin` in its
front matter beside `deciders` and `decided`. A record with no `origin` was written before this
existed and reads as unknown; it is not back-filled. The value is kept as a string, so an origin an
older kanbanr does not know survives its write. Release stage changes also keep keys they do not
know now; a kanbanr older than 0.6.0 that rewrites `releases.yaml` drops `origin` from them. An
origin is a label for review, not proof of who was at the keyboard.

**Imported history** (FTR-131). The onboarding import records an item, its status moves and a
release under their original dates, in the fields that always hold when something happened:
`created_at` and `updated_at` on the item, `at` on each `history` entry, `shipped_at` on the
release, and `time` on each activity entry, filed under the day of that date. Each of those
entries also carries `recorded_at`, the time of the import; it is present only on imported
entries, so it is also the label that marks one. An imported move has `origin: onboarding`. A
release recorded from history carries `tag` (and `tag_commit` when given) and its `source`, the
same provenance an imported item keeps (`imported_at` the import's time, `key` `"{system}:{ref}"`;
a rerun of the part skips a release whose source key is known), and has no `stage` and no
`stages`. No schema version change: the fields are optional, skipped when empty, and an older
binary keeps them through its unknown-key passthrough.

```yaml
# features/<status>/<code>.yaml, an imported item
created_at: 2026-03-02T09:14:00Z      # original
recorded_at: 2026-12-11T06:30:12Z     # the import
updated_at: 2026-04-20T16:02:00Z      # its last original date
history:
  - {at: 2026-03-05T10:00:00Z, from: Planned, to: In Progress, origin: onboarding, recorded_at: 2026-12-11T06:30:12Z}

# releases.yaml, a release recorded from history
- version: v0.3.0
  state: shipped
  shipped_at: 2026-04-21T08:00:00Z    # original
  recorded_at: 2026-12-11T06:30:12Z
  tag: v0.3.0
  shipped: [FEAT-001]
  source: {system: github, ref: owner/shop@v0.3.0, imported_at: 2026-12-11T06:30:12Z, key: "github:owner/shop@v0.3.0"}

# onboarding.yaml
parts:
  - {at: 2026-12-11T06:30:12Z, by: "Name <email>", origin: terminal, items: 212, moves: 505, releases: 2}
closed_at: 2026-12-11T07:02:40Z       # absent while open
closed_by: "Name <email>"
```

**Side files, not new entities.** `charter.yaml`, `lessons.yaml` and `mirror.yaml` follow one
pattern: absent means "none", empty removes the file, and none of them is part of `Project` — so
`GET /projects/{p}` is unchanged by their presence and an older board loads without them.

**The facts and the catalog** (FTR-005) are side files too, absent by default. Both carry
`schema: 1` and keep keys they do not know. `facts.yaml` holds five lists, each trimmed,
lower-cased, sorted and deduplicated on save, and `set_at`, stamped on save:

```yaml
schema: 1
languages: [rust, typescript]          # vocabulary words, or other:<text>
runtimes: [native, browser]
production: [developer-machine]        # where the built thing runs
parts: [cli, daemon, web-ui, library]
data: [files]
set_at: 2026-11-20T09:12:00Z
```

`catalog.yaml` holds the rows, and the starter version they were taken from:

```yaml
schema: 1
starter: 1
rows:
  - id: context                 # ^[a-z0-9][a-z0-9-]*$, unique
    title: System context
    answers: [what, where]      # what | how | where | when | who | why
    for: [sponsor, architect]   # sponsor | user | architect | builder | operator
    level: system               # system | component | item
    notation: mermaid
    source:
      kind: written             # written (path) | generated (generator) | enforced (test)
      path: architecture/context.md   # a board doc, a folder ending "/", or repo:<path>
    protection: [docs_updated, coverage:catalog]
    when: {production: [server, container]}   # optional; absent = always applies
    # applies: false            # an override, with why
    # why: "a library has no deployment of its own"
```

`system-baseline.yaml` (FTR-006) is absent until `kanbanr catalog baseline init`. It records the
system rows that applied then and every acceptance of their pins, oldest first, never rewritten:

```yaml
schema: 1
initialised_at: 2026-11-20T09:30:00Z
rows: [context, behaviour, components, data-model, decisions]   # the record, not the rule
accepted:
  - at: 2026-11-21T08:02:11Z
    by: <the person>
    origin: monitor              # monitor | terminal
    note: "first baseline, from the setup plan"
    prepared: 20261121T080000Z-system-baseline   # the record confirmed, when one was
    rev: 3f9c…                   # a hash of the pins below
    pins:
      - {row: context,   source: "architecture/context.md", rev: 91ab…}
      - {row: decisions, source: "kanbanr:adr-index",       rev: 77e0…}
      - {row: code-structure, source: "katalogr:structure", rev: ""}   # listed, not pinned
```

A pin's `rev` is a hash of the source's bytes (a doc's file, a folder's sorted paths and hashes, or
a generated view's content); a source that needs katalogr, or an enforced one, has an empty `rev`.
Whether the baseline is awaiting, accepted or changed is derived on every read from the pins and
the sources now, and never written. A definition may also name `affects_views` (catalog row ids,
for a generated row with no doc to link); it does not lapse an approval, and an older kanbanr keeps
it as an unknown key.

What each row's state is (whether it applies, its source present, a stub or missing, its
protections in force) and the gaps are derived on every read and never written to either file.

**Everything else on an item is inline.** `definition`, `defect`, `split_from` and `history` live
in the item's own yaml, because they then ride move/rename/index/flush for free and every consumer
(doctor, export, query, report, trace) wants them anyway. Each new field is optional and
`skip_serializing_if` its empty value, so a board written by an older version **re-serializes byte
for byte** (ADR-0005). Adding one means touching exactly three places — the `FeatureItem` struct,
`meta()` and `from_meta()` — which the compiler enforces.

Changing a feature's status **moves both** its `<Status>/<code>.yaml` and
`<Status>/features-spec/<code>.md` into the new status folder, and appends a transition to the
item's `history[]` — including when ticking the last task auto-completes it, which is how most
items actually finish. All writes are done by the CLI (the single writer). There is **no**
`security.yaml` — kanbanr has no accounts (ADR-0001).
