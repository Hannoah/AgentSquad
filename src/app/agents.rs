//! The Subagents popup (`H`): the Claude Code subagent files of this user
//! (`~/.claude/agents`) and of the selected project (`.claude/agents`). They
//! stay ordinary files; nothing here is stored or synced by squad.

use super::prompts::EditRequest;
use super::*;
use crate::config::atomic_write_bytes;
use std::{fs, path::Path, path::PathBuf};

const TEMPLATE: &str = "---\nname: \ndescription: \n---\n\n";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Scope {
    User,
    Project,
}

impl Scope {
    fn word(self) -> &'static str {
        match self {
            Scope::User => "user",
            Scope::Project => "proj",
        }
    }
}

pub(crate) struct AgentFile {
    pub(crate) scope: Scope,
    pub(crate) name: String,
    pub(crate) path: PathBuf,
    pub(crate) body: String,
}

pub(crate) struct AgentsView {
    pub(crate) user: PathBuf,
    /// None when no local project is selected.
    pub(crate) project: Option<PathBuf>,
    pub(crate) items: Vec<AgentFile>,
    pub(crate) sel: usize,
    top: std::cell::Cell<usize>,
    /// Clamped to the text by drawing.
    pub(crate) scroll: std::cell::Cell<usize>,
    pub(crate) confirm_delete: bool,
    /// Lists only names holding this.
    query: LineInput,
    typing: bool,
}

/// The `name:` of a subagent's front matter: what Claude Code calls it.
fn front_name(text: &str) -> Option<String> {
    let head = text
        .trim_start_matches('\u{feff}')
        .strip_prefix("---")?
        .split("\n---")
        .next()?;
    let value = head.lines().find_map(|l| l.strip_prefix("name:"))?;
    let value = value.trim().trim_matches(['"', '\'']);
    (!value.is_empty()).then(|| value.to_string())
}

/// Every `.md` file under `dir`, subfolders included, as Claude Code reads
/// them. Linked folders are not followed, so a loop cannot hang the popup.
fn scan(scope: Scope, dir: &Path, out: &mut Vec<AgentFile>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for e in entries.flatten() {
        let path = e.path();
        if e.file_type().is_ok_and(|t| t.is_dir()) {
            scan(scope, &path, out);
        } else if path.extension().is_some_and(|x| x == "md") {
            let Ok(body) = fs::read_to_string(&path) else {
                continue;
            };
            let name = front_name(&body).unwrap_or_else(|| {
                let stem = path.file_stem().unwrap_or_default();
                stem.to_string_lossy().into_owned()
            });
            out.push(AgentFile {
                scope,
                name,
                path,
                body,
            });
        }
    }
}

impl AgentsView {
    pub(crate) fn open(user: PathBuf, project: Option<PathBuf>) -> Self {
        let mut v = Self {
            user,
            project,
            items: Vec::new(),
            sel: 0,
            top: Default::default(),
            scroll: Default::default(),
            confirm_delete: false,
            query: LineInput::new(),
            typing: false,
        };
        v.reload(None);
        v
    }

    /// Reread both folders, picking `path` when it is there.
    pub(crate) fn reload(&mut self, path: Option<&Path>) {
        let mut items = Vec::new();
        scan(Scope::User, &self.user, &mut items);
        // A project at the home folder has only the one folder.
        if let Some(dir) = self.project.as_ref().filter(|d| **d != self.user) {
            scan(Scope::Project, dir, &mut items);
        }
        let q = self.query.as_str().to_lowercase();
        items.retain(|a| a.name.to_lowercase().contains(&q));
        items.sort_by_cached_key(|a| (a.scope != Scope::User, a.name.to_lowercase()));
        self.items = items;
        if let Some(at) = path.and_then(|p| self.items.iter().position(|a| a.path == p)) {
            self.sel = at;
        }
        self.sel = self.sel.min(self.items.len().saturating_sub(1));
        self.scroll.set(0);
        self.confirm_delete = false;
    }

