use crate::app::state::{App, AppEvent};
use crate::platform::{
    read_clipboard_image, read_clipboard_image_async, read_clipboard_text,
    read_clipboard_text_async, write_clipboard_text,
};
use crate::types::MessageRole;
use std::fs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

impl App {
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
        let Ok(handle) = tokio::runtime::Handle::try_current() else {
            let img = read_clipboard_image();
            let text = if img.is_none() {
                read_clipboard_text()
            } else {
                None
            };
            self.apply_clipboard_paste(img, text);
            return;
        };
        self.set_notice("Читаю буфер...");
        let tx = self.tx.clone();
        let task = handle.spawn(async move {
            let (image, text) = if let Some(img) = read_clipboard_image_async().await {
                (Some(img), None)
            } else {
                (None, read_clipboard_text_async().await)
            };
            let _ = tx.send(AppEvent::ClipboardPasted { image, text });
        });
        self.track_bg_task(task);
    }

    pub(in crate::app) fn apply_clipboard_paste(
        &mut self,
        image: Option<Vec<u8>>,
        text: Option<String>,
    ) {
        if let Some(png_bytes) = image {
            let dir = dirs::data_local_dir()
                .unwrap_or_else(|| PathBuf::from("/tmp"))
                .join("duo/attachments");
            if let Err(e) = fs::create_dir_all(&dir) {
                self.set_notice(format!("Ошибка папки вложений: {e}"));
                return;
            }
            let ts = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_millis())
                .unwrap_or(0);
            let filename = format!("img_{ts}.png");
            let full_path = dir.join(&filename);
            if let Err(e) = fs::write(&full_path, png_bytes) {
                self.set_notice(format!("Не удалось сохранить фото: {e}"));
                return;
            }
            let path_str = full_path.to_string_lossy().to_string();
            if !self.input.pending_images.contains(&path_str) {
                self.input.pending_images.push(path_str);
            }
            self.set_notice(format!("Прикреплено фото: {filename}"));
            return;
        }

        if let Some(text) = text {
            self.insert_str(&text);
            self.set_notice("Текст вставлен из буфера");
            return;
        }

        self.set_notice("Буфер пуст или нужен wl-paste / xclip");
    }
}
