//! Background worker actions for Mod Repair: scanning with live progress,
//! single/batch/custom-resolution applies, opt-out toggling, mod disabling,
//! combined compatibility review, folder health repairs, backup management, and clipboard export.

use rune::time::Instant;
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use shiv_app::game_locator::{game_running_here, locate_game};
use shiv_app::runtime::{open_system_folder, release_freed_memory, spawn_worker};
use shiv_core::addons;
use shiv_core::game;
use shiv_core::health::{self, Finding, QuarantinedFile};
use shiv_core::install::InstallGuard;
use shiv_core::mount::sync_shard_mounts;
use shiv_core::sidecar;
use shiv_repair::{
    BackupSummary, CombinedReview, FixReport, LocalizationResolution,
    MAX_VDATA_HISTORY_PACKED_BYTES, ModId, RemoveReport, RestoreReport, ScanReport, StateSignature,
    VDATA_HISTORY_ASSET_NAME, VDATA_HISTORY_SIG_NAME, analyze_combined, apply_with_progress,
    backups_dir, default_vdata_history_cache_path, default_vdata_history_sig_path,
    delete_backup_with, format_diagnostics_json, game_build, has_valid_signed_vdata_history,
    list_backups, remove_package_with, remove_unverified_vdata_history,
    restore_backup_by_name_with, restore_last_with, save_resolutions, scan_with_progress,
    set_mod_opted_out, state_signature, sync_signed_vdata_history_at,
};

use super::{ConfirmAction, Hooks, ProgressState, RepairPhase};
use crate::clipboard;
use crate::i18n;
use crate::ui_kit::Tone;

struct ScanBundle {
    sig: StateSignature,
    build: Option<u64>,
    report: ScanReport,
    findings: Vec<Finding>,
    quarantined: Vec<QuarantinedFile>,
    backups: Vec<BackupSummary>,
}

enum ActionResult {
    Applied {
        report: FixReport,
        summary_names: Vec<String>,
        notes: Vec<String>,
    },
    Removed {
        report: RemoveReport,
    },
    Restored {
        report: RestoreReport,
    },
}

#[derive(Clone, Copy)]
struct VdataSyncState {
    last_checked: Option<Instant>,
    last_failed: Option<Instant>,
}

/// Worker body: keeps the minisign-verified `VData` history cache synced against
/// the `repair-data` release before scanning or applying repairs.
#[cfg(target_arch = "wasm32")]
pub(crate) fn ensure_vdata_history_ready() {}

/// Worker body: keeps the minisign-verified `VData` history cache synced against
/// the `repair-data` release before scanning or applying repairs.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn ensure_vdata_history_ready() {
    const REFRESH_INTERVAL: Duration = Duration::from_hours(6);
    const FAILURE_BACKOFF: Duration = Duration::from_secs(60);
    static SYNC_STATE: Mutex<VdataSyncState> = Mutex::new(VdataSyncState {
        last_checked: None,
        last_failed: None,
    });

    let (Some(cache_path), Some(sig_path)) = (
        default_vdata_history_cache_path(),
        default_vdata_history_sig_path(),
    ) else {
        return;
    };
    let verify = |bytes: &[u8], sig: &str| {
        shiv_api::verify_release_signature_bytes(shiv_api::UPDATE_PUBLIC_KEY, sig, bytes)
            .map_err(|e| e.to_string())
    };
    let snapshot = {
        let state = SYNC_STATE.lock().unwrap_or_else(PoisonError::into_inner);
        *state
    };
    if snapshot
        .last_checked
        .is_some_and(|at| at.elapsed() < REFRESH_INTERVAL)
        && has_valid_signed_vdata_history(&cache_path, &sig_path, verify)
    {
        return;
    }
    if snapshot
        .last_failed
        .is_some_and(|at| at.elapsed() < FAILURE_BACKOFF)
    {
        remove_unverified_vdata_history(&cache_path, &sig_path, verify);
        return;
    }

    let sig_url = shiv_api::repair_data_asset_url(VDATA_HISTORY_SIG_NAME);
    let asset_url = shiv_api::repair_data_asset_url(VDATA_HISTORY_ASSET_NAME);
    let user_agent = format!("shiv/{}", env!("CARGO_PKG_VERSION"));
    match sync_signed_vdata_history_at(
        &cache_path,
        &sig_path,
        || shiv_api::asset_signature(&sig_url).map_err(|e| e.to_string()),
        || {
            shiv_api::release_asset_bytes(&asset_url, &user_agent, MAX_VDATA_HISTORY_PACKED_BYTES)
                .map_err(|e| e.to_string())
        },
        verify,
    ) {
        Ok(_) => {
            let mut state = SYNC_STATE.lock().unwrap_or_else(PoisonError::into_inner);
            state.last_checked = Some(Instant::now());
            state.last_failed = None;
        }
        Err(err) => {
            {
                let mut state = SYNC_STATE.lock().unwrap_or_else(PoisonError::into_inner);
                state.last_failed = Some(Instant::now());
            }
            remove_unverified_vdata_history(&cache_path, &sig_path, verify);
            shiv_app::log::line(format!(
                "Could not sync signed VData history ({err}); keeping any existing verified cache"
            ));
        }
    }
}

