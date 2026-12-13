# Contributing to kanbanr

Thanks for your interest! kanbanr is a **personal open-source project** — maintained best-effort,
friendly to contributors, no SLA. Small fixes and focused features are very welcome; please open an
issue before large changes so we can agree on the approach.

## What kanbanr is (so contributions fit the design)

One binary. `kanbanr` is the **only writer** — the CLI edits a git-backed `data/` folder directly
(driven by an agent's skill). `kanbanr serve` runs a **read-only** view daemon (localhost, no auth, no
accounts) over the same folder. Sharing is delegated to git remotes. Keep this split intact:

- **All writes go through `kanbanr-core`** (the engine: store · `dispatch` router · git · activity).
  The CLI and the daemon both call core; don't add a second write path.
- **The web UI and the `serve` daemon never mutate data.** They read and stream. New "actions" in
  the UI should be read-only (e.g. export).
- Data is **human-readable YAML/markdown**; no database.

See [Architecture overview](../architecture/overview.md) for the full architecture.

## Layout

`api/` is the Rust workspace (crates under `api/crates/`), `web/` the monitor, and
`skill/kanbanr/SKILL.md` the skill. The docs have two folders. `docs/guide` is the product guide:
the mdBook source this site is built from (`docs/book.toml`), with every page listed in
`docs/guide/SUMMARY.md`. `docs/system` is the system representation: component docs as built and
views, which branch with the code and are read at a position. It is not a chapter of the book and
is not published here; its markdown and diagrams are linted like the guide's.

## Prerequisites

- **Rust** stable (`rustup`), with `rustfmt` and `clippy`.
- **Node** 22+ and npm (for the web SPA).
- A **C toolchain** for the vendored libgit2 + OpenSSL build: `cmake`, `make`, `perl`, and a C
  compiler (`gcc`/clang). On Debian/Ubuntu: `sudo apt-get install -y cmake make perl gcc`. On macOS:
  `brew install cmake` (perl ships with macOS). On Windows: cmake + Strawberry Perl on `PATH`.
  > The **first** build compiles vendored C from source and is slow (a few minutes); it's cached
  > afterward. This is expected, not a hang.

## Build, test, lint

From the repo root (the `Makefile` wraps the common flows):

```bash
make build          # cargo build --release (api/) + web build
make test           # scripts/test.sh: unit + Docker-less integration, through cargo-nextest when installed
make install-cli    # build the monitor, then install the CLI with it and the skill baked in
make itest          # packaging smoke: build the image + Docker smoke test (needs Docker)
```

**The tests run through cargo-nextest when it is installed** (`cargo install cargo-nextest
--locked`). `make test`, `make ci` and CI all run `scripts/test.sh`: it uses
`cargo nextest run --locked --workspace --no-fail-fast`, then the doctests with
`cargo test --doc` (nextest skips them), and falls back to `cargo test --locked --workspace
--no-fail-fast` when nextest is not installed. `KANBANR_TEST_RUNNER=cargo` or `=nextest` forces
the runner; `scripts/test.sh --ignored …` runs the ignored suite either way. Each nextest run
writes a JUnit report with every test's time to `api/target/nextest/default/junit.xml`
(`api/.config/nextest.toml`); `python3 scripts/check_junit.py <report>` checks it and names the
slowest test. A test still running after 60 s is printed as `SLOW` (the `slow-timeout`), so a slow
test shows on every run. `make ci` runs the tests once, in the release profile, from a nextest
archive its build stage wrote (`KANBANR_TEST_ARCHIVE`, `scripts/test.sh` builds nothing then);
the dev-profile tests run in the hosted run of every change. It keeps the release Test step's full
output, its report and the build stage's `build.log` per run under
`~/.cache/kanbanr-ci/runs/<time>-<sha>/` and never prunes them; CI uploads each system's report as
the `junit-<os>` artifact.

