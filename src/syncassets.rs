//! What `squad secret sync` carries besides the secrets: lessons, skills,
//! Claude settings blocks, references, prompts and plugins, as `kind/name`
//! entries of the same string map the secrets travel in (env keys cannot hold a `/`).

use crate::{
    claude_settings::{self, SettingEntry, SettingVault},
    config::atomic_write_bytes,
    envvault, knowledge, plugins, prompts, refs, skills,
};
use anyhow::{anyhow, bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
};

pub type Vars = BTreeMap<String, String>;

/// A skill's files past this size stay on this PC.
const MAX_SKILL: usize = 1 << 20;

/// Where the synced lists live on this PC.
pub struct Vaults {
    pub refs: PathBuf,
    pub skills: PathBuf,
    pub settings: PathBuf,
    pub lessons: PathBuf,
    pub prompts: PathBuf,
    pub plugins: PathBuf,
}

impl Vaults {
    /// The folder layout next to `env_file`.
    pub fn beside(env_file: &Path) -> Self {
        Vaults {
            refs: env_file.with_file_name("references.toml"),
            skills: env_file.with_file_name("skills.toml"),
            settings: env_file.with_file_name("claude_settings.toml"),
            lessons: env_file.with_file_name("memory"),
            prompts: env_file.with_file_name("prompts"),
            plugins: env_file.with_file_name("plugins.toml"),
        }
    }

    /// The lists squad uses. Tests always stay next to their own `env_file`,
    /// so they never touch the real ones.
    pub fn configured(env_file: &Path) -> Result<Self> {
        if cfg!(test) {
            return Ok(Self::beside(env_file));
        }
        Ok(Vaults {
            refs: refs::refs_path()?,
            skills: skills::skills_path()?,
            settings: claude_settings::settings_path()?,
            lessons: knowledge::dir()?,
            prompts: prompts::dir()?,
            plugins: plugins::plugins_path()?,
        })
    }

    /// Whether this PC has the list `key` belongs to: without its file,
    /// nothing in it was deleted here, it just is not there.
    pub fn holds(&self, env_file: &Path, key: &str) -> bool {
        match key.split_once('/') {
            None => env_file.exists(),
            Some(("ref", _)) => self.refs.exists(),
            Some(("skill", _)) => self.skills.exists(),
            Some(("setting", _)) => self.settings.exists(),
            Some(("prompt", _)) => self.prompts.exists(),
            Some(("plugin", _)) => self.plugins.exists(),
            Some(_) => self.lessons.exists(),
        }
    }

    /// Whether an entry missing here must be restored rather than deleted
    /// everywhere: lessons always, prompts unless deleted in the app.
    pub fn restores(&self, key: &str) -> bool {
        match key.split_once('/') {
            Some(("lesson", _)) => true,
            Some(("prompt", id)) => !prompts::deleted(&self.prompts, id),
            _ => false,
        }
    }

