#!/usr/bin/env python3
"""Flag tests that compare file paths without resolving them (FTR-124, lesson L-46).

    lint_test_paths.py [--root DIR]

Reads every `.rs` file under `api/crates/*/tests/` and every `#[cfg(test)]` module under
`api/crates/*/src/` (an out-of-line one, `#[cfg(test)] mod x;`, as its whole file), prints
`<file>:<line>: <rule>: <statement>` for each hit and exits 1 when there is one.

A path a test was given differs from the resolved path the product prints on macOS (`/var` and
`/private/var`) and on Windows (a short and a long user folder, `\\` separators), so a test that
compares the two as text passes on Linux and fails on the hosted runners. The rules:

- `prefix`: `.starts_with(`, `.ends_with(` or `.strip_prefix(` with an argument that is not a
  string or character literal, in a statement that names a path, unless the statement, or the
  `let` that bound each operand in the same function, calls `canonicalize(`, or the statement
  compares components (`file_name()`, `file_stem()`).
- `text`: `.to_string_lossy()`, `.display()` or `.to_str()` in a statement that also compares
  (`contains(`, `starts_with(`, `ends_with(`, `assert_eq!`, `assert_ne!`, `==`); or a `let` made
  with one of them whose name is later an argument of a comparison in the same function. A
  statement that calls `canonicalize(` or `file_name()` is clean.
- `joined`: a `format!` whose text has `/` beside a `{}` filled from `.display()` or
  `.to_string_lossy()`.
- `waiver`: `// path-compare: ok, <reason>` on a hit's line or the line above waives it; the
  waiver without a reason is itself a hit.

The lint reads text and knows no types.
"""

from __future__ import annotations

import argparse
import bisect
import re
import sys
from pathlib import Path
from typing import NamedTuple

ROOT = Path(__file__).resolve().parents[1]
MAX_LINES = 12
CUT = 120


class Hit(NamedTuple):
    file: str
    line: int
    rule: str
    statement: str


# --- masking: comments and literal contents become spaces, so braces and `;` in them are not code ---

_CHAR = re.compile(r"'(?:\\u\{[0-9a-fA-F]+\}|\\.|[^\\'\n])'")
_RAW = re.compile(r'b?r(#*)"')


def mask(text: str) -> str:
    """`text` with comments blanked and string and character literals' contents blanked (quotes and
    newlines kept), the same length, so an offset means the same place in both."""
    out = list(text)
    n, i = len(text), 0

    def blank(a: int, b: int) -> None:
        for k in range(a, b):
            if out[k] != "\n":
                out[k] = " "

    while i < n:
        c = text[i]
        prev = text[i - 1] if i else " "
        if text.startswith("//", i):
            j = text.find("\n", i)
            j = n if j < 0 else j
            blank(i, j)
            i = j
        elif text.startswith("/*", i):
            depth, j = 1, i + 2
            while j < n and depth:
                if text.startswith("/*", j):
                    depth, j = depth + 1, j + 2
                elif text.startswith("*/", j):
                    depth, j = depth - 1, j + 2
                else:
                    j += 1
            blank(i, j)
            i = j
        elif c in "rb" and not (prev.isalnum() or prev == "_") and (m := _RAW.match(text, i)):
            close = '"' + m.group(1)
            start = m.end()
            j = text.find(close, start)
            j = n if j < 0 else j
            blank(start, j)
            i = j + len(close)
        elif c == '"':
            j = i + 1
            while j < n and text[j] != '"':
                j += 2 if text[j] == "\\" else 1
            blank(i + 1, min(j, n))
            i = j + 1
        elif c == "'" and (m := _CHAR.match(text, i)):
            blank(i + 1, m.end() - 1)
            i = m.end()
        else:
            i += 1
    return "".join(out)


def _line_of(text: str, offset: int) -> int:
    return text.count("\n", 0, offset) + 1


