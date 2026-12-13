"""The pipeline follows the shared Rust CI practices (MNT-010; MNT-007 adds its classes here).

These read the workflow, the Makefile, make ci's plan and the nextest config themselves, not a
copy of them (ADR-0008): the property is asserted where it lives.
"""

from __future__ import annotations

import json
import os
import re
import subprocess
import sys
import tomllib
import unittest
from pathlib import Path

import yaml

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "scripts"))
import ci_local  # noqa: E402

WORKFLOWS = ROOT / ".github" / "workflows"
CI = WORKFLOWS / "ci.yml"
RELEASE = WORKFLOWS / "release.yml"
DEPS = WORKFLOWS / "deps.yml"
TRIVY = WORKFLOWS / "trivy.yml"
DEPLOY = WORKFLOWS / "deploy.yml"
TOOLCHAIN_FILE = ROOT / "rust-toolchain.toml"
WORKSPACE_MANIFEST = ROOT / "api" / "Cargo.toml"
DOCKERFILE = ROOT / "docker" / "Dockerfile"
BUILDER_DOCKERFILE = ROOT / "docker" / "builder.Dockerfile"
MAKEFILE = ROOT / "Makefile"
NEXTEST = ROOT / "api" / ".config" / "nextest.toml"
JUNIT = "api/target/nextest/default/junit.xml"


def rust_steps() -> list[dict]:
    return yaml.safe_load(CI.read_text())["jobs"]["rust"]["steps"]


def step(steps: list[dict], name: str) -> dict:
    found = [s for s in steps if s.get("name") == name]
    if len(found) != 1:
        raise AssertionError(f"ci.yml rust: expected one step named {name!r}, found {len(found)}")
    return found[0]


def recipe(target: str) -> list[str]:
    """The Makefile recipe lines of `target`, without their leading tab."""
    lines = MAKEFILE.read_text().splitlines()
    head = re.compile(rf"^{re.escape(target)}:(\s|$)")
    for i, line in enumerate(lines):
        if head.match(line):
            body = []
            for rest in lines[i + 1:]:
                if not rest.startswith("\t"):
                    break
                body.append(rest[1:].strip())
            return body
    raise AssertionError(f"Makefile has no target {target!r}")


class Tests(unittest.TestCase):
    """MNT-010: one test script, a nextest config that times every test, and CI that keeps it."""

    def test_ci_make_test_and_make_ci_run_the_one_test_script(self) -> None:
        """R-1: ci.yml's Test step, `make test` and make ci all run scripts/test.sh."""
        test = step(rust_steps(), "Test")
        self.assertEqual(test.get("run", "").strip(), "../scripts/test.sh")
        self.assertEqual(test.get("shell"), "bash")
        self.assertEqual(recipe("test"), ["scripts/test.sh"])
        # make ci runs the tests once, in the release leg's Test step, from the build stage's archive (MNT-027).
        self.assertEqual(ci_local.PLAN["ci.yml"]["release-legs"]["Test the staged binary"], ci_local.LOCAL)
        # The build stamp runs once, in the checks job (MNT-024).
        stamp = step(steps_of(jobs(workflow(CI))["checks"]), "Build stamp follows HEAD in a worktree")
        self.assertEqual(stamp.get("run", "").strip(),
                         "../scripts/test.sh --ignored -p kanbanr-cli --test build_stamp")
        self.assertIn("scripts/test.sh --ignored -p kanbanr-cli", recipe("itest"))

    def test_nextest_config_writes_junit_names_slow_tests_and_never_fails_fast(self) -> None:
        """R-4: the default profile writes a JUnit report, names a test past 60 s, and never stops early."""
        profile = tomllib.loads(NEXTEST.read_text())["profile"]["default"]
        self.assertEqual(profile["junit"]["path"], "junit.xml")
        slow = profile["slow-timeout"]
        self.assertEqual(slow["period"], "60s")
        self.assertNotIn("terminate-after", slow)
        self.assertIs(profile["fail-fast"], False)

    def test_ci_installs_a_pinned_nextest_checks_and_uploads_each_systems_junit_report(self) -> None:
        """R-5: a pinned nextest is installed before Test, and each system's report is checked and kept."""
        steps = rust_steps()
        names = [s.get("name") for s in steps]
        test_at = names.index("Test")
        installs = [i for i, s in enumerate(steps)
                    if "taiki-e/install-action@" in str(s.get("uses", ""))
                    and (s.get("with") or {}).get("tool") == "cargo-nextest@0.9.151"]
        self.assertTrue(installs, "no install-action step installs cargo-nextest@0.9.151")
        self.assertLess(installs[0], test_at, "cargo-nextest is installed after the Test step")
        self.assertRegex(steps[installs[0]]["uses"], r"@[0-9a-f]{40}\b")

        check = step(steps, "The run left a JUnit report with a time for every test")
        self.assertGreater(names.index(check["name"]), test_at)
        cond = check.get("if", "")
        self.assertIn("!cancelled()", cond)
        self.assertIn("runner.os == 'Linux'", cond)
        self.assertIn("scripts/check_junit.py target/nextest/default/junit.xml", check.get("run", ""))

        uploads = [s for s in steps if "actions/upload-artifact@" in str(s.get("uses", ""))]
        self.assertEqual(len(uploads), 1, "the rust job should upload one artifact, the JUnit report")
        upload = uploads[0]
        self.assertGreater(steps.index(upload), test_at)
        self.assertRegex(upload["uses"], r"@[0-9a-f]{40}\b")
        self.assertEqual(upload.get("if"), "${{ !cancelled() }}")
        self.assertEqual(upload["with"]["path"], JUNIT)
        self.assertIn("matrix.os", upload["with"]["name"])



# --- MNT-007: the shared Rust CI practices, each held where it lives (ADR-0008) ---------------

BUILD_ENV = {"CARGO_INCREMENTAL": "0", "CARGO_PROFILE_DEV_DEBUG": "0", "CARGO_PROFILE_TEST_DEBUG": "0"}
# Main, and a release pull request of this repository: main's own run builds nothing after a
# release lands, so the release pull request's build is the one worth keeping (MNT-024).
MAIN_OR_RELEASE_PR = ("${{ github.ref == 'refs/heads/main' || (github.event_name == 'pull_request' "
                      "&& startsWith(github.head_ref, 'release/') "
                      "&& github.event.pull_request.head.repo.full_name == github.repository) }}")
# What deps.yml watches: a change to any of these is the only thing a dependency proof can catch.
DEPENDENCY_PATHS = {
    "api/Cargo.lock", "**/Cargo.toml", "rust-toolchain.toml", "api/.cargo/**", "api/deny.toml",
    "web/package.json", "web/package-lock.json", "editor/vscode/package.json",
    "editor/vscode/package-lock.json", "scripts/check_supply_chain.py", "scripts/make-sbom.sh",
    ".github/workflows/deps.yml",
}
# The proofs only a dependency or toolchain change can affect (R-6), as a step's run text shows them.
DEPENDENCY_PROOFS = {
    "cargo deny": re.compile(r"\bcargo deny\b"),
    "cargo audit": re.compile(r"\bcargo audit\b"),
    "npm audit": re.compile(r"\bnpm audit\b"),
    "the locked-build and clean-install check": re.compile(r"check_supply_chain\.py"),
    "the SBOM build": re.compile(r"make-sbom\.sh"),
    "the TLS-backend check": re.compile(r"\bcargo tree\b[^\n]*\brustls\b"),
}
# The release run's jobs that build what is published; the dependency tier is part of the same
# verified run, and `attest` waits for both (MNT-024).
RELEASE_MODE_JOBS = ("release-legs", "release-extras", "deps", "attest")


def workflow(path: Path) -> dict:
    return yaml.safe_load(path.read_text())


def triggers(doc: dict) -> dict:
    """The `on:` block; PyYAML reads the bare key `on` as the boolean True."""
    on = doc.get("on", doc.get(True))
    return on if isinstance(on, dict) else {name: None for name in (on or [])}


def jobs(doc: dict) -> dict[str, dict]:
    return doc.get("jobs") or {}


