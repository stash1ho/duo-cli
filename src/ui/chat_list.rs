use super::components::*;
use crate::config::{ChatKindFilter, ChatScope};
use crate::store::normalize_workspace_path;
use crate::types::{ChatListEntry, ThreadKind};
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::widgets::Paragraph;
use ratatui::Frame;
use std::path::Path;

#[derive(Debug)]
pub struct HistoryIndex {
    positions: Vec<usize>,
    scope: ChatScope,
    kind: ChatKindFilter,
    query: String,
    workspace: String,
    len: usize,
}
#[derive(Debug, Default)]
pub struct ChatListState {
    pub menu: Option<usize>,
    pub index: Option<HistoryIndex>,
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
    pub pending_delete: Option<ChatListEntry>,
}

impl ChatListState {
    pub fn toggle_scope(&mut self) {
        self.scope = self.scope.toggle();
        self.selected = 0;
        self.reindex();
    }

    pub fn next_filter(&mut self) {
        self.kind_filter = self.kind_filter.next();
        self.selected = 0;
        self.reindex();
    }

    pub fn prev_filter(&mut self) {
        self.kind_filter = self.kind_filter.prev();
        self.selected = 0;
        self.reindex();
    }

    fn matches(&self) -> Vec<usize> {
        let q = self.query.trim().to_lowercase();
        let cur_ws = normalize_workspace_path(&self.current_workspace);

        self.items
            .iter()
            .enumerate()
            .filter(|(_, e)| {
                if self.scope == ChatScope::CurrentDir
                    && !cur_ws.is_empty()
                    && !e
                        .workspaces
                        .iter()
                        .any(|w| normalize_workspace_path(w) == cur_ws)
                {
                    return false;
                }
                if !self.kind_filter.matches(e.kind) {
                    return false;
                }
                if q.is_empty() {
                    return true;
                }
                e.title.to_lowercase().contains(&q)
                    || e.kind.badge().to_lowercase().contains(&q)
                    || (e.kind == ThreadKind::Agy && "gemini".contains(&q))
                    || e.id.to_lowercase().contains(&q)
                    || e.workspaces.iter().any(|w| w.to_lowercase().contains(&q))
            })
            .map(|(i, _)| i)
            .collect()
    }

    pub fn reindex(&mut self) {
        let index = self.matches();
        self.selected = self.selected.min(index.len().saturating_sub(1));
        self.index = Some(HistoryIndex {
            positions: index,
            scope: self.scope,
            kind: self.kind_filter,
            query: self.query.clone(),
            workspace: self.current_workspace.clone(),
            len: self.items.len(),
        });
    }
    fn indices(&self) -> std::borrow::Cow<'_, [usize]> {
        match &self.index {
            Some(v)
                if v.len == self.items.len()
                    && v.scope == self.scope
                    && v.kind == self.kind_filter
                    && v.query == self.query
                    && v.workspace == self.current_workspace =>
            {
                std::borrow::Cow::Borrowed(&v.positions)
            }
            _ => std::borrow::Cow::Owned(self.matches()),
        }
    }
    pub fn filtered(&self) -> Vec<&ChatListEntry> {
        self.indices()
            .iter()
            .filter_map(|&i| self.items.get(i))
            .collect()
    }
    pub fn move_up(&mut self) {
        let len = self.indices().len();
        if len == 0 {
            self.selected = 0;
        } else {
            let cur = self.selected.min(len - 1);
            self.selected = if cur == 0 { len - 1 } else { cur - 1 };
        }
    }

    pub fn move_down(&mut self) {
        let len = self.indices().len();
        if len == 0 {
            self.selected = 0;
        } else {
            let cur = self.selected.min(len - 1);
            self.selected = (cur + 1) % len;
        }
    }

    pub fn current_selection(&self) -> Option<ChatListEntry> {
        let list = self.indices();
        self.items
            .get(*list.get(self.selected.min(list.len().saturating_sub(1)))?)
            .cloned()
    }
}
fn display_title(e: &ChatListEntry) -> &str {
    if e.title.trim().is_empty() || e.title == e.id || uuid::Uuid::parse_str(&e.title).is_ok() {
        "Без названия"
    } else {
        &e.title
    }
}

fn group(entry: &ChatListEntry, today: chrono::NaiveDate) -> &'static str {
    if entry.pinned {
        return "Закреплённые";
    }
    let Some(date) = chrono::DateTime::from_timestamp(entry.sort_ts, 0) else {
        return "Ранее";
    };
    match (today - date.with_timezone(&chrono::Local).date_naive()).num_days() {
        ..=0 => "Сегодня",
        1 => "Вчера",
        2..=6 => "Последние 7 дней",
        _ => "Ранее",
    }
}

