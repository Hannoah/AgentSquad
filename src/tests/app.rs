use super::*;
use crate::app::{
    auto_restart_due, crash_log_needs_rotation, App, GHit, GSearch, VaultKindState, VaultModal,
    VaultTarget, AUTO_RESTART_MAX_TRIES, CRASH_LOG_MAX_BYTES,
};
use crossterm::event::{MouseButton, MouseEvent, MouseEventKind};
use ratatui::{backend::TestBackend, layout::Size};

fn proj(name: &str, path: &str, cmd: &[&str]) -> Project {
    Project {
        name: name.into(),
        path: PathBuf::from(path),
        command: cmd.iter().map(|s| s.to_string()).collect(),
        kind: Kind::Agent,
        autostart: false,
        ledger: false,
        reports_to: None,
        pinned: false,
        restart_on_crash: false,
        worktree: false,
    }
}

fn key(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::NONE)
}

fn mouse(kind: MouseEventKind, col: u16, row: u16) -> MouseEvent {
    MouseEvent {
        kind,
        column: col,
        row,
        modifiers: KeyModifiers::NONE,
    }
}

#[test]
fn manager_navigation_filter_preserves_selection_and_renders() {
    let cfg = Config {
        projects: vec![
            proj("alpha", "/tmp/a", &["claude"]),
            proj("beta", "/tmp/b", &["claude"]),
            proj("gamma", "/tmp/c", &["claude"]),
        ],
        ..Default::default()
    };
    let mut app = App::new(cfg, None);
    let mut term = Terminal::new(TestBackend::new(100, 30)).unwrap();
    term.draw(|f| app.draw(f)).unwrap();

    // Move down to `beta`, jump with `3` to `gamma`, filter to `beta`, then Esc keeps `beta`.
    app.on_key(key(KeyCode::Char('j')), 27, 70);
    assert_eq!(app.selected, 1);
    app.on_key(key(KeyCode::Char('3')), 27, 70);
    assert_eq!(app.selected, 2);

    app.on_key(key(KeyCode::Char('/')), 27, 70);
    assert_eq!(app.mode, Mode::Filter);
    for c in "beta".chars() {
        app.on_key(key(KeyCode::Char(c)), 27, 70);
    }
    assert_eq!(app.order, vec![1]);
    app.on_key(key(KeyCode::Enter), 27, 70);
    assert_eq!(app.mode, Mode::Manager);

    app.on_key(key(KeyCode::Esc), 27, 70);
    assert!(app.filter_buf.is_empty());
    assert_eq!(app.order, vec![0, 1, 2]);
    assert_eq!(app.selected, 1, "dropping filter keeps selected project");

    // Draw in Help mode as well to ensure no layout panics.
    app.on_key(key(KeyCode::Char('?')), 27, 70);
    assert_eq!(app.mode, Mode::Help);
    term.draw(|f| app.draw(f)).unwrap();
}

#[test]
fn add_form_error_keeps_existing_filter() {
    let cfg = Config {
        projects: vec![
            proj("alpha", "/tmp/a", &["claude"]),
            proj("beta", "/tmp/b", &["claude"]),
        ],
        ..Default::default()
    };
    let mut app = App::new(cfg, None);
    app.on_key(key(KeyCode::Char('/')), 27, 70);
    for c in "beta".chars() {
        app.on_key(key(KeyCode::Char(c)), 27, 70);
    }
    app.on_key(key(KeyCode::Enter), 27, 70);
    assert_eq!(app.order, vec![1]);

    // Open Add, press Enter on blank path (invalid for Agent), then Esc.
    app.on_key(key(KeyCode::Char('a')), 27, 70);
    assert_eq!(app.mode, Mode::Add);
    app.on_key(key(KeyCode::Enter), 27, 70);
    assert!(!app.add.err.is_empty());
    app.on_key(key(KeyCode::Esc), 27, 70);
    assert_eq!(app.mode, Mode::Manager);
    assert_eq!(app.filter_buf.as_str(), "beta");
    assert_eq!(app.order, vec![1]);
}

