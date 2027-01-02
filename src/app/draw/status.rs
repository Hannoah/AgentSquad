use super::*;

impl App {
    pub(crate) fn status_chip(&self) -> (&'static str, Style) {
        if self.has_confirm_modal() {
            return (
                " CONFIRM ",
                Style::default().fg(Color::White).bg(Color::Red),
            );
        }
        if self.palette.is_some() {
            return (
                " COMMANDS ",
                Style::default().fg(Color::Black).bg(Color::Cyan),
            );
        }
        if self.vault_modal.is_some() {
            return (" VAULT ", Style::default().fg(Color::Black).bg(Color::Cyan));
        }
        if self.agents.is_some() {
            return (
                " AGENTS ",
                Style::default().fg(Color::Black).bg(Color::Cyan),
            );
        }
        if self.info.is_some() {
            return (" INFO ", Style::default().fg(Color::Black).bg(Color::Cyan));
        }
        if self.procs.is_some() {
            return (" PROCS ", Style::default().fg(Color::Black).bg(Color::Cyan));
        }
        if self.git_view.is_some() {
            return (" GIT ", Style::default().fg(Color::Black).bg(Color::Cyan));
        }
        if let Some(h) = &self.history {
            let lbl = if h.kind == "Lessons" {
                " LESSONS "
            } else {
                " HISTORY "
            };
            return (lbl, Style::default().fg(Color::Black).bg(Color::Cyan));
        }
        if self.prompts.is_some() {
            return (
                " PROMPTS ",
                Style::default().fg(Color::Black).bg(Color::Cyan),
            );
        }
        if self.gsearch.is_some() {
            return (
                " FIND ALL ",
                Style::default().fg(Color::Black).bg(Color::Green),
            );
        }
        if self.quick_reply.is_some() {
            return (
                " REPLY ",
                Style::default().fg(Color::Black).bg(Color::Yellow),
            );
        }
        if self.context_menu.is_some() {
            return (" MENU ", Style::default().fg(Color::Black).bg(Color::Cyan));
        }
        let sel_pi = self.order.get(self.selected).copied();
        let focus_scrolled = self.mode == Mode::Focus
            && sel_pi
                .and_then(|pi| self.sessions.get(pi))
                .and_then(|o| o.as_ref())
                .is_some_and(|s| s.scroll > 0);
        if focus_scrolled {
            (
                " SCROLL ",
                Style::default().fg(Color::Black).bg(Color::LightYellow),
            )
        } else {
            mode_chip(self.mode)
        }
    }

