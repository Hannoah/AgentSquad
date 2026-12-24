//! End to end: paste indented JSON into the Claude settings editor of the real
//! `squad` in a pseudo-terminal. On Windows a paste arrives as one key event
//! per character, so its tabs and line ends must not act as Tab and Enter.
//! `cargo test --test paste_e2e -- --ignored --nocapture`

use portable_pty::{native_pty_system, CommandBuilder, PtySize};
use std::{
    fs,
    io::{Read, Write},
    thread,
    time::Duration,
};

#[test]
#[ignore = "end to end, ~17 s, timing based"]
fn a_pasted_settings_file_waits_for_enter() {
    let root = std::env::temp_dir().join(format!("squad-paste-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    fs::write(root.join("config.toml"), "version = 1\n").unwrap();
    let vault = root.join("claude_settings.toml");

    let pty = native_pty_system()
        .openpty(PtySize {
            rows: 30,
            cols: 100,
            pixel_width: 0,
            pixel_height: 0,
        })
        .unwrap();
    let mut cmd = CommandBuilder::new(env!("CARGO_BIN_EXE_squad"));
    cmd.env("AGENTSQUAD_CONFIG", root.join("config.toml"));
    cmd.env("AGENTSQUAD_NO_UPDATE_CHECK", "1");
    // Nothing of the person's own agents is read or written.
    for home in ["HOME", "USERPROFILE", "CODEX_HOME", "CLAUDE_CONFIG_DIR"] {
        cmd.env(home, &root);
    }
    let mut child = pty.slave.spawn_command(cmd).unwrap();
    drop(pty.slave);
    let mut reader = pty.master.try_clone_reader().unwrap();
    thread::spawn(move || {
        let mut buf = [0u8; 8192];
        while reader.read(&mut buf).is_ok_and(|n| n > 0) {} // drain so the pty never blocks
    });
    let mut writer = pty.master.take_writer().unwrap();
    let mut send = |text: &str, wait_ms: u64| {
        writer.write_all(text.as_bytes()).unwrap();
        writer.flush().unwrap();
        thread::sleep(Duration::from_millis(wait_ms));
    };

    thread::sleep(Duration::from_secs(2));
    send("C", 700); // an empty vault opens on its editor
    let rules: String = (0..40)
        .map(|i| format!("\t\t\t\"Bash(tool{i} *)\",\r"))
        .collect();
    let paste = format!(
        "{{\r\t\"model\": \"opus\",\r\t\"permissions\": {{\r\t\t\"allow\": [\r{rules}\t\t\t\"Read\"\r\t\t]\r\t}}\r}}\r\r"
    );
    // Long enough for a debug build to read it all: an Enter sent while it still
    // reads counts as part of the paste.
    send(&paste, 12_000);
    let early = vault.exists();
    send("\r", 700);
    let saved = fs::read_to_string(&vault).unwrap_or_default();
    let _ = child.kill();
    let _ = child.wait();
    let _ = fs::remove_dir_all(&root);
    println!("{saved}");
    assert!(!early, "the paste saved itself");
    assert_eq!(saved.matches("[[settings]]").count(), 2, "{saved}");
    assert!(saved.contains("Bash(tool39 *)") && saved.contains("opus"));
}
