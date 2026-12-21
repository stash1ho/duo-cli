use crate::ui::markdown::types::{InlineSeg, LinkSpan, RowWrapJoin};
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use unicode_width::UnicodeWidthChar;
use unicode_width::UnicodeWidthStr;

#[derive(Clone)]
struct WordPart {
    text: String,
    style: Style,
    link: Option<(String, usize)>,
}

#[derive(Clone)]
enum WrapToken {
    Word(Vec<WordPart>, usize),
    Spaces(String, Style, usize),
}

fn push_styled_piece(dest: &mut Vec<Span<'static>>, text: &str, style: Style) {
    if text.is_empty() {
        return;
    }
    if let Some(last) = dest.last_mut() {
        if last.style == style {
            last.content.to_mut().push_str(text);
            return;
        }
    }
    dest.push(Span::styled(text.to_string(), style));
}

fn record_link_hitbox(
    links_out: &mut Vec<LinkSpan>,
    link: Option<&(String, usize)>,
    line_idx: usize,
    start_col: usize,
    end_col: usize,
) {
    let Some((u, link_id)) = link else {
        return;
    };
    if end_col <= start_col {
        return;
    }
    if let Some(last) = links_out.last_mut() {
        if last.line_idx == line_idx && last.end_col == start_col && last.link_id == *link_id {
            last.end_col = end_col;
            return;
        }
    }
    links_out.push(LinkSpan {
        line_idx,
        start_col,
        end_col,
        url: u.clone(),
        link_id: *link_id,
    });
}

fn tokenize_segments_for_wrap(segs: Vec<InlineSeg>) -> Vec<WrapToken> {
    let mut tokens: Vec<WrapToken> = Vec::new();
    let mut word_parts: Vec<WordPart> = Vec::new();
    let mut word_w = 0usize;

    let flush_word = |parts: &mut Vec<WordPart>, w: &mut usize, out: &mut Vec<WrapToken>| {
        if !parts.is_empty() {
            out.push(WrapToken::Word(std::mem::take(parts), *w));
            *w = 0;
        }
    };

    for seg in segs {
        let style = seg.style;
        let link = seg.link;
        let mut space_buf = String::new();
        let mut space_w = 0usize;
        let mut text_buf = String::new();
        let mut text_w = 0usize;

        for ch in seg.text.chars() {
            let cw = ch.width().unwrap_or(1);
            if ch.is_whitespace() {
                if !text_buf.is_empty() {
                    word_parts.push(WordPart {
                        text: std::mem::take(&mut text_buf),
                        style,
                        link: link.clone(),
                    });
                    word_w += std::mem::take(&mut text_w);
                }
                flush_word(&mut word_parts, &mut word_w, &mut tokens);
                space_buf.push(ch);
                space_w += cw;
            } else {
                if !space_buf.is_empty() {
                    tokens.push(WrapToken::Spaces(
                        std::mem::take(&mut space_buf),
                        style,
                        std::mem::take(&mut space_w),
                    ));
                }
                text_buf.push(ch);
                text_w += cw;
            }
        }

        if !space_buf.is_empty() {
            tokens.push(WrapToken::Spaces(space_buf, style, space_w));
        }
        if !text_buf.is_empty() {
            word_parts.push(WordPart {
                text: text_buf,
                style,
                link,
            });
            word_w += text_w;
        }
    }

    flush_word(&mut word_parts, &mut word_w, &mut tokens);
    tokens
}

pub fn wrap_plain(text: &str, max_width: usize) -> Vec<String> {
    wrap_plain_with_joins(text, max_width)
        .into_iter()
        .map(|(s, _)| s)
        .collect()
}

pub fn wrap_plain_with_joins(text: &str, max_width: usize) -> Vec<(String, RowWrapJoin)> {
    let w = max_width.max(4);
    if text.is_empty() {
        return vec![(String::new(), RowWrapJoin::Newline)];
    }
    let trimmed_end = text.trim_end();
    if !trimmed_end.is_empty()
        && trimmed_end.len() <= w
        && trimmed_end.bytes().all(|b| (0x20..0x7f).contains(&b))
    {
        return vec![(trimmed_end.to_string(), RowWrapJoin::Newline)];
    }
    let mut lines = Vec::new();
    let mut links = Vec::new();
    let mut joins = Vec::new();
    wrap_segments_into_lines(
        vec![InlineSeg {
            text: text.to_string(),
            style: Style::default(),
            link: None,
        }],
        w,
        0,
        0,
        &mut lines,
        &mut links,
        &mut joins,
    );
    if lines.is_empty() {
        vec![(String::new(), RowWrapJoin::Newline)]
    } else {
        lines
            .into_iter()
            .zip(joins)
            .map(|(l, j)| {
                (
                    l.spans
                        .into_iter()
                        .map(|s| s.content.into_owned())
                        .collect(),
                    j,
                )
            })
            .collect()
    }
}

