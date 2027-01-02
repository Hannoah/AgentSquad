//! The read-only Management popups: Sync (`Y`), Usage (`Q`) and Doctor (`D`).

use super::*;
use crate::secretsync;
use std::{fs, path::Path, path::PathBuf, sync::mpsc};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum InfoKind {
    Sync,
    Usage,
    Doctor,
}

impl InfoKind {
    fn title(self) -> &'static str {
        match self {
            InfoKind::Sync => "Sync",
            InfoKind::Usage => "Usage",
            InfoKind::Doctor => "Doctor",
        }
    }

    fn key(self) -> char {
        match self {
            InfoKind::Sync => 'Y',
            InfoKind::Usage => 'Q',
            InfoKind::Doctor => 'D',
        }
    }
}

/// How a line is colored.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Tone {
    Plain,
    Head,
    Good,
    Bad,
}

pub(crate) type InfoLines = Vec<(Tone, String)>;

pub(crate) struct InfoView {
    pub(crate) kind: InfoKind,
    pub(crate) lines: InfoLines,
    /// Clamped to the text by drawing.
    pub(crate) scroll: std::cell::Cell<usize>,
    /// Sync and Doctor read files and run git, off the UI thread.
    pub(crate) rx: Option<mpsc::Receiver<InfoLines>>,
}

fn line(tone: Tone, text: impl Into<String>) -> (Tone, String) {
    (tone, text.into())
}

/// `1m`, `3h`, `2d`: how long ago, roughly.
fn ago(at: SystemTime) -> String {
    let secs = at.elapsed().map_or(0, |d| d.as_secs());
    match secs {
        0..=3599 => format!("{}m ago", secs / 60),
        3600..=86_399 => format!("{}h ago", secs / 3600),
        _ => format!("{}d ago", secs / 86_400),
    }
}

fn sync_lines(env_file: &Path) -> InfoLines {
    if !secretsync::connected(env_file) {
        return vec![
            line(Tone::Head, "This PC keeps everything local."),
            line(Tone::Plain, "Press s to connect a private repository."),
        ];
    }
    let mut out = vec![line(Tone::Good, "Connected")];
    if let Some(url) = secretsync::remote_url(env_file) {
        out.push(line(Tone::Plain, format!("Repository: {url}")));
    }
    let synced = env_file.with_file_name("secret-sync").join("synced");
    if let Ok(at) = fs::metadata(synced).and_then(|m| m.modified()) {
        out.push(line(Tone::Plain, format!("Last sync: {}", ago(at))));
    }
    out.push(line(
        Tone::Plain,
        "Read secrets on your phone: run squad secret phone",
    ));
    out.push(line(Tone::Plain, ""));
    match secretsync::pending(env_file) {
        Ok(Some(names)) if names.is_empty() => {
            out.push(line(Tone::Good, "Nothing here is waiting to be sent."));
        }
        Ok(Some(names)) => {
            out.push(line(
                Tone::Head,
                format!("Changed here, not sent yet ({}):", names.len()),
            ));
            out.extend(names.iter().map(|n| line(Tone::Plain, format!("  {n}"))));
        }
        _ => out.push(line(
            Tone::Bad,
            "Unsent changes unknown: sync once with s to check.",
        )),
    }
    out.push(line(Tone::Plain, ""));
    out.push(line(
        Tone::Plain,
        "Changes other PCs pushed show up only after a sync (s).",
    ));
    out
}

fn found(program: &str) -> bool {
    if program.contains(['/', '\\']) {
        return Path::new(program).is_file();
    }
    ["", ".exe", ".cmd"]
        .iter()
        .any(|ext| on_path(&format!("{program}{ext}")))
}

fn check(ok: bool, what: String, fix: &str) -> (Tone, String) {
    if ok {
        line(Tone::Good, format!("ok    {what}"))
    } else {
        line(Tone::Bad, format!("FAIL  {what}: {fix}"))
    }
}

