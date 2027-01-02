//! Command palette (`:`): find a manager action by name and run it, so the
//! growing set of one-letter keys need not be memorized.

use super::*;

/// One palette entry: what it does, the key it replays, the key's label, and category.
pub(crate) struct PaletteItem {
    pub(crate) label: &'static str,
    pub(crate) key: KeyCode,
    pub(crate) key_label: &'static str,
    pub(crate) cat: &'static str,
}

const fn item(
    label: &'static str,
    key: KeyCode,
    key_label: &'static str,
    cat: &'static str,
) -> PaletteItem {
    PaletteItem {
        label,
        key,
        key_label,
        cat,
    }
}

/// Every manager action the palette offers, in the order shown unfiltered.
pub(crate) const PALETTE_ITEMS: &[PaletteItem] = &[
    item(
        "Open session (start if stopped)",
        KeyCode::Enter,
        "Enter",
        "Session",
    ),
    item("Send message", KeyCode::Char('m'), "m", "Session"),
    item(
        "Quick reply to a waiting agent",
        KeyCode::Char('w'),
        "w",
        "Agent",
    ),
    item(
        "Next project needing attention",
        KeyCode::Tab,
        "Tab",
        "View",
    ),
    item("Toggle attention sort", KeyCode::Char('t'), "t", "View"),
    item("Toggle zoom", KeyCode::Char('z'), "z", "View"),
    item(
        "Collapse or expand sidebar",
        KeyCode::Char('['),
        "[",
        "View",
    ),
    item("Add project", KeyCode::Char('a'), "a", "Session"),
    item("Edit project", KeyCode::Char('e'), "e", "Session"),
    item(
        "Toggle auto-restart on crash",
        KeyCode::Char('A'),
        "A",
        "Session",
    ),
    item("Pin or unpin project", KeyCode::Char('f'), "f", "View"),
    item(
        "New worktree agent (git worktree)",
        KeyCode::Char('W'),
        "W",
        "Agent",
    ),
    item(
        "Merge worktree agent back",
        KeyCode::Char('J'),
        "J",
        "Agent",
    ),
    item(
        "Set commander (reports to)",
        KeyCode::Char('u'),
        "u",
        "Agent",
    ),
    item(
        "Order everyone under a commander",
        KeyCode::Char('o'),
        "o",
        "Agent",
    ),
    item(
        "Brief the agent on .squad/",
        KeyCode::Char('b'),
        "b",
        "Agent",
    ),
    item(
        "History (work log, SITREPs)",
        KeyCode::Char('h'),
        "h",
        "View",
    ),
    item("Git status and diff", KeyCode::Char('g'), "g", "View"),
    item("Filter projects", KeyCode::Char('/'), "/", "View"),
    item("Find in this session", KeyCode::Char('F'), "F", "View"),
    item("Find in all sessions", KeyCode::Char('G'), "G", "View"),
    item("Stop session", KeyCode::Char('s'), "s", "Session"),
    item("Restart session", KeyCode::Char('r'), "r", "Session"),
    item("Start all stopped", KeyCode::Char('S'), "S", "Session"),
    item("Remove project", KeyCode::Char('d'), "d", "Session"),
    item("Memory monitor", KeyCode::Char('M'), "M", "System"),
    item("Sync status", KeyCode::Char('Y'), "Y", "System"),
    item("Usage", KeyCode::Char('Q'), "Q", "System"),
    item("Doctor", KeyCode::Char('D'), "D", "System"),
    item("Secrets", KeyCode::Char('E'), "E", "Vault"),
    item("Skills", KeyCode::Char('K'), "K", "Vault"),
    item("MCP Servers", KeyCode::Char('T'), "T", "Vault"),
    item("Plugins", KeyCode::Char('B'), "B", "Vault"),
    item("Subagents", KeyCode::Char('H'), "H", "Vault"),
    item("CLI Commands", KeyCode::Char('I'), "I", "Vault"),
    item("References", KeyCode::Char('R'), "R", "Vault"),
    item("Lessons", KeyCode::Char('L'), "L", "Vault"),
    item("Prompts", KeyCode::Char('P'), "P", "Vault"),
    item("LLM endpoints", KeyCode::Char('O'), "O", "Vault"),
    item("Servers (ssh)", KeyCode::Char('V'), "V", "Vault"),
    item("Claude settings (JSON)", KeyCode::Char('C'), "C", "Vault"),
    item("Sync across PCs", KeyCode::Null, "", "Vault"),
    item("Install found update", KeyCode::Char('U'), "U", "System"),
    item(
        "Notifications (warnings/errors)",
        KeyCode::Char('N'),
        "N",
        "System",
    ),
    item("Help", KeyCode::Char('?'), "?", "System"),
    item("Quit", KeyCode::Char('q'), "q", "System"),
];

