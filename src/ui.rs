use crate::config::{
    display_order, fit, is_bare_shell, rank_prefix, sanitize_chrome_line, Kind, Project,
};
use crate::session::Session;
use crate::sys::Usage;
use ratatui::{
    style::{Color, Style},
    text::{Line, Span},
};

pub fn confirm_stop_prompt(name: &str) -> String {
    format!("Stop session '{name}'?")
}

pub fn pane_status_text(status: &str, uptime_secs: Option<u64>, tick: u64) -> String {
    let mut text = format!("{} {status}", status_glyph(status, tick));
    if status == "Running" {
        if let Some(secs) = uptime_secs {
            text.push(' ');
            text.push_str(&uptime_label(secs));
        }
    }
    text
}

pub const SPINNER: [char; 10] = ['⠋', '⠙', '⠹', '⠸', '⠼', '⠴', '⠦', '⠧', '⠇', '⠏'];
pub fn spinner_frame(tick: u64) -> char {
    SPINNER[(tick as usize) % SPINNER.len()]
}
/// Terminal window title: which project the manager has selected, so the
/// window reads as "squad - my-app" in the taskbar and tab strip.
/// `(2) squad - my-app`: the number is how many agents want you (waiting for
/// input, or finished and not yet opened), visible on a tab or the taskbar.
pub fn window_title(selected: Option<&str>, attention: usize) -> String {
    let count = if attention > 0 {
        format!("({attention}) ")
    } else {
        String::new()
    };
    match selected {
        // Project names come from folder names and user input: strip control
        // characters so a crafted name cannot inject an OSC sequence into
        // the outer terminal's title.
        Some(name) => format!("{count}squad - {}", sanitize_chrome_line(name)),
        None => format!("{count}squad"),
    }
}
pub fn status_glyph(status: &str, tick: u64) -> char {
    if status == "Running" {
        spinner_frame(tick)
    } else if needs_attention(status) {
        '✖'
    } else {
        '○'
    }
}
/// "idle 5m" for an agent that finished (or never started) and has been
/// quiet for a minute or more, so forgotten sessions stand out.
pub fn idle_note(phase: crate::session::AgentPhase, quiet_secs: Option<u64>) -> Option<String> {
    use crate::session::AgentPhase::{Done, Idle};
    let secs = quiet_secs.filter(|&s| s >= 60)?;
    matches!(phase, Done | Idle).then(|| format!("idle {}", uptime_label(secs)))
}
/// Short uptime label: "7s", "12m", "1h5m", "2d3h".
pub fn uptime_label(secs: u64) -> String {
    if secs < 60 {
        format!("{secs}s")
    } else if secs < 3600 {
        format!("{}m", secs / 60)
    } else if secs < 86400 {
        let h = secs / 3600;
        let m = (secs % 3600) / 60;
        if m == 0 {
            format!("{h}h")
        } else {
            format!("{h}h{m}m")
        }
    } else {
        let d = secs / 86400;
        let h = (secs % 86400) / 3600;
        if h == 0 {
            format!("{d}d")
        } else {
            format!("{d}d{h}h")
        }
    }
}
pub fn status_style(status: &str) -> Style {
    if status == "Running" {
        Style::default().fg(Color::Green)
    } else if status.starts_with("Exited") {
        // Clean exits fade away; crashes glow red.
        if status.ends_with("(0)") {
            Style::default().fg(Color::DarkGray)
        } else {
            Style::default().fg(Color::Red)
        }
    } else if status.starts_with("Error") {
        Style::default().fg(Color::Red)
    } else {
        Style::default().fg(Color::DarkGray)
    }
}
/// Session usage for the terminal pane corner: labeled so first-time
/// readers know which number is which ("CPU 12% · 340M"). The sidebar
/// keeps the compact `usage_label` form where columns are tight.
pub fn pane_usage_note(u: Usage) -> String {
    format!("CPU {:.0}% · {}", u.cpu, crate::sys::mem_label(u.mem))
}
/// The in-terminal project switch chord, named as the platform's keyboard does.
const SWITCH_KEY: &str = if cfg!(target_os = "macos") {
    "Opt+1-9"
} else {
    "Alt+1-9"
};
pub fn help_lines() -> Vec<&'static str> {
    vec![
        "Navigation",
        "Enter      open session (starts it if stopped)",
        "Click, drag  focus a project or the pane; drag copies text",
        "Right-click  quick actions menu (from a terminal too)",
        "j/k, Tab   select (menu too) / next needing attention",
        "1-9, Home/End  jump (type 2 digits past 9) / first / last",
        "PgUp/PgDn  scroll history (Shift+ inside a terminal)",
        "Sessions",
        "a, e, f    add / edit project / pin (*)",
        "m, w       message session / quick reply to waiting (?)",
        "s, r, d/Del  stop / restart session / remove (confirm)",
        "S, t, [/z  start all / attention sort / collapse / zoom",
        "Agents & Worktrees",
        "u, o, b    commander / order all / brief (.squad/)",
        "W, J       new worktree agent / merge worktree back",
        "Assets, Knowledge, Connections",
        "K/T/B/C/H  skills / MCP / plugins / settings / subagents",
        "P/L/R/I    prompts / lessons / references / CLI commands",
        "E, O, V    secrets / LLM endpoints / servers",
        "M/Y/Q/D    memory monitor / sync / usage / doctor",
        "Search & Views",
        "/, F/Ctrl+F  filter (text, is:waiting…) / find in session",
        "F3/⇧F3, G  step find matches / find in all sessions",
        "h, g       history (SITREPs, / filters) / git status & diff",
        ":, U       command palette / install found update",
        "Terminal Mode",
        "Ctrl+Q     terminal back to manager (or middle-click)",
        "Shift+End  return to live output (Shift+Home/↑/↓ scroll)",
        #[cfg(target_os = "macos")]
        "Opt+1-9    switch project from inside a terminal",
        #[cfg(not(target_os = "macos"))]
        "Alt+1-9    switch project from inside a terminal",
        "q, Ctrl+C  quit (confirms when sessions exist)",
        "?/Esc      close this help",
    ]
}
/// Split a help row into its key column and description at the first
/// run of two or more spaces, so the key can be highlighted.
pub fn split_help_line(line: &str) -> (&str, &str) {
    if let Some(i) = line.find("  ") {
        (line[..i].trim_end(), line[i..].trim_start())
    } else {
        (line, "")
    }
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    Manager,
    Focus,
    Send,
    Filter,
    Search,
    Add,
    Help,
}
/// Severity of the one-line status bar message, so errors and exit
/// notices read differently from idle hints and confirmations.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Notice {
    Info,
    Warn,
    Error,
}
/// How long a status-bar message stays before the idle hints return.
/// Problems linger longer than confirmations.
pub fn message_ttl(kind: Notice) -> std::time::Duration {
    std::time::Duration::from_secs(match kind {
        Notice::Info => 4,
        Notice::Warn | Notice::Error => 8,
    })
}
pub fn notice_style(kind: Notice) -> Style {
    match kind {
        Notice::Error => Style::default()
            .fg(Color::Red)
            .add_modifier(ratatui::style::Modifier::BOLD),
        Notice::Warn => Style::default().fg(Color::Yellow),
        Notice::Info => Style::default(),
    }
}
pub fn mode_chip(m: Mode) -> (&'static str, Style) {
    // Solid-background chips so the current mode reads at a glance.
    let (label, fg, bg) = match m {
        Mode::Manager => (" MANAGER ", Color::Black, Color::Cyan),
        Mode::Focus => (" FOCUS ", Color::Black, Color::Green),
        Mode::Send => (" SEND ", Color::Black, Color::Yellow),
        Mode::Filter => (" FILTER ", Color::Black, Color::Magenta),
        Mode::Search => (" SEARCH ", Color::Black, Color::LightCyan),
        Mode::Add => (" ADD ", Color::White, Color::Blue),
        Mode::Help => (" HELP ", Color::Black, Color::Gray),
    };
    (label, Style::default().fg(fg).bg(bg))
}
/// Status bar segments as (key, description) pairs. An empty key means
/// the text is a plain instruction, not a key press.
pub fn mode_hint_parts(m: Mode) -> &'static [(&'static str, &'static str)] {
    match m {
        Mode::Manager => &[
            ("Enter", "open"),
            ("j/k", "select"),
            ("/", "filter"),
            ("a", "add"),
            ("m", "message"),
            ("s", "stop"),
            ("r", "restart"),
            ("d/Del", "remove"),
            ("S", "start all"),
            (":", "commands"),
            ("q", "quit"),
            ("?", "help"),
        ],
        Mode::Focus => &[
            ("Ctrl+Q", "manager"),
            (SWITCH_KEY, "switch"),
            ("", "other keys go to the session"),
        ],
        Mode::Send => &[("Enter", "sends"), ("Esc", "cancels")],
        Mode::Filter => &[
            ("", "type to narrow"),
            ("Enter", "keeps"),
            ("Esc", "clears"),
        ],
        Mode::Search => &[("↑↓", "step"), ("Enter", "keeps"), ("Esc", "clears")],
        Mode::Add => &[
            ("Tab", "complete path"),
            ("↑↓", "pick folder"),
            ("Enter", "save"),
            ("Esc", "cancel"),
        ],
        Mode::Help => &[("?/Esc", "closes")],
    }
}
pub fn mode_hints(m: Mode) -> String {
    mode_hint_parts(m)
        .iter()
        .map(|(k, d)| match (*k, *d) {
            ("", d) => d.to_string(),
            (k, "") => k.to_string(),
            (k, d) => format!("{k} {d}"),
        })
        .collect::<Vec<_>>()
        .join(" | ")
}
/// Hint pairs in discovery order: most essential first. Narrow bars show
/// a leading subset so `q` never disappears while trivia survives.
pub fn priority_hint_parts(m: Mode) -> &'static [(&'static str, &'static str)] {
    match m {
        Mode::Manager => &[
            ("Enter", "open"),
            ("/", "filter"),
            ("q", "quit"),
            ("s", "stop"),
            ("?", "help"),
            (":", "commands"),
            ("j/k", "select"),
            ("m", "message"),
            ("a", "add"),
            ("d/Del", "remove"),
            ("r", "restart"),
            ("S", "start all"),
        ],
        Mode::Add => &[
            ("Enter", "save"),
            ("Esc", "cancel"),
            ("Tab", "complete"),
            ("↑↓", "pick"),
        ],
        Mode::Focus => &[("Ctrl+Q", "manager"), (SWITCH_KEY, "switch")],
        Mode::Help => &[("?/Esc", "closes")],
        _ => &[],
    }
}
/// Rendered length of hint pairs as joined by `mode_hints`/`hint_spans`.
pub fn hint_text_len(parts: &[(&str, &str)]) -> usize {
    parts
        .iter()
        .map(|(k, d)| {
            crate::config::width(k)
                + crate::config::width(d)
                + usize::from(!k.is_empty() && !d.is_empty())
        })
        .sum::<usize>()
        + 3 * parts.len().saturating_sub(1)
}
/// Full hints when they fit; otherwise the longest leading run of the
/// priority order that fits, so narrow bars degrade gracefully instead
/// of clipping mid-hint. Modes without a priority table are already
/// short enough to show in full.
pub fn fitted_hints(m: Mode, width: usize) -> Vec<Span<'static>> {
    let full = mode_hint_parts(m);
    if hint_text_len(full) <= width {
        return hint_spans(full);
    }
    let order = priority_hint_parts(m);
    if order.is_empty() {
        return hint_spans(full);
    }
    hint_spans(hints_that_fit(order, width))
}
/// Field-aware status bar hints for the Add/Edit project modal.
pub fn add_field_hints(field: usize, width: usize) -> Vec<Span<'static>> {
    match field {
        0 => fitted_hints(Mode::Add, width),
        1 | 3 | 9 | 10 => hint_spans(hints_that_fit(
            &[
                ("Space/←→", "toggle"),
                ("Tab", "next field"),
                ("Enter", "save"),
                ("Esc", "cancel"),
            ],
            width,
        )),
        5..=8 => hint_spans(hints_that_fit(
            &[
                ("Space", "configure"),
                ("Tab", "next field"),
                ("Enter", "save"),
                ("Esc", "cancel"),
            ],
            width,
        )),
        _ => hint_spans(hints_that_fit(
            &[("Tab", "next field"), ("Enter", "save"), ("Esc", "cancel")],
            width,
        )),
    }
}
/// Bottom border hint line for popup modals that drops whole hints when narrow.
pub fn popup_footer_line(hints: &[(&str, &str)], max_w: usize) -> Line<'static> {
    let fit_w = max_w.saturating_sub(2);
    let parts = hints_that_fit(hints, fit_w);
    let text = parts
        .iter()
        .map(|(k, d)| match (*k, *d) {
            ("", d) => d.to_string(),
            (k, "") => k.to_string(),
            (k, d) => format!("{k} {d}"),
        })
        .collect::<Vec<_>>()
        .join(" · ");
    Line::from(Span::styled(
        format!(" {text} "),
        Style::default().add_modifier(ratatui::style::Modifier::DIM),
    ))
}
/// The longest leading run of `parts` that fits `width` columns, so a
/// narrow line drops whole hints instead of clipping one mid-word.
pub fn hints_that_fit<'a, 'b>(
    parts: &'a [(&'b str, &'b str)],
    width: usize,
) -> &'a [(&'b str, &'b str)] {
    let mut take = 0usize;
    let mut len = 0usize;
    for (i, (k, d)) in parts.iter().enumerate() {
        let part = crate::config::width(k)
            + crate::config::width(d)
            + usize::from(!k.is_empty() && !d.is_empty());
        let add = part + if i == 0 { 0 } else { 3 };
        if len + add > width {
            break;
        }
        len += add;
        take = i + 1;
    }
    &parts[..take]
}
/// Styled status bar segments: bright keys, dimmed descriptions.
pub fn hint_spans<'a>(parts: &[(&'a str, &'a str)]) -> Vec<Span<'a>> {
    let mut out = Vec::new();
    for (i, (key, desc)) in parts.iter().enumerate() {
        if i > 0 {
            out.push(Span::styled(" | ", Style::default().fg(Color::DarkGray)));
        }
        if !key.is_empty() {
            out.push(Span::styled(
                *key,
                Style::default().add_modifier(ratatui::style::Modifier::BOLD),
            ));
        }
        if !key.is_empty() && !desc.is_empty() {
            out.push(Span::raw(" "));
        }
        if !desc.is_empty() {
            out.push(Span::styled(
                *desc,
                Style::default().add_modifier(ratatui::style::Modifier::DIM),
            ));
        }
    }
    out
}