pub(crate) fn scan_if_needed<S: 'static>(s: &mut S, force: bool, hooks: Hooks<S>) {
    let write = hooks.write;
    if write(s).phase.is_scanning_or_busy() {
        return;
    }
    let Some(handle) = (hooks.handle_of)(s) else {
        return;
    };
    let st = write(s);
    let prev_sig = if force { None } else { st.last_sig.clone() };
    st.phase = RepairPhase::Scanning;
    st.progress = Some(ProgressState {
        label: i18n::repair_scanning_mods().into(),
        fraction: None,
    });
    let ui_handle = handle.clone();
    let on_scan_updated = hooks.on_scan_updated;

    spawn_worker(
        "shiv-rune-repair-scan",
        move || -> Result<Option<ScanBundle>, String> {
            let paths = locate_game().map_err(|e| e.to_string())?;
            let sig = state_signature(&paths).map_err(|e| e.to_string())?;
            if prev_sig.as_ref() == Some(&sig) {
                return Ok(None);
            }
            ensure_vdata_history_ready();
            let build = game_build(&paths);
            let report = scan_with_progress(&paths, build.unwrap_or(0), &|prog| {
                let label = i18n::repair_progress_checking(prog.checked, prog.total);
                let frac = progress_frac(prog.checked, prog.total);
                ui_handle.update(move |app, _| {
                    write(app).progress = Some(ProgressState {
                        label,
                        fraction: frac,
                    });
                });
            })
            .map_err(|e| e.to_string())?;
            let findings = health::check(&paths);
            let quarantined = health::list_quarantined(&paths);
            let backups = list_backups(&paths).unwrap_or_default();
            release_freed_memory();
            Ok(Some(ScanBundle {
                sig,
                build,
                report,
                findings,
                quarantined,
                backups,
            }))
        },
        move |res| {
            handle.update(move |app, _| {
                let r = write(app);
                r.phase = RepairPhase::Idle;
                r.progress = None;
                match res {
                    Ok(Ok(Some(b))) => {
                        r.last_sig = Some(b.sig);
                        r.game_build = b.build;
                        r.mods = b.report.mods;
                        r.overlay_state = b.report.overlay_state;
                        r.can_undo = b.report.can_undo;
                        r.has_package = b.report.has_package;
                        r.folder_findings = b.findings;
                        r.quarantined = b.quarantined;
                        r.backups = b.backups;
                        r.prune_selection();
                        on_scan_updated(app);
                    }
                    Ok(Ok(None)) => {}
                    Ok(Err(err)) | Err(err) => {
                        r.result_banner = Some((
                            Tone::Danger,
                            i18n::repair_result_scan_failed().into(),
                            vec![err],
                        ));
                    }
                }
            });
        },
    );
}

pub(crate) fn run_apply_safe<S: 'static>(s: &mut S, hooks: Hooks<S>) {
    let ids = (hooks.write)(s).safe_apply_targets(None);
    run_apply_targets(s, ids, Vec::new(), false, hooks);
}

