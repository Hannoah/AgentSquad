//! Command palette (`:`): find a manager action by name and run it, so the
//! growing set of one-letter keys need not be memorized.

use super::*;

/// One palette entry: what it does, the key it replays, the key's label.
pub(crate) struct PaletteItem {
    pub(crate) label: &'static str,
    pub(crate) key: KeyCode,
    pub(crate) key_label: &'static str,
}

const fn item(label: &'static str, key: KeyCode, key_label: &'static str) -> PaletteItem {
    PaletteItem {
        label,
        key,
        key_label,
    }
}

/// Every manager action the palette offers, in the order shown unfiltered.
pub(crate) const PALETTE_ITEMS: &[PaletteItem] = &[
    item("Open session (start if stopped)", KeyCode::Enter, "Enter"),
    item("Send message", KeyCode::Char('m'), "m"),
    item("Quick reply to a waiting agent", KeyCode::Char('w'), "w"),
    item("Next project needing attention", KeyCode::Tab, "Tab"),
    item("Toggle attention sort", KeyCode::Char('t'), "t"),
    item("Toggle split view", KeyCode::Char('\\'), "\\"),
    item("Toggle zoom", KeyCode::Char('z'), "z"),
    item("Collapse or expand sidebar", KeyCode::Char('['), "["),
    item("Add project", KeyCode::Char('a'), "a"),
    item("Edit project", KeyCode::Char('e'), "e"),
    item("Pin or unpin project", KeyCode::Char('f'), "f"),
    item("New worktree agent (git worktree)", KeyCode::Char('W'), "W"),
    item("Merge worktree agent back", KeyCode::Char('J'), "J"),
    item("Set commander (reports to)", KeyCode::Char('u'), "u"),
    item("Order everyone under a commander", KeyCode::Char('o'), "o"),
    item("Brief the agent on .squad/", KeyCode::Char('b'), "b"),
    item("History (work log, SITREPs)", KeyCode::Char('h'), "h"),
    item("Git status and diff", KeyCode::Char('g'), "g"),
    item("Filter projects", KeyCode::Char('/'), "/"),
    item("Find in this session", KeyCode::Char('F'), "F"),
    item("Find in all sessions", KeyCode::Char('G'), "G"),
    item("Stop session", KeyCode::Char('s'), "s"),
    item("Restart session", KeyCode::Char('r'), "r"),
    item("Start all stopped", KeyCode::Char('S'), "S"),
    item("Remove project", KeyCode::Char('d'), "d"),
    item("Memory monitor", KeyCode::Char('M'), "M"),
    item("Environment variables", KeyCode::Char('E'), "E"),
    item("Skills", KeyCode::Char('K'), "K"),
    item("Tools (MCP, CLI)", KeyCode::Char('T'), "T"),
    item("References", KeyCode::Char('R'), "R"),
    item("Lessons", KeyCode::Char('L'), "L"),
    item("LLM models", KeyCode::Char('O'), "O"),
    item("Servers (ssh)", KeyCode::Char('V'), "V"),
    item("Install found update", KeyCode::Char('U'), "U"),
    item("Help", KeyCode::Char('?'), "?"),
    item("Quit", KeyCode::Char('q'), "q"),
];

/// Rows of matches the palette shows at once.
pub(crate) const PALETTE_ROWS: usize = 12;

/// The open palette: what is typed and which match is highlighted.
pub(crate) struct Palette {
    pub(crate) query: LineInput,
    pub(crate) sel: usize,
}

/// Indexes of `PALETTE_ITEMS` matching `query`: every word must appear in
/// the label (any case), labels starting with the first word ranked first.
/// An empty query lists everything.
pub(crate) fn palette_matches(query: &str) -> Vec<usize> {
    let q = query.to_lowercase();
    let words: Vec<&str> = q.split_whitespace().collect();
    let mut hits: Vec<(bool, usize)> = PALETTE_ITEMS
        .iter()
        .enumerate()
        .filter_map(|(i, it)| {
            let label = it.label.to_lowercase();
            let key = it.key_label.to_lowercase();
            let ok = words.iter().all(|w| label.contains(w)) || (words.len() == 1 && key == q);
            ok.then(|| {
                let starts = words.first().is_some_and(|w| label.starts_with(w));
                (!starts, i)
            })
        })
        .collect();
    hits.sort();
    hits.into_iter().map(|(_, i)| i).collect()
}

impl App {
    /// `:` opens the palette over the manager.
    pub(crate) fn open_palette(&mut self) {
        self.palette = Some(Palette {
            query: LineInput::new(),
            sel: 0,
        });
    }

    pub(crate) fn key_palette(&mut self, k: KeyEvent, rows: u16, cols: u16) {
        let Some(p) = self.palette.as_mut() else {
            return;
        };
        let n = palette_matches(&p.query.as_str()).len();
        match k.code {
            KeyCode::Esc => self.palette = None,
            KeyCode::Down => p.sel = if n == 0 { 0 } else { (p.sel + 1) % n },
            KeyCode::Up => p.sel = if n == 0 { 0 } else { (p.sel + n - 1) % n },
            KeyCode::Enter => {
                let hit = palette_matches(&p.query.as_str()).get(p.sel).copied();
                self.palette = None;
                if let Some(i) = hit {
                    // Replayed as the manager key, so it behaves exactly the same.
                    let key = KeyEvent::new(PALETTE_ITEMS[i].key, KeyModifiers::NONE);
                    self.key_manager_or_confirm(key, rows, cols);
                }
            }
            _ => {
                if p.query.edit_key(k) == Some(true) {
                    p.sel = 0;
                }
            }
        }
    }

    pub(crate) fn draw_palette(&self, f: &mut Frame) {
        let Some(p) = &self.palette else {
            return;
        };
        let query = p.query.as_str();
        let hits = palette_matches(&query);
        let top = p.sel.saturating_sub(PALETTE_ROWS - 1);
        let mut lines = vec![
            Line::from(vec![
                Span::styled(
                    ": ",
                    Style::default()
                        .fg(Color::Cyan)
                        .add_modifier(ratatui::style::Modifier::BOLD),
                ),
                Span::raw(query.to_string()),
                Span::styled("█", Style::default().fg(Color::DarkGray)),
            ]),
            Line::from(""),
        ];
        if hits.is_empty() {
            lines.push(Line::from(Span::styled(
                "No matching action",
                Style::default().fg(Color::DarkGray),
            )));
        }
        for (row, &i) in hits.iter().enumerate().skip(top).take(PALETTE_ROWS) {
            let it = &PALETTE_ITEMS[i];
            let style = if row == p.sel {
                selected_row_style()
            } else {
                Style::default()
            };
            lines.push(Line::from(vec![
                Span::styled(format!(" {:<38}", it.label), style),
                Span::styled(
                    format!("{:>6} ", it.key_label),
                    style
                        .fg(Color::Cyan)
                        .add_modifier(ratatui::style::Modifier::BOLD),
                ),
            ]));
        }
        lines.push(Line::from(""));
        lines.push(Line::from(hint_spans(&[
            ("↑↓", "pick"),
            ("Enter", "runs"),
            ("Esc", "closes"),
        ])));
        draw::modal(f, "Commands", Color::Cyan, lines);
    }
}
