//! Shared Claude Code setting blocks: named JSON fragments (`permissions`,
//! `hooks`, `env`, ...) merged into a project's `.claude/settings.local.json`,
//! Claude Code's personal, uncommitted scope.

use crate::config::{
    atomic_write_bytes, clean_path, config_path, load_toml_or_default, read_or_empty, remote,
    save_toml_to,
};
use crate::json::{self, JsonValue};
use anyhow::{anyhow, bail, Result};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    env,
    path::{Path, PathBuf},
};

#[derive(Clone, Default, Serialize, Deserialize, Debug, PartialEq, Eq)]
pub struct SettingEntry {
    pub name: String,
    /// The block as one line of JSON: `{"permissions":{"allow":["..."]}}`.
    pub json: String,
}

impl SettingEntry {
    pub fn block(&self) -> Result<JsonValue> {
        parse_block(&self.json).map_err(|e| anyhow!("{}: {e}", self.name))
    }
    /// What the block sets, without its values (`env` may hold tokens):
    /// `permissions(allow, deny), model`.
    pub fn summary(&self) -> String {
        let Ok(block) = self.block() else {
            return "(invalid JSON)".into();
        };
        let keys = |v: &JsonValue| -> Vec<String> {
            v.as_object()
                .unwrap_or_default()
                .iter()
                .map(|(k, _)| k.clone())
                .collect()
        };
        keys(&block)
            .into_iter()
            .map(|k| match block.get(&k).map(keys) {
                Some(sub) if !sub.is_empty() => format!("{k}({})", sub.join(", ")),
                _ => k,
            })
            .collect::<Vec<_>>()
            .join(", ")
    }
}

#[derive(Clone, Default, Serialize, Deserialize, Debug, PartialEq, Eq)]
pub struct SettingVault {
    #[serde(default)]
    pub settings: Vec<SettingEntry>,
}

/// `claude_settings.toml` next to `config.toml` (written private: `env`
/// blocks can hold tokens).
pub fn settings_path() -> Result<PathBuf> {
    if let Some(p) = env::var_os("AGENTSQUAD_CLAUDE_SETTINGS").filter(|s| !s.is_empty()) {
        return Ok(p.into());
    }
    Ok(config_path()?.with_file_name("claude_settings.toml"))
}
pub fn load_settings() -> Result<SettingVault> {
    load_toml_or_default(&settings_path()?)
}
pub fn save_settings(v: &SettingVault) -> Result<()> {
    save_toml_to(v, &settings_path()?, true)
}

/// What each project's own settings held where a block now applies (one line
/// of JSON per project folder), so unticking the block puts it back.
// ponytail: keyed by folder; a project moved while a block is applied gets
// the block's values removed but its earlier ones not restored.
#[derive(Default, Serialize, Deserialize)]
struct Originals {
    #[serde(default)]
    projects: BTreeMap<String, String>,
}
fn originals_path() -> Result<PathBuf> {
    Ok(settings_path()?.with_file_name("claude_settings_originals.toml"))
}

/// Pretty output holds newlines only between tokens (strings escape theirs).
pub fn one_line(v: &JsonValue) -> String {
    v.to_pretty().lines().map(str::trim).collect()
}

/// A settings object, minus the hooks and status line squad itself writes
/// into every project (a pasted settings.local.json holds them).
fn parse_block(text: &str) -> Result<JsonValue, String> {
    let mut root = json::parse(text)?;
    if root.as_object().is_none() {
        return Err("Settings must be a JSON object: {\"key\": ...}".into());
    }
    if let Some(JsonValue::Object(events)) = root.remove("hooks") {
        let kept: Vec<_> = events
            .into_iter()
            .filter_map(|(event, v)| match v {
                JsonValue::Array(mut list) => {
                    list.retain(|e| !crate::ledger::is_squad_hook(e));
                    (!list.is_empty()).then_some((event, JsonValue::Array(list)))
                }
                other => Some((event, other)),
            })
            .collect();
        if !kept.is_empty() {
            root.set("hooks", JsonValue::Object(kept));
        }
    }
    drop_squad_status_line(&mut root);
    if root.as_object().is_none_or(<[_]>::is_empty) {
        return Err("No settings in there to save.".into());
    }
    Ok(root)
}

fn drop_squad_status_line(root: &mut JsonValue) {
    if root
        .get("statusLine")
        .is_some_and(crate::usage::is_squad_status_line)
    {
        root.remove("statusLine");
    }
}

