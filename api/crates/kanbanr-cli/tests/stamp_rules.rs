//! The build stamp's dirty marker (DEF-138): decided by one function, tested here with no build.

#[path = "../build_stamp_rules.rs"]
mod rules;

use rules::is_dirty;
use std::path::{Path, PathBuf};

/// A scratch folder under the system temp folder, removed when dropped.
struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Self {
        let dir =
            std::env::temp_dir().join(format!("kanbanr-stamp-rules-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Scratch(dir)
    }

    fn root(&self) -> &Path {
        &self.0
    }

    /// A folder as cargo leaves a target folder: tagged as a cache directory.
    fn tagged(&self, rel: &str) {
        let dir = self.0.join(rel);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("CACHEDIR.TAG"),
            "Signature: 8a477f597d28d172789f06886806bc55\n",
        )
        .unwrap();
    }

    fn folder(&self, rel: &str) {
        std::fs::create_dir_all(self.0.join(rel)).unwrap();
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn build_stamp_is_clean_when_only_the_build_folder_is_untracked() {
    let s = Scratch::new("clean");
    s.tagged("target");
    s.tagged("tools/x/target");

    assert!(!is_dirty("", s.root()), "nothing reported");
    assert!(
        !is_dirty("?? target/\n", s.root()),
        "a target folder at the root"
    );
    assert!(
        !is_dirty("?? target/\n?? tools/x/target/\n", s.root()),
        "target folders at any depth"
    );
}

#[test]
fn build_stamp_is_dirty_when_a_source_file_differs() {
    let s = Scratch::new("dirty");
    s.tagged("target");
    s.folder("notes");

    assert!(
        is_dirty(" M src/main.rs\n", s.root()),
        "a modified tracked file"
    );
    // The build script trims git's output, which drops the first line's leading blank.
    assert!(
        is_dirty("M src/main.rs", s.root()),
        "the same line, trimmed"
    );
    assert!(
        is_dirty("?? src/new.rs\n", s.root()),
        "an untracked source file"
    );
    assert!(
        is_dirty("?? notes/\n", s.root()),
        "an untracked folder with no tag"
    );
    assert!(
        is_dirty("?? target/\n M src/main.rs\n", s.root()),
        "build output beside a modified file"
    );
    assert!(
        is_dirty("?? \"odd name/\"\n", s.root()),
        "a quoted path is never build output"
    );
}
