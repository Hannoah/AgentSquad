use super::*;
use crate::app::prompts::{PromptMode, PromptUse};

impl App {
    pub(super) fn draw_git_view(&self, f: &mut Frame) {
        let Some(g) = &self.git_view else {
            return;
        };
        let popup = history_popup(f.area());
        f.render_widget(ratatui::widgets::Clear, popup);
        let status_note = if g.busy() {
            "loading…".to_string()
        } else if g.files.is_empty() {
            "clean".to_string()
        } else {
            format!("{} changed", g.files.len())
        };
        let (left_col, right_col) = history_cols(popup);
        g.wrap_w.set(right_col.width.saturating_sub(1));
        let line_count = g.rows();
        let max_scroll = line_count.saturating_sub(1).min(u16::MAX as usize) as u16;
        let scroll = g.scroll.min(max_scroll);
        let pct_note = (line_count > usize::from(right_col.height)).then(|| {
            let max_s = max_scroll.max(1);
            let pct = (u32::from(scroll) * 100 / u32::from(max_s)).min(100);
            format!(" {pct}% ")
        });
        let left_pos = (g.files.len() > usize::from(left_col.height))
            .then(|| format!(" {}/{} ", g.sel + 1, g.files.len()));
        let mut block = Block::default()
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .title(Line::from(vec![
                Span::styled(
                    format!(
                        " Git: {} [{}] ",
                        sanitize_chrome_line(&g.project),
                        sanitize_chrome_line(&g.branch)
                    ),
                    Style::default()
                        .fg(Color::Cyan)
                        .add_modifier(ratatui::style::Modifier::BOLD),
                ),
                Span::styled(
                    format!("({status_note}) "),
                    Style::default().fg(if g.busy() {
                        Color::DarkGray
                    } else if g.files.is_empty() {
                        Color::Green
                    } else {
                        Color::Yellow
                    }),
                ),
            ]))
            .title_bottom(
                popup_footer_line(
                    &[
                        ("↑↓/j/k", "pick"),
                        ("PgUp/PgDn/J/K/wheel", "scroll"),
                        ("r", "refresh"),
                        ("Tab", "project"),
                        ("Esc", "closes"),
                    ],
                    usize::from(popup.width.saturating_sub(16)),
                )
                .right_aligned(),
            );
        if let Some(note) = left_pos.as_ref().or(pct_note.as_ref()) {
            let mut left_foot = String::new();
            if let Some(lp) = &left_pos {
                left_foot.push_str(lp);
            }
            if let Some(p) = &pct_note {
                left_foot.push_str(p);
            }
            let _ = note;
            block = block.title_bottom(Line::from(Span::styled(
                left_foot,
                Style::default().add_modifier(ratatui::style::Modifier::DIM),
            )));
        }
        f.render_widget(block, popup);
        let rows = usize::from(left_col.height).max(1);
        let start = keep_visible(g.top.get(), g.sel, rows);
        g.top.set(start);
        let list: Vec<Line> = if g.files.is_empty() && g.refreshing {
            vec![Line::from(Span::styled(
                "  reading git status…",
                Style::default().fg(Color::DarkGray),
            ))]
        } else if g.files.is_empty() {
            vec![Line::from(Span::styled(
                "  (clean)",
                Style::default().fg(Color::Green),
            ))]
        } else {
            g.files
                .iter()
                .enumerate()
                .skip(start)
                .take(rows)
                .map(|(i, (code, rel))| {
                    let active = i == g.sel;
                    let code_color = if code.contains('D') {
                        Color::Red
                    } else if code.contains('A') || code == "??" {
                        Color::Green
                    } else if code.contains('R') {
                        Color::Cyan
                    } else {
                        Color::Yellow
                    };
                    let row_style = if active {
                        Style::default()
                            .bg(Color::Cyan)
                            .fg(Color::Black)
                            .add_modifier(ratatui::style::Modifier::BOLD)
                    } else {
                        Style::default()
                    };
                    let tag_style = if active {
                        row_style
                    } else {
                        Style::default()
                            .fg(code_color)
                            .add_modifier(ratatui::style::Modifier::BOLD)
                    };
                    let mark = if active { "▸" } else { " " };
                    let avail = usize::from(left_col.width).saturating_sub(5);
                    let path_s =
                        shorten_middle(&sanitize_chrome_line(&rel.display().to_string()), avail);
                    Line::from(vec![
                        Span::styled(format!("{mark}{code} "), tag_style),
                        Span::styled(path_s, row_style),
                    ])
                })
                .collect()
        };
        f.render_widget(Paragraph::new(list), left_col);
        let right_block = Block::default().borders(Borders::LEFT);
        f.render_widget(
            Paragraph::new(git_diff_lines(&g.diff))
                .wrap(ratatui::widgets::Wrap { trim: false })
                .scroll((scroll, 0))
                .block(right_block),
            right_col,
        );
        if line_count > usize::from(right_col.height) {
            scrollbar(
                f,
                popup,
                usize::from(max_scroll).saturating_add(1),
                usize::from(scroll),
            );
        }
    }

