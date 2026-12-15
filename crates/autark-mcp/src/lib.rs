//! Native Model Context Protocol server for Autark.
//!
//! Speaks MCP over stdio (newline-delimited JSON-RPC 2.0) and exposes the
//! Autark environment, package manager, config/themes, files, command runner,
//! SSH/SFTP and the live GUI app (through `autark-core::ipc`).

pub mod server;
pub mod tools;

pub use server::{INSTRUCTIONS, McpServer, run_stdio};