pub(crate) fn run_apply_single<S: 'static>(s: &mut S, mod_id: ModId, hooks: Hooks<S>) {
    let ids = (hooks.write)(s).safe_apply_targets(Some(&mod_id));
    run_apply_targets(s, ids, vec![mod_id], false, hooks);
}

pub(crate) fn run_apply_selected<S: 'static>(s: &mut S, hooks: Hooks<S>) {
    let selected = (hooks.write)(s).selected_repairable_ids();
    if selected.is_empty() {
        return;
    }
    let ids = (hooks.write)(s).apply_targets_for_selected(&selected);
    run_apply_targets(s, ids, selected, false, hooks);
}

pub(crate) fn apply_with_resolutions<S: 'static>(s: &mut S, hooks: Hooks<S>) {
    let ids = (hooks.write)(s).safe_apply_targets(None);
    run_apply_targets(s, ids, Vec::new(), true, hooks);
}

fn run_apply_targets<S: 'static>(
    s: &mut S,
    ids: Vec<ModId>,
    clear_opt_out_ids: Vec<ModId>,
    save_draft_resolutions: bool,
    hooks: Hooks<S>,
) {
    let write = hooks.write;
    let Some(handle) = (hooks.handle_of)(s) else {
        return;
    };
    let st = write(s);
    if st.phase.is_scanning_or_busy() {
        return;
    }
    let drafts: Option<Vec<LocalizationResolution>> =
        save_draft_resolutions.then(|| st.draft_resolutions.values().cloned().collect());
    let name_lookup: Vec<(String, String)> = st
        .mods
        .iter()
        .map(|m| (m.mod_id.clone(), m.name.clone()))
        .collect();
    st.phase = RepairPhase::Busy;
    st.confirm = None;
    st.progress = Some(ProgressState {
        label: i18n::repair_progress_starting().into(),
        fraction: None,
    });
    let ui_handle = handle.clone();
    let on_changed = hooks.on_repair_changed;

    spawn_worker(
        "shiv-rune-repair-apply",
        move || -> Result<ActionResult, String> {
            let paths = locate_game().map_err(|e| e.to_string())?;
            for id in clear_opt_out_ids {
                set_mod_opted_out(&paths, &id, false).map_err(|e| e.to_string())?;
            }
            if let Some(ref res) = drafts {
                save_resolutions(&paths, res).map_err(|e| e.to_string())?;
            }
            ensure_vdata_history_ready();
            let report = apply_with_progress(
                &paths,
                &ids,
                drafts.as_deref(),
                game_running_here,
                &|prog| {
                    let label = i18n::repair_stage_label(prog.stage, prog.checked, prog.total);
                    let frac = progress_frac(prog.checked as usize, prog.total as usize);
                    ui_handle.update(move |app, _| {
                        write(app).progress = Some(ProgressState {
                            label,
                            fraction: frac,
                        });
                    });
                },
            )
            .map_err(|e| e.to_string())?;
            let summary_names = report
                .fixed
                .iter()
                .map(|id| {
                    name_lookup
                        .iter()
                        .find(|(k, _)| k == id)
                        .map_or_else(|| id.clone(), |(_, n)| n.clone())
                })
                .collect();
            let mut notes = report.notes.clone();
            for (id, why) in &report.skipped {
                notes.push(format!("{id}: {why}"));
            }
            release_freed_memory();
            Ok(ActionResult::Applied {
                report,
                summary_names,
                notes,
            })
        },
        move |res| handle_action_result(&handle, res, on_changed, hooks),
    );
}

pub(crate) fn save_and_apply_drafts<S: 'static>(s: &mut S, hooks: Hooks<S>) {
    apply_with_resolutions(s, hooks);
}

pub(crate) fn confirm_modal_action<S: 'static>(s: &mut S, hooks: Hooks<S>) {
    let write = hooks.write;
    let Some(action) = write(s).confirm.take() else {
        return;
    };
    match action {
        ConfirmAction::RepairCrashRisk(id) => run_apply_single(s, id, hooks),
        ConfirmAction::Remove => run_package_op(s, false, hooks),
        ConfirmAction::Undo => run_package_op(s, true, hooks),
        ConfirmAction::RestoreBackup(name) => restore_backup(s, name, hooks),
        ConfirmAction::DeleteBackup(name) => delete_backup(s, name, hooks),
        ConfirmAction::QuarantineBroken => quarantine_broken(s, hooks),
    }
}