    /// Global search results (`G`): per-session match counts, newest
    /// sessions first in sidebar order; `Enter` jumps to the picked one.
    pub(super) fn draw_gsearch(&self, f: &mut Frame) {
        let Some(g) = &self.gsearch else {
            return;
        };
        let shown = g.hits.len().min(10);
        let popup = gsearch_popup(f.area(), shown.max(1));
        f.render_widget(ratatui::widgets::Clear, popup);
        let total: usize = g.hits.iter().map(|h| h.count).sum();
        let q_str = g.query.as_str();
        let title = if q_str.is_empty() {
            " Find in all sessions ".to_string()
        } else {
            format!(" Find in all sessions ({total} hits) ")
        };
        let footer_hints: &[(&str, &str)] = if q_str.is_empty() {
            &[("", "type to search"), ("Esc", "closes")]
        } else {
            &[("↑↓", "pick"), ("Enter", "jump"), ("Esc", "closes")]
        };
        let block = Block::default()
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .title(Line::from(Span::styled(
                title,
                Style::default()
                    .fg(Color::Green)
                    .add_modifier(ratatui::style::Modifier::BOLD),
            )))
            .title_bottom(
                popup_footer_line(footer_hints, usize::from(popup.width.saturating_sub(4)))
                    .right_aligned(),
            );
        let inner = block.inner(popup);
        f.render_widget(block, popup);
        let inner_w = usize::from(inner.width);
        let vis_rows = usize::from(inner.height).saturating_sub(2).clamp(1, 10);
        g.vis_rows.set(vis_rows);
        let (left, cur, right) = g.query.render_parts();
        let (left, cur, right) = input_window(&left, cur, &right, inner_w.saturating_sub(3));
        let mut lines: Vec<Line> = vec![Line::from(vec![
            Span::styled(
                "> ",
                Style::default()
                    .fg(Color::Green)
                    .add_modifier(ratatui::style::Modifier::BOLD),
            ),
            Span::raw(left),
            Span::styled(
                cur.to_string(),
                Style::default().bg(Color::White).fg(Color::Black),
            ),
            Span::raw(right),
        ])];
        if q_str.is_empty() {
            lines.push(Line::from(Span::styled(
                "Every session's scrollback is searched as you type.",
                Style::default().add_modifier(ratatui::style::Modifier::DIM),
            )));
        } else if g.hits.is_empty() {
            lines.push(Line::from(Span::styled(
                "No matches anywhere.",
                Style::default().fg(Color::Yellow),
            )));
        }
        let top = g.top.min(g.hits.len().saturating_sub(1));
        for (i, hit) in g.hits.iter().enumerate().skip(top).take(vis_rows) {
            let name = self
                .cfg
                .projects
                .get(hit.pi)
                .map(|p| sanitize_chrome_line(&p.name))
                .unwrap_or_else(|| "?".to_string());
            let row = format!(
                "{} — {} {}",
                fit(&name, inner_w.saturating_sub(14)),
                hit.count,
                if hit.count == 1 { "match" } else { "matches" }
            );
            let style = if i == g.sel {
                Style::default()
                    .bg(Color::Cyan)
                    .fg(Color::Black)
                    .add_modifier(ratatui::style::Modifier::BOLD)
            } else {
                Style::default()
            };
            let mark = if i == g.sel { "▸ " } else { "  " };
            lines.push(Line::from(vec![
                Span::styled(mark, style),
                Span::styled(row, style),
            ]));
        }
        if g.hits.len() > vis_rows {
            lines.push(Line::from(Span::styled(
                format!(
                    "…{}-{} of {} sessions",
                    top + 1,
                    (top + vis_rows).min(g.hits.len()),
                    g.hits.len()
                ),
                Style::default().add_modifier(ratatui::style::Modifier::DIM),
            )));
        }
        f.render_widget(Paragraph::new(lines), inner);
        if g.hits.len() > vis_rows {
            scrollbar(
                f,
                popup,
                g.hits.len().saturating_sub(vis_rows.saturating_sub(1)),
                top,
            );
        }
    }