**Tests never touch a real board.** Cargo sets `KANBANR_BOARD_FENCE=temp` for everything it runs
in `api/` (`api/.cargo/config.toml`), and any board outside the system temporary directory stops
the process before it is read or written. Keep every test's scratch folder in
`std::env::temp_dir()`; the build tree is inside this repository, under its `.kanbanr` marker, and
a test there would find the real board. `make ci` also checks that your board did not change while
it ran — apart from approvals and sign-offs you give in the meantime, scopes you issue or revoke,
and a sub-agent's task and test updates on its own item under an active scope, which it reports
and lets through; that includes the test results a sub-agent's capture hook records from a run in
its worktree, which carry the agent's scope trailer. The fence covers `cargo run` in `api/` too: run `target/debug/kanbanr` against a real
board instead.

**`make ci` compiles once.** Its build stage (`scripts/pipeline/builder.sh gate`) runs in the
pinned builder image `docker/builder.Dockerfile` names, after the monitor is built: one
`cargo nextest archive` in the release profile compiles the test executables and, with them, the
CLI binary that ships. The binary is staged in `api/staged/` with its sha256; the doctests, the
OpenAPI check and the build-stamp test run there too. The builder's target and registry live under
`~/.cache/kanbanr-ci/builder`, bounded at 40 GiB and 10 GiB (`KANBANR_BUILDER_TARGET_MAX_GB`,
`KANBANR_BUILDER_CARGO_MAX_GB`). After that stage any step that starts a compile of a workspace
package fails, naming the step and the package. Clippy and the MSRV check run before it, in check
mode.

The image is not compiled either: `docker/Dockerfile` copies the staged binary in, and `make ci`
then checks that the binary inside the image has the staged binary's sha256. It builds the image
with `--pull` and a build argument that changes on every run, so the image's package layer is never
taken from Docker's cache and a fixable finding is never hidden by an old one. Outside the gate,
`make docker-build` (`scripts/pipeline/build-image.sh`) builds and stages the CLI in the builder
image first, then the image. `make ci` also refuses a tracked `*.orig` or `*.rej` file, which a
merge tool leaves behind.

**`make ci` takes the machine's build lock and a memory cap.** Its heavy steps (cargo, the
monitor build, the image build) run under `flock ~/.cache/heavy-build.lock`, so another heavy
build on the machine waits for it rather than racing it, and inside
`systemd-run --user --scope -p MemoryMax=…`, so a runaway build is killed before the desktop is.
The cap is 7 GiB, twice the peak of a whole `make ci` (3.13 GiB, measured 22 Nov 2026); set `KANBANR_CI_MEMORY_MAX` (bytes, or anything systemd's
`MemoryMax=` takes) to change it. A step that reaches the cap fails with the cap in its message.
Every step gets `CARGO_BUILD_JOBS`, which defaults to the machine's CPUs minus two; set it to
change that. Without `flock` or a systemd user session (a container, macOS) the heavy steps run
plainly, and `make ci` says so in one line at the start.

`make ci` also records its verdict as the gate `local` for HEAD (`kanbanr gate record local`): a
failure always, a pass only when the working tree is clean. A project that wants its local run
required adds `local` to `kanbanr config commit-gates`.

Run the same checks CI runs before opening a PR — all of them, in one command:

```bash
make ci
```

It copies the tracked tree to a clean folder (`~/.cache/kanbanr-ci/tree`, with its own build
cache) and runs every CI check that can run off GitHub, reading each step's script from the
workflow file itself, plus actionlint and a check that every action the workflows use exists. It
ends by listing what only GitHub can verify: the macOS and Windows legs, uploads and publishing.
Those workflows include `deps.yml`, the dependency tier: cargo deny, cargo audit, npm audit, the
locked-build and clean-install check, the SBOMs, the TLS backend check, and a
`cargo check --locked --workspace --all-targets` on the `rust-version` `api/Cargo.toml` declares
(the MSRV). On GitHub that tier runs only when a lock, manifest or toolchain file changes, nightly,
on demand and before a release; `make ci` runs it every time. So the first `make ci` has rustup
install that Rust version (1.89), and every run adds one full `cargo check` on it, under the
build lock.
It needs Docker (for actionlint and PowerShell), an authenticated `gh`, `shellcheck`, and the
`mdbook` version pinned in `docs.yml`, and `cargo-deny`, `cargo-audit` + `cargo-cyclonedx`
(`cargo install cargo-deny cargo-audit cargo-cyclonedx --locked`). The individual checks, if you want one:

