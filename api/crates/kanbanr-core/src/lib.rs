//! kanbanr-core: domain models, YAML store, validation, and export.
//! Shared by the CLI (the only writer) and the read-only server.

// Vendored libgit2 checks repository ownership on Windows with OpenProcessToken,
// CheckTokenMembership and CopySid, which live in advapi32. libgit2-sys 0.17 does not ask the
// linker for it, and the current MSVC toolchain no longer brings it in by default, so every test
// binary failed to link on Windows (FEAT-129/R-3). Declared here, it reaches every binary that
// links libgit2 through this crate.
#[cfg(windows)]
#[link(name = "advapi32")]
unsafe extern "system" {}

pub mod activity;
pub mod adr;
pub mod agentscope;
pub mod aliases;
mod architecture;
pub mod atomic;
pub mod attention;
pub mod baseline;
pub mod batch;
pub mod boardreadme;
pub mod boards;
pub mod buildplan;
pub mod catalog;
pub mod charter;
pub mod charterview;
pub mod claude;
pub mod coderepo;
pub mod config;
pub mod coverage;
pub mod daylog;
pub mod decisions;
pub mod design;
pub mod designtasks;
pub mod diagrams;
pub mod dispatch;
pub mod docdrift;
pub mod docs;
pub mod docsbuilt;
pub mod doctor;
/// EARS classification and the ISO 25010 vocabulary, re-exported from the standalone
/// `ears-classifier` crate. It carries nothing of kanbanr in it and is published on its own; this
/// alias keeps every `crate::ears::…` call site unchanged.
pub use ears_classifier as ears;
pub mod error;
pub mod eventing;
pub mod evidence;
pub mod export;
pub mod facts;
pub mod flow;
pub mod forecast;
pub mod gantt;
pub mod gates;
pub mod git;
pub mod gitdrift;
pub mod gitmodel;
pub mod graph;
pub mod guards;
pub mod hash;
pub mod items;
pub mod judgement;
pub mod katalogr;
pub mod lessons;
pub mod library;
pub mod manual;
pub mod measures;
pub mod mermaid;
pub mod method;
pub mod migrate;
pub mod mirror;
pub mod models;
pub mod monitorindex;
pub mod onboarding;
#[cfg(feature = "schema")]
pub mod openapi;
pub mod origin;
pub mod overview;
pub mod passes;
pub mod picks;
pub mod planning;
pub mod planview;
pub mod portfolio;
pub mod position;
pub mod prepared;
pub mod profile;
pub mod project;
pub mod query;
pub mod readiness;
pub mod recover;
pub mod refs;
pub mod releasegates;
pub mod releaseprep;
pub mod releases;
pub mod repodocs;
mod repoform;
pub mod report;
pub mod retro;
pub mod review;
pub mod reviewgroups;
pub mod scm;
pub mod server;
pub mod shellwrap;
pub mod sprints;
pub mod store;
pub mod systembaseline;
pub mod taskgraph;
pub mod tasklog;
pub mod timings;
pub mod trace;
pub mod validate;
pub mod views;
pub mod vocab;
pub mod write;
pub mod writejournal;
pub mod writer;
pub mod yaml;

pub use charter::{Charter, Goal, Stakeholder};
pub use config::ProjectConfig;
pub use error::{CoreError, Result};
pub use models::{
    FeatureItem, IndexEntry, IssueLink, Milestone, Source, Status, Task, TaskState, TodoList,
};
pub use origin::Origin;
pub use store::{Project, Store};

use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

/// Current UTC time as an RFC3339 string (used for created_at/updated_at).
pub fn now_rfc3339() -> String {
    OffsetDateTime::now_utc()
        .format(&Rfc3339)
        .unwrap_or_else(|_| "1970-01-01T00:00:00Z".to_string())
}

/// Order two stored timestamps by the instant they denote (FEAT-162). They are written with the
/// fractional seconds' trailing zeros dropped, so their length varies and text order is wrong
/// within a second: `…05.12Z` sorts after `…05.1234Z`. A value that is not a timestamp (a bare
/// date, an empty field) falls back to text order, which is right for those.
pub fn cmp_instants(a: &str, b: &str) -> std::cmp::Ordering {
    match (
        OffsetDateTime::parse(a.trim(), &Rfc3339),
        OffsetDateTime::parse(b.trim(), &Rfc3339),
    ) {
        (Ok(x), Ok(y)) => x.cmp(&y),
        _ => a.cmp(b),
    }
}

/// `a` is strictly before `b`, as instants. See [`cmp_instants`].
pub fn before(a: &str, b: &str) -> bool {
    cmp_instants(a, b) == std::cmp::Ordering::Less
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::ProjectConfig;
    use crate::models::TaskState;

    fn temp_store() -> (Store, tempdir::TempDirLike) {
        let dir = tempdir::TempDirLike::new();
        (Store::new(dir.path.clone()), dir)
    }

    // Minimal temp-dir helper so we don't pull an external dev-dependency.
    mod tempdir {
        use std::path::PathBuf;
        pub struct TempDirLike {
            pub path: PathBuf,
        }
        impl TempDirLike {
            pub fn new() -> Self {
                let mut path = std::env::temp_dir();
                let unique = format!(
                    "kanbanr-test-{}-{}",
                    std::process::id(),
                    COUNTER.fetch_add(1, std::sync::atomic::Ordering::SeqCst)
                );
                path.push(unique);
                std::fs::create_dir_all(&path).unwrap();
                TempDirLike { path }
            }
        }
        impl Drop for TempDirLike {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.path);
            }
        }
        static COUNTER: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    }

    fn new_project(store: &Store, id: &str) {
        store
            .init_project(id, ProjectConfig::default_for(id))
            .unwrap();
        // Features require a milestone, so seed one for the feature-oriented tests.
        store
            .add_milestone(id, "M", "", vec![], Some("M".into()))
            .unwrap();
    }

    #[test]
    fn code_generation_is_sequential() {
        let existing = vec!["FEAT-001".to_string(), "FEAT-003".to_string()];
        assert_eq!(validate::next_code("FEAT", &existing), "FEAT-004");
        assert_eq!(validate::next_code("FEAT", &[]), "FEAT-001");
    }

    /// The board a FEAT-217 test works on: its own temp dir, by canonical path.
    fn own_board(store: &Store, dir: &tempdir::TempDirLike) {
        let root = std::fs::canonicalize(&dir.path).unwrap();
        assert!(
            root.starts_with(std::fs::canonicalize(std::env::temp_dir()).unwrap()),
            "a test board lives in the temp dir: {}",
            root.display()
        );
        assert_eq!(std::fs::canonicalize(store.data_dir()).unwrap(), root);
    }

    fn kinds_change(pairs: &[(&str, &str)]) -> crate::config::CodesChange {
        crate::config::CodesChange {
            set: pairs
                .iter()
                .map(|(k, p)| (k.to_string(), p.to_string()))
                .collect(),
            ..Default::default()
        }
    }

    fn kind_coded_project(store: &Store) {
        new_project(store, "demo");
        store
            .set_codes(
                "demo",
                kinds_change(&[("feature", "FTR"), ("defect", "DEF"), ("bug", "DEF")]),
            )
            .unwrap();
    }

    /// FEAT-217 R-1: the prefix follows the kind, with a counter per prefix; kinds sharing a
    /// prefix share its counter; the kind is recorded on the item.
    #[test]
    fn codes_follow_the_kind_with_a_counter_per_prefix() {
        let (store, d) = temp_store();
        own_board(&store, &d);
        kind_coded_project(&store);
        let add = |kind: Option<&str>| {
            store
                .add_feature_of_kind("demo", "x", "", "M", None, kind)
                .unwrap()
        };
        let a = add(Some("defect"));
        assert_eq!(a.code, "DEF-001");
        assert_eq!(a.kind.as_deref(), Some("defect"));
        assert_eq!(add(None).code, "FTR-001");
        assert_eq!(add(Some("bug")).code, "DEF-002");
        assert_eq!(add(Some(" Feature ")).code, "FTR-002");
        assert_eq!(add(Some("chore")).code, "FEAT-001", "no entry: the default");
        // An explicit code is taken as given.
        let explicit = store
            .add_feature_of_kind("demo", "x", "", "M", Some("DEF-010".into()), Some("defect"))
            .unwrap();
        assert_eq!(explicit.code, "DEF-010");
        assert_eq!(add(Some("defect")).code, "DEF-011");
        let reloaded = store.load("demo").unwrap();
        assert_eq!(
            reloaded.feature("DEF-001").unwrap().kind.as_deref(),
            Some("defect")
        );
    }

    /// FEAT-217 R-2: a project that sets no codes codes every item FEAT-<n>, whatever its kind.
    #[test]
    fn an_unconfigured_project_keeps_feat_codes() {
        let (store, d) = temp_store();
        own_board(&store, &d);
        new_project(&store, "demo");
        let a = store
            .add_feature_of_kind("demo", "x", "", "M", None, Some("defect"))
            .unwrap();
        let b = store.add_feature("demo", "y", "", "M", None).unwrap();
        assert_eq!((a.code.as_str(), b.code.as_str()), ("FEAT-001", "FEAT-002"));
        let yaml =
            std::fs::read_to_string(store.data_dir().join("projects/demo/config.yaml")).unwrap();
        assert!(!yaml.contains("codes"), "{yaml}");
    }

    /// FEAT-217 R-4: changing a kind — attrs, batch feature.edit, a defect record — never renames.
    #[test]
    fn a_kind_change_never_renames() {
        let (store, d) = temp_store();
        own_board(&store, &d);
        kind_coded_project(&store);
        let f = store
            .add_feature_of_kind("demo", "x", "", "M", None, None)
            .unwrap();
        assert_eq!(f.code, "FTR-001");
        let edited = store
            .set_feature_attrs(
                "demo",
                "FTR-001",
                Some("defect".into()),
                None,
                None,
                None,
                None,
                None,
                None,
            )
            .unwrap();
        assert_eq!(
            (edited.code.as_str(), edited.kind.as_deref()),
            ("FTR-001", Some("defect"))
        );
        let ops: Vec<crate::batch::BatchOp> = serde_json::from_value(serde_json::json!([
            {"op":"feature.edit","code":"FTR-001","kind":"bug"}
        ]))
        .unwrap();
        store.apply_batch("demo", ops).unwrap();
        let defect = crate::models::Defect {
            found_in: "production".into(),
            ..Default::default()
        };
        let after = store.set_defect("demo", "FTR-001", Some(defect)).unwrap();
        assert_eq!(after.code, "FTR-001");
        let p = store.load("demo").unwrap();
        assert_eq!(p.features.len(), 1);
        assert_eq!(p.feature("FTR-001").unwrap().kind.as_deref(), Some("bug"));
    }

    /// FEAT-217 R-5: an invalid change is refused naming the entry, and the config is unchanged.
    #[test]
    fn set_codes_refuses_and_changes_nothing() {
        let (store, d) = temp_store();
        own_board(&store, &d);
        kind_coded_project(&store);
        let path = store.data_dir().join("projects/demo/config.yaml");
        let before = std::fs::read_to_string(&path).unwrap();
        for (change, needle) in [
            (kinds_change(&[("spike", "spk")]), "kind 'spike'"),
            (kinds_change(&[("spike", "MS")]), "reserved"),
            (kinds_change(&[(" ", "SPK")]), "blank"),
            (
                crate::config::CodesChange {
                    default: Some("X".into()),
                    ..Default::default()
                },
                "the default",
            ),
        ] {
            let err = store.set_codes("demo", change).unwrap_err().to_string();
            assert!(err.contains(needle), "{needle}: {err}");
            assert_eq!(std::fs::read_to_string(&path).unwrap(), before);
        }
        // A milestone's prefix is refused too.
        store
            .add_milestone("demo", "Release", "", vec![], Some("REL-001".into()))
            .unwrap();
        let err = store
            .set_codes("demo", kinds_change(&[("release", "REL")]))
            .unwrap_err()
            .to_string();
        assert!(err.contains("milestone"), "{err}");
        // Unset, default and clear change it.
        let c = store
            .set_codes(
                "demo",
                crate::config::CodesChange {
                    unset: vec!["bug".into()],
                    default: Some("WRK".into()),
                    ..Default::default()
                },
            )
            .unwrap();
        assert!(!c.codes.kinds.contains_key("bug"));
        assert_eq!(c.codes.default.as_deref(), Some("WRK"));
        let c = store
            .set_codes(
                "demo",
                crate::config::CodesChange {
                    clear: true,
                    ..Default::default()
                },
            )
            .unwrap();
        assert!(c.codes.is_default());
        assert!(!std::fs::read_to_string(&path).unwrap().contains("codes"));
    }

    /// FEAT-217 R-6: a batch numbers each item by its own prefix in bundle order; aliases resolve
    /// to the codes assigned.
    #[test]
    fn batch_numbers_each_kind_in_bundle_order() {
        let (store, d) = temp_store();
        own_board(&store, &d);
        kind_coded_project(&store);
        let ops: Vec<crate::batch::BatchOp> = serde_json::from_value(serde_json::json!([
            {"op":"feature.add","ref":"a","title":"A","milestone":"M","kind":"defect"},
            {"op":"feature.add","ref":"b","title":"B","milestone":"M"},
            {"op":"feature.add","ref":"c","title":"C","milestone":"M","kind":"bug","depends_on":["a","b"]},
            {"op":"feature.add","ref":"e","title":"E","milestone":"M","kind":"feature"},
            {"op":"feature.move","code":"c","to":"Scheduled"}
        ]))
        .unwrap();
        let results = store.apply_batch("demo", ops).unwrap();
        let codes: Vec<&str> = results[..4]
            .iter()
            .map(|r| r["code"].as_str().unwrap())
            .collect();
        assert_eq!(codes, ["DEF-001", "FTR-001", "DEF-002", "FTR-002"]);
        let p = store.load("demo").unwrap();
        let c = p.feature("DEF-002").unwrap();
        assert_eq!(c.depends_on, ["DEF-001", "FTR-001"]);
        assert_eq!(c.status, "Scheduled");
        assert_eq!(c.kind.as_deref(), Some("bug"));
    }

    /// FEAT-217 R-9: an unconfigured reader (an older kanbanr, in effect) loads a kind-coded item,
    /// links it in prose, and allocates FEAT- around it.
    #[test]
    fn an_unconfigured_reader_handles_kind_coded_items() {
        let (store, d) = temp_store();
        own_board(&store, &d);
        new_project(&store, "demo");
        store
            .add_feature_of_kind("demo", "x", "", "M", Some("DEF-001".into()), Some("defect"))
            .unwrap();
        let p = store.load("demo").unwrap();
        assert!(p.config.codes.is_default());
        assert_eq!(
            p.feature("DEF-001").unwrap().kind.as_deref(),
            Some("defect")
        );
        let index = crate::refs::BoardIndex::of(&store, &p).unwrap();
        let found = crate::refs::find("Fixes DEF-001; see SHA-256.", &index);
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(index.href(&found[0].reference).is_some());
        let next = store
            .add_feature_of_kind("demo", "y", "", "M", None, Some("defect"))
            .unwrap();
        assert_eq!(next.code, "FEAT-001");
    }

    /// FEAT-217 R-10: other config writes keep the codes.
    #[test]
    fn other_config_writes_keep_codes() {
        let (store, d) = temp_store();
        own_board(&store, &d);
        kind_coded_project(&store);
        let codes = store.read_project_config("demo").unwrap().codes;
        assert!(!codes.is_default());
        store
            .set_diagrams(
                "demo",
                crate::config::DiagramsConfig {
                    strict: true,
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(store.read_project_config("demo").unwrap().codes, codes);
        let cfg = store.read_project_config("demo").unwrap();
        store
            .set_workflow(
                "demo",
                cfg.statuses.clone(),
                cfg.transitions.clone(),
                None,
                None,
                None,
                None,
            )
            .unwrap();
        assert_eq!(store.read_project_config("demo").unwrap().codes, codes);
        store.set_coverage("demo", Vec::new()).unwrap();
        assert_eq!(store.read_project_config("demo").unwrap().codes, codes);
    }

    /// FEAT-217 R-11 (store): codes a hand edit broke refuse allocation, naming the problem; an
    /// explicit code still goes through.
    #[test]
    fn invalid_codes_refuse_allocation() {
        let (store, d) = temp_store();
        own_board(&store, &d);
        new_project(&store, "demo");
        let mut cfg = store.read_project_config("demo").unwrap();
        cfg.codes.kinds.insert("defect".into(), "def".into());
        store.save_config("demo", &cfg).unwrap();
        let err = store
            .add_feature_of_kind("demo", "x", "", "M", None, Some("defect"))
            .unwrap_err()
            .to_string();
        assert!(
            err.contains("kind 'defect'") && err.contains("config codes"),
            "{err}"
        );
        assert!(store.load("demo").unwrap().features.is_empty());
        store
            .add_feature("demo", "x", "", "M", Some("FEAT-001".into()))
            .unwrap();
    }

    #[test]
    fn transition_validation_respects_config() {
        let (store, _d) = temp_store();
        new_project(&store, "demo");
        let f = store
            .add_feature("demo", "Login", "spec", "M", None)
            .unwrap();
        // Default state is the declared default ("Planned").
        assert_eq!(f.status, "Planned");
        // Planned -> Completed is not allowed.
        let err = store
            .move_feature("demo", &f.code, "Completed")
            .unwrap_err();
        assert!(matches!(err, CoreError::TransitionNotAllowed { .. }));
        // Planned -> Scheduled is allowed.
        let f = store.move_feature("demo", &f.code, "Scheduled").unwrap();
        assert_eq!(f.status, "Scheduled");
    }

    #[test]
    fn new_feature_uses_declared_default_state() {
        let (store, _d) = temp_store();
        let mut cfg = ProjectConfig::default_for("demo");
        cfg.default_state = "Scheduled".to_string();
        store.init_project("demo", cfg).unwrap();
        store
            .add_milestone("demo", "M", "", vec![], Some("M".into()))
            .unwrap();
        let f = store.add_feature("demo", "X", "", "M", None).unwrap();
        assert_eq!(f.status, "Scheduled");
    }

    #[test]
    fn all_tasks_done_autocompletes_feature() {
        let (store, _d) = temp_store();
        new_project(&store, "demo");
        let f = store.add_feature("demo", "Login", "", "M", None).unwrap();
        store.move_feature("demo", &f.code, "Scheduled").unwrap();
        // Tasks live in todo-lists now; auto-complete spans ALL of a feature's lists.
        let tl1 = store
            .add_todo_list("demo", &f.code, "session 1", None)
            .unwrap();
        let tl2 = store
            .add_todo_list("demo", &f.code, "session 2", None)
            .unwrap();
        assert_eq!(tl1.code, "TL-001");
        assert_eq!(tl2.code, "TL-002");
        let t1 = store
            .add_task(
                "demo",
                &f.code,
                &tl1.code,
                "do a",
                None,
                &crate::store::TaskFields::default(),
            )
            .unwrap();
        store
            .add_task(
                "demo",
                &f.code,
                &tl2.code,
                "do b",
                None,
                &crate::store::TaskFields::default(),
            )
            .unwrap();
        assert_eq!(t1.key, "T1");
        // Completing only list 1's task does not complete the feature (list 2 still open).
        store
            .set_task_state("demo", &f.code, &tl1.code, "T1", TaskState::Completed)
            .unwrap();
        assert_eq!(
            store.load("demo").unwrap().feature(&f.code).unwrap().status,
            "Scheduled"
        );
        // Completing the last open task (in list 2) auto-completes the feature.
        let updated = store
            .set_task_state("demo", &f.code, &tl2.code, "T1", TaskState::Completed)
            .unwrap();
        assert_eq!(updated.status, "Completed");
    }

    /// FEAT-061: auto-completion is how most items actually finish. When it left no transition
    /// behind, every flow number was blind to the normal path and reported only on items someone
    /// had moved by hand.
    /// FEAT-075: the gate treated everything non-terminal as starting work, so parking an item in
    /// `Deferred` was refused for want of an approval. The only ways past were to approve work
    /// nobody intended to start, or to record an escape for a non-event — both of which teach that
    /// the escape is routine, which is what the gate exists to prevent.
    #[test]
    fn the_start_gate_fires_on_starting_work_and_not_on_parking() {
        use crate::models::FeatureDefinition;
        let (store, _d) = temp_store();
        new_project(&store, "demo");
        // The gate is dormant without a charter, so adopt one.
        crate::charter::save(
            &store,
            "demo",
            &crate::Charter {
                purpose: "Agree the reasoning before building.".into(),
                goals: vec![crate::charter::Goal {
                    id: "G-1".into(),
                    statement: "Nothing is built on reasoning nobody agreed to".into(),
                    ..Default::default()
                }],
                ..Default::default()
            },
        )
        .unwrap();
        let f = store
            .add_feature("demo", "Work", "spec", "M", None)
            .unwrap();
        store
            .set_feature_definition(
                "demo",
                &f.code,
                Some(FeatureDefinition {
                    statement: "Something worth agreeing to".into(),
                    ..Default::default()
                }),
            )
            .unwrap();

        // Parking it is not starting it: `Deferred` is not a column the board displays.
        assert!(
            !store
                .load("demo")
                .unwrap()
                .config
                .displayed_states
                .contains(&"Deferred".to_string()),
            "this test's premise: Deferred is not displayed"
        );
        let parked = store
            .move_feature_approved("demo", &f.code, "Deferred", None)
            .unwrap();
        assert_eq!(parked.status, "Deferred", "parking needs no approval");

        // Starting it still does.
        store.move_feature("demo", &f.code, "Planned").unwrap();
        let refused = store
            .move_feature_approved("demo", &f.code, "Scheduled", None)
            .unwrap_err();
        assert!(
            refused.to_string().contains("not approved"),
            "starting work is still gated: {refused}"
        );

        // And the recorded escape still works, for the case it was built for.
        let started = store
            .move_feature_approved(
                "demo",
                &f.code,
                "Scheduled",
                Some("shipping under a deadline"),
            )
            .unwrap();
        assert_eq!(started.status, "Scheduled");
        assert_eq!(
            started.definition.unwrap().started_unapproved,
            "shipping under a deadline"
        );
    }

    /// FEAT-072: an older binary reading a newer board found no files and reported an empty board.
    /// The user saw a dashboard with nothing on it — including no Completed items — and reasonably
    /// read it as data loss. Refusing by name is the whole point.
    #[test]
    fn a_board_newer_than_the_reader_is_refused_by_name() {
        use crate::config::CURRENT_SCHEMA_VERSION;
        let (store, d) = temp_store();
        new_project(&store, "demo");
        store
            .add_feature("demo", "Work", "# Work", "M", None)
            .unwrap();
        let config_path = d.path.join("projects/demo/config.yaml");

        // A board this build wrote: readable, and stamped with the version its content needs — the
        // base layout, since it declares no gates (FEAT-113).
        let config = store.load("demo").unwrap().config;
        assert_eq!(config.schema_version, crate::config::BASE_SCHEMA_VERSION);

        // A board from the future: refused, naming both versions and the remedy.
        let raw = std::fs::read_to_string(&config_path).unwrap();
        std::fs::write(
            &config_path,
            raw.replace(
                &format!("schema_version: {}", crate::config::BASE_SCHEMA_VERSION),
                &format!("schema_version: {}", CURRENT_SCHEMA_VERSION + 7),
            ),
        )
        .unwrap();
        let err = store.load("demo").unwrap_err();
        assert!(
            matches!(err, CoreError::SchemaTooNew { found, understood }
                if found == CURRENT_SCHEMA_VERSION + 7 && understood == CURRENT_SCHEMA_VERSION),
            "{err:?}"
        );
        let message = err.to_string();
        assert!(message.contains("newer kanbanr"), "{message}");
        assert!(
            message.contains("restart anything long-running"),
            "{message}"
        );
        // Every loader shares the guard — a metadata-only read must not slip past it.
        assert!(store.load_meta("demo").is_err());
        assert!(store.feature_spec("demo", "FEAT-001").is_err());

        // A board from the past was read as it stood, until revisions became canonical (FEAT-187):
        // read as it stands, every approval on it would show as lapsed. It is refused with the
        // remedy instead, and reads again once migrated.
        std::fs::write(
            &config_path,
            std::fs::read_to_string(&config_path).unwrap().replace(
                &format!("schema_version: {}", CURRENT_SCHEMA_VERSION + 7),
                "schema_version: 0",
            ),
        )
        .unwrap();
        let err = store.load("demo").unwrap_err();
        assert!(
            matches!(err, CoreError::NeedsMigration { found: 0, .. }),
            "{err:?}"
        );
        assert!(err.to_string().contains("kanbanr migrate"), "{err}");
        crate::migrate::migrate_to_v5(&store).unwrap();
        let old = store.load("demo").unwrap();
        assert_eq!(old.features.len(), 1, "an older board reads once migrated");
        assert_eq!(old.config.schema_version, CURRENT_SCHEMA_VERSION);
    }

    /// FEAT-071: a board written before the status folders moved under `features/` must keep
    /// working, and must come up to date on its next write without any file existing in neither
    /// place along the way.
    #[test]
    fn a_board_with_status_folders_at_the_root_is_migrated_on_the_next_write() {
        let (store, d) = temp_store();
        new_project(&store, "demo");
        let f = store
            .add_feature("demo", "Old", "# Old", "M", None)
            .unwrap();
        let project_dir = d.path.join("projects/demo");

        // Put the board back into the old shape: status folders at the project root.
        let from = project_dir.join("features").join("Planned");
        let to = project_dir.join("Planned");
        std::fs::rename(&from, &to).unwrap();
        std::fs::remove_dir_all(project_dir.join("features")).unwrap();
        assert!(to.join(format!("{}.yaml", f.code)).is_file());

        // Readable as it stands — an old board keeps working untouched.
        let loaded = store.load("demo").unwrap();
        assert_eq!(loaded.features.len(), 1);
        assert_eq!(loaded.feature(&f.code).unwrap().specification, "# Old");

        // The next write brings it up to date, and the item is in exactly one place.
        store
            .set_feature_attrs(
                "demo",
                &f.code,
                Some("chore".into()),
                None,
                None,
                None,
                None,
                None,
                None,
            )
            .unwrap();
        assert!(
            project_dir
                .join("features/Planned")
                .join(format!("{}.yaml", f.code))
                .is_file(),
            "moved under features/"
        );
        assert!(
            !to.exists(),
            "and the root folder is gone, not left as a duplicate"
        );
        // The spec moved with it, and nothing was lost.
        let loaded = store.load("demo").unwrap();
        assert_eq!(loaded.features.len(), 1);
        assert_eq!(loaded.feature(&f.code).unwrap().specification, "# Old");
        assert_eq!(
            loaded.feature(&f.code).unwrap().kind.as_deref(),
            Some("chore")
        );
    }

    /// FEAT-078: the review queue and `doctor` answered "what still needs agreement?" differently —
    /// the doctor named two items on the real board while the queue offered six, four of them
    /// Completed or deliberately Deferred. A signature on merged work changes nothing, and a queue
    /// padded with signatures that mean nothing is how the gate becomes theatre.
    #[test]
    fn the_review_queue_asks_only_where_agreement_still_matters() {
        use crate::models::FeatureDefinition;
        use serde_json::{Value, json};
        let (store, _d) = temp_store();
        new_project(&store, "demo");

        // One item per interesting status, each defined and none approved.
        let mut codes = Vec::new();
        for (title, status) in [
            ("Being built", "Scheduled"),
            ("Not started", "Planned"),
            ("Already done", "Completed"),
            ("Parked", "Deferred"),
            ("Dropped", "Out-of-Scope"),
        ] {
            let f = store.add_feature("demo", title, "spec", "M", None).unwrap();
            store
                .set_feature_definition(
                    "demo",
                    &f.code,
                    Some(FeatureDefinition {
                        statement: format!("{title} matters"),
                        ..Default::default()
                    }),
                )
                .unwrap();
            // Route through legal transitions: the default workflow has no Planned -> Completed.
            let route: &[&str] = match status {
                "Planned" => &[],
                "Completed" => &["Scheduled", "Completed"],
                other => &[other],
            };
            for step in route {
                store.move_feature("demo", &f.code, step).unwrap();
            }
            codes.push((f.code, status));
        }

        let out = crate::dispatch::dispatch(&store, "GET", "/projects/demo/review", None).unwrap();
        let queue: Vec<Value> = serde_json::from_str(&out).unwrap();
        let listed: Vec<&str> = queue.iter().map(|v| v["code"].as_str().unwrap()).collect();

        // Completed, Deferred and the no-op disposition are not decisions anyone can still make.
        let expected: Vec<&str> = codes
            .iter()
            .filter(|(_, s)| *s == "Scheduled" || *s == "Planned")
            .map(|(c, _)| c.as_str())
            .collect();
        assert_eq!(listed, expected, "queue: {listed:?}");

        // R-2: work already being built without agreement is asked about first.
        assert_eq!(
            queue[0]["code"].as_str().unwrap(),
            codes[0].0,
            "the item already being worked on must come first"
        );

        // R-3: the queue's membership is the doctor's scope gate, not a second opinion on it.
        let project = store.load("demo").unwrap();
        for (code, status) in &codes {
            let live = crate::graph::is_live_work(&project.config, status);
            assert_eq!(
                live,
                listed.contains(&code.as_str()),
                "{code} ({status}): queue and scope gate disagree"
            );
        }

        // And an approved item drops out regardless of status.
        crate::dispatch::dispatch(
            &store,
            "POST",
            &format!("/projects/demo/features/{}/approve", codes[0].0),
            Some(&json!({ "by": "Ada L" })),
        )
        .unwrap();
        let out = crate::dispatch::dispatch(&store, "GET", "/projects/demo/review", None).unwrap();
        let queue: Vec<Value> = serde_json::from_str(&out).unwrap();
        assert_eq!(queue.len(), expected.len() - 1);
    }

    /// FEAT-077 R-1: a verdict must name who gave it. Dispatch used to default `by` to "unknown",
    /// so any caller that forgot the field produced an approval attributable to nobody — which is
    /// how the monitor came to record twenty-eight of them as "reviewed in the monitor", a place.
    #[test]
    fn a_verdict_with_no_named_approver_is_refused() {
        use crate::models::FeatureDefinition;
        use serde_json::json;
        let (store, _d) = temp_store();
        new_project(&store, "demo");
        let f = store
            .add_feature("demo", "Cart", "spec", "M", None)
            .unwrap();
        store
            .set_feature_definition(
                "demo",
                &f.code,
                Some(FeatureDefinition {
                    statement: "Keep a cart for 7 days".into(),
                    ..Default::default()
                }),
            )
            .unwrap();

        let approve = format!("/projects/demo/features/{}/approve", f.code);
        for body in [json!({}), json!({ "by": "" }), json!({ "by": "   " })] {
            let err = crate::dispatch::dispatch(&store, "POST", &approve, Some(&body))
                .expect_err("an unattributable approval must be refused");
            assert!(
                err.to_string().contains("must name who gave it"),
                "unhelpful refusal: {err}"
            );
        }
        // And it left nothing behind: the item is still waiting for agreement.
        let project = store.load("demo").unwrap();
        let untouched = project.feature(&f.code).unwrap();
        assert!(untouched.definition.as_ref().unwrap().approval.is_none());

        // A named approver is accepted, and the name is what gets recorded.
        crate::dispatch::dispatch(&store, "POST", &approve, Some(&json!({ "by": "Ada L" })))
            .unwrap();
        let project = store.load("demo").unwrap();
        let approved = project.feature(&f.code).unwrap();
        assert_eq!(
            approved
                .definition
                .as_ref()
                .unwrap()
                .approval
                .as_ref()
                .unwrap()
                .by,
            "Ada L"
        );

        // Withdrawing carries the same requirement — the record of who took it back matters more.
        let un = format!("/projects/demo/features/{}/unapprove", f.code);
        assert!(
            crate::dispatch::dispatch(&store, "POST", &un, Some(&json!({ "reason": "changed" })))
                .is_err()
        );
    }

    /// FEAT-109 R-1: work finished under a recorded bypass is still a question for a person. It
    /// used to reach only the doctor, and ratifying it only the CLI; the review queue now asks it,
    /// first, and stops asking once it is ratified. An item finished WITHOUT a bypass stays out.
    #[test]
    fn the_review_queue_lists_work_finished_without_agreement() {
        use crate::models::FeatureDefinition;
        use serde_json::{Value, json};
        let (store, _d) = temp_store();
        new_project(&store, "demo");
        // The start gate is enforced once a charter is adopted; an override only counts when
        // a gate needed it (DEF-056).
        adopt_charter(&store, "demo");
        let define = |code: &str| {
            store
                .set_feature_definition(
                    "demo",
                    code,
                    Some(FeatureDefinition {
                        statement: "Keep a cart for 7 days".into(),
                        ..Default::default()
                    }),
                )
                .unwrap();
        };
        let queue = || -> Vec<Value> {
            let out =
                crate::dispatch::dispatch(&store, "GET", "/projects/demo/review", None).unwrap();
            serde_json::from_str(&out).unwrap()
        };

        let waiting = store
            .add_feature("demo", "Waiting", "spec", "M", None)
            .unwrap();
        define(&waiting.code);
        let bypassed = store
            .add_feature("demo", "Bypassed", "spec", "M", None)
            .unwrap();
        define(&bypassed.code);
        store
            .move_feature_approved("demo", &bypassed.code, "Scheduled", Some("urgent"))
            .unwrap();
        store
            .move_feature("demo", &bypassed.code, "Completed")
            .unwrap();
        // Finished without ever having been asked: not a bypass, so not a ratification question.
        let done = store
            .add_feature("demo", "Done", "spec", "M", None)
            .unwrap();
        define(&done.code);
        store.move_feature("demo", &done.code, "Scheduled").unwrap();
        store.move_feature("demo", &done.code, "Completed").unwrap();

        let q = queue();
        let codes: Vec<&str> = q.iter().filter_map(|v| v["code"].as_str()).collect();
        assert_eq!(
            codes,
            [bypassed.code.as_str(), waiting.code.as_str()],
            "{q:?}"
        );
        assert_eq!(q[0]["approval"], "unratified");
        assert_eq!(q[0]["started_unapproved"], "urgent");
        assert_eq!(q[1]["approval"], "missing");

        crate::dispatch::dispatch(
            &store,
            "POST",
            &format!("/projects/demo/features/{}/ratify", bypassed.code),
            Some(&json!({ "by": "Ada L" })),
        )
        .unwrap();
        assert!(
            !queue().iter().any(|v| v["code"] == bypassed.code.as_str()),
            "a ratified item leaves the queue"
        );
    }

    /// DEF-013: a finished item whose approval lapsed was agreed once and the text then changed,
    /// so it is listed (after live work) and can be approved again; never-approved, current and
    /// no-op ones stay out.
    #[test]
    fn the_review_queue_lists_finished_work_whose_approval_lapsed() {
        use crate::models::FeatureDefinition;
        use serde_json::{Value, json};
        let (store, _d) = temp_store();
        new_project(&store, "demo");
        let define = |code: &str, statement: &str| {
            store
                .set_feature_definition(
                    "demo",
                    code,
                    Some(FeatureDefinition {
                        statement: statement.into(),
                        ..Default::default()
                    }),
                )
                .unwrap();
        };
        let approve = |code: &str| {
            crate::dispatch::dispatch(
                &store,
                "POST",
                &format!("/projects/demo/features/{code}/approve"),
                Some(&json!({ "by": "Ada L" })),
            )
            .unwrap();
        };
        let queue = || -> Vec<Value> {
            let out =
                crate::dispatch::dispatch(&store, "GET", "/projects/demo/review", None).unwrap();
            serde_json::from_str(&out).unwrap()
        };
        let item = |title: &str| {
            store
                .add_feature("demo", title, "spec", "M", None)
                .unwrap()
                .code
        };
        let finish = |code: &str| {
            store.move_feature("demo", code, "Scheduled").unwrap();
            store.move_feature("demo", code, "Completed").unwrap();
        };

        let live = item("Live");
        define(&live, "Live work");
        let lapsed = item("Lapsed");
        define(&lapsed, "Before");
        approve(&lapsed);
        define(&lapsed, "After");
        finish(&lapsed);
        let current = item("Current");
        define(&current, "Agreed");
        approve(&current);
        finish(&current);
        let never = item("Never");
        define(&never, "Never agreed");
        finish(&never);
        let dropped = item("Dropped");
        define(&dropped, "Before");
        approve(&dropped);
        define(&dropped, "After");
        store
            .move_feature("demo", &dropped, "Out-of-Scope")
            .unwrap();

        let q = queue();
        let codes: Vec<&str> = q.iter().filter_map(|v| v["code"].as_str()).collect();
        assert_eq!(codes, [live.as_str(), lapsed.as_str()], "{q:?}");
        assert_eq!(q[0]["finished"], false);
        assert_eq!(q[1]["finished"], true);
        assert_eq!(q[1]["approval"], "lapsed");
        assert_eq!(q[1]["status"], "Completed");

        crate::dispatch::dispatch(
            &store,
            "POST",
            &format!("/projects/demo/features/{lapsed}/approve"),
            Some(&json!({ "by": "Ada L", "shown_rev": q[1]["rev"] })),
        )
        .unwrap();
        assert!(
            !queue().iter().any(|v| v["code"] == lapsed.as_str()),
            "a re-approved finished item leaves the queue"
        );
    }

    /// FEAT-080: agreement given AFTER the work is a different claim from agreement given before
    /// it, and the record has to be able to say which. Twenty-nine items on this board were
    /// reconciled by approving them late, each indistinguishable from prior agreement — which
    /// erases the one distinction the whole gate exists to draw.
    #[test]
    fn agreement_after_the_work_is_recorded_as_a_different_verdict() {
        use crate::models::{ApprovalState, FeatureDefinition};
        use serde_json::{Value, json};
        let (store, _d) = temp_store();
        new_project(&store, "demo");
        // The start gate is enforced once a charter is adopted; an override only counts when
        // a gate needed it (DEF-056).
        adopt_charter(&store, "demo");

        let define = |code: &str| {
            store
                .set_feature_definition(
                    "demo",
                    code,
                    Some(FeatureDefinition {
                        statement: "Keep a cart for 7 days".into(),
                        ..Default::default()
                    }),
                )
                .unwrap();
        };

        // An item that never took the bypass cannot be ratified — that would make ratification a
        // shortcut around review rather than an answer to a question that was actually asked.
        let plain = store
            .add_feature("demo", "Plain", "spec", "M", None)
            .unwrap();
        define(&plain.code);
        let err = store
            .ratify_feature("demo", &plain.code, "Ada L", "")
            .expect_err("ratifying an item that never bypassed must be refused");
        assert!(err.to_string().contains("nothing to ratify"), "{err}");
        assert!(
            err.to_string().contains("kanbanr approve"),
            "it must name the right command: {err}"
        );

        // An item that DID start under a recorded bypass.
        let f = store
            .add_feature("demo", "Cart", "spec", "M", None)
            .unwrap();
        define(&f.code);
        store
            .move_feature_approved("demo", &f.code, "Scheduled", Some("urgent"))
            .unwrap();
        let project = store.load("demo").unwrap();
        let def = project
            .feature(&f.code)
            .unwrap()
            .definition
            .as_ref()
            .unwrap();
        assert_eq!(def.approval_state(), ApprovalState::Missing);
        assert!(
            !def.started_unapproved.trim().is_empty(),
            "the bypass is on the record"
        );

        // Ratifying answers it, and says so as its own verdict.
        crate::dispatch::dispatch(
            &store,
            "POST",
            &format!("/projects/demo/features/{}/ratify", f.code),
            Some(&json!({ "by": "Ada L", "reason": "reviewed after the fact" })),
        )
        .unwrap();
        let project = store.load("demo").unwrap();
        let def = project
            .feature(&f.code)
            .unwrap()
            .definition
            .as_ref()
            .unwrap();
        assert_eq!(
            def.approval_state(),
            ApprovalState::Ratified,
            "ratified is NOT the same state as approved"
        );
        assert!(def.was_ratified());
        assert_eq!(def.approvals.last().unwrap().verdict, "ratified");
        assert_eq!(
            def.approvals.last().unwrap().reason,
            "reviewed after the fact"
        );
        // The bypass reason survives: it is history, and the charter says raw data is not discarded.
        assert!(!def.started_unapproved.trim().is_empty());

        // It satisfies the gate — agreed is agreed, however late.
        store
            .move_feature_approved("demo", &f.code, "Completed", None)
            .unwrap();

        // And it leaves the review queue, because it is no longer a decision waiting to be made.
        let out = crate::dispatch::dispatch(&store, "GET", "/projects/demo/review", None).unwrap();
        let queue: Vec<Value> = serde_json::from_str(&out).unwrap();
        assert!(
            !queue.iter().any(|v| v["code"] == f.code.as_str()),
            "a ratified item is not still awaiting review: {queue:?}"
        );

        // Editing the definition afterwards lapses it, exactly as an ordinary approval lapses —
        // the agreement no longer covers what was built.
        store
            .set_feature_definition(
                "demo",
                &f.code,
                Some(FeatureDefinition {
                    statement: "Keep a cart for 30 days".into(),
                    ..Default::default()
                }),
            )
            .unwrap();
        let project = store.load("demo").unwrap();
        let def = project
            .feature(&f.code)
            .unwrap()
            .definition
            .as_ref()
            .unwrap();
        assert_eq!(def.approval_state(), ApprovalState::Lapsed);
    }

    /// FEAT-069: an approval recorded in error had no remedy. Found the direct way — Claude
    /// approved an item on the user's behalf, which the method forbids, and nothing could undo it.
    #[test]
    fn an_approval_can_be_withdrawn_and_the_record_survives() {
        use crate::models::{ApprovalState, FeatureDefinition};
        let (store, _d) = temp_store();
        new_project(&store, "demo");
        let f = store
            .add_feature("demo", "Cart", "spec", "M", None)
            .unwrap();
        store
            .set_feature_definition(
                "demo",
                &f.code,
                Some(FeatureDefinition {
                    statement: "Keep a cart for 7 days".into(),
                    ..Default::default()
                }),
            )
            .unwrap();

        // Nothing to withdraw before anything was agreed.
        assert!(
            store
                .unapprove_feature("demo", &f.code, "me", "why")
                .is_err()
        );

        let approved = store.approve_feature("demo", &f.code, "the user").unwrap();
        let definition = approved.definition.as_ref().unwrap();
        let rev_when_approved = definition.content_rev();
        assert_eq!(definition.approval_state(), ApprovalState::Current);
        assert_eq!(definition.approvals.len(), 1);
        assert_eq!(definition.approvals[0].verdict, "approved");

        let withdrawn = store
            .unapprove_feature("demo", &f.code, "the user", "approved by the wrong hand")
            .unwrap();
        let definition = withdrawn.definition.as_ref().unwrap();
        // The agreement is gone…
        assert!(definition.approval.is_none());
        assert_eq!(definition.approval_state(), ApprovalState::Missing);
        // …and both verdicts are kept, with the reason the withdrawal needed.
        assert_eq!(definition.approvals.len(), 2);
        assert_eq!(definition.approvals[1].verdict, "withdrawn");
        assert_eq!(definition.approvals[1].reason, "approved by the wrong hand");
        assert_eq!(
            definition.approvals[0].verdict, "approved",
            "nothing was removed"
        );

        // Recording either verdict must never itself change what was agreed to.
        assert_eq!(
            definition.content_rev(),
            rev_when_approved,
            "the record of who agreed is not part of the scope they agreed to"
        );

        // Approving again is a third entry, not an edit of the first.
        let again = store.approve_feature("demo", &f.code, "the user").unwrap();
        let definition = again.definition.as_ref().unwrap();
        assert_eq!(definition.approvals.len(), 3);
        assert_eq!(definition.approval_state(), ApprovalState::Current);
        assert_eq!(definition.content_rev(), rev_when_approved);
    }

    #[test]
    fn redefine_keeps_the_approval_history() {
        use crate::models::FeatureDefinition;
        let (store, _d) = temp_store();
        new_project(&store, "demo");
        let f = store
            .add_feature("demo", "Cart", "spec", "M", None)
            .unwrap();
        let def = FeatureDefinition {
            statement: "Keep a cart for 7 days".into(),
            ..Default::default()
        };
        store
            .set_feature_definition("demo", &f.code, Some(def.clone()))
            .unwrap();
        store.approve_feature("demo", &f.code, "the user").unwrap();
        store
            .unapprove_feature("demo", &f.code, "the user", "why")
            .unwrap();
        let after = store
            .set_feature_definition("demo", &f.code, Some(def))
            .unwrap();
        let history = &after.definition.unwrap().approvals;
        assert_eq!(history.len(), 2);
        assert_eq!(history[0].verdict, "approved");
        assert_eq!(history[1].verdict, "withdrawn");
    }

    #[test]
    fn redefine_keeps_the_signoffs_and_lapses_them() {
        use crate::models::FeatureDefinition;
        let (store, _d, code) = gated_board(crate::config::Gate {
            signoffs: vec!["design-review".into()],
            ..Default::default()
        });
        let signed = store
            .signoff_feature("demo", &code, "design-review", "Ada L", "", "")
            .unwrap();
        let old = signed.definition.unwrap();
        assert!(old.signoff_current("design-review").is_some());
        let after = store
            .set_feature_definition(
                "demo",
                &code,
                Some(FeatureDefinition {
                    statement: "A different statement entirely".into(),
                    ..Default::default()
                }),
            )
            .unwrap();
        let def = after.definition.unwrap();
        assert_eq!(def.signoffs, old.signoffs, "the entry remains");
        assert!(
            def.signoff_current("design-review").is_none(),
            "and reads as lapsed"
        );
        assert!(def.signoff_latest("design-review").is_some());
    }

    #[test]
    fn redefine_does_not_double_history_the_file_holds() {
        use crate::models::FeatureDefinition;
        let (store, _d, code) = gated_board(crate::config::Gate {
            signoffs: vec!["design-review".into()],
            ..Default::default()
        });
        let signed = store
            .signoff_feature("demo", &code, "design-review", "Ada L", "", "")
            .unwrap();
        let old = signed.definition.unwrap();
        let mut incoming: FeatureDefinition = old.clone();
        let mut extra = old.signoffs[0].clone();
        extra.id = "release".into();
        incoming.signoffs.push(extra.clone());
        let after = store
            .set_feature_definition("demo", &code, Some(incoming))
            .unwrap();
        let def = after.definition.unwrap();
        assert_eq!(def.approvals, old.approvals, "approvals once each");
        assert_eq!(def.signoffs.len(), old.signoffs.len() + 1);
        assert_eq!(&def.signoffs[..old.signoffs.len()], &old.signoffs[..]);
        assert_eq!(def.signoffs.last().unwrap(), &extra, "the new one last");
    }

    #[test]
    fn auto_completion_records_the_move_like_any_other() {
        let (store, _d) = temp_store();
        new_project(&store, "demo");
        let f = store
            .add_feature("demo", "Login", "spec", "M", None)
            .unwrap();
        store.move_feature("demo", &f.code, "Scheduled").unwrap();
        let tl = store.add_todo_list("demo", &f.code, "s1", None).unwrap();
        store
            .add_task(
                "demo",
                &f.code,
                &tl.code,
                "do a",
                None,
                &crate::store::TaskFields::default(),
            )
            .unwrap();

        let done = store
            .set_task_state("demo", &f.code, &tl.code, "T1", TaskState::Completed)
            .unwrap();
        assert_eq!(done.status, "Completed");
        let steps: Vec<(&str, &str)> = done
            .history
            .iter()
            .map(|t| (t.from.as_str(), t.to.as_str()))
            .collect();
        assert_eq!(
            steps,
            vec![("Planned", "Scheduled"), ("Scheduled", "Completed")],
            "the auto-completion is in the history beside the manual move"
        );
        assert!(!done.history[1].at.is_empty());

        // Renaming a status is not a move: the item stayed where it was, the label changed.
        store.rename_status("demo", "Completed", "Shipped").unwrap();
        let after = store
            .load("demo")
            .unwrap()
            .feature(&f.code)
            .unwrap()
            .clone();
        assert_eq!(after.status, "Shipped");
        assert_eq!(after.history.len(), 2, "no phantom transition for a rename");
    }

    #[test]
    fn milestone_dependency_cycle_is_rejected() {
        let (store, _d) = temp_store();
        new_project(&store, "demo");
        store
            .add_milestone("demo", "A", "", vec![], Some("A".into()))
            .unwrap();
        store
            .add_milestone("demo", "B", "", vec!["A".into()], Some("B".into()))
            .unwrap();
        // Now make A depend on B -> cycle.
        let err = store
            .edit_milestone("demo", "A", None, None, Some(vec!["B".into()]))
            .unwrap_err();
        assert!(matches!(err, CoreError::DependencyCycle(_)));
    }

    #[test]
    fn unknown_dependency_is_rejected() {
        let (store, _d) = temp_store();
        new_project(&store, "demo");
        let err = store
            .add_milestone("demo", "A", "", vec!["NOPE".into()], Some("A".into()))
            .unwrap_err();
        assert!(matches!(err, CoreError::UnknownDependency(_)));
    }

    #[test]
    fn status_change_moves_the_files() {
        let (store, d) = temp_store();
        new_project(&store, "demo");
        let f = store
            .add_feature("demo", "Login", "# spec", "M", None)
            .unwrap();
        let proj = d.path.join("projects").join("demo");
        // Default state is "Planned", so the files start in Planned/.
        let planned_yaml = proj.join("features").join("Planned").join("FEAT-001.yaml");
        let planned_spec = proj
            .join("features")
            .join("Planned")
            .join("features-spec")
            .join("FEAT-001.md");
        assert!(planned_yaml.is_file(), "yaml should start in Planned/");
        assert!(
            planned_spec.is_file(),
            "spec md should start in Planned/features-spec/"
        );

        store.move_feature("demo", &f.code, "Scheduled").unwrap();
        assert!(!planned_yaml.exists(), "old yaml removed after move");
        assert!(!planned_spec.exists(), "old spec removed after move");
        assert!(
            proj.join("features")
                .join("Scheduled")
                .join("FEAT-001.yaml")
                .is_file()
        );
        assert!(
            proj.join("features")
                .join("Scheduled")
                .join("features-spec")
                .join("FEAT-001.md")
                .is_file()
        );

        // The yaml metadata must NOT contain the specification (it lives in the .md).
        let yaml = std::fs::read_to_string(
            proj.join("features")
                .join("Scheduled")
                .join("FEAT-001.yaml"),
        )
        .unwrap();
        assert!(
            !yaml.contains("specification"),
            "spec must not be in the yaml"
        );
        // Spec survives the move and reloads.
        assert_eq!(
            store
                .load("demo")
                .unwrap()
                .feature(&f.code)
                .unwrap()
                .specification,
            "# spec"
        );
    }

    #[test]
    fn feature_persists_as_yaml_and_reloads() {
        let (store, _d) = temp_store();
        new_project(&store, "demo");
        let f = store
            .add_feature("demo", "Login", "# spec", "M", None)
            .unwrap();
        assert_eq!(f.code, "FEAT-001");
        let reloaded = store.load("demo").unwrap();
        assert_eq!(reloaded.features.len(), 1);
        assert_eq!(reloaded.features[0].title, "Login");
    }

    #[test]
    fn load_meta_omits_specs_load_keeps_them() {
        let (store, _d) = temp_store();
        new_project(&store, "demo");
        store
            .add_feature("demo", "Login", "# the full spec body", "M", None)
            .unwrap();

        // load_meta returns correct metadata but EMPTY specification bodies.
        let meta = store.load_meta("demo").unwrap();
        assert_eq!(meta.features.len(), 1);
        let f = &meta.features[0];
        assert_eq!(f.code, "FEAT-001");
        assert_eq!(f.title, "Login");
        assert_eq!(f.status, "Planned");
        assert_eq!(f.milestone, "M");
        assert_eq!(f.specification, "", "load_meta must not populate specs");

        // feature_spec loads the one body on demand.
        assert_eq!(
            store.feature_spec("demo", "FEAT-001").unwrap(),
            "# the full spec body"
        );
        // Unknown code is a not-found error.
        assert!(matches!(
            store.feature_spec("demo", "NOPE").unwrap_err(),
            CoreError::FeatureNotFound(_)
        ));

        // load() still returns the full spec (its contract is unchanged).
        let full = store.load("demo").unwrap();
        assert_eq!(
            full.feature("FEAT-001").unwrap().specification,
            "# the full spec body"
        );
    }

    #[test]
    fn index_is_written_on_add_and_matches_meta_then_rebuilds() {
        let (store, d) = temp_store();
        new_project(&store, "demo");
        let a = store
            .add_feature("demo", "A", "# spec a", "M", None)
            .unwrap();
        store
            .set_feature_attrs(
                "demo",
                &a.code,
                Some("chore".into()),
                Some("high".into()),
                None,
                Some("alice".into()),
                Some("core".into()),
                Some(vec!["infra".into()]),
                None,
            )
            .unwrap();
        store
            .add_feature("demo", "B", "# spec b", "M", None)
            .unwrap();

        // index.yaml is written on a feature mutation and lives at the project root.
        let index_file = d.path.join("projects").join("demo").join("index.yaml");
        assert!(index_file.is_file(), "index.yaml should be written on add");
        // It must NOT carry spec bodies.
        let raw = std::fs::read_to_string(&index_file).unwrap();
        assert!(!raw.contains("spec a") && !raw.contains("specification"));

        // load_index matches load_meta (same codes/status/attrs, with done/total counts).
        let index = store.load_index("demo").unwrap();
        let meta = store.load_meta("demo").unwrap();
        assert_eq!(index.len(), meta.features.len());
        for f in &meta.features {
            let e = index.iter().find(|e| e.code == f.code).unwrap();
            assert_eq!(e.status, f.status);
            assert_eq!(e.milestone, f.milestone);
            assert_eq!(e.kind, f.kind);
            assert_eq!(e.priority, f.priority);
            assert_eq!(e.assignee, f.assignee);
            assert_eq!(e.team, f.team);
            assert_eq!(e.labels, f.labels);
            assert_eq!(e.done, f.done_count());
            assert_eq!(e.total, f.task_count());
        }

        // rebuild_index reconstructs the file after deletion.
        std::fs::remove_file(&index_file).unwrap();
        assert!(!index_file.exists());
        store.rebuild_index("demo").unwrap();
        assert!(index_file.is_file(), "rebuild_index recreates index.yaml");
        assert_eq!(store.load_index("demo").unwrap(), index);

        // load_index also self-heals: a missing file is rebuilt on read.
        std::fs::remove_file(&index_file).unwrap();
        let healed = store.load_index("demo").unwrap();
        assert!(index_file.is_file());
        assert_eq!(healed, index);
    }

    #[test]
    fn no_op_states_are_non_displayed_and_inert() {
        let (store, _d) = temp_store();
        new_project(&store, "demo");
        let p = store.load("demo").unwrap();
        // The 3 default no-op states exist and are NOT displayed.
        assert!(p.config.no_op_states.iter().any(|s| s == "Out-of-Scope"));
        for n in &p.config.no_op_states {
            assert!(
                !p.config.displayed_states.contains(n),
                "no-op must be non-displayed"
            );
        }
        // A feature in a no-op state stays inert: finishing its tasks does NOT auto-complete it.
        let f = store.add_feature("demo", "F", "", "M", None).unwrap();
        store.move_feature("demo", &f.code, "Out-of-Scope").unwrap();
        let tl = store.add_todo_list("demo", &f.code, "x", None).unwrap();
        store
            .add_task(
                "demo",
                &f.code,
                &tl.code,
                "t",
                None,
                &crate::store::TaskFields::default(),
            )
            .unwrap();
        let updated = store
            .set_task_state("demo", &f.code, &tl.code, "T1", TaskState::Completed)
            .unwrap();
        assert_eq!(updated.status, "Out-of-Scope", "no-op state is inert");
        // A no-op state can never be displayed.
        assert!(matches!(
            store
                .set_displayed_states("demo", vec!["Out-of-Scope".into()])
                .unwrap_err(),
            CoreError::DisplayedNoOp(_)
        ));
    }

    #[test]
    fn referential_integrity_guards_deletes() {
        let (store, _d) = temp_store();
        new_project(&store, "demo"); // seeds milestone "M"
        store.add_feature("demo", "F", "", "M", None).unwrap();

        // Milestone "M" is referenced by the feature -> cannot delete.
        assert!(matches!(
            store.delete_milestone("demo", "M").unwrap_err(),
            CoreError::MilestoneInUse(_, 1)
        ));
        // The feature's current status (Planned) is in use -> cannot be removed by a workflow reset.
        let wf = store.set_workflow(
            "demo",
            vec!["Scheduled".into(), "Completed".into()], // drops Planned (in use)
            Default::default(),
            None,
            None,
            None,
            None,
        );
        assert!(matches!(wf.unwrap_err(), CoreError::StatusInUse(_, 1)));
        // A project with feature items can NEVER be deleted (features are permanent — no delete).
        assert!(matches!(
            store.delete_project("demo").unwrap_err(),
            CoreError::ProjectNotEmpty(_, _, _)
        ));

        // Milestones are removable when unreferenced; an empty project deletes cleanly.
        store
            .init_project("empty", ProjectConfig::default_for("empty"))
            .unwrap();
        store
            .add_milestone("empty", "Marker", "", vec![], Some("MK".into()))
            .unwrap();
        store.delete_milestone("empty", "MK").unwrap(); // no features reference it
        store.delete_project("empty").unwrap(); // now empty
        assert!(!store.project_exists("empty"));
    }

    #[test]
    fn batch_applies_bundle_with_ref_aliases() {
        let (store, _d) = temp_store();
        new_project(&store, "demo");
        let ops: Vec<crate::batch::BatchOp> = serde_json::from_value(serde_json::json!([
            {"op":"milestone.add","ref":"m1","name":"Auth","code":"MS-9"},
            {"op":"feature.add","ref":"f1","title":"Login","milestone":"m1","spec":"# Login"},
            {"op":"feature.move","code":"f1","to":"Scheduled"},
            {"op":"todo.add","ref":"t1","feature":"f1","description":"session 1"},
            {"op":"task.add","feature":"f1","todo":"t1","text":"do it"},
            {"op":"task.state","feature":"f1","todo":"t1","key":"T1","state":"Completed"},
            {"op":"doc.write","path":"design/overview","content":"# Overview"}
        ]))
        .unwrap();
        let results = store.apply_batch("demo", ops).unwrap();
        assert_eq!(results.len(), 7);

        let p = store.load("demo").unwrap();
        let f = p.features.iter().find(|f| f.title == "Login").unwrap();
        assert_eq!(
            f.milestone, "MS-9",
            "ref alias resolved to the new milestone code"
        );
        // Scheduled then all-tasks-done -> auto-completed.
        assert_eq!(f.status, "Completed");
        assert_eq!(f.todo_lists.len(), 1);
        assert!(store.read_doc("demo", "design/overview.md").is_ok());

        // A failing op reports its index.
        let bad: Vec<crate::batch::BatchOp> = serde_json::from_value(serde_json::json!([
            {"op":"feature.add","title":"X","milestone":"NOPE"}
        ]))
        .unwrap();
        assert!(matches!(
            store.apply_batch("demo", bad).unwrap_err(),
            CoreError::BatchOpFailed(0, _)
        ));
    }

    /// FEAT-093: a batch whose sixth op failed left five applied — an item auto-completed, the
    /// index rewritten — on disk and uncommitted, because the failure path flushed what had run and
    /// the caller commits only on success. The contract is all or nothing, and that is asserted on
    /// the FILES, not on a reload that could share the same in-memory mistake.
    #[test]
    fn a_failed_batch_leaves_the_board_untouched() {
        let (store, dir) = temp_store();
        new_project(&store, "demo");
        let f = store
            .add_feature("demo", "Cart", "spec", "M", None)
            .unwrap();
        store
            .apply_batch(
                "demo",
                ops(serde_json::json!([
                    {"op":"todo.add","ref":"t","feature":f.code,"description":"work"},
                    {"op":"task.add","feature":f.code,"todo":"t","text":"one"},
                    {"op":"doc.write","path":"notes/keep.md","content":"original"},
                ])),
            )
            .unwrap();

        // Every file under the project, with its bytes, before the failing bundle.
        let snapshot = |root: &std::path::Path| {
            let mut all = std::collections::BTreeMap::new();
            let mut stack = vec![root.to_path_buf()];
            while let Some(d) = stack.pop() {
                for e in std::fs::read_dir(&d).unwrap().flatten() {
                    let p = e.path();
                    if p.is_dir() {
                        if p.file_name().is_some_and(|n| n == ".git") {
                            continue;
                        }
                        stack.push(p);
                    } else {
                        all.insert(p.clone(), std::fs::read(&p).unwrap());
                    }
                }
            }
            all
        };
        let before = snapshot(&dir.path);

        // The shape of the real failure: ops that move state and write docs, then one that fails.
        let err = store
            .apply_batch(
                "demo",
                ops(serde_json::json!([
                    {"op":"feature.move","code":f.code,"to":"Scheduled"},
                    {"op":"task.state","feature":f.code,"todo":"TL-001","key":"T1","state":"Completed"},
                    {"op":"doc.write","path":"notes/keep.md","content":"OVERWRITTEN"},
                    {"op":"doc.write","path":"notes/new.md","content":"should never exist"},
                    {"op":"task.state","feature":f.code,"todo":"TL-001","key":"T9","state":"Completed"},
                ])),
            )
            .expect_err("the last op names a task that does not exist");
        assert!(matches!(err, CoreError::BatchOpFailed(4, _)), "{err}");

        let after = snapshot(&dir.path);
        let changed: Vec<_> = after
            .iter()
            .filter(|(p, b)| before.get(*p) != Some(*b))
            .map(|(p, _)| p.display().to_string())
            .chain(
                before
                    .keys()
                    .filter(|p| !after.contains_key(*p))
                    .map(|p| p.display().to_string()),
            )
            .collect();
        assert!(
            changed.is_empty(),
            "a failed batch must change nothing on disk, but these changed: {changed:?}"
        );
        assert_eq!(
            store.load("demo").unwrap().feature(&f.code).unwrap().status,
            "Planned"
        );
        assert_eq!(store.read_doc("demo", "notes/keep.md").unwrap(), "original");
        assert!(store.read_doc("demo", "notes/new.md").is_err());
    }

    fn ops(v: serde_json::Value) -> Vec<crate::batch::BatchOp> {
        serde_json::from_value(v).unwrap()
    }

    #[test]
    fn batch_import_records_provenance_and_preserves_the_original() {
        let (store, _d) = temp_store();
        new_project(&store, "demo");
        let results = store
            .apply_batch(
                "demo",
                ops(serde_json::json!([
                    {"op":"milestone.add","ref":"m","name":"Imported","code":"MS-1"},
                    {"op":"feature.add","ref":"a","title":"Fix  login ","milestone":"m",
                     "spec":"# Fix login",
                     "source":{"system":"file","ref":"TODO.md:14","revision":"a1b2c3d"},
                     "original":"- [ ] Fix login (see ```notes```)"},
                    {"op":"feature.add","title":"Crash on save","milestone":"m",
                     "source":{"system":"github","ref":"acme/app#12","url":"https://github.com/acme/app/issues/12"},
                     "issue":{"system":"github","repo":"acme/app","number":12,"url":"https://github.com/acme/app/issues/12"}}
                ])),
            )
            .unwrap();
        assert_eq!(results.len(), 3);

        let p = store.load("demo").unwrap();
        let a = p
            .features
            .iter()
            .find(|f| f.title == "Fix  login ")
            .unwrap();
        let src = a.source.as_ref().unwrap();
        assert_eq!(src.reference, "TODO.md:14");
        assert_eq!(src.revision.as_deref(), Some("a1b2c3d"));
        assert!(!src.imported_at.is_empty(), "imported_at is stamped");
        assert!(src.key.starts_with("file:"), "file keys hash the title");
        assert!(a.specification.starts_with("# Fix login"));
        assert!(a.specification.contains("## Imported from"));
        assert!(
            a.specification
                .contains("`TODO.md:14` (file) at commit `a1b2c3d`")
        );
        assert!(
            a.specification
                .contains("````text\n- [ ] Fix login (see ```notes```)\n````"),
            "fence outgrows backtick runs: {}",
            a.specification
        );

        let b = p
            .features
            .iter()
            .find(|f| f.title == "Crash on save")
            .unwrap();
        assert_eq!(b.source.as_ref().unwrap().key, "github:acme/app#12");
        assert_eq!(b.issue.as_ref().unwrap().number, 12);
    }

    #[test]
    fn batch_reimport_skips_known_sources_and_the_ops_under_them() {
        let (store, _d) = temp_store();
        new_project(&store, "demo");
        let bundle = serde_json::json!([
            {"op":"milestone.add","ref":"m","name":"Imported"},
            // Title differs only in case/whitespace: same file key.
            {"op":"feature.add","ref":"a","title":"Fix login","milestone":"m",
             "source":{"system":"file","ref":"TODO.md:3"}},
            {"op":"todo.add","ref":"t","feature":"a","description":"imported"},
            {"op":"task.add","feature":"a","todo":"t","text":"write test"},
            {"op":"task.state","feature":"a","todo":"t","key":"T1","state":"InProgress"},
            {"op":"feature.add","ref":"b","title":"New thing","milestone":"M","depends_on":["a"],
             "source":{"system":"file","ref":"ROADMAP.md:9"}}
        ]);
        store.apply_batch("demo", ops(bundle.clone())).unwrap();
        assert_eq!(store.load("demo").unwrap().features.len(), 2);

        // The same items again (one moved to another file, retitled in case) plus one new item.
        let mut again = bundle.as_array().unwrap().clone();
        again[1]["title"] = serde_json::json!("FIX   LOGIN");
        again[1]["source"]["ref"] = serde_json::json!("docs/old-todo.md:40");
        again.push(serde_json::json!(
            {"op":"feature.add","title":"Brand new","milestone":"M","source":{"system":"file","ref":"TODO.md:5"}}
        ));
        let results = store
            .apply_batch("demo", ops(serde_json::Value::Array(again)))
            .unwrap();
        let skipped = results.iter().filter(|r| r["skipped"] == true).count();
        assert_eq!(
            skipped, 6,
            "the milestone, both known items and the ops under them: {results:?}"
        );

        let p = store.load("demo").unwrap();
        assert_eq!(p.features.len(), 3, "only the new item was added");
        assert_eq!(
            p.milestones.iter().filter(|m| m.name == "Imported").count(),
            1,
            "milestone reused, not duplicated"
        );
        let a = p.features.iter().find(|f| f.title == "Fix login").unwrap();
        assert_eq!(a.todo_lists.len(), 1, "no duplicate todo-list");
        assert_eq!(a.todo_lists[0].tasks.len(), 1, "no duplicate task");
    }

    #[test]
    fn batch_dry_run_reports_without_writing() {
        let (store, _d) = temp_store();
        new_project(&store, "demo");
        let before = store.load("demo").unwrap().features.len();
        let results = store
            .apply_batch_with(
                "demo",
                ops(serde_json::json!([
                    {"op":"feature.add","ref":"a","title":"Preview me","milestone":"M"},
                    {"op":"todo.add","feature":"a","description":"s1"},
                    {"op":"doc.write","path":"imports/TODO.md","content":"# old"}
                ])),
                true,
            )
            .unwrap();
        assert_eq!(results[0]["code"], "FEAT-001");
        assert_eq!(results[0]["title"], "Preview me");
        assert_eq!(store.load("demo").unwrap().features.len(), before);
        assert!(store.read_doc("demo", "imports/TODO.md").is_err());

        // A dry run still reports the failing op.
        assert!(matches!(
            store
                .apply_batch_with(
                    "demo",
                    ops(serde_json::json!([{"op":"feature.add","title":"X","milestone":"NOPE"}])),
                    true
                )
                .unwrap_err(),
            CoreError::BatchOpFailed(0, _)
        ));
    }

    #[test]
    fn definition_round_trips_through_meta_and_assigns_requirement_ids() {
        let (store, _d) = temp_store();
        new_project(&store, "demo");
        let f = store
            .add_feature("demo", "Mirror", "# Mirror", "M", None)
            .unwrap();

        let def: crate::models::FeatureDefinition = crate::yaml::from_str(
            r#"
statement: Mirror items to GitHub so collaborators see the board
goals: [G-2]
zachman:
  what: A one-way push of items to issues
  how: gh, gated on a content hash
  where: kanbanr-core/mirror.rs
  when: after every successful write
  who: solo dev and repo collaborators
  why: collaborators live in issues
requirements:
  - kind: functional
    text: "WHEN content differs from the last push, THE SYSTEM SHALL update the issue."
    tests:
      - name: mirror::tests::plan_skips_unchanged
        kind: unit
        state: green
  - id: R-9
    kind: nfr
    text: "IF gh is unavailable, THE SYSTEM SHALL complete the write."
    iso25010: [Reliability]
    scenario:
      stimulus: gh is logged out
      environment: a normal write
      response: the write succeeds with a warning
      measure: "0 failed writes; local_mode::mirror_failure_does_not_fail_write"
    tests:
      - name: local_mode::mirror_failure_does_not_fail_write
        kind: integration
        state: red
"#,
        )
        .unwrap();
        let saved = store
            .set_feature_definition("demo", &f.code, Some(def))
            .unwrap();
        let saved_def = saved.definition.clone().unwrap();

        // Blank ids are filled above the highest in use; a hand-written one is kept.
        assert_eq!(saved_def.requirements[0].id, "R-10");
        assert_eq!(saved_def.requirements[1].id, "R-9");
        assert!(saved_def.zachman.missing().is_empty(), "all six answered");

        // The whole block survives the yaml round-trip THROUGH meta()/from_meta() — the split that
        // silently drops a field if it is not added in all three places.
        let reloaded = store.load("demo").unwrap();
        let reloaded = reloaded.feature(&f.code).unwrap();
        assert_eq!(reloaded.definition.as_ref(), Some(&saved_def));
        assert_eq!(
            reloaded.definition.as_ref().unwrap().requirements[1]
                .scenario
                .as_ref()
                .unwrap()
                .measure,
            "0 failed writes; local_mode::mirror_failure_does_not_fail_write"
        );
        assert_eq!(
            reloaded.definition.as_ref().unwrap().requirements[1].tests[0].state,
            crate::models::TestState::Red
        );

        // It travels with the item when the status folder changes, and clears on demand.
        store.move_feature("demo", &f.code, "Scheduled").unwrap();
        let moved = store.load("demo").unwrap();
        assert_eq!(
            moved.feature(&f.code).unwrap().definition.as_ref(),
            Some(&saved_def)
        );
        store.set_feature_definition("demo", &f.code, None).unwrap();
        assert!(
            store
                .load("demo")
                .unwrap()
                .feature(&f.code)
                .unwrap()
                .definition
                .is_none()
        );
    }

    /// A defined, approved item in progress with one open task, on a board whose charter is
    /// adopted — the case FEAT-156 is about.
    fn defined_in_progress(store: &Store, title: &str) -> (String, String) {
        crate::charter::save(
            store,
            "demo",
            &crate::charter::Charter {
                purpose: "p".into(),
                ..Default::default()
            },
        )
        .unwrap();
        let f = store.add_feature("demo", title, "# x", "M", None).unwrap();
        let def: crate::models::FeatureDefinition = crate::yaml::from_str(
            "statement: s\nrequirements:\n  - kind: functional\n    text: THE SYSTEM SHALL x.\n    tests:\n      - name: t::x\n        kind: unit\n        state: planned\n",
        )
        .unwrap();
        store
            .set_feature_definition("demo", &f.code, Some(def))
            .unwrap();
        store.approve_feature("demo", &f.code, "Ada").unwrap();
        store.move_feature("demo", &f.code, "Scheduled").unwrap();
        let list = store.add_todo_list("demo", &f.code, "work", None).unwrap();
        store
            .add_task(
                "demo",
                &f.code,
                &list.code,
                "one",
                None,
                &crate::store::TaskFields::default(),
            )
            .unwrap();
        (f.code, list.code)
    }

    /// FEAT-162: timestamps order by instant, whatever their fractional digits — the case text
    /// order gets wrong — in both directions, and a non-timestamp falls back to text order.
    #[test]
    fn timestamps_with_different_fraction_lengths_order_by_instant() {
        let early = "2026-10-04T18:14:05.12Z";
        let late = "2026-10-04T18:14:05.1234Z";
        assert!(
            early > late,
            "the trap: as text, the earlier one sorts later"
        );
        assert!(crate::before(early, late));
        assert!(!crate::before(late, early));
        assert!(!crate::before(early, early));
        assert!(crate::before(
            "2026-10-04T18:14:05Z",
            "2026-10-04T18:14:05.000001Z"
        ));
        assert!(
            crate::before("2026-10-03", "2026-10-04"),
            "dates still order as text"
        );
    }

    /// FEAT-159: a verdict given with the revision the user was shown is refused when the
    /// definition has changed since — approve, ratify and sign-off alike — and changes nothing;
    /// given with the current revision, it is recorded.
    #[test]
    fn approve_ratify_and_signoff_with_a_stale_rev_are_refused_and_change_nothing() {
        let (store, _d) = temp_store();
        new_project(&store, "demo");
        let f = store
            .add_feature("demo", "Shown", "# x", "M", None)
            .unwrap();
        let def = |text: &str| -> crate::models::FeatureDefinition {
            crate::yaml::from_str(&format!(
                "statement: s\nrequirements:\n  - kind: functional\n    text: {text}\n"
            ))
            .unwrap()
        };
        store
            .set_feature_definition("demo", &f.code, Some(def("THE SYSTEM SHALL a.")))
            .unwrap();
        let rev = |store: &Store| {
            store
                .load("demo")
                .unwrap()
                .feature(&f.code)
                .unwrap()
                .definition
                .as_ref()
                .unwrap()
                .content_rev()
        };
        let shown = rev(&store);
        // The definition moves on after the brief was shown.
        store
            .set_feature_definition("demo", &f.code, Some(def("THE SYSTEM SHALL b.")))
            .unwrap();
        let post = |path: &str, body: serde_json::Value| {
            crate::dispatch::dispatch(&store, "POST", path, Some(&body))
        };
        let base = format!("/projects/demo/features/{}", f.code);
        for (path, body) in [
            (
                format!("{base}/approve"),
                serde_json::json!({"by":"Ada","rev":shown}),
            ),
            (
                format!("{base}/ratify"),
                serde_json::json!({"by":"Ada","rev":shown}),
            ),
            (
                format!("{base}/signoff/release"),
                serde_json::json!({"by":"Ada","rev":shown}),
            ),
        ] {
            let err = post(&path, body).unwrap_err().to_string();
            assert!(err.contains("changed after it was shown"), "{path}: {err}");
        }
        let after = store
            .load("demo")
            .unwrap()
            .feature(&f.code)
            .unwrap()
            .clone();
        let d = after.definition.as_ref().unwrap();
        assert!(
            d.approval.is_none() && d.signoffs.is_empty(),
            "nothing was recorded"
        );

        post(
            &format!("{base}/approve"),
            serde_json::json!({"by":"Ada","rev":rev(&store)}),
        )
        .unwrap();
        let d = store
            .load("demo")
            .unwrap()
            .feature(&f.code)
            .unwrap()
            .definition
            .clone()
            .unwrap();
        assert_eq!(d.approval.as_ref().map(|a| a.by.as_str()), Some("Ada"));
    }

    /// FEAT-156 R-1: the last task does not finish an item whose requirement has no green test —
    /// it says why — and does once the evidence is recorded.
    #[test]
    fn the_last_task_does_not_complete_an_item_with_an_unproven_requirement() {
        let (store, _d) = temp_store();
        new_project(&store, "demo");
        let (code, list) = defined_in_progress(&store, "Unproven");
        let (f, held) = store
            .set_task_state_reported(
                "demo",
                &code,
                &list,
                "T1",
                crate::models::TaskState::Completed,
            )
            .unwrap();
        assert_eq!(f.status, "Scheduled", "it stays where it is");
        let held = held.expect("and says why");
        assert!(held.contains("R-1"), "{held}");

        store
            .set_test_state(
                "demo",
                &code,
                "R-1",
                "t::x",
                crate::models::TestState::Green,
                None,
            )
            .unwrap();
        store
            .set_task_state(
                "demo",
                &code,
                &list,
                "T1",
                crate::models::TaskState::InProgress,
            )
            .unwrap();
        let (f, held) = store
            .set_task_state_reported(
                "demo",
                &code,
                &list,
                "T1",
                crate::models::TaskState::Completed,
            )
            .unwrap();
        assert_eq!((f.status.as_str(), held), ("Completed", None));
    }

    /// FEAT-193: the method joins the built-in rule instead of replacing it. A process with only
    /// role labels (scheduled, default) still asks for a definition and an approval to start, makes
    /// the branch there, and still holds the last task of an item whose requirement is unproven
    /// (FEAT-156) — now with the design asked for as well.
    #[test]
    fn builtin_rule_kept_with_method() {
        use crate::readiness::{Check, Condition};
        let (store, _d) = temp_store();
        let config = crate::config::preset("scheduled")
            .unwrap()
            .into_config("demo");
        assert!(
            !config.declares_gates(),
            "role-addressed gates add, they do not declare"
        );
        let gates = config.effective_gates();
        let start = gates.get("Scheduled").unwrap();
        for c in [
            Condition::Check(Check::Definition),
            Condition::Check(Check::Approved),
            Condition::SpecSections {
                spec_sections: vec!["Design".into()],
            },
        ] {
            assert!(start.requires.contains(&c), "{c:?}: {start:?}");
        }
        assert!(start.signoffs.contains(&"design-review".to_string()));
        assert!(start.on_enter.contains(&crate::config::Action::Branch));
        let end = gates.get("Completed").unwrap();
        assert!(end.requires.contains(&Condition::Check(Check::DocsUpdated)));
        assert!(end.signoffs.contains(&"docs-folded".to_string()));

        // The method's end gate holds a finish without the docs folded in.
        store.init_project("demo", config).unwrap();
        store
            .add_milestone("demo", "M", "", vec![], Some("M".into()))
            .unwrap();
        let (code, list) = defined_in_progress(&store, "Unfolded");
        let (f, held) = store
            .set_task_state_reported(
                "demo",
                &code,
                &list,
                "T1",
                crate::models::TaskState::Completed,
            )
            .unwrap();
        assert_eq!(f.status, "Scheduled");
        let held = held.expect("and says why");
        assert!(held.contains("docs-folded"), "{held}");

        // With the docs parts off, FEAT-156's own rule is still there underneath.
        let (store, _d) = temp_store();
        let mut file = crate::config::preset("scheduled").unwrap();
        crate::method::remove(
            &mut file,
            &[crate::method::Part::Docs, crate::method::Part::DocsFolded],
        );
        store
            .init_project("demo", file.into_config("demo"))
            .unwrap();
        store
            .add_milestone("demo", "M", "", vec![], Some("M".into()))
            .unwrap();
        let (code, list) = defined_in_progress(&store, "Unproven");
        let (f, held) = store
            .set_task_state_reported(
                "demo",
                &code,
                &list,
                "T1",
                crate::models::TaskState::Completed,
            )
            .unwrap();
        assert_eq!(f.status, "Scheduled", "it stays where it is");
        let held = held.expect("and says why");
        assert!(held.contains("R-1"), "{held}");
    }

    /// FEAT-190 Q5: with the git model on, ticking the last task does not complete an item whose
    /// completion would merge its branch — it holds and says which move to make.
    #[test]
    fn auto_complete_holds_when_it_would_merge() {
        let (store, _d) = temp_store();
        new_project(&store, "demo");
        let (code, list) = defined_in_progress(&store, "Merges");
        let mut cadence = store.load("demo").unwrap().config.cadence;
        cadence.git_model = true;
        store.set_cadence("demo", None, cadence).unwrap();
        let (f, held) = store
            .set_task_state_reported(
                "demo",
                &code,
                &list,
                "T1",
                crate::models::TaskState::Completed,
            )
            .unwrap();
        assert_eq!(f.status, "Scheduled", "it stays where it is");
        let held = held.expect("and says why");
        assert!(
            held.contains(&format!("kanbanr move {code} Completed")),
            "{held}"
        );
    }

    /// A board whose `Completed` gate asks for `docs-folded`, with one approved item at
    /// `Scheduled` that names no documents and has one open task (DEF-033).
    fn docs_folded_board() -> (Store, tempdir::TempDirLike, String, String) {
        let (store, d) = temp_store();
        new_project(&store, "demo");
        let gate = crate::config::Gate {
            signoffs: vec!["docs-folded".into()],
            ..Default::default()
        };
        let mut gates = std::collections::BTreeMap::new();
        gates.insert("Completed".to_string(), gate);
        store.set_gates("demo", gates).unwrap();
        let (code, list) = defined_in_progress(&store, "Held");
        (store, d, code, list)
    }

    fn review_queue(store: &Store) -> Vec<serde_json::Value> {
        let out = crate::dispatch::dispatch(store, "GET", "/projects/demo/review", None).unwrap();
        serde_json::from_str(&out).unwrap()
    }

    fn complete_first_task(store: &Store, code: &str, list: &str) {
        store
            .set_task_state(
                "demo",
                code,
                list,
                "T1",
                crate::models::TaskState::Completed,
            )
            .unwrap();
    }

    /// DEF-033 R-1: the Review page does not offer `docs-folded` for an item whose work is not
    /// built, however few docs it names; once the work is done it is offered, once.
    #[test]
    fn the_review_queue_withholds_docs_folded_until_documents_are_built() {
        let (store, _d, code, list) = docs_folded_board();
        let mine =
            |q: &[serde_json::Value]| q.iter().filter(|e| e["code"] == code.as_str()).count();
        assert_eq!(mine(&review_queue(&store)), 0, "{:?}", review_queue(&store));
        complete_first_task(&store, &code, &list);
        let q = review_queue(&store);
        assert_eq!(mine(&q), 1, "{q:?}");
        let e = q.iter().find(|e| e["code"] == code.as_str()).unwrap();
        assert_eq!(e["signoffs_needed"], serde_json::json!(["docs-folded"]));
    }

    /// DEF-033 R-3: an item that changes no documents is offered the sign-off saying so.
    #[test]
    fn the_review_queue_says_an_item_changes_no_documents() {
        let (store, _d, code, list) = docs_folded_board();
        complete_first_task(&store, &code, &list);
        let q = review_queue(&store);
        let e = q.iter().find(|e| e["code"] == code.as_str()).unwrap();
        assert_eq!(e["changes_no_documents"], true, "{e:?}");
    }

    /// DEF-033 R-4: the sign-off route refuses `docs-folded` before the documents are built,
    /// names what is unbuilt, and accepts it afterwards.
    #[test]
    fn signing_off_docs_folded_before_the_documents_are_built_is_refused() {
        let (store, _d, code, list) = docs_folded_board();
        let sign = || {
            crate::dispatch::dispatch(
                &store,
                "POST",
                &format!("/projects/demo/features/{code}/signoff/docs-folded"),
                Some(&serde_json::json!({"by": "Ada L"})),
            )
        };
        let err = sign().unwrap_err().to_string();
        assert!(err.contains("not built and folded"), "{err}");
        assert!(err.contains("task T1 is not complete"), "{err}");
        let project = store.load("demo").unwrap();
        assert!(
            project
                .feature(&code)
                .unwrap()
                .signoff_current("docs-folded")
                .is_none()
        );
        complete_first_task(&store, &code, &list);
        sign().unwrap();
    }

    /// DEF-046 R-2: once the branch moves on from a docs-folded sign-off, the Review entry asks
    /// for it again and says why, naming the branch.
    #[test]
    fn the_review_queue_says_why_docs_folded_lapsed() {
        let (store, _d, code, list) = docs_folded_board();
        // A second sign-off, so signing docs-folded does not finish the item.
        let gate = crate::config::Gate {
            signoffs: vec!["design-review".into(), "docs-folded".into()],
            ..Default::default()
        };
        store
            .set_gates("demo", [("Completed".to_string(), gate)].into())
            .unwrap();
        complete_first_task(&store, &code, &list);
        let repo = crate::coderepo::tests::scratch_repo("lib-review-lapse");
        let branch = {
            let project = store.load("demo").unwrap();
            let f = project.feature(&code).unwrap();
            crate::scm::branch_for(project.config.branch_pattern(), &code, &f.title)
        };
        crate::coderepo::git(&repo, &["checkout", "-q", "-b", &branch]).unwrap();
        crate::coderepo::tests::commit_file(&repo, "a.rs", "v1\n", "work");
        sign_docs_folded(&store, &code, &repo, serde_json::json!([])).unwrap();
        let entry = |store: &Store| {
            let out = crate::dispatch::dispatch_in(
                store,
                "GET",
                "/projects/demo/review",
                None,
                Some(&repo),
            )
            .unwrap();
            let q: Vec<serde_json::Value> = serde_json::from_str(&out).unwrap();
            q.into_iter().find(|e| e["code"] == code.as_str()).unwrap()
        };
        let e = entry(&store);
        assert_eq!(e["signoffs_needed"], serde_json::json!(["design-review"]));
        assert!(e.get("signoff_lapsed").is_none(), "{e}");

        crate::coderepo::tests::commit_file(&repo, "a.rs", "v2\n", "after");
        let e = entry(&store);
        assert_eq!(
            e["signoffs_needed"],
            serde_json::json!(["design-review", "docs-folded"])
        );
        let why = e["signoff_lapsed"].as_str().expect("says why");
        assert!(why.contains(&branch), "{why}");
        let _ = std::fs::remove_dir_all(&repo);
    }

    /// FTR-013: a `docs-folded` board whose work is done, with a doc that names `--since` (listed
    /// by its front matter), and a code repository where the item changed `--since` after the doc
    /// was last written. Returns the board, its folder, the item's code and the code repository.
    pub(crate) fn drift_board() -> (Store, tempdir::TempDirLike, String, std::path::PathBuf) {
        use crate::docdrift::testkit::{code_commit, git_env, scratch};
        let (store, d, code, list) = docs_folded_board();
        crate::git::ensure_repo_as(&d.path, Some(("Ada", "ada@example.com")));
        store
            .write_doc(
                "demo",
                "design/data.md",
                &format!("---\nitems: [{code}]\n---\n\n# Data\n\nRun with --since.\n"),
            )
            .unwrap();
        assert!(crate::git::commit(
            &d.path,
            "Ada",
            "ada@example.com",
            "board"
        ));
        complete_first_task(&store, &code, &list);
        let repo = scratch("lib-code");
        git_env(&repo, &["init", "-q", "-b", "main"], None);
        code_commit(
            &repo,
            "src/a.rs",
            "let a = \"--since\";\n",
            &format!("add\n\nRefs: kanbanr:{code}"),
            "2099-01-01T00:00:00+00:00",
        );
        (store, d, code, repo)
    }

    fn sign_docs_folded(
        store: &Store,
        code: &str,
        repo: &std::path::Path,
        checked: serde_json::Value,
    ) -> crate::Result<String> {
        crate::dispatch::dispatch_in(
            store,
            "POST",
            &format!("/projects/demo/features/{code}/signoff/docs-folded"),
            Some(&serde_json::json!({"by": "Ada L", "checked": checked})),
            Some(repo),
        )
    }

    /// FTR-013 R-5: `docs-folded` is accepted only when the request records, for each flagged
    /// text, that it was confirmed or a correction was filed.
    #[test]
    fn signing_off_docs_folded_needs_each_flagged_text_confirmed_or_corrected() {
        use serde_json::json;
        let (store, _d, code, repo) = drift_board();
        let current = || {
            store
                .load("demo")
                .unwrap()
                .feature(&code)
                .unwrap()
                .signoff_current("docs-folded")
                .cloned()
        };
        let err = sign_docs_folded(&store, &code, &repo, json!([]))
            .unwrap_err()
            .to_string();
        assert!(err.contains("doc:design/data.md"), "{err}");
        assert!(err.contains("kanbanr prepare text"), "{err}");
        assert!(current().is_none());

        let err = sign_docs_folded(
            &store,
            &code,
            &repo,
            json!([{"target": "doc:design/data.md", "outcome": "corrected"}]),
        )
        .unwrap_err()
        .to_string();
        assert!(err.contains("needs its code"), "{err}");

        sign_docs_folded(
            &store,
            &code,
            &repo,
            json!([
                {"target": "doc:design/data.md", "outcome": "corrected", "correction": "DEF-040"},
                {"target": "doc:design/gone.md", "outcome": "confirmed"}
            ]),
        )
        .unwrap();
        let recorded = current().unwrap();
        assert_eq!(
            recorded.checked.len(),
            1,
            "a text no longer flagged is dropped"
        );
        assert_eq!(recorded.checked[0].correction, "DEF-040");
    }

    /// DEF-039 R-2: with every flagged text settled by Claude, the sign-off needs nothing from
    /// the person; it keeps what Claude recorded, and the settlement is answered by the sign-off.
    #[test]
    fn signing_off_docs_folded_takes_the_texts_claude_settled() {
        use serde_json::json;
        let (store, _d, code, repo) = drift_board();
        let err = sign_docs_folded(&store, &code, &repo, json!([]))
            .unwrap_err()
            .to_string();
        assert!(err.contains("kanbanr prepare text"), "{err}");
        let prepared = crate::prepared::prepare(
            &store,
            "demo",
            &json!({
                "kind": "text-check",
                "subject": {"item": code, "target": "doc:design/data.md"},
                "fields": {"outcome": "confirmed", "why": "--since is still a date"},
                "origin": "conversation",
            }),
            Some(&repo),
        )
        .unwrap();
        crate::dispatch::dispatch_in(
            &store,
            "POST",
            &format!("/projects/demo/features/{code}/signoff/docs-folded"),
            Some(&json!({"by": "Ada L"})),
            Some(&repo),
        )
        .unwrap();
        let project = store.load("demo").unwrap();
        let signoff = project
            .feature(&code)
            .unwrap()
            .signoff_current("docs-folded")
            .cloned()
            .unwrap();
        assert_eq!(signoff.checked.len(), 1);
        let c = &signoff.checked[0];
        assert_eq!(c.target, "doc:design/data.md");
        assert_eq!(c.by, "Claude");
        assert_eq!(c.rev, prepared.rev);
        assert_eq!(c.why, "--since is still a date");
        assert_eq!(c.prepared, prepared.id);
        assert!(!c.text_changed_at.is_empty());
        let (all, _) = crate::prepared::read_all(&store, "demo").unwrap();
        let answer = all[0]
            .1
            .as_ref()
            .expect("the sign-off answers the settlement");
        assert_eq!(answer.by, "Ada L");
        assert!(
            answer.made.contains("signoff/docs-folded"),
            "{}",
            answer.made
        );
    }

    fn entry_for<'a>(q: &'a [serde_json::Value], code: &str) -> &'a serde_json::Value {
        q.iter().find(|e| e["code"] == code).unwrap()
    }

    /// FTR-013 R-5: the Review entry for an offered `docs-folded` lists the texts to check, with
    /// the names found and the lines; an entry for a quiet board lists none.
    #[test]
    fn the_review_entry_lists_the_texts_to_check_when_docs_folded_is_offered() {
        let (store, _d, code, repo) = drift_board();
        let out =
            crate::dispatch::dispatch_in(&store, "GET", "/projects/demo/review", None, Some(&repo))
                .unwrap();
        let q: Vec<serde_json::Value> = serde_json::from_str(&out).unwrap();
        let e = entry_for(&q, &code);
        let flags = e["to_check"].as_array().expect("to_check");
        assert_eq!(flags.len(), 1, "{e}");
        assert_eq!(flags[0]["target"]["id"], "design/data.md");
        assert_eq!(flags[0]["hits"][0]["name"]["text"], "--since");
        assert_eq!(flags[0]["hits"][0]["lines"], serde_json::json!([7]));
        assert!(e.get("drift_skipped").is_none());
    }

    /// FTR-013 R-9: with no code repository the entry says the check was skipped and why, offers
    /// the sign-off as before, and does not say there is nothing to check.
    #[test]
    fn the_review_entry_says_the_drift_check_was_skipped_without_a_repository() {
        let (store, _d, code, _repo) = drift_board();
        let q = review_queue(&store);
        let e = entry_for(&q, &code);
        assert_eq!(e["signoffs_needed"], serde_json::json!(["docs-folded"]));
        assert!(e.get("to_check").is_none(), "{e}");
        assert!(
            e["drift_skipped"]
                .as_str()
                .unwrap()
                .contains("code repository"),
            "{e}"
        );
        // Offered as before: the sign-off is accepted with no `checked` at all.
        crate::dispatch::dispatch(
            &store,
            "POST",
            &format!("/projects/demo/features/{code}/signoff/docs-folded"),
            Some(&serde_json::json!({"by": "Ada L"})),
        )
        .unwrap();
    }

    /// FTR-013 R-8: the drift routes answer with the flags the command prints, grouped by text,
    /// stamped with when they were generated; without a code repository they say so.
    #[test]
    fn the_drift_route_answers_with_the_same_flags_as_the_command() {
        let (store, _d, code, repo) = drift_board();
        let get = |path: &str, repo: Option<&std::path::Path>| {
            crate::dispatch::dispatch_in(&store, "GET", path, None, repo)
        };
        let report = crate::docdrift::report(&store, "demo", None, None, Some(&repo)).unwrap();
        assert_eq!(report.flags.len(), 1, "{report:?}");
        assert_eq!(report.flags[0].target.id, "design/data.md");
        assert!(!report.generated_at.is_empty() && !report.since.is_empty());

        let routed: crate::docdrift::Report =
            serde_json::from_str(&get("/projects/demo/drift", Some(&repo)).unwrap()).unwrap();
        assert_eq!(routed.flags, report.flags);
        let for_item: crate::docdrift::Report = serde_json::from_str(
            &get(
                &format!("/projects/demo/features/{code}/drift"),
                Some(&repo),
            )
            .unwrap(),
        )
        .unwrap();
        assert_eq!(for_item.flags, report.flags);
        assert_eq!(for_item.since, "", "an item's own history is read whole");
        let narrow: crate::docdrift::Report = serde_json::from_str(
            &get("/projects/demo/drift?since=2099-06-01", Some(&repo)).unwrap(),
        )
        .unwrap();
        assert!(narrow.flags.is_empty(), "{narrow:?}");
        assert_eq!(narrow.since, "2099-06-01");
        let other: crate::docdrift::Report =
            serde_json::from_str(&get("/projects/demo/drift?item=FEAT-999", Some(&repo)).unwrap())
                .unwrap();
        assert!(other.flags.is_empty());

        let err = get("/projects/demo/drift", None).unwrap_err().to_string();
        assert!(err.contains("code repository"), "{err}");
        assert!(get("/projects/demo/drift?since=--bad", Some(&repo)).is_err());
    }

    /// DEF-033 R-6: a `docs-folded` sign-off given before the check existed stays recorded and
    /// counted, and reading the board does not rewrite it.
    #[test]
    fn an_early_docs_folded_signoff_stays_recorded_and_counted() {
        let (store, _d, code, _list) = docs_folded_board();
        store
            .signoff_feature("demo", &code, "docs-folded", "Ada L", "", "")
            .unwrap();
        let before = store.load("demo").unwrap().feature(&code).unwrap().clone();
        let q = review_queue(&store);
        assert!(q.iter().all(|e| e["code"] != code.as_str()), "{q:?}");
        crate::dispatch::dispatch(&store, "GET", "/projects/demo/readiness", None).unwrap();
        let after = store.load("demo").unwrap().feature(&code).unwrap().clone();
        assert!(after.signoff_current("docs-folded").is_some());
        assert_eq!(
            before.definition.as_ref().unwrap().signoffs,
            after.definition.as_ref().unwrap().signoffs
        );
        let project = store.load_for_gates("demo").unwrap();
        let ctx = crate::readiness::Context::load(&store, "demo", &project.config);
        let next =
            crate::readiness::next_gates(&project, None, project.feature(&code).unwrap(), &ctx);
        assert!(
            next.iter()
                .all(|g| g.signoffs_held.is_empty() && g.signoffs_needed.is_empty())
        );
    }

    /// FEAT-204 R-1: a sign-off that lifts the last hold finishes an item whose work is done; one
    /// that does not (another sign-off still due, or an open task) leaves it where it is.
    #[test]
    fn signoff_completes_a_held_item() {
        let (store, _d) = temp_store();
        new_project(&store, "demo");
        let gate = crate::config::Gate {
            signoffs: vec!["docs-folded".into(), "release".into()],
            ..Default::default()
        };
        let mut gates = std::collections::BTreeMap::new();
        gates.insert("Completed".to_string(), gate);
        store.set_gates("demo", gates).unwrap();
        let (code, list) = defined_in_progress(&store, "Held");
        store
            .set_test_state(
                "demo",
                &code,
                "R-1",
                "t::x",
                crate::models::TestState::Green,
                None,
            )
            .unwrap();
        let (f, held) = store
            .set_task_state_reported(
                "demo",
                &code,
                &list,
                "T1",
                crate::models::TaskState::Completed,
            )
            .unwrap();
        assert_eq!(f.status, "Scheduled");
        assert!(held.unwrap().contains("docs-folded"));

        let f = store
            .signoff_feature("demo", &code, "docs-folded", "Ada", "", "")
            .unwrap();
        assert_eq!(f.status, "Scheduled", "release is still due");
        let f = store
            .signoff_feature("demo", &code, "release", "Ada", "", "")
            .unwrap();
        assert_eq!(f.status, "Completed", "the last hold lifted, it finishes");
        let project = store.load("demo").unwrap();
        let history = &project.feature(&code).unwrap().history;
        assert_eq!(history.last().map(|t| t.to.as_str()), Some("Completed"));

        // Work still open: a sign-off finishes nothing.
        let (open, list) = defined_in_progress(&store, "Open");
        store
            .add_task(
                "demo",
                &open,
                &list,
                "two",
                None,
                &crate::store::TaskFields::default(),
            )
            .unwrap();
        store
            .set_task_state(
                "demo",
                &open,
                &list,
                "T1",
                crate::models::TaskState::Completed,
            )
            .unwrap();
        for s in ["docs-folded", "release"] {
            store
                .signoff_feature("demo", &open, s, "Ada", "", "")
                .unwrap();
        }
        assert_eq!(
            store.load("demo").unwrap().feature(&open).unwrap().status,
            "Scheduled"
        );
    }

    /// FEAT-156 R-2: a batch is judged when it ends — ticking the last task and then adding an
    /// open one leaves the item where it was.
    #[test]
    fn a_batch_that_adds_open_tasks_after_completing_the_last_one_does_not_advance_the_item() {
        let (store, _d) = temp_store();
        new_project(&store, "demo");
        let (code, list) = defined_in_progress(&store, "Batched");
        store
            .set_test_state(
                "demo",
                &code,
                "R-1",
                "t::x",
                crate::models::TestState::Green,
                None,
            )
            .unwrap();
        let out = store
            .apply_batch(
                "demo",
                ops(serde_json::json!([
                    {"op":"task.state","feature":code,"todo":list,"key":"T1","state":"Completed"},
                    {"op":"task.add","feature":code,"todo":list,"text":"proof still to come"}
                ])),
            )
            .unwrap();
        assert_eq!(out[0]["status"], "Scheduled", "{out:?}");
        let f = store.load("demo").unwrap().feature(&code).unwrap().clone();
        assert_eq!(f.status, "Scheduled");
        assert!(
            f.history.iter().all(|t| t.to != "Completed"),
            "it never passed through Completed"
        );
    }

    /// FEAT-151 R-1: a field this version does not know — as a newer kanbanr would write — survives
    /// every rewrite: a move, a task state change and an edit of the item, an edit of its
    /// milestone, a change to the project config, and a save of the charter.
    #[test]
    fn unknown_fields_survive_move_task_state_and_edit() {
        use crate::yaml::Value;
        let (store, d) = temp_store();
        new_project(&store, "demo");
        let f = store
            .add_feature("demo", "Newer", "# Newer", "M", None)
            .unwrap();
        let def: crate::models::FeatureDefinition = crate::yaml::from_str(
            "statement: s\nrequirements:\n  - kind: functional\n    text: THE SYSTEM SHALL keep it.\n",
        )
        .unwrap();
        store
            .set_feature_definition("demo", &f.code, Some(def))
            .unwrap();
        let list = store.add_todo_list("demo", &f.code, "work", None).unwrap();
        store
            .add_task(
                "demo",
                &f.code,
                &list.code,
                "one",
                None,
                &crate::store::TaskFields::default(),
            )
            .unwrap();
        store
            .add_task(
                "demo",
                &f.code,
                &list.code,
                "two",
                None,
                &crate::store::TaskFields::default(),
            )
            .unwrap();
        crate::charter::save(
            &store,
            "demo",
            &crate::charter::Charter {
                purpose: "p".into(),
                ..Default::default()
            },
        )
        .unwrap();

        let project = d.path.join("projects/demo");
        let feature_file = |code: &str| {
            std::fs::read_dir(project.join("features"))
                .unwrap()
                .map(|s| s.unwrap().path().join(format!("{code}.yaml")))
                .find(|p| p.exists())
                .unwrap()
        };
        let edit = |path: &std::path::Path, change: &dyn Fn(&mut Value)| {
            let mut v: Value =
                crate::yaml::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
            change(&mut v);
            std::fs::write(path, crate::yaml::to_string(&v).unwrap()).unwrap();
        };
        let newer = |v: &mut Value, key: &str| {
            v.as_object_mut().unwrap().insert(
                key.into(),
                crate::yaml::from_str("{from: newer, n: [1, 2]}").unwrap(),
            );
        };
        edit(&feature_file(&f.code), &|v| {
            newer(v, "newer_item_field");
            newer(&mut v["todo_lists"][0]["tasks"][0], "newer_task_field");
            newer(
                &mut v["definition"]["requirements"][0],
                "newer_requirement_field",
            );
        });
        edit(&project.join("milestones/M.yaml"), &|v| {
            newer(v, "newer_milestone_field")
        });
        edit(&project.join("config.yaml"), &|v| {
            newer(v, "newer_config_field")
        });
        edit(&project.join("charter.yaml"), &|v| {
            newer(v, "newer_charter_field")
        });

        // Every kind of rewrite, by this (older) version.
        store.move_feature("demo", &f.code, "Scheduled").unwrap();
        store
            .set_task_state(
                "demo",
                &f.code,
                &list.code,
                "T1",
                crate::models::TaskState::Completed,
            )
            .unwrap();
        store
            .edit_feature(
                "demo",
                &f.code,
                Some("Newer, renamed".into()),
                None,
                None,
                None,
            )
            .unwrap();
        store
            .edit_milestone("demo", "M", Some("Renamed".into()), None, None)
            .unwrap();
        store.set_default_state("demo", "Scheduled").unwrap();
        let charter = crate::charter::load(&store, "demo").unwrap();
        crate::charter::save(&store, "demo", &charter).unwrap();

        let kept = |path: &std::path::Path, at: &dyn Fn(&Value) -> Value| {
            let v: Value = crate::yaml::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
            assert_eq!(
                at(&v),
                crate::yaml::from_str::<Value>("{from: newer, n: [1, 2]}").unwrap(),
                "{}",
                path.display()
            );
        };
        let item = feature_file(&f.code);
        let text = std::fs::read_to_string(&item).unwrap();
        assert!(
            text.contains("Newer, renamed") && text.contains("Scheduled"),
            "{text}"
        );
        kept(&item, &|v| v["newer_item_field"].clone());
        kept(&item, &|v| {
            v["todo_lists"][0]["tasks"][0]["newer_task_field"].clone()
        });
        kept(&item, &|v| {
            v["definition"]["requirements"][0]["newer_requirement_field"].clone()
        });
        kept(&project.join("milestones/M.yaml"), &|v| {
            v["newer_milestone_field"].clone()
        });
        kept(&project.join("config.yaml"), &|v| {
            v["newer_config_field"].clone()
        });
        kept(&project.join("charter.yaml"), &|v| {
            v["newer_charter_field"].clone()
        });
    }

    #[test]
    fn a_feature_without_a_definition_is_untouched_on_disk() {
        // Existing boards must keep loading AND re-saving byte-identically: `skip_serializing_if`
        // is what stops an unrelated edit from adding `definition: null` to all 45 files.
        let (store, d) = temp_store();
        new_project(&store, "demo");
        let f = store
            .add_feature("demo", "Legacy", "# Legacy", "M", None)
            .unwrap();
        let path = d
            .path
            .join("projects/demo/features/Planned")
            .join(format!("{}.yaml", f.code));
        let before = std::fs::read_to_string(&path).unwrap();
        assert!(!before.contains("definition"), "not written when absent");

        store
            .set_feature_attrs(
                "demo",
                &f.code,
                Some("chore".into()),
                None,
                None,
                None,
                None,
                None,
                None,
            )
            .unwrap();
        let after = std::fs::read_to_string(&path).unwrap();
        assert!(
            !after.contains("definition"),
            "an unrelated edit must not introduce the key: {after}"
        );

        // And a hand-written legacy yaml (no `definition` key at all) still parses.
        let meta: crate::models::FeatureMeta = crate::yaml::from_str(&before).unwrap();
        assert!(meta.definition.is_none());
    }

    #[test]
    fn batch_feature_add_carries_a_definition() {
        let (store, _d) = temp_store();
        new_project(&store, "demo");
        let results = store
            .apply_batch(
                "demo",
                ops(serde_json::json!([
                    {"op":"feature.add","ref":"a","title":"Defined","milestone":"M",
                     "definition":{
                       "statement":"Do the thing",
                       "goals":["G-1"],
                       "zachman":{"what":"w","how":"h","where":"e","when":"n","who":"o","why":"y"},
                       "requirements":[{"kind":"functional","text":"THE SYSTEM SHALL do the thing.",
                         "tests":[{"name":"core::does_the_thing","state":"planned"}]}]}},
                    {"op":"feature.edit","code":"a","definition":{"statement":"Do it better"}}
                ])),
            )
            .unwrap();
        assert_eq!(results.len(), 2);
        let p = store.load("demo").unwrap();
        let f = p.features.iter().find(|f| f.title == "Defined").unwrap();
        let def = f.definition.as_ref().unwrap();
        assert_eq!(def.statement, "Do it better", "edit replaces the block");
        assert!(
            def.requirements.is_empty(),
            "replace, not merge — the block is authored whole"
        );
    }

    /// Adopt the method: the start gate only applies to projects that have a charter, and only to
    /// items created after it was adopted — so upgrading never breaks an existing board.
    /// Take the method (FEAT-193) off a test project, for tests about other gates.
    fn without_method(store: &Store, project: &str) {
        let config = store.load(project).unwrap().config;
        let mut wf = crate::config::WorkflowFile::from_config(&config);
        crate::method::remove(&mut wf, &crate::method::Part::ALL);
        store.set_gates(project, wf.gates).unwrap();
    }

    fn adopt_charter(store: &Store, id: &str) {
        crate::charter::save(
            store,
            id,
            &crate::Charter {
                purpose: "Because reasons".into(),
                goals: vec![crate::Goal {
                    statement: "Ship the thing".into(),
                    ..crate::Goal::default()
                }],
                ..crate::Charter::default()
            },
        )
        .unwrap();
    }

    /// A definition that answers everything, so gate tests exercise approval and not gaps.
    fn full_definition(statement: &str) -> crate::models::FeatureDefinition {
        crate::yaml::from_str(&format!(
            r#"
statement: {statement}
goals: [G-1]
zachman:
  what: w
  how: h
  where: e
  when: n
  who: o
  why: y
requirements:
  - kind: functional
    text: "THE SYSTEM SHALL do the thing."
    tests:
      - name: core::does_the_thing
        state: planned
"#
        ))
        .unwrap()
    }

    #[test]
    fn approval_is_pinned_to_content_and_lapses_when_the_definition_changes() {
        let (store, _d) = temp_store();
        new_project(&store, "demo");
        adopt_charter(&store, "demo");
        let f = store.add_feature("demo", "Cart", "", "M", None).unwrap();
        use crate::models::ApprovalState;

        store
            .set_feature_definition("demo", &f.code, Some(full_definition("Keep carts 7 days")))
            .unwrap();
        let def = |store: &Store| {
            store
                .load("demo")
                .unwrap()
                .feature(&f.code)
                .unwrap()
                .definition
                .clone()
                .unwrap()
        };
        assert_eq!(def(&store).approval_state(), ApprovalState::Missing);

        store.approve_feature("demo", &f.code, "Venkat").unwrap();
        assert_eq!(def(&store).approval_state(), ApprovalState::Current);
        assert_eq!(def(&store).approval.unwrap().by, "Venkat");

        // Evidence moving is not a scope change: a test going green must NOT lapse the approval,
        // or people learn to re-approve reflexively and the gate becomes a rubber stamp.
        let mut progressed = def(&store);
        progressed.requirements[0].tests[0].state = crate::models::TestState::Green;
        progressed.requirements[0].tests[0].checked_rev = "abc1234".into();
        store
            .set_feature_definition("demo", &f.code, Some(progressed))
            .unwrap();
        assert_eq!(def(&store).approval_state(), ApprovalState::Current);

        // Changing WHAT verifies it is a scope change, and does lapse.
        let mut retested = def(&store);
        retested.requirements[0].tests[0].name = "core::something_else".into();
        store
            .set_feature_definition("demo", &f.code, Some(retested))
            .unwrap();
        assert_eq!(def(&store).approval_state(), ApprovalState::Lapsed);
        store.approve_feature("demo", &f.code, "Venkat").unwrap();

        // Scope changes after the yes: the approval LAPSES rather than vanishing, so the record of
        // who agreed to what survives and the message can say which it is.
        store
            .set_feature_definition("demo", &f.code, Some(full_definition("Keep carts 30 days")))
            .unwrap();
        assert_eq!(def(&store).approval_state(), ApprovalState::Lapsed);
        assert_eq!(def(&store).approval.unwrap().by, "Venkat");

        store.approve_feature("demo", &f.code, "Venkat").unwrap();
        assert_eq!(def(&store).approval_state(), ApprovalState::Current);
    }

    /// FTR-018 R-1: approve, ratify and sign off each record a hash of every part they covered.
    #[test]
    fn a_verdict_records_the_parts_it_covered() {
        let (store, _d) = temp_store();
        new_project(&store, "demo");
        adopt_charter(&store, "demo");
        let f = store.add_feature("demo", "Cart", "", "M", None).unwrap();
        store
            .set_feature_definition("demo", &f.code, Some(full_definition("Keep carts 7 days")))
            .unwrap();
        let def = |store: &Store| {
            store
                .load("demo")
                .unwrap()
                .feature(&f.code)
                .unwrap()
                .definition
                .clone()
                .unwrap()
        };
        store.approve_feature("demo", &f.code, "Venkat").unwrap();
        let d = def(&store);
        assert!(!d.part_revs().is_empty());
        assert_eq!(d.approval.as_ref().unwrap().parts, d.part_revs());
        store
            .signoff_feature("demo", &f.code, "design-review", "Venkat", "", "")
            .unwrap();
        let d = def(&store);
        assert_eq!(d.signoffs[0].parts, d.part_revs());
        let mut bypassed = full_definition("Keep carts 7 days");
        bypassed.started_unapproved = "urgent".into();
        store
            .set_feature_definition("demo", &f.code, Some(bypassed))
            .unwrap();
        store
            .ratify_feature("demo", &f.code, "Venkat", "built first")
            .unwrap();
        let d = def(&store);
        assert_eq!(d.approval.as_ref().unwrap().parts, d.part_revs());
    }

    /// FTR-018 R-2: through the store, an approval stands while the definition only grows, and a
    /// sign-off on the grown text reads as the review of the additions.
    #[test]
    fn an_approval_stands_while_the_definition_only_grows() {
        use crate::models::ApprovalState;
        let (store, _d) = temp_store();
        new_project(&store, "demo");
        adopt_charter(&store, "demo");
        let f = store.add_feature("demo", "Cart", "", "M", None).unwrap();
        let mut small = full_definition("Keep carts 7 days");
        small.zachman.how.clear();
        small.zachman.where_.clear();
        store
            .set_feature_definition("demo", &f.code, Some(small))
            .unwrap();
        let def = |store: &Store| {
            store
                .load("demo")
                .unwrap()
                .feature(&f.code)
                .unwrap()
                .definition
                .clone()
                .unwrap()
        };
        store.approve_feature("demo", &f.code, "Venkat").unwrap();
        store
            .set_feature_definition("demo", &f.code, Some(full_definition("Keep carts 7 days")))
            .unwrap();
        assert_eq!(def(&store).approval_state(), ApprovalState::Extended);
        assert_eq!(def(&store).approvals.len(), 1, "nothing was approved again");
        store
            .signoff_feature("demo", &f.code, "design-review", "Venkat", "", "")
            .unwrap();
        assert_eq!(def(&store).approval_state(), ApprovalState::Current);
        // Changing approved text still lapses it.
        store
            .set_feature_definition("demo", &f.code, Some(full_definition("Keep carts 30 days")))
            .unwrap();
        assert_eq!(def(&store).approval_state(), ApprovalState::Lapsed);
    }

    /// FTR-018 R-9, R-10, R-11: additions are asked about once they need a decision, with the
    /// parts added; a lapsed item names what was added, changed and removed.
    #[test]
    fn the_review_queue_lists_additions_once_they_need_a_decision() {
        use serde_json::{Value, json};
        let (store, _d) = temp_store();
        new_project(&store, "demo");
        crate::dispatch::dispatch(
            &store,
            "PUT",
            "/projects/demo/config/workflow",
            Some(&json!({"preset": "togaf"})),
        )
        .unwrap();
        adopt_charter(&store, "demo");
        // Implementation asks for a design review, as the walkthrough's process does.
        let mut config = store.load("demo").unwrap().config;
        config
            .gates
            .get_mut("Implementation")
            .unwrap()
            .signoffs
            .push("design-review".into());
        store.save_config("demo", &config).unwrap();
        // The system baseline holds every first build (FTR-006); not this test's subject.
        store
            .set_method("demo", false, &[crate::method::Part::SystemBaseline])
            .unwrap();
        let queue = || -> Vec<Value> {
            let out =
                crate::dispatch::dispatch(&store, "GET", "/projects/demo/review", None).unwrap();
            serde_json::from_str(&out).unwrap()
        };
        let entry = |code: &str| queue().into_iter().find(|v| v["code"] == code);
        let add = |title: &str| {
            let f = store
                .add_feature(
                    "demo",
                    title,
                    "## Design\n\nHow.\n\n### Implementation tasks\n- T1\n\n### Affects docs\n- none\n",
                    "M",
                    None,
                )
                .unwrap();
            let mut small = full_definition("Keep carts 7 days");
            small.zachman.how.clear();
            small.zachman.where_.clear();
            store
                .set_feature_definition("demo", &f.code, Some(small))
                .unwrap();
            store.approve_feature("demo", &f.code, "Venkat").unwrap();
            f.code
        };
        let grow = |code: &str| {
            store
                .set_feature_definition("demo", code, Some(full_definition("Keep carts 7 days")))
                .unwrap();
        };
        let to = |code: &str, status: &str| {
            store.move_feature("demo", code, status).unwrap();
        };

        // Before build, with no sign-off due: nothing to decide, so not listed.
        let early = add("Early");
        to(&early, "Business Arch");
        grow(&early);
        assert!(entry(&early).is_none(), "{:?}", queue());

        // Next gate asks for design-review: listed as a sign-off, with the parts added.
        let design = add("Design");
        to(&design, "Business Arch");
        to(&design, "System Design");
        grow(&design);
        let readiness = crate::dispatch::dispatch(
            &store,
            "GET",
            &format!("/projects/demo/features/{design}/readiness"),
            None,
        )
        .unwrap();
        let e = entry(&design)
            .unwrap_or_else(|| panic!("listed for its sign-off: {readiness} / {:?}", queue()));
        assert_eq!(e["approval"], "signoff");
        assert_eq!(
            e["changes"]["added"],
            json!(["zachman/how", "zachman/where"])
        );

        // At Implementation (the build stage): the additions need deciding at once.
        let built = add("Built");
        to(&built, "Business Arch");
        to(&built, "System Design");
        grow(&built);
        store
            .signoff_feature("demo", &built, "design-review", "Venkat", "", "")
            .unwrap();
        to(&built, "Implementation");
        let mut more = full_definition("Keep carts 7 days");
        more.goals.push("G-2".into());
        store
            .set_feature_definition("demo", &built, Some(more))
            .unwrap();
        let e = entry(&built).expect("listed once built");
        assert_eq!(e["approval"], "added", "{e:?}");
        assert_eq!(e["changes"]["added"], json!(["goals/G-2"]));

        // Changed text lapses, and the entry names changed and removed parts.
        let lapsed = add("Lapsed");
        let mut changed = full_definition("Keep carts 30 days");
        changed.goals.clear();
        store
            .set_feature_definition("demo", &lapsed, Some(changed))
            .unwrap();
        let e = entry(&lapsed).expect("lapsed is listed");
        assert_eq!(e["approval"], "lapsed");
        assert_eq!(e["changes"]["changed"], json!(["statement"]));
        assert_eq!(e["changes"]["removed"], json!(["goals/G-1"]));
        assert!(
            e["changes"]["added"]
                .as_array()
                .unwrap()
                .contains(&json!("zachman/how"))
        );
    }

    #[test]
    fn the_start_gate_refuses_unapproved_work_but_never_blocks_closing_it() {
        let (store, _d) = temp_store();
        new_project(&store, "demo");
        adopt_charter(&store, "demo");
        let f = store.add_feature("demo", "Cart", "", "M", None).unwrap();
        let code = f.code.as_str();

        // No definition: starting work is refused, in words that say what to do.
        let err = store
            .move_feature_approved("demo", code, "Scheduled", None)
            .unwrap_err()
            .to_string();
        assert!(err.contains("no definition"), "{err}");

        // Defined but unapproved: still refused.
        store
            .set_feature_definition("demo", code, Some(full_definition("Keep carts")))
            .unwrap();
        let err = store
            .move_feature_approved("demo", code, "Scheduled", None)
            .unwrap_err()
            .to_string();
        assert!(err.contains("not approved"), "{err}");

        // Dispositioning is never gated — you can always stop work you never started.
        store
            .move_feature_approved("demo", code, "Out-of-Scope", None)
            .unwrap();
        store.move_feature("demo", code, "Planned").unwrap();

        // Approved: it starts.
        store.approve_feature("demo", code, "V").unwrap();
        let moved = store
            .move_feature_approved("demo", code, "Scheduled", None)
            .unwrap();
        assert_eq!(moved.status, "Scheduled");

        // Terminal moves stay ungated even once the approval lapses.
        store
            .set_feature_definition("demo", code, Some(full_definition("Changed scope")))
            .unwrap();
        store
            .move_feature_approved("demo", code, "Completed", None)
            .unwrap();
    }

    #[test]
    fn an_override_is_recorded_and_the_batch_path_is_gated_too() {
        let (store, _d) = temp_store();
        new_project(&store, "demo");
        adopt_charter(&store, "demo");
        let f = store.add_feature("demo", "Cart", "", "M", None).unwrap();
        let code = f.code.clone();
        store
            .set_feature_definition("demo", &code, Some(full_definition("Keep carts")))
            .unwrap();

        // The batch path is how work is usually started, so exempting it would make the gate
        // decorative.
        let err = store
            .apply_batch(
                "demo",
                ops(serde_json::json!([{"op":"feature.move","code":code,"to":"Scheduled"}])),
            )
            .unwrap_err()
            .to_string();
        assert!(err.contains("not approved"), "{err}");

        // An override goes through, and leaves a trace on the item.
        store
            .apply_batch(
                "demo",
                ops(serde_json::json!([
                    {"op":"feature.move","code":code,"to":"Scheduled","unapproved":"prod outage"}
                ])),
            )
            .unwrap();
        let def = store
            .load("demo")
            .unwrap()
            .feature(&code)
            .unwrap()
            .definition
            .clone()
            .unwrap();
        assert_eq!(def.started_unapproved, "prod outage");

        // And approving through the batch path works, so one bundle can define, approve and start.
        store
            .apply_batch(
                "demo",
                ops(serde_json::json!([{"op":"feature.approve","code":code,"by":"V"}])),
            )
            .unwrap();
        let def = store
            .load("demo")
            .unwrap()
            .feature(&code)
            .unwrap()
            .definition
            .clone()
            .unwrap();
        assert_eq!(def.approval_state(), crate::models::ApprovalState::Current);
    }

    /// A charter-adopted project with one defined but unapproved item, and gates on Scheduled.
    fn gated_board(gate: crate::config::Gate) -> (Store, tempdir::TempDirLike, String) {
        use crate::models::FeatureDefinition;
        let (store, d) = temp_store();
        new_project(&store, "demo");
        adopt_charter(&store, "demo");
        let f = store.add_feature("demo", "Cart", "", "M", None).unwrap();
        store
            .set_feature_definition(
                "demo",
                &f.code,
                Some(FeatureDefinition {
                    statement: "Keep a cart for 7 days".into(),
                    ..Default::default()
                }),
            )
            .unwrap();
        let mut gates = std::collections::BTreeMap::new();
        gates.insert("Scheduled".to_string(), gate);
        store.set_gates("demo", gates).unwrap();
        (store, d, f.code)
    }

    /// DEF-007: a dry run of the move route judges the move and changes nothing.
    #[test]
    fn move_dry_run_judges_the_gate_and_changes_nothing() {
        use serde_json::json;
        let (store, _d, code) = gated_board(crate::config::Gate {
            requires: vec![crate::readiness::Condition::Check(
                crate::readiness::Check::Approved,
            )],
            ..Default::default()
        });
        let path = format!("/projects/demo/features/{code}/move");
        let before = store.load("demo").unwrap().feature(&code).unwrap().clone();
        let err = crate::dispatch::dispatch(
            &store,
            "POST",
            &path,
            Some(&json!({"to": "Scheduled", "dry_run": true})),
        )
        .unwrap_err()
        .to_string();
        assert!(err.contains("not approved"), "{err}");
        let out = crate::dispatch::dispatch(
            &store,
            "POST",
            &path,
            Some(&json!({"to": "Scheduled", "dry_run": true, "override": "outage"})),
        )
        .unwrap();
        assert!(out.contains("dry_run"), "{out}");
        let after = store.load("demo").unwrap().feature(&code).unwrap().clone();
        assert_eq!(after.status, before.status);
        assert_eq!(after.history.len(), before.history.len());
        assert!(after.definition.unwrap().started_unapproved.is_empty());
    }

    /// FEAT-116 R-1: every preset applies cleanly — it passes the same validation as a hand-written
    /// workflow — and brings its gates with it.
    #[test]
    fn presets_apply_with_their_gates() {
        use serde_json::json;
        let (store, _d) = temp_store();
        crate::dispatch::dispatch(&store, "POST", "/projects", Some(&json!({"name": "demo"})))
            .unwrap();
        // A new project gets the default preset, which is this board's own shape.
        let fresh = store.load("demo").unwrap().config;
        assert!(
            fresh.has_status("In Progress") && fresh.has_status("Ongoing"),
            "{fresh:?}"
        );
        assert_eq!(fresh.terminal_states, ["Completed"]);
        for (name, about) in crate::config::presets() {
            assert!(!about.is_empty(), "{name} says what it is");
            crate::dispatch::dispatch(
                &store,
                "PUT",
                "/projects/demo/config/workflow",
                Some(&json!({"preset": name})),
            )
            .unwrap_or_else(|e| panic!("{name}: {e}"));
            let config = store.load("demo").unwrap().config;
            let preset = crate::config::preset(name).unwrap();
            assert_eq!(config.statuses, preset.statuses, "{name}");
            assert_eq!(config.gates, preset.gates, "{name}");
            assert_eq!(
                config.schema_version,
                config.required_schema_version(),
                "{name}"
            );
        }
        // The phased presets gate their stages; TOGAF makes the branch at Implementation.
        let togaf = crate::config::preset("togaf").unwrap();
        assert!(
            togaf.gates["Implementation"]
                .on_enter
                .contains(&crate::config::Action::Branch)
        );
        assert!(!togaf.transitions["Implementation"].contains(&"Operations".to_string()));
        assert_eq!(togaf.gates["Operations"].signoffs, ["release"]);
    }

    /// FEAT-116 R-2: a preset name nobody defined is refused, with the ones there are — at creation
    /// too, where it used to fall back to the default without a word.
    #[test]
    fn an_unknown_preset_is_refused() {
        use serde_json::json;
        let (store, _d) = temp_store();
        let err = crate::dispatch::dispatch(
            &store,
            "POST",
            "/projects",
            Some(&json!({"name": "demo", "workflow": "waterfal"})),
        )
        .unwrap_err()
        .to_string();
        assert!(
            err.contains("waterfal") && err.contains("togaf") && err.contains("pdca"),
            "{err}"
        );
        assert!(store.load("demo").is_err(), "nothing was created");
    }

    /// FEAT-116 R-3: a workflow exported and loaded again is the same workflow, gates included — so
    /// an organisation's process file moves between projects intact.
    #[test]
    fn workflow_files_round_trip() {
        let original = crate::config::preset("design-control").unwrap();
        let text = crate::yaml::to_string(&original).unwrap();
        let back: crate::config::WorkflowFile = crate::yaml::from_str(&text).unwrap();
        assert_eq!(back, original);
        let config = back.clone().into_config("x");
        assert_eq!(crate::config::WorkflowFile::from_config(&config), original);
        // The Mermaid export names each gate, and a note never carries a `;` (L-10).
        let diagram = crate::mermaid::to_state_diagram(&config);
        assert!(
            diagram.contains(
                "note left of Verification: needs tests named, sign-off verification-review"
            ),
            "{diagram}"
        );
        assert!(
            !diagram
                .lines()
                .any(|l| l.contains("note") && l.contains(';'))
        );
        // And importing the diagram ignores the notes, as before.
        let parsed = crate::mermaid::parse_state_diagram(&diagram).unwrap();
        assert_eq!(
            parsed.default_state.as_deref(),
            Some(config.default_state.as_str())
        );
    }

    /// A project with sprints and points switched on, and three estimated items.
    fn sprint_board() -> (Store, tempdir::TempDirLike, Vec<String>) {
        use serde_json::json;
        let (store, d) = temp_store();
        new_project(&store, "demo");
        crate::dispatch::dispatch(
            &store,
            "PUT",
            "/projects/demo/config/cadence",
            Some(&json!({"sprints": true, "estimate_unit": "points"})),
        )
        .unwrap();
        let mut codes = Vec::new();
        for (title, points) in [("A", 3.0), ("B", 5.0), ("C", 8.0)] {
            let f = store.add_feature("demo", title, "", "M", None).unwrap();
            store.set_feature_points("demo", &f.code, points).unwrap();
            codes.push(f.code);
        }
        (store, d, codes)
    }

    /// FEAT-119 R-3: planning past capacity is said, not refused — the capacity is a guess.
    #[test]
    fn sprint_planning_warns_over_capacity() {
        let (store, _d, codes) = sprint_board();
        let sp = crate::sprints::add(
            &store,
            "demo",
            "2026-10-05",
            Some(14),
            "Ship cart",
            Some(10.0),
            "",
            None,
            None,
        )
        .unwrap();
        assert_eq!(
            (sp.code.as_str(), sp.end.as_str()),
            ("SP-001", "2026-10-18")
        );
        let under = crate::sprints::plan(&store, "demo", &sp.code, &codes[..2]).unwrap();
        assert_eq!(under.committed, 8.0);
        assert!(under.over_capacity.is_none());
        let over = crate::sprints::plan(&store, "demo", &sp.code, &codes[2..]).unwrap();
        assert_eq!(over.committed, 16.0);
        assert!(
            over.over_capacity
                .unwrap()
                .contains("16 points against a capacity of 10")
        );
        assert_eq!(
            store
                .load("demo")
                .unwrap()
                .feature(&codes[2])
                .unwrap()
                .sprint
                .as_deref(),
            Some("SP-001"),
            "it was planned all the same"
        );
    }

    /// FEAT-119 R-1: closing a sprint moves what it did not finish on, and says so on the sprint.
    #[test]
    fn closing_a_sprint_carries_unfinished_work() {
        let (store, _d, codes) = sprint_board();
        let one = crate::sprints::add(&store, "demo", "2026-10-05", None, "", None, "", None, None)
            .unwrap();
        let two = crate::sprints::add(&store, "demo", "2026-10-19", None, "", None, "", None, None)
            .unwrap();
        crate::sprints::plan(&store, "demo", &one.code, &codes).unwrap();
        crate::sprints::start(&store, "demo", &one.code).unwrap();
        // Only one sprint runs at a time.
        assert!(crate::sprints::start(&store, "demo", &two.code).is_err());
        store.move_feature("demo", &codes[0], "Scheduled").unwrap();
        store.move_feature("demo", &codes[0], "Completed").unwrap();

        let closed = crate::sprints::close(&store, "demo", &one.code, Some(&two.code)).unwrap();
        assert_eq!(closed.state, crate::sprints::SprintState::Closed);
        let carried: Vec<&str> = closed.carried.iter().map(|c| c.code.as_str()).collect();
        assert_eq!(carried, [codes[1].as_str(), codes[2].as_str()]);
        assert!(closed.carried.iter().all(|c| c.to == two.code));
        let project = store.load("demo").unwrap();
        assert_eq!(
            project.feature(&codes[0]).unwrap().sprint.as_deref(),
            Some("SP-001"),
            "done stays"
        );
        assert_eq!(
            project.feature(&codes[1]).unwrap().sprint.as_deref(),
            Some("SP-002")
        );
        // Planning into a closed sprint is refused; the next one can start now.
        assert!(crate::sprints::plan(&store, "demo", &one.code, &codes[..1]).is_err());
        crate::sprints::start(&store, "demo", &two.code).unwrap();
        // Carrying to the backlog clears the sprint.
        let back = crate::sprints::close(&store, "demo", &two.code, Some("backlog")).unwrap();
        assert!(back.carried.iter().all(|c| c.to == "backlog"));
        assert_eq!(
            store
                .load("demo")
                .unwrap()
                .feature(&codes[1])
                .unwrap()
                .sprint,
            None
        );
    }

    /// FEAT-119 R-2: the burndown is read off the moves the items recorded — nothing is stored.
    #[test]
    fn burndown_is_derived_from_history() {
        let (store, _d, codes) = sprint_board();
        let sp = crate::sprints::add(
            &store,
            "demo",
            "2026-10-05",
            Some(5),
            "",
            None,
            "",
            None,
            None,
        )
        .unwrap();
        crate::sprints::plan(&store, "demo", &sp.code, &codes).unwrap();
        crate::sprints::start(&store, "demo", &sp.code).unwrap();
        // Record two finishes on known days, as the move history would.
        for (code, day) in [
            (&codes[0], "2026-10-06T10:00:00Z"),
            (&codes[1], "2026-10-08T16:00:00Z"),
        ] {
            store.move_feature("demo", code, "Scheduled").unwrap();
            store.move_feature("demo", code, "Completed").unwrap();
            let mut f = store.load("demo").unwrap().feature(code).unwrap().clone();
            f.history.last_mut().unwrap().at = day.to_string();
            store.persist_feature_for_test("demo", &f).unwrap();
        }
        let date = |s: &str| crate::gantt::parse_ymd(s).unwrap();
        let r = crate::sprints::report(&store, "demo", &sp.code, date("2026-10-09")).unwrap();
        assert_eq!(r.committed, 16.0);
        let remaining: Vec<f64> = r.burndown.iter().map(|d| d.remaining).collect();
        assert_eq!(
            remaining,
            [16.0, 13.0, 13.0, 8.0, 8.0],
            "day by day, from the recorded moves"
        );
        assert_eq!(r.done, 8.0);
        assert_eq!(r.days_left, 1, "the ninth is the last day");
        assert!(r.unestimated.is_empty());
    }

    /// FEAT-119 R-4: velocity appears in the report only where the project uses sprints.
    #[test]
    fn burn_rate_reports_only_where_sprints_are_on() {
        let (store, _d) = temp_store();
        new_project(&store, "plain");
        let window = crate::report::Window::default();
        let plain = crate::report::run(&store, "plain", &window, None).unwrap();
        assert!(plain.velocity.is_none());
        let json = serde_json::to_string(&plain).unwrap();
        assert!(!json.contains("velocity"), "{json}");
        // And a sprint of any kind is refused there, with the switch named.
        let err = crate::sprints::add(
            &store,
            "plain",
            "2026-10-05",
            None,
            "",
            None,
            "",
            None,
            None,
        )
        .unwrap_err()
        .to_string();
        assert!(err.contains("--sprints on"), "{err}");

        let (store, _d, codes) = sprint_board();
        let sp = crate::sprints::add(&store, "demo", "2026-10-05", None, "", None, "", None, None)
            .unwrap();
        crate::sprints::plan(&store, "demo", &sp.code, &codes[..1]).unwrap();
        store.move_feature("demo", &codes[0], "Scheduled").unwrap();
        store.move_feature("demo", &codes[0], "Completed").unwrap();
        crate::sprints::start(&store, "demo", &sp.code).unwrap();
        crate::sprints::close(&store, "demo", &sp.code, None).unwrap();
        let with = crate::report::run(&store, "demo", &window, None).unwrap();
        assert_eq!(with.velocity, Some(vec![("SP-001".to_string(), 3.0)]));
    }

    /// A project with releases on, v0.1.0 and v0.2.0 planned, and three items in v0.1.0: one
    /// already Completed, one Scheduled with everything `finish` asks, one still Planned.
    /// FEAT-185: the cut-preview route answers what the cut's own rule says, and writes nothing.
    #[test]
    fn cut_preview_route_matches_the_cut_rule() {
        let (store, _d, codes) = release_board();
        crate::releases::plan(&store, "demo", "v0.1.0", &codes).unwrap();
        let before =
            std::fs::read_to_string(store.project_dir("demo").join("releases.yaml")).unwrap();
        let routed: serde_json::Value = serde_json::from_str(
            &crate::dispatch::dispatch(
                &store,
                "GET",
                "/projects/demo/releases/v0.1.0/cut-preview",
                None,
            )
            .unwrap(),
        )
        .unwrap();
        let direct =
            serde_json::to_value(crate::releases::cut_preview(&store, "demo", "v0.1.0").unwrap())
                .unwrap();
        assert_eq!(routed, direct);
        assert_eq!(routed.as_array().unwrap().len(), codes.len(), "{routed}");
        assert_eq!(
            std::fs::read_to_string(store.project_dir("demo").join("releases.yaml")).unwrap(),
            before,
            "a preview writes nothing"
        );
    }

    fn release_board() -> (Store, tempdir::TempDirLike, [String; 3]) {
        use crate::models::{FeatureDefinition, Requirement, TestRef, TestState, Zachman};
        use serde_json::json;
        let (store, d) = temp_store();
        new_project(&store, "demo");
        crate::dispatch::dispatch(
            &store,
            "PUT",
            "/projects/demo/config/cadence",
            // The four stages an older board has; turning releases on now gives other ones.
            Some(&json!({
                "releases": true,
                "release_stages": ["candidate", "test", "staging", "production"],
            })),
        )
        .unwrap();
        crate::releases::add(&store, "demo", "v0.1.0", "2026-10-31", "First cut").unwrap();
        crate::releases::add(&store, "demo", "v0.2.0", "", "").unwrap();
        let ready = |title: &str| {
            let f = store.add_feature("demo", title, "", "M", None).unwrap();
            store
                .set_feature_definition(
                    "demo",
                    &f.code,
                    Some(FeatureDefinition {
                        statement: format!("{title} for shoppers so that they can pay"),
                        goals: vec!["G-1".into()],
                        zachman: Zachman {
                            extra: Default::default(),
                            what: "w".into(),
                            how: "h".into(),
                            where_: "w".into(),
                            when: "w".into(),
                            who: "w".into(),
                            why: "w".into(),
                        },
                        requirements: vec![Requirement {
                            id: "R-1".into(),
                            text: format!("WHEN a shopper pays, THE SYSTEM SHALL confirm {title}."),
                            tests: vec![TestRef {
                                name: "t".into(),
                                state: TestState::Green,
                                ..Default::default()
                            }],
                            ..Default::default()
                        }],
                        ..Default::default()
                    }),
                )
                .unwrap();
            store.approve_feature("demo", &f.code, "Ada L").unwrap();
            f.code
        };
        let done = ready("Receipts");
        store.move_feature("demo", &done, "Scheduled").unwrap();
        store.move_feature("demo", &done, "Completed").unwrap();
        let finishing = ready("Checkout");
        store.move_feature("demo", &finishing, "Scheduled").unwrap();
        let open = store
            .add_feature("demo", "Refunds", "", "M", None)
            .unwrap()
            .code;
        crate::releases::plan(
            &store,
            "demo",
            "v0.1.0",
            &[done.clone(), finishing.clone(), open.clone()],
        )
        .unwrap();
        (store, d, [done, finishing, open])
    }

    /// FEAT-120 R-1: a cut ships the planned items that are finished — moving the ones whose work
    /// is done to their end status — and nothing else.
    #[test]
    fn a_cut_ships_only_what_is_done() {
        let (store, _d, [done, finishing, open]) = release_board();
        let cut = crate::releases::cut(&store, "demo", "v0.1.0").unwrap();
        assert_eq!(cut.release.shipped, [done.clone(), finishing.clone()]);
        assert_eq!(cut.release.state, crate::releases::ReleaseState::Shipped);
        let project = store.load("demo").unwrap();
        assert_eq!(
            project.feature(&finishing).unwrap().status,
            "Completed",
            "it was moved"
        );
        assert_eq!(
            project.feature(&open).unwrap().status,
            "Planned",
            "it was not"
        );
        // A shipped release takes no more planning, and is not cut twice.
        assert!(
            crate::releases::plan(&store, "demo", "v0.1.0", std::slice::from_ref(&open)).is_err()
        );
        assert!(crate::releases::cut(&store, "demo", "v0.1.0").is_err());
    }

    /// FEAT-120 R-2: the notes are written from what the shipped items said, onto the board.
    #[test]
    fn a_cut_writes_release_notes() {
        let (store, _d, _) = release_board();
        let cut = crate::releases::cut(&store, "demo", "v0.1.0").unwrap();
        assert_eq!(cut.release.notes_doc, "releases/v0.1.0.md");
        let doc = store.read_doc("demo", "releases/v0.1.0.md").unwrap();
        assert!(doc.starts_with("# v0.1.0 — First cut"), "{doc}");
        assert!(
            doc.contains("Checkout for shoppers so that they can pay"),
            "{doc}"
        );
        assert!(doc.contains("THE SYSTEM SHALL confirm Checkout"), "{doc}");
        assert!(doc.contains("## Carried over"), "{doc}");
    }

    /// FEAT-120 R-3: what did not make it goes to the next planned release, with the reason; and
    /// with no release left to take it, back to unplanned.
    #[test]
    fn a_cut_carries_unfinished_items() {
        let (store, _d, [_, _, open]) = release_board();
        let cut = crate::releases::cut(&store, "demo", "v0.1.0").unwrap();
        assert_eq!(cut.release.carried.len(), 1);
        let carried = &cut.release.carried[0];
        assert_eq!(
            (carried.code.as_str(), carried.to.as_str()),
            (open.as_str(), "v0.2.0")
        );
        assert!(carried.why.contains("not finished"), "{}", carried.why);
        let project = store.load("demo").unwrap();
        assert_eq!(
            project.feature(&open).unwrap().release.as_deref(),
            Some("v0.2.0")
        );
        let last = crate::releases::cut(&store, "demo", "v0.2.0").unwrap();
        assert_eq!(last.release.carried[0].to, "unplanned");
        assert_eq!(
            store.load("demo").unwrap().feature(&open).unwrap().release,
            None
        );
    }

    /// FEAT-120 R-4: releases are refused where a project has not switched them on.
    #[test]
    fn releases_only_where_switched_on() {
        let (store, _d) = temp_store();
        new_project(&store, "plain");
        let err = crate::releases::add(&store, "plain", "v1.0.0", "", "")
            .unwrap_err()
            .to_string();
        assert!(err.contains("--releases on"), "{err}");
        let err = crate::releases::cut(&store, "plain", "v1.0.0")
            .unwrap_err()
            .to_string();
        assert!(err.contains("--releases on"), "{err}");
    }

    /// FEAT-183 R-1: a release's stage comes from the project's list, and every move is kept with
    /// who made it and when — through a save and a load, and alongside keys this build does not know.
    #[test]
    fn release_stage_recorded_with_history() {
        use serde_json::json;
        let (store, _d, _) = release_board();
        // A release's first promotion makes its branch (FEAT-184), so these run with a repository.
        let repo = crate::coderepo::tests::scratch_repo("stage-history");
        let cadence = |body: serde_json::Value| {
            crate::dispatch::dispatch(&store, "PUT", "/projects/demo/config/cadence", Some(&body))
        };
        // The default list, until the project names its own.
        let project = store.load("demo").unwrap();
        assert_eq!(
            project.config.cadence.stages(),
            ["candidate", "test", "staging", "production"]
        );
        // A list must name each stage once, and have one at least.
        let twice = cadence(json!({"release_stages": ["qa", "qa", "live"]}))
            .unwrap_err()
            .to_string();
        assert!(twice.contains("listed twice"), "{twice}");
        let none = cadence(json!({"release_stages": []}))
            .unwrap_err()
            .to_string();
        assert!(none.contains("at least one stage"), "{none}");
        cadence(json!({"release_stages": ["candidate", "qa", "uat", "live"]})).unwrap();

        // A release with no branch gets one before any stage, so even a middle stage needs the
        // repository the first time (FEAT-184, R-4); an unknown stage is named as such.
        let needs =
            crate::releases::promote(&store, "demo", "v0.1.0", Some("qa"), "Ada L", "", None)
                .unwrap_err()
                .to_string();
        assert!(needs.contains("needs the code repository"), "{needs}");
        let unknown = crate::releases::promote(
            &store,
            "demo",
            "v0.1.0",
            Some("test"),
            "Ada L",
            "",
            Some(&repo),
        )
        .unwrap_err()
        .to_string();
        assert!(unknown.contains("candidate, qa, uat, live"), "{unknown}");
        let qa = crate::releases::promote(
            &store,
            "demo",
            "v0.1.0",
            Some("qa"),
            "Ada L",
            "",
            Some(&repo),
        )
        .unwrap();
        assert_eq!((qa.from.as_str(), qa.to.as_str()), ("", "qa"));
        // With no stage named, the next one.
        crate::releases::promote(&store, "demo", "v0.1.0", None, "Bo K", "", Some(&repo)).unwrap();
        // Nobody to attribute a move to: refused.
        assert!(
            crate::releases::promote(&store, "demo", "v0.2.0", Some("qa"), " ", "", Some(&repo))
                .is_err()
        );

        // Survives a round trip, with a key from a newer build kept.
        let path = store.project_dir("demo").join("releases.yaml");
        let text = std::fs::read_to_string(&path).unwrap();
        std::fs::write(
            &path,
            text.replacen("- version: v0.1.0", "- version: v0.1.0\n  future: kept", 1),
        )
        .unwrap();
        // FEAT-212 R-17: a release with nothing planned into it is never promoted.
        let later = store
            .add_feature("demo", "Later", "", "M", None)
            .unwrap()
            .code;
        crate::releases::plan(&store, "demo", "v0.2.0", &[later]).unwrap();
        crate::releases::promote(
            &store,
            "demo",
            "v0.2.0",
            Some("qa"),
            "Ada L",
            "",
            Some(&repo),
        )
        .unwrap();
        let releases = crate::releases::load(&store, "demo").unwrap();
        let r = &releases[0];
        assert_eq!(r.stage, "uat");
        let moves: Vec<(&str, &str)> = r
            .stages
            .iter()
            .map(|c| (c.stage.as_str(), c.by.as_str()))
            .collect();
        assert_eq!(moves, [("qa", "Ada L"), ("uat", "Bo K")]);
        assert!(
            r.stages
                .iter()
                .all(|c| crate::cmp_instants(&c.at, "2026-01-01T00:00:00Z")
                    == std::cmp::Ordering::Greater)
        );
        assert!(r.extra.contains_key("future"), "{:?}", r.extra);
        assert!(
            std::fs::read_to_string(&path)
                .unwrap()
                .contains("future: kept")
        );
        // The release report carries the stage to the monitor. The report is newest first
        // (DEF-034), so the release under test is picked by its version.
        let report = crate::releases::report_all(&store, "demo").unwrap();
        let v010 = report
            .iter()
            .find(|r| r.release.version == "v0.1.0")
            .unwrap();
        let shown = serde_json::to_value(v010).unwrap();
        assert_eq!(shown["stage"], "uat");
        assert_eq!(shown["stages"].as_array().unwrap().len(), 2);
    }

    /// FEAT-183 R-5: moving back a stage needs a reason, which is kept; nothing moves back from
    /// production.
    #[test]
    fn promote_back_requires_reason_and_not_from_production() {
        let (store, _d, _) = release_board();
        let repo = crate::coderepo::tests::scratch_repo("promote-back");
        let promote = |to: &str, reason: &str| {
            crate::releases::promote(
                &store,
                "demo",
                "v0.1.0",
                Some(to),
                "Ada L",
                reason,
                Some(&repo),
            )
        };
        promote("test", "").unwrap();
        promote("staging", "").unwrap();
        let err = promote("test", "  ").unwrap_err().to_string();
        assert!(err.contains("needs a reason"), "{err}");
        let r = crate::releases::load(&store, "demo").unwrap();
        assert_eq!(r[0].stage, "staging", "a refused move changes nothing");
        let back = promote("test", "the payment check failed on staging").unwrap();
        assert_eq!(back.release.stage, "test");
        let last = back.release.stages.last().unwrap();
        assert_eq!(
            (last.stage.as_str(), last.reason.as_str()),
            ("test", "the payment check failed on staging")
        );

        // Cut: the release is in production, and stays there.
        crate::releases::cut(&store, "demo", "v0.1.0").unwrap();
        assert_eq!(
            crate::releases::load(&store, "demo").unwrap()[0].stage,
            "production"
        );
        let err = promote("staging", "rolled back in prod")
            .unwrap_err()
            .to_string();
        assert!(err.contains("never moves back from production"), "{err}");
        assert_eq!(
            crate::releases::load(&store, "demo").unwrap()[0].stage,
            "production"
        );
    }

    /// FEAT-122 R-3: the processes that work in sprints bring sprints, releases and their unit with
    /// them; the others leave a project's cadence as it was.
    #[test]
    fn presets_set_the_cadence_switches() {
        use serde_json::json;
        let (store, _d) = temp_store();
        crate::dispatch::dispatch(
            &store,
            "POST",
            "/projects",
            Some(&json!({"name": "team", "workflow": "scrum"})),
        )
        .unwrap();
        let team = store.load("team").unwrap().config;
        assert!(team.cadence.sprints && team.cadence.releases);
        assert_eq!(team.estimate_unit, crate::config::EstimateUnit::Points);
        assert_eq!(team.cadence.sprint_length_days, Some(14));

        new_project(&store, "flow");
        let apply = |preset: &str| {
            crate::dispatch::dispatch(
                &store,
                "PUT",
                "/projects/flow/config/workflow",
                Some(&json!({"preset": preset})),
            )
            .unwrap();
            store.load("flow").unwrap().config
        };
        let togaf = apply("togaf");
        assert!(togaf.cadence.is_off(), "togaf does not switch them on");
        let agile = apply("agile");
        assert!(agile.cadence.sprints && agile.cadence.releases);
        assert_eq!(
            agile.estimate_unit,
            crate::config::EstimateUnit::Days,
            "agile plans in days"
        );
        let back = apply("pdca");
        assert!(
            back.cadence.sprints,
            "another preset leaves the cadence as it was"
        );
    }

    /// FEAT-122 R-2: under Scrum, work starts only inside the sprint — In Progress asks for it.
    #[test]
    fn scrum_refuses_work_outside_the_sprint() {
        use crate::models::FeatureDefinition;
        use serde_json::json;
        let (store, _d) = temp_store();
        crate::dispatch::dispatch(
            &store,
            "POST",
            "/projects",
            Some(&json!({"name": "team", "workflow": "scrum"})),
        )
        .unwrap();
        // This is about the sprint gate, not the method (FEAT-193).
        without_method(&store, "team");
        adopt_charter(&store, "team");
        store
            .add_milestone("team", "M", "", vec![], Some("M".into()))
            .unwrap();
        let f = store
            .add_feature("team", "Checkout", "", "M", None)
            .unwrap();
        store
            .set_feature_definition(
                "team",
                &f.code,
                Some(FeatureDefinition {
                    statement: "Checkout for shoppers so that they can pay".into(),
                    goals: vec!["G-1".into()],
                    requirements: vec![crate::models::Requirement {
                        id: "R-1".into(),
                        text: "WHEN a shopper pays, THE SYSTEM SHALL confirm the order.".into(),
                        ..Default::default()
                    }],
                    ..Default::default()
                }),
            )
            .unwrap();
        // An item with no definition at all is not Ready either — the gate never names
        // `definition`, and that must not let it through.
        let bare = store
            .add_feature("team", "Undefined", "", "M", None)
            .unwrap();
        store.set_feature_points("team", &bare.code, 1.0).unwrap();
        let err = store
            .move_feature_approved("team", &bare.code, "Ready", None)
            .unwrap_err()
            .to_string();
        assert!(err.contains("no definition"), "{err}");
        // The Definition of Ready asks for an estimate in points.
        let err = store
            .move_feature_approved("team", &f.code, "Ready", None)
            .unwrap_err()
            .to_string();
        assert!(
            err.contains("not estimated — this project estimates in story points"),
            "{err}"
        );
        store.set_feature_points("team", &f.code, 3.0).unwrap();
        store
            .move_feature_approved("team", &f.code, "Ready", None)
            .unwrap();
        store.approve_feature("team", &f.code, "Ada L").unwrap();
        // Agreed and ready, but no sprint is running.
        let err = store
            .move_feature_approved("team", &f.code, "In Progress", None)
            .unwrap_err()
            .to_string();
        assert!(err.contains("no sprint is active"), "{err}");
        let sp = crate::sprints::add(&store, "team", "2026-10-05", None, "", None, "", None, None)
            .unwrap();
        crate::sprints::start(&store, "team", &sp.code).unwrap();
        let err = store
            .move_feature_approved("team", &f.code, "In Progress", None)
            .unwrap_err()
            .to_string();
        assert!(err.contains("not in the active sprint SP-001"), "{err}");
        crate::sprints::plan(&store, "team", &sp.code, std::slice::from_ref(&f.code)).unwrap();
        store
            .move_feature_approved("team", &f.code, "In Progress", None)
            .expect("in the sprint, it starts");
        // The working agreement is generated from those same gates.
        let agreement =
            crate::config::working_agreement("team", &store.load("team").unwrap().config);
        assert!(
            agreement.contains("## Ready\n\nDefinition of Ready"),
            "{agreement}"
        );
        assert!(agreement.contains("- estimated") && agreement.contains("- in sprint"));
        assert!(agreement.contains("Sprints of 14 days") && agreement.contains("story points"));
    }

    /// FEAT-121 R-1: "estimated" means estimated in the unit the project plans in — story points
    /// for a points project, days otherwise.
    #[test]
    fn the_estimate_unit_drives_capacity_and_checks() {
        use crate::readiness::{Check, Condition};
        use serde_json::json;
        let (store, d) = temp_store();
        new_project(&store, "demo");
        let f = store.add_feature("demo", "Cart", "", "M", None).unwrap();
        store
            .set_feature_schedule("demo", &f.code, None, Some(2.0))
            .unwrap();
        let estimated = [Condition::Check(Check::Estimated)];
        let item = |store: &Store| {
            store
                .load("demo")
                .unwrap()
                .feature(&f.code)
                .unwrap()
                .clone()
        };
        let lacks = |unit| {
            let ctx = crate::readiness::Context {
                unit,
                ..Default::default()
            };
            !crate::readiness::evaluate_conditions(&item(&store), None, &estimated, &ctx).is_empty()
        };
        use crate::config::EstimateUnit::{Days, Points};
        assert!(!lacks(Days), "two days is an estimate in days");
        assert!(lacks(Points), "but not in points");
        store.set_feature_points("demo", &f.code, 5.0).unwrap();
        assert!(!lacks(Points));
        assert_eq!(item(&store).points, Some(5.0));
        // The unit is the project's, set with the cadence, and the API takes points like any attr.
        crate::dispatch::dispatch(
            &store,
            "PUT",
            "/projects/demo/config/cadence",
            Some(&json!({"estimate_unit": "points"})),
        )
        .unwrap();
        assert_eq!(store.load("demo").unwrap().config.estimate_unit, Points);
        crate::dispatch::dispatch(
            &store,
            "PATCH",
            &format!("/projects/demo/features/{}", f.code),
            Some(&json!({"points": 0})),
        )
        .unwrap();
        assert_eq!(item(&store).points, None, "0 clears it");
        // An item that never had points does not grow a `points:` line on disk.
        let other = store.add_feature("demo", "Other", "", "M", None).unwrap();
        let raw = std::fs::read_dir(d.path.join("projects/demo/features/Planned"))
            .unwrap()
            .filter_map(|e| e.ok())
            .find(|e| e.file_name().to_string_lossy().starts_with(&other.code))
            .map(|e| std::fs::read_to_string(e.path()).unwrap())
            .unwrap();
        assert!(!raw.contains("points"), "{raw}");
    }

    /// FEAT-121 R-2: sprints and releases are off until a project switches them on, and a request
    /// for them says how.
    #[test]
    fn cadence_capabilities_are_off_unless_switched_on() {
        use crate::store::Capability;
        use serde_json::json;
        let (store, d) = temp_store();
        new_project(&store, "demo");
        let project = store.load("demo").unwrap();
        assert!(!project.config.cadence.sprints && !project.config.cadence.releases);
        let err = Store::require_cadence(&project, Capability::Sprints)
            .unwrap_err()
            .to_string();
        assert!(err.contains("kanbanr config cadence --sprints on"), "{err}");
        assert!(Store::require_cadence(&project, Capability::Releases).is_err());
        // A project that never switched them on carries no cadence at all on disk.
        let config = std::fs::read_to_string(d.path.join("projects/demo/config.yaml")).unwrap();
        assert!(
            !config.contains("cadence") && !config.contains("estimate_unit"),
            "{config}"
        );

        crate::dispatch::dispatch(
            &store,
            "PUT",
            "/projects/demo/config/cadence",
            Some(&json!({"sprints": true, "sprint_length_days": 14, "release": "per_sprint"})),
        )
        .unwrap();
        let project = store.load("demo").unwrap();
        assert!(Store::require_cadence(&project, Capability::Sprints).is_ok());
        assert!(
            Store::require_cadence(&project, Capability::Releases).is_err(),
            "each on its own"
        );
        assert_eq!(project.config.cadence.sprint_length_days, Some(14));
        let bad = crate::dispatch::dispatch(
            &store,
            "PUT",
            "/projects/demo/config/cadence",
            Some(&json!({"release": "whenever"})),
        );
        assert!(bad.is_err());
    }

    /// A TOGAF board with the charter adopted and one item at Vision, written up as far as Vision
    /// asks (a statement and a goal).
    fn togaf_vision_board(items: usize) -> (crate::Store, tempdir::TempDirLike, Vec<String>) {
        use crate::models::FeatureDefinition;
        use serde_json::json;
        let (store, d) = temp_store();
        new_project(&store, "demo");
        crate::dispatch::dispatch(
            &store,
            "PUT",
            "/projects/demo/config/workflow",
            Some(&json!({"preset": "togaf"})),
        )
        .unwrap();
        adopt_charter(&store, "demo");
        let mut codes = Vec::new();
        for n in 0..items {
            let f = store
                .add_feature("demo", &format!("Cart {n}"), "", "M", None)
                .unwrap();
            store
                .set_feature_definition(
                    "demo",
                    &f.code,
                    Some(FeatureDefinition {
                        statement: "Keep a cart for 7 days".into(),
                        goals: vec!["G-1".into()],
                        ..Default::default()
                    }),
                )
                .unwrap();
            codes.push(f.code);
        }
        (store, d, codes)
    }

    fn said_about(report: &crate::doctor::Report, code: &str) -> String {
        report
            .issues
            .iter()
            .filter(|i| i.code.as_deref() == Some(code))
            .map(|i| i.message.as_str())
            .collect::<Vec<_>>()
            .join(" | ")
    }

    /// DEF-021 R-1, R-2 (replaces FEAT-117 R-2's `doctor_is_phase_aware`): where the workflow
    /// declares its gates, doctor warns only about what the gate of the item's CURRENT stage asks.
    /// What a later stage asks is not a warning, though the readiness endpoint still lists it.
    #[test]
    fn doctor_warns_only_about_the_current_stage() {
        let (store, _d, codes) = togaf_vision_board(1);
        let report = crate::doctor::run_project(&store, "demo").unwrap();
        let all = said_about(&report, &codes[0]);
        for later in [
            "[MISSING: Who]",
            "[MISSING: What]",
            "[MISSING: Why]",
            "no requirements",
            "[MISSING: How]",
            "[MISSING: Where]",
        ] {
            assert!(!all.contains(later), "{later} reported too early: {all}");
        }
        // The next-stage answer is on the readiness endpoint, with what the stage is for.
        let out = crate::dispatch::dispatch(
            &store,
            "GET",
            &format!("/projects/demo/features/{}/readiness", codes[0]),
            None,
        )
        .unwrap();
        let v: serde_json::Value = serde_json::from_str(&out).unwrap();
        assert_eq!(v["next"][0]["status"], "Business Arch");
        assert!(
            v["next"][0]["purpose"]
                .as_str()
                .unwrap()
                .contains("Who it is for")
        );
    }

    /// DEF-019: a board with releases on, one item in Scheduled with one open task, planned into
    /// the uncut v0.1.0. Completed asks for a `release` sign-off.
    fn planned_board() -> (Store, tempdir::TempDirLike, String, String) {
        let (store, d, code) = gated_board(crate::config::Gate::default());
        let mut gates = store.load("demo").unwrap().config.gates.clone();
        gates.insert(
            "Completed".to_string(),
            crate::config::Gate {
                signoffs: vec!["release".into()],
                ..Default::default()
            },
        );
        store.set_gates("demo", gates).unwrap();
        let mut cadence = store.load("demo").unwrap().config.cadence;
        cadence.releases = true;
        store.set_cadence("demo", None, cadence).unwrap();
        crate::releases::add(&store, "demo", "v0.1.0", "", "").unwrap();
        store
            .move_feature_approved("demo", &code, "Scheduled", None)
            .unwrap();
        store
            .set_feature_release("demo", &code, Some("v0.1.0".into()))
            .unwrap();
        let tl = store.add_todo_list("demo", &code, "work", None).unwrap();
        store
            .add_task(
                "demo",
                &code,
                &tl.code,
                "do it",
                None,
                &crate::store::TaskFields::default(),
            )
            .unwrap();
        (store, d, code, tl.code)
    }

    /// DEF-019 R-1: a release sign-off on an item whose tasks are done leaves it in place while
    /// its release is not cut.
    #[test]
    fn signing_off_a_planned_item_waits_for_the_cut() {
        let (store, _d, code, tl) = planned_board();
        let (f, _) = store
            .set_task_state_reported("demo", &code, &tl, "T1", TaskState::Completed)
            .unwrap();
        assert_eq!(f.status, "Scheduled");
        store
            .signoff_feature("demo", &code, "release", "Ada L", "", "")
            .unwrap();
        let f = store.load("demo").unwrap().feature(&code).unwrap().clone();
        assert_eq!(f.status, "Scheduled", "the sign-off does not finish it");
        assert!(f.history.iter().all(|t| t.to != "Completed"));
    }

    /// DEF-019 R-2: finishing the last task leaves a planned item in place and says it waits for
    /// the cut.
    #[test]
    fn finishing_the_last_task_of_a_planned_item_waits_for_the_cut() {
        let (store, _d, code, tl) = planned_board();
        store
            .signoff_feature("demo", &code, "release", "Ada L", "", "")
            .unwrap();
        let (f, held) = store
            .set_task_state_reported("demo", &code, &tl, "T1", TaskState::Completed)
            .unwrap();
        assert_eq!(f.status, "Scheduled");
        let held = held.expect("and says why");
        assert!(
            held.contains("v0.1.0") && held.contains("Completed"),
            "{held}"
        );
        assert!(held.contains("has not been cut"), "{held}");
    }

    /// DEF-019 R-2: a batch that ticks the last task is judged the same way.
    #[test]
    fn a_batch_that_ticks_the_last_task_waits_for_the_cut() {
        let (store, _d, code, tl) = planned_board();
        store
            .signoff_feature("demo", &code, "release", "Ada L", "", "")
            .unwrap();
        let out = store
            .apply_batch(
                "demo",
                ops(serde_json::json!([
                    {"op":"task.state","feature":code,"todo":tl,"key":"T1","state":"Completed"}
                ])),
            )
            .unwrap();
        assert_eq!(out[0]["status"], "Scheduled", "{out:?}");
        assert!(
            out[0]["held"].as_str().unwrap().contains("v0.1.0"),
            "{out:?}"
        );
    }

    /// DEF-019 R-3: the cut moves an item that waited for it.
    #[test]
    fn the_cut_moves_an_item_that_waited_for_it() {
        let (store, _d, code, tl) = planned_board();
        store
            .signoff_feature("demo", &code, "release", "Ada L", "", "")
            .unwrap();
        store
            .set_task_state_reported("demo", &code, &tl, "T1", TaskState::Completed)
            .unwrap();
        let cut = crate::releases::cut(&store, "demo", "v0.1.0").unwrap();
        assert_eq!(cut.release.shipped, std::slice::from_ref(&code));
        let f = store.load("demo").unwrap().feature(&code).unwrap().clone();
        assert_eq!(f.status, "Completed");
        assert_eq!(f.history.last().unwrap().to, "Completed");
    }

    /// DEF-019 R-5: a person's own move of a planned item to its end needs a reason.
    #[test]
    fn a_planned_item_cannot_be_moved_to_its_end_without_a_reason() {
        let (store, _d, code, _tl) = planned_board();
        store
            .signoff_feature("demo", &code, "release", "Ada L", "", "")
            .unwrap();
        let err = store
            .move_feature_approved("demo", &code, "Completed", None)
            .unwrap_err()
            .to_string();
        assert!(
            err.contains("v0.1.0") && err.contains("--override"),
            "{err}"
        );
        let f = store.load("demo").unwrap().feature(&code).unwrap().clone();
        assert_eq!(f.status, "Scheduled");
    }

    /// `planned_board` with the git model on and a code repository: v0.1.0 promoted to its first
    /// stage (so `release/v0.1.0` exists), the item signed off; with `branch`, the item has its
    /// own branch from the release branch, one commit ahead (DEF-077).
    fn planned_git_board(
        tag: &str,
        branch: bool,
    ) -> (Store, tempdir::TempDirLike, String, std::path::PathBuf) {
        let (store, d, code, _tl) = planned_board();
        // path-compare: ok, the L-41 guard: the scratch folder is built from the same unresolved temp_dir()
        assert!(store.data_dir().starts_with(std::env::temp_dir()));
        let mut cadence = store.load("demo").unwrap().config.cadence;
        cadence.git_model = true;
        cadence.sprints = false;
        cadence.releases = true;
        // This board's shape: the first stage asks nothing, so the release reaches it before its
        // item is integrated.
        for gate in cadence.release_gates.values_mut() {
            gate.requires
                .retain(|c| *c != crate::releasegates::ReleaseCheck::ItemsMerged);
        }
        store.set_cadence("demo", None, cadence).unwrap();
        store
            .signoff_feature("demo", &code, "release", "Ada L", "", "")
            .unwrap();
        let repo = crate::coderepo::tests::scratch_repo(&format!("def077-{tag}"));
        let first = store.load("demo").unwrap().config.cadence.stages()[0].clone();
        crate::releases::promote(
            &store,
            "demo",
            "v0.1.0",
            Some(&first),
            "Ada",
            "",
            Some(&repo),
        )
        .unwrap();
        let release = crate::releases::load(&store, "demo")
            .unwrap()
            .into_iter()
            .find(|r| r.version == "v0.1.0")
            .unwrap();
        assert_eq!(release.branch, "release/v0.1.0");
        if branch {
            let project = store.load("demo").unwrap();
            let title = project.feature(&code).unwrap().title.clone();
            let name = crate::scm::branch_for(project.config.branch_pattern(), &code, &title);
            crate::coderepo::git(&repo, &["checkout", "-q", "-b", &name, "release/v0.1.0"])
                .unwrap();
            crate::coderepo::tests::commit_file(&repo, "fix.rs", "fixed\n", "the fix");
            crate::coderepo::git(&repo, &["checkout", "-q", "main"]).unwrap();
        }
        (store, d, code, repo)
    }

    /// DEF-077 R-3: integrating a planned item into its own open release's branch is the step that
    /// makes the release ready, so it needs no cut-wait reason and records no bypass.
    #[test]
    fn integrating_a_planned_item_into_its_open_release_needs_no_reason() {
        let (store, _d, code, repo) = planned_git_board("merge", true);
        let moved = crate::gitmodel::move_item(
            &store,
            "demo",
            &code,
            "Completed",
            None,
            Some(&repo),
            "Ada",
            "",
        )
        .unwrap();
        assert_eq!(moved.feature.status, "Completed");
        let merged = moved.merged.expect("its branch was merged");
        assert_eq!(merged.into, "release/v0.1.0");
        assert!(!merged.already);
        assert!(crate::coderepo::is_ancestor(
            &repo,
            &merged.branch,
            "release/v0.1.0"
        ));
        let f = store.load("demo").unwrap().feature(&code).unwrap().clone();
        assert_eq!(f.status, "Completed");
        assert_eq!(f.history.last().unwrap().override_reason, None);
        assert!(crate::readiness::open_overrides(&f).is_empty());
        let _ = std::fs::remove_dir_all(&repo);
    }

    /// DEF-077 R-3: an item with no branch merges nothing, so its end-move still needs DEF-019's
    /// reason.
    #[test]
    fn a_planned_item_with_no_branch_still_needs_a_reason_to_end() {
        let (store, _d, code, repo) = planned_git_board("nobranch", false);
        let err = crate::gitmodel::move_item(
            &store,
            "demo",
            &code,
            "Completed",
            None,
            Some(&repo),
            "Ada",
            "",
        )
        .unwrap_err()
        .to_string();
        assert!(
            err.contains("v0.1.0")
                && err.contains("has not been cut")
                && err.contains("--override"),
            "{err}"
        );
        let f = store.load("demo").unwrap().feature(&code).unwrap().clone();
        assert_eq!(f.status, "Scheduled");
        let _ = std::fs::remove_dir_all(&repo);
    }

    /// DEF-019 R-5: with a reason the move is made and the reason stays on the item.
    #[test]
    fn a_reason_lets_a_person_move_it_and_stays_on_the_item() {
        let (store, _d, code, _tl) = planned_board();
        store
            .signoff_feature("demo", &code, "release", "Ada L", "", "")
            .unwrap();
        let f = store
            .move_feature_approved("demo", &code, "Completed", Some("hotfix shipped by hand"))
            .unwrap();
        assert_eq!(f.status, "Completed");
        assert_eq!(
            f.history.last().unwrap().override_reason.as_deref(),
            Some("hotfix shipped by hand")
        );
    }

    /// DEF-019 R-6: the cut moves a held item without asking for a reason.
    #[test]
    fn the_cut_moves_a_held_item_without_a_reason() {
        let (store, _d, code, tl) = planned_board();
        store
            .signoff_feature("demo", &code, "release", "Ada L", "", "")
            .unwrap();
        store
            .set_task_state_reported("demo", &code, &tl, "T1", TaskState::Completed)
            .unwrap();
        crate::releases::cut(&store, "demo", "v0.1.0").unwrap();
        let f = store.load("demo").unwrap().feature(&code).unwrap().clone();
        assert_eq!(f.status, "Completed");
        assert_eq!(f.history.last().unwrap().override_reason, None);
    }

    /// DEF-019 R-4: an item waits for the cut only when the project works in releases and its
    /// release is not cut; no release, a cut release, or releases off leave it free to finish.
    #[test]
    fn an_item_in_no_release_still_finishes_on_its_last_task() {
        let (store, _d, code) = gated_board(crate::config::Gate::default());
        let mut project = store.load("demo").unwrap();
        let unshipped: std::collections::BTreeSet<String> = ["v0.1.0".to_string()].into();
        let mut item = project.feature(&code).unwrap().clone();
        item.release = Some("v0.1.0".into());
        fn wait(
            config: &crate::ProjectConfig,
            un: &std::collections::BTreeSet<String>,
            i: &FeatureItem,
        ) -> Option<String> {
            crate::graph::waits_for_cut(config, un, i).map(str::to_string)
        }
        assert_eq!(
            wait(&project.config, &unshipped, &item),
            None,
            "releases off"
        );
        project.config.cadence.releases = true;
        assert_eq!(
            wait(&project.config, &unshipped, &item),
            Some("v0.1.0".to_string())
        );
        assert_eq!(
            wait(&project.config, &Default::default(), &item),
            None,
            "a release that was cut"
        );
        item.release = None;
        assert_eq!(wait(&project.config, &unshipped, &item), None, "no release");
    }

    /// DEF-021 R-4: an item that reached a stage and then stopped meeting its gate still warns.
    #[test]
    fn doctor_warns_when_the_current_stage_is_no_longer_met() {
        let (store, _d, codes) = togaf_vision_board(1);
        store
            .move_feature("demo", &codes[0], "Business Arch")
            .unwrap();
        let report = crate::doctor::run_project(&store, "demo").unwrap();
        let all = said_about(&report, &codes[0]);
        assert!(all.contains("no requirements"), "not reported: {all}");
    }

    /// DEF-021 R-3: items waiting for what a later stage asks are counted per stage, with the same
    /// number of things `check` lists for that stage.
    #[test]
    fn doctor_counts_what_the_next_stage_asks() {
        let (store, _d, codes) = togaf_vision_board(2);
        let report = crate::doctor::run_project(&store, "demo").unwrap();
        let project = store.load("demo").unwrap();
        let charter = crate::charter::load(&store, "demo").unwrap();
        let ctx = crate::readiness::Context::load(&store, "demo", &project.config);
        let next = crate::readiness::immediate_next_gate(
            &project,
            Some(&charter),
            project
                .features
                .iter()
                .find(|f| f.code == codes[0])
                .unwrap(),
            &ctx,
        )
        .unwrap();
        let n = next
            .gaps
            .iter()
            .chain(next.warnings.iter())
            .filter(|g| crate::doctor::doctor_relevant(g))
            .count();
        assert!(n > 0);
        assert_eq!(report.ahead.len(), 1, "{:?}", report.ahead);
        let a = &report.ahead[0];
        assert_eq!(
            (a.project.as_str(), a.stage.as_str()),
            ("demo", "Business Arch")
        );
        assert_eq!((a.items, a.things), (2, 2 * n));
    }

    /// DEF-021 R-3, R-5: the counts are not issues, change no exit status, and are left out of the
    /// JSON when there are none.
    #[test]
    fn doctor_ahead_counts_are_not_issues() {
        let (store, _d, codes) = togaf_vision_board(1);
        let report = crate::doctor::run_project(&store, "demo").unwrap();
        assert!(!report.ahead.is_empty());
        assert!(!report.has_errors());
        let all = said_about(&report, &codes[0]);
        assert!(!all.contains("Business Arch"), "{all}");
        let v = serde_json::to_value(&report).unwrap();
        assert!(v["ahead"][0]["stage"] == "Business Arch");
        assert!(v["issues"].is_array());
        // A board with nothing waiting has no `ahead` key.
        let (store, _d2, _) = togaf_vision_board(0);
        let v = serde_json::to_value(crate::doctor::run_project(&store, "demo").unwrap()).unwrap();
        assert!(v.get("ahead").is_none(), "{v}");
    }

    /// FEAT-115 R-3: finishing the last task does not carry an item past its end status's gate —
    /// it stays, and says why; once the gate is met, the next task write advances it.
    #[test]
    fn auto_advance_respects_the_gate() {
        let (store, _d, code) = gated_board(crate::config::Gate::default());
        // Gate the end: Completed needs a release sign-off. (Scheduled's gate from the helper asks
        // nothing.)
        let mut gates = store.load("demo").unwrap().config.gates.clone();
        gates.insert(
            "Completed".to_string(),
            crate::config::Gate {
                signoffs: vec!["release".into()],
                ..Default::default()
            },
        );
        store.set_gates("demo", gates).unwrap();
        store
            .move_feature_approved("demo", &code, "Scheduled", None)
            .unwrap();
        let tl = store.add_todo_list("demo", &code, "work", None).unwrap();
        store
            .add_task(
                "demo",
                &code,
                &tl.code,
                "do it",
                None,
                &crate::store::TaskFields::default(),
            )
            .unwrap();

        let (f, held) = store
            .set_task_state_reported("demo", &code, &tl.code, "T1", TaskState::Completed)
            .unwrap();
        assert_eq!(f.status, "Scheduled", "the gate holds it");
        let held = held.expect("and says why");
        assert!(held.contains("no sign-off 'release'"), "{held}");

        store
            .signoff_feature("demo", &code, "release", "Ada L", "", "")
            .unwrap();
        let (f, held) = store
            .set_task_state_reported("demo", &code, &tl.code, "T1", TaskState::Completed)
            .unwrap();
        assert_eq!(f.status, "Completed");
        assert!(held.is_none());
        assert_eq!(
            f.history.last().unwrap().to,
            "Completed",
            "the move is on the record"
        );
    }

    /// FEAT-114 R-1: a sign-off records who gave it, when, in which status, and the definition it
    /// covered — and a gate that asks for it passes only once it is there.
    #[test]
    fn signoffs_are_recorded_with_identity_and_revision() {
        let (store, _d, code) = gated_board(crate::config::Gate {
            signoffs: vec!["design-review".into()],
            ..Default::default()
        });
        let err = store
            .move_feature_approved("demo", &code, "Scheduled", None)
            .unwrap_err()
            .to_string();
        assert!(err.contains("no sign-off 'design-review'"), "{err}");

        let f = store
            .signoff_feature("demo", &code, "design-review", "Ada L", "held 29 Sep", "")
            .unwrap();
        let def = f.definition.as_ref().unwrap();
        let s = def.signoffs.last().unwrap();
        assert_eq!(
            (s.id.as_str(), s.by.as_str(), s.status.as_str()),
            ("design-review", "Ada L", "Planned")
        );
        assert_eq!(
            s.rev,
            def.content_rev(),
            "pinned to the definition it covered"
        );
        assert!(!s.at.is_empty());
        // Recording it does not change what the approval covers: a sign-off is a verdict, not content.
        store
            .move_feature_approved("demo", &code, "Scheduled", None)
            .expect("the gate passes once the sign-off is there");
    }

    /// A board whose workflow can skip a stage: Plan → Build, and Plan → Ship directly. Build asks
    /// for green tests and a design review; Ship, the end, asks for a release sign-off. One item at
    /// Plan, defined and approved (FEAT-182).
    fn skip_board(
        build_requires: Vec<crate::readiness::Condition>,
    ) -> (Store, tempdir::TempDirLike, String) {
        let (store, d) = temp_store();
        new_project(&store, "demo");
        adopt_charter(&store, "demo");
        let mut transitions = std::collections::BTreeMap::new();
        transitions.insert(
            "Plan".to_string(),
            vec!["Build".to_string(), "Ship".to_string()],
        );
        transitions.insert("Build".to_string(), vec!["Ship".to_string()]);
        let mut gates = std::collections::BTreeMap::new();
        gates.insert(
            "Build".to_string(),
            crate::config::Gate {
                requires: build_requires,
                signoffs: vec!["design-review".into()],
                ..Default::default()
            },
        );
        gates.insert(
            "Ship".to_string(),
            crate::config::Gate {
                signoffs: vec!["release".into()],
                ..Default::default()
            },
        );
        store
            .set_workflow_with_gates(
                "demo",
                vec!["Plan".into(), "Build".into(), "Ship".into()],
                transitions,
                Some("Plan".into()),
                None,
                Some(vec![]),
                Some(vec!["Ship".into()]),
                Some(gates),
            )
            .unwrap();
        let f = store.add_feature("demo", "Cart", "", "M", None).unwrap();
        store
            .set_feature_definition("demo", &f.code, Some(full_definition("Keep carts 7 days")))
            .unwrap();
        store.approve_feature("demo", &f.code, "Ada L").unwrap();
        (store, d, f.code)
    }

    fn offered(store: &Store, code: &str) -> Vec<String> {
        let v: serde_json::Value = serde_json::from_str(
            &crate::dispatch::dispatch(store, "GET", "/projects/demo/review", None).unwrap(),
        )
        .unwrap();
        v.as_array()
            .unwrap()
            .iter()
            .find(|e| e["code"] == code)
            .map(|e| {
                e["signoffs_needed"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|n| n.as_str().unwrap().to_string())
                    .collect()
            })
            .unwrap_or_default()
    }

    /// FEAT-188 R-3: a gate addressed to a role joins the gate of the status holding it — in TOGAF
    /// and in PDCA alike — and a move into that stage is refused without what it asks.
    #[test]
    fn role_addressed_gates_apply() {
        use crate::config::{Gate, Role};
        use crate::readiness::{Check, Condition};
        let extra = Gate {
            requires: vec![Condition::Check(Check::TestsGreen)],
            signoffs: vec!["design-review".into()],
            ..Default::default()
        };
        for (preset, build) in [("togaf", "Implementation"), ("pdca", "Do")] {
            let mut config = crate::config::preset(preset).unwrap().into_config("p");
            config.gates.insert("@build".into(), extra.clone());
            assert_eq!(config.role_status(Role::Build).as_deref(), Some(build));
            let gates = config.effective_gates();
            let gate = gates.get(build).unwrap();
            assert!(
                gate.requires.contains(&Condition::Check(Check::TestsGreen)),
                "{preset}"
            );
            assert!(
                gate.signoffs.contains(&"design-review".to_string()),
                "{preset}"
            );
            assert!(
                gates.keys().all(|k| !k.starts_with('@')),
                "role keys are resolved away"
            );
        }
        // Enforced on a real move: PDCA, an approved item at Plan, moving to Do.
        let (store, _d) = temp_store();
        crate::dispatch::dispatch(
            &store,
            "POST",
            "/projects",
            Some(&serde_json::json!({ "name": "demo", "workflow": "pdca" })),
        )
        .unwrap();
        adopt_charter(&store, "demo");
        store
            .add_milestone("demo", "M", "", vec![], Some("M".into()))
            .unwrap();
        let mut gates = store.load("demo").unwrap().config.gates;
        gates.insert("@build".into(), extra);
        store.set_gates("demo", gates).unwrap();
        let f = store.add_feature("demo", "Cart", "", "M", None).unwrap();
        store
            .set_feature_definition("demo", &f.code, Some(full_definition("Keep carts 7 days")))
            .unwrap();
        store.approve_feature("demo", &f.code, "Ada L").unwrap();
        let err = store
            .move_feature_approved("demo", &f.code, "Do", None)
            .unwrap_err()
            .to_string();
        assert!(err.contains("design-review"), "{err}");
    }

    /// FEAT-182 R-1: a withdrawn sign-off stops counting; the earlier one stays as history; and an
    /// older kanbanr, which does not know `verdict`, reads the withdrawal as lapsed and agrees.
    #[test]
    fn signoff_withdraw_stops_counting() {
        let (store, _d, code) = gated_board(crate::config::Gate {
            signoffs: vec!["design-review".into()],
            ..Default::default()
        });
        store
            .signoff_feature("demo", &code, "design-review", "Ada L", "", "")
            .unwrap();
        let f = store
            .withdraw_signoff(
                "demo",
                &code,
                "design-review",
                "Ada L",
                "given for the wrong design",
            )
            .unwrap();
        let def = f.definition.as_ref().unwrap();
        assert_eq!(def.signoffs.len(), 2, "the earlier sign-off is kept");
        assert!(def.signoff_current("design-review").is_none());
        let err = store
            .move_feature_approved("demo", &code, "Scheduled", None)
            .unwrap_err()
            .to_string();
        assert!(
            err.contains("was withdrawn: given for the wrong design"),
            "{err}"
        );
        // Withdrawing again, or something never given, is refused.
        assert!(
            store
                .withdraw_signoff("demo", &code, "design-review", "Ada L", "again")
                .is_err()
        );
        assert!(
            store
                .withdraw_signoff("demo", &code, "release", "Ada L", "never given")
                .is_err()
        );
        // An older reader: no `verdict`, so it judges the latest entry by rev alone — and the
        // withdrawal's rev is empty, so it is not current there either.
        let latest = def.signoffs.last().unwrap();
        assert!(latest.rev.is_empty() && latest.rev != def.content_rev());
        // Given again, it counts again.
        store
            .signoff_feature("demo", &code, "design-review", "Ada L", "", "")
            .unwrap();
        store
            .move_feature_approved("demo", &code, "Scheduled", None)
            .expect("a sign-off given again counts");
    }

    /// FEAT-182 R-2: a withdrawal without a reason is refused, and nothing is recorded.
    #[test]
    fn signoff_withdraw_requires_reason() {
        let (store, _d, code) = gated_board(crate::config::Gate {
            signoffs: vec!["design-review".into()],
            ..Default::default()
        });
        store
            .signoff_feature("demo", &code, "design-review", "Ada L", "", "")
            .unwrap();
        for reason in ["", "   "] {
            let err = store
                .withdraw_signoff("demo", &code, "design-review", "Ada L", reason)
                .unwrap_err()
                .to_string();
            assert!(err.contains("needs a reason"), "{err}");
        }
        let def = store.load("demo").unwrap();
        let def = def.feature(&code).unwrap().definition.clone().unwrap();
        assert_eq!(def.signoffs.len(), 1, "nothing was appended");
        assert!(def.signoff_current("design-review").is_some());
    }

    /// FEAT-182 R-5: taking an approval back needs a reason too.
    #[test]
    fn unapprove_requires_reason() {
        let (store, _d, code) = skip_board(vec![]);
        let err = store
            .unapprove_feature("demo", &code, "Ada L", "  ")
            .unwrap_err()
            .to_string();
        assert!(err.contains("needs a reason"), "{err}");
        let p = store.load("demo").unwrap();
        assert!(
            p.feature(&code)
                .unwrap()
                .definition
                .as_ref()
                .unwrap()
                .approval
                .is_some()
        );
    }

    /// FEAT-182 R-3: an item that can skip ahead is offered only the next stage's sign-offs.
    #[test]
    fn review_offers_only_next_stage_signoffs() {
        let (store, _d, code) = skip_board(vec![]);
        assert_eq!(offered(&store, &code), vec!["design-review".to_string()]);
    }

    /// FEAT-182 R-4: a sign-off is offered only once the stage's other requirements are met.
    #[test]
    fn review_offers_signoff_only_when_requires_met() {
        let (store, _d, code) = skip_board(vec![crate::readiness::Condition::Check(
            crate::readiness::Check::TestsGreen,
        )]);
        assert!(offered(&store, &code).is_empty(), "nothing is built yet");
        store
            .set_test_state(
                "demo",
                &code,
                "R-1",
                "core::does_the_thing",
                crate::models::TestState::Green,
                None,
            )
            .unwrap();
        assert_eq!(offered(&store, &code), vec!["design-review".to_string()]);
    }

    /// FEAT-185 R-1: an item whose next stage is the end, with releases on and in no release, is
    /// asked which planned release it belongs to; planned, it drops out; releases off, it is absent.
    #[test]
    fn review_queue_asks_release_for_ready_item() {
        use serde_json::json;
        let (store, _d) = temp_store();
        new_project(&store, "demo");
        adopt_charter(&store, "demo");
        crate::dispatch::dispatch(
            &store,
            "PUT",
            "/projects/demo/config/workflow",
            Some(&json!({"preset": "togaf"})),
        )
        .unwrap();
        crate::dispatch::dispatch(
            &store,
            "PUT",
            "/projects/demo/config/cadence",
            Some(&json!({"releases": true})),
        )
        .unwrap();
        let add = |title: &str| {
            let f = store.add_feature("demo", title, "", "M", None).unwrap();
            store
                .set_feature_definition("demo", &f.code, Some(full_definition(title)))
                .unwrap();
            store.approve_feature("demo", &f.code, "Ada L").unwrap();
            f.code
        };
        let to_migration = |code: &str| {
            for stage in [
                "Business Arch",
                "System Design",
                "Implementation",
                "Migration",
            ] {
                store.move_feature("demo", code, stage).unwrap();
            }
        };
        let ready = add("Ready");
        let early = add("Early");
        to_migration(&ready);
        // At Implementation the next stage is Migration, not the end: not asked yet.
        for stage in ["Business Arch", "System Design", "Implementation"] {
            store.move_feature("demo", &early, stage).unwrap();
        }
        let queue = || -> Vec<serde_json::Value> {
            serde_json::from_str(
                &crate::dispatch::dispatch(&store, "GET", "/projects/demo/review", None).unwrap(),
            )
            .unwrap()
        };
        let entry = |code: &str| queue().into_iter().find(|e| e["code"] == code);

        // No release yet: asked, with only a new release to choose.
        let asked = entry(&ready).expect("the ready item is asked which release");
        assert_eq!(asked["approval"], "release");
        assert_eq!(asked["release_choices"], json!([]));
        assert!(entry(&early).is_none(), "{:?}", queue());

        // The planned releases, in file order; a shipped one is not a choice.
        for v in ["1.0", "1.1", "2.0"] {
            crate::releases::add(&store, "demo", v, "", "").unwrap();
        }
        let mut releases = crate::releases::load(&store, "demo").unwrap();
        releases[1].state = crate::releases::ReleaseState::Shipped;
        std::fs::write(
            store.project_dir("demo").join("releases.yaml"),
            crate::yaml::to_string(&releases).unwrap(),
        )
        .unwrap();
        let asked = entry(&ready).unwrap();
        assert_eq!(asked["approval"], "release");
        assert_eq!(asked["release_choices"], json!(["1.0", "2.0"]));

        // Planned into one, it is no longer a question.
        crate::releases::plan(&store, "demo", "2.0", std::slice::from_ref(&ready)).unwrap();
        assert!(entry(&ready).is_none(), "{:?}", queue());

        // Releases off: never asked.
        let other = add("Other");
        to_migration(&other);
        assert_eq!(entry(&other).unwrap()["approval"], "release");
        crate::dispatch::dispatch(
            &store,
            "PUT",
            "/projects/demo/config/cadence",
            Some(&json!({"releases": false})),
        )
        .unwrap();
        assert!(entry(&other).is_none(), "{:?}", queue());
    }

    /// FEAT-182: giving and withdrawing a sign-off are events, with who and why.
    #[test]
    fn signoff_events_are_recorded() {
        use serde_json::json;
        let (store, _d, code) = skip_board(vec![]);
        let given = crate::dispatch::dispatch(
            &store,
            "POST",
            &format!("/projects/demo/features/{code}/signoff/design-review"),
            Some(&json!({"by": "Ada L"})),
        )
        .unwrap();
        let path = format!("/projects/demo/features/{code}/signoff/design-review/withdraw");
        let withdrawn = crate::dispatch::dispatch(
            &store,
            "POST",
            &path,
            Some(&json!({"by": "Ada L", "reason": "wrong design"})),
        )
        .unwrap();
        let e1 = crate::eventing::compute_events(
            &store,
            "POST",
            &format!("/projects/demo/features/{code}/signoff/design-review"),
            &given,
        );
        let e2 = crate::eventing::compute_events(&store, "POST", &path, &withdrawn);
        assert_eq!(e1[0].kind, crate::eventing::EventKind::SignoffRecorded);
        assert_eq!(e2[0].kind, crate::eventing::EventKind::SignoffWithdrawn);
        assert!(e2[0].message.contains("wrong design"), "{}", e2[0].message);
        assert!(
            crate::dispatch::commit_message(
                "POST",
                &path,
                Some(&json!({"reason": "wrong design"}))
            )
            .contains("withdraw sign-off design-review")
        );
    }

    /// FEAT-114 R-2: change the definition and the sign-off no longer covers it.
    #[test]
    fn a_signoff_lapses_when_the_definition_changes() {
        use crate::models::FeatureDefinition;
        let (store, _d, code) = gated_board(crate::config::Gate {
            signoffs: vec!["design-review".into()],
            ..Default::default()
        });
        store
            .signoff_feature("demo", &code, "design-review", "Ada L", "", "")
            .unwrap();
        store
            .set_feature_definition(
                "demo",
                &code,
                Some(FeatureDefinition {
                    statement: "Keep a cart for 30 days".into(),
                    ..store
                        .load("demo")
                        .unwrap()
                        .feature(&code)
                        .unwrap()
                        .definition
                        .clone()
                        .unwrap()
                }),
            )
            .unwrap();
        let err = store
            .move_feature_approved("demo", &code, "Scheduled", None)
            .unwrap_err()
            .to_string();
        assert!(err.contains("sign-off 'design-review' lapsed"), "{err}");
        // The old one is kept — raw data is not discarded — and a new one covers the new text.
        store
            .signoff_feature("demo", &code, "design-review", "Ada L", "re-reviewed", "")
            .unwrap();
        let f = store.load("demo").unwrap();
        assert_eq!(
            f.feature(&code)
                .unwrap()
                .definition
                .as_ref()
                .unwrap()
                .signoffs
                .len(),
            2
        );
        store
            .move_feature_approved("demo", &code, "Scheduled", None)
            .unwrap();
    }

    /// FTR-023 R-1, R-2: a design sign-off pins the whole spec it was given on, and keeps its text.
    #[test]
    fn a_design_signoff_pins_the_design_it_was_given_on() {
        let (store, _d, code) = skip_board(vec![crate::readiness::Condition::SpecSections {
            spec_sections: vec!["Design".into()],
        }]);
        let spec = "## Why\nA cart.\n\n## Design\nUse a map.\n";
        store
            .edit_feature("demo", &code, None, Some(spec.into()), None, None)
            .unwrap();
        store
            .signoff_feature("demo", &code, "design-review", "Ada L", "", "")
            .unwrap();
        let (text, rev) = crate::readiness::spec_pin(spec);
        let f = store.load("demo").unwrap().feature(&code).unwrap().clone();
        let given = f.signoff_current("design-review").unwrap();
        assert_eq!(given.spec_rev, rev);
        assert_eq!(store.spec_pin_text("demo", &code, &rev), Some(text));
        // A sign-off no gate pins carries no pin.
        store
            .signoff_feature("demo", &code, "release", "Ada L", "", "")
            .unwrap();
        let f = store.load("demo").unwrap().feature(&code).unwrap().clone();
        assert!(f.signoff_current("release").unwrap().spec_rev.is_empty());
        // One changed line outside ## Design, and it no longer stands.
        store
            .edit_feature(
                "demo",
                &code,
                None,
                Some(spec.replace("A cart.", "A basket.")),
                None,
                None,
            )
            .unwrap();
        let f = store.load("demo").unwrap().feature(&code).unwrap().clone();
        assert!(f.signoff_current("design-review").is_none());
        assert!(f.signoff_spec_changed("design-review").is_some());
        assert!(f.signoff_current("release").is_some());
    }

    /// FTR-023 R-4, R-5, R-6, R-8, R-10: a design edited after its sign-off comes back to the
    /// Review page with the change, and signing again settles it.
    #[test]
    fn the_review_queue_brings_back_a_changed_design() {
        use serde_json::json;
        let (store, _d, code) = skip_board(vec![crate::readiness::Condition::SpecSections {
            spec_sections: vec!["Design".into()],
        }]);
        // A feature's Design holds its tasks and the docs it affects (FTR-006 `design_sections`).
        let spec = "## Why\nA cart.\n\n## Design\nUse a map.\n\n### Implementation tasks\n- T1\n\n\
                    ### Affects docs\n- none\n";
        store
            .edit_feature("demo", &code, None, Some(spec.into()), None, None)
            .unwrap();
        let queue = || -> Vec<serde_json::Value> {
            serde_json::from_str(
                &crate::dispatch::dispatch(&store, "GET", "/projects/demo/review", None).unwrap(),
            )
            .unwrap()
        };
        let entry = || queue().into_iter().find(|e| e["code"] == code.as_str());
        let (_, rev) = crate::readiness::spec_pin(spec);

        // Before the gate: a sign-off entry whose brief is the spec it will pin.
        let e = entry().unwrap();
        assert_eq!(e["approval"], "signoff");
        assert_eq!(e["spec_rev"], rev.as_str());
        assert_eq!(
            e["spec"]["text"],
            crate::readiness::spec_pin(spec).0.as_str()
        );
        assert_eq!(e["spec"]["diff"], json!([]));

        let sign = |rev: &str| {
            crate::dispatch::dispatch(
                &store,
                "POST",
                &format!("/projects/demo/features/{code}/signoff/design-review"),
                Some(&json!({"by": "Ada L", "spec_rev": rev})),
            )
        };
        sign(&rev).unwrap();
        store
            .move_feature_approved("demo", &code, "Build", None)
            .unwrap();
        // The next stage's own sign-off comes first in the queue; settle it.
        assert_eq!(entry().unwrap()["approval"], "signoff");
        store
            .signoff_feature("demo", &code, "release", "Ada L", "", "")
            .unwrap();
        assert!(entry().is_none(), "{:?}", queue());

        // A line outside ## Design changes: back on the page, with the one change.
        let edited = spec.replace("A cart.", "A basket.");
        store
            .edit_feature("demo", &code, None, Some(edited.clone()), None, None)
            .unwrap();
        let e = entry().unwrap();
        assert_eq!(e["approval"], "spec_changed");
        assert_eq!(e["signoffs_needed"], json!(["design-review"]));
        let new_rev = crate::readiness::spec_pin(&edited).1;
        assert_eq!(e["spec_rev"], new_rev.as_str());
        assert_eq!(e["spec"]["previous_kept"], true);
        assert_eq!(e["spec"]["signed_by"], "Ada L");
        let changed: Vec<_> = e["spec"]["diff"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|l| l["op"] != "same")
            .map(|l| format!("{}{}", l["op"], l["text"]))
            .collect();
        assert_eq!(
            changed,
            vec!["\"removed\"\"A cart.\"", "\"added\"\"A basket.\""]
        );

        // The text kept at the last sign-off is gone: still listed, and says so.
        let pin = store
            .project_dir("demo")
            .join("pins")
            .join(&code)
            .join(format!("{rev}.md"));
        std::fs::rename(&pin, pin.with_extension("gone")).unwrap();
        let e = entry().unwrap();
        assert_eq!(e["approval"], "spec_changed");
        assert_eq!(e["spec"]["previous_kept"], false);
        assert_eq!(e["spec"]["diff"], json!([]));
        assert_eq!(
            e["spec"]["text"],
            crate::readiness::spec_pin(&edited).0.as_str()
        );

        // Signing again on the changed text pins it and drops the item from the queue.
        sign(&new_rev).unwrap();
        assert!(entry().is_none(), "{:?}", queue());
    }

    /// FEAT-114 R-3: a sign-off that cannot say who gave it is not evidence of anything.
    #[test]
    fn a_signoff_needs_an_identity() {
        use serde_json::json;
        let (store, _d, code) = gated_board(crate::config::Gate::default());
        assert!(
            store
                .signoff_feature("demo", &code, "design-review", " ", "", "")
                .is_err()
        );
        let err = crate::dispatch::dispatch(
            &store,
            "POST",
            &format!("/projects/demo/features/{code}/signoff/design-review"),
            Some(&json!({})),
        )
        .unwrap_err();
        assert!(err.to_string().contains("who"), "{err}");
        let ok = crate::dispatch::dispatch(
            &store,
            "POST",
            &format!("/projects/demo/features/{code}/signoff/release%20approval"),
            Some(&json!({"by": "Ada L", "note": "go"})),
        );
        assert!(ok.is_ok(), "{ok:?}");
        let f = store.load("demo").unwrap();
        let s = f
            .feature(&code)
            .unwrap()
            .definition
            .as_ref()
            .unwrap()
            .signoffs[0]
            .clone();
        assert_eq!(
            s.id, "release approval",
            "the name is decoded from the path"
        );
        // Approvals now say which status they were given in, too.
        store.approve_feature("demo", &code, "Ada L").unwrap();
        let f = store.load("demo").unwrap();
        let def = f.feature(&code).unwrap().definition.clone().unwrap();
        assert_eq!(def.approvals.last().unwrap().status, "Planned");
    }

    /// FEAT-113 R-1: a blocking gate refuses the move and names every condition that fails.
    #[test]
    fn gates_block_and_list_what_is_missing() {
        use crate::readiness::{Check, Condition};
        let (store, _d, code) = gated_board(crate::config::Gate {
            requires: vec![
                Condition::Check(Check::Requirements),
                Condition::Zachman {
                    zachman: vec!["what".into(), "why".into()],
                },
            ],
            ..Default::default()
        });
        let err = store
            .move_feature_approved("demo", &code, "Scheduled", None)
            .expect_err("the gate must block")
            .to_string();
        for missing in ["no requirements", "[MISSING: What]", "[MISSING: Why]"] {
            assert!(err.contains(missing), "{missing} not named: {err}");
        }
        assert!(
            !err.contains("[MISSING: How]"),
            "only the columns asked for: {err}"
        );
        assert!(err.contains("--override"), "{err}");
        assert_eq!(
            store.load("demo").unwrap().feature(&code).unwrap().status,
            "Planned"
        );
    }

    /// FEAT-113 R-2: a warn gate lets the move through and says what it lacks.
    #[test]
    fn gates_warn_and_move() {
        use crate::readiness::{Check, Condition};
        let (store, _d, code) = gated_board(crate::config::Gate {
            requires: vec![Condition::Check(Check::Requirements)],
            warns: vec![Condition::Check(Check::Goals)],
            enforce: crate::config::Enforce::Warn,
            ..Default::default()
        });
        let (moved, warnings) = store
            .move_feature_gated("demo", &code, "Scheduled", None)
            .unwrap();
        assert_eq!(moved.status, "Scheduled");
        let said: Vec<&str> = warnings.iter().map(|g| g.label.as_str()).collect();
        assert!(
            said.contains(&"no requirements") && said.contains(&"no goal link"),
            "{said:?}"
        );
        // No override was needed, so none is recorded.
        assert_eq!(moved.history.last().unwrap().override_reason, None);
    }

    /// A project with no charter, and a blocking gate on Scheduled (DEF-004).
    fn uncharted_board(gate: crate::config::Gate) -> (Store, tempdir::TempDirLike, String) {
        use crate::models::FeatureDefinition;
        let (store, d) = temp_store();
        new_project(&store, "demo");
        let f = store.add_feature("demo", "Cart", "", "M", None).unwrap();
        store
            .set_feature_definition(
                "demo",
                &f.code,
                Some(FeatureDefinition {
                    statement: "Keep a cart for 7 days".into(),
                    ..Default::default()
                }),
            )
            .unwrap();
        let mut gates = std::collections::BTreeMap::new();
        gates.insert("Scheduled".to_string(), gate);
        store.set_gates("demo", gates).unwrap();
        (store, d, f.code)
    }

    /// DEF-004 R-1: with no charter a move the gate would have refused goes through, and says what
    /// was missing and how to turn the gates on.
    #[test]
    fn no_charter_warns_what_a_gate_would_refuse() {
        use crate::readiness::{Check, Condition};
        let (store, _d, code) = uncharted_board(crate::config::Gate {
            requires: vec![
                Condition::Check(Check::Requirements),
                Condition::Check(Check::Goals),
            ],
            ..Default::default()
        });
        let (moved, warnings) = store
            .move_feature_gated("demo", &code, "Scheduled", None)
            .unwrap();
        assert_eq!(moved.status, "Scheduled");
        assert_eq!(warnings.len(), 1, "{warnings:?}");
        let said = &warnings[0].message;
        assert!(said.contains("no requirements"), "{said}");
        assert!(said.contains("kanbanr charter set"), "{said}");
        assert!(
            !said.contains("goal link"),
            "goals have no charter to judge by: {said}"
        );
    }

    /// DEF-004 R-2: with no charter a move the gate would have passed says nothing.
    #[test]
    fn no_charter_is_silent_when_the_gate_would_pass() {
        use crate::readiness::{Check, Condition};
        let (store, _d, code) = uncharted_board(crate::config::Gate {
            requires: vec![Condition::Check(Check::Statement)],
            ..Default::default()
        });
        let (moved, warnings) = store
            .move_feature_gated("demo", &code, "Scheduled", None)
            .unwrap();
        assert_eq!(moved.status, "Scheduled");
        assert!(warnings.is_empty(), "{warnings:?}");
    }

    /// FEAT-113 R-3: an override passes a blocking gate, and the reason stays in the history.
    #[test]
    fn an_override_is_recorded_in_history() {
        use crate::readiness::{Check, Condition};
        let (store, _d, code) = gated_board(crate::config::Gate {
            requires: vec![Condition::Check(Check::Requirements)],
            ..Default::default()
        });
        let (moved, warnings) = store
            .move_feature_gated("demo", &code, "Scheduled", Some("customer demo tomorrow"))
            .unwrap();
        assert_eq!(moved.status, "Scheduled");
        assert_eq!(
            moved.history.last().unwrap().override_reason.as_deref(),
            Some("customer demo tomorrow")
        );
        assert!(
            warnings.iter().any(|g| g.label == "no requirements"),
            "what was passed over is said"
        );
        // It survives a reload: it is history, and raw data is not discarded.
        let reloaded = store.load("demo").unwrap();
        assert_eq!(
            reloaded
                .feature(&code)
                .unwrap()
                .history
                .last()
                .unwrap()
                .override_reason
                .as_deref(),
            Some("customer demo tomorrow")
        );
    }

    /// DEF-056 R-2: an override the gate did not need is said, not recorded.
    #[test]
    fn an_override_the_gate_did_not_need_is_not_recorded() {
        use crate::readiness::{Check, Condition};
        // A blocking gate that is met: the reason is not recorded, and the move says so.
        let (store, _d, code) = gated_board(crate::config::Gate {
            requires: vec![Condition::Check(Check::Definition)],
            ..Default::default()
        });
        let (moved, warnings) = store
            .move_feature_gated("demo", &code, "Scheduled", Some("just in case"))
            .unwrap();
        assert_eq!(moved.status, "Scheduled");
        assert_eq!(moved.history.last().unwrap().override_reason, None);
        assert!(
            moved
                .definition
                .as_ref()
                .is_none_or(|d| d.started_unapproved.is_empty())
        );
        assert!(warnings.iter().any(|g| g.label == "override not needed"));
        // The same gate unmet still records both.
        let (store, _d, code) = gated_board(crate::config::Gate {
            requires: vec![Condition::Check(Check::Requirements)],
            ..Default::default()
        });
        let (moved, _) = store
            .move_feature_gated("demo", &code, "Scheduled", Some("demo tomorrow"))
            .unwrap();
        assert_eq!(
            moved.history.last().unwrap().override_reason.as_deref(),
            Some("demo tomorrow")
        );
        assert_eq!(
            moved.definition.as_ref().unwrap().started_unapproved,
            "demo tomorrow"
        );
        // A warn gate with failing checks and no reason records nothing.
        let (store, _d, code) = gated_board(crate::config::Gate {
            requires: vec![Condition::Check(Check::Requirements)],
            enforce: crate::config::Enforce::Warn,
            ..Default::default()
        });
        let (moved, warnings) = store
            .move_feature_gated("demo", &code, "Scheduled", None)
            .unwrap();
        assert_eq!(moved.history.last().unwrap().override_reason, None);
        assert!(
            moved
                .definition
                .as_ref()
                .unwrap()
                .started_unapproved
                .is_empty()
        );
        assert!(warnings.iter().any(|g| g.label == "no requirements"));
        assert!(!warnings.iter().any(|g| g.label == "override not needed"));
    }

    /// FEAT-113 R-4: with no gates declared, the synthesised ones make exactly the decisions the old
    /// start gate made, for every status of both built-in workflows.
    #[test]
    fn effective_gates_reproduce_the_legacy_gate() {
        use crate::config::{Action, ProjectConfig};
        // The togaf preset declares its own gates now; the synthesis is for workflows that do not.
        let mut togaf = crate::config::togaf_preset("t");
        togaf.gates.clear();
        for config in [
            ProjectConfig::default_for("d"),
            togaf,
            // The built-in rule itself; the method on top of it is FEAT-193's test.
            crate::config::preset_bare("default")
                .unwrap()
                .into_config("n"),
        ] {
            let gates = config.effective_gates();
            let first_active = config.displayed_states.iter().find(|s| {
                **s != config.default_state
                    && !crate::graph::is_terminal_status(&config, s)
                    && !config.is_no_op(s)
            });
            for status in &config.statuses {
                // The old rule, restated: displayed, not the default, not terminal, not a no-op.
                let old_gated = config.displayed_states.contains(status)
                    && *status != config.default_state
                    && !crate::graph::is_terminal_status(&config, status)
                    && !config.is_no_op(status);
                let gate = gates.get(status);
                assert_eq!(gate.is_some(), old_gated, "{status}");
                if let Some(gate) = gate {
                    assert_eq!(gate.enforce, crate::config::Enforce::Block);
                    assert_eq!(gate.requires.len(), 2, "definition and approval");
                    assert_eq!(
                        gate.on_enter.contains(&Action::Branch),
                        Some(status) == first_active,
                        "the branch is made where work starts: {status}"
                    );
                }
            }
        }
    }

    /// FEAT-113 R-5: a gate that could never match is refused when the workflow is saved.
    #[test]
    fn unknown_gate_names_are_rejected() {
        use serde_json::json;
        let (store, _d) = temp_store();
        new_project(&store, "demo");
        let put = |gates: serde_json::Value| {
            crate::dispatch::dispatch(
                &store,
                "PUT",
                "/projects/demo/config/workflow",
                Some(&json!({"defaults": true, "gates": gates})),
            )
        };
        assert!(
            put(json!({"Nowhere": {"requires": ["statement"]}})).is_err(),
            "unknown status"
        );
        assert!(
            put(json!({"In Progress": {"requires": ["telepathy"]}})).is_err(),
            "unknown check"
        );
        let err = put(json!({"In Progress": {"requires": [{"zachman": ["what", "whence"]}]}}))
            .unwrap_err()
            .to_string();
        assert!(err.contains("whence"), "{err}");
        // A good one is accepted, and removing a status a gate names is refused.
        assert!(
            put(json!({"In Progress": {"requires": ["statement", {"zachman": ["what"]}]}})).is_ok()
        );
        let err = store
            .set_workflow(
                "demo",
                vec!["Planned".into(), "Completed".into()],
                Default::default(),
                None,
                None,
                None,
                None,
            )
            .unwrap_err();
        assert!(err.to_string().contains("In Progress"), "{err}");
    }

    /// FEAT-112 R-1: one item, asked through every surface, gets one answer. The endpoint (what
    /// the monitor reads and `check` prints), doctor and `query --gap` used to carry separate copies
    /// of the rules, and they disagreed — doctor never asked for a green test, the query counted a
    /// ratified item as unapproved.
    #[test]
    fn readiness_is_one_answer_across_surfaces() {
        use crate::models::{FeatureDefinition, Requirement, TestRef, TestState};
        use serde_json::Value;
        let (store, _d) = temp_store();
        new_project(&store, "demo");
        adopt_charter(&store, "demo");
        let f = store.add_feature("demo", "Cart", "", "M", None).unwrap();
        store
            .set_feature_definition(
                "demo",
                &f.code,
                Some(FeatureDefinition {
                    statement: "Keep a cart for 7 days".into(),
                    goals: vec!["G-9".into()], // not in the charter
                    requirements: vec![
                        Requirement {
                            id: "R-1".into(),
                            text: "carts are kept".into(), // not EARS
                            tests: vec![TestRef {
                                name: "t1".into(),
                                state: TestState::Red,
                                ..Default::default()
                            }],
                            ..Default::default()
                        },
                        Requirement {
                            id: "R-2".into(),
                            text: "WHEN a cart is idle, THE SYSTEM SHALL keep it.".into(),
                            ..Default::default()
                        },
                    ],
                    ..Default::default()
                }),
            )
            .unwrap();

        let out = crate::dispatch::dispatch(
            &store,
            "GET",
            &format!("/projects/demo/features/{}/readiness", f.code),
            None,
        )
        .unwrap();
        let endpoint: Value = serde_json::from_str(&out).unwrap();
        let said: Vec<String> = endpoint["gaps"]
            .as_array()
            .unwrap()
            .iter()
            .map(|g| g["message"].as_str().unwrap().to_string())
            .collect();
        let project = store.load("demo").unwrap();
        let item = project.feature(&f.code).unwrap();
        let engine: Vec<String> = crate::readiness::evaluate(item, None, crate::readiness::CHECK)
            .into_iter()
            .map(|g| g.message)
            .collect();
        assert_eq!(said, engine, "the endpoint is the engine's CHECK list");

        // Every rule doctor shares with check says exactly the same thing in both.
        let doctor = crate::doctor::run_project(&store, "demo").unwrap();
        let doctor_said: Vec<&str> = doctor
            .issues
            .iter()
            .filter(|i| i.code.as_deref() == Some(f.code.as_str()))
            .map(|i| i.message.as_str())
            .collect();
        for shared in ["R-1 is not in EARS form", "R-2 has no test"] {
            let from_check = said.iter().find(|m| m.starts_with(shared)).unwrap();
            assert!(
                doctor_said.contains(&from_check.as_str()),
                "doctor must say {from_check:?} word for word: {doctor_said:?}"
            );
        }
        // Doctor's own extra: the goal the charter does not have, reported as an error.
        assert!(
            doctor.issues.iter().any(
                |i| i.severity == crate::doctor::Severity::Error && i.message.contains("'G-9'")
            )
        );

        // The query's groups agree with the gaps above.
        // why: Zachman is unanswered; test: nothing is green; approval: never approved.
        for (group, expect) in [("why", true), ("test", true), ("approval", true)] {
            assert_eq!(
                !crate::readiness::evaluate(
                    item,
                    None,
                    crate::readiness::query_group(group).unwrap()
                )
                .is_empty(),
                expect
            );
            let out = crate::dispatch::dispatch(
                &store,
                "GET",
                &format!("/projects/demo/query?gap={group}"),
                None,
            )
            .unwrap();
            let hits: Value = serde_json::from_str(&out).unwrap();
            let found = hits.to_string().contains(&f.code);
            assert_eq!(found, expect, "query --gap {group}: {hits}");
        }
    }

    #[test]
    fn gap_reporting_stays_quiet_about_work_that_predates_the_method() {
        // The check that decides whether anyone ever runs `doctor` again: a board full of finished
        // items must produce nothing, or the signal drowns.
        let (store, _d) = temp_store();
        new_project(&store, "demo");
        let old = store.add_feature("demo", "Ancient", "", "M", None).unwrap();
        store.move_feature("demo", &old.code, "Scheduled").unwrap();
        let done = store
            .add_feature("demo", "Finished", "", "M", None)
            .unwrap();
        adopt_charter(&store, "demo");
        let live = store.add_feature("demo", "Live", "", "M", None).unwrap();
        store.move_feature("demo", &done.code, "Scheduled").unwrap();
        store.move_feature("demo", &done.code, "Completed").unwrap();

        let report = crate::doctor::run_project(&store, "demo").unwrap();
        let definition_issues: Vec<&crate::doctor::Issue> =
            report.issues.iter().filter(|i| i.code.is_some()).collect();
        assert_eq!(
            definition_issues.len(),
            1,
            "only the item created after adoption is in scope: {definition_issues:?}"
        );
        assert_eq!(
            definition_issues[0].code.as_deref(),
            Some(live.code.as_str())
        );
        assert!(definition_issues[0].message.contains("no definition"));

        // A goal nobody is working on is worth saying once, at project level.
        assert!(
            report
                .issues
                .iter()
                .any(|i| i.code.is_none() && i.message.contains("has no work linked to it"))
        );
    }

    #[test]
    fn requirement_checks_name_gaps_and_unsupported_claims() {
        let (store, _d) = temp_store();
        new_project(&store, "demo");
        adopt_charter(&store, "demo");
        let f = store.add_feature("demo", "Live", "", "M", None).unwrap();
        let def: crate::models::FeatureDefinition = crate::yaml::from_str(
            r#"
statement: A statement
goals: [G-1]
zachman: {what: w, how: h, where: e, when: n, who: o, why: y}
requirements:
  - kind: functional
    text: "The cart should be user friendly."
    tests: [{name: cart::friendly, state: planned}]
  - kind: functional
    text: "WHEN a cart is abandoned, THE SYSTEM SHALL retain it."
  - kind: nfr
    text: "THE SYSTEM SHALL respond quickly."
    iso25010: [Reliability]
    scenario: {stimulus: s, environment: e, response: r, measure: "under 200 ms"}
    tests: [{name: bench::latency, state: planned}]
"#,
        )
        .unwrap();
        store
            .set_feature_definition("demo", &f.code, Some(def))
            .unwrap();
        // `feature define` refuses an unknown tag now (MNT-009); one stored before that is still
        // reported, so the board file says it here.
        let path = store.feature_path("demo", &f.status, &f.code);
        let text = std::fs::read_to_string(&path).unwrap();
        std::fs::write(&path, text.replace("- Reliability", "- Speediness")).unwrap();
        let messages: Vec<String> = crate::doctor::run_project(&store, "demo")
            .unwrap()
            .issues
            .iter()
            .filter(|i| i.code.as_deref() == Some(f.code.as_str()))
            .map(|i| i.message.clone())
            .collect();
        let said = |needle: &str| messages.iter().any(|m| m.contains(needle));

        assert!(said("R-1 is not in EARS form"), "{messages:?}");
        assert!(said("R-2 has no test"), "{messages:?}");
        assert!(said("'Speediness', which is not an ISO"), "{messages:?}");
        // The measure says "under 200 ms" but names nothing that checks it — rigour by appearance.
        assert!(said("R-3: the measure names no test"), "{messages:?}");
        // R-1 has a test and R-3 has a tag+scenario, so those are NOT reported.
        assert!(!said("R-1 has no test"), "{messages:?}");
        assert!(
            !said("R-3 is a quality requirement with no ISO"),
            "{messages:?}"
        );
    }

    #[test]
    fn an_exempt_item_and_a_linked_goal_go_unreported() {
        let (store, _d) = temp_store();
        new_project(&store, "demo");
        adopt_charter(&store, "demo");
        let f = store.add_feature("demo", "Spike", "", "M", None).unwrap();
        let def: crate::models::FeatureDefinition =
            crate::yaml::from_str("exempt: throwaway spike, deleted on Friday\nstatement: \"\"\n")
                .unwrap();
        store
            .set_feature_definition("demo", &f.code, Some(def))
            .unwrap();
        let issues = crate::doctor::run_project(&store, "demo").unwrap();
        assert!(
            !issues
                .issues
                .iter()
                .any(|i| i.code.as_deref() == Some(f.code.as_str())),
            "a recorded exemption silences the item: {issues:?}"
        );
    }

    #[test]
    fn a_test_moves_planned_to_red_to_green_without_rewriting_the_definition() {
        use crate::models::TestState;
        let (store, _d) = temp_store();
        new_project(&store, "demo");
        let f = store.add_feature("demo", "Cart", "", "M", None).unwrap();
        store
            .set_feature_definition("demo", &f.code, Some(full_definition("Keep carts")))
            .unwrap();
        let statement_before = store
            .load("demo")
            .unwrap()
            .feature(&f.code)
            .unwrap()
            .definition
            .clone()
            .unwrap()
            .statement;

        for (state, rev) in [(TestState::Red, None), (TestState::Green, Some("abc1234"))] {
            store
                .set_test_state("demo", &f.code, "R-1", "core::does_the_thing", state, rev)
                .unwrap();
            let def = store
                .load("demo")
                .unwrap()
                .feature(&f.code)
                .unwrap()
                .definition
                .clone()
                .unwrap();
            assert_eq!(def.requirements[0].tests[0].state, state);
            // Flipping evidence must not disturb the prose — that is the whole point of a
            // targeted op rather than re-sending the block.
            assert_eq!(def.statement, statement_before);
        }
        let def = store
            .load("demo")
            .unwrap()
            .feature(&f.code)
            .unwrap()
            .definition
            .clone()
            .unwrap();
        assert_eq!(def.requirements[0].tests[0].checked_rev, "abc1234");

        // Naming something that does not exist fails loudly rather than silently doing nothing.
        assert!(
            store
                .set_test_state(
                    "demo",
                    &f.code,
                    "R-9",
                    "core::does_the_thing",
                    TestState::Green,
                    None
                )
                .is_err()
        );
        assert!(
            store
                .set_test_state("demo", &f.code, "R-1", "core::typo", TestState::Green, None)
                .is_err()
        );
    }

    #[test]
    fn the_togaf_preset_is_a_phase_workflow_not_a_second_field() {
        let config = crate::config::togaf_preset("arch");
        assert_eq!(config.default_state, "Vision");
        assert_eq!(config.terminal_states, vec!["Operations".to_string()]);
        assert_eq!(config.displayed_states.len(), 6);
        // Forward one phase and back one phase — rework is normal — but not a leap to the end.
        assert!(config.transition_allowed("Vision", "Business Arch"));
        assert!(config.transition_allowed("System Design", "Business Arch"));
        assert!(!config.transition_allowed("Vision", "Operations"));
        // Any phase can be dispositioned, and a no-op state reopens at the start.
        assert!(config.transition_allowed("Implementation", "Out-of-Scope"));
        assert!(config.transition_allowed("Out-of-Scope", "Vision"));
    }

    #[test]
    fn feature_requires_existing_milestone() {
        let (store, _d) = temp_store();
        new_project(&store, "demo");
        // Empty milestone is rejected.
        assert!(matches!(
            store.add_feature("demo", "X", "", "", None).unwrap_err(),
            CoreError::MilestoneRequired
        ));
        // Unknown milestone is rejected.
        assert!(matches!(
            store
                .add_feature("demo", "X", "", "NOPE", None)
                .unwrap_err(),
            CoreError::MilestoneNotFound(_)
        ));
    }

    #[test]
    fn feature_attrs_and_cross_feature_deps() {
        let (store, _d) = temp_store();
        new_project(&store, "demo");
        let a = store.add_feature("demo", "A", "", "M", None).unwrap();
        let b = store.add_feature("demo", "B", "", "M", None).unwrap();

        // Set attrs on B, depending on A.
        let b2 = store
            .set_feature_attrs(
                "demo",
                &b.code,
                Some("chore".into()),
                Some("high".into()),
                Some("2026-07-01".into()),
                None,
                None,
                Some(vec!["infra".into(), "ci".into()]),
                Some(vec![a.code.clone()]),
            )
            .unwrap();
        assert_eq!(b2.kind.as_deref(), Some("chore"));
        assert_eq!(b2.priority.as_deref(), Some("high"));
        assert_eq!(b2.labels, vec!["infra".to_string(), "ci".to_string()]);
        assert_eq!(b2.depends_on, vec![a.code.clone()]);
        // Persists/reloads.
        assert_eq!(
            store
                .load("demo")
                .unwrap()
                .feature(&b.code)
                .unwrap()
                .kind
                .as_deref(),
            Some("chore")
        );

        // Empty string clears; unknown dep rejected; cycle rejected; self-dep rejected.
        let cleared = store
            .set_feature_attrs(
                "demo",
                &b.code,
                Some("".into()),
                None,
                None,
                None,
                None,
                None,
                None,
            )
            .unwrap();
        assert!(cleared.kind.is_none());
        assert!(matches!(
            store
                .set_feature_attrs(
                    "demo",
                    &a.code,
                    None,
                    None,
                    None,
                    None,
                    None,
                    None,
                    Some(vec!["NOPE".into()])
                )
                .unwrap_err(),
            CoreError::UnknownDependency(_)
        ));
        // A depends on B, B depends on A -> cycle.
        store
            .set_feature_attrs(
                "demo",
                &b.code,
                None,
                None,
                None,
                None,
                None,
                None,
                Some(vec![a.code.clone()]),
            )
            .unwrap();
        assert!(matches!(
            store
                .set_feature_attrs(
                    "demo",
                    &a.code,
                    None,
                    None,
                    None,
                    None,
                    None,
                    None,
                    Some(vec![b.code.clone()])
                )
                .unwrap_err(),
            CoreError::DependencyCycle(_)
        ));
        assert!(matches!(
            store
                .set_feature_attrs(
                    "demo",
                    &a.code,
                    None,
                    None,
                    None,
                    None,
                    None,
                    None,
                    Some(vec![a.code.clone()])
                )
                .unwrap_err(),
            CoreError::DependencyCycle(_)
        ));
    }

    #[test]
    fn cross_project_dependencies() {
        let (store, _d) = temp_store();
        new_project(&store, "alpha"); // seeds milestone "M"
        new_project(&store, "beta");
        let a = store.add_feature("alpha", "A", "", "M", None).unwrap(); // alpha:FEAT-001
        let b = store.add_feature("beta", "B", "", "M", None).unwrap(); //  beta:FEAT-001

        // A qualified cross-project dependency resolves and is stored verbatim.
        store
            .set_feature_attrs(
                "beta",
                &b.code,
                None,
                None,
                None,
                None,
                None,
                None,
                Some(vec!["alpha:FEAT-001".into()]),
            )
            .unwrap();
        assert_eq!(
            store
                .load("beta")
                .unwrap()
                .feature(&b.code)
                .unwrap()
                .depends_on,
            vec!["alpha:FEAT-001".to_string()]
        );

        // Dangling cross-project refs are rejected (missing code, and missing project).
        assert!(matches!(
            store
                .set_feature_attrs(
                    "beta",
                    &b.code,
                    None,
                    None,
                    None,
                    None,
                    None,
                    None,
                    Some(vec!["alpha:FEAT-999".into()])
                )
                .unwrap_err(),
            CoreError::UnknownDependency(_)
        ));
        assert!(matches!(
            store
                .set_feature_attrs(
                    "beta",
                    &b.code,
                    None,
                    None,
                    None,
                    None,
                    None,
                    None,
                    Some(vec!["ghost:FEAT-001".into()])
                )
                .unwrap_err(),
            CoreError::UnknownDependency(_)
        ));

        // Cross-project cycle: beta:B already depends on alpha:A, so alpha:A -> beta:B is a cycle.
        assert!(matches!(
            store
                .set_feature_attrs(
                    "alpha",
                    &a.code,
                    None,
                    None,
                    None,
                    None,
                    None,
                    None,
                    Some(vec!["beta:FEAT-001".into()])
                )
                .unwrap_err(),
            CoreError::DependencyCycle(_)
        ));
        // The rejected cyclic write did not persist.
        assert!(
            store
                .load("alpha")
                .unwrap()
                .feature(&a.code)
                .unwrap()
                .depends_on
                .is_empty()
        );
    }

    #[test]
    fn rename_status_migrates_config_and_features() {
        let (store, d) = temp_store();
        new_project(&store, "demo"); // default workflow incl. "Scheduled"
        let f = store
            .add_feature("demo", "Login", "# spec", "M", None)
            .unwrap();
        store.move_feature("demo", &f.code, "Scheduled").unwrap();
        let proj = d.path.join("projects").join("demo");
        assert!(
            proj.join("features")
                .join("Scheduled")
                .join("FEAT-001.yaml")
                .is_file()
        );

        // Rename the status the feature is in.
        store
            .rename_status("demo", "Scheduled", "In Progress")
            .unwrap();

        // Config renamed everywhere; old status gone, new present and displayed.
        let p = store.load("demo").unwrap();
        assert!(p.config.has_status("In Progress") && !p.config.has_status("Scheduled"));
        assert!(p.config.displayed_states.iter().any(|s| s == "In Progress"));
        // Feature migrated: status field + on-disk folder moved, old folder gone.
        assert_eq!(p.feature(&f.code).unwrap().status, "In Progress");
        assert!(
            proj.join("features")
                .join("In Progress")
                .join("FEAT-001.yaml")
                .is_file()
        );
        assert!(!proj.join("features").join("Scheduled").exists());

        // Renaming an unknown status errors; renaming onto an existing one is rejected.
        assert!(matches!(
            store.rename_status("demo", "Nope", "X").unwrap_err(),
            CoreError::UnknownStatus(_)
        ));
        assert!(
            store
                .rename_status("demo", "In Progress", "Completed")
                .is_err()
        );
    }

    #[test]
    fn readiness_ready_blocked_and_completed_unblocks() {
        use crate::graph::{DependencyView, Readiness};
        let (store, _d) = temp_store();
        new_project(&store, "demo");
        let a = store.add_feature("demo", "A", "", "M", None).unwrap(); // FEAT-001
        let b = store.add_feature("demo", "B", "", "M", None).unwrap(); // FEAT-002, deps on A
        store
            .set_feature_attrs(
                "demo",
                &b.code,
                None,
                None,
                None,
                None,
                None,
                None,
                Some(vec![a.code.clone()]),
            )
            .unwrap();

        let view = DependencyView::build(&store, None).unwrap();
        let qa = crate::graph::qualify("demo", &a.code);
        let qb = crate::graph::qualify("demo", &b.code);
        // A has no deps -> ready. B depends on the (non-terminal) A -> blocked.
        assert_eq!(view.readiness(&qa), Some(Readiness::Ready));
        assert_eq!(view.readiness(&qb), Some(Readiness::Blocked));
        assert_eq!(view.ready(Some("demo")), vec![qa.clone()]);
        assert_eq!(view.blocked(Some("demo")), vec![qb.clone()]);

        // Complete A (Planned -> Scheduled -> Completed). Now B is unblocked, A is "done".
        store.move_feature("demo", &a.code, "Scheduled").unwrap();
        store.move_feature("demo", &a.code, "Completed").unwrap();
        let view = DependencyView::build(&store, None).unwrap();
        assert_eq!(view.readiness(&qa), Some(Readiness::Done));
        assert_eq!(view.readiness(&qb), Some(Readiness::Ready));
        assert!(view.blocked(Some("demo")).is_empty());

        // A no-op (inert) dependency also counts as terminal -> dependent is ready.
        let c = store.add_feature("demo", "C", "", "M", None).unwrap();
        let d = store.add_feature("demo", "D", "", "M", None).unwrap();
        store
            .set_feature_attrs(
                "demo",
                &d.code,
                None,
                None,
                None,
                None,
                None,
                None,
                Some(vec![c.code.clone()]),
            )
            .unwrap();
        store.move_feature("demo", &c.code, "Out-of-Scope").unwrap();
        let view = DependencyView::build(&store, None).unwrap();
        assert_eq!(
            view.readiness(&crate::graph::qualify("demo", &c.code)),
            Some(Readiness::Done)
        );
        assert_eq!(
            view.readiness(&crate::graph::qualify("demo", &d.code)),
            Some(Readiness::Ready)
        );
    }

    #[test]
    fn config_schema_version_defaults_and_stamps() {
        let (store, d) = temp_store();
        // A freshly-init project carries the schema its content needs (stamped on save): the base
        // layout, as it declares no gates.
        new_project(&store, "demo");
        assert_eq!(
            store.load("demo").unwrap().config.schema_version,
            crate::config::BASE_SCHEMA_VERSION
        );

        // Declaring gates once stamped the version that knows them (3, FEAT-113); since canonical
        // revisions (FEAT-187) every board is stamped 5, which knows them, gates or not.
        let mut gates = std::collections::BTreeMap::new();
        gates.insert("Scheduled".to_string(), crate::config::Gate::default());
        store.set_gates("demo", gates).unwrap();
        assert_eq!(store.load("demo").unwrap().config.schema_version, 5);
        store.set_gates("demo", Default::default()).unwrap();
        assert_eq!(
            store.load("demo").unwrap().config.schema_version,
            crate::config::BASE_SCHEMA_VERSION
        );

        // A legacy config (no schema_version key) reads as 0, which is before canonical revisions:
        // it is refused until `kanbanr migrate` has run (FEAT-187), where it was once read as it
        // stood and forward-stamped on its next save.
        let cfg_path = d.path.join("projects").join("demo").join("config.yaml");
        let text = std::fs::read_to_string(&cfg_path).unwrap();
        let legacy: String = text
            .lines()
            .filter(|l| !l.starts_with("schema_version"))
            .collect::<Vec<_>>()
            .join("\n");
        assert!(!legacy.contains("schema_version"));
        std::fs::write(&cfg_path, legacy).unwrap();
        assert!(matches!(
            store.load("demo"),
            Err(CoreError::NeedsMigration {
                found: 0,
                needed: 5
            })
        ));
        assert!(
            store
                .set_project_meta("demo", Some("Demo".into()), None, None, None)
                .is_err(),
            "nothing is written to it either"
        );
        crate::migrate::migrate_to_v5(&store).unwrap();
        assert_eq!(
            store.load("demo").unwrap().config.schema_version,
            crate::config::BASE_SCHEMA_VERSION
        );
    }

    #[test]
    fn impact_is_transitive_downstream_closure() {
        use crate::graph::{DependencyView, qualify};
        let (store, _d) = temp_store();
        new_project(&store, "demo");
        let a = store.add_feature("demo", "A", "", "M", None).unwrap();
        let b = store.add_feature("demo", "B", "", "M", None).unwrap();
        let c = store.add_feature("demo", "C", "", "M", None).unwrap();
        // B -> A, C -> B (chain). impact(A) = {B, C}; impact(B) = {C}; impact(C) = {}.
        store
            .set_feature_attrs(
                "demo",
                &b.code,
                None,
                None,
                None,
                None,
                None,
                None,
                Some(vec![a.code.clone()]),
            )
            .unwrap();
        store
            .set_feature_attrs(
                "demo",
                &c.code,
                None,
                None,
                None,
                None,
                None,
                None,
                Some(vec![b.code.clone()]),
            )
            .unwrap();

        let view = DependencyView::build(&store, None).unwrap();
        assert_eq!(
            view.impact(&qualify("demo", &a.code)),
            vec![qualify("demo", &b.code), qualify("demo", &c.code)]
        );
        assert_eq!(
            view.impact(&qualify("demo", &b.code)),
            vec![qualify("demo", &c.code)]
        );
        assert!(view.impact(&qualify("demo", &c.code)).is_empty());
    }

    #[test]
    fn cross_project_readiness() {
        use crate::graph::{DependencyView, Readiness, qualify};
        let (store, _d) = temp_store();
        new_project(&store, "alpha");
        new_project(&store, "beta");
        let a = store.add_feature("alpha", "A", "", "M", None).unwrap(); // alpha:FEAT-001
        let b = store.add_feature("beta", "B", "", "M", None).unwrap(); //  beta:FEAT-001
        // beta:B depends on alpha:A (cross-project).
        store
            .set_feature_attrs(
                "beta",
                &b.code,
                None,
                None,
                None,
                None,
                None,
                None,
                Some(vec!["alpha:FEAT-001".into()]),
            )
            .unwrap();

        let qa = qualify("alpha", &a.code);
        let qb = qualify("beta", &b.code);
        let view = DependencyView::build(&store, None).unwrap();
        // B is blocked by the non-terminal cross-project dep A.
        assert_eq!(view.readiness(&qb), Some(Readiness::Blocked));
        // impact(alpha:A) reaches across projects to beta:B.
        assert_eq!(view.impact(&qa), vec![qb.clone()]);
        // Portfolio-wide blocked includes beta:B; per-project beta blocked includes it too.
        assert!(view.blocked(None).contains(&qb));
        assert_eq!(view.blocked(Some("beta")), vec![qb.clone()]);

        // Complete alpha:A -> beta:B becomes ready (cross-project unblock).
        store.move_feature("alpha", &a.code, "Scheduled").unwrap();
        store.move_feature("alpha", &a.code, "Completed").unwrap();
        let view = DependencyView::build(&store, None).unwrap();
        assert_eq!(view.readiness(&qb), Some(Readiness::Ready));
    }

    #[test]
    fn dispatch_readiness_and_graph_routes() {
        use crate::dispatch::dispatch;
        let (store, _d) = temp_store();
        new_project(&store, "demo");
        let a = store.add_feature("demo", "A", "", "M", None).unwrap();
        let b = store.add_feature("demo", "B", "", "M", None).unwrap();
        store
            .set_feature_attrs(
                "demo",
                &b.code,
                None,
                None,
                None,
                None,
                None,
                None,
                Some(vec![a.code.clone()]),
            )
            .unwrap();

        let ready = dispatch(&store, "GET", "/projects/demo/ready", None).unwrap();
        assert!(ready.contains("demo:FEAT-001") && !ready.contains("FEAT-002"));
        let blocked = dispatch(&store, "GET", "/projects/demo/blocked", None).unwrap();
        assert!(blocked.contains("demo:FEAT-002"));
        let impact = dispatch(
            &store,
            "GET",
            "/projects/demo/features/FEAT-001/impact",
            None,
        )
        .unwrap();
        assert!(impact.contains("demo:FEAT-002"));
        let json = dispatch(&store, "GET", "/projects/demo/graph?format=json", None).unwrap();
        assert!(json.contains("\"nodes\"") && json.contains("\"readiness\""));
        let dot = dispatch(&store, "GET", "/projects/demo/graph?format=dot", None).unwrap();
        assert!(dot.starts_with("digraph") && dot.contains("->"));
        // Portfolio-wide route works too.
        assert!(
            dispatch(&store, "GET", "/ready", None)
                .unwrap()
                .contains("demo:FEAT-001")
        );
        // Unknown project / feature -> error.
        assert!(matches!(
            dispatch(&store, "GET", "/projects/ghost/ready", None).unwrap_err(),
            CoreError::ProjectNotFound(_)
        ));
    }

    #[test]
    fn doctor_detects_integrity_problems() {
        use crate::doctor::{self, Severity};
        let (store, d) = temp_store();
        new_project(&store, "demo"); // seeds milestone "M", current schema
        let f = store.add_feature("demo", "Login", "", "M", None).unwrap();

        // A clean project reports no Errors.
        let report = doctor::run(&store).unwrap();
        assert!(
            !report.has_errors(),
            "clean project should have no errors: {report:?}"
        );

        // Unknown milestone (error): delete the feature's milestone reference by editing the yaml.
        let feat_yaml = d
            .path
            .join("projects")
            .join("demo")
            .join("features")
            .join("Planned")
            .join(format!("{}.yaml", f.code));
        let yaml = std::fs::read_to_string(&feat_yaml).unwrap();
        let yaml = yaml.replace("milestone: M", "milestone: GONE");
        std::fs::write(&feat_yaml, yaml).unwrap();

        let report = doctor::run(&store).unwrap();
        assert!(
            report.has_errors(),
            "expected an error for the unknown milestone"
        );
        assert!(
            report.issues.iter().any(|i| i.severity == Severity::Error
                && i.code.as_deref() == Some(f.code.as_str())
                && i.message.contains("unknown milestone")),
            "missing unknown-milestone error: {report:?}"
        );

        // run_project scopes to one project but finds the same issues.
        let scoped = doctor::run_project(&store, "demo").unwrap();
        assert!(scoped.has_errors());

        // Outdated schema: a config at schema_version 0 predates canonical revisions (FEAT-187).
        // It was a warning while such a board could still be read; now the project cannot be
        // scanned until it is migrated, and doctor says so as an error rather than skipping it.
        let cfg_path = d.path.join("projects").join("demo").join("config.yaml");
        let cfg = std::fs::read_to_string(&cfg_path).unwrap();
        let cfg = cfg.replace(
            &format!("schema_version: {}", crate::config::BASE_SCHEMA_VERSION),
            "schema_version: 0",
        );
        std::fs::write(&cfg_path, cfg).unwrap();
        let report = doctor::run(&store).unwrap();
        assert!(
            report.issues.iter().any(|i| i.severity == Severity::Error
                && i.project == "demo"
                && i.message.contains("kanbanr migrate")),
            "missing needs-migration error: {report:?}"
        );
        assert!(doctor::run_project(&store, "demo").is_err());
    }

    #[test]
    fn doctor_detects_dangling_dependency() {
        use crate::doctor::{self, Severity};
        let (store, d) = temp_store();
        new_project(&store, "demo");
        let f = store.add_feature("demo", "Login", "", "M", None).unwrap();

        // Cross-project ref validation rejects CREATING a dangling dep, so write one to disk
        // directly to simulate a ref that went stale (e.g. its target was renamed away).
        let feat_yaml = d
            .path
            .join("projects")
            .join("demo")
            .join("features")
            .join("Planned")
            .join(format!("{}.yaml", f.code));
        let yaml = std::fs::read_to_string(&feat_yaml).unwrap();
        // The empty list serializes as `depends_on: []`; swap in a dangling same-project ref.
        assert!(
            yaml.contains("depends_on: []"),
            "expected empty depends_on list: {yaml}"
        );
        let yaml = yaml.replace("depends_on: []", "depends_on:\n- FEAT-999");
        std::fs::write(&feat_yaml, yaml).unwrap();

        let report = doctor::run(&store).unwrap();
        assert!(
            report.issues.iter().any(|i| i.severity == Severity::Error
                && i.message.contains("dangling dependency")
                && i.message.contains("FEAT-999")),
            "missing dangling-dependency error: {report:?}"
        );
    }

    #[test]
    fn dispatch_routes_data_operations() {
        use crate::dispatch::{commit_message, dispatch, is_mutation};
        let (store, _d) = temp_store();
        // Create project, milestone, feature via the shared dispatcher (as local mode does).
        dispatch(
            &store,
            "POST",
            "/projects",
            Some(&serde_json::json!({"name":"demo"})),
        )
        .unwrap();
        dispatch(
            &store,
            "POST",
            "/projects/demo/milestones",
            Some(&serde_json::json!({"name":"M","code":"MS-1"})),
        )
        .unwrap();
        let out = dispatch(
            &store,
            "POST",
            "/projects/demo/features",
            Some(&serde_json::json!({"title":"Login","milestone":"MS-1","specification":"# s"})),
        )
        .unwrap();
        assert!(out.contains("FEAT-001"));
        // Read it back.
        let proj = dispatch(&store, "GET", "/projects/demo", None).unwrap();
        assert!(proj.contains("Login"));
        // Export (raw markdown, not JSON).
        let md = dispatch(
            &store,
            "GET",
            "/projects/demo/features/FEAT-001/export?format=md",
            None,
        )
        .unwrap();
        assert!(md.contains("# s") || md.contains("Login"));
        // Helpers.
        assert!(is_mutation("POST") && !is_mutation("GET"));
        assert_eq!(
            commit_message("POST", "/projects/demo/features", None),
            "add feature item"
        );
        // Unknown route -> NoSuchRoute, the daemon's 404 (FEAT-177; it was Unsupported, a 400),
        // worded as before.
        let unknown = dispatch(&store, "GET", "/nope", None).unwrap_err();
        assert_eq!(unknown.to_string(), "unsupported operation: GET /nope");
        assert!(matches!(unknown, CoreError::NoSuchRoute(_)));
    }

    #[test]
    fn feature_ownership_set_clear_and_persist() {
        let (store, _d) = temp_store();
        new_project(&store, "demo");
        let a = store.add_feature("demo", "A", "", "M", None).unwrap();

        // Set assignee + team.
        let set = store
            .set_feature_attrs(
                "demo",
                &a.code,
                None,
                None,
                None,
                Some("alice".into()),
                Some("core".into()),
                None,
                None,
            )
            .unwrap();
        assert_eq!(set.assignee.as_deref(), Some("alice"));
        assert_eq!(set.team.as_deref(), Some("core"));
        // Persists/reloads.
        let reloaded = store.load("demo").unwrap();
        let f = reloaded.feature(&a.code).unwrap();
        assert_eq!(f.assignee.as_deref(), Some("alice"));
        assert_eq!(f.team.as_deref(), Some("core"));

        // Empty string clears each.
        let cleared = store
            .set_feature_attrs(
                "demo",
                &a.code,
                None,
                None,
                None,
                Some("".into()),
                Some("".into()),
                None,
                None,
            )
            .unwrap();
        assert!(cleared.assignee.is_none());
        assert!(cleared.team.is_none());
        let reloaded = store.load("demo").unwrap();
        let f = reloaded.feature(&a.code).unwrap();
        assert!(f.assignee.is_none());
        assert!(f.team.is_none());
    }

    #[test]
    fn feature_filter_by_owner() {
        let (store, _d) = temp_store();
        new_project(&store, "demo");
        let a = store.add_feature("demo", "A", "", "M", None).unwrap();
        let b = store.add_feature("demo", "B", "", "M", None).unwrap();
        let c = store.add_feature("demo", "C", "", "M", None).unwrap();
        store
            .set_feature_attrs(
                "demo",
                &a.code,
                None,
                None,
                None,
                Some("alice".into()),
                Some("core".into()),
                None,
                None,
            )
            .unwrap();
        store
            .set_feature_attrs(
                "demo",
                &b.code,
                None,
                None,
                None,
                Some("bob".into()),
                Some("core".into()),
                None,
                None,
            )
            .unwrap();
        store
            .set_feature_attrs(
                "demo",
                &c.code,
                None,
                None,
                None,
                Some("alice".into()),
                Some("infra".into()),
                None,
                None,
            )
            .unwrap();

        let project = store.load("demo").unwrap();
        // Filter by assignee.
        let by_alice: Vec<&str> = project
            .features
            .iter()
            .filter(|f| f.assignee.as_deref() == Some("alice"))
            .map(|f| f.code.as_str())
            .collect();
        assert_eq!(by_alice, vec![a.code.as_str(), c.code.as_str()]);
        // Filter by team.
        let by_core: Vec<&str> = project
            .features
            .iter()
            .filter(|f| f.team.as_deref() == Some("core"))
            .map(|f| f.code.as_str())
            .collect();
        assert_eq!(by_core, vec![a.code.as_str(), b.code.as_str()]);
    }

    // ---- FEAT-039: workflow terminal states + Mermaid I/O --------------------------------------

    #[test]
    fn mermaid_export_contains_start_transitions_and_terminal() {
        use crate::mermaid::to_state_diagram;
        let cfg = ProjectConfig::default_for("demo");
        let out = to_state_diagram(&cfg);
        // Start edge to the default state.
        assert!(out.contains("[*] --> Planned"), "missing start edge: {out}");
        // At least one declared transition.
        assert!(
            out.contains("Planned --> Scheduled"),
            "missing transition: {out}"
        );
        // Terminal state edges to the end pseudo-state (default has terminal "Completed").
        assert!(
            out.contains("Completed --> [*]"),
            "missing terminal edge: {out}"
        );
        // No-op states are annotated.
        assert!(out.contains("note right of"), "missing no-op note: {out}");
    }

    #[test]
    fn mermaid_export_aliases_non_plain_status_names() {
        use crate::mermaid::to_state_diagram;
        let mut cfg = ProjectConfig::default_for("demo");
        cfg.statuses = vec!["To Do".into(), "In Progress".into(), "Out-of-Scope".into()];
        cfg.transitions = Default::default();
        cfg.transitions
            .insert("To Do".into(), vec!["In Progress".into()]);
        cfg.default_state = "To Do".into();
        cfg.terminal_states = vec!["In Progress".into()];
        cfg.no_op_states = vec!["Out-of-Scope".into()];
        cfg.displayed_states = vec!["To Do".into(), "In Progress".into()];
        let out = to_state_diagram(&cfg);
        // Names with spaces/'-' are aliased; the edges reference the sanitized ids.
        assert!(
            out.contains("state \"To Do\" as To_Do"),
            "missing alias: {out}"
        );
        assert!(
            out.contains("state \"In Progress\" as In_Progress"),
            "{out}"
        );
        assert!(out.contains("[*] --> To_Do"), "{out}");
        assert!(out.contains("To_Do --> In_Progress"), "{out}");
        assert!(out.contains("In_Progress --> [*]"), "{out}");
    }

    #[test]
    fn mermaid_parse_known_diagram() {
        use crate::mermaid::{WorkflowDef, parse_state_diagram};
        let text = "stateDiagram-v2\n\
            state \"To Do\" as To_Do\n\
            [*] --> To_Do\n\
            To_Do --> Done : finish\n\
            Done --> [*]\n";
        let def = parse_state_diagram(text).unwrap();
        let mut transitions = std::collections::BTreeMap::new();
        transitions.insert("To Do".to_string(), vec!["Done".to_string()]);
        assert_eq!(
            def,
            WorkflowDef {
                statuses: vec!["To Do".into(), "Done".into()],
                transitions,
                default_state: Some("To Do".into()),
                terminal_states: vec!["Done".into()],
            }
        );
    }

    #[test]
    fn mermaid_round_trip_reproduces_workflow() {
        use crate::mermaid::{parse_state_diagram, to_state_diagram};
        let cfg = ProjectConfig::default_for("demo");
        let def = parse_state_diagram(&to_state_diagram(&cfg)).unwrap();
        assert_eq!(def.default_state.as_deref(), Some("Planned"));
        assert_eq!(def.terminal_states, vec!["Completed".to_string()]);
        // Transitions survive the round-trip.
        assert_eq!(def.transitions, cfg.transitions);
        // Every original status is recovered (order-independent).
        for s in &cfg.statuses {
            assert!(
                def.statuses.contains(s),
                "lost status {s}: {:?}",
                def.statuses
            );
        }
    }

    // ---- portfolio / program hierarchy (FEAT-030) -------------------------------------------

    /// Add a todo-list with `total` tasks to `feature`, mark `done` of them Completed.
    fn seed_tasks(store: &Store, project: &str, feature: &str, total: usize, done: usize) {
        let tl = store.add_todo_list(project, feature, "work", None).unwrap();
        for i in 0..total {
            let t = store
                .add_task(
                    project,
                    feature,
                    &tl.code,
                    &format!("t{i}"),
                    None,
                    &crate::store::TaskFields::default(),
                )
                .unwrap();
            if i < done {
                store
                    .set_task_state(project, feature, &tl.code, &t.key, TaskState::Completed)
                    .unwrap();
            }
        }
    }

    #[test]
    fn mermaid_rejects_composite_state_diagram() {
        use crate::mermaid::parse_state_diagram;
        let text = "stateDiagram-v2\n\
            [*] --> Active\n\
            state Active {\n\
            [*] --> Sub\n\
            }\n";
        assert!(matches!(
            parse_state_diagram(text).unwrap_err(),
            CoreError::InvalidMermaid(_)
        ));
    }

    #[test]
    fn terminal_states_make_feature_done_in_graph() {
        use crate::graph::is_terminal_status;
        let mut cfg = ProjectConfig::default_for("demo");
        // A custom, non-"Completed", non-no-op status flagged terminal is treated as done.
        cfg.statuses.push("Shipped".into());
        cfg.terminal_states = vec!["Shipped".into()];
        assert!(is_terminal_status(&cfg, "Shipped"));
        // Empty terminal_states falls back to the legacy heuristic (Completed / no-op only).
        let mut legacy = ProjectConfig::default_for("demo");
        legacy.terminal_states.clear();
        assert!(is_terminal_status(&legacy, "Completed"));
        assert!(is_terminal_status(&legacy, "Out-of-Scope"));
        assert!(!is_terminal_status(&legacy, "Planned"));
    }

    #[test]
    fn set_workflow_validates_and_persists_terminal_states() {
        let (store, _d) = temp_store();
        new_project(&store, "demo");
        // Unknown terminal status is rejected.
        assert!(matches!(
            store
                .set_workflow(
                    "demo",
                    vec!["Planned".into(), "Completed".into()],
                    Default::default(),
                    Some("Planned".into()),
                    Some(vec!["Planned".into()]),
                    None,
                    Some(vec!["Nope".into()]),
                )
                .unwrap_err(),
            CoreError::UnknownStatus(_)
        ));
        // A valid terminal status persists.
        let cfg = store
            .set_workflow(
                "demo",
                vec!["Planned".into(), "Completed".into()],
                Default::default(),
                Some("Planned".into()),
                Some(vec!["Planned".into()]),
                None,
                Some(vec!["Completed".into()]),
            )
            .unwrap();
        assert_eq!(cfg.terminal_states, vec!["Completed".to_string()]);
        assert_eq!(
            store.load("demo").unwrap().config.terminal_states,
            vec!["Completed".to_string()]
        );
    }

    /// FEAT-170 R-1: doctor says when a project's saved process has a newer version, when the
    /// project's workflow was edited after it was applied, and nothing when neither is true.
    #[test]
    fn doctor_reports_a_newer_or_edited_process() {
        use crate::dispatch::dispatch;
        let (store, _d) = temp_store();
        let drift_of = |p: &str| -> Vec<String> {
            crate::doctor::run_project(&store, p)
                .unwrap()
                .issues
                .into_iter()
                .map(|i| i.message)
                .filter(|m| {
                    m.starts_with("this project uses") || m.starts_with("this project's workflow")
                })
                .collect()
        };
        // Freshly applied, every built-in process and a saved one read as current.
        for (name, _) in crate::config::presets() {
            new_project(&store, name);
            dispatch(
                &store,
                "PUT",
                &format!("/projects/{name}/config/workflow"),
                Some(&serde_json::json!({ "preset": name })),
            )
            .unwrap();
            assert_eq!(drift_of(name), Vec::<String>::new(), "{name}");
        }
        new_project(&store, "demo");
        store
            .save_process("ours", crate::config::preset("pdca").unwrap(), None)
            .unwrap();
        dispatch(
            &store,
            "PUT",
            "/projects/demo/config/workflow",
            Some(&serde_json::json!({ "preset": "ours" })),
        )
        .unwrap();
        assert!(drift_of("demo").is_empty(), "{:?}", drift_of("demo"));

        // The saved process moves to v2: reported, and nothing changes on the project.
        let mut v2 = crate::config::preset("pdca").unwrap();
        v2.gates.get_mut("Act").unwrap().signoffs = vec!["release-review".into()];
        store.save_process("ours", v2, None).unwrap();
        let before = store.load("demo").unwrap().config.gates;
        let said = drift_of("demo");
        assert_eq!(said.len(), 1, "{said:?}");
        assert!(said[0].contains("v2 is saved now") && said[0].contains("process update"));
        assert_eq!(store.load("demo").unwrap().config.gates, before);

        // The project's workflow edited by hand: reported too.
        let mut gates = before.clone();
        gates.get_mut("Do").unwrap().signoffs = vec!["pairing".into()];
        store.set_gates("demo", gates).unwrap();
        let said = drift_of("demo");
        assert!(
            said.iter().any(|m| m.contains("was edited after")),
            "{said:?}"
        );

        // A project with no saved process has nothing to report.
        new_project(&store, "plain");
        assert!(drift_of("plain").is_empty());

        // The route says the same.
        let v: serde_json::Value =
            serde_json::from_str(&dispatch(&store, "GET", "/projects/demo/process", None).unwrap())
                .unwrap();
        assert_eq!(v["drift"]["newer"], 2);
        assert_eq!(v["drift"]["edited"], true);
    }

    /// FEAT-169 R-1: a process is kept where it was saved — the board's library or a personal
    /// folder — and its version goes up only when its content changed.
    #[test]
    fn save_keeps_the_process_where_chosen_and_versions_changes() {
        let (store, d) = temp_store();
        let personal = d.path.join("home").join(".kanbanr").join("processes");
        let pdca = crate::config::preset("pdca").unwrap();

        let v1 = store
            .save_process("ours", pdca.clone(), Some("Our PDCA".into()))
            .unwrap();
        assert_eq!(v1.version(), 1);
        assert!(store.processes_dir().join("ours.yaml").is_file());
        assert!(!personal.exists(), "a board save stays on the board");
        // Saved again unchanged: still v1, and the description is kept.
        let again = store.save_process("ours", pdca.clone(), None).unwrap();
        assert_eq!(again, v1);
        // Changed: v2.
        let mut changed = pdca.clone();
        changed.gates.get_mut("Act").unwrap().signoffs = vec!["release-review".into()];
        let v2 = store.save_process("ours", changed.clone(), None).unwrap();
        assert_eq!(v2.version(), 2);
        assert_eq!(v2.process.as_ref().unwrap().description, "Our PDCA");
        assert_ne!(v2.content_rev(), v1.content_rev());

        // The same in a personal folder, which the board never sees.
        let mine = crate::library::save(&personal, "mine", changed, None).unwrap();
        assert_eq!(mine.version(), 1);
        assert!(personal.join("mine.yaml").is_file());
        assert!(store.board_process("mine").unwrap().is_none());
        assert_eq!(
            crate::library::get(&personal, "mine").unwrap().unwrap(),
            mine
        );

        // Refused: a built-in name, a name that is not a file name, a process that does not check.
        assert!(store.save_process("pdca", pdca.clone(), None).is_err());
        assert!(store.save_process("../x", pdca.clone(), None).is_err());
        let mut bad = pdca;
        bad.default_state = "Nowhere".into();
        assert!(store.save_process("bad", bad, None).is_err());
        assert!(!store.processes_dir().join("bad.yaml").exists());
    }

    /// FEAT-169 R-2: a name is the board's process first, then the personal one, then the built-in
    /// one; and a built-in name can't be taken.
    #[test]
    fn a_name_resolves_board_then_personal_then_builtin() {
        use crate::config::Library;
        use crate::library::pick;
        let (store, _d) = temp_store();
        let mut board = crate::config::preset("pdca").unwrap();
        board.statuses.push("Board".into());
        let mut personal = crate::config::preset("pdca").unwrap();
        personal.statuses.push("Personal".into());

        let (f, l) = pick("ours", Some(board.clone()), Some(personal.clone())).unwrap();
        assert_eq!(
            (l, f.statuses.last().unwrap().as_str()),
            (Library::Board, "Board")
        );
        let (f, l) = pick("ours", None, Some(personal.clone())).unwrap();
        assert_eq!(
            (l, f.statuses.last().unwrap().as_str()),
            (Library::Personal, "Personal")
        );
        assert_eq!(pick("togaf", None, None).unwrap().1, Library::Builtin);
        assert!(pick("nothing", None, None).is_none());

        // The board's own resolver: its library, then built-in, with the names it has on refusal.
        store
            .save_process("ours", crate::config::preset("pdca").unwrap(), None)
            .unwrap();
        assert_eq!(store.resolve_process("ours").unwrap().1, Library::Board);
        assert_eq!(store.resolve_process("scrum").unwrap().1, Library::Builtin);
        let err = store.resolve_process("nothing").unwrap_err().to_string();
        assert!(err.contains("ours") && err.contains("scrum"), "{err}");
        assert!(crate::config::check_process_name("scrum").is_err());
    }

    /// FEAT-169 R-4: applying a named process records which one, from where, at which version and
    /// rev; a workflow from a file or flags clears it; and an older reader keeps the record.
    #[test]
    fn applying_a_named_process_records_where_it_came_from() {
        use crate::config::Library;
        use crate::dispatch::dispatch;
        let (store, _d) = temp_store();
        new_project(&store, "demo");
        let saved = store
            .save_process("ours", crate::config::preset("pdca").unwrap(), None)
            .unwrap();
        dispatch(
            &store,
            "PUT",
            "/projects/demo/config/workflow",
            Some(&serde_json::json!({ "preset": "ours" })),
        )
        .unwrap();
        let src = store.load("demo").unwrap().config.process.unwrap();
        assert_eq!(
            (src.name.as_str(), src.library, src.version),
            ("ours", Library::Board, 1)
        );
        assert_eq!(src.rev, saved.content_rev());
        // A built-in name records the built-in library, version 0.
        dispatch(
            &store,
            "PUT",
            "/projects/demo/config/workflow",
            Some(&serde_json::json!({ "preset": "togaf" })),
        )
        .unwrap();
        let src = store.load("demo").unwrap().config.process.unwrap();
        assert_eq!((src.library, src.version), (Library::Builtin, 0));
        // At creation too.
        dispatch(
            &store,
            "POST",
            "/projects",
            Some(&serde_json::json!({ "name": "other", "workflow": "ours" })),
        )
        .unwrap();
        assert_eq!(
            store.load("other").unwrap().config.process.unwrap().library,
            Library::Board
        );
        // A workflow from flags comes from no saved process.
        let pdca = crate::config::preset("pdca").unwrap();
        dispatch(
            &store,
            "PUT",
            "/projects/other/config/workflow",
            Some(&serde_json::json!({
                "statuses": pdca.statuses, "transitions": pdca.transitions,
                "default_state": pdca.default_state, "no_op_states": pdca.no_op_states,
            })),
        )
        .unwrap();
        assert!(store.load("other").unwrap().config.process.is_none());

        // An older reader: it does not know `process`, keeps it as an unknown key, and writes it
        // back unchanged (FEAT-151's mechanism, which this record relies on instead of a bump).
        #[derive(serde::Serialize, serde::Deserialize)]
        struct OlderConfig {
            statuses: Vec<String>,
            #[serde(flatten)]
            extra: crate::models::Extra,
        }
        let path = store.project_dir("demo").join("config.yaml");
        let text = std::fs::read_to_string(&path).unwrap();
        let older: OlderConfig = crate::yaml::from_str(&text).unwrap();
        let rewritten = crate::yaml::to_string(&older).unwrap();
        let back: crate::config::ProjectConfig = crate::yaml::from_str(&rewritten).unwrap();
        assert_eq!(
            back.process,
            store.load("demo").unwrap().config.process,
            "the record survives an older kanbanr's write"
        );
    }

    /// FEAT-168 R-2: a file `process check` passes is one the store accepts, and every file the
    /// store refuses, `process check` refuses with the same first problem — one validator.
    #[test]
    fn one_validator_refuses_what_the_store_refused() {
        use crate::config::{Gate, WorkflowFile};
        let (store, _d) = temp_store();
        new_project(&store, "demo");
        let before = crate::yaml::to_string(&store.load("demo").unwrap().config).unwrap();
        let good: WorkflowFile = crate::config::preset("pdca").unwrap();
        assert!(good.problems().is_empty(), "{:?}", good.problems());
        let mut bad = Vec::new();
        let mut f = good.clone();
        f.statuses.clear();
        bad.push(f);
        let mut f = good.clone();
        f.transitions.insert("Plan".into(), vec!["Nowhere".into()]);
        bad.push(f);
        let mut f = good.clone();
        f.default_state = "Nowhere".into();
        bad.push(f);
        let mut f = good.clone();
        f.displayed_states.push("No Action".into());
        bad.push(f);
        let mut f = good.clone();
        f.terminal_states = vec!["Nowhere".into()];
        bad.push(f);
        let mut f = good.clone();
        f.gates.insert("Nowhere".into(), Gate::default());
        bad.push(f);
        let mut f = good.clone();
        f.gates.get_mut("Do").unwrap().signoffs.push(" ".into());
        bad.push(f);
        let mut f = good.clone();
        f.gates
            .get_mut("Do")
            .unwrap()
            .requires
            .push(crate::readiness::Condition::Zachman {
                zachman: vec!["colour".into()],
            });
        bad.push(f);
        for file in bad {
            let checked = file.problems();
            let stored = store
                .set_workflow_with_gates(
                    "demo",
                    file.statuses.clone(),
                    file.transitions.clone(),
                    Some(file.default_state.clone()),
                    Some(file.displayed_states.clone()),
                    Some(file.no_op_states.clone()),
                    Some(file.terminal_states.clone()),
                    Some(file.gates.clone()),
                )
                .unwrap_err();
            assert_eq!(
                checked.first().map(|e| e.to_string()),
                Some(stored.to_string()),
                "{file:?}"
            );
        }
        let after = crate::yaml::to_string(&store.load("demo").unwrap().config).unwrap();
        assert_eq!(after, before, "nothing was saved");
    }

    #[test]
    fn dispatch_workflow_mermaid_export_route() {
        use crate::dispatch::dispatch;
        let (store, _d) = temp_store();
        new_project(&store, "demo");
        let out = dispatch(
            &store,
            "GET",
            "/projects/demo/workflow?format=mermaid",
            None,
        )
        .unwrap();
        assert!(out.starts_with("stateDiagram-v2"));
        assert!(out.contains("[*] --> Planned") && out.contains("Completed --> [*]"));
        // Unknown project still 404s.
        assert!(matches!(
            dispatch(
                &store,
                "GET",
                "/projects/ghost/workflow?format=mermaid",
                None
            )
            .unwrap_err(),
            CoreError::ProjectNotFound(_)
        ));
    }

    #[test]
    fn portfolio_absent_workspace_is_default_program() {
        let (store, _d) = temp_store();
        new_project(&store, "alpha");
        new_project(&store, "beta");
        let view = crate::portfolio::view(&store).unwrap();
        assert_eq!(view.programs.len(), 1);
        let prog = &view.programs[0];
        assert!(prog.implicit);
        assert_eq!(prog.id, crate::portfolio::DEFAULT_PROGRAM_ID);
        assert_eq!(prog.projects, vec!["alpha", "beta"]);
    }

    #[test]
    fn portfolio_rollups_compute_percentages() {
        let (store, _d) = temp_store();
        new_project(&store, "alpha");
        new_project(&store, "beta");
        // alpha: one feature, 4 tasks, 2 done => 50%.
        let fa = store.add_feature("alpha", "A", "", "M", None).unwrap();
        seed_tasks(&store, "alpha", &fa.code, 4, 2);
        // beta: one feature, 2 tasks, 2 done => 100%.
        let fb = store.add_feature("beta", "B", "", "M", None).unwrap();
        seed_tasks(&store, "beta", &fb.code, 2, 2);

        // Two programs, one project each.
        crate::portfolio::add_program(&store, "p1", None, None, vec!["alpha".into()]).unwrap();
        crate::portfolio::add_program(&store, "p2", None, None, vec!["beta".into()]).unwrap();

        let report = crate::portfolio::rollups(&store).unwrap();
        assert_eq!(report.programs.len(), 2);
        let p1 = report.programs.iter().find(|p| p.id == "p1").unwrap();
        assert_eq!(p1.counts.percent, 50);
        assert_eq!(p1.projects[0].id, "alpha");
        assert_eq!(p1.projects[0].milestones[0].counts.percent, 50);
        let p2 = report.programs.iter().find(|p| p.id == "p2").unwrap();
        assert_eq!(p2.counts.percent, 100);
        // Percentage is mean per-feature completion: alpha A = 2/4 = 0.5, beta B = 2/2 = 1.0, so
        // the portfolio is (0.5 + 1.0)/2 = 75%. Task totals (4/6) are retained for display.
        assert_eq!(report.counts.tasks_done, 4);
        assert_eq!(report.counts.tasks_total, 6);
        assert_eq!(report.counts.percent, 75);
    }

    #[test]
    fn rollups_count_terminal_features_with_no_tasks_as_done() {
        // Regression: features completed by a STATUS move (no checklist tasks — the common case)
        // must roll up as 100%, not 0%. (A whole milestone of Completed, taskless features was
        // reading 0% because the percentage used to be task-ratio only.)
        let (store, _d) = temp_store();
        new_project(&store, "demo"); // default workflow Planned -> Scheduled -> Completed
        for title in ["A", "B"] {
            let f = store.add_feature("demo", title, "", "M", None).unwrap();
            store.move_feature("demo", &f.code, "Scheduled").unwrap();
            store.move_feature("demo", &f.code, "Completed").unwrap();
        }
        let report = crate::portfolio::rollups(&store).unwrap();
        let ms = &report.programs[0].projects[0].milestones[0];
        assert_eq!(ms.counts.tasks_total, 0, "these features track no tasks");
        assert_eq!(
            ms.counts.percent, 100,
            "terminal-by-status features must count as done"
        );
        assert_eq!(report.counts.percent, 100, "portfolio rolls up to 100%");
    }

    /// FEAT-097: the cross-project board showed `Deferred` FEAT-074 as "Not started", although its
    /// own project board hides Deferred. A view across boards must show what the boards show.
    #[test]
    fn the_cross_project_board_shows_only_what_each_board_shows() {
        let (store, _d) = temp_store();
        new_project(&store, "demo");
        let shown = store
            .add_feature("demo", "On the board", "", "M", None)
            .unwrap();
        let parked = store.add_feature("demo", "Parked", "", "M", None).unwrap();
        let dropped = store.add_feature("demo", "Dropped", "", "M", None).unwrap();

        let mut config = store.load("demo").unwrap().config;
        for s in ["Deferred", "Out-of-Scope"] {
            if !config.statuses.iter().any(|x| x == s) {
                config.statuses.push(s.into());
            }
        }
        config.displayed_states = vec!["Planned".into(), "Scheduled".into(), "Completed".into()];
        config.no_op_states = vec!["Out-of-Scope".into()];
        config
            .transitions
            .entry("Planned".into())
            .or_default()
            .extend(["Deferred".into(), "Out-of-Scope".into()]);
        store.save_config("demo", &config).unwrap();
        store
            .move_feature("demo", &parked.code, "Deferred")
            .unwrap();
        store
            .move_feature("demo", &dropped.code, "Out-of-Scope")
            .unwrap();

        let board = crate::portfolio::cross_project_board(&store).unwrap();
        let codes: Vec<&str> = board
            .lanes
            .iter()
            .flat_map(|l| l.cards.iter().map(|c| c.code.as_str()))
            .collect();
        assert!(
            codes.contains(&shown.code.as_str()),
            "a displayed item stays: {codes:?}"
        );
        assert!(
            !codes.contains(&parked.code.as_str()),
            "Deferred is off its own board, so it is off this one — not 'Not started': {codes:?}"
        );
        assert!(
            !codes.contains(&dropped.code.as_str()),
            "a dismissed item is not 'Done' — it was never delivered: {codes:?}"
        );
    }

    #[test]
    fn cross_project_board_groups_by_disposition() {
        use crate::portfolio::Disposition;
        let (store, _d) = temp_store();
        new_project(&store, "alpha");
        new_project(&store, "beta");

        // alpha: not-started (no tasks) and in-progress (has tasks, not all done).
        let ns = store.add_feature("alpha", "NS", "", "M", None).unwrap();
        let ip = store.add_feature("alpha", "IP", "", "M", None).unwrap();
        seed_tasks(&store, "alpha", &ip.code, 3, 1);
        // beta: a done feature (moved to Completed).
        let dn = store.add_feature("beta", "DN", "", "M", None).unwrap();
        store.move_feature("beta", &dn.code, "Scheduled").unwrap();
        store.move_feature("beta", &dn.code, "Completed").unwrap();

        crate::portfolio::add_program(
            &store,
            "all",
            None,
            None,
            vec!["alpha".into(), "beta".into()],
        )
        .unwrap();

        let board = crate::portfolio::cross_project_board(&store).unwrap();
        let lane = |d: Disposition| {
            board
                .lanes
                .iter()
                .find(|l| l.disposition == d)
                .unwrap()
                .cards
                .clone()
        };
        let not_started = lane(Disposition::NotStarted);
        assert_eq!(not_started.len(), 1);
        assert_eq!(not_started[0].code, ns.code);
        let in_progress = lane(Disposition::InProgress);
        assert_eq!(in_progress.len(), 1);
        assert_eq!(in_progress[0].code, ip.code);
        let done = lane(Disposition::Done);
        assert_eq!(done.len(), 1);
        assert_eq!(done[0].code, dn.code);

        let totals = crate::portfolio::lane_totals(&board);
        assert_eq!(totals.get("done"), Some(&1));
        assert_eq!(totals.get("in-progress"), Some(&1));
        assert_eq!(totals.get("not-started"), Some(&1));
    }

    // ---- query: rich filters + full-text + cross-project (FEAT-032) -------------------------

    #[test]
    fn query_filters_by_attributes_and_labels() {
        use crate::query::{Query, run};
        let (store, _d) = temp_store();
        new_project(&store, "demo");
        let a = store.add_feature("demo", "Login", "", "M", None).unwrap(); // FEAT-001
        let b = store.add_feature("demo", "Signup", "", "M", None).unwrap(); // FEAT-002
        let c = store.add_feature("demo", "Reset", "", "M", None).unwrap(); // FEAT-003
        store
            .set_feature_attrs(
                "demo",
                &a.code,
                Some("bug".into()),
                Some("high".into()),
                Some("2026-07-01".into()),
                Some("alice".into()),
                Some("core".into()),
                Some(vec!["auth".into(), "infra".into()]),
                None,
            )
            .unwrap();
        store
            .set_feature_attrs(
                "demo",
                &b.code,
                Some("feature".into()),
                None,
                Some("2026-09-01".into()),
                Some("bob".into()),
                Some("core".into()),
                Some(vec!["auth".into()]),
                None,
            )
            .unwrap();
        store
            .set_feature_attrs(
                "demo",
                &c.code,
                None,
                None,
                None,
                Some("alice".into()),
                None,
                Some(vec!["ui".into()]),
                None,
            )
            .unwrap();

        let ids = |hits: Vec<crate::query::QueryHit>| -> Vec<String> {
            hits.into_iter().map(|h| h.code).collect()
        };

        // assignee filter
        let by_alice = run(
            &store,
            &Query {
                project: Some("demo".into()),
                assignee: Some("alice".into()),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(ids(by_alice), vec!["FEAT-001", "FEAT-003"]);

        // team filter
        let by_core = run(
            &store,
            &Query {
                project: Some("demo".into()),
                team: Some("core".into()),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(ids(by_core), vec!["FEAT-001", "FEAT-002"]);

        // label any-of: "auth" matches A and B
        let by_label = run(
            &store,
            &Query {
                project: Some("demo".into()),
                labels: vec!["auth".into()],
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(ids(by_label), vec!["FEAT-001", "FEAT-002"]);

        // kind + priority combine (AND)
        let bug_high = run(
            &store,
            &Query {
                project: Some("demo".into()),
                kind: Some("bug".into()),
                priority: Some("high".into()),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(ids(bug_high), vec!["FEAT-001"]);

        // due range (string compare): on/before 2026-08-01 -> only A (Sep is after; C has no due)
        let due = run(
            &store,
            &Query {
                project: Some("demo".into()),
                due_before: Some("2026-08-01".into()),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(ids(due), vec!["FEAT-001"]);
    }

    #[test]
    fn query_dep_state_and_full_text() {
        use crate::query::{MatchField, Query, run};
        let (store, _d) = temp_store();
        new_project(&store, "demo");
        let a = store
            .add_feature("demo", "Auth core", "secret handshake protocol", "M", None)
            .unwrap(); // FEAT-001
        let b = store
            .add_feature("demo", "UI", "buttons", "M", None)
            .unwrap(); // FEAT-002, deps on A
        store
            .set_feature_attrs(
                "demo",
                &b.code,
                None,
                None,
                None,
                None,
                None,
                None,
                Some(vec![a.code.clone()]),
            )
            .unwrap();

        // dep-state: A is ready (no deps), B is blocked (A is not terminal).
        let ready = run(
            &store,
            &Query {
                project: Some("demo".into()),
                ready: true,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(
            ready.iter().map(|h| h.code.clone()).collect::<Vec<_>>(),
            vec!["FEAT-001"]
        );
        let blocked = run(
            &store,
            &Query {
                project: Some("demo".into()),
                blocked: true,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(
            blocked.iter().map(|h| h.code.clone()).collect::<Vec<_>>(),
            vec!["FEAT-002"]
        );

        // text over title only: "auth" matches A's title.
        let title_hit = run(
            &store,
            &Query {
                project: Some("demo".into()),
                text: Some("auth".into()),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(title_hit.len(), 1);
        assert_eq!(title_hit[0].code, "FEAT-001");
        assert_eq!(title_hit[0].matched, vec![MatchField::Title]);

        // Without --full-text, a spec-only term does NOT match.
        let no_ft = run(
            &store,
            &Query {
                project: Some("demo".into()),
                text: Some("handshake".into()),
                ..Default::default()
            },
        )
        .unwrap();
        assert!(no_ft.is_empty());

        // With full_text, the spec body is searched.
        let ft = run(
            &store,
            &Query {
                project: Some("demo".into()),
                text: Some("handshake".into()),
                full_text: true,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(ft.len(), 1);
        assert_eq!(ft[0].code, "FEAT-001");
        assert_eq!(ft[0].matched, vec![MatchField::Spec]);
    }

    #[test]
    fn query_spans_projects_and_dispatch_route() {
        use crate::dispatch::dispatch;
        use crate::query::{Query, run};
        let (store, _d) = temp_store();
        new_project(&store, "alpha");
        new_project(&store, "beta");
        store.add_feature("alpha", "A", "", "M", None).unwrap(); // alpha:FEAT-001
        let bf = store.add_feature("beta", "B login", "", "M", None).unwrap(); // beta:FEAT-001
        store
            .set_feature_attrs(
                "beta",
                &bf.code,
                None,
                None,
                None,
                Some("alice".into()),
                None,
                None,
                None,
            )
            .unwrap();

        // Cross-project (project: None) spans both, ordered by qualified id.
        let all = run(&store, &Query::default()).unwrap();
        assert_eq!(
            all.iter().map(|h| h.id.clone()).collect::<Vec<_>>(),
            vec!["alpha:FEAT-001", "beta:FEAT-001"]
        );

        // Cross-project assignee filter reaches into beta only.
        let alice = run(
            &store,
            &Query {
                assignee: Some("alice".into()),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(
            alice.iter().map(|h| h.id.clone()).collect::<Vec<_>>(),
            vec!["beta:FEAT-001"]
        );

        // Portfolio-wide dispatch route returns JSON hits.
        let portfolio = dispatch(&store, "GET", "/query", None).unwrap();
        assert!(portfolio.contains("alpha:FEAT-001") && portfolio.contains("beta:FEAT-001"));
        // Per-project route + filter (text on title) via the query string.
        let scoped = dispatch(&store, "GET", "/projects/beta/query?text=login", None).unwrap();
        assert!(scoped.contains("beta:FEAT-001") && !scoped.contains("alpha"));
        // Unknown project 404s.
        assert!(matches!(
            dispatch(&store, "GET", "/projects/ghost/query", None).unwrap_err(),
            CoreError::ProjectNotFound(_)
        ));
    }

    // ---- scheduling: critical path + Gantt (FEAT-035) ------------------------------------------

    #[test]
    fn critical_path_and_schedule_offsets() {
        use crate::graph::{DependencyView, qualify};
        let (store, _d) = temp_store();
        new_project(&store, "demo");
        // Chain A -> B -> C with estimates 2, 3, 1.
        let a = store.add_feature("demo", "A", "", "M", None).unwrap();
        let b = store.add_feature("demo", "B", "", "M", None).unwrap();
        let c = store.add_feature("demo", "C", "", "M", None).unwrap();
        store
            .set_feature_attrs(
                "demo",
                &b.code,
                None,
                None,
                None,
                None,
                None,
                None,
                Some(vec![a.code.clone()]),
            )
            .unwrap();
        store
            .set_feature_attrs(
                "demo",
                &c.code,
                None,
                None,
                None,
                None,
                None,
                None,
                Some(vec![b.code.clone()]),
            )
            .unwrap();
        store
            .set_feature_schedule("demo", &a.code, None, Some(2.0))
            .unwrap();
        store
            .set_feature_schedule("demo", &b.code, None, Some(3.0))
            .unwrap();
        store
            .set_feature_schedule("demo", &c.code, None, Some(1.0))
            .unwrap();
        // The estimate persists/reloads.
        assert_eq!(
            store
                .load("demo")
                .unwrap()
                .feature(&a.code)
                .unwrap()
                .estimate_days,
            Some(2.0)
        );

        let view = DependencyView::build(&store, None).unwrap();
        let sched = view.schedule(Some("demo"));
        let qa = qualify("demo", &a.code);
        let qb = qualify("demo", &b.code);
        let qc = qualify("demo", &c.code);
        // Offsets: A [0,2], B [2,5], C [5,6]; makespan 6; critical path A->B->C.
        assert_eq!(sched.tasks[&qa].start, 0.0);
        assert_eq!(sched.tasks[&qa].finish, 2.0);
        assert_eq!(sched.tasks[&qb].start, 2.0);
        assert_eq!(sched.tasks[&qb].finish, 5.0);
        assert_eq!(sched.tasks[&qc].start, 5.0);
        assert_eq!(sched.tasks[&qc].finish, 6.0);
        assert_eq!(sched.makespan, 6.0);
        assert_eq!(
            view.critical_path(Some("demo")),
            vec![qa.clone(), qb.clone(), qc.clone()]
        );
        assert!(sched.is_critical(&qb));
    }

    #[test]
    fn gantt_has_sections_sequencing_and_crit_marker() {
        use crate::gantt::project_gantt;
        let (store, _d) = temp_store();
        new_project(&store, "demo");
        let a = store.add_feature("demo", "A", "", "M", None).unwrap();
        let b = store.add_feature("demo", "B", "", "M", None).unwrap();
        store
            .set_feature_attrs(
                "demo",
                &b.code,
                None,
                None,
                None,
                None,
                None,
                None,
                Some(vec![a.code.clone()]),
            )
            .unwrap();
        // A has an explicit start date; B is sequenced after A.
        store
            .set_feature_schedule("demo", &a.code, Some("2026-07-01".into()), Some(2.0))
            .unwrap();

        let out = project_gantt(&store, "demo").unwrap();
        assert!(out.starts_with("gantt"), "missing gantt header: {out}");
        assert!(
            out.contains("section M"),
            "missing milestone section: {out}"
        );
        // A is dated; B is sequenced with `after`.
        assert!(out.contains("2026-07-01"), "missing A date: {out}");
        assert!(
            out.contains("after"),
            "missing dependency sequencing: {out}"
        );
        // The critical path (A->B) is marked `crit`.
        assert!(out.contains("crit"), "missing crit marker: {out}");
        // Regression: task labels must NOT contain a raw qualified `proj:code` colon — Mermaid gantt
        // splits a task line on the first ':', so a colon in the label corrupts every task. Labels
        // render as `demo/FEAT-001` instead. Each task line's text before " :" must be colon-free.
        for line in out.lines().filter(|l| l.contains(" :")) {
            let title = line.split(" :").next().unwrap_or("");
            assert!(
                !title.contains(':'),
                "task label has a colon (breaks gantt): {line}"
            );
        }
        assert!(
            out.contains("demo/FEAT-001"),
            "label should be slash-qualified: {out}"
        );
    }

    #[test]
    fn gantt_dateless_root_gets_a_concrete_start() {
        use crate::gantt::project_gantt;
        let (store, _d) = temp_store();
        new_project(&store, "demo");
        // A root feature with no dependencies and no explicit start must still get a concrete
        // YYYY-MM-DD start — a bare `id, duration` makes Mermaid read the id as the date and throw
        // "Invalid date". With no planned schedule it anchors to the feature's real created_at date.
        let f = store.add_feature("demo", "Root", "", "M", None).unwrap(); // FEAT-001
        let out = project_gantt(&store, "demo").unwrap();
        let line = out
            .lines()
            .find(|l| l.contains("demo/FEAT-001"))
            .expect("root task line");
        let day = &f.created_at[..10]; // YYYY-MM-DD
        assert!(
            line.contains(day),
            "dateless root must anchor to its created_at date {day}: {line}"
        );
    }

    #[test]
    fn portfolio_gantt_spans_projects() {
        use crate::gantt::portfolio_gantt;
        let (store, _d) = temp_store();
        new_project(&store, "alpha");
        new_project(&store, "beta");
        store.add_feature("alpha", "A", "", "M", None).unwrap();
        store.add_feature("beta", "B", "", "M", None).unwrap();

        let out = portfolio_gantt(&store).unwrap();
        assert!(out.starts_with("gantt"));
        assert!(
            out.contains("section alpha") && out.contains("section beta"),
            "{out}"
        );
        assert!(
            out.contains("alpha_FEAT_001") && out.contains("beta_FEAT_001"),
            "{out}"
        );
    }

    #[test]
    fn dispatch_gantt_and_critical_path_routes() {
        use crate::dispatch::dispatch;
        let (store, _d) = temp_store();
        new_project(&store, "demo");
        let a = store.add_feature("demo", "A", "", "M", None).unwrap();
        let b = store.add_feature("demo", "B", "", "M", None).unwrap();
        store
            .set_feature_attrs(
                "demo",
                &b.code,
                None,
                None,
                None,
                None,
                None,
                None,
                Some(vec![a.code.clone()]),
            )
            .unwrap();

        let gantt = dispatch(&store, "GET", "/projects/demo/gantt", None).unwrap();
        assert!(gantt.starts_with("gantt") && gantt.contains("section"));
        let cp = dispatch(&store, "GET", "/projects/demo/critical-path", None).unwrap();
        assert!(cp.contains("critical_path") && cp.contains("demo:FEAT-001"));
        // Portfolio-wide routes.
        assert!(
            dispatch(&store, "GET", "/gantt", None)
                .unwrap()
                .starts_with("gantt")
        );
        assert!(
            dispatch(&store, "GET", "/critical-path", None)
                .unwrap()
                .contains("critical_path")
        );
        // Unknown project 404s.
        assert!(matches!(
            dispatch(&store, "GET", "/projects/ghost/gantt", None).unwrap_err(),
            CoreError::ProjectNotFound(_)
        ));
    }

    #[test]
    fn feature_schedule_set_and_clear() {
        let (store, _d) = temp_store();
        new_project(&store, "demo");
        let a = store.add_feature("demo", "A", "", "M", None).unwrap();
        let set = store
            .set_feature_schedule("demo", &a.code, Some("2026-07-01".into()), Some(3.0))
            .unwrap();
        assert_eq!(set.start.as_deref(), Some("2026-07-01"));
        assert_eq!(set.estimate_days, Some(3.0));
        // Empty start clears; estimate <= 0 clears.
        let cleared = store
            .set_feature_schedule("demo", &a.code, Some("".into()), Some(0.0))
            .unwrap();
        assert!(cleared.start.is_none());
        assert!(cleared.estimate_days.is_none());
    }

    /// FEAT-177 task 1: the responses that were assembled with `json!` are named types now, and
    /// what they put on the wire is byte for byte what they did before. The expected bodies were
    /// captured from the `json!` code this replaced, on this fixture; dates are masked.
    fn typed_response_fixture() -> (Store, tempdir::TempDirLike) {
        use serde_json::json;
        let (store, d) = temp_store();
        new_project(&store, "demo");
        adopt_charter(&store, "demo");
        for (path, body) in [
            ("/projects/demo/config/workflow", json!({"preset": "togaf"})),
            ("/projects/demo/config/cadence", json!({"releases": true})),
        ] {
            crate::dispatch::dispatch(&store, "PUT", path, Some(&body)).unwrap();
        }
        crate::releases::add(&store, "demo", "1.0", "", "").unwrap();
        let add = |title: &str| {
            let f = store.add_feature("demo", title, "", "M", None).unwrap();
            store
                .set_feature_definition("demo", &f.code, Some(full_definition(title)))
                .unwrap();
            f.code
        };
        // Missing: defined, never approved, not started.
        add("Unagreed");
        // Lapsed: approved, then its definition moved on.
        let lapsed = add("Moved on");
        store.approve_feature("demo", &lapsed, "Ada L").unwrap();
        let mut def = full_definition("Moved on, and then some");
        def.statement.push('!');
        store
            .set_feature_definition("demo", &lapsed, Some(def))
            .unwrap();
        // At Migration with its test green: the release sign-off and the release question are due.
        let ready = add("Ready to ship");
        store.approve_feature("demo", &ready, "Ada L").unwrap();
        for stage in [
            "Business Arch",
            "System Design",
            "Implementation",
            "Migration",
        ] {
            store.move_feature("demo", &ready, stage).unwrap();
        }
        store
            .set_test_state(
                "demo",
                &ready,
                "R-1",
                "core::does_the_thing",
                crate::models::TestState::Green,
                None,
            )
            .unwrap();
        (store, d)
    }

    /// Dates and times change from run to run; everything else in these bodies does not.
    fn mask_dates(body: &str) -> String {
        let chars: Vec<char> = body.chars().collect();
        let mut out = String::new();
        let mut i = 0;
        while i < chars.len() {
            let looks_like_date = i + 10 <= chars.len()
                && chars[i..i + 10].iter().enumerate().all(|(k, c)| match k {
                    4 | 7 => *c == '-',
                    _ => c.is_ascii_digit(),
                });
            if looks_like_date {
                out.push_str("<date>");
                i += 10;
                while i < chars.len() && chars[i] != '"' {
                    i += 1;
                }
            } else {
                out.push(chars[i]);
                i += 1;
            }
        }
        out
    }

    #[test]
    fn typed_responses_put_the_same_bytes_on_the_wire() {
        let (store, _d) = typed_response_fixture();
        let expected = include_str!("testdata/typed_responses.txt");
        let mut checked = 0;
        for block in expected.split("\n\n") {
            let (path, want) = block.trim().split_once('\n').unwrap();
            let body = mask_dates(&crate::dispatch::dispatch(&store, "GET", path, None).unwrap());
            if path == "/processes" {
                // Only the row this board uses: the built-in descriptions are not this test's.
                assert!(body.contains(want), "{path}:\n{body}\nhas no\n{want}");
            } else {
                assert_eq!(body, want, "{path}");
            }
            checked += 1;
        }
        assert_eq!(checked, 6);
    }

    // ---- FEAT-197: architecture coverage rules -------------------------------------------------

    fn coverage_rules(yaml: &str) -> Vec<crate::coverage::CoverageRule> {
        crate::coverage::parse_rules(yaml).unwrap()
    }

    fn adopt_coverage_charter(store: &Store) {
        crate::charter::save(
            store,
            "demo",
            &crate::Charter {
                purpose: "Keep the views whole".into(),
                adopted_at: "2000-01-01T00:00:00Z".into(),
                ..Default::default()
            },
        )
        .unwrap();
    }

    fn approved(store: &Store, title: &str) -> String {
        let f = store.add_feature("demo", title, "", "M", None).unwrap();
        store
            .set_feature_definition(
                "demo",
                &f.code,
                Some(crate::models::FeatureDefinition {
                    statement: format!("{title} for someone so that something"),
                    affects_docs: vec!["architecture/data.md".into()],
                    ..Default::default()
                }),
            )
            .unwrap();
        store.approve_feature("demo", &f.code, "Ada L").unwrap();
        f.code
    }

    /// FEAT-197 R-11: an item entering a stage whose gate (or the gate of a role it holds) names
    /// default docs lists them afterwards, once each, beside its own, and its approval stays
    /// current; an item with no definition is moved and warned that they were not recorded.
    #[test]
    fn default_affects_docs_on_entry() {
        let (store, _d) = temp_store();
        new_project(&store, "demo");
        let mut gates = std::collections::BTreeMap::new();
        gates.insert(
            "Scheduled".to_string(),
            crate::config::Gate {
                roles: vec!["build".into()],
                affects_docs: vec!["architecture/zachman".into()],
                ..Default::default()
            },
        );
        gates.insert(
            "@build".to_string(),
            crate::config::Gate {
                affects_docs: vec!["architecture/catalog.md".into(), "architecture/data".into()],
                ..Default::default()
            },
        );
        store.set_gates("demo", gates).unwrap();
        let code = approved(&store, "Views");
        let (moved, warnings) = store
            .move_feature_gated("demo", &code, "Scheduled", None)
            .unwrap();
        let def = moved.definition.as_ref().unwrap();
        assert_eq!(
            def.affects_docs,
            vec![
                "architecture/data.md",
                "architecture/zachman.md",
                "architecture/catalog.md"
            ]
        );
        assert_eq!(
            def.approval_state(),
            crate::models::ApprovalState::Current,
            "naming docs does not reopen the agreement"
        );
        assert!(warnings.is_empty(), "{warnings:?}");
        let stored = store.load("demo").unwrap();
        assert_eq!(
            stored
                .feature(&code)
                .unwrap()
                .definition
                .as_ref()
                .unwrap()
                .affects_docs,
            def.affects_docs,
            "written to the board"
        );
        // Moving back and in again adds nothing twice.
        store.move_feature("demo", &code, "Planned").unwrap();
        let (again, _) = store
            .move_feature_gated("demo", &code, "Scheduled", None)
            .unwrap();
        assert_eq!(again.definition.unwrap().affects_docs.len(), 3);

        // No definition: moved, and said.
        let bare = store.add_feature("demo", "Bare", "", "M", None).unwrap();
        let (moved, warnings) = store
            .move_feature_gated("demo", &bare.code, "Scheduled", None)
            .unwrap();
        assert_eq!(moved.status, "Scheduled");
        assert!(moved.definition.is_none());
        // The gate's own warning comes after the one about having no charter (DEF-004).
        let warning = warnings
            .iter()
            .find(|g| g.check == crate::readiness::Check::DocsUpdated)
            .expect("the default docs are said");
        assert_eq!(
            warning.message,
            format!(
                "{} has no definition: the stage's default docs (architecture/zachman.md, \
                 architecture/catalog.md, architecture/data.md) are not recorded",
                bare.code
            )
        );
    }

    /// FEAT-197 R-8: a gate requiring `docs_cover` refuses a move into its stage while the item
    /// fails a rule judged at that stage — naming the rule — and lets it through once the view doc
    /// links the item, or with an override, which is recorded.
    #[test]
    fn docs_cover_blocks_move_until_covered() {
        let (store, _d) = temp_store();
        new_project(&store, "demo");
        adopt_coverage_charter(&store);
        store
            .write_doc("demo", "architecture/zachman.md", "# Zachman\n")
            .unwrap();
        store
            .set_coverage(
                "demo",
                coverage_rules(
                    "- id: zachman\n  from: Scheduled\n  referenced_from: architecture/zachman.md\n",
                ),
            )
            .unwrap();
        let mut gates = std::collections::BTreeMap::new();
        gates.insert(
            "Scheduled".to_string(),
            crate::config::Gate {
                requires: vec![crate::readiness::Condition::DocsCover {
                    docs_cover: vec!["zachman".into()],
                }],
                ..Default::default()
            },
        );
        store.set_gates("demo", gates).unwrap();
        let code = approved(&store, "Matrix");
        let err = store
            .move_feature_gated("demo", &code, "Scheduled", None)
            .unwrap_err()
            .to_string();
        assert!(
            err.contains(&format!(
                "cannot move {code} to 'Scheduled': [zachman] {code} is not referenced from \
                 architecture/zachman.md — add a link to it there"
            )),
            "{err}"
        );
        assert_eq!(
            store.load("demo").unwrap().feature(&code).unwrap().status,
            "Planned"
        );
        store
            .write_doc(
                "demo",
                "architecture/zachman.md",
                &format!("# Zachman\n\n| [{code}](/p/demo/feature/{code}) |\n"),
            )
            .unwrap();
        store
            .move_feature_gated("demo", &code, "Scheduled", None)
            .unwrap();

        // An override passes a failing rule, reports it, and is recorded.
        let other = approved(&store, "Other");
        let (moved, warnings) = store
            .move_feature_gated(
                "demo",
                &other,
                "Scheduled",
                Some("the matrix is rebuilt later"),
            )
            .unwrap();
        assert_eq!(moved.status, "Scheduled");
        assert!(warnings.iter().any(|w| w.label == "[zachman] not covered"));
        assert_eq!(
            moved.definition.unwrap().started_unapproved,
            "the matrix is rebuilt later"
        );
    }

    /// FEAT-197 R-1: setting coverage rules refuses an invalid set with its first problem, naming
    /// the rule, and writes nothing; a valid set is stored with its paths normalised; an empty one
    /// removes them, and the key is gone from config.yaml.
    #[test]
    fn set_coverage_refuses_invalid_rules() {
        let (store, _d) = temp_store();
        new_project(&store, "demo");
        let config_file =
            || std::fs::read_to_string(store.project_dir("demo").join("config.yaml")).unwrap();
        let err = store
            .set_coverage(
                "demo",
                coverage_rules("- id: zachman\n  from: Nowhere\n  referenced_from: z.md\n"),
            )
            .unwrap_err();
        assert_eq!(err.status(), 400);
        assert_eq!(
            err.to_string(),
            "unsupported operation: coverage rule 'zachman': 'Nowhere' is not a status of the \
             workflow"
        );
        assert!(!config_file().contains("coverage"), "nothing written");
        let err = store
            .set_coverage(
                "demo",
                coverage_rules(
                    "- id: a\n  referenced_from: a.md\n- id: a\n  referenced_from: b.md\n",
                ),
            )
            .unwrap_err();
        assert!(
            err.to_string().contains("'a': the id is used twice"),
            "{err}"
        );

        let config = store
            .set_coverage(
                "demo",
                coverage_rules(
                    "- id: catalog\n  every: doc\n  under: docs/architecture/components\n  \
                     referenced_from: ./architecture/catalog\n",
                ),
            )
            .unwrap();
        let rule = &config.coverage[0];
        assert_eq!(rule.under.as_deref(), Some("architecture/components/"));
        assert_eq!(
            rule.referenced_from.as_deref(),
            Some("architecture/catalog.md")
        );
        assert_eq!(
            store.load_meta("demo").unwrap().config.coverage,
            config.coverage
        );
        assert!(config_file().contains("coverage:"));
        store.set_coverage("demo", vec![]).unwrap();
        assert!(!config_file().contains("coverage"), "absent again");
    }

    /// FEAT-197 R-17: renaming a status renames it in the coverage rules' `from` and `in`.
    #[test]
    fn rename_status_updates_coverage_rules() {
        let (store, _d) = temp_store();
        new_project(&store, "demo");
        store
            .set_coverage(
                "demo",
                coverage_rules(
                    "- id: a\n  from: Scheduled\n  referenced_from: a.md\n\
                     - id: b\n  in: [Planned, Scheduled]\n  lists: a.md\n",
                ),
            )
            .unwrap();
        let config = store
            .rename_status("demo", "Scheduled", "Building")
            .unwrap();
        assert_eq!(config.coverage[0].from.as_deref(), Some("Building"));
        assert_eq!(config.coverage[1].in_stages, vec!["Planned", "Building"]);
        assert!(crate::coverage::rule_problems(&config.coverage, &config).is_empty());
    }

    /// FEAT-197 R-7: closing a sprint, cutting a release and promoting one each answer with every
    /// uncovered rule as `coverage_warnings`.
    #[test]
    fn coverage_reports_all_at_sprint_close_and_cut() {
        use serde_json::{Value, json};
        let (store, _d, items) = release_board();
        store
            .write_doc("demo", "architecture/zachman.md", "# Zachman\n")
            .unwrap();
        store
            .write_doc("demo", "architecture/components/store.md", "# Store\n")
            .unwrap();
        store
            .write_doc("demo", "architecture/catalog.md", "# Catalog\n")
            .unwrap();
        store
            .set_coverage(
                "demo",
                coverage_rules(
                    "- id: zachman\n  referenced_from: architecture/zachman.md\n\
                     - id: catalog\n  every: doc\n  under: architecture/components/\n  \
                     referenced_from: architecture/catalog.md\n",
                ),
            )
            .unwrap();
        let call = |path: &str, body: Value| -> Value {
            serde_json::from_str(
                &crate::dispatch::dispatch(&store, "POST", path, Some(&body)).unwrap(),
            )
            .unwrap()
        };
        let messages = |v: &Value| -> Vec<String> {
            let mut m: Vec<String> = v["coverage_warnings"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|w| w["message"].as_str().unwrap().to_string())
                .collect();
            m.sort();
            m
        };
        let mut all: Vec<String> = items
            .iter()
            .map(|c| {
                format!(
                    "[zachman] {c} is not referenced from architecture/zachman.md — add a link to \
                     it there"
                )
            })
            .chain(std::iter::once(
                "[catalog] architecture/components/store.md is not referenced from \
                 architecture/catalog.md — add a link to it there"
                    .to_string(),
            ))
            .collect();
        all.sort();

        let cut = call("/projects/demo/releases/v0.1.0/cut", json!({}));
        assert!(cut["release"].is_object(), "the cut's own answer is kept");
        assert_eq!(messages(&cut), all);

        crate::dispatch::dispatch(
            &store,
            "PUT",
            "/projects/demo/config/cadence",
            Some(&json!({"sprints": true})),
        )
        .unwrap();
        let sprint =
            crate::sprints::add(&store, "demo", "2026-10-05", None, "", None, "", None, None)
                .unwrap();
        crate::sprints::start(&store, "demo", &sprint.code).unwrap();
        let closed = call(
            &format!("/projects/demo/sprints/{}/close", sprint.code),
            json!({ "carry_to": "backlog" }),
        );
        assert_eq!(closed["code"], sprint.code.as_str());
        assert_eq!(messages(&closed), all);

        // Once the views link everything, a close says nothing more.
        let links: String = items
            .iter()
            .map(|c| format!("- [{c}](/p/demo/feature/{c})\n"))
            .collect();
        store
            .write_doc("demo", "architecture/zachman.md", &links)
            .unwrap();
        store
            .write_doc(
                "demo",
                "architecture/catalog.md",
                "- [store](components/store.md)\n",
            )
            .unwrap();
        let next =
            crate::sprints::add(&store, "demo", "2026-10-19", None, "", None, "", None, None)
                .unwrap();
        crate::sprints::start(&store, "demo", &next.code).unwrap();
        let closed = call(
            &format!("/projects/demo/sprints/{}/close", next.code),
            json!({ "carry_to": "backlog" }),
        );
        assert!(closed.get("coverage_warnings").is_none(), "{closed}");
    }

    // ---- kind paths (FTR-019) --------------------------------------------------------------

    /// A TOGAF board with an adopted charter, as the method has it (design and docs on).
    fn togaf_board() -> (Store, tempdir::TempDirLike) {
        let (store, d) = temp_store();
        new_project(&store, "demo");
        crate::dispatch::dispatch(
            &store,
            "PUT",
            "/projects/demo/config/workflow",
            Some(&serde_json::json!({"preset": "togaf"})),
        )
        .unwrap();
        adopt_charter(&store, "demo");
        (store, d)
    }

    fn add_of_kind(store: &Store, title: &str, kind: Option<&str>) -> String {
        store
            .add_feature_of_kind("demo", title, "", "M", None, kind)
            .unwrap()
            .code
    }

    fn define_and_approve(store: &Store, code: &str) {
        store
            .set_feature_definition("demo", code, Some(full_definition("Keep carts 7 days")))
            .unwrap();
        store.approve_feature("demo", code, "Ada L").unwrap();
    }

    /// A TOGAF board with a one-row system catalog whose doc is written, baseline initialised
    /// through the route (FTR-006). Returns the store and its temp dir.
    fn system_baseline_board() -> (Store, tempdir::TempDirLike) {
        use crate::catalog::{Catalog, Level, Row, Source as CatSource, SourceKind};
        let (store, d) = togaf_board();
        // path-compare: ok, the L-41 guard: the scratch folder is built from the same unresolved temp_dir()
        assert!(store.data_dir().starts_with(std::env::temp_dir()));
        crate::catalog::save(
            &store,
            "demo",
            &Catalog {
                schema: crate::catalog::SCHEMA,
                rows: vec![Row {
                    id: "context".into(),
                    title: "context".into(),
                    answers: vec!["what".into()],
                    for_: vec!["architect".into()],
                    level: Level::System,
                    source: CatSource {
                        kind: SourceKind::Written,
                        path: "architecture/context.md".into(),
                        ..CatSource::default()
                    },
                    ..Row::default()
                }],
                ..Catalog::default()
            },
        )
        .unwrap();
        store
            .write_doc(
                "demo",
                "architecture/context.md",
                "# Context\n\nThe system.\n",
            )
            .unwrap();
        (store, d)
    }

    /// FTR-006 R-4: a new project on the togaf preset holds its first build until the person
    /// accepts the system baseline: refused with no baseline, refused while it waits, passes once
    /// the acceptance is recorded.
    #[test]
    fn the_first_build_waits_for_the_system_baseline() {
        let (store, _d) = system_baseline_board();
        let code = add_of_kind(&store, "Pin the CI image", Some("chore"));
        define_and_approve(&store, &code);
        let first = |store: &Store| {
            store
                .move_feature_gated("demo", &code, "Implementation", None)
                .map(|_| ())
                .map_err(|e| e.to_string())
        };
        // The part is on for a new project; there is no baseline file yet.
        let err = first(&store).unwrap_err();
        assert!(err.contains("no system baseline"), "{err}");
        crate::dispatch::dispatch(&store, "POST", "/projects/demo/catalog/baseline/init", None)
            .unwrap();
        let err = first(&store).unwrap_err();
        assert!(err.contains("system baseline is not accepted"), "{err}");
        assert_eq!(
            store.load("demo").unwrap().feature(&code).unwrap().status,
            "Vision"
        );
        // The person's acceptance, through the route as the terminal stamps it.
        crate::dispatch::dispatch(
            &store,
            "POST",
            "/projects/demo/catalog/baseline/accept",
            Some(&serde_json::json!({"by": "Ada L", "origin": "terminal", "note": "agreed"})),
        )
        .unwrap();
        first(&store).unwrap();
        assert_eq!(
            store.load("demo").unwrap().feature(&code).unwrap().status,
            "Implementation"
        );
    }

    /// FTR-006 R-6: `GET …/catalog/baseline` answers with the state the command reads, plus the
    /// open prepared record; init and accept answer in the same shape, and an acceptance that
    /// names a `rev` the sources no longer match is refused.
    #[test]
    fn the_system_baseline_route_answers_with_the_same_state_as_the_command() {
        let (store, _d) = system_baseline_board();
        let get = |store: &Store| -> serde_json::Value {
            let out =
                crate::dispatch::dispatch(store, "GET", "/projects/demo/catalog/baseline", None)
                    .unwrap();
            serde_json::from_str(&out).unwrap()
        };
        let command_state = |store: &Store| {
            let project = store.load_meta("demo").unwrap();
            serde_json::to_value(crate::systembaseline::state(store, &project, None).unwrap())
                .unwrap()
        };
        let route = get(&store);
        assert_eq!(route["state"], command_state(&store));
        assert_eq!(route["state"]["kind"], "not_initialised");
        assert!(route.get("prepared").is_none(), "{route}");

        let inited: serde_json::Value = serde_json::from_str(
            &crate::dispatch::dispatch(
                &store,
                "POST",
                "/projects/demo/catalog/baseline/init",
                None,
            )
            .unwrap(),
        )
        .unwrap();
        assert_eq!(inited["state"]["kind"], "awaiting");
        assert_eq!(get(&store)["state"], command_state(&store));

        // A prepared acceptance shows beside the state.
        let record = crate::prepared::prepare(
            &store,
            "demo",
            &serde_json::json!({"kind": "system-baseline", "fields": {"note": "agreed"},
                    "sources": [{"label": "the call"}], "origin": "conversation"}),
            None,
        )
        .unwrap();
        let route = get(&store);
        assert_eq!(route["state"], command_state(&store));
        assert_eq!(route["prepared"]["id"], record.id.as_str());

        // `rev` is what the person saw: a source that changed since refuses the acceptance.
        let seen = route["state"]["pins_rev"].as_str().unwrap().to_string();
        store
            .write_doc("demo", "architecture/context.md", "# Context\n\nChanged.\n")
            .unwrap();
        let accept = |rev: &str| {
            crate::dispatch::dispatch(
                &store,
                "POST",
                "/projects/demo/catalog/baseline/accept",
                Some(&serde_json::json!({"by": "Ada L", "origin": "terminal", "rev": rev})),
            )
        };
        let err = accept(&seen).unwrap_err().to_string();
        assert!(err.contains("changed since you looked"), "{err}");
        let now = get(&store)["state"]["pins_rev"]
            .as_str()
            .unwrap()
            .to_string();
        let done: serde_json::Value = serde_json::from_str(&accept(&now).unwrap()).unwrap();
        assert_eq!(done["state"], command_state(&store));
        assert_eq!(done["state"]["kind"], "accepted");
        assert_eq!(done["state"]["accepted"]["origin"], "terminal");
        assert_eq!(done["state"]["accepted_count"], 1);
    }

    #[test]
    fn a_chore_without_a_statement_or_requirement_is_refused_its_first_move() {
        let (store, _d) = togaf_board();
        let code = add_of_kind(&store, "Pin the CI image", Some("chore"));
        store
            .set_feature_definition(
                "demo",
                &code,
                Some(crate::models::FeatureDefinition::default()),
            )
            .unwrap();
        let err = store
            .move_feature_gated("demo", &code, "Implementation", None)
            .unwrap_err()
            .to_string();
        assert!(err.contains("cannot move"), "{err}");
        for asked in ["statement", "goal", "requirement"] {
            assert!(err.contains(asked), "{asked} not asked: {err}");
        }
        // Nothing moved.
        let at = store
            .load("demo")
            .unwrap()
            .feature(&code)
            .unwrap()
            .status
            .clone();
        assert_eq!(at, "Vision");
    }

    #[test]
    fn a_chore_with_a_statement_goals_and_requirements_moves_on() {
        let (store, _d) = togaf_board();
        // The system baseline holds every first build (FTR-006); this test is about the chore's
        // own path, so the part is off.
        store
            .set_method("demo", false, &[crate::method::Part::SystemBaseline])
            .unwrap();
        let code = add_of_kind(&store, "Pin the CI image", Some("chore"));
        define_and_approve(&store, &code);
        // The Design section and its review are the feature's, not the chore's.
        store
            .move_feature_gated("demo", &code, "Implementation", None)
            .unwrap();
        let mut def = store
            .load("demo")
            .unwrap()
            .feature(&code)
            .unwrap()
            .definition
            .clone()
            .unwrap();
        def.requirements[0].tests[0].state = crate::models::TestState::Green;
        def.requirements[0].tests[0].checked_rev = "abc1234".into();
        store
            .set_feature_definition("demo", &code, Some(def))
            .unwrap();
        // The docs part stays on for a chore: its sign-off is still asked at the integrate stage.
        store
            .signoff_feature("demo", &code, "docs-folded", "Ada L", "", "")
            .unwrap();
        store
            .move_feature_gated("demo", &code, "Migration", None)
            .unwrap();
        let project = store.load("demo").unwrap();
        let f = project.feature(&code).unwrap();
        let walked: Vec<&str> = f
            .history
            .iter()
            .flat_map(|t| [t.from.as_str(), t.to.as_str()])
            .collect();
        assert_eq!(
            walked,
            ["Vision", "Implementation", "Implementation", "Migration"]
        );
    }

    /// DEF-075 R-2, R-5: a chore that names no docs moves into Migration, which asks for
    /// docs_updated under `enforce: block`; the move succeeds and says 'declares no docs'.
    #[test]
    fn the_move_into_a_docs_stage_warns_when_no_docs_are_declared() {
        let (store, _d) = togaf_board();
        // path-compare: ok, the L-41 guard: the scratch folder is built from the same unresolved temp_dir()
        assert!(store.data_dir().starts_with(std::env::temp_dir()));
        store
            .set_method("demo", false, &[crate::method::Part::SystemBaseline])
            .unwrap();
        let code = add_of_kind(&store, "Pin the CI image", Some("chore"));
        define_and_approve(&store, &code);
        let (_, first) = store
            .move_feature_gated("demo", &code, "Implementation", None)
            .unwrap();
        assert!(
            first.iter().all(|g| g.label != "declares no docs"),
            "{first:?}"
        );
        let mut def = store
            .load("demo")
            .unwrap()
            .feature(&code)
            .unwrap()
            .definition
            .clone()
            .unwrap();
        assert!(def.affects_docs.is_empty() && def.affects_no_docs.is_empty());
        def.requirements[0].tests[0].state = crate::models::TestState::Green;
        def.requirements[0].tests[0].checked_rev = "abc1234".into();
        store
            .set_feature_definition("demo", &code, Some(def))
            .unwrap();
        store
            .signoff_feature("demo", &code, "docs-folded", "Ada L", "", "")
            .unwrap();
        let project = store.load("demo").unwrap();
        let migration = project
            .config
            .gate_for_kind("Migration", Some("chore"))
            .unwrap();
        assert_eq!(migration.enforce, crate::config::Enforce::Block);
        let (moved, warnings) = store
            .move_feature_gated("demo", &code, "Migration", None)
            .unwrap();
        assert_eq!(moved.status, "Migration");
        let said: Vec<&crate::readiness::Gap> = warnings
            .iter()
            .filter(|g| g.label == "declares no docs")
            .collect();
        assert_eq!(said.len(), 1, "{warnings:?}");
        assert_eq!(said[0].level, crate::readiness::Level::Warning);
        assert!(
            said[0].message.contains("affects_no_docs"),
            "{}",
            said[0].message
        );
        assert!(said[0].message.contains("Migration"), "{}", said[0].message);
    }

    #[test]
    fn a_feature_still_walks_every_togaf_stage() {
        let (store, _d) = togaf_board();
        let code = add_of_kind(&store, "Carts", None);
        define_and_approve(&store, &code);
        // A feature cannot skip Business Arch and System Design.
        let err = store
            .move_feature("demo", &code, "Implementation")
            .unwrap_err();
        assert!(
            matches!(err, CoreError::TransitionNotAllowed { .. }),
            "{err}"
        );
        assert!(!err.to_string().contains("its path is"), "{err}");
        // A chore cannot enter a stage off its path.
        let chore = add_of_kind(&store, "Pin", Some("chore"));
        let err = store
            .move_feature("demo", &chore, "Business Arch")
            .unwrap_err()
            .to_string();
        assert!(
            err.contains("is a chore: its path is Vision \u{2192} Implementation"),
            "{err}"
        );
        // The feature's way is unchanged: through Business Arch and System Design.
        for stage in ["Business Arch", "System Design"] {
            store
                .move_feature_gated("demo", &code, stage, None)
                .unwrap();
        }
    }

    #[test]
    fn a_chore_path_drops_design_review_and_keeps_approval_and_docs() {
        let (store, _d) = togaf_board();
        let project = store.load("demo").unwrap();
        let charter = crate::charter::load(&store, "demo").unwrap();
        let ctx = crate::readiness::Context::load(&store, "demo", &project.config);
        let feature_code = add_of_kind(&store, "Carts", None);
        let chore_code = add_of_kind(&store, "Pin", Some("chore"));
        for code in [&feature_code, &chore_code] {
            store
                .set_feature_definition("demo", code, Some(full_definition("Keep carts")))
                .unwrap();
        }
        let project = store.load("demo").unwrap();
        let gate = |code: &str| {
            let f = project.feature(code).unwrap();
            let all = crate::readiness::next_gates(&project, Some(&charter), f, &ctx);
            all.into_iter()
                .find(|g| g.status == "Implementation")
                .map(|g| {
                    (
                        g.signoffs_needed,
                        g.gaps
                            .into_iter()
                            .map(|x| x.message)
                            .collect::<Vec<_>>()
                            .join(" | "),
                    )
                })
                .unwrap_or_default()
        };
        // The gate for the build stage: what the feature is asked, and the chore.
        let (feature_signoffs, feature_gaps) = {
            // A feature reaches Implementation from System Design; judge the gate directly.
            let gates = project.config.effective_gates();
            let g = &gates["Implementation"];
            let f = project.feature(&feature_code).unwrap();
            let gaps =
                crate::readiness::evaluate_entering(f, None, &g.requires, &ctx, "Implementation");
            (
                g.signoffs.clone(),
                gaps.into_iter()
                    .map(|x| x.message)
                    .collect::<Vec<_>>()
                    .join(" | "),
            )
        };
        assert!(feature_signoffs.iter().any(|s| s == "design-review"));
        assert!(feature_gaps.contains("Design"), "{feature_gaps}");
        let (chore_signoffs, chore_gaps) = gate(&chore_code);
        assert!(
            !chore_signoffs.iter().any(|s| s == "design-review"),
            "{chore_signoffs:?}"
        );
        assert!(!chore_gaps.contains("Design"), "{chore_gaps}");
        // Both are still asked for the approval.
        assert!(chore_gaps.contains("approv"), "{chore_gaps}");
        assert!(feature_gaps.contains("approv"), "{feature_gaps}");
        // And the integrate stage keeps its docs check for the chore.
        let migration = project.config.effective_gates()["Migration"].clone();
        assert!(
            migration
                .requires
                .contains(&crate::readiness::Condition::Check(
                    crate::readiness::Check::DocsUpdated
                ))
        );
    }

    #[test]
    fn a_chore_still_needs_the_users_approval_to_start_building() {
        let (store, _d) = togaf_board();
        // The system baseline holds every first build (FTR-006); this test is about the chore's
        // own path, so the part is off.
        store
            .set_method("demo", false, &[crate::method::Part::SystemBaseline])
            .unwrap();
        let code = add_of_kind(&store, "Pin the CI image", Some("chore"));
        store
            .set_feature_definition("demo", &code, Some(full_definition("Pin the image")))
            .unwrap();
        let err = store
            .move_feature_gated("demo", &code, "Implementation", None)
            .unwrap_err()
            .to_string();
        assert!(err.contains("approv"), "{err}");
        // Approved, it builds; and the release sign-off is still listed for the end.
        store.approve_feature("demo", &code, "Ada L").unwrap();
        store
            .move_feature_gated("demo", &code, "Implementation", None)
            .unwrap();
        let project = store.load("demo").unwrap();
        let charter = crate::charter::load(&store, "demo").unwrap();
        let ctx = crate::readiness::Context::load(&store, "demo", &project.config);
        let gates = project.config.effective_gates();
        assert_eq!(gates["Operations"].signoffs, ["release"]);
        // The chore's path still ends at the stage that asks for the sign-off.
        let path = project.config.path_for(Some("chore")).unwrap();
        assert_eq!(path.stages.last().map(String::as_str), Some("Operations"));
        // Recording one is a person's act; the gate lists it as needed until one is made.
        let f = project.feature(&code).unwrap();
        let next = crate::readiness::next_gates(&project, Some(&charter), f, &ctx);
        assert!(next.iter().any(|g| g.status == "Migration"));
    }

    /// DEF-041 R-1: on a project with sprints, the first move into work waits for a sprint that has
    /// started, in a process (TOGAF) that never asked for one.
    #[test]
    fn a_first_move_waits_for_a_started_sprint() {
        use serde_json::json;
        let (store, _d) = temp_store();
        crate::dispatch::dispatch(
            &store,
            "POST",
            "/projects",
            Some(&json!({"name": "shop", "workflow": "togaf"})),
        )
        .unwrap();
        crate::dispatch::dispatch(
            &store,
            "PUT",
            "/projects/shop/config/cadence",
            Some(&json!({"sprints": true})),
        )
        .unwrap();
        without_method(&store, "shop");
        adopt_charter(&store, "shop");
        store
            .add_milestone("shop", "M", "", vec![], Some("M".into()))
            .unwrap();
        let f = store.add_feature("shop", "Basket", "", "M", None).unwrap();
        store
            .set_feature_definition("shop", &f.code, Some(full_definition("Keep a basket")))
            .unwrap();
        store.approve_feature("shop", &f.code, "Ada L").unwrap();
        let go = || {
            store
                .move_feature_approved("shop", &f.code, "Business Arch", None)
                .map_err(|e| e.to_string())
        };
        let err = go().unwrap_err();
        assert!(err.contains("no sprint is active"), "{err}");
        let sp = crate::sprints::add(&store, "shop", "2099-01-05", None, "", None, "", None, None)
            .unwrap();
        crate::sprints::plan(&store, "shop", &sp.code, std::slice::from_ref(&f.code)).unwrap();
        let err = go().unwrap_err();
        assert!(err.contains("has not started"), "{err}");
        let started = crate::sprints::start(&store, "shop", &sp.code).unwrap();
        assert_eq!(
            started.start,
            crate::gantt::fmt_date(crate::sprints::today())
        );
        go().expect("the sprint has started, so the item moves");
    }

    /// FTR-005 R-4: `PUT …/catalog` with a bad row is refused, naming the row, and the catalog
    /// file is left as it was, in both body forms.
    #[test]
    fn set_catalog_refuses_invalid_rows() {
        use serde_json::json;
        let (store, dir) = temp_store();
        assert!(
            // path-compare: ok, the L-41 guard: the scratch folder is built from the same unresolved temp_dir()
            dir.path.starts_with(std::env::temp_dir()),
            "the test's own board"
        );
        new_project(&store, "demo");
        crate::dispatch::dispatch(
            &store,
            "POST",
            "/projects/demo/catalog/init",
            Some(&json!({})),
        )
        .unwrap();
        let file = store.project_dir("demo").join(crate::catalog::CATALOG_FILE);
        let before = std::fs::read(&file).unwrap();
        let bad_text = "rows:\n  - id: context\n    title: Context\n    answers: [sometimes]\n    for: [architect]\n    level: system\n    source: {kind: written, path: architecture/context.md}\n";
        let err = crate::dispatch::dispatch(
            &store,
            "PUT",
            "/projects/demo/catalog",
            Some(&json!({ "text": bad_text })),
        )
        .unwrap_err()
        .to_string();
        assert!(
            err.contains("context") && err.contains("sometimes"),
            "{err}"
        );
        assert_eq!(
            std::fs::read(&file).unwrap(),
            before,
            "the file is unchanged"
        );
        let err = crate::dispatch::dispatch(
            &store,
            "PUT",
            "/projects/demo/catalog",
            Some(&json!({ "rows": [{
                "id": "deployment",
                "title": "Deployment",
                "answers": ["where"],
                "for": ["nobody"],
                "level": "system",
                "source": { "kind": "written", "path": "architecture/deployment.md" }
            }] })),
        )
        .unwrap_err()
        .to_string();
        assert!(
            err.contains("deployment") && err.contains("nobody"),
            "{err}"
        );
        assert_eq!(
            std::fs::read(&file).unwrap(),
            before,
            "the file is unchanged"
        );
    }

    /// FTR-005 R-7: `GET …/catalog` through `dispatch` answers with exactly what
    /// `catalog::status` derives from the same board.
    #[test]
    fn the_catalog_route_answers_with_the_same_status_as_the_command() {
        use serde_json::json;
        let (store, dir) = temp_store();
        assert!(
            // path-compare: ok, the L-41 guard: the scratch folder is built from the same unresolved temp_dir()
            dir.path.starts_with(std::env::temp_dir()),
            "the test's own board"
        );
        new_project(&store, "demo");
        // No catalog: no rows, no gaps.
        let none: serde_json::Value = serde_json::from_str(
            &crate::dispatch::dispatch(&store, "GET", "/projects/demo/catalog", None).unwrap(),
        )
        .unwrap();
        assert_eq!(none["rows"], json!([]), "{none}");
        assert_eq!(none["gaps"], json!([]), "{none}");
        crate::facts::save(
            &store,
            "demo",
            &crate::facts::Facts {
                languages: vec!["rust".into()],
                production: vec!["server".into()],
                parts: vec!["api".into()],
                data: vec!["files".into()],
                ..Default::default()
            },
        )
        .unwrap();
        crate::catalog::init(&store, "demo", false).unwrap();
        store
            .write_doc(
                "demo",
                "architecture/context.md",
                &format!(
                    "# Context\n\n{}\n",
                    "The system and its neighbours. ".repeat(5)
                ),
            )
            .unwrap();
        let routed: serde_json::Value = serde_json::from_str(
            &crate::dispatch::dispatch(&store, "GET", "/projects/demo/catalog", None).unwrap(),
        )
        .unwrap();
        let derived = serde_json::to_value(
            crate::catalog::status(&store, &store.load("demo").unwrap(), None).unwrap(),
        )
        .unwrap();
        assert_eq!(routed, derived);
        assert!(!routed["rows"].as_array().unwrap().is_empty(), "{routed}");
        let facts: serde_json::Value = serde_json::from_str(
            &crate::dispatch::dispatch(&store, "GET", "/projects/demo/facts", None).unwrap(),
        )
        .unwrap();
        assert_eq!(facts["languages"], json!(["rust"]), "{facts}");
    }
}