    pub(super) fn draw_quick_reply(&self, f: &mut Frame) {
        let Some(qr) = &self.quick_reply else {
            return;
        };
        let popup = quick_reply_popup(f.area(), qr.tail.len());
        f.render_widget(ratatui::widgets::Clear, popup);
        let name = self
            .cfg
            .projects
            .get(qr.pi)
            .map(|p| sanitize_chrome_line(&p.name))
            .unwrap_or_else(|| "?".to_string());
        let waiting = self.waiting_projects();
        let queue_note = if waiting.len() > 1 {
            let pos = waiting
                .iter()
                .position(|&w| w == qr.pi)
                .map_or(1, |i| i + 1);
            format!(" ({pos}/{} waiting)", waiting.len())
        } else {
            String::new()
        };
        let block = Block::default()
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(Style::default().fg(Color::Yellow))
            .title(Line::from(Span::styled(
                format!(" Quick Reply: {name}{queue_note} "),
                Style::default()
                    .fg(Color::Yellow)
                    .add_modifier(ratatui::style::Modifier::BOLD),
            )));
        let inner = block.inner(popup);
        f.render_widget(block, popup);
        if inner.height < 4 {
            return;
        }
        let parts = Layout::default()
            .direction(Direction::Vertical)
            .constraints([
                Constraint::Min(1),
                Constraint::Length(1),
                Constraint::Length(1),
                Constraint::Length(1),
            ])
            .split(inner);
        let max_w = usize::from(parts[0].width).max(1);
        let wrapped_total: usize = qr
            .tail
            .iter()
            .map(|l| width(l).div_ceil(max_w).max(1))
            .sum();
        let tail_scroll = wrapped_total
            .saturating_sub(usize::from(parts[0].height))
            .min(u16::MAX as usize) as u16;
        let tail_lines: Vec<Line> = qr
            .tail
            .iter()
            .map(|l| {
                let style = if l.contains('?') || l.trim_start().starts_with('❯') {
                    Style::default()
                        .fg(Color::Yellow)
                        .add_modifier(ratatui::style::Modifier::BOLD)
                } else {
                    Style::default()
                };
                Line::from(Span::styled(sanitize_chrome_line(l), style))
            })
            .collect();
        f.render_widget(
            Paragraph::new(tail_lines)
                .wrap(ratatui::widgets::Wrap { trim: false })
                .scroll((tail_scroll, 0)),
            parts[0],
        );
        f.render_widget(
            Paragraph::new(Line::from(Span::styled(
                "─".repeat(usize::from(parts[1].width)),
                Style::default().fg(Color::DarkGray),
            ))),
            parts[1],
        );
        if qr.typing {
            let spans = input_line(
                "Reply: ".to_string(),
                &qr.input,
                String::new(),
                usize::from(parts[2].width),
            );
            f.render_widget(Paragraph::new(Line::from(spans)), parts[2]);
            f.render_widget(
                Paragraph::new(Line::from(hint_spans(&[
                    ("Enter", "sends"),
                    ("Esc", "back"),
                ]))),
                parts[3],
            );
        } else {
            f.render_widget(
                Paragraph::new(quick_reply_button_line_for(parts[2].width)),
                parts[2],
            );
            let mut hints = vec![("o", "focus"), ("c", "cancel"), ("Esc", "closes")];
            if waiting.len() > 1 {
                hints.insert(0, ("Tab", "next"));
            }
            f.render_widget(Paragraph::new(Line::from(hint_spans(&hints))), parts[3]);
        }
    }

