"""scripts/lint_test_paths.py flags tests that compare paths without resolving them (FTR-124 R-3).

Run with: python3 -m unittest discover -s scripts/tests -p 'test_lint_test_paths.py' -v
"""

from __future__ import annotations

import contextlib
import io
import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import lint_test_paths  # noqa: E402

FIXTURES = Path(__file__).resolve().parent / "fixtures" / "path-lint"


def hits(name: str) -> list[tuple[int, str]]:
    """(line, rule) of each hit in a fixture, read as a crate's tests/ file."""
    text = (FIXTURES / name).read_text(encoding="utf-8")
    found = lint_test_paths.lint(Path("api/crates/fixture/tests") / name, text)
    return [(h.line, h.rule) for h in found]


class Rules(unittest.TestCase):
    def test_an_unresolved_prefix_comparison_is_flagged(self) -> None:
        self.assertEqual(hits("prefix_unresolved.rs"), [(5, "prefix")])

    def test_a_path_turned_to_text_and_compared_is_flagged(self) -> None:
        self.assertEqual(hits("text_compared.rs"), [(5, "text"), (6, "text")])

    def test_a_slash_joined_path_text_is_flagged(self) -> None:
        self.assertEqual(hits("slash_joined.rs"), [(4, "joined")])

    def test_resolved_operands_and_string_prefixes_pass(self) -> None:
        self.assertEqual(hits("resolved_and_literals.rs"), [])

    def test_a_waiver_needs_a_reason(self) -> None:
        self.assertEqual(hits("waiver.rs"), [(6, "prefix"), (6, "waiver")])

    def test_the_two_v0_8_0_forms_are_flagged(self) -> None:
        self.assertEqual(hits("v0_8_0_forms.rs"), [(8, "text"), (21, "prefix")])

    def test_only_test_code_in_a_source_file_is_read(self) -> None:
        text = (FIXTURES / "prefix_unresolved.rs").read_text(encoding="utf-8")
        src = Path("api/crates/fixture/src/lib.rs")
        self.assertEqual(lint_test_paths.lint(src, text), [])
        wrapped = "fn product() {}\n\n#[cfg(test)]\nmod tests {\n" + text + "}\n"
        self.assertEqual([(h.line, h.rule) for h in lint_test_paths.lint(src, wrapped)], [(9, "prefix")])


class Tree(unittest.TestCase):
    def test_the_repository_has_no_unwaived_hit(self) -> None:
        out, err = io.StringIO(), io.StringIO()
        with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
            status = lint_test_paths.main([])
        self.assertEqual(status, 0, out.getvalue()[-4000:])


if __name__ == "__main__":
    unittest.main()
