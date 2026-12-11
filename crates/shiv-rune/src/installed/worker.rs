//! Background reload, install, toggle, bulk actions, drag-and-drop reorder apply,
//! GameBanana linking, edit, restore, and drop workers.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use rune::AppHandle;
use shiv_api::{Client, DeadlockerClient, GameBananaClient, ModDto};
use shiv_app::game_locator::locate_game;
use shiv_app::link_target::{self, LinkTarget};
use shiv_app::runtime::spawn_worker;
use shiv_core::addons;
use shiv_core::complock;
use shiv_core::game;
use shiv_core::install::{
    Inspected, InstallGuard, UpdateMatch, find_update_target, inspect, install_local_with_cancel,
    replace_local_with, uninstall_with,
};
use shiv_core::registry::Registry;
use shiv_core::reset::{Backup, latest_backup, restore_previous};
use shiv_core::sidecar::{self, InstalledMod, LinkMeta, Move};
use shiv_core::vpk_inspect::{self, ConflictReport};
use shiv_repair::{OverlayState, overlay_state};

use super::{Hooks, RestoreModal, RowItem, UpdateFileModal, build_row_item};
use crate::activity::RetryTarget;
use crate::conflict::ConflictOffer;
use crate::i18n;
use crate::ui_kit::Tone;

type ReloadPayload = (
    PathBuf,
    Vec<InstalledMod>,
    Vec<RowItem>,
    bool,
    ConflictReport,
);
type BulkRemoveResult = (Vec<(String, String, String)>, Option<String>);

pub(crate) fn reload<S: 'static>(s: &mut S, refresh_pack: bool, hooks: Hooks<S>) {
    let write = hooks.write;
    let Some(handle) = (hooks.handle_of)(s) else {
        return;
    };
    let catalog = (hooks.catalog_snapshot)(s);
    let pack_store = (hooks.pack_store)(s);
    let pack = pack_store.current();
    let st = write(s);
    if st.load_phase.is_loading() {
        return;
    }
    st.load_phase = super::InstalledLoadPhase::Loading;

    if refresh_pack {
        (hooks.refresh_pack)(s, true);
    }

    spawn_worker(
        "shiv-rune-installed-load",
        move || -> Result<ReloadPayload, String> {
            let paths = locate_game().map_err(|e| e.to_string())?;
            let grouped = sidecar::group_all_shards(&paths.addons);
            let reg_sources = Registry::load(&paths).map_or_default(|r| r.sources().to_vec());
            let stale = overlay_state(&paths) == OverlayState::Stale;
            let conflicts = vpk_inspect::scan_conflicts(&paths.addons);

            let mut rows = Vec::with_capacity(grouped.len());
            for (idx, m) in grouped.iter().enumerate() {
                let row_item = build_row_item(m, idx, &paths.addons, &catalog, &reg_sources, &pack);
                rows.push(row_item);
            }
            Ok((paths.addons, grouped, rows, stale, conflicts))
        },
        move |res| {
            handle.update(move |app, _| {
                let st = write(app);
                match res {
                    Ok(Ok((addons_dir, raw, rows, stale, conflicts))) => {
                        st.load_phase = super::InstalledLoadPhase::Idle;
                        st.repair_stale = stale;
                        st.set_rows(rows, raw, addons_dir);
                        st.set_conflicts(conflicts);
                    }
                    Ok(Err(err)) | Err(err) => {
                        st.load_phase = super::InstalledLoadPhase::Error(err);
                    }
                }
            });
        },
    );
}

pub(super) fn inspect_complock_facts(
    m: &InstalledMod,
    sc: Option<&sidecar::Sidecar>,
) -> (Option<String>, Option<complock::BuilderPak>) {
    let mut complock_title = None;
    let mut builder_pak = None;
    for v in &m.vpks {
        let info = complock::inspect_vpk(&v.file, sc);
        if complock_title.is_none()
            && let Some(ident) = info.identity
        {
            complock_title = Some(ident.title);
        }
        if builder_pak.is_none() && info.builder_pak.is_some() {
            builder_pak = info.builder_pak;
        }
        if complock_title.is_some() && builder_pak.is_some() {
            break;
        }
    }
    (complock_title, builder_pak)
}

