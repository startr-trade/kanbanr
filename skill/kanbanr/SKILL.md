---
name: kanbanr
description: >-
  The project management system of record for agent-driven development. Use it whenever doing
  ANY work on a project that is tracked with Kanbanr — and adopt it for the whole project the
  moment the user says "start using kanbanr for this project" (or asks to set up / init kanbanr —
  which runs a plan-mode setup interview first), then keep using it for the rest of the project's
  life with no further instruction. Use to: scope work as feature
  items with specs; group them into milestones; plan via the workflow (statuses, allowed
  transitions, displayed/no-op states); create persistent todo-lists with items on a feature and
  mark them Not started / In progress / Completed; move feature items between states; record
  documentation (every doc, requested or self-initiated, goes into Kanbanr docs, NOT the working
  folder, unless the user asks for it in the project folder, e.g. an mdBook/MkDocs site or
  README deliverable); and recover/resume the full project state at the start of a
  session. Drives the
  `kanbanr` CLI, which writes the local data folder directly (git-backed); a read-only web monitor
  views it live.
---

# Kanbanr — the project's system of record

Kanbanr tracks development work as **feature items** (epics with a spec + persistent todo-lists),
grouped into **milestones** (a dependency DAG). The data is durable, git-backed YAML/markdown in a
local folder; a read-only web monitor renders it live.

## Activation: a setup interview in plan mode, then one approved setup

When the user asks to **set up kanbanr**, **init kanbanr**, or **"start using kanbanr for this
project"** (or anything equivalent):

0. **Check the program is installed** (`kanbanr --version`). The skill is instructions; the
   `kanbanr` program does the work. If it is missing, stop and tell the user it installs with
   `curl -fsSL https://github.com/startr-trade/kanbanr/releases/latest/download/install.sh | sh`
   (Windows: `irm https://github.com/startr-trade/kanbanr/releases/latest/download/install.ps1 | iex`)
   — nothing below can run without it.
1. **Check whether it's already set up.** Run `kanbanr where --json`. If `source` is `marker` and
   `exists` is true, the project is already tracked: skip the interview, recover the board (see
   "Recover & resume") and carry on. Everything below is for a folder that is not yet tracked.
2. **Enter plan mode before anything writes** (plan mode is for setup and for designing the process, only: never for a routine move or a new item, and **never while a sub-agent is running**, because entering it pauses the agent; if one is running, use a question, or wait until it reports) (the `EnterPlanMode` tool). Setting up is the first
   decision of the project, and the rule for every other decision applies to it too: nothing gets
   built before its reasoning is agreed. Set the user's original request aside until setup is
   done — it is picked up again at step 5.
