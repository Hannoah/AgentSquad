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
    /// Project `name`'s branch was merged back: what happened, and whether
    /// its worktree is gone (then the project goes too); or why nothing was.
    MergedBack {
        name: String,
        result: Result<(String, bool), String>,
    },
}

/// Run git in `dir`; stdout on success, git's own message on failure.
fn git(dir: &Path, args: &[&str]) -> Result<String, String> {
    let mut cmd = Command::new("git");
    cmd.args(args)
        .current_dir(dir)
        .stdin(std::process::Stdio::null());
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
    let out = git(
        path,
        &[
            "rev-parse",
            "--path-format=absolute",
            "--git-dir",
            "--git-common-dir",
            "--show-toplevel",
        ],
    )
    .ok()?;
    let mut lines = out.lines().map(str::trim);
    let git_dir = lines.next()?;
    let common = lines.next()?;
    let toplevel = lines.next()?;
    if native(git_dir) == native(common) {
        return None;
    }
    Some(native(toplevel))
}

/// Remove the linked worktree holding `path`, for removed project `name`.
/// A worktree with uncommitted or untracked changes stays (git refuses too):
/// nobody's work is thrown away. The branch stays. The agent's `.squad/`
/// (its work history) and the files git ignores (a local database, an edited
/// `.env`), which `worktree remove` would delete without a word, are first kept
/// in the main checkout's `.squad/archive/<name>/`.
pub fn remove(path: &Path, name: &str) -> Result<PathBuf, String> {
    let root = linked_root(path).ok_or("Not a linked git worktree")?;
    let status = git(&root, &["status", "--porcelain", "-uall"])?;
    if !only_squad_files(&status) {
        return Err("it has uncommitted changes".into());
    }
    // Run from the main repository: a worktree cannot remove itself.
    let main = main_checkout(&root)?;
    remove_verified(path, &root, &main, name)
}

fn remove_verified(path: &Path, root: &Path, main: &Path, name: &str) -> Result<PathBuf, String> {
    let ledger = path.join(crate::ledger::DIR);
    let ignored = ignored_to_keep(root, main)?;
    if ledger.is_dir() || !ignored.is_empty() {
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
        // Before the copy: ignored files may hold secrets.
        let _ = crate::ledger::exclude_from_git(main);
        if ledger.is_dir() {
            copy_tree(&ledger, &to)
                .map_err(|e| format!("cannot keep its history in {}: {e}", to.display()))?;
        }
        for rel in &ignored {
            let (from, dest) = (root.join(rel), to.join("ignored").join(rel));
            let copied = if from.is_dir() {
                copy_tree(&from, &dest)
            } else {
                dest.parent()
                    .map_or(Ok(()), std::fs::create_dir_all)
                    .and_then(|()| std::fs::copy(&from, &dest).map(drop))
            };
            copied.map_err(|e| format!("cannot keep its ignored {}: {e}", rel.display()))?;
        }
    }
    let root_s = root.to_string_lossy().into_owned();
    // Checked above: the only untracked files are squad's own, which a
    // plain `worktree remove` would still refuse.
    git(main, &["worktree", "remove", "--force", "--", &root_s])?;
    Ok(root.to_path_buf())
}

/// Folders any build or install makes again; copying them would be gigabytes.
const REGENERABLE: [&str; 12] = [
    "target",
    "node_modules",
    "dist",
    "build",
    ".venv",
    "venv",
    "__pycache__",
    ".next",
    ".turbo",
    ".gradle",
    ".pytest_cache",
    ".mypy_cache",
];

