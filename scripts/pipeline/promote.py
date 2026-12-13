#!/usr/bin/env python3
"""The tag publishes what a release run verified, and compiles nothing (MNT-024 R-3).

    promote.py find   [--version V]   the run whose release legs verified the tagged tree
    promote.py verify [--version V] FOLDER
                                      every downloaded file is one the marker lists, with its sha256

Both read GITHUB_REPOSITORY and GITHUB_SHA (the tagged commit) and call `gh` through `GH`. `find`
writes the outputs `run_id` and `run_url`. A tag on a tree no release run verified is refused,
naming what to run; a file whose sha256 differs from the marker's, or that the marker does not
list, is refused too.
"""

from __future__ import annotations

import argparse
import hashlib
import os
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from lookup import ROOT, Gh, Marker, find_marker, workflows_hash  # noqa: E402

SUMS = "SHA256SUMS"


class Refused(RuntimeError):
    """The tag cannot be published; the message says what to run."""


def find(gh: Gh, repo: str, sha: str, version: str | None = None,
         workflows: str | None = None) -> Marker:
    """The release marker for the tree of `sha`, or `Refused` naming what to run."""
    tree = gh.api(f"repos/{repo}/git/commits/{sha}")["tree"]["sha"]
    marker = find_marker(gh, repo, tree, ["release"],
                         workflows if workflows is not None else workflows_hash(ROOT))
    if marker is None:
        branch = f"release/v{version}" if version else "release/<VERSION>"
        raise Refused(f"no run verified tree {tree} with the release legs: land {branch} through "
                      f"its pull request, or run CI by hand with release_legs on {sha}")
    return marker


def _sha256(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as fh:
        for block in iter(lambda: fh.read(1 << 20), b""):
            digest.update(block)
    return digest.hexdigest()


def verify(marker: Marker, folder: Path) -> list[str]:
    """The differences between the downloaded files and the marker's `assets`; empty when none."""
    wrong = []
    present = {p.name: p for p in folder.iterdir() if p.is_file()}
    for name, want in sorted(marker.assets.items()):
        if name not in present:
            wrong.append(f"{name}: in the verified run's marker, not downloaded")
            continue
        got = _sha256(present[name])
        if got != want:
            wrong.append(f"{name}: sha256 {got}, the verified run recorded {want}")
    for name in sorted(set(present) - set(marker.assets) - {SUMS}):
        wrong.append(f"{name}: downloaded, but the verified run's marker does not list it")
    if SUMS in present:
        listed = {}
        for line in present[SUMS].read_text().splitlines():
            if line.strip():
                digest, _, name = line.strip().partition(" ")
                listed[name.strip().lstrip("*")] = digest
        if listed != marker.assets:
            wrong.append(f"{SUMS}: does not list exactly the marker's files and digests")
    else:
        wrong.append(f"{SUMS}: not downloaded")
    return wrong


def parser() -> argparse.ArgumentParser:
    """The command line: `find` or `verify`, the folder `verify` reads, and `--version`."""
    args = argparse.ArgumentParser()
    args.add_argument("command", choices=["find", "verify"])
    args.add_argument("folder", nargs="?", type=Path)
    args.add_argument("--version", default=None)
    return args


def main(argv: list[str] | None = None) -> int:
    # Intermixed: the release workflow puts --version between the command and the folder (DEF-147).
    opts = parser().parse_intermixed_args(argv)
    repo, sha = os.environ["GITHUB_REPOSITORY"], os.environ["GITHUB_SHA"]
    try:
        marker = find(Gh(), repo, sha, opts.version)
    except Refused as err:
        print(f"::error::{err}")
        return 1
    if opts.command == "find":
        print(f"::notice::run {marker.run_url} verified tree {marker.tree} with the release legs; "
              f"its {len(marker.assets)} files are published")
        out = os.environ.get("GITHUB_OUTPUT")
        if out:
            with open(out, "a", encoding="utf-8") as fh:
                fh.write(f"run_id={marker.run_id}\nrun_url={marker.run_url}\n")
        return 0
    if opts.folder is None:
        print("::error::promote.py verify needs the folder the assets were downloaded to")
        return 2
    wrong = verify(marker, opts.folder)
    for line in wrong:
        print(f"::error::{line}")
    if wrong:
        return 1
    print(f"all {len(marker.assets)} files are the ones run {marker.run_url} verified")
    return 0


if __name__ == "__main__":
    sys.exit(main())