```bash
cd api && cargo fmt --all --check          # formatting
cd api && cargo clippy --locked --workspace -- -D warnings   # lints (warnings are errors)
scripts/test.sh                            # tests (nextest when installed, else cargo test)
cd web && npm ci && npm run build          # web type-check + build
```

Run the app locally to try your change:

```bash
make serve          # builds the SPA + serves the read-only monitor on http://localhost:8080
```

### Diagrams

Diagrams are ```` ```mermaid ```` blocks, drawn by [Pele](https://pele.run) in the reader's
browser: the book loads the committed `docs/pele.global.js`, and the monitor bundles the same
version. Both colour a diagram from the current theme (`docs/pele-theme.css` for the book's five
themes, the `.mermaid-diagram` rule in `web/src/styles.css` for the monitor's light and dark), so
switching theme needs no re-render. `npm run check:docs` draws every diagram in the docs, the
README and the skill with that Pele and fails on one it cannot draw.

Pele is pinned to an exact version in `web/package.json`. To update it, change the pin, run
`npm ci` in `web/`, then `tools/docs/pele.sh` to copy its build into the book, and check every
diagram again (`npm run check:docs`, and a look at the book and the monitor in light and dark).
`check:docs` fails while the book's copy differs from the pinned package.

## Portability checklist

`make ci` runs on Linux; the hosted runners also run macOS and Windows. Each class of failure
that only a hosted runner caught so far has a check that now catches it before main is pushed, or
a line of this checklist. `scripts/portability-classes.yaml` holds the same classes as data, and a
test keeps the two in step.

- `make ci` runs the Rust tests a second time under hosted-runner conditions
  (`scripts/hosted-conditions.sh`): four CPUs, `core.autocrlf = true` with no git identity, and a
  temporary folder reached through a symbolic link.
- `scripts/lint_test_paths.py` flags a test that compares paths by prefix, as text or as a
  `/`-joined string without resolving them. Resolve both sides (`canonicalize`) or compare by
  `file_name()`; when both sides come from the same unresolved root, say so on the line or the
  line above: `// path-compare: ok, <reason>`.
- A test that asserts a time budget (it compares a measured duration, `.elapsed()` say, in an
  assertion) carries `// time-budget: <what is measured>` on the line directly above its
  `#[test]`, and its full name goes into the filter of the time-budget override in
  `api/.config/nextest.toml`, which asks for every test thread so nothing else runs while it
  measures. A test that measures time without asserting a budget (a printed time, a lower bound)
  carries `// time-budget: no, <reason>`. The `Budgets` check in
  `scripts/tests/test_pipeline_practices.py` names an unmarked timed test and a marked one the
  filter misses.

| Class | What fails | Caught by |
|---|---|---|
| `unresolved-path` | a test compares a path it was given with the resolved path the product prints | the hosted-conditions leg; the path lint |
| `crlf-checkout` | git's line-ending conversion changes the bytes a test wrote or expects | the hosted-conditions leg; the test `restore_to_head_ignores_autocrlf_and_leaves_the_board_clean` |
| `cpu-count` | a test assumes the developer machine's CPU count | the hosted-conditions leg |
| `fixed-time-budget` | a test asserts a fixed time that a slower runner exceeds | the time-budget check (`Budgets`); checklist: A test measures against the same machine's baseline, never a fixed time. |
| `watch-events-before-start` | a file watcher reports, after it starts, events its test's own setup produced | the pull request's macOS leg; checklist: A watcher test drains what its setup produced before it acts. |
| `windows-folder-events` | Windows reports a folder as modified when a file in it changes | a run on a real Windows system before the release branch is pushed |
| `windows-lock-holder` | Windows refuses to replace or remove a file another handle holds open | a run on a real Windows system before the release branch is pushed |
| `global-git-config` | a test reads the developer's or the runner's global git configuration (`core.hooksPath`, say) | checklist: A test gives git its own configuration: an empty global and system configuration for each git it runs, or the setting in the repository it opens; never a change to the whole test process's environment. |

## Coding conventions

- **Rust:** `cargo fmt` + `clippy` clean (no warnings). Match the surrounding style; comments explain
  *why*, not *what*, at the density of the file you're editing.