/// Entries for what was typed in the editor: JSON, or the path of a settings
/// file (relative to `base`). A blank name saves every top-level key as a
/// block of its own, named after it.
pub fn entries_from_input(
    name: &str,
    input: &str,
    base: Option<&Path>,
) -> Result<Vec<SettingEntry>, String> {
    let input = input.trim();
    if input.is_empty() {
        return Err("Paste settings JSON, or type the path of a settings file.".into());
    }
    let block = if input.starts_with('{') {
        parse_block(input)?
    } else {
        let mut path = crate::skills::expand_user_path(clean_path(input));
        if let Some(base) = base {
            path = base.join(path); // an absolute path replaces `base`
        }
        let text = std::fs::read_to_string(&path)
            .map_err(|e| format!("Not JSON, and cannot read {}: {e}", path.display()))?;
        parse_block(&text)?
    };
    if !name.trim().is_empty() {
        return Ok(vec![SettingEntry {
            name: crate::models::validate_model_name(name)?,
            json: one_line(&block),
        }]);
    }
    block
        .as_object()
        .unwrap_or_default()
        .iter()
        .map(|(k, v)| {
            Ok(SettingEntry {
                name: crate::models::validate_model_name(k)?,
                json: one_line(&JsonValue::Object(vec![(k.clone(), v.clone())])),
            })
        })
        .collect()
}

/// Everything in `want` is set in `have` (key and list order do not matter).
fn contains(have: &JsonValue, want: &JsonValue) -> bool {
    match (have, want) {
        (JsonValue::Object(_), JsonValue::Object(w)) => w
            .iter()
            .all(|(k, v)| have.get(k).is_some_and(|h| contains(h, v))),
        (JsonValue::Array(h), JsonValue::Array(w)) => {
            w.iter().all(|x| h.iter().any(|y| same(y, x)))
        }
        _ => have == want,
    }
}

fn same(a: &JsonValue, b: &JsonValue) -> bool {
    contains(a, b) && contains(b, a)
}

/// Objects merge, lists gain what they miss, any other value is replaced.
fn merge(into: &mut JsonValue, from: &JsonValue) {
    match (into, from) {
        (JsonValue::Object(have), JsonValue::Object(add)) => {
            for (k, v) in add {
                match have.iter_mut().find(|(hk, _)| hk == k) {
                    Some((_, h)) => merge(h, v),
                    None => have.push((k.clone(), v.clone())),
                }
            }
        }
        (JsonValue::Array(have), JsonValue::Array(add)) => {
            for v in add {
                if !have.iter().any(|h| same(h, v)) {
                    have.push(v.clone());
                }
            }
        }
        (into, from) => *into = from.clone(),
    }
}

/// Undo `merge`: take out what still equals the block, and what that empties.
fn subtract(root: &mut JsonValue, block: &JsonValue) {
    for (k, v) in block.as_object().unwrap_or_default() {
        let Some(entries) = root.as_object_mut() else {
            return;
        };
        let Some(pos) = entries.iter().position(|(rk, _)| rk == k) else {
            continue;
        };
        let gone = match (&mut entries[pos].1, v) {
            (have @ JsonValue::Object(_), JsonValue::Object(_)) => {
                subtract(have, v);
                have.as_object().is_some_and(<[_]>::is_empty)
            }
            (JsonValue::Array(have), JsonValue::Array(del)) => {
                have.retain(|h| !del.iter().any(|d| same(h, d)));
                have.is_empty()
            }
            (have, v) => have == v,
        };
        if gone {
            entries.remove(pos);
        }
    }
}

/// The part of `have` that merging `block` touches: values it replaces and
/// list entries it repeats.
fn overlap(have: &JsonValue, block: &JsonValue) -> JsonValue {
    let mut out = Vec::new();
    for (k, v) in block.as_object().unwrap_or_default() {
        let Some(h) = have.get(k) else { continue };
        let part = match (h, v) {
            (JsonValue::Object(_), JsonValue::Object(_)) => overlap(h, v),
            (JsonValue::Array(h), JsonValue::Array(v)) => JsonValue::Array(
                h.iter()
                    .filter(|x| v.iter().any(|y| same(x, y)))
                    .cloned()
                    .collect(),
            ),
            _ => h.clone(),
        };
        let empty = matches!(&part, JsonValue::Object(o) if o.is_empty())
            || matches!(&part, JsonValue::Array(a) if a.is_empty());
        if !empty {
            out.push((k.clone(), part));
        }
    }
    JsonValue::Object(out)
}

/// `merge`, except that a value already there wins.
fn fill(into: &mut JsonValue, from: &JsonValue) {
    match (into, from) {
        (JsonValue::Object(have), JsonValue::Object(add)) => {
            for (k, v) in add {
                match have.iter_mut().find(|(hk, _)| hk == k) {
                    Some((_, h)) => fill(h, v),
                    None => have.push((k.clone(), v.clone())),
                }
            }
        }
        (into @ JsonValue::Array(_), JsonValue::Array(_)) => merge(into, from),
        _ => {}
    }
}

pub(crate) fn read_local(dir: &Path) -> Result<(PathBuf, JsonValue)> {
    if remote(dir).is_some() {
        bail!("Claude settings cannot be written to a project on a server");
    }
    let file = dir.join(".claude").join("settings.local.json");
    let text = read_or_empty(&file).ok_or_else(|| anyhow!("Cannot read {}", file.display()))?;
    let root = if text.trim().is_empty() {
        JsonValue::empty_object()
    } else {
        json::parse(&text).map_err(|e| anyhow!("{} left alone: {e}", file.display()))?
    };
    if root.as_object().is_none() {
        bail!("{} left alone: not a JSON object", file.display());
    }
    Ok((file, root))
}

