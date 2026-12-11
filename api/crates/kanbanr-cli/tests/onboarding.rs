//! Retrospective onboarding (FTR-131) through the real binary: `kanbanr onboard import|close|
//! status`, on scratch boards in the temp dir, each beside its own scratch code repository.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

/// The program under test: the one `KANBANR_TEST_BIN` names when it is set (MNT-024), else the
/// one cargo built.
fn cli() -> PathBuf {
    match std::env::var_os("KANBANR_TEST_BIN") {
        Some(path) if !path.is_empty() => PathBuf::from(path),
        _ => PathBuf::from(env!("CARGO_BIN_EXE_kanbanr")),
    }
}

/// The code repository's root commit date: every original date in these tests is after it.
const FIRST_COMMIT: &str = "2025-06-01T00:00:00Z";

/// A scratch code repository and the board `kanbanr init` puts beside it.
struct Scratch {
    base: PathBuf,
    home: PathBuf,
    repo: PathBuf,
    board: PathBuf,
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.base);
    }
}

impl Scratch {
    fn new(name: &str) -> Scratch {
        let base =
            std::env::temp_dir().join(format!("kanbanr-onboard-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let home = base.join("home");
        let repo = base.join("code").join("shop");
        std::fs::create_dir_all(&home).unwrap();
        std::fs::create_dir_all(&repo).unwrap();
        let s = Scratch {
            board: base.join("code").join("shop.kanbanr"),
            base,
            home,
            repo,
        };
        // The scratch repository keeps its hooks to itself, whatever the machine's git config.
        s.git(&["init", "-q"]);
        let hooks = s.base.join("hooks");
        std::fs::create_dir_all(&hooks).unwrap();
        s.git(&["config", "core.hooksPath", hooks.to_str().unwrap()]);
        std::fs::write(s.repo.join("README.md"), "# shop\n").unwrap();
        s.git(&["add", "."]);
        s.git(&[
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@x",
            "commit",
            "-qm",
            "init",
        ]);
        s.ok(&[
            "init",
            "shop",
            "--author",
            "Ada",
            "--email",
            "a@x",
            "--no-hooks",
        ]);
        // L-41: the board is this test's own, beside the scratch repository, before any write
        // to it.
        let board = kanbanr_core::project::normalize(&s.board);
        // path-compare: ok, the product prints the path it was given, from the same unresolved root
        assert_eq!(s.ok(&["where"]).trim(), board.display().to_string());
        s
    }

    fn git(&self, args: &[&str]) -> String {
        let o = Command::new("git")
            .args(args)
            .current_dir(&self.repo)
            .env("HOME", &self.home)
            .env("GIT_COMMITTER_DATE", FIRST_COMMIT)
            .env("GIT_AUTHOR_DATE", FIRST_COMMIT)
            .output()
            .unwrap();
        assert!(
            o.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&o.stderr)
        );
        String::from_utf8_lossy(&o.stdout).trim().to_string()
    }

    fn run(&self, args: &[&str]) -> Output {
        Command::new(cli())
            .args(args)
            .current_dir(&self.repo)
            .env("HOME", &self.home)
            .env_remove("CLAUDE_CONFIG_DIR")
            .env_remove("KANBANR_DATA_DIR")
            .env_remove("KANBANR_PROJECT")
            .env_remove("KANBANR_SERVER_URL")
            .env_remove("KANBANR_LOCAL")
            .stdin(std::process::Stdio::null())
            .output()
            .expect("run kanbanr CLI")
    }

    fn ok(&self, args: &[&str]) -> String {
        let o = self.run(args);
        assert!(
            o.status.success(),
            "cmd {args:?} failed: {}",
            String::from_utf8_lossy(&o.stderr)
        );
        String::from_utf8_lossy(&o.stdout).to_string()
    }

    /// A command that must fail; its error text.
    fn refused(&self, args: &[&str]) -> String {
        let o = self.run(args);
        assert!(
            !o.status.success(),
            "cmd {args:?} should have failed: {}",
            String::from_utf8_lossy(&o.stdout)
        );
        String::from_utf8_lossy(&o.stderr).to_string()
    }

    fn bundle(&self, name: &str, json: &str) -> String {
        let path = self.base.join(format!("{name}.json"));
        std::fs::write(&path, json).unwrap();
        path.to_str().unwrap().to_string()
    }

    fn board_git(&self, args: &[&str]) -> String {
        let o = Command::new("git")
            .arg("-C")
            .arg(&self.board)
            .args(args)
            .env("HOME", &self.home)
            .output()
            .unwrap();
        String::from_utf8_lossy(&o.stdout).trim().to_string()
    }

    fn commits(&self) -> u32 {
        self.board_git(&["rev-list", "--count", "HEAD"])
            .parse()
            .unwrap()
    }

    /// Every file of the board, with its bytes: what "unchanged" is checked against.
    fn snapshot(&self) -> Vec<(PathBuf, Vec<u8>)> {
        fn walk(dir: &Path, out: &mut Vec<(PathBuf, Vec<u8>)>) {
            let Ok(entries) = std::fs::read_dir(dir) else {
                return;
            };
            for e in entries.flatten() {
                let p = e.path();
                if p.file_name().is_some_and(|n| n == ".git") {
                    continue;
                }
                if p.is_dir() {
                    walk(&p, out);
                } else {
                    out.push((p.clone(), std::fs::read(&p).unwrap_or_default()));
                }
            }
        }
        let mut out = Vec::new();
        walk(&self.board, &mut out);
        out.sort();
        out
    }

    fn import(&self, name: &str, json: &str) -> String {
        let file = self.bundle(name, json);
        self.ok(&["onboard", "import", "--file", &file])
    }

    fn import_refused(&self, name: &str, json: &str) -> String {
        let file = self.bundle(name, json);
        self.refused(&["onboard", "import", "--file", &file])
    }
}

/// A part with two items, one finished across two moves, and a release recorded from history.
const HISTORY: &str = r#"{"operations":[
  {"op":"milestone.add","ref":"m","name":"Before the board"},
  {"op":"feature.add","ref":"a","title":"Cart page","milestone":"m",
   "source":{"system":"github","ref":"owner/shop#12"},"original":"Add a cart page",
   "history":{"created_at":"2026-03-02T09:14:00Z",
              "moves":[{"to":"In Progress","at":"2026-03-05T10:00:00Z"},
                       {"to":"Completed","at":"2026-04-20T16:02:00Z"}]}},
  {"op":"feature.add","ref":"b","title":"Checkout","milestone":"m",
   "source":{"system":"github","ref":"owner/shop#13"},
   "history":{"created_at":"2026-03-10T08:00:00Z",
              "moves":[{"to":"In Progress","at":"2026-03-11T08:00:00Z"}]}},
  {"op":"release.record","version":"v0.3.0","name":"First cut","shipped_at":"2026-04-21T08:00:00Z",
   "tag":"v0.3.0","tag_commit":"1a2b3c4","items":["a"],
   "source":{"system":"github","ref":"owner/shop@v0.3.0"}}
]}"#;

