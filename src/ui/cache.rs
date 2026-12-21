use crate::theme::Theme;
use crate::ui::chat_feed::FeedRenderCache;
use crate::ui::markdown::{render_markdown_rich, RenderedMarkdown};
use std::collections::HashMap;
use std::hash::{Hash, Hasher};

const MAX_ENTRIES: usize = 512;
const EVICT_BATCH: usize = 64;
const FX_SEED: u64 = 0x517cc1b727220a95;

/// Lightweight non-cryptographic 64-bit hasher for per-frame cache keys.
#[derive(Default)]
pub(in crate::ui) struct FastHasher {
    state: u64,
}

impl FastHasher {
    #[inline]
    fn add_word(&mut self, word: u64) {
        self.state = (self.state.rotate_left(5) ^ word).wrapping_mul(FX_SEED);
    }

    #[inline]
    pub(in crate::ui) fn finish_mixed(&self) -> u64 {
        let mut x = self.state;
        x ^= x >> 30;
        x = x.wrapping_mul(0xbf58476d1ce4e5b9);
        x ^= x >> 27;
        x = x.wrapping_mul(0x94d049bb133111eb);
        x ^= x >> 31;
        x
    }
}

impl Hasher for FastHasher {
    #[inline]
    fn finish(&self) -> u64 {
        self.finish_mixed()
    }

    #[inline]
    fn write(&mut self, bytes: &[u8]) {
        let (chunks, rem) = bytes.as_chunks::<8>();
        for chunk in chunks {
            self.add_word(u64::from_ne_bytes(*chunk));
        }
        if !rem.is_empty() {
            let mut tail = [0u8; 8];
            tail[..rem.len()].copy_from_slice(rem);
            self.add_word(u64::from_ne_bytes(tail));
        }
        self.add_word(bytes.len() as u64);
    }
}

pub(in crate::ui) fn fast_hash_str(s: &str) -> u64 {
    let mut h = FastHasher::default();
    h.write(s.as_bytes());
    h.finish()
}