/// Rows of matches the palette shows at once.
pub(crate) const PALETTE_ROWS: usize = 12;

/// The open palette: what is typed and which match is highlighted.
pub(crate) struct Palette {
    pub(crate) query: LineInput,
    pub(crate) sel: usize,
    pub(crate) top: std::cell::Cell<usize>,
}

/// Indexes of `PALETTE_ITEMS` matching `query`: every word must appear in
/// the label or category (any case), label-prefix matches ranked first,
/// category-only matches ranked after label matches.
pub(crate) fn palette_matches(query: &str) -> Vec<usize> {
    let q = query.to_lowercase();
    let words: Vec<&str> = q.split_whitespace().collect();
    let mut hits: Vec<(u8, usize)> = PALETTE_ITEMS
        .iter()
        .enumerate()
        .filter_map(|(i, it)| {
            let label = it.label.to_lowercase();
            let cat = it.cat.to_lowercase();
            let key = it.key_label.to_lowercase();
            let label_ok = words.iter().all(|w| label.contains(w));
            let cat_ok = words.iter().all(|w| label.contains(w) || cat.contains(w));
            let key_ok = words.len() == 1 && key == q;
            (cat_ok || key_ok).then(|| {
                let starts = words.first().is_some_and(|w| label.starts_with(w));
                let rank = if starts || key_ok {
                    0
                } else if label_ok {
                    1
                } else {
                    2
                };
                (rank, i)
            })
        })
        .collect();
    hits.sort();
    hits.into_iter().map(|(_, i)| i).collect()
}

impl App {
    pub(crate) fn palette_applicable(&self, it: &PaletteItem) -> bool {
        let sel_proj = self
            .order
            .get(self.selected)
            .and_then(|&pi| self.cfg.projects.get(pi));
        match it.key {
            KeyCode::Char('U') => self.update_offer.is_some() || self.applied.is_some(),
            KeyCode::Char('J') => sel_proj.is_some_and(|p| p.worktree),
            KeyCode::Char('A') => sel_proj.is_some_and(|p| p.kind == Kind::Service),
            _ => true,
        }
    }

    pub(crate) fn palette_hits(&self, query: &str) -> Vec<usize> {
        let mut hits = palette_matches(query);
        // Keep exact-prefix ordering when searching, but push inapplicable
        // context items below applicable ones.
        hits.sort_by_key(|&i| !self.palette_applicable(&PALETTE_ITEMS[i]));
        hits
    }

    pub(crate) fn palette_rect(area: Rect) -> Rect {
        let w = area.width.saturating_sub(8).clamp(44, 64);
        let h = (PALETTE_ROWS as u16 + 4).min(area.height);
        fixed_rect(w, h, area)
    }

    /// `:` opens the palette over the manager.
    pub(crate) fn open_palette(&mut self) {
        self.palette = Some(Palette {
            query: LineInput::new(),
            sel: 0,
            top: std::cell::Cell::new(0),
        });
    }

    pub(crate) fn run_palette_hit(&mut self, hit: Option<usize>, rows: u16, cols: u16) {
        self.palette = None;
        if let Some(i) = hit {
            let entry = &PALETTE_ITEMS[i];
            if entry.key == KeyCode::Null && entry.label == "Sync across PCs" {
                self.start_sync_from_vault();
                return;
            }
            // Replayed as the manager key, so it behaves exactly the same.
            let key = KeyEvent::new(entry.key, KeyModifiers::NONE);
            self.key_manager_or_confirm(key, rows, cols);
        }
    }

    pub(crate) fn key_palette(&mut self, k: KeyEvent, rows: u16, cols: u16) {
        let Some(p) = self.palette.as_ref() else {
            return;
        };
        let hits = self.palette_hits(&p.query.as_str());
        let n = hits.len();
        let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
        match k.code {
            KeyCode::Esc => self.palette = None,
            KeyCode::Down | KeyCode::Char('n') if k.code == KeyCode::Down || ctrl => {
                if let Some(p) = self.palette.as_mut() {
                    p.sel = if n == 0 { 0 } else { (p.sel + 1) % n };
                }
            }
            KeyCode::Up | KeyCode::Char('p') if k.code == KeyCode::Up || ctrl => {
                if let Some(p) = self.palette.as_mut() {
                    p.sel = if n == 0 { 0 } else { (p.sel + n - 1) % n };
                }
            }
            KeyCode::PageDown => {
                if let Some(p) = self.palette.as_mut() {
                    p.sel = (p.sel + PALETTE_ROWS).min(n.saturating_sub(1));
                }
            }
            KeyCode::PageUp => {
                if let Some(p) = self.palette.as_mut() {
                    p.sel = p.sel.saturating_sub(PALETTE_ROWS);
                }
            }
            KeyCode::Home => {
                if let Some(p) = self.palette.as_mut() {
                    p.sel = 0;
                }
            }
            KeyCode::End => {
                if let Some(p) = self.palette.as_mut() {
                    p.sel = n.saturating_sub(1);
                }
            }
            KeyCode::Enter => {
                let hit = hits.get(p.sel).copied();
                self.run_palette_hit(hit, rows, cols);
            }
            _ => {
                if let Some(p) = self.palette.as_mut() {
                    if p.query.edit_key(k) == Some(true) {
                        p.sel = 0;
                    }
                }
            }
        }
    }