def steps_of(job: dict) -> list[dict]:
    return job.get("steps") or []


def uses(step_: dict, action: str) -> bool:
    return str(step_.get("uses", "")).split("@", 1)[0] == action


def is_compiling(job: dict) -> bool:
    """A job that compiles Rust: a step runs `cargo ` or sets up the toolchain (the Design's rule)."""
    return any("cargo " in str(s.get("run", "")) or uses(s, "dtolnay/rust-toolchain")
               for s in steps_of(job))


def channel() -> str:
    return tomllib.loads(TOOLCHAIN_FILE.read_text())["toolchain"]["channel"]


def rust_version() -> str:
    manifest = tomllib.loads(WORKSPACE_MANIFEST.read_text())
    return (manifest.get("workspace", {}).get("package", {}).get("rust-version")
            or manifest["package"]["rust-version"])


def compiling_workflows() -> list[Path]:
    return [CI, RELEASE, DEPS, DEPLOY]


class Toolchain(unittest.TestCase):
    """R-7: one toolchain, named once in rust-toolchain.toml and held to it everywhere else."""

    def test_every_workflow_and_the_dockerfile_name_the_pinned_toolchain(self) -> None:
        pinned, msrv = channel(), rust_version()
        seen = 0
        for path in sorted(WORKFLOWS.glob("*.yml")):
            for name, job in jobs(workflow(path)).items():
                for s in steps_of(job):
                    if not uses(s, "dtolnay/rust-toolchain"):
                        continue
                    seen += 1
                    want = msrv if (path == DEPS and name == "msrv") else pinned
                    got = (s.get("with") or {}).get("toolchain")
                    self.assertEqual(None if got is None else str(got), want,
                                     f"{path.name} job {name!r}: dtolnay/rust-toolchain names "
                                     f"{got!r}, not {want!r}")
        self.assertGreater(seen, 0, "no workflow sets up the Rust toolchain")
        # The builder image names the pinned toolchain; the release image compiles nothing (MNT-027).
        builder = BUILDER_DOCKERFILE.read_text()
        bases = re.findall(r"(?im)^FROM\s+rust:(\S+)", builder)
        self.assertEqual(len(bases), 1, "docker/builder.Dockerfile should have one `FROM rust:`")
        self.assertTrue(bases[0].startswith(f"{pinned}-"),
                        f"docker/builder.Dockerfile builds on rust:{bases[0]}, not the pinned {pinned}")
        self.assertTrue(bases[0].endswith("-trixie"),
                        f"docker/builder.Dockerfile builds on rust:{bases[0]}, not the runtime's suite (trixie)")
        image = DOCKERFILE.read_text()
        self.assertEqual(re.findall(r"(?im)^FROM\s+rust:(\S+)", image), [])
        self.assertEqual(re.findall(r"(?im)^FROM\s+(\S+)", image)[-1], "debian:trixie-slim")
        nextest = re.search(r"(?m)^ARG NEXTEST_VERSION=(\S+)", builder)
        self.assertIsNotNone(nextest, "docker/builder.Dockerfile pins no NEXTEST_VERSION")
        self.assertIn(f"cargo-nextest@{nextest.group(1)}", CI.read_text(),
                      "the builder image's nextest is not the one ci.yml installs")


class BuildEnvironment(unittest.TestCase):
    """R-2: every compiling job runs with no incremental files and no debug info."""

    def test_every_compiling_job_sets_the_ci_build_environment(self) -> None:
        for path in compiling_workflows():
            self.assertTrue(path.exists(), f"{path.name} is missing")
            doc = workflow(path)
            for name, job in jobs(doc).items():
                if not is_compiling(job):
                    continue
                env = {**(doc.get("env") or {}), **(job.get("env") or {})}
                for var, value in BUILD_ENV.items():
                    self.assertEqual(str(env.get(var)), value,
                                     f"{path.name} job {name!r} compiles Rust without {var}={value}")


# A job that compiles or tests the workspace may take an hour (the cold rust job with vendored C
# takes about 25 minutes on Windows); every other job, at most half that.
COMPILING_MINUTES = 60
OTHER_MINUTES = 30
WORKSPACE_BUILD = re.compile(
    r"\bcargo (?:build|check|clippy|nextest|run|test)\b|\bscripts/test\.sh\b|\bdocker build\b")


def builds_the_workspace(job: dict) -> bool:
    """A job that compiles or tests the workspace, or builds the image (which compiles the binary)."""
    return any(WORKSPACE_BUILD.search(str(s.get("run", ""))) or uses(s, "docker/build-push-action")
               for s in steps_of(job))


class Timeouts(unittest.TestCase):
    """R-2: a hung job fails within the hour instead of holding a runner for six."""

    def test_every_job_has_a_timeout_and_compiling_jobs_get_sixty_minutes(self) -> None:
        for path in [*compiling_workflows(), TRIVY]:
            self.assertTrue(path.exists(), f"{path.name} is missing")
            for name, job in jobs(workflow(path)).items():
                # A job that calls a reusable workflow cannot set timeout-minutes (GitHub refuses
                # it); the called workflow's own jobs carry theirs, and deps.yml is checked here.
                if "uses" in job:
                    continue
                minutes = job.get("timeout-minutes")
                self.assertIsInstance(minutes, int,
                                      f"{path.name} job {name!r} has no timeout-minutes")
                self.assertGreater(minutes, 0, f"{path.name} job {name!r}: timeout-minutes {minutes}")
                limit = COMPILING_MINUTES if builds_the_workspace(job) else OTHER_MINUTES
                self.assertLessEqual(minutes, limit,
                                     f"{path.name} job {name!r}: timeout-minutes {minutes}, "
                                     f"over {limit}")


class Cache(unittest.TestCase):
    """R-3 (MNT-007), MNT-024 R-6: caches are saved from main and from a release pull request only."""

    def test_rust_cache_saves_from_main_and_from_a_release_pull_request_under_a_shared_key(self) -> None:
        found = 0
        for name, job in jobs(workflow(CI)).items():
            for s in steps_of(job):
                if not uses(s, "Swatinem/rust-cache"):
                    continue
                found += 1
                with_ = s.get("with") or {}
                self.assertEqual(with_.get("save-if"), MAIN_OR_RELEASE_PR,
                                 f"ci.yml job {name!r}: rust-cache saves from more than main and "
                                 "a release pull request of this repository")
                key = str(with_.get("shared-key", ""))
                self.assertTrue(key, f"ci.yml job {name!r}: rust-cache has no shared-key")
                if name == "rust":
                    self.assertIn("matrix.os", key, "the rust job's cache is not per runner image")
                if name == "release-legs":
                    self.assertEqual(key, "release-${{ matrix.target }}",
                                     "the release legs' cache is not per target")
        self.assertGreater(found, 0, "ci.yml has no rust-cache step")
        # The tag compiles nothing, so it restores no build cache.
        for name, job in jobs(workflow(RELEASE)).items():
            self.assertFalse(any(uses(s, "Swatinem/rust-cache") for s in steps_of(job)),
                             f"release.yml job {name!r} restores a build cache")