pub fn confirm_quit_prompt(n: usize) -> String {
    format!("Quit and discard {}?", plural_sessions(n))
}
/// Count noun with a correct plural: "1 session", "3 sessions".
pub fn plural_sessions(n: usize) -> String {
    if n == 1 {
        "1 session".to_string()
    } else {
        format!("{n} sessions")
    }
}
/// Stop-confirm modal body: the prompt in alarming red, key hints in
/// the shared status-bar style.
pub fn confirm_stop_lines(name: &str) -> Vec<Line<'static>> {
    vec![
        Line::from(Span::styled(
            confirm_stop_prompt(name),
            Style::default()
                .fg(Color::Red)
                .add_modifier(ratatui::style::Modifier::BOLD),
        )),
        Line::from(""),
        Line::from(hint_spans(&[("y", "confirms"), ("n / Esc", "cancels")])),
    ]
}
/// Restart-confirm modal body (only shown for a running session).
pub fn confirm_restart_lines(name: &str) -> Vec<Line<'static>> {
    vec![
        Line::from(Span::styled(
            format!("Restart session '{name}'?"),
            Style::default()
                .fg(Color::Red)
                .add_modifier(ratatui::style::Modifier::BOLD),
        )),
        Line::from("The running session and its output are discarded."),
        Line::from(""),
        Line::from(hint_spans(&[("y", "restarts"), ("n / Esc", "cancels")])),
    ]
}
/// Merge-back confirm body (`J` on a worktree agent).
pub fn confirm_merge_lines(name: &str, branch: &str) -> Vec<Line<'static>> {
    vec![
        Line::from(Span::styled(
            format!("Merge {branch} back and remove '{name}'?"),
            Style::default()
                .fg(Color::Magenta)
                .add_modifier(ratatui::style::Modifier::BOLD),
        )),
        Line::from("Stops the session, merges the branch into the main"),
        Line::from("checkout's branch, then removes the worktree and branch."),
        Line::from("A conflict aborts the merge and changes nothing."),
        Line::from(""),
        Line::from(hint_spans(&[("y", "merges"), ("n / Esc", "cancels")])),
    ]
}
/// Quit-confirm modal body: same key-hint styling as the stop modal.
pub fn confirm_quit_lines(n: usize) -> Vec<Line<'static>> {
    vec![
        Line::from(Span::styled(
            confirm_quit_prompt(n),
            Style::default()
                .fg(Color::Red)
                .add_modifier(ratatui::style::Modifier::BOLD),
        )),
        Line::from(""),
        Line::from(hint_spans(&[("y", "quits"), ("n / Esc", "cancels")])),
    ]
}
pub fn confirm_remove_prompt(name: &str) -> String {
    format!("Remove project '{name}'?")
}
/// Remove-confirm modal body: same key-hint styling as the stop modal.
pub fn confirm_remove_lines(name: &str) -> Vec<Line<'static>> {
    vec![
        Line::from(Span::styled(
            confirm_remove_prompt(name),
            Style::default()
                .fg(Color::Red)
                .add_modifier(ratatui::style::Modifier::BOLD),
        )),
        Line::from("Running sessions are stopped; files are untouched."),
        Line::from(""),
        Line::from(hint_spans(&[("y", "removes"), ("n / Esc", "cancels")])),
    ]
}
pub fn confirm_start_all_prompt(n: usize) -> String {
    format!("Start all {}?", plural_sessions(n))
}
pub fn confirm_start_all_lines(n: usize) -> Vec<Line<'static>> {
    vec![
        Line::from(Span::styled(
            confirm_start_all_prompt(n),
            Style::default()
                .fg(Color::Cyan)
                .add_modifier(ratatui::style::Modifier::BOLD),
        )),
        Line::from(""),
        Line::from(hint_spans(&[
            ("y / Enter", "starts"),
            ("n / Esc", "cancels"),
        ])),
    ]
}
/// Right-click quick-action menu entries for a project: (number key,
/// label) in display order. Stopped projects offer starting instead of
/// focusing and stopping.
pub fn context_menu_items(running: bool) -> Vec<(char, &'static str)> {
    context_menu_items_for(running, Kind::Agent, false)
}

