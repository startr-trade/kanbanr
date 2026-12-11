"""The pipeline on the hosted service itself (MNT-024): what only real runs can prove.

    KANBANR_SCRATCH_REPO=<owner>/<private scratch repo> \
        python3 -m unittest discover -s scripts/tests -p 'test_pipeline_hosted.py' -v

`Hosted` drives a private scratch repository that holds the real scripts/pipeline/ and the proof
workflow (scripts/tests/fixtures/pipeline-proof/ci.yml: the same jobs, each leg one line). It
pushes to that repository, opens pull requests there and sets its main's protection with
scripts/pipeline/protect-main.sh, so it is run by hand, once, on the item's final code, and the
repository is deleted afterwards. It never touches this repository or the board.

`Release` reads this repository's own runs for a release: KANBANR_HOSTED_RUN (the release pull
request's CI run id; due after main is pushed) and KANBANR_HOSTED_TAG (the tag; due at the cut).
KANBANR_HOSTED_REPO names the repository (default: the `origin` this checkout pushes to).

Every test skips cleanly when its environment is not set, or `gh` is not there.
"""

from __future__ import annotations

import json
import os
import shutil
import subprocess
import sys
import tempfile
import time
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
PROOF = ROOT / "scripts" / "tests" / "fixtures" / "pipeline-proof" / "ci.yml"
PUBLISHED_TARGETS = {
    "x86_64-unknown-linux-gnu": "ubuntu-22.04",
    "aarch64-unknown-linux-gnu": "ubuntu-22.04-arm",
    "aarch64-apple-darwin": "macos-15",
    "x86_64-apple-darwin": "macos-15-intel",
    "x86_64-pc-windows-msvc": "windows-2025",
}
WAIT_SECONDS = int(os.environ.get("KANBANR_HOSTED_WAIT", "1200"))


def gh(*args: str, cwd: Path | None = None, check: bool = True) -> str:
    done = subprocess.run(["gh", *args], cwd=cwd, capture_output=True, text=True)
    if check and done.returncode != 0:
        raise AssertionError(f"gh {' '.join(args)}: {done.stderr.strip()}")
    return done.stdout


def gh_json(*args: str, cwd: Path | None = None):
    return json.loads(gh(*args, cwd=cwd) or "null")


def git(repo: Path, *args: str, check: bool = True) -> subprocess.CompletedProcess:
    done = subprocess.run(["git", *args], cwd=repo, capture_output=True, text=True)
    if check and done.returncode != 0:
        raise AssertionError(f"git {' '.join(args)}: {done.stderr.strip()}")
    return done


def run_of(repo: str, sha: str, event: str) -> dict:
    """The CI run for `sha` triggered by `event`, once it has completed."""
    deadline = time.monotonic() + WAIT_SECONDS
    while True:
        runs = gh_json("run", "list", "-R", repo, "--workflow", "ci.yml", "--commit", sha,
                       "--event", event, "--json", "databaseId,status,conclusion,url", "-L", "5")
        done = [r for r in runs or [] if r["status"] == "completed"]
        if done:
            return done[0]
        if time.monotonic() > deadline:
            raise AssertionError(f"no completed {event} run of ci.yml on {sha} in {WAIT_SECONDS} s")
        time.sleep(15)


def jobs_of(repo: str, run_id: int) -> dict[str, dict]:
    """job name -> {conclusion, steps, labels, …} for one run (every attempt's latest)."""
    out = {}
    page = gh_json("api", f"repos/{repo}/actions/runs/{run_id}/jobs?per_page=100")
    for job in page.get("jobs") or []:
        out[job["name"]] = job
    return out


def log_of(repo: str, run_id: int) -> str:
    return gh("run", "view", str(run_id), "-R", repo, "--log", check=False)


@unittest.skipUnless(os.environ.get("KANBANR_SCRATCH_REPO") and shutil.which("gh"),
                     "set KANBANR_SCRATCH_REPO to a private scratch repository (and have gh)")
