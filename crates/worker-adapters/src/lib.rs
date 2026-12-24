//! Outside helpers: coding workers (Claude Code, Codex) and the planning model.
//! They return text and files. They cannot call our tools.
pub mod coding;
mod model;
pub mod process;
pub mod web;

pub use model::{ModelConfig, Said};
