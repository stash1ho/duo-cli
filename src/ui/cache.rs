use crate::theme::Theme;
use crate::ui::markdown::{render_markdown_rich, RenderedMarkdown};
use std::collections::hash_map::DefaultHasher;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct MarkdownCacheKey {
    msg_id: String,
    content_len: usize,
    content_hash: u64,
    width: usize,
    theme_hash: u64,
}

/// Per-message Markdown render cache keyed by message ID, content hash, width, and theme colors.
#[derive(Default)]
pub struct MarkdownRenderCache {
    entries: HashMap<MarkdownCacheKey, RenderedMarkdown>,
}

impl MarkdownRenderCache {
    pub fn clear(&mut self) {
        self.entries.clear();
    }

    pub fn get_or_render(
        &mut self,
        msg_id: &str,
        content: &str,
        width: usize,
        theme: &Theme,
    ) -> &RenderedMarkdown {
        let content_hash = hash_str(content);
        let theme_hash = hash_theme_visuals(theme);
        let key = MarkdownCacheKey {
            msg_id: msg_id.to_string(),
            content_len: content.len(),
            content_hash,
            width,
            theme_hash,
        };
        if !self.entries.contains_key(&key) {
            if self.entries.len() > 512 {
                self.entries.clear();
            }
            let rendered = render_markdown_rich(content, width, theme);
            self.entries.insert(key.clone(), rendered);
        }
        &self.entries[&key]
    }
}

fn hash_str(s: &str) -> u64 {
    let mut h = DefaultHasher::new();
    s.hash(&mut h);
    h.finish()
}

fn hash_theme_visuals(t: &Theme) -> u64 {
    let mut h = DefaultHasher::new();
    t.preset.hash(&mut h);
    t.text.hash(&mut h);
    t.muted.hash(&mut h);
    t.accent.hash(&mut h);
    t.hover_bg.hash(&mut h);
    t.selection_bg.hash(&mut h);
    t.code_bg.hash(&mut h);
    t.code_fg.hash(&mut h);
    t.code_border.hash(&mut h);
    t.ok_color.hash(&mut h);
    t.warn_color.hash(&mut h);
    t.err_color.hash(&mut h);
    t.orch_color.hash(&mut h);
    t.rounded_borders.hash(&mut h);
    t.inline_code_style.hash(&mut h);
    t.code_block_style.hash(&mut h);
    t.table_style.hash(&mut h);
    h.finish()
}