    /// The SITREP reader: filed entries on the left, the picked one's text on
    /// the right.
    pub(super) fn draw_history(&self, f: &mut Frame) {
        let Some(h) = &self.history else {
            return;
        };
        let popup = history_popup(f.area());
        f.render_widget(ratatui::widgets::Clear, popup);
        let count_note = if h.query.is_empty() {
            format!(
                " {}: {} ({}) ",
                h.kind,
                sanitize_chrome_line(&h.project),
                h.items.len()
            )
        } else {
            format!(
                " {}: {} ({}/{} · /{} ) ",
                h.kind,
                sanitize_chrome_line(&h.project),
                h.view.len(),
                h.items.len(),
                h.query.as_str()
            )
        };
        let footer_hints: &[(&str, &str)] = if h.typing {
            &[
                ("", "type to filter"),
                ("Enter", "keeps"),
                ("Esc", "clears"),
            ]
        } else {
            &[
                ("↑↓/j/k", "pick"),
                ("/", "filter"),
                ("PgUp/PgDn/J/K/wheel", "scroll"),
                ("Esc", "closes"),
            ]
        };
        let (left_col, right_col) = history_cols(popup);
        h.wrap_w.set(right_col.width.saturating_sub(1)); // less the left border
        let line_count = h.rows();
        let max_scroll = line_count.saturating_sub(1).min(u16::MAX as usize) as u16;
        let scroll = h.scroll.min(max_scroll);
        let pct_note = (line_count > usize::from(right_col.height)).then(|| {
            let max_s = max_scroll.max(1);
            let pct = (u32::from(scroll) * 100 / u32::from(max_s)).min(100);
            format!(" {pct}% ")
        });
        let left_pos = (h.view.len() > usize::from(left_col.height))
            .then(|| format!(" {}/{} ", h.sel + 1, h.view.len()));
        let mut block = Block::default()
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .title(Line::from(Span::styled(
                count_note,
                Style::default()
                    .fg(Color::Cyan)
                    .add_modifier(ratatui::style::Modifier::BOLD),
            )))
            .title_bottom(
                popup_footer_line(footer_hints, usize::from(popup.width.saturating_sub(16)))
                    .right_aligned(),
            );
        if left_pos.is_some() || pct_note.is_some() {
            let mut left_foot = String::new();
            if let Some(lp) = &left_pos {
                left_foot.push_str(lp);
            }
            if let Some(p) = &pct_note {
                left_foot.push_str(p);
            }
            block = block.title_bottom(Line::from(Span::styled(
                left_foot,
                Style::default().add_modifier(ratatui::style::Modifier::DIM),
            )));
        }
        f.render_widget(block, popup);
        let rows = usize::from(left_col.height).max(1);
        let start = keep_visible(h.top.get(), h.sel, rows);
        h.top.set(start);
        let list: Vec<Line> = h
            .view
            .iter()
            .copied()
            .enumerate()
            .skip(start)
            .take(rows)
            .map(|(i, pi)| {
                let name = h.items.get(pi).map(|(n, _)| n.as_str()).unwrap_or("?");
                let is_auto = crate::history::is_auto(name);
                let style = if i == h.sel {
                    Style::default()
                        .bg(Color::Cyan)
                        .fg(Color::Black)
                        .add_modifier(ratatui::style::Modifier::BOLD)
                } else if is_auto {
                    Style::default().fg(Color::Cyan)
                } else {
                    Style::default()
                        .fg(Color::Green)
                        .add_modifier(ratatui::style::Modifier::BOLD)
                };
                let mark = if i == h.sel { "▸ " } else { "  " };
                let label = fit(
                    &crate::ledger::sitrep_label(name, h.offset),
                    usize::from(left_col.width).saturating_sub(2),
                );
                Line::from(Span::styled(format!("{mark}{label}"), style))
            })
            .collect();
        f.render_widget(Paragraph::new(list), left_col);
        let right_block = Block::default().borders(Borders::LEFT);
        let lines = h.wrapped_lines();
        let start = usize::from(scroll).min(lines.len());
        let end = start
            .saturating_add(usize::from(right_col.height))
            .min(lines.len());
        let visible: Vec<Line> = lines[start..end]
            .iter()
            .map(|s| Line::from(s.as_str()))
            .collect();
        f.render_widget(Paragraph::new(visible).block(right_block), right_col);
        if line_count > usize::from(right_col.height) {
            scrollbar(
                f,
                popup,
                usize::from(max_scroll).saturating_add(1),
                usize::from(scroll),
            );
        }
    }