    /// Reread, staying on the picked file.
    fn refresh(&mut self) {
        let path = self.current().map(|a| a.path.clone());
        self.reload(path.as_deref());
    }

    pub(crate) fn current(&self) -> Option<&AgentFile> {
        self.items.get(self.sel)
    }

    fn select(&mut self, i: usize) {
        self.sel = i.min(self.items.len().saturating_sub(1));
        self.scroll.set(0);
    }

    pub(crate) fn scroll_by(&mut self, delta: isize) {
        let next = (self.scroll.get() as isize + delta).max(0);
        self.scroll.set(next as usize);
    }

    pub(crate) fn wheel(&mut self, up: bool) {
        if !self.confirm_delete {
            self.select(if up {
                self.sel.saturating_sub(1)
            } else {
                self.sel + 1
            });
        }
    }

    pub(crate) fn typing(&self) -> bool {
        self.typing
    }

    /// The list row `row` lines below the top of the list was clicked.
    pub(crate) fn click(&mut self, row: usize) {
        let i = self.top.get() + row;
        if !self.confirm_delete && i < self.items.len() {
            self.select(i);
        }
    }

    /// Copy the picked file to the other scope. A file already there is the
    /// person's: never overwritten.
    fn copy(&mut self) -> Result<PathBuf, String> {
        let a = self.current().ok_or("Nothing to copy")?;
        let dir = match a.scope {
            Scope::User => self
                .project
                .as_ref()
                .ok_or("Select a local project first")?,
            Scope::Project => &self.user,
        };
        let to = dir.join(a.path.file_name().ok_or("Nothing to copy")?);
        // Read afresh: the list may be filtered.
        let mut there = Vec::new();
        scan(a.scope, dir, &mut there);
        if to.exists() || there.iter().any(|b| b.name == a.name) {
            return Err(format!("{} is already there; nothing copied", a.name));
        }
        atomic_write_bytes(&to, a.body.as_bytes(), false).map_err(|e| format!("{e:#}"))?;
        Ok(to)
    }

    /// Rename out of the way: Claude Code reads only `.md`, so the text stays
    /// on disk without being loaded.
    fn delete(&self) -> Result<PathBuf, String> {
        let a = self.current().ok_or("Nothing to delete")?;
        let mut to = a.path.with_extension("md.deleted");
        let mut n = 1;
        while to.exists() {
            n += 1;
            to = a.path.with_extension(format!("md.deleted{n}"));
        }
        fs::rename(&a.path, &to).map_err(|e| e.to_string())?;
        Ok(to)
    }
}

/// Store what the editor returned. An existing file is written only if it
/// still holds what the editor started from.
fn store(request: &EditRequest, target: &Path, text: &str) -> Result<PathBuf, String> {
    let new = request.text == TEMPLATE;
    let path = if new {
        let name = front_name(text).ok_or("Give it a name:")?;
        crate::config::check_name(
            "Subagent",
            &name,
            &['-', '_'],
            "a letter or digit",
            "letters, digits, -, or _",
        )?;
        let described = text.lines().any(|l| {
            l.strip_prefix("description:")
                .is_some_and(|v| !v.trim().is_empty())
        });
        if !described {
            return Err("Give it a description:".into());
        }
        let path = target.join(format!("{name}.md"));
        let mut others = Vec::new();
        scan(Scope::User, target, &mut others);
        // Claude Code loads only one of two with the same name.
        if path.exists() || others.iter().any(|a| a.name == name) {
            return Err(format!("{name} is already there"));
        }
        path
    } else {
        if fs::read_to_string(target).ok().as_deref() != Some(request.text.as_str()) {
            return Err("The file changed while you were editing".into());
        }
        // Write through a link rather than replace it with a plain file.
        fs::canonicalize(target).map_err(|e| e.to_string())?
    };
    atomic_write_bytes(&path, text.as_bytes(), false).map_err(|e| format!("{e:#}"))?;
    Ok(if new { path } else { target.to_path_buf() })
}

