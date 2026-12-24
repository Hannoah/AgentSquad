use super::*;

#[test]
fn config_roundtrip() {
    let c = Config {
        projects: vec![Project {
            name: "demo".into(),
            path: PathBuf::from("demo"),
            command: shell(),
            kind: Kind::Agent,
            autostart: false,
            ledger: false,
            reports_to: None,
            pinned: false,
            restart_on_crash: false,
            worktree: false,
        }],
        scrollback: None,
        ..Default::default()
    };
    let decoded: Config = toml::from_str(&toml::to_string(&c).unwrap()).unwrap();
    assert_eq!(decoded.projects[0].name, "demo");
}
#[test]
fn kind_defaults_to_agent() {
    let c: Config =
        toml::from_str("[[projects]]\nname = \"demo\"\npath = \"demo\"\ncommand = [\"sh\"]")
            .unwrap();
    assert_eq!(c.projects[0].kind, Kind::Agent);
}
#[test]
fn kind_parses_service() {
    let c: Config = toml::from_str("[[projects]]\nname = \"api\"\npath = \"api\"\ncommand = [\"node\", \"server.js\"]\nkind = \"service\"").unwrap();
    assert_eq!(c.projects[0].kind, Kind::Service);
}
#[test]
fn kind_from_str() {
    assert_eq!("Service".parse::<Kind>().unwrap(), Kind::Service);
    assert!("bot".parse::<Kind>().is_err());
}
#[test]
fn order_groups_agents_first() {
    let mk = |kind| Project {
        name: "x".into(),
        path: PathBuf::from("x"),
        command: vec!["sh".into()],
        kind,
        autostart: false,
        ledger: false,
        reports_to: None,
        pinned: false,
        restart_on_crash: false,
        worktree: false,
    };
    let ps = vec![mk(Kind::Service), mk(Kind::Agent), mk(Kind::Service)];
    assert_eq!(display_order(&ps), vec![1, 0, 2]);
}
#[test]
fn build_project_validates() {
    let parts = |s: &str| -> Vec<String> { s.split_whitespace().map(str::to_string).collect() };
    let dir = env::temp_dir();
    let dir_str = dir.to_str().unwrap();
    let p = build_project(&[], dir_str, Kind::Service, parts("node server.js")).unwrap();
    assert_eq!(p.kind, Kind::Service);
    assert_eq!(p.name, "node");
    assert_eq!(p.command, vec!["node".to_string(), "server.js".to_string()]);
    // A second agent in the same directory gets a unique name:
    let agent = build_project(&[], dir_str, Kind::Agent, parts("")).unwrap();
    let existing = vec![agent.clone()];
    let second = build_project(&existing, dir_str, Kind::Agent, parts("")).unwrap();
    assert_eq!(second.name, format!("{}-2", agent.name));
    assert_eq!(second.path, agent.path);
    assert!(build_project(&[], "", Kind::Agent, parts("")).is_err());
    assert!(build_project(&[], "C:/definitely/not/here/xyz", Kind::Agent, parts("")).is_err());
    let shell_p = build_project(&[], dir_str, Kind::Agent, parts("   ")).unwrap();
    assert_eq!(shell_p.command, shell());
    // Quoted path (e.g. from Windows "Copy as path") is accepted cleanly:
    let quoted_dir = format!("\"{dir_str}\"");
    let qp = build_project(&[], &quoted_dir, Kind::Agent, parts("")).unwrap();
    assert_eq!(qp.path, shell_p.path);
}
#[test]
fn services_allow_multiple_in_same_directory() {
    let parts = |s: &str| -> Vec<String> { s.split_whitespace().map(str::to_string).collect() };
    let dir = env::temp_dir();
    let dir_str = dir.to_str().unwrap();
    let s1 = build_project(&[], dir_str, Kind::Service, parts("npm run dev")).unwrap();
    assert_eq!(s1.name, "npm");
    assert_eq!(s1.path, plain_path(fs::canonicalize(&dir).unwrap()));
    let existing = [s1.clone()];
    let s2 = build_project(&existing, dir_str, Kind::Service, parts("npm run server")).unwrap();
    assert_eq!(s2.name, "npm-2");
    assert_eq!(s2.path, s1.path);
    let existing_both = [s1.clone(), s2];
    let s3 = build_project(
        &existing_both,
        dir_str,
        Kind::Service,
        parts("python app.py"),
    )
    .unwrap();
    assert_eq!(s3.name, "python");
    assert_eq!(s3.path, s1.path);
}
#[test]
fn service_without_path_uses_current_dir() {
    // Services may skip the path: they run where squad runs, and the
    // project takes its name from the program being served.
    let parts = |s: &str| -> Vec<String> { s.split_whitespace().map(str::to_string).collect() };
    let p = build_project(&[], "", Kind::Service, parts("node server.js")).unwrap();
    assert_eq!(p.kind, Kind::Service);
    assert_eq!(p.name, "node");
    assert_eq!(p.command, vec!["node".to_string(), "server.js".to_string()]);
    assert_eq!(
        p.path,
        plain_path(fs::canonicalize(env::current_dir().unwrap()).unwrap())
    );
    assert!(!p.path.to_string_lossy().starts_with(r"\\?\"));
    // An .exe program names the project without its extension.
    let q = build_project(&[], "", Kind::Service, parts("ollama.exe serve")).unwrap();
    assert_eq!(q.name, "ollama");
    // Agents still require a path.
    assert!(build_project(&[], "", Kind::Agent, parts("claude")).is_err());
}
#[test]
fn filter_matches_name_and_command() {
    let mk = |name: &str, cmd: &[&str], kind| Project {
        name: name.into(),
        path: PathBuf::from("x"),
        command: cmd.iter().map(|s| s.to_string()).collect(),
        kind,
        autostart: false,
        ledger: false,
        reports_to: None,
        pinned: false,
        restart_on_crash: false,
        worktree: false,
    };
    let ps = vec![
        mk("api", &["node", "server.js"], Kind::Service),
        mk("web", &["npm", "run", "dev"], Kind::Agent),
        mk("agent-alpha", &["claude"], Kind::Agent),
    ];
    assert_eq!(apply_filter(&ps, ""), vec![1, 2, 0]);
    assert_eq!(apply_filter(&ps, "api"), vec![0]);
    assert_eq!(apply_filter(&ps, "node"), vec![0]);
    assert_eq!(apply_filter(&ps, "AGENT"), vec![2]);
    assert!(apply_filter(&ps, "zzz").is_empty());
}
#[test]
fn filter_tokens_narrow_by_status_and_kind() {
    let mk = |name: &str, kind| Project {
        name: name.into(),
        path: PathBuf::from("x"),
        command: vec!["sh".into()],
        kind,
        autostart: false,
        ledger: false,
        reports_to: None,
        pinned: false,
        restart_on_crash: false,
        worktree: false,
    };
    let ps = vec![
        mk("api", Kind::Service),
        mk("web", Kind::Agent),
        mk("worker", Kind::Agent),
    ];
    let live = vec![
        FilterLive {
            running: true,
            ..Default::default()
        },
        FilterLive {
            running: true,
            waiting: true,
            ..Default::default()
        },
        FilterLive::default(),
    ];
    // Agents first, then services: order is [1, 2, 0].
    assert_eq!(apply_filter_live(&ps, &live, "is:running"), vec![1, 0]);
    assert_eq!(apply_filter_live(&ps, &live, "IS:STOPPED"), vec![2]);
    assert_eq!(apply_filter_live(&ps, &live, "is:waiting"), vec![1]);
    assert_eq!(
        apply_filter_live(&ps, &live, "is:service is:running"),
        vec![0]
    );
    assert_eq!(apply_filter_live(&ps, &live, "is:agent"), vec![1, 2]);
    assert_eq!(apply_filter_live(&ps, &live, "web is:waiting"), vec![1]);
    assert_eq!(apply_filter_live(&ps, &live, "web is:running"), vec![1]);
    assert!(apply_filter_live(&ps, &live, "worker is:running").is_empty());
    // Unknown is: words stay free text and match nothing here.
    assert!(apply_filter_live(&ps, &live, "is:bogus").is_empty());
    // Without live state, kind tokens still apply and session tokens pass.
    assert_eq!(apply_filter(&ps, "is:service"), vec![0]);
    assert!(apply_filter(&ps, "is:agent api").is_empty());
    assert_eq!(apply_filter(&ps, "is:running"), vec![1, 2, 0]);
}
#[test]
fn plain_path_strips_verbatim_prefix() {
    assert_eq!(
        plain_path(PathBuf::from(r"\\?\C:\work\app")),
        PathBuf::from(r"C:\work\app")
    );
    // UNC shares and ordinary paths are left alone.
    let unc = PathBuf::from(r"\\?\UNC\srv\share");
    assert_eq!(plain_path(unc.clone()), unc);
    assert_eq!(plain_path(PathBuf::from("rel")), PathBuf::from("rel"));
}
#[test]
fn load_from_normalizes_stored_verbatim_paths() {
    let dir = env::temp_dir().join(format!("squad-test-norm-{}", std::process::id()));
    let _ = fs::create_dir_all(&dir);
    let path = dir.join("config.toml");
    let toml_content = r#"
[[projects]]
name = "legacy"
path = "\\\\?\\C:\\work\\app"
command = ["cmd.exe"]
kind = "agent"

[[projects]]
name = "cmd"
path = "C:\\Users\\kornah"
command = ["cmd.exe"]
kind = "service"
"#;
    fs::write(&path, toml_content).unwrap();
    let loaded = load_from(&path).unwrap();
    assert_eq!(loaded.projects[0].path, PathBuf::from(r"C:\work\app"));
    if cfg!(windows) {
        assert_eq!(loaded.projects[0].command, shell());
        assert_eq!(loaded.projects[1].command, shell());
        assert_eq!(loaded.projects[1].name, "kornah");
    }
    let _ = fs::remove_dir_all(&dir);
}
#[test]
fn split_command_honors_quotes() {
    assert_eq!(split_command("node  server.js"), ["node", "server.js"]);
    assert_eq!(
        split_command(r#""C:\Program Files\x.exe" --flag "a b""#),
        [r"C:\Program Files\x.exe", "--flag", "a b"]
    );
    assert_eq!(split_command(r#"echo """#), ["echo", ""]);
    assert!(split_command("   ").is_empty());
}
#[test]
fn relocate_renames_agent_and_followers() {
    let mk = |name: &str, path: &str, kind: Kind, up: Option<&str>| Project {
        name: name.into(),
        path: PathBuf::from(path),
        command: vec!["sh".into()],
        kind,
        autostart: false,
        ledger: false,
        reports_to: up.map(String::from),
        pinned: false,
        restart_on_crash: false,
        worktree: false,
    };
    let mut p = vec![
        mk("old", "/w/old", Kind::Agent, None),
        mk("sub", "/w/sub", Kind::Agent, Some("OLD")),
        mk("fresh", "/w/fresh", Kind::Agent, None),
        mk("node", "/w/old", Kind::Service, None),
    ];
    // A new folder renames the agent and the one reporting to it follows.
    assert_eq!(relocate(&mut p, 0, PathBuf::from("/x/newdir")), "newdir");
    assert_eq!(p[0].path, PathBuf::from("/x/newdir"));
    assert_eq!(p[1].reports_to.as_deref(), Some("newdir"));
    // A clash with another project's name gets a suffix.
    assert_eq!(relocate(&mut p, 0, PathBuf::from("/y/fresh")), "fresh-2");
    assert_eq!(p[1].reports_to.as_deref(), Some("fresh-2"));
    // Same folder name elsewhere keeps the name instead of clashing with itself.
    assert_eq!(relocate(&mut p, 0, PathBuf::from("/z/fresh")), "fresh-2");
    // A service is named after its program, not its folder.
    assert_eq!(relocate(&mut p, 3, PathBuf::from("/q/other")), "node");
    assert_eq!(p[3].path, PathBuf::from("/q/other"));
    // Remote agents keep their remote name instead of `user@vm:`.
    p.push(mk("vm", "user@vm:", Kind::Agent, None));
    assert_eq!(relocate(&mut p, 4, PathBuf::from("user@vm:")), "vm");
    assert_eq!(relocate(&mut p, 4, PathBuf::from("user@vm:app")), "app");
}

#[test]
fn persist_remove_clears_dangling_reports_to() {
    let file = env::temp_dir().join(format!(
        "agentsquad-persist-rm-reports-{}.toml",
        std::process::id()
    ));
    let _ = fs::remove_file(&file);
    let _guard = env_lock();
    let prev = env::var_os("AGENTSQUAD_CONFIG");
    env::set_var("AGENTSQUAD_CONFIG", &file);
    let mk = |name: &str, under: Option<&str>| Project {
        name: name.into(),
        path: PathBuf::from("x"),
        command: vec!["sh".into()],
        kind: Kind::Agent,
        autostart: false,
        ledger: false,
        reports_to: under.map(String::from),
        pinned: false,
        restart_on_crash: false,
        worktree: false,
    };
    save(&Config {
        projects: vec![mk("boss", None), mk("sub", Some("BOSS"))],
        ..Default::default()
    })
    .unwrap();
    persist_remove("boss").unwrap();
    let after = load().unwrap();
    assert_eq!(after.projects.len(), 1);
    assert_eq!(after.projects[0].reports_to, None);
    match prev {
        Some(v) => env::set_var("AGENTSQUAD_CONFIG", v),
        None => env::remove_var("AGENTSQUAD_CONFIG"),
    }
    let _ = fs::remove_file(&file);
}

#[test]
fn atomic_write_bytes_handles_concurrent_threads() {
    let dir = scratch_dir("atomic-concurrent");
    let target = dir.join("shared.json");
    let handles: Vec<_> = (0..8)
        .map(|i| {
            let p = target.clone();
            std::thread::spawn(move || {
                for j in 0..10 {
                    let payload = format!("writer-{i}-iter-{j}\n");
                    atomic_write_bytes(&p, payload.as_bytes(), true).unwrap();
                }
            })
        })
        .collect();
    for h in handles {
        h.join().unwrap();
    }
    let got = fs::read_to_string(&target).unwrap();
    assert!(got.starts_with("writer-") && got.ends_with('\n'), "{got}");
    let _ = fs::remove_dir_all(&dir);
}
#[test]
fn persist_helpers_keep_other_writers_projects() {
    let file = env::temp_dir().join(format!("agentsquad-persist-{}.toml", std::process::id()));
    let mk = |name: &str| Project {
        name: name.into(),
        path: PathBuf::from("x"),
        command: vec!["sh".into()],
        kind: Kind::Agent,
        autostart: false,
        ledger: false,
        reports_to: None,
        pinned: false,
        restart_on_crash: false,
        worktree: false,
    };
    // Single-threaded section: AGENTSQUAD_CONFIG is process-global.
    let _guard = env_lock();
    env::set_var("AGENTSQUAD_CONFIG", &file);
    save_to(
        &Config {
            projects: vec![mk("a"), mk("b")],
            scrollback: None,
            ..Default::default()
        },
        &file,
    )
    .unwrap();
    // Another process registers "c" after we loaded; our remove of "a"
    // and add of "d" must keep it.
    let mut other = load_from(&file).unwrap();
    other.projects.push(mk("c"));
    save_to(&other, &file).unwrap();
    persist_remove("A").unwrap();
    persist_add(&mk("d")).unwrap();
    persist_add(&mk("D")).unwrap();
    let mut clash = mk("d");
    clash.path = PathBuf::from("other-path");
    assert!(
        persist_add(&clash).is_err(),
        "concurrent different project claiming the same name must error"
    );
    persist_pin("C", true).unwrap();
    persist_edit("c", vec!["zsh".into(), "-l".into()], true).unwrap();
    persist_restart_on_crash("C", true).unwrap();
    assert!(
        load_from(&file)
            .unwrap()
            .projects
            .iter()
            .find(|p| p.name == "c")
            .unwrap()
            .restart_on_crash,
        "auto-restart flag saved"
    );
    assert!(persist_restart_on_crash("nobody", true).is_err());
    let after = load_from(&file).unwrap().projects;
    let names: Vec<String> = after.iter().map(|p| p.name.clone()).collect();
    let c = after.iter().find(|p| p.name == "c").unwrap();
    assert!(
        c.pinned && c.autostart && c.command == ["zsh", "-l"],
        "pin and edit saved"
    );
    assert!(persist_pin("nobody", true).is_err());
    // Saving the edit form renames an agent whose name drifted from its
    // folder, even when the path is unchanged.
    let dir = scratch_dir("edit-rename");
    fs::create_dir_all(dir.join("realname")).unwrap();
    let (folder, _) = resolve_dir(dir.join("realname").to_str().unwrap()).unwrap();
    let mut drifted = mk("oldname");
    drifted.path = folder;
    save_to(
        &Config {
            projects: vec![drifted],
            ..Default::default()
        },
        &file,
    )
    .unwrap();
    let mut app = crate::app::App::new(load_from(&file).unwrap(), None);
    app.open_edit();
    app.save_edit();
    assert_eq!(app.cfg.projects[0].name, "realname", "{}", app.add.err);
    assert_eq!(load_from(&file).unwrap().projects[0].name, "realname");
    let _ = fs::remove_dir_all(&dir);
    env::remove_var("AGENTSQUAD_CONFIG");
    std::fs::remove_file(&file).ok();
    assert_eq!(names, ["b", "c", "d"]);
}
#[test]
fn restart_on_crash_roundtrips_and_defaults_off() {
    let on: Config = toml::from_str(
        "[[projects]]\nname = \"api\"\npath = \"api\"\ncommand = [\"node\", \"server.js\"]\nkind = \"service\"\nrestart_on_crash = true\n",
    )
    .unwrap();
    assert!(on.projects[0].restart_on_crash);
    let plain: Config =
        toml::from_str("[[projects]]\nname = \"a\"\npath = \"a\"\ncommand = [\"sh\"]").unwrap();
    assert!(!plain.projects[0].restart_on_crash);
    // `false` is skipped on serialize, like the other flags.
    assert!(!toml::to_string(&plain)
        .unwrap()
        .contains("restart_on_crash"));
}

#[test]
fn sanitize_chrome_drops_controls_but_keeps_text() {
    assert_eq!(sanitize_chrome_line("a\u{1b}]0;pwned\u{7}b"), "a]0;pwnedb");
    assert_eq!(sanitize_chrome_line("한글 OK-123_-. "), "한글 OK-123_-. ");
    assert_eq!(sanitize_chrome_line("a\nb\tc"), "abc");
    assert_eq!(
        sanitize_chrome_text("line1\nline2\u{1b}[2K"),
        "line1\nline2[2K"
    );
    assert_eq!(sanitize_chrome_text("a\r\nb"), "a\nb");
}

#[test]
fn remove_unregisters_project() {
    // `Delete` removes the selected project with confirmation, whether
    // or not it holds a session.
    let mk = |name: &str| Project {
        name: name.into(),
        path: PathBuf::from("x"),
        command: vec!["sh".into()],
        kind: Kind::Agent,
        autostart: false,
        ledger: false,
        reports_to: None,
        pinned: false,
        restart_on_crash: false,
        worktree: false,
    };
    let mut projects = vec![mk("a"), mk("b")];
    let mut slots: Vec<Option<u8>> = vec![None, Some(1)];
    assert_eq!(
        remove_project(&mut projects, &mut slots, 1).map(|p| p.name),
        Some("b".to_string())
    );
    assert_eq!(projects.len(), 1);
    assert_eq!(slots.len(), 1);
    assert!(remove_project(&mut projects, &mut slots, 5).is_none());
    assert_eq!(projects.len(), 1);
    let text: String = confirm_remove_lines("b")
        .iter()
        .flat_map(|l| l.spans.iter().map(|s| s.content.as_ref()))
        .collect();
    assert!(text.contains('b'), "remove modal names the project");
    assert!(text.contains('y') && text.contains("removes"));
}
#[test]
fn remove_persists_to_config_file() {
    // A TUI removal must survive a restart: write with the real saver,
    // read back with the real loader, and confirm the project is gone.
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    let file = std::env::temp_dir().join(format!(
        "agentsquad-remove-test-{}-{}.toml",
        std::process::id(),
        n
    ));
    let mk = |name: &str| Project {
        name: name.into(),
        path: PathBuf::from("x"),
        command: vec!["sh".into()],
        kind: Kind::Agent,
        autostart: false,
        ledger: false,
        reports_to: None,
        pinned: false,
        restart_on_crash: false,
        worktree: false,
    };
    let config = Config {
        projects: vec![mk("a"), mk("b")],
        scrollback: None,
        ..Default::default()
    };
    save_to(&config, &file).unwrap();
    let mut loaded = load_from(&file).unwrap();
    assert_eq!(loaded.projects.len(), 2);
    let mut slots: Vec<Option<u8>> = vec![None, None];
    let removed = remove_project(&mut loaded.projects, &mut slots, 0).unwrap();
    assert_eq!(removed.name, "a");
    save_to(&loaded, &file).unwrap();
    let reread = load_from(&file).unwrap();
    assert_eq!(reread.projects.len(), 1);
    assert_eq!(reread.projects[0].name, "b");
    std::fs::remove_file(&file).ok();
}
#[test]
fn merge_appends_missing_projects() {
    let mk = |name: &str| Project {
        name: name.into(),
        path: PathBuf::from("/tmp"),
        command: vec!["sh".into()],
        kind: Kind::Agent,
        autostart: false,
        ledger: false,
        reports_to: None,
        pinned: false,
        restart_on_crash: false,
        worktree: false,
    };
    let mut c = Config {
        projects: vec![mk("a")],
        scrollback: None,
        ..Default::default()
    };
    let mut sessions: Vec<Option<Session>> = vec![None];
    merge_projects(
        &mut c,
        &mut sessions,
        Config {
            projects: vec![mk("a"), mk("B")],
            scrollback: None,
            ..Default::default()
        },
    );
    assert_eq!(c.projects.len(), 2);
    assert_eq!(sessions.len(), 2);
    assert_eq!(c.projects[1].name, "B");
    // Idempotent: a second merge adds nothing.
    merge_projects(
        &mut c,
        &mut sessions,
        Config {
            projects: vec![mk("A"), mk("b")],
            scrollback: None,
            ..Default::default()
        },
    );
    assert_eq!(c.projects.len(), 2);
    assert_eq!(sessions.len(), 2);
}

#[test]
fn shell_defaults_to_powershell_on_windows() {
    let sh = shell();
    assert!(!sh.is_empty());
    if cfg!(windows) {
        let lower = sh[0].to_ascii_lowercase();
        assert!(
            lower == "pwsh.exe" || lower == "powershell.exe",
            "expected PowerShell default on Windows, got {sh:?}"
        );
        assert!(is_bare_shell(&sh));
    }
    assert!(is_shell_program("cmd.exe"));
    assert!(is_shell_program("powershell.exe"));
    assert!(is_shell_program("pwsh"));
    assert!(!is_shell_program("jarvis.exe"));
    assert!(!is_shell_program("claude"));
}

#[test]
fn service_naming_looks_through_shells_and_live_foreground() {
    let parts = |s: &str| -> Vec<String> { split_command(s) };
    // `cmd /c jarvis --serve` extracts `jarvis` instead of `cmd`.
    assert_eq!(
        program_name(&parts("cmd.exe /c jarvis --serve")).as_deref(),
        Some("jarvis")
    );
    assert_eq!(
        program_name(&parts("powershell.exe -NoLogo -Command \"jarvis start\"")).as_deref(),
        Some("jarvis")
    );
    // A bare shell has no program name, so a service falls back to directory name
    // until a foreground process is launched inside it.
    assert_eq!(program_name(&parts("cmd.exe")), None);
    assert_eq!(program_name(&parts("powershell.exe -NoLogo")), None);

    let p = Project {
        name: "my-dir".into(),
        path: PathBuf::from("C:/work/my-dir"),
        command: vec!["powershell.exe".into(), "-NoLogo".into()],
        kind: Kind::Service,
        autostart: false,
        ledger: false,
        reports_to: None,
        pinned: false,
        restart_on_crash: false,
        worktree: false,
    };
    assert_eq!(live_name(&p, None), "my-dir");
    assert_eq!(live_name(&p, Some("jarvis")), "jarvis");
    assert_eq!(live_pane_title(&p, Some("jarvis")), "jarvis");

    // Foreground process tree lookup skips shells/conhost and picks the real app.
    let mut table = ProcTable::default();
    table.children.insert(100, vec![101, 102]);
    table.children.insert(102, vec![103]);
    table.names.insert(100, "powershell.exe".into());
    table.names.insert(101, "conhost.exe".into());
    table.names.insert(102, "cmd.exe".into());
    table.names.insert(103, "jarvis.exe".into());
    assert_eq!(foreground_name(100, &table).as_deref(), Some("jarvis"));
}

#[test]
fn legacy_migrations_run_once() {
    let dir = env::temp_dir().join(format!("squad-test-once-{}", std::process::id()));
    let _ = fs::create_dir_all(&dir);
    let path = dir.join("config.toml");
    let body = r#"
[[projects]]
name = "keep"
path = "work/keep"
command = ["cmd.exe"]
kind = "agent"
"#;
    // Unversioned file: migrated and stamped, so the stamp survives a save.
    fs::write(&path, body).unwrap();
    let old = load_from(&path).unwrap();
    assert_eq!(old.version, CONFIG_VERSION);
    if cfg!(windows) {
        assert_eq!(old.projects[0].command, shell());
    }
    // Stamped file: a deliberate `cmd.exe` is left alone.
    fs::write(&path, format!("version = {CONFIG_VERSION}\n{body}")).unwrap();
    let kept = load_from(&path).unwrap();
    assert_eq!(kept.projects[0].command, ["cmd.exe"]);
    save_to(&kept, &path).unwrap();
    assert_eq!(load_from(&path).unwrap().projects[0].command, ["cmd.exe"]);
    let _ = fs::remove_dir_all(&dir);
}
#[test]
fn interpreters_are_named_by_their_script() {
    let node = r#""C:\Program Files\nodejs\node.exe" C:\Users\me\AppData\Roaming\npm/node_modules/jarvis-cli/dist/cli.js start"#;
    assert_eq!(script_label("node", node).as_deref(), Some("jarvis-cli"));
    let scoped = r"node C:\x\node_modules\@acme\tool\bin.js";
    assert_eq!(script_label("node", scoped).as_deref(), Some("tool"));
    assert_eq!(
        script_label("node", "node --inspect server.js").as_deref(),
        Some("server")
    );
    assert_eq!(
        script_label("python", "python -u app.py").as_deref(),
        Some("app")
    );
    // Real programs keep their own name; a bare interpreter has no script.
    assert_eq!(script_label("ollama", "ollama serve"), None);
    assert_eq!(script_label("node", "node"), None);
}
#[test]
#[cfg(all(windows, target_pointer_width = "64"))]
fn command_line_reads_a_live_process() {
    let me = command_line(std::process::id()).expect("own command line");
    assert!(me.to_ascii_lowercase().contains("squad"), "got {me}");
}
#[test]
fn empty_command_errors_instead_of_panicking() {
    let p = Project {
        name: "x".into(),
        path: env::current_dir().unwrap(),
        command: vec![],
        kind: Kind::Agent,
        autostart: false,
        ledger: false,
        reports_to: None,
        pinned: false,
        restart_on_crash: false,
        worktree: false,
    };
    let err = Session::spawn(&p, 24, 80)
        .err()
        .expect("must fail")
        .to_string();
    assert!(err.contains("empty command"), "{err}");
}
#[test]
fn save_to_leaves_no_temp_file() {
    let dir = env::temp_dir().join(format!("squad-save-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("config.toml");
    save_to(&Config::default(), &file).unwrap();
    let names: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    std::fs::remove_dir_all(&dir).ok();
    assert_eq!(names, ["config.toml"]);
}

#[test]
fn autostart_and_bell_config_roundtrip() {
    let text = r#"
bell = false
[[projects]]
name = "a"
path = "."
command = ["x"]
autostart = true
[[projects]]
name = "b"
path = "."
command = ["x"]
"#;
    let c: Config = toml::from_str(text).unwrap();
    assert_eq!(c.bell, Some(false));
    assert!(c.projects[0].autostart && !c.projects[1].autostart);
    let out = toml::to_string(&c).unwrap();
    assert_eq!(out.matches("autostart").count(), 1, "false is not written");
    let again: Config = toml::from_str(&out).unwrap();
    assert!(again.projects[0].autostart && again.bell == Some(false));
    assert!(Config::default().bell.is_none());
}

#[test]
#[cfg(unix)]
fn add_preview_name_handles_unix_paths() {
    let none: Vec<String> = Vec::new();
    assert_eq!(
        preview_name(&[], r#" "/work/my-app/" "#, Kind::Agent, &none),
        Some("my-app".into())
    );
}
#[test]
#[cfg(windows)] // Windows path syntax
fn add_preview_name_matches_what_gets_registered() {
    let mk = |name: &str| Project {
        name: name.into(),
        path: PathBuf::from("x"),
        command: vec!["x".into()],
        kind: Kind::Agent,
        autostart: false,
        ledger: false,
        reports_to: None,
        pinned: false,
        restart_on_crash: false,
        worktree: false,
    };
    let existing = vec![mk("node")];
    let none: Vec<String> = Vec::new();
    assert_eq!(
        preview_name(&existing, r#" "C:\work\my-app\" "#, Kind::Agent, &none),
        Some("my-app".into())
    );
    assert_eq!(preview_name(&existing, "", Kind::Agent, &none), None);
    assert_eq!(preview_name(&existing, ".", Kind::Agent, &none), None);
    let node = vec!["node".to_string(), "server.js".to_string()];
    assert_eq!(
        preview_name(&existing, "", Kind::Service, &node),
        Some("node-2".into()),
        "services get a unique program name"
    );
}

#[test]
fn filter_matches_path_too() {
    let mk = |name: &str, path: &str| Project {
        name: name.into(),
        path: PathBuf::from(path),
        command: vec!["claude".into()],
        kind: Kind::Agent,
        autostart: false,
        ledger: false,
        reports_to: None,
        pinned: false,
        restart_on_crash: false,
        worktree: false,
    };
    let projects = vec![mk("web", "/work/my-api"), mk("other", "/work/site")];
    assert_eq!(apply_filter(&projects, "my-api"), vec![0]);
    assert_eq!(apply_filter(&projects, "web"), vec![0]);
}

#[test]
fn startup_selection_prefers_explicit_then_last_then_first() {
    let mk = |name: &str, kind| Project {
        name: name.into(),
        path: PathBuf::from("x"),
        command: vec!["x".into()],
        kind,
        autostart: false,
        ledger: false,
        reports_to: None,
        pinned: false,
        restart_on_crash: false,
        worktree: false,
    };
    // Config order: svc, a1, a2. Sidebar order: agents first, so a1, a2, svc.
    let projects = vec![
        mk("svc", Kind::Service),
        mk("a1", Kind::Agent),
        mk("a2", Kind::Agent),
    ];
    let order = display_order(&projects);
    assert_eq!(start_selection(&projects, &order, None, None), 0);
    assert_eq!(start_selection(&projects, &order, None, Some("A2")), 1);
    assert_eq!(start_selection(&projects, &order, None, Some("svc")), 2);
    assert_eq!(
        start_selection(&projects, &order, Some(1), Some("svc")),
        0,
        "explicit wins"
    );
    assert_eq!(
        start_selection(&projects, &order, None, Some("gone")),
        0,
        "removed project"
    );
}

#[test]
fn chain_of_command_orders_ranks_and_briefs() {
    // One folder, so all of them share the same default commander.
    let mk = |name: &str, under: Option<&str>| Project {
        name: name.into(),
        path: PathBuf::from("/w"),
        command: vec!["claude".into()],
        kind: Kind::Agent,
        autostart: false,
        ledger: false,
        reports_to: under.map(Into::into),
        pinned: false,
        restart_on_crash: false,
        worktree: false,
    };
    // Registered out of rank order: company, soldier, platoon.
    let p = vec![
        mk("company", None),
        mk("soldier", Some("platoon")),
        mk("platoon", Some("company")),
    ];
    assert_eq!(display_order(&p), vec![0, 2, 1], "commander before reports");
    assert_eq!(rank_prefix(&p, 0), "★ ");
    assert_eq!(rank_prefix(&p, 2), "└─★ ");
    assert_eq!(rank_prefix(&p, 1), "  └── ");
    assert_eq!(superior(&p, 1), Some(2));
    assert_eq!(subordinates(&p, 0), vec![2]);
    assert!(check_superior(&p, Kind::Agent, "COMPANY").is_ok());
    assert!(check_superior(&p, Kind::Service, "company").is_err());
    assert!(check_superior(&p, Kind::Agent, "nobody").is_err());
    // A hand-edited loop neither hangs nor drops agents.
    let looped = vec![mk("a", Some("b")), mk("b", Some("a"))];
    assert_eq!(display_order(&looped).len(), 2);
    let _ = rank_prefix(&looped, 0);
    let line = crate::ledger::brief_line("platoon", Some("company"), &["soldier"]);
    assert!(line.contains("commander is \"company\"") && line.contains("soldier"));
    assert!(!line.contains('\n'));
}

#[test]
fn orders_reach_every_depth_below_a_commander() {
    let mk = |name: &str, under: Option<&str>| Project {
        name: name.into(),
        path: PathBuf::from("/tmp"),
        command: vec!["claude".into()],
        kind: Kind::Agent,
        autostart: false,
        ledger: false,
        reports_to: under.map(Into::into),
        pinned: false,
        restart_on_crash: false,
        worktree: false,
    };
    let p = vec![
        mk("company", None),
        mk("platoon", Some("company")),
        mk("soldier", Some("platoon")),
        mk("other", None),
    ];
    assert_eq!(all_subordinates(&p, 0), vec![1, 2]);
    assert_eq!(all_subordinates(&p, 1), vec![2]);
    assert!(all_subordinates(&p, 3).is_empty());
    let looped = vec![mk("a", Some("b")), mk("b", Some("a"))];
    assert_eq!(all_subordinates(&looped, 0), vec![1]);
}

fn agent_in(name: &str, dir: &str, under: Option<&str>) -> Project {
    Project {
        name: name.into(),
        path: PathBuf::from(dir),
        command: vec!["claude".into()],
        kind: Kind::Agent,
        autostart: false,
        ledger: false,
        reports_to: under.map(Into::into),
        pinned: false,
        restart_on_crash: false,
        worktree: false,
    }
}

#[test]
fn an_agent_becomes_a_commander_when_another_attaches() {
    let mut p = vec![
        agent_in("lead", "/work/app", None),
        agent_in("helper", "/work/app", None),
        agent_in("solo", "/work/other", None),
    ];
    assert!(!is_commander(&p, 0), "alone, nobody is under it");
    assert!(!is_commander(&p, 2));
    p[1].reports_to = Some("lead".into());
    assert!(is_commander(&p, 0), "a commander once an agent attaches");
    assert!(!is_commander(&p, 1));
    assert!(!is_commander(&p, 2), "other folders are unaffected");
}

#[test]
fn second_agent_in_a_folder_stays_independent() {
    let dir = scratch_dir("founder");
    let d = dir.to_str().unwrap();
    let first = build_project(&[], d, Kind::Agent, vec![]).unwrap();
    assert_eq!(first.reports_to, None);
    let second = build_project(std::slice::from_ref(&first), d, Kind::Agent, vec![]).unwrap();
    assert_eq!(second.reports_to, None);
}

#[test]
fn reassignment_refuses_loops_and_non_agents() {
    let p = vec![
        agent_in("a", "/a", None),
        agent_in("b", "/b", Some("a")),
        agent_in("c", "/c", Some("b")),
    ];
    assert_eq!(check_reassign(&p, "c", "A").as_deref(), Ok("a"));
    assert!(
        check_reassign(&p, "a", "c").is_err(),
        "a under its own subordinate"
    );
    assert!(check_reassign(&p, "b", "b").is_err(), "under itself");
    assert!(check_reassign(&p, "c", "nobody").is_err());
    assert!(check_reassign(&p, "ghost", "a").is_err());
}

#[test]
fn rank_prefix_draws_branches_and_pipes() {
    let p = vec![
        agent_in("boss", "/w", None),
        agent_in("one", "/w", Some("boss")),
        agent_in("kid", "/w", Some("one")),
        agent_in("two", "/w", Some("boss")),
    ];
    assert_eq!(rank_prefix(&p, 0), "★ ");
    assert_eq!(rank_prefix(&p, 1), "├─★ ");
    assert_eq!(
        rank_prefix(&p, 2),
        "│ └── ",
        "pipe while a later sibling exists"
    );
    assert_eq!(rank_prefix(&p, 3), "└── ");
}

#[test]
fn roster_lists_the_chain_of_command() {
    let dir = scratch_dir("roster");
    std::fs::create_dir_all(dir.join(".squad")).unwrap();
    let d = dir.to_str().unwrap();
    let p = vec![
        agent_in("lead", d, None),
        agent_in("helper", d, Some("lead")),
    ];
    crate::ledger::write_rosters(&p);
    let text = std::fs::read_to_string(dir.join(".squad/ROSTER.md")).unwrap();
    assert!(
        text.contains("- **lead** (commander), commands helper"),
        "{text}"
    );
    assert!(text.contains("- **helper**, reports to lead"), "{text}");
    // A folder without a ledger gets no file.
    let bare = scratch_dir("roster-bare");
    crate::ledger::write_rosters(&[agent_in("x", bare.to_str().unwrap(), None)]);
    assert!(!bare.join(".squad").exists());
}

#[test]
fn joining_a_commander_turns_the_ledger_on_for_both() {
    let mut p = vec![
        agent_in("lead", "/w", None),
        agent_in("a", "/w", Some("lead")),
        agent_in("loner", "/x", None),
    ];
    enable_chain_ledger(&mut p, 1);
    assert!(p[0].ledger && p[1].ledger, "agent and its commander");
    assert!(!p[2].ledger, "others keep their setting");
    // A commander-less agent changes nothing, and nothing is ever turned off.
    enable_chain_ledger(&mut p, 2);
    assert!(!p[2].ledger);
    p[1].reports_to = None;
    enable_chain_ledger(&mut p, 1);
    assert!(p[0].ledger && p[1].ledger);
}
#[test]
fn pinned_projects_list_first_within_their_group() {
    let mk = |name: &str, kind, pinned| Project {
        name: name.into(),
        path: PathBuf::from("x"),
        command: vec!["sh".into()],
        kind,
        autostart: false,
        ledger: false,
        reports_to: None,
        pinned,
        restart_on_crash: false,
        worktree: false,
    };
    let ps = vec![
        mk("a", Kind::Agent, false),
        mk("b", Kind::Agent, true),
        mk("svc1", Kind::Service, false),
        mk("svc2", Kind::Service, true),
    ];
    // Agents stay above services; inside each group the pinned one leads.
    assert_eq!(display_order(&ps), vec![1, 0, 3, 2]);
}
#[test]
fn join_command_round_trips_through_split_command() {
    for parts in [
        vec!["claude".to_string()],
        vec!["npm".into(), "run".into(), "dev".into()],
        vec!["C:/Program Files/x.exe".into(), "a b".into(), "".into()],
        vec!["sh".into(), "-c".into(), r#"echo "hi there""#.into()],
        vec!['"'.to_string(), r#""x"#.into(), r#"a"b"#.into()],
        vec![r"C:\My Dir\".into(), "next".into()],
    ] {
        assert_eq!(split_command(&join_command(&parts)), parts);
    }
}

#[test]
fn create_missing_dir_makes_nested_folders_and_spares_existing() {
    let base = scratch_dir("create");
    let deep = base.join("a").join("b");
    create_missing_dir(deep.to_str().unwrap()).unwrap();
    assert!(deep.is_dir());
    create_missing_dir(deep.to_str().unwrap()).unwrap(); // existing: no-op
    create_missing_dir("  ").unwrap(); // blank: no-op
    let file = base.join("f");
    std::fs::write(&file, b"x").unwrap();
    create_missing_dir(file.to_str().unwrap()).unwrap(); // a file is left alone
    assert!(file.is_file());
}

#[test]
fn shared_lessons_folder_keeps_an_edited_readme() {
    let dir = scratch_dir("lessons").join("memory");
    crate::knowledge::ensure_at(&dir).unwrap();
    let readme = dir.join("README.md");
    assert!(fs::read_to_string(&readme)
        .unwrap()
        .contains("**Generality** (must)"));
    // A person's edit to the rules survives the next ensure.
    fs::write(&readme, "my rules").unwrap();
    fs::write(dir.join("20261127T061200Z-pty-race.md"), "# x").unwrap();
    crate::knowledge::ensure_at(&dir).unwrap();
    assert_eq!(fs::read_to_string(&readme).unwrap(), "my rules");
    let names: Vec<String> = crate::ledger::list_entries(&dir)
        .into_iter()
        .map(|(n, _)| n)
        .collect();
    assert_eq!(
        names,
        ["README.md", "20261127T061200Z-pty-race.md"],
        "rules first, then newest"
    );
    let note = crate::knowledge::brief_note(&dir);
    assert!(note.contains(&dir.display().to_string()) && !note.contains('\n'));
}

#[test]
fn lessons_index_lists_titles_and_searches_bodies() {
    let dir = scratch_dir("lessons-index").join("memory");
    crate::knowledge::ensure_at(&dir).unwrap();
    assert!(crate::knowledge::index(&dir, "").contains("(none)"));
    fs::write(
        dir.join("20261128T010000Z-pty.md"),
        "# ConPTY 크기 변경은 첫 출력 뒤에\n\n**Lesson**: wait for output before resize\n",
    )
    .unwrap();
    fs::write(
        dir.join("20261128T020000Z-git.md"),
        "\u{feff}# git exclude beats gitignore\n",
    )
    .unwrap();
    let all = crate::knowledge::index(&dir, "");
    assert!(all.contains("- 20261128T010000Z-pty.md: ConPTY 크기 변경은 첫 출력 뒤에"));
    assert!(all.contains("2 in") && !all.contains("- README"), "{all}");
    assert!(
        all.contains("git.md: git exclude beats gitignore"),
        "a BOM does not hide the title: {all}"
    );
    assert!(
        !all.contains("wait for output"),
        "bodies stay out of the index"
    );
    // A word in the body finds the lesson, case-insensitively.
    let hit = crate::knowledge::index(&dir, "RESIZE");
    assert!(
        hit.contains("1 of 2") && hit.contains("pty.md") && !hit.contains("git.md"),
        "{hit}"
    );
    // The hook output is ASCII-only JSON that still decodes to the Korean title.
    let json = crate::knowledge::session_start_json(&dir, "");
    assert!(json.is_ascii());
    let v = crate::json::parse(&json).unwrap();
    let ctx = v
        .get("hookSpecificOutput")
        .and_then(|h| h.get("additionalContext"));
    let Some(crate::json::JsonValue::String(ctx)) = ctx else {
        panic!("{json}");
    };
    assert!(ctx.contains("크기 변경"), "{ctx}");
}

#[test]
fn agent_clis_are_told_from_other_programs() {
    for p in [
        "claude",
        "Claude.exe",
        r"C:\tools\codex.cmd",
        "agy",
        "gemini",
    ] {
        assert!(crate::config::is_agent_cli(p), "{p}");
    }
    for p in ["powershell.exe", "vim", "node", "npm", ""] {
        assert!(!crate::config::is_agent_cli(p), "{p}");
    }
}

#[test]
fn lessons_block_goes_into_global_instructions_once() {
    use crate::knowledge::{install_global_at, upsert_block, BLOCK_START};
    let root = scratch_dir("lessons-global");
    let memory = root.join("memory");
    let codex = root.join("codex").join("AGENTS.md");
    let agy = root.join("gemini").join("AGENTS.md");
    fs::create_dir_all(codex.parent().unwrap()).unwrap();
    fs::create_dir_all(agy.parent().unwrap()).unwrap();
    fs::write(&codex, "# My rules\r\n\r\nBe terse.\r\n").unwrap();
    let targets = vec![codex.clone(), agy.clone()];
    assert_eq!(install_global_at(&targets, &memory).len(), 2);
    let text = fs::read_to_string(&codex).unwrap();
    assert!(
        text.starts_with("# My rules\r\n\r\nBe terse.\r\n\r\n<!-- agentsquad"),
        "{text:?}"
    );
    assert!(
        text.contains("squad lessons") && !text.replace("\r\n", "").contains('\n'),
        "CRLF kept"
    );
    assert!(fs::read_to_string(&agy).unwrap().starts_with(BLOCK_START));
    // A file that is not UTF-8 (PowerShell 5.1 `>` writes UTF-16) is left
    // alone, never replaced by the block alone.
    let utf16 = root.join("utf16").join("AGENTS.md");
    fs::create_dir_all(utf16.parent().unwrap()).unwrap();
    let raw = [0xFF, 0xFE, b'B', 0, b'e', 0, b'\n', 0];
    fs::write(&utf16, raw).unwrap();
    assert!(install_global_at(std::slice::from_ref(&utf16), &memory).is_empty());
    assert_eq!(fs::read(&utf16).unwrap(), raw);
    // Already current: nothing is rewritten, and the block never doubles.
    assert!(install_global_at(&targets, &memory).is_empty());
    let moved = install_global_at(&targets, &root.join("elsewhere"));
    assert_eq!(moved.len(), 2, "a new path refreshes the block");
    let text = fs::read_to_string(&codex).unwrap();
    assert_eq!(text.matches(BLOCK_START).count(), 1);
    assert!(text.contains("elsewhere") && text.contains("Be terse."));
    // Text after the block survives a refresh.
    let s = upsert_block(
        "a\n<!-- agentsquad:lessons:start -->\nold\n<!-- agentsquad:lessons:end -->\nb\n",
        "NEW",
    );
    assert_eq!(s, "a\nNEW\nb\n");
}
#[test]
fn remote_folders_run_over_ssh() {
    // scp-style folders are remote; drive letters and plain paths are not.
    assert_eq!(
        remote(std::path::Path::new("azureuser@10.0.0.4:~/app")),
        Some(("azureuser@10.0.0.4", "~/app"))
    );
    assert_eq!(
        remote(std::path::Path::new("me@mac.local:")),
        Some(("me@mac.local", ""))
    );
    assert_eq!(remote(std::path::Path::new(r"C:\work\app")), None);
    assert_eq!(remote(std::path::Path::new("C:/work/app")), None);
    assert_eq!(remote(std::path::Path::new("./a:b")), None);
    assert_eq!(remote(std::path::Path::new("work/app")), None);
    assert_eq!(remote(std::path::Path::new("-oProxyCommand=id:app")), None);
    assert_eq!(remote(std::path::Path::new("user@-host:~/app")), None);
    assert!(validate_server_addr("-oProxyCommand=id").is_err());
    assert!(validate_server_addr("user@-host").is_err());

    let ssh = |h: &str| {
        vec![
            "ssh".to_string(),
            "-t".to_string(),
            "--".to_string(),
            h.to_string(),
        ]
    };
    // Default shell: the remote login shell, in the folder.
    let mut want = ssh("vm");
    want.push("cd ~'/my app' && exec \"$SHELL\" -l".into());
    assert_eq!(remote_command("vm", "~/my app", &shell()), want);
    // A program, no folder: run it in the login folder.
    let mut want = ssh("vm");
    want.push("claude".into());
    assert_eq!(remote_command("vm", "", &["claude".to_string()]), want);
    // No folder, default shell: plain interactive ssh.
    assert_eq!(remote_command("vm", "", &shell()), ssh("vm"));
    let mut want = ssh("vm");
    want.push(r"cd '/srv/it'\''s' && claude".into());
    assert_eq!(
        remote_command("vm", "/srv/it's", &["claude".to_string()]),
        want
    );

    // Registered as typed, named after the folder (or host), no ledger.
    let a = build_project(&[], "azureuser@vm:~/app", Kind::Agent, vec![]).unwrap();
    assert_eq!(a.name, "app");
    assert!(!a.has_ledger());
    let m = build_project(&[], "me@mac.local:", Kind::Agent, vec![]).unwrap();
    assert_eq!(m.name, "mac.local");
    assert_eq!(
        preview_name(&[], "me@mac.local:", Kind::Agent, &[]).as_deref(),
        Some("mac.local")
    );
    create_missing_dir("me@mac.local:~/x").unwrap(); // nothing made locally
    assert!(!std::path::Path::new("me@mac.local:~").exists());
}

#[test]
fn test_model_rejects_control_chars_and_unsafe_gemini_model() {
    use crate::models::{test_model, ModelEntry, Provider};
    let bad_token = ModelEntry {
        name: "t".into(),
        provider: Provider::Anthropic,
        model: "claude-sonnet-4-5".into(),
        endpoint: String::new(),
        token: "sk-123\nX-Injected: evil".into(),
    };
    assert!(test_model(&bad_token).is_err());

    let bad_gemini = ModelEntry {
        name: "g".into(),
        provider: Provider::Gemini,
        model: "gemini-2.5-pro?key=evil".into(),
        endpoint: String::new(),
        token: String::new(),
    };
    assert!(test_model(&bad_gemini).is_err());
}

#[test]
fn remote_command_keeps_each_argument_literal() {
    let cmd: Vec<String> = [
        "bash",
        "-c",
        r#"echo "$HOME"; ls"#,
        "a;b",
        "it's",
        "~/my dir",
        "",
    ]
    .map(String::from)
    .to_vec();
    assert_eq!(
        remote_command("vm", "", &cmd).last().unwrap(),
        r#"bash -c 'echo "$HOME"; ls' 'a;b' 'it'\''s' ~/'my dir' ''"#
    );
}

#[test]
fn saving_over_an_unparsable_file_is_refused() {
    let file = scratch_dir("broken-vault").join("env.toml");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    let broken = "[[vars]]\nkey = \"KEEP\"\nvalue = \"oops\n";
    std::fs::write(&file, broken).unwrap();
    let empty = crate::envvault::EnvVault::default();
    assert!(crate::envvault::save_env_to(&empty, &file).is_err());
    assert_eq!(std::fs::read_to_string(&file).unwrap(), broken);
}