class Tiers(unittest.TestCase):
    """R-6: the dependency-only proofs run in deps.yml, on dependency changes, nightly, on demand and at release."""

    def test_dependency_proofs_run_on_dependency_changes_nightly_on_demand_and_at_release(self) -> None:
        self.assertTrue(DEPS.exists(), ".github/workflows/deps.yml is missing")
        doc = workflow(DEPS)
        on = triggers(doc)
        push = on.get("push") or {}
        self.assertEqual(push.get("branches"), ["main"])
        self.assertEqual(set(push.get("paths") or []), DEPENDENCY_PATHS)
        self.assertEqual(set((on.get("pull_request") or {}).get("paths") or []), DEPENDENCY_PATHS)
        self.assertTrue(any(isinstance(c, dict) and c.get("cron")
                            for c in (on.get("schedule") or [])), "deps.yml has no nightly schedule")
        self.assertIn("workflow_dispatch", on)
        self.assertIn("workflow_call", on)

        runs = [str(s.get("run", "")) for job in jobs(doc).values() for s in steps_of(job)]
        for proof, pattern in DEPENDENCY_PROOFS.items():
            self.assertTrue(any(pattern.search(r) for r in runs), f"deps.yml does not run {proof}")
        msrv = jobs(doc).get("msrv")
        self.assertIsNotNone(msrv, "deps.yml has no msrv job")
        self.assertTrue(any("cargo check --locked --workspace --all-targets" in str(s.get("run", ""))
                            for s in steps_of(msrv)), "the msrv job does not check the workspace")

        # The release run proves them on the tree it verifies; the tag does not repeat them (MNT-024).
        ci = jobs(workflow(CI))
        callers = [n for n, j in ci.items() if j.get("uses") == "./.github/workflows/deps.yml"]
        self.assertEqual(callers, ["deps"], "ci.yml should call deps.yml from its deps job")
        self.assertIn("needs.lookup.outputs.mode == 'release'", str(ci["deps"].get("if", "")))
        self.assertIn("deps", ci["attest"].get("needs") or [],
                      "the release files are attested before the dependency tier passed")
        self.assertFalse([n for n, j in jobs(workflow(RELEASE)).items()
                          if j.get("uses") == "./.github/workflows/deps.yml"],
                         "release.yml repeats the dependency tier the verified run proved")

    def test_ci_yml_holds_no_dependency_only_proof(self) -> None:
        for name, job in jobs(workflow(CI)).items():
            if name == "release-extras":
                # The release's own SBOMs, built as files it publishes (MNT-024), not as a proof.
                continue
            for s in steps_of(job):
                run = str(s.get("run", ""))
                for proof, pattern in DEPENDENCY_PROOFS.items():
                    self.assertIsNone(pattern.search(run),
                                      f"ci.yml job {name!r} step {s.get('name')!r} runs {proof}, "
                                      "which belongs in deps.yml")


# A unix-only API outside a test module must sit under `#[cfg(unix)]` (or `cfg(all(…, unix, …))`)
# or inside an `if cfg!(unix)` branch: the rule is textual, the nearest attribute or enclosing block.
UNIX_API = re.compile(r"std::os::unix|\bPermissionsExt\b|\bsymlink\(")
UNIX_ATTR = re.compile(r"#\[cfg\((?:unix\b|all\([^\]]*\bunix\b)")
UNIX_IF = re.compile(r"\bcfg!\(\s*unix\s*\)")
TEST_ATTR = re.compile(r"^#\[cfg\((?:test\b|all\([^\]]*\btest\b)")
MOD_OPEN = re.compile(r"^\s*(?:pub(?:\([\w:]+\))?\s+)?mod\s+\w+\s*\{")
# Accepted exceptions, as "<path from the repository root>:<the hit's trimmed line>" -> the reason.
UNIX_API_ALLOWED: dict[str, str] = {}


def rust_code(line: str) -> str:
    """The line without its string and char literals and its `//` comment, for counting braces."""
    line = re.sub(r'"(?:\\.|[^"\\])*"', '""', line)
    line = re.sub(r"'(?:\\.|[^'\\])'", "''", line)
    return line.split("//", 1)[0]


def attributes_above(lines: list[str], i: int) -> list[str]:
    """The attribute (and doc-comment) lines directly above line `i`."""
    found = []
    for k in range(i - 1, -1, -1):
        s = lines[k].strip()
        if not (s.startswith("#[") or s.startswith("//")):
            break
        found.append(s)
    return found


def test_module_lines(lines: list[str]) -> set[int]:
    """The lines of every `mod` gated on `cfg(test)`."""
    inside: set[int] = set()
    for i, line in enumerate(lines):
        if not TEST_ATTR.match(line.strip()):
            continue
        j = i + 1
        while j < len(lines) and lines[j].strip().startswith("#["):
            j += 1
        if j >= len(lines) or not MOD_OPEN.match(lines[j]):
            continue
        depth = 0
        for k in range(j, len(lines)):
            code = rust_code(lines[k])
            depth += code.count("{") - code.count("}")
            if depth == 0:
                inside.update(range(i, k + 1))
                break
    return inside


def guarded_by_unix(lines: list[str], i: int) -> bool:
    if any(UNIX_ATTR.search(a) for a in attributes_above(lines, i)):
        return True
    depth = 0
    for k in range(i - 1, -1, -1):
        code = rust_code(lines[k])
        for ch in reversed(code):
            if ch == "}":
                depth += 1
            elif ch == "{":
                if depth:
                    depth -= 1
                elif UNIX_IF.search(code) or any(UNIX_ATTR.search(a)
                                                 for a in attributes_above(lines, k)):
                    return True
    return False


def unguarded_unix_apis(text: str) -> list[int]:
    """1-based lines of `text` that use a unix-only API outside tests with no unix guard."""
    lines = text.splitlines()
    tests = test_module_lines(lines)
    return [i + 1 for i, line in enumerate(lines)
            if i not in tests and UNIX_API.search(rust_code(line)) and not guarded_by_unix(lines, i)]


PORTABILITY_FIXTURE = """\
use std::path::Path;

#[cfg(unix)]
fn make_executable(p: &Path) {
    use std::os::unix::fs::PermissionsExt;
    let _ = p;
}

fn link(a: &Path, b: &Path) -> std::io::Result<()> {
    if cfg!(unix) {
        #[cfg(unix)]
        std::os::unix::fs::symlink(a, b)?;
    }
    Ok(())
}

fn forgot(p: &Path) {
    use std::os::unix::fs::PermissionsExt;
    let _ = p;
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;
}
"""


class Portability(unittest.TestCase):
    """R-8: unix-only APIs stay behind a unix guard, so Windows never meets one first on a hosted runner."""

    def test_unix_only_apis_are_behind_cfg_unix(self) -> None:
        # The rule finds the one unguarded use in the fixture, and only that one.
        self.assertEqual(unguarded_unix_apis(PORTABILITY_FIXTURE), [18])
        found = []
        for path in sorted((ROOT / "api" / "crates").glob("*/src/**/*.rs")):
            text = path.read_text()
            rel = path.relative_to(ROOT).as_posix()
            lines = text.splitlines()
            for n in unguarded_unix_apis(text):
                if f"{rel}:{lines[n - 1].strip()}" not in UNIX_API_ALLOWED:
                    found.append(f"{rel}:{n}: {lines[n - 1].strip()}")
        self.assertEqual(found, [], "unix-only APIs outside #[cfg(unix)]:\n" + "\n".join(found))


