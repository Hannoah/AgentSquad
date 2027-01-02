//! Drawing: sidebar, terminal pane, status bar and popups.

use super::*;

/// A bordered, centered popup with a bold colored title.
pub(super) fn modal(f: &mut Frame, title: &str, color: Color, lines: Vec<Line<'static>>) {
    let popup = modal_rect(&lines, f.area());
    f.render_widget(ratatui::widgets::Clear, popup);
    f.render_widget(
        Paragraph::new(lines)
            .wrap(ratatui::widgets::Wrap { trim: false })
            .block(
                Block::default()
                    .borders(Borders::ALL)
                    .border_type(BorderType::Rounded)
                    .title(Line::from(Span::styled(
                        format!(" {title} "),
                        Style::default()
                            .fg(color)
                            .add_modifier(ratatui::style::Modifier::BOLD),
                    ))),
            ),
        popup,
    );
}

/// The scrollbar on the right border of `area`: `len` rows, now at `pos`.
/// Inset vertically by 1 row when `area.height >= 3` so rounded corners stay intact.
pub(crate) fn scrollbar(f: &mut Frame, area: Rect, len: usize, pos: usize) {
    let track = if area.height >= 3 {
        Rect::new(area.x, area.y + 1, area.width, area.height - 2)
    } else {
        area
    };
    f.render_stateful_widget(
        Scrollbar::new(ScrollbarOrientation::VerticalRight)
            .begin_symbol(None)
            .end_symbol(None)
            .track_symbol(Some("░"))
            .thumb_symbol("█"),
        track,
        &mut ScrollbarState::new(len).position(pos),
    );
}

/// Folder rows the add form shows at once; the list scrolls past this.
pub(super) const PICK_ROWS: usize = 6;

/// Highlight `sel` and return its text. The drag stays inside the box it
/// started in, so a popup's borders and what lies beside it are not copied.
fn select_on_screen(buf: &mut ratatui::buffer::Buffer, sel: Selection) -> String {
    let area = buf.area;
    let ((r0, c0), (r1, c1)) = sel.span();
    let border = |buf: &ratatui::buffer::Buffer, x: u16, y: u16| {
        buf.cell((x, y))
            .is_some_and(|c| matches!(c.symbol(), "│" | "┃" | "║" | "█" | "░"))
    };
    let (row, col) = sel.anchor();
    let left = (0..col)
        .rev()
        .find(|&x| border(buf, x, row))
        .map_or(0, |x| x + 1);
    let right = (col.saturating_add(1)..area.width)
        .find(|&x| border(buf, x, row))
        .unwrap_or(area.width)
        .saturating_sub(1);
    let hit = Style::default().bg(Color::Blue).fg(Color::White);
    let mut text = String::new();
    // Whether the row above ran to the box's edge, as a wrapped word does.
    let mut full = false;
    for y in r0..=r1.min(area.height.saturating_sub(1)) {
        let from = if y == r0 { c0.max(left) } else { left };
        let to = if y == r1 { c1.min(right) } else { right };
        let mut line = String::new();
        // A wide character owns the next cell too.
        let mut skip = 0;
        // Cells up to and including the last visible glyph.
        let mut end = 0;
        for x in left..=to {
            let Some(cell) = buf.cell_mut((x, y)) else {
                continue;
            };
            let covered = skip > 0;
            skip = if covered {
                skip - 1
            } else {
                width(cell.symbol()).saturating_sub(1)
            };
            if !covered && !matches!(cell.symbol(), " " | "…") {
                end = x + 1 + skip as u16;
            }
            if x >= from {
                cell.set_style(hit);
                if !covered {
                    line.push_str(cell.symbol());
                }
            }
        }
        if y > r0 && !(full && from == left && !line.starts_with(' ')) {
            text.push('\n');
        }
        text.push_str(line.trim_end());
        // Only a lone word is a hard split; rows of words stay rows.
        full = to == right && end > right && !line.trim().contains(' ');
    }
    text
}

impl App {
    pub(crate) fn draw(&mut self, f: &mut Frame) {
        let sidebar = self.side_w(f.area().width);
        let vertical = Layout::default()
            .direction(Direction::Vertical)
            .constraints([Constraint::Min(1), Constraint::Length(1)])
            .split(f.area());
        let panels = Layout::default()
            .direction(Direction::Horizontal)
            .constraints([Constraint::Length(sidebar), Constraint::Min(1)])
            .split(vertical[0]);
        self.side_rect = panels[0];
        self.pane_rect = panels[1];
        if sidebar > 0 {
            self.draw_sidebar(f, panels[0]);
        }
        self.draw_pane(f, panels[1]);
        self.draw_status(f, vertical[1]);
        if self.sidebar_collapsed && !self.has_modal() && sidebar > 0 {
            self.draw_collapsed_tooltip(f);
        }
        if self.has_modal() {
            dim_area(f.buffer_mut(), vertical[0]);
        }
        if self.mode == Mode::Help {
            self.draw_help(f);
        }
        self.draw_history(f);
        self.draw_prompts(f);
        self.draw_agents(f);
        self.draw_git_view(f);
        self.draw_procs(f);
        self.draw_info(f);
        self.draw_gsearch(f);
        self.draw_quick_reply(f);
        self.draw_confirms(f);
        self.draw_palette(f);
        self.draw_notifications(f);
        self.draw_context_menu(f);
        if self.mode == Mode::Add {
            self.draw_add(f);
        }
        self.draw_vault_modal(f);
        self.draw_sync_form(f);
        // Urgent warnings/errors stay visible as a compact top-right toast
        // when an input mode hides the status-bar message line.
        if matches!(
            self.mode,
            Mode::Filter | Mode::Search | Mode::Send | Mode::Add
        ) && matches!(self.message.1, Notice::Warn | Notice::Error)
            && self.message.0 != self.hints
        {
            self.draw_urgent_toast(f);
        }
        if let Some(sel) = self.screen_sel.filter(|s| s.moved) {
            self.screen_text = select_on_screen(f.buffer_mut(), sel);
        }
    }

