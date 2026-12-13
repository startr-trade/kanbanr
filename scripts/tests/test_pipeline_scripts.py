"""The pipeline's own scripts, against a stand-in `gh` that answers from fixture files (MNT-024).

    python3 -m unittest discover -s scripts/tests -p 'test_pipeline_scripts.py' -v

No network: scripts/tests/fixtures/pipeline/gh answers each `gh api <path>` from a file the test
writes, shaped as the service's own answer.
"""

from __future__ import annotations

import json
import os
import re
import shlex
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "scripts" / "pipeline"))
import landed_tree  # noqa: E402
import lookup  # noqa: E402
import promote  # noqa: E402
import verified  # noqa: E402

STUB = ROOT / "scripts" / "tests" / "fixtures" / "pipeline" / "gh"
REPO = "owner/kanbanr"
FORK = "someone/kanbanr"
TREE = "a" * 40
OTHER_TREE = "b" * 40
COMMIT = "c" * 40
WORKFLOWS = "d" * 64


class Service:
    """The answers the stand-in gives, written as fixture files in a temporary folder."""

    def __init__(self, test: unittest.TestCase) -> None:
        self._tmp = tempfile.TemporaryDirectory()
        test.addCleanup(self._tmp.cleanup)
        self.dir = Path(self._tmp.name)
        self.gh = lookup.Gh(f"{shlex.quote(sys.executable)} {shlex.quote(str(STUB))}")
        self._env = os.environ.get("GH_STUB_DIR")
        os.environ["GH_STUB_DIR"] = str(self.dir)
        test.addCleanup(self._restore)
        self.artifacts: dict[str, list[dict]] = {}
        self.next_id = 100

    def _restore(self) -> None:
        if self._env is None:
            os.environ.pop("GH_STUB_DIR", None)
        else:
            os.environ["GH_STUB_DIR"] = self._env

    @staticmethod
    def name(path: str) -> str:
        return re.sub(r"[^A-Za-z0-9._-]", "_", path)

    def answer(self, path: str, body) -> None:
        (self.dir / f"{self.name(path)}.json").write_text(json.dumps(body))

    def fail(self, path: str, said: str = "gh: Server Error (HTTP 502)") -> None:
        (self.dir / f"{self.name(path)}.error").write_text(said + "\n")

    def calls(self) -> list[str]:
        log = self.dir / "calls.log"
        return log.read_text().splitlines() if log.exists() else []

    def marker(self, mode: str, tree: str = TREE, *, head_repo: str = REPO,
               path: str = ".github/workflows/ci.yml", conclusion: str = "success",
               workflows: str = WORKFLOWS, expired: bool = False,
               created: str = "2026-12-01T10:00:00Z") -> int:
        """An uploaded marker and the run that uploaded it; returns the run id."""
        self.next_id += 1
        art_id, run_id = self.next_id, self.next_id + 5000
        name = f"verified-{mode}-{tree}"
        self.artifacts.setdefault(name, []).append({
            "id": art_id, "name": name, "expired": expired, "created_at": created,
            "workflow_run": {"id": run_id, "head_sha": COMMIT}})
        self.answer(f"repos/{REPO}/actions/artifacts?name={name}&per_page=100",
                    {"total_count": len(self.artifacts[name]), "artifacts": self.artifacts[name]})
        self.answer(f"repos/{REPO}/actions/runs/{run_id}", {
            "id": run_id, "path": path, "conclusion": conclusion, "status": "completed",
            "html_url": f"https://github.com/{REPO}/actions/runs/{run_id}",
            "repository": {"full_name": REPO}, "head_repository": {"full_name": head_repo}})
        zipdir = self.dir / f"{self.name(f'repos/{REPO}/actions/artifacts/{art_id}/zip')}.zipdir"
        zipdir.mkdir()
        (zipdir / "verified.json").write_text(json.dumps(verified.marker(
            mode, tree, COMMIT, run_id, f"https://github.com/{REPO}/actions/runs/{run_id}",
            workflows, {"kanbanr-v1.0.0-x86_64-unknown-linux-gnu.tar.gz": "e" * 64})))
        return run_id

    def no_markers(self, *modes: str, tree: str = TREE) -> None:
        for mode in modes:
            name = f"verified-{mode}-{tree}"
            if name not in self.artifacts:
                self.answer(f"repos/{REPO}/actions/artifacts?name={name}&per_page=100",
                            {"total_count": 0, "artifacts": []})


