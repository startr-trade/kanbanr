//! Docs and items that fell behind the code (FTR-013).
//!
//! When an item changes a command, a flag, a route, a setting, a stage or a file, the docs and
//! items linked to it may still describe the old thing. This module finds the texts that *name*
//! something an item changed and have not changed since, so a person can read them. It flags and
//! never judges: a flag says which text names which changed name, not that the text is wrong.
//!
//! Four steps, each deterministic:
//! 1. [`item_changes`]: the names in the diff of the commits that reference the item;
//! 2. [`linked`]: the docs and items linked to it, from the board alone;
//! 3. [`scan`]: which of the names a text holds, as whole tokens, with their lines;
//! 4. [`flag_for`] / [`flags_for_item`]: a text is flagged for the names it held when they changed.
//!    An edit after that never closes the flag; only a check does (DEF-050).
//!
//! Nothing is stored. Everything is derived from the board's files and the repository's history
//! on each read (ADR-0005).

use crate::error::{CoreError, Result};
use crate::refs::{self, BoardIndex, Ref};
use crate::{Store, coderepo, git, prepared};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

// ---- names ----------------------------------------------------------------------------------

/// What kind of thing a [`Name`] is; it decides how a text must hold it to match (see [`scan`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum NameKind {
    Flag,
    Command,
    Env,
    Route,
    ConfigKey,
    Name,
    File,
}

/// Something a change put in the code that a text may describe.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Name {
    pub kind: NameKind,
    pub text: String,
}

impl Name {
    fn new(kind: NameKind, text: impl Into<String>) -> Self {
        Name {
            kind,
            text: text.into(),
        }
    }
}

/// Words too common to mean anything as a config key or a stage/status/check name. Dropped from
/// [`NameKind::ConfigKey`] and [`NameKind::Name`].
pub const GENERIC: &[&str] = &[
    "id", "code", "name", "text", "kind", "state", "status", "title", "items", "rev", "note",
    "path", "type", "data", "true", "false", "none", "some", "file", "value", "error", "result",
    "config", "project", "release", "sprint", "stage",
];

/// File base names that say nothing about which file is meant: matched by their full path only.
pub const COMMON_FILES: &[&str] = &[
    "main.rs",
    "lib.rs",
    "mod.rs",
    "index.md",
    "README.md",
    "Cargo.toml",
    "package.json",
    "openapi.json",
];

/// The published API description, read for routes only: it is where a route change surfaces.
const OPENAPI: &str = "docs/guide/reference/openapi.json";

/// Is this repository path documentation (so it contributes no names)? Anything under `docs/`,
/// Markdown, a changelog, an image, a lockfile.
pub fn is_documentation(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    let base = lower.rsplit('/').next().unwrap_or(&lower);
    lower.starts_with("docs/")
        || base.ends_with(".md")
        || base.starts_with("changelog")
        || base.ends_with(".lock")
        || base == "package-lock.json"
        || [
            ".png", ".jpg", ".jpeg", ".gif", ".svg", ".webp", ".ico", ".pdf",
        ]
        .iter()
        .any(|e| base.ends_with(e))
}

/// Folder names, lowercase, that hold tests (DEF-072): any component of a path matching one.
pub const TEST_FOLDERS: &[&str] = &[
    "tests",
    "test",
    "__tests__",
    "spec",
    "specs",
    "testdata",
    "fixtures",
    "e2e",
];

/// Is this repository path a test file (DEF-072)? A folder component, compared case-insensitively,
/// of `tests`, `test`, `__tests__`, `spec`, `specs`, `testdata`, `fixtures` or `e2e`; or a file
/// name, case-insensitive, matching `*_test.*`, `*.test.*`, `*.spec.*`, `*_spec.*`, `test_*.py` or
/// `conftest.py`. Components split on `/` (git's separator, on every platform).
pub fn is_test_path(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    let parts: Vec<&str> = lower.split('/').collect();
    let (dirs, file) = parts.split_at(parts.len() - 1);
    if dirs.iter().any(|d| TEST_FOLDERS.contains(d)) {
        return true;
    }
    let file = file[0];
    let stem = file.rsplit_once('.').map_or(file, |(s, _)| s);
    stem.ends_with("_test")
        || stem.ends_with("_spec")
        || file.contains(".test.")
        || file.contains(".spec.")
        || (file.starts_with("test_") && file.ends_with(".py"))
        || file == "conftest.py"
}

fn is_word_byte(c: char) -> bool {
    c.is_ascii_alphanumeric()
}

fn kept(word: &str) -> bool {
    word.chars().count() >= 4 && !GENERIC.contains(&word.to_ascii_lowercase().as_str())
}

/// `DocsUpdated` -> `docs_updated`, `DocsUpdated` -> `docs-updated` with `sep` `-`.
fn split_camel(word: &str, sep: char) -> String {
    let mut out = String::new();
    for (i, c) in word.chars().enumerate() {
        if c.is_ascii_uppercase() {
            if i > 0 {
                out.push(sep);
            }
            out.push(c.to_ascii_lowercase());
        } else {
            out.push(c);
        }
    }
    out
}

/// `{x}` and `<x>` become `{}`; a query or fragment is dropped.
fn normalize_route(route: &str) -> String {
    let route = route.split(['?', '#']).next().unwrap_or(route);
    let mut out = String::new();
    let mut close: Option<char> = None;
    for c in route.chars() {
        match (close, c) {
            (Some(end), c) if c == end => {
                close = None;
                out.push_str("{}");
            }
            (Some(_), _) => {}
            (None, '{') => close = Some('}'),
            (None, '<') => close = Some('>'),
            (None, c) => out.push(c),
        }
    }
    out
}

/// Long flags in a line: `--` + a letter + letters, digits or `-`, not preceded by a letter, a
/// digit or `-`, at least 4 characters with the dashes.
fn long_flags(line: &str, out: &mut BTreeSet<Name>) {
    let chars: Vec<char> = line.chars().collect();
    let mut i = 0;
    while i + 2 < chars.len() {
        let starts = chars[i] == '-'
            && chars[i + 1] == '-'
            && (i == 0 || !(is_word_byte(chars[i - 1]) || chars[i - 1] == '-'))
            && chars[i + 2].is_ascii_alphabetic();
        if !starts {
            i += 1;
            continue;
        }
        let mut end = i + 2;
        while end < chars.len() && (is_word_byte(chars[end]) || chars[end] == '-') {
            end += 1;
        }
        let token: String = chars[i..end].iter().collect();
        let token = token.trim_end_matches('-');
        if token.len() >= 4 {
            out.insert(Name::new(NameKind::Flag, token));
        }
        i = end;
    }
}

fn env_names(line: &str, out: &mut BTreeSet<Name>) {
    const PREFIX: &str = "KANBANR_";
    let mut from = 0;
    while let Some(at) = line[from..].find(PREFIX) {
        let start = from + at;
        let before_ok = line[..start]
            .chars()
            .next_back()
            .is_none_or(|c| !(c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_'));
        let mut end = start + PREFIX.len();
        while line[end..]
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
        {
            end += 1;
        }
        if before_ok && end > start + PREFIX.len() {
            out.insert(Name::new(NameKind::Env, &line[start..end]));
        }
        from = end.max(start + 1);
    }
}

/// `"/projects/…"` strings.
fn route_strings(line: &str, out: &mut BTreeSet<Name>) {
    let mut from = 0;
    while let Some(at) = line[from..].find("\"/projects/") {
        let start = from + at + 1;
        let Some(len) = line[start..].find('"') else {
            break;
        };
        let route = normalize_route(&line[start..start + len]);
        if route.len() > "/projects/".len() {
            out.insert(Name::new(NameKind::Route, route));
        }
        from = start + len + 1;
    }
}

/// The word of an enum variant line: `indent` spaces exactly, an UpperCamelCase word, then one of
/// `ends`. Returns the word.
fn variant_word<'a>(line: &'a str, indents: &[usize], ends: &[&str]) -> Option<&'a str> {
    let indent = line.len() - line.trim_start_matches(' ').len();
    if !indents.contains(&indent) {
        return None;
    }
    let rest = &line[indent..];
    let word_len = rest
        .find(|c: char| !c.is_ascii_alphanumeric())
        .unwrap_or(rest.len());
    let (word, after) = rest.split_at(word_len);
    let mut chars = word.chars();
    if !chars.next().is_some_and(|c| c.is_ascii_uppercase()) {
        return None;
    }
    ends.iter()
        .any(|e| {
            after.trim_end() == *e
                || (e.len() > 1 && after.starts_with(e))
                || (*e == "(" && after.starts_with('('))
        })
        .then_some(word)
}

/// State carried between the lines of one file in a patch.
#[derive(Default)]
struct FileState {
    /// Inside a `#[arg(` attribute that has not closed yet.
    in_arg: bool,
    /// A bare `long` was seen: the next field line gives the flag.
    long_pending: bool,
}

fn attr_long(content: &str, state: &mut FileState, out: &mut BTreeSet<Name>) {
    let t = content.trim();
    if t.contains("#[arg(") {
        state.in_arg = true;
    }
    if state.in_arg {
        let mut rest = t;
        while let Some(at) = rest.find("long") {
            let before_ok = rest[..at]
                .chars()
                .next_back()
                .is_none_or(|c| !(c.is_ascii_alphanumeric() || c == '_'));
            let after = rest[at + 4..].trim_start();
            if before_ok {
                if let Some(value) = after.strip_prefix('=') {
                    if let Some(name) = value.trim_start().strip_prefix('"')
                        && let Some(name) = name.split('"').next()
                    {
                        out.insert(Name::new(NameKind::Flag, format!("--{name}")));
                    }
                } else if after.is_empty() || after.starts_with([',', ')']) {
                    state.long_pending = true;
                }
            }
            rest = &rest[at + 4..];
        }
        if t.contains(")]") {
            state.in_arg = false;
        }
        return;
    }
    if state.long_pending && !t.is_empty() && !t.starts_with("#[") && !t.starts_with("//") {
        let t = t.strip_prefix("pub ").unwrap_or(t);
        if let Some((field, _)) = t.split_once(':') {
            let field = field.trim();
            if !field.is_empty() && field.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
                out.insert(Name::new(
                    NameKind::Flag,
                    format!("--{}", field.replace('_', "-")),
                ));
            }
        }
        state.long_pending = false;
    }
}

/// `const NAME: &str = "value"`: the value.
fn const_value(content: &str) -> Option<&str> {
    let t = content.trim_start();
    let t = t
        .strip_prefix("pub(crate) ")
        .or_else(|| t.strip_prefix("pub "))
        .unwrap_or(t);
    let rest = t.strip_prefix("const ")?;
    let (_, value) = rest.split_once(": &str = \"")?;
    value.split('"').next()
}

fn base_of(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// The names one added or removed line holds, for the file it is in.
fn names_in_line(path: &str, content: &str, state: &mut FileState, out: &mut BTreeSet<Name>) {
    let base = base_of(path);
    let rust = path.ends_with(".rs");
    if path == OPENAPI {
        // Only a route key: `"/projects/{p}/x": {`.
        let t = content.trim();
        if let Some(rest) = t.strip_prefix("\"/")
            && let Some((key, after)) = rest.split_once('"')
            && after.trim_start().starts_with(':')
            && after.contains('{')
        {
            out.insert(Name::new(
                NameKind::Route,
                normalize_route(&format!("/{key}")),
            ));
        }
        return;
    }
    long_flags(content, out);
    env_names(content, out);
    if rust || path.ends_with(".ts") || path.ends_with(".tsx") {
        route_strings(content, out);
    }
    if rust {
        attr_long(content, state, out);
        if let Some(value) = const_value(content)
            && kept(value)
        {
            out.insert(Name::new(NameKind::Name, value));
        }
    }
    if path.ends_with("kanbanr-cli/src/main.rs") {
        if let Some(word) = variant_word(content, &[4], &[" {", "(", ","]) {
            out.insert(Name::new(NameKind::Command, split_camel(word, '-')));
        }
        if let Some((_, rest)) = content.split_once("#[command(name = \"")
            && let Some(name) = rest.split('"').next()
        {
            out.insert(Name::new(NameKind::Command, name));
        }
    }
    if matches!(base, "config.rs" | "models.rs") && content.starts_with("    pub ") {
        let rest = &content["    pub ".len()..];
        if !rest.starts_with(' ')
            && let Some((field, _)) = rest.split_once(':')
            && field
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
            && kept(field)
        {
            out.insert(Name::new(NameKind::ConfigKey, field));
        }
    }
    if base == "readiness.rs"
        && let Some(word) = variant_word(content, &[4, 8], &[","])
    {
        let name = split_camel(word, '_');
        if kept(&name) {
            out.insert(Name::new(NameKind::Name, name));
        }
    }
    if path.contains("/presets/") && path.ends_with(".yaml") {
        let t = content.trim();
        let item = if let Some(item) = t.strip_prefix("- ") {
            (!item.contains(':')).then_some(item)
        } else {
            t.strip_suffix(':')
                .or_else(|| t.split_once(": ").map(|(k, _)| k))
        };
        if let Some(item) = item {
            let item = item.trim().trim_matches(['"', '\'']);
            if kept(item) && !item.contains('#') {
                out.insert(Name::new(NameKind::Name, item));
            }
        }
    }
}

/// The names a patch put in the code, by pattern. The input is the text of `git log -p -U0` for
/// one commit (or any unified diff); lines of documentation and test files are ignored (DEF-072).
pub fn names_in_diff(patch: &str) -> BTreeSet<Name> {
    let mut out = BTreeSet::new();
    let mut file: Option<String> = None;
    let mut header = false;
    let mut state = FileState::default();
    for line in patch.lines() {
        if let Some(rest) = line.strip_prefix("diff --git ") {
            header = true;
            state = FileState::default();
            file = rest.rsplit_once(" b/").map(|(_, b)| b.to_string());
            if let Some(path) = file.as_deref()
                && !(is_documentation(path) || is_test_path(path))
            {
                out.insert(Name::new(NameKind::File, path));
            }
            continue;
        }
        if line.starts_with("@@") {
            header = false;
            state = FileState::default();
            continue;
        }
        if header {
            continue;
        }
        let Some(path) = file.as_deref() else {
            continue;
        };
        let Some(content) = line.strip_prefix(['+', '-']) else {
            continue;
        };
        if path != OPENAPI && (is_documentation(path) || is_test_path(path)) {
            continue;
        }
        names_in_line(path, content, &mut state, &mut out);
    }
    out
}

// ---- what an item changed -------------------------------------------------------------------

/// The names one commit of an item changed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Change {
    pub sha: String,
    /// The commit's committer time, RFC 3339.
    pub at: String,
    /// The item whose `Refs:` trailer names the commit.
    pub item: String,
    pub names: BTreeSet<Name>,
}

