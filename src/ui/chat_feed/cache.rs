use super::tools::{is_tool_group_expanded, tool_group_uses_spinner};
use super::{DotAnchor, FeedCopyBlock, FeedLines};
use crate::types::{ChatMessage, MessageRole};
use crate::ui::cache::{hash_feed_theme, hash_theme_visuals, FastHasher, MarkdownCacheStore};
use crate::ui::markdown::{LineWrapMeta, LinkSpan};
use crate::ui::view::UiView;
use ratatui::text::{Line, Span};
use std::borrow::Cow;
use std::hash::{Hash, Hasher};
use std::sync::Arc;

#[derive(PartialEq, Eq)]
struct FeedLayoutKey {
    thread_id: String,
    content_width: usize,
    feed_theme_hash: u64,
}

struct BlockFingerprint {
    primary_id: String,
    msg_count: usize,
    content_len_sum: usize,
    hash: u64,
}

impl BlockFingerprint {
    fn matches(
        &self,
        primary_id: &str,
        msg_count: usize,
        content_len_sum: usize,
        hash: u64,
    ) -> bool {
        self.hash == hash
            && self.msg_count == msg_count
            && self.content_len_sum == content_len_sum
            && self.primary_id == primary_id
    }
}

struct CachedFeedBlock {
    fingerprint: BlockFingerprint,
    lines: Vec<Line<'static>>,
    line_meta: Vec<LineWrapMeta>,
    links: Vec<LinkSpan>,
    link_id_stride: usize,
    copy_blocks: Vec<FeedCopyBlock>,
    dot_anchor: Option<DotAnchor>,
    tool_group_header: Option<(usize, String)>,
    lower_rows: Option<Vec<String>>,
}

struct CachedSearch {
    feed_revision: u64,
    query_lower: String,
    matches: Vec<usize>,
}