class Lookup(unittest.TestCase):
    """R-1: a tree an earlier green run of the same pipeline verified is not run again."""

    def test_a_verified_tree_is_a_hit_and_names_its_run(self) -> None:
        svc = Service(self)
        run_id = svc.marker("dev")
        svc.no_markers("release")
        found = lookup.hit(svc.gh, REPO, TREE, "dev", WORKFLOWS)
        self.assertIsNotNone(found)
        self.assertEqual(found.run_id, run_id)
        self.assertEqual(found.run_url, f"https://github.com/{REPO}/actions/runs/{run_id}")
        self.assertEqual((found.tree, found.commit, found.mode), (TREE, COMMIT, "dev"))
        ok, said = verified.verdict(
            {"lookup": {"result": "success", "outputs": {"hit": "true", "run_url": found.run_url}},
             "rust": {"result": "skipped"}, "web": {"result": "skipped"}}, True, "dev")
        self.assertTrue(ok)
        self.assertIn(found.run_url, said)

    def test_an_unverified_tree_a_failed_run_or_a_service_error_runs_the_pipeline(self) -> None:
        svc = Service(self)
        svc.no_markers("release", "dev")
        self.assertIsNone(lookup.hit(svc.gh, REPO, TREE, "dev", WORKFLOWS), "no marker is a hit")

        svc = Service(self)
        svc.marker("dev", conclusion="failure")
        svc.no_markers("release")
        self.assertIsNone(lookup.hit(svc.gh, REPO, TREE, "dev", WORKFLOWS),
                          "a marker from a failed run is a hit")

        svc = Service(self)
        svc.fail(f"repos/{REPO}/actions/artifacts?name=verified-release-{TREE}&per_page=100")
        said = []
        self.assertIsNone(lookup.hit(svc.gh, REPO, TREE, "dev", WORKFLOWS, log=said.append),
                          "a service error is a hit")
        self.assertTrue(any("HTTP 502" in s and "pipeline runs" in s for s in said), said)

        svc = Service(self)
        svc.marker("dev", expired=True)
        svc.no_markers("release")
        self.assertIsNone(lookup.hit(svc.gh, REPO, TREE, "dev", WORKFLOWS),
                          "an expired marker is a hit")

    def test_a_marker_from_a_fork_another_workflow_or_another_definition_is_ignored(self) -> None:
        cases = {
            "a fork's run": {"head_repo": FORK},
            "another workflow": {"path": ".github/workflows/docs.yml"},
            "another definition": {"workflows": "f" * 64},
        }
        for case, kwargs in cases.items():
            with self.subTest(case):
                svc = Service(self)
                svc.marker("dev", **kwargs)
                svc.no_markers("release")
                self.assertIsNone(lookup.hit(svc.gh, REPO, TREE, "dev", WORKFLOWS), case)
        # Behind an untrusted newer marker, an older trusted one is still found.
        svc = Service(self)
        good = svc.marker("dev", created="2026-12-01T10:00:00Z")
        svc.marker("dev", head_repo=FORK, created="2026-12-02T10:00:00Z")
        svc.no_markers("release")
        self.assertEqual(lookup.hit(svc.gh, REPO, TREE, "dev", WORKFLOWS).run_id, good)

    def test_a_release_marker_satisfies_a_dev_lookup_and_not_the_reverse(self) -> None:
        svc = Service(self)
        run_id = svc.marker("release")
        found = lookup.hit(svc.gh, REPO, TREE, "dev", WORKFLOWS)
        self.assertEqual((found.run_id, found.mode), (run_id, "release"))
        self.assertTrue(found.assets)

        svc = Service(self)
        svc.marker("dev")
        svc.no_markers("release")
        self.assertIsNone(lookup.hit(svc.gh, REPO, TREE, "release", WORKFLOWS))
        self.assertFalse(any("verified-dev-" in c for c in svc.calls()),
                         "a release lookup asked for a dev marker")


