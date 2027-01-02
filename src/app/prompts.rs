//! The Prompts popup (`P`): list on the left, text on the right, with
//! history, variables, copy, send and editing in the user's own editor.

use super::*;
use crate::prompts::{self, Prompt};

/// A prompt waiting to be opened in the external editor by the main loop.
pub(crate) struct EditRequest {
    pub(crate) id: String,
    /// The text the editor starts with.
    pub(crate) text: String,
    /// Set for a subagent: its file, or the folder a new one goes into.
    pub(crate) agent: Option<std::path::PathBuf>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum PromptUse {
    Copy,
    Send,
}

pub(crate) enum PromptMode {
    List,
    /// Earlier versions of the picked prompt.
    History {
        versions: Vec<(u64, Prompt)>,
        sel: usize,
    },
    /// Filling `{name}` variables before copying or sending.
    Vars {
        then: PromptUse,
        names: Vec<String>,
        values: Vec<LineInput>,
        at: usize,
    },
    ConfirmDelete,
    /// A many-line prompt going to a program without bracketed paste.
    /// `back` is where Esc or a refused send returns, typed values intact.
    ConfirmLines {
        body: String,
        back: Box<PromptMode>,
    },
}

/// `body` with the typed values in: what the preview shows and Enter sends.
pub(crate) fn filled(body: &str, names: &[String], values: &[LineInput]) -> String {
    let values = names
        .iter()
        .cloned()
        .zip(values.iter().map(LineInput::as_str))
        .collect();
    prompts::fill(body, &values)
}

pub(crate) struct PromptView {
    dir: std::path::PathBuf,
    pub(crate) items: Vec<Prompt>,
    /// Indices into `items` that match the search.
    pub(crate) view: Vec<usize>,
    pub(crate) query: LineInput,
    pub(crate) typing: bool,
    pub(crate) sel: usize,
    pub(crate) top: std::cell::Cell<usize>,
    /// Clamped to the text by drawing, like `top`.
    pub(crate) scroll: std::cell::Cell<u16>,
    pub(crate) mode: PromptMode,
}

impl PromptView {
    pub(crate) fn open(dir: std::path::PathBuf) -> Result<Self> {
        let mut v = Self {
            items: prompts::load_all(&dir)?,
            dir,
            view: Vec::new(),
            query: LineInput::new(),
            typing: false,
            sel: 0,
            top: Default::default(),
            scroll: Default::default(),
            mode: PromptMode::List,
        };
        v.refilter();
        Ok(v)
    }

    pub(crate) fn current(&self) -> Option<&Prompt> {
        self.view.get(self.sel).and_then(|&i| self.items.get(i))
    }

    pub(crate) fn refilter(&mut self) {
        let q = self.query.as_str().to_lowercase();
        self.view = (0..self.items.len())
            .filter(|&i| {
                let p = &self.items[i];
                q.is_empty()
                    || p.title.to_lowercase().contains(&q)
                    || p.body.to_lowercase().contains(&q)
                    || p.tags.iter().any(|t| t.to_lowercase().contains(&q))
            })
            .collect();
        self.sel = self.sel.min(self.view.len().saturating_sub(1));
        self.scroll.set(0);
    }

    /// Reread the folder, keeping `id` (or the current one) picked.
    pub(crate) fn reload(&mut self, id: Option<&str>) {
        let keep = id
            .map(String::from)
            .or_else(|| self.current().map(|p| p.id.clone()));
        if let Ok(items) = prompts::load_all(&self.dir) {
            self.items = items;
        }
        self.refilter();
        match keep
            .as_ref()
            .and_then(|id| self.view.iter().position(|&i| self.items[i].id == *id))
        {
            Some(pos) => self.sel = pos,
            // The picked prompt is gone: no pending question may move on to
            // another one.
            None => self.mode = PromptMode::List,
        }
    }

    fn select(&mut self, i: usize) {
        self.sel = i.min(self.view.len().saturating_sub(1));
        self.scroll.set(0);
    }

    /// The list row `row` lines below the top of the list was clicked.
    pub(crate) fn click(&mut self, row: usize) {
        let i = self.top.get() + row;
        if matches!(self.mode, PromptMode::List) && i < self.view.len() {
            self.select(i);
        }
    }

    pub(crate) fn scroll_by(&mut self, delta: isize) {
        let next = (self.scroll.get() as isize + delta).clamp(0, u16::MAX as isize);
        self.scroll.set(next as u16);
    }

