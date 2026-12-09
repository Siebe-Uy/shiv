//! Background install, GameBanana download, native registry, and installed-ID scan workers.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use rune::AppHandle;
use shiv_api::{
    Client, DownloadFile, GameBananaClient, ModDto, NativeListing, from_json_bytes,
    is_safe_basename, origin_allowed,
};
use shiv_app::game_locator::locate_game;
use shiv_app::runtime::spawn_worker;
use shiv_core::game;
use shiv_core::install::{InstallGuard, InstallMode, ModMeta, install_archives_with_cancel};
use shiv_core::registry::{AddedSource, DownloadTrust, check_download};
use shiv_core::sidecar;

use super::{ActiveInstall, DownloadPickerEntry, DownloadPickerModal, Hooks, PickerInstallMode};
use crate::activity::RetryTarget;
use crate::conflict::ConflictOffer;
use crate::i18n;
use crate::ui_kit::Tone;

pub(crate) fn refresh_installed_ids<S: 'static>(s: &mut S, hooks: Hooks<S>) {
    let Some(handle) = (hooks.handle_of)(s) else {
        return;
    };
    let write = hooks.write;
    spawn_worker(
        "shiv-rune-browse-installed",
        || -> (BTreeSet<String>, BTreeMap<String, BTreeSet<String>>) {
            let Ok(paths) = locate_game() else {
                return (BTreeSet::new(), BTreeMap::new());
            };
            let mut ids = BTreeSet::new();
            let mut files_by_id = BTreeMap::new();
            for m in sidecar::group_all_shards(&paths.addons) {
                if let Some(sc) = m.sidecar {
                    if let Some(files) = sc.files {
                        let set: BTreeSet<String> = files
                            .into_iter()
                            .map(|f| f.trim().to_owned())
                            .filter(|f| !f.is_empty())
                            .collect();
                        if !set.is_empty() {
                            files_by_id.insert(sc.mod_id.clone(), set);
                        }
                    }
                    ids.insert(sc.mod_id);
                }
            }
            (ids, files_by_id)
        },
        move |res| {
            let Ok((ids, files_by_id)) = res else {
                return;
            };
            handle.update(move |app, _| {
                let b = write(app);
                b.installed_ids = ids;
                b.installed_files_by_id = files_by_id;
                if let Some(id) = b.selected_id.clone()
                    && b.detail_tabs.installed_id.is_none()
                    && b.installed_ids.contains(&id)
                {
                    b.detail_tabs.installed_id = Some(id);
                }
            });
        },
    );
}

pub(crate) fn start_install<S: 'static>(s: &mut S, mod_id: String, hooks: Hooks<S>) {
    start_install_with_mode(s, mod_id, PickerInstallMode::Replace, hooks);
}

pub(crate) fn start_add_files<S: 'static>(s: &mut S, mod_id: String, hooks: Hooks<S>) {
    start_install_with_mode(s, mod_id, PickerInstallMode::Add, hooks);
}

/// Worker body: fetches mod downloads from Deadlock Mods API with GameBanana fallback.
fn fetch_downloads_with_fallback(
    api_base: &str,
    remote_id: &str,
    is_audio: bool,
) -> Result<Vec<DownloadFile>, String> {
    let client = Client::new(api_base);
    let allow_gb = api_base == crate::DEFAULT_API_URL;
    match client.downloads(remote_id) {
        Ok(files) if !files.is_empty() || !allow_gb => Ok(files),
        Ok(_) => GameBananaClient::default()
            .download_files(remote_id, is_audio)
            .or(Ok(Vec::new())),
        Err(err) => {
            if allow_gb {
                GameBananaClient::default()
                    .download_files(remote_id, is_audio)
                    .map_err(|_| err.to_string())
            } else {
                Err(err.to_string())
            }
        }
    }
}