def _segments(masked: str) -> list[tuple[int, int]]:
    """(start, end) offsets of each statement: from a `;`, `{` or `}` to the next one, cut to its
    last MAX_LINES lines; blank ones dropped."""
    spans, start = [], 0
    for m in re.finditer(r"[;{}]", masked + ";"):
        a, b = start, m.start()
        start = m.end()
        body = masked[a:b]
        if not body.strip():
            continue
        a += len(body) - len(body.lstrip())
        lines = masked[a:b].split("\n")
        if len(lines) > MAX_LINES:
            a = b - len("\n".join(lines[-MAX_LINES:]))
            a += len(masked[a:b]) - len(masked[a:b].lstrip())
        spans.append((a, b))
    return spans


def _one_line(text: str) -> str:
    return " ".join(text.split())[:CUT]


def statements(text: str) -> list[tuple[int, str]]:
    """Each statement's first line and its text, whitespace collapsed."""
    masked = mask(text)
    return [(_line_of(text, a), " ".join(text[a:b].split())) for a, b in _segments(masked)]


# --- where the tests are ---

_CFG_TEST = re.compile(r"#\[cfg\((?:test|all\(test\b[^\]]*)\)\]")
_MOD_BLOCK = re.compile(r"\s*(?:#\[[^\]]*\]\s*)*(?:pub(?:\([^)]*\))?\s+)?mod\s+\w+\s*\{")


def _is_test_file(path: Path) -> bool:
    parts = path.as_posix().split("/")
    return any(parts[k] == "crates" and k + 2 < len(parts) and parts[k + 2] == "tests"
               for k in range(len(parts)))


def test_regions(path: Path, text: str) -> list[tuple[int, int]]:
    """The (first, last) lines of test code in `path`: all of a crate's `tests/` file, else each
    inline `#[cfg(test)]` module."""
    last = text.count("\n") + 1
    if _is_test_file(path):
        return [(1, last)]
    masked = mask(text)
    regions = []
    for m in _CFG_TEST.finditer(masked):
        block = _MOD_BLOCK.match(masked, m.end())
        if not block:
            continue
        depth, j = 1, block.end()
        while j < len(masked) and depth:
            depth += {"{": 1, "}": -1}.get(masked[j], 0)
            j += 1
        regions.append((_line_of(text, m.start()), _line_of(text, j - 1)))
    return regions


def _out_of_line_tests(path: Path, text: str) -> list[Path]:
    """Files holding `#[cfg(test)] mod x;` modules declared in `path`."""
    masked = mask(text)
    found = []
    here = path.parent if path.name in ("mod.rs", "lib.rs", "main.rs") else path.with_suffix("")
    for m in _CFG_TEST.finditer(masked):
        decl = re.compile(r"\s*(?:#\[[^\]]*\]\s*)*(?:pub(?:\([^)]*\))?\s+)?mod\s+(\w+)\s*;").match(masked, m.end())
        if not decl:
            continue
        attrs = text[m.end():decl.end()]
        named = re.search(r'#\[path\s*=\s*"([^"]+)"\]', attrs)
        candidates = ([path.parent / named.group(1)] if named
                      else [here / f"{decl.group(1)}.rs", here / decl.group(1) / "mod.rs"])
        found += [c for c in candidates if c.is_file()]
    return found


# --- the rules ---

_PATHISH = ("temp_dir(", "tempdir(", "TempDir", ".path()", ".join(", "Path")
_TEXTOPS = (".to_string_lossy()", ".display()", ".to_str()")
_COMPARE_CALLS = ("contains(", "starts_with(", "ends_with(")
_COMPARES = (*_COMPARE_CALLS, "assert_eq!", "assert_ne!", "==")
_CLEAN_TEXT = ("canonicalize(", "file_name()", "file_stem()")
_PREFIX = re.compile(r"\.(starts_with|ends_with|strip_prefix)\(")
# A literal, or a constant (`TEMP_SUFFIX`, `crate::atomic::TEMP_SUFFIX`): not a path a test was given.
_LITERAL = re.compile(r"""\s*[&*]*\s*(?:b?r#*"|b?"|b?'|(?:\w+::)*[A-Z][A-Z0-9_]*\s*[),])""")
_LET = re.compile(r"\blet\s+(?:mut\s+)?(\w+)\b[^=;]*=(?!=)")
_FN = re.compile(r"\bfn\s+\w+")
_WAIVER = re.compile(r"//\s*path-compare:\s*ok\b(.*)")