    pub(crate) fn draw_palette(&self, f: &mut Frame) {
        let Some(p) = &self.palette else {
            return;
        };
        let popup = Self::palette_rect(f.area());
        f.render_widget(ratatui::widgets::Clear, popup);
        let query = p.query.as_str();
        let hits = self.palette_hits(&query);
        let inner_h = usize::from(popup.height.saturating_sub(2));
        let vis_rows = inner_h.saturating_sub(2).clamp(1, PALETTE_ROWS);
        let top = keep_visible(p.top.get(), p.sel, vis_rows);
        p.top.set(top);
        let inner_w = usize::from(popup.width.saturating_sub(2));
        let (left, cur, right) = p.query.render_parts();
        let (left, cur, right) = input_window(&left, cur, &right, inner_w.saturating_sub(4));
        let mut lines = vec![
            Line::from(vec![
                Span::styled(
                    ": ",
                    Style::default()
                        .fg(Color::Cyan)
                        .add_modifier(ratatui::style::Modifier::BOLD),
                ),
                Span::raw(left),
                Span::styled(
                    cur.to_string(),
                    Style::default().bg(Color::White).fg(Color::Black),
                ),
                Span::raw(right),
            ]),
            Line::from(""),
        ];
        if hits.is_empty() {
            lines.push(Line::from(Span::styled(
                "No matching action",
                Style::default().fg(Color::DarkGray),
            )));
        }
        let key_col_w = 7usize;
        let show_cat = inner_w >= 34;
        let cat_col_w = if show_cat { 8usize } else { 0usize };
        let label_w = inner_w.saturating_sub(1 + cat_col_w + key_col_w);
        for (row, &i) in hits.iter().enumerate().skip(top).take(vis_rows) {
            let it = &PALETTE_ITEMS[i];
            let ok = self.palette_applicable(it);
            let style = if row == p.sel {
                selected_row_style()
            } else if !ok {
                Style::default().add_modifier(ratatui::style::Modifier::DIM)
            } else {
                Style::default()
            };
            let cat_style = if row == p.sel {
                style
            } else {
                Style::default().add_modifier(ratatui::style::Modifier::DIM)
            };
            let lbl = fit(it.label, label_w);
            let pad = label_w.saturating_sub(width(&lbl));
            let mut spans = vec![Span::styled(format!(" {lbl}{}", " ".repeat(pad)), style)];
            if show_cat {
                spans.push(Span::styled(format!("{:<8}", it.cat), cat_style));
            }
            spans.push(Span::styled(
                format!("{:>6} ", it.key_label),
                style
                    .fg(if row == p.sel {
                        Color::Reset
                    } else if ok {
                        Color::Cyan
                    } else {
                        Color::DarkGray
                    })
                    .add_modifier(ratatui::style::Modifier::BOLD),
            ));
            lines.push(Line::from(spans));
        }
        let title = if hits.len() > vis_rows {
            format!(
                " Commands ({}-{} of {}) ",
                top + 1,
                (top + vis_rows).min(hits.len()),
                hits.len()
            )
        } else {
            format!(" Commands ({}) ", hits.len())
        };
        let footer = popup_footer_line(
            &[("↑↓", "pick"), ("Enter", "runs"), ("Esc", "closes")],
            usize::from(popup.width.saturating_sub(4)),
        );
        f.render_widget(
            Paragraph::new(lines).block(
                Block::default()
                    .borders(Borders::ALL)
                    .border_type(BorderType::Rounded)
                    .border_style(Style::default().fg(Color::Cyan))
                    .title(Line::from(Span::styled(
                        title,
                        Style::default()
                            .fg(Color::Cyan)
                            .add_modifier(ratatui::style::Modifier::BOLD),
                    )))
                    .title_bottom(footer.right_aligned()),
            ),
            popup,
        );
        if hits.len() > vis_rows {
            draw::scrollbar(f, popup, hits.len().saturating_sub(vis_rows) + 1, top);
        }
    }
}