fn run_package_op<S: 'static>(s: &mut S, is_undo: bool, hooks: Hooks<S>) {
    let write = hooks.write;
    if write(s).phase.is_scanning_or_busy() {
        return;
    }
    let Some(handle) = (hooks.handle_of)(s) else {
        return;
    };
    write(s).phase = RepairPhase::Busy;
    let on_changed = hooks.on_repair_changed;

    spawn_worker(
        "shiv-rune-repair-pkg",
        move || -> Result<ActionResult, String> {
            let paths = locate_game().map_err(|e| e.to_string())?;
            let out = if is_undo {
                let report =
                    restore_last_with(&paths, game_running_here).map_err(|e| e.to_string())?;
                ActionResult::Restored { report }
            } else {
                let report =
                    remove_package_with(&paths, game_running_here).map_err(|e| e.to_string())?;
                ActionResult::Removed { report }
            };
            release_freed_memory();
            Ok(out)
        },
        move |res| handle_action_result(&handle, res, on_changed, hooks),
    );
}

fn handle_action_result<S: 'static>(
    handle: &rune::AppHandle<S>,
    res: Result<Result<ActionResult, String>, String>,
    on_changed: fn(&mut S, String, Vec<String>),
    hooks: Hooks<S>,
) {
    let write = hooks.write;
    handle.update(move |app, _| {
        let r = write(app);
        r.phase = RepairPhase::Idle;
        r.progress = None;
        match res {
            Ok(Ok(ActionResult::Applied {
                report,
                summary_names,
                notes,
            })) => {
                r.notes.clone_from(&notes);
                let mut details = vec![i18n::repair_result_applied_summary(
                    report.fixed.len(),
                    report.packed_files,
                )];
                details.extend(notes);
                r.result_banner = Some((Tone::Ok, i18n::repair_result_built().into(), details));
                r.invalidate_signature();
                r.clear_review();
                let summary =
                    i18n::repair_result_applied_summary(report.fixed.len(), report.packed_files);
                on_changed(app, summary, summary_names);
                scan_if_needed(app, true, hooks);
            }
            Ok(Ok(ActionResult::Restored { report })) => {
                let summary = i18n::repair_result_restored_summary(
                    report.restored.len(),
                    report.removed.len(),
                );
                r.notes.clear();
                r.result_banner = Some((
                    Tone::Ok,
                    i18n::repair_result_restored().into(),
                    vec![summary.clone()],
                ));
                r.invalidate_signature();
                r.clear_review();
                on_changed(app, summary, Vec::new());
                scan_if_needed(app, true, hooks);
            }
            Ok(Ok(ActionResult::Removed { report })) => {
                let summary = i18n::repair_result_removed_files(report.removed.len());
                r.notes.clear();
                r.result_banner = Some((
                    Tone::Info,
                    i18n::repair_result_removed().into(),
                    vec![summary.clone()],
                ));
                r.invalidate_signature();
                r.clear_review();
                on_changed(app, summary, Vec::new());
                scan_if_needed(app, true, hooks);
            }
            Ok(Err(err)) | Err(err) => {
                r.result_banner = Some((
                    Tone::Danger,
                    i18n::repair_result_action_failed().into(),
                    vec![err],
                ));
            }
        }
    });
}