    /// The entries here, and the keys that exist but could not be read.
    pub fn read(&self) -> Result<(Vars, BTreeSet<String>)> {
        let mut out = Vars::new();
        let mut unreadable = BTreeSet::new();
        for r in refs::load_refs_from(&self.refs)?.references {
            out.insert(format!("ref/{}", r.name), toml::to_string(&r)?);
        }
        for s in claude_settings_from(&self.settings)?.settings {
            out.insert(format!("setting/{}", s.name), toml::to_string(&s)?);
        }
        for p in prompts::load_all(&self.prompts)? {
            out.insert(format!("prompt/{}", p.id), prompts::render(&p));
        }
        for p in plugins::load_plugins_from(&self.plugins)?.plugins {
            out.insert(format!("plugin/{}", p.id), toml::to_string(&p)?);
        }
        for s in skills::load_skills_from(&self.skills)?.skills {
            let key = format!("skill/{}", s.name);
            match pack_skill(&s) {
                Ok(packed) => {
                    out.insert(key, toml::to_string(&packed)?);
                }
                Err(_) => {
                    unreadable.insert(key);
                }
            }
        }
        // Retired last, so it wins over a live copy of the same name.
        for (dir, state) in [
            (self.lessons.clone(), 'A'),
            (self.lessons.join("retired"), 'R'),
        ] {
            let Ok(entries) = fs::read_dir(&dir) else {
                continue;
            };
            for e in entries.flatten() {
                let Ok(name) = e.file_name().into_string() else {
                    continue;
                };
                if !lesson_name(&name) || !e.file_type().is_ok_and(|t| t.is_file()) {
                    continue;
                }
                match fs::read_to_string(e.path()) {
                    Ok(body) => out.insert(format!("lesson/{name}"), format!("{state}\n{body}")),
                    Err(_) => {
                        unreadable.insert(format!("lesson/{name}"));
                        None
                    }
                };
            }
        }
        // An entry the other PCs would refuse stays here instead of stopping
        // their whole sync.
        out.retain(|key, value| {
            let Some((kind, name)) = key.split_once('/') else {
                return true;
            };
            let ok = check(kind, name, Some(value)).is_ok();
            if !ok {
                unreadable.insert(key.clone());
            }
            ok
        });
        Ok((out, unreadable))
    }

    /// Write the entries of `next` that differ from `now`. Everything is
    /// checked before the first file is touched: the remote is not trusted
    /// to name files.
    pub fn write(&self, now: &Vars, next: &Vars) -> Result<()> {
        let keys: BTreeSet<&String> = now.keys().chain(next.keys()).collect();
        let changed: Vec<(&str, &str, Option<&String>)> = keys
            .into_iter()
            .filter(|k| now.get(*k) != next.get(*k))
            .filter_map(|k| {
                let (kind, name) = k.split_once('/')?;
                Some((kind, name, next.get(k)))
            })
            .collect();
        for (kind, name, value) in &changed {
            check(kind, name, value.map(String::as_str))
                .with_context(|| format!("Refusing {kind}/{name} from the remote"))?;
        }
        let touched = |k: &str| changed.iter().any(|c| c.0 == k);

        if touched("ref") {
            let mut v = refs::load_refs_from(&self.refs)?;
            for (_, name, value) in changed.iter().filter(|c| c.0 == "ref") {
                let new = value.map(|t| toml::from_str(t)).transpose()?;
                upsert(&mut v.references, |r| r.name == *name, new);
            }
            refs::save_refs_to(&v, &self.refs)?;
        }
        if touched("setting") {
            let mut v = claude_settings_from(&self.settings)?;
            for (_, name, value) in changed.iter().filter(|c| c.0 == "setting") {
                let new = value.map(|t| toml::from_str(t)).transpose()?;
                upsert(&mut v.settings, |s: &SettingEntry| s.name == *name, new);
            }
            crate::config::save_toml_to(&v, &self.settings, true)?;
        }
        if touched("skill") {
            let mut v = skills::load_skills_from(&self.skills)?;
            for (_, name, value) in changed.iter().filter(|c| c.0 == "skill") {
                let new = value.map(|t| self.unpack_skill(name, t)).transpose()?;
                upsert(&mut v.skills, |s| s.name == *name, new);
            }
            skills::save_skills_to(&v, &self.skills)?;
        }
        if touched("plugin") {
            let mut v = plugins::load_plugins_from(&self.plugins)?;
            for (_, id, value) in changed.iter().filter(|c| c.0 == "plugin") {
                let new = value.map(|t| toml::from_str(t)).transpose()?;
                upsert(&mut v.plugins, |p: &plugins::PluginEntry| p.id == *id, new);
            }
            plugins::save_plugins_to(&v, &self.plugins)?;
        }
        for (_, id, value) in changed.iter().filter(|c| c.0 == "prompt") {
            match value {
                Some(text) => {
                    prompts::save(&self.prompts, &prompts::parse(id, text))?;
                }
                None if self.prompts.join(format!("{id}.md")).exists() => {
                    prompts::delete(&self.prompts, id)?;
                }
                None => {}
            }
        }
        for (_, name, value) in changed.iter().filter(|c| c.0 == "lesson") {
            // A lesson is never deleted by a sync; retiring is a move.
            let Some((state, body)) = value.and_then(|v| v.split_once('\n')) else {
                continue;
            };
            let live = self.lessons.join(name);
            let retired = self.lessons.join("retired").join(name);
            let (to, from) = if state == "R" {
                (retired, live)
            } else {
                (live, retired)
            };
            atomic_write_bytes(&to, body.as_bytes(), false)?;
            if from.exists() {
                fs::remove_file(&from)?;
            }
        }
        Ok(())
    }

