use crate::theme::Theme;
use crate::types::truncate_chars;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Borders, Clear, Paragraph};
use ratatui::Frame;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiffEntry {
    pub title: String,
    pub diff: String,
}

#[derive(Debug, Default)]
pub struct DiffModalState {
    pub open: bool,
    pub loading: bool,
    pub entries: Vec<DiffEntry>,
    pub selected: usize,
    pub scroll: usize,
}

impl DiffModalState {
    pub fn open_loading(&mut self) {
        self.open = true;
        self.loading = true;
        self.entries.clear();
        self.selected = 0;
        self.scroll = 0;
    }

    pub fn open_with(&mut self, entries: Vec<DiffEntry>) {
        self.open = true;
        self.loading = false;
        self.entries = entries;
        self.selected = self.entries.len().saturating_sub(1);
        self.scroll = 0;
    }

    pub fn next_entry(&mut self) {
        if !self.entries.is_empty() {
            self.selected = (self.selected + 1) % self.entries.len();
            self.scroll = 0;
        }
    }

    pub fn prev_entry(&mut self) {
        if !self.entries.is_empty() {
            self.selected = if self.selected == 0 {
                self.entries.len() - 1
            } else {
                self.selected - 1
            };
            self.scroll = 0;
        }
    }

    pub fn current_entry(&self) -> Option<&DiffEntry> {
        self.entries
            .get(self.selected.min(self.entries.len().saturating_sub(1)))
    }
}

pub fn render_diff_modal(f: &mut Frame, state: &DiffModalState, theme: &Theme) {
    let area = centered_rect(86, 82, f.area());
    f.render_widget(Clear, area);

    let btype = if theme.rounded_borders {
        BorderType::Rounded
    } else {
        BorderType::Plain
    };

    let count = state.entries.len();
    let title = if state.loading {
        " Diff изменений (загрузка...) ".to_string()
    } else if let Some(cur) = state.current_entry() {
        format!(
            " Diff изменений ({}/{}) · {} ",
            state.selected.min(count.saturating_sub(1)) + 1,
            count,
            truncate_chars(&cur.title, 38)
        )
    } else {
        " Diff изменений (пусто) ".to_string()
    };

    let block = Block::default()
        .title(title)
        .borders(Borders::ALL)
        .border_type(btype)
        .border_style(Style::default().fg(theme.c(&theme.accent)))
        .style(Style::default().bg(theme.c(&theme.surface)));

    let inner = block.inner(area);
    f.render_widget(block, area);
    if inner.height < 5 || inner.width < 24 {
        return;
    }

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(1),
            Constraint::Min(3),
            Constraint::Length(2),
        ])
        .split(inner);

    let header_line = if count > 1 {
        let mut spans = vec![Span::styled(
            " Файлы (←/→): ",
            Style::default().fg(theme.c(&theme.muted)),
        )];
        for (i, e) in state.entries.iter().enumerate() {
            let short = e.title.split_whitespace().last().unwrap_or(&e.title);
            let active = i == state.selected;
            let st = if active {
                Style::default()
                    .fg(theme.c(&theme.accent))
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(theme.c(&theme.muted))
            };
            let tok = if active {
                format!("[{}: {}] ", i + 1, truncate_chars(short, 18))
            } else {
                format!("{}: {} ", i + 1, truncate_chars(short, 14))
            };
            spans.push(Span::styled(tok, st));
        }
        Line::from(spans)
    } else {
        Line::from(Span::styled(
            state
                .current_entry()
                .map(|e| format!(" {}", e.title))
                .unwrap_or_else(|| " Нет зафиксированных правок".to_string()),
            Style::default().fg(theme.c(&theme.muted)),
        ))
    };
    f.render_widget(Paragraph::new(header_line), chunks[0]);

    let visible_h = chunks[1].height as usize;
    let body_w = chunks[1].width.saturating_sub(2) as usize;
    if state.loading {
        f.render_widget(
            Paragraph::new(" Загрузка git diff...")
                .style(Style::default().fg(theme.c(&theme.muted))),
            chunks[1],
        );
    } else if let Some(entry) = state.current_entry() {
        let total_lines = entry.diff.lines().count();
        let max_scroll = total_lines.saturating_sub(visible_h);
        let top = state.scroll.min(max_scroll);
        let slice: Vec<Line<'static>> = entry
            .diff
            .lines()
            .skip(top)
            .take(visible_h)
            .map(|raw| {
                let st =
                    if raw.starts_with("+++") || raw.starts_with("---") || raw.starts_with("diff ")
                    {
                        Style::default()
                            .fg(theme.c(&theme.muted))
                            .add_modifier(Modifier::BOLD)
                    } else if raw.starts_with("@@") {
                        Style::default()
                            .fg(theme.c(&theme.accent))
                            .add_modifier(Modifier::BOLD)
                    } else if raw.starts_with('+') {
                        Style::default().fg(theme.c(&theme.ok_color))
                    } else if raw.starts_with('-') {
                        Style::default().fg(theme.c(&theme.err_color))
                    } else {
                        Style::default().fg(theme.c(&theme.text))
                    };
                Line::from(Span::styled(
                    format!(" {}", truncate_chars(raw, body_w)),
                    st,
                ))
            })
            .collect();
        f.render_widget(Paragraph::new(slice), chunks[1]);
    } else {
        f.render_widget(
            Paragraph::new(" В текущем чате и git working tree изменений не найдено.")
                .style(Style::default().fg(theme.c(&theme.muted))),
            chunks[1],
        );
    }

    let footer = " ←/→: файл · ↑/↓/PgUp/PgDn: прокрутка · c: копировать diff · Esc: закрыть";
    f.render_widget(
        Paragraph::new(vec![
            Line::from(Span::styled(
                "─".repeat(chunks[2].width as usize),
                Style::default().fg(theme.c(&theme.border)),
            )),
            Line::from(Span::styled(
                truncate_chars(footer, chunks[2].width as usize),
                Style::default().fg(theme.c(&theme.muted)),
            )),
        ]),
        chunks[2],
    );
}

