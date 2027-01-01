//! `squad env sync`: share the env vault between PCs through a private git
//! repository that only ever holds it encrypted.

use crate::config::atomic_write_bytes;
use crate::envvault::{load_env_from, propagate_env, read_dotenv, save_env_to, EnvEntry, EnvVault};
use anyhow::{bail, Context, Result};
use argon2::{Algorithm, Argon2, Params, Version};
use chacha20poly1305::{
    aead::{Aead, Payload},
    KeyInit, XChaCha20Poly1305, XNonce,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
    process::{Command, Output},
};

const MAGIC: &[u8] = b"SQSEC1";
const SALT: usize = 16;
const NONCE: usize = 24;
const FILE: &str = "secrets.bin";
pub const MIN_PASSWORD: usize = 12;
/// What the TUI's `ask` answers when no password was typed yet.
pub const NEED_PASSWORD: &str = "The vault password is needed";

thread_local! {
    static NEVER_PROMPT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Make git on this thread fail instead of asking for credentials.
pub fn never_prompt() {
    NEVER_PROMPT.set(true);
}

/// Keys changed differently here and on the remote; nothing was written.
#[derive(Debug)]
pub struct Conflict(pub Vec<String>);

impl std::fmt::Display for Conflict {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "Changed both here and on the remote: {}. Nothing was changed. \
             Run again with --mine or --theirs.",
            self.0.join(", ")
        )
    }
}

impl std::error::Error for Conflict {}

fn local_only_marker(env_file: &Path) -> std::path::PathBuf {
    env_file.with_file_name("secret-sync").join("local-only")
}

/// Whether saving a new secret should bring up syncing.
pub fn should_offer(env_file: &Path) -> bool {
    !connected(env_file) && !local_only_marker(env_file).exists()
}

/// Remember "this PC only", so it is not offered again.
pub fn keep_local(env_file: &Path) -> Result<()> {
    atomic_write_bytes(&local_only_marker(env_file), b"", true)
}

pub fn git_installed() -> bool {
    crate::updater::quiet("git")
        .arg("--version")
        .stdout(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

/// Whether this PC has synced the vault in `env_file` before.
pub fn connected(env_file: &Path) -> bool {
    env_file
        .with_file_name("secret-sync")
        .join("synced")
        .exists()
}

/// Bring project `.env` files along with a sync. Only files still holding the
/// old value follow; a value a project set for itself is left alone.
pub fn propagate<'a>(changes: &Changes, dirs: impl IntoIterator<Item = &'a Path>) -> Vec<String> {
    let dirs: Vec<&Path> = dirs.into_iter().collect();
    let mut errors = Vec::new();
    for (key, old, new) in changes {
        let Some(old) = old else {
            continue;
        };
        let holders = dirs
            .iter()
            .copied()
            .filter(|d| read_dotenv(d).get(key) == Some(old));
        let entry = new.clone().map(|value| EnvEntry {
            key: key.clone(),
            value,
        });
        errors.extend(propagate_env(holders, key, entry.as_ref()).1);
    }
    errors
}

type Vars = BTreeMap<String, String>;

/// Which side wins a key changed differently here and on the remote.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Prefer {
    Mine,
    Theirs,
}

/// What a sync changed locally: `(key, old value, new value)`.
pub type Changes = Vec<(String, Option<String>, Option<String>)>;

/// Derived key plus the salt it belongs to, as cached per PC.
struct Key {
    salt: [u8; SALT],
    key: [u8; 32],
}

fn derive(password: &str, salt: [u8; SALT]) -> Result<Key> {
    // Fixed by the format version, so the remote cannot pick them.
    let params = Params::new(64 * 1024, 3, 1, Some(32)).map_err(|e| anyhow::anyhow!("{e}"))?;
    let mut key = [0u8; 32];
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
        .hash_password_into(password.as_bytes(), &salt, &mut key)
        .map_err(|e| anyhow::anyhow!("{e}"))?;
    Ok(Key { salt, key })
}

fn random<const N: usize>() -> Result<[u8; N]> {
    let mut b = [0u8; N];
    getrandom::fill(&mut b).map_err(|e| anyhow::anyhow!("No random source: {e}"))?;
    Ok(b)
}

fn seal(k: &Key, vars: &Vars) -> Result<Vec<u8>> {
    let vault = EnvVault {
        vars: vars
            .iter()
            .map(|(key, value)| EnvEntry {
                key: key.clone(),
                value: value.clone(),
            })
            .collect(),
    };
    let text = toml::to_string(&vault)?;
    let nonce = random::<NONCE>()?;
    let mut out = [MAGIC, &k.salt].concat();
    let sealed = XChaCha20Poly1305::new_from_slice(&k.key)?
        .encrypt(
            &XNonce::from(nonce),
            Payload {
                msg: text.as_bytes(),
                aad: &out,
            },
        )
        .map_err(|_| anyhow::anyhow!("Encryption failed"))?;
    out.extend_from_slice(&nonce);
    out.extend_from_slice(&sealed);
    Ok(out)
}