def _close(masked: str, open_at: int) -> int:
    """The offset just after the `)` that closes the `(` at `open_at`."""
    depth, j = 0, open_at
    while j < len(masked):
        depth += {"(": 1, ")": -1, "[": 1, "]": -1}.get(masked[j], 0)
        j += 1
        if depth == 0:
            break
    return j


def _receiver_root(masked: str, dot: int, floor: int) -> str | None:
    """The first identifier of the expression a method is called on (`out` in `out.path().x`)."""
    j = dot
    while j > floor:
        c = masked[j - 1]
        if c in ")]":
            depth, k = 0, j
            while k > floor:
                k -= 1
                depth += {")": 1, "]": 1, "(": -1, "[": -1}.get(masked[k], 0)
                if depth == 0:
                    break
            j = k
        elif c.isalnum() or c in "_.?:" or c in "&*":
            j -= 1
        else:
            break
    m = re.match(r"[&*\s]*(\w+)", masked[j:dot])
    return m.group(1) if m else None


def _arg_root(masked: str, open_paren: int) -> str | None:
    m = re.match(r"[&*\s]*(?:mut\s+)?(\w+)", masked[open_paren + 1:])
    return m.group(1) if m else None


def _bound_with(masked: str, name: str, lo: int, hi: int) -> tuple[int, int] | None:
    """The span of the last `let <name> = …;` between `lo` and `hi`."""
    found = None
    for m in re.finditer(rf"\blet\s+(?:mut\s+)?{re.escape(name)}\b[^=;]*=(?!=)", masked[lo:hi]):
        end = masked.find(";", lo + m.end())
        found = (lo + m.start(), len(masked) if end < 0 else end)
    return found


def _resolved(masked: str, name: str | None, lo: int, hi: int) -> bool:
    if not name:
        return False
    span = _bound_with(masked, name, lo, hi)
    return bool(span) and "canonicalize(" in masked[span[0]:span[1]]


def _word(name: str, text: str) -> bool:
    return re.search(rf"(?<![\w.]){re.escape(name)}\b", text) is not None


_ASSERT = re.compile(r"\b(?:debug_)?assert(_eq|_ne)?!\s*\(")
# What may follow a path's text in a `let` whose value is that text.
_TEXT_TAIL = re.compile(r"(?:\s*(?:\.(?:to_string|into_owned|to_owned|unwrap|as_ref)\(\)|\.expect\([^()]*\)|\?))*\s*$")


def _top_args(masked: str, open_at: int) -> list[tuple[int, int]]:
    """Spans of the top-level arguments of the call whose `(` is at `open_at`."""
    end = _close(masked, open_at) - 1
    spans, depth, start = [], 0, open_at + 1
    for j in range(open_at + 1, end):
        c = masked[j]
        depth += {"(": 1, "[": 1, "{": 1, ")": -1, "]": -1, "}": -1}.get(c, 0)
        if c == "," and depth == 0:
            spans.append((start, j))
            start = j + 1
    spans.append((start, end))
    return [sp for sp in spans if masked[sp[0]:sp[1]].strip()]


def _compared(stmt: str) -> str:
    """The statement without an assertion's message arguments, which print and compare nothing."""
    out = stmt
    for m in _ASSERT.finditer(stmt):
        keep = 2 if m.group(1) else 1
        args = _top_args(stmt, m.end() - 1)
        if len(args) > keep:
            lo, hi = args[keep][0] - 1, args[-1][1]
            out = out[:lo] + " " * (hi - lo) + out[hi:]
    return out


def _compares(stmt: str) -> bool:
    """Whether the statement compares: a comparing call whose argument is not a literal, an
    equality assertion or `==`."""
    for call in _COMPARE_CALLS:
        for m in re.finditer(re.escape(call), stmt):
            if not _LITERAL.match(stmt, m.end()):
                return True
    return any(c in stmt for c in ("assert_eq!", "assert_ne!", "=="))


# Calls whose arguments are compared, or passed through to a comparison.
_THROUGH = {"contains", "starts_with", "ends_with", "assert", "assert_eq", "assert_ne", "debug_assert",
            "debug_assert_eq", "debug_assert_ne", "Some", "Ok", "format", "eq", "ne"}