/// An item code is letters, `-`, digits: nothing else reaches a git argument.
fn valid_code(code: &str) -> bool {
    code.split_once('-').is_some_and(|(p, n)| {
        !p.is_empty()
            && p.chars().all(|c| c.is_ascii_alphabetic())
            && !n.is_empty()
            && n.chars().all(|c| c.is_ascii_digit())
    })
}

/// A `--since` value: a date or a date and time. One git argument, never interpolated into a shell.
pub fn valid_since(since: &str) -> bool {
    !since.is_empty()
        && since.len() <= 40
        && since
            .chars()
            .all(|c| c.is_ascii_digit() || matches!(c, '-' | ':' | '+' | '.' | 'T' | 'Z' | ' '))
        && since.chars().next().is_some_and(|c| c.is_ascii_digit())
}

/// The `--since` argument for git (DEF-037). git reads a bare date as that date at the current
/// time of day, so a bare `YYYY-MM-DD` is given the start of that day, UTC; a value with a time is
/// passed as given.
fn git_since(since: &str) -> String {
    let b = since.as_bytes();
    let bare = b.len() == 10
        && b.iter().enumerate().all(|(i, c)| {
            if i == 4 || i == 7 {
                *c == b'-'
            } else {
                c.is_ascii_digit()
            }
        });
    if bare {
        format!("--since={since}T00:00:00Z")
    } else {
        format!("--since={since}")
    }
}

fn parse_log(out: &str, item: Option<&str>) -> Vec<Change> {
    let mut changes = Vec::new();
    for part in out
        .split("\n@@@")
        .flat_map(|p| p.strip_prefix("@@@").or(Some(p)))
    {
        let (header, patch) = part.split_once('\n').unwrap_or((part, ""));
        let Some((sha, at)) = header.trim().split_once(' ') else {
            continue;
        };
        let names = names_in_diff(patch);
        if names.is_empty() {
            continue;
        }
        changes.push(Change {
            sha: sha.to_string(),
            at: at.trim().to_string(),
            item: item.unwrap_or("").to_string(),
            names,
        });
    }
    changes
}

#[cfg(test)]
thread_local! {
    static ITEMS_LOGS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// The code-repository logs `items_changes` ran on this thread, so a test is not counted against
/// by the others running beside it.
#[cfg(test)]
pub(crate) fn items_logs_here() -> u64 {
    ITEMS_LOGS.with(std::cell::Cell::get)
}

/// The names in the diff of every non-merge commit whose `Refs:` trailer names one of `codes`
/// (an item's current code and its earlier ones, FTR-056), newest first. A commit that changed no
/// recognised name is left out. Each change carries the first code, the item's current one.
pub fn item_changes(repo: &Path, codes: &[&str], since: Option<&str>) -> Result<Vec<Change>> {
    let Some(code) = codes.first().copied() else {
        return Err(CoreError::Refused("no item code to look for".into()));
    };
    for c in codes {
        if !valid_code(c) {
            return Err(CoreError::Refused(format!(
                "{c:?} is not an item code (letters, a dash, digits)"
            )));
        }
    }
    let grep = format!(
        "--grep=^Refs:.*kanbanr:({})([^0-9A-Za-z]|$)",
        codes.join("|")
    );
    let mut args = vec![
        "log",
        "--no-merges",
        "--all",
        "-E",
        &grep,
        "--format=@@@%H %cI",
        "-p",
        "-U0",
        "--no-color",
        "--no-ext-diff",
        "--no-textconv",
    ];
    let since_arg;
    if let Some(since) = since {
        if !valid_since(since) {
            return Err(CoreError::Refused(format!(
                "{since:?} is not a date (try 2026-11-01)"
            )));
        }
        since_arg = git_since(since);
        args.push(&since_arg);
    }
    let out = coderepo::git(repo, &args)?;
    Ok(parse_log(&out, Some(code)))
}

/// The changes of several items from one `git log`: the log of [`item_changes`] over every code of
/// every item asked, each commit attributed to the items its `Refs:` trailers name (an earlier code
/// counts for its item, FTR-056). Each item's list equals `item_changes(repo, <its codes>, None)`;
/// an item with no change has no entry. `codes` are item codes (current, or an earlier one).
pub(crate) fn items_changes(
    repo: &Path,
    board: &crate::Project,
    codes: &[&str],
) -> Result<BTreeMap<String, Vec<Change>>> {
    let mut wanted: BTreeSet<String> = BTreeSet::new();
    let mut every: BTreeSet<String> = BTreeSet::new();
    for code in codes {
        let item = crate::aliases::find(board, code);
        wanted.insert(item.map_or(*code, |f| f.code.as_str()).to_string());
        match item {
            Some(f) => every.extend(f.codes().map(str::to_string)),
            None => {
                every.insert((*code).to_string());
            }
        }
    }
    for c in &every {
        if !valid_code(c) {
            return Err(CoreError::Refused(format!(
                "{c:?} is not an item code (letters, a dash, digits)"
            )));
        }
    }
    if every.is_empty() {
        return Ok(BTreeMap::new());
    }
    let grep = format!(
        "--grep=^Refs:.*kanbanr:({})([^0-9A-Za-z]|$)",
        every.iter().cloned().collect::<Vec<_>>().join("|")
    );
    #[cfg(test)]
    ITEMS_LOGS.with(|c| c.set(c.get() + 1));
    let out = coderepo::git(
        repo,
        &[
            "log",
            "--no-merges",
            "--all",
            "-E",
            &grep,
            "--format=@@@%H %cI%n%B%n@@@PATCH",
            "-p",
            "-U0",
            "--no-color",
            "--no-ext-diff",
            "--no-textconv",
        ],
    )?;
    Ok(attribute_log(&out, board, Some(&wanted)))
}

// ---- scanning a text ------------------------------------------------------------------------

/// A name a text holds, with the lines it is on (1-based).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Hit {
    pub name: Name,
    pub lines: Vec<usize>,
}

/// Is `needle` in `hay` with a character neither `before` nor `after` rejects on either side?
fn bounded(
    hay: &str,
    needle: &str,
    bad_before: impl Fn(char) -> bool,
    bad_after: impl Fn(char) -> bool,
) -> bool {
    if needle.is_empty() {
        return false;
    }
    hay.match_indices(needle).any(|(at, _)| {
        let before = hay[..at].chars().next_back();
        let after = hay[at + needle.len()..].chars().next();
        !before.is_some_and(&bad_before) && !after.is_some_and(&bad_after)
    })
}

/// The inline code spans of a line: text between a pair of single backticks.
fn code_spans(line: &str) -> Vec<&str> {
    let parts: Vec<&str> = line.split('`').collect();
    parts
        .iter()
        .enumerate()
        .filter(|(i, _)| i % 2 == 1 && *i + 1 < parts.len())
        .map(|(_, p)| *p)
        .collect()
}

pub(crate) fn name_on_line(name: &Name, line: &str, spans: &[&str], route_line: &str) -> bool {
    match name.kind {
        NameKind::Flag => bounded(
            line,
            &name.text,
            |c| c.is_ascii_alphanumeric() || c == '-',
            |c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-',
        ),
        NameKind::Env => bounded(
            line,
            &name.text,
            |c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_',
            |c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_',
        ),
        NameKind::Route => bounded(
            route_line,
            &name.text,
            |_| false,
            |c| c.is_ascii_alphanumeric() || matches!(c, '_' | '/' | '{' | '-'),
        ),
        NameKind::Command => {
            line.contains("kanbanr ")
                && bounded(
                    line,
                    &name.text,
                    |c| c.is_ascii_alphanumeric() || c == '-',
                    |c| c.is_ascii_alphanumeric() || c == '-',
                )
        }
        NameKind::ConfigKey | NameKind::Name => spans.iter().any(|span| {
            bounded(
                span,
                &name.text,
                |c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'),
                |c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'),
            )
        }),
        NameKind::File => {
            let path_char =
                |c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '/' | '-');
            if bounded(line, &name.text, path_char, path_char) {
                return true;
            }
            let base = base_of(&name.text);
            base != name.text
                && base.len() >= 8
                && !COMMON_FILES.contains(&base)
                && bounded(line, base, path_char, path_char)
        }
    }
}

/// Which of `names` a text holds, by the rule of each kind (a config key, check, stage or status
/// name only inside a code span or fenced block; a subcommand only on a line that says `kanbanr`;
/// a flag, variable, route or file as a whole token anywhere). Pure; sorted by name.
pub fn scan(text: &str, names: &BTreeSet<Name>) -> Vec<Hit> {
    let mut found: BTreeMap<&Name, Vec<usize>> = BTreeMap::new();
    let mut in_fence = false;
    for (n, line) in text.lines().enumerate() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            in_fence = !in_fence;
            continue;
        }
        let spans = if in_fence {
            vec![line]
        } else {
            code_spans(line)
        };
        let route_line = normalize_route_line(line);
        for name in names {
            if name_on_line(name, line, &spans, &route_line) {
                found.entry(name).or_default().push(n + 1);
            }
        }
    }
    found
        .into_iter()
        .map(|(name, lines)| Hit {
            name: name.clone(),
            lines,
        })
        .collect()
}

/// A line with each `{…}` and `<…>` replaced by `{}`, to meet a normalised route.
fn normalize_route_line(line: &str) -> String {
    if !line.contains('/') {
        return String::new();
    }
    let mut out = String::new();
    let mut close: Option<char> = None;
    for c in line.chars() {
        match (close, c) {
            (Some(end), c) if c == end => {
                close = None;
                out.push_str("{}");
            }
            (Some(_), _) => {}
            (None, '{') => close = Some('}'),
            (None, '<') => close = Some('>'),
            (None, c) => out.push(c),
        }
    }
    // An unclosed bracket swallowed the rest of the line: fall back to the line as written.
    if close.is_some() {
        line.to_string()
    } else {
        out
    }
}

// ---- what is linked -------------------------------------------------------------------------

/// What kind of text a flag points at.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum TargetKind {
    Doc,
    Adr,
    Item,
}

/// A text linked to an item.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Target {
    pub kind: TargetKind,
    /// The doc path, the ADR id or the item code.
    pub id: String,
    pub title: String,
    /// The doc path under the board's `docs/`, for a doc or an ADR; empty for an item.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub path: String,
}

impl Target {
    /// How a sign-off names this text: `doc:<path>`, `adr:<id>` or `item:<CODE>`.
    pub fn key(&self) -> String {
        let kind = match self.kind {
            TargetKind::Doc => "doc",
            TargetKind::Adr => "adr",
            TargetKind::Item => "item",
        };
        format!("{kind}:{}", self.id)
    }
}

/// A linked text and why it is linked.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Linked {
    pub target: Target,
    /// Sorted, without repeats.
    pub via: Vec<String>,
}

fn doc_title(path: &str, text: &str) -> String {
    crate::docs::split_front_matter(text)
        .1
        .lines()
        .find_map(|l| l.strip_prefix("# "))
        .map(|t| t.trim().to_string())
        .unwrap_or_else(|| crate::docs::title_from_stem(base_of(path).trim_end_matches(".md")))
}

/// The docs and items linked to `code`, from the board alone: its `affects_docs`; the docs whose
/// front matter lists it (or one of its requirements) under `items` or `refs`; the ADRs that
/// affect it; the docs and items whose text links it; and the items its own spec links. The item
/// itself is never in the list.
pub fn linked(store: &Store, project: &str, code: &str) -> Result<Vec<Linked>> {
    let p = store.load(project)?;
    p.feature(code)?;
    let index = BoardIndex::of(store, &p)?;
    let adrs = crate::adr::list(store, project)?;
    let docs = read_docs(store, project)?;
    linked_in(&p, &index, &adrs, &docs, code)
}

/// Every doc of the project with its text; one that cannot be read is left out.
fn read_docs(store: &Store, project: &str) -> Result<Vec<(String, String)>> {
    let mut docs: Vec<(String, String)> = Vec::new();
    for path in store.list_docs(project)? {
        if let Ok(text) = store.read_doc(project, &path) {
            docs.push((path, text));
        }
    }
    Ok(docs)
}