fn start_install_with_mode<S: 'static>(
    s: &mut S,
    mod_id: String,
    mode: PickerInstallMode,
    hooks: Hooks<S>,
) {
    let read = hooks.read;
    let write = hooks.write;
    let write_act = hooks.write_activity;
    let Some(handle) = (hooks.handle_of)(s) else {
        return;
    };
    let Some(mod_dto) = read(s).find_mod(&mod_id).cloned() else {
        return;
    };
    if read(s).active_installs.contains_key(&mod_id) {
        return;
    }

    if let Some((source, listing)) = read(s).registry_listings.get(&mod_id).cloned() {
        start_registry_install(s, mod_dto, &source, listing, mode, hooks);
        return;
    }

    let api_base = (hooks.api_url)(s);
    let cancel = Arc::new(AtomicBool::new(false));
    write(s).active_installs.insert(
        mod_id.clone(),
        ActiveInstall {
            pct: 0,
            installing: true,
            file_step: None,
            cancel: Arc::clone(&cancel),
        },
    );
    write(s).banner = None;
    let _ = write_act;

    let remote_id = mod_dto.remote_id.clone();
    let is_audio = mod_dto.is_audio;
    let empty_name = mod_dto.name.clone();
    spawn_worker(
        "shiv-rune-mod-downloads",
        move || fetch_downloads_with_fallback(&api_base, &remote_id, is_audio),
        move |res| {
            handle.update(move |app, tx| {
                write(app).active_installs.remove(&mod_id);
                match res {
                    Ok(Ok(files)) if files.is_empty() => {
                        write(app).banner =
                            Some((Tone::Warn, i18n::browse_err_no_downloads(&empty_name)));
                    }
                    Ok(Ok(mut files)) if files.len() == 1 && mode == PickerInstallMode::Replace => {
                        if let Some(file) = files.pop() {
                            let entry = DownloadPickerEntry {
                                file,
                                sha256: None,
                                resolver: None,
                            };
                            download_and_install_files(
                                app,
                                mod_dto,
                                vec![entry],
                                mode,
                                None,
                                hooks,
                            );
                        }
                    }
                    Ok(Ok(files)) => {
                        let entries = files
                            .into_iter()
                            .map(|file| DownloadPickerEntry {
                                file,
                                sha256: None,
                                resolver: None,
                            })
                            .collect();
                        let st = write(app);
                        let installed_files = st
                            .installed_files_by_id
                            .get(&mod_dto.id)
                            .cloned()
                            .unwrap_or_default();
                        let already_installed = st.installed_ids.contains(&mod_dto.id);
                        st.download_picker = Some(DownloadPickerModal::new(
                            mod_dto.id,
                            mod_dto.name,
                            entries,
                            installed_files,
                            already_installed,
                            mode,
                            None,
                        ));
                        tx.focus("download-picker-scroll", false);
                    }
                    Ok(Err(err)) | Err(err) => {
                        write(app).banner = Some((Tone::Danger, err));
                    }
                }
            });
        },
    );
}

fn start_registry_install<S: 'static>(
    s: &mut S,
    mod_dto: ModDto,
    source: &AddedSource,
    listing: NativeListing,
    mode: PickerInstallMode,
    hooks: Hooks<S>,
) {
    let read = hooks.read;
    let write = hooks.write;
    if !listing.installable() {
        let msg = listing
            .problem
            .unwrap_or_else(|| i18n::browse_err_unavailable_from_source().to_owned());
        write(s).banner = Some((Tone::Warn, msg));
        return;
    }
    let Some(rel) = listing.release.clone() else {
        write(s).banner = Some((Tone::Warn, i18n::browse_err_no_release().into()));
        return;
    };
    if rel.artifacts.is_empty() {
        write(s).banner = Some((Tone::Warn, i18n::browse_err_no_artifacts().into()));
        return;
    }
    let entries: Vec<DownloadPickerEntry> = rel
        .artifacts
        .into_iter()
        .map(|art| DownloadPickerEntry {
            file: DownloadFile {
                url: art.download_url(),
                name: art.filename,
                size: art.size,
                md5_checksum: None,
            },
            sha256: art.sha256,
            resolver: art.resolver_url,
        })
        .collect();
    let allowed_origins = Some(source.download_origins.clone());
    if entries.len() == 1 && mode == PickerInstallMode::Replace {
        download_and_install_files(s, mod_dto, entries, mode, allowed_origins, hooks);
        return;
    }
    let installed_files = read(s)
        .installed_files_by_id
        .get(&mod_dto.id)
        .cloned()
        .unwrap_or_default();
    let already_installed = read(s).installed_ids.contains(&mod_dto.id);
    write(s).download_picker = Some(DownloadPickerModal::new(
        mod_dto.id,
        mod_dto.name,
        entries,
        installed_files,
        already_installed,
        mode,
        allowed_origins,
    ));
}

