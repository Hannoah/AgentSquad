//! End to end: `squad` hands the terminal to `$EDITOR` for a prompt while a
//! busy session keeps running, then takes it back. Run on purpose:
//! `cargo test --test prompt_editor_e2e -- --ignored --nocapture`

#![cfg(unix)]

use portable_pty::{native_pty_system, CommandBuilder, PtySize};
use std::{
    fs,
    io::{Read, Write},
    os::unix::fs::PermissionsExt,
    sync::{Arc, Mutex},
    thread,
    time::Duration,
};

#[test]
#[ignore = "end to end, ~15 s, timing based"]
fn editing_a_prompt_does_not_stall_sessions() {
    let root = std::env::temp_dir().join(format!("squad-e2e-edit-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    let project = root.join("demo");
    fs::create_dir_all(&project).unwrap();
    fs::create_dir_all(root.join("home")).unwrap();
    let ticks = root.join("ticks");
    // A session that prints far more than the output channel holds.
    let agent = root.join("agent.sh");
    fs::write(
        &agent,
        format!(
            "#!/bin/sh\ni=0\nwhile true; do i=$((i+1)); head -c 60000 /dev/zero | tr '\\0' x; echo $i > '{}'; sleep 0.05; done\n",
            ticks.display()
        ),
    )
    .unwrap();
    // The "editor": remembers the tick count, waits, and writes a prompt.
    let editor = root.join("editor.sh");
    fs::write(
        &editor,
        format!(
            "#!/bin/sh\ncat '{t}' > '{r}/before'\nsleep 3\ncat '{t}' > '{r}/after'\nprintf -- '---\\ntitle: 한글 제목\\n---\\n본문\\n' > \"$1\"\n",
            t = ticks.display(),
            r = root.display()
        ),
    )
    .unwrap();
    fs::set_permissions(&editor, fs::Permissions::from_mode(0o755)).unwrap();
    let config = root.join("config.toml");
    fs::write(
        &config,
        format!(
            "version = 1\n\n[[projects]]\nname = \"demo\"\npath = '{}'\nkind = \"agent\"\ncommand = ['sh', '{}']\n",
            project.display(),
            agent.display()
        ),
    )
    .unwrap();

    let pty = native_pty_system()
        .openpty(PtySize {
            rows: 30,
            cols: 100,
            pixel_width: 0,
            pixel_height: 0,
        })
        .unwrap();
    let mut cmd = CommandBuilder::new(env!("CARGO_BIN_EXE_squad"));
    cmd.args(["start", "demo"]);
    cmd.env("AGENTSQUAD_CONFIG", &config);
    cmd.env("AGENTSQUAD_NO_UPDATE_CHECK", "1");
    for (var, name) in [
        ("AGENTSQUAD_ENV", "env.toml"),
        ("AGENTSQUAD_PROMPTS", "prompts"),
        ("AGENTSQUAD_MEMORY", "memory"),
        ("HOME", "home"),
    ] {
        cmd.env(var, root.join(name));
    }
    cmd.env("EDITOR", &editor);
    cmd.env_remove("VISUAL");
    let mut child = pty.slave.spawn_command(cmd).unwrap();
    drop(pty.slave);
    let mut reader = pty.master.try_clone_reader().unwrap();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let sink = seen.clone();
    thread::spawn(move || {
        let mut buf = [0u8; 8192];
        while let Ok(n) = reader.read(&mut buf) {
            if n == 0 {
                break;
            }
            sink.lock().unwrap().extend_from_slice(&buf[..n]);
        }
    });
    let mut writer = pty.master.take_writer().unwrap();
    let mut press = |bytes: &[u8], wait: u64| {
        writer.write_all(bytes).unwrap();
        writer.flush().unwrap();
        thread::sleep(Duration::from_millis(wait));
    };
    thread::sleep(Duration::from_secs(3));
    press(b"\x11", 500); // Ctrl+Q: back to the manager
    press(b"P", 800);
    press(b"n", 1500);
    // The editor sleeps 3 s: what arrives from here on is squad coming back.
    seen.lock().unwrap().clear();
    press(b"/", 4000);

    let count = |name: &str| -> u64 {
        fs::read_to_string(root.join(name))
            .ok()
            .and_then(|s| s.trim().parse().ok())
            .unwrap_or(0)
    };
    let saved: Vec<String> = fs::read_dir(root.join("prompts"))
        .unwrap()
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "md"))
        .map(|e| fs::read_to_string(e.path()).unwrap())
        .collect();
    let screen = String::from_utf8_lossy(&seen.lock().unwrap()).into_owned();
    let _ = child.kill();
    let (before, after) = (count("before"), count("after"));
    assert!(after > before + 10, "session stalled: {before} -> {after}");
    assert!(saved.len() == 1 && saved[0].contains("본문"), "{saved:?}");
    assert!(
        screen.contains("Prompts"),
        "squad did not draw the popup again"
    );
    let _ = fs::remove_dir_all(&root);
}