pub(super) struct VisibleFeed<'a> {
    pub(super) lines: Vec<Line<'a>>,
    pub(super) meta: Vec<LineWrapMeta>,
    pub(super) links: Vec<LinkSpan>,
    pub(super) copy_blocks: Vec<FeedCopyBlock>,
    pub(super) dot_anchors: Vec<(usize, &'a DotAnchor)>,
    pub(super) tool_group_headers: Vec<(usize, &'a str)>,
}

/// Per-block chat feed cache with prefix-sum line indexing and lazy search caching.
#[derive(Default)]
pub(in crate::ui) struct FeedRenderCache {
    layout: Option<FeedLayoutKey>,
    blocks: Vec<CachedFeedBlock>,
    block_line_offsets: Vec<usize>,
    block_link_id_bases: Vec<usize>,
    feed_revision: u64,
    cached_search: Option<CachedSearch>,
    last_synced_rev: Option<u64>,
    last_show_tool_details: bool,
    last_show_response_stats: bool,
    last_show_tokens_per_second: bool,
    last_tool_groups_ui_rev: u64,
    last_busy: bool,
    last_spinner_tick: usize,
    spinner_block_indices: Vec<usize>,
    tool_group_line_index: Arc<[(String, usize)]>,
}

impl FeedRenderCache {
    pub(in crate::ui) fn clear(&mut self) {
        self.layout = None;
        self.blocks.clear();
        self.block_line_offsets.clear();
        self.block_link_id_bases.clear();
        self.feed_revision = self.feed_revision.wrapping_add(1);
        self.cached_search = None;
        self.last_synced_rev = None;
        self.spinner_block_indices.clear();
        self.tool_group_line_index = Arc::from([]);
    }

    pub(super) fn total_lines(&self) -> usize {
        *self.block_line_offsets.last().unwrap_or(&0)
    }

    pub(super) fn all_tool_group_lines(&self) -> Arc<[(String, usize)]> {
        Arc::clone(&self.tool_group_line_index)
    }

    pub(super) fn tool_group_abs_line(&self, id: &str) -> Option<usize> {
        self.tool_group_line_index
            .iter()
            .find(|(gid, _)| gid == id)
            .map(|(_, line)| *line)
    }

    #[cfg(test)]
    pub(in crate::ui) fn blocks_len(&self) -> usize {
        self.blocks.len()
    }

    pub(super) fn sync(
        &mut self,
        view: &UiView<'_>,
        content_width: usize,
        md: &mut MarkdownCacheStore,
    ) {
        let feed_theme_hash = hash_feed_theme(view.theme);
        let md_theme_hash = hash_theme_visuals(view.theme);

        let layout_changed = self.layout.as_ref().is_none_or(|k| {
            k.content_width != content_width
                || k.feed_theme_hash != feed_theme_hash
                || k.thread_id != view.thread.id
        });
        let busy = view.busy_label.is_some();
        if !layout_changed
            && view.thread_rev.is_some()
            && view.thread_rev == self.last_synced_rev
            && view.show_tool_details == self.last_show_tool_details
            && view.config.show_response_stats == self.last_show_response_stats
            && view.config.show_tokens_per_second == self.last_show_tokens_per_second
            && view.tool_groups_ui_rev == self.last_tool_groups_ui_rev
            && busy == self.last_busy
            && (self.spinner_block_indices.is_empty()
                || view.spinner_tick == self.last_spinner_tick)
        {
            return;
        }
        let mut any_changed = false;
        if layout_changed {
            self.blocks.clear();
            self.layout = Some(FeedLayoutKey {
                thread_id: view.thread.id.clone(),
                content_width,
                feed_theme_hash,
            });
            self.last_synced_rev = None;
            any_changed = true;
        }

        self.spinner_block_indices.clear();
        let msgs = &view.thread.messages;
        let mut msg_idx = 0usize;
        let mut b_idx = 0usize;

        while msg_idx < msgs.len() {
            let msg = &msgs[msg_idx];
            if matches!(msg.role, MessageRole::Tool(_)) {
                let group_start = msg_idx;
                while msg_idx < msgs.len() && matches!(msgs[msg_idx].role, MessageRole::Tool(_)) {
                    msg_idx += 1;
                }
                let group = &msgs[group_start..msg_idx];
                let is_active_tail_group = busy
                    && msgs[msg_idx..].iter().all(|m| {
                        matches!(m.role, MessageRole::Assistant(_)) && m.content.trim().is_empty()
                    });
                if tool_group_uses_spinner(view.theme.tool_style, busy, is_active_tail_group, group)
                {
                    self.spinner_block_indices.push(b_idx);
                }
                let content_len_sum: usize = group.iter().map(|m| m.content.len()).sum();
                let hash = fingerprint_tool_group(view, busy, is_active_tail_group, group);
                let hit = self.blocks.get(b_idx).is_some_and(|b| {
                    b.fingerprint
                        .matches(&msg.id, group.len(), content_len_sum, hash)
                });
                if !hit {
                    let mut feed = FeedLines::default();
                    feed.tools(view, content_width, group, is_active_tail_group);
                    store_block(
                        &mut self.blocks,
                        b_idx,
                        BlockFingerprint {
                            primary_id: msg.id.clone(),
                            msg_count: group.len(),
                            content_len_sum,
                            hash,
                        },
                        feed,
                    );
                    any_changed = true;
                }
            } else {
                let is_turn_final = match &msg.role {
                    MessageRole::Assistant(agent) => {
                        let mut final_in_turn = true;
                        let mut tools_after = false;
                        for next in &msgs[msg_idx + 1..] {
                            match &next.role {
                                MessageRole::User
                                | MessageRole::OrchStep { .. }
                                | MessageRole::Bash { .. } => break,
                                MessageRole::Assistant(a) if a == agent => {
                                    final_in_turn = false;
                                    break;
                                }
                                MessageRole::Tool(_) => {
                                    tools_after = true;
                                }
                                _ => {}
                            }
                        }
                        final_in_turn
                            && (!tools_after
                                || msg.response_secs.is_some()
                                || msg.tokens_per_sec.is_some())
                    }
                    _ => true,
                };
                let hash = fingerprint_single(view, msg, is_turn_final);
                let hit = self
                    .blocks
                    .get(b_idx)
                    .is_some_and(|b| b.fingerprint.matches(&msg.id, 1, msg.content.len(), hash));
                if !hit {
                    let mut feed = FeedLines::default();
                    match &msg.role {
                        MessageRole::User => feed.user(view, content_width, msg),
                        MessageRole::Assistant(agent) => feed.assistant(
                            view,
                            content_width,
                            msg,
                            agent,
                            (md, md_theme_hash),
                            is_turn_final,
                        ),
                        MessageRole::OrchStep { from, to, phase } => {
                            feed.orch_step(view, content_width, *from, *to, phase)
                        }
                        MessageRole::Bash { command, exit_code } => {
                            feed.bash(view, content_width, msg, command, *exit_code)
                        }
                        MessageRole::System => feed.system(view, content_width, msg),
                        MessageRole::Tool(_) => unreachable!(),
                    }
                    store_block(
                        &mut self.blocks,
                        b_idx,
                        BlockFingerprint {
                            primary_id: msg.id.clone(),
                            msg_count: 1,
                            content_len_sum: msg.content.len(),
                            hash,
                        },
                        feed,
                    );
                    any_changed = true;
                }
                msg_idx += 1;
            }
            b_idx += 1;
        }

        if self.blocks.len() > b_idx {
            self.blocks.truncate(b_idx);
            any_changed = true;
        }

        if any_changed || self.block_line_offsets.is_empty() {
            self.block_line_offsets.clear();
            self.block_line_offsets.reserve(self.blocks.len() + 1);
            self.block_link_id_bases.clear();
            self.block_link_id_bases.reserve(self.blocks.len());
            let mut tg_index: Vec<(String, usize)> = Vec::new();
            let mut line_acc = 0usize;
            let mut link_base = 1usize;
            self.block_line_offsets.push(0);
            for block in &self.blocks {
                if let Some((local_y, ref gid)) = block.tool_group_header {
                    tg_index.push((gid.clone(), line_acc + local_y));
                }
                line_acc += block.lines.len();
                self.block_line_offsets.push(line_acc);
                self.block_link_id_bases.push(link_base);
                link_base += block.link_id_stride;
            }
            self.tool_group_line_index = Arc::from(tg_index);
            self.feed_revision = self.feed_revision.wrapping_add(1);
        }

        self.last_synced_rev = view.thread_rev;
        self.last_show_tool_details = view.show_tool_details;
        self.last_show_response_stats = view.config.show_response_stats;
        self.last_show_tokens_per_second = view.config.show_tokens_per_second;
        self.last_tool_groups_ui_rev = view.tool_groups_ui_rev;
        self.last_busy = busy;
        self.last_spinner_tick = view.spinner_tick;
    }

    pub(super) fn search_matches(&mut self, view: &UiView<'_>) -> Vec<usize> {
        let Some(ref sr) = view.search else {
            return Vec::new();
        };
        let query_lower = sr.query.trim().to_lowercase();
        if query_lower.is_empty() {
            return Vec::new();
        }
        if let Some(ref cached) = self.cached_search {
            if cached.feed_revision == self.feed_revision && cached.query_lower == query_lower {
                return cached.matches.clone();
            }
        }
        let mut matches = Vec::new();
        for (b_idx, block) in self.blocks.iter_mut().enumerate() {
            let base_line = self.block_line_offsets[b_idx];
            let lower_rows = block.lower_rows.get_or_insert_with(|| {
                block
                    .lines
                    .iter()
                    .map(|l| {
                        let mut row = String::new();
                        for sp in &l.spans {
                            row.push_str(sp.content.as_ref());
                        }
                        row.to_lowercase()
                    })
                    .collect()
            });
            for (local_i, row) in lower_rows.iter().enumerate() {
                if row.contains(&query_lower) {
                    matches.push(base_line + local_i);
                }
            }
        }
        self.cached_search = Some(CachedSearch {
            feed_revision: self.feed_revision,
            query_lower,
            matches: matches.clone(),
        });
        matches
    }

    pub(super) fn collect_visible<'a>(
        &'a self,
        top_offset: usize,
        visible_end: usize,
    ) -> VisibleFeed<'a> {
        let cap = visible_end.saturating_sub(top_offset);
        let mut out = VisibleFeed {
            lines: Vec::with_capacity(cap),
            meta: Vec::with_capacity(cap),
            links: Vec::new(),
            copy_blocks: Vec::new(),
            dot_anchors: Vec::new(),
            tool_group_headers: Vec::new(),
        };
        if top_offset >= visible_end || self.blocks.is_empty() {
            return out;
        }
        let first_block = self
            .block_line_offsets
            .partition_point(|&start| start <= top_offset)
            .saturating_sub(1);
        let mut b_idx = first_block;
        while b_idx < self.blocks.len() {
            let block_start = self.block_line_offsets[b_idx];
            if block_start >= visible_end {
                break;
            }
            let block_end = self.block_line_offsets[b_idx + 1];
            let block = &self.blocks[b_idx];
            if block_end > top_offset {
                let slice_start = top_offset.saturating_sub(block_start);
                let slice_end = visible_end.min(block_end).saturating_sub(block_start);
                for line in &block.lines[slice_start..slice_end] {
                    out.lines.push(borrow_line(line));
                }
                out.meta
                    .extend_from_slice(&block.line_meta[slice_start..slice_end]);

                let link_base = self.block_link_id_bases[b_idx];
                for link in &block.links {
                    let abs_line = block_start + link.line_idx;
                    if abs_line >= top_offset && abs_line < visible_end {
                        let mut adjusted = link.clone();
                        adjusted.line_idx = abs_line;
                        adjusted.link_id += link_base;
                        out.links.push(adjusted);
                    }
                }
                for cb in &block.copy_blocks {
                    let abs_start = block_start + cb.start_line;
                    let abs_end = block_start + cb.end_line;
                    if abs_end >= top_offset && abs_start < visible_end {
                        let mut adjusted = cb.clone();
                        adjusted.start_line = abs_start;
                        adjusted.end_line = abs_end;
                        adjusted.btn_line = block_start + cb.btn_line;
                        out.copy_blocks.push(adjusted);
                    }
                }
                if let Some(ref anchor) = block.dot_anchor {
                    let abs_line = block_start + anchor.line_idx;
                    if abs_line >= top_offset && abs_line < visible_end {
                        out.dot_anchors.push((abs_line, anchor));
                    }
                }
                if let Some((local_y, ref gid)) = block.tool_group_header {
                    let abs_line = block_start + local_y;
                    if abs_line >= top_offset && abs_line < visible_end {
                        out.tool_group_headers.push((abs_line, gid.as_str()));
                    }
                }
            }
            b_idx += 1;
        }
        out
    }
}