fn stage_filename(raw: &str) -> Result<&str, String> {
    if raw.is_empty() {
        Ok("mod.zip")
    } else if is_safe_basename(raw) {
        Ok(raw)
    } else {
        Err(i18n::browse_err_unsafe_filename().to_owned())
    }
}

/// Worker body: resolves a fresh download URL from an optional resolver endpoint.
fn resolved_url(
    client: &Client,
    entry: &DownloadPickerEntry,
    allowed_origins: Option<&[String]>,
) -> String {
    if let Some(res_url) = entry.resolver.as_deref()
        && let Some(origins) = allowed_origins
        && let Ok(bytes) = client.fetch_json_bytes(res_url)
        && let Ok(parsed) = from_json_bytes(&bytes)
        && let Some(fresh) = parsed.url
        && origin_allowed(&fresh, origins)
    {
        fresh
    } else {
        entry.file.url.clone()
    }
}

struct DownloadedBatch {
    archive_paths: Vec<PathBuf>,
    recorded_names: Vec<String>,
    any_unverified: bool,
}

struct InstallOutcome {
    unverified: bool,
    conflicts: Vec<(String, String)>,
    recorded_names: Vec<String>,
}

struct BatchStepCtx<'a, S: 'static> {
    client: &'a Client,
    tempdir: &'a std::path::Path,
    mod_id: &'a str,
    total_files: usize,
    all_known_total: Option<u64>,
    completed_bytes: u64,
    allowed_origins: Option<&'a [String]>,
    cancel: &'a Arc<AtomicBool>,
    handle: &'a AppHandle<S>,
    hooks: Hooks<S>,
}

#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss
)]
fn compute_batch_progress(
    idx: usize,
    total_files: usize,
    done: u64,
    tot: Option<u64>,
    completed_bytes: u64,
    all_known_total: Option<u64>,
) -> (u8, u64, Option<u64>) {
    if let Some(grand_total) = all_known_total {
        let overall_done = completed_bytes.saturating_add(done);
        let pct = ((overall_done as f64 / grand_total as f64) * 100.0)
            .round()
            .clamp(0.0, 100.0) as u8;
        (pct, overall_done, Some(grand_total))
    } else {
        let file_frac = tot
            .filter(|&t| t > 0)
            .map_or(0.0, |t| (done as f64 / t as f64).clamp(0.0, 1.0));
        let pct = (((idx as f64 + file_frac) / total_files as f64) * 100.0)
            .round()
            .clamp(0.0, 100.0) as u8;
        (pct, done, tot)
    }
}