class Release(unittest.TestCase):
    """R-9: a release is never cancelled by another, and its image reuses the cooked dependency layer."""

    def test_the_release_has_its_own_concurrency_group_and_a_layer_cache(self) -> None:
        doc = workflow(RELEASE)
        group = doc.get("concurrency") or {}
        self.assertIsInstance(group, dict, "release.yml's concurrency should name a group")
        self.assertTrue(str(group.get("group", "")).startswith("release-"),
                        "release.yml has no concurrency group of its own")
        self.assertIs(group.get("cancel-in-progress"), False, "a release run may be cancelled")
        # The image is built once, by the release run's extras, and the tag pushes it (MNT-024).
        builds = [s for s in steps_of(jobs(workflow(CI))["release-extras"])
                  if uses(s, "docker/build-push-action")]
        self.assertEqual(len(builds), 1, "the release run should build the image once")
        built = builds[0].get("with") or {}
        self.assertTrue(str(built.get("outputs", "")).startswith("type=oci,"),
                        "the image build keeps no OCI archive for the tag to push")
        self.assertIs(built.get("sbom"), True, "the image carries no SBOM attestation (MNT-004)")
        self.assertEqual(built.get("provenance"), "mode=max", "the image's provenance is not max-mode")
        scopes = set()
        for s in builds:
            with_ = s.get("with") or {}
            src, dst = str(with_.get("cache-from", "")), str(with_.get("cache-to", ""))
            self.assertTrue(src.startswith("type=gha"), f"{s.get('name')!r} has no gha cache-from")
            self.assertTrue(dst.startswith("type=gha"), f"{s.get('name')!r} has no gha cache-to")
            self.assertIn("mode=max", dst, f"{s.get('name')!r} does not cache every layer")
            scopes |= set(re.findall(r"scope=([^,\s]+)", src + "," + dst))
        self.assertEqual(len(scopes), 1, f"the image builds should share one cache scope, not {scopes}")

    def test_the_release_workflow_compiles_nothing_and_publishes_only_the_verified_runs_assets(self) -> None:
        """MNT-024 R-3: the tag finds the verified run, checks its files and publishes them."""
        doc = workflow(RELEASE)
        compiles = re.compile(r"\bcargo (?:build|check|clippy|nextest|run|test)\b|scripts/test\.sh"
                              r"|\bdocker (?:build|buildx)\b|\bnpm (?:ci|run build|run package)\b"
                              r"|make-sbom\.sh")
        for name, job in jobs(doc).items():
            self.assertNotIn("uses", job, f"release.yml job {name!r} calls a workflow")
            for s in steps_of(job):
                run = str(s.get("run", ""))
                self.assertIsNone(compiles.search(run) if name != "openvsx" or "npm ci" not in run
                                  else None,
                                  f"release.yml job {name!r} step {s.get('name')!r} builds something")
                self.assertFalse(uses(s, "docker/build-push-action") or uses(s, "Swatinem/rust-cache")
                                 or uses(s, "actions/upload-artifact"),
                                 f"release.yml job {name!r} builds or stages its own files")
                if "cargo publish" in run:
                    self.assertEqual(run.count("cargo publish --locked --no-verify"),
                                     run.count("cargo publish"),
                                     f"release.yml job {name!r} publishes a crate by compiling it")
        tag = jobs(doc)["tag"]
        find = step(steps_of(tag), "A release run verified the tagged tree")
        self.assertIn("scripts/pipeline/promote.py find", find["run"])
        self.assertEqual(tag["outputs"]["run_id"], "${{ steps.verified.outputs.run_id }}")
        self.assertFalse((ROOT / "scripts" / "release-ci-gate.sh").exists(),
                         "the old CI gate, which waited for CI and rebuilt, is still there")
        release = jobs(doc)["release"]
        steps = steps_of(release)
        downloads = [s for s in steps if uses(s, "actions/download-artifact")]
        self.assertEqual(len(downloads), 1)
        self.assertEqual(downloads[0]["with"]["name"], "release-assets")
        self.assertEqual(downloads[0]["with"]["run-id"], "${{ needs.tag.outputs.run_id }}")
        names = [s.get("name") for s in steps]
        verify = names.index("The files are the ones the verified run recorded")
        attest = names.index("Each file's attestation names this repository's CI")
        publish = names.index("Create the release and upload every asset")
        self.assertLess(verify, publish)
        self.assertLess(attest, publish)
        self.assertIn("promote.py verify", steps[verify]["run"])
        self.assertIn("gh attestation verify", steps[attest]["run"])
        self.assertIn("--signer-workflow \"$GITHUB_REPOSITORY/.github/workflows/ci.yml\"",
                      steps[attest]["run"])
        self.assertEqual(steps[publish]["with"]["files"], "staged/*")
        image = jobs(doc)["image"]
        pulled = [s for s in steps_of(image) if uses(s, "actions/download-artifact")]
        self.assertEqual([s["with"]["name"] for s in pulled], ["image-oci"])
        push = step(steps_of(image), "Push the verified image archive")
        self.assertIn("skopeo copy --all --preserve-digests", push["run"],
                      "the push leaves the image index's attestations behind")
        self.assertEqual(pulled[0]["with"]["run-id"], "${{ needs.tag.outputs.run_id }}")

    def test_the_image_archive_is_loaded_with_skopeo(self) -> None:
        """DEF-146: the hosted runner's docker does not read an OCI archive; skopeo does."""
        doc = yaml.safe_load(CI.read_text(encoding="utf-8"))
        load = step(steps_of(jobs(doc)["release-extras"]), "Load the image from its archive")
        self.assertIn("skopeo copy oci-archive:image.oci.tar docker-daemon:kanbanr:scan",
                      load["run"])
        self.assertNotIn("docker load", load["run"],
                         "docker load cannot read the OCI archive on the hosted runner")
        self.assertNotIn("--all", load["run"],
                         "the attestation manifests stay in the archive; only the image is loaded")

    def test_every_cached_image_build_refreshes_the_package_layer_per_run(self) -> None:
        """DEF-118 R-1, R-2: a layer cache must not reuse an earlier release's `apt-get upgrade` layer."""
        builds = [s for path in (CI, RELEASE) for job in jobs(workflow(path)).values()
                  for s in steps_of(job)
                  if uses(s, "docker/build-push-action") and (s.get("with") or {}).get("cache-from")]
        self.assertGreaterEqual(len(builds), 1, "no cached image build")
        values = set()
        for s in builds:
            args = {}
            for line in str((s.get("with") or {}).get("build-args", "")).splitlines():
                key, sep, val = line.strip().partition("=")
                if sep:
                    args[key] = val
            value = args.get("KANBANR_APT_REFRESH")
            self.assertIsNotNone(value, f"{s.get('name')!r} passes no KANBANR_APT_REFRESH")
            self.assertIn("github.run_id", value, f"{s.get('name')!r}: the refresh value is not per run")
            self.assertIn("github.run_attempt", value, f"{s.get('name')!r}: the refresh value is not per re-run")
            values.add(value)
        self.assertEqual(len(values), 1, f"the image builds should share one refresh value, not {values}")


CLASSES = ROOT / "scripts" / "portability-classes.yaml"
CONTRIBUTING = ROOT / "docs" / "guide" / "project" / "contributing.md"
CHECK_KINDS = {"leg", "lint", "test", "windows-run", "hosted", "checklist"}


def checklist_section() -> str:
    text = CONTRIBUTING.read_text(encoding="utf-8")
    start = text.index("## Portability checklist")
    end = text.find("\n## ", start + 1)
    return text[start:] if end < 0 else text[start:end]


class Portability(unittest.TestCase):
    """FTR-124 R-4: each class of failure only a hosted runner caught keeps a check that exists."""

    def test_every_escape_class_names_a_check_that_exists(self) -> None:
        classes = yaml.safe_load(CLASSES.read_text(encoding="utf-8"))
        ids = [c["id"] for c in classes]
        self.assertEqual(len(ids), len(set(ids)), f"an id is listed twice: {ids}")
        section = checklist_section()
        for c in classes:
            self.assertTrue(c.get("what") and c.get("seen"), f"{c['id']}: what and seen are required")
            for check in [c["check"], *(c.get("also") or [])]:
                kind, ref = check["kind"], str(check.get("ref") or "")
                where = f"{c['id']}: {kind} {ref}"
                self.assertIn(kind, CHECK_KINDS, where)
                self.assertTrue(ref.strip(), f"{where}: no ref")
                if kind in ("leg", "lint"):
                    self.assertTrue((ROOT / ref).is_file(), f"{where}: no such file")
                elif kind == "test":
                    krate, _, name = ref.partition("::")
                    name = name.rsplit("::", 1)[-1]
                    sources = (ROOT / "api" / "crates" / krate).rglob("*.rs")
                    self.assertTrue(any(f"fn {name}(" in p.read_text(encoding="utf-8") for p in sources),
                                    f"{where}: no such test")
                elif kind == "checklist":
                    self.assertIn(ref, section, f"{where}: not in the contributing checklist")

    def test_the_contributing_checklist_lists_every_class(self) -> None:
        classes = yaml.safe_load(CLASSES.read_text(encoding="utf-8"))
        rows = re.findall(r"^\| `([a-z0-9-]+)` \|", checklist_section(), re.M)
        self.assertEqual(sorted(rows), sorted(c["id"] for c in classes))


# --- MNT-024: a verified tree is not run again; the tag builds nothing ---------------------------