pub(crate) fn toggle_original_files<S: 'static>(
    s: &mut S,
    mod_id: ModId,
    opt_out: bool,
    was_fixed: bool,
    hooks: Hooks<S>,
) {
    let write = hooks.write;
    if write(s).phase.is_scanning_or_busy() {
        return;
    }
    let Some(handle) = (hooks.handle_of)(s) else {
        return;
    };
    let mut target_ids = write(s).safe_apply_targets(None);
    if opt_out {
        target_ids.retain(|id| id != &mod_id);
    } else if !target_ids.contains(&mod_id) {
        target_ids.push(mod_id.clone());
    }
    write(s).phase = RepairPhase::Busy;
    let on_changed = hooks.on_repair_changed;

    spawn_worker(
        "shiv-rune-repair-opt",
        move || -> Result<Option<FixReport>, String> {
            let paths = locate_game().map_err(|e| e.to_string())?;
            if game::running_at(&paths.root) {
                return Err(i18n::repair_game_running_locked().into());
            }
            set_mod_opted_out(&paths, &mod_id, opt_out).map_err(|e| e.to_string())?;
            if was_fixed || !opt_out {
                ensure_vdata_history_ready();
                let rep =
                    apply_with_progress(&paths, &target_ids, None, game_running_here, &|_| {})
                        .map_err(|e| e.to_string())?;
                return Ok(Some(rep));
            }
            Ok(None)
        },
        move |res| {
            handle.update(move |app, _| {
                let r = write(app);
                r.phase = RepairPhase::Idle;
                match res {
                    Ok(Ok(Some(rep))) => {
                        let summary =
                            i18n::repair_result_applied_summary(rep.fixed.len(), rep.packed_files);
                        r.result_banner = Some((
                            Tone::Ok,
                            i18n::repair_result_opt_updated().into(),
                            vec![summary.clone()],
                        ));
                        r.invalidate_signature();
                        r.clear_review();
                        on_changed(app, summary, Vec::new());
                        scan_if_needed(app, true, hooks);
                    }
                    Ok(Ok(None)) => {
                        r.invalidate_signature();
                        r.clear_review();
                        scan_if_needed(app, true, hooks);
                    }
                    Ok(Err(err)) | Err(err) => {
                        r.result_banner = Some((
                            Tone::Danger,
                            i18n::repair_result_action_failed().into(),
                            vec![err],
                        ));
                    }
                }
            });
        },
    );
}

pub(crate) fn disable_mod<S: 'static>(s: &mut S, mod_id: ModId, hooks: Hooks<S>) {
    run_bulk_disable(s, vec![mod_id], hooks);
}

pub(crate) fn run_bulk_disable<S: 'static>(s: &mut S, mod_ids: Vec<ModId>, hooks: Hooks<S>) {
    let write = hooks.write;
    if write(s).phase.is_scanning_or_busy() || mod_ids.is_empty() {
        return;
    }
    let Some(handle) = (hooks.handle_of)(s) else {
        return;
    };
    write(s).phase = RepairPhase::Busy;
    let on_changed = hooks.on_repair_changed;

    spawn_worker(
        "shiv-rune-repair-disable",
        move || -> Result<usize, String> {
            let paths = locate_game().map_err(|e| e.to_string())?;
            if game::running_at(&paths.root) {
                return Err(i18n::repair_game_running_locked().into());
            }
            let _guard = InstallGuard::acquire(&paths.addons).map_err(|e| e.to_string())?;
            let grouped = sidecar::group_all_shards(&paths.addons);
            let mut disabled = 0usize;
            for target_id in &mod_ids {
                let found = grouped.iter().find(|g| {
                    if let Some(sc) = &g.sidecar {
                        &sc.mod_id == target_id
                    } else if let Some(first) = g.vpks.first() {
                        let name = first
                            .file
                            .file_name()
                            .map_or_default(|n| n.to_string_lossy().into_owned());
                        let stem = name.strip_suffix(".disabled").unwrap_or(&name);
                        format!("file:{stem}") == *target_id
                    } else {
                        false
                    }
                });
                let Some(installed) = found else {
                    continue;
                };
                for vpk in &installed.vpks {
                    addons::set_enabled(vpk, false).map_err(|e| e.to_string())?;
                }
                disabled += 1;
            }
            if disabled == 0 {
                return Err(i18n::installed_err_mod_missing().into());
            }
            Ok(disabled)
        },
        move |res| {
            handle.update(move |app, _| {
                let r = write(app);
                r.phase = RepairPhase::Idle;
                match res {
                    Ok(Ok(count)) => {
                        r.clear_selection();
                        r.invalidate_signature();
                        r.clear_review();
                        let msg = if count == 1 {
                            i18n::repair_mod_disabled_banner().to_owned()
                        } else {
                            i18n::repair_bulk_disabled_done(count)
                        };
                        r.result_banner = Some((Tone::Info, msg.clone(), Vec::new()));
                        on_changed(app, msg, Vec::new());
                        scan_if_needed(app, true, hooks);
                    }
                    Ok(Err(err)) | Err(err) => {
                        r.result_banner = Some((
                            Tone::Danger,
                            i18n::repair_result_action_failed().into(),
                            vec![err],
                        ));
                    }
                }
            });
        },
    );
}

