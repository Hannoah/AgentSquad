//! Claude Code usage: context window, session cost and subscription limits.
//!
//! Claude Code hands its status line command a JSON snapshot after every
//! reply (`context_window`, `cost`, and for Pro/Max subscribers
//! `rate_limits`). squad installs `squad hook statusline` as that command
//! (see `ledger::install_claude_settings`): it saves the snapshot next to the
//! session's hook state file, where the manager reads it, and prints a status
//! line: the person's own status line command when they have one, otherwise
//! a short summary.

use crate::json::JsonValue;
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

/// One subscription window (5-hour or 7-day): percent used, when it resets.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Limit {
    pub used_pct: f64,
    /// UNIX seconds.
    pub resets_at: Option<u64>,
}

impl Limit {
    pub fn left_pct(&self) -> f64 {
        (100.0 - self.used_pct).clamp(0.0, 100.0)
    }
}

/// What one status line snapshot says.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AgentUsage {
    pub model: Option<String>,
    /// Percent of the context window in use.
    pub ctx_used_pct: Option<f64>,
    /// Tokens the context holds now, and the window size.
    pub ctx_tokens: Option<u64>,
    pub ctx_size: Option<u64>,
    /// Session cost in USD (Claude Code's list price estimate).
    pub cost_usd: Option<f64>,
    pub five_hour: Option<Limit>,
    pub seven_day: Option<Limit>,
}

impl AgentUsage {
    pub fn ctx_left_pct(&self) -> Option<f64> {
        self.ctx_used_pct.map(|u| (100.0 - u).clamp(0.0, 100.0))
    }
    pub fn has_limits(&self) -> bool {
        self.five_hour.is_some() || self.seven_day.is_some()
    }
}

fn num(v: Option<&JsonValue>) -> Option<f64> {
    match v? {
        JsonValue::Number(n) => n.parse().ok().filter(|x: &f64| x.is_finite()),
        _ => None,
    }
}

fn path<'a>(v: &'a JsonValue, keys: &[&str]) -> Option<&'a JsonValue> {
    keys.iter().try_fold(v, |at, k| at.get(k))
}

fn limit(v: &JsonValue, key: &str) -> Option<Limit> {
    let w = path(v, &["rate_limits", key])?;
    Some(Limit {
        used_pct: num(w.get("used_percentage"))?.clamp(0.0, 100.0),
        resets_at: num(w.get("resets_at"))
            .filter(|x| *x >= 0.0)
            .map(|x| x as u64),
    })
}

/// Read a status line snapshot. `None` when the text is not a JSON object.
pub fn parse(text: &str) -> Option<AgentUsage> {
    let v = crate::json::parse(text).ok()?;
    v.as_object()?;
    let ctx = v.get("context_window");
    let ctx_size = ctx
        .and_then(|c| num(c.get("context_window_size")))
        .filter(|x| *x > 0.0)
        .map(|x| x as u64);
    let ctx_tokens = ctx.and_then(|c| c.get("current_usage")).and_then(|u| {
        let parts = [
            "input_tokens",
            "cache_creation_input_tokens",
            "cache_read_input_tokens",
        ];
        let vals: Vec<f64> = parts.iter().filter_map(|k| num(u.get(k))).collect();
        (!vals.is_empty()).then(|| vals.iter().sum::<f64>() as u64)
    });
    // Claude Code's own figure first; fall back to the token count.
    let ctx_used_pct = ctx
        .and_then(|c| num(c.get("used_percentage")))
        .or_else(|| Some(ctx_tokens? as f64 * 100.0 / ctx_size? as f64))
        .map(|x| x.clamp(0.0, 100.0));
    let model = match path(&v, &["model", "display_name"]).or(path(&v, &["model", "id"])) {
        Some(JsonValue::String(s)) if !s.trim().is_empty() => Some(s.trim().to_string()),
        _ => None,
    };
    Some(AgentUsage {
        model,
        ctx_used_pct,
        ctx_tokens,
        ctx_size,
        cost_usd: num(path(&v, &["cost", "total_cost_usd"])).filter(|x| *x >= 0.0),
        five_hour: limit(&v, "five_hour"),
        seven_day: limit(&v, "seven_day"),
    })
}

