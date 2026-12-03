//! Background install, GameBanana download, native registry, and installed-ID scan workers.

use std::collections::BTreeSet;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use rune::AppHandle;
use shiv_api::{
    Client, DownloadFile, ModDto, NativeListing, from_json_bytes, is_safe_basename, origin_allowed,
};
use shiv_app::game_locator::locate_game;
use shiv_app::runtime::spawn_worker;
use shiv_core::game;
use shiv_core::install::{InstallGuard, ModMeta, install_with_cancel};
use shiv_core::registry::{AddedSource, DownloadTrust, check_download};
use shiv_core::sidecar;

use super::{ActiveInstall, DownloadPickerModal, Hooks};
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
        || -> BTreeSet<String> {
            let Ok(paths) = locate_game() else {
                return BTreeSet::new();
            };
            sidecar::group(&paths.addons)
                .into_iter()
                .filter_map(|m| m.sidecar.map(|sc| sc.mod_id))
                .collect()
        },
        move |res| {
            let Ok(ids) = res else {
                return;
            };
            handle.update(move |app, _| {
                let b = write(app);
                b.installed_ids = ids;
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
        start_registry_install(s, mod_dto, &source, listing, hooks);
        return;
    }

    let api_base = (hooks.api_url)(s);
    let cancel = Arc::new(AtomicBool::new(false));
    write(s).active_installs.insert(
        mod_id.clone(),
        ActiveInstall {
            pct: 0,
            installing: true,
            cancel: Arc::clone(&cancel),
        },
    );
    write(s).banner = None;
    let _ = write_act;

    let remote_id = mod_dto.remote_id.clone();
    let empty_name = mod_dto.name.clone();
    spawn_worker(
        "shiv-rune-mod-downloads",
        move || {
            let client = Client::new(&api_base);
            client.downloads(&remote_id).map_err(|e| e.to_string())
        },
        move |res| {
            handle.update(move |app, _| {
                write(app).active_installs.remove(&mod_id);
                match res {
                    Ok(Ok(files)) if files.is_empty() => {
                        write(app).banner =
                            Some((Tone::Warn, i18n::browse_err_no_downloads(&empty_name)));
                    }
                    Ok(Ok(mut files)) if files.len() == 1 => {
                        if let Some(file) = files.pop() {
                            download_and_install_file(app, mod_dto, file, None, None, None, hooks);
                        }
                    }
                    Ok(Ok(files)) => {
                        write(app).download_picker = Some(DownloadPickerModal {
                            mod_id: mod_dto.id,
                            mod_name: mod_dto.name,
                            files,
                        });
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
    hooks: Hooks<S>,
) {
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
    let Some(art) = rel.artifacts.first().cloned() else {
        write(s).banner = Some((Tone::Warn, i18n::browse_err_no_artifacts().into()));
        return;
    };
    let file = DownloadFile {
        url: art.download_url(),
        name: art.filename.clone(),
        size: art.size,
        md5_checksum: None,
    };
    let allowed_origins = Some(source.download_origins.clone());
    download_and_install_file(
        s,
        mod_dto,
        file,
        art.sha256,
        art.resolver_url,
        allowed_origins,
        hooks,
    );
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

/// Worker body: downloads and installs a mod archive on a background thread.
#[allow(clippy::too_many_arguments)]
fn run_download_install_blocking<S: 'static>(
    api_base: &str,
    mod_dto: &ModDto,
    file: &DownloadFile,
    sha256: Option<&str>,
    resolver: Option<String>,
    allowed_origins: Option<&[String]>,
    cancel: &Arc<AtomicBool>,
    handle: &AppHandle<S>,
    hooks: Hooks<S>,
) -> Result<(bool, Vec<(String, String)>), String> {
    let write = hooks.write;
    let write_act = hooks.write_activity;
    let paths = locate_game().map_err(|e| e.to_string())?;
    if game::running_at(&paths.root) {
        return Err(i18n::browse_err_close_game_install().into());
    }
    let client = Client::new(api_base);
    let mut url = file.url.clone();
    if let Some(res_url) = resolver
        && let Some(origins) = allowed_origins
        && let Ok(bytes) = client.fetch_json_bytes(&res_url)
        && let Ok(parsed) = from_json_bytes(&bytes)
        && let Some(fresh) = parsed.url
        && origin_allowed(&fresh, origins)
    {
        url = fresh;
    }
    let tempdir = tempfile::tempdir().map_err(|e| e.to_string())?;
    let safe_name = stage_filename(&file.name)?;
    let dest = tempdir.path().join(safe_name);

    let h = handle.clone();
    let mid = mod_dto.id.clone();
    let known_total = file.size.filter(|&s| s > 0);
    let mut last_pct: Option<u8> = None;
    let mut last_emit: Option<Instant> = None;
    client
        .fetch_cancellable(
            &url,
            &dest,
            cancel,
            move |done, total| {
                let tot = total.or(known_total);
                #[allow(
                    clippy::cast_possible_truncation,
                    clippy::cast_precision_loss,
                    clippy::cast_sign_loss
                )]
                let pct = tot.filter(|&t| t > 0).map_or(0, |t| {
                    ((done as f64 / t as f64) * 100.0).round().clamp(0.0, 100.0) as u8
                });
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
                    }
                    write_act(app).update_progress(&m2, done, tot);
                });
            },
            allowed_origins,
        )
        .map_err(|e| e.to_string())?;

    let trust =
        check_download(&dest, sha256, file.md5_checksum.as_deref()).map_err(|e| e.to_string())?;

    let h_inst = handle.clone();
    let m_inst = mod_dto.id.clone();
    h_inst.update(move |app, _| {
        if let Some(inst) = write(app).active_installs.get_mut(&m_inst) {
            inst.installing = true;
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
    let guard = InstallGuard::acquire(&paths.addons).map_err(|e| e.to_string())?;
    let sc = install_with_cancel(
        &dest,
        meta,
        &paths,
        || game::running_at(&paths.root),
        cancel,
        guard.permit(),
    )
    .map_err(|e| e.to_string())?;

    if trust == DownloadTrust::Unverified {
        let _ = sidecar::mark_unverified(&paths.addons, &sc.mod_id);
    }

    let conflicts = if mod_dto.hero.is_some() {
        let g = sidecar::group(&paths.addons);
        sidecar::conflicts_with(&g, &sc.mod_id, |_| None)
    } else {
        Vec::new()
    };
    Ok((trust == DownloadTrust::Unverified, conflicts))
}

pub(super) fn download_and_install_file<S: 'static>(
    s: &mut S,
    mod_dto: ModDto,
    file: DownloadFile,
    sha256: Option<String>,
    resolver: Option<String>,
    allowed_origins: Option<Vec<String>>,
    hooks: Hooks<S>,
) {
    let write = hooks.write;
    let write_act = hooks.write_activity;
    let write_conf = hooks.write_conflict;
    let Some(handle) = (hooks.handle_of)(s) else {
        return;
    };

    let cancel = Arc::new(AtomicBool::new(false));
    let mod_id = mod_dto.id.clone();
    write(s).active_installs.insert(
        mod_id.clone(),
        ActiveInstall {
            pct: 0,
            installing: false,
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
    let on_changed = hooks.on_installed_changed;

    spawn_worker(
        "shiv-rune-mod-install",
        move || {
            run_download_install_blocking(
                &api_base,
                &mod_dto_work,
                &file,
                sha256.as_deref(),
                resolver,
                allowed_origins.as_deref(),
                &cancel,
                &handle,
                hooks,
            )
        },
        move |res| {
            ui_h.update(move |app, _| {
                write(app).active_installs.remove(&mod_dto_done.id);
                match res {
                    Ok(Ok((unverified, conflicts))) => {
                        write(app).installed_ids.insert(mod_dto_done.id.clone());
                        write_act(app).finish_transfer_ok(
                            &mod_dto_done.id,
                            shiv_core::activity::ActivityKind::Installed,
                            if unverified {
                                i18n::browse_status_installed_unverified().to_owned()
                            } else {
                                i18n::browse_status_installed_cleanly().to_owned()
                            },
                            None,
                            mod_dto_done.version().map(ToOwned::to_owned),
                            Some(mod_dto_done.id.clone()),
                            None,
                        );
                        if !conflicts.is_empty() {
                            write_conf(app).queue_offer(ConflictOffer {
                                new_id: mod_dto_done.id,
                                new_name: mod_dto_done.name,
                                enable_id: None,
                                conflicts,
                            });
                        }
                        on_changed(app);
                    }
                    Ok(Err(err)) | Err(err) => {
                        let cancelled = err == "Cancelled";
                        write_act(app).finish_transfer_failed(
                            &mod_dto_done.id,
                            cancelled,
                            err.clone(),
                        );
                        if !cancelled {
                            write(app).banner = Some((Tone::Danger, err));
                        }
                    }
                }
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
