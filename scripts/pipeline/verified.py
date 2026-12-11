#!/usr/bin/env python3
"""The one required check: did this run, or an earlier one, verify the tree? (MNT-024 R-1, R-5)

CI's last job, which runs whatever happened before it (`if: always()`):

    NEEDS_JSON='${{ toJSON(needs) }}' python3 scripts/pipeline/verified.py [--assets DIR] [--out DIR]

It passes when the lookup hit, naming the run that verified the tree, or when every job the run's
mode needs ended `success` (a job of the other mode, or one its event does not run, may be
skipped). Otherwise it fails, naming the jobs. On a pass without a hit it writes the marker,
`<out>/verified.json`, and sets the output `upload=true` with the artifact's name
`verified-<mode>-<tree>`; in `release` mode the marker lists every published file's sha256, read
from `<assets>/SHA256SUMS`.
"""

from __future__ import annotations

import argparse
import json
import os
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from lookup import ROOT, SCHEMA, workflows_hash  # noqa: E402

# The jobs each mode must have run green; any other job may be skipped, never failed.
REQUIRED = {
    "dev": ("checks", "rust", "web", "vscode", "installers", "workflows"),
    "release": ("checks", "release-legs", "release-extras", "deps", "attest", "web", "vscode",
                "installers", "workflows"),
}
BAD = ("failure", "cancelled")


def verdict(needs: dict, hit: bool, mode: str) -> tuple[bool, str]:
    """(passed, what to say). `needs` is `toJSON(needs)`: job -> {result, outputs}."""
    lookup = needs.get("lookup") or {}
    if lookup.get("result") != "success":
        return False, f"the tree lookup ended {lookup.get('result', 'unrun')}: nothing is verified"
    failed = sorted(name for name, job in needs.items() if (job or {}).get("result") in BAD)
    if hit:
        # A hit skips every build and test; a job that still runs (the landed-tree check) must pass.
        if failed:
            return False, "the tree was verified earlier, but failed: " + ", ".join(
                f"{n} ({needs[n].get('result')})" for n in failed)
        url = (lookup.get("outputs") or {}).get("run_url", "")
        return True, f"this tree was verified by run {url}; nothing was built or tested again"
    if mode not in REQUIRED:
        return False, f"unknown mode {mode!r}"
    unrun = sorted(name for name in REQUIRED[mode]
                   if (needs.get(name) or {}).get("result") != "success" and name not in failed)
    if failed or unrun:
        parts = []
        if failed:
            parts.append("failed: " + ", ".join(
                f"{n} ({needs[n].get('result')})" for n in failed))
        if unrun:
            parts.append(f"not run green in {mode} mode: " + ", ".join(
                f"{n} ({(needs.get(n) or {}).get('result', 'absent')})" for n in unrun))
        return False, "the tree is not verified; " + "; ".join(parts)
    return True, f"every {mode} job passed: this run verified the tree"


def read_sums(path: Path) -> dict[str, str]:
    """`SHA256SUMS` lines (`<sha256>  <file>`) as file -> sha256."""
    assets = {}
    for line in path.read_text().splitlines():
        if line.strip():
            digest, _, name = line.strip().partition(" ")
            assets[name.strip().lstrip("*")] = digest
    return assets


def marker(mode: str, tree: str, commit: str, run_id: int, run_url: str, workflows: str,
           assets: dict[str, str] | None = None) -> dict:
    """verified.json, schema 1. `assets` is empty in `dev` mode."""
    return {"schema": SCHEMA, "mode": mode, "tree": tree, "commit": commit, "run_id": int(run_id),
            "run_url": run_url, "workflows_sha256": workflows,
            "assets": dict(assets or {}) if mode == "release" else {}}


def main(argv: list[str] | None = None) -> int:
    args = argparse.ArgumentParser()
    args.add_argument("--assets", type=Path, default=None)
    args.add_argument("--out", type=Path, default=Path("verified"))
    opts = args.parse_args(argv)

    needs = json.loads(os.environ["NEEDS_JSON"])
    outputs = (needs.get("lookup") or {}).get("outputs") or {}
    hit, mode = outputs.get("hit") == "true", outputs.get("mode", "")
    ok, said = verdict(needs, hit, mode)
    print(("::notice::" if ok else "::error::") + said)
    if not ok:
        return 1
    upload = "false"
    if not hit:
        tree, commit = outputs["tree"], outputs["commit"]
        assets = {}
        if mode == "release":
            sums = (opts.assets or Path("release-assets")) / "SHA256SUMS"
            if not sums.is_file():
                print(f"::error::release mode, but {sums} is missing: the marker would list no assets")
                return 1
            assets = read_sums(sums)
        server = os.environ.get("GITHUB_SERVER_URL", "https://github.com")
        run_id = os.environ.get("GITHUB_RUN_ID", "0")
        url = f"{server}/{os.environ.get('GITHUB_REPOSITORY', '')}/actions/runs/{run_id}"
        doc = marker(mode, tree, commit, int(run_id), url, workflows_hash(ROOT), assets)
        opts.out.mkdir(parents=True, exist_ok=True)
        (opts.out / "verified.json").write_text(json.dumps(doc, indent=2, sort_keys=True) + "\n")
        upload = "true"
        print(f"marker verified-{mode}-{tree}: {len(doc['assets'])} assets")
        name = f"verified-{mode}-{tree}"
    else:
        name = ""
    out = os.environ.get("GITHUB_OUTPUT")
    if out:
        with open(out, "a", encoding="utf-8") as fh:
            fh.write(f"upload={upload}\nname={name}\n")
    return 0


if __name__ == "__main__":
    sys.exit(main())
