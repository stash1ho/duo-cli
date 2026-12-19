use crate::store::normalize_workspace_path;
use crate::theme::Theme;
use crate::types::{truncate_chars, ChatListEntry, ThreadKind};
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Borders, Clear, List, ListItem, ListState, Paragraph};
use ratatui::Frame;
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ChatScope {
    #[default]
    CurrentDir,
    AllPc,
}

impl ChatScope {
    pub fn toggle(&self) -> Self {
        match self {
            ChatScope::CurrentDir => ChatScope::AllPc,
            ChatScope::AllPc => ChatScope::CurrentDir,
        }
    }

    pub fn label(&self) -> &'static str {
        match self {
            ChatScope::CurrentDir => "Текущая папка",
            ChatScope::AllPc => "Все на ПК",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ChatKindFilter {
    #[default]
    All,
    Mix,
    Gemini,
    ChatGpt,
}

impl ChatKindFilter {
    pub fn next(&self) -> Self {
        match self {
            ChatKindFilter::All => ChatKindFilter::Mix,
            ChatKindFilter::Mix => ChatKindFilter::Gemini,
            ChatKindFilter::Gemini => ChatKindFilter::ChatGpt,
            ChatKindFilter::ChatGpt => ChatKindFilter::All,
        }
    }

    pub fn prev(&self) -> Self {
        match self {
            ChatKindFilter::All => ChatKindFilter::ChatGpt,
            ChatKindFilter::Mix => ChatKindFilter::All,
            ChatKindFilter::Gemini => ChatKindFilter::Mix,
            ChatKindFilter::ChatGpt => ChatKindFilter::Gemini,
        }
    }

    pub fn label(&self) -> &'static str {
        match self {
            ChatKindFilter::All => "Все",
            ChatKindFilter::Mix => "MIX",
            ChatKindFilter::Gemini => "Gemini",
            ChatKindFilter::ChatGpt => "ChatGPT",
        }
    }

    pub fn matches(&self, kind: ThreadKind) -> bool {
        match self {
            ChatKindFilter::All => true,
            ChatKindFilter::Mix => kind == ThreadKind::Mix,
            ChatKindFilter::Gemini => kind == ThreadKind::Agy,
            ChatKindFilter::ChatGpt => kind == ThreadKind::Gpt,
        }
    }
}

#[derive(Debug, Default)]
pub struct ChatListState {
    pub open: bool,
    pub loading: bool,
    pub query: String,
    pub items: Vec<ChatListEntry>,
    pub selected: usize,
    pub current_workspace: String,
    pub scope: ChatScope,
    pub kind_filter: ChatKindFilter,
    pub renaming: bool,
    pub rename_buf: String,
    pub confirm_delete: bool,
}

impl ChatListState {
    pub fn toggle_scope(&mut self) {
        self.scope = self.scope.toggle();
        self.selected = 0;
    }

    pub fn next_filter(&mut self) {
        self.kind_filter = self.kind_filter.next();
        self.selected = 0;
    }

    pub fn prev_filter(&mut self) {
        self.kind_filter = self.kind_filter.prev();
        self.selected = 0;
    }

    pub fn filtered(&self) -> Vec<&ChatListEntry> {
        let q = self.query.trim().to_lowercase();
        let cur_ws = normalize_workspace_path(&self.current_workspace);

        self.items
            .iter()
            .filter(|e| {
                if self.scope == ChatScope::CurrentDir && !cur_ws.is_empty() {
                    if !e
                        .workspaces
                        .iter()
                        .any(|w| normalize_workspace_path(w) == cur_ws)
                    {
                        return false;
                    }
                }
                if !self.kind_filter.matches(e.kind) {
                    return false;
                }
                if q.is_empty() {
                    return true;
                }
                e.title.to_lowercase().contains(&q)
                    || e.kind.badge().to_lowercase().contains(&q)
                    || e.id.to_lowercase().contains(&q)
                    || e.workspaces.iter().any(|w| w.to_lowercase().contains(&q))
            })
            .collect()
    }

    pub fn move_up(&mut self) {
        let len = self.filtered().len();
        if len == 0 {
            self.selected = 0;
        } else {
            let cur = self.selected.min(len - 1);
            self.selected = if cur == 0 { len - 1 } else { cur - 1 };
        }
    }

    pub fn move_down(&mut self) {
        let len = self.filtered().len();
        if len == 0 {
            self.selected = 0;
        } else {
            let cur = self.selected.min(len - 1);
            self.selected = (cur + 1) % len;
        }
    }