def _compared_at(stmt: str, at: int) -> bool:
    """Whether the path's text at `at` reaches a comparison, rather than being handed to a call
    (`docs_guard_suggestion(p.to_str().unwrap(), …)`, `.args([p.to_str()…])`) as its input."""
    j, depth = at, 0
    while j > 0:
        j -= 1
        c = stmt[j]
        if c in ")]}":
            depth += 1
        elif c in "([{":
            if depth:
                depth -= 1
                continue
            if c != "(":
                return False
            callee = re.search(r"(\w+)!?\s*$", stmt[:j])
            if not callee:
                continue
            if callee.group(1) not in _THROUGH:
                return False
            if callee.group(1) != "format":
                return True
    return True


def _is_text_of_path(rhs: str) -> bool:
    """Whether a `let`'s value is a path's text: it ends with one of the conversions, or is a
    `format!` that uses one."""
    for op in _TEXTOPS:
        at = rhs.rfind(op)
        if at >= 0 and _TEXT_TAIL.match(rhs[at + len(op):]):
            return True
    return rhs.lstrip().startswith("format!") and any(op in rhs for op in _TEXTOPS)


def _compares_with(stmt: str, name: str) -> bool:
    """Whether `name` is an argument of a comparison in the (masked) statement."""
    for call in _COMPARE_CALLS:
        for m in re.finditer(re.escape(call), stmt):
            if _word(name, stmt[m.end():_close(stmt, m.end() - 1) - 1]):
                return True
    for mac in ("assert_eq!", "assert_ne!"):
        for m in re.finditer(re.escape(mac) + r"\s*\(", stmt):
            if _word(name, stmt[m.end():_close(stmt, m.end() - 1) - 1]):
                return True
    return "==" in stmt and _word(name, stmt)


def _format_hits(text: str, masked: str, a: int, b: int) -> list[int]:
    """Offsets of `format!` calls in [a, b) with `/` beside a `{}` filled from a path's text."""
    hits = []
    for m in re.finditer(r"\bformat!\s*\(", masked[a:b]):
        open_at = a + m.end() - 1
        end = _close(masked, open_at)
        lit = re.match(r'\s*"', masked[open_at + 1:end])
        if not lit:
            continue
        q = open_at + 1 + lit.end() - 1
        close_q = masked.find('"', q + 1)
        fmt = text[q + 1:close_q]
        args, depth, cur = [], 0, close_q + 1
        start = cur
        while cur < end - 1:
            c = masked[cur]
            depth += {"(": 1, "[": 1, "{": 1, ")": -1, "]": -1, "}": -1}.get(c, 0)
            if c == "," and depth == 0:
                args.append(masked[start:cur])
                start = cur + 1
            cur += 1
        args.append(masked[start:cur])
        args = [x for x in args if x.strip()]
        slots = [s for s in re.finditer(r"\{([^{}]*)\}", fmt.replace("{{", "  ").replace("}}", "  "))]
        positional = 0
        for s in slots:
            spec = s.group(1)
            index = None
            if spec == "" or spec.startswith(":"):
                index, positional = positional, positional + 1
            elif re.fullmatch(r"\d+(:.*)?", spec):
                index = int(re.match(r"\d+", spec).group(0))
            beside = fmt[s.start() - 1:s.start()] == "/" or fmt[s.end():s.end() + 1] == "/"
            if (index is not None and beside and index < len(args)
                    and any(op in args[index] for op in (".display()", ".to_string_lossy()"))):
                hits.append(a + m.start())
                break
    return hits