    pub(crate) fn wants_text(&self) -> bool {
        self.typing || matches!(self.mode, PromptMode::Vars { .. })
    }
}

/// Synced and imported text is not trusted with the terminal.
fn clean(text: &str) -> String {
    text.chars()
        .filter(|&c| !c.is_control() || c == '\n' || c == '\t')
        .collect()
}

impl App {
    pub(super) fn open_prompts(&mut self) {
        match prompts::dir().and_then(PromptView::open) {
            Ok(v) => self.prompts = Some(v),
            Err(e) => self.set_message(format!("Prompts: {e:#}"), Notice::Error),
        }
    }

    pub(crate) fn key_prompts(&mut self, k: KeyEvent) {
        self.dirty = true;
        let Some(mut v) = self.prompts.take() else {
            return;
        };
        if self.prompt_key(&mut v, k) {
            self.prompts = Some(v);
        }
    }

    /// Handle one key; false closes the popup.
    fn prompt_key(&mut self, v: &mut PromptView, k: KeyEvent) -> bool {
        if v.typing {
            match k.code {
                KeyCode::Enter => v.typing = false,
                KeyCode::Esc => {
                    v.typing = false;
                    v.query.clear();
                    v.refilter();
                }
                KeyCode::Up => v.select(v.sel.saturating_sub(1)),
                KeyCode::Down => v.select(v.sel + 1),
                _ => {
                    if v.query.edit_key(k) == Some(true) {
                        v.sel = 0;
                        v.refilter();
                    }
                }
            }
            return true;
        }
        if let PromptMode::Vars {
            then,
            names,
            values,
            at,
        } = &mut v.mode
        {
            // Any other key is about the fields: show the active one again.
            if !matches!(k.code, KeyCode::PageUp | KeyCode::PageDown) {
                v.scroll.set(0);
            }
            match k.code {
                KeyCode::Esc => v.mode = PromptMode::List,
                KeyCode::Up | KeyCode::BackTab => *at = at.saturating_sub(1),
                KeyCode::Down | KeyCode::Tab => *at = (*at + 1).min(names.len() - 1),
                // A long preview reaches past the popup.
                KeyCode::PageDown => v.scroll_by(8),
                KeyCode::PageUp => v.scroll_by(-8),
                KeyCode::Enter if *at + 1 < names.len() => *at += 1,
                KeyCode::Enter => {
                    let then = *then;
                    let back = std::mem::replace(&mut v.mode, PromptMode::List);
                    let body = match (&back, v.current()) {
                        (PromptMode::Vars { names, values, .. }, Some(p)) => {
                            Some(filled(&p.body, names, values))
                        }
                        _ => None,
                    };
                    if let Some(body) = body {
                        return self.use_prompt(v, then, body, back);
                    }
                }
                _ => {
                    values[*at].edit_key(k);
                }
            }
            return true;
        }
        let k = hotkey_event(k);
        match &mut v.mode {
            PromptMode::Vars { .. } => {}
            PromptMode::ConfirmDelete => {
                if k.code == KeyCode::Char('y') {
                    if let Some(id) = v.current().map(|p| p.id.clone()) {
                        match prompts::delete(&v.dir, &id) {
                            Ok(()) => {
                                self.set_message(
                                    "Prompt moved to prompts/.trash".to_string(),
                                    Notice::Info,
                                );
                                self.remind_unsent();
                            }
                            Err(e) => self.set_message(format!("{e:#}"), Notice::Error),
                        }
                        v.reload(None);
                    }
                }
                v.mode = PromptMode::List;
            }
            // Reading the rest of the text must not answer the question.
            PromptMode::ConfirmLines { .. } if k.code == KeyCode::PageDown => v.scroll_by(8),
            PromptMode::ConfirmLines { .. } if k.code == KeyCode::PageUp => v.scroll_by(-8),
            PromptMode::ConfirmLines { body, back } => {
                let body = std::mem::take(body);
                let back = std::mem::replace(&mut **back, PromptMode::List);
                if k.code == KeyCode::Char('y') && self.send_prompt(&body, true) {
                    return false;
                }
                v.scroll.set(0);
                v.mode = back;
            }
            PromptMode::History { versions, sel } => match k.code {
                KeyCode::Esc | KeyCode::Char('h') | KeyCode::Char('q') => v.mode = PromptMode::List,
                KeyCode::Up | KeyCode::Char('k') => {
                    *sel = sel.saturating_sub(1);
                    v.scroll.set(0);
                }
                KeyCode::Down | KeyCode::Char('j') => {
                    *sel = (*sel + 1).min(versions.len().saturating_sub(1));
                    v.scroll.set(0);
                }
                KeyCode::PageDown | KeyCode::Char('J') => v.scroll_by(8),
                KeyCode::PageUp | KeyCode::Char('K') => v.scroll_by(-8),
                KeyCode::Char('r') => {
                    if let Some((_, old)) = versions.get(*sel) {
                        match prompts::save(&v.dir, old) {
                            Ok(_) => {
                                self.set_message("Version restored".to_string(), Notice::Info);
                                self.remind_unsent();
                            }
                            Err(e) => self.set_message(format!("{e:#}"), Notice::Error),
                        }
                    }
                    v.mode = PromptMode::List;
                    v.reload(None);
                }
                _ => {}
            },
            PromptMode::List => match k.code {
                KeyCode::Esc if !v.query.is_empty() => {
                    v.query.clear();
                    v.refilter();
                }
                KeyCode::Esc | KeyCode::Char('q') | KeyCode::Char('P') => return false,
                KeyCode::Up | KeyCode::Char('k') => v.select(v.sel.saturating_sub(1)),
                KeyCode::Down | KeyCode::Char('j') => v.select(v.sel + 1),
                KeyCode::Home => v.select(0),
                KeyCode::End => v.select(usize::MAX),
                KeyCode::PageDown | KeyCode::Char('J') => v.scroll_by(8),
                KeyCode::PageUp | KeyCode::Char('K') => v.scroll_by(-8),
                KeyCode::Char('/') => v.typing = true,
                KeyCode::Char('n') => {
                    let p = Prompt {
                        id: prompts::new_id(),
                        ..Prompt::default()
                    };
                    self.edit_request = Some(EditRequest {
                        id: p.id,
                        text: String::new(),
                        agent: None,
                    });
                }
                KeyCode::Char('e') => {
                    if let Some(p) = v.current() {
                        self.edit_request = Some(EditRequest {
                            id: p.id.clone(),
                            text: prompts::render(p),
                            agent: None,
                        });
                    }
                }
                KeyCode::Char('d') if v.current().is_some() => v.mode = PromptMode::ConfirmDelete,
                KeyCode::Char('h') => {
                    if let Some(p) = v.current() {
                        let versions = prompts::history(&v.dir, &p.id);
                        if versions.is_empty() {
                            self.set_message("No earlier version yet".to_string(), Notice::Info);
                        } else {
                            v.scroll.set(0);
                            v.mode = PromptMode::History { versions, sel: 0 };
                        }
                    }
                }
                KeyCode::Char('s') => self.start_sync_from_vault(),
                KeyCode::Char('y') | KeyCode::Enter => {
                    let then = if k.code == KeyCode::Enter {
                        PromptUse::Send
                    } else {
                        PromptUse::Copy
                    };
                    if let Some(body) = v.current().map(|p| p.body.clone()) {
                        let names = prompts::variables(&body);
                        if names.is_empty() {
                            // Still filled: `{{name}}` is unescaped.
                            let body = filled(&body, &[], &[]);
                            return self.use_prompt(v, then, body, PromptMode::List);
                        }
                        v.scroll.set(0);
                        v.mode = PromptMode::Vars {
                            then,
                            values: names.iter().map(|_| LineInput::new()).collect(),
                            names,
                            at: 0,
                        };
                    }
                }
                _ => {}
            },
        }
        true
    }

