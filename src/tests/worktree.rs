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