/// Worker body: downloads and checksum-verifies one archive inside a batch.
fn download_one_entry_blocking<S: 'static>(
    ctx: &BatchStepCtx<'_, S>,
    idx: usize,
    entry: &DownloadPickerEntry,
    safe_name: &str,
) -> Result<(PathBuf, String, bool, u64), String> {
    let write = ctx.hooks.write;
    let write_act = ctx.hooks.write_activity;
    let sub = ctx.tempdir.join(format!("{idx:04}"));
    std::fs::create_dir_all(&sub).map_err(|e| e.to_string())?;
    let dest = sub.join(safe_name);
    let url = resolved_url(ctx.client, entry, ctx.allowed_origins);
    let h = ctx.handle.clone();
    let mid = ctx.mod_id.to_owned();
    let known_total = entry.file.size.filter(|&s| s > 0);
    let mut last_pct: Option<u8> = None;
    let mut last_emit: Option<Instant> = None;
    let step = (ctx.total_files > 1).then_some((idx + 1, ctx.total_files));
    let completed_bytes = ctx.completed_bytes;
    let all_known_total = ctx.all_known_total;
    let total_files = ctx.total_files;

    ctx.client
        .fetch_cancellable(
            &url,
            &dest,
            ctx.cancel,
            move |done, total| {
                let tot = total.or(known_total);
                let (pct, act_done, act_tot) = compute_batch_progress(
                    idx,
                    total_files,
                    done,
                    tot,
                    completed_bytes,
                    all_known_total,
                );
                let finished = tot.is_some_and(|t| t > 0 && done >= t);
                if last_pct == Some(pct)
                    && !finished
                    && last_emit.is_some_and(|t| t.elapsed() < Duration::from_millis(100))
                {
                    return;
                }
                last_pct = Some(pct);
                last_emit = Some(Instant::now());
                let m2 = mid.clone();
                h.update(move |app, _| {
                    if let Some(inst) = write(app).active_installs.get_mut(&m2) {
                        inst.pct = pct;
                        inst.file_step = step;
                    }
                    write_act(app).update_progress(&m2, act_done, act_tot);
                });
            },
            ctx.allowed_origins,
        )
        .map_err(|e| e.to_string())?;

    let trust = check_download(
        &dest,
        entry.sha256.as_deref(),
        entry.file.md5_checksum.as_deref(),
    )
    .map_err(|e| e.to_string())?;
    let file_bytes = std::fs::metadata(&dest)
        .map(|m| m.len())
        .ok()
        .or(known_total)
        .unwrap_or(0);
    let recorded = entry.file.name.trim();
    let recorded_name = if recorded.is_empty() {
        safe_name.to_owned()
    } else {
        recorded.to_owned()
    };
    Ok((
        dest,
        recorded_name,
        trust == DownloadTrust::Unverified,
        file_bytes,
    ))
}

/// Worker body: downloads and checksum-verifies every selected archive into `tempdir`.
#[allow(clippy::too_many_arguments)]
fn download_batch_blocking<S: 'static>(
    client: &Client,
    tempdir: &std::path::Path,
    mod_id: &str,
    entries: &[DownloadPickerEntry],
    safe_names: &[String],
    allowed_origins: Option<&[String]>,
    cancel: &Arc<AtomicBool>,
    handle: &AppHandle<S>,
    hooks: Hooks<S>,
) -> Result<DownloadedBatch, String> {
    let total_files = entries.len();
    let all_known_total = entries
        .iter()
        .all(|e| e.file.size.is_some_and(|s| s > 0))
        .then(|| {
            entries
                .iter()
                .filter_map(|e| e.file.size)
                .fold(0_u64, u64::saturating_add)
        })
        .filter(|&s| s > 0);

    let mut archive_paths = Vec::with_capacity(total_files);
    let mut recorded_names = Vec::with_capacity(total_files);
    let mut any_unverified = false;
    let mut ctx = BatchStepCtx {
        client,
        tempdir,
        mod_id,
        total_files,
        all_known_total,
        completed_bytes: 0,
        allowed_origins,
        cancel,
        handle,
        hooks,
    };

    for (idx, (entry, safe_name)) in entries.iter().zip(safe_names).enumerate() {
        if cancel.load(std::sync::atomic::Ordering::Relaxed) {
            return Err("Cancelled".to_owned());
        }
        let (dest, recorded_name, unverified, file_bytes) =
            download_one_entry_blocking(&ctx, idx, entry, safe_name)?;
        any_unverified |= unverified;
        ctx.completed_bytes = ctx.completed_bytes.saturating_add(file_bytes);
        archive_paths.push(dest);
        recorded_names.push(recorded_name);
    }

    Ok(DownloadedBatch {
        archive_paths,
        recorded_names,
        any_unverified,
    })
}