/// One more imported item, for a second part.
fn one_item(n: u32, created: &str) -> String {
    format!(
        r#"{{"operations":[
  {{"op":"feature.add","title":"Item {n}","milestone":"MS-001",
   "source":{{"system":"github","ref":"owner/shop#{n}"}},
   "history":{{"created_at":"{created}"}}}}]}}"#
    )
}

/// R-3: original dates are taken only by the onboarding import, and only with a source. An
/// ordinary bundle carrying them, an onboarding bundle without a source, and a date option on
/// `feature add` are refused, and the board is unchanged.
#[test]
fn an_original_date_outside_the_onboarding_import_is_refused() {
    let s = Scratch::new("r3");
    let before = s.snapshot();
    let commits = s.commits();

    let with_history = s.bundle("history", HISTORY);
    let err = s.refused(&["batch", "--file", &with_history]);
    assert!(err.contains("kanbanr onboard import"), "{err}");
    assert!(
        err.contains("operation 1") || err.contains("op 1") || err.contains("1"),
        "{err}"
    );

    let release_only = s.bundle(
        "release",
        r#"{"operations":[{"op":"release.record","version":"v0.1.0","shipped_at":"2026-04-21T08:00:00Z",
            "tag":"v0.1.0","items":[],"source":{"system":"github","ref":"o/r@v0.1.0"}}]}"#,
    );
    let err = s.refused(&["batch", "--file", &release_only]);
    assert!(err.contains("kanbanr onboard import"), "{err}");
    let err = s.refused(&["batch", "--dry-run", "--file", &release_only]);
    assert!(err.contains("kanbanr onboard import"), "{err}");

    let err = s.import_refused(
        "nosource",
        r#"{"operations":[
          {"op":"milestone.add","ref":"m","name":"M"},
          {"op":"feature.add","title":"x","milestone":"m",
           "history":{"created_at":"2026-03-02T09:14:00Z"}}]}"#,
    );
    assert!(err.contains("has no source"), "{err}");
    let err = s.import_refused(
        "releasenosource",
        r#"{"operations":[{"op":"release.record","version":"v0.1.0",
            "shipped_at":"2026-04-21T08:00:00Z","tag":"v0.1.0","items":[]}]}"#,
    );
    assert!(err.contains("has no source"), "{err}");
    let err = s.import_refused(
        "nohistory",
        r#"{"operations":[
          {"op":"milestone.add","ref":"m","name":"M"},
          {"op":"feature.add","title":"x","milestone":"m",
           "source":{"system":"github","ref":"o/r#1"}}]}"#,
    );
    assert!(err.contains("has no history"), "{err}");
    // An onboarding bundle refuses the ops that record live work.
    let err = s.import_refused(
        "move",
        r#"{"operations":[{"op":"feature.move","code":"FEAT-001","to":"Completed"}]}"#,
    );
    assert!(err.contains("records live work"), "{err}");

    // No command takes a date for when something happened.
    s.refused(&[
        "feature",
        "add",
        "--title",
        "x",
        "--milestone",
        "MS-001",
        "--created-at",
        "2026-03-02T09:14:00Z",
    ]);

    assert_eq!(s.commits(), commits, "a refusal commits nothing");
    assert!(
        s.snapshot() == before,
        "a refusal changes no file of the board"
    );
}

