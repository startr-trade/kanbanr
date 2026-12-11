#[test]
fn a_board_under_the_scratch_folder() {
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("board");
    assert!(out.starts_with(dir.path()));
}
