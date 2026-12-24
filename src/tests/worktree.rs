use crate::worktree::*;
use std::{path::Path, process::Command};

fn git(dir: &Path, args: &[&str]) {
    let ok = Command::new("git")
        .args(args)
        .current_dir(dir)
        .status()
        .unwrap()
        .success();
    assert!(ok, "git {args:?}");
}

#[test]
fn branch_names_are_checked_before_git_sees_them() {
    assert_eq!(check_branch(" feature/login ").unwrap(), "feature/login");
    for bad in [
        "", "-b", "--force", "a b", "a..b", "a/", "/a", "x.lock", "a//b", "a/.b", "ä", "a~1",
    ] {
        assert!(check_branch(bad).is_err(), "{bad:?} must be refused");
    }
    assert_eq!(slug("feature/login"), "feature-login");
}

#[test]
fn squad_files_alone_do_not_count_as_changes() {
    assert!(only_squad_files(""));
    assert!(only_squad_files(
        "?? web/.squad/log/x.md\n?? web/.claude/settings.local.json\n?? .squad/README.md\n"
    ));
    assert!(!only_squad_files("?? notes.txt\n"));
    assert!(!only_squad_files(" M src/main.rs\n"));
    assert!(!only_squad_files("M  .squad/README.md\n"), "staged is work");
    assert!(!only_squad_files("?? .claude/agents/x.md\n"));
}