/// Names of the vault blocks fully set in the project's local settings.
pub fn applied_names(vault: &SettingVault, dir: &Path) -> BTreeSet<String> {
    let Ok((_, root)) = read_local(dir) else {
        return BTreeSet::new();
    };
    applied(vault, &root)
        .into_iter()
        .map(|e| e.name.clone())
        .collect()
}

fn applied<'a>(vault: &'a SettingVault, root: &JsonValue) -> Vec<&'a SettingEntry> {
    vault
        .settings
        .iter()
        .filter(|e| e.block().is_ok_and(|b| contains(root, &b)))
        .collect()
}

/// Take `remove` out of the local settings (putting back what the project had
/// there before), then merge `add` in, so a value both hold stays. `held` are
/// the blocks the file holds now. Blocks that set one key differently write
/// nothing. Returns whether the file changed.
fn rewrite(
    dir: &Path,
    held: &[&SettingEntry],
    remove: &[&SettingEntry],
    add: &[&SettingEntry],
) -> Result<bool> {
    let (file, old) = read_local(dir)?;
    let originals_file = originals_path()?;
    let mut originals: Originals = load_toml_or_default(&originals_file)?;
    let key = dir.display().to_string();
    let before = originals
        .projects
        .get(&key)
        .and_then(|t| json::parse(t).ok())
        .unwrap_or_else(JsonValue::empty_object);
    let take_out = |root: &mut JsonValue, entries: &[&SettingEntry]| -> Result<()> {
        let blocks = entries
            .iter()
            .map(|e| e.block())
            .collect::<Result<Vec<_>>>()?;
        for b in &blocks {
            subtract(root, b);
        }
        for b in &blocks {
            fill(root, &overlap(&before, b));
        }
        Ok(())
    };
    let mut root = old.clone();
    take_out(&mut root, remove)?;
    // The project's settings without any block: what `add` lands on.
    let mut own = old.clone();
    take_out(&mut own, held)?;
    drop_squad_status_line(&mut own);
    let blocks = add.iter().map(|e| e.block()).collect::<Result<Vec<_>>>()?;
    for b in &blocks {
        if b.get("statusLine").is_some() {
            // Replaced whole: squad's own puts itself back when none is set.
            drop_squad_status_line(&mut root);
        }
        merge(&mut root, b);
    }
    if let Some(i) = blocks.iter().position(|b| !contains(&root, b)) {
        bail!(
            "'{}' and another picked block set the same key differently; untick one",
            add[i].name
        );
    }
    let mut now = JsonValue::empty_object();
    for b in &blocks {
        fill(&mut now, &overlap(&own, b));
    }
    if now != before {
        if now.as_object().is_none_or(<[_]>::is_empty) {
            originals.projects.remove(&key);
        } else {
            originals.projects.insert(key, one_line(&now));
        }
        save_toml_to(&originals, &originals_file, true)?;
    }
    if same(&root, &old) {
        return Ok(false);
    }
    atomic_write_bytes(&file, root.to_pretty().as_bytes(), true)?;
    let _ = crate::ledger::exclude_entry_from_git(dir, ".claude/settings.local.json");
    Ok(true)
}

/// Make the project hold the `picked` blocks: `before` (the ones it held when
/// the modal opened) lose their values when unpicked, which brings back what
/// the project had there before; anything else in the file stays. Returns
/// `(added, removed)` block counts.
pub fn sync_project_settings(
    dir: &Path,
    vault: &SettingVault,
    picked: &BTreeSet<String>,
    before: &BTreeSet<String>,
) -> Result<(usize, usize)> {
    let of = |f: &dyn Fn(&str) -> bool| -> Vec<&SettingEntry> {
        vault.settings.iter().filter(|e| f(&e.name)).collect()
    };
    let remove = of(&|n| before.contains(n) && !picked.contains(n));
    let add = of(&|n| picked.contains(n));
    let held = of(&|n| before.contains(n));
    if !rewrite(dir, &held, &remove, &add)? {
        return Ok((0, 0));
    }
    let new = add.iter().filter(|e| !before.contains(&e.name)).count();
    Ok((new, remove.len()))
}

/// Carry an edited block into every project that holds the old version, so
/// no old permission rule is left behind. `vault` is the one before the edit.
/// Returns how many files changed and `dir: error` lines.
pub fn propagate_setting<'a>(
    dirs: impl IntoIterator<Item = &'a Path>,
    vault: &SettingVault,
    old: &SettingEntry,
    new: &SettingEntry,
) -> (usize, Vec<String>) {
    let (mut changed, mut errors) = (0, Vec::new());
    for dir in dirs {
        let Ok((_, root)) = read_local(dir) else {
            continue;
        };
        let held = applied(vault, &root);
        let mut keep = held.clone();
        keep.retain(|e| e.name != old.name);
        if keep.len() == held.len() {
            continue;
        }
        keep.push(new);
        match rewrite(dir, &held, &[old], &keep) {
            Ok(true) => changed += 1,
            Ok(false) => {}
            Err(e) => errors.push(format!("{}: {e:#}", dir.display())),
        }
    }
    (changed, errors)
}
