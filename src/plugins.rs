//! Shared Claude Code plugins: `name@marketplace` entries stored in
//! `plugins.toml` (auto-discovered from `~/.claude/plugins/` when present) and
//! toggled per project in `.claude/settings.local.json` (`enabledPlugins` and
//! `extraKnownMarketplaces`).

use crate::claude_settings::read_local;
use crate::config::{
    atomic_write_bytes, config_path, home_dir_string, load_toml_or_default, save_toml_to,
};
use crate::json::{self, JsonValue};
use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    env, fs,
    path::{Path, PathBuf},
};

#[derive(Clone, Default, Serialize, Deserialize, Debug, PartialEq, Eq)]
pub struct PluginEntry {
    /// `<name>@<marketplace>` (e.g. `caveman@caveman`, `rust-analyzer-lsp@claude-plugins-official`).
    pub id: String,
    /// Optional GitHub `owner/repo` written into `extraKnownMarketplaces` when enabled.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub repo: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
}

impl PluginEntry {
    pub fn marketplace(&self) -> Option<&str> {
        self.id.split_once('@').map(|(_, mp)| mp)
    }
}

#[derive(Clone, Default, Serialize, Deserialize, Debug, PartialEq, Eq)]
pub struct PluginVault {
    #[serde(default)]
    pub plugins: Vec<PluginEntry>,
}

pub fn plugins_path() -> Result<PathBuf> {
    if let Some(p) = env::var_os("AGENTSQUAD_PLUGINS").filter(|s| !s.is_empty()) {
        return Ok(p.into());
    }
    Ok(config_path()?.with_file_name("plugins.toml"))
}

pub fn load_plugins_from(p: &Path) -> Result<PluginVault> {
    load_toml_or_default(p)
}

pub fn load_plugins() -> Result<PluginVault> {
    load_plugins_from(&plugins_path()?)
}

pub fn save_plugins_to(v: &PluginVault, p: &Path) -> Result<()> {
    save_toml_to(v, p, true)
}

pub fn save_plugins(v: &PluginVault) -> Result<()> {
    save_plugins_to(v, &plugins_path()?)
}

