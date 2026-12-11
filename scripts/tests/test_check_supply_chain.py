"""Unit tests for scripts/check_supply_chain.py (MNT-004). Run by `make ci`, or:

    python3 -m unittest scripts/tests/test_check_supply_chain.py
"""

from __future__ import annotations

import json
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import check_supply_chain as csc  # noqa: E402

ROOT = Path(__file__).resolve().parents[2]
SHA = "a" * 40


def cargo(text: str, name: str = "Makefile") -> list[str]:
    return csc.check_cargo(Path(name), text)


class UnlockedCargoTests(unittest.TestCase):
    def test_an_unlocked_cargo_build_is_reported(self) -> None:
        for line in (
            "\tcd api && cargo build --release",
            "      run: cargo test --workspace",
            "RUN cargo chef cook --release --recipe-path recipe.json",
            "cargo install --path crates/kanbanr-cli",
            "cargo metadata --no-deps",
            "cargo build --release \\\n  -p kanbanr-cli",
        ):
            problems = cargo(line)
            self.assertEqual(len(problems), 1, line)
            self.assertIn("Makefile:1:", problems[0])
            self.assertIn("cargo", problems[0])
        py = csc.check_cargo(Path("scripts/x.py"), '    ["cargo", "metadata", "--no-deps"], cwd=x\n')
        self.assertEqual(len(py), 1)
        self.assertTrue(py[0].startswith("scripts/x.py:1:"))
        # the line number is the first line of a joined command
        self.assertIn("Makefile:2:", cargo("a\ncargo build \\\n  -p x\n")[0])

    def test_locked_and_exempt_commands_pass(self) -> None:
        for line in (
            "cargo build --release --locked -p kanbanr-cli",
            "cargo test --frozen",
            "cargo chef cook --release --locked --recipe-path r.json",
            "cargo build --release \\\n  --locked",
            "cargo fmt --all --check",
            "cargo deny check",
            "cargo audit",
            "cargo clean",
            '\t@echo "  install-cli   cargo install the one binary"',
            'echo "cargo install"',
            "# cargo build in a comment",
            "cargo install --path x  # unlocked-ok: the lockfile is regenerated here",
        ):
            self.assertEqual(cargo(line), [], line)
        self.assertEqual(
            csc.check_cargo(Path("a.py"), '["cargo", "build", "--locked"]\n'), []
        )

    def test_an_exemption_without_a_reason_is_reported(self) -> None:
        problems = cargo("cargo build  # unlocked-ok:")
        self.assertEqual(len(problems), 1)
        self.assertIn("needs a reason", problems[0])


class NpmTests(unittest.TestCase):
    def test_npm_install_is_reported(self) -> None:
        for line in (
            "cd web && npm install && npm run build",
            "RUN npm install",
            "run: npm ci || npm install",
        ):
            self.assertTrue(csc.check_npm(Path("Makefile"), line), line)
        self.assertTrue(csc.check_npm(Path("ci.yml"), "run: npm ci || true"))
        self.assertIn("Dockerfile:2:", csc.check_dockerfile("FROM x\nCOPY web/package.json web/package-lock.json* ./\n")[0])

    def test_npm_install_global_passes(self) -> None:
        for line in (
            "npm install -g @vscode/vsce",
            "npm install --global x",
            "cd web && npm ci && npm run build",
            "# npm install in a comment",
            'echo "npm install"',
        ):
            self.assertEqual(csc.check_npm(Path("Makefile"), line), [], line)
        self.assertEqual(csc.check_dockerfile("COPY web/package.json web/package-lock.json ./\n"), [])


def sbom(**over: object) -> str:
    doc: dict[str, object] = {
        "bomFormat": "CycloneDX",
        "specVersion": "1.5",
        "components": [{"type": "library", "name": "serde"}],
    }
    doc.update(over)
    return json.dumps(doc)


class SbomTests(unittest.TestCase):
    def setUp(self) -> None:
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)

    def write(self, text: str) -> Path:
        path = Path(self.tmp.name) / "x.cdx.json"
        path.write_text(text, encoding="utf-8")
        return path

    def test_a_valid_cyclonedx_file_passes(self) -> None:
        self.assertEqual(csc.check_sbom(self.write(sbom())), [])

    def test_an_empty_or_wrong_format_sbom_is_rejected(self) -> None:
        for text in (
            sbom(components=[]),
            sbom(components=None),
            sbom(bomFormat="SPDX"),
            sbom(specVersion=""),
            "not json",
            "[]",
        ):
            self.assertTrue(csc.check_sbom(self.write(text)), text)
        self.assertTrue(csc.check_sbom(Path(self.tmp.name) / "missing.json"))