/// What git ignores in the worktree at `root` and would be lost with it,
/// relative to it: not `REGENERABLE` folders, squad's own files, or files the
/// main checkout holds unchanged. A folder ignored whole is one entry.
fn ignored_to_keep(root: &Path, main: &Path) -> Result<Vec<PathBuf>, String> {
    let out = git(
        root,
        &[
            "ls-files",
            "-z",
            "--others",
            "--ignored",
            "--exclude-standard",
            "--directory",
        ],
    )?;
    Ok(out
        .split('\0')
        .filter(|p| !p.is_empty())
        .filter(|p| {
            // Folders end in a slash, so what precedes the last one is folders.
            let folders = p.rsplit_once('/').map_or("", |(d, _)| d);
            !folders
                .split('/')
                .any(|c| c == crate::ledger::DIR || REGENERABLE.contains(&c))
                && !p.ends_with(".claude/settings.local.json")
        })
        .map(PathBuf::from)
        .filter(|rel| {
            let (ours, theirs) = (root.join(rel), main.join(rel));
            // A link holds nothing of its own (and `copy_tree` skips them).
            let Ok(meta) = std::fs::symlink_metadata(&ours) else {
                return true; // the copy says what is wrong
            };
            if meta.is_symlink() {
                return false;
            }
            let same = meta.is_file()
                && std::fs::metadata(&theirs).is_ok_and(|m| m.len() == meta.len())
                && matches!((std::fs::read(&ours), std::fs::read(&theirs)), (Ok(a), Ok(b)) if a == b);
            !same
        })
        .collect())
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

/// The branch checked out in the repository holding `path`, read straight
/// from `.git/HEAD` (no git process, so it is cheap enough to poll): the
/// branch name, or a short commit id when HEAD is detached.
pub fn head_branch(path: &Path) -> Option<String> {
    let (dir, dot_git) = path
        .ancestors()
        .map(|d| (d, d.join(".git")))
        .find(|(_, g)| g.exists())?;
    let git_dir = if dot_git.is_dir() {
        dot_git
    } else {
        // A worktree or submodule: `.git` is a file naming the real one.
        let text = std::fs::read_to_string(&dot_git).ok()?;
        let target = text.lines().next()?.strip_prefix("gitdir:")?.trim();
        let target = Path::new(target);
        if target.is_absolute() {
            target.to_path_buf()
        } else {
            dir.join(target)
        }
    };
    parse_head(&std::fs::read_to_string(git_dir.join("HEAD")).ok()?)
}

/// `ref: refs/heads/main` -> `main`; a bare commit id -> its first 7 digits.
pub fn parse_head(text: &str) -> Option<String> {
    let line = text.lines().next()?.trim();
    if let Some(r) = line.strip_prefix("ref:") {
        let r = r.trim();
        return Some(r.strip_prefix("refs/heads/").unwrap_or(r).to_string());
    }
    (line.len() >= 7 && line.chars().all(|c| c.is_ascii_hexdigit())).then(|| line[..7].to_string())
}

/// The repository's main checkout, for a linked worktree at `root`.
fn main_checkout(root: &Path) -> Result<PathBuf, String> {
    let common = git(
        root,
        &["rev-parse", "--path-format=absolute", "--git-common-dir"],
    )?;
    let common = native(&common);
    Ok(common.parent().unwrap_or(&common).to_path_buf())
}

/// What a merge back did: `branch` merged into `base` in the main checkout.
#[derive(Debug, PartialEq)]
pub struct Merged {
    pub branch: String,
    pub base: String,
    pub main: PathBuf,
}

/// Merge the branch of the linked worktree holding `path` into the branch
/// the repository's main checkout is on. Both checkouts must hold no work of
/// the person's beyond commits (squad's own files aside). A merge that
/// conflicts is aborted, so either the branch is merged or nothing changed.
pub fn merge_back(path: &Path) -> Result<Merged, String> {
    merge_back_with_root(path).map(|(m, _)| m)
}

fn merge_back_with_root(path: &Path) -> Result<(Merged, PathBuf), String> {
    let root = linked_root(path).ok_or("Not a linked git worktree")?;
    let branch = branch(&root).ok_or("The worktree is not on a branch")?;
    if !only_squad_files(&git(&root, &["status", "--porcelain", "-uall"])?) {
        return Err(format!(
            "{branch} has uncommitted changes: commit them first"
        ));
    }
    let main = main_checkout(&root)?;
    let base = self::branch(&main).ok_or("The main checkout is not on a branch")?;
    if base == branch {
        return Err(format!("The main checkout is on {branch} itself"));
    }
    if !only_squad_files(&git(&main, &["status", "--porcelain", "-uall"])?) {
        return Err(format!(
            "{} has uncommitted changes on {base}",
            main.display()
        ));
    }
    if let Err(e) = git(&main, &["merge", "--no-edit", &branch]) {
        // Undo a half-done merge; harmless when git stopped before starting.
        let _ = git(&main, &["merge", "--abort"]);
        return Err(format!(
            "Merging {branch} into {base} failed ({e}); nothing changed"
        ));
    }
    Ok((Merged { branch, base, main }, root))
}

/// Delete `branch` in the repository at `main` once it is merged (`-d`
/// refuses an unmerged one).
pub fn delete_merged_branch(main: &Path, branch: &str) -> Result<(), String> {
    git(main, &["branch", "-d", branch]).map(|_| ())
}

/// Merge back, then remove the worktree and the merged branch: the whole
/// `J` action, run on a worker. `Ok((note, removed))`.
pub fn merge_back_and_remove(path: &Path, name: &str) -> Result<(String, bool), String> {
    let (m, root) = merge_back_with_root(path)?;
    let done = format!("Merged {} into {}", m.branch, m.base);
    match remove_verified(path, &root, &m.main, name) {
        Ok(_) => {
            let note = match delete_merged_branch(&m.main, &m.branch) {
                Ok(()) => format!("{done}; removed {name}, its worktree and branch"),
                Err(e) => format!("{done}; removed {name} and its worktree (branch stays: {e})"),
            };
            Ok((note, true))
        }
        Err(e) => Ok((format!("{done}; {name} and its worktree stay ({e})"), false)),
    }
}