pub(crate) fn run_bulk_original_files<S: 'static>(s: &mut S, hooks: Hooks<S>) {
    let write = hooks.write;
    if write(s).phase.is_scanning_or_busy() {
        return;
    }
    let Some(handle) = (hooks.handle_of)(s) else {
        return;
    };
    let opt_out_ids = write(s).selected_opt_out_ids();
    if opt_out_ids.is_empty() {
        return;
    }
    let had_fixed = write(s).mods.iter().any(|m| {
        m.status == shiv_repair::RepairStatus::Fixed && opt_out_ids.iter().any(|id| id == &m.mod_id)
    });
    let mut target_ids = write(s).safe_apply_targets(None);
    target_ids.retain(|id| !opt_out_ids.iter().any(|o| o == id));
    write(s).phase = RepairPhase::Busy;
    let on_changed = hooks.on_repair_changed;

    spawn_worker(
        "shiv-rune-repair-opt-bulk",
        move || -> Result<Option<FixReport>, String> {
            let paths = locate_game().map_err(|e| e.to_string())?;
            if game::running_at(&paths.root) {
                return Err(i18n::repair_game_running_locked().into());
            }
            for id in &opt_out_ids {
                set_mod_opted_out(&paths, id, true).map_err(|e| e.to_string())?;
            }
            if had_fixed {
                ensure_vdata_history_ready();
                let rep =
                    apply_with_progress(&paths, &target_ids, None, game_running_here, &|_| {})
                        .map_err(|e| e.to_string())?;
                return Ok(Some(rep));
            }
            Ok(None)
        },
        move |res| {
            handle.update(move |app, _| {
                let r = write(app);
                r.phase = RepairPhase::Idle;
                match res {
                    Ok(Ok(Some(rep))) => {
                        r.clear_selection();
                        let summary =
                            i18n::repair_result_applied_summary(rep.fixed.len(), rep.packed_files);
                        r.result_banner = Some((
                            Tone::Ok,
                            i18n::repair_result_opt_updated().into(),
                            vec![summary.clone()],
                        ));
                        r.invalidate_signature();
                        r.clear_review();
                        on_changed(app, summary, Vec::new());
                        scan_if_needed(app, true, hooks);
                    }
                    Ok(Ok(None)) => {
                        r.clear_selection();
                        r.invalidate_signature();
                        r.clear_review();
                        scan_if_needed(app, true, hooks);
                    }
                    Ok(Err(err)) | Err(err) => {
                        r.result_banner = Some((
                            Tone::Danger,
                            i18n::repair_result_action_failed().into(),
                            vec![err],
                        ));
                    }
                }
            });
        },
    );
}

pub(crate) fn load_combined_review<S: 'static>(s: &mut S, hooks: Hooks<S>) {
    let write = hooks.write;
    let Some(handle) = (hooks.handle_of)(s) else {
        return;
    };
    let st = write(s);
    if st.phase.is_active() {
        return;
    }
    let selected = st.safe_apply_targets(None);
    st.phase = RepairPhase::AnalyzingReview;
    st.progress = Some(ProgressState {
        label: i18n::repair_analyzing_conflicts().into(),
        fraction: None,
    });
    let ui_handle = handle.clone();

    spawn_worker(
        "shiv-rune-repair-review",
        move || -> Result<CombinedReview, String> {
            let paths = locate_game().map_err(|e| e.to_string())?;
            ensure_vdata_history_ready();
            let review = analyze_combined(&paths, &selected, &|prog| {
                let label = i18n::repair_stage_label(prog.stage, prog.checked, prog.total);
                let frac = progress_frac(prog.checked as usize, prog.total as usize);
                ui_handle.update(move |app, _| {
                    write(app).progress = Some(ProgressState {
                        label,
                        fraction: frac,
                    });
                });
            })
            .map_err(|e| e.to_string())?;
            release_freed_memory();
            Ok(review)
        },
        move |res| {
            handle.update(move |app, _| {
                let r = write(app);
                r.phase = RepairPhase::Idle;
                r.progress = None;
                match res {
                    Ok(Ok(rev)) => {
                        r.draft_resolutions.clear();
                        for res_item in &rev.saved_resolutions {
                            r.draft_resolutions
                                .insert(res_item.conflict_key.clone(), res_item.clone());
                        }
                        r.review = Some(rev);
                    }
                    Ok(Err(err)) | Err(err) => {
                        r.result_banner = Some((
                            Tone::Danger,
                            i18n::repair_result_scan_failed().into(),
                            vec![err],
                        ));
                    }
                }
            });
        },
    );
}