pub(crate) fn toggle_mod<S: 'static>(s: &mut S, mod_id: String, hooks: Hooks<S>) {
    let write = hooks.write;
    let write_conf = hooks.write_conflict;
    let Some(handle) = (hooks.handle_of)(s) else {
        return;
    };
    let catalog = (hooks.catalog_snapshot)(s);
    let st = write(s);
    let Some(idx) = st.index_of(&mod_id) else {
        return;
    };
    let row_item = st.rows[idx].clone();
    let target_enable = !row_item.enabled;
    let raw_match = st.raw_mods.get(idx).cloned();
    let Some(installed) = raw_match else {
        return;
    };

    if target_enable && row_item.managed {
        let conflicting = sidecar::conflicts_with(&st.raw_mods, &mod_id, |mid| {
            catalog
                .iter()
                .find(|c| c.id == mid)
                .map(|c| (c.hero.clone(), c.category.clone()))
        });
        if !conflicting.is_empty() {
            write_conf(s).queue_offer(ConflictOffer {
                new_id: mod_id,
                new_name: row_item.name,
                enable_id: Some(
                    installed
                        .sidecar
                        .as_ref()
                        .map_or_else(String::new, |s| s.mod_id.clone()),
                ),
                conflicts: conflicting,
            });
            return;
        }
    }

    let on_changed = hooks.on_mods_changed;
    spawn_worker(
        "shiv-rune-mod-toggle",
        move || -> Result<(), String> {
            let paths = locate_game().map_err(|e| e.to_string())?;
            if game::running_at(&paths.root) {
                return Err(i18n::installed_err_close_game_toggle().into());
            }
            for vpk in &installed.vpks {
                addons::set_enabled(vpk, target_enable).map_err(|e| e.to_string())?;
            }
            Ok(())
        },
        move |res| {
            handle.update(move |app, _| {
                if let Ok(Err(err)) | Err(err) = res {
                    write(app).banner = Some((Tone::Danger, err));
                }
                on_changed(app);
                reload(app, false, hooks);
            });
        },
    );
}

pub(super) fn run_bulk_set_enabled<S: 'static>(s: &mut S, enable: bool, hooks: Hooks<S>) {
    let write = hooks.write;
    let Some(handle) = (hooks.handle_of)(s) else {
        return;
    };
    let st = write(s);
    if st.bulk_busy {
        return;
    }
    let targets: Vec<(String, InstalledMod)> = st
        .selected_ids
        .iter()
        .filter_map(|id| {
            let idx = st.index_of(id)?;
            let raw = st.raw_mods.get(idx)?;
            (raw.is_enabled() != enable).then(|| (id.clone(), raw.clone()))
        })
        .collect();
    if targets.is_empty() {
        return;
    }
    st.bulk_busy = true;
    let on_changed = hooks.on_mods_changed;

    spawn_worker(
        "shiv-rune-bulk-toggle",
        move || -> Result<(Vec<String>, Option<String>), String> {
            let paths = locate_game().map_err(|e| e.to_string())?;
            if game::running_at(&paths.root) {
                return Err(i18n::installed_err_close_game_toggle().into());
            }
            let mut done = Vec::with_capacity(targets.len());
            let mut first_err: Option<String> = None;
            for (id, installed) in targets {
                let mut ok = true;
                for vpk in &installed.vpks {
                    if let Err(err) = addons::set_enabled(vpk, enable) {
                        if first_err.is_none() {
                            first_err = Some(err.to_string());
                        }
                        ok = false;
                        break;
                    }
                }
                if ok {
                    done.push(id);
                }
            }
            Ok((done, first_err))
        },
        move |res| {
            handle.update(move |app, _| {
                let st = write(app);
                st.bulk_busy = false;
                match res {
                    Ok(Ok((done, first_err))) => {
                        for id in &done {
                            st.selected_ids.remove(id);
                        }
                        if let Some(err) = first_err {
                            st.banner = Some((Tone::Danger, err));
                        } else if !done.is_empty() {
                            let msg = if enable {
                                i18n::installed_bulk_enabled_done(done.len())
                            } else {
                                i18n::installed_bulk_disabled_done(done.len())
                            };
                            st.banner = Some((Tone::Ok, msg));
                        }
                        on_changed(app);
                    }
                    Ok(Err(err)) | Err(err) => {
                        st.banner = Some((Tone::Danger, err));
                    }
                }
                reload(app, false, hooks);
            });
        },
    );
}