3. **Run the interview.** Read what you can first (`kanbanr where --json`, `git config user.name`,
   `git config user.email`, `git remote -v`, the README and manifests, any tracker files), then ask
   only what that cannot answer, a few questions at a time with AskUserQuestion. **Every entry in
   `ask_the_user` from `kanbanr where --json` is asked, always**: the board's place, the process,
   its cadence (sprints, releases), whether the project has CI (only with releases on), the
   commit identity (once, when git has none), the charter (once), the project's facts (once),
   the engineering baseline and the catalog. Each
   usually has an obvious answer; recommend it as the first option, and let the user give it. Never
   write one of these into the plan as decided. **Ask them in order, each after the answer it
   depends on**: the process question only once the board is chosen (its options are that board's
   saved processes first), and the cadence question only once the process is chosen (it recommends
   the process's own setting). The name and description are not asked: read `suggested_name` and
   `suggested_description` from `kanbanr where --json` and ask only if they are null or unclear.
   Collect these: (a) board, process and cadence; (b) the identity, once; (c) the charter,
   once; (d) the project's facts, once; (e) the engineering baseline; (f) the catalog.

   **a. Board**
   - *Where the board lives.* It is its own git repo and should sit **outside** the project folder,
     so it never nests inside the project's repo. Options from `kanbanr where --json`:
     `suggested_data_dir` (a new `<repo>.kanbanr` beside the repo; recommended, list it first),
     each of `existing_data_dirs` (share a board with other projects: needed for portfolio views,
     cross-project dependencies and the cross-project Gantt), or a path the user types. Never pick
     silently; if the folder is inside a git repo (`suggested_inside_git_repo`), say so.
   - *Project name and one-line description*: not asked. Use `suggested_name` (the folder's) and
     `suggested_description` (the README's first line, or a manifest's `description`); ask only
     when the description is null or the README is empty.
   - *Code repository*: read `suggested_repository` from `kanbanr where --json`. When it is not
     null, ask once whether the board README may link it (recommended when the repository is
     public), name it without a link (private), or leave it out. A public board never links a
     private repository.

   **b. Identity, once.** One question for the board and the repository both: name and email,
   defaulted from `git config`, else the board's author. It is asked when git has none here;
   when git already has an identity, use it and do not ask. Every board change is committed as
   this identity, and it is also set for this repository (`git config user.name "<name>"` and
   `git config user.email "<email>"`, run in the project folder; never `--global`). Offer **Yes
   (Recommended)**, or **another name/email**; **No** leaves git alone, and then the initial commit
   passes the identity for that one commit (`git -c user.name="<name>" -c user.email="<email>"
   commit …`) and the plan tells the user to set their own before committing again.

   **c. Charter**: why the project exists, which every item will link to. **One confirmation for
   the whole charter**, not one question per goal or field.
   - Draft it from what the repository already says (the README, manifests, existing docs), and
     show the whole draft, marked **as a draft**, in the plan. Ask one question: confirm, or say
     what to change. Exiting plan mode on the plan is the approval of the draft; nothing is adopted
     before it. The file
     `kanbanr charter set` takes has exactly these fields. A goal's text is `statement`, not
     `outcome`:

     ```yaml
     purpose: One paragraph on why the project exists.
     vision: One line (optional).
     goals:
       - id: G-0                      # optional; blank ids are assigned on save
         statement: The system stays operable and maintainable
         measure: How you would know it happened
     non_goals: [Things the project will deliberately NOT do]
     stakeholders:
       - {name: Solo developer, role: Maintainer, interest: What they need from it}
     constraints: [Rules every piece of work must respect]
     ```
   - Check that each non-goal reads as something the project will **not** do. Users often list
     aims such as "flexible to add languages" under non-goals. Ask before moving one to the goals.
   - Leave anything the repository cannot answer **blank** and ask. Don't invent it. A plausible
     goal nobody agreed to is worse than a missing one, because it looks settled.
   - Suggest a standing `G-0: the system stays operable and maintainable` for maintenance work,
     so chores link to something honest.

   **d. Facts**: what the project is, which decides what it must document (FTR-005). Ask the five
   facts questions **once**, together: its languages, runtimes, where it runs (`production`), its
   parts and its data. Recommend `suggested_facts` from `kanbanr where --json` as the first option
   of each, and offer the words `kanbanr facts vocabulary` lists (`languages`, `runtimes`,
   `production`, `parts`, `data`; anything else is `other:<text>`). The plan runs
   `kanbanr facts set --languages … --runtimes … --production … --parts … --data …`.

   **e. Engineering baseline**: the stack and engineering questions the project answers once
   (FTR-033).
   - In the project folder run `kanbanr profile ask --json`. It lists the setup areas the folder
     does not answer, with a detected answer first and the recommended one otherwise, in dialogs
     of at most four, and the packs the facts suggest. Ask each dialog with AskUserQuestion: each
     option's `why` is its description, the recommended option's reason comes first, and
     **Decide later** and **Explain the options** (`kanbanr profile ask --explain <area>`) are
     always offered. A `multi: true` area is a multi-select.
   - Write the answers to a scratch answers file and rerun `kanbanr profile ask --answers <file>`
     until it lists nothing. **Never answer an area yourself**: a detected answer is still
     confirmed.
   - The plan shows **Packs** (`core`, plus each suggested pack as a yes/no) and the **Draft
     baseline**: one table of area, answer, kind and where it is recorded. Its commands add the
     packs and propose the draft (`kanbanr profile add <pack>` for each,
     `kanbanr baseline propose --answers <file>`). The person accepts it on the Baseline page after
     setup; say so.

   **f. Catalog**: what the project must document, by question and perspective (FTR-005). Show the
   rows of the starter catalog the facts make applicable (`kanbanr catalog init --print`, read
   against the facts) and ask which to drop, each with the reason that goes in `--why`, or which
   starter row to add. The plan runs `kanbanr catalog init`, then
   `kanbanr catalog off <row> --why "…"` for each dropped row and `kanbanr catalog add <row>` for
   each added one, and drafts a source doc for each applying written row from what the repository
   shows. A stub is a listed gap, so the plan says which sources it could not draft. Later,
   `kanbanr catalog on <row>` switches a dropped row back on when the user says it applies again.

   **The system baseline follows the catalog** (FTR-006). After the catalog and its drafted docs,
   the plan runs `kanbanr catalog baseline init`: it pins the system rows that apply, and from then
   on the first item cannot enter the build role until the person has accepted the baseline. The
   plan's last line says so: "the system baseline waits for your acceptance on the Review page
   (`/p/<project>/review?group=system-baseline`)". Once the system docs are written, you
   prepare it (`kanbanr prepare system-baseline --note "…" --source doc:<path>`) and tell the
   person it waits. You never accept it: `kanbanr catalog baseline accept` is the person's.
   A project set up before this opts in with `kanbanr catalog baseline init` (or
   `kanbanr config method --on system-baseline`); until then nothing waits.

   **Process, cadence and the rest**
   - *Saved processes first.* `kanbanr process list --json --data-dir <board>` (with the board
     chosen in **a**; it needs no board otherwise) lists the processes the team saved on the board
     (`"library": "board"`) and the user's own (`"personal"`). In the process question, **those are
     the first options** — board ones, then personal, each with its description and who uses it —
     and the built-in processes come after them. A team's agreed process is usually the answer;
     recommend it when the board has one.
   - *Workflow*: a preset (`kanbanr config workflow --preset list` describes them):
     - **agile** (recommended for a new project): Plan → Design → Develop → Test → Review →
       Released.
     - **togaf**: architecture phases, where the definition grows phase by phase.
     - **scrum**: Backlog → Ready → In Progress → Review → Testing → Done → Released, worked in
       sprints. Ready is the Definition of Ready, and Done is the Definition of Done.
     - **default**: Planned → In Progress → Completed, plus Deferred and Ongoing.
     - **scheduled**: Planned → Scheduled → Completed.
     - **pdca**: Plan → Do → Check → Act.
     - **design-control**: modelled on ISO 9001 §8.3, with sign-offs.

     Recommend **agile** for a new project: it asked the person for the fewest decisions in the
     TOGAF-and-agile walkthrough (`notes/developer-path-togaf-vs-agile.md` on the Kanbanr board).
     Offer TOGAF, Scrum and the rest as the other options, and never drop them. A saved process of
     the board or the person stays the first option when one exists (a team's agreed process wins).

     Or **"our own process"**: design it with the user now — see "Designing a process with the
     user" — and the plan saves it and applies it. An organisation's existing process file is
     loaded the same way: check it with `kanbanr process check`, then save and apply it. The phased
     presets ask for part of the definition at each stage, not all of it up front. For "our own
     process", which stage holds each role (design, build, integrate, release) is part of the
     design.
   - *Cadence*, asked for **every** process, as one question with two parts: "Sprints? Releases?"
     Recommend the chosen process's own setting: on for scrum and agile, off for the rest, which
     most projects need. Ask nothing more about it: no sprint length, start or capacity, no release
     rhythm or version. The defaults apply (14-day sprints, releases on demand; a sprint can be
     edited until it starts). **Setup creates no sprint and no release**: the first is made when the
     user asks for it (see "Starting the first sprint or release"). When releases are on, ask once
     whether the project has CI (Yes or No, default No).

     After the answer, run `kanbanr git model --sprints on|off --releases on|off` with it. It needs
     no board. Show its output verbatim in the follow-up and in the plan: where items branch from
     and merge into, what Kanbanr merges, and that pushing is always the user's. With sprints or
     releases on, setup turns the git model on: the preview says `automation: on`, and Kanbanr
     merges as it shows. Say so in the plan. Turning it off is the user's choice
     (`kanbanr config cadence --git-model off`).
   - *Definitions*: every item carries the Zachman six-dimension definition, EARS requirements
     and tests. That is the method, not an option. Say so, so the user is not surprised by it.
     Say also, without asking, that design before build and the docs fold-in are on by default
     (`kanbanr config method --off` turns them off later).
   - *Decisions*: after the process is chosen, run
     `kanbanr decisions defaults --process <name> --dry-run --json` (it needs no board: the
     proposal is computed from the process alone) and show the proposed mode and delegations in
     the plan under **Decisions**, with "you grant them on the Review page after setup; once you
     grant one, kanbanr offers the Claude Code allow rule that lets the delegated command run in
     auto mode (`kanbanr claude permissions`); nothing is written before that".
   - *Git hooks* in the code repo (`kanbanr git install-hooks`): every commit names its board
     item, and commits on the default branch are refused. Offer them **defaulting to yes**.
   - *No git repository yet?* If the project folder isn't one, say so and plan `git init` plus
     one initial commit (the `.kanbanr` marker, `CLAUDE.md`, a `.gitignore`) **before** the git
     hooks. An item branch needs a commit to branch from, and `kanbanr start` refuses until one
     exists. The first commit lands on the default branch and says `[no-ref] initial commit` in its
     message. The `.gitignore` lists `.claude/settings.json`, `.claude/settings.local.json` and
     `.claude/worktrees/` (where agents' and your own worktrees go).
     `kanbanr hooks install` generates the settings file on each machine with that machine's
     absolute paths, so it's never committed.
   - *A git repository with commits already?* Plan one setup commit on the default branch, after
     `kanbanr claude sync` and the `.gitignore` line:
     `git add .kanbanr CLAUDE.md .gitignore && git commit -m "[no-ref] initial setup"`. The hooks
     and the guard take exactly this commit (only those three files, `[no-ref]` in the message)
     while the marker is not yet committed, so build agents' worktrees, cut from that branch, find
     the board. Never put it on another branch: a branch that names no item is refused. If the
     charter is agreed, or changed, after that commit, `kanbanr claude sync` changes `CLAUDE.md`
     on the default branch again: commit it alone at once,
     `git add CLAUDE.md && git commit -m "[no-ref] refresh the kanbanr block"`. The hooks and the
     guard take that commit while nothing outside the generated blocks changed: Kanbanr's, or any
     other tool's such as Katalogr's (`<!-- <tool>:begin -->` … `<!-- <tool>:end -->`), so another
     tool's sync is committed the same way, alone with a `[no-ref]` reason. Left uncommitted, it
     makes Promote to main refuse the dirty checkout later.
   - *Optional*: a git remote to back the board up to, the GitHub issue mirror (see below; a
     public repo needs an explicit OK), and importing an existing tracker (see "Importing existing
     task trackers": list what you found and ask which to bring in).
4. **Write the setup plan and exit plan mode.** The plan states every answer and the exact
   commands, in order, so approving it approves precisely what will run. Under **Process** it
   lists the stage that holds each role, as `kanbanr process show <name>` prints them; under
   **Branching** it quotes the `kanbanr git model` output from the cadence question; and it says
   the method's gates are on (`kanbanr config method --off` turns them off later):

   ```bash
   kanbanr init <name> --data-dir <board> --author "<name>" --email <email> --description "<…>" [--repository <url>] [--repository-private on]
   kanbanr process save <name> --description "<…>" [--personal] --from-file <scratch>/process.yaml   # a process designed now
   kanbanr config workflow --preset <name>         # a saved, built-in or just-saved process; omit for default
   kanbanr decisions defaults                      # propose the process's default delegations; the user grants them
   kanbanr charter set --file <scratch>/charter.yaml
   kanbanr facts set --languages … --runtimes … --production … --parts … --data …   # the facts answered once
   kanbanr profile add <pack>                      # each pack to follow: core, then each the user said yes to
   kanbanr baseline propose --answers <scratch>/answers.yaml   # the draft baseline; the user accepts it on the Baseline page
   kanbanr catalog init                            # the starter catalog
   kanbanr catalog off <row> --why "…"             # each row the user dropped; `catalog add <row>` for each added
   kanbanr doc add <path> --file <scratch>/<doc>.md   # a drafted source doc for each applying written row
   kanbanr catalog baseline init                   # pin the system rows; the person accepts them on the Review page
   kanbanr hooks status                            # init registered them; install if it did not
   kanbanr claude sync                             # CLAUDE.md block pointing at the charter
   printf '.claude/settings.json\n.claude/settings.local.json\n.claude/worktrees/\n' >> .gitignore
   git config user.name "<name>" && git config user.email "<email>"   # if git had none and the user said Yes
   git init && git add .kanbanr CLAUDE.md .gitignore && git commit -m "[no-ref] initial commit"
                                                   # with -c user.name=… -c user.email=… if they said No
                                                   # these two only if the folder was not a git repo
   git add .kanbanr CLAUDE.md .gitignore && git commit -m "[no-ref] initial setup"   # only if the folder was a git repo with commits
   kanbanr git install-hooks                       # if chosen
   kanbanr config cadence --sprints on|off --releases on|off   # every process: the answer given
   kanbanr config cadence --has-ci on|off          # only when releases are on: the CI answer
   kanbanr config workflow --write-agreement       # the working agreement, generated from the gates
   kanbanr remote add <name> <url>                 # if chosen
   kanbanr mirror enable --repo <owner/repo>       # if chosen
   # import: one `kanbanr batch` of the chosen tracker items, if chosen
   kanbanr doc add setup/<YYYY-MM-DD>-setup.md --file <scratch>/setup-plan.md
   kanbanr doctor && kanbanr board
   ```

   **Exiting plan mode is the approval.** If the user sends changes back instead, revise the plan
   and exit again. Do not start setting up on a partial yes.
5. **Run the approved setup, all of it, before anything else.** Run the commands in the plan's
   order and stop at the first failure — one command per call, or joined with `&&`; never as a
   script that carries on past a failed step: report it, fix it, and rerun from there, rather than
   leaving a half-configured project. Relay what `init` printed. If the Claude Code sandbox blocks
   writes to the board folder, tell the user to allow it (e.g. `sandbox.filesystem.allowWrite`).
   Save the approved plan as the board doc named in it, so the reasons for the setup outlive the
   session. Finish by checking `kanbanr hooks status`, `kanbanr git model`, `kanbanr git status`
   and `kanbanr git doctor` (these two if the hooks were chosen) and `kanbanr doctor`, then show
   the board. `kanbanr git model` must say `automation: on` when sprints or releases are on; if it
   does not, that is a setup fault to fix now. On a new board, doctor's only expected
   warnings are the goals that no item links to yet. Anything else is a setup fault to fix now.
   Doctor warns only about what an item's current stage asks; what later stages will ask appears
   after the warnings as counts ("Later stages will ask"), which are not warnings and need no
   clearing. `kanbanr check` lists them.
   Tell the user how to watch the board: `kanbanr serve` starts the monitor, which is built into
   the binary (it needs no `--ui-dir`, and never another checkout's build), and `kanbanr open`
   opens it. Say that the proposed delegations wait on the Review page for them to grant.
   **Only then** go back to what the user originally asked for.
6. From that point on, treat Kanbanr as the **system of record for the entire project**, with no
   further prompting.

The charter is read back at the start of every session with `kanbanr charter show`, alongside
`kanbanr board`. If a `.kanbanr` marker (or `$KANBANR_PROJECT`) is already present, the project is
already tracked, so behave as if activated. Every change is committed to the data repo **authored
by the configured identity** (`kanbanr identity`), and sharing happens through git remotes.

## Starting the first sprint or release

Setup makes neither, so the first one is made when the user asks for it, with the answers then
known:

- **A sprint.** When the user first asks to start or plan a sprint, ask its goal, its first day
  (recommend today, `--start today`, unless the user names another day) and its capacity (points
  under Scrum), then `kanbanr sprint add`. Work past the first stage waits for a started sprint.
  If the user wants to begin before a sprint's first day, ask whether to start it today;
  `kanbanr sprint start` then moves its dates to today and keeps its length. Never start a sprint
  without asking. For agent-built work, state the sprint's capacity as lanes and build slots
  (`kanbanr sprint add … --lanes 4 --build-slots 2`, with Kanbanr 0.8.0 or later installed), not
  days. If a
  planned sprint with no items already exists, offer `kanbanr sprint edit <SP>` or reuse it. Never
  add a second sprint to change a date. A mistaken empty sprint is `kanbanr sprint remove <SP>`.
- **A release.** When the user first plans an item into a release and none is suitable, ask the
  version and the target date, then `kanbanr release add`. If an empty planned release exists,
  reuse it; a mistaken empty one is `kanbanr release remove <V>`. **The first release has a
  checklist, finished before you name Promote to candidate** (the `next, for the agent:` lines
  `release add` prints say the same):
  (a) `kanbanr config release-prepare` with no flag shows what is configured. When it writes
  nothing, propose it in **one** AskUserQuestion, the answers read from the repository and
  recommended first: the manifest for `--version-file` (`Cargo.toml`, `package.json`,
  `pyproject.toml`, or the file the person names), `CHANGELOG.md` for `--changelog` when it
  exists, and the notes path (the doc site's releases folder if there is one,
  `docs/guide/releases/{version}.md` for an mdBook, else `RELEASES/{version}.md`). Run the command
  the answer gives.
  (b) When there is no `CHANGELOG.md`, offer a chore in the same message ("a CHANGELOG.md in Keep a
  Changelog form, with an `## [Unreleased]` heading", planned into the release) and file it on yes,
  by the chore rule below.
  (c) When `kanbanr release stages` shows the tag waits for `ci`, or `kanbanr config show --json`
  has `cadence.has_ci: true`, propose a **pipeline item** planned into this release, designed by
  the rules in "Designing CI or a release workflow", as one multi-select question whose options are
  the stages (format and lint, test, build, scan, publish or release) and the manual no-publish
  run, not CI jobs alone.
  (d) Only when (a) to (c) are done or declined, say what **Promote to candidate** will do (the
  branch, the version files, the changelog heading, the notes draft) and that it is on the Releases
  page. Never name the button first and configure afterwards. If the person has already clicked,
  point them at **Promote to candidate again** on the Releases page
  ([DEF-057](/p/kanbanr/feature/DEF-057)), or the same from their terminal,
  `kanbanr release promote <V> candidate`; theirs, never yours.
- A started sprint is a record and is not edited. A sprint or release that holds items, a stage,
  a branch or a patch is not removed.

## Importing existing task trackers

At activation (and whenever the user asks), check whether the project already tracks work
somewhere else, so it isn't lost and doesn't stay a second, conflicting plan.

1. **Look for trackers:**
   - Markdown: `TODO.md`, `TASKS.md`, `ROADMAP.md`, `PLAN.md`, `BACKLOG.md`, `- [ ]` checklists
     in docs.
   - Plans from AI dev tools: Spec Kit `specs/*/tasks.md`, Kiro `.kiro/specs/*/tasks.md`, plan
     files under `.claude/`.
   - GitHub issues and milestones, when the repo has a GitHub remote and `gh` is logged in
     (`gh issue list --state open --limit 500 --json number,title,body,labels,milestone,url`);
     GitLab likewise with `glab`.
   - Exports the user points you to (Jira or Linear CSV).
   Skip `TODO:`/`FIXME` code comments unless the user asks for them.
2. **Ask before importing.** List what you found (source and item counts) and ask which to
   import. Default to **open and in-progress items only**; bring finished items in (as Completed)
   only if the user wants that history. Never import silently.
3. **Map into one bundle:**
   - Epics / milestones → `milestone.add`; issues / stories / top-level items → `feature.add`
     (description → `spec`); sub-checklists → `todo.add` + `task.add`; labels, priority, due,
     "blocked by" → fields and `depends_on`.
   - Map statuses onto the project's workflow. Flag any you can't map clearly to the user
     instead of guessing.
   - On every imported `feature.add`, set `source` and `original`:
     `"source": {"system": "file", "ref": "TODO.md:14"}` or
     `{"system": "github", "ref": "owner/repo#123", "url": "…"}`, and `"original"` = the item's
     original text, verbatim. Kanbanr preserves `original` in the spec under "Imported from",
     stamps the import time, derives a re-import key, and records the project commit for file
     sources. The source is **history, not a live link**: the item stays meaningful even after the
     file is deleted or the issue is gone.
   - For GitHub issues, also set `"issue": {"system": "github", "repo": "owner/repo", "number":
     123, "url": "…"}` so the GitHub mirror updates those issues instead of creating duplicates.
   - Before retiring a whole file, copy it into the bundle with
     `{"op": "doc.write", "path": "imports/<YYYY-MM-DD>-<file name>", "content": "…"}`.
4. **Preview, confirm, apply:** run `kanbanr batch --dry-run --file bundle.json` (writes nothing)
   and show the user what will be created and skipped. After they confirm, run
   `kanbanr batch --file bundle.json --message "import: …"`: one commit. Re-running is safe:
   items already imported (same source key), milestones with the same name, and the ops under
   skipped items are skipped.
5. **Retire the old tracker, only with a yes.** Ask what to do with it: leave it; replace the file
   with a short pointer to Kanbanr; delete it; for GitHub issues, comment with the Kanbanr code
   (`gh issue comment`) and/or close them (`gh issue close`), or keep them in step with the
   GitHub mirror instead. Never edit, delete, comment on or close anything without explicit
   approval.

Later, `kanbanr sources` (run in the project folder) shows whether file sources still exist;
`kanbanr sources --write` records the ones that are gone, and the monitor labels them.

**A project with history, under its original dates (FTR-131).** When the user wants the board to
read as the record of what already happened and when, bring the history in with
`kanbanr onboard import`, not `batch`, before any work is recorded live. Each `feature.add` carries
its `source` and `"history": {"created_at": "<RFC 3339>", "moves": [{"to": "<status>", "at":
"<RFC 3339>"}]}`; each release that shipped before the board is a `release.record` op with
`version`, `shipped_at`, `tag`, `items` and `source`. Every date is a full timestamp with a time of
day, taken from the tracker or the repository, never guessed. Preview with `--dry-run` and show it
to the user, import in parts if it is large, check `kanbanr onboard status`, then close it with
`kanbanr onboard close` once the user confirms the history is complete. Original dates go nowhere
else: no other command takes one, and an imported item that is then edited or moved, or any item
added by hand, ends the window for further parts.

## GitHub issue mirror (optional)

Kanbanr can keep GitHub issues in step with the board, **one way**: Kanbanr is the source of truth
and the issues follow it. Offer it when the project lives on GitHub and people follow its issues;
enable it only with the user's yes.

- **Enable:** `kanbanr mirror enable --repo owner/repo` (needs `gh` installed and logged in).
  For a **public** repo it refuses unless you add `--allow-public`: first tell the user that specs,
  todo-lists and notes will be publicly visible, and get an explicit OK.
- **Then it's automatic.** After every Kanbanr write, changed features are pushed:
  - a new feature gets a new issue;
  - title, spec, labels, todo-lists and status changes update the issue;
  - Completed closes it as completed; a no-op state closes it as not planned.

  If a push fails (no network, `gh` logged out), the CLI prints a warning and the write still
  succeeds; run `kanbanr mirror sync` later. `KANBANR_MIRROR=off` skips auto-sync for a session.
- **Existing features** created before enabling get issues only with `kanbanr mirror sync --all`.
  Ask first: it can create many issues. `kanbanr mirror status` shows the plan without calling
  GitHub.
- **No duplicates for imported issues:** features imported from GitHub carry an `issue` link, so
  the mirror updates those same issues. `kanbanr mirror link FEAT-012 45` links an existing issue
  by hand; tell the user its title and body will be replaced by Kanbanr's on the next sync.
- **Changes on GitHub don't flow back automatically.** When the user asks, or before a sync that
  would overwrite edits, run `kanbanr mirror pull FEAT-012`: it shows whether the issue was edited
  on GitHub since the last sync, its current title/body/labels, and new comments. Bring what
  matters into Kanbanr (spec, tasks, status) deliberately; the next sync then pushes the result.
- `kanbanr mirror disable` turns it off; issue links are kept.

## Defining work: why it exists, what must be true, how it is verified

Every item the project creates carries a **definition** — this is not optional, and not only for
features. Work whose reasoning was never written down is work that can be built for seven hours
and then rejected.

**The contract, identical for every item:**

1. a **statement** — one sentence: what, for whom, why;
2. a **goal link** — the charter goal id this serves (`kanbanr charter show`);
3. the **six dimensions** — what / how / where / when / who / why, one line each
   (Zachman's interrogatives, used as a completeness check; its perspective rows are not
   modelled, so nothing here asks you to think in the framework);
4. at least one **requirement**;
5. **test evidence** for every requirement.

What varies by `kind` is only the *shape* of a requirement, because the thing being asserted
differs. Start from the skeleton: `kanbanr feature define <CODE> --template --kind <kind>`.

| kind | the requirement is | the evidence is |
|---|---|---|
| feature | a new behaviour, in EARS | a test per requirement |
| defect / bug | the requirement it **violates** (or the missing one it adds) | the test that reproduces it, `red` → `green` |
| chore / refactor | an **invariant**: "THE SYSTEM SHALL continue to …" | the named existing suite, still green |
| docs | the contract the documentation must match | a doc or doctor check |
| recurring | the standing obligation | the per-occurrence checklist |

**EARS** — one behaviour per requirement, independently testable:
`THE SYSTEM SHALL …` · `WHEN <trigger>, THE SYSTEM SHALL …` · `WHILE <state>, THE SYSTEM SHALL …`
· `WHERE <feature is included>, THE SYSTEM SHALL …` · `IF <undesired condition>, THE SYSTEM SHALL …`

A **quality requirement** (`kind: nfr`) carries an ISO/IEC 25010 tag *and* a measure that names the
test or benchmark checking it. A number with nothing behind it is an unsupported claim — leave it
out rather than invent one.

**Never invent an answer.** If a dimension is genuinely unknown, ask the user **one** clarifying
question. If it stays unknown, leave the field **blank** so `kanbanr doctor` flags it — a blank is
visible, a plausible guess is not. Never write `[MISSING: …]` into the data; the tools derive it.

Write the definition with the batch path (`definition` on `feature.add`/`feature.edit`) or
`kanbanr feature define <CODE> --file def.yaml`.

A check you can only see after main is pushed (a CI job, a tag's publish) gets `at: pushed` on its
test; one that needs the cut gets `at: cut` (or `at: <release stage>`). The item's gate doesn't wait
for it; the release stage does. Say so when the person approves. Never override a gate for it.

## Agreement before work: decided on the pages

**Scope → define → the user decides on the Review page → only then write code.** Every verdict is
the user's and is taken on the monitor: approve, ratify, sign off, withdraw, accept or reject a
decision (Review page), promote or cut a release and confirm each stage after the tag (Releases
page). **You never record a verdict, and never ask for one in a plan or a question.** Kanbanr's
guard refuses the commands if you try. (The one exception is a project in `conversation` mode,
below: there the person answers the board's own question, and that answer is the verdict.) **Never hand the user a kanbanr command that writes as the
way to take a decision**: not `gate record`, `signoff`, `approve`, `ratify`, `adr accept`,
`test … --manual` or `release promote`. Name the page and the button. If they ask for the terminal
form, the page names it. Your part is one message saying what is waiting and where:
`kanbanr open --check` gives the addresses. Give each page's address exactly as it prints it,
`<monitor>/p/<project>/review` or `…/releases`; the project's own page, `<monitor>/p/<project>`, is the Overview of what needs the person, and `…/review?group=<key>` opens one Review group. Never shorten it to `<monitor>/review`, which does
not open the project's page. If no monitor accepts writes, offer to start one with
`kanbanr review --ui` (run it in the background) or tell the user the command to run.
When the monitor's header warns that the board was last written by a newer Kanbanr than it runs
(FTR-036), restart the monitor from the newer Kanbanr before the user takes sign-offs on it.

**Where decisions are taken is the project's choice** (FTR-028). `kanbanr decisions show` says the
mode. In `monitor` mode, every verdict is the user's, on the pages. In `delegated` mode, you may
take a verdict a delegation in force covers, with `--under DLG-n`, and nothing else. Say in one
message what you decided and under which delegation; it waits on the Review page for them to keep
or undo. The session-start summary and the board count only the person's decisions; what a delegation in force holds is listed as yours to take under it, never as waiting on the person. **When an item has moved back to an earlier stage, ask the user before taking any
decision or making any change for it, even if a delegation would cover it**: delegations are for
forward moves. You never change the mode, grant a delegation or review a decision: Kanbanr
refuses it.
You may propose a delegation (`kanbanr decisions propose …`); it covers nothing until the user
grants it on the Review page.

**In `conversation` mode** (FTR-035) the person takes the verdict in the conversation, not on the
monitor, and the one exception to "never ask for one" applies, in this mode only. Ask with the
board's own question: `kanbanr decisions question <approve|ratify|signoff> <CODE> [<NAME>] --json`
prints it, and you pass it to AskUserQuestion verbatim, tag included (the tag is the command the
answer stands in for). Never reword it, never make up a question of your own, and never ask it in
any other mode. When the person chooses the approving option, Claude Code's hook makes a one-time
pass, matched to the project, item, verdict and revision, valid for 15 minutes, and tells you the
command: run exactly that, `kanbanr approve|ratify|signoff … --rev <REV> --pass P-n`. The verdict
is recorded as the person's, with their question and answer kept on the record. If they answer
`Not yet` or anything else, nothing is recorded: ask what to change. You cannot make a pass
(`kanbanr decisions heard` is the hook's), you never change the mode, and Kanbanr refuses a verdict
from you without a matching pass.

**Auto mode** (DEF-060). Claude Code's auto-mode safety check can stop a delegated command
(`kanbanr signoff … --under DLG-n`) before Kanbanr sees it. When a delegation is granted and the
mode is `delegated`, check `kanbanr decisions show --json` for `permission_rules_missing` on a
granted delegation. If a rule is missing, **ask once**, as one question: "DLG-n is granted and the
mode is delegated. In auto mode Claude Code's safety check may stop `kanbanr signoff … --under
DLG-n`. Add the allow rule `Bash(kanbanr signoff:*)` to this project's `.claude/settings.local.json`
(this machine only, never committed)?" with the options **Yes (Recommended)**, **I'll add it
myself** (give the one command) and **Not now**. On yes, run `kanbanr claude permissions --write`.
If the check stops that command too, say so and give the person the command for their own
terminal. **Never edit `.claude/settings*.json` by hand**; that command is the one way. If a
`--under` command is denied anyway, fall back to `kanbanr prepare …` for the person's click and say
why.

**Prepare the record before you say a decision waits** (FTR-034). When you have its evidence (the
CI run's link and result, the commit, the doc that holds the minutes, what the person said), put
it on the record with `kanbanr prepare signoff|promotion|gate|ratify …`, naming every source you
read with `--source` (`LABEL=URL`, a link, `doc:<path>`, `item:<CODE>`, `commit:<sha>`, or a bare
label such as "what the person said"). The page then shows it filled in beside the decision's one
button; the person confirms it, edits a field first, or rejects it, and the verdict is theirs.
Preparing is not deciding: nothing a gate reads changes until they click, and there is no confirm
command. **Never type into the monitor, and never clear a check by editing the text it flags.**

### The workflow decides what you ask — never a preset name

Do not reason from "this is TOGAF" or "this is Scrum". Ask the board what the next stage needs:

```bash
kanbanr check <CODE> --json   # rev, and for each next stage: status, purpose, gaps, warnings, signoffs_needed
```

Turn each failing check into one action — the same for every workflow, so an edited preset or an
organisation's own process file changes what you ask with nothing changed here:

| Check | What you do |
|---|---|
| `definition`, `statement`, `goals`, `goals_known`, `zachman` (its named columns), `requirements`, `ears`, `quality`, `tests_named`, `small`, `spec_sections` (its named sections; `Design` is the build-ready design) | **draft it into the definition**; ask only what you cannot work out from the charter and the code |
| `approved` | the user's approval **on the Review page**: say it is waiting, with the link |
| `bypass` | a ratification **on the Review page**: say it is waiting |
| `signoff` (a name in `signoffs_needed`, e.g. `design-review`, `docs-folded`) | a sign-off **on the Review page**: say it is waiting |
| `estimated`, `in_sprint`, `in_release` | a **question** with the choices the board offers (points or days; plan it into the running sprint, or start its sprint today; planned releases) |
| `tests_green` | **never a question** — evidence decides; report what is not green yet, and make it green |
| `docs_updated` | **never a question** — fold the design into each doc in `affects_docs` and each board doc the Design links under `Affects docs`, as built (a doc the Design only reads is marked `unchanged` on its line and needs no change), and draft that fold-in into the definition, saying which docs change; if the item names none and links none — `kanbanr check` then warns 'declares no docs' on the next stage — ask the person, before the move, whether it changes no doc. If they confirm, record their reason as `affects_no_docs` in the definition (`kanbanr feature define <CODE>`); otherwise name the docs |
| `diagrams_valid` | **never a question** — fix each Mermaid diagram the lint names, in the spec or a doc in `affects_docs`, then run `kanbanr doctor` to confirm none is left |
| `system_baseline_accepted` | **never a question for you to answer**: the person accepts the system baseline on the Review page (`?group=system-baseline`). Say it waits; once the system docs are written, prepare it with `kanbanr prepare system-baseline`; never run `kanbanr catalog baseline accept` |
| `design_sections` | **never a question**: write the subsections the item's kind asks for in its Design (`kanbanr feature design --template --kind <kind>` prints them) |
| `docs_cover` | **never a question** — fix the coverage: add a link to the item in each view doc the rule names (`[zachman] FEAT-012 is not referenced from architecture/zachman.md`), then move |

When you ask the person for a decision, link the group: `/p/<project>/review?group=<key>#<CODE>`;
the keys are system-baseline, approve, ratify, design-review, docs-folded, release-signoff,
which-release, manual, delegation, delegated, adr, recode.

Warnings go into the plan with a choice: fix it, or go ahead with the warning on record. When more
than one next stage is possible, ask which. Head the plan with the stage's own `purpose`.

**A kind can have its own path.** An item of a kind with a path (`kanbanr process show` lists them
under "Lighter paths"; the built-in processes give `chore` one) skips the stages the path leaves
out. Do not walk a chore through stages its path omits, and do not pad answers to satisfy a stage it
never meets: `kanbanr check` lists only the next stage on its path. Its first move asks the path's
own conditions too (a statement, goals and requirements), so draft those once. Make one with
`kanbanr feature add --kind chore`. A chore you file yourself (a CHANGELOG, a pin, a pipeline) is
asked for like one the person asks for: draft its statement, goal and one EARS invariant, and put
them to the person as **one** AskUserQuestion (confirm, or change) before
`kanbanr feature add --kind chore`; never file a chore with a blank definition. The approval and the sign-offs the stage it enters asks for
stay the user's, as ever. A chore usually changes no doc, so ask at its design or build stage, not
at the move, whether it changes none; if the person confirms, record their reason as
`affects_no_docs` in its definition, and the 'declares no docs' warning stops.

**Stages have roles** (`kanbanr process checks` lists them): design, build, integrate, release.
Whatever a process calls its stages, the design is due before the build role's stage, and code is
written there, on the item's branch. Say which stage holds which role when you plan work. What
each role asks of you is in "The method by stage role".

**The purpose is a question too.** A stage's `purpose` can name something no check measures — "the
quality it must reach", "when it happens". If the definition does not yet address it, ask (with
options, e.g. a latency target, or "no target"), rather than noting its absence afterwards.

### Diagrams

A design usually carries Mermaid diagrams, and a broken one draws as an error the reviewer finds at
approval time. Kanbanr lints every `mermaid` block when you write a spec or a doc and prints each
problem as `diagram: <file>, diagram #n, line N: … (rule)` on stderr; fix it before you go on, not
after. Write them so they draw:
- **Quote flowchart labels:** `A["f(x) {y}"]`, never `A[f(x)]`. Parentheses, braces, brackets,
  `|` and quotes inside an unquoted label break it, and GitHub's Mermaid also rejects a `;` there.
- **Keep sequence messages to plain words:** no `;` (it ends the statement and cuts the message in
  half), no braces, no quotes, no JSON. Describe the payload in words.
- **Never use `end` as an id** — not as a node, a subgraph or a participant. Call it `done` or
  `finish`.
- Close every `subgraph`, `alt`, `loop`, `opt` and `par` with `end`.
- **Run `kanbanr doctor` after writing diagrams**: it lists every diagram problem on the board, with
  file, diagram number, line and rule. The Review page parses each diagram with Pele before it
  offers Approve, so a broken one blocks the approval you are waiting for.

A project can refuse broken diagrams outright (`kanbanr config diagrams --strict on`) or require
`diagrams_valid` on a gate. Both are the user's choice; never switch them yourself.

### A new item: scope it in the conversation

When the user asks for work, do not enter plan mode. Read the charter and the
code; ask only what you cannot find, a few questions at a time (AskUserQuestion, with your
recommendation first). The brief is the definition: statement, goals, the six dimensions the stage asks
for, EARS requirements with named tests, and the stage it starts in — as far as the target stage's
gate requires, and no further unless the user asks for the whole definition up front.

**Ask the user's choices; don't make them.** Anything with a consequence the user would recognise —
a business rule (how two baskets merge), a retention or expiry, a limit, who may see what, what is
in or out of scope — is an AskUserQuestion *before* you write the definition, with your recommendation
first.
Choices you still had to make go in the brief under **Choices I made**, so the approval is
informed. Never leave them as "for you to decide" after the approval is given.

When one request spans several stages ("take it to business architecture, then design it"), say at
the top of the brief which stages it covers.

Before you ask for approval, settle what would otherwise change after it: each test's kind (a
test the person named keeps theirs) and its name in the runner's form (see Tests are evidence).
Then write the definition to the board (`kanbanr feature define`), show its brief in a few lines,
and say it is waiting for their approval on the Review page, with the link. Choices you had to
make go in the brief under **Choices I made**, so the approval is informed. Moving an item on is
the same: grow the definition, then say what the next decision is and where it waits.

Moving an item on to a stage that asks for more is the same loop: plan the growth, the user
accepts, record the next decision the stage asks for. Adding to an approved definition keeps the
approval; what you add is shown and reviewed at the next decision the stage asks for (usually
design-review). Changing or removing approved text lapses it, and the item returns to the Review
page.

### Waiting decisions: on the Review and Releases pages

When items are waiting (`kanbanr review --pending --json`, `kanbanr adr list --json` for
`proposed` decisions, and the Releases page for a release ready to move), say so in one message:
how many, which, and the page's address. Never list them as questions. If the user asks you to
explain one, explain it, then send them back to the page. If they want a change, make it; the item
returns to the queue as its approval or sign-off requires. A verdict records where it was taken (monitor,
conversation or terminal), and one that repeats the latest on unchanged text records nothing: if a
command answers "already …; nothing recorded", tell the user who decided first and stop.
**If a verdict was ever recorded that
the user did not give, say so at once**, and ask them to withdraw it on the item's page.

The queue offers a sign-off only for the stage the item reaches **next**, and only once that
stage's other requirements are met. A sign-off for a later stage, or for work not done yet, is not
asked for, so don't ask for it either.

**Read before you report what waits.** In the same turn, read `kanbanr review --pending --json`
and, for each item you will name, `kanbanr check <CODE> --json`. Name a sign-off only when the
queue offers it now. Say a held one is held and what releases it, for example "docs-folded follows
once R-5's test is green", never "you can do both now". Never list as waiting an approval,
sign-off or manual check already recorded: a manual check is waiting only while its test is not
green.

**A decision you draft is announced at once:** fill its sections, show it in a few lines, and say
it waits on the Review page.

The **delegated decisions to review** (`kanbanr decisions show --json`, `to_review`) are listed
alongside the queue: say how many wait to be kept or undone, under which delegation. When the user
changes the mode, relay the `waiting` list it answers with once: what waits, and where now.

### Planning decisions: the person's, carried out by you

The person plans items into a sprint or release from the Plan and Releases pages. The page records
the decision as theirs (`planning/PD-n.yaml`) and shows it pending; nothing is planned until you
carry it out. At session start and at each turn, read `kanbanr planning list --state pending`
(`kanbanr board` prints a line when some wait). For each one:

1. `kanbanr planning check PD-n` prints the problems (a frozen release, a closed sprint, a
   finished item), the warnings you judge (a dependency planned later, capacity, a due date) and
   the nearest valid move.
2. If it holds, carry it out with the plan command that names it: `kanbanr sprint plan SP-n CODE
   --decision PD-n`, `kanbanr sprint unplan CODE --decision PD-n` or `kanbanr release plan vX.Y.Z
   CODE --decision PD-n`. The plan change and the outcome land in one commit; a command that does
   not match the decision's action, target and items is refused.
3. If it does not, `kanbanr planning decline PD-n --reason "…" --nearest into-release:vX.Y.Z`.
   The reason and the nearest move show on the page.

Never record a planning decision yourself; it is the person's. Core refuses it to you. When the
person asks you in the conversation to plan something, plan it directly with the same commands and
no `--decision`.

### Designing a process with the user

Plan mode is for this, and for setup, only: never for a routine move or a new item, and **never
while a sub-agent is running**, because entering it pauses the agent. If one is running, use a
question, or wait until it reports.

When the user wants a process of their own — at setup, or later ("let's change our process", "we
need a design review before build") — design it **in plan mode**, from the board's vocabulary, so
what is agreed is exactly what will be enforced:

1. **Start from what exists.** `kanbanr process list --json`: a saved process may already fit;
   offer saved ones before built-in ones. If
   not, ask how work moves today, in their words, and start from the nearest built-in process
   (`kanbanr process show <name>`), so the user corrects a draft instead of facing a blank page.
2. **Name the stages with them**: one AskUserQuestion proposing the stage list, with your
   recommendation first and "Other" for their own.
3. **One question per stage: "What must be true before work enters *Stage*?"** Build the options
   from `kanbanr process checks --json`, each phrased in the user's terms (`tests_named` → "every
   requirement names the test that proves it"); multi-select. Recommend the checks the stage's
   purpose needs and no more: a stage asks for what it needs, and the definition grows stage by
   stage.
4. **What the board can't see becomes a named sign-off.** "The architecture board has reviewed
   it" → `signoffs: [architecture-review]`. Say it back plainly: a person records it, never you.
5. **The process-wide choices, together in one AskUserQuestion batch:** block or only warn at each
   gate; which stage holds each role (design, build, integrate and release; build is where the
   code branch is made, `roles: [build]`, usually the first building stage); which stage ends the
   work; which moves back for rework are allowed.
6. **Name it, and ask where it is kept:** on the board (the team gets it through the board's
   remote; recommended when the board has one) or personal (`~/.kanbanr/processes`, theirs on any
   board).
7. **Draft, check, show — before the plan.** Plan mode allows no file writes, so check the draft
   from stdin: `kanbanr process check - <<'YAML'` … `YAML`. Fix every problem it reports, and
   check again. Then put in the plan, **verbatim, the working agreement and the Mermaid diagram it
   printed** (what each stage asks, in words), not your own table: the plan must show what will be
   enforced, as the board will enforce it. Add a one-line description of what the process is for.
   The plan's commands, after acceptance, write the draft to a file and save it:
   `kanbanr process save <name> --description "<one line>" [--personal] --from-file <file>`, then
   `kanbanr config workflow --preset <name>`. **Accepting the plan accepts the process.**

**Changing a saved process** is the same loop, starting from `kanbanr process show <name>`. Saving
it gives a new version; nothing else changes until each project takes it. `process save` then
lists the projects on the board still on an earlier version. Ask, **for every project it lists** — `used_by` in `kanbanr process list --json`, the project you
are in **and every other one** — **one question each**: show `kanbanr process diff --project <id>`
in a few lines and ask Update / Not now. Update → `kanbanr process update --project <id>`.

Whether another project takes the new version is the user's choice, not yours: Kanbanr has no
project owners, so never skip a project because it "belongs to someone else", and never leave the
update as a command for the user to run. If they say another person decides for that project,
"Not now" records nothing and the notice stays for that person. If an update is refused because a
stage it removes still holds items, say which, and offer to move them or rename the status first.

**When a session opens with a process notice** ("v3 is saved now"), mention it once and ask
Update / Not now. Never run `kanbanr process update` unasked, and never edit a project's gates to
match a process by hand.

### Moving work

The user moves work by asking: "park FEAT-074", "put FEAT-150 back to Planned". Run
`kanbanr move <CODE> <status>`. If a gate refuses, say what the stage still needs — it is the same
table — and offer to work through it. Before any `--override`, run `kanbanr check <CODE> --json`
again and read the gate's gaps at that moment: a sign-off or approval given while you were asking
closes them. If the gap is gone, move without `--override`. Override only a gap still there, with
the user's reason; Kanbanr records no override a gate did not need, and says `gate: the gate was
met`. `--override "<reason>"` is for genuine emergencies, with the
user's reason, and the item then needs ratifying. An override is yours to explain and the person's
to ratify. After any `--override`, prepare its ratification at once (`kanbanr prepare ratify <CODE>
--reason … --source …`) and tell the person it waits on the Review page. The item does not ship
until it is ratified. Each override is ratified on its own, even when the item was ratified before
at the same definition: after a second `--override`, prepare its ratification again and say it
waits on the Review page. Several ratifications waiting? Prepare them with one `--batch <name>`, so
the person confirms them in one action on the Review page. A write that prints `coverage:` lines has left a view behind:
add the links each one names before you move the item on.

### The rules underneath

- A verdict records **who** gave it, defaulting to the board's commit identity. One with no named
  approver is refused, so never invent `--by`: if it fails, the board has no identity and the user
  sets one with `kanbanr identity`.
- Kanbanr enforces the gates: a move into a stage whose gate needs `approved` is refused unless the
  definition's approval is current. Change or remove approved text and it **lapses**; added text is
  reviewed at the next decision — scope cannot drift silently past a yes.
- **Subagents inherit, never invent.** A coordinator passes the approved definition to each
  subagent as its brief. A subagent that finds work outside it returns a **proposed change to the
  definition**, not merged code.
- A project with no charter isn't refused: a move its gate would stop goes through with a warning
  naming what was missing and that `kanbanr charter set` turns the gates on. Tell the user what it
  says. Items created before the charter was adopted stay exempt, so adopting the method never
  breaks an existing board.

## The method by stage role

Kanbanr carries one method for every process: a build-ready design before code, architecture docs
kept as built, live links, a git model that follows the cadence, and releases that move through
stages. It is stated here once, by the **role** a stage holds, so it holds the same under the
default kanban, Scrum, TOGAF, PDCA or a process of the user's own.

**Roles first.** `kanbanr process show <name>` prints the working agreement with each stage's role,
and `kanbanr process checks --json` lists the roles and the checks a gate can ask for. Find the
status that holds each of design, build, integrate and release, and reason from that, never from a
preset's name. `kanbanr config method` says which parts of the method this project has on
(`design`, `design-review`, `docs`, `docs-folded`, `links`, `system-baseline`). A part that is off is not asked for by
the gates, but it is still good practice: keep doing it, and never turn a part off or on yourself.

### At the design role

The item's spec gains its build-ready `## Design` (the next subsection). Also:
- **Affects docs**: the Design ends with links to the board docs the change touches, and the same
  paths go into the definition's `affects_docs`, which the integrate role checks. Under the same
  heading, write each repository doc the change touches (guides, reference pages, `SECURITY.md`,
  `CHANGELOG.md`) as a link, one per bullet (`[docs/guide/using/x.md](docs/guide/using/x.md)`), and
  add a task for each document to build, naming its path. The monitor opens that link at the item's
  position, and `kanbanr doctor` checks it there; a path in backticks is listed but not checked.
  `docs-folded` is offered to the user only once those are built.
- **Catalog rows**: name the rows of the project's catalog (`kanbanr catalog`) the change touches,
  and put each one's written source doc in **Affects docs**. End the Design with **Views changed**
  and mirror a generated row the change affects (one with no doc to link) into the definition's
  `affects_views`; the rows follow from `affects_docs` and the linked docs on their own.
  `kanbanr feature show <CODE>` prints them. **design-review shows** which baseline rows the item
  changes (pinned hash against now), so the person reads the change against the accepted system
  design.
- **Two docs folders in the repository**: the product guide, which the published book is built
  from, is `docs/guide`; the system representation (component docs as built, views) is
  `docs/system`, which branches with the code and is not a chapter of the book.
- **Every reference is a live link**: items, requirements, milestones, goals, ADRs and docs, in the
  forms under "Every change points back at the reason for it". `kanbanr doctor` reports a link that
  points at nothing.
- **Decisions are drafted as proposed ADRs** (`kanbanr adr new "…" --affects <CODE>`) and asked
  about at once: Accept, Reject or Later.
- **An undecided question goes to the user** before the design is signed off, never to a subagent.
  A design subagent works under a design scope, in its own worktree: it reads, and writes nothing
  (see "Sub-agents: what each may do").

- **The engineering baseline at design.** Before offering a design for review, `kanbanr check
  <CODE>` names the baseline areas the design touches that are not answered. Ask them in the
  design dialog with `kanbanr profile ask --item <CODE> --json` (at most four a dialog, the
  detected or else the recommended option first with its reason, each option's `why` as its
  description, 'Explain the options' (`profile ask --explain <area>`) and 'Decide later' always
  offered), then `kanbanr baseline propose --answers <file> --item <CODE>`; the person accepts the
  revision on the Baseline page alongside design-review. An answered area is never asked again:
  read it from `kanbanr baseline show`. The Design names each entry it touches under
  `### Baseline` as `- B-003: <test name or reason>`; `check` flags a design that names another
  option of an answered area until the reason is written or a revision proposed. Ask whether the product has a user interface
  through the baseline's `project-kind` area; write the first item as what a person
  does ("a shopper opens their basket and finds it kept"), not as a capability.
- **Ask how a screen should look before designing it.** The styling approach is the baseline's
  `ui-style` area, asked as above the first time a screen is designed and read from the baseline
  after that. The visual direction (the feel, colours or brand, and a site it should resemble) is
  asked for each screen unlike the ones before, and recorded in the item's Design. If the person
  has already described the look (a feel, colours, "plain"), still ask the styling approach when
  the baseline has no answer, and the other way round. Record as the person's decision only what
  they said. Anything you chose is your recommendation until they agree, and the Design says so.
  Never decide the look yourself: "plain" is an answer the user gives, not a default.
- **Changing a baseline answer** ("move from SQLite to PostgreSQL"): propose a revision with the
  new option, show what depends on the old one (`depends_on` in `kanbanr baseline show --json`),
  and file the items the change needs, each naming the revision. Nothing changes until the person
  accepts it on the Baseline page; never record an acceptance (`kanbanr baseline accept` is the
  person's, and is refused when an agent runs it).
- **Packs** are added, removed and updated only on request (`kanbanr profile add|remove|update`).
  A team's own pack is edited in conversation: draft it, `kanbanr profile check -` it, then
  `kanbanr profile save <name> --from-file <file> [--personal]`. **When a session opens with a
  packs notice** (a followed pack moved on in its library), mention it once and ask Update / Not
  now, showing `kanbanr profile diff`; never run `kanbanr profile update` unasked.

Leaving the design role, the build stage's gate asks for `spec_sections: [Design]` and the
`design-review` sign-off. Say **design-review** is waiting on the Review page once the section exists; the user gives
it, never you.

**A design-review covers the whole spec as it was when given.** Any edit to the spec afterwards (a
correction, a note, a link) brings the sign-off back to the Review page, with only the change shown.
Make spec edits after design-review together, not one by one. Then say the sign-off is waiting again
on the Review page; don't ask the user to carry on in a question. A queue entry with
`"approval": "spec_changed"` carries `spec_rev` and the diff; pass `--spec-rev <spec_rev>` with the
sign-off so it is refused if the spec moved on after the user was shown it.

### The design stage: the spec carries the build-ready design

When an item reaches a stage whose purpose is *how and where* (System Design, Design, or the
equivalent in the project's process), its **spec** gains a `## Design` section written at
implementation level. A reviewer or another session should be able to build from it without
guessing:
- components, modules and files;
- public interfaces with signatures, and what each must do;
- the data model and on-disk or wire formats;
- algorithms and edge cases, and control flow (a diagram where it helps);
- concurrency, transactions and failure handling;
- configuration and its defaults (with how each default was chosen);
- dependencies;
- security and privacy;
- performance budgets that name their benchmark;
- a test plan mapping each requirement to its tests;
- compatibility and migration;
- links to ADRs, and open questions stated as questions;
- **Affects docs**: links to the board docs this change touches. Mirror the same paths into the
  definition's `affects_docs`, which a `docs_updated` gate checks. Include the project's view
  docs — the Zachman matrix, the component catalog, the ADR index (`kanbanr config coverage`
  names them) — whenever the change adds an item, a component or a decision they list.

**Design at three levels, scaled by kind** (FTR-006). The system level is the system baseline,
accepted once before the first build; the component level is one doc per component, as built;
the item level is this section. Start from the kind's skeleton:
`kanbanr feature design --template --kind <kind>` (it prints, and writes nothing). The
`design_sections` check asks for these subsections, each a heading with content, and an item with
no kind or an unknown one is judged as a feature:
- **feature**: Design, Implementation tasks, Affects docs (the full list above).
- **defect** (also `bug`): Design, Cause, Fix, Affects docs. The Fix names the reproducing test,
  written red first, then green.
- **chore** (also `refactor`, `recurring`): Design, Affects docs, with what changes and the test plan.
- **docs**: Design, Affects docs, naming the pages and what each says.
- **spike**: Design, Question, What comes back. A spike returns a change to a definition, never code.

Every skeleton ends with **Views changed**: the catalog rows whose docs are under Affects docs,
plus any generated row the change affects, which also goes into `affects_views`.

The definition's `how` and `where` lines are one-line summaries of this section, never a
substitute for it. A section that does not apply says "n/a" and why. A spec that stays
non-technical at this stage leaves implementation decisions unreviewed, which is the failure the
gate exists to prevent.

**Write it for hand-off.** The design is the point where a capable model does the thinking, so
that cheaper models can do the building. End the section with an **implementation task list** a
lower-cost subagent can carry out one task at a time, without making a design decision. Each task
names:
- the files it creates or changes;
- the exact signatures;
- the behaviour, including errors;
- the tests that prove it, by name, and the requirement each serves;
- the tasks it depends on.

Write each task in the form Kanbanr reads (FTR-060), under a heading `Implementation tasks`: a
top-level bullet `- **T<n>** …` whose line ends with `Depends on …` (`T2`, or `FTR-041 T1` for
another item's task; `Depends on —` for none), `Writes: …` with every file it creates or changes
(and `Reads: …` when a file it only reads matters), and the estimate in agent-hours in the trailing
tag (`[sonnet, 2 h]`):

    - **T3** `store.rs`: the task fields on add and edit. Test `store::tests::…` (R-1). Depends on T2. Writes: `api/src/store.rs`, `api/src/batch.rs`. [sonnet, 2.5 h]

Leave nothing open inside a task. A question still undecided goes to the user before the design is
signed off, never to the subagent. Mirror the tasks into the item's todo-list, so each one can be
handed out and tracked: once the Design is approved, `kanbanr todo from-design <CODE>` shows each
task as new, changed or unchanged, and `--apply` writes them in one commit. It never changes a
task's state and never deletes a task the Design no longer names; rerun it whenever the Design's
task list changes.

A project makes the section a condition of moving on with
`spec_sections: [Design]` in the build stage's `requires`. If it also wants a person to review the
design before build, it adds `signoffs: [design-review]` to the same gate.

### At the build role

- `kanbanr start <CODE>` makes the item branch. With the git model on, it branches from the line of
  integration `kanbanr git model` names (main, `sprint/<SP>` or the integration branch), not always
  from main; a fix to a release under test branches from `release/<V>`.
- Commit with `kanbanr commit`: it fills in `Refs:` from the branch.
- Subagents take one task at a time from the item's todo-list, with the approved definition and
  that task as their brief, under a build scope issued for the item (next section).
- **Run tasks in parallel where their files allow.** `kanbanr ready --tasks` lists the tasks free
  to start across items (their dependencies Completed, their item at its build stage, no file in
  common with a running task) and why each other one waits; `kanbanr ready --tasks --lanes N`
  proposes up to N to start together, critical path first. Issue one task scope per lane,
  `kanbanr scope issue build <CODE> --task T<n>`: each agent works on its own task branch from the
  item branch and may set only its own task's state. Install Kanbanr 0.8.0 before issuing task
  scopes: an older binary reads one as covering the whole item. A task with no `writes` runs alone
  within its item, so record them.
- **Keep footprints true.** `kanbanr scope drift` (and `git doctor`, the Stop hook) names a task
  whose commits touched a file it does not record, and a Completed task that never touched one it
  does. Correct the task (`kanbanr task edit <CODE> <TL> <T> --writes …`) or the work, at once.
- Never commit on main or on a line of integration (the hooks refuse), and never push.
- **Plan agent work in agent-hours, never calendar days.** Size each task in agent-hours
  (`kanbanr task add … --estimate 1.5h`), never an item in days. To say how long work takes, quote
  `kanbanr plan`: the remaining agent-hours, the critical path (the least it can take however many
  agents run) and the forecast for 1, 4 and 8 lanes bounded by build slots, in hours from now. The
  only dates to quote are the ones a person set (a sprint's last day, a release's target).
- When a task completes, report what it cost when you know it:
  `kanbanr task state <CODE> <TL> <T> Completed --tokens N --cost-usd X --model M`. Its builds are
  read from the build log for you.

### Sub-agents: what each may do

Only you, the coordinator, act under a delegation; never brief an agent to (Kanbanr refuses
`--under` from a sub-agent).

When you hand work to a sub-agent, its limits are not left to its judgement or to a one-off line
in the brief. Each role has fixed boundaries, Kanbanr enforces them,
and the brief states them **verbatim**:

| | A **build** agent (one item, in its own worktree) | A **design** agent (in its own worktree) |
|---|---|---|
| Read the board and the code | everything | everything |
| Its item's record | `kanbanr task state <CODE> …` as each task starts and lands; `kanbanr test <CODE> R-n "<name>" green --rev <sha>` for a test it actually ran green | nothing |
| Everything else on the board | refused: moves, approvals, sign-offs, definitions, specs, docs, other items, config; a `batch` only of these ops | refused |
| Code | commits only on its item's branch, each naming the item | no edits, no commits |
| Remote | never: no `git push`, no `kanbanr sync` | never |
| Tests | on a temporary board: a folder under the system temporary directory that holds no scope, named by a literal path or `$TMPDIR/…`; never a real board | — |

To walk a process through, an agent runs `kanbanr --data-dir $TMPDIR/walk init …` and then the same `--data-dir` (or `KANBANR_DATA_DIR`) on each command.

**Issue a scope before each sub-agent.** One command records what the agent may do on the board
and prints its brief:

    kanbanr scope issue <design|build> <CODE>      # --for 8h by default, 72h at most; --note "T1–T4"
    kanbanr scope issue build <CODE> --task T3     # one task, on its own branch (FTR-060)

Then:
- start the agent with `isolation: worktree`, design agents included: a scope binds to the agent's
  own worktree, never to your checkout;
- with `--worktree <path>` the scope is bound at once and the brief has no claim step; without it
  the agent's first command is the claim;
- paste the printed brief **verbatim** at the top of the agent's brief. Its first line has the
  agent claim the scope (`kanbanr scope claim SC-…`); from then on Kanbanr refuses, and names, every
  board write, commit and push that agent makes from that worktree that the scope does not allow;
- **stay in the project folder.** A scope binds the agent it was issued to, never you, but your own
  shell is kept out of an agent's worktree: never `cd` into an agent's worktree. Look inside with
  `git -C <path>`, `make -C <path>`, `npm --prefix <path>`, `cargo --manifest-path <path>/Cargo.toml`
  or a subshell `(cd <path> && …)`. If your shell is already there, `cd` back to the project folder;
  the Bash guard says so too;
- add the item, its todo-list and the tasks the agent takes, and nothing that contradicts the
  table;
- when the agent's work has been reviewed, revoke the scope: `kanbanr scope revoke SC-… --reason
  done`. `kanbanr scope list` shows what is in force; `kanbanr scope renew SC-… --for 4h` extends
  one. Revoking a scope stops the agent on its next tool call and never restricts you, and deletes the
  agent's `worktree-agent-*` branch when it is merged;
- never issue scopes from inside an agent: an agent's worktree refuses it;
- put your own worktree, for a merge or a finished item, under `.claude/worktrees/` too, with a
  name that does not start `agent-`: only `agent-*` worktrees are refused without a scope.

A build scope needs its item at the build stage and Kanbanr's hooks installed
(`kanbanr git install-hooks`, which adds the pre-push hook, and `kanbanr hooks install`, whose
Claude Code hooks tell an agent from you). It finds or makes the item branch;
the claim switches the agent's worktree to it.

As the coordinator you:
- put the role's table in every brief, word for word, with the item, its branch and its todo-list
  — the printed brief is that table;
- have build agents record their own progress, so the board never lags the code; and when you look
  at an agent's branch, bring its item's tasks up to date at once, never waiting for its report.
  `kanbanr scope drift` (and the Stop hook) names an agent branch ahead of its item's tasks;
- tell each build agent, in its brief, to run the project's formatter and linter (the commands its
  `make ci`, CI design or README names) before each commit, and to fix what they report on the
  item's branch. Unformatted code found later costs a follow-up item.
- take back every question and every piece of work outside the brief: the agent reports it, you
  decide or ask the user, it never decides a design question itself. A refusal an agent reports is
  the same: decide it or ask the user, never widen the scope to get past it;
- **report changes, not events.** Reply to a status line, monitor event or agent message only when
  it changes what the user knows: a task landed, a failure, a stall, a decision waiting, the work
  done. Gather what arrives together into one message. Send nothing for a report that repeats one
  already given. Never write 'already reported'.
- **put rework on the board before it starts.** Add each piece as a task on the item's todo-list
  first, so the item never reads as finished while someone works on it. A build scope is refused
  for an item with no open task.
- give no agent a verdict to record, a stage to move or anything to push; those stay yours and the
  user's. When a scoped agent finishes an item's last task, the item stays where it is: you move it.

A sub-agent is not a way round the method: it works inside the same gates, on the same branch rules,
and what it records is checked like anything else. Every write and commit it makes is recorded as
the user, by the agent for its item (`Agent-Scope:` on the commit).

### Builds: through `kanbanr build`

Several agents building on one machine share its CPUs, memory and caches. Kanbanr co-ordinates
them (FTR-062); its state stays on the machine and in the git directory, never on the board.

- **Run every cargo and npm command through `kanbanr build run --`** (`kanbanr build run --task
  CODE/TL-001/T3 -- cargo test -p core`). It waits for one of the project's build slots (default:
  2 vCPUs kept free, 5 jobs a slot), a task on the critical path first, runs the command with the
  slot's job cap and the project's own compiler cache (sccache, with every worktree as a base
  directory), and records the wait and run time in the build log. An agent's scope names its task,
  so `--task` is only needed outside one.
- **Check with `kanbanr build check` (the task tier) before marking a task done.** It runs only the
  checks the change touches, cheapest first: fmt and clippy of the changed crates, a compile of
  their dependents, the changed modules' tests, and the web or docs checks when those changed.
  `kanbanr build affected` shows the list and why, without running it.
- **Queue a finished branch with `kanbanr build queue add <CODE|CODE/TL-001/T3|branch>`** instead of
  merging it by hand. As the coordinator, run `kanbanr build queue run` in the background with a
  watch on its log: it merges each batch onto the target's tip in its own worktree, checks the
  result, and moves the target only when green. A build scope may add to the queue, never run it.
- **The release gate stays `make ci`,** once per release. `kanbanr build bench` measures cold, warm
  and task builds before and after; run it alone.
- `kanbanr build status` shows the slots, who holds them and who waits; `kanbanr build stats`
  the wait and run times. Settings: `kanbanr config build`.

### At the integrate role

Before the move:
- fold the Design into each doc in `affects_docs` and each board doc linked under `Affects docs`,
  describing it as built (`docs_updated` reads both); mark a linked doc the Design only reads
  `unchanged` on its list line, and it needs no change;
- build every document the item names and finish every task: the board docs in `affects_docs` or
  linked under `Affects docs`, and the repository docs its Design lists there. **docs-folded** is
  offered only once every task is complete and every doc linked under `Affects docs` (board or
  repository) has changed; until then the Review page does not offer it and `kanbanr check` names
  what is missing. A later commit on the item's branch that changes shipped code or a doc the item
  names lapses the sign-off; one that changes only tests, or docs the item does not name, leaves it
  standing. So fold first and commit no shipped code to the branch after asking;
- settle the **texts to check** before docs-folded is offered. They are the docs and items that name
  a flag, route, setting, stage, status or file the item changed and have not changed since
  (`kanbanr check` lists those left under "Texts to settle"; `kanbanr drift` lists them for the
  board; a merge prints them on stderr). A flag says what to read, never that the text is wrong.
  Read each against the change. If it is right, `kanbanr prepare text <CODE> <TARGET> --still-right
  --why "what you compared"`. If it is wrong, correct the text as part of folding the design, or
  file a correction and run `kanbanr prepare text <CODE> <TARGET> --correction <CODE>`. Edit a
  flagged text only to correct what it says, never to make its flag go away. Never edit a flagged
  text, or another item's spec, to clear a flag. Only your recorded check settles it. Kanbanr keeps
  the flag open after an edit and shows the person the edit and its diff. Another item's approved
  spec is refused to you; return a proposed change, do not edit it. The record carries who settled
  it and at which revision; a new commit that names the text again, or a later edit to it, puts it
  back among those left. The person never fills these in. The monitor shows the last background run
  with its age; `kanbanr drift` is still the authoritative, current read before a docs-folded
  sign-off;
- say **docs-folded** is waiting for the user's sign-off on the Review page only once it is offered,
  which is once no text is left to settle.

With the git model on, entering the integrate role (`kanbanr move <CODE> <status>`) merges the item
branch into its line, `--no-ff`, with `Refs: kanbanr:<CODE>`. If the merge would conflict, the move
is refused and the item stays where it was: merge the line *into* the item branch, resolve, commit,
and move again. Never rebase. `kanbanr git doctor` names any disagreement between the board and the
branches; fix it before going on.

### At the release role

- A release moves through its stages with `kanbanr release promote <V> [stage]`. By default the
  first stage makes `release/<V>` and the last, production, is the cut: Kanbanr brings main up to
  the release (a fast-forward, refused with nothing changed if main has commits the release lacks)
  and tags the version.
- Stages can follow the tag (`tag_passed`): the stage holding `tag` is the cut and ships nothing;
  each later stage is the user's confirmation (`kanbanr release promote <V> --note …`, or the
  Releases page), and the last one ships. **Report where the release is and what the tag's CI
  result is; never confirm a stage, start a patch from a failed tag, or record the result for the
  user.** Those are their verdicts.
- Turning releases on (`kanbanr config cadence --releases on`) with no stages named gives
  `candidate`, `main` and `tag` with their gates; `--has-ci on` makes `tag` also require a passed
  `ci` result. A board that already had releases on keeps `candidate, test, staging, production`,
  where `test` and `staging` do nothing: configuring a stage that has no condition and no action
  prints a warning and `kanbanr release stages` marks it `does nothing`. Tell the user; don't
  remove the stage for them. `kanbanr config cadence --release-stages candidate,main,tag` moves an old board to
  the three.
- Stages can act (`kanbanr release stages`, `kanbanr config release-stage`): each may require
  `items_finished`, `prepared`, `main_at_release`, `pushed`, `items_merged` (every planned item at the integrate
  stage or later), or name earlier stages in `--after` (the release must have been promoted into each), and do `branch`, `prepare`,
  `move_main`, `tag` on entry. A refusal lists every missing condition with its fix; nothing changed.
- Before Promote to main, every planned item is integrated into the release: move it to its
  integrate status from the project folder. That merge needs no `--override`. Under the git model
  Kanbanr asks `items_merged` of the stage that moves main (or the cut) when no earlier stage does;
  `release stages` and the plan show it as `items_merged (implied)` (DEF-077).
- **Before a candidate's release sign-off, run the walkthroughs** (FTR-037):
  `kanbanr walkthrough run walkthroughs/<process>.md` drives the guide headlessly on a scratch
  project inside a fence, takes each decision on the scratch board as the scripted person, and
  prepares its checks on this board as one batch. Tell the person the batch waits on the Review page
  (**Confirm all N**) and read `findings.md` with them; file items from findings only when they
  agree. A runbook is a board doc under `walkthroughs/` whose first fenced yaml block holds the
  steps. Draft one from a guide: each "you say" becomes a `say` step in the guide's words; each
  monitor decision a `decide` with the `offer` the guide names (page and button); each push a `push`
  to `code` or `board`; each manual check a `check: MT-n` defined under `checks` with its item,
  requirement and exact test name; the setup interview's answers go under `answers` as
  `{match, pick}` rules, `{board_remote}`, `{code_remote}`, `{monitor_url}` and `{today}` filled in
  by the run. `kanbanr walkthrough lint <doc>` before the first run. A run acts only on a board
  inside a fence and copies nothing of the person's configuration beyond their rules, settings and
  credentials into its own folder.
- **A release prepares itself.** The stage with `prepare` commits the version files, the dated
  changelog heading and a notes draft onto `release/<V>` (`kanbanr config release-prepare`). Never
  make a feature item to prepare a release. When the release-prepare configuration changes after
  a release entered candidate (version files added, a changelog or notes path set), the Releases
  page offers **Promote to candidate again**, which redoes the preparation on `release/<V>`;
  `kanbanr release promote <V> --plan` shows the same under `again:`. Tell the person what it will
  redo; the promotion is theirs, never yours.
- **The notes are read and edited from the release.** They live on `release/<V>`, not in the
  checkout: `kanbanr release notes <V>` shows them and where they are; `--file F` (or `-`) or
  `--edit` commits new text there, nothing checked out, until the cut. When the user asks where
  the notes are or wants them changed, use this — never a fix item, never a checkout of
  `release/<V>`. The Releases page shows them too, with Edit on a write-enabled monitor. Write the
  notes and the changelog section together: `kanbanr release notes <V> --file notes.md --changelog
  section.md`. Candidate fills the section from what ships (or says why it cannot); rewrite it for
  readers with the notes. A changelog body may carry its own `## [N]` heading or not; one write
  leaves one section and removes any copies. Never open a fix item to change the changelog or the notes of a release
  under test.
- **A merge sends a promoted release back.** When a move merges an item into a release that is past
  candidate, Kanbanr sends the release back to candidate and says so. Tell the person, in one
  message, what the Releases page now offers: update the notes, run the gate again, promote to
  main, push and wait for CI, then cut. Confirm no stage yourself. A release that is tagged and not
  shipped refuses the merge and needs a patch release.
- **The date follows the release.** Entering the stage that moves main dates the notes and changelog
  today. If main moved earlier, the cut's plan warns: run `kanbanr release redate <V>` before the
  cut, and say to push main again if it says so.
- Plan items into a release before promoting it: a release with nothing planned is refused. So a
  release starts with `release add`, then `release plan <V> <CODE>…`, then promoting it to its
  first stage (candidate), which makes `release/<V>`; `release add` has no `--branch`. When a
  sprint is running, plan the item into it too (`kanbanr sprint plan <SP> <CODE>`) unless the person
  said otherwise; `release plan` names the ones it missed. A promotion held for a merged item names
  the sign-off it lacks: send the person to the Review page; never record it.
- Check with `kanbanr release promote <V> --plan` and tell the user what it still needs; the
  promotion itself, the cut included, is theirs, on the Releases page. **The user pushes main and
  the tag**, by hand, in this order: Promote to main, push main, CI, record the result, Cut, push
  the tag. Give that order when asked about pushing, and say nothing needs pushing before Promote
  to main. A cut that requires `pushed` waits until main is pushed (and CI has run on it).
- **A stage taken by mistake is undone by the person** with `kanbanr release undo <V> --reason …`
  while nothing is pushed or tagged: it steps back the newest stage only, and deletes
  `release/<V>` when it made the branch and every commit on it is Kanbanr's. You never run it.
  After a push or a tag, the way on is a patch release.
- **Remote CI belongs to the release, not to an item.** Never give an item a task or a test that
  needs the remote CI service (such as "check CI on the remote"). It would block Promote to main,
  which CI needs first. An item's tests run on this machine. The remote run is the release's `ci`
  gate, recorded after main is pushed.
- **Tests checked later.** After main is pushed and CI has run, read the run and record each later
  test's result (`kanbanr test <CODE> <R-n> <test> green --rev <sha>`). If the cut's plan lists
  untested requirements (`untested_accepted`), write a "Not verified in this release" section into
  the notes (`kanbanr release notes <V>`) and tell the person the cut waits for their acceptance on
  the Releases page. Never accept it yourself.
- **A CI result is the user's to confirm.** A stage that requires `gate_passed` needs a recorded
  passed result for the release tip. Kanbanr never asks a server. You may read the CI's result
  with your own tools; then `kanbanr prepare gate <gate> --passed|--failed --commit <sha> --url
  <the run>` puts it beside **Record result** on the Releases page, and the person confirms it
  there with one click. Say where: the **Record result** form above the Cut on the Releases page,
  with the gate, the run's link, and Passed or Failed. When it is missing, say what the plan names
  and where it waits. **Never run `kanbanr gate record` yourself**, and
  never prepare a verdict you did not see.
- **Prepare a gate result where a release stage asks for that gate** (`kanbanr release stages`).
  If `prepare gate` warns that none does, tell the person it is under **Prepared, not required**
  on the Releases page; it is recorded either way (DEF-095). A prepared result goes stale once its
  release is cut after it, or its branch moves past its commit: prepare it again on the new tip.
  An answered record names its release only by the tag commit, so `kanbanr prepare list --all
  --release <V>` can miss an answered one whose commit is only on `release/<V>`.
- **A release whose tag stage is last reads as tagged until its tag workflow has passed
  (DEF-049).** After the cut, tell the person to push main and the tag, then watch the workflow the
  tag started. When it ends, `kanbanr prepare gate <gate> --passed|--failed --commit <the tag's sha>
  --url <the run>` puts the result beside **Record result**; the person's one click records it and
  ships the release. Never record it, and never report the release as shipped before then. If the
  run failed, the release stays tagged: prepare it as failed and name the patch release (`kanbanr
  release add <V> --patch-of <P> --from-failed-tag`) as the way on. A re-run that passes is
  prepared the same way and ships it.
- A patch is `kanbanr release add <V> --patch-of <P>`: `release/<V>` is made from `<P>`'s tag. A fix
  integrated into a release branch reaches the line through `kanbanr git forward <V>`. When a move
  or a promotion says it is needed (`next, for the agent: …`), run `kanbanr git forward <V>` yourself
  at once, and tell the user what merged: from, into, the commit. It is a local merge; the user
  still pushes. If it reports a conflict, nothing changed: say which files conflict and ask how
  to resolve them. Never hand the user the command. A patch starts at candidate when created; tell
  the person, and ask for the confirmation in conversation.
- A patch's notes list only its own items, after one line naming its parent with a link to the
  parent's notes (DEF-078). Its draft is redrafted when the fix merges. Read it and rewrite it with
  `kanbanr release notes <V> --file <file>` before the cut.
- In the sprints-only model, `kanbanr sprint close <SP>` is the cut: main fast-forwards to
  `sprint/<SP>`, tagged with the sprint's code.
- **Closing the sprint: leftover branches.** After `kanbanr sprint close` (and after a cut), run
  `kanbanr git tidy`. If it lists branches, ask once with AskUserQuestion: one question, "Delete
  these N merged branches?", the list in the preview, options Delete / Keep. On Delete run
  `kanbanr git tidy --yes` and report what went, with each tip. Never ask per branch, and never
  delete a branch by hand with `git branch`. It is local only; the user prunes remotes. If tidy
  names a scope still in force for a finished item, revoke it (`kanbanr scope revoke …`) after the
  tidy.
- **Designing CI or a release workflow.** Design the pipeline with the first release, or when the
  user asks. The book's page *Designing CI and the release workflow* says the same; never point
  the person at a source path. Make it an item with its own definition: propose
  separate stages (lint, test, build, then scan and publish in the release workflow), each a job
  that can be rerun alone, passing what it built to the next as an artifact; caches keyed on the
  lock files and saved from main only; a timeout on every job; a superseded run cancelled; and the
  speed-ups the page lists for the project's stack. Ask, as one multi-select question, which
  stages to start with. Keep the first pipeline small by platforms and checks, never by merging
  stages. Ask the user which checks their plan and settings allow
  (you cannot see their account) and leave out any they cannot run; make the release description the
  notes Kanbanr drafted (`kanbanr release notes <V>`), never a list generated from commits; add a
  manual trigger that runs everything up to publishing and publishes nothing, and ask the user to
  run it before the cut; run each check once per commit; and test the built product the way a
  person will use it. Name no remote server or CI product that the project has not already chosen.

### Carry-over

`kanbanr sprint close <SP> --carry-to <next SP>` carries the unfinished items and keeps their
branches. Kanbanr merges the next sprint's branch into each carried item's branch (a catch-up, never
a rebase); a conflict is reported for that item and its branch is left as it was, for you to resolve
on the item branch.

### Who merges, who pushes

`kanbanr git model --sprints on|off --releases on|off` shows the model for a cadence, and
`kanbanr git model` the one this project follows:

| Cadence | Items branch from and merge into | Production moves at | Kanbanr merges (with the git model on) |
|---|---|---|---|
| neither (trunk) | main | the integrate merge | each item branch into main |
| sprints only | `sprint/<SP>` | the sprint close | item branches into `sprint/<SP>`; `sprint/<SP>` into main at the close; the sprint into carried items |
| releases only | `integration` | the release stage with `move_main` (by default the last) | item branches into `integration`; `release/<V>` into main at its `move_main` stage; tagged at the cut, after main is pushed if the stage requires `pushed` |
| sprints and releases | `sprint/<SP>` | the release stage with `move_main` (by default the last) | item branches into `sprint/<SP>`; `release/<V>` into main at its `move_main` stage; tagged at the cut, after main is pushed if the stage requires `pushed`; the sprint into carried items |

Kanbanr commits only its release-preparation commit on `release/<V>`.

With the git model off, Kanbanr merges nothing and the model is a description. The **code**
repository is never pushed, by Kanbanr or by you: the user reviews and pushes, in every row. The
board's own remote is a different repository, which Kanbanr syncs after each write as its push
policy says (`kanbanr remote push-policy`).

### Each milestone ends with a compliance review

Review the architecture as a whole: every component has a board doc that describes it as built,
its front matter (`items`, `adrs`, `covers`) is current, and the views are updated. `kanbanr trace
<MS> --zachman` reports a column nothing in scope answers. The gaps `kanbanr catalog` lists, and
each applying row whose source is missing or a stub, are part of it. So is
`kanbanr catalog baseline`, which names the system rows changed since the baseline was accepted:
prepare the re-acceptance (`kanbanr prepare system-baseline`) when the system design moved on
purpose; the person accepts it on the Review page. See "Architecture docs stay as
built" below.

## Code points back at the item that justifies it

One item, one branch, and every commit says what it serves. Do not commit on the default branch,
and do not start work without a branch — the branch is how everything else knows what you are
working on, including the commit check and the test capture.

```
kanbanr start FEAT-046            # branches feat/FEAT-046-<slug> and moves the item to active
kanbanr commit -m "feat(x): …"    # fills in `Refs: kanbanr:FEAT-046` from the branch
kanbanr commit -m "…" --ref R-2   # better: the requirement this change exists to satisfy
kanbanr finish                    # refuses while tasks are open or requirements unproven
```

`start` moves the item to the status whose gate makes the branch (`on_enter: [branch]`). With
the default workflow that is the first active status; under a phased workflow such as TOGAF it
is Implementation. If the item is further back, `start` names the stages in between: move it
through them with `kanbanr move`, since each has its own gate. With the git model on, `start`
branches from the line of integration `kanbanr git model` names, not always from main (see "The
method by stage role"). In a folder that isn't a git repository, `start` moves the item without a
branch. `finish` ends at a terminal status the
workflow allows from where the item is, and when every task is done the item advances there by
itself, unless that status's gate isn't met.

- Reference the **requirement** (`kanbanr:FEAT-046/R-2`) or the **task**
  (`kanbanr:FEAT-046/TL-001/T3`) when you know which one the change serves; the item alone is the
  floor, not the goal. One commit may reference several items — a cross-cutting change needs no
  artificial split.
- **Never** pass `--no-verify`. If a commit genuinely serves no item, say so on the record:
  `[no-ref] <why>` in the message passes the check and leaves the reason in git history.
- `spike/<name>` branches are for exploring. Their output is a **change to a definition**, never
  merged code — `kanbanr finish` refuses them.
- `kanbanr git install-hooks` puts the checks in the repo (an existing hook is kept and chained
  with `--force`). The board's own data folder is exempt: Kanbanr authors those commits itself.
- Other tools use the same hooks. When `kanbanr doctor`, `kanbanr git status` or the session start
  names a Kanbanr hook another tool replaced, a hook manager's `core.hooksPath` bypassed, or a
  Claude Code hook dropped from the settings, run the fix it names and tell the person. Never
  delete the other tool's hook: `install-hooks --force` keeps it as `<name>.pre-kanbanr` and runs
  it first.

## Tests are evidence, not intentions

Work test-first: create each test entry as `planned`, set it `red` when the failing test exists,
and `green` only when it actually passes. Flip states in the same bundle as the task update, never
as an afterthought. A requirement with no test is not ready, and an item is not done because its
checkboxes are ticked — it is done when its requirements have passing tests.

**A green is recorded by the run, not by you.** A PostToolUse hook reads the output of every test
command you run and flips the tracked tests to match what actually happened, stamped with the
project revision it was observed at. So:

- Name the test entry exactly as the runner prints it (`cart::retains_for_seven_days`,
  `src/cart.test.ts`), or the run cannot find it. Run tests so the hook can read them, and name
  tracked tests as the hook reads them: cargo `module::tests::name`; Vitest with
  `--reporter=verbose`, `src/App.test.tsx > title shows the basket item count` (its duration is
  kept as the test's last duration); pytest with `-v`, `tests/test_x.py::test_y`; unittest with `-v`
  (`python -m unittest -v`), `tests.test_basket.BasketTests.test_add` (module, class, method;
  pytest names the same test `tests/test_basket.py::BasketTests::test_add`, so name it as the
  runner the project uses prints it); Playwright with `--reporter=list`,
  `e2e/basket.spec.ts › kept basket › basket is kept after the browser is closed and reopened`
  (project and location dropped, its duration kept; the titles alone also match). Vitest's default
  reporter and Playwright's `line` and `dot` reporters print no per-test pass line, so a run under
  them records nothing. Settle that form before you ask for approval (below).
- At Design, check each tracked test name against the runner the project uses and one of these
  forms. A runner outside them (go test, Jest, Maven) records nothing; cargo nextest's lines and
  its JUnit reports are read from Kanbanr 0.8.0 (FTR-058), under the names cargo test prints, with
  each duration kept. Say so in the Design and ask before choosing it. When the hook says it read
  no test result from a run, rerun in a form it reads; never set the test by hand.
- `kanbanr report --tests` lists the slowest tests and those that slowed most since the last
  shipped release, from the kept durations; a `cargo test` run keeps results and no durations.
- `make test` runs nextest when it is installed (`cargo install cargo-nextest --locked`). On a
  Kanbanr older than 0.8.0, which does not read nextest's lines, run
  `KANBANR_TEST_RUNNER=cargo make test` when the run's results should be captured.
- In Kanbanr's own repository, `make ci` runs its heavy steps (cargo, the monitor build, the
  image build) under the machine's build lock (`flock ~/.cache/heavy-build.lock`) and a memory cap
  (`systemd-run --user --scope`, 60% of memory unless `KANBANR_CI_MEMORY_MAX` says otherwise), with
  `CARGO_BUILD_JOBS` leaving two CPUs free: a second heavy build on the machine waits for it rather
  than racing it. Start it bare.
- A test run through `rtk` is read only when run bare or as `rtk proxy …`: plain `rtk` condenses
  the output, and the hook then says how many results it read and that the rest may have been
  cut. Rerun it in one of those two forms; never set the missing tests by hand.
- **Never** set a test `green` by hand to make `check` pass. If the hook did not record it, the
  test did not pass — say so instead.
- A green recorded at an older revision is reported as **stale evidence**: the code has changed
  since anything proved that requirement. Re-run rather than re-assert.

`kanbanr check FEAT-001` before calling anything done: it reports what the item has not said and
what it cannot yet show. `kanbanr tests`, run from the project folder, reconciles the board's
evidence with the code: results whose test is gone (vanished, with the revision last recorded and
a likely rename), greens at a revision that never held their test (misattributed), tests never run
or failing, unproven requirements on finished items, open manual checks per item and per release,
and finished items with no definition. Run it before a sprint close or a release and after
renaming tests. For a vanished result with a rename hint, propose the rename as a definition edit
and tell the person the approval will lapse; `--write` returns what is truly gone to `planned`.
For a misattributed green, re-run the suite on the current branch so the hook stamps it again.
Never record a manual result to clear the list. `kanbanr doctor` carries the counts. Mark a check
a person performs as `kind: manual`; it is exempt from the sweep, so use it only for what a person
judges (below).

**A manual test's result is the person's, recorded on the monitor.** A manual test that is not
green waits on the Review page, under **Manual checks**, with its requirement and the check to
make; the person does the check and clicks Passed or Failed there. Tell them it is there. **Never
give them a `kanbanr test` command to run**, and never record a manual result yourself: Kanbanr
refuses it. If they tell you the result in the conversation, prepare it with
`kanbanr prepare test <CODE> <R-n> "<test>" --passed|--failed --source "conversation: <what they
said>"` and tell them to confirm it on the Review page. To retire a check left on a shipped release
that they will not judge, prepare `--retired --note "<their reason>"` instead; a retirement is theirs,
never passed, and only they confirm it. A failed check is recorded red; ask the
user whether to file a defect, and file one only when they say so. A manual check opens at the
item's build stage; never prepare one before.

**At most one manual test per item, and only for a person's judgement** (does this read well, is
this confusing): the item's one **judgement test**. Name it `manual: <what the person judges>`, for
example `manual: the person judges whether the Releases page reads clearly to a newcomer`. Anything a
run can observe (a file, a list, a checksum, an exit code, a push, a tag, a page's text or a button)
is a unit, integration or walkthrough test, never a manual one. `feature define` refuses a second
manual test, a manual test without the `manual:` prefix, one whose wording names something a run can
check (it names the kind to use instead), and one that does not say what the person judges.
**A judgement test never holds an item**, Completed included: the person is asked it once per
release, at the cut, among the requirements they accept untested, or when they see the thing in a
walkthrough. `kanbanr doctor` warns about an item whose manual tests break this rule. A test of kind `walkthrough` is only for what a kanbanr runbook can observe on
the board, the monitor or the remote: a button the monitor offers, a decision taken with nothing
typed, a question the agent asked or did not ask, a board claim, a tag on the remote. Name it
`walkthrough: <what the run shows>`: automated evidence, proved by
`kanbanr walkthrough run <runbook doc>`, never asked of the person, and never searched for in the
repository (FTR-037). `kanbanr check` says so for one not yet green. **The product's own behaviour
is never a walkthrough test.** A runbook drives kanbanr, not the project's app, so a page, an API
or a stored value of the project is proved by a test in the project's own runner (unit,
integration or end-to-end), or, when only a person can judge it, by the item's one manual test.

**A test the person named keeps its kind and its name.** When the person asks for a test (a
manual check of the basket page, a test with this wording), record it with the kind and the words
they gave. If you think another kind fits better, say why in a question before you record it, and
record what they choose. Never change it afterwards on your own: after approval a change of kind
or name lapses the approval, so propose it and make it only when the person agrees.

**Settle test names before asking for approval.** Name every test in the form the project's
runner prints and capture reads (the forms above), with the runner and its reporter chosen. If
the project has not chosen its test runner yet, ask that (one AskUserQuestion, the option capture
reads recommended first) while you draft the definition, before the approval request, never after
it. A test named in another form is renamed before you ask: the same rename after approval lapses
it, on every item that holds such a name. Apart from the item's one manual test and a
`walkthrough:` test, a test is something the project's runner runs and capture reads, a chore's
check included. It is never a kanbanr command (`kanbanr doctor`,
`kanbanr check`) or a shell line: no runner prints those, so capture records nothing and the name
has to change later. A chore that adds a changelog is checked by a runner test, such as one
asserting the file has an Unreleased heading. A check only a person can judge is the item's one
manual test.

## Every change points back at the reason for it

`kanbanr trace <G-2 | FEAT-046 | FEAT-046/R-2 | doc.md>` goes **down** — requirements, tests, documents,
decisions — and ends with the gaps, which are the point of it. `kanbanr why <file>:<line>` goes
**up**: the annotation on the line, else the trailer of the commit that wrote it, then requirement
→ goal → charter purpose. A line nobody claimed is reported as exactly that.

- **Annotate the unit that owns the behaviour**, not every line: `// … (FEAT-046 R-2)` on the
  module, function or test. The trailer is the precise link; the annotation is the one that
  survives the refactors that destroy `git blame`.
- **Architecture decisions are documents, not items.** `kanbanr adr new "…" --affects FEAT-046
  --driven-by FEAT-046/R-2 --quality Reliability` scaffolds Context, Decision, Alternatives,
  Consequences and Compliance. Fill them in — `adr list` reports which are still unwritten, and
  doctor warns about a missing Decision or Consequences.
- **A decision is the user's, never yours.** Draft it as `proposed` (the default — never pass
  `--status accepted`), then say it is waiting. The user accepts or rejects it on the Review page,
  exactly as they approve a definition. Accept is refused while a section is unanswered; the verdict, who gave it and when
  are recorded on the decision and in the activity log.
- The links live **on the decision** (`affects`, `driven_by`); the item's view is derived, so it
  can never disagree. `kanbanr adr supersede ADR-0007 --replaces ADR-0003` writes both sides and
  names the items now standing on an overturned decision. Deciding is *work*: it is a task on the
  item that needed the decision, and the ADR is its output.
- A commit may add `Docs: design/mirror.md` and `ADR: ADR-0003`; both are checked against the
  board like any other reference.
- `kanbanr trace <MS-006> --zachman` reports which of the six columns nothing in scope addresses.
- **Diagrams draw, or the item does not move.** A `diagrams_valid` gate refuses a move while the
  spec or a doc in `affects_docs` has a Mermaid diagram the lint rejects; `kanbanr doctor` lists the
  same problems first, so fix them there before calling the item done.
- **The method is on by default.** Every built-in process asks for the Design and its
  `design-review` at the build stage, and `docs_updated` with `docs-folded` at the integrate stage
  (`kanbanr config method` shows where). Never turn a part off yourself: it is the user's choice,
  through `kanbanr config method --off <part>`.
- **Architecture docs stay as built.** Keep one board doc per component, describing it as it is,
  with front matter `items`, `adrs` and `covers`. Before an item is released, fold its Design into
  each doc in its `affects_docs`; a `docs_updated` gate refuses the move until each changed since
  the item entered its stage. End each milestone with an architecture compliance review.
- **Every reference in a spec, doc or ADR is a live link** — the board checks them:
  `[FEAT-012](/p/<project>/feature/FEAT-012)` (a requirement: `…/feature/FEAT-012#R-2`),
  `/p/<project>/milestone/MS-004`, `/p/<project>/charter#G-1`, and
  `/p/<project>/docs/file/<path>` for an ADR or a doc. A code in prose is linked too, but a link
  says you mean it. A file in the code repository is not a board doc: link it by its path under
  `docs/` (`[docs/guide/using/processes.md](docs/guide/using/processes.md)`), never as a
  `/docs/file/` link. The monitor opens it at the item's position and `doctor` checks it there; a
  path in backticks is listed but not checked. A design's **Affects docs** list is made of these
  links. `kanbanr doctor` reports any that point at nothing — fix them before
  calling the item done. `kanbanr trace <doc.md>` shows what a doc names and what links to it.

## Where the rules live

The board is the system of record for the project's **reasoning**; `CLAUDE.md` is a pointer at it;
this skill is the method; the hooks are enforcement. Each fact lives in exactly one of those — a
fact in two places drifts.

This skill carries the method ("The method by stage role"). A personal or project instruction file
that restates it is unnecessary, and it drifts from the tool. If one disagrees with the board's
gates, tell the user what differs and ask which holds.

- `kanbanr claude sync` writes a marked block into the project's `CLAUDE.md` with its purpose,
  goals, non-goals and constraints, and regenerates that block whenever the charter changes.
  Everything outside the markers belongs to the author. When it changes the block on the default
  branch, commit `CLAUDE.md` alone with `[no-ref] refresh the kanbanr block`; the same holds for
  any other tool's generated block (Katalogr's, say), committed alone with a `[no-ref]` reason. On
  an item's branch it goes in that item's next commit. **Never hand-copy the charter into instructions** —
  reference it.
- `kanbanr hooks install` registers the hooks for **this project** (`<project>/.claude/settings.json`),
  not the machine; `--global` is the opt-in. A checkout with no board carries none of them.
- Prose is surfaced, never enforced. Non-goals appear as context so you do not propose against
  them; nothing blocks on them, because a guard that has to interpret is a guard that misfires.
- Documentation written loose in a code repository is **denied** by a hook, with the
  `kanbanr doc add` equivalent named. What the repository ships (README, CHANGELOG, `docs/`,
  CONTRIBUTING, a doc-site source) is allowed.

## Read what this project already learned, before you start

`kanbanr lessons --for FEAT-001` — run it before starting an item, not after something goes wrong.
The SessionStart hook prints the most-believed ones for the project as a whole.

- **Record one when you learn it**, not at the end:
  `kanbanr lesson add "…" --kind pitfall --from FEAT-043 --evidence "what actually happened"
  --tags mirror`. Without evidence it is an opinion; say what happened.
- Recording the same lesson twice **affirms** it instead of duplicating it — repetition is evidence.
- **Confidence decays.** A lesson nobody reaffirms fades and eventually retires, so the list stays
  short without pruning. `kanbanr lesson affirm L-1 --note "held again on FEAT-050"` when it holds.
- **Say so when one is wrong**: `kanbanr lesson contradict L-1 --note "…"`. Contradiction costs
  more than affirmation gains, and a retired lesson is kept as a record rather than deleted. Being
  wrong later is normal; leaving a stale lesson to mislead the next session is not.
- A defect's `--root-cause` is usually a lesson waiting to be written. Write it there and then.

## Look back at a wave before starting the next one

When a milestone finishes — or every couple of weeks — run `kanbanr retro <MS-00x> --write`. It
reports what the board recorded (scope growth, defects and escapes, cycle time, rework, evidence
at completion, estimate vs actual) and writes it to a document with an empty narrative section.

- **Fill in the narrative from the numbers.** It may explain them; it may not contradict them. The
  two sections stay separate so a reader always knows which part the board vouches for.
- A wave grows for three reasons and the board can only tell them apart if items say so: a defect
  records `--introduced-by`, and work sliced off an existing item records
  `kanbanr split-from FEAT-new FEAT-parent`. Anything else lands in "added without a recorded
  cause", which is the honest bucket, not a spare one — keep it small by recording as you go.
- The Stop hook surfaces a finished wave whose retro is unwritten. Write it, or say in one line
  why it is not worth one.

## What the work actually cost (measurement)

Every status change is appended to the item's history, so flow numbers are derived rather than
claimed. `kanbanr report --since 14d` gives throughput, cycle time (p50/p90), rework
(done → reopened), the defect escape rate and how many requirements are proven by a green test.

When a defect is found, record where it came from:

```
kanbanr defect FEAT-042 --severity high --introduced-by FEAT-031 --found-in production \
  --root-cause "the cutoff was compared as text"
```

Whether it **escaped** is derived, not asked: it escaped if the work that introduced it had
already been called done. Do not claim an escape rate anywhere else — quote the report or say the
board cannot answer yet.

## The prime directive: one system of record

**Kanbanr is the single source of truth for everything about the project's activity.** The ONLY
project information allowed to live outside Kanbanr is the raw conversation transcript itself.

- **Never** track project work in an ephemeral / in-session todo list. Do not use the session
  scratch todo for project tasks. Instead, create a **persistent todo-list on the relevant
  feature item** (`kanbanr todo add …` then `kanbanr task add …`).
- All scope, specifications, progress, task status, decisions, and documentation go INTO kanbanr.
- Because everything is persisted, the project's state is fully **recoverable and resumable**
  across sessions — nothing is lost when a session ends.

## Where documentation goes (default: Kanbanr, not the working folder)

Every document goes into Kanbanr, **whether the user asked for it or you are creating it on your
own initiative**, unless the user asks for it to be stored in the project folder. Decide where a
doc goes **before** creating any file:

- **Default → Kanbanr docs.** Design notes, architecture, decisions/ADRs, research & investigation
  write-ups, plans, runbooks, how-tos, guides, meeting notes, reports: write them with
  `kanbanr doc add <folder>/<name>.md` (create folders with `kanbanr doc folder …`; images and
  diagrams go there too). Detail that belongs to one piece of work goes in that **feature's spec**.
  Do **not** create `docs/*.md`, `NOTES.md`, `PLAN.md`, `DESIGN.md`, `ARCHITECTURE.md`, `adr/` and
  the like in the working folder.
- **Exception → the project folder, only when the user asks for it there.** Typical cases: the
  user wants documentation as a **deliverable** of the codebase: a hand-rolled mdBook / MkDocs /
  Docusaurus / Sphinx site, a README, a CHANGELOG, contributor or API docs. Once the user has set
  up such an in-repo deliverable, keeping it in sync with later code changes falls under that
  request, but don't put internal project notes into it.
  (Code comments and doc comments are part of the code, not documents, so this rule doesn't cover them.)
- **Don't ask each time.** Default to Kanbanr and say where you saved it (e.g. "saved to Kanbanr
  docs: `design/auth-flow.md`"). The user can ask to have it in the project folder instead.
- **One home per doc.** Never keep the same content in both places; link to the Kanbanr doc path
  from specs or tasks instead of copying.
- **Index every decision.** When an ADR is accepted, add a link to it in the architecture index
  (or whichever view the project's `adr` coverage rule names) in the same session.

## System views from Katalogr (optional)

A doc can hold a `katalogr-query` block, and the monitor draws it when Katalogr is installed. It is
optional: never install, start or require Katalogr for a project, and never put its address in the
board's config (it is `KANBANR_KATALOGR_URL` or `kanbanr serve --katalogr-url`).

- **Write a block** as a fenced code block whose info string is `katalogr-query`, with exactly one
  line: an operation (`structure`, `contracts`, `cycles`, `callers`, `flow`, `impact`, `lineage`,
  `process` or `path`), its arguments (none, one symbol, or from and to for `path`), then flags as
  `--name value`; a word with spaces in double quotes; a flag once.
- **The monitor** asks `katalogr api` at the project's current position and draws the answer; when
  Katalogr is absent, too old, or holds no context for the position, the block shows its source and one
  sentence says why. `kanbanr katalogr status` tells you which.
- **A warning** after `doc add` reads `query block: docs/<path>, line N: <reason>`. The write already
  succeeded: read the reason, and never edit a block only to make the warning go away.
- **The cut** that tags a release saves a snapshot into `docs/releases/<V>/views` only when `katalogr` is
  installed; otherwise it ships and says why there are no views. Read its "repos named" line to the person
  before they push a board that is public.

## Recover & resume (start of every session)

Before doing project work in a new or resumed session, **recover the state from Kanbanr first**:
run `kanbanr board` and read the relevant feature items (`kanbanr feature show …`,
`kanbanr todo list …`). Continue exactly where the project left off; do not restart from memory.

The session start prints a summary sized to fit (`kanbanr recover`): what is in progress, what
waits for the person, the sprint and release. Read `kanbanr board` when you need every item; never
assume an item is absent because the summary did not list it.

**When the summary says "kanbanr's hooks are out of date"**, a newer kanbanr registers a hook the
settings lack. Ask the person once, in one AskUserQuestion: "Refresh kanbanr's hooks now?", with
"Refresh now (Recommended)" and "Not now". On "Refresh now", run `kanbanr hooks install` (with
`--global` when the line says the hooks are in the user's settings), then tell the person to start
a new session, since Claude Code loads hooks at session start. On "Not now", change nothing; the
summary asks again next session. Never install hooks without that yes, and never edit a settings
file yourself.

## Keep the tool updated — before AND after every task

Treat Kanbanr updates as part of doing the work, not an afterthought:

- **Scope first.** Turn requested work into **feature items** with clear `--spec` markdown (and
  milestones as needed) AND a **definition** (see "Defining work" above). Each FI starts in the
  project's default state.
- **Get agreement before building.** Present the decision brief (`kanbanr review <CODE>`) and wait
  for the user's approval. Moving an item into an active status is refused without it.
- **Before starting** a chunk of work on a feature: make sure it has a **todo-list** for this
  effort with its **items**, and mark the item you're about to do as **InProgress**.
- **Spec-staleness check:** when moving a feature item **from `Deferred` into any active state**
  (anything that is not Completed and not a no-op state), first **review the feature's
  specification for staleness** and update it if it no longer reflects reality — *before*
  proceeding with the work.
- **After finishing** a task: mark its item **Completed**, flip the requirement's test entries to
  `green` once they actually pass, update the **specification** and any **documentation**
  affected, and **move** the feature's status as appropriate. When every task
  across all of a feature's todo-lists is Completed it auto-advances to "Completed".
  On a project with releases, an item planned into a release that has not been cut stays where it
  is, however its last task or sign-off arrives: the cut moves it to its end status. A move of your
  own to an end status needs a `--override "<reason>"`, except the move that integrates the item
  into its own open release's branch (its branch is merged there): that needs no override.
- **Before merging a sprint or cutting a release**, run `kanbanr doctor` and fix every coverage
  rule it lists, so the architecture views describe everything that ships.

## Feature items are permanent

Feature items are the project's work and are **never deleted** — they only **move between
states**. To take a feature out of play, move it to a **no-op state** (e.g. `Out-of-Scope`,
`No Action`, `Not Applicable`), never delete it. (A project that has any feature items therefore
cannot be deleted, which protects work from being erased.)

## Modeling ALL kinds of work (not just features)

A "feature item" is really a generic **work item** — use ONE item type for everything, and convey
*kind* in the title until labels exist (e.g. `Chore: …`, `Refactor: …`, `Bug: …`, `Docs: …`).

- **One-off work** (a feature, refactor, chore, or bug): a work item that moves through states to
  **Completed** once.
- **Implementation-incidental cleanup** (you tidy while building): a **task in that item's
  todo-list**, not a separate item. Standalone/deliberate cleanup (tech-debt): its **own** item.
- **Recurring / routine work** (dep bumps, audits, periodic reviews): a **permanent item that is
  never Completed**, accruing a **new todo-list per occurrence**.
- **Triggered "keep-in-sync" work** (an invariant a change can break — e.g. *SKILL.md and the docs
  must match the system*): when a change affects a documented contract, the sync is part of that
  change's **definition of done** — add a todo-list task and complete it before the item is done,
  or log it on a standing "docs/contract sync" item. Never leave the docs drifting from the code.

**Populate the work-item fields as you scope.** When creating/editing a feature item, set these
(via `feature add/edit` flags or `batch`) so the board is genuinely useful — don't leave them blank:
- `--kind` — `feature` | `chore` | `bug` | `refactor` | `docs` | `recurring` (what sort of work).
- `--priority` — `low` | `medium` | `high` when you know it.
- `--labels a,b` — lightweight grouping/tags (area, component).
- `--due` — only if there's a real deadline.
- `--depends-on FEAT-004,FEAT-007` — other features this one is **blocked by** (validated; no cycles).
Set `--kind` at minimum on every item; it's what lets the board separate features from chores/bugs.
**Pass `--kind` when creating, not after:** where the project maps kinds to prefixes
(`kanbanr config codes`), the kind chooses the code (`DEF-001` for a defect, `MNT-001` for a
chore, a counter per prefix), and a later kind change never renames it by itself. Don't propose codes in the
setup interview: a new project keeps `FEAT-` unless the user asks for kind prefixes.
Renaming keeps the old code as an alias (`kanbanr feature edit <CODE> --code <NEW>`); an alias keeps
resolving everywhere and is never reused, so never hand an earlier code to another item. To bring old
items to the kind prefixes, run `kanbanr feature recode`, show the person the plan, then
`kanbanr prepare recode`; the person confirms it on the Review page (`?group=recode`). Never apply it
yourself: `feature recode --apply` is refused to you in every decision mode.

**Focus vs non-focus.** The dashboard is for **focus** (delivery) work. Recurring/ongoing and
maintenance items are **non-focus background** — keep them OFF the board by putting them in a
**non-displayed status** (e.g. an `Ongoing` status not in `displayed_states`); they still have a
status page and an "other states" link. To set this up: add an `Ongoing` status via
`kanbanr config workflow` with `--displayed-states` that omits it, and move ongoing items there.

## Prefer bulk: bundle changes into ONE call

When you have several changes to make, send them in a single `kanbanr batch` call rather than
many commands. A bundle can include, in one request: new feature items, edits to existing ones
(spec changes, moving milestones, status moves), documentation changes, new todo-lists with
items, and task-state updates. Newly-created items get a `ref` alias that later operations in the
same bundle reference.

```bash
# Pass the bundle on stdin (or --file bundle.json). Codes are server-assigned; use "ref".
kanbanr batch <<'JSON'
{"operations":[
  {"op":"milestone.add","ref":"m1","name":"Auth"},
  {"op":"feature.add","ref":"login","title":"Login flow","milestone":"m1","spec":"# Login\n…"},
  {"op":"feature.move","code":"login","to":"Scheduled"},
  {"op":"todo.add","ref":"s1","feature":"login","description":"session 1"},
  {"op":"task.add","feature":"login","todo":"s1","text":"build form"},
  {"op":"task.state","feature":"login","todo":"s1","key":"T1","state":"InProgress"},
  {"op":"doc.write","path":"design/overview","content":"# Overview\n…"}
]}
JSON
```
Batch op types: `feature.add`, `feature.edit`, `feature.move` (accepts `unapproved`),
`feature.approve`, `milestone.add`, `todo.add`,
`task.add`, `task.state`, `test.state`, `lesson.add`, `doc.folder`, `doc.write`. Operations apply in order; on failure the
response names the failing operation index. The whole bundle is **one git commit** — pass
`--message "…"` to title it (a default is framed if you omit it). `feature.add` also accepts
`source`, `original` and `issue` (for imports; see above), plus `definition`; `feature.edit`
accepts `source`, `issue`, `defect`, `split_from` and `definition` (which replaces the block wholesale — it is authored
whole, not merged). `kanbanr batch --dry-run` validates a bundle and reports what it would do without
writing anything. A field an operation does not accept is refused, naming the operation and the
field, and nothing is written. Sprint membership is not a batch field: use `kanbanr sprint plan`
and `kanbanr sprint unplan`.

---

## How it runs (local-only, no server needed)

Kanbanr is a **local-only** tool: the CLI writes the data folder directly (no server, no login, no
accounts). Each write is a git commit authored by the configured identity; sharing/centralization
is via **git remotes**.

- `kanbanr identity --name "You" --email you@example.com` — set the commit identity (once).
- `kanbanr whoami` — show the identity. `kanbanr activity` — recent changes (from the changelog).
- The data dir resolves from `--data-dir` / `$KANBANR_DATA_DIR` / the nearest `.kanbanr` marker's
  `data_dir` / legacy `./data`. The active project from `--project` / `$KANBANR_PROJECT` / the
  nearest `.kanbanr` marker / the directory name. Markers are found by walking up from the current
  directory. `kanbanr where` prints the board folder in use. Add `--json` for machine-readable
  output.

**Git remotes** (sharing — the access boundary is the remote, e.g. GitHub):
```
kanbanr remote add origin git@host:org/data.git ; kanbanr remote list ; kanbanr remote remove origin
```
Commits are pulled + pushed to remotes after each write. **Merge conflicts are left for normal git
resolution** in the data folder (Kanbanr never auto-resolves).

**The live monitor** is a separate, read-only **view** of the local folder — no auth, localhost:
```
kanbanr serve                       # the monitor is built into the binary; nothing else to point at
kanbanr open                        # open it in the browser
kanbanr open --check [--json]       # is the monitor up, with writes; its Review and Releases addresses
```
`kanbanr serve --board A --board B` shows several boards read-only; it is for a hosted site, never for writing.

## Command reference

### Positions and views

A position is a commit plus a hash of uncommitted changes (`kanbanr position`). `kanbanr view docs`
draws the docs at a position and gives an ID only when the answer is exact: the same position, board
and question give the same ID. `--at <position>` takes a commit position from any branch with
nothing checked out; a dirty position is answerable only while the checkout is at it (exit 6 if no
checkout holds the position, exit 2 for text that is not a position). Show the warnings; never treat
an answer without an ID as repeatable.

The monitor and `kanbanr doc show <path> --at <pick>` read a repository doc at a pick: `main`, `worktree`
(the working tree), an item code, a sprint, a release version or a commit. `--at` here takes a pick,
`view docs --at` a position text. The doc comes from git with nothing checked out; the first line
says what was read.

Setup / configuration:
```
kanbanr project init <name> [--description D] [--statuses A,B,C] [--default-state A] [--displayed-states A,B] [--no-op-states X,Y]
kanbanr project edit <name> [--name N] [--description D]
kanbanr project list
kanbanr project use <name>        # mark this directory as tracked by <name> (keeps the marker's data_dir)
kanbanr position [--json]         # the checkout's position: commit + hash of uncommitted changes
kanbanr view docs [--at P] [--json]  # the docs drawn at a position; an ID only when exact
kanbanr where [--json]            # which board folder this directory uses (+ suggestions with --json)
kanbanr charter show | set --file charter.yaml     # the project's purpose, goals, non-goals
kanbanr facts [show] [--json] | set --languages L --runtimes R --production P --parts P --data D | set --from-file F | vocabulary   # what the project is
kanbanr catalog [show] [--json]   # what the project must document: the gaps, then each row's source and protections
kanbanr catalog baseline [show] [--json]   # the system baseline: state, rows changed since acceptance, rows not pinned
kanbanr catalog baseline init                # pin the applying system rows; the build stage then waits for the person's acceptance
kanbanr catalog baseline accept [--note "…"] # the person's own; refused when an agent runs it. Prepare instead:
kanbanr prepare system-baseline --note "…" --source doc:<path> [--batch <name>]
kanbanr feature design --template [--kind feature|defect|chore|docs|spike]   # a kind's Design skeleton; writes nothing
kanbanr catalog init [--force] [--print] | set --from-file F | add <row> | off <row> --why "…" | on <row>   # the catalog's rows
kanbanr feature define FEAT-001 --template --kind defect   # skeleton for that kind
kanbanr feature define FEAT-001 --file def.yaml | --clear  # write / clear the definition
kanbanr review FEAT-001           # the one-screen decision brief — show this BEFORE building
kanbanr check [FEAT-001]          # what this item has not said and cannot yet show
kanbanr test FEAT-001 R-1 cart::retains green [--rev <sha>] [--note T]   # normally the capture hook does this; a manual test is the person's, on the Review page
kanbanr prepare test FEAT-001 R-1 "manual: looks right" --passed --source "conversation: …" [--batch NAME]   # the person confirms it on the Review page; a batch with one click; --retired --note "<their reason>" prepares retiring a check of a shipped release
kanbanr walkthrough run walkthroughs/togaf.md [--model M] [--budget-usd B] [--max-minutes N] [--remotes PREFIX] [--pause-at-decisions] [--rev COMMIT] [--no-batch]   # a guide's run, headless; its checks prepared as one batch, at the build's commit (a dirty build needs --rev)
kanbanr walkthrough prepare --batch NAME RUN…   # one batch from several --no-batch runs of one build (both guides for a release)
kanbanr walkthrough lint <runbook-doc> | verify <run> | derive <run> | remotes list|clean   # the runbook, a run's manifest and tables, the repositories runs made
kanbanr report [--since 14d]      # throughput, cycle time, rework, escape rate, coverage
kanbanr tests [--write] [--json] # the evidence reconciled with the code; --write returns vanished results to planned
kanbanr retro [MS-006] [--since 14d] [--label x] [--write] | --due
kanbanr claude sync [--show]                    # refresh the generated block in CLAUDE.md
kanbanr claude permissions [--write]            # the Claude Code allow rules for delegated commands; --write adds the missing ones to .claude/settings.local.json, with the person's yes
kanbanr hooks install [--global] | status | uninstall   # per project unless --global
kanbanr review --pending                        # every item awaiting agreement, in one pass
kanbanr recover [--budget BYTES]                # the plan to resume from, sized for a session start (8000 bytes; $KANBANR_SESSION_BUDGET)
kanbanr trace [G-2|FEAT-001|FEAT-001/R-2|doc.md] [--zachman]   # down the chain, ending in the gaps
kanbanr why src/cart.rs:42                      # up: annotation or trailer -> requirement -> goal
kanbanr adr new "…" [--affects …] [--driven-by FEAT-001/R-2] [--quality Reliability] [--zachman How]
kanbanr adr list [--for FEAT-001] | supersede ADR-0007 --replaces ADR-0003 | history ADR-0007
kanbanr adr accept ADR-0007 | adr reject ADR-0007 --reason "…"   # the user's, on the monitor; refused when an agent runs it
kanbanr lessons [--for FEAT-001] [--all]        # read BEFORE starting work
kanbanr lesson add "…" --kind pitfall --from FEAT-043 --evidence "…" [--tags a,b] [--goals G-1]
kanbanr lesson affirm L-1 [--note "…"] | contradict L-1 [--note "…"]
kanbanr split-from FEAT-060 FEAT-046   # this item was sliced out of that one
kanbanr start FEAT-001 [--to STATUS] [--no-branch] [--override "<reason>"]
kanbanr commit -m "…" [--ref R-2] [--ref TL-001/T3] [-a]   # trailer filled from the branch
kanbanr finish [FEAT-001]         # gated: tasks complete, requirements proven
kanbanr git install-hooks [--force] | uninstall-hooks | status
kanbanr git model [--json]                       # main, the line, item branches, protected lines, what kanbanr merges
kanbanr git model --sprints on|off --releases on|off   # preview a cadence's model; needs no board
kanbanr git forward <VERSION>                    # merge a release's fixes forward into the line (yours, never the user's)
kanbanr git doctor [--json]                      # board vs branches; read-only, exits 1 on an error
kanbanr git tidy [--yes]                         # list merged branches that can go; --yes deletes them locally (ask once first)
kanbanr defect FEAT-002 --introduced-by FEAT-001 --found-in production [--severity …] [--root-cause …]
kanbanr approve FEAT-001 --rev <rev>   # the user's, on the monitor; refused when an agent runs it (so are ratify, unapprove)
kanbanr signoff FEAT-001 design-review [--note …] [--doc path]   # a named sign-off a stage asks for — the user's, on the monitor; refused when an agent runs it
kanbanr signoff FEAT-001 design-review --withdraw --reason "…"     # take one back (the user's too); the earlier entry stays as history
kanbanr move FEAT-001 Scheduled [--override \"<reason>\"]     # gated; the override is recorded (after a fresh `kanbanr check`)
kanbanr batch --dry-run --file b.json   # preview a bundle (e.g. an import) without writing
kanbanr sources [--write]         # imported items' sources; --write records ones that are gone
kanbanr mirror enable --repo owner/repo [--allow-public] | disable | status [--all]
kanbanr mirror sync [--all] | link FEAT-012 45 | pull FEAT-012   # GitHub issue mirror (via gh)
kanbanr project delete <name>     # ONLY if it has no feature items and no milestones
kanbanr config show
kanbanr config set-transition <from> <to> --allow      # or --deny
kanbanr config displayed-states Planned,Scheduled,Completed
kanbanr config default-state Planned
kanbanr config no-op-states "No Action,Not Applicable,Out-of-Scope"   # inert dispositions
kanbanr config workflow --preset <name> | --from-file process.yaml | (--statuses … --transitions "A>B" --default-state … --displayed-states … --no-op-states …)
kanbanr config workflow --preset list             # what each preset is
kanbanr config cadence --sprints on --releases on --unit points   # both off unless switched on; setup asks for every process
kanbanr config method [--off|--on] [design|design-review|docs|docs-folded|links]   # the method's gates; the user's choice, never yours
kanbanr config coverage [--from-file rules.yaml | --clear]   # architecture coverage rules: what each view must reference
kanbanr feature edit FEAT-001 --points 5          # a story-point estimate (--estimate is days)
kanbanr sprint add --start 2026-10-05 --length 2w --goal "…" [--capacity 20] [--lanes 4 --build-slots 2]
kanbanr sprint plan SP-001 FEAT-001 FEAT-002      # warns over capacity
kanbanr sprint unplan FEAT-001                    # back to no sprint (not for a closed sprint)
kanbanr sprint start SP-001 | show [SP-001] | list | close SP-001 --carry-to SP-002|backlog
kanbanr sprint edit SP-001 [--name N] [--goal G] [--start D] [--length 2w | --end D] [--capacity N|0]   # only while planned
kanbanr sprint remove SP-001                      # only an empty, unstarted sprint
kanbanr release remove v0.1.0                     # only an empty, unstarted release
kanbanr release undo v0.1.0 --reason "…"           # the user's; refused when an agent runs it. Steps the newest stage back while nothing is pushed or tagged
kanbanr retro --sprint SP-001                     # the sprint's items, what it carried, its burndown
kanbanr release add v0.1.0 --target 2026-10-31 | plan v0.1.0 FEAT-001 … | list
kanbanr release cut v0.1.0 [--tag]                # the user's, on the monitor; refused when an agent runs it. Ship the finished items, write notes, carry the rest
kanbanr release promote v0.1.0 [<stage>] [--reason "…"]   # the user's, on the monitor; refused when an agent runs it (so is each stage confirmed after the tag). Next or named stage, doing what its gates say (default candidate → main → tag: the first makes release/<V>, main fast-forwards main, the stage holding `tag` is the cut and tags); refused with every missing condition and its fix; back a stage needs --reason. Prints each step and next:. Run from the project folder; never pushes
kanbanr release promote v0.1.0 [<stage>] --plan [--fetch]  # what it would do and still needs; changes nothing
kanbanr gate list [--name ci] [--commit REV]   # recorded gate results, newest first (reading is yours; `gate record` is the user's)
kanbanr prepare gate ci --passed --url <the run> [--commit REV] [--note …] [--source S…] [--batch NAME]   # a CI result you read, for the person to confirm on the Releases page; warns when no release stage asks for the gate
kanbanr prepare signoff <CODE> <NAME> [--note …] [--doc PATH] --source S… [--batch NAME]   # a sign-off's note and doc, for the Review page
kanbanr prepare promotion <V> [--stage S] --checked "…" --source S… [--batch NAME]   # what was checked, for a stage confirmed after the tag
kanbanr prepare ratify <CODE> --reason "…" --source S… [--batch NAME]   # why the work went ahead, for the person to ratify
kanbanr prepare list [--all] [--item CODE] [--release V]   # what waits for the person, and where; stale ones say why
kanbanr decisions show                            # the mode, delegations, delegated decisions to review, what waits where
kanbanr decisions propose --verdict signoff:<name>|approve|ratify [--step S] [--item CODE] [--kind K] [--milestone MS] [--all] [--until YYYY-MM-DD] [--note …]   # yours: inert until the user grants it
kanbanr decisions revoke DLG-001 --reason "…"     # yours or the user's
kanbanr decisions defaults [--process <name> --dry-run]   # yours: propose the process's default delegations
kanbanr decisions mode monitor|delegated|conversation | grant DLG-001 | review <decision> --keep|--undo   # the user's, on the Review page; refused when an agent runs it
kanbanr approve|ratify|signoff … --under DLG-001  # yours, in delegated mode, only for what a delegation in force covers
kanbanr decisions question <approve|ratify|signoff> <CODE> [<NAME>] [--json]   # conversation mode: the board's question to ask the person verbatim
kanbanr approve|ratify|signoff … --pass P-n       # yours, in conversation mode, with the pass the hook made from the person's answer
kanbanr decisions heard                           # the hook's; never run it
kanbanr release redate v0.1.0                     # date the notes and changelog today, before the cut
kanbanr release notes v0.1.0 [--file F | --edit] [--changelog F]  # the notes on release/<V> and where; --file/--edit commits new text there until the cut; --changelog commits the version's changelog section in the same commit
kanbanr release stages                            # each stage: requires, on_enter, declared or default
kanbanr config release-stage main --requires items_finished --on-enter move_main [--after ci] [--clear]
kanbanr config release-prepare --version-file api/Cargo.toml --changelog CHANGELOG.md --notes 'docs/guide/releases/{version}.md'
kanbanr config release-prepare --version-file 'api/Cargo.lock=name = "a"\nversion = "{version}"' --version-file 'api/Cargo.lock=name = "b"\nversion = "{version}"'   # one file, several entries, each applied
kanbanr release add v0.1.1 --patch-of v0.1.0      # a patch: release/v0.1.1 from v0.1.0's tag, at the first stage
kanbanr config cadence --release-stages candidate,qa,live [--integration-branch develop] [--main-branch main] [--has-ci on]
kanbanr feature add --title "…" --milestone MS-001 --found-in v0.1.0   # feedback on a shipped release
kanbanr config workflow --export > process.yaml   # this project's workflow, gates included
kanbanr process check process.yaml|-              # check a process without applying it (- reads stdin): every problem, then its agreement and diagram
kanbanr process checks [--json]                   # what a gate can ask for, and when each check passes
kanbanr process list [--json]                     # the board's, your personal and the built-in processes, and who uses each
kanbanr process show <name>                       # a process's file, working agreement and diagram
kanbanr process save <name> [--personal]          # to the board (default) or ~/.kanbanr/processes; --from-file F, else this project's
kanbanr process status                            # which saved process this project uses, and whether it moved on
kanbanr process diff [<name>]                     # how this project's workflow differs from its saved process (or <name>)
kanbanr process update                            # take the saved version — only when the user says so
kanbanr profile list | show <name>                # practice packs in every library; one pack's file
kanbanr profile check <file|-|name>               # check a pack without applying it
kanbanr profile save <name> [--from-file F] [--personal]   # to the board (default) or ~/.kanbanr/profiles
kanbanr profile add|remove <name>                 # follow a pack, or stop; answers are kept — only when the user says so
kanbanr profile ask [--at setup|first_need] [--item CODE] [--answers F] [--explain AREA]   # what to ask now, as JSON
kanbanr profile status | diff [<name>]            # whether the followed packs moved on, and how
kanbanr profile update [<name>] [--dry-run]       # adopt the library's copy — only when the user says so
kanbanr baseline show [--json]                    # the baseline: packs, areas, entries, revisions, depends_on
kanbanr baseline propose --answers F|- [--item CODE] [--note …]   # yours: inert until the user accepts it
kanbanr baseline accept REV-n                     # the user's, on the Baseline page; refused when an agent runs it
kanbanr baseline withdraw REV-n --reason "…"      # withdraw a proposed revision

A phased process (togaf, pdca, design-control) or the organisation's own is **a workflow with
gates**. The phase IS the status; there is no second field. Offer one only if the user asks for
phases: it is a real commitment, the default suits most work, and it cannot be changed casually
once items are in flight.

Under a phased process, grow an item's definition stage by stage.
- **A judgement test is an open check that never blocks.** `kanbanr check` lists
  `judgement test open: R-n: <name> (asked at the release's cut, or in a walkthrough)`. The item
  can finish; tell the user it will be asked at the cut, or that it waits under **Manual checks** on
  the Review page if they want to judge it sooner.
- **A finished item on the Review page** is there because its approval lapsed or text was added since: ask
  the user to read what changed and approve again, or say why the change doesn't need it.
- **Guides for each built-in process** are in the book, under Process guides. Point a user there
  when they ask how a whole project runs under their process.
- **Before each move,** run `kanbanr check <CODE>`. It names what the next stage needs: fill in
  that, and not everything at once.
- **Growth keeps the approval; changes lapse it.** Adding to the definition leaves the approval
  standing, to be reviewed at the next decision (before build) or at once (from build on, when the
  Review page shows it as `added`). Changing or removing approved text lapses it, so ask the user
  to approve again before the move. So settle test kinds and runner-form names before the first
  approval, not after it.
- **A sign-off (`kanbanr signoff`) is the user's**, like an approval: say it is waiting on the Review page; never record it
  yourself.
  A sign-off given from the project folder records the position it was given at and the blob of each
  repository doc it read, so the reviewer can open exactly what was signed.
- **Overrides:** `--override "<reason>"` gets past a gate on the record. Use it only when the
  user says so.
```

Feature items (a milestone is REQUIRED; code auto-generates):
```
kanbanr feature add --title "Login flow" --milestone MS-002 --spec "# Login\n…"   # or --spec-file path.md
kanbanr feature add --title "Save crashes" --milestone MS-002 --kind defect       # DEF-001 where codes map defect=DEF
kanbanr config codes [--set defect=DEF,chore=MNT] [--unset KIND] [--default P] [--clear]   # kind -> code prefix
kanbanr feature list [--status Scheduled] [--milestone MS-002]
kanbanr feature show FEAT-001
kanbanr feature edit FEAT-001 [--title …] [--spec … | --spec-file …] [--milestone MS-003] [--code NEW]
kanbanr move FEAT-001 Scheduled
kanbanr export FEAT-001 --format md
```

Todo-lists & tasks (persistent; add a NEW todo-list per work session; keys unique within a list):
```
kanbanr todo add FEAT-001 --description "session 1"     # -> TL-001
kanbanr todo list FEAT-001
kanbanr task add FEAT-001 TL-001 --text "Build the login form"
kanbanr task state FEAT-001 TL-001 T1 InProgress        # NotStarted | InProgress | Completed
kanbanr task state FEAT-001 TL-001 T1 Completed --tokens 180000 --cost-usd 2.4 --model M   # what it cost, in the task log
kanbanr plan [--sprint SP | --release V | --milestone MS | --open] [--lanes 1,4,8] [--slots N] [--actuals]   # agent-hours, critical path, forecast
kanbanr task list FEAT-001 [TL-001]
```

Builds shared across agents (FTR-062; state on the machine and in the git directory, never the board):
```
kanbanr build run [--task CODE/TL-001/T3] [--kind build|check|test] -- <cmd…>   # waits for a slot, records wait and run time
kanbanr build status | log [--task …] [--since …] | stats [--since …]           # slots and waiters; the build log; wait/run p50, p90
kanbanr build affected [--tier task|merge|line] [--base REV]                    # the checks a change needs, and why
kanbanr build check [--tier task|merge|line] [--base REV]                       # run them, cheapest first
kanbanr build web [--force]                                                     # the built monitor, kept per source key
kanbanr build queue add <CODE|CODE/TL-001/T3|branch> | list | run [--once] | remove MQ-n   # the merge queue; never pushes
kanbanr build bench [--scenario cold|warm|task|slots]                           # before/after timings, kept in the build log
kanbanr config build [--slots N] [--jobs-per-slot N] [--sccache auto|off] [--linker default|mold] [--line-check "<cmd>"] …   # no flag: the effective values
```

Milestones (dependency DAG; cycles rejected) and documentation:
```
kanbanr milestone add --name "Auth" [--code MS-002] [--depends-on MS-001]
kanbanr milestone list (newest first; `--oldest-first` for creation order) ; kanbanr milestone edit MS-002 […] ; kanbanr milestone delete MS-002  # only if unreferenced
kanbanr doc folder design --name "Design" --description "…"
kanbanr doc add design/overview.md --file notes.md      # or --content "# Title\n…"
kanbanr doc tree | list | show <path> | rm <path>
```

The "schedule" is a **derived view** (milestones grouped by feature status) — there is no
schedule command. Use `kanbanr board` to see the kanban; surface CLI error messages to the user
(bad transition, missing milestone, dependency cycle, auth) rather than retrying blindly.

See `docs/USER_GUIDE.md` and `docs/DESIGN.md` for the full guide and diagrams.