/// [`context_menu_items`] plus the service-only crash auto-restart toggle.
/// Agents keep the base menu so their shortcut rows never shift.
pub fn context_menu_items_for(
    running: bool,
    kind: Kind,
    restart_on_crash: bool,
) -> Vec<(char, &'static str)> {
    let mut items = context_menu_items_base(running);
    if kind == Kind::Service {
        items.push((
            'A',
            if restart_on_crash {
                "Disable auto-restart"
            } else {
                "Enable auto-restart"
            },
        ));
    }
    items.push(('d', "Remove project…"));
    items
}

fn context_menu_items_base(running: bool) -> Vec<(char, &'static str)> {
    // Grouped top to bottom: run the session, configure the project,
    // look back and organize, then the destructive remove last. Keys match
    // the manager's where it has one (m, r, s, e, h, u, d, E/K/T/R/O/C).
    let mut items = if running {
        vec![
            ('o', "Focus terminal"),
            ('m', "Send message…"),
            ('r', "Restart session…"),
            ('s', "Stop session…"),
        ]
    } else {
        vec![('o', "Start and focus")]
    };
    items.extend([
        ('e', "Edit project…"),
        ('O', "LLM endpoint…"),
        ('C', "Claude settings…"),
        ('E', "Secrets…"),
        ('K', "Skills…"),
        ('T', "MCP Servers…"),
        ('B', "Plugins…"),
        ('I', "CLI Commands…"),
        ('R', "References…"),
        ('h', "History"),
        ('u', "Set commander…"),
        ('W', "New worktree agent…"),
    ]);
    items
}
/// Rendered lines for the quick-action menu popup, shared by drawing
/// and click mapping: one row per action, then the key hint.
pub fn context_menu_lines(name: &str, running: bool) -> Vec<Line<'static>> {
    context_menu_lines_at(name, running, None)
}
pub fn context_menu_lines_at(name: &str, running: bool, sel: Option<usize>) -> Vec<Line<'static>> {
    context_menu_lines_at_for(name, running, Kind::Agent, false, sel)
}
/// [`context_menu_lines`] for the service menu with its auto-restart row.
pub fn context_menu_lines_for(
    name: &str,
    running: bool,
    kind: Kind,
    restart_on_crash: bool,
) -> Vec<Line<'static>> {
    context_menu_lines_at_for(name, running, kind, restart_on_crash, None)
}
/// [`context_menu_lines_at`] for the service menu with its auto-restart row.
pub fn context_menu_lines_at_for(
    name: &str,
    running: bool,
    kind: Kind,
    restart_on_crash: bool,
    sel: Option<usize>,
) -> Vec<Line<'static>> {
    let items = context_menu_items_for(running, kind, restart_on_crash);
    let mut lines = Vec::with_capacity(items.len() + 3);
    lines.push(Line::from(Span::styled(
        sanitize_chrome_line(name),
        Style::default()
            .fg(Color::Cyan)
            .add_modifier(ratatui::style::Modifier::BOLD),
    )));
    for (i, (key, label)) in items.iter().enumerate() {
        let on = sel == Some(i);
        let row_style = if on {
            selected_row_style()
        } else {
            Style::default()
        };
        let key_style = if on {
            row_style
        } else {
            Style::default().add_modifier(ratatui::style::Modifier::BOLD)
        };
        lines.push(Line::from(vec![
            Span::styled(key.to_string(), key_style),
            Span::styled(format!("  {label}"), row_style),
        ]));
    }
    lines.push(Line::from(""));
    lines.push(Line::from(hint_spans(&[
        ("key", "runs"),
        ("↑↓/Enter", "runs"),
        ("Esc", "cancels"),
    ])));
    lines
}
pub fn dim_area(buf: &mut ratatui::buffer::Buffer, area: ratatui::layout::Rect) {
    let clamped = area.intersection(buf.area);
    let bw = usize::from(buf.area.width);
    let x_off = usize::from(clamped.x.saturating_sub(buf.area.x));
    let row_len = usize::from(clamped.width);
    if row_len == 0 {
        return;
    }
    for y in clamped.top()..clamped.bottom() {
        let start = usize::from(y.saturating_sub(buf.area.y)) * bw + x_off;
        for cell in &mut buf.content[start..start + row_len] {
            cell.set_style(cell.style().add_modifier(ratatui::style::Modifier::DIM));
        }
    }
}
pub fn empty_state_lines(has_projects: bool) -> Vec<String> {
    if has_projects {
        vec![
            "No session running.".into(),
            "".into(),
            "Press Enter to start the selected project.".into(),
        ]
    } else {
        vec![
            "No projects yet.".into(),
            "".into(),
            "Press Enter or a, then type a folder path to add your first project.".into(),
            "Or from your shell: squad add <path> [-- command]".into(),
            "".into(),
            "Then press Enter to start it.".into(),
        ]
    }
}

