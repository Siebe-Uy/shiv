//! Shiv core: game location and the addons model.

#![deny(clippy::unwrap_used, clippy::expect_used, clippy::pedantic)]
#![cfg_attr(
    test,
    allow(clippy::unwrap_used, clippy::expect_used, clippy::pedantic)
)]

pub mod activity;
pub mod addons;
pub mod alloc_count;
pub mod autoexec;
pub mod complock;
pub mod crosshair;
pub mod drift;
pub mod fs_util;
pub mod game;
pub mod health;
mod hero_settings;
pub mod install;
pub mod interchange;
pub mod launch;
pub mod launch_options;
pub mod link;
pub mod migrate;
pub mod modprofile;
pub mod mount;
mod pak_slot;
pub mod perf;
mod perf_snapshot;
mod platform;
mod profile_gameinfo;
pub mod profiles;
pub mod registry;
pub mod reset;
pub mod settings;
pub mod sidecar;
pub mod steam_user;
pub mod timestamp;
pub mod uri_handler;
pub mod vanilla;
pub mod vpk_inspect;

/// Shiv's settings folder: `shiv` under the user's settings folder
/// (`$XDG_CONFIG_HOME` or `~/.config`, `%APPDATA%`, `~/Library/Application
/// Support`); `None` where there is none.
#[must_use]
pub fn settings_dir() -> Option<std::path::PathBuf> {
    platform::config_dir().map(|d| d.join("shiv"))
}

/// Shiv's cache folder: `shiv` under the user's cache folder
/// (`$XDG_CACHE_HOME` or `~/.cache`, `%LOCALAPPDATA%`, `~/Library/Caches`).
#[must_use]
pub fn cache_dir() -> Option<std::path::PathBuf> {
    platform::cache_dir().map(|d| d.join("shiv"))
}

pub(crate) fn hex_lower(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(HEX[usize::from(byte >> 4)] as char);
        out.push(HEX[usize::from(byte & 0x0f)] as char);
    }
    out
}
