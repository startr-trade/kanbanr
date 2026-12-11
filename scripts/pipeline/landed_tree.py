#!/usr/bin/env python3
"""Is the tree that landed on main the tree its release pull request verified? (MNT-024 R-2)

Run on a push to main:

    GITHUB_REPOSITORY=owner/repo GITHUB_SHA=<commit> GH_TOKEN=… python3 scripts/pipeline/landed_tree.py

A release branch lands by fast-forward, so main's tree is the tree its pull request's run tested.
A squash or a rebase over a main that moved makes a tree nobody tested; this fails the run on main,
naming both trees and the pull request. An error from the service fails too: the check is not
skipped on doubt.
"""

from __future__ import annotations

import os
import subprocess
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from lookup import ROOT, Gh, GhError  # noqa: E402


def check(gh: Gh, repo: str, sha: str, tree: str) -> str | None:
    """None when every merged release pull request that landed `sha` verified `tree`; else why not."""
    for pr in gh.api(f"repos/{repo}/commits/{sha}/pulls") or []:
        head = pr.get("head") or {}
        if not pr.get("merged_at") or not str(head.get("ref", "")).startswith("release/"):
            continue
        verified = gh.api(f"repos/{repo}/git/commits/{head['sha']}")["tree"]["sha"]
        if verified != tree:
            return (f"main's tree {tree} is not the tree pull request #{pr.get('number')} "
                    f"verified ({verified}): land a release branch by fast-forward only")
    return None


def main(argv: list[str] | None = None) -> int:
    del argv
    repo, sha = os.environ["GITHUB_REPOSITORY"], os.environ["GITHUB_SHA"]
    tree = subprocess.run(["git", "rev-parse", f"{sha}^{{tree}}"], check=True, capture_output=True,
                          text=True, cwd=ROOT).stdout.strip()
    try:
        wrong = check(Gh(), repo, sha, tree)
    except GhError as err:
        print(f"::error::the landed tree could not be checked: {err}")
        return 1
    if wrong:
        print(f"::error::{wrong}")
        return 1
    print(f"main's tree {tree} is the tree its landing verified")
    return 0


if __name__ == "__main__":
    sys.exit(main())