    /// Copy or send `body`; false closes the popup. `back` is the mode to
    /// stay in when it does not go.
    fn use_prompt(
        &mut self,
        v: &mut PromptView,
        then: PromptUse,
        body: String,
        back: PromptMode,
    ) -> bool {
        if then == PromptUse::Copy {
            match crate::sys::set_clipboard(&body) {
                Ok(()) => {
                    self.set_message("Prompt copied".to_string(), Notice::Info);
                    v.mode = PromptMode::List;
                }
                Err(e) => {
                    self.set_message(e, Notice::Error);
                    v.mode = back;
                }
            }
            return true;
        }
        let running = self.order.get(self.selected).and_then(|&pi| {
            self.sessions
                .get(pi)
                .and_then(Option::as_ref)
                .filter(|s| s.status.is_running())
        });
        // With nothing running, `send_prompt` says so.
        let one_line_each = running.is_some_and(|s| !s.parser.screen().bracketed_paste());
        if clean(&body).contains('\n') && one_line_each {
            let back = Box::new(back);
            v.scroll.set(0);
            v.mode = PromptMode::ConfirmLines { body, back };
            return true;
        }
        if self.send_prompt(&body, false) {
            return false;
        }
        v.mode = back;
        true
    }

    /// Type `body` and Enter into the selected project's session. Returns
    /// whether it went.
    fn send_prompt(&mut self, body: &str, confirmed: bool) -> bool {
        let Some(&pi) = self.order.get(self.selected) else {
            self.set_message("No project selected".to_string(), Notice::Warn);
            return false;
        };
        let name = self.cfg.projects[pi].name.clone();
        let live = self
            .sessions
            .get_mut(pi)
            .and_then(Option::as_mut)
            .filter(|s| s.status.is_running());
        let Some(s) = live else {
            self.set_message(
                format!("{name} is not running; start it first"),
                Notice::Warn,
            );
            return false;
        };
        // The Enter that ends a prompt would answer an approval dialog.
        if s.phase() == AgentPhase::NeedsInput {
            self.set_message(
                format!("{name} is waiting for your answer; answer it first"),
                Notice::Warn,
            );
            return false;
        }
        let bracketed = s.parser.screen().bracketed_paste();
        if clean(body).contains('\n') && !bracketed && !confirmed {
            return false;
        }
        s.scroll_live();
        // Enter on its own: the history recorder reads the paste and the key
        // apart.
        let bytes = paste_bytes(&clean(body), bracketed);
        match s.input(&bytes).and_then(|()| s.input(b"\r")) {
            Ok(()) => {
                self.set_message(format!("Prompt sent to {name}"), Notice::Info);
                true
            }
            Err(e) => {
                self.set_message(e.to_string(), Notice::Error);
                false
            }
        }
    }