/// R-4: once the import is closed, or the project holds work recorded live, a further import is
/// refused and changes nothing; a setup write between parts does not close it.
#[test]
fn the_onboarding_import_is_refused_once_closed_or_after_a_live_write() {
    // A doc written between parts leaves it open; closing it refuses the next part.
    let s = Scratch::new("r4-closed");
    s.import("p1", HISTORY);
    s.ok(&["doc", "add", "notes/setup.md", "--content", "# Setup\n"]);
    s.import("p2", &one_item(20, "2026-05-01T09:00:00Z"));
    let status = s.ok(&["onboard", "status"]);
    assert!(status.contains("open (2 part(s))"), "{status}");
    s.ok(&["onboard", "close"]);
    let before = s.snapshot();
    let err = s.import_refused("p3", &one_item(21, "2026-05-02T09:00:00Z"));
    assert!(err.contains("was closed on"), "{err}");
    assert!(s.snapshot() == before);
    let err = s.refused(&["onboard", "close"]);
    assert!(err.contains("already"), "{err}");
    assert!(s.ok(&["onboard", "status"]).contains("closed on"));

    // Each kind of live work refuses a further part, and names itself.
    let cases: [(&str, &[&[&str]], &str); 5] = [
        (
            "live-item",
            &[&["feature", "add", "--title", "Live", "--milestone", "MS-001"]],
            "recorded live, not imported",
        ),
        (
            "edited",
            &[&[
                "feature",
                "edit",
                "FEAT-002",
                "--title",
                "Checkout, renamed",
            ]],
            "edited after its import",
        ),
        (
            "moved",
            &[&["move", "FEAT-002", "Planned"]],
            "moved after its import",
        ),
        (
            "live-release",
            &[
                &["config", "cadence", "--releases", "on"],
                &["release", "add", "v0.4.0"],
            ],
            "release v0.4.0 was made on the board",
        ),
        (
            "sprint",
            &[
                &["config", "cadence", "--sprints", "on"],
                &["sprint", "add", "--start", "today"],
            ],
            "sprint",
        ),
    ];
    for (name, writes, reason) in cases {
        let s = Scratch::new(&format!("r4-{name}"));
        s.import("p1", HISTORY);
        for w in writes {
            s.ok(w);
        }
        let before = s.snapshot();
        let commits = s.commits();
        let err = s.import_refused("p2", &one_item(30, "2026-05-01T09:00:00Z"));
        assert!(err.contains("work recorded live"), "{name}: {err}");
        assert!(err.contains(reason), "{name}: {err}");
        assert_eq!(s.commits(), commits, "{name}");
        assert!(s.snapshot() == before, "{name}");
        let status = s.ok(&["onboard", "status"]);
        assert!(
            status.contains("a further part is refused"),
            "{name}: {status}"
        );
    }
}