def lint(path: Path, text: str) -> list[Hit]:
    """Every hit in `path`'s test code, waived ones left out."""
    regions = test_regions(path, text)
    if not regions:
        return []
    masked = mask(text)
    lines = text.split("\n")
    name = path.as_posix()
    raw: list[tuple[int, str, str]] = []
    starts = [0] + [m.end() for m in re.finditer("\n", text)]
    fns = [m.start() for m in _FN.finditer(masked)]

    def line_of(offset: int) -> int:
        return bisect.bisect_right(starts, offset)

    def inside(line: int) -> bool:
        return any(lo <= line <= hi for lo, hi in regions)

    spans = [s for s in _segments(masked) if inside(line_of(s[0]))]
    for i, (a, b) in enumerate(spans):
        stmt = masked[a:b]
        shown = _one_line(text[a:b])
        k = bisect.bisect_left(fns, a)
        lo = fns[k - 1] if k else 0
        # prefix
        if any(p in stmt for p in _PATHISH) and not any(c in stmt for c in _CLEAN_TEXT):
            for m in _PREFIX.finditer(stmt):
                open_at = a + m.end() - 1
                if _LITERAL.match(masked, open_at + 1):
                    continue
                recv = _receiver_root(masked, a + m.start(), a)
                arg = _arg_root(masked, open_at)
                if _resolved(masked, recv, lo, a) and _resolved(masked, arg, lo, a):
                    continue
                raw.append((line_of(a + m.start()), "prefix", shown))
                break
        # text, in the statement itself
        clean = any(c in stmt for c in _CLEAN_TEXT)
        compared = _compared(stmt)
        if not clean and _compares(compared):
            ats = [m.start() for op in _TEXTOPS for m in re.finditer(re.escape(op), compared)
                   if _compared_at(compared, m.start())]
            if ats:
                raw.append((line_of(a + min(ats)), "text", shown))
        # text, through a `let` made from a path's text
        let = _LET.match(stmt)
        if let and not clean and _is_text_of_path(stmt[let.end():]):
            k = bisect.bisect_left(fns, b)
            bound, hi = let.group(1), fns[k] if k < len(fns) else len(masked)
            for c, d in spans[i + 1:]:
                if c >= hi:
                    break
                later = masked[c:d]
                if _LET.match(later) and _LET.match(later).group(1) == bound:
                    break  # shadowed
                if any(k in later for k in _CLEAN_TEXT):
                    continue
                if _compares_with(_compared(later), bound):
                    raw.append((line_of(c), "text", _one_line(text[c:d])))
        # joined
        for at in _format_hits(text, masked, a, b):
            raw.append((line_of(at), "joined", shown))

    hits: list[Hit] = []
    seen = set()
    for line, rule, shown in raw:
        if (line, rule) in seen:
            continue
        seen.add((line, rule))
        waived = False
        for k in (line, line - 1):
            m = _WAIVER.search(lines[k - 1]) if 1 <= k <= len(lines) else None
            if m and re.match(r"\s*,\s*\S", m.group(1)):
                waived = True
        if not waived:
            hits.append(Hit(name, line, rule, shown))
    for k, line in enumerate(lines, 1):
        m = _WAIVER.search(line)
        if m and inside(k) and not re.match(r"\s*,\s*\S", m.group(1)):
            hits.append(Hit(name, k, "waiver", "a path-compare waiver must give its reason after `ok,`"))
    return sorted(hits, key=lambda h: (h.line, h.rule))


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.split("\n", 1)[0])
    parser.add_argument("--root", type=Path, default=ROOT, help="the repository (default: this one)")
    args = parser.parse_args(argv)
    root = args.root.resolve()
    crates = root / "api" / "crates"
    out_of_line: set[Path] = set()
    for src in crates.glob("*/src/**/*.rs"):
        out_of_line.update(_out_of_line_tests(src, src.read_text(encoding="utf-8")))
    hits: list[Hit] = []
    for path in sorted({*crates.glob("*/tests/**/*.rs"), *crates.glob("*/src/**/*.rs")}):
        text = path.read_text(encoding="utf-8")
        rel = path.relative_to(root).as_posix()
        # An out-of-line test module is test code throughout, as a tests/ file is.
        as_path = Path("api/crates/_/tests", path.name) if path in out_of_line else Path(rel)
        hits += [h._replace(file=rel) for h in lint(as_path, text)]
    for h in hits:
        print(f"{h.file}:{h.line}: {h.rule}: {h.statement}")
    if hits:
        print(f"{len(hits)} path comparison(s) to resolve or waive "
              "(`// path-compare: ok, <reason>`); see lesson L-46", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