fn salt_of(data: &[u8]) -> Result<[u8; SALT]> {
    let head = MAGIC.len() + SALT;
    if data.len() < head + NONCE || !data.starts_with(MAGIC) {
        bail!("{FILE} is not a squad secret file (or needs a newer squad)");
    }
    Ok(data[MAGIC.len()..head].try_into()?)
}

fn open(k: &Key, data: &[u8]) -> Result<Vars> {
    salt_of(data)?;
    let (head, rest) = data.split_at(MAGIC.len() + SALT);
    let (nonce, sealed) = rest.split_at(NONCE);
    let nonce: [u8; NONCE] = nonce.try_into()?;
    let plain = XChaCha20Poly1305::new_from_slice(&k.key)?
        .decrypt(
            &XNonce::from(nonce),
            Payload {
                msg: sealed,
                aad: head,
            },
        )
        .map_err(|_| anyhow::anyhow!("Wrong password, or {FILE} was tampered with"))?;
    // Not the parser's message: it quotes the line, which holds a secret.
    let vault: EnvVault = toml::from_str(std::str::from_utf8(&plain)?)
        .map_err(|_| anyhow::anyhow!("{FILE} does not hold a secret list"))?;
    Ok(to_map(&vault))
}

fn to_map(v: &EnvVault) -> Vars {
    v.vars
        .iter()
        .map(|e| (e.key.clone(), e.value.clone()))
        .collect()
}

/// Three-way merge per key. `Err` lists keys both sides changed differently.
fn merge(
    base: &Vars,
    mine: &Vars,
    theirs: &Vars,
    prefer: Option<Prefer>,
) -> Result<Vars, Vec<String>> {
    let keys: BTreeSet<&String> = base
        .keys()
        .chain(mine.keys())
        .chain(theirs.keys())
        .collect();
    let mut out = Vars::new();
    let mut clashes = Vec::new();
    for k in keys {
        let (b, m, t) = (base.get(k), mine.get(k), theirs.get(k));
        let pick = if m == t || t == b {
            m
        } else if m == b {
            t
        } else {
            match prefer {
                Some(Prefer::Mine) => m,
                Some(Prefer::Theirs) => t,
                None => {
                    clashes.push(k.clone());
                    continue;
                }
            }
        };
        if let Some(v) = pick {
            out.insert(k.clone(), v.clone());
        }
    }
    if clashes.is_empty() {
        Ok(out)
    } else {
        Err(clashes)
    }
}

fn env_set(name: &str) -> bool {
    std::env::var_os(name).is_some_and(|v| !v.is_empty())
}

/// The ssh command git would use here, if the user chose one.
fn user_ssh_command(repo: &Path) -> Option<String> {
    if env_set("GIT_SSH_COMMAND") {
        return std::env::var("GIT_SSH_COMMAND").ok();
    }
    let out = crate::updater::quiet("git")
        .args(["config", "--get", "core.sshCommand"])
        .current_dir(repo)
        .output()
        .ok()?;
    Some(text(out.stdout)).filter(|s| !s.is_empty())
}

/// The `GIT_SSH_COMMAND` that keeps ssh from prompting without dropping the
/// user's own options. None leaves their setup alone (plink, `GIT_SSH`).
fn batch_ssh(user: Option<&str>, git_ssh: bool) -> Option<String> {
    let Some(cmd) = user else {
        return (!git_ssh).then(|| "ssh -o BatchMode=yes".into());
    };
    let program = match cmd.strip_prefix('"') {
        Some(rest) => rest.split('"').next(),
        None => cmd.split_whitespace().next(),
    }?;
    let name = program.rsplit(['/', '\\']).next()?.to_ascii_lowercase();
    matches!(name.as_str(), "ssh" | "ssh.exe").then(|| format!("{cmd} -o BatchMode=yes"))
}

fn run_git(repo: &Path, args: &[&str]) -> Result<Output> {
    let mut cmd = Command::new("git");
    if NEVER_PROMPT.get() {
        cmd.stdin(std::process::Stdio::null())
            .env("GIT_TERMINAL_PROMPT", "0");
        if let Some(ssh) = batch_ssh(user_ssh_command(repo).as_deref(), env_set("GIT_SSH")) {
            cmd.env("GIT_SSH_COMMAND", ssh);
        }
        #[cfg(windows)]
        std::os::windows::process::CommandExt::creation_flags(&mut cmd, 0x0800_0000);
    }
    cmd
        // Hooks, signing and line-ending rewrites have no place in this repo.
        .args(["-c", "core.hooksPath=.git/no-hooks"])
        .args(["-c", "commit.gpgsign=false", "-c", "core.autocrlf=false"])
        .args(["-c", "user.name=squad", "-c", "user.email=squad@localhost"])
        .args(args)
        .current_dir(repo)
        .output()
        .context("Cannot run git. Install it from https://git-scm.com and try again")
}

