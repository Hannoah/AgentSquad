//! Saved prompts: one Markdown file each in `prompts/` next to the config,
//! with every earlier version kept under `.history/`.

use crate::config::{atomic_write_bytes, config_path};
use crate::json::{self, JsonValue};
use anyhow::{anyhow, bail, Context, Result};
use std::{
    collections::BTreeMap,
    env, fs,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

/// Versions kept per prompt.
const HISTORY_CAP: usize = 30;

#[derive(Clone, Default, Debug, PartialEq, Eq)]
pub struct Prompt {
    pub id: String,
    pub title: String,
    pub tags: Vec<String>,
    pub body: String,
}

pub fn dir() -> Result<PathBuf> {
    if let Some(p) = env::var_os("AGENTSQUAD_PROMPTS").filter(|s| !s.is_empty()) {
        return Ok(p.into());
    }
    Ok(config_path()?.with_file_name("prompts"))
}

/// Ids are file names, and ASCII so Mac and Windows agree on them.
pub fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 80
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

fn nanos() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos())
}

pub fn new_id() -> String {
    format!("p{:x}", nanos())
}

/// Read a prompt file. A missing or broken header loses nothing: the whole
/// text becomes the body.
pub fn parse(id: &str, text: &str) -> Prompt {
    let text = text.trim_start_matches('\u{feff}').replace("\r\n", "\n");
    let header = text
        .strip_prefix("---\n")
        .and_then(|rest| rest.split_once("\n---\n"))
        .filter(|(head, _)| head.lines().any(|l| l.starts_with("title:")));
    let (mut title, mut tags, body) = (String::new(), Vec::new(), header.map_or(&*text, |h| h.1));
    for line in header.map_or("", |h| h.0).lines() {
        if let Some(v) = line.strip_prefix("title:") {
            title = v.trim().to_string();
        } else if let Some(v) = line.strip_prefix("tags:") {
            tags = split_tags(v);
        }
    }
    let body = body.trim_matches('\n').to_string();
    if title.is_empty() {
        title = body
            .lines()
            .map(|l| l.trim_start_matches('#').trim())
            .find(|l| !l.is_empty())
            .unwrap_or("untitled")
            .chars()
            .take(60)
            .collect();
    }
    Prompt {
        id: id.to_string(),
        title,
        tags,
        body,
    }
}

fn split_tags(v: &str) -> Vec<String> {
    v.split(',')
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .map(String::from)
        .collect()
}

pub fn render(p: &Prompt) -> String {
    let tags = p
        .tags
        .iter()
        .map(|t| t.replace(['\r', '\n'], " "))
        .collect::<Vec<_>>()
        .join(", ");
    format!(
        "---\ntitle: {}\ntags: {}\n---\n{}\n",
        p.title.replace(['\r', '\n'], " "),
        tags,
        p.body.trim_matches('\n')
    )
}

fn file(dir: &Path, id: &str) -> PathBuf {
    dir.join(format!("{id}.md"))
}

/// Every prompt, by title.
pub fn load_all(dir: &Path) -> Result<Vec<Prompt>> {
    let mut out = Vec::new();
    let entries = match fs::read_dir(dir) {
        Ok(e) => e,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(out),
        Err(e) => return Err(e).with_context(|| format!("Cannot read {}", dir.display())),
    };
    for e in entries.flatten() {
        let Ok(name) = e.file_name().into_string() else {
            continue;
        };
        let Some(id) = name.strip_suffix(".md").filter(|id| valid_id(id)) else {
            continue;
        };
        if let Ok(text) = fs::read_to_string(e.path()) {
            out.push(parse(id, &text));
        }
    }
    out.sort_by_cached_key(|p| (p.title.to_lowercase(), p.id.clone()));
    Ok(out)
}

pub fn load(dir: &Path, id: &str) -> Option<Prompt> {
    if !valid_id(id) {
        return None;
    }
    fs::read_to_string(file(dir, id))
        .ok()
        .map(|t| parse(id, &t))
}

fn history_dir(dir: &Path, id: &str) -> PathBuf {
    dir.join(".history").join(id)
}