class Hosted(unittest.TestCase):
    """R-1, R-2, R-5 on the hosted service, in a scratch repository."""

    repo: str
    work: Path

    @classmethod
    def setUpClass(cls) -> None:
        cls.repo = os.environ["KANBANR_SCRATCH_REPO"]
        cls._tmp = tempfile.TemporaryDirectory(prefix="kanbanr-pipeline-proof-")
        cls.work = Path(cls._tmp.name) / "scratch"
        gh("repo", "clone", cls.repo, str(cls.work))
        git(cls.work, "config", "user.name", "pipeline proof")
        git(cls.work, "config", "user.email", "pipeline-proof@example.invalid")
        git(cls.work, "checkout", "-q", "-B", "main")
        if not (cls.work / ".github" / "workflows" / "ci.yml").exists():
            (cls.work / ".github" / "workflows").mkdir(parents=True)
            shutil.copy(PROOF, cls.work / ".github" / "workflows" / "ci.yml")
            shutil.copytree(ROOT / "scripts" / "pipeline", cls.work / "scripts" / "pipeline",
                            ignore=shutil.ignore_patterns("__pycache__"))
            (cls.work / "README.md").write_text("A scratch repository for the pipeline proof.\n")
            git(cls.work, "add", "-A")
            git(cls.work, "commit", "-q", "-m", "the proof pipeline")
            git(cls.work, "push", "-q", "origin", "main")
        subprocess.run(["sh", str(ROOT / "scripts" / "pipeline" / "protect-main.sh"), "--apply",
                        cls.repo], check=True, capture_output=True)

    @classmethod
    def tearDownClass(cls) -> None:
        cls._tmp.cleanup()

    # -- helpers -------------------------------------------------------------------------------

    def branch_from_main(self, name: str, change: str) -> str:
        git(self.work, "fetch", "-q", "origin", "main")
        git(self.work, "checkout", "-q", "-B", name, "origin/main")
        (self.work / f"{name.replace('/', '-')}.txt").write_text(change + "\n")
        git(self.work, "add", "-A")
        git(self.work, "commit", "-q", "-m", f"change on {name}")
        return git(self.work, "rev-parse", "HEAD").stdout.strip()

    def open_release(self, version: str, change: str) -> tuple[str, int]:
        """Push release/<version> and open its pull request; wait for its run to verify the head."""
        branch = f"release/{version}"
        head = self.branch_from_main(branch, change)
        git(self.work, "push", "-q", "-f", "origin", branch)
        url = gh("pr", "create", "-R", self.repo, "--base", "main", "--head", branch,
                 "--title", f"Release {version}", "--body", "pipeline proof").strip()
        number = int(url.rstrip("/").rsplit("/", 1)[1])
        run = run_of(self.repo, head, "pull_request")
        self.assertEqual(run["conclusion"], "success", f"the release run failed: {run['url']}")
        jobs = jobs_of(self.repo, run["databaseId"])
        self.assertEqual(jobs["release-legs"]["conclusion"], "success",
                         "the release legs did not run on the release pull request")
        return head, number

    def land(self, head: str) -> subprocess.CompletedProcess:
        return git(self.work, "push", "-q", "origin", f"{head}:refs/heads/main", check=False)

    # -- tests ---------------------------------------------------------------------------------

    def test_a_second_push_of_a_verified_tree_runs_no_leg_and_is_green(self) -> None:
        head, number = self.open_release("v0.0.1", "first release")
        pr_run = run_of(self.repo, head, "pull_request")
        landed = self.land(head)
        self.assertEqual(landed.returncode, 0, f"main refused the verified commit: {landed.stderr}")
        run = run_of(self.repo, head, "push")
        self.assertEqual(run["conclusion"], "success", run["url"])
        jobs = jobs_of(self.repo, run["databaseId"])
        ran = sorted(n for n, j in jobs.items()
                     if n not in ("lookup", "verified") and j["conclusion"] != "skipped")
        self.assertEqual(ran, [], f"a verified tree ran jobs again: {ran}")
        self.assertEqual(jobs["verified"]["conclusion"], "success")
        self.assertIn(f"/actions/runs/{pr_run['databaseId']}", log_of(self.repo, run["databaseId"]),
                      "the required check does not name the run that verified the tree")
        self.assertEqual(gh_json("pr", "view", str(number), "-R", self.repo, "--json", "state")["state"],
                         "MERGED")

    def test_a_squash_over_a_moved_main_fails_the_tree_check(self) -> None:
        _, squashed = self.open_release("v0.0.2", "a release that will be squashed")
        moved, _ = self.open_release("v0.0.2-moved", "main moves first")
        self.assertEqual(self.land(moved).returncode, 0, "main refused the verified commit")
        gh("pr", "merge", str(squashed), "-R", self.repo, "--squash")
        git(self.work, "fetch", "-q", "origin", "main")
        landed = git(self.work, "rev-parse", "origin/main").stdout.strip()
        run = run_of(self.repo, landed, "push")
        self.assertEqual(run["conclusion"], "failure", f"an altered landing passed: {run['url']}")
        jobs = jobs_of(self.repo, run["databaseId"])
        self.assertEqual(jobs["landed tree"]["conclusion"] if "landed tree" in jobs
                         else jobs["landed-tree"]["conclusion"], "failure")
        log = log_of(self.repo, run["databaseId"])
        self.assertIn(f"is not the tree pull request #{squashed} verified", log)
        self.assertIn("land a release branch by fast-forward only", log)

    def test_main_refuses_an_unverified_commit_and_takes_the_verified_one_by_fast_forward(self) -> None:
        unverified = self.branch_from_main("unverified", "nobody ran this")
        refused = self.land(unverified)
        self.assertNotEqual(refused.returncode, 0, "main took a commit no run verified")
        head, number = self.open_release("v0.0.3", "a verified release")
        before = git(self.work, "rev-parse", "origin/main").stdout.strip()
        taken = self.land(head)
        self.assertEqual(taken.returncode, 0, f"main refused the verified commit: {taken.stderr}")
        git(self.work, "fetch", "-q", "origin", "main")
        self.assertEqual(git(self.work, "rev-parse", "origin/main").stdout.strip(), head,
                         "main is not the verified commit itself")
        self.assertEqual(git(self.work, "merge-base", "--is-ancestor", before, head,
                             check=False).returncode, 0, "main moved by other than a fast-forward")
        deadline = time.monotonic() + 120
        while gh_json("pr", "view", str(number), "-R", self.repo, "--json", "state")["state"] != "MERGED":
            self.assertLess(time.monotonic(), deadline, "the pull request did not close as merged")
            time.sleep(5)