fn borrow_line<'a>(line: &'a Line<'static>) -> Line<'a> {
    let spans: Vec<Span<'a>> = line
        .spans
        .iter()
        .map(|s| Span::styled(Cow::Borrowed(s.content.as_ref()), s.style))
        .collect();
    let mut borrowed = Line::from(spans).style(line.style);
    if let Some(align) = line.alignment {
        borrowed = borrowed.alignment(align);
    }
    borrowed
}

fn store_block(
    blocks: &mut Vec<CachedFeedBlock>,
    b_idx: usize,
    fingerprint: BlockFingerprint,
    feed: FeedLines,
) {
    let block = CachedFeedBlock {
        fingerprint,
        lines: feed.lines,
        line_meta: feed.line_meta,
        links: feed.all_links,
        link_id_stride: feed.next_link_id_base,
        copy_blocks: feed.all_copy_blocks,
        dot_anchor: feed.dot_anchors.into_iter().next(),
        tool_group_header: feed.tool_group_header,
        lower_rows: None,
    };
    if b_idx < blocks.len() {
        blocks[b_idx] = block;
    } else {
        blocks.push(block);
    }
}

fn fingerprint_single(view: &UiView<'_>, msg: &ChatMessage, is_turn_final: bool) -> u64 {
    let mut h = FastHasher::default();
    msg.id.hash(&mut h);
    match &msg.role {
        MessageRole::User => {
            0u8.hash(&mut h);
            msg.content.hash(&mut h);
            msg.images.hash(&mut h);
        }
        MessageRole::Assistant(agent) => {
            1u8.hash(&mut h);
            agent.hash(&mut h);
            msg.content.hash(&mut h);
            msg.model.hash(&mut h);
            msg.timestamp.timestamp().hash(&mut h);
            msg.response_secs.map(f32::to_bits).hash(&mut h);
            msg.tokens_per_sec.map(f32::to_bits).hash(&mut h);
            view.config.show_response_stats.hash(&mut h);
            view.config.show_tokens_per_second.hash(&mut h);
            is_turn_final.hash(&mut h);
        }
        MessageRole::OrchStep { from, to, phase } => {
            2u8.hash(&mut h);
            from.hash(&mut h);
            to.hash(&mut h);
            phase.hash(&mut h);
        }
        MessageRole::Bash { command, exit_code } => {
            3u8.hash(&mut h);
            command.hash(&mut h);
            exit_code.hash(&mut h);
            msg.content.hash(&mut h);
            msg.response_secs.map(f32::to_bits).hash(&mut h);
        }
        MessageRole::System => {
            4u8.hash(&mut h);
            msg.content.hash(&mut h);
        }
        MessageRole::Tool(_) => unreachable!(),
    }
    h.finish()
}