/// Empty-pane message when projects exist in config, but an active filter
/// narrowed the list to 0 matches.
pub fn filtered_empty_state_lines(query: &str) -> Vec<String> {
    let q = sanitize_chrome_line(query);
    vec![
        format!("No projects match '{q}'."),
        "".into(),
        "Press Esc to clear the filter, or / to edit it.".into(),
    ]
}

pub fn confirm_update_lines(tag: &str) -> Vec<Line<'static>> {
    vec![
        Line::from(Span::styled(
            format!(
                "squad {tag} is out (you have v{}).",
                env!("CARGO_PKG_VERSION")
            ),
            Style::default()
                .fg(Color::Yellow)
                .add_modifier(ratatui::style::Modifier::BOLD),
        )),
        Line::from("Download and install it now?"),
        Line::from("Running sessions keep running; you choose when to restart."),
        Line::from(""),
        Line::from(hint_spans(&[("y", "updates"), ("n / Esc", "later")])),
    ]
}
/// After an update is installed: restart now to use it, or keep going.
pub fn confirm_apply_lines(tag: &str, running: usize) -> Vec<Line<'static>> {
    vec![
        Line::from(Span::styled(
            format!("squad {tag} is installed."),
            Style::default()
                .fg(Color::Green)
                .add_modifier(ratatui::style::Modifier::BOLD),
        )),
        Line::from("Restart squad now to use it?"),
        Line::from(if running == 0 {
            "No sessions are running.".to_string()
        } else {
            format!(
                "{} will be stopped, then started again.",
                plural_sessions(running)
            )
        }),
        Line::from(""),
        Line::from(hint_spans(&[("y", "restarts"), ("n / Esc", "later")])),
    ]
}
/// Centered rect of an exact size, clamped to `area`.
fn wrapped_line_rows(line: &Line, max_w: usize) -> usize {
    if max_w == 0 {
        return 1;
    }
    let text: String = line.spans.iter().map(|s| s.content.as_ref()).collect();
    if text.is_empty() {
        return 1;
    }
    // Conservative word-wrap estimate matching ratatui's `Wrap { trim: false }`.
    let mut rows = 1usize;
    let mut col = 0usize;
    let mut i = 0usize;
    let bytes = text.as_bytes();
    while i < bytes.len() {
        let rest = &text[i..];
        let is_ws = rest.chars().next().is_some_and(char::is_whitespace);
        let tok_len = rest
            .char_indices()
            .find(|(_, ch)| ch.is_whitespace() != is_ws)
            .map_or(rest.len(), |(idx, _)| idx);
        let tok = &rest[..tok_len];
        let tok_w = crate::config::width(tok);
        if col > 0 && col + tok_w > max_w {
            rows += 1;
            col = 0;
        }
        if tok_w > max_w {
            for ch in tok.chars() {
                let cw = crate::config::width(&ch.to_string());
                if col > 0 && col + cw > max_w {
                    rows += 1;
                    col = 0;
                }
                col += cw;
            }
        } else {
            col += tok_w;
        }
        i += tok_len;
    }
    rows
}