/// R-5: a release shipped before the board existed is listed as shipped on its own date, with
/// its tag, marked as recorded from history, and has no release stages.
#[test]
fn a_release_recorded_from_history_is_shipped_on_its_own_date() {
    let s = Scratch::new("r5");
    s.import("p1", HISTORY);
    s.ok(&["config", "cadence", "--releases", "on"]);
    let yaml = std::fs::read_to_string(s.board.join("projects/shop/releases.yaml")).unwrap();
    let releases: serde_json::Value = kanbanr_core::yaml::from_str(&yaml).unwrap();
    let r = &releases[0];
    assert_eq!(r["version"], "v0.3.0");
    assert_eq!(r["state"], "shipped");
    assert_eq!(r["shipped_at"], "2026-04-21T08:00:00Z");
    assert_eq!(r["tag"], "v0.3.0");
    assert_eq!(r["tag_commit"], "1a2b3c4");
    assert!(r["recorded_at"].as_str().is_some_and(|t| t > "2026-04-21"));
    assert!(r.get("stage").is_none() && r.get("stages").is_none());
    assert_eq!(r["shipped"], serde_json::json!(["FEAT-001"]));
    // The item it holds names it.
    let f: serde_json::Value =
        serde_json::from_str(&s.ok(&["export", "FEAT-001", "--format", "json"])).unwrap();
    assert_eq!(f["release"], "v0.3.0");
    assert_eq!(f["updated_at"], "2026-04-20T16:02:00Z");
    // The release list shows it shipped on its own day, from history.
    let list = s.ok(&["release", "list"]);
    let line = list.lines().find(|l| l.contains("v0.3.0")).unwrap_or("");
    assert!(line.contains("shipped 2026-04-21"), "{list}");
    assert!(line.contains("from history"), "{list}");
    // It ran no stage, says so, and lists none as done; it names where it was recorded from.
    assert!(
        list.contains("Recorded from history: no release stages were run."),
        "{list}"
    );
    assert!(!list.contains("done"), "{list}");
    assert!(
        list.contains("recorded from owner/shop@v0.3.0 (github)"),
        "{list}"
    );
    // The provenance is kept: the source, stamped with the import's time and keyed.
    assert_eq!(r["source"]["system"], "github");
    assert_eq!(r["source"]["ref"], "owner/shop@v0.3.0");
    assert_eq!(r["source"]["key"], "github:owner/shop@v0.3.0");
    assert_eq!(r["source"]["imported_at"], r["recorded_at"]);
    let listed: serde_json::Value =
        serde_json::from_str(&s.ok(&["--json", "release", "list"])).unwrap();
    let row = listed
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["version"] == "v0.3.0")
        .unwrap();
    assert_eq!(row["source"]["key"], "github:owner/shop@v0.3.0");
    // Rerunning the part is safe: the items and the release are skipped, none is added twice.
    let commits = s.commits();
    let again = s.import("p1-again", HISTORY);
    assert!(
        again.contains("0 item(s), 0 move(s), 0 release(s) from history"),
        "{again}"
    );
    let yaml = std::fs::read_to_string(s.board.join("projects/shop/releases.yaml")).unwrap();
    let after: serde_json::Value = kanbanr_core::yaml::from_str(&yaml).unwrap();
    assert_eq!(after.as_array().unwrap().len(), 1, "{yaml}");
    assert!(commits <= s.commits());
    let items = s.ok(&["feature", "list"]);
    assert!(!items.contains("FEAT-003"), "{items}");

    // An item not finished, or not imported, cannot be in it; a version that exists is refused.
    let err = s.import_refused(
        "unfinished",
        r#"{"operations":[{"op":"release.record","version":"v0.2.0","shipped_at":"2026-04-01T08:00:00Z",
            "tag":"v0.2.0","items":["FEAT-002"],"source":{"system":"github","ref":"o/r@v0.2.0"}}]}"#,
    );
    assert!(err.contains("not a terminal status"), "{err}");
    let err = s.import_refused(
        "again",
        r#"{"operations":[{"op":"release.record","version":"v0.3.0","shipped_at":"2026-04-21T08:00:00Z",
            "tag":"v0.3.0","items":[],"source":{"system":"github","ref":"o/r@v0.3.0"}}]}"#,
    );
    assert!(err.contains("already exists"), "{err}");
}

