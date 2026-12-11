#[test]
fn resolved_paths_and_literals_compare() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let file = root.join("a").canonicalize().unwrap();
    assert!(file.join("b").starts_with(&root));
    let gd = dir.path().join(".git");
    assert!(gd.canonicalize().unwrap().starts_with(&root));
    assert!(gd.ends_with(".git"));
    assert!(gd.to_string_lossy().starts_with('/') || cfg!(windows));
    let name = gd.file_name().unwrap().to_string_lossy().to_string();
    assert!(out.contains(&name));
    assert_eq!(docs_guard(gd.to_str().unwrap(), &root), None, "{}", gd.display());
    let note = "a { brace ; in a string, and a path.starts_with(dir.path()) in it";
    // assert!(gd.starts_with(dir.path())) in a comment
    assert!(!note.is_empty());
}