pub(super) fn wrap_segments_into_lines(
    segs: Vec<InlineSeg>,
    max_width: usize,
    base_line_idx: usize,
    col_offset: usize,
    out: &mut Vec<Line<'static>>,
    links_out: &mut Vec<LinkSpan>,
    joins_out: &mut Vec<RowWrapJoin>,
) {
    let w = max_width.max(2);
    let initial_len = out.len();
    let tokens = tokenize_segments_for_wrap(segs);
    if tokens.is_empty() {
        out.push(Line::from(""));
        joins_out.push(RowWrapJoin::Newline);
        return;
    }

    let mut current_spans: Vec<Span<'static>> = Vec::new();
    let mut current_w = 0usize;
    let mut pending_spaces: Vec<(String, Style, usize)> = Vec::new();
    let mut at_line_start = true;
    let mut next_join = RowWrapJoin::Newline;

    let emit_word = |parts: Vec<WordPart>,
                     cur_spans: &mut Vec<Span<'static>>,
                     cur_w: &mut usize,
                     cur_line_idx: usize,
                     links: &mut Vec<LinkSpan>| {
        for part in parts {
            let pw = part.text.width();
            let start = col_offset + *cur_w;
            push_styled_piece(cur_spans, &part.text, part.style);
            *cur_w += pw;
            record_link_hitbox(
                links,
                part.link.as_ref(),
                cur_line_idx,
                start,
                col_offset + *cur_w,
            );
        }
    };

    for token in tokens {
        match token {
            WrapToken::Spaces(s, style, sw) => {
                if at_line_start && current_w == 0 && pending_spaces.is_empty() {
                    let fit = sw.min(w.saturating_sub(1));
                    if fit > 0 {
                        let clipped: String = s.chars().take(fit).collect();
                        let cw = clipped.width();
                        push_styled_piece(&mut current_spans, &clipped, style);
                        current_w += cw;
                    }
                } else {
                    pending_spaces.push((s, style, sw));
                }
                at_line_start = false;
            }
            WrapToken::Word(parts, word_w) => {
                at_line_start = false;
                let pend_w: usize = pending_spaces.iter().map(|(_, _, sw)| *sw).sum();

                if current_w > 0 && current_w + pend_w + word_w <= w {
                    for (s, st, sw) in pending_spaces.drain(..) {
                        push_styled_piece(&mut current_spans, &s, st);
                        current_w += sw;
                    }
                    let line_idx = base_line_idx + out.len();
                    emit_word(
                        parts,
                        &mut current_spans,
                        &mut current_w,
                        line_idx,
                        links_out,
                    );
                } else if current_w == 0 && word_w <= w {
                    pending_spaces.clear();
                    let line_idx = base_line_idx + out.len();
                    emit_word(
                        parts,
                        &mut current_spans,
                        &mut current_w,
                        line_idx,
                        links_out,
                    );
                } else if word_w <= w {
                    pending_spaces.clear();
                    out.push(Line::from(std::mem::take(&mut current_spans)));
                    joins_out.push(next_join);
                    next_join = RowWrapJoin::SoftSpace;
                    current_w = 0;
                    let line_idx = base_line_idx + out.len();
                    emit_word(
                        parts,
                        &mut current_spans,
                        &mut current_w,
                        line_idx,
                        links_out,
                    );
                } else {
                    if current_w > 0 && current_w + pend_w < w {
                        for (s, st, sw) in pending_spaces.drain(..) {
                            push_styled_piece(&mut current_spans, &s, st);
                            current_w += sw;
                        }
                    } else if current_w > 0 {
                        pending_spaces.clear();
                        out.push(Line::from(std::mem::take(&mut current_spans)));
                        joins_out.push(next_join);
                        next_join = RowWrapJoin::SoftSpace;
                        current_w = 0;
                    } else {
                        pending_spaces.clear();
                    }

                    for part in parts {
                        let mut seg = String::new();
                        let mut seg_w = 0usize;
                        for ch in part.text.chars() {
                            let cw = ch.width().unwrap_or(1);
                            if current_w + cw > w && current_w > 0 {
                                let line_idx = base_line_idx + out.len();
                                let start = col_offset + current_w - seg_w;
                                push_styled_piece(
                                    &mut current_spans,
                                    &std::mem::take(&mut seg),
                                    part.style,
                                );
                                record_link_hitbox(
                                    links_out,
                                    part.link.as_ref(),
                                    line_idx,
                                    start,
                                    col_offset + current_w,
                                );
                                seg_w = 0;
                                out.push(Line::from(std::mem::take(&mut current_spans)));
                                joins_out.push(next_join);
                                next_join = RowWrapJoin::SoftDirect;
                                current_w = 0;
                            }
                            seg.push(ch);
                            seg_w += cw;
                            current_w += cw;
                        }
                        if !seg.is_empty() {
                            let line_idx = base_line_idx + out.len();
                            let start = col_offset + current_w - seg_w;
                            push_styled_piece(&mut current_spans, &seg, part.style);
                            record_link_hitbox(
                                links_out,
                                part.link.as_ref(),
                                line_idx,
                                start,
                                col_offset + current_w,
                            );
                        }
                    }
                }
            }
        }
    }

    if !current_spans.is_empty() {
        out.push(Line::from(current_spans));
        joins_out.push(next_join);
    } else if out.len() == initial_len {
        out.push(Line::from(""));
        joins_out.push(RowWrapJoin::Newline);
    }
}
