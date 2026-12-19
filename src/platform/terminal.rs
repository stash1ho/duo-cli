use crate::store::percent_decode;
use crate::ui::Osc8Run;
use crossterm::event::{
    DisableBracketedPaste, DisableMouseCapture, EnableBracketedPaste, EnableMouseCapture,
};
use crossterm::execute;
use crossterm::terminal::{
    disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen,
};
use ratatui::backend::CrosstermBackend;
use ratatui::style::{Color, Modifier, Style};
use ratatui::Terminal;
use std::io;
use std::path::Path;
use std::process::Stdio;

/// Normalize an OSC 8 URI: strip ASCII control characters and remove `#L...` fragments
/// on local `file://` URLs when the fragment-stripped path exists on disk.
fn osc8_uri(raw_url: &str) -> String {
    let clean: String = raw_url
        .trim()
        .chars()
        .filter(|&c| (c as u32) >= 0x20 && (c as u32) != 0x7f)
        .collect();
    if let Some(rest) = clean.strip_prefix("file://") {
        let rest_path = rest.strip_prefix("localhost").unwrap_or(rest);
        let decoded = percent_decode(rest_path);
        if !Path::new(&decoded).exists() {
            if let Some((base_uri, _)) = clean.split_once('#') {
                if let Some((path_only, _)) = decoded.split_once('#') {
                    if Path::new(path_only).exists() {
                        return base_uri.to_string();
                    }
                }
            }
        }
    }
    clean
}

fn push_sgr_color(out: &mut Vec<u8>, color: Color, is_bg: bool) {
    use std::io::Write;
    let base: u8 = if is_bg { 40 } else { 30 };
    match color {
        Color::Reset => {}
        Color::Black => {
            let _ = write!(out, ";{base}");
        }
        Color::Red => {
            let _ = write!(out, ";{}", base + 1);
        }
        Color::Green => {
            let _ = write!(out, ";{}", base + 2);
        }
        Color::Yellow => {
            let _ = write!(out, ";{}", base + 3);
        }
        Color::Blue => {
            let _ = write!(out, ";{}", base + 4);
        }
        Color::Magenta => {
            let _ = write!(out, ";{}", base + 5);
        }
        Color::Cyan => {
            let _ = write!(out, ";{}", base + 6);
        }
        Color::Gray => {
            let _ = write!(out, ";{}", base + 7);
        }
        Color::DarkGray => {
            let _ = write!(out, ";{}", base + 60);
        }
        Color::LightRed => {
            let _ = write!(out, ";{}", base + 61);
        }
        Color::LightGreen => {
            let _ = write!(out, ";{}", base + 62);
        }
        Color::LightYellow => {
            let _ = write!(out, ";{}", base + 63);
        }
        Color::LightBlue => {
            let _ = write!(out, ";{}", base + 64);
        }
        Color::LightMagenta => {
            let _ = write!(out, ";{}", base + 65);
        }
        Color::LightCyan => {
            let _ = write!(out, ";{}", base + 66);
        }
        Color::White => {
            let _ = write!(out, ";{}", base + 67);
        }
        Color::Indexed(idx) => {
            let prefix = if is_bg { 48 } else { 38 };
            let _ = write!(out, ";{prefix};5;{idx}");
        }
        Color::Rgb(r, g, b) => {
            let prefix = if is_bg { 48 } else { 38 };
            let _ = write!(out, ";{prefix};2;{r};{g};{b}");
        }
    }
}

fn write_sgr_style(out: &mut Vec<u8>, style: Style) {
    out.extend_from_slice(b"\x1b[0");
    if style.add_modifier.contains(Modifier::BOLD) {
        out.extend_from_slice(b";1");
    }
    if style.add_modifier.contains(Modifier::DIM) {
        out.extend_from_slice(b";2");
    }
    if style.add_modifier.contains(Modifier::ITALIC) {
        out.extend_from_slice(b";3");
    }
    if style.add_modifier.contains(Modifier::UNDERLINED) {
        out.extend_from_slice(b";4");
    }
    if style.add_modifier.contains(Modifier::REVERSED) {
        out.extend_from_slice(b";7");
    }
    if style.add_modifier.contains(Modifier::CROSSED_OUT) {
        out.extend_from_slice(b";9");
    }
    if let Some(fg) = style.fg {
        push_sgr_color(out, fg, false);
    }
    if let Some(bg) = style.bg {
        push_sgr_color(out, bg, true);
    }
    out.push(b'm');
}