pub(in crate::ui) fn hash_theme_visuals(t: &Theme) -> u64 {
    let mut h = FastHasher::default();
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

pub(in crate::ui) fn hash_feed_theme(t: &Theme) -> u64 {
    let mut h = FastHasher::default();
    t.preset.hash(&mut h);
    t.rounded_borders.hash(&mut h);
    t.bg.hash(&mut h);
    t.surface.hash(&mut h);
    t.text.hash(&mut h);
    t.muted.hash(&mut h);
    t.accent.hash(&mut h);
    t.hover_bg.hash(&mut h);
    t.selection_bg.hash(&mut h);
    t.gemini_color.hash(&mut h);
    t.gpt_color.hash(&mut h);
    t.orch_color.hash(&mut h);
    t.user_color.hash(&mut h);
    t.tool_color.hash(&mut h);
    t.code_bg.hash(&mut h);
    t.code_fg.hash(&mut h);
    t.code_border.hash(&mut h);
    t.ok_color.hash(&mut h);
    t.warn_color.hash(&mut h);
    t.err_color.hash(&mut h);
    t.orch_icon.hash(&mut h);
    t.user_msg_style.hash(&mut h);
    t.inline_code_style.hash(&mut h);
    t.code_block_style.hash(&mut h);
    t.table_style.hash(&mut h);
    t.tool_style.hash(&mut h);
    h.finish()
}

struct CachedMarkdownEntry {
    content_len: usize,
    content_hash: u64,
    width: usize,
    theme_hash: u64,
    last_used: u64,
    rendered: RenderedMarkdown,
}

#[derive(Default)]
pub(in crate::ui) struct MarkdownCacheStore {
    entries: HashMap<String, CachedMarkdownEntry>,
    use_counter: u64,
}

impl MarkdownCacheStore {
    pub(in crate::ui) fn clear(&mut self) {
        self.entries.clear();
        self.use_counter = 0;
    }

    fn next_tick(&mut self) -> u64 {
        self.use_counter = self.use_counter.wrapping_add(1);
        self.use_counter
    }

    fn evict_oldest(&mut self) {
        if self.entries.len() < MAX_ENTRIES {
            return;
        }
        let target_drop = EVICT_BATCH.min(self.entries.len());
        let mut ticks: Vec<u64> = self.entries.values().map(|e| e.last_used).collect();
        let pivot_idx = target_drop.saturating_sub(1);
        ticks.select_nth_unstable(pivot_idx);
        let cutoff = ticks[pivot_idx];
        self.entries.retain(|_, v| v.last_used > cutoff);
        if self.entries.len() >= MAX_ENTRIES {
            let mut by_age: Vec<(u64, String)> = self
                .entries
                .iter()
                .map(|(k, v)| (v.last_used, k.clone()))
                .collect();
            by_age.sort_unstable_by_key(|(tick, _)| *tick);
            let remove_count = self.entries.len().saturating_sub(MAX_ENTRIES - target_drop);
            for (_, key) in by_age.into_iter().take(remove_count) {
                self.entries.remove(&key);
            }
        }
    }

    pub(in crate::ui) fn get_or_render_with_theme_hash(
        &mut self,
        msg_id: &str,
        content: &str,
        width: usize,
        theme: &Theme,
        theme_hash: u64,
    ) -> &RenderedMarkdown {
        let content_hash = fast_hash_str(content);
        let tick = self.next_tick();
        let hit = self.entries.get_mut(msg_id).is_some_and(|entry| {
            let matched = entry.content_len == content.len()
                && entry.content_hash == content_hash
                && entry.width == width
                && entry.theme_hash == theme_hash;
            if matched {
                entry.last_used = tick;
            }
            matched
        });
        if !hit {
            let rendered = render_markdown_rich(content, width, theme);
            if let Some(entry) = self.entries.get_mut(msg_id) {
                *entry = CachedMarkdownEntry {
                    content_len: content.len(),
                    content_hash,
                    width,
                    theme_hash,
                    last_used: tick,
                    rendered,
                };
            } else {
                if self.entries.len() >= MAX_ENTRIES {
                    self.evict_oldest();
                }
                self.entries.insert(
                    msg_id.to_string(),
                    CachedMarkdownEntry {
                        content_len: content.len(),
                        content_hash,
                        width,
                        theme_hash,
                        last_used: tick,
                        rendered,
                    },
                );
            }
        }
        &self.entries[msg_id].rendered
    }
}

/// Per-message Markdown render cache and cached chat-feed layout keyed by message ID.
#[derive(Default)]
pub struct MarkdownRenderCache {
    pub(in crate::ui) md: MarkdownCacheStore,
    pub(in crate::ui) feed: FeedRenderCache,
}

impl MarkdownRenderCache {
    pub fn clear(&mut self) {
        self.md.clear();
        self.feed.clear();
    }

    #[cfg(test)]
    pub fn get_or_render(
        &mut self,
        msg_id: &str,
        content: &str,
        width: usize,
        theme: &Theme,
    ) -> &RenderedMarkdown {
        let theme_hash = hash_theme_visuals(theme);
        self.md
            .get_or_render_with_theme_hash(msg_id, content, width, theme, theme_hash)
    }

    #[cfg(test)]
    pub(crate) fn md_len(&self) -> usize {
        self.md.entries.len()
    }

    #[cfg(test)]
    pub(crate) fn feed_blocks_len(&self) -> usize {
        self.feed.blocks_len()
    }

    #[cfg(test)]
    pub(crate) fn md_contains(&self, msg_id: &str) -> bool {
        self.md.entries.contains_key(msg_id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn streaming_updates_replace_same_msg_id_without_flushing_cache() {
        let theme = Theme::default();
        let mut cache = MarkdownRenderCache::default();
        for i in 0..50usize {
            let id = format!("prior-{i}");
            let body = format!("### Title {i}\n\nParagraph **bold** {i}");
            let _ = cache.get_or_render(&id, &body, 80, &theme);
        }
        assert_eq!(cache.md_len(), 50);

        let mut streaming = String::from("Start ");
        for i in 0..600usize {
            streaming.push_str(&format!("tok{i} "));
            let _ = cache.get_or_render("stream-msg", &streaming, 80, &theme);
        }

        assert_eq!(cache.md_len(), 51);
        assert!(cache.md_contains("stream-msg"));
        for i in 0..50usize {
            assert!(
                cache.md_contains(&format!("prior-{i}")),
                "prior-{i} must stay cached across streaming deltas"
            );
        }
    }

    #[test]
    fn lru_eviction_preserves_hot_entries_without_full_clear() {
        let theme = Theme::default();
        let mut cache = MarkdownRenderCache::default();
        let _ = cache.get_or_render("hot-0", "pinned hot message", 80, &theme);
        for i in 1..600usize {
            let _ = cache.get_or_render("hot-0", "pinned hot message", 80, &theme);
            let id = format!("msg-{i}");
            let body = format!("body {i}");
            let _ = cache.get_or_render(&id, &body, 80, &theme);
        }

        assert!(cache.md_len() <= MAX_ENTRIES);
        assert!(cache.md_len() > 400);
        assert!(cache.md_contains("hot-0"));
        assert!(cache.md_contains("msg-599"));
        assert!(!cache.md_contains("msg-1"));
    }
}