fn fingerprint_tool_group(
    view: &UiView<'_>,
    busy: bool,
    is_active_tail_group: bool,
    group: &[ChatMessage],
) -> u64 {
    let mut h = FastHasher::default();
    5u8.hash(&mut h);
    let group_id = group.first().map(|m| m.id.as_str()).unwrap_or("");
    is_tool_group_expanded(view, group_id).hash(&mut h);
    (view.focused_tool_group == Some(group_id)).hash(&mut h);
    busy.hash(&mut h);
    is_active_tail_group.hash(&mut h);
    if tool_group_uses_spinner(view.theme.tool_style, busy, is_active_tail_group, group) {
        view.spinner_tick.hash(&mut h);
    }
    group.len().hash(&mut h);
    for msg in group {
        msg.id.hash(&mut h);
        if let MessageRole::Tool(agent) = msg.role {
            agent.hash(&mut h);
        }
        msg.content.hash(&mut h);
        msg.tool_status.hash(&mut h);
        msg.tool_category.hash(&mut h);
        msg.tool_target.hash(&mut h);
        msg.tool_diff.hash(&mut h);
        msg.tool_name.hash(&mut h);
        msg.tool_command.hash(&mut h);
        msg.tool_files.hash(&mut h);
        msg.tool_output.hash(&mut h);
        msg.tool_error.hash(&mut h);
    }
    h.finish()
}