/// Popup sized to its text: as wide as the longest line (kept between 40 and
/// 64 columns) and as tall as the wrapped lines, centered.
pub fn modal_rect(lines: &[Line], area: ratatui::layout::Rect) -> ratatui::layout::Rect {
    let widest = lines.iter().map(Line::width).max().unwrap_or(0) as u16;
    let w = widest.saturating_add(4).clamp(40, 64).min(area.width);
    let inner_w = usize::from(w.saturating_sub(2).max(1));
    let wrapped_h: usize = lines.iter().map(|l| wrapped_line_rows(l, inner_w)).sum();
    let h = wrapped_h.min(usize::from(u16::MAX - 2)) as u16;
    fixed_rect(w, h.saturating_add(2), area)
}
/// A click on a confirmation's hint row ("y confirms | n / Esc cancels"):
/// Some(true) on the yes part, Some(false) on the rest of that row.
pub fn confirm_click(
    lines: &[Line],
    popup: ratatui::layout::Rect,
    col: u16,
    row: u16,
) -> Option<bool> {
    let hint_row = popup.bottom().saturating_sub(2); // bottom border, then the hint row
    let left = popup.x + 1;
    if lines.is_empty()
        || popup.height < 3
        || row != hint_row
        || col < left
        || col + 1 >= popup.right()
    {
        return None;
    }
    let text: String = lines
        .last()?
        .spans
        .iter()
        .map(|s| s.content.as_ref())
        .collect();
    let yes_w = text.find(" | ").map_or_else(
        || crate::config::width(&text),
        |i| crate::config::width(&text[..i]),
    ) as u16;
    Some(col - left < yes_w)
}
/// Global search popup: room for the query title plus `rows` hit rows.
pub fn gsearch_popup(area: ratatui::layout::Rect, hit_rows: usize) -> ratatui::layout::Rect {
    let w = area.width.saturating_sub(16).clamp(40, 76);
    fixed_rect(w, (hit_rows.min(10) + 4) as u16, area)
}

/// The SITREP reader: nearly the whole screen, shared by drawing and clicks.
pub fn history_popup(area: ratatui::layout::Rect) -> ratatui::layout::Rect {
    fixed_rect(
        area.width.saturating_sub(6).min(130),
        area.height.saturating_sub(4),
        area,
    )
}
/// Left (SITREP list) and right (SITREP text) inner columns inside `popup`.
pub fn history_cols(
    popup: ratatui::layout::Rect,
) -> (ratatui::layout::Rect, ratatui::layout::Rect) {
    let inner = popup.inner(ratatui::layout::Margin::new(1, 1));
    let left_w = 30.min(inner.width / 3);
    let left = ratatui::layout::Rect::new(inner.x, inner.y, left_w, inner.height);
    let right = ratatui::layout::Rect::new(
        inner.x + left_w,
        inner.y,
        inner.width.saturating_sub(left_w),
        inner.height,
    );
    (left, right)
}
/// The memory monitor: a tall column, shared by drawing and clicks.
pub fn procs_popup(area: ratatui::layout::Rect) -> ratatui::layout::Rect {
    fixed_rect(
        area.width.saturating_sub(6).min(72),
        area.height.saturating_sub(4),
        area,
    )
}
/// The memory monitor's process list inside `popup`: what is left after the
/// border, the optional column header, the detail box and the footer row.
pub fn procs_list_rect(popup: ratatui::layout::Rect) -> ratatui::layout::Rect {
    let inner = popup.inner(ratatui::layout::Margin::new(1, 1));
    let header_h: u16 = u16::from(inner.height >= 4);
    let detail_h: u16 = if inner.height >= 12 {
        5
    } else if inner.height >= 8 {
        2
    } else {
        0
    };
    let h = inner
        .height
        .saturating_sub(header_h + detail_h + 1)
        .max(1)
        .min(inner.height.saturating_sub(header_h));
    ratatui::layout::Rect::new(inner.x, inner.y + header_h, inner.width, h)
}
pub fn vault_popup(area: ratatui::layout::Rect) -> ratatui::layout::Rect {
    fixed_rect(
        area.width.saturating_sub(6).min(78),
        area.height.saturating_sub(4).min(22),
        area,
    )
}
pub fn vault_list_rect(popup: ratatui::layout::Rect, editor_h: u16) -> ratatui::layout::Rect {
    let inner = popup.inner(ratatui::layout::Margin::new(1, 1));
    let compact_editor = editor_h > 0 && inner.height < editor_h + 4;
    let tab_h: u16 = if compact_editor {
        0
    } else {
        u16::from(inner.height >= 5)
    };
    let header_h: u16 = if compact_editor {
        0
    } else {
        u16::from(inner.height >= 4)
    };
    let eff_editor_h: u16 = if compact_editor {
        inner.height.saturating_sub(1)
    } else {
        editor_h
    };
    let h = inner
        .height
        .saturating_sub(tab_h + header_h + eff_editor_h + 1)
        .max(1)
        .min(inner.height.saturating_sub(tab_h + header_h));
    ratatui::layout::Rect::new(inner.x, inner.y + tab_h + header_h, inner.width, h)
}
pub fn env_popup(area: ratatui::layout::Rect) -> ratatui::layout::Rect {
    vault_popup(area)
}
pub fn env_list_rect(popup: ratatui::layout::Rect, has_editor: bool) -> ratatui::layout::Rect {
    vault_list_rect(popup, if has_editor { 5 } else { 0 })
}
pub fn fixed_rect(w: u16, h: u16, area: ratatui::layout::Rect) -> ratatui::layout::Rect {
    let (w, h) = (w.min(area.width), h.min(area.height));
    ratatui::layout::Rect::new(
        area.x + (area.width - w) / 2,
        area.y + (area.height - h) / 2,
        w,
        h,
    )
}
/// Help popup rect, shared by drawing and click handling so a click (or
/// text selection) inside the popup does not dismiss it.
pub fn help_popup(area: ratatui::layout::Rect) -> ratatui::layout::Rect {
    fixed_rect(66, help_lines().len() as u16 + 2, area)
}

pub const QUICK_REPLY_BUTTONS: [(&str, char); 7] = [
    ("[Enter] Confirm", '\r'),
    ("[y] Yes", 'y'),
    ("[n] No", 'n'),
    ("[1]", '1'),
    ("[2]", '2'),
    ("[3]", '3'),
    ("[t] Type…", 't'),
];