#[test]
fn edit_form_preserves_custom_bare_shell_command_and_blocks_move_while_starting() {
    let custom_shell = if cfg!(windows) {
        vec!["cmd.exe".into(), "/k".into()]
    } else {
        vec!["bash".into(), "-l".into()]
    };
    let mut p = proj("demo", "/tmp/demo", &[]);
    p.command = custom_shell.clone();
    let cfg = Config {
        projects: vec![p],
        ..Default::default()
    };
    let mut app = App::new(cfg, None);
    app.open_edit();
    assert_eq!(
        app.add.cmd.as_str(),
        join_command(&custom_shell),
        "custom bare-shell flags are kept instead of replaced by default shell"
    );

    // Moving a project whose session is starting is blocked cleanly.
    let dir = scratch_dir("edit-starting");
    app.add.path.set(dir.to_str().unwrap());
    app.add.state = crate::pathpick::PathState::Folder;
    app.starting.insert("demo".into(), Vec::new());
    app.save_edit();
    assert!(app.add.err.contains("still starting"), "{}", app.add.err);
    assert_eq!(app.mode, Mode::Add);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn confirm_update_outside_click_dismisses_and_stays_closed() {
    let mut app = App::new(Config::default(), None);
    app.update_offer = Some("v9.9.9".into());
    app.pump();
    assert!(
        !app.confirm_update,
        "pump must not auto-open update confirm"
    );
    app.on_key(key(KeyCode::Char('U')), 27, 70);
    assert!(app.confirm_update);

    let area = Size::new(100, 30);
    let mut term = Terminal::new(TestBackend::new(area.width, area.height)).unwrap();
    term.draw(|f| app.draw(f)).unwrap();

    // Click top-left corner outside the centered modal.
    app.on_mouse(
        mouse(MouseEventKind::Down(MouseButton::Left), 0, 0),
        area,
        27,
        70,
    );
    app.on_mouse(
        mouse(MouseEventKind::Up(MouseButton::Left), 0, 0),
        area,
        27,
        70,
    );
    assert!(!app.confirm_update);
    assert!(app.update_offer.is_none());

    app.pump();
    assert!(!app.confirm_update, "must not reopen on next pump");
}

#[test]
fn zoom_mode_defers_pane_focus_until_mouseup_so_drag_stays_aligned() {
    let dir = scratch_dir("zoom-drag");
    let mut p = proj("demo", dir.to_str().unwrap(), &[]);
    p.command = shell();
    let cfg = Config {
        projects: vec![p],
        ..Default::default()
    };
    let mut app = App::new(cfg, None);
    let s = Session::spawn(&app.cfg.projects[0], 24, 70).unwrap();
    app.sessions[0] = Some(s);
    app.zoom = true;

    let area = Size::new(100, 30);
    let mut term = Terminal::new(TestBackend::new(area.width, area.height)).unwrap();
    term.draw(|f| app.draw(f)).unwrap();
    let orig_pane = app.pane_rect;
    let col = orig_pane.x + 2;
    let row = orig_pane.y + 2;

    // Drag inside pane while zoom is enabled in Manager mode: Focus waits until Up (and only if no drag).
    app.on_mouse(
        mouse(MouseEventKind::Down(MouseButton::Left), col, row),
        area,
        27,
        70,
    );
    assert_eq!(app.mode, Mode::Manager);
    assert!(app.sel.is_some());
    term.draw(|f| app.draw(f)).unwrap();
    assert_eq!(app.pane_rect, orig_pane);

    app.on_mouse(
        mouse(MouseEventKind::Drag(MouseButton::Left), col + 4, row),
        area,
        27,
        70,
    );
    assert_eq!(app.mode, Mode::Manager);

    // A plain click (no drag) focuses the session on MouseUp.
    app.sel = None;
    app.on_mouse(
        mouse(MouseEventKind::Down(MouseButton::Left), col, row),
        area,
        27,
        70,
    );
    app.on_mouse(
        mouse(MouseEventKind::Up(MouseButton::Left), col, row),
        area,
        27,
        70,
    );
    assert_eq!(app.mode, Mode::Focus);

    drop(app);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn manual_stop_records_work_history_and_timer_phase_change_marks_dirty() {
    let dir = scratch_dir("stop-history");
    let mut p = proj("demo", dir.to_str().unwrap(), &[]);
    p.command = if cfg!(windows) {
        vec![
            "cmd.exe".into(),
            "/d".into(),
            "/c".into(),
            "timeout /t 20 /nobreak".into(),
        ]
    } else {
        vec!["sh".into(), "-c".into(), "sleep 20".into()]
    };
    let cfg = Config {
        projects: vec![p],
        ..Default::default()
    };
    let mut app = App::new(cfg, None);
    let mut s = Session::spawn(&app.cfg.projects[0], 24, 80).unwrap();
    s.work_started = Some(std::time::SystemTime::now() - Duration::from_secs(10));
    s.last_phase = AgentPhase::Working;
    app.sessions[0] = Some(s);

    // Timer expiry (e.g. phase returns to Idle/Done) marks dirty even when no new bytes arrive.
    app.dirty = false;
    app.pump();
    assert!(app.dirty, "phase change alone must mark dirty");

    // Stop mid-task writes a history entry.
    let mut s2 = Session::spawn(&app.cfg.projects[0], 24, 80).unwrap();
    s2.work_started = Some(std::time::SystemTime::now() - Duration::from_secs(10));
    s2.parser.process(b"working on task\r\n");
    app.sessions[0] = Some(s2);
    app.stop_slot(0, "stopped by user");
    crate::history::flush(Duration::from_secs(10));
    let entries = crate::ledger::sitreps(&dir);
    assert!(
        entries.iter().any(|(n, _)| crate::history::is_auto(n)),
        "stop_slot recorded work history: {entries:?}"
    );
    drop(app);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn stopped_project_card_zoom_badge_and_tab_complete_work() {
    let mut lead = proj("lead", "/tmp/lead", &["claude"]);
    let mut sub = proj("worker", "/tmp/worker", &["claude"]);
    sub.reports_to = Some("lead".into());
    let mut peer = proj("reviewer", "/tmp/rev", &["claude"]);
    peer.autostart = true;
    let cfg = Config {
        projects: vec![lead.clone(), sub, peer],
        ..Default::default()
    };
    let mut app = App::new(cfg, None);
    let mut term = Terminal::new(TestBackend::new(100, 30)).unwrap();
    term.draw(|f| app.draw(f)).unwrap();

    // Stopped project renders its info card in the right pane.
    let buf_str = |t: &Terminal<TestBackend>| -> String {
        let b = t.backend().buffer();
        (0..b.area.height)
            .map(|y| {
                (0..b.area.width)
                    .map(|x| b[(x, y)].symbol())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n")
    };
    let screen = buf_str(&term);
    assert!(screen.contains("Folder"), "{screen}");
    assert!(screen.contains("Command"), "{screen}");

    // Zoom badge shows in Focus mode when zoom is toggled on.
    app.zoom = true;
    app.mode = Mode::Focus;
    term.draw(|f| app.draw(f)).unwrap();
    assert!(buf_str(&term).contains("ZOOM"));

    // Tab-completing superior excludes self and subordinates (no loops) and cycles valid candidates.
    app.mode = Mode::Manager;
    app.selected = 0; // lead (has subordinate `worker`)
    app.on_key(key(KeyCode::Char('u')), 27, 70);
    assert_eq!(app.mode, Mode::Send);
    app.on_key(key(KeyCode::Tab), 27, 70);
    assert_eq!(
        app.send_buf.as_str(),
        "reviewer",
        "only non-looping agent `reviewer` is valid for `lead`"
    );

    // Tab completion also works on Reports to in the Add form.
    app.on_key(key(KeyCode::Esc), 27, 70);
    app.on_key(key(KeyCode::Char('a')), 27, 70);
    app.add.field = 4;
    app.add.under.set("wo");
    app.on_key(key(KeyCode::Tab), 27, 70);
    assert_eq!(app.add.under.as_str(), "worker");

    // Long add_err wraps inside the modal without panicking.
    app.add.err = "x".repeat(120);
    term.draw(|f| app.draw(f)).unwrap();

    // Memory monitor & History popups draw cleanly.
    app.on_key(key(KeyCode::Esc), 27, 70);
    app.on_key(key(KeyCode::Char('M')), 27, 70);
    assert!(app.procs.is_some());
    term.draw(|f| app.draw(f)).unwrap();
    let mem_screen = buf_str(&term);
    assert!(mem_screen.contains("RAM") && mem_screen.contains("Process"));

    // Press `r` to refresh memory monitor while keeping selection intact.
    app.on_key(key(KeyCode::Char('r')), 27, 70);
    assert!(app.procs.is_some());
    app.on_key(key(KeyCode::Esc), 27, 70);

    // History popup renders both auto and SITREP entries cleanly.
    let hist_dir = scratch_dir("hist-ui");
    crate::ledger::ensure(&hist_dir).unwrap();
    fs::write(
        hist_dir.join(".squad/log/20261108T061200Z-auto.md"),
        "auto body",
    )
    .unwrap();
    fs::write(
        hist_dir.join(".squad/log/20261108T061300Z-sitrep.md"),
        "sitrep body",
    )
    .unwrap();
    lead.path = hist_dir.clone();
    app.cfg.projects[0] = lead;
    app.selected = 0;
    app.on_key(key(KeyCode::Char('h')), 27, 70);
    assert!(app.history.is_some());
    term.draw(|f| app.draw(f)).unwrap();
    let hist_screen = buf_str(&term);
    assert!(hist_screen.contains("History: lead (2)"));

    // `/` filters the entry list: typing narrows, Enter keeps, Esc clears.
    app.on_key(key(KeyCode::Char('/')), 27, 70);
    for c in "auto".chars() {
        app.on_key(key(KeyCode::Char(c)), 27, 70);
    }
    term.draw(|f| app.draw(f)).unwrap();
    let narrowed = buf_str(&term);
    assert!(
        narrowed.contains("(1/2"),
        "filtered count shows: {narrowed:?}"
    );
    assert!(
        !narrowed.contains("sitrep"),
        "other entries hide: {narrowed:?}"
    );
    app.on_key(key(KeyCode::Enter), 27, 70);
    assert!(app.history.is_some(), "Enter keeps the kept filter");
    // Reopening `/` and escaping restores the full list; Esc then closes.
    app.on_key(key(KeyCode::Char('/')), 27, 70);
    for c in "qqq".chars() {
        app.on_key(key(KeyCode::Char(c)), 27, 70);
    }
    term.draw(|f| app.draw(f)).unwrap();
    assert!(buf_str(&term).contains("(0/2"), "no entry matches `qqq`");
    app.on_key(key(KeyCode::Esc), 27, 70);
    term.draw(|f| app.draw(f)).unwrap();
    assert!(buf_str(&term).contains("History: lead (2)"));
    app.on_key(key(KeyCode::Esc), 27, 70);
    assert!(app.history.is_none(), "idle Esc closes the popup");
    drop(app);
    let _ = fs::remove_dir_all(&hist_dir);
}

#[test]
fn crash_log_rotates_past_its_cap() {
    assert!(!crash_log_needs_rotation(0));
    assert!(!crash_log_needs_rotation(CRASH_LOG_MAX_BYTES));
    assert!(crash_log_needs_rotation(CRASH_LOG_MAX_BYTES + 1));
}

#[test]
fn global_search_lists_sessions_and_jumps() {
    let cfg = Config {
        projects: vec![
            proj("alpha", "/tmp/a", &["claude"]),
            proj("beta", "/tmp/b", &["claude"]),
        ],
        ..Default::default()
    };
    let mut app = App::new(cfg, None);
    let mut term = Terminal::new(TestBackend::new(100, 30)).unwrap();
    let screen = |t: &Terminal<TestBackend>| -> String {
        let b = t.backend().buffer();
        (0..b.area.height)
            .map(|y| {
                (0..b.area.width)
                    .map(|x| b[(x, y)].symbol())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n")
    };
    // `G` opens an empty overlay explaining itself; Esc closes it.
    app.on_key(key(KeyCode::Char('G')), 27, 70);
    assert!(app.gsearch.is_some());
    term.draw(|f| app.draw(f)).unwrap();
    assert!(screen(&term).contains("Find in all sessions"));
    // Typing with no sessions running stays empty without panicking.
    for c in "x".chars() {
        app.on_key(key(KeyCode::Char(c)), 27, 70);
    }
    term.draw(|f| app.draw(f)).unwrap();
    assert!(screen(&term).contains("No matches anywhere"));
    // Enter with no hits keeps the popup open; Esc closes it.
    app.on_key(key(KeyCode::Enter), 27, 70);
    assert!(app.gsearch.is_some());
    app.on_key(key(KeyCode::Esc), 27, 70);
    assert!(app.gsearch.is_none());

    // Fabricated hits render with counts; clicking a new row picks it,
    // clicking the picked row jumps with the query loaded.
    app.on_key(key(KeyCode::Char('G')), 27, 70);
    app.gsearch = Some(GSearch {
        query: {
            let mut q = LineInput::new();
            q.set("boom");
            q
        },
        hits: vec![GHit { pi: 0, count: 1 }, GHit { pi: 1, count: 2 }],
        sel: 0,
        top: 0,
        vis_rows: std::cell::Cell::new(10),
    });
    term.draw(|f| app.draw(f)).unwrap();
    let rendered = screen(&term);
    assert!(rendered.contains("boom"), "query shows: {rendered:?}");
    assert!(rendered.contains("2 matches"), "counts show: {rendered:?}");
    let area = Size::new(100, 30);
    let pop = gsearch_popup(area.into(), 2);
    // Row 0 (pop.y + 1) is the query input; second hit row is pop.y + 3.
    app.on_mouse(
        mouse(
            MouseEventKind::Down(MouseButton::Left),
            pop.x + 2,
            pop.y + 3,
        ),
        area,
        27,
        70,
    );
    app.on_mouse(
        mouse(MouseEventKind::Up(MouseButton::Left), pop.x + 2, pop.y + 3),
        area,
        27,
        70,
    );
    assert!(app.gsearch.is_some(), "picking a new row keeps it open");
    assert_eq!(app.gsearch.as_ref().unwrap().sel, 1);
    app.on_mouse(
        mouse(
            MouseEventKind::Down(MouseButton::Left),
            pop.x + 2,
            pop.y + 3,
        ),
        area,
        27,
        70,
    );
    app.on_mouse(
        mouse(MouseEventKind::Up(MouseButton::Left), pop.x + 2, pop.y + 3),
        area,
        27,
        70,
    );
    assert!(app.gsearch.is_none(), "clicking the picked row jumps");
    assert_eq!(app.selected, 1, "jump selects `beta`");
}

#[test]
fn crashed_services_restart_up_to_five_times_then_stop() {
    use std::time::Duration;
    assert!(auto_restart_due(0, Duration::from_secs(6)));
    assert!(!auto_restart_due(0, Duration::from_secs(4)));
    assert!(!auto_restart_due(
        AUTO_RESTART_MAX_TRIES,
        Duration::from_secs(600)
    ));

    fn crashed(name: &str, kind: Kind, flag: bool, dir: &std::path::Path) -> (Config, Session) {
        let command: Vec<String> = if cfg!(windows) {
            vec!["cmd".into(), "/c".into(), "exit".into(), "3".into()]
        } else {
            vec!["sh".into(), "-c".into(), "exit 3".into()]
        };
        let p = Project {
            name: name.into(),
            path: dir.to_path_buf(),
            command,
            kind,
            autostart: false,
            ledger: false,
            reports_to: None,
            pinned: false,
            restart_on_crash: flag,
            worktree: false,
        };
        let mut s = Session::spawn(&p, 24, 80).unwrap();
        for _ in 0..100 {
            s.update();
            if !s.status.is_running() {
                break;
            }
            thread::sleep(Duration::from_millis(20));
        }
        assert!(
            matches!(s.status, SessionStatus::Exited(_)) && s.status.needs_attention(),
            "the fixture session must crash, got {}",
            s.status
        );
        (
            Config {
                projects: vec![p],
                ..Default::default()
            },
            s,
        )
    }
    let dir = scratch_dir("autorestart");

    // A cooled-down streak schedules a restart on the next pump.
    let (cfg, s) = crashed("flaky", Kind::Service, true, &dir);
    let mut app = App::new(cfg, None);
    app.sessions[0] = Some(s);
    app.auto_restarts.insert(
        "flaky".into(),
        (0, Instant::now() - Duration::from_secs(30)),
    );
    app.pane = (24, 80);
    app.pump();
    assert!(app.starting.contains_key("flaky"), "crash restarts");
    assert_eq!(app.auto_restarts.get("flaky").map(|(t, _)| *t), Some(1));
    assert!(
        app.message.0.contains("auto-restart #1"),
        "{}",
        app.message.0
    );
    // A second pump while still starting must NOT wipe the crash streak.
    app.pump();
    assert_eq!(app.auto_restarts.get("flaky").map(|(t, _)| *t), Some(1));
    drop(app);

    // A capped streak stays dead and says so once.
    let (cfg, s) = crashed("flaky", Kind::Service, true, &dir);
    let mut app = App::new(cfg, None);
    app.sessions[0] = Some(s);
    app.auto_restarts.insert(
        "flaky".into(),
        (
            AUTO_RESTART_MAX_TRIES,
            Instant::now() - Duration::from_secs(30),
        ),
    );
    app.pane = (24, 80);
    app.pump();
    assert!(
        !app.starting.contains_key("flaky"),
        "capped streak stays dead"
    );
    assert!(
        app.message.0.contains("Gave up"),
        "says why: {}",
        app.message.0
    );
    drop(app);

    // Opted-out services never restart.
    let (cfg, s) = crashed("plain", Kind::Service, false, &dir);
    let mut app = App::new(cfg, None);
    app.sessions[0] = Some(s);
    app.auto_restarts.insert(
        "plain".into(),
        (0, Instant::now() - Duration::from_secs(30)),
    );
    app.pane = (24, 80);
    app.pump();
    assert!(!app.starting.contains_key("plain"));
    drop(app);

    // Agents never restart, even when flagged.
    let (cfg, s) = crashed("helper", Kind::Agent, true, &dir);
    let mut app = App::new(cfg, None);
    app.sessions[0] = Some(s);
    app.auto_restarts.insert(
        "helper".into(),
        (0, Instant::now() - Duration::from_secs(30)),
    );
    app.pane = (24, 80);
    app.pump();
    assert!(!app.starting.contains_key("helper"));
    drop(app);

    // A removed project's capped streak goes with it: it never lands on
    // the project that takes its place in the list.
    let (cfg, s) = crashed("flaky", Kind::Service, true, &dir);
    let mut app = App::new(cfg, None);
    app.sessions[0] = Some(s);
    app.auto_restarts
        .insert("removed".into(), (AUTO_RESTART_MAX_TRIES, Instant::now()));
    app.pane = (24, 80);
    app.pump();
    assert!(!app.auto_restarts.contains_key("removed"));
    assert_eq!(app.auto_restarts.get("flaky").map(|(t, _)| *t), Some(0));
    assert!(!app.message.0.contains("Gave up"), "{}", app.message.0);
    drop(app);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn ui_ux_context_menu_nav_attention_jump_service_add_and_80col_pane() {
    // 1. Empty pane left-click opens Add form.
    let mut empty = App::new(Config::default(), None);
    let mut term80 = Terminal::new(TestBackend::new(80, 24)).unwrap();
    let area80 = Size::new(80, 24);
    term80.draw(|f| empty.draw(f)).unwrap();
    empty.on_mouse(
        mouse(MouseEventKind::Down(MouseButton::Left), 45, 10),
        area80,
        24,
        54,
    );
    empty.on_mouse(
        mouse(MouseEventKind::Up(MouseButton::Left), 45, 10),
        area80,
        24,
        54,
    );
    assert_eq!(empty.mode, Mode::Add);

    // 2. Service Add form includes Auto-restart (10), skips Reports-to (4) on Tab/Down, and reaches Env (5), Skills (6), Tools (7).
    empty.add.kind = Kind::Service;
    empty.add.field = 3; // Autostart
    empty.on_key(key(KeyCode::Tab), 24, 54);
    assert_eq!(
        empty.add.field, 10,
        "Tab from Autostart on Service goes to Auto-restart"
    );
    empty.on_key(key(KeyCode::Tab), 24, 54);
    assert_eq!(
        empty.add.field, 5,
        "Tab from Auto-restart on Service skips Reports-to and goes to Env"
    );
    empty.on_key(key(KeyCode::Tab), 24, 54);
    assert_eq!(empty.add.field, 6, "Tab from Env goes to Skills");
    empty.on_key(key(KeyCode::Tab), 24, 54);
    assert_eq!(empty.add.field, 7, "Tab from Skills goes to Tools");
    empty.on_key(key(KeyCode::Tab), 24, 54);
    assert_eq!(empty.add.field, 8, "Tab from Tools goes to References");
    empty.on_key(key(KeyCode::Tab), 24, 54);
    assert_eq!(empty.add.field, 9, "Tab from References wraps to Server");
    empty.on_key(key(KeyCode::Tab), 24, 54);
    assert_eq!(empty.add.field, 0, "Tab from Server goes to Path");
    empty.on_key(key(KeyCode::BackTab), 24, 54);
    assert_eq!(empty.add.field, 9, "BackTab from Path goes to Server");
    empty.on_key(key(KeyCode::BackTab), 24, 54);
    assert_eq!(
        empty.add.field, 8,
        "BackTab from Server wraps to References"
    );
    empty.on_key(key(KeyCode::BackTab), 24, 54);
    assert_eq!(empty.add.field, 7, "BackTab from References goes to Tools");
    empty.on_key(key(KeyCode::BackTab), 24, 54);
    assert_eq!(empty.add.field, 6, "BackTab from Tools goes to Skills");
    empty.on_key(key(KeyCode::BackTab), 24, 54);
    assert_eq!(empty.add.field, 5, "BackTab from Skills goes to Env");
    empty.on_key(key(KeyCode::BackTab), 24, 54);
    assert_eq!(
        empty.add.field, 10,
        "BackTab from Env on Service goes to Auto-restart"
    );
    empty.on_key(key(KeyCode::BackTab), 24, 54);
    assert_eq!(
        empty.add.field, 3,
        "BackTab from Auto-restart on Service skips Reports-to to Autostart"
    );
    term80.draw(|f| empty.draw(f)).unwrap();

    // 3. Context menu keyboard navigation (Down/j/Up/k wrapping + Enter executes selection).
    let dir = scratch_dir("ux-suite");
    crate::ledger::ensure(&dir).unwrap();
    fs::write(dir.join(".squad/log/20261108T061300Z-sitrep.md"), "sitrep").unwrap();
    let mut p0 = proj("alpha", dir.to_str().unwrap(), &["claude"]);
    p0.ledger = true;
    let p1 = proj("beta", dir.to_str().unwrap(), &["claude"]);
    let cfg = Config {
        projects: vec![p0, p1],
        ..Default::default()
    };
    let mut app = App::new(cfg, None);
    app.context_menu = Some(0);
    app.context_sel = 0;
    app.on_key(key(KeyCode::Up), 24, 54);
    assert_eq!(
        app.context_sel, 13,
        "Up wraps to last stopped menu item (Remove project)"
    );
    app.on_key(key(KeyCode::Char('j')), 24, 54);
    assert_eq!(app.context_sel, 0, "j wraps back to first item");
    // Item index 10 on stopped menu is History.
    for _ in 0..10 {
        app.on_key(key(KeyCode::Down), 24, 54);
    }
    assert_eq!(app.context_sel, 10);
    app.on_key(key(KeyCode::Enter), 24, 54);
    assert!(app.context_menu.is_none());
    assert!(
        app.history.is_some(),
        "Enter executed selected item (History)"
    );
    app.on_key(key(KeyCode::Esc), 24, 54);

    // 4. Filter mode allows left-clicking a sidebar row to exit Filter and select it.
    app.selected = 0;
    app.on_key(key(KeyCode::Char('/')), 24, 54);
    assert_eq!(app.mode, Mode::Filter);
    term80.draw(|f| app.draw(f)).unwrap();
    app.on_mouse(
        mouse(MouseEventKind::Down(MouseButton::Left), 4, 3),
        area80,
        24,
        54,
    );
    app.on_mouse(
        mouse(MouseEventKind::Up(MouseButton::Left), 4, 3),
        area80,
        24,
        54,
    );
    assert_eq!(app.mode, Mode::Manager);
    assert_eq!(app.selected, 1);

    // 5. Tab in Manager mode jumps to project needing attention (failed or running).
    let mut bad = Session::spawn(
        &Project {
            command: if cfg!(windows) {
                vec!["cmd.exe".into(), "/c".into(), "exit 1".into()]
            } else {
                vec!["sh".into(), "-c".into(), "exit 1".into()]
            },
            ..app.cfg.projects[0].clone()
        },
        24,
        54,
    )
    .unwrap();
    bad.status = crate::session::SessionStatus::Exited(1);
    app.sessions[0] = Some(bad);
    app.selected = 1;
    app.on_key(key(KeyCode::Tab), 24, 54);
    assert_eq!(app.selected, 0, "Tab jumps to Failed project");

    // 6. 80x24 pane renders scroll_note in split view and ZOOM when zoomed.
    app.mode = Mode::Focus;
    app.zoom = false;
    app.selected = 0;
    if let Some(s) = app.sessions[0].as_mut() {
        s.status = crate::session::SessionStatus::Running;
        for i in 0..40 {
            s.parser.process(format!("line {i}\r\n").as_bytes());
        }
        s.parser.screen_mut().set_scrollback(4);
    }
    term80.draw(|f| app.draw(f)).unwrap();
    let buf_to_string = |t: &Terminal<TestBackend>| -> String {
        let b = t.backend().buffer();
        (0..b.area.height)
            .map(|y| {
                (0..b.area.width)
                    .map(|x| b[(x, y)].symbol())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n")
    };
    let screen80 = buf_to_string(&term80);
    assert!(
        screen80.contains("↑4 · Shift+End"),
        "80-col split terminal shows scroll_note in bottom border:\n{screen80}"
    );
    app.zoom = true;
    term80.draw(|f| app.draw(f)).unwrap();
    let screen80_zoom = buf_to_string(&term80);
    assert!(
        screen80_zoom.contains("ZOOM"),
        "80-col terminal shows ZOOM:\n{screen80_zoom}"
    );

    drop(app);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn env_vault_registers_shares_and_applies_to_project_dotenv() {
    let _guard = env_lock();
    let dir = scratch_dir("env-modal-e2e");
    let proj_a = dir.join("agent-a");
    let proj_b = dir.join("agent-b");
    fs::create_dir_all(&proj_a).unwrap();
    fs::create_dir_all(&proj_b).unwrap();
    let env_file = dir.join("env.toml");

    // Isolate the vault path from the user's real env.toml without touching AGENTSQUAD_CONFIG.
    env::set_var("AGENTSQUAD_ENV", &env_file);

    let cfg = Config {
        projects: vec![
            proj("agent-a", proj_a.to_str().unwrap(), &["claude"]),
            proj("agent-b", proj_b.to_str().unwrap(), &["claude"]),
        ],
        ..Default::default()
    };
    let mut app = App::new(cfg, None);
    let mut term = Terminal::new(TestBackend::new(100, 30)).unwrap();

    // Open Environment Variable via `E` on agent-a.
    app.selected = 0;
    app.on_key(key(KeyCode::Char('E')), 27, 70);
    assert!(app.vault_modal.as_ref().is_some_and(VaultModal::is_env));
    // Vault is empty, so inline editor opens on Key automatically.
    for ch in "SHARED_API_KEY".chars() {
        app.on_key(key(KeyCode::Char(ch)), 27, 70);
    }
    app.on_key(key(KeyCode::Tab), 27, 70);
    for ch in "secret-12345".chars() {
        app.on_key(key(KeyCode::Char(ch)), 27, 70);
    }
    app.on_key(key(KeyCode::Enter), 27, 70);
    assert_eq!(app.env_vault.vars.len(), 1);
    assert_eq!(app.env_vault.vars[0].key, "SHARED_API_KEY");
    assert!(app.sync_form.is_some(), "the first secret offers sync");
    app.on_key(key(KeyCode::Char('n')), 27, 70);
    assert!(app.sync_form.is_none() && app.vault_modal.is_some());
    assert!(!crate::secretsync::should_offer(&env_file), "remembered");
    // Newly created entry is persisted & auto-checked; Enter writes agent-a/.env.
    term.draw(|f| app.draw(f)).unwrap();
    app.on_key(key(KeyCode::Enter), 27, 70);
    assert!(app.vault_modal.is_none());
    let dotenv_a = fs::read_to_string(proj_a.join(".env")).unwrap();
    assert!(
        dotenv_a.contains("SHARED_API_KEY=secret-12345"),
        "{dotenv_a}"
    );

    // Switch to agent-b, open `E`, verify shared entry is reusable without retyping, pick with Space, apply.
    app.selected = 1;
    app.on_key(key(KeyCode::Char('E')), 27, 70);
    assert!(!app.vault_modal.as_ref().unwrap().has_editor());
    app.on_key(key(KeyCode::Char(' ')), 27, 70);
    app.on_key(key(KeyCode::Enter), 27, 70);
    let dotenv_b = fs::read_to_string(proj_b.join(".env")).unwrap();
    assert!(
        dotenv_b.contains("SHARED_API_KEY=secret-12345"),
        "{dotenv_b}"
    );

    // Reopening shows assigned keys checked; unchecking removes only that
    // key, leaving vars that are not in the vault alone.
    fs::write(proj_b.join(".env"), format!("{dotenv_b}LOCAL_ONLY=1\n")).unwrap();
    app.on_key(key(KeyCode::Char('E')), 27, 70);
    assert!(app
        .vault_modal
        .as_ref()
        .unwrap()
        .picked
        .contains("SHARED_API_KEY"));
    app.on_key(key(KeyCode::Char(' ')), 27, 70);
    term.draw(|f| app.draw(f)).unwrap();
    app.on_key(key(KeyCode::Enter), 27, 70);
    assert!(app.vault_modal.is_none());
    let unassigned = fs::read_to_string(proj_b.join(".env")).unwrap();
    assert_eq!(unassigned, "LOCAL_ONLY=1\n");
    assert!(app.message.0.contains("-1 removed"), "{}", app.message.0);
    // Enter with nothing changed writes nothing.
    app.on_key(key(KeyCode::Char('E')), 27, 70);
    app.on_key(key(KeyCode::Enter), 27, 70);
    assert_eq!(
        fs::read_to_string(proj_b.join(".env")).unwrap(),
        "LOCAL_ONLY=1\n"
    );

    // Also test selecting from Add modal's Env (.env) field (field 5).
    app.on_key(key(KeyCode::Char('a')), 27, 70);
    assert_eq!(app.mode, Mode::Add);
    app.add.field = 5;
    app.on_key(key(KeyCode::Char(' ')), 27, 70);
    assert!(app.vault_modal.as_ref().is_some_and(VaultModal::is_env));
    app.on_key(key(KeyCode::Char(' ')), 27, 70);
    app.on_key(key(KeyCode::Enter), 27, 70);
    assert!(app.vault_modal.is_none());
    assert!(app.add.env.contains("SHARED_API_KEY"));
    term.draw(|f| app.draw(f)).unwrap();
    let proj_c = dir.join("agent-c");
    fs::create_dir_all(&proj_c).unwrap();
    assert_eq!(app.apply_add_env(&proj_c), Ok(Some((1, 0))));
    let dotenv_c = fs::read_to_string(proj_c.join(".env")).unwrap();
    assert!(
        dotenv_c.contains("SHARED_API_KEY=secret-12345"),
        "{dotenv_c}"
    );

    // Verify wants_ascii_ime toggles accurately across shortcut vs text-entry modes.
    app.mode = Mode::Manager;
    assert!(app.wants_ascii_ime());
    app.mode = Mode::Focus;
    assert!(!app.wants_ascii_ime());
    app.mode = Mode::Send;
    assert!(!app.wants_ascii_ime());
    app.mode = Mode::Filter;
    assert!(!app.wants_ascii_ime());
    app.mode = Mode::Add;
    app.add.field = 0; // Path text field
    assert!(!app.wants_ascii_ime());
    app.add.field = 1; // Kind toggle
    assert!(app.wants_ascii_ime());
    app.add.field = 5; // Env picker field
    assert!(app.wants_ascii_ime());
    app.on_key(key(KeyCode::Esc), 27, 70);
    app.on_key(key(KeyCode::Char('ㅁ')), 27, 70); // Hangul 'ㅁ' -> 'a' (Add)
    assert_eq!(app.mode, Mode::Add);

    // Once the vault has entries, adding more is a visible row below the list.
    app.on_key(key(KeyCode::Esc), 27, 70);
    app.on_key(key(KeyCode::Char('E')), 27, 70);
    let before = app.env_vault.vars.len();
    assert!(before > 0 && !app.vault_modal.as_ref().unwrap().has_editor());
    term.draw(|f| app.draw(f)).unwrap();
    let screen: String = term
        .backend()
        .buffer()
        .content()
        .iter()
        .map(|c| c.symbol())
        .collect();
    assert!(screen.contains("+ New secret"), "add row is shown");
    app.on_key(key(KeyCode::Up), 27, 70); // wraps from the top onto the row
    app.on_key(key(KeyCode::Enter), 27, 70);
    assert!(
        app.vault_modal.as_ref().unwrap().has_editor(),
        "Enter on the row opens a blank form instead of writing .env"
    );
    for c in "EXTRA_KEY".chars() {
        app.on_key(key(KeyCode::Char(c)), 27, 70);
    }
    app.on_key(key(KeyCode::Tab), 27, 70);
    app.on_key(key(KeyCode::Char('1')), 27, 70);
    app.on_key(key(KeyCode::Enter), 27, 70);
    assert_eq!(app.env_vault.vars.len(), before + 1);

    // `a` inside VaultModal (Env) opens the Add variable editor (`A` toggles all);
    // local-only `.env` keys also render in the modal list.
    app.on_key(key(KeyCode::Esc), 27, 70);
    app.selected = 1; // agent-b has LOCAL_ONLY=1 in .env
    app.on_key(key(KeyCode::Char('E')), 27, 70);
    term.draw(|f| app.draw(f)).unwrap();
    let modal_screen: String = term
        .backend()
        .buffer()
        .content()
        .iter()
        .map(|c| c.symbol())
        .collect();
    assert!(
        modal_screen.contains("LOCAL_ONLY") && modal_screen.contains("local"),
        "local-only .env entry shows in EnvModal"
    );
    app.on_key(key(KeyCode::Char('a')), 27, 70);
    assert!(app.vault_modal.as_ref().unwrap().has_editor());
    app.on_key(key(KeyCode::Esc), 27, 70);
    app.on_key(key(KeyCode::Char('A')), 27, 70);
    assert_eq!(
        app.vault_modal.as_ref().unwrap().picked.len(),
        app.env_vault.vars.len()
    );
    app.on_key(key(KeyCode::Esc), 27, 70);

    // Edit project (`e`) loads existing `.env` vault keys into `add_env`,
    // and Enter on the Env (.env) row opens the picker with `.env` badges.
    app.selected = 0; // agent-a has SHARED_API_KEY
    app.open_edit();
    assert!(app.add.env.contains("SHARED_API_KEY"));
    app.add.field = 5;
    app.on_key(key(KeyCode::Char(' ')), 27, 70);
    assert!(app.vault_modal.as_ref().is_some_and(VaultModal::is_env));
    assert!(app
        .vault_modal
        .as_ref()
        .unwrap()
        .project_dotenv()
        .unwrap()
        .contains_key("SHARED_API_KEY"));
    app.on_key(key(KeyCode::Esc), 27, 70);
    app.on_key(key(KeyCode::Esc), 27, 70);

    // sync_project_dotenv removes unchecked vault keys while keeping local-only keys.
    let cur_b = crate::envvault::read_dotenv(&proj_b);
    let mut keep_none = std::collections::BTreeSet::new();
    keep_none.insert("SHARED_API_KEY".to_string());
    assert_eq!(
        app.sync_project_dotenv(&proj_b, &keep_none, &cur_b),
        Ok((1, 0, 0))
    );
    let cur_b2 = crate::envvault::read_dotenv(&proj_b);
    assert_eq!(
        app.sync_project_dotenv(&proj_b, &std::collections::BTreeSet::new(), &cur_b2),
        Ok((0, 0, 1))
    );
    assert_eq!(
        fs::read_to_string(proj_b.join(".env")).unwrap(),
        "LOCAL_ONLY=1\n"
    );

    // A key written by `squad env set` while the modal is open survives a
    // save from that modal (it is not overwritten by the modal's old copy).
    app.selected = 0;
    app.on_key(key(KeyCode::Char('E')), 27, 70);
    let mut outside = crate::envvault::load_env_from(&env_file).unwrap();
    crate::envvault::upsert_env(&mut outside, "FROM_CLI", "cli-value").unwrap();
    crate::envvault::save_env_to(&outside, &env_file).unwrap();
    app.on_key(key(KeyCode::Char('a')), 27, 70);
    for ch in "FROM_MODAL".chars() {
        app.on_key(key(KeyCode::Char(ch)), 27, 70);
    }
    app.on_key(key(KeyCode::Tab), 27, 70);
    app.on_key(key(KeyCode::Char('m')), 27, 70);
    app.on_key(key(KeyCode::Enter), 27, 70);
    let saved = crate::envvault::load_env_from(&env_file).unwrap();
    for k in ["SHARED_API_KEY", "FROM_CLI", "FROM_MODAL"] {
        assert!(saved.vars.iter().any(|v| v.key == k), "{k} kept: {saved:?}");
    }
    assert!(app.sync_form.is_none(), "declined, so not asked again");
    sync_through_the_dialog(&mut app, &dir, &env_file);
    app.on_key(key(KeyCode::Esc), 27, 70);

    drop(app);
    env::remove_var("AGENTSQUAD_ENV");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn arrows_reach_management_and_right_click_takes_focus_and_opens_env() {
    let dir = scratch_dir("mgmt-nav");
    fs::write(dir.join(".env"), "API_KEY=supersecret\nPORT=8080\n").unwrap();
    let path = dir.to_str().unwrap();
    let cfg = Config {
        projects: vec![
            proj("alpha", path, &["claude"]),
            proj("beta", path, &["claude"]),
        ],
        ..Default::default()
    };
    let mut app = App::new(cfg, None);
    // Down past the last project steps onto the menu in sidebar order
    // (Assets, Knowledge, Connections, Management), then wraps to top.
    app.on_key(key(KeyCode::Down), 24, 54);
    assert_eq!((app.selected, app.mgmt_sel), (1, None));
    app.on_key(key(KeyCode::Down), 24, 54);
    assert_eq!(app.mgmt_sel, Some(2), "Skills");
    app.on_key(key(KeyCode::Char('ㅓ')), 24, 54); // Hangul j -> MCP Servers
    assert_eq!(app.mgmt_sel, Some(3));
    for row in [11, 8, 15, 9, 5, 4, 10, 1, 6, 7, 0, 12, 13, 14] {
        app.on_key(key(KeyCode::Down), 24, 54);
        assert_eq!(app.mgmt_sel, Some(row));
    }
    app.on_key(key(KeyCode::Down), 24, 54);
    assert_eq!((app.selected, app.mgmt_sel), (0, None));
    for row in [14, 13, 12, 0, 7, 6, 1, 10, 4, 5, 9, 15] {
        app.on_key(key(KeyCode::Up), 24, 54);
        assert_eq!(app.mgmt_sel, Some(row));
    }
    for row in [8, 11, 3, 2] {
        app.on_key(key(KeyCode::Up), 24, 54);
        assert_eq!(app.mgmt_sel, Some(row));
    }
    // Above the menu is the project list; past its top is the menu's end.
    app.on_key(key(KeyCode::Up), 24, 54);
    assert_eq!((app.selected, app.mgmt_sel), (1, None));
    app.on_key(key(KeyCode::Up), 24, 54);
    app.on_key(key(KeyCode::Up), 24, 54);
    assert_eq!(app.mgmt_sel, Some(14), "Doctor ends the menu");
    for _ in 0..3 {
        app.on_key(key(KeyCode::Up), 24, 54);
    }
    assert_eq!(app.mgmt_sel, Some(0));
    // Project actions have no target on a Management row.
    app.on_key(key(KeyCode::Char('d')), 24, 54);
    assert!(app.confirm_remove.is_none());
    app.on_key(key(KeyCode::Enter), 24, 54);
    assert!(app.procs.is_some(), "Enter opens the Memory monitor");
    app.procs = None;
    app.on_key(key(KeyCode::Esc), 24, 54);
    assert_eq!(app.mgmt_sel, None);

    // Right-click on a sidebar row while a terminal has focus: the manager
    // takes the keyboard and the row's menu opens.
    let area = Size::new(80, 24);
    let mut term = Terminal::new(TestBackend::new(area.width, area.height)).unwrap();
    app.mode = Mode::Focus;
    term.draw(|f| app.draw(f)).unwrap();
    app.on_mouse(
        mouse(MouseEventKind::Down(MouseButton::Right), 4, 3),
        area,
        24,
        54,
    );
    assert_eq!(app.mode, Mode::Manager);
    assert_eq!(app.context_menu, Some(1));
    assert_eq!(app.selected, 1);

    // `E` opens the project's environment variables straight in the vault.
    app.on_key(key(KeyCode::Char('E')), 24, 54);
    assert!(app.context_menu.is_none());
    assert!(app.vault_modal.as_ref().is_some_and(|m| m.is_env()));
    app.vault_modal = None;
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn collapsible_mini_sidebar_keyboard_and_mouse_interactions() {
    let mut svc = proj("api", "/tmp/api", &["npm", "run", "dev"]);
    svc.kind = Kind::Service;
    let cfg = Config {
        projects: vec![
            proj("alpha", "/tmp/a", &["claude"]),
            proj("beta", "/tmp/b", &["claude"]),
            svc,
        ],
        ..Default::default()
    };
    let mut app = App::new(cfg, None);
    let area = Size::new(100, 30);
    let mut term = Terminal::new(TestBackend::new(area.width, area.height)).unwrap();
    let buf_str = |t: &Terminal<TestBackend>| -> String {
        let b = t.backend().buffer();
        (0..b.area.height)
            .map(|y| {
                (0..b.area.width)
                    .map(|x| b[(x, y)].symbol())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n")
    };

    term.draw(|f| app.draw(f)).unwrap();
    assert!(!app.sidebar_collapsed);
    assert_eq!(app.side_rect.width, sidebar_width(area.width));
    assert_eq!(app.pane_rect.width, area.width - sidebar_width(area.width));
    assert!(buf_str(&term).contains("[<]"));

    // Keyboard toggle: `[` / `]` and `<` / `>`.
    app.on_key(key(KeyCode::Char('[')), 27, 92);
    assert!(app.sidebar_collapsed);
    term.draw(|f| app.draw(f)).unwrap();
    assert_eq!(app.side_rect.width, COLLAPSED_SIDEBAR_WIDTH);
    assert_eq!(app.pane_rect.width, area.width - COLLAPSED_SIDEBAR_WIDTH);
    let collapsed_screen = buf_str(&term);
    assert!(collapsed_screen.contains("[>]"));
    assert!(collapsed_screen.contains("A 0/2"));
    assert!(collapsed_screen.contains("S 0/1"));
    assert!(collapsed_screen.contains("Mgmt"));

    app.on_key(key(KeyCode::Char(']')), 27, 75);
    assert!(!app.sidebar_collapsed);
    app.on_key(key(KeyCode::Char('<')), 27, 92);
    assert!(app.sidebar_collapsed);
    app.on_key(key(KeyCode::Char('>')), 27, 75);
    assert!(!app.sidebar_collapsed);
    term.draw(|f| app.draw(f)).unwrap();
    assert_eq!(app.side_rect.width, sidebar_width(area.width));

    // Click `[<]` on top border to collapse.
    app.on_mouse(
        mouse(
            MouseEventKind::Down(MouseButton::Left),
            app.side_rect.right().saturating_sub(2),
            app.side_rect.y,
        ),
        area,
        27,
        75,
    );
    app.on_mouse(
        mouse(
            MouseEventKind::Up(MouseButton::Left),
            app.side_rect.right().saturating_sub(2),
            app.side_rect.y,
        ),
        area,
        27,
        75,
    );
    assert!(app.sidebar_collapsed);
    term.draw(|f| app.draw(f)).unwrap();
    assert_eq!(app.side_rect.width, COLLAPSED_SIDEBAR_WIDTH);

    // Clicking project row 2 (row 3: border 0, A header 1, alpha 2, beta 3) selects beta.
    app.on_mouse(
        mouse(MouseEventKind::Down(MouseButton::Left), 2, 3),
        area,
        27,
        92,
    );
    app.on_mouse(
        mouse(MouseEventKind::Up(MouseButton::Left), 2, 3),
        area,
        27,
        92,
    );
    assert_eq!(app.selected, 1);

    // Right-clicking project row 1 (row 2) opens its context menu.
    app.on_mouse(
        mouse(MouseEventKind::Down(MouseButton::Right), 2, 2),
        area,
        27,
        92,
    );
    assert_eq!(app.selected, 0);
    assert_eq!(app.context_menu, Some(0));
    app.on_key(key(KeyCode::Esc), 27, 92);
    assert!(app.context_menu.is_none());

    // Clicking `[>]` while in Focus mode expands sidebar without dropping terminal focus.
    app.mode = Mode::Focus;
    app.on_mouse(
        mouse(
            MouseEventKind::Down(MouseButton::Left),
            app.side_rect.x + 2,
            app.side_rect.y,
        ),
        area,
        27,
        92,
    );
    app.on_mouse(
        mouse(
            MouseEventKind::Up(MouseButton::Left),
            app.side_rect.x + 2,
            app.side_rect.y,
        ),
        area,
        27,
        92,
    );
    assert!(!app.sidebar_collapsed);
    assert_eq!(app.mode, Mode::Focus);
    term.draw(|f| app.draw(f)).unwrap();
    assert_eq!(app.side_rect.width, sidebar_width(area.width));
}

#[test]
fn quick_reply_opens_via_badge_and_cycles_waiting_agents() {
    let dir = scratch_dir("quick-reply");
    let mut p1 = proj("agent-a", dir.to_str().unwrap(), &[]);
    p1.command = shell();
    let mut p2 = proj("agent-b", dir.to_str().unwrap(), &[]);
    p2.command = shell();
    let cfg = Config {
        projects: vec![p1, p2],
        ..Default::default()
    };
    let mut app = App::new(cfg, None);
    let mut s1 = Session::spawn(&app.cfg.projects[0], 24, 70).unwrap();
    let mut s2 = Session::spawn(&app.cfg.projects[1], 24, 70).unwrap();
    s1.parser.process(b"Allow edit? [y/n]\r\n");
    s2.parser.process(b"Do you want to proceed?\r\n1. Yes\r\n");
    s1.cached_needs_input = true;
    s2.cached_needs_input = true;
    s1.prompt_hint = Some("Allow edit? [y/n]".into());
    s2.prompt_hint = Some("Do you want to proceed?".into());
    s1.last_output = Some(Instant::now() - Duration::from_secs(2));
    s2.last_output = Some(Instant::now() - Duration::from_secs(2));
    app.sessions[0] = Some(s1);
    app.sessions[1] = Some(s2);

    let area = Size::new(100, 30);
    let mut term = Terminal::new(TestBackend::new(area.width, area.height)).unwrap();
    app.mode = Mode::Focus;
    term.draw(|f| app.draw(f)).unwrap();
    assert!(app.wait_badge_rect.width > 0);

    // Clicking `? 2` in the status bar opens Quick Reply even from Focus mode.
    app.on_mouse(
        mouse(
            MouseEventKind::Down(MouseButton::Left),
            app.wait_badge_rect.x + 1,
            app.wait_badge_rect.y,
        ),
        area,
        27,
        75,
    );
    app.on_mouse(
        mouse(
            MouseEventKind::Up(MouseButton::Left),
            app.wait_badge_rect.x + 1,
            app.wait_badge_rect.y,
        ),
        area,
        27,
        75,
    );
    assert!(app.quick_reply.is_some());
    assert_eq!(app.quick_reply.as_ref().unwrap().pi, 0);
    assert!(app.wants_ascii_ime());
    term.draw(|f| app.draw(f)).unwrap();

    // Tab cycles to the second waiting agent.
    app.on_key(key(KeyCode::Tab), 27, 75);
    assert_eq!(app.quick_reply.as_ref().unwrap().pi, 1);

    // Pressing `y` replies and auto-advances to the remaining waiting agent (0).
    app.on_key(key(KeyCode::Char('y')), 27, 75);
    assert_eq!(app.quick_reply.as_ref().map(|q| q.pi), Some(0));

    // Pressing `t` switches to custom reply input (allowing Hangul IME), Enter sends & closes.
    app.on_key(key(KeyCode::Char('t')), 27, 75);
    assert!(!app.wants_ascii_ime());
    // Not "yes": these are real shells, and `yes` would flood the pty forever.
    for c in "ok".chars() {
        app.on_key(key(KeyCode::Char(c)), 27, 75);
    }
    app.on_key(key(KeyCode::Enter), 27, 75);
    assert!(app.quick_reply.is_none());

    drop(app);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn git_view_lists_changes_and_renders_diff() {
    let dir = scratch_dir("git-modal");
    let git = |args: &[&str]| {
        let ok = std::process::Command::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@t"])
            .args(args)
            .current_dir(&dir)
            .status()
            .unwrap()
            .success();
        assert!(ok, "git {args:?}");
    };
    git(&["init", "-q"]);
    fs::write(dir.join("tracked.txt"), "one\n").unwrap();
    git(&["add", "tracked.txt"]);
    git(&["commit", "-q", "-m", "init"]);
    fs::write(dir.join("tracked.txt"), "one\ntwo\n").unwrap();
    fs::write(dir.join("untracked.txt"), "hello\n").unwrap();

    let cfg = Config {
        projects: vec![proj("repo", dir.to_str().unwrap(), &["claude"])],
        ..Default::default()
    };
    let mut app = App::new(cfg, None);
    let mut term = Terminal::new(TestBackend::new(100, 30)).unwrap();

    // git runs on the viewer's worker: opening returns at once, the list follows.
    let settle = |app: &mut App| {
        let end = std::time::Instant::now() + std::time::Duration::from_secs(20);
        while app.git_view.as_ref().is_some_and(|g| g.busy()) && std::time::Instant::now() < end {
            app.pump();
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    };
    app.on_key(key(KeyCode::Char('g')), 27, 75);
    assert!(app.git_view.as_ref().expect("git view opens").busy());
    settle(&mut app);
    let gv = app.git_view.as_ref().unwrap();
    assert_eq!(gv.files.len(), 2);
    let tracked_at = gv
        .files
        .iter()
        .position(|(_, f)| f.ends_with("tracked.txt") && !f.ends_with("untracked.txt"))
        .unwrap();
    app.git_view.as_mut().unwrap().select(tracked_at);
    settle(&mut app);
    assert!(app.git_view.as_ref().unwrap().diff.contains("+two"));
    term.draw(|f| app.draw(f)).unwrap();
    let screen: String = term
        .backend()
        .buffer()
        .content()
        .iter()
        .map(|c| c.symbol())
        .collect();
    assert!(screen.contains("Git: repo"));
    assert!(screen.contains("tracked.txt"));
    assert!(screen.contains("untracked.txt"));

    app.on_key(key(KeyCode::Home), 27, 75);
    app.on_key(key(KeyCode::Down), 27, 75);
    assert_eq!(app.git_view.as_ref().unwrap().sel, 1);
    app.on_key(key(KeyCode::Esc), 27, 75);
    assert!(app.git_view.is_none());
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn collapsed_hover_tooltip_and_terminal_scrollback_search() {
    let dir = scratch_dir("hover-search");
    let mut p1 = proj("alpha", dir.to_str().unwrap(), &[]);
    p1.command = shell();
    let mut p2 = proj("beta", dir.to_str().unwrap(), &[]);
    p2.command = shell();
    let cfg = Config {
        projects: vec![p1, p2],
        ..Default::default()
    };
    let mut app = App::new(cfg, None);
    let mut s = Session::spawn(&app.cfg.projects[0], 5, 60).unwrap();
    for i in 0..10 {
        let line = if i == 1 || i == 8 {
            format!("row {i} needle-here\r\n")
        } else {
            format!("row {i}\r\n")
        };
        s.parser.process(line.as_bytes());
    }
    app.sessions[0] = Some(s);

    let area = Size::new(100, 30);
    let mut term = Terminal::new(TestBackend::new(area.width, area.height)).unwrap();

    // Collapse sidebar and hover row 2 (`beta` at row 3).
    app.on_key(key(KeyCode::Char('[')), 27, 92);
    app.message.0 = app.hints.clone();
    term.draw(|f| app.draw(f)).unwrap();
    app.on_mouse(mouse(MouseEventKind::Moved, 2, 3), area, 27, 92);
    assert_eq!(app.hover_row, Some(1));
    term.draw(|f| app.draw(f)).unwrap();
    let buf_text = |t: &Terminal<TestBackend>| -> String {
        t.backend()
            .buffer()
            .content()
            .iter()
            .map(|c| c.symbol())
            .collect()
    };
    let rendered = buf_text(&term);
    assert!(
        rendered.contains("beta"),
        "hover tooltip shows project name"
    );
    assert!(
        rendered.contains("[1] alpha"),
        "collapsed status bar shows selected project name"
    );

    // Search terminal scrollback with `F`, step matches, keep with Enter, clear with Esc.
    app.on_key(key(KeyCode::Char('F')), 27, 92);
    assert_eq!(app.mode, Mode::Search);
    assert!(!app.wants_ascii_ime());
    for c in "needle".chars() {
        app.on_key(key(KeyCode::Char(c)), 27, 92);
    }
    assert_eq!(app.search.matches.len(), 2);
    assert_eq!(app.search.idx, 1);
    app.on_key(key(KeyCode::Up), 27, 92);
    assert_eq!(app.search.idx, 0);
    assert!(app.sessions[0].as_ref().unwrap().scroll > 0);
    app.on_key(key(KeyCode::Enter), 27, 92);
    assert_eq!(app.mode, Mode::Manager);
    assert!(app.search.active);
    term.draw(|f| app.draw(f)).unwrap();
    assert!(buf_text(&term).contains("Find \"needle\": 1/2"));
    app.on_key(key(KeyCode::Esc), 27, 92);
    assert!(!app.search.active);

    drop(app);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn skills_modal_asks_before_replacing_a_projects_own_skill() {
    let dir = scratch_dir("skills-modal-ask");
    let proj_a = dir.join("agent-a");
    let own = proj_a.join(".claude/skills/review");
    fs::create_dir_all(&own).unwrap();
    fs::write(own.join("SKILL.md"), "---\nname: review\n---\nMine.\n").unwrap();
    let cfg = Config {
        projects: vec![proj("agent-a", proj_a.to_str().unwrap(), &["claude"])],
        ..Default::default()
    };
    let mut app = App::new(cfg, None);
    app.skills_vault = Default::default();
    crate::skills::upsert_skill(
        &mut app.skills_vault,
        crate::skills::SkillEntry {
            name: "review".into(),
            description: "Vault review".into(),
            source_path: None,
            instructions: "Vault version.".into(),
        },
    )
    .unwrap();
    // Built by hand: `open_skill_modal` reloads the vault from a file path
    // other tests point elsewhere at the same time.
    let open = |app: &mut App| {
        let state = crate::skills::read_project_skills(&proj_a, &app.skills_vault);
        app.vault_modal = Some(VaultModal {
            target: VaultTarget::Project(0),
            sel: 0,
            top: Default::default(),
            // Opened from the project, its own `review` reads as picked.
            picked: state.vault_state.keys().cloned().collect(),
            initial_picked: state.vault_state.keys().cloned().collect(),
            confirm_delete: None,
            filter: LineInput::new(),
            filtering: false,
            kind: VaultKindState::Skill {
                project_state: state,
                confirm_overwrite: None,
                editor: None,
            },
        });
    };
    let mine = || fs::read_to_string(own.join("SKILL.md")).unwrap();

    // Enter asks first; Esc goes back without touching anything.
    open(&mut app);
    app.on_key(key(KeyCode::Enter), 27, 70);
    let m = app.vault_modal.as_ref().expect("still open, asking");
    assert_eq!(m.skill_overwrite(), Some(&vec!["review".to_string()]));
    let mut term = Terminal::new(TestBackend::new(120, 30)).unwrap();
    term.draw(|f| app.draw(f)).unwrap();
    let screen: String = term
        .backend()
        .buffer()
        .content()
        .iter()
        .map(|c| c.symbol())
        .collect();
    assert!(screen.contains("differ from the vault"), "{screen}");
    app.on_key(key(KeyCode::Esc), 27, 70);
    assert!(app
        .vault_modal
        .as_ref()
        .unwrap()
        .skill_overwrite()
        .is_none());
    assert!(mine().contains("Mine."));

    // n keeps the project's own skill.
    app.on_key(key(KeyCode::Enter), 27, 70);
    app.on_key(key(KeyCode::Char('n')), 27, 70);
    assert!(app.vault_modal.is_none());
    assert!(mine().contains("Mine."));
    assert!(!proj_a.join(".agents/skills/review").exists());

    // y replaces it with the vault version.
    open(&mut app);
    app.on_key(key(KeyCode::Enter), 27, 70);
    app.on_key(key(KeyCode::Char('y')), 27, 70);
    assert!(app.vault_modal.is_none());
    assert!(mine().contains("Vault version."));
    assert!(proj_a.join(".agents/skills/review/SKILL.md").is_file());
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn skills_vault_modal_registers_syncs_and_attaches_in_add_edit() {
    let _guard = env_lock();
    let dir = scratch_dir("skills-modal-e2e");
    let env_file = dir.join("env.toml");
    env::set_var("AGENTSQUAD_ENV", &env_file);
    let _ = crate::secretsync::keep_local(&env_file);
    let proj_a = dir.join("agent-a");
    let proj_b = dir.join("agent-b");
    fs::create_dir_all(proj_a.join(".agents/skills/local-skill")).unwrap();
    fs::write(
        proj_a.join(".agents/skills/local-skill/SKILL.md"),
        "---\nname: local-skill\ndescription: local\n---\n",
    )
    .unwrap();
    fs::create_dir_all(&proj_b).unwrap();
    let skills_file = dir.join("skills.toml");
    env::set_var("AGENTSQUAD_SKILLS", &skills_file);

    let cfg = Config {
        projects: vec![
            proj("agent-a", proj_a.to_str().unwrap(), &["claude"]),
            proj("agent-b", proj_b.to_str().unwrap(), &["codex"]),
        ],
        ..Default::default()
    };
    let mut app = App::new(cfg, None);
    let mut term = Terminal::new(TestBackend::new(100, 30)).unwrap();

    // `K` opens Skills modal; empty vault opens inline editor automatically.
    app.selected = 0;
    app.on_key(key(KeyCode::Char('K')), 27, 70);
    assert!(app.vault_modal.as_ref().is_some_and(VaultModal::is_skill));
    assert!(app.vault_modal.as_ref().unwrap().has_editor());
    assert!(!app.wants_ascii_ime());

    for ch in "code-review".chars() {
        app.on_key(key(KeyCode::Char(ch)), 27, 70);
    }
    app.on_key(key(KeyCode::Tab), 27, 70);
    for ch in "Review PR diffs carefully".chars() {
        app.on_key(key(KeyCode::Char(ch)), 27, 70);
    }
    app.on_key(key(KeyCode::Tab), 27, 70);
    for ch in "Check correctness, tests, and edge cases.".chars() {
        app.on_key(key(KeyCode::Char(ch)), 27, 70);
    }
    app.on_key(key(KeyCode::Enter), 27, 70);
    assert_eq!(app.skills_vault.skills.len(), 1);
    assert_eq!(app.skills_vault.skills[0].name, "code-review");
    assert!(app.wants_ascii_ime());

    term.draw(|f| app.draw(f)).unwrap();
    let screen: String = term
        .backend()
        .buffer()
        .content()
        .iter()
        .map(|c| c.symbol())
        .collect();
    assert!(screen.contains("code-review"), "{screen}");
    assert!(screen.contains("local-skill"), "{screen}");
    assert!(screen.contains("+ New skill"), "{screen}");

    // Enter syncs to both .agents/skills and .claude/skills on agent-a.
    app.on_key(key(KeyCode::Enter), 27, 70);
    assert!(app.vault_modal.is_none());
    assert!(proj_a.join(".agents/skills/code-review/SKILL.md").is_file());
    assert!(proj_a.join(".claude/skills/code-review/SKILL.md").is_file());

    // Edit project (`e`) loads installed skills into add_skills, and Add form field 6 picks skills.
    app.open_edit();
    assert!(app.add.skills.contains("code-review"));
    app.add.field = 6;
    app.on_key(key(KeyCode::Char(' ')), 27, 70);
    assert!(app.vault_modal.as_ref().is_some_and(VaultModal::is_skill));
    app.on_key(key(KeyCode::Char(' ')), 27, 70);
    app.on_key(key(KeyCode::Enter), 27, 70);
    assert!(!app.add.skills.contains("code-review"));
    app.on_key(key(KeyCode::Esc), 27, 70);

    // Right-click context menu `'K'` opens Skills modal for the selected project.
    app.selected = 1;
    app.context_menu = Some(1);
    app.on_key(key(KeyCode::Char('K')), 27, 70);
    assert!(app.context_menu.is_none());
    assert!(app.vault_modal.as_ref().is_some_and(VaultModal::is_skill));
    app.on_key(key(KeyCode::Char(' ')), 27, 70);
    app.on_key(key(KeyCode::Enter), 27, 70);
    assert!(proj_b.join(".agents/skills/code-review/SKILL.md").is_file());
    assert!(proj_b.join(".claude/skills/code-review/SKILL.md").is_file());

    // Verify apply_add_skills installs picked skills onto a new project folder.
    app.on_key(key(KeyCode::Char('a')), 27, 70);
    app.add.field = 6;
    app.on_key(key(KeyCode::Char(' ')), 27, 70);
    app.on_key(key(KeyCode::Char(' ')), 27, 70);
    app.on_key(key(KeyCode::Enter), 27, 70);
    let proj_c = dir.join("agent-c");
    fs::create_dir_all(&proj_c).unwrap();
    assert_eq!(app.apply_add_skills(&proj_c), Ok(Some((1, 0, Vec::new()))));
    assert!(proj_c.join(".agents/skills/code-review/SKILL.md").is_file());
    assert!(proj_c.join(".claude/skills/code-review/SKILL.md").is_file());

    drop(app);
    env::remove_var("AGENTSQUAD_SKILLS");
    env::remove_var("AGENTSQUAD_ENV");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn tools_vault_modal_registers_syncs_mcp_and_cli_and_attaches_in_add_edit() {
    let _guard = env_lock();
    let dir = scratch_dir("tools-modal-e2e");
    let proj_a = dir.join("agent-a");
    let proj_b = dir.join("agent-b");
    fs::create_dir_all(&proj_a).unwrap();
    fs::create_dir_all(&proj_b).unwrap();
    let tools_file = dir.join("tools.toml");
    env::set_var("AGENTSQUAD_TOOLS", &tools_file);

    let cfg = Config {
        projects: vec![
            proj("agent-a", proj_a.to_str().unwrap(), &["agy"]),
            proj("agent-b", proj_b.to_str().unwrap(), &["muse"]),
        ],
        ..Default::default()
    };
    let mut app = App::new(cfg, None);
    let mut term = Terminal::new(TestBackend::new(100, 30)).unwrap();

    // `T` opens MCP Servers modal; empty MCP list opens inline editor right on Name (field 1).
    app.selected = 0;
    app.on_key(key(KeyCode::Char('T')), 27, 70);
    assert!(app.vault_modal.as_ref().is_some_and(VaultModal::is_mcp));
    assert!(app.vault_modal.as_ref().unwrap().has_editor());
    assert!(!app.wants_ascii_ime());

    // Register an MCP server first.
    for ch in "github".chars() {
        app.on_key(key(KeyCode::Char(ch)), 27, 70);
    }
    app.on_key(key(KeyCode::Tab), 27, 70);
    for ch in "npx -y @modelcontextprotocol/server-github".chars() {
        app.on_key(key(KeyCode::Char(ch)), 27, 70);
    }
    app.on_key(key(KeyCode::Tab), 27, 70);
    for ch in "GitHub API".chars() {
        app.on_key(key(KeyCode::Char(ch)), 27, 70);
    }
    app.on_key(key(KeyCode::Enter), 27, 70);
    assert_eq!(app.tools_vault.tools.len(), 1);
    assert_eq!(app.tools_vault.tools[0].kind, crate::tools::ToolKind::Mcp);

    term.draw(|f| app.draw(f)).unwrap();
    let screen: String = term
        .backend()
        .buffer()
        .content()
        .iter()
        .map(|c| c.symbol())
        .collect();
    assert!(screen.contains("github"), "{screen}");
    assert!(screen.contains("+ New MCP server"), "{screen}");

    // Enter syncs MCP server to agent-a.
    app.on_key(key(KeyCode::Enter), 27, 70);
    assert!(app.vault_modal.is_none());
    assert!(proj_a.join(".mcp.json").is_file());
    assert!(proj_a.join(".agents/mcp_config.json").is_file());
    assert!(proj_a.join(".codex/config.toml").is_file());

    // `I` opens CLI Commands modal and keeps MCP entries separate.
    app.on_key(key(KeyCode::Char('I')), 27, 70);
    assert!(app.vault_modal.as_ref().is_some_and(VaultModal::is_cli));
    assert!(app.vault_modal.as_ref().unwrap().has_editor());
    for ch in "ripgrep".chars() {
        app.on_key(key(KeyCode::Char(ch)), 27, 70);
    }
    app.on_key(key(KeyCode::Tab), 27, 70);
    for ch in "rg --hidden".chars() {
        app.on_key(key(KeyCode::Char(ch)), 27, 70);
    }
    app.on_key(key(KeyCode::Tab), 27, 70);
    for ch in "Fast workspace search".chars() {
        app.on_key(key(KeyCode::Char(ch)), 27, 70);
    }
    app.on_key(key(KeyCode::Enter), 27, 70);
    assert_eq!(app.tools_vault.tools.len(), 2);

    term.draw(|f| app.draw(f)).unwrap();
    let cli_screen: String = term
        .backend()
        .buffer()
        .content()
        .iter()
        .map(|c| c.symbol())
        .collect();
    assert!(cli_screen.contains("ripgrep"), "{cli_screen}");
    assert!(!cli_screen.contains("github"), "{cli_screen}");
    assert!(cli_screen.contains("+ New CLI command"), "{cli_screen}");

    // Enter writes .squad/TOOLS.md and preserves MCP configs.
    app.on_key(key(KeyCode::Enter), 27, 70);
    assert!(app.vault_modal.is_none());
    assert!(proj_a.join(".mcp.json").is_file());
    let tools_md = fs::read_to_string(proj_a.join(".squad/TOOLS.md")).unwrap();
    assert!(tools_md.contains("### ripgrep"), "{tools_md}");

    // Re-syncing MCP Servers must leave CLI Commands untouched on agent-a.
    app.on_key(key(KeyCode::Char('T')), 27, 70);
    app.on_key(key(KeyCode::Enter), 27, 70);
    assert!(proj_a.join(".squad/TOOLS.md").is_file());

    // Right-click context menu `'T'` opens MCP modal and `'I'` opens CLI modal on agent-b.
    app.selected = 1;
    app.context_menu = Some(1);
    app.on_key(key(KeyCode::Char('T')), 27, 70);
    assert!(app.context_menu.is_none());
    assert!(app.vault_modal.as_ref().is_some_and(VaultModal::is_mcp));
    app.on_key(key(KeyCode::Char('A')), 27, 70);
    app.on_key(key(KeyCode::Enter), 27, 70);
    assert!(proj_b.join(".mcp.json").is_file());
    assert!(proj_b.join(".agents/mcp_config.json").is_file());
    assert!(proj_b.join(".codex/config.toml").is_file());
    assert!(!proj_b.join(".squad/TOOLS.md").exists());

    app.context_menu = Some(1);
    app.on_key(key(KeyCode::Char('I')), 27, 70);
    assert!(app.vault_modal.as_ref().is_some_and(VaultModal::is_cli));
    app.on_key(key(KeyCode::Char('A')), 27, 70);
    app.on_key(key(KeyCode::Enter), 27, 70);
    assert!(proj_b.join(".squad/TOOLS.md").is_file());

    app.on_key(key(KeyCode::Char('a')), 27, 70);
    app.add.field = 7;
    app.on_key(key(KeyCode::Char(' ')), 27, 70);
    app.on_key(key(KeyCode::Char('A')), 27, 70);
    app.on_key(key(KeyCode::Enter), 27, 70);
    let proj_c = dir.join("agent-c");
    fs::create_dir_all(&proj_c).unwrap();
    assert_eq!(app.apply_add_tools(&proj_c), Ok(Some((2, 0))));
    assert!(proj_c.join(".mcp.json").is_file());
    assert!(proj_c.join(".squad/TOOLS.md").is_file());

    drop(app);
    env::remove_var("AGENTSQUAD_TOOLS");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn refs_vault_modal_registers_appends_and_removes_marker_section_cleanly() {
    let _guard = env_lock();
    let dir = scratch_dir("refs-modal-e2e");
    let env_file = dir.join("env.toml");
    env::set_var("AGENTSQUAD_ENV", &env_file);
    let _ = crate::secretsync::keep_local(&env_file);
    let proj_a = dir.join("agent-a");
    let proj_b = dir.join("agent-b");
    let proj_c = dir.join("agent-c");
    fs::create_dir_all(&proj_a).unwrap();
    fs::create_dir_all(&proj_b).unwrap();
    fs::create_dir_all(&proj_c).unwrap();
    let existing_claude = "# Agent A Notes\n\nExisting project rules stay intact.\n";
    fs::write(proj_a.join("CLAUDE.md"), existing_claude).unwrap();
    fs::write(proj_b.join("CLAUDE.md"), "# Agent B Notes\n").unwrap();
    fs::write(proj_b.join("GEMINI.md"), "# Gemini B\n").unwrap();

    let refs_file = dir.join("references.toml");
    env::set_var("AGENTSQUAD_REFS", &refs_file);

    let cfg = Config {
        projects: vec![
            proj("agent-a", proj_a.to_str().unwrap(), &["claude"]),
            proj("agent-b", proj_b.to_str().unwrap(), &["agy"]),
        ],
        ..Default::default()
    };
    let mut app = App::new(cfg, None);
    let mut term = Terminal::new(TestBackend::new(100, 30)).unwrap();

    // `R` opens References modal; empty vault opens inline RefEditor on URL (field 1).
    app.selected = 0;
    app.on_key(key(KeyCode::Char('R')), 27, 70);
    assert!(app.vault_modal.as_ref().is_some_and(VaultModal::is_ref));
    assert_eq!(app.vault_modal.as_ref().unwrap().ref_field(), Some(1));
    assert!(!app.wants_ascii_ime());
    term.draw(|f| app.draw(f)).unwrap();

    // Add first GitHub reference without typing Name: auto-derives `react` from URL.
    for ch in "https://github.com/facebook/react".chars() {
        app.on_key(key(KeyCode::Char(ch)), 27, 70);
    }
    app.on_key(key(KeyCode::Tab), 27, 70);
    for ch in "React UI library".chars() {
        app.on_key(key(KeyCode::Char(ch)), 27, 70);
    }
    app.on_key(key(KeyCode::Enter), 27, 70);
    assert_eq!(app.refs_vault.references.len(), 1);
    assert_eq!(app.refs_vault.references[0].name, "react");
    assert_eq!(app.refs_vault.references[0].description, "React UI library");

    // Add second reference with explicit Name via BackTab -> field 0.
    app.on_key(key(KeyCode::Char('a')), 27, 70);
    app.on_key(key(KeyCode::BackTab), 27, 70);
    for ch in "ratatui-rs".chars() {
        app.on_key(key(KeyCode::Char(ch)), 27, 70);
    }
    app.on_key(key(KeyCode::Tab), 27, 70);
    for ch in "https://github.com/ratatui/ratatui".chars() {
        app.on_key(key(KeyCode::Char(ch)), 27, 70);
    }
    app.on_key(key(KeyCode::Tab), 27, 70);
    for ch in "TUI framework".chars() {
        app.on_key(key(KeyCode::Char(ch)), 27, 70);
    }
    app.on_key(key(KeyCode::Enter), 27, 70);
    assert_eq!(app.refs_vault.references.len(), 2);
    term.draw(|f| app.draw(f)).unwrap();

    // Enter commits picked refs into CLAUDE.md (appended) and AGENTS.md.
    app.on_key(key(KeyCode::Enter), 27, 70);
    assert!(app.vault_modal.is_none());
    let claude_a = fs::read_to_string(proj_a.join("CLAUDE.md")).unwrap();
    assert!(claude_a.starts_with("# Agent A Notes\n\nExisting project rules stay intact."));
    assert!(claude_a.contains("<!-- agentsquad:references:start -->"));
    assert!(claude_a.contains("**react** (https://github.com/facebook/react): React UI library"));
    assert!(claude_a.contains("**ratatui-rs** (https://github.com/ratatui/ratatui): TUI framework"));
    assert!(proj_a.join("AGENTS.md").is_file());

    // Editing an already-assigned reference inside `R` modal marks it Differs and updates on Enter.
    app.on_key(key(KeyCode::Char('R')), 27, 70);
    app.vault_modal.as_mut().unwrap().sel = 0;
    app.on_key(key(KeyCode::Char('e')), 27, 70);
    app.on_key(key(KeyCode::Tab), 27, 70);
    for ch in " v2".chars() {
        app.on_key(key(KeyCode::Char(ch)), 27, 70);
    }
    app.on_key(key(KeyCode::Enter), 27, 70);
    assert_eq!(
        app.vault_modal
            .as_ref()
            .unwrap()
            .ref_state()
            .unwrap()
            .vault_state
            .get("react"),
        Some(&crate::config::SyncState::Differs)
    );
    app.on_key(key(KeyCode::Enter), 27, 70);
    assert!(fs::read_to_string(proj_a.join("CLAUDE.md"))
        .unwrap()
        .contains("React UI library v2"));

    // Unassign one via Space + Enter: keeps remaining entry and user content.
    app.on_key(key(KeyCode::Char('R')), 27, 70);
    app.on_key(key(KeyCode::Char(' ')), 27, 70);
    app.on_key(key(KeyCode::Enter), 27, 70);
    let partial_a = fs::read_to_string(proj_a.join("CLAUDE.md")).unwrap();
    assert!(!partial_a.contains("react"));
    assert!(partial_a.contains("ratatui-rs"));
    assert!(partial_a.contains("Existing project rules stay intact."));

    // Unassign the last reference: removes ONLY managed block from CLAUDE.md & deletes AGENTS.md.
    app.on_key(key(KeyCode::Char('R')), 27, 70);
    app.on_key(key(KeyCode::Down), 27, 70);
    app.on_key(key(KeyCode::Char(' ')), 27, 70);
    app.on_key(key(KeyCode::Enter), 27, 70);
    assert_eq!(
        fs::read_to_string(proj_a.join("CLAUDE.md")).unwrap(),
        existing_claude
    );
    assert!(!proj_a.join("AGENTS.md").exists());

    // Context menu `'R'` opens References modal on agent-b (updating CLAUDE.md, AGENTS.md, GEMINI.md).
    app.selected = 1;
    app.context_menu = Some(1);
    app.on_key(key(KeyCode::Char('R')), 27, 70);
    assert!(app.context_menu.is_none());
    assert!(app.vault_modal.as_ref().is_some_and(VaultModal::is_ref));
    app.on_key(key(KeyCode::Char('A')), 27, 70);
    app.on_key(key(KeyCode::Enter), 27, 70);
    assert!(fs::read_to_string(proj_b.join("CLAUDE.md"))
        .unwrap()
        .starts_with("# Agent B Notes"));
    assert!(fs::read_to_string(proj_b.join("GEMINI.md"))
        .unwrap()
        .contains("https://github.com/facebook/react"));

    // Add form field 8 + apply_add_refs attaches picked refs to a new project.
    app.on_key(key(KeyCode::Char('a')), 27, 70);
    app.add.field = 8;
    app.on_key(key(KeyCode::Char(' ')), 27, 70);
    app.on_key(key(KeyCode::Char('A')), 27, 70);
    app.on_key(key(KeyCode::Enter), 27, 70);
    assert_eq!(app.apply_add_refs(&proj_c), Ok(Some((2, 0))));
    assert!(proj_c.join("CLAUDE.md").is_file());
    assert!(proj_c.join("AGENTS.md").is_file());

    drop(app);
    env::remove_var("AGENTSQUAD_REFS");
    env::remove_var("AGENTSQUAD_ENV");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn unified_vault_modal_mouse_wheel_paste_and_outside_click() {
    let dir = scratch_dir("vault-mouse-paste");
    let proj_a = dir.join("agent-a");
    fs::create_dir_all(&proj_a).unwrap();
    let cfg = Config {
        projects: vec![proj("agent-a", proj_a.to_str().unwrap(), &["claude"])],
        ..Default::default()
    };
    let mut app = App::new(cfg, None);
    app.tools_vault.tools.push(crate::tools::ToolEntry {
        name: "gh".into(),
        kind: crate::tools::ToolKind::Cli,
        command: "gh status".into(),
        description: String::new(),
        env: Default::default(),
    });
    app.vault_modal = Some(VaultModal {
        target: VaultTarget::Project(0),
        sel: 0,
        top: Default::default(),
        picked: Default::default(),
        initial_picked: Default::default(),
        confirm_delete: None,
        filter: LineInput::new(),
        filtering: false,
        kind: VaultKindState::Tool {
            only: None,
            project_state: Default::default(),
            editor: None,
        },
    });
    let area = Size::new(100, 30);

    // Wheel moves down to "+ New tool" row (index 1), then back up to 0.
    app.on_mouse(mouse(MouseEventKind::ScrollDown, 50, 15), area, 27, 70);
    assert_eq!(app.vault_modal.as_ref().unwrap().sel, 1);
    app.on_mouse(mouse(MouseEventKind::ScrollUp, 50, 15), area, 27, 70);
    assert_eq!(app.vault_modal.as_ref().unwrap().sel, 0);

    // Paste into Tool editor skips field 0 (Kind toggle) and inserts into field 1 (Name).
    app.on_key(key(KeyCode::Char('a')), 27, 70);
    assert!(app.vault_modal.as_ref().unwrap().has_editor());
    app.on_paste("ignored-on-kind".into());
    app.on_key(key(KeyCode::Tab), 27, 70);
    app.on_paste("pasted-tool\n".into());
    let modal = app.vault_modal.as_ref().unwrap();
    match &modal.kind {
        VaultKindState::Tool {
            editor: Some(ed), ..
        } => {
            assert_eq!(ed.name.as_str(), "pasted-tool");
        }
        _ => panic!("expected tool editor"),
    }

    // Left click outside the popup while an editor is open does NOT discard unsaved input.
    app.on_mouse(
        mouse(MouseEventKind::Down(MouseButton::Left), 0, 0),
        area,
        27,
        70,
    );
    app.on_mouse(
        mouse(MouseEventKind::Up(MouseButton::Left), 0, 0),
        area,
        27,
        70,
    );
    assert!(app.vault_modal.as_ref().is_some_and(|m| m.has_editor()));
    // Closing the editor first, then clicking outside closes the vault modal.
    app.on_key(key(KeyCode::Esc), 27, 70);
    app.on_mouse(
        mouse(MouseEventKind::Down(MouseButton::Left), 0, 0),
        area,
        27,
        70,
    );
    app.on_mouse(
        mouse(MouseEventKind::Up(MouseButton::Left), 0, 0),
        area,
        27,
        70,
    );
    assert!(app.vault_modal.is_none());
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn add_form_puts_a_registered_server_in_front_of_the_folder() {
    use crate::envvault::EnvEntry;
    assert_eq!(validate_server_addr(" me@vm ").as_deref(), Ok("me@vm"));
    assert!(validate_server_addr("me@vm:~/x").is_err());
    assert!(validate_server_addr("a b").is_err());
    assert_eq!(server_path("", r"C:\x"), r"C:\x");

    let mut app = App::new(Config::default(), None);
    app.servers_vault.vars = vec![EnvEntry {
        key: "azure".into(),
        value: "me@vm".into(),
    }];
    app.mode = Mode::Add;
    app.add.field = 9;
    app.add.path.set("~/app");
    assert_eq!(app.add_full_path(), "~/app", "local keeps the path");
    app.on_key(key(KeyCode::Right), 24, 80);
    assert_eq!(app.add_full_path(), "me@vm:~/app");
    // The remote `~` is left for the remote shell, not expanded here.
    app.on_key(key(KeyCode::Down), 24, 80);
    assert_eq!(app.add.field, 0);
    app.on_key(key(KeyCode::Char('/')), 24, 80);
    assert_eq!(app.add_full_path(), "me@vm:~/app/");
    assert!(
        app.add.picks.is_empty(),
        "no local folder list for a server"
    );
    app.on_key(key(KeyCode::Up), 24, 80);
    app.on_key(key(KeyCode::Right), 24, 80);
    let local = app.add_full_path();
    assert!(
        !local.contains("me@vm") && local.ends_with("app/"),
        "{local}"
    );
}

#[test]
fn rehost_moves_only_projects_on_the_old_address() {
    let mut ps = vec![
        proj("a", "me@old:~/app", &["bash"]),
        proj("b", "me@older:~/x", &["bash"]),
        proj("c", r"C:\work", &["bash"]),
    ];
    assert_eq!(rehost(&mut ps, "me@old", "me@new"), 1);
    assert_eq!(ps[0].path, std::path::Path::new("me@new:~/app"));
    assert_eq!(ps[1].path, std::path::Path::new("me@older:~/x"));
    assert_eq!(ps[2].path, std::path::Path::new(r"C:\work"));
}

#[test]
fn collapsed_lessons_tooltip_and_remote_host_badge() {
    use ratatui::{backend::TestBackend, Terminal};

    let cfg = Config {
        projects: vec![proj("remote-app", "azureuser@10.0.0.4:~/app", &["claude"])],
        ..Config::default()
    };
    let mut app = App::new(cfg, None);
    let mut term = Terminal::new(TestBackend::new(100, 30)).unwrap();

    let buf_text = |buf: &ratatui::buffer::Buffer| -> String {
        let mut s = String::new();
        for y in 0..buf.area.height {
            for x in 0..buf.area.width {
                s.push_str(buf[(x, y)].symbol());
            }
            s.push('\n');
        }
        s
    };

    // Expanded sidebar shows the @host badge for remote SSH projects.
    term.draw(|f| app.draw(f)).unwrap();
    let expanded = buf_text(term.backend().buffer());
    assert!(
        expanded.contains("@10.0.0.4"),
        "expected @host badge in sidebar: {expanded}"
    );

    // Collapsed sidebar hovering LESSONS_ROW shows "Lessons (L)", not "References (R)".
    app.sidebar_collapsed = true;
    app.hover_row = Some(LESSONS_ROW);
    term.draw(|f| app.draw(f)).unwrap();
    let collapsed = buf_text(term.backend().buffer());
    assert!(
        collapsed.contains("Lessons (L)"),
        "expected Lessons (L) tooltip: {collapsed}"
    );
    assert!(
        !collapsed.contains("References (R)"),
        "unexpected References (R) tooltip: {collapsed}"
    );
}

#[test]
fn palette_runs_actions_and_attention_sort_toggles() {
    let dir = env::temp_dir();
    let cfg = Config {
        projects: vec![proj("alpha", dir.to_str().unwrap(), &["claude"])],
        ..Default::default()
    };
    let mut app = App::new(cfg, None);
    app.on_key(key(KeyCode::Char(':')), 24, 80);
    assert!(app.palette.is_some() && app.has_overlay());
    for c in "zoom".chars() {
        app.on_key(key(KeyCode::Char(c)), 24, 80);
    }
    app.on_key(key(KeyCode::Enter), 24, 80);
    assert!(app.palette.is_none());
    assert!(app.zoom, "the palette replays the zoom key");
    // Esc closes without running anything.
    app.on_key(key(KeyCode::Char(':')), 24, 80);
    app.on_key(key(KeyCode::Char('t')), 24, 80);
    app.on_key(key(KeyCode::Esc), 24, 80);
    assert!(app.palette.is_none() && !app.attention_sort);
    app.on_key(key(KeyCode::Char('t')), 24, 80);
    assert!(app.attention_sort);
    // Merge back is only for worktree agents.
    app.on_key(key(KeyCode::Char('J')), 24, 80);
    assert!(app.confirm_merge.is_none());
    assert!(app.message.0.contains("worktree"), "{}", app.message.0);
    app.cfg.projects[0].worktree = true;
    app.on_key(key(KeyCode::Char('J')), 24, 80);
    assert_eq!(app.confirm_merge, Some(0));
    app.on_key(key(KeyCode::Esc), 24, 80);
    assert!(app.confirm_merge.is_none());
}

#[test]
fn gsearch_accepts_jk_korean_and_scrolls_past_ten() {
    let dir = env::temp_dir();
    let cfg = Config {
        projects: vec![proj("alpha", dir.to_str().unwrap(), &["claude"])],
        ..Default::default()
    };
    let mut app = App::new(cfg, None);
    app.on_key(key(KeyCode::Char('G')), 24, 80);
    assert!(!app.wants_ascii_ime());
    for c in ['j', 'k', '한', '글'] {
        app.on_key(key(KeyCode::Char(c)), 24, 80);
    }
    assert_eq!(app.gsearch.as_ref().unwrap().query.as_str(), "jk한글");

    let hits: Vec<GHit> = (0..15)
        .map(|i| GHit {
            pi: 0,
            count: i + 1,
        })
        .collect();
    app.gsearch.as_mut().unwrap().hits = hits;
    for _ in 0..12 {
        app.on_key(key(KeyCode::Down), 24, 80);
    }
    let g = app.gsearch.as_ref().unwrap();
    assert_eq!(g.sel, 12);
    assert!(g.top >= 3, "scroll window advances past row 10: {}", g.top);
}

#[test]
fn short_terminal_renders_vault_editor_and_claude_limits_scope_to_claude() {
    let dir = env::temp_dir();
    let cfg = Config {
        projects: vec![
            proj("claude-app", dir.to_str().unwrap(), &["claude"]),
            proj("codex-app", dir.to_str().unwrap(), &["codex"]),
        ],
        ..Default::default()
    };
    let mut app = App::new(cfg, None);
    let now_st = std::time::SystemTime::now();
    let now = now_st
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    app.plan_limits = Some(crate::app::PlanLimits {
        five_hour: Some(crate::usage::Limit {
            used_pct: 20.0,
            resets_at: Some(now + 3600),
        }),
        seven_day: None,
        at: now_st,
    });
    let mut term = Terminal::new(TestBackend::new(110, 16)).unwrap();
    let render_text = |t: &Terminal<TestBackend>| -> String {
        t.backend()
            .buffer()
            .content()
            .iter()
            .map(|c| c.symbol())
            .collect()
    };
    app.selected = 0; // claude-app
    term.draw(|f| app.draw(f)).unwrap();
    let out_claude = render_text(&term);
    assert!(out_claude.contains("Claude 5h 80%"), "{out_claude}");

    app.selected = 1; // codex-app
    term.draw(|f| app.draw(f)).unwrap();
    let out_codex = render_text(&term);
    assert!(!out_codex.contains("Claude 5h"), "{out_codex}");

    // Open Model editor on 16-row terminal: editor must still render.
    app.on_key(key(KeyCode::Char('O')), 16, 110);
    if !app.vault_modal.as_ref().is_some_and(|m| m.has_editor()) {
        app.on_key(key(KeyCode::Char('a')), 16, 110);
    }
    term.draw(|f| app.draw(f)).unwrap();
    let out_vault = render_text(&term);
    assert!(out_vault.contains("Provider"), "{out_vault}");
}

#[test]
fn sidebar_header_click_is_noop_and_add_tab_leaves_field4() {
    let dir = env::temp_dir();
    let cfg = Config {
        projects: vec![proj("alpha", dir.to_str().unwrap(), &["claude"])],
        ..Default::default()
    };
    let mut app = App::new(cfg, None);
    let area = Size::new(100, 30);
    let mut term = Terminal::new(TestBackend::new(area.width, area.height)).unwrap();
    term.draw(|f| app.draw(f)).unwrap();

    // Clicking the "Agents (0/1)" header row (row 1) in Manager mode must not start/focus.
    app.on_mouse(
        mouse(MouseEventKind::Down(MouseButton::Left), 4, 1),
        area,
        27,
        70,
    );
    assert_eq!(app.mode, Mode::Manager);
    assert!(app.sessions[0].is_none());

    // Add form: Tab on empty Field 4 advances to Field 5.
    app.on_key(key(KeyCode::Char('a')), 27, 70);
    app.add.field = 4;
    app.on_key(key(KeyCode::Tab), 27, 70);
    assert_eq!(app.add.field, 5);
}

#[test]
fn attention_sort_flat_list_aligns_row_targets_with_order() {
    let dir = env::temp_dir();
    let mut svc_proj = proj("server", dir.to_str().unwrap(), &["pwsh"]);
    svc_proj.kind = Kind::Service;
    let cfg = Config {
        projects: vec![
            proj("agent-a", dir.to_str().unwrap(), &["claude"]),
            svc_proj,
        ],
        ..Default::default()
    };
    let mut app = App::new(cfg, None);
    app.toggle_attention_sort();
    let area = Size::new(100, 30);
    let mut term = Terminal::new(TestBackend::new(area.width, area.height)).unwrap();
    term.draw(|f| app.draw(f)).unwrap();
    assert_eq!(app.row_targets.first(), Some(&None));
    assert_eq!(app.row_targets.get(1), Some(&Some(0)));
    assert_eq!(app.row_targets.get(2), Some(&Some(1)));
}

#[test]
fn vault_tab_dirty_pick_guard_and_filtered_toggle_all() {
    let dir = env::temp_dir();
    let cfg = Config {
        projects: vec![proj("alpha", dir.to_str().unwrap(), &["claude"])],
        ..Default::default()
    };
    let mut app = App::new(cfg, None);
    app.on_key(key(KeyCode::Char('E')), 27, 70);
    app.env_vault.vars = vec![
        crate::envvault::EnvEntry {
            key: "ALPHA_KEY".into(),
            value: "1".into(),
        },
        crate::envvault::EnvEntry {
            key: "BETA_KEY".into(),
            value: "2".into(),
        },
    ];
    if let Some(m) = app.vault_modal.as_mut() {
        m.picked.clear();
        m.initial_picked.clear();
        m.sel = 0;
        // An empty real vault (CI) opens a blank editor that eats the keys below.
        if let VaultKindState::Env { editor, .. } = &mut m.kind {
            *editor = None;
        }
    }
    app.on_key(key(KeyCode::Char(' ')), 27, 70);
    app.on_key(key(KeyCode::Tab), 27, 70);
    assert!(app.vault_modal.as_ref().unwrap().is_env());
    assert!(app.message.0.contains("Unsaved picks"), "{}", app.message.0);

    // Revert pick, filter to BETA, and press A to toggle only visible rows.
    app.on_key(key(KeyCode::Char(' ')), 27, 70);
    app.on_key(key(KeyCode::Char('/')), 27, 70);
    for ch in ['B', 'E', 'T', 'A'] {
        app.on_key(key(KeyCode::Char(ch)), 27, 70);
    }
    app.on_key(key(KeyCode::Enter), 27, 70);
    app.on_key(key(KeyCode::Char('A')), 27, 70);
    let m = app.vault_modal.as_ref().unwrap();
    assert!(m.picked.contains("BETA_KEY"));
    assert!(!m.picked.contains("ALPHA_KEY"));
}

#[test]
fn add_form_title_border_click_noop_and_field10_ime() {
    let dir = env::temp_dir();
    let cfg = Config {
        projects: vec![proj("alpha", dir.to_str().unwrap(), &["claude"])],
        ..Default::default()
    };
    let mut app = App::new(cfg, None);
    app.on_key(key(KeyCode::Char('a')), 27, 70);
    let area = Size::new(100, 30);
    let popup = app.add_popup(area.into());
    app.on_mouse(
        mouse(
            MouseEventKind::Down(MouseButton::Left),
            popup.x + 4,
            popup.y,
        ),
        area,
        27,
        70,
    );
    assert_eq!(app.mode, Mode::Add);
    assert_eq!(app.add.field, 0);

    app.add.field = 10;
    assert!(app.wants_ascii_ime());
}

#[test]
fn mouse_click_syncs_search_and_narrow_status_preserves_chip() {
    let dir = env::temp_dir();
    let cfg = Config {
        projects: vec![
            proj("alpha", dir.to_str().unwrap(), &["claude"]),
            proj("beta", dir.to_str().unwrap(), &["claude"]),
        ],
        ..Default::default()
    };
    let mut app = App::new(cfg, None);
    app.search.active = true;
    app.search.pi = Some(0);
    app.search.buf.set("err");
    let area = Size::new(100, 30);
    let mut term = Terminal::new(TestBackend::new(area.width, area.height)).unwrap();
    term.draw(|f| app.draw(f)).unwrap();
    app.on_mouse(
        mouse(MouseEventKind::Down(MouseButton::Left), 4, 3),
        area,
        27,
        70,
    );
    app.on_mouse(
        mouse(MouseEventKind::Up(MouseButton::Left), 4, 3),
        area,
        27,
        70,
    );
    assert_eq!(app.selected, 1);
    assert!(!app.search.active);

    app.sys.total = 32_000_000_000;
    app.sys.used = 16_000_000_000;
    app.update_offer = Some("v9.9.9".into());
    let narrow = Size::new(80, 24);
    let mut narrow_term = Terminal::new(TestBackend::new(narrow.width, narrow.height)).unwrap();
    narrow_term.draw(|f| app.draw(f)).unwrap();
    let out = narrow_term.backend().to_string();
    assert!(out.contains("MANAGER"), "{out}");
}

#[test]
fn remove_slot_and_remap_updates_overlays_and_clears_reports_to() {
    let dir = scratch_dir("remap-slot");
    let mk = |name: &str, under: Option<&str>| Project {
        name: name.into(),
        path: dir.clone(),
        command: vec!["sh".into()],
        kind: Kind::Agent,
        autostart: false,
        ledger: false,
        reports_to: under.map(String::from),
        pinned: false,
        restart_on_crash: false,
        worktree: false,
    };
    let mut app = App::new(
        Config {
            projects: vec![mk("wt", None), mk("temp", Some("wt")), mk("prod", None)],
            ..Default::default()
        },
        None,
    );
    app.confirm_remove = Some(1);
    app.quick_reply = Some(crate::app::QuickReply {
        pi: 2,
        tail: Vec::new(),
        typing: false,
        input: LineInput::new(),
    });
    app.gsearch = Some(GSearch {
        query: LineInput::new(),
        hits: vec![GHit { pi: 0, count: 1 }, GHit { pi: 2, count: 3 }],
        sel: 1,
        top: 0,
        vis_rows: std::cell::Cell::new(10),
    });
    app.remove_slot_and_remap(0);
    assert_eq!(app.cfg.projects.len(), 2);
    assert_eq!(app.confirm_remove, Some(0));
    assert_eq!(app.quick_reply.as_ref().map(|q| q.pi), Some(1));
    assert_eq!(app.cfg.projects[0].reports_to, None);
    let gs = app.gsearch.as_ref().unwrap();
    assert_eq!(gs.hits, vec![GHit { pi: 1, count: 3 }]);
    assert_eq!(gs.sel, 0);
    // Typing a message to a project that goes away: nothing gets sent.
    app.mode = Mode::Send;
    app.send_buf.set("for the removed one");
    app.selected = 0;
    app.remove_slot_and_remap(app.order[0]);
    assert!(app.mode == Mode::Manager);
    assert_eq!(app.send_buf.as_str(), "");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn on_paste_routes_to_quick_reply_even_when_mode_is_focus() {
    let dir = scratch_dir("qr-paste");
    let mut app = App::new(
        Config {
            projects: vec![proj("app", dir.to_str().unwrap(), &["sh"])],
            ..Default::default()
        },
        None,
    );
    app.mode = Mode::Focus;
    app.quick_reply = Some(crate::app::QuickReply {
        pi: 0,
        tail: Vec::new(),
        typing: true,
        input: LineInput::new(),
    });
    app.on_paste("hello\nworld".into());
    assert_eq!(
        app.quick_reply.as_ref().unwrap().input.as_str(),
        "helloworld"
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn editing_unpicked_same_provider_model_keeps_active_model() {
    let cfg_file = scratch_dir("model-edit").join("config.toml");
    let _guard = env_lock();
    let prev = env::var_os("AGENTSQUAD_CONFIG");
    env::set_var("AGENTSQUAD_CONFIG", &cfg_file);
    let dir = scratch_dir("model-proj");
    let mut app = App::new(
        Config {
            projects: vec![proj("app", dir.to_str().unwrap(), &["sh"])],
            ..Default::default()
        },
        None,
    );
    app.models_vault.models = vec![
        crate::models::ModelEntry {
            name: "opus".into(),
            provider: crate::models::Provider::Anthropic,
            model: "claude-opus".into(),
            endpoint: "https://api.anthropic.com".into(),
            token: "t1".into(),
        },
        crate::models::ModelEntry {
            name: "sonnet".into(),
            provider: crate::models::Provider::Anthropic,
            model: "claude-sonnet".into(),
            endpoint: "https://api.anthropic.com".into(),
            token: "t2".into(),
        },
    ];
    crate::models::save_models(&app.models_vault).unwrap();
    let mut ed = crate::app::vault::ModelEditor::blank();
    ed.editing_name = Some("sonnet".into());
    ed.provider = crate::models::Provider::Anthropic;
    ed.name.set("sonnet");
    ed.model.set("claude-sonnet-2");
    ed.endpoint.set("https://api.anthropic.com");
    ed.token.set("t2-new");
    let mut modal = VaultModal {
        target: VaultTarget::Project(0),
        sel: 1,
        top: std::cell::Cell::new(0),
        filter: LineInput::new(),
        filtering: false,
        picked: ["opus".to_string()].into_iter().collect(),
        initial_picked: ["opus".to_string()].into_iter().collect(),
        confirm_delete: None,
        kind: VaultKindState::Model {
            project_dotenv: std::collections::BTreeMap::new(),
            reveal: false,
            editor: Some(ed),
        },
    };
    app.save_model_editor(&mut modal);
    assert!(modal.picked.contains("opus"), "{:?}", modal.picked);
    assert!(!modal.picked.contains("sonnet"), "{:?}", modal.picked);
    match prev {
        Some(v) => env::set_var("AGENTSQUAD_CONFIG", v),
        None => env::remove_var("AGENTSQUAD_CONFIG"),
    }
    let _ = fs::remove_dir_all(&dir);
    if let Some(p) = cfg_file.parent() {
        let _ = fs::remove_dir_all(p);
    }
}

#[test]
fn bare_shell_uses_fg_agent_for_stem_and_overrides_stale_claude_usage() {
    let dir = scratch_dir("shell-fg-usage");
    let mut p = proj("dev", dir.to_str().unwrap(), &[]);
    p.command = shell();
    let mut app = App::new(
        Config {
            projects: vec![p],
            ..Default::default()
        },
        None,
    );
    let mut s = Session::spawn(&app.cfg.projects[0], 24, 80).unwrap();
    use std::time::SystemTime;
    let now = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let lim = crate::usage::Limit {
        used_pct: 55.0,
        resets_at: Some(now + 3600),
    };
    s.claude_usage = Some((
        crate::usage::AgentUsage {
            five_hour: Some(lim),
            ..Default::default()
        },
        SystemTime::now(),
    ));
    s.fg_name = Some("agy".into());
    app.sessions[0] = Some(s);
    app.plan_limits = Some(crate::app::PlanLimits {
        at: SystemTime::now(),
        five_hour: Some(lim),
        seven_day: None,
    });
    app.other_limits.insert("agy".into(), vec![("5h", lim)]);

    assert_eq!(app.agent_stem(0).as_deref(), Some("agy"));
    let mut term = Terminal::new(TestBackend::new(140, 30)).unwrap();
    term.draw(|f| app.draw(f)).unwrap();
    let text: String = term
        .backend()
        .buffer()
        .content()
        .iter()
        .map(|c| c.symbol())
        .collect();
    assert!(text.contains("agy"), "{text}");
    assert!(!text.contains("Claude 5h"), "{text}");

    // When `agy` exits back to the bare shell, stem returns to shell and stale Claude usage resumes.
    app.sessions[0].as_mut().unwrap().fg_name = None;
    let shell_stem =
        crate::config::program_stem(&app.cfg.projects[0].command[0]).to_ascii_lowercase();
    assert_eq!(app.agent_stem(0).as_deref(), Some(shell_stem.as_str()));
    term.draw(|f| app.draw(f)).unwrap();
    let text: String = term
        .backend()
        .buffer()
        .content()
        .iter()
        .map(|c| c.symbol())
        .collect();
    assert!(text.contains("Claude 5h"), "{text}");
    drop(app);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn saving_the_edit_form_keeps_a_projects_own_env_and_tool_values() {
    let _guard = env_lock();
    let dir = scratch_dir("edit-keeps-own");
    let project = dir.join("app");
    fs::create_dir_all(&project).unwrap();
    let vars = [
        ("AGENTSQUAD_CONFIG", "config.toml"),
        ("AGENTSQUAD_ENV", "env.toml"),
        ("AGENTSQUAD_TOOLS", "tools.toml"),
    ];
    let prev = vars.map(|(k, _)| env::var_os(k));
    for (k, f) in vars {
        env::set_var(k, dir.join(f));
    }
    let cfg = Config {
        projects: vec![proj("app", project.to_str().unwrap(), &["claude"])],
        ..Default::default()
    };
    save(&cfg).unwrap();
    let var = |k: &str, v: &str| crate::envvault::EnvEntry {
        key: k.into(),
        value: v.into(),
    };
    crate::envvault::save_env(&crate::envvault::EnvVault {
        vars: vec![var("PORT", "3000"), var("SHARED", "1")],
    })
    .unwrap();
    let mut tool = crate::tools::ToolEntry {
        name: "lint".into(),
        kind: crate::tools::ToolKind::Cli,
        command: "lint --mine".into(),
        description: String::new(),
        env: Default::default(),
    };
    crate::tools::apply_tools(&project, std::slice::from_ref(&tool)).unwrap();
    tool.command = "lint --shared".into();
    crate::tools::save_tools(&crate::tools::ToolVault { tools: vec![tool] }).unwrap();
    fs::write(project.join(".env"), "PORT=3001\n").unwrap();

    let mut app = App::new(cfg, None);
    app.open_edit();
    app.add.autostart = true;
    app.add.env.insert("SHARED".into()); // newly ticked: this one is written
    app.save_edit();
    assert_eq!(app.add.err, "");
    assert_eq!(
        fs::read_to_string(project.join(".env")).unwrap(),
        "PORT=3001\nSHARED=1\n"
    );
    let tools_md = fs::read_to_string(project.join(".squad/TOOLS.md")).unwrap();
    assert!(tools_md.contains("lint --mine"), "{tools_md}");
    assert!(app.message.0.contains("kept own PORT"), "{}", app.message.0);
    assert!(app.message.0.contains("kept own lint"), "{}", app.message.0);

    // Unticking still removes it.
    app.open_edit();
    app.add.env.remove("PORT");
    app.save_edit();
    assert_eq!(
        fs::read_to_string(project.join(".env")).unwrap(),
        "SHARED=1\n"
    );
    for ((k, _), v) in vars.iter().zip(prev) {
        match v {
            Some(v) => env::set_var(k, v),
            None => env::remove_var(k),
        }
    }
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn sync_dialog_offers_then_explains_and_masks_the_password() {
    let mut app = App::new(Config::default(), None);
    let mut term = Terminal::new(TestBackend::new(100, 30)).unwrap();
    let mut screen = |app: &mut App| {
        term.draw(|f| app.draw(f)).unwrap();
        let buffer = term.backend().buffer().clone();
        buffer
            .content()
            .iter()
            .map(|c| c.symbol())
            .collect::<String>()
    };
    for heading in [
        "Assets",
        "Knowledge",
        "Connections",
        "Management",
        "LLM endpoints",
    ] {
        assert!(screen(&mut app).contains(heading), "{heading}");
    }
    app.sync_form = Some(crate::app::vault::SyncForm::new(true, false));
    assert!(screen(&mut app).contains("this PC only"));
    app.on_key(key(KeyCode::Char('y')), 30, 100);
    assert!(screen(&mut app).contains("empty private git URL"));
    app.sync_form.as_mut().unwrap().field = 0;
    app.sync_form.as_mut().unwrap().url.clear();
    app.sync_form.as_mut().unwrap().err = "Paste the repository URL.".into();
    app.on_paste("https://example.invalid/me/secrets.git\t\x1b".into());
    let form = app.sync_form.as_ref().unwrap();
    assert_eq!(form.url.as_str(), "https://example.invalid/me/secrets.git");
    assert!(form.err.is_empty());
    app.on_key(key(KeyCode::Tab), 30, 100);
    app.on_paste("hunter2hunter2".into());
    let shown = screen(&mut app);
    assert!(shown.contains("example.invalid") && !shown.contains("hunter2"));
    app.on_key(key(KeyCode::Esc), 30, 100);
    assert!(app.sync_form.is_none());
}

/// Called only by the test that set `AGENTSQUAD_ENV` to `env_file`.
fn sync_through_the_dialog(app: &mut App, dir: &std::path::Path, env_file: &std::path::Path) {
    use crate::envvault::{load_env_from, save_env_to, upsert_env};
    fn wait(app: &mut App) {
        while app.sync_rx.is_some() {
            std::thread::sleep(std::time::Duration::from_millis(20));
            app.poll_sync();
        }
    }
    fn set(env: &std::path::Path, value: &str) {
        let mut vault = load_env_from(env).unwrap();
        upsert_env(&mut vault, "SHARED_API_KEY", value).unwrap();
        save_env_to(&vault, env).unwrap();
    }
    let value = |env: &std::path::Path| {
        let vault = load_env_from(env).unwrap();
        let found = vault.vars.into_iter().find(|v| v.key == "SHARED_API_KEY");
        found.unwrap().value
    };
    const PASSWORD: &str = "correct horse battery";
    let remote = dir.join("remote.git");
    std::process::Command::new("git")
        .args(["init", "-q", "--bare"])
        .arg(&remote)
        .status()
        .unwrap();
    // A vault that already has entries is still offered syncing.
    fs::remove_file(dir.join("secret-sync").join("local-only")).unwrap();
    app.vault_modal = None;
    app.on_key(key(KeyCode::Char('E')), 27, 70);
    app.on_key(key(KeyCode::Char('a')), 27, 70);
    app.on_paste("ANOTHER_KEY".into());
    app.on_key(key(KeyCode::Enter), 27, 70);
    app.on_key(key(KeyCode::Char('y')), 27, 70);
    app.on_paste(remote.display().to_string());
    app.on_key(key(KeyCode::Tab), 27, 70);
    app.on_paste(PASSWORD.into());
    app.on_key(key(KeyCode::Tab), 27, 70);
    app.on_paste(PASSWORD.into());
    app.on_key(key(KeyCode::Enter), 27, 70);
    wait(app);
    assert!(app.sync_form.is_none(), "{}", app.message.0);

    let other = dir.join("other").join("env.toml");
    let url = remote.display().to_string();
    let mut ask = |_| Ok(PASSWORD.to_string());
    crate::secretsync::sync(&other, Some(&url), None, &mut ask).unwrap();
    for (choice, expected) in [('t', "theirs-1"), ('m', "mine-2")] {
        let n = &expected[expected.len() - 1..];
        set(&other, &format!("theirs-{n}"));
        crate::secretsync::sync(&other, None, None, &mut ask).unwrap();
        set(env_file, &format!("mine-{n}"));
        app.on_key(key(KeyCode::Char('s')), 27, 70);
        wait(app);
        let form = app.sync_form.as_ref().expect("asks which side wins");
        assert_eq!(form.conflicts, ["SHARED_API_KEY"]);
        app.on_key(key(KeyCode::Char(choice)), 27, 70);
        wait(app);
        assert!(app.sync_form.is_none(), "{}", app.message.0);
        assert_eq!(value(env_file), expected);
        // Bring the other PC level before the next round.
        crate::secretsync::sync(&other, None, None, &mut ask).unwrap();
    }
}

#[test]
fn prompts_popup_searches_fills_variables_and_restores_a_version() {
    let _guard = env_lock();
    use crate::prompts;
    let dir = env::temp_dir().join(format!("squad-test-popup-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    let env_file = dir.join("env.toml");
    env::set_var("AGENTSQUAD_ENV", &env_file);
    let _ = crate::secretsync::keep_local(&env_file);
    let mut p = prompts::parse("p1", "---\ntitle: Review\n---\nlook at {file}");
    prompts::save(&dir, &p).unwrap();
    p.body = "check {file}".into();
    prompts::save(&dir, &p).unwrap();

    let mut app = App::new(Config::default(), None);
    app.prompts = Some(crate::app::prompts::PromptView::open(dir.clone()).unwrap());
    let mut term = Terminal::new(TestBackend::new(100, 30)).unwrap();
    let mut screen = |app: &mut App| {
        term.draw(|f| app.draw(f)).unwrap();
        let cells = term.backend().buffer().content().iter();
        cells.map(|c| c.symbol()).collect::<String>()
    };
    assert!(screen(&mut app).contains("check {file}"));
    // No session to send to: the popup stays and says so.
    app.on_key(key(KeyCode::Enter), 30, 100);
    assert!(screen(&mut app).contains("Fill in"));
    app.on_paste("main.rs\r\nlib.rs\n".into());
    let shown = screen(&mut app);
    assert!(shown.contains("main.rs⏎lib.rs"), "{shown}");
    assert!(shown.contains("Preview") && shown.contains("check main.rs"));
    app.on_key(key(KeyCode::Enter), 30, 100);
    assert!(app.prompts.is_some() && app.message.0.contains("No project"));
    // A refused send keeps what was typed.
    assert!(screen(&mut app).contains("main.rs⏎lib.rs"));
    app.on_key(key(KeyCode::Esc), 30, 100);
    // History shows the change and restoring brings the old text back.
    app.on_key(key(KeyCode::Char('h')), 30, 100);
    let shown = screen(&mut app);
    assert!(
        shown.contains("- look at {file}") && shown.contains("+ check {file}"),
        "{shown}"
    );
    app.on_key(key(KeyCode::Char('r')), 30, 100);
    assert_eq!(prompts::load(&dir, "p1").unwrap().body, "look at {file}");
    // `e` and `n` only ask the main loop for an editor.
    app.on_key(key(KeyCode::Char('ㄷ')), 30, 100);
    assert!(app.edit_request.take().is_some_and(|r| r.id == "p1"));
    // Delete asks first.
    app.on_key(key(KeyCode::Char('d')), 30, 100);
    app.on_key(key(KeyCode::Char('n')), 30, 100);
    assert!(prompts::load(&dir, "p1").is_some());
    app.on_key(key(KeyCode::Char('d')), 30, 100);
    fs::create_dir_all(dir.join("secret-sync")).unwrap();
    fs::write(dir.join("secret-sync").join("synced"), "x").unwrap();
    app.on_key(key(KeyCode::Char('y')), 30, 100);
    assert!(prompts::deleted(&dir, "p1"));
    assert!(app.message.0.contains("Press s"), "{}", app.message.0);
    // Pasting on the list saves a new prompt; CR is a line break.
    app.paste_prompts("New one\rsecond");
    assert_eq!(
        app.prompts.as_ref().unwrap().current().unwrap().body,
        "New one\nsecond"
    );
    app.on_key(key(KeyCode::Esc), 30, 100);
    assert!(app.prompts.is_none());
    env::remove_var("AGENTSQUAD_ENV");
    let _ = fs::remove_dir_all(&dir);
}

#[cfg(unix)]
#[test]
fn a_prompt_reaches_a_running_session_as_one_paste() {
    use crate::prompts;
    let dir = env::temp_dir().join(format!("squad-test-send-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let p = prompts::parse("p1", "---\ntitle: T\n---\nfirst line\nsecond line");
    prompts::save(&dir.join("prompts"), &p).unwrap();
    for (bracketed, name) in [(true, "paste"), (false, "plain")] {
        let got = dir.join(name);
        let on = if bracketed {
            "printf '\\033[?2004h';"
        } else {
            ""
        };
        let script = format!("stty raw -echo; {on} echo ready; cat > '{}'", got.display());
        let cfg = Config {
            projects: vec![proj(
                "a",
                &dir.display().to_string(),
                &["sh", "-c", &script],
            )],
            ..Default::default()
        };
        let mut app = App::new(cfg, None);
        app.begin_start(0, 24, 80, Vec::new());
        let wait = |app: &mut App, done: &dyn Fn(&App) -> bool| {
            let end = Instant::now() + Duration::from_secs(10);
            while !done(app) {
                assert!(Instant::now() < end, "timed out ({name})");
                app.pump();
                thread::sleep(Duration::from_millis(20));
            }
        };
        wait(&mut app, &|app| {
            app.sessions[0]
                .as_ref()
                .is_some_and(|s| s.parser.screen().contents().contains("ready"))
        });
        app.prompts = Some(crate::app::prompts::PromptView::open(dir.join("prompts")).unwrap());
        let mut term = Terminal::new(TestBackend::new(60, 20)).unwrap();
        term.draw(|f| app.draw(f)).unwrap();
        let cells = term.backend().buffer().content().iter();
        let shown: String = cells.map(|c| c.symbol()).collect();
        assert!(shown.contains("Prompts (1) → a "), "{shown}");
        // An agent waiting for an answer gets nothing typed into it.
        let s = app.sessions[0].as_mut().unwrap();
        let asked = (s.cached_needs_input, s.last_output);
        s.cached_needs_input = true;
        s.last_output = None;
        app.on_key(key(KeyCode::Enter), 24, 80);
        if !bracketed {
            app.on_key(key(KeyCode::Char('y')), 24, 80);
        }
        assert!(app.prompts.is_some());
        assert!(app.message.0.contains("waiting"), "{}", app.message.0);
        let s = app.sessions[0].as_mut().unwrap();
        (s.cached_needs_input, s.last_output) = asked;
        app.on_key(key(KeyCode::Enter), 24, 80);
        if !bracketed {
            assert!(
                app.prompts.is_some(),
                "a plain program is asked about first"
            );
            app.on_key(key(KeyCode::Char('y')), 24, 80);
        }
        assert!(app.prompts.is_none(), "{}", app.message.0);
        let want: &[u8] = if bracketed {
            b"\x1b[200~first line\nsecond line\x1b[201~\r"
        } else {
            b"first line\rsecond line\r"
        };
        wait(&mut app, &|_| {
            fs::read(&got).is_ok_and(|b| b.ends_with(b"\r") && b.len() >= want.len())
        });
        assert_eq!(fs::read(&got).unwrap(), want, "{name}");
        shutdown_all(&mut app.sessions);
    }
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn finish_edit_ignores_whitespace_only_prompt() {
    let dir = std::env::temp_dir().join(format!("squad-test-blank-edit-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let temp = dir.join("edit.md");
    fs::write(&temp, "---\ntitle: Blank\n---\n   \t  \n").unwrap();
    let mut app = App::new(Config::default(), None);
    let req = crate::app::prompts::EditRequest {
        id: "blank".into(),
        text: String::new(),
        agent: None,
    };
    app.finish_edit(&req, Some(("   \t  \n".into(), temp.clone())));
    assert!(app.message.0.contains("Empty prompt"), "{}", app.message.0);
    assert!(!temp.exists());
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn plugins_modal_registers_and_enables_in_local_settings() {
    let _lock = crate::tests::env_lock();
    let dir = std::env::temp_dir().join(format!("squad-test-plugins-ui-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    let proj = dir.join("proj");
    fs::create_dir_all(&proj).unwrap();
    let plugins_file = dir.join("plugins.toml");
    let env_file = dir.join("env.toml");
    std::env::set_var("AGENTSQUAD_ENV", &env_file);
    let _ = crate::secretsync::keep_local(&env_file);
    std::env::set_var("AGENTSQUAD_PLUGINS", &plugins_file);

    let cfg = Config {
        projects: vec![Project {
            name: "agent".into(),
            path: proj.clone(),
            command: vec!["claude".into()],
            kind: Kind::Agent,
            autostart: false,
            restart_on_crash: false,
            reports_to: None,
            ledger: false,
            pinned: false,
            worktree: false,
        }],
        ..Default::default()
    };
    let mut app = App::new(cfg, None);
    app.selected = 0;
    app.on_key(key(KeyCode::Char('B')), 27, 80);
    assert!(app.vault_modal.as_ref().is_some_and(VaultModal::is_plugin));
    assert!(app.vault_modal.as_ref().unwrap().has_editor());
    for ch in "demo@demo-mp".chars() {
        app.on_key(key(KeyCode::Char(ch)), 27, 80);
    }
    app.on_key(key(KeyCode::Tab), 27, 80);
    for ch in "org/demo-mp".chars() {
        app.on_key(key(KeyCode::Char(ch)), 27, 80);
    }
    app.on_key(key(KeyCode::Enter), 27, 80);
    assert_eq!(app.plugins_vault.plugins.len(), 1);
    app.on_key(key(KeyCode::Enter), 27, 80);
    assert!(app.vault_modal.is_none());
    let raw = fs::read_to_string(proj.join(".claude/settings.local.json")).unwrap();
    assert!(raw.contains("\"demo@demo-mp\": true"), "{raw}");
    assert!(raw.contains("\"org/demo-mp\""), "{raw}");

    // Renaming a plugin removes the old ID from modal.picked instead of leaving both checked.
    app.on_key(key(KeyCode::Char('B')), 27, 80);
    app.on_key(key(KeyCode::Char('e')), 27, 80);
    app.on_key(key(KeyCode::BackTab), 27, 80);
    for _ in 0.."demo@demo-mp".len() {
        app.on_key(key(KeyCode::Backspace), 27, 80);
    }
    for ch in "demo2@demo-mp".chars() {
        app.on_key(key(KeyCode::Char(ch)), 27, 80);
    }
    app.on_key(key(KeyCode::Enter), 27, 80);
    let modal = app.vault_modal.as_ref().unwrap();
    assert!(modal.picked.contains("demo2@demo-mp"));
    assert!(!modal.picked.contains("demo@demo-mp"));

    std::env::remove_var("AGENTSQUAD_PLUGINS");
    std::env::remove_var("AGENTSQUAD_ENV");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_new_prompt_is_not_hidden_by_the_search() {
    let _guard = env_lock();
    let dir = env::temp_dir().join(format!("squad-test-new-search-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    env::set_var("AGENTSQUAD_PROMPTS", &dir);
    env::set_var("AGENTSQUAD_ENV", dir.join("env.toml"));
    let _ = crate::secretsync::keep_local(&dir.join("env.toml"));
    let mut app = App::new(Config::default(), None);
    let mut view = crate::app::prompts::PromptView::open(dir.clone()).unwrap();
    view.query.set("zzz");
    app.prompts = Some(view);
    let req = crate::app::prompts::EditRequest {
        id: "fresh".into(),
        text: String::new(),
        agent: None,
    };
    app.finish_edit(&req, Some(("hello".into(), dir.join("edit.tmp"))));
    let v = app.prompts.as_ref().unwrap();
    assert_eq!(v.current().map(|p| p.id.as_str()), Some("fresh"));
    env::remove_var("AGENTSQUAD_PROMPTS");
    env::remove_var("AGENTSQUAD_ENV");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn management_info_popups_open_and_close_by_their_keys() {
    let _guard = env_lock();
    let dir = env::temp_dir().join(format!("squad-test-info-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    env::set_var("AGENTSQUAD_ENV", dir.join("env.toml"));
    fs::write(dir.join("broken.toml"), "token = \"s3cret").unwrap();
    let mut app = App::new(Config::default(), None);
    let mut term = Terminal::new(TestBackend::new(100, 30)).unwrap();
    for (c, want) in [
        ('Y', "keeps everything local"),
        ('Q', "Plan limits"),
        ('D', "broken.toml: not valid TOML"),
    ] {
        app.on_key(key(KeyCode::Char(c)), 30, 100);
        let end = Instant::now() + Duration::from_secs(20);
        while app.info.as_ref().is_some_and(|v| v.rx.is_some()) {
            assert!(Instant::now() < end, "{c} timed out");
            app.poll_info();
            thread::sleep(Duration::from_millis(10));
        }
        term.draw(|f| app.draw(f)).unwrap();
        let cells = term.backend().buffer().content().iter();
        let shown: String = cells.map(|c| c.symbol()).collect();
        assert!(shown.contains(want), "{c}: {shown}");
        // The status bar does not offer the manager's keys under a popup.
        assert!(!shown.contains("q quit"), "{c}: {shown}");
        assert!(!shown.contains("s3cret"));
        app.on_key(key(KeyCode::Char(c)), 30, 100);
        assert!(app.info.is_none(), "{c}");
    }
    env::remove_var("AGENTSQUAD_ENV");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn subagents_are_listed_copied_edited_and_kept_when_deleted() {
    use crate::app::prompts::EditRequest;
    let dir = scratch_dir("subagents");
    let (user, project) = (dir.join("user"), dir.join("proj"));
    fs::create_dir_all(user.join("sub")).unwrap();
    let body = "---\nname: reviewer\ndescription: reads\n---\nhi\n";
    fs::write(user.join("sub").join("r.md"), body).unwrap();
    let mut app = App::new(Config::default(), None);
    app.agents = Some(crate::app::agents::AgentsView::open(
        user.clone(),
        Some(project.clone()),
    ));
    app.on_key(key(KeyCode::Char('c')), 30, 100);
    assert_eq!(fs::read_to_string(project.join("r.md")).unwrap(), body);
    // The project's own edit survives another copy.
    fs::write(project.join("r.md"), "---\nname: reviewer\n---\nmine\n").unwrap();
    app.agents.as_mut().unwrap().reload(None);
    app.on_key(key(KeyCode::Char('c')), 30, 100);
    assert!(
        app.message.0.contains("nothing copied"),
        "{}",
        app.message.0
    );

    let temp = dir.join("edit.tmp");
    let finish = |app: &mut App, request: &EditRequest, text: &str| {
        fs::write(&temp, text).unwrap();
        app.finish_edit(request, Some((text.into(), temp.clone())));
    };
    // A new one needs a safe name and a description.
    app.on_key(key(KeyCode::Char('n')), 30, 100);
    let new = app.edit_request.take().unwrap();
    for bad in [
        "---\nname: ../x\ndescription: d\n---\n",
        "---\nname: ok\ndescription: \n---\n",
        "---\nname: r\ndescription: d\n---\n",
    ] {
        fs::write(user.join("r.md"), "keep").unwrap();
        finish(&mut app, &new, bad);
        assert!(app.message.0.contains("your text is in"), "{bad}");
        assert!(temp.exists());
        assert_eq!(fs::read_to_string(user.join("r.md")).unwrap(), "keep");
    }
    finish(&mut app, &new, "---\nname: fresh\ndescription: d\n---\n");
    assert!(user.join("fresh.md").is_file() && !temp.exists());

    // A file changed during the edit is not overwritten.
    let stale = EditRequest {
        id: "subagent".into(),
        text: "old".into(),
        agent: Some(user.join("fresh.md")),
    };
    finish(&mut app, &stale, "new");
    assert!(app.message.0.contains("changed while"), "{}", app.message.0);

    // `/` narrows the list; `N` writes into the project's folder.
    for c in "/fre".chars() {
        app.on_key(key(KeyCode::Char(c)), 30, 100);
    }
    assert_eq!(app.agents.as_ref().unwrap().items.len(), 1);
    app.on_key(key(KeyCode::Esc), 30, 100);
    assert!(app.agents.as_ref().unwrap().items.len() > 1);
    app.on_key(key(KeyCode::Char('N')), 30, 100);
    let new = app.edit_request.take().unwrap();
    finish(&mut app, &new, "---\nname: local\ndescription: d\n---\n");
    assert!(project.join("local.md").is_file());

    let view = app.agents.as_mut().unwrap();
    view.reload(Some(&user.join("fresh.md")));
    app.on_key(key(KeyCode::Char('d')), 30, 100);
    app.on_key(key(KeyCode::Char('y')), 30, 100);
    assert!(!user.join("fresh.md").exists());
    assert!(user.join("fresh.md.deleted").is_file());
    let mut term = Terminal::new(TestBackend::new(100, 30)).unwrap();
    term.draw(|f| app.draw(f)).unwrap();
    let cells = term.backend().buffer().content().iter();
    let shown: String = cells.map(|c| c.symbol()).collect();
    assert!(shown.contains("proj reviewer"), "{shown}");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_paste_goes_into_the_sync_form_and_nowhere_else() {
    let _guard = env_lock();
    let dir = scratch_dir("sync-paste");
    let prompt_dir = dir.join("prompts");
    env::set_var("AGENTSQUAD_ENV", dir.join("env.toml"));
    let mut app = App::new(Config::default(), None);
    let mut term = Terminal::new(TestBackend::new(100, 30)).unwrap();
    for from_prompts in [true, false] {
        if from_prompts {
            app.prompts = Some(crate::app::prompts::PromptView::open(prompt_dir.clone()).unwrap());
        } else {
            app.on_key(key(KeyCode::Char('Y')), 30, 100);
        }
        app.on_key(key(KeyCode::Char('s')), 30, 100);
        let field = app.sync_form.as_ref().expect("the connect form").field;
        app.on_paste("pasted-secret".into());
        let form = app.sync_form.as_ref().unwrap();
        let typed = [&form.url, &form.password, &form.repeat][field].as_str();
        assert!(typed.ends_with("pasted-secret"), "{from_prompts}: {typed}");
        term.draw(|f| app.draw(f)).unwrap();
        let cells = term.backend().buffer().content().iter();
        let shown: String = cells.map(|c| c.symbol()).collect();
        assert!(shown.contains("Password"), "{shown}");
        assert!(crate::prompts::load_all(&prompt_dir).unwrap().is_empty());
        app.sync_form = None;
        app.prompts = None;
        app.info = None;
    }
    env::remove_var("AGENTSQUAD_ENV");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn agy_shows_the_quota_of_the_picked_model() {
    let dir = env::temp_dir();
    let path = dir.to_str().unwrap();
    let cfg = Config {
        projects: vec![
            proj("a", path, &["agy"]),
            proj("b", path, &["agy", "--model", "Claude Sonnet"]),
            proj("c", path, &["gemini"]),
        ],
        ..Default::default()
    };
    let mut app = App::new(cfg, None);
    app.agy_model = Some("Gemini Helium (High)".into());
    assert_eq!(app.limits_key(0, "agy"), "agy");
    assert_eq!(app.limits_key(1, "agy"), "agy-claude");
    assert_eq!(app.limits_key(2, "gemini"), "agy");
    assert_eq!(app.limits_key(0, "codex"), "codex");
    app.agy_model = Some("Claude Sonnet".into());
    assert_eq!(app.limits_key(0, "agy"), "agy-claude");
}

#[test]
fn a_long_prompt_preview_can_be_scrolled() {
    use crate::prompts;
    let dir = scratch_dir("preview-scroll");
    let body = format!("{{x}}\n{}LAST LINE", "row\n".repeat(60));
    let p = prompts::parse("p1", &format!("---\ntitle: Long\n---\n{body}"));
    prompts::save(&dir, &p).unwrap();
    let mut app = App::new(Config::default(), None);
    app.prompts = Some(crate::app::prompts::PromptView::open(dir.clone()).unwrap());
    let mut term = Terminal::new(TestBackend::new(100, 20)).unwrap();
    app.on_key(key(KeyCode::Enter), 20, 100);
    let mut screen = |app: &mut App| {
        term.draw(|f| app.draw(f)).unwrap();
        let cells = term.backend().buffer().content().iter();
        cells.map(|c| c.symbol()).collect::<String>()
    };
    assert!(!screen(&mut app).contains("LAST LINE"));
    for _ in 0..10 {
        app.on_key(key(KeyCode::PageDown), 20, 100);
    }
    assert!(screen(&mut app).contains("LAST LINE"));
    // Extra presses do not pile up: a few PgUp come straight back.
    for _ in 0..9 {
        app.on_key(key(KeyCode::PageUp), 20, 100);
    }
    assert!(screen(&mut app).contains("Fill in"));
    app.on_key(key(KeyCode::PageDown), 20, 100);
    app.on_key(key(KeyCode::Char('z')), 20, 100);
    assert!(
        screen(&mut app).contains("Fill in"),
        "typing shows the field"
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn dragging_over_a_popup_selects_its_text_without_the_borders() {
    let mut app = App::new(Config::default(), None);
    app.mode = Mode::Help;
    let area = Size::new(100, 30);
    let mut term = Terminal::new(TestBackend::new(area.width, area.height)).unwrap();
    term.draw(|f| app.draw(f)).unwrap();
    let buf = term.backend().buffer().clone();
    let (col, row) = (0..area.height)
        .flat_map(|y| (0..area.width).map(move |x| (x, y)))
        .find(|&(x, y)| {
            "Navigation"
                .chars()
                .zip(x..area.width)
                .map(|(c, x)| buf[(x, y)].symbol() == c.to_string())
                .filter(|&ok| ok)
                .count()
                == 10
        })
        .unwrap();
    let down = MouseEventKind::Down(MouseButton::Left);
    app.on_mouse(mouse(down, col, row), area, 27, 70);
    let drag = MouseEventKind::Drag(MouseButton::Left);
    app.on_mouse(mouse(drag, col + 9, row), area, 27, 70);
    term.draw(|f| app.draw(f)).unwrap();
    assert_eq!(app.screen_text, "Navigation");
    // Past the popup's edge and onto the next row: still only its own text.
    app.on_mouse(mouse(drag, 99, row + 1), area, 27, 70);
    term.draw(|f| app.draw(f)).unwrap();
    assert!(app.screen_text.contains("Enter"), "{}", app.screen_text);
    assert!(!app.screen_text.contains('│'), "{}", app.screen_text);
    assert_eq!(app.mode, Mode::Help);
}

#[test]
fn a_press_waits_for_release_and_a_wobble_is_still_a_click() {
    let dir = env::temp_dir();
    let cfg = Config {
        projects: vec![
            proj("alpha", dir.to_str().unwrap(), &["claude"]),
            proj("beta", dir.to_str().unwrap(), &["claude"]),
        ],
        ..Default::default()
    };
    let mut app = App::new(cfg, None);
    let area = Size::new(100, 30);
    let mut term = Terminal::new(TestBackend::new(area.width, area.height)).unwrap();
    term.draw(|f| app.draw(f)).unwrap();
    let down = MouseEventKind::Down(MouseButton::Left);
    let drag = MouseEventKind::Drag(MouseButton::Left);
    let up = MouseEventKind::Up(MouseButton::Left);
    // A drag from a row copies it and does not select it.
    app.on_mouse(mouse(down, 4, 3), area, 27, 70);
    assert_eq!(app.selected, 0);
    app.on_mouse(mouse(drag, 12, 3), area, 27, 70);
    app.screen_text.clear();
    app.on_mouse(mouse(up, 12, 3), area, 27, 70);
    assert_eq!(app.selected, 0);
    // One column of slip is a click.
    app.on_mouse(mouse(down, 4, 3), area, 27, 70);
    app.on_mouse(mouse(drag, 5, 3), area, 27, 70);
    app.on_mouse(mouse(up, 5, 3), area, 27, 70);
    assert_eq!(app.selected, 1);
}

#[test]
fn a_long_word_wrapped_by_a_popup_copies_as_one_line() {
    let mut app = App::new(Config::default(), None);
    let long = format!("https://example.com/{}", "a".repeat(150));
    app.info = Some(crate::app::info::InfoView {
        kind: crate::app::info::InfoKind::Doctor,
        lines: vec![(crate::app::info::Tone::Plain, long.clone())],
        scroll: Default::default(),
        rx: None,
    });
    let area = Size::new(100, 30);
    let popup = history_popup(area.into());
    let mut term = Terminal::new(TestBackend::new(area.width, area.height)).unwrap();
    term.draw(|f| app.draw(f)).unwrap();
    let down = MouseEventKind::Down(MouseButton::Left);
    let drag = MouseEventKind::Drag(MouseButton::Left);
    app.on_mouse(mouse(down, popup.x + 1, popup.y + 1), area, 27, 70);
    app.on_mouse(mouse(drag, popup.right() - 2, popup.y + 4), area, 27, 70);
    term.draw(|f| app.draw(f)).unwrap();
    assert_eq!(app.screen_text.trim_end(), long);

    // Rows of words that reach the edge stay separate rows.
    let words = "ab ".repeat(100);
    app.info.as_mut().unwrap().lines = vec![(crate::app::info::Tone::Plain, words)];
    app.on_mouse(mouse(down, popup.x + 1, popup.y + 1), area, 27, 70);
    app.on_mouse(mouse(drag, popup.right() - 2, popup.y + 2), area, 27, 70);
    term.draw(|f| app.draw(f)).unwrap();
    assert!(app.screen_text.contains('\n'), "{}", app.screen_text);
}
