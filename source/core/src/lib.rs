//! Portable single-threaded input core. No window handles, platform keycodes or UI dependencies.
mod bridge;
use inkflow_plugin_client as events;
pub mod config;
use inkflow_project_data::pack;
pub use pack::valid_app;

pub mod session;
mod learning;