    pub(crate) fn draw_status(&mut self, f: &mut Frame, bar_area: Rect) {
        let sel_pi = self.order.get(self.selected).copied();
        let (chip_text, chip_style) = self.status_chip();
        let mut bar = vec![
            Span::styled(
                chip_text,
                chip_style.add_modifier(ratatui::style::Modifier::BOLD),
            ),
            Span::raw(" "),
        ];
        let running_n = self
            .sessions
            .iter()
            .flatten()
            .filter(|s| s.status.is_running())
            .count();
        let failed_n = self
            .sessions
            .iter()
            .flatten()
            .filter(|s| s.status.needs_attention())
            .count();
        let waiting_n = self
            .cfg
            .projects
            .iter()
            .enumerate()
            .filter(|&(pi, p)| {
                p.kind == Kind::Agent
                    && self
                        .sessions
                        .get(pi)
                        .and_then(|o| o.as_ref())
                        .is_some_and(|s| s.phase() == AgentPhase::NeedsInput)
            })
            .count();
        let hide_telemetry = matches!(self.mode, Mode::Filter | Mode::Search | Mode::Send)
            || self.message.0 != self.hints;
        let wait_w = if waiting_n > 0 {
            width(&format!(" ? {waiting_n}")) as u16
        } else {
            0
        };
        let fail_w = if failed_n > 0 {
            width(&format!(" ✖ {failed_n}")) as u16
        } else {
            0
        };
        // Machine load is shown only when the bar has room for it.
        let mut sys_text = if !hide_telemetry && f.area().width >= 70 && self.sys.total > 0 {
            self.sys.summary()
        } else {
            String::new()
        };
        let mut sys_w = if sys_text.is_empty() {
            0
        } else {
            width(&sys_text) as u16 + 3
        };
        // The Claude plan's limits, so nobody has to ask Claude Code for /usage.
        let now_secs = SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        // The selected agent's plan windows: Claude from its status line,
        // Codex/Copilot/Muse from what `poll_other_limits` read.
        let sel_stem = sel_pi.and_then(|pi| self.agent_stem(pi));
        let sel_other = crate::usage::OTHER_AGENTS
            .iter()
            .find(|(s, _)| sel_stem.as_deref() == Some(*s));
        let is_claude_sel = sel_other.is_none()
            && (sel_pi.is_some_and(|pi| {
                self.sessions
                    .get(pi)
                    .and_then(|o| o.as_ref())
                    .is_some_and(|s| s.claude_usage.is_some())
            }) || sel_stem.as_deref() == Some("claude"));
        let (plan_title, wins): (&str, crate::usage::Windows) = if is_claude_sel {
            let (five, seven) = self
                .plan_limits
                .map(|l| l.live(now_secs))
                .unwrap_or((None, None));
            let w = [("5h", five), ("7d", seven)]
                .into_iter()
                .filter_map(|(t, l)| Some((t, l?)))
                .collect();
            ("Claude", w)
        } else {
            sel_other
                .and_then(|(s, title)| {
                    let key = self.limits_key(sel_pi?, s);
                    let w = self.other_limits.get(key)?.iter().copied();
                    Some((
                        *title,
                        w.filter(|(_, l)| crate::usage::live(Some(*l), now_secs).is_some())
                            .collect(),
                    ))
                })
                .unwrap_or(("", Vec::new()))
        };
        let tightest = wins.iter().map(|(_, l)| l.left_pct()).reduce(f64::min);
        // Narrow bars keep the hints, unless a window is running low.
        let plan_low = tightest.is_some_and(|l| l < crate::usage::LOW_LEFT_PCT);
        let plan_crit = tightest.is_some_and(|l| l < crate::usage::CRITICAL_LEFT_PCT);
        let mut plan_text = if (!hide_telemetry && f.area().width >= 90)
            || (plan_low && (!hide_telemetry || plan_crit) && f.area().width >= 60)
        {
            crate::usage::windows_label(&wins, now_secs)
                .map(|l| format!("{plan_title} {l}"))
                .unwrap_or_default()
        } else {
            String::new()
        };
        let plan_style = match tightest {
            Some(l) if l < crate::usage::CRITICAL_LEFT_PCT => Style::default()
                .fg(Color::Red)
                .add_modifier(ratatui::style::Modifier::BOLD),
            Some(l) if l < crate::usage::LOW_LEFT_PCT => Style::default().fg(Color::Yellow),
            _ => Style::default().fg(Color::Cyan),
        };
        let mut plan_w = if plan_text.is_empty() {
            0
        } else {
            width(&plan_text) as u16 + 3
        };
        // A found update stays visible even while the prompt waits for the
        // keyboard (e.g. you are typing into a session): `U` opens it.
        let mut upd_text = if hide_telemetry {
            String::new()
        } else {
            self.update_offer
                .as_ref()
                .filter(|_| !self.confirm_update && !self.updating)
                .map(|t| format!(" ⬆ {t} (U)"))
                .unwrap_or_default()
        };
        let mut upd_w = width(&upd_text) as u16;
        let base_w = summary_width(running_n, self.cfg.projects.len(), failed_n) + wait_w;
        let min_left = (width(chip_text) + 1 + 16) as u16;
        let max_right = bar_area.width.saturating_sub(min_left);
        let mut right_w = base_w + sys_w + plan_w + upd_w;
        if right_w > max_right && sys_w > 0 {
            sys_text.clear();
            sys_w = 0;
            right_w = base_w + plan_w + upd_w;
        }
        if right_w > max_right && upd_w > 0 {
            upd_text.clear();
            upd_w = 0;
            right_w = base_w + plan_w;
        }
        if right_w > max_right && plan_w > 0 && !plan_crit {
            plan_text.clear();
            plan_w = 0;
        }
        let status_row = Layout::default()
            .direction(Direction::Horizontal)
            .constraints([
                Constraint::Min(1),
                Constraint::Length(base_w + sys_w + plan_w + upd_w),
            ])
            .split(bar_area);
        let input_w = (status_row[0].width as usize).saturating_sub(width(chip_text) + 1);
        let focus_scrolled = self.mode == Mode::Focus
            && sel_pi
                .and_then(|pi| self.sessions.get(pi))
                .and_then(|o| o.as_ref())
                .is_some_and(|s| s.scroll > 0);
        // A notice (copied, a session died, memory limit) shows in a terminal
        // too; the hints return when it expires.
        if self.mode == Mode::Focus && self.message.0 == self.hints {
            if focus_scrolled {
                bar.extend(hint_spans(hints_that_fit(
                    &[
                        ("⇧↑↓/⇧PgUp/⇧PgDn", "scroll"),
                        ("Esc/⇧End", "live"),
                        ("Ctrl+Q F", "find"),
                    ],
                    input_w,
                )));
            } else {
                bar.extend(fitted_hints(Mode::Focus, input_w));
            }
        } else if self.mode == Mode::Filter {
            bar.extend(input_line(
                "Filter: ".to_string(),
                &self.filter_buf,
                format!(" ({} matches, Enter keeps, Esc clears)", self.order.len()),
                input_w,
            ));
        } else if self.mode == Mode::Search {
            let status = if self.search.buf.is_empty() {
                " (type to search, Esc clears)".to_string()
            } else if self.search.matches.is_empty() {
                " (0 matches · Esc clears)".to_string()
            } else {
                format!(
                    " ({}/{} · ↑↓ step · Enter keeps · Esc clears)",
                    self.search.idx + 1,
                    self.search.matches.len()
                )
            };
            bar.extend(input_line(
                "Find: ".to_string(),
                &self.search.buf,
                status,
                input_w,
            ));
        } else if self.mode == Mode::Send {
            let name = sel_pi
                .and_then(|pi| self.cfg.projects.get(pi))
                .map(|p| sanitize_chrome_line(&p.name))
                .unwrap_or_else(|| "?".to_string());
            let (label, hint) = match self.send_to {
                SendTo::One => (format!("Send to {name}: "), " (Enter sends, Esc cancels)"),
                SendTo::All => {
                    // Preview who actually gets the order: running agents
                    // that are not waiting on a question.
                    let n = sel_pi
                        .map(|ci| {
                            all_subordinates(&self.cfg.projects, ci)
                                .into_iter()
                                .filter(|&j| {
                                    self.sessions
                                        .get(j)
                                        .and_then(|o| o.as_ref())
                                        .is_some_and(|s| {
                                            s.status.is_running()
                                                && s.phase() != AgentPhase::NeedsInput
                                        })
                                })
                                .count()
                        })
                        .unwrap_or(0);
                    (
                        format!("Order to {n} under {name}: "),
                        " (Enter sends, Esc cancels)",
                    )
                }
                SendTo::Under => (
                    format!("{name} reports to (empty clears): "),
                    " (Tab completes, Enter saves, Esc cancels)",
                ),
                SendTo::Worktree => (
                    format!("New worktree of {name}, branch: "),
                    " (new or existing; Enter creates, Esc cancels)",
                ),
            };
            bar.extend(input_line(label, &self.send_buf, hint.to_string(), input_w));
        } else if self.mode == Mode::Add && self.message.0 == self.hints {
            bar.extend(add_field_hints(self.add.field, input_w));
        } else if self.mode == Mode::Help && self.message.0 == self.hints {
            bar.extend(fitted_hints(Mode::Help, input_w));
        } else if self.message.0 == self.hints && self.has_overlay() {
            // The popup takes the keys: the manager's would mislead (`q` does
            // not quit here, and `s` may mean something else).
            bar.extend(hint_spans(hints_that_fit(&[("Esc", "close")], input_w)));
        } else if self.message.0 == self.hints {
            if (self.sidebar_collapsed || self.side_rect.width == 0) && self.mode == Mode::Manager {
                let prefix = if let Some(m) = self.mgmt_sel {
                    MGMT_ITEMS
                        .iter()
                        .find(|it| it.idx == m)
                        .map(|it| (format!("{} ({})", it.label, it.key), Color::Cyan))
                } else if let Some(pi) = sel_pi {
                    let p = &self.cfg.projects[pi];
                    let sess = self.sessions.get(pi).and_then(|o| o.as_ref());
                    let fg = sess.and_then(|s| s.fg_name.as_deref());
                    let name = sanitize_chrome_line(live_name(p, fg));
                    let detail = match sess {
                        Some(s)
                            if s.status.is_running()
                                && p.kind == Kind::Agent
                                && s.phase() == AgentPhase::NeedsInput =>
                        {
                            format!(
                                "? {}",
                                s.prompt_hint
                                    .as_deref()
                                    .map(sanitize_chrome_line)
                                    .unwrap_or_else(|| "Awaiting orders".to_string())
                            )
                        }
                        Some(s) if s.status.is_running() && p.kind == Kind::Agent => {
                            s.phase().word().to_string()
                        }
                        Some(s) => s.status.label().into_owned(),
                        None => self.idle_word(pi).to_string(),
                    };
                    let c = if sess.is_some_and(|s| s.status.needs_attention()) {
                        Color::Red
                    } else if sess.is_some_and(|s| {
                        s.status.is_running()
                            && p.kind == Kind::Agent
                            && s.phase() == AgentPhase::NeedsInput
                    }) {
                        Color::Yellow
                    } else {
                        kind_color(p.kind)
                    };
                    Some((format!("[{}] {name} · {detail}", self.selected + 1), c))
                } else {
                    None
                };
                if let Some((text, color)) = prefix {
                    let max_p = input_w.min(44);
                    let shown = fit(&text, max_p);
                    let used = width(&shown) + 3;
                    bar.push(Span::styled(
                        shown,
                        Style::default()
                            .fg(color)
                            .add_modifier(ratatui::style::Modifier::BOLD),
                    ));
                    if input_w > used + 8 {
                        bar.push(Span::styled(" | ", Style::default().fg(Color::DarkGray)));
                        bar.extend(fitted_hints(Mode::Manager, input_w - used));
                    }
                } else {
                    bar.extend(fitted_hints(Mode::Manager, input_w));
                }
            } else {
                // Idle hints recede so action feedback stands out.
                bar.extend(fitted_hints(Mode::Manager, input_w));
            }
        } else {
            // Status messages carry project names, paths and tool errors:
            // strip control characters so none of them can inject escape
            // sequences into the outer terminal.
            bar.push(Span::styled(
                fit(&sanitize_chrome_line(&self.message.0), input_w),
                notice_style(self.message.1),
            ));
        }
        f.render_widget(Paragraph::new(Line::from(bar)), status_row[0]);
        self.wait_badge_rect = if wait_w > 0 {
            let right_x = status_row[1]
                .right()
                .saturating_sub(fail_w + upd_w + wait_w);
            Rect::new(right_x, status_row[1].y, wait_w, 1)
        } else {
            Rect::default()
        };
        let mut right = Vec::new();
        if !plan_text.is_empty() {
            right.push(Span::styled(plan_text, plan_style));
            right.push(Span::styled(" · ", Style::default().fg(Color::DarkGray)));
        }
        if !sys_text.is_empty() {
            right.push(Span::styled(sys_text, self.sys.style()));
            right.push(Span::styled(" · ", Style::default().fg(Color::DarkGray)));
        }
        right.push(Span::styled(
            fleet_summary(running_n, self.cfg.projects.len()),
            if running_n > 0 {
                Style::default().fg(Color::Green)
            } else {
                Style::default().fg(Color::DarkGray)
            },
        ));
        if waiting_n > 0 {
            right.push(Span::styled(
                format!(" ? {waiting_n}"),
                Style::default()
                    .fg(Color::Yellow)
                    .add_modifier(ratatui::style::Modifier::BOLD),
            ));
        }
        if failed_n > 0 {
            right.push(Span::styled(
                format!(" ✖ {failed_n}"),
                Style::default()
                    .fg(Color::Red)
                    .add_modifier(ratatui::style::Modifier::BOLD),
            ));
        }
        if !upd_text.is_empty() {
            right.push(Span::styled(
                upd_text,
                Style::default()
                    .fg(Color::Yellow)
                    .add_modifier(ratatui::style::Modifier::BOLD),
            ));
        }
        f.render_widget(
            Paragraph::new(Line::from(right)).alignment(Alignment::Right),
            status_row[1],
        );
    }
}