/// `programs`: what the local agent projects start. Nothing is changed.
fn doctor_lines(programs: BTreeSet<String>, env_file: &Path) -> InfoLines {
    let mut out = vec![line(Tone::Head, "Tools")];
    out.push(check(
        found("git"),
        "git".into(),
        "install from git-scm.com",
    ));
    out.push(if found("gh") {
        line(Tone::Good, "ok    gh")
    } else {
        line(
            Tone::Plain,
            "none  gh: only needed to create a sync repository by name",
        )
    });
    for p in programs {
        out.push(check(found(&p), p.clone(), "not found on PATH"));
    }
    let email = crate::updater::quiet("git")
        .args(["config", "--global", "user.email"])
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_default();
    out.push(line(Tone::Plain, ""));
    out.push(line(Tone::Head, "Git"));
    out.push(check(
        !email.is_empty() && !email.ends_with(".local"),
        "commit email".into(),
        "set one with git config --global user.email",
    ));
    out.push(line(Tone::Plain, ""));
    out.push(line(Tone::Head, "Settings files"));
    let mut files: Vec<PathBuf> = env_file
        .parent()
        .and_then(|d| fs::read_dir(d).ok())
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "toml"))
        .collect();
    files.sort();
    for f in files {
        // Never the parser's message: it quotes the line, which may be a secret.
        let ok = fs::read_to_string(&f).is_ok_and(|t| toml::from_str::<toml::Table>(&t).is_ok());
        let name = f.file_name().unwrap_or_default().to_string_lossy();
        out.push(check(ok, name.into_owned(), "not valid TOML"));
    }
    out
}

impl App {
    pub(super) fn open_info(&mut self, kind: InfoKind) {
        let mut view = InfoView {
            kind,
            lines: Vec::new(),
            scroll: Default::default(),
            rx: None,
        };
        let env_file = match envvault::env_path() {
            Ok(p) => p,
            Err(e) => {
                self.set_message(format!("{}: {e:#}", kind.title()), Notice::Error);
                return;
            }
        };
        if kind != InfoKind::Usage {
            let (tx, rx) = mpsc::channel();
            view.rx = Some(rx);
            view.lines = vec![line(Tone::Plain, "Checking...")];
            let programs: BTreeSet<String> = self
                .cfg
                .projects
                .iter()
                .filter(|p| p.kind == Kind::Agent && remote(&p.path).is_none())
                .filter_map(|p| {
                    let program = p.command.first()?;
                    // `./run.sh` is meant from the project's folder, not squad's.
                    Some(if program.contains(['/', '\\']) {
                        p.path.join(program).display().to_string()
                    } else {
                        program.clone()
                    })
                })
                .collect();
            std::thread::spawn(move || {
                let _ = tx.send(match kind {
                    InfoKind::Sync => sync_lines(&env_file),
                    _ => doctor_lines(programs, &env_file),
                });
            });
        }
        self.info = Some(view);
    }

    pub(crate) fn poll_info(&mut self) {
        let Some(v) = self.info.as_mut() else {
            return;
        };
        if let Some(lines) = v.rx.as_ref().and_then(|rx| rx.try_recv().ok()) {
            v.lines = lines;
            v.rx = None;
            self.dirty = true;
        }
    }