#[allow(
    clippy::cast_precision_loss,
    reason = "progress bar ratio only needs approximate f32 fraction"
)]
fn progress_frac(checked: usize, total: usize) -> Option<f32> {
    (total > 0).then(|| (checked as f32 / total as f32).clamp(0.0, 1.0))
}

pub(crate) fn copy_diagnostics<S: 'static>(
    s: &mut S,
    single_mod_id: Option<&str>,
    hooks: Hooks<S>,
) {
    let write = hooks.write;
    let st = write(s);
    let mods_slice: Vec<_> = match single_mod_id {
        Some(id) => st.mods.iter().filter(|m| m.mod_id == id).cloned().collect(),
        None => st.mods.clone(),
    };
    let json = format_diagnostics_json(
        st.game_build,
        st.overlay_state,
        &mods_slice,
        st.review.as_ref(),
    );
    let handle = (hooks.handle_of)(s);
    clipboard::copy_text(json, handle, move |app, res| {
        let r = write(app);
        match res {
            Ok(()) => {
                r.result_banner = Some((
                    Tone::Ok,
                    i18n::repair_diagnostics_copied().into(),
                    Vec::new(),
                ));
            }
            Err(err) => {
                r.result_banner = Some((
                    Tone::Danger,
                    i18n::repair_result_action_failed().into(),
                    vec![err],
                ));
            }
        }
    });
}

pub(crate) fn fix_all_safe_health<S: 'static>(s: &mut S, hooks: Hooks<S>) {
    run_folder_task(s, hooks, FolderOp::FixAllSafe);
}

pub(crate) fn fix_gameinfo_mount<S: 'static>(s: &mut S, hooks: Hooks<S>) {
    run_folder_task(s, hooks, FolderOp::FixMount);
}

pub(crate) fn clean_partials<S: 'static>(s: &mut S, hooks: Hooks<S>) {
    run_folder_task(s, hooks, FolderOp::CleanPartials);
}

fn quarantine_broken<S: 'static>(s: &mut S, hooks: Hooks<S>) {
    run_folder_task(s, hooks, FolderOp::QuarantineBroken);
}

pub(crate) fn restore_quarantined<S: 'static>(s: &mut S, name: String, hooks: Hooks<S>) {
    run_folder_task(s, hooks, FolderOp::RestoreQuarantined(name));
}

pub(crate) fn delete_quarantined<S: 'static>(s: &mut S, name: String, hooks: Hooks<S>) {
    run_folder_task(s, hooks, FolderOp::DeleteQuarantined(name));
}

fn restore_backup<S: 'static>(s: &mut S, name: String, hooks: Hooks<S>) {
    let write = hooks.write;
    if write(s).phase.is_scanning_or_busy() {
        return;
    }
    let Some(handle) = (hooks.handle_of)(s) else {
        return;
    };
    write(s).phase = RepairPhase::Busy;
    let on_changed = hooks.on_repair_changed;

    spawn_worker(
        "shiv-rune-restore-backup",
        move || -> Result<ActionResult, String> {
            let paths = locate_game().map_err(|e| e.to_string())?;
            let report = restore_backup_by_name_with(&paths, &name, game_running_here)
                .map_err(|e| e.to_string())?;
            Ok(ActionResult::Restored { report })
        },
        move |res| handle_action_result(&handle, res, on_changed, hooks),
    );
}