/// Where a session's snapshots go: next to its hook state file.
pub fn snapshot_path(state_file: &Path) -> PathBuf {
    let mut s = state_file.as_os_str().to_owned();
    s.push(".status.json");
    PathBuf::from(s)
}

/// Drop a window whose reset time has passed: its percentage is stale.
pub fn live(l: Option<Limit>, now_secs: u64) -> Option<Limit> {
    l.filter(|l| l.resets_at.is_none_or(|r| r > now_secs))
}

/// `1.2k`, `85k`, `1.0M` for token counts.
pub fn tokens_label(n: u64) -> String {
    match n {
        0..=999 => n.to_string(),
        1_000..=9_999 => format!("{:.1}k", n as f64 / 1e3),
        10_000..=999_999 => format!("{}k", n / 1_000),
        _ => format!("{:.1}M", n as f64 / 1e6),
    }
}

pub fn cost_label(usd: f64) -> String {
    if usd < 10.0 {
        format!("${usd:.2}")
    } else {
        format!("${usd:.0}")
    }
}

/// When a window resets, from now: `47m`, `3h12m`, `2d4h`.
pub fn reset_in(resets_at: u64, now_secs: u64) -> Option<String> {
    let left = resets_at.checked_sub(now_secs)?;
    let (d, h, m) = (left / 86_400, left % 86_400 / 3600, left % 3600 / 60);
    Some(if d > 0 {
        format!("{d}d{h}h")
    } else if h > 0 {
        format!("{h}h{m:02}m")
    } else {
        format!("{}m", m.max(1))
    })
}

/// The account's limits for the status bar: `5h 77% · 7d 59% left`. A
/// window running low also says when it resets: `5h 12% (1h05m)`.
pub fn limits_label(five: Option<Limit>, seven: Option<Limit>, now_secs: u64) -> Option<String> {
    let parts: Vec<String> = [("5h", five), ("7d", seven)]
        .into_iter()
        .filter_map(|(tag, l)| {
            let l = l?;
            let mut s = format!("{tag} {:.0}%", l.left_pct());
            if l.left_pct() < LOW_LEFT_PCT {
                if let Some(r) = l.resets_at.and_then(|r| reset_in(r, now_secs)) {
                    s.push_str(&format!(" ({r})"));
                }
            }
            Some(s)
        })
        .collect();
    (!parts.is_empty()).then(|| format!("{} left", parts.join(" · ")))
}

/// Below this many percent left, a window or the context reads as low.
pub const LOW_LEFT_PCT: f64 = 30.0;
/// Below this, it is nearly gone.
pub const CRITICAL_LEFT_PCT: f64 = 10.0;

/// The tightest window's remaining percent, for coloring.
pub fn tightest_left(five: Option<Limit>, seven: Option<Limit>) -> Option<f64> {
    [five, seven]
        .into_iter()
        .flatten()
        .map(|l| l.left_pct())
        .reduce(f64::min)
}

/// The pane title note for one agent: `ctx 62% left (76k/200k) · $1.24`.
pub fn pane_note(u: &AgentUsage) -> Option<String> {
    let mut parts = Vec::new();
    if let Some(left) = u.ctx_left_pct() {
        let mut s = format!("ctx {left:.0}% left");
        if let (Some(t), Some(z)) = (u.ctx_tokens, u.ctx_size) {
            s.push_str(&format!(" ({}/{})", tokens_label(t), tokens_label(z)));
        }
        parts.push(s);
    }
    if let Some(c) = u.cost_usd {
        parts.push(cost_label(c));
    }
    (!parts.is_empty()).then(|| parts.join(" · "))
}

/// The sidebar's short form: `ctx 62%`.
pub fn sidebar_note(u: &AgentUsage) -> Option<String> {
    u.ctx_left_pct().map(|l| format!("ctx {l:.0}%"))
}