    /// Text pasted while the popup is open.
    pub(crate) fn paste_prompts(&mut self, data: &str) -> bool {
        let Some(v) = self.prompts.as_mut() else {
            return false;
        };
        let typing = v.typing;
        if !typing && matches!(v.mode, PromptMode::List) {
            self.add_pasted(data);
            return true;
        }
        let input = match &mut v.mode {
            _ if typing => Some(&mut v.query),
            PromptMode::Vars { values, at, .. } => values.get_mut(*at),
            _ => None,
        };
        if let Some(input) = input {
            // A variable keeps its line breaks; the search is one line, where
            // a break becomes a space, not nothing.
            let text = data.replace("\r\n", "\n").replace('\r', "\n");
            let text = if typing {
                text.replace('\n', " ")
            } else {
                text.trim_end_matches('\n').to_string()
            };
            let text = text.replace('\t', " ");
            for ch in text.chars().filter(|&c| c == '\n' || !c.is_control()) {
                input.insert(ch);
            }
            if typing {
                v.refilter();
            }
            self.dirty = true;
        }
        true
    }

    /// Text pasted on the list is a new prompt, titled by its first line.
    fn add_pasted(&mut self, data: &str) {
        // Terminals often send a pasted line break as CR.
        let text = clean(&data.replace("\r\n", "\n").replace('\r', "\n"));
        let p = prompts::parse(&prompts::new_id(), &text);
        if p.body.trim().is_empty() {
            return;
        }
        let Some(v) = self.prompts.as_mut() else {
            return;
        };
        self.dirty = true;
        match prompts::save(&v.dir, &p) {
            Ok(_) => {
                v.query.clear();
                v.reload(Some(&p.id));
                self.set_message(format!("Saved {}", p.title), Notice::Info);
                self.offer_sync();
                self.remind_unsent();
            }
            Err(e) => self.set_message(format!("{e:#}"), Notice::Error),
        }
    }

    /// Take the editor's result: save it, or say why not. `done` is the text
    /// and its temp file, None when the editor failed.
    pub(crate) fn finish_edit(
        &mut self,
        request: &EditRequest,
        done: Option<(String, std::path::PathBuf)>,
    ) {
        self.dirty = true;
        let Some((text, temp)) = done else {
            return;
        };
        if let Some(target) = &request.agent {
            self.finish_agent_edit(request, target, text, &temp);
            return;
        }
        let p = prompts::parse(&request.id, &text);
        if text == request.text {
            self.set_message("Nothing changed".to_string(), Notice::Info);
        } else if p.body.trim().is_empty() {
            self.set_message("Empty prompt; nothing saved".to_string(), Notice::Warn);
        } else {
            match prompts::dir().and_then(|d| prompts::save(&d, &p)) {
                Ok(_) => {
                    self.set_message(format!("Saved {}", p.title), Notice::Info);
                    if request.text.is_empty() {
                        // A search would hide the new one.
                        if let Some(v) = self.prompts.as_mut() {
                            v.query.clear();
                        }
                        self.offer_sync();
                    }
                    self.remind_unsent();
                }
                Err(e) => {
                    let kept = temp.display();
                    self.set_message(format!("{e:#}; your text is in {kept}"), Notice::Error);
                    return;
                }
            }
        }
        let _ = std::fs::remove_file(temp);
        if let Some(v) = self.prompts.as_mut() {
            v.reload(Some(&request.id));
        }
    }
}
