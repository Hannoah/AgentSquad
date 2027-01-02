//! Mouse, paste and resize handling.

use super::*;

impl App {
    pub(crate) fn on_paste(&mut self, data: String) {
        self.dirty = true;
        // The sync dialog is on top of everything, and what is pasted into it
        // may be a password: nothing underneath may see it.
        if self.paste_sync_form(&data) {
            return;
        }
        if let Some(qr) = self.quick_reply.as_mut() {
            if qr.typing {
                for ch in data.chars().filter(|&c| c != '\r' && c != '\n') {
                    qr.input.insert(ch);
                }
            }
            return;
        }
        if self.mode == Mode::Focus {
            if let Some(&pi) = self.order.get(self.selected) {
                if let Some(Some(s)) = self.sessions.get_mut(pi) {
                    s.scroll_live();
                    let bytes = paste_bytes(&data, s.parser.screen().bracketed_paste());
                    if let Err(e) = s.input(&bytes) {
                        self.message = (e.to_string(), Notice::Error);
                        self.mode = Mode::Manager;
                    }
                } else if let Some(typed) = self.starting.get_mut(&self.cfg.projects[pi].name) {
                    typed.extend(paste_bytes(&data, false));
                }
            }
        } else if self.mode == Mode::Send {
            for ch in data.chars().filter(|&c| c != '\r' && c != '\n') {
                self.send_buf.insert(ch);
            }
        } else if self.mode == Mode::Filter {
            for ch in data.chars().filter(|&c| c != '\r' && c != '\n') {
                self.filter_buf.insert(ch);
            }
            self.refresh_filter();
            self.selected = 0;
        } else if self.mode == Mode::Search {
            for ch in data.chars().filter(|&c| c != '\r' && c != '\n') {
                self.search.buf.insert(ch);
            }
            self.sync_search(true);
        } else if let Some(p) = self.palette.as_mut() {
            for ch in data.chars().filter(|&c| c != '\r' && c != '\n') {
                p.query.insert(ch);
            }
            p.sel = 0;
        } else if let Some(g) = self.gsearch.as_mut() {
            for ch in data.chars().filter(|&c| c != '\r' && c != '\n') {
                g.query.insert(ch);
            }
            self.refresh_gsearch();
        } else if let Some(h) = self.history.as_mut().filter(|h| h.typing) {
            for ch in data.chars().filter(|&c| c != '\r' && c != '\n') {
                h.query.insert(ch);
            }
            h.refilter();
        } else if self.paste_agents(&data)
            || self.info.is_some() // a paste goes nowhere
            || self.paste_prompts(&data)
            || self.paste_vault_modal(&data)
        {
        } else if self.mode == Mode::Add {
            for ch in data.chars().filter(|&c| c != '\r' && c != '\n') {
                if let Some(input) = self.add_input() {
                    input.insert(ch);
                }
            }
            self.add_edited();
        }
    }

    /// The pane cell under the pointer, clamped to the pane so a drag that
    /// leaves it still extends the selection to the edge.
    fn pane_cell(&self, m: MouseEvent) -> (u16, u16) {
        let inner = self.pane_rect.inner(ratatui::layout::Margin::new(1, 1));
        let row = m.row.max(inner.y).min(inner.bottom().saturating_sub(1));
        let col = m.column.max(inner.x).min(inner.right().saturating_sub(1));
        (row.saturating_sub(inner.y), col.saturating_sub(inner.x))
    }

