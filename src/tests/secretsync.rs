use super::*;
use std::path::PathBuf;

const PASSWORD: &str = "correct horse battery";

struct World {
    root: PathBuf,
    url: String,
}

impl World {
    fn new(tag: &str) -> Self {
        let root =
            std::env::temp_dir().join(format!("squad-test-sync-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let remote = root.join("remote.git");
        fs::create_dir_all(&remote).unwrap();
        git(&remote, &["init", "-q", "--bare"]).unwrap();
        let url = remote.display().to_string();
        World { root, url }
    }
    fn pc(&self, name: &str) -> PathBuf {
        let d = self.root.join(name);
        fs::create_dir_all(&d).unwrap();
        d.join("env.toml")
    }
    fn sync(&self, env: &Path, prefer: Option<Prefer>) -> Result<Synced> {
        sync(env, Some(&self.url), prefer, &mut |_| Ok(PASSWORD.into()))
    }
}

impl Drop for World {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn set(env: &Path, pairs: &[(&str, &str)]) {
    let vault = EnvVault {
        vars: pairs
            .iter()
            .map(|(k, v)| EnvEntry {
                key: (*k).into(),
                value: (*v).into(),
            })
            .collect(),
    };
    save_env_to(&vault, env).unwrap();
}

fn get(env: &Path) -> Vars {
    to_map(&load_env_from(env).unwrap())
}

fn vars(pairs: &[(&str, &str)]) -> Vars {
    pairs
        .iter()
        .map(|(k, v)| ((*k).into(), (*v).into()))
        .collect()
}

#[test]
fn two_pcs_share_edits_and_deletes() {
    let w = World::new("share");
    let (a, b) = (w.pc("a"), w.pc("b"));
    set(&a, &[("API_KEY", "sk-first"), ("OLD", "gone-soon")]);
    assert!(w.sync(&a, None).unwrap().is_empty());
    set(&b, &[("MINE", "from-b")]);
    w.sync(&b, None).unwrap();
    assert_eq!(get(&b).len(), 3);

    // Edit and delete on B, then A catches up; the password is not asked again.
    set(&b, &[("API_KEY", "sk-second"), ("MINE", "from-b")]);
    w.sync(&b, None).unwrap();
    let changes = sync(&a, None, None, &mut |_| bail!("asked again")).unwrap();
    assert_eq!(changes.len(), 3);
    assert_eq!(
        get(&a),
        vars(&[("API_KEY", "sk-second"), ("MINE", "from-b")])
    );

    // A lost local file is refilled, not treated as "delete everything".
    fs::remove_file(&a).unwrap();
    w.sync(&a, None).unwrap();
    assert_eq!(get(&a).len(), 2);
}

#[test]
fn conflicts_change_nothing_until_a_side_is_chosen() {
    let w = World::new("clash");
    let (a, b) = (w.pc("a"), w.pc("b"));
    set(&a, &[("K", "one")]);
    w.sync(&a, None).unwrap();
    w.sync(&b, None).unwrap();
    set(&a, &[("K", "from-a")]);
    set(&b, &[("K", "from-b")]);
    w.sync(&a, None).unwrap();
    let err = w.sync(&b, None).unwrap_err().to_string();
    assert!(err.contains("K") && !err.contains("from-"), "{err}");
    assert_eq!(get(&b), vars(&[("K", "from-b")]));
    w.sync(&b, Some(Prefer::Theirs)).unwrap();
    assert_eq!(get(&b), vars(&[("K", "from-a")]));
}

#[test]
fn remote_holds_only_ciphertext_and_refuses_wrong_input() {
    let w = World::new("hostile");
    let (a, b) = (w.pc("a"), w.pc("b"));
    set(&a, &[("SECRET_NAME", "secret-value-123")]);
    w.sync(&a, None).unwrap();

    let remote = w.root.join("remote.git");
    let data = blob(&remote, "main").unwrap();
    let seen = String::from_utf8_lossy(&data);
    assert!(!seen.contains("SECRET_NAME") && !seen.contains("secret-value"));

    let err = sync(&b, Some(&w.url), None, &mut |_| {
        Ok("not the password".into())
    })
    .unwrap_err();
    assert!(err.to_string().contains("Wrong password"), "{err}");
    assert!(!b.exists(), "a wrong password writes nothing");

    let key = derive(PASSWORD, salt_of(&data).unwrap()).unwrap();
    let mut broken = data.clone();
    *broken.last_mut().unwrap() ^= 1;
    assert!(open(&key, &broken).is_err());
    assert!(open(&key, b"plain text").is_err());

    // A remote that moved backwards is not followed.
    set(&a, &[("SECRET_NAME", "newer")]);
    w.sync(&a, None).unwrap();
    git(&remote, &["update-ref", "refs/heads/main", "main~1"]).unwrap();
    let err = w.sync(&a, None).unwrap_err().to_string();
    assert!(err.contains("rolled back"), "{err}");
    assert_eq!(get(&a), vars(&[("SECRET_NAME", "newer")]));
}

#[test]
fn short_passwords_and_repositories_in_use_are_refused() {
    let w = World::new("refuse");
    let a = w.pc("a");
    set(&a, &[("K", "v")]);
    assert!(sync(&a, Some(&w.url), None, &mut |_| Ok("short".into())).is_err());
    assert!(sync(&w.pc("b"), None, None, &mut |_| Ok(PASSWORD.into())).is_err());

    let project = w.pc("project").with_file_name("work");
    fs::create_dir_all(&project).unwrap();
    git(&project, &["init", "-q"]).unwrap();
    fs::write(project.join("main.rs"), "fn main() {}").unwrap();
    git(&project, &["add", "."]).unwrap();
    git(&project, &["commit", "-q", "-m", "code"]).unwrap();
    git(&project, &["push", "-q", &w.url, "HEAD:refs/heads/main"]).unwrap();
    let err = w.sync(&a, None).unwrap_err().to_string();
    assert!(err.contains("other files"), "{err}");
}

#[test]
fn propagate_moves_only_projects_still_holding_the_old_value() {
    let w = World::new("propagate");
    let (old, own) = (w.pc("old"), w.pc("own"));
    let (old, own) = (old.parent().unwrap(), own.parent().unwrap());
    fs::write(old.join(".env"), "K=before\n").unwrap();
    fs::write(own.join(".env"), "K=mine\n").unwrap();
    let changes = vec![("K".into(), Some("before".into()), Some("after".into()))];
    assert!(propagate(&changes, [old, own]).is_empty());
    assert_eq!(read_dotenv(old)["K"], "after");
    assert_eq!(read_dotenv(own)["K"], "mine");
}

#[cfg(unix)]
#[test]
fn a_refused_first_push_asks_for_the_new_password_once() {
    use std::os::unix::fs::PermissionsExt;
    let w = World::new("refused-push");
    let a = w.pc("a");
    set(&a, &[("K", "v")]);
    let hook = w.root.join("remote.git/hooks/pre-receive");
    fs::write(&hook, "#!/bin/sh\nexit 1\n").unwrap();
    fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).unwrap();
    let mut asked = 0;
    let result = sync(&a, Some(&w.url), None, &mut |_| {
        asked += 1;
        Ok(PASSWORD.into())
    });
    assert!(result.is_err());
    assert_eq!(asked, 1);
}

#[test]
fn a_url_that_does_not_work_keeps_the_old_one() {
    let w = World::new("bad-url");
    let a = w.pc("a");
    set(&a, &[("K", "v")]);
    w.sync(&a, None).unwrap();
    let bad = w.root.join("nowhere.git").display().to_string();
    assert!(sync(&a, Some(&bad), None, &mut |_| Ok(PASSWORD.into())).is_err());
    sync(&a, None, None, &mut |_| bail!("asked again")).unwrap();
}

#[test]
fn batch_ssh_keeps_the_users_command() {
    assert_eq!(batch_ssh(None, false).unwrap(), "ssh -o BatchMode=yes");
    assert_eq!(batch_ssh(None, true), None);
    assert_eq!(
        batch_ssh(Some("ssh -i k"), false).unwrap(),
        "ssh -i k -o BatchMode=yes"
    );
    assert!(batch_ssh(Some("\"C:/Open SSH/ssh.exe\" -i k"), false).is_some());
    assert_eq!(batch_ssh(Some("plink -batch"), false), None);
}

fn lesson(env: &Path, name: &str) -> PathBuf {
    env.with_file_name("memory").join(name)
}

#[test]
fn lists_and_lessons_travel_with_the_secrets() {
    let w = World::new("assets");
    let (a, b) = (w.pc("a"), w.pc("b"));
    set(&a, &[("K", "v")]);
    // A remote written before the other lists were synced upgrades in place.
    w.sync(&a, None).unwrap();
    let source = w.root.join("original");
    fs::create_dir_all(source.join("scripts")).unwrap();
    fs::write(source.join("SKILL.md"), "# s\n").unwrap();
    fs::write(source.join("scripts/run.bin"), [0u8, 255, 1]).unwrap();
    fs::write(
        a.with_file_name("skills.toml"),
        format!(
            "[[skills]]\nname = \"s\"\nsource_path = '{}'\n",
            source.display()
        ),
    )
    .unwrap();
    fs::write(
        a.with_file_name("references.toml"),
        "[[references]]\nname = \"docs\"\nurl = \"https://example.com\"\n",
    )
    .unwrap();
    fs::create_dir_all(a.with_file_name("memory")).unwrap();
    fs::write(lesson(&a, "one.md"), "# one\n").unwrap();
    w.sync(&a, None).unwrap();
    w.sync(&b, None).unwrap();

    let managed = b.with_file_name("synced-skills").join("s");
    assert_eq!(
        fs::read(managed.join("scripts/run.bin")).unwrap(),
        [0u8, 255, 1]
    );
    assert_eq!(fs::read_to_string(lesson(&b, "one.md")).unwrap(), "# one\n");
    assert!(b.with_file_name("references.toml").exists());
    // Nothing left to exchange.
    assert!(w.sync(&a, None).unwrap().is_empty());
    assert!(w.sync(&b, None).unwrap().is_empty());

    // A lost folder or file is refilled, never sent on as a deletion.
    fs::remove_dir_all(b.with_file_name("memory")).unwrap();
    fs::remove_file(b.with_file_name("references.toml")).unwrap();
    w.sync(&b, None).unwrap();
    assert!(lesson(&b, "one.md").exists());
    assert!(b.with_file_name("references.toml").exists());

    // Retiring moves the lesson on the other PC too.
    fs::create_dir_all(lesson(&b, "retired")).unwrap();
    fs::rename(lesson(&b, "one.md"), lesson(&b, "retired/one.md")).unwrap();
    w.sync(&b, None).unwrap();
    w.sync(&a, None).unwrap();
    assert!(!lesson(&a, "one.md").exists() && lesson(&a, "retired/one.md").exists());

    // An unreadable source is reported, not deleted, and stays untouched.
    fs::rename(&source, w.root.join("moved")).unwrap();
    let done = w.sync(&a, None).unwrap();
    assert_eq!(done.skipped, ["skill/s"]);
    assert!(done.is_empty());
    assert!(w.sync(&b, None).unwrap().is_empty());
}

#[test]
fn remote_entries_cannot_name_files_outside_their_folder() {
    let w = World::new("escape");
    let v = Vaults::beside(&w.pc("a"));
    for (key, value) in [
        ("lesson/../x.md", "A\nbody"),
        (
            "skill/s",
            "[files]\n\"SKILL.md\" = \"t:a\"\n\"../x\" = \"t:a\"",
        ),
        (
            "skill/s",
            "[files]\n\"SKILL.md\" = \"t:a\"\n\"C:x\" = \"t:a\"",
        ),
        ("skill/..", "instructions = \"x\""),
    ] {
        let next = vars(&[(key, value)]);
        assert!(v.write(&Vars::new(), &next).is_err(), "{key} {value}");
    }
    assert!(!w.root.join("a/synced-skills").exists());
}

fn write(path: PathBuf, text: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

#[test]
fn a_changed_settings_block_reaches_the_project_holding_it() {
    let w = World::new("settings");
    let (a, b) = (w.pc("a"), w.pc("b"));
    let block =
        |model: &str| format!("[[settings]]\nname = \"m\"\njson = '{{\"model\":\"{model}\"}}'\n");
    write(a.with_file_name("claude_settings.toml"), &block("one"));
    w.sync(&a, None).unwrap();
    w.sync(&b, None).unwrap();
    let project = w.root.join("project");
    write(
        project.join(".claude/settings.local.json"),
        "{\"model\":\"one\"}",
    );

    write(a.with_file_name("claude_settings.toml"), &block("two"));
    w.sync(&a, None).unwrap();
    let done = w.sync(&b, None).unwrap();
    let (_, old, new) = &done.changes[0];
    let entry = |t: &Option<String>| toml::from_str::<SettingEntry>(t.as_deref().unwrap()).unwrap();
    let vault =
        toml::from_str(&fs::read_to_string(b.with_file_name("claude_settings.toml")).unwrap())
            .unwrap();
    let errors = update_holders(vault, &[(entry(old), entry(new))], &[&project]);
    assert!(errors.is_empty(), "{errors:?}");
    let now = fs::read_to_string(project.join(".claude/settings.local.json")).unwrap();
    assert!(now.contains("two") && !now.contains("one"), "{now}");
}

#[test]
fn a_skill_edited_elsewhere_never_overwrites_the_original_folder() {
    let w = World::new("original");
    let (a, b) = (w.pc("a"), w.pc("b"));
    let source = w.root.join("original");
    write(source.join("SKILL.md"), "first\n");
    write(
        a.with_file_name("skills.toml"),
        &format!(
            "[[skills]]\nname = \"s\"\nsource_path = '{}'\n",
            source.display()
        ),
    );
    w.sync(&a, None).unwrap();
    w.sync(&b, None).unwrap();
    write(
        b.with_file_name("synced-skills").join("s/SKILL.md"),
        "second\n",
    );
    w.sync(&b, None).unwrap();
    w.sync(&a, None).unwrap();
    assert_eq!(
        fs::read_to_string(source.join("SKILL.md")).unwrap(),
        "first\n"
    );
    let managed = a.with_file_name("synced-skills").join("s");
    assert_eq!(
        fs::read_to_string(managed.join("SKILL.md")).unwrap(),
        "second\n"
    );
    let registry = fs::read_to_string(a.with_file_name("skills.toml")).unwrap();
    assert!(registry.contains("synced-skills"), "{registry}");
}

#[cfg(unix)]
#[test]
fn a_file_name_other_pcs_cannot_take_stays_here() {
    let w = World::new("odd-name");
    let (a, b) = (w.pc("a"), w.pc("b"));
    set(&a, &[("K", "v")]);
    let source = w.root.join("original");
    write(source.join("SKILL.md"), "s\n");
    write(source.join("a:b"), "x");
    write(
        a.with_file_name("skills.toml"),
        &format!(
            "[[skills]]\nname = \"s\"\nsource_path = '{}'\n",
            source.display()
        ),
    );
    assert_eq!(w.sync(&a, None).unwrap().skipped, ["skill/s"]);
    w.sync(&b, None).unwrap();
    assert_eq!(get(&b), vars(&[("K", "v")]));
}

#[test]
fn prompts_sync_and_only_a_real_delete_travels() {
    let w = World::new("prompts");
    let (a, b) = (w.pc("a"), w.pc("b"));
    let dir = |env: &Path| env.with_file_name("prompts");
    let p = crate::prompts::parse("p1", "---\ntitle: T\n---\nfirst");
    crate::prompts::save(&dir(&a), &p).unwrap();
    w.sync(&a, None).unwrap();
    w.sync(&b, None).unwrap();

    // A lost folder is refilled.
    fs::remove_dir_all(dir(&b)).unwrap();
    w.sync(&b, None).unwrap();
    assert_eq!(crate::prompts::load(&dir(&b), "p1").unwrap().body, "first");

    // A change from elsewhere lands in this PC's history.
    let mut next = p.clone();
    next.body = "second".into();
    crate::prompts::save(&dir(&a), &next).unwrap();
    w.sync(&a, None).unwrap();
    w.sync(&b, None).unwrap();
    assert_eq!(crate::prompts::history(&dir(&b), "p1")[0].1.body, "first");

    crate::prompts::delete(&dir(&b), "p1").unwrap();
    w.sync(&b, None).unwrap();
    w.sync(&a, None).unwrap();
    assert!(crate::prompts::load(&dir(&a), "p1").is_none());
}

#[test]
fn plugins_sync_across_pcs() {
    let w = World::new("plugins");
    let (a, b) = (w.pc("a"), w.pc("b"));
    let file = |env: &Path| env.with_file_name("plugins.toml");
    let mut vault = crate::plugins::PluginVault::default();
    crate::plugins::upsert_plugin(
        &mut vault,
        crate::plugins::PluginEntry {
            id: "demo@demo-mp".into(),
            repo: "org/demo-mp".into(),
            description: "v1".into(),
        },
    );
    crate::plugins::save_plugins_to(&vault, &file(&a)).unwrap();
    w.sync(&a, None).unwrap();
    w.sync(&b, None).unwrap();
    let got = crate::plugins::load_plugins_from(&file(&b)).unwrap();
    assert_eq!(got.plugins.len(), 1);
    assert_eq!(got.plugins[0].id, "demo@demo-mp");

    crate::plugins::remove_plugin(&mut vault, "demo@demo-mp");
    crate::plugins::save_plugins_to(&vault, &file(&b)).unwrap();
    w.sync(&b, None).unwrap();
    w.sync(&a, None).unwrap();
    assert!(crate::plugins::load_plugins_from(&file(&a))
        .unwrap()
        .plugins
        .is_empty());
}

#[test]
fn validates_bare_repo_names_for_gh_auto_create() {
    assert!(is_repo_name("agentsquad-sync"));
    assert!(is_repo_name("my_vault.2027"));
    assert!(!is_repo_name(""));
    assert!(!is_repo_name("-flag"));
    assert!(!is_repo_name("owner/repo"));
    assert!(!is_repo_name("https://github.com/a/b.git"));
    assert!(!is_repo_name("git@github.com:a/b.git"));
}

#[test]
fn pending_names_what_changed_here_without_values() {
    let w = World::new("pending");
    let a = w.pc("a");
    assert_eq!(pending(&a).unwrap(), None);
    set(&a, &[("TOKEN", "one")]);
    w.sync(&a, None).unwrap();
    assert_eq!(pending(&a).unwrap(), Some(vec![]));
    set(&a, &[("TOKEN", "two"), ("EXTRA", "x")]);
    assert_eq!(
        pending(&a).unwrap(),
        Some(vec!["EXTRA".to_string(), "TOKEN".to_string()])
    );
}

#[test]
fn the_shown_repository_address_carries_no_credentials() {
    let w = World::new("url");
    let env = w.pc("a");
    let repo = env.with_file_name("secret-sync").join("repo");
    fs::create_dir_all(&repo).unwrap();
    git(&repo, &["init", "-q"]).unwrap();
    let url = "https://user:token@example.com/me/vault.git";
    git(&repo, &["remote", "add", "origin", url]).unwrap();
    assert_eq!(
        remote_url(&env).as_deref(),
        Some("https://example.com/me/vault.git")
    );
}

/// Fake data sealed once by `seal`; `tools/viewer-test.mjs` opens the same
/// file with the web page's code.
fn viewer_vars() -> Vars {
    vars(&[
        ("PLAIN", "abc123"),
        ("QUOTES", "a \"b\" 'c' \\d"),
        ("LINES", "one\ntwo\n"),
        ("TRIPLE", "x ''' y \"\"\" z"),
        ("KOREAN", "한글 😀"),
        ("EMPTY", ""),
        ("prompt/p1", "hidden on the page"),
    ])
}

#[test]
fn the_viewer_fixture_is_still_a_vault() {
    let data: &[u8] = include_bytes!("../../tools/viewer-fixture.bin");
    let key = derive(PASSWORD, salt_of(data).unwrap()).unwrap();
    assert_eq!(open(&key, data).unwrap(), viewer_vars());
    // A new format must be taught to the page too.
    let page = include_str!("../../docs/vault.js");
    for magic in [MAGIC, MAGIC2, MAGIC3, MAGIC4] {
        let name = std::str::from_utf8(magic).unwrap();
        assert!(page.contains(name), "docs/vault.js does not know {name}");
    }
}

#[test]
#[ignore = "writes tools/viewer-fixture.bin"]
fn write_the_viewer_fixture() {
    let key = derive(PASSWORD, random().unwrap()).unwrap();
    let data = seal(&key, &viewer_vars()).unwrap();
    fs::write("tools/viewer-fixture.bin", data).unwrap();
}

#[test]
fn the_phone_link_takes_only_a_fine_grained_token() {
    let token = "github_pat_abc_123";
    for remote in [
        "https://github.com/me/agentsquad-sync.git",
        "git@github.com:me/agentsquad-sync",
    ] {
        assert_eq!(
            phone_link(remote, token).unwrap(),
            "https://hannoah.github.io/AgentSquad/#r=me/agentsquad-sync&t=github_pat_abc_123"
        );
    }
    assert!(phone_link("https://gitlab.com/me/x.git", token).is_err());
    assert!(phone_link("https://github.com/me/x", "ghp_classic").is_err());
    assert!(phone_link("https://github.com/me/x", "github_pat_a&r=b").is_err());
    let code = qr(&phone_link("https://github.com/me/x", token).unwrap()).unwrap();
    assert!(code.lines().count() > 20);
}