pub fn quick_reply_popup(area: ratatui::layout::Rect, tail_len: usize) -> ratatui::layout::Rect {
    let w = area.width.saturating_sub(6).clamp(48, 78);
    let h = tail_len.clamp(1, 10) as u16 + 5;
    fixed_rect(w, h, area)
}

pub const QUICK_REPLY_BUTTONS_COMPACT: [(&str, char); 7] = [
    ("[↵] OK", '\r'),
    ("[y]", 'y'),
    ("[n]", 'n'),
    ("[1]", '1'),
    ("[2]", '2'),
    ("[3]", '3'),
    ("[t] Type", 't'),
];

pub fn quick_reply_buttons_for(width: u16) -> &'static [(&'static str, char); 7] {
    if width < 64 {
        &QUICK_REPLY_BUTTONS_COMPACT
    } else {
        &QUICK_REPLY_BUTTONS
    }
}

pub fn quick_reply_button_line() -> Line<'static> {
    quick_reply_button_line_for(u16::MAX)
}

pub fn quick_reply_button_line_for(width: u16) -> Line<'static> {
    use ratatui::style::Modifier;
    let gap = if width < 64 { " " } else { "  " };
    let mut spans = Vec::new();
    for (i, &(label, key)) in quick_reply_buttons_for(width).iter().enumerate() {
        if i > 0 {
            spans.push(Span::raw(gap));
        }
        let color = match key {
            '\r' | 'y' => Color::Green,
            'n' => Color::Red,
            't' => Color::Yellow,
            _ => Color::Cyan,
        };
        spans.push(Span::styled(
            label,
            Style::default().fg(color).add_modifier(Modifier::BOLD),
        ));
    }
    Line::from(spans)
}

pub fn quick_reply_button_hit(popup: ratatui::layout::Rect, col: u16, row: u16) -> Option<char> {
    let inner = popup.inner(ratatui::layout::Margin::new(1, 1));
    if inner.height < 3 || row != inner.bottom().saturating_sub(2) {
        return None;
    }
    let gap: u16 = if inner.width < 64 { 1 } else { 2 };
    let mut x = inner.x;
    for &(label, key) in quick_reply_buttons_for(inner.width) {
        let w = crate::config::width(label) as u16;
        if col >= x && col < x + w {
            return Some(key);
        }
        x = x.saturating_add(w + gap);
    }
    None
}

pub fn git_diff_lines(text: &str) -> Vec<Line<'_>> {
    use ratatui::style::Modifier;
    text.lines()
        .map(|l| {
            let style = if l.starts_with("diff ")
                || l.starts_with("index ")
                || l.starts_with("--- ")
                || l.starts_with("+++ ")
            {
                Style::default()
                    .fg(Color::DarkGray)
                    .add_modifier(Modifier::BOLD)
            } else if l.starts_with("@@") {
                Style::default().fg(Color::Cyan)
            } else if l.starts_with('+') {
                Style::default().fg(Color::Green)
            } else if l.starts_with('-') {
                Style::default().fg(Color::Red)
            } else {
                Style::default()
            };
            Line::from(Span::styled(l, style))
        })
        .collect()
}
pub fn cli_help() -> String {
    format!(
        "AgentSquad v{} — manage Agent and Service terminal sessions in one TUI.

Usage:
  squad                                              Open manager
  squad add [<path>] [--kind agent|service] [--autostart] [--restart-on-crash] [--ledger] [--create] [--under <commander>] [--env KEY] [--skill NAME] [--tool NAME] [--ref NAME] [-- cmd]
                                                     Register project (path optional for services;
                                                     --create makes folder, --env/--skill/--tool/--ref attach items,
                                                     --restart-on-crash restarts a crashed service a few times)
  squad secret <list|set KEY [VAL]|remove KEY|apply proj|unapply proj KEY...|sync [URL]|phone>
                                                     Manage secrets, apply to .env, sync across PCs
  squad skills <list|add NAME [--path P|--prompt S] [--desc D]|remove NAME|apply proj|unapply proj NAME...>
                                                     Manage shared skills (.agents/skills + .claude/skills)
  squad tools <list|add NAME [--kind mcp|cli] [--desc D] [--env K=V] -- CMD|remove NAME|apply proj|unapply proj NAME...>
                                                     Manage shared tools (MCP across agy/claude/muse/codex + .squad/TOOLS.md)
  squad refs <list|add [NAME] --url URL [--desc D]|remove NAME|apply proj|unapply proj NAME...>
                                                     Manage shared reference links (CLAUDE.md + AGENTS.md)
  squad prompt <list|import FILE>                    Saved prompts; import a prompt-vault JSON export
  squad lessons [<word>]                             Index of shared lessons (memory/), or those matching
  squad list                                         List registered projects
  squad remove <name>                                Unregister (does not delete files)
  squad under <name> [<commander>]                   Set whom an agent reports to (none clears it)
  squad worktree <name> <branch>                     New agent on <branch> in a git worktree beside the repo
  squad start <name>                                 Open manager and start project
  squad update [--check]                             Install the newest release (--check only looks)
  squad completion <powershell|bash>                 Print shell completion script
  squad --version, -V                                Print version

Manager keys:
  j/k, arrows  select · Enter  open · 1-9  jump · Home/End  first/last
  /  filter · F/Ctrl+F  search output · G  search all · a  add · E  secrets · K  skills · T  MCP · B  plugins · C  Claude settings · H  subagents · P  prompts · L  lessons · R  references · I  CLI commands · O  LLM endpoints · V  servers · e  edit · f  pin · [/]  collapse · z  zoom
  m  message · w  quick reply (?) · u  commander · W  worktree · J  merge back · b  brief (ledger) · o  order (all under a commander)
  h  history · g  git diff · M  memory monitor · Y  sync · Q  usage · D  doctor · s  stop · r  restart · d/Del  remove · S  start all · U  update
  t  attention sort · :  command palette · PgUp/PgDn  scroll · q  quit · ?  help

Terminal keys:
  Ctrl+Q  back to manager (or middle-click) · {}  switch project
  every other key, Esc included, goes to the session

Quitting stops managed child processes; no detached daemon.",
        env!("CARGO_PKG_VERSION"),
        SWITCH_KEY
    )
}
/// Severity of a session-exit notice: errors alarm, crashes warn,
/// clean exits stay quiet like any other confirmation.
pub fn exit_notice_kind(status: &str) -> Notice {
    if status.starts_with("Error") {
        Notice::Error
    } else if needs_attention(status) {
        Notice::Warn
    } else {
        Notice::Info
    }
}
/// One-time notice when a session leaves Running. Returns the message
/// the first time only; `announced` flips so repeats stay silent.
pub fn exit_notice(
    name: &str,
    was_running: bool,
    now: &str,
    announced: &mut bool,
) -> Option<String> {
    if was_running && now != "Running" && !*announced {
        *announced = true;
        Some(format!("Session '{name}' {now}; Enter restarts it"))
    } else {
        None
    }
}
/// Move the visible viewport of the selected session's scrollback.
/// Positive `pages` scrolls up (into history); negative scrolls down.
pub fn scroll_selected(
    sessions: &mut [Option<Session>],
    order: &[usize],
    selected: usize,
    page_rows: usize,
    pages: isize,
) {
    if let Some(&pi) = order.get(selected) {
        if let Some(Some(s)) = sessions.get_mut(pi) {
            if s.parser.screen().alternate_screen() {
                let seq: &[u8] = if pages > 0 { b"\x1b[5~" } else { b"\x1b[6~" };
                let _ = s.input(seq);
            } else {
                s.scroll_by((page_rows.max(1) as isize) * pages);
            }
        }
    }
}
/// First-run hint when `squad list` has nothing to show. Stderr only,
/// so stdout stays empty and machine-readable.
pub fn empty_list_hint() -> &'static str {
    "No projects yet. Run: squad add <path> [-- command]"
}
/// Paint the kind column of `squad list` with the same hue as the TUI
/// sidebar. Plain text when `enabled` is false so piped output stays clean.
pub fn paint_kind(cell: &str, kind: Kind, enabled: bool) -> String {
    if !enabled {
        return cell.to_string();
    }
    use crossterm::style::Stylize;
    match kind {
        Kind::Agent => cell.cyan().to_string(),
        Kind::Service => cell.magenta().to_string(),
    }
}
/// `squad list` rows in manager (agents-first) order, with the name
/// and kind columns padded so they line up in a terminal.
pub fn list_table(projects: &[Project], color: bool) -> Vec<String> {
    let order = display_order(projects);
    // Pinned projects keep the sidebar's `*` marker here too, and
    // services with crash auto-restart show a `~` next to it.
    // Names, paths and commands are sanitized: they render into terminals
    // that would otherwise interpret embedded control characters.
    let label = |i: usize| {
        format!(
            "{}{}{}{}",
            rank_prefix(projects, i),
            sanitize_chrome_line(&projects[i].name),
            if projects[i].pinned { "*" } else { "" },
            if projects[i].kind == Kind::Service && projects[i].restart_on_crash {
                "~"
            } else {
                ""
            }
        )
    };
    // Columns, not chars: `{:<w$}` would misalign rows with Hangul names.
    let cols = |i: usize| crate::config::width(&label(i));
    let name_w = order.iter().map(|&i| cols(i)).max().unwrap_or(0);
    let kind_w = order
        .iter()
        .map(|&i| projects[i].kind.as_str().chars().count())
        .max()
        .unwrap_or(0);
    order
        .iter()
        .map(|&i| {
            let p = &projects[i];
            let kind = paint_kind(&format!("{:<kind_w$}", p.kind.as_str()), p.kind, color);
            format!(
                "{}{}  {kind}  {}  {}",
                label(i),
                " ".repeat(name_w - cols(i)),
                sanitize_chrome_line(&p.path.display().to_string()),
                sanitize_chrome_line(&p.command.join(" "))
            )
        })
        .collect()
}
/// Collapsed mini-sidebar width in columns (2 border cols + 6 inner cols).
pub const COLLAPSED_SIDEBAR_WIDTH: u16 = 8;