- **TypeScript/React:** the UI is read-only and plain (`fetch` + `EventSource`); no state libraries.
  Keep components small and typed.
- Prefer a single `kanbanr batch` / `dispatch` route over bespoke one-off code paths.
- **Board files:** read and write them through `kanbanr_core::yaml` (`from_str`, `to_string`), never
  a YAML crate directly. It sets the library's options in one place. A stored revision hashes
  `kanbanr_core::hash::canonical_json` of the record, never its YAML text, so a change of writer
  never lapses an approval (FEAT-187).
- Update tests for behavior changes; `kanbanr-core` is where the engine tests live.
- Update the relevant docs (the [Using kanbanr](../using/everyday.md) and [Architecture](../architecture/overview.md) chapters,
  the [skill](https://github.com/startr-trade/kanbanr/blob/main/skill/kanbanr/SKILL.md)) when you change a contract.
- A change to a surface [Stability](stability.md) lists as stable says so in its item and its
  changelog entry, and never breaks it outside a major version.

## The bar: say why, and show it works

kanbanr asks the same thing of a contribution that it asks of its own maintainer, because this
project's board is the demonstration that the method works — a change that skipped it would break
the demonstration. The bar is one sentence long:

> **State why the change exists, and prove each requirement with a test that actually passed.**

In practice, the PR template has a `Definition` block. Fill it in:

- **A statement** — what the change gives whom, and why. One sentence.
- **The six dimensions** — what / how / where / when / who / why, a line each.
- **Requirements** in [EARS](https://alistairmavin.com/ears/) form (`WHEN … THE SYSTEM SHALL …`),
  each with the test that proves it, named **exactly as your test runner prints it**.
- **Leave what you don't know blank.** A blank is reported and can be filled; an invented answer
  reads like rigour and is worse than nothing. If something is genuinely ambiguous, ask in the issue
  rather than guessing.

You do **not** need the board to do this. `kanbanr check --file definition.yaml` validates a
definition on its own, which is what CI runs on your PR — no board access required.

### Reading the project's board

The board itself is public: **<https://github.com/startr-trade/kanbanr-board>**. Clone it beside
this repository — the committed `.kanbanr` points at `../kanbanr-board` — and the whole method is
there to read:

```bash
git clone https://github.com/startr-trade/kanbanr-board ../kanbanr-board
kanbanr board                        # what is planned, in progress and done
kanbanr ready                        # what can be picked up now
kanbanr feature show FEAT-128        # why an item exists, and how it was verified
kanbanr why api/crates/kanbanr-cli/src/main.rs:120   # the item and requirement behind a line
kanbanr serve                        # the live monitor
```

Before you change something, `kanbanr why` on the lines you are touching names the requirement they
serve; your definition should say whether you keep it, change it, or add one beside it. Only the
maintainer writes to the board: a contribution's definition travels in its pull request, and the
maintainer records it on the board when the pull request is merged.

### A worked example

A real change from this project's own history, end to end. The defect: ticking an item's last task
auto-completed it without recording the status change, so cycle time was blind to the normal way
items finish.

```yaml
statement: "A recorded transition for every status change, however it happened, so that flow numbers
  describe the items that finished normally rather than only the ones moved by hand"
goals: [G-2]
zachman:
  what: "The history entry an auto-completion did not write"
  how: "The auto-complete branch appends the same Transition a manual move does"
  where: "kanbanr-core/src/store.rs, set_task_state_on"
  when: "Whenever the last open task of an item is completed"
  who: "Anyone reading cycle time, which was blind to the normal path"
  why: "Auto-completion is how most items reach a terminal status, so the measurement was missing
    precisely where it mattered"
requirements:
  - kind: functional
    text: "WHEN completing a task auto-completes its item, THE SYSTEM SHALL append the same
      transition a manual move records."
    tests:
      - name: tests::auto_completion_records_the_move_like_any_other
        kind: unit
        state: green
  - kind: functional
    text: "WHEN a status is renamed, THE SYSTEM SHALL leave the items' histories unchanged."
    tests:
      - name: tests::auto_completion_records_the_move_like_any_other
        kind: unit
        state: green
```

The commit that followed carried `Refs: kanbanr:FEAT-061/R-1` in its trailer, and the test named
above is the one that ran. That is the whole shape: a reason, a requirement, a test, a reference.

> **A note on this project's own board.** Items created before the method was adopted have no
> definition, and `kanbanr doctor` deliberately does not report them. The board reads as *adopted*,
> not abandoned — everything from that point on meets the bar above.

## Commits & pull requests

1. Fork, branch off `main` (`feature/short-name` or `fix/short-name`).
2. Keep commits focused; write clear messages (imperative mood: "Add …", "Fix …").
3. Reference what the change serves in the commit trailer: `Refs: kanbanr:FEAT-046/R-2` if you know
   the item, or describe it in the PR if you don't have the board.
4. Optionally sign off your commits (`git commit -s`) to certify the
   [Developer Certificate of Origin](https://developercertificate.org/).
5. Make sure `make ci` is green, and that every requirement in your
   definition has a **green** test.
6. Open a PR; fill in the template, definition included; link any issue.

## How a change reaches main

CI's first job, `lookup`, asks whether an earlier green run of the same pipeline (the same
workflow files and `scripts/pipeline/`) already verified the commit's tree. If one did, nothing is
built or tested again. Otherwise the jobs run, and the last job, **`verified`**, decides: it is
green when every job the run needed passed, and it then keeps a small marker (the artifact
`verified-<mode>-<tree>`) that later runs and the release find. `verified` is the one check main
requires.

Your pull request runs the dev-profile checks: formatting, clippy and the OpenAPI document once,
the tests on Linux, macOS and Windows, the monitor, the extension, the installers and the
workflows. The maintainers' work lands differently: items merge locally into a release branch,
and only that branch is pushed. A pull request from `release/v<version>` into main runs the
**release legs** as well: each of the five published targets is built once in the release
profile on its own system and silicon, the binary is staged, the whole test suite runs against
that staged binary, a check proves the staged binary did not change, and the staged binary is
packaged. The extension, the monitor bundle, the installers, the SBOMs and the image (with its
own SBOM and max-mode provenance, kept as an OCI archive and checked and scanned from it) are built
beside them, the dependency proofs run, and every file is listed in `SHA256SUMS` and attested.
A release branch must contain main before its pull request runs, so the tree that run tests is
the tree main will have.

A release that is moved to main without a pull request has no such run: a push to main runs the
dev-profile checks only. It is verified by starting CI by hand on main with `release_legs` set
(`gh workflow run ci.yml --ref main -f release_legs=true`), and the tag follows that run. The
release workflow refuses a tag whose tree no run verified with the release legs.

When that run is green, main is fast-forwarded to the same commit and pushed; the pull request
closes as merged. Main's protection (`scripts/pipeline/protect-main.sh` prints it) requires the
`verified` check, a linear history and no force push, for administrators too, so main only ever
takes a commit a run verified. The push to main finds the tree verified and runs nothing, and a
`landed-tree` job fails the run on main, naming both trees and the pull request, if the tree that
landed is not the tree the release pull request verified (a squash or a rebase over a main that
moved). The tag then publishes that run's files, compiling nothing
([hosting](../using/hosting.md#how-a-release-is-built-and-verified)).

`make ci` runs the Linux x64 release leg as CI writes it, with the build and staging done by its
build stage, so locally the tests run against the staged release binary. `scripts/test.sh` takes
`KANBANR_TEST_PROFILE=release` and `KANBANR_TEST_TARGET=<triple>`, and the tests that run the
program run the one `KANBANR_TEST_BIN` names (an absolute path) when it is set.

## Licensing of contributions

kanbanr is dual-licensed **MIT OR Apache-2.0** (see [LICENSE-MIT](https://github.com/startr-trade/kanbanr/blob/main/LICENSE-MIT) and
[LICENSE-APACHE](https://github.com/startr-trade/kanbanr/blob/main/LICENSE-APACHE)). Unless you state otherwise, any contribution you intentionally
submit for inclusion is licensed under those same terms, per section 5 of the Apache-2.0 license,
with no additional terms or conditions.

## Reporting bugs / requesting features

Use the GitHub issue templates. For anything security-sensitive, **do not open a public issue** —
follow [SECURITY.md](https://github.com/startr-trade/kanbanr/blob/main/SECURITY.md).