/// [`linked`] over the project, its index, its ADRs and its docs, read once by the caller.
pub(crate) fn linked_in(
    p: &crate::store::Project,
    index: &BoardIndex,
    adrs: &[crate::adr::Adr],
    docs: &[(String, String)],
    code: &str,
) -> Result<Vec<Linked>> {
    let feature = p.feature(code)?;
    let mut out: BTreeMap<(TargetKind, String), (Target, BTreeSet<String>)> = BTreeMap::new();
    let mut add = |target: Target, via: &str| {
        out.entry((target.kind, target.id.clone()))
            .or_insert_with(|| (target, BTreeSet::new()))
            .1
            .insert(via.to_string());
    };

    let adr_at = |path: &str| adrs.iter().find(|a| a.path == path);
    let doc_target = |path: &str, text: &str| -> Target {
        match adr_at(path) {
            Some(adr) => Target {
                kind: TargetKind::Adr,
                id: adr.id.clone(),
                title: if adr.title.is_empty() {
                    adr.id.clone()
                } else {
                    adr.title.clone()
                },
                path: path.to_string(),
            },
            None => Target {
                kind: TargetKind::Doc,
                id: path.to_string(),
                title: doc_title(path, text),
                path: path.to_string(),
            },
        }
    };

    let mentions = |entry: &str| entry == code || entry.split('/').next() == Some(code);
    let is_this = |r: &Ref| matches!(r, Ref::Item { code: c, .. } if c == code);

    // 1. affects_docs.
    if let Some(def) = &feature.definition {
        for declared in &def.affects_docs {
            let key = refs::doc_key(declared);
            if let Some((path, text)) = docs.iter().find(|(p, _)| *p == key) {
                add(doc_target(path, text), "affects_docs");
            }
        }
    }
    for (path, text) in docs {
        // 2. Front matter.
        let listed = ["items", "refs"]
            .iter()
            .any(|k| crate::docs::front_list(text, k).iter().any(|e| mentions(e)));
        if listed {
            add(doc_target(path, text), "front matter items");
        }
        // 4. A link in the doc.
        if refs::find(crate::docs::split_front_matter(text).1, index)
            .iter()
            .any(|f| is_this(&f.reference))
        {
            add(doc_target(path, text), "link in the doc");
        }
    }
    // 3. ADRs.
    for adr in adrs.iter().filter(|a| a.concerns(code)) {
        if let Some((path, text)) = docs.iter().find(|(p, _)| *p == adr.path) {
            add(doc_target(path, text), "ADR affects");
        }
    }
    // 5. Items.
    let item_target = |f: &crate::FeatureItem| Target {
        kind: TargetKind::Item,
        id: f.code.clone(),
        title: f.title.clone(),
        path: String::new(),
    };
    for other in &p.features {
        if other.code == code || p.config.is_no_op(&other.status) {
            continue;
        }
        if refs::find(&other.specification, index)
            .iter()
            .any(|f| is_this(&f.reference))
        {
            add(item_target(other), "link in the spec of that item");
        }
    }
    for found in refs::find(&feature.specification, index) {
        if let Ref::Item { code: c, .. } = &found.reference {
            if c == code {
                continue;
            }
            if let Some(other) = p.features.iter().find(|f| f.code == *c)
                && !p.config.is_no_op(&other.status)
            {
                add(item_target(other), "linked from the spec");
            }
        }
    }

    Ok(out
        .into_values()
        .map(|(target, via)| Linked {
            target,
            via: via.into_iter().collect(),
        })
        .collect())
}

// ---- flags ----------------------------------------------------------------------------------

/// A commit that changed a flagged name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct CommitRef {
    pub sha: String,
    pub at: String,
    pub item: String,
    /// The names this commit changed that the text holds.
    pub names: Vec<Name>,
}

/// One edit to a flagged text after the change that opened the flag (DEF-050). `sha` is empty for
/// an edit not yet committed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Edit {
    pub sha: String,
    /// RFC 3339.
    pub at: String,
    pub subject: String,
}

/// One version of a text in the board's history, oldest first in a list (DEF-050).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Version {
    pub sha: String,
    pub at: String,
    pub subject: String,
    pub text: String,
}

/// A linked text that names something changed in the code. A flag says which text names which
/// changed name, never that the text is wrong. It stays open after the text is edited, until a
/// check settles it (DEF-050).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Flag {
    pub target: Target,
    pub via: Vec<String>,
    pub hits: Vec<Hit>,
    pub commits: Vec<CommitRef>,
    /// When the text last changed, RFC 3339.
    pub target_changed_at: String,
    /// The stable hash of the text the flag scanned (DEF-102): a check of the text covers it while
    /// this is unchanged.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub target_hash: String,
    /// Edits to the text since the first change that opened the flag, oldest first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub edits: Vec<Edit>,
    /// Unified diff from the text as it stood when the flag opened to the text now.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub diff: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub diff_truncated: bool,
}

fn instant(t: &str) -> Option<OffsetDateTime> {
    OffsetDateTime::parse(t.trim(), &Rfc3339).ok()
}

/// How many commits of a text's history are read.
const MAX_VERSIONS: usize = 30;
const DIFF_MAX_LINES: usize = 200;
const DIFF_MAX_BYTES: usize = 20 * 1024;

/// The versions of the text in `file` (an absolute path in the board's repository), oldest first:
/// at most the 30 newest commits, a version equal to the one before it dropped (a move between
/// status folders is not an edit), and a last `uncommitted` version when the working text differs
/// from the newest. Any git failure gives an empty list. Never writes.
pub fn target_versions(board: &Path, file: &Path, current: &str) -> Vec<Version> {
    let file_arg = file.to_string_lossy().to_string();
    let Ok(log) = coderepo::git(
        board,
        &[
            "log",
            "--follow",
            "--format=%H%x1f%cI%x1f%s",
            "--name-only",
            "--",
            &file_arg,
        ],
    ) else {
        return Vec::new();
    };
    let mut commits: Vec<(String, String, String, String)> = Vec::new();
    for line in log.lines() {
        let fields: Vec<&str> = line.split('\u{1f}').collect();
        if fields.len() == 3 {
            commits.push((
                fields[0].to_string(),
                fields[1].to_string(),
                fields[2].to_string(),
                String::new(),
            ));
        } else if !line.trim().is_empty()
            && let Some(last) = commits.last_mut()
            && last.3.is_empty()
        {
            last.3 = line.to_string();
        }
    }
    commits.truncate(MAX_VERSIONS);
    commits.reverse();
    let mut versions: Vec<Version> = Vec::new();
    for (sha, at, subject, path) in commits {
        if path.is_empty() {
            continue;
        }
        let spec = format!("{sha}:{path}");
        let Ok(text) = coderepo::git(board, &["show", &spec]) else {
            continue;
        };
        if versions
            .last()
            .is_some_and(|v| v.text.trim() == text.trim())
        {
            continue;
        }
        versions.push(Version {
            sha,
            at,
            subject,
            text,
        });
    }
    with_uncommitted(versions, current)
}

/// `versions` with a last `uncommitted` one when the working text differs from the newest.
fn with_uncommitted(mut versions: Vec<Version>, current: &str) -> Vec<Version> {
    if versions.is_empty() {
        return versions;
    }
    if versions
        .last()
        .is_some_and(|v| v.text.trim() != current.trim())
        && let Ok(now) = OffsetDateTime::now_utc().format(&Rfc3339)
    {
        versions.push(Version {
            sha: String::new(),
            at: now,
            subject: "uncommitted".into(),
            text: current.to_string(),
        });
    }
    versions
}

/// A unified diff of two texts by `git diff --no-index`, cut at 200 lines or 20 KB. A failure
/// gives an empty diff.
fn unified_diff(before: &str, after: &str) -> (String, bool) {
    static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!(
        "kanbanr-diff-{}-{}",
        std::process::id(),
        N.fetch_add(1, std::sync::atomic::Ordering::SeqCst)
    ));
    let run = || -> Option<String> {
        std::fs::create_dir_all(&dir).ok()?;
        std::fs::write(dir.join("before"), format!("{}\n", before.trim_end())).ok()?;
        std::fs::write(dir.join("after"), format!("{}\n", after.trim_end())).ok()?;
        let out = std::process::Command::new("git")
            .args([
                "diff",
                "--no-index",
                "--no-color",
                "--no-ext-diff",
                "--no-textconv",
                "--no-prefix",
                "--",
                "before",
                "after",
            ])
            .current_dir(&dir)
            .output()
            .ok()?;
        // Exit 1 means the texts differ; anything above is a failure.
        (out.status.code().is_some_and(|c| c <= 1))
            .then(|| String::from_utf8_lossy(&out.stdout).to_string())
    };
    let text = run();
    let _ = std::fs::remove_dir_all(&dir);
    let Some(text) = text else {
        return (String::new(), false);
    };
    let mut out = String::new();
    for (n, line) in text.lines().enumerate() {
        if n >= DIFF_MAX_LINES || out.len() + line.len() + 1 > DIFF_MAX_BYTES {
            return (out, true);
        }
        out.push_str(line);
        out.push('\n');
    }
    (out, false)
}

/// Flag `linked` if some change put in the code a name that the text, as it stood when the change
/// was made, held. An edit after the change never closes the flag; only a check does. `versions`
/// is the text's history, oldest first; with none (history unreadable) the old rule applies: a
/// name changed after `changed_at` that the text holds now. `text_hash` is the stable hash of
/// `current`, kept on the flag (DEF-102). Pure but for the diff.
pub fn flag_for(
    linked: &Linked,
    current: &str,
    versions: &[Version],
    changed_at: &str,
    text_hash: &str,
    changes: &[Change],
) -> Option<Flag> {
    if versions.is_empty() {
        return flag_after(linked, current, changed_at, text_hash, changes);
    }
    // Each change opens the flag by the names the text held when it was made.
    let mut opening: Vec<(&Change, &Version, Vec<Hit>)> = Vec::new();
    for c in changes {
        let Some(at) = instant(&c.at) else {
            continue;
        };
        let Some(v) = versions
            .iter()
            .rev()
            .find(|v| instant(&v.at).is_some_and(|t| t <= at))
        else {
            continue;
        };
        let held = scan(&v.text, &c.names);
        if !held.is_empty() {
            opening.push((c, v, held));
        }
    }
    if opening.is_empty() {
        return None;
    }
    let mut held: BTreeSet<Name> = BTreeSet::new();
    for (_, _, hits) in &opening {
        held.extend(hits.iter().map(|h| h.name.clone()));
    }
    let now = scan(current, &held);
    let hits: Vec<Hit> = held
        .iter()
        .map(|n| {
            now.iter().find(|h| h.name == *n).cloned().unwrap_or(Hit {
                name: n.clone(),
                lines: Vec::new(),
            })
        })
        .collect();
    let mut commits: Vec<CommitRef> = opening
        .iter()
        .map(|(c, _, hits)| CommitRef {
            sha: c.sha.clone(),
            at: c.at.clone(),
            item: c.item.clone(),
            names: hits.iter().map(|h| h.name.clone()).collect(),
        })
        .collect();
    commits.sort_by(|a, b| (&a.at, &a.sha).cmp(&(&b.at, &b.sha)));
    commits.dedup();
    let first = opening
        .iter()
        .filter_map(|(c, v, _)| instant(&c.at).map(|t| (t, *v)))
        .min_by_key(|(t, _)| *t)?;
    let edits: Vec<Edit> = versions
        .iter()
        .filter(|v| instant(&v.at).is_some_and(|t| t > first.0))
        .map(|v| Edit {
            sha: v.sha.clone(),
            at: v.at.clone(),
            subject: v.subject.clone(),
        })
        .collect();
    let (diff, diff_truncated) = if edits.is_empty() {
        (String::new(), false)
    } else {
        unified_diff(&first.1.text, current)
    };
    Some(Flag {
        target: linked.target.clone(),
        via: linked.via.clone(),
        hits,
        commits,
        target_changed_at: changed_at.to_string(),
        target_hash: text_hash.to_string(),
        edits,
        diff,
        diff_truncated,
    })
}

/// The rule before DEF-050, kept for a text whose history cannot be read: flag when a change
/// after the text last changed names something the text holds now.
fn flag_after(
    linked: &Linked,
    text: &str,
    changed_at: &str,
    text_hash: &str,
    changes: &[Change],
) -> Option<Flag> {
    let since = instant(changed_at)?;
    let later: Vec<&Change> = changes
        .iter()
        .filter(|c| instant(&c.at).is_some_and(|at| at > since))
        .collect();
    if later.is_empty() {
        return None;
    }
    // One scan over every name changed after the text; then attribute each hit to its commits.
    let names: BTreeSet<Name> = later.iter().flat_map(|c| c.names.iter().cloned()).collect();
    let hits = scan(text, &names);
    if hits.is_empty() {
        return None;
    }
    let mut commits: Vec<CommitRef> = later
        .iter()
        .filter(|c| hits.iter().any(|h| c.names.contains(&h.name)))
        .map(|c| CommitRef {
            sha: c.sha.clone(),
            at: c.at.clone(),
            item: c.item.clone(),
            names: hits
                .iter()
                .filter(|h| c.names.contains(&h.name))
                .map(|h| h.name.clone())
                .collect(),
        })
        .collect();
    commits.sort_by(|a, b| (&a.at, &a.sha).cmp(&(&b.at, &b.sha)));
    commits.dedup();
    Some(Flag {
        target: linked.target.clone(),
        via: linked.via.clone(),
        hits,
        commits,
        target_changed_at: changed_at.to_string(),
        target_hash: text_hash.to_string(),
        edits: Vec::new(),
        diff: String::new(),
        diff_truncated: false,
    })
}

impl Flag {
    /// What to call the flagged text on a terminal.
    pub fn heading(&self) -> String {
        match self.target.kind {
            TargetKind::Doc => self.target.path.clone(),
            TargetKind::Adr => format!("{} ({})", self.target.id, self.target.path),
            TargetKind::Item => format!("{}: {}", self.target.id, self.target.title),
        }
    }