pub(super) fn run_delete_confirmed<S: 'static>(s: &mut S, hooks: Hooks<S>) {
    let write = hooks.write;
    let write_act = hooks.write_activity;
    let Some(handle) = (hooks.handle_of)(s) else {
        return;
    };
    let st = write(s);
    if st.bulk_busy {
        return;
    }
    let Some(modal) = st.delete_confirm_modal_mut() else {
        return;
    };
    if modal.busy {
        return;
    }
    let ids: Vec<String> = modal.targets.iter().map(|(id, _)| id.clone()).collect();
    modal.busy = true;
    st.bulk_busy = true;

    let targets: Vec<(String, String, String, InstalledMod)> = ids
        .into_iter()
        .filter_map(|id| {
            let idx = st.index_of(&id)?;
            let raw = st.raw_mods.get(idx)?.clone();
            let row = st.rows.get(idx)?;
            Some((id, row.name.clone(), row.source_label.clone(), raw))
        })
        .collect();
    if targets.is_empty() {
        st.close_modal();
        st.bulk_busy = false;
        return;
    }
    let on_changed = hooks.on_mods_changed;

    spawn_worker(
        "shiv-rune-bulk-uninstall",
        move || -> Result<BulkRemoveResult, String> {
            let paths = locate_game().map_err(|e| e.to_string())?;
            let guard = InstallGuard::acquire(&paths.addons).map_err(|e| e.to_string())?;
            let mut removed = Vec::with_capacity(targets.len());
            let mut first_err: Option<String> = None;
            for (id, title, src, raw_mod) in targets {
                match uninstall_with(&raw_mod, || game::running_at(&paths.root), guard.permit()) {
                    Ok(()) => removed.push((id, title, src)),
                    Err(err) => {
                        if first_err.is_none() {
                            first_err = Some(err.to_string());
                        }
                    }
                }
            }
            Ok((removed, first_err))
        },
        move |res| {
            handle.update(move |app, _| {
                let st = write(app);
                st.close_modal();
                st.bulk_busy = false;
                match res {
                    Ok(Ok((removed, first_err))) => {
                        let count = removed.len();
                        for (id, _, _) in &removed {
                            st.selected_ids.remove(id);
                        }
                        if let Some(err) = first_err {
                            st.banner = Some((Tone::Danger, err));
                        } else if count > 0 {
                            st.banner = Some((Tone::Ok, i18n::installed_bulk_deleted_done(count)));
                        }
                        for (mod_id, title, src) in removed {
                            write_act(app).record_entry(
                                shiv_core::activity::ActivityKind::Removed,
                                title,
                                i18n::installed_status_uninstalled().to_owned(),
                                None,
                                None,
                                Some(src),
                                Some(mod_id),
                                None,
                            );
                        }
                        if count > 0 {
                            on_changed(app);
                        }
                    }
                    Ok(Err(err)) | Err(err) => {
                        st.banner = Some((Tone::Danger, err));
                    }
                }
                reload(app, false, hooks);
            });
        },
    );
}

pub(crate) fn move_order<S: 'static>(s: &mut S, mod_id: &str, mv: Move, hooks: Hooks<S>) {
    let write = hooks.write;
    let Some(handle) = (hooks.handle_of)(s) else {
        return;
    };
    let st = write(s);
    let Some(idx) = st.index_of(mod_id) else {
        return;
    };
    let raw_mods = st.raw_mods.clone();
    let on_changed = hooks.on_mods_changed;

    spawn_worker(
        "shiv-rune-mod-move",
        move || -> Result<(), String> {
            let paths = locate_game().map_err(|e| e.to_string())?;
            if game::running_at(&paths.root) {
                return Err(i18n::installed_err_close_game_order().into());
            }
            let guard = InstallGuard::acquire(&paths.addons).map_err(|e| e.to_string())?;
            sidecar::move_mod(&paths.addons, &raw_mods, idx, mv, guard.permit())
                .map_err(|e| e.to_string())
        },
        move |res| {
            handle.update(move |app, _| {
                if let Ok(Err(err)) | Err(err) = res {
                    write(app).banner = Some((Tone::Danger, err));
                }
                on_changed(app);
                reload(app, false, hooks);
            });
        },
    );
}

pub(super) fn apply_reorder_modal<S: 'static>(s: &mut S, hooks: Hooks<S>) {
    let write = hooks.write;
    let Some(handle) = (hooks.handle_of)(s) else {
        return;
    };
    let st = write(s);
    let raw_mods = st.raw_mods.clone();
    let Some(modal) = st.reorder_modal_mut() else {
        return;
    };
    if modal.busy || !modal.has_changes() {
        return;
    }
    let desired_indices = modal.desired_indices();
    let pinned_paks: BTreeMap<usize, Vec<u32>> = modal.pinned_paks();
    let lock_changes = modal.lock_changes();
    let has_renames = !modal.previews.is_empty();
    modal.busy = true;
    modal.error = None;
    let on_changed = hooks.on_mods_changed;

    spawn_worker(
        "shiv-rune-reorder-apply",
        move || -> Result<(), String> {
            let paths = locate_game().map_err(|e| e.to_string())?;
            if game::running_at(&paths.root) {
                return Err(i18n::installed_err_close_game_order().into());
            }
            let guard = InstallGuard::acquire(&paths.addons).map_err(|e| e.to_string())?;
            if has_renames {
                sidecar::apply_reorder(
                    &paths.addons,
                    &raw_mods,
                    &desired_indices,
                    &pinned_paks,
                    guard.permit(),
                )
                .map_err(|e| e.to_string())?;
            }
            for (mod_id, pref) in lock_changes {
                let shard_dir = sidecar::find_mod_dir(&paths.addons, &mod_id);
                sidecar::set_position_locked(&shard_dir, &mod_id, pref)
                    .map_err(|e| e.to_string())?;
            }
            Ok(())
        },
        move |res| {
            handle.update(move |app, _| match res {
                Ok(Ok(())) => {
                    let st = write(app);
                    st.close_modal();
                    st.banner = Some((Tone::Ok, i18n::installed_reorder_applied_ok().into()));
                    on_changed(app);
                    reload(app, false, hooks);
                }
                Ok(Err(err)) | Err(err) => {
                    if let Some(m) = write(app).reorder_modal_mut() {
                        m.busy = false;
                        m.error = Some(err);
                    }
                }
            });
        },
    );
}

