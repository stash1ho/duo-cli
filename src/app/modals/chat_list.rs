use crate::app::state::{App, AppEvent};
use crate::store::{chat_entry_key, list_all_chats_in};
use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};

impl App {
    pub(in crate::app) fn handle_chat_list_key(&mut self, key: KeyEvent) {
        let is_press = key.kind == KeyEventKind::Press;
        if let Some(idx) = self.modals.chat_list.menu {
            match key.code {
                KeyCode::Esc => self.modals.chat_list.menu = None,
                KeyCode::Up => self.modals.chat_list.menu = Some((idx + 3) % 4),
                KeyCode::Down => self.modals.chat_list.menu = Some((idx + 1) % 4),
                KeyCode::Enter if is_press => {
                    self.modals.chat_list.menu = None;
                    let action = match idx {
                        0 => KeyEvent::from(KeyCode::Enter),
                        1 => KeyEvent::from(KeyCode::F(2)),
                        2 => KeyEvent::new(KeyCode::Char('p'), KeyModifiers::CONTROL),
                        _ => KeyEvent::from(KeyCode::Delete),
                    };
                    self.handle_chat_list_key(action);
                }
                _ => {}
            }
            return;
        }
        if self.modals.chat_list.renaming {
            match key.code {
                KeyCode::Esc if is_press => {
                    self.modals.chat_list.renaming = false;
                    self.modals.chat_list.rename_buf.clear();
                }
                KeyCode::Enter if is_press => {
                    let new_title = self.modals.chat_list.rename_buf.trim().to_string();
                    self.modals.chat_list.renaming = false;
                    self.modals.chat_list.rename_buf.clear();
                    if !new_title.is_empty() {
                        if let Some(entry) = self.modals.chat_list.current_selection() {
                            let key = chat_entry_key(&entry);
                            for item in &mut self.modals.chat_list.items {
                                if chat_entry_key(item) == key {
                                    item.title = new_title.clone();
                                }
                            }
                            self.modals.chat_list.reindex();
                            if entry.duo_thread_id.as_deref() == Some(self.thread.id.as_str()) {
                                self.thread.title = new_title.clone();
                                self.spawn_save_thread();
                            }
                            match self.history.rename_chat(
                                key,
                                entry.duo_thread_id.clone(),
                                new_title.clone(),
                            ) {
                                Ok(()) => self.set_notice(format!("Переименовано: {new_title}")),
                                Err(e) => self.set_notice(format!("Ошибка сохранения: {e}")),
                            }
                        }
                    }
                }
                KeyCode::Backspace => {
                    self.modals.chat_list.rename_buf.pop();
                }
                KeyCode::Char(c)
                    if !key.modifiers.contains(KeyModifiers::CONTROL)
                        && !key.modifiers.contains(KeyModifiers::ALT) =>
                {
                    self.modals.chat_list.rename_buf.push(c);
                }
                _ => {}
            }
            return;
        }
        if self.modals.chat_list.confirm_delete {
            match key.code {
                KeyCode::Esc | KeyCode::Char('n' | 'N' | 'н' | 'Н') if is_press => {
                    self.modals.chat_list.confirm_delete = false;
                }
                KeyCode::Enter | KeyCode::Char('y' | 'Y' | 'д' | 'Д') if is_press => {
                    self.modals.chat_list.confirm_delete = false;
                    if let Some(entry) = self.modals.chat_list.current_selection() {
                        let key = chat_entry_key(&entry);
                        let old_title = entry.title.clone();
                        let was_active =
                            entry.duo_thread_id.as_deref() == Some(self.thread.id.as_str());
                        let del_res = self.history.delete_chat(
                            key.clone(),
                            entry.duo_thread_id.clone(),
                            entry.agy_id.clone(),
                            entry.codex_id.clone(),
                        );
                        self.modals
                            .chat_list
                            .items
                            .retain(|it| chat_entry_key(it) != key);
                        self.modals.chat_list.reindex();
                        let max_idx = self.modals.chat_list.filtered().len().saturating_sub(1);
                        self.modals.chat_list.selected =
                            self.modals.chat_list.selected.min(max_idx);
                        if was_active {
                            self.reset_to_new_chat(false);
                        }
                        match del_res {
                            Ok(()) => self.set_notice(format!("Чат удалён: {old_title}")),
                            Err(e) => self.set_notice(format!("Ошибка сохранения: {e}")),
                        }
                    }
                }
                _ => {}
            }
            return;
        }

        if is_press && key.code == KeyCode::F(2) {
            if let Some(entry) = self.modals.chat_list.current_selection() {
                self.modals.chat_list.renaming = true;
                self.modals.chat_list.rename_buf = entry.title;
            }
            return;
        }
        if is_press
            && (key.modifiers.contains(KeyModifiers::CONTROL)
                || key.modifiers.contains(KeyModifiers::ALT))
        {
            if let KeyCode::Char(c) = key.code {
                let lc = c.to_lowercase().next().unwrap_or(c);
                if matches!(lc, 'p' | 'з') {
                    if let Some(entry) = self.modals.chat_list.current_selection() {
                        let key = chat_entry_key(&entry);
                        let now_pinned = !entry.pinned;
                        for item in &mut self.modals.chat_list.items {
                            if chat_entry_key(item) == key {
                                item.pinned = now_pinned;
                            }
                        }
                        self.modals.chat_list.items.sort_by(|a, b| {
                            b.pinned
                                .cmp(&a.pinned)
                                .then_with(|| b.sort_ts.cmp(&a.sort_ts))
                        });
                        self.modals.chat_list.reindex();
                        if let Some(pos) = self
                            .modals
                            .chat_list
                            .filtered()
                            .iter()
                            .position(|it| chat_entry_key(it) == key)
                        {
                            self.modals.chat_list.selected = pos;
                        } else {
                            let max_idx = self.modals.chat_list.filtered().len().saturating_sub(1);
                            self.modals.chat_list.selected =
                                self.modals.chat_list.selected.min(max_idx);
                        }
                        if entry.duo_thread_id.as_deref() == Some(self.thread.id.as_str()) {
                            self.thread.pinned = now_pinned;
                            self.spawn_save_thread();
                        }
                        match self
                            .history
                            .set_pinned(key, entry.duo_thread_id.clone(), now_pinned)
                        {
                            Ok(()) => self.set_notice(if now_pinned {
                                "Чат закреплён ★"
                            } else {
                                "Чат откреплён"
                            }),
                            Err(e) => self.set_notice(format!("Ошибка сохранения: {e}")),
                        }
                    }
                    return;
                }
                if key.modifiers.contains(KeyModifiers::CONTROL) && matches!(lc, 'd' | 'в') {
                    if self.modals.chat_list.current_selection().is_some() {
                        self.modals.chat_list.confirm_delete = true;
                    }
                    return;
                }
            }
        }

        match key.code {
            KeyCode::Esc if is_press => {
                self.modals.chat_list.open = false;
                self.modals.chat_list.renaming = false;
                self.modals.chat_list.rename_buf.clear();
                self.modals.chat_list.confirm_delete = false;
            }
            KeyCode::Delete if is_press => {
                if self.modals.chat_list.current_selection().is_some() {
                    self.modals.chat_list.confirm_delete = true;
                }
            }
            KeyCode::F(3) if is_press && self.modals.chat_list.current_selection().is_some() => {
                self.modals.chat_list.menu = Some(0)
            }
            KeyCode::Tab if is_press => self.modals.chat_list.toggle_scope(),
            KeyCode::Left => self.modals.chat_list.prev_filter(),
            KeyCode::Right => self.modals.chat_list.next_filter(),
            KeyCode::Up => self.modals.chat_list.move_up(),
            KeyCode::Down => self.modals.chat_list.move_down(),
            KeyCode::Backspace => {
                self.modals.chat_list.query.pop();
                self.modals.chat_list.selected = 0;
                self.modals.chat_list.reindex();
            }
            KeyCode::Enter if is_press => {
                if let Some(entry) = self.modals.chat_list.current_selection() {
                    self.user_interacted_before_continue = true;
                    self.open_chat_entry(entry);
                    self.modals.chat_list.open = false;
                }
            }
            KeyCode::Char(c)
                if !key.modifiers.contains(KeyModifiers::CONTROL)
                    && !key.modifiers.contains(KeyModifiers::ALT) =>
            {
                self.modals.chat_list.query.push(c);
                self.modals.chat_list.selected = 0;
                self.modals.chat_list.reindex();
            }
            _ => {}
        }
    }

