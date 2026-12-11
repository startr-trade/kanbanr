//! The view daemon (`kanbanr serve`) serves a local data folder read-only over HTTP, with no auth.
//! We populate a data dir with the CLI (local writes), run the daemon over it, and hit the reads.

use std::net::TcpListener;
use std::path::PathBuf;
use std::process::{Child, Command};
use std::time::{Duration, Instant};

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

/// A port no other test in this binary will be handed (FEAT-165). The tests here run in parallel,
/// each starting a daemon; asking the OS for port 0 and letting go of it let two tests be given the
/// same port. The second daemon then failed to bind, and its test talked to the first test's daemon
/// (one serving a different UI) and saw a 404 for `/`. Ports now come from a per-process counter,
/// starting at a base derived from the process id, skipping any already taken on the machine.
/// The CLI as a person runs it: none of the Claude-session variables, so a verdict the test takes as
/// the person's is not refused when the suite itself runs inside a Claude session (FTR-028).
fn cli_cmd() -> Command {
    let mut c = Command::new(cli());
    c.env_remove("CLAUDECODE")
        .env_remove("CLAUDE_CODE_ENTRYPOINT")
        .env_remove("KANBANR_CALLER");
    c
}

fn free_port() -> u16 {
    use std::sync::atomic::{AtomicU16, Ordering};
    static NEXT: AtomicU16 = AtomicU16::new(0);
    let _ = NEXT.compare_exchange(
        0,
        20_000 + (std::process::id() % 20_000) as u16,
        Ordering::SeqCst,
        Ordering::SeqCst,
    );
    loop {
        let port = NEXT.fetch_add(1, Ordering::SeqCst);
        if TcpListener::bind(("127.0.0.1", port)).is_ok() {
            return port;
        }
    }
}

/// The token the monitor gave its own page at this start (DEF-024). A write carries it, as the
/// page does; a monitor without writes has one too, and answers a write route it lacks with a 404.
fn page_token(url: &str) -> String {
    let html = ureq::get(&format!("{url}/"))
        .call()
        .expect("the monitor serves its page")
        .into_string()
        .unwrap();
    let marker = "<meta name=\"kanbanr-token\" content=\"";
    let start = html.find(marker).expect("the page carries a token") + marker.len();
    html[start..start + html[start..].find('"').unwrap()].to_string()
}

struct Daemon(Child);
impl Drop for Daemon {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
fn view_daemon_serves_local_data_without_auth() {
    let base = std::env::temp_dir().join(format!("kanbanr-view-{}", std::process::id()));
    let data = base.join("data");
    let home = base.join("home");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(&data).unwrap();

    let run = |args: &[&str]| {
        let o = cli_cmd()
            .args(args)
            .env("HOME", &home)
            .env("KANBANR_DATA_DIR", &data)
            .env_remove("KANBANR_SERVER_URL")
            .output()
            .expect("run cli");
        assert!(
            o.status.success(),
            "cmd {args:?}: {}",
            String::from_utf8_lossy(&o.stderr)
        );
    };

    // Populate the folder locally (the CLI is the writer).
    run(&["identity", "--name", "Tester", "--email", "t@example.com"]);
    run(&[
        "--project",
        "demo",
        "project",
        "init",
        "demo",
        "--description",
        "views",
    ]);
    run(&[
        "--project",
        "demo",
        "milestone",
        "add",
        "--name",
        "M",
        "--code",
        "MS-1",
    ]);
    run(&[
        "--project",
        "demo",
        "feature",
        "add",
        "--title",
        "Login",
        "--milestone",
        "MS-1",
    ]);

    // Run the daemon over the same folder (same single binary, `serve` mode).
    let port = free_port();
    let child = cli_cmd()
        .args(["serve", "--bind", &format!("127.0.0.1:{port}")])
        .env("HOME", &home)
        .env("KANBANR_DATA_DIR", &data)
        .spawn()
        .expect("spawn kanbanr serve");
    let _daemon = Daemon(child);
    let url = format!("http://127.0.0.1:{port}");

    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        if Instant::now() > deadline {
            panic!("view daemon did not become ready");
        }
        match ureq::get(&format!("{url}/api/projects")).call() {
            Ok(_) | Err(ureq::Error::Status(_, _)) => break,
            Err(_) => std::thread::sleep(Duration::from_millis(100)),
        }
    }

    // No auth: reads just work.
    let projects = ureq::get(&format!("{url}/api/projects"))
        .call()
        .unwrap()
        .into_string()
        .unwrap();
    assert!(projects.contains("demo"), "projects: {projects}");
    let project = ureq::get(&format!("{url}/api/projects/demo"))
        .call()
        .unwrap()
        .into_string()
        .unwrap();
    assert!(project.contains("Login"), "project: {project}");

    // The activity changelog was populated by the local writes and is served.
    let activity = ureq::get(&format!("{url}/api/projects/demo/activity"))
        .call()
        .unwrap()
        .into_string()
        .unwrap();
    assert!(
        activity.contains("Tester"),
        "activity should record the actor: {activity}"
    );

    let _ = std::fs::remove_dir_all(&base);
}

