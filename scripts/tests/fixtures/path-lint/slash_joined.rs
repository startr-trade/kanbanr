#[test]
fn the_expected_path_as_text() {
    let dir = std::env::temp_dir().join("x");
    let want = format!("{}/board/project.yaml", dir.display());
    assert!(exists(&want));
}
