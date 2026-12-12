//! Toolkit-agnostic application logic shared across Shiv frontends.

#![deny(clippy::unwrap_used, clippy::expect_used, clippy::pedantic)]
#![cfg_attr(target_arch = "wasm32", allow(dead_code))]
#![cfg_attr(
    test,
    allow(clippy::unwrap_used, clippy::expect_used, clippy::pedantic)
)]

pub mod builder_bridge;
pub mod catalog_cache;
pub mod changelog;
pub mod cli;
pub mod complock_calc;
pub mod describe;
pub mod format;
pub mod game_locator;
pub mod ipc;
pub mod link_target;
pub mod log;
pub mod omarchy;
pub mod pack_store;
pub mod rpc;
pub mod runtime;
pub mod source_filter;
pub mod thumbs;
pub mod update_target;