fn archive(dir: &Path, id: &str, stamp: u128, text: &str) -> Result<()> {
    let folder = history_dir(dir, id);
    // Zero-padded so names sort by time.
    atomic_write_bytes(
        &folder.join(format!("{stamp:032}.md")),
        text.as_bytes(),
        true,
    )?;
    let mut all = versions(&folder);
    all.sort();
    for old in all.iter().take(all.len().saturating_sub(HISTORY_CAP)) {
        let _ = fs::remove_file(folder.join(format!("{old:032}.md")));
    }
    Ok(())
}

fn versions(folder: &Path) -> Vec<u128> {
    fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| e.file_name().to_str()?.strip_suffix(".md")?.parse().ok())
        .collect()
}

/// The one way a prompt is written (edit, restore, import, sync): what was
/// there before goes to history. Returns false when nothing changed.
pub fn save(dir: &Path, p: &Prompt) -> Result<bool> {
    if !valid_id(&p.id) {
        bail!("Not a prompt id: {}", p.id);
    }
    let path = file(dir, &p.id);
    let text = render(p);
    if let Ok(old) = fs::read_to_string(&path) {
        if parse(&p.id, &old) == parse(&p.id, &text) {
            return Ok(false);
        }
        archive(dir, &p.id, nanos(), &old)?;
    }
    atomic_write_bytes(&path, text.as_bytes(), true)?;
    let _ = fs::remove_file(dir.join(".trash").join(format!("{}.md", p.id)));
    Ok(true)
}

/// Delete into `.trash/`, so it can be brought back and a sync can tell a
/// deletion from a lost folder.
pub fn delete(dir: &Path, id: &str) -> Result<()> {
    if !valid_id(id) {
        bail!("Not a prompt id: {id}");
    }
    let trash = dir.join(".trash");
    fs::create_dir_all(&trash)?;
    let to = trash.join(format!("{id}.md"));
    let _ = fs::remove_file(&to);
    fs::rename(file(dir, id), to).with_context(|| format!("Cannot delete prompt {id}"))
}

pub fn deleted(dir: &Path, id: &str) -> bool {
    valid_id(id) && dir.join(".trash").join(format!("{id}.md")).exists()
}

/// Earlier versions, newest first, with the time each was replaced.
pub fn history(dir: &Path, id: &str) -> Vec<(u64, Prompt)> {
    if !valid_id(id) {
        return Vec::new();
    }
    let folder = history_dir(dir, id);
    let mut all = versions(&folder);
    all.sort_unstable_by(|a, b| b.cmp(a));
    all.into_iter()
        .filter_map(|n| {
            let text = fs::read_to_string(folder.join(format!("{n:032}.md"))).ok()?;
            Some(((n / 1_000_000_000) as u64, parse(id, &text)))
        })
        .collect()
}

/// Same names as prompt-vault: letters, digits, `_ . -` and Korean.
fn is_name_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-' | 'ㄱ'..='ㆎ' | '가'..='힣')
}

/// `body` cut into plain text and `{name}` variables, in order. `{{name}}` is
/// the text `{name}`; `${{name}}` (CI expressions) is left as written.
fn pieces(body: &str) -> Vec<(&str, Option<&str>)> {
    let mut out = Vec::new();
    let (mut start, mut from) = (0, 0);
    while let Some(open) = body[from..].find('{').map(|i| from + i) {
        let name_at = open + 1;
        let len: usize = body[name_at..]
            .chars()
            .take_while(|&c| is_name_char(c))
            .map(char::len_utf8)
            .sum();
        let inner = body[name_at..].strip_prefix('{').map_or(0, |rest| {
            rest.chars()
                .take_while(|&c| is_name_char(c))
                .map(char::len_utf8)
                .sum()
        });
        if inner > 0 && body[name_at + 1 + inner..].starts_with("}}") {
            let end = name_at + inner + 3;
            if !body[..open].ends_with('$') {
                out.push((&body[start..open], None));
                out.push((&body[name_at..end - 1], None));
                start = end;
            }
            from = end;
        } else if len > 0 && body[name_at + len..].starts_with('}') {
            out.push((&body[start..open], Some(&body[name_at..name_at + len])));
            start = name_at + len + 1;
            from = start;
        } else {
            from = name_at;
        }
    }
    out.push((&body[start..], None));
    out
}

pub fn variables(body: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for name in pieces(body).into_iter().filter_map(|p| p.1) {
        if !out.iter().any(|n| n == name) {
            out.push(name.to_string());
        }
    }
    out
}