    /// One line per name the text held, for a terminal: the name, the commit that changed it and
    /// when the text last changed; then, when the text was edited since, one line that says the
    /// flag stays open until checked. It says what to read, never that the text is wrong.
    pub fn lines(&self) -> Vec<String> {
        let day = |t: &str| t.get(..10).unwrap_or(t).to_string();
        let what = match self.target.kind {
            TargetKind::Doc | TargetKind::Adr => "doc",
            TargetKind::Item => "item",
        };
        let mut out: Vec<String> = self
            .hits
            .iter()
            .map(|h| {
                let name = match h.name.kind {
                    NameKind::ConfigKey | NameKind::Name => format!("`{}`", h.name.text),
                    _ => h.name.text.clone(),
                };
                let by = self
                    .commits
                    .iter()
                    .find(|c| c.names.contains(&h.name))
                    .map(|c| {
                        format!(
                            "changed by {} ({}, {})",
                            c.item,
                            c.sha.get(..7).unwrap_or(&c.sha),
                            day(&c.at)
                        )
                    })
                    .unwrap_or_default();
                let gone = if h.lines.is_empty() {
                    " (no longer in the text)"
                } else {
                    ""
                };
                format!(
                    "names {name}{gone}  {by}; this {what} last changed {}",
                    day(&self.target_changed_at)
                )
            })
            .collect();
        if !self.edits.is_empty() {
            let shas: Vec<String> = self
                .edits
                .iter()
                .map(|e| {
                    if e.sha.is_empty() {
                        "uncommitted".to_string()
                    } else {
                        e.sha.get(..7).unwrap_or(&e.sha).to_string()
                    }
                })
                .collect();
            out.push(format!(
                "edited {} time{} since ({}), the flag stays open until checked",
                self.edits.len(),
                if self.edits.len() == 1 { "" } else { "s" },
                shas.join(", ")
            ));
        }
        out
    }
}

/// When the files last changed in the board's repository: the committer time of the last commit
/// that touched any of them, or now when one is modified and not yet committed (a change written
/// but not committed counts, as for `docs_updated`). `None` for files with no history, which are
/// never flagged.
pub fn changed_at(board: &Path, files: &[&Path]) -> Option<String> {
    let paths: Vec<String> = files
        .iter()
        .map(|p| p.to_string_lossy().to_string())
        .collect();
    let tail = |head: &[&str]| -> Vec<String> {
        let mut v: Vec<String> = head.iter().map(|s| s.to_string()).collect();
        v.push("--".into());
        v.extend(paths.iter().cloned());
        v
    };
    let run = |args: Vec<String>| {
        let refs: Vec<&str> = args.iter().map(String::as_str).collect();
        coderepo::git(board, &refs).ok()
    };
    if run(tail(&["status", "--porcelain"])).is_some_and(|s| !s.is_empty()) {
        return OffsetDateTime::now_utc().format(&Rfc3339).ok();
    }
    run(tail(&["log", "-1", "--format=%cI"])).filter(|s| !s.is_empty())
}

/// The flags for one item: every linked text that names something the item changed after the text
/// last changed. Needs the code repository (`repo`). Sorted by target kind and id.
pub fn flags_for_item(store: &Store, project: &str, code: &str, repo: &Path) -> Result<Vec<Flag>> {
    let ctx = drift_ctx(store, project, &[code], repo)?;
    flags_for_item_in(&ctx, code)
}

/// What the drift of several items is judged with, read once (DEF-106): the board, its index, ADRs
/// and docs, the board repository's history and uncommitted paths, the prepared records, and every
/// item's changes from one log of the code repository.
pub struct DriftCtx {
    board: crate::store::Project,
    index: BoardIndex,
    adrs: Vec<crate::adr::Adr>,
    docs: Vec<(String, String)>,
    history: Option<Arc<git::PathHistory>>,
    dirty: std::collections::HashSet<String>,
    changes: BTreeMap<String, Vec<Change>>,
    records: prepared::Records,
    data_dir: PathBuf,
    /// Each item's yaml and spec file, by code.
    item_files: BTreeMap<String, Vec<PathBuf>>,
}

impl DriftCtx {
    /// The prepared records, for [`crate::review::split_settled_in`].
    pub(crate) fn records(&self) -> &prepared::Records {
        &self.records
    }

    /// The board the context was read from.
    pub(crate) fn board(&self) -> &crate::store::Project {
        &self.board
    }
}

/// Read what the drift of `codes` needs, once: one `store.load`, one index, one ADR list, one read
/// of every doc, one walk of the board's history, one `git status`, one read of the prepared
/// records and one log of the code repository `repo`.
pub fn drift_ctx(store: &Store, project: &str, codes: &[&str], repo: &Path) -> Result<DriftCtx> {
    let board = store.load(project)?;
    drift_ctx_in(store, project, codes, repo, board)
}

/// [`drift_ctx`] over a project the caller already loaded in full (DEF-106), so the board is read
/// once for the whole queue.
pub fn drift_ctx_in(
    store: &Store,
    project: &str,
    codes: &[&str],
    repo: &Path,
    board: crate::store::Project,
) -> Result<DriftCtx> {
    let index = BoardIndex::of(store, &board)?;
    let adrs = crate::adr::list(store, project)?;
    let docs = read_docs(store, project)?;
    let data_dir = store.data_dir().to_path_buf();
    #[cfg(test)]
    let history = if git::shared_off() {
        None
    } else {
        git::path_history(&data_dir).ok()
    };
    #[cfg(not(test))]
    let history = git::path_history(&data_dir).ok();
    let dirty = git::dirty_paths(&data_dir);
    let records = prepared::read_all(store, project).unwrap_or_default();
    let changes = items_changes(repo, &board, codes)?;
    let item_files = board
        .features
        .iter()
        .map(|f| {
            let yaml = store.feature_path(project, &f.status, &f.code);
            let spec = yaml
                .parent()
                .map(|d| d.join("features-spec").join(format!("{}.md", f.code)));
            let mut files = vec![yaml];
            files.extend(spec);
            (f.code.clone(), files)
        })
        .collect();
    Ok(DriftCtx {
        board,
        index,
        adrs,
        docs,
        history,
        dirty,
        changes,
        records,
        data_dir,
        item_files,
    })
}

/// [`changed_at`] over the shared history: now when any file is uncommitted, else the time of the
/// newest commit touching one. Without a history it asks git, as `changed_at` does.
fn changed_at_in(ctx: &DriftCtx, files: &[&Path]) -> Option<String> {
    let rels: Option<Vec<String>> = files
        .iter()
        .map(|f| git::rel_path(&ctx.data_dir, f))
        .collect();
    let (Some(history), Some(rels)) = (&ctx.history, rels) else {
        return changed_at(&ctx.data_dir, files);
    };
    if rels.iter().any(|r| ctx.dirty.contains(r)) {
        return OffsetDateTime::now_utc().format(&Rfc3339).ok();
    }
    let rels: Vec<&str> = rels.iter().map(String::as_str).collect();
    history
        .last_change(&rels)
        .map(|c| c.at.clone())
        .filter(|at| !at.is_empty())
}

/// [`target_versions`] over the shared history: the same rule, read from the walk and the object
/// store instead of a `git log --follow` and a `git show` per version.
fn target_versions_in(ctx: &DriftCtx, file: &Path, current: &str) -> Vec<Version> {
    let (Some(history), Some(rel)) = (&ctx.history, git::rel_path(&ctx.data_dir, file)) else {
        return target_versions(&ctx.data_dir, file, current);
    };
    let mut commits = history.versions(&rel);
    commits.truncate(MAX_VERSIONS);
    commits.reverse();
    let mut versions: Vec<Version> = Vec::new();
    for v in commits {
        if v.blob.is_empty() {
            continue;
        }
        let Some(text) = history.blob_text(&ctx.data_dir, &v.blob) else {
            continue;
        };
        if versions
            .last()
            .is_some_and(|last| last.text.trim() == text.trim())
        {
            continue;
        }
        versions.push(Version {
            sha: v.sha,
            at: v.at,
            subject: v.subject,
            text,
        });
    }
    with_uncommitted(versions, current)
}

/// [`flags_for_item`] over a shared context: the same flags, for an item `ctx` was made for.
pub fn flags_for_item_in(ctx: &DriftCtx, code: &str) -> Result<Vec<Flag>> {
    let current = ctx.board.feature(code).map_or(code, |f| f.code.as_str());
    let Some(changes) = ctx.changes.get(current).filter(|c| !c.is_empty()) else {
        return Ok(Vec::new());
    };
    let mut flags = Vec::new();
    for l in linked_in(&ctx.board, &ctx.index, &ctx.adrs, &ctx.docs, current)? {
        let (text, files) = match l.target.kind {
            TargetKind::Item => {
                let Ok(f) = ctx.board.feature(&l.target.id) else {
                    continue;
                };
                (
                    f.specification.clone(),
                    ctx.item_files.get(&f.code).cloned().unwrap_or_default(),
                )
            }
            _ => {
                let Some((_, text)) = ctx.docs.iter().find(|(p, _)| *p == l.target.path) else {
                    continue;
                };
                let file = ctx
                    .data_dir
                    .join("projects")
                    .join(&ctx.board.id)
                    .join("docs")
                    .join(&l.target.path);
                (text.clone(), vec![file])
            }
        };
        // When the text last changed, by DEF-102's rule: an item's spec file when it has one,
        // so a task, test, history or status write to its YAML does not count.
        let refs: Vec<&Path> = match l.target.kind {
            TargetKind::Item => match files.get(1).filter(|spec| spec.is_file()) {
                Some(spec) => vec![spec.as_path()],
                None => files.first().map(|y| y.as_path()).into_iter().collect(),
            },
            _ => files.iter().map(|f| f.as_path()).collect(),
        };
        let Some(at) = changed_at_in(ctx, &refs) else {
            continue;
        };
        let text_hash = crate::hash::stable_hash(&text);
        let versions = match l.target.kind {
            TargetKind::Item => files
                .get(1)
                .map(|spec| target_versions_in(ctx, spec, &text))
                .unwrap_or_default(),
            _ => files
                .first()
                .map(|file| target_versions_in(ctx, file, &text))
                .unwrap_or_default(),
        };
        if let Some(flag) = flag_for(&l, &text, &versions, &at, &text_hash, changes) {
            flags.push(flag);
        }
    }
    flags.sort_by(|a, b| (a.target.kind, &a.target.id).cmp(&(b.target.kind, &b.target.id)));
    Ok(flags)
}

/// Today's body of [`flags_for_item`], kept as the reference the shared context is checked against.
#[cfg(test)]
pub(crate) fn flags_for_item_unshared(
    store: &Store,
    project: &str,
    code: &str,
    repo: &Path,
) -> Result<Vec<Flag>> {
    // FTR-056: a trailer under an earlier code of the item counts for it.
    let board = store.load_meta(project)?;
    let item = board.feature(code).ok();
    let current = item.map_or(code, |f| f.code.as_str());
    let codes: Vec<&str> = item.map_or_else(|| vec![code], |f| f.codes().collect());
    let changes = item_changes(repo, &codes, None)?;
    flags_for_changes(store, project, current, &changes)
}

/// [`flags_for_item`] over changes already read (the board-wide report reads the log once).
pub fn flags_for_changes(
    store: &Store,
    project: &str,
    code: &str,
    changes: &[Change],
) -> Result<Vec<Flag>> {
    if changes.is_empty() {
        return Ok(Vec::new());
    }
    let p = store.load(project)?;
    let board = store.data_dir();
    let mut flags = Vec::new();
    for l in linked(store, project, code)? {
        let (text, files) = match l.target.kind {
            TargetKind::Item => {
                let Ok(f) = p.feature(&l.target.id) else {
                    continue;
                };
                let yaml = store.feature_path(project, &f.status, &f.code);
                let spec = yaml
                    .parent()
                    .map(|d| d.join("features-spec").join(format!("{}.md", f.code)));
                let mut files = vec![yaml];
                files.extend(spec);
                (f.specification.clone(), files)
            }
            _ => {
                let Ok(text) = store.read_doc(project, &l.target.path) else {
                    continue;
                };
                let file = store.project_dir(project).join("docs").join(&l.target.path);
                (text, vec![file])
            }
        };
        // When the text last changed (DEF-102): an item's spec file when it has one, so a task,
        // test, history or status write to its YAML does not count; the YAML for an item whose
        // spec was never split out.
        let text_files: Vec<&Path> = match l.target.kind {
            TargetKind::Item => match files.get(1).filter(|spec| spec.is_file()) {
                Some(spec) => vec![spec.as_path()],
                None => files.first().map(|y| y.as_path()).into_iter().collect(),
            },
            _ => files.iter().map(|f| f.as_path()).collect(),
        };
        let Some(at) = changed_at(board, &text_files) else {
            continue;
        };
        let text_hash = crate::hash::stable_hash(&text);
        // The history of the text itself: an item's spec file, or the doc file.
        let versions = match l.target.kind {
            TargetKind::Item => files
                .get(1)
                .map(|spec| target_versions(board, spec, &text))
                .unwrap_or_default(),
            _ => files
                .first()
                .map(|file| target_versions(board, file, &text))
                .unwrap_or_default(),
        };
        if let Some(flag) = flag_for(&l, &text, &versions, &at, &text_hash, changes) {
            flags.push(flag);
        }
    }
    flags.sort_by(|a, b| (a.target.kind, &a.target.id).cmp(&(b.target.kind, &b.target.id)));
    Ok(flags)
}

// ---- the board-wide report ------------------------------------------------------------------

/// What the code repository must be for a drift read, in the words the person sees.
pub const NEEDS_REPO: &str =
    "the drift check needs the code repository: run it from the project folder";

/// Every flag for the board (or one item), with when it was generated, so two runs can be compared
/// later (FTR-013 R-8).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Report {
    /// RFC 3339.
    pub generated_at: String,
    /// The date the log was read from; empty when all of an item's history was read.
    pub since: String,
    /// Grouped by linked text: one flag per text, across the items that flagged it.
    pub flags: Vec<Flag>,
}

// ---- the latest background result (FTR-045) ---------------------------------------------------

/// Where the daemon's background drift result stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "kebab-case")]
pub enum LatestState {
    /// The last result is at the current board and code revisions.
    Fresh,
    /// A change came after the last result; a run is queued or going.
    Stale,
    /// No result yet.
    Computing,
    /// There is no code repository, so drift is never computed.
    Unavailable,
    /// The last run failed and there is no result.
    Failed,
}

