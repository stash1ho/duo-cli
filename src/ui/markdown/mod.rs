use crate::sanitize::sanitize_agent_output;
use crate::theme::{CodeBlockStyle, InlineCodeStyle, TableStyle, Theme, ThemePreset};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

mod types;
pub use types::*;
mod parser;
use parser::*;
mod render;
pub use render::*;
mod links;
pub use links::*;
mod tables;
use tables::*;
mod inline;
use inline::*;
mod wrapping;
pub use wrapping::*;
#[cfg(test)]
mod tests;
