use super::*;

impl App {
    pub(super) fn draw_collapsed_tooltip(&self, f: &mut Frame) {
        let Some(target) = self.hover_row else {
            return;
        };
        let Some(off) = self
            .row_targets
            .iter()
            .skip(self.list_offset)
            .position(|&t| t == Some(target))
        else {
            return;
        };
        let y = self.side_rect.y + 1 + off as u16;
        if y >= self.side_rect.bottom().saturating_sub(1) {
            return;
        }
        let mut spans: Vec<Span<'static>> = Vec::new();
        if let Some(m) = mgmt_row_index(target) {
            if let Some(item) = MGMT_ITEMS.iter().find(|it| it.idx == m) {
                spans.push(Span::styled(
                    format!(" {} ({}) ", item.label, item.key),
                    Style::default()
                        .fg(Color::Cyan)
                        .add_modifier(ratatui::style::Modifier::BOLD),
                ));
            }
        } else if let Some(&pi) = self.order.get(target) {
            let Some(p) = self.cfg.projects.get(pi) else {
                return;
            };
            let sess = self.sessions.get(pi).and_then(|o| o.as_ref());
            let fg = sess.and_then(|s| s.fg_name.as_deref());
            let name = sanitize_chrome_line(live_name(p, fg));
            let max_tip = usize::from(f.area().width.saturating_sub(self.side_rect.right()));
            let name_cap = max_tip.saturating_sub(14).max(8).min(max_tip);
            spans.push(Span::styled(
                fit(&format!(" {} · {name} ", target + 1), name_cap),
                Style::default()
                    .fg(kind_color(p.kind))
                    .add_modifier(ratatui::style::Modifier::BOLD),
            ));
            if let Some(s) = sess {
                if s.status.is_running() {
                    if p.kind == Kind::Agent && s.phase() == AgentPhase::NeedsInput {
                        let ask = sanitize_chrome_line(
                            s.prompt_hint.as_deref().unwrap_or("Awaiting orders"),
                        );
                        spans.push(Span::styled(
                            format!("? {} ", fit(&ask, 42.min(max_tip))),
                            Style::default()
                                .fg(Color::Yellow)
                                .add_modifier(ratatui::style::Modifier::BOLD),
                        ));
                    } else if p.kind == Kind::Agent {
                        spans.push(Span::styled(
                            format!("{} ", s.phase().word()),
                            Style::default().fg(Color::Green),
                        ));
                    } else if let Some(u) = s.usage {
                        spans.push(Span::styled(
                            format!("{} ", usage_label(u)),
                            Style::default().fg(Color::Green),
                        ));
                    }
                } else {
                    let st = status_style(&s.status.label());
                    // Tooltip background is DarkGray: raise DarkGray text to Gray so Exited (0) stays readable.
                    let st = if st.fg == Some(Color::DarkGray) {
                        Style::default().fg(Color::Gray)
                    } else {
                        st
                    };
                    let status_s = sanitize_chrome_line(&s.status.to_string());
                    spans.push(Span::styled(format!("{} ", fit(&status_s, max_tip)), st));
                }
            } else {
                spans.push(Span::styled(
                    format!("{} ", self.idle_word(pi)),
                    Style::default().fg(Color::Gray),
                ));
            }
        } else {
            return;
        }
        let max_w = f.area().width.saturating_sub(self.side_rect.right());
        let tip_w = spans
            .iter()
            .map(|s| width(s.content.as_ref()))
            .sum::<usize>()
            .min(usize::from(max_w)) as u16;
        if tip_w < 3 {
            return;
        }
        let rect = Rect::new(self.side_rect.right(), y, tip_w, 1);
        f.render_widget(ratatui::widgets::Clear, rect);
        f.render_widget(
            Paragraph::new(Line::from(spans)).style(Style::default().bg(Color::DarkGray)),
            rect,
        );
    }