enum LinkResolveInput {
    GameBanana { audio: bool, remote_id: String },
    Deadlocker { slug: String },
}

/// Worker body: resolves a `GameBanana` submission via local catalog or `GameBananaClient::mod_summary`.
fn resolve_link_meta(input: LinkResolveInput, catalog: &[ModDto]) -> Result<LinkMeta, String> {
    let (audio, remote_id) = match input {
        LinkResolveInput::GameBanana { audio, remote_id } => (audio, remote_id),
        LinkResolveInput::Deadlocker { slug } => {
            let url = DeadlockerClient::default()
                .mod_link(&slug)
                .map_err(|e| e.to_string())?;
            link_target::gamebanana_submission(&url)?
        }
    };
    let cat_match = catalog
        .iter()
        .find(|m| m.remote_id == remote_id && m.is_audio == audio)
        .or_else(|| catalog.iter().find(|m| m.remote_id == remote_id))
        .cloned();
    let dto = match cat_match {
        Some(found) => found,
        None => GameBananaClient::default()
            .mod_summary(&remote_id, audio)
            .map_err(|e| e.to_string())?,
    };
    let thumb = dto.effective_thumbnail_url().map(ToOwned::to_owned);
    Ok(LinkMeta {
        mod_id: dto.id,
        name: dto.name,
        version: None,
        version_label: None,
        thumbnail_url: thumb,
        nsfw: Some(dto.is_nsfw),
        hero: dto.hero,
        category: dto.category,
    })
}

pub(super) fn submit_link_gamebanana<S: 'static>(s: &mut S, hooks: Hooks<S>) {
    let write = hooks.write;
    let Some(handle) = (hooks.handle_of)(s) else {
        return;
    };
    let catalog = (hooks.catalog_snapshot)(s);
    let st = write(s);
    let Some(modal) = st.link_gb_modal_mut() else {
        return;
    };
    let raw = modal.url_input.text.trim().to_owned();
    if modal.busy {
        return;
    }
    if raw.is_empty() {
        modal.error = Some(i18n::installed_link_gb_err_empty().into());
        return;
    }
    let resolve_input = match link_target::classify(&raw) {
        Ok(Some(
            LinkTarget::GameBananaPage { audio, remote_id }
            | LinkTarget::ManagerInstall {
                audio,
                mod_id: Some(remote_id),
                ..
            },
        )) => LinkResolveInput::GameBanana { audio, remote_id },
        Ok(Some(LinkTarget::DeadlockerPage { slug })) => LinkResolveInput::Deadlocker { slug },
        Ok(_) => {
            modal.error = Some(i18n::installed_link_gb_err_not_gb().into());
            return;
        }
        Err(err) => {
            modal.error = Some(err);
            return;
        }
    };

    let target_id = modal.mod_id.clone();
    modal.busy = true;
    modal.error = None;
    let raw_target = st
        .index_of(&target_id)
        .and_then(|idx| st.raw_mods.get(idx).cloned());
    let on_changed = hooks.on_mods_changed;

    spawn_worker(
        "shiv-rune-link-gb",
        move || -> Result<String, String> {
            let target =
                raw_target.ok_or_else(|| i18n::installed_err_target_missing().to_owned())?;
            let meta = resolve_link_meta(resolve_input, &catalog)?;
            let paths = locate_game().map_err(|e| e.to_string())?;
            let linked =
                sidecar::link_mod(&paths.addons, &target, meta).map_err(|e| e.to_string())?;
            Ok(linked.name)
        },
        move |res| {
            handle.update(move |app, _| match res {
                Ok(Ok(linked_name)) => {
                    let st = write(app);
                    st.close_modal();
                    st.banner = Some((Tone::Ok, i18n::installed_link_gb_linked_ok(&linked_name)));
                    on_changed(app);
                    reload(app, false, hooks);
                }
                Ok(Err(err)) | Err(err) => {
                    if let Some(m) = write(app).link_gb_modal_mut() {
                        m.busy = false;
                        m.error = Some(err);
                    }
                }
            });
        },
    );
}

pub(super) fn open_restore_modal<S: 'static>(s: &mut S, mod_id: String, hooks: Hooks<S>) {
    let write = hooks.write;
    let Some(idx) = write(s).index_of(&mod_id) else {
        return;
    };
    let fallback_name = write(s).rows[idx].name.clone();
    open_restore_modal_for_id(s, mod_id, fallback_name, hooks);
}

pub(crate) fn open_restore_modal_for_id<S: 'static>(
    s: &mut S,
    mod_id: String,
    fallback_name: String,
    hooks: Hooks<S>,
) {
    let write = hooks.write;
    let Some(handle) = (hooks.handle_of)(s) else {
        return;
    };
    let current_ver = {
        let st = write(s);
        st.index_of(&mod_id)
            .and_then(|idx| st.rows[idx].version.clone())
    };
    let peek_id = mod_id.clone();
    spawn_worker(
        "shiv-rune-backup-peek",
        move || -> Option<Backup> {
            let paths = locate_game().ok()?;
            latest_backup(&paths.addons, &peek_id)
        },
        move |backup| {
            handle.update(move |app, _| {
                if let Ok(Some(bk)) = backup {
                    let display_name = if bk.sidecar.name.is_empty() || bk.sidecar.name == mod_id {
                        fallback_name
                    } else {
                        bk.sidecar.name.clone()
                    };
                    write(app).open_restore_modal(RestoreModal {
                        mod_id,
                        name: display_name,
                        current_ver,
                        backup: bk,
                    });
                } else {
                    write(app).banner =
                        Some((Tone::Warn, i18n::installed_err_backup_missing().into()));
                }
            });
        },
    );
}