/// Reviewing and approving through the daemon (FEAT-067). The approval gate's premise is that
/// agreeing must be cheap, so the monitor needs the same action the CLI has — through the same
/// route, with the same meaning, and only when the daemon was told to accept writes.
/// Reviewing and approving through the daemon (FEAT-067).
#[test]
fn review_and_approve_through_the_daemon() {
    let base = std::env::temp_dir().join(format!("kanbanr-review-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let data = base.join("data");
    let home = base.join("home");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(&data).unwrap();

    let run = |args: &[&str]| {
        let o = cli_cmd()
            .args(args)
            .env("HOME", &home)
            .env("KANBANR_DATA_DIR", &data)
            .env_remove("KANBANR_SERVER_URL")
            .output()
            .expect("run cli");
        assert!(
            o.status.success(),
            "cmd {args:?}: {}",
            String::from_utf8_lossy(&o.stderr)
        );
    };
    let p = ["--project", "demo"];

    run(&["identity", "--name", "Tester", "--email", "t@example.com"]);
    run(&[&p[..], &["project", "init", "demo"][..]].concat());
    // Approval is the subject here; the method's sign-offs would join the queue (FEAT-193).
    run(&[&p[..], &["config", "method", "--off"][..]].concat());
    run(&[
        &p[..],
        &["milestone", "add", "--name", "M", "--code", "MS-1"][..],
    ]
    .concat());
    run(&[
        &p[..],
        &["feature", "add", "--title", "Cart", "--milestone", "MS-1"][..],
    ]
    .concat());
    let def = base.join("def.yaml");
    std::fs::write(
        &def,
        "statement: Keep a cart for 7 days\n\
         requirements:\n  - kind: functional\n    text: \"THE SYSTEM SHALL retain the cart.\"\n\
         \x20   tests:\n      - name: cart::retains\n        kind: unit\n        state: planned\n",
    )
    .unwrap();
    run(&[
        &p[..],
        &[
            "feature",
            "define",
            "FEAT-001",
            "--file",
            def.to_str().unwrap(),
        ][..],
    ]
    .concat());

    let start = |allow_writes: bool| -> (Daemon, String) {
        let port = free_port();
        let mut args = vec![
            "serve".to_string(),
            "--bind".to_string(),
            format!("127.0.0.1:{port}"),
        ];
        if allow_writes {
            args.push("--allow-writes".to_string());
        }
        let child = cli_cmd()
            .args(&args)
            .env("HOME", &home)
            .env("KANBANR_DATA_DIR", &data)
            .spawn()
            .expect("spawn kanbanr serve");
        let daemon = Daemon(child);
        let url = format!("http://127.0.0.1:{port}");
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            if Instant::now() > deadline {
                panic!("daemon did not become ready");
            }
            match ureq::get(&format!("{url}/api/projects")).call() {
                Ok(_) | Err(ureq::Error::Status(_, _)) => break,
                Err(_) => std::thread::sleep(Duration::from_millis(100)),
            }
        }
        (daemon, url)
    };
    let get = |url: &str| -> String { ureq::get(url).call().unwrap().into_string().unwrap() };

    // A read-only monitor says so, and exposes no write route at all.
    {
        let (_daemon, url) = start(false);
        assert!(
            get(&format!("{url}/api/meta")).contains("\"writes\":false"),
            "a read-only daemon must say it cannot write"
        );
        let pending = get(&format!("{url}/api/projects/demo/review"));
        assert!(
            pending.contains("FEAT-001"),
            "the queue is readable either way: {pending}"
        );
        assert!(pending.contains("\"approval\":\"missing\""), "{pending}");

        // The route is not there, so the request lands on the read-only fallback. Which status it
        // gets (404 for an unknown path, 405 for a non-GET on the fallback) matters less than the
        // thing being asserted: nothing was written.
        let refused = ureq::post(&format!(
            "{url}/api/write/projects/demo/features/FEAT-001/approve"
        ))
        .set("content-type", "application/json")
        .set("x-kanbanr-token", &page_token(&url))
        .send_string(r#"{"by": "someone"}"#);
        match refused {
            Err(ureq::Error::Status(404 | 405, _)) => {}
            other => panic!("a monitor without --allow-writes must refuse a write: {other:?}"),
        }
        let after = get(&format!("{url}/api/projects/demo/review"));
        assert!(
            after.contains("\"approval\":\"missing\""),
            "the refusal left the board untouched: {after}"
        );
    }

    // With writes enabled, approving through the daemon is the same approval the CLI records.
    let (_daemon, url) = start(true);
    assert!(get(&format!("{url}/api/meta")).contains("\"writes\":true"));
    ureq::post(&format!(
        "{url}/api/write/projects/demo/features/FEAT-001/approve"
    ))
    .set("content-type", "application/json")
    .set("x-kanbanr-token", &page_token(&url))
    .send_string(r#"{"by": "reviewed in the monitor"}"#)
    .expect("approve through the daemon");

    // FEAT-059 applies to this path too: the event is in the commit, and the board repo is clean
    // after the write. The daemon used to leave the log for some later write to sweep up.
    let board_git = |args: &[&str]| -> String {
        let out = Command::new("git")
            .args(args)
            .current_dir(&data)
            .output()
            .expect("run git");
        String::from_utf8_lossy(&out.stdout).to_string()
    };
    assert_eq!(
        board_git(&["status", "--porcelain"]).trim(),
        "",
        "the daemon leaves the board repo clean, like the CLI does"
    );
    // An approval produces no event — only adds and moves do — so the ordering is exercised with a
    // move, which is the operation that writes the log.
    ureq::post(&format!(
        "{url}/api/write/projects/demo/features/FEAT-001/move"
    ))
    .set("content-type", "application/json")
    .set("x-kanbanr-token", &page_token(&url))
    .send_string(r#"{"to": "In Progress"}"#)
    .expect("move through the daemon");
    assert_eq!(
        board_git(&["status", "--porcelain"]).trim(),
        "",
        "still clean after a write that does produce an event"
    );
    assert!(
        board_git(&["show", "--name-only", "--format=", "HEAD"]).contains("projects/demo/events/"),
        "the event is part of the commit the daemon made, not left for a later one"
    );

    // Gone from the queue, and the CLI agrees it is approved.
    assert_eq!(get(&format!("{url}/api/projects/demo/review")).trim(), "[]");
    let check = cli_cmd()
        .args([&p[..], &["check", "FEAT-001"][..]].concat())
        .env("HOME", &home)
        .env("KANBANR_DATA_DIR", &data)
        .output()
        .expect("run check");
    let shown = String::from_utf8_lossy(&check.stdout);
    assert!(!shown.contains("not approved"), "{shown}");
    // And the recorded approval names who gave it.
    let feature = get(&format!("{url}/api/projects/demo"));
    assert!(feature.contains("reviewed in the monitor"), "{feature}");

    // FEAT-182: a sign-off withdrawn through the daemon, as the monitor's button does it — with a
    // reason, or not at all.
    ureq::post(&format!(
        "{url}/api/write/projects/demo/features/FEAT-001/signoff/design-review"
    ))
    .set("content-type", "application/json")
    .set("x-kanbanr-token", &page_token(&url))
    .send_string(r#"{"by": "reviewed in the monitor"}"#)
    .expect("sign off through the daemon");
    let withdraw =
        format!("{url}/api/write/projects/demo/features/FEAT-001/signoff/design-review/withdraw");
    match ureq::post(&withdraw)
        .set("content-type", "application/json")
        .set("x-kanbanr-token", &page_token(&url))
        .send_string(r#"{"by": "reviewed in the monitor", "reason": " "}"#)
    {
        Err(ureq::Error::Status(400, _)) => {}
        other => panic!("a withdrawal without a reason must be refused: {other:?}"),
    }
    ureq::post(&withdraw)
        .set("content-type", "application/json")
        .set("x-kanbanr-token", &page_token(&url))
        .send_string(r#"{"by": "reviewed in the monitor", "reason": "signed before the review"}"#)
        .expect("withdraw through the daemon");
    let feature = get(&format!("{url}/api/projects/demo"));
    assert!(
        feature.contains("\"verdict\":\"withdrawn\"")
            && feature.contains("signed before the review"),
        "{feature}"
    );
    assert!(
        board_git(&["log", "-1", "--format=%s"]).contains("withdraw sign-off design-review"),
        "the commit says what happened"
    );

    let _ = std::fs::remove_dir_all(&base);
}

/// A rebuilt UI must be visible to a running monitor (FEAT-070). The daemon used to read
/// `index.html` once at startup, so after a rebuild it served an index pointing at a bundle that
/// had been deleted — which looks like a broken feature, not a stale process. That is exactly how
/// it was reported: "the diagrams are not rendering".
#[test]
fn a_rebuilt_ui_is_served_without_restarting_the_daemon() {
    let base = std::env::temp_dir().join(format!("kanbanr-ui-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let data = base.join("data");
    let home = base.join("home");
    let ui = base.join("dist");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(&data).unwrap();
    std::fs::create_dir_all(ui.join("assets")).unwrap();
    let index = ui.join("index.html");
    std::fs::write(
        &index,
        "<html><script src=/assets/first.js></script></html>",
    )
    .unwrap();

    let out = cli_cmd()
        .args(["identity", "--name", "T", "--email", "t@x"])
        .env("HOME", &home)
        .env("KANBANR_DATA_DIR", &data)
        .output()
        .expect("identity");
    assert!(out.status.success());

    let port = free_port();
    let child = cli_cmd()
        .args([
            "serve",
            "--bind",
            &format!("127.0.0.1:{port}"),
            "--ui-dir",
            ui.to_str().unwrap(),
        ])
        .env("HOME", &home)
        .env("KANBANR_DATA_DIR", &data)
        .spawn()
        .expect("spawn kanbanr serve");
    let _daemon = Daemon(child);
    let url = format!("http://127.0.0.1:{port}");
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        if Instant::now() > deadline {
            panic!("daemon did not become ready");
        }
        match ureq::get(&format!("{url}/api/projects")).call() {
            Ok(_) | Err(ureq::Error::Status(_, _)) => break,
            Err(_) => std::thread::sleep(Duration::from_millis(100)),
        }
    }
    let page = |url: &str| ureq::get(url).call().unwrap().into_string().unwrap();
    assert!(page(&format!("{url}/p/demo")).contains("first.js"));

    // Rebuild under the running daemon: a new hashed bundle, as vite would write.
    std::fs::write(
        &index,
        "<html><script src=/assets/second.js></script></html>",
    )
    .unwrap();
    let served = page(&format!("{url}/p/demo"));
    assert!(
        served.contains("second.js"),
        "a rebuilt index must be served, not the one read at startup: {served}"
    );

    // Mid-rebuild, with the index momentarily gone, the last good copy is served rather than a
    // blank page — an empty document is a worse answer than a slightly old one.
    std::fs::remove_file(&index).unwrap();
    let during = page(&format!("{url}/p/demo"));
    assert!(
        during.contains("second.js"),
        "expected the last good copy: {during}"
    );

    let _ = std::fs::remove_dir_all(&base);
}

/// FEAT-072: the daemon reports the schema it understands, so a monitor that receives an empty board
/// can compare it with the board's own version and say "upgrade" — rather than leaving the reader to
/// conclude their data is gone, which is what happened.
#[test]
fn daemon_reports_the_schema_version_it_understands() {
    let base = std::env::temp_dir().join(format!("kanbanr-schema-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let data = base.join("data");
    let home = base.join("home");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(&data).unwrap();

    let port = free_port();
    let child = cli_cmd()
        .args(["serve", "--bind", &format!("127.0.0.1:{port}")])
        .env("HOME", &home)
        .env("KANBANR_DATA_DIR", &data)
        .spawn()
        .expect("spawn kanbanr serve");
    let _daemon = Daemon(child);
    let url = format!("http://127.0.0.1:{port}");
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        if Instant::now() > deadline {
            panic!("daemon did not become ready");
        }
        match ureq::get(&format!("{url}/api/meta")).call() {
            Ok(_) | Err(ureq::Error::Status(_, _)) => break,
            Err(_) => std::thread::sleep(Duration::from_millis(100)),
        }
    }

    let meta = ureq::get(&format!("{url}/api/meta"))
        .call()
        .unwrap()
        .into_string()
        .unwrap();
    let parsed: serde_json::Value = serde_json::from_str(&meta).unwrap();
    let reported = parsed["schema_version"].as_u64().expect("a schema version");
    assert!(reported >= 2, "the layout changes bumped it past 1: {meta}");
    // It must be what this build actually understands, not a literal that can drift from it.
    assert_eq!(
        reported,
        u64::from(kanbanr_core::config::CURRENT_SCHEMA_VERSION),
        "the daemon reports the constant, so the two cannot disagree"
    );

    let _ = std::fs::remove_dir_all(&base);
}

/// FEAT-084 R-1/R-2: the monitor is in the binary, and an explicit `--ui-dir` still wins.
///
/// The constraint says one binary installable without a toolchain, and it was only ever true of the
/// CLI: a downloaded release binary served an API with no web view, because `web/dist` had to exist
/// beside it. These two assertions are what "built in" means — the SPA comes back with no
/// `--ui-dir` at all, and pointing at a directory still overrides it so developing is unchanged.
#[test]
fn the_monitor_is_served_from_the_binary_with_no_ui_dir() {
    let base = std::env::temp_dir().join(format!("kanbanr-embed-{}", std::process::id()));
    let data = base.join("data");
    let home = base.join("home");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(&data).unwrap();
    cli_cmd()
        .args(["--project", "demo", "project", "init", "demo"])
        .env("HOME", &home)
        .env("KANBANR_DATA_DIR", &data)
        .output()
        .expect("init");

    let serve = |ui: Option<&std::path::Path>| {
        let port = free_port();
        let mut cmd = cli_cmd();
        cmd.args(["serve", "--bind", &format!("127.0.0.1:{port}")]);
        if let Some(dir) = ui {
            cmd.args(["--ui-dir", dir.to_str().unwrap()]);
        }
        let mut child = cmd
            .env("HOME", &home)
            .env("KANBANR_DATA_DIR", &data)
            .spawn()
            .expect("spawn serve");
        let url = format!("http://127.0.0.1:{port}");
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            if Instant::now() > deadline {
                panic!("daemon did not become ready");
            }
            match ureq::get(&format!("{url}/api/projects")).call() {
                Ok(_) | Err(ureq::Error::Status(_, _)) => break,
                Err(_) => std::thread::sleep(Duration::from_millis(100)),
            }
        }
        // Whoever answered must be this test's daemon, not another one on the same port (FEAT-165).
        std::thread::sleep(Duration::from_millis(200));
        if let Ok(Some(status)) = child.try_wait() {
            panic!("this test's daemon exited ({status}) — something else answered on port {port}");
        }
        (Daemon(child), url)
    };

    // R-1: no --ui-dir anywhere, and the monitor is still served.
    let (_d, url) = serve(None);
    let index = match ureq::get(&url).call() {
        Ok(resp) => resp.into_string().unwrap(),
        Err(ureq::Error::Status(404, _)) => panic!(
            "no monitor at / — this binary carries none: web/dist was absent when kanbanr-server \
             was compiled (build the monitor first: cd web && npm run build)"
        ),
        Err(e) => panic!("GET / failed: {e}"),
    };
    assert!(
        index.contains("<!doctype html") || index.contains("<!DOCTYPE html"),
        "expected the SPA's index, got: {}",
        &index[..index.len().min(200)]
    );
    assert!(
        index.contains("/assets/"),
        "the index must reference its hashed bundle: {index}"
    );
    // The bundle it names is served too — an index alone is a blank page.
    let asset = index
        .split("/assets/")
        .nth(1)
        .and_then(|rest| rest.split('"').next())
        .expect("a hashed asset in the index");
    let resp = ureq::get(&format!("{url}/assets/{asset}")).call().unwrap();
    assert_eq!(resp.status(), 200, "the hashed bundle must be served");
    assert!(
        resp.header("content-type")
            .unwrap_or("")
            .contains("javascript"),
        "served as the wrong type: {:?}",
        resp.header("content-type")
    );
    // A client-side route is the app's to interpret, so it gets the index rather than a 404.
    let route = ureq::get(&format!("{url}/p/demo/review"))
        .call()
        .unwrap()
        .into_string()
        .unwrap();
    assert!(route.contains("/assets/"), "a deep link must load the app");
    drop(_d);

    // R-2: an explicit --ui-dir overrides the embedded copy, so a live build still wins.
    let dir = base.join("custom-ui");
    std::fs::create_dir_all(dir.join("assets")).unwrap();
    std::fs::write(dir.join("index.html"), "<!doctype html>OVERRIDDEN").unwrap();
    let (_d2, url2) = serve(Some(&dir));
    let served = ureq::get(&url2).call().unwrap().into_string().unwrap();
    assert!(
        served.contains("OVERRIDDEN"),
        "--ui-dir must win over the embedded monitor, got: {served}"
    );
}

/// A scratch folder under the system temp dir, emptied first (FEAT-178's tests keep out of the
/// repository and its target dir).
fn scratch(name: &str) -> PathBuf {
    let base = std::env::temp_dir().join(format!("kanbanr-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(base.join("home")).unwrap();
    std::fs::create_dir_all(base.join("data")).unwrap();
    base
}

/// Start `kanbanr serve` over `base`'s data, with `--ui-dir` when given, and wait until it answers.
fn serve_ui(base: &std::path::Path, ui: Option<&std::path::Path>) -> (Daemon, String) {
    let port = free_port();
    let mut cmd = cli_cmd();
    cmd.args(["serve", "--bind", &format!("127.0.0.1:{port}")]);
    if let Some(dir) = ui {
        cmd.args(["--ui-dir", dir.to_str().unwrap()]);
    }
    let mut child = cmd
        .env("HOME", base.join("home"))
        .env("KANBANR_DATA_DIR", base.join("data"))
        .spawn()
        .expect("spawn kanbanr serve");
    let url = format!("http://127.0.0.1:{port}");
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        if Instant::now() > deadline {
            panic!("daemon did not become ready");
        }
        match ureq::get(&format!("{url}/api/projects")).call() {
            Ok(_) | Err(ureq::Error::Status(_, _)) => break,
            Err(_) => std::thread::sleep(Duration::from_millis(100)),
        }
    }
    std::thread::sleep(Duration::from_millis(200));
    if let Ok(Some(status)) = child.try_wait() {
        panic!("this test's daemon exited ({status}) — something else answered on port {port}");
    }
    (Daemon(child), url)
}

/// FEAT-178: the monitor is built with relative asset paths so one build works from any folder of a
/// static host. Under `--ui-dir`, a deep link must still load them from the root, so the index the
/// daemon serves carries `<base href="/">`.
#[test]
fn a_deep_link_under_ui_dir_loads_relative_assets_from_the_root() {
    let base = scratch("deeplink");
    let ui = base.join("dist");
    std::fs::create_dir_all(ui.join("assets")).unwrap();
    std::fs::write(
        ui.join("index.html"),
        "<!doctype html><html><head><script type=\"module\" src=\"./assets/app.js\"></script></head><body></body></html>",
    )
    .unwrap();
    std::fs::write(ui.join("assets/app.js"), "console.log(1)").unwrap();
    let (d, url) = serve_ui(&base, Some(&ui));

    let page = ureq::get(&format!("{url}/p/demo/feature/FEAT-1"))
        .call()
        .unwrap()
        .into_string()
        .unwrap();
    assert!(
        page.contains("<head><base href=\"/\">"),
        "a deep link's index must resolve ./assets from the root: {page}"
    );
    assert!(page.contains("./assets/app.js"), "the index itself: {page}");
    // The relative asset, resolved against that base, is served.
    let asset = ureq::get(&format!("{url}/assets/app.js")).call().unwrap();
    assert_eq!(asset.status(), 200);
    // Asked for by name, the index is still the copy with its base.
    let named = ureq::get(&format!("{url}/index.html"))
        .call()
        .unwrap()
        .into_string()
        .unwrap();
    assert!(
        named.contains("<base href=\"/\">"),
        "index.html by name: {named}"
    );
    drop(d);
    let _ = std::fs::remove_dir_all(&base);
}

/// FEAT-178: under `--ui-dir` the favicon (and the runtime config.json) used to fall back to
/// index.html, because only `/assets` was served from the dir. Any file the build puts there is
/// served as itself; a path that does not exist, or reaches outside the dir, is still the app's.
#[test]
fn the_favicon_and_config_are_served_under_ui_dir_not_the_index() {
    let base = scratch("favicon");
    let ui = base.join("dist");
    std::fs::create_dir_all(ui.join("assets")).unwrap();
    std::fs::write(
        ui.join("index.html"),
        "<!doctype html><html><head></head>APP</html>",
    )
    .unwrap();
    std::fs::write(
        ui.join("favicon.svg"),
        "<svg xmlns=\"http://www.w3.org/2000/svg\"/>",
    )
    .unwrap();
    std::fs::write(ui.join("config.json"), "{\"apiBase\": \"/api\"}").unwrap();
    std::fs::write(base.join("secret.txt"), "outside").unwrap();
    let (d, url) = serve_ui(&base, Some(&ui));

    let icon = ureq::get(&format!("{url}/favicon.svg")).call().unwrap();
    assert_eq!(icon.header("content-type"), Some("image/svg+xml"));
    let body = icon.into_string().unwrap();
    assert!(
        body.starts_with("<svg"),
        "the favicon, not the index: {body}"
    );

    let config = ureq::get(&format!("{url}/config.json")).call().unwrap();
    assert!(
        config.header("content-type").unwrap_or("").contains("json"),
        "config.json's type: {:?}",
        config.header("content-type")
    );
    assert!(config.into_string().unwrap().contains("apiBase"));

    // Not a file in the dir: the app's route, as before.
    let missing = ureq::get(&format!("{url}/no-such.png"))
        .call()
        .unwrap()
        .into_string()
        .unwrap();
    assert!(
        missing.contains("APP"),
        "an unknown path is the app's: {missing}"
    );
    let escape = ureq::get(&format!("{url}/%2e%2e/secret.txt"))
        .call()
        .unwrap()
        .into_string()
        .unwrap();
    assert!(
        !escape.contains("outside"),
        "a path must not leave the ui dir: {escape}"
    );
    drop(d);
    let _ = std::fs::remove_dir_all(&base);
}

/// FEAT-178: the embedded monitor is the relative build too, so its index also gets the root base,
/// and the shipped config.json (the embedded defaults) is served beside it.
#[test]
fn the_embedded_index_carries_a_root_base_and_its_config() {
    let base = scratch("embedbase");
    let (d, url) = serve_ui(&base, None);
    let page = match ureq::get(&format!("{url}/p/demo/feature/FEAT-1")).call() {
        Ok(resp) => resp.into_string().unwrap(),
        Err(e) => panic!("no embedded monitor (build web/dist first): {e}"),
    };
    assert!(
        page.contains("<base href=\"/\">"),
        "the embedded index must carry a root base: {page}"
    );
    let config: serde_json::Value = serde_json::from_str(
        &ureq::get(&format!("{url}/config.json"))
            .call()
            .unwrap()
            .into_string()
            .unwrap(),
    )
    .expect("config.json is JSON, not the index");
    assert_eq!(config["apiBase"], "/api", "the embedded defaults: {config}");
    assert_eq!(config["readOnly"], false, "the embedded defaults: {config}");
    drop(d);
    let _ = std::fs::remove_dir_all(&base);
}

/// FEAT-183 (Q1): the daemon promotes with the code repository it was started in, when that
/// folder's marker names the project; started anywhere else, the promotions that need the
/// repository are refused and the board does not move.
#[test]
fn promote_through_the_daemon_uses_the_repository_it_was_started_in() {
    // Outside the build tree, never under CARGO_TARGET_TMPDIR: that is inside this repository,
    // whose own marker `init` and the daemon would find by walking up — and the test would write
    // to the real board.
    let base = std::env::temp_dir().join(format!("kanbanr-promote-daemon-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let home = base.join("home");
    let work = base.join("code").join("shop");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(&work).unwrap();

    let git = |args: &[&str]| {
        let o = Command::new("git")
            .args(args)
            .current_dir(&work)
            .env("HOME", &home)
            .output()
            .expect("run git");
        assert!(
            o.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&o.stderr)
        );
        String::from_utf8_lossy(&o.stdout).trim().to_string()
    };
    let kanbanr = |args: &[&str]| {
        let o = cli_cmd()
            .args(args)
            .current_dir(&work)
            .env("HOME", &home)
            .env_remove("KANBANR_DATA_DIR")
            .env_remove("KANBANR_PROJECT")
            .env_remove("KANBANR_SERVER_URL")
            .stdin(std::process::Stdio::null())
            .output()
            .expect("run cli");
        assert!(
            o.status.success(),
            "cmd {args:?}: {}",
            String::from_utf8_lossy(&o.stderr)
        );
        String::from_utf8_lossy(&o.stdout).trim().to_string()
    };
    git(&["init", "-q", "-b", "main"]);
    git(&["config", "user.name", "T"]);
    git(&["config", "user.email", "t@x"]);
    git(&["commit", "-q", "--allow-empty", "-m", "[no-ref] base"]);
    kanbanr(&[
        "init",
        "shop",
        "--author",
        "A",
        "--email",
        "a@x",
        "--no-hooks",
    ]);
    let board = kanbanr(&["where"]);
    // Both sides resolved: macOS's temp dir is a symlink (/var → /private/var) and Windows's can
    // be a short name (RUNNER~1), while kanbanr reports the board's real path (FEAT-208).
    assert!(
        std::fs::canonicalize(&board)
            .unwrap()
            .starts_with(std::fs::canonicalize(&base).unwrap()),
        "the scratch board must be the test's own, not {board}"
    );
    kanbanr(&["config", "cadence", "--releases", "on"]);
    kanbanr(&["release", "add", "v1.0.0"]);
    kanbanr(&["release", "add", "v2.0.0"]);
    // A release with nothing planned into it is never promoted (FEAT-212 R-17).
    kanbanr(&["milestone", "add", "--name", "M", "--code", "MS-001"]);
    for (code, version) in [("FEAT-001", "v1.0.0"), ("FEAT-002", "v2.0.0")] {
        kanbanr(&[
            "feature",
            "add",
            "--title",
            &format!("Ships in {version}"),
            "--milestone",
            "MS-001",
        ]);
        kanbanr(&["move", code, "In Progress"]);
        kanbanr(&["move", code, "Completed"]);
        kanbanr(&["release", "plan", version, code]);
    }

    let start = |dir: &std::path::Path| -> (Daemon, String) {
        let port = free_port();
        let child = cli_cmd()
            .args([
                "serve",
                "--allow-writes",
                "--bind",
                &format!("127.0.0.1:{port}"),
            ])
            .current_dir(dir)
            .env("HOME", &home)
            .env("KANBANR_DATA_DIR", &board)
            .spawn()
            .expect("spawn kanbanr serve");
        let daemon = Daemon(child);
        let url = format!("http://127.0.0.1:{port}");
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            if Instant::now() > deadline {
                panic!("daemon did not become ready");
            }
            match ureq::get(&format!("{url}/api/projects")).call() {
                Ok(_) | Err(ureq::Error::Status(_, _)) => break,
                Err(_) => std::thread::sleep(Duration::from_millis(100)),
            }
        }
        (daemon, url)
    };
    // The status and body of a promotion, whichever way it went.
    let promote = |url: &str, version: &str| -> (u16, String) {
        match ureq::post(&format!(
            "{url}/api/write/projects/shop/releases/{version}/promote"
        ))
        .set("content-type", "application/json")
        .set("x-kanbanr-token", &page_token(url))
        .send_string(r#"{"stage": "candidate", "by": "A"}"#)
        {
            Ok(r) => (r.status(), r.into_string().unwrap()),
            Err(ureq::Error::Status(code, r)) => (code, r.into_string().unwrap()),
            Err(e) => panic!("no answer from the daemon: {e}"),
        }
    };

    // Started in the project folder: the branch is made in that repository.
    {
        let (_daemon, url) = start(&work);
        let (status, made) = promote(&url, "v1.0.0");
        assert_eq!(status, 200, "promote through the daemon: {made}");
        assert!(
            made.contains("\"branch_created\":\"release/v1.0.0\""),
            "{made}"
        );
        assert_eq!(
            git(&["rev-parse", "release/v1.0.0"]),
            git(&["rev-parse", "main"])
        );
    }

    // Started elsewhere: refused, saying where to run it, and nothing moves.
    {
        let (_daemon, url) = start(&base);
        let (status, why) = promote(&url, "v2.0.0");
        assert_eq!(
            status, 400,
            "a promotion with no code repository is refused"
        );
        assert!(why.contains("use the CLI from the project folder"), "{why}");
        let releases = ureq::get(&format!("{url}/api/projects/shop/releases"))
            .call()
            .unwrap()
            .into_string()
            .unwrap();
        let releases: serde_json::Value = serde_json::from_str(&releases).unwrap();
        // The list is newest first (DEF-034): the release under test is picked by its version.
        let v2 = releases
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["version"] == "v2.0.0")
            .unwrap_or_else(|| panic!("v2.0.0 is listed: {releases}"));
        assert!(v2.get("stage").is_none(), "{releases}");
    }
    let _ = std::fs::remove_dir_all(&base);
}

/// A scratch code repository with its own board, releases on and `v1.0.0` planned (FEAT-185). Under
/// the system temp folder, never inside this repository. Returns the home, the code folder, and the
/// board folder.
fn release_scratch(base: &std::path::Path) -> (PathBuf, PathBuf, PathBuf) {
    let _ = std::fs::remove_dir_all(base);
    let home = base.join("home");
    let work = base.join("code").join("shop");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(&work).unwrap();
    let git = |args: &[&str]| {
        let o = Command::new("git")
            .args(args)
            .current_dir(&work)
            .env("HOME", &home)
            .output()
            .expect("run git");
        assert!(
            o.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&o.stderr)
        );
    };
    git(&["init", "-q", "-b", "main"]);
    git(&["config", "user.name", "T"]);
    git(&["config", "user.email", "t@x"]);
    git(&["commit", "-q", "--allow-empty", "-m", "[no-ref] base"]);
    let run = |args: &[&str]| release_cli(&home, &work, args);
    run(&[
        "init",
        "shop",
        "--author",
        "A",
        "--email",
        "a@x",
        "--no-hooks",
    ]);
    let board = PathBuf::from(run(&["where"]));
    // Both sides resolved, as above (FEAT-208).
    assert!(
        std::fs::canonicalize(&board)
            .unwrap()
            .starts_with(std::fs::canonicalize(base).unwrap()),
        "the scratch board must be the test's own, not {}",
        board.display()
    );
    // The git model stays off: DEF-042 turns it on with the first releases choice, and these tests
    // are about the plain release path (as DEF-048 found for local_mode.rs).
    run(&[
        "config",
        "cadence",
        "--releases",
        "on",
        "--git-model",
        "off",
    ]);
    // The four stages the expectations assume, not the recommended ones (FTR-020).
    run(&[
        "config",
        "cadence",
        "--release-stages",
        "candidate,test,staging,production",
    ]);
    run(&["release", "add", "v1.0.0"]);
    // A release with nothing planned into it is never promoted (FEAT-212 R-17): one finished item.
    run(&["milestone", "add", "--name", "M", "--code", "MS-001"]);
    run(&[
        "feature",
        "add",
        "--title",
        "Ships in v1.0.0",
        "--milestone",
        "MS-001",
    ]);
    run(&["move", "FEAT-001", "In Progress"]);
    run(&["move", "FEAT-001", "Completed"]);
    run(&["release", "plan", "v1.0.0", "FEAT-001"]);
    (home, work, board)
}

fn release_cli(home: &std::path::Path, work: &std::path::Path, args: &[&str]) -> String {
    let o = cli_cmd()
        .args(args)
        .current_dir(work)
        .env("HOME", home)
        .env_remove("KANBANR_DATA_DIR")
        .env_remove("KANBANR_PROJECT")
        .env_remove("KANBANR_SERVER_URL")
        .stdin(std::process::Stdio::null())
        .output()
        .expect("run cli");
    assert!(
        o.status.success(),
        "cmd {args:?}: {}",
        String::from_utf8_lossy(&o.stderr)
    );
    String::from_utf8_lossy(&o.stdout).trim().to_string()
}

/// A board's releases.yaml, with each stage change's time cleared: two promotions made a moment
/// apart are the same promotion.
fn releases_yaml(board: &std::path::Path) -> kanbanr_core::yaml::Value {
    let text = std::fs::read_to_string(board.join("projects").join("shop").join("releases.yaml"))
        .expect("releases.yaml");
    let mut v: kanbanr_core::yaml::Value = kanbanr_core::yaml::from_str(&text).unwrap();
    for release in v.as_array_mut().unwrap() {
        if let Some(stages) = release.get_mut("stages").and_then(|s| s.as_array_mut()) {
            for change in stages {
                change["at"] = kanbanr_core::yaml::Value::String(String::new());
                // The monitor and the CLI name different origins (DEF-028); the rest is the same.
                change["origin"] = kanbanr_core::yaml::Value::String(String::new());
            }
        }
    }
    v
}

/// FEAT-185 R-2: the monitor's Promote, posted to a writes-enabled daemon started in the code
/// repository, makes the release branch and leaves releases.yaml exactly as `kanbanr release
/// promote` leaves it on a twin board.
#[test]
fn monitor_promote_matches_cli() {
    let root = std::env::temp_dir().join(format!("kanbanr-monitor-promote-{}", std::process::id()));
    let (home, work, board) = release_scratch(&root.join("monitor"));
    let (twin_home, twin_work, twin_board) = release_scratch(&root.join("cli"));

    // The CLI, on the twin.
    release_cli(&twin_home, &twin_work, &["release", "promote", "v1.0.0"]);

    // The monitor: the Promote button posts the next stage, as the board's identity.
    let port = free_port();
    let child = cli_cmd()
        .args([
            "serve",
            "--allow-writes",
            "--bind",
            &format!("127.0.0.1:{port}"),
        ])
        .current_dir(&work)
        .env("HOME", &home)
        .env("KANBANR_DATA_DIR", &board)
        .spawn()
        .expect("spawn kanbanr serve");
    let _daemon = Daemon(child);
    let url = format!("http://127.0.0.1:{port}");
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        assert!(Instant::now() < deadline, "daemon did not become ready");
        match ureq::get(&format!("{url}/api/projects")).call() {
            Ok(_) | Err(ureq::Error::Status(_, _)) => break,
            Err(_) => std::thread::sleep(Duration::from_millis(100)),
        }
    }
    let made = match ureq::post(&format!(
        "{url}/api/write/projects/shop/releases/v1.0.0/promote"
    ))
    .set("content-type", "application/json")
    .set("x-kanbanr-token", &page_token(&url))
    .send_string(r#"{"stage": "candidate", "by": "A"}"#)
    {
        Ok(r) => r.into_string().unwrap(),
        Err(e) => panic!("promote through the daemon: {e}"),
    };
    assert!(
        made.contains("\"branch_created\":\"release/v1.0.0\""),
        "{made}"
    );
    let branch = Command::new("git")
        .args(["rev-parse", "--verify", "-q", "release/v1.0.0"])
        .current_dir(&work)
        .env("HOME", &home)
        .output()
        .unwrap();
    assert!(
        branch.status.success(),
        "the release branch is made in the daemon's repository"
    );

    let monitor = releases_yaml(&board);
    assert_eq!(monitor[0]["stage"], "candidate", "{monitor:?}");
    assert_eq!(
        monitor,
        releases_yaml(&twin_board),
        "the monitor's promotion is the CLI's"
    );
    let _ = std::fs::remove_dir_all(&root);
}

/// FEAT-213 R-2: a read-only daemon started in the project's code repository answers the git
/// model and git doctor from that repository; started anywhere else, it answers as the CLI does
/// outside one.
#[test]
fn daemon_serves_git_model_with_its_repository() {
    let root =
        std::env::temp_dir().join(format!("kanbanr-git-model-daemon-{}", std::process::id()));
    // A releases-only project: its line is the integration branch. The board is asserted to be
    // the scratch one by `release_scratch`.
    let (home, work, board) = release_scratch(&root);

    let start = |dir: &std::path::Path| -> (Daemon, String) {
        let port = free_port();
        let child = cli_cmd()
            .args(["serve", "--bind", &format!("127.0.0.1:{port}")])
            .current_dir(dir)
            .env("HOME", &home)
            .env("KANBANR_DATA_DIR", &board)
            .spawn()
            .expect("spawn kanbanr serve");
        let daemon = Daemon(child);
        let url = format!("http://127.0.0.1:{port}");
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            assert!(Instant::now() < deadline, "daemon did not become ready");
            match ureq::get(&format!("{url}/api/projects")).call() {
                Ok(_) | Err(ureq::Error::Status(_, _)) => break,
                Err(_) => std::thread::sleep(Duration::from_millis(100)),
            }
        }
        (daemon, url)
    };
    let get = |url: &str| -> (u16, String) {
        match ureq::get(url).call() {
            Ok(r) => (r.status(), r.into_string().unwrap()),
            Err(ureq::Error::Status(code, r)) => (code, r.into_string().unwrap()),
            Err(e) => panic!("no answer from the daemon: {e}"),
        }
    };

    // Started in the project folder: the model, with the repository's facts.
    {
        let (_daemon, url) = start(&work);
        let (status, body) = get(&format!("{url}/api/projects/shop/git/model"));
        assert_eq!(status, 200, "the git model through the daemon: {body}");
        let model: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!(model["line"], "integration", "{model}");
        assert_eq!(model["facts"]["main"], "main", "{model}");
        let (status, body) = get(&format!("{url}/api/projects/shop/git/doctor"));
        assert_eq!(status, 200, "git doctor through the daemon: {body}");
        assert!(
            serde_json::from_str::<serde_json::Value>(&body)
                .unwrap()
                .is_array()
        );
        let (status, body) = get(&format!("{url}/api/projects/shop/guards"));
        assert_eq!(status, 200, "the guard rails through the daemon: {body}");
        let guards: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert!(guards["commits"]["hooks_installed"].is_null(), "{guards}");
    }

    // Started elsewhere: no repository, so the git model is refused as the CLI refuses it outside
    // one, while the cadence preview and the guard rails still answer.
    {
        let (_daemon, url) = start(&root);
        let (status, why) = get(&format!("{url}/api/projects/shop/git/model"));
        assert_eq!(status, 400, "no code repository: {why}");
        assert!(why.contains("run it from the project folder"), "{why}");
        let (status, body) = get(&format!(
            "{url}/api/projects/shop/git/model?sprints=off&releases=on"
        ));
        assert_eq!(status, 200, "the preview needs no repository: {body}");
        let (status, body) = get(&format!("{url}/api/projects/shop/guards"));
        assert_eq!(status, 200, "{body}");
    }
    let _ = std::fs::remove_dir_all(&root);
}

/// FEAT-212 R-12: a daemon started in the project folder plans a release's next step from that
/// repository, and the promotion the monitor then posts — with the release tip the plan showed —
/// takes exactly the steps the plan named. Started anywhere else, the plan says it needs the
/// repository and is not ready.
#[test]
fn release_plan_route_matches_promote() {
    let root = std::env::temp_dir().join(format!("kanbanr-plan-route-{}", std::process::id()));
    // The board is asserted to be the scratch one by `release_scratch`.
    let (home, work, board) = release_scratch(&root);
    let start = |dir: &std::path::Path| -> (Daemon, String) {
        let port = free_port();
        let child = cli_cmd()
            .args([
                "serve",
                "--allow-writes",
                "--bind",
                &format!("127.0.0.1:{port}"),
            ])
            .current_dir(dir)
            .env("HOME", &home)
            .env("KANBANR_DATA_DIR", &board)
            .spawn()
            .expect("spawn kanbanr serve");
        let daemon = Daemon(child);
        let url = format!("http://127.0.0.1:{port}");
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            assert!(Instant::now() < deadline, "daemon did not become ready");
            match ureq::get(&format!("{url}/api/projects")).call() {
                Ok(_) | Err(ureq::Error::Status(_, _)) => break,
                Err(_) => std::thread::sleep(Duration::from_millis(100)),
            }
        }
        (daemon, url)
    };
    let get = |url: &str| -> serde_json::Value {
        match ureq::get(url).call() {
            Ok(r) => serde_json::from_str(&r.into_string().unwrap()).unwrap(),
            Err(e) => panic!("no plan from the daemon: {e}"),
        }
    };

    {
        let (_daemon, url) = start(&work);
        let plan = get(&format!(
            "{url}/api/projects/shop/releases/v1.0.0/plan?fetch=1"
        ));
        assert_eq!(plan["button"], "Promote v1.0.0 to candidate", "{plan}");
        assert_eq!(plan["ready"], true, "{plan}");
        assert_eq!(plan["repo"], true, "{plan}");
        assert_eq!(
            plan["steps"][0]["does"], "makes release/v1.0.0 from main",
            "{plan}"
        );
        let body = serde_json::json!({
            "stage": plan["to"],
            "by": "A",
            "expect": plan["release_tip"],
        });
        let done: serde_json::Value = match ureq::post(&format!(
            "{url}/api/write/projects/shop/releases/v1.0.0/promote"
        ))
        .set("content-type", "application/json")
        .set("x-kanbanr-token", &page_token(&url))
        .send_string(&body.to_string())
        {
            Ok(r) => serde_json::from_str(&r.into_string().unwrap()).unwrap(),
            Err(e) => panic!("promote through the daemon: {e}"),
        };
        let planned: Vec<&serde_json::Value> = plan["steps"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|s| s["noop"] == false)
            .collect();
        let taken: Vec<&serde_json::Value> = done["steps"].as_array().unwrap().iter().collect();
        assert_eq!(
            taken, planned,
            "the promotion took the steps the plan named"
        );
        assert_eq!(done["branch_created"], "release/v1.0.0");
        assert_eq!(
            done["next"],
            "next: `kanbanr release promote v1.0.0` (Promote v1.0.0 to test)"
        );
        let next = get(&format!("{url}/api/projects/shop/releases/v1.0.0/plan"));
        assert_eq!(next["button"], "Promote v1.0.0 to test", "{next}");
        assert_eq!(releases_yaml(&board)[0]["stage"], "candidate");
    }

    // Started elsewhere: no repository, and the cut cannot be planned ready.
    {
        let (_daemon, url) = start(&root);
        let plan = get(&format!(
            "{url}/api/projects/shop/releases/v1.0.0/plan?stage=production"
        ));
        assert_eq!(plan["repo"], false, "{plan}");
        assert_eq!(plan["ready"], false, "{plan}");
        assert_eq!(plan["button"], "Cut v1.0.0", "{plan}");
        assert!(
            plan["missing"][0]
                .as_str()
                .unwrap()
                .contains("needs the code repository"),
            "{plan}"
        );
    }
    let _ = std::fs::remove_dir_all(&root);
}

/// FEAT-216: a write-enabled daemon started in the project folder reads a release's notes from
/// its repository and commits the text the monitor saves onto release/<V>, nothing checked out.
#[test]
fn release_notes_route_reads_and_saves_with_the_daemons_repository() {
    let root = std::env::temp_dir().join(format!("kanbanr-notes-route-{}", std::process::id()));
    // The board is asserted to be the scratch one by `release_scratch`.
    let (home, work, board) = release_scratch(&root);
    let run = |args: &[&str]| release_cli(&home, &work, args);
    run(&[
        "config",
        "release-stage",
        "candidate",
        "--on-enter",
        "branch,prepare",
    ]);
    run(&[
        "config",
        "release-prepare",
        "--notes",
        "docs/releases/{version}.md",
    ]);
    run(&["release", "promote", "v1.0.0"]);
    let port = free_port();
    let child = cli_cmd()
        .args([
            "serve",
            "--allow-writes",
            "--bind",
            &format!("127.0.0.1:{port}"),
        ])
        .current_dir(&work)
        .env("HOME", &home)
        .env("KANBANR_DATA_DIR", &board)
        .spawn()
        .expect("spawn kanbanr serve");
    let _daemon = Daemon(child);
    let url = format!("http://127.0.0.1:{port}");
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        assert!(Instant::now() < deadline, "daemon did not become ready");
        match ureq::get(&format!("{url}/api/projects")).call() {
            Ok(_) | Err(ureq::Error::Status(_, _)) => break,
            Err(_) => std::thread::sleep(Duration::from_millis(100)),
        }
    }
    let notes_url = format!("{url}/api/projects/shop/releases/v1.0.0/notes");
    let notes: serde_json::Value = match ureq::get(&notes_url).call() {
        Ok(r) => serde_json::from_str(&r.into_string().unwrap()).unwrap(),
        Err(e) => panic!("no notes from the daemon: {e}"),
    };
    assert_eq!(notes["path"], "docs/releases/v1.0.0.md", "{notes}");
    assert_eq!(notes["editable"], true, "{notes}");
    assert!(notes["text"].as_str().unwrap().contains("# v1.0.0"));

    let body = serde_json::json!({ "text": "# v1.0.0\n\nFrom the monitor.\n", "by": "A" });
    let saved: serde_json::Value = match ureq::put(&format!(
        "{url}/api/write/projects/shop/releases/v1.0.0/notes"
    ))
    .set("content-type", "application/json")
    .set("x-kanbanr-token", &page_token(&url))
    .send_string(&body.to_string())
    {
        Ok(r) => serde_json::from_str(&r.into_string().unwrap()).unwrap(),
        Err(e) => panic!("save through the daemon: {e}"),
    };
    let tip = Command::new("git")
        .args(["rev-parse", "release/v1.0.0"])
        .current_dir(&work)
        .output()
        .unwrap();
    let tip = String::from_utf8(tip.stdout).unwrap();
    assert_eq!(saved["sha"], tip.trim(), "{saved}");
    assert_eq!(saved["notes"]["text"], "# v1.0.0\n\nFrom the monitor.\n");
    assert!(
        !work.join("docs/releases/v1.0.0.md").exists(),
        "nothing checked out"
    );
    let _ = std::fs::remove_dir_all(&root);
}

/// DEF-024: the monitor's own page writes with the token it was given and its own origin, and a
/// sign-off it sends that way is recorded as the CLI would record it. The same request without the
/// token is refused and records nothing.
#[test]
fn writes_from_the_page_record_a_signoff() {
    let base = std::env::temp_dir().join(format!("kanbanr-page-write-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let data = base.join("data");
    let home = base.join("home");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(&data).unwrap();
    let run = |args: &[&str]| {
        let o = cli_cmd()
            .args(args)
            .env("HOME", &home)
            .env("KANBANR_DATA_DIR", &data)
            .env_remove("KANBANR_SERVER_URL")
            .output()
            .expect("run cli");
        assert!(
            o.status.success(),
            "cmd {args:?}: {}",
            String::from_utf8_lossy(&o.stderr)
        );
    };
    let p = ["--project", "demo"];
    run(&["identity", "--name", "Tester", "--email", "t@example.com"]);
    run(&[&p[..], &["project", "init", "demo"][..]].concat());
    run(&[&p[..], &["config", "method", "--off"][..]].concat());
    run(&[
        &p[..],
        &["milestone", "add", "--name", "M", "--code", "MS-1"][..],
    ]
    .concat());
    run(&[
        &p[..],
        &["feature", "add", "--title", "Cart", "--milestone", "MS-1"][..],
    ]
    .concat());

    let def = base.join("def.yaml");
    std::fs::write(
        &def,
        "statement: Keep a cart for 7 days\n\
         requirements:\n  - kind: functional\n    text: \"THE SYSTEM SHALL retain the cart.\"\n\
         \x20   tests:\n      - name: cart::retains\n        kind: unit\n        state: planned\n",
    )
    .unwrap();
    run(&[
        &p[..],
        &[
            "feature",
            "define",
            "FEAT-001",
            "--file",
            def.to_str().unwrap(),
        ][..],
    ]
    .concat());

    let port = free_port();
    let child = cli_cmd()
        .args([
            "serve",
            "--bind",
            &format!("127.0.0.1:{port}"),
            "--allow-writes",
        ])
        .env("HOME", &home)
        .env("KANBANR_DATA_DIR", &data)
        .spawn()
        .expect("spawn kanbanr serve");
    let _daemon = Daemon(child);
    let url = format!("http://127.0.0.1:{port}");
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        assert!(Instant::now() < deadline, "daemon did not become ready");
        match ureq::get(&format!("{url}/api/projects")).call() {
            Ok(_) | Err(ureq::Error::Status(_, _)) => break,
            Err(_) => std::thread::sleep(Duration::from_millis(100)),
        }
    }
    let signoff = format!("{url}/api/write/projects/demo/features/FEAT-001/signoff/design-review");
    let data_git = |args: &[&str]| -> String {
        let out = Command::new("git")
            .args(args)
            .current_dir(&data)
            .output()
            .expect("run git");
        String::from_utf8_lossy(&out.stdout).to_string()
    };

    // Without the token the page was given, nothing is recorded.
    match ureq::post(&signoff)
        .set("content-type", "application/json")
        .set("origin", &url)
        .send_string(r#"{"by": "reviewed in the monitor"}"#)
    {
        Err(ureq::Error::Status(403, _)) => {}
        other => panic!("a write without the token must be refused: {other:?}"),
    }
    let log = data_git(&["log", "--format=%s"]);
    assert!(!log.contains("sign off design-review"), "{log}");

    // As the page sends it, the sign-off is recorded.
    ureq::post(&signoff)
        .set("content-type", "application/json")
        .set("x-kanbanr-token", &page_token(&url))
        .set("origin", &url)
        .send_string(r#"{"by": "reviewed in the monitor"}"#)
        .expect("sign off as the page does");
    let log = data_git(&["log", "--format=%s"]);
    assert!(log.contains("sign off design-review"), "{log}");

    let _ = std::fs::remove_dir_all(&base);
}

/// A board with one project `demo` over a scratch folder, for the tests of the bind and origin
/// rules (DEF-026). Returns the folder, its home and its data.
fn bind_board(name: &str) -> (PathBuf, PathBuf, PathBuf) {
    let base = scratch(name);
    let (home, data) = (base.join("home"), base.join("data"));
    let run = |args: &[&str]| {
        let o = cli_cmd()
            .args(args)
            .env("HOME", &home)
            .env("KANBANR_DATA_DIR", &data)
            .env_remove("KANBANR_SERVER_URL")
            .output()
            .expect("run cli");
        assert!(
            o.status.success(),
            "cmd {args:?}: {}",
            String::from_utf8_lossy(&o.stderr)
        );
    };
    run(&["identity", "--name", "Tester", "--email", "t@example.com"]);
    run(&["--project", "demo", "project", "init", "demo"]);
    (base, home, data)
}

/// A page with a head, so the monitor can put its token in it.
fn page_dir(base: &std::path::Path) -> String {
    let ui = base.join("dist");
    std::fs::create_dir_all(ui.join("assets")).unwrap();
    std::fs::write(
        ui.join("index.html"),
        "<!doctype html><html><head><title>t</title></head><body></body></html>",
    )
    .unwrap();
    ui.to_str().unwrap().to_string()
}

/// `kanbanr serve --allow-writes` over a bind board with `extra` args and variables, stderr piped.
fn serve_writes(
    home: &std::path::Path,
    data: &std::path::Path,
    bind: &str,
    extra: &[&str],
    vars: &[(&str, &str)],
) -> Child {
    let mut cmd = cli_cmd();
    cmd.args(["serve", "--allow-writes", "--bind", bind])
        .args(extra)
        .env("HOME", home)
        .env("KANBANR_DATA_DIR", data)
        .env_remove("KANBANR_ALLOW_REMOTE_WRITES")
        .env_remove("KANBANR_ALLOWED_ORIGINS")
        .env_remove("KANBANR_ALLOWED_HOSTS")
        .stderr(std::process::Stdio::piped());
    for (k, v) in vars {
        cmd.env(k, v);
    }
    cmd.spawn().expect("spawn kanbanr serve")
}

fn wait_up(url: &str, child: &mut Child) {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        assert!(Instant::now() < deadline, "daemon did not become ready");
        if let Ok(Some(status)) = child.try_wait() {
            panic!("the daemon exited ({status})");
        }
        if ureq::get(&format!("{url}/healthz")).call().is_ok() {
            return;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn board_commits(data: &std::path::Path) -> String {
    let out = Command::new("git")
        .args(["rev-list", "--count", "HEAD"])
        .current_dir(data)
        .output()
        .expect("run git");
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

/// DEF-026 R-2: with the acceptance, a monitor on a reachable bind starts, and says so.
#[test]
fn an_accepted_non_local_bind_starts_and_says_so() {
    use std::io::Read;
    let (base, home, data) = bind_board("remote-accepted");
    let port = free_port();
    let bind = format!("0.0.0.0:{port}");
    let mut child = serve_writes(&home, &data, &bind, &["--allow-remote-writes"], &[]);
    let url = format!("http://127.0.0.1:{port}");
    wait_up(&url, &mut child);
    let mut stderr = child.stderr.take().unwrap();
    let _ = child.kill();
    let _ = child.wait();
    let mut text = String::new();
    stderr.read_to_string(&mut text).unwrap();
    assert!(
        text.contains(&format!("WARNING writes are ON at {bind}")),
        "{text}"
    );
    assert!(text.contains("--allow-remote-writes"), "{text}");
    let _ = std::fs::remove_dir_all(base);
}

/// DEF-026 R-5: `review --ui` has no flag, so a reachable KANBANR_BIND is refused.
// time-budget: the refusal exits within 5 s
#[test]
fn review_ui_on_a_non_local_bind_is_refused() {
    let (base, home, data) = bind_board("review-remote");
    let port = free_port();
    let child = cli_cmd()
        .args(["--project", "demo", "review", "--ui"])
        .env("HOME", &home)
        .env("KANBANR_DATA_DIR", &data)
        .env("KANBANR_BIND", format!("0.0.0.0:{port}"))
        .env_remove("KANBANR_ALLOW_REMOTE_WRITES")
        .env("BROWSER", "true")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .expect("spawn review --ui");
    let start = Instant::now();
    let out = child.wait_with_output().unwrap();
    assert!(start.elapsed() < Duration::from_secs(5), "it did not exit");
    assert!(!out.status.success());
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("KANBANR_ALLOW_REMOTE_WRITES"), "{err}");
    assert!(
        TcpListener::bind(("0.0.0.0", port)).is_ok(),
        "nothing listens on the port"
    );
    let _ = std::fs::remove_dir_all(base);
}

fn create_project_with(url: &str, headers: &[(&str, &str)]) -> u16 {
    let mut req = ureq::post(&format!("{url}/api/write/projects"));
    for (k, v) in headers {
        req = req.set(k, v);
    }
    match req
        .set("content-type", "application/json")
        .send_string(r#"{"name": "other"}"#)
    {
        Ok(r) => r.status(),
        Err(ureq::Error::Status(code, _)) => code,
        Err(e) => panic!("request failed: {e}"),
    }
}

/// DEF-026 R-7: an https origin the person named is accepted with the token.
#[test]
fn a_named_https_origin_is_accepted() {
    let (base, home, data) = bind_board("origin-named");
    let port = free_port();
    let mut child = serve_writes(
        &home,
        &data,
        &format!("127.0.0.1:{port}"),
        &["--ui-dir", &page_dir(&base)],
        &[("KANBANR_ALLOWED_ORIGINS", "https://board.example.com")],
    );
    let url = format!("http://127.0.0.1:{port}");
    wait_up(&url, &mut child);
    let _daemon = Daemon(child);
    let token = page_token(&url);
    let before: u32 = board_commits(&data).parse().unwrap();
    let status = create_project_with(
        &url,
        &[
            ("Origin", "https://board.example.com"),
            ("x-kanbanr-token", &token),
        ],
    );
    assert!((200..300).contains(&status), "status {status}");
    let after: u32 = board_commits(&data).parse().unwrap();
    assert!(after > before, "the write was committed");
    let _ = std::fs::remove_dir_all(base);
}

/// DEF-026 R-8: an origin that was not named is refused, and naming a host does not name one.
#[test]
fn an_https_origin_that_was_not_named_is_refused() {
    let (base, home, data) = bind_board("origin-unnamed");
    let port = free_port();
    let mut child = serve_writes(
        &home,
        &data,
        &format!("127.0.0.1:{port}"),
        &["--ui-dir", &page_dir(&base)],
        &[
            ("KANBANR_ALLOWED_ORIGINS", "https://board.example.com"),
            ("KANBANR_ALLOWED_HOSTS", "other.example.com"),
        ],
    );
    let url = format!("http://127.0.0.1:{port}");
    wait_up(&url, &mut child);
    let _daemon = Daemon(child);
    let token = page_token(&url);
    let before = board_commits(&data);
    let a = create_project_with(
        &url,
        &[
            ("Origin", "https://other.example.com"),
            ("x-kanbanr-token", &token),
        ],
    );
    assert_eq!(a, 403);
    let b = create_project_with(
        &url,
        &[
            ("Host", "other.example.com"),
            ("Origin", "https://other.example.com"),
            ("x-kanbanr-token", &token),
        ],
    );
    assert_eq!(b, 403, "naming a host does not name an origin");
    assert_eq!(board_commits(&data), before);
    let _ = std::fs::remove_dir_all(base);
}

/// DEF-028 R-4: a verdict posted to the monitor is recorded as `monitor`, whatever origin the
/// request claims, and the same verdict again records nothing.
#[test]
fn a_verdict_posted_to_the_monitor_is_recorded_as_monitor() {
    let base = std::env::temp_dir().join(format!("kanbanr-origin-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let data = base.join("data");
    let home = base.join("home");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(&data).unwrap();
    let run = |args: &[&str]| {
        let o = cli_cmd()
            .args(args)
            .env("HOME", &home)
            .env("KANBANR_DATA_DIR", &data)
            .env_remove("KANBANR_SERVER_URL")
            .output()
            .expect("run cli");
        assert!(
            o.status.success(),
            "cmd {args:?}: {}",
            String::from_utf8_lossy(&o.stderr)
        );
    };
    run(&["identity", "--name", "Tester", "--email", "t@example.com"]);
    run(&["--project", "demo", "project", "init", "demo"]);
    run(&["--project", "demo", "config", "method", "--off"]);
    run(&[
        "--project",
        "demo",
        "milestone",
        "add",
        "--name",
        "M",
        "--code",
        "MS-1",
    ]);
    run(&[
        "--project",
        "demo",
        "feature",
        "add",
        "--title",
        "Cart",
        "--milestone",
        "MS-1",
    ]);
    let def = base.join("def.yaml");
    std::fs::write(&def, "statement: Keep a cart for 7 days\n").unwrap();
    run(&[
        "--project",
        "demo",
        "feature",
        "define",
        "FEAT-001",
        "--file",
        def.to_str().unwrap(),
    ]);

    let port = free_port();
    let child = cli_cmd()
        .args([
            "serve",
            "--bind",
            &format!("127.0.0.1:{port}"),
            "--allow-writes",
        ])
        .env("HOME", &home)
        .env("KANBANR_DATA_DIR", &data)
        .spawn()
        .expect("spawn kanbanr serve");
    let _daemon = Daemon(child);
    let url = format!("http://127.0.0.1:{port}");
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        if Instant::now() > deadline {
            panic!("daemon did not become ready");
        }
        match ureq::get(&format!("{url}/api/projects")).call() {
            Ok(_) | Err(ureq::Error::Status(_, _)) => break,
            Err(_) => std::thread::sleep(Duration::from_millis(100)),
        }
    }
    let post = |body: &str| -> String {
        ureq::post(&format!(
            "{url}/api/write/projects/demo/features/FEAT-001/approve"
        ))
        .set("content-type", "application/json")
        .set("x-kanbanr-token", &page_token(&url))
        .send_string(body)
        .expect("approve through the daemon")
        .into_string()
        .unwrap()
    };
    // The request claims a terminal; the monitor's server knows better.
    let first = post(r#"{"by": "Ada", "origin": "terminal"}"#);
    assert!(!first.contains("already_recorded"), "{first}");
    let feature: serde_json::Value = serde_json::from_str(
        &ureq::get(&format!("{url}/api/projects/demo"))
            .call()
            .unwrap()
            .into_string()
            .unwrap(),
    )
    .unwrap();
    let item = feature["features"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["code"] == "FEAT-001")
        .unwrap();
    let approvals = item["definition"]["approvals"].as_array().unwrap();
    assert_eq!(approvals.len(), 1, "{approvals:?}");
    assert_eq!(approvals[0]["origin"], "monitor");
    assert_eq!(item["definition"]["approval"]["origin"], "monitor");
    // The same click again records nothing and says who recorded it first.
    let second = post(r#"{"by": "Ada"}"#);
    assert!(
        second.contains("already_recorded") && second.contains("from the monitor"),
        "{second}"
    );
}

/// R-8: `kanbanr serve` started in the scratch repository answers both routes with the bytes the
/// CLI prints; an unavailable position is a 409 and a stray parameter a 400.
#[test]
fn the_daemon_serves_the_position_and_the_docs_view() {
    let base = std::env::temp_dir().join(format!("kanbanr-view-pos-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let home = base.join("home");
    let work = base.join("code").join("shop");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(work.join("docs")).unwrap();
    let git = |args: &[&str]| {
        let o = Command::new("git")
            .args(args)
            .current_dir(&work)
            .env("HOME", &home)
            .output()
            .expect("run git");
        assert!(o.status.success(), "git {args:?}");
        String::from_utf8_lossy(&o.stdout).trim().to_string()
    };
    let kanbanr = |args: &[&str]| release_cli(&home, &work, args);
    git(&["init", "-q", "-b", "main"]);
    git(&["config", "user.name", "T"]);
    git(&["config", "user.email", "t@x"]);
    git(&["config", "core.autocrlf", "false"]);
    std::fs::write(work.join("docs/a.md"), "# A\n").unwrap();
    kanbanr(&[
        "init",
        "shop",
        "--author",
        "A",
        "--email",
        "a@x",
        "--no-hooks",
    ]);
    let board = kanbanr(&["where"]);
    assert!(
        std::fs::canonicalize(&board)
            .unwrap()
            .starts_with(std::fs::canonicalize(&base).unwrap()),
        "the scratch board must be the test's own, not {board}"
    );
    git(&["add", "-A"]);
    git(&["commit", "-q", "--no-verify", "-m", "[no-ref] docs"]);
    let head = git(&["rev-parse", "HEAD"]);

    let port = free_port();
    let child = cli_cmd()
        .args(["serve", "--bind", &format!("127.0.0.1:{port}")])
        .current_dir(&work)
        .env("HOME", &home)
        .env("KANBANR_DATA_DIR", &board)
        .spawn()
        .expect("spawn kanbanr serve");
    let _daemon = Daemon(child);
    let url = format!("http://127.0.0.1:{port}");
    let deadline = Instant::now() + Duration::from_secs(20);
    while ureq::get(&format!("{url}/api/projects")).call().is_err() {
        assert!(Instant::now() < deadline, "daemon did not become ready");
        std::thread::sleep(Duration::from_millis(100));
    }
    let get = |path: &str| -> (u16, String) {
        match ureq::get(&format!("{url}/api{path}")).call() {
            Ok(r) => (r.status(), r.into_string().unwrap()),
            Err(ureq::Error::Status(c, r)) => (c, r.into_string().unwrap()),
            Err(e) => panic!("no answer: {e}"),
        }
    };
    let (status, pos) = get("/projects/shop/position");
    assert_eq!(status, 200, "{pos}");
    assert_eq!(pos, kanbanr(&["--json", "position"]));
    let v: serde_json::Value = serde_json::from_str(&pos).unwrap();
    assert_eq!(v["live"]["commit"], head.as_str());
    let (status, view) = get("/projects/shop/views/docs?root=docs&max-nodes=60");
    assert_eq!(status, 200, "{view}");
    assert_eq!(view, kanbanr(&["--json", "view", "docs"]));
    let (status, same) = get(&format!("/projects/shop/views/docs?at={head}"));
    assert_eq!(status, 200);
    assert_eq!(same, view);
    let (status, why) = get(&format!("/projects/shop/views/docs?at={}", "1".repeat(40)));
    assert_eq!(status, 409, "{why}");
    assert!(why.contains("is not here: this checkout is at"), "{why}");
    assert_eq!(get("/projects/shop/views/docs?at=zz").0, 400);
    assert_eq!(get("/projects/shop/views/docs?rooot=docs").0, 400);
    assert_eq!(get("/projects/shop/position?x=1").0, 400);

    // Started outside any repository: 409, and the message says what to do.
    let port2 = free_port();
    let child2 = cli_cmd()
        .args(["serve", "--bind", &format!("127.0.0.1:{port2}")])
        .current_dir(&base)
        .env("HOME", &home)
        .env("KANBANR_DATA_DIR", &board)
        .spawn()
        .expect("spawn kanbanr serve");
    let _daemon2 = Daemon(child2);
    let url2 = format!("http://127.0.0.1:{port2}");
    let deadline = Instant::now() + Duration::from_secs(20);
    while ureq::get(&format!("{url2}/api/projects")).call().is_err() {
        assert!(Instant::now() < deadline, "daemon did not become ready");
        std::thread::sleep(Duration::from_millis(100));
    }
    for route in ["position", "views/docs"] {
        match ureq::get(&format!("{url2}/api/projects/shop/{route}")).call() {
            Err(ureq::Error::Status(code, r)) => {
                assert_eq!(code, 409, "{route}");
                assert_eq!(
                    r.into_string().unwrap(),
                    "no checkout on this machine: a view needs the code repository (start `kanbanr serve` from the project folder) or a saved snapshot (FTR-016)"
                );
            }
            other => panic!("{route}: expected a 409, got {other:?}"),
        }
    }
    let _ = std::fs::remove_dir_all(&base);
}

/// FTR-036: `/api/meta` carries the running build and says when the board was last written by a
/// newer kanbanr than the daemon runs.
#[test]
fn the_meta_route_reports_a_newer_writer_than_the_running_monitor() {
    let base = std::env::temp_dir().join(format!("kanbanr-meta-writer-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let data = base.join("data");
    let home = base.join("home");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(&data).unwrap();
    // The board is this test's own, never the repository's (L-41).
    assert!(
        std::fs::canonicalize(&data)
            .unwrap()
            .starts_with(std::fs::canonicalize(std::env::temp_dir()).unwrap())
    );

    let port = free_port();
    let child = cli_cmd()
        .args(["serve", "--bind", &format!("127.0.0.1:{port}")])
        .env("HOME", &home)
        .env("KANBANR_DATA_DIR", &data)
        .spawn()
        .expect("spawn kanbanr serve");
    let _daemon = Daemon(child);
    let url = format!("http://127.0.0.1:{port}");
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        if Instant::now() > deadline {
            panic!("daemon did not become ready");
        }
        match ureq::get(&format!("{url}/api/meta")).call() {
            Ok(_) | Err(ureq::Error::Status(_, _)) => break,
            Err(_) => std::thread::sleep(Duration::from_millis(100)),
        }
    }
    let meta = || -> serde_json::Value {
        serde_json::from_str(
            &ureq::get(&format!("{url}/api/meta"))
                .call()
                .unwrap()
                .into_string()
                .unwrap(),
        )
        .unwrap()
    };

    // No record: the build is shown, nothing warns.
    let m = meta();
    assert_eq!(m["version"], env!("CARGO_PKG_VERSION"));
    assert!(m["commit"].is_string(), "{m}");
    assert!(m["board_writer"].is_null(), "{m}");
    assert_eq!(m["writer_newer"], false);

    // An older writer does not warn.
    std::fs::write(
        data.join("writer.yaml"),
        "version: 0.0.1\ncommit: abc1234\nat: 2026-01-01T00:00:00Z\n",
    )
    .unwrap();
    let m = meta();
    assert_eq!(m["board_writer"]["version"], "0.0.1");
    assert_eq!(m["writer_newer"], false);

    // A newer one does.
    std::fs::write(
        data.join("writer.yaml"),
        "version: 99.0.0\ncommit: def5678\nat: 2026-11-13T09:12:00Z\n",
    )
    .unwrap();
    let m = meta();
    assert_eq!(m["board_writer"]["version"], "99.0.0");
    assert_eq!(m["board_writer"]["commit"], "def5678");
    assert_eq!(m["writer_newer"], true);

    let _ = std::fs::remove_dir_all(&base);
}

/// FTR-058 R-9: the timings routes answer what the functions derive from the kept runs: each of an
/// item's tests' last duration (and every test's with no code), and the slowest and slowing report
/// against the newest shipped release, `top` capped at 100, all over the runs since the baseline
/// (R-11: a test timed only before them, `c`, has no timing yet). Both are reads, served read-only.
#[test]
fn the_timings_routes_answer_last_durations_and_the_report() {
    use kanbanr_core::models::{FeatureDefinition, Requirement, TestRef};
    use kanbanr_core::timings::{self, TimingRow, TimingRun};

    let base = scratch("timings");
    let data = base.join("data");
    // The board is this test's own, under the system temp folder (L-41).
    // path-compare: ok, the L-41 guard: the scratch folder is built from the same unresolved temp_dir()
    assert!(data.starts_with(std::env::temp_dir()));
    let run = |args: &[&str]| {
        let o = cli_cmd()
            .args(args)
            .env("HOME", base.join("home"))
            .env("KANBANR_DATA_DIR", &data)
            .env_remove("KANBANR_SERVER_URL")
            .output()
            .expect("run cli");
        assert!(
            o.status.success(),
            "cmd {args:?}: {}",
            String::from_utf8_lossy(&o.stderr)
        );
    };
    run(&["identity", "--name", "Tester", "--email", "t@example.com"]);
    run(&["--project", "demo", "project", "init", "demo"]);
    run(&[
        "--project",
        "demo",
        "milestone",
        "add",
        "--name",
        "M",
        "--code",
        "MS-1",
    ]);
    run(&[
        "--project",
        "demo",
        "feature",
        "add",
        "--title",
        "Login",
        "--milestone",
        "MS-1",
    ]);

    let store = kanbanr_core::Store::new(data.clone());
    let code = store.load_meta("demo").unwrap().features[0].code.clone();
    let test = |name: &str, kind: &str| TestRef {
        name: name.into(),
        kind: kind.into(),
        ..TestRef::default()
    };
    store
        .set_feature_definition(
            "demo",
            &code,
            Some(FeatureDefinition {
                statement: "Login works".into(),
                requirements: vec![Requirement {
                    id: "R-1".into(),
                    text: "WHEN a person logs in THE SYSTEM SHALL let them in".into(),
                    tests: vec![
                        test("a", "unit"),
                        test("b", "unit"),
                        test("manual: m reads clearly", "manual"),
                    ],
                    ..Requirement::default()
                }],
                ..FeatureDefinition::default()
            }),
        )
        .unwrap();
    kanbanr_core::dispatch::dispatch(
        &store,
        "PUT",
        "/projects/demo/config/cadence",
        Some(&serde_json::json!({"releases": true})),
    )
    .unwrap();
    std::fs::write(
        data.join("projects").join("demo").join("releases.yaml"),
        "- version: v0.1.0\n  state: shipped\n  shipped_at: 2026-11-10T00:00:00Z\n",
    )
    .unwrap();
    let row = |code: &str, test: &str, ms: u64| TimingRow {
        code: code.into(),
        requirement: "R-1".into(),
        test: test.into(),
        passed: true,
        ms,
        ..TimingRow::default()
    };
    for (at, rows) in [
        // Before the window (the newest run at or before the baseline opens it): not read.
        (
            "2026-11-05T00:00:00Z",
            vec![row(&code, "a", 100), row(&code, "c", 9)],
        ),
        (
            "2026-11-09T00:00:00Z",
            vec![
                row(&code, "a", 120),
                row(&code, "b", 50),
                row("OTHER-9", "z", 7),
            ],
        ),
        ("2026-11-12T00:00:00Z", vec![row(&code, "a", 400)]),
    ] {
        timings::write(
            &store,
            "demo",
            &TimingRun {
                at: at.into(),
                rev: "0123456789abcdef".into(),
                tests: rows,
                ..TimingRun::default()
            },
        )
        .unwrap();
    }

    let (_daemon, url) = serve_ui(&base, None);
    let get = |path: &str| -> serde_json::Value {
        serde_json::from_str(
            &ureq::get(&format!("{url}/api/projects/demo{path}"))
                .call()
                .unwrap_or_else(|e| panic!("GET {path}: {e}"))
                .into_string()
                .unwrap(),
        )
        .unwrap()
    };
    let status = |path: &str| match ureq::get(&format!("{url}/api/projects/demo{path}")).call() {
        Ok(r) => r.status(),
        Err(ureq::Error::Status(s, _)) => s,
        Err(e) => panic!("GET {path}: {e}"),
    };

    // One item: its tracked tests' last durations, newest wins; another item's rows are not in it.
    let item = get(&format!("/timings?code={code}"));
    assert_eq!(
        item,
        serde_json::to_value(timings::last_view(&store, "demo", Some(&code)).unwrap()).unwrap()
    );
    assert_eq!(
        item,
        serde_json::json!({"tests": [
            {"code": code, "requirement": "R-1", "test": "a", "ms": 400, "at": "2026-11-12T00:00:00Z"},
            {"code": code, "requirement": "R-1", "test": "b", "ms": 50, "at": "2026-11-09T00:00:00Z"},
        ]})
    );
    // No code: every test's.
    let all = get("/timings");
    assert_eq!(
        all,
        serde_json::to_value(timings::last_view(&store, "demo", None).unwrap()).unwrap()
    );
    assert_eq!(all["tests"].as_array().unwrap().len(), 3, "{all}");

    // The report, against the newest shipped release.
    let report = get("/timings/report");
    assert_eq!(
        report,
        serde_json::to_value(timings::report_read(&store, "demo", 10).unwrap()).unwrap()
    );
    assert_eq!(report["baseline"]["version"], "v0.1.0");
    assert_eq!(report["runs"], 2, "the window since the baseline: {report}");
    assert_eq!(report["slowest"][0]["test"], "a");
    assert_eq!(report["slowing"].as_array().unwrap().len(), 1, "{report}");
    assert_eq!(report["slowing"][0]["grew_ms"], 280);
    let top1 = get("/timings/report?top=1");
    assert_eq!(top1["slowest"].as_array().unwrap().len(), 1);
    assert_eq!(
        get("/timings/report?top=100000"),
        serde_json::to_value(timings::report_read(&store, "demo", 100).unwrap()).unwrap()
    );

    // A bad top, an unknown parameter or an unknown item is refused.
    assert_eq!(status("/timings/report?top=x"), 400);
    assert_eq!(status("/timings?nope=1"), 400);
    assert_eq!(status("/timings?code=NOPE-404"), 404);

    let _ = std::fs::remove_dir_all(&base);
}

/// A board under the system temp dir with one project, written by the CLI (FTR-040's refusals run
/// against a real board, so the refusal is the flag's and not the folder's). Returns its folder.
fn refusal_board(name: &str) -> PathBuf {
    let base = scratch(name);
    let data = base.join("data");
    assert!(
        // path-compare: ok, the L-41 guard: the scratch folder is built from the same unresolved temp_dir()
        data.starts_with(std::env::temp_dir()),
        "the board is this test's own"
    );
    for args in [
        &["identity", "--name", "Tester", "--email", "t@example.com"][..],
        &["--project", "demo", "project", "init", "demo"][..],
    ] {
        let o = cli_cmd()
            .args(args)
            .env("HOME", base.join("home"))
            .env("KANBANR_DATA_DIR", &data)
            .env_remove("KANBANR_SERVER_URL")
            .output()
            .expect("run cli");
        assert!(
            o.status.success(),
            "cmd {args:?}: {}",
            String::from_utf8_lossy(&o.stderr)
        );
    }
    data
}

/// `kanbanr serve` with `extra` arguments must exit non-zero, saying `message`, having bound
/// nothing: the port it was given stays free (FTR-040).
fn serve_is_refused(data: &std::path::Path, extra: &[&str], message: &str) {
    let port = free_port();
    let bind = format!("127.0.0.1:{port}");
    let mut cmd = cli_cmd();
    cmd.args(["serve", "--bind", &bind, "--board", data.to_str().unwrap()])
        .args(extra);
    let o = cmd
        .env("HOME", data.parent().unwrap().join("home"))
        .env_remove("KANBANR_DATA_DIR")
        .env_remove("KANBANR_SERVER_URL")
        .output()
        .expect("run kanbanr serve");
    let stderr = String::from_utf8_lossy(&o.stderr);
    assert!(!o.status.success(), "serve {extra:?} was not refused");
    assert!(stderr.contains(message), "serve {extra:?}: {stderr}");
    assert!(
        std::net::TcpStream::connect(&bind).is_err(),
        "something answers on {bind} after the refusal"
    );
}

/// FTR-040 R-2: `--board` serves read-only; asking for writes with it is refused before binding.
#[test]
fn serve_with_board_refuses_allow_writes() {
    let data = refusal_board("board-writes");
    let message = "--board serves boards read-only; --allow-writes and --allow-remote-writes are \
                   refused with it";
    serve_is_refused(&data, &["--allow-writes"], message);
    serve_is_refused(&data, &["--allow-remote-writes"], message);
    let _ = std::fs::remove_dir_all(data.parent().unwrap());
}

/// FTR-040 R-3: `--board` names every board the server shows, so `--data-dir` with it is refused
/// before binding.
#[test]
fn serve_with_board_and_data_dir_is_refused() {
    let data = refusal_board("board-datadir");
    let other = data.parent().unwrap().join("other");
    std::fs::create_dir_all(&other).unwrap();
    serve_is_refused(
        &data,
        &["--data-dir", other.to_str().unwrap()],
        "--board and --data-dir cannot be used together: --board names every board this server \
         shows",
    );
    let _ = std::fs::remove_dir_all(data.parent().unwrap());
}

/// FTR-061 R-6: `GET /projects/{p}/plan/flow` answers what `forecast::plan` derives for the scope
/// and options it is given: totals and the critical path in agent-hours, what is ready and what is
/// blocked, and one forecast per lane count. A malformed `scope`, a scope the project does not
/// have, a bad lane list or an unknown parameter is `Unsupported` (400).
#[test]
fn the_plan_flow_route_answers_the_forecast() {
    use kanbanr_core::forecast::{self, ForecastOptions, PlanScope};
    use kanbanr_core::store::TaskFields;

    let base = scratch("planflow");
    let data = base.join("data");
    // The board is this test's own, under the system temp folder (L-41).
    // path-compare: ok, the L-41 guard: the scratch folder is built from the same unresolved temp_dir()
    assert!(data.starts_with(std::env::temp_dir()));
    let run = |args: &[&str]| {
        let o = cli_cmd()
            .args(args)
            .env("HOME", base.join("home"))
            .env("KANBANR_DATA_DIR", &data)
            .env_remove("KANBANR_SERVER_URL")
            .output()
            .expect("run cli");
        assert!(
            o.status.success(),
            "cmd {args:?}: {}",
            String::from_utf8_lossy(&o.stderr)
        );
    };
    run(&["identity", "--name", "Tester", "--email", "t@example.com"]);
    run(&["--project", "demo", "project", "init", "demo"]);
    run(&[
        "--project",
        "demo",
        "milestone",
        "add",
        "--name",
        "M",
        "--code",
        "MS-1",
    ]);
    run(&[
        "--project",
        "demo",
        "feature",
        "add",
        "--title",
        "Login",
        "--milestone",
        "MS-1",
    ]);

    let store = kanbanr_core::Store::new(data.clone());
    let code = store.load_meta("demo").unwrap().features[0].code.clone();
    store
        .add_todo_list("demo", &code, "Build", Some("TL-001".into()))
        .unwrap();
    // T1 (4 h) then T2 (2 h) after it; T3 (1 h) on its own, writing other files.
    for (key, deps, writes, h) in [
        ("T1", vec![], "api/a.rs", 4.0),
        ("T2", vec!["T1".to_string()], "api/b.rs", 2.0),
        ("T3", vec![], "web/c.ts", 1.0),
    ] {
        store
            .add_task(
                "demo",
                &code,
                "TL-001",
                &format!("task {key}"),
                Some(key.into()),
                &TaskFields {
                    depends_on: Some(deps),
                    writes: Some(vec![writes.into()]),
                    estimate_h: Some(Some(h)),
                    ..TaskFields::default()
                },
            )
            .unwrap();
    }
    // At the build stage, so its tasks can start.
    let build = store
        .load_meta("demo")
        .unwrap()
        .config
        .role_status(kanbanr_core::config::Role::Build)
        .expect("a build stage");
    store.move_feature("demo", &code, &build).unwrap();

    let (_daemon, url) = serve_ui(&base, None);
    let get = |path: &str| -> serde_json::Value {
        serde_json::from_str(
            &ureq::get(&format!("{url}/api/projects/demo{path}"))
                .call()
                .unwrap_or_else(|e| panic!("GET {path}: {e}"))
                .into_string()
                .unwrap(),
        )
        .unwrap()
    };
    let status = |path: &str| match ureq::get(&format!("{url}/api/projects/demo{path}")).call() {
        Ok(r) => r.status(),
        Err(ureq::Error::Status(s, _)) => s,
        Err(e) => panic!("GET {path}: {e}"),
    };

    let got = get("/plan/flow?scope=open&lanes=1,4,8&slots=2&build_share=0.25");
    let want = forecast::plan(
        &store,
        "demo",
        &PlanScope::Open,
        &ForecastOptions {
            lanes: vec![1, 4, 8],
            slots: 2,
            build_share: Some(0.25),
        },
        "2026-11-17T00:00:00Z",
    )
    .unwrap();
    assert_eq!(got, serde_json::to_value(&want).unwrap());
    assert_eq!(got["scope"], "open");
    assert_eq!(got["total_h"], 7.0);
    assert_eq!(got["remaining_h"], 7.0);
    assert_eq!(got["critical_h"], 6.0);
    let path: Vec<&str> = got["critical_path"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    assert_eq!(path.len(), 2, "{got}");
    assert!(
        path[0].ends_with("/T1") && path[1].ends_with("/T2"),
        "{path:?}"
    );
    assert_eq!(got["widest"], 2);
    assert_eq!(got["ready"].as_array().unwrap().len(), 2, "{got}");
    assert_eq!(got["blocked"].as_array().unwrap().len(), 1, "{got}");
    assert!(
        got["blocked"][0]["id"].as_str().unwrap().ends_with("/T2"),
        "{got}"
    );
    let finish: Vec<(u64, f64)> = got["forecasts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| {
            (
                f["lanes"].as_u64().unwrap(),
                f["finish_h"].as_f64().unwrap(),
            )
        })
        .collect();
    assert_eq!(finish, vec![(1, 7.0), (4, 6.0), (8, 6.0)]);
    assert_eq!(got["dates"], serde_json::json!([]));

    // With no options the defaults apply: lanes 1, 4 and 8 over every open item.
    let plain = get("/plan/flow");
    assert_eq!(plain["scope"], "open");
    assert_eq!(plain["forecasts"].as_array().unwrap().len(), 3, "{plain}");

    // Refused: a malformed scope, a sprint the project does not have, bad lanes, slots or share,
    // an unknown parameter.
    for bad in [
        "/plan/flow?scope=week",
        "/plan/flow?scope=sprint:",
        "/plan/flow?scope=sprint:SP-404",
        "/plan/flow?lanes=1,x",
        "/plan/flow?lanes=0",
        "/plan/flow?slots=0",
        "/plan/flow?build_share=2",
        "/plan/flow?nope=1",
    ] {
        assert_eq!(status(bad), 400, "{bad}");
    }

    let _ = std::fs::remove_dir_all(&base);
}

/// A board for the Plan view (FTR-043) under the temp dir, dated around the real today, since the
/// daemon reads the clock: `closed` closed sprints, one running (today − 3 .. today + 10) and one
/// planned after it; `shipped` shipped releases, one candidate, one planned 60 days out and one with
/// no target; `items` items spread over `milestones` milestones, every fifth needing the one
/// before it. The first ten items of each sprint are planned into it, and half of those in a
/// closed sprint are finished. Returns the scratch folder and its data folder.
fn plan_board(
    name: &str,
    items: usize,
    closed: usize,
    milestones: usize,
    shipped: usize,
) -> (PathBuf, PathBuf) {
    use kanbanr_core::releases::{Release, ReleaseState, StageChange};
    use kanbanr_core::sprints::{Sprint, SprintState};
    use serde_json::json;
    let base = scratch(name);
    let data = base.join("data");
    // The board is this test's own, under the system temp folder (L-41).
    assert!(
        std::fs::canonicalize(&data)
            .unwrap()
            .starts_with(std::fs::canonicalize(std::env::temp_dir()).unwrap()),
        "a test board lives in the temp dir: {}",
        data.display()
    );
    let store = kanbanr_core::Store::new(data.clone());
    store
        .init_project(
            "shop",
            kanbanr_core::config::ProjectConfig::default_for("shop"),
        )
        .unwrap();
    kanbanr_core::dispatch::dispatch(
        &store,
        "PUT",
        "/projects/shop/config/cadence",
        Some(&json!({"sprints": true, "releases": true, "estimate_unit": "points"})),
    )
    .unwrap();
    let mut ops = Vec::new();
    for m in 1..=milestones {
        ops.push(json!({"op": "milestone.add", "name": format!("Milestone {m}"), "code": format!("M{m}")}));
    }
    let codes: Vec<String> = (1..=items).map(|i| format!("FEAT-{i:03}")).collect();
    for (i, code) in codes.iter().enumerate() {
        let mut op = json!({
            "op": "feature.add",
            "code": code,
            "title": format!("Item {i}"),
            "milestone": format!("M{}", i % milestones + 1),
        });
        if i % 5 == 4 {
            op["depends_on"] = json!([codes[i - 1]]);
        }
        ops.push(op);
    }
    let ops: Vec<kanbanr_core::batch::BatchOp> = ops
        .into_iter()
        .map(|op| serde_json::from_value(op).unwrap())
        .collect();
    store.apply_batch("shop", ops).unwrap();

    let today = kanbanr_core::sprints::today();
    let day = |n: i64| {
        time::Date::from_julian_day(today.to_julian_day() + n as i32)
            .unwrap()
            .to_string()
    };
    let sprint = |n: usize, from: i64, to: i64, state: SprintState| Sprint {
        code: format!("SP-{n:03}"),
        start: day(from),
        end: day(to),
        state,
        ..Default::default()
    };
    let mut sprints: Vec<Sprint> = (0..closed)
        .map(|k| {
            let end = -4 - 14 * (closed - 1 - k) as i64;
            sprint(k + 1, end - 13, end, SprintState::Closed)
        })
        .collect();
    sprints.push(sprint(closed + 1, -3, 10, SprintState::Active));
    sprints.push(sprint(closed + 2, 11, 24, SprintState::Planned));
    let mut releases: Vec<Release> = (0..shipped)
        .map(|k| Release {
            version: format!("v0.{k}.0"),
            state: ReleaseState::Shipped,
            shipped_at: format!("{}T12:00:00Z", day(-60 + 5 * k as i64)),
            ..Default::default()
        })
        .collect();
    releases.push(Release {
        version: format!("v0.{shipped}.0"),
        stage: "candidate".into(),
        target: day(5),
        stages: vec![StageChange {
            stage: "candidate".into(),
            at: format!("{}T10:00:00Z", day(-1)),
            ..Default::default()
        }],
        ..Default::default()
    });
    releases.push(Release {
        version: format!("v0.{}.0", shipped + 1),
        target: day(60),
        ..Default::default()
    });
    releases.push(Release {
        version: format!("v0.{}.0", shipped + 2),
        ..Default::default()
    });
    let pdir = data.join("projects").join("shop");
    std::fs::write(
        pdir.join("sprints.yaml"),
        kanbanr_core::yaml::to_string(&sprints).unwrap(),
    )
    .unwrap();
    std::fs::write(
        pdir.join("releases.yaml"),
        kanbanr_core::yaml::to_string(&releases).unwrap(),
    )
    .unwrap();
    for (k, s) in sprints.iter().enumerate() {
        for (j, code) in codes.iter().skip(10 * k).take(10).enumerate() {
            store
                .set_feature_sprint("shop", code, Some(s.code.clone()))
                .unwrap();
            store.set_feature_points("shop", code, 2.0).unwrap();
            if s.state == SprintState::Closed && j % 2 == 0 {
                store.move_feature("shop", code, "Scheduled").unwrap();
                store.move_feature("shop", code, "Completed").unwrap();
            }
        }
    }
    (base, data)
}

/// GET `path` under the daemon's API: the status and the body as JSON (or a string).
fn plan_get(url: &str, path: &str) -> (u16, serde_json::Value) {
    let (code, text) = match ureq::get(&format!("{url}/api{path}")).call() {
        Ok(r) => (r.status(), r.into_string().unwrap()),
        Err(ureq::Error::Status(c, r)) => (c, r.into_string().unwrap()),
        Err(e) => panic!("no answer for {path}: {e}"),
    };
    let body = serde_json::from_str(&text).unwrap_or(serde_json::Value::String(text));
    (code, body)
}

/// FTR-043 R-1: through the daemon, the Plan summary counts each tab — sprints, releases and
/// milestones each in one — and opens on Current when something runs; each tab's slice holds what
/// its count says; a row opens to its items; the portfolio has one row for the project.
#[test]
fn the_plan_summary_counts_each_tab() {
    let (base, data) = plan_board("plan-counts", 30, 1, 1, 1);
    let (_daemon, url) = serve_ui(&base, None);
    let (code, s) = plan_get(&url, "/projects/shop/plan/summary");
    assert_eq!(code, 200, "{s}");
    // Current: the running sprint and the candidate. Planned: the next sprint, the release 60
    // days out, the one with no target and the open milestone. Past: the closed sprint and the
    // shipped release.
    assert_eq!(
        (&s["current"], &s["planned"], &s["past"], &s["open"]),
        (
            &serde_json::json!(2),
            &serde_json::json!(4),
            &serde_json::json!(2),
            &serde_json::json!("current")
        ),
        "{s}"
    );
    assert_eq!(
        s["today"],
        serde_json::json!(kanbanr_core::sprints::today().to_string())
    );
    // The same as the core computes.
    let store = kanbanr_core::Store::new(data.clone());
    let core =
        kanbanr_core::planview::summary(&store, "shop", kanbanr_core::sprints::today()).unwrap();
    assert_eq!(s, serde_json::to_value(&core).unwrap());

    for scope in ["current", "planned", "past"] {
        let (code, tab) = plan_get(&url, &format!("/projects/shop/plan?scope={scope}"));
        assert_eq!(code, 200, "{tab}");
        let rows =
            tab["lanes"].as_array().unwrap().len() + tab["undated"].as_array().unwrap().len();
        assert_eq!(serde_json::json!(rows), s[scope], "{scope}: {tab}");
    }
    let (code, current) = plan_get(&url, "/projects/shop/plan?scope=current");
    assert_eq!(code, 200);
    let running = current["lanes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|l| l["kind"] == "sprint")
        .expect("the running sprint's row");
    assert_eq!(running["key"], "sprint:SP-002");
    assert!(running["burndown"].is_object(), "{running}");
    // The Past sprint counts items: 5 delivered of 10.
    let (_, past) = plan_get(&url, "/projects/shop/plan?scope=past");
    let sp1 = past["lanes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|l| l["key"] == "sprint:SP-001")
        .unwrap();
    assert_eq!(
        (&sp1["done"], &sp1["total"]),
        (&serde_json::json!(5), &serde_json::json!(10))
    );
    for bad in ["?scope=later", ""] {
        let (code, body) = plan_get(&url, &format!("/projects/shop/plan{bad}"));
        assert_eq!(code, 400, "{bad}: {body}");
    }

    let (code, row) = plan_get(&url, "/projects/shop/plan/rows/sprint:SP-002");
    assert_eq!(code, 200, "{row}");
    assert_eq!(row["items"].as_array().unwrap().len(), 10, "{row}");
    assert!(
        row["items"]
            .as_array()
            .unwrap()
            .iter()
            .all(|i| i["placed"] == "sprint"),
        "{row}"
    );
    let (code, _) = plan_get(&url, "/projects/shop/plan/rows/sprint:SP-404");
    assert_eq!(code, 404);
    let (code, _) = plan_get(&url, "/projects/nowhere/plan/summary");
    assert_eq!(code, 404);

    let (code, plan) = plan_get(&url, "/portfolio/plan");
    assert_eq!(code, 200, "{plan}");
    assert_eq!(plan["today"], s["today"], "{plan}");
    assert!(plan["from"].is_string() && plan["to"].is_string(), "{plan}");
    let lanes = plan["lanes"].as_array().expect("the lanes");
    assert_eq!(lanes.len(), 1, "{lanes:?}");
    assert_eq!(lanes[0]["project"], "shop");
    assert_eq!(lanes[0]["bands"].as_array().unwrap().len(), 1);
    let _ = std::fs::remove_dir_all(&base);
}

/// FTR-043 R-9: on a generated board the size of this project's, the Plan summary answers under
/// 50 ms and each tab's slice under 150 ms — the median of 20 warm reads through the daemon.
// time-budget: warm plan reads through the daemon
#[test]
fn the_plan_summary_and_a_tab_slice_meet_their_budgets() {
    let (base, _data) = plan_board("plan-budget", 400, 12, 12, 10);
    let (_daemon, url) = serve_ui(&base, None);
    let median = |path: &str| {
        let started = Instant::now();
        let (code, body) = plan_get(&url, path);
        let cold = started.elapsed();
        assert_eq!(code, 200, "{path}: {body}");
        let mut times: Vec<Duration> = (0..20)
            .map(|_| {
                let started = Instant::now();
                let (code, _) = plan_get(&url, path);
                assert_eq!(code, 200);
                started.elapsed()
            })
            .collect();
        times.sort();
        let m = times[times.len() / 2];
        eprintln!("{path}: cold {cold:?}, warm median {m:?}");
        m
    };
    let summary = median("/projects/shop/plan/summary");
    assert!(
        summary < Duration::from_millis(50),
        "the summary took {summary:?}"
    );
    for scope in ["current", "planned", "past"] {
        let path = format!("/projects/shop/plan?scope={scope}");
        let slice = median(&path);
        assert!(slice < Duration::from_millis(150), "{path} took {slice:?}");
    }
    let _ = std::fs::remove_dir_all(&base);
}

/// A board for the Releases page (FTR-041) under the temp dir: `items` items `FEAT-001…` in one
/// milestone, and `releases` written to `releases.yaml` as given. Returns the scratch folder and
/// its data folder.
fn releases_board(
    name: &str,
    items: usize,
    releases: &[kanbanr_core::releases::Release],
) -> (PathBuf, PathBuf) {
    use serde_json::json;
    let base = scratch(name);
    let data = base.join("data");
    // The board is this test's own, under the system temp folder (L-41).
    assert!(
        std::fs::canonicalize(&data)
            .unwrap()
            .starts_with(std::fs::canonicalize(std::env::temp_dir()).unwrap()),
        "a test board lives in the temp dir: {}",
        data.display()
    );
    let store = kanbanr_core::Store::new(data.clone());
    store
        .init_project(
            "shop",
            kanbanr_core::config::ProjectConfig::default_for("shop"),
        )
        .unwrap();
    kanbanr_core::dispatch::dispatch(
        &store,
        "PUT",
        "/projects/shop/config/cadence",
        Some(&json!({"releases": true})),
    )
    .unwrap();
    let mut ops = vec![json!({"op": "milestone.add", "name": "Milestone 1", "code": "M1"})];
    for i in 1..=items {
        ops.push(json!({
            "op": "feature.add",
            "code": format!("FEAT-{i:03}"),
            "title": format!("Item {i}"),
            "milestone": "M1",
        }));
    }
    let ops: Vec<kanbanr_core::batch::BatchOp> = ops
        .into_iter()
        .map(|op| serde_json::from_value(op).unwrap())
        .collect();
    store.apply_batch("shop", ops).unwrap();
    write_releases(&data, releases);
    (base, data)
}

/// Replace the test board's `releases.yaml` with `releases`.
fn write_releases(data: &std::path::Path, releases: &[kanbanr_core::releases::Release]) {
    std::fs::write(
        data.join("projects").join("shop").join("releases.yaml"),
        kanbanr_core::yaml::to_string(&releases.to_vec()).unwrap(),
    )
    .unwrap();
}

/// The versions of a releases list answered as JSON, in order.
fn versions_of(list: &serde_json::Value) -> Vec<String> {
    list.as_array()
        .unwrap_or_else(|| panic!("a list: {list}"))
        .iter()
        .map(|r| r["version"].as_str().unwrap().to_string())
        .collect()
}

/// FTR-041 R-1: through the daemon, the Releases summary counts each tab — a release not yet at
/// a stage is Planned; one at a stage, one tagged and waiting for its workflow (DEF-049) and a
/// patch at candidate are Current; a shipped one and a superseded one are Past — and opens on
/// Current when a release is in flight, else Planned, else Past. Each tab's slice holds what its
/// count says, and a scope that is not a tab is refused.
#[test]
fn the_releases_summary_counts_each_tab() {
    use kanbanr_core::releases::{Release, ReleaseState};
    let rel = |v: &str| Release {
        version: v.into(),
        ..Default::default()
    };
    let releases = vec![
        rel("v0.9.0"),
        rel("v1.0.0"),
        Release {
            stage: "candidate".into(),
            ..rel("v0.8.0")
        },
        Release {
            stage: "main".into(),
            tagged_at: "2026-11-10T10:00:00Z".into(),
            ..rel("v0.7.2")
        },
        Release {
            stage: "candidate".into(),
            parent: "v0.7.0".into(),
            ..rel("v0.7.1")
        },
        Release {
            state: ReleaseState::Shipped,
            shipped_at: "2026-11-01T10:00:00Z".into(),
            ..rel("v0.7.0")
        },
        Release {
            superseded_by: "v0.6.1".into(),
            ..rel("v0.6.0")
        },
        Release {
            state: ReleaseState::Shipped,
            shipped_at: "2026-10-20T10:00:00Z".into(),
            ..rel("v0.6.1")
        },
    ];
    let (base, data) = releases_board("releases-counts", 3, &releases);
    {
        let (_daemon, url) = serve_ui(&base, None);
        let (code, s) = plan_get(&url, "/projects/shop/releases/summary");
        assert_eq!(code, 200, "{s}");
        assert_eq!(
            s,
            serde_json::json!({"current": 3, "planned": 2, "past": 3, "open": "current"}),
            "{s}"
        );
        // The same as the core computes.
        let store = kanbanr_core::Store::new(data.clone());
        let core = kanbanr_core::releases::summary(&store, "shop").unwrap();
        assert_eq!(s, serde_json::to_value(&core).unwrap());
        for (scope, want) in [
            ("current", vec!["v0.8.0", "v0.7.2", "v0.7.1"]),
            ("planned", vec!["v1.0.0", "v0.9.0"]),
            ("past", vec!["v0.7.0", "v0.6.1", "v0.6.0"]),
        ] {
            let (code, tab) = plan_get(&url, &format!("/projects/shop/releases?scope={scope}"));
            assert_eq!(code, 200, "{scope}: {tab}");
            assert_eq!(versions_of(&tab), want, "{scope}");
            assert_eq!(serde_json::json!(want.len()), s[scope], "{scope}");
        }
        // Without a scope the list is every release, as before.
        let (code, all) = plan_get(&url, "/projects/shop/releases");
        assert_eq!(code, 200, "{all}");
        assert_eq!(versions_of(&all).len(), releases.len());
        for bad in ["later", "released", ""] {
            let (code, body) = plan_get(&url, &format!("/projects/shop/releases?scope={bad}"));
            assert_eq!(code, 400, "{bad}: {body}");
            assert!(
                body.to_string()
                    .contains("scope is current, planned or past"),
                "{bad}: {body}"
            );
        }
        let (code, _) = plan_get(&url, "/projects/nowhere/releases/summary");
        assert_eq!(code, 404);
    }
    // Nothing in flight: the page opens on Planned; nothing planned either: on Past.
    for (kept, open) in [(&releases[..2], "planned"), (&releases[5..6], "past")] {
        write_releases(&data, kept);
        let (_daemon, url) = serve_ui(&base, None);
        let (code, s) = plan_get(&url, "/projects/shop/releases/summary");
        assert_eq!(code, 200, "{s}");
        assert_eq!(s["open"], open, "{s}");
    }
    let _ = std::fs::remove_dir_all(&base);
}

/// FTR-041 R-2: a tab's slice lists only its own releases, newest first by version with a
/// pre-release before its release (DEF-034 R-1), whatever order they were added in.
#[test]
fn a_releases_tab_lists_only_its_releases_newest_first() {
    use kanbanr_core::releases::{Release, ReleaseState};
    let shipped = |v: &str| Release {
        version: v.into(),
        state: ReleaseState::Shipped,
        shipped_at: "2026-11-01T10:00:00Z".into(),
        ..Default::default()
    };
    let mut releases: Vec<Release> = [
        "v0.3.0",
        "v0.2.1",
        "v0.10.0",
        "v0.5.1",
        "v0.5.0-rc.1",
        "v0.5.0",
    ]
    .iter()
    .map(|v| shipped(v))
    .collect();
    releases.push(Release {
        version: "v0.11.0".into(),
        stage: "candidate".into(),
        ..Default::default()
    });
    releases.push(Release {
        version: "v0.12.0".into(),
        ..Default::default()
    });
    let (base, _data) = releases_board("releases-order", 1, &releases);
    let (_daemon, url) = serve_ui(&base, None);
    let (code, past) = plan_get(&url, "/projects/shop/releases?scope=past");
    assert_eq!(code, 200, "{past}");
    assert_eq!(
        versions_of(&past),
        vec![
            "v0.10.0",
            "v0.5.1",
            "v0.5.0",
            "v0.5.0-rc.1",
            "v0.3.0",
            "v0.2.1"
        ]
    );
    let (_, current) = plan_get(&url, "/projects/shop/releases?scope=current");
    assert_eq!(versions_of(&current), vec!["v0.11.0"]);
    let (_, planned) = plan_get(&url, "/projects/shop/releases?scope=planned");
    assert_eq!(versions_of(&planned), vec!["v0.12.0"]);
    let _ = std::fs::remove_dir_all(&base);
}

/// FTR-041 R-4: a release's items route answers that release's rows alone — its planned items,
/// with each row's fields — and 404 for a version the board does not hold.
#[test]
fn a_release_items_route_returns_only_that_release() {
    use kanbanr_core::releases::{Release, ReleaseState};
    let releases = vec![
        Release {
            version: "v0.8.0".into(),
            stage: "candidate".into(),
            ..Default::default()
        },
        Release {
            version: "v0.9.0".into(),
            ..Default::default()
        },
        Release {
            version: "v0.7.0".into(),
            state: ReleaseState::Shipped,
            shipped: vec!["FEAT-005".into()],
            ..Default::default()
        },
    ];
    let (base, data) = releases_board("release-items", 6, &releases);
    let store = kanbanr_core::Store::new(data.clone());
    for (code, version) in [
        ("FEAT-001", "v0.8.0"),
        ("FEAT-002", "v0.8.0"),
        ("FEAT-003", "v0.8.0"),
        ("FEAT-004", "v0.9.0"),
    ] {
        store
            .set_feature_release("shop", code, Some(version.into()))
            .unwrap();
    }
    let (_daemon, url) = serve_ui(&base, None);
    let codes = |rows: &serde_json::Value| -> Vec<String> {
        rows.as_array()
            .unwrap_or_else(|| panic!("a list: {rows}"))
            .iter()
            .map(|r| r["code"].as_str().unwrap().to_string())
            .collect()
    };
    let (code, rows) = plan_get(&url, "/projects/shop/releases/v0.8.0/items");
    assert_eq!(code, 200, "{rows}");
    assert_eq!(codes(&rows), vec!["FEAT-001", "FEAT-002", "FEAT-003"]);
    let first = &rows[0];
    assert_eq!(first["title"], "Item 1", "{first}");
    for key in [
        "kind",
        "status",
        "sprint",
        "tests_green",
        "tests_named",
        "approval",
        "design_review",
        "docs_folded",
        "carried_to",
        "finished",
    ] {
        assert!(first.get(key).is_some(), "{key} in {first}");
    }
    // The same as the core computes.
    let core = kanbanr_core::releases::items_table(&store, "shop", "v0.8.0").unwrap();
    assert_eq!(rows, serde_json::to_value(&core).unwrap());
    let (_, rows) = plan_get(&url, "/projects/shop/releases/v0.9.0/items");
    assert_eq!(codes(&rows), vec!["FEAT-004"]);
    let (_, rows) = plan_get(&url, "/projects/shop/releases/v0.7.0/items");
    assert_eq!(codes(&rows), vec!["FEAT-005"]);
    let (code, body) = plan_get(&url, "/projects/shop/releases/v9.9.9/items");
    assert_eq!(code, 404, "{body}");
    let _ = std::fs::remove_dir_all(&base);
}

/// FTR-041 R-7: on a generated board of 12 releases and 400 items, the Releases summary answers
/// under 50 ms and a tab's slice under 150 ms — the median of 20 warm reads through the daemon.
// time-budget: warm releases reads through the daemon
#[test]
fn the_releases_summary_and_a_tab_slice_meet_their_budgets() {
    use kanbanr_core::releases::{Release, ReleaseState};
    let per = 400 / 12 + 1;
    let codes: Vec<String> = (1..=400).map(|i| format!("FEAT-{i:03}")).collect();
    let releases: Vec<Release> = (0..12)
        .map(|k| {
            let version = format!("v0.{k}.0");
            match k {
                0..=7 => Release {
                    version,
                    state: ReleaseState::Shipped,
                    shipped_at: format!("2026-0{}-01T10:00:00Z", k + 1),
                    shipped: codes.iter().skip(per * k).take(per).cloned().collect(),
                    ..Default::default()
                },
                8 => Release {
                    version,
                    stage: "candidate".into(),
                    ..Default::default()
                },
                _ => Release {
                    version,
                    ..Default::default()
                },
            }
        })
        .collect();
    let (base, data) = releases_board("releases-budget", 400, &releases);
    let store = kanbanr_core::Store::new(data.clone());
    for (i, code) in codes.iter().enumerate().skip(per * 8) {
        let k = (8 + (i - per * 8) / per).min(11);
        store
            .set_feature_release("shop", code, Some(format!("v0.{k}.0")))
            .unwrap();
    }
    let (_daemon, url) = serve_ui(&base, None);
    let median = |path: &str| {
        let started = Instant::now();
        let (code, body) = plan_get(&url, path);
        let cold = started.elapsed();
        assert_eq!(code, 200, "{path}: {body}");
        let mut times: Vec<Duration> = (0..20)
            .map(|_| {
                let started = Instant::now();
                let (code, _) = plan_get(&url, path);
                assert_eq!(code, 200);
                started.elapsed()
            })
            .collect();
        times.sort();
        let m = times[times.len() / 2];
        eprintln!("{path}: cold {cold:?}, warm median {m:?}");
        m
    };
    let summary = median("/projects/shop/releases/summary");
    assert!(
        summary < Duration::from_millis(50),
        "the summary took {summary:?}"
    );
    for scope in ["current", "planned", "past"] {
        let path = format!("/projects/shop/releases?scope={scope}");
        let slice = median(&path);
        assert!(slice < Duration::from_millis(150), "{path} took {slice:?}");
    }
    let _ = std::fs::remove_dir_all(&base);
}

/// FTR-078 R-18: on a generated board of 400 items, the Board's `/readiness` answers under 50 ms,
/// the median of 20 warm reads through the daemon (a memo hit). The cold reads of `/readiness`
/// and `/critical-path` are printed, not asserted.
// time-budget: warm board reads through the daemon
#[test]
fn the_board_reads_meet_their_budget() {
    let (base, _data) = releases_board("board-reads-budget", 400, &[]);
    let (_daemon, url) = serve_ui(&base, None);
    let median = |path: &str| {
        let started = Instant::now();
        let (code, body) = plan_get(&url, path);
        let cold = started.elapsed();
        assert_eq!(code, 200, "{path}: {body}");
        let mut times: Vec<Duration> = (0..20)
            .map(|_| {
                let started = Instant::now();
                let (code, _) = plan_get(&url, path);
                assert_eq!(code, 200);
                started.elapsed()
            })
            .collect();
        times.sort();
        let m = times[times.len() / 2];
        eprintln!("{path}: cold {cold:?}, warm median {m:?}");
        m
    };
    let readiness = median("/projects/shop/readiness");
    assert!(
        readiness < Duration::from_millis(50),
        "the readiness read took {readiness:?}"
    );
    // Printed for the record; the critical path's warm read is a memo hit as well.
    let _ = median("/projects/shop/critical-path");
    let _ = std::fs::remove_dir_all(&base);
}

/// FTR-076 R-10: on a generated board of 12 shipped releases, 60 lessons and 400 items serving
/// three goals, the Charter page's progress read answers under 50 ms, the median of 20 warm reads
/// through the daemon. The cold read is printed, not asserted.
// time-budget: the warm charter progress read through the daemon
#[test]
fn the_charter_progress_read_meets_its_budget() {
    use kanbanr_core::releases::{Release, ReleaseState};
    let per = 400 / 12 + 1;
    let codes: Vec<String> = (1..=400).map(|i| format!("FEAT-{i:03}")).collect();
    let releases: Vec<Release> = (0..12)
        .map(|k| Release {
            version: format!("v0.{k}.0"),
            state: ReleaseState::Shipped,
            shipped_at: format!("2026-{:02}-01T10:00:00Z", k + 1),
            shipped: codes.iter().skip(per * k).take(per).cloned().collect(),
            ..Default::default()
        })
        .collect();
    let (base, data) = releases_board("charter-progress-budget", 400, &releases);
    let store = kanbanr_core::Store::new(data.clone());
    kanbanr_core::dispatch::dispatch(
        &store,
        "PUT",
        "/projects/shop/charter",
        Some(&serde_json::json!({
            "purpose": "Sell things",
            "goals": [
                {"statement": "Customers can pay"},
                {"statement": "Customers keep their cart"},
                {"statement": "The shop stays fast"},
            ],
        })),
    )
    .unwrap();
    for (i, code) in codes.iter().enumerate() {
        // One file edit each: `set_feature_release` loads every item every time.
        let features = data.join("projects/shop/features");
        let file = std::fs::read_dir(&features)
            .unwrap()
            .map(|d| d.unwrap().path().join(format!("{code}.yaml")))
            .find(|f| f.is_file())
            .unwrap();
        let text = std::fs::read_to_string(&file).unwrap();
        let version = format!("v0.{}.0", (i / per).min(11));
        let from = format!("code: {code}\n");
        assert!(text.contains(&from), "{}", file.display());
        kanbanr_core::atomic::write(
            &file,
            text.replacen(&from, &format!("{from}release: {version}\n"), 1),
        )
        .unwrap();
    }
    for n in 1..=60 {
        kanbanr_core::dispatch::dispatch(
            &store,
            "POST",
            "/projects/shop/lessons",
            Some(&serde_json::json!({
                "lesson": format!("Lesson {n}: name the boundary first"),
                "evidence": "It went wrong once and was fixed.",
                "tags": [format!("tag-{}", n % 12)],
                "goals": [format!("G-{}", n % 3 + 1)],
                "confidence": 0.8,
            })),
        )
        .unwrap();
    }
    let (_daemon, url) = serve_ui(&base, None);
    let path = "/projects/shop/charter/progress";
    let started = Instant::now();
    let (code, body) = plan_get(&url, path);
    let cold = started.elapsed();
    assert_eq!(code, 200, "{path}: {body}");
    let mut times: Vec<Duration> = (0..20)
        .map(|_| {
            let started = Instant::now();
            let (code, _) = plan_get(&url, path);
            assert_eq!(code, 200);
            started.elapsed()
        })
        .collect();
    times.sort();
    let median = times[times.len() / 2];
    eprintln!("{path}: cold {cold:?}, warm median {median:?}");
    assert!(
        median < Duration::from_millis(50),
        "the progress read took {median:?}"
    );
    let _ = std::fs::remove_dir_all(&base);
}

/// FTR-004 R-2: the five repository doc routes answer at a pick with nothing checked out: `at`
/// absent means main, a commit reads that commit's text from git, `worktree` reads the disk and
/// says so, a file's bytes come back as they are, a doc missing at the pick says whether main has
/// it, and a path outside the repository is refused. Refs and status are what they were. Started
/// with no repository, every route answers 409 with FTR-003's sentence.
#[test]
fn repo_doc_routes_answer_at_a_position_and_say_what_they_read() {
    let base = std::env::temp_dir().join(format!("kanbanr-view-repodocs-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let home = base.join("home");
    let work = base.join("code").join("shop");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(work.join("docs/guide")).unwrap();
    let git = |args: &[&str]| {
        let o = Command::new("git")
            .args(args)
            .current_dir(&work)
            .env("HOME", &home)
            .output()
            .expect("run git");
        assert!(o.status.success(), "git {args:?}");
        String::from_utf8_lossy(&o.stdout).trim().to_string()
    };
    let kanbanr = |args: &[&str]| release_cli(&home, &work, args);
    git(&["init", "-q", "-b", "main"]);
    git(&["config", "user.name", "T"]);
    git(&["config", "user.email", "t@x"]);
    git(&["config", "core.autocrlf", "false"]);
    kanbanr(&[
        "init",
        "shop",
        "--author",
        "A",
        "--email",
        "a@x",
        "--no-hooks",
    ]);
    let board = kanbanr(&["where"]);
    assert!(
        std::fs::canonicalize(&board)
            .unwrap()
            .starts_with(std::fs::canonicalize(&base).unwrap()),
        "the scratch board must be the test's own, not {board}"
    );
    let image: &[u8] = &[0x89, b'P', b'N', b'G', 0xff, 0x00, 0xfe, 0x0a];
    std::fs::write(work.join("docs/guide/x.md"), "# X first\n").unwrap();
    std::fs::write(work.join("docs/guide/dot.png"), image).unwrap();
    git(&["add", "-A"]);
    git(&["commit", "-q", "--no-verify", "-m", "[no-ref] first"]);
    let first = git(&["rev-parse", "HEAD"]);
    std::fs::write(work.join("docs/guide/x.md"), "# X second\n").unwrap();
    std::fs::write(work.join("docs/guide/only-main.md"), "# Main only\n").unwrap();
    git(&["add", "-A"]);
    git(&["commit", "-q", "--no-verify", "-m", "[no-ref] second"]);
    let second = git(&["rev-parse", "HEAD"]);
    // An uncommitted edit: only `worktree` shows it.
    std::fs::write(work.join("docs/guide/x.md"), "# X on disk\n").unwrap();
    let refs_before = git(&["for-each-ref"]);
    let status_before = git(&["status", "--porcelain"]);

    let port = free_port();
    let child = cli_cmd()
        .args(["serve", "--bind", &format!("127.0.0.1:{port}")])
        .current_dir(&work)
        .env("HOME", &home)
        .env("KANBANR_DATA_DIR", &board)
        .spawn()
        .expect("spawn kanbanr serve");
    let _daemon = Daemon(child);
    let url = format!("http://127.0.0.1:{port}");
    let deadline = Instant::now() + Duration::from_secs(20);
    while ureq::get(&format!("{url}/api/projects")).call().is_err() {
        assert!(Instant::now() < deadline, "daemon did not become ready");
        std::thread::sleep(Duration::from_millis(100));
    }
    let get_bytes = |path: &str| -> (u16, String, Vec<u8>) {
        let r = match ureq::get(&format!("{url}/api{path}")).call() {
            Ok(r) => r,
            Err(ureq::Error::Status(_, r)) => r,
            Err(e) => panic!("no answer: {e}"),
        };
        let (status, mime) = (r.status(), r.content_type().to_string());
        let mut body = Vec::new();
        std::io::Read::read_to_end(&mut r.into_reader(), &mut body).unwrap();
        (status, mime, body)
    };
    let get = |path: &str| -> (u16, serde_json::Value) {
        let (status, _, body) = get_bytes(path);
        let text = String::from_utf8_lossy(&body).into_owned();
        let v = serde_json::from_str(&text).unwrap_or(serde_json::Value::String(text));
        (status, v)
    };

    // The picker's list: main and the working tree at least, both available here.
    let (status, list) = get("/projects/shop/positions");
    assert_eq!(status, 200, "{list}");
    let kinds: Vec<&str> = list
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v["kind"].as_str().unwrap())
        .collect();
    assert_eq!(&kinds[..2], ["main", "worktree"], "{list}");
    assert!(list[0]["available"].as_bool().unwrap(), "{list}");

    // A pick resolved: absent means main.
    let (status, at) = get("/projects/shop/positions/resolve");
    assert_eq!(status, 200, "{at}");
    assert_eq!(at["kind"], "main");
    assert_eq!(at["source"], "git");
    assert_eq!(at["position"]["commit"], second.as_str());
    assert_eq!(at["label"], format!("main @ {}", &second[..7]));
    let (status, at) = get(&format!("/projects/shop/positions/resolve?at={first}"));
    assert_eq!(status, 200, "{at}");
    assert_eq!(at["kind"], "commit");
    assert_eq!(at["position"]["commit"], first.as_str());

    // The tree under docs/ at a pick.
    let (status, tree) = get("/projects/shop/repo-docs");
    assert_eq!(status, 200, "{tree}");
    assert_eq!(tree["root"], "docs/");
    assert_eq!(
        tree["files"],
        serde_json::json!(["docs/guide/only-main.md", "docs/guide/x.md"])
    );
    let (_, tree) = get(&format!("/projects/shop/repo-docs?at={first}"));
    assert_eq!(tree["files"], serde_json::json!(["docs/guide/x.md"]));

    // A doc's text at main, at a commit, and at the working tree, each saying what it read.
    let (status, doc) = get("/projects/shop/repo-docs/content?path=docs/guide/x.md");
    assert_eq!(status, 200, "{doc}");
    assert_eq!(doc["text"], "# X second\n");
    assert_eq!(doc["kind"], "main");
    assert_eq!(doc["source"], "git");
    assert_eq!(doc["missing"], false);
    assert!(doc["blob"].as_str().is_some_and(|b| b.len() == 40), "{doc}");
    let (_, doc) = get(&format!(
        "/projects/shop/repo-docs/content?path=docs/guide/x.md&at={first}"
    ));
    assert_eq!(doc["text"], "# X first\n");
    assert_eq!(doc["position"]["commit"], first.as_str());
    let (_, doc) = get("/projects/shop/repo-docs/content?path=docs/guide/x.md&at=worktree");
    assert_eq!(doc["text"], "# X on disk\n");
    assert_eq!(doc["source"], "disk");
    assert!(
        doc["label"]
            .as_str()
            .unwrap()
            .starts_with("working tree @ "),
        "{doc}"
    );

    // Missing at the pick: says so, naming the position, and whether main has it.
    let (status, doc) = get(&format!(
        "/projects/shop/repo-docs/content?path=docs/guide/only-main.md&at={first}"
    ));
    assert_eq!(status, 200, "{doc}");
    assert_eq!(doc["missing"], true);
    assert_eq!(doc["text"], serde_json::Value::Null);
    assert_eq!(doc["at_main"], true);
    assert!(
        doc["why"]
            .as_str()
            .unwrap()
            .contains("docs/guide/only-main.md is not in the repository at commit @"),
        "{doc}"
    );

    // A file's bytes, as they are, labelled by its extension.
    let (status, mime, bytes) = get_bytes("/projects/shop/repo-docs/raw?path=docs/guide/dot.png");
    assert_eq!(status, 200);
    assert_eq!(mime, "image/png");
    assert_eq!(bytes, image);
    let (status, _, bytes) = get_bytes(&format!(
        "/projects/shop/repo-docs/raw?path=docs/guide/x.md&at={first}"
    ));
    assert_eq!(status, 200);
    assert_eq!(bytes, b"# X first\n");
    assert_eq!(
        get_bytes(&format!(
            "/projects/shop/repo-docs/raw?path=docs/guide/only-main.md&at={first}"
        ))
        .0,
        404
    );

    // Refused: a path outside the repository, an unknown parameter, a pick that is no position,
    // a commit the repository lacks.
    for bad in [
        "/projects/shop/repo-docs/content?path=../../etc/passwd",
        "/projects/shop/repo-docs/raw?path=../../etc/passwd",
        "/projects/shop/repo-docs/content?path=/etc/passwd",
        "/projects/shop/repo-docs/content",
        "/projects/shop/repo-docs?att=main",
        "/projects/shop/positions?x=1",
        "/projects/shop/positions/resolve?at=no-such-thing",
    ] {
        assert_eq!(get(bad).0, 400, "{bad}");
    }
    let (status, why) = get(&format!(
        "/projects/shop/positions/resolve?at={}",
        "1".repeat(40)
    ));
    assert_eq!(status, 409, "{why}");

    // Nothing read changed the repository.
    assert_eq!(git(&["for-each-ref"]), refs_before);
    assert_eq!(git(&["status", "--porcelain"]), status_before);

    // Started outside any repository: 409, and the message says what to do.
    let port2 = free_port();
    let child2 = cli_cmd()
        .args(["serve", "--bind", &format!("127.0.0.1:{port2}")])
        .current_dir(&base)
        .env("HOME", &home)
        .env("KANBANR_DATA_DIR", &board)
        .spawn()
        .expect("spawn kanbanr serve");
    let _daemon2 = Daemon(child2);
    let url2 = format!("http://127.0.0.1:{port2}");
    let deadline = Instant::now() + Duration::from_secs(20);
    while ureq::get(&format!("{url2}/api/projects")).call().is_err() {
        assert!(Instant::now() < deadline, "daemon did not become ready");
        std::thread::sleep(Duration::from_millis(100));
    }
    for route in [
        "positions",
        "positions/resolve",
        "repo-docs",
        "repo-docs/content?path=docs/guide/x.md",
        "repo-docs/raw?path=docs/guide/x.md",
    ] {
        match ureq::get(&format!("{url2}/api/projects/shop/{route}")).call() {
            Err(ureq::Error::Status(code, r)) => {
                assert_eq!(code, 409, "{route}");
                assert_eq!(
                    r.into_string().unwrap(),
                    "no checkout on this machine: a view needs the code repository (start `kanbanr serve` from the project folder) or a saved snapshot (FTR-016)",
                    "{route}"
                );
            }
            other => panic!("{route}: expected a 409, got {other:?}"),
        }
    }
    let _ = std::fs::remove_dir_all(&base);
}

/// FTR-016 R-3: `kanbanr serve --katalogr-url <fake>` started in a repository with a `.kanbanr`
/// marker answers `GET /api/projects/{p}/docs/views?path=` with the position of that repository
/// and a view per block; a daemon started elsewhere asks without a position and says so.
#[test]
fn the_doc_views_route_answers_through_a_fake_katalogr() {
    use kanbanr_core::katalogr::fake;
    let base = std::env::temp_dir().join(format!("kanbanr-view-katalogr-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let home = base.join("home");
    let work = base.join("code").join("shop");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(&work).unwrap();
    let git = |args: &[&str]| {
        let o = Command::new("git")
            .args(args)
            .current_dir(&work)
            .env("HOME", &home)
            .output()
            .expect("run git");
        assert!(o.status.success(), "git {args:?}");
        String::from_utf8_lossy(&o.stdout).trim().to_string()
    };
    let kanbanr = |args: &[&str]| release_cli(&home, &work, args);
    git(&["init", "-q", "-b", "main"]);
    git(&["config", "user.name", "T"]);
    git(&["config", "user.email", "t@x"]);
    git(&["config", "core.autocrlf", "false"]);
    std::fs::write(work.join("a.txt"), "a\n").unwrap();
    kanbanr(&[
        "init",
        "shop",
        "--author",
        "A",
        "--email",
        "a@x",
        "--no-hooks",
    ]);
    let board = kanbanr(&["where"]);
    assert!(
        std::fs::canonicalize(&board)
            .unwrap()
            .starts_with(std::fs::canonicalize(&base).unwrap()),
        "the scratch board must be the test's own, not {board}"
    );
    git(&["add", "-A"]);
    git(&["commit", "-q", "--no-verify", "-m", "[no-ref] base"]);
    kanbanr(&[
        "doc",
        "add",
        "views.md",
        "--content",
        "# Views\n\n```katalogr-query\nstructure\n```\n\n```katalogr-query\ncallers main\n```\n",
    ]);
    let head = git(&["rev-parse", "HEAD"]);

    let fake = fake::serve(&["views"], &[], Duration::ZERO);
    let start = |dir: &std::path::Path| {
        let port = free_port();
        let child = cli_cmd()
            .args([
                "serve",
                "--bind",
                &format!("127.0.0.1:{port}"),
                "--katalogr-url",
                &fake.url,
            ])
            .current_dir(dir)
            .env("HOME", &home)
            .env("KANBANR_DATA_DIR", &board)
            .env("KANBANR_KATALOGR_URL", fake::closed_port_url())
            .spawn()
            .expect("spawn kanbanr serve");
        let url = format!("http://127.0.0.1:{port}");
        let deadline = Instant::now() + Duration::from_secs(20);
        while ureq::get(&format!("{url}/api/projects")).call().is_err() {
            assert!(Instant::now() < deadline, "daemon did not become ready");
            std::thread::sleep(Duration::from_millis(100));
        }
        (Daemon(child), url)
    };
    let get = |url: &str, path: &str| -> (u16, serde_json::Value) {
        let (code, body) = match ureq::get(&format!("{url}/api{path}")).call() {
            Ok(r) => (r.status(), r.into_string().unwrap()),
            Err(ureq::Error::Status(c, r)) => (c, r.into_string().unwrap()),
            Err(e) => panic!("no answer: {e}"),
        };
        (
            code,
            serde_json::from_str(&body).unwrap_or(serde_json::Value::String(body)),
        )
    };

    let (_daemon, url) = start(&work);
    let (status, v) = get(&url, "/projects/shop/docs/views?path=views.md");
    assert_eq!(status, 200, "{v}");
    assert_eq!(v["position"], head.as_str(), "{v}");
    assert_eq!(v["katalogr"]["state"], "ready", "{v}");
    let blocks = v["blocks"].as_array().unwrap();
    assert_eq!(blocks.len(), 2, "{v}");
    for b in blocks {
        assert!(
            b["view"]["mermaid"].as_str().is_some_and(|m| !m.is_empty()),
            "{b}"
        );
    }
    let seen: Vec<String> = fake
        .requests()
        .into_iter()
        .filter(|r| r.contains("/views/"))
        .collect();
    assert_eq!(seen.len(), 2, "{seen:?}");
    assert!(
        seen.iter().all(|r| r.contains(&format!("at={head}"))),
        "{seen:?}"
    );
    let (status, s) = get(&url, "/projects/shop/katalogr");
    assert_eq!(status, 200, "{s}");
    assert_eq!(s["state"]["state"], "ready");
    assert_eq!(s["position"], head.as_str());
    assert_eq!(s["url"], fake.url.as_str());
    assert_eq!(
        get(&url, "/projects/shop/docs/views?path=views.md&x=1").0,
        400
    );
    assert_eq!(get(&url, "/projects/shop/docs/views?path=nope.md").0, 404);

    // Started outside any repository: asked without a position, and the answer says why.
    let (_daemon2, url2) = start(&base);
    let (status, v) = get(&url2, "/projects/shop/docs/views?path=views.md");
    assert_eq!(status, 200, "{v}");
    assert_eq!(v["position"], "", "{v}");
    assert!(
        v["position_from"]
            .as_str()
            .unwrap()
            .contains("no code repository"),
        "{v}"
    );
    assert!(v["blocks"][0]["view"]["mermaid"].is_string(), "{v}");
    let _ = std::fs::remove_dir_all(&base);
}