    pub(crate) fn draw_sidebar(&mut self, f: &mut Frame, panel: Rect) {
        // A Management pick lives only while the manager has the keyboard.
        if self.mode != Mode::Manager {
            self.mgmt_sel = None;
        }
        let sel_pi = if self.mgmt_sel.is_some() {
            None
        } else {
            self.order.get(self.selected).copied()
        };
        let collapsed = self.sidebar_collapsed;
        let inner_w = (panel.width as usize).saturating_sub(2);
        enum SidebarRow {
            Header(Line<'static>),
            Project {
                pi: usize,
                n: usize,
                is_running: bool,
                needs_att: bool,
                status: std::borrow::Cow<'static, str>,
                agent_phase: Option<AgentPhase>,
            },
            PromptSub {
                pi: usize,
                needs_input: bool,
            },
            Empty(&'static str),
            Blank,
            MgmtHeader(&'static str),
            MgmtItem {
                idx: usize,
                label: &'static str,
                key: &'static str,
                open: bool,
            },
        }
        let mut rows_meta: Vec<SidebarRow> = Vec::with_capacity(self.order.len() + 14);
        let mut targets = std::mem::take(&mut self.row_targets);
        targets.clear();
        let mut sel_row: Option<usize> = None;
        let mut n = 0;
        let running: Vec<bool> = self
            .sessions
            .iter()
            .map(|o| o.as_ref().map(|s| s.status.is_running()).unwrap_or(false))
            .collect();
        let groups: Vec<(&str, Option<Kind>)> = if self.attention_sort {
            vec![("Attention", None)]
        } else {
            vec![
                ("Agents", Some(Kind::Agent)),
                ("Services", Some(Kind::Service)),
            ]
        };
        for (title, kind_filter) in groups {
            let hdr = match kind_filter {
                Some(k) => {
                    let (up, total) = group_counts(&self.cfg.projects, &running, k);
                    if collapsed {
                        compact_group_header(k, up, total)
                    } else {
                        group_header(title, k, up, total)
                    }
                }
                None => {
                    let up = self.order.iter().filter(|&&pi| running[pi]).count();
                    let total = self.order.len();
                    if collapsed {
                        Line::from(vec![
                            Span::styled(
                                "!",
                                Style::default()
                                    .fg(Color::Yellow)
                                    .add_modifier(ratatui::style::Modifier::BOLD),
                            ),
                            Span::styled(
                                format!("{up}/{total}"),
                                Style::default().add_modifier(ratatui::style::Modifier::DIM),
                            ),
                        ])
                    } else {
                        Line::from(vec![
                            Span::styled(
                                title.to_string(),
                                Style::default()
                                    .fg(Color::Yellow)
                                    .add_modifier(ratatui::style::Modifier::BOLD),
                            ),
                            Span::styled(
                                format!(" ({up}/{total})"),
                                Style::default().add_modifier(ratatui::style::Modifier::DIM),
                            ),
                        ])
                    }
                }
            };
            rows_meta.push(SidebarRow::Header(hdr));
            targets.push(None);
            let mut any = false;
            for &pi in self
                .order
                .iter()
                .filter(|&&i| kind_filter.is_none_or(|k| self.cfg.projects[i].kind == k))
            {
                any = true;
                n += 1;
                let p = &self.cfg.projects[pi];
                let sess = self.sessions[pi].as_ref();
                let is_running = sess.is_some_and(|s| s.status.is_running());
                let needs_att = sess.is_some_and(|s| s.status.needs_attention());
                let status = sess
                    .map(|s| s.status.label())
                    .unwrap_or(std::borrow::Cow::Borrowed(self.idle_word(pi)));
                let agent_phase = if p.kind == Kind::Agent && is_running {
                    sess.map(|s| s.phase())
                } else {
                    None
                };
                if Some(pi) == sel_pi {
                    sel_row = Some(rows_meta.len());
                }
                targets.push(Some(n - 1));
                rows_meta.push(SidebarRow::Project {
                    pi,
                    n,
                    is_running,
                    needs_att,
                    status,
                    agent_phase,
                });
                if !collapsed
                    && agent_phase == Some(AgentPhase::NeedsInput)
                    && sess.and_then(|s| s.prompt_hint.as_deref()).is_some()
                {
                    targets.push(Some(n - 1));
                    rows_meta.push(SidebarRow::PromptSub {
                        pi,
                        needs_input: true,
                    });
                }
            }
            if !any {
                targets.push(None);
                let empty_msg = if collapsed {
                    "  -"
                } else if self.cfg.projects.is_empty() && kind_filter == Some(Kind::Agent) {
                    "  (none · a to add)"
                } else {
                    "  (none)"
                };
                rows_meta.push(SidebarRow::Empty(empty_msg));
            }
        }
        rows_meta.push(SidebarRow::Blank);
        targets.push(None);
        let mut section = "";
        for item in MGMT_ITEMS {
            if item.section != section {
                section = item.section;
                rows_meta.push(SidebarRow::MgmtHeader(section));
                targets.push(None);
            }
            let open = match item.idx {
                0 => self.procs.is_some(),
                1 => self.vault_modal.as_ref().is_some_and(VaultModal::is_env),
                2 => self.vault_modal.as_ref().is_some_and(VaultModal::is_skill),
                3 => self.vault_modal.as_ref().is_some_and(VaultModal::is_mcp),
                4 => self.vault_modal.as_ref().is_some_and(VaultModal::is_ref),
                5 => self.history.as_ref().is_some_and(|h| h.kind == "Lessons"),
                6 => self.vault_modal.as_ref().is_some_and(VaultModal::is_model),
                7 => self.vault_modal.as_ref().is_some_and(VaultModal::is_server),
                8 => self
                    .vault_modal
                    .as_ref()
                    .is_some_and(VaultModal::is_setting),
                9 => self.prompts.is_some(),
                10 => self.vault_modal.as_ref().is_some_and(VaultModal::is_cli),
                15 => self.agents.is_some(),
                11 => self.vault_modal.as_ref().is_some_and(VaultModal::is_plugin),
                12..=14 => self.info.as_ref().is_some_and(|v| {
                    use super::info::InfoKind;
                    let want = [InfoKind::Sync, InfoKind::Usage, InfoKind::Doctor];
                    v.kind == want[item.idx - 12]
                }),
                _ => false,
            };
            if self.mgmt_sel == Some(item.idx) {
                sel_row = Some(rows_meta.len());
            }
            rows_meta.push(SidebarRow::MgmtItem {
                idx: item.idx,
                label: item.label,
                key: item.key,
                open,
            });
            targets.push(Some(item.row_id));
        }
        let total_items = rows_meta.len();
        let visible_rows = (panel.height as usize).saturating_sub(2).max(1);
        if let Some(sr) = sel_row {
            // Keep a prompt sub-row below the selection inside the viewport,
            // and bring the group header back into view when scrolling up.
            let has_prompt_sub = targets.get(sr + 1) == targets.get(sr) && targets[sr].is_some();
            if has_prompt_sub {
                self.list_offset = keep_visible(self.list_offset, sr + 1, visible_rows);
            }
            let top_target = if self.mgmt_sel.is_none() && self.selected == 0 {
                0
            } else if sr > 0 && targets[sr - 1].is_none() {
                sr - 1
            } else {
                sr
            };
            self.list_offset = keep_visible(self.list_offset, top_target, visible_rows);
            self.list_offset = keep_visible(self.list_offset, sr, visible_rows);
        }
        self.list_offset = self
            .list_offset
            .min(total_items.saturating_sub(visible_rows));
        self.row_targets = targets;

        // Materialize ListItems ONLY for the visible viewport slice.
        let end = (self.list_offset + visible_rows).min(total_items);
        let mut window: Vec<ListItem> = Vec::with_capacity(end.saturating_sub(self.list_offset));
        for row_meta in rows_meta
            .into_iter()
            .skip(self.list_offset)
            .take(visible_rows)
        {
            match row_meta {
                SidebarRow::Header(hdr) => window.push(ListItem::new(hdr)),
                SidebarRow::Empty(msg) => window.push(
                    ListItem::new(msg)
                        .style(Style::default().add_modifier(ratatui::style::Modifier::DIM)),
                ),
                SidebarRow::Blank => window.push(ListItem::new(Line::from(""))),
                SidebarRow::MgmtHeader(title) => {
                    let short = match title {
                        "Assets" => "Ast",
                        "Knowledge" => "Knw",
                        "Connections" => "Con",
                        _ => "Mgmt",
                    };
                    window.push(ListItem::new(Line::from(Span::styled(
                        if collapsed { short } else { title },
                        Style::default()
                            .fg(Color::Gray)
                            .add_modifier(ratatui::style::Modifier::BOLD),
                    ))));
                }
                SidebarRow::MgmtItem {
                    idx,
                    label,
                    key,
                    open,
                } => {
                    let row_style = if open || self.mgmt_sel == Some(idx) {
                        selected_row_style()
                    } else {
                        Style::default()
                    };
                    let line = if collapsed {
                        Line::from(format!("  {key}"))
                    } else {
                        Line::from(vec![
                            Span::styled(
                                format!("  {key} "),
                                Style::default().add_modifier(ratatui::style::Modifier::DIM),
                            ),
                            Span::raw(format!(" {label}")),
                        ])
                    };
                    window.push(ListItem::new(line).style(row_style));
                }
                SidebarRow::PromptSub { pi, needs_input } => {
                    let ask = self.sessions[pi]
                        .as_ref()
                        .and_then(|s| s.prompt_hint.as_deref())
                        .unwrap_or("");
                    let sub_bar = if needs_input {
                        Span::styled(
                            "▎  ",
                            Style::default()
                                .fg(Color::Yellow)
                                .add_modifier(ratatui::style::Modifier::BOLD),
                        )
                    } else {
                        Span::raw("   ")
                    };
                    window.push(ListItem::new(Line::from(vec![
                        sub_bar,
                        Span::styled(
                            fit(&sanitize_chrome_line(ask), inner_w.saturating_sub(3)),
                            Style::default().fg(Color::Yellow),
                        ),
                    ])));
                }
                SidebarRow::Project {
                    pi,
                    n,
                    is_running,
                    needs_att,
                    status,
                    agent_phase,
                } => {
                    let p = &self.cfg.projects[pi];
                    let k = p.kind;
                    let sess = self.sessions[pi].as_ref();
                    let status: &str = &status;
                    let fg = sess.and_then(|s| s.fg_name.as_deref());
                    let tree = if self.attention_sort {
                        ""
                    } else {
                        self.rank_prefixes.get(pi).map(String::as_str).unwrap_or("")
                    };
                    let mark = if Some(pi) == sel_pi { "▎" } else { " " };
                    let row_style = if Some(pi) == sel_pi {
                        selected_row_style()
                    } else if is_running {
                        Style::default().add_modifier(ratatui::style::Modifier::BOLD)
                    } else {
                        Style::default().add_modifier(ratatui::style::Modifier::DIM)
                    };
                    let needs_input = agent_phase == Some(AgentPhase::NeedsInput);
                    let done_unacked =
                        agent_phase == Some(AgentPhase::Done) && sess.is_some_and(|s| !s.acked);
                    let mark = if (needs_input || done_unacked || needs_att) && Some(pi) != sel_pi {
                        "▎"
                    } else {
                        mark
                    };
                    let mark_style = if needs_input {
                        Style::default()
                            .fg(Color::Yellow)
                            .add_modifier(ratatui::style::Modifier::BOLD)
                    } else if needs_att {
                        Style::default()
                            .fg(Color::Red)
                            .add_modifier(ratatui::style::Modifier::BOLD)
                    } else if done_unacked {
                        Style::default()
                            .fg(Color::Green)
                            .add_modifier(ratatui::style::Modifier::BOLD)
                    } else {
                        row_style
                    };
                    let status_span_style = if Some(pi) == sel_pi {
                        if needs_input {
                            row_style.fg(Color::Yellow)
                        } else if needs_att {
                            row_style.fg(Color::Red)
                        } else if done_unacked {
                            row_style.fg(Color::Green)
                        } else {
                            row_style
                        }
                    } else {
                        let (base_fg, is_bold) = if let Some(ph) = agent_phase {
                            match ph {
                                AgentPhase::Working => (Color::Cyan, true),
                                AgentPhase::NeedsInput => (Color::Yellow, true),
                                AgentPhase::Done => (Color::Green, true),
                                AgentPhase::Idle => (Color::DarkGray, false),
                            }
                        } else if is_running {
                            (Color::Green, true)
                        } else if status == "Starting" {
                            (Color::Cyan, true)
                        } else if needs_att {
                            (Color::Red, true)
                        } else {
                            (Color::DarkGray, false)
                        };
                        let mut st = Style::default().fg(base_fg);
                        if is_bold {
                            st = st.add_modifier(ratatui::style::Modifier::BOLD);
                        }
                        st
                    };
                    let detail_style = if Some(pi) == sel_pi {
                        Style::default()
                            .remove_modifier(ratatui::style::Modifier::BOLD)
                            .add_modifier(ratatui::style::Modifier::REVERSED)
                    } else {
                        Style::default().add_modifier(ratatui::style::Modifier::DIM)
                    };
                    let tree_style = if Some(pi) == sel_pi {
                        row_style
                    } else {
                        Style::default().fg(Color::DarkGray)
                    };
                    if collapsed {
                        let icon_str = if let Some(ph) = agent_phase {
                            ph.icon(self.tick).0
                        } else if is_running || status == "Starting" {
                            spinner_frame(self.tick).to_string()
                        } else {
                            status_glyph(status, self.tick).to_string()
                        };
                        let num_str = if n < 10 {
                            format!("{n} ")
                        } else {
                            format!("{n:>2}")
                        };
                        let badge_span = if needs_att {
                            Span::styled(" !", status_span_style)
                        } else if tree.contains('★') {
                            Span::styled(" ★", tree_style)
                        } else if p.pinned {
                            Span::styled(" *", row_style)
                        } else {
                            Span::raw("  ")
                        };
                        let num_style = if needs_input {
                            mark_style
                        } else {
                            row_name_style(Some(pi) == sel_pi, status, p.kind)
                        };
                        let row = ListItem::new(Line::from(vec![
                            Span::styled(mark, mark_style),
                            Span::styled(num_str, num_style),
                            Span::styled(icon_str, status_span_style),
                            badge_span,
                        ]));
                        window.push(if Some(pi) == sel_pi {
                            row.style(selected_row_style())
                        } else {
                            row
                        });
                        continue;
                    }
                    let pin = if p.pinned { "*" } else { "" };
                    let retry = if p.kind == Kind::Service && p.restart_on_crash {
                        "~"
                    } else {
                        ""
                    };
                    let shown =
                        sanitize_chrome_line(&format!("{tree}{}{pin}{retry}", live_name(p, fg)));
                    let shown_name: &str = &shown;
                    let prefix = format!("{mark}{n} ");
                    let status_full = if let Some(ph) = agent_phase {
                        ph.icon(self.tick).0
                    } else if status == "Starting" {
                        format!("{}", spinner_frame(self.tick))
                    } else {
                        format!("{}", status_glyph(status, self.tick))
                    };
                    let (status_w, name_w, detail_w) = row_widths(
                        inner_w,
                        prefix.chars().count(),
                        width(&status_full),
                        width(shown_name),
                    );
                    let detail_fit = if detail_w > 0 {
                        let mut detail = String::new();
                        if !is_running && status != "Stopped" {
                            detail.push(' ');
                            detail.push_str(status);
                        }
                        if is_running {
                            if let Some(s) = sess {
                                if let Some(u) = s.usage {
                                    if over_mem_limit(u, self.cfg.mem_limit_bytes()) {
                                        detail.push_str(" · !MEM");
                                    }
                                }
                                if p.kind == Kind::Agent {
                                    let quiet = s.last_output.map(|t| t.elapsed().as_secs());
                                    if let Some(note) = idle_note(s.phase(), quiet) {
                                        detail.push_str(" · ");
                                        detail.push_str(&note);
                                    } else if s.phase() == AgentPhase::Done && !s.acked {
                                        detail.push_str(" · new");
                                    }
                                    if let Some(note) = s
                                        .claude_usage
                                        .as_ref()
                                        .and_then(|(u, _)| crate::usage::sidebar_note(u))
                                    {
                                        detail.push_str(" · ");
                                        detail.push_str(&note);
                                    }
                                }
                                if let Some(started) = s.started {
                                    detail.push(' ');
                                    detail.push_str(&uptime_label(started.elapsed().as_secs()));
                                }
                                if let Some(u) = s.usage {
                                    detail.push_str(" · ");
                                    detail.push_str(&usage_label(u));
                                }
                            }
                        }
                        if let Some(b) = self.branch_of(pi) {
                            detail.push_str(" ⎇");
                            detail.push_str(b);
                        }
                        if k == Kind::Service && !is_bare_shell(&p.command) {
                            detail.push(' ');
                            detail.push_str(&p.command.join(" "));
                        } else if let Some(tag) = agent_tag(p) {
                            detail.push(' ');
                            detail.push_str(tag);
                        }
                        if let Some((host, _)) = remote(&p.path) {
                            let short_host = host.rsplit('@').next().unwrap_or(host);
                            detail.push_str(&format!(" @{short_host}"));
                        }
                        fit(&sanitize_chrome_line(&detail), detail_w)
                    } else {
                        String::new()
                    };
                    let name_fit = fit(shown_name, name_w);
                    let lines_w = tree.chars().take_while(|&c| c != '★').count();
                    let split = name_fit
                        .char_indices()
                        .nth(lines_w)
                        .map_or(name_fit.len(), |(at, _)| at);
                    let (name_head, name_tail) =
                        (name_fit[..split].to_string(), name_fit[split..].to_string());
                    let row = ListItem::new(Line::from(vec![
                        Span::styled(mark, mark_style),
                        Span::styled(format!("{n} "), row_style),
                        Span::styled(fit(&status_full, status_w), status_span_style),
                        Span::raw(" "),
                        Span::styled(name_head, tree_style),
                        Span::styled(
                            name_tail,
                            if needs_input && Some(pi) != sel_pi {
                                mark_style
                            } else {
                                row_name_style(Some(pi) == sel_pi, status, p.kind)
                            },
                        ),
                        Span::styled(detail_fit, detail_style),
                    ]));
                    window.push(if Some(pi) == sel_pi {
                        row.style(selected_row_style())
                    } else {
                        row
                    });
                }
            }
        }
        let mut block = Block::default()
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(sidebar_border_style(self.mode == Mode::Focus));
        if collapsed {
            block = block.title(Line::from(Span::styled(
                " [>] ",
                Style::default()
                    .fg(Color::Cyan)
                    .add_modifier(ratatui::style::Modifier::BOLD),
            )));
        } else {
            let full_title = list_title(self.cfg.projects.len(), self.order.len());
            let title = if width(&full_title) + 6 <= usize::from(panel.width) {
                full_title
            } else if self.order.len() == self.cfg.projects.len() {
                "Squad".to_string()
            } else {
                format!("Squad ({}/{})", self.order.len(), self.cfg.projects.len())
            };
            let used_left = width(&title) + 2;
            block = block.title(title);
            let mut right_spans = Vec::new();
            let mut avail_right =
                usize::from(panel.width.saturating_sub(2)).saturating_sub(used_left + 3);
            if !self.filter_buf.is_empty() && avail_right >= 6 {
                let q = fit(&self.filter_buf.as_str(), (avail_right - 3).min(8));
                let chip = format!(" /{q} ");
                avail_right = avail_right.saturating_sub(width(&chip));
                right_spans.push(Span::styled(
                    chip,
                    Style::default()
                        .fg(Color::Magenta)
                        .add_modifier(ratatui::style::Modifier::BOLD),
                ));
            }
            if self.attention_sort && avail_right >= 4 {
                right_spans.push(Span::styled(
                    " ⇅! ",
                    Style::default()
                        .fg(Color::Yellow)
                        .add_modifier(ratatui::style::Modifier::BOLD),
                ));
            }
            right_spans.push(Span::styled(
                "[<]",
                Style::default().add_modifier(ratatui::style::Modifier::DIM),
            ));
            block = block.title_top(Line::from(right_spans).right_aligned());
            // Waiting questions stay readable when their rows scroll away.
            if let Some(note) = self.waiting_summary_text(usize::from(panel.width)) {
                block = block.title_bottom(Line::from(Span::styled(
                    note,
                    Style::default()
                        .fg(Color::Yellow)
                        .add_modifier(ratatui::style::Modifier::BOLD),
                )));
            }
        }
        f.render_widget(List::new(window).block(block), panel);
        if total_items > visible_rows {
            scrollbar(
                f,
                panel,
                total_items.saturating_sub(visible_rows) + 1,
                self.list_offset,
            );
        }
    }
}