/// Sidebar width in columns: hidden on very narrow terminals, a quarter
/// of the width (clamped) otherwise so names and commands stay readable.
pub fn sidebar_width(area_w: u16) -> u16 {
    if area_w < 48 {
        0
    } else {
        (area_w / 4).clamp(24, 38)
    }
}
/// Right-hand status bar summary: live sessions over registered projects.
pub fn fleet_summary(running: usize, total: usize) -> String {
    format!("● {running}/{total}")
}
/// Width of the right-hand fleet summary so the layout reserves enough
/// room for the failure alert instead of clipping it.
pub fn summary_width(running: usize, total: usize, failed: usize) -> u16 {
    let mut w = crate::config::width(&fleet_summary(running, total));
    if failed > 0 {
        w += crate::config::width(&format!(" ✖ {failed}"));
    }
    (w + 1) as u16
}
/// Sidebar border: bright cyan while navigating, dimmed once typing
/// moves into the terminal pane. Mirrors `pane_border_style` so exactly
/// one panel looks active at a time.
pub fn sidebar_border_style(focus: bool) -> Style {
    if focus {
        Style::default().fg(Color::DarkGray)
    } else {
        Style::default().fg(Color::Cyan)
    }
}
/// Terminal pane border: bright green while typing, dimmed in manager
/// mode so the focus state reads at a glance.
pub fn pane_border_style(focus: bool) -> Style {
    if focus {
        Style::default().fg(Color::Green)
    } else {
        Style::default().fg(Color::DarkGray)
    }
}
/// Bottom-right pane note while scrolled into history: how far up, and
/// whether fresh output arrived meanwhile (it waits at the live tail).
pub fn scroll_note_text(scrolled: usize, fresh_output: bool) -> Option<String> {
    if scrolled == 0 {
        return None;
    }
    if fresh_output {
        Some(format!(
            "↑ history {scrolled} · new output · Esc/Shift+End live"
        ))
    } else {
        Some(format!("↑ history {scrolled} · Esc/Shift+End live"))
    }
}

/// Sidebar bottom strip summarizing agents waiting on input, so their
/// questions stay visible when their rows are scrolled away:
/// `? deploy: approve release? +1 more`, truncated to `width`.
pub fn waiting_summary(waiting: &[(String, String)], width: usize) -> Option<String> {
    if waiting.is_empty() || width < 14 {
        return None;
    }
    let text = sanitize_chrome_line(&format!("? {}: {}", waiting[0].0, waiting[0].1));
    let mut out = text;
    if waiting.len() > 1 {
        out.push_str(&format!(" +{} more", waiting.len() - 1));
    }
    Some(format!(" {} ", fit(&out, width.saturating_sub(4))))
}

