use chrono::{DateTime, Local, Utc};
use std::fs;
use std::path::Path;

mod agy;
mod codex;
pub(crate) use agy::*;
pub(crate) use codex::*;
fn file_mtime_utc(path: &Path) -> Option<DateTime<Utc>> {
    fs::metadata(path)
        .ok()?
        .modified()
        .ok()
        .map(DateTime::<Utc>::from)
}

pub(super) fn format_ts_local(ts_secs: i64, fallback: DateTime<Utc>) -> String {
    DateTime::<Utc>::from_timestamp(ts_secs, 0)
        .unwrap_or(fallback)
        .with_timezone(&Local)
        .format("%Y-%m-%d %H:%M")
        .to_string()
}