#[test]
fn worktree_agent_gets_its_own_checkout_and_goes_when_clean() {
    let base = super::scratch_dir("worktree");
    let repo = base.join("app");
    std::fs::create_dir_all(repo.join("web")).unwrap();
    git(&repo, &["init", "-q"]);
    git(&repo, &["config", "user.email", "t@example.com"]);
    git(&repo, &["config", "user.name", "t"]);
    std::fs::write(repo.join("web/index.txt"), "hi").unwrap();
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-qm", "init"]);
    std::fs::write(repo.join("web/.env"), "KEY=1").unwrap();

    // Not a repository: a clear refusal.
    let plain = base.join("plain");
    std::fs::create_dir_all(&plain).unwrap();
    assert!(create(&plain, "x").is_err());

    // A project in a subfolder gets the same subfolder of the worktree.
    let work = create(&repo.join("web"), "feature/login").unwrap();
    let root = std::fs::canonicalize(&base).unwrap();
    let want = crate::config::plain_path(root.join("app-feature-login").join("web"));
    assert_eq!(work, want);
    assert!(work.join("index.txt").is_file());
    assert_eq!(branch(&work).as_deref(), Some("feature/login"));
    assert!(linked_root(&work).is_some());
    assert!(
        linked_root(&repo).is_none(),
        "the main checkout is not linked"
    );
    copy_env(&repo.join("web"), &work);
    assert_eq!(std::fs::read_to_string(work.join(".env")).unwrap(), "KEY=1");

    // The same branch again: the folder is taken.
    assert!(create(&repo, "feature/login").is_err());

    // The new project copies the source's command and commander.
    let mut src = crate::config::Project {
        name: "app".into(),
        path: repo.join("web"),
        command: vec!["claude".into()],
        kind: crate::config::Kind::Agent,
        autostart: true,
        restart_on_crash: false,
        ledger: false,
        reports_to: Some("lead".into()),
        pinned: true,
        worktree: false,
    };
    let taken = src.clone();
    src.name = "app".into();
    let p = project_for(&src, "feature/login", work.clone(), &[taken]);
    assert_eq!(p.name, "app-feature-login");
    assert_eq!(p.command, src.command);
    assert_eq!(p.reports_to.as_deref(), Some("lead"));
    assert!(p.worktree && !p.autostart && !p.pinned);

    // Uncommitted work keeps the worktree; once clean it goes, branch kept.
    std::fs::write(work.join("new.txt"), "draft").unwrap();
    assert!(remove(&work, "x").is_err(), "dirty worktree must stay");
    assert!(work.join("new.txt").is_file());
    std::fs::remove_file(work.join("new.txt")).unwrap();
    std::fs::remove_file(work.join(".env")).unwrap();
    // The agent's work history (ignored by git) is kept in the main checkout.
    crate::ledger::ensure(&work).unwrap();
    std::fs::write(work.join(".squad/log/20261201-auto.md"), "did things").unwrap();
    let gone = remove(&work, "app-feature-login").unwrap();
    assert!(!gone.exists());
    let kept = repo.join(".squad/archive/app-feature-login/log/20261201-auto.md");
    assert_eq!(std::fs::read_to_string(kept).unwrap(), "did things");
    git(
        &repo,
        &[
            "show-ref",
            "--verify",
            "--quiet",
            "refs/heads/feature/login",
        ],
    );

    // An existing branch is checked out rather than made.
    let again = create(&repo, "feature/login").unwrap();
    assert_eq!(branch(&again).as_deref(), Some("feature/login"));
    let _ = remove(&again, "again");
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn head_is_read_without_git() {
    assert_eq!(
        parse_head("ref: refs/heads/feat/x\n").as_deref(),
        Some("feat/x")
    );
    assert_eq!(
        parse_head("0123456789abcdef0123456789abcdef01234567\n").as_deref(),
        Some("0123456")
    );
    assert_eq!(parse_head("garbage"), None);
    let base = super::scratch_dir("head");
    let repo = base.join("r");
    std::fs::create_dir_all(repo.join("sub")).unwrap();
    git(&repo, &["init", "-q", "-b", "trunk"]);
    git(&repo, &["config", "user.email", "t@example.com"]);
    git(&repo, &["config", "user.name", "t"]);
    git(&repo, &["commit", "-q", "--allow-empty", "-m", "init"]);
    // From a subfolder too, and inside a linked worktree (`.git` is a file).
    assert_eq!(head_branch(&repo.join("sub")).as_deref(), Some("trunk"));
    let work = create(&repo, "side").unwrap();
    assert_eq!(head_branch(&work).as_deref(), Some("side"));
    assert_eq!(head_branch(&base.join("nowhere")), None);
    let _ = remove(&work, "side");
    let _ = std::fs::remove_dir_all(&base);
}

/// A repository with one commit on `trunk` and a worktree on `feat`.
fn repo_with_worktree(tag: &str) -> (std::path::PathBuf, std::path::PathBuf, std::path::PathBuf) {
    let base = super::scratch_dir(tag);
    let repo = base.join("r");
    std::fs::create_dir_all(&repo).unwrap();
    git(&repo, &["init", "-q", "-b", "trunk"]);
    git(&repo, &["config", "user.email", "t@example.com"]);
    git(&repo, &["config", "user.name", "t"]);
    // Windows runners default to autocrlf, which would turn checked-out
    // files' LF into CRLF and break the byte-exact checks below.
    git(&repo, &["config", "core.autocrlf", "false"]);
    std::fs::write(repo.join("a.txt"), "one\n").unwrap();
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-qm", "init"]);
    let work = create(&repo, "feat").unwrap();
    (base, repo, work)
}

#[test]
fn merge_back_merges_then_removes_worktree_and_branch() {
    let (base, repo, work) = repo_with_worktree("merge");
    std::fs::write(work.join("b.txt"), "from feat\n").unwrap();
    git(&work, &["add", "."]);
    git(&work, &["commit", "-qm", "feat work"]);
    // Uncommitted work blocks it, and nothing changes.
    std::fs::write(work.join("c.txt"), "draft").unwrap();
    assert!(merge_back_and_remove(&work, "r-feat").is_err());
    assert!(!repo.join("b.txt").exists() && work.exists());
    std::fs::remove_file(work.join("c.txt")).unwrap();
    // squad's own files do not block it.
    crate::ledger::ensure(&work).unwrap();
    let (note, removed) = merge_back_and_remove(&work, "r-feat").unwrap();
    assert!(removed, "{note}");
    assert!(note.contains("Merged feat into trunk"), "{note}");
    assert_eq!(
        std::fs::read_to_string(repo.join("b.txt")).unwrap(),
        "from feat\n"
    );
    assert!(!work.exists());
    let branches = Command::new("git")
        .args(["branch", "--list", "feat"])
        .current_dir(&repo)
        .output()
        .unwrap();
    assert!(branches.stdout.is_empty(), "merged branch deleted");
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn a_conflicting_merge_back_changes_nothing() {
    let (base, repo, work) = repo_with_worktree("conflict");
    std::fs::write(work.join("a.txt"), "feat side\n").unwrap();
    git(&work, &["commit", "-qam", "feat edit"]);
    std::fs::write(repo.join("a.txt"), "trunk side\n").unwrap();
    git(&repo, &["commit", "-qam", "trunk edit"]);
    let err = merge_back(&work).unwrap_err();
    assert!(err.contains("nothing changed"), "{err}");
    assert_eq!(
        std::fs::read_to_string(repo.join("a.txt")).unwrap(),
        "trunk side\n"
    );
    let status = Command::new("git")
        .args(["status", "--porcelain"])
        .current_dir(&repo)
        .output()
        .unwrap();
    assert!(status.stdout.is_empty(), "merge aborted cleanly");
    assert!(work.exists());
    let _ = remove(&work, "x");
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn ignored_files_outlive_the_worktree() {
    let (base, repo, work) = repo_with_worktree("ignored");
    std::fs::write(
        repo.join(".git/info/exclude"),
        "*.db\n.env\n/data/\ntarget/\nbuild\n.squad/\n",
    )
    .unwrap();
    std::fs::write(repo.join(".env"), "KEY=1").unwrap();
    std::fs::write(repo.join("same.db"), "same").unwrap();
    std::fs::write(work.join(".env"), "KEY=2").unwrap();
    std::fs::write(work.join("same.db"), "same").unwrap();
    std::fs::write(work.join("로컬.db"), "rows").unwrap();
    std::fs::write(work.join("build"), "a file, not a folder").unwrap();
    for (dir, file) in [("data/in", "x.bin"), ("target/debug", "big.o")] {
        std::fs::create_dir_all(work.join(dir)).unwrap();
        std::fs::write(work.join(dir).join(file), "x").unwrap();
    }
    remove(&work, "r-feat").unwrap();
    assert!(!work.exists());
    let kept = repo.join(".squad/archive/r-feat/ignored");
    let read = |f: &str| std::fs::read_to_string(kept.join(f)).unwrap();
    assert_eq!(read(".env"), "KEY=2");
    assert_eq!(read("로컬.db"), "rows");
    assert_eq!(read("data/in/x.bin"), "x");
    assert!(kept.join("build").is_file());
    assert!(!kept.join("target").exists(), "build output is not kept");
    assert!(!kept.join("same.db").exists(), "the repository has it");
    assert_eq!(std::fs::read_to_string(repo.join(".env")).unwrap(), "KEY=1");
    let _ = std::fs::remove_dir_all(&base);
}
