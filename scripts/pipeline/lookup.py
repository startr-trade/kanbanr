#!/usr/bin/env python3
"""Has an earlier green run of this pipeline verified this tree? (MNT-024 R-1)

CI's first job. It names the commit every other job checks out, the run's mode, the head's tree
and, when an earlier successful run of the same pipeline definition verified that tree, the run
that did. On a hit every build and test job is skipped and the required check `verified` reports
green, naming that run.

    GITHUB_EVENT_PATH=… GITHUB_EVENT_NAME=… GITHUB_REPOSITORY=owner/repo GH_TOKEN=… \
        python3 scripts/pipeline/lookup.py

A marker is the artifact `verified-<mode>-<tree>` holding verified.json (scripts/pipeline/verified.py
writes it). It is trusted only from this repository's own ci.yml, run on a branch of this
repository, that concluded `success`, and only when its tree and its pipeline definition's hash
are this run's. A `release` marker satisfies a `dev` lookup; only a `release` marker satisfies a
`release` lookup. Any error from the service counts as no hit: the pipeline then runs. Nothing is
ever skipped on doubt.

`gh` is the only tool called, through `GH` (a stand-in is how this is tested).
"""

from __future__ import annotations

import hashlib
import io
import json
import os
import shlex
import subprocess
import sys
import zipfile
from dataclasses import dataclass, field
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
CI_WORKFLOW = ".github/workflows/ci.yml"
SCHEMA = 1


class GhError(RuntimeError):
    """The service answered with an error, or `gh` could not be run."""


class Gh:
    """`gh api`, through the command `GH` names (default `gh`)."""

    def __init__(self, cmd: str | None = None) -> None:
        self.cmd = shlex.split(cmd if cmd is not None else os.environ.get("GH", "gh"))

    def raw(self, path: str) -> bytes:
        try:
            done = subprocess.run([*self.cmd, "api", path], capture_output=True)
        except OSError as err:
            raise GhError(f"gh api {path}: {err}") from err
        if done.returncode != 0:
            said = done.stderr.decode(errors="replace").strip() or f"exit {done.returncode}"
            raise GhError(f"gh api {path}: {said}")
        return done.stdout

    def api(self, path: str):
        body = self.raw(path)
        try:
            return json.loads(body)
        except ValueError as err:
            raise GhError(f"gh api {path}: not JSON ({err})") from err


@dataclass
class Marker:
    mode: str
    tree: str
    commit: str
    run_id: int
    run_url: str
    workflows_sha256: str
    assets: dict[str, str] = field(default_factory=dict)
    artifact_id: int = 0


def mode(event: dict, event_name: str, repo: str, inputs: dict) -> str:
    """`release` for a pull request into main from a `release/*` branch of this repository, and for a
    dispatch with `release_legs`; otherwise `dev`."""
    if event_name == "pull_request":
        pr = event.get("pull_request") or {}
        base, head = pr.get("base") or {}, pr.get("head") or {}
        own = ((head.get("repo") or {}).get("full_name")) == repo
        if base.get("ref") == "main" and str(head.get("ref", "")).startswith("release/") and own:
            return "release"
        return "dev"
    if event_name == "workflow_dispatch":
        if str((inputs or {}).get("release_legs", "")).lower() == "true":
            return "release"
    return "dev"


def satisfying(mode_: str) -> list[str]:
    """The markers that satisfy a lookup in `mode_`, strongest first."""
    return ["release"] if mode_ == "release" else ["release", "dev"]


def workflows_hash(root: Path) -> str:
    """sha256 over .github/workflows/*.yml and scripts/pipeline/*, sorted by path: the pipeline's
    definition. A marker made under another definition is not this pipeline's verdict."""
    files = [*(root / ".github" / "workflows").glob("*.yml"),
             *(p for p in (root / "scripts" / "pipeline").glob("*")
               if p.is_file() and p.suffix != ".pyc")]
    digest = hashlib.sha256()
    for path in sorted(files, key=lambda p: p.relative_to(root).as_posix()):
        rel = path.relative_to(root).as_posix()
        digest.update(f"{rel}\n{hashlib.sha256(path.read_bytes()).hexdigest()}\n".encode())
    return digest.hexdigest()


def _own_ci_run(run: dict, repo: str) -> bool:
    path = str(run.get("path", "")).split("@", 1)[0]
    return (path == CI_WORKFLOW
            and (run.get("repository") or {}).get("full_name") == repo
            and (run.get("head_repository") or {}).get("full_name") == repo
            and run.get("conclusion") == "success")