fn git(repo: &Path, args: &[&str]) -> Result<Vec<u8>> {
    let out = run_git(repo, args)?;
    if !out.status.success() {
        bail!(
            "git {} failed: {}",
            args[0],
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(out.stdout)
}

fn text(bytes: Vec<u8>) -> String {
    String::from_utf8_lossy(&bytes).trim().to_string()
}

/// Make `<dir>/repo` a git repository pointing at `url` (or the saved one).
fn prepare_repo(repo: &Path, url: Option<&str>) -> Result<()> {
    if !repo.join(".git").exists() {
        if url.is_none() {
            bail!(
                "Not set up yet.\n\
                 1. Create an empty private repository (e.g. github.com/new), without a README.\n\
                 2. Sign in to git on this PC (e.g. `gh auth login`).\n\
                 3. Run: squad secret sync <repository-url>"
            );
        }
        fs::create_dir_all(repo)?;
        git(repo, &["init", "-q"])?;
    }
    if let Some(url) = url {
        if url.starts_with('-') {
            bail!("Not a repository URL: {url}");
        }
        let has = run_git(repo, &["remote", "get-url", "origin"])?
            .status
            .success();
        let verb = if has { "set-url" } else { "add" };
        git(repo, &["remote", verb, "origin", url])?;
    }
    Ok(())
}

/// Fetch and return the remote commit, None for a brand new repository.
fn fetch(repo: &Path) -> Result<Option<String>> {
    git(repo, &["fetch", "-q", "--prune", "origin"]).context(
        "Cannot reach the repository. Check the URL and that git on this PC is signed in \
         (e.g. `gh auth login`)",
    )?;
    let head = run_git(repo, &["rev-parse", "-q", "--verify", "origin/main"])?;
    if !head.status.success() {
        if !git(repo, &["ls-remote", "--heads", "origin"])?.is_empty() {
            bail!("That repository is already in use. Give squad an empty private repository.");
        }
        return Ok(None);
    }
    let head = text(head.stdout);
    if text(git(repo, &["ls-tree", "--name-only", &head])?) != FILE {
        bail!("That repository holds other files. Give squad an empty private repository.");
    }
    Ok(Some(head))
}

fn blob(repo: &Path, commit: &str) -> Result<Vec<u8>> {
    git(repo, &["cat-file", "blob", &format!("{commit}:{FILE}")])
}

/// Sync the vault in `env_file` with the remote. `ask(true)` asks for a new
/// password (the caller confirms it), `ask(false)` for the existing one.
pub fn sync(
    env_file: &Path,
    url: Option<&str>,
    prefer: Option<Prefer>,
    ask: &mut dyn FnMut(bool) -> Result<String>,
) -> Result<Changes> {
    let repo = env_file.with_file_name("secret-sync").join("repo");
    let previous = url.and_then(|_| origin(&repo));
    let result = sync_repo(env_file, url, prefer, ask);
    // A new URL that did not work must not replace the one that does. After a
    // conflict it stays: the next run is meant for that repository.
    if let (Some(previous), Err(e)) = (previous, &result) {
        if !e.is::<Conflict>() {
            git(&repo, &["remote", "set-url", "origin", &previous])?;
        }
    }
    result
}

fn origin(repo: &Path) -> Option<String> {
    if !repo.join(".git").exists() {
        return None;
    }
    git(repo, &["config", "--get", "remote.origin.url"])
        .ok()
        .map(text)
}

fn sync_repo(
    env_file: &Path,
    url: Option<&str>,
    prefer: Option<Prefer>,
    ask: &mut dyn FnMut(bool) -> Result<String>,
) -> Result<Changes> {
    let dir = env_file.with_file_name("secret-sync");
    let repo = dir.join("repo");
    let key_file = dir.join("key");
    let synced_file = dir.join("synced");
    prepare_repo(&repo, url)?;

    let mut key: Option<Key> = fs::read(&key_file).ok().and_then(|b| {
        let (salt, key) = b.split_at_checked(SALT)?;
        Some(Key {
            salt: salt.try_into().ok()?,
            key: key.try_into().ok()?,
        })
    });
    let start = to_map(&load_env_from(env_file)?);
    let synced = fs::read_to_string(&synced_file).ok();

    let mut attempt = 0;
    // A new password was typed in this run; a retry must not ask for it again.
    let mut created = false;
    let (merged, head) = loop {
        attempt += 1;
        let remote = fetch(&repo)?;
        if let Some(old) = synced.as_deref() {
            let descends = remote.as_deref().is_some_and(|r| {
                run_git(&repo, &["merge-base", "--is-ancestor", old, r])
                    .is_ok_and(|o| o.status.success())
            });
            if !descends {
                bail!(
                    "The remote no longer contains the last synced version (rewritten or rolled back). \
                     Nothing was changed. Delete {} to start over.",
                    dir.display()
                );
            }
        }
        let theirs = match &remote {
            Some(commit) => {
                let data = blob(&repo, commit)?;
                let salt = salt_of(&data)?;
                if key.as_ref().is_none_or(|k| k.salt != salt) {
                    key = Some(derive(&ask(false)?, salt)?);
                }
                open(key.as_ref().context("No key")?, &data)?
            }
            None => {
                if !created {
                    let password = ask(true)?;
                    if password.chars().count() < MIN_PASSWORD {
                        bail!("Use a password of at least {MIN_PASSWORD} characters");
                    }
                    key = Some(derive(&password, random()?)?);
                    created = true;
                }
                Vars::new()
            }
        };
        let k = key.as_ref().context("No key")?;
        // Without a local file nothing was deleted here, it just is not there.
        let base = match synced.as_deref().filter(|_| env_file.exists()) {
            Some(commit) => open(k, &blob(&repo, commit)?).context(
                "The password of the remote changed. Delete the sync folder to start over",
            )?,
            None => Vars::new(),
        };
        let merged = merge(&base, &start, &theirs, prefer).map_err(Conflict)?;
        if let Some(commit) = remote.as_ref().filter(|_| merged == theirs) {
            break (merged, commit.clone());
        }
        match &remote {
            Some(commit) => git(&repo, &["reset", "-q", "--soft", commit])?,
            None => git(&repo, &["symbolic-ref", "HEAD", "refs/heads/main"])?,
        };
        atomic_write_bytes(&repo.join(FILE), &seal(k, &merged)?, true)?;
        git(&repo, &["add", FILE])?;
        git(&repo, &["commit", "-q", "-m", "sync"])?;
        match git(&repo, &["push", "-q", "origin", "HEAD:refs/heads/main"]) {
            Ok(_) => break (merged, text(git(&repo, &["rev-parse", "HEAD"])?)),
            // Another PC pushed in between: merge again on top of it.
            Err(_) if attempt < 3 => {}
            Err(e) => return Err(e),
        }
    };

    // A `squad env set` that ran during the network calls wins over the merge.
    let now = to_map(&load_env_from(env_file)?);
    let local = match merge(&start, &now, &merged, Some(Prefer::Mine)) {
        Ok(v) => v,
        Err(_) => bail!("The local vault changed during the sync. Run it again."),
    };
    let next = EnvVault {
        vars: local
            .iter()
            .map(|(key, value)| EnvEntry {
                key: key.clone(),
                value: value.clone(),
            })
            .collect(),
    };
    save_env_to(&next, env_file)?;
    let k = key.context("No key")?;
    atomic_write_bytes(&key_file, &[&k.salt[..], &k.key[..]].concat(), true)?;
    atomic_write_bytes(&synced_file, head.as_bytes(), true)?;

    let keys: BTreeSet<&String> = now.keys().chain(local.keys()).collect();
    Ok(keys
        .into_iter()
        .filter(|k| now.get(*k) != local.get(*k))
        .map(|k| (k.clone(), now.get(k).cloned(), local.get(k).cloned()))
        .collect())
}

/// Read a password from the terminal without showing it.
pub fn read_password(label: &str) -> Result<String> {
    use crossterm::event::{read, Event, KeyCode, KeyEventKind, KeyModifiers};
    use std::io::Write;
    // Raw before the label: nothing typed or pasted at it gets echoed.
    crossterm::terminal::enable_raw_mode().context("A terminal is needed to type the password")?;
    eprint!("{label}: ");
    std::io::stderr().flush()?;
    let mut out = String::new();
    let result = loop {
        match read() {
            Ok(Event::Key(k)) if k.kind != KeyEventKind::Release => match k.code {
                KeyCode::Enter => break Ok(out),
                KeyCode::Char('c') if k.modifiers.contains(KeyModifiers::CONTROL) => {
                    break Err(anyhow::anyhow!("Cancelled"))
                }
                KeyCode::Esc => break Err(anyhow::anyhow!("Cancelled")),
                KeyCode::Backspace => {
                    out.pop();
                }
                KeyCode::Char(c) => out.push(c),
                _ => {}
            },
            Ok(Event::Paste(s)) => out.push_str(s.trim_end_matches(['\r', '\n'])),
            Ok(_) => {}
            Err(e) => break Err(e.into()),
        }
    };
    let _ = crossterm::terminal::disable_raw_mode();
    eprintln!();
    result
}

#[cfg(test)]
#[path = "tests/secretsync.rs"]
mod tests;