    fn draw_urgent_toast(&self, f: &mut Frame) {
        let area = f.area();
        if area.width < 20 || area.height < 4 {
            return;
        }
        let max_w = usize::from(area.width.saturating_sub(4)).min(52);
        let text = fit(&sanitize_chrome_line(&self.message.0), max_w);
        let w = (width(&text) as u16 + 4).min(area.width);
        let rect = Rect::new(area.x + area.width.saturating_sub(w + 1), area.y + 1, w, 3);
        let color = match self.message.1 {
            Notice::Error => Color::Red,
            Notice::Warn => Color::Yellow,
            Notice::Info => Color::Cyan,
        };
        f.render_widget(ratatui::widgets::Clear, rect);
        f.render_widget(
            Paragraph::new(Line::from(Span::styled(
                format!(" {text} "),
                notice_style(self.message.1),
            )))
            .block(
                Block::default()
                    .borders(Borders::ALL)
                    .border_type(BorderType::Rounded)
                    .border_style(Style::default().fg(color)),
            ),
            rect,
        );
    }

    /// What a project without a session is doing: waiting, or on its way up.
    pub(super) fn idle_word(&self, pi: usize) -> &'static str {
        if self.is_starting(pi) {
            "Starting"
        } else {
            "Stopped"
        }
    }
}

pub(super) struct MgmtItem {
    /// Sidebar heading; items of one section are listed together.
    pub(super) section: &'static str,
    pub(super) idx: usize,
    pub(super) label: &'static str,
    pub(super) key: &'static str,
    pub(super) row_id: usize,
}

/// In sidebar order, which is also the arrow-key order.
pub(super) const MGMT_ITEMS: [MgmtItem; 16] = [
    MgmtItem {
        section: "Assets",
        idx: 2,
        label: "Skills",
        key: "K",
        row_id: SKILLS_ROW,
    },
    MgmtItem {
        section: "Assets",
        idx: 3,
        label: "MCP Servers",
        key: "T",
        row_id: TOOLS_ROW,
    },
    MgmtItem {
        section: "Assets",
        idx: 11,
        label: "Plugins",
        key: "B",
        row_id: PLUGINS_ROW,
    },
    MgmtItem {
        section: "Assets",
        idx: 8,
        label: "Claude settings",
        key: "C",
        row_id: SETTINGS_ROW,
    },
    MgmtItem {
        section: "Assets",
        idx: 15,
        label: "Subagents",
        key: "H",
        row_id: AGENTS_ROW,
    },
    MgmtItem {
        section: "Knowledge",
        idx: 9,
        label: "Prompts",
        key: "P",
        row_id: PROMPTS_ROW,
    },
    MgmtItem {
        section: "Knowledge",
        idx: 5,
        label: "Lessons",
        key: "L",
        row_id: LESSONS_ROW,
    },
    MgmtItem {
        section: "Knowledge",
        idx: 4,
        label: "References",
        key: "R",
        row_id: REFS_ROW,
    },
    MgmtItem {
        section: "Knowledge",
        idx: 10,
        label: "CLI Commands",
        key: "I",
        row_id: CLI_ROW,
    },
    MgmtItem {
        section: "Connections",
        idx: 1,
        label: "Secrets",
        key: "E",
        row_id: ENV_ROW,
    },
    MgmtItem {
        section: "Connections",
        idx: 6,
        label: "LLM endpoints",
        key: "O",
        row_id: MODELS_ROW,
    },
    MgmtItem {
        section: "Connections",
        idx: 7,
        label: "Servers",
        key: "V",
        row_id: SERVERS_ROW,
    },
    MgmtItem {
        section: "Management",
        idx: 0,
        label: "Memory monitor",
        key: "M",
        row_id: MEMORY_ROW,
    },
    MgmtItem {
        section: "Management",
        idx: 12,
        label: "Sync",
        key: "Y",
        row_id: SYNC_ROW,
    },
    MgmtItem {
        section: "Management",
        idx: 13,
        label: "Usage",
        key: "Q",
        row_id: USAGE_ROW,
    },
    MgmtItem {
        section: "Management",
        idx: 14,
        label: "Doctor",
        key: "D",
        row_id: DOCTOR_ROW,
    },
];

mod add;
mod pane;
mod popups;
mod sidebar;
mod status;