/// Worker body: downloads and installs one or more selected mod archives on a background thread.
#[allow(clippy::too_many_arguments)]
fn run_download_install_blocking<S: 'static>(
    api_base: &str,
    mod_dto: &ModDto,
    entries: &[DownloadPickerEntry],
    mode: PickerInstallMode,
    allowed_origins: Option<&[String]>,
    cancel: &Arc<AtomicBool>,
    handle: &AppHandle<S>,
    hooks: Hooks<S>,
) -> Result<InstallOutcome, String> {
    let write = hooks.write;
    let write_act = hooks.write_activity;
    if entries.is_empty() {
        return Err(i18n::browse_err_no_downloads(&mod_dto.name));
    }
    let safe_names: Vec<String> = entries
        .iter()
        .map(|entry| stage_filename(&entry.file.name).map(str::to_owned))
        .collect::<Result<Vec<_>, _>>()?;

    let paths = locate_game().map_err(|e| e.to_string())?;
    if game::running_at(&paths.root) {
        return Err(i18n::browse_err_close_game_install().into());
    }
    let client = Client::new(api_base);
    let tempdir = tempfile::tempdir().map_err(|e| e.to_string())?;
    let batch = download_batch_blocking(
        &client,
        tempdir.path(),
        &mod_dto.id,
        entries,
        &safe_names,
        allowed_origins,
        cancel,
        handle,
        hooks,
    )?;

    let h_inst = handle.clone();
    let m_inst = mod_dto.id.clone();
    h_inst.update(move |app, _| {
        if let Some(inst) = write(app).active_installs.get_mut(&m_inst) {
            inst.installing = true;
            inst.file_step = None;
        }
        write_act(app).mark_installing(&m_inst);
    });

    let meta = ModMeta {
        mod_id: mod_dto.id.clone(),
        name: mod_dto.name.clone(),
        version: mod_dto.version().map(ToOwned::to_owned),
        version_label: mod_dto.version().map(ToOwned::to_owned),
        thumbnail_url: mod_dto.effective_thumbnail_url().map(ToOwned::to_owned),
        nsfw: mod_dto.is_nsfw,
        hero: mod_dto.hero.clone(),
        category: mod_dto.category.clone(),
    };
    let core_mode = match mode {
        PickerInstallMode::Replace => InstallMode::Replace,
        PickerInstallMode::Add => InstallMode::Append,
    };
    let guard = InstallGuard::acquire(&paths.addons).map_err(|e| e.to_string())?;
    let sc = install_archives_with_cancel(
        &batch.archive_paths,
        meta,
        core_mode,
        &paths,
        || game::running_at(&paths.root),
        cancel,
        guard.permit(),
    )
    .map_err(|e| e.to_string())?;

    let _ = sidecar::record_files(
        &paths.addons,
        &sc.mod_id,
        &batch.recorded_names,
        core_mode == InstallMode::Append,
    );
    if batch.any_unverified {
        let _ = sidecar::mark_unverified(&paths.addons, &sc.mod_id);
    }

    let conflicts = if mod_dto.hero.is_some() {
        let g = sidecar::group_all_shards(&paths.addons);
        sidecar::conflicts_with(&g, &sc.mod_id, |_| None)
    } else {
        Vec::new()
    };
    Ok(InstallOutcome {
        unverified: batch.any_unverified,
        conflicts,
        recorded_names: batch.recorded_names,
    })
}

