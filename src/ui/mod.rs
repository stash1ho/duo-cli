pub mod chat_list;
pub mod components;
pub use components as chrome;
pub use components::{Confirmation, Destructive};
pub mod command_palette;
pub mod diff_modal;
pub mod header;
pub mod hints;
pub mod keys_modal;
pub mod markdown;
pub mod model_picker;
pub mod settings_modal;
pub mod theme_picker;
pub mod usage_modal;
pub mod welcome;

pub use markdown::{RowWrapJoin, SelectableRow};

const SPINNER_FRAMES: &[&str] = &["⣾", "⣽", "⣻", "⢿", "⡿", "⣟", "⣯", "⣷"];

mod view;
pub use view::*;
mod layout;
pub use layout::render_app;
mod cache;
pub use cache::MarkdownRenderCache;
mod chat_feed;
mod effects;
mod input;
mod overlays;
mod panels;
#[cfg(test)]
mod preview_export;
mod selection;
mod status;
#[cfg(test)]
mod tests;
