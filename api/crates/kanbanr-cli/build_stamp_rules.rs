// The rule for the build stamp's dirty marker (DEF-138), in a file of its own so that `build.rs`
// includes it and `tests/stamp_rules.rs` tests it without building the CLI.

/// Whether `git status --porcelain` output means the build is not the commit it names.
///
/// A changed tracked file counts. An untracked path counts too, since an untracked source file is
/// compiled, with one exception: an untracked folder that carries `CACHEDIR.TAG` at its root. Cargo
/// writes that file into every target folder (the cache-directory convention), so build output is
/// recognised wherever it sits and no folder name is fixed here.
pub fn is_dirty(porcelain: &str, repo_root: &std::path::Path) -> bool {
    porcelain
        .lines()
        .filter(|line| !line.trim().is_empty())
        .any(|line| match line.strip_prefix("?? ") {
            // A path git quoted (unusual characters) is never taken for build output.
            Some(path) if path.ends_with('/') && !path.starts_with('"') => {
                !repo_root.join(path).join("CACHEDIR.TAG").is_file()
            }
            _ => true,
        })
}