pub(super) fn run_restore<S: 'static>(s: &mut S, mod_id: String, hooks: Hooks<S>) {
    let write = hooks.write;
    let write_act = hooks.write_activity;
    let Some(handle) = (hooks.handle_of)(s) else {
        return;
    };
    write(s).close_modal();
    let on_changed = hooks.on_mods_changed;

    spawn_worker(
        "shiv-rune-restore",
        move || -> Result<String, String> {
            let paths = locate_game().map_err(|e| e.to_string())?;
            let guard = InstallGuard::acquire(&paths.addons).map_err(|e| e.to_string())?;
            let sc = restore_previous(
                &paths,
                &mod_id,
                || game::running_at(&paths.root),
                guard.permit(),
            )
            .map_err(|e| e.to_string())?;
            Ok(sc.name)
        },
        move |res| {
            handle.update(move |app, _| {
                match res {
                    Ok(Ok(name)) => {
                        write(app).banner =
                            Some((Tone::Ok, i18n::installed_status_restored_named(&name)));
                        write_act(app).record_entry(
                            shiv_core::activity::ActivityKind::Restored,
                            name,
                            i18n::installed_status_restored_local().to_owned(),
                            None,
                            None,
                            None,
                            None,
                            None,
                        );
                        on_changed(app);
                    }
                    Ok(Err(err)) | Err(err) => write(app).banner = Some((Tone::Danger, err)),
                }
                reload(app, false, hooks);
            });
        },
    );
}

pub(super) fn run_edit_save<S: 'static>(s: &mut S, hooks: Hooks<S>) {
    let write = hooks.write;
    let Some(handle) = (hooks.handle_of)(s) else {
        return;
    };
    let st = write(s);
    let Some(modal) = st.edit_modal() else {
        return;
    };
    let mod_id = modal.mod_id.clone();
    let adopt = modal.adopt;
    let new_name = modal.name_input.text.trim().to_owned();
    let notes_trimmed = modal.notes_input.text.trim();
    let new_notes = (!notes_trimmed.is_empty()).then(|| notes_trimmed.to_owned());
    let pak_num = parse_pak_input(&modal.pak_input.text);
    let desired_lock =
        if modal.position_locked == (modal.source_kind == super::SourceKind::CompLock) {
            None
        } else {
            Some(modal.position_locked)
        };
    let raw_idx = st.index_of(&mod_id);
    let raw_mod = raw_idx.and_then(|i| st.raw_mods.get(i).cloned());
    let raw_all = st.raw_mods.clone();
    let on_changed = hooks.on_mods_changed;

    spawn_worker(
        "shiv-rune-edit-mod",
        move || -> Result<(), String> {
            let paths = locate_game().map_err(|e| e.to_string())?;
            let (shard_dir, mut sc) = if adopt {
                let target = raw_mod.ok_or_else(|| i18n::installed_err_mod_missing().to_owned())?;
                let dir = sidecar::shard_dir_of(&paths.addons, &target);
                let adopted = sidecar::adopt(&dir, &target, &new_name, new_notes)
                    .map_err(|e| e.to_string())?;
                (dir, adopted)
            } else {
                let dir = sidecar::find_mod_dir(&paths.addons, &mod_id);
                let edited = sidecar::edit(&dir, &mod_id, &new_name, new_notes)
                    .map_err(|e| e.to_string())?;
                (dir, edited)
            };
            sc = sidecar::set_position_locked(&shard_dir, &sc.mod_id, desired_lock)
                .map_err(|e| e.to_string())?;
            if let Some(slot) = pak_num
                && let Some(idx) = raw_idx
            {
                let mut mods = raw_all;
                mods[idx].sidecar = Some(sc);
                let guard = InstallGuard::acquire(&paths.addons).map_err(|e| e.to_string())?;
                sidecar::set_pak(&paths.addons, &mods, idx, slot, guard.permit())
                    .map_err(|e| e.to_string())?;
            }
            Ok(())
        },
        move |res| {
            handle.update(move |app, _| match res {
                Ok(Ok(())) => {
                    write(app).close_modal();
                    on_changed(app);
                    reload(app, false, hooks);
                }
                Ok(Err(err)) | Err(err) => {
                    if let Some(m) = write(app).edit_modal_mut() {
                        m.error = Some(err);
                    }
                }
            });
        },
    );
}