    /// A skill from another PC. Its files go into a folder squad manages,
    /// never over the folder an entry here was registered from.
    fn unpack_skill(&self, name: &str, text: &str) -> Result<skills::SkillEntry> {
        let packed: Packed = toml::from_str(text)?;
        let mut source_path = None;
        if !packed.files.is_empty() {
            let dir = self.skills.with_file_name("synced-skills").join(name);
            if dir.exists() {
                fs::remove_dir_all(&dir)?;
            }
            for (rel, data) in &packed.files {
                atomic_write_bytes(&dir.join(rel), &decode(data)?, false)?;
            }
            source_path = Some(dir.display().to_string());
        }
        Ok(skills::SkillEntry {
            name: name.to_string(),
            description: packed.description,
            source_path,
            instructions: packed.instructions,
        })
    }
}

fn claude_settings_from(p: &Path) -> Result<SettingVault> {
    crate::config::load_toml_or_default(p)
}

fn upsert<T>(list: &mut Vec<T>, same: impl Fn(&T) -> bool, new: Option<T>) {
    let at = list.iter().position(same);
    match (at, new) {
        (Some(i), Some(n)) => list[i] = n,
        (Some(i), None) => {
            list.remove(i);
        }
        (None, Some(n)) => list.push(n),
        (None, None) => {}
    }
}

#[derive(Default, Serialize, Deserialize)]
struct Packed {
    #[serde(default)]
    description: String,
    #[serde(default)]
    instructions: String,
    /// `/`-separated path to `t:<text>` or `x:<hex>`.
    #[serde(default)]
    files: BTreeMap<String, String>,
}

fn pack_skill(s: &skills::SkillEntry) -> Result<Packed> {
    let mut packed = Packed {
        description: s.description.clone(),
        ..Packed::default()
    };
    let Some(src) = &s.source_path else {
        packed.instructions = s.instructions.clone();
        return Ok(packed);
    };
    let src = skills::expand_user_path(src);
    let mut total = 0;
    if src.is_dir() {
        pack_dir(&src, "", &mut packed.files, &mut total)?;
    } else {
        pack_file(&src, "SKILL.md".into(), &mut packed.files, &mut total)?;
    }
    if !packed.files.contains_key("SKILL.md") {
        bail!("No SKILL.md in {}", src.display());
    }
    Ok(packed)
}

fn pack_dir(
    dir: &Path,
    prefix: &str,
    out: &mut BTreeMap<String, String>,
    total: &mut usize,
) -> Result<()> {
    for e in fs::read_dir(dir)? {
        let e = e?;
        let name = e
            .file_name()
            .into_string()
            .map_err(|_| anyhow!("Unreadable file name in {}", dir.display()))?;
        if name == ".git" || name == ".DS_Store" {
            continue;
        }
        // Symlinks are neither, so nothing outside the folder is picked up.
        let kind = e.file_type()?;
        if kind.is_dir() {
            pack_dir(&e.path(), &format!("{prefix}{name}/"), out, total)?;
        } else if kind.is_file() {
            let root_md = prefix.is_empty() && name.eq_ignore_ascii_case("SKILL.md");
            let rel = if root_md {
                "SKILL.md".into()
            } else {
                format!("{prefix}{name}")
            };
            pack_file(&e.path(), rel, out, total)?;
        }
    }
    Ok(())
}

