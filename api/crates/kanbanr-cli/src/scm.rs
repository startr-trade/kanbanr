//! Git guardrails for the project's own repository (FEAT-056): installing the hook files.
//!
//! These run against the **code** repo, not the board's data folder — kanbanr authors that one
//! itself. Reading the repository is core's `coderepo` (FEAT-176), shared with the daemon; what
//! stays here is the CLI's own business of writing the hook scripts that call it.
//!
//! The guardrails are cheap to obey and cheap to escape *on the record*: `kanbanr commit` fills in
//! the reference so obeying takes no thought, and `[no-ref] <reason>` in a message passes the hook
//! while leaving the reason in git history forever. An escape nobody records just teaches
//! `--no-verify`, which removes the check and the record together.

use anyhow::{Result, bail};
use kanbanr_core::coderepo::{self, git};
use std::path::{Path, PathBuf};

/// Marker line identifying a hook kanbanr wrote, so an update never clobbers someone else's.
const MARKER: &str = "# kanbanr hook (FEAT-056)";
const HOOKS: [(&str, &str); 3] = [
    ("commit-msg", "check-msg \"$1\""),
    ("pre-commit", "check-branch"),
    // Nothing is pushed from an agent's worktree (FEAT-214).
    ("pre-push", "check-push"),
];
/// The names of the hooks kanbanr installs, for the hook health check (FTR-059).
pub(crate) const HOOK_NAMES: [&str; 3] = [HOOKS[0].0, HOOKS[1].0, HOOKS[2].0];
/// The hooks that check commits: what `hooks_installed` has always meant.
const COMMIT_HOOKS: [&str; 2] = ["commit-msg", "pre-commit"];

/// The working tree root of the repo the current directory is in.
pub fn repo_root() -> Option<PathBuf> {
    coderepo::repo_root_in(&std::env::current_dir().ok()?)
}

pub(crate) fn hooks_dir(root: &Path) -> Result<PathBuf> {
    // Honour an existing core.hooksPath so a repo that already redirects its hooks keeps working.
    if let Ok(path) = git(root, &["config", "--get", "core.hooksPath"])
        && !path.is_empty()
    {
        let path = PathBuf::from(&path);
        return Ok(if path.is_absolute() {
            path
        } else {
            root.join(path)
        });
    }
    let common = git(root, &["rev-parse", "--git-common-dir"])?;
    let common = PathBuf::from(&common);
    Ok(if common.is_absolute() {
        common.join("hooks")
    } else {
        root.join(common).join("hooks")
    })
}

fn script(command: &str, name: &str) -> String {
    format!(
        "#!/bin/sh\n\
         {MARKER} — remove with `kanbanr git uninstall-hooks`\n\
         # Chain whatever hook was here before kanbanr installed this one.\n\
         prior=\"$(dirname \"$0\")/{name}.pre-kanbanr\"\n\
         [ -x \"$prior\" ] && {{ \"$prior\" \"$@\" || exit $?; }}\n\
         # No CLI on PATH: skip the check rather than blocking the commit.\n\
         command -v kanbanr >/dev/null 2>&1 || exit 0\n\
         exec kanbanr git {command}\n"
    )
}

pub(crate) fn is_ours(path: &Path) -> bool {
    std::fs::read_to_string(path).is_ok_and(|s| s.contains(MARKER))
}

/// Install the commit-msg and pre-commit hooks. Idempotent; an existing hook that is not ours is
/// preserved — moved aside and chained with `--force`, or reported and left alone without it.
pub fn install_hooks(root: &Path, force: bool) -> Result<Vec<String>> {
    let dir = hooks_dir(root)?;
    std::fs::create_dir_all(&dir)?;
    let mut installed = Vec::new();
    for (name, command) in HOOKS {
        let path = dir.join(name);
        if path.exists() && !is_ours(&path) {
            if !force {
                bail!(
                    "{} already has a {name} hook that kanbanr did not write. Re-run with --force \
                     to keep it: it is moved to {name}.pre-kanbanr and runs first.",
                    dir.display()
                );
            }
            std::fs::rename(&path, dir.join(format!("{name}.pre-kanbanr")))?;
        }
        std::fs::write(&path, script(command, name))?;
        make_executable(&path)?;
        installed.push(name.to_string());
    }
    Ok(installed)
}

pub fn uninstall_hooks(root: &Path) -> Result<usize> {
    let dir = hooks_dir(root)?;
    let mut removed = 0;
    for (name, _) in HOOKS {
        let path = dir.join(name);
        if path.exists() && is_ours(&path) {
            std::fs::remove_file(&path)?;
            removed += 1;
            // Put back whatever we moved aside, so uninstalling is a real undo.
            let prior = dir.join(format!("{name}.pre-kanbanr"));
            if prior.exists() {
                std::fs::rename(&prior, &path)?;
            }
        }
    }
    Ok(removed)
}

pub fn hooks_installed(root: &Path) -> bool {
    hooks_dir(root).is_ok_and(|dir| COMMIT_HOOKS.iter().all(|name| is_ours(&dir.join(name))))
}

/// Is kanbanr's pre-push hook installed (FEAT-214)? An agent scope is issued only where it is.
pub fn push_hook_installed(root: &Path) -> bool {
    hooks_dir(root).is_ok_and(|dir| is_ours(&dir.join("pre-push")))
}

#[cfg(unix)]
fn make_executable(path: &Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let mut perms = std::fs::metadata(path)?.permissions();
    perms.set_mode(0o755);
    std::fs::set_permissions(path, perms)?;
    Ok(())
}

