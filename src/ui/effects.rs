use crate::theme::Theme;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::Span;

pub(super) fn shimmer_peak_color(t: &Theme) -> Color {
    match t.c(&t.accent) {
        Color::Rgb(r, g, b) => Color::Rgb(
            r.saturating_add((255 - r) / 2),
            g.saturating_add((255 - g) / 2),
            b.saturating_add((255 - b) / 2),
        ),
        other => other,
    }
}

fn lerp_rgb(a: Color, b: Color, t: f32) -> Color {
    match (a, b) {
        (Color::Rgb(r0, g0, b0), Color::Rgb(r1, g1, b1)) => {
            let mix = |x: u8, y: u8| -> u8 {
                (x as f32 + (y as f32 - x as f32) * t)
                    .round()
                    .clamp(0.0, 255.0) as u8
            };
            Color::Rgb(mix(r0, r1), mix(g0, g1), mix(b0, b1))
        }
        _ => {
            if t >= 0.5 {
                b
            } else {
                a
            }
        }
    }
}

pub fn shimmer_spans(
    text: &str,
    tick: usize,
    base: Color,
    peak: Color,
    bg: Option<Color>,
    bold: bool,
) -> Vec<Span<'static>> {
    let chars: Vec<char> = text.chars().collect();
    if chars.is_empty() {
        return Vec::new();
    }
    let radius = 5.0_f32;
    let span = chars.len() as f32 + 12.0;
    let center = ((tick as f32 * 0.85) % span) - 6.0;
    let mut spans: Vec<Span<'static>> = Vec::new();
    let mut cur_fg: Option<Color> = None;
    let mut buf = String::new();

    for (i, ch) in chars.into_iter().enumerate() {
        let dist = (i as f32 - center).abs();
        let w = if dist < radius {
            let x = 1.0 - dist / radius;
            x * x * (3.0 - 2.0 * x)
        } else {
            0.0
        };
        let fg = lerp_rgb(base, peak, w);
        if cur_fg == Some(fg) {
            buf.push(ch);
        } else {
            if let Some(prev_fg) = cur_fg {
                let mut st = Style::default().fg(prev_fg);
                if let Some(bgc) = bg {
                    st = st.bg(bgc);
                }
                if bold {
                    st = st.add_modifier(Modifier::BOLD);
                }
                spans.push(Span::styled(std::mem::take(&mut buf), st));
            }
            cur_fg = Some(fg);
            buf.push(ch);
        }
    }
    if let Some(prev_fg) = cur_fg {
        let mut st = Style::default().fg(prev_fg);
        if let Some(bgc) = bg {
            st = st.bg(bgc);
        }
        if bold {
            st = st.add_modifier(Modifier::BOLD);
        }
        spans.push(Span::styled(buf, st));
    }
    spans
}
