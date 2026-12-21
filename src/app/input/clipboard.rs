use crate::app::state::{App, AppEvent, ClipboardPasteContext};
use crate::platform::{
    read_clipboard_async, read_clipboard_sync, write_clipboard_text, write_private_file_new,
    ClipboardReadResult,
};
use crate::store::is_managed_attachment;
use crate::types::MessageRole;
use std::collections::HashSet;
use std::fs;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

fn format_byte_limit(bytes: usize) -> String {
    const MIB: usize = 1024 * 1024;
    const KIB: usize = 1024;
    if bytes >= MIB && bytes.is_multiple_of(MIB) {
        format!("{} МБ", bytes / MIB)
    } else if bytes >= KIB && bytes.is_multiple_of(KIB) {
        format!("{} КБ", bytes / KIB)
    } else {
        format!("{bytes} Б")
    }
}

impl App {
    pub(in crate::app) fn invalidate_pending_paste(&mut self) {
        self.input.input_epoch = self.input.input_epoch.wrapping_add(1);
        self.input.paste_req_id = self.input.paste_req_id.wrapping_add(1);
    }

    fn referenced_in_memory_attachments(&self) -> HashSet<String> {
        let mut refs = HashSet::new();
        for msg in &self.thread.messages {
            for img in &msg.images {
                refs.insert(img.clone());
            }
        }
        for q in &self.agent.queued_prompts {
            for img in &q.images {
                refs.insert(img.clone());
            }
        }
        refs
    }

    pub(in crate::app) fn cleanup_unsent_draft_attachments(&mut self) {
        self.invalidate_pending_paste();
        if self.input.draft_attachments.is_empty() {
            return;
        }
        let refs = self.referenced_in_memory_attachments();
        let attachments_dir = self.history.paths().attachments_dir.clone();
        let drafts: Vec<String> = self.input.draft_attachments.drain().collect();
        for path_str in drafts {
            if refs.contains(&path_str) {
                continue;
            }
            if is_managed_attachment(&attachments_dir, &path_str) {
                match fs::remove_file(Path::new(&path_str)) {
                    Ok(()) => {}
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                    Err(_) => {}
                }
            }
        }
    }

    pub(in crate::app) fn clear_pending_images(&mut self) {
        self.cleanup_unsent_draft_attachments();
        self.input.pending_images.clear();
    }

    pub(in crate::app) fn copy_text_to_clipboard(&mut self, text: String, notice: &str) {
        if let Ok(rt) = tokio::runtime::Handle::try_current() {
            let handle = rt.spawn(async move {
                write_clipboard_text(&text).await;
            });
            self.track_bg_task(handle);
        }
        self.set_notice(notice);
    }

    pub(in crate::app) fn copy_last_reply_to_clipboard(&mut self) {
        let Some(text) = self
            .thread
            .messages
            .iter()
            .rev()
            .find(|m| matches!(m.role, MessageRole::Assistant(_)) && !m.content.trim().is_empty())
            .map(|m| m.content.clone())
        else {
            self.set_notice("Нет ответа для копирования");
            return;
        };

        self.copy_text_to_clipboard(text, "Ответ скопирован");
    }

    pub(in crate::app) fn paste_from_clipboard(&mut self) {
        self.input.paste_req_id = self.input.paste_req_id.wrapping_add(1);
        let ctx = ClipboardPasteContext {
            req_id: self.input.paste_req_id,
            thread_id: self.thread.id.clone(),
            input_epoch: self.input.input_epoch,
        };
        let Ok(handle) = tokio::runtime::Handle::try_current() else {
            let payload = read_clipboard_sync();
            self.handle_clipboard_pasted(ctx, payload);
            return;
        };
        self.set_notice("Читаю буфер...");
        let tx = self.tx.clone();
        let task = handle.spawn(async move {
            let payload = read_clipboard_async().await;
            let _ = tx.send(AppEvent::ClipboardPasted { ctx, payload });
        });
        self.track_bg_task(task);
    }

    pub(in crate::app) fn handle_clipboard_pasted(
        &mut self,
        ctx: ClipboardPasteContext,
        payload: ClipboardReadResult,
    ) {
        if self.should_quit
            || ctx.req_id != self.input.paste_req_id
            || ctx.thread_id != self.thread.id
            || ctx.input_epoch != self.input.input_epoch
            || self.modals.any_interactive_open()
        {
            return;
        }

        match payload {
            ClipboardReadResult::Image(png_bytes) => {
                let dir = self.history.paths().attachments_dir.clone();
                let ts = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map(|d| d.as_millis())
                    .unwrap_or(0);
                let filename = format!("img_{ts}_{}.png", uuid::Uuid::new_v4());
                let full_path = dir.join(&filename);
                if let Err(e) = write_private_file_new(&full_path, &png_bytes) {
                    self.set_notice(format!("Не удалось сохранить фото: {e}"));
                    return;
                }
                let path_str = full_path.to_string_lossy().to_string();
                if !self.input.pending_images.contains(&path_str) {
                    self.input.pending_images.push(path_str.clone());
                }
                self.input.draft_attachments.insert(path_str);
                self.set_notice(format!("Прикреплено фото: {filename}"));
            }
            ClipboardReadResult::ImageTooLarge { limit_bytes } => {
                self.set_notice(format!(
                    "Изображение в буфере превышает лимит ({})",
                    format_byte_limit(limit_bytes)
                ));
            }
            ClipboardReadResult::Text(text) => {
                self.insert_str(&text);
                self.set_notice("Текст вставлен из буфера");
            }
            ClipboardReadResult::TextTruncated { text, limit_bytes } => {
                self.insert_str(&text);
                self.set_notice(format!(
                    "Текст из буфера обрезан по лимиту {} (вставлена только часть)",
                    format_byte_limit(limit_bytes)
                ));
            }
            ClipboardReadResult::Empty => {
                self.set_notice("Буфер пуст или нужен wl-paste / xclip");
            }
        }
    }
}
