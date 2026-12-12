//! HTTP client for the Deadlock Mods API (blocking, `ureq`).

#![deny(clippy::unwrap_used, clippy::expect_used, clippy::pedantic)]
#![cfg_attr(target_arch = "wasm32", allow(dead_code))]
#![cfg_attr(
    test,
    allow(clippy::unwrap_used, clippy::expect_used, clippy::pedantic)
)]

#[cfg(not(target_arch = "wasm32"))]
mod client;
#[cfg(not(target_arch = "wasm32"))]
mod crosshair_code;
mod deadlock_assets;
#[cfg(not(target_arch = "wasm32"))]
mod deadlocker;
mod dto;
mod error;
mod gamebanana;
mod github;
mod http;
mod native;
mod query;
#[cfg(not(target_arch = "wasm32"))]
mod signature;

#[cfg(not(target_arch = "wasm32"))]
pub use client::{CatalogResponse, Client};
#[cfg(not(target_arch = "wasm32"))]
pub use crosshair_code::{
    decode_crosshair_code, decode_crosshair_code_from, encode_crosshair_code,
    encode_crosshair_code_from,
};
pub use deadlock_assets::{DEADLOCK_API_ORIGIN, HeroAsset, HeroIconEntry, hero_display_fallback};
#[cfg(not(target_arch = "wasm32"))]
pub use deadlock_assets::{
    fetch_hero_asset, fetch_hero_asset_from, fetch_hero_icons, fetch_hero_icons_from,
};
#[cfg(not(target_arch = "wasm32"))]
pub use deadlocker::DeadlockerClient;
pub use dto::{
    DonationLink, DownloadFile, ModDto, ModMetadata, SharedProfile, SharedProfileDownload,
    SharedProfileFileTree, SharedProfileMod, SharedProfileModFile, SharedProfilePayload,
    is_donation_url, parse_catalog_reader, write_catalog_writer,
};
pub use error::ApiError;
#[cfg(not(target_arch = "wasm32"))]
pub use gamebanana::GameBananaClient;
pub use gamebanana::{
    ChangelogEntry, CollectionItem, Comment, Comments, GameBananaCollection, ModFile, Page,
};
pub use github::{
    API_ORIGIN, ASSET_ORIGINS, COMPLOCK_MIRROR_ORIGIN, REPAIR_DATA_TAG, Release, ReleaseAsset,
    ReleaseCheck, ReleaseFetch, UPDATE_PUBLIC_KEY, UPDATES_REPO, repair_data_asset_url,
    tag_is_at_least, tag_is_newer,
};
#[cfg(not(target_arch = "wasm32"))]
pub use github::{
    asset_signature, complock_mirror_text, latest_release, latest_release_cached,
    release_asset_bytes, release_asset_text, release_json, release_json_conditional,
};
#[cfg(not(target_arch = "wasm32"))]
pub use native::NativeSourceClient;
pub use native::{
    CatalogConfig, NativeArtifact, NativeListing, NativeRelease, ResolvedDownload,
    SourceDescriptor, from_json_bytes, is_https_or_loopback, is_safe_basename,
    is_trusted_share_download_url, origin_allowed, origin_of, resolve_url,
};
pub use query::{
    CatalogIndex, ModPage, ModQuery, ModQueryRef, SortKey, apply_query, query_indices,
};
#[cfg(not(target_arch = "wasm32"))]
pub use signature::{verify_release_signature, verify_release_signature_bytes};

/// Shared HTTP agent with bounded idle pool and transport buffers.
#[cfg(not(target_arch = "wasm32"))]
#[must_use]
pub fn shared_http_agent() -> ureq::Agent {
    http::shared_api_agent()
}