impl App {
    pub(super) fn open_agents(&mut self) {
        let Some(home) = home_dir_string().map(PathBuf::from) else {
            self.set_message("Subagents: no home folder".to_string(), Notice::Error);
            return;
        };
        let project = self
            .order
            .get(self.selected)
            .map(|&pi| &self.cfg.projects[pi].path)
            .filter(|p| remote(p).is_none())
            .map(|p| p.join(".claude").join("agents"));
        self.agents = Some(AgentsView::open(
            home.join(".claude").join("agents"),
            project,
        ));
    }

    pub(super) fn key_agents(&mut self, k: KeyEvent) {
        self.dirty = true;
        let Some(v) = self.agents.as_mut() else {
            return;
        };
        if v.confirm_delete {
            v.confirm_delete = false;
            if k.code == KeyCode::Char('y') {
                let done = v.delete();
                v.reload(None);
                match done {
                    Ok(to) => self.set_message(
                        format!("Deleted; the text is in {}", to.display()),
                        Notice::Info,
                    ),
                    Err(e) => self.set_message(e, Notice::Error),
                }
            }
            return;
        }
        if v.typing {
            match k.code {
                KeyCode::Esc => {
                    v.typing = false;
                    v.query = LineInput::new();
                    v.refresh();
                }
                KeyCode::Enter => v.typing = false,
                KeyCode::Up => v.select(v.sel.saturating_sub(1)),
                KeyCode::Down => v.select(v.sel + 1),
                _ => {
                    if v.query.edit_key(k) == Some(true) {
                        v.refresh();
                    }
                }
            }
            return;
        }
        match k.code {
            KeyCode::Esc if !v.query.as_str().is_empty() => {
                v.query = LineInput::new();
                v.refresh();
            }
            KeyCode::Char('/') => v.typing = true,
            KeyCode::Esc | KeyCode::Char('q') | KeyCode::Char('H') => self.agents = None,
            KeyCode::Up | KeyCode::Char('k') => v.select(v.sel.saturating_sub(1)),
            KeyCode::Down | KeyCode::Char('j') => v.select(v.sel + 1),
            KeyCode::PageUp | KeyCode::Char('K') => v.scroll_by(-8),
            KeyCode::PageDown | KeyCode::Char('J') => v.scroll_by(8),
            KeyCode::Char('d') if v.current().is_some() => v.confirm_delete = true,
            KeyCode::Char(c @ ('n' | 'N')) => {
                let dir = if c == 'n' {
                    Some(v.user.clone())
                } else {
                    v.project.clone()
                };
                let Some(dir) = dir else {
                    self.set_message("Select a local project first".to_string(), Notice::Error);
                    return;
                };
                // Or the new one could be filtered out of the list.
                v.query = LineInput::new();
                v.refresh();
                self.edit_request = Some(EditRequest {
                    id: "subagent".into(),
                    text: TEMPLATE.into(),
                    agent: Some(dir),
                });
            }
            KeyCode::Char('e') => {
                // Claude may have changed it since the popup opened.
                v.refresh();
                if let Some(a) = v.current() {
                    self.edit_request = Some(EditRequest {
                        id: "subagent".into(),
                        text: a.body.clone(),
                        agent: Some(a.path.clone()),
                    });
                }
            }
            KeyCode::Char('c') => {
                v.refresh();
                match v.copy() {
                    Ok(to) => {
                        v.reload(Some(&to));
                        self.set_message(format!("Copied to {}", to.display()), Notice::Info);
                    }
                    Err(e) => self.set_message(e, Notice::Error),
                }
            }
            _ => {}
        }
    }

    /// A paste while the popup is open: into the search, else nowhere.
    pub(super) fn paste_agents(&mut self, data: &str) -> bool {
        let Some(v) = self.agents.as_mut() else {
            return false;
        };
        if v.typing {
            for ch in data.chars().filter(|&c| c != '\r' && c != '\n') {
                v.query.insert(ch);
            }
            v.refresh();
        }
        true
    }

