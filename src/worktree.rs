//! Git worktree agents: a second agent on the same repository works in its
//! own checkout on its own branch, so parallel agents never edit the same
//! files (`W` in the manager, `squad worktree` on the command line).
//!
//! The worktree goes next to the repository as `<repo>-<branch>` (slashes in
//! the branch become dashes). An existing branch is checked out; a new name
//! starts a new branch from the repository's current HEAD.

use std::{
    path::{Path, PathBuf},
    process::Command,
};

/// What a worker reports back to the manager.
#[derive(Debug)]
pub enum Done {
    /// A worktree made for project `source`: the new agent's folder, or why not.
    Created {
        source: String,
        branch: String,
        result: Result<PathBuf, String>,
    },
    /// The worktree of removed project `name` is gone, or why it stays.
    Removed {
        name: String,
        result: Result<PathBuf, String>,
    },
}

/// Run git in `dir`; stdout on success, git's own message on failure.
fn git(dir: &Path, args: &[&str]) -> Result<String, String> {
    let mut cmd = Command::new("git");
    cmd.args(args).current_dir(dir);
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut cmd, 0x0800_0000); // no console flash
    let out = cmd.output().map_err(|e| format!("Cannot run git: {e}"))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
    } else {
        let err = String::from_utf8_lossy(&out.stderr);
        let line = err
            .lines()
            .map(str::trim)
            .find(|l| !l.is_empty())
            .unwrap_or("git failed");
        Err(line.trim_start_matches("fatal: ").to_string())
    }
}

/// A branch name squad will pass to git: what `git check-ref-format
/// --branch` would accept, minus anything that could read as an option.
pub fn check_branch(raw: &str) -> Result<String, String> {
    let b = raw.trim();
    if b.is_empty() {
        return Err("Branch name is empty".into());
    }
    let ok_char = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '/');
    if !b.chars().all(ok_char) {
        return Err("Branch names use letters, digits, - _ . and /".into());
    }
    if b.starts_with(['-', '/', '.'])
        || b.ends_with(['/', '.'])
        || b.ends_with(".lock")
        || b.contains("..")
        || b.contains("//")
        || b.contains("/.")
    {
        return Err(format!("'{b}' is not a valid branch name"));
    }
    Ok(b.to_string())
}

/// The folder suffix for a branch: `feature/login` -> `feature-login`.
pub fn slug(branch: &str) -> String {
    branch.replace('/', "-")
}

/// Top folder of the repository holding `path`.
pub fn repo_root(path: &Path) -> Result<PathBuf, String> {
    let top = git(path, &["rev-parse", "--show-toplevel"])
        .map_err(|_| format!("{} is not in a git repository", path.display()))?;
    Ok(native(&top))
}

/// A path git printed, in the platform's own form (git writes `C:/x` on
/// Windows), resolved like the folders squad stores.
fn native(p: &str) -> PathBuf {
    let p = if cfg!(windows) {
        PathBuf::from(p.replace('/', "\\"))
    } else {
        PathBuf::from(p)
    };
    crate::config::plain_path(std::fs::canonicalize(&p).unwrap_or(p))
}

/// Where the worktree for `branch` of the repository at `root` goes, and the
/// folder the new agent runs in (the same subfolder `project` is in).
pub fn plan(root: &Path, project: &Path, branch: &str) -> Result<(PathBuf, PathBuf), String> {
    let name = root
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .ok_or("The repository has no folder name")?;
    let parent = root.parent().ok_or("The repository has no parent folder")?;
    let dir = parent.join(format!("{name}-{}", slug(branch)));
    if dir.exists() {
        return Err(format!("{} already exists", dir.display()));
    }
    let sub = crate::config::plain_path(
        std::fs::canonicalize(project).unwrap_or_else(|_| project.to_path_buf()),
    );
    let sub = sub.strip_prefix(root).unwrap_or(Path::new(""));
    let work = if sub.as_os_str().is_empty() {
        dir.clone()
    } else {
        dir.join(sub)
    };
    Ok((dir, work))
}

/// Make the worktree for `branch` beside the repository holding `project`.
/// Returns the folder the new agent works in.
pub fn create(project: &Path, branch: &str) -> Result<PathBuf, String> {
    let branch = check_branch(branch)?;
    let root = repo_root(project)?;
    let (dir, work) = plan(&root, project, &branch)?;
    let dir_s = dir.to_string_lossy().into_owned();
    let exists = git(
        &root,
        &[
            "show-ref",
            "--verify",
            "--quiet",
            &format!("refs/heads/{branch}"),
        ],
    )
    .is_ok();
    if exists {
        git(&root, &["worktree", "add", "--", &dir_s, &branch])?;
    } else {
        git(&root, &["worktree", "add", "-b", &branch, "--", &dir_s])?;
    }
    Ok(work)
}