pub(super) fn parse_pak_input(raw: &str) -> Option<u32> {
    let t = raw.trim().trim_start_matches("pak").trim_start_matches('0');
    if t.is_empty() {
        return None;
    }
    t.parse::<u32>().ok().filter(|&n| (1..=99).contains(&n))
}

pub(super) fn browse_local_file<S: 'static>(s: &mut S, hooks: Hooks<S>) {
    let write = hooks.write;
    let Some(handle) = (hooks.handle_of)(s) else {
        return;
    };
    spawn_worker(
        "shiv-rune-pick-mod",
        || {
            rfd::FileDialog::new()
                .add_filter(
                    i18n::installed_picker_archive_or_vpk(),
                    &["vpk", "zip", "rar", "7z"],
                )
                .pick_file()
        },
        move |picked| {
            if let Ok(Some(path)) = picked {
                handle.update(move |app, _| {
                    if let Some(modal) = write(app).local_modal_mut() {
                        modal.source_input.text = path.display().to_string();
                        modal.error = None;
                    }
                });
            }
        },
    );
}

fn submit_url_install<S: 'static>(
    _s: &mut S,
    url: String,
    custom_name: String,
    key: String,
    cancel: Arc<AtomicBool>,
    handle: AppHandle<S>,
    hooks: Hooks<S>,
) {
    let write = hooks.write;
    let write_act = hooks.write_activity;
    let ui_h = handle.clone();
    let done_key = key.clone();
    let on_changed = hooks.on_mods_changed;

    spawn_worker(
        "shiv-rune-url-install",
        move || -> Result<sidecar::Sidecar, String> {
            let paths = locate_game().map_err(|e| e.to_string())?;
            let tempdir = tempfile::tempdir().map_err(|e| e.to_string())?;
            let fname = url
                .rsplit('/')
                .next()
                .filter(|s| !s.is_empty())
                .unwrap_or("mod.zip");
            let dest = tempdir.path().join(fname);
            let h = handle.clone();
            let tk = key;
            let mut last_emit: Option<Instant> = None;
            Client::new("https://gamebanana.com")
                .fetch_cancellable(
                    &url,
                    &dest,
                    &cancel,
                    move |done, total| {
                        let finished = total.is_some_and(|t| done >= t);
                        if !finished
                            && last_emit.is_some_and(|t| t.elapsed() < Duration::from_millis(100))
                        {
                            return;
                        }
                        last_emit = Some(Instant::now());
                        let tk2 = tk.clone();
                        h.update(move |app, _| {
                            write_act(app).update_progress(&tk2, done, total);
                        });
                    },
                    None,
                )
                .map_err(|e| e.to_string())?;
            let guard = InstallGuard::acquire(&paths.addons).map_err(|e| e.to_string())?;
            install_local_with_cancel(
                &dest,
                &custom_name,
                &paths,
                || game::running_at(&paths.root),
                &cancel,
                guard.permit(),
            )
            .map_err(|e| e.to_string())
        },
        move |res| {
            ui_h.update(move |app, _| match res {
                Ok(Ok(sc)) => {
                    write(app).close_modal();
                    write_act(app).finish_transfer_ok(
                        &done_key,
                        shiv_core::activity::ActivityKind::Installed,
                        i18n::installed_status_installed_title(&sc.name),
                        None,
                        None,
                        Some(sc.mod_id),
                        None,
                    );
                    on_changed(app);
                    reload(app, false, hooks);
                }
                Ok(Err(err)) | Err(err) => {
                    let cancelled = err == "Cancelled";
                    write_act(app).finish_transfer_failed(&done_key, cancelled, err.clone());
                    if let Some(m) = write(app).local_modal_mut() {
                        m.busy = false;
                        m.error = Some(err);
                    }
                }
            });
        },
    );
}

fn submit_file_install<S: 'static>(
    raw: &str,
    custom_name: String,
    handle: AppHandle<S>,
    hooks: Hooks<S>,
) {
    let write = hooks.write;
    let write_act = hooks.write_activity;
    let on_changed = hooks.on_mods_changed;
    let resolved_path = expand_local_path(raw);

    spawn_worker(
        "shiv-rune-local-install",
        move || -> Result<sidecar::Sidecar, String> {
            let resolved_name = if custom_name.trim().is_empty() {
                complock::detect_builder_pak(&resolved_path, None)
                    .map(|b| b.display_name().to_owned())
                    .unwrap_or(custom_name)
            } else {
                custom_name
            };
            let paths = locate_game().map_err(|e| e.to_string())?;
            let guard = InstallGuard::acquire(&paths.addons).map_err(|e| e.to_string())?;
            let cancel = AtomicBool::new(false);
            install_local_with_cancel(
                &resolved_path,
                &resolved_name,
                &paths,
                || game::running_at(&paths.root),
                &cancel,
                guard.permit(),
            )
            .map_err(|e| e.to_string())
        },
        move |res| {
            handle.update(move |app, _| match res {
                Ok(Ok(sc)) => {
                    let st = write(app);
                    st.close_modal();
                    st.banner = Some((Tone::Ok, i18n::installed_status_installed_named(&sc.name)));
                    write_act(app).record_entry(
                        shiv_core::activity::ActivityKind::Installed,
                        sc.name,
                        i18n::installed_status_installed_local().to_owned(),
                        None,
                        None,
                        Some(i18n::manual_label().into()),
                        Some(sc.mod_id),
                        None,
                    );
                    on_changed(app);
                    reload(app, false, hooks);
                }
                Ok(Err(err)) | Err(err) => {
                    if let Some(m) = write(app).local_modal_mut() {
                        m.busy = false;
                        m.error = Some(err);
                    }
                }
            });
        },
    );
}

