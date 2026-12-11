#[test]
fn the_board_is_the_tests_own() {
    let base = std::env::temp_dir().join("w");
    // path-compare: ok, both sides come from the same unresolved temp_dir()
    assert!(base.starts_with(std::env::temp_dir()));
    assert!(base.starts_with(std::env::temp_dir())); // path-compare: ok
}