    pub fn current_selection(&self) -> Option<ChatListEntry> {
        let list = self.filtered();
        if list.is_empty() {
            None
        } else {
            list.get(self.selected.min(list.len() - 1))
                .map(|e| (*e).clone())
        }
    }
}

pub fn render_chat_list_modal(f: &mut Frame, state: &ChatListState, theme: &Theme) {
    let area = centered_rect(80, 78, f.area());
    f.render_widget(Clear, area);

    let border_type = if theme.rounded_borders {
        BorderType::Rounded
    } else {
        BorderType::Plain
    };

    let outer = Block::default()
        .title(" Чаты [AGY / GPT / MIX] ")
        .borders(Borders::ALL)
        .border_type(border_type)
        .border_style(Style::default().fg(theme.c(&theme.border_active)))
        .style(
            Style::default()
                .bg(theme.c(&theme.surface))
                .fg(theme.c(&theme.text)),
        );

    let inner = outer.inner(area);
    f.render_widget(outer, area);

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(2),
            Constraint::Length(3),
            Constraint::Min(5),
            Constraint::Length(1),
        ])
        .split(inner);

    // Top controls: Scope (Tab) + Model/Kind filter (Left/Right)
    let ws_name = Path::new(&state.current_workspace)
        .file_name()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or(&state.current_workspace);

    let cur_style = if state.scope == ChatScope::CurrentDir {
        Style::default()
            .fg(theme.c(&theme.accent))
            .add_modifier(Modifier::BOLD)
    } else {
        Style::default().fg(theme.c(&theme.muted))
    };
    let all_pc_style = if state.scope == ChatScope::AllPc {
        Style::default()
            .fg(theme.c(&theme.accent))
            .add_modifier(Modifier::BOLD)
    } else {
        Style::default().fg(theme.c(&theme.muted))
    };

    let scope_line = Line::from(vec![
        Span::styled(
            " Область (Tab): ",
            Style::default().fg(theme.c(&theme.muted)),
        ),
        Span::styled(
            if state.scope == ChatScope::CurrentDir {
                format!("[Текущая: {}]", truncate_chars(ws_name, 22))
            } else {
                format!(" Текущая: {} ", truncate_chars(ws_name, 22))
            },
            cur_style,
        ),
        Span::raw("  "),
        Span::styled(
            if state.scope == ChatScope::AllPc {
                "[Все на ПК]"
            } else {
                " Все на ПК "
            },
            all_pc_style,
        ),
    ]);

    let filter_badge = |f_kind: ChatKindFilter, label: &str, active_color: &str| {
        let active = state.kind_filter == f_kind;
        let st = if active {
            Style::default()
                .fg(theme.c(active_color))
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(theme.c(&theme.muted))
        };
        let text = if active {
            format!("[{label}]")
        } else {
            format!(" {label} ")
        };
        Span::styled(text, st)
    };

    let filter_line = Line::from(vec![
        Span::styled(
            " Модели  (←/→): ",
            Style::default().fg(theme.c(&theme.muted)),
        ),
        filter_badge(ChatKindFilter::All, "Все", &theme.accent),
        Span::raw(" "),
        filter_badge(ChatKindFilter::Mix, "MIX", &theme.orch_color),
        Span::raw(" "),
        filter_badge(ChatKindFilter::Gemini, "Gemini", &theme.gemini_color),
        Span::raw(" "),
        filter_badge(ChatKindFilter::ChatGpt, "ChatGPT", &theme.gpt_color),
    ]);

    f.render_widget(Paragraph::new(vec![scope_line, filter_line]), chunks[0]);

    let filter_box = if state.renaming {
        Paragraph::new(format!(
            "Новое имя: {}▏  (Enter — сохранить · Esc — отмена)",
            state.rename_buf
        ))
        .block(
            Block::default()
                .borders(Borders::ALL)
                .border_type(border_type)
                .border_style(Style::default().fg(theme.c(&theme.accent))),
        )
        .style(Style::default().fg(theme.c(&theme.text)))
    } else if state.confirm_delete {
        let sel_title = state
            .current_selection()
            .map(|e| truncate_chars(&e.title, 28))
            .unwrap_or_default();
        Paragraph::new(format!(
            "Удалить «{sel_title}»?  Enter / y — подтвердить · Esc / n — отмена"
        ))
        .block(
            Block::default()
                .borders(Borders::ALL)
                .border_type(border_type)
                .border_style(Style::default().fg(theme.c(&theme.err_color))),
        )
        .style(
            Style::default()
                .fg(theme.c(&theme.err_color))
                .add_modifier(Modifier::BOLD),
        )
    } else {
        Paragraph::new(format!("Поиск: {}", state.query))
            .block(
                Block::default()
                    .borders(Borders::ALL)
                    .border_type(border_type)
                    .border_style(Style::default().fg(theme.c(&theme.border))),
            )
            .style(Style::default().fg(theme.c(&theme.text)))
    };
    f.render_widget(filter_box, chunks[1]);

    let filtered = state.filtered();
    if state.loading {
        let p = Paragraph::new("Загрузка локальных чатов agy и codex...")
            .style(Style::default().fg(theme.c(&theme.muted)));
        f.render_widget(p, chunks[2]);
    } else if filtered.is_empty() {
        let msg = if state.scope == ChatScope::CurrentDir {
            "В текущей папке чатов нет (нажми Tab для «Все на ПК»)"
        } else {
            "Чаты не найдены"
        };
        let p = Paragraph::new(msg).style(Style::default().fg(theme.c(&theme.muted)));
        f.render_widget(p, chunks[2]);
    } else {
        let show_dir = state.scope == ChatScope::AllPc;
        let max_title = chunks[2]
            .width
            .saturating_sub(if show_dir { 42 } else { 28 }) as usize;
        let list_items: Vec<ListItem> = filtered
            .iter()
            .map(|e| {
                let badge_color = match e.kind {
                    ThreadKind::Agy => theme.c(&theme.gemini_color),
                    ThreadKind::Gpt => theme.c(&theme.gpt_color),
                    ThreadKind::Mix => theme.c(&theme.orch_color),
                };
                let mut spans = vec![
                    Span::styled(
                        format!("[{:^3}] ", e.kind.badge()),
                        Style::default()
                            .fg(badge_color)
                            .add_modifier(Modifier::BOLD),
                    ),
                    Span::styled(
                        format!("{}  ", e.updated_at),
                        Style::default().fg(theme.c(&theme.muted)),
                    ),
                ];
                if show_dir {
                    let dir_label = e
                        .workspaces
                        .first()
                        .and_then(|w| Path::new(w).file_name().and_then(|s| s.to_str()))
                        .unwrap_or("?");
                    spans.push(Span::styled(
                        format!("({}) ", truncate_chars(dir_label, 14)),
                        Style::default().fg(theme.c(&theme.muted)),
                    ));
                }
                if e.pinned {
                    spans.push(Span::styled(
                        "★ ",
                        Style::default()
                            .fg(theme.c(&theme.accent))
                            .add_modifier(Modifier::BOLD),
                    ));
                }
                spans.push(Span::styled(
                    truncate_chars(&e.title, max_title.max(12)),
                    Style::default().fg(theme.c(&theme.text)),
                ));
                ListItem::new(Line::from(spans))
            })
            .collect();

        let mut list_state = ListState::default();
        list_state.select(Some(state.selected.min(filtered.len().saturating_sub(1))));

        let list = List::new(list_items).highlight_style(
            Style::default()
                .bg(theme.c(&theme.border))
                .add_modifier(Modifier::BOLD),
        );
        f.render_stateful_widget(list, chunks[2], &mut list_state);
    }

    let hint = Paragraph::new(truncate_chars(
        "Enter: открыть · Tab: папка/все · ←/→: фильтр · F2: имя · ^P: закрепить · Del: удалить · Esc",
        inner.width as usize,
    ))
    .style(Style::default().fg(theme.c(&theme.muted)));
    f.render_widget(hint, chunks[3]);
}