fn resolve_deadlocker_link<S: 'static>(slug: String, handle: rune::AppHandle<S>, hooks: Hooks<S>) {
    let write = hooks.write;
    let open_gb = hooks.open_gb_link;
    spawn_worker(
        "shiv-rune-deadlocker",
        move || {
            let url = DeadlockerClient::default()
                .mod_link(&slug)
                .map_err(|e| e.to_string())?;
            link_target::classify(&url)?
                .ok_or_else(|| i18n::installed_err_unrecognized_link().to_owned())
        },
        move |res| {
            handle.update(move |app, _| match res {
                Ok(Ok(LinkTarget::GameBananaPage { audio, remote_id })) => {
                    write(app).close_modal();
                    open_gb(app, audio, remote_id);
                }
                Ok(Ok(_)) => {
                    if let Some(m) = write(app).local_modal_mut() {
                        m.busy = false;
                        m.error = Some(i18n::installed_err_unsupported_link().into());
                    }
                }
                Ok(Err(err)) | Err(err) => {
                    if let Some(m) = write(app).local_modal_mut() {
                        m.busy = false;
                        m.error = Some(err);
                    }
                }
            });
        },
    );
}

pub(super) fn submit_local_install<S: 'static>(s: &mut S, hooks: Hooks<S>) {
    let write = hooks.write;
    let write_act = hooks.write_activity;
    let Some(handle) = (hooks.handle_of)(s) else {
        return;
    };
    let st = write(s);
    let Some(modal) = st.local_modal_mut() else {
        return;
    };
    let raw = modal.source_input.text.trim().to_owned();
    let custom_name = modal.name_input.text.trim().to_owned();
    if modal.busy {
        return;
    }
    if raw.is_empty() {
        modal.error = Some(i18n::installed_err_choose_path_or_link().into());
        return;
    }

    match link_target::classify(&raw) {
        Ok(Some(LinkTarget::GameBananaPage { audio, remote_id })) => {
            st.close_modal();
            (hooks.open_gb_link)(s, audio, remote_id);
            return;
        }
        Ok(Some(LinkTarget::GameBananaCollection { .. })) => {
            modal.error = Some(i18n::installed_err_unsupported_link().into());
        }
        Ok(Some(LinkTarget::DeadlockerPage { slug })) => {
            modal.busy = true;
            modal.error = None;
            resolve_deadlocker_link(slug, handle, hooks);
            return;
        }
        Ok(Some(
            LinkTarget::Download { url }
            | LinkTarget::ManagerInstall {
                archive_url: url, ..
            },
        )) => {
            let cancel = Arc::new(AtomicBool::new(false));
            modal.busy = true;
            modal.error = None;
            modal.link_cancel = Some(Arc::clone(&cancel));
            let key = format!("link-{}", raw.len());
            let title = if custom_name.is_empty() {
                url.rsplit('/')
                    .next()
                    .unwrap_or_else(|| i18n::installed_default_downloaded_mod())
                    .to_owned()
            } else {
                custom_name.clone()
            };
            write_act(s).start_transfer(
                key.clone(),
                title,
                i18n::downloading_label(),
                Some(i18n::installed_source_link().into()),
                RetryTarget::Link,
            );
            submit_url_install(s, url, custom_name, key, cancel, handle, hooks);
            return;
        }
        Ok(None) => {}
        Err(err) => {
            modal.error = Some(err);
            return;
        }
    }

    modal.busy = true;
    modal.error = None;
    submit_file_install(&raw, custom_name, handle, hooks);
}

fn expand_local_path(raw: &str) -> PathBuf {
    let mut trimmed = raw.trim();
    if let Some(inner) = trimmed
        .strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .or_else(|| {
            trimmed
                .strip_prefix('\'')
                .and_then(|s| s.strip_suffix('\''))
        })
    {
        trimmed = inner.trim();
    }
    let trimmed = trimmed
        .strip_prefix("file://localhost")
        .or_else(|| trimmed.strip_prefix("file://"))
        .unwrap_or(trimmed);
    if let Some(rest) = trimmed.strip_prefix("~/")
        && let Ok(home) = std::env::var("HOME")
    {
        return PathBuf::from(home).join(rest);
    }
    PathBuf::from(trimmed)
}

/// Handles dropped files cleanly via `install::inspect` + `find_update_target`.
pub(crate) fn enqueue_dropped_files<S: 'static>(s: &mut S, paths: &[PathBuf], hooks: Hooks<S>) {
    let write = hooks.write;
    let st = write(s);
    st.drag_hovering = false;
    for p in paths {
        st.drop_queue.push_back(p.clone());
    }
    process_next_drop(s, hooks);
}