PROTECT = ROOT / "scripts" / "pipeline" / "protect-main.sh"
HIT = "needs.lookup.outputs.hit != 'true'"
COMMIT = "${{ needs.lookup.outputs.commit }}"
PUBLISHED_TARGETS = {"x86_64-unknown-linux-gnu", "aarch64-unknown-linux-gnu", "aarch64-apple-darwin",
                     "x86_64-apple-darwin", "x86_64-pc-windows-msvc"}
sys.path.insert(0, str(ROOT / "scripts" / "pipeline"))
import lookup  # noqa: E402


def needs_of(job: dict) -> list[str]:
    needs = job.get("needs") or []
    return [needs] if isinstance(needs, str) else list(needs)


def checkouts(job: dict) -> list[dict]:
    return [s for s in steps_of(job) if uses(s, "actions/checkout")]


class VerifiedTree(unittest.TestCase):
    """R-1, R-5: every job waits for the lookup, and `verified` reports whatever happened."""

    def test_every_job_waits_for_the_lookup_and_the_required_check_always_reports(self) -> None:
        ci = jobs(workflow(CI))
        look = ci["lookup"]
        self.assertEqual(set(look.get("outputs") or {}),
                         {"mode", "hit", "run_id", "run_url", "tree", "commit"})
        self.assertEqual((look.get("permissions") or {}).get("actions"), "read")
        self.assertTrue(any("scripts/pipeline/lookup.py" in str(s.get("run", ""))
                            for s in steps_of(look)), "the lookup job does not run lookup.py")
        self.assertIn("github.event.pull_request.head.sha",
                      str((checkouts(look)[0].get("with") or {}).get("ref", "")),
                      "the lookup does not check out a pull request's head")
        for name, job in ci.items():
            if name == "lookup":
                continue
            self.assertIn("lookup", needs_of(job), f"ci.yml job {name!r} does not wait for the lookup")
            if name == "verified":
                continue
            self.assertIn(HIT, str(job.get("if", "")), f"ci.yml job {name!r} runs on a hit")
            if "uses" in job:
                self.assertEqual((job.get("with") or {}).get("ref"), COMMIT,
                                 f"ci.yml job {name!r} does not pass the lookup's commit")
            for s in checkouts(job):
                self.assertEqual((s.get("with") or {}).get("ref"), COMMIT,
                                 f"ci.yml job {name!r} checks out another commit than the lookup's")
        verified = ci["verified"]
        self.assertEqual(verified.get("name"), "verified")
        self.assertEqual(str(verified.get("if")), "always()")
        self.assertEqual(set(needs_of(verified)), set(ci) - {"verified"},
                         "the required check does not wait for every job")
        verdict = step(steps_of(verified), "The tree is verified")
        self.assertIn("scripts/pipeline/verified.py", verdict.get("run", ""))
        self.assertEqual((verdict.get("env") or {}).get("NEEDS_JSON"), "${{ toJSON(needs) }}")
        keep = [s for s in steps_of(verified) if uses(s, "actions/upload-artifact")]
        self.assertEqual(len(keep), 1, "the required check keeps no marker")
        self.assertEqual(keep[0].get("if"), "steps.verdict.outputs.upload == 'true'")
        self.assertEqual(keep[0]["with"]["name"], "${{ steps.verdict.outputs.name }}")
        self.assertEqual(keep[0]["with"].get("retention-days"), 90)
        landed = ci["landed-tree"]
        self.assertIn("github.ref == 'refs/heads/main'", str(landed.get("if", "")))
        self.assertTrue(any("scripts/pipeline/landed_tree.py" in str(s.get("run", ""))
                            for s in steps_of(landed)))

    def test_only_a_release_branch_of_this_repository_runs_the_release_legs(self) -> None:
        ci = jobs(workflow(CI))
        for name in RELEASE_MODE_JOBS:
            self.assertIn("needs.lookup.outputs.mode == 'release'", str(ci[name].get("if", "")),
                          f"ci.yml job {name!r} runs outside a release run")
        self.assertIn("needs.lookup.outputs.mode == 'dev'", str(ci["rust"].get("if", "")))
        self.assertIn("needs.lookup.outputs.mode == 'dev'", str(ci["definition"].get("if", "")),
                      "a release pull request is asked for a contributor's definition")
        dispatch = triggers(workflow(CI)).get("workflow_dispatch") or {}
        self.assertEqual(((dispatch.get("inputs") or {}).get("release_legs") or {}).get("type"),
                         "boolean")

        repo = "owner/kanbanr"

        def pr(head_ref: str, base_ref: str = "main", head_repo: str = repo) -> dict:
            return {"pull_request": {"head": {"ref": head_ref, "repo": {"full_name": head_repo}},
                                     "base": {"ref": base_ref}}}

        self.assertEqual(lookup.mode(pr("release/v0.9.0"), "pull_request", repo, {}), "release")
        self.assertEqual(lookup.mode(pr("release/v0.9.0", head_repo="someone/kanbanr"),
                                     "pull_request", repo, {}), "dev", "a fork's release branch")
        self.assertEqual(lookup.mode(pr("release/v0.9.0", base_ref="dev"), "pull_request", repo, {}),
                         "dev", "a release branch into another base")
        self.assertEqual(lookup.mode(pr("feat/x"), "pull_request", repo, {}), "dev")
        self.assertEqual(lookup.mode({}, "push", repo, {}), "dev")
        self.assertEqual(lookup.mode({}, "workflow_dispatch", repo, {"release_legs": True}), "release")
        self.assertEqual(lookup.mode({}, "workflow_dispatch", repo, {"release_legs": "false"}), "dev")


class ReleaseLegs(unittest.TestCase):
    """R-4: each published target is built once, its tests run that build, and that build ships."""

    def test_each_published_target_builds_once_tests_that_build_and_packages_it(self) -> None:
        legs = jobs(workflow(CI))["release-legs"]
        include = ((legs.get("strategy") or {}).get("matrix") or {}).get("include") or []
        self.assertEqual({leg["target"] for leg in include}, PUBLISHED_TARGETS)
        self.assertEqual(len({leg["os"] for leg in include}), 5,
                         "each target should run on a runner of its own system and silicon")
        steps = steps_of(legs)
        runs = [str(s.get("run", "")) for s in steps]
        builds = [i for i, r in enumerate(runs) if re.search(r"\bcargo build\b", r)]
        self.assertEqual(len(builds), 1, "the release leg should build once")
        self.assertIn("--release -p kanbanr-cli --target ${{ matrix.target }}", runs[builds[0]])

        def at(pattern: str) -> int:
            found = [i for i, r in enumerate(runs) if re.search(pattern, r)]
            self.assertEqual(len(found), 1, f"expected one step running {pattern!r}")
            return found[0]

        stage = at(r"stage-binary\.sh stage ")
        test = at(r"scripts/test\.sh")
        check = at(r"stage-binary\.sh check ")
        self.assertLess(builds[0], stage)
        self.assertLess(stage, test, "the tests are built before the binary is staged")
        self.assertLess(test, check)
        for var in ("KANBANR_TEST_PROFILE=release", "KANBANR_TEST_TARGET=", "KANBANR_TEST_BIN="):
            self.assertIn(var, runs[test])
        self.assertIn("staged", runs[test].split("KANBANR_TEST_BIN=", 1)[1])
        packages = [i for i, s in enumerate(steps) if str(s.get("name", "")).startswith("Package")]
        self.assertEqual(len(packages), 2, "one package step for Unix, one for Windows")
        for i in packages:
            self.assertGreater(i, check, "a target is packaged before the staged copy was checked")
            self.assertIn("staged/kanbanr", runs[i])
            self.assertNotIn("release/kanbanr", runs[i], "the package takes the unstaged build")
        upload = [s for s in steps if uses(s, "actions/upload-artifact")
                  and str(s["with"]["name"]).startswith("release-")]
        self.assertEqual(len(upload), 1)
        self.assertEqual(upload[0]["with"]["name"], "release-${{ matrix.target }}")