#[cfg(not(unix))]
fn make_executable(_path: &Path) -> Result<()> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch_repo(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("kanbanr-scm-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        git(&dir, &["init", "--initial-branch=main"]).unwrap();
        // The repository's own hooks folder, set in its own configuration: a global
        // core.hooksPath (a developer's or a runner's) would otherwise send the test's hooks
        // to that machine-wide folder, and overwrite what is there.
        let own = dir.join(".git").join("hooks");
        git(&dir, &["config", "core.hooksPath", &own.to_string_lossy()]).unwrap();
        dir
    }

    #[test]
    fn hooks_install_without_clobbering_what_was_there() {
        let repo = scratch_repo("install");
        let dir = hooks_dir(&repo).unwrap();
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("commit-msg"), "#!/bin/sh\necho mine\n").unwrap();

        // Someone else's hook is not overwritten silently.
        let err = install_hooks(&repo, false).unwrap_err().to_string();
        assert!(err.contains("--force"), "{err}");
        assert!(
            std::fs::read_to_string(dir.join("commit-msg"))
                .unwrap()
                .contains("echo mine")
        );

        // With --force it is kept and chained. Three hooks: the pre-push one too (FEAT-214).
        assert_eq!(install_hooks(&repo, true).unwrap().len(), 3);
        assert!(
            std::fs::read_to_string(dir.join("commit-msg.pre-kanbanr"))
                .unwrap()
                .contains("echo mine")
        );
        assert!(is_ours(&dir.join("commit-msg")) && is_ours(&dir.join("pre-commit")));
        // Without the CLI on PATH the hook must step aside: a missing tool may not make a
        // repository uncommittable for someone who never installed kanbanr.
        let installed = std::fs::read_to_string(dir.join("commit-msg")).unwrap();
        assert!(
            installed.contains("command -v kanbanr >/dev/null 2>&1 || exit 0"),
            "{installed}"
        );
        assert!(hooks_installed(&repo));
        // Installing twice changes nothing.
        assert_eq!(install_hooks(&repo, false).unwrap().len(), 3);
        assert!(!dir.join("commit-msg.pre-kanbanr.pre-kanbanr").exists());

        // Uninstalling restores the original.
        assert_eq!(uninstall_hooks(&repo).unwrap(), 3);
        assert!(
            std::fs::read_to_string(dir.join("commit-msg"))
                .unwrap()
                .contains("echo mine")
        );
        assert!(!dir.join("pre-commit").exists());
        let _ = std::fs::remove_dir_all(&repo);
    }

    /// FTR-059 R-2: a hook kanbanr chained (`<name>.pre-kanbanr`) still runs before kanbanr's,
    /// and its failure still fails the commit; when it passes, the commit goes through. Run with
    /// kanbanr off PATH, so kanbanr's own check steps aside and only the chain decides.
    #[cfg(unix)]
    #[test]
    fn a_chained_hook_runs_first_and_its_failure_fails_the_commit() {
        use std::process::Command;
        let repo = scratch_repo("chain");
        let dir = hooks_dir(&repo).unwrap();
        assert!(
            dir.canonicalize()
                .unwrap()
                .starts_with(repo.canonicalize().unwrap()),
            "the test's hooks are its own repository's: {}",
            dir.display()
        );
        std::fs::create_dir_all(&dir).unwrap();
        let prior = |code: u8| {
            std::fs::write(
                dir.join("commit-msg"),
                format!("#!/bin/sh\necho ran >> \"$(dirname \"$0\")/../chain.log\"; exit {code}\n"),
            )
            .unwrap();
            make_executable(&dir.join("commit-msg")).unwrap();
        };
        prior(1);
        install_hooks(&repo, true).unwrap();
        assert!(dir.join("commit-msg.pre-kanbanr").is_file());
        assert!(is_ours(&dir.join("commit-msg")));

        // PATH with git and sh but no kanbanr.
        let path: Vec<PathBuf> = std::env::split_paths(&std::env::var_os("PATH").unwrap())
            .filter(|d| !d.join("kanbanr").exists())
            .collect();
        let path = std::env::join_paths(path).unwrap();
        let commit = || {
            Command::new("git")
                .current_dir(&repo)
                .env("PATH", &path)
                .args([
                    "-c",
                    "user.name=t",
                    "-c",
                    "user.email=t@example.invalid",
                    "-c",
                    "commit.gpgsign=false",
                    "commit",
                    "--allow-empty",
                    "-m",
                    "x",
                ])
                .output()
                .unwrap()
        };
        let log = dir.join("../chain.log");

        let failed = commit();
        assert!(
            !failed.status.success(),
            "the chained hook's failure fails the commit: {}",
            String::from_utf8_lossy(&failed.stderr)
        );
        assert_eq!(std::fs::read_to_string(&log).unwrap(), "ran\n");

        // The chained hook passing lets the commit through.
        std::fs::rename(dir.join("commit-msg"), dir.join("kanbanr-commit-msg")).unwrap();
        prior(0);
        std::fs::rename(dir.join("commit-msg"), dir.join("commit-msg.pre-kanbanr")).unwrap();
        std::fs::rename(dir.join("kanbanr-commit-msg"), dir.join("commit-msg")).unwrap();
        let passed = commit();
        assert!(
            passed.status.success(),
            "{}",
            String::from_utf8_lossy(&passed.stderr)
        );
        assert_eq!(std::fs::read_to_string(&log).unwrap(), "ran\nran\n");
        let _ = std::fs::remove_dir_all(&repo);
    }
}