fn apply_install_result<S: 'static>(
    app: &mut S,
    mod_dto_done: ModDto,
    mode: PickerInstallMode,
    res: Result<Result<InstallOutcome, String>, String>,
    hooks: Hooks<S>,
) {
    let write = hooks.write;
    let write_act = hooks.write_activity;
    let write_conf = hooks.write_conflict;
    write(app).active_installs.remove(&mod_dto_done.id);
    match res {
        Ok(Ok(outcome)) => {
            let b = write(app);
            b.installed_ids.insert(mod_dto_done.id.clone());
            let entry = b
                .installed_files_by_id
                .entry(mod_dto_done.id.clone())
                .or_default();
            if mode == PickerInstallMode::Replace {
                entry.clear();
            }
            for name in outcome.recorded_names {
                entry.insert(name);
            }
            if b.selected_id.as_deref() == Some(mod_dto_done.id.as_str()) {
                b.detail_tabs.installed_id = Some(mod_dto_done.id.clone());
            }
            write_act(app).finish_transfer_ok(
                &mod_dto_done.id,
                shiv_core::activity::ActivityKind::Installed,
                if outcome.unverified {
                    i18n::browse_status_installed_unverified().to_owned()
                } else {
                    i18n::browse_status_installed_cleanly().to_owned()
                },
                None,
                mod_dto_done.version().map(ToOwned::to_owned),
                Some(mod_dto_done.id.clone()),
                None,
            );
            if !outcome.conflicts.is_empty() {
                write_conf(app).queue_offer(ConflictOffer {
                    new_id: mod_dto_done.id,
                    new_name: mod_dto_done.name,
                    enable_id: None,
                    conflicts: outcome.conflicts,
                });
            }
            (hooks.on_installed_changed)(app);
        }
        Ok(Err(err)) | Err(err) => {
            let cancelled = err == "Cancelled";
            write_act(app).finish_transfer_failed(&mod_dto_done.id, cancelled, err.clone());
            if !cancelled {
                write(app).banner = Some((Tone::Danger, err));
            }
        }
    }
}

pub(super) fn download_and_install_files<S: 'static>(
    s: &mut S,
    mod_dto: ModDto,
    entries: Vec<DownloadPickerEntry>,
    mode: PickerInstallMode,
    allowed_origins: Option<Vec<String>>,
    hooks: Hooks<S>,
) {
    if entries.is_empty() {
        return;
    }
    let write = hooks.write;
    let write_act = hooks.write_activity;
    let Some(handle) = (hooks.handle_of)(s) else {
        return;
    };

    let cancel = Arc::new(AtomicBool::new(false));
    let mod_id = mod_dto.id.clone();
    let file_step = (entries.len() > 1).then_some((1, entries.len()));
    write(s).active_installs.insert(
        mod_id.clone(),
        ActiveInstall {
            pct: 0,
            installing: false,
            file_step,
            cancel: Arc::clone(&cancel),
        },
    );
    write(s).download_picker = None;
    write_act(s).start_transfer(
        mod_id.clone(),
        mod_dto.name.clone(),
        i18n::installing_label(),
        Some(i18n::nav_browse().into()),
        RetryTarget::Browse,
    );

    let mod_dto_work = mod_dto.clone();
    let mod_dto_done = mod_dto;
    let api_base = (hooks.api_url)(s);
    let ui_h = handle.clone();

    spawn_worker(
        "shiv-rune-mod-install",
        move || {
            run_download_install_blocking(
                &api_base,
                &mod_dto_work,
                &entries,
                mode,
                allowed_origins.as_deref(),
                &cancel,
                &handle,
                hooks,
            )
        },
        move |res| {
            ui_h.update(move |app, _| {
                apply_install_result(app, mod_dto_done, mode, res, hooks);
            });
        },
    );
}

#[cfg(test)]
mod tests {
    use super::stage_filename;

    #[test]
    fn stage_filename_accepts_safe_basenames_and_empty_fallback() {
        assert_eq!(stage_filename(""), Ok("mod.zip"));
        assert_eq!(stage_filename("cool_mod.zip"), Ok("cool_mod.zip"));
    }

    #[test]
    fn stage_filename_rejects_traversal_and_unsafe_paths() {
        for bad in [
            "../victim.zip",
            "/etc/passwd",
            "sub/file.zip",
            "sub\\file.zip",
            "..",
            ".",
            "bad\0name.zip",
        ] {
            assert!(
                stage_filename(bad).is_err(),
                "expected `{bad}` to be rejected"
            );
        }
    }
}
