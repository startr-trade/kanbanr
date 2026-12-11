"""scripts/hosted-conditions.sh runs a command under a hosted runner's conditions (FTR-124 R-1).

Run with: python3 -m unittest discover -s scripts/tests -p 'test_hosted_conditions.py' -v
"""

from __future__ import annotations

import os
import shutil
import subprocess
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
SCRIPT = ROOT / "scripts/hosted-conditions.sh"

# What the command under test reports, one fact a line.
STUB = r"""
echo "nproc=$(nproc)"
echo "tmpdir=$TMPDIR"
echo "resolved=$(cd "$TMPDIR" && pwd -P)"
git config --global --list | sed 's/^/global:/'
echo "identity=$(cd "$TMPDIR" && git config --get-regexp '^user[.]' | wc -l)"
"""


def run(stub: str, *flags: str) -> subprocess.CompletedProcess[str]:
    return subprocess.run(["sh", str(SCRIPT), *flags, "sh", "-c", stub],
                          stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, cwd=ROOT)


def facts(out: str) -> dict[str, str]:
    pairs = [line.split("=", 1) for line in out.splitlines()
             if "=" in line and not line.startswith(("global:", "hosted-conditions:"))]
    return {k: v.strip() for k, v in pairs}


class Leg(unittest.TestCase):
    def test_the_command_sees_four_cpus_autocrlf_no_identity_and_a_symlinked_temp_folder(self) -> None:
        flags: tuple[str, ...] = () if shutil.which("taskset") else ("--no-cpus",)
        proc = run(STUB, *flags)
        self.assertEqual(proc.returncode, 0, proc.stdout)
        got = facts(proc.stdout)
        if not flags:
            self.assertEqual(int(got["nproc"]), min(4, len(os.sched_getaffinity(0))), proc.stdout)
        globals_ = [line[len("global:"):] for line in proc.stdout.splitlines() if line.startswith("global:")]
        self.assertEqual(globals_, ["core.autocrlf=true"], proc.stdout)
        self.assertEqual(got["identity"], "0", proc.stdout)
        self.assertNotEqual(got["tmpdir"], got["resolved"], "TMPDIR must differ from its resolved form")
        self.assertTrue(got["tmpdir"].endswith("/link/tmp"), got["tmpdir"])
        self.assertTrue(got["resolved"].endswith("/real/tmp"), got["resolved"])
        self.assertEqual(got["resolved"][:-len("/real/tmp")], got["tmpdir"][:-len("/link/tmp")])
        self.assertTrue(proc.stdout.startswith("hosted-conditions:"), proc.stdout)

    def test_the_scratch_folder_is_removed_and_the_commands_status_returned(self) -> None:
        proc = run('echo "tmpdir=$TMPDIR"; exit 7', "--no-cpus")
        self.assertEqual(proc.returncode, 7, proc.stdout)
        scratch = Path(facts(proc.stdout)["tmpdir"]).parent.parent
        self.assertTrue(scratch.name.startswith("hosted-conditions."), scratch)
        self.assertFalse(scratch.exists(), f"{scratch} was left behind")


if __name__ == "__main__":
    unittest.main()