fn centered_rect(percent_x: u16, percent_y: u16, r: Rect) -> Rect {
    let min_h = 14u16.min(r.height);
    let min_w = 50u16.min(r.width);
    let target_h = (r.height * percent_y / 100).max(min_h);
    let target_w = (r.width * percent_x / 100).max(min_w);
    let y = r.y + r.height.saturating_sub(target_h) / 2;
    let x = r.x + r.width.saturating_sub(target_w) / 2;
    Rect::new(x, y, target_w, target_h)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_diff_modal_entry_navigation() {
        use ratatui::{backend::TestBackend, Terminal};

        let mut st = DiffModalState::default();
        st.open_with(vec![
            DiffEntry {
                title: "edit a.rs".into(),
                diff: "+a\n-b".into(),
            },
            DiffEntry {
                title: "edit b.rs".into(),
                diff: "+c".into(),
            },
        ]);
        assert!(st.open);
        assert_eq!(st.selected, 1);
        st.scroll = 5;
        st.prev_entry();
        assert_eq!(st.selected, 0);
        assert_eq!(st.scroll, 0);
        st.scroll = 4;
        st.prev_entry();
        assert_eq!(st.selected, 1);
        assert_eq!(st.scroll, 0);
        st.scroll = 3;
        st.next_entry();
        assert_eq!(st.selected, 0);
        assert_eq!(st.scroll, 0);

        let theme = Theme::default();
        let mut terminal = Terminal::new(TestBackend::new(90, 28)).unwrap();
        terminal
            .draw(|f| render_diff_modal(f, &st, &theme))
            .unwrap();
        let text: String = terminal
            .backend()
            .buffer()
            .content
            .iter()
            .map(|c| c.symbol())
            .collect();
        assert!(text.contains("edit a.rs"), "missing entry title: {text}");
        assert!(text.contains("+a"), "missing added diff line: {text}");
        assert!(text.contains("-b"), "missing removed diff line: {text}");
    }

    #[test]
    fn test_diff_modal_slices_visible_lines_and_clamps_eof() {
        use ratatui::{backend::TestBackend, Terminal};

        let diff = (0..200)
            .map(|i| format!("+diff_row_{i:03}"))
            .collect::<Vec<_>>()
            .join("\n");
        let mut st = DiffModalState::default();
        st.open_with(vec![DiffEntry {
            title: "big.rs".into(),
            diff,
        }]);
        st.scroll = 100;
        let theme = Theme::default();
        let mut terminal = Terminal::new(TestBackend::new(90, 20)).unwrap();
        terminal
            .draw(|f| render_diff_modal(f, &st, &theme))
            .unwrap();
        let text: String = terminal
            .backend()
            .buffer()
            .content
            .iter()
            .map(|c| c.symbol())
            .collect();
        assert!(
            text.contains("+diff_row_100"),
            "expected row 100 at scroll=100: {text}"
        );
        assert!(
            !text.contains("+diff_row_099"),
            "row 099 should be scrolled above viewport"
        );

        st.scroll = 9999;
        terminal
            .draw(|f| render_diff_modal(f, &st, &theme))
            .unwrap();
        let eof_text: String = terminal
            .backend()
            .buffer()
            .content
            .iter()
            .map(|c| c.symbol())
            .collect();
        assert!(
            eof_text.contains("+diff_row_199"),
            "expected final row 199 when clamped at EOF: {eof_text}"
        );
    }
}
