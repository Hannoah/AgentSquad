use super::*;
use crate::app::App;
use crate::claude_settings::*;
use crate::json;
use std::{collections::BTreeSet, path::Path};

fn set(names: &[&str]) -> BTreeSet<String> {
    names.iter().map(|s| s.to_string()).collect()
}
fn entry(name: &str, json: &str) -> SettingEntry {
    entries_from_input(name, json, None).unwrap().remove(0)
}
fn read(dir: &Path) -> String {
    let text = fs::read_to_string(dir.join(".claude/settings.local.json")).unwrap();
    one_line(&json::parse(&text).unwrap())
}

#[test]
fn setting_blocks_merge_and_come_out_without_touching_the_rest() {
    let _guard = env_lock();
    let dir = scratch_dir("claude-settings");
    env::set_var("AGENTSQUAD_CLAUDE_SETTINGS", dir.join("vault.toml"));
    crate::ledger::install_claude_settings(&dir).unwrap();
    let file = dir.join(".claude/settings.local.json");
    let mut root = json::parse(&fs::read_to_string(&file).unwrap()).unwrap();
    root.set(
        "permissions",
        json::parse(r#"{"allow":["Bash(mine)"]}"#).unwrap(),
    );
    fs::write(&file, root.to_pretty()).unwrap();
    let start = read(&dir);

    let vault = SettingVault {
        settings: vec![
            entry("a", r#"{"permissions":{"allow":["Shared","OnlyA"]}}"#),
            entry(
                "b",
                r#"{"permissions":{"allow":["Shared"],"deny":["X"]},"model":"opus",
                   "hooks":{"Stop":[{"hooks":[{"type":"command","command":"echo hi"}]}]},
                   "statusLine":{"type":"command","command":"my-line"}}"#,
            ),
            entry("c", r#"{"model":"sonnet"}"#),
        ],
    };
    let sync = |p: &[&str], b: &[&str]| sync_project_settings(&dir, &vault, &set(p), &set(b));
    assert_eq!(sync(&["a", "b"], &[]).unwrap(), (2, 0));
    assert_eq!(applied_names(&vault, &dir), set(&["a", "b"]));

    // Squad's own refresh at session start leaves the block's hook and line.
    crate::ledger::install_claude_settings(&dir).unwrap();
    assert_eq!(applied_names(&vault, &dir), set(&["a", "b"]));

    // Two blocks at odds write nothing.
    let before = read(&dir);
    assert!(sync(&["a", "b", "c"], &["a", "b"]).is_err());
    assert_eq!(read(&dir), before);

    // A value the remaining block also holds stays; the hand-written one too.
    assert_eq!(sync(&["b"], &["a", "b"]).unwrap(), (0, 1));
    let now = read(&dir);
    assert!(now.contains("Shared") && now.contains("Bash(mine)") && !now.contains("OnlyA"));

    // The last one out leaves the file as it was once squad refreshes it.
    assert_eq!(sync(&[], &["b"]).unwrap(), (0, 1));
    crate::ledger::install_claude_settings(&dir).unwrap();
    let (now, start) = (
        json::parse(&read(&dir)).unwrap(),
        json::parse(&start).unwrap(),
    );
    for key in ["permissions", "hooks", "statusLine", "model"] {
        assert_eq!(now.get(key), start.get(key), "{key}");
    }

    // A file that does not parse is left alone.
    fs::write(&file, "{ broken").unwrap();
    assert!(sync(&["a"], &[]).is_err());
    assert_eq!(fs::read_to_string(&file).unwrap(), "{ broken");
    env::remove_var("AGENTSQUAD_CLAUDE_SETTINGS");
    env::remove_var("AGENTSQUAD_ENV");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn unticking_a_block_brings_back_what_the_project_had() {
    let _guard = env_lock();
    let dir = scratch_dir("claude-settings-restore");
    env::set_var("AGENTSQUAD_CLAUDE_SETTINGS", dir.join("vault.toml"));
    let file = dir.join(".claude/settings.local.json");
    let mine = r#"{"permissions":{"allow":["Mine","Both"]},"model":"sonnet"}"#;
    let write = |text: &str| {
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(&file, text).unwrap();
    };
    let holds = |want: &str| {
        let (a, b) = (
            json::parse(&read(&dir)).unwrap(),
            json::parse(want).unwrap(),
        );
        assert_eq!(a, b);
    };
    let mut vault = SettingVault {
        settings: vec![
            entry(
                "a",
                r#"{"model":"opus","permissions":{"allow":["Both","New"]}}"#,
            ),
            entry("b", r#"{"permissions":{"allow":["New"]}}"#),
        ],
    };
    let sync = |v: &SettingVault, p: &[&str], b: &[&str]| {
        sync_project_settings(&dir, v, &set(p), &set(b)).unwrap()
    };
    write(mine);
    assert_eq!(sync(&vault, &["a"], &[]), (1, 0));
    // A second block, ticked later, must not take the first one's values for
    // the project's own; saving with no change keeps the record.
    sync(&vault, &["a", "b"], &["a", "b"]);
    sync(&vault, &["a", "b"], &["a", "b"]);
    // Nor must an edit of the block.
    let new = entry("a", r#"{"model":"haiku","permissions":{"allow":["Both"]}}"#);
    let old = vault.settings[0].clone();
    assert_eq!(propagate_setting([dir.as_path()], &vault, &old, &new).0, 1);
    vault.settings[0] = new;
    assert!(read(&dir).contains("haiku"));
    sync(&vault, &[], &["a", "b"]);
    holds(mine);

    // A value changed by hand since then wins over the recorded one.
    sync(&vault, &["a"], &[]);
    write(r#"{"model":"mine","permissions":{"allow":["Mine","Both"]}}"#);
    sync(&vault, &[], &["a"]);
    assert!(read(&dir).contains(r#""model": "mine""#), "{}", read(&dir));
    env::remove_var("AGENTSQUAD_CLAUDE_SETTINGS");
    env::remove_var("AGENTSQUAD_ENV");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn blank_name_splits_a_settings_file_and_drops_squads_own_entries() {
    let dir = scratch_dir("claude-settings-split");
    crate::ledger::install_claude_settings(&dir).unwrap();
    let path = ".claude/settings.local.json";
    assert!(
        entries_from_input("", path, Some(&dir)).is_err(),
        "only squad's"
    );
    fs::write(
        dir.join("s.json"),
        "{\n\t\"model\": \"opus\",\n\t\"env\": {\"TOKEN\": \"secret\"}\n}",
    )
    .unwrap();
    let got = entries_from_input("", "s.json", Some(&dir)).unwrap();
    let names: Vec<_> = got.iter().map(|e| e.name.as_str()).collect();
    assert_eq!(names, ["model", "env"]);
    assert_eq!(got[1].summary(), "env(TOKEN)", "values stay hidden");
    assert_eq!(
        entries_from_input("all", "s.json", Some(&dir))
            .unwrap()
            .len(),
        1
    );
    for bad in ["", "[1]", "{}", "{bad", "missing.json"] {
        assert!(entries_from_input("x", bad, Some(&dir)).is_err(), "{bad}");
    }
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn settings_modal_saves_applies_and_follows_an_edit() {
    let _guard = env_lock();
    let dir = scratch_dir("claude-settings-ui");
    let env_file = dir.join("env.toml");
    env::set_var("AGENTSQUAD_ENV", &env_file);
    let _ = crate::secretsync::keep_local(&env_file);
    env::set_var("AGENTSQUAD_CLAUDE_SETTINGS", dir.join("vault.toml"));
    let p: Project = toml::from_str(&format!(
        "name = 'app'
path = '{}'
command = ['sh']",
        dir.display()
    ))
    .unwrap();
    let mut app = App::new(
        Config {
            projects: vec![p],
            ..Default::default()
        },
        None,
    );
    let press = |app: &mut App, code| app.on_key(KeyEvent::new(code, KeyModifiers::NONE), 24, 80);
    let mut term = ratatui::Terminal::new(ratatui::backend::TestBackend::new(110, 40)).unwrap();
    let mut screen = |app: &mut App| -> String {
        term.draw(|f| app.draw(f)).unwrap();
        let cells = term.backend().buffer().content().iter();
        cells.map(|c| c.symbol()).collect()
    };
    press(&mut app, KeyCode::Char('C'));
    assert!(screen(&mut app).contains("New Claude Setting Block"));
    app.paste_vault_modal(
        "{\n  \"model\": \"opus\",\n  \"permissions\": {\"allow\": [\"Old\"]}\n}",
    );
    press(&mut app, KeyCode::Enter);
    let out = screen(&mut app);
    assert!(
        out.contains("permissions(allow)") && !out.contains("Old"),
        "{out}"
    );
    assert_eq!(app.settings_vault.settings.len(), 2);

    // Only the picked block reaches the project.
    press(&mut app, KeyCode::Down);
    press(&mut app, KeyCode::Char(' '));
    press(&mut app, KeyCode::Enter);
    assert!(app.vault_modal.is_none());
    assert_eq!(
        read(&dir),
        one_line(&json::parse(r#"{"permissions":{"allow":["Old"]}}"#).unwrap())
    );

    // Editing it swaps the rule in the project; no old rule is left behind.
    press(&mut app, KeyCode::Char('C'));
    assert!(screen(&mut app).contains("applied"));
    press(&mut app, KeyCode::Down);
    press(&mut app, KeyCode::Char('e'));
    for _ in 0..80 {
        press(&mut app, KeyCode::Backspace);
    }
    app.paste_vault_modal(r#"{"permissions":{"allow":["New"]}}"#);
    press(&mut app, KeyCode::Enter);
    let now = read(&dir);
    assert!(now.contains("New") && !now.contains("Old"), "{now}");

    // Unticking takes it out, also when the block is edited in between.
    press(&mut app, KeyCode::Char(' '));
    press(&mut app, KeyCode::Char('e'));
    press(&mut app, KeyCode::Enter);
    press(&mut app, KeyCode::Enter);
    assert_eq!(read(&dir), "{}");

    // The Add form has no settings tab: `C` there changes nothing.
    app.open_ref_modal(crate::app::vault::VaultTarget::AddForm);
    app.vault_modal.as_mut().unwrap().close_editor();
    press(&mut app, KeyCode::Char('C'));
    assert!(app.vault_modal.as_ref().unwrap().is_ref());
    env::remove_var("AGENTSQUAD_CLAUDE_SETTINGS");
    env::remove_var("AGENTSQUAD_ENV");
    let _ = fs::remove_dir_all(&dir);
}