class Protection(unittest.TestCase):
    """R-5: main takes only a fast-forward to a commit whose required check is green."""

    def test_the_protection_request_requires_the_check_and_linear_history_for_administrators_too(self) -> None:
        env = {k: v for k, v in os.environ.items() if k != "GITHUB_REPOSITORY"}
        done = subprocess.run(["sh", str(PROTECT), "owner/repo"], capture_output=True, text=True,
                              env={**env, "GH": "false"}, check=True)
        head, _, body = done.stdout.partition("\n")
        self.assertEqual(head, "PUT repos/owner/repo/branches/main/protection")
        req = json.loads(body)
        self.assertEqual(req["required_status_checks"], {"strict": False,
                                                         "checks": [{"context": "verified"}]})
        self.assertIs(req["enforce_admins"], True)
        self.assertIs(req["required_linear_history"], True)
        self.assertIsNone(req["required_pull_request_reviews"])
        self.assertIs(req["allow_force_pushes"], False)
        self.assertIs(req["allow_deletions"], False)
        # Without --apply nothing is sent (GH=false would fail the run).
        self.assertNotIn("--apply", done.stdout)
        # The check it requires is the verified job's own name.
        self.assertEqual(jobs(workflow(CI))["verified"].get("name"), "verified")


# --- DEF-137: a test that asserts a time budget runs with every test thread ----------------------
CRATES = ROOT / "api" / "crates"
BUDGET_FIXTURE = Path(__file__).resolve().parent / "fixtures" / "time-budgets"
MARKER = re.compile(r"^\s*// time-budget:\s*(.*)$")
TEST_ATTR = re.compile(r"^\s*#\[(?:tokio::)?test\b")
FN_LINE = re.compile(r"^(\s*)(?:pub(?:\([^)]*\))?\s+)?(?:async\s+)?fn\s+(\w+)")
MOD_LINE = re.compile(r"^(\s*)(?:pub(?:\([^)]*\))?\s+)?mod\s+(\w+)\s*\{\s*$")
# A measured duration: `.elapsed()`, or one `Instant` taken from another (a deadline's
# `saturating_duration_since(Instant::now())` and the Unix epoch are not measurements).
TIMED = re.compile(r"\.elapsed\(\)|(?<!saturating_)duration_since\((?!\s*(?:std::time::)?UNIX_EPOCH)")
FULL_THREADS = "num-test-threads"


def module_of(path: Path) -> list[str]:
    """The module path a file's items live in: `src/a/b.rs` is `a::b`; lib, main, mod and an
    integration test's own file are their binary's root."""
    parts = path.parts
    if "tests" in parts and "src" not in parts:
        return []
    rel = list(parts[parts.index("src") + 1:])
    rel[-1] = Path(rel[-1]).stem
    if rel[-1] in ("lib", "main", "mod"):
        rel.pop()
    return rel


def functions(lines: list[str]) -> list[tuple[int, int, str, list[str], bool]]:
    """Each fn as (first line, last line, name, inline modules around it, inside a
    `#[cfg(test)]` module), from rustfmt's indentation: a body ends at the first `}` at the fn's
    own indentation."""
    out, mods = [], []
    for i, line in enumerate(lines):
        while mods and line.rstrip() == mods[-1][0] + "}":
            mods.pop()
        m = MOD_LINE.match(line)
        if m:
            mods.append((m.group(1), m.group(2), i > 0 and lines[i - 1].strip() == "#[cfg(test)]"))
            continue
        m = FN_LINE.match(line)
        if not m:
            continue
        end = i
        if not line.rstrip().endswith("}"):
            while end < len(lines) - 1 and lines[end].rstrip() != m.group(1) + "}":
                end += 1
        out.append((i, end, m.group(2), [mod[1] for mod in mods], any(mod[2] for mod in mods)))
    return out


def test_attr_line(lines: list[str], fn_at: int) -> int | None:
    """The line of the fn's `#[test]` (or `#[tokio::test]`), if it is a test."""
    at = fn_at - 1
    while at >= 0 and lines[at].strip().startswith(("#[", "//")):
        if TEST_ATTR.match(lines[at]):
            return at
        at -= 1
    return None


def time_budget_scan(crates: Path) -> tuple[dict[str, str], list[str]]:
    """Every marked time-budget test by its full name, and what is wrong: a test that measures
    time with no `// time-budget:` marker directly above its `#[test]`, or a `no` with no reason."""
    budgets: dict[str, str] = {}
    problems: list[str] = []
    for path in sorted(crates.rglob("*.rs")):
        if "target" in path.relative_to(crates).parts:
            continue
        lines = path.read_text(encoding="utf-8").splitlines()
        rel = path.relative_to(crates).as_posix()
        in_tests = "src" not in path.relative_to(crates).parts
        fns = functions(lines)
        tests = {i: test_attr_line(lines, i) for i, *_ in fns}
        # A helper of the tests that measures time makes each test that calls it a timed one.
        helpers = {name for i, end, name, _, test_mod in fns
                   if tests[i] is None and (in_tests or test_mod)
                   and any(TIMED.search(l) for l in lines[i:end + 1])}
        for i, end, name, mods, _ in fns:
            attr = tests[i]
            if attr is None:
                continue
            body = lines[i + 1:end + 1]
            timed = any(TIMED.search(l) for l in body) or any(
                re.search(rf"\b{h}\s*\(", l) for h in helpers for l in body)
            marker = MARKER.match(lines[attr - 1]) if attr > 0 else None
            full = "::".join([*module_of(path.relative_to(crates)), *mods, name])
            if marker is None:
                if timed:
                    problems.append(f"{rel}: {name} measures time with no `// time-budget:` marker")
                continue
            what = marker.group(1).strip()
            if what == "no" or what.startswith("no,") or what.startswith("no "):
                if not what[2:].strip(" ,"):
                    problems.append(f"{rel}: {name}: a `no` marker needs a reason")
            elif what:
                budgets[full] = what
            else:
                problems.append(f"{rel}: {name}: the marker names nothing it measures")
    return budgets, problems


def budget_overrides(config: dict, profile: str) -> list[dict]:
    """The overrides a profile sets that name time-budget tests (`test(=…)` in the filter)."""
    return [o for o in config.get("profile", {}).get(profile, {}).get("overrides", [])
            if "test(=" in str(o.get("filter", ""))]


def filter_names(override: dict) -> set[str]:
    return set(re.findall(r"test\(=([^)\s]+)\)", str(override.get("filter", ""))))


def time_budget_findings(crates: Path, nextest: Path) -> list[str]:
    """What the runner's configuration and the tests' markers disagree on, by test name."""
    budgets, problems = time_budget_scan(crates)
    config = tomllib.loads(nextest.read_text(encoding="utf-8"))
    overrides = budget_overrides(config, "default")
    if len(overrides) != 1:
        return [*problems, f"the default profile has {len(overrides)} time-budget overrides, not one"]
    override = overrides[0]
    if override.get("threads-required") != FULL_THREADS:
        problems.append(f"the time-budget override asks for {override.get('threads-required')!r} "
                        f"threads, not {FULL_THREADS!r}")
    listed = filter_names(override)
    problems += [f"{name} asserts a time budget and is not in the override's filter"
                 for name in sorted(set(budgets) - listed)]
    problems += [f"{name} is in the override's filter and is not a marked time-budget test"
                 for name in sorted(listed - set(budgets))]
    # nextest applies a profile's own overrides first, then the default profile's: a profile
    # that sets threads-required again for these tests would replace the default's.
    for profile, body in config.get("profile", {}).items():
        if profile == "default":
            continue
        for o in body.get("overrides", []):
            if "threads-required" in o and o["threads-required"] != FULL_THREADS:
                problems.append(f"the {profile} profile sets threads-required to "
                                f"{o['threads-required']!r} over the time-budget override")
    return problems