/// The revisions and time a background drift result was computed at.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct AsOf {
    /// The board's HEAD commit, read before the run.
    pub board_rev: String,
    /// The code repository's HEAD commit, read before the run.
    pub code_rev: String,
    /// When the run finished, RFC 3339.
    pub finished_at: String,
    /// How long the run took, in milliseconds.
    pub took_ms: u64,
}

/// The latest background drift result for a project, kept in the daemon's memory only (ADR-0005).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Latest {
    pub state: LatestState,
    /// The last result's revisions and time; absent before the first result.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub as_of: Option<AsOf>,
    /// A run is going beside the last result.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub recomputing: bool,
    /// The flags in the last result; 0 when there is none.
    pub count: usize,
    /// The last result; absent with `?flags=false` or before the first result.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub report: Option<Report>,
    /// Why drift is unavailable ([`NEEDS_REPO`]), or the last run's error.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub reason: String,
    /// When the last run failed, RFC 3339, even beside a result.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub failed_at: String,
}

impl Latest {
    /// The same answer without the flags: state, revisions and count only.
    pub fn summary(&self) -> Latest {
        Latest {
            report: None,
            ..self.clone()
        }
    }
}

/// Where `kanbanr drift` looks back to by default: the date of the latest shipped release's tag,
/// else 60 days before now.
pub fn default_since(store: &Store, project: &str) -> String {
    let shipped = crate::releases::load(store, project)
        .unwrap_or_default()
        .into_iter()
        .filter(|r| r.state == crate::releases::ReleaseState::Shipped)
        .filter_map(|r| {
            let at = if r.tagged_at.is_empty() {
                r.shipped_at
            } else {
                r.tagged_at
            };
            at.get(..10).map(str::to_string)
        })
        .max();
    shipped.unwrap_or_else(|| {
        let back = OffsetDateTime::now_utc() - time::Duration::days(60);
        format!(
            "{:04}-{:02}-{:02}",
            back.year(),
            u8::from(back.month()),
            back.day()
        )
    })
}

/// The item codes a commit message's `Refs:` trailers name (`Refs: kanbanr:FTR-013/R-2`).
fn refs_in_message(message: &str) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for line in message.lines().filter(|l| l.starts_with("Refs:")) {
        for (at, _) in line.match_indices("kanbanr:") {
            let rest = &line[at + "kanbanr:".len()..];
            let end = rest
                .find(|c: char| !(c.is_ascii_alphanumeric() || c == '-'))
                .unwrap_or(rest.len());
            if valid_code(&rest[..end]) {
                out.insert(rest[..end].to_string());
            }
        }
    }
    out
}

/// One `git log -p -U0` over `since`, split into per-item changes by the commits' `Refs:` trailers.
fn board_changes(
    repo: &Path,
    since: &str,
    board: &crate::Project,
) -> Result<BTreeMap<String, Vec<Change>>> {
    if !valid_since(since) {
        return Err(CoreError::Refused(format!(
            "{since:?} is not a date (try 2026-11-01)"
        )));
    }
    let since_arg = git_since(since);
    let out = coderepo::git(
        repo,
        &[
            "log",
            "--no-merges",
            "--all",
            "--format=@@@%H %cI%n%B%n@@@PATCH",
            "-p",
            "-U0",
            "--no-color",
            "--no-ext-diff",
            "--no-textconv",
            &since_arg,
        ],
    )?;
    Ok(attribute_log(&out, board, None))
}

/// The per-item changes in a `git log --format=@@@%H %cI%n%B%n@@@PATCH -p -U0` output, split by the
/// commits' `Refs:` trailers. `wanted` keeps only those items (their current codes).
fn attribute_log(
    out: &str,
    board: &crate::Project,
    wanted: Option<&BTreeSet<String>>,
) -> BTreeMap<String, Vec<Change>> {
    #[derive(PartialEq)]
    enum In {
        Message,
        Patch,
    }
    let mut by_item: BTreeMap<String, Vec<Change>> = BTreeMap::new();
    let mut flush = |header: &str, message: &str, patch: &str| {
        let Some((sha, at)) = header.split_once(' ') else {
            return;
        };
        // FTR-056: a trailer naming an earlier code is the item it now belongs to.
        let items: BTreeSet<String> = refs_in_message(message)
            .into_iter()
            .map(|c| crate::aliases::current(board, &c).map_or(c.clone(), str::to_string))
            .filter(|c| wanted.is_none_or(|w| w.contains(c)))
            .collect();
        if items.is_empty() {
            return;
        }
        let names = names_in_diff(patch);
        if names.is_empty() {
            return;
        }
        for item in items {
            by_item.entry(item.clone()).or_default().push(Change {
                sha: sha.to_string(),
                at: at.trim().to_string(),
                item,
                names: names.clone(),
            });
        }
    };
    let (mut header, mut message, mut patch) = (String::new(), String::new(), String::new());
    let mut state = In::Patch;
    let mut started = false;
    for line in out.lines() {
        if line == "@@@PATCH" {
            state = In::Patch;
        } else if state == In::Patch && line.starts_with("@@@") {
            if started {
                flush(&header, &message, &patch);
            }
            started = true;
            header = line[3..].to_string();
            message.clear();
            patch.clear();
            state = In::Message;
        } else if state == In::Message {
            message.push_str(line);
            message.push('\n');
        } else {
            patch.push_str(line);
            patch.push('\n');
        }
    }
    if started {
        flush(&header, &message, &patch);
    }
    by_item
}

/// One flag per text, whichever items flagged it.
fn merge_flags(flags: Vec<Flag>) -> Vec<Flag> {
    let mut merged: BTreeMap<(TargetKind, String), Flag> = BTreeMap::new();
    for flag in flags {
        match merged.entry((flag.target.kind, flag.target.id.clone())) {
            std::collections::btree_map::Entry::Vacant(e) => {
                e.insert(flag);
            }
            std::collections::btree_map::Entry::Occupied(mut e) => {
                let into = e.get_mut();
                let vias: BTreeSet<String> = into.via.drain(..).chain(flag.via).collect();
                into.via = vias.into_iter().collect();
                for hit in flag.hits {
                    match into.hits.iter_mut().find(|h| h.name == hit.name) {
                        Some(h) => {
                            let lines: BTreeSet<usize> =
                                h.lines.iter().chain(&hit.lines).copied().collect();
                            h.lines = lines.into_iter().collect();
                        }
                        None => into.hits.push(hit),
                    }
                }
                into.hits.sort_by(|a, b| a.name.cmp(&b.name));
                for e in flag.edits {
                    if !into.edits.iter().any(|k| k.sha == e.sha && k.at == e.at) {
                        into.edits.push(e);
                    }
                }
                into.edits
                    .sort_by(|a, b| (&a.at, &a.sha).cmp(&(&b.at, &b.sha)));
                if into.diff.is_empty() {
                    into.diff = flag.diff;
                    into.diff_truncated = flag.diff_truncated;
                }
                for c in flag.commits {
                    match into
                        .commits
                        .iter_mut()
                        .find(|k| k.sha == c.sha && k.item == c.item)
                    {
                        Some(k) => {
                            let names: BTreeSet<Name> = k.names.drain(..).chain(c.names).collect();
                            k.names = names.into_iter().collect();
                        }
                        None => into.commits.push(c),
                    }
                }
                into.commits
                    .sort_by(|a, b| (&a.at, &a.sha).cmp(&(&b.at, &b.sha)));
            }
        }
    }
    merged.into_values().collect()
}

/// Every flag for the items with commits since `since` (default: [`default_since`]), or for one
/// item only. With one item and no `since`, all of that item's history is read, as the Review page
/// does. Needs the code repository.
pub fn report(
    store: &Store,
    project: &str,
    since: Option<&str>,
    item: Option<&str>,
    repo: Option<&Path>,
) -> Result<Report> {
    let repo = repo.ok_or_else(|| CoreError::Unsupported(NEEDS_REPO.into()))?;
    let generated_at = crate::now_rfc3339();
    let board = store.load_meta(project)?;
    let (since_used, by_item) = match (since, item) {
        (_, Some(code)) => {
            let item = board.feature(code).ok();
            let current = item.map_or(code, |f| f.code.as_str());
            let codes: Vec<&str> = item.map_or_else(|| vec![code], |f| f.codes().collect());
            let changes = item_changes(repo, &codes, since)?;
            (
                since.unwrap_or_default().to_string(),
                BTreeMap::from([(current.to_string(), changes)]),
            )
        }
        (Some(s), None) => (s.to_string(), board_changes(repo, s, &board)?),
        (None, None) => {
            let s = default_since(store, project);
            let changes = board_changes(repo, &s, &board)?;
            (s, changes)
        }
    };
    let mut flags = Vec::new();
    for (code, changes) in &by_item {
        // A trailer can name an item the board does not have (another board's, or deleted).
        if board.feature(code).is_err() {
            continue;
        }
        flags.extend(flags_for_changes(store, project, code, changes)?);
    }
    Ok(Report {
        generated_at,
        since: since_used,
        flags: merge_flags(flags),
    })
}

#[cfg(test)]
pub(crate) mod testkit {
    use super::*;
    use std::path::PathBuf;
    use std::process::Command;

    // ---- repository fixtures ----