def _verified_json(gh: Gh, repo: str, artifact_id: int) -> dict:
    data = gh.raw(f"repos/{repo}/actions/artifacts/{artifact_id}/zip")
    try:
        with zipfile.ZipFile(io.BytesIO(data)) as z:
            return json.loads(z.read("verified.json"))
    except (zipfile.BadZipFile, KeyError, ValueError) as err:
        raise GhError(f"artifact {artifact_id}: no readable verified.json ({err})") from err


def find_marker(gh: Gh, repo: str, tree: str, modes: list[str], workflows: str) -> Marker | None:
    """The newest trustworthy marker for `tree` in the first of `modes` that has one."""
    for mode_ in modes:
        name = f"verified-{mode_}-{tree}"
        listing = gh.api(f"repos/{repo}/actions/artifacts?name={name}&per_page=100")
        artifacts = sorted((a for a in listing.get("artifacts") or []
                            if a.get("name") == name and not a.get("expired")),
                           key=lambda a: str(a.get("created_at", "")), reverse=True)
        for art in artifacts:
            run_id = (art.get("workflow_run") or {}).get("id")
            if not run_id:
                continue
            run = gh.api(f"repos/{repo}/actions/runs/{run_id}")
            if not _own_ci_run(run, repo):
                continue
            doc = _verified_json(gh, repo, art["id"])
            if (doc.get("schema") != SCHEMA or doc.get("mode") != mode_ or doc.get("tree") != tree
                    or doc.get("workflows_sha256") != workflows):
                continue
            return Marker(mode=mode_, tree=tree, commit=str(doc.get("commit", "")),
                          run_id=int(run_id), run_url=str(run.get("html_url", "")),
                          workflows_sha256=workflows, assets=dict(doc.get("assets") or {}),
                          artifact_id=int(art["id"]))
    return None


def hit(gh: Gh, repo: str, tree: str, mode_: str, workflows: str, log=print) -> Marker | None:
    """`find_marker` for a lookup in `mode_`; an error from the service is printed and is no hit."""
    try:
        return find_marker(gh, repo, tree, satisfying(mode_), workflows)
    except Exception as err:  # noqa: BLE001 - any doubt runs the pipeline
        log(f"::warning::the tree lookup failed, so the pipeline runs: {err}")
        return None


def _git(*args: str) -> str:
    return subprocess.run(["git", *args], check=True, capture_output=True, text=True,
                          cwd=ROOT).stdout.strip()


def _contains(head: str, base: str) -> bool:
    if subprocess.run(["git", "cat-file", "-e", f"{base}^{{commit}}"], cwd=ROOT,
                      capture_output=True).returncode != 0:
        subprocess.run(["git", "fetch", "--no-tags", "origin", base], cwd=ROOT, capture_output=True)
    return subprocess.run(["git", "merge-base", "--is-ancestor", base, head], cwd=ROOT,
                          capture_output=True).returncode == 0


def _output(values: dict[str, str]) -> None:
    out = os.environ.get("GITHUB_OUTPUT")
    lines = "".join(f"{k}={v}\n" for k, v in values.items())
    if out:
        with open(out, "a", encoding="utf-8") as fh:
            fh.write(lines)
    sys.stdout.write(lines)


def main(argv: list[str] | None = None) -> int:
    del argv
    repo = os.environ["GITHUB_REPOSITORY"]
    event_name = os.environ.get("GITHUB_EVENT_NAME", "")
    event_path = os.environ.get("GITHUB_EVENT_PATH")
    event = json.loads(Path(event_path).read_text()) if event_path else {}
    run_mode = mode(event, event_name, repo, event.get("inputs") or {})

    commit = os.environ.get("GITHUB_SHA", "")
    if event_name == "pull_request":
        pr = event["pull_request"]
        commit = pr["head"]["sha"]
        if not _contains(commit, pr["base"]["sha"]):
            print(f"::error::{pr['head']['ref']} does not contain {pr['base']['ref']} "
                  f"({pr['base']['sha'][:12]}): bring {pr['head']['ref']} up to date with "
                  f"{pr['base']['ref']}, so the tree verified is the tree {pr['base']['ref']} will have")
            return 1
    tree = _git("rev-parse", f"{commit}^{{tree}}")

    found = hit(Gh(), repo, tree, run_mode, workflows_hash(ROOT))
    if found:
        print(f"::notice::tree {tree} was verified by run {found.run_url} "
              f"({found.mode} mode, commit {found.commit[:12]}): nothing is built or tested again")
    else:
        print(f"tree {tree} has no {run_mode} verification: the pipeline runs")
    _output({"mode": run_mode, "hit": "true" if found else "false",
             "run_id": str(found.run_id) if found else "", "run_url": found.run_url if found else "",
             "tree": tree, "commit": commit})
    return 0


if __name__ == "__main__":
    sys.exit(main())