    /// Saved prompts: names on the left; the text, its history diff or the
    /// variable form on the right.
    pub(super) fn draw_prompts(&self, f: &mut Frame) {
        let Some(v) = &self.prompts else {
            return;
        };
        let popup = history_popup(f.area());
        f.render_widget(ratatui::widgets::Clear, popup);
        let hints: &[(&str, &str)] = match &v.mode {
            _ if v.typing => &[("Enter", "keeps"), ("Esc", "clears")],
            PromptMode::List => &[
                ("Enter", "send"),
                ("y", "copy"),
                ("e", "edit"),
                ("n", "new"),
                ("h", "history"),
                ("s", "sync"),
                ("/", "search"),
                ("d", "delete"),
                ("Esc", "close"),
            ],
            PromptMode::History { .. } => &[("↑↓", "version"), ("r", "restore"), ("Esc", "back")],
            PromptMode::Vars { .. } => &[
                ("↑↓/Tab", "field"),
                ("Enter", "next"),
                ("PgDn", "preview"),
                ("Esc", "back"),
            ],
            PromptMode::ConfirmDelete => &[("y", "delete"), ("Esc", "keep")],
            PromptMode::ConfirmLines { .. } => {
                &[("y", "send anyway"), ("PgDn", "more"), ("Esc", "cancel")]
            }
        };
        let search = if v.typing || !v.query.is_empty() {
            format!("· /{} ", v.query.as_str())
        } else {
            String::new()
        };
        // Where Enter types the prompt: the same pick `send_prompt` makes.
        let target = self.order.get(self.selected).map_or(String::new(), |&pi| {
            let name = sanitize_chrome_line(&self.cfg.projects[pi].name);
            format!("→ {} ", fit(&name, 24))
        });
        let block = Block::default()
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .title(Line::from(Span::styled(
                format!(" Prompts ({}) {target}{search}", v.items.len()),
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
            .view
            .iter()
            .enumerate()
            .skip(top)
            .take(rows)
            .map(|(i, &at)| {
                let p = &v.items[at];
                let style = if i == v.sel {
                    Style::default()
                        .bg(Color::Cyan)
                        .fg(Color::Black)
                        .add_modifier(ratatui::style::Modifier::BOLD)
                } else {
                    Style::default()
                };
                let mark = if i == v.sel { "▸ " } else { "  " };
                let label = fit(
                    &sanitize_chrome_line(&p.title),
                    usize::from(left.width).saturating_sub(2),
                );
                Line::from(Span::styled(format!("{mark}{label}"), style))
            })
            .collect();
        f.render_widget(Paragraph::new(list), left);

        let wrap_w = right.width.saturating_sub(1);
        let dim = Style::default().fg(Color::DarkGray);
        let plain = |text: &str, style: Style| -> Vec<Line<'static>> {
            crate::app::wrap_text_lines(&sanitize_chrome_text(text), wrap_w)
                .into_iter()
                .map(|l| Line::from(Span::styled(l, style)))
                .collect()
        };
        let mut lines: Vec<Line> = Vec::new();
        let mut scroll = usize::from(v.scroll.get());
        // Where the variable form starts before PgUp/PgDn.
        let mut base = 0;
        match (&v.mode, v.current()) {
            (_, None) => {
                let empty = if !v.items.is_empty() {
                    "No prompt matches."
                } else if cfg!(unix) {
                    "No prompts yet. Paste text to save it, or press n to write one."
                } else {
                    "No prompts yet. Press n to write one."
                };
                lines = plain(empty, dim);
            }
            (PromptMode::History { versions, sel }, Some(now)) => {
                if let Some((secs, old)) = versions.get(*sel) {
                    let stamp = crate::ledger::utc_stamp(*secs);
                    lines = plain(
                        &format!(
                            "Version {} of {}, replaced {stamp}\n- this version   + now\n",
                            sel + 1,
                            versions.len()
                        ),
                        dim,
                    );
                    let old = crate::prompts::render(old);
                    for (mark, text) in crate::prompts::diff(&old, &crate::prompts::render(now)) {
                        let color = match mark {
                            '-' => Color::Red,
                            '+' => Color::Green,
                            _ => Color::Reset,
                        };
                        lines.extend(plain(&format!("{mark} {text}"), Style::default().fg(color)));
                    }
                }
            }
            (
                PromptMode::Vars {
                    then,
                    names,
                    values,
                    at,
                },
                Some(p),
            ) => {
                let verb = if *then == PromptUse::Copy {
                    "copy"
                } else {
                    "send"
                };
                lines = plain(
                    &format!("Fill in, then Enter to {verb}. Blank stays as is.\n"),
                    dim,
                );
                let label_w = names.iter().map(|n| width(n)).max().unwrap_or(0).min(20);
                let avail = usize::from(wrap_w).saturating_sub(label_w + 5);
                for (i, (name, value)) in names.iter().zip(values).enumerate() {
                    let pad = " ".repeat(label_w.saturating_sub(width(name)));
                    let mark = if i == *at { ">" } else { " " };
                    let mut row = vec![Span::styled(
                        format!("{mark} {}{pad} : ", fit(name, label_w)),
                        Style::default().fg(Color::Cyan),
                    )];
                    if i == *at {
                        let (l, c, r) = value.render_parts();
                        let c = if c == '\n' { '⏎' } else { c };
                        let (l, r) = (l.replace('\n', "⏎"), r.replace('\n', "⏎"));
                        let (l, c, r) = input_window(&l, c, &r, avail);
                        row.push(Span::raw(l));
                        row.push(Span::styled(
                            c.to_string(),
                            Style::default().add_modifier(ratatui::style::Modifier::REVERSED),
                        ));
                        row.push(Span::raw(r));
                    } else {
                        row.push(Span::raw(value.as_str().replace('\n', "⏎")));
                    }
                    lines.push(Line::from(row));
                }
                // Keep the active field on screen.
                // PgUp/PgDn move on from there to read the preview.
                base = (*at + 3).saturating_sub(usize::from(right.height));
                scroll += base;
                lines.push(Line::from(""));
                lines.extend(plain("Preview", dim));
                let body = crate::app::prompts::filled(&p.body, names, values);
                lines.extend(plain(&body, Style::default()));
            }
            (mode, Some(p)) => {
                let question = match mode {
                    PromptMode::ConfirmDelete => Some("Delete this prompt? (y/Esc)"),
                    PromptMode::ConfirmLines { .. } => {
                        Some("This program takes each line as Enter. Send anyway? (y/Esc)")
                    }
                    _ => None,
                };
                if let Some(q) = question {
                    lines = plain(q, Style::default().fg(Color::Yellow));
                }
                if !p.tags.is_empty() {
                    lines.extend(plain(&format!("#{}", p.tags.join(" #")), dim));
                }
                lines.push(Line::from(""));
                let body = match mode {
                    PromptMode::ConfirmLines { body, .. } => body,
                    _ => &p.body,
                };
                lines.extend(plain(body, Style::default()));
            }
        }
        // A question is at the top and must stay visible.
        if matches!(v.mode, PromptMode::ConfirmDelete) {
            scroll = 0;
        }
        let scroll = scroll.min(lines.len().saturating_sub(1));
        // Kept clamped, so one PgUp always moves back.
        v.scroll.set(scroll.saturating_sub(base) as u16);
        f.render_widget(
            Paragraph::new(lines.split_off(scroll)).block(Block::default().borders(Borders::LEFT)),
            right,
        );
    }

    /// The memory monitor: biggest processes first, the picked row marked.
    pub(super) fn draw_procs(&self, f: &mut Frame) {
        let Some(p) = &self.procs else {
            return;
        };
        let popup = procs_popup(f.area());
        f.render_widget(ratatui::widgets::Clear, popup);
        let block = Block::default()
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .title(Line::from(Span::styled(
                " Memory: biggest processes ",
                Style::default()
                    .fg(Color::Cyan)
                    .add_modifier(ratatui::style::Modifier::BOLD),
            )))
            .title_bottom(
                popup_footer_line(
                    &[
                        ("↑↓/PgUp/PgDn", "pick"),
                        ("x", "kill"),
                        ("r", "refresh"),
                        ("Esc", "closes"),
                    ],
                    usize::from(popup.width.saturating_sub(4)),
                )
                .right_aligned(),
            );
        let inner = block.inner(popup);
        f.render_widget(block, popup);
        if inner.height == 0 {
            return;
        }
        let header_h: u16 = u16::from(inner.height >= 4);
        // Detail box for the picked process, then the footer row that carries
        // the kill question so it never hides in the list.
        let detail_h: u16 = if inner.height >= 12 {
            5
        } else if inner.height >= 8 {
            2
        } else {
            0
        };
        let parts = Layout::default()
            .direction(Direction::Vertical)
            .constraints([
                Constraint::Length(header_h),
                Constraint::Min(1),
                Constraint::Length(detail_h),
                Constraint::Length(1),
            ])
            .split(inner);
        if header_h > 0 {
            f.render_widget(
                Paragraph::new(Line::from(Span::styled(
                    format!("{:>7}  {:>8}  Process", "RAM", "PID"),
                    Style::default().add_modifier(ratatui::style::Modifier::DIM),
                ))),
                parts[0],
            );
        }
        let mut pid_owners: std::collections::HashMap<u32, &str> = std::collections::HashMap::new();
        for (pi, slot) in self.sessions.iter().enumerate() {
            if let Some(s) = slot.as_ref().filter(|s| s.status.is_running()) {
                if let Some(pid) = s.child.process_id() {
                    if let Some(proj) = self.cfg.projects.get(pi) {
                        pid_owners.insert(pid, proj.name.as_str());
                    }
                }
            }
        }
        let owner_of = |it: &ProcInfo| -> Option<&str> {
            pid_owners.get(&it.pid).copied().or_else(|| {
                it.ancestors
                    .iter()
                    .find_map(|pid| pid_owners.get(pid).copied())
            })
        };
        let rows = usize::from(parts[1].height).max(1);
        let start = p.top.get().min(p.sel).max((p.sel + 1).saturating_sub(rows));
        p.top.set(start);
        let name_w = usize::from(inner.width).saturating_sub(18);
        let list: Vec<Line> = if p.items.is_empty() && p.refreshing {
            vec![Line::from(Span::styled(
                "  reading processes…",
                Style::default().fg(Color::DarkGray),
            ))]
        } else {
            p.items
                .iter()
                .enumerate()
                .skip(start)
                .take(rows)
                .map(|(i, it)| {
                    // Process names come from the OS: strip control characters
                    // so a hostile program name cannot inject escapes.
                    let owner_tag = owner_of(it)
                        .map(|s| format!(" [{}]", sanitize_chrome_line(s)))
                        .unwrap_or_default();
                    let clean_name = sanitize_chrome_line(&it.name);
                    let name =
                        take_cols(clean_name.chars(), name_w.saturating_sub(width(&owner_tag)));
                    let style = if i == p.sel {
                        Style::default().bg(Color::Cyan).fg(Color::Black)
                    } else {
                        Style::default().fg(Color::Cyan)
                    };
                    let mut spans = vec![Span::styled(
                        format!("{:>7}  {:>8}  {name}", mem_label(it.mem), it.pid),
                        style,
                    )];
                    if !owner_tag.is_empty() {
                        let tag_style = if i == p.sel {
                            style.add_modifier(ratatui::style::Modifier::BOLD)
                        } else {
                            Style::default()
                                .fg(Color::Green)
                                .add_modifier(ratatui::style::Modifier::BOLD)
                        };
                        spans.push(Span::styled(owner_tag, tag_style));
                    }
                    Line::from(spans)
                })
                .collect()
        };
        f.render_widget(Paragraph::new(list), parts[1]);
        if p.items.len() > rows {
            scrollbar(f, popup, p.items.len(), p.sel);
        }
        if let (true, Some(it)) = (detail_h > 0, p.items.get(p.sel)) {
            let owner = match owner_of(it) {
                Some(name) => format!("squad session: {}", sanitize_chrome_line(name)),
                None => "not a squad session".to_string(),
            };
            let parent = if it.parent.is_empty() {
                it.ppid.to_string()
            } else {
                format!("{} ({})", it.ppid, sanitize_chrome_line(&it.parent))
            };
            let cmd = match &p.cmd {
                Some((pid, Some(c))) if *pid == it.pid => sanitize_chrome_line(c),
                _ => "(command line unavailable)".to_string(),
            };
            let text = if detail_h == 2 {
                vec![Line::from(Span::styled(
                    fit(&format!("{owner} · {cmd}"), usize::from(parts[2].width)),
                    Style::default().fg(Color::DarkGray),
                ))]
            } else {
                vec![
                    Line::from(format!(
                        "{} · PID {} · parent {parent}",
                        sanitize_chrome_line(&it.name),
                        it.pid
                    )),
                    Line::from(format!(
                        "RAM {} · CPU time {} · {owner}",
                        mem_label(it.mem),
                        uptime_label(it.cpu_secs)
                    )),
                    Line::from(Span::styled(cmd, Style::default().fg(Color::DarkGray))),
                ]
            };
            f.render_widget(
                Paragraph::new(text)
                    .wrap(ratatui::widgets::Wrap { trim: false })
                    .block(Block::default().borders(Borders::TOP)),
                parts[2],
            );
        }
        let foot = parts[3];
        let line = match &p.confirm {
            Some(t) => {
                let hints = [("y", "kills"), ("n / Esc", "cancels")];
                let hint_w = hint_text_len(&hints);
                let name_budget = usize::from(foot.width).saturating_sub(hint_w + 18).max(4);
                let proc_name = fit(&sanitize_chrome_line(&t.name), name_budget);
                let mut spans = vec![Span::styled(
                    format!("Kill {proc_name} ({})?  ", t.pid),
                    Style::default()
                        .fg(Color::Yellow)
                        .add_modifier(ratatui::style::Modifier::BOLD),
                )];
                spans.extend(hint_spans(&hints));
                Line::from(spans)
            }
            None => Line::from(Span::styled(
                format!("{} processes by RAM (working set)", p.items.len()),
                Style::default().fg(Color::DarkGray),
            )),
        };
        f.render_widget(Paragraph::new(line), foot);
    }

    pub(crate) fn draw_context_menu(&self, f: &mut Frame) {
        if let Some(pi) = self.context_menu {
            if let Some(p) = self.cfg.projects.get(pi) {
                let lines = context_menu_lines_at_for(
                    &p.name,
                    slot_running(&self.sessions, pi),
                    p.kind,
                    p.restart_on_crash,
                    Some(self.context_sel),
                );
                modal(f, "Actions", Color::Cyan, lines);
            }
        }
    }

    pub(crate) fn draw_help(&self, f: &mut Frame) {
        // Fixed-size so every row fits on short terminals (a 50%
        // popup clipped the last help rows at 24 lines).
        let popup = help_popup(f.area());
        f.render_widget(ratatui::widgets::Clear, popup);
        let lines: Vec<Line> = help_lines()
            .iter()
            .map(|l| {
                let (key, desc) = split_help_line(l);
                if desc.is_empty() && !key.is_empty() {
                    Line::from(Span::styled(
                        key.to_string(),
                        Style::default()
                            .fg(Color::Yellow)
                            .add_modifier(ratatui::style::Modifier::BOLD),
                    ))
                } else {
                    Line::from(vec![
                        Span::styled(
                            format!("{key:<13}"),
                            Style::default()
                                .fg(Color::Cyan)
                                .add_modifier(ratatui::style::Modifier::BOLD),
                        ),
                        Span::raw(format!("  {desc}")),
                    ])
                }
            })
            .collect();
        let inner_h = usize::from(popup.height.saturating_sub(2)).max(1);
        let max_scroll = lines.len().saturating_sub(inner_h);
        self.help_max_scroll
            .set(max_scroll.min(u16::MAX as usize) as u16);
        let scroll = usize::from(self.help_scroll).min(max_scroll) as u16;
        let total = lines.len();
        let mut block = Block::default()
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .title(Line::from(Span::styled(
                " Help (?/Esc closes) ",
                Style::default()
                    .fg(Color::White)
                    .add_modifier(ratatui::style::Modifier::BOLD),
            )));
        if total > inner_h {
            block = block.title_bottom(
                Line::from(Span::styled(
                    " ↑↓/PgUp/PgDn scroll ",
                    Style::default().add_modifier(ratatui::style::Modifier::DIM),
                ))
                .right_aligned(),
            );
        }
        f.render_widget(
            Paragraph::new(lines).scroll((scroll, 0)).block(block),
            popup,
        );
        if total > inner_h {
            scrollbar(f, popup, max_scroll + 1, usize::from(scroll));
        }
    }

    /// True when any confirmation modal is open.
    pub(crate) fn has_confirm_modal(&self) -> bool {
        self.confirm_stop.is_some()
            || self.confirm_remove.is_some()
            || self.confirm_merge.is_some()
            || self.confirm_restart.is_some()
            || self.confirm_quit
            || self.confirm_start_all
            || self.confirm_update
            || self.confirm_apply
    }

    /// The confirmation popups that are open, in the order a click outside
    /// them dismisses.
    pub(crate) fn confirm_modals(&self) -> Vec<(&'static str, Color, Vec<Line<'static>>)> {
        let name_of = |pi: usize| {
            self.cfg
                .projects
                .get(pi)
                .map(|p| sanitize_chrome_line(&p.name))
                .unwrap_or_else(|| "?".to_string())
        };
        let mut v = Vec::new();
        if let Some(pi) = self.confirm_stop {
            v.push(("Stop session", Color::Red, confirm_stop_lines(&name_of(pi))));
        }
        if let Some(pi) = self.confirm_remove {
            v.push(("Remove project", Color::Red, {
                let mut lines = confirm_remove_lines(&name_of(pi));
                if let Some(p) = self.cfg.projects.get(pi).filter(|p| p.worktree) {
                    let wt_path = sanitize_chrome_line(&p.path.display().to_string());
                    lines[1] = Line::from(format!(
                        "Removes worktree {wt_path} if clean; branch stays."
                    ));
                }
                lines
            }));
        }
        if let Some(pi) = self.confirm_merge {
            let branch = self.branch_of(pi).unwrap_or("its branch").to_string();
            v.push((
                "Merge back",
                Color::Magenta,
                confirm_merge_lines(&name_of(pi), &sanitize_chrome_line(&branch)),
            ));
        }
        if let Some(pi) = self.confirm_restart {
            v.push((
                "Restart session",
                Color::Red,
                confirm_restart_lines(&name_of(pi)),
            ));
        }
        if self.confirm_quit {
            let n = live_session_count(&self.sessions);
            let mut lines = confirm_quit_lines(n);
            // Name what quitting discards: running sessions are stopped.
            let names: Vec<String> = self
                .cfg
                .projects
                .iter()
                .enumerate()
                .filter(|(pi, _)| slot_running(&self.sessions, *pi))
                .map(|(_, p)| sanitize_chrome_line(&p.name))
                .collect();
            if !names.is_empty() {
                let shown = names.iter().take(5).cloned().collect::<Vec<_>>().join(", ");
                let tail = if names.len() > 5 {
                    format!("{} …and {} more", shown, names.len() - 5)
                } else {
                    shown
                };
                lines.insert(
                    1,
                    Line::from(Span::styled(
                        tail,
                        Style::default().add_modifier(ratatui::style::Modifier::DIM),
                    )),
                );
            }
            v.push(("Quit", Color::Red, lines));
        }
        if self.confirm_start_all {
            let lines = confirm_start_all_lines(self.stopped_count());
            v.push(("Start all sessions", Color::Cyan, lines));
        }
        if self.confirm_update {
            let tag = self.update_offer.as_deref().unwrap_or("?");
            v.push(("Update available", Color::Yellow, confirm_update_lines(tag)));
        }
        if self.confirm_apply {
            let tag = self.applied.as_deref().unwrap_or("?");
            let n = live_session_count(&self.sessions);
            v.push((
                "Update installed",
                Color::Green,
                confirm_apply_lines(tag, n),
            ));
        }
        v
    }

    pub(crate) fn notification_lines(&self) -> Vec<Line<'static>> {
        let mut lines: Vec<Line<'static>> = if self.notifications.is_empty() {
            vec![Line::from(Span::styled(
                "No warnings or errors yet.",
                Style::default().add_modifier(ratatui::style::Modifier::DIM),
            ))]
        } else {
            self.notifications
                .iter()
                .rev()
                .map(|(text, kind)| {
                    Line::from(Span::styled(
                        sanitize_chrome_line(text),
                        notice_style(*kind),
                    ))
                })
                .collect()
        };
        lines.push(Line::default());
        lines.push(Line::from(Span::styled(
            if self.notifications.is_empty() {
                "Esc closes"
            } else {
                "Esc closes · c clears"
            },
            Style::default().add_modifier(ratatui::style::Modifier::DIM),
        )));
        lines
    }

    pub(super) fn draw_notifications(&self, f: &mut Frame) {
        if !self.show_notifications {
            return;
        }
        modal(f, "Notifications", Color::Yellow, self.notification_lines());
    }

    pub(crate) fn draw_confirms(&self, f: &mut Frame) {
        for (title, color, lines) in self.confirm_modals() {
            modal(f, title, color, lines);
        }
    }
}