fn pack_file(
    path: &Path,
    rel: String,
    out: &mut BTreeMap<String, String>,
    total: &mut usize,
) -> Result<()> {
    *total += usize::try_from(fs::metadata(path)?.len())?;
    if *total > MAX_SKILL {
        bail!("Skill is larger than {MAX_SKILL} bytes");
    }
    let data = match String::from_utf8(fs::read(path)?) {
        Ok(text) => format!("t:{text}"),
        Err(e) => {
            let hex: String = e.as_bytes().iter().map(|b| format!("{b:02x}")).collect();
            format!("x:{hex}")
        }
    };
    out.insert(rel, data);
    Ok(())
}

fn decode(data: &str) -> Result<Vec<u8>> {
    if let Some(text) = data.strip_prefix("t:") {
        return Ok(text.as_bytes().to_vec());
    }
    let hex = data
        .strip_prefix("x:")
        .filter(|h| h.len() % 2 == 0 && h.bytes().all(|b| b.is_ascii_hexdigit()))
        .context("Unknown file encoding")?;
    (0..hex.len())
        .step_by(2)
        .map(|i| Ok(u8::from_str_radix(&hex[i..i + 2], 16)?))
        .collect()
}

fn lesson_name(name: &str) -> bool {
    name.ends_with(".md")
        && name != "README.md"
        && !name.starts_with('.')
        && !name.contains(['/', '\\', ':'])
}

/// A relative path that stays inside its folder on Windows and Unix alike.
fn safe_relative(rel: &str) -> bool {
    !rel.contains(['\\', ':']) && rel.split('/').all(|p| !matches!(p, "" | "." | ".."))
}

fn check(kind: &str, name: &str, value: Option<&str>) -> Result<()> {
    let ok = match kind {
        "ref" => refs::validate_ref_name(name).is_ok_and(|n| n == name),
        "setting" => crate::models::validate_model_name(name).is_ok_and(|n| n == name),
        "skill" => skills::validate_skill_name(name).is_ok_and(|n| n == name),
        "lesson" => lesson_name(name),
        "prompt" => prompts::valid_id(name),
        "plugin" => plugins::validate_plugin_id(name).is_ok_and(|n| n == name),
        _ => false,
    };
    if !ok {
        bail!("Not a valid name");
    }
    let Some(value) = value else {
        return Ok(());
    };
    match kind {
        "ref" => {
            let r: refs::ReferenceEntry = toml::from_str(value)?;
            if r.name != name || refs::normalize_url(&r.url).is_err() {
                bail!("Not a valid reference");
            }
        }
        "setting" => {
            let s: SettingEntry = toml::from_str(value)?;
            if s.name != name {
                bail!("Name mismatch");
            }
            s.block()?;
        }
        "skill" => {
            let p: Packed = toml::from_str(value)?;
            if !p.files.is_empty() && !p.files.contains_key("SKILL.md") {
                bail!("No SKILL.md");
            }
            for (rel, data) in &p.files {
                if !safe_relative(rel) {
                    bail!("Unsafe file path {rel}");
                }
                decode(data)?;
            }
        }
        "plugin" => {
            let p: plugins::PluginEntry = toml::from_str(value)?;
            if p.id != name || plugins::validate_repo(&p.repo).is_err() {
                bail!("Not a valid plugin");
            }
        }
        _ => {}
    }
    Ok(())
}

/// Whether `key` is a plain secret, not one of the entries above.
pub fn is_secret(key: &str) -> bool {
    !key.contains('/')
}

/// Check the secret keys of a remote map too.
pub fn check_secrets(vars: &Vars) -> Result<()> {
    for key in vars.keys().filter(|k| is_secret(k)) {
        if envvault::validate_env_key(key).as_deref() != Ok(key.as_str()) {
            bail!("Refusing an invalid secret name from the remote");
        }
    }
    Ok(())
}