/// The line printed into Claude Code when the person has no status line.
pub fn default_line(u: &AgentUsage, now_secs: u64) -> String {
    let mut parts = Vec::new();
    if let Some(m) = &u.model {
        parts.push(m.clone());
    }
    if let Some(left) = u.ctx_left_pct() {
        parts.push(format!("ctx {left:.0}% left"));
    }
    if let Some(c) = u.cost_usd {
        parts.push(cost_label(c));
    }
    for (tag, l) in [("5h", u.five_hour), ("7d", u.seven_day)] {
        if let Some(l) = live(l, now_secs) {
            let mut s = format!("{tag} {:.0}% left", l.left_pct());
            if let Some(r) = l.resets_at.and_then(|r| reset_in(r, now_secs)) {
                s.push_str(&format!(" (resets {r})"));
            }
            parts.push(s);
        }
    }
    parts.join(" · ")
}

/// Is this `statusLine` setting the one squad installs?
pub fn is_squad_status_line(v: &JsonValue) -> bool {
    match v.get("command") {
        Some(JsonValue::String(c)) => {
            let c = c.trim_end();
            c.ends_with("hook statusline") && c.to_ascii_lowercase().contains("squad")
        }
        _ => false,
    }
}

/// The person's own status line command, from the settings squad's local
/// one overrides: the project's shared settings, then the user's.
pub fn own_status_command(cwd: &Path) -> Option<String> {
    let user_dir = std::env::var_os("CLAUDE_CONFIG_DIR")
        .map(PathBuf::from)
        .or_else(|| crate::config::home_dir_string().map(|h| PathBuf::from(h).join(".claude")));
    let mut files = vec![cwd.join(".claude").join("settings.json")];
    files.extend(user_dir.map(|d| d.join("settings.json")));
    files.iter().find_map(|f| {
        let v = crate::json::parse(&fs::read_to_string(f).ok()?).ok()?;
        let sl = v.get("statusLine")?;
        if is_squad_status_line(sl) {
            return None;
        }
        match sl.get("command") {
            Some(JsonValue::String(c)) if !c.trim().is_empty() => Some(c.clone()),
            _ => None,
        }
    })
}

/// Run the person's status line command with the same input; its output
/// becomes the line. `None` when it cannot run.
pub fn run_own(command: &str, input: &str, cwd: &Path) -> Option<String> {
    let shells: &[(&str, &str)] = if cfg!(windows) {
        // Claude Code runs commands under Git Bash when it is there.
        &[("bash", "-c"), ("cmd", "/C")]
    } else {
        &[("sh", "-c")]
    };
    for (shell, flag) in shells {
        let Ok(mut child) = Command::new(shell)
            .args([flag, command])
            .current_dir(cwd)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
        else {
            continue;
        };
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(input.as_bytes());
        }
        let out = child.wait_with_output().ok()?;
        return Some(String::from_utf8_lossy(&out.stdout).into_owned());
    }
    None
}

/// `squad hook statusline`: save the snapshot for the manager (inside a squad
/// session), then return what Claude Code shows as its status line.
pub fn status_line_hook(input: &str, cwd: &Path, now_secs: u64) -> String {
    if let Some(state) = std::env::var_os(crate::ledger::STATE_ENV).filter(|v| !v.is_empty()) {
        let file = snapshot_path(Path::new(&state));
        // Write then rename, so the manager never reads half a snapshot.
        let tmp = {
            let mut s = file.as_os_str().to_owned();
            s.push(".tmp");
            PathBuf::from(s)
        };
        if fs::write(&tmp, input).is_ok() && fs::rename(&tmp, &file).is_err() {
            let _ = fs::remove_file(&tmp);
        }
    }
    if let Some(out) = own_status_command(cwd).and_then(|c| run_own(&c, input, cwd)) {
        return out;
    }
    parse(input)
        .map(|u| default_line(&u, now_secs))
        .unwrap_or_default()
}
