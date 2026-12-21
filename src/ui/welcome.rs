use super::{
    components::{clip, cols, key_cap, row},
    UiView,
};
use crate::actions::{effective_primary_key, ActionId};
use ratatui::{
    layout::Rect,
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::Paragraph,
    Frame,
};

pub fn render_welcome(f: &mut Frame, area: Rect, v: &UiView<'_>) {
    if area.width < 12 || area.height < 3 {
        return;
    }
    let t = v.theme;
    let bold = Style::default()
        .fg(t.c(&t.text))
        .add_modifier(Modifier::BOLD);
    let muted = Style::default().fg(t.c(&t.muted));
    let roomy = area.height >= 16 && area.width >= 52;
    let w = area.width.min(54);
    let h = if roomy { 14 } else { 7.min(area.height) };
    let r = Rect::new(
        area.x + (area.width - w) / 2,
        area.y + (area.height - h) / 2,
        w,
        h,
    );
    if roomy && t.rounded_borders {
        for (i, (d, u, o)) in [
            ("┏━━╸", "╻  ╻", "╭──╮"),
            ("┃  ┃", "┃  ┃", "│  │"),
            ("┗━━╸", "┗━━┛", "╰──╯"),
        ]
        .into_iter()
        .enumerate()
        {
            let line = Line::from(vec![
                Span::styled(d, bold.fg(t.c(&t.gemini_color))),
                Span::styled(format!("  {u}  "), bold),
                Span::styled(o, bold.fg(t.c(&t.gpt_color))),
            ]);
            f.render_widget(Paragraph::new(line).centered(), row(r, i as u16));
        }
    } else {
        f.render_widget(
            Paragraph::new("D U O").centered().style(bold),
            row(r, u16::from(roomy)),
        );
    }
    let y = if roomy { 4 } else { 1 };
    let path = std::path::Path::new(&v.thread.workspace)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or(&v.thread.workspace);
    let subtitle = format!("Duo   ·   {}   ·   {}", v.mode.label(), path);
    f.render_widget(
        Paragraph::new(clip(&subtitle, w)).centered().style(muted),
        row(r, y),
    );
    let list = cols(r, w.saturating_sub(40) / 2, w.min(40));
    let actions = [
        (ActionId::CommandPalette, "Палитра команд"),
        (ActionId::OpenChats, "Продолжить диалог"),
        (ActionId::OpenModels, "Выбрать модель"),
        (ActionId::OpenSettings, "Настройки"),
        (ActionId::OpenKeys, "Сочетания клавиш"),
    ];
    for (i, (id, label)) in actions.into_iter().enumerate() {
        let a = row(list, y + if roomy { 2 } else { 1 } + i as u16);
        let key = effective_primary_key(id, v.config.keymap_profile, &v.config.custom_keybinds)
            .unwrap_or_else(|| id.spec().slash_command.unwrap_or("—").to_owned());
        let k = key_cap(&key, t, i == 0);
        f.render_widget(Paragraph::new(k).right_aligned(), cols(a, 0, 12));
        f.render_widget(
            Paragraph::new(label).style(if i == 0 {
                bold
            } else {
                Style::default().fg(t.c(&t.text))
            }),
            cols(a, 15, a.width),
        );
    }
    if roomy {
        f.render_widget(
            Paragraph::new("Опишите задачу или добавьте файл через @")
                .centered()
                .style(muted),
            row(r, h - 1),
        );
    }
}