/// Sessions that need attention: crashed exits and errors.
/// Clean exits and stopped slots stay quiet.
pub fn needs_attention(status: &str) -> bool {
    status.starts_with("Error") || (status.starts_with("Exited") && !status.ends_with("(0)"))
}
/// Keep the selected sidebar row inside the visible window: scroll down
/// when it runs past the bottom, scroll up when it runs past the top.
pub fn keep_visible(offset: usize, sel_row: usize, visible: usize) -> usize {
    if visible == 0 {
        return 0;
    }
    if sel_row < offset {
        sel_row
    } else if sel_row + 1 > offset + visible {
        sel_row + 1 - visible
    } else {
        offset
    }
}
/// Selected sidebar row: bright cyan on dark gray so it wins over every
/// other hue in the row.
pub fn selected_row_style() -> Style {
    // Reverse video follows any terminal theme, unlike a fixed gray.
    Style::default()
        .add_modifier(ratatui::style::Modifier::BOLD | ratatui::style::Modifier::REVERSED)
}
/// Sidebar project name: selection highlight wins; otherwise the kind
/// hue, bright while running and dimmed while idle, so Agents and
/// Services read apart at a glance.
pub fn row_name_style(selected: bool, status: &str, kind: Kind) -> Style {
    if selected {
        selected_row_style()
    } else if status == "Running" {
        Style::default()
            .fg(kind_color(kind))
            .add_modifier(ratatui::style::Modifier::BOLD)
    } else {
        Style::default()
            .fg(kind_color(kind))
            .add_modifier(ratatui::style::Modifier::DIM)
    }
}
/// Split a sidebar row's inner width into (status, name, detail) budgets.
/// The list widget clips anything past the row width, so the status head
/// is reserved first; the name takes what it needs and the detail gets
/// the rest only when at least a few columns remain.
pub fn row_widths(
    inner_w: usize,
    prefix_len: usize,
    status_len: usize,
    name_len: usize,
) -> (usize, usize, usize) {
    let status_w = status_len.min(inner_w.saturating_sub(prefix_len + 1 + 4));
    let rest = inner_w.saturating_sub(prefix_len + status_w + 1);
    if rest.saturating_sub(name_len) >= 5 {
        (status_w, name_len, rest - name_len)
    } else {
        (status_w, rest, 0)
    }
}
/// Sidebar title: plain normally, `AgentSquad vX.Y.Z (shown/total)`
/// while a filter hides projects.
pub fn list_title(total: usize, shown: usize) -> String {
    let base = format!("AgentSquad v{}", env!("CARGO_PKG_VERSION"));
    if shown == total {
        base
    } else {
        format!("{base} ({shown}/{total})")
    }
}
/// Group color, reused for headers and the terminal title kind chip.
pub fn kind_color(kind: Kind) -> Color {
    match kind {
        Kind::Agent => Color::Cyan,
        Kind::Service => Color::Magenta,
    }
}
/// Sidebar group header: bright kind-colored name, dimmed live/total
/// count so the numbers read as metadata instead of shouting.
pub fn group_header(title: &str, kind: Kind, up: usize, total: usize) -> Line<'static> {
    Line::from(vec![
        Span::styled(
            title.to_string(),
            Style::default()
                .fg(kind_color(kind))
                .add_modifier(ratatui::style::Modifier::BOLD),
        ),
        Span::styled(
            format!(" ({up}/{total})"),
            Style::default().add_modifier(ratatui::style::Modifier::DIM),
        ),
    ])
}

/// Compact group header for the collapsed mini-sidebar (`A 1/2`, `A10/12`).
pub fn compact_group_header(kind: Kind, up: usize, total: usize) -> Line<'static> {
    let tag = match kind {
        Kind::Agent => "A",
        Kind::Service => "S",
    };
    let sep = if up >= 10 || total >= 10 { "" } else { " " };
    Line::from(vec![
        Span::styled(
            tag,
            Style::default()
                .fg(kind_color(kind))
                .add_modifier(ratatui::style::Modifier::BOLD),
        ),
        Span::styled(
            format!("{sep}{up}/{total}"),
            Style::default().add_modifier(ratatui::style::Modifier::DIM),
        ),
    ])
}
/// (running, total) projects of one kind. `running[i]` mirrors
/// `projects[i]` and reports whether that project is up right now.
pub fn group_counts(projects: &[Project], running: &[bool], kind: Kind) -> (usize, usize) {
    let mut total = 0;
    let mut up = 0;
    for (i, p) in projects.iter().enumerate() {
        if p.kind == kind {
            total += 1;
            if running.get(i).copied().unwrap_or(false) {
                up += 1;
            }
        }
    }
    (up, total)
}
/// First command word for agent rows, so agents with the same status
/// stay distinguishable. Skipped when it is just the default shell.
pub fn agent_tag(p: &Project) -> Option<&str> {
    if is_bare_shell(&p.command) {
        return None;
    }
    p.command.first().map(String::as_str)
}
/// The terminal screen as styled lines, `width` x `height` cells, with
/// adjacent cells of one style merged into a single span.
pub fn screen_lines(screen: &vt100::Screen, width: u16, height: u16) -> Vec<Line<'static>> {
    use ratatui::style::Modifier;
    let mut lines = Vec::with_capacity(height as usize);
    for row in 0..height {
        let mut spans = Vec::with_capacity(8);
        let mut current_text = String::with_capacity(width as usize);
        let mut current_style: Option<Style> = None;
        for col in 0..width {
            let Some(cell) = screen.cell(row, col) else {
                continue;
            };
            if cell.is_wide_continuation() {
                continue;
            }
            let mut style = Style::default()
                .fg(color(cell.fgcolor()))
                .bg(color(cell.bgcolor()));
            if cell.bold() {
                style = style.add_modifier(Modifier::BOLD);
            }
            if cell.dim() {
                style = style.add_modifier(Modifier::DIM);
            }
            if cell.italic() {
                style = style.add_modifier(Modifier::ITALIC);
            }
            if cell.underline() {
                style = style.add_modifier(Modifier::UNDERLINED);
            }
            if cell.inverse() {
                style = style.add_modifier(Modifier::REVERSED);
            }
            let ch = if cell.has_contents() {
                cell.contents()
            } else {
                " "
            };
            if current_style == Some(style) {
                current_text.push_str(ch);
            } else {
                if let Some(prev_style) = current_style {
                    spans.push(Span::styled(
                        std::mem::replace(&mut current_text, String::with_capacity(32)),
                        prev_style,
                    ));
                }
                current_style = Some(style);
                current_text.push_str(ch);
            }
        }
        if let Some(prev_style) = current_style {
            if !current_text.is_empty() {
                spans.push(Span::styled(current_text, prev_style));
            }
        }
        lines.push(Line::from(spans));
    }
    lines
}
pub fn color(c: vt100::Color) -> Color {
    match c {
        vt100::Color::Default => Color::Reset,
        vt100::Color::Idx(n) => Color::Indexed(n),
        vt100::Color::Rgb(r, g, b) => Color::Rgb(r, g, b),
    }
}