pub fn centered_rect(percent_x: u16, percent_y: u16, r: Rect) -> Rect {
    let w = ((r.width as u32 * percent_x as u32) / 100)
        .max(r.width.min(54) as u32)
        .min(r.width as u32) as u16;
    let h = ((r.height as u32 * percent_y as u32) / 100)
        .max(r.height.min(16) as u32)
        .min(r.height as u32) as u16;
    let x = r.x + r.width.saturating_sub(w) / 2;
    let y = r.y + r.height.saturating_sub(h) / 2;
    Rect::new(x, y, w, h)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_entry(id: &str, kind: ThreadKind, ws: &str) -> ChatListEntry {
        ChatListEntry {
            id: id.into(),
            title: format!("Title {id}"),
            updated_at: "2026-12-04 14:00".into(),
            sort_ts: 1,
            kind,
            agy_id: None,
            codex_id: None,
            duo_thread_id: None,
            workspaces: vec![ws.into()],
            pinned: false,
        }
    }

    #[test]
    fn test_chat_list_scope_and_kind_filters() {
        let mut st = ChatListState::default();
        st.current_workspace = "/home/user/proj".into();
        st.items = vec![
            mk_entry("1", ThreadKind::Mix, "/home/user/proj"),
            mk_entry("2", ThreadKind::Agy, "/home/user/proj"),
            mk_entry("3", ThreadKind::Gpt, "/home/user/other"),
        ];

        // Default: CurrentDir + All -> 2 items
        assert_eq!(st.filtered().len(), 2);

        // Filter Mix in CurrentDir -> 1 item
        st.kind_filter = ChatKindFilter::Mix;
        assert_eq!(st.filtered().len(), 1);
        assert_eq!(st.filtered()[0].id, "1");

        // Switch to AllPc + ChatGpt -> 1 item ("3")
        st.toggle_scope();
        st.kind_filter = ChatKindFilter::ChatGpt;
        assert_eq!(st.filtered().len(), 1);
        assert_eq!(st.filtered()[0].id, "3");
    }

    #[test]
    fn test_cyrillic_search_and_clamped_selection() {
        let mut st = ChatListState::default();
        st.current_workspace = "/tmp".into();
        st.scope = ChatScope::AllPc;
        let mut e = mk_entry("99", ThreadKind::Gpt, "/tmp");
        e.title = "Криптография практика".into();
        st.items = vec![e];
        st.query = "крипто".into();
        st.selected = 10;

        let f = st.filtered();
        assert_eq!(f.len(), 1);
        assert_eq!(st.current_selection().unwrap().id, "99");
    }
}