pub(super) fn process_next_drop<S: 'static>(s: &mut S, hooks: Hooks<S>) {
    let write = hooks.write;
    if write(s).has_modal() {
        return;
    }
    let Some(handle) = (hooks.handle_of)(s) else {
        return;
    };
    let st = write(s);
    let Some(file) = st.drop_queue.pop_front() else {
        return;
    };
    let raw_mods = st.raw_mods.clone();

    spawn_worker(
        "shiv-rune-inspect-drop",
        move || -> Result<(PathBuf, Inspected, Option<UpdateMatch>), String> {
            let gp = locate_game().map_err(|e| e.to_string())?;
            let insp = inspect(&file, &gp).map_err(|e| e.to_string())?;
            let matched = find_update_target(&raw_mods, &insp);
            Ok((file, insp, matched))
        },
        move |res| {
            handle.update(move |app, _| {
                let st = write(app);
                match res {
                    Ok(Ok((file, insp, Some(um)))) => {
                        if let Some(target_row) = st.rows.get(um.index).cloned() {
                            st.open_update_file_modal(UpdateFileModal {
                                file,
                                target_id: target_row.id,
                                target_name: target_row.name,
                                reason: format!("{:?}", um.reason),
                                allow_new: true,
                                busy: false,
                                error: None,
                            });
                            return;
                        }
                        st.open_local_modal(&file.display().to_string(), &insp.name);
                    }
                    Ok(Ok((file, insp, None))) => {
                        st.open_local_modal(&file.display().to_string(), &insp.name);
                    }
                    Ok(Err(err)) | Err(err) => {
                        st.banner = Some((Tone::Danger, err));
                    }
                }
            });
        },
    );
}

pub(super) fn run_replace_local<S: 'static>(s: &mut S, hooks: Hooks<S>) {
    let write = hooks.write;
    let write_act = hooks.write_activity;
    let Some(handle) = (hooks.handle_of)(s) else {
        return;
    };
    let st = write(s);
    let raw_mods = st.raw_mods.clone();
    let (file, tid, tname) = {
        let Some(modal) = st.update_file_modal_mut() else {
            return;
        };
        if modal.busy {
            return;
        }
        modal.busy = true;
        modal.error = None;
        (
            modal.file.clone(),
            modal.target_id.clone(),
            modal.target_name.clone(),
        )
    };
    let raw_target = st
        .rows
        .iter()
        .position(|r| r.id == tid)
        .and_then(|i| raw_mods.get(i).cloned());
    let on_changed = hooks.on_mods_changed;

    spawn_worker(
        "shiv-rune-replace-local",
        move || -> Result<(), String> {
            let paths = locate_game().map_err(|e| e.to_string())?;
            let target =
                raw_target.ok_or_else(|| i18n::installed_err_target_missing().to_owned())?;
            let guard = InstallGuard::acquire(&paths.addons).map_err(|e| e.to_string())?;
            replace_local_with(
                &file,
                &target,
                &paths,
                || game::running_at(&paths.root),
                guard.permit(),
            )
            .map_err(|e| e.to_string())?;
            Ok(())
        },
        move |res| {
            handle.update(move |app, _| match res {
                Ok(Ok(())) => {
                    let st = write(app);
                    st.close_modal();
                    st.banner = Some((Tone::Ok, i18n::installed_status_updated_named(&tname)));
                    write_act(app).record_entry(
                        shiv_core::activity::ActivityKind::Replaced,
                        tname,
                        i18n::installed_status_replaced_local().to_owned(),
                        None,
                        None,
                        Some(i18n::manual_label().into()),
                        Some(tid),
                        None,
                    );
                    on_changed(app);
                    reload(app, false, hooks);
                    process_next_drop(app, hooks);
                }
                Ok(Err(err)) | Err(err) => {
                    if let Some(m) = write(app).update_file_modal_mut() {
                        m.busy = false;
                        m.error = Some(err);
                    }
                }
            });
        },
    );
}

pub(crate) fn run_update_all<S: 'static>(s: &mut S, hooks: Hooks<S>) {
    let write = hooks.write;
    let ids = write(s).updatable_ids();
    let st = write(s);
    if ids.is_empty() || st.batch_queue.is_running() {
        return;
    }
    st.batch_queue = super::BatchQueueState::Running(ids.into_iter().collect());
    pump_batch_queue(s, hooks);
}

pub(crate) fn pump_batch_queue<S: 'static>(s: &mut S, hooks: Hooks<S>) {
    let write = hooks.write;
    let st = write(s);
    let next_id = match &mut st.batch_queue {
        super::BatchQueueState::Idle => return,
        super::BatchQueueState::Running(q) => q.pop_front(),
    };
    if let Some(next_id) = next_id {
        (hooks.update_browse_mod)(s, next_id);
    } else {
        st.batch_queue = super::BatchQueueState::Idle;
    }
}