fn valid_part(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 80
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

/// Validate `name@marketplace`. Returns the trimmed ID.
pub fn validate_plugin_id(raw: &str) -> Result<String, String> {
    let id = raw.trim();
    let Some((name, mp)) = id.split_once('@') else {
        return Err("Use <name>@<marketplace> (e.g. caveman@caveman).".into());
    };
    if mp.contains('@') || !valid_part(name) || !valid_part(mp) {
        return Err("Use letters, digits, '-', '_', '.' on both sides of '@'.".into());
    }
    Ok(id.to_string())
}

/// Validate optional GitHub `owner/repo` shorthand.
pub fn validate_repo(raw: &str) -> Result<String, String> {
    let repo = raw.trim();
    if repo.is_empty() {
        return Ok(String::new());
    }
    let Some((owner, name)) = repo.split_once('/') else {
        return Err("Repo must be owner/repo (or blank).".into());
    };
    if name.contains('/') || !valid_part(owner) || !valid_part(name) {
        return Err("Repo must be owner/repo using safe characters.".into());
    }
    Ok(repo.to_string())
}

pub fn upsert_plugin(vault: &mut PluginVault, entry: PluginEntry) {
    if let Some(pos) = vault
        .plugins
        .iter()
        .position(|p| p.id.eq_ignore_ascii_case(&entry.id))
    {
        vault.plugins[pos] = entry;
    } else {
        vault.plugins.push(entry);
    }
    vault.plugins.sort_by_key(|p| p.id.to_lowercase());
}

pub fn remove_plugin(vault: &mut PluginVault, id: &str) -> bool {
    let before = vault.plugins.len();
    vault.plugins.retain(|p| !p.id.eq_ignore_ascii_case(id));
    vault.plugins.len() != before
}

/// Installed Claude Code plugins on this PC, keyed by `<name>@<marketplace>`
/// with `(version, github_repo)`. Read-only and best effort.
pub fn discover_installed_from(claude_dir: &Path) -> BTreeMap<String, (String, String)> {
    let mut repos: BTreeMap<String, String> = BTreeMap::new();
    let mp_path = claude_dir.join("plugins").join("known_marketplaces.json");
    if let Ok(text) = fs::read_to_string(mp_path) {
        if let Ok(root) = json::parse(&text) {
            for (mp, info) in root.as_object().unwrap_or_default() {
                let repo = match info.get("source").and_then(|s| s.get("repo")) {
                    Some(JsonValue::String(s)) => s.as_str(),
                    _ => "",
                };
                if !repo.is_empty() {
                    repos.insert(mp.clone(), repo.to_string());
                }
            }
        }
    }
    let mut out = BTreeMap::new();
    let inst_path = claude_dir.join("plugins").join("installed_plugins.json");
    if let Ok(text) = fs::read_to_string(inst_path) {
        if let Ok(root) = json::parse(&text) {
            if let Some(plugins) = root.get("plugins").and_then(JsonValue::as_object) {
                for (id, entries) in plugins {
                    let version = match entries {
                        JsonValue::Array(a) => match a.first().and_then(|e| e.get("version")) {
                            Some(JsonValue::String(s)) => s.clone(),
                            _ => String::new(),
                        },
                        _ => String::new(),
                    };
                    let repo = id
                        .split_once('@')
                        .and_then(|(_, mp)| repos.get(mp))
                        .cloned()
                        .unwrap_or_default();
                    out.insert(id.clone(), (version, repo));
                }
            }
        }
    }
    out
}

pub fn discover_installed() -> BTreeMap<String, (String, String)> {
    // Tests stay isolated from the developer's real ~/.claude/plugins.
    if cfg!(test) {
        return BTreeMap::new();
    }
    let Some(home) = home_dir_string() else {
        return BTreeMap::new();
    };
    discover_installed_from(&PathBuf::from(home).join(".claude"))
}

/// Merge discovered local plugins into `vault` in memory (without saving) so
/// every installed plugin appears right away alongside user-registered ones.
pub fn merged_view(
    vault: &PluginVault,
    installed: &BTreeMap<String, (String, String)>,
) -> Vec<PluginEntry> {
    // Key by lowercase so casing differences between ~/.claude/plugins and plugins.toml do not duplicate rows.
    let mut by_id: BTreeMap<String, PluginEntry> = BTreeMap::new();
    for (id, (version, repo)) in installed {
        by_id.insert(
            id.to_lowercase(),
            PluginEntry {
                id: id.clone(),
                repo: repo.clone(),
                description: if version.is_empty() {
                    "installed".into()
                } else {
                    format!("v{version}")
                },
            },
        );
    }
    for entry in &vault.plugins {
        by_id.insert(entry.id.to_lowercase(), entry.clone());
    }
    by_id.into_values().collect()
}

/// Project's `enabledPlugins` map from `.claude/settings.local.json`.
pub fn read_project_plugins(dir: &Path) -> BTreeMap<String, bool> {
    let Ok((_, root)) = read_local(dir) else {
        return BTreeMap::new();
    };
    let mut out = BTreeMap::new();
    if let Some(entries) = root.get("enabledPlugins").and_then(JsonValue::as_object) {
        for (k, v) in entries {
            if let JsonValue::Bool(b) = v {
                out.insert(k.clone(), *b);
            }
        }
    }
    out
}

/// Sync `picked` plugin IDs into `<dir>/.claude/settings.local.json`.
/// `before` are the IDs enabled in that file when the modal opened.
/// Unpicked entries from `before` are removed (leaving unrelated keys intact).
pub fn sync_project_plugins(
    dir: &Path,
    entries: &[PluginEntry],
    picked: &BTreeSet<String>,
    before: &BTreeSet<String>,
) -> Result<(usize, usize)> {
    let (file, mut root) = read_local(dir)?;
    let before_json = root.to_pretty();

    let mut enabled = match root.remove("enabledPlugins") {
        Some(JsonValue::Object(obj)) => obj,
        Some(_) => bail!("{} has a non-object enabledPlugins field", file.display()),
        None => Vec::new(),
    };
    let mut added = 0usize;
    let mut removed = 0usize;
    for id in before.difference(picked) {
        let len = enabled.len();
        enabled.retain(|(k, _)| k != id);
        if enabled.len() != len {
            removed += 1;
        }
    }
    for id in picked {
        if let Some((_, v)) = enabled.iter_mut().find(|(k, _)| k == id) {
            if *v != JsonValue::Bool(true) {
                *v = JsonValue::Bool(true);
                added += 1;
            }
        } else {
            enabled.push((id.clone(), JsonValue::Bool(true)));
            added += 1;
        }
    }
    if !enabled.is_empty() {
        enabled.sort_by(|a, b| a.0.cmp(&b.0));
        root.set("enabledPlugins", JsonValue::Object(enabled.clone()));
    }

    // Ensure extraKnownMarketplaces carries GitHub repos for enabled non-official plugins.
    let mut extra = match root.remove("extraKnownMarketplaces") {
        Some(JsonValue::Object(obj)) => obj,
        Some(other) => {
            root.set("extraKnownMarketplaces", other);
            return write_if_changed(&file, &root, &before_json, dir, added, removed);
        }
        None => Vec::new(),
    };
    let active_mps: BTreeSet<&str> = enabled
        .iter()
        .filter(|(_, v)| *v == JsonValue::Bool(true))
        .filter_map(|(id, _)| id.split_once('@').map(|(_, mp)| mp))
        .collect();
    for entry in entries {
        if !picked.contains(&entry.id) || entry.repo.is_empty() {
            continue;
        }
        let Some(mp) = entry.marketplace() else {
            continue;
        };
        if mp == "claude-plugins-official" || extra.iter().any(|(k, _)| k == mp) {
            continue;
        }
        extra.push((
            mp.to_string(),
            JsonValue::Object(vec![(
                "source".into(),
                JsonValue::Object(vec![
                    ("source".into(), JsonValue::String("github".into())),
                    ("repo".into(), JsonValue::String(entry.repo.clone())),
                ]),
            )]),
        ));
    }
    // Drop marketplaces only when nothing enabled uses them and their GitHub repo matches a removed entry.
    let removed_repos: BTreeMap<&str, &str> = entries
        .iter()
        .filter(|e| before.contains(&e.id) && !picked.contains(&e.id) && !e.repo.is_empty())
        .filter_map(|e| Some((e.marketplace()?, e.repo.as_str())))
        .collect();
    extra.retain(|(mp, info)| {
        if active_mps.contains(mp.as_str()) {
            return true;
        }
        let Some(&repo) = removed_repos.get(mp.as_str()) else {
            return true;
        };
        let is_github_match = info.get("source").is_some_and(|s| {
            s.get("source") == Some(&JsonValue::String("github".into()))
                && s.get("repo") == Some(&JsonValue::String(repo.into()))
        });
        !is_github_match
    });
    if !extra.is_empty() {
        extra.sort_by(|a, b| a.0.cmp(&b.0));
        root.set("extraKnownMarketplaces", JsonValue::Object(extra));
    }

    write_if_changed(&file, &root, &before_json, dir, added, removed)
}

fn write_if_changed(
    file: &Path,
    root: &JsonValue,
    before_json: &str,
    dir: &Path,
    added: usize,
    removed: usize,
) -> Result<(usize, usize)> {
    let next = root.to_pretty();
    if next == before_json {
        return Ok((0, 0));
    }
    atomic_write_bytes(file, next.as_bytes(), true)?;
    let _ = crate::ledger::exclude_entry_from_git(dir, ".claude/settings.local.json");
    Ok((added, removed))
}

#[cfg(test)]
#[path = "tests/plugins.rs"]
mod tests;