    /// The editor's result for a subagent file. The temp file is kept
    /// whenever the text could not be stored.
    pub(super) fn finish_agent_edit(
        &mut self,
        request: &EditRequest,
        target: &Path,
        text: String,
        temp: &Path,
    ) {
        if text == request.text {
            self.set_message("Nothing changed".to_string(), Notice::Info);
        } else {
            match store(request, target, &text) {
                Ok(path) => {
                    self.set_message(format!("Saved {}", path.display()), Notice::Info);
                    if let Some(v) = self.agents.as_mut() {
                        v.reload(Some(&path));
                    }
                }
                Err(e) => {
                    let kept = temp.display();
                    self.set_message(format!("{e}; your text is in {kept}"), Notice::Error);
                    return;
                }
            }
        }
        let _ = fs::remove_file(temp);
    }

    pub(super) fn draw_agents(&self, f: &mut Frame) {
        let Some(v) = &self.agents else {
            return;
        };
        let popup = history_popup(f.area());
        f.render_widget(ratatui::widgets::Clear, popup);
        let hints: &[(&str, &str)] = if v.confirm_delete {
            &[("y", "delete"), ("Esc", "keep")]
        } else if v.typing {
            &[("Enter", "keep"), ("Esc", "clear")]
        } else {
            &[
                ("/", "find"),
                ("e", "edit"),
                ("n/N", "new user/proj"),
                ("c", "copy"),
                ("d", "delete"),
                ("Esc", "close"),
            ]
        };
        let block = Block::default()
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .title(Line::from(Span::styled(
                match v.query.as_str() {
                    q if v.typing || !q.is_empty() => {
                        format!(" Subagents ({}) /{q} ", v.items.len())
                    }
                    _ => format!(" Subagents ({}) ", v.items.len()),
                },
                Style::default()
                    .fg(Color::Cyan)
                    .add_modifier(ratatui::style::Modifier::BOLD),
            )))
            .title_bottom(
                popup_footer_line(hints, usize::from(popup.width.saturating_sub(4)))
                    .right_aligned(),
            );
        f.render_widget(block, popup);
        let (left, right) = history_cols(popup);
        let rows = usize::from(left.height).max(1);
        let top = keep_visible(v.top.get(), v.sel, rows);
        v.top.set(top);
        let list: Vec<Line> = v
            .items
            .iter()
            .enumerate()
            .skip(top)
            .take(rows)
            .map(|(i, a)| {
                let style = if i == v.sel {
                    Style::default()
                        .bg(Color::Cyan)
                        .fg(Color::Black)
                        .add_modifier(ratatui::style::Modifier::BOLD)
                } else {
                    Style::default()
                };
                let label = fit(
                    &sanitize_chrome_line(&format!("{} {}", a.scope.word(), a.name)),
                    usize::from(left.width).saturating_sub(1),
                );
                Line::from(Span::styled(label, style))
            })
            .collect();
        f.render_widget(Paragraph::new(list), left);

        let text = match v.current() {
            Some(a) => {
                let ask = if v.confirm_delete {
                    "Delete this subagent? (y/Esc)\n"
                } else {
                    ""
                };
                format!("{ask}{}\n\n{}", a.path.display(), a.body)
            }
            None if !v.query.as_str().is_empty() => "No match. Esc clears.".to_string(),
            None => "No subagents yet. Press n to write one.".to_string(),
        };
        let lines = crate::app::wrap_text_lines(
            &sanitize_chrome_text(&text),
            right.width.saturating_sub(1),
        );
        // A question is at the top and must stay visible.
        let scroll = if v.confirm_delete {
            0
        } else {
            v.scroll.get().min(lines.len().saturating_sub(1))
        };
        v.scroll.set(scroll);
        let shown: Vec<Line> = lines.into_iter().skip(scroll).map(Line::from).collect();
        f.render_widget(
            Paragraph::new(shown).block(Block::default().borders(Borders::LEFT)),
            right,
        );
    }
}