CI = f"""\
name: CI
jobs:
  release-extras:
    runs-on: ubuntu-latest
    steps:
      - name: Build the SBOMs
        run: scripts/make-sbom.sh "v$v" dist
      - name: Build the image
        uses: docker/build-push-action@{SHA} # v6
        with:
          outputs: type=oci,dest=image.oci.tar,name=kanbanr:release
          sbom: true
          provenance: mode=max
  attest:
    runs-on: ubuntu-latest
    steps:
      - name: Attest the release files
        if: vars.ATTEST_RELEASE != 'false'
        uses: actions/attest-build-provenance@{SHA} # v3.0.0
        with:
          subject-checksums: assets/SHA256SUMS
"""

RELEASE = f"""\
name: release
on:
  push:
jobs:
  release:
    runs-on: ubuntu-latest
    steps:
      - name: The files are the ones the verified run recorded
        run: python3 scripts/pipeline/promote.py verify staged
      - name: Each file's attestation names this repository's CI
        if: vars.ATTEST_RELEASE != 'false'
        run: |
          gh attestation verify "$f" --repo "$GITHUB_REPOSITORY" \\
            --signer-workflow "$GITHUB_REPOSITORY/.github/workflows/ci.yml"
  image:
    runs-on: ubuntu-latest
    steps:
      - name: Push the verified image archive
        id: push
        run: skopeo copy --all --preserve-digests oci-archive:image.oci.tar "docker://$name:$tag"
      - name: Attest the image
        if: vars.ATTEST_RELEASE != 'false'
        uses: actions/attest-build-provenance@{SHA} # v3.0.0
"""


class WorkflowTests(unittest.TestCase):
    """Each MNT-004 guarantee where it lives since MNT-024: removing it is reported."""

    def ci_without(self, text: str) -> list[str]:
        self.assertIn(text, CI)
        return csc.check_release(CI.replace(text, "", 1), RELEASE)

    def release_without(self, text: str) -> list[str]:
        self.assertIn(text, RELEASE)
        return csc.check_release(CI, RELEASE.replace(text, "", 1))

    def test_the_fixture_passes(self) -> None:
        self.assertEqual(csc.check_release(CI, RELEASE), [])

    def test_release_workflow_builds_and_attaches_sboms(self) -> None:
        problems = self.ci_without('        run: scripts/make-sbom.sh "v$v" dist\n')
        self.assertTrue(any("make-sbom.sh" in p for p in problems), problems)

    def test_attestation_steps_are_pinned_and_switchable(self) -> None:
        unpinned = csc.check_release(CI.replace(f"attest-build-provenance@{SHA}",
                                                "attest-build-provenance@v3"), RELEASE)
        self.assertTrue(any("'attest' job: " in p and "not pinned" in p for p in unpinned), unpinned)
        unpinned = csc.check_release(CI, RELEASE.replace(f"attest-build-provenance@{SHA}",
                                                         "attest-build-provenance@v3"))
        self.assertTrue(any("'image' job: " in p and "not pinned" in p for p in unpinned), unpinned)
        self.assertTrue(any("ATTEST_RELEASE" in p for p in csc.check_release(
            CI.replace("vars.ATTEST_RELEASE != 'false'", "true"), RELEASE)))
        self.assertTrue(any("ATTEST_RELEASE" in p for p in csc.check_release(
            CI, RELEASE.replace("vars.ATTEST_RELEASE != 'false'", "true"))))
        # a job without the attestation step
        bare = "uses: actions/attest-build-provenance", "uses: actions/other"
        self.assertTrue(any("'attest' job has no" in p
                            for p in csc.check_release(CI.replace(*bare), RELEASE)))
        self.assertTrue(any("'image' job has no" in p
                            for p in csc.check_release(CI, RELEASE.replace(*bare))))

    def test_the_tag_publishes_only_what_the_marker_and_attestation_verify(self) -> None:
        problems = self.release_without("        run: python3 scripts/pipeline/promote.py verify staged\n")
        self.assertTrue(any("promote.py verify" in p for p in problems), problems)
        problems = csc.check_release(CI, RELEASE.replace("gh attestation verify", "echo"))
        self.assertTrue(any("gh attestation verify" in p for p in problems), problems)

    def test_image_push_carries_sbom_and_provenance(self) -> None:
        self.assertTrue(any("sbom: true" in p for p in self.ci_without("          sbom: true\n")))
        self.assertTrue(
            any("provenance: mode=max" in p for p in self.ci_without("          provenance: mode=max\n"))
        )
        self.assertTrue(any("OCI archive" in p for p in csc.check_release(
            CI.replace("type=oci,", "type=docker,"), RELEASE)))
        self.assertTrue(any("--all" in p for p in csc.check_release(
            CI, RELEASE.replace("skopeo copy --all ", "skopeo copy "))))


class RepoTests(unittest.TestCase):
    def test_this_repository_passes(self) -> None:
        self.assertEqual(csc.check(ROOT), [])


if __name__ == "__main__":
    unittest.main()
