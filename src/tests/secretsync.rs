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
    fn sync(&self, env: &Path, prefer: Option<Prefer>) -> Result<Changes> {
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
