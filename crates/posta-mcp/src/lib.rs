//! Posta's Model Context Protocol server, as a library: the `posta-mcp`
//! command serves it over stdio, and the desktop app runs it in-process for
//! its own assistant (`posta-agent`), so both offer the same tools with the
//! same rules.

pub mod config;
pub mod server;
mod time;
mod view;

pub use server::{ImportRules, PostaServer};
