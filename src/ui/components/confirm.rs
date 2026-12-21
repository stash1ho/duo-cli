use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Destructive {
    ClearChat,
    ResetKeys,
    DeleteChat,
}
#[derive(Clone, Copy, Debug)]
pub struct Confirmation {
    pub action: Destructive,
    pub accept: bool,
}
impl Confirmation {
    pub fn clear() -> Self {
        Self {
            action: Destructive::ClearChat,
            accept: false,
        }
    }

    pub fn delete_chat() -> Self {
        Self {
            action: Destructive::DeleteChat,
            accept: false,
        }
    }
}
pub(crate) fn render_confirmation(
    f: &mut Frame,
    c: Confirmation,
    detail_override: Option<&str>,
    t: &Theme,
    hits: &mut Hits,
) {
    let (title, default_details, yes) = match c.action {
        Destructive::ClearChat => (
            "Очистить переписку?",
            "Сообщения текущего чата и вложения черновика будут удалены.",
            "Очистить",
        ),
        Destructive::ResetKeys => (
            "Сбросить назначения?",
            "Все пользовательские сочетания заменятся клавишами профиля.",
            "Сбросить",
        ),
        Destructive::DeleteChat => (
            "Удалить чат?",
            "Чат будет скрыт из списка и удалён из локальной истории Duo.",
            "Удалить",
        ),
    };
    let details = detail_override.unwrap_or(default_details);
    let r = window(f, title, 68, 8, t);
    if r.height > 2 {
        f.render_widget(
            Paragraph::new(details)
                .wrap(ratatui::widgets::Wrap { trim: true })
                .style(Style::default().fg(t.c(&t.text))),
            Rect::new(r.x, r.y + 1, r.width, r.height.saturating_sub(3)),
        );
    }
    let y = r.height.saturating_sub(2);
    let x = token(
        f,
        row(r, y),
        "Отмена",
        !c.accept,
        t,
        Hit::Confirm(false),
        hits,
    );
    token(
        f,
        cols(row(r, y), x + 2, r.width),
        yes,
        c.accept,
        t,
        Hit::Confirm(true),
        hits,
    );
    if r.height > 1 {
        f.render_widget(
            footer_line("← → выбор    Enter подтвердить    Esc отмена", r.width, t),
            row(r, y + 1),
        );
    }
}