class Budgets(unittest.TestCase):
    """DEF-137: a test that asserts a time budget runs while no other test runs, in every profile."""

    def test_every_time_budget_test_takes_every_test_thread_in_each_profile(self) -> None:
        """R-1: each marked test is in the default profile's override, which asks for every test
        thread, and no other profile replaces it."""
        budgets, _ = time_budget_scan(CRATES)
        self.assertTrue(budgets, "no test is marked `// time-budget:`")
        config = tomllib.loads(NEXTEST.read_text(encoding="utf-8"))
        [override] = budget_overrides(config, "default")
        self.assertEqual(override["threads-required"], FULL_THREADS)
        self.assertEqual(sorted(filter_names(override)), sorted(budgets))
        profiles = [p for p in config["profile"] if p != "default"]
        self.assertIn("hosted", profiles)
        for profile in profiles:
            for o in config["profile"][profile].get("overrides", []):
                self.assertNotIn("threads-required", o, f"{profile} replaces the override")
        self.assertEqual(time_budget_findings(CRATES, NEXTEST), [])

    def test_a_budget_test_outside_the_configuration_is_named(self) -> None:
        """R-2: an unmarked timed test, a marked test missing from the filter and a `no` with no
        reason are each named; over the repository nothing is."""
        found = time_budget_findings(BUDGET_FIXTURE / "crates", BUDGET_FIXTURE / "nextest.toml")
        self.assertEqual(sorted(found), sorted([
            "demo/src/lib.rs: unmarked_budget measures time with no `// time-budget:` marker",
            "demo/tests/reads.rs: timed_through_a_helper measures time with no `// time-budget:` marker",
            "demo/src/lib.rs: bare_no: a `no` marker needs a reason",
            "tests::marked_but_not_listed asserts a time budget and is not in the override's filter",
            "the hosted profile sets threads-required to 1 over the time-budget override",
        ]))
        self.assertEqual(time_budget_findings(CRATES, NEXTEST), [])


# --- MNT-027: build once; the ship build and the test build are one set of units -----------------
CORE_MANIFEST = CRATES / "kanbanr-core" / "Cargo.toml"


def resolved_features(args: list[str]) -> dict[str, set[str]]:
    """Each package's resolved feature lists, from `cargo tree` (which compiles nothing), keyed by
    name and version. A package can appear once as a host unit and once as a target unit, so each
    key maps to the set of feature lists seen for it."""
    done = subprocess.run(
        ["cargo", "tree", "--locked", *args, "--target", "x86_64-unknown-linux-gnu",
         "--prefix", "none", "-f", "{p}|{f}"],
        cwd=ROOT / "api", capture_output=True, text=True, check=True)
    found: dict[str, set[str]] = {}
    for line in done.stdout.splitlines():
        line = line.strip()
        if line.endswith(" (*)"):
            line = line[: -len(" (*)")]
        if not line:
            continue
        package, _, features = line.partition("|")
        key = " ".join(package.split()[:2])
        found.setdefault(key, set()).add(features.strip())
    return found