/// Put the values in, in one pass; a variable left blank stays as written.
pub fn fill(body: &str, values: &BTreeMap<String, String>) -> String {
    let mut out = String::new();
    for (text, name) in pieces(body) {
        out.push_str(text);
        if let Some(name) = name {
            match values.get(name).filter(|v| !v.is_empty()) {
                Some(v) => out.push_str(v),
                None => out.push_str(&format!("{{{name}}}")),
            }
        }
    }
    out
}

fn str_of<'a>(v: &'a JsonValue, key: &str) -> &'a str {
    match v.get(key) {
        Some(JsonValue::String(s)) => s,
        _ => "",
    }
}

fn from_vault_entry(id: &str, v: &JsonValue) -> Prompt {
    let mut tags = match v.get("tags") {
        Some(JsonValue::Array(a)) => a
            .iter()
            .filter_map(|t| match t {
                JsonValue::String(s) => Some(s.replace(',', " ")),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    };
    let category = str_of(v, "category").replace(',', " ");
    if !category.is_empty() && !tags.contains(&category) {
        tags.insert(0, category);
    }
    parse(
        id,
        &render(&Prompt {
            id: id.to_string(),
            title: str_of(v, "title").to_string(),
            tags,
            body: str_of(v, "body").replace("\r\n", "\n"),
        }),
    )
}

/// Import a prompt-vault JSON export. Categories become tags and its history
/// comes along; running it again adds nothing. Returns `(added, updated)`.
pub fn import(dir: &Path, text: &str) -> Result<(usize, usize)> {
    let root = json::parse(text).map_err(|e| anyhow!("Not a JSON export: {e}"))?;
    let Some(JsonValue::Array(list)) = root.get("prompts") else {
        bail!("No \"prompts\" list in that file");
    };
    let (mut added, mut updated) = (0, 0);
    for entry in list {
        let source = str_of(entry, "id");
        let clean: String = source
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
            .take(70)
            .collect();
        if clean.is_empty() {
            continue;
        }
        let id = format!("pv-{clean}");
        let existed = file(dir, &id).exists();
        if deleted(dir, &id) {
            continue;
        }
        if !existed {
            if let Some(JsonValue::Array(old)) = entry.get("history") {
                // Newest first there; older ones get older stamps.
                for (i, v) in old.iter().take(HISTORY_CAP).enumerate() {
                    let stamp = nanos().saturating_sub((i as u128 + 1) * 1_000_000_000);
                    archive(dir, &id, stamp, &render(&from_vault_entry(&id, v)))?;
                }
            }
        }
        if save(dir, &from_vault_entry(&id, entry))? {
            if existed {
                updated += 1;
            } else {
                added += 1;
            }
        }
    }
    Ok((added, updated))
}

/// A line diff from `old` to `new`: `' '` kept, `'-'` removed, `'+'` added.
pub fn diff(old: &str, new: &str) -> Vec<(char, String)> {
    let (a, b): (Vec<&str>, Vec<&str>) = (old.lines().collect(), new.lines().collect());
    // Longest common subsequence; very long prompts are shown as replaced.
    if a.len().saturating_mul(b.len()) > 4_000_000 {
        return a
            .iter()
            .map(|l| ('-', (*l).to_string()))
            .chain(b.iter().map(|l| ('+', (*l).to_string())))
            .collect();
    }
    let mut lcs = vec![vec![0u32; b.len() + 1]; a.len() + 1];
    for i in (0..a.len()).rev() {
        for j in (0..b.len()).rev() {
            lcs[i][j] = if a[i] == b[j] {
                lcs[i + 1][j + 1] + 1
            } else {
                lcs[i + 1][j].max(lcs[i][j + 1])
            };
        }
    }
    let (mut i, mut j, mut out) = (0, 0, Vec::new());
    while i < a.len() || j < b.len() {
        if i < a.len() && j < b.len() && a[i] == b[j] {
            out.push((' ', a[i].to_string()));
            i += 1;
            j += 1;
        } else if i < a.len() && (j == b.len() || lcs[i + 1][j] >= lcs[i][j + 1]) {
            out.push(('-', a[i].to_string()));
            i += 1;
        } else {
            out.push(('+', b[j].to_string()));
            j += 1;
        }
    }
    out
}

#[cfg(test)]
#[path = "tests/prompts.rs"]
mod tests;
