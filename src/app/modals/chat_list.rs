use crate::app::state::{App, AppEvent};
use crate::store::{
    chat_entry_key, delete_duo_thread, list_all_chats, load_chat_meta, load_duo_thread,
    save_chat_meta, save_thread,
};
use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};

impl App {
    pub(in crate::app) fn handle_chat_list_key(&mut self, key: KeyEvent) {
        let is_press = key.kind == KeyEventKind::Press;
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
                            let mut meta = load_chat_meta();
                            let mut save_err: Option<std::io::Error> = None;
                            meta.custom_titles.insert(key.clone(), new_title.clone());
                            if let Err(e) = save_chat_meta(&meta) {
                                save_err.get_or_insert(e);
                            }
                            for item in &mut self.modals.chat_list.items {
                                if chat_entry_key(item) == key {
                                    item.title = new_title.clone();
                                }
                            }
                            if let Some(ref did) = entry.duo_thread_id {
                                if did == &self.thread.id {
                                    self.thread.title = new_title.clone();
                                    self.spawn_save_thread();
                                } else if let Some(mut t) = load_duo_thread(did) {
                                    t.title = new_title.clone();
                                    if let Err(e) = save_thread(&t) {
                                        save_err.get_or_insert(e);
                                    }
                                }
                            }
                            if let Some(e) = save_err {
                                self.set_notice(format!("Ошибка сохранения: {e}"));
                            } else {
                                self.set_notice(format!("Переименовано: {new_title}"));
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
                KeyCode::Esc | KeyCode::Char('n' | 'N' | 'т' | 'Т') if is_press => {
                    self.modals.chat_list.confirm_delete = false;
                }
                KeyCode::Enter | KeyCode::Char('y' | 'Y' | 'н' | 'Н') if is_press => {
                    self.modals.chat_list.confirm_delete = false;
                    if let Some(entry) = self.modals.chat_list.current_selection() {
                        let key = chat_entry_key(&entry);
                        let old_title = entry.title.clone();
                        let mut save_err: Option<std::io::Error> = None;
                        if let Some(ref did) = entry.duo_thread_id {
                            if let Err(e) = delete_duo_thread(did) {
                                save_err.get_or_insert(e);
                            }
                        }
                        let mut meta = load_chat_meta();
                        meta.pinned.remove(&key);
                        meta.custom_titles.remove(&key);
                        if entry.duo_thread_id.is_none()
                            || entry.agy_id.is_some()
                            || entry.codex_id.is_some()
                        {
                            meta.hidden.insert(key.clone());
                        }
                        if let Err(e) = save_chat_meta(&meta) {
                            save_err.get_or_insert(e);
                        }
                        self.modals
                            .chat_list
                            .items
                            .retain(|it| chat_entry_key(it) != key);
                        let max_idx = self.modals.chat_list.filtered().len().saturating_sub(1);
                        self.modals.chat_list.selected =
                            self.modals.chat_list.selected.min(max_idx);
                        if entry.duo_thread_id.as_deref() == Some(self.thread.id.as_str()) {
                            self.new_chat();
                        }
                        if let Some(e) = save_err {
                            self.set_notice(format!("Ошибка сохранения: {e}"));
                        } else {
                            self.set_notice(format!("Чат удалён: {old_title}"));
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
                        let mut meta = load_chat_meta();
                        let now_pinned = if meta.pinned.contains(&key) {
                            meta.pinned.remove(&key);
                            false
                        } else {
                            meta.pinned.insert(key.clone());
                            true
                        };
                        let mut save_err: Option<std::io::Error> = None;
                        if let Err(e) = save_chat_meta(&meta) {
                            save_err.get_or_insert(e);
                        }
                        for item in &mut self.modals.chat_list.items {
                            if chat_entry_key(item) == key {
                                item.pinned = now_pinned;
                            }
                        }
                        self.modals.chat_list.items.sort_by(|a, b| {
                            b.pinned
                                .cmp(&a.pinned)
                                .then_with(|| b.updated_at.cmp(&a.updated_at))
                        });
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
                        if let Some(ref did) = entry.duo_thread_id {
                            if did == &self.thread.id {
                                self.thread.pinned = now_pinned;
                                self.spawn_save_thread();
                            } else if let Some(mut t) = load_duo_thread(did) {
                                t.pinned = now_pinned;
                                if let Err(e) = save_thread(&t) {
                                    save_err.get_or_insert(e);
                                }
                            }
                        }
                        if let Some(e) = save_err {
                            self.set_notice(format!("Ошибка сохранения: {e}"));
                        } else {
                            self.set_notice(if now_pinned {
                                "Чат закреплён ★"
                            } else {
                                "Чат откреплён"
                            });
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
            KeyCode::Tab if is_press => self.modals.chat_list.toggle_scope(),
            KeyCode::Left => self.modals.chat_list.prev_filter(),
            KeyCode::Right => self.modals.chat_list.next_filter(),
            KeyCode::Up => self.modals.chat_list.move_up(),
            KeyCode::Down => self.modals.chat_list.move_down(),
            KeyCode::Backspace => {
                self.modals.chat_list.query.pop();
                self.modals.chat_list.selected = 0;
            }
            KeyCode::Enter if is_press => {
                if let Some(entry) = self.modals.chat_list.current_selection() {
                    self.user_interacted_before_continue = true;
                    self.open_chat_entry(entry);
                }
                self.modals.chat_list.open = false;
            }
            KeyCode::Char(c)
                if !key.modifiers.contains(KeyModifiers::CONTROL)
                    && !key.modifiers.contains(KeyModifiers::ALT) =>
            {
                self.modals.chat_list.query.push(c);
                self.modals.chat_list.selected = 0;
            }
            _ => {}
        }
    }

    pub(in crate::app) fn open_chat_list(&mut self) {
        self.modals.chat_list.open = true;
        self.modals.chat_list.loading = true;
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
        if let Ok(rt) = tokio::runtime::Handle::try_current() {
            rt.spawn(async move {
                let items = list_all_chats(&agy_bin).await;
                let _ = tx.send(AppEvent::ChatsLoaded(items));
            });
        }
    }
}