    pub(crate) fn scratch(tag: &str) -> PathBuf {
        static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "kanbanr-docdrift-{tag}-{}-{}",
            std::process::id(),
            N.fetch_add(1, std::sync::atomic::Ordering::SeqCst)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    pub(crate) fn git_env(dir: &Path, args: &[&str], date: Option<&str>) -> String {
        let mut cmd = Command::new("git");
        cmd.args(["-c", "user.name=T", "-c", "user.email=t@example.com"])
            .args([
                "-c",
                "commit.gpgsign=false",
                "-c",
                "core.hooksPath=/dev/null",
            ])
            .args(args)
            .current_dir(dir)
            .env("GIT_CONFIG_GLOBAL", "/dev/null");
        if let Some(d) = date {
            cmd.env("GIT_COMMITTER_DATE", d).env("GIT_AUTHOR_DATE", d);
        }
        let out = cmd.output().unwrap();
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    pub(crate) fn code_commit(dir: &Path, file: &str, body: &str, msg: &str, date: &str) {
        let path = dir.join(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, body).unwrap();
        git_env(dir, &["add", "-A"], None);
        git_env(dir, &["commit", "-q", "-m", msg], Some(date));
    }

    pub(crate) fn board(tag: &str) -> (Store, PathBuf) {
        let dir = scratch(tag);
        crate::git::ensure_repo_as(&dir, Some(("Ada", "ada@example.com")));
        let store = Store::new(dir.clone());
        store
            .init_project("demo", crate::ProjectConfig::default_for("demo"))
            .unwrap();
        store
            .add_milestone("demo", "M", "", vec![], Some("M".into()))
            .unwrap();
        (store, dir)
    }

    pub(crate) fn commit_board(dir: &Path) {
        assert!(crate::git::commit(dir, "Ada", "ada@example.com", "board"));
    }
}

#[cfg(test)]
mod tests {
    use super::testkit::*;
    use super::*;
    use std::path::PathBuf;

    fn name(kind: NameKind, text: &str) -> Name {
        Name::new(kind, text)
    }

    fn has(names: &BTreeSet<Name>, kind: NameKind, text: &str) -> bool {
        names.contains(&name(kind, text))
    }

    fn file_patch(path: &str, lines: &[&str]) -> String {
        let mut s = format!(
            "diff --git a/{path} b/{path}\nindex 111..222 100644\n--- a/{path}\n+++ b/{path}\n@@ -1,0 +1,1 @@\n"
        );
        for l in lines {
            s.push_str(l);
            s.push('\n');
        }
        s
    }

    /// FTR-013 R-1: one of each row of the table, and the near-misses that are not names.
    #[test]
    fn names_are_read_from_a_diff_by_pattern() {
        let cli = file_patch(
            "api/crates/kanbanr-cli/src/main.rs",
            &[
                "+    /// Look back.",
                "+    #[arg(long = \"since\")]",
                "+    since: Option<String>,",
                "+    #[arg(",
                "+        long,",
                "+        help = \"x\"",
                "+    )]",
                "+    allow_writes: bool,",
                "+    Drift {",
                "+    DocsFolded(Args),",
                "+    #[command(name = \"sign-off\")]",
                "+        let h = \"--other-flag\"; // KANBANR_BIND and `--` and -x and --a and a--b",
                "-    Old,",
            ],
        );
        let names = names_in_diff(&cli);
        for (k, t) in [
            (NameKind::Flag, "--since"),
            (NameKind::Flag, "--allow-writes"),
            (NameKind::Flag, "--other-flag"),
            (NameKind::Command, "drift"),
            (NameKind::Command, "docs-folded"),
            (NameKind::Command, "old"),
            (NameKind::Command, "sign-off"),
            (NameKind::Env, "KANBANR_BIND"),
            (NameKind::File, "api/crates/kanbanr-cli/src/main.rs"),
        ] {
            assert!(has(&names, k, t), "{k:?} {t}: {names:?}");
        }
        for t in ["--", "-x", "--a", "a--b"] {
            assert!(
                !names
                    .iter()
                    .any(|n| n.kind == NameKind::Flag && n.text == t),
                "{t} is not a flag: {names:?}"
            );
        }

        let routes = file_patch(
            "api/crates/kanbanr-server/src/routes.rs",
            &[
                "+    .route(\"/projects/{p}/review\", get(review))",
                "+let word = \"projects\";",
            ],
        );
        let ts = file_patch(
            "web/src/api.ts",
            &["+  `fetch(\"/projects/<id>/drift?since=x\")`"],
        );
        let r = names_in_diff(&format!("{routes}{ts}"));
        assert!(has(&r, NameKind::Route, "/projects/{}/review"), "{r:?}");
        assert!(has(&r, NameKind::Route, "/projects/{}/drift"), "{r:?}");

        let cfg = file_patch(
            "api/crates/kanbanr-core/src/config.rs",
            &[
                "+    pub release_choices: Vec<String>,",
                "+    pub status: String,",
                "+    pub id: String,",
                "+        pub nested_field: u8,",
                "+const GATE: &str = \"docs-folded\";",
            ],
        );
        let c = names_in_diff(&cfg);
        assert!(has(&c, NameKind::ConfigKey, "release_choices"), "{c:?}");
        assert!(has(&c, NameKind::Name, "docs-folded"), "{c:?}");
        for t in ["status", "id", "nested_field"] {
            assert!(
                !c.iter()
                    .any(|n| n.kind == NameKind::ConfigKey && n.text == t),
                "{t}: {c:?}"
            );
        }

        let ready = file_patch(
            "api/crates/kanbanr-core/src/readiness.rs",
            &["+    DocsUpdated,", "+        Approved,", "+  DocsBad,"],
        );
        let preset = file_patch(
            "api/crates/kanbanr-core/presets/togaf.yaml",
            &["+  - In Progress", "+  Review:"],
        );
        let n = names_in_diff(&format!("{ready}{preset}"));
        assert!(has(&n, NameKind::Name, "docs_updated"), "{n:?}");
        assert!(has(&n, NameKind::Name, "approved"), "{n:?}");
        assert!(has(&n, NameKind::Name, "In Progress"), "{n:?}");
        assert!(has(&n, NameKind::Name, "Review"), "{n:?}");
        assert!(!has(&n, NameKind::Name, "docs_bad"), "wrong indent: {n:?}");
    }

    /// FTR-013 R-1: documentation contributes no names, except routes from the published API.
    #[test]
    fn documentation_files_contribute_no_names() {
        let patch = format!(
            "{}{}{}{}",
            file_patch(
                "docs/guide/a.md",
                &["+Use --allow-writes and KANBANR_BIND."]
            ),
            file_patch("CHANGELOG.md", &["+- `--since` added"]),
            file_patch("Cargo.lock", &["+name = \"--oddly-named\""]),
            file_patch(
                "docs/guide/reference/openapi.json",
                &[
                    "+    \"/projects/{project}/drift\": {",
                    "+      \"description\": \"--not-a-route KANBANR_X\",",
                    "+      \"$ref\": \"#/components/schemas/Thing\"",
                ],
            ),
        );
        let names = names_in_diff(&patch);
        assert_eq!(
            names.into_iter().collect::<Vec<_>>(),
            vec![name(NameKind::Route, "/projects/{}/drift")]
        );
        assert!(is_documentation("docs/x/y.png"));
        assert!(!is_documentation("api/src/lib.rs"));
    }

    /// DEF-072 R-3: a commit that changes only test files puts no name in the code, so it flags
    /// no text; the same lines in shipped code do.
    #[test]
    fn a_test_only_commit_names_nothing() {
        let line = ["+    run(\"--some-flag\", \"KANBANR_X\");"];
        let patch = format!(
            "{}{}",
            file_patch("api/crates/kanbanr-cli/tests/local_mode.rs", &line),
            file_patch("web/src/__tests__/x.ts", &line),
        );
        assert_eq!(names_in_diff(&patch), BTreeSet::new());
        let shipped = names_in_diff(&file_patch("src/main.rs", &line));
        assert!(has(&shipped, NameKind::Flag, "--some-flag"), "{shipped:?}");
        assert!(has(&shipped, NameKind::Env, "KANBANR_X"), "{shipped:?}");
        assert!(has(&shipped, NameKind::File, "src/main.rs"), "{shipped:?}");
    }

    /// DEF-072 R-4, R-5: test files are told by folder and file name alone, by constants; the
    /// monitor's check scripts read as shipped.
    #[test]
    fn test_paths_are_told_by_folder_and_file_name() {
        for p in [
            "api/crates/x/tests/a.rs",
            "Tests/A.cs",
            "src/__tests__/a.ts",
            "spec/a_spec.rb",
            "pkg/a_test.go",
            "src/cart.test.ts",
            "src/cart.spec.tsx",
            "test_cart.py",
            "conftest.py",
            "testdata/x.json",
            "api/fixtures/b.json",
            "e2e/run.ts",
        ] {
            assert!(is_test_path(p), "{p} should be a test path");
        }
        for p in [
            "src/latest.rs",
            "contest/a.rs",
            "docs/testing.md",
            "src/tester.rs",
            "attest.py",
            "web/scripts/check-release-action.mjs",
        ] {
            assert!(!is_test_path(p), "{p} should not be a test path");
        }
    }

    #[test]
    fn generic_words_are_lowercase_and_dropped() {
        for w in GENERIC {
            assert_eq!(*w, w.to_ascii_lowercase());
            assert!(!kept(w), "{w}");
        }
        assert!(kept("release_choices"));
        assert!(!kept("abc"));
    }

    fn set(names: &[Name]) -> BTreeSet<Name> {
        names.iter().cloned().collect()
    }

    /// FTR-013 R-3: whole tokens, with their lines; each kind by its own rule.
    #[test]
    fn a_text_naming_a_changed_name_is_flagged_with_its_lines() {
        let text = "# T\n\nRun `kanbanr drift --since 2026-01-01` now.\nNothing here.\nSet KANBANR_BIND=0.0.0.0 and\nsee api/crates/kanbanr-core/src/review.rs and review.rs again.\nGET /projects/acme/review works; /projects/{p}/review too.\n";
        let hits = scan(
            text,
            &set(&[
                name(NameKind::Flag, "--since"),
                name(NameKind::Command, "drift"),
                name(NameKind::Env, "KANBANR_BIND"),
                name(NameKind::File, "api/crates/kanbanr-core/src/review.rs"),
                name(NameKind::Route, "/projects/{}/review"),
                name(NameKind::Flag, "--sinc"),
                name(NameKind::Env, "KANBANR_BIN"),
            ]),
        );
        let lines = |k: NameKind, t: &str| {
            hits.iter()
                .find(|h| h.name.kind == k && h.name.text == t)
                .map(|h| h.lines.clone())
        };
        assert_eq!(lines(NameKind::Flag, "--since"), Some(vec![3]));
        assert_eq!(lines(NameKind::Command, "drift"), Some(vec![3]));
        assert_eq!(lines(NameKind::Env, "KANBANR_BIND"), Some(vec![5]));
        assert_eq!(
            lines(NameKind::File, "api/crates/kanbanr-core/src/review.rs"),
            Some(vec![6])
        );
        assert_eq!(lines(NameKind::Route, "/projects/{}/review"), Some(vec![7]));
        assert_eq!(
            lines(NameKind::Flag, "--sinc"),
            None,
            "a prefix is not the token"
        );
        assert_eq!(lines(NameKind::Env, "KANBANR_BIN"), None);
    }

    /// FTR-013 R-3: a text the item updated after the change was folded: not flagged.
    #[test]
    fn a_text_changed_after_the_commit_is_not_flagged() {
        old_rule_cases();
    }

    /// DEF-050 R-1: with no readable history the old rule applies exactly (FTR-013 R-3).
    #[test]
    fn unreadable_history_falls_back_to_the_old_rule() {
        old_rule_cases();
    }

    /// The old rule's cases, with no versions given (so the old rule is the one that applies).
    fn old_rule_cases() {
        let l = Linked {
            target: Target {
                kind: TargetKind::Doc,
                id: "a.md".into(),
                title: "A".into(),
                path: "a.md".into(),
            },
            via: vec!["affects_docs".into()],
        };
        let change = Change {
            sha: "abc".into(),
            at: "2026-11-07T10:00:00+00:00".into(),
            item: "FTR-1".into(),
            names: set(&[name(NameKind::Flag, "--since")]),
        };
        let text = "uses --since here\n";
        let before = flag_for(
            &l,
            text,
            &[],
            "2026-11-02T09:00:00+00:00",
            "",
            std::slice::from_ref(&change),
        )
        .unwrap();
        assert_eq!(before.hits[0].lines, vec![1]);
        assert_eq!(before.commits[0].sha, "abc");
        assert_eq!(before.target_changed_at, "2026-11-02T09:00:00+00:00");
        // The same instant in another zone, after the commit.
        assert!(
            flag_for(
                &l,
                text,
                &[],
                "2026-11-07T16:00:00+05:30",
                "",
                std::slice::from_ref(&change)
            )
            .is_none()
        );
        assert!(
            flag_for(
                &l,
                text,
                &[],
                "2026-11-08T00:00:00+00:00",
                "",
                std::slice::from_ref(&change)
            )
            .is_none()
        );
        // An unreadable time is never flagged.
        assert!(flag_for(&l, text, &[], "yesterday", "", &[change]).is_none());
    }

    /// A board whose doc `design/data.md` has the given versions, each committed at its date, and
    /// a code repository where FEAT-1 changed `--since` at `change_at`.
    fn dated_fixture(
        tag: &str,
        versions: &[(&str, &str)],
        change_at: &str,
    ) -> (Store, PathBuf, PathBuf) {
        let (store, dir) = board(tag);
        let item = store
            .add_feature("demo", "Drift", "Spec.", "M", Some("FEAT-1".into()))
            .unwrap();
        store
            .set_feature_definition(
                "demo",
                &item.code,
                Some(crate::models::FeatureDefinition {
                    statement: "Find drift".into(),
                    affects_docs: vec!["design/data.md".into()],
                    ..Default::default()
                }),
            )
            .unwrap();
        for (text, date) in versions {
            store.write_doc("demo", "design/data.md", text).unwrap();
            git_env(&dir, &["add", "-A"], None);
            git_env(&dir, &["commit", "-q", "-m", "doc"], Some(date));
        }
        let repo = scratch(&format!("{tag}-code"));
        git_env(&repo, &["init", "-q", "-b", "main"], None);
        code_commit(
            &repo,
            "src/a.rs",
            "let a = \"--since\";\n",
            "add\n\nRefs: kanbanr:FEAT-1",
            change_at,
        );
        (store, dir, repo)
    }

    /// DEF-050 R-1: an edit made after the change, to a text that already named it, leaves the
    /// flag open, lists the edit and shows its diff.
    #[test]
    fn an_edit_to_a_flagged_text_leaves_the_flag_open_and_is_shown() {
        let (store, dir, repo) = dated_fixture(
            "edit-open",
            &[
                (
                    "# Data\n\nRun with --since to look back.\n",
                    "2026-11-01T10:00:00+00:00",
                ),
                (
                    "# Data\n\nRun with --since, folded in.\n",
                    "2026-11-06T10:00:00+00:00",
                ),
            ],
            "2026-11-05T10:00:00+00:00",
        );
        let flags = flags_for_item(&store, "demo", "FEAT-1", &repo).unwrap();
        assert_eq!(flags.len(), 1, "{flags:?}");
        let f = &flags[0];
        assert_eq!(f.edits.len(), 1, "{:?}", f.edits);
        assert_eq!(f.edits[0].subject, "doc");
        assert!(!f.diff.is_empty());
        assert!(
            f.diff.contains("-Run with --since to look back."),
            "{}",
            f.diff
        );
        assert!(
            f.diff.contains("+Run with --since, folded in."),
            "{}",
            f.diff
        );
        assert!(!f.diff_truncated);
        assert!(
            f.lines()
                .iter()
                .any(|l| l.contains("stays open until checked"))
        );
        // An edit that removes the name keeps the flag, with the name marked gone.
        store
            .write_doc("demo", "design/data.md", "# Data\n\nNothing named now.\n")
            .unwrap();
        let flags = flags_for_item(&store, "demo", "FEAT-1", &repo).unwrap();
        assert_eq!(flags.len(), 1, "{flags:?}");
        assert!(flags[0].hits[0].lines.is_empty());
        assert_eq!(flags[0].edits.len(), 2);
        assert_eq!(flags[0].edits[1].sha, "");
        assert!(flags[0].lines()[0].contains("no longer in the text"));
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&repo);
    }

    /// DEF-050 R-1: a text that gained the name only after the change is not flagged.
    #[test]
    fn a_text_written_after_the_change_is_not_flagged() {
        let (store, dir, repo) = dated_fixture(
            "written-after",
            &[
                ("# Data\n\nNothing named.\n", "2026-11-01T10:00:00+00:00"),
                ("# Data\n\nRun with --since.\n", "2026-11-06T10:00:00+00:00"),
            ],
            "2026-11-05T10:00:00+00:00",
        );
        assert!(
            flags_for_item(&store, "demo", "FEAT-1", &repo)
                .unwrap()
                .is_empty()
        );
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&repo);
    }

    /// DEF-050 R-1: moving a file between folders changes no text, so it is no edit.
    #[test]
    fn a_move_between_status_folders_is_not_an_edit() {
        let repo = scratch("move");
        git_env(&repo, &["init", "-q", "-b", "main"], None);
        let text = "# Spec\n\nUses --since.\n";
        code_commit(&repo, "todo/X.md", text, "add", "2026-11-01T10:00:00+00:00");
        std::fs::create_dir_all(repo.join("done")).unwrap();
        git_env(&repo, &["mv", "todo/X.md", "done/X.md"], None);
        git_env(
            &repo,
            &["commit", "-q", "-m", "move"],
            Some("2026-11-02T10:00:00+00:00"),
        );
        let file = repo.join("done/X.md");
        let versions = target_versions(&repo, &file, text);
        assert_eq!(versions.len(), 1, "{versions:?}");
        assert_eq!(versions[0].subject, "add");
        // A real edit after the move is one.
        std::fs::write(&file, "# Spec\n\nUses --since twice.\n").unwrap();
        git_env(&repo, &["add", "-A"], None);
        git_env(
            &repo,
            &["commit", "-q", "-m", "edit"],
            Some("2026-11-03T10:00:00+00:00"),
        );
        let now = std::fs::read_to_string(&file).unwrap();
        let versions = target_versions(&repo, &file, &now);
        assert_eq!(versions.len(), 2, "{versions:?}");
        // Working text that differs adds an uncommitted version; a missing file gives none.
        let versions = target_versions(&repo, &file, "changed\n");
        assert_eq!(versions.last().unwrap().sha, "");
        assert!(target_versions(&repo, &repo.join("nope.md"), "x").is_empty());
        let _ = std::fs::remove_dir_all(&repo);
    }