    /// Dragging copies anywhere: the terminal pane has its own selection, and
    /// everything else (popups, lists, the status bar) is copied as drawn.
    pub(crate) fn on_mouse(&mut self, m: MouseEvent, area: Size, rows: u16, cols: u16) {
        let at = (m.row, m.column);
        match m.kind {
            MouseEventKind::Drag(MouseButton::Left) if self.sel.is_none() => {
                if let Some(sel) = self.screen_sel.as_mut() {
                    sel.drag_to(at);
                    self.dirty = true;
                }
                return;
            }
            MouseEventKind::Up(MouseButton::Left) if self.sel.is_none() => {
                let dragged = self.screen_sel.take().is_some_and(|s| s.dragged());
                let press = self.press.take();
                if dragged {
                    let text = std::mem::take(&mut self.screen_text);
                    self.copy_text(&text);
                    return;
                }
                if let Some(down) = press {
                    self.mouse_action(down, area, rows, cols);
                    self.sel = None;
                    return;
                }
            }
            _ => {}
        }
        if matches!(m.kind, MouseEventKind::Down(_)) || wheel_lines(m.kind).is_some() {
            self.screen_sel = None;
            self.press = None;
        }
        // Outside the bare terminal pane a press may be the start of a copy,
        // so what it would do waits for the release.
        if m.kind == MouseEventKind::Down(MouseButton::Left) {
            let bare_pane = self
                .pane_rect
                .contains(ratatui::layout::Position::new(m.column, m.row))
                && !self.has_modal();
            if !bare_pane {
                self.sel = None;
                self.press = Some(m);
                self.screen_sel = Some(Selection::new(0, at));
                self.screen_text.clear();
                return;
            }
        }
        self.mouse_action(m, area, rows, cols);
        if m.kind == MouseEventKind::Down(MouseButton::Left) && self.sel.is_none() {
            self.screen_sel = Some(Selection::new(0, at));
            self.screen_text.clear();
        }
    }