    pub(in crate::app) fn open_chat_list(&mut self) {
        self.modals.chat_list.open = true;
        self.modals.chat_list.loading = true;
        self.modals.chat_list.menu = None;
        self.modals.chat_list.items.clear();
        self.modals.chat_list.index = None;
        self.modals.chat_list.query.clear();
        self.modals.chat_list.selected = 0;
        self.modals.chat_list.renaming = false;
        self.modals.chat_list.rename_buf.clear();
        self.modals.chat_list.confirm_delete = false;
        self.modals.chat_list.current_workspace = self.thread.workspace.clone();
        self.modals.chat_list.scope = self.config.default_chat_scope;
        self.modals.chat_list.kind_filter = self.config.default_chat_filter;

        let agy_bin = self.config.agy_bin.clone();
        let tx = self.tx.clone();
        let flush_handle = self.history.flush_handle();
        let paths = self.history.paths().clone();
        if let Ok(rt) = tokio::runtime::Handle::try_current() {
            let handle = rt.spawn(async move {
                let flush_res = flush_handle.flush().await;
                let loaded = list_all_chats_in(&paths, &agy_bin).await;
                let _ = tx.send(AppEvent::ChatsLoaded(loaded.items));
                if let Err(errs) = flush_res {
                    let _ = tx.send(AppEvent::SaveError(errs.join("; ")));
                }
                if let Some(warning) = loaded.warning {
                    let _ = tx.send(AppEvent::SaveError(warning));
                }
            });
            self.track_bg_task(handle);
        }
    }
}