    /// Read from what is already in memory, so each draw is current.
    fn usage_lines(&self) -> InfoLines {
        let now = SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        let mut out = vec![line(Tone::Head, "Plan limits")];
        let claude = self.plan_limits.and_then(|l| {
            let (five, seven) = l.live(now);
            let label = crate::usage::limits_label(five, seven, now)?;
            Some(format!("{label}  (read {})", ago(l.at)))
        });
        out.push(line(
            Tone::Plain,
            format!("  claude: {}", claude.as_deref().unwrap_or("no data")),
        ));
        let mut others: Vec<_> = self.other_limits.iter().collect();
        others.sort_by_key(|(name, _)| name.as_str());
        for (name, wins) in others {
            let live: crate::usage::Windows = wins
                .iter()
                .filter(|(_, l)| crate::usage::live(Some(*l), now).is_some())
                .copied()
                .collect();
            let label = crate::usage::windows_label(&live, now);
            let name = match name.as_str() {
                crate::usage::AGY_GEMINI => "agy (Gemini)",
                crate::usage::AGY_THIRD => "agy (Claude and GPT)",
                other => other,
            };
            out.push(line(
                Tone::Plain,
                format!("  {name}: {}", label.as_deref().unwrap_or("no data")),
            ));
        }
        out.push(line(Tone::Plain, ""));
        out.push(line(Tone::Head, "Running sessions"));
        let before = out.len();
        for &pi in &self.order {
            let Some(Some(s)) = self.sessions.get(pi) else {
                continue;
            };
            if !s.status.is_running() {
                continue;
            }
            let note = s.claude_usage.as_ref().and_then(|(u, at)| {
                Some(format!(
                    "{}  (read {})",
                    crate::usage::pane_note(u)?,
                    ago(*at)
                ))
            });
            out.push(line(
                Tone::Plain,
                format!(
                    "  {}: {}",
                    self.cfg.projects[pi].name,
                    note.as_deref().unwrap_or("no data")
                ),
            ));
        }
        if out.len() == before {
            out.push(line(Tone::Plain, "  none"));
        }
        out
    }

    pub(super) fn key_info(&mut self, k: KeyEvent) {
        self.dirty = true;
        let Some(v) = self.info.as_ref() else {
            return;
        };
        let (kind, at) = (v.kind, v.scroll.get());
        match k.code {
            KeyCode::Esc | KeyCode::Char('q') => self.info = None,
            KeyCode::Char(c) if c == kind.key() => self.info = None,
            KeyCode::Up | KeyCode::Char('k') => v.scroll.set(at.saturating_sub(1)),
            KeyCode::Down | KeyCode::Char('j') => v.scroll.set(at + 1),
            KeyCode::PageUp => v.scroll.set(at.saturating_sub(8)),
            KeyCode::PageDown => v.scroll.set(at + 8),
            KeyCode::Char('r') => self.open_info(kind),
            KeyCode::Char('s') if kind == InfoKind::Sync => self.start_sync_from_vault(),
            _ => {}
        }
    }

    pub(super) fn draw_info(&self, f: &mut Frame) {
        let Some(v) = &self.info else {
            return;
        };
        let popup = history_popup(f.area());
        f.render_widget(ratatui::widgets::Clear, popup);
        let hints: &[(&str, &str)] = match v.kind {
            InfoKind::Sync => &[("s", "sync"), ("r", "refresh"), ("Esc", "close")],
            InfoKind::Usage => &[("↑↓", "scroll"), ("Esc", "close")],
            InfoKind::Doctor => &[("↑↓", "scroll"), ("r", "check again"), ("Esc", "close")],
        };
        let block = Block::default()
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .title(Line::from(Span::styled(
                format!(" {} ", v.kind.title()),
                Style::default()
                    .fg(Color::Cyan)
                    .add_modifier(ratatui::style::Modifier::BOLD),
            )))
            .title_bottom(
                popup_footer_line(hints, usize::from(popup.width.saturating_sub(4)))
                    .right_aligned(),
            );
        let inner = block.inner(popup);
        f.render_widget(block, popup);
        let usage;
        let source = if v.kind == InfoKind::Usage {
            usage = self.usage_lines();
            &usage
        } else {
            &v.lines
        };
        let lines: Vec<Line> = source
            .iter()
            .flat_map(|(tone, text)| {
                let style = match tone {
                    Tone::Plain => Style::default(),
                    Tone::Head => Style::default().add_modifier(ratatui::style::Modifier::BOLD),
                    Tone::Good => Style::default().fg(Color::Green),
                    Tone::Bad => Style::default().fg(Color::Red),
                };
                crate::app::wrap_text_lines(&sanitize_chrome_text(text), inner.width)
                    .into_iter()
                    .map(move |l| Line::from(Span::styled(l, style)))
            })
            .collect();
        let scroll = v
            .scroll
            .get()
            .min(lines.len().saturating_sub(usize::from(inner.height)));
        v.scroll.set(scroll);
        let shown: Vec<Line> = lines.into_iter().skip(scroll).collect();
        f.render_widget(Paragraph::new(shown), inner);
    }
}