fn delete_backup<S: 'static>(s: &mut S, name: String, hooks: Hooks<S>) {
    run_folder_task(s, hooks, FolderOp::DeleteBackup(name));
}

pub(crate) fn open_backups_folder<S: 'static>(s: &mut S, hooks: Hooks<S>) {
    let write = hooks.write;
    let Some(handle) = (hooks.handle_of)(s) else {
        return;
    };
    spawn_worker(
        "shiv-rune-open-backups",
        || -> Result<(), String> {
            let paths = locate_game().map_err(|e| e.to_string())?;
            let dir = backups_dir(&paths);
            if !dir.is_dir() {
                std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
            }
            open_system_folder(&dir)
        },
        move |res| {
            if let Ok(Err(err)) | Err(err) = res {
                handle.update(move |app, _| {
                    write(app).result_banner = Some((
                        Tone::Danger,
                        i18n::repair_result_action_failed().into(),
                        vec![err],
                    ));
                });
            }
        },
    );
}

enum FolderOp {
    FixAllSafe,
    FixMount,
    CleanPartials,
    QuarantineBroken,
    RestoreQuarantined(String),
    DeleteQuarantined(String),
    DeleteBackup(String),
}

fn run_folder_task<S: 'static>(s: &mut S, hooks: Hooks<S>, op: FolderOp) {
    let write = hooks.write;
    if write(s).phase.is_scanning_or_busy() {
        return;
    }
    let Some(handle) = (hooks.handle_of)(s) else {
        return;
    };
    write(s).phase = RepairPhase::Busy;
    let on_changed = hooks.on_repair_changed;

    spawn_worker(
        "shiv-rune-health-op",
        move || -> Result<String, String> {
            let paths = locate_game().map_err(|e| e.to_string())?;
            match op {
                FolderOp::FixAllSafe => {
                    sync_shard_mounts(&paths).map_err(|e| e.to_string())?;
                    let rep = health::clean_partials_with(&paths, game_running_here)?;
                    Ok(i18n::repair_health_fixed_all_banner(
                        rep.removed_partials.len(),
                    ))
                }
                FolderOp::FixMount => {
                    sync_shard_mounts(&paths).map_err(|e| e.to_string())?;
                    Ok(i18n::repair_health_mount_fixed().into())
                }
                FolderOp::CleanPartials => {
                    let rep = health::clean_partials_with(&paths, game_running_here)?;
                    Ok(i18n::repair_health_cleaned_partials(
                        rep.removed_partials.len(),
                    ))
                }
                FolderOp::QuarantineBroken => {
                    let rep = health::quarantine_broken_vpks_with(&paths, game_running_here)?;
                    Ok(i18n::repair_health_quarantined_count(
                        rep.quarantined_files.len(),
                    ))
                }
                FolderOp::RestoreQuarantined(name) => {
                    health::restore_quarantined_with(&paths, &name, game_running_here)?;
                    Ok(i18n::repair_health_restored_file(&name))
                }
                FolderOp::DeleteQuarantined(name) => {
                    health::delete_quarantined_with(&paths, &name, game_running_here)?;
                    Ok(i18n::repair_health_deleted_file(&name))
                }
                FolderOp::DeleteBackup(name) => {
                    delete_backup_with(&paths, &name, game_running_here)
                        .map_err(|e| e.to_string())?;
                    Ok(i18n::repair_health_deleted_file(&name))
                }
            }
        },
        move |res| {
            handle.update(move |app, _| {
                let r = write(app);
                r.phase = RepairPhase::Idle;
                match res {
                    Ok(Ok(msg)) => {
                        r.result_banner = Some((Tone::Ok, msg.clone(), Vec::new()));
                        r.invalidate_signature();
                        r.clear_review();
                        on_changed(app, msg, Vec::new());
                        scan_if_needed(app, true, hooks);
                    }
                    Ok(Err(err)) | Err(err) => {
                        r.result_banner = Some((
                            Tone::Danger,
                            i18n::repair_result_action_failed().into(),
                            vec![err],
                        ));
                    }
                }
            });
        },
    );
}