    fn mouse_action(&mut self, m: MouseEvent, area: Size, rows: u16, cols: u16) {
        // The sync dialog is keyboard only; clicks must not reach what it covers.
        if self.sync_form.is_some() {
            return;
        }
        if matches!(m.kind, MouseEventKind::Down(_)) || wheel_lines(m.kind).is_some() {
            self.sel = None; // the cells would no longer match the text
        }
        if self.palette.is_some() {
            if let Some(lines) = wheel_lines(m.kind) {
                let query = self
                    .palette
                    .as_ref()
                    .map(|p| p.query.as_str())
                    .unwrap_or_default();
                let n = self.palette_hits(&query).len();
                let vis_rows = usize::from(Self::palette_rect(area.into()).height)
                    .saturating_sub(4)
                    .clamp(1, PALETTE_ROWS);
                if let Some(p) = self.palette.as_mut() {
                    if n > 0 {
                        p.sel = if lines > 0 {
                            p.sel.saturating_sub(1)
                        } else {
                            (p.sel + 1).min(n - 1)
                        };
                        p.top.set(keep_visible(p.top.get(), p.sel, vis_rows));
                    }
                }
                self.dirty = true;
            } else if m.kind == MouseEventKind::Down(MouseButton::Left) {
                let popup = Self::palette_rect(area.into());
                let at = ratatui::layout::Position::new(m.column, m.row);
                if !popup.contains(at) {
                    self.palette = None;
                } else {
                    let inner = popup.inner(ratatui::layout::Margin::new(1, 1));
                    let query = self
                        .palette
                        .as_ref()
                        .map(|p| p.query.as_str())
                        .unwrap_or_default();
                    let hits = self.palette_hits(&query);
                    let vis_rows = usize::from(inner.height)
                        .saturating_sub(2)
                        .clamp(1, PALETTE_ROWS);
                    let top = self.palette.as_ref().map(|p| p.top.get()).unwrap_or(0);
                    // Row 0 = query, Row 1 = blank, Row 2.. = hits
                    let first_hit_row = inner.y + 2;
                    if inner.contains(at) && m.row >= first_hit_row {
                        let vis = usize::from(m.row - first_hit_row);
                        if vis < vis_rows {
                            let idx = top + vis;
                            if let Some(&hit) = hits.get(idx) {
                                self.run_palette_hit(Some(hit), rows, cols);
                            }
                        }
                    }
                }
                self.dirty = true;
            }
            self.sync_selection_search();
            return;
        }
        if let Some(lines) = wheel_lines(m.kind).filter(|_| self.vault_modal.is_some()) {
            self.wheel_vault_modal(lines > 0);
            self.dirty = true;
        } else if let (Some(lines), Some(p)) = (wheel_lines(m.kind), self.procs.as_mut()) {
            // The memory monitor is modal: the wheel moves its pick.
            p.confirm = None;
            p.sel = if lines > 0 {
                p.sel.saturating_sub(1)
            } else {
                (p.sel + 1).min(p.items.len().saturating_sub(1))
            };
            p.load_cmd();
            self.dirty = true;
        } else if let (Some(lines), Some(v)) = (wheel_lines(m.kind), self.agents.as_mut()) {
            let (list, _) = history_cols(history_popup(area.into()));
            if list.contains(ratatui::layout::Position::new(m.column, m.row)) {
                v.wheel(lines > 0);
            } else {
                v.scroll_by(-lines);
            }
            self.dirty = true;
        } else if let (Some(lines), Some(v)) = (wheel_lines(m.kind), self.info.as_ref()) {
            let at = v.scroll.get() as isize - lines;
            v.scroll.set(at.max(0) as usize);
            self.dirty = true;
        } else if let (Some(lines), Some(v)) = (wheel_lines(m.kind), self.prompts.as_mut()) {
            v.scroll_by(-lines);
            self.dirty = true;
        } else if let (Some(lines), Some(h)) = (wheel_lines(m.kind), self.history.as_mut()) {
            let popup = history_popup(area.into());
            let (left_col, _) = history_cols(popup);
            let at = ratatui::layout::Position::new(m.column, m.row);
            if left_col.contains(at) {
                if lines > 0 {
                    h.select(h.sel.saturating_sub(1));
                } else {
                    h.select(h.sel + 1);
                }
            } else {
                h.scroll_by(-lines);
            }
            self.dirty = true;
        } else if let (Some(lines), Some(g)) = (wheel_lines(m.kind), self.git_view.as_mut()) {
            let popup = history_popup(area.into());
            let (left_col, _) = history_cols(popup);
            let at = ratatui::layout::Position::new(m.column, m.row);
            if left_col.contains(at) {
                if lines > 0 {
                    g.select(g.sel.saturating_sub(1));
                } else {
                    g.select(g.sel + 1);
                }
            } else {
                g.scroll_by(-lines);
            }
            self.dirty = true;
        } else if wheel_lines(m.kind).is_some() && self.mode == Mode::Add {
            if let Some(lines) = wheel_lines(m.kind) {
                if self.add.field == 0 && !self.add.picks.is_empty() {
                    self.wheel_path_list(lines < 0);
                    self.dirty = true;
                }
            }
        } else if let (Some(lines), Some(g)) = (wheel_lines(m.kind), self.gsearch.as_mut()) {
            if !g.hits.is_empty() {
                g.sel = if lines > 0 {
                    g.sel.saturating_sub(1)
                } else {
                    (g.sel + 1).min(g.hits.len().saturating_sub(1))
                };
                g.top = keep_visible(g.top, g.sel, 10);
            }
            self.dirty = true;
        } else if let (Some(lines), Some(pi)) = (wheel_lines(m.kind), self.context_menu) {
            let (kind, restart_on_crash) = self
                .cfg
                .projects
                .get(pi)
                .map(|p| (p.kind, p.restart_on_crash))
                .unwrap_or((Kind::Agent, false));
            let count =
                context_menu_items_for(slot_running(&self.sessions, pi), kind, restart_on_crash)
                    .len();
            if count > 0 {
                self.context_sel = if lines > 0 {
                    self.context_sel.saturating_sub(1)
                } else {
                    (self.context_sel + 1).min(count - 1)
                };
                self.dirty = true;
            }
        } else if let Some(lines) = wheel_lines(m.kind).filter(|_| self.mode == Mode::Help) {
            let max_s = self.help_max_scroll.get();
            if lines > 0 {
                self.help_scroll = self.help_scroll.saturating_sub(1);
            } else {
                self.help_scroll = (self.help_scroll + 1).min(max_s);
            }
            self.dirty = true;
        } else if wheel_lines(m.kind).is_some()
            && (self.quick_reply.is_some() || !self.confirm_modals().is_empty())
        {
            // Keep modal popups isolated: wheel events do not leak into the dimmed background.
        } else if let Some(lines) = wheel_lines(m.kind) {
            let over_sidebar = self.side_rect.width > 0
                && self
                    .side_rect
                    .contains(ratatui::layout::Position::new(m.column, m.row));
            if over_sidebar {
                self.mgmt_sel = None;
                if !self.order.is_empty() {
                    if lines > 0 {
                        self.selected = self.selected.saturating_sub(1);
                    } else {
                        self.selected = (self.selected + 1).min(self.order.len().saturating_sub(1));
                    }
                }
            } else if let Some(s) = self
                .order
                .get(self.selected)
                .and_then(|&pi| self.sessions.get_mut(pi))
                .and_then(|o| o.as_mut())
            {
                let is_alt = s.parser.screen().alternate_screen();

                if is_alt {
                    let mouse_mode = s.parser.screen().mouse_protocol_mode();
                    if mouse_mode != vt100::MouseProtocolMode::None {
                        // Terminal coordinates are 1-based; the pane's
                        // border takes one column and one row.
                        let col = m
                            .column
                            .saturating_sub(self.pane_rect.x)
                            .clamp(1, cols.max(1));
                        let row = m.row.saturating_sub(self.pane_rect.y).clamp(1, rows.max(1));
                        let seq = mouse_wheel_seq(
                            s.parser.screen().mouse_protocol_encoding(),
                            lines > 0,
                            col,
                            row,
                        );
                        let _ = s.input(&seq);
                    } else {
                        // Alternate scroll mode: send 3x Up/Down arrows instead of full PageUp/PageDown.
                        let seq: &[u8] = if lines > 0 {
                            b"\x1b[A\x1b[A\x1b[A"
                        } else {
                            b"\x1b[B\x1b[B\x1b[B"
                        };
                        let _ = s.input(seq);
                    }
                } else {
                    s.scroll_by(lines);
                }
            }
            self.dirty = true;
        } else if m.kind == MouseEventKind::Down(MouseButton::Left) {
            // Click landed outside the open confirmation popup.
            let outside_modal = self.confirm_modals().first().is_some_and(|(_, _, lines)| {
                !modal_rect(lines, area.into())
                    .contains(ratatui::layout::Position::new(m.column, m.row))
            });
            // A click on the hint row answers like the key it names.
            let answer = self.confirm_modals().last().and_then(|(_, _, lines)| {
                confirm_click(lines, modal_rect(lines, area.into()), m.column, m.row)
            });
            if self.show_notifications {
                let lines = self.notification_lines();
                let rect = modal_rect(&lines, area.into());
                if !rect.contains(ratatui::layout::Position::new(m.column, m.row)) {
                    self.show_notifications = false;
                }
                self.dirty = true;
            } else if self.vault_modal.is_some() {
                self.click_vault_modal(area, m);
                self.dirty = true;
            } else if let Some(qr) = self.quick_reply.as_mut() {
                let popup = quick_reply_popup(area.into(), qr.tail.len());
                let at = ratatui::layout::Position::new(m.column, m.row);
                if !popup.contains(at) {
                    self.quick_reply = None;
                } else if !qr.typing {
                    if let Some(ch) = quick_reply_button_hit(popup, m.column, m.row) {
                        if ch == 't' {
                            qr.typing = true;
                        } else {
                            let pi = qr.pi;
                            let bytes: &[u8] = if ch == '\r' {
                                b"\r"
                            } else {
                                &[ch as u8, b'\r']
                            };
                            self.send_quick_reply(pi, bytes);
                        }
                    }
                }
                self.dirty = true;
            } else if let Some(v) = self.prompts.as_mut() {
                let popup = history_popup(area.into());
                let at = ratatui::layout::Position::new(m.column, m.row);
                let (left_col, _) = history_cols(popup);
                if !popup.contains(at) {
                    self.prompts = None;
                } else if left_col.contains(at) {
                    v.click(usize::from(m.row - left_col.y));
                }
                self.dirty = true;
            } else if let Some(g) = self.git_view.as_mut() {
                let popup = history_popup(area.into());
                let at = ratatui::layout::Position::new(m.column, m.row);
                let (left_col, _) = history_cols(popup);
                if !popup.contains(at) {
                    self.git_view = None;
                } else if left_col.contains(at) {
                    let i = g.top.get() + usize::from(m.row - left_col.y);
                    if i < g.files.len() {
                        g.select(i);
                    }
                }
                self.dirty = true;
            } else if let Some(h) = self.history.as_mut() {
                let popup = history_popup(area.into());
                let at = ratatui::layout::Position::new(m.column, m.row);
                let (left_col, _) = history_cols(popup);
                if !popup.contains(at) {
                    self.history = None;
                } else if left_col.contains(at) {
                    let i = h.top.get() + usize::from(m.row - left_col.y);
                    if i < h.view.len() {
                        h.select(i);
                    }
                }
                self.dirty = true;
            } else if self.gsearch.is_some() {
                let shown = self
                    .gsearch
                    .as_ref()
                    .map(|g| g.hits.len().clamp(1, 10))
                    .unwrap_or(1);
                let popup = gsearch_popup(area.into(), shown);
                let at = ratatui::layout::Position::new(m.column, m.row);
                if !popup.contains(at) {
                    self.gsearch = None;
                    self.dirty = true;
                } else {
                    let inner = popup.inner(ratatui::layout::Margin::new(1, 1));
                    // Row 0 inside the border is the query input line; hit rows start at inner.y + 1.
                    let top = self.gsearch.as_ref().map(|g| g.top).unwrap_or(0);
                    let vis_cap = usize::from(inner.height).saturating_sub(2).clamp(1, 10);
                    let empty_q = self.gsearch.as_ref().is_some_and(|g| g.query.is_empty());
                    if inner.contains(at) && !empty_q && m.row > inner.y {
                        let vis_row = usize::from(m.row - inner.y - 1);
                        if vis_row < vis_cap {
                            let i = top + vis_row;
                            let same = self
                                .gsearch
                                .as_ref()
                                .is_some_and(|g| i < g.hits.len() && g.sel == i);
                            if same {
                                self.jump_gsearch();
                            } else if let Some(g) = self.gsearch.as_mut() {
                                if i < g.hits.len() {
                                    g.sel = i;
                                    self.dirty = true;
                                }
                            }
                        }
                    }
                }
            } else if let Some(v) = self.agents.as_mut() {
                let popup = history_popup(area.into());
                let at = ratatui::layout::Position::new(m.column, m.row);
                let (list, _) = history_cols(popup);
                if !popup.contains(at) {
                    self.agents = None;
                } else if list.contains(at) {
                    v.click(usize::from(m.row - list.y));
                }
                self.dirty = true;
            } else if self.info.is_some() {
                let at = ratatui::layout::Position::new(m.column, m.row);
                if !history_popup(area.into()).contains(at) {
                    self.info = None;
                }
                self.dirty = true;
            } else if let Some(p) = self.procs.as_mut() {
                let popup = procs_popup(area.into());
                let at = ratatui::layout::Position::new(m.column, m.row);
                let list = procs_list_rect(popup);
                if !popup.contains(at) {
                    self.procs = None;
                } else if list.contains(at) {
                    let i = p.top.get() + usize::from(m.row - list.y);
                    if i < p.items.len() {
                        p.confirm = None;
                        p.sel = i;
                        p.load_cmd();
                    }
                }
                self.dirty = true;
            } else if self.mode == Mode::Help {
                // Clicks inside the popup (e.g. selecting text) keep it open.
                if !help_popup(area.into())
                    .contains(ratatui::layout::Position::new(m.column, m.row))
                {
                    self.mode = Mode::Manager;
                    self.dirty = true;
                }
            } else if let Some(yes) = answer.filter(|_| self.context_menu.is_none()) {
                let code = if yes {
                    KeyCode::Char('y')
                } else {
                    KeyCode::Esc
                };
                self.key_manager_or_confirm(KeyEvent::new(code, KeyModifiers::NONE), rows, cols);
                self.dirty = true;
            } else if self.confirm_stop.is_some() {
                if outside_modal {
                    self.confirm_stop = None;
                    self.dirty = true;
                }
            } else if self.confirm_remove.is_some() {
                if outside_modal {
                    self.confirm_remove = None;
                    self.dirty = true;
                }
            } else if self.confirm_restart.is_some() {
                if outside_modal {
                    self.confirm_restart = None;
                    self.dirty = true;
                }
            } else if self.confirm_merge.is_some() {
                if outside_modal {
                    self.confirm_merge = None;
                    self.dirty = true;
                }
            } else if self.confirm_quit {
                if outside_modal {
                    self.confirm_quit = false;
                    self.dirty = true;
                }
            } else if self.confirm_start_all {
                if outside_modal {
                    self.confirm_start_all = false;
                    self.dirty = true;
                }
            } else if self.confirm_update {
                if outside_modal {
                    self.dismiss_update();
                    self.dirty = true;
                }
            } else if self.confirm_apply {
                if outside_modal {
                    self.dismiss_apply();
                    self.dirty = true;
                }
            } else if let Some(pi) = self.context_menu {
                // Quick-action menu is open: a click outside closes it,
                // a click on a numbered row runs that action.
                let data = self.cfg.projects.get(pi).map(|p| {
                    (
                        p.name.clone(),
                        slot_running(&self.sessions, pi),
                        p.kind,
                        p.restart_on_crash,
                    )
                });
                match data {
                    None => self.context_menu = None,
                    Some((name, running, kind, restart_on_crash)) => {
                        let lines = context_menu_lines_for(&name, running, kind, restart_on_crash);
                        let popup = modal_rect(&lines, area.into());
                        let clicked = ratatui::layout::Position::new(m.column, m.row);
                        let inner = popup.inner(ratatui::layout::Margin::new(1, 1));
                        if !popup.contains(clicked) {
                            self.context_menu = None;
                        } else if inner.contains(clicked) {
                            // Row 0 names the project; rows 1.. are actions.
                            let rel = m.row.saturating_sub(inner.y) as usize;
                            let items = context_menu_items_for(running, kind, restart_on_crash);
                            if let Some(&(key, _)) = rel.checked_sub(1).and_then(|i| items.get(i)) {
                                self.context_menu = None;
                                self.run_context_action(pi, key, rows, cols);
                            }
                        }
                    }
                }
                self.dirty = true;
            } else if self.mode == Mode::Add {
                let popup = self.add_popup(area.into());
                let clicked = ratatui::layout::Position::new(m.column, m.row);
                let inner = popup.inner(ratatui::layout::Margin::new(1, 1));
                if !popup.contains(clicked) {
                    if self.add.path.is_empty() && self.add.cmd.is_empty() {
                        self.add.edit = None;
                        self.mode = Mode::Manager;
                    } else {
                        self.set_message("Press Esc to discard the form.", Notice::Info);
                    }
                } else if inner.contains(clicked) {
                    let rel_y = m.row.saturating_sub(inner.y);
                    let list_h = self.add_list_h_for(area.height);
                    let max_rows = self.add_pick_rows_for(area.height);
                    let editing = self.add.edit.is_some();
                    // The Server row sits above the rest of the form.
                    match rel_y.checked_sub(1) {
                        None => {
                            self.add.field = 9;
                            self.cycle_server(true);
                        }
                        Some(0) => self.add.field = 0,
                        Some(r) if r <= list_h => {
                            let win = self.add_pick_window_for(max_rows);
                            let row = usize::from(r.saturating_sub(2));
                            if r >= 2 && row < win.len() {
                                self.pick_path(win.start + row);
                            }
                        }
                        Some(r) => {
                            let off = u16::from(self.add.kind == Kind::Service);
                            match r - list_h {
                                1 if !editing => {
                                    self.add.field = 1;
                                    self.add.kind = self.add.kind.toggled();
                                }
                                2 => self.add.field = 2,
                                3 => {
                                    self.add.field = 3;
                                    self.add.autostart = !self.add.autostart;
                                }
                                4 if off == 1 => {
                                    self.add.field = 10;
                                    self.add.restart_on_crash = !self.add.restart_on_crash;
                                }
                                x if x == 4 + off && !editing && self.add.kind == Kind::Agent => {
                                    self.add.field = 4;
                                }
                                x if x == 5 + off => {
                                    self.add.field = 5;
                                    self.open_env_modal(VaultTarget::AddForm);
                                }
                                x if x == 6 + off => {
                                    self.add.field = 6;
                                    self.open_skill_modal(VaultTarget::AddForm);
                                }
                                x if x == 7 + off => {
                                    self.add.field = 7;
                                    self.open_tool_modal(VaultTarget::AddForm, None);
                                }
                                x if x == 8 + off => {
                                    self.add.field = 8;
                                    self.open_ref_modal(VaultTarget::AddForm);
                                }
                                _ => {}
                            }
                        }
                    }
                }
                self.dirty = true;
            } else if self.mode == Mode::Send {
                // Keep text input focus in Send mode
            } else if sidebar_toggle_click(self.side_rect, self.sidebar_collapsed, m.column, m.row)
            {
                self.toggle_sidebar();
            } else if let Some(i) = sidebar_click(
                self.side_rect,
                self.list_offset,
                &self.row_targets,
                m.column,
                m.row,
            ) {
                if matches!(self.mode, Mode::Filter | Mode::Search) {
                    self.mode = Mode::Manager;
                }
                // Coming from a Management row, the project row was not
                // highlighted, so this is a first click on it.
                let was_mgmt = self.mgmt_sel.take().is_some();
                if let Some(m) = mgmt_row_index(i) {
                    self.mgmt_sel = Some(m);
                    self.open_mgmt(m);
                } else if self.selected == i && !was_mgmt && self.mode == Mode::Focus {
                    // Clicking the manager while typing in a terminal hands
                    // the keyboard back to the manager.
                    self.mode = Mode::Manager;
                } else if self.selected == i && !was_mgmt {
                    // Re-clicking selected project: start if stopped, focus if running
                    if let Some(&pi) = self.order.get(self.selected) {
                        self.open_session(pi, rows, cols);
                    }
                } else {
                    // One click switches: a live session takes focus at once.
                    self.selected = i;
                    let live = self.order.get(i).is_some_and(|&pi| {
                        slot_running(&self.sessions, pi) || self.is_starting(pi)
                    });
                    self.mode = if live { Mode::Focus } else { Mode::Manager };
                }
                self.dirty = true;
            } else if self
                .side_rect
                .contains(ratatui::layout::Position::new(m.column, m.row))
            {
                // Header, group label, blank space or border of the manager:
                // from a terminal, hand the keyboard back to the manager;
                // from the manager, clicking neutral chrome is a no-op.
                if self.mode == Mode::Focus {
                    self.mode = Mode::Manager;
                    self.dirty = true;
                }
            } else if self
                .pane_rect
                .contains(ratatui::layout::Position::new(m.column, m.row))
            {
                // Pressing in the terminal pane focuses a live session and may
                // start a drag-selection. A session that is not running keeps
                // its last output on screen (to copy from) and restarts only
                // when released without a drag. With zoom on in Manager mode,
                // defer focusing a slot until MouseUp so a drag does not widen
                // `pane_rect` mid-selection.
                if self.cfg.projects.is_empty() {
                    self.open_add();
                } else if let Some(&pi) = self.order.get(self.selected) {
                    let slot = self.sessions.get(pi).is_some_and(|o| o.is_some());
                    let live = slot && slot_running(&self.sessions, pi);
                    let inner = self.pane_rect.inner(ratatui::layout::Margin::new(1, 1));
                    let can_select =
                        slot && inner.contains(ratatui::layout::Position::new(m.column, m.row));
                    if can_select {
                        self.sel = Some(Selection::new(pi, self.pane_cell(m)));
                    }
                    let defer_zoom = can_select && self.zoom && self.mode == Mode::Manager;
                    if !defer_zoom && (live || !slot) {
                        self.open_session(pi, rows, cols);
                    }
                }
                self.dirty = true;
            } else if self
                .wait_badge_rect
                .contains(ratatui::layout::Position::new(m.column, m.row))
            {
                self.open_quick_reply();
            } else if m.row >= area.height.saturating_sub(1)
                && m.column < width(self.status_chip().0) as u16
            {
                // Clicking the status-bar mode chip toggles help
                self.mode = if self.mode == Mode::Help {
                    Mode::Manager
                } else {
                    Mode::Help
                };
                self.dirty = true;
            }
        } else if m.kind == MouseEventKind::Moved {
            let next = if self.sidebar_collapsed && !self.has_modal() {
                sidebar_click(
                    self.side_rect,
                    self.list_offset,
                    &self.row_targets,
                    m.column,
                    m.row,
                )
            } else {
                None
            };
            if next != self.hover_row {
                self.hover_row = next;
                self.dirty = true;
            }
        } else if m.kind == MouseEventKind::Drag(MouseButton::Left) {
            let at = self.pane_cell(m);
            if let Some(sel) = self.sel.as_mut() {
                sel.drag_to(at);
                self.dirty = true;
            }
        } else if m.kind == MouseEventKind::Up(MouseButton::Left) {
            match self.sel {
                // A drag copies the moment the button comes up, then clears
                // the highlight so Ctrl+C right after sends SIGINT cleanly.
                Some(sel) if sel.dragged() => {
                    self.copy_selection();
                    self.sel = None;
                }
                // A plain click on a stopped session restarts it, or focuses a
                // deferred zoomed pane.
                Some(sel) => {
                    self.sel = None;
                    // A short slip on a stopped session must not restart
                    // it over the text being copied.
                    let running = slot_running(&self.sessions, sel.pi);
                    if (!running && !sel.moved)
                        || (running && self.zoom && self.mode == Mode::Manager)
                    {
                        self.open_session(sel.pi, rows, cols);
                    }
                }
                None => {}
            }
            self.dirty = true;
        } else if m.kind == MouseEventKind::Down(MouseButton::Middle) && self.mode == Mode::Focus {
            // Mouse twin of Ctrl+Q: leave the terminal without a key.
            self.mode = Mode::Manager;
            self.dirty = true;
        } else if m.kind == MouseEventKind::Down(MouseButton::Right)
            // From a terminal, the filter line or help too: the click hands
            // the keyboard to the manager first. Send and the add form keep
            // their typed text, so they are left alone.
            && matches!(
                self.mode,
                Mode::Manager | Mode::Focus | Mode::Filter | Mode::Search | Mode::Help
            )
            && !self.has_overlay()
        {
            // Right-click on a sidebar row opens its quick-action menu, a
            // Management row opens that tool. Only sidebar rows react, so a
            // right-click in the terminal pane never steals its keyboard, and
            // nothing runs until a menu row is picked.
            if let Some(i) = sidebar_click(
                self.side_rect,
                self.list_offset,
                &self.row_targets,
                m.column,
                m.row,
            ) {
                self.mode = Mode::Manager;
                if let Some(m) = mgmt_row_index(i) {
                    self.mgmt_sel = Some(m);
                    self.open_mgmt(m);
                } else {
                    self.mgmt_sel = None;
                    self.selected = i;
                    if let Some(&pi) = self.order.get(self.selected) {
                        self.context_menu = Some(pi);
                        self.context_sel = 0;
                    }
                }
                self.dirty = true;
            }
        }
        self.sync_selection_search();
    }
}