/// The worktree folder holding `path` when it is a linked worktree (not the
/// repository's main checkout).
pub fn linked_root(path: &Path) -> Option<PathBuf> {
    let git_dir = git(path, &["rev-parse", "--absolute-git-dir"]).ok()?;
    let common = git(
        path,
        &["rev-parse", "--path-format=absolute", "--git-common-dir"],
    )
    .ok()?;
    let same = native(&git_dir) == native(&common);
    if same {
        return None;
    }
    repo_root(path).ok()
}

/// Remove the linked worktree holding `path`, for removed project `name`.
/// A worktree with uncommitted or untracked changes stays (git refuses too):
/// nobody's work is thrown away. The branch stays. The agent's `.squad/`
/// (its work history, ignored by git so `worktree remove` would delete it) is
/// first kept in the main checkout's `.squad/archive/<name>/`.
pub fn remove(path: &Path, name: &str) -> Result<PathBuf, String> {
    let root = linked_root(path).ok_or("Not a linked git worktree")?;
    let status = git(&root, &["status", "--porcelain", "-uall"])?;
    if !only_squad_files(&status) {
        return Err("it has uncommitted changes".into());
    }
    let common = git(
        &root,
        &["rev-parse", "--path-format=absolute", "--git-common-dir"],
    )?;
    let common = native(&common);
    // Run from the main repository: a worktree cannot remove itself.
    let main = common.parent().unwrap_or(&common).to_path_buf();
    let ledger = path.join(crate::ledger::DIR);
    if ledger.is_dir() {
        let archive = main.join(crate::ledger::DIR).join("archive");
        let safe: String = name
            .chars()
            .map(|c| {
                if c.is_alphanumeric() || matches!(c, '-' | '_' | '.') {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        let mut to = archive.join(&safe);
        let mut i = 2;
        while to.exists() {
            to = archive.join(format!("{safe}-{i}"));
            i += 1;
        }
        copy_tree(&ledger, &to)
            .map_err(|e| format!("cannot keep its history in {}: {e}", to.display()))?;
        let _ = crate::ledger::exclude_from_git(&main);
    }
    let root_s = root.to_string_lossy().into_owned();
    // Checked above: the only untracked files are squad's own, which a
    // plain `worktree remove` would still refuse.
    git(&main, &["worktree", "remove", "--force", "--", &root_s])?;
    Ok(root)
}

/// Does `git status --porcelain -uall` list nothing but files squad writes
/// into an agent's folder (its `.squad/` ledger and Claude Code's local
/// settings)? Those are not the person's work.
pub fn only_squad_files(porcelain: &str) -> bool {
    porcelain.lines().filter(|l| !l.trim().is_empty()).all(|l| {
        let Some(path) = l.strip_prefix("?? ") else {
            return false;
        };
        let path = path.trim_matches('"');
        path.split('/').any(|c| c == crate::ledger::DIR)
            || path == ".claude/settings.local.json"
            || path.ends_with("/.claude/settings.local.json")
    })
}

/// Copy folder `from` to `to` (made fresh), files and subfolders; links are
/// skipped.
fn copy_tree(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for e in std::fs::read_dir(from)? {
        let e = e?;
        let kind = e.file_type()?;
        let dest = to.join(e.file_name());
        if kind.is_dir() {
            copy_tree(&e.path(), &dest)?;
        } else if kind.is_file() {
            std::fs::copy(e.path(), dest)?;
        }
    }
    Ok(())
}

/// The branch checked out in `path`, for labels.
pub fn branch(path: &Path) -> Option<String> {
    git(path, &["rev-parse", "--abbrev-ref", "HEAD"])
        .ok()
        .filter(|b| !b.is_empty() && b != "HEAD")
}

/// The project for a new worktree agent: `source`'s kind, command and
/// commander, working in `work`, named `<source>-<branch slug>` (made unique
/// among `existing`).
pub fn project_for(
    source: &crate::config::Project,
    branch: &str,
    work: PathBuf,
    existing: &[crate::config::Project],
) -> crate::config::Project {
    let base = format!("{}-{}", source.name, slug(branch));
    crate::config::Project {
        name: crate::config::unique_name(&base, existing),
        path: work,
        command: source.command.clone(),
        kind: source.kind,
        autostart: false,
        restart_on_crash: source.restart_on_crash,
        ledger: source.ledger,
        reports_to: source.reports_to.clone(),
        pinned: false,
        worktree: true,
    }
}

/// Copy `.env` from `source` into `work` when the checkout has none: it is
/// kept out of git, so a fresh worktree lacks it.
pub fn copy_env(source: &Path, work: &Path) {
    let (from, to) = (source.join(".env"), work.join(".env"));
    if from.is_file() && !to.exists() {
        let _ = std::fs::copy(from, to);
    }
}
