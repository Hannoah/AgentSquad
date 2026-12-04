use super::*;

impl App {
    pub(crate) fn draw_pane(&self, f: &mut Frame, panel: Rect) {
        let sel_pi = self.order.get(self.selected).copied();
        let sel_session = sel_pi
            .and_then(|pi| self.sessions.get(pi))
            .and_then(|o| o.as_ref());
        let (sel_status_text, sel_uptime): (std::borrow::Cow<'static, str>, Option<u64>) =
            sel_session
                .map(|s| (s.status.label(), s.started.map(|t| t.elapsed().as_secs())))
                .unwrap_or((
                    std::borrow::Cow::Borrowed(sel_pi.map_or("Stopped", |pi| self.idle_word(pi))),
                    None,
                ));
        let sel_status: &str = &sel_status_text;
        let sel_fg = sel_session.and_then(|s| s.fg_name.as_deref());
        let usage_note = sel_session.and_then(|s| s.usage).map(pane_usage_note);
        // Context left and session cost from Claude Code's status line.
        let claude_note = sel_session
            .and_then(|s| s.claude_usage.as_ref())
            .and_then(|(u, _)| crate::usage::pane_note(u));
        let scroll_note = sel_session.and_then(|s| {
            let n = s.parser.screen().scrollback();
            if n == 0 {
                return None;
            }
            if panel.width < 70 || self.search.active {
                Some(format!("↑{n} · Shift+End"))
            } else {
                let fresh = s
                    .last_output
                    .is_some_and(|t| t.elapsed() < std::time::Duration::from_secs(5));
                scroll_note_text(n, fresh)
            }
        });
        let zoom_active = self.zoom && self.mode == Mode::Focus;
        // Usage and zoom ride in the top-right title; compute them first so the
        // left title can budget its width cleanly.
        let claude_note = claude_note.filter(|_| panel.width >= 90);
        let ctx_low = claude_note.is_some()
            && sel_session
                .and_then(|s| s.claude_usage.as_ref())
                .and_then(|(u, _)| u.ctx_left_pct())
                .is_some_and(|l| l < crate::usage::LOW_LEFT_PCT);
        let sel_proj_status = sel_pi.and_then(|pi| self.cfg.projects.get(pi)).map(|p| {
            let sel_phase = sel_session.map(|s| s.phase());
            let (disp_status, disp_style) =
                pane_status_display(sel_status, sel_uptime, self.tick, p.kind, sel_phase);
            let badge_w = 6 + width(p.kind.as_str()) + width(&disp_status);
            (p, disp_status, disp_style, badge_w)
        });
        let sel_badge_w = sel_proj_status.as_ref().map(|(_, _, _, w)| *w);
        let mut right_spans: Vec<Span<'static>> = Vec::new();
        let mut top_right_w: usize = 0;
        if panel.width >= 24 && (zoom_active || panel.width >= 48) {
            if zoom_active {
                right_spans.push(Span::styled(
                    " ZOOM ",
                    Style::default()
                        .fg(Color::Green)
                        .add_modifier(ratatui::style::Modifier::BOLD),
                ));
                top_right_w += 6;
            }
            if panel.width >= 48 {
                let extra = match (claude_note.as_deref(), usage_note.as_deref()) {
                    (Some(a), Some(b)) => Some(format!("{a} · {b}")),
                    (Some(a), None) => Some(a.to_string()),
                    (None, Some(b)) => Some(b.to_string()),
                    (None, None) => None,
                };
                if let Some(extra) = extra {
                    let prefix = if zoom_active { "· " } else { " " };
                    let text = format!("{prefix}{extra} ");
                    let tw = width(&text);
                    let remaining_if_added = usize::from(panel.width.saturating_sub(2))
                        .saturating_sub(top_right_w + tw + 1);
                    let min_left = sel_badge_w.map(|b| b + 4).unwrap_or(0);
                    if remaining_if_added >= min_left {
                        top_right_w += tw;
                        right_spans.push(Span::styled(
                            text,
                            if ctx_low {
                                Style::default().fg(Color::Yellow)
                            } else {
                                Style::default().add_modifier(ratatui::style::Modifier::DIM)
                            },
                        ));
                    }
                }
            }
        }
        let left_budget =
            usize::from(panel.width.saturating_sub(2)).saturating_sub(top_right_w + 1);
        // The mode shows in the border color and the status-bar chip, so the
        // title keeps only what the session is and how it is doing.
        let title = sel_proj_status
            .map(|(p, disp_status, disp_style, badge_w)| {
                let name_budget = left_budget.saturating_sub(badge_w);
                let raw_name = sanitize_chrome_line(&live_pane_title(p, sel_fg));
                let raw_branch = sel_pi
                    .and_then(|pi| self.branch_of(pi))
                    .map(|b| format!(" ⎇{}", sanitize_chrome_line(b)))
                    .unwrap_or_default();
                let name_fit = fit(&raw_name, name_budget.max(4));
                let branch_budget = name_budget.saturating_sub(width(&name_fit));
                let branch_fit = if branch_budget >= 4 && !raw_branch.is_empty() {
                    fit(&raw_branch, branch_budget)
                } else {
                    String::new()
                };
                Line::from(vec![
                    Span::styled(
                        name_fit,
                        Style::default().add_modifier(ratatui::style::Modifier::BOLD),
                    ),
                    Span::styled(branch_fit, Style::default().fg(Color::Magenta)),
                    Span::raw(" ["),
                    Span::styled(
                        p.kind.as_str(),
                        Style::default()
                            .fg(kind_color(p.kind))
                            .add_modifier(ratatui::style::Modifier::BOLD),
                    ),
                    Span::raw(" · "),
                    Span::styled(disp_status, disp_style),
                    Span::raw("]"),
                ])
            })
            .unwrap_or_else(|| {
                if !self.cfg.projects.is_empty() && !self.filter_buf.is_empty() {
                    let q = sanitize_chrome_line(&self.filter_buf.as_str());
                    let q_fit = fit(&q, left_budget.saturating_sub(22).max(4));
                    Line::from(vec![
                        Span::styled(
                            format!("Filter: \"{q_fit}\""),
                            Style::default().add_modifier(ratatui::style::Modifier::BOLD),
                        ),
                        Span::raw(" ["),
                        Span::styled(
                            "0 matches",
                            Style::default()
                                .fg(Color::Magenta)
                                .add_modifier(ratatui::style::Modifier::BOLD),
                        ),
                        Span::raw("]"),
                    ])
                } else {
                    Line::from("No projects · press a to add")
                }
            });
        let mut block = Block::default()
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(pane_border_style(self.mode == Mode::Focus))
            .title(title);
        if !right_spans.is_empty() {
            block = block.title_top(Line::from(right_spans).right_aligned());
        }
        let mut bottom_right: Vec<Span<'static>> = Vec::new();
        let mut bottom_right_w: usize = 0;
        if let Some(scroll) = scroll_note.as_ref().filter(|_| panel.width >= 30) {
            let s_text = format!(" {scroll} ");
            bottom_right_w += width(&s_text);
            bottom_right.push(Span::styled(
                s_text,
                Style::default()
                    .fg(Color::Yellow)
                    .add_modifier(ratatui::style::Modifier::BOLD),
            ));
        }
        // Exited session banner sits in the bottom border so it never hides
        // the final line of stdout/stderr.
        if let Some(s) = sel_session.filter(|s| !s.status.is_running() && !s.dismissed_exit) {
            if panel.width >= 30 {
                let bg = if s.status.needs_attention() {
                    Color::Red
                } else {
                    Color::DarkGray
                };
                let status_text = format!(" {} ", s.status);
                let hint_text = if scroll_note.is_some() || panel.width < 48 {
                    " r restart "
                } else {
                    " Enter/r restart · Esc dismiss "
                };
                bottom_right_w += width(&status_text) + width(hint_text);
                bottom_right.push(Span::styled(
                    status_text,
                    Style::default()
                        .fg(Color::White)
                        .bg(bg)
                        .add_modifier(ratatui::style::Modifier::BOLD),
                ));
                bottom_right.push(Span::styled(
                    hint_text,
                    Style::default().add_modifier(ratatui::style::Modifier::DIM),
                ));
            }
        }
        if !bottom_right.is_empty() {
            block = block.title_bottom(Line::from(bottom_right).right_aligned());
        }
        if self.search.active && self.search.pi == sel_pi && !self.search.buf.is_empty() {
            let find_budget = usize::from(panel.width.saturating_sub(2))
                .saturating_sub(bottom_right_w + usize::from(bottom_right_w > 0));
            if find_budget >= 10 {
                let q = sanitize_chrome_line(&self.search.buf.as_str());
                let q_fit = fit(&q, find_budget.saturating_sub(24).clamp(1, 12));
                let label = if self.search.matches.is_empty() {
                    format!(" Find \"{q_fit}\": 0 · Esc ")
                } else {
                    format!(
                        " Find \"{q_fit}\": {}/{} · F3/⇧F3 · Esc ",
                        self.search.idx + 1,
                        self.search.matches.len()
                    )
                };
                block = block.title_bottom(Line::from(Span::styled(
                    fit(&label, find_budget),
                    Style::default()
                        .fg(if self.search.matches.is_empty() {
                            Color::Red
                        } else {
                            Color::Black
                        })
                        .bg(if self.search.matches.is_empty() {
                            Color::Reset
                        } else {
                            Color::Yellow
                        })
                        .add_modifier(ratatui::style::Modifier::BOLD),
                )));
            }
        }
        let inner = block.inner(panel);
        f.render_widget(block, panel);
        if let Some(s) = sel_session {
            let screen = s.parser.screen();
            s.paint_cached(
                &mut self.pane_cache.borrow_mut(),
                sel_pi.unwrap_or(usize::MAX),
                f.buffer_mut(),
                inner,
            );
            if self.search.active && self.search.pi == sel_pi && !self.search.buf.is_empty() {
                let active_match = self.search.matches.get(self.search.idx).copied();
                let other_hit = Style::default().bg(Color::Yellow).fg(Color::Black);
                let cur_hit = Style::default()
                    .bg(Color::Cyan)
                    .fg(Color::Black)
                    .add_modifier(ratatui::style::Modifier::BOLD);
                for (vis_row, logical_line, cs, ce) in
                    s.visible_search_hits(&self.search.buf.as_str())
                {
                    if vis_row >= inner.height {
                        continue;
                    }
                    let is_cur =
                        active_match.is_some_and(|m| m.line == logical_line && m.col_start == cs);
                    let style = if is_cur { cur_hit } else { other_hit };
                    for col in cs..ce.min(inner.width) {
                        if let Some(cell) =
                            f.buffer_mut().cell_mut((inner.x + col, inner.y + vis_row))
                        {
                            cell.set_style(style);
                        }
                    }
                }
            }
            if let Some(sel) = self.sel.filter(|x| x.moved && Some(x.pi) == sel_pi) {
                // Drawn over the cached paint, so selecting never rebuilds it.
                let hit = Style::default().bg(Color::Blue).fg(Color::White);
                if inner.width > 0 {
                    let ((r0, c0), (r1, c1)) = sel.span();
                    let max_col = inner.width - 1;
                    for row in r0..=r1.min(inner.height.saturating_sub(1)) {
                        let col_start = if row == r0 { c0 } else { 0 };
                        let col_end = if row == r1 { c1.min(max_col) } else { max_col };
                        for col in col_start..=col_end {
                            if let Some(cell) =
                                f.buffer_mut().cell_mut((inner.x + col, inner.y + row))
                            {
                                cell.set_style(hit);
                            }
                        }
                    }
                }
            }
            let scrollback_len = screen.scrollback_len();
            if scrollback_len > 0 {
                scrollbar(
                    f,
                    panel,
                    scrollback_len + 1,
                    scrollback_len.saturating_sub(s.scroll),
                );
            }
            if self.mode == Mode::Focus && s.scroll == 0 && !screen.hide_cursor() {
                let (r, c) = screen.cursor_position();
                if r < inner.height && c < inner.width {
                    f.set_cursor_position((inner.x + c, inner.y + r));
                }
            }
        } else if let Some(pi) = sel_pi.filter(|&pi| !self.is_starting(pi)) {
            let p = &self.cfg.projects[pi];
            let max_val = usize::from(inner.width).saturating_sub(14).max(10);
            let mut rows = vec![
                (
                    "Folder   ",
                    shorten_middle(
                        &sanitize_chrome_line(&p.path.display().to_string()),
                        max_val,
                    ),
                ),
                (
                    "Command  ",
                    fit(&sanitize_chrome_line(&join_command(&p.command)), max_val),
                ),
            ];
            let tight = inner.height < 8;
            if !tight {
                if let Some(sup) = &p.reports_to {
                    rows.push(("Reports  ", fit(&sanitize_chrome_line(sup), max_val)));
                }
                if p.autostart {
                    rows.push(("Auto     ", "starts with manager".to_string()));
                }
            }
            let row_w = rows
                .iter()
                .map(|(k, v)| width(k) + width(v))
                .max()
                .unwrap_or(0);
            let kind_tag = format!("[{}]", p.kind.as_str());
            let name_max = usize::from(inner.width)
                .saturating_sub(width(&kind_tag) + 1)
                .max(4);
            let mut card = vec![Line::from(vec![
                Span::styled(
                    fit(&sanitize_chrome_line(&p.name), name_max),
                    Style::default()
                        .fg(Color::Cyan)
                        .add_modifier(ratatui::style::Modifier::BOLD),
                ),
                Span::raw(" "),
                Span::styled(
                    kind_tag,
                    Style::default()
                        .fg(kind_color(p.kind))
                        .add_modifier(ratatui::style::Modifier::BOLD),
                ),
            ])];
            if !tight {
                card.push(Line::from(""));
            }
            for (k, v) in rows {
                let pad_r = row_w.saturating_sub(width(k) + width(&v));
                card.push(Line::from(vec![
                    Span::styled(k, Style::default().fg(Color::DarkGray)),
                    Span::raw(v),
                    Span::raw(" ".repeat(pad_r)),
                ]));
            }
            let mut hints = vec![("Enter", "start"), ("m", "message"), ("e", "edit")];
            if p.has_ledger() {
                hints.push(("h", "history"));
            }
            if !tight {
                card.push(Line::from(""));
            }
            card.push(Line::from(hint_spans(hints_that_fit(
                &hints,
                usize::from(inner.width),
            ))));
            let pad = inner.height.saturating_sub(card.len() as u16) / 2;
            let mut lines: Vec<Line> = (0..pad).map(|_| Line::from("")).collect();
            lines.extend(card);
            f.render_widget(
                Paragraph::new(lines)
                    .alignment(Alignment::Center)
                    .wrap(ratatui::widgets::Wrap { trim: true }),
                inner,
            );
        } else {
            let body = if sel_pi.is_some_and(|pi| self.is_starting(pi)) {
                vec![format!("{} Starting…", spinner_frame(self.tick))]
            } else if !self.cfg.projects.is_empty() && self.order.is_empty() {
                filtered_empty_state_lines(&self.filter_buf.as_str())
            } else {
                empty_state_lines(!self.cfg.projects.is_empty())
            };
            let pad = inner.height.saturating_sub(body.len() as u16) / 2;
            let mut lines: Vec<Line> = (0..pad).map(|_| Line::from("")).collect();
            for (idx, line) in body.iter().enumerate() {
                if idx == 0 {
                    lines.push(Line::from(Span::styled(
                        line.clone(),
                        Style::default()
                            .fg(Color::Cyan)
                            .add_modifier(ratatui::style::Modifier::BOLD),
                    )));
                } else {
                    lines.push(Line::from(Span::styled(
                        line.clone(),
                        Style::default().fg(Color::DarkGray),
                    )));
                }
            }
            f.render_widget(
                Paragraph::new(lines)
                    .alignment(Alignment::Center)
                    .wrap(ratatui::widgets::Wrap { trim: true }),
                inner,
            );
        }
    }
}
