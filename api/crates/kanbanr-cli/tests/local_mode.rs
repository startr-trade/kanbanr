//! Local (serverless) mode: the real CLI binary operates on the data folder directly with NO
//! server running. Runs in plain `cargo test` against an ephemeral data dir under the build output.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

/// The program under test: the one `KANBANR_TEST_BIN` names when it is set (the release legs run
/// the staged release binary, the one that ships; MNT-024), else the one cargo built.
fn cli() -> PathBuf {
    program_from(std::env::var_os("KANBANR_TEST_BIN"))
}

fn program_from(test_bin: Option<std::ffi::OsString>) -> PathBuf {
    match test_bin {
        Some(path) if !path.is_empty() => PathBuf::from(path),
        _ => PathBuf::from(env!("CARGO_BIN_EXE_kanbanr")),
    }
}

#[test]
fn the_tests_run_the_program_kanbanr_test_bin_names() {
    let staged = std::env::temp_dir().join("kanbanr-staged").join("kanbanr");
    assert_eq!(program_from(Some(staged.clone().into_os_string())), staged);
    let built = PathBuf::from(env!("CARGO_BIN_EXE_kanbanr"));
    assert_eq!(program_from(None), built);
    assert_eq!(program_from(Some(std::ffi::OsString::new())), built);
    match std::env::var_os("KANBANR_TEST_BIN") {
        Some(named) if !named.is_empty() => assert_eq!(cli(), PathBuf::from(named)),
        _ => assert_eq!(cli(), built),
    }
    // The program named is the one that runs: it answers for itself.
    let out = Command::new(cli())
        .arg("--version")
        .output()
        .expect("run the program under test");
    assert!(out.status.success(), "{} --version failed", cli().display());
    assert!(String::from_utf8_lossy(&out.stdout).contains("kanbanr"));
}

#[test]
fn cli_local_mode_without_a_server() {
    let base = std::env::temp_dir().join(format!("kanbanr-local-{}", std::process::id()));
    let data = base.join("data");
    let home = base.join("home");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(&data).unwrap();

    let run = |args: &[&str]| -> Output {
        Command::new(cli())
            .args(args)
            .env("HOME", &home)
            .env_remove("CLAUDE_CONFIG_DIR") // isolate ~/.kanbanr -> no login profile
            .env("KANBANR_DATA_DIR", &data)
            .env_remove("KANBANR_SERVER_URL")
            .env_remove("KANBANR_LOCAL")
            .output()
            .expect("run kanbanr CLI")
    };
    let ok = |args: &[&str]| -> Output {
        let o = run(args);
        assert!(
            o.status.success(),
            "cmd {args:?} failed: {}",
            String::from_utf8_lossy(&o.stderr)
        );
        o
    };

    // Identity + a full create/move/todo/task flow, all with --local and no server.
    ok(&["identity", "--name", "Tester", "--email", "t@example.com"]);
    let who = ok(&["whoami"]);
    assert!(String::from_utf8_lossy(&who.stdout).contains("Tester"));

    ok(&[
        "--project",
        "demo",
        "project",
        "init",
        "demo",
        "--description",
        "local",
    ]);
    ok(&[
        "--project",
        "demo",
        "milestone",
        "add",
        "--name",
        "M",
        "--code",
        "MS-1",
    ]);
    ok(&[
        "--project",
        "demo",
        "feature",
        "add",
        "--title",
        "Login",
        "--milestone",
        "MS-1",
    ]);
    ok(&["--project", "demo", "move", "FEAT-001", "In Progress"]);
    ok(&[
        "--project",
        "demo",
        "todo",
        "add",
        "FEAT-001",
        "--description",
        "s1",
    ]);
    ok(&[
        "--project",
        "demo",
        "task",
        "add",
        "FEAT-001",
        "TL-001",
        "--text",
        "do it",
    ]);
    ok(&[
        "--project",
        "demo",
        "task",
        "state",
        "FEAT-001",
        "TL-001",
        "T1",
        "Completed",
    ]);

    // All tasks done -> the feature auto-completed (verified through the shared dispatcher).
    let board = ok(&["--project", "demo", "board"]);
    let out = String::from_utf8_lossy(&board.stdout);
    assert!(out.contains("FEAT-001"), "board missing feature: {out}");
    assert!(
        out.contains("Completed (1)"),
        "feature should auto-complete: {out}"
    );

    // A feature without a milestone is rejected.
    assert!(
        !run(&[
            "--project",
            "demo",
            "feature",
            "add",
            "--title",
            "Orphan",
            "--milestone",
            ""
        ])
        .status
        .success(),
        "feature without a milestone must fail"
    );

    // The data dir is a git repo with commits authored by the configured identity, and the secret
    // file is never tracked.
    assert!(
        data.join(".git").is_dir(),
        "local mode initializes a git repo"
    );
    let log = Command::new("git")
        .args(["-C", data.to_str().unwrap(), "log", "--pretty=%an <%ae>"])
        .output()
        .unwrap();
    let authors = String::from_utf8_lossy(&log.stdout);
    assert!(
        authors.contains("Tester <t@example.com>"),
        "commits authored by identity: {authors}"
    );

    // Auto-detect: WITHOUT --local, with no server configured but a data dir present, it still
    // works locally.
    let auto = run(&["--project", "demo", "board"]);
    assert!(
        auto.status.success(),
        "auto-local failed: {}",
        String::from_utf8_lossy(&auto.stderr)
    );
    assert!(String::from_utf8_lossy(&auto.stdout).contains("FEAT-001"));

    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn cli_init_scaffolds_a_local_project() {
    let base = std::env::temp_dir().join(format!("kanbanr-init-{}", std::process::id()));
    let data = base.join("data");
    let home = base.join("home");
    let work = base.join("work"); // cwd for the .kanbanr marker
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(&work).unwrap();

    let out = Command::new(cli())
        .args([
            "init",
            "app",
            "--author",
            "Ada",
            "--email",
            "ada@example.com",
        ])
        .current_dir(&work)
        .env("HOME", &home)
        .env_remove("CLAUDE_CONFIG_DIR")
        .env("KANBANR_DATA_DIR", &data)
        .env_remove("KANBANR_SERVER_URL")
        .output()
        .expect("run init");
    assert!(
        out.status.success(),
        "init failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );

    // It scaffolded the project, set the identity, and selected the project here.
    assert!(
        data.join("projects")
            .join("app")
            .join("config.yaml")
            .is_file(),
        "project scaffolded"
    );
    assert_eq!(
        std::fs::read_to_string(work.join(".kanbanr"))
            .unwrap()
            .trim(),
        "app"
    );
    let id = Command::new("git")
        .args(["-C", data.to_str().unwrap(), "config", "user.email"])
        .output()
        .unwrap();
    assert_eq!(
        String::from_utf8_lossy(&id.stdout).trim(),
        "ada@example.com"
    );

    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn cli_init_puts_the_board_next_to_the_git_repo_and_finds_it_from_subfolders() {
    // Outside the build dir (which lives in kanbanr's own repo) so nothing here is nested.
    let base = std::env::temp_dir().join(format!("kanbanr-sibling-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let home = base.join("home");
    let repo = base.join("code").join("app");
    let sub = repo.join("src").join("deep");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(&sub).unwrap();
    let git_init = Command::new("git")
        .args(["init", "-q", repo.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(git_init.status.success());

    let run = |cwd: &std::path::Path, args: &[&str]| -> Output {
        let o = Command::new(cli())
            .args(args)
            .current_dir(cwd)
            .env("HOME", &home)
            .env_remove("CLAUDE_CONFIG_DIR")
            .env_remove("KANBANR_DATA_DIR")
            .env_remove("KANBANR_PROJECT")
            .env_remove("KANBANR_SERVER_URL")
            .stdin(std::process::Stdio::null())
            .output()
            .expect("run kanbanr CLI");
        assert!(
            o.status.success(),
            "cmd {args:?} failed: {}",
            String::from_utf8_lossy(&o.stderr)
        );
        o
    };

    // Non-interactive init takes the recommended sibling of the git root.
    let out = run(
        &repo,
        &[
            "init",
            "app",
            "--author",
            "Ada",
            "--email",
            "ada@example.com",
        ],
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        !stdout.contains('⚠'),
        "unexpected nesting warning: {stdout}"
    );
    // Resolved the way the CLI resolves paths: on Windows, without canonicalize's `\\?\` prefix.
    let board = kanbanr_core::project::normalize(&base.join("code").join("app.kanbanr"));
    assert!(board.join("projects/app/config.yaml").is_file());
    assert!(board.join(".git").is_dir(), "board is its own git repo");
    assert!(!repo.join("data").exists(), "no board inside the project");

    let marker = std::fs::read_to_string(repo.join(".kanbanr")).unwrap();
    assert!(marker.contains("project: app"), "{marker}");
    assert!(marker.contains("data_dir: ../app.kanbanr"), "{marker}");

    // From a subfolder, the marker is found and the board resolves.
    let w = run(&sub, &["where"]);
    assert_eq!(
        String::from_utf8_lossy(&w.stdout).trim(),
        // path-compare: ok, the product prints the path it was given, from the same unresolved root
        board.display().to_string()
    );
    run(&sub, &["milestone", "add", "--name", "M1"]);
    let ms = run(&sub, &["milestone", "list"]);
    assert!(String::from_utf8_lossy(&ms.stdout).contains("M1"));

    let j: serde_json::Value =
        serde_json::from_slice(&run(&sub, &["where", "--json"]).stdout).unwrap();
    assert_eq!(j["source"], "marker");
    assert_eq!(j["project"], "app");
    assert_eq!(j["exists"], true);
    assert!(j["inside_git_repo"].is_null());

    // `project use` keeps the recorded data folder.
    run(&repo, &["project", "use", "app"]);
    let marker = std::fs::read_to_string(repo.join(".kanbanr")).unwrap();
    assert!(marker.contains("data_dir: ../app.kanbanr"), "{marker}");

    // The project repo only gains the marker.
    let status = Command::new("git")
        .args(["-C", repo.to_str().unwrap(), "status", "--porcelain"])
        .output()
        .unwrap();
    assert_eq!(
        String::from_utf8_lossy(&status.stdout).trim(),
        "?? .kanbanr"
    );

    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn cli_import_preview_apply_reimport_and_missing_sources() {
    let base = std::env::temp_dir().join(format!("kanbanr-import-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let home = base.join("home");
    let repo = base.join("code").join("shop");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(&repo).unwrap();
    std::fs::write(repo.join("TODO.md"), "- [ ] Add cart page\n").unwrap();
    let git = |args: &[&str]| {
        let o = Command::new("git")
            .args(args)
            .current_dir(&repo)
            .output()
            .unwrap();
        assert!(
            o.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&o.stderr)
        );
        String::from_utf8_lossy(&o.stdout).trim().to_string()
    };
    git(&["init", "-q"]);
    git(&["add", "."]);
    git(&[
        "-c",
        "user.name=t",
        "-c",
        "user.email=t@x",
        "commit",
        "-qm",
        "init",
    ]);
    let head = git(&["rev-parse", "HEAD"]);

    let run = |args: &[&str]| -> String {
        let o = Command::new(cli())
            .args(args)
            .current_dir(&repo)
            .env("HOME", &home)
            .env_remove("CLAUDE_CONFIG_DIR")
            .env_remove("KANBANR_DATA_DIR")
            .env_remove("KANBANR_PROJECT")
            .stdin(std::process::Stdio::null())
            .output()
            .expect("run kanbanr CLI");
        assert!(
            o.status.success(),
            "cmd {args:?} failed: {}",
            String::from_utf8_lossy(&o.stderr)
        );
        String::from_utf8_lossy(&o.stdout).to_string()
    };
    run(&["init", "shop", "--author", "Ada", "--email", "a@x"]);
    let board = base.join("code").join("shop.kanbanr");
    let commits = || {
        let o = Command::new("git")
            .args(["-C", board.to_str().unwrap(), "rev-list", "--count", "HEAD"])
            .output()
            .unwrap();
        String::from_utf8_lossy(&o.stdout).trim().to_string()
    };

    let bundle = base.join("bundle.json");
    std::fs::write(
        &bundle,
        r#"{"operations":[
          {"op":"milestone.add","ref":"m","name":"Imported"},
          {"op":"feature.add","ref":"a","title":"Add cart page","milestone":"m",
           "source":{"system":"file","ref":"TODO.md:1"},"original":"- [ ] Add cart page"},
          {"op":"todo.add","ref":"t","feature":"a","description":"imported"},
          {"op":"task.add","feature":"a","todo":"t","text":"cart UI"}
        ]}"#,
    )
    .unwrap();
    let file = bundle.to_str().unwrap();

    // Preview writes nothing: no new commit, no feature.
    let before = commits();
    let preview = run(&["batch", "--dry-run", "--file", file]);
    assert!(preview.contains("FEAT-001 Add cart page"), "{preview}");
    assert!(preview.contains("nothing written"), "{preview}");
    assert_eq!(commits(), before, "dry run must not commit");
    assert!(!run(&["feature", "list"]).contains("FEAT-001"));

    // Apply: one commit; provenance carries the project commit.
    run(&["batch", "--file", file]);
    assert_eq!(
        commits().parse::<u32>().unwrap(),
        before.parse::<u32>().unwrap() + 1
    );
    let shown = run(&["export", "FEAT-001", "--format", "json"]);
    let f: serde_json::Value = serde_json::from_str(&shown).unwrap();
    assert_eq!(f["source"]["revision"], head[..12]);
    assert!(
        f["specification"]
            .as_str()
            .unwrap()
            .contains("## Imported from")
    );

    // Re-import: everything skipped, nothing duplicated.
    let again = run(&["batch", "--file", file]);
    assert!(again.contains("skipped 4"), "{again}");

    // The source file goes away (and its history with it): the item is still intact and flagged.
    std::fs::remove_file(repo.join("TODO.md")).unwrap();
    let listed = run(&["sources"]);
    assert!(listed.contains("MISSING"), "{listed}");
    run(&["sources", "--write"]);
    let rows: serde_json::Value = serde_json::from_str(&run(&["--json", "sources"])).unwrap();
    assert_eq!(rows[0]["present"], false);
    assert!(rows[0]["missing_since"].is_string());

    let _ = std::fs::remove_dir_all(&base);
}

/// The GitHub mirror end to end through the real binary, against a fake `gh` that records the
/// REST calls it receives (never the network).
#[cfg(unix)]
#[test]
fn cli_github_mirror_with_a_fake_gh() {
    use std::os::unix::fs::PermissionsExt;

    let base = std::env::temp_dir().join(format!("kanbanr-mirror-e2e-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let home = base.join("home");
    let work = base.join("code").join("shop");
    let fake = base.join("fake-gh");
    for d in [&home, &work, &fake] {
        std::fs::create_dir_all(d).unwrap();
    }
    let gh = base.join("gh");
    std::fs::write(
        &gh,
        r#"#!/usr/bin/env bash
dir="$FAKE_GH_DIR"
echo "$*" >> "$dir/calls.log"
if [ "$1 $2" = "auth status" ]; then exit 0; fi
if [ "$1" != "api" ]; then echo "unexpected gh args: $*" >&2; exit 1; fi
method="$3"; path="$4"; input=""
if [ "$5" = "--input" ]; then input="$(cat)"; fi
case "$method $path" in
  "GET repos/acme/shop") echo '{"private": true}' ;;
  "GET repos/acme/open") echo '{"private": false}' ;;
  "POST repos/acme/shop/issues")
    n=$(( $(ls "$dir" | grep -c '^issue-') + 1 ))
    printf '%s' "$input" > "$dir/issue-$n.json"
    echo "{\"number\": $n, \"html_url\": \"https://github.com/acme/shop/issues/$n\"}" ;;
  "PATCH repos/acme/shop/issues/"*)
    k=$(( $(ls "$dir" | grep -c '^patch-') + 1 ))
    printf '%s' "$input" > "$dir/patch-$k.json"
    echo '{}' ;;
  *) echo "unexpected: $method $path" >&2; exit 1 ;;
esac
"#,
    )
    .unwrap();
    std::fs::set_permissions(&gh, std::fs::Permissions::from_mode(0o755)).unwrap();

    let run_env = |args: &[&str], extra: &[(&str, &str)]| -> (bool, String, String) {
        let mut cmd = Command::new(cli());
        cmd.args(args)
            .current_dir(&work)
            .env("HOME", &home)
            .env_remove("CLAUDE_CONFIG_DIR")
            .env("KANBANR_GH", &gh)
            .env("FAKE_GH_DIR", &fake)
            .env_remove("KANBANR_DATA_DIR")
            .env_remove("KANBANR_PROJECT")
            .env_remove("KANBANR_MIRROR")
            .stdin(std::process::Stdio::null());
        for (k, v) in extra {
            cmd.env(k, v);
        }
        let o = cmd.output().expect("run kanbanr CLI");
        (
            o.status.success(),
            String::from_utf8_lossy(&o.stdout).to_string(),
            String::from_utf8_lossy(&o.stderr).to_string(),
        )
    };
    let run = |args: &[&str]| -> (String, String) {
        let (ok, out, err) = run_env(args, &[]);
        assert!(ok, "cmd {args:?} failed: {err}");
        (out, err)
    };
    let calls = || {
        std::fs::read_to_string(fake.join("calls.log"))
            .unwrap_or_default()
            .lines()
            .count()
    };
    let read = |name: &str| std::fs::read_to_string(fake.join(name)).unwrap_or_default();

    run(&["init", "shop", "--author", "Ada", "--email", "a@x"]);
    run(&["milestone", "add", "--name", "M", "--code", "MS-001"]);

    // A public repo is refused without --allow-public.
    let (ok, _, err) = run_env(&["mirror", "enable", "--repo", "acme/open"], &[]);
    assert!(!ok && err.contains("is public"), "{err}");
    run(&["mirror", "enable", "--repo", "acme/shop"]);

    // A new feature is mirrored right after the write.
    let (_, err) = run(&[
        "feature",
        "add",
        "--title",
        "Cart page",
        "--milestone",
        "MS-001",
    ]);
    assert!(
        err.contains("mirrored FEAT-001 to acme/shop#1 (created)"),
        "{err}"
    );
    let created = read("issue-1.json");
    assert!(created.contains("\"title\":\"Cart page\""), "{created}");
    assert!(created.contains("shop:FEAT-001"), "{created}");
    let (exported, _) = run(&["export", "FEAT-001", "--format", "json"]);
    let f: serde_json::Value = serde_json::from_str(&exported).unwrap();
    assert_eq!(f["issue"]["number"], 1);
    assert!(f["issue"]["synced_hash"].is_string());
    let (status, _) = run(&["mirror", "status"]);
    assert!(status.contains("0 pending"), "{status}");

    // A change that doesn't affect the issue makes no GitHub calls.
    let before = calls();
    run(&["feature", "edit", "FEAT-001", "--priority", "high"]);
    assert_eq!(calls(), before, "no calls for an unchanged issue");

    // Completing the feature closes the issue.
    run(&["move", "FEAT-001", "In Progress"]);
    run(&["move", "FEAT-001", "Completed"]);
    let closed = read(&format!(
        "patch-{}.json",
        std::fs::read_dir(&fake)
            .unwrap()
            .filter(|e| e
                .as_ref()
                .unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with("patch-"))
            .count()
    ));
    assert!(closed.contains("\"state\":\"closed\""), "{closed}");
    assert!(
        closed.contains("\"state_reason\":\"completed\""),
        "{closed}"
    );

    // KANBANR_MIRROR=off defers; `mirror sync` catches up.
    let before = calls();
    let (ok, _, err) = run_env(
        &["feature", "edit", "FEAT-001", "--title", "Cart v2"],
        &[("KANBANR_MIRROR", "off")],
    );
    assert!(ok, "{err}");
    assert_eq!(calls(), before);
    let (synced, _) = run(&["mirror", "sync"]);
    assert!(synced.contains("updated 1"), "{synced}");

    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn cli_init_registers_claude_code_hooks_once_and_respects_no_hooks() {
    let base = std::env::temp_dir().join(format!("kanbanr-hooks-e2e-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let home = base.join("home");
    let scripts = home.join(".claude/skills/kanbanr/hooks");
    std::fs::create_dir_all(&scripts).unwrap();
    for name in ["session-start", "stop-check", "session-summary"] {
        std::fs::write(scripts.join(format!("{name}.sh")), "#!/bin/sh\nexit 0\n").unwrap();
        std::fs::write(scripts.join(format!("{name}.ps1")), "exit 0\n").unwrap();
    }
    // The machine's settings exist and must stay untouched: hooks belong to the project that has
    // a board, so a checkout nobody tracks with kanbanr carries none of them (FEAT-065).
    let machine = home.join(".claude/settings.json");
    std::fs::write(&machine, r#"{"theme": "dark"}"#).unwrap();

    let run = |dir: &std::path::Path, args: &[&str]| -> String {
        std::fs::create_dir_all(dir).unwrap();
        let o = Command::new(cli())
            .args(args)
            .current_dir(dir)
            .env("HOME", &home)
            .env("USERPROFILE", &home)
            .env_remove("CLAUDE_CONFIG_DIR")
            .env_remove("KANBANR_DATA_DIR")
            .env_remove("KANBANR_PROJECT")
            .stdin(std::process::Stdio::null())
            .output()
            .expect("run kanbanr CLI");
        assert!(
            o.status.success(),
            "cmd {args:?} failed: {}",
            String::from_utf8_lossy(&o.stderr)
        );
        String::from_utf8_lossy(&o.stdout).to_string()
    };

    let out = run(
        &base.join("code/app"),
        &["init", "app", "--author", "A", "--email", "a@x"],
    );
    assert!(out.contains("Claude Code hooks added"), "{out}");
    // Written to THIS project, pointing at the machine's scripts.
    let project_settings = base.join("code/app/.claude/settings.json");
    let v: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&project_settings).unwrap()).unwrap();
    assert!(
        v["hooks"]["SessionStart"][0]["hooks"][0]["command"]
            .as_str()
            .unwrap()
            // On Windows the command is `powershell … -File "<script>"`, so the path is inside it.
            // path-compare: ok, the product prints the path it was given, from the same unresolved root
            .contains(home.to_str().unwrap()),
        "the project's settings point at the machine's scripts, not copies"
    );
    assert!(
        v["hooks"]["Stop"][0]["hooks"][0]["command"]
            .as_str()
            .unwrap()
            .contains("stop-check")
    );
    // The machine's settings are untouched.
    assert_eq!(
        std::fs::read_to_string(&machine).unwrap(),
        r#"{"theme": "dark"}"#
    );

    // A second project gets its own registration rather than inheriting the first one's.
    let out = run(
        &base.join("code/web"),
        &["init", "web", "--author", "A", "--email", "a@x"],
    );
    assert!(out.contains("Claude Code hooks added"), "{out}");
    assert!(base.join("code/web/.claude/settings.json").exists());
    assert!(run(&base.join("code/web"), &["hooks", "status"]).contains("SessionStart: ✓"));
    // ...and it is idempotent within that project.
    assert!(
        run(&base.join("code/web"), &["hooks", "install"]).contains("already installed"),
        "installing twice in one project changes nothing"
    );

    // --global is the opt-in for someone who wants them everywhere.
    run(&base.join("code/web"), &["hooks", "install", "--global"]);
    let v: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&machine).unwrap()).unwrap();
    assert_eq!(v["theme"], "dark", "other keys survive");
    assert!(
        v["hooks"]["SessionStart"].is_array(),
        "now registered machine-wide too"
    );

    // --no-hooks writes no project settings at all.
    let out = run(
        &base.join("code/api"),
        &[
            "init",
            "api",
            "--author",
            "A",
            "--email",
            "a@x",
            "--no-hooks",
        ],
    );
    assert!(!out.contains("Claude Code hooks"), "{out}");
    assert!(!base.join("code/api/.claude/settings.json").exists());

    let _ = std::fs::remove_dir_all(&base);
}

/// The project charter end to end (FEAT-046): an absent charter is a warning, a written one is
/// round-tripped with goal ids assigned, and clearing it removes the file.
#[test]
fn cli_charter_round_trips_and_doctor_reports_its_absence() {
    let base = std::env::temp_dir().join(format!("kanbanr-charter-e2e-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let home = base.join("home");
    let work = base.join("code").join("shop");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(&work).unwrap();

    let run = |args: &[&str], stdin: Option<&str>| -> String {
        let mut cmd = Command::new(cli());
        cmd.args(args)
            .current_dir(&work)
            .env("HOME", &home)
            .env_remove("CLAUDE_CONFIG_DIR")
            .env_remove("KANBANR_DATA_DIR")
            .env_remove("KANBANR_PROJECT");
        let o = match stdin {
            None => cmd.stdin(std::process::Stdio::null()).output(),
            Some(text) => {
                cmd.stdin(std::process::Stdio::piped())
                    .stdout(std::process::Stdio::piped())
                    .stderr(std::process::Stdio::piped());
                let mut child = cmd.spawn().expect("spawn kanbanr");
                use std::io::Write;
                child
                    .stdin
                    .take()
                    .unwrap()
                    .write_all(text.as_bytes())
                    .unwrap();
                child.wait_with_output()
            }
        }
        .expect("run kanbanr CLI");
        assert!(
            o.status.success(),
            "cmd {args:?} failed: {}",
            String::from_utf8_lossy(&o.stderr)
        );
        String::from_utf8_lossy(&o.stdout).to_string()
    };

    run(
        &[
            "init",
            "shop",
            "--author",
            "A",
            "--email",
            "a@x",
            "--no-hooks",
        ],
        None,
    );

    // No charter: doctor says so, in the words that tell you how to fix it.
    let before = run(&["doctor"], None);
    assert!(before.contains("no charter purpose"), "{before}");

    // Written from stdin as YAML; the goal without an id gets one.
    let yaml = "purpose: Carts vanish on mobile.\ngoals:\n  - statement: A cart survives 7 days\n    measure: recovery above 90%\nnon_goals:\n  - Payment rewrite\n";
    let set = run(&["charter", "set"], Some(yaml));
    assert!(set.contains("1 goal(s) G-1"), "{set}");

    let shown = run(&["charter", "show"], None);
    assert!(shown.contains("Carts vanish on mobile."), "{shown}");
    assert!(
        shown.contains("- **G-1** A cart survives 7 days"),
        "{shown}"
    );
    assert!(shown.contains("_Measure:_ recovery above 90%"), "{shown}");
    assert!(shown.contains("## Non-goals"), "{shown}");

    let json: serde_json::Value =
        serde_json::from_str(&run(&["--json", "charter", "show"], None)).unwrap();
    assert_eq!(json["goals"][0]["id"], "G-1");
    assert!(json["adopted_at"].as_str().is_some_and(|s| !s.is_empty()));

    // With a purpose and a goal, the "no charter" warning is gone. What remains is the honest
    // observation that nothing is linked to the goal yet (FEAT-049).
    let after = run(&["doctor"], None);
    assert!(!after.contains("no charter purpose"), "{after}");
    assert!(after.contains("G-1 has no work linked to it"), "{after}");

    // An empty charter clears the file.
    let cleared = run(&["charter", "set"], Some("{}\n"));
    assert!(cleared.contains("charter cleared"), "{cleared}");
    assert!(
        !base
            .join("code/shop.kanbanr/projects/shop/charter.yaml")
            .exists()
    );

    let _ = std::fs::remove_dir_all(&base);
}

/// `kanbanr feature define` end to end (FEAT-047): a per-kind template, a definition written from
/// a file with ids assigned and gaps reported, and clearing it again.
#[test]
fn cli_feature_define_templates_writes_and_clears() {
    let base = std::env::temp_dir().join(format!("kanbanr-define-e2e-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let home = base.join("home");
    let work = base.join("code").join("shop");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(&work).unwrap();

    let exec = |args: &[&str]| -> Output {
        Command::new(cli())
            .args(args)
            .current_dir(&work)
            .env("HOME", &home)
            .env_remove("CLAUDE_CONFIG_DIR")
            .env_remove("KANBANR_DATA_DIR")
            .env_remove("KANBANR_PROJECT")
            .stdin(std::process::Stdio::null())
            .output()
            .expect("run kanbanr CLI")
    };
    let run = |args: &[&str]| -> String {
        let o = exec(args);
        assert!(
            o.status.success(),
            "cmd {args:?} failed: {}",
            String::from_utf8_lossy(&o.stderr)
        );
        String::from_utf8_lossy(&o.stdout).to_string()
    };

    run(&[
        "init",
        "shop",
        "--author",
        "A",
        "--email",
        "a@x",
        "--no-hooks",
    ]);
    run(&["milestone", "add", "--name", "M", "--code", "MS-001"]);
    run(&[
        "feature",
        "add",
        "--title",
        "Cart recovery",
        "--milestone",
        "MS-001",
    ]);

    // The template is shaped to the kind: a chore asserts an invariant, not new behaviour.
    let chore = run(&[
        "feature",
        "define",
        "FEAT-001",
        "--template",
        "--kind",
        "chore",
    ]);
    assert!(chore.contains("THE SYSTEM SHALL continue to"), "{chore}");
    let defect = run(&[
        "feature",
        "define",
        "FEAT-001",
        "--template",
        "--kind",
        "defect",
    ]);
    assert!(defect.contains("violates:"), "{defect}");
    assert!(defect.contains("state: red"), "{defect}");
    assert!(chore.contains("affects_docs:"), "FEAT-180: {chore}");

    // The docs an item declares it changes (FEAT-180): stored as board paths, shown on the item,
    // and nothing outside the doc tree accepted.
    let docs_def = base.join("docs-def.yaml");
    std::fs::write(
        &docs_def,
        "statement: Keep a cart\naffects_docs: [architecture/data]\n",
    )
    .unwrap();
    run(&[
        "feature",
        "define",
        "FEAT-001",
        "--file",
        docs_def.to_str().unwrap(),
    ]);
    let shown = run(&["feature", "show", "FEAT-001"]);
    assert!(
        shown.contains("**Affects docs:** `architecture/data.md`"),
        "{shown}"
    );
    std::fs::write(
        &docs_def,
        "statement: Keep a cart\naffects_docs: [../secrets]\n",
    )
    .unwrap();
    let refused = exec(&[
        "feature",
        "define",
        "FEAT-001",
        "--file",
        docs_def.to_str().unwrap(),
    ]);
    assert!(
        !refused.status.success(),
        "a path out of the doc tree is refused"
    );

    // A definition with a deliberate gap: `how` is left blank rather than invented.
    let def = base.join("def.yaml");
    std::fs::write(
        &def,
        "statement: Keep a cart for 7 days so a returning shopper resumes\n\
         goals: [G-1]\n\
         zachman:\n  what: cart persistence\n  how: \"\"\n  where: checkout service\n\
         \x20 when: on every cart mutation\n  who: returning shoppers\n  why: carts vanish overnight\n\
         requirements:\n  - kind: functional\n    text: \"WHEN a cart is abandoned, THE SYSTEM SHALL retain it for 7 days.\"\n\
         \x20   tests:\n      - name: cart::retains_for_seven_days\n        kind: unit\n        state: planned\n",
    )
    .unwrap();
    let out = run(&[
        "feature",
        "define",
        "FEAT-001",
        "--file",
        def.to_str().unwrap(),
    ]);
    assert!(out.contains("1 requirement(s)"), "{out}");
    assert!(
        out.contains("[MISSING: How]"),
        "gaps are reported, not invented: {out}"
    );

    let exported: serde_json::Value =
        serde_json::from_str(&run(&["export", "FEAT-001", "--format", "json"])).unwrap();
    assert_eq!(exported["definition"]["requirements"][0]["id"], "R-1");
    assert_eq!(
        exported["definition"]["requirements"][0]["tests"][0]["state"],
        "planned"
    );
    assert_eq!(exported["definition"]["goals"][0], "G-1");

    let cleared = run(&["feature", "define", "FEAT-001", "--clear"]);
    assert!(cleared.contains("cleared the definition"), "{cleared}");
    let exported: serde_json::Value =
        serde_json::from_str(&run(&["export", "FEAT-001", "--format", "json"])).unwrap();
    assert!(exported.get("definition").is_none(), "absent, not null");

    let _ = std::fs::remove_dir_all(&base);
}

/// Surfacing and search (FEAT-050): the definition reaches `feature show`, and the gap filters
/// answer the troubleshooting questions.
#[test]
fn cli_feature_show_renders_the_definition_and_query_finds_gaps() {
    let base = std::env::temp_dir().join(format!("kanbanr-surface-e2e-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let home = base.join("home");
    let work = base.join("code").join("shop");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(&work).unwrap();
    let run = |args: &[&str]| -> String {
        let o = Command::new(cli())
            .args(args)
            .current_dir(&work)
            .env("HOME", &home)
            .env_remove("CLAUDE_CONFIG_DIR")
            .env_remove("KANBANR_DATA_DIR")
            .env_remove("KANBANR_PROJECT")
            .stdin(std::process::Stdio::null())
            .output()
            .expect("run kanbanr CLI");
        assert!(
            o.status.success(),
            "cmd {args:?}: {}",
            String::from_utf8_lossy(&o.stderr)
        );
        String::from_utf8_lossy(&o.stdout).to_string()
    };
    run(&[
        "init",
        "shop",
        "--author",
        "A",
        "--email",
        "a@x",
        "--no-hooks",
    ]);
    run(&["milestone", "add", "--name", "M", "--code", "MS-001"]);
    run(&[
        "feature",
        "add",
        "--title",
        "Cart recovery",
        "--milestone",
        "MS-001",
    ]);
    run(&[
        "feature",
        "add",
        "--title",
        "Undefined work",
        "--milestone",
        "MS-001",
    ]);

    let def = base.join("def.yaml");
    std::fs::write(
        &def,
        "statement: Keep a cart for 7 days\ngoals: [G-1]\n\
         zachman: {what: persistence, how: server store, where: checkout, when: on mutation, who: shoppers, why: carts vanish}\n\
         requirements:\n  - kind: functional\n    text: \"WHEN a cart is abandoned, THE SYSTEM SHALL retain it for 7 days.\"\n\
         \x20   tests: [{name: cart::retains, kind: unit, state: green}]\n",
    )
    .unwrap();
    run(&[
        "feature",
        "define",
        "FEAT-001",
        "--file",
        def.to_str().unwrap(),
    ]);

    // `feature show` IS what Claude reads, so the definition must appear there.
    let shown = run(&["feature", "show", "FEAT-001"]);
    assert!(shown.contains("## Definition"), "{shown}");
    assert!(shown.contains("**Serves:** G-1"), "{shown}");
    assert!(shown.contains("| Where | checkout |"), "{shown}");
    assert!(
        shown.contains("### R-1 · functional · _event_"),
        "derives the EARS pattern: {shown}"
    );
    assert!(shown.contains("- [x] `cart::retains` (unit)"), "{shown}");
    assert!(shown.contains("**Not approved**"), "{shown}");

    // An item with no definition renders exactly as before — no empty section.
    let bare = run(&["feature", "show", "FEAT-002"]);
    assert!(!bare.contains("## Definition"), "{bare}");

    // Search: by goal, and by the kind of gap being chased.
    let by_goal = run(&["query", "--goal", "G-1", "--json"]);
    assert!(
        by_goal.contains("FEAT-001") && !by_goal.contains("FEAT-002"),
        "{by_goal}"
    );
    let why_gaps = run(&["query", "--gap", "why", "--json"]);
    assert!(
        why_gaps.contains("FEAT-002") && !why_gaps.contains("FEAT-001"),
        "{why_gaps}"
    );
    let approval_gaps = run(&["query", "--gap", "approval", "--json"]);
    assert!(
        approval_gaps.contains("FEAT-001"),
        "unapproved counts as a gap: {approval_gaps}"
    );
    // An unknown gap name matches nothing rather than everything.
    assert_eq!(run(&["query", "--gap", "nonsense", "--json"]).trim(), "[]");
    // Requirement text is searchable without reading spec files.
    let hit = run(&["query", "--text", "abandoned", "--json"]);
    assert!(hit.contains("definition"), "match field reported: {hit}");

    let _ = std::fs::remove_dir_all(&base);
}

/// Measurement end to end (FEAT-053): a real test run flips the evidence through the capture hook,
/// `report` derives the numbers from history rather than from anyone's claim, and a defect knows
/// whether it escaped. Nothing here is typed in by hand except the test output itself.
#[test]
fn cli_capture_report_and_defect_escape() {
    let base = std::env::temp_dir().join(format!("kanbanr-measure-e2e-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let home = base.join("home");
    let work = base.join("code").join("shop");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(&work).unwrap();

    let exec = |args: &[&str], stdin: Option<&str>| -> Output {
        let mut cmd = Command::new(cli());
        cmd.args(args)
            .current_dir(&work)
            .env("HOME", &home)
            .env_remove("CLAUDE_CONFIG_DIR")
            .env_remove("KANBANR_DATA_DIR")
            .env_remove("KANBANR_PROJECT");
        match stdin {
            None => {
                cmd.stdin(std::process::Stdio::null());
                cmd.output().expect("run kanbanr CLI")
            }
            Some(text) => {
                use std::io::Write;
                cmd.stdin(std::process::Stdio::piped())
                    .stdout(std::process::Stdio::piped())
                    .stderr(std::process::Stdio::piped());
                let mut child = cmd.spawn().expect("spawn kanbanr CLI");
                child
                    .stdin
                    .as_mut()
                    .unwrap()
                    .write_all(text.as_bytes())
                    .unwrap();
                child.wait_with_output().expect("run kanbanr CLI")
            }
        }
    };
    let run = |args: &[&str]| -> String {
        let o = exec(args, None);
        assert!(
            o.status.success(),
            "cmd {args:?} failed: {}",
            String::from_utf8_lossy(&o.stderr)
        );
        String::from_utf8_lossy(&o.stdout).to_string()
    };

    run(&[
        "init",
        "shop",
        "--author",
        "A",
        "--email",
        "a@x",
        "--no-hooks",
    ]);
    run(&["milestone", "add", "--name", "M", "--code", "MS-001"]);
    run(&[
        "feature",
        "add",
        "--title",
        "Cart recovery",
        "--milestone",
        "MS-001",
    ]);
    let def = base.join("def.yaml");
    std::fs::write(
        &def,
        "statement: Keep a cart for 7 days so a returning shopper resumes\n\
         requirements:\n  - kind: functional\n    text: \"WHEN a cart is abandoned, THE SYSTEM SHALL retain it for 7 days.\"\n\
         \x20   tests:\n      - name: cart::retains_for_seven_days\n        kind: unit\n        state: planned\n",
    )
    .unwrap();
    run(&[
        "feature",
        "define",
        "FEAT-001",
        "--file",
        def.to_str().unwrap(),
    ]);

    // Nothing is proven yet: one requirement, no green.
    let before = run(&["report"]);
    assert!(
        before.contains("requirements proven by a green test: 0/1"),
        "{before}"
    );

    // A real run goes past: the hook reads the output, not a claim about it.
    let payload = serde_json::json!({
        "tool_name": "Bash",
        "tool_input": {"command": "cargo test"},
        "tool_response": {"stdout": "test cart::retains_for_seven_days ... ok\n"},
    })
    .to_string();
    let captured = exec(&["capture"], Some(&payload));
    assert!(
        captured.status.success(),
        "capture failed: {}",
        String::from_utf8_lossy(&captured.stderr)
    );
    assert!(
        String::from_utf8_lossy(&captured.stderr).contains("recorded 1 test result"),
        "{}",
        String::from_utf8_lossy(&captured.stderr)
    );
    let exported: serde_json::Value =
        serde_json::from_str(&run(&["export", "FEAT-001", "--format", "json"])).unwrap();
    assert_eq!(
        exported["definition"]["requirements"][0]["tests"][0]["state"], "green",
        "the run itself moved the evidence"
    );
    // A second identical run has nothing new to say.
    let again = exec(&["capture"], Some(&payload));
    assert!(
        !String::from_utf8_lossy(&again.stderr).contains("recorded"),
        "already recorded at this revision: {}",
        String::from_utf8_lossy(&again.stderr)
    );

    // Call the work done, then find a defect in it: that is an escape, and nobody had to say so.
    run(&["move", "FEAT-001", "In Progress"]);
    run(&["move", "FEAT-001", "Completed"]);
    run(&[
        "feature",
        "add",
        "--title",
        "Cart empties on sign-out",
        "--milestone",
        "MS-001",
        "--kind",
        "defect",
    ]);
    let recorded = run(&[
        "defect",
        "FEAT-002",
        "--severity",
        "high",
        "--introduced-by",
        "FEAT-001",
        "--found-in",
        "production",
    ]);
    assert!(recorded.contains("escaped"), "{recorded}");

    let after = run(&["report"]);
    assert!(after.contains("completed: 1"), "{after}");
    assert!(after.contains("defects: 1   escaped: 1"), "{after}");
    assert!(
        after.contains("requirements proven by a green test: 1/1 (100%)"),
        "{after}"
    );
    // Cycle time comes from the transition history, so it exists at all only because moves are
    // recorded; the same board with no history reports no number rather than a guess.
    assert!(
        after.contains("cycle time: p50 "),
        "history drives cycle time: {after}"
    );

    // While the test exists in the project, the recorded green stands.
    std::fs::create_dir_all(work.join("src")).unwrap();
    let source = work.join("src").join("cart.rs");
    // Named `cart::retains_for_seven_days`: defined in its module's file, found by its kind and
    // never as a substring of another name (MNT-001).
    std::fs::write(&source, "fn retains_for_seven_days() {}\n").unwrap();
    let tracked = run(&["tests"]);
    assert!(tracked.contains("Vanished (0)\n"), "{tracked}");

    // Delete the test and the evidence goes with it: a green nobody can re-run is not evidence.
    std::fs::remove_file(&source).unwrap();
    let gone = run(&["tests"]);
    assert!(gone.contains("Vanished (1)\n"), "{gone}");
    assert!(gone.contains("`kanbanr tests --write`"), "{gone}");
    let rewritten = run(&["tests", "--write"]);
    assert!(
        rewritten.contains("returned 1 result(s) to planned"),
        "{rewritten}"
    );
    let exported: serde_json::Value =
        serde_json::from_str(&run(&["export", "FEAT-001", "--format", "json"])).unwrap();
    assert_eq!(
        exported["definition"]["requirements"][0]["tests"][0]["state"],
        "planned"
    );
    let unproven = run(&["report"]);
    assert!(
        unproven.contains("requirements proven by a green test: 0/1"),
        "{unproven}"
    );

    let _ = std::fs::remove_dir_all(&base);
}

/// The git guardrails end to end (FEAT-056), in a scratch repo: a commit with no reference is
/// refused, one naming something that does not exist is refused, the recorded escape passes, the
/// default branch is refused, and `kanbanr start` puts you where the rules expect you to be.
#[test]
fn cli_git_guardrails_in_a_scratch_repo() {
    let base = std::env::temp_dir().join(format!("kanbanr-scm-e2e-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let home = base.join("home");
    let work = base.join("code").join("shop");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(&work).unwrap();

    let git = |args: &[&str]| -> Output {
        Command::new("git")
            .args(args)
            .current_dir(&work)
            .env("HOME", &home)
            .env("GIT_AUTHOR_NAME", "T")
            .env("GIT_AUTHOR_EMAIL", "t@x")
            .env("GIT_COMMITTER_NAME", "T")
            .env("GIT_COMMITTER_EMAIL", "t@x")
            .output()
            .expect("run git")
    };
    let exec = |args: &[&str]| -> Output {
        Command::new(cli())
            .args(args)
            .current_dir(&work)
            .env("HOME", &home)
            .env_remove("CLAUDE_CONFIG_DIR")
            .env_remove("KANBANR_DATA_DIR")
            .env_remove("KANBANR_PROJECT")
            .stdin(std::process::Stdio::null())
            .output()
            .expect("run kanbanr CLI")
    };
    let run = |args: &[&str]| -> String {
        let o = exec(args);
        assert!(
            o.status.success(),
            "cmd {args:?} failed: {}",
            String::from_utf8_lossy(&o.stderr)
        );
        String::from_utf8_lossy(&o.stdout).to_string()
    };

    assert!(git(&["init", "--initial-branch=main"]).status.success());
    // An established repository: a fresh one's first commit is a separate case (FEAT-105).
    assert!(
        git(&[
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            "[no-ref] initial commit"
        ])
        .status
        .success()
    );
    run(&[
        "init",
        "shop",
        "--author",
        "A",
        "--email",
        "a@x",
        "--no-hooks",
    ]);
    // Setup's own commit lands first: until the marker is in HEAD, main takes no other message (FTR-059 R-5).
    std::fs::write(work.join("CLAUDE.md"), "# shop\n").unwrap();
    std::fs::write(work.join(".gitignore"), ".claude/settings.local.json\n").unwrap();
    assert!(
        git(&["add", ".kanbanr", "CLAUDE.md", ".gitignore"])
            .status
            .success()
    );
    assert!(
        git(&["commit", "-q", "-m", "[no-ref] initial setup"])
            .status
            .success()
    );
    run(&["milestone", "add", "--name", "M", "--code", "MS-001"]);
    run(&[
        "feature",
        "add",
        "--title",
        "Cart recovery",
        "--milestone",
        "MS-001",
    ]);

    // The message check is what the commit-msg hook runs.
    let msg = base.join("msg.txt");
    let check = |text: &str| -> Output {
        std::fs::write(&msg, text).unwrap();
        exec(&["git", "check-msg", msg.to_str().unwrap()])
    };
    let bare = check("feat: do a thing\n");
    assert!(
        !bare.status.success(),
        "a commit with no reference is refused"
    );
    assert!(
        String::from_utf8_lossy(&bare.stderr).contains("which item it serves"),
        "{}",
        String::from_utf8_lossy(&bare.stderr)
    );
    assert!(
        check("feat: do a thing\n\nRefs: kanbanr:FEAT-001\n")
            .status
            .success()
    );
    let unknown = check("feat: do a thing\n\nRefs: kanbanr:FEAT-999\n");
    assert!(!unknown.status.success());
    assert!(
        String::from_utf8_lossy(&unknown.stderr).contains("not an item on this board"),
        "{}",
        String::from_utf8_lossy(&unknown.stderr)
    );
    // A requirement that the item does not have is just as broken as a missing item.
    let bad_req = check("feat: x\n\nRefs: kanbanr:FEAT-001/R-9\n");
    assert!(!bad_req.status.success());
    assert!(
        String::from_utf8_lossy(&bad_req.stderr).contains("not a requirement"),
        "{}",
        String::from_utf8_lossy(&bad_req.stderr)
    );
    // Merges, and escapes that say why, pass. An escape with no reason does not.
    assert!(
        check("Merge branch 'feat/FEAT-001-cart'\n")
            .status
            .success()
    );
    assert!(
        check("chore: rotate a key\n\n[no-ref] incident response, item filed after\n")
            .status
            .success()
    );
    assert!(!check("chore: rotate a key\n\n[no-ref]\n").status.success());
    // Explaining the escape is not taking it: this commit has a reference and keeps it.
    assert!(
        check("docs: describe `[no-ref] <why>`\n\nRefs: kanbanr:FEAT-001\n")
            .status
            .success(),
        "a referenced commit that mentions the escape is still a referenced commit"
    );
    assert!(
        !check("docs: describe `[no-ref] <why>` in the guide\n")
            .status
            .success(),
        "...and mentioning it does not excuse having no reference"
    );

    // The branch check refuses the default branch, and `start` moves you off it.
    let on_main = exec(&["git", "check-branch"]);
    assert!(!on_main.status.success());
    assert!(
        String::from_utf8_lossy(&on_main.stderr).contains("default branch"),
        "{}",
        String::from_utf8_lossy(&on_main.stderr)
    );
    let started = run(&["start", "FEAT-001"]);
    assert!(started.contains("feat/FEAT-001-cart-recovery"), "{started}");
    assert!(
        exec(&["git", "check-branch"]).status.success(),
        "a branch that names an item is fine"
    );
    let status = run(&["git", "status"]);
    assert!(status.contains("item:    FEAT-001"), "{status}");

    // A branch that belongs to nothing is refused; a spike is allowed to exist.
    assert!(
        git(&["checkout", "-q", "-b", "random-work"])
            .status
            .success()
    );
    assert!(!exec(&["git", "check-branch"]).status.success());
    assert!(
        git(&["checkout", "-q", "-b", "spike/try-it"])
            .status
            .success()
    );
    assert!(exec(&["git", "check-branch"]).status.success());
    // ...but a spike cannot be finished: its output is a definition change, not merged code.
    let spike = exec(&["finish"]);
    assert!(!spike.status.success());
    assert!(
        String::from_utf8_lossy(&spike.stderr).contains("definition"),
        "{}",
        String::from_utf8_lossy(&spike.stderr)
    );

    // Installing hooks is idempotent and keeps a hook that was already there.
    let hooks = work.join(".git").join("hooks");
    std::fs::create_dir_all(&hooks).unwrap();
    std::fs::write(hooks.join("pre-commit"), "#!/bin/sh\nexit 0\n").unwrap();
    let refused = exec(&["git", "install-hooks"]);
    assert!(
        !refused.status.success(),
        "someone else's hook is not clobbered"
    );
    assert!(run(&["git", "install-hooks", "--force"]).contains("commit-msg"));
    assert!(hooks.join("pre-commit.pre-kanbanr").exists());
    assert!(run(&["git", "install-hooks"]).contains("installed"));
    // commit-msg, pre-commit and (FEAT-214) pre-push.
    assert!(run(&["git", "uninstall-hooks"]).contains("removed 3"));

    let _ = std::fs::remove_dir_all(&base);
}

/// A wave retrospective end to end (FEAT-054): the facts come out of the board, growth is
/// attributed only to what items record, and the written document keeps the narrative separate.
#[test]
fn cli_retro_reports_facts_and_writes_a_document() {
    let base = std::env::temp_dir().join(format!("kanbanr-retro-e2e-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let home = base.join("home");
    let work = base.join("code").join("shop");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(&work).unwrap();

    let run = |args: &[&str]| -> String {
        let o = Command::new(cli())
            .args(args)
            .current_dir(&work)
            .env("HOME", &home)
            .env_remove("CLAUDE_CONFIG_DIR")
            .env_remove("KANBANR_DATA_DIR")
            .env_remove("KANBANR_PROJECT")
            .stdin(std::process::Stdio::null())
            .output()
            .expect("run kanbanr CLI");
        assert!(
            o.status.success(),
            "cmd {args:?} failed: {}",
            String::from_utf8_lossy(&o.stderr)
        );
        String::from_utf8_lossy(&o.stdout).to_string()
    };

    run(&[
        "init",
        "shop",
        "--author",
        "A",
        "--email",
        "a@x",
        "--no-hooks",
    ]);
    run(&["milestone", "add", "--name", "Wave", "--code", "MS-001"]);
    run(&[
        "feature",
        "add",
        "--title",
        "The work",
        "--milestone",
        "MS-001",
    ]);
    run(&["move", "FEAT-001", "In Progress"]);
    // Three items join after the wave began, each for a different recorded reason.
    run(&[
        "feature",
        "add",
        "--title",
        "It breaks",
        "--milestone",
        "MS-001",
        "--kind",
        "defect",
    ]);
    run(&[
        "defect",
        "FEAT-002",
        "--introduced-by",
        "FEAT-001",
        "--found-in",
        "review",
    ]);
    run(&[
        "feature",
        "add",
        "--title",
        "Second half",
        "--milestone",
        "MS-001",
    ]);
    run(&["split-from", "FEAT-003", "FEAT-001"]);
    run(&[
        "feature",
        "add",
        "--title",
        "Something else",
        "--milestone",
        "MS-001",
    ]);

    let retro = run(&["retro", "MS-001"]);
    assert!(
        retro.contains("items: 4 (0 finished, 4 still open)"),
        "{retro}"
    );
    assert!(
        retro.contains("1 to begin with, 3 added (1 defect(s), 1 split, 1 unaccounted for)"),
        "{retro}"
    );
    assert!(
        retro.contains("caused by work in this same wave: FEAT-002 ← FEAT-001"),
        "{retro}"
    );
    assert!(
        retro.contains("cycle time: nothing finished with a recorded history"),
        "no invented number when nothing has finished: {retro}"
    );

    // Nothing is due while the wave is open; finishing every item makes it due.
    assert!(run(&["retro", "--due"]).contains("no retro is due"));
    for code in ["FEAT-001", "FEAT-002", "FEAT-003", "FEAT-004"] {
        if code != "FEAT-001" {
            run(&["move", code, "In Progress"]);
        }
        run(&["move", code, "Completed"]);
    }
    let due = run(&["retro", "--due"]);
    assert!(due.contains("MS-001 is finished and has no retro"), "{due}");

    // What the wave taught belongs in the wave's own write-up.
    run(&[
        "lesson",
        "add",
        "Record where an item came from while the wave runs, not afterwards",
        "--kind",
        "practice",
        "--from",
        "FEAT-003",
        "--evidence",
        "the unattributed item took longer to explain than to record",
    ]);
    let with_lesson = run(&["retro", "MS-001"]);
    assert!(
        with_lesson.contains("## What this wave taught"),
        "{with_lesson}"
    );
    assert!(
        with_lesson.contains("Record where an item came from"),
        "{with_lesson}"
    );

    let written = run(&["retro", "MS-001", "--write"]);
    assert!(written.contains("written to retros/MS-001-"), "{written}");
    let path = written
        .lines()
        .find_map(|l| l.strip_prefix("written to "))
        .unwrap()
        .trim()
        .to_string();
    let doc = run(&["doc", "show", &path]);
    assert!(doc.contains("## What the board recorded"), "{doc}");
    assert!(
        doc.contains("## What we make of it"),
        "the narrative has its own section, so a reader can tell them apart: {doc}"
    );
    assert!(doc.contains("cycle time: p50 "), "{doc}");
    assert!(doc.contains("## What this wave taught"), "{doc}");
    // The rows stay canonical; the document says so rather than pretending to be the record.
    assert!(doc.contains("Live state is `kanbanr lessons`"), "{doc}");
    // Written up, so no longer due.
    assert!(run(&["retro", "--due"]).contains("no retro is due"));

    let _ = std::fs::remove_dir_all(&base);
}

/// Lessons end to end (FEAT-055): recorded with where they came from, matched to the item about to
/// be worked on, affirmed when they hold, and retired — not deleted — when they turn out wrong.
#[test]
fn cli_lessons_are_captured_matched_and_can_be_contradicted() {
    let base = std::env::temp_dir().join(format!("kanbanr-lessons-e2e-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let home = base.join("home");
    let work = base.join("code").join("shop");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(&work).unwrap();

    let run = |args: &[&str]| -> String {
        let o = Command::new(cli())
            .args(args)
            .current_dir(&work)
            .env("HOME", &home)
            .env_remove("CLAUDE_CONFIG_DIR")
            .env_remove("KANBANR_DATA_DIR")
            .env_remove("KANBANR_PROJECT")
            .stdin(std::process::Stdio::null())
            .output()
            .expect("run kanbanr CLI");
        assert!(
            o.status.success(),
            "cmd {args:?} failed: {}",
            String::from_utf8_lossy(&o.stderr)
        );
        String::from_utf8_lossy(&o.stdout).to_string()
    };

    run(&[
        "init",
        "shop",
        "--author",
        "A",
        "--email",
        "a@x",
        "--no-hooks",
    ]);
    run(&["milestone", "add", "--name", "M", "--code", "MS-001"]);
    run(&[
        "feature",
        "add",
        "--title",
        "Mirror sync",
        "--milestone",
        "MS-001",
        "--labels",
        "mirror",
    ]);
    run(&[
        "feature",
        "add",
        "--title",
        "Docs pass",
        "--milestone",
        "MS-001",
        "--labels",
        "docs",
    ]);

    assert!(run(&["lessons"]).contains("nothing learned here yet"));
    let added = run(&[
        "lesson",
        "add",
        "Auto-sync re-pushes every linked issue on any write",
        "--kind",
        "pitfall",
        "--from",
        "FEAT-001",
        "--evidence",
        "it re-notified 40 issues during an unrelated task update",
        "--tags",
        "mirror",
    ]);
    assert!(added.contains("L-1"), "{added}");
    assert!(
        added.contains("60%"),
        "a new lesson is believed, not proven: {added}"
    );

    // Said again in different words: the same lesson, affirmed rather than duplicated.
    let again = run(&[
        "lesson",
        "add",
        "auto-sync RE-PUSHES every linked issue on any write!",
    ]);
    assert!(again.contains("L-1"), "{again}");
    assert!(again.contains("75%"), "repetition is evidence: {again}");
    assert_eq!(
        run(&["lessons"]).matches("L-").count(),
        1,
        "one lesson, not two"
    );

    // Matched to the work about to start, and not offered to unrelated work.
    let matched = run(&["lessons", "--for", "FEAT-001"]);
    assert!(matched.contains("Auto-sync re-pushes"), "{matched}");
    assert!(
        run(&["lessons", "--for", "FEAT-002"]).contains("nothing learned here yet"),
        "a docs item is not told about mirrors"
    );

    // Contradiction costs more than affirmation: one wipes out the gain and then some.
    let out = run(&[
        "lesson",
        "contradict",
        "L-1",
        "--note",
        "the re-push was a config error, not the sync",
    ]);
    assert!(
        out.contains("30%"),
        "75% affirmed, then contradicted: {out}"
    );
    assert!(
        !out.contains("retired"),
        "once is a doubt, not a refutation: {out}"
    );
    // Twice puts it below the threshold, and it stops being offered.
    let out = run(&[
        "lesson",
        "contradict",
        "L-1",
        "--note",
        "again, not the sync",
    ]);
    assert!(out.contains("retired"), "{out}");
    assert!(run(&["lessons"]).contains("nothing learned here yet"));
    // Kept as a record, not deleted: being wrong later is part of the history.
    let all = run(&["lessons", "--all"]);
    assert!(all.contains("L-1"), "{all}");

    let _ = std::fs::remove_dir_all(&base);
}

/// Traceability end to end (FEAT-057): down from a goal to its evidence, up from a line of code to
/// the reason it exists, decisions joining the graph as documents, and the trailer levels that
/// point at them being checked like any other reference.
#[test]
fn cli_trace_and_why_follow_the_chain_in_both_directions() {
    let base = std::env::temp_dir().join(format!("kanbanr-trace-e2e-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let home = base.join("home");
    let work = base.join("code").join("shop");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(&work).unwrap();

    let git = |args: &[&str]| -> Output {
        Command::new("git")
            .args(args)
            .current_dir(&work)
            .env("HOME", &home)
            .env("GIT_AUTHOR_NAME", "T")
            .env("GIT_AUTHOR_EMAIL", "t@x")
            .env("GIT_COMMITTER_NAME", "T")
            .env("GIT_COMMITTER_EMAIL", "t@x")
            .output()
            .expect("run git")
    };
    let exec = |args: &[&str]| -> Output {
        Command::new(cli())
            .args(args)
            .current_dir(&work)
            .env("HOME", &home)
            .env_remove("CLAUDE_CONFIG_DIR")
            .env_remove("KANBANR_DATA_DIR")
            .env_remove("KANBANR_PROJECT")
            // The person's terminal, not a Claude session, whatever runs the tests (FTR-028).
            .env_remove("CLAUDECODE")
            .stdin(std::process::Stdio::null())
            .output()
            .expect("run kanbanr CLI")
    };
    let run = |args: &[&str]| -> String {
        let o = exec(args);
        assert!(
            o.status.success(),
            "cmd {args:?} failed: {}",
            String::from_utf8_lossy(&o.stderr)
        );
        String::from_utf8_lossy(&o.stdout).to_string()
    };

    assert!(git(&["init", "--initial-branch=main"]).status.success());
    // An established repository: a fresh one's first commit is a separate case (FEAT-105).
    assert!(
        git(&[
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            "[no-ref] initial commit"
        ])
        .status
        .success()
    );
    // `kanbanr commit` runs the real git, which needs an identity in this scratch repo.
    assert!(git(&["config", "user.name", "T"]).status.success());
    assert!(git(&["config", "user.email", "t@x"]).status.success());
    run(&[
        "init",
        "shop",
        "--author",
        "A",
        "--email",
        "a@x",
        "--no-hooks",
    ]);
    // The trace is the subject here, not the method (FEAT-193).
    run(&["config", "method", "--off"]);
    run(&["milestone", "add", "--name", "M", "--code", "MS-001"]);
    let charter = base.join("charter.yaml");
    std::fs::write(
        &charter,
        "purpose: A cart that survives a closed tab\ngoals:\n  - id: G-1\n    statement: A returning shopper resumes where they left off\n",
    )
    .unwrap();
    run(&["charter", "set", "--file", charter.to_str().unwrap()]);
    run(&[
        "feature",
        "add",
        "--title",
        "Cart recovery",
        "--milestone",
        "MS-001",
    ]);
    let def = base.join("def.yaml");
    std::fs::write(
        &def,
        "statement: Keep a cart for 7 days\ngoals: [G-1]\n\
         requirements:\n  - kind: functional\n    text: \"WHEN a cart is abandoned, THE SYSTEM SHALL retain it for 7 days.\"\n\
         \x20   tests:\n      - name: cart::retains\n        kind: unit\n        state: planned\n",
    )
    .unwrap();
    run(&[
        "feature",
        "define",
        "FEAT-001",
        "--file",
        def.to_str().unwrap(),
    ]);

    // Downward: the chain, and the gap in it.
    let down = run(&["trace", "G-1"]);
    assert!(down.contains("FEAT-001"), "{down}");
    assert!(down.contains("cart::retains"), "{down}");
    assert!(
        down.contains("R-1 has tests but none is green"),
        "the gap is the output: {down}"
    );

    // A decision joins the graph as a document, and shows up against the item it affects.
    let adr = run(&[
        "adr",
        "new",
        "Store carts server-side",
        "--affects",
        "FEAT-001",
        "--status",
        "accepted",
        "--zachman",
        "How",
    ]);
    assert!(adr.contains("ADR-0001"), "{adr}");
    let listed = run(&["adr", "list", "--for", "FEAT-001"]);
    assert!(listed.contains("Store carts server-side"), "{listed}");
    assert!(
        listed.contains("unwritten: Context"),
        "a scaffold is not a written decision: {listed}"
    );
    assert!(run(&["trace", "FEAT-001"]).contains("ADR-0001"));

    // Upward: a line of code, through the commit that wrote it, to the reason it exists.
    std::fs::create_dir_all(work.join("src")).unwrap();
    std::fs::write(
        work.join("src").join("cart.rs"),
        "// Carts outlive the tab that made them (FEAT-001 R-1).\nfn retain() {}\n",
    )
    .unwrap();
    // The gate is real: starting requires the definition to have been agreed.
    let refused = exec(&["start", "FEAT-001"]);
    assert!(!refused.status.success(), "unapproved work does not start");
    run(&["approve", "FEAT-001"]);
    run(&["start", "FEAT-001"]);
    assert!(git(&["add", "-A"]).status.success());
    run(&[
        "commit",
        "-m",
        "feat(cart): keep the cart for a week",
        "--ref",
        "R-1",
    ]);

    // A doc that names the item in its text is an edge too (FEAT-181), followed both ways.
    run(&[
        "doc",
        "add",
        "design/cart.md",
        "--content",
        "# Cart\n\nHow FEAT-001 keeps a cart.\n",
    ]);
    let doc = run(&["trace", "design/cart.md"]);
    assert!(doc.contains("FEAT-001"), "{doc}");

    let why = run(&["why", "src/cart.rs:2"]);
    assert!(why.contains("Documented in: design/cart.md"), "{why}");
    assert!(why.contains("FEAT-001/R-1"), "{why}");
    assert!(
        why.contains("THE SYSTEM SHALL retain it for 7 days"),
        "{why}"
    );
    assert!(why.contains("G-1"), "{why}");
    assert!(why.contains("A cart that survives a closed tab"), "{why}");
    // The annotation is preferred over blame, and is what survives a refactor.
    assert!(why.contains("from the annotation on the code"), "{why}");

    // A line nobody claimed says so, rather than borrowing the file's other references.
    std::fs::write(work.join("src").join("stray.rs"), "fn nobody_asked() {}\n").unwrap();
    assert!(git(&["add", "-A"]).status.success());
    assert!(
        git(&["commit", "-q", "-m", "[no-ref] a stray line"])
            .status
            .success()
    );
    let orphan = run(&["why", "src/stray.rs:1"]);
    assert!(orphan.contains("carries no reference"), "{orphan}");

    // The new trailer levels are checked like any other reference.
    let msg = base.join("msg.txt");
    let check = |text: &str| -> Output {
        std::fs::write(&msg, text).unwrap();
        exec(&["git", "check-msg", msg.to_str().unwrap()])
    };
    assert!(
        check("docs: write it up\n\nRefs: kanbanr:FEAT-001\nADR: ADR-0001\n")
            .status
            .success()
    );
    let bad_adr = check("docs: x\n\nRefs: kanbanr:FEAT-001\nADR: ADR-0404\n");
    assert!(!bad_adr.status.success());
    assert!(
        String::from_utf8_lossy(&bad_adr.stderr).contains("ADR-0404 is not a decision"),
        "{}",
        String::from_utf8_lossy(&bad_adr.stderr)
    );
    let bad_doc = check("docs: x\n\nRefs: kanbanr:FEAT-001\nDocs: design/nope.md\n");
    assert!(!bad_doc.status.success());
    assert!(
        String::from_utf8_lossy(&bad_doc.stderr).contains("design/nope.md is not a document"),
        "{}",
        String::from_utf8_lossy(&bad_doc.stderr)
    );

    // Superseding names what was resting on the old decision.
    run(&[
        "adr",
        "new",
        "Keep carts in the browser",
        "--affects",
        "FEAT-001",
        "--status",
        "accepted",
    ]);
    let out = run(&["adr", "supersede", "ADR-0002", "--replaces", "ADR-0001"]);
    assert!(out.contains("now stand on an overturned decision"), "{out}");
    assert!(out.contains("FEAT-001"), "{out}");
    let history = run(&["adr", "history", "ADR-0002"]);
    assert!(
        history.contains("ADR-0001") && history.contains("ADR-0002"),
        "{history}"
    );
    assert!(
        run(&["trace", "FEAT-001"]).contains("ADR-0001 has been superseded"),
        "work resting on an overturned decision is a gap"
    );

    // FEAT-153: the user's verdict on a proposed decision, from the CLI, on the record — and in
    // the project's activity like every other write.
    run(&["adr", "new", "Cache carts on the server"]);
    let refused = exec(&["adr", "accept", "ADR-0003"]);
    assert!(
        !refused.status.success(),
        "a scaffold has unanswered sections"
    );
    assert!(
        String::from_utf8_lossy(&refused.stderr).contains("Consequences"),
        "{}",
        String::from_utf8_lossy(&refused.stderr)
    );
    let out = run(&[
        "adr",
        "reject",
        "ADR-0003",
        "--reason",
        "the browser is enough",
    ]);
    assert!(out.contains("ADR-0003 rejected by A"), "{out}");
    assert!(run(&["adr", "list"]).contains("rejected"));
    let activity = run(&["activity"]);
    assert!(activity.contains("reject decision ADR-0003"), "{activity}");

    let _ = std::fs::remove_dir_all(&base);
}

/// The board governing the agent, end to end (FEAT-065): the generated CLAUDE.md block refreshes
/// without touching what the author wrote, the hooks register for this project rather than the
/// machine, and the docs guard denies a loose note while letting a deliverable through.
#[test]
fn cli_claude_sync_and_the_docs_guard() {
    let base = std::env::temp_dir().join(format!("kanbanr-claude-e2e-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let home = base.join("home");
    let work = base.join("code").join("shop");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(&work).unwrap();

    let exec = |args: &[&str], stdin: Option<&str>| -> Output {
        let mut cmd = Command::new(cli());
        cmd.args(args)
            .current_dir(&work)
            .env("HOME", &home)
            .env_remove("CLAUDE_CONFIG_DIR")
            .env_remove("KANBANR_DATA_DIR")
            .env_remove("KANBANR_PROJECT");
        match stdin {
            None => {
                cmd.stdin(std::process::Stdio::null());
                cmd.output().expect("run kanbanr CLI")
            }
            Some(text) => {
                use std::io::Write;
                cmd.stdin(std::process::Stdio::piped())
                    .stdout(std::process::Stdio::piped())
                    .stderr(std::process::Stdio::piped());
                let mut child = cmd.spawn().expect("spawn kanbanr CLI");
                child
                    .stdin
                    .as_mut()
                    .unwrap()
                    .write_all(text.as_bytes())
                    .unwrap();
                child.wait_with_output().expect("run kanbanr CLI")
            }
        }
    };
    let run = |args: &[&str]| -> String {
        let o = exec(args, None);
        assert!(
            o.status.success(),
            "cmd {args:?} failed: {}",
            String::from_utf8_lossy(&o.stderr)
        );
        String::from_utf8_lossy(&o.stdout).to_string()
    };

    // The skill is installed once per machine; a project's settings point at these scripts.
    let scripts = home.join(".claude/skills/kanbanr/hooks");
    std::fs::create_dir_all(&scripts).unwrap();
    for name in ["session-start", "stop-check", "session-summary"] {
        for ext in ["sh", "ps1"] {
            std::fs::write(scripts.join(format!("{name}.{ext}")), "#!/bin/sh\nexit 0\n").unwrap();
        }
    }

    run(&[
        "init",
        "shop",
        "--author",
        "A",
        "--email",
        "a@x",
        "--no-hooks",
    ]);

    // No charter: nothing to put in front of anyone, and it says so rather than writing a husk.
    let refused = exec(&["claude", "sync"], None);
    assert!(!refused.status.success());
    assert!(
        String::from_utf8_lossy(&refused.stderr).contains("no charter"),
        "{}",
        String::from_utf8_lossy(&refused.stderr)
    );

    let charter = base.join("charter.yaml");
    std::fs::write(
        &charter,
        "purpose: A cart that survives a closed tab\n\
         goals:\n  - id: G-1\n    statement: A returning shopper resumes\n\
         non_goals:\n  - A checkout redesign\n\
         constraints:\n  - One developer, one machine\n",
    )
    .unwrap();
    run(&["charter", "set", "--file", charter.to_str().unwrap()]);

    // The author's own instructions come first and survive; the block is appended.
    let claude_md = work.join("CLAUDE.md");
    std::fs::write(&claude_md, "# shop\n\nRun the linter before committing.\n").unwrap();
    let out = run(&["claude", "sync"]);
    assert!(out.contains("CLAUDE.md"), "{out}");
    let written = std::fs::read_to_string(&claude_md).unwrap();
    assert!(written.starts_with("# shop"), "{written}");
    assert!(written.contains("Run the linter before committing."));
    assert!(written.contains("A cart that survives a closed tab"));
    assert!(written.contains("`G-1` A returning shopper resumes"));
    assert!(
        written.contains("A checkout redesign"),
        "non-goals are the point"
    );
    assert!(written.contains("One developer, one machine"));
    // Running it again changes nothing.
    assert!(run(&["claude", "sync"]).contains("already current"));

    // A changed charter refreshes the block in place, leaving one copy and the author's text.
    std::fs::write(
        &charter,
        "purpose: A cart that survives a closed tab\n\
         goals:\n  - id: G-1\n    statement: A returning shopper resumes in one click\n",
    )
    .unwrap();
    run(&["charter", "set", "--file", charter.to_str().unwrap()]);
    run(&["claude", "sync"]);
    let refreshed = std::fs::read_to_string(&claude_md).unwrap();
    assert!(refreshed.contains("resumes in one click"), "{refreshed}");
    assert!(
        !refreshed.contains("A returning shopper resumes\n"),
        "the stale copy is gone"
    );
    assert!(refreshed.contains("Run the linter before committing."));
    assert_eq!(
        refreshed.matches("kanbanr:begin").count(),
        1,
        "exactly one block"
    );

    // Hooks register for THIS project, not the machine.
    let installed = run(&["hooks", "install"]);
    // Named the platform's way: `.claude\settings.json` on Windows.
    let settings_shown = Path::new(".claude").join("settings.json");
    assert!(
        // path-compare: ok, a relative path, joined the platform's way
        installed.contains(&*settings_shown.to_string_lossy()),
        "{installed}"
    );
    assert!(
        !installed.contains(r"\\?\"),
        "no verbatim prefix: {installed}"
    );
    assert!(
        work.join(".claude").join("settings.json").exists(),
        "the project's settings file is the one that was written"
    );
    assert!(
        !home.join(".claude").join("settings.json").exists(),
        "nothing was written to the machine's settings"
    );

    // The docs guard: a loose note goes to the board, a deliverable does not.
    let guard = |path: &str| -> String {
        let payload = serde_json::json!({
            "tool_name": "Write",
            "tool_input": {"file_path": work.join(path).to_string_lossy()},
        })
        .to_string();
        let o = exec(&["claude", "guard"], Some(&payload));
        assert!(o.status.success(), "the guard must never fail a write");
        String::from_utf8_lossy(&o.stdout).to_string()
    };
    let denied = guard("RETROSPECTIVE-NOTES.md");
    assert!(
        denied.contains("\"permissionDecision\":\"deny\""),
        "{denied}"
    );
    assert!(denied.contains("kanbanr doc add"), "{denied}");
    for allowed in [
        "README.md",
        "CHANGELOG.md",
        "docs/USER_GUIDE.md",
        "src/cart.rs",
    ] {
        assert!(
            guard(allowed).trim().is_empty(),
            "{allowed} is a deliverable and must pass silently"
        );
    }

    let _ = std::fs::remove_dir_all(&base);
}

/// The event log belongs in the commit that caused it (FEAT-059). Eventing used to run entirely
/// after the commit, so a session's last events stayed uncommitted until some later write swept
/// them up — and the board repo was dirty after every session's final operation.
#[test]
fn cli_event_log_is_committed_with_the_change() {
    let base = std::env::temp_dir().join(format!("kanbanr-events-e2e-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let home = base.join("home");
    let work = base.join("code").join("shop");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(&work).unwrap();

    let run = |args: &[&str]| -> String {
        let o = Command::new(cli())
            .args(args)
            .current_dir(&work)
            .env("HOME", &home)
            .env_remove("CLAUDE_CONFIG_DIR")
            .env_remove("KANBANR_DATA_DIR")
            .env_remove("KANBANR_PROJECT")
            .stdin(std::process::Stdio::null())
            .output()
            .expect("run kanbanr CLI");
        assert!(
            o.status.success(),
            "cmd {args:?} failed: {}",
            String::from_utf8_lossy(&o.stderr)
        );
        String::from_utf8_lossy(&o.stdout).to_string()
    };

    run(&[
        "init",
        "shop",
        "--author",
        "A",
        "--email",
        "a@x",
        "--no-hooks",
    ]);
    let board = run(&["where"]).trim().to_string();
    run(&["milestone", "add", "--name", "M", "--code", "MS-001"]);
    run(&["feature", "add", "--title", "Cart", "--milestone", "MS-001"]);
    // A status move is the op that produces an event.
    run(&["move", "FEAT-001", "In Progress"]);

    let git = |args: &[&str]| -> String {
        let o = Command::new("git")
            .args(args)
            .current_dir(&board)
            .output()
            .expect("run git");
        String::from_utf8_lossy(&o.stdout).to_string()
    };

    // The whole point: nothing is left over for the next write to sweep up.
    assert_eq!(
        git(&["status", "--porcelain"]).trim(),
        "",
        "the board repo is clean after the last write"
    );
    // And the event landed in the commit for that very move, not a later one.
    let files = git(&["show", "--name-only", "--format=", "HEAD"]);
    assert!(
        files.contains("projects/shop/events/"),
        "the event log is part of the commit that caused it: {files}"
    );
    // One file per day (FEAT-066), so read whichever day the write landed on.
    let events: String =
        std::fs::read_dir(std::path::Path::new(&board).join("projects/shop/events"))
            .unwrap()
            .flatten()
            .map(|e| std::fs::read_to_string(e.path()).unwrap_or_default())
            .collect();
    assert!(events.contains("FEAT-001"), "{events}");

    let _ = std::fs::remove_dir_all(&base);
}

/// The bar applied without a board (FEAT-052): a contributor has no board access, so their
/// definition travels with the pull request and CI checks it on its own. Same rules, no project.
#[test]
fn cli_check_file_holds_a_contribution_to_the_same_bar() {
    let base = std::env::temp_dir().join(format!("kanbanr-checkfile-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(&base).unwrap();

    // Deliberately NOT a kanbanr project: no board, no marker, no data dir.
    let check = |body: &str| -> Output {
        let file = base.join("definition.yaml");
        std::fs::write(&file, body).unwrap();
        Command::new(cli())
            .args(["check", "--file", file.to_str().unwrap()])
            .current_dir(&base)
            .env("HOME", base.join("home"))
            .env_remove("KANBANR_DATA_DIR")
            .env_remove("KANBANR_PROJECT")
            .stdin(std::process::Stdio::null())
            .output()
            .expect("run kanbanr CLI")
    };

    let good = "\
statement: Keep a cart for 7 days so a returning shopper resumes
zachman:
  what: cart persistence
  how: server-side, keyed by session
  where: the checkout service
  when: on every cart mutation
  who: returning shoppers
  why: carts vanish overnight and the sale is lost
requirements:
  - kind: functional
    text: \"WHEN a cart is abandoned, THE SYSTEM SHALL retain it for 7 days.\"
    tests:
      - name: cart::retains_for_seven_days
        kind: unit
        state: green
";
    let out = check(good);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stdout)
    );
    assert!(
        String::from_utf8_lossy(&out.stdout).contains("meets the bar"),
        "{}",
        String::from_utf8_lossy(&out.stdout)
    );

    // The failures a reviewer would otherwise have to catch by reading.
    let bad = "\
statement: \"\"
requirements:
  - kind: nfr
    text: It should be fast.
    iso25010: [Speediness]
";
    let out = check(bad);
    assert!(
        !out.status.success(),
        "a non-zero exit is what makes this useful in CI"
    );
    let shown = String::from_utf8_lossy(&out.stdout);
    assert!(shown.contains("[MISSING: statement]"), "{shown}");
    assert!(shown.contains("not in EARS form"), "{shown}");
    assert!(shown.contains("has no test"), "{shown}");
    assert!(
        shown.contains("not an ISO/IEC 25010 characteristic"),
        "{shown}"
    );
    assert!(shown.contains("no scenario"), "{shown}");

    // A green test is the requirement: intent alone does not pass.
    let planned = good.replace("state: green", "state: planned");
    let out = check(&planned);
    assert!(!out.status.success());
    assert!(
        String::from_utf8_lossy(&out.stdout).contains("none is green"),
        "{}",
        String::from_utf8_lossy(&out.stdout)
    );

    let _ = std::fs::remove_dir_all(&base);
}

/// FEAT-085: `kanbanr init` overwrote an existing `.kanbanr` marker without a word, repointing a
/// folder from its real board to an empty one. The board survived on disk and the tool simply
/// stopped being able to find it — reported, as ever, as "nothing here". It happened to this
/// repository, and nothing was lost only because FEAT-073 had made the marker a tracked file.
///
/// The property under test is the one that matters: init does not repoint a folder that already
/// names a board. Asserted against the real binary, because the defect was the call site writing
/// unconditionally, not a helper returning the wrong answer.
#[test]
fn init_refuses_to_repoint_a_folder_that_already_has_a_board() {
    let base = std::env::temp_dir().join(format!("kanbanr-repoint-{}", std::process::id()));
    let home = base.join("home");
    let work = base.join("work");
    let first = base.join("first-board");
    let second = base.join("second-board");
    for d in [&home, &work] {
        std::fs::create_dir_all(d).unwrap();
    }

    let run = |args: &[&str]| -> Output {
        Command::new(cli())
            .args(args)
            .current_dir(&work)
            .env("HOME", &home)
            .env_remove("KANBANR_DATA_DIR")
            .env_remove("KANBANR_PROJECT")
            .env_remove("KANBANR_SERVER_URL")
            .output()
            .expect("run cli")
    };

    let init = |name: &str, dir: &std::path::Path, extra: &[&str]| -> Output {
        let mut args = vec![
            "init",
            name,
            "--data-dir",
            dir.to_str().unwrap(),
            "--no-hooks",
            "--author",
            "CI",
            "--email",
            "ci@kanbanr.local",
        ];
        args.extend_from_slice(extra);
        run(&args)
    };

    // A folder with a board.
    assert!(init("alpha", &first, &[]).status.success(), "first init");
    let marker = work.join(".kanbanr");
    let original = std::fs::read_to_string(&marker).unwrap();
    assert!(original.contains("alpha"), "marker: {original}");

    // R-1: initialising a DIFFERENT board here is refused, and says what both pointers are.
    let out = init("beta", &second, &[]);
    assert!(
        !out.status.success(),
        "init must refuse to repoint: {}",
        String::from_utf8_lossy(&out.stdout)
    );
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("already names a board"), "unhelpful: {err}");
    assert!(
        err.contains("alpha"),
        "must name the current pointer: {err}"
    );
    assert!(err.contains("beta"), "must name the proposed one: {err}");
    assert!(
        err.contains("--force"),
        "a refusal must name the way through: {err}"
    );
    assert_eq!(
        std::fs::read_to_string(&marker).unwrap(),
        original,
        "the marker must be byte-identical after a refusal"
    );

    // R-2: re-running the SAME init is idempotent, not an error.
    assert!(
        init("alpha", &first, &[]).status.success(),
        "re-initialising the same board must still work"
    );
    assert_eq!(std::fs::read_to_string(&marker).unwrap(), original);

    // R-3: --force repoints, and says what it replaced rather than leaving it to be inferred.
    let out = init("beta", &second, &["--force"]);
    assert!(out.status.success(), "--force must repoint");
    let said = String::from_utf8_lossy(&out.stdout);
    assert!(
        said.contains("replaced") && said.contains("alpha"),
        "--force must report what it replaced: {said}"
    );
    assert!(std::fs::read_to_string(&marker).unwrap().contains("beta"));
}

/// FEAT-105 R-2/R-3: a repository with no commits. `git init` made `master`; the rules must call
/// that the default (not an assumed `main`), let the root commit land there, and have `start`
/// refuse to branch from nothing — then behave exactly as usual once the first commit exists.
#[test]
fn cli_the_first_commit_of_a_new_repo_is_allowed() {
    let base = std::env::temp_dir().join(format!("kanbanr-unborn-e2e-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let home = base.join("home");
    let work = base.join("code").join("fresh");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(&work).unwrap();

    let git = |args: &[&str]| -> Output {
        Command::new("git")
            .args(args)
            .current_dir(&work)
            .env("HOME", &home)
            .env("GIT_AUTHOR_NAME", "T")
            .env("GIT_AUTHOR_EMAIL", "t@x")
            .env("GIT_COMMITTER_NAME", "T")
            .env("GIT_COMMITTER_EMAIL", "t@x")
            .output()
            .expect("run git")
    };
    let exec = |args: &[&str]| -> Output {
        Command::new(cli())
            .args(args)
            .current_dir(&work)
            .env("HOME", &home)
            .env_remove("CLAUDE_CONFIG_DIR")
            .env_remove("KANBANR_DATA_DIR")
            .env_remove("KANBANR_PROJECT")
            .stdin(std::process::Stdio::null())
            .output()
            .expect("run kanbanr CLI")
    };
    let run = |args: &[&str]| -> String {
        let o = exec(args);
        assert!(
            o.status.success(),
            "cmd {args:?} failed: {}",
            String::from_utf8_lossy(&o.stderr)
        );
        String::from_utf8_lossy(&o.stdout).to_string()
    };

    assert!(git(&["init", "--initial-branch=master"]).status.success());
    run(&[
        "init",
        "fresh",
        "--author",
        "A",
        "--email",
        "a@x",
        "--no-hooks",
    ]);
    run(&["milestone", "add", "--name", "M", "--code", "MS-001"]);
    run(&[
        "feature",
        "add",
        "--title",
        "First",
        "--milestone",
        "MS-001",
    ]);

    let status = run(&["git", "status"]);
    assert!(status.contains("default: master"), "{status}");

    // R-3: nothing to branch from yet, so start says what to do instead of making an orphan.
    let early = exec(&["start", "FEAT-001", "--unapproved", "test"]);
    assert!(!early.status.success());
    let why = String::from_utf8_lossy(&early.stderr);
    assert!(
        why.contains("no commits yet") && why.contains("master"),
        "{why}"
    );

    // R-2: the root commit may land on the default branch.
    assert!(exec(&["git", "check-branch"]).status.success());
    assert!(
        git(&[
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            "[no-ref] initial commit"
        ])
        .status
        .success()
    );

    // With a commit in place the ordinary rules are back: the default branch is refused again,
    // and start branches from it.
    assert!(!exec(&["git", "check-branch"]).status.success());
    let started = run(&["start", "FEAT-001", "--unapproved", "test"]);
    assert!(started.contains("from master"), "{started}");
    let _ = std::fs::remove_dir_all(&base);
}

/// DEF-067 R-1, R-2, R-3: the walkthrough's case end to end. Setup in a repository that already
/// has a commit, with the git model on: the guard, pre-commit and commit-msg all take setup's one
/// `[no-ref]` commit of the marker, CLAUDE.md and .gitignore on the default branch; anything else
/// staged is refused with the hint; once the marker is in HEAD, main is refused as before.
// time-budget: no, the time is printed, not asserted
#[test]
fn setup_commits_its_marker_in_a_repository_with_history() {
    let base = std::env::temp_dir().join(format!("kanbanr-setup-e2e-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let home = base.join("home");
    let work = base.join("code").join("app");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(&work).unwrap();

    let git = |args: &[&str]| -> Output {
        Command::new("git")
            .args(args)
            .current_dir(&work)
            .env("HOME", &home)
            .env("GIT_AUTHOR_NAME", "T")
            .env("GIT_AUTHOR_EMAIL", "t@x")
            .env("GIT_COMMITTER_NAME", "T")
            .env("GIT_COMMITTER_EMAIL", "t@x")
            .output()
            .expect("run git")
    };
    let exec = |args: &[&str]| -> Output {
        Command::new(cli())
            .args(args)
            .current_dir(&work)
            .env("HOME", &home)
            .env_remove("CLAUDE_CONFIG_DIR")
            .env_remove("KANBANR_DATA_DIR")
            .env_remove("KANBANR_PROJECT")
            .stdin(std::process::Stdio::null())
            .output()
            .expect("run kanbanr CLI")
    };
    let run = |args: &[&str]| -> String {
        let o = exec(args);
        assert!(
            o.status.success(),
            "cmd {args:?} failed: {}",
            String::from_utf8_lossy(&o.stderr)
        );
        String::from_utf8_lossy(&o.stdout).to_string()
    };
    // The Claude Code guard, as the coordinator: the payload's cwd and the process's are the repo.
    let guard = |command: &str| -> String {
        let mut c = Command::new(cli());
        c.args(["git", "guard"])
            .current_dir(&work)
            .env("HOME", &home)
            .env_remove("CLAUDE_CONFIG_DIR")
            .env_remove("KANBANR_DATA_DIR")
            .env_remove("KANBANR_PROJECT")
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped());
        let mut child = c.spawn().unwrap();
        use std::io::Write as _;
        child
            .stdin
            .take()
            .unwrap()
            .write_all(
                serde_json::json!({"tool_input": {"command": command}, "cwd": work})
                    .to_string()
                    .as_bytes(),
            )
            .unwrap();
        String::from_utf8(child.wait_with_output().unwrap().stdout).unwrap()
    };
    let msg = base.join("msg.txt");
    let check_msg = |text: &str| -> Output {
        std::fs::write(&msg, text).unwrap();
        exec(&["git", "check-msg", msg.to_str().unwrap()])
    };

    // A project with history before kanbanr came.
    assert!(
        git(&["init", "-q", "--initial-branch=main"])
            .status
            .success()
    );
    assert!(
        git(&["commit", "-q", "--allow-empty", "-m", "the project"])
            .status
            .success()
    );
    run(&[
        "init",
        "app",
        "--author",
        "A",
        "--email",
        "a@x",
        "--no-hooks",
    ]);
    // L-41: the board is this test's own, beside the scratch repository, before any write to it.
    let board = kanbanr_core::project::normalize(&base.join("code").join("app.kanbanr"));
    // path-compare: ok, the product prints the path it was given, from the same unresolved root
    assert_eq!(run(&["where"]).trim(), board.display().to_string());
    run(&["config", "workflow", "--preset", "togaf"]);
    run(&["config", "cadence", "--sprints", "on", "--releases", "on"]);
    let model = run(&["git", "model"]);
    assert!(model.contains("automation: on"), "{model}");
    std::fs::write(work.join("CLAUDE.md"), "# app\n").unwrap();
    std::fs::write(work.join(".gitignore"), ".claude/settings.local.json\n").unwrap();

    // R-1: the guard lets setup's commit through.
    let setup =
        "git add .kanbanr CLAUDE.md .gitignore && git commit -q -m \"[no-ref] initial setup\"";
    let said = guard(setup);
    assert!(!said.contains("deny"), "{said}");

    // R-2: with anything else staged, pre-commit refuses and says what setup's commit takes.
    std::fs::create_dir_all(work.join("src")).unwrap();
    std::fs::write(work.join("src/x.txt"), "x\n").unwrap();
    assert!(
        git(&["add", ".kanbanr", "CLAUDE.md", ".gitignore", "src/x.txt"])
            .status
            .success()
    );
    let extra = exec(&["git", "check-branch"]);
    assert!(!extra.status.success());
    let why = String::from_utf8_lossy(&extra.stderr);
    assert!(why.contains("Setup's own first commit"), "{why}");
    assert!(git(&["reset", "-q", "--", "src/x.txt"]).status.success());

    // R-1: the three files alone pass pre-commit and commit-msg, and the commit lands on main.
    let started = std::time::Instant::now();
    let branch = exec(&["git", "check-branch"]);
    eprintln!("check-branch took {:?}", started.elapsed());
    assert!(
        branch.status.success(),
        "{}",
        String::from_utf8_lossy(&branch.stderr)
    );
    let noted = check_msg("[no-ref] initial setup\n");
    assert!(
        noted.status.success(),
        "{}",
        String::from_utf8_lossy(&noted.stderr)
    );
    assert!(
        git(&["commit", "-q", "-m", "[no-ref] initial setup"])
            .status
            .success()
    );
    assert!(git(&["cat-file", "-e", "HEAD:.kanbanr"]).status.success());

    // R-3: the marker is in HEAD, so main takes no other `[no-ref]` commit.
    std::fs::write(work.join("CLAUDE.md"), "# app, again\n").unwrap();
    assert!(git(&["add", "CLAUDE.md"]).status.success());
    let again = exec(&["git", "check-branch"]);
    assert!(!again.status.success());
    let why = String::from_utf8_lossy(&again.stderr);
    assert!(!why.contains("Setup's own first commit"), "{why}");
    let said = guard("git commit -q -m \"[no-ref] more setup\"");
    assert!(said.contains("deny"), "{said}");
    let _ = std::fs::remove_dir_all(&base);
}

/// DEF-083 R-1, R-2: the walkthrough's case end to end. The charter is agreed after setup's
/// commit, with the git model on, and `claude sync` rewrites CLAUDE.md's block on main: the
/// guard, pre-commit and commit-msg take one `[no-ref]` commit of CLAUDE.md alone, which leaves
/// the checkout clean for Promote to main; another path staged, or a change outside the markers,
/// is refused as before.
// time-budget: no, the time is printed, not asserted
#[test]
fn the_charter_agreed_after_setup_commits_its_block_on_main() {
    let base = std::env::temp_dir().join(format!("kanbanr-block-e2e-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let home = base.join("home");
    let work = base.join("code").join("app");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(&work).unwrap();

    let git = |args: &[&str]| -> Output {
        Command::new("git")
            .args(args)
            .current_dir(&work)
            .env("HOME", &home)
            .env("GIT_AUTHOR_NAME", "T")
            .env("GIT_AUTHOR_EMAIL", "t@x")
            .env("GIT_COMMITTER_NAME", "T")
            .env("GIT_COMMITTER_EMAIL", "t@x")
            .output()
            .expect("run git")
    };
    let exec = |args: &[&str]| -> Output {
        Command::new(cli())
            .args(args)
            .current_dir(&work)
            .env("HOME", &home)
            .env_remove("CLAUDE_CONFIG_DIR")
            .env_remove("KANBANR_DATA_DIR")
            .env_remove("KANBANR_PROJECT")
            .stdin(std::process::Stdio::null())
            .output()
            .expect("run kanbanr CLI")
    };
    let run = |args: &[&str]| -> String {
        let o = exec(args);
        assert!(
            o.status.success(),
            "cmd {args:?} failed: {}",
            String::from_utf8_lossy(&o.stderr)
        );
        String::from_utf8_lossy(&o.stdout).to_string()
    };
    // The Claude Code guard, as the coordinator: the payload's cwd and the process's are the repo.
    let guard = |command: &str| -> String {
        let mut c = Command::new(cli());
        c.args(["git", "guard"])
            .current_dir(&work)
            .env("HOME", &home)
            .env_remove("CLAUDE_CONFIG_DIR")
            .env_remove("KANBANR_DATA_DIR")
            .env_remove("KANBANR_PROJECT")
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped());
        let mut child = c.spawn().unwrap();
        use std::io::Write as _;
        child
            .stdin
            .take()
            .unwrap()
            .write_all(
                serde_json::json!({"tool_input": {"command": command}, "cwd": work})
                    .to_string()
                    .as_bytes(),
            )
            .unwrap();
        String::from_utf8(child.wait_with_output().unwrap().stdout).unwrap()
    };
    let msg = base.join("msg.txt");
    let check_msg = |text: &str| -> Output {
        std::fs::write(&msg, text).unwrap();
        exec(&["git", "check-msg", msg.to_str().unwrap()])
    };
    let porcelain = |args: &[&str]| -> String {
        let mut all = vec!["status", "--porcelain"];
        all.extend_from_slice(args);
        String::from_utf8_lossy(&git(&all).stdout).to_string()
    };

    // A project with history before kanbanr came.
    assert!(
        git(&["init", "-q", "--initial-branch=main"])
            .status
            .success()
    );
    assert!(
        git(&["commit", "-q", "--allow-empty", "-m", "the project"])
            .status
            .success()
    );
    run(&[
        "init",
        "app",
        "--author",
        "A",
        "--email",
        "a@x",
        "--no-hooks",
    ]);
    // L-41: the board is this test's own, beside the scratch repository, before any write to it.
    let board = kanbanr_core::project::normalize(&base.join("code").join("app.kanbanr"));
    // path-compare: ok, the product prints the path it was given, from the same unresolved root
    assert_eq!(run(&["where"]).trim(), board.display().to_string());
    run(&["config", "workflow", "--preset", "togaf"]);
    let c1 = base.join("c1.yaml");
    std::fs::write(
        &c1,
        "purpose: A cart that survives a closed tab\n\
         goals:\n  - id: G-1\n    statement: A returning shopper resumes\n",
    )
    .unwrap();
    run(&["charter", "set", "--file", c1.to_str().unwrap()]);
    std::fs::write(work.join("CLAUDE.md"), "# app\n").unwrap();
    run(&["claude", "sync"]);
    std::fs::write(work.join(".gitignore"), ".claude/settings.local.json\n").unwrap();
    // Setup's commit, then the process's cadence switches the git model on.
    assert!(
        git(&["add", ".kanbanr", "CLAUDE.md", ".gitignore"])
            .status
            .success()
    );
    assert!(
        git(&["commit", "-q", "-m", "[no-ref] initial setup"])
            .status
            .success()
    );
    run(&["config", "cadence", "--sprints", "on", "--releases", "on"]);
    let model = run(&["git", "model"]);
    assert!(model.contains("automation: on"), "{model}");

    // The charter agreed after setup's commit: one more goal, and the block is rewritten.
    let c2 = base.join("c2.yaml");
    std::fs::write(
        &c2,
        "purpose: A cart that survives a closed tab\n\
         goals:\n  - id: G-1\n    statement: A returning shopper resumes\n\
         \x20 - id: G-2\n    statement: A shared cart stays in step\n",
    )
    .unwrap();
    run(&["charter", "set", "--file", c2.to_str().unwrap()]);
    run(&["claude", "sync"]);
    assert_eq!(porcelain(&[]), " M CLAUDE.md\n");

    // R-1: the guard lets the refresh through.
    let refresh = "git add CLAUDE.md && git commit -q -m \"[no-ref] refresh the kanbanr block\"";
    let said = guard(refresh);
    assert!(!said.contains("deny"), "{said}");

    // R-2: with anything else staged, pre-commit refuses and says what the refresh takes.
    std::fs::create_dir_all(work.join("src")).unwrap();
    std::fs::write(work.join("src/x.txt"), "x\n").unwrap();
    assert!(git(&["add", "CLAUDE.md", "src/x.txt"]).status.success());
    let extra = exec(&["git", "check-branch"]);
    assert!(!extra.status.success());
    let why = String::from_utf8_lossy(&extra.stderr);
    assert!(
        why.contains("A refresh of CLAUDE.md's generated block"),
        "{why}"
    );
    assert!(git(&["reset", "-q", "--", "src/x.txt"]).status.success());

    // R-1: CLAUDE.md alone passes pre-commit and commit-msg, and the checkout ends clean.
    let started = std::time::Instant::now();
    let branch = exec(&["git", "check-branch"]);
    eprintln!("check-branch took {:?}", started.elapsed());
    assert!(
        branch.status.success(),
        "{}",
        String::from_utf8_lossy(&branch.stderr)
    );
    let noted = check_msg("[no-ref] refresh the kanbanr block\n");
    assert!(
        noted.status.success(),
        "{}",
        String::from_utf8_lossy(&noted.stderr)
    );
    assert!(
        git(&["commit", "-q", "-m", "[no-ref] refresh the kanbanr block"])
            .status
            .success()
    );
    // What Promote to main asks (coderepo::is_clean).
    assert_eq!(porcelain(&["--untracked-files=no"]), "");

    // R-2: a change outside the markers is the author's, and main does not take it.
    let text = std::fs::read_to_string(work.join("CLAUDE.md")).unwrap();
    std::fs::write(work.join("CLAUDE.md"), format!("Mine.\n\n{text}")).unwrap();
    assert!(git(&["add", "CLAUDE.md"]).status.success());
    let outside = exec(&["git", "check-branch"]);
    assert!(!outside.status.success());
    let said = guard("git commit -q -m \"[no-ref] mine\"");
    assert!(said.contains("deny"), "{said}");
    let _ = std::fs::remove_dir_all(&base);
}

/// DEF-092 R-1, R-2: katalogr's block beside kanbanr's, with the real hooks installed on main.
/// A `[no-ref]` commit of CLAUDE.md that changes only katalogr's block passes the guard and the
/// hooks; one that also changes a heading outside both blocks is refused by both.
#[test]
fn a_katalogr_block_refresh_commits_on_main_and_an_author_edit_does_not() {
    let base = std::env::temp_dir().join(format!("kanbanr-katalogr-e2e-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let home = base.join("home");
    let work = base.join("code").join("app");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(&work).unwrap();

    // Real commits through the real hooks: the hooks run `kanbanr`, so put this build on PATH.
    let path = format!(
        "{}:{}",
        cli().parent().unwrap().display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let git = |args: &[&str]| -> Output {
        Command::new("git")
            .args(args)
            .current_dir(&work)
            .env("HOME", &home)
            .env("PATH", &path)
            .env_remove("CLAUDE_CONFIG_DIR")
            .env_remove("KANBANR_DATA_DIR")
            .env_remove("KANBANR_PROJECT")
            .env("GIT_AUTHOR_NAME", "T")
            .env("GIT_AUTHOR_EMAIL", "t@x")
            .env("GIT_COMMITTER_NAME", "T")
            .env("GIT_COMMITTER_EMAIL", "t@x")
            .output()
            .expect("run git")
    };
    let run = |args: &[&str]| -> String {
        let o = Command::new(cli())
            .args(args)
            .current_dir(&work)
            .env("HOME", &home)
            .env_remove("CLAUDE_CONFIG_DIR")
            .env_remove("KANBANR_DATA_DIR")
            .env_remove("KANBANR_PROJECT")
            .stdin(std::process::Stdio::null())
            .output()
            .expect("run kanbanr CLI");
        assert!(
            o.status.success(),
            "cmd {args:?} failed: {}",
            String::from_utf8_lossy(&o.stderr)
        );
        String::from_utf8_lossy(&o.stdout).to_string()
    };
    // The Claude Code guard: the payload's cwd and the process's are the repo.
    let guard = |command: &str| -> String {
        let mut c = Command::new(cli());
        c.args(["git", "guard"])
            .current_dir(&work)
            .env("HOME", &home)
            .env_remove("CLAUDE_CONFIG_DIR")
            .env_remove("KANBANR_DATA_DIR")
            .env_remove("KANBANR_PROJECT")
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped());
        let mut child = c.spawn().unwrap();
        use std::io::Write as _;
        child
            .stdin
            .take()
            .unwrap()
            .write_all(
                serde_json::json!({"tool_input": {"command": command}, "cwd": work})
                    .to_string()
                    .as_bytes(),
            )
            .unwrap();
        String::from_utf8(child.wait_with_output().unwrap().stdout).unwrap()
    };
    let porcelain = || -> String {
        String::from_utf8_lossy(&git(&["status", "--porcelain", "--untracked-files=no"]).stdout)
            .to_string()
    };

    // A project with history, set up with kanbanr's block in CLAUDE.md and the git model on.
    assert!(
        git(&["init", "-q", "--initial-branch=main"])
            .status
            .success()
    );
    assert!(
        git(&["commit", "-q", "--allow-empty", "-m", "the project"])
            .status
            .success()
    );
    run(&[
        "init",
        "app",
        "--author",
        "A",
        "--email",
        "a@x",
        "--no-hooks",
    ]);
    // L-41: the board is this test's own, beside the scratch repository, before any write to it.
    let board = kanbanr_core::project::normalize(&base.join("code").join("app.kanbanr"));
    // path-compare: ok, the product prints the path it was given, from the same unresolved root
    assert_eq!(run(&["where"]).trim(), board.display().to_string());
    run(&["config", "workflow", "--preset", "togaf"]);
    let charter = base.join("charter.yaml");
    std::fs::write(
        &charter,
        "purpose: A cart that survives a closed tab\n\
         goals:\n  - id: G-1\n    statement: A returning shopper resumes\n",
    )
    .unwrap();
    run(&["charter", "set", "--file", charter.to_str().unwrap()]);
    std::fs::write(work.join("CLAUDE.md"), "# app\n").unwrap();
    run(&["claude", "sync"]);
    std::fs::write(work.join(".gitignore"), ".claude/settings.local.json\n").unwrap();
    assert!(
        git(&["add", ".kanbanr", "CLAUDE.md", ".gitignore"])
            .status
            .success()
    );
    assert!(
        git(&["commit", "-q", "-m", "[no-ref] initial setup"])
            .status
            .success()
    );
    run(&["config", "cadence", "--sprints", "on", "--releases", "on"]);
    assert!(run(&["git", "model"]).contains("automation: on"));
    run(&["git", "install-hooks"]);
    // The hooks are live: an ordinary commit on main is refused.
    assert!(
        !git(&["commit", "-q", "--allow-empty", "-m", "wip"])
            .status
            .success()
    );

    // R-1: katalogr's first sync appends its block; the refresh lands on main.
    let kanbanr_part = std::fs::read_to_string(work.join("CLAUDE.md")).unwrap();
    let with = |k: &str| {
        format!(
            "{}\n\n<!-- katalogr:begin -->\n{k}\n<!-- katalogr:end -->\n",
            kanbanr_part.trim_end()
        )
    };
    std::fs::write(work.join("CLAUDE.md"), with("K1")).unwrap();
    let said = guard("git add CLAUDE.md && git commit -q -m \"[no-ref] katalogr claude sync\"");
    assert!(!said.contains("deny"), "{said}");
    assert_eq!(said.trim(), "", "the guard says nothing");
    assert!(git(&["add", "CLAUDE.md"]).status.success());
    let committed = git(&["commit", "-q", "-m", "[no-ref] katalogr claude sync"]);
    assert!(
        committed.status.success(),
        "{}",
        String::from_utf8_lossy(&committed.stderr)
    );
    assert_eq!(porcelain(), "");

    // R-2: katalogr's block and a heading outside both blocks changed together: refused.
    std::fs::write(
        work.join("CLAUDE.md"),
        with("K2").replace("# app", "# app2"),
    )
    .unwrap();
    let said = guard("git add CLAUDE.md && git commit -q -m \"[no-ref] katalogr claude sync\"");
    assert!(said.contains("deny"), "{said}");
    assert!(git(&["add", "CLAUDE.md"]).status.success());
    let refused = git(&["commit", "-q", "-m", "[no-ref] katalogr claude sync"]);
    assert!(!refused.status.success(), "the hooks refuse it");
    assert_eq!(porcelain(), "M  CLAUDE.md\n");
    let _ = std::fs::remove_dir_all(&base);
}

/// FEAT-103: in a folder nothing has set up, looking must not create a board. Every read used to
/// leave `./data/projects` behind — one did so in a project during its read-only setup interview.
/// Hook commands stay silent there, and an existing legacy `./data` board keeps working.
#[test]
fn cli_reads_in_an_untracked_folder_create_nothing() {
    let base = std::env::temp_dir().join(format!("kanbanr-noboard-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let home = base.join("home");
    let work = base.join("code").join("plain");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(&work).unwrap();
    let exec = |args: &[&str], stdin: &str| -> Output {
        use std::io::Write;
        let mut child = Command::new(cli())
            .args(args)
            .current_dir(&work)
            .env("HOME", &home)
            .env_remove("CLAUDE_CONFIG_DIR")
            .env_remove("KANBANR_DATA_DIR")
            .env_remove("KANBANR_PROJECT")
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .expect("run kanbanr CLI");
        child
            .stdin
            .take()
            .unwrap()
            .write_all(stdin.as_bytes())
            .unwrap();
        child.wait_with_output().unwrap()
    };
    let listing = || -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(&work)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    };

    // R-1: reads refuse, say how to get a board, and leave the folder as they found it.
    for args in [
        &["whoami"][..],
        &["board"],
        &["feature", "list"],
        &["charter", "show"],
        &["doctor"],
    ] {
        let out = exec(args, "");
        assert!(!out.status.success(), "{args:?} should report no board");
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(
            err.contains("no kanbanr board here") && err.contains("kanbanr init"),
            "{args:?}: {err}"
        );
        assert!(listing().is_empty(), "{args:?} created {:?}", listing());
    }
    // Hooks run in every folder: silent, successful, and still writing nothing.
    for args in [&["capture"][..], &["git", "guard"], &["claude", "guard"]] {
        let out = exec(args, "{}");
        assert!(
            out.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(listing().is_empty(), "{args:?} created {:?}", listing());
    }

    // R-2: a legacy ./data board that already exists is still read. Creating it commits, which
    // needs someone to author it (FEAT-128): here, the user's own git identity.
    std::fs::write(
        home.join(".gitconfig"),
        "[user]\n\tname = Tester\n\temail = t@example.com\n",
    )
    .unwrap();
    let legacy = Command::new(cli())
        .args(["--data-dir", "data", "project", "init", "plain"])
        .current_dir(&work)
        .env("HOME", &home)
        .env_remove("KANBANR_DATA_DIR")
        .env_remove("KANBANR_PROJECT")
        .output()
        .unwrap();
    assert!(
        legacy.status.success(),
        "{}",
        String::from_utf8_lossy(&legacy.stderr)
    );
    let out = exec(&["board"], "");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let _ = std::fs::remove_dir_all(&base);
}

/// FEAT-110: output cut short by its reader (`kanbanr … | head`) ends quietly, as git's does, not
/// with a panic and a stack trace after a command that had succeeded. The read end is closed before
/// the CLI starts, so its first write is guaranteed to meet a broken pipe — no timing involved.
#[test]
fn cli_a_closed_pipe_is_not_a_panic() {
    let dir = std::env::temp_dir().join(format!("kanbanr-pipe-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let (reader, writer) = std::io::pipe().unwrap();
    drop(reader);
    let out = Command::new(cli())
        .args(["where"])
        .current_dir(&dir)
        .env_remove("KANBANR_DATA_DIR")
        .env_remove("KANBANR_PROJECT")
        .stdout(writer)
        .stderr(std::process::Stdio::piped())
        .output()
        .expect("run kanbanr CLI");
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(!err.contains("panicked"), "{err}");
    assert!(err.trim().is_empty(), "nothing on stderr either: {err}");
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        assert!(
            out.status.code() == Some(141) || out.status.signal() == Some(13),
            "the status a broken pipe gives: {:?}",
            out.status
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A scratch repo whose board uses the TOGAF phases, with a branch made at Implementation and the
/// charter adopted — the shape FEAT-115 is about. Returns (base, work, exec).
fn togaf_scratch(tag: &str) -> (std::path::PathBuf, std::path::PathBuf) {
    let base = std::env::temp_dir().join(format!("kanbanr-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let work = base.join("code").join("shop");
    std::fs::create_dir_all(base.join("home")).unwrap();
    std::fs::create_dir_all(&work).unwrap();
    (base, work)
}

fn run_in(base: &std::path::Path, work: &std::path::Path, args: &[&str]) -> Output {
    Command::new(cli())
        .args(args)
        .current_dir(work)
        .env("HOME", base.join("home"))
        .env_remove("CLAUDE_CONFIG_DIR")
        .env_remove("KANBANR_DATA_DIR")
        .env_remove("KANBANR_PROJECT")
        .env_remove("KANBANR_PROCESSES_DIR")
        // Not inside a Claude Code session unless a test says so (DEF-028).
        .env_remove("CLAUDECODE")
        .stdin(std::process::Stdio::null())
        .output()
        .expect("run kanbanr CLI")
}

fn git_in(base: &std::path::Path, work: &std::path::Path, args: &[&str]) -> Output {
    Command::new("git")
        .args(args)
        .current_dir(work)
        .env("HOME", base.join("home"))
        .env("GIT_AUTHOR_NAME", "T")
        .env("GIT_AUTHOR_EMAIL", "t@x")
        .env("GIT_COMMITTER_NAME", "T")
        .env("GIT_COMMITTER_EMAIL", "t@x")
        .output()
        .expect("run git")
}

/// Set up: git repo with a first commit, a TOGAF board with its charter adopted, gates that ask
/// only for approval to enter each phase and make the branch at Implementation, and one approved
/// item at Vision.
fn togaf_board(base: &std::path::Path, work: &std::path::Path) {
    let ok = |o: Output| {
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        o
    };
    ok(git_in(base, work, &["init", "--initial-branch=main"]));
    ok(git_in(
        base,
        work,
        &[
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            "[no-ref] initial commit",
        ],
    ));
    ok(run_in(
        base,
        work,
        &[
            "init",
            "shop",
            "--author",
            "A",
            "--email",
            "a@x",
            "--no-hooks",
        ],
    ));
    // The TOGAF phases, loaded from a process file (FEAT-116), with gates that ask only for
    // agreement and make the branch at Implementation, and no Implementation → Operations edge.
    let process = base.join("process.yaml");
    std::fs::write(
        &process,
        r#"statuses: [Vision, Business Arch, System Design, Implementation, Migration, Operations]
default_state: Vision
displayed_states: [Vision, Business Arch, System Design, Implementation, Migration, Operations]
terminal_states: [Operations]
transitions:
  Vision: [Business Arch]
  Business Arch: [System Design, Vision]
  System Design: [Implementation, Business Arch]
  Implementation: [Migration, System Design]
  Migration: [Operations, Implementation]
  Operations: [Migration]
gates:
  Business Arch:
    requires: [definition, approved]
  System Design:
    requires: [approved]
  Implementation:
    requires: [approved]
    on_enter: [branch]
  Migration:
    requires: [approved]
"#,
    )
    .unwrap();
    ok(run_in(
        base,
        work,
        &[
            "config",
            "workflow",
            "--from-file",
            process.to_str().unwrap(),
        ],
    ));
    let charter = base.join("charter.yaml");
    std::fs::write(
        &charter,
        "purpose: p\ngoals:\n  - statement: g\n    measure: m\n",
    )
    .unwrap();
    ok(run_in(
        base,
        work,
        &["charter", "set", "--file", charter.to_str().unwrap()],
    ));
    ok(run_in(
        base,
        work,
        &["milestone", "add", "--name", "M", "--code", "MS-001"],
    ));
    ok(run_in(
        base,
        work,
        &["feature", "add", "--title", "Cart", "--milestone", "MS-001"],
    ));
    let def = base.join("def.yaml");
    std::fs::write(&def, "statement: Keep a cart\n").unwrap();
    ok(run_in(
        base,
        work,
        &[
            "feature",
            "define",
            "FEAT-001",
            "--file",
            def.to_str().unwrap(),
        ],
    ));
    ok(run_in(base, work, &["approve", "FEAT-001"]));
}

/// FEAT-115 R-1: `start` goes where the workflow makes the branch — Implementation under TOGAF,
/// not the phase after Vision — and refuses to leap there, naming the stages in between.
#[test]
fn start_branches_where_the_gate_says() {
    let (base, work) = togaf_scratch("start-gate");
    togaf_board(&base, &work);
    let early = run_in(&base, &work, &["start", "FEAT-001"]);
    assert!(
        !early.status.success(),
        "a leap from Vision to Implementation is refused"
    );
    let why = String::from_utf8_lossy(&early.stderr);
    assert!(why.contains("Business Arch → System Design"), "{why}");
    // Nothing was branched for a start that did not happen.
    let branches = String::from_utf8_lossy(&git_in(&base, &work, &["branch"]).stdout).to_string();
    assert!(!branches.contains("feat/"), "{branches}");

    for phase in ["Business Arch", "System Design"] {
        let o = run_in(&base, &work, &["move", "FEAT-001", phase]);
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    }
    let started = run_in(&base, &work, &["start", "FEAT-001"]);
    assert!(
        started.status.success(),
        "{}",
        String::from_utf8_lossy(&started.stderr)
    );
    let said = String::from_utf8_lossy(&started.stdout);
    assert!(said.contains("created feat/FEAT-001"), "{said}");
    assert!(said.contains("FEAT-001 -> Implementation"), "{said}");
    let _ = std::fs::remove_dir_all(&base);
}

/// DEF-007 R-1: a start the gate refuses says what is missing, makes no branch and leaves the
/// checkout on the branch it was on.
#[test]
fn start_refused_by_its_gate_makes_no_branch() {
    let (base, work) = togaf_scratch("start-refused");
    togaf_board(&base, &work);
    for phase in ["Business Arch", "System Design"] {
        let o = run_in(&base, &work, &["move", "FEAT-001", phase]);
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    }
    let o = run_in(
        &base,
        &work,
        &["unapprove", "FEAT-001", "--reason", "scope changed"],
    );
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let refused = run_in(&base, &work, &["start", "FEAT-001"]);
    assert!(!refused.status.success(), "the gate refuses the start");
    let why = String::from_utf8_lossy(&refused.stderr);
    assert!(why.contains("not approved"), "{why}");
    let branches = String::from_utf8_lossy(&git_in(&base, &work, &["branch"]).stdout).to_string();
    assert!(!branches.contains("feat/"), "{branches}");
    let on = git_in(&base, &work, &["rev-parse", "--abbrev-ref", "HEAD"]);
    assert_eq!(String::from_utf8_lossy(&on.stdout).trim(), "main");
    let _ = std::fs::remove_dir_all(&base);
}

/// DEF-007 R-2: `--override` still makes the branch and moves the item.
#[test]
fn start_with_override_still_branches() {
    let (base, work) = togaf_scratch("start-override");
    togaf_board(&base, &work);
    for phase in ["Business Arch", "System Design"] {
        let o = run_in(&base, &work, &["move", "FEAT-001", phase]);
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    }
    let o = run_in(
        &base,
        &work,
        &["unapprove", "FEAT-001", "--reason", "scope changed"],
    );
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let started = run_in(&base, &work, &["start", "FEAT-001", "--override", "outage"]);
    assert!(
        started.status.success(),
        "{}",
        String::from_utf8_lossy(&started.stderr)
    );
    let said = String::from_utf8_lossy(&started.stdout);
    assert!(said.contains("created feat/FEAT-001"), "{said}");
    assert!(said.contains("FEAT-001 -> Implementation"), "{said}");
    let _ = std::fs::remove_dir_all(&base);
}

/// FEAT-115 R-2: `finish` ends at a terminal the workflow allows from where the item is, and
/// otherwise names the path — it no longer jumps to the first terminal regardless.
#[test]
fn finish_reaches_a_terminal_through_an_allowed_edge() {
    let (base, work) = togaf_scratch("finish-edge");
    togaf_board(&base, &work);
    for phase in ["Business Arch", "System Design", "Implementation"] {
        let o = run_in(&base, &work, &["move", "FEAT-001", phase]);
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    }
    // Implementation → Operations is not an edge in this workflow: finish says how to get there.
    let refused = run_in(&base, &work, &["finish", "FEAT-001"]);
    assert!(!refused.status.success());
    let why = String::from_utf8_lossy(&refused.stderr);
    assert!(why.contains("through Migration"), "{why}");
    // From Migration the end is one step away, and finish takes it.
    assert!(
        run_in(&base, &work, &["move", "FEAT-001", "Migration"])
            .status
            .success()
    );
    let done = run_in(&base, &work, &["finish", "FEAT-001"]);
    assert!(
        done.status.success(),
        "{}",
        String::from_utf8_lossy(&done.stderr)
    );
    assert!(String::from_utf8_lossy(&done.stdout).contains("FEAT-001 -> Operations"));
    let _ = std::fs::remove_dir_all(&base);
}

/// FEAT-117 R-1: `check` names what the next stage needs, stage by stage, under a phased process.
#[test]
fn check_names_what_the_next_stage_needs() {
    let (base, work) = togaf_scratch("check-next");
    let ok = |o: Output| {
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        o
    };
    ok(run_in(
        &base,
        &work,
        &[
            "init",
            "shop",
            "--author",
            "A",
            "--email",
            "a@x",
            "--no-hooks",
        ],
    ));
    ok(run_in(
        &base,
        &work,
        &["config", "workflow", "--preset", "togaf"],
    ));
    ok(run_in(
        &base,
        &work,
        &["milestone", "add", "--name", "M", "--code", "MS-001"],
    ));
    ok(run_in(
        &base,
        &work,
        &["feature", "add", "--title", "Cart", "--milestone", "MS-001"],
    ));
    let def = base.join("def.yaml");
    std::fs::write(&def, "statement: Keep a cart\n").unwrap();
    ok(run_in(
        &base,
        &work,
        &[
            "feature",
            "define",
            "FEAT-001",
            "--file",
            def.to_str().unwrap(),
        ],
    ));
    let out = ok(run_in(&base, &work, &["check", "FEAT-001"]));
    let said = String::from_utf8_lossy(&out.stdout);
    assert!(said.contains("to move to Business Arch"), "{said}");
    assert!(
        said.contains("Who it is for"),
        "the stage's purpose is said: {said}"
    );
    assert!(said.contains("[MISSING: Who]"), "{said}");
    // The JSON carries it too, for Claude and scripts.
    let json = ok(run_in(&base, &work, &["check", "FEAT-001", "--json"]));
    let v: serde_json::Value = serde_json::from_slice(&json.stdout).unwrap();
    assert_eq!(v[0]["next"][0]["status"], "Business Arch");
    let _ = std::fs::remove_dir_all(&base);
}

/// DEF-033 R-4: `check` names the documents `docs-folded` still waits on, and stops once the
/// task that writes them is complete.
#[test]
fn check_names_the_documents_still_unbuilt() {
    let (base, work) = togaf_scratch("check-unbuilt");
    let ok = |o: Output| {
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        o
    };
    ok(run_in(
        &base,
        &work,
        &[
            "init",
            "shop",
            "--author",
            "A",
            "--email",
            "a@x",
            "--no-hooks",
        ],
    ));
    let process = base.join("process.yaml");
    std::fs::write(
        &process,
        "statuses: [Todo, Doing, Done]\ndefault_state: Todo\ndisplayed_states: [Todo, Doing, Done]\n\
         terminal_states: [Done]\ntransitions:\n  Todo: [Doing]\n  Doing: [Done, Todo]\n  Done: [Doing]\n\
         gates:\n  Done:\n    signoffs: [docs-folded]\n",
    )
    .unwrap();
    ok(run_in(
        &base,
        &work,
        &[
            "config",
            "workflow",
            "--from-file",
            process.to_str().unwrap(),
        ],
    ));
    ok(run_in(
        &base,
        &work,
        &["milestone", "add", "--name", "M", "--code", "MS-001"],
    ));
    ok(run_in(
        &base,
        &work,
        &["feature", "add", "--title", "Cart", "--milestone", "MS-001"],
    ));
    ok(run_in(
        &base,
        &work,
        &["todo", "add", "FEAT-001", "--description", "work"],
    ));
    ok(run_in(
        &base,
        &work,
        &[
            "task",
            "add",
            "FEAT-001",
            "TL-001",
            "--text",
            "Write docs/guide/cart.md",
        ],
    ));
    ok(run_in(
        &base,
        &work,
        &["move", "FEAT-001", "Doing", "--unapproved", "test"],
    ));
    let said = |o: Output| String::from_utf8_lossy(&o.stdout).to_string();
    let out = said(ok(run_in(&base, &work, &["check", "FEAT-001"])));
    assert!(out.contains("Documents not built yet:"), "{out}");
    assert!(
        out.contains("task T1 writes docs and is not complete"),
        "{out}"
    );
    let json = ok(run_in(&base, &work, &["check", "FEAT-001", "--json"]));
    let v: serde_json::Value = serde_json::from_slice(&json.stdout).unwrap();
    assert_eq!(v[0]["docs_unbuilt"][0]["kind"], "task");

    ok(run_in(
        &base,
        &work,
        &["task", "state", "FEAT-001", "TL-001", "T1", "Completed"],
    ));
    let out = said(ok(run_in(&base, &work, &["check", "FEAT-001"])));
    assert!(!out.contains("Documents not built yet:"), "{out}");
    let _ = std::fs::remove_dir_all(&base);
}

/// DEF-003 R-1: check names a manual test with no result, beside the item, and still exits 0.
#[test]
fn check_names_an_open_manual_test() {
    let base = std::env::temp_dir().join(format!("kanbanr-open-manual-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let work = base.join("work");
    std::fs::create_dir_all(&work).unwrap();
    let ok = |o: Output| {
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        o
    };
    ok(run_in(
        &base,
        &work,
        &[
            "init",
            "shop",
            "--author",
            "A",
            "--email",
            "a@x",
            "--no-hooks",
        ],
    ));
    ok(run_in(
        &base,
        &work,
        &["milestone", "add", "--name", "M", "--code", "MS-001"],
    ));
    ok(run_in(
        &base,
        &work,
        &["feature", "add", "--title", "Cart", "--milestone", "MS-001"],
    ));
    let def = base.join("def.yaml");
    std::fs::write(
        &def,
        "statement: Keep a cart\nrequirements:\n  - id: R-1\n    text: WHEN a cart is edited, THE SYSTEM SHALL save it\n    tests:\n      - name: 'manual: Edit and Save reads clearly'\n        kind: manual\n",
    )
    .unwrap();
    ok(run_in(
        &base,
        &work,
        &[
            "feature",
            "define",
            "FEAT-001",
            "--file",
            def.to_str().unwrap(),
        ],
    ));
    let out = ok(run_in(&base, &work, &["check", "FEAT-001"]));
    let said = String::from_utf8_lossy(&out.stdout);
    assert!(
        said.contains(
            "judgement test open: R-1: manual: Edit and Save reads clearly \
             (asked at the release's cut, or in a walkthrough)"
        ),
        "{said}"
    );
    let json = ok(run_in(&base, &work, &["check", "FEAT-001", "--json"]));
    let v: serde_json::Value = serde_json::from_slice(&json.stdout).unwrap();
    assert_eq!(
        v[0]["open_manual"][0],
        "R-1: manual: Edit and Save reads clearly"
    );
    let _ = std::fs::remove_dir_all(&base);
}

/// FEAT-129: Windows gives a program's main thread 1 MiB of stack, and every command — even
/// `--version` — overflowed it in a debug build, so the whole suite failed on Windows while Linux,
/// with 8 MiB, never noticed. A 1 MiB stack limit reproduces Windows' main thread here.
#[cfg(unix)]
#[test]
fn the_cli_runs_within_a_one_mebibyte_main_stack() {
    let out = Command::new("sh")
        .arg("-c")
        .arg(format!(
            "ulimit -s 1024 && exec '{}' --version",
            cli().display()
        ))
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "stdout: {}\nstderr: {}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(String::from_utf8_lossy(&out.stdout).starts_with("kanbanr "));
}

/// FEAT-168 R-1: `process check` reports every problem the board would refuse a process for —
/// including statuses it would empty of this project's items — and changes nothing, board or not.
#[test]
fn process_check_reports_problems_and_changes_nothing() {
    let (base, work) = togaf_scratch("process-check");
    togaf_board(&base, &work);
    let ok = |o: Output| {
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        o
    };
    let board = String::from_utf8(ok(run_in(&base, &work, &["where"])).stdout).unwrap();
    let board = std::path::PathBuf::from(board.trim());
    let state = || {
        let head = git_in(&base, &board, &["rev-parse", "HEAD"]).stdout;
        let dirty = git_in(&base, &board, &["status", "--porcelain"]).stdout;
        (head, dirty)
    };
    let before = state();

    // A file with four problems: all four are named, and it fails.
    let bad = base.join("bad.yaml");
    std::fs::write(
        &bad,
        "statuses: [Vision, Build]\ndefault_state: Vision\ndisplayed_states: [Vision, Build]\n\
         transitions: {Vision: [Ship]}\ngates:\n  Build: {requires: [approved, {zachman: [colour]}], \
         signoffs: [\"\"]}\n  QA: {}\n",
    )
    .unwrap();
    let out = run_in(&base, &work, &["process", "check", bad.to_str().unwrap()]);
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success(), "a bad process must fail");
    for want in [
        "'Ship'",
        "no name",
        "'colour'",
        "'QA'",
        "nothing was changed",
    ] {
        assert!(err.contains(want), "missing {want}: {err}");
    }

    // A good file that drops the status the project's item sits in: refused for this project.
    let out = run_in(&base, &work, &["process", "check", "pdca"]);
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success());
    assert!(
        err.contains("'Vision'") && err.contains("rename-status"),
        "{err}"
    );

    // The project's own workflow, exported, checks clean, with its agreement and diagram.
    let mine = base.join("mine.yaml");
    let export = ok(run_in(&base, &work, &["config", "workflow", "--export"])).stdout;
    std::fs::write(&mine, export).unwrap();
    let out = ok(run_in(
        &base,
        &work,
        &["process", "check", mine.to_str().unwrap()],
    ));
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains("no problems") && text.contains("checked against project shop"));
    assert!(text.contains("# Working agreement") && text.contains("stateDiagram-v2"));

    assert_eq!(state(), before, "the board was not touched");

    // No board at all: still checks, and makes none.
    let empty = base.join("empty");
    std::fs::create_dir_all(&empty).unwrap();
    let out = ok(run_in(&base, &empty, &["process", "check", "pdca"]));
    assert!(String::from_utf8_lossy(&out.stdout).contains("pdca: no problems"));
    assert_eq!(
        std::fs::read_dir(&empty).unwrap().count(),
        0,
        "no board made"
    );
    let _ = std::fs::remove_dir_all(&base);
}

/// FEAT-169 R-3: a process saved on the board reaches a teammate through the board's remote — their
/// clone lists it and applies it, with no copy in anyone's home folder.
#[test]
fn a_teammate_clone_applies_the_boards_process() {
    let (base, work) = togaf_scratch("process-clone");
    togaf_board(&base, &work);
    let ok = |o: Output| {
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        o
    };
    ok(run_in(
        &base,
        &work,
        &["process", "save", "ours", "--description", "Our TOGAF"],
    ));
    let board = String::from_utf8(ok(run_in(&base, &work, &["where"])).stdout).unwrap();
    let board = board.trim();

    // The teammate: another home, a clone of the board, a folder of their own.
    let mate = base.join("mate");
    std::fs::create_dir_all(mate.join("home")).unwrap();
    let clone = mate.join("board");
    ok(git_in(
        &base,
        &base,
        &["clone", "-q", board, clone.to_str().unwrap()],
    ));
    let theirs = |args: &[&str]| {
        let mut all = vec!["--data-dir", clone.to_str().unwrap()];
        all.extend_from_slice(args);
        run_in(&mate, &mate, &all)
    };
    ok(theirs(&["identity", "--name", "Mate", "--email", "m@x"]));
    let list = String::from_utf8(ok(theirs(&["process", "list"])).stdout).unwrap();
    assert!(
        list.lines()
            .any(|l| l.starts_with("ours") && l.contains("board") && l.contains("v1")),
        "{list}"
    );
    ok(theirs(&[
        "project",
        "init",
        "storefront",
        "--workflow",
        "ours",
    ]));
    let config = std::fs::read_to_string(clone.join("projects/storefront/config.yaml")).unwrap();
    assert!(config.contains("Business Arch"), "{config}");
    assert!(
        config.contains("name: ours") && config.contains("library: board"),
        "{config}"
    );
    assert!(
        !mate.join("home/.kanbanr").exists(),
        "nothing personal was needed"
    );
    let _ = std::fs::remove_dir_all(&base);
}

/// FEAT-169 R-5: `~/.kanbanr/processes/` is a folder, never a project's marker — a folder under the
/// home folder with no board still has no board, and the personal process is still found.
#[test]
fn the_personal_folder_is_never_a_marker() {
    let (base, _work) = togaf_scratch("process-marker");
    let home = base.join("home");
    let inside = home.join("code").join("loose");
    std::fs::create_dir_all(&inside).unwrap();
    let file = base.join("p.yaml");
    std::fs::write(
        &file,
        "statuses: [Plan, Done]\ndefault_state: Plan\ndisplayed_states: [Plan, Done]\n\
         terminal_states: [Done]\ntransitions: {Plan: [Done]}\n",
    )
    .unwrap();
    let out = run_in(
        &base,
        &inside,
        &[
            "process",
            "save",
            "mine",
            "--personal",
            "--from-file",
            file.to_str().unwrap(),
        ],
    );
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(home.join(".kanbanr/processes/mine.yaml").is_file());

    for dir in [&home, &inside] {
        let out = run_in(&base, dir, &["where", "--json"]);
        let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_ne!(v["source"], "marker", "{dir:?} found a marker: {v}");
        // A command that needs a board says there is none, rather than using ~/.kanbanr.
        let out = run_in(&base, dir, &["board"]);
        assert!(!out.status.success());
        assert!(
            String::from_utf8_lossy(&out.stderr).contains("no kanbanr board here"),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
    let list = run_in(&base, &inside, &["process", "list"]);
    let list = String::from_utf8_lossy(&list.stdout);
    assert!(
        list.lines()
            .any(|l| l.starts_with("mine") && l.contains("personal")),
        "{list}"
    );
    let _ = std::fs::remove_dir_all(&base);
}

/// Save the shop's workflow as `ours`, then a version with one gate changed, as v2.
fn shop_with_a_newer_process(base: &std::path::Path, work: &std::path::Path) -> String {
    let ok = |o: Output| {
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        o
    };
    ok(run_in(base, work, &["process", "save", "ours"]));
    // `ours` was saved from the project, which now records it as its source.
    ok(run_in(
        base,
        work,
        &["config", "workflow", "--preset", "ours"],
    ));
    let v1 = String::from_utf8(ok(run_in(base, work, &["config", "workflow", "--export"])).stdout)
        .unwrap();
    let v2 = v1.replace(
        "  Migration:\n    requires:\n    - approved\n",
        "  Migration:\n    requires:\n    - approved\n    - tests_green\n",
    );
    assert_ne!(v1, v2, "the export changed shape: {v1}");
    let file = base.join("v2.yaml");
    std::fs::write(&file, &v2).unwrap();
    ok(run_in(
        base,
        work,
        &[
            "process",
            "save",
            "ours",
            "--from-file",
            file.to_str().unwrap(),
        ],
    ));
    v1
}

/// FEAT-170 R-2: `process diff` names what changed between the project's workflow and the saved
/// version — and changes nothing.
#[test]
fn process_diff_names_what_changed() {
    let (base, work) = togaf_scratch("process-diff");
    togaf_board(&base, &work);
    let v1 = shop_with_a_newer_process(&base, &work);
    let out = run_in(&base, &work, &["process", "diff"]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains("ours v2"), "{text}");
    assert!(
        text.contains("gate 'Migration' requires") && text.contains("tests_green"),
        "{text}"
    );
    assert_eq!(text.lines().count(), 2, "only the one change: {text}");
    let now = String::from_utf8(run_in(&base, &work, &["config", "workflow", "--export"]).stdout)
        .unwrap();
    assert_eq!(now, v1, "diff changed the project");
    let status = run_in(&base, &work, &["process", "status", "--if-changed"]);
    assert!(String::from_utf8_lossy(&status.stdout).contains("v2 is saved now"));
    let _ = std::fs::remove_dir_all(&base);
}

/// FEAT-170 R-3: `process update` applies the saved version only when run, and is refused when a
/// status that still holds items would go, naming `config rename-status`.
#[test]
fn update_applies_on_request_and_keeps_occupied_statuses() {
    let (base, work) = togaf_scratch("process-update");
    togaf_board(&base, &work);
    shop_with_a_newer_process(&base, &work);
    let ok = |o: Output| {
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        o
    };
    // Applied on request.
    ok(run_in(&base, &work, &["process", "update"]));
    let now =
        String::from_utf8(ok(run_in(&base, &work, &["config", "workflow", "--export"])).stdout)
            .unwrap();
    assert!(now.contains("    - tests_green\n"), "{now}");
    let status =
        String::from_utf8(ok(run_in(&base, &work, &["process", "status"])).stdout).unwrap();
    assert!(status.contains("ours v2 (board), current"), "{status}");

    // v3 drops Vision, where the shop's item sits: refused, nothing changed.
    let mut v3: kanbanr_core::yaml::Value = kanbanr_core::yaml::from_str(&now).unwrap();
    let statuses = v3["statuses"].as_array_mut().unwrap();
    statuses.retain(|s| s.as_str() != Some("Vision"));
    v3["default_state"] = "Business Arch".into();
    for key in ["displayed_states", "terminal_states", "no_op_states"] {
        if let Some(list) = v3[key].as_array_mut() {
            list.retain(|s| s.as_str() != Some("Vision"));
        }
    }
    let transitions = v3["transitions"].as_object_mut().unwrap();
    transitions.remove("Vision");
    for (_, tos) in transitions.iter_mut() {
        tos.as_array_mut()
            .unwrap()
            .retain(|s| s.as_str() != Some("Vision"));
    }
    let v3 = kanbanr_core::yaml::to_string(&v3).unwrap();
    let file = base.join("v3.yaml");
    std::fs::write(&file, v3).unwrap();
    let saved = run_in(
        &base,
        &work,
        &[
            "process",
            "save",
            "ours",
            "--from-file",
            file.to_str().unwrap(),
        ],
    );
    assert!(
        saved.status.success(),
        "{}",
        String::from_utf8_lossy(&saved.stderr)
    );
    // The save names the projects it leaves behind, so each is asked about (FEAT-171).
    let said = String::from_utf8_lossy(&saved.stdout);
    assert!(
        said.contains("on an earlier version on this board: shop (v2)")
            && said.contains("Update or Not now"),
        "{said}"
    );
    let out = run_in(&base, &work, &["process", "update"]);
    assert!(!out.status.success());
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(
        err.contains("'Vision'") && err.contains("rename-status"),
        "{err}"
    );
    let after =
        String::from_utf8(ok(run_in(&base, &work, &["config", "workflow", "--export"])).stdout)
            .unwrap();
    assert_eq!(after, now, "a refused update changed nothing");
    let _ = std::fs::remove_dir_all(&base);
}

/// FEAT-171 R-5: a draft is checked from stdin, so Claude can check it in plan mode, where it may
/// not write a file; and saved from stdin, with its description, once the plan is accepted.
#[test]
fn process_check_reads_a_draft_from_stdin() {
    use std::io::Write;
    let (base, _work) = togaf_scratch("process-stdin");
    let empty = base.join("empty");
    std::fs::create_dir_all(&empty).unwrap();
    let pipe = |args: &[&str], input: &str| {
        let mut child = Command::new(cli())
            .args(args)
            .current_dir(&empty)
            .env("HOME", base.join("home"))
            .env_remove("CLAUDE_CONFIG_DIR")
            .env_remove("KANBANR_DATA_DIR")
            .env_remove("KANBANR_PROJECT")
            .env_remove("KANBANR_PROCESSES_DIR")
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(input.as_bytes())
            .unwrap();
        child.wait_with_output().unwrap()
    };
    let draft = "statuses: [Idea, Build, Done]\ndefault_state: Idea\n\
                 displayed_states: [Idea, Build, Done]\nterminal_states: [Done]\n\
                 transitions: {Idea: [Build], Build: [Done]}\n\
                 gates: {Build: {requires: [approved], signoffs: [design-review]}}\n";
    let out = pipe(&["process", "check", "-"], draft);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains("the draft: no problems"), "{text}");
    assert!(text.contains("# Working agreement") && text.contains("stateDiagram-v2"));
    assert!(
        text.contains("design-review"),
        "the sign-off is in the agreement: {text}"
    );

    let bad = pipe(
        &["process", "check", "-"],
        &draft.replace("[Build]", "[Ship]"),
    );
    assert!(!bad.status.success());
    assert!(String::from_utf8_lossy(&bad.stderr).contains("'Ship'"));

    let saved = pipe(
        &[
            "process",
            "save",
            "ours",
            "--personal",
            "--description",
            "Idea to done, design reviewed",
            "--from-file",
            "-",
        ],
        draft,
    );
    assert!(
        saved.status.success(),
        "{}",
        String::from_utf8_lossy(&saved.stderr)
    );
    let file = std::fs::read_to_string(base.join("home/.kanbanr/processes/ours.yaml")).unwrap();
    assert!(
        file.contains("description: Idea to done, design reviewed"),
        "{file}"
    );
    assert_eq!(
        std::fs::read_dir(&empty).unwrap().count(),
        0,
        "no board, no file here"
    );
    let _ = std::fs::remove_dir_all(&base);
}

/// FEAT-171 / FEAT-173: `where --json` names the questions a setup must put to the user — the
/// board's place and the process always, the repository's git identity when git has none — and
/// none once the folder is set up.
#[test]
fn where_names_the_questions_setup_must_ask() {
    let (base, work) = togaf_scratch("where-ask");
    let ok = |o: Output| {
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        o
    };
    ok(git_in(&base, &work, &["init", "-q", "-b", "main"]));
    // run_in's HOME has no .gitconfig, so git has no identity here.
    let ask = |dir: &std::path::Path| -> (serde_json::Value, Vec<String>) {
        let v: serde_json::Value =
            serde_json::from_slice(&ok(run_in(&base, dir, &["where", "--json"])).stdout).unwrap();
        let ask = v["ask_the_user"]
            .as_array()
            .unwrap()
            .iter()
            .map(|q| q.as_str().unwrap().to_string())
            .collect();
        (v, ask)
    };
    let (v, questions) = ask(&work);
    assert_eq!(v["git_identity"]["name"], serde_json::Value::Null);
    assert_eq!(questions.len(), 9, "{questions:?}");
    assert!(questions[0].starts_with("Where the board lives"));
    assert!(
        questions[1].starts_with("Which process")
            && questions[1].contains("saved processes first")
            && questions[1].contains("after the board is chosen")
    );
    // FTR-022 R-3: the identity is one question for the board and the repository both.
    let identity: Vec<&String> = questions
        .iter()
        .filter(|q| q.contains("identity"))
        .collect();
    assert_eq!(identity.len(), 1, "{questions:?}");
    // FTR-033 R-1, FTR-005 R-3: after the charter come the facts, then the engineering
    // baseline, and the catalog last.
    let charter = questions
        .iter()
        .position(|q| q.starts_with("The charter"))
        .unwrap();
    assert!(
        questions[charter + 1].starts_with("The project's facts")
            && questions[charter + 1].contains("kanbanr facts set"),
        "{questions:?}"
    );
    assert!(
        questions[charter + 2].starts_with("The engineering baseline")
            && questions[charter + 2].contains("kanbanr profile ask --json"),
        "{questions:?}"
    );
    assert_eq!(charter + 3, questions.len() - 1, "{questions:?}");
    assert!(
        questions[charter + 3].starts_with("The catalog")
            && questions[charter + 3].contains("kanbanr catalog init"),
        "{questions:?}"
    );
    assert!(
        identity[0].contains("board and this repository both")
            && identity[0].contains("never --global"),
        "{identity:?}"
    );

    // With a repository identity, that question goes.
    ok(git_in(&base, &work, &["config", "user.name", "T"]));
    ok(git_in(&base, &work, &["config", "user.email", "t@x"]));
    let (v, questions) = ask(&work);
    assert_eq!(v["git_identity"]["name"], "T");
    assert_eq!(questions.len(), 8, "{questions:?}");
    assert!(
        !questions.iter().any(|q| q.contains("identity")),
        "{questions:?}"
    );

    // Set up: nothing left to ask.
    ok(run_in(
        &base,
        &work,
        &[
            "init",
            "shop",
            "--author",
            "A",
            "--email",
            "a@x",
            "--no-hooks",
        ],
    ));
    assert!(ask(&work).1.is_empty());
    let _ = std::fs::remove_dir_all(&base);
}

/// FEAT-194 R-2: setup asks the cadence third, after the process, and names the preview; the
/// preview runs before there is a board, each cadence gives its own model, and the model the board
/// then follows is the one previewed.
#[test]
fn setup_asks_cadence_and_shows_git_model() {
    let (base, work) = togaf_scratch("cadence-ask");
    let ok = |o: Output| {
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        o
    };
    ok(git_in(&base, &work, &["init", "-q", "-b", "main"]));
    ok(git_in(
        &base,
        &work,
        &[
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            "[no-ref] initial commit",
        ],
    ));
    let json = |args: &[&str]| -> serde_json::Value {
        serde_json::from_slice(&ok(run_in(&base, &work, args)).stdout).unwrap()
    };

    let asked = json(&["where", "--json"]);
    let questions = asked["ask_the_user"].as_array().unwrap();
    // FTR-005: the facts and the catalog questions make nine.
    assert_eq!(questions.len(), 9, "{questions:?}");
    let cadence = questions[2].as_str().unwrap();
    assert!(
        cadence.contains("sprints and releases")
            && cadence.contains("after the process")
            && cadence.contains("kanbanr git model"),
        "{cadence}"
    );

    // No board yet: the preview still answers.
    let preview = json(&[
        "git",
        "model",
        "--sprints",
        "on",
        "--releases",
        "off",
        "--json",
    ]);
    assert_eq!(preview["line"], "sprint/<SP>");
    assert_eq!(preview["branch_from"], "sprint/<SP>");
    assert_eq!(preview["production_at"], "sprint_close");
    assert_eq!(preview["pushes"], "you");
    assert!(
        !work.join("data").exists(),
        "a preview must not make a board"
    );

    let mut seen = std::collections::BTreeSet::new();
    for s in ["on", "off"] {
        for r in ["on", "off"] {
            let v = json(&["git", "model", "--sprints", s, "--releases", r, "--json"]);
            seen.insert(v.to_string());
        }
    }
    assert_eq!(seen.len(), 4, "each cadence gives its own model");

    // Applied: the board's model is the one previewed.
    ok(run_in(
        &base,
        &work,
        &[
            "init",
            "shop",
            "--author",
            "A",
            "--email",
            "a@x",
            "--no-hooks",
        ],
    ));
    ok(run_in(
        &base,
        &work,
        &["config", "cadence", "--sprints", "on"],
    ));
    let applied = json(&["git", "model", "--json"]);
    for k in [
        "topology",
        "line",
        "branch_from",
        "production_at",
        "kanbanr_merges",
        "automated",
        "pushes",
    ] {
        assert_eq!(applied[k], preview[k], "{k}");
    }
    let _ = std::fs::remove_dir_all(&base);
}

/// DEF-042 R-1: setup with sprints or releases on leaves the git model on, the preview says so,
/// the person's `off` is kept, and a project that already had one of them is not changed.
#[test]
fn setup_with_sprints_and_releases_on_leaves_the_git_model_on() {
    let (base, work) = togaf_scratch("setup-git-model");
    let ok = |o: Output| {
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        o
    };
    ok(git_in(&base, &work, &["init", "-q", "-b", "main"]));
    ok(git_in(
        &base,
        &work,
        &[
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            "[no-ref] initial commit",
        ],
    ));
    let json = |args: &[&str]| -> serde_json::Value {
        serde_json::from_slice(&ok(run_in(&base, &work, args)).stdout).unwrap()
    };

    // (a) The preview, before any board, says what setup will do.
    let on = json(&[
        "git",
        "model",
        "--sprints",
        "on",
        "--releases",
        "on",
        "--json",
    ]);
    assert_eq!(on["automated"], true, "{on}");
    let off = json(&[
        "git",
        "model",
        "--sprints",
        "off",
        "--releases",
        "off",
        "--json",
    ]);
    assert_eq!(off["automated"], false, "{off}");

    // (b) The setup plan's commands leave it on.
    ok(run_in(
        &base,
        &work,
        &[
            "init",
            "shop",
            "--author",
            "A",
            "--email",
            "a@x",
            "--no-hooks",
        ],
    ));
    ok(run_in(
        &base,
        &work,
        &["config", "workflow", "--preset", "agile"],
    ));
    let out = ok(run_in(
        &base,
        &work,
        &["config", "cadence", "--sprints", "on", "--releases", "on"],
    ));
    assert!(
        String::from_utf8_lossy(&out.stdout).contains("git model on"),
        "{}",
        String::from_utf8_lossy(&out.stdout)
    );
    assert_eq!(json(&["git", "model", "--json"])["automated"], true);

    // (c) The person's `off` survives applying the process again.
    ok(run_in(
        &base,
        &work,
        &["config", "cadence", "--git-model", "off"],
    ));
    ok(run_in(
        &base,
        &work,
        &["config", "workflow", "--preset", "agile"],
    ));
    assert_eq!(json(&["git", "model", "--json"])["automated"], false);
    let _ = std::fs::remove_dir_all(&base);

    // (d) A project that already had sprints is not changed by turning releases on.
    let (base, work) = togaf_scratch("setup-git-model-d");
    ok(git_in(&base, &work, &["init", "-q", "-b", "main"]));
    ok(git_in(
        &base,
        &work,
        &[
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            "[no-ref] initial commit",
        ],
    ));
    ok(run_in(
        &base,
        &work,
        &[
            "init",
            "shop",
            "--author",
            "A",
            "--email",
            "a@x",
            "--no-hooks",
        ],
    ));
    ok(run_in(
        &base,
        &work,
        &["config", "cadence", "--sprints", "on", "--git-model", "off"],
    ));
    ok(run_in(
        &base,
        &work,
        &["config", "cadence", "--releases", "on"],
    ));
    let json = |args: &[&str]| -> serde_json::Value {
        serde_json::from_slice(&ok(run_in(&base, &work, args)).stdout).unwrap()
    };
    assert_eq!(json(&["git", "model", "--json"])["automated"], false);
    let _ = std::fs::remove_dir_all(&base);
}

/// DEF-042: `process check` warns, without refusing, of a path that skips the integrate stage.
#[test]
fn process_check_warns_of_a_path_that_skips_the_integrate_stage() {
    let (base, work) = togaf_scratch("process-check-integrate");
    let ok = |o: Output| {
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        o
    };
    ok(git_in(&base, &work, &["init", "-q", "-b", "main"]));
    ok(git_in(
        &base,
        &work,
        &[
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            "[no-ref] initial commit",
        ],
    ));
    ok(run_in(
        &base,
        &work,
        &[
            "init",
            "shop",
            "--author",
            "A",
            "--email",
            "a@x",
            "--no-hooks",
        ],
    ));
    ok(run_in(
        &base,
        &work,
        &["config", "workflow", "--preset", "agile"],
    ));
    let export = ok(run_in(&base, &work, &["config", "workflow", "--export"])).stdout;
    let text = String::from_utf8(export).unwrap();
    // The built-in process is clean.
    let file = base.join("agile.yaml");
    std::fs::write(&file, &text).unwrap();
    let out = ok(run_in(
        &base,
        &work,
        &["process", "check", file.to_str().unwrap()],
    ));
    assert!(!String::from_utf8_lossy(&out.stdout).contains("warning:"));
    // A chore path without Review is a warning, and the check still passes.
    let skipping = text.replace(
        "    - Test\n    - Review\n    - Released",
        "    - Test\n    - Released",
    );
    assert_ne!(skipping, text, "the chore path was not found in the export");
    std::fs::write(&file, skipping).unwrap();
    let out = ok(run_in(
        &base,
        &work,
        &["process", "check", file.to_str().unwrap()],
    ));
    let said = String::from_utf8_lossy(&out.stdout);
    assert!(
        said.contains("warning:") && said.contains("chore path never enters Review"),
        "{said}"
    );
    let _ = std::fs::remove_dir_all(&base);
}

/// FEAT-182: a sign-off can be withdrawn from the CLI with a reason, never without one, and the
/// brief then says it was withdrawn and why.
#[test]
fn cli_signoff_withdraw_round_trip() {
    let (base, work) = togaf_scratch("signoff-withdraw");
    togaf_board(&base, &work);
    let ok = |o: Output| {
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        o
    };
    ok(run_in(
        &base,
        &work,
        &["signoff", "FEAT-001", "design-review"],
    ));
    let refused = run_in(
        &base,
        &work,
        &["signoff", "FEAT-001", "design-review", "--withdraw"],
    );
    assert!(!refused.status.success(), "a withdrawal needs --reason");
    let said = String::from_utf8(
        ok(run_in(
            &base,
            &work,
            &[
                "signoff",
                "FEAT-001",
                "design-review",
                "--withdraw",
                "--reason",
                "given for the old design",
            ],
        ))
        .stdout,
    )
    .unwrap();
    assert!(
        said.contains("sign-off 'design-review' withdrawn"),
        "{said}"
    );
    let shown =
        String::from_utf8(ok(run_in(&base, &work, &["feature", "show", "FEAT-001"])).stdout)
            .unwrap();
    assert!(
        shown.contains("Sign-off `design-review` withdrawn")
            && shown.contains("given for the old design"),
        "{shown}"
    );
    let _ = std::fs::remove_dir_all(&base);
}

/// DEF-008 R-4: defining an item from a file that leaves out its history keeps the approval, the
/// approval history and the sign-offs, which then read as lapsed rather than gone.
#[test]
fn feature_define_from_a_file_keeps_history() {
    let (base, work) = togaf_scratch("define-keeps-history");
    togaf_board(&base, &work);
    let ok = |o: Output| {
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        o
    };
    let show = || -> serde_json::Value {
        let out = ok(run_in(
            &base,
            &work,
            &["feature", "show", "FEAT-001", "--json"],
        ));
        serde_json::from_slice(&out.stdout).unwrap()
    };
    ok(run_in(
        &base,
        &work,
        &["signoff", "FEAT-001", "design-review"],
    ));
    let before = show();
    let held = |v: &serde_json::Value, key: &str| v["definition"][key].as_array().map(Vec::len);
    assert!(held(&before, "approvals").unwrap_or(0) >= 1, "{before}");
    assert_eq!(held(&before, "signoffs"), Some(1), "{before}");

    let file = base.join("redefined.yaml");
    std::fs::write(&file, "statement: A different statement entirely\n").unwrap();
    ok(run_in(
        &base,
        &work,
        &[
            "feature",
            "define",
            "FEAT-001",
            "--file",
            file.to_str().unwrap(),
        ],
    ));
    let after = show();
    for key in ["approvals", "signoffs", "approval"] {
        assert_eq!(
            after["definition"][key], before["definition"][key],
            "{key}: {after}"
        );
    }
    let _ = std::fs::remove_dir_all(&base);
}

/// FEAT-192 R-1: inside a linked git worktree (`.claude/worktrees/w1`), the committed marker's
/// relative board path is resolved from the main worktree, so commands find the board with no
/// extra environment variables.
#[test]
fn marker_resolves_from_linked_worktree() {
    let (base, work) = togaf_scratch("worktree");
    let ok = |o: Output| {
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        o
    };
    ok(git_in(&base, &work, &["init", "-q", "-b", "main"]));
    ok(run_in(
        &base,
        &work,
        &[
            "init",
            "shop",
            "--author",
            "A",
            "--email",
            "a@x",
            "--no-hooks",
        ],
    ));
    // The marker is committed, as in a real repository, so the worktree checks out its own copy.
    ok(git_in(&base, &work, &["add", ".kanbanr"]));
    ok(git_in(
        &base,
        &work,
        &["commit", "-q", "-m", "[no-ref] marker"],
    ));
    let main_board = String::from_utf8(ok(run_in(&base, &work, &["where"])).stdout).unwrap();
    ok(git_in(
        &base,
        &work,
        &["worktree", "add", "-q", ".claude/worktrees/w1", "-b", "w1"],
    ));
    let wt = work.join(".claude").join("worktrees").join("w1");
    assert!(
        wt.join(".kanbanr").is_file(),
        "the worktree has its own marker"
    );

    let from_wt = String::from_utf8(ok(run_in(&base, &wt, &["where"])).stdout).unwrap();
    assert_eq!(
        from_wt.trim(),
        main_board.trim(),
        "the main board, found from the worktree"
    );
    let board = String::from_utf8(ok(run_in(&base, &wt, &["board"])).stdout).unwrap();
    assert!(
        board.contains("# shop board") || board.contains("board"),
        "{board}"
    );
    let _ = std::fs::remove_dir_all(&base);
}

/// FEAT-188: `process checks` lists the stage roles a gate can hold or be addressed by, in text and
/// JSON, without a board.
#[test]
fn process_checks_lists_roles() {
    let (base, _work) = togaf_scratch("checks-roles");
    let empty = base.join("empty");
    std::fs::create_dir_all(&empty).unwrap();
    let out = run_in(&base, &empty, &["process", "checks"]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let text = String::from_utf8_lossy(&out.stdout);
    for role in ["design", "build", "integrate", "release"] {
        assert!(text.contains(&format!("\n{role}")), "{role}: {text}");
    }
    let json = run_in(&base, &empty, &["process", "checks", "--json"]);
    let v: serde_json::Value = serde_json::from_slice(&json.stdout).unwrap();
    assert_eq!(v["roles"].as_array().unwrap().len(), 4);
    assert_eq!(v["roles"][1]["role"], "build");
    let _ = std::fs::remove_dir_all(&base);
}

/// A code repository on `main` with one commit and its own commit identity, beside a board with
/// releases on and `v1.0.0` added — the shape FEAT-183's promotions act on.
fn release_scratch(tag: &str) -> (std::path::PathBuf, std::path::PathBuf) {
    release_scratch_with(tag, true)
}

/// As [`release_scratch`]; with `old_stages` false, the stages are the ones releases get when
/// turned on (FTR-020), not the four the other tests walk through.
fn release_scratch_with(tag: &str, old_stages: bool) -> (std::path::PathBuf, std::path::PathBuf) {
    let (base, work) = togaf_scratch(tag);
    let ok = |o: Output| {
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        o
    };
    ok(git_in(&base, &work, &["init", "-q", "-b", "main"]));
    // The tag is made by the person's own git, so the repository needs someone to author it.
    ok(git_in(&base, &work, &["config", "user.name", "T"]));
    ok(git_in(&base, &work, &["config", "user.email", "t@x"]));
    // The tests read files back byte for byte; Windows's git would check them out with CRLF
    // (FEAT-208). The setting is the repository's, so kanbanr's own git honours it too.
    ok(git_in(&base, &work, &["config", "core.autocrlf", "false"]));
    std::fs::write(work.join("app.txt"), "v0\n").unwrap();
    ok(git_in(&base, &work, &["add", "app.txt"]));
    ok(git_in(
        &base,
        &work,
        &["commit", "-q", "-m", "[no-ref] base"],
    ));
    ok(run_in(
        &base,
        &work,
        &[
            "init",
            "shop",
            "--author",
            "A",
            "--email",
            "a@x",
            "--no-hooks",
        ],
    ));
    ok(run_in(
        &base,
        &work,
        &[
            "config",
            "cadence",
            "--releases",
            "on",
            "--git-model",
            "off",
        ],
    ));
    if old_stages {
        ok(run_in(
            &base,
            &work,
            &[
                "config",
                "cadence",
                "--release-stages",
                "candidate,test,staging,production",
            ],
        ));
    }
    ok(run_in(&base, &work, &["release", "add", "v1.0.0"]));
    // A release with nothing planned into it is never promoted (FEAT-212 R-17).
    ok(run_in(
        &base,
        &work,
        &["milestone", "add", "--name", "M", "--code", "MS-001"],
    ));
    plan_finished_item(&base, &work, "v1.0.0");
    (base, work)
}

/// A finished item, planned into `version`: a release with nothing planned into it is never
/// promoted (FEAT-212 R-17). Needs milestone MS-001.
fn plan_finished_item(base: &std::path::Path, work: &std::path::Path, version: &str) -> String {
    let ok = |o: Output| {
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        o
    };
    let made = ok(run_in(
        base,
        work,
        &[
            "--json",
            "feature",
            "add",
            "--title",
            &format!("Ships in {version}"),
            "--milestone",
            "MS-001",
        ],
    ));
    let made: serde_json::Value = serde_json::from_slice(&made.stdout).unwrap();
    let code = made["code"].as_str().unwrap().to_string();
    ok(run_in(base, work, &["move", &code, "In Progress"]));
    ok(run_in(base, work, &["move", &code, "Completed"]));
    ok(run_in(base, work, &["release", "plan", version, &code]));
    code
}

/// DEF-019 R-8: a sign-off on an item planned into an uncut release leaves it in place and the
/// CLI names the release and the end status.
#[test]
fn signoff_release_says_the_item_waits_for_the_cut() {
    let (base, work) = togaf_scratch("waits-for-cut");
    let ok = |o: Output| {
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        o
    };
    ok(run_in(
        &base,
        &work,
        &[
            "init",
            "shop",
            "--author",
            "A",
            "--email",
            "a@x",
            "--no-hooks",
        ],
    ));
    // The test's own board, never the repository's.
    // path-compare: ok, the L-41 guard: the scratch folder is built from the same unresolved temp_dir()
    assert!(work.starts_with(std::env::temp_dir()));
    ok(run_in(
        &base,
        &work,
        &[
            "config",
            "cadence",
            "--releases",
            "on",
            "--git-model",
            "off",
        ],
    ));
    ok(run_in(&base, &work, &["release", "add", "v0.1.0"]));
    ok(run_in(
        &base,
        &work,
        &["milestone", "add", "--name", "M", "--code", "MS-001"],
    ));
    let made = ok(run_in(
        &base,
        &work,
        &[
            "--json",
            "feature",
            "add",
            "--title",
            "Waits",
            "--milestone",
            "MS-001",
        ],
    ));
    let made: serde_json::Value = serde_json::from_slice(&made.stdout).unwrap();
    let code = made["code"].as_str().unwrap().to_string();
    let def = base.join("def.yaml");
    std::fs::write(&def, "statement: Waits for the cut\n").unwrap();
    ok(run_in(
        &base,
        &work,
        &["feature", "define", &code, "--file", def.to_str().unwrap()],
    ));
    ok(run_in(&base, &work, &["move", &code, "In Progress"]));
    ok(run_in(
        &base,
        &work,
        &["todo", "add", &code, "--description", "work"],
    ));
    ok(run_in(
        &base,
        &work,
        &["task", "add", &code, "TL-001", "--text", "one"],
    ));
    ok(run_in(&base, &work, &["release", "plan", "v0.1.0", &code]));

    let o = ok(run_in(
        &base,
        &work,
        &["task", "state", &code, "TL-001", "T1", "Completed"],
    ));
    let said = String::from_utf8_lossy(&o.stderr).to_string();
    assert!(
        said.contains("v0.1.0") && said.contains("has not been cut"),
        "{said}"
    );

    let o = ok(run_in(&base, &work, &["signoff", &code, "release"]));
    let said = String::from_utf8_lossy(&o.stderr).to_string();
    assert!(
        said.contains("v0.1.0") && said.contains("has not been cut") && said.contains("Completed"),
        "{said}"
    );
    let shown = ok(run_in(&base, &work, &["--json", "feature", "show", &code]));
    let shown: serde_json::Value = serde_json::from_slice(&shown.stdout).unwrap();
    assert_eq!(shown["status"], "In Progress", "{shown}");
    let _ = std::fs::remove_dir_all(&base);
}

/// A TOGAF board with the charter adopted, a release v1.0.0 with stages candidate and production,
/// and one item per entry of `stages`, each planned into v1.0.0 and walked there with an override
/// (a fixture: no gate is the subject). Returns the item codes.
fn togaf_release_board(
    base: &std::path::Path,
    work: &std::path::Path,
    stages: &[&str],
) -> Vec<String> {
    let ok = |o: Output| {
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        o
    };
    // The test's own board, never the repository's.
    // path-compare: ok, the L-41 guard: the scratch folder is built from the same unresolved temp_dir()
    assert!(work.starts_with(std::env::temp_dir()));
    ok(git_in(base, work, &["init", "-q", "-b", "main"]));
    ok(git_in(base, work, &["config", "user.name", "T"]));
    ok(git_in(base, work, &["config", "user.email", "t@x"]));
    std::fs::write(work.join("app.txt"), "v0\n").unwrap();
    ok(git_in(base, work, &["add", "app.txt"]));
    ok(git_in(base, work, &["commit", "-q", "-m", "[no-ref] base"]));
    let init = [
        "init",
        "shop",
        "--author",
        "A",
        "--email",
        "a@x",
        "--no-hooks",
    ];
    ok(run_in(base, work, &init));
    ok(run_in(
        base,
        work,
        &["config", "workflow", "--preset", "togaf"],
    ));
    let charter = base.join("charter.yaml");
    std::fs::write(
        &charter,
        "purpose: p\ngoals:\n  - statement: g\n    measure: m\n",
    )
    .unwrap();
    ok(run_in(
        base,
        work,
        &["charter", "set", "--file", charter.to_str().unwrap()],
    ));
    ok(run_in(
        base,
        work,
        &[
            "config",
            "cadence",
            "--releases",
            "on",
            "--git-model",
            "off",
        ],
    ));
    ok(run_in(
        base,
        work,
        &[
            "config",
            "cadence",
            "--release-stages",
            "candidate,production",
        ],
    ));
    ok(run_in(base, work, &["release", "add", "v1.0.0"]));
    ok(run_in(
        base,
        work,
        &["milestone", "add", "--name", "M", "--code", "MS-001"],
    ));
    let mut codes = Vec::new();
    for (n, stage) in stages.iter().enumerate() {
        let made = ok(run_in(
            base,
            work,
            &[
                "--json",
                "feature",
                "add",
                "--title",
                &format!("Item {n}"),
                "--milestone",
                "MS-001",
            ],
        ));
        let made: serde_json::Value = serde_json::from_slice(&made.stdout).unwrap();
        let code = made["code"].as_str().unwrap().to_string();
        for phase in [
            "Business Arch",
            "System Design",
            "Implementation",
            "Migration",
        ] {
            ok(run_in(
                base,
                work,
                &["move", &code, phase, "--override", "fixture"],
            ));
            if phase == *stage {
                break;
            }
        }
        ok(run_in(base, work, &["release", "plan", "v1.0.0", &code]));
        codes.push(code);
    }
    codes
}

/// DEF-029 R-1: promoting into the stage that tags is refused while an item whose code is merged
/// would be carried over; the refusal names it, the sign-off it lacks and the way out, and nothing
/// moves. Unfinished work does not hold the promotion.
#[test]
fn release_promote_names_the_merged_item_and_what_it_lacks() {
    let (base, work) = togaf_scratch("held-merged");
    let codes = togaf_release_board(&base, &work, &["Migration", "Implementation"]);
    let (merged, early) = (&codes[0], &codes[1]);
    let ok = |o: Output| {
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    };
    ok(run_in(
        &base,
        &work,
        &["release", "promote", "v1.0.0", "candidate"],
    ));
    let held = run_in(
        &base,
        &work,
        &["release", "promote", "v1.0.0", "production"],
    );
    assert!(!held.status.success(), "the promotion is held");
    let said = String::from_utf8_lossy(&held.stderr).to_string();
    assert!(said.contains(merged.as_str()), "{said}");
    assert!(!said.contains(early.as_str()), "{said}");
    assert!(said.contains("release"), "names the sign-off: {said}");
    assert!(said.contains("Review page"), "{said}");
    assert!(said.contains(&format!("kanbanr check {merged}")), "{said}");
    let rel = release_json(&base, &work, "v1.0.0");
    assert_eq!(rel["state"], "planned", "{rel}");
    assert_eq!(rel["stage"], "candidate", "{rel}");
    assert!(
        !git_in(&base, &work, &["tag", "-l", "v1.0.0"])
            .stdout
            .iter()
            .any(|_| true),
        "no tag was made"
    );
    let _ = std::fs::remove_dir_all(&base);
}

/// DEF-029 R-5: `release plan` says, in the same reply, which of the items it planned are in no
/// sprint while one runs, and the command that plans them in; it plans nothing into the sprint.
#[test]
fn release_plan_says_which_items_are_in_no_sprint() {
    let (base, work) = togaf_scratch("plan-no-sprint");
    let ok = |o: Output| {
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        String::from_utf8(o.stdout).unwrap()
    };
    // The test's own board, never the repository's.
    // path-compare: ok, the L-41 guard: the scratch folder is built from the same unresolved temp_dir()
    assert!(work.starts_with(std::env::temp_dir()));
    let init = [
        "init",
        "shop",
        "--author",
        "A",
        "--email",
        "a@x",
        "--no-hooks",
    ];
    ok(run_in(&base, &work, &init));
    ok(run_in(
        &base,
        &work,
        &[
            "config",
            "cadence",
            "--releases",
            "on",
            "--git-model",
            "off",
        ],
    ));
    ok(run_in(
        &base,
        &work,
        &["config", "cadence", "--sprints", "on"],
    ));
    ok(run_in(&base, &work, &["release", "add", "v1.0.0"]));
    ok(run_in(
        &base,
        &work,
        &["milestone", "add", "--name", "M", "--code", "MS-001"],
    ));
    let add = |title: &str| {
        let made = ok(run_in(
            &base,
            &work,
            &[
                "--json",
                "feature",
                "add",
                "--title",
                title,
                "--milestone",
                "MS-001",
            ],
        ));
        let made: serde_json::Value = serde_json::from_str(&made).unwrap();
        made["code"].as_str().unwrap().to_string()
    };
    let (inside, outside) = (add("In the sprint"), add("Left out"));
    ok(run_in(
        &base,
        &work,
        &["sprint", "add", "--start", "2026-10-05"],
    ));
    ok(run_in(&base, &work, &["sprint", "plan", "SP-001", &inside]));
    // No sprint runs: nothing to say.
    let said = ok(run_in(
        &base,
        &work,
        &["release", "plan", "v1.0.0", &inside],
    ));
    assert!(!said.contains("no sprint"), "{said}");
    ok(run_in(&base, &work, &["sprint", "start", "SP-001"]));
    let said = ok(run_in(
        &base,
        &work,
        &["release", "plan", "v1.0.0", &inside, &outside],
    ));
    assert!(
        said.contains(&format!(
            "{outside} is in no sprint and SP-001 is running: kanbanr sprint plan SP-001 {outside}"
        )),
        "{said}"
    );
    assert!(
        !said.contains(&format!("{inside} is in no sprint")),
        "{said}"
    );
    let shown = ok(run_in(
        &base,
        &work,
        &["--json", "feature", "show", &outside],
    ));
    let shown: serde_json::Value = serde_json::from_str(&shown).unwrap();
    assert!(
        shown["sprint"].is_null(),
        "not planned into the sprint: {shown}"
    );
    let _ = std::fs::remove_dir_all(&base);
}

/// The commit a name points at in the scratch repository, or "" when it names none.
fn rev(base: &std::path::Path, work: &std::path::Path, name: &str) -> String {
    let o = git_in(base, work, &["rev-parse", "--verify", "--quiet", name]);
    String::from_utf8_lossy(&o.stdout).trim().to_string()
}

/// Commit a change to `app.txt` on `branch`, leaving `main` checked out afterwards.
fn commit_on(base: &std::path::Path, work: &std::path::Path, branch: &str, content: &str) {
    assert!(
        git_in(base, work, &["checkout", "-q", branch])
            .status
            .success()
    );
    std::fs::write(work.join("app.txt"), content).unwrap();
    assert!(
        git_in(base, work, &["commit", "-q", "-am", "[no-ref] change"])
            .status
            .success()
    );
    assert!(
        git_in(base, work, &["checkout", "-q", "main"])
            .status
            .success()
    );
}

fn release_json(
    base: &std::path::Path,
    work: &std::path::Path,
    version: &str,
) -> serde_json::Value {
    let o = run_in(base, work, &["--json", "release", "list"]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let all: Vec<serde_json::Value> = serde_json::from_slice(&o.stdout).unwrap();
    all.into_iter()
        .find(|r| r["version"] == version)
        .expect("the release is listed")
}

/// FEAT-183 R-2: promoting a release to candidate makes `release/<VERSION>` from the integration
/// branch — the repository's default when the project names none — without checking it out.
#[test]
fn promote_candidate_creates_branch() {
    let (base, work) = release_scratch("promote-candidate");
    let o = run_in(&base, &work, &["release", "promote", "v1.0.0"]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let said = String::from_utf8_lossy(&o.stdout);
    assert!(said.contains("v1.0.0 -> candidate"), "{said}");
    assert!(said.contains("created release/v1.0.0"), "{said}");
    assert_eq!(
        rev(&base, &work, "release/v1.0.0"),
        rev(&base, &work, "main")
    );
    let head = git_in(&base, &work, &["symbolic-ref", "--short", "HEAD"]);
    assert_eq!(String::from_utf8_lossy(&head.stdout).trim(), "main");
    let r = release_json(&base, &work, "v1.0.0");
    assert_eq!(r["stage"], "candidate");
    assert_eq!(r["branch"], "release/v1.0.0");
    assert_eq!(
        r["stages"][0]["by"], "A",
        "the board's commit identity moved it"
    );

    // A named integration branch is where the next one comes from.
    assert!(
        git_in(&base, &work, &["branch", "develop"])
            .status
            .success()
    );
    commit_on(&base, &work, "develop", "on develop\n");
    let o = run_in(
        &base,
        &work,
        &["config", "cadence", "--integration-branch", "develop"],
    );
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    // FEAT-212 R-17: planned into before it is promoted, so `add --branch` becomes add, plan,
    // promote.
    let o = run_in(&base, &work, &["release", "add", "v1.1.0"]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    plan_finished_item(&base, &work, "v1.1.0");
    let o = run_in(&base, &work, &["release", "promote", "v1.1.0"]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    assert_eq!(
        rev(&base, &work, "release/v1.1.0"),
        rev(&base, &work, "develop")
    );

    // An existing branch of that name is refused, and the board does not move.
    assert!(
        git_in(&base, &work, &["branch", "release/v2.0.0"])
            .status
            .success()
    );
    assert!(
        run_in(&base, &work, &["release", "add", "v2.0.0"])
            .status
            .success()
    );
    plan_finished_item(&base, &work, "v2.0.0");
    let o = run_in(&base, &work, &["release", "promote", "v2.0.0", "candidate"]);
    assert!(!o.status.success());
    assert!(String::from_utf8_lossy(&o.stderr).contains("already exists"));
    assert!(release_json(&base, &work, "v2.0.0").get("stage").is_none());

    // Outside any code repository, the stage that needs one is refused, saying why.
    let board = String::from_utf8(run_in(&base, &work, &["where"]).stdout).unwrap();
    let elsewhere = base.join("elsewhere");
    std::fs::create_dir_all(&elsewhere).unwrap();
    std::fs::write(
        elsewhere.join(".kanbanr"),
        format!("project: shop\ndata_dir: {}\n", board.trim()),
    )
    .unwrap();
    // FEAT-212 R-17: planned into before it is promoted.
    assert!(
        run_in(&base, &elsewhere, &["release", "add", "v3.0.0"])
            .status
            .success()
    );
    plan_finished_item(&base, &elsewhere, "v3.0.0");
    let o = run_in(&base, &elsewhere, &["release", "promote", "v3.0.0"]);
    assert!(!o.status.success());
    let why = String::from_utf8_lossy(&o.stderr);
    assert!(why.contains("needs the code repository"), "{why}");
    let _ = std::fs::remove_dir_all(&base);
}

/// FEAT-183 R-3: promoting to production cuts the release, tags its tip with the version and
/// brings main to exactly that commit; `cut --tag` does the same.
#[test]
fn promote_production_cuts_tags_merges() {
    let (base, work) = release_scratch("promote-production");
    let ok = |o: Output| {
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        o
    };
    ok(run_in(&base, &work, &["release", "promote", "v1.0.0"]));
    commit_on(&base, &work, "release/v1.0.0", "fixed on the release\n");
    ok(run_in(
        &base,
        &work,
        &["release", "promote", "v1.0.0", "staging"],
    ));
    let o = ok(run_in(
        &base,
        &work,
        &["release", "promote", "v1.0.0", "production"],
    ));
    let said = String::from_utf8_lossy(&o.stdout);
    assert!(
        said.contains("tagged v1.0.0, main fast-forwarded to it"),
        "{said}"
    );
    let tip = rev(&base, &work, "release/v1.0.0");
    assert_eq!(rev(&base, &work, "v1.0.0^{commit}"), tip);
    assert_eq!(rev(&base, &work, "main"), tip);
    assert_eq!(
        std::fs::read_to_string(work.join("app.txt")).unwrap(),
        "fixed on the release\n",
        "the checked-out main moved with its files"
    );
    let r = release_json(&base, &work, "v1.0.0");
    assert_eq!(
        (r["state"].as_str(), r["stage"].as_str()),
        (Some("shipped"), Some("production"))
    );
    assert_eq!(r["notes_doc"], "releases/v1.0.0.md");
    let docs = ok(run_in(&base, &work, &["doc", "list"]));
    assert!(String::from_utf8_lossy(&docs.stdout).contains("releases/v1.0.0.md"));
    let moves: Vec<&str> = r["stages"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|c| c["stage"].as_str())
        .collect();
    assert_eq!(moves, ["candidate", "staging", "production"]);

    // `cut --tag` is the same promotion.
    // FEAT-212 R-17: planned into before it is promoted.
    ok(run_in(&base, &work, &["release", "add", "v1.1.0"]));
    plan_finished_item(&base, &work, "v1.1.0");
    ok(run_in(&base, &work, &["release", "promote", "v1.1.0"]));
    commit_on(&base, &work, "release/v1.1.0", "v1.1\n");
    ok(run_in(&base, &work, &["release", "cut", "v1.1.0", "--tag"]));
    assert_eq!(
        rev(&base, &work, "main"),
        rev(&base, &work, "release/v1.1.0")
    );
    assert_eq!(
        rev(&base, &work, "v1.1.0^{commit}"),
        rev(&base, &work, "main")
    );
    assert_eq!(release_json(&base, &work, "v1.1.0")["state"], "shipped");
    let _ = std::fs::remove_dir_all(&base);
}

/// FEAT-183 R-4: when main has commits the release lacks — here, a conflicting change to the same
/// file — production is refused and nothing changes: not the board, not a tag, not main.
#[test]
fn promote_production_refuses_unclean_merge() {
    let (base, work) = release_scratch("promote-unclean");
    let ok = |o: Output| {
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        o
    };
    ok(run_in(&base, &work, &["release", "promote", "v1.0.0"]));
    commit_on(&base, &work, "release/v1.0.0", "the release's line\n");
    commit_on(&base, &work, "main", "main's line\n");
    let main_before = rev(&base, &work, "main");
    let board = std::path::PathBuf::from(
        String::from_utf8(ok(run_in(&base, &work, &["where"])).stdout)
            .unwrap()
            .trim(),
    );
    let shop = board.join("projects").join("shop");
    let releases = || std::fs::read_to_string(shop.join("releases.yaml")).unwrap();
    let before = releases();

    let o = run_in(
        &base,
        &work,
        &["release", "promote", "v1.0.0", "production"],
    );
    assert!(
        !o.status.success(),
        "a release missing main's commits is refused"
    );
    let why = String::from_utf8_lossy(&o.stderr);
    assert!(
        why.contains("main has commits release/v1.0.0 lacks"),
        "{why}"
    );
    assert!(why.contains("nothing was changed"), "{why}");
    assert_eq!(rev(&base, &work, "main"), main_before, "main did not move");
    assert_eq!(rev(&base, &work, "v1.0.0"), "", "no tag was made");
    assert_eq!(releases(), before, "the board's releases are untouched");
    let r = release_json(&base, &work, "v1.0.0");
    assert_eq!(
        (r["state"].as_str(), r["stage"].as_str()),
        (Some("planned"), Some("candidate"))
    );
    let notes = ok(run_in(&base, &work, &["doc", "list"]));
    assert!(
        !String::from_utf8_lossy(&notes.stdout).contains("v1.0.0"),
        "no notes were written"
    );
    let _ = std::fs::remove_dir_all(&base);
}

/// Every file under `dir`, with its bytes, to show nothing was written.
fn snapshot(dir: &std::path::Path) -> Vec<(std::path::PathBuf, Vec<u8>)> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for entry in std::fs::read_dir(&d).into_iter().flatten().flatten() {
            let p = entry.path();
            if p.is_dir() {
                stack.push(p);
            } else {
                out.push((p.clone(), std::fs::read(&p).unwrap()));
            }
        }
    }
    out.sort();
    out
}

/// FEAT-195 R-1: under the fence, a board outside the temporary directory is refused before it is
/// read or written. The board here is made with plain file writes, never through kanbanr, in the
/// build tree — exactly where the test that reached the real board kept its scratch folder.
#[test]
fn board_outside_the_fence_is_refused() {
    let outside = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("fenced-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&outside);
    let data = outside.join("data");
    std::fs::create_dir_all(data.join("projects").join("shop")).unwrap();
    std::fs::write(
        data.join("projects").join("shop").join("config.yaml"),
        "name: shop\n",
    )
    .unwrap();
    let before = snapshot(&outside);

    for args in [
        vec!["board", "--project", "shop"],
        vec![
            "init",
            "shop",
            "--author",
            "A",
            "--email",
            "a@x",
            "--no-hooks",
        ],
        vec!["identity", "--name", "A", "--email", "a@x"],
    ] {
        let mut full: Vec<&str> = args.clone();
        full.extend(["--data-dir", data.to_str().unwrap()]);
        let out = Command::new(cli())
            .args(&full)
            .current_dir(&outside)
            .env("KANBANR_BOARD_FENCE", "temp")
            .env_remove("KANBANR_DATA_DIR")
            .stdin(std::process::Stdio::null())
            .output()
            .expect("run kanbanr CLI");
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(!out.status.success(), "{args:?} ran outside the fence");
        assert!(
            err.contains("outside KANBANR_BOARD_FENCE"),
            "{args:?}: {err}"
        );
    }
    assert_eq!(
        snapshot(&outside),
        before,
        "nothing outside the fence was touched"
    );
    let _ = std::fs::remove_dir_all(&outside);
}

/// FEAT-195 R-2: every test runs fenced to the temporary directory (api/.cargo/config.toml), and
/// no test keeps its scratch folder in the build tree, which sits under this repository's marker.
#[test]
fn tests_run_inside_the_fence() {
    assert_eq!(
        std::env::var("KANBANR_BOARD_FENCE").as_deref(),
        Ok("temp"),
        "cargo sets the fence for every test"
    );
    let (base, work) = togaf_scratch("fence-check");
    // path-compare: ok, the L-41 guard: the scratch folder is built from the same unresolved temp_dir()
    assert!(work.starts_with(std::env::temp_dir()), "{}", work.display());
    let _ = std::fs::remove_dir_all(&base);

    // Only the refusal test above may name the build tree, and only to stand outside the fence.
    let in_tree = concat!("env!(\"CARGO_TARGET", "_TMPDIR\")");
    for (name, source) in [
        ("local_mode.rs", include_str!("local_mode.rs")),
        ("view_daemon.rs", include_str!("view_daemon.rs")),
        ("integration.rs", include_str!("integration.rs")),
    ] {
        let uses = source.matches(in_tree).count();
        // And FEAT-214's scope tests: a scope governs no board in the temporary directory (D7),
        // so their boards stand outside the fence too, each asserted to be the test's own.
        let allowed = if name == "local_mode.rs" { 2 } else { 0 };
        assert_eq!(
            uses, allowed,
            "{name} keeps a scratch folder in the build tree"
        );
    }
}

/// FEAT-193 R-2: the method is on in a built-in process and can be turned off, all of it or part
/// by part. Off, an item with no Design section enters the build stage; the project's record of
/// its process stays current, because opting out is a choice, not an edit; and turning one part
/// back on brings back that part alone.
#[test]
fn method_gates_opt_out() {
    let (base, work) = togaf_scratch("method-opt-out");
    togaf_board(&base, &work);
    let ok = |o: Output| {
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        String::from_utf8(o.stdout).unwrap()
    };
    ok(run_in(
        &base,
        &work,
        &["config", "workflow", "--preset", "togaf"],
    ));
    let shown = ok(run_in(&base, &work, &["config", "method"]));
    assert!(
        shown.contains("design        on: Implementation"),
        "{shown}"
    );
    assert!(shown.contains("docs          on: Migration"), "{shown}");
    for phase in ["Business Arch", "System Design"] {
        ok(run_in(
            &base,
            &work,
            &[
                "move",
                "FEAT-001",
                phase,
                "--override",
                "not what this test is about",
            ],
        ));
    }
    let refused = run_in(&base, &work, &["move", "FEAT-001", "Implementation"]);
    assert!(!refused.status.success());
    let why = String::from_utf8_lossy(&refused.stderr);
    assert!(
        why.contains("no 'Design' section") && why.contains("design-review"),
        "{why}"
    );

    ok(run_in(&base, &work, &["config", "method", "--off"]));
    let parts: serde_json::Value =
        serde_json::from_str(&ok(run_in(&base, &work, &["--json", "config", "method"]))).unwrap();
    let parts = parts["parts"].as_array().unwrap();
    // Six since the system baseline (FTR-006).
    assert_eq!(parts.len(), 6);
    assert!(parts.iter().all(|p| p["on"] == false), "{parts:?}");
    let status = ok(run_in(&base, &work, &["process", "status"]));
    assert!(
        !status.contains("edited"),
        "an opt-out is not an edit: {status}"
    );
    ok(run_in(
        &base,
        &work,
        &["move", "FEAT-001", "Implementation"],
    ));

    ok(run_in(
        &base,
        &work,
        &["config", "method", "--on", "design"],
    ));
    let shown = ok(run_in(&base, &work, &["config", "method"]));
    assert!(
        shown.contains("design        on: Implementation"),
        "{shown}"
    );
    assert!(shown.contains("design-review off"), "{shown}");
    let _ = std::fs::remove_dir_all(&base);
}

/// FEAT-189: a code repository with a first commit, a default-process board with its charter
/// adopted, the cadence given, the git model on and the hooks installed, and one approved item.
fn git_model_board(base: &std::path::Path, work: &std::path::Path, sprints: bool, releases: bool) {
    let ok = |o: Output| {
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        o
    };
    ok(git_in(base, work, &["init", "--initial-branch=main"]));
    ok(git_in(base, work, &["config", "user.name", "T"]));
    ok(git_in(base, work, &["config", "user.email", "t@x"]));
    ok(git_in(
        base,
        work,
        &[
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            "[no-ref] initial commit",
        ],
    ));
    ok(run_in(
        base,
        work,
        &[
            "init",
            "shop",
            "--author",
            "A",
            "--email",
            "a@x",
            "--no-hooks",
        ],
    ));
    // The method is not what these tests are about (FEAT-193).
    ok(run_in(base, work, &["config", "method", "--off"]));
    let on_off = |b: bool| if b { "on" } else { "off" };
    ok(run_in(
        base,
        work,
        &[
            "config",
            "cadence",
            "--sprints",
            on_off(sprints),
            "--releases",
            on_off(releases),
            "--git-model",
            "on",
        ],
    ));
    ok(run_in(base, work, &["git", "install-hooks"]));
    // These tests plan items that are not merged into a release and promote it (FTR-021): the
    // candidate stage keeps making the branch but does not wait for the items.
    if releases {
        ok(run_in(
            base,
            work,
            &[
                "config",
                "release-stage",
                "candidate",
                "--requires",
                "",
                "--on-enter",
                "branch,prepare",
            ],
        ));
    }
    let charter = base.join("charter.yaml");
    std::fs::write(
        &charter,
        "purpose: p\ngoals:\n  - statement: g\n    measure: m\n",
    )
    .unwrap();
    ok(run_in(
        base,
        work,
        &["charter", "set", "--file", charter.to_str().unwrap()],
    ));
    ok(run_in(
        base,
        work,
        &["milestone", "add", "--name", "M", "--code", "MS-001"],
    ));
    ok(run_in(
        base,
        work,
        &["feature", "add", "--title", "Cart", "--milestone", "MS-001"],
    ));
    let def = base.join("def.yaml");
    std::fs::write(&def, "statement: Keep a cart\n").unwrap();
    ok(run_in(
        base,
        work,
        &[
            "feature",
            "define",
            "FEAT-001",
            "--file",
            def.to_str().unwrap(),
        ],
    ));
    ok(run_in(base, work, &["approve", "FEAT-001"]));
}

fn branches(base: &std::path::Path, work: &std::path::Path) -> String {
    String::from_utf8_lossy(&git_in(base, work, &["branch", "--format=%(refname:short)"]).stdout)
        .to_string()
}

/// FTR-013 R-7: a merge lists, on stderr, the docs that name what the item changed and have not
/// changed since, and a merge of an item that touched no such name says nothing.
#[test]
fn a_merge_reports_the_texts_that_name_what_it_changed() {
    let (base, work) = togaf_scratch("gm-drift-merge");
    git_model_board(&base, &work, false, false);
    let run = |args: &[&str]| run_in(&base, &work, args);
    let good = |o: Output| {
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        o
    };
    good(run(&[
        "doc",
        "add",
        "design/cart.md",
        "--content",
        "# Cart\n\nHow FEAT-001 keeps a cart; pass --expires to set the time.\n",
    ]));
    good(run(&["start", "FEAT-001"]));
    // The doc was written a moment ago: commits are timed to the second.
    std::thread::sleep(std::time::Duration::from_millis(1500));
    commit_file_in(
        &base,
        &work,
        "cart.txt",
        "flag: --expires\n",
        "feat: cart\n\nRefs: kanbanr:FEAT-001",
    );
    let moved = good(run(&["move", "FEAT-001", "Completed"]));
    let said = String::from_utf8_lossy(&moved.stderr).to_string();
    assert!(said.contains("design/cart.md"), "{said}");
    assert!(said.contains("names --expires"), "{said}");
    assert!(said.contains("changed by FEAT-001"), "{said}");
    assert!(said.contains("`kanbanr drift`"), "{said}");
    let _ = std::fs::remove_dir_all(&base);
}

/// FTR-013 R-8: `kanbanr drift` lists the flags for the board as text, grouped by linked text,
/// and as JSON with the time it was generated; it fails outside a code repository and exits 0
/// when nothing is flagged.
#[test]
fn drift_lists_flags_for_the_board_as_text_and_json() {
    let (base, work) = togaf_scratch("gm-drift-command");
    git_model_board(&base, &work, false, false);
    let run = |args: &[&str]| run_in(&base, &work, args);
    let good = |o: Output| {
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        String::from_utf8(o.stdout).unwrap()
    };
    good(run(&[
        "doc",
        "add",
        "design/cart.md",
        "--content",
        "# Cart\n\nHow FEAT-001 keeps a cart; pass --expires to set the time.\n",
    ]));
    good(run(&["start", "FEAT-001"]));
    std::thread::sleep(std::time::Duration::from_millis(1500));
    commit_file_in(
        &base,
        &work,
        "cart.txt",
        "flag: --expires\n",
        "feat: cart\n\nRefs: kanbanr:FEAT-001",
    );

    let text = good(run(&["drift"]));
    assert!(text.contains("design/cart.md"), "{text}");
    assert!(text.contains("names --expires"), "{text}");
    assert!(text.contains("changed by FEAT-001"), "{text}");
    assert!(text.contains("generated"), "{text}");

    let json: serde_json::Value = serde_json::from_str(&good(run(&["--json", "drift"]))).unwrap();
    assert!(
        json["generated_at"]
            .as_str()
            .is_some_and(|t| t.contains('T')),
        "{json}"
    );
    let flags = json["flags"].as_array().unwrap();
    assert_eq!(flags.len(), 1, "{json}");
    assert_eq!(flags[0]["target"]["id"], "design/cart.md");
    assert_eq!(flags[0]["hits"][0]["name"]["text"], "--expires");
    let item = good(run(&["drift", "--item", "FEAT-001"]));
    assert!(item.contains("design/cart.md"), "{item}");

    // Nothing since a later date: it says so and still exits 0.
    let quiet = good(run(&["drift", "--since", "2090-01-01"]));
    assert!(quiet.contains("No linked doc or item"), "{quiet}");
    let bad = run(&["drift", "--since", "--oops"]);
    assert!(!bad.status.success());

    // Outside a code repository it cannot check, and says so rather than reporting no drift.
    let outside = base.join("elsewhere");
    std::fs::create_dir_all(&outside).unwrap();
    let out = run_in(&base, &outside, &["drift"]);
    assert!(!out.status.success());
    let _ = std::fs::remove_dir_all(&base);
}

/// FEAT-189 R-2: with releases on, `start` branches from the integration line, making it from
/// main the first time.
#[test]
fn start_branches_from_integration_line() {
    let (base, work) = togaf_scratch("gm-start");
    git_model_board(&base, &work, false, true);
    let model = run_in(&base, &work, &["git", "model"]);
    let said = String::from_utf8_lossy(&model.stdout);
    assert!(said.contains("line:       integration"), "{said}");
    assert!(said.contains("pushing:    never automatic"), "{said}");

    let started = run_in(&base, &work, &["start", "FEAT-001"]);
    let out = String::from_utf8_lossy(&started.stdout);
    assert!(
        started.status.success(),
        "{}",
        String::from_utf8_lossy(&started.stderr)
    );
    assert!(out.contains("created integration from main"), "{out}");
    assert!(out.contains("from integration"), "{out}");
    let merge_base = git_in(
        &base,
        &work,
        &["merge-base", "--is-ancestor", "integration", "HEAD"],
    );
    assert!(
        merge_base.status.success(),
        "the item branch grows from integration"
    );
    let _ = std::fs::remove_dir_all(&base);
}

/// The questions `where --json` asks in a scratch repository with git's identity set.
fn setup_questions_here(base: &std::path::Path, work: &std::path::Path) -> Vec<String> {
    let out = run_in(base, work, &["where", "--json"]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    v["ask_the_user"]
        .as_array()
        .unwrap()
        .iter()
        .map(|q| q.as_str().unwrap().to_string())
        .collect()
}

/// FTR-022 R-1: sprints and releases are one question with no follow-up details, and it says to
/// create neither.
#[test]
fn setup_cadence_question_asks_no_details() {
    let (base, work) = togaf_scratch("ftr22-cadence");
    let questions = setup_questions_here(&base, &work);
    let cadence: Vec<&String> = questions
        .iter()
        .filter(|q| q.contains("sprints and releases"))
        .collect();
    assert_eq!(cadence.len(), 1, "{questions:?}");
    let q = cadence[0];
    assert!(q.contains("do not create a sprint or a release"), "{q}");
    assert!(
        q.contains("Do not ask a sprint's length, start or capacity"),
        "{q}"
    );
    // Nothing asks for a first version, a rhythm, or a length as a question of its own.
    assert!(
        !questions.iter().any(|q| q.starts_with("The sprint length")
            || q.starts_with("The first version")
            || q.starts_with("The release rhythm")),
        "{questions:?}"
    );
    let _ = std::fs::remove_dir_all(&base);
}

/// FTR-022 R-2: the repository's README (or a manifest) gives the name and description to offer.
#[test]
fn where_json_offers_name_and_description_from_the_repository() {
    let (base, work) = togaf_scratch("ftr22-describe");
    let suggested = |work: &std::path::Path| -> serde_json::Value {
        let out = run_in(&base, work, &["where", "--json"]);
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        serde_json::from_slice(&out.stdout).unwrap()
    };
    let v = suggested(&work);
    assert_eq!(v["suggested_description"], serde_json::Value::Null);
    assert_eq!(v["suggested_name"], "shop");
    std::fs::write(
        work.join("README.md"),
        "# Shop\n\nA small shop for hand-made chairs. It has a cart.\n",
    )
    .unwrap();
    let v = suggested(&work);
    assert_eq!(
        v["suggested_description"],
        "A small shop for hand-made chairs. It has a cart."
    );
    // With no README prose, a manifest's description is offered.
    std::fs::write(work.join("README.md"), "# Shop\n").unwrap();
    std::fs::write(
        work.join("package.json"),
        r#"{"name":"shop","description":"Chairs, online"}"#,
    )
    .unwrap();
    assert_eq!(suggested(&work)["suggested_description"], "Chairs, online");
    let _ = std::fs::remove_dir_all(&base);
}

/// FTR-022 R-4: the charter is one question for the whole of it, asked once.
#[test]
fn setup_asks_the_charter_as_one_confirmation() {
    let (base, work) = togaf_scratch("ftr22-charter");
    let questions = setup_questions_here(&base, &work);
    let charter: Vec<&String> = questions
        .iter()
        .filter(|q| q.starts_with("The charter"))
        .collect();
    assert_eq!(charter.len(), 1, "{questions:?}");
    assert!(
        charter[0].contains("one question") && charter[0].contains("nothing is adopted before"),
        "{charter:?}"
    );
    let _ = std::fs::remove_dir_all(&base);
}

/// FTR-022 R-5: whether the project has CI is asked once, when releases are on, and recorded as
/// `cadence.has_ci`.
#[test]
fn setup_asks_once_whether_the_project_has_ci() {
    let (base, work) = togaf_scratch("ftr22-ci");
    let questions = setup_questions_here(&base, &work);
    let ci: Vec<&String> = questions.iter().filter(|q| q.contains("has CI")).collect();
    assert_eq!(ci.len(), 1, "{questions:?}");
    assert!(
        ci[0].contains("only when releases are on") && ci[0].contains("--has-ci on|off"),
        "{ci:?}"
    );
    let _ = std::fs::remove_dir_all(&base);
}

/// FTR-022 R-7: an unstarted sprint is reshaped in place, and a started one is refused.
#[test]
fn sprint_edit_changes_a_planned_sprint() {
    let (base, work) = togaf_scratch("ftr22-sprint-edit");
    git_model_board(&base, &work, true, false);
    let ok = |o: Output| {
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        String::from_utf8(o.stdout).unwrap()
    };
    ok(run_in(
        &base,
        &work,
        &["sprint", "add", "--start", "2026-10-05", "--length", "5d"],
    ));
    let said = ok(run_in(
        &base,
        &work,
        &[
            "sprint",
            "edit",
            "SP-001",
            "--start",
            "2026-10-12",
            "--goal",
            "ship the cart",
        ],
    ));
    assert!(
        said.contains("edited SP-001 (2026-10-12 → 2026-10-16)"),
        "{said}"
    );
    let said = ok(run_in(
        &base,
        &work,
        &[
            "sprint",
            "edit",
            "SP-001",
            "--length",
            "2w",
            "--capacity",
            "20",
        ],
    ));
    assert!(said.contains("(2026-10-12 → 2026-10-25)"), "{said}");
    let shown = ok(run_in(&base, &work, &["sprint", "list", "--json"]));
    let v: serde_json::Value = serde_json::from_str(&shown).unwrap();
    assert_eq!(v[0]["goal"], "ship the cart");
    assert_eq!(v[0]["capacity"], 20.0);
    // Length and end conflict.
    let both = run_in(
        &base,
        &work,
        &[
            "sprint",
            "edit",
            "SP-001",
            "--length",
            "5d",
            "--end",
            "2026-10-30",
        ],
    );
    assert!(!both.status.success());
    ok(run_in(&base, &work, &["sprint", "start", "SP-001"]));
    let late = run_in(&base, &work, &["sprint", "edit", "SP-001", "--name", "x"]);
    assert!(!late.status.success());
    assert!(String::from_utf8_lossy(&late.stderr).contains("has started"));
    let _ = std::fs::remove_dir_all(&base);
}

/// FTR-022 R-10: an empty planned release is removed; one holding an item is not.
#[test]
fn release_remove_deletes_an_empty_release() {
    let (base, work) = togaf_scratch("ftr22-release-rm");
    git_model_board(&base, &work, false, true);
    let ok = |o: Output| {
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        String::from_utf8(o.stdout).unwrap()
    };
    ok(run_in(&base, &work, &["release", "add", "v0.1.0"]));
    ok(run_in(&base, &work, &["release", "add", "v0.2.0"]));
    let said = ok(run_in(&base, &work, &["release", "remove", "v0.1.0"]));
    assert!(said.contains("removed v0.1.0"), "{said}");
    let listed = ok(run_in(&base, &work, &["release", "list"]));
    assert!(
        !listed.contains("v0.1.0") && listed.contains("v0.2.0"),
        "{listed}"
    );
    let gone = run_in(&base, &work, &["release", "remove", "v0.1.0"]);
    assert!(!gone.status.success());
    let _ = std::fs::remove_dir_all(&base);
}

/// FEAT-189 R-3: starting a sprint makes its branch — the first from main, the next from the
/// sprint that has not shipped, and from main again once main holds it.
#[test]
fn sprint_start_creates_branch() {
    let (base, work) = togaf_scratch("gm-sprint");
    // Sprints and releases: closing a sprint leaves main alone (production is the release cut), so
    // the next sprint has an unshipped one to build on. Sprints alone, the close moves main
    // (FEAT-190).
    git_model_board(&base, &work, true, true);
    let ok = |o: Output| {
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        String::from_utf8(o.stdout).unwrap()
    };
    for start in ["2026-10-05", "2026-10-19", "2026-11-02"] {
        ok(run_in(&base, &work, &["sprint", "add", "--start", start]));
    }
    let said = ok(run_in(&base, &work, &["sprint", "start", "SP-001"]));
    assert!(said.contains("created sprint/SP-001 from main"), "{said}");
    // Work lands on the sprint, so the next sprint has something main does not.
    ok(git_in(&base, &work, &["checkout", "-q", "sprint/SP-001"]));
    ok(git_in(
        &base,
        &work,
        &[
            "merge",
            "-q",
            "--no-ff",
            "--allow-unrelated-histories",
            "main",
            "-m",
            "x\n\nRefs: kanbanr:FEAT-001",
        ],
    ));
    ok(git_in(
        &base,
        &work,
        &[
            "commit",
            "-q",
            "--allow-empty",
            "--no-verify",
            "-m",
            "sprint work",
        ],
    ));
    ok(git_in(&base, &work, &["checkout", "-q", "main"]));
    ok(run_in(&base, &work, &["sprint", "close", "SP-001"]));
    let said = ok(run_in(&base, &work, &["sprint", "start", "SP-002"]));
    assert!(
        said.contains("created sprint/SP-002 from sprint/SP-001"),
        "{said}"
    );

    // Once main holds both, the next sprint starts from main.
    ok(git_in(
        &base,
        &work,
        &["merge", "-q", "--ff-only", "sprint/SP-002"],
    ));
    ok(run_in(&base, &work, &["sprint", "close", "SP-002"]));
    let said = ok(run_in(&base, &work, &["sprint", "start", "SP-003"]));
    assert!(said.contains("created sprint/SP-003 from main"), "{said}");
    assert!(branches(&base, &work).contains("sprint/SP-003"));
    let _ = std::fs::remove_dir_all(&base);
}

/// FEAT-189 R-4: on a line of integration a plain commit is refused, and a merge must say which
/// items it brings; item, fix and spike branches commit as before.
#[test]
fn hook_guards_integration_lines() {
    let (base, work) = togaf_scratch("gm-hooks");
    git_model_board(&base, &work, true, false);
    let ok = |o: Output| {
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        o
    };
    ok(run_in(
        &base,
        &work,
        &["sprint", "add", "--start", "2026-10-05"],
    ));
    ok(run_in(&base, &work, &["sprint", "start", "SP-001"]));
    // Real commits through the real hooks: the hooks run `kanbanr`, so put this build on PATH.
    let path = format!(
        "{}:{}",
        cli().parent().unwrap().display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let git_in = |base: &std::path::Path, work: &std::path::Path, args: &[&str]| -> Output {
        Command::new("git")
            .args(args)
            .current_dir(work)
            .env("HOME", base.join("home"))
            .env("PATH", &path)
            .env_remove("KANBANR_DATA_DIR")
            .env_remove("KANBANR_PROJECT")
            .env("GIT_AUTHOR_NAME", "T")
            .env("GIT_AUTHOR_EMAIL", "t@x")
            .env("GIT_COMMITTER_NAME", "T")
            .env("GIT_COMMITTER_EMAIL", "t@x")
            .output()
            .expect("run git")
    };
    let commit = |msg: &str| git_in(&base, &work, &["commit", "-q", "--allow-empty", "-m", msg]);

    for line in ["main", "sprint/SP-001"] {
        ok(git_in(&base, &work, &["checkout", "-q", line]));
        let refused = commit("work\n\nRefs: kanbanr:FEAT-001");
        assert!(
            !refused.status.success(),
            "a plain commit on {line} is refused"
        );
        assert!(
            String::from_utf8_lossy(&refused.stderr).contains("line of integration"),
            "{}",
            String::from_utf8_lossy(&refused.stderr)
        );
    }

    // An item branch takes work; a merge into the line must name the item.
    ok(git_in(
        &base,
        &work,
        &[
            "checkout",
            "-q",
            "-b",
            "feat/FEAT-001-cart",
            "sprint/SP-001",
        ],
    ));
    ok(commit("feat: cart\n\nRefs: kanbanr:FEAT-001"));
    ok(git_in(&base, &work, &["checkout", "-q", "sprint/SP-001"]));
    let generated = git_in(
        &base,
        &work,
        &["merge", "--no-ff", "--no-edit", "feat/FEAT-001-cart"],
    );
    assert!(
        !generated.status.success(),
        "a generated merge message names no item"
    );
    let _ = git_in(&base, &work, &["merge", "--abort"]);
    ok(git_in(
        &base,
        &work,
        &[
            "merge",
            "--no-ff",
            "feat/FEAT-001-cart",
            "-m",
            "Merge FEAT-001\n\nRefs: kanbanr:FEAT-001",
        ],
    ));

    // fix/ and spike/ branches commit as item branches do.
    ok(git_in(
        &base,
        &work,
        &[
            "checkout",
            "-q",
            "-b",
            "fix/FEAT-001-crash",
            "sprint/SP-001",
        ],
    ));
    ok(commit("fix: crash\n\nRefs: kanbanr:FEAT-001"));
    ok(git_in(
        &base,
        &work,
        &["checkout", "-q", "-b", "spike/try", "sprint/SP-001"],
    ));
    ok(commit("spike\n\n[no-ref] exploring"));
    let _ = std::fs::remove_dir_all(&base);
}

/// FEAT-190: add a defined, approved item — a defect when `kind` says so.
fn approved_item(
    base: &std::path::Path,
    work: &std::path::Path,
    code: &str,
    title: &str,
    kind: Option<&str>,
) {
    let ok = |o: Output| assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let mut add = vec!["feature", "add", "--title", title, "--milestone", "MS-001"];
    if let Some(k) = kind {
        add.extend(["--kind", k]);
    }
    ok(run_in(base, work, &add));
    let def = base.join(format!("{code}.yaml"));
    std::fs::write(&def, format!("statement: {title}\n")).unwrap();
    ok(run_in(
        base,
        work,
        &["feature", "define", code, "--file", def.to_str().unwrap()],
    ));
    ok(run_in(base, work, &["approve", code]));
}

/// Commit a file on whatever is checked out, past the hooks (they are not what these test).
fn commit_file_in(
    base: &std::path::Path,
    work: &std::path::Path,
    file: &str,
    content: &str,
    msg: &str,
) {
    std::fs::write(work.join(file), content).unwrap();
    for args in [
        &["add", file][..],
        &["commit", "-q", "--no-verify", "-m", msg],
    ] {
        let o = git_in(base, work, args);
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    }
}

fn tip(base: &std::path::Path, work: &std::path::Path, rev: &str) -> String {
    String::from_utf8_lossy(&git_in(base, work, &["rev-parse", rev]).stdout)
        .trim()
        .to_string()
}

/// FEAT-190 R-1: entering the integrate stage merges the item's branch into its line, with a merge
/// commit that names the item — main in trunk, the sprint's branch with sprints.
#[test]
fn integrate_merges_item_branch() {
    let ok = |o: Output| {
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        String::from_utf8(o.stdout).unwrap()
    };
    // Trunk: into main.
    let (base, work) = togaf_scratch("gm-integrate-trunk");
    git_model_board(&base, &work, false, false);
    ok(run_in(&base, &work, &["start", "FEAT-001"]));
    commit_file_in(
        &base,
        &work,
        "cart.txt",
        "cart\n",
        "feat: cart\n\nRefs: kanbanr:FEAT-001",
    );
    let said = ok(run_in(&base, &work, &["move", "FEAT-001", "Completed"]));
    assert!(
        said.contains("merged feat/FEAT-001-cart into main"),
        "{said}"
    );
    let message = String::from_utf8_lossy(
        &git_in(&base, &work, &["log", "-1", "--format=%B", "main"]).stdout,
    )
    .to_string();
    assert!(message.contains("Refs: kanbanr:FEAT-001"), "{message}");
    let parents = String::from_utf8_lossy(
        &git_in(&base, &work, &["rev-list", "--parents", "-n1", "main"]).stdout,
    )
    .to_string();
    assert_eq!(
        parents.split_whitespace().count(),
        3,
        "a merge commit: {parents}"
    );
    assert!(
        branches(&base, &work).contains("feat/FEAT-001-cart"),
        "the branch is kept (Q3)"
    );
    let _ = std::fs::remove_dir_all(&base);

    // Sprints: into the running sprint's branch, and main is untouched until the close.
    let (base, work) = togaf_scratch("gm-integrate-sprint");
    git_model_board(&base, &work, true, false);
    ok(run_in(
        &base,
        &work,
        &["sprint", "add", "--start", "2026-10-05"],
    ));
    ok(run_in(&base, &work, &["sprint", "start", "SP-001"]));
    // Work waits for a started sprint, and the item is in it (DEF-041).
    ok(run_in(
        &base,
        &work,
        &["sprint", "plan", "SP-001", "FEAT-001"],
    ));
    let main = tip(&base, &work, "main");
    ok(run_in(&base, &work, &["start", "FEAT-001"]));
    commit_file_in(
        &base,
        &work,
        "cart.txt",
        "cart\n",
        "feat: cart\n\nRefs: kanbanr:FEAT-001",
    );
    let said = ok(run_in(&base, &work, &["move", "FEAT-001", "Completed"]));
    assert!(said.contains("into sprint/SP-001"), "{said}");
    assert_eq!(tip(&base, &work, "main"), main);
    let in_sprint = git_in(
        &base,
        &work,
        &[
            "merge-base",
            "--is-ancestor",
            "feat/FEAT-001-cart",
            "sprint/SP-001",
        ],
    );
    assert!(in_sprint.status.success());
    let _ = std::fs::remove_dir_all(&base);
}

/// FEAT-190 R-2: a merge that would conflict refuses the move, names the paths, and changes
/// nothing — the item's status, the line's tip and the working tree.
#[test]
fn integrate_merge_conflict_refused() {
    let (base, work) = togaf_scratch("gm-conflict");
    git_model_board(&base, &work, false, false);
    let ok = |o: Output| {
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        String::from_utf8(o.stdout).unwrap()
    };
    ok(run_in(&base, &work, &["start", "FEAT-001"]));
    commit_file_in(
        &base,
        &work,
        "a.txt",
        "the item's\n",
        "feat: a\n\nRefs: kanbanr:FEAT-001",
    );
    ok(git_in(&base, &work, &["checkout", "-q", "main"]));
    commit_file_in(
        &base,
        &work,
        "a.txt",
        "main's\n",
        "x\n\n[no-ref] a test of a conflict",
    );
    ok(git_in(
        &base,
        &work,
        &["checkout", "-q", "feat/FEAT-001-cart"],
    ));
    let main = tip(&base, &work, "main");

    let refused = run_in(&base, &work, &["move", "FEAT-001", "Completed"]);
    assert!(!refused.status.success());
    let why = String::from_utf8_lossy(&refused.stderr);
    assert!(why.contains("conflicts in: a.txt"), "{why}");
    assert_eq!(tip(&base, &work, "main"), main, "the line did not move");
    let shown = ok(run_in(&base, &work, &["feature", "show", "FEAT-001"]));
    assert!(shown.contains("**Status:** In Progress"), "{shown}");
    let status = ok(git_in(&base, &work, &["status", "--porcelain"]));
    assert!(
        status.trim().is_empty() || !status.contains("a.txt"),
        "{status}"
    );
    let _ = std::fs::remove_dir_all(&base);
}

/// FEAT-190: in the sprints topology a sprint's close is production — main fast-forwards to the
/// sprint and is tagged with its code — and it refuses, changing nothing, when main has moved on.
#[test]
fn sprints_close_fast_forwards_and_tags() {
    let (base, work) = togaf_scratch("gm-close");
    git_model_board(&base, &work, true, false);
    let ok = |o: Output| {
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        String::from_utf8(o.stdout).unwrap()
    };
    for start in ["2026-10-05", "2026-10-19"] {
        ok(run_in(&base, &work, &["sprint", "add", "--start", start]));
    }
    ok(run_in(&base, &work, &["sprint", "start", "SP-001"]));
    ok(git_in(&base, &work, &["checkout", "-q", "sprint/SP-001"]));
    commit_file_in(&base, &work, "s.txt", "s\n", "x\n\n[no-ref] sprint work");
    ok(git_in(&base, &work, &["checkout", "-q", "main"]));
    let said = ok(run_in(&base, &work, &["sprint", "close", "SP-001"]));
    assert!(said.contains("tagged SP-001"), "{said}");
    assert_eq!(
        tip(&base, &work, "main"),
        tip(&base, &work, "sprint/SP-001")
    );
    assert_eq!(
        tip(&base, &work, "SP-001^{commit}"),
        tip(&base, &work, "main")
    );

    // Main moves on by itself: the next close is not a fast-forward, and nothing changes.
    ok(run_in(&base, &work, &["sprint", "start", "SP-002"]));
    commit_file_in(
        &base,
        &work,
        "hotfix.txt",
        "h\n",
        "x\n\n[no-ref] a hotfix on main",
    );
    let main = tip(&base, &work, "main");
    let refused = run_in(&base, &work, &["sprint", "close", "SP-002"]);
    assert!(!refused.status.success());
    assert!(String::from_utf8_lossy(&refused.stderr).contains("cannot fast-forward"));
    assert_eq!(tip(&base, &work, "main"), main);
    let tags = ok(git_in(&base, &work, &["tag"]));
    assert!(!tags.contains("SP-002"), "{tags}");
    let _ = std::fs::remove_dir_all(&base);
}

/// FEAT-190 R-3: items carried into the next sprint are brought up to date with its branch by a
/// merge into theirs — never a rebase, the branch kept — and one that would conflict is reported
/// and left alone.
#[test]
fn carry_over_catch_up_merge() {
    let (base, work) = togaf_scratch("gm-carry");
    git_model_board(&base, &work, true, false);
    approved_item(&base, &work, "FEAT-002", "Checkout", None);
    let ok = |o: Output| {
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        String::from_utf8(o.stdout).unwrap()
    };
    for start in ["2026-10-05", "2026-10-19"] {
        ok(run_in(&base, &work, &["sprint", "add", "--start", start]));
    }
    ok(run_in(&base, &work, &["sprint", "start", "SP-001"]));
    ok(run_in(
        &base,
        &work,
        &["sprint", "plan", "SP-001", "FEAT-001", "FEAT-002"],
    ));
    ok(run_in(&base, &work, &["start", "FEAT-001"]));
    commit_file_in(
        &base,
        &work,
        "cart.txt",
        "cart\n",
        "wip\n\nRefs: kanbanr:FEAT-001",
    );
    ok(run_in(&base, &work, &["start", "FEAT-002"]));
    commit_file_in(
        &base,
        &work,
        "shared.txt",
        "the item's\n",
        "wip\n\nRefs: kanbanr:FEAT-002",
    );
    let feat2 = tip(&base, &work, "feat/FEAT-002-checkout");
    // The sprint moves on underneath both.
    ok(git_in(&base, &work, &["checkout", "-q", "sprint/SP-001"]));
    commit_file_in(
        &base,
        &work,
        "shared.txt",
        "the sprint's\n",
        "x\n\n[no-ref] other work",
    );
    ok(git_in(&base, &work, &["checkout", "-q", "main"]));

    ok(run_in(
        &base,
        &work,
        &["sprint", "close", "SP-001", "--carry-to", "SP-002"],
    ));
    let said = ok(run_in(&base, &work, &["sprint", "start", "SP-002"]));
    assert!(said.contains("caught up feat/FEAT-001-cart"), "{said}");
    assert!(
        said.contains("feat/FEAT-002-checkout (FEAT-002) conflicts in shared.txt"),
        "{said}"
    );
    let caught = git_in(
        &base,
        &work,
        &[
            "merge-base",
            "--is-ancestor",
            "sprint/SP-002",
            "feat/FEAT-001-cart",
        ],
    );
    assert!(
        caught.status.success(),
        "the sprint is in the carried branch"
    );
    assert_eq!(
        tip(&base, &work, "feat/FEAT-002-checkout"),
        feat2,
        "the conflicting one is untouched"
    );
    let _ = std::fs::remove_dir_all(&base);
}

/// FEAT-190 R-4: a fix planned into a release under test integrates into the release's branch, the
/// move says the line lacks it, and `git forward` merges it there naming the fix — once.
#[test]
fn fixes_forward_merged() {
    let (base, work) = togaf_scratch("gm-forward");
    git_model_board(&base, &work, false, true);
    approved_item(&base, &work, "FEAT-002", "Cart loses items", Some("bug"));
    let ok = |o: Output| {
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        String::from_utf8(o.stdout).unwrap()
    };
    ok(run_in(&base, &work, &["release", "add", "v1"]));
    // FEAT-212 R-17: planned into before it is promoted (this line was after the promote).
    ok(run_in(&base, &work, &["release", "plan", "v1", "FEAT-002"]));
    ok(run_in(&base, &work, &["release", "promote", "v1"]));
    assert!(branches(&base, &work).contains("release/v1"));
    let started = ok(run_in(&base, &work, &["start", "FEAT-002"]));
    assert!(
        started.contains("fix/FEAT-002-"),
        "a bug gets the fix/ twin: {started}"
    );
    assert!(started.contains("from release/v1"), "{started}");
    commit_file_in(
        &base,
        &work,
        "fix.txt",
        "fixed\n",
        "fix: cart\n\nRefs: kanbanr:FEAT-002",
    );
    let said = ok(run_in(
        &base,
        &work,
        &[
            "move",
            "FEAT-002",
            "Completed",
            "--override",
            "fix integrated into the release under test",
        ],
    ));
    assert!(said.contains("into release/v1"), "{said}");
    assert!(said.contains("kanbanr git forward v1"), "{said}");

    let forwarded = ok(run_in(&base, &work, &["git", "forward", "v1"]));
    assert!(
        forwarded.contains("merged release/v1 forward into integration"),
        "{forwarded}"
    );
    let message = ok(git_in(
        &base,
        &work,
        &["log", "-1", "--format=%B", "integration"],
    ));
    assert!(message.contains("Refs: kanbanr:FEAT-002"), "{message}");
    let again = ok(run_in(&base, &work, &["git", "forward", "v1"]));
    assert!(again.contains("nothing to forward"), "{again}");
    let _ = std::fs::remove_dir_all(&base);
}

/// A release v1 with a fix integrated into release/v1 and not yet forwarded (DEF-045), as in
/// `fixes_forward_merged`: returns what the move printed.
fn release_fix_integrated(tag: &str) -> (std::path::PathBuf, std::path::PathBuf, String) {
    let (base, work) = togaf_scratch(tag);
    git_model_board(&base, &work, false, true);
    approved_item(&base, &work, "FEAT-002", "Cart loses items", Some("bug"));
    let ok = |o: Output| {
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        String::from_utf8(o.stdout).unwrap()
    };
    ok(run_in(&base, &work, &["release", "add", "v1"]));
    ok(run_in(&base, &work, &["release", "plan", "v1", "FEAT-002"]));
    ok(run_in(&base, &work, &["release", "promote", "v1"]));
    ok(run_in(&base, &work, &["start", "FEAT-002"]));
    commit_file_in(
        &base,
        &work,
        "fix.txt",
        "fixed\n",
        "fix: cart\n\nRefs: kanbanr:FEAT-002",
    );
    let args = [
        "move",
        "FEAT-002",
        "Completed",
        "--override",
        "fix integrated into the release under test",
    ];
    let said = ok(run_in(&base, &work, &args));
    (base, work, said)
}

/// DEF-045 R-1: the move names `kanbanr git forward` as Claude's next step, a local merge with
/// nothing pushed, and never as something the person runs; the forward then clears the doctor.
#[test]
fn the_moves_next_step_names_git_forward_for_claude_not_the_person() {
    let (base, work, said) = release_fix_integrated("gm-forward-claude");
    let line = said
        .lines()
        .find(|l| l.contains("next, for the agent:"))
        .unwrap_or_else(|| panic!("no next step in: {said}"));
    assert!(line.contains("kanbanr git forward v1"), "{line}");
    assert!(line.contains("nothing is pushed"), "{line}");
    assert!(!line.contains("you"), "{line}");
    assert_eq!(
        line.trim(),
        kanbanr_core::gitmodel::forward_step("v1", "integration")
    );
    let ok = |o: Output| {
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        String::from_utf8(o.stdout).unwrap()
    };
    let before = ok(run_in(&base, &work, &["git", "doctor"]));
    assert!(before.contains("release/v1 has "), "{before}");
    ok(run_in(&base, &work, &["git", "forward", "v1"]));
    let after = ok(run_in(&base, &work, &["git", "doctor"]));
    assert!(!after.contains("release/v1 has"), "{after}");
    let _ = std::fs::remove_dir_all(&base);
}

/// DEF-045 R-1: a forward that would conflict is refused before anything is written, says so, and
/// leaves the line where it was.
#[test]
fn a_forward_that_conflicts_changes_nothing() {
    let (base, work, _) = release_fix_integrated("gm-forward-conflict");
    // A different change to the same file on the line.
    let ok = |o: Output| {
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        o
    };
    let current = String::from_utf8(ok(git_in(&base, &work, &["branch", "--show-current"])).stdout)
        .unwrap()
        .trim()
        .to_string();
    ok(git_in(&base, &work, &["checkout", "-q", "integration"]));
    commit_file_in(
        &base,
        &work,
        "fix.txt",
        "other\n",
        "other: same file\n\n[no-ref] test",
    );
    let before = tip(&base, &work, "integration");
    let out = run_in(&base, &work, &["git", "forward", "v1"]);
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success(), "a conflicting forward must fail");
    assert!(err.contains("fix.txt"), "{err}");
    assert!(err.contains("nothing was changed"), "{err}");
    assert_eq!(tip(&base, &work, "integration"), before);
    if !current.is_empty() {
        ok(git_in(&base, &work, &["checkout", "-q", &current]));
    }
    let _ = std::fs::remove_dir_all(&base);
}

/// A fix on its own branch in a promoted release's line, ready to move (DEF-031): the release v1
/// holds FEAT-002, a bug, which has a commit on its fix branch. Returns the releases file.
fn release_with_a_fix(tag: &str) -> (std::path::PathBuf, std::path::PathBuf, std::path::PathBuf) {
    let (base, work) = togaf_scratch(tag);
    git_model_board(&base, &work, false, true);
    approved_item(&base, &work, "FEAT-002", "Cart loses items", Some("bug"));
    let ok = |o: Output| {
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        String::from_utf8(o.stdout).unwrap()
    };
    ok(run_in(&base, &work, &["release", "add", "v1"]));
    ok(run_in(&base, &work, &["release", "plan", "v1", "FEAT-002"]));
    ok(run_in(&base, &work, &["release", "promote", "v1"]));
    ok(run_in(&base, &work, &["start", "FEAT-002"]));
    commit_file_in(
        &base,
        &work,
        "fix.txt",
        "fixed\n",
        "fix: cart\n\nRefs: kanbanr:FEAT-002",
    );
    let board = std::path::PathBuf::from(ok(run_in(&base, &work, &["where"])).trim());
    let file = board.join("projects").join("shop").join("releases.yaml");
    (base, work, file)
}

/// DEF-031 R-1: a fix merged into a release that has left its first stage sends it back, and the
/// reply says so.
#[test]
fn moving_an_item_into_a_promoted_release_sends_it_back_to_candidate() {
    let (base, work, file) = release_with_a_fix("def031-back");
    let ok = |o: Output| {
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        String::from_utf8(o.stdout).unwrap()
    };
    // The release is at main (put there on the scratch board; promoting needs its items finished).
    let at_candidate = std::fs::read_to_string(&file).unwrap();
    assert!(at_candidate.contains("stage: candidate"), "{at_candidate}");
    std::fs::write(
        &file,
        at_candidate.replacen("stage: candidate", "stage: main", 1),
    )
    .unwrap();
    let said = ok(run_in(
        &base,
        &work,
        &[
            "--json",
            "move",
            "FEAT-002",
            "Completed",
            "--override",
            "fix integrated into the release under test",
        ],
    ));
    let reply: serde_json::Value = serde_json::from_str(&said).unwrap();
    let sent = &reply["release_sent_back"];
    assert_eq!(
        (&sent["version"], &sent["from"], &sent["to"], &sent["item"]),
        (
            &serde_json::json!("v1"),
            &serde_json::json!("main"),
            &serde_json::json!("candidate"),
            &serde_json::json!("FEAT-002")
        ),
        "{said}"
    );
    let yaml = std::fs::read_to_string(&file).unwrap();
    assert!(yaml.contains("stage: candidate"), "{yaml}");
    assert!(yaml.contains("item: FEAT-002"), "{yaml}");
    let _ = std::fs::remove_dir_all(&base);
}

/// DEF-031 R-3: a release that is tagged and not shipped refuses the move before the merge, and
/// nothing changes.
#[test]
fn moving_an_item_into_a_tagged_release_is_refused_before_merging() {
    let (base, work, file) = release_with_a_fix("def031-tagged");
    let release_tip = rev(&base, &work, "release/v1");
    let mut yaml = std::fs::read_to_string(&file).unwrap();
    yaml.push_str(&format!(
        "  tagged_at: 2026-11-07T10:00:00Z\n  tag_commit: {release_tip}\n"
    ));
    std::fs::write(&file, &yaml).unwrap();
    let o = run_in(
        &base,
        &work,
        &[
            "move",
            "FEAT-002",
            "Completed",
            "--override",
            "fix integrated into the release under test",
        ],
    );
    assert!(!o.status.success(), "refused");
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(
        err.contains("v1 is tagged at") && err.contains("release patch v1"),
        "{err}"
    );
    assert_eq!(
        rev(&base, &work, "release/v1"),
        release_tip,
        "nothing merged"
    );
    assert_eq!(
        std::fs::read_to_string(&file).unwrap(),
        yaml,
        "board untouched"
    );
    let shown =
        String::from_utf8_lossy(&run_in(&base, &work, &["feature", "show", "FEAT-002"]).stdout)
            .to_string();
    assert!(!shown.contains("Status:** Completed"), "{shown}");
    let _ = std::fs::remove_dir_all(&base);
}

/// FEAT-196 R-1: deleting a project leaves no folder for it, and nothing for the board to commit
/// afterwards — the delete's own activity entry used to bring the folder back.
#[test]
fn project_delete_leaves_no_folder() {
    let (base, work) = togaf_scratch("delete-project");
    let ok = |o: Output| {
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        String::from_utf8(o.stdout).unwrap()
    };
    ok(run_in(
        &base,
        &work,
        &[
            "init",
            "shop",
            "--author",
            "A",
            "--email",
            "a@x",
            "--no-hooks",
        ],
    ));
    let where_json: serde_json::Value =
        serde_json::from_str(&ok(run_in(&base, &work, &["--json", "where"]))).unwrap();
    let board = std::path::PathBuf::from(where_json["data_dir"].as_str().unwrap());
    assert!(board.join("projects").join("shop").is_dir());
    ok(run_in(&base, &work, &["project", "delete", "shop"]));
    assert!(
        !board.join("projects").join("shop").exists(),
        "the project's folder stays gone"
    );
    let status = Command::new("git")
        .args(["status", "--porcelain"])
        .current_dir(&board)
        .output()
        .unwrap();
    assert!(
        String::from_utf8_lossy(&status.stdout).trim().is_empty(),
        "{}",
        String::from_utf8_lossy(&status.stdout)
    );
    let _ = std::fs::remove_dir_all(&base);
}

/// FEAT-184: cut v1.0.0 through its stages, so there is a tagged release to patch.
fn cut_first_release(base: &std::path::Path, work: &std::path::Path) {
    for args in [
        &["release", "promote", "v1.0.0"][..],
        &["release", "promote", "v1.0.0", "production"],
    ] {
        let o = run_in(base, work, args);
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    }
}

/// FEAT-184 R-1: a patch names a cut release, is branched from its tag — not from where main has
/// since gone — and starts at the first stage; a release that was never cut cannot be patched.
#[test]
fn patch_release_branches_from_parent_tag() {
    let (base, work) = release_scratch("patch-branch");
    let ok = |o: Output| {
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        String::from_utf8(o.stdout).unwrap()
    };
    let refused = run_in(
        &base,
        &work,
        &["release", "add", "v1.0.1", "--patch-of", "v1.0.0"],
    );
    assert!(!refused.status.success());
    assert!(String::from_utf8_lossy(&refused.stderr).contains("has not been cut"));

    cut_first_release(&base, &work);
    commit_on(&base, &work, "main", "work for the next release\n");
    let said = ok(run_in(
        &base,
        &work,
        &["release", "add", "v1.0.1", "--patch-of", "v1.0.0"],
    ));
    assert!(said.contains("a patch of v1.0.0"), "{said}");
    assert_eq!(
        rev(&base, &work, "release/v1.0.1"),
        rev(&base, &work, "v1.0.0^{commit}")
    );
    assert_ne!(
        rev(&base, &work, "release/v1.0.1"),
        rev(&base, &work, "main")
    );
    let r = release_json(&base, &work, "v1.0.1");
    assert_eq!(r["parent"], "v1.0.0");
    assert_eq!(r["stage"], "candidate");
    assert_eq!(r["branch"], "release/v1.0.1");
    let _ = std::fs::remove_dir_all(&base);
}

/// FEAT-184 R-5: a patch of a release main has moved past is tagged at production and leaves main
/// where it is; an ordinary release in that state is still refused.
#[test]
fn patch_production_tags_without_moving_main() {
    let (base, work) = release_scratch("patch-production");
    let ok = |o: Output| {
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        String::from_utf8(o.stdout).unwrap()
    };
    cut_first_release(&base, &work);
    commit_on(&base, &work, "main", "work for the next release\n");
    let main = rev(&base, &work, "main");
    ok(run_in(
        &base,
        &work,
        &["release", "add", "v1.0.1", "--patch-of", "v1.0.0"],
    ));
    commit_on(&base, &work, "release/v1.0.1", "the fix\n");
    let said = ok(run_in(
        &base,
        &work,
        &["release", "promote", "v1.0.1", "production"],
    ));
    assert!(said.contains("main has moved on"), "{said}");
    assert_eq!(
        rev(&base, &work, "v1.0.1^{commit}"),
        rev(&base, &work, "release/v1.0.1")
    );
    assert_eq!(rev(&base, &work, "main"), main, "main is left where it was");
    let _ = std::fs::remove_dir_all(&base);
}

/// FEAT-184 R-3: at production a patch lists its commits the integration branch lacks; with
/// main as the integration branch and main moving to the patch, there is nothing to list.
#[test]
fn patch_release_reports_forward_merge() {
    let ok = |o: Output| {
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        String::from_utf8(o.stdout).unwrap()
    };
    let (base, work) = release_scratch("patch-forward");
    cut_first_release(&base, &work);
    ok(git_in(&base, &work, &["branch", "develop", "main"]));
    ok(run_in(
        &base,
        &work,
        &["config", "cadence", "--integration-branch", "develop"],
    ));
    ok(run_in(
        &base,
        &work,
        &["release", "add", "v1.0.1", "--patch-of", "v1.0.0"],
    ));
    commit_on(&base, &work, "release/v1.0.1", "the fix\n");
    let said = ok(run_in(
        &base,
        &work,
        &["release", "promote", "v1.0.1", "production"],
    ));
    assert!(
        said.contains("next, for the agent: bring release/v1.0.1 into develop"),
        "{said}"
    );
    assert!(said.contains("[no-ref] change"), "{said}");
    let notes = ok(run_in(&base, &work, &["doc", "show", "releases/v1.0.1.md"]));
    assert!(notes.contains("To merge forward into develop"), "{notes}");
    let _ = std::fs::remove_dir_all(&base);

    let (base, work) = release_scratch("patch-forward-main");
    cut_first_release(&base, &work);
    ok(run_in(
        &base,
        &work,
        &["release", "add", "v1.0.1", "--patch-of", "v1.0.0"],
    ));
    commit_on(&base, &work, "release/v1.0.1", "the fix\n");
    let said = ok(run_in(
        &base,
        &work,
        &["release", "promote", "v1.0.1", "production"],
    ));
    assert!(!said.contains("next, for the agent"), "{said}");
    assert_eq!(
        rev(&base, &work, "main"),
        rev(&base, &work, "release/v1.0.1")
    );
    let _ = std::fs::remove_dir_all(&base);
}

/// FEAT-184 R-4: a release with no branch gets one before any promotion — in a process whose one
/// stage is the cut, and when the first stage is skipped.
#[test]
fn promote_without_branch_makes_it_first() {
    let ok = |o: Output| {
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        String::from_utf8(o.stdout).unwrap()
    };
    let (base, work) = release_scratch("one-stage");
    ok(run_in(
        &base,
        &work,
        &["config", "cadence", "--release-stages", "live"],
    ));
    let said = ok(run_in(&base, &work, &["release", "promote", "v1.0.0"]));
    assert!(said.contains("created release/v1.0.0"), "{said}");
    assert!(said.contains("tagged v1.0.0"), "{said}");
    assert_eq!(release_json(&base, &work, "v1.0.0")["state"], "shipped");
    let _ = std::fs::remove_dir_all(&base);

    let (base, work) = release_scratch("skip-first");
    let said = ok(run_in(
        &base,
        &work,
        &["release", "promote", "v1.0.0", "staging"],
    ));
    assert!(said.contains("created release/v1.0.0"), "{said}");
    assert_eq!(
        release_json(&base, &work, "v1.0.0")["branch"],
        "release/v1.0.0"
    );
    assert!(!rev(&base, &work, "release/v1.0.0").is_empty());
    let _ = std::fs::remove_dir_all(&base);
}

/// FEAT-191 R-1: an integrated item whose branch never reached its line is an error in `git
/// doctor` and in `doctor` with the git model on; once merged, it is a reminder to delete the
/// branch, not an error. With the model off, `doctor` leaves branches alone.
#[test]
fn git_doctor_unmerged_integrated_items() {
    let (base, work) = togaf_scratch("gd-unmerged");
    git_model_board(&base, &work, false, false);
    let ok = |o: Output| {
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        String::from_utf8(o.stdout).unwrap()
    };
    // Completed with the model off: nothing merged it.
    ok(run_in(
        &base,
        &work,
        &["config", "cadence", "--git-model", "off"],
    ));
    ok(run_in(&base, &work, &["start", "FEAT-001"]));
    commit_file_in(
        &base,
        &work,
        "cart.txt",
        "cart\n",
        "feat: cart\n\nRefs: kanbanr:FEAT-001",
    );
    ok(run_in(&base, &work, &["move", "FEAT-001", "Completed"]));
    let doctor_off = ok(run_in(&base, &work, &["doctor"]));
    assert!(!doctor_off.contains("not merged into"), "{doctor_off}");
    ok(run_in(
        &base,
        &work,
        &["config", "cadence", "--git-model", "on"],
    ));

    let found = run_in(&base, &work, &["git", "doctor"]);
    assert_eq!(found.status.code(), Some(1), "an error exits 1");
    let said = String::from_utf8_lossy(&found.stdout);
    assert!(
        said.contains("FEAT-001: FEAT-001 is Completed (integrated) but feat/FEAT-001-cart is not merged into main"),
        "{said}"
    );
    let doctor = ok(run_in(&base, &work, &["doctor"]));
    assert!(doctor.contains("is not merged into main"), "{doctor}");

    ok(git_in(&base, &work, &["checkout", "-q", "main"]));
    ok(git_in(
        &base,
        &work,
        &[
            "merge",
            "-q",
            "--no-ff",
            "--no-verify",
            "feat/FEAT-001-cart",
            "-m",
            "Merge FEAT-001\n\nRefs: kanbanr:FEAT-001",
        ],
    ));
    let clean = ok(run_in(&base, &work, &["git", "doctor"]));
    assert!(
        clean.contains("FEAT-001 is finished and feat/FEAT-001-cart is merged"),
        "{clean}"
    );
    assert!(!clean.contains("Errors"), "{clean}");
    let _ = std::fs::remove_dir_all(&base);
}

/// FEAT-191 R-2: commits on a line for work that is not integrated are errors, counted with the
/// newest named; a commit that also serves an integrated item is justified.
#[test]
fn git_doctor_unfinished_commits_on_line() {
    let (base, work) = togaf_scratch("gd-line");
    git_model_board(&base, &work, true, false);
    approved_item(&base, &work, "FEAT-002", "Checkout", None);
    let ok = |o: Output| {
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        String::from_utf8(o.stdout).unwrap()
    };
    ok(run_in(
        &base,
        &work,
        &["sprint", "add", "--start", "2026-10-05"],
    ));
    ok(run_in(&base, &work, &["sprint", "start", "SP-001"]));
    // Work waits for a started sprint, and the item is in it (DEF-041).
    ok(run_in(
        &base,
        &work,
        &["sprint", "plan", "SP-001", "FEAT-001", "FEAT-002"],
    ));
    // FEAT-001 is integrated (it has no branch, so nothing to merge).
    ok(run_in(&base, &work, &["move", "FEAT-001", "In Progress"]));
    ok(run_in(&base, &work, &["move", "FEAT-001", "Completed"]));
    ok(run_in(&base, &work, &["start", "FEAT-002"]));
    commit_file_in(
        &base,
        &work,
        "pay.txt",
        "pay\n",
        "wip\n\nRefs: kanbanr:FEAT-002",
    );
    // Merged into the sprint by hand while FEAT-002 is still In Progress.
    ok(git_in(&base, &work, &["checkout", "-q", "sprint/SP-001"]));
    ok(git_in(
        &base,
        &work,
        &[
            "merge",
            "-q",
            "--no-ff",
            "--no-verify",
            "feat/FEAT-002-checkout",
            "-m",
            "Merge FEAT-002\n\nRefs: kanbanr:FEAT-002",
        ],
    ));
    commit_file_in(
        &base,
        &work,
        "both.txt",
        "b\n",
        "shared\n\nRefs: kanbanr:FEAT-001, kanbanr:FEAT-002",
    );
    let newest_for_2 = String::from_utf8_lossy(
        &git_in(&base, &work, &["rev-parse", "--short=7", "sprint/SP-001^"]).stdout,
    )
    .trim()
    .to_string();
    ok(git_in(&base, &work, &["checkout", "-q", "main"]));

    let found = run_in(&base, &work, &["git", "doctor"]);
    assert_eq!(found.status.code(), Some(1));
    let said = String::from_utf8_lossy(&found.stdout);
    assert!(
        said.contains(&format!(
            "sprint/SP-001 has 2 commits serving FEAT-002 (newest {newest_for_2}), which is In Progress, not integrated"
        )),
        "{said}"
    );
    let _ = std::fs::remove_dir_all(&base);
}

/// DEF-012 R-1: on a workflow with no integrate role, commits on a line serving an item at a
/// stage after build are not reported as not integrated.
#[test]
fn git_doctor_no_integrate_role_status_past_build_is_clean() {
    let (base, work) = togaf_scratch("gd-no-integrate");
    git_model_board(&base, &work, true, false);
    let ok = |o: Output| {
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        String::from_utf8(o.stdout).unwrap()
    };
    // The default workflow labels Completed as the integrate stage; take the label off, so no
    // stage holds the role. Written to this test's own board, under the temporary directory.
    let board = base.join("code").join("shop.kanbanr");
    // path-compare: ok, the L-41 guard: the scratch folder is built from the same unresolved temp_dir()
    assert!(board.starts_with(std::env::temp_dir()));
    let file = board.join("projects/shop/config.yaml");
    let mut config: kanbanr_core::yaml::Value =
        kanbanr_core::yaml::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    config["gates"]["Completed"]["roles"] = kanbanr_core::yaml::Value::Array(Vec::new());
    std::fs::write(&file, kanbanr_core::yaml::to_string(&config).unwrap()).unwrap();

    ok(run_in(
        &base,
        &work,
        &["sprint", "add", "--start", "2026-10-05"],
    ));
    ok(run_in(&base, &work, &["sprint", "start", "SP-001"]));
    // Work waits for a started sprint, and the item is in it (DEF-041).
    ok(run_in(
        &base,
        &work,
        &["sprint", "plan", "SP-001", "FEAT-001"],
    ));
    ok(run_in(&base, &work, &["move", "FEAT-001", "In Progress"]));
    ok(run_in(&base, &work, &["move", "FEAT-001", "Completed"]));
    ok(git_in(&base, &work, &["checkout", "-q", "sprint/SP-001"]));
    commit_file_in(
        &base,
        &work,
        "cart.txt",
        "cart\n",
        "cart\n\nRefs: kanbanr:FEAT-001",
    );
    ok(git_in(&base, &work, &["checkout", "-q", "main"]));

    let found = run_in(&base, &work, &["git", "doctor"]);
    let said = String::from_utf8_lossy(&found.stdout);
    assert!(!said.contains("not integrated"), "{said}");
    let _ = std::fs::remove_dir_all(&base);
}

/// FEAT-191 R-3: branches that name nothing on the board, and a release fix the line lacks, are
/// warnings; a forward merge clears the latter; spikes are never reported.
#[test]
fn git_doctor_orphans_and_forward_merges() {
    let (base, work) = togaf_scratch("gd-orphans");
    git_model_board(&base, &work, false, true);
    let ok = |o: Output| {
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        String::from_utf8(o.stdout).unwrap()
    };
    for b in [
        "wip",
        "feat/FEAT-999-x",
        "sprint/SP-099",
        "release/v9",
        "spike/x",
    ] {
        ok(git_in(&base, &work, &["branch", b, "main"]));
    }
    ok(run_in(&base, &work, &["release", "add", "v1"]));
    // FEAT-212 R-17: planned into before it is promoted.
    ok(run_in(&base, &work, &["release", "plan", "v1", "FEAT-001"]));
    ok(run_in(&base, &work, &["release", "promote", "v1"]));
    ok(git_in(&base, &work, &["checkout", "-q", "release/v1"]));
    commit_file_in(
        &base,
        &work,
        "fix.txt",
        "fixed\n",
        "fix: on the release\n\n[no-ref] a test fix",
    );
    ok(git_in(&base, &work, &["checkout", "-q", "main"]));

    let said = ok(run_in(&base, &work, &["git", "doctor"]));
    for want in [
        "wip names no item",
        "feat/FEAT-999-x names FEAT-999, which is not on the board",
        "sprint/SP-099 names no sprint",
        "release/v9 names no release",
        "release/v1 has 1 commit integration lacks",
        "next, for the agent: bring release/v1 into integration with `kanbanr git forward v1`",
    ] {
        assert!(said.contains(want), "missing {want:?} in {said}");
    }
    assert!(!said.contains("spike/x"), "{said}");
    ok(run_in(&base, &work, &["git", "forward", "v1"]));
    let after = ok(run_in(&base, &work, &["git", "doctor"]));
    assert!(!after.contains("release/v1 has"), "{after}");
    let _ = std::fs::remove_dir_all(&base);
}

/// FEAT-191: `git doctor` only reads — the repository's refs and the board's files are the same
/// after it as before.
#[test]
fn git_doctor_is_read_only() {
    let (base, work) = togaf_scratch("gd-readonly");
    git_model_board(&base, &work, true, true);
    let ok = |o: Output| {
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        String::from_utf8(o.stdout).unwrap()
    };
    ok(run_in(
        &base,
        &work,
        &["sprint", "add", "--start", "2026-10-05"],
    ));
    ok(run_in(&base, &work, &["sprint", "start", "SP-001"]));
    ok(git_in(&base, &work, &["branch", "wip", "main"]));
    let where_json: serde_json::Value =
        serde_json::from_str(&ok(run_in(&base, &work, &["--json", "where"]))).unwrap();
    let board = std::path::PathBuf::from(where_json["data_dir"].as_str().unwrap());
    let refs = || ok(git_in(&base, &work, &["for-each-ref"]));
    let (refs_before, board_before) = (refs(), snapshot(&board));
    let _ = run_in(&base, &work, &["git", "doctor"]);
    let _ = run_in(&base, &work, &["doctor"]);
    assert_eq!(refs(), refs_before, "no ref moved");
    assert_eq!(snapshot(&board), board_before, "no board file changed");
    let _ = std::fs::remove_dir_all(&base);
}

/// FEAT-201 R-3: a new board's README is committed with its first project and follows its
/// projects; a board without one is told how to get it, and `kanbanr readme` writes it.
#[test]
fn new_board_has_a_readme() {
    let (base, work) = togaf_scratch("board-readme");
    let ok = |o: Output| {
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        String::from_utf8(o.stdout).unwrap()
    };
    ok(run_in(
        &base,
        &work,
        &[
            "init",
            "shop",
            "--author",
            "A",
            "--email",
            "a@x",
            "--no-hooks",
        ],
    ));
    let where_json: serde_json::Value =
        serde_json::from_str(&ok(run_in(&base, &work, &["--json", "where"]))).unwrap();
    let board = std::path::PathBuf::from(where_json["data_dir"].as_str().unwrap());
    let board_git = |args: &[&str]| -> String {
        String::from_utf8_lossy(
            &Command::new("git")
                .args(args)
                .current_dir(&board)
                .output()
                .unwrap()
                .stdout,
        )
        .to_string()
    };
    assert_eq!(
        board_git(&["ls-files", "README.md"]).trim(),
        "README.md",
        "committed"
    );
    assert!(board_git(&["status", "--porcelain"]).trim().is_empty());
    let readme = std::fs::read_to_string(board.join("README.md")).unwrap();
    assert!(
        readme.contains("**shop**") && readme.contains("kanbanr serve --data-dir"),
        "{readme}"
    );

    ok(run_in(&base, &work, &["project", "init", "ops"]));
    let readme = std::fs::read_to_string(board.join("README.md")).unwrap();
    assert!(
        readme.contains("**ops**"),
        "a new project joins the list:\n{readme}"
    );

    // A board from before: no README. Doctor says how to get one, and `kanbanr readme` writes it.
    std::fs::remove_file(board.join("README.md")).unwrap();
    board_git(&["commit", "-qam", "an older board"]);
    let doctor = ok(run_in(&base, &work, &["doctor"]));
    assert!(doctor.contains("`kanbanr readme` writes one"), "{doctor}");
    let said = ok(run_in(&base, &work, &["readme"]));
    assert!(said.contains("wrote the board README"), "{said}");
    assert_eq!(board_git(&["ls-files", "README.md"]).trim(), "README.md");
    let doctor = ok(run_in(&base, &work, &["doctor"]));
    assert!(!doctor.contains("kanbanr readme"), "{doctor}");
    let again = ok(run_in(&base, &work, &["readme"]));
    assert!(again.contains("up to date"), "{again}");
    let _ = std::fs::remove_dir_all(&base);
}

fn ident(o: Output) -> Output {
    o
}

/// DEF-053 R-2: setup records the code folder's remote on the project and links it from the board
/// README; `project edit` changes or drops it; `claude sync` refreshes an old README block.
#[test]
fn setup_records_the_code_folders_remote_as_the_repository() {
    let (base, work) = togaf_scratch("def53-repo");
    let ok = |o: Output| {
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        String::from_utf8(o.stdout).unwrap()
    };
    // A folder with no remote: nothing recorded, nothing asked about it.
    ok(ident(git_in(&base, &work, &["init", "-q"])));
    let questions = setup_questions_here(&base, &work);
    assert!(!questions.iter().any(|q| q.contains("code repository")));
    let v: serde_json::Value =
        serde_json::from_str(&ok(run_in(&base, &work, &["--json", "where"]))).unwrap();
    assert!(v["suggested_repository"].is_null());

    ok(ident(git_in(
        &base,
        &work,
        &[
            "remote",
            "add",
            "origin",
            "git@git.example.invalid:acme/shop.git",
        ],
    )));
    let v: serde_json::Value =
        serde_json::from_str(&ok(run_in(&base, &work, &["--json", "where"]))).unwrap();
    assert_eq!(v["suggested_repository"]["name"], "acme/shop");
    let questions = setup_questions_here(&base, &work);
    assert_eq!(
        questions
            .iter()
            .filter(|q| q.contains("code repository"))
            .count(),
        1
    );

    let said = ok(run_in(
        &base,
        &work,
        &[
            "init",
            "shop",
            "--author",
            "A",
            "--email",
            "a@x",
            "--no-hooks",
        ],
    ));
    assert!(
        said.contains("✓ code repository: git@git.example.invalid:acme/shop.git"),
        "{said}"
    );
    assert!(
        said.contains("kanbanr project edit shop --repository"),
        "{said}"
    );
    let v: serde_json::Value =
        serde_json::from_str(&ok(run_in(&base, &work, &["--json", "where"]))).unwrap();
    let board = std::path::PathBuf::from(v["data_dir"].as_str().unwrap());
    // L-41: the board is this test's own, in the temp dir, before the next write.
    assert!(
        board
            .canonicalize()
            .unwrap()
            .starts_with(base.canonicalize().unwrap()),
        "{board:?}"
    );
    let config = std::fs::read_to_string(board.join("projects/shop/config.yaml")).unwrap();
    assert!(
        config.contains("git@git.example.invalid:acme/shop.git"),
        "{config}"
    );
    assert!(!config.contains("private"), "{config}");
    let readme_path = board.join("README.md");
    let readme = std::fs::read_to_string(&readme_path).unwrap();
    assert!(readme.contains("# shop: plan and evidence"), "{readme}");
    assert!(
        readme.contains("[acme/shop](https://git.example.invalid/acme/shop)"),
        "{readme}"
    );

    ok(run_in(
        &base,
        &work,
        &["project", "edit", "shop", "--repository-private", "on"],
    ));
    let readme = std::fs::read_to_string(&readme_path).unwrap();
    assert!(readme.contains("acme/shop"), "{readme}");
    assert!(
        !readme.contains("https://git.example.invalid/acme/shop"),
        "{readme}"
    );
    ok(run_in(
        &base,
        &work,
        &["project", "edit", "shop", "--repository", ""],
    ));
    let readme = std::fs::read_to_string(&readme_path).unwrap();
    assert!(!readme.contains("acme/shop"), "{readme}");
    let refused = run_in(
        &base,
        &work,
        &["project", "edit", "shop", "--repository-private", "on"],
    );
    assert!(!refused.status.success());
    assert!(
        String::from_utf8_lossy(&refused.stderr).contains("no code repository is recorded"),
        "{}",
        String::from_utf8_lossy(&refused.stderr)
    );

    // An older README block, with the owner's line above it, is refreshed by `claude sync`.
    ok(run_in(
        &base,
        &work,
        &[
            "project",
            "edit",
            "shop",
            "--repository",
            "https://git.example.invalid/acme/shop.git",
        ],
    ));
    let current = std::fs::read_to_string(&readme_path).unwrap();
    let start = current.find("<!-- kanbanr:readme:start -->").unwrap();
    let end =
        current.find("<!-- kanbanr:readme:end -->").unwrap() + "<!-- kanbanr:readme:end -->".len();
    let old = format!(
        "Owner line.\n\n{}\n# A kanbanr board\n{}\n",
        "<!-- kanbanr:readme:start -->", "<!-- kanbanr:readme:end -->"
    );
    assert!(end > start);
    std::fs::write(&readme_path, old).unwrap();
    let charter = base.join("charter.yaml");
    std::fs::write(&charter, "purpose: Keep the plan with the work.\n").unwrap();
    let _ = run_in(
        &base,
        &work,
        &["charter", "set", "--file", charter.to_str().unwrap()],
    );
    let synced = ok(run_in(&base, &work, &["claude", "sync"]));
    assert!(synced.contains("readme: refreshed"), "{synced}");
    let readme = std::fs::read_to_string(&readme_path).unwrap();
    assert!(readme.starts_with("Owner line."), "{readme}");
    assert!(readme.contains("# shop: plan and evidence"), "{readme}");
    let _ = std::fs::remove_dir_all(&base);
}

fn copy_dir(from: &std::path::Path, to: &std::path::Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap().flatten() {
        let target = to.join(entry.file_name());
        if entry.path().is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), &target).unwrap();
        }
    }
}

/// FEAT-187: a board kanbanr 0.1.7 made is refused by every command with the remedy, until
/// `kanbanr migrate` brings it up to date in one commit; then it reads as 0.1.7 read it, and a
/// second run has nothing to do.
#[test]
fn cli_migrate_brings_a_v017_board_up_to_date() {
    let (base, work) = togaf_scratch("migrate");
    let board = base.join("board");
    copy_dir(
        &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/v017/board"),
        &board,
    );
    std::fs::rename(board.join("dot-git"), board.join(".git")).unwrap();
    // L-41: the board is this test's own copy, in the temp dir, before the first write.
    // path-compare: ok, the L-41 guard: the scratch folder is built from the same unresolved temp_dir()
    assert!(board.starts_with(std::env::temp_dir()));
    let dir = board.to_str().unwrap();
    let run = |args: &[&str]| {
        let mut all = vec!["--data-dir", dir, "--project", "demo"];
        all.extend_from_slice(args);
        run_in(&base, &work, &all)
    };
    let text = |o: &Output| {
        format!(
            "{}{}",
            String::from_utf8_lossy(&o.stdout),
            String::from_utf8_lossy(&o.stderr)
        )
    };

    let refused = run(&["board"]);
    assert!(!refused.status.success());
    assert!(
        text(&refused).contains("run `kanbanr migrate`"),
        "{}",
        text(&refused)
    );

    let migrated = run(&["migrate"]);
    assert!(migrated.status.success(), "{}", text(&migrated));
    let out = text(&migrated);
    assert!(out.contains("migrated 4 project(s) to schema 5"), "{out}");
    assert!(out.contains("committed"), "{out}");
    assert!(!out.contains("could not be verified"), "{out}");

    // What 0.1.7 had awaiting review (`review --pending --json` on the fixture), and nothing else.
    let review = run(&["--json", "review", "--pending"]);
    assert!(review.status.success(), "{}", text(&review));
    let pending: serde_json::Value = serde_json::from_slice(&review.stdout).unwrap();
    let mut got: Vec<String> = pending
        .as_array()
        .unwrap()
        .iter()
        .map(|e| format!("{} {}", e["code"].as_str().unwrap(), e["approval"]))
        .collect();
    got.sort();
    assert_eq!(
        got,
        [
            "FEAT-002 \"lapsed\"",
            "FEAT-003 \"missing\"",
            "FEAT-005 \"lapsed\"",
            "FEAT-009 \"missing\""
        ]
    );

    let again = run(&["migrate"]);
    assert!(again.status.success(), "{}", text(&again));
    assert!(
        text(&again).contains("nothing to migrate"),
        "{}",
        text(&again)
    );
    let _ = std::fs::remove_dir_all(&base);
}

/// FEAT-202 R-1: the build scripts find the monitor and the skill from where the crate is when the
/// script runs. `env!` would fix the folder the script was compiled in, and a build cache reused one
/// compiled in a deleted worktree: the installed binary had no monitor and no skill.
#[test]
fn build_scripts_read_the_manifest_dir_at_run_time() {
    let compiled_in = concat!("env!(\"CARGO_MANIFEST", "_DIR\")");
    for (name, source) in [
        ("kanbanr-cli/build.rs", include_str!("../build.rs")),
        (
            "kanbanr-server/build.rs",
            include_str!("../../kanbanr-server/build.rs"),
        ),
    ] {
        assert!(
            !source.contains(compiled_in),
            "{name} fixes the folder at compile time"
        );
        assert!(
            source.contains("std::env::var(\"CARGO_MANIFEST_DIR\")"),
            "{name} reads the folder when it runs"
        );
    }
}

/// A scratch code repository with a default-process board `shop` and one milestone `MS-1`
/// (FEAT-200's tests). Returns (base, work); both live under the temp dir.
fn diagram_scratch(tag: &str) -> (std::path::PathBuf, std::path::PathBuf) {
    let (base, work) = togaf_scratch(tag);
    let ok = |o: Output| {
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        o
    };
    ok(git_in(&base, &work, &["init", "-q", "-b", "main"]));
    ok(run_in(
        &base,
        &work,
        &[
            "init",
            "shop",
            "--author",
            "A",
            "--email",
            "a@x",
            "--no-hooks",
        ],
    ));
    ok(run_in(
        &base,
        &work,
        &["milestone", "add", "--name", "M", "--code", "MS-1"],
    ));
    (base, work)
}

/// FEAT-200 R-17: `config diagrams` shows the setting, `--strict on|off` sets it, and off leaves
/// the key absent from config.yaml, as it was before anyone chose.
#[test]
fn cli_config_diagrams_strict_toggles() {
    let (base, work) = diagram_scratch("diagrams-config");
    let ok = |args: &[&str]| {
        let o = run_in(&base, &work, args);
        assert!(
            o.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&o.stderr)
        );
        String::from_utf8_lossy(&o.stdout).to_string()
    };
    let board = std::path::PathBuf::from(ok(&["where"]).trim());
    let config = || std::fs::read_to_string(board.join("projects/shop/config.yaml")).unwrap();
    assert!(!config().contains("diagrams"), "absent until chosen");
    assert_eq!(ok(&["config", "diagrams"]).trim(), "strict: off");

    assert!(ok(&["config", "diagrams", "--strict", "on"]).contains("diagrams strict: on"));
    assert!(config().contains("strict: true"), "{}", config());
    assert_eq!(ok(&["config", "diagrams"]).trim(), "strict: on");
    let json: serde_json::Value =
        serde_json::from_str(&ok(&["--json", "config", "diagrams"])).unwrap();
    assert_eq!(json["strict"], true);

    assert!(ok(&["config", "diagrams", "--strict", "off"]).contains("diagrams strict: off"));
    assert!(!config().contains("diagrams"), "off is absent again");
    assert_eq!(ok(&["config", "diagrams"]).trim(), "strict: off");
    let _ = std::fs::remove_dir_all(&base);
}

/// FEAT-200 R-12: `process check` accepts `diagrams_valid` in a gate's `requires` and `warns`, a
/// misspelling is refused naming it, and `process checks` lists it with what it means.
#[test]
fn cli_process_check_accepts_diagrams_valid() {
    let (base, _) = togaf_scratch("diagrams-process");
    let empty = base.join("empty");
    std::fs::create_dir_all(&empty).unwrap();
    let file = base.join("mine.yaml");
    let workflow = "statuses: [Planned, Doing, Done]\ndefault_state: Planned\n\
                    displayed_states: [Planned, Doing, Done]\nterminal_states: [Done]\n\
                    transitions: {Planned: [Doing], Doing: [Done]}\n\
                    gates:\n  Doing: {requires: [diagrams_valid]}\n  Done: {warns: [diagrams_valid]}\n";
    std::fs::write(&file, workflow).unwrap();
    let out = run_in(&base, &empty, &["process", "check", file.to_str().unwrap()]);
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success(),
        "{text}{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(text.contains("no problems"), "{text}");

    std::fs::write(
        &file,
        workflow.replace("[diagrams_valid]}\n  Done", "[diagrams_vaild]}\n  Done"),
    )
    .unwrap();
    let out = run_in(&base, &empty, &["process", "check", file.to_str().unwrap()]);
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success());
    assert!(
        err.contains("'diagrams_vaild'") && err.contains("diagrams_valid"),
        "{err}"
    );

    let out = run_in(&base, &empty, &["process", "checks"]);
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success());
    assert!(
        text.lines()
            .any(|l| l.contains("diagrams_valid") && l.contains("diagram lint")),
        "{text}"
    );
    let _ = std::fs::remove_dir_all(&base);
}

/// FEAT-200 R-2: strict off, `feature add` writes the item and prints each diagram problem on
/// stderr; `--json` carries them as `diagram_warnings` instead.
#[test]
fn cli_feature_add_prints_diagram_warning() {
    let (base, work) = diagram_scratch("diagrams-warn");
    let spec = "# Spec\n\n```mermaid\nsequenceDiagram\n  A->>B: one; two\n```\n";
    let add = [
        "feature",
        "add",
        "--milestone",
        "MS-1",
        "--spec",
        spec,
        "--title",
    ];
    let out = run_in(&base, &work, &[&add[..], &["Broken"]].concat());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{stderr}");
    assert!(
        String::from_utf8_lossy(&out.stdout).contains("created FEAT-001"),
        "the write succeeds"
    );
    assert!(
        stderr.contains("diagram: FEAT-001 spec, diagram #1, line 5:")
            && stderr.contains("(semicolon_in_text)"),
        "{stderr}"
    );

    let out = run_in(&base, &work, &[&["--json"], &add[..], &["Again"]].concat());
    assert!(out.status.success());
    assert!(!String::from_utf8_lossy(&out.stderr).contains("diagram:"));
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["diagram_warnings"][0]["rule"], "semicolon_in_text");
    let _ = std::fs::remove_dir_all(&base);
}

/// FEAT-197: run a command in a coverage scratch board, returning (success, stdout, stderr).
fn coverage_run(base: &Path, work: &Path, args: &[&str]) -> (bool, String, String) {
    let o = run_in(base, work, args);
    (
        o.status.success(),
        String::from_utf8_lossy(&o.stdout).to_string(),
        String::from_utf8_lossy(&o.stderr).to_string(),
    )
}

/// FEAT-197: as [`coverage_run`], failing the test when the command fails.
fn coverage_ok(base: &Path, work: &Path, args: &[&str]) -> (String, String) {
    let (ok, out, err) = coverage_run(base, work, args);
    assert!(ok, "{args:?}: {err}");
    (out, err)
}

/// FEAT-197 R-4: with no coverage rules, writes carry no `coverage_warnings`, print no coverage
/// line, and doctor says nothing about coverage; `config coverage` says there are none.
#[test]
fn coverage_silent_without_rules() {
    let (base, work) = diagram_scratch("coverage-none");
    let ok = |args: &[&str]| coverage_ok(&base, &work, args);
    ok(&[
        "doc",
        "add",
        "architecture/zachman.md",
        "--content",
        "# Zachman\n",
    ]);
    let (out, _) = ok(&[
        "--json",
        "feature",
        "add",
        "--milestone",
        "MS-1",
        "--title",
        "One",
    ]);
    assert!(!out.contains("coverage_warnings"), "{out}");
    for args in [
        &["feature", "edit", "FEAT-001", "--title", "Uno"][..],
        &["move", "FEAT-001", "Deferred"],
        &[
            "doc",
            "add",
            "architecture/catalog.md",
            "--content",
            "# Catalog\n",
        ],
    ] {
        let (_, err) = ok(args);
        assert!(!err.contains("coverage:"), "{args:?}: {err}");
    }
    let (out, _) = ok(&["--json", "move", "FEAT-001", "Planned"]);
    assert!(!out.contains("coverage_warnings"), "{out}");
    let (doctor, _) = ok(&["doctor"]);
    // FTR-059's hook findings name the scratch folder, whose name holds "coverage": judge only
    // the lines that do not name it. By the folder's own name (L-46): doctor prints the resolved
    // path, which on Windows and macOS is not the one the test was given (DEF-129).
    let scratch = base.file_name().unwrap().to_string_lossy().to_string();
    assert!(
        !doctor
            .lines()
            .filter(|l| !l.contains(&scratch))
            .any(|l| l.contains("coverage")),
        "{doctor}"
    );
    let (shown, _) = ok(&["config", "coverage"]);
    assert!(shown.contains("no coverage rules"), "{shown}");
    let _ = std::fs::remove_dir_all(&base);
}

/// FEAT-197 R-5: with a rule set from a file, adding, editing, defining and moving an item each
/// warn of the rule it fails — on stderr, and as `coverage_warnings` under `--json` — until the
/// view doc links it.
#[test]
fn coverage_warns_on_item_events() {
    let (base, work) = diagram_scratch("coverage-items");
    let ok = |args: &[&str]| coverage_ok(&base, &work, args);
    ok(&[
        "doc",
        "add",
        "architecture/zachman.md",
        "--content",
        "# Zachman\n",
    ]);
    let rules = base.join("rules.yaml");
    std::fs::write(
        &rules,
        "coverage:\n  - id: zachman\n    description: the matrix lists every item\n    \
         referenced_from: architecture/zachman.md\n",
    )
    .unwrap();
    let (set, _) = ok(&["config", "coverage", "--from-file", rules.to_str().unwrap()]);
    assert!(set.contains("zachman"), "{set}");
    let warning = "coverage: [zachman] FEAT-001 is not referenced from architecture/zachman.md \
                   — add a link to it there";

    let (out, err) = ok(&["feature", "add", "--milestone", "MS-1", "--title", "One"]);
    assert!(out.contains("created FEAT-001"), "the write is kept: {out}");
    assert!(err.contains(warning), "add: {err}");
    let (_, err) = ok(&["feature", "edit", "FEAT-001", "--title", "Uno"]);
    assert!(err.contains(warning), "edit: {err}");
    let def = base.join("def.yaml");
    std::fs::write(&def, "statement: One thing for someone so that something\n").unwrap();
    let (_, err) = ok(&[
        "feature",
        "define",
        "FEAT-001",
        "--file",
        def.to_str().unwrap(),
    ]);
    assert!(err.contains(warning), "define: {err}");
    let (_, err) = ok(&["move", "FEAT-001", "Deferred"]);
    assert!(err.contains(warning), "move: {err}");
    let (json, err) = ok(&["--json", "move", "FEAT-001", "Planned"]);
    assert!(
        !err.contains("coverage:"),
        "--json prints nothing extra: {err}"
    );
    let v: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert_eq!(v["coverage_warnings"][0]["rule"], "zachman");
    assert_eq!(v["coverage_warnings"][0]["subject"]["id"], "FEAT-001");
    let (shown, _) = ok(&["config", "coverage"]);
    assert!(
        shown.contains("zachman") && shown.contains("1/1 uncovered  architecture/zachman.md"),
        "{shown}"
    );

    // Linked from the view, the item is covered.
    ok(&[
        "doc",
        "add",
        "architecture/zachman.md",
        "--content",
        "# Zachman\n\n| [FEAT-001](/p/shop/feature/FEAT-001) |\n",
    ]);
    let (_, err) = ok(&["feature", "edit", "FEAT-001", "--title", "One"]);
    assert!(!err.contains("coverage:"), "{err}");
    let (shown, _) = ok(&["config", "coverage"]);
    assert!(shown.contains("0/1 uncovered"), "{shown}");
    ok(&["config", "coverage", "--clear"]);
    let (shown, _) = ok(&["config", "coverage"]);
    assert!(shown.contains("no coverage rules"), "{shown}");
    let _ = std::fs::remove_dir_all(&base);
}

/// FEAT-197 R-6: accepting an ADR warns when no architecture view indexes it; writing a doc under
/// a catalogued folder warns until the catalog links it; deleting the catalog warns that its rule
/// has no source.
#[test]
fn coverage_warns_on_adr_accept_and_doc_write() {
    let (base, work) = diagram_scratch("coverage-adr-doc");
    let ok = |args: &[&str]| coverage_ok(&base, &work, args);
    ok(&[
        "doc",
        "add",
        "architecture/index.md",
        "--content",
        "# Index\n",
    ]);
    ok(&[
        "doc",
        "add",
        "architecture/catalog.md",
        "--content",
        "# Catalog\n",
    ]);
    let rules = base.join("rules.yaml");
    std::fs::write(
        &rules,
        "- id: adr-index\n  every: adr\n  referenced_from: architecture/\n\
         - id: catalog\n  every: doc\n  under: architecture/components/\n  \
         referenced_from: architecture/catalog.md\n",
    )
    .unwrap();
    ok(&["config", "coverage", "--from-file", rules.to_str().unwrap()]);

    let adr = "---\nid: ADR-0001\nstatus: proposed\n---\n\n# Cache carts\n\n## Context\n\nSlow.\n\n\
               ## Decision\n\nCache them.\n\n## Alternatives considered\n\nNone.\n\n\
               ## Consequences\n\nStale reads.\n\n## Compliance\n\nA test.\n";
    // `--content=` because the text starts with `---`, which would read as a flag.
    let content = format!("--content={adr}");
    ok(&["doc", "add", "decisions/0001-cache-carts.md", &content]);
    let (out, err) = ok(&["adr", "accept", "ADR-0001"]);
    assert!(out.contains("ADR-0001 accepted"), "{out}");
    assert!(
        err.contains(
            "coverage: [adr-index] ADR-0001 is not referenced from architecture/ — add a link to \
             it there"
        ),
        "accept: {err}"
    );
    let (_, err) = ok(&[
        "doc",
        "add",
        "architecture/index.md",
        "--content",
        "# Index\n\n- [ADR-0001](../decisions/0001-cache-carts.md)\n",
    ]);
    assert!(
        !err.contains("adr-index"),
        "indexed by a relative link: {err}"
    );

    let (_, err) = ok(&[
        "doc",
        "add",
        "architecture/components/store.md",
        "--content",
        "# Store\n",
    ]);
    assert!(
        err.contains(
            "coverage: [catalog] architecture/components/store.md is not referenced from \
             architecture/catalog.md — add a link to it there"
        ),
        "doc write: {err}"
    );
    let (_, err) = ok(&[
        "doc",
        "add",
        "architecture/catalog.md",
        "--content",
        "# Catalog\n\n- [Store](components/store.md)\n",
    ]);
    assert!(!err.contains("coverage:"), "{err}");
    let (_, err) = ok(&["doc", "rm", "architecture/catalog.md"]);
    assert!(
        err.contains("coverage: [catalog] architecture/catalog.md is not on the board"),
        "doc delete: {err}"
    );
    let (doctor, _) = ok(&["doctor"]);
    assert!(
        doctor.contains("coverage rule 'catalog': architecture/catalog.md is not on the board"),
        "{doctor}"
    );
    let _ = std::fs::remove_dir_all(&base);
}

// ---- agent scopes (FEAT-214) --------------------------------------------------------------------
//
// A scope governs only a board outside the system temporary directory (D7), so these boards live in
// the build tree, with the fence unset for these runs alone. Every command names the board and the
// project explicitly, and each test first asserts, by canonical path, that the board it reaches is
// its own.

/// A code repository with kanbanr's hooks, a board beside it with one approved item In Progress
/// (its build stage) holding two tasks and one requirement, and a second item.
struct ScopeFx {
    base: PathBuf,
    board: PathBuf,
    work: PathBuf,
    home: PathBuf,
}

impl ScopeFx {
    fn new(tag: &str) -> ScopeFx {
        let base = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
            .join(format!("scopes-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let fx = ScopeFx {
            board: base.join("board"),
            work: base.join("code").join("shop"),
            home: base.join("home"),
            base,
        };
        std::fs::create_dir_all(&fx.home).unwrap();
        std::fs::create_dir_all(&fx.work).unwrap();
        fx.ok_git(&fx.work, &["init", "-q", "-b", "main"]);
        fx.ok_git(
            &fx.work,
            &[
                "commit",
                "-q",
                "--allow-empty",
                "-m",
                "[no-ref] initial commit",
            ],
        );
        fx.ok(&fx.work, &["identity", "--name", "A", "--email", "a@x"]);
        // Its own board, by canonical path, before anything is written to it.
        let wher = fx.ok(&fx.work, &["where"]);
        assert_eq!(
            std::fs::canonicalize(wher.trim()).unwrap(),
            std::fs::canonicalize(&fx.board).unwrap(),
            "the test's own board"
        );
        // path-compare: ok, the L-41 guard: the scratch folder is built from the same unresolved temp_dir()
        assert!(!fx.board.starts_with(std::env::temp_dir()), "governed (D7)");
        fx.ok(&fx.work, &["project", "init", "shop"]);
        fx.ok(
            &fx.work,
            &["milestone", "add", "--name", "M", "--code", "MS-001"],
        );
        fx.ok(
            &fx.work,
            &["feature", "add", "--title", "Cart", "--milestone", "MS-001"],
        );
        fx.ok(
            &fx.work,
            &[
                "feature",
                "add",
                "--title",
                "Other",
                "--milestone",
                "MS-001",
            ],
        );
        let def = fx.base.join("def.yaml");
        std::fs::write(
            &def,
            "statement: Keep a cart\nrequirements:\n  - kind: functional\n    text: THE SYSTEM \
             SHALL keep a cart.\n    tests:\n      - name: cart::keeps\n        kind: unit\n        \
             state: planned\n",
        )
        .unwrap();
        for code in ["FEAT-001", "FEAT-002"] {
            fx.ok(
                &fx.work,
                &["feature", "define", code, "--file", def.to_str().unwrap()],
            );
            // A verdict is the person's: core refuses one from a Claude session (FTR-028).
            fx.person_ok(&fx.work, &["approve", code]);
            fx.ok(&fx.work, &["move", code, "In Progress"]);
            fx.ok(&fx.work, &["todo", "add", code, "--description", "work"]);
            fx.ok(&fx.work, &["task", "add", code, "TL-001", "--text", "one"]);
            fx.ok(&fx.work, &["task", "add", code, "TL-001", "--text", "two"]);
        }
        fx.ok(&fx.work, &["git", "install-hooks"]);
        fx.register_claude_hooks();
        fx
    }

    /// The hooks that tell an agent from the coordinator, in the project's settings.
    fn register_claude_hooks(&self) {
        let dir = self.work.join(".claude");
        std::fs::create_dir_all(&dir).unwrap();
        let hook = |matcher: &str, command: &str| serde_json::json!([{ "matcher": matcher, "hooks": [{ "type": "command", "command": command }] }]);
        let settings = serde_json::json!({ "hooks": {
            "PreToolUse": [
                hook("Bash", "kanbanr git guard")[0].clone(),
                hook("Write|Edit", "kanbanr claude guard")[0].clone(),
                hook("AskUserQuestion", "kanbanr decisions asked")[0].clone(),
            ],
            "PostToolUse": [
                hook("Bash", "kanbanr capture")[0].clone(),
                hook("AskUserQuestion", "kanbanr decisions heard")[0].clone(),
            ],
        }});
        std::fs::write(dir.join("settings.json"), settings.to_string()).unwrap();
    }

    fn unregister_claude_hooks(&self) {
        let _ = std::fs::remove_file(self.work.join(".claude").join("settings.json"));
    }

    /// The test build first on PATH, so the git hooks run it.
    fn path(&self) -> String {
        format!(
            "{}:{}",
            cli().parent().unwrap().display(),
            std::env::var("PATH").unwrap_or_default()
        )
    }

    fn env(&self, c: &mut Command) {
        c.env("HOME", &self.home)
            .env("PATH", self.path())
            .env("KANBANR_DATA_DIR", &self.board)
            .env("KANBANR_PROJECT", "shop")
            // These tests run as a Claude Code session does; a person's terminal has no CLAUDECODE.
            .env("CLAUDECODE", "1")
            .env_remove("KANBANR_BOARD_FENCE")
            .env_remove("KANBANR_PUSH")
            .env_remove("CLAUDE_CONFIG_DIR")
            .env_remove("KANBANR_PROCESSES_DIR")
            .env("GIT_AUTHOR_NAME", "T")
            .env("GIT_AUTHOR_EMAIL", "t@x")
            .env("GIT_COMMITTER_NAME", "T")
            .env("GIT_COMMITTER_EMAIL", "t@x")
            .stdin(std::process::Stdio::null());
    }

    fn run(&self, dir: &Path, args: &[&str]) -> Output {
        let mut c = Command::new(cli());
        c.args(args).current_dir(dir);
        self.env(&mut c);
        c.output().expect("run kanbanr CLI")
    }

    /// A command from the person's own terminal: no CLAUDECODE (FTR-028).
    fn person_ok(&self, dir: &Path, args: &[&str]) -> String {
        let mut c = Command::new(cli());
        c.args(args).current_dir(dir);
        self.env(&mut c);
        c.env_remove("CLAUDECODE");
        let o = c.output().expect("run kanbanr CLI");
        assert!(
            o.status.success(),
            "{args:?} failed: {}",
            String::from_utf8_lossy(&o.stderr)
        );
        String::from_utf8(o.stdout).unwrap()
    }

    fn ok(&self, dir: &Path, args: &[&str]) -> String {
        let o = self.run(dir, args);
        assert!(
            o.status.success(),
            "{args:?} failed: {}",
            String::from_utf8_lossy(&o.stderr)
        );
        String::from_utf8(o.stdout).unwrap()
    }

    /// A command refused: its stderr.
    fn refused(&self, dir: &Path, args: &[&str]) -> String {
        let o = self.run(dir, args);
        assert!(!o.status.success(), "{args:?} was not refused");
        String::from_utf8_lossy(&o.stderr).to_string()
    }

    fn git(&self, dir: &Path, args: &[&str]) -> Output {
        let mut c = Command::new("git");
        c.args(args).current_dir(dir);
        self.env(&mut c);
        c.output().expect("run git")
    }

    fn ok_git(&self, dir: &Path, args: &[&str]) -> String {
        let o = self.git(dir, args);
        assert!(
            o.status.success(),
            "git {args:?} failed: {}",
            String::from_utf8_lossy(&o.stderr)
        );
        String::from_utf8(o.stdout).unwrap()
    }

    /// A worktree where Claude Code makes an agent's: `.claude/worktrees/<name>`.
    fn worktree(&self, name: &str) -> PathBuf {
        let rel = format!(".claude/worktrees/{name}");
        self.ok_git(&self.work, &["worktree", "add", "-q", &rel, "-b", name]);
        self.work.join(rel)
    }

    /// Issue a build scope for FEAT-001 and claim it from a fresh agent worktree.
    fn claimed(&self, name: &str) -> PathBuf {
        let out = self.ok(&self.work, &["scope", "issue", "build", "FEAT-001"]);
        let id = out.split_whitespace().nth(1).unwrap().to_string();
        let wt = self.worktree(name);
        self.ok(&wt, &["scope", "claim", &id]);
        wt
    }

    fn feature_status(&self, code: &str) -> String {
        let v: serde_json::Value =
            serde_json::from_str(&self.ok(&self.work, &["export", code, "--format", "json"]))
                .unwrap();
        v["status"].as_str().unwrap_or_default().to_string()
    }

    /// The Bash guard, called as a sub-agent (the payload carries an `agent_id`).
    fn guard(&self, cwd: &Path, command: &str) -> String {
        self.guard_as(cwd, command, true)
    }

    /// The Bash guard, called as a sub-agent or, without `agent_id`, as the coordinator.
    fn guard_as(&self, cwd: &Path, command: &str, agent: bool) -> String {
        let mut c = Command::new(cli());
        c.args(["git", "guard"]).current_dir(cwd);
        self.env(&mut c);
        c.stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped());
        let mut child = c.spawn().unwrap();
        use std::io::Write as _;
        child
            .stdin
            .take()
            .unwrap()
            .write_all(
                {
                    let mut p = serde_json::json!({"tool_input": {"command": command}, "cwd": cwd});
                    if agent {
                        p["agent_id"] = serde_json::json!("a1b2c3");
                    }
                    p
                }
                .to_string()
                .as_bytes(),
            )
            .unwrap();
        String::from_utf8(child.wait_with_output().unwrap().stdout).unwrap()
    }
}

impl Drop for ScopeFx {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.base);
    }
}

/// FEAT-214 R-1: `scope issue` records the scope with its issuer, item, operations, branch, issue
/// time and expiry, and prints the boundary table with the claim command. It is refused until the
/// pre-push hook is installed, for an item not at the build stage, and for longer than 72 hours.
#[test]
fn scope_issue_records_and_prints_the_brief() {
    let fx = ScopeFx::new("issue");
    fx.ok(&fx.work, &["git", "uninstall-hooks"]);
    let err = fx.refused(&fx.work, &["scope", "issue", "build", "FEAT-001"]);
    assert!(err.contains("kanbanr git install-hooks"), "{err}");
    fx.ok(&fx.work, &["git", "install-hooks"]);
    let err = fx.refused(
        &fx.work,
        &["scope", "issue", "build", "FEAT-001", "--for", "100h"],
    );
    assert!(err.contains("72 hours"), "{err}");
    fx.ok(&fx.work, &["move", "FEAT-002", "Planned"]);
    let err = fx.refused(&fx.work, &["scope", "issue", "build", "FEAT-002"]);
    assert!(
        err.contains("move it first: `kanbanr move FEAT-002 \"In Progress\"`"),
        "{err}"
    );

    let out = fx.ok(
        &fx.work,
        &[
            "scope",
            "issue",
            "build",
            "FEAT-001",
            "--for",
            "4h",
            "--note",
            "T1 and T2",
        ],
    );
    for want in [
        "issued SC-001 (build, FEAT-001) — created feat/FEAT-001-cart",
        "## Your boundaries — kanbanr agent scope SC-001 (build, FEAT-001), enforced by kanbanr",
        "First, in your worktree: `kanbanr scope claim SC-001` (switches you to feat/FEAT-001-cart)",
        "| FEAT-001's record | `kanbanr task state FEAT-001 <TL> <T> <state>`",
        "| Remote | nothing | `git push`, `kanbanr sync` |",
        "Note: T1 and T2",
        "never work around it.",
    ] {
        assert!(out.contains(want), "{want:?} in:\n{out}");
    }
    let listed: serde_json::Value =
        serde_json::from_str(&fx.ok(&fx.work, &["--json", "scope", "list"])).unwrap();
    let s = &listed[0];
    assert_eq!(s["id"], "SC-001");
    assert_eq!(s["issued_by"], "A");
    assert_eq!(s["item"], "FEAT-001");
    assert_eq!(
        s["operations"],
        serde_json::json!(["task.state", "test.state", "commit"])
    );
    assert_eq!(s["branch"], "feat/FEAT-001-cart");
    assert_eq!(s["state"], "issued");
    assert!(s["issued_at"].is_string() && s["expires_at"].is_string());
    let raw = std::fs::read_to_string(fx.board.join("projects/shop/scopes.yaml")).unwrap();
    assert!(
        raw.contains("id: SC-001") && raw.contains("issued_by: A"),
        "{raw}"
    );
    let branches = fx.ok_git(&fx.work, &["branch", "--list", "feat/*"]);
    assert!(
        branches.contains("feat/FEAT-001-cart"),
        "made, never checked out: {branches}"
    );
    assert_eq!(
        fx.ok_git(&fx.work, &["branch", "--show-current"]).trim(),
        "main"
    );
    let log = fx.ok_git(&fx.board, &["log", "-1", "--format=%s"]);
    assert_eq!(log.trim(), "issue agent scope SC-001 (build, FEAT-001)");

    let design = fx.ok(&fx.work, &["scope", "issue", "design", "FEAT-002"]);
    assert!(
        design.contains("| FEAT-002's record | nothing | every write |"),
        "{design}"
    );
    assert!(
        fx.ok(&fx.work, &["scope", "brief", "SC-002"])
            .contains("(design, FEAT-002)")
    );
}

/// FEAT-214 R-2: `scope claim` in a linked worktree binds the scope to it on the board and in the
/// worktree's own git directory, and switches a build agent to its branch; it is refused from the
/// main checkout.
#[test]
fn scope_claim_binds_a_worktree() {
    let fx = ScopeFx::new("claim");
    fx.ok(&fx.work, &["scope", "issue", "build", "FEAT-001"]);
    let err = fx.refused(&fx.work, &["scope", "claim", "SC-001"]);
    assert!(err.contains("never from the main checkout"), "{err}");
    let wt = fx.worktree("agent-t1");
    let out = fx.ok(&wt, &["scope", "claim", "SC-001"]);
    assert!(out.contains("claimed SC-001"), "{out}");
    assert_eq!(
        fx.ok_git(&wt, &["branch", "--show-current"]).trim(),
        "feat/FEAT-001-cart"
    );
    let git_dir = fx.ok_git(&wt, &["rev-parse", "--absolute-git-dir"]);
    let pointer =
        std::fs::read_to_string(Path::new(git_dir.trim()).join("kanbanr-scope.yaml")).unwrap();
    assert!(
        pointer.contains("scope: SC-001") && pointer.contains("project: shop"),
        "{pointer}"
    );
    assert!(
        fx.ok_git(&wt, &["status", "--porcelain"]).trim().is_empty(),
        "the pointer is not in the worktree"
    );
    let s: serde_json::Value =
        serde_json::from_str(&fx.ok(&fx.work, &["--json", "scope", "show", "SC-001"])).unwrap();
    assert_eq!(s["worktree"], ".claude/worktrees/agent-t1");
    assert_eq!(s["state"], "active");
    assert!(s["claimed_at"].is_string());
    let here = fx.ok(&wt, &["scope", "here"]);
    assert!(
        here.contains("agent scope SC-001 (build, FEAT-001) applies here"),
        "{here}"
    );
    assert!(
        fx.ok(&fx.work, &["scope", "here"])
            .contains("no agent scope applies here")
    );
    let again = fx.refused(&fx.worktree("agent-t2"), &["scope", "claim", "SC-001"]);
    assert!(
        again.contains("already bound to .claude/worktrees/agent-t1"),
        "{again}"
    );
}

/// DEF-023 R-1: a scope issued with `--worktree` is bound at once, so its brief has no claim step,
/// `scope brief` says the same, and the agent's own claim is still refused.
#[test]
fn scope_issued_with_a_worktree_prints_no_claim_step() {
    let fx = ScopeFx::new("boundbrief");
    let wt = fx.worktree("agent-t1");
    let wt_arg = wt.to_string_lossy().to_string();
    let out = fx.ok(
        &fx.work,
        &["scope", "issue", "build", "FEAT-001", "--worktree", &wt_arg],
    );
    for text in [out.clone(), fx.ok(&fx.work, &["scope", "brief", "SC-001"])] {
        assert!(
            !text.contains("First, in your worktree: `kanbanr scope claim"),
            "{text}"
        );
        assert!(text.contains("already bound"), "{text}");
        assert!(text.contains("nothing needs claiming"), "{text}");
    }
    let err = fx.refused(&wt, &["scope", "claim", "SC-001"]);
    assert!(err.contains("scope.claim"), "{err}");
}

/// FEAT-214 R-3: an agent under a build scope records its own item's task and test states; a move,
/// an approval, another item's task and a batch carrying a move are refused, naming the scope and
/// the boundary, and the board is left byte for byte as it was.
#[test]
fn scoped_agent_records_task_and_test_but_cannot_move() {
    let fx = ScopeFx::new("record");
    let wt = fx.claimed("agent-t1");
    let out = fx.ok(
        &wt,
        &["task", "state", "FEAT-001", "TL-001", "T1", "InProgress"],
    );
    assert!(out.contains("T1 -> InProgress"), "{out}");
    let out = fx.ok(
        &wt,
        &[
            "test",
            "FEAT-001",
            "R-1",
            "cart::keeps",
            "green",
            "--rev",
            "abc",
        ],
    );
    assert!(out.contains("-> green"), "{out}");

    let before = snapshot(&fx.board);
    let moved = fx.refused(&wt, &["move", "FEAT-001", "Completed"]);
    assert!(
        moved.contains("refused by agent scope SC-001 (build, FEAT-001): `move feature FEAT-001` is not one of its operations"),
        "{moved}"
    );
    assert!(moved.contains("do not work around it"), "{moved}");
    let approved = fx.refused(&wt, &["approve", "FEAT-001"]);
    assert!(
        approved.contains("`approve definition of FEAT-001` is not one of its operations"),
        "{approved}"
    );
    let other = fx.refused(
        &wt,
        &["task", "state", "FEAT-002", "TL-001", "T1", "InProgress"],
    );
    assert!(
        other.contains("is on FEAT-002; this scope covers FEAT-001 only"),
        "{other}"
    );
    let bundle = fx.base.join("bundle.json");
    std::fs::write(
        &bundle,
        r#"{"operations": [
            {"op": "task.state", "feature": "FEAT-001", "todo": "TL-001", "key": "T2", "state": "InProgress"},
            {"op": "feature.move", "code": "FEAT-001", "to": "Completed"}
        ]}"#,
    )
    .unwrap();
    let smuggled = fx.refused(&wt, &["batch", "--file", bundle.to_str().unwrap()]);
    assert!(
        smuggled.contains("`batch op feature.move` is not one of its operations"),
        "{smuggled}"
    );
    assert!(
        snapshot(&fx.board) == before,
        "a refused write leaves the board byte-identical"
    );
    assert_eq!(fx.feature_status("FEAT-001"), "In Progress");
}

/// FEAT-214 R-4: in an agent worktree with no scope bound to it, every board write and commit is
/// refused — an unclaimed worktree, a deleted pointer, a pointer naming another scope, and a pointer
/// naming another project alike.
#[test]
fn agent_worktree_without_scope_is_refused() {
    let fx = ScopeFx::new("unbound");
    let wt = fx.claimed("agent-t1");
    let unbound = fx.worktree("agent-t2");
    let err = fx.refused(
        &unbound,
        &["task", "state", "FEAT-001", "TL-001", "T1", "InProgress"],
    );
    assert!(err.contains("this is an agent worktree"), "{err}");
    assert!(err.contains("kanbanr scope claim SC-"), "{err}");
    std::fs::write(unbound.join("f.txt"), "x").unwrap();
    fx.ok_git(&unbound, &["add", "f.txt"]);
    let commit = fx.git(
        &unbound,
        &["commit", "-q", "-m", "x\n\nRefs: kanbanr:FEAT-001"],
    );
    assert!(!commit.status.success(), "an unbound agent cannot commit");
    assert!(String::from_utf8_lossy(&commit.stderr).contains("no agent scope is bound to it"));

    let git_dir = fx.ok_git(&wt, &["rev-parse", "--absolute-git-dir"]);
    let pointer = Path::new(git_dir.trim()).join("kanbanr-scope.yaml");
    let original = std::fs::read_to_string(&pointer).unwrap();
    std::fs::remove_file(&pointer).unwrap();
    let err = fx.refused(
        &wt,
        &["task", "state", "FEAT-001", "TL-001", "T1", "InProgress"],
    );
    assert!(
        err.contains("no agent scope is bound to it"),
        "deleted: {err}"
    );
    std::fs::write(&pointer, "scope: SC-099\nproject: shop\n").unwrap();
    let err = fx.refused(
        &wt,
        &["task", "state", "FEAT-001", "TL-001", "T1", "InProgress"],
    );
    assert!(
        err.contains("no agent scope is bound to it"),
        "another scope: {err}"
    );
    std::fs::write(&pointer, "scope: SC-001\nproject: other\n").unwrap();
    let err = fx.refused(
        &wt,
        &["task", "state", "FEAT-001", "TL-001", "T1", "InProgress"],
    );
    assert!(
        err.contains("the scope file here names SC-001 of other"),
        "another project: {err}"
    );
    std::fs::write(&pointer, &original).unwrap();
    fx.ok(
        &wt,
        &["task", "state", "FEAT-001", "TL-001", "T1", "InProgress"],
    );
}

/// DEF-017 R-1: a worktree under `.claude/worktrees/` whose name does not start with `agent-`, with
/// no scope bound to it, is a person's or coordinator's own: board writes and commits go through
/// the ordinary hooks, although the board holds scopes.
#[test]
fn a_coordinator_worktree_commits_under_the_ordinary_hooks() {
    let fx = ScopeFx::new("coordinator");
    // The board now holds a scope, so it is governed.
    fx.ok(&fx.work, &["scope", "issue", "build", "FEAT-001"]);
    // On an item's branch, as the ordinary hooks want; FEAT-002 has no scope.
    let rel = ".claude/worktrees/merge-v05";
    fx.ok_git(
        &fx.work,
        &["worktree", "add", "-q", rel, "-b", "feat/FEAT-002-merge"],
    );
    let wt = fx.work.join(rel);
    fx.ok(
        &wt,
        &["task", "state", "FEAT-002", "TL-001", "T1", "InProgress"],
    );
    std::fs::write(wt.join("f.txt"), "x").unwrap();
    fx.ok_git(&wt, &["add", "f.txt"]);
    let commit = fx.git(&wt, &["commit", "-q", "-m", "x\n\nRefs: kanbanr:FEAT-002"]);
    assert!(
        commit.status.success(),
        "{}",
        String::from_utf8_lossy(&commit.stderr)
    );
}

/// DEF-017 R-2: a worktree named `agent-*` with no scope bound is still refused its board writes
/// and commits.
#[test]
fn an_agent_worktree_without_a_scope_is_still_refused() {
    let fx = ScopeFx::new("agentrefused");
    fx.ok(&fx.work, &["scope", "issue", "build", "FEAT-001"]);
    let wt = fx.worktree("agent-unbound");
    let err = fx.refused(
        &wt,
        &["task", "state", "FEAT-001", "TL-001", "T1", "InProgress"],
    );
    assert!(err.contains("this is an agent worktree"), "{err}");
    std::fs::write(wt.join("f.txt"), "x").unwrap();
    fx.ok_git(&wt, &["add", "f.txt"]);
    let commit = fx.git(&wt, &["commit", "-q", "-m", "x\n\nRefs: kanbanr:FEAT-001"]);
    assert!(!commit.status.success());
    assert!(String::from_utf8_lossy(&commit.stderr).contains("no agent scope is bound to it"));
}

/// FEAT-214 R-5: under a build scope, commits land only on its branch and name its item — refused
/// by the git hooks and by the Claude Code guard alike; a design scope commits nothing.
#[test]
fn scoped_commits_only_on_item_branch() {
    let fx = ScopeFx::new("commits");
    let wt = fx.claimed("agent-t1");
    std::fs::write(wt.join("cart.rs"), "fn cart() {}\n").unwrap();
    fx.ok_git(&wt, &["add", "cart.rs"]);
    let unnamed = fx.git(
        &wt,
        &["commit", "-q", "-m", "cart\n\nRefs: kanbanr:FEAT-002"],
    );
    assert!(!unnamed.status.success());
    assert!(
        String::from_utf8_lossy(&unnamed.stderr)
            .contains("a commit under this scope must name FEAT-001"),
        "{}",
        String::from_utf8_lossy(&unnamed.stderr)
    );
    let guard = fx.guard(&wt, "git commit -m \"cart\n\nRefs: kanbanr:FEAT-002\"");
    assert!(
        guard.contains("\"deny\"") && guard.contains("must name FEAT-001"),
        "{guard}"
    );
    fx.ok(&wt, &["commit", "-m", "keep a cart"]);
    let msg = fx.ok_git(&wt, &["log", "-1", "--format=%B"]);
    assert!(msg.contains("Refs: kanbanr:FEAT-001"), "{msg}");
    assert!(
        msg.contains("Agent-Scope: SC-001 (build, by the agent for FEAT-001)"),
        "{msg}"
    );

    fx.ok_git(&wt, &["switch", "-q", "-c", "elsewhere"]);
    std::fs::write(wt.join("more.rs"), "\n").unwrap();
    fx.ok_git(&wt, &["add", "more.rs"]);
    let off = fx.git(
        &wt,
        &["commit", "-q", "-m", "more\n\nRefs: kanbanr:FEAT-001"],
    );
    assert!(!off.status.success());
    assert!(
        String::from_utf8_lossy(&off.stderr)
            .contains("this commit is on elsewhere; this agent commits only on feat/FEAT-001-cart"),
        "{}",
        String::from_utf8_lossy(&off.stderr)
    );
    let guard = fx.guard(&wt, "git commit -m \"more\n\nRefs: kanbanr:FEAT-001\"");
    assert!(
        guard.contains("this agent commits only on feat/FEAT-001-cart"),
        "{guard}"
    );

    fx.ok(&fx.work, &["scope", "issue", "design", "FEAT-002"]);
    let design = fx.worktree("agent-d1");
    fx.ok(&design, &["scope", "claim", "SC-002"]);
    std::fs::write(design.join("x.md"), "x\n").unwrap();
    fx.ok_git(&design, &["add", "x.md"]);
    let refused = fx.git(
        &design,
        &["commit", "-q", "-m", "x\n\nRefs: kanbanr:FEAT-002"],
    );
    assert!(!refused.status.success());
    assert!(
        String::from_utf8_lossy(&refused.stderr)
            .contains("a design agent does not commit or edit code"),
        "{}",
        String::from_utf8_lossy(&refused.stderr)
    );
}

/// FEAT-214 R-6: nothing is pushed from an agent worktree: `kanbanr sync` is refused, a board
/// whose policy is `auto` is not pushed after a scoped write, `git push` is refused by the pre-push
/// hook, and the guard denies it before it runs.
#[test]
fn scoped_agent_cannot_push_or_sync() {
    let fx = ScopeFx::new("push");
    let remote = fx.base.join("board-remote.git");
    fx.ok_git(
        &fx.base,
        &["init", "-q", "--bare", remote.to_str().unwrap()],
    );
    fx.ok(
        &fx.work,
        &["remote", "add", "origin", remote.to_str().unwrap()],
    );
    fx.ok(&fx.work, &["remote", "push-policy", "auto"]);
    let wt = fx.claimed("agent-t1");
    let pushed_before = fx.ok_git(&remote, &["rev-list", "--all", "--count"]);

    let err = fx.refused(&wt, &["sync"]);
    assert!(
        err.contains("refused by agent scope SC-001: `kanbanr sync` pushes the board"),
        "{err}"
    );
    fx.ok(
        &wt,
        &["task", "state", "FEAT-001", "TL-001", "T1", "InProgress"],
    );
    let pushed_after = fx.ok_git(&remote, &["rev-list", "--all", "--count"]);
    assert_ne!(
        pushed_before.trim(),
        "0",
        "the coordinator's writes were pushed"
    );
    assert_eq!(
        pushed_before, pushed_after,
        "the scoped write was not pushed"
    );
    assert!(
        fx.board.join(".kanbanr.unpushed").exists(),
        "left for the coordinator to push"
    );

    let code_remote = fx.base.join("code-remote.git");
    fx.ok_git(
        &fx.base,
        &["init", "-q", "--bare", code_remote.to_str().unwrap()],
    );
    let push = fx.git(&wt, &["push", "-q", code_remote.to_str().unwrap(), "HEAD"]);
    assert!(!push.status.success(), "the pre-push hook refuses");
    assert!(
        String::from_utf8_lossy(&push.stderr).contains("agents never push"),
        "{}",
        String::from_utf8_lossy(&push.stderr)
    );
    let guard = fx.guard(&wt, "git push origin HEAD");
    assert!(
        guard.contains("\"deny\"") && guard.contains("agents never push"),
        "{guard}"
    );
    let guard = fx.guard(&wt, "cd ../../.. && kanbanr sync");
    assert!(guard.contains("\"deny\""), "{guard}");
    // From the main checkout the coordinator pushes as before.
    fx.ok(&fx.work, &["sync"]);
}

/// FEAT-214 R-7: a write and a commit made under a scope are recorded as the person, by the agent
/// for its item: on the activity entry, the event, the board commit and the code commit.
#[test]
fn scoped_writes_are_attributed() {
    let fx = ScopeFx::new("attributed");
    let wt = fx.claimed("agent-t1");
    fx.ok(
        &wt,
        &["task", "state", "FEAT-001", "TL-001", "T1", "InProgress"],
    );
    let board_commit = fx.ok_git(&fx.board, &["log", "-1", "--format=%an%n%B"]);
    assert!(
        board_commit.starts_with("A\n"),
        "as the person: {board_commit}"
    );
    assert!(
        board_commit.contains("Agent-Scope: SC-001 (build, by the agent for FEAT-001)"),
        "{board_commit}"
    );
    let read_all = |dir: &str| -> String {
        let mut out = String::new();
        for e in std::fs::read_dir(fx.board.join("projects/shop").join(dir))
            .unwrap()
            .flatten()
        {
            out.push_str(&std::fs::read_to_string(e.path()).unwrap());
        }
        out
    };
    let activity = read_all("activity");
    assert!(activity.contains("scope: SC-001"), "{activity}");
    assert!(activity.contains("actor: A"), "{activity}");
    // A task or test change emits no event; one that did would carry the agent too
    // (write::tests::scoped_write_is_refused_before_dispatch records one through record_by).
    let events = read_all("events");
    assert!(!events.contains("task"), "{events}");
    std::fs::write(wt.join("cart.rs"), "fn cart() {}\n").unwrap();
    fx.ok_git(&wt, &["add", "cart.rs"]);
    fx.ok_git(
        &wt,
        &["commit", "-q", "-m", "cart\n\nRefs: kanbanr:FEAT-001/R-1"],
    );
    let code = fx.ok_git(&wt, &["log", "-1", "--format=%B"]);
    assert!(
        code.contains("Refs: kanbanr:FEAT-001/R-1\nAgent-Scope: SC-001"),
        "the hook adds it: {code}"
    );
}

/// FEAT-214 R-8, reshaped by DEF-027 R-3: once a scope is revoked, or its expiry passes, every
/// further call of its agent is refused through the hooks (the agent's payload carries an
/// `agent_id`).
#[test]
fn revoked_and_expired_scopes_refuse() {
    let fx = ScopeFx::new("ended");
    let wt = fx.claimed("agent-t1");
    std::fs::write(wt.join("cart.rs"), "\n").unwrap();
    fx.ok_git(&wt, &["add", "cart.rs"]);
    fx.ok(&fx.work, &["scope", "revoke", "SC-001", "--reason", "done"]);
    for command in ["ls", "kanbanr task state FEAT-001 TL-001 T1 InProgress"] {
        let err = fx.guard(&wt, command);
        assert!(err.contains("agent scope SC-001 was revoked by A"), "{err}");
        assert!(err.contains("(done)"), "{err}");
    }

    // The coordinator takes the first agent's worktree away, and issues a second scope.
    fx.ok_git(
        &fx.work,
        &["worktree", "remove", "--force", wt.to_str().unwrap()],
    );
    let wt2 = fx.claimed("agent-t2");
    // Its expiry passes: written into the record by hand and committed, as time would.
    let file = fx.board.join("projects/shop/scopes.yaml");
    let raw = std::fs::read_to_string(&file).unwrap();
    let ended = raw.replacen(
        "expires_at:",
        "expires_at: 2020-01-01T00:00:00Z\n  old_expiry:",
        2,
    );
    std::fs::write(&file, ended).unwrap();
    fx.ok_git(&fx.board, &["commit", "-q", "-am", "the clock passes"]);
    let err = fx.guard(&wt2, "ls");
    assert!(
        err.contains("agent scope SC-002 expired at 2020-01-01 00:00 UTC"),
        "{err}"
    );
    assert!(err.contains("kanbanr scope renew SC-002 --for 4h"), "{err}");
}

/// MNT-006 R-2: the capture hook runs in the session that owns it (the main checkout), while the
/// test run was made in an agent's worktree, which the payload's `cwd` names. The board commit is
/// made under that worktree's scope, with its trailer, and keeps only that scope's item's results.
#[test]
fn capture_run_from_another_directory_commits_under_the_scope_of_the_payload_directory() {
    let fx = ScopeFx::new("capture-cwd");
    let wt = fx.claimed("agent-cap");
    let payload = serde_json::json!({
        "agent_id": "a1b2c3",
        "cwd": wt,
        "tool_name": "Bash",
        "tool_input": {"command": "cargo test"},
        "tool_response": {"stdout": "test cart::keeps ... ok\n"},
    })
    .to_string();
    // The hook's own process stands in the main checkout, which no scope governs.
    let mut c = Command::new(cli());
    c.args(["capture"]).current_dir(&fx.work);
    fx.env(&mut c);
    c.stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    let mut child = c.spawn().unwrap();
    use std::io::Write as _;
    child
        .stdin
        .take()
        .unwrap()
        .write_all(payload.as_bytes())
        .unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(
        out.status.success(),
        "capture failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let log = fx.ok_git(&fx.board, &["log", "-1", "--format=%B"]);
    assert!(log.contains("record 1 test result(s) from a run"), "{log}");
    assert!(
        log.contains("Agent-Scope: SC-001 (build, by the agent for FEAT-001)"),
        "{log}"
    );
    let proven = |code: &str| {
        fx.ok(&fx.work, &["export", code, "--format", "json"])
            .contains("\"green\"")
    };
    assert!(proven("FEAT-001"), "the scope's own item is recorded");
    assert!(
        !proven("FEAT-002"),
        "another item sharing the test name is not"
    );
}

/// DEF-027 R-3: revoking frees a shell standing in the worktree at once. A session there is
/// governed while the scope lives; after the revoke the coordinator's hook call is let through, and
/// so is the same command run from that folder.
#[test]
fn revoking_a_scope_frees_a_shell_standing_in_its_worktree() {
    let fx = ScopeFx::new("freed");
    let wt = fx.claimed("agent-t1");
    let state = ["task", "state", "FEAT-001", "TL-001", "T1", "InProgress"];
    // Alive: the session in the worktree is held to the scope (FEAT-002 is not its item).
    let err = fx.refused(
        &wt,
        &["task", "state", "FEAT-002", "TL-001", "T1", "InProgress"],
    );
    assert!(err.contains("SC-001"), "{err}");
    let out = fx.ok(&fx.work, &["scope", "revoke", "SC-001", "--reason", "done"]);
    assert!(
        out.contains("the agent's next tool call is refused"),
        "{out}"
    );
    // Revoked: the agent is stopped, the coordinator is not, wherever its shell stands.
    assert!(fx.guard(&wt, "ls").contains("was revoked by A"));
    assert_eq!(fx.guard_as(&wt, "ls", false), "");
    fx.ok(&wt, &state);
    fx.ok(
        &wt,
        &["task", "state", "FEAT-002", "TL-001", "T1", "InProgress"],
    );
}

/// DEF-027 R-1: a person at their own terminal (no CLAUDECODE) is never scoped, even standing in an
/// agent's worktree, so they can install the hooks from there.
#[test]
fn a_person_in_an_agent_worktree_can_install_hooks() {
    let fx = ScopeFx::new("person");
    let wt = fx.claimed("agent-t1");
    let run = |session: bool| {
        let mut c = Command::new(cli());
        c.args(["identity", "--name", "P", "--email", "p@x"])
            .current_dir(&wt);
        fx.env(&mut c);
        if !session {
            c.env_remove("CLAUDECODE");
        }
        c.output().unwrap()
    };
    let session = run(true);
    assert!(!session.status.success(), "a session there stays governed");
    let person = run(false);
    assert!(
        person.status.success(),
        "{}",
        String::from_utf8_lossy(&person.stderr)
    );
    let mut c = Command::new(cli());
    c.args(["hooks", "install"]).current_dir(&wt);
    fx.env(&mut c);
    c.env_remove("CLAUDECODE");
    let o = c.output().unwrap();
    assert!(
        !String::from_utf8_lossy(&o.stderr).contains("refused by agent scope"),
        "{}",
        String::from_utf8_lossy(&o.stderr)
    );
}

/// DEF-027 R-8: a scope is issued only where the Claude Code hooks that identify the caller are
/// registered, and the refusal names `kanbanr hooks install`.
#[test]
fn scope_issue_needs_the_claude_code_hooks() {
    let fx = ScopeFx::new("needhooks");
    fx.unregister_claude_hooks();
    let err = fx.refused(&fx.work, &["scope", "issue", "build", "FEAT-001"]);
    assert!(err.contains("kanbanr hooks install"), "{err}");
    assert!(err.contains("Claude Code's hooks"), "{err}");
    fx.register_claude_hooks();
    fx.ok(&fx.work, &["scope", "issue", "build", "FEAT-001"]);
}

/// FEAT-214 R-9: a build scope's commits made after its item's tasks last changed are named by
/// `scope drift --brief` (the Stop hook and session start read it) and by `git doctor`; recording
/// the task clears it.
#[test]
fn scope_drift_is_reported() {
    let fx = ScopeFx::new("drift");
    let wt = fx.claimed("agent-t1");
    assert!(
        fx.ok(&fx.work, &["scope", "drift", "--brief"])
            .trim()
            .is_empty()
    );
    fx.ok(
        &wt,
        &["task", "state", "FEAT-001", "TL-001", "T1", "InProgress"],
    );
    std::thread::sleep(std::time::Duration::from_millis(1100));
    std::fs::write(wt.join("cart.rs"), "\n").unwrap();
    fx.ok_git(&wt, &["add", "cart.rs"]);
    fx.ok(&wt, &["commit", "-m", "keep a cart"]);
    let drift = fx.ok(&fx.work, &["scope", "drift", "--brief"]);
    assert!(
        drift.contains(
            "FEAT-001: 1 commit(s) on feat/FEAT-001-cart since its tasks last changed at"
        ),
        "{drift}"
    );
    assert!(
        drift.contains("(agent scope SC-001)") && drift.contains("keep a cart"),
        "{drift}"
    );
    let doctor = fx.run(&fx.work, &["git", "doctor"]);
    let doctor = String::from_utf8_lossy(&doctor.stdout);
    assert!(
        doctor.contains("1 commit(s) on feat/FEAT-001-cart"),
        "{doctor}"
    );
    std::thread::sleep(std::time::Duration::from_millis(1100));
    fx.ok(
        &wt,
        &["task", "state", "FEAT-001", "TL-001", "T1", "Completed"],
    );
    assert!(
        fx.ok(&fx.work, &["scope", "drift", "--brief"])
            .trim()
            .is_empty()
    );
}

/// The DEF-063 fixture: FEAT-001 has a build scope on `feat/FEAT-001-cart`, the sprint branch has
/// work the item branch lacks, and a catch-up merge brings it in after the item's last task change.
fn catch_up_fixture(tag: &str) -> ScopeFx {
    let fx = ScopeFx::new(tag);
    let out = fx.ok(&fx.work, &["scope", "issue", "build", "FEAT-001"]);
    assert!(out.contains("SC-001"), "{out}");
    fx.ok_git(&fx.work, &["branch", "sprint/SP-001", "main"]);
    // The sprint's own commit by plumbing, as the product makes sprint-line commits (merges by
    // `merge_no_ff`): the commit-msg hook only traces item and spike branches, which a sprint
    // branch is not.
    let tree = fx.ok_git(&fx.work, &["rev-parse", "main^{tree}"]);
    let sprint_commit = fx.ok_git(
        &fx.work,
        &[
            "commit-tree",
            tree.trim(),
            "-p",
            "main",
            "-m",
            "[no-ref] sprint work",
        ],
    );
    fx.ok_git(
        &fx.work,
        &[
            "update-ref",
            "refs/heads/sprint/SP-001",
            sprint_commit.trim(),
        ],
    );
    fx.ok_git(&fx.work, &["switch", "-q", "feat/FEAT-001-cart"]);
    fx.ok(
        &fx.work,
        &["task", "state", "FEAT-001", "TL-001", "T1", "InProgress"],
    );
    std::thread::sleep(std::time::Duration::from_millis(1100));
    fx.ok_git(
        &fx.work,
        &[
            "merge",
            "-q",
            "--no-ff",
            "-m",
            "Merge sprint/SP-001 into feat/FEAT-001-cart\n\nRefs: kanbanr:FEAT-001",
            "sprint/SP-001",
        ],
    );
    fx
}

/// DEF-063 R-3: a sprint catch-up merge, and the sprint's commits it brings in, are not agent work
/// ahead of the board; the agent's own commit after it is, alone.
#[test]
fn scope_drift_ignores_a_sprint_catch_up_merge() {
    let fx = catch_up_fixture("catchup");
    assert!(
        fx.ok(&fx.work, &["scope", "drift", "--brief"])
            .trim()
            .is_empty()
    );
    let doctor = fx.run(&fx.work, &["git", "doctor"]);
    let doctor = String::from_utf8_lossy(&doctor.stdout);
    assert!(
        !doctor.contains("commit(s) on feat/FEAT-001-cart"),
        "{doctor}"
    );
    std::thread::sleep(std::time::Duration::from_millis(1100));
    std::fs::write(fx.work.join("cart.rs"), "\n").unwrap();
    fx.ok_git(&fx.work, &["add", "cart.rs"]);
    fx.ok(&fx.work, &["commit", "-m", "keep a cart"]);
    let drift = fx.ok(&fx.work, &["scope", "drift", "--brief"]);
    assert!(
        drift.contains("FEAT-001: 1 commit(s) on feat/FEAT-001-cart")
            && drift.contains("keep a cart")
            && !drift.contains("sprint work"),
        "{drift}"
    );
    let doctor = fx.run(&fx.work, &["git", "doctor"]);
    let doctor = String::from_utf8_lossy(&doctor.stdout);
    assert!(
        doctor.contains("1 commit(s) on feat/FEAT-001-cart"),
        "{doctor}"
    );
    fx.ok_git(&fx.work, &["switch", "-q", "main"]);
}

/// DEF-063 R-3, the reported symptom: the Stop hook does not block a session over a catch-up
/// merge, and does block over the agent's own commit.
#[cfg(unix)]
#[test]
fn the_stop_hook_does_not_block_a_session_over_a_catch_up_merge() {
    let fx = catch_up_fixture("catchup-stop");
    let script =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../skill/kanbanr/hooks/stop-check.sh");
    let tmp = fx.base.join("tmp");
    std::fs::create_dir_all(&tmp).unwrap();
    let stop = |session: &str| -> String {
        use std::io::Write as _;
        let mut c = Command::new("bash");
        c.arg(&script).current_dir(&fx.work);
        fx.env(&mut c);
        c.env("TMPDIR", &tmp)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped());
        let mut child = c.spawn().unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(
                format!("{{\"session_id\":\"{session}\",\"stop_hook_active\":false}}").as_bytes(),
            )
            .unwrap();
        let o = child.wait_with_output().unwrap();
        String::from_utf8_lossy(&o.stdout).to_string()
    };
    let first = stop("catchup-a");
    assert!(!first.contains("\"decision\":\"block\""), "{first}");
    std::thread::sleep(std::time::Duration::from_millis(1100));
    std::fs::write(fx.work.join("cart.rs"), "\n").unwrap();
    fx.ok_git(&fx.work, &["add", "cart.rs"]);
    fx.ok(&fx.work, &["commit", "-m", "keep a cart"]);
    let second = stop("catchup-b");
    assert!(
        second.contains("\"decision\":\"block\"")
            && second.contains("1 commit(s) on feat/FEAT-001-cart"),
        "{second}"
    );
    fx.ok_git(&fx.work, &["switch", "-q", "main"]);
}

/// FEAT-214 R-11: with scopes on the board, the main checkout works as it always has: its writes
/// carry no agent, it moves items, commits on an item branch, sets the identity and syncs.
#[test]
fn main_session_unchanged_with_scopes_on_board() {
    let fx = ScopeFx::new("main");
    let _wt = fx.claimed("agent-t1");
    fx.ok(
        &fx.work,
        &["task", "state", "FEAT-002", "TL-001", "T1", "InProgress"],
    );
    let msg = fx.ok_git(&fx.board, &["log", "-1", "--format=%B"]);
    assert!(!msg.contains("Agent-Scope"), "{msg}");
    fx.ok(&fx.work, &["move", "FEAT-002", "Planned"]);
    fx.ok(&fx.work, &["identity", "--name", "A", "--email", "a@x"]);
    fx.ok(&fx.work, &["sync"]);
    fx.ok_git(&fx.work, &["switch", "-q", "-c", "feat/FEAT-002-other"]);
    std::fs::write(fx.work.join("o.rs"), "\n").unwrap();
    fx.ok_git(&fx.work, &["add", "o.rs"]);
    fx.ok(&fx.work, &["commit", "-m", "other"]);
    let code = fx.ok_git(&fx.work, &["log", "-1", "--format=%B"]);
    assert!(
        code.contains("Refs: kanbanr:FEAT-002") && !code.contains("Agent-Scope"),
        "{code}"
    );
    assert!(
        fx.guard(&fx.work, "git push origin HEAD").trim().is_empty(),
        "the guard says nothing"
    );
    assert!(
        fx.ok(&fx.work, &["scope", "here"])
            .contains("no agent scope applies here")
    );
}

/// DEF-015 R-1: an agent under a scope walks a process through on a temporary board: the guard
/// lets the commands that name it through, they run in the claimed worktree, and the real board is
/// left byte for byte as it was.
#[test]
fn an_agent_walks_a_process_through_on_a_temporary_board() {
    let fx = ScopeFx::new("tempboard");
    let wt = fx.claimed("agent-walk");
    let before = snapshot(&fx.board);
    let walk = std::env::temp_dir().join(format!("kanbanr-walk-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&walk);
    let at = walk.to_string_lossy().into_owned();
    for command in [
        format!("kanbanr --data-dir {at} init walk --no-hooks"),
        format!("kanbanr --data-dir {at} milestone add --name First"),
        format!("kanbanr --data-dir {at} feature add --title Walked --milestone MS-001"),
        format!("KANBANR_DATA_DIR={at} KANBANR_PROJECT=walk kanbanr board"),
    ] {
        let out = fx.guard(&wt, &command);
        assert!(out.trim().is_empty(), "{command} was refused: {out}");
    }
    // A real board stays refused beside it.
    let out = fx.guard(
        &wt,
        &format!("kanbanr --data-dir {} board", fx.board.display()),
    );
    assert!(out.contains("never another"), "{out}");
    fx.ok(
        &wt,
        &[
            "--data-dir",
            &at,
            "init",
            "walk",
            "--no-hooks",
            "--author",
            "T",
            "--email",
            "t@x",
        ],
    );
    fx.ok(
        &wt,
        &[
            "--data-dir",
            &at,
            "--project",
            "walk",
            "milestone",
            "add",
            "--name",
            "First",
        ],
    );
    fx.ok(
        &wt,
        &[
            "--data-dir",
            &at,
            "--project",
            "walk",
            "feature",
            "add",
            "--title",
            "Walked",
            "--milestone",
            "MS-001",
        ],
    );
    let board = fx.ok(&wt, &["--data-dir", &at, "--project", "walk", "board"]);
    assert!(board.contains("Walked"), "{board}");
    assert!(snapshot(&fx.board) == before, "the real board is untouched");
    let _ = std::fs::remove_dir_all(&walk);
}

/// FTR-062 R-8 (T7's Q1, decided 17 Nov): `kanbanr build queue run` moves a line or main, so a
/// build-scoped agent's run is refused before it starts; adding to, listing and taking from the
/// queue stay open to it, and the board is untouched.
#[test]
fn a_build_scoped_agent_may_not_run_the_merge_queue() {
    let fx = ScopeFx::new("queue-run");
    let wt = fx.claimed("agent-mq");
    let before = snapshot(&fx.board);
    for args in [
        vec!["build", "queue", "run"],
        vec!["build", "queue", "run", "--once"],
    ] {
        let err = fx.refused(&wt, &args);
        assert!(
            err.contains("refused by agent scope SC-001"),
            "{args:?}: {err}"
        );
        assert!(err.contains("build queue run"), "{args:?}: {err}");
        assert!(
            err.contains("which no agent scope allows"),
            "{args:?}: {err}"
        );
    }
    let listed = fx.ok(&wt, &["build", "queue", "list"]);
    assert!(listed.contains("the merge queue is empty"), "{listed}");
    assert!(snapshot(&fx.board) == before, "the board is untouched");
    let _ = std::fs::remove_dir_all(&fx.base);
}

/// FEAT-214 R-13: in an agent worktree, the commands that change kanbanr itself or write outside the
/// board's write path are refused before they run, and the board is untouched.
#[test]
fn outside_core_commands_refused_in_agent_worktree() {
    let fx = ScopeFx::new("outside");
    let wt = fx.claimed("agent-t1");
    let before = snapshot(&fx.board);
    for args in [
        vec!["identity", "--name", "B", "--email", "b@x"],
        vec!["sync"],
        vec!["migrate"],
        vec!["index"],
        vec!["git", "install-hooks"],
        vec!["git", "uninstall-hooks"],
        vec!["hooks", "install"],
        vec!["serve", "--allow-writes"],
        vec!["project", "use", "other"],
        vec!["claude", "sync"],
        vec!["start", "FEAT-001"],
        vec!["finish", "FEAT-001"],
        vec!["events", "test"],
        vec!["remote", "add", "x", "/nowhere"],
        vec!["remote", "push-policy", "auto"],
        vec!["init", "shop", "--no-hooks"],
        vec!["skill", "install"],
    ] {
        let err = fx.refused(&wt, &args);
        assert!(
            err.contains("refused by agent scope SC-001"),
            "{args:?}: {err}"
        );
        assert!(
            err.contains("which no agent scope allows"),
            "{args:?}: {err}"
        );
    }
    assert!(snapshot(&fx.board) == before, "the board is untouched");
    for (command, why) in [
        (
            "kanbanr --data-dir /elsewhere task state FEAT-001 TL-001 T1 Completed",
            "never another",
        ),
        ("KANBANR_PROJECT=other kanbanr board", "never another"),
        ("cat .git/kanbanr-scope.yaml", "the scope file"),
        ("git worktree remove .", "the coordinator's to remove"),
        ("git config core.hooksPath /dev/null", "stay where they are"),
        ("cd /usr && git status", "never from another folder"),
    ] {
        let out = fx.guard(&wt, command);
        assert!(
            out.contains("\"deny\"") && out.contains(why),
            "{command}: {out}"
        );
    }
    let board_file = fx.board.join("projects/shop/config.yaml");
    let out = fx.guard(&wt, &format!("echo x > {}", board_file.display()));
    assert!(out.contains("written only through kanbanr"), "{out}");
    assert!(
        fx.guard(&wt, "cargo test 2>&1 | tail -5").trim().is_empty(),
        "work goes on"
    );
}

/// FEAT-214 R-14: a task change under a scope that completes its item leaves the item where it is,
/// and says the coordinator moves it.
#[test]
fn scoped_task_completion_holds_auto_advance() {
    let fx = ScopeFx::new("hold");
    let wt = fx.claimed("agent-t1");
    fx.ok(
        &wt,
        &[
            "test",
            "FEAT-001",
            "R-1",
            "cart::keeps",
            "green",
            "--rev",
            "abc",
        ],
    );
    fx.ok(
        &wt,
        &["task", "state", "FEAT-001", "TL-001", "T1", "Completed"],
    );
    let out = fx.run(
        &wt,
        &["task", "state", "FEAT-001", "TL-001", "T2", "Completed"],
    );
    assert!(out.status.success());
    let said = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        said.contains("all of FEAT-001's tasks are done, but it stays in In Progress: under agent scope SC-001 the coordinator moves it"),
        "{said}"
    );
    assert_eq!(fx.feature_status("FEAT-001"), "In Progress");
    fx.ok(&fx.work, &["move", "FEAT-001", "Completed"]);
}

/// FEAT-212 R-17: a release with nothing planned into it is never promoted, to any stage — the
/// first included, so no branch is made — and nothing changes. A patch carries its parent's fixes,
/// so it is promoted with nothing of its own planned.
#[test]
fn an_empty_release_cannot_be_promoted() {
    let (base, work) = release_scratch("empty-release");
    let ok = |o: Output| {
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        String::from_utf8(o.stdout).unwrap()
    };
    ok(run_in(&base, &work, &["release", "add", "v2.0.0"]));
    let board = std::path::PathBuf::from(ok(run_in(&base, &work, &["where"])).trim());
    let releases = || {
        std::fs::read_to_string(board.join("projects").join("shop").join("releases.yaml")).unwrap()
    };
    let before = releases();
    let said = "v2.0.0 has no items: plan some in with `kanbanr release plan v2.0.0 <CODE>…`";
    for stage in ["candidate", "staging", "production"] {
        let o = run_in(&base, &work, &["release", "promote", "v2.0.0", stage]);
        assert!(!o.status.success(), "{stage} was not refused");
        let why = String::from_utf8_lossy(&o.stderr);
        assert!(why.contains(said), "{why}");
    }
    let plan = ok(run_in(
        &base,
        &work,
        &["--json", "release", "promote", "v2.0.0", "--plan"],
    ));
    let plan: serde_json::Value = serde_json::from_str(&plan).unwrap();
    assert_eq!(plan["ready"], false);
    assert_eq!(plan["missing"], serde_json::json!([said]));
    assert_eq!(plan["steps"], serde_json::json!([]));
    assert_eq!(
        rev(&base, &work, "release/v2.0.0"),
        "",
        "no branch was made"
    );
    assert_eq!(rev(&base, &work, "v2.0.0"), "", "no tag");
    assert_eq!(releases(), before, "the board's releases are untouched");

    // A patch goes with nothing planned of its own.
    cut_first_release(&base, &work);
    ok(run_in(
        &base,
        &work,
        &["release", "add", "v1.0.1", "--patch-of", "v1.0.0"],
    ));
    ok(run_in(
        &base,
        &work,
        &["release", "promote", "v1.0.1", "production"],
    ));
    assert_eq!(release_json(&base, &work, "v1.0.1")["state"], "shipped");
    let _ = std::fs::remove_dir_all(&base);
}

/// FEAT-212 R-13: `release promote --plan` prints the button, the steps and what is missing, and
/// changes nothing — not the board, not a ref; after a promotion, the CLI says what is next.
#[test]
fn promote_plan_changes_nothing() {
    let (base, work) = release_scratch("promote-plan");
    let ok = |o: Output| {
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        String::from_utf8(o.stdout).unwrap()
    };
    let board = std::path::PathBuf::from(ok(run_in(&base, &work, &["where"])).trim());
    let refs = || ok(git_in(&base, &work, &["for-each-ref"]));
    let (board_before, refs_before) = (snapshot(&board), refs());
    let said = ok(run_in(
        &base,
        &work,
        &["release", "promote", "v1.0.0", "--plan"],
    ));
    assert!(
        said.contains("v1.0.0: Promote v1.0.0 to candidate"),
        "{said}"
    );
    assert!(said.contains("makes release/v1.0.0 from main"), "{said}");
    assert!(
        said.contains("ready: `kanbanr release promote v1.0.0 candidate`"),
        "{said}"
    );
    assert!(said.contains("nothing was changed"), "{said}");
    let cut = ok(run_in(
        &base,
        &work,
        &[
            "release",
            "promote",
            "v1.0.0",
            "production",
            "--plan",
            "--fetch",
        ],
    ));
    assert!(cut.contains("v1.0.0: Cut v1.0.0"), "{cut}");
    assert!(cut.contains("ships: FEAT-001"), "{cut}");
    assert!(cut.contains("main is already at release/v1.0.0"), "{cut}");
    assert!(snapshot(&board) == board_before, "the board is untouched");
    assert_eq!(refs(), refs_before, "no ref moved");

    let done = ok(run_in(&base, &work, &["release", "promote", "v1.0.0"]));
    assert!(done.contains("makes release/v1.0.0 from main"), "{done}");
    assert!(
        done.contains("next: `kanbanr release promote v1.0.0` (Promote v1.0.0 to test)"),
        "{done}"
    );
    let _ = std::fs::remove_dir_all(&base);
}

/// FEAT-212 R-16: the flow 0.2.1 went through, by the stages themselves — candidate makes the
/// branch and prepares it in one commit, main is fast-forwarded at its own stage, the cut is
/// refused until main is pushed, then tags main's tip; kanbanr pushes nothing.
#[test]
fn release_flow_as_lived_with_0_2_1() {
    let (base, work) = release_scratch("as-lived");
    let ok = |o: Output| {
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        String::from_utf8(o.stdout).unwrap()
    };
    // The code: a version, a changelog, a book summary; and a remote that has main.
    std::fs::write(
        work.join("Cargo.toml"),
        "[package]\nname = \"shop\"\nversion = \"0.9.0\"\n",
    )
    .unwrap();
    std::fs::write(
        work.join("CHANGELOG.md"),
        "# Changelog\n\n## [Unreleased]\n\n### Added\n\n- Things.\n",
    )
    .unwrap();
    std::fs::create_dir_all(work.join("docs")).unwrap();
    std::fs::write(
        work.join("docs/SUMMARY.md"),
        "- [Release notes](releases/index.md)\n",
    )
    .unwrap();
    ok(git_in(&base, &work, &["add", "-A"]));
    ok(git_in(
        &base,
        &work,
        &["commit", "-q", "-m", "[no-ref] the code"],
    ));
    let bare = base.join("remote.git");
    std::fs::create_dir_all(&bare).unwrap();
    ok(git_in(&base, &bare, &["init", "-q", "--bare"]));
    ok(git_in(
        &base,
        &work,
        &["remote", "add", "origin", bare.to_str().unwrap()],
    ));
    ok(git_in(&base, &work, &["push", "-q", "origin", "main"]));

    for args in [
        &[
            "config",
            "cadence",
            "--release-stages",
            "candidate,main,production",
        ][..],
        &[
            "config",
            "release-stage",
            "candidate",
            "--on-enter",
            "branch,prepare",
        ],
        &[
            "config",
            "release-stage",
            "main",
            "--requires",
            "items_finished",
            "--on-enter",
            "move_main",
        ],
        &[
            "config",
            "release-stage",
            "production",
            "--requires",
            "main_at_release,pushed",
            "--on-enter",
            "tag",
        ],
        &[
            "config",
            "release-prepare",
            "--version-file",
            "Cargo.toml",
            "--changelog",
            "CHANGELOG.md",
            "--notes",
            "docs/releases/{version}.md",
            "--notes-listing",
            "docs/SUMMARY.md::- [Release notes](releases/index.md)::  - [{number}](releases/{version}.md)",
        ],
    ] {
        ok(run_in(&base, &work, args));
    }
    let stages = ok(run_in(&base, &work, &["release", "stages"]));
    assert!(stages.contains("main_at_release, pushed"), "{stages}");

    // Candidate: the branch, and the preparation on it in one commit.
    let said = ok(run_in(&base, &work, &["release", "promote", "v1.0.0"]));
    assert!(said.contains("created release/v1.0.0"), "{said}");
    assert!(
        said.contains(
            "commits the version 1.0.0, the changelog heading and draft notes to release/v1.0.0"
        ),
        "{said}"
    );
    let tip = rev(&base, &work, "release/v1.0.0");
    let show = |path: &str| ok(git_in(&base, &work, &["show", &format!("{tip}:{path}")]));
    assert!(show("Cargo.toml").contains("version = \"1.0.0\""));
    assert!(show("CHANGELOG.md").contains("## [1.0.0] - "));
    assert!(show("docs/releases/v1.0.0.md").contains("FEAT-001"));
    assert!(show("docs/SUMMARY.md").contains("  - [1.0.0](releases/v1.0.0.md)"));
    assert_eq!(
        ok(git_in(&base, &work, &["rev-parse", &format!("{tip}~1")])).trim(),
        rev(&base, &work, "main"),
        "one commit on top of main"
    );

    // Main: fast-forwarded, not tagged; next is the push.
    let said = ok(run_in(&base, &work, &["release", "promote", "v1.0.0"]));
    assert!(
        said.contains("main fast-forwarded to it, not tagged"),
        "{said}"
    );
    assert!(
        said.contains(
            "next: push main (`git push origin main`), then wait for CI, then Cut v1.0.0"
        ),
        "{said}"
    );
    assert_eq!(rev(&base, &work, "main"), tip);
    assert_eq!(rev(&base, &work, "v1.0.0"), "");

    // The cut waits for the push.
    let o = run_in(&base, &work, &["release", "promote", "v1.0.0"]);
    assert!(!o.status.success());
    let why = String::from_utf8_lossy(&o.stderr);
    assert!(
        why.contains("push main (`git push origin main`), then wait for CI"),
        "{why}"
    );
    assert_eq!(rev(&base, &work, "v1.0.0"), "");

    // The person pushes; the cut tags main's tip, and pushes nothing.
    ok(git_in(&base, &work, &["push", "-q", "origin", "main"]));
    let said = ok(run_in(&base, &work, &["release", "promote", "v1.0.0"]));
    assert!(
        said.contains("tagged v1.0.0, where main already is"),
        "{said}"
    );
    assert!(
        said.contains("push the tag: `git push origin v1.0.0`"),
        "{said}"
    );
    assert_eq!(
        rev(&base, &work, "v1.0.0^{commit}"),
        rev(&base, &work, "main")
    );
    assert_eq!(release_json(&base, &work, "v1.0.0")["state"], "shipped");
    let remote_tags = ok(git_in(&base, &work, &["ls-remote", "--tags", "origin"]));
    assert_eq!(remote_tags.trim(), "", "nothing was pushed");
    let _ = std::fs::remove_dir_all(&base);
}

/// DEF-001 R-3: `release redate <V>` commits today's date onto release/<V>, nothing checked out;
/// with nothing stale it commits nothing; the cut's plan warns while the date is stale.
#[test]
fn cli_release_redate() {
    let (base, work) = release_scratch("release-redate");
    let ok = |o: Output| {
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        String::from_utf8(o.stdout).unwrap()
    };
    let board = std::fs::canonicalize(ok(run_in(&base, &work, &["where"])).trim()).unwrap();
    assert!(board.starts_with(std::fs::canonicalize(&base).unwrap()));
    for args in [
        &[
            "config",
            "release-stage",
            "candidate",
            "--on-enter",
            "branch,prepare",
        ][..],
        &[
            "config",
            "release-prepare",
            "--notes",
            "docs/releases/{version}.md",
        ],
    ] {
        ok(run_in(&base, &work, args));
    }
    ok(run_in(&base, &work, &["release", "promote", "v1.0.0"]));
    // A candidate prepared on an earlier day.
    let draft = base.join("notes.md");
    std::fs::write(&draft, "# v1.0.0\n\n_Released 2026-01-01._\n\nBody.\n").unwrap();
    ok(run_in(
        &base,
        &work,
        &[
            "release",
            "notes",
            "v1.0.0",
            "--file",
            draft.to_str().unwrap(),
        ],
    ));
    let before = rev(&base, &work, "release/v1.0.0");

    let said = ok(run_in(&base, &work, &["release", "redate", "v1.0.0"]));
    let after = rev(&base, &work, "release/v1.0.0");
    assert_ne!(after, before);
    assert!(said.contains(&after[..7]), "{said}");
    assert_eq!(
        ok(git_in(&base, &work, &["rev-parse", &format!("{after}~1")])).trim(),
        before,
        "one commit"
    );
    let notes = ok(git_in(
        &base,
        &work,
        &["show", &format!("{after}:docs/releases/v1.0.0.md")],
    ));
    assert!(
        notes.contains("_Released 20") && !notes.contains("2026-01-01") && notes.contains("Body."),
        "{notes}"
    );
    let subject = ok(git_in(&base, &work, &["log", "-1", "--format=%s", &after]));
    assert!(subject.starts_with("Release v1.0.0: dated "), "{subject}");
    assert_eq!(
        ok(git_in(&base, &work, &["symbolic-ref", "--short", "HEAD"])).trim(),
        "main"
    );

    // Nothing stale: no commit.
    ok(run_in(&base, &work, &["release", "redate", "v1.0.0"]));
    assert_eq!(rev(&base, &work, "release/v1.0.0"), after);
    let _ = std::fs::remove_dir_all(&base);
}

/// DEF-036 R-1: a release's notes are still shown, from where they were written, after
/// `config release-prepare --notes` names another path.
#[test]
fn release_notes_survive_a_notes_path_change() {
    let (base, work) = release_scratch("release-notes-moved");
    let ok = |o: Output| {
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        String::from_utf8(o.stdout).unwrap()
    };
    let board = std::fs::canonicalize(ok(run_in(&base, &work, &["where"])).trim()).unwrap();
    assert!(
        board.starts_with(std::fs::canonicalize(&base).unwrap()),
        "the test's own board: {}",
        board.display()
    );
    for args in [
        &[
            "config",
            "release-stage",
            "candidate",
            "--on-enter",
            "branch,prepare",
        ][..],
        &[
            "config",
            "release-prepare",
            "--notes",
            "docs/releases/{version}.md",
        ],
    ] {
        ok(run_in(&base, &work, args));
    }
    ok(run_in(&base, &work, &["release", "promote", "v1.0.0"]));
    let draft = base.join("notes.md");
    std::fs::write(&draft, "# v1.0.0\n\nWritten before the move.\n").unwrap();
    ok(run_in(
        &base,
        &work,
        &[
            "release",
            "notes",
            "v1.0.0",
            "--file",
            draft.to_str().unwrap(),
        ],
    ));
    ok(run_in(
        &base,
        &work,
        &[
            "config",
            "release-prepare",
            "--notes",
            "docs/guide/releases/{version}.md",
        ],
    ));
    let shown = ok(run_in(&base, &work, &["release", "notes", "v1.0.0"]));
    assert!(
        shown.contains("docs/releases/v1.0.0.md\n") && shown.contains("Written before the move."),
        "{shown}"
    );
    let _ = std::fs::remove_dir_all(&base);
}

/// MNT-002 R-4: a release shipped with its notes in the book before the book moved still has
/// them printed by `release notes` once main has the book at `docs/guide` and the config says so.
#[test]
fn release_notes_of_a_release_shipped_before_the_move_still_print() {
    // The book's folder before the move, built from two parts so the tree names it only in
    // records (MNT-002 R-2).
    const OLD_BOOK: &str = concat!("docs/", "src");
    let (base, work) = release_scratch("release-notes-before-move");
    let ok = |o: Output| {
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        String::from_utf8(o.stdout).unwrap()
    };
    let board = std::fs::canonicalize(ok(run_in(&base, &work, &["where"])).trim()).unwrap();
    assert!(
        board.starts_with(std::fs::canonicalize(&base).unwrap()),
        "the test's own board: {}",
        board.display()
    );
    let old_notes = format!("{OLD_BOOK}/releases/{{version}}.md");
    for args in [
        &[
            "config",
            "release-stage",
            "candidate",
            "--on-enter",
            "branch,prepare",
        ][..],
        &["config", "release-prepare", "--notes", old_notes.as_str()],
    ] {
        ok(run_in(&base, &work, args));
    }
    ok(run_in(&base, &work, &["release", "promote", "v1.0.0"]));
    let draft = base.join("notes.md");
    std::fs::write(&draft, "# v1.0.0\n\nShipped before the book moved.\n").unwrap();
    ok(run_in(
        &base,
        &work,
        &[
            "release",
            "notes",
            "v1.0.0",
            "--file",
            draft.to_str().unwrap(),
        ],
    ));
    for to in ["staging", "production"] {
        ok(run_in(&base, &work, &["release", "promote", "v1.0.0", to]));
    }
    let r = release_json(&base, &work, "v1.0.0");
    assert_eq!(r["state"].as_str(), Some("shipped"));
    let recorded = format!("{OLD_BOOK}/releases/v1.0.0.md");
    assert_eq!(r["notes_path"].as_str(), Some(recorded.as_str()));

    // Main moves the book; the board's config follows.
    std::fs::create_dir_all(work.join("docs")).unwrap();
    let moved = git_in(&base, &work, &["mv", OLD_BOOK, "docs/guide"]);
    assert!(
        moved.status.success(),
        "{}",
        String::from_utf8_lossy(&moved.stderr)
    );
    let committed = git_in(
        &base,
        &work,
        &["commit", "-q", "-m", "[no-ref] the book moves"],
    );
    assert!(
        committed.status.success(),
        "{}",
        String::from_utf8_lossy(&committed.stderr)
    );
    ok(run_in(
        &base,
        &work,
        &[
            "config",
            "release-prepare",
            "--notes",
            "docs/guide/releases/{version}.md",
        ],
    ));
    let shown = ok(run_in(&base, &work, &["release", "notes", "v1.0.0"]));
    assert!(
        shown.contains(&format!("{recorded}\n"))
            && shown.contains("Shipped before the book moved."),
        "{shown}"
    );
    let _ = std::fs::remove_dir_all(&base);
}

/// DEF-044 R-3: `release notes <V> --file F --changelog C` commits the notes and the version's
/// changelog section in one commit on release/<V>; `--changelog` alone changes only the
/// changelog; an empty section file is refused and nothing is committed; no item is opened.
#[test]
fn release_notes_and_the_changelog_section_are_updated_together() {
    let (base, work) = release_scratch("release-notes-changelog");
    let ok = |o: Output| {
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        String::from_utf8(o.stdout).unwrap()
    };
    let board = std::fs::canonicalize(ok(run_in(&base, &work, &["where"])).trim()).unwrap();
    assert!(board.starts_with(std::fs::canonicalize(&base).unwrap()));
    std::fs::write(
        work.join("CHANGELOG.md"),
        "# Changelog\n\n## [Unreleased]\n\n## [0.0.1] - 2026-01-01\n- old\n",
    )
    .unwrap();
    ok(git_in(&base, &work, &["add", "CHANGELOG.md"]));
    ok(git_in(
        &base,
        &work,
        &["commit", "-q", "-m", "[no-ref] changelog"],
    ));
    for args in [
        &[
            "config",
            "release-stage",
            "candidate",
            "--on-enter",
            "branch,prepare",
        ][..],
        &[
            "config",
            "release-prepare",
            "--changelog",
            "CHANGELOG.md",
            "--notes",
            "docs/releases/{version}.md",
        ],
    ] {
        ok(run_in(&base, &work, args));
    }
    ok(run_in(&base, &work, &["release", "promote", "v1.0.0"]));
    let items_before = ok(run_in(&base, &work, &["--json", "board"]))
        .matches("\"code\"")
        .count();
    let tip = rev(&base, &work, "release/v1.0.0");
    let on_branch = |file: &str| {
        ok(git_in(
            &base,
            &work,
            &["show", &format!("release/v1.0.0:{file}")],
        ))
    };

    let notes = base.join("notes.md");
    let section = base.join("section.md");
    std::fs::write(&notes, "# v1.0.0\n\nWritten by hand.\n").unwrap();
    std::fs::write(&section, "### Added\n\n- Written for readers.\n").unwrap();
    let said = ok(run_in(
        &base,
        &work,
        &[
            "release",
            "notes",
            "v1.0.0",
            "--file",
            notes.to_str().unwrap(),
            "--changelog",
            section.to_str().unwrap(),
        ],
    ));
    assert!(
        said.contains("changelog: ## [1.0.0] in CHANGELOG.md updated"),
        "{said}"
    );
    let new = rev(&base, &work, "release/v1.0.0");
    assert_eq!(
        ok(git_in(&base, &work, &["rev-parse", &format!("{new}~1")])).trim(),
        tip,
        "one commit"
    );
    let names = ok(git_in(
        &base,
        &work,
        &["show", "--name-only", "--format=", &new],
    ));
    let mut names: Vec<&str> = names.lines().collect();
    names.sort();
    assert_eq!(names, ["CHANGELOG.md", "docs/releases/v1.0.0.md"]);
    let changelog = on_branch("CHANGELOG.md");
    assert!(
        changelog.contains("\n\n### Added\n\n- Written for readers.\n\n## [0.0.1]"),
        "{changelog}"
    );

    // --changelog alone: only the changelog changes.
    std::fs::write(&section, "### Fixed\n\n- Mended.\n").unwrap();
    ok(run_in(
        &base,
        &work,
        &[
            "release",
            "notes",
            "v1.0.0",
            "--changelog",
            section.to_str().unwrap(),
        ],
    ));
    let alone = rev(&base, &work, "release/v1.0.0");
    let names = ok(git_in(
        &base,
        &work,
        &["show", "--name-only", "--format=", &alone],
    ));
    assert_eq!(names.trim(), "CHANGELOG.md");
    assert_eq!(
        on_branch("docs/releases/v1.0.0.md"),
        "# v1.0.0\n\nWritten by hand.\n"
    );
    assert!(on_branch("CHANGELOG.md").contains("- Mended."));

    // An empty section file is refused, and nothing is committed.
    std::fs::write(&section, "\n").unwrap();
    let o = run_in(
        &base,
        &work,
        &[
            "release",
            "notes",
            "v1.0.0",
            "--changelog",
            section.to_str().unwrap(),
        ],
    );
    assert!(!o.status.success());
    assert!(
        String::from_utf8_lossy(&o.stderr).contains("needs text"),
        "{}",
        String::from_utf8_lossy(&o.stderr)
    );
    assert_eq!(rev(&base, &work, "release/v1.0.0"), alone);
    let items_after = ok(run_in(&base, &work, &["--json", "board"]))
        .matches("\"code\"")
        .count();
    assert_eq!(items_after, items_before, "no fix item was opened");
    let _ = std::fs::remove_dir_all(&base);
}

/// DEF-088 R-2: `release notes <V> --changelog C` on a changelog that holds the version's section
/// three times leaves one, and says it removed the two later copies.
#[test]
fn release_notes_changelog_says_it_removed_duplicate_sections() {
    let (base, work) = release_scratch("release-notes-copies");
    let ok = |o: Output| {
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        String::from_utf8(o.stdout).unwrap()
    };
    let board = std::fs::canonicalize(ok(run_in(&base, &work, &["where"])).trim()).unwrap();
    assert!(board.starts_with(std::fs::canonicalize(&base).unwrap()));
    std::fs::write(
        work.join("CHANGELOG.md"),
        "# Changelog\n\n## [Unreleased]\n\n## [0.0.1] - 2026-01-01\n- old\n",
    )
    .unwrap();
    ok(git_in(&base, &work, &["add", "CHANGELOG.md"]));
    ok(git_in(
        &base,
        &work,
        &["commit", "-q", "-m", "[no-ref] changelog"],
    ));
    for args in [
        &[
            "config",
            "release-stage",
            "candidate",
            "--on-enter",
            "branch,prepare",
        ][..],
        &[
            "config",
            "release-prepare",
            "--changelog",
            "CHANGELOG.md",
            "--notes",
            "docs/releases/{version}.md",
        ],
    ] {
        ok(run_in(&base, &work, args));
    }
    ok(run_in(&base, &work, &["release", "promote", "v1.0.0"]));
    // The changelog as the walkthrough left it: the section three times on release/v1.0.0.
    let copy = "## [1.0.0] - 2026-11-16\n\n### Added\n- x\n\n";
    ok(git_in(&base, &work, &["checkout", "-q", "release/v1.0.0"]));
    std::fs::write(
        work.join("CHANGELOG.md"),
        format!(
            "# Changelog\n\n## [Unreleased]\n\n{copy}{copy}{copy}## [0.0.1] - 2026-01-01\n- old\n"
        ),
    )
    .unwrap();
    ok(git_in(&base, &work, &["add", "CHANGELOG.md"]));
    ok(git_in(
        &base,
        &work,
        &["commit", "-q", "-m", "[no-ref] three copies"],
    ));
    ok(git_in(&base, &work, &["checkout", "-q", "main"]));

    let section = base.join("section.md");
    std::fs::write(&section, "## [1.0.0] - 2026-11-16\n\n### Fixed\n- y\n").unwrap();
    let said = ok(run_in(
        &base,
        &work,
        &[
            "release",
            "notes",
            "v1.0.0",
            "--changelog",
            section.to_str().unwrap(),
        ],
    ));
    assert!(
        said.contains("changelog: removed 2 later copies of ## [1.0.0] from CHANGELOG.md"),
        "{said}"
    );
    let changelog = ok(git_in(
        &base,
        &work,
        &["show", "release/v1.0.0:CHANGELOG.md"],
    ));
    assert_eq!(
        changelog
            .lines()
            .filter(|l| l.starts_with("## [1.0.0]"))
            .count(),
        1,
        "{changelog}"
    );
    let _ = std::fs::remove_dir_all(&base);
}

/// FEAT-216 R-3: `release notes <V>` shows the notes on release/<V> and where they are, `--json`
/// carries them, and `--file` (or `--edit`) commits new text onto the branch with nothing checked
/// out.
#[test]
fn cli_release_notes_shows_and_saves() {
    let (base, work) = release_scratch("release-notes");
    let ok = |o: Output| {
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        String::from_utf8(o.stdout).unwrap()
    };
    // Its own board, by canonical path.
    let board = std::fs::canonicalize(ok(run_in(&base, &work, &["where"])).trim()).unwrap();
    assert!(
        board.starts_with(std::fs::canonicalize(&base).unwrap()),
        "the test's own board: {}",
        board.display()
    );
    for args in [
        &[
            "config",
            "release-stage",
            "candidate",
            "--on-enter",
            "branch,prepare",
        ][..],
        &[
            "config",
            "release-prepare",
            "--notes",
            "docs/releases/{version}.md",
        ],
    ] {
        ok(run_in(&base, &work, args));
    }
    // Before the branch: said plainly.
    let o = run_in(&base, &work, &["release", "notes", "v1.0.0"]);
    assert!(!o.status.success());
    assert!(
        String::from_utf8_lossy(&o.stderr).contains("promote it to candidate first"),
        "{}",
        String::from_utf8_lossy(&o.stderr)
    );
    ok(run_in(&base, &work, &["release", "promote", "v1.0.0"]));
    let tip = rev(&base, &work, "release/v1.0.0");

    let shown = ok(run_in(&base, &work, &["release", "notes", "v1.0.0"]));
    assert!(
        shown.starts_with(&format!(
            "release/v1.0.0 @ {}: docs/releases/v1.0.0.md\n",
            &tip[..7]
        )),
        "{shown}"
    );
    assert!(shown.contains("# v1.0.0"), "{shown}");
    let json: serde_json::Value = serde_json::from_str(&ok(run_in(
        &base,
        &work,
        &["--json", "release", "notes", "v1.0.0"],
    )))
    .unwrap();
    assert_eq!(json["path"], "docs/releases/v1.0.0.md");
    assert_eq!(json["at"], &tip[..7]);
    assert_eq!(json["editable"], true);

    // --file: one commit onto release/v1.0.0, nothing checked out.
    let draft = base.join("notes.md");
    std::fs::write(&draft, "# v1.0.0\n\nWritten by hand.\n").unwrap();
    let said = ok(run_in(
        &base,
        &work,
        &[
            "release",
            "notes",
            "v1.0.0",
            "--file",
            draft.to_str().unwrap(),
        ],
    ));
    let new = rev(&base, &work, "release/v1.0.0");
    assert_ne!(new, tip);
    assert!(said.contains(&new[..7]), "{said}");
    assert_eq!(
        ok(git_in(&base, &work, &["rev-parse", &format!("{new}~1")])).trim(),
        tip,
        "one commit"
    );
    assert_eq!(
        ok(git_in(
            &base,
            &work,
            &["show", &format!("{new}:docs/releases/v1.0.0.md")]
        )),
        "# v1.0.0\n\nWritten by hand.\n"
    );
    let head = ok(git_in(&base, &work, &["symbolic-ref", "--short", "HEAD"]));
    assert_eq!(head.trim(), "main");
    assert!(!work.join("docs/releases/v1.0.0.md").exists());

    // --edit: the editor's change is committed.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let editor = base.join("editor.sh");
        std::fs::write(&editor, "#!/bin/sh\nprintf 'Edited.\\n' >> \"$1\"\n").unwrap();
        std::fs::set_permissions(&editor, std::fs::Permissions::from_mode(0o755)).unwrap();
        let o = Command::new(cli())
            .args(["release", "notes", "v1.0.0", "--edit"])
            .current_dir(&work)
            .env("HOME", base.join("home"))
            .env_remove("CLAUDE_CONFIG_DIR")
            .env_remove("KANBANR_DATA_DIR")
            .env_remove("KANBANR_PROJECT")
            .env_remove("KANBANR_PROCESSES_DIR")
            .env_remove("VISUAL")
            .env("EDITOR", &editor)
            .stdin(std::process::Stdio::null())
            .output()
            .unwrap();
        ok(o);
        let edited = rev(&base, &work, "release/v1.0.0");
        assert_eq!(
            ok(git_in(
                &base,
                &work,
                &["show", &format!("{edited}:docs/releases/v1.0.0.md")]
            )),
            "# v1.0.0\n\nWritten by hand.\nEdited.\n"
        );
    }
    let _ = std::fs::remove_dir_all(&base);
}

/// A scratch code repo and its board under the temp dir, for the FEAT-217 tests: `git` and the
/// CLI run in `work` with their own HOME, and the board is checked to be the test's own.
struct CodesScratch {
    base: PathBuf,
    home: PathBuf,
    work: PathBuf,
}

impl CodesScratch {
    fn new(tag: &str) -> Self {
        let base = std::env::temp_dir().join(format!("kanbanr-codes-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let s = CodesScratch {
            home: base.join("home"),
            work: base.join("code").join("shop"),
            base,
        };
        std::fs::create_dir_all(&s.home).unwrap();
        std::fs::create_dir_all(&s.work).unwrap();
        s.git(&["init", "-q", "--initial-branch=main"]);
        s.git(&["config", "user.name", "T"]);
        s.git(&["config", "user.email", "t@x"]);
        s.git(&[
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            "[no-ref] initial commit",
        ]);
        s.ok(&[
            "init",
            "shop",
            "--author",
            "A",
            "--email",
            "a@x",
            "--no-hooks",
        ]);
        // Its own board, by canonical path.
        let wher = s.ok(&["where"]);
        let board = std::fs::canonicalize(wher.trim()).unwrap();
        assert_eq!(
            board,
            std::fs::canonicalize(s.base.join("code").join("shop.kanbanr")).unwrap(),
            "the test's own board"
        );
        assert!(board.starts_with(std::fs::canonicalize(&s.base).unwrap()));
        s.ok(&["milestone", "add", "--name", "M", "--code", "MS-001"]);
        s
    }

    fn git(&self, args: &[&str]) -> String {
        let o = Command::new("git")
            .args(args)
            .current_dir(&self.work)
            .env("HOME", &self.home)
            .env("GIT_AUTHOR_NAME", "T")
            .env("GIT_AUTHOR_EMAIL", "t@x")
            .env("GIT_COMMITTER_NAME", "T")
            .env("GIT_COMMITTER_EMAIL", "t@x")
            .output()
            .expect("run git");
        assert!(
            o.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&o.stderr)
        );
        String::from_utf8_lossy(&o.stdout).to_string()
    }

    fn exec(&self, args: &[&str]) -> Output {
        Command::new(cli())
            .args(args)
            .current_dir(&self.work)
            .env("HOME", &self.home)
            .env_remove("CLAUDE_CONFIG_DIR")
            .env_remove("KANBANR_DATA_DIR")
            .env_remove("KANBANR_PROJECT")
            .stdin(std::process::Stdio::null())
            .output()
            .expect("run kanbanr CLI")
    }

    fn ok(&self, args: &[&str]) -> String {
        let o = self.exec(args);
        assert!(
            o.status.success(),
            "cmd {args:?} failed: {}",
            String::from_utf8_lossy(&o.stderr)
        );
        String::from_utf8_lossy(&o.stdout).to_string()
    }
}

impl Drop for CodesScratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.base);
    }
}

/// FEAT-217 R-12: `config codes` shows each kind's prefix, the default and the next code per
/// prefix; --set, --unset, --default and --clear change them; a bad pair or prefix is refused.
#[test]
fn config_codes_sets_shows_and_clears() {
    let s = CodesScratch::new("config");
    let shown = s.ok(&["config", "codes"]);
    assert!(
        shown.contains("(other)") && shown.contains("FEAT-001"),
        "{shown}"
    );
    assert!(shown.contains("in use: none yet"), "{shown}");

    let set = s.ok(&["config", "codes", "--set", "defect=DEF,feature=FTR,bug=DEF"]);
    assert!(set.contains("defect") && set.contains("DEF-001"), "{set}");
    s.ok(&[
        "feature",
        "add",
        "--title",
        "Crash",
        "--milestone",
        "MS-001",
        "--kind",
        "defect",
    ]);
    s.ok(&["feature", "add", "--title", "Cart", "--milestone", "MS-001"]);
    let shown = s.ok(&["config", "codes"]);
    assert!(shown.contains("DEF-002"), "{shown}");
    assert!(shown.contains("FTR-002"), "{shown}");
    assert!(shown.contains("in use: DEF (1), FTR (1)"), "{shown}");
    let j: serde_json::Value = serde_json::from_str(&s.ok(&["config", "codes", "--json"])).unwrap();
    assert_eq!(j["kinds"]["bug"], "DEF");
    assert_eq!(j["next"]["DEF"], "DEF-002");
    assert_eq!(j["default"], "FEAT");

    let changed = s.ok(&["config", "codes", "--unset", "bug", "--default", "WRK"]);
    assert!(!changed.contains("bug"), "{changed}");
    assert!(changed.contains("(other)      WRK"), "{changed}");
    let back = s.ok(&["config", "codes", "--default", ""]);
    assert!(back.contains("(other)      FEAT"), "{back}");

    let bad = s.exec(&["config", "codes", "--set", "defect"]);
    assert!(!bad.status.success());
    assert!(String::from_utf8_lossy(&bad.stderr).contains("KIND=PREFIX"));
    let reserved = s.exec(&["config", "codes", "--set", "spike=MS"]);
    assert!(!reserved.status.success());
    assert!(String::from_utf8_lossy(&reserved.stderr).contains("kind 'spike'"));

    s.ok(&["config", "codes", "--clear"]);
    let j: serde_json::Value = serde_json::from_str(&s.ok(&["config", "codes", "--json"])).unwrap();
    assert_eq!(j["kinds"], serde_json::json!({}));
    // The items keep their codes; a new one is FEAT- again.
    let added = s.ok(&[
        "feature",
        "add",
        "--title",
        "Later",
        "--milestone",
        "MS-001",
        "--kind",
        "defect",
    ]);
    assert!(added.contains("FEAT-001"), "{added}");
    let listed = s.ok(&["feature", "list"]);
    assert!(
        listed.contains("DEF-001") && listed.contains("FTR-001"),
        "{listed}"
    );
}

/// FEAT-217 R-8: a kind-coded defect starts on `fix/DEF-001-…`, `commit` fills its trailer, the
/// hooks pass it, and `why` and the git doctor resolve it.
#[test]
fn kind_coded_item_start_commit_why() {
    let s = CodesScratch::new("flow");
    s.ok(&["config", "method", "--off"]);
    s.ok(&["config", "codes", "--set", "defect=DEF,feature=FTR"]);
    let added = s.ok(&[
        "feature",
        "add",
        "--title",
        "Crash on save",
        "--milestone",
        "MS-001",
        "--kind",
        "defect",
    ]);
    assert!(added.contains("DEF-001"), "{added}");
    let started = s.ok(&["start", "DEF-001", "--unapproved", "test"]);
    assert!(started.contains("fix/DEF-001-crash-on-save"), "{started}");
    assert_eq!(
        s.git(&["branch", "--show-current"]).trim(),
        "fix/DEF-001-crash-on-save"
    );
    assert!(s.exec(&["git", "check-branch"]).status.success());

    std::fs::create_dir_all(s.work.join("src")).unwrap();
    std::fs::write(s.work.join("src").join("save.rs"), "fn save() {}\n").unwrap();
    s.git(&["add", "-A"]);
    s.ok(&["commit", "-m", "fix(save): do not crash"]);
    let message = s.git(&["log", "-1", "--format=%B"]);
    assert!(message.contains("Refs: kanbanr:DEF-001"), "{message}");
    let msg_file = s.base.join("msg.txt");
    std::fs::write(&msg_file, &message).unwrap();
    assert!(
        s.exec(&["git", "check-msg", msg_file.to_str().unwrap()])
            .status
            .success()
    );

    let why = s.ok(&["why", "src/save.rs:1"]);
    assert!(why.contains("DEF-001"), "{why}");
    assert!(why.contains("Crash on save"), "{why}");
    let status = s.ok(&["git", "status"]);
    assert!(status.contains("DEF-001"), "{status}");
    let doctor = s.exec(&["git", "doctor"]);
    let said = format!(
        "{}{}",
        String::from_utf8_lossy(&doctor.stdout),
        String::from_utf8_lossy(&doctor.stderr)
    );
    assert!(
        !said.contains("names no item") && !said.contains("not on the board"),
        "{said}"
    );
}

/// DEF-002: an empty or whitespace-only --spec-file is refused for add and edit, naming the file,
/// and changes nothing; `--spec ""` still clears a spec on purpose.
#[test]
fn spec_file_refuses_an_empty_file() {
    let base = std::env::temp_dir().join(format!("kanbanr-specfile-{}", std::process::id()));
    let data = base.join("data");
    let home = base.join("home");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(&data).unwrap();
    // path-compare: ok, the L-41 guard: the scratch folder is built from the same unresolved temp_dir()
    assert!(data.starts_with(std::env::temp_dir()));

    let run = |args: &[&str]| -> Output {
        Command::new(cli())
            .args(args)
            .env("HOME", &home)
            .env_remove("CLAUDE_CONFIG_DIR")
            .env("KANBANR_DATA_DIR", &data)
            .env_remove("KANBANR_SERVER_URL")
            .env_remove("KANBANR_LOCAL")
            .output()
            .expect("run kanbanr CLI")
    };
    let ok = |args: &[&str]| -> String {
        let o = run(args);
        assert!(
            o.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&o.stderr)
        );
        String::from_utf8_lossy(&o.stdout).to_string()
    };

    ok(&["identity", "--name", "Tester", "--email", "t@example.com"]);
    ok(&[
        "--project",
        "demo",
        "project",
        "init",
        "demo",
        "--description",
        "d",
    ]);
    ok(&[
        "--project",
        "demo",
        "milestone",
        "add",
        "--name",
        "M",
        "--code",
        "MS-1",
    ]);
    ok(&[
        "--project",
        "demo",
        "feature",
        "add",
        "--title",
        "Keep",
        "--milestone",
        "MS-1",
        "--spec",
        "Original spec",
    ]);

    let empty = base.join("empty.md");
    let blank = base.join("blank.md");
    std::fs::write(&empty, "").unwrap();
    std::fs::write(&blank, "  \n\t\n").unwrap();
    for f in [&empty, &blank] {
        let path = f.to_str().unwrap();
        for args in [
            vec![
                "--project",
                "demo",
                "feature",
                "add",
                "--title",
                "Other",
                "--milestone",
                "MS-1",
                "--spec-file",
                path,
            ],
            vec![
                "--project",
                "demo",
                "feature",
                "edit",
                "FEAT-001",
                "--spec-file",
                path,
            ],
        ] {
            let o = run(&args);
            assert!(!o.status.success(), "{args:?} should be refused");
            let err = String::from_utf8_lossy(&o.stderr);
            // path-compare: ok, the product prints the path it was given, from the same unresolved root
            assert!(err.contains(path) && err.contains("is empty"), "{err}");
        }
    }
    let shown = ok(&["--project", "demo", "feature", "show", "FEAT-001"]);
    assert!(shown.contains("Original spec"), "{shown}");
    let list = ok(&["--project", "demo", "feature", "list"]);
    assert!(!list.contains("Other"), "{list}");

    ok(&[
        "--project",
        "demo",
        "feature",
        "edit",
        "FEAT-001",
        "--spec",
        "",
    ]);
    let shown = ok(&["--project", "demo", "feature", "show", "FEAT-001"]);
    assert!(!shown.contains("Original spec"), "{shown}");
}

/// Set up for the `why` tests on uncommitted lines (DEF-011): a repo with one committed file, an
/// approved item and no branch for it yet.
fn why_scratch(name: &str) -> (std::path::PathBuf, std::path::PathBuf) {
    let (base, work) = togaf_scratch(name);
    let ok = |o: Output| {
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    };
    ok(git_in(&base, &work, &["init", "--initial-branch=main"]));
    ok(git_in(&base, &work, &["config", "user.name", "T"]));
    ok(git_in(&base, &work, &["config", "user.email", "t@x"]));
    ok(git_in(
        &base,
        &work,
        &[
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            "[no-ref] initial commit",
        ],
    ));
    ok(run_in(
        &base,
        &work,
        &[
            "init",
            "shop",
            "--author",
            "A",
            "--email",
            "a@x",
            "--no-hooks",
        ],
    ));
    ok(run_in(&base, &work, &["config", "method", "--off"]));
    ok(run_in(
        &base,
        &work,
        &["milestone", "add", "--name", "M", "--code", "MS-001"],
    ));
    ok(run_in(
        &base,
        &work,
        &["feature", "add", "--title", "Cart", "--milestone", "MS-001"],
    ));
    let def = base.join("def.yaml");
    std::fs::write(&def, "statement: Keep a cart\n").unwrap();
    ok(run_in(
        &base,
        &work,
        &[
            "feature",
            "define",
            "FEAT-001",
            "--file",
            def.to_str().unwrap(),
        ],
    ));
    ok(run_in(&base, &work, &["approve", "FEAT-001"]));
    std::fs::write(work.join("a.rs"), "fn committed() {}\n").unwrap();
    ok(git_in(&base, &work, &["add", "-A"]));
    ok(git_in(
        &base,
        &work,
        &["commit", "-q", "-m", "[no-ref] a file"],
    ));
    (base, work)
}

/// Appends an unstaged tail to the committed file and writes a new untracked file.
fn why_dirty(work: &std::path::Path, tail: &str) {
    let mut text = std::fs::read_to_string(work.join("a.rs")).unwrap();
    text.push_str(tail);
    std::fs::write(work.join("a.rs"), text).unwrap();
    std::fs::write(work.join("new.rs"), "fn brand_new() {}\n").unwrap();
}

/// DEF-011 R-1: an uncommitted line on an item's branch is reported as not committed, with the
/// item the branch belongs to.
#[test]
fn why_names_the_branch_item_for_an_uncommitted_line() {
    let (base, work) = why_scratch("why-uncommitted-item");
    let started = run_in(&base, &work, &["start", "FEAT-001"]);
    assert!(started.status.success());
    why_dirty(&work, "fn fresh() {}\n");
    for target in ["a.rs:2", "new.rs:1"] {
        let out = run_in(&base, &work, &["why", target]);
        let said = String::from_utf8_lossy(&out.stdout);
        assert!(said.contains("is not committed yet"), "{said}");
        assert!(said.contains("belongs to FEAT-001"), "{said}");
        assert!(!said.contains("Nothing on the board explains"), "{said}");
    }
    let _ = std::fs::remove_dir_all(&base);
}

/// DEF-011 R-2: off an item's branch, an uncommitted line is still not committed, and no item is
/// named.
#[test]
fn why_says_uncommitted_when_no_branch_names_an_item() {
    let (base, work) = why_scratch("why-uncommitted-none");
    why_dirty(&work, "fn fresh() {}\n");
    for target in ["a.rs:2", "new.rs:1"] {
        let out = run_in(&base, &work, &["why", target]);
        let said = String::from_utf8_lossy(&out.stdout);
        assert!(said.contains("not committed yet"), "{said}");
        assert!(said.contains("names no item"), "{said}");
        assert!(!said.contains("Nothing on the board explains"), "{said}");
    }
    let _ = std::fs::remove_dir_all(&base);
}

/// DEF-011 R-3: an annotation on an uncommitted line still answers.
#[test]
fn why_prefers_the_annotation_on_an_uncommitted_line() {
    let (base, work) = why_scratch("why-uncommitted-annotated");
    why_dirty(&work, "// kept for a week (FEAT-001)\nfn fresh() {}\n");
    let out = run_in(&base, &work, &["why", "a.rs:3"]);
    let said = String::from_utf8_lossy(&out.stdout);
    assert!(said.contains("from the annotation on the code"), "{said}");
    assert!(!said.contains("not committed yet"), "{said}");
    let _ = std::fs::remove_dir_all(&base);
}

/// DEF-011 R-4: a committed line that no commit or annotation names still carries no reference.
#[test]
fn why_still_reports_a_committed_orphan_line() {
    let (base, work) = why_scratch("why-committed-orphan");
    let out = run_in(&base, &work, &["why", "a.rs:1"]);
    let said = String::from_utf8_lossy(&out.stdout);
    assert!(said.contains("carries no reference"), "{said}");
    assert!(!said.contains("not committed yet"), "{said}");
    let _ = std::fs::remove_dir_all(&base);
}

/// A scratch repository with a board, one charter goal and one defined item (DEF-009). Under
/// `std::env::temp_dir()` so the CLI never walks up to the real board.
struct JsonFixture {
    work: PathBuf,
    home: PathBuf,
}

impl JsonFixture {
    fn new(name: &str) -> Self {
        let base = std::env::temp_dir().join(format!("kanbanr-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let home = base.join("home");
        let work = base.join("code").join("shop");
        std::fs::create_dir_all(&home).unwrap();
        std::fs::create_dir_all(&work).unwrap();
        let fx = JsonFixture { work, home };
        let git = |args: &[&str]| {
            let o = Command::new("git")
                .args(args)
                .current_dir(&fx.work)
                .env("HOME", &fx.home)
                .env("GIT_AUTHOR_NAME", "T")
                .env("GIT_AUTHOR_EMAIL", "t@x")
                .env("GIT_COMMITTER_NAME", "T")
                .env("GIT_COMMITTER_EMAIL", "t@x")
                .output()
                .expect("run git");
            assert!(o.status.success(), "git {args:?}");
        };
        git(&["init", "--initial-branch=main"]);
        git(&[
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            "[no-ref] initial commit",
        ]);
        fx.run(&[
            "init",
            "shop",
            "--author",
            "A",
            "--email",
            "a@x",
            "--no-hooks",
        ]);
        // The board must be this test's own before anything else writes to it.
        // Windows gives temp_dir() a short 8.3 name and kanbanr prints the long one, so check the
        // fixture folder's own name, the same in both and unique to this test and process (DEF-030).
        let board = fx.run(&["where"]);
        let own = base.file_name().unwrap().to_string_lossy();
        assert!(board.contains(&*own), "{board}");
        fx.run(&["config", "method", "--off"]);
        fx.run(&["milestone", "add", "--name", "M", "--code", "MS-001"]);
        let charter = base.join("charter.yaml");
        std::fs::write(
            &charter,
            "purpose: A cart that survives a closed tab\ngoals:\n  - id: G-1\n    statement: A returning shopper resumes where they left off\n",
        )
        .unwrap();
        fx.run(&["charter", "set", "--file", charter.to_str().unwrap()]);
        fx.run(&[
            "feature",
            "add",
            "--title",
            "Cart recovery",
            "--milestone",
            "MS-001",
        ]);
        let def = base.join("def.yaml");
        std::fs::write(
            &def,
            "statement: Keep a cart for 7 days\ngoals: [G-1]\n\
             requirements:\n  - kind: functional\n    text: \"WHEN a cart is abandoned, THE SYSTEM SHALL retain it for 7 days.\"\n\
             \x20   tests:\n      - name: cart::retains\n        kind: unit\n        state: planned\n",
        )
        .unwrap();
        fx.run(&[
            "feature",
            "define",
            "FEAT-001",
            "--file",
            def.to_str().unwrap(),
        ]);
        fx
    }

    fn exec(&self, args: &[&str]) -> Output {
        Command::new(cli())
            .args(args)
            .current_dir(&self.work)
            .env("HOME", &self.home)
            .env_remove("CLAUDE_CONFIG_DIR")
            .env_remove("KANBANR_DATA_DIR")
            .env_remove("KANBANR_PROJECT")
            .stdin(std::process::Stdio::null())
            .output()
            .expect("run kanbanr CLI")
    }

    fn run(&self, args: &[&str]) -> String {
        let o = self.exec(args);
        assert!(
            o.status.success(),
            "cmd {args:?} failed: {}",
            String::from_utf8_lossy(&o.stderr)
        );
        String::from_utf8_lossy(&o.stdout).to_string()
    }

    fn json(&self, args: &[&str]) -> serde_json::Value {
        let out = self.run(args);
        serde_json::from_str(&out).unwrap_or_else(|e| panic!("{args:?} is not JSON ({e}): {out}"))
    }
}

/// DEF-009 R-1: `feature show --json` is the item, the same document as `export --format json`.
#[test]
fn feature_show_json_is_the_item() {
    let fx = JsonFixture::new("def009-show");
    let shown = fx.json(&["--json", "feature", "show", "FEAT-001"]);
    let exported = fx.json(&["export", "FEAT-001", "--format", "json"]);
    assert_eq!(shown["code"], "FEAT-001");
    assert_eq!(shown["code"], exported["code"]);
    assert_eq!(shown["specification"], exported["specification"]);
}

/// FTR-056 R-2: after `feature edit --code`, the old code still shows the item, with its earlier
/// codes listed; `--json` carries the aliases.
#[test]
fn feature_show_answers_an_old_code_with_the_renamed_item() {
    let fx = JsonFixture::new("ftr056-show");
    fx.run(&["feature", "edit", "FEAT-001", "--code", "DEF-001"]);
    for code in ["DEF-001", "FEAT-001"] {
        let shown = fx.run(&["feature", "show", code]);
        assert!(
            shown.starts_with("# DEF-001 — Cart recovery"),
            "{code}: {shown}"
        );
        assert!(shown.contains("- **Earlier codes:** FEAT-001"), "{shown}");
        let j = fx.json(&["--json", "feature", "show", code]);
        assert_eq!(j["code"], "DEF-001");
        assert_eq!(j["aliases"][0], "FEAT-001");
    }
    let help = fx.run(&["feature", "edit", "--help"]);
    assert!(help.contains("kept as an alias"), "{help}");
}

/// FTR-056 R-2: a commit trailer written under the old code still traces to the renamed item and
/// its requirement.
#[test]
fn why_traces_a_commit_trailer_naming_an_old_code() {
    let fx = JsonFixture::new("ftr056-why");
    std::fs::create_dir_all(fx.work.join("src")).unwrap();
    std::fs::write(fx.work.join("src").join("cart.rs"), "fn retain() {}\n").unwrap();
    let git = |args: &[&str]| {
        let o = Command::new("git")
            .args(args)
            .current_dir(&fx.work)
            .env("HOME", &fx.home)
            .env("GIT_AUTHOR_NAME", "T")
            .env("GIT_AUTHOR_EMAIL", "t@x")
            .env("GIT_COMMITTER_NAME", "T")
            .env("GIT_COMMITTER_EMAIL", "t@x")
            .output()
            .expect("run git");
        assert!(o.status.success(), "git {args:?}");
    };
    git(&["add", "-A"]);
    git(&[
        "commit",
        "-q",
        "-m",
        "feat(cart): retain carts\n\nRefs: kanbanr:FEAT-001/R-1",
    ]);
    fx.run(&["feature", "edit", "FEAT-001", "--code", "DEF-001"]);
    let why = fx.json(&["--json", "why", "src/cart.rs:1"]);
    let text = why.to_string();
    assert!(text.contains("DEF-001"), "{text}");
    let item = &why["references"][0]["items"][0];
    assert_eq!(item["code"], "DEF-001", "{text}");
    assert_eq!(item["requirements"][0]["id"], "R-1", "{text}");
}

impl JsonFixture {
    /// The board folder, as `kanbanr where` prints it (the board is its own git repository).
    fn board(&self) -> PathBuf {
        let out = self.run(&["where"]);
        let line = out
            .lines()
            .find(|l| l.contains("kanbanr-"))
            .unwrap_or_else(|| panic!("where: {out}"));
        let path = line
            .split_whitespace()
            .find(|w| w.contains("kanbanr-"))
            .unwrap();
        PathBuf::from(path)
    }

    /// The command as the person runs it in their own terminal: no `CLAUDECODE` in the environment.
    fn exec_as_person(&self, args: &[&str]) -> Output {
        Command::new(cli())
            .args(args)
            .current_dir(&self.work)
            .env("HOME", &self.home)
            .env_remove("CLAUDECODE")
            .env_remove("CLAUDE_CONFIG_DIR")
            .env_remove("KANBANR_DATA_DIR")
            .env_remove("KANBANR_PROJECT")
            .stdin(std::process::Stdio::null())
            .output()
            .expect("run kanbanr CLI")
    }

    fn board_git(&self, args: &[&str]) -> String {
        let o = Command::new("git")
            .args(args)
            .current_dir(self.board())
            .env("HOME", &self.home)
            .output()
            .expect("run git");
        assert!(o.status.success(), "git {args:?}");
        String::from_utf8_lossy(&o.stdout).trim().to_string()
    }
}

/// FTR-056 R-6: `feature recode` prints one line per rename and the plan's rev, and writes
/// nothing: the board's HEAD and working tree are as they were.
#[test]
fn feature_recode_prints_the_plan_and_writes_nothing() {
    let fx = JsonFixture::new("ftr056-plan");
    fx.run(&[
        "feature",
        "add",
        "--title",
        "Dropped field",
        "--milestone",
        "MS-001",
        "--kind",
        "bug",
    ]);
    fx.run(&["config", "codes", "--set", "feature=FTR,bug=DEF"]);
    let head = fx.board_git(&["rev-parse", "HEAD"]);
    let out = fx.run(&["feature", "recode"]);
    assert!(
        out.contains("FEAT-001 \u{2192} FTR-001  feature  Cart recovery"),
        "{out}"
    );
    assert!(
        out.contains("FEAT-002 \u{2192} DEF-001  bug  Dropped field"),
        "{out}"
    );
    assert!(out.contains("2 items; plan "), "{out}");
    let j = fx.json(&["--json", "feature", "recode"]);
    assert_eq!(j["renames"].as_array().unwrap().len(), 2);
    assert!(out.contains(j["rev"].as_str().unwrap()), "{out}");
    assert_eq!(fx.board_git(&["rev-parse", "HEAD"]), head, "no commit");
    assert_eq!(fx.board_git(&["status", "--porcelain"]), "", "no change");
    // Applying needs the plan's rev.
    let o = fx.exec(&["feature", "recode", "--apply"]);
    assert!(!o.status.success());
}

/// FTR-056 R-7: `feature recode --apply --rev` on a 150-item board renames every mismatched item
/// in one board commit, with a trailer per new code; a stale rev is refused. The wall time is
/// printed for the docs; the assertion is loose.
// time-budget: a recode of 150 items
#[test]
fn feature_recode_apply_makes_one_board_commit() {
    let fx = JsonFixture::new("ftr056-apply");
    for i in 0..149 {
        let kind = ["bug", "chore", "feature"][i % 3];
        fx.run(&[
            "feature",
            "add",
            "--title",
            &format!("Item {i}"),
            "--milestone",
            "MS-001",
            "--kind",
            kind,
        ]);
    }
    fx.run(&["config", "codes", "--set", "feature=FTR,bug=DEF,chore=MNT"]);
    let plan = fx.json(&["--json", "feature", "recode"]);
    let n = plan["renames"].as_array().unwrap().len();
    assert_eq!(n, 150, "every item is mismatched: {n}");
    let rev = plan["rev"].as_str().unwrap().to_string();
    let before: u64 = fx
        .board_git(&["rev-list", "--count", "HEAD"])
        .parse()
        .unwrap();
    let stale = fx.exec_as_person(&["feature", "recode", "--apply", "--rev", "0000000"]);
    assert!(
        String::from_utf8_lossy(&stale.stderr).contains("changed after the plan"),
        "{}",
        String::from_utf8_lossy(&stale.stderr)
    );
    assert!(!stale.status.success(), "a stale plan is refused");
    assert_eq!(
        fx.board_git(&["rev-list", "--count", "HEAD"])
            .parse::<u64>()
            .unwrap(),
        before,
        "refused: no commit"
    );
    // Claude is refused, in every mode, and nothing changes.
    let claude = Command::new(cli())
        .args(["feature", "recode", "--apply", "--rev", &rev])
        .current_dir(&fx.work)
        .env("HOME", &fx.home)
        .env("CLAUDECODE", "1")
        .stdin(std::process::Stdio::null())
        .output()
        .unwrap();
    assert!(!claude.status.success(), "Claude may not apply a recode");
    assert_eq!(
        fx.board_git(&["rev-list", "--count", "HEAD"])
            .parse::<u64>()
            .unwrap(),
        before
    );
    let t0 = std::time::Instant::now();
    let o = fx.exec_as_person(&["feature", "recode", "--apply", "--rev", &rev]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let out = String::from_utf8_lossy(&o.stdout).to_string();
    let took = t0.elapsed();
    eprintln!("feature recode --apply of {n} items took {took:?}");
    assert!(took < std::time::Duration::from_secs(30), "{took:?}");
    assert!(out.contains("recoded 150 items"), "{out}");
    let after: u64 = fx
        .board_git(&["rev-list", "--count", "HEAD"])
        .parse()
        .unwrap();
    assert_eq!(after, before + 1, "one board commit");
    let log = fx.board_git(&["log", "-1", "--format=%B"]);
    assert!(
        log.contains("recode 150 items to their kinds' prefixes"),
        "{log}"
    );
    assert_eq!(
        log.matches("kanbanr:").count(),
        150,
        "a trailer per new code: {log}"
    );
    // The old code still names the item.
    let shown = fx.run(&["feature", "show", "FEAT-001"]);
    assert!(shown.starts_with("# FTR-001"), "{shown}");
    assert!(shown.contains("**Earlier codes:** FEAT-001"), "{shown}");
    assert_eq!(
        fx.json(&["--json", "feature", "recode"])["renames"]
            .as_array()
            .unwrap()
            .len(),
        0,
        "nothing is left to recode"
    );
}

/// DEF-009 R-2: `why --json` names the requirement and the goal behind an annotated line.
#[test]
fn why_json_names_the_requirement_and_goal() {
    let fx = JsonFixture::new("def009-why");
    std::fs::create_dir_all(fx.work.join("src")).unwrap();
    std::fs::write(
        fx.work.join("src").join("cart.rs"),
        "// Carts outlive the tab that made them (FEAT-001 R-1).\nfn retain() {}\n",
    )
    .unwrap();
    let why = fx.json(&["--json", "why", "src/cart.rs:2"]);
    assert_eq!(why["target"], "src/cart.rs:2");
    assert_eq!(why["source"], "the annotation on the code");
    let r = &why["references"][0];
    assert_eq!(r["items"][0]["code"], "FEAT-001");
    assert_eq!(r["items"][0]["requirements"][0]["id"], "R-1");
    assert!(
        r["items"][0]["requirements"][0]["text"]
            .as_str()
            .unwrap()
            .contains("retain it for 7 days")
    );
    assert!(r["goal"].as_str().unwrap().contains("G-1"), "{r}");
}

/// DEF-009 R-2: a line nobody claimed is a document with no references, not a sentence.
#[test]
fn why_json_without_a_reference_is_empty_not_text() {
    let fx = JsonFixture::new("def009-why-none");
    std::fs::write(fx.work.join("stray.rs"), "fn nobody_asked() {}\n").unwrap();
    let why = fx.json(&["--json", "why", "stray.rs:1"]);
    assert!(why["source"].is_null(), "{why}");
    assert_eq!(why["references"].as_array().unwrap().len(), 0);
    // A path outside the repository is an error, not a document.
    let missing = fx.exec(&["--json", "why", "nope.rs:1"]);
    assert!(!missing.status.success());
    assert!(missing.stdout.is_empty());
}

/// DEF-009 R-3: `board --json` lists each state, in board order, with its items.
#[test]
fn board_json_lists_states_and_items() {
    let fx = JsonFixture::new("def009-board");
    let board = fx.json(&["--json", "board"]);
    assert_eq!(board["project"], "shop");
    let states = board["states"].as_array().unwrap();
    assert!(states.len() > 1, "{board}");
    let holding: Vec<_> = states
        .iter()
        .filter(|s| s["count"].as_u64().unwrap() > 0)
        .collect();
    assert_eq!(holding.len(), 1, "{board}");
    let item = &holding[0]["items"][0];
    assert_eq!(item["code"], "FEAT-001");
    assert_eq!(item["title"], "Cart recovery");
    assert!(item["total"].is_number() && item["done"].is_number());
}

/// DEF-009 R-4: every read command that takes `--json` prints JSON with it. Not in the list, on
/// purpose, because their payload is a named format or a document body: `export`, `graph` and
/// `gantt` (take `--format`) and `doc show` (prints the file). A new read command that ignores
/// the flag is added here and caught.
#[test]
fn every_read_command_prints_json_with_the_flag() {
    let fx = JsonFixture::new("def009-sweep");
    std::fs::write(fx.work.join("stray.rs"), "fn nobody_asked() {}\n").unwrap();
    let reads: &[&[&str]] = &[
        &["feature", "show", "FEAT-001"],
        &["why", "stray.rs:1"],
        &["board"],
        &["feature", "list"],
        &["ready"],
        &["blocked"],
        &["impact", "FEAT-001"],
        &["critical-path"],
        &["doctor"],
        &["report"],
        &["review", "--pending"],
        &["check", "FEAT-001"],
        &["trace", "FEAT-001"],
        &["lessons"],
        &["adr", "list"],
        &["sprint", "list"],
        &["release", "list"],
        &["milestone", "list"],
        &["todo", "list", "FEAT-001"],
        &["charter", "show"],
        &["scope", "list"],
        &["activity"],
        &["where"],
        &["tests"],
        &["sources"],
    ];
    let mut failures = Vec::new();
    for read in reads {
        let mut args = vec!["--json"];
        args.extend_from_slice(read);
        let o = fx.exec(&args);
        let out = String::from_utf8_lossy(&o.stdout);
        if serde_json::from_str::<serde_json::Value>(&out).is_err() {
            failures.push(format!(
                "{args:?} did not print JSON (exit {:?}): {out}\n{}",
                o.status.code(),
                String::from_utf8_lossy(&o.stderr)
            ));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n---\n"));
}

/// DEF-009 with DEF-011: an uncommitted line answers `--json` too, naming the branch's item.
#[test]
fn why_json_on_an_uncommitted_line_names_the_branch_item() {
    let (base, work) = why_scratch("why-json-uncommitted");
    let started = run_in(&base, &work, &["start", "FEAT-001"]);
    assert!(started.status.success(), "{started:?}");
    std::fs::write(work.join("new.rs"), "fn new() {}\n").unwrap();
    let out = run_in(&base, &work, &["--json", "why", "new.rs:1"]);
    assert!(out.status.success(), "{out:?}");
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["uncommitted"], true, "{v}");
    assert_eq!(v["references"][0]["reference"], "FEAT-001", "{v}");
    let _ = std::fs::remove_dir_all(&base);
}

/// A release scratch whose `staging` stage tags and whose `production` stage, after it, confirms
/// (FTR-026): the release is at `staging`, tagged and not shipped.
fn tagged_scratch(tag: &str) -> (std::path::PathBuf, std::path::PathBuf) {
    let (base, work) = release_scratch(tag);
    for args in [
        &["config", "commit-gates", "ci"][..],
        &["config", "release-stage", "staging", "--on-enter", "tag"],
        &["release", "promote", "v1.0.0"],
        &["release", "promote", "v1.0.0", "test"],
        &["release", "promote", "v1.0.0", "staging"],
    ] {
        let o = run_in(&base, &work, args);
        assert!(
            o.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&o.stderr)
        );
    }
    (base, work)
}

/// DEF-049 R-1: when the tag stage is the last and a gate judges the tag, the cut leaves the
/// release tagged and the list says it waits; recording the passed result ships it.
#[test]
fn release_list_says_tagged_until_the_tag_workflow_passes() {
    let (base, work) = release_scratch("def049-list");
    let ok = |args: &[&str]| -> String {
        let o = run_in(&base, &work, args);
        assert!(
            o.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&o.stderr)
        );
        String::from_utf8(o.stdout).unwrap()
    };
    ok(&["config", "commit-gates", "ci"]);
    ok(&["release", "promote", "v1.0.0"]);
    let tip = rev(&base, &work, "release/v1.0.0");
    ok(&["gate", "record", "ci", "--passed", "--commit", &tip]);
    for stage in ["test", "staging", "production"] {
        ok(&["release", "promote", "v1.0.0", stage]);
    }
    let r = release_json(&base, &work, "v1.0.0");
    assert_eq!(r["state"], "planned", "{r}");
    let listed = ok(&["release", "list"]);
    assert!(listed.contains("tagged, waiting for ci"), "{listed}");
    // Nothing is recorded for the tag yet: the manual ship is refused.
    let refused = run_in(&base, &work, &["release", "promote", "v1.0.0"]);
    assert!(!refused.status.success());
    // The workflow passes: recording its result ships the release.
    let said = ok(&["gate", "record", "ci", "--passed", "--commit", "v1.0.0"]);
    assert!(said.contains("v1.0.0 shipped"), "{said}");
    let r = release_json(&base, &work, "v1.0.0");
    assert_eq!(r["state"], "shipped", "{r}");
    let listed = ok(&["release", "list"]);
    assert!(!listed.contains("waiting"), "{listed}");
    let _ = std::fs::remove_dir_all(&base);
}

/// DEF-031 R-6: a pass recorded for an earlier commit stands across a documentation-only change,
/// the plan names the commit it carries from, and a code change ends it.
#[test]
fn gate_passed_names_the_earlier_commit_it_carries_from() {
    let (base, work) = release_scratch("def031-carry");
    let ok = |o: Output| {
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        String::from_utf8(o.stdout).unwrap()
    };
    ok(run_in(&base, &work, &["config", "commit-gates", "ci"]));
    ok(run_in(
        &base,
        &work,
        &[
            "config",
            "release-stage",
            "test",
            "--requires",
            "gate_passed",
        ],
    ));
    ok(run_in(&base, &work, &["release", "promote", "v1.0.0"]));
    let first = rev(&base, &work, "release/v1.0.0");
    ok(run_in(
        &base,
        &work,
        &["gate", "record", "ci", "--passed", "--commit", &first],
    ));
    let on_release = |file: &str, content: &str| {
        let dir = work.join(std::path::Path::new(file).parent().unwrap());
        std::fs::create_dir_all(&dir).unwrap();
        ok(git_in(&base, &work, &["checkout", "-q", "release/v1.0.0"]));
        std::fs::write(work.join(file), content).unwrap();
        ok(git_in(&base, &work, &["add", file]));
        ok(git_in(
            &base,
            &work,
            &["commit", "-q", "-m", "[no-ref] change"],
        ));
        ok(git_in(&base, &work, &["checkout", "-q", "main"]));
    };
    let gate = |base: &std::path::Path, work: &std::path::Path| -> serde_json::Value {
        let plan: serde_json::Value = serde_json::from_str(&ok(run_in(
            base,
            work,
            &["--json", "release", "promote", "v1.0.0", "test", "--plan"],
        )))
        .unwrap();
        plan["conditions"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["check"] == "gate_passed")
            .cloned()
            .unwrap_or_else(|| panic!("no gate_passed condition: {plan}"))
    };
    on_release("docs/guide.md", "more\n");
    let held = gate(&base, &work);
    assert_eq!(held["holds"], true, "{held}");
    let detail = held["detail"].as_str().unwrap();
    assert!(
        detail.contains(&first[..7])
            && detail.contains("only documentation changed since (1 file(s))"),
        "{detail}"
    );
    on_release("src/code.rs", "fn main() {}\n");
    let refused = gate(&base, &work);
    assert_eq!(refused["holds"], false, "{refused}");
    assert!(
        refused["detail"]
            .as_str()
            .unwrap()
            .contains("no recorded result"),
        "{refused}"
    );
    let _ = std::fs::remove_dir_all(&base);
}

/// FTR-026 R-2: a confirmation after the tag keeps the user's note on the stage change, and the
/// last one ships the release.
#[test]
fn release_promote_note_is_kept_on_the_stage_change() {
    let (base, work) = tagged_scratch("ftr026-note");
    let r = release_json(&base, &work, "v1.0.0");
    assert_eq!(r["state"], "planned", "{r}");
    assert!(
        !r["tagged_at"].as_str().unwrap_or_default().is_empty(),
        "{r}"
    );
    // No result recorded for the tag yet: the confirmation is refused, naming what to do.
    let refused = run_in(
        &base,
        &work,
        &["release", "promote", "v1.0.0", "--note", "looks fine"],
    );
    assert!(!refused.status.success());
    assert!(
        String::from_utf8_lossy(&refused.stderr).contains("no result recorded for the tag"),
        "{}",
        String::from_utf8_lossy(&refused.stderr)
    );
    let plan = run_in(&base, &work, &["release", "plan", "v1.0.0"]);
    let _ = plan;
    let rec = run_in(
        &base,
        &work,
        &["gate", "record", "ci", "--passed", "--commit", "v1.0.0"],
    );
    assert!(
        rec.status.success(),
        "{}",
        String::from_utf8_lossy(&rec.stderr)
    );
    let o = run_in(
        &base,
        &work,
        &[
            "release",
            "promote",
            "v1.0.0",
            "--note",
            "smoke test passed",
        ],
    );
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let r = release_json(&base, &work, "v1.0.0");
    assert_eq!(r["state"], "shipped", "{r}");
    let last = r["stages"].as_array().unwrap().last().unwrap().clone();
    assert_eq!(last["stage"], "production");
    assert_eq!(last["reason"], "smoke test passed");
    let _ = std::fs::remove_dir_all(&base);
}

/// FTR-026 R-6: from a failed tag result, a patch release is started carrying a defect.
#[test]
fn release_patch_from_a_failed_tag_result() {
    let (base, work) = tagged_scratch("ftr026-patch");
    let refused = run_in(
        &base,
        &work,
        &[
            "release",
            "add",
            "v1.0.1",
            "--patch-of",
            "v1.0.0",
            "--from-failed-tag",
        ],
    );
    assert!(!refused.status.success());
    assert!(String::from_utf8_lossy(&refused.stderr).contains("no failed result"));
    let rec = run_in(
        &base,
        &work,
        &[
            "gate", "record", "ci", "--failed", "--commit", "v1.0.0", "--note", "two red",
        ],
    );
    assert!(
        rec.status.success(),
        "{}",
        String::from_utf8_lossy(&rec.stderr)
    );
    let made = run_in(
        &base,
        &work,
        &[
            "--json",
            "release",
            "add",
            "v1.0.1",
            "--patch-of",
            "v1.0.0",
            "--from-failed-tag",
            "--link",
            "https://ci.example/run/7",
            "--notes",
            "arm build broke",
        ],
    );
    assert!(
        made.status.success(),
        "{}",
        String::from_utf8_lossy(&made.stderr)
    );
    let v: serde_json::Value = serde_json::from_slice(&made.stdout).unwrap();
    let defect = v["defect"].as_str().unwrap().to_string();
    assert_eq!(
        rev(&base, &work, "release/v1.0.1"),
        rev(&base, &work, "v1.0.0^{commit}")
    );
    assert_eq!(
        release_json(&base, &work, "v1.0.0")["superseded_by"],
        "v1.0.1"
    );
    assert_eq!(release_json(&base, &work, "v1.0.1")["parent"], "v1.0.0");
    let shown = run_in(&base, &work, &["feature", "show", &defect]);
    let text = String::from_utf8_lossy(&shown.stdout);
    assert!(
        text.contains("https://ci.example/run/7") && text.contains("arm build broke"),
        "{text}"
    );
    let _ = std::fs::remove_dir_all(&base);
}

/// FTR-002 R-1: a recorded gate result is a new file beside the earlier ones, and `gate list`
/// shows them newest first.
#[test]
fn gate_record_writes_a_result_and_gate_list_shows_it() {
    let (base, work) = release_scratch("gate-record");
    let head = String::from_utf8_lossy(&git_in(&base, &work, &["rev-parse", "HEAD"]).stdout)
        .trim()
        .to_string();
    let rec = run_in(
        &base,
        &work,
        &[
            "gate",
            "record",
            "ci",
            "--passed",
            "--url",
            "https://runs.example/1",
            "--note",
            "all green",
        ],
    );
    assert!(
        rec.status.success(),
        "{}",
        String::from_utf8_lossy(&rec.stderr)
    );
    let said = String::from_utf8_lossy(&rec.stdout);
    assert!(
        said.contains("gate ci passed on") && said.contains(&head[..7]),
        "{said}"
    );
    // A second, failing run is kept beside the first.
    std::thread::sleep(std::time::Duration::from_millis(1100));
    let rec = run_in(
        &base,
        &work,
        &["gate", "record", "ci", "--failed", "--note", "two red"],
    );
    assert!(
        rec.status.success(),
        "{}",
        String::from_utf8_lossy(&rec.stderr)
    );

    let list = run_in(&base, &work, &["--json", "gate", "list", "--name", "ci"]);
    assert!(
        list.status.success(),
        "{}",
        String::from_utf8_lossy(&list.stderr)
    );
    let v: serde_json::Value = serde_json::from_slice(&list.stdout).unwrap();
    let rows = v.as_array().unwrap();
    assert_eq!(rows.len(), 2, "{v}");
    assert_eq!(rows[0]["passed"], false, "newest first: {v}");
    assert_eq!(rows[1]["passed"], true, "{v}");
    assert_eq!(rows[1]["commit"], head, "{v}");
    assert_eq!(rows[1]["url"], "https://runs.example/1", "{v}");
    assert_eq!(rows[1]["source"], "person", "{v}");
    let text = run_in(&base, &work, &["gate", "list", "--commit", "HEAD"]);
    let text = String::from_utf8_lossy(&text.stdout);
    assert!(text.contains("FAILED") && text.contains("passed"), "{text}");
    // Two files, in the board's gates folder.
    let where_ = run_in(&base, &work, &["where", "--json"]);
    let w: serde_json::Value = serde_json::from_slice(&where_.stdout).unwrap();
    let dir =
        std::path::PathBuf::from(w["data_dir"].as_str().unwrap()).join("projects/shop/gates/ci");
    assert_eq!(std::fs::read_dir(dir).unwrap().count(), 2);
    // A bad link is refused with the rule.
    let bad = run_in(
        &base,
        &work,
        &["gate", "record", "ci", "--passed", "--url", "ftp://x"],
    );
    assert!(!bad.status.success());
    assert!(
        String::from_utf8_lossy(&bad.stderr).contains("http"),
        "{bad:?}"
    );
    let _ = std::fs::remove_dir_all(&base);
}

/// FTR-002 R-5: a pass with no commit named, over uncommitted changes, is refused; naming the
/// commit, or recording a failure, is not.
#[test]
fn gate_record_refuses_a_pass_on_a_dirty_tree() {
    let (base, work) = release_scratch("gate-dirty");
    std::fs::write(work.join("app.txt"), "changed\n").unwrap();
    let o = run_in(&base, &work, &["gate", "record", "ci", "--passed"]);
    assert!(!o.status.success());
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(
        err.contains("uncommitted changes") && err.contains("--commit"),
        "{err}"
    );
    let o = run_in(
        &base,
        &work,
        &["gate", "record", "ci", "--passed", "--commit", "HEAD"],
    );
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let o = run_in(&base, &work, &["gate", "record", "ci", "--failed"]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let _ = std::fs::remove_dir_all(&base);
}

/// FTR-002 R-7: the route the Releases page posts to records the result and the route that lists
/// them shows it.
#[test]
fn gates_route_records_what_the_page_posts() {
    let (base, work) = release_scratch("gate-route");
    let head = String::from_utf8_lossy(&git_in(&base, &work, &["rev-parse", "HEAD"]).stdout)
        .trim()
        .to_string();
    let where_ = run_in(&base, &work, &["where", "--json"]);
    let w: serde_json::Value = serde_json::from_slice(&where_.stdout).unwrap();
    let data_dir = std::path::PathBuf::from(w["data_dir"].as_str().unwrap());
    // Resolved on both sides: macOS reports /private/var for /var, Windows the long form of a
    // short name (DEF-062).
    let resolved =
        |p: &std::path::Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    assert!(
        resolved(&data_dir).starts_with(resolved(&base)),
        "the test's own board: {data_dir:?}"
    );
    let store = kanbanr_core::Store::new(data_dir);
    let post = serde_json::json!({
        "name": "ci", "commit": head, "passed": true, "by": "Ada L",
        "url": "https://runs.example/9", "note": "from the page"
    });
    let done = kanbanr_core::dispatch::dispatch(
        &store,
        "POST",
        "/projects/shop/gate-results",
        Some(&post),
    )
    .unwrap();
    let v: serde_json::Value = serde_json::from_str(&done).unwrap();
    assert_eq!(v["source"], "person", "{v}");
    let listed = kanbanr_core::dispatch::dispatch(
        &store,
        "GET",
        &format!("/projects/shop/gate-results?name=ci&commit={head}"),
        None,
    )
    .unwrap();
    let rows: serde_json::Value = serde_json::from_str(&listed).unwrap();
    assert_eq!(rows[0]["by"], "Ada L", "{rows}");
    assert_eq!(rows[0]["note"], "from the page", "{rows}");
    // Without a commit or a verdict the route says what is missing.
    let bad = serde_json::json!({"name": "ci", "by": "Ada L", "passed": true});
    let err =
        kanbanr_core::dispatch::dispatch(&store, "POST", "/projects/shop/gate-results", Some(&bad))
            .unwrap_err()
            .to_string();
    assert!(err.contains("commit"), "{err}");
    let _ = std::fs::remove_dir_all(&base);
}

/// FTR-021 R-3: the plan to a stage requiring `items_merged` names each item not merged and the
/// status it is at, and what to do.
#[test]
fn release_promote_plan_names_the_unmerged_items() {
    let (base, work) = release_scratch("merged-plan");
    let ok = |o: Output| {
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        String::from_utf8(o.stdout).unwrap()
    };
    let made = ok(run_in(
        &base,
        &work,
        &[
            "--json",
            "feature",
            "add",
            "--title",
            "Still going",
            "--milestone",
            "MS-001",
        ],
    ));
    let made: serde_json::Value = serde_json::from_str(&made).unwrap();
    let behind = made["code"].as_str().unwrap().to_string();
    ok(run_in(
        &base,
        &work,
        &["release", "plan", "v1.0.0", &behind],
    ));
    ok(run_in(
        &base,
        &work,
        &[
            "config",
            "release-stage",
            "candidate",
            "--requires",
            "items_merged",
            "--on-enter",
            "branch",
        ],
    ));
    let said = ok(run_in(
        &base,
        &work,
        &["release", "promote", "v1.0.0", "--plan"],
    ));
    assert!(said.contains("items_merged"), "{said}");
    assert!(said.contains(&format!("{behind} is at Planned")), "{said}");
    assert!(
        said.contains(&format!(
            "{behind} is at Planned: integrate it into release/v1.0.0 with \
             `kanbanr feature move {behind} \"Completed\"`"
        )),
        "{said}"
    );
    let _ = std::fs::remove_dir_all(&base);
}

/// FTR-021 R-6: `--requires items_merged` and `--after` are accepted, shown in `release stages`,
/// and a stage that is not an earlier one of the project is refused.
#[test]
fn release_stage_accepts_items_merged_and_after() {
    let (base, work) = release_scratch("merged-config");
    let ok = |o: Output| {
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        String::from_utf8(o.stdout).unwrap()
    };
    ok(run_in(
        &base,
        &work,
        &["config", "cadence", "--release-stages", "candidate,ci,tag"],
    ));
    ok(run_in(
        &base,
        &work,
        &[
            "config",
            "release-stage",
            "candidate",
            "--requires",
            "items_merged",
        ],
    ));
    ok(run_in(
        &base,
        &work,
        &["config", "release-stage", "tag", "--after", "ci"],
    ));
    let stages = ok(run_in(&base, &work, &["release", "stages"]));
    assert!(stages.contains("items_merged"), "{stages}");
    assert!(stages.contains("after ci"), "{stages}");
    let json: serde_json::Value =
        serde_json::from_str(&ok(run_in(&base, &work, &["--json", "release", "stages"]))).unwrap();
    assert_eq!(json[2]["after"], serde_json::json!(["ci"]));
    let o = run_in(
        &base,
        &work,
        &["config", "release-stage", "ci", "--after", "tag"],
    );
    assert!(!o.status.success());
    assert!(
        String::from_utf8_lossy(&o.stderr).contains("not an earlier stage"),
        "{}",
        String::from_utf8_lossy(&o.stderr)
    );
    let _ = std::fs::remove_dir_all(&base);
}

/// DEF-077 R-4: under the git model, `release stages` shows the `items_merged` kanbanr asks of the
/// stage that moves main as "(implied)", and `--json` carries it as `implied`.
#[test]
fn release_stages_show_the_implied_items_merged() {
    let (base, work) = release_scratch("implied-stages");
    // path-compare: ok, the L-41 guard: the scratch folder is built from the same unresolved temp_dir()
    assert!(base.starts_with(std::env::temp_dir()), "{}", base.display());
    let ok = |o: Output| {
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        String::from_utf8(o.stdout).unwrap()
    };
    // This board's shape: candidate asks nothing, main moves main, production tags.
    ok(run_in(
        &base,
        &work,
        &[
            "config",
            "cadence",
            "--git-model",
            "on",
            "--release-stages",
            "candidate,main,production",
        ],
    ));
    for args in [
        &["candidate", "--on-enter", "branch"][..],
        &[
            "main",
            "--requires",
            "items_finished",
            "--on-enter",
            "move_main",
        ][..],
        &["production", "--on-enter", "tag"][..],
    ] {
        let mut all = vec!["config", "release-stage"];
        all.extend_from_slice(args);
        ok(run_in(&base, &work, &all));
    }
    let stages = ok(run_in(&base, &work, &["release", "stages"]));
    let row = |name: &str| {
        stages
            .lines()
            .find(|l| l.starts_with(&format!("{name} ")))
            .unwrap_or_else(|| panic!("no {name} row: {stages}"))
            .to_string()
    };
    assert!(
        row("main").contains("items_finished, items_merged (implied)"),
        "{stages}"
    );
    assert!(!row("candidate").contains("items_merged"), "{stages}");
    assert!(!row("production").contains("items_merged"), "{stages}");
    let json: serde_json::Value =
        serde_json::from_str(&ok(run_in(&base, &work, &["--json", "release", "stages"]))).unwrap();
    assert_eq!(json[1]["implied"], serde_json::json!(["items_merged"]));
    assert!(json[0].get("implied").is_none(), "{json}");
    let _ = std::fs::remove_dir_all(&base);
}

/// FTR-020 R-2: `--has-ci on` sets the flag; on the untouched recommended stages the tag then
/// waits for CI, and `off` clears the flag.
#[test]
fn config_cadence_has_ci_sets_the_flag() {
    let (base, work) = release_scratch_with("has-ci", false);
    let json = |args: &[&str]| -> serde_json::Value {
        let o = run_in(&base, &work, args);
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        serde_json::from_slice(&o.stdout).unwrap()
    };
    let before = json(&["--json", "release", "stages"]);
    assert_eq!(
        before[2]["requires"],
        serde_json::json!(["main_at_release", "pushed"])
    );
    let c = json(&["--json", "config", "cadence", "--has-ci", "on"]);
    assert_eq!(c["cadence"]["has_ci"], true, "{c}");
    assert_eq!(c["cadence"]["commit_gates"], serde_json::json!(["ci"]));
    let after = json(&["--json", "release", "stages"]);
    assert_eq!(
        after[2]["requires"],
        serde_json::json!(["main_at_release", "pushed", "gate_passed"])
    );
    let c = json(&["--json", "config", "cadence", "--has-ci", "off"]);
    assert!(
        c["cadence"]["has_ci"].is_null() || c["cadence"]["has_ci"] == false,
        "{c}"
    );
    let _ = std::fs::remove_dir_all(&base);
}

/// DEF-056 R-1: `release add` says what the first release still needs, once, for Claude.
#[test]
fn release_add_says_what_the_first_release_still_needs() {
    let (base, work) = togaf_scratch("first-hints");
    // The test's own board, never the repository's.
    // path-compare: ok, the L-41 guard: the scratch folder is built from the same unresolved temp_dir()
    assert!(work.starts_with(std::env::temp_dir()));
    let ok = |args: &[&str]| -> Output {
        let o = run_in(&base, &work, args);
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        o
    };
    ok(&[
        "init",
        "shop",
        "--author",
        "A",
        "--email",
        "a@x",
        "--no-hooks",
    ]);
    ok(&[
        "config",
        "cadence",
        "--releases",
        "on",
        "--git-model",
        "off",
    ]);
    ok(&["config", "cadence", "--has-ci", "on"]);
    let out = String::from_utf8(ok(&["release", "add", "v0.1.0"]).stdout).unwrap();
    assert!(out.contains("added release v0.1.0"), "{out}");
    assert_eq!(out.matches("next, for the agent:").count(), 2, "{out}");
    // --json carries `next` and prints no lines of its own.
    ok(&["release", "remove", "v0.1.0"]);
    let o = ok(&["--json", "release", "add", "v0.1.0"]);
    let text = String::from_utf8(o.stdout).unwrap();
    assert!(!text.contains("next, for the agent:"), "{text}");
    let v: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(v["next"].as_array().map(Vec::len), Some(2), "{text}");
    // A later release has no hints, and once prepared nothing is said.
    ok(&["config", "release-prepare", "--changelog", "CHANGELOG.md"]);
    let out = String::from_utf8(ok(&["release", "add", "v0.2.0"]).stdout).unwrap();
    assert!(!out.contains("next, for the agent:"), "{out}");
    let _ = std::fs::remove_dir_all(&base);
}

/// FTR-020 R-1: turning releases on gives candidate, main and tag with their gates, and nothing
/// to warn about; an older board that names the four stages is told which two do nothing.
#[test]
fn releases_on_gives_candidate_main_and_tag() {
    let (base, work) = release_scratch_with("recommended", false);
    let o = run_in(&base, &work, &["--json", "release", "stages"]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let rows: serde_json::Value = serde_json::from_slice(&o.stdout).unwrap();
    let names: Vec<_> = rows
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["candidate", "main", "tag"]);
    assert_eq!(
        rows[0]["on_enter"],
        serde_json::json!(["branch", "prepare"])
    );
    assert_eq!(rows[1]["on_enter"], serde_json::json!(["move_main"]));
    assert_eq!(rows[2]["on_enter"], serde_json::json!(["tag"]));
    assert!(rows.as_array().unwrap().iter().all(|r| r["inert"] == false));
    let text = run_in(&base, &work, &["release", "stages"]);
    let text = String::from_utf8_lossy(&text.stdout);
    assert!(!text.contains("does nothing"), "{text}");
    let _ = std::fs::remove_dir_all(&base);
}

/// FTR-020 R-5: configuring a stage that asks and does nothing is accepted and says so on stderr;
/// `release stages` marks it.
#[test]
fn config_release_stage_warns_about_a_stage_that_does_nothing() {
    let (base, work) = release_scratch("inert");
    let o = run_in(
        &base,
        &work,
        &[
            "config",
            "release-stage",
            "test",
            "--purpose",
            "run the tests",
        ],
    );
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(
        err.contains("warning: release stage 'test' has no condition and no action"),
        "{err}"
    );
    assert!(
        err.contains("kanbanr config release-stage test --requires"),
        "{err}"
    );
    let out = String::from_utf8_lossy(&o.stdout);
    assert!(out.contains("does nothing"), "{out}");
    // Giving it an action clears the warning.
    let o = run_in(
        &base,
        &work,
        &["config", "release-stage", "test", "--requires", "pushed"],
    );
    assert!(o.status.success());
    assert!(
        !String::from_utf8_lossy(&o.stderr).contains("warning"),
        "{}",
        String::from_utf8_lossy(&o.stderr)
    );
    assert!(
        run_in(
            &base,
            &work,
            &["config", "release-stage", "test", "--clear"]
        )
        .status
        .success()
    );
    // And the cadence write that names stages with a stage doing nothing warns once.
    let o = run_in(
        &base,
        &work,
        &["config", "cadence", "--release-stages", "candidate,qa,tag"],
    );
    assert!(o.status.success());
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(err.contains("release stage 'qa'"), "{err}");
}

/// FTR-024 R-3: `open --check` reports a monitor that is down, opens nothing, and exits 0.
#[test]
fn open_check_reports_a_monitor_that_is_down() {
    let fx = ScopeFx::new("open-check");
    let mut c = Command::new(cli());
    c.args(["--json", "open", "--check"]).current_dir(&fx.work);
    fx.env(&mut c);
    c.env("KANBANR_SERVER_URL", "http://127.0.0.1:9");
    let o = c.output().expect("run kanbanr CLI");
    assert!(o.status.success(), "{o:?}");
    let v: serde_json::Value = serde_json::from_slice(&o.stdout).unwrap();
    assert_eq!(v["up"], false, "{v}");
    assert_eq!(v["writes"], false, "{v}");
    assert_eq!(v["review"], "http://127.0.0.1:9/p/shop/review", "{v}");
    assert_eq!(v["releases"], "http://127.0.0.1:9/p/shop/releases", "{v}");
}

/// DEF-065 R-4: a `git commit` in a scratch repository under the temporary folder is not judged by
/// the session's board and branch, whether the hook reports the scratch folder as its working
/// directory or the command `cd`s there; the same commit in the project's checkout still is.
#[test]
fn the_git_guard_leaves_a_scratch_repository_under_temp_alone() {
    let fx = ScopeFx::new("scratch-guard");
    let scratch =
        std::env::temp_dir().join(format!("kanbanr-scratch-guard-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&scratch);
    std::fs::create_dir_all(&scratch).unwrap();
    fx.ok_git(&scratch, &["init", "-q", "-b", "main"]);
    fx.ok_git(
        &scratch,
        &[
            "commit",
            "-q",
            "--allow-empty",
            "--no-verify",
            "-m",
            "initial",
        ],
    );
    // The hook runs in the project's checkout; the payload names where the command runs.
    let guard = |payload_cwd: &Path, command: &str| -> String {
        let mut c = Command::new(cli());
        c.args(["git", "guard"]).current_dir(&fx.work);
        fx.env(&mut c);
        c.stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped());
        let mut child = c.spawn().unwrap();
        use std::io::Write as _;
        child
            .stdin
            .take()
            .unwrap()
            .write_all(
                serde_json::json!({"tool_input": {"command": command}, "cwd": payload_cwd})
                    .to_string()
                    .as_bytes(),
            )
            .unwrap();
        String::from_utf8(child.wait_with_output().unwrap().stdout).unwrap()
    };
    let commit = "git commit -q -m \"timing run\"";
    // The rule is live in the project's checkout: no reference, refused.
    assert!(guard(&fx.work, commit).contains("\"deny\""), "control");
    // A scratch repository is not this board's: left alone either way it is reached.
    assert_eq!(
        guard(&scratch, commit),
        "",
        "payload cwd in the scratch repository"
    );
    assert_eq!(
        guard(&fx.work, &format!("cd {} && {commit}", scratch.display())),
        "",
        "cd into the scratch repository"
    );
    let _ = std::fs::remove_dir_all(&scratch);
}

/// FTR-024 R-4: the guard refuses Claude recording a verdict in a folder that keeps a board, and
/// names the page where the person decides; a command that is not a verdict passes.
#[test]
fn the_git_guard_refuses_claude_recording_a_verdict() {
    let fx = ScopeFx::new("verdict-guard");
    let out = fx.guard(&fx.work, "kanbanr approve FEAT-001 --rev abc");
    assert!(out.contains("\"deny\""), "{out}");
    assert!(out.contains("/p/shop/review"), "{out}");
    let out = fx.guard(&fx.work, "kanbanr release cut v1");
    assert!(out.contains("/p/shop/releases"), "{out}");
    assert_eq!(fx.guard(&fx.work, "kanbanr review --pending"), "");
    assert_eq!(fx.guard(&fx.work, "kanbanr release promote v1 --plan"), "");
}

/// FTR-002 R-8: recording a gate result is a verdict, so the guard refuses it from Claude and
/// names the Releases page.
#[test]
fn the_guard_refuses_gate_record_from_claude() {
    let fx = ScopeFx::new("gate-record-guard");
    let out = fx.guard(&fx.work, "kanbanr gate record v1 smoke --result pass");
    assert!(out.contains("\"deny\""), "{out}");
    assert!(out.contains("/p/shop/releases"), "{out}");
    assert_eq!(fx.guard(&fx.work, "kanbanr gate record --help"), "");
}

/// FTR-026 R-7: confirming a stage after the tag and starting a patch from a red tag are verdicts
/// the guard refuses from Claude; the tag-gate setting is configuration and passes.
#[test]
fn the_guard_refuses_release_confirmation_from_claude() {
    let fx = ScopeFx::new("release-confirm-guard");
    let out = fx.guard(&fx.work, "kanbanr release promote v1 live");
    assert!(out.contains("\"deny\""), "{out}");
    assert!(out.contains("/p/shop/releases"), "{out}");
    let out = fx.guard(
        &fx.work,
        "kanbanr release add v1.0.1 --patch-of v1.0.0 --from-failed-tag",
    );
    assert!(out.contains("\"deny\""), "{out}");
    assert!(out.contains("/p/shop/releases"), "{out}");
    assert_eq!(
        fx.guard(&fx.work, "kanbanr release add v1.0.1 --patch-of v1.0.0"),
        ""
    );
    assert_eq!(fx.guard(&fx.work, "kanbanr config tag-gate ci"), "");
}

/// DEF-021 R-6: `doctor` warns about the current stage only, and prints what later stages will ask
/// as counts after the warnings, naming `kanbanr check`.
#[test]
fn doctor_prints_what_later_stages_ask_apart_from_warnings() {
    let (base, work) = togaf_scratch("doctor-ahead");
    let ok = |o: Output| {
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        o
    };
    ok(run_in(
        &base,
        &work,
        &[
            "init",
            "shop",
            "--author",
            "A",
            "--email",
            "a@x",
            "--no-hooks",
        ],
    ));
    ok(run_in(
        &base,
        &work,
        &["config", "workflow", "--preset", "togaf"],
    ));
    let charter = base.join("charter.yaml");
    std::fs::write(
        &charter,
        "purpose: p\ngoals:\n  - statement: g\n    measure: m\n",
    )
    .unwrap();
    ok(run_in(
        &base,
        &work,
        &["charter", "set", "--file", charter.to_str().unwrap()],
    ));
    ok(run_in(
        &base,
        &work,
        &["milestone", "add", "--name", "M", "--code", "MS-001"],
    ));
    ok(run_in(
        &base,
        &work,
        &["feature", "add", "--title", "Cart", "--milestone", "MS-001"],
    ));
    let def = base.join("def.yaml");
    std::fs::write(&def, "statement: Keep a cart\ngoals: [G-1]\n").unwrap();
    ok(run_in(
        &base,
        &work,
        &[
            "feature",
            "define",
            "FEAT-001",
            "--file",
            def.to_str().unwrap(),
        ],
    ));
    let out = ok(run_in(&base, &work, &["doctor"]));
    let said = String::from_utf8_lossy(&out.stdout);
    assert!(!said.contains("MISSING"), "{said}");
    assert!(said.contains("Later stages will ask"), "{said}");
    assert!(said.contains("Business Arch"), "{said}");
    assert!(said.contains("kanbanr check"), "{said}");
    let _ = std::fs::remove_dir_all(&base);
}

/// FTR-018 R-6, R-7: one approval carries an item through the phases while its definition grows;
/// the design review, asked for by the build stage's gate, reviews everything added, and the
/// approval then reads current. The approvals log holds the one `approved` entry.
#[test]
fn togaf_item_reaches_implementation_with_one_approval() {
    let (base, work) = togaf_scratch("one-approval");
    togaf_board(&base, &work);
    let ok = |args: &[&str]| -> String {
        let o = run_in(&base, &work, args);
        assert!(
            o.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&o.stderr)
        );
        String::from_utf8_lossy(&o.stdout).to_string()
    };
    // The build stage asks for approval and a design review.
    let process = base.join("process2.yaml");
    std::fs::write(
        &process,
        r#"statuses: [Vision, Business Arch, System Design, Implementation, Migration, Operations]
default_state: Vision
displayed_states: [Vision, Business Arch, System Design, Implementation, Migration, Operations]
terminal_states: [Operations]
transitions:
  Vision: [Business Arch]
  Business Arch: [System Design, Vision]
  System Design: [Implementation, Business Arch]
  Implementation: [Migration, System Design]
  Migration: [Operations, Implementation]
  Operations: [Migration]
gates:
  Business Arch:
    requires: [definition, approved]
  System Design:
    requires: [approved]
  Implementation:
    roles: [build]
    requires: [approved]
    signoffs: [design-review]
    on_enter: [branch]
"#,
    )
    .unwrap();
    ok(&[
        "config",
        "workflow",
        "--from-file",
        process.to_str().unwrap(),
    ]);
    let grow = |yaml: &str| {
        let def = base.join("grown.yaml");
        std::fs::write(&def, yaml).unwrap();
        ok(&[
            "feature",
            "define",
            "FEAT-001",
            "--file",
            def.to_str().unwrap(),
        ]);
    };

    // The definition grows through each phase; the approval from Vision stands.
    grow("statement: Keep a cart\nzachman:\n  who: shoppers\n  what: a cart\n  why: to buy\n");
    ok(&["move", "FEAT-001", "Business Arch"]);
    grow(concat!(
        "statement: Keep a cart\n",
        "zachman:\n  who: shoppers\n  what: a cart\n  why: to buy\n  how: server side\n  where: api\n",
    ));
    ok(&["move", "FEAT-001", "System Design"]);

    // Implementation is a build stage: the move is refused until the design review is given.
    let refused = run_in(&base, &work, &["move", "FEAT-001", "Implementation"]);
    assert!(!refused.status.success());
    let why = String::from_utf8_lossy(&refused.stderr);
    assert!(why.contains("design-review"), "{why}");
    ok(&["signoff", "FEAT-001", "design-review"]);
    ok(&["move", "FEAT-001", "Implementation"]);

    let shown = ok(&["feature", "show", "FEAT-001"]);
    assert!(
        shown.contains("Approved") || shown.contains("approved"),
        "{shown}"
    );
    assert!(!shown.to_lowercase().contains("lapsed"), "{shown}");
    let log = ok(&["feature", "show", "FEAT-001", "--json"]);
    let v: serde_json::Value = serde_json::from_str(&log).unwrap();
    let approvals = v["definition"]["approvals"].as_array().unwrap();
    assert_eq!(
        approvals
            .iter()
            .filter(|a| a["verdict"] == "approved")
            .count(),
        1,
        "{approvals:?}"
    );
    let _ = std::fs::remove_dir_all(&base);
}

/// Implementation once it says why it exists and how it is verified, and is refused a stage off its
/// path, with the path in the message.
#[test]
fn a_chore_moves_straight_from_vision_to_implementation() {
    let (base, work) = togaf_scratch("chore-path");
    togaf_board(&base, &work);
    let ok = |o: Output| {
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        o
    };
    let process = base.join("paths.yaml");
    std::fs::write(
        &process,
        r#"statuses: [Vision, Business Arch, System Design, Implementation, Migration, Operations]
default_state: Vision
displayed_states: [Vision, Business Arch, System Design, Implementation, Migration, Operations]
terminal_states: [Operations]
transitions:
  Vision: [Business Arch]
  Business Arch: [System Design, Vision]
  System Design: [Implementation, Business Arch]
  Implementation: [Migration, System Design]
  Migration: [Operations, Implementation]
  Operations: [Migration]
gates:
  Implementation:
    requires: [approved]
paths:
  chore:
    stages: [Vision, Implementation, Migration, Operations]
    requires: [statement, goals, requirements]
"#,
    )
    .unwrap();
    ok(run_in(
        &base,
        &work,
        &[
            "config",
            "workflow",
            "--from-file",
            process.to_str().unwrap(),
        ],
    ));
    for title in ["Pin the CI image", "Bump the lint"] {
        ok(run_in(
            &base,
            &work,
            &[
                "feature",
                "add",
                "--title",
                title,
                "--milestone",
                "MS-001",
                "--kind",
                "chore",
            ],
        ));
    }
    // Asked why it exists and how it is verified before its first move.
    let bare = run_in(&base, &work, &["move", "FEAT-002", "Implementation"]);
    assert!(!bare.status.success());
    let why = String::from_utf8_lossy(&bare.stderr);
    assert!(why.contains("definition"), "{why}");

    let def = base.join("chore.yaml");
    std::fs::write(
        &def,
        "statement: Pin the CI image\ngoals: [G-1]\nrequirements:\n  - kind: functional\n    \
         text: \"THE SYSTEM SHALL pin the image.\"\n    tests:\n      - name: ci::pinned\n        \
         state: planned\n",
    )
    .unwrap();
    ok(run_in(
        &base,
        &work,
        &[
            "feature",
            "define",
            "FEAT-002",
            "--file",
            def.to_str().unwrap(),
        ],
    ));
    ok(run_in(&base, &work, &["approve", "FEAT-002"]));
    ok(run_in(
        &base,
        &work,
        &["move", "FEAT-002", "Implementation"],
    ));

    // The other chore may not enter a stage off its path.
    let off = run_in(&base, &work, &["move", "FEAT-003", "Business Arch"]);
    assert!(!off.status.success());
    let why = String::from_utf8_lossy(&off.stderr);
    assert!(why.contains("its path is Vision"), "{why}");
    let _ = std::fs::remove_dir_all(&base);
}

/// DEF-028 R-4: the CLI names the origin of a verdict itself: `terminal` outside a Claude Code
/// session, `conversation` inside one (`CLAUDECODE` set).
#[test]
fn a_verdict_from_a_terminal_and_one_inside_a_claude_session_differ_in_origin() {
    let (base, work) = togaf_scratch("def028-origin");
    togaf_board(&base, &work);
    let signoff = |name: &str, claudecode: Option<&str>| -> Output {
        let mut c = Command::new(cli());
        c.args(["signoff", "FEAT-001", name])
            .current_dir(&work)
            .env("HOME", base.join("home"))
            .env_remove("CLAUDE_CONFIG_DIR")
            .env_remove("KANBANR_DATA_DIR")
            .env_remove("KANBANR_PROJECT")
            .env_remove("KANBANR_PROCESSES_DIR")
            .env_remove("CLAUDECODE")
            .stdin(std::process::Stdio::null());
        if let Some(v) = claudecode {
            c.env("CLAUDECODE", v);
        }
        c.output().unwrap()
    };
    let ok = |o: Output| assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    ok(signoff("from-terminal", None));
    // Inside a Claude session the verdict is refused by core itself now, hook or none (FTR-028
    // T3): this case used to expect it recorded with origin `conversation`.
    let refused = signoff("from-session", Some("1"));
    assert!(
        !refused.status.success(),
        "a session's sign-off was recorded"
    );
    // An empty variable is not a session.
    ok(signoff("from-empty", Some("")));
    let shown = run_in(&base, &work, &["feature", "show", "FEAT-001", "--json"]);
    let v: serde_json::Value = serde_json::from_slice(&shown.stdout).unwrap();
    let def = &v["definition"];
    let origin_of = |id: &str| {
        def["signoffs"]
            .as_array()
            .unwrap()
            .iter()
            .find(|s| s["id"] == id)
            .map(|s| s["origin"].as_str().unwrap_or("").to_string())
            .unwrap()
    };
    assert_eq!(origin_of("from-terminal"), "terminal");
    assert_eq!(origin_of("from-empty"), "terminal");
    assert!(
        def["signoffs"]
            .as_array()
            .unwrap()
            .iter()
            .all(|s| s["id"] != "from-session"),
        "{def}"
    );
    // The approval the board was set up with came from a command here: a terminal.
    assert_eq!(def["approvals"][0]["origin"], "terminal");
    // And the text view says so.
    let text = run_in(&base, &work, &["feature", "show", "FEAT-001"]);
    let text = String::from_utf8_lossy(&text.stdout);
    assert!(text.contains("via the terminal"), "{text}");
}

/// FTR-028 R-1: a verdict command run inside a Claude session, with no hook installed, is refused
/// by kanbanr itself and leaves nothing on the board: core's write recipe decides, not the hook.
#[test]
fn a_verdict_from_a_claude_session_is_refused_by_core() {
    let (base, work) = togaf_scratch("ftr028-core-refuses");
    let ok = |o: Output| {
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    };
    togaf_board(&base, &work);
    ok(run_in(
        &base,
        &work,
        &[
            "feature",
            "add",
            "--title",
            "Wishlist",
            "--milestone",
            "MS-001",
        ],
    ));
    let def = base.join("def2.yaml");
    std::fs::write(&def, "statement: Keep a wishlist\n").unwrap();
    ok(run_in(
        &base,
        &work,
        &[
            "feature",
            "define",
            "FEAT-002",
            "--file",
            def.to_str().unwrap(),
        ],
    ));
    let data = base.join("code").join("shop.kanbanr");
    let head = || {
        let out = Command::new("git")
            .args(["rev-parse", "HEAD"])
            .current_dir(&data)
            .output()
            .unwrap();
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    };
    let in_session = |args: &[&str]| {
        Command::new(cli())
            .args(args)
            .current_dir(&work)
            .env("HOME", base.join("home"))
            .env_remove("CLAUDE_CONFIG_DIR")
            .env_remove("KANBANR_DATA_DIR")
            .env_remove("KANBANR_PROJECT")
            .env_remove("KANBANR_PROCESSES_DIR")
            .env("CLAUDECODE", "1")
            .stdin(std::process::Stdio::null())
            .output()
            .unwrap()
    };
    let before = head();
    for args in [
        &["approve", "FEAT-002"][..],
        &["signoff", "FEAT-001", "from-session"][..],
    ] {
        let o = in_session(args);
        assert!(!o.status.success(), "{args:?} was recorded");
        let err = String::from_utf8_lossy(&o.stderr);
        assert!(err.contains("the person's"), "{args:?}: {err}");
    }
    assert_eq!(head(), before, "a refused verdict made a commit");
    let shown = run_in(&base, &work, &["feature", "show", "FEAT-002", "--json"]);
    let v: serde_json::Value = serde_json::from_slice(&shown.stdout).unwrap();
    assert!(
        v["definition"]["approvals"]
            .as_array()
            .is_none_or(|a| a.is_empty()),
        "{v}"
    );
    // The same command from the person's terminal is recorded.
    ok(run_in(&base, &work, &["approve", "FEAT-002"]));
    assert_ne!(head(), before);
}

/// DEF-028 R-7: a click on the monitor and then the same verdict as a command records one approval,
/// makes one commit, and the command says who recorded it first and from where.
#[test]
fn a_monitor_click_then_a_command_records_one_approval() {
    use kanbanr_core::{Origin, Store, agentscope::ProcessScope, eventing, git::PushPolicy, write};
    let (base, work) = togaf_scratch("def028-double");
    let ok = |o: Output| {
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    };
    togaf_board(&base, &work);
    ok(run_in(
        &base,
        &work,
        &[
            "feature",
            "add",
            "--title",
            "Wishlist",
            "--milestone",
            "MS-001",
        ],
    ));
    let def = base.join("def2.yaml");
    std::fs::write(&def, "statement: Keep a wishlist\n").unwrap();
    ok(run_in(
        &base,
        &work,
        &[
            "feature",
            "define",
            "FEAT-002",
            "--file",
            def.to_str().unwrap(),
        ],
    ));
    let data = base.join("code").join("shop.kanbanr");
    let store = Store::new(data.clone());
    // The monitor's server takes the click.
    write::apply_as(
        &store,
        &data,
        PushPolicy::Off,
        "POST",
        "/projects/shop/features/FEAT-002/approve",
        Some(&serde_json::json!({"by": "A", "origin": "terminal"})),
        None,
        &eventing::NullSender,
        &ProcessScope::Unscoped,
        Origin::Monitor,
    )
    .unwrap();
    let commits = || {
        let out = Command::new("git")
            .args(["rev-list", "--count", "HEAD"])
            .current_dir(&data)
            .output()
            .unwrap();
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    };
    let before = commits();
    // Then the same answer, recorded by a command.
    let again = run_in(&base, &work, &["approve", "FEAT-002"]);
    assert!(
        again.status.success(),
        "{}",
        String::from_utf8_lossy(&again.stderr)
    );
    let said = String::from_utf8_lossy(&again.stdout);
    assert!(
        said.contains("already approved by A")
            && said.contains("from the monitor")
            && said.contains("nothing recorded"),
        "{said}"
    );
    assert_eq!(commits(), before, "a repeat made a commit");
    let shown = run_in(&base, &work, &["feature", "show", "FEAT-002", "--json"]);
    let v: serde_json::Value = serde_json::from_slice(&shown.stdout).unwrap();
    let events = v["definition"]["approvals"].as_array().unwrap();
    assert_eq!(events.len(), 1, "{events:?}");
    assert_eq!(events[0]["origin"], "monitor");
}

/// DEF-018 R-1: `sprint unplan` takes one item out of its sprint and says so.
#[test]
fn sprint_unplan_removes_one_item_and_says_so() {
    let (base, work) = togaf_scratch("def018-unplan");
    git_model_board(&base, &work, true, false);
    let ok = |o: Output| {
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        String::from_utf8(o.stdout).unwrap()
    };
    ok(run_in(
        &base,
        &work,
        &["sprint", "add", "--start", "2026-10-05"],
    ));
    ok(run_in(&base, &work, &["sprint", "start", "SP-001"]));
    ok(run_in(
        &base,
        &work,
        &["sprint", "plan", "SP-001", "FEAT-001"],
    ));
    let out = ok(run_in(&base, &work, &["sprint", "unplan", "FEAT-001"]));
    assert!(out.contains("removed FEAT-001 from SP-001"), "{out}");
    let shown = ok(run_in(&base, &work, &["sprint", "show", "SP-001"]));
    assert!(!shown.contains("FEAT-001"), "{shown}");
}

/// DEF-018 R-5: a batch that sets `sprint` is refused, not reported applied; `sprint unplan` is
/// the way out.
#[test]
fn batch_feature_edit_with_a_sprint_is_refused_not_applied() {
    let (base, work) = togaf_scratch("def018-batch");
    git_model_board(&base, &work, true, false);
    let ok = |o: Output| {
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        String::from_utf8(o.stdout).unwrap()
    };
    ok(run_in(
        &base,
        &work,
        &["sprint", "add", "--start", "2026-10-05"],
    ));
    ok(run_in(&base, &work, &["sprint", "start", "SP-001"]));
    ok(run_in(
        &base,
        &work,
        &["sprint", "plan", "SP-001", "FEAT-001"],
    ));
    let file = base.join("bundle.json");
    std::fs::write(
        &file,
        r#"{"operations":[{"op":"feature.edit","code":"FEAT-001","sprint":""}]}"#,
    )
    .unwrap();
    let refused = run_in(&base, &work, &["batch", "--file", file.to_str().unwrap()]);
    assert!(!refused.status.success());
    let err = String::from_utf8_lossy(&refused.stderr).to_string();
    assert!(
        err.contains("unknown field") && err.contains("sprint"),
        "{err}"
    );
    let shown = ok(run_in(&base, &work, &["sprint", "show", "SP-001"]));
    assert!(shown.contains("FEAT-001"), "{shown}");
    ok(run_in(&base, &work, &["sprint", "unplan", "FEAT-001"]));
    let shown = ok(run_in(&base, &work, &["sprint", "show", "SP-001"]));
    assert!(!shown.contains("FEAT-001"), "{shown}");
}

/// FTR-034 R-1: `kanbanr prepare gate` in a Claude Code session keeps a prepared result marked as
/// Claude's, naming the run; `prepare list` shows it waiting; no gate result is recorded.
#[test]
fn prepare_gate_records_a_prepared_result_and_list_shows_it() {
    let (base, work) = release_scratch("prepare-gate");
    let head = String::from_utf8_lossy(&git_in(&base, &work, &["rev-parse", "HEAD"]).stdout)
        .trim()
        .to_string();
    let as_claude = |args: &[&str]| {
        Command::new(cli())
            .args(args)
            .current_dir(&work)
            .env("HOME", base.join("home"))
            .env_remove("CLAUDE_CONFIG_DIR")
            .env_remove("KANBANR_DATA_DIR")
            .env_remove("KANBANR_PROJECT")
            .env_remove("KANBANR_PROCESSES_DIR")
            .env("CLAUDECODE", "1")
            .stdin(std::process::Stdio::null())
            .output()
            .expect("run kanbanr CLI")
    };
    let o = as_claude(&[
        "prepare",
        "gate",
        "ci",
        "--passed",
        "--url",
        "https://ci.example/run/4512",
        "--note",
        "all 412 tests passed",
        "--source",
        &format!("release tip=commit:{head}"),
    ]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let said = String::from_utf8_lossy(&o.stdout);
    assert!(
        said.contains("prepared gate ci passed on") && said.contains("/p/shop/releases"),
        "{said}"
    );
    let list = as_claude(&["--json", "prepare", "list"]);
    assert!(
        list.status.success(),
        "{}",
        String::from_utf8_lossy(&list.stderr)
    );
    let v: serde_json::Value = serde_json::from_slice(&list.stdout).unwrap();
    let rows = v.as_array().unwrap();
    assert_eq!(rows.len(), 1, "{v}");
    let r = &rows[0];
    assert_eq!(r["kind"], "gate-result", "{v}");
    assert_eq!(r["state"], "open", "{v}");
    assert_eq!(r["by"], "Claude", "{v}");
    assert_eq!(r["origin"], "conversation", "{v}");
    assert_eq!(r["subject"]["commit"], head, "{v}");
    assert_eq!(r["fields"]["passed"], true, "{v}");
    let urls: Vec<&str> = r["sources"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|s| s["url"].as_str())
        .collect();
    assert!(urls.contains(&"https://ci.example/run/4512"), "{v}");
    assert!(
        r["command"]
            .as_str()
            .unwrap()
            .starts_with("kanbanr gate record ci --passed"),
        "{v}"
    );
    // Preparing is not the verdict.
    let gates = run_in(&base, &work, &["--json", "gate", "list"]);
    let g: serde_json::Value = serde_json::from_slice(&gates.stdout).unwrap();
    assert_eq!(g.as_array().unwrap().len(), 0, "{g}");
    // A source that is not a link or a board reference is refused.
    let bad = as_claude(&[
        "prepare",
        "gate",
        "ci",
        "--failed",
        "--source",
        "x=javascript:1",
    ]);
    assert!(!bad.status.success());
    let _ = std::fs::remove_dir_all(&base);
}

/// DEF-113 R-6: `kanbanr prepare test --retired` needs a note and is refused for both outcome flags
/// at parse; for an item of a shipped release it prepares a record that `prepare list` shows, with
/// no terminal command; for an item that has not shipped the core refuses it in its own words.
#[test]
fn prepare_test_retired_needs_a_note_and_a_shipped_release() {
    let (base, work) = release_scratch("prepare-retired");
    // The board is the test's own, under the temporary folder (L-41).
    // path-compare: ok, the L-41 guard: the scratch folder is built from the same unresolved temp_dir()
    assert!(base.starts_with(std::env::temp_dir()));
    let ok = |o: Output| {
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        o
    };
    let as_claude = |args: &[&str]| {
        Command::new(cli())
            .args(args)
            .current_dir(&work)
            .env("HOME", base.join("home"))
            .env_remove("CLAUDE_CONFIG_DIR")
            .env_remove("KANBANR_DATA_DIR")
            .env_remove("KANBANR_PROJECT")
            .env_remove("KANBANR_PROCESSES_DIR")
            .env("CLAUDECODE", "1")
            .stdin(std::process::Stdio::null())
            .output()
            .expect("run kanbanr CLI")
    };
    // `release_scratch` plans one finished item into v1.0.0; a second release holds another.
    ok(run_in(&base, &work, &["release", "add", "v2.0.0"]));
    let shipped = "FEAT-001";
    let unshipped = plan_finished_item(&base, &work, "v2.0.0");
    for (code, test) in [
        (shipped, "manual: the cart looks right"),
        (unshipped.as_str(), "manual: the till looks right"),
    ] {
        let file = base.join(format!("{code}.yaml"));
        std::fs::write(
            &file,
            format!(
                "statement: Keep a cart\nrequirements:\n- id: R-1\n  text: THE SYSTEM SHALL keep it.\n  \
                 tests:\n  - name: '{test}'\n    kind: manual\n"
            ),
        )
        .unwrap();
        ok(run_in(
            &base,
            &work,
            &["feature", "define", code, "--file", file.to_str().unwrap()],
        ));
    }
    // v1.0.0 ships: the board's own releases file, in the scratch folder.
    let releases = base.join("code/shop.kanbanr/projects/shop/releases.yaml");
    let mut all: Vec<kanbanr_core::releases::Release> =
        kanbanr_core::yaml::from_str(&std::fs::read_to_string(&releases).unwrap()).unwrap();
    for r in &mut all {
        if r.version == "v1.0.0" {
            r.state = kanbanr_core::releases::ReleaseState::Shipped;
        }
    }
    std::fs::write(&releases, kanbanr_core::yaml::to_string(&all).unwrap()).unwrap();

    let name = "manual: the cart looks right";
    let src = ["--source", "conversation 17 Nov: retire it"];
    // Parse: a note is required; neither outcome flag goes with it.
    let no_note = as_claude(
        &[
            &["prepare", "test", shipped, "R-1", name, "--retired"][..],
            &src,
        ]
        .concat(),
    );
    assert!(!no_note.status.success());
    assert!(
        String::from_utf8_lossy(&no_note.stderr).contains("--note"),
        "{}",
        String::from_utf8_lossy(&no_note.stderr)
    );
    for flag in ["--passed", "--failed"] {
        let both = as_claude(
            &[
                &[
                    "prepare",
                    "test",
                    shipped,
                    "R-1",
                    name,
                    "--retired",
                    "--note",
                    "n",
                    flag,
                ][..],
                &src,
            ]
            .concat(),
        );
        assert!(!both.status.success(), "{flag}");
    }
    // A shipped release's item: prepared, listed, no terminal command.
    let o = as_claude(
        &[
            &[
                "prepare",
                "test",
                shipped,
                "R-1",
                name,
                "--retired",
                "--note",
                "shipped in v1.0.0; not judged",
            ][..],
            &src,
        ]
        .concat(),
    );
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let said = String::from_utf8_lossy(&o.stdout);
    assert!(
        said.contains(&format!("the retirement of {shipped} R-1")),
        "{said}"
    );
    let list = as_claude(&["--json", "prepare", "list"]);
    let v: serde_json::Value = serde_json::from_slice(&list.stdout).unwrap();
    let rows = v.as_array().unwrap();
    assert_eq!(rows.len(), 1, "{v}");
    assert_eq!(rows[0]["fields"]["state"], "retired", "{v}");
    assert_eq!(
        rows[0]["fields"]["note"], "shipped in v1.0.0; not judged",
        "{v}"
    );
    assert_eq!(rows[0]["command"], "", "{v}");
    // An item that has not shipped is refused with the core's sentence.
    let refused = as_claude(
        &[
            &[
                "prepare",
                "test",
                &unshipped,
                "R-1",
                "manual: the till looks right",
                "--retired",
                "--note",
                "n",
            ][..],
            &src,
        ]
        .concat(),
    );
    assert!(!refused.status.success());
    let err = String::from_utf8_lossy(&refused.stderr);
    assert!(err.contains("which has not shipped"), "{err}");
    let _ = std::fs::remove_dir_all(&base);
}

/// DEF-095 R-1, R-4: `kanbanr prepare gate` for a gate no release stage asks for warns on stderr,
/// naming the stages, and still records the result and exits 0.
#[test]
fn prepare_gate_warns_when_no_stage_asks_for_it() {
    let (base, work) = release_scratch("prepare-gate-warns");
    // The board is the test's own, under the temporary folder (L-41).
    assert!(
        work.canonicalize()
            .unwrap()
            .starts_with(std::env::temp_dir().canonicalize().unwrap())
    );
    let head = String::from_utf8_lossy(&git_in(&base, &work, &["rev-parse", "HEAD"]).stdout)
        .trim()
        .to_string();
    let o = Command::new(cli())
        .args([
            "prepare",
            "gate",
            "local",
            "--passed",
            "--commit",
            &head,
            "--source",
            "make ci on the release tip",
        ])
        .current_dir(&work)
        .env("HOME", base.join("home"))
        .env_remove("CLAUDE_CONFIG_DIR")
        .env_remove("KANBANR_DATA_DIR")
        .env_remove("KANBANR_PROJECT")
        .env_remove("KANBANR_PROCESSES_DIR")
        .env("CLAUDECODE", "1")
        .stdin(std::process::Stdio::null())
        .output()
        .expect("run kanbanr CLI");
    let err = String::from_utf8_lossy(&o.stderr).to_string();
    assert!(o.status.success(), "{err}");
    assert!(
        err.contains("warning: no release stage asks for gate local ("),
        "{err}"
    );
    assert!(err.contains("Prepared, not required"), "{err}");
    let said = String::from_utf8_lossy(&o.stdout);
    assert!(said.contains("prepared gate local passed on"), "{said}");
    // The record is written all the same.
    let list = run_in(&base, &work, &["--json", "prepare", "list"]);
    let v: serde_json::Value = serde_json::from_slice(&list.stdout).unwrap();
    assert_eq!(v.as_array().unwrap().len(), 1, "{v}");
    assert_eq!(v[0]["subject"]["gate"], "local", "{v}");
    let _ = std::fs::remove_dir_all(&base);
}

/// FTR-055 R-1, R-3: `prepare gate`, `ratify`, `signoff` and `promotion` take `--batch`, and each
/// record carries it; a batch name with whitespace is refused; `prepare text` takes no batch.
#[test]
fn every_prepare_command_takes_a_batch() {
    let (base, work) = release_scratch_with("ftr055-batch", false);
    assert_board_is_scratch(&base, &work);
    let ok = |o: Output| {
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        o
    };
    let head = String::from_utf8_lossy(&git_in(&base, &work, &["rev-parse", "HEAD"]).stdout)
        .trim()
        .to_string();
    // A stage after the tag, so a promotion is a confirmation that can be prepared.
    ok(run_in(
        &base,
        &work,
        &[
            "config",
            "cadence",
            "--release-stages",
            "candidate,main,tag,test",
        ],
    ));
    for (stage, act) in [("main", "move_main"), ("tag", "tag"), ("test", "")] {
        ok(run_in(
            &base,
            &work,
            &["config", "release-stage", stage, "--on-enter", act],
        ));
    }
    for stage in ["candidate", "main", "tag"] {
        ok(run_in(
            &base,
            &work,
            &["release", "promote", "v1.0.0", stage],
        ));
    }
    // An item Claude moved past its gate with an override: a bypass to ratify. The gates hold
    // once the charter is set.
    let charter = base.join("charter.yaml");
    std::fs::write(
        &charter,
        "purpose: p\ngoals:\n  - statement: g\n    measure: m\n",
    )
    .unwrap();
    ok(run_in(
        &base,
        &work,
        &["charter", "set", "--file", charter.to_str().unwrap()],
    ));
    let made = ok(run_in(
        &base,
        &work,
        &[
            "--json",
            "feature",
            "add",
            "--title",
            "Till",
            "--milestone",
            "MS-001",
        ],
    ));
    let made: serde_json::Value = serde_json::from_slice(&made.stdout).unwrap();
    let code = made["code"].as_str().unwrap().to_string();
    let def = base.join("def.yaml");
    std::fs::write(&def, "statement: Take the money\n").unwrap();
    ok(run_in(
        &base,
        &work,
        &["feature", "define", &code, "--file", def.to_str().unwrap()],
    ));
    ok(in_session(
        &base,
        &work,
        &["move", &code, "In Progress", "--override", "outage"],
    ));
    let gate = ok(in_session(
        &base,
        &work,
        &[
            "prepare", "gate", "ci", "--passed", "--commit", &head, "--source", "the run",
            "--batch", "wave-1",
        ],
    ));
    let said = String::from_utf8_lossy(&gate.stdout);
    assert!(said.contains(" in batch wave-1"), "{said}");
    ok(in_session(
        &base,
        &work,
        &[
            "prepare", "ratify", &code, "--reason", "r", "--source", "s", "--batch", "wave-1",
        ],
    ));
    ok(in_session(
        &base,
        &work,
        &[
            "prepare",
            "signoff",
            &code,
            "docs-folded",
            "--note",
            "n",
            "--source",
            "s",
            "--batch",
            "wave-1",
        ],
    ));
    ok(in_session(
        &base,
        &work,
        &[
            "prepare",
            "promotion",
            "v1.0.0",
            "--checked",
            "c",
            "--source",
            "s",
            "--batch",
            "wave-1",
        ],
    ));
    let list = ok(in_session(&base, &work, &["--json", "prepare", "list"]));
    let v: serde_json::Value = serde_json::from_slice(&list.stdout).unwrap();
    let rows = v.as_array().unwrap();
    let mut kinds: Vec<&str> = rows.iter().map(|r| r["kind"].as_str().unwrap()).collect();
    kinds.sort_unstable();
    assert_eq!(
        kinds,
        ["gate-result", "promotion", "ratification", "signoff"],
        "{v}"
    );
    assert!(rows.iter().all(|r| r["batch"] == "wave-1"), "{v}");
    // A batch name is part of a route: whitespace is refused.
    let bad = in_session(
        &base,
        &work,
        &[
            "prepare", "ratify", &code, "--reason", "r", "--source", "s", "--batch", "a b",
        ],
    );
    assert!(!bad.status.success());
    assert!(
        String::from_utf8_lossy(&bad.stderr).contains("no slash or whitespace"),
        "{}",
        String::from_utf8_lossy(&bad.stderr)
    );
    // `prepare text` is not the person's decision: it takes no batch (R-3).
    let text = in_session(
        &base,
        &work,
        &[
            "prepare",
            "text",
            &code,
            "doc:design/cart.md",
            "--still-right",
            "--why",
            "w",
            "--batch",
            "wave-1",
        ],
    );
    assert!(!text.status.success());
    assert!(
        String::from_utf8_lossy(&text.stderr).contains("unexpected argument '--batch'"),
        "{}",
        String::from_utf8_lossy(&text.stderr)
    );
    let _ = std::fs::remove_dir_all(&base);
}

/// A TOGAF board whose System Design gate also asks for `design-review` (FTR-028), and a runner
/// for commands inside a Claude session (`CLAUDECODE=1`).
fn delegation_board(tag: &str) -> (std::path::PathBuf, std::path::PathBuf) {
    let (base, work) = togaf_scratch(tag);
    togaf_board(&base, &work);
    let process = base.join("process-review.yaml");
    std::fs::write(
        &process,
        r#"statuses: [Vision, Business Arch, System Design, Implementation, Migration, Operations]
default_state: Vision
displayed_states: [Vision, Business Arch, System Design, Implementation, Migration, Operations]
terminal_states: [Operations]
transitions:
  Vision: [Business Arch]
  Business Arch: [System Design, Vision]
  System Design: [Implementation, Business Arch]
  Implementation: [Migration, System Design]
  Migration: [Operations, Implementation]
  Operations: [Migration]
gates:
  Business Arch:
    requires: [definition, approved]
  System Design:
    requires: [approved]
    signoffs: [design-review]
  Implementation:
    requires: [approved]
    on_enter: [branch]
  Migration:
    requires: [approved]
"#,
    )
    .unwrap();
    let o = run_in(
        &base,
        &work,
        &[
            "config",
            "workflow",
            "--from-file",
            process.to_str().unwrap(),
        ],
    );
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    (base, work)
}

fn in_session(base: &std::path::Path, work: &std::path::Path, args: &[&str]) -> Output {
    Command::new(cli())
        .args(args)
        .current_dir(work)
        .env("HOME", base.join("home"))
        .env_remove("CLAUDE_CONFIG_DIR")
        .env_remove("KANBANR_DATA_DIR")
        .env_remove("KANBANR_PROJECT")
        .env_remove("KANBANR_PROCESSES_DIR")
        .env("CLAUDECODE", "1")
        .stdin(std::process::Stdio::null())
        .output()
        .expect("run kanbanr CLI")
}

/// DEF-060 R-1: granting a delegation in delegated mode names the Claude Code allow rule auto mode
/// needs, `kanbanr claude permissions` lists it, `--write` adds it to the project's
/// `settings.local.json` and nothing else, and the view then says it is allowed.
#[test]
fn granted_delegation_offers_its_permission_rule() {
    let (base, work) = delegation_board("def060-rule");
    assert!(
        std::fs::canonicalize(&base)
            .unwrap()
            .starts_with(std::fs::canonicalize(std::env::temp_dir()).unwrap()),
        "the board is not the test's own"
    );
    let rule = "Bash(kanbanr signoff:*)";
    let ok = |o: Output| {
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        o
    };
    let text = |o: &Output| String::from_utf8_lossy(&o.stdout).to_string();
    ok(in_session(
        &base,
        &work,
        &[
            "decisions",
            "propose",
            "--verdict",
            "signoff:design-review",
            "--item",
            "FEAT-001",
        ],
    ));
    let granted = ok(run_in(&base, &work, &["decisions", "grant", "DLG-001"]));
    assert!(
        !text(&granted).contains(rule),
        "monitor mode needs no rule: {}",
        text(&granted)
    );
    let mode = ok(run_in(&base, &work, &["decisions", "mode", "delegated"]));
    let said = text(&mode);
    assert!(
        said.contains(rule) && said.contains("kanbanr claude permissions --write"),
        "{said}"
    );

    let listed = ok(run_in(&base, &work, &["claude", "permissions"]));
    assert!(
        text(&listed).contains(&format!("{rule}: missing")),
        "{}",
        text(&listed)
    );
    let settings = work.join(".claude").join("settings.local.json");
    assert!(!settings.exists());

    // A file with other content keeps it.
    std::fs::create_dir_all(settings.parent().unwrap()).unwrap();
    std::fs::write(
        &settings,
        r#"{"theme": "dark", "permissions": {"allow": ["Bash(ls:*)"]}}"#,
    )
    .unwrap();
    let wrote = ok(run_in(&base, &work, &["claude", "permissions", "--write"]));
    assert!(
        text(&wrote).contains(&format!("added {rule}")),
        "{}",
        text(&wrote)
    );
    let v: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&settings).unwrap()).unwrap();
    assert_eq!(v["theme"], "dark");
    assert_eq!(
        v["permissions"]["allow"],
        serde_json::json!(["Bash(ls:*)", rule])
    );

    let shown = ok(run_in(&base, &work, &["decisions", "show", "--json"]));
    let v: serde_json::Value = serde_json::from_slice(&shown.stdout).unwrap();
    assert_eq!(v["delegations"][0]["permission_rules_checked"], true, "{v}");
    assert!(
        v["delegations"][0]
            .get("permission_rules_missing")
            .is_none(),
        "{v}"
    );

    let again = ok(run_in(&base, &work, &["claude", "permissions", "--write"]));
    assert!(text(&again).contains("allowed already"), "{}", text(&again));

    // Back in monitor mode no rule is needed; the one left behind is listed as not needed.
    ok(run_in(&base, &work, &["decisions", "mode", "monitor"]));
    let idle = ok(run_in(&base, &work, &["claude", "permissions"]));
    let said = text(&idle);
    assert!(
        said.contains("no permission rule is needed") && said.contains("not needed now"),
        "{said}"
    );
}

/// FTR-028 R-2: inside a Claude session a delegation can be proposed but not granted, and the mode
/// cannot be changed; from the person's terminal both are recorded.
#[test]
fn a_session_cannot_grant_a_delegation() {
    let (base, work) = delegation_board("ftr028-grant");
    let ok = |o: Output| {
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        o
    };
    ok(in_session(
        &base,
        &work,
        &[
            "decisions",
            "propose",
            "--verdict",
            "signoff:design-review",
            "--item",
            "FEAT-001",
            "--note",
            "design reviews of the cart",
        ],
    ));
    for args in [
        &["decisions", "grant", "DLG-001"][..],
        &["decisions", "mode", "delegated"][..],
    ] {
        let o = in_session(&base, &work, args);
        assert!(!o.status.success(), "{args:?} was recorded in a session");
        let err = String::from_utf8_lossy(&o.stderr);
        assert!(err.contains("the person's own"), "{args:?}: {err}");
    }
    let shown = ok(run_in(&base, &work, &["decisions", "show", "--json"]));
    let v: serde_json::Value = serde_json::from_slice(&shown.stdout).unwrap();
    assert_eq!(v["mode"], "monitor");
    assert_eq!(v["delegations"][0]["state"], "proposed", "{v}");
    assert_eq!(v["delegations"][0]["proposed"]["origin"], "conversation");
    ok(run_in(&base, &work, &["decisions", "grant", "DLG-001"]));
    ok(run_in(&base, &work, &["decisions", "mode", "delegated"]));
    let shown = ok(run_in(&base, &work, &["decisions", "show", "--json"]));
    let v: serde_json::Value = serde_json::from_slice(&shown.stdout).unwrap();
    assert_eq!(v["mode"], "delegated");
    assert_eq!(v["delegations"][0]["state"], "granted", "{v}");
    assert_eq!(v["delegations"][0]["granted"]["origin"], "terminal");
}

/// FTR-028 R-2, R-3: Claude proposes, the person grants and sets delegated mode, then Claude takes
/// the covered sign-off with `--under`; it is recorded as delegated, by Claude, naming DLG-001, and
/// listed to review. Without `--under`, or for a sign-off it does not cover, it is refused.
#[test]
fn decisions_propose_grant_and_take_under() {
    let (base, work) = delegation_board("ftr028-under");
    let ok = |o: Output| {
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        o
    };
    ok(in_session(
        &base,
        &work,
        &[
            "decisions",
            "propose",
            "--verdict",
            "signoff:design-review",
            "--item",
            "FEAT-001",
        ],
    ));
    ok(run_in(&base, &work, &["decisions", "grant", "DLG-001"]));
    ok(run_in(&base, &work, &["decisions", "mode", "delegated"]));
    let refused = in_session(&base, &work, &["signoff", "FEAT-001", "design-review"]);
    assert!(!refused.status.success(), "taken without --under");
    let err = String::from_utf8_lossy(&refused.stderr);
    assert!(err.contains("--under DLG-001"), "{err}");
    let other = in_session(
        &base,
        &work,
        &[
            "signoff",
            "FEAT-001",
            "security-review",
            "--under",
            "DLG-001",
        ],
    );
    assert!(!other.status.success(), "a sign-off DLG-001 does not cover");
    let taken = ok(in_session(
        &base,
        &work,
        &["signoff", "FEAT-001", "design-review", "--under", "DLG-001"],
    ));
    let said = String::from_utf8_lossy(&taken.stdout);
    assert!(said.contains("under DLG-001"), "{said}");
    let shown = ok(run_in(
        &base,
        &work,
        &["feature", "show", "FEAT-001", "--json"],
    ));
    let v: serde_json::Value = serde_json::from_slice(&shown.stdout).unwrap();
    let s = v["definition"]["signoffs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["id"] == "design-review")
        .unwrap()
        .clone();
    assert_eq!(s["origin"], "delegated");
    assert_eq!(s["by"], "Claude");
    assert_eq!(s["delegation"], "DLG-001");
    let shown = ok(run_in(&base, &work, &["decisions", "show", "--json"]));
    let v: serde_json::Value = serde_json::from_slice(&shown.stdout).unwrap();
    let list = v["to_review"].as_array().unwrap();
    assert_eq!(list.len(), 1, "{v}");
    assert_eq!(list[0]["code"], "FEAT-001");
    assert_eq!(list[0]["delegation"], "DLG-001");
}

/// DEF-107 R-1: a sign-off taken under a delegation still prints Claude under the delegation.
#[test]
fn signoff_under_a_delegation_still_prints_claude_under_it() {
    let (base, work) = delegation_board("def107-under");
    let ok = |o: Output| {
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        o
    };
    ok(in_session(
        &base,
        &work,
        &[
            "decisions",
            "propose",
            "--verdict",
            "signoff:design-review",
            "--item",
            "FEAT-001",
        ],
    ));
    ok(run_in(&base, &work, &["decisions", "grant", "DLG-001"]));
    ok(run_in(&base, &work, &["decisions", "mode", "delegated"]));
    let taken = ok(in_session(
        &base,
        &work,
        &["signoff", "FEAT-001", "design-review", "--under", "DLG-001"],
    ));
    let said = String::from_utf8_lossy(&taken.stdout);
    assert!(
        said.contains("sign-off 'design-review' recorded by Claude under DLG-001"),
        "{said}"
    );
}

/// DEF-107 R-1: a person's sign-off on an item whose latest earlier sign-off was delegated prints
/// the person. The line names the sign-off just written, not the delegation of an older one.
#[test]
fn signoff_by_the_person_prints_the_person_when_an_earlier_signoff_was_delegated() {
    let (base, work) = delegation_board("def107-person");
    let ok = |o: Output| {
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        o
    };
    ok(in_session(
        &base,
        &work,
        &[
            "decisions",
            "propose",
            "--verdict",
            "signoff:design-review",
            "--item",
            "FEAT-001",
        ],
    ));
    ok(run_in(&base, &work, &["decisions", "grant", "DLG-001"]));
    ok(run_in(&base, &work, &["decisions", "mode", "delegated"]));
    ok(in_session(
        &base,
        &work,
        &["signoff", "FEAT-001", "design-review", "--under", "DLG-001"],
    ));
    let mine = ok(run_in(
        &base,
        &work,
        &["signoff", "FEAT-001", "docs-folded", "--by", "the-person"],
    ));
    let said = String::from_utf8_lossy(&mine.stdout);
    assert!(
        said.contains("sign-off 'docs-folded' recorded by the-person"),
        "{said}"
    );
    assert!(!said.contains("DLG-001"), "{said}");
    assert!(!said.contains("Claude"), "{said}");
}

/// DEF-043 R-2: a move with an override records where it was made: `conversation` inside a
/// Claude Code session, `terminal` outside one. The override must be one the gate needed, or it
/// is not recorded at all (DEF-056 R-2): so the item moved is defined and never approved, and the
/// Business Arch gate, which asks for approval, blocks it.
#[test]
fn an_override_inside_a_claude_session_records_its_origin() {
    let moved = |tag: &str, claudecode: bool| {
        let (base, work) = togaf_scratch(tag);
        togaf_board(&base, &work);
        let ok = |o: Output| {
            assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
            o
        };
        ok(run_in(
            &base,
            &work,
            &["feature", "add", "--title", "Till", "--milestone", "MS-001"],
        ));
        let def = base.join("def2.yaml");
        std::fs::write(&def, "statement: Take the money\n").unwrap();
        ok(run_in(
            &base,
            &work,
            &[
                "feature",
                "define",
                "FEAT-002",
                "--file",
                def.to_str().unwrap(),
            ],
        ));
        let blocked = run_in(&base, &work, &["move", "FEAT-002", "Business Arch"]);
        assert!(
            !blocked.status.success(),
            "the gate blocks an unapproved item, so the override below is needed"
        );
        let mut c = Command::new(cli());
        c.args(["move", "FEAT-002", "Business Arch", "--override", "why"])
            .current_dir(&work)
            .env("HOME", base.join("home"))
            .env_remove("CLAUDE_CONFIG_DIR")
            .env_remove("KANBANR_DATA_DIR")
            .env_remove("KANBANR_PROJECT")
            .env_remove("KANBANR_PROCESSES_DIR")
            .env_remove("CLAUDECODE")
            .stdin(std::process::Stdio::null());
        if claudecode {
            c.env("CLAUDECODE", "1");
        }
        let o = c.output().unwrap();
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        let shown = run_in(&base, &work, &["feature", "show", "FEAT-002", "--json"]);
        let v: serde_json::Value = serde_json::from_slice(&shown.stdout).unwrap();
        let last = v["history"].as_array().unwrap().last().unwrap().clone();
        assert_eq!(last["override"], "why", "{last}");
        let review = run_in(&base, &work, &["--json", "review", "--pending"]);
        assert!(
            review.status.success(),
            "{}",
            String::from_utf8_lossy(&review.stderr)
        );
        let pending: serde_json::Value = serde_json::from_slice(&review.stdout).unwrap();
        let _ = std::fs::remove_dir_all(&base);
        (last["origin"].as_str().unwrap_or("").to_string(), pending)
    };
    let listed = |pending: &serde_json::Value| {
        pending
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["code"] == "FEAT-002" && e["approval"] == "unratified")
    };
    let (origin, pending) = moved("def043-session", true);
    assert_eq!(origin, "conversation");
    assert!(listed(&pending), "{pending}");
    let (origin, pending) = moved("def043-terminal", false);
    assert_eq!(origin, "terminal");
    assert!(!listed(&pending), "{pending}");
}

/// DEF-064 R-1: a second override Claude made at a definition the person already ratified is
/// ratified again from the terminal, and leaves the Review page; a true repeat records nothing.
/// Each override is one its gate needed, or it would not be recorded at all (DEF-056 R-2): the
/// workflow here asks for an estimate at Business Arch and System Design, which FEAT-001 never
/// gets, and an estimate is no part of the definition, so the ratified revision stays the same.
#[test]
fn a_second_override_at_a_ratified_revision_is_ratified_again_from_the_terminal() {
    let (base, work) = togaf_scratch("def064-ratify-again");
    // path-compare: ok, the L-41 guard: the scratch folder is built from the same unresolved temp_dir()
    assert!(base.starts_with(std::env::temp_dir()));
    togaf_board(&base, &work);
    let process = base.join("process-estimated.yaml");
    std::fs::write(
        &process,
        r#"statuses: [Vision, Business Arch, System Design, Implementation, Migration, Operations]
default_state: Vision
displayed_states: [Vision, Business Arch, System Design, Implementation, Migration, Operations]
terminal_states: [Operations]
transitions:
  Vision: [Business Arch]
  Business Arch: [System Design, Vision]
  System Design: [Implementation, Business Arch]
  Implementation: [Migration, System Design]
  Migration: [Operations, Implementation]
  Operations: [Migration]
gates:
  Business Arch:
    requires: [definition, approved, estimated]
  System Design:
    requires: [approved, estimated]
  Implementation:
    requires: [approved]
    on_enter: [branch]
  Migration:
    requires: [approved]
"#,
    )
    .unwrap();
    let o = run_in(
        &base,
        &work,
        &[
            "config",
            "workflow",
            "--from-file",
            process.to_str().unwrap(),
        ],
    );
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let blocked = |to: &str| {
        let o = run_in(&base, &work, &["move", "FEAT-001", to]);
        assert!(
            !o.status.success(),
            "the gate blocks a move to {to}, so the override is needed"
        );
    };
    // A move inside a Claude Code session, as `an_override_inside_a_claude_session_records_its_origin`
    // makes it.
    let claude_move = |to: &str, why: &str| {
        let o = Command::new(cli())
            .args(["move", "FEAT-001", to, "--override", why])
            .current_dir(&work)
            .env("HOME", base.join("home"))
            .env_remove("CLAUDE_CONFIG_DIR")
            .env_remove("KANBANR_DATA_DIR")
            .env_remove("KANBANR_PROJECT")
            .env_remove("KANBANR_PROCESSES_DIR")
            .env("CLAUDECODE", "1")
            .stdin(std::process::Stdio::null())
            .output()
            .unwrap();
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    };
    let ratify = || {
        let o = run_in(&base, &work, &["ratify", "FEAT-001"]);
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        String::from_utf8_lossy(&o.stdout).to_string()
    };
    let unratified = || {
        let o = run_in(&base, &work, &["--json", "review", "--pending"]);
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        let v: serde_json::Value = serde_json::from_slice(&o.stdout).unwrap();
        v.as_array()
            .unwrap()
            .iter()
            .any(|e| e["code"] == "FEAT-001" && e["approval"] == "unratified")
    };
    let listed = || {
        let o = run_in(&base, &work, &["--json", "review", "--pending"]);
        let v: serde_json::Value = serde_json::from_slice(&o.stdout).unwrap();
        v.as_array()
            .unwrap()
            .iter()
            .any(|e| e["code"] == "FEAT-001")
    };
    let approvals = || {
        let o = run_in(&base, &work, &["feature", "show", "FEAT-001", "--json"]);
        let v: serde_json::Value = serde_json::from_slice(&o.stdout).unwrap();
        v["definition"]["approvals"].as_array().unwrap().clone()
    };

    blocked("Business Arch");
    claude_move("Business Arch", "why 1");
    let out = ratify();
    assert!(
        out.contains("ratified by") && !out.contains("already"),
        "{out}"
    );
    assert!(!listed());

    blocked("System Design");
    claude_move("System Design", "why 2");
    assert!(unratified());
    // The defect: this printed `already ratified …; nothing recorded`.
    let out = ratify();
    assert!(
        out.contains("ratified by") && !out.contains("already"),
        "{out}"
    );
    let a = approvals();
    assert_eq!(a.len(), 3, "{a:?}");
    let last = a.last().unwrap();
    assert_eq!(
        (last["verdict"].as_str(), last["origin"].as_str()),
        (Some("ratified"), Some("terminal")),
        "{last}"
    );
    assert!(!listed());

    let out = ratify();
    assert!(
        out.contains("already ratified") && out.contains("nothing recorded"),
        "{out}"
    );
    assert_eq!(approvals().len(), 3);
    let _ = std::fs::remove_dir_all(&base);
}

/// DEF-055: a code repository with the git model on and FEAT-001 started, its spec linking
/// `docs/guide/cart.md` under `Affects docs`, one task complete, and that doc changed on its branch.
/// The `docs-folded` sign-off is offered at the Completed stage.
fn docs_folded_board(tag: &str) -> (std::path::PathBuf, std::path::PathBuf) {
    let (base, work) = togaf_scratch(tag);
    git_model_board(&base, &work, false, false);
    let run = |args: &[&str]| {
        let o = run_in(&base, &work, args);
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    };
    run(&[
        "feature",
        "edit",
        "FEAT-001",
        "--spec",
        "## Design\n\nChanges the cart.\n\n### Affects docs\n- `docs/guide/cart.md`\n",
    ]);
    run(&["todo", "add", "FEAT-001", "--description", "work"]);
    run(&[
        "task",
        "add",
        "FEAT-001",
        "TL-001",
        "--text",
        "Write the cart code",
    ]);
    run(&["start", "FEAT-001"]);
    std::fs::create_dir_all(work.join("docs/guide")).unwrap();
    commit_file_in(
        &base,
        &work,
        "docs/guide/cart.md",
        "# Cart\n",
        "docs: the cart\n\nRefs: kanbanr:FEAT-001",
    );
    run(&["task", "state", "FEAT-001", "TL-001", "T1", "Completed"]);
    (base, work)
}

/// DEF-055 R-1: `signoff docs-folded` run from the code folder reads the code repository, so a
/// repository doc the item's branch changed is not refused as "the code repository is not
/// available here".
#[test]
fn signoff_docs_folded_reads_the_code_repository() {
    let (base, work) = docs_folded_board("def055-signoff");
    let on = run_in(&base, &work, &["config", "method", "--on", "docs-folded"]);
    assert!(
        on.status.success(),
        "{}",
        String::from_utf8_lossy(&on.stderr)
    );
    let o = run_in(&base, &work, &["signoff", "FEAT-001", "docs-folded"]);
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(!err.contains("code repository is not available"), "{err}");
    assert!(o.status.success(), "{err}");
    let shown = run_in(&base, &work, &["feature", "show", "FEAT-001", "--json"]);
    let v: serde_json::Value = serde_json::from_slice(&shown.stdout).unwrap();
    let s = v["definition"]["signoffs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["id"] == "docs-folded")
        .unwrap_or_else(|| panic!("not recorded: {v}"))
        .clone();
    assert_eq!(s["origin"], "terminal", "{s}");
    let _ = std::fs::remove_dir_all(&base);
}

/// DEF-055 R-1: Claude takes `docs-folded` under a granted delegation from the code folder; it is
/// recorded as delegated and listed for review.
#[test]
fn delegated_docs_folded_is_taken_under_its_delegation() {
    let (base, work) = docs_folded_board("def055-delegated");
    let ok = |o: Output| {
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        o
    };
    // A delegation covers a sign-off some gate asks for.
    ok(run_in(
        &base,
        &work,
        &["config", "method", "--on", "docs-folded"],
    ));
    ok(in_session(
        &base,
        &work,
        &[
            "decisions",
            "propose",
            "--verdict",
            "signoff:docs-folded",
            "--item",
            "FEAT-001",
        ],
    ));
    ok(run_in(&base, &work, &["decisions", "grant", "DLG-001"]));
    ok(run_in(&base, &work, &["decisions", "mode", "delegated"]));
    let taken = in_session(
        &base,
        &work,
        &["signoff", "FEAT-001", "docs-folded", "--under", "DLG-001"],
    );
    let err = String::from_utf8_lossy(&taken.stderr);
    assert!(!err.contains("code repository is not available"), "{err}");
    assert!(taken.status.success(), "{err}");
    let shown = ok(run_in(
        &base,
        &work,
        &["feature", "show", "FEAT-001", "--json"],
    ));
    let v: serde_json::Value = serde_json::from_slice(&shown.stdout).unwrap();
    let s = v["definition"]["signoffs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["id"] == "docs-folded")
        .unwrap_or_else(|| panic!("not recorded: {v}"))
        .clone();
    assert_eq!(s["origin"], "delegated", "{s}");
    assert_eq!(s["by"], "Claude", "{s}");
    assert_eq!(s["delegation"], "DLG-001", "{s}");
    let shown = ok(run_in(&base, &work, &["decisions", "show", "--json"]));
    let v: serde_json::Value = serde_json::from_slice(&shown.stdout).unwrap();
    let list = v["to_review"].as_array().unwrap();
    assert_eq!(list.len(), 1, "{v}");
    assert_eq!(list[0]["delegation"], "DLG-001", "{v}");
    let _ = std::fs::remove_dir_all(&base);
}

/// DEF-055 R-1: `prepare text` run from the code folder reads the code repository, so a flagged
/// doc is prepared rather than refused for a missing repository.
#[test]
fn prepare_text_check_reads_the_code_repository() {
    let (base, work) = togaf_scratch("def055-prepare-text");
    git_model_board(&base, &work, false, false);
    let run = |args: &[&str]| run_in(&base, &work, args);
    let good = |o: Output| {
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        o
    };
    good(run(&[
        "doc",
        "add",
        "design/cart.md",
        "--content",
        "# Cart\n\nHow FEAT-001 keeps a cart; pass --expires to set the time.\n",
    ]));
    good(run(&["start", "FEAT-001"]));
    std::thread::sleep(std::time::Duration::from_millis(1500));
    commit_file_in(
        &base,
        &work,
        "cart.txt",
        "flag: --expires\n",
        "feat: cart\n\nRefs: kanbanr:FEAT-001",
    );
    let o = in_session(
        &base,
        &work,
        &[
            "prepare",
            "text",
            "FEAT-001",
            "doc:design/cart.md",
            "--still-right",
            "--why",
            "read it against the cart flag",
        ],
    );
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(!err.contains("needs the code repository"), "{err}");
    assert!(o.status.success(), "{err}");
    let list = in_session(&base, &work, &["--json", "prepare", "list"]);
    let v: serde_json::Value = serde_json::from_slice(&list.stdout).unwrap();
    assert_eq!(v[0]["kind"], "text-check", "{v}");
    assert_eq!(v[0]["state"], "open", "{v}");
    let _ = std::fs::remove_dir_all(&base);
}

/// DEF-051: the board of a tidy test is the test's own, under the temporary directory (L-41).
fn assert_board_is_scratch(base: &std::path::Path, work: &std::path::Path) {
    let v: serde_json::Value = serde_json::from_str(&String::from_utf8_lossy(
        &run_in(base, work, &["--json", "where"]).stdout,
    ))
    .unwrap();
    let data = std::path::PathBuf::from(v["data_dir"].as_str().unwrap())
        .canonicalize()
        .unwrap();
    let tmp = std::env::temp_dir().canonicalize().unwrap();
    assert!(data.starts_with(&tmp), "{data:?} is not under {tmp:?}");
    assert!(
        !data.starts_with(env!("CARGO_MANIFEST_DIR")),
        "{data:?} is inside the repository"
    );
}

/// DEF-051 R-1: `git tidy` lists the finished item's merged branch and a merged agent branch,
/// deletes nothing without `--yes`, deletes exactly those with it (printing each tip), keeps the
/// unmerged and checked-out branches, lists nothing the second time and leaves the remote alone.
#[test]
fn git_tidy_deletes_merged_branches_after_one_confirmation_and_keeps_unmerged_ones() {
    let (base, work) = togaf_scratch("def051-tidy");
    git_model_board(&base, &work, false, false);
    assert_board_is_scratch(&base, &work);
    let ok = |o: Output| {
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        String::from_utf8(o.stdout).unwrap()
    };
    // FEAT-001: finished and merged. FEAT-002: on the board, its branch unmerged.
    ok(run_in(&base, &work, &["start", "FEAT-001"]));
    commit_file_in(
        &base,
        &work,
        "cart.txt",
        "cart\n",
        "feat: cart\n\nRefs: kanbanr:FEAT-001",
    );
    ok(run_in(&base, &work, &["move", "FEAT-001", "Completed"]));
    ok(git_in(&base, &work, &["checkout", "-q", "main"]));
    ok(git_in(
        &base,
        &work,
        &[
            "merge",
            "-q",
            "--no-ff",
            "--no-verify",
            "feat/FEAT-001-cart",
            "-m",
            "Merge FEAT-001\n\nRefs: kanbanr:FEAT-001",
        ],
    ));
    ok(run_in(
        &base,
        &work,
        &[
            "feature",
            "add",
            "--title",
            "Later",
            "--milestone",
            "MS-001",
        ],
    ));
    ok(git_in(
        &base,
        &work,
        &["branch", "feat/FEAT-002-later", "main"],
    ));
    ok(git_in(
        &base,
        &work,
        &["checkout", "-q", "feat/FEAT-002-later"],
    ));
    commit_file_in(
        &base,
        &work,
        "later.txt",
        "l\n",
        "x\n\n[no-ref] unmerged work",
    );
    ok(git_in(&base, &work, &["checkout", "-q", "main"]));
    // Agent branches: one merged, one with work main lacks, one a worktree has checked out.
    ok(git_in(
        &base,
        &work,
        &["branch", "worktree-agent-a", "main"],
    ));
    ok(git_in(
        &base,
        &work,
        &["branch", "worktree-agent-b", "main"],
    ));
    ok(git_in(
        &base,
        &work,
        &["checkout", "-q", "worktree-agent-b"],
    ));
    commit_file_in(&base, &work, "b.txt", "b\n", "x\n\n[no-ref] agent work");
    ok(git_in(&base, &work, &["checkout", "-q", "main"]));
    let wt = base.join("agent-c");
    ok(git_in(
        &base,
        &work,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "worktree-agent-c",
            wt.to_str().unwrap(),
            "main",
        ],
    ));
    // A bare remote that holds every branch.
    let remote = base.join("remote.git");
    ok(git_in(
        &base,
        &work,
        &["init", "-q", "--bare", remote.to_str().unwrap()],
    ));
    ok(git_in(
        &base,
        &work,
        &["remote", "add", "origin", remote.to_str().unwrap()],
    ));
    ok(git_in(
        &base,
        &work,
        &["push", "-q", "--no-verify", "origin", "--all"],
    ));
    let remote_refs = || ok(git_in(&base, &work, &["ls-remote", "origin"]));
    let before = remote_refs();
    let branches = || {
        ok(git_in(
            &base,
            &work,
            &["branch", "--format=%(refname:short)"],
        ))
    };
    let tip_a = tip(&base, &work, "worktree-agent-a");

    let listed = ok(run_in(&base, &work, &["git", "tidy"]));
    assert!(listed.contains("feat/FEAT-001-cart"), "{listed}");
    assert!(listed.contains("worktree-agent-a"), "{listed}");
    for kept in ["FEAT-002", "worktree-agent-b", "worktree-agent-c"] {
        assert!(!listed.contains(kept), "{kept} listed: {listed}");
    }
    assert!(listed.contains("nothing deleted; run `kanbanr git tidy --yes` to delete these 2"));
    let all = branches();
    assert!(
        all.contains("feat/FEAT-001-cart") && all.contains("worktree-agent-a"),
        "{all}"
    );

    let done = ok(run_in(&base, &work, &["git", "tidy", "--yes"]));
    assert!(
        done.contains(&format!("deleted worktree-agent-a (was {})", &tip_a[..7])),
        "{done}"
    );
    assert!(done.contains("deleted feat/FEAT-001-cart (was "), "{done}");
    let left = branches();
    for gone in ["feat/FEAT-001-cart", "worktree-agent-a"] {
        assert!(!left.lines().any(|b| b == gone), "{gone} survived: {left}");
    }
    for kept in [
        "main",
        "feat/FEAT-002-later",
        "worktree-agent-b",
        "worktree-agent-c",
    ] {
        assert!(
            left.lines().any(|b| b == kept),
            "{kept} was deleted: {left}"
        );
    }
    let again = ok(run_in(&base, &work, &["git", "tidy"]));
    assert!(again.contains("no merged branches to delete"), "{again}");
    assert_eq!(remote_refs(), before, "the remote is untouched");
    let _ = std::fs::remove_dir_all(&base);
}

/// DEF-096 R-1, R-4: a finished item's merged branch is listed and deleted even while a scope
/// issued for it (never claimed, so no worktree) is in force; the listing and the deletion name the
/// scope to revoke, and tidy itself leaves the scope in force.
#[test]
fn git_tidy_names_the_scope_left_on_a_finished_item() {
    let (base, work) = togaf_scratch("def096-tidy");
    git_model_board(&base, &work, false, false);
    assert_board_is_scratch(&base, &work);
    let ok = |o: Output| {
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        String::from_utf8(o.stdout).unwrap()
    };
    ok(run_in(&base, &work, &["start", "FEAT-001"]));
    commit_file_in(
        &base,
        &work,
        "cart.txt",
        "cart\n",
        "feat: cart\n\nRefs: kanbanr:FEAT-001",
    );
    // A scope needs the hooks that tell an agent from the coordinator (FEAT-214), as `ScopeFx`.
    std::fs::create_dir_all(work.join(".claude")).unwrap();
    let hook = |m: &str, c: &str| serde_json::json!({ "matcher": m, "hooks": [{ "type": "command", "command": c }] });
    let settings = serde_json::json!({ "hooks": {
        "PreToolUse": [hook("Bash", "kanbanr git guard"), hook("Write|Edit", "kanbanr claude guard"), hook("AskUserQuestion", "kanbanr decisions asked")],
        "PostToolUse": [hook("Bash", "kanbanr capture"), hook("AskUserQuestion", "kanbanr decisions heard")],
    }});
    std::fs::write(work.join(".claude/settings.json"), settings.to_string()).unwrap();
    ok(run_in(
        &base,
        &work,
        &["todo", "add", "FEAT-001", "--description", "work"],
    ));
    ok(run_in(
        &base,
        &work,
        &["task", "add", "FEAT-001", "TL-001", "--text", "one"],
    ));
    // The agent would switch to the branch in its own worktree: this checkout leaves it.
    ok(git_in(&base, &work, &["checkout", "-q", "main"]));
    let issued = ok(run_in(
        &base,
        &work,
        &["scope", "issue", "build", "FEAT-001"],
    ));
    let id = issued.split_whitespace().nth(1).unwrap().to_string();
    assert!(id.starts_with("SC-"), "{issued}");
    ok(run_in(
        &base,
        &work,
        &["task", "state", "FEAT-001", "TL-001", "T1", "Completed"],
    ));
    ok(run_in(&base, &work, &["move", "FEAT-001", "Completed"]));
    ok(git_in(
        &base,
        &work,
        &[
            "merge",
            "-q",
            "--no-ff",
            "--no-verify",
            "feat/FEAT-001-cart",
            "-m",
            "Merge FEAT-001\n\nRefs: kanbanr:FEAT-001",
        ],
    ));
    let note = format!(
        "  (scope {id} is still in force for FEAT-001, which is finished: revoke it with kanbanr \
         scope revoke {id} --reason \"FEAT-001 finished\")"
    );

    let listed = ok(run_in(&base, &work, &["git", "tidy"]));
    assert!(listed.contains("feat/FEAT-001-cart"), "{listed}");
    assert!(listed.contains(&note), "{listed}");

    let done = ok(run_in(&base, &work, &["git", "tidy", "--yes"]));
    assert!(done.contains("deleted feat/FEAT-001-cart (was "), "{done}");
    assert!(done.contains(&note), "{done}");
    let left = ok(git_in(
        &base,
        &work,
        &["branch", "--format=%(refname:short)"],
    ));
    assert!(
        !left.lines().any(|b| b == "feat/FEAT-001-cart"),
        "the branch survived: {left}"
    );
    // Tidy never revokes (R-4).
    let scopes: serde_json::Value =
        serde_json::from_str(&ok(run_in(&base, &work, &["--json", "scope", "list"]))).unwrap();
    let s = scopes
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["id"] == id.as_str())
        .unwrap_or_else(|| panic!("{id} not listed: {scopes}"));
    assert_eq!(s["state"], "issued", "{s}");
    let _ = std::fs::remove_dir_all(&base);
}

/// DEF-051 R-1: closing a sprint says, in one line, that merged branches can go, and names the
/// command; it deletes nothing itself.
#[test]
fn sprint_close_says_when_merged_branches_can_go() {
    let (base, work) = togaf_scratch("def051-close");
    git_model_board(&base, &work, true, false);
    assert_board_is_scratch(&base, &work);
    let ok = |o: Output| {
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        String::from_utf8(o.stdout).unwrap()
    };
    ok(run_in(
        &base,
        &work,
        &["sprint", "add", "--start", "2026-10-05"],
    ));
    ok(run_in(&base, &work, &["sprint", "start", "SP-001"]));
    ok(git_in(&base, &work, &["checkout", "-q", "sprint/SP-001"]));
    commit_file_in(&base, &work, "s.txt", "s\n", "x\n\n[no-ref] sprint work");
    ok(git_in(&base, &work, &["checkout", "-q", "main"]));
    ok(git_in(
        &base,
        &work,
        &["branch", "worktree-agent-old", "main"],
    ));
    let said = ok(run_in(&base, &work, &["sprint", "close", "SP-001"]));
    assert!(
        said.contains("merged branches can go: `kanbanr git tidy` (lists them), then `--yes`"),
        "{said}"
    );
    let all = ok(git_in(
        &base,
        &work,
        &["branch", "--format=%(refname:short)"],
    ));
    assert!(all.lines().any(|b| b == "worktree-agent-old"), "{all}");
    let _ = std::fs::remove_dir_all(&base);
}

// ---- positions and views (FTR-003) ----

/// A scratch code repository named `shop` with two docs and a board of its own, committed clean.
/// Under the temporary directory, never in this repository (L-41).
fn view_scratch(tag: &str) -> (PathBuf, PathBuf) {
    let (base, work) = togaf_scratch(tag);
    let ok = |o: Output| {
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        o
    };
    ok(git_in(
        &base,
        &work,
        &["init", "-q", "--initial-branch=main"],
    ));
    ok(git_in(&base, &work, &["config", "user.name", "T"]));
    ok(git_in(&base, &work, &["config", "user.email", "t@x"]));
    ok(git_in(&base, &work, &["config", "core.autocrlf", "false"]));
    let empty = base.join("empty-excludes");
    std::fs::write(&empty, "").unwrap();
    ok(git_in(
        &base,
        &work,
        &["config", "core.excludesFile", empty.to_str().unwrap()],
    ));
    std::fs::create_dir_all(work.join("docs")).unwrap();
    std::fs::write(work.join("docs/overview.md"), "# Overview\n").unwrap();
    std::fs::write(work.join("docs/guide.md"), "# Guide\n").unwrap();
    ok(run_in(
        &base,
        &work,
        &[
            "init",
            "shop",
            "--author",
            "A",
            "--email",
            "a@x",
            "--no-hooks",
        ],
    ));
    let board = String::from_utf8(ok(run_in(&base, &work, &["where"])).stdout).unwrap();
    assert!(
        std::fs::canonicalize(board.trim())
            .unwrap()
            .starts_with(std::fs::canonicalize(&base).unwrap()),
        "the scratch board must be the test's own, not {board}"
    );
    ok(git_in(&base, &work, &["add", "-A"]));
    ok(git_in(
        &base,
        &work,
        &["commit", "-q", "--no-verify", "-m", "[no-ref] docs"],
    ));
    (base, work)
}

fn out_of(o: &Output) -> String {
    String::from_utf8_lossy(&o.stdout).to_string()
}

/// R-8: in a repository with no board, the text form, the folder-name note, and `--json`.
#[test]
fn cli_position_prints_the_checkout_position_without_a_board() {
    let (base, work) = togaf_scratch("pos-noboard");
    let ok = |o: Output| {
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        o
    };
    ok(git_in(
        &base,
        &work,
        &["init", "-q", "--initial-branch=main"],
    ));
    ok(git_in(&base, &work, &["config", "user.name", "T"]));
    ok(git_in(&base, &work, &["config", "user.email", "t@x"]));
    std::fs::write(work.join("a.txt"), "one\n").unwrap();
    ok(git_in(&base, &work, &["add", "-A"]));
    ok(git_in(&base, &work, &["commit", "-q", "-m", "one"]));
    let head = tip(&base, &work, "HEAD");
    let o = ok(run_in(&base, &work, &["position"]));
    let text = out_of(&o);
    assert_eq!(text.lines().next().unwrap(), head, "{text}");
    assert!(text.contains("repo:    shop"), "{text}");
    assert!(text.contains("branch:  main"), "{text}");
    assert!(text.contains("changed: 0 uncommitted path(s)"), "{text}");
    assert!(
        String::from_utf8_lossy(&o.stderr).contains("repo: named after the folder; no board here")
    );
    std::fs::write(work.join("a.txt"), "two\n").unwrap();
    std::fs::write(work.join("b.txt"), "new\n").unwrap();
    let text = out_of(&ok(run_in(&base, &work, &["position"])));
    assert!(text.contains("changed: 2 uncommitted path(s)"), "{text}");
    assert!(text.contains("  M a.txt  <- blob "), "{text}");
    assert!(text.contains("  A b.txt  <- blob "), "{text}");
    let json: serde_json::Value =
        serde_json::from_str(&out_of(&ok(run_in(&base, &work, &["--json", "position"])))).unwrap();
    let blob_a = kanbanr_core::position::blob_id(b"two\n");
    let blob_b = kanbanr_core::position::blob_id(b"new\n");
    let dirty = kanbanr_core::position::dirty_hash([
        (b"a.txt".as_slice(), Some(blob_a.as_str())),
        (b"b.txt".as_slice(), Some(blob_b.as_str())),
    ])
    .unwrap();
    assert_eq!(json["schema"], 1);
    assert_eq!(json["live"]["repo"], "shop");
    assert_eq!(json["live"]["commit"], head.as_str());
    assert_eq!(json["live"]["dirty"], dirty.as_str());
    assert_eq!(json["text"], format!("{head}+{dirty}").as_str());
    assert_eq!(json["changed"].as_array().unwrap().len(), 2);
    let _ = std::fs::remove_dir_all(&base);
}

/// R-8: `view docs` prints the Mermaid, the ID and the position; `--json` is the answer's bytes.
#[test]
fn cli_view_docs_prints_mermaid_and_the_id() {
    let (base, work) = view_scratch("view-docs");
    let o = run_in(&base, &work, &["view", "docs"]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let text = out_of(&o);
    assert!(text.starts_with("flowchart LR"), "{text}");
    assert!(text.contains("guide.md") && text.contains("overview.md"));
    let head = tip(&base, &work, "HEAD");
    assert!(text.contains("view: v1-"), "{text}");
    assert!(text.contains(&format!("at: {head}")), "{text}");
    let mermaid: String = text
        .lines()
        .take_while(|l| !l.starts_with("view: "))
        .map(|l| format!("{l}\n"))
        .collect();
    assert!(kanbanr_core::diagrams::lint_source(&mermaid).is_empty());
    let o = run_in(&base, &work, &["--json", "view", "docs"]);
    let body = out_of(&o);
    let answer: kanbanr_core::views::ViewAnswer = serde_json::from_str(body.trim()).unwrap();
    assert_eq!(
        kanbanr_core::views::answer_bytes(&answer),
        body.trim().as_bytes()
    );
    assert!(answer.exact);
    assert!(kanbanr_core::position::is_view_id(
        answer.view_id.as_deref().unwrap()
    ));
    assert_eq!(answer.positions[0].repo, "shop");
    let _ = std::fs::remove_dir_all(&base);
}

/// R-6: a position no checkout holds is exit 6, with the text or, under `--json`, the shape.
#[test]
fn cli_view_at_an_unknown_position_exits_6() {
    let (base, work) = view_scratch("view-at6");
    let head = tip(&base, &work, "HEAD");
    let unknown = "1".repeat(40);
    let o = run_in(&base, &work, &["view", "docs", "--at", &unknown]);
    assert_eq!(o.status.code(), Some(6));
    let err = String::from_utf8_lossy(&o.stderr).to_string();
    assert!(
        err.contains(&format!(
            "position {unknown} is not here: this checkout is at {head}"
        )),
        "{err}"
    );
    let o = run_in(&base, &work, &["--json", "view", "docs", "--at", &unknown]);
    assert_eq!(o.status.code(), Some(6));
    let v: serde_json::Value = serde_json::from_str(out_of(&o).trim()).unwrap();
    assert_eq!(v["error"], "position-unavailable");
    assert_eq!(v["wanted"], unknown.as_str());
    assert_eq!(v["available"][0]["commit"], head.as_str());
    assert_eq!(v["available"][0]["repo"], "shop");
    let _ = std::fs::remove_dir_all(&base);
}

/// R-1: text that is not a position is a usage error, exit 2.
#[test]
fn cli_view_refuses_a_bad_at_text_with_exit_2() {
    let (base, work) = view_scratch("view-at2");
    let o = run_in(&base, &work, &["view", "docs", "--at", "zz"]);
    assert_eq!(o.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&o.stderr).contains("bad position"));
    let _ = std::fs::remove_dir_all(&base);
}

/// R-9: a not-exact answer's warning is a `warning:` line on stderr, and in `warnings` in JSON. An
/// uncommitted doc whose name is not UTF-8 cannot be read back at the position (SPK-001), which
/// makes the answer not exact on both reads. Linux only (DEF-094): macOS's APFS, like Windows,
/// refuses a file name that is not UTF-8 ("Illegal byte sequence"), so the case cannot arise there.
#[cfg(all(unix, not(target_os = "macos")))]
#[test]
fn cli_view_prints_warnings_on_stderr_and_in_json() {
    use std::os::unix::ffi::OsStrExt;
    let (base, work) = view_scratch("view-warn");
    let name = std::ffi::OsStr::from_bytes(b"docs/bad\xff.md");
    std::fs::write(work.join(name), "# odd\n").unwrap();
    let o = run_in(&base, &work, &["view", "docs"]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let warning = "the checkout changed while the view was read; try again";
    assert!(
        String::from_utf8_lossy(&o.stderr).contains(&format!("warning: {warning}")),
        "{}",
        String::from_utf8_lossy(&o.stderr)
    );
    assert!(out_of(&o).contains("not exact ("));
    assert!(!out_of(&o).contains("view: v1-"));
    let o = run_in(&base, &work, &["--json", "view", "docs"]);
    let v: serde_json::Value = serde_json::from_str(out_of(&o).trim()).unwrap();
    assert_eq!(v["exact"], false);
    assert!(v.get("view_id").is_none());
    assert_eq!(v["warnings"][0], warning);
    assert!(!String::from_utf8_lossy(&o.stderr).contains("warning:"));
    let _ = std::fs::remove_dir_all(&base);
}

/// R-8: SPK-001's proof on the shipped commands: main, a branch and the live checkout with an
/// uncommitted edit give three positions and three IDs, each repeated byte for byte.
#[test]
fn cli_position_and_view_docs_repeat_at_main_a_branch_and_uncommitted() {
    let (base, work) = view_scratch("view-proof");
    let good = |args: &[&str]| -> String {
        let o = run_in(&base, &work, args);
        assert!(
            o.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&o.stderr)
        );
        out_of(&o)
    };
    let both = |label: &str| -> (String, String) {
        let (p1, v1) = (
            good(&["--json", "position"]),
            good(&["--json", "view", "docs"]),
        );
        let (p2, v2) = (
            good(&["--json", "position"]),
            good(&["--json", "view", "docs"]),
        );
        assert_eq!(p1, p2, "{label}: position repeats");
        assert_eq!(v1, v2, "{label}: view repeats byte for byte");
        (p1, v1)
    };
    let id_of = |v: &str| -> String {
        serde_json::from_str::<serde_json::Value>(v.trim()).unwrap()["view_id"]
            .as_str()
            .unwrap()
            .to_string()
    };
    let main_commit = tip(&base, &work, "HEAD");
    let (p_main, v_main) = both("main");
    // A branch with other content.
    git_in(&base, &work, &["checkout", "-q", "-b", "feat/x"]);
    commit_file_in(&base, &work, "docs/extra.md", "# Extra\n", "[no-ref] extra");
    let (p_branch, v_branch) = both("branch");
    // An uncommitted edit.
    std::fs::write(work.join("docs/overview.md"), "# Edited\n").unwrap();
    let (p_live, v_live) = both("uncommitted");
    let ids = [id_of(&v_main), id_of(&v_branch), id_of(&v_live)];
    assert_eq!(
        ids.iter().collect::<std::collections::BTreeSet<_>>().len(),
        3
    );
    let texts: Vec<String> = [&p_main, &p_branch, &p_live]
        .iter()
        .map(|p| {
            serde_json::from_str::<serde_json::Value>(p.trim()).unwrap()["text"]
                .as_str()
                .unwrap()
                .to_string()
        })
        .collect();
    assert_eq!(
        texts
            .iter()
            .collect::<std::collections::BTreeSet<_>>()
            .len(),
        3
    );
    assert_eq!(texts[0], main_commit);
    // Main's position, asked for from the branch with nothing checked out, gives main's ID.
    let there = good(&["--json", "view", "docs", "--at", &main_commit]);
    assert_eq!(id_of(&there), ids[0]);
    assert_eq!(tip(&base, &work, "HEAD"), tip(&base, &work, "feat/x"));
    // The library's proof agrees on the same repository.
    let table = kanbanr_core::views::proof(
        &work,
        "shop",
        "f",
        "docs/guide.md",
        &[Some("main"), Some("feat/x"), None],
        "docs",
        60,
    )
    .unwrap();
    assert!(table.ok, "{}", table.render());
    let _ = std::fs::remove_dir_all(&base);
}

/// A scratch board under `temp_dir` (never the repository, L-41) with MS-001, MS-002, MS-010.
fn milestone_order_board(tag: &str) -> (PathBuf, PathBuf) {
    let base = std::env::temp_dir().join(format!("kanbanr-msorder-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let data = base.join("data");
    let home = base.join("home");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(&data).unwrap();
    let run = |args: &[&str]| {
        let o = Command::new(cli())
            .args(["--project", "ord"])
            .args(args)
            .env("HOME", &home)
            .env_remove("CLAUDE_CONFIG_DIR")
            .env("KANBANR_DATA_DIR", &data)
            .env_remove("KANBANR_SERVER_URL")
            .env_remove("KANBANR_LOCAL")
            .output()
            .expect("run kanbanr CLI");
        assert!(
            o.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&o.stderr)
        );
    };
    run(&["identity", "--name", "Tester", "--email", "t@example.com"]);
    run(&["project", "init", "ord", "--description", "order"]);
    for code in ["MS-001", "MS-002", "MS-010"] {
        run(&["milestone", "add", "--name", "M", "--code", code]);
    }
    (data, home)
}

fn milestone_list_codes(data: &Path, home: &Path, extra: &[&str], json: bool) -> Vec<String> {
    assert!(
        // path-compare: ok, the L-41 guard: the scratch folder is built from the same unresolved temp_dir()
        data.starts_with(std::env::temp_dir()),
        "the board must be the test's own"
    );
    let mut args = vec!["--project", "ord"];
    if json {
        args.push("--json");
    }
    args.extend(["milestone", "list"]);
    args.extend(extra);
    let o = Command::new(cli())
        .args(&args)
        .env("HOME", home)
        .env_remove("CLAUDE_CONFIG_DIR")
        .env("KANBANR_DATA_DIR", data)
        .env_remove("KANBANR_SERVER_URL")
        .env_remove("KANBANR_LOCAL")
        .output()
        .expect("run kanbanr CLI");
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let out = String::from_utf8_lossy(&o.stdout).into_owned();
    if json {
        let v: serde_json::Value = serde_json::from_str(&out).unwrap();
        v.as_array()
            .unwrap()
            .iter()
            .map(|m| m["code"].as_str().unwrap().to_string())
            .collect()
    } else {
        out.lines()
            .map(|l| l.split_whitespace().next().unwrap().to_string())
            .collect()
    }
}

/// FTR-031 R-1.
#[test]
fn milestone_list_is_newest_first_in_text_and_json() {
    let (data, home) = milestone_order_board("new");
    let want = ["MS-010", "MS-002", "MS-001"];
    assert_eq!(milestone_list_codes(&data, &home, &[], false), want);
    assert_eq!(milestone_list_codes(&data, &home, &[], true), want);
}

/// FTR-031 R-2.
#[test]
fn milestone_list_oldest_first_gives_the_old_order() {
    let (data, home) = milestone_order_board("old");
    let want = ["MS-001", "MS-002", "MS-010"];
    assert_eq!(
        milestone_list_codes(&data, &home, &["--oldest-first"], false),
        want
    );
    assert_eq!(
        milestone_list_codes(&data, &home, &["--oldest-first"], true),
        want
    );
}

/// FTR-036: a write stamps the board's writer record in the write's own commit, and only when the
/// record moves.
#[test]
fn a_board_write_stamps_the_writer() {
    let base = std::env::temp_dir().join(format!("kanbanr-writer-stamp-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let data = base.join("data");
    let home = base.join("home");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(&data).unwrap();
    // The board is this test's own, not the repository's (L-41).
    assert!(
        std::fs::canonicalize(&data)
            .unwrap()
            .starts_with(std::fs::canonicalize(std::env::temp_dir()).unwrap())
    );

    let ok = |args: &[&str]| {
        let o = Command::new(cli())
            .args(args)
            .env("HOME", &home)
            .env_remove("CLAUDE_CONFIG_DIR")
            .env("KANBANR_DATA_DIR", &data)
            .env_remove("KANBANR_SERVER_URL")
            .env_remove("KANBANR_LOCAL")
            .output()
            .expect("run kanbanr CLI");
        assert!(
            o.status.success(),
            "cmd {args:?} failed: {}",
            String::from_utf8_lossy(&o.stderr)
        );
    };
    let git = |args: &[&str]| -> String {
        let o = Command::new("git")
            .args(args)
            .current_dir(&data)
            .output()
            .expect("run git");
        String::from_utf8_lossy(&o.stdout).to_string()
    };

    ok(&["identity", "--name", "Tester", "--email", "t@example.com"]);
    ok(&[
        "--project",
        "demo",
        "project",
        "init",
        "demo",
        "--description",
        "stamp",
    ]);
    let file = data.join("writer.yaml");
    assert!(file.exists(), "the first write stamps the writer");
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(
        text.contains(&format!("version: {}", env!("CARGO_PKG_VERSION"))),
        "{text}"
    );
    let first = git(&["show", "--name-only", "--format=", "HEAD"]);
    assert!(
        first.lines().any(|l| l == "writer.yaml"),
        "in the write's own commit: {first}"
    );

    ok(&[
        "--project",
        "demo",
        "milestone",
        "add",
        "--name",
        "M",
        "--description",
        "second write",
    ]);
    let second = git(&["show", "--name-only", "--format=", "HEAD"]);
    assert!(!second.is_empty(), "the second write committed");
    assert!(
        !second.lines().any(|l| l == "writer.yaml"),
        "no churn when nothing moved: {second}"
    );
    let _ = std::fs::remove_dir_all(&base);
}

/// DEF-068 R-1, R-2: a `python -m unittest -v` run records its tests under the dotted names
/// unittest prints, and a test run the hook cannot read is named to Claude in the hook's answer.
#[test]
fn capture_reads_unittest_and_says_when_a_run_reads_nothing() {
    let base = std::env::temp_dir().join(format!("kanbanr-unittest-e2e-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let home = base.join("home");
    let work = base.join("code").join("shop");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(&work).unwrap();

    let exec = |args: &[&str], stdin: Option<&str>| -> Output {
        let mut cmd = Command::new(cli());
        cmd.args(args)
            .current_dir(&work)
            .env("HOME", &home)
            .env_remove("CLAUDE_CONFIG_DIR")
            .env_remove("KANBANR_DATA_DIR")
            .env_remove("KANBANR_PROJECT");
        match stdin {
            None => {
                cmd.stdin(std::process::Stdio::null());
                cmd.output().expect("run kanbanr CLI")
            }
            Some(text) => {
                use std::io::Write;
                cmd.stdin(std::process::Stdio::piped())
                    .stdout(std::process::Stdio::piped())
                    .stderr(std::process::Stdio::piped());
                let mut child = cmd.spawn().expect("spawn kanbanr CLI");
                child
                    .stdin
                    .as_mut()
                    .unwrap()
                    .write_all(text.as_bytes())
                    .unwrap();
                child.wait_with_output().expect("run kanbanr CLI")
            }
        }
    };
    let run = |args: &[&str]| -> String {
        let o = exec(args, None);
        assert!(
            o.status.success(),
            "cmd {args:?} failed: {}",
            String::from_utf8_lossy(&o.stderr)
        );
        String::from_utf8_lossy(&o.stdout).to_string()
    };

    run(&[
        "init",
        "shop",
        "--author",
        "A",
        "--email",
        "a@x",
        "--no-hooks",
    ]);
    // The board is this test's own, never the repository's (L-41).
    let board = PathBuf::from(run(&["where"]).trim());
    assert!(
        board
            .canonicalize()
            .unwrap()
            .starts_with(base.canonicalize().unwrap()),
        "{board:?}"
    );
    run(&["milestone", "add", "--name", "M", "--code", "MS-001"]);
    run(&[
        "feature",
        "add",
        "--title",
        "Basket",
        "--milestone",
        "MS-001",
    ]);
    let def = base.join("def.yaml");
    std::fs::write(
        &def,
        "statement: Keep a basket's items\n\
         requirements:\n  - kind: functional\n    text: \"WHEN an item is added, THE SYSTEM SHALL keep it.\"\n\
         \x20   tests:\n      - name: tests.test_basket.BasketTests.test_add\n        kind: unit\n        state: planned\n",
    )
    .unwrap();
    run(&[
        "feature",
        "define",
        "FEAT-001",
        "--file",
        def.to_str().unwrap(),
    ]);

    // unittest writes its verbose lines to stderr; the hook reads them under the dotted name.
    let payload = serde_json::json!({
        "tool_name": "Bash",
        "tool_input": {"command": "python3 -m unittest -v"},
        "tool_response": {
            "stdout": "",
            "stderr": "test_add (tests.test_basket.BasketTests.test_add) ... ok\n",
        },
    })
    .to_string();
    let captured = exec(&["capture"], Some(&payload));
    assert!(
        captured.status.success(),
        "capture failed: {}",
        String::from_utf8_lossy(&captured.stderr)
    );
    assert!(
        captured.stdout.is_empty(),
        "a run that recorded something gets no notice: {}",
        String::from_utf8_lossy(&captured.stdout)
    );
    let shown = run(&["feature", "show", "FEAT-001"]);
    assert!(
        shown.contains("- [x] `tests.test_basket.BasketTests.test_add`"),
        "{shown}"
    );

    // Without -v unittest prints dots: nothing is recorded, and the hook says so to Claude.
    let payload = serde_json::json!({
        "tool_name": "Bash",
        "tool_input": {"command": "python3 -m unittest"},
        "tool_response": {"stdout": "", "stderr": ".\n----\nRan 1 test in 0.001s\n\nOK\n"},
    })
    .to_string();
    let quiet = exec(&["capture"], Some(&payload));
    assert!(
        quiet.status.success(),
        "{}",
        String::from_utf8_lossy(&quiet.stderr)
    );
    assert!(
        !String::from_utf8_lossy(&quiet.stderr).contains("recorded"),
        "{}",
        String::from_utf8_lossy(&quiet.stderr)
    );
    let answer: serde_json::Value = serde_json::from_slice(&quiet.stdout).unwrap_or_else(|e| {
        panic!("{e}: {}", String::from_utf8_lossy(&quiet.stdout));
    });
    assert_eq!(answer["hookSpecificOutput"]["hookEventName"], "PostToolUse");
    let context = answer["hookSpecificOutput"]["additionalContext"]
        .as_str()
        .unwrap();
    assert!(context.contains("python -m unittest -v"), "{context}");

    // A command that runs no tests gets nothing.
    let payload = serde_json::json!({
        "tool_name": "Bash",
        "tool_input": {"command": "ls"},
        "tool_response": {"stdout": "", "stderr": ""},
    })
    .to_string();
    let none = exec(&["capture"], Some(&payload));
    assert!(none.status.success());
    assert!(
        none.stdout.is_empty(),
        "{}",
        String::from_utf8_lossy(&none.stdout)
    );
    let _ = std::fs::remove_dir_all(&base);
}

/// DEF-076 R-2: a manual result for an item before its build stage is refused with the sentence,
/// from `kanbanr test` and from a batch's `test.state` op; nothing is kept under `manual/` and the
/// test stays planned. At the build stage the same result is recorded.
#[test]
fn a_manual_result_for_an_item_before_its_build_stage_is_refused() {
    let base = std::env::temp_dir().join(format!("kanbanr-def076-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let work = base.join("work");
    std::fs::create_dir_all(&work).unwrap();
    // The board is the test's own, under the temp folder (L-41).
    assert!(
        work.canonicalize()
            .unwrap()
            .starts_with(std::env::temp_dir().canonicalize().unwrap())
    );
    let ok = |o: Output| {
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        String::from_utf8_lossy(&o.stdout).to_string()
    };
    ok(run_in(
        &base,
        &work,
        &[
            "init",
            "shop",
            "--author",
            "A",
            "--email",
            "a@x",
            "--no-hooks",
        ],
    ));
    ok(run_in(
        &base,
        &work,
        &["milestone", "add", "--name", "M", "--code", "MS-001"],
    ));
    ok(run_in(
        &base,
        &work,
        &["feature", "add", "--title", "Cart", "--milestone", "MS-001"],
    ));
    let def = base.join("def.yaml");
    std::fs::write(
        &def,
        "statement: Keep a cart\nrequirements:\n  - id: R-1\n    text: WHEN a cart is edited, THE SYSTEM SHALL save it\n    tests:\n      - name: 'manual: the person judges whether the cart reads clearly'\n        kind: manual\n",
    )
    .unwrap();
    ok(run_in(
        &base,
        &work,
        &[
            "feature",
            "define",
            "FEAT-001",
            "--file",
            def.to_str().unwrap(),
        ],
    ));
    let sentence = "FEAT-001 is at Planned: its manual check opens at In Progress, once the code \
                    it checks exists. Record it then.";
    let test = "manual: the person judges whether the cart reads clearly";
    let refused = run_in(&base, &work, &["test", "FEAT-001", "R-1", test, "green"]);
    assert!(!refused.status.success());
    let err = String::from_utf8_lossy(&refused.stderr);
    assert!(err.contains(sentence), "{err}");
    // A batch's test.state op is refused the same way.
    let bundle = base.join("bundle.json");
    std::fs::write(
        &bundle,
        format!(
            r#"{{"operations":[{{"op":"test.state","feature":"FEAT-001","requirement":"R-1","test":"{test}","state":"green"}}]}}"#
        ),
    )
    .unwrap();
    let refused = run_in(&base, &work, &["batch", "--file", bundle.to_str().unwrap()]);
    assert!(!refused.status.success());
    let err = String::from_utf8_lossy(&refused.stderr);
    assert!(err.contains(sentence), "{err}");
    // Nothing kept, and the test is still planned.
    fn manual_dirs(dir: &std::path::Path, found: &mut Vec<std::path::PathBuf>) {
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let p = e.path();
            if p.is_dir() {
                if p.file_name().is_some_and(|n| n == "manual") {
                    found.push(p.clone());
                }
                manual_dirs(&p, found);
            }
        }
    }
    let mut found = Vec::new();
    manual_dirs(&base, &mut found);
    for d in &found {
        assert_eq!(std::fs::read_dir(d).unwrap().count(), 0, "{d:?}");
    }
    let json = ok(run_in(&base, &work, &["check", "FEAT-001", "--json"]));
    let v: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert_eq!(v[0]["open_manual"][0], format!("R-1: {test}"));
    // Setting it back to planned is never refused.
    ok(run_in(
        &base,
        &work,
        &["test", "FEAT-001", "R-1", test, "planned"],
    ));
    let _ = std::fs::remove_dir_all(&base);
}

/// DEF-034 R-4: a candidate taken by mistake is stepped back from the CLI — `--reason` is
/// required, the text says what was undone, by whom, where the release is now and which branch
/// went with the commits kanbanr wrote on it — and the branch and the stage are gone.
#[test]
fn release_undo_steps_a_mistaken_candidate_back_from_the_cli() {
    let (base, work) = release_scratch("release-undo");
    let ok = |o: Output| {
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        String::from_utf8(o.stdout).unwrap()
    };
    // The board is this test's own, under the temporary folder (L-41).
    let board = std::path::PathBuf::from(ok(run_in(&base, &work, &["where"])).trim());
    let (board_c, base_c) = (board.canonicalize().unwrap(), base.canonicalize().unwrap());
    assert!(
        board_c.starts_with(&base_c),
        "{board:?} is not under {base:?}"
    );
    let branch_there = || {
        !ok(git_in(
            &base,
            &work,
            &["branch", "--list", "release/v1.0.0"],
        ))
        .trim()
        .is_empty()
    };

    let done = ok(run_in(&base, &work, &["release", "promote", "v1.0.0"]));
    assert!(done.contains("v1.0.0 -> candidate"), "{done}");
    assert!(branch_there());

    // --reason is required.
    let refused = run_in(&base, &work, &["release", "undo", "v1.0.0"]);
    assert!(!refused.status.success());
    let err = String::from_utf8_lossy(&refused.stderr);
    assert!(err.contains("--reason"), "{err}");
    assert!(branch_there(), "a refused undo changes nothing");

    let said = ok(run_in(
        &base,
        &work,
        &[
            "release",
            "undo",
            "v1.0.0",
            "--reason",
            "promoted the wrong release",
        ],
    ));
    assert!(said.contains("v1.0.0: undid candidate (by A, "), "{said}");
    assert!(said.contains("); now at no stage"), "{said}");
    assert!(said.contains("deleted release/v1.0.0 ("), "{said}");
    assert!(said.contains("commit(s) kanbanr wrote: "), "{said}");
    assert!(!branch_there(), "the branch kanbanr made is gone");

    let list = ok(run_in(&base, &work, &["--json", "release", "list"]));
    let releases: serde_json::Value = serde_json::from_str(&list).unwrap();
    let r = &releases[0];
    assert_eq!(r["version"], "v1.0.0");
    assert_eq!(r["stage"].as_str().unwrap_or(""), "", "no stage: {r}");
    let last = r["stages"].as_array().unwrap().last().unwrap().clone();
    assert_eq!(last["undoes"], "candidate", "{last}");
    assert_eq!(last["reason"], "promoted the wrong release", "{last}");

    // The newest change is now the undo: it is not undone again.
    let again = run_in(
        &base,
        &work,
        &["release", "undo", "v1.0.0", "--reason", "again"],
    );
    assert!(!again.status.success());
    let err = String::from_utf8_lossy(&again.stderr);
    assert!(err.contains("already an undo"), "{err}");
    let _ = std::fs::remove_dir_all(&base);
}

// ---- one spelling for tags (MNT-009) ----

/// The board file of `code`, wherever its status folder is.
fn mnt009_feature_file(base: &std::path::Path, code: &str) -> std::path::PathBuf {
    fn find(dir: &std::path::Path, name: &str) -> Option<std::path::PathBuf> {
        for e in std::fs::read_dir(dir).ok()?.flatten() {
            let p = e.path();
            if p.is_dir() {
                if let Some(found) = find(&p, name) {
                    return Some(found);
                }
            } else if p.file_name().is_some_and(|n| n == name) {
                return Some(p);
            }
        }
        None
    }
    find(&base.join("code"), &format!("{code}.yaml")).expect("the item's board file")
}

/// MNT-009 R-1: a tag added through `feature define` is stored in its canonical spelling; a tag
/// carried unchanged from the stored definition is kept as stored, and the approval stays current.
#[test]
fn feature_define_stores_the_canonical_iso_spelling() {
    let (base, work) = togaf_scratch("mnt009-iso");
    let ok = |o: Output| {
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        String::from_utf8(o.stdout).unwrap()
    };
    ok(run_in(
        &base,
        &work,
        &[
            "init",
            "shop",
            "--author",
            "A",
            "--email",
            "a@x",
            "--no-hooks",
        ],
    ));
    assert_board_is_scratch(&base, &work);
    ok(run_in(
        &base,
        &work,
        &["milestone", "add", "--name", "M", "--code", "MS-001"],
    ));
    for title in ["Fast cart", "Old cart"] {
        ok(run_in(
            &base,
            &work,
            &["feature", "add", "--title", title, "--milestone", "MS-001"],
        ));
    }
    let definition = |tag: &str, other: &str| {
        format!(
            "statement: Answer quickly\n\
             requirements:\n  - kind: nfr\n    text: \"THE SYSTEM SHALL answer in 100 ms.\"\n\
             \x20   iso25010: [{tag}]\n\
             \x20   tests:\n      - name: cart::answers_fast\n        kind: unit\n        state: planned\n\
             \x20 - kind: functional\n    text: \"THE SYSTEM SHALL {other}.\"\n\
             \x20   tests:\n      - name: cart::keeps\n        kind: unit\n        state: planned\n"
        )
    };
    let file = base.join("def.yaml");
    let define = |code: &str, text: String| {
        std::fs::write(&file, text).unwrap();
        ok(run_in(
            &base,
            &work,
            &["feature", "define", code, "--file", file.to_str().unwrap()],
        ))
    };
    let approval = |code: &str| -> String {
        let out = ok(run_in(&base, &work, &["--json", "review", code]));
        let v: serde_json::Value = serde_json::from_str(&out).unwrap();
        let entry = if v.is_array() { v[0].clone() } else { v };
        entry["approval"].as_str().unwrap_or_default().to_string()
    };

    // A new tag, in any spelling, is stored canonical.
    define(
        "FEAT-001",
        definition("performance-efficiency", "keep a cart"),
    );
    let stored = std::fs::read_to_string(mnt009_feature_file(&base, "FEAT-001")).unwrap();
    assert!(stored.contains("Performance Efficiency"), "{stored}");
    assert!(!stored.contains("performance-efficiency"), "{stored}");
    ok(run_in(&base, &work, &["approve", "FEAT-001"]));
    // Redefined with an unrelated change on another requirement: the tag is unchanged.
    define(
        "FEAT-001",
        definition("Performance Efficiency", "keep a cart for a week"),
    );
    let stored = std::fs::read_to_string(mnt009_feature_file(&base, "FEAT-001")).unwrap();
    assert!(stored.contains("Performance Efficiency"), "{stored}");

    // A tag stored in the other spelling before MNT-009 is kept when carried unchanged, and the
    // item's approval does not lapse over it (Q1, ADR-0015).
    define(
        "FEAT-002",
        definition("Performance Efficiency", "keep a cart"),
    );
    let path = mnt009_feature_file(&base, "FEAT-002");
    let text = std::fs::read_to_string(&path).unwrap();
    std::fs::write(
        &path,
        text.replace("Performance Efficiency", "Performance efficiency"),
    )
    .unwrap();
    ok(run_in(&base, &work, &["approve", "FEAT-002"]));
    assert_eq!(approval("FEAT-002"), "current");
    define(
        "FEAT-002",
        definition("Performance efficiency", "keep a cart"),
    );
    let stored = std::fs::read_to_string(&path).unwrap();
    assert!(stored.contains("Performance efficiency"), "{stored}");
    assert!(!stored.contains("Performance Efficiency"), "{stored}");
    assert_eq!(approval("FEAT-002"), "current");
    let _ = std::fs::remove_dir_all(&base);
}

/// MNT-009 R-3: `adr new` refuses a column outside the Zachman six, naming them, and writes
/// nothing.
#[test]
fn adr_new_refuses_an_unknown_zachman_column() {
    let (base, work) = togaf_scratch("mnt009-adr");
    let ok = |o: Output| {
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        String::from_utf8(o.stdout).unwrap()
    };
    ok(run_in(
        &base,
        &work,
        &[
            "init",
            "shop",
            "--author",
            "A",
            "--email",
            "a@x",
            "--no-hooks",
        ],
    ));
    assert_board_is_scratch(&base, &work);
    let refused = run_in(&base, &work, &["adr", "new", "X", "--zachman", "Data"]);
    assert!(!refused.status.success(), "an unknown column is refused");
    let err = String::from_utf8_lossy(&refused.stderr);
    assert!(err.contains("What, How, Where, Who, When, Why"), "{err}");
    let listed = ok(run_in(&base, &work, &["adr", "list"]));
    assert!(!listed.contains("ADR-0001"), "nothing written: {listed}");
    // A known column in another case is accepted and stored canonical.
    let made = ok(run_in(
        &base,
        &work,
        &["adr", "new", "Y", "--zachman", "how"],
    ));
    assert!(made.contains("ADR-0001"), "{made}");
    let _ = std::fs::remove_dir_all(&base);
}

/// A temp board for the session summary (L-41): a git repo with a first commit and `init` under
/// the system temp dir, asserted to be the test's own before anything is written to it.
fn recover_scratch(tag: &str) -> (std::path::PathBuf, std::path::PathBuf) {
    let (base, work) = togaf_scratch(tag);
    assert!(
        base.canonicalize()
            .unwrap()
            .starts_with(std::env::temp_dir().canonicalize().unwrap()),
        "the board is the test's own, under the temp dir"
    );
    let ok = |o: Output| {
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        o
    };
    ok(git_in(&base, &work, &["init", "--initial-branch=main"]));
    ok(git_in(
        &base,
        &work,
        &[
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            "[no-ref] initial commit",
        ],
    ));
    ok(run_in(
        &base,
        &work,
        &[
            "init",
            "shop",
            "--author",
            "A",
            "--email",
            "a@x",
            "--no-hooks",
        ],
    ));
    let board = std::fs::canonicalize(work.join("..").join("shop.kanbanr")).unwrap();
    assert!(board.starts_with(base.canonicalize().unwrap()), "{board:?}");
    (base, work)
}

/// DEF-093 R-1, R-2, R-5: on a board of 400 items (300 Completed, 85 Planned, 10 In Progress, 5
/// awaiting approval) `kanbanr recover` stays within the 8000-byte default, names every item in
/// progress and no planned one, points at `kanbanr board` and `kanbanr ready`, and costs no more
/// than a few whole-board reads (DEF-129: not a fixed time, which a slow runner breaks);
/// `--budget 3000` stays within 3000.
// time-budget: the session summary against the board read
#[test]
fn the_session_summary_of_a_400_item_board_stays_under_budget() {
    let (base, work) = recover_scratch("def093-400");
    let ok = |o: Output| {
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        o
    };
    // A workflow without gates, so one batch can put every item where the fixture needs it.
    let process = base.join("process.yaml");
    std::fs::write(
        &process,
        "statuses: [Planned, In Progress, Completed]\n\
         default_state: Planned\n\
         displayed_states: [Planned, In Progress, Completed]\n\
         terminal_states: [Completed]\n\
         transitions:\n  Planned: [In Progress]\n  In Progress: [Completed, Planned]\n  Completed: [In Progress]\n",
    )
    .unwrap();
    ok(run_in(
        &base,
        &work,
        &[
            "config",
            "workflow",
            "--from-file",
            process.to_str().unwrap(),
        ],
    ));
    // FEAT-001..300 Completed, FEAT-301..310 In Progress, FEAT-311..395 Planned, and
    // FEAT-396..400 Planned with a definition nobody has approved yet.
    let mut ops = vec![serde_json::json!({"op": "milestone.add", "ref": "m", "name": "M"})];
    for n in 0..400 {
        let mut op = serde_json::json!({
            "op": "feature.add",
            "ref": format!("f{n}"),
            "title": format!("Item {n:03} with a title of a realistic length for a board"),
            "milestone": "m",
        });
        if n >= 395 {
            op["definition"] = serde_json::json!({"statement": "It matters"});
        }
        ops.push(op);
    }
    for n in 0..310 {
        ops.push(
            serde_json::json!({"op": "feature.move", "code": format!("f{n}"), "to": "In Progress"}),
        );
    }
    for n in 0..300 {
        ops.push(
            serde_json::json!({"op": "feature.move", "code": format!("f{n}"), "to": "Completed"}),
        );
    }
    let bundle = base.join("bundle.json");
    std::fs::write(
        &bundle,
        serde_json::to_string(&serde_json::json!({ "operations": ops })).unwrap(),
    )
    .unwrap();
    ok(run_in(
        &base,
        &work,
        &["batch", "--file", bundle.to_str().unwrap()],
    ));
    let started = std::time::Instant::now();
    let board = ok(run_in(&base, &work, &["board"]));
    let board_took = started.elapsed();
    assert!(
        board.stdout.len() > 20_000,
        "the whole board is too big to print"
    );

    let started = std::time::Instant::now();
    let out = ok(run_in(&base, &work, &["recover"]));
    let took = started.elapsed();
    let text = String::from_utf8_lossy(&out.stdout).to_string();
    assert!(text.len() <= 8000, "{} bytes:\n{text}", text.len());
    // Measured against the full board read on the same machine, not a fixed time: a slow runner
    // (Windows' debug build took 2.3 s) slows both alike (DEF-129). Recover also reads git history
    // and the lessons, about three times the board read on Linux; five times plus a second catches
    // a summary that has started reading the board over and over, not a slow machine.
    assert!(
        took <= board_took * 5 + std::time::Duration::from_secs(1),
        "recover took {took:?} against {board_took:?} for the whole board"
    );
    for n in 301..=310 {
        assert!(
            text.contains(&format!("FEAT-{n:03}")),
            "FEAT-{n} missing:\n{text}"
        );
    }
    for n in 311..=395 {
        assert!(
            !text.contains(&format!("FEAT-{n:03}")),
            "FEAT-{n} listed:\n{text}"
        );
    }
    assert!(text.contains("`kanbanr board`") && text.contains("`kanbanr ready`"));
    assert!(text.contains("### In progress (10)"), "{text}");
    assert!(text.contains("5 item(s) to approve or sign off"), "{text}");

    let json = ok(run_in(&base, &work, &["--json", "recover"]));
    let v: serde_json::Value = serde_json::from_slice(&json.stdout).unwrap();
    assert_eq!(v["form"], "brief");
    assert_eq!(v["bytes"].as_u64().unwrap() as usize, text.len());

    let tight = ok(run_in(&base, &work, &["recover", "--budget", "3000"]));
    assert!(tight.stdout.len() <= 3000, "{} bytes", tight.stdout.len());
    let tight = String::from_utf8_lossy(&tight.stdout);
    assert!((301..=310).all(|n| tight.contains(&format!("FEAT-{n:03}"))));
    let _ = std::fs::remove_dir_all(&base);
}

/// DEF-104 R-4: the session summary counts only the person's decisions: items whose every decision
/// a delegation in force holds are named as Claude's, under their delegation, not listed to approve.
/// The person grants from the terminal; the board is the test's own (L-41).
#[test]
fn session_start_counts_only_the_persons_decisions() {
    let (base, work) = recover_scratch("def104-held");
    let ok = |o: Output| {
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        o
    };
    let text = |o: &Output| String::from_utf8_lossy(&o.stdout).to_string();
    let mut ops = vec![serde_json::json!({"op": "milestone.add", "ref": "m", "name": "M"})];
    for n in 0..3 {
        ops.push(serde_json::json!({
            "op": "feature.add",
            "ref": format!("f{n}"),
            "title": format!("Item {n}"),
            "milestone": "m",
            "definition": {"statement": "It matters"},
        }));
    }
    let bundle = base.join("bundle.json");
    std::fs::write(
        &bundle,
        serde_json::to_string(&serde_json::json!({ "operations": ops })).unwrap(),
    )
    .unwrap();
    ok(run_in(
        &base,
        &work,
        &["batch", "--file", bundle.to_str().unwrap()],
    ));
    let before = text(&ok(run_in(&base, &work, &["recover"])));
    assert!(
        before.contains("3 item(s) and 0 proposed decision(s)"),
        "{before}"
    );
    assert!(!before.contains("The agent holds"), "{before}");

    // Claude proposes approving FEAT-001 and FEAT-002; the person grants it and sets delegated mode.
    ok(in_session(
        &base,
        &work,
        &[
            "decisions",
            "propose",
            "--verdict",
            "approve",
            "--item",
            "FEAT-001",
            "--item",
            "FEAT-002",
        ],
    ));
    ok(run_in(&base, &work, &["decisions", "grant", "DLG-001"]));
    ok(run_in(&base, &work, &["decisions", "mode", "delegated"]));
    let after = text(&ok(run_in(&base, &work, &["recover"])));
    assert!(
        after.contains("1 item(s) and 0 proposed decision(s)"),
        "only FEAT-003 is the person's:\n{after}"
    );
    assert!(
        after.contains("The agent holds 2 decision(s) under DLG-001 (2)"),
        "{after}"
    );
    let _ = std::fs::remove_dir_all(&base);
}

/// DEF-093 R-3: a fresh project's summary keeps the 0.7.0 form: its header, `### Board` then
/// `### Recent activity`, the closing paragraph, and no brief-form sections.
#[test]
fn an_empty_boards_session_summary_keeps_its_full_form() {
    let (base, work) = recover_scratch("def093-empty");
    let out = run_in(&base, &work, &["recover"]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(
        text.starts_with("## kanbanr — recovered project state (SessionStart)\n\n"),
        "{text}"
    );
    let board = text.find("### Board\n").expect("### Board");
    let activity = text
        .find("### Recent activity\n")
        .expect("### Recent activity");
    assert!(board < activity, "{text}");
    assert!(
        text.trim_end()
            .ends_with("asks for it in the project folder._"),
        "{text}"
    );
    assert!(text.contains("Resume from the board above"), "{text}");
    assert!(!text.contains("### In progress"), "{text}");
    assert!(!text.contains("### Read more"), "{text}");
    let _ = std::fs::remove_dir_all(&base);
}

/// DEF-034 R-1: `kanbanr release list` prints releases newest first by version, in its text and
/// in `--json`, whatever order they were added in; a version that does not parse comes after
/// every parsed one, and a pre-release just before its release.
#[test]
fn release_list_prints_newest_first() {
    let (base, work) = togaf_scratch("release-list-order");
    let ok = |o: Output| {
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        String::from_utf8(o.stdout).unwrap()
    };
    ok(run_in(
        &base,
        &work,
        &[
            "init",
            "shop",
            "--author",
            "A",
            "--email",
            "a@x",
            "--no-hooks",
        ],
    ));
    // The board is this test's own, under the temporary folder (L-41).
    let board = std::path::PathBuf::from(ok(run_in(&base, &work, &["where"])).trim());
    let (board_c, base_c) = (board.canonicalize().unwrap(), base.canonicalize().unwrap());
    assert!(
        board_c.starts_with(&base_c),
        "{board:?} is not under {base:?}"
    );
    ok(run_in(
        &base,
        &work,
        &[
            "config",
            "cadence",
            "--releases",
            "on",
            "--git-model",
            "off",
        ],
    ));
    for v in [
        "v0.3.0",
        "v0.2.1",
        "v0.10.0",
        "v0.5.1",
        "next",
        "v0.5.0-rc.1",
        "v0.5.0",
    ] {
        ok(run_in(&base, &work, &["release", "add", v]));
    }
    let want = [
        "v0.10.0",
        "v0.5.1",
        "v0.5.0",
        "v0.5.0-rc.1",
        "v0.3.0",
        "v0.2.1",
        "next",
    ];

    let text = ok(run_in(&base, &work, &["release", "list"]));
    let printed: Vec<&str> = text
        .lines()
        .filter_map(|l| l.split_whitespace().next())
        .collect();
    assert_eq!(printed, want, "{text}");

    let json = ok(run_in(&base, &work, &["--json", "release", "list"]));
    let releases: serde_json::Value = serde_json::from_str(&json).unwrap();
    let listed: Vec<&str> = releases
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["version"].as_str().unwrap())
        .collect();
    assert_eq!(listed, want, "{json}");
    let _ = std::fs::remove_dir_all(&base);
}

/// FTR-059 R-3: in the DEF-083 shape, on main with the git model on, `kanbanr git guard` judges
/// `rtk git commit -m wip` (a command-rewriting hook's wrapper) exactly as it judges the bare
/// `git commit -m wip`: denied, with the same reason.
#[test]
fn a_wrapped_commit_is_judged_by_the_guard_like_a_bare_one() {
    let base = std::env::temp_dir().join(format!("kanbanr-wrapped-e2e-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let home = base.join("home");
    let work = base.join("code").join("app");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(&work).unwrap();

    let git = |args: &[&str]| -> Output {
        Command::new("git")
            .args(args)
            .current_dir(&work)
            .env("HOME", &home)
            .env("GIT_AUTHOR_NAME", "T")
            .env("GIT_AUTHOR_EMAIL", "t@x")
            .env("GIT_COMMITTER_NAME", "T")
            .env("GIT_COMMITTER_EMAIL", "t@x")
            .output()
            .expect("run git")
    };
    let run = |args: &[&str]| -> String {
        let o = Command::new(cli())
            .args(args)
            .current_dir(&work)
            .env("HOME", &home)
            .env_remove("CLAUDE_CONFIG_DIR")
            .env_remove("KANBANR_DATA_DIR")
            .env_remove("KANBANR_PROJECT")
            .stdin(std::process::Stdio::null())
            .output()
            .expect("run kanbanr CLI");
        assert!(
            o.status.success(),
            "cmd {args:?} failed: {}",
            String::from_utf8_lossy(&o.stderr)
        );
        String::from_utf8_lossy(&o.stdout).to_string()
    };
    let guard = |command: &str| -> String {
        let mut c = Command::new(cli());
        c.args(["git", "guard"])
            .current_dir(&work)
            .env("HOME", &home)
            .env_remove("CLAUDE_CONFIG_DIR")
            .env_remove("KANBANR_DATA_DIR")
            .env_remove("KANBANR_PROJECT")
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped());
        let mut child = c.spawn().unwrap();
        use std::io::Write as _;
        child
            .stdin
            .take()
            .unwrap()
            .write_all(
                serde_json::json!({"tool_input": {"command": command}, "cwd": work})
                    .to_string()
                    .as_bytes(),
            )
            .unwrap();
        String::from_utf8(child.wait_with_output().unwrap().stdout).unwrap()
    };

    assert!(
        git(&["init", "-q", "--initial-branch=main"])
            .status
            .success()
    );
    assert!(
        git(&["commit", "-q", "--allow-empty", "-m", "the project"])
            .status
            .success()
    );
    run(&[
        "init",
        "app",
        "--author",
        "A",
        "--email",
        "a@x",
        "--no-hooks",
    ]);
    // L-41: the board is this test's own, beside the scratch repository, before any write to it.
    let board = kanbanr_core::project::normalize(&base.join("code").join("app.kanbanr"));
    // path-compare: ok, the product prints the path it was given, from the same unresolved root
    assert_eq!(run(&["where"]).trim(), board.display().to_string());
    run(&["config", "workflow", "--preset", "togaf"]);
    let charter = base.join("charter.yaml");
    std::fs::write(
        &charter,
        "purpose: A cart that survives a closed tab\n\
         goals:\n  - id: G-1\n    statement: A returning shopper resumes\n",
    )
    .unwrap();
    run(&["charter", "set", "--file", charter.to_str().unwrap()]);
    std::fs::write(work.join("CLAUDE.md"), "# app\n").unwrap();
    run(&["claude", "sync"]);
    std::fs::write(work.join(".gitignore"), ".claude/settings.local.json\n").unwrap();
    assert!(
        git(&["add", ".kanbanr", "CLAUDE.md", ".gitignore"])
            .status
            .success()
    );
    assert!(
        git(&["commit", "-q", "-m", "[no-ref] initial setup"])
            .status
            .success()
    );
    run(&["config", "cadence", "--sprints", "on", "--releases", "on"]);
    let model = run(&["git", "model"]);
    assert!(model.contains("automation: on"), "{model}");

    // Work on main, staged.
    std::fs::create_dir_all(work.join("src")).unwrap();
    std::fs::write(work.join("src/x.txt"), "x\n").unwrap();
    assert!(git(&["add", "src/x.txt"]).status.success());

    let reason = |said: &str| -> String {
        let answer: serde_json::Value = serde_json::from_str(said)
            .unwrap_or_else(|e| panic!("{e}: the guard's answer: {said}"));
        assert_eq!(
            answer["hookSpecificOutput"]["permissionDecision"], "deny",
            "{said}"
        );
        answer["hookSpecificOutput"]["permissionDecisionReason"]
            .as_str()
            .unwrap_or_default()
            .to_string()
    };
    let bare = reason(&guard("git commit -m wip"));
    assert!(!bare.is_empty());
    let wrapped = reason(&guard("rtk git commit -m wip"));
    assert_eq!(
        wrapped, bare,
        "the wrapped commit is judged as the bare one"
    );
    let _ = std::fs::remove_dir_all(&base);
}

/// FTR-059 R-10: a test run through a wrapper that condenses its output (`rtk`) is named to
/// Claude in the capture hook's answer, both when nothing could be read and when only some
/// results were read; the same run through `rtk proxy`, which leaves the output alone, is read
/// and recorded with no notice.
#[test]
fn capture_says_when_a_wrapper_condensed_a_test_run() {
    let base = std::env::temp_dir().join(format!("kanbanr-condensed-e2e-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let home = base.join("home");
    let work = base.join("code").join("shop");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(&work).unwrap();

    let exec = |args: &[&str], stdin: Option<&str>| -> Output {
        let mut cmd = Command::new(cli());
        cmd.args(args)
            .current_dir(&work)
            .env("HOME", &home)
            .env_remove("CLAUDE_CONFIG_DIR")
            .env_remove("KANBANR_DATA_DIR")
            .env_remove("KANBANR_PROJECT");
        match stdin {
            None => {
                cmd.stdin(std::process::Stdio::null());
                cmd.output().expect("run kanbanr CLI")
            }
            Some(text) => {
                use std::io::Write;
                cmd.stdin(std::process::Stdio::piped())
                    .stdout(std::process::Stdio::piped())
                    .stderr(std::process::Stdio::piped());
                let mut child = cmd.spawn().expect("spawn kanbanr CLI");
                child
                    .stdin
                    .as_mut()
                    .unwrap()
                    .write_all(text.as_bytes())
                    .unwrap();
                child.wait_with_output().expect("run kanbanr CLI")
            }
        }
    };
    let run = |args: &[&str]| -> String {
        let o = exec(args, None);
        assert!(
            o.status.success(),
            "cmd {args:?} failed: {}",
            String::from_utf8_lossy(&o.stderr)
        );
        String::from_utf8_lossy(&o.stdout).to_string()
    };

    run(&[
        "init",
        "shop",
        "--author",
        "A",
        "--email",
        "a@x",
        "--no-hooks",
    ]);
    // The board is this test's own, never the repository's (L-41).
    let board = PathBuf::from(run(&["where"]).trim());
    assert!(
        board
            .canonicalize()
            .unwrap()
            .starts_with(base.canonicalize().unwrap()),
        "{board:?}"
    );
    run(&["milestone", "add", "--name", "M", "--code", "MS-001"]);
    run(&[
        "feature",
        "add",
        "--title",
        "Basket",
        "--milestone",
        "MS-001",
    ]);
    let def = base.join("def.yaml");
    std::fs::write(
        &def,
        "statement: Keep a basket's items\n\
         requirements:\n  - kind: functional\n    text: \"WHEN an item is added, THE SYSTEM SHALL keep it.\"\n\
         \x20   tests:\n      - name: a::b\n        kind: unit\n        state: planned\n",
    )
    .unwrap();
    run(&[
        "feature",
        "define",
        "FEAT-001",
        "--file",
        def.to_str().unwrap(),
    ]);
    let capture = |command: &str, stdout: &str| -> Output {
        let payload = serde_json::json!({
            "tool_name": "Bash",
            "tool_input": {"command": command},
            "tool_response": {"stdout": stdout, "stderr": ""},
        })
        .to_string();
        let o = exec(&["capture"], Some(&payload));
        assert!(
            o.status.success(),
            "capture failed: {}",
            String::from_utf8_lossy(&o.stderr)
        );
        o
    };
    let context = |o: &Output| -> String {
        let answer: serde_json::Value = serde_json::from_slice(&o.stdout).unwrap_or_else(|e| {
            panic!("{e}: {}", String::from_utf8_lossy(&o.stdout));
        });
        assert_eq!(answer["hookSpecificOutput"]["hookEventName"], "PostToolUse");
        answer["hookSpecificOutput"]["additionalContext"]
            .as_str()
            .unwrap()
            .to_string()
    };

    // Condensed to a summary: nothing read, and the notice names the wrapper.
    let summary = capture("rtk cargo test", "test result: ok. 12 passed\n");
    let said = context(&summary);
    assert!(said.contains("read no test result"), "{said}");
    assert!(
        said.contains("`rtk`") && said.contains("`rtk proxy"),
        "{said}"
    );
    assert!(run(&["feature", "show", "FEAT-001"]).contains("- [ ] `a::b`"));

    // Condensed to the failures: the one kept is recorded red, and the notice says how many.
    let failures = capture("rtk cargo test", "test a::b ... FAILED\n");
    let said = context(&failures);
    assert!(said.contains("`rtk`"), "{said}");
    assert!(said.contains("only 1 result(s)"), "{said}");
    assert!(!said.contains("read no test result"), "{said}");
    assert!(run(&["feature", "show", "FEAT-001"]).contains("- [~] `a::b`"));

    // Through `rtk proxy` the output is cargo's own: recorded green, and nothing to say.
    let proxied = capture(
        "rtk proxy cargo test",
        "running 1 test\ntest a::b ... ok\n\ntest result: ok. 1 passed; 0 failed\n",
    );
    assert!(
        proxied.stdout.is_empty(),
        "{}",
        String::from_utf8_lossy(&proxied.stdout)
    );
    assert!(run(&["feature", "show", "FEAT-001"]).contains("- [x] `a::b`"));
    let _ = std::fs::remove_dir_all(&base);
}

/// FTR-059 R-1, R-8: in a tracked project whose kanbanr git hooks were installed, another tool
/// writes its own `pre-commit` over kanbanr's, and another installer leaves `settings.json` with
/// only its own SessionStart entry. `kanbanr doctor` warns about both, `kanbanr git status` lists
/// the replaced hook under `hooks:`, and `kanbanr recover` holds the "kanbanr's hooks" section.
#[test]
fn doctor_git_status_and_recover_name_a_hook_another_tool_replaced() {
    let (base, work) = recover_scratch("ftr059-health");
    let ok = |o: Output| {
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        String::from_utf8_lossy(&o.stdout).to_string()
    };
    ok(run_in(&base, &work, &["git", "install-hooks"]));
    let status = ok(run_in(&base, &work, &["git", "status"]));
    assert!(status.contains("hooks:   installed"), "{status}");

    let hook = work.join(".git").join("hooks").join("pre-commit");
    std::fs::write(&hook, "#!/bin/sh\n# another tool's pre-commit\nexit 0\n").unwrap();
    std::fs::create_dir_all(work.join(".claude")).unwrap();
    std::fs::write(
        work.join(".claude").join("settings.json"),
        serde_json::json!({"hooks": {"SessionStart": [
            {"hooks": [{"type": "command", "command": "katalogr session-start"}]}
        ]}})
        .to_string(),
    )
    .unwrap();

    let doctor = ok(run_in(&base, &work, &["doctor"]));
    assert!(doctor.contains("Warnings"), "{doctor}");
    assert!(
        doctor.contains("is another tool's hook, so kanbanr's pre-commit check does not run")
            && doctor.contains("install-hooks --force")
            && doctor.contains("pre-commit.pre-kanbanr"),
        "{doctor}"
    );
    assert!(
        doctor.contains("kanbanr's Claude Code SessionStart hook is not registered")
            && doctor.contains("kanbanr hooks install"),
        "{doctor}"
    );

    let status = ok(run_in(&base, &work, &["git", "status"]));
    assert!(!status.contains("hooks:   installed"), "{status}");
    let lines: Vec<&str> = status.lines().collect();
    let at = lines
        .iter()
        .position(|l| l.trim_end() == "hooks:")
        .unwrap_or_else(|| panic!("no bare hooks: line\n{status}"));
    assert!(
        lines[at + 1].starts_with("  ") && lines[at + 1].contains("pre-commit"),
        "{status}"
    );
    assert!(
        !status.contains("Claude Code"),
        "git status names git hooks only\n{status}"
    );

    let recover = ok(run_in(&base, &work, &["recover"]));
    let at = recover
        .find("### kanbanr's hooks")
        .unwrap_or_else(|| panic!("no hooks section\n{recover}"));
    let section = &recover[at..];
    let git_line = section.find("pre-commit").expect("the git finding");
    let claude_line = section
        .find("kanbanr's Claude Code SessionStart hook")
        .expect("the Claude Code finding");
    assert!(git_line < claude_line, "git findings first\n{recover}");
    let _ = std::fs::remove_dir_all(&base);
}

/// DEF-126 R-5: when this kanbanr registers a hook the settings lack, the session summary says so
/// in one line, naming the command, `kanbanr hooks install` and a new session, and where the other
/// kanbanr hooks are (the user's: `--global`); with every hook registered it says nothing of it.
#[test]
fn the_session_summary_names_hooks_this_kanbanr_registers_that_are_missing() {
    let (base, work) = recover_scratch("def126-refresh");
    assert!(
        std::fs::canonicalize(&base)
            .unwrap()
            .starts_with(std::fs::canonicalize(std::env::temp_dir()).unwrap()),
        "the board is not the test's own"
    );
    let ok = |o: Output| {
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        String::from_utf8_lossy(&o.stdout).to_string()
    };
    let hook = |m: &str, c: &str| serde_json::json!({ "matcher": m, "hooks": [{ "type": "command", "command": c }] });
    let older = serde_json::json!({ "hooks": {
        "PreToolUse": [hook("Bash", "kanbanr git guard"), hook("Write|Edit", "kanbanr claude guard")],
        "PostToolUse": [hook("Bash", "kanbanr capture"), hook("AskUserQuestion", "kanbanr decisions heard")],
    }});
    let project_settings = work.join(".claude").join("settings.json");
    let user_settings = base.join("home").join(".claude").join("settings.json");
    std::fs::create_dir_all(project_settings.parent().unwrap()).unwrap();
    std::fs::create_dir_all(user_settings.parent().unwrap()).unwrap();
    let refresh_line = |recover: &str| -> Option<String> {
        recover
            .lines()
            .find(|l| l.contains("kanbanr's hooks are out of date"))
            .map(str::to_string)
    };

    // The project's settings, from an older kanbanr.
    std::fs::write(&project_settings, older.to_string()).unwrap();
    let recover = ok(run_in(&base, &work, &["recover"]));
    let line = refresh_line(&recover).unwrap_or_else(|| panic!("no refresh line\n{recover}"));
    assert!(
        line.contains("`kanbanr decisions asked` is not registered")
            && line.contains("Before you answer anything else, ask the person once")
            && line.contains("\"Refresh now (Recommended)\" and \"Not now\"")
            && line.contains("run `kanbanr hooks install`, then tell them to start a new session")
            && line.contains("in the project's settings")
            && !line.contains("--global"),
        "{line}"
    );
    assert_eq!(
        recover.matches("kanbanr's hooks are out of date").count(),
        1,
        "{recover}"
    );
    assert!(
        !recover.contains("not registered in any settings file"),
        "{recover}"
    );

    // The same hooks in the user's settings: the refresh goes there.
    std::fs::remove_file(&project_settings).unwrap();
    std::fs::write(&user_settings, older.to_string()).unwrap();
    let recover = ok(run_in(&base, &work, &["recover"]));
    let line = refresh_line(&recover).unwrap_or_else(|| panic!("no refresh line\n{recover}"));
    assert!(
        line.contains("in the user's settings")
            && line.contains("run `kanbanr hooks install --global`, then"),
        "{line}"
    );

    // Every hook registered: nothing is said of a refresh.
    let mut current = older.clone();
    current["hooks"]["PreToolUse"]
        .as_array_mut()
        .unwrap()
        .push(hook("AskUserQuestion", "kanbanr decisions asked"));
    std::fs::write(&user_settings, current.to_string()).unwrap();
    let recover = ok(run_in(&base, &work, &["recover"]));
    assert_eq!(refresh_line(&recover), None, "{recover}");
    let _ = std::fs::remove_dir_all(&base);
}

/// FTR-060 R-5: two task scopes build one item at once, each in its own worktree on its own task
/// branch: each records only its own task's state and commits only on its branch.
#[test]
fn two_task_scopes_build_one_item_on_separate_branches() {
    let fx = ScopeFx::new("task-scopes");
    let out = fx.ok(
        &fx.work,
        &["scope", "issue", "build", "FEAT-001", "--task", "T1"],
    );
    assert!(
        out.contains(
            "issued SC-001 (build, FEAT-001 TL-001/T1) — created feat/FEAT-001-cart--tl-001-t1"
        ),
        "{out}"
    );
    assert!(
        out.contains("This scope covers one task of FEAT-001, TL-001/T1: one"),
        "{out}"
    );
    let out = fx.ok(
        &fx.work,
        &["scope", "issue", "build", "FEAT-001", "--task", "TL-001/T2"],
    );
    assert!(
        out.contains("issued SC-002 (build, FEAT-001 TL-001/T2)"),
        "{out}"
    );
    let whole = fx.refused(&fx.work, &["scope", "issue", "build", "FEAT-001"]);
    assert!(
        whole.contains("a scope for the whole item is refused"),
        "{whole}"
    );

    let mut lanes = Vec::new();
    for (id, key, other, name) in [
        ("SC-001", "T1", "T2", "agent-t1"),
        ("SC-002", "T2", "T1", "agent-t2"),
    ] {
        let wt = fx.worktree(name);
        fx.ok(&wt, &["scope", "claim", id]);
        let branch = format!("feat/FEAT-001-cart--tl-001-{}", key.to_ascii_lowercase());
        assert_eq!(
            fx.ok_git(&wt, &["rev-parse", "--abbrev-ref", "HEAD"])
                .trim(),
            branch
        );
        let out = fx.ok(
            &wt,
            &["task", "state", "FEAT-001", "TL-001", key, "InProgress"],
        );
        assert!(out.contains(&format!("{key} -> InProgress")), "{out}");
        let refused = fx.refused(
            &wt,
            &["task", "state", "FEAT-001", "TL-001", other, "InProgress"],
        );
        assert!(
            refused.contains(&format!(
                "is on FEAT-001 TL-001/{other}; this scope covers FEAT-001 TL-001/{key} only"
            )),
            "{refused}"
        );
        let file = format!("{}.rs", key.to_ascii_lowercase());
        std::fs::write(wt.join(&file), "fn work() {}\n").unwrap();
        fx.ok_git(&wt, &["add", &file]);
        fx.ok(&wt, &["commit", "-m", &format!("work on {key}")]);
        let msg = fx.ok_git(&wt, &["log", "-1", "--format=%B"]);
        assert!(
            msg.contains(&format!(
                "Agent-Scope: {id} (build, by the agent for FEAT-001)"
            )),
            "{msg}"
        );
        lanes.push((branch, file));
    }
    // Each branch holds its own task's commit, and not the other's.
    for (i, (branch, file)) in lanes.iter().enumerate() {
        let (_, theirs) = &lanes[1 - i];
        let files = fx.ok_git(&fx.work, &["ls-tree", "--name-only", branch]);
        assert!(files.lines().any(|l| l == file), "{branch}: {files}");
        assert!(!files.lines().any(|l| l == theirs), "{branch}: {files}");
    }
    // Each agent recorded its own task: both are in progress.
    let v: serde_json::Value =
        serde_json::from_str(&fx.ok(&fx.work, &["export", "FEAT-001", "--format", "json"]))
            .unwrap();
    let states: Vec<&str> = v["todo_lists"][0]["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["state"].as_str().unwrap_or_default())
        .collect();
    assert_eq!(states, ["InProgress", "InProgress"]);
}

/// DEF-071 R-2: from the CLI, a release branch made by hand at main's tip is adopted: `--plan`
/// shows the adopt step, the promotion says it adopted the branch, and the release records it.
#[test]
fn release_promote_adopts_an_identical_hand_made_branch() {
    let (base, work) = release_scratch("adopt-hand-made");
    assert!(
        // path-compare: ok, the L-41 guard: the scratch folder is built from the same unresolved temp_dir()
        base.starts_with(std::env::temp_dir()),
        "the test's own board"
    );
    let ok = |o: Output| {
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        String::from_utf8(o.stdout).unwrap()
    };
    ok(git_in(&base, &work, &["branch", "release/v1.0.0", "main"]));
    let sha = rev(&base, &work, "release/v1.0.0");
    let plan = ok(run_in(
        &base,
        &work,
        &["release", "promote", "v1.0.0", "--plan"],
    ));
    assert!(
        plan.contains(&format!(
            "adopts release/v1.0.0: it is at main's tip {}",
            &sha[..7]
        )),
        "{plan}"
    );
    assert!(
        plan.contains("ready: `kanbanr release promote v1.0.0 candidate`"),
        "{plan}"
    );
    let done = ok(run_in(&base, &work, &["release", "promote", "v1.0.0"]));
    assert!(
        done.contains("adopted release/v1.0.0 (it was already at main's tip)"),
        "{done}"
    );
    assert!(!done.contains("created release/v1.0.0"), "{done}");
    let r = release_json(&base, &work, "v1.0.0");
    assert_eq!(r["branch"], "release/v1.0.0");
    assert_eq!(r["branch_adopted"], true);
    assert_eq!(r["stage"], "candidate");
    let _ = std::fs::remove_dir_all(&base);
}

/// FTR-062 R-1: `config build` shows the values builds use and where each came from; flags set
/// them (slots, linker) and `""` clears one back to its default, leaving `build` absent from
/// config.yaml once nothing is set.
#[test]
fn config_build_shows_and_sets_the_build_settings() {
    let (base, work) = diagram_scratch("config-build");
    let ok = |args: &[&str]| {
        let o = run_in(&base, &work, args);
        assert!(
            o.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&o.stderr)
        );
        String::from_utf8_lossy(&o.stdout).to_string()
    };
    let board = std::path::PathBuf::from(ok(&["where"]).trim());
    // The test's own board, under its scratch folder, before the first write (L-41).
    assert!(
        board
            .canonicalize()
            .unwrap()
            .starts_with(base.canonicalize().unwrap()),
        "{}",
        board.display()
    );
    let config = || std::fs::read_to_string(board.join("projects/shop/config.yaml")).unwrap();
    assert!(!config().contains("build:"), "absent until chosen");

    let shown = ok(&["config", "build"]);
    let line = |text: &str, key: &str| {
        text.lines()
            .find(|l| l.split_whitespace().next() == Some(key))
            .unwrap_or_else(|| panic!("no {key} line in:\n{text}"))
            .to_string()
    };
    assert!(line(&shown, "slots").contains("default:"), "{shown}");
    assert!(
        line(&shown, "jobs_per_slot").contains("default:"),
        "{shown}"
    );
    assert!(line(&shown, "reserve_cpus").contains("default:"), "{shown}");
    assert!(line(&shown, "linker").contains("default"), "{shown}");

    let set = ok(&["config", "build", "--slots", "3", "--linker", "mold"]);
    let slots = line(&set, "slots");
    assert!(
        slots.split_whitespace().nth(1) == Some("3") && slots.contains("set"),
        "{set}"
    );
    let linker = line(&set, "linker");
    assert!(
        linker.split_whitespace().nth(1) == Some("mold") && linker.contains("set"),
        "{set}"
    );
    assert!(config().contains("slots: 3"), "{}", config());
    assert!(config().contains("linker: mold"), "{}", config());
    let json: serde_json::Value =
        serde_json::from_str(&ok(&["--json", "config", "build"])).unwrap();
    assert_eq!(json["configured"]["slots"], 3);
    assert_eq!(json["effective"]["slots"], 3);
    assert_eq!(json["effective"]["mold"], true);

    let bad = run_in(&base, &work, &["config", "build", "--linker", "gold"]);
    assert!(!bad.status.success(), "an unknown linker is refused");
    let bad = run_in(&base, &work, &["config", "build", "--slots", "two"]);
    assert!(!bad.status.success(), "slots must be a number");
    assert!(config().contains("slots: 3"), "a refusal changes nothing");

    let cleared = ok(&["config", "build", "--slots", ""]);
    assert!(line(&cleared, "slots").contains("default:"), "{cleared}");
    assert!(line(&cleared, "linker").contains("set"), "{cleared}");
    ok(&["config", "build", "--linker", ""]);
    assert!(!config().contains("build:"), "absent again: {}", config());
    let _ = std::fs::remove_dir_all(&base);
}

/// FTR-039 R-3: `kanbanr finish` completes an item whose only open test is a judgement (manual)
/// test, without `--unapproved` or an override, and `check` names that test as asked at the cut.
#[test]
fn finish_completes_an_item_whose_only_open_test_is_a_judgement_test() {
    let base =
        std::env::temp_dir().join(format!("kanbanr-judgement-finish-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let home = base.join("home");
    let work = base.join("code").join("shop");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(&work).unwrap();
    let exec = |args: &[&str]| -> Output {
        Command::new(cli())
            .args(args)
            .current_dir(&work)
            .env("HOME", &home)
            .env_remove("CLAUDE_CONFIG_DIR")
            .env_remove("KANBANR_DATA_DIR")
            .env_remove("KANBANR_PROJECT")
            .env_remove("CLAUDECODE")
            .stdin(std::process::Stdio::null())
            .output()
            .expect("run kanbanr CLI")
    };
    let run = |args: &[&str]| -> String {
        let o = exec(args);
        assert!(
            o.status.success(),
            "cmd {args:?} failed: {}",
            String::from_utf8_lossy(&o.stderr)
        );
        String::from_utf8_lossy(&o.stdout).to_string()
    };
    run(&[
        "init",
        "shop",
        "--author",
        "A",
        "--email",
        "a@x",
        "--no-hooks",
    ]);
    let v: serde_json::Value = serde_json::from_str(&run(&["--json", "where"])).unwrap();
    let board = PathBuf::from(v["data_dir"].as_str().unwrap());
    // L-41: the board is this test's own, in the temp dir, before the first write to it.
    assert!(
        board
            .canonicalize()
            .unwrap()
            .starts_with(base.canonicalize().unwrap()),
        "{board:?}"
    );
    // The gate is the subject here, not the method (FEAT-193).
    run(&["config", "method", "--off"]);
    // An adopted charter is what makes finishing ask for green tests (FEAT-156).
    let charter = base.join("charter.yaml");
    std::fs::write(
        &charter,
        "purpose: Release notes a newcomer reads\ngoals:\n  - id: G-1\n    statement: A newcomer understands a release\n",
    )
    .unwrap();
    run(&["charter", "set", "--file", charter.to_str().unwrap()]);
    run(&["milestone", "add", "--name", "M", "--code", "MS-001"]);
    run(&[
        "feature",
        "add",
        "--title",
        "Release notes",
        "--milestone",
        "MS-001",
    ]);
    let judgement =
        "manual: the person judges whether the release notes read clearly to a newcomer";
    let def = base.join("def.yaml");
    std::fs::write(
        &def,
        format!(
            "statement: Write release notes a newcomer understands\ngoals: [G-1]\n\
             zachman:\n  what: release notes\n  how: written at the cut\n  where: the book\n  \
             when: at each release\n  who: newcomers\n  why: a newcomer cannot tell what changed\n\
             requirements:\n  - kind: functional\n    text: \"THE SYSTEM SHALL write release notes.\"\n\
             \x20   tests:\n      - name: \"{judgement}\"\n        kind: manual\n        state: planned\n"
        ),
    )
    .unwrap();
    run(&[
        "feature",
        "define",
        "FEAT-001",
        "--file",
        def.to_str().unwrap(),
    ]);
    run(&["approve", "FEAT-001"]);
    run(&["move", "FEAT-001", "In Progress"]);

    let done = exec(&["finish", "FEAT-001"]);
    assert!(
        done.status.success(),
        "an open judgement test does not hold the item: {}",
        String::from_utf8_lossy(&done.stderr)
    );
    let said = String::from_utf8_lossy(&done.stdout);
    assert!(said.contains("FEAT-001 -> Completed"), "{said}");
    let exported: serde_json::Value =
        serde_json::from_str(&run(&["export", "FEAT-001", "--format", "json"])).unwrap();
    assert_eq!(exported["status"], "Completed", "{exported}");
    let overridden = exported["history"]
        .as_array()
        .into_iter()
        .flatten()
        .any(|t| t["override_reason"].as_str().is_some_and(|r| !r.is_empty()));
    assert!(!overridden, "no override was recorded: {exported}");

    let checked = String::from_utf8_lossy(&exec(&["check", "FEAT-001"]).stdout).to_string();
    assert!(
        checked.contains(&format!(
            "judgement test open: R-1: {judgement} (asked at the release's cut, or in a walkthrough)"
        )),
        "{checked}"
    );
    assert!(!checked.contains("manual test not run"), "{checked}");
    let _ = std::fs::remove_dir_all(&base);
}

/// FTR-039 R-1: through `kanbanr feature define` on a temp board, a second manual (judgement)
/// test is refused, naming both, and the item keeps the definition it had.
#[test]
fn feature_define_refuses_a_second_manual_test() {
    let base =
        std::env::temp_dir().join(format!("kanbanr-judgement-define-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let home = base.join("home");
    let work = base.join("code").join("shop");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(&work).unwrap();
    let exec = |args: &[&str]| -> Output {
        Command::new(cli())
            .args(args)
            .current_dir(&work)
            .env("HOME", &home)
            .env_remove("CLAUDE_CONFIG_DIR")
            .env_remove("KANBANR_DATA_DIR")
            .env_remove("KANBANR_PROJECT")
            .stdin(std::process::Stdio::null())
            .output()
            .expect("run kanbanr CLI")
    };
    let run = |args: &[&str]| -> String {
        let o = exec(args);
        assert!(
            o.status.success(),
            "cmd {args:?} failed: {}",
            String::from_utf8_lossy(&o.stderr)
        );
        String::from_utf8_lossy(&o.stdout).to_string()
    };
    run(&[
        "init",
        "shop",
        "--author",
        "A",
        "--email",
        "a@x",
        "--no-hooks",
    ]);
    let v: serde_json::Value = serde_json::from_str(&run(&["--json", "where"])).unwrap();
    let board = PathBuf::from(v["data_dir"].as_str().unwrap());
    // L-41: the board is this test's own, in the temp dir, before the first write to it.
    assert!(
        board
            .canonicalize()
            .unwrap()
            .starts_with(base.canonicalize().unwrap()),
        "{board:?}"
    );
    run(&["milestone", "add", "--name", "M", "--code", "MS-001"]);
    run(&[
        "feature",
        "add",
        "--title",
        "Release notes",
        "--milestone",
        "MS-001",
    ]);

    let first = "manual: the person judges whether the release notes read clearly to a newcomer";
    let second = "manual: a newcomer judges whether the wording is clear";
    let def = base.join("def.yaml");
    let write = |tests: &[&str]| {
        let mut yaml = String::from(
            "statement: Write release notes a newcomer understands\n\
             requirements:\n  - kind: functional\n    text: \"THE SYSTEM SHALL write release notes.\"\n\
             \x20   tests:\n",
        );
        for t in tests {
            yaml.push_str(&format!(
                "      - name: \"{t}\"\n        kind: manual\n        state: planned\n"
            ));
        }
        std::fs::write(&def, yaml).unwrap();
    };
    write(&[first]);
    run(&[
        "feature",
        "define",
        "FEAT-001",
        "--file",
        def.to_str().unwrap(),
    ]);

    write(&[first, second]);
    let refused = exec(&[
        "feature",
        "define",
        "FEAT-001",
        "--file",
        def.to_str().unwrap(),
    ]);
    assert!(
        !refused.status.success(),
        "a second manual test is refused: {}",
        String::from_utf8_lossy(&refused.stdout)
    );
    let err = String::from_utf8_lossy(&refused.stderr);
    assert!(err.contains(first), "{err}");
    assert!(err.contains(second), "{err}");
    assert!(err.contains("keep one judgement test"), "{err}");

    // The item is unchanged: it keeps its one judgement test.
    let exported: serde_json::Value =
        serde_json::from_str(&run(&["export", "FEAT-001", "--format", "json"])).unwrap();
    let tests = exported["definition"]["requirements"][0]["tests"]
        .as_array()
        .unwrap();
    assert_eq!(tests.len(), 1, "{tests:?}");
    assert_eq!(tests[0]["name"], first);
    let _ = std::fs::remove_dir_all(&base);
}

/// A temporary board with one item tracking `cart::keeps` and `pay::charges` (FTR-058), and the
/// CLI run in a code folder beside it, never under the repository (L-41).
struct TimedBoard {
    base: PathBuf,
    home: PathBuf,
    work: PathBuf,
}

impl TimedBoard {
    fn new(name: &str) -> TimedBoard {
        let base =
            std::env::temp_dir().join(format!("kanbanr-timed-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let b = TimedBoard {
            home: base.join("home"),
            work: base.join("code").join("shop"),
            base,
        };
        std::fs::create_dir_all(&b.home).unwrap();
        std::fs::create_dir_all(&b.work).unwrap();
        b.run(&[
            "init",
            "shop",
            "--author",
            "A",
            "--email",
            "a@x",
            "--no-hooks",
        ]);
        // The board is this test's own, never the repository's (L-41).
        assert!(
            b.board()
                .canonicalize()
                .unwrap()
                .starts_with(b.base.canonicalize().unwrap()),
            "{:?}",
            b.board()
        );
        b.run(&["milestone", "add", "--name", "M", "--code", "MS-001"]);
        b.run(&[
            "feature",
            "add",
            "--title",
            "Basket",
            "--milestone",
            "MS-001",
        ]);
        let def = b.base.join("def.yaml");
        std::fs::write(
            &def,
            "statement: Keep a basket's items\n\
             requirements:\n  - kind: functional\n    text: \"WHEN an item is added, THE SYSTEM SHALL keep it.\"\n\
             \x20   tests:\n      - name: cart::keeps\n        kind: unit\n        state: planned\n\
             \x20     - name: pay::charges\n        kind: unit\n        state: planned\n",
        )
        .unwrap();
        b.run(&[
            "feature",
            "define",
            "FEAT-001",
            "--file",
            def.to_str().unwrap(),
        ]);
        b
    }

    fn exec(&self, args: &[&str], stdin: Option<&str>) -> Output {
        use std::io::Write;
        let mut cmd = Command::new(cli());
        cmd.args(args)
            .current_dir(&self.work)
            .env("HOME", &self.home)
            .env_remove("CLAUDE_CONFIG_DIR")
            .env_remove("KANBANR_DATA_DIR")
            .env_remove("KANBANR_PROJECT")
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped());
        let mut child = cmd.spawn().expect("spawn kanbanr CLI");
        let mut input = child.stdin.take().unwrap();
        input.write_all(stdin.unwrap_or("").as_bytes()).unwrap();
        drop(input);
        child.wait_with_output().expect("run kanbanr CLI")
    }

    fn run(&self, args: &[&str]) -> String {
        let o = self.exec(args, None);
        assert!(
            o.status.success(),
            "cmd {args:?} failed: {}",
            String::from_utf8_lossy(&o.stderr)
        );
        String::from_utf8_lossy(&o.stdout).to_string()
    }

    fn board(&self) -> PathBuf {
        PathBuf::from(self.run(&["where"]).trim())
    }

    /// The kept run files, by name.
    fn timings(&self) -> Vec<PathBuf> {
        let mut files: Vec<PathBuf> = std::fs::read_dir(self.board().join("projects/shop/timings"))
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .collect();
        files.sort();
        files
    }

    /// A PostToolUse payload of a Bash run of `command` that printed `stdout`.
    fn capture(&self, command: &str, stdout: &str) -> Output {
        let payload = serde_json::json!({
            "tool_name": "Bash",
            "tool_input": {"command": command},
            "tool_response": {"stdout": stdout, "stderr": ""},
        })
        .to_string();
        let o = self.exec(&["capture"], Some(&payload));
        assert!(
            o.status.success(),
            "capture failed: {}",
            String::from_utf8_lossy(&o.stderr)
        );
        o
    }
}

impl Drop for TimedBoard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.base);
    }
}

/// FTR-058 R-4: the hook fed a nextest transcript records the states and keeps one timings file
/// with the durations.
#[test]
fn capture_records_results_from_a_nextest_run() {
    let b = TimedBoard::new("nextest");
    let o = b.capture(
        "cargo nextest run",
        "    PASS [   0.004s] (1/2) shop cart::keeps\n    FAIL [   2.504s] (2/2) shop pay::charges\n",
    );
    let said = String::from_utf8_lossy(&o.stderr);
    assert!(
        said.contains("kanbanr: recorded 2 test result(s) and 2 duration(s) from this run"),
        "{said}"
    );
    let shown = b.run(&["feature", "show", "FEAT-001"]);
    assert!(shown.contains("- [x] `cart::keeps`"), "{shown}");
    assert!(shown.contains("- [~] `pay::charges`"), "{shown}");
    let files = b.timings();
    assert_eq!(files.len(), 1, "{files:?}");
    let kept = std::fs::read_to_string(&files[0]).unwrap();
    assert!(kept.contains("test: cart::keeps"), "{kept}");
    assert!(kept.contains("ms: 4\n"), "{kept}");
    assert!(kept.contains("ms: 2504\n"), "{kept}");
}

/// FTR-058 R-5: a cargo test run prints no duration; its results are recorded and no timings
/// file is kept.
#[test]
fn a_cargo_test_run_records_results_and_keeps_no_timing() {
    let b = TimedBoard::new("cargo");
    let o = b.capture(
        "cargo test",
        "test cart::keeps ... ok\ntest pay::charges ... FAILED\n",
    );
    let said = String::from_utf8_lossy(&o.stderr);
    assert!(
        said.contains("kanbanr: recorded 2 test result(s) and 0 duration(s) from this run"),
        "{said}"
    );
    let shown = b.run(&["feature", "show", "FEAT-001"]);
    assert!(shown.contains("- [x] `cart::keeps`"), "{shown}");
    assert!(shown.contains("- [~] `pay::charges`"), "{shown}");
    assert!(b.timings().is_empty(), "{:?}", b.timings());
    assert!(!shown.contains(" ms"), "{shown}");
}

/// FTR-058 R-7: `capture --junit <file> --rev <sha>` reads a nextest JUnit report, records the
/// states at that revision and keeps one timings file; a report with no testcase is an error
/// naming the file.
#[test]
fn capture_reads_a_junit_report_into_results_and_durations() {
    let b = TimedBoard::new("junit");
    let report = b.base.join("junit.xml");
    std::fs::write(
        &report,
        r#"<?xml version="1.0" encoding="UTF-8"?>
<testsuites name="nextest-run" tests="2" failures="1" errors="0">
    <testsuite name="shop" tests="2" disabled="0" errors="0" failures="1">
        <testcase name="cart::keeps" classname="shop" timestamp="2026-11-16T17:20:31.123+00:00" time="0.004">
        </testcase>
        <testcase name="pay::charges" classname="shop" timestamp="2026-11-16T17:20:31.130+00:00" time="2.504">
            <failure type="test failure">thread &apos;pay::charges&apos; panicked</failure>
        </testcase>
    </testsuite>
</testsuites>
"#,
    )
    .unwrap();
    let rev = "0123456789abcdef0123456789abcdef01234567";
    let said = b.run(&["capture", "--junit", report.to_str().unwrap(), "--rev", rev]);
    assert!(
        said.contains(&format!(
            "kanbanr: recorded 2 test result(s) and 2 duration(s) from {}",
            // path-compare: ok, the product prints the path it was given, from the same unresolved root
            report.display()
        )),
        "{said}"
    );
    let item: serde_json::Value =
        serde_json::from_str(&b.run(&["--json", "feature", "show", "FEAT-001"])).unwrap();
    let tests = &item["definition"]["requirements"][0]["tests"];
    assert_eq!(tests[0]["name"], "cart::keeps", "{tests}");
    assert_eq!(tests[0]["state"], "green", "{tests}");
    assert_eq!(tests[0]["checked_rev"], rev, "{tests}");
    assert_eq!(tests[1]["state"], "red", "{tests}");
    let files = b.timings();
    assert_eq!(files.len(), 1, "{files:?}");
    let name = files[0].file_name().unwrap().to_string_lossy().to_string();
    assert!(name.ends_with("-0123456.yaml"), "{name}");
    let kept = std::fs::read_to_string(&files[0]).unwrap();
    assert!(
        kept.contains("ms: 4\n") && kept.contains("ms: 2504\n"),
        "{kept}"
    );

    // A report with no testcase is an error that names the file.
    let empty = b.base.join("empty.xml");
    std::fs::write(&empty, "<testsuites></testsuites>\n").unwrap();
    let o = b.exec(&["capture", "--junit", empty.to_str().unwrap()], None);
    assert!(!o.status.success());
    let err = String::from_utf8_lossy(&o.stderr);
    // path-compare: ok, the product prints the path it was given, from the same unresolved root
    assert!(err.contains(&empty.display().to_string()), "{err}");
}

/// FTR-058 R-8: `feature show` names each timed test's last duration and `check` the item's
/// slowest; an untimed test shows none.
#[test]
fn feature_show_and_check_name_the_last_durations() {
    let b = TimedBoard::new("show");
    b.capture(
        "cargo nextest run",
        "    PASS [   0.004s] (1/1) shop cart::keeps\n",
    );
    b.capture(
        "cargo nextest run",
        "    PASS [   0.007s] (1/2) shop cart::keeps\n    PASS [   2.504s] (2/2) shop pay::charges\n",
    );
    let shown = b.run(&["feature", "show", "FEAT-001"]);
    assert!(
        shown.contains("- [x] `cart::keeps` (unit) · 7 ms"),
        "{shown}"
    );
    assert!(
        shown.contains("- [x] `pay::charges` (unit) · 2.50 s"),
        "{shown}"
    );
    let checked = b.run(&["check", "FEAT-001"]);
    assert!(
        checked.contains("  slowest test: pay::charges 2.50 s (of 2 timed)"),
        "{checked}"
    );
    // The report lists the slowest from the kept runs, and says when no release has shipped.
    let report = b.run(&["report", "--tests", "--top", "1"]);
    assert!(
        report.contains("Slowest tests (from 2 kept run(s))"),
        "{report}"
    );
    assert!(
        report.contains("2.50 s  FEAT-001 R-1  pay::charges"),
        "{report}"
    );
    assert!(!report.contains("cart::keeps"), "{report}");
    assert!(
        report.contains("No release has shipped yet, so nothing to compare with."),
        "{report}"
    );
    let json: serde_json::Value =
        serde_json::from_str(&b.run(&["--json", "report", "--tests"])).unwrap();
    assert_eq!(json["slowest"][0]["ms"], 2504, "{json}");
    assert!(json["baseline"].is_null(), "{json}");

    // A test with no kept timing shows none, and an item with none timed has no slowest line.
    let fresh = TimedBoard::new("show-untimed");
    fresh.capture("cargo test", "test cart::keeps ... ok\n");
    let shown = fresh.run(&["feature", "show", "FEAT-001"]);
    assert!(shown.contains("- [x] `cart::keeps` (unit)\n"), "{shown}");
    assert!(!fresh.run(&["check", "FEAT-001"]).contains("slowest test"));
}

// ---- FTR-033 P7: `kanbanr profile …` and `kanbanr baseline …` ----------------------------------

/// The board of a togaf scratch, checked to be this test's own under the system temp folder
/// (L-41, compared resolved: L-46).
fn ftr033_board(base: &std::path::Path) -> std::path::PathBuf {
    let data = base.join("code").join("shop.kanbanr");
    let tmp = std::env::temp_dir().canonicalize().unwrap();
    assert!(
        data.canonicalize().unwrap().starts_with(&tmp),
        "{} is not under {}",
        data.display(),
        tmp.display()
    );
    data
}

/// The board's HEAD and its `git status --porcelain`: what a read must leave as it was.
fn ftr033_board_state(data: &std::path::Path) -> (String, String) {
    let git = |args: &[&str]| {
        let o = Command::new("git")
            .args(args)
            .current_dir(data)
            .output()
            .unwrap();
        String::from_utf8_lossy(&o.stdout).trim().to_string()
    };
    (git(&["rev-parse", "HEAD"]), git(&["status", "--porcelain"]))
}

/// A facts record ([FTR-005]'s `facts.yaml`) written onto the board and committed, as a facts
/// write would leave it.
fn ftr033_write_facts(data: &std::path::Path, yaml: &str) {
    std::fs::write(data.join("projects").join("shop").join("facts.yaml"), yaml).unwrap();
    for args in [
        &["add", "-A"][..],
        &[
            "-c",
            "user.name=T",
            "-c",
            "user.email=t@x",
            "commit",
            "-q",
            "-m",
            "facts",
        ],
    ] {
        let o = Command::new("git")
            .args(args)
            .current_dir(data)
            .output()
            .unwrap();
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    }
}

fn ftr033_json(o: &Output) -> serde_json::Value {
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    serde_json::from_slice(&o.stdout).unwrap()
}

/// The asked area `id` of a `profile ask --json`, and its options' ids in order.
fn ftr033_asked(v: &serde_json::Value, id: &str) -> (serde_json::Value, Vec<String>) {
    let area = v["ask"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["id"] == id)
        .unwrap_or_else(|| panic!("'{id}' is not asked: {v}"))
        .clone();
    let ids = area["options"]
        .as_array()
        .unwrap()
        .iter()
        .map(|o| o["id"].as_str().unwrap().to_string())
        .collect();
    (area, ids)
}

/// FTR-033 R-1: `kanbanr profile ask --json` in a project folder with a `package.json` prefills
/// `stack: node`; with a facts record saying `languages: [rust]` it prefills `stack: rust` first.
/// It exits 0 and leaves the board's HEAD and status as they were.
#[test]
fn profile_ask_json_prefills_detected_answers_and_changes_nothing() {
    let (base, work) = togaf_scratch("ftr033-ask");
    togaf_board(&base, &work);
    let data = ftr033_board(&base);
    std::fs::write(work.join("package.json"), "{\"name\": \"shop\"}\n").unwrap();

    let before = ftr033_board_state(&data);
    let v = ftr033_json(&run_in(&base, &work, &["profile", "ask", "--json"]));
    assert_eq!(v["at"], "setup", "{v}");
    assert_eq!(v["packs"][0]["name"], "core", "{v}");
    let (stack, ids) = ftr033_asked(&v, "stack");
    assert_eq!(ids[0], "node", "{stack}");
    assert_eq!(stack["options"][0]["detected"], true, "{stack}");
    assert!(
        stack["records_to"]
            .as_str()
            .unwrap()
            .contains("baseline.yaml"),
        "{stack}"
    );
    assert_eq!(
        ftr033_board_state(&data),
        before,
        "profile ask changed the board"
    );

    // The facts record comes first: rust is detected from it, ahead of the package.json.
    ftr033_write_facts(&data, "schema: 1\nlanguages: [rust]\n");
    let before = ftr033_board_state(&data);
    let v = ftr033_json(&run_in(&base, &work, &["profile", "ask", "--json"]));
    let (stack, ids) = ftr033_asked(&v, "stack");
    assert_eq!(ids[0], "rust", "{stack}");
    assert_eq!(stack["options"][0]["detected"], true, "{stack}");
    assert!(
        stack["detected"]
            .as_array()
            .unwrap()
            .iter()
            .any(|d| d["evidence"]
                .as_str()
                .unwrap_or("")
                .contains("languages=rust")),
        "{stack}"
    );
    // Explaining an area changes nothing either.
    let explained = ftr033_json(&run_in(
        &base,
        &work,
        &["profile", "ask", "--explain", "stack"],
    ));
    assert_eq!(explained["area"], "stack", "{explained}");
    assert!(
        explained["options"]
            .as_array()
            .unwrap()
            .iter()
            .all(|o| !o["why"].as_str().unwrap().is_empty()),
        "{explained}"
    );
    assert_eq!(
        ftr033_board_state(&data),
        before,
        "profile ask changed the board"
    );
    let _ = std::fs::remove_dir_all(&base);
}

/// FTR-033 R-1: facts saying `parts: [web-ui]` and `data: [sql]` propose `web` and `data` beside
/// `core` in `profile ask --json`'s `propose_packs`.
#[test]
fn setup_proposes_packs_from_the_facts() {
    let (base, work) = togaf_scratch("ftr033-propose-packs");
    togaf_board(&base, &work);
    let data = ftr033_board(&base);
    ftr033_write_facts(&data, "schema: 1\nparts: [web-ui]\ndata: [sql]\n");
    let v = ftr033_json(&run_in(&base, &work, &["profile", "ask", "--json"]));
    let packs: Vec<&str> = v["packs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["name"].as_str().unwrap())
        .collect();
    assert_eq!(packs, ["core"], "{v}");
    let proposed: Vec<&str> = v["propose_packs"]
        .as_array()
        .unwrap_or_else(|| panic!("no propose_packs: {v}"))
        .iter()
        .map(|p| p.as_str().unwrap())
        .collect();
    assert!(proposed.contains(&"web"), "{proposed:?}");
    assert!(proposed.contains(&"data"), "{proposed:?}");
    assert!(!proposed.contains(&"core"), "{proposed:?}");
    assert!(!proposed.contains(&"api"), "{proposed:?}");
    let _ = std::fs::remove_dir_all(&base);
}

/// A kanbanr command run inside a Claude Code session (`CLAUDECODE` set), with no hook installed.
fn ftr033_in_session(base: &std::path::Path, work: &std::path::Path, args: &[&str]) -> Output {
    Command::new(cli())
        .args(args)
        .current_dir(work)
        .env("HOME", base.join("home"))
        .env_remove("CLAUDE_CONFIG_DIR")
        .env_remove("KANBANR_DATA_DIR")
        .env_remove("KANBANR_PROJECT")
        .env_remove("KANBANR_PROCESSES_DIR")
        .env_remove("KANBANR_PROFILES_DIR")
        .env("CLAUDECODE", "1")
        .stdin(std::process::Stdio::null())
        .output()
        .unwrap()
}

/// FTR-033 R-3: inside a Claude session `kanbanr baseline accept` is refused by core itself (the
/// hook is not in play), naming the Baseline page, and leaves no commit; `propose` and `withdraw`
/// from the same session succeed; from the person's terminal `accept` succeeds and its commit
/// carries `Kanbanr-Origin: terminal`.
#[test]
fn baseline_accept_from_a_claude_session_is_refused_by_core() {
    let (base, work) = togaf_scratch("ftr033-accept");
    togaf_board(&base, &work);
    let data = ftr033_board(&base);
    let ok = |o: Output| -> String {
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        String::from_utf8(o.stdout).unwrap()
    };
    let said = ok(run_in(&base, &work, &["profile", "add", "core"]));
    assert!(said.contains("shop follows core v"), "{said}");
    let answers = base.join("answers.yaml");
    std::fs::write(&answers, "answers:\n  - {area: stack, options: [rust]}\n").unwrap();
    let answers = answers.to_str().unwrap();

    let said = ok(ftr033_in_session(
        &base,
        &work,
        &["baseline", "propose", "--answers", answers],
    ));
    assert!(said.contains("B-001 constraint: "), "{said}");
    assert!(said.contains("(ADR on acceptance)"), "{said}");
    assert!(
        said.contains("REV-001 waits on the Baseline page"),
        "{said}"
    );

    let before = ftr033_board_state(&data);
    let o = ftr033_in_session(&base, &work, &["baseline", "accept", "REV-001"]);
    assert!(
        !o.status.success(),
        "a session accepted a baseline revision"
    );
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(err.contains("Baseline page"), "{err}");
    assert_eq!(
        ftr033_board_state(&data),
        before,
        "a refused acceptance made a commit"
    );

    ok(ftr033_in_session(
        &base,
        &work,
        &["baseline", "withdraw", "REV-001", "--reason", "asked again"],
    ));
    let said = ok(ftr033_in_session(
        &base,
        &work,
        &["baseline", "propose", "--answers", answers],
    ));
    assert!(said.contains("REV-002 waits"), "{said}");

    // The person, at their own terminal.
    let said = ok(run_in(&base, &work, &["baseline", "accept", "REV-002"]));
    assert!(said.contains("REV-002 accepted by"), "{said}");
    assert!(said.contains("recorded as ADR-"), "{said}");
    let log = Command::new("git")
        .args(["log", "-1", "--format=%B"])
        .current_dir(&data)
        .output()
        .unwrap();
    let log = String::from_utf8_lossy(&log.stdout);
    assert!(log.contains("accept baseline revision REV-002"), "{log}");
    assert!(log.contains("Kanbanr-Origin: terminal"), "{log}");
    let v = ftr033_json(&run_in(&base, &work, &["--json", "baseline", "show"]));
    let states: Vec<&str> = v["revisions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["state"].as_str().unwrap())
        .collect();
    assert_eq!(states, ["withdrawn", "accepted"], "{v}");
    let text = ok(run_in(&base, &work, &["baseline", "show"]));
    assert!(text.contains("stack (core): answered: rust"), "{text}");
    let _ = std::fs::remove_dir_all(&base);
}

/// FTR-033 R-3: an accepted baseline entry whose option requires a gate at a release stage
/// (`delivery: github-actions` → `ci` at main) refuses `release promote` to that stage, naming the
/// gate and the entry, until a passed result is recorded for the release tip.
#[test]
fn promote_is_refused_until_the_baselines_gate_has_passed() {
    let (base, work) = release_scratch_with("ftr033-promote", false);
    let ok = |args: &[&str]| -> String {
        let o = run_in(&base, &work, args);
        assert!(
            o.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&o.stderr)
        );
        String::from_utf8(o.stdout).unwrap()
    };
    ok(&["profile", "add", "core"]);
    let answers = base.join("answers.yaml");
    std::fs::write(
        &answers,
        "answers:\n  - {area: delivery, options: [github-actions]}\n",
    )
    .unwrap();
    let said = ok(&[
        "baseline",
        "propose",
        "--answers",
        answers.to_str().unwrap(),
    ]);
    assert!(
        said.contains("on acceptance, stage main requires a passed `ci` result"),
        "{said}"
    );
    let said = ok(&["baseline", "accept", "REV-001"]);
    assert!(
        said.contains("stage main now requires a passed `ci` result"),
        "{said}"
    );

    ok(&["release", "promote", "v1.0.0"]);
    let o = run_in(&base, &work, &["release", "promote", "v1.0.0", "main"]);
    assert!(!o.status.success(), "promoted without the baseline's gate");
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(err.contains("`ci`"), "{err}");
    assert!(err.contains("(B-00"), "{err}");

    let tip = rev(&base, &work, "release/v1.0.0");
    ok(&["gate", "record", "ci", "--passed", "--commit", &tip]);
    ok(&["release", "promote", "v1.0.0", "main"]);
    let r = release_json(&base, &work, "v1.0.0");
    assert_eq!(r["stage"], "main", "{r}");
    let _ = std::fs::remove_dir_all(&base);
}

/// A release board whose accepted baseline (`delivery: github-actions`, B-001) requires a passed
/// `ci` result at stage main, with no gate result recorded yet.
fn ftr033_release_with_baseline_gate(tag: &str) -> (std::path::PathBuf, std::path::PathBuf) {
    let (base, work) = release_scratch_with(tag, false);
    // The test's own board, never the repository's.
    // path-compare: ok, the L-41 guard: the scratch folder is built from the same unresolved temp_dir()
    assert!(work.starts_with(std::env::temp_dir()));
    let o = run_in(&base, &work, &["profile", "add", "core"]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let answers = base.join("answers.yaml");
    std::fs::write(
        &answers,
        "answers:\n  - {area: delivery, options: [github-actions]}\n",
    )
    .unwrap();
    for args in [
        &[
            "baseline",
            "propose",
            "--answers",
            answers.to_str().unwrap(),
        ][..],
        &["baseline", "accept", "REV-001"][..],
    ] {
        let o = run_in(&base, &work, args);
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    }
    (base, work)
}

/// FTR-033 R-3: `kanbanr release stages` shows a gate the baseline requires at a stage as
/// "requires `ci` (baseline B-001)" under that stage, and `--json` carries it as the stage's
/// `gates`.
#[test]
fn release_stages_show_the_baselines_stage_gate() {
    let (base, work) = ftr033_release_with_baseline_gate("ftr033-stages");
    let o = run_in(&base, &work, &["release", "stages"]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let text = String::from_utf8(o.stdout).unwrap();
    let lines: Vec<&str> = text.lines().collect();
    let main = lines
        .iter()
        .position(|l| l.starts_with("main "))
        .unwrap_or_else(|| panic!("no main stage: {text}"));
    assert!(
        lines[main + 1..]
            .iter()
            .take_while(|l| l.starts_with(' '))
            .any(|l| l.trim() == "requires `ci` (baseline B-001)"),
        "{text}"
    );
    assert_eq!(
        text.matches("(baseline B-001)").count(),
        1,
        "only main requires it: {text}"
    );
    let o = run_in(&base, &work, &["--json", "release", "stages"]);
    let v: serde_json::Value = serde_json::from_slice(&o.stdout).unwrap();
    let main = v
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["name"] == "main")
        .unwrap();
    assert_eq!(main["gates"][0]["gate"], "ci", "{v}");
    assert_eq!(main["gates"][0]["from"], "B-001", "{v}");
    let _ = std::fs::remove_dir_all(&base);
}

/// FTR-033 R-3: while no gate result of the baseline's gate exists on the board, `kanbanr check`
/// says "the baseline requires the `ci` gate at main; nothing records it yet: …"; once one is
/// recorded it no longer does.
#[test]
fn check_names_a_baseline_gate_nothing_records_yet() {
    let (base, work) = ftr033_release_with_baseline_gate("ftr033-check-gate");
    let made = run_in(
        &base,
        &work,
        &[
            "--json",
            "feature",
            "add",
            "--title",
            "Next",
            "--milestone",
            "MS-001",
        ],
    );
    assert!(
        made.status.success(),
        "{}",
        String::from_utf8_lossy(&made.stderr)
    );
    let made: serde_json::Value = serde_json::from_slice(&made.stdout).unwrap();
    let code = made["code"].as_str().unwrap().to_string();
    let said = String::from_utf8(run_in(&base, &work, &["check", &code]).stdout).unwrap();
    assert!(
        said.contains(
            "note: the baseline requires the `ci` gate at main; nothing records it yet: add the \
             pipeline step (see the practice text) or revise the entry"
        ),
        "{said}"
    );
    let tip = rev(&base, &work, "main");
    let o = run_in(
        &base,
        &work,
        &["gate", "record", "ci", "--passed", "--commit", &tip],
    );
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let said = String::from_utf8(run_in(&base, &work, &["check", &code]).stdout).unwrap();
    assert!(!said.contains("nothing records it yet"), "{said}");
    let _ = std::fs::remove_dir_all(&base);
}

/// The board pack the update test saves, at `version` 1 or 2: v2 adds the `cache` area and
/// recommends `files` instead of `postgres`.
fn ftr033_store_pack(v2: bool) -> String {
    let (pg, files) = if v2 {
        ("false", "true")
    } else {
        ("true", "false")
    };
    let mut yaml = format!(
        r#"profile:
  name: store
  description: The store, for the test
  version: 1
areas:
  - id: datastore
    title: The data store
    asks: setup
    touches: [table]
    question: Which store keeps the data?
    options:
      - id: postgres
        label: PostgreSQL
        recommended: {pg}
        why: One relational database
        fits_when: Several writers
        costs: A server to run
        records:
          - {{kind: constraint, text: PostgreSQL is the store}}
      - id: files
        label: Files
        recommended: {files}
        why: Plain files
        fits_when: One writer
        costs: No queries
        records:
          - {{kind: constraint, text: Files are the store}}
"#
    );
    if v2 {
        yaml.push_str(
            r#"  - id: cache
    title: The cache
    asks: setup
    touches: [cache]
    question: Is there a cache?
    options:
      - id: none
        label: No cache
        why: Nothing to run
        fits_when: Small
        costs: Every read hits the store
        records:
          - {kind: non_goal, text: No cache}
"#,
        );
    }
    yaml
}

/// FTR-033 R-5: a board pack followed and answered; saving its v2 (a new area, a changed
/// recommendation) is reported by `doctor` and `profile status --if-changed` and changes no
/// answer; `profile update --dry-run` changes nothing; `profile update` adopts v2, keeping every
/// answer and entry, and `profile ask` then lists the new area.
#[test]
fn profile_update_is_reported_and_adopted_only_on_request_with_answers_kept() {
    let (base, work) = togaf_scratch("ftr033-update");
    togaf_board(&base, &work);
    let data = ftr033_board(&base);
    let ok = |args: &[&str]| -> String {
        let o = run_in(&base, &work, args);
        assert!(
            o.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&o.stderr)
        );
        String::from_utf8(o.stdout).unwrap()
    };
    let file = base.join("store.yaml");
    std::fs::write(&file, ftr033_store_pack(false)).unwrap();
    let said = ok(&["profile", "check", file.to_str().unwrap()]);
    assert!(
        said.contains("checks clean: 1 areas (1 at setup), 2 options"),
        "{said}"
    );
    let said = ok(&[
        "profile",
        "save",
        "store",
        "--from-file",
        file.to_str().unwrap(),
    ]);
    assert!(said.contains("saved pack store v1 to the board"), "{said}");
    ok(&["profile", "add", "store"]);
    let answers = base.join("answers.yaml");
    std::fs::write(
        &answers,
        "answers:\n  - {area: datastore, options: [postgres]}\n",
    )
    .unwrap();
    ok(&[
        "baseline",
        "propose",
        "--answers",
        answers.to_str().unwrap(),
    ]);
    ok(&["baseline", "accept", "REV-001"]);
    let answered = || {
        let v = ftr033_json(&run_in(&base, &work, &["--json", "baseline", "show"]));
        let store_area = v["areas"]
            .as_array()
            .unwrap()
            .iter()
            .find(|a| a["id"] == "datastore")
            .cloned()
            .unwrap();
        (store_area, v["revisions"].clone())
    };
    let kept = answered();
    assert_eq!(kept.0["status"], "answered", "{}", kept.0);
    let applied = data
        .join("projects")
        .join("shop")
        .join("packs")
        .join("store.yaml");
    let applied_v1 = std::fs::read_to_string(&applied).unwrap();

    // v2 is saved: reported, never applied by itself.
    std::fs::write(&file, ftr033_store_pack(true)).unwrap();
    let said = ok(&[
        "profile",
        "save",
        "store",
        "--from-file",
        file.to_str().unwrap(),
    ]);
    assert!(said.contains("saved pack store v2"), "{said}");
    let doctor = run_in(&base, &work, &["doctor"]);
    let doctor = format!(
        "{}{}",
        String::from_utf8_lossy(&doctor.stdout),
        String::from_utf8_lossy(&doctor.stderr)
    );
    assert!(doctor.contains("1 new area to answer (cache)"), "{doctor}");
    assert!(
        doctor.contains("1 recommendation changed (datastore)"),
        "{doctor}"
    );
    let status = ok(&["profile", "status", "--if-changed"]);
    assert!(status.contains("1 new area to answer (cache)"), "{status}");
    assert!(
        status.contains("1 recommendation changed (datastore)"),
        "{status}"
    );
    assert!(status.contains("kanbanr profile update store"), "{status}");
    assert_eq!(answered(), kept, "saving a new version changed an answer");
    let diff = ok(&["profile", "diff", "store"]);
    assert!(diff.contains("+ area 'cache'"), "{diff}");

    // A dry run changes nothing.
    let before = ftr033_board_state(&data);
    let said = ok(&["profile", "update", "--dry-run"]);
    assert!(said.contains("would update to store v2"), "{said}");
    assert!(said.contains("(dry run: nothing changed)"), "{said}");
    assert_eq!(
        ftr033_board_state(&data),
        before,
        "a dry run changed the board"
    );
    assert_eq!(std::fs::read_to_string(&applied).unwrap(), applied_v1);

    // On request it is adopted, every answer kept.
    let said = ok(&["profile", "update", "store"]);
    assert!(said.contains("now follows store v2"), "{said}");
    assert!(said.contains("answers kept: 1"), "{said}");
    assert!(
        std::fs::read_to_string(&applied)
            .unwrap()
            .contains("id: cache"),
        "the applied copy has no new area"
    );
    let (area, revisions) = answered();
    assert_eq!(revisions, kept.1, "updating a pack changed a revision");
    assert_eq!(area["status"], "answered", "{area}");
    assert_eq!(area["options"], kept.0["options"], "{area}");
    assert_eq!(area["entries"], kept.0["entries"], "{area}");
    let status = ok(&["profile", "status"]);
    assert!(
        status.contains("shop follows store v2 (board), current"),
        "{status}"
    );
    let v = ftr033_json(&run_in(&base, &work, &["profile", "ask", "--json"]));
    ftr033_asked(&v, "cache");
    assert!(
        !v["ask"]
            .as_array()
            .unwrap()
            .iter()
            .any(|a| a["id"] == "datastore"),
        "an answered area is asked again: {v}"
    );
    let _ = std::fs::remove_dir_all(&base);
}

/// FTR-062 R-6: a stub `npm` on `PATH` counts its builds. Two worktrees with the same web sources
/// build the bundle once; a change to the sources builds it again; a build run in a worktree whose
/// sources have a kept bundle gets it as `KANBANR_UI_DIST`.
#[cfg(unix)]
#[test]
fn build_web_reuses_the_cached_bundle_for_unchanged_sources() {
    use std::os::unix::fs::PermissionsExt;
    let (base, work) = diagram_scratch("build-web");
    let board = std::path::PathBuf::from(
        String::from_utf8_lossy(&run_in(&base, &work, &["where"]).stdout).trim(),
    );
    // The test's own board, under its scratch folder (L-41); `build web` writes none.
    assert!(
        board
            .canonicalize()
            .unwrap()
            .starts_with(base.canonicalize().unwrap()),
        "{}",
        board.display()
    );
    let ok = |o: Output| {
        assert!(
            o.status.success(),
            "{}{}",
            String::from_utf8_lossy(&o.stdout),
            String::from_utf8_lossy(&o.stderr)
        );
        String::from_utf8_lossy(&o.stdout).to_string()
    };

    // The stub: `npm ci` installs, `npm run build` writes dist/ from the sources; each logged.
    let bin = base.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let log = base.join("npm.log");
    let stub = bin.join("npm");
    std::fs::write(
        &stub,
        format!(
            "#!/bin/sh\n\
             echo \"$1 $(pwd)\" >> '{log}'\n\
             case \"$1\" in\n\
             ci) mkdir -p node_modules && echo '{{}}' > node_modules/.package-lock.json ;;\n\
             run) mkdir -p dist && cat src/main.tsx > dist/index.html ;;\n\
             esac\n",
            log = log.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&stub, std::fs::Permissions::from_mode(0o755)).unwrap();
    let machine = base.join("machine");
    let path = format!(
        "{}:{}",
        bin.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let build = |dir: &std::path::Path, args: &[&str]| {
        Command::new(cli())
            .arg("build")
            .args(args)
            .current_dir(dir)
            .env("HOME", base.join("home"))
            .env("PATH", &path)
            .env("KANBANR_BUILD_DIR", &machine)
            .env_remove("CLAUDE_CONFIG_DIR")
            .env_remove("KANBANR_DATA_DIR")
            .env_remove("KANBANR_PROJECT")
            .env_remove("CLAUDECODE")
            .stdin(std::process::Stdio::null())
            .output()
            .expect("run kanbanr CLI")
    };
    let calls = || -> Vec<String> {
        std::fs::read_to_string(&log)
            .unwrap_or_default()
            .lines()
            .map(|l| l.split(' ').next().unwrap_or("").to_string())
            .collect()
    };

    // The web sources, committed, and a second worktree of them.
    let web = work.join("web");
    std::fs::create_dir_all(web.join("src")).unwrap();
    std::fs::write(web.join("package.json"), r#"{"name":"web"}"#).unwrap();
    std::fs::write(web.join("package-lock.json"), r#"{"lockfileVersion":3}"#).unwrap();
    std::fs::write(web.join("index.html"), "<div id=root></div>").unwrap();
    std::fs::write(web.join("src").join("main.tsx"), "one").unwrap();
    ok(git_in(&base, &work, &["add", "web"]));
    ok(git_in(&base, &work, &["commit", "-q", "-m", "web"]));
    let wt2 = base.join("code").join("shop-wt2");
    ok(git_in(
        &base,
        &work,
        &["worktree", "add", "-q", "--detach", wt2.to_str().unwrap()],
    ));

    // First worktree: installed and built once, kept on the machine.
    let first = ok(build(&work, &["web"])).trim().to_string();
    assert_eq!(calls(), ["ci", "run"], "installed, then built");
    let kept = std::path::PathBuf::from(&first);
    assert!(
        // path-compare: ok, the product prints the path it was given, from the same unresolved root
        kept.starts_with(machine.join("web")) && kept.ends_with("dist"),
        "{first}"
    );
    assert_eq!(
        std::fs::read_to_string(kept.join("index.html")).unwrap(),
        "one"
    );
    // Again in the same worktree: the kept bundle, no npm run.
    assert_eq!(ok(build(&work, &["web"])).trim(), first);
    assert_eq!(calls().len(), 2);

    // The second worktree, with the same sources: the same bundle, no npm run.
    assert_eq!(ok(build(&wt2, &["web"])).trim(), first);
    assert_eq!(
        calls().len(),
        2,
        "the same sources build once: {:?}",
        calls()
    );

    // A build there gets the kept bundle as KANBANR_UI_DIST.
    let seen = base.join("ui-dist.txt");
    ok(build(
        &wt2,
        &[
            "run",
            "--",
            "sh",
            "-c",
            &format!("printf %s \"$KANBANR_UI_DIST\" > '{}'", seen.display()),
        ],
    ));
    assert_eq!(std::fs::read_to_string(&seen).unwrap(), first);

    // A change to the sources builds again, into another bundle; the first one stays.
    std::fs::write(wt2.join("web").join("src").join("main.tsx"), "two").unwrap();
    let second = ok(build(&wt2, &["web"])).trim().to_string();
    assert_ne!(second, first);
    assert_eq!(
        calls(),
        ["ci", "run", "ci", "run"],
        "built again for the change"
    );
    // path-compare: ok, the product prints the path it was given, from the same unresolved root
    assert_eq!(
        std::fs::read_to_string(std::path::Path::new(&second).join("index.html")).unwrap(),
        "two"
    );
    assert!(
        kept.join("index.html").is_file(),
        "the first bundle is kept"
    );
    // Installed packages newer than the lockfile are not installed again.
    std::fs::write(wt2.join("web").join("src").join("main.tsx"), "three").unwrap();
    ok(build(&wt2, &["web"]));
    assert_eq!(
        calls(),
        ["ci", "run", "ci", "run", "run"],
        "no second npm ci"
    );
    // --force builds even when a bundle is kept.
    assert_eq!(ok(build(&work, &["web", "--force"])).trim(), first);
    assert_eq!(calls().len(), 6);

    // The npm runs went through the build slots and into the build log.
    let rows: Vec<serde_json::Value> =
        serde_json::from_str(&ok(build(&work, &["log", "--json"]))).unwrap();
    let npm: Vec<String> = rows
        .iter()
        .filter(|r| r["cmd"][0] == "npm")
        .map(|r| r["cmd"][1].as_str().unwrap_or("").to_string())
        .collect();
    assert_eq!(npm, ["ci", "run", "ci", "run", "run", "run"], "{rows:?}");
    let _ = std::fs::remove_dir_all(&base);
}

/// A repository for the merge queue's tests (FTR-062 R-8): the test's own board (L-41), a stub
/// `cargo` that passes, a line check (`sh check.sh`) that fails when `bad.txt` exists, the shared
/// cache off, and a first commit on main. Returns the scratch folder, the repository, the machine
/// folder and the `PATH` the queue runs with.
#[cfg(unix)]
fn merge_queue_repo(tag: &str) -> (PathBuf, PathBuf, PathBuf, String) {
    use std::os::unix::fs::PermissionsExt;
    let (base, work) = diagram_scratch(tag);
    let board =
        PathBuf::from(String::from_utf8_lossy(&run_in(&base, &work, &["where"]).stdout).trim());
    assert!(
        board
            .canonicalize()
            .unwrap()
            .starts_with(base.canonicalize().unwrap()),
        "{}",
        board.display()
    );
    let ok = |o: Output| {
        assert!(
            o.status.success(),
            "{}{}",
            String::from_utf8_lossy(&o.stdout),
            String::from_utf8_lossy(&o.stderr)
        );
        o
    };
    ok(git_in(&base, &work, &["config", "user.name", "T"]));
    ok(git_in(&base, &work, &["config", "user.email", "t@x"]));
    std::fs::create_dir_all(work.join("api")).unwrap();
    std::fs::write(work.join("api").join(".keep"), "").unwrap();
    std::fs::write(
        work.join("check.sh"),
        "[ ! -e bad.txt ] || { echo bad.txt is here; exit 1; }\n",
    )
    .unwrap();
    std::fs::write(work.join("base.txt"), "base\n").unwrap();
    std::fs::write(work.join(".gitignore"), ".claude/\n").unwrap();
    ok(git_in(&base, &work, &["add", "-A"]));
    ok(git_in(&base, &work, &["commit", "-q", "-m", "base"]));
    ok(run_in(
        &base,
        &work,
        &[
            "config",
            "build",
            "--sccache",
            "off",
            "--line-check",
            "sh check.sh",
        ],
    ));
    let bin = base.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let cargo = bin.join("cargo");
    std::fs::write(&cargo, "#!/bin/sh\nexit 0\n").unwrap();
    std::fs::set_permissions(&cargo, std::fs::Permissions::from_mode(0o755)).unwrap();
    let path = format!(
        "{}:{}",
        bin.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    (base.clone(), work, base.join("machine"), path)
}

/// `kanbanr build <args>` in `work`, with the merge queue's `PATH` and machine folder.
#[cfg(unix)]
fn merge_queue(base: &Path, work: &Path, machine: &Path, path: &str, args: &[&str]) -> Output {
    Command::new(cli())
        .arg("build")
        .args(args)
        .current_dir(work)
        .env("HOME", base.join("home"))
        .env("PATH", path)
        .env("KANBANR_BUILD_DIR", machine)
        .env_remove("CLAUDE_CONFIG_DIR")
        .env_remove("KANBANR_DATA_DIR")
        .env_remove("KANBANR_PROJECT")
        .env_remove("KANBANR_PROCESSES_DIR")
        .env_remove("CLAUDECODE")
        .stdin(std::process::Stdio::null())
        .output()
        .expect("run kanbanr CLI")
}

/// A branch `name` made from main with `files` written and committed; main stays checked out.
#[cfg(unix)]
fn merge_queue_branch(base: &Path, work: &Path, name: &str, files: &[(&str, &str)]) {
    let ok = |o: Output| {
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    };
    ok(git_in(base, work, &["checkout", "-q", "-b", name, "main"]));
    for (f, text) in files {
        std::fs::write(work.join(f), text).unwrap();
        ok(git_in(base, work, &["add", f]));
    }
    ok(git_in(
        base,
        work,
        &["commit", "-q", "-m", &format!("{name}: work")],
    ));
    ok(git_in(base, work, &["checkout", "-q", "main"]));
}

#[cfg(unix)]
fn merge_queue_entries(
    base: &Path,
    work: &Path,
    machine: &Path,
    path: &str,
) -> Vec<serde_json::Value> {
    let o = Command::new(cli())
        .args(["--json", "build", "queue", "list"])
        .current_dir(work)
        .env("HOME", base.join("home"))
        .env("PATH", path)
        .env("KANBANR_BUILD_DIR", machine)
        .env_remove("KANBANR_DATA_DIR")
        .env_remove("KANBANR_PROJECT")
        .env_remove("CLAUDECODE")
        .output()
        .unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    serde_json::from_slice(&o.stdout).unwrap()
}

/// No `mq-` worktree is left, in git's list or on disk.
#[cfg(unix)]
fn assert_no_queue_worktree(base: &Path, work: &Path) {
    let list = git_in(base, work, &["worktree", "list", "--porcelain"]);
    let list = String::from_utf8_lossy(&list.stdout);
    assert!(!list.contains("/mq-"), "{list}");
    let left: Vec<String> = std::fs::read_dir(work.join(".claude").join("worktrees"))
        .map(|d| {
            d.flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .filter(|n| n.starts_with("mq-"))
                .collect()
        })
        .unwrap_or_default();
    assert!(left.is_empty(), "{left:?}");
}

/// FTR-062 R-8: three branches touching different files are queued for main: one is an item
/// branch whose task is on the critical path, so it goes first though it was queued last. The
/// queue merges each onto the last in its own worktree, checks the result with the line check,
/// and moves main to it: main holds all three, merged in priority order, and no `mq-` worktree is
/// left.
#[cfg(unix)]
#[test]
fn the_merge_queue_integrates_branches_one_at_a_time_on_the_last() {
    let (base, work, machine, path) = merge_queue_repo("mq-order");
    let ok = |o: Output| {
        assert!(
            o.status.success(),
            "{}{}",
            String::from_utf8_lossy(&o.stdout),
            String::from_utf8_lossy(&o.stderr)
        );
        String::from_utf8_lossy(&o.stdout).to_string()
    };
    let made = ok(run_in(
        &base,
        &work,
        &[
            "--json",
            "feature",
            "add",
            "--title",
            "Fast",
            "--milestone",
            "MS-1",
        ],
    ));
    let made: serde_json::Value = serde_json::from_str(&made).unwrap();
    let code = made["code"].as_str().unwrap().to_string();
    ok(run_in(
        &base,
        &work,
        &["todo", "add", &code, "--description", "work"],
    ));
    ok(run_in(
        &base,
        &work,
        &["task", "add", &code, "TL-001", "--text", "one"],
    ));
    let item_branch = format!("feat/{code}-fast");

    merge_queue_branch(&base, &work, "one", &[("one.txt", "1\n")]);
    merge_queue_branch(&base, &work, "two", &[("two.txt", "2\n")]);
    merge_queue_branch(&base, &work, &item_branch, &[("fast.txt", "f\n")]);
    let q = |args: &[&str]| merge_queue(&base, &work, &machine, &path, args);
    ok(q(&["queue", "add", "one"]));
    ok(q(&["queue", "add", "two"]));
    ok(q(&["queue", "add", &code]));
    // Refused: a branch already queued, and one that does not exist.
    assert!(!q(&["queue", "add", "one"]).status.success());
    assert!(!q(&["queue", "add", "nope"]).status.success());

    let entries = merge_queue_entries(&base, &work, &machine, &path);
    assert_eq!(entries.len(), 3, "{entries:?}");
    let fast = entries
        .iter()
        .find(|e| e["branch"] == item_branch.as_str())
        .unwrap();
    assert_eq!(fast["item"], code.as_str());
    assert_eq!(fast["into"], "main");
    assert_eq!(
        fast["priority"], 0,
        "its task is on the critical path: {fast}"
    );
    for e in &entries {
        assert_eq!(e["state"], "Queued", "{e}");
        if e["branch"] != item_branch.as_str() {
            assert!(e["priority"].as_u64().unwrap() > 0, "{e}");
        }
    }

    ok(q(&["queue", "run"]));
    let subjects = ok(git_in(
        &base,
        &work,
        &["log", "--first-parent", "--format=%s", "main"],
    ));
    let subjects: Vec<&str> = subjects.lines().collect();
    assert_eq!(
        subjects[..3],
        [
            "Merge two into main".to_string(),
            "Merge one into main".to_string(),
            format!("Merge {item_branch} into main"),
        ],
        "each merged onto the last, the critical-path branch first: {subjects:?}"
    );
    for f in ["one.txt", "two.txt", "fast.txt"] {
        assert!(work.join(f).is_file(), "main's checkout has {f}");
    }
    let tip = ok(git_in(&base, &work, &["rev-parse", "main"]))
        .trim()
        .to_string();
    for e in merge_queue_entries(&base, &work, &machine, &path) {
        assert_eq!(e["state"], "Merged", "{e}");
        assert_eq!(e["merged"], tip.as_str(), "{e}");
        assert!(
            std::path::Path::new(e["log"].as_str().unwrap()).is_file(),
            "{e}"
        );
    }
    assert_no_queue_worktree(&base, &work);
    // Nothing left to do: a second run integrates nothing and leaves main where it is.
    ok(q(&["queue", "run"]));
    assert_eq!(ok(git_in(&base, &work, &["rev-parse", "main"])).trim(), tip);
    let _ = std::fs::remove_dir_all(&base);
}

/// FTR-062 R-8: a branch that adds the file the line check rejects and a branch that conflicts
/// with main are both refused, with their reasons, and main moves only for the good branch. A
/// branch taken out of the queue is never merged.
#[cfg(unix)]
#[test]
fn the_merge_queue_refuses_a_red_or_conflicting_branch_and_leaves_the_line() {
    let (base, work, machine, path) = merge_queue_repo("mq-refuse");
    let ok = |o: Output| {
        assert!(
            o.status.success(),
            "{}{}",
            String::from_utf8_lossy(&o.stdout),
            String::from_utf8_lossy(&o.stderr)
        );
        String::from_utf8_lossy(&o.stdout).to_string()
    };
    merge_queue_branch(&base, &work, "good", &[("good.txt", "g\n")]);
    merge_queue_branch(&base, &work, "bad", &[("bad.txt", "b\n")]);
    merge_queue_branch(&base, &work, "clash", &[("base.txt", "clash\n")]);
    merge_queue_branch(&base, &work, "later", &[("later.txt", "l\n")]);
    // main moves on after the branches were made, so `clash` conflicts with it.
    std::fs::write(work.join("base.txt"), "main\n").unwrap();
    ok(git_in(
        &base,
        &work,
        &["commit", "-q", "-am", "main moves on"],
    ));
    let before = ok(git_in(&base, &work, &["rev-parse", "main"]))
        .trim()
        .to_string();

    let q = |args: &[&str]| merge_queue(&base, &work, &machine, &path, args);
    for b in ["good", "bad", "clash", "later"] {
        ok(q(&["queue", "add", b]));
    }
    let later = merge_queue_entries(&base, &work, &machine, &path)
        .into_iter()
        .find(|e| e["branch"] == "later")
        .unwrap();
    ok(q(&["queue", "remove", later["id"].as_str().unwrap()]));

    ok(q(&["queue", "run"]));
    let entries = merge_queue_entries(&base, &work, &machine, &path);
    let by = |b: &str| entries.iter().find(|e| e["branch"] == b).unwrap().clone();
    let clash = by("clash");
    assert_eq!(clash["state"], "Refused", "{clash}");
    let reason = clash["reason"].as_str().unwrap();
    assert!(
        reason.contains("conflicts with main") && reason.contains("base.txt"),
        "{reason}"
    );
    let bad = by("bad");
    assert_eq!(bad["state"], "Refused", "{bad}");
    assert!(
        bad["reason"].as_str().unwrap().starts_with("check red"),
        "{bad}"
    );
    let log = std::fs::read_to_string(bad["log"].as_str().unwrap()).unwrap();
    assert!(
        log.contains("bad.txt is here"),
        "the red check's log is kept: {log}"
    );
    let good = by("good");
    assert_eq!(good["state"], "Merged", "{good}");
    assert_eq!(by("later")["state"], "Removed");

    let tip = ok(git_in(&base, &work, &["rev-parse", "main"]))
        .trim()
        .to_string();
    assert_ne!(tip, before, "main moved for the good branch");
    assert_eq!(good["merged"], tip.as_str());
    let first_parent = ok(git_in(&base, &work, &["rev-parse", "main^1"]))
        .trim()
        .to_string();
    assert_eq!(
        first_parent, before,
        "one merge, the good branch's, on main"
    );
    let files = ok(git_in(&base, &work, &["ls-tree", "--name-only", "main"]));
    assert!(files.lines().any(|f| f == "good.txt"), "{files}");
    for f in ["bad.txt", "later.txt"] {
        assert!(!files.lines().any(|l| l == f), "{f} on main: {files}");
    }
    assert_eq!(
        std::fs::read_to_string(work.join("base.txt")).unwrap(),
        "main\n"
    );
    assert_no_queue_worktree(&base, &work);
    let _ = std::fs::remove_dir_all(&base);
}

/// FTR-005 R-3: `where --json` in an untracked folder suggests the facts its manifests show and
/// asks for them once, after the charter; a tracked folder asks nothing.
#[test]
fn where_suggests_the_facts_and_asks_for_them() {
    let (base, work) = togaf_scratch("where-facts");
    assert!(
        // path-compare: ok, the L-41 guard: the scratch folder is built from the same unresolved temp_dir()
        work.starts_with(std::env::temp_dir()),
        "the test's own folder"
    );
    let ok = |o: Output| {
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        o
    };
    ok(git_in(&base, &work, &["init", "-q", "-b", "main"]));
    std::fs::write(work.join("Cargo.toml"), "[package]\nname = \"shop\"\n").unwrap();
    std::fs::write(work.join("Dockerfile"), "FROM scratch\n").unwrap();
    let where_json = || -> serde_json::Value {
        serde_json::from_slice(&ok(run_in(&base, &work, &["where", "--json"])).stdout).unwrap()
    };
    let v = where_json();
    let facts = &v["suggested_facts"];
    assert_eq!(facts["languages"], serde_json::json!(["rust"]), "{v}");
    assert_eq!(facts["runtimes"], serde_json::json!(["native"]), "{v}");
    assert_eq!(facts["production"], serde_json::json!(["container"]), "{v}");
    let asked: Vec<&str> = v["ask_the_user"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|q| q.as_str())
        .filter(|q| q.starts_with("The project's facts"))
        .collect();
    assert_eq!(asked.len(), 1, "the facts are asked once: {v}");
    for named in [
        "suggested_facts",
        "kanbanr facts vocabulary",
        "kanbanr facts set",
    ] {
        assert!(asked[0].contains(named), "{named}: {}", asked[0]);
    }

    ok(run_in(
        &base,
        &work,
        &[
            "init",
            "shop",
            "--author",
            "A",
            "--email",
            "a@x",
            "--no-hooks",
        ],
    ));
    let v = where_json();
    assert_eq!(v["ask_the_user"], serde_json::json!([]), "{v}");
    let _ = std::fs::remove_dir_all(&base);
}

/// A fresh board for FTR-005's CLI tests: a data dir under the temp dir (L-41), the project
/// `demo` with one milestone, and a runner that returns (success, stdout, stderr).
fn facts_board(tag: &str) -> (PathBuf, impl Fn(&[&str]) -> (bool, String, String)) {
    let base = std::env::temp_dir().join(format!("kanbanr-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let data = base.join("data");
    let home = base.join("home");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(&data).unwrap();
    assert!(
        // path-compare: ok, the L-41 guard: the scratch folder is built from the same unresolved temp_dir()
        data.starts_with(std::env::temp_dir()),
        "the test's own board"
    );
    let run = move |args: &[&str]| -> (bool, String, String) {
        let mut all = vec!["--project", "demo"];
        all.extend_from_slice(args);
        let o = Command::new(cli())
            .args(&all)
            .current_dir(&base)
            .env("HOME", &home)
            .env_remove("CLAUDE_CONFIG_DIR")
            .env("KANBANR_DATA_DIR", &data)
            .env_remove("KANBANR_PROJECT")
            .env_remove("KANBANR_SERVER_URL")
            .env_remove("KANBANR_LOCAL")
            .env_remove("CLAUDECODE")
            .stdin(std::process::Stdio::null())
            .output()
            .expect("run kanbanr CLI");
        (
            o.status.success(),
            String::from_utf8_lossy(&o.stdout).to_string(),
            String::from_utf8_lossy(&o.stderr).to_string(),
        )
    };
    let ok = |r: (bool, String, String), what: &str| assert!(r.0, "{what}: {}", r.2);
    ok(
        run(&["identity", "--name", "Tester", "--email", "t@example.com"]),
        "identity",
    );
    ok(
        run(&["project", "init", "demo", "--description", "facts"]),
        "project init",
    );
    ok(
        run(&["milestone", "add", "--name", "M", "--code", "MS-1"]),
        "milestone",
    );
    (
        std::env::temp_dir().join(format!("kanbanr-{tag}-{}", std::process::id())),
        run,
    )
}

/// FTR-005 R-1: the CLI sets, shows and `--json`s the facts record; an unknown value is refused,
/// naming it; `vocabulary` lists the five questions.
#[test]
fn facts_set_and_show_round_trip() {
    let (base, run) = facts_board("facts-cli");
    let (ok, out, _) = run(&["facts"]);
    assert!(ok && out.contains("no project facts"), "{out}");

    let (ok, out, err) = run(&[
        "facts",
        "set",
        "--languages",
        "Rust, typescript",
        "--runtimes",
        "native,browser",
        "--production",
        "developer-machine",
        "--parts",
        "cli,web-ui",
        "--data",
        "files",
    ]);
    assert!(ok, "{err}");
    assert!(out.contains("facts saved"), "{out}");
    let (ok, out, _) = run(&["facts", "show"]);
    assert!(ok && out.contains("rust, typescript"), "{out}");
    assert!(out.contains("developer-machine"), "{out}");
    let (ok, out, _) = run(&["--json", "facts"]);
    assert!(ok);
    let v: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(
        v["languages"],
        serde_json::json!(["rust", "typescript"]),
        "{v}"
    );
    assert_eq!(v["parts"], serde_json::json!(["cli", "web-ui"]), "{v}");
    assert!(v["set_at"].as_str().is_some_and(|s| !s.is_empty()), "{v}");

    // Refused, naming the value; the record stays.
    let (ok, _, err) = run(&["facts", "set", "--languages", "cobol"]);
    assert!(!ok && err.contains("cobol"), "{err}");
    let (_, out, _) = run(&["--json", "facts"]);
    assert!(out.contains("typescript"), "{out}");

    // From a YAML file, replacing the whole record.
    let file = base.join("facts.yaml");
    std::fs::write(&file, "languages: [go]\nproduction: [server]\n").unwrap();
    let (ok, _, err) = run(&["facts", "set", "--from-file", file.to_str().unwrap()]);
    assert!(ok, "{err}");
    let (_, out, _) = run(&["--json", "facts"]);
    let v: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(v["languages"], serde_json::json!(["go"]), "{v}");
    assert_eq!(v["parts"], serde_json::json!([]), "{v}");

    let (ok, out, _) = run(&["facts", "vocabulary"]);
    assert!(ok, "{out}");
    for key in [
        "languages",
        "runtimes",
        "production",
        "parts",
        "data",
        "other:<text>",
    ] {
        assert!(out.contains(key), "{key}: {out}");
    }
    let _ = std::fs::remove_dir_all(&base);
}

/// FTR-005 R-5: `catalog init` writes the starter, a second refuses, `--force` rewrites and
/// `--print` writes nothing; the status names rows, gaps and an override.
#[test]
fn catalog_init_writes_the_starter_and_refuses_twice() {
    let (base, run) = facts_board("catalog-cli");
    let file = base.join("data/projects/demo/catalog.yaml");
    let (ok, out, _) = run(&["catalog"]);
    assert!(ok && out.contains("no catalog"), "{out}");

    let (ok, out, _) = run(&["catalog", "init", "--print"]);
    assert!(
        ok && out.contains("rows:") && out.contains("id: context"),
        "{out}"
    );
    assert!(!file.exists(), "--print writes nothing");

    let (ok, out, err) = run(&["catalog", "init"]);
    assert!(ok, "{err}");
    assert!(file.exists());
    assert!(out.contains("context") && out.contains("missing"), "{out}");
    assert!(out.contains("no project facts"), "{out}");

    let (ok, _, err) = run(&["catalog", "init"]);
    assert!(!ok && err.contains("--force"), "{err}");
    std::fs::write(&file, "rows: []\n").unwrap();
    let (ok, _, err) = run(&["catalog", "init", "--force"]);
    assert!(ok, "{err}");
    assert!(
        std::fs::read_to_string(&file)
            .unwrap()
            .contains("id: context")
    );

    // Off needs a reason and shows it; on clears it.
    let (ok, out, err) = run(&["catalog", "off", "security", "--why", "a toy with no users"]);
    assert!(ok, "{err}");
    assert!(out.contains("off (a toy with no users)"), "{out}");
    let (ok, out, _) = run(&["catalog", "on", "security"]);
    assert!(ok && !out.contains("a toy with no users"), "{out}");

    // JSON is the status; a row the catalog already has cannot be added again.
    let (ok, out, _) = run(&["--json", "catalog"]);
    assert!(ok);
    let v: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(v["starter"], 1, "{v}");
    assert!(v["rows"].as_array().is_some_and(|r| r.len() == 21), "{v}");
    let (ok, _, err) = run(&["catalog", "add", "context"]);
    assert!(!ok && err.contains("already has row"), "{err}");

    // Set from a file: a bad row is refused, naming it.
    let bad = base.join("bad.yaml");
    std::fs::write(
        &bad,
        "rows:\n  - id: context\n    title: C\n    answers: [sometimes]\n    for: [architect]\n    level: system\n    source: {kind: written, path: a.md}\n",
    )
    .unwrap();
    let (ok, _, err) = run(&["catalog", "set", "--from-file", bad.to_str().unwrap()]);
    assert!(!ok && err.contains("sometimes"), "{err}");
    let _ = std::fs::remove_dir_all(&base);
}

/// FTR-006 R-1: after `catalog baseline init` a move into the build stage is refused naming the
/// acceptance, and `config method` shows the part on; `catalog baseline` says where it stands, an
/// acceptance with system docs still unwritten is refused naming them, and `feature design
/// --template` prints a kind's skeleton and writes nothing. On a temporary board (L-41).
#[test]
fn baseline_init_turns_the_build_gate_on() {
    let (base, work) = togaf_scratch("baseline-init");
    assert!(
        // path-compare: ok, the L-41 guard: the scratch folder is built from the same unresolved temp_dir()
        base.starts_with(std::env::temp_dir()),
        "the test's own board"
    );
    togaf_board(&base, &work);
    let ok = |o: Output| {
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        String::from_utf8(o.stdout).unwrap()
    };
    ok(run_in(
        &base,
        &work,
        &["config", "workflow", "--preset", "togaf"],
    ));
    // The method off, so only the system baseline stands between the item and the build stage.
    ok(run_in(&base, &work, &["config", "method", "--off"]));
    for phase in ["Business Arch", "System Design"] {
        ok(run_in(
            &base,
            &work,
            &[
                "move",
                "FEAT-001",
                phase,
                "--override",
                "not what this test is about",
            ],
        ));
    }
    let shown = ok(run_in(&base, &work, &["catalog", "baseline"]));
    assert!(shown.contains("not initialised"), "{shown}");
    let refused = run_in(&base, &work, &["catalog", "baseline", "init"]);
    assert!(!refused.status.success());
    assert!(
        String::from_utf8_lossy(&refused.stderr).contains("kanbanr catalog init"),
        "{}",
        String::from_utf8_lossy(&refused.stderr)
    );

    ok(run_in(&base, &work, &["catalog", "init"]));
    let initialised = ok(run_in(&base, &work, &["catalog", "baseline", "init"]));
    assert!(
        initialised.contains("the build stage waits"),
        "{initialised}"
    );
    assert!(initialised.contains("awaiting acceptance"), "{initialised}");
    let method = ok(run_in(&base, &work, &["config", "method"]));
    assert!(
        method.contains("system-baseline on: Implementation"),
        "{method}"
    );

    let refused = run_in(&base, &work, &["move", "FEAT-001", "Implementation"]);
    assert!(!refused.status.success(), "the build stage must wait");
    let why = String::from_utf8_lossy(&refused.stderr).to_lowercase();
    assert!(
        why.contains("system baseline") && why.contains("not accepted"),
        "{why}"
    );

    // The starter's system docs are not written yet: acceptance is refused, naming them.
    let accept = run_in(
        &base,
        &work,
        &["catalog", "baseline", "accept", "--note", "ok"],
    );
    assert!(!accept.status.success());
    assert!(
        String::from_utf8_lossy(&accept.stderr).contains("context"),
        "{}",
        String::from_utf8_lossy(&accept.stderr)
    );
    let json: serde_json::Value = serde_json::from_str(&ok(run_in(
        &base,
        &work,
        &["--json", "catalog", "baseline"],
    )))
    .unwrap();
    assert_eq!(json["state"]["kind"], "awaiting", "{json}");
    assert_eq!(json["state"]["can_accept"], false, "{json}");

    // A kind's skeleton, and nothing written.
    let skeleton = ok(run_in(
        &base,
        &work,
        &["feature", "design", "--template", "--kind", "defect"],
    ));
    assert!(
        skeleton.contains("Cause") && skeleton.contains("Fix"),
        "{skeleton}"
    );
    let bare = run_in(&base, &work, &["feature", "design"]);
    assert!(!bare.status.success());
    let _ = std::fs::remove_dir_all(&base);
}

/// FTR-005 R-8: a board without the facts and catalog files sees no catalog line from `feature
/// add`, `move` or `doctor`; doctor gives its one facts hint.
#[test]
fn catalog_is_silent_without_one() {
    let (base, run) = facts_board("catalog-silent");
    let mut outputs = Vec::new();
    for args in [
        &["feature", "add", "--title", "Login", "--milestone", "MS-1"][..],
        &["move", "FEAT-001", "In Progress"][..],
    ] {
        let (ok, out, err) = run(args);
        assert!(ok, "{args:?}: {err}");
        outputs.push(format!("{out}{err}"));
    }
    let (_, out, err) = run(&["doctor"]);
    let doctor = format!("{out}{err}");
    // FTR-006's system-baseline gate names its own `kanbanr catalog baseline init`; that line is
    // not this catalog's.
    for text in outputs.iter().chain(std::iter::once(&doctor)) {
        let catalog_lines: Vec<&str> = text
            .lines()
            .filter(|l| l.to_lowercase().contains("catalog") && !l.contains("system baseline"))
            .collect();
        assert!(catalog_lines.is_empty(), "{catalog_lines:?}");
    }
    let hints = doctor.lines().filter(|l| l.contains("facts")).count();
    assert_eq!(hints, 1, "{doctor}");
    assert!(!base.join("data/projects/demo/catalog.yaml").exists());
    assert!(!base.join("data/projects/demo/facts.yaml").exists());
    let _ = std::fs::remove_dir_all(&base);
}

/// A board under `std::env::temp_dir()` (L-41) reached through `KANBANR_DATA_DIR`, with no code
/// repository, for the task commands (FTR-060). Returns a runner that asserts success and gives
/// stdout.
fn task_board(tag: &str) -> impl Fn(&[&str]) -> String {
    let base = std::env::temp_dir().join(format!("kanbanr-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let data = base.join("data");
    let home = base.join("home");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(&data).unwrap();
    assert!(
        // path-compare: ok, the L-41 guard: the scratch folder is built from the same unresolved temp_dir()
        data.starts_with(std::env::temp_dir()),
        "the test's own board"
    );
    let run = move |args: &[&str]| -> String {
        let o = Command::new(cli())
            .args(["--project", "demo"])
            .args(args)
            .current_dir(&base)
            .env("HOME", &home)
            .env_remove("CLAUDE_CONFIG_DIR")
            .env_remove("CLAUDECODE")
            .env_remove("KANBANR_PROJECT")
            .env("KANBANR_DATA_DIR", &data)
            .env_remove("KANBANR_SERVER_URL")
            .env_remove("KANBANR_LOCAL")
            .stdin(std::process::Stdio::null())
            .output()
            .expect("run kanbanr CLI");
        assert!(
            o.status.success(),
            "cmd {args:?} failed: {}",
            String::from_utf8_lossy(&o.stderr)
        );
        String::from_utf8(o.stdout).unwrap()
    };
    run(&["identity", "--name", "Tester", "--email", "t@example.com"]);
    run(&["project", "init", "demo"]);
    run(&["milestone", "add", "--name", "M", "--code", "MS-1"]);
    run
}

/// The tasks of an item as `--json` export gives them.
fn exported_tasks(run: &impl Fn(&[&str]) -> String, code: &str) -> Vec<serde_json::Value> {
    let v: serde_json::Value =
        serde_json::from_str(&run(&["export", code, "--format", "json"])).unwrap();
    v["todo_lists"][0]["tasks"].as_array().unwrap().clone()
}

/// FTR-060 R-1: `task add` and `task edit` record the tasks a task waits on, its files and its
/// estimate; `--estimate 90m` is 1.5 agent-hours; `task list` shows them; an empty value clears.
#[test]
fn task_add_and_edit_record_dependencies_files_and_estimate() {
    let run = task_board("task-fields");
    run(&["feature", "add", "--title", "Cart", "--milestone", "MS-1"]);
    run(&["todo", "add", "FEAT-001", "--description", "build"]);
    run(&["task", "add", "FEAT-001", "TL-001", "--text", "model"]);
    let out = run(&[
        "task",
        "add",
        "FEAT-001",
        "TL-001",
        "--text",
        "store",
        "--after",
        "T1",
        "--writes",
        "api/src/store.rs,api/src/batch.rs",
        "--reads",
        "api/src/models.rs",
        "--estimate",
        "90m",
    ]);
    assert!(out.contains("added task T2 to FEAT-001/TL-001"), "{out}");
    let tasks = exported_tasks(&run, "FEAT-001");
    assert_eq!(tasks[1]["depends_on"], serde_json::json!(["T1"]));
    assert_eq!(
        tasks[1]["writes"],
        serde_json::json!(["api/src/store.rs", "api/src/batch.rs"])
    );
    assert_eq!(tasks[1]["reads"], serde_json::json!(["api/src/models.rs"]));
    assert_eq!(tasks[1]["estimate_h"], serde_json::json!(1.5));
    // The first task records none of them.
    assert!(tasks[0].get("depends_on").is_none(), "{:?}", tasks[0]);
    assert!(tasks[0].get("estimate_h").is_none(), "{:?}", tasks[0]);

    let list = run(&["task", "list", "FEAT-001"]);
    let header = list.lines().find(|l| l.contains("KEY")).unwrap();
    for col in ["AFTER", "WRITES", "ESTIMATE", "SCOPE"] {
        assert!(header.contains(col), "{list}");
    }
    let t2 = list
        .lines()
        .find(|l| l.trim_start().starts_with("T2"))
        .unwrap();
    assert!(t2.contains(" T1 "), "{list}");
    assert!(t2.contains(" 2 "), "the writes count: {list}");
    assert!(t2.contains("1.5 h"), "{list}");
    assert!(t2.ends_with("store"), "{list}");

    // Edit each field; a bare number is hours, `2h` too.
    let out = run(&[
        "task",
        "edit",
        "FEAT-001",
        "TL-001",
        "T1",
        "--text",
        "the model",
        "--writes",
        "api/src/",
        "--estimate",
        "2h",
    ]);
    assert!(out.contains("edited task T1 of FEAT-001/TL-001"), "{out}");
    run(&[
        "task",
        "edit",
        "FEAT-001",
        "TL-001",
        "T2",
        "--estimate",
        "3",
    ]);
    let tasks = exported_tasks(&run, "FEAT-001");
    assert_eq!(tasks[0]["text"], "the model");
    assert_eq!(tasks[0]["writes"], serde_json::json!(["api/src/"]));
    assert_eq!(tasks[0]["estimate_h"], serde_json::json!(2.0));
    assert_eq!(tasks[1]["estimate_h"], serde_json::json!(3.0));

    // An empty value clears each field; what is not named stays.
    run(&[
        "task",
        "edit",
        "FEAT-001",
        "TL-001",
        "T2",
        "--after",
        "",
        "--reads",
        "",
        "--estimate",
        "",
    ]);
    let tasks = exported_tasks(&run, "FEAT-001");
    assert!(tasks[1].get("depends_on").is_none(), "{:?}", tasks[1]);
    assert!(tasks[1].get("reads").is_none(), "{:?}", tasks[1]);
    assert!(tasks[1].get("estimate_h").is_none(), "{:?}", tasks[1]);
    assert_eq!(
        tasks[1]["writes"],
        serde_json::json!(["api/src/store.rs", "api/src/batch.rs"])
    );
    let list = run(&["task", "list", "FEAT-001"]);
    let t2 = list
        .lines()
        .find(|l| l.trim_start().starts_with("T2"))
        .unwrap();
    assert!(!t2.contains(" T1 "), "{list}");
}

/// FTR-060 R-3: `ready --tasks` prints what runs, what can start now and why each other task
/// waits; `--lanes` proposes tasks to start together; `--json` gives the readiness itself.
#[test]
fn ready_tasks_lists_the_tasks_free_to_start_and_why_others_wait() {
    let run = task_board("ready-tasks");
    run(&["feature", "add", "--title", "Cart", "--milestone", "MS-1"]);
    run(&["feature", "add", "--title", "Later", "--milestone", "MS-1"]);
    run(&["move", "FEAT-001", "In Progress"]);
    run(&["todo", "add", "FEAT-001", "--description", "build"]);
    run(&["todo", "add", "FEAT-002", "--description", "build"]);
    let add = |text: &str, extra: &[&str]| {
        let mut args = vec!["task", "add", "FEAT-001", "TL-001", "--text", text];
        args.extend_from_slice(extra);
        run(&args);
    };
    add(
        "model",
        &["--writes", "api/src/models.rs", "--estimate", "2h"],
    );
    add("store", &["--after", "T1", "--writes", "api/src/store.rs"]);
    add("folder", &["--writes", "api/src/"]);
    add("web", &["--writes", "web/src/types.ts", "--estimate", "1h"]);
    run(&["task", "add", "FEAT-002", "TL-001", "--text", "later"]);
    run(&["task", "state", "FEAT-001", "TL-001", "T1", "InProgress"]);

    let out = run(&["ready", "--tasks", "--lanes", "2"]);
    let block = |title: &str| -> String {
        let start = out
            .find(&format!("{title}\n"))
            .unwrap_or_else(|| panic!("{out}"));
        let rest = &out[start + title.len() + 1..];
        let end = ["Running\n", "Ready\n", "Waiting\n", "Start together"]
            .iter()
            .filter_map(|t| rest.find(t))
            .min()
            .unwrap_or(rest.len());
        rest[..end].to_string()
    };
    let running = block("Running");
    assert!(running.contains("FEAT-001/TL-001/T1"), "{out}");
    let ready = block("Ready");
    assert!(ready.contains("FEAT-001/TL-001/T4"), "{out}");
    assert!(ready.contains("chain 1 h"), "{out}");
    assert!(!ready.contains("FEAT-001/TL-001/T2"), "{out}");
    assert!(!ready.contains("FEAT-001/TL-001/T3"), "{out}");
    let waiting = block("Waiting");
    assert!(waiting.contains("waits on FEAT-001/TL-001/T1"), "{out}");
    assert!(
        waiting.contains("writes api/src/models.rs, which FEAT-001/TL-001/T1 is writing"),
        "{out}"
    );
    assert!(
        waiting.contains("FEAT-002 is in Planned, not at the build stage"),
        "{out}"
    );
    assert!(
        out.contains("Start together (2 lanes): FEAT-001/TL-001/T4"),
        "{out}"
    );

    let v: serde_json::Value =
        serde_json::from_str(&run(&["--json", "ready", "--tasks", "--lanes", "2"])).unwrap();
    assert_eq!(v["running"][0]["id"], "FEAT-001/TL-001/T1");
    assert_eq!(v["ready"][0]["id"], "FEAT-001/TL-001/T4");
    assert_eq!(v["lanes"][0]["id"], "FEAT-001/TL-001/T4");
    let waits: Vec<&str> = v["waiting"]
        .as_array()
        .unwrap()
        .iter()
        .map(|w| w["id"].as_str().unwrap())
        .collect();
    assert_eq!(
        waits,
        [
            "FEAT-001/TL-001/T2",
            "FEAT-001/TL-001/T3",
            "FEAT-002/TL-001/T1"
        ]
    );
}

/// FTR-060 R-6: `scope drift` names a task whose commits touched a file it did not declare and,
/// once it is Completed, a declared file no commit touched; `--brief` gives one line for it and
/// `git doctor` warns with the same line.
#[test]
fn scope_drift_names_a_tasks_footprint_drift() {
    let fx = ScopeFx::new("footprint");
    fx.ok(
        &fx.work,
        &[
            "task",
            "edit",
            "FEAT-001",
            "TL-001",
            "T1",
            "--writes",
            "t1.rs,missing.rs",
        ],
    );
    fx.ok(
        &fx.work,
        &["scope", "issue", "build", "FEAT-001", "--task", "T1"],
    );
    let wt = fx.worktree("agent-footprint");
    fx.ok(&wt, &["scope", "claim", "SC-001"]);
    fx.ok(
        &wt,
        &["task", "state", "FEAT-001", "TL-001", "T1", "InProgress"],
    );
    for file in ["t1.rs", "other.rs"] {
        std::fs::write(wt.join(file), "fn work() {}\n").unwrap();
        fx.ok_git(&wt, &["add", file]);
    }
    fx.ok(&wt, &["commit", "-m", "work on T1"]);

    let undeclared = "FEAT-001/TL-001/T1 touched other.rs, not in its files";
    let untouched = "FEAT-001/TL-001/T1 is Completed and never touched missing.rs";
    let drift = fx.ok(&fx.work, &["scope", "drift"]);
    assert!(drift.contains(undeclared), "{drift}");
    assert!(!drift.contains(untouched), "not Completed yet: {drift}");

    fx.ok(
        &wt,
        &["task", "state", "FEAT-001", "TL-001", "T1", "Completed"],
    );
    let drift = fx.ok(&fx.work, &["scope", "drift"]);
    assert!(
        drift.contains(&format!("{undeclared}\n{untouched}")),
        "{drift}"
    );
    let brief = fx.ok(&fx.work, &["scope", "drift", "--brief"]);
    let one = format!("{undeclared}; {untouched}");
    assert_eq!(
        brief
            .lines()
            .filter(|l| l.contains("FEAT-001/TL-001/T1"))
            .count(),
        1,
        "{brief}"
    );
    assert!(brief.contains(&one), "{brief}");
    let doctor = fx.run(&fx.work, &["git", "doctor"]);
    let doctor = String::from_utf8_lossy(&doctor.stdout);
    assert!(doctor.contains(&one), "{doctor}");
}

/// The folder under `base` that holds `projects/<project>/` (the board `init` made), for tests
/// that read the board's files directly.
fn board_data_dir(base: &std::path::Path, project: &str) -> std::path::PathBuf {
    fn walk(dir: &std::path::Path, project: &str, depth: usize) -> Option<std::path::PathBuf> {
        if dir.join("projects").join(project).is_dir() {
            return Some(dir.to_path_buf());
        }
        if depth == 0 {
            return None;
        }
        for e in std::fs::read_dir(dir).ok()?.flatten() {
            let path = e.path();
            if path.is_dir()
                && path.file_name().is_some_and(|n| n != ".git")
                && let Some(found) = walk(&path, project, depth - 1)
            {
                return Some(found);
            }
        }
        None
    }
    walk(base, project, 4).expect("the board init made")
}

/// A board for FTR-061's tests: `shop` with sprints on, one item with tasks T1 (4 h, api/a.rs),
/// T2 after T1 (2 h, api/b.rs), T3 (1 h, web/c.ts) and T4 (no estimate, docs/d.md), and one item
/// with no tasks. Returns (base, work, the tasked item's code, the untasked one's).
fn flow_board(tag: &str) -> (std::path::PathBuf, std::path::PathBuf, String, String) {
    let (base, work) = togaf_scratch(tag);
    // The test's own board, never the repository's (L-41).
    // path-compare: ok, the L-41 guard: the scratch folder is built from the same unresolved temp_dir()
    assert!(work.starts_with(std::env::temp_dir()));
    let ok = |o: Output| {
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        String::from_utf8(o.stdout).unwrap()
    };
    let git = std::process::Command::new("git")
        .args(["init", "-q"])
        .current_dir(&work)
        .status()
        .unwrap();
    assert!(git.success());
    ok(run_in(
        &base,
        &work,
        &[
            "init",
            "shop",
            "--author",
            "A",
            "--email",
            "a@x",
            "--no-hooks",
        ],
    ));
    ok(run_in(
        &base,
        &work,
        &["config", "cadence", "--sprints", "on", "--git-model", "off"],
    ));
    ok(run_in(
        &base,
        &work,
        &["milestone", "add", "--name", "M", "--code", "MS-001"],
    ));
    let add = |title: &str| {
        let made = ok(run_in(
            &base,
            &work,
            &[
                "--json",
                "feature",
                "add",
                "--title",
                title,
                "--milestone",
                "MS-001",
            ],
        ));
        let made: serde_json::Value = serde_json::from_str(&made).unwrap();
        made["code"].as_str().unwrap().to_string()
    };
    let (tasked, untasked) = (add("Checkout"), add("Not broken down"));
    let bundle = base.join("tasks.json");
    std::fs::write(
        &bundle,
        serde_json::json!({"operations": [
            {"op": "todo.add", "ref": "t", "feature": tasked, "description": "Build", "code": "TL-001"},
            {"op": "task.add", "feature": tasked, "todo": "t", "key": "T1", "text": "core",
             "writes": ["api/a.rs"], "estimate_h": 4.0},
            {"op": "task.add", "feature": tasked, "todo": "t", "key": "T2", "text": "cli",
             "depends_on": ["T1"], "writes": ["api/b.rs"], "estimate_h": 2.0},
            {"op": "task.add", "feature": tasked, "todo": "t", "key": "T3", "text": "web",
             "writes": ["web/c.ts"], "estimate_h": 1.0},
            {"op": "task.add", "feature": tasked, "todo": "t", "key": "T4", "text": "docs",
             "writes": ["docs/d.md"]},
        ]})
        .to_string(),
    )
    .unwrap();
    ok(run_in(
        &base,
        &work,
        &["batch", "--file", bundle.to_str().unwrap()],
    ));
    (base, work, tasked, untasked)
}

/// FTR-061 R-5: `kanbanr plan` prints what runs, what is ready, what each blocked task waits on,
/// the critical path and a forecast per lane count (the sprint's own lanes among them), in hours,
/// with the only date the one a person set; `--json` carries the flow plan's keys, `--actuals`
/// each task's actuals from the task log.
#[test]
fn plan_shows_running_ready_blocked_the_critical_path_and_the_forecast() {
    let (base, work, code, untasked) = flow_board("plan-flow");
    let ok = |o: Output| {
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        String::from_utf8(o.stdout).unwrap()
    };
    let today = kanbanr_core::sprints::today().to_string();
    ok(run_in(
        &base,
        &work,
        &["sprint", "add", "--start", &today, "--lanes", "3"],
    ));
    ok(run_in(
        &base,
        &work,
        &["sprint", "plan", "SP-001", &code, &untasked],
    ));
    ok(run_in(&base, &work, &["sprint", "start", "SP-001"]));
    ok(run_in(
        &base,
        &work,
        &["task", "state", &code, "TL-001", "T1", "in-progress"],
    ));

    let t = |k: &str| format!("{code}/TL-001/{k}");
    // Before the item is at its build stage its open tasks are blocked on that.
    let early = ok(run_in(&base, &work, &["plan"]));
    assert!(
        early.contains(&format!("{code} is in ")) && early.contains("not at the build stage"),
        "{early}"
    );
    let data = board_data_dir(&base, "shop");
    assert!(
        // path-compare: ok, the L-41 guard: the scratch folder is built from the same unresolved temp_dir()
        data.starts_with(std::env::temp_dir()),
        "the test's own board"
    );
    let store = kanbanr_core::Store::new(data);
    let build = store
        .load_meta("shop")
        .unwrap()
        .config
        .role_status(kanbanr_core::config::Role::Build)
        .expect("a build stage");
    store.move_feature("shop", &code, &build).unwrap();

    // The running sprint is the default scope.
    let out = ok(run_in(&base, &work, &["plan"]));
    assert!(out.contains("Plan for sprint:SP-001"), "{out}");
    assert!(
        out.contains("Remaining 8.0 agent-h · critical path 6.0 h over 2 tasks"),
        "{out}"
    );
    assert!(
        out.contains(&format!("Critical path: {} → {}", t("T1"), t("T2"))),
        "{out}"
    );
    let block = |name: &str| -> String {
        let start = out
            .find(&format!("\n{name}\n"))
            .unwrap_or_else(|| panic!("no {name} block: {out}"));
        let rest = &out[start + name.len() + 2..];
        rest[..rest.find("\n\n").unwrap_or(rest.len())].to_string()
    };
    let running = block("Running");
    assert!(running.contains(&t("T1")), "{running}");
    assert!(running.contains("of 4.0 h"), "{running}");
    let ready = block("Ready");
    assert!(
        ready.contains(&t("T3")) && ready.contains(&t("T4")),
        "{out}"
    );
    let blocked = block("Blocked");
    assert!(blocked.contains(&t("T2")), "{blocked}");
    assert!(
        blocked.contains(&format!("waits on {}", t("T1"))),
        "{blocked}"
    );
    let forecast = block("Forecast (hours from now)");
    for lanes in ["1 lane · ", "3 lanes · ", "4 lanes · ", "8 lanes · "] {
        assert!(forecast.contains(lanes), "{lanes}: {forecast}");
    }
    assert!(forecast.contains("critical path 6.0 h"), "{forecast}");
    assert!(
        out.contains(&format!(
            "1 task has no estimate (counted as 1 h): {}",
            t("T4")
        )),
        "{out}"
    );
    assert!(
        out.contains(&format!("1 item has no tasks: {untasked}")),
        "{out}"
    );
    assert!(out.contains("build share 0.25 (assumed)"), "{out}");
    assert!(out.contains("SP-001 ends "), "{out}");
    assert!(out.contains("(set by the person)"), "{out}");
    assert!(!out.contains(" day"), "no calendar days: {out}");

    // --json: the flow plan's keys; the sprint's lanes are among the forecasts.
    let json: serde_json::Value =
        serde_json::from_str(&ok(run_in(&base, &work, &["--json", "plan"]))).unwrap();
    for key in [
        "scope",
        "total_h",
        "done_h",
        "remaining_h",
        "critical_path",
        "critical_h",
        "widest",
        "profile",
        "running",
        "ready",
        "blocked",
        "forecasts",
        "build_share",
        "build_share_measured",
        "unestimated",
        "untasked_items",
        "outside",
        "ratios",
        "dates",
    ] {
        assert!(json.get(key).is_some(), "{key}: {json}");
    }
    let lanes: Vec<u64> = json["forecasts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["lanes"].as_u64().unwrap())
        .collect();
    assert_eq!(lanes, [1, 3, 4, 8]);
    assert!(json.get("actuals").is_none());

    // --actuals: each task's actuals; T1 is running.
    let json: serde_json::Value =
        serde_json::from_str(&ok(run_in(&base, &work, &["--json", "plan", "--actuals"]))).unwrap();
    assert!(
        json["actuals"][t("T1")]["running_since"].is_string(),
        "{json}"
    );
    let text = ok(run_in(&base, &work, &["plan", "--actuals"]));
    assert!(text.contains("Actuals (task log)"), "{text}");
    assert!(text.contains(&format!("{}  agent ", t("T1"))), "{text}");

    // Another scope, given lanes and slots; two scopes at once are refused.
    let open = ok(run_in(
        &base,
        &work,
        &["plan", "--open", "--lanes", "2", "--slots", "1"],
    ));
    assert!(open.contains("Plan for open"), "{open}");
    assert!(open.contains("2 lanes · 1 build slot → "), "{open}");
    let both = run_in(&base, &work, &["plan", "--open", "--sprint", "SP-001"]);
    assert!(!both.status.success());
    let none = run_in(&base, &work, &["plan", "--sprint", "SP-404"]);
    assert!(!none.status.success());

    let _ = std::fs::remove_dir_all(&base);
}

/// FTR-061 R-3: completing a task with `--tokens`, `--cost-usd` and `--model` keeps them in the
/// task log, with the totals of the builds this repository's build log holds for the task since it
/// last went in progress; an earlier build and another task's are not counted.
#[test]
fn task_state_records_tokens_and_build_time_on_completion() {
    use kanbanr_core::buildplan::{self, BuildRow};
    use kanbanr_core::models::TaskState;
    let (base, work, code, _) = flow_board("task-report");
    let ok = |o: Output| {
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        String::from_utf8(o.stdout).unwrap()
    };
    let id = format!("{code}/TL-001/T1");
    ok(run_in(
        &base,
        &work,
        &["task", "state", &code, "TL-001", "T1", "in-progress"],
    ));

    // The build log of this repository: two builds of T1 since it went in progress, one before,
    // and one of another task.
    let common = std::process::Command::new("git")
        .args(["rev-parse", "--path-format=absolute", "--git-common-dir"])
        .current_dir(&work)
        .output()
        .unwrap();
    let dir = buildplan::repo_dir(std::path::Path::new(
        String::from_utf8(common.stdout).unwrap().trim(),
    ));
    let now = kanbanr_core::now_rfc3339();
    let row = |at: &str, task: &str, exit: i32, run_ms: u64, queued_ms: u64| BuildRow {
        at: at.into(),
        task: Some(task.into()),
        kind: "test".into(),
        exit,
        run_ms,
        queued_ms,
        ..BuildRow::default()
    };
    for r in [
        row("2000-01-01T00:00:00Z", &id, 0, 99_000, 99),
        row(&now, &id, 0, 1_000, 200),
        row(&now, &id, 1, 3_000, 50),
        row(&now, &format!("{code}/TL-001/T3"), 0, 7_000, 7),
    ] {
        buildplan::append_row(&dir, &r).unwrap();
    }

    ok(run_in(
        &base,
        &work,
        &[
            "task",
            "state",
            &code,
            "TL-001",
            "T1",
            "completed",
            "--tokens",
            "1234",
            "--cost-usd",
            "0.42",
            "--model",
            "claude-test",
        ],
    ));

    let data = board_data_dir(&base, "shop");
    assert!(
        // path-compare: ok, the L-41 guard: the scratch folder is built from the same unresolved temp_dir()
        data.starts_with(std::env::temp_dir()),
        "the test's own board"
    );
    let events: Vec<_> = kanbanr_core::tasklog::read_all(&data, "shop")
        .into_iter()
        .filter(|e| e.task_id() == id)
        .collect();
    assert_eq!(events.len(), 2, "{events:?}");
    assert_eq!(
        (events[0].from, events[0].to),
        (TaskState::NotStarted, TaskState::InProgress)
    );
    assert_eq!(events[0].tokens, None);
    assert_eq!(events[0].build, None);
    let done = &events[1];
    assert_eq!(
        (done.from, done.to),
        (TaskState::InProgress, TaskState::Completed)
    );
    assert_eq!(done.tokens, Some(1234));
    assert_eq!(done.cost_usd, Some(0.42));
    assert_eq!(done.model.as_deref(), Some("claude-test"));
    let build = done.build.expect("the build totals");
    assert_eq!(
        (build.runs, build.red, build.run_ms, build.wait_ms),
        (2, 1, 4_000, 250)
    );

    // A task with no builds since it started sends none.
    ok(run_in(
        &base,
        &work,
        &["task", "state", &code, "TL-001", "T4", "in-progress"],
    ));
    ok(run_in(
        &base,
        &work,
        &["task", "state", &code, "TL-001", "T4", "completed"],
    ));
    let t4 = kanbanr_core::tasklog::read_all(&data, "shop")
        .into_iter()
        .rfind(|e| e.task_id() == format!("{code}/TL-001/T4"))
        .unwrap();
    assert_eq!(t4.to, TaskState::Completed);
    assert_eq!((t4.build, t4.tokens), (None, None));

    let _ = std::fs::remove_dir_all(&base);
}

/// FTR-062 R-9: `kanbanr build bench` with a stub `cargo` that logs where and how it ran: every
/// scenario runs before (plain, no slot, the environment as it is) and after (through the slots
/// with the project's jobs), each mode in its own fresh worktree; warm touches `lib.rs` in it;
/// slots runs three checks under 2 × 5 and under 3 × 3; a target folder from the environment is
/// never used; every row is in the build log, the bench worktrees are gone and the checkout is
/// as it was.
#[cfg(unix)]
#[test]
fn build_bench_records_before_and_after_rows_for_each_scenario() {
    use std::os::unix::fs::PermissionsExt;
    let (base, work) = diagram_scratch("bench");
    let board =
        PathBuf::from(String::from_utf8_lossy(&run_in(&base, &work, &["where"]).stdout).trim());
    assert!(
        board
            .canonicalize()
            .unwrap()
            .starts_with(base.canonicalize().unwrap()),
        "{}",
        board.display()
    );
    let ok = |o: Output| {
        assert!(
            o.status.success(),
            "{}{}",
            String::from_utf8_lossy(&o.stdout),
            String::from_utf8_lossy(&o.stderr)
        );
        String::from_utf8_lossy(&o.stdout).to_string()
    };
    ok(git_in(&base, &work, &["config", "user.name", "T"]));
    ok(git_in(&base, &work, &["config", "user.email", "t@x"]));
    let lib = work.join("api/crates/kanbanr-core/src/lib.rs");
    std::fs::create_dir_all(lib.parent().unwrap()).unwrap();
    std::fs::write(&lib, "pub fn core() {}\n").unwrap();
    std::fs::write(work.join(".gitignore"), ".claude/\n").unwrap();
    ok(git_in(&base, &work, &["add", "-A"]));
    ok(git_in(&base, &work, &["commit", "-q", "-m", "base"]));
    ok(run_in(
        &base,
        &work,
        &[
            "config",
            "build",
            "--sccache",
            "off",
            "--jobs-per-slot",
            "3",
            "--max-load",
            "1000",
            "--reserve-mem-gib",
            "0",
            // No vCPU reserve, so a small runner's jobs are capped only by its CPU count (DEF-129).
            "--reserve-cpus",
            "0",
        ],
    ));
    let bin = base.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let calls = base.join("cargo-calls.txt");
    let cargo = bin.join("cargo");
    std::fs::write(
        &cargo,
        format!(
            "#!/bin/sh\necho 'test result: ok (cargo on stdout)'\nwarm=$(grep -c 'bench: warm' crates/kanbanr-core/src/lib.rs)\necho \
             \"$PWD|$*|jobs=${{CARGO_BUILD_JOBS:-}}|target=${{CARGO_TARGET_DIR:-}}|warm=$warm\" >> {}\n",
            calls.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&cargo, std::fs::Permissions::from_mode(0o755)).unwrap();
    let path = format!(
        "{}:{}",
        bin.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let bench = |args: &[&str]| {
        Command::new(cli())
            .args(["--json", "build"])
            .args(args)
            .current_dir(&work)
            .env("HOME", base.join("home"))
            .env("PATH", &path)
            .env("KANBANR_BUILD_DIR", base.join("machine"))
            .env("CARGO_TARGET_DIR", base.join("shared-target"))
            .env_remove("CARGO_BUILD_JOBS")
            .env_remove("KANBANR_DATA_DIR")
            .env_remove("KANBANR_PROJECT")
            .env_remove("CLAUDECODE")
            .stdin(std::process::Stdio::null())
            .output()
            .expect("run kanbanr CLI")
    };

    let rows: Vec<serde_json::Value> = serde_json::from_str(&ok(bench(&["bench"]))).unwrap();
    let notes: Vec<String> = rows
        .iter()
        .map(|r| {
            assert_eq!(r["kind"], "bench", "{r}");
            assert_eq!(r["exit"], 0, "{r}");
            r["note"]
                .as_str()
                .unwrap()
                .split(';')
                .next()
                .unwrap()
                .to_string()
        })
        .collect();
    assert_eq!(
        notes,
        [
            "cold/before",
            "warm/before",
            "task/before",
            "cold/after",
            "warm/after",
            "task/after",
            "slots/2x5",
            "slots/2x5",
            "slots/2x5",
            "slots/3x3",
            "slots/3x3",
            "slots/3x3",
        ]
    );
    for r in &rows[..3] {
        assert_eq!(r["queued_ms"], 0, "a before run takes no slot: {r}");
    }

    // One cargo call per row, in each mode's own worktree, never in the shared target folder.
    let text = std::fs::read_to_string(&calls).unwrap();
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), 12, "{text}");
    let field = |l: &str, i: usize| l.split('|').nth(i).unwrap().to_string();
    let tree = |l: &str| {
        let pwd = field(l, 0);
        let p = Path::new(&pwd);
        assert_eq!(p.file_name().unwrap(), "api", "{l}");
        let t = p.parent().unwrap();
        assert!(
            t.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("bench-"),
            "{l}"
        );
        assert!(t.parent().unwrap().ends_with(".claude/worktrees"), "{l}");
        t.to_path_buf()
    };
    assert!(lines.iter().all(|l| field(l, 3) == "target="), "{text}");
    assert_eq!(field(lines[0], 1), "check --locked -p kanbanr-core");
    assert_eq!(
        field(lines[2], 1),
        "test --locked -p kanbanr-core --lib models::"
    );
    // Before: as it is (no jobs set here); after: the project's 3 jobs; slots: 5, then 3.
    let jobs: Vec<String> = lines.iter().map(|l| field(l, 2)).collect();
    assert_eq!(&jobs[..3], ["jobs=", "jobs=", "jobs="], "{text}");
    let cpus = std::thread::available_parallelism().map_or(1, |n| n.get());
    let want = format!("jobs={}", 3.min(cpus));
    assert_eq!(&jobs[3..6], [want.clone(), want.clone(), want], "{text}");
    let mut slot_jobs: Vec<String> = jobs[6..].to_vec();
    slot_jobs.sort();
    assert_eq!(
        slot_jobs,
        ["jobs=3", "jobs=3", "jobs=3", "jobs=5", "jobs=5", "jobs=5"],
        "{text}"
    );
    let warm: Vec<String> = lines[..6].iter().map(|l| field(l, 4)).collect();
    assert_eq!(
        warm,
        ["warm=0", "warm=1", "warm=0", "warm=0", "warm=1", "warm=0"],
        "{text}"
    );
    let before = tree(lines[0]);
    assert!(lines[..3].iter().all(|l| tree(l) == before), "{text}");
    let after = tree(lines[3]);
    assert!(lines[3..6].iter().all(|l| tree(l) == after), "{text}");
    assert_ne!(before, after, "each mode in a fresh worktree: {text}");
    let mut slot_trees: Vec<PathBuf> = lines[6..].iter().map(|l| tree(l)).collect();
    slot_trees.sort();
    slot_trees.dedup();
    assert_eq!(
        slot_trees.len(),
        6,
        "three fresh worktrees per setting: {text}"
    );
    assert!(!slot_trees.contains(&before) && !slot_trees.contains(&after));

    // Every row is in the repository's build log; the bench worktrees are gone; the checkout is
    // as it was.
    let log: Vec<serde_json::Value> = serde_json::from_str(&ok(bench(&["log"]))).unwrap();
    assert_eq!(log.iter().filter(|r| r["kind"] == "bench").count(), 12);
    let list = ok(git_in(&base, &work, &["worktree", "list", "--porcelain"]));
    assert!(!list.contains("/bench-"), "{list}");
    let left: Vec<String> = std::fs::read_dir(work.join(".claude").join("worktrees"))
        .map(|d| {
            d.flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    assert!(left.is_empty(), "{left:?}");
    assert_eq!(std::fs::read_to_string(&lib).unwrap(), "pub fn core() {}\n");
    assert!(ok(git_in(&base, &work, &["status", "--porcelain"])).is_empty());

    // One scenario alone; warm brings cold; an unknown one is refused.
    let rows: Vec<serde_json::Value> =
        serde_json::from_str(&ok(bench(&["bench", "--scenario", "warm"]))).unwrap();
    let notes: Vec<&str> = rows
        .iter()
        .map(|r| r["note"].as_str().unwrap().split(';').next().unwrap())
        .collect();
    assert_eq!(
        notes,
        ["cold/before", "warm/before", "cold/after", "warm/after"]
    );
    let o = bench(&["bench", "--scenario", "hot"]);
    assert!(!o.status.success());
    let _ = std::fs::remove_dir_all(&base);
}

/// Commit everything in a JsonFixture's work folder, so `git grep` sees it (MNT-001).
fn mnt001_commit_all(fx: &JsonFixture) {
    for args in [
        &["add", "-A"][..],
        &["commit", "-q", "-m", "[no-ref] tests"][..],
    ] {
        let o = Command::new("git")
            .args(args)
            .current_dir(&fx.work)
            .env("HOME", &fx.home)
            .env("GIT_AUTHOR_NAME", "T")
            .env("GIT_AUTHOR_EMAIL", "t@x")
            .env("GIT_COMMITTER_NAME", "T")
            .env("GIT_COMMITTER_EMAIL", "t@x")
            .output()
            .expect("run git");
        assert!(o.status.success(), "git {args:?}: {o:?}");
    }
}

/// Define FEAT-001 (or another item) of a JsonFixture with one requirement naming these tests,
/// each `(name, kind)` (MNT-001).
fn mnt001_define(fx: &JsonFixture, code: &str, tests: &[(&str, &str)]) {
    let mut yaml = String::from(
        "statement: Keep a cart\nrequirements:\n  - kind: functional\n    \
         text: \"WHEN a cart is abandoned, THE SYSTEM SHALL retain it.\"\n    tests:\n",
    );
    for (name, kind) in tests {
        yaml.push_str(&format!(
            "      - name: '{name}'\n        kind: {kind}\n        state: planned\n"
        ));
    }
    let def = fx.home.join(format!("{code}-def.yaml"));
    std::fs::write(&def, yaml).unwrap();
    fx.run(&["feature", "define", code, "--file", def.to_str().unwrap()]);
}

/// MNT-001 R-1: `kanbanr tests` locates each tracked test by its kind in the project's git
/// repository — a Rust unit test in its module's file, an integration test in `tests/`, a Python
/// test by its file and name, a monitor check by the name its script prints, a test file by its
/// path — and reports a name defined nowhere as not found.
#[test]
fn tests_locates_rust_python_web_and_file_names_in_the_project() {
    let fx = JsonFixture::new("mnt001-locate");
    let w = &fx.work;
    for (path, text) in [
        ("src/lib.rs", "mod tests {\n    fn a() {}\n}\n"),
        ("tests/local_mode.rs", "fn b() {}\n"),
        (
            "scripts/tests/test_x.py",
            "class C:\n    def test_d(self):\n        pass\n",
        ),
        ("web/scripts/check-y.mjs", "console.log('web::y ok');\n"),
        ("src/z.test.ts", "it('z', () => {});\n"),
    ] {
        let file = w.join(path);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, text).unwrap();
    }
    mnt001_commit_all(&fx);
    let names = [
        "lib::tests::a",
        "local_mode::b",
        "test_x.C.test_d",
        "web::y",
        "src/z.test.ts",
        "gone::tests::missing",
    ];
    let tests: Vec<(&str, &str)> = names.iter().map(|n| (*n, "unit")).collect();
    mnt001_define(&fx, "FEAT-001", &tests);

    let v = fx.json(&["--json", "tests"]);
    let rows = v["rows"].as_array().unwrap_or_else(|| panic!("{v}"));
    let found = |name: &str| {
        rows.iter()
            .find(|r| r["test"] == name)
            .unwrap_or_else(|| panic!("{name} not listed: {v}"))["found"]
            .as_bool()
    };
    for name in &names[..5] {
        assert_eq!(found(name), Some(true), "{name}: {v}");
    }
    assert_eq!(found("gone::tests::missing"), Some(false), "{v}");
    // Each found test sits where its name says, so none is "defined elsewhere".
    assert!(
        rows.iter()
            .all(|r| r["elsewhere"].as_array().is_none_or(|e| e.is_empty())),
        "{v}"
    );
    // Planned, so never run; only the missing one is unwritten.
    let never: Vec<_> = v["never_run"].as_array().unwrap().iter().collect();
    assert_eq!(never.len(), 6, "{v}");
    assert_eq!(
        never.iter().filter(|n| n["written"] == false).count(),
        1,
        "{v}"
    );
    let text = fx.run(&["tests"]);
    assert!(text.contains("Never run (6: 5 written)"), "{text}");
    assert!(
        text.contains("FEAT-001 R-1 gone::tests::missing — not written"),
        "{text}"
    );
}

/// MNT-001 R-5: `kanbanr tests` counts the open manual checks per item and per release, and the
/// open walkthrough tests apart.
#[test]
fn tests_reports_open_manual_checks_per_release() {
    let fx = JsonFixture::new("mnt001-manual");
    fx.run(&["config", "cadence", "--releases", "on"]);
    fx.run(&["release", "add", "v1.0.0"]);
    fx.run(&[
        "feature",
        "add",
        "--title",
        "Cart sharing",
        "--milestone",
        "MS-001",
    ]);
    mnt001_define(
        &fx,
        "FEAT-001",
        &[
            ("manual: the cart reads clearly", "manual"),
            (
                "walkthrough: a returning shopper sees the cart",
                "walkthrough",
            ),
        ],
    );
    mnt001_define(
        &fx,
        "FEAT-002",
        &[("manual: sharing reads clearly", "manual")],
    );
    fx.run(&["release", "plan", "v1.0.0", "FEAT-001"]);

    let v = fx.json(&["--json", "tests"]);
    let m = &v["manual"];
    assert_eq!(
        (m["total"].as_u64(), m["open"].as_u64()),
        (Some(2), Some(2)),
        "{v}"
    );
    assert_eq!(m["per_release"]["v1.0.0"], 1, "{v}");
    assert_eq!(m["per_item"]["FEAT-001"], 1, "{v}");
    assert_eq!(m["per_item"]["FEAT-002"], 1, "{v}");
    assert_eq!(m["walkthrough_open"], 1, "{v}");

    let text = fx.run(&["tests"]);
    assert!(text.contains("Manual checks open (2 of 2)"), "{text}");
    assert!(text.contains("  per release: v1.0.0 1\n"), "{text}");
    assert!(
        text.contains("  per item: FEAT-001 1, FEAT-002 1\n"),
        "{text}"
    );
    assert!(text.contains("  walkthrough tests open: 1\n"), "{text}");
}

/// MNT-001 R-8: from the project folder, `kanbanr doctor` carries one evidence warning with the
/// reconciliation's counts, and the core doctor route answers the same line, so the monitor's
/// Workflow page shows it too; from outside the project folder there is no repository to
/// reconcile against, so no evidence line.
#[test]
fn doctor_summarises_the_evidence_when_run_from_the_project_folder() {
    let fx = JsonFixture::new("mnt001-doctor");
    std::fs::create_dir_all(fx.work.join("src")).unwrap();
    std::fs::write(fx.work.join("src").join("lib.rs"), "fn kept() {}\n").unwrap();
    mnt001_commit_all(&fx);
    let def = fx.home.join("FEAT-001-def.yaml");
    std::fs::write(
        &def,
        "statement: Keep a cart\nrequirements:\n  - kind: functional\n    \
         text: \"WHEN a cart is abandoned, THE SYSTEM SHALL retain it.\"\n    tests:\n      \
         - name: 'cart::tests::gone'\n        kind: unit\n        state: green\n        \
         checked_rev: 1a2b3c4\n      \
         - name: 'manual: the cart reads clearly'\n        kind: manual\n        state: planned\n",
    )
    .unwrap();
    fx.run(&[
        "feature",
        "define",
        "FEAT-001",
        "--file",
        def.to_str().unwrap(),
    ]);
    let line = "evidence: 1 recorded result(s) name a test not in the repository, \
                0 green result(s) name a revision that never held the test, \
                1 manual check(s) open — kanbanr tests";

    let text = fx.run(&["doctor"]);
    assert_eq!(text.matches(line).count(), 1, "{text}");

    // The core route the monitor reads carries the same line.
    let where_json = fx.json(&["--json", "where"]);
    let board = PathBuf::from(where_json["data_dir"].as_str().unwrap());
    let store = kanbanr_core::store::Store::new(&board);
    let body = kanbanr_core::dispatch::dispatch_in(
        &store,
        "GET",
        "/projects/shop/doctor",
        None,
        Some(&fx.work),
    )
    .unwrap();
    let report: serde_json::Value = serde_json::from_str(&body).unwrap();
    let messages: Vec<&str> = report["issues"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|i| i["message"].as_str())
        .collect();
    assert_eq!(messages.iter().filter(|m| **m == line).count(), 1, "{body}");

    // From outside the project folder: no repository, no evidence line.
    let o = Command::new(cli())
        .args([
            "--data-dir",
            board.to_str().unwrap(),
            "--project",
            "shop",
            "doctor",
        ])
        .current_dir(&fx.home)
        .env("HOME", &fx.home)
        .env_remove("CLAUDE_CONFIG_DIR")
        .env_remove("KANBANR_DATA_DIR")
        .env_remove("KANBANR_PROJECT")
        .stdin(std::process::Stdio::null())
        .output()
        .expect("run kanbanr CLI");
    let outside = String::from_utf8_lossy(&o.stdout);
    assert!(o.status.success(), "{o:?}");
    assert!(!outside.contains("evidence:"), "{outside}");
}

// ---- repository docs at a position (FTR-004) ----

/// A `view_scratch` board (project `shop`, `docs/overview.md` on main) with sprints and releases
/// on, one milestone and one item. Returns the base, the work folder and the item's code.
fn doc_at_scratch(tag: &str) -> (PathBuf, PathBuf, String) {
    let (base, work) = view_scratch(tag);
    assert!(
        std::fs::canonicalize(&work)
            .unwrap()
            .starts_with(std::fs::canonicalize(std::env::temp_dir()).unwrap()),
        "the scratch repository must be under the temporary directory (L-41)"
    );
    let ok = |o: Output| {
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        String::from_utf8(o.stdout).unwrap()
    };
    ok(run_in(
        &base,
        &work,
        &[
            "config",
            "cadence",
            "--releases",
            "on",
            "--git-model",
            "off",
        ],
    ));
    ok(run_in(
        &base,
        &work,
        &["config", "cadence", "--sprints", "on"],
    ));
    ok(run_in(
        &base,
        &work,
        &["milestone", "add", "--name", "M", "--code", "MS-001"],
    ));
    let made = ok(run_in(
        &base,
        &work,
        &[
            "--json",
            "feature",
            "add",
            "--title",
            "Read docs",
            "--milestone",
            "MS-001",
        ],
    ));
    let made: serde_json::Value = serde_json::from_str(&made).unwrap();
    let code = made["code"].as_str().unwrap().to_string();
    (base, work, code)
}

/// Commit `text` as `path` on a new branch `branch` cut from main, then go back to main.
fn commit_on_branch(base: &Path, work: &Path, branch: &str, path: &str, text: &str) {
    let ok = |o: Output| {
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        o
    };
    ok(git_in(
        base,
        work,
        &["checkout", "-q", "-b", branch, "main"],
    ));
    let file = work.join(path);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, text).unwrap();
    ok(git_in(base, work, &["add", path]));
    ok(git_in(
        base,
        work,
        &["commit", "-q", "--no-verify", "-m", "[no-ref] work"],
    ));
    ok(git_in(base, work, &["checkout", "-q", "main"]));
}

/// FTR-004 R-8: `doc show <PATH> --at <PICK>` reads a code-repository doc at an item, a sprint, a
/// release and main: four positions, four texts, each from git with the checkout untouched. The
/// first line is the banner, then a blank line, then the text; `--json` prints the answer; a doc
/// missing there names the position and exits 1; a commit the repository lacks exits 6.
#[test]
fn doc_show_at_reads_a_repository_doc_at_an_item_a_sprint_a_release_and_main() {
    let (base, work, code) = doc_at_scratch("doc-show-at");
    let ok = |o: Output| {
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        String::from_utf8(o.stdout).unwrap()
    };
    ok(run_in(
        &base,
        &work,
        &["sprint", "add", "--start", "2026-10-05"],
    ));
    ok(run_in(&base, &work, &["release", "add", "v0.1.0"]));
    let doc = "docs/overview.md";
    commit_on_branch(
        &base,
        &work,
        &format!("feat/{code}-read-docs"),
        doc,
        "item\n",
    );
    commit_on_branch(&base, &work, "sprint/SP-001", doc, "sprint\n");
    commit_on_branch(&base, &work, "release/v0.1.0", doc, "release\n");
    // An uncommitted edit on the checkout: no pick but the working tree shows it.
    std::fs::write(work.join(doc), "uncommitted\n").unwrap();
    let head = tip(&base, &work, "HEAD");
    let refs_before = String::from_utf8(git_in(&base, &work, &["for-each-ref"]).stdout).unwrap();

    for (pick, text, label) in [
        (
            code.as_str(),
            "item\n",
            format!("{code} · feat/{code}-read-docs @ "),
        ),
        (
            "SP-001",
            "sprint\n",
            "SP-001 · sprint/SP-001 @ ".to_string(),
        ),
        (
            "v0.1.0",
            "release\n",
            "v0.1.0 · release/v0.1.0 @ ".to_string(),
        ),
        ("main", "# Overview\n", "main @ ".to_string()),
    ] {
        let out = ok(run_in(&base, &work, &["doc", "show", doc, "--at", pick]));
        let mut lines = out.splitn(3, '\n');
        let banner = lines.next().unwrap();
        assert!(
            banner.starts_with(&format!("{doc} · at {label}")),
            "{pick}: {banner}"
        );
        assert!(banner.contains(" · from git ("), "{pick}: {banner}");
        assert_eq!(
            lines.next(),
            Some(""),
            "{pick}: a blank line after the banner"
        );
        assert_eq!(lines.next().unwrap().trim_end(), text.trim_end(), "{pick}");

        let json: serde_json::Value = serde_json::from_str(&ok(run_in(
            &base,
            &work,
            &["--json", "doc", "show", doc, "--at", pick],
        )))
        .unwrap();
        assert_eq!(json["text"], text, "{pick}");
        assert_eq!(json["source"], "git", "{pick}");
        assert_eq!(json["path"], doc, "{pick}");
        assert_eq!(json["missing"], false, "{pick}");
    }
    // The working tree: from disk, with the uncommitted text.
    let out = ok(run_in(
        &base,
        &work,
        &["doc", "show", doc, "--at", "worktree"],
    ));
    let banner = out.lines().next().unwrap();
    assert!(
        banner.starts_with(&format!("{doc} · at working tree @ ")),
        "{banner}"
    );
    assert!(
        banner.contains("from disk, with uncommitted changes"),
        "{banner}"
    );
    assert!(out.ends_with("uncommitted\n"), "{out}");

    // A doc missing at the position: the reason, exit 1.
    let o = run_in(
        &base,
        &work,
        &["doc", "show", "docs/none.md", "--at", "main"],
    );
    assert_eq!(o.status.code(), Some(1), "{o:?}");
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(
        err.contains("docs/none.md is not in the repository at main @"),
        "{err}"
    );
    // A commit the repository lacks: exit 6, as FTR-003's position commands answer.
    let o = run_in(
        &base,
        &work,
        &[
            "doc",
            "show",
            doc,
            "--at",
            "0123456789abcdef0123456789abcdef01234567",
        ],
    );
    assert_eq!(o.status.code(), Some(6), "{o:?}");

    // Nothing was checked out or moved.
    assert_eq!(tip(&base, &work, "HEAD"), head);
    assert_eq!(
        String::from_utf8(git_in(&base, &work, &["for-each-ref"]).stdout).unwrap(),
        refs_before
    );
    assert_eq!(
        std::fs::read_to_string(work.join(doc)).unwrap(),
        "uncommitted\n"
    );
    let _ = std::fs::remove_dir_all(&base);
}

/// FTR-004 R-6: `kanbanr doctor`, run from the project folder, checks each spec's repository doc
/// link at the item's position: absent on the item's branch is an error naming the position, even
/// when main has it; present on the branch is no error, even when main lacks it.
#[test]
fn doctor_checks_repository_links_at_the_items_position() {
    let (base, work, code) = doc_at_scratch("doctor-repo-links");
    let ok = |o: Output| {
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        String::from_utf8(o.stdout).unwrap()
    };
    let spec = base.join("spec.md");
    std::fs::write(
        &spec,
        "# Read docs\n\nSee [the guide](docs/guide/new.md) and [the overview](docs/overview.md).\n",
    )
    .unwrap();
    ok(run_in(
        &base,
        &work,
        &[
            "feature",
            "edit",
            &code,
            "--spec-file",
            spec.to_str().unwrap(),
        ],
    ));
    let branch = format!("feat/{code}-read-docs");
    // On the branch, the overview is gone and the new guide is not there yet.
    ok(git_in(
        &base,
        &work,
        &["checkout", "-q", "-b", &branch, "main"],
    ));
    ok(git_in(&base, &work, &["rm", "-q", "docs/overview.md"]));
    ok(git_in(
        &base,
        &work,
        &["commit", "-q", "--no-verify", "-m", "[no-ref] drop"],
    ));
    ok(git_in(&base, &work, &["checkout", "-q", "main"]));
    let doctor = |base: &Path, work: &Path| {
        String::from_utf8(run_in(base, work, &["doctor"]).stdout).unwrap()
    };
    let out = doctor(&base, &work);
    for path in ["docs/guide/new.md", "docs/overview.md"] {
        assert!(
            out.contains(&format!(
                "links {path}, which is not in the code repository at {code} · {branch} @ "
            )),
            "{path} is judged at the item's branch: {out}"
        );
    }
    // The branch gains both: no error, though main still lacks the guide.
    ok(git_in(&base, &work, &["checkout", "-q", &branch]));
    std::fs::create_dir_all(work.join("docs/guide")).unwrap();
    std::fs::write(work.join("docs/guide/new.md"), "# New\n").unwrap();
    std::fs::write(work.join("docs/overview.md"), "# Overview\n").unwrap();
    ok(git_in(&base, &work, &["add", "docs"]));
    ok(git_in(
        &base,
        &work,
        &["commit", "-q", "--no-verify", "-m", "[no-ref] add"],
    ));
    ok(git_in(&base, &work, &["checkout", "-q", "main"]));
    let out = doctor(&base, &work);
    assert!(
        !out.contains("which is not in the code repository"),
        "both are on the item's branch: {out}"
    );
    let _ = std::fs::remove_dir_all(&base);
}

// ---- FTR-049: the person's planning decisions, carried out by the CLI ----------------------

/// A board with sprints and releases on, FEAT-001 and FEAT-002, the sprint SP-001 and the release
/// v1.0.0, everything committed. Returns the fixture and its board's data folder.
fn planning_fixture(name: &str) -> (JsonFixture, PathBuf) {
    let fx = JsonFixture::new(name);
    fx.run(&[
        "config",
        "cadence",
        "--releases",
        "on",
        "--git-model",
        "off",
    ]);
    fx.run(&["config", "cadence", "--sprints", "on"]);
    fx.run(&["release", "add", "v1.0.0"]);
    fx.run(&["sprint", "add", "--start", "2026-11-16"]);
    fx.run(&[
        "feature",
        "add",
        "--title",
        "Cart sharing",
        "--milestone",
        "MS-001",
    ]);
    let where_json = fx.json(&["--json", "where"]);
    let board = PathBuf::from(where_json["data_dir"].as_str().unwrap());
    // The board is the test's own (L-41).
    assert!(
        board
            .canonicalize()
            .unwrap()
            .starts_with(std::env::temp_dir().canonicalize().unwrap()),
        "{}",
        board.display()
    );
    (fx, board)
}

/// The person's planning decision, recorded as the monitor records it: through core's one write
/// path from the monitor, which commits it.
fn record_planning(board: &Path, action: &str, target: &str, items: &[&str]) -> String {
    let store = kanbanr_core::store::Store::new(board);
    let applied = kanbanr_core::write::apply_as(
        &store,
        board,
        kanbanr_core::git::PushPolicy::Off,
        "POST",
        "/projects/shop/planning",
        Some(&serde_json::json!({
            "action": action, "target": target, "items": items, "by": "A",
        })),
        None,
        &kanbanr_core::eventing::NullSender,
        &kanbanr_core::agentscope::ProcessScope::Unscoped,
        kanbanr_core::Origin::Monitor,
    )
    .unwrap_or_else(|e| panic!("record the decision: {e:?}"));
    let d: serde_json::Value = serde_json::from_str(&applied.body).unwrap();
    d["id"].as_str().unwrap().to_string()
}

/// The CLI run by Claude (`CLAUDECODE` set) or by the person (`CLAUDECODE` unset).
fn planning_exec(fx: &JsonFixture, claude: bool, args: &[&str]) -> Output {
    let mut c = Command::new(cli());
    c.args(args)
        .current_dir(&fx.work)
        .env("HOME", &fx.home)
        .env_remove("CLAUDE_CONFIG_DIR")
        .env_remove("KANBANR_DATA_DIR")
        .env_remove("KANBANR_PROJECT")
        .stdin(std::process::Stdio::null());
    if claude {
        c.env("CLAUDECODE", "1");
    } else {
        c.env_remove("CLAUDECODE");
    }
    c.output().expect("run kanbanr CLI")
}

fn board_git(board: &Path, args: &[&str]) -> String {
    let o = Command::new("git")
        .args(args)
        .current_dir(board)
        .output()
        .expect("run git");
    assert!(o.status.success(), "git {args:?}");
    String::from_utf8_lossy(&o.stdout).trim().to_string()
}

fn outcome_of(fx: &JsonFixture, id: &str) -> serde_json::Value {
    let v = fx.json(&["--json", "planning", "show", id]);
    v["outcome"].clone()
}

/// FTR-049 R-3: `kanbanr board` names the planning decisions waiting for Claude, with what each
/// plans, when one is pending, and says nothing of them when none is.
#[test]
fn board_lists_pending_planning_decisions() {
    let (fx, board) = planning_fixture("ftr049-board");
    let said = fx.run(&["board"]);
    assert!(!said.contains("Planning decisions waiting"), "{said}");

    let id = record_planning(&board, "into-sprint", "SP-001", &["FEAT-001", "FEAT-002"]);
    assert_eq!(id, "PD-1");
    let said = fx.run(&["board"]);
    assert!(
        said.contains(
            "Planning decisions waiting for the agent: PD-1 (into SP-001: FEAT-001, FEAT-002). \
             Check each with `kanbanr planning check`, then carry it out or decline it."
        ),
        "{said}"
    );
    let listed = fx.run(&["planning", "list", "--state", "pending"]);
    assert!(
        listed.contains("PD-1 pending: into-sprint SP-001 FEAT-001, FEAT-002 (by A, "),
        "{listed}"
    );
    assert!(listed.contains(", monitor)"), "{listed}");
    let checked = fx.run(&["planning", "check", "PD-1"]);
    assert!(
        checked
            .contains("carry it out: kanbanr sprint plan SP-001 FEAT-001 FEAT-002 --decision PD-1"),
        "{checked}"
    );

    // Declined, it waits no more.
    let o = planning_exec(
        &fx,
        true,
        &[
            "planning",
            "decline",
            "PD-1",
            "--reason",
            "superseded",
            "--nearest",
            "into-release:v1.0.0",
        ],
    );
    assert!(o.status.success(), "{o:?}");
    let said = fx.run(&["board"]);
    assert!(!said.contains("Planning decisions waiting"), "{said}");
    let out = outcome_of(&fx, "PD-1");
    assert_eq!(out["outcome"], "declined", "{out}");
    assert_eq!(out["by"], "Claude", "{out}");
    assert_eq!(out["origin"], "conversation", "{out}");
    assert_eq!(out["nearest"]["target"], "v1.0.0", "{out}");
    let listed = fx.run(&["planning", "list", "--state", "declined"]);
    assert!(listed.contains("PD-1 declined: "), "{listed}");
}

/// FTR-049 R-4: Claude carries out the person's decision with `sprint plan … --decision PD-n`: the
/// plan change and the outcome land in one commit, and the outcome says it was Claude's.
#[test]
fn sprint_plan_with_a_decision_carries_it_out() {
    let (fx, board) = planning_fixture("ftr049-carry");
    let id = record_planning(&board, "into-sprint", "SP-001", &["FEAT-001"]);
    let before = board_git(&board, &["rev-list", "--count", "HEAD"]);
    let o = planning_exec(
        &fx,
        true,
        &["sprint", "plan", "SP-001", "FEAT-001", "--decision", &id],
    );
    assert!(o.status.success(), "{o:?}");
    let said = String::from_utf8_lossy(&o.stdout);
    assert!(said.contains("carrying out PD-1"), "{said}");
    let after = board_git(&board, &["rev-list", "--count", "HEAD"]);
    assert_eq!(
        after.parse::<u32>().unwrap(),
        before.parse::<u32>().unwrap() + 1,
        "one commit"
    );
    let files = board_git(&board, &["show", "--name-only", "--format=", "HEAD"]);
    assert!(files.contains("planning/PD-1.outcome.yaml"), "{files}");
    assert!(files.contains("FEAT-001"), "{files}");
    let shown = fx.json(&["--json", "feature", "show", "FEAT-001"]);
    assert_eq!(shown["sprint"], "SP-001", "{shown}");
    let out = outcome_of(&fx, &id);
    assert_eq!(out["outcome"], "carried", "{out}");
    assert_eq!(out["by"], "Claude", "{out}");
    assert_eq!(out["origin"], "conversation", "{out}");
    // Carried out, it can't be carried out again.
    let again = planning_exec(
        &fx,
        true,
        &["sprint", "plan", "SP-001", "FEAT-001", "--decision", &id],
    );
    assert!(!again.status.success(), "{again:?}");
    assert!(
        String::from_utf8_lossy(&again.stderr).contains("PD-1 was already carried out"),
        "{again:?}"
    );
}

/// FTR-049 R-4: a plan command that does not match the decision it names (another target, other
/// items) is refused, and nothing is written.
#[test]
fn a_plan_command_that_does_not_match_its_decision_is_refused() {
    let (fx, board) = planning_fixture("ftr049-mismatch");
    let id = record_planning(&board, "into-sprint", "SP-001", &["FEAT-001"]);
    let head = board_git(&board, &["rev-parse", "HEAD"]);
    let o = planning_exec(
        &fx,
        true,
        &["release", "plan", "v1.0.0", "FEAT-001", "--decision", &id],
    );
    assert!(!o.status.success(), "{o:?}");
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(
        err.contains("PD-1 plans FEAT-001 into SP-001, not into v1.0.0"),
        "{err}"
    );
    let o = planning_exec(
        &fx,
        true,
        &["sprint", "plan", "SP-001", "FEAT-002", "--decision", &id],
    );
    assert!(!o.status.success(), "{o:?}");
    assert!(
        String::from_utf8_lossy(&o.stderr).contains("PD-1 names FEAT-001, not FEAT-002"),
        "{o:?}"
    );
    assert_eq!(board_git(&board, &["rev-parse", "HEAD"]), head);
    assert_eq!(board_git(&board, &["status", "--porcelain"]), "");
    let v = fx.json(&["--json", "planning", "show", &id]);
    assert_eq!(v["state"], "pending", "{v}");
    let shown = fx.json(&["--json", "feature", "show", "FEAT-001"]);
    assert!(
        shown["release"].is_null() || shown["release"] == "",
        "{shown}"
    );
}

/// FTR-049 R-9: the person may carry out their own decision in a terminal: with no `CLAUDECODE`
/// set, the outcome's `by` is the board's identity and its origin `terminal`.
#[test]
fn the_person_may_carry_out_their_own_planning_decision() {
    let (fx, board) = planning_fixture("ftr049-person");
    let id = record_planning(&board, "into-release", "v1.0.0", &["FEAT-001"]);
    let o = planning_exec(
        &fx,
        false,
        &["release", "plan", "v1.0.0", "FEAT-001", "--decision", &id],
    );
    assert!(o.status.success(), "{o:?}");
    let out = outcome_of(&fx, &id);
    assert_eq!(out["outcome"], "carried", "{out}");
    assert_eq!(out["by"], "A", "{out}");
    assert_eq!(out["origin"], "terminal", "{out}");
    let shown = fx.json(&["--json", "feature", "show", "FEAT-001"]);
    assert_eq!(shown["release"], "v1.0.0", "{shown}");
}

/// FTR-060 R-7: `todo from-design` reads the item's Design task list; a dry run prints each task
/// as new, changed or unchanged and writes nothing; `--apply` adds and edits them in one commit;
/// no task's state changes; a board task the Design does not name is listed, never deleted.
#[test]
fn todo_from_design_mirrors_the_design_and_changes_no_state() {
    let run = task_board("from-design");
    let data = std::env::temp_dir()
        .join(format!("kanbanr-from-design-{}", std::process::id()))
        .join("data");
    assert!(
        // path-compare: ok, the L-41 guard: the scratch folder is built from the same unresolved temp_dir()
        data.starts_with(std::env::temp_dir()),
        "the test's own board"
    );
    let spec = "# Cart\n\n## Design\n\n### Implementation tasks\n\
- **T1** `api/src/a.rs`: the model\n\
- **T2** the store. Depends on T1. Writes: `api/src/store.rs`. [sonnet, 2 h]\n\
- **T3** the docs. Writes: `docs/guide/`. [haiku, 1 h]\n\n\
### Affects docs\n- none\n";
    run(&[
        "feature",
        "add",
        "--title",
        "Cart",
        "--milestone",
        "MS-1",
        "--spec",
        spec,
    ]);
    run(&["todo", "add", "FEAT-001", "--description", "build"]);
    run(&[
        "task",
        "add",
        "FEAT-001",
        "TL-001",
        "--text",
        "`api/src/a.rs`: the model",
        "--writes",
        "api/src/a.rs",
    ]);
    run(&["task", "add", "FEAT-001", "TL-001", "--text", "store, old"]);
    run(&[
        "task", "add", "FEAT-001", "TL-001", "--key", "T9", "--text", "kept",
    ]);
    run(&["task", "state", "FEAT-001", "TL-001", "T1", "Completed"]);
    let commits = || {
        let o = Command::new("git")
            .args(["rev-list", "--count", "HEAD"])
            .current_dir(&data)
            .output()
            .unwrap();
        String::from_utf8_lossy(&o.stdout).trim().to_string()
    };
    let before_tasks = exported_tasks(&run, "FEAT-001");
    let before = commits();

    // The dry run names each task and writes nothing.
    let out = run(&["todo", "from-design", "FEAT-001"]);
    let line = |k: &str| {
        out.lines()
            .find(|l| l.trim_start().starts_with(&format!("{k} ")))
            .unwrap_or_else(|| panic!("no {k} line: {out}"))
            .to_string()
    };
    assert!(out.starts_with("FEAT-001/TL-001:"), "{out}");
    assert!(line("T1").contains("unchanged"), "{out}");
    assert!(
        line("T2").contains("changed: text, depends_on, writes, estimate_h"),
        "{out}"
    );
    assert!(line("T3").contains("new"), "{out}");
    assert!(line("T9").contains("not in the Design; kept"), "{out}");
    assert!(out.contains("dry run: 2 change(s)"), "{out}");
    assert_eq!(commits(), before, "a dry run writes nothing");
    assert_eq!(exported_tasks(&run, "FEAT-001"), before_tasks);

    // --apply: one commit; T2 edited, T3 added, T9 kept; no state changed.
    let out = run(&["todo", "from-design", "FEAT-001", "--apply"]);
    assert!(
        out.contains("applied 2 change(s) to FEAT-001/TL-001 in one commit"),
        "{out}"
    );
    let n: u32 = commits().parse().unwrap();
    assert_eq!(n, before.parse::<u32>().unwrap() + 1, "one commit");
    let tasks = exported_tasks(&run, "FEAT-001");
    let by = |k: &str| tasks.iter().find(|t| t["key"] == k).unwrap().clone();
    assert_eq!(by("T1")["state"], "Completed");
    assert_eq!(by("T2")["state"], "NotStarted");
    assert_eq!(
        by("T2")["text"],
        "the store. Depends on T1. Writes: `api/src/store.rs`. [sonnet, 2 h]"
    );
    assert_eq!(by("T2")["depends_on"], serde_json::json!(["T1"]));
    assert_eq!(by("T2")["writes"], serde_json::json!(["api/src/store.rs"]));
    assert_eq!(by("T2")["estimate_h"], serde_json::json!(2.0));
    assert_eq!(by("T3")["writes"], serde_json::json!(["docs/guide/"]));
    assert_eq!(by("T3")["estimate_h"], serde_json::json!(1.0));
    assert_eq!(by("T3")["state"], "NotStarted");
    assert_eq!(by("T9")["text"], "kept");

    // Mirrored: a second run has nothing to change.
    let out = run(&["todo", "from-design", "FEAT-001", "--apply"]);
    assert!(out.contains("nothing to change"), "{out}");
    assert_eq!(commits(), n.to_string());
}

/// `run_in` with more of the environment: what a test says about where katalogr is (FTR-016).
fn run_in_with(
    base: &std::path::Path,
    work: &std::path::Path,
    args: &[&str],
    env: &[(&str, &std::ffi::OsStr)],
) -> Output {
    let mut c = Command::new(cli());
    c.args(args)
        .current_dir(work)
        .env("HOME", base.join("home"))
        .env_remove("CLAUDE_CONFIG_DIR")
        .env_remove("KANBANR_DATA_DIR")
        .env_remove("KANBANR_PROJECT")
        .env_remove("KANBANR_PROCESSES_DIR")
        .env_remove("CLAUDECODE")
        .stdin(std::process::Stdio::null());
    for (k, v) in env {
        c.env(k, v);
    }
    c.output().expect("run kanbanr CLI")
}

/// FTR-016 R-7: with a `katalogr` on the machine, the cut that tags saves its snapshot in the
/// same board commit as the release record, and the promote output names the folder and the repos
/// to check before the board is pushed.
#[cfg(unix)]
#[test]
fn a_cut_with_a_stub_katalogr_saves_the_snapshot_and_names_its_repos() {
    use std::os::unix::fs::PermissionsExt;
    let (base, work) = release_scratch("katalogr-stub");
    let ok = |o: Output| {
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        o
    };
    let stub_dir = base.join("stub");
    std::fs::create_dir_all(&stub_dir).unwrap();
    let bin = stub_dir.join("katalogr");
    std::fs::write(
        &bin,
        r##"#!/bin/sh
out=''
at=''
while [ $# -gt 0 ]; do
  case "$1" in
    --out) out="$2"; shift;;
    --at) at="$2"; shift;;
  esac
  shift
done
mkdir -p "$out"
cat > "$out/index.json" <<EOF
{"schema":1,"positions":[{"repo":"shop","commit":"$at","dirty":null}],"repos":["shop","lib"],"blocks":[{"doc":"views.md","line":3,"source":"structure","view_id":"v1-aaaa"},{"doc":"views.md","line":9,"source":"cycles","view_id":"v1-bbbb"}]}
EOF
echo "# structure" > "$out/v1-aaaa.md"
echo "# cycles" > "$out/v1-bbbb.md"
"##,
    )
    .unwrap();
    std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
    let env: [(&str, &std::ffi::OsStr); 1] = [("KANBANR_KATALOGR_BIN", bin.as_os_str())];
    let board = std::path::PathBuf::from(
        String::from_utf8(ok(run_in(&base, &work, &["where"])).stdout)
            .unwrap()
            .trim(),
    );
    assert!(
        std::fs::canonicalize(&board)
            .unwrap()
            .starts_with(std::fs::canonicalize(&base).unwrap()),
        "the scratch board must be the test's own, not {}",
        board.display()
    );
    ok(run_in_with(
        &base,
        &work,
        &["release", "promote", "v1.0.0"],
        &env,
    ));
    commit_on(&base, &work, "release/v1.0.0", "fixed on the release\n");
    ok(run_in_with(
        &base,
        &work,
        &["release", "promote", "v1.0.0", "staging"],
        &env,
    ));
    let o = ok(run_in_with(
        &base,
        &work,
        &["release", "promote", "v1.0.0", "production"],
        &env,
    ));
    let said = String::from_utf8_lossy(&o.stdout).to_string();
    assert!(
        said.contains(
            "system views: 2 block(s), 2 view(s) saved in docs/releases/v1.0.0/views — repos named: shop, lib (check before pushing the board)"
        ),
        "{said}"
    );
    let line = said.find("system views:").unwrap();
    let next = said.find("next:");
    assert!(next.is_none_or(|n| line < n), "before `next:`: {said}");
    let r = release_json(&base, &work, "v1.0.0");
    assert_eq!(r["snapshot"]["state"], "saved", "{r}");
    assert_eq!(r["snapshot"]["at"], r["tag_commit"], "{r}");
    assert_eq!(r["snapshot"]["repos"], serde_json::json!(["shop", "lib"]));
    // One board commit holds the record, the snapshot's files and the release notes.
    let changed = Command::new("git")
        .args(["show", "--name-only", "--format=", "HEAD"])
        .current_dir(&board)
        .output()
        .unwrap();
    let changed = String::from_utf8_lossy(&changed.stdout).to_string();
    for needle in [
        "releases.yaml",
        "docs/releases/v1.0.0/views/index.json",
        "docs/releases/v1.0.0/views/v1-aaaa.md",
        "docs/releases/v1.0.0.md",
    ] {
        assert!(changed.contains(needle), "{needle} not in {changed}");
    }
    let notes = ok(run_in(&base, &work, &["doc", "show", "releases/v1.0.0.md"]));
    assert!(
        String::from_utf8_lossy(&notes.stdout).contains("## System views"),
        "{}",
        String::from_utf8_lossy(&notes.stdout)
    );
    let _ = std::fs::remove_dir_all(&base);
}

/// FTR-016 R-8: with no katalogr the cut still ships; the CLI says why there are no system views
/// and exits 0, and the plan warned of it beforehand.
#[test]
fn a_cut_without_katalogr_ships_with_a_warning() {
    let (base, work) = release_scratch("katalogr-none");
    let ok = |o: Output| {
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        o
    };
    let none = std::ffi::OsString::from("kanbanr-test-no-such-katalogr");
    let env: [(&str, &std::ffi::OsStr); 1] = [("KANBANR_KATALOGR_BIN", none.as_os_str())];
    ok(run_in_with(
        &base,
        &work,
        &["release", "promote", "v1.0.0"],
        &env,
    ));
    commit_on(&base, &work, "release/v1.0.0", "fixed on the release\n");
    ok(run_in_with(
        &base,
        &work,
        &["release", "promote", "v1.0.0", "staging"],
        &env,
    ));
    let plan = ok(run_in_with(
        &base,
        &work,
        &["release", "promote", "v1.0.0", "production", "--plan"],
        &env,
    ));
    let plan = String::from_utf8_lossy(&plan.stdout).to_string();
    assert!(
        plan.contains("katalogr is not installed: no system views are saved"),
        "{plan}"
    );
    let o = ok(run_in_with(
        &base,
        &work,
        &["release", "promote", "v1.0.0", "production"],
        &env,
    ));
    let said = String::from_utf8_lossy(&o.stdout).to_string();
    assert!(
        said.contains("no system views saved: katalogr is not installed"),
        "{said}"
    );
    let r = release_json(&base, &work, "v1.0.0");
    assert_eq!(r["state"], "shipped");
    assert_eq!(r["snapshot"]["state"], "skipped", "{r}");
    let _ = std::fs::remove_dir_all(&base);
}

/// A PATH with no `katalogr` on it: the folders of the real PATH that hold none, plus, for a folder
/// that does hold one, a private folder with symlinks to the `git` and `sh` found there.
#[cfg(unix)]
fn path_without_katalogr(base: &Path) -> std::ffi::OsString {
    let private = base.join("path-without-katalogr");
    std::fs::create_dir_all(&private).unwrap();
    let mut kept: Vec<PathBuf> = vec![private.clone()];
    for dir in std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()) {
        if !dir.is_dir() {
            continue;
        }
        if !dir.join("katalogr").exists() {
            kept.push(dir);
            continue;
        }
        for tool in ["git", "sh"] {
            let (from, to) = (dir.join(tool), private.join(tool));
            if from.exists() && !to.exists() {
                std::os::unix::fs::symlink(&from, &to).unwrap();
            }
        }
    }
    std::env::join_paths(kept).unwrap()
}

/// FTR-016 R-10: with no katalogr on PATH and its address at a closed port, a doc holding a query
/// block is written, `doctor` and `katalogr status` answer in plain sentences with exit 0, and the
/// cut ships and says why it saved no system views.
#[cfg(unix)]
#[test]
fn kanbanr_works_with_no_katalogr_anywhere() {
    let (base, work) = release_scratch("katalogr-nowhere");
    let ok = |o: Output| {
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        o
    };
    let path = path_without_katalogr(&base);
    let url = std::ffi::OsString::from(kanbanr_core::katalogr::fake::closed_port_url());
    let env: [(&str, &std::ffi::OsStr); 2] = [
        ("PATH", path.as_os_str()),
        ("KANBANR_KATALOGR_URL", url.as_os_str()),
    ];
    // The board is the test's own, before the first write.
    let board = ok(run_in_with(&base, &work, &["where"], &env));
    let board = PathBuf::from(String::from_utf8(board.stdout).unwrap().trim());
    assert!(
        std::fs::canonicalize(&board)
            .unwrap()
            .starts_with(std::fs::canonicalize(&base).unwrap()),
        "the scratch board must be the test's own, not {}",
        board.display()
    );
    assert!(
        std::env::split_paths(&path).all(|d| !d.join("katalogr").exists()),
        "katalogr is still on PATH"
    );

    let wrote = ok(run_in_with(
        &base,
        &work,
        &[
            "doc",
            "add",
            "design/views.md",
            "--content",
            "# Views\n\n```katalogr-query\nstructure --level file\n```\n",
        ],
        &env,
    ));
    assert!(
        !String::from_utf8_lossy(&wrote.stderr).contains("query block:"),
        "a good block is not warned about: {}",
        String::from_utf8_lossy(&wrote.stderr)
    );
    let shown = ok(run_in_with(
        &base,
        &work,
        &["doc", "show", "design/views.md"],
        &env,
    ));
    assert!(String::from_utf8_lossy(&shown.stdout).contains("structure --level file"));

    let doctor = ok(run_in_with(&base, &work, &["doctor"], &env));
    let doctor = String::from_utf8_lossy(&doctor.stdout).to_string();
    assert!(
        !doctor.contains("katalogr-query") && !doctor.contains("query block:"),
        "a good block is no doctor finding: {doctor}"
    );

    let status = ok(run_in_with(&base, &work, &["katalogr", "status"], &env));
    let status = String::from_utf8_lossy(&status.stdout).to_string();
    assert!(
        status.contains(&format!(
            "katalogr is not running at {}",
            // path-compare: ok, the product prints the path it was given, from the same unresolved root
            url.to_string_lossy()
        )),
        "{status}"
    );

    ok(run_in_with(
        &base,
        &work,
        &["release", "promote", "v1.0.0"],
        &env,
    ));
    commit_on(&base, &work, "release/v1.0.0", "fixed on the release\n");
    ok(run_in_with(
        &base,
        &work,
        &["release", "promote", "v1.0.0", "staging"],
        &env,
    ));
    let o = ok(run_in_with(
        &base,
        &work,
        &["release", "promote", "v1.0.0", "production"],
        &env,
    ));
    let said = String::from_utf8_lossy(&o.stdout).to_string();
    assert!(
        said.contains("no system views saved: katalogr is not installed"),
        "{said}"
    );
    let r = release_json(&base, &work, "v1.0.0");
    assert_eq!(r["state"], "shipped", "{r}");
    assert_eq!(r["snapshot"]["state"], "skipped", "{r}");
    let _ = std::fs::remove_dir_all(&base);
}

/// A scratch board with one item that is defined and not yet approved, set to conversation mode
/// from the terminal (FTR-035).
fn conversation_board(tag: &str) -> (std::path::PathBuf, std::path::PathBuf) {
    let (base, work) = delegation_board(tag);
    assert!(
        std::fs::canonicalize(&base)
            .unwrap()
            .starts_with(std::fs::canonicalize(std::env::temp_dir()).unwrap()),
        "the board is not the test's own"
    );
    let ok = |o: Output| {
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    };
    ok(run_in(
        &base,
        &work,
        &["feature", "add", "--title", "Cap", "--milestone", "MS-001"],
    ));
    let def = base.join("def2.yaml");
    std::fs::write(&def, "statement: Cap the cart\n").unwrap();
    ok(run_in(
        &base,
        &work,
        &[
            "feature",
            "define",
            "FEAT-002",
            "--file",
            def.to_str().unwrap(),
        ],
    ));
    ok(run_in(&base, &work, &["decisions", "mode", "conversation"]));
    (base, work)
}

/// Run `kanbanr decisions heard` as Claude Code's hook would: the payload on stdin, the project
/// folder in `CLAUDE_PROJECT_DIR`.
fn run_heard_hook(base: &std::path::Path, work: &std::path::Path, payload: &str) -> Output {
    run_decisions_hook(base, work, "heard", payload)
}

/// Run `kanbanr decisions <hook>` (`heard` or `asked`) as Claude Code would.
fn run_decisions_hook(
    base: &std::path::Path,
    work: &std::path::Path,
    hook: &str,
    payload: &str,
) -> Output {
    use std::io::Write;
    let mut child = Command::new(cli())
        .args(["decisions", hook])
        .current_dir(work)
        .env("HOME", base.join("home"))
        .env_remove("CLAUDE_CONFIG_DIR")
        .env_remove("KANBANR_DATA_DIR")
        .env_remove("KANBANR_PROJECT")
        .env("CLAUDE_PROJECT_DIR", work)
        .env("CLAUDECODE", "1")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .expect("spawn kanbanr");
    child
        .stdin
        .take()
        .unwrap()
        .write_all(payload.as_bytes())
        .unwrap();
    child.wait_with_output().expect("run kanbanr hook")
}

/// The recorded fixture, with the board's project, the item's code and its revision written in.
fn ask_user_question_payload(project: &str, code: &str, rev: &str, answer: &str) -> String {
    let fixture = include_str!("fixtures/ask_user_question.json")
        .replace("example-project", project)
        .replace("FTR-1", code)
        .replace("0000000000000000", rev)
        .replace("rev 00000000", &format!("rev {}", &rev[..8]));
    // The answer is the last "Approve" value of the file: the one under `answers`.
    let at = fixture.rfind("\": \"Approve\"").expect("the answer");
    format!(
        "{}\": \"{answer}\"{}",
        &fixture[..at],
        &fixture[at + "\": \"Approve\"".len()..]
    )
}

/// The PreToolUse payload Claude Code sends for the same call as the PostToolUse `payload`
/// (probed 26 Nov 2026): the same `tool_use_id`, and the agent's input, here with no answers.
fn pre_payload_of(payload: &str) -> serde_json::Value {
    let mut v: serde_json::Value = serde_json::from_str(payload).unwrap();
    let questions = v["tool_input"]["questions"].clone();
    v["hook_event_name"] = serde_json::json!("PreToolUse");
    v["tool_input"] = serde_json::json!({"questions": questions});
    if let Some(m) = v.as_object_mut() {
        m.remove("tool_response");
    }
    v
}

/// Run the question hook (`decisions asked`) on the call `payload` answers, as Claude Code does
/// before it shows the question, then hand `payload` back for the answer hook (DEF-126).
fn asked_first(base: &std::path::Path, work: &std::path::Path, payload: &str) -> String {
    let o = run_decisions_hook(base, work, "asked", &pre_payload_of(payload).to_string());
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    assert!(
        o.stdout.is_empty(),
        "{}",
        String::from_utf8_lossy(&o.stdout)
    );
    payload.to_string()
}

/// FTR-035 R-1, R-2: the hook makes a pass from the person's approving answer; the verdict with
/// `--pass` records `origin: conversation` and what was heard, uses the pass once, and a
/// declined answer makes none.
#[test]
fn decisions_heard_makes_a_pass_and_the_verdict_uses_it_once() {
    let (base, work) = conversation_board("ftr035-heard");
    let q = run_in(
        &base,
        &work,
        &["decisions", "question", "approve", "FEAT-002", "--json"],
    );
    assert!(q.status.success(), "{}", String::from_utf8_lossy(&q.stderr));
    let q: serde_json::Value = serde_json::from_slice(&q.stdout).unwrap();
    let rev = q["rev"].as_str().unwrap().to_string();

    // Not yet: nothing is written, and Claude is told so.
    let declined = run_heard_hook(
        &base,
        &work,
        &asked_first(
            &base,
            &work,
            &ask_user_question_payload("shop", "FEAT-002", &rev, "Not yet"),
        ),
    );
    assert!(declined.status.success());
    let said = String::from_utf8_lossy(&declined.stdout).to_string();
    assert!(said.contains("nothing is recorded"), "{said}");
    let data = run_in(&base, &work, &["where"]);
    let data = std::path::PathBuf::from(String::from_utf8_lossy(&data.stdout).trim());
    let passes = data.join(".git/kanbanr/passes");
    assert_eq!(pass_files(&passes), 0, "a declined answer wrote a pass");

    let heard = run_heard_hook(
        &base,
        &work,
        &asked_first(
            &base,
            &work,
            &ask_user_question_payload("shop", "FEAT-002", &rev, "Approve"),
        ),
    );
    assert!(heard.status.success());
    let out: serde_json::Value = serde_json::from_slice(&heard.stdout).unwrap();
    let context = out["hookSpecificOutput"]["additionalContext"]
        .as_str()
        .unwrap()
        .to_string();
    let pass = context
        .split("--pass ")
        .nth(1)
        .and_then(|s| {
            s.split(|c: char| !(c.is_ascii_alphanumeric() || c == '-'))
                .next()
        })
        .unwrap_or_default()
        .to_string();
    assert!(pass.starts_with("P-"), "{context}");

    let record = |p: &str| {
        in_session(
            &base,
            &work,
            &["approve", "FEAT-002", "--rev", &rev, "--pass", p],
        )
    };
    let done = record(&pass);
    assert!(
        done.status.success(),
        "{}",
        String::from_utf8_lossy(&done.stderr)
    );
    let said = String::from_utf8_lossy(&done.stdout).to_string();
    assert!(said.contains(&pass), "{said}");
    let shown = run_in(&base, &work, &["feature", "show", "FEAT-002", "--json"]);
    let v: serde_json::Value = serde_json::from_slice(&shown.stdout).unwrap();
    let approval = &v["definition"]["approval"];
    assert_eq!(approval["origin"], "conversation", "{v}");
    assert_eq!(approval["heard"]["answer"], "Approve");
    assert_eq!(approval["heard"]["pass"], pass.as_str());
    let text = run_in(&base, &work, &["feature", "show", "FEAT-002"]);
    let text = String::from_utf8_lossy(&text.stdout).to_string();
    assert!(text.contains("via the conversation, answering"), "{text}");
    let log = git_in(&base, &data, &["log", "-1", "--format=%B"]);
    let log = String::from_utf8_lossy(&log.stdout).to_string();
    assert!(log.contains("Kanbanr-Pass: "), "{log}");

    let again = record(&pass);
    assert!(!again.status.success(), "a pass is used once");
    let why = String::from_utf8_lossy(&again.stderr).to_string();
    assert!(why.contains("unknown, already used or expired"), "{why}");
}

/// DEF-110 R-1: one payload that approves one tagged question and declines another makes the
/// pass for the first and reports the second as it is reported alone.
#[test]
fn decisions_heard_reports_a_declined_question_beside_an_approved_one() {
    let (base, work) = conversation_board("def110-mixed");
    let q = run_in(
        &base,
        &work,
        &["decisions", "question", "approve", "FEAT-002", "--json"],
    );
    assert!(q.status.success(), "{}", String::from_utf8_lossy(&q.stderr));
    let q: serde_json::Value = serde_json::from_slice(&q.stdout).unwrap();
    let rev = q["rev"].as_str().unwrap().to_string();

    // The approved question for FEAT-002, plus a second one for FEAT-001 answered "Not yet".
    let mut payload: serde_json::Value = serde_json::from_str(&ask_user_question_payload(
        "shop", "FEAT-002", &rev, "Approve",
    ))
    .unwrap();
    let first = payload["tool_response"]["questions"][0].clone();
    let first_text = first["question"].as_str().unwrap().to_string();
    let second_text = first_text.replace("FEAT-002", "FEAT-001");
    assert_ne!(first_text, second_text);
    let mut second = first.clone();
    second["question"] = serde_json::json!(second_text);
    for part in ["tool_input", "tool_response"] {
        payload[part]["questions"]
            .as_array_mut()
            .unwrap()
            .push(second.clone());
    }
    payload["tool_response"]["answers"][second_text.as_str()] = serde_json::json!("Not yet");

    let heard = run_heard_hook(
        &base,
        &work,
        &asked_first(&base, &work, &payload.to_string()),
    );
    assert!(heard.status.success());
    let out: serde_json::Value = serde_json::from_slice(&heard.stdout).unwrap();
    let context = out["hookSpecificOutput"]["additionalContext"]
        .as_str()
        .unwrap()
        .to_string();
    let lines: Vec<&str> = context.lines().collect();
    assert_eq!(lines.len(), 2, "{context}");
    assert!(
        lines[0].contains("--pass P-") && lines[0].contains("FEAT-002"),
        "{context}"
    );
    assert!(
        lines[1].contains("did not choose Approve for FEAT-001")
            && lines[1].contains("nothing is recorded, nothing is pending"),
        "{context}"
    );
    let data = run_in(&base, &work, &["where"]);
    let data = std::path::PathBuf::from(String::from_utf8_lossy(&data.stdout).trim());
    let made = pass_files(&data.join(".git/kanbanr/passes"));
    assert_eq!(made, 1, "exactly one pass file");
}

/// DEF-126 R-3: when the hook makes no pass for a tagged question it says why, in one line (here:
/// kanbanr did not see it before it was shown, or its marker was used already); an untagged
/// question stays silent.
#[test]
fn decisions_heard_says_why_no_pass_was_made_for_a_tagged_question() {
    let (base, work) = conversation_board("def126-quiet");
    let q = run_in(
        &base,
        &work,
        &["decisions", "question", "approve", "FEAT-002", "--json"],
    );
    assert!(q.status.success(), "{}", String::from_utf8_lossy(&q.stderr));
    let q: serde_json::Value = serde_json::from_slice(&q.stdout).unwrap();
    let rev = q["rev"].as_str().unwrap().to_string();
    // The payload as Claude Code sends it: the person's answer in tool_input too.
    let mut sent: serde_json::Value = serde_json::from_str(&ask_user_question_payload(
        "shop", "FEAT-002", &rev, "Approve",
    ))
    .unwrap();
    sent["tool_input"]["answers"] = sent["tool_response"]["answers"].clone();
    let sent = sent.to_string();
    let context = |o: &Output| -> String {
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        let out: serde_json::Value = serde_json::from_slice(&o.stdout)
            .unwrap_or_else(|_| panic!("no answer: {}", String::from_utf8_lossy(&o.stdout)));
        out["hookSpecificOutput"]["additionalContext"]
            .as_str()
            .unwrap()
            .to_string()
    };

    // kanbanr did not see the question before it was shown (no marker): no pass, and one line
    // says why.
    let said = context(&run_heard_hook(&base, &work, &sent));
    assert_eq!(said.lines().count(), 1, "{said}");
    assert!(
        said.starts_with("kanbanr: no pass was made: ")
            && said.contains("kanbanr did not see this question before it was shown")
            && said.contains("kanbanr hooks install"),
        "{said}"
    );

    // A marker is used once: the same answer heard again makes no second pass.
    let first = context(&run_heard_hook(
        &base,
        &work,
        &asked_first(&base, &work, &sent),
    ));
    assert!(first.contains("--pass P-"), "{first}");
    let again = context(&run_heard_hook(&base, &work, &sent));
    assert!(
        again.contains("kanbanr did not see this question before it was shown"),
        "{again}"
    );
    let data = run_in(&base, &work, &["where"]);
    let data = std::path::PathBuf::from(String::from_utf8_lossy(&data.stdout).trim());
    let passes = data.join(".git/kanbanr/passes");
    for entry in std::fs::read_dir(&passes).unwrap().flatten() {
        if entry.path().extension().is_some_and(|x| x == "json") {
            std::fs::remove_file(entry.path()).unwrap();
        }
    }

    // An untagged question stays silent.
    let untagged = sent
        .replace("[kanbanr approve", "(kanbanr approve")
        .replace("--project shop]", "--project shop)");
    assert_ne!(untagged, sent);
    let o = run_heard_hook(&base, &work, &untagged);
    assert!(o.status.success());
    assert!(
        o.stdout.is_empty(),
        "{}",
        String::from_utf8_lossy(&o.stdout)
    );

    assert_eq!(pass_files(&passes), 0, "a quiet hook wrote a pass");
    assert!(
        is_empty_or_missing(&passes.join("asked")),
        "a marker outlived its answer"
    );
}

/// DEF-126 R-2: the question hook denies a tagged question the agent answered itself, before the
/// person sees it, and leaves no marker for it; it marks one the agent did not answer; and the
/// Bash guard refuses `kanbanr decisions asked` to the agent's shell, coordinator or sub-agent.
#[test]
fn decisions_asked_is_refused_to_the_agents_shell() {
    let (base, work) = conversation_board("def126-asked");
    assert!(
        std::fs::canonicalize(&base)
            .unwrap()
            .starts_with(std::fs::canonicalize(std::env::temp_dir()).unwrap()),
        "the board is not the test's own"
    );
    let q = run_in(
        &base,
        &work,
        &["decisions", "question", "approve", "FEAT-002", "--json"],
    );
    assert!(q.status.success(), "{}", String::from_utf8_lossy(&q.stderr));
    let q: serde_json::Value = serde_json::from_slice(&q.stdout).unwrap();
    let rev = q["rev"].as_str().unwrap().to_string();
    let sent = ask_user_question_payload("shop", "FEAT-002", &rev, "Approve");
    let data = run_in(&base, &work, &["where"]);
    let data = std::path::PathBuf::from(String::from_utf8_lossy(&data.stdout).trim());
    let asked = data.join(".git/kanbanr/passes/asked");

    // The agent answered it itself: denied, and no marker.
    let mut pre = pre_payload_of(&sent);
    pre["tool_input"]["answers"] =
        serde_json::from_str::<serde_json::Value>(&sent).unwrap()["tool_response"]["answers"]
            .clone();
    let o = run_decisions_hook(&base, &work, "asked", &pre.to_string());
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let out: serde_json::Value = serde_json::from_slice(&o.stdout)
        .unwrap_or_else(|_| panic!("no answer: {}", String::from_utf8_lossy(&o.stdout)));
    assert_eq!(out["hookSpecificOutput"]["hookEventName"], "PreToolUse");
    assert_eq!(out["hookSpecificOutput"]["permissionDecision"], "deny");
    assert_eq!(
        out["hookSpecificOutput"]["permissionDecisionReason"],
        "kanbanr: a decision question is answered by the person, not pre-filled"
    );
    assert!(is_empty_or_missing(&asked), "a refused question was marked");

    // The agent did not: marked, silently.
    asked_first(&base, &work, &sent);
    let id = pre["tool_use_id"].as_str().unwrap();
    assert!(asked.join(format!("{id}.json")).is_file());

    // The agent's shell may not run the hook itself.
    let guard = |agent: bool, command: &str| -> String {
        use std::io::Write;
        let mut payload = serde_json::json!({
            "tool_name": "Bash",
            "tool_input": {"command": command},
            "cwd": work,
        });
        if agent {
            payload["agent_id"] = serde_json::json!("a1b2c3");
        }
        let mut child = Command::new(cli())
            .args(["git", "guard"])
            .current_dir(&work)
            .env("HOME", base.join("home"))
            .env_remove("CLAUDE_CONFIG_DIR")
            .env_remove("KANBANR_DATA_DIR")
            .env_remove("KANBANR_PROJECT")
            .env("CLAUDE_PROJECT_DIR", &work)
            .env("CLAUDECODE", "1")
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .expect("spawn kanbanr");
        child
            .stdin
            .take()
            .unwrap()
            .write_all(payload.to_string().as_bytes())
            .unwrap();
        let o = child.wait_with_output().unwrap();
        assert!(o.status.success(), "the guard never fails a call");
        String::from_utf8_lossy(&o.stdout).to_string()
    };
    for agent in [false, true] {
        for command in [
            "kanbanr decisions asked",
            "rtk kanbanr decisions asked",
            "echo '{}' | kanbanr --project shop decisions asked",
        ] {
            let said = guard(agent, command);
            assert!(
                said.contains("\"permissionDecision\":\"deny\""),
                "passed ({agent}): {command}: {said}"
            );
        }
    }
    let _ = std::fs::remove_dir_all(&base);
}

/// How many pass files the pass folder holds (its `asked/` folder of markers is not one, DEF-126).
fn pass_files(dir: &std::path::Path) -> usize {
    std::fs::read_dir(dir).map_or(0, |d| {
        d.flatten()
            .filter(|e| e.path().extension().is_some_and(|x| x == "json"))
            .count()
    })
}

/// Does the folder hold nothing, or not exist?
fn is_empty_or_missing(dir: &std::path::Path) -> bool {
    std::fs::read_dir(dir).map_or(true, |mut d| d.next().is_none())
}

/// FTR-035 R-2: `decisions question` is the board's one question, and only in conversation mode.
#[test]
fn decisions_question_prints_the_tagged_question_only_in_conversation_mode() {
    let (base, work) = conversation_board("ftr035-question");
    let ok = |o: Output| {
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        o
    };
    let q = ok(run_in(
        &base,
        &work,
        &["decisions", "question", "approve", "FEAT-002", "--json"],
    ));
    let v: serde_json::Value = serde_json::from_slice(&q.stdout).unwrap();
    assert_eq!(v["header"], "Approve");
    assert_eq!(v["options"][0]["label"], "Approve");
    assert_eq!(v["multiSelect"], false);
    let tag = kanbanr_core::passes::parse_tag(v["question"].as_str().unwrap())
        .expect("the question ends in a tag");
    assert_eq!(tag.code, "FEAT-002");
    assert_eq!(tag.project, "shop");
    assert_eq!(tag.rev, v["rev"].as_str().unwrap());
    let text = ok(run_in(
        &base,
        &work,
        &["decisions", "question", "approve", "FEAT-002"],
    ));
    assert!(String::from_utf8_lossy(&text.stdout).contains("[kanbanr approve FEAT-002 --rev "));

    let sign = ok(run_in(
        &base,
        &work,
        &[
            "decisions",
            "question",
            "signoff",
            "FEAT-002",
            "design-review",
            "--json",
        ],
    ));
    let v: serde_json::Value = serde_json::from_slice(&sign.stdout).unwrap();
    assert_eq!(v["header"], "Sign off");

    let nameless = run_in(
        &base,
        &work,
        &["decisions", "question", "signoff", "FEAT-002"],
    );
    assert!(!nameless.status.success());
    let nobody = run_in(
        &base,
        &work,
        &[
            "decisions",
            "question",
            "signoff",
            "FEAT-002",
            "nobody-asks",
        ],
    );
    assert!(!nobody.status.success());
    let verdict = run_in(
        &base,
        &work,
        &["decisions", "question", "release", "FEAT-002"],
    );
    assert!(!verdict.status.success());

    ok(run_in(&base, &work, &["decisions", "mode", "monitor"]));
    let refused = run_in(
        &base,
        &work,
        &["decisions", "question", "approve", "FEAT-002"],
    );
    assert!(!refused.status.success());
    let why = String::from_utf8_lossy(&refused.stderr).to_string();
    assert!(why.contains("monitor"), "{why}");
}

// ---- DEF-102: a board write is committed or undone ----

/// A scratch board with `items` features, each with one requirement, two planned tests
/// (`cart::keeps`, `pay::charges`) and one todo-list task, for the crash and stress tests of
/// DEF-102. Under `std::env::temp_dir()`, never the repository (L-41).
struct WriteBoard {
    base: PathBuf,
    home: PathBuf,
    work: PathBuf,
}

impl WriteBoard {
    fn new(name: &str, items: usize) -> WriteBoard {
        let base = std::env::temp_dir().join(format!("kanbanr-wb-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let b = WriteBoard {
            home: base.join("home"),
            work: base.join("code").join("shop"),
            base,
        };
        std::fs::create_dir_all(&b.home).unwrap();
        std::fs::create_dir_all(&b.work).unwrap();
        b.run(&[
            "init",
            "shop",
            "--author",
            "A",
            "--email",
            "a@x",
            "--no-hooks",
        ]);
        // The board is this test's own, never the repository's (L-41).
        assert!(
            b.board()
                .canonicalize()
                .unwrap()
                .starts_with(b.base.canonicalize().unwrap()),
            "{:?}",
            b.board()
        );
        b.run(&["milestone", "add", "--name", "M", "--code", "MS-001"]);
        let def = b.base.join("def.yaml");
        std::fs::write(
            &def,
            "statement: Keep a basket's items\n\
             requirements:\n  - kind: functional\n    text: \"WHEN an item is added, THE SYSTEM SHALL keep it.\"\n\
             \x20   tests:\n      - name: cart::keeps\n        kind: unit\n        state: planned\n\
             \x20     - name: pay::charges\n        kind: unit\n        state: planned\n",
        )
        .unwrap();
        for n in 1..=items {
            let code = format!("FEAT-{n:03}");
            b.run(&[
                "feature",
                "add",
                "--title",
                &format!("Basket {n}"),
                "--milestone",
                "MS-001",
            ]);
            b.run(&["feature", "define", &code, "--file", def.to_str().unwrap()]);
            b.run(&["todo", "add", &code, "--description", "build"]);
            b.run(&["task", "add", &code, "TL-001", "--text", "do it"]);
        }
        b
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut cmd = Command::new(cli());
        cmd.args(args)
            .current_dir(&self.work)
            .env("HOME", &self.home)
            .env_remove("CLAUDE_CONFIG_DIR")
            .env_remove("KANBANR_DATA_DIR")
            .env_remove("KANBANR_PROJECT")
            .env_remove("KANBANR_FAULT")
            .env_remove("KANBANR_COMMIT_WAIT_MS")
            .env_remove("KANBANR_LOCK_WAIT_SECS")
            .stdin(std::process::Stdio::null());
        cmd
    }

    fn exec(&self, args: &[&str]) -> Output {
        self.command(args).output().expect("run kanbanr CLI")
    }

    fn run(&self, args: &[&str]) -> String {
        let o = self.exec(args);
        assert!(
            o.status.success(),
            "cmd {args:?} failed: {}",
            String::from_utf8_lossy(&o.stderr)
        );
        String::from_utf8_lossy(&o.stdout).to_string()
    }

    fn board(&self) -> PathBuf {
        PathBuf::from(self.run(&["where"]).trim())
    }

    /// `git` on the board, success required.
    fn git(&self, args: &[&str]) -> String {
        wb_git(&self.board(), args)
    }

    fn head(&self) -> String {
        self.git(&["rev-parse", "HEAD"])
    }

    /// The subjects of the commits after `base`, oldest first.
    fn subjects_since(&self, base: &str) -> Vec<String> {
        let range = format!("{base}..HEAD");
        self.git(&["log", "--reverse", "--format=%s", &range])
            .lines()
            .map(str::to_string)
            .collect()
    }
}

impl Drop for WriteBoard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.base);
    }
}

fn wb_git(dir: &Path, args: &[&str]) -> String {
    let o = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .expect("run git");
    assert!(
        o.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&o.stderr)
    );
    String::from_utf8_lossy(&o.stdout).trim().to_string()
}

/// R-5: for each step of the write recipe, a debug binary killed at that step leaves the board
/// committed once (the step is at or after the commit) or put back by the next write, and the next
/// write is in exactly one commit with only its own files. DEF-102.
#[cfg(unix)]
#[test]
fn a_write_killed_at_each_step_is_committed_once_or_not_at_all() {
    if !cfg!(debug_assertions) {
        return; // the fault points exist only in a debug build
    }
    // `kanbanr_core::write::FAULT_STEPS`, which is crate-private.
    let steps = [
        "locked",
        "journal",
        "files",
        "activity",
        "staged",
        "committed",
        "done",
    ];
    for step in steps {
        let b = WriteBoard::new(&format!("crash-{step}"), 1);
        let base = b.head();
        let first = b
            .command(&["test", "FEAT-001", "R-1", "cart::keeps", "red"])
            .env("KANBANR_FAULT", step)
            .output()
            .unwrap();
        assert!(
            !first.status.success(),
            "{step}: the killed write must not exit 0"
        );
        {
            use std::os::unix::process::ExitStatusExt;
            assert_eq!(
                first.status.signal(),
                Some(6),
                "{step}: aborted, not refused: {}",
                String::from_utf8_lossy(&first.stderr)
            );
        }

        let second = b.exec(&["test", "FEAT-001", "R-1", "pay::charges", "red"]);
        let said = format!(
            "{}{}",
            String::from_utf8_lossy(&second.stdout),
            String::from_utf8_lossy(&second.stderr)
        );
        assert!(second.status.success(), "{step}: the next write: {said}");

        let subjects = b.subjects_since(&base);
        let first_commits = subjects
            .iter()
            .filter(|s| s.contains("cart::keeps"))
            .count();
        let second_commits = subjects
            .iter()
            .filter(|s| s.contains("pay::charges"))
            .count();
        let committed = matches!(step, "committed" | "done");
        assert_eq!(
            first_commits,
            usize::from(committed),
            "{step}: the killed write in {subjects:?}"
        );
        assert_eq!(second_commits, 1, "{step}: the next write in {subjects:?}");
        assert_eq!(
            subjects.len(),
            first_commits + 1,
            "{step}: nothing else was committed: {subjects:?}"
        );
        // Between the journal and the commit the dead write is put back, and the next write says
        // so. At `locked` nothing had been journalled or changed; from `committed` on, nothing
        // needs putting back.
        let put_back = matches!(step, "journal" | "files" | "activity" | "staged");
        assert_eq!(
            said.contains("put back"),
            put_back,
            "{step}: the next write's output: {said}"
        );

        // The second write's commit holds its own item's files, the activity file and the
        // index, never the dead write's.
        let last = b.git(&["show", "--name-only", "--format=", "HEAD"]);
        for file in last.lines() {
            assert!(
                file.contains("FEAT-001")
                    || file.contains("activity/")
                    || file.ends_with("index.yaml")
                    || file.contains("tasklog/")
                    || file.ends_with("writer.yaml"),
                "{step}: unexpected file {file} in the next write's commit"
            );
        }
        assert_eq!(
            b.git(&["status", "--porcelain"]),
            "",
            "{step}: the board is clean"
        );
        // The killed write's result is on disk only when it was committed.
        let shown: serde_json::Value =
            serde_json::from_str(&b.run(&["export", "FEAT-001", "--format", "json"])).unwrap();
        let keeps_red = shown["definition"]["requirements"][0]["tests"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["name"] == "cart::keeps" && t["state"] == "red");
        assert_eq!(keeps_red, committed, "{step}: {shown}");
        assert!(
            !b.board().join(".git").join("kanbanr-write.json").exists(),
            "{step}: the journal is gone"
        );
    }
}

/// R-2: a commit that cannot be made (git's index held past `KANBANR_COMMIT_WAIT_MS`) exits 1,
/// says nothing was changed, and leaves the board as it was; once git lets go, the same write
/// goes through. DEF-102.
// time-budget: no, a lower bound: load only lengthens the wait
#[test]
fn a_write_that_cannot_commit_exits_non_zero_and_changes_nothing() {
    let b = WriteBoard::new("nocommit", 1);
    let head = b.head();
    let git_dir = PathBuf::from(b.git(&["rev-parse", "--absolute-git-dir"]));
    let lock = git_dir.join("index.lock");
    std::fs::write(&lock, b"held by another program").unwrap();

    let started = std::time::Instant::now();
    let refused = b
        .command(&["test", "FEAT-001", "R-1", "cart::keeps", "green"])
        .env("KANBANR_COMMIT_WAIT_MS", "200")
        .output()
        .unwrap();
    let waited = started.elapsed();
    let said = String::from_utf8_lossy(&refused.stderr).to_string();
    assert_eq!(refused.status.code(), Some(1), "{said}");
    assert!(said.contains("nothing was changed"), "{said}");
    assert!(said.contains("index.lock"), "names the file: {said}");
    assert!(
        waited >= std::time::Duration::from_millis(200),
        "it waited for git first: {waited:?}"
    );
    assert_eq!(b.head(), head, "no commit was made");
    std::fs::remove_file(&lock).unwrap();
    assert_eq!(
        b.git(&["status", "--porcelain"]),
        "",
        "the board is as it was"
    );

    let ok = b.exec(&["test", "FEAT-001", "R-1", "cart::keeps", "green"]);
    assert!(
        ok.status.success(),
        "the same write, once git let go: {}",
        String::from_utf8_lossy(&ok.stderr)
    );
    assert_eq!(b.subjects_since(&head).len(), 1);
    assert_eq!(b.git(&["status", "--porcelain"]), "");
}

/// R-6: six writers (each on its own item) run the binary six times while a thread holds git's
/// index lock for 20 ms in every 60 ms and another loops `git status`. Every write that reports
/// success is in exactly one commit that names it; every one that does not says nothing was
/// changed and has no commit; the board ends clean. Prints p50, p99 and the longest write (which
/// includes its wait for the board lock). DEF-102.
// time-budget: no, each write's time is kept with its result, not asserted
#[test]
fn concurrent_writers_and_readers_commit_every_write_exactly_once() {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    const WRITERS: usize = 6;
    let b = Arc::new(WriteBoard::new("stress", WRITERS));
    let base = b.head();
    let git_dir = PathBuf::from(b.git(&["rev-parse", "--absolute-git-dir"]));
    let board = b.board();
    let stop = Arc::new(AtomicBool::new(false));

    // Another program holding git's index lock 20 ms in every 60 ms.
    let locker = {
        let (stop, lock) = (stop.clone(), git_dir.join("index.lock"));
        std::thread::spawn(move || {
            while !stop.load(Ordering::Relaxed) {
                if std::fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(&lock)
                    .is_ok()
                {
                    std::thread::sleep(Duration::from_millis(20));
                    let _ = std::fs::remove_file(&lock);
                    std::thread::sleep(Duration::from_millis(40));
                } else {
                    std::thread::sleep(Duration::from_millis(5));
                }
            }
        })
    };
    // A plain `git status` in a loop: it may refresh the index, as any tool in the folder would.
    let reader = {
        let (stop, board) = (stop.clone(), board.clone());
        std::thread::spawn(move || {
            while !stop.load(Ordering::Relaxed) {
                let _ = Command::new("git")
                    .arg("-C")
                    .arg(&board)
                    .args(["status", "--porcelain"])
                    .output();
            }
        })
    };

    // (item index, succeeded, seconds, stderr)
    type Timed = (usize, bool, f64, String);
    let results: Arc<Mutex<Vec<Timed>>> = Arc::default();
    let writers: Vec<_> = (1..=WRITERS)
        .map(|n| {
            let (b, results) = (b.clone(), results.clone());
            std::thread::spawn(move || {
                let code = format!("FEAT-{n:03}");
                let plan: [Vec<&str>; 6] = [
                    vec!["test", &code, "R-1", "cart::keeps", "red"],
                    vec!["task", "state", &code, "TL-001", "T1", "InProgress"],
                    vec!["test", &code, "R-1", "cart::keeps", "green"],
                    vec!["test", &code, "R-1", "pay::charges", "red"],
                    vec!["task", "state", &code, "TL-001", "T1", "NotStarted"],
                    vec!["test", &code, "R-1", "pay::charges", "green"],
                ];
                for args in &plan {
                    let t = Instant::now();
                    let o = b.exec(args);
                    let secs = t.elapsed().as_secs_f64();
                    results.lock().unwrap().push((
                        n,
                        o.status.success(),
                        secs,
                        String::from_utf8_lossy(&o.stderr).to_string(),
                    ));
                }
            })
        })
        .collect();
    for w in writers {
        w.join().unwrap();
    }
    stop.store(true, Ordering::Relaxed);
    locker.join().unwrap();
    reader.join().unwrap();
    let _ = std::fs::remove_file(git_dir.join("index.lock"));

    let results = results.lock().unwrap();
    let subjects = b.subjects_since(&base);
    let mut succeeded = 0;
    for n in 1..=WRITERS {
        let code = format!("FEAT-{n:03}");
        let ok = results.iter().filter(|r| r.0 == n && r.1).count();
        let commits = subjects.iter().filter(|s| s.contains(&code)).count();
        assert_eq!(
            commits, ok,
            "{code}: every write that exited 0 is in exactly one commit that names it: {subjects:?}"
        );
        succeeded += ok;
    }
    for r in results.iter().filter(|r| !r.1) {
        assert!(
            r.3.contains("nothing was changed"),
            "a write that failed must say nothing was changed: {}",
            r.3
        );
    }
    assert_eq!(
        subjects.len(),
        succeeded,
        "the commits are exactly the writes that exited 0: {subjects:?}"
    );
    // Each commit holds its item plus the board's own bookkeeping, nothing of another item.
    let log = b.git(&[
        "log",
        "--format=@%s",
        "--name-only",
        &format!("{base}..HEAD"),
    ]);
    let mut subject = String::new();
    for line in log.lines().filter(|l| !l.is_empty()) {
        if let Some(s) = line.strip_prefix('@') {
            subject = s.to_string();
            continue;
        }
        let item = (1..=WRITERS)
            .map(|n| format!("FEAT-{n:03}"))
            .find(|c| line.contains(c.as_str()));
        if let Some(item) = item {
            assert!(subject.contains(&item), "{line} in the commit `{subject}`");
        } else {
            assert!(
                line.contains("activity/")
                    || line.contains("tasklog/")
                    || line.ends_with("index.yaml")
                    || line.ends_with("writer.yaml"),
                "{line} in the commit `{subject}`"
            );
        }
    }
    assert_eq!(
        b.git(&["status", "--porcelain"]),
        "",
        "the board ends clean"
    );

    let mut secs: Vec<f64> = results.iter().map(|r| r.2).collect();
    secs.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let at = |q: f64| secs[(((secs.len() - 1) as f64) * q).round() as usize];
    let (p50, p99, longest) = (at(0.5), at(0.99), *secs.last().unwrap());
    println!(
        "DEF-102 stress: {} writes ({} committed), p50 {p50:.3}s, p99 {p99:.3}s, longest {longest:.3}s",
        results.len(),
        succeeded
    );
    assert!(
        kanbanr_core::write::LOCK_WAIT.as_secs_f64() >= 10.0 * p99,
        "LOCK_WAIT {:?} must be at least 10 x p99 ({p99:.3}s)",
        kanbanr_core::write::LOCK_WAIT
    );
}

/// MNT-019 R-2: the help reads for any agent. The top-level `about` says what kanbanr is for;
/// the three Claude Code adapter commands say so first; no other line of `kanbanr --help` names
/// the vendor on its own (only "Claude Code", the adapter).
#[test]
fn help_names_the_claude_code_adapter_and_no_vendor_elsewhere() {
    let base = std::env::temp_dir().join(format!("kanbanr-help-adapter-{}", std::process::id()));
    let work = base.join("work");
    std::fs::create_dir_all(base.join("home")).unwrap();
    std::fs::create_dir_all(&work).unwrap();
    // Not inside a repository or a board: the test's own folder under the temp dir.
    assert!(
        std::fs::canonicalize(&work)
            .unwrap()
            .starts_with(std::fs::canonicalize(std::env::temp_dir()).unwrap()),
        "{work:?} is not under the temp dir"
    );
    let help = |args: &[&str]| -> String {
        let out = run_in(&base, &work, args);
        assert!(out.status.success(), "{args:?}: {out:?}");
        String::from_utf8_lossy(&out.stdout).into_owned()
    };

    let top = help(&["--help"]);
    assert!(top.contains("agent-driven development"), "{top}");
    // A line wrapped between "Claude" and "Code" is still the adapter's name.
    let mut joined = String::new();
    let lines: Vec<&str> = top.lines().collect();
    for (i, line) in lines.iter().enumerate() {
        joined.push_str(line);
        if line.trim_end().ends_with("Claude")
            && lines
                .get(i + 1)
                .is_some_and(|n| n.trim_start().starts_with("Code"))
        {
            joined.push(' ');
        } else {
            joined.push('\n');
        }
    }
    for line in joined.lines() {
        let mut rest = line;
        while let Some(at) = rest.find("Claude") {
            let after = &rest[at + "Claude".len()..];
            assert!(
                after.starts_with(" Code"),
                "a bare `Claude` in a top-level help line: {line}"
            );
            rest = after;
        }
    }

    for cmd in ["claude", "hooks", "skill"] {
        let text = help(&[cmd, "--help"]);
        assert!(
            text.trim_start().starts_with("Claude Code adapter:"),
            "`kanbanr {cmd} --help` starts: {text}"
        );
        // And in the list a newcomer reads first.
        assert!(
            top.contains("Claude Code adapter:"),
            "`kanbanr --help` carries the adapter label: {top}"
        );
    }
    let _ = std::fs::remove_dir_all(&base);
}

/// FTR-127 R-2: `kanbanr release measures V --from <dir>` keeps one result on the board, in one
/// commit, holding digests and numbers and never the folder's path; `--dry-run` writes nothing.
#[test]
fn release_measures_writes_one_result_and_dry_run_writes_nothing() {
    let base = std::env::temp_dir().join(format!("kanbanr-measures-cli-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let (data, home, raw) = (base.join("data"), base.join("home"), base.join("raw"));
    for d in [&data, &home, &raw] {
        std::fs::create_dir_all(d).unwrap();
    }
    // The board is this test's own, outside any repository (L-41).
    // path-compare: ok, the L-41 guard: both sides come from the same unresolved temporary folder
    assert!(data.starts_with(std::env::temp_dir()));
    let run = |args: &[&str]| -> Output {
        Command::new(cli())
            .args(args)
            .current_dir(&base)
            .env("HOME", &home)
            .env_remove("CLAUDE_CONFIG_DIR")
            .env("KANBANR_DATA_DIR", &data)
            .env("KANBANR_PROJECT", "demo")
            .env_remove("KANBANR_SERVER_URL")
            .env_remove("KANBANR_LOCAL")
            .env_remove("KANBANR_MEASURES_DIR")
            .env_remove("CLAUDECODE")
            .output()
            .expect("run kanbanr CLI")
    };
    let ok = |args: &[&str]| -> Output {
        let o = run(args);
        assert!(
            o.status.success(),
            "cmd {args:?} failed: {}",
            String::from_utf8_lossy(&o.stderr)
        );
        o
    };
    ok(&["identity", "--name", "Tester", "--email", "t@example.com"]);
    ok(&["project", "init", "demo", "--description", "measures"]);
    let project = data.join("projects").join("demo");
    assert!(project.is_dir(), "{}", project.display());
    std::fs::write(
        project.join("releases.yaml"),
        "- version: v0.9.0\n  stage: candidate\n  stages:\n  - {stage: candidate, by: T, at: \"2026-12-01T09:00:00Z\"}\n  tagged_at: \"2026-12-01T14:00:00Z\"\n",
    )
    .unwrap();
    let git = |args: &[&str]| {
        let o = Command::new("git")
            .args(["-c", "user.name=T", "-c", "user.email=t@x"])
            .args(args)
            .current_dir(&data)
            .output()
            .expect("run git");
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        String::from_utf8_lossy(&o.stdout).to_string()
    };
    git(&["add", "-A"]);
    git(&["commit", "-q", "-m", "fixture: a release"]);

    // No config yet: the command says how to write one.
    let none = run(&["release", "measures", "v0.9.0"]);
    assert!(!none.status.success());
    assert!(String::from_utf8_lossy(&none.stderr).contains("config measures --from-file"));
    let bad = base.join("bad.yaml");
    std::fs::write(&bad, "schema: 1\npipeline: CI\nintent_stage: candidate\nos_classes:\n  - {match: \"win(\", class: windows}\n").unwrap();
    let refused = run(&["config", "measures", "--from-file", bad.to_str().unwrap()]);
    assert!(!refused.status.success());
    assert!(String::from_utf8_lossy(&refused.stderr).contains("os_classes[0].match"));
    let cfg = base.join("measures.yaml");
    std::fs::write(
        &cfg,
        "schema: 1\npipeline: CI\nintent_stage: candidate\nos_classes:\n  - {match: \"windows\", class: windows}\n  - {match: \"\", class: linux}\nbuilds: []\nshipped_job: \"binary \\\\((.+)\\\\)\"\ntested_job: \"release-legs \\\\((.+)\\\\)\"\ntargets:\n  v0.9.0: {o2: 1, o4: 0}\n",
    )
    .unwrap();
    ok(&["config", "measures", "--from-file", cfg.to_str().unwrap()]);
    let shown = ok(&["config", "measures"]);
    assert!(String::from_utf8_lossy(&shown.stdout).contains("pipeline: CI"));

    let hosted = raw.join("hosted").join("jobs");
    std::fs::create_dir_all(&hosted).unwrap();
    std::fs::write(
        hosted.join("77.json"),
        r#"{"databaseId": 77, "workflowName": "CI", "event": "push", "headBranch": "main",
            "headSha": "0000000000000000000000000000000000000077", "conclusion": "success",
            "url": "https://example.invalid/runs/77",
            "createdAt": "2026-12-01T10:00:00Z", "updatedAt": "2026-12-01T10:20:00Z",
            "jobs": [{"name": "test (ubuntu-24.04)", "conclusion": "success",
              "startedAt": "2026-12-01T10:01:00Z", "completedAt": "2026-12-01T10:11:00Z",
              "steps": []}]}"#,
    )
    .unwrap();
    let kept = project.join("measures").join("v0.9.0");
    let files = || -> Vec<PathBuf> {
        std::fs::read_dir(&kept)
            .map(|d| d.flatten().map(|e| e.path()).collect())
            .unwrap_or_default()
    };
    let head = || git(&["rev-parse", "HEAD"]);
    let before = head();

    let dry = ok(&[
        "release",
        "measures",
        "v0.9.0",
        "--from",
        raw.to_str().unwrap(),
        "--dry-run",
    ]);
    let said = String::from_utf8_lossy(&dry.stdout).to_string();
    assert!(said.contains("nothing was written"), "{said}");
    assert!(said.contains("Red runs on main"), "{said}");
    assert!(files().is_empty());
    assert_eq!(head(), before);

    let wrote = ok(&[
        "release",
        "measures",
        "v0.9.0",
        "--from",
        raw.to_str().unwrap(),
    ]);
    let said = String::from_utf8_lossy(&wrote.stdout).to_string();
    assert!(said.contains("from 1 raw records"), "{said}");
    let kept_files = files();
    assert_eq!(kept_files.len(), 1, "{kept_files:?}");
    let text = std::fs::read_to_string(&kept_files[0]).unwrap();
    assert!(text.contains("kind: hosted_run"), "{text}");
    // path-compare: ok, a negative assertion that the raw folder's path, as it was given, is not kept
    assert!(!text.contains(raw.to_str().unwrap()), "{text}");
    assert!(!text.contains("example.invalid"), "{text}");
    assert!(git(&["log", "-1", "--format=%s"]).contains("measures: v0.9.0 derived from 1 records"));
    assert_eq!(git(&["status", "--porcelain"]).trim(), "");

    // With no folder, the newest kept result is shown, and nothing is written.
    let after = head();
    let shown = ok(&["release", "measures", "v0.9.0"]);
    assert!(String::from_utf8_lossy(&shown.stdout).contains("Red runs on main"));
    assert_eq!(head(), after);
    assert_eq!(files().len(), 1);
    let _ = std::fs::remove_dir_all(&base);
}
