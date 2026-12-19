use super::*;

#[test]
fn cpu_percent_normalizes_by_cores() {
    // 1 s of CPU time (1e7 ticks) over 1 s wall on 4 cores = 25%.
    assert_eq!(cpu_percent(0, 10_000_000, 1.0, 4), 25.0);
    assert_eq!(cpu_percent(10, 10, 1.0, 4), 0.0);
    // A shrinking tree (a child exited) never goes negative.
    assert_eq!(cpu_percent(500, 100, 1.0, 4), 0.0);
    assert_eq!(cpu_percent(0, 1, 0.0, 4), 0.0, "zero interval");
    assert_eq!(cpu_percent(0, u64::MAX, 1.0, 1), 100.0, "clamped");
}
#[test]
fn sys_cpu_percent_uses_idle_share() {
    // Over the interval: 100 ticks total, 75 of them idle => 25% busy.
    assert_eq!(sys_cpu_percent((0, 0, 0), (75, 80, 20)), 25.0);
    assert_eq!(
        sys_cpu_percent((5, 10, 10), (5, 10, 10)),
        0.0,
        "no time passed"
    );
}
#[test]
fn mem_and_usage_labels() {
    assert_eq!(mem_label(0), "0M");
    assert_eq!(mem_label(340 << 20), "340M");
    assert_eq!(mem_label(1 << 30), "1.0G");
    assert_eq!(mem_label(5 * (1 << 29)), "2.5G");
    let u = Usage {
        cpu: 12.4,
        mem: 340 << 20,
    };
    assert_eq!(usage_label(u), "12% 340M");
    let sys = SysUsage {
        cpu: 23.0,
        used: 5 << 30,
        total: 16 << 30,
        prev: None,
    };
    assert_eq!(sys.summary(), "CPU 23% · RAM 5.0G/16.0G");
    assert_eq!(sys.style().fg, Some(Color::DarkGray));
    let hot = SysUsage { cpu: 95.0, ..sys };
    assert_eq!(hot.style().fg, Some(Color::Red));
    let warm = SysUsage {
        cpu: 1.0,
        used: 12 << 30,
        total: 16 << 30,
        prev: None,
    };
    assert_eq!(warm.style().fg, Some(Color::Yellow), "75% RAM warns");
}
#[test]
#[cfg(any(windows, target_os = "macos"))]
fn probes_read_real_numbers() {
    let (times, (total, avail)) = system_snapshot().expect("system snapshot");
    assert!(total > 0 && avail <= total);
    assert!(times.1 + times.2 > 0);
    // `ps` reports CPU time in 10 ms steps: burn enough that it is not 0.
    let start = std::time::Instant::now();
    while start.elapsed() < Duration::from_millis(150) {
        std::hint::black_box(0u64);
    }
    let (cpu, mem) = tree_usage(std::process::id()).expect("tree usage");
    assert!(cpu > 0, "this test process has used some CPU");
    assert!(mem > 0, "this test process has a working set");
    let mut s = SysUsage::default();
    s.apply(system_snapshot().unwrap());
    std::thread::sleep(Duration::from_millis(50));
    s.apply(system_snapshot().unwrap());
    assert!(s.total > 0 && s.used > 0 && (0.0..=100.0).contains(&s.cpu));
    // Cost of one round on this machine; it is why measuring is off-thread.
    let t = Instant::now();
    let m = measure(&[(0, std::process::id())]);
    eprintln!("measure() took {:?}", t.elapsed());
    assert_eq!(m.procs.len(), 1);
}

#[test]
#[cfg(unix)]
fn ps_table_strips_the_login_shell_dash() {
    let table = crate::sys::snapshot_table();
    assert!(
        !table.names.values().any(|n| n.starts_with('-')),
        "login shells must read as zsh, not -zsh"
    );
}