class BuildOnce(unittest.TestCase):
    """MNT-027: make ci compiles every unit once."""

    def test_the_ship_build_and_the_test_build_resolve_the_same_features(self) -> None:
        """R-1: every package in the shipped CLI's closure resolves the same features in the
        workspace test build, so the test build's units are the ship build's units."""
        ship = resolved_features(["-p", "kanbanr-cli", "-e", "normal,build"])
        test = resolved_features(["--workspace", "-e", "normal,build,dev"])
        self.assertIn("kanbanr-cli", " ".join(ship))
        differ = [f"{pkg}: ship {sorted(lists)} test {sorted(test.get(pkg, set()))}"
                  for pkg, lists in sorted(ship.items()) if test.get(pkg) != lists]
        self.assertEqual(differ, [], "the test build resolves other features than the ship build:\n"
                         + "\n".join(differ))
        core = tomllib.loads(CORE_MANIFEST.read_text(encoding="utf-8"))
        self.assertNotIn("schema", core.get("features", {}))
        gated = [f"{p.relative_to(ROOT).as_posix()}:{n}"
                 for p in sorted(CRATES.rglob("*.rs"))
                 for n, line in enumerate(p.read_text(encoding="utf-8").splitlines(), 1)
                 if re.search(r'feature\s*=\s*"schema"', line)]
        self.assertEqual(gated, [])

    BUILT_STEPS = {
        ("ci.yml", "checks", "The published OpenAPI matches the code"),
        ("ci.yml", "checks", "Build stamp follows HEAD in a worktree"),
        ("ci.yml", "release-legs", "Build CLI"),
        ("ci.yml", "release-legs", "Stage the binary"),
        ("deploy.yml", "kind", "Build the web monitor"),
        ("deploy.yml", "kind", "Build the CLI"),
        ("deploy.yml", "kind", "Stage the binary"),
        ("deploy.yml", "kind", "The image's binary is the built binary"),
    }

    def test_the_local_gate_builds_once_and_its_test_steps_run_that_build(self) -> None:
        """R-1: make ci compiles the CLI and the release tests once, in its build stage, and every
        later test step runs that build."""
        plan = ci_local.PLAN
        order = list(plan)
        self.assertLess(order.index("deps.yml"), order.index("ci.yml"))
        rust = plan["ci.yml"]["rust"]
        for name in ("Test", "Build the monitor (web/dist)", "The run left a JUnit report with a time for every test"):
            self.assertEqual(rust[name], ci_local.DEV_ONLY, name)
        self.assertNotEqual(plan["ci.yml"]["definition"]["Build the CLI"], ci_local.LOCAL)
        built = {(wf, job, name) for wf, jobs_ in plan.items() for job, names in jobs_.items()
                 for name, decision in names.items() if decision == ci_local.BUILT}
        self.assertEqual(built, self.BUILT_STEPS)
        for where in (ci_local.BUILD_HOOK, ci_local.IMAGE_AFTER, ci_local.HOSTED_AFTER):
            self.assertEqual(where[:2], ("ci.yml", "release-legs"))
        self.assertEqual(ci_local.KEEP, {("ci.yml", "release-legs", "Test the staged binary")})

        script = (ROOT / "scripts" / "pipeline" / "build-once.sh").read_text()
        cli_mode, _, rest = script.partition("    gate) ;;")
        cli_mode = cli_mode[cli_mode.index("    cli)"):]
        gate_mode = rest[rest.index("esac"):]
        code = [line.strip() for line in gate_mode.splitlines() if line.strip() and not line.strip().startswith("#")]
        self.assertFalse([line for line in code if "cargo build" in line])
        archives = [i for i, line in enumerate(code) if "scripts/test.sh --archive" in line]
        stages = [i for i, line in enumerate(code) if "stage-binary.sh stage" in line]
        self.assertEqual(len(archives), 1, code)
        self.assertEqual(len(stages), 1, code)
        self.assertLess(archives[0], stages[0])
        builds = [line for line in cli_mode.splitlines() if "cargo build" in line]
        self.assertEqual(len(builds), 1, builds)
        legs = jobs(workflow(CI))["release-legs"]
        build_cli = step(steps_of(legs), "Build CLI")
        want = build_cli["run"].strip().replace("${{ matrix.target }}", '"$T"')
        self.assertIn(want, builds[0])
        labels = re.findall(r'check "(ci\.yml [^"]+)"', script)
        covered = {(f"{label.split()[0]}",) + tuple(label.split(" ", 1)[1].split(": ", 1)) for label in labels
                   if label.split(" ", 1)[1].split(":", 1)[0] == "checks"}
        self.assertEqual(covered, {s for s in self.BUILT_STEPS if s[1] == "checks"})
        test_step = step(steps_of(legs), "Test the staged binary")
        self.assertEqual((test_step.get("env") or {}).get("KANBANR_GIT_SHA"),
                         (build_cli.get("env") or {}).get("KANBANR_GIT_SHA"))

        # The archive run builds nothing.
        if os.name != "nt":
            import tempfile

            with tempfile.TemporaryDirectory() as tmp:
                bin_dir, log = Path(tmp) / "bin", Path(tmp) / "cargo.log"
                bin_dir.mkdir()
                cargo = bin_dir / "cargo"
                cargo.write_text('#!/bin/sh\nprintf "%s\\n" "$*" >> "$STUB_LOG"\n'
                                 '[ "$1 $2" = "nextest --version" ] && echo "cargo-nextest 0.9.151"\nexit 0\n')
                cargo.chmod(0o755)
                archive = Path(tmp) / "tests.tar.zst"
                archive.write_bytes(b"archive")
                staged = Path(tmp) / "kanbanr"
                staged.write_text("#!/bin/sh\n")
                staged.chmod(0o755)
                env = {"PATH": f"{bin_dir}:/usr/bin:/bin", "STUB_LOG": str(log),
                       "KANBANR_TEST_ARCHIVE": str(archive), "KANBANR_TEST_BIN": str(staged)}
                done = subprocess.run(["sh", str(ROOT / "scripts" / "test.sh")], env=env,
                                      capture_output=True, text=True, timeout=30)
                self.assertEqual(done.returncode, 0, done.stderr)
                calls = log.read_text().splitlines()
                runs = [c for c in calls if c.startswith("nextest run --archive-file ") and "--workspace-remap " in c]
                self.assertEqual(len(runs), 1, calls)
                self.assertFalse([c for c in calls if c.startswith(("build", "test ", "nextest archive"))], calls)

        unread = [p.relative_to(ROOT).as_posix() for p in sorted(CRATES.glob("*/tests/*.rs"))
                  if "CARGO_BIN_EXE_kanbanr" in p.read_text(encoding="utf-8")
                  and "KANBANR_TEST_BIN" not in p.read_text(encoding="utf-8")]
        self.assertEqual(unread, [], "these tests run CARGO_BIN_EXE_kanbanr and ignore the staged binary")

    def test_every_image_build_is_given_the_built_binary(self) -> None:
        """R-2: every image build is given a binary built and tested before it."""
        producers = {
            ("ci.yml", "release-extras"): ("release-x86_64-unknown-linux-gnu", "image-binary.sh context"),
            ("deploy.yml", "kind"): (None, "stage-binary.sh stage"),
        }
        seen = set()
        for path in (CI, DEPLOY):
            for name, job in jobs(workflow(path)).items():
                steps = steps_of(job)
                for i, s in enumerate(steps):
                    if not uses(s, "docker/build-push-action"):
                        continue
                    where = (path.name, name)
                    seen.add(where)
                    with_ = s.get("with") or {}
                    context = str(with_.get("context", "."))
                    self.assertNotIn(context, (".", "./"), f"{where}: the image is built from the repository")
                    self.assertIn(where, producers, f"{where}: an image build make ci does not know")
                    download, produce = producers[where]
                    before = steps[:i]
                    if download:
                        self.assertTrue(any(uses(b, "actions/download-artifact")
                                            and (b.get("with") or {}).get("name") == download for b in before),
                                        f"{where}: no download of {download} before the image build")
                    # stage-binary.sh writes api/staged; image-binary.sh context names its folder.
                    self.assertTrue(any(produce in str(b.get("run", ""))
                                        and (context in str(b.get("run", "")) or context == "api/staged")
                                        for b in before), f"{where}: nothing before the build produces {context}")
                    tags = [str(with_.get("tags", ""))] if with_.get("tags") else []
                    tags += ["kanbanr:scan"] if with_.get("outputs") else []
                    after = [str(a.get("run", "")) for a in steps[i + 1:]]
                    self.assertTrue(any("image-binary.sh check" in a and any(tag in a for tag in tags) for a in after),
                                    f"{where}: no image-binary.sh check of the built image after it")
        self.assertEqual(seen, set(producers))
        self.assertIn("release-legs", jobs(workflow(CI))["release-extras"]["needs"])
        command = ci_local.image_build_command(ci_local.TREE / "api/staged", "x")
        self.assertTrue(command[-1].endswith("api/staged"), command)
        for target in ("docker-build", "itest"):
            body = recipe(target)
            self.assertFalse([line for line in body if "docker build" in line], f"make {target} runs docker build itself")
        self.assertTrue(any("scripts/pipeline/build-image.sh" in line for line in recipe("docker-build")))
        self.assertTrue(any("docker-build" in line for line in recipe("itest")))
        lib = (ROOT / "deploy" / "tests" / "lib.sh").read_text()
        self.assertIn("scripts/pipeline/build-image.sh", lib)
        self.assertNotRegex(lib, r"docker build\b")
        compose = yaml.safe_load((ROOT / "docker" / "docker-compose.yml").read_text())
        self.assertEqual(compose["services"]["kanbanr"]["build"]["context"], "../api/staged")
        # Nothing but the builder image's own build takes the repository root as the image's context.
        root_context = re.compile(r"docker build\b[^\n]*-f\s+\S*docker/Dockerfile\b[^\n]*\s\.(\s|$)")
        tracked = subprocess.run(["git", "ls-files", "-z"], cwd=ROOT, capture_output=True, check=True).stdout
        found = []
        for rel in filter(None, tracked.decode().split("\0")):
            if rel == "docker/builder.Dockerfile" or not rel.endswith((".sh", ".py", ".yml", ".yaml", ".md", ".rs", "Makefile", ".toml")):
                continue
            if rel.startswith(("CHANGELOG", "docs/guide/project/changelog", "docs/guide/releases/")):
                continue
            path = ROOT / rel
            if not path.is_file():
                continue
            text = path.read_text(encoding="utf-8", errors="replace")
            found += [f"{rel}:{n}" for n, line in enumerate(text.splitlines(), 1) if root_context.search(line)]
        self.assertEqual(found, [], "an image built from the repository root, which compiles the binary again")

    def test_the_dockerfile_runs_no_compiler(self) -> None:
        """R-2: the image is given the binary already built and tested; its build compiles nothing."""
        steps = [re.sub(r"\\\n\s*", " ", s).strip() for s in re.split(r"(?<!\\)\n", DOCKERFILE.read_text())]
        steps = [s for s in steps if s and not s.startswith("#")]
        froms = [s for s in steps if s.startswith("FROM ")]
        self.assertEqual(froms, ["FROM debian:trixie-slim"])
        self.assertFalse([s for s in steps if s.startswith("COPY") and "--from" in s])
        tools = re.compile(r"\b(cargo|rustc|cargo-chef|rustup|gcc|make|npm|node)\b")
        self.assertEqual([s for s in steps if tools.search(s)], [])
        copies = [s for s in steps if s.startswith(("COPY ", "ADD "))]
        self.assertEqual(copies, ["COPY kanbanr /usr/local/bin/kanbanr"])
        self.assertIsNone(ci_local.dockerfile_refreshes_packages(DOCKERFILE.read_text()))

    def test_the_builder_image_names_a_user_and_a_health_setting(self) -> None:
        """The builder image names a non-root user and a health setting, so the local image scan finds nothing in it (DEF-141)."""
        lines = BUILDER_DOCKERFILE.read_text().splitlines()
        users = [s.strip() for s in lines if s.startswith("USER ")]
        self.assertEqual(len(users), 1, "docker/builder.Dockerfile must name exactly one USER line")
        value = users[0][len("USER "):].strip()
        self.assertNotIn(value, ("root", "0"), "docker/builder.Dockerfile: USER must not be root")
        self.assertFalse(value.startswith("0:"), "docker/builder.Dockerfile: USER must not be uid 0")
        healths = [s for s in lines if s.startswith("HEALTHCHECK")]
        self.assertTrue(healths, "docker/builder.Dockerfile must carry a HEALTHCHECK line")


class MacosBuildDeps(unittest.TestCase):
    """DEF-145 R-2: a macOS step installs cmake only where the runner has none. An upgrade of the
    runner's cmake compiles it from source on Intel macOS and used half the leg's time limit."""

    def test_cmake_is_installed_only_where_missing(self):
        found = 0
        for path in sorted(WORKFLOWS.glob("*.yml")):
            for n, line in enumerate(path.read_text().splitlines(), 1):
                if line.lstrip().startswith("#") or "brew install cmake" not in line:
                    continue
                found += 1
                before = line.split("brew install cmake")[0]
                self.assertRegex(before, r"command -v cmake\b.*\|\|\s*$",
                                 f"{path.name}:{n}: check for cmake before installing it")
        self.assertGreaterEqual(found, 2, "the macOS steps of ci.yml install cmake where it is missing")


if __name__ == "__main__":
    unittest.main()