def pulls(number: int, ref: str, head: str, merged: bool = True) -> dict:
    return {"number": number, "merged_at": "2026-12-01T10:00:00Z" if merged else None,
            "head": {"ref": ref, "sha": head}, "base": {"ref": "main"}}


class LandedTree(unittest.TestCase):
    """R-2: main's tree after a landing is the tree its release pull request verified."""

    def test_a_landing_with_another_tree_fails_naming_both_trees_and_the_pull_request(self) -> None:
        svc = Service(self)
        landed, head = "1" * 40, "2" * 40
        svc.answer(f"repos/{REPO}/commits/{landed}/pulls", [pulls(42, "release/v0.9.0", head)])
        svc.answer(f"repos/{REPO}/git/commits/{head}", {"sha": head, "tree": {"sha": OTHER_TREE}})
        said = landed_tree.check(svc.gh, REPO, landed, TREE)
        self.assertEqual(said, f"main's tree {TREE} is not the tree pull request #42 verified "
                               f"({OTHER_TREE}): land a release branch by fast-forward only")

    def test_a_fast_forward_landing_passes(self) -> None:
        svc = Service(self)
        head = "2" * 40
        svc.answer(f"repos/{REPO}/commits/{head}/pulls",
                   [pulls(42, "release/v0.9.0", head), pulls(7, "feature", "3" * 40),
                    pulls(8, "release/v0.8.0", "4" * 40, merged=False)])
        svc.answer(f"repos/{REPO}/git/commits/{head}", {"sha": head, "tree": {"sha": TREE}})
        self.assertIsNone(landed_tree.check(svc.gh, REPO, head, TREE))
        svc.answer(f"repos/{REPO}/commits/{'5' * 40}/pulls", [])
        self.assertIsNone(landed_tree.check(svc.gh, REPO, "5" * 40, TREE),
                          "a push that landed no pull request has nothing to compare")


class Verdict(unittest.TestCase):
    """The required check passes on a hit or on every job its mode needs, and names what failed."""

    def test_the_verdict_names_failed_and_unrun_jobs(self) -> None:
        lookup_ok = {"result": "success", "outputs": {"hit": "false"}}
        dev = {name: {"result": "success"} for name in verified.REQUIRED["dev"]}
        self.assertTrue(verified.verdict({"lookup": lookup_ok, **dev,
                                          "release-legs": {"result": "skipped"}}, False, "dev")[0])
        ok, said = verified.verdict({"lookup": lookup_ok, **dev, "web": {"result": "failure"}},
                                    False, "dev")
        self.assertFalse(ok)
        self.assertIn("web (failure)", said)
        ok, said = verified.verdict({"lookup": lookup_ok, **dev}, False, "release")
        self.assertFalse(ok)
        self.assertIn("release-legs", said)
        ok, said = verified.verdict({"lookup": {"result": "success", "outputs": {"hit": "true"}},
                                     "landed-tree": {"result": "failure"}}, True, "dev")
        self.assertFalse(ok)
        self.assertIn("landed-tree", said)