pub(crate) fn write_osc8_overlay(
    out: &mut impl std::io::Write,
    clear_cells: &[(u16, u16, String, Style)],
    runs: &[Osc8Run],
    cursor_pos: Option<(u16, u16)>,
) -> std::io::Result<()> {
    use std::io::Write;
    let mut buf: Vec<u8> = Vec::with_capacity(512);
    buf.extend_from_slice(b"\x1b[?25l");

    if !clear_cells.is_empty() {
        buf.extend_from_slice(b"\x1b]8;;\x1b\\");
        for (x, y, sym, style) in clear_cells {
            let _ = write!(&mut buf, "\x1b[{};{}H", y + 1, x + 1);
            write_sgr_style(&mut buf, *style);
            buf.extend_from_slice(sym.as_bytes());
        }
    }

    for run in runs {
        let uri = osc8_uri(&run.url);
        let _ = write!(&mut buf, "\x1b[{};{}H", run.y + 1, run.x_start + 1);
        let _ = write!(&mut buf, "\x1b]8;id=duo-{};{}\x1b\\", run.link_id, uri);
        for cell in &run.cells {
            write_sgr_style(&mut buf, cell.style);
            buf.extend_from_slice(cell.symbol.as_bytes());
        }
        buf.extend_from_slice(b"\x1b]8;;\x1b\\");
    }

    buf.extend_from_slice(b"\x1b[0m");
    if let Some((cx, cy)) = cursor_pos {
        let _ = write!(&mut buf, "\x1b[{};{}H\x1b[?25h", cy + 1, cx + 1);
    }

    out.write_all(&buf)?;
    out.flush()
}

pub(crate) fn maybe_notify_user(summary: &str) {
    if cfg!(test) {
        return;
    }
    use std::io::Write;
    let mut out = std::io::stdout();
    let _ = out.write_all(b"\x07");
    let _ = out.flush();
    if let Ok(rt) = tokio::runtime::Handle::try_current() {
        let body = summary.to_string();
        rt.spawn(async move {
            let _ = tokio::process::Command::new("notify-send")
                .args(["duo", &body])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .await;
        });
    }
}

pub(crate) fn set_pointer(out: &mut impl std::io::Write, want_pointer: bool) {
    let seq: &[u8] = if want_pointer {
        b"\x1b]22;pointer\x1b\\"
    } else {
        b"\x1b]22;\x1b\\"
    };
    let _ = out.write_all(seq);
    let _ = out.flush();
}
pub(crate) fn restore_terminal() {
    use std::io::Write;
    let mut stdout = io::stdout();
    let _ = stdout.write_all(b"\x1b]8;;\x1b\\\x1b]22;\x1b\\");
    let _ = stdout.flush();
    let _ = disable_raw_mode();
    let _ = execute!(
        stdout,
        LeaveAlternateScreen,
        DisableMouseCapture,
        DisableBracketedPaste
    );
}

pub(crate) fn enter_terminal() -> io::Result<Terminal<CrosstermBackend<io::Stdout>>> {
    enable_raw_mode()?;
    let mut stdout = io::stdout();
    execute!(
        stdout,
        EnterAlternateScreen,
        EnableMouseCapture,
        EnableBracketedPaste
    )?;
    let backend = CrosstermBackend::new(stdout);
    Terminal::new(backend)
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    #[test]
    fn test_osc8_uri_sanitizes_controls_and_existing_file_fragments() {
        assert_eq!(
            osc8_uri(" https://example.com/a\x1b\n?b=1\x7f "),
            "https://example.com/a?b=1"
        );

        let tmp = std::env::temp_dir().join("duo_osc8_uri_test");
        let _ = fs::create_dir_all(&tmp);
        let file = tmp.join("demo.rs");
        fs::write(&file, b"fn main() {}").unwrap();

        let with_frag = format!("file://{}#L10-L20", file.display());
        let expected = format!("file://{}", file.display());
        assert_eq!(osc8_uri(&with_frag), expected);

        let missing_with_frag = "file:///nonexistent_duo_path_xyz.rs#L5";
        assert_eq!(osc8_uri(missing_with_frag), missing_with_frag);

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn test_write_sgr_style_encodes_modifiers_and_rgb() {
        let mut buf = Vec::new();
        let st = Style::default()
            .fg(Color::Rgb(122, 162, 247))
            .bg(Color::Rgb(46, 52, 70))
            .add_modifier(Modifier::BOLD | Modifier::UNDERLINED);
        write_sgr_style(&mut buf, st);
        let s = String::from_utf8(buf).unwrap();
        assert_eq!(s, "\x1b[0;1;4;38;2;122;162;247;48;2;46;52;70m");
    }
}