def hosted_repo() -> str:
    named = os.environ.get("KANBANR_HOSTED_REPO")
    if named:
        return named
    return gh("repo", "view", "--json", "nameWithOwner", "-q", ".nameWithOwner", cwd=ROOT).strip()


@unittest.skipUnless(shutil.which("gh"), "needs gh")
class Release(unittest.TestCase):
    """R-3, R-4 on this repository's own runs for a release."""

    def test_all_five_targets_ran_their_tests_on_their_own_system(self) -> None:
        run_id = os.environ.get("KANBANR_HOSTED_RUN")
        if not run_id:
            self.skipTest("set KANBANR_HOSTED_RUN to the release pull request's CI run id")
        repo = hosted_repo()
        jobs = jobs_of(repo, int(run_id))
        for target, image in PUBLISHED_TARGETS.items():
            with self.subTest(target):
                job = jobs.get(f"release leg ({target})")
                self.assertIsNotNone(job, f"no release leg ran for {target}")
                self.assertEqual(job["conclusion"], "success")
                self.assertIn(image, job.get("labels") or [], f"{target} ran on {job.get('labels')}")
                steps = {s["name"]: s["conclusion"] for s in job.get("steps") or []}
                for name in ("Test the staged binary", "The staged binary is the one the tests ran"):
                    self.assertEqual(steps.get(name), "success", f"{target}: {name}")
        arts = gh_json("api", f"repos/{repo}/actions/runs/{run_id}/artifacts?per_page=100")
        names = {a["name"] for a in arts.get("artifacts") or []}
        for target in PUBLISHED_TARGETS:
            self.assertIn(f"junit-release-{target}", names, f"no test report kept for {target}")

    def test_the_tag_run_compiled_nothing_and_published_the_digests_the_verified_run_recorded(self) -> None:
        tag = os.environ.get("KANBANR_HOSTED_TAG")
        if not tag:
            self.skipTest("set KANBANR_HOSTED_TAG to the release's tag")
        repo = hosted_repo()
        runs = gh_json("run", "list", "-R", repo, "--workflow", "release.yml", "--branch", tag,
                       "--json", "databaseId,conclusion", "-L", "1")
        self.assertTrue(runs, f"no release run for {tag}")
        jobs = jobs_of(repo, runs[0]["databaseId"])
        for name, job in jobs.items():
            for s in job.get("steps") or []:
                self.assertNotRegex(s["name"], r"(?i)\bbuild\b|\btest\b|\bcompile",
                                    f"the tag run's job {name!r} ran {s['name']!r}")
        sums_dir = Path(tempfile.mkdtemp(prefix="kanbanr-hosted-"))
        self.addCleanup(shutil.rmtree, sums_dir, True)
        gh("release", "download", tag, "-R", repo, "-p", "SHA256SUMS", "-D", str(sums_dir))
        published = {}
        for line in (sums_dir / "SHA256SUMS").read_text().splitlines():
            digest, _, name = line.strip().partition(" ")
            published[name.strip().lstrip("*")] = digest
        sha = gh("api", f"repos/{repo}/commits/{tag}", "-q", ".sha").strip()
        sys.path.insert(0, str(ROOT / "scripts" / "pipeline"))
        import lookup  # noqa: E402
        tree = lookup.Gh().api(f"repos/{repo}/git/commits/{sha}")["tree"]["sha"]
        listing = lookup.Gh().api(f"repos/{repo}/actions/artifacts?name=verified-release-{tree}&per_page=100")
        markers = [a for a in listing.get("artifacts") or [] if not a.get("expired")]
        self.assertTrue(markers, f"no release marker for tree {tree}")
        newest = max(markers, key=lambda a: a["created_at"])
        doc = lookup._verified_json(lookup.Gh(), repo, newest["id"])
        self.assertEqual(published, doc["assets"],
                         "the published SHA256SUMS is not what the verified run recorded")


if __name__ == "__main__":
    unittest.main()
