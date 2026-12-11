// SPDX-License-Identifier: GPL-3.0-only
//! Mod health checks and the repair engine.
//!
//! Ported from Deadlock Mod Manager (GPL-3.0,
//! `apps/desktop/src-tauri/src/mod_manager/`): `mod_health.rs`,
//! `vdata_history.rs`, `repair_backup.rs` and `localization_overlay/`. Tauri
//! events and `ts-rs` exports were removed and the app-wide error type was
//! replaced by [`RepairError`]. See `docs/repair-port.md` for what changed.

#![deny(clippy::unwrap_used, clippy::expect_used)]
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used))]

pub mod api;
pub mod error;
pub mod gameinfo;
pub mod localization_overlay;
pub mod mod_health;
pub mod repair_backup;
pub mod vdata_history;

pub use api::{
    CombinedReview, FileOverlap, FixReport, ModHealth, ModId, OverlayState, RemoveReport,
    RepairPrefs, RepairStatus, RestoreReport, ReviewWarningItem, ScanProgress, ScanReport,
    ShadowedMod, StateSignature, analyze, analyze_combined, apply, apply_with, apply_with_progress,
    backups_dir, can_undo, delete_backup_with, format_diagnostics_json, game_build,
    gameinfo_backup_path, has_package, list_backups, load_prefs, load_resolutions, overlay_dir,
    overlay_state, remove_package, remove_package_with, restore_backup_by_name_with, restore_last,
    restore_last_with, save_resolutions, scan, scan_file_overlaps, scan_with_progress,
    set_mod_opted_out, state_signature,
};
pub use error::RepairError;
pub use localization_overlay::{
    CompiledDataBaseline, CompiledDataConflict, HeroIdReassignment, LocalizationConflict,
    LocalizationResolution, RepairPlanProgress, RepairPlanStage,
    animation_contract::{
        AnimationDependencyCheck, AnimationDependencyIssueKind, AnimationDependencyStatus,
    },
    hud_compatibility::{HudCheck, HudCheckStatus},
};
pub use mod_health::{FixModsStatus, ModHealthSymptom};
pub use repair_backup::BackupSummary;
pub use vdata_history::{
    BaselineStatus, MAX_VDATA_HISTORY_PACKED_BYTES, MAX_VDATA_HISTORY_SIG_BYTES,
    VDATA_HISTORY_ASSET_NAME, VDATA_HISTORY_SIG_NAME, decode_packed_lzma2,
    default_vdata_history_cache_path, default_vdata_history_sig_path,
    has_valid_signed_vdata_history, remove_unverified_vdata_history, sync_signed_vdata_history_at,
};

pub(crate) fn hex_lower(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(HEX[usize::from(byte >> 4)] as char);
        out.push(HEX[usize::from(byte & 0x0f)] as char);
    }
    out
}