#[test]
fn mem_limit_flags_only_above_and_zero_disables() {
    let u = Usage {
        cpu: 0.0,
        mem: 3 << 20,
    };
    assert!(over_mem_limit(u, 2 << 20));
    assert!(!over_mem_limit(u, 3 << 20));
    assert!(!over_mem_limit(u, 0));
}
#[test]
fn top_processes_lists_biggest_first_and_includes_self() {
    let top = top_processes(10_000);
    assert!(top.windows(2).all(|w| w[0].mem >= w[1].mem));
    assert!(top.iter().any(|p| p.pid == std::process::id()));
    assert_eq!(top_processes(3).len(), 3);
}
#[test]
fn kill_recheck_decision_cases() {
    // A fresh refusal always wins.
    assert_eq!(
        kill_recheck_decision(Some("system process"), Some("a"), Some("a")),
        Some("system process")
    );
    // Same command line: stale row, same owner.
    assert_eq!(kill_recheck_decision(None, Some("a"), Some("a")), None);
    // Recycled PID with a different command line: refuse.
    assert_eq!(
        kill_recheck_decision(None, Some("old"), Some("new")),
        Some("process changed since the list was read")
    );
    // Exited since: refuse instead of killing whatever reused the PID next.
    assert_eq!(
        kill_recheck_decision(None, Some("old"), None),
        Some("process is already gone")
    );
    // No command line recorded: fall back to the refusal rules.
    assert_eq!(kill_recheck_decision(None, None, Some("x")), None);
    assert_eq!(kill_recheck_decision(None, None, None), None);
}

#[test]
fn kill_refusal_protects_squad_and_system() {
    assert!(kill_refusal(std::process::id()).is_some(), "squad itself");
    assert!(kill_refusal(1).is_some(), "init/launchd");
}
#[test]
fn ancestors_walk_up_and_stop_at_loops() {
    let parents: std::collections::HashMap<u32, u32> =
        [(5, 4), (4, 3), (3, 0), (8, 9), (9, 8)].into();
    assert_eq!(crate::sys::ancestors_of(5, &parents), vec![4, 3]);
    assert_eq!(
        crate::sys::ancestors_of(8, &parents),
        vec![9],
        "loop ends the walk"
    );
    assert!(crate::sys::ancestors_of(99, &parents).is_empty());
}
#[test]
fn top_processes_knows_its_own_parent() {
    let me = top_processes(10_000)
        .into_iter()
        .find(|p| p.pid == std::process::id())
        .unwrap();
    assert!(me.ppid > 0 && me.ancestors.first() == Some(&me.ppid));
}

#[test]
fn tree_walk_drops_children_older_than_their_parent() {
    // pid 1 was born at 100. pid 2 names 1 as parent but is older: its real
    // parent died and 1 is that pid handed out again. 4 hangs under 2.
    let children = std::collections::HashMap::from([(1, vec![2, 3]), (2, vec![4])]);
    let born = |pid| {
        [(1, 100), (2, 50), (3, 150), (4, 60)]
            .into_iter()
            .find(|b| b.0 == pid)
            .map(|b| b.1)
    };
    assert_eq!(crate::sys::walk_tree(1, &children, born), vec![1, 3]);
    // A child whose time cannot be read under a parent whose time can (a
    // protected stranger that denies the query) is left out.
    let hidden = |pid| (pid != 3).then_some(100);
    assert_eq!(crate::sys::walk_tree(1, &children, hidden), vec![1, 2, 4]);
    // No parent time to compare against: every edge is kept.
    let mut all = crate::sys::walk_tree(1, &children, |_| None);
    all.sort_unstable();
    assert_eq!(all, vec![1, 2, 3, 4]);
}

#[test]
fn parse_cputime_handles_days_hours_minutes_seconds() {
    assert_eq!(crate::sys::parse_cputime("0:01.50"), 15_000_000);
    assert_eq!(crate::sys::parse_cputime("1:02:03"), 37_230_000_000);
    assert_eq!(
        crate::sys::parse_cputime("1-00:00:05"),
        (86_405.0 * 1e7) as u64
    );
    assert_eq!(crate::sys::parse_cputime("invalid"), 0);
}

#[cfg(unix)]
#[test]
fn kill_refusal_blocks_same_process_group_leader() {
    let mut table = crate::sys::ProcTable {
        children: std::collections::HashMap::new(),
        names: std::collections::HashMap::new(),
        usage: std::collections::HashMap::new(),
        pgid: std::collections::HashMap::new(),
    };
    // Sibling leader P (pid 500) shares pgid 500 with squad (pid 600).
    table.pgid.insert(500, 500);
    table.pgid.insert(600, 500);
    assert_eq!(
        crate::sys::kill_refusal_in_table(500, 600, &table),
        Some("squad runs inside it")
    );
    // Unrelated group is allowed.
    table.pgid.insert(700, 700);
    assert_eq!(crate::sys::kill_refusal_in_table(700, 600, &table), None);
}
