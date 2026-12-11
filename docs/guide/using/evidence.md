# Evidence and measurement

## Measuring what happened

```bash
kanbanr report --since 14d        # throughput, cycle time, rework, escape rate, coverage
kanbanr retro MS-006 --write      # a wave's account, written to a document
kanbanr retro --due               # finished waves whose retro is unwritten
kanbanr defect FEAT-042 --introduced-by FEAT-031 --found-in production --severity high
kanbanr lessons [--for FEAT-001]  # what this project learned, most believed first
kanbanr lesson add "…" --kind pitfall --from FEAT-043 --evidence "what actually happened"
kanbanr lesson affirm L-1 | kanbanr lesson contradict L-1 --note "…"
```

Every number is derived from what the board recorded — status history, defect records, test states
— and anything that cannot be derived is **absent rather than estimated**. Whether a defect
*escaped* is not asked, it is derived: it escaped if the work that introduced it had already been
called done. Lessons lose confidence with age unless something reaffirms them, and one that falls
below the threshold retires: kept as a record, no longer surfaced.


## What a release cost

`kanbanr release measures <VERSION> --from <folder>` derives nine outcomes for a release from a
private folder of raw records and the board's own history, and keeps the result on the board as a
new file, `measures/<VERSION>/<time>.yaml`, never rewritten. The Releases page shows the newest one
([The Releases page](the-monitor.md#the-releases-page)). Nothing is typed: every number follows a
rule below, and one whose input is missing is absent, with a note naming the input.

The folder (`--from`, else `KANBANR_MEASURES_DIR`) stays where it is. The board gets the kind, id
and sha256 of every file read, and the derived numbers: never the folder's path, a log's text, an
account or a runner name. Each file is optional; a file kanbanr does not know is ignored, and one it
knows but cannot parse stops the command before anything is written, naming the file.

| File | Form |
|---|---|
| `hosted/jobs/<run id>.json` | one hosted run: `databaseId`, `workflowName`, `event`, `headBranch`, `headSha`, `conclusion`, `createdAt`, `updatedAt`, `jobs[]` with `name`, `conclusion`, `startedAt`, `completedAt`, `steps[]` |
| `hosted/failed-logs/run-<run id>.log` | the failing jobs' log text, read only for the names of failed tests |
| `local/gate-<time>.time` | `/usr/bin/time -v` output for one local gate; `<time>` is its end, `YYYYMMDDTHHMMSSZ` |
| `local/gate-<time>.log` | that gate's output: one line per check, ending `ok` or `FAIL` |
| `session/touches.jsonl` | one JSON object a line: `at`, `kind` (`log_fetch` or `report`), `run` (optional) |
| `prices.yaml` | `as_of`, and `usd_per_minute` by OS class |

How the folder is read — the main pipeline's workflow name, the stage whose first entry is the
release intent, the OS class of a job name, which steps build what, and which jobs ship and test a
binary — and the targets per release are the project's `measures/config.yaml`, set with
`kanbanr config measures --from-file F`. A pattern that does not compile or a target that names no
outcome is refused, naming the entry.

The window runs from the release's first entry into the intent stage to its tag, or to the time of
the derivation for a release not yet tagged.

| # | Outcome | Rule |
|---|---|---|
| O1 | Person touches per release | board commits in the window whose `Kanbanr-Origin` is `monitor`, `terminal` or `conversation`, plus distinct pushes (event, branch, commit) that started hosted runs, plus failures reported in a session |
| O2 | Person touches per CI failure | for each fix loop (O6), the O1 events inside it and the item moves with an override; the largest loop's count |
| O3 | Log transfers through the session | failing logs fetched in a session in the window |
| O4 | Red runs on main | failed runs of the main pipeline pushed to main in the window |
| O5 | Intent to tag | the window's length, split into machine time (the union of hosted runs and local gates), time waiting for a person, and the rest |
| O6 | Fix-loop length | from a pipeline job's first failure to the next success of that job; the longest, with open loops listed |
| O7 | Compute per release | each hosted job's minutes rounded up, by OS class, priced at `prices.yaml`'s rates; local CPU minutes from the gates' user and system time |
| O8 | Builds per key | successful build steps per (unit, target, profile); minutes of build steps in the tag's run; pipeline minutes on a tree an earlier successful run had verified |
| O9 | Escaped failures | each test a hosted job failed, with its OS class and the tier that caught it (`main`, `pull-request`, `tag`); the shipped targets, and those tested on their own system |

Each check — a hosted job, or a line of a local gate's log — records how often it ran and how often
it failed. `--checks` lists the checks that ran in each of the last five measured releases and
caught nothing in any of them, for review. `--dry-run` prints the table and writes nothing; without
a folder the command shows the newest kept result.

## Tests

- `make test` — Rust unit tests + the Docker-less integration tests: the real CLI writes a local
  data dir, and `kanbanr serve` serves it read-only over a port.
- `make itest` — builds the Docker image and runs the Docker smoke test (the image
  boots and serves the read-only view, no auth).