    /// FTR-013 R-3: a config key, check or status name in prose is quiet; in a code span or a
    /// fenced block it matches; a subcommand needs a line that says `kanbanr`.
    #[test]
    fn code_span_only_names_are_not_matched_in_prose() {
        let text = "The release_choices setting is described here.\nSet `release_choices` to a list.\n```yaml\ndocs-folded: yes\n```\nSigned off docs-folded in prose.\nThe drift of a boat.\nRun kanbanr drift.\nA `release_choices_x` span is another word.\n";
        let hits = scan(
            text,
            &set(&[
                name(NameKind::ConfigKey, "release_choices"),
                name(NameKind::Name, "docs-folded"),
                name(NameKind::Command, "drift"),
            ]),
        );
        let lines = |t: &str| {
            hits.iter()
                .find(|h| h.name.text == t)
                .unwrap()
                .lines
                .clone()
        };
        assert_eq!(lines("release_choices"), vec![2]);
        assert_eq!(lines("docs-folded"), vec![4]);
        assert_eq!(lines("drift"), vec![8]);
    }

    /// DEF-037 R-1: a bare date means the start of that day (UTC), whatever the hour it runs.
    #[test]
    fn a_bare_since_date_starts_at_the_start_of_that_day() {
        assert_eq!(git_since("2026-11-04"), "--since=2026-11-04T00:00:00Z");
        assert_eq!(git_since("2026-11-04 10:00"), "--since=2026-11-04 10:00");
        assert_eq!(
            git_since("2026-11-04T10:00:00+05:30"),
            "--since=2026-11-04T10:00:00+05:30"
        );
        let dir = scratch("day-start");
        git_env(&dir, &["init", "-q", "-b", "main"], None);
        for (file, date) in [
            ("src/a.rs", "2026-11-03T23:30:00+00:00"),
            ("src/b.rs", "2026-11-04T00:30:00+00:00"),
            ("src/c.rs", "2026-11-04T23:30:00+00:00"),
        ] {
            code_commit(&dir, file, "let x = 1;\n", "c\n\nRefs: kanbanr:FTR-1", date);
        }
        let changes = item_changes(&dir, &["FTR-1"], Some("2026-11-04")).unwrap();
        let mut at: Vec<&str> = changes.iter().map(|c| &c.at[..10]).collect();
        at.sort();
        assert_eq!(at, vec!["2026-11-04", "2026-11-04"], "{changes:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// FTR-013 R-1: only the non-merge commits whose Refs trailer names the item.
    #[test]
    fn item_changes_come_from_commits_that_reference_the_item() {
        let dir = scratch("changes");
        git_env(&dir, &["init", "-q", "-b", "main"], None);
        code_commit(
            &dir,
            "src/a.rs",
            "let a = \"--first-flag\";\n",
            "one\n\nRefs: kanbanr:FTR-1",
            "2026-11-01T10:00:00+00:00",
        );
        code_commit(
            &dir,
            "src/b.rs",
            "let b = \"--other-flag\";\n",
            "two\n\nRefs: kanbanr:FTR-12",
            "2026-11-02T10:00:00+00:00",
        );
        code_commit(
            &dir,
            "src/c.rs",
            "let c = \"--bare-flag\";\n",
            "three, no trailer",
            "2026-11-03T10:00:00+00:00",
        );
        code_commit(
            &dir,
            "src/d.rs",
            "let d = 1;\n",
            "four\n\nRefs: kanbanr:FTR-1/R-2",
            "2026-11-04T10:00:00+00:00",
        );
        git_env(&dir, &["checkout", "-q", "-b", "side"], None);
        code_commit(
            &dir,
            "src/e.rs",
            "let e = \"--side-flag\";\n",
            "five\n\nRefs: kanbanr:FTR-1",
            "2026-11-05T10:00:00+00:00",
        );
        git_env(&dir, &["checkout", "-q", "main"], None);
        code_commit(
            &dir,
            "src/f.rs",
            "let f = \"--main-flag\";\n",
            "six\n\nRefs: kanbanr:FTR-9",
            "2026-11-05T11:00:00+00:00",
        );
        git_env(
            &dir,
            &[
                "merge",
                "--no-ff",
                "-q",
                "-m",
                "merge\n\nRefs: kanbanr:FTR-1",
                "side",
            ],
            Some("2026-11-06T10:00:00+00:00"),
        );

        let changes = item_changes(&dir, &["FTR-1"], None).unwrap();
        let found: BTreeSet<&str> = changes
            .iter()
            .flat_map(|c| c.names.iter())
            .filter(|n| n.kind == NameKind::Flag)
            .map(|n| n.text.as_str())
            .collect();
        assert_eq!(
            found,
            BTreeSet::from(["--first-flag", "--side-flag"]),
            "{changes:?}"
        );
        assert_eq!(
            changes.len(),
            3,
            "FTR-1's three commits, FTR-12's and the merge left out"
        );
        assert!(
            changes
                .iter()
                .all(|c| c.item == "FTR-1" && c.at.starts_with("2026-11-0"))
        );

        // From the start of 4 November (UTC): the commits of the 4th and the 5th (DEF-037).
        let recent = item_changes(&dir, &["FTR-1"], Some("2026-11-04")).unwrap();
        assert_eq!(recent.len(), 2, "{recent:?}");
        assert!(item_changes(&dir, &["FTR-1; rm"], None).is_err());
        assert!(item_changes(&dir, &["FTR-1"], Some("--output=x")).is_err());
        assert!(valid_since("2026-11-01"));
        assert!(!valid_since("--x"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// FTR-056 R-2: commits naming an earlier code of an item are found with those naming its
    /// current code.
    #[test]
    fn item_changes_finds_commits_that_name_an_earlier_code() {
        let dir = scratch("alias-changes");
        git_env(&dir, &["init", "-q", "-b", "main"], None);
        code_commit(
            &dir,
            "src/a.rs",
            "let a = \"--old-flag\";\n",
            "one\n\nRefs: kanbanr:FEAT-1/R-1",
            "2026-11-01T10:00:00+00:00",
        );
        code_commit(
            &dir,
            "src/b.rs",
            "let b = \"--new-flag\";\n",
            "two\n\nRefs: kanbanr:DEF-1",
            "2026-11-02T10:00:00+00:00",
        );
        code_commit(
            &dir,
            "src/c.rs",
            "let c = \"--other-flag\";\n",
            "three\n\nRefs: kanbanr:FEAT-12",
            "2026-11-03T10:00:00+00:00",
        );
        let both = item_changes(&dir, &["DEF-1", "FEAT-1"], None).unwrap();
        assert_eq!(both.len(), 2, "{both:?}");
        assert!(both.iter().all(|c| c.item == "DEF-1"), "{both:?}");
        assert_eq!(item_changes(&dir, &["DEF-1"], None).unwrap().len(), 1);
        assert_eq!(item_changes(&dir, &["FEAT-1"], None).unwrap().len(), 1);
        assert!(item_changes(&dir, &[], None).is_err());
        assert!(item_changes(&dir, &["DEF-1", "x; rm"], None).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A board of three items and a code repository, for the shared-context tests (DEF-106): FEAT-1
    /// and FEAT-2 (renamed DEF-2 after its commits, so one trailer names its earlier code) list
    /// docs, one of them shared, FEAT-3's spec links FEAT-1, a flagged doc is edited after the
    /// change and another is edited and not committed.
    fn shared_fixture(tag: &str) -> (Store, PathBuf, PathBuf) {
        let (store, dir) = board(tag);
        for (code, affects) in [
            ("FEAT-1", vec!["design/a.md", "design/shared.md"]),
            ("FEAT-2", vec!["design/b.md", "design/shared.md"]),
        ] {
            let item = store
                .add_feature("demo", code, "Spec.", "M", Some(code.into()))
                .unwrap();
            store
                .set_feature_definition(
                    "demo",
                    &item.code,
                    Some(crate::models::FeatureDefinition {
                        statement: code.into(),
                        affects_docs: affects.into_iter().map(String::from).collect(),
                        ..Default::default()
                    }),
                )
                .unwrap();
        }
        store
            .add_feature(
                "demo",
                "Third",
                "Names --one here. See [F](/p/demo/feature/FEAT-1).",
                "M",
                Some("FEAT-3".into()),
            )
            .unwrap();
        for (doc, text) in [
            ("design/a.md", "# A\n\nUse --one and --shared-one.\n"),
            ("design/b.md", "# B\n\nUse --two.\n"),
            ("design/shared.md", "# Shared\n\nUse --one or --two.\n"),
        ] {
            store.write_doc("demo", doc, text).unwrap();
        }
        git_env(&dir, &["add", "-A"], None);
        git_env(
            &dir,
            &["commit", "-q", "-m", "docs"],
            Some("2026-11-01T10:00:00+00:00"),
        );

        let repo = scratch(&format!("{tag}-code"));
        git_env(&repo, &["init", "-q", "-b", "main"], None);
        code_commit(
            &repo,
            "src/a.rs",
            "let a = \"--one\";\n",
            "one\n\nRefs: kanbanr:FEAT-1",
            "2026-11-05T10:00:00+00:00",
        );
        code_commit(
            &repo,
            "src/b.rs",
            "let b = \"--two\";\n",
            "two\n\nRefs: kanbanr:FEAT-2/R-1",
            "2026-11-06T10:00:00+00:00",
        );
        code_commit(
            &repo,
            "src/c.rs",
            "let c = \"--shared-one\";\n",
            "both\n\nRefs: kanbanr:FEAT-1, kanbanr:FEAT-2",
            "2026-11-07T10:00:00+00:00",
        );
        code_commit(
            &repo,
            "src/d.rs",
            "let d = \"--decoy\";\n",
            "decoy\n\nRefs: kanbanr:FEAT-12",
            "2026-11-08T10:00:00+00:00",
        );
        // FEAT-2 is renamed after its commits were made under the earlier code.
        store
            .edit_feature("demo", "FEAT-2", None, None, None, Some("DEF-2".into()))
            .unwrap();
        // A flagged doc is edited after the change and committed; another is edited, not committed.
        store
            .write_doc(
                "demo",
                "design/a.md",
                "# A\n\nUse --one, --shared-one and more.\n",
            )
            .unwrap();
        git_env(&dir, &["add", "-A"], None);
        git_env(
            &dir,
            &["commit", "-q", "-m", "edit a"],
            Some("2026-11-10T10:00:00+00:00"),
        );
        store
            .write_doc(
                "demo",
                "design/shared.md",
                "# Shared\n\nUse --one, --two, edited.\n",
            )
            .unwrap();
        (store, dir, repo)
    }

    /// Flags with the time of an uncommitted edit ("now" at each read) made equal.
    fn steady(mut flags: Vec<Flag>) -> Vec<Flag> {
        for f in &mut flags {
            if f.edits.iter().any(|e| e.sha.is_empty()) {
                f.target_changed_at = "now".into();
                for e in f.edits.iter_mut().filter(|e| e.sha.is_empty()) {
                    e.at = "now".into();
                }
            }
        }
        flags
    }

    /// DEF-106 R-6: the shared context gives, for each item, the flags `flags_for_item` gave.
    #[test]
    fn shared_context_gives_the_flags_of_flags_for_item() {
        let (store, _dir, repo) = shared_fixture("shared-flags");
        let codes = ["FEAT-1", "DEF-2", "FEAT-3"];
        let ctx = drift_ctx(&store, "demo", &codes, &repo).unwrap();
        let mut total = 0;
        for code in codes {
            let shared = steady(flags_for_item_in(&ctx, code).unwrap());
            let unshared = steady(flags_for_item_unshared(&store, "demo", code, &repo).unwrap());
            assert_eq!(shared, unshared, "{code}");
            // And the public one, which now delegates.
            assert_eq!(
                steady(flags_for_item(&store, "demo", code, &repo).unwrap()),
                unshared
            );
            total += unshared.len();
        }
        assert!(total >= 4, "the fixture flags texts: {total}");
        assert!(
            flags_for_item_in(&ctx, "FEAT-1")
                .unwrap()
                .iter()
                .any(|f| !f.edits.is_empty()),
            "an edit after the change is listed"
        );
        // An earlier code asks the same item.
        assert_eq!(
            steady(flags_for_item_in(&ctx, "DEF-2").unwrap()),
            steady(flags_for_item_unshared(&store, "demo", "FEAT-2", &repo).unwrap())
        );
    }

    /// DEF-106 R-6: one code log, attributed to each item, is every item's own log.
    #[test]
    fn one_code_log_attributes_changes_as_per_item_logs() {
        let (store, _dir, repo) = shared_fixture("shared-log");
        let board = store.load("demo").unwrap();
        let before = items_logs_here();
        let shared = items_changes(&repo, &board, &["FEAT-1", "DEF-2", "FEAT-3"]).unwrap();
        assert_eq!(items_logs_here() - before, 1, "one log for every item");
        for item in ["FEAT-1", "DEF-2", "FEAT-3"] {
            let f = board.feature(item).unwrap();
            let codes: Vec<&str> = f.codes().collect();
            let own = item_changes(&repo, &codes, None).unwrap();
            assert_eq!(shared.get(item).cloned().unwrap_or_default(), own, "{item}");
        }
        assert_eq!(shared["FEAT-1"].len(), 2);
        assert_eq!(shared["DEF-2"].len(), 2, "its earlier code's commits too");
        assert!(!shared.contains_key("FEAT-3"));
    }

    /// FTR-013 R-2: the five sources, each target once with its reasons.
    #[test]
    fn linked_texts_come_from_affects_front_matter_adr_and_links() {
        let (store, dir) = board("linked");
        let item = store
            .add_feature(
                "demo",
                "Drift",
                "Links [Other](/p/demo/feature/FEAT-2).",
                "M",
                Some("FEAT-1".into()),
            )
            .unwrap();
        store
            .add_feature(
                "demo",
                "Other",
                "See [Drift](/p/demo/feature/FEAT-1).",
                "M",
                Some("FEAT-2".into()),
            )
            .unwrap();
        store
            .add_feature("demo", "Third", "Unrelated.", "M", Some("FEAT-3".into()))
            .unwrap();
        store
            .set_feature_definition(
                "demo",
                &item.code,
                Some(crate::models::FeatureDefinition {
                    statement: "Find drift".into(),
                    affects_docs: vec!["design/data.md".into(), "design/missing".into()],
                    ..Default::default()
                }),
            )
            .unwrap();
        store
            .write_doc("demo", "design/data.md", "# Data\n\nbody\n")
            .unwrap();
        store
            .write_doc(
                "demo",
                "design/front.md",
                "---\nitems: [FEAT-1/R-1]\n---\n\n# Front\n",
            )
            .unwrap();
        store
            .write_doc(
                "demo",
                "design/listed.md",
                "---\nrefs:\n  - FEAT-1\n  - G-1\n---\n\n# Listed\n",
            )
            .unwrap();
        store
            .write_doc(
                "demo",
                "design/other-item.md",
                "---\nitems: [FEAT-12]\n---\n\n# Not this one\n",
            )
            .unwrap();
        store
            .write_doc(
                "demo",
                "design/linked.md",
                "# Linked\n\nSee [FEAT-1](/p/demo/feature/FEAT-1) and `design/data.md`.\n",
            )
            .unwrap();
        let mut adr =
            crate::adr::create(&store, "demo", "Keep it", crate::adr::Adr::default()).unwrap();
        adr.affects = vec!["FEAT-1".into()];
        crate::adr::update(&store, "demo", &adr).unwrap();
        commit_board(&dir);

        let found = linked(&store, "demo", "FEAT-1").unwrap();
        let by_id: BTreeMap<String, Vec<String>> = found
            .iter()
            .map(|l| (l.target.id.clone(), l.via.clone()))
            .collect();
        assert_eq!(by_id["design/data.md"], vec!["affects_docs"]);
        assert_eq!(by_id["design/front.md"], vec!["front matter items"]);
        assert_eq!(by_id["design/listed.md"], vec!["front matter items"]);
        assert_eq!(by_id["design/linked.md"], vec!["link in the doc"]);
        assert_eq!(by_id[&adr.id], vec!["ADR affects"]);
        assert_eq!(
            by_id["FEAT-2"],
            vec!["link in the spec of that item", "linked from the spec"]
        );
        for absent in ["design/other-item.md", "design/missing", "FEAT-1", "FEAT-3"] {
            assert!(!by_id.contains_key(absent), "{absent}: {by_id:?}");
        }
        assert_eq!(found.len(), by_id.len(), "each target once");
        let adr_target = found.iter().find(|l| l.target.id == adr.id).unwrap();
        assert_eq!(adr_target.target.kind, TargetKind::Adr);
        assert_eq!(adr_target.target.title, "Keep it");
        assert!(found.windows(2).all(|w| (w[0].target.kind, &w[0].target.id) <= (w[1].target.kind, &w[1].target.id)));
        assert_eq!(
            crate::docs::front_list("---\nitems: FEAT-1\n---\nx", "items"),
            vec!["FEAT-1"]
        );
        assert!(crate::docs::front_list("no front matter", "items").is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A board with FEAT-1 and a doc naming `--since`, and a code repository where FEAT-1 changed
    /// `--since` at `when`.
    fn drift_fixture(tag: &str, when: &str) -> (Store, PathBuf, PathBuf) {
        let (store, dir) = board(tag);
        let item = store
            .add_feature("demo", "Drift", "Spec.", "M", Some("FEAT-1".into()))
            .unwrap();
        store
            .set_feature_definition(
                "demo",
                &item.code,
                Some(crate::models::FeatureDefinition {
                    statement: "Find drift".into(),
                    affects_docs: vec!["design/data.md".into(), "design/quiet.md".into()],
                    ..Default::default()
                }),
            )
            .unwrap();
        store
            .write_doc(
                "demo",
                "design/data.md",
                "# Data\n\nRun with --since to look back.\n",
            )
            .unwrap();
        store
            .write_doc("demo", "design/quiet.md", "# Quiet\n\nNothing named.\n")
            .unwrap();
        commit_board(&dir);
        let repo = scratch(&format!("{tag}-code"));
        git_env(&repo, &["init", "-q", "-b", "main"], None);
        code_commit(
            &repo,
            "src/a.rs",
            "let a = \"--since\";\n",
            "add\n\nRefs: kanbanr:FEAT-1",
            when,
        );
        (store, dir, repo)
    }

    /// FTR-013 R-3, R-4: the board, the history and the rule give the same flags every time.
    #[test]
    fn the_same_board_and_history_give_the_same_flags() {
        let (store, dir, repo) = drift_fixture("same", "2099-01-01T00:00:00+00:00");
        let first = flags_for_item(&store, "demo", "FEAT-1", &repo).unwrap();
        let second = flags_for_item(&store, "demo", "FEAT-1", &repo).unwrap();
        assert_eq!(first.len(), 1, "{first:?}");
        assert_eq!(first[0].target.id, "design/data.md");
        assert_eq!(first[0].hits[0].name.text, "--since");
        assert_eq!(first[0].hits[0].lines, vec![3]);
        assert_eq!(first[0].commits[0].item, "FEAT-1");
        assert_eq!(
            serde_json::to_string(&first).unwrap(),
            serde_json::to_string(&second).unwrap()
        );

        // Written but not committed counts as changed now; the change of 2099 is still later.
        store
            .write_doc(
                "demo",
                "design/data.md",
                "# Data\n\nRun with --since, folded.\n",
            )
            .unwrap();
        assert_eq!(
            flags_for_item(&store, "demo", "FEAT-1", &repo)
                .unwrap()
                .len(),
            1
        );
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&repo);

        // A change made before the doc's last commit is already folded.
        let (store, dir, repo) = drift_fixture("old", "2000-01-01T00:00:00+00:00");
        assert!(
            flags_for_item(&store, "demo", "FEAT-1", &repo)
                .unwrap()
                .is_empty()
        );
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&repo);
    }

    /// FTR-045 (supports R-2): the summary keeps state, revisions and count and drops the flags;
    /// empty fields are left out of the JSON.
    #[test]
    fn latest_serialises_without_flags_when_asked() {
        let flag = Flag {
            target: Target {
                kind: TargetKind::Doc,
                id: "guide/intro.md".into(),
                title: "Intro".into(),
                path: "guide/intro.md".into(),
            },
            via: vec!["FEAT-1".into()],
            hits: vec![],
            commits: vec![],
            target_changed_at: "2026-11-01T00:00:00Z".into(),
            target_hash: String::new(),
            edits: vec![],
            diff: String::new(),
            diff_truncated: false,
        };
        let full = Latest {
            state: LatestState::Fresh,
            as_of: Some(AsOf {
                board_rev: "b".repeat(40),
                code_rev: "c".repeat(40),
                finished_at: "2026-11-17T10:00:00Z".into(),
                took_ms: 48_700,
            }),
            recomputing: false,
            count: 1,
            report: Some(Report {
                generated_at: "2026-11-17T10:00:00Z".into(),
                since: "2026-10-01".into(),
                flags: vec![flag],
            }),
            reason: String::new(),
            failed_at: String::new(),
        };
        let with: serde_json::Value = serde_json::to_value(&full).unwrap();
        assert_eq!(with["state"], "fresh");
        assert_eq!(with["report"]["flags"].as_array().unwrap().len(), 1);

        let summary = full.summary();
        assert_eq!(summary.report, None);
        assert_eq!(summary.count, 1);
        assert_eq!(summary.as_of, full.as_of);
        let without: serde_json::Value = serde_json::to_value(&summary).unwrap();
        let keys: Vec<&str> = without
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(keys, ["state", "as_of", "count"]);
        assert_eq!(without["as_of"]["took_ms"], 48_700);

        // Round trip, and the kebab-case states.
        let back: Latest = serde_json::from_value(without).unwrap();
        assert_eq!(back, summary);
        let computing = Latest {
            state: LatestState::Computing,
            as_of: None,
            recomputing: true,
            count: 0,
            report: None,
            reason: String::new(),
            failed_at: String::new(),
        };
        let v = serde_json::to_value(&computing).unwrap();
        assert_eq!(v["state"], "computing");
        assert_eq!(v["recomputing"], true);
        assert!(v.get("as_of").is_none() && v.get("reason").is_none());
    }
}

#[cfg(test)]
mod perf {
    use super::testkit::{board, commit_board, git_env, scratch};
    use super::*;
    use std::process::Command;

    /// DEF-050: one flagged doc with 30 committed versions reads in under 100 ms (the Design's
    /// budget). Run: `cargo test -p kanbanr-core --release docdrift::perf -- --ignored --nocapture`.
    // time-budget: drift over thirty versions of one text
    #[test]
    #[ignore]
    fn one_flagged_text_with_thirty_versions() {
        let (store, dir) = board("perf-versions");
        let item = store
            .add_feature("demo", "Drift", "Spec.", "M", Some("FEAT-1".into()))
            .unwrap();
        store
            .set_feature_definition(
                "demo",
                &item.code,
                Some(crate::models::FeatureDefinition {
                    statement: "Find drift".into(),
                    affects_docs: vec!["design/d.md".into()],
                    ..Default::default()
                }),
            )
            .unwrap();
        for v in 0..30 {
            let body: String = (0..200)
                .map(|n| format!("Line {n} v{v} uses --since.\n"))
                .collect();
            store
                .write_doc("demo", "design/d.md", &format!("# D\n\n{body}"))
                .unwrap();
            git_env(&dir, &["add", "-A"], None);
            git_env(
                &dir,
                &["commit", "-q", "-m", "v"],
                Some(&format!("2026-10-{:02}T10:00:00+00:00", v + 1)),
            );
        }
        let repo = scratch("perf-versions-code");
        git_env(&repo, &["init", "-q", "-b", "main"], None);
        crate::docdrift::testkit::code_commit(
            &repo,
            "src/a.rs",
            "let a = \"--since\";\n",
            "add\n\nRefs: kanbanr:FEAT-1",
            "2026-10-05T12:00:00+00:00",
        );
        let started = std::time::Instant::now();
        let flags = flags_for_item(&store, "demo", "FEAT-1", &repo).unwrap();
        let took = started.elapsed();
        eprintln!("30 versions, one flagged text: {took:?}");
        assert_eq!(flags.len(), 1);
        assert!(flags[0].edits.len() >= 20, "{}", flags[0].edits.len());
        assert!(
            took < std::time::Duration::from_millis(100),
            "took {took:?}"
        );
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&repo);
    }

    /// FTR-013 R-10: one item on a history of 2,500 commits with 40 linked texts, under 2 seconds.
    /// Run in release: `cargo test -p kanbanr-core --release docdrift::perf -- --ignored`.
    // time-budget: drift of one item on a long history
    #[test]
    #[ignore]
    fn one_item_on_a_long_history() {
        let (store, dir) = board("perf");
        let item = store
            .add_feature("demo", "Drift", "Spec.", "M", Some("FEAT-1".into()))
            .unwrap();
        let docs: Vec<String> = (0..40).map(|i| format!("design/d{i}.md")).collect();
        store
            .set_feature_definition(
                "demo",
                &item.code,
                Some(crate::models::FeatureDefinition {
                    statement: "Find drift".into(),
                    affects_docs: docs.clone(),
                    ..Default::default()
                }),
            )
            .unwrap();
        for (i, d) in docs.iter().enumerate() {
            let body: String = (0..200)
                .map(|n| format!("Line {n} of {i}: run `kanbanr drift --since` or --flag-{n}.\n"))
                .collect();
            store
                .write_doc("demo", d, &format!("# D{i}\n\n{body}"))
                .unwrap();
        }
        commit_board(&dir);

        let repo = scratch("perf-code");
        git_env(&repo, &["init", "-q", "-b", "main"], None);
        let mut stream = String::new();
        for i in 0..2500u32 {
            let msg = if i % 50 == 0 {
                format!("c{i}\n\nRefs: kanbanr:FEAT-1\n")
            } else {
                format!("c{i}\n\nRefs: kanbanr:FEAT-{}\n", 100 + i)
            };
            let body = format!("let f = \"--flag-{i}\";\nlet n = {i};\n");
            stream.push_str(&format!(
                "commit refs/heads/main\ncommitter T <t@example.com> {} +0000\ndata {}\n{msg}\nM 100644 inline src/f{}.rs\ndata {}\n{body}\n",
                4_000_000_000u64 + u64::from(i), msg.len(), i % 40, body.len()
            ));
        }
        use std::io::Write;
        let mut child = Command::new("git")
            .args(["fast-import", "--quiet"])
            .current_dir(&repo)
            .stdin(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(stream.as_bytes())
            .unwrap();
        assert!(child.wait().unwrap().success());

        let started = std::time::Instant::now();
        let flags = flags_for_item(&store, "demo", "FEAT-1", &repo).unwrap();
        let took = started.elapsed();
        assert_eq!(flags.len(), 40, "every doc names --since or a changed flag");
        assert!(took < std::time::Duration::from_secs(2), "took {took:?}");
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&repo);
    }
}
