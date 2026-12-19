const SERVER: &str = "agy acp";
mod parsing;
mod permissions;
mod protocol;
mod runner;
mod setup;
mod state;
mod tools;
pub(super) use runner::run_agy_turn;
#[cfg(test)]
mod tests;
