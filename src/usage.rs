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
    let wins: Windows = [("5h", five), ("7d", seven)]
        .into_iter()
        .filter_map(|(t, l)| Some((t, l?)))
        .collect();
    windows_label(&wins, now_secs)
}

/// Same as `limits_label`, for any tagged windows.
pub fn windows_label(wins: &[(&str, Limit)], now_secs: u64) -> Option<String> {
    let parts: Vec<String> = wins
        .iter()
        .map(|&(tag, l)| {
            let mut s = format!("{tag} {:.0}%", l.left_pct());
            if l.left_pct() < LOW_LEFT_PCT {
                if let Some(r) = l.resets_at.and_then(|r| reset_in(r, now_secs)) {
                    s.push_str(&format!(" ({r})"));
                }
            }
            s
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

/// What a POSIX shell says on stderr once it runs, ahead of the command.
const SHELL_RAN: &str = "squad-shell-ran";

/// Run the person's own status line `command`; its output becomes the line.
/// `None` when it fails or cannot run.
pub fn run_own(command: &str, input: &str, cwd: &Path) -> Option<String> {
    let shells: &[(&str, &str)] = if cfg!(windows) {
        // Claude Code runs commands under Git Bash when it is there.
        &[("bash", "-c"), ("cmd", "/C")]
    } else {
        &[("sh", "-c")]
    };
    for (shell, flag) in shells {
        let mut cmd = Command::new(shell);
        let marked = format!("echo {SHELL_RAN} >&2; {command}");
        let command = if *flag == "-c" { &marked } else { command };
        cmd.args([flag, command])
            .current_dir(cwd)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        #[cfg(windows)]
        std::os::windows::process::CommandExt::creation_flags(&mut cmd, 0x0800_0000);
        let Ok(mut child) = cmd.spawn() else {
            continue;
        };
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(input.as_bytes());
        }
        let Ok(out) = child.wait_with_output() else {
            continue;
        };
        if out.status.success() {
            return Some(String::from_utf8_lossy(&out.stdout).into_owned());
        }
        // Try the next shell only when this one cannot run anything (WSL's
        // bash with no distro): a command that failed must not run twice.
        if String::from_utf8_lossy(&out.stderr).contains(SHELL_RAN) {
            break;
        }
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

// ---- Other agents' plan limits (Codex, Copilot, Muse, agy) ----
// None of them has a status line hook, so the manager reads what each one
// leaves on disk (Codex, Copilot) or asks it (Muse, agy), every few minutes.

/// Tagged plan windows: `5h`, `7d`, `mo`.
pub type Windows = Vec<(&'static str, Limit)>;

/// Agents that report plan limits besides Claude: program stem, bar title.
pub const OTHER_AGENTS: [(&str, &str); 5] = [
    ("codex", "Codex"),
    ("copilot", "Copilot"),
    ("muse", "Muse"),
    ("agy", "agy"),
    ("gemini", "Gemini"),
];

fn win_tag(mins: f64) -> &'static str {
    if mins < 1440.0 {
        "5h"
    } else if mins <= 10080.0 {
        "7d"
    } else {
        "mo"
    }
}

fn home() -> Option<PathBuf> {
    crate::config::home_dir_string().map(PathBuf::from)
}

/// The last `n` bytes of a file, as text (the first line may be cut).
fn tail(path: &Path, n: u64) -> Option<String> {
    use std::io::{Read, Seek, SeekFrom};
    let mut f = fs::File::open(path).ok()?;
    let len = f.metadata().ok()?.len();
    f.seek(SeekFrom::Start(len.saturating_sub(n))).ok()?;
    let mut buf = Vec::new();
    f.read_to_end(&mut buf).ok()?;
    Some(String::from_utf8_lossy(&buf).into_owned())
}

/// One Codex rollout line: `payload.rate_limits.{primary,secondary}`.
pub fn parse_codex_line(line: &str) -> Option<Windows> {
    if !line.contains("\"rate_limits\"") {
        return None;
    }
    let v = crate::json::parse(line).ok()?;
    let rl = path(&v, &["payload", "rate_limits"])?;
    let wins: Windows = ["primary", "secondary"]
        .iter()
        .filter_map(|k| {
            let w = rl.get(k)?;
            Some((
                win_tag(num(w.get("window_minutes")).unwrap_or(300.0)),
                Limit {
                    used_pct: num(w.get("used_percent"))?.clamp(0.0, 100.0),
                    resets_at: num(w.get("resets_at"))
                        .filter(|x| *x >= 0.0)
                        .map(|x| x as u64),
                },
            ))
        })
        .collect();
    (!wins.is_empty()).then_some(wins)
}

/// Newest limits Codex logged: `$CODEX_HOME/sessions/YYYY/MM/DD/*.jsonl`.
pub fn codex_limits() -> Option<Windows> {
    let root = std::env::var_os("CODEX_HOME")
        .map(PathBuf::from)
        .or_else(|| home().map(|h| h.join(".codex")))?
        .join("sessions");
    // Newest day folders first; within a day, newest file first.
    let sorted_dirs = |p: &Path| -> Vec<PathBuf> {
        let mut v: Vec<PathBuf> = fs::read_dir(p)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.is_dir())
            .collect();
        v.sort();
        v.reverse();
        v
    };
    let mut checked = 0;
    for y in sorted_dirs(&root) {
        for m in sorted_dirs(&y) {
            for d in sorted_dirs(&m) {
                let mut files: Vec<(std::time::SystemTime, PathBuf)> = fs::read_dir(&d)
                    .into_iter()
                    .flatten()
                    .flatten()
                    .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
                    .filter(|(_, p)| p.extension().is_some_and(|x| x == "jsonl"))
                    .collect();
                files.sort();
                for (_, f) in files.into_iter().rev() {
                    // ponytail: last 256 KiB only; token_count events come every turn.
                    if let Some(w) = tail(&f, 256 * 1024)
                        .and_then(|t| t.lines().rev().find_map(parse_codex_line))
                    {
                        return Some(w);
                    }
                    checked += 1;
                    if checked >= 20 {
                        return None;
                    }
                }
            }
        }
    }
    None
}

/// Days since 1970-01-01 for a civil date (Howard Hinnant's days_from_civil).
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// `2027-01-01` or `2027-01-01T13:45:45Z` -> UNIX seconds, read as UTC.
fn date_secs(s: &str) -> Option<u64> {
    let mut it = s.get(..10)?.split('-').map(|p| p.parse::<i64>().ok());
    let (y, m, d) = (it.next()??, it.next()??, it.next()??);
    // ponytail: the offset is ignored; every source here writes UTC (`Z`).
    let tod = s
        .get(11..19)
        .and_then(|t| {
            let mut p = t.split(':').map(|x| x.parse::<i64>().ok());
            Some(p.next()?? * 3600 + p.next()?? * 60 + p.next()??)
        })
        .unwrap_or(0);
    u64::try_from(days_from_civil(y, m, d) * 86_400 + tod).ok()
}

/// Copilot CLI's user cache: premium requests left this month. The cache
/// holds one entry per account; the newest reset date, then snapshot, wins.
pub fn parse_copilot_cache(text: &str) -> Option<Windows> {
    let body: String = text
        .lines()
        .filter(|l| !l.trim_start().starts_with("//"))
        .collect::<Vec<_>>()
        .join("\n");
    let v = crate::json::parse(&body).ok()?;
    let str_at = |v: &JsonValue, k: &str| match v.get(k) {
        Some(JsonValue::String(s)) => s.clone(),
        _ => String::new(),
    };
    v.get("copilotUserCache")?
        .as_object()?
        .iter()
        .filter_map(|(_, e)| {
            let r = e.get("response")?;
            let p = path(r, &["quota_snapshots", "premium_interactions"])?;
            if matches!(p.get("unlimited"), Some(JsonValue::Bool(true)))
                || num(p.get("entitlement")).unwrap_or(0.0) <= 0.0
            {
                return None;
            }
            let reset = str_at(r, "quota_reset_date_utc");
            let lim = Limit {
                used_pct: (100.0 - num(p.get("percent_remaining"))?).clamp(0.0, 100.0),
                resets_at: date_secs(&reset),
            };
            Some(((reset, str_at(p, "timestamp_utc")), lim))
        })
        .max_by(|a, b| a.0.cmp(&b.0))
        .map(|(_, l)| vec![("mo", l)])
}

pub fn copilot_limits() -> Option<Windows> {
    let mut dirs: Vec<PathBuf> = std::env::var_os("LOCALAPPDATA")
        .map(|d| PathBuf::from(d).join("copilot"))
        .into_iter()
        .collect();
    dirs.extend(home().map(|h| h.join(".cache").join("copilot")));
    dirs.iter().find_map(|d| {
        parse_copilot_cache(&fs::read_to_string(d.join("copilot-user-cache.json")).ok()?)
    })
}

/// `muse usage --json`: `allowance.window` (the 5-hour-class block) and
/// `allowance.weekly`, reset times in epoch milliseconds.
pub fn parse_muse_usage(text: &str) -> Option<Windows> {
    // The launcher may print an update notice first: take the JSON line.
    let line = text.lines().find(|l| l.trim_start().starts_with('{'))?;
    let v = crate::json::parse(line.trim()).ok()?;
    let a = v.get("allowance")?;
    let lim = |w: &JsonValue| {
        Some(Limit {
            used_pct: num(w.get("usedPercent"))?.clamp(0.0, 100.0),
            resets_at: num(w.get("resetsAtMs"))
                .filter(|x| *x >= 0.0)
                .map(|x| (x / 1000.0) as u64),
        })
    };
    let mut wins = Windows::new();
    if let Some(w) = a.get("window") {
        let tag = win_tag(num(w.get("windowDurationMins")).unwrap_or(300.0));
        wins.extend(lim(w).map(|l| (tag, l)));
    }
    if let Some(w) = a.get("weekly") {
        wins.extend(lim(w).map(|l| ("7d", l)));
    }
    (!wins.is_empty()).then_some(wins)
}

pub fn muse_limits() -> Option<Windows> {
    let mut cmd = if cfg!(windows) {
        let mut c = Command::new("cmd");
        c.args(["/C", "muse"]);
        c
    } else {
        Command::new("muse")
    };
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let out = cmd
        .args(["usage", "--json"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    parse_muse_usage(&String::from_utf8_lossy(&out.stdout))
}

/// `agy -p /usage`: one tab-separated row per model group and window,
/// `Gemini Models\tWeekly Limit Remaining\t80%\t2026-12-08T13:45:45Z`.
/// Each group has its own quota: this reads the rows of one, picked by `model`
/// (see `agy_key`). A group that never ran reports a 1970 reset, which is
/// dropped.
pub fn parse_agy_usage(text: &str, model: &str, now_secs: u64) -> Option<Windows> {
    let third = agy_key(model) == AGY_THIRD;
    let mut wins = Windows::new();
    for line in text.lines() {
        let cols: Vec<&str> = line.split('\t').map(str::trim).collect();
        let [group, label, pct, reset] = cols[..] else {
            continue;
        };
        if (agy_key(group) == AGY_THIRD) != third {
            continue;
        }
        let tag = if label.contains("Five Hour") {
            "5h"
        } else if label.contains("Weekly") {
            "7d"
        } else {
            continue;
        };
        let Some(left) = pct.trim_end_matches('%').parse::<f64>().ok() else {
            continue;
        };
        let l = Limit {
            used_pct: (100.0 - left).clamp(0.0, 100.0),
            resets_at: date_secs(reset),
        };
        if live(Some(l), now_secs).is_none() {
            continue;
        }
        wins.push((tag, l));
    }
    wins.sort_by_key(|(t, _)| *t);
    (!wins.is_empty()).then_some(wins)
}

/// The Gemini group's windows and the Claude/GPT group's.
pub fn agy_limits() -> (Option<Windows>, Option<Windows>) {
    let mut cmd = Command::new("agy");
    cmd.args(["-p", "/usage", "--print-timeout", "60s"])
        .stdin(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let Ok(out) = cmd.output() else {
        return (None, None);
    };
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let text = String::from_utf8_lossy(&out.stdout);
    (
        parse_agy_usage(&text, "Gemini", now),
        parse_agy_usage(&text, "Claude", now),
    )
}

/// Where each of agy's two quotas is kept among the other agents' limits.
pub const AGY_GEMINI: &str = "agy";
pub const AGY_THIRD: &str = "agy-claude";

/// The quota a model (or a `/usage` group name) draws from.
pub fn agy_key(model: &str) -> &'static str {
    let m = model.to_ascii_lowercase();
    if m.contains("claude") || m.contains("gpt") {
        AGY_THIRD
    } else {
        AGY_GEMINI
    }
}

/// The model picked in agy (`/model` saves it here).
pub fn agy_model() -> Option<String> {
    let file = home()?.join(".gemini/antigravity-cli/settings.json");
    let v = crate::json::parse(&std::fs::read_to_string(file).ok()?).ok()?;
    match v.get("model") {
        Some(JsonValue::String(m)) => Some(m.clone()),
        _ => None,
    }
}

/// Limits for one of `OTHER_AGENTS`.
pub fn other_limits(agent: &str) -> Option<Windows> {
    match agent {
        "codex" => codex_limits(),
        "copilot" => copilot_limits(),
        "muse" => muse_limits(),
        _ => None,
    }
}