/// R-7: a date in the future, out of order within an item, before the code repository's first
/// commit, or without a time of day refuses the whole bundle, names the entry, and changes
/// nothing.
#[test]
fn a_future_or_out_of_order_original_date_refuses_the_whole_bundle() {
    let s = Scratch::new("r7");
    let before = s.snapshot();
    let commits = s.commits();
    let bundle = |created: &str, moved: &str| {
        format!(
            r#"{{"operations":[
          {{"op":"milestone.add","ref":"m","name":"M"}},
          {{"op":"feature.add","ref":"ok","title":"Fine","milestone":"m",
           "source":{{"system":"github","ref":"o/r#1"}},
           "history":{{"created_at":"2026-03-02T09:14:00Z"}}}},
          {{"op":"feature.add","ref":"bad","title":"Faulty","milestone":"m",
           "source":{{"system":"github","ref":"o/r#2"}},
           "history":{{"created_at":"{created}","moves":[{{"to":"Completed","at":"{moved}"}}]}}}}]}}"#
        )
    };
    let cases = [
        (
            "future",
            bundle("2026-03-02T09:14:00Z", "2999-01-01T00:00:00Z"),
            "is in the future",
        ),
        (
            "order",
            bundle("2026-03-10T09:14:00Z", "2026-03-02T09:14:00Z"),
            "must be in order",
        ),
        (
            "floor",
            bundle("2025-01-02T09:14:00Z", "2026-03-02T09:14:00Z"),
            "before the project's first commit",
        ),
        (
            "no-time",
            bundle("2026-03-02", "2026-03-05T09:14:00Z"),
            "not a full RFC 3339 timestamp",
        ),
    ];
    for (name, json, why) in cases {
        let err = s.import_refused(name, &json);
        assert!(err.contains(why), "{name}: {err}");
        assert!(err.contains("Faulty"), "{name} names the entry: {err}");
        assert!(err.contains('2'), "{name} names the op: {err}");
        let preview = s.bundle(&format!("{name}-dry"), &json);
        let err = s.refused(&["onboard", "import", "--dry-run", "--file", &preview]);
        assert!(err.contains(why), "{name} dry run: {err}");
    }
    // A release shipped before an item it holds was finished is refused too.
    let err = s.import_refused(
        "release-early",
        r#"{"operations":[
          {"op":"milestone.add","ref":"m","name":"M"},
          {"op":"feature.add","ref":"a","title":"A","milestone":"m",
           "source":{"system":"github","ref":"o/r#1"},
           "history":{"created_at":"2026-03-02T09:14:00Z","moves":[{"to":"Completed","at":"2026-04-20T16:02:00Z"}]}},
          {"op":"release.record","version":"v0.1.0","shipped_at":"2026-04-01T08:00:00Z",
           "tag":"v0.1.0","items":["a"],"source":{"system":"github","ref":"o/r@v0.1.0"}}]}"#,
    );
    assert!(err.contains("release.record v0.1.0"), "{err}");
    assert_eq!(s.commits(), commits);
    assert!(s.snapshot() == before);
    assert!(s.ok(&["onboard", "status"]).contains("never run"));
}

/// R-8: the import's board commit carries the time it was made, not an original date, and the
/// identity that ran it; a dry run commits nothing.
#[test]
fn the_import_commit_carries_its_true_time() {
    let s = Scratch::new("r8");
    let commits = s.commits();
    let file = s.bundle("p1", HISTORY);
    let preview = s.ok(&["onboard", "import", "--dry-run", "--file", &file]);
    assert!(preview.contains("nothing written"), "{preview}");
    assert!(preview.contains("created 2026-03-02"), "{preview}");
    assert!(
        preview.contains("v0.3.0 as v0.3.0, shipped 2026-04-21"),
        "{preview}"
    );
    assert_eq!(s.commits(), commits, "a dry run commits nothing");

    let started = time_now();
    let out = s.ok(&["onboard", "import", "--file", &file]);
    let finished = time_now();
    assert!(out.contains("2 item(s), 3 move(s), 1 release(s)"), "{out}");
    assert_eq!(s.commits(), commits + 1, "one part is one commit");
    let when = s
        .board_git(&["log", "-1", "--format=%ct"])
        .parse::<i64>()
        .unwrap();
    assert!(
        when >= started - 1 && when <= finished + 1,
        "commit at {when}, import ran {started}..{finished}"
    );
    assert_eq!(
        s.board_git(&["log", "-1", "--format=%s"]),
        "onboarding import: 2 item(s), 1 release(s)"
    );
    assert_eq!(s.board_git(&["log", "-1", "--format=%an"]), "Ada");
}