fn folder(path: &str) -> &str {
    Path::new(path)
        .file_name()
        .and_then(|x| x.to_str())
        .unwrap_or(path)
}

pub fn render_chat_list_modal(f: &mut Frame, v: &super::UiView<'_>, hits: &mut Hits) {
    let s = v.chat_list;
    let t = v.theme;
    let indices = s.indices();
    let n = indices.len();
    let entry = |i: usize| &s.items[indices[i]];
    let today = chrono::Local::now().date_naive();
    let stride = if f.area().width >= 112 && f.area().height >= 34 {
        2
    } else {
        1
    };
    let mut desired = 0;
    let mut prev = "";
    for i in 0..n.min(32) {
        let label = group(entry(i), today);
        desired += stride + u16::from(prev != label);
        prev = label;
    }
    let h = (desired.max(3) + 8).min(36);
    let r = window(f, &format!("История чатов   ·   {n}"), 100, h, t);
    if r.height < 5 || r.width < 12 {
        return;
    }
    let muted = Style::default().fg(t.c(&t.muted));
    let accent = Style::default()
        .fg(t.c(&t.accent))
        .add_modifier(Modifier::BOLD);
    let editing = s.renaming || s.confirm_delete || s.menu.is_some();
    search(
        f,
        row(r, 0),
        "Поиск",
        &s.query,
        "Название или папка",
        !editing,
        t,
    );
    let scope = if s.scope == ChatScope::AllPc {
        "Все папки".to_owned()
    } else {
        format!("./{}", folder(&s.current_workspace))
    };
    let scope_w = (unicode_width::UnicodeWidthStr::width(scope.as_str()) + 2)
        .min(r.width.saturating_div(2).max(10) as usize) as u16;
    let filters_budget = r.width.saturating_sub(scope_w.saturating_add(1));
    let tabs = row(r, 1);
    let mut x: u16 = 0;
    for kind in [
        ChatKindFilter::All,
        ChatKindFilter::Mix,
        ChatKindFilter::Gemini,
        ChatKindFilter::ChatGpt,
    ] {
        let label = if kind == ChatKindFilter::ChatGpt {
            "GPT"
        } else {
            kind.label()
        };
        if r.width < 42 && kind != s.kind_filter {
            continue;
        }
        let need = (unicode_width::UnicodeWidthStr::width(label) + 2) as u16;
        if kind != s.kind_filter && x.saturating_add(need) > filters_budget {
            continue;
        }
        let rem = filters_budget.saturating_sub(x);
        if rem == 0 {
            break;
        }
        x += token(
            f,
            cols(tabs, x, rem),
            label,
            kind == s.kind_filter,
            t,
            Hit::Filter(kind),
            hits,
        );
    }
    let w = scope_w.min(r.width.saturating_sub(x));
    if w > 0 {
        token(
            f,
            cols(tabs, r.width - w, w),
            &scope,
            true,
            t,
            Hit::Scope,
            hits,
        );
    }
    let body = Rect::new(r.x, r.y + 3, r.width, r.height.saturating_sub(5));
    let selected_idx = s.selected.min(n.saturating_sub(1));
    if s.loading || n == 0 {
        empty(
            f,
            body,
            if s.loading {
                "Загрузка чатов…"
            } else {
                "Нет чатов по этим условиям"
            },
            t,
        );
    } else {
        // Walk back only as far as the viewport. Each page begins with its group heading.
        let mut start = selected_idx;
        let mut used = stride + 1;
        while start > 0 {
            let cost =
                stride + u16::from(group(entry(start), today) != group(entry(start - 1), today));
            if used + cost > body.height {
                break;
            }
            start -= 1;
            used += cost;
        }
        let mut y = 0;
        let mut last = "";
        let mut shown = 0;
        for i in start..n {
            let e = entry(i);
            let section = group(e, today);
            if section != last && body.height > stride {
                if y + 1 + stride > body.height {
                    break;
                }
                f.render_widget(
                    Paragraph::new(format!(" {section}")).style(accent),
                    row(body, y),
                );
                y += 1;
                last = section;
            }
            if y + stride > body.height {
                break;
            }
            let active = i == selected_idx;
            let is_current = e.duo_thread_id.as_deref() == Some(&v.thread.id)
                || (e.duo_thread_id.is_none()
                    && ((e.agy_id.is_some() && e.agy_id == v.thread.agy_session_id)
                        || (e.codex_id.is_some() && e.codex_id == v.thread.codex_session_id)));
            let a = Rect::new(body.x, body.y + y, body.width.saturating_sub(1), stride);
            let (kind, color) = match e.kind {
                ThreadKind::Agy => ("Gemini", &t.gemini_color),
                ThreadKind::Gpt => ("GPT", &t.gpt_color),
                ThreadKind::Mix => ("MIX", &t.orch_color),
            };
            let path = e.workspaces.first().map_or("—", String::as_str);
            let time = if matches!(section, "Сегодня" | "Вчера") {
                e.updated_at.split_whitespace().next_back().unwrap_or("")
            } else {
                &e.updated_at
            };
            let meta = if stride == 2 {
                time.to_owned()
            } else if a.width >= 61 {
                format!("{}   {time}", clip(folder(path), 14))
            } else {
                time.to_owned()
            };
            let right = (unicode_width::UnicodeWidthStr::width(meta.as_str()) + 2)
                .min(usize::from(a.width / 2)) as u16;
            let tag = if a.width > 42 { 10 } else { 2 };
            let title = display_title(e);
            f.render_widget(Paragraph::new("").style(selected(t, active)), a);
            if tag > 2 {
                f.render_widget(
                    Paragraph::new(format!(" {kind}")).style(Style::default().fg(t.c(color))),
                    cols(row(a, 0), 0, 8),
                );
            }
            if is_current {
                f.render_widget(
                    Paragraph::new("●").style(accent),
                    cols(row(a, 0), tag - 2, 1),
                );
            }
            let tw = a.width.saturating_sub(tag + right);
            f.render_widget(
                Paragraph::new(clip(title, tw)).style(selected(t, active)),
                cols(row(a, 0), tag, tw),
            );
            f.render_widget(
                Paragraph::new(format!("{meta} "))
                    .right_aligned()
                    .style(muted),
                cols(row(a, 0), a.width - right, right),
            );
            if stride == 2 {
                let desc = if is_current {
                    format!("Открыт сейчас   ·   {path}")
                } else {
                    path.to_owned()
                };
                f.render_widget(
                    Paragraph::new(clip(&desc, a.width.saturating_sub(tag + 1))).style(muted),
                    cols(row(a, 1), tag, a.width),
                );
            }
            hits.push((a, Hit::Chat(i)));
            shown += 1;
            y += stride;
        }
        scrollbar(f, body, start, n, shown, t);
    }
    let foot = row(r, r.height - 1);
    if editing {
        hits.clear();
        let Some(e) = s.current_selection() else {
            return;
        };
        if let Some(idx) = s.menu {
            let menu = window(f, &clip(display_title(&e), 38), 46, 6, t);
            for (j, label) in [
                "Открыть",
                "Переименовать",
                if e.pinned {
                    "Открепить"
                } else {
                    "Закрепить"
                },
                "Удалить…",
            ]
            .iter()
            .enumerate()
            {
                let a = row(menu, j as u16);
                let mut style = selected(t, idx == j);
                if j == 3 {
                    style = style.fg(t.c(&t.err_color));
                }
                f.render_widget(Paragraph::new(format!(" {label}")).style(style), a);
                hits.push((a, Hit::Menu(j)));
            }
            f.render_widget(
                footer_line("↑/↓ Выбор   Enter Выполнить   Esc Закрыть", r.width, t),
                foot,
            );
        } else if s.renaming {
            search(
                f,
                row(r, r.height - 2),
                "Название",
                &s.rename_buf,
                "Введите название",
                true,
                t,
            );
            controls(
                f,
                foot,
                &[("Enter Сохранить", Hit::Apply), ("Esc Отмена", Hit::Cancel)],
                t,
                hits,
            );
        } else {
            f.render_widget(
                Paragraph::new(clip(&format!(" Удалить «{}»?", display_title(&e)), r.width))
                    .style(Style::default().fg(t.c(&t.err_color))),
                row(r, r.height - 2),
            );
            controls(
                f,
                foot,
                &[("Esc Отмена", Hit::Cancel), ("Enter Удалить", Hit::Apply)],
                t,
                hits,
            );
        }
    } else {
        controls(
            f,
            foot,
            &[
                ("Enter Открыть", Hit::Apply),
                ("F3 Действия", Hit::More),
                ("Esc Назад", Hit::Cancel),
                ("Tab Папка", Hit::Scope),
                ("← → Агент", Hit::Filter(s.kind_filter.next())),
            ],
            t,
            hits,
        );
    }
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
        let mut st = ChatListState {
            current_workspace: "/home/user/proj".into(),
            items: vec![
                mk_entry("1", ThreadKind::Mix, "/home/user/proj"),
                mk_entry("2", ThreadKind::Agy, "/home/user/proj"),
                mk_entry("3", ThreadKind::Gpt, "/home/user/other"),
            ],
            ..Default::default()
        };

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
        let mut st = ChatListState {
            current_workspace: "/tmp".into(),
            scope: ChatScope::AllPc,
            ..Default::default()
        };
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
