#[test]
fn where_prints_the_board() {
    let board = std::env::temp_dir().join("b");
    let shown = run(&["where"]);
    assert_eq!(shown.trim(), board.display().to_string());
    assert!(shown.contains(&*board.to_string_lossy()), "{}", board.display());
}