class Promote(unittest.TestCase):
    """R-3: the tag publishes the files a release run verified, or is refused naming what to run."""

    def test_a_tag_on_an_unverified_tree_is_refused_naming_what_to_run(self) -> None:
        svc = Service(self)
        svc.answer(f"repos/{REPO}/git/commits/{COMMIT}", {"sha": COMMIT, "tree": {"sha": TREE}})
        svc.marker("dev")  # a dev run verified the tree; the tag needs the release legs
        svc.no_markers("release")
        with self.assertRaises(promote.Refused) as refused:
            promote.find(svc.gh, REPO, COMMIT, "0.9.0", workflows=WORKFLOWS)
        self.assertEqual(str(refused.exception),
                         f"no run verified tree {TREE} with the release legs: land release/v0.9.0 "
                         f"through its pull request, or run CI by hand with release_legs on {COMMIT}")
        svc = Service(self)
        svc.answer(f"repos/{REPO}/git/commits/{COMMIT}", {"sha": COMMIT, "tree": {"sha": TREE}})
        run_id = svc.marker("release")
        self.assertEqual(promote.find(svc.gh, REPO, COMMIT, "0.9.0", workflows=WORKFLOWS).run_id,
                         run_id)

    def test_a_file_whose_digest_differs_from_the_marker_is_refused(self) -> None:
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        folder = Path(tmp.name)
        files = {"kanbanr-v0.9.0-x86_64-unknown-linux-gnu.tar.gz": b"linux",
                 "install.sh": b"#!/bin/sh\n"}
        for name, data in files.items():
            (folder / name).write_bytes(data)
        assets = {name: promote._sha256(folder / name) for name in files}
        (folder / "SHA256SUMS").write_text("".join(f"{d}  {n}\n" for n, d in sorted(assets.items())))
        marker = lookup.Marker("release", TREE, COMMIT, 1, "u", WORKFLOWS, dict(assets))
        self.assertEqual(promote.verify(marker, folder), [])

        (folder / "install.sh").write_bytes(b"#!/bin/sh\nevil\n")
        wrong = promote.verify(marker, folder)
        self.assertEqual(len(wrong), 1, wrong)
        self.assertTrue(wrong[0].startswith("install.sh: sha256 "), wrong)
        self.assertIn(assets["install.sh"], wrong[0])

        (folder / "install.sh").write_bytes(b"#!/bin/sh\n")
        (folder / "extra.tar.gz").write_bytes(b"x")
        self.assertEqual(promote.verify(marker, folder),
                         ["extra.tar.gz: downloaded, but the verified run's marker does not list it"])

    def test_the_release_workflow_command_lines_parse(self) -> None:
        """DEF-147: the tag run calls the script with --version between the command and the folder."""
        release = Path(__file__).resolve().parents[2] / ".github" / "workflows" / "release.yml"
        calls = [line.split("run:", 1)[1].strip()
                 for line in release.read_text(encoding="utf-8").splitlines()
                 if "run:" in line and "scripts/pipeline/promote.py" in line]
        self.assertEqual(len(calls), 2, calls)
        parsed = []
        for call in calls:
            words = shlex.split(call.replace('"$VERSION"', "0.9.2"))
            at = next(i for i, w in enumerate(words) if w.endswith("promote.py"))
            parsed.append(promote.parser().parse_intermixed_args(words[at + 1:]))
        self.assertEqual(parsed[0].command, "find")
        self.assertEqual(parsed[1].command, "verify")
        self.assertEqual(parsed[1].folder, Path("staged"))
        self.assertEqual(parsed[1].version, "0.9.2")


class StageBinary(unittest.TestCase):
    """R-4: the packaged binary is the one the tests ran."""

    def test_a_staged_binary_that_changed_fails_the_check(self) -> None:
        if shutil.which("sh") is None:
            self.skipTest("no sh")
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        root = Path(tmp.name)
        (root / "scripts" / "pipeline").mkdir(parents=True)
        script = root / "scripts" / "pipeline" / "stage-binary.sh"
        shutil.copy(ROOT / "scripts" / "pipeline" / "stage-binary.sh", script)
        target = "x86_64-unknown-linux-gnu"
        built = root / "api" / "target" / target / "release" / "kanbanr"
        built.parent.mkdir(parents=True)
        built.write_bytes(b"the release build")
        env = {k: v for k, v in os.environ.items() if k != "CARGO_TARGET_DIR"}

        def run(cmd: str) -> subprocess.CompletedProcess:
            return subprocess.run(["sh", str(script), cmd, target], capture_output=True, text=True,
                                  env=env)

        self.assertEqual(run("stage").returncode, 0)
        self.assertEqual((root / "api" / "staged" / "kanbanr").read_bytes(), b"the release build")
        self.assertEqual(run("check").returncode, 0)
        # The test build relinks target/…/kanbanr: the staged copy is untouched and still passes.
        built.write_bytes(b"relinked by the test build")
        self.assertEqual(run("check").returncode, 0)
        (root / "api" / "staged" / "kanbanr").write_bytes(b"something else")
        changed = run("check")
        self.assertEqual(changed.returncode, 1)
        recorded = (root / "api" / "staged" / "kanbanr.sha256").read_text().strip()
        self.assertIn(recorded, changed.stderr)
        self.assertIn("the staged binary changed", changed.stderr)


if __name__ == "__main__":
    unittest.main()