fn time_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64
}

/// R-6: the time-ordered reads put imported history on its original dates and label it as
/// imported: the activity log, the release list, `feature show` and the monitor's index.
#[test]
fn time_ordered_reads_use_original_dates_and_label_imported_history() {
    let s = Scratch::new("r6");
    s.import("p1", HISTORY);
    s.ok(&["config", "cadence", "--releases", "on"]);

    // Activity: the newest entry is the part itself, today; the imported ones follow on their
    // own dates, newest first, each labelled.
    let activity = s.ok(&["activity"]);
    let lines: Vec<&str> = activity.lines().collect();
    let imported: Vec<&str> = lines
        .iter()
        .copied()
        .filter(|l| l.contains("(imported)"))
        .collect();
    let dates: Vec<&str> = imported.iter().map(|l| &l[..10]).collect();
    assert_eq!(
        dates,
        [
            "2026-04-21", // the release
            "2026-04-20", // FEAT-001 to Completed
            "2026-03-11", // FEAT-002 to In Progress
            "2026-03-10", // FEAT-002 added
            "2026-03-05", // FEAT-001 to In Progress
            "2026-03-02", // FEAT-001 added
        ],
        "{activity}"
    );
    assert!(
        imported.iter().all(|l| l.contains("recorded ")),
        "{activity}"
    );
    let part = lines
        .iter()
        .position(|l| l.contains("onboarding import: 2 item(s), 1 release(s)"))
        .expect("the part's own entry");
    assert!(
        part < lines.iter().position(|l| l.contains("(imported)")).unwrap(),
        "{activity}"
    );
    let json: serde_json::Value =
        serde_json::from_str(&s.ok(&["--json", "activity"])).unwrap_or_default();
    if let Some(arr) = json.as_array() {
        assert!(arr.iter().any(|a| a["recorded_at"].is_string()));
    }

    // The release list: shipped on its own day, from history.
    let list = s.ok(&["release", "list"]);
    assert!(list.contains("shipped 2026-04-21, from history"), "{list}");

    // feature show: the original creation day beside the import day, each move labelled.
    // The import day, as the board recorded it (UTC).
    let exported: serde_json::Value =
        serde_json::from_str(&s.ok(&["export", "FEAT-001", "--format", "json"])).unwrap();
    let today = exported["recorded_at"].as_str().unwrap()[..10].to_string();
    let shown = s.ok(&["feature", "show", "FEAT-001"]);
    assert!(
        shown.contains(&format!("**Created:** 2026-03-02, imported {today}")),
        "{shown}"
    );
    assert!(
        shown.contains(&format!(
            "2026-03-05 Planned -> In Progress (imported {today})"
        )),
        "{shown}"
    );
    assert!(
        shown.contains(&format!(
            "2026-04-20 In Progress -> Completed (imported {today})"
        )),
        "{shown}"
    );

    // The monitor's index marks the items imported and dates them by their original dates.
    let store = kanbanr_core::Store::new(s.board.clone());
    let index: serde_json::Value = serde_json::from_str(
        &kanbanr_core::dispatch::dispatch(&store, "GET", "/projects/shop/index", None).unwrap(),
    )
    .unwrap();
    let item = index["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["code"] == "FEAT-001")
        .unwrap();
    assert_eq!(item["imported"], true);
    assert_eq!(item["created_at"], "2026-03-02T09:14:00Z");
    assert_eq!(item["entered_on"], "2026-04-20");
    // The provenance keeps the import day: the source records the recording, not the history.
    let f: serde_json::Value =
        serde_json::from_str(&s.ok(&["export", "FEAT-001", "--format", "json"])).unwrap();
    assert!(
        f["source"]["imported_at"]
            .as_str()
            .is_some_and(|t| t.starts_with(&today)),
        "{f}"
    );
    assert_eq!(f["source"]["imported_at"], f["recorded_at"]);
}
