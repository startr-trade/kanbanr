// The two forms v0.8.0's hosted runners failed on (DEF-129), as they were.

#[test]
fn coverage_silent_without_rules() {
    let base = std::env::temp_dir().join("kanbanr-coverage");
    let (doctor, _) = ok(&["doctor"]);
    let scratch = base.to_string_lossy().to_string();
    assert!(
        !doctor
            .lines()
            .filter(|l| !l.contains(&scratch))
            .any(|l| l.contains("coverage")),
        "{doctor}"
    );
}

#[test]
fn a_worktree_lives_under_git_worktrees() {
    let dir = std::env::temp_dir().join("wt");
    let gd = git_dir(&dir);
    assert!(gd.starts_with(dir.join(".git").join("worktrees")), "{gd:?}");
}
