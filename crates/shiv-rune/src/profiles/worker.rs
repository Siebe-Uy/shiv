//! Background worker actions for Mod Profiles: disk refresh, CRUD, folder opening,
//! Interchange export/import, and DMM share-code fetch/download/upload.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use shiv_api::{Client, GameBananaClient, ModDto, SharedProfileMod};
use shiv_app::game_locator::locate_game;
use shiv_app::link_target::{self, LinkTarget};
use shiv_app::runtime::{open_system_folder, spawn_worker};
use shiv_core::crosshair;
use shiv_core::game::{self, GamePaths};
use shiv_core::install::{InstallGuard, ModMeta, install_with_cancel};
use shiv_core::interchange::{
    self, BundlePreview, ImportReport, InterchangeCrosshair, InterchangeProfile, RemoteRef,
};
use shiv_core::migrate::{self, DetectedManager, Mp1Profile};
use shiv_core::profiles::{self, ProfileSummary};

use super::{
    BundleDest, Hooks, ImportTab, ProfileModal, ProfileRow, ResolvedShareMod, SharePreview,
};
use crate::clipboard;
use crate::i18n;
use crate::ui_kit::Tone;

/// Worker body: loads profiles and inspects every profile's mod loadout in parallel-safe order.
fn load_rows_blocking(paths: &GamePaths) -> Result<(String, Vec<ProfileRow>), String> {
    let data = profiles::load(paths).map_err(|e| e.to_string())?;
    let rows = data
        .profiles
        .into_iter()
        .map(|profile| {
            let summary = profiles::inspect_profile(paths, &profile.id)
                .unwrap_or_else(|_| ProfileSummary::default());
            ProfileRow { profile, summary }
        })
        .collect();
    Ok((data.active, rows))
}

pub(crate) fn refresh<S: 'static>(s: &mut S, auto_load_if_setup: bool, hooks: Hooks<S>) {
    let write = hooks.write;
    if !write(s).availability.is_supported() {
        return;
    }
    let Some(handle) = (hooks.handle_of)(s) else {
        return;
    };

    spawn_worker(
        "shiv-rune-profiles-load",
        move || -> Result<Option<(String, Vec<ProfileRow>)>, String> {
            let paths = locate_game().map_err(|e| e.to_string())?;
            if auto_load_if_setup && !profiles::is_set_up(&paths) {
                return Ok(None);
            }
            load_rows_blocking(&paths).map(Some)
        },
        move |res| {
            handle.update(move |app, _| {
                let p = write(app);
                p.availability.set_busy(false);
                match res {
                    Ok(Ok(Some((active, rows)))) => {
                        p.availability.mark_ready();
                        p.active_id = active;
                        p.rows = rows;
                        if p.rows.len() <= 1 {
                            p.picker_open = false;
                        }
                    }
                    Ok(Ok(None)) => {
                        p.availability.mark_not_set_up();
                        p.picker_open = false;
                    }
                    Ok(Err(err)) | Err(err) => p.banner = Some((Tone::Danger, err)),
                }
            });
        },
    );
}

pub(crate) fn enable_profiles<S: 'static>(s: &mut S, hooks: Hooks<S>) {
    let write = hooks.write;
    if write(s).availability.is_busy() {
        return;
    }
    write(s).availability.set_busy(true);
    refresh(s, false, hooks);
}

pub(crate) fn submit_edit_modal<S: 'static>(s: &mut S, hooks: Hooks<S>) {
    let write = hooks.write;
    let st = write(s);
    if st.availability.is_busy() {
        return;
    }
    let Some(modal) = st.edit_modal_mut() else {
        return;
    };
    let name = modal.name_input.text.trim().to_owned();
    let desc = modal.desc_input.text.trim().to_owned();
    if name.is_empty() {
        modal.error = Some(i18n::profiles_err_name_required().into());
        return;
    }
    let profile_id = modal.profile_id.clone();
    let clone_from_id = modal.clone_from_id.clone();
    let switch_after = modal.switch_after;
    let Some(handle) = (hooks.handle_of)(s) else {
        return;
    };
    let on_switched = hooks.on_switched;
    write(s).availability.set_busy(true);

    spawn_worker(
        "shiv-rune-profile-save",
        move || -> Result<(String, bool), String> {
            let paths = locate_game().map_err(|e| e.to_string())?;
            let desc_opt = (!desc.is_empty()).then_some(desc.as_str());
            if let Some(id) = profile_id {
                let updated =
                    profiles::update(&paths, &id, &name, desc_opt).map_err(|e| e.to_string())?;
                return Ok((i18n::profiles_updated_banner(&updated.name), false));
            }
            if (clone_from_id.is_some() || switch_after) && game::running_at(&paths.root) {
                return Err(i18n::profiles_game_running_locked().into());
            }
            let created = if let Some(src_id) = clone_from_id {
                let dup = profiles::duplicate(&paths, &src_id, &name).map_err(|e| e.to_string())?;
                if desc_opt.is_some() {
                    profiles::update(&paths, &dup.id, &dup.name, desc_opt)
                        .map_err(|e| e.to_string())?
                } else {
                    dup
                }
            } else {
                profiles::create_with_description(&paths, &name, desc_opt)
                    .map_err(|e| e.to_string())?
            };
            if switch_after {
                profiles::switch(&paths, &created.id).map_err(|e| e.to_string())?;
                Ok((i18n::profiles_switched_banner(&created.name), true))
            } else {
                Ok((i18n::profiles_created_banner(&created.name), false))
            }
        },
        move |res| {
            handle.update(move |app, _| {
                let p = write(app);
                p.availability.set_busy(false);
                match res {
                    Ok(Ok((msg, switched))) => {
                        p.close_modal();
                        p.banner = Some((Tone::Ok, msg));
                        refresh(app, true, hooks);
                        if switched {
                            on_switched(app);
                        }
                    }
                    Ok(Err(err)) | Err(err) => {
                        if let Some(m) = p.edit_modal_mut() {
                            m.error = Some(err);
                        } else {
                            p.banner = Some((Tone::Danger, err));
                        }
                    }
                }
            });
        },
    );
}

pub(crate) fn toggle_profile_mod<S: 'static>(
    s: &mut S,
    profile_id: String,
    mod_id: String,
    enabled: bool,
    hooks: Hooks<S>,
) {
    let write = hooks.write;
    if write(s).availability.is_busy() {
        return;
    }
    let Some(handle) = (hooks.handle_of)(s) else {
        return;
    };
    let is_active = write(s).active_id == profile_id;
    let on_switched = hooks.on_switched;
    write(s).availability.set_busy(true);

    spawn_worker(
        "shiv-rune-profile-toggle-mod",
        move || -> Result<(), String> {
            let paths = locate_game().map_err(|e| e.to_string())?;
            if game::running_at(&paths.root) {
                return Err(i18n::profiles_game_running_locked().into());
            }
            profiles::set_mod_enabled(&paths, &profile_id, &mod_id, enabled)
                .map_err(|e| e.to_string())
        },
        move |res| {
            handle.update(move |app, _| {
                let p = write(app);
                p.availability.set_busy(false);
                match res {
                    Ok(Ok(())) => {
                        refresh(app, true, hooks);
                        if is_active {
                            on_switched(app);
                        }
                    }
                    Ok(Err(err)) | Err(err) => {
                        p.banner = Some((Tone::Danger, err));
                    }
                }
            });
        },
    );
}

pub(crate) fn switch_profile<S: 'static>(s: &mut S, id: String, hooks: Hooks<S>) {
    let write = hooks.write;
    if write(s).availability.is_busy() || write(s).active_id == id {
        write(s).picker_open = false;
        return;
    }
    let Some(handle) = (hooks.handle_of)(s) else {
        return;
    };
    let st = write(s);
    st.availability.set_busy(true);
    st.picker_open = false;
    if matches!(st.modal.as_deref(), Some(ProfileModal::Delete(_))) {
        st.close_modal();
    }
    let on_switched = hooks.on_switched;
    let target_name = st
        .rows
        .iter()
        .find(|r| r.profile.id == id)
        .map_or_else(|| id.clone(), |r| r.profile.name.clone());

    spawn_worker(
        "shiv-rune-profile-switch",
        move || -> Result<(), String> {
            let paths = locate_game().map_err(|e| e.to_string())?;
            if game::running_at(&paths.root) {
                return Err(i18n::profiles_game_running_locked().into());
            }
            profiles::switch(&paths, &id).map_err(|e| e.to_string())
        },
        move |res| {
            handle.update(move |app, _| {
                let p = write(app);
                p.availability.set_busy(false);
                match res {
                    Ok(Ok(())) => {
                        p.banner = Some((Tone::Ok, i18n::profiles_switched_banner(&target_name)));
                        refresh(app, true, hooks);
                        on_switched(app);
                    }
                    Ok(Err(err)) | Err(err) => {
                        p.banner = Some((Tone::Danger, err));
                    }
                }
            });
        },
    );
}

pub(crate) fn duplicate_profile<S: 'static>(
    s: &mut S,
    source_id: String,
    source_name: &str,
    hooks: Hooks<S>,
) {
    let write = hooks.write;
    if write(s).availability.is_busy() {
        return;
    }
    let Some(handle) = (hooks.handle_of)(s) else {
        return;
    };
    let copy_name = write(s).next_copy_name(source_name);
    write(s).availability.set_busy(true);

    spawn_worker(
        "shiv-rune-profile-duplicate",
        move || -> Result<String, String> {
            let paths = locate_game().map_err(|e| e.to_string())?;
            if game::running_at(&paths.root) {
                return Err(i18n::profiles_game_running_locked().into());
            }
            let created =
                profiles::duplicate(&paths, &source_id, &copy_name).map_err(|e| e.to_string())?;
            Ok(created.name)
        },
        move |res| {
            handle.update(move |app, _| {
                let p = write(app);
                p.availability.set_busy(false);
                match res {
                    Ok(Ok(name)) => {
                        p.banner = Some((Tone::Ok, i18n::profiles_duplicated_banner(&name)));
                        refresh(app, true, hooks);
                    }
                    Ok(Err(err)) | Err(err) => {
                        p.banner = Some((Tone::Danger, err));
                    }
                }
            });
        },
    );
}

pub(crate) fn delete_profile<S: 'static>(s: &mut S, id: String, name: String, hooks: Hooks<S>) {
    let write = hooks.write;
    if write(s).availability.is_busy() {
        return;
    }
    let Some(handle) = (hooks.handle_of)(s) else {
        return;
    };
    let st = write(s);
    st.availability.set_busy(true);
    st.close_modal();

    spawn_worker(
        "shiv-rune-profile-delete",
        move || -> Result<(), String> {
            let paths = locate_game().map_err(|e| e.to_string())?;
            if game::running_at(&paths.root) {
                return Err(i18n::profiles_game_running_locked().into());
            }
            profiles::delete(&paths, &id).map_err(|e| e.to_string())
        },
        move |res| {
            handle.update(move |app, _| {
                let p = write(app);
                p.availability.set_busy(false);
                match res {
                    Ok(Ok(())) => {
                        p.banner = Some((Tone::Ok, i18n::profiles_deleted_banner(&name)));
                        refresh(app, true, hooks);
                    }
                    Ok(Err(err)) | Err(err) => {
                        p.banner = Some((Tone::Danger, err));
                    }
                }
            });
        },
    );
}

pub(crate) fn open_profile_folder<S: 'static>(s: &mut S, id: String, hooks: Hooks<S>) {
    let write = hooks.write;
    let Some(handle) = (hooks.handle_of)(s) else {
        return;
    };
    spawn_worker(
        "shiv-rune-profile-folder",
        move || -> Result<(), String> {
            let paths = locate_game().map_err(|e| e.to_string())?;
            let dir = if profiles::is_set_up(&paths) {
                profiles::folder_of(&paths, &id)
                    .ok_or_else(|| "Profile folder not found".to_owned())?
            } else {
                paths.addons.clone()
            };
            open_system_folder(&dir)
        },
        move |res| {
            if let Ok(Err(err)) | Err(err) = res {
                handle.update(move |app, _| {
                    write(app).banner = Some((Tone::Danger, err));
                });
            }
        },
    );
}

pub(crate) fn export_profile_bundle<S: 'static>(
    s: &mut S,
    id: String,
    profile_name: String,
    hooks: Hooks<S>,
) {
    let write = hooks.write;
    if write(s).availability.is_busy() {
        return;
    }
    let Some(handle) = (hooks.handle_of)(s) else {
        return;
    };
    let catalog = (hooks.catalog_snapshot)(s);
    write(s).availability.set_busy(true);

    spawn_worker(
        "shiv-rune-profile-export",
        move || -> Result<Option<(usize, PathBuf)>, String> {
            let Some(dest) = rfd::FileDialog::new().pick_folder() else {
                return Ok(None);
            };
            let paths = locate_game().map_err(|e| e.to_string())?;
            let source_dir = if profiles::is_set_up(&paths) {
                profiles::folder_of(&paths, &id)
                    .ok_or_else(|| "Profile folder not found".to_owned())?
            } else {
                paths.addons.clone()
            };
            let remote_map: BTreeMap<&str, RemoteRef> = catalog
                .iter()
                .map(|dto| {
                    (
                        dto.id.as_str(),
                        RemoteRef {
                            submission_id: dto.remote_id.clone(),
                            is_audio: dto.is_audio,
                        },
                    )
                })
                .collect();
            let mut crosshairs = Vec::new();
            let crosshair_key = if let Ok(steam) = crosshair::locate_steam()
                && let Ok(user_dir) = crosshair::user_dir(&steam)
                && let Ok(Some(cfg)) = crosshair::load(&paths, &user_dir)
            {
                crosshairs.push(InterchangeCrosshair {
                    key: "active".to_owned(),
                    name: "Active".to_owned(),
                    active: true,
                    convars: crosshair::to_convar_map(&cfg),
                });
                Some("active".to_owned())
            } else {
                None
            };
            let prof_entry = InterchangeProfile {
                key: id.clone(),
                name: profile_name.clone(),
                active: true,
                description: None,
                mods: Vec::new(),
                crosshair_key,
                autoexec: None,
            };
            let report = interchange::export_into_with_extras(
                &source_dir,
                &dest,
                Some(&profile_name),
                vec![prof_entry],
                crosshairs,
                &|mod_id| remote_map.get(mod_id).cloned(),
            )
            .map_err(|e| e.to_string())?;
            Ok(Some((report.exported.len(), dest)))
        },
        move |res| {
            handle.update(move |app, _| {
                let p = write(app);
                p.availability.set_busy(false);
                match res {
                    Ok(Ok(Some((count, path)))) => {
                        p.banner = Some((
                            Tone::Ok,
                            i18n::profiles_exported_banner(count, &path.display().to_string()),
                        ));
                    }
                    Ok(Ok(None)) => {}
                    Ok(Err(err)) | Err(err) => {
                        p.banner = Some((Tone::Danger, err));
                    }
                }
            });
        },
    );
}

pub(crate) fn pick_interchange_bundle<S: 'static>(s: &mut S, hooks: Hooks<S>) {
    let write = hooks.write;
    let Some(handle) = (hooks.handle_of)(s) else {
        return;
    };
    let Some(modal) = write(s).import_modal_mut() else {
        return;
    };
    if modal.busy {
        return;
    }
    modal.busy = true;
    modal.error = None;

    spawn_worker(
        "shiv-rune-pick-bundle",
        || -> Result<Option<(PathBuf, BundlePreview)>, String> {
            let Some(folder) = rfd::FileDialog::new().pick_folder() else {
                return Ok(None);
            };
            let summary = interchange::inspect(&folder).map_err(|e| e.to_string())?;
            Ok(Some((folder, summary)))
        },
        move |res| {
            handle.update(move |app, _| {
                let p = write(app);
                let suggested = p
                    .import_modal()
                    .and_then(|_| res.as_ref().ok().and_then(|r| r.as_ref().ok()))
                    .and_then(|opt| opt.as_ref())
                    .and_then(|(_, sum)| sum.profile_name.clone());
                let unique = suggested.map(|n| {
                    if p.rows
                        .iter()
                        .any(|r| r.profile.name.eq_ignore_ascii_case(&n))
                    {
                        p.next_copy_name(&n)
                    } else {
                        n
                    }
                });
                let Some(modal) = p.import_modal_mut() else {
                    return;
                };
                let empty_name = modal.name_input.text.trim().is_empty();
                modal.busy = false;
                match res {
                    Ok(Ok(Some((folder, summary)))) => {
                        modal.bundle_path = Some(folder);
                        modal.bundle_preview = Some(summary);
                        if empty_name && let Some(n) = unique {
                            modal.name_input = rune::TextEdit::new(&n);
                        }
                    }
                    Ok(Ok(None)) => {}
                    Ok(Err(err)) | Err(err) => {
                        modal.error = Some(err);
                    }
                }
            });
        },
    );
}

/// Worker body: imports an Interchange bundle and optionally applies its crosshair.
fn import_bundle_blocking(
    bundle_path: &Path,
    target: BundleDest,
    name: &str,
    desc: &str,
    apply_crosshair: bool,
) -> Result<(ImportReport, Option<String>), String> {
    let paths = locate_game().map_err(|e| e.to_string())?;
    if game::running_at(&paths.root) {
        return Err(i18n::profiles_game_running_locked().into());
    }
    let report = match target {
        BundleDest::NewProfile => {
            let clean = profiles::check_new_name(&paths, name).map_err(|e| e.to_string())?;
            let staged = profiles::staging_dir(&paths).map_err(|e| e.to_string())?;
            let run = (|| -> Result<ImportReport, String> {
                let report = interchange::import_into(
                    bundle_path,
                    &staged,
                    &paths,
                    || game::running_at(&paths.root),
                    &|_| None,
                )
                .map_err(|e| e.to_string())?;
                let desc_opt = (!desc.is_empty()).then_some(desc);
                profiles::commit_staged_with_description(&paths, &staged, &clean, desc_opt)
                    .map_err(|e| e.to_string())?;
                Ok(report)
            })();
            if run.is_err() {
                let _ = fs::remove_dir_all(&staged);
            }
            run?
        }
        BundleDest::ActiveProfile => interchange::import(
            bundle_path,
            &paths,
            || game::running_at(&paths.root),
            &|_| None,
        )
        .map_err(|e| e.to_string())?,
    };
    let mut warning = None;
    if apply_crosshair {
        match interchange::import_crosshair(bundle_path) {
            Ok(Some(cfg)) => {
                let res = crosshair::locate_steam()
                    .and_then(|steam| crosshair::user_dir(&steam))
                    .and_then(|user_dir| crosshair::apply(&paths, &user_dir, &cfg));
                if let Err(err) = res {
                    warning = Some(format!("Crosshair not applied: {err}"));
                }
            }
            Ok(None) => {}
            Err(err) => warning = Some(format!("Crosshair not read: {err}")),
        }
    }
    Ok((report, warning))
}

pub(crate) fn run_bundle_import<S: 'static>(s: &mut S, hooks: Hooks<S>) {
    let write = hooks.write;
    let Some(handle) = (hooks.handle_of)(s) else {
        return;
    };
    let st = write(s);
    let Some(modal) = st.import_modal_mut() else {
        return;
    };
    let name = modal.name_input.text.trim().to_owned();
    let desc = modal.desc_input.text.trim().to_owned();
    if modal.busy {
        return;
    }
    let Some(bundle_path) = modal.bundle_path.clone() else {
        return;
    };
    let target = modal.bundle_dest;
    let apply_crosshair = modal.apply_crosshair;
    if target == BundleDest::NewProfile && name.is_empty() {
        modal.error = Some(i18n::profiles_err_name_required().into());
        return;
    }
    modal.busy = true;
    modal.error = None;
    let on_switched = hooks.on_switched;

    spawn_worker(
        "shiv-rune-import-bundle",
        move || import_bundle_blocking(&bundle_path, target, &name, &desc, apply_crosshair),
        move |res| {
            handle.update(move |app, _| {
                let p = write(app);
                match res {
                    Ok(Ok((report, warning))) => {
                        p.close_modal();
                        let mut msg = i18n::profiles_import_bundle_done(
                            report.installed.len(),
                            report.adopted.len(),
                            report.skipped.len(),
                        );
                        let tone = if let Some(w) = warning {
                            msg.push_str("  (");
                            msg.push_str(&w);
                            msg.push(')');
                            Tone::Warn
                        } else {
                            Tone::Ok
                        };
                        p.banner = Some((tone, msg));
                        refresh(app, true, hooks);
                        if target == BundleDest::ActiveProfile {
                            on_switched(app);
                        }
                    }
                    Ok(Err(err)) | Err(err) => {
                        if let Some(m) = p.import_modal_mut() {
                            m.busy = false;
                            m.error = Some(err);
                        }
                    }
                }
            });
        },
    );
}

fn resolve_shared_mods(
    mods: &[SharedProfileMod],
    load_order: &[String],
    catalog: &[ModDto],
) -> (Vec<ResolvedShareMod>, Vec<String>) {
    let mut ordered_refs: Vec<&SharedProfileMod> = Vec::with_capacity(mods.len());
    let mut used = vec![false; mods.len()];

    for rid in load_order {
        for (idx, m) in mods.iter().enumerate() {
            if !used[idx] && &m.remote_id == rid {
                used[idx] = true;
                ordered_refs.push(m);
            }
        }
    }
    for (idx, m) in mods.iter().enumerate() {
        if !used[idx] {
            ordered_refs.push(m);
        }
    }

    let mut matched = Vec::new();
    let mut missing = Vec::new();
    for shared in ordered_refs {
        let want_audio = shared
            .submission_type
            .as_deref()
            .map(|t| t.eq_ignore_ascii_case("sound"));
        let dto = catalog.iter().find(|c| {
            c.remote_id == shared.remote_id && want_audio.is_none_or(|audio| c.is_audio == audio)
        });
        if let Some(dto) = dto {
            matched.push(ResolvedShareMod {
                dto: dto.clone(),
                shared: shared.clone(),
            });
        } else {
            missing.push(shared.remote_id.clone());
        }
    }
    (matched, missing)
}

pub(crate) fn fetch_share_code<S: 'static>(s: &mut S, hooks: Hooks<S>) {
    let write = hooks.write;
    let Some(handle) = (hooks.handle_of)(s) else {
        return;
    };
    let api_url = (hooks.api_url)(s);
    let catalog = (hooks.catalog_snapshot)(s);
    let st = write(s);
    let Some(modal) = st.import_modal_mut() else {
        return;
    };
    let code = modal.share_code_input.text.trim().to_owned();
    if modal.busy {
        return;
    }
    if code.is_empty() {
        modal.error = Some(i18n::profiles_share_code_placeholder().into());
        return;
    }
    modal.busy = true;
    modal.error = None;
    modal.share_preview = None;

    let code_for_ui = code.clone();
    spawn_worker(
        "shiv-rune-fetch-share",
        move || -> Result<(Option<String>, SharePreview), String> {
            resolve_share_input_blocking(&api_url, &code, &catalog)
        },
        move |res| {
            handle.update(move |app, _| {
                let p = write(app);
                let fallback_label = if code_for_ui.len() > 24 {
                    "Imported Profile".to_owned()
                } else {
                    format!("Shared {code_for_ui}")
                };
                let suggest_fallback = p.next_copy_name(&fallback_label);
                let suggest_custom = res
                    .as_ref()
                    .ok()
                    .and_then(|r| r.as_ref().ok())
                    .and_then(|(name, _)| name.as_deref())
                    .map(|n| p.next_copy_name(n));
                let Some(modal) = p.import_modal_mut() else {
                    return;
                };
                let empty_name = modal.name_input.text.trim().is_empty();
                modal.busy = false;
                match res {
                    Ok(Ok((_, preview))) => {
                        if empty_name {
                            let suggested = suggest_custom.unwrap_or(suggest_fallback);
                            modal.name_input = rune::TextEdit::new(&suggested);
                        }
                        modal.share_preview = Some(preview);
                    }
                    Ok(Err(err)) | Err(err) => {
                        modal.error = Some(err);
                    }
                }
            });
        },
    );
}

/// Worker body: resolves a DMM share code, `mp1:` code, or GameBanana collection URL.
fn resolve_share_input_blocking(
    api_url: &str,
    code: &str,
    catalog: &[ModDto],
) -> Result<(Option<String>, SharePreview), String> {
    if code
        .get(..4)
        .is_some_and(|p| p.eq_ignore_ascii_case("mp1:"))
    {
        let prof = migrate::decode_mp1_code(code).map_err(|e| e.to_string())?;
        return Ok((prof.name.clone(), preview_from_mp1(&prof, "mp1", catalog)));
    }
    if let Ok(Some(LinkTarget::GameBananaCollection { id })) = link_target::classify(code) {
        let col = GameBananaClient::default()
            .collection(&id)
            .map_err(|e| e.to_string())?;
        let mut seen = std::collections::BTreeSet::new();
        let shared_mods: Vec<SharedProfileMod> = col
            .items
            .iter()
            .filter(|item| {
                (item.model_name.eq_ignore_ascii_case("mod")
                    || item.model_name.eq_ignore_ascii_case("sound"))
                    && seen.insert((item.model_name.to_ascii_lowercase(), item.id.clone()))
            })
            .map(|item| SharedProfileMod {
                remote_id: item.id.clone(),
                submission_type: Some(item.model_name.clone()),
                selected_download: None,
                selected_downloads: None,
                file_tree: None,
            })
            .collect();
        let (matched, missing) = resolve_shared_mods(&shared_mods, &[], catalog);
        return Ok((
            Some(col.name),
            SharePreview {
                schema_version: format!("GameBanana #{}", col.id),
                total_mods: shared_mods.len(),
                matched,
                missing_remote_ids: missing,
            },
        ));
    }
    let shared = Client::new(api_url)
        .get_profile(code)
        .map_err(|e| e.to_string())?;
    let (matched, missing) =
        resolve_shared_mods(&shared.payload.mods, &shared.payload.load_order, catalog);
    Ok((
        None,
        SharePreview {
            schema_version: shared.version,
            total_mods: shared.payload.mods.len(),
            matched,
            missing_remote_ids: missing,
        },
    ))
}

fn preview_from_mp1(prof: &Mp1Profile, label: &str, catalog: &[ModDto]) -> SharePreview {
    let shared_mods: Vec<SharedProfileMod> = prof
        .mods
        .iter()
        .filter(|m| m.enabled)
        .map(|m| SharedProfileMod {
            remote_id: m.remote_id.clone(),
            submission_type: Some(if m.is_audio { "sound" } else { "mod" }.to_owned()),
            selected_download: None,
            selected_downloads: None,
            file_tree: None,
        })
        .collect();
    let (matched, missing) = resolve_shared_mods(&shared_mods, &[], catalog);
    SharePreview {
        schema_version: label.to_owned(),
        total_mods: shared_mods.len(),
        matched,
        missing_remote_ids: missing,
    }
}

pub(crate) fn scan_detected_managers<S: 'static>(s: &mut S, hooks: Hooks<S>) {
    let write = hooks.write;
    let Some(handle) = (hooks.handle_of)(s) else {
        return;
    };
    let Some(modal) = write(s).import_modal_mut() else {
        return;
    };
    if modal.busy {
        return;
    }
    modal.busy = true;
    modal.error = None;

    spawn_worker(
        "shiv-rune-detect-managers",
        || -> Vec<DetectedManager> { migrate::detect_managers() },
        move |res| {
            handle.update(move |app, _| {
                if let Some(modal) = write(app).import_modal_mut() {
                    modal.busy = false;
                    modal.detect_ran = true;
                    match res {
                        Ok(found) => modal.detected_managers = found,
                        Err(err) => modal.error = Some(err),
                    }
                }
            });
        },
    );
}

pub(crate) fn load_detected_bundle<S: 'static>(s: &mut S, path: PathBuf, hooks: Hooks<S>) {
    let write = hooks.write;
    let Some(handle) = (hooks.handle_of)(s) else {
        return;
    };
    let Some(modal) = write(s).import_modal_mut() else {
        return;
    };
    if modal.busy {
        return;
    }
    modal.busy = true;
    modal.error = None;

    spawn_worker(
        "shiv-rune-inspect-detected-bundle",
        move || -> Result<(PathBuf, BundlePreview), String> {
            let summary = interchange::inspect(&path).map_err(|e| e.to_string())?;
            Ok((path, summary))
        },
        move |res| {
            handle.update(move |app, _| {
                let p = write(app);
                let suggested = res
                    .as_ref()
                    .ok()
                    .and_then(|r| r.as_ref().ok())
                    .and_then(|(_, sum)| sum.profile_name.clone())
                    .map(|n| p.next_copy_name(&n));
                let Some(modal) = p.import_modal_mut() else {
                    return;
                };
                let empty_name = modal.name_input.text.trim().is_empty();
                modal.busy = false;
                match res {
                    Ok(Ok((folder, summary))) => {
                        modal.tab = ImportTab::Bundle;
                        modal.bundle_path = Some(folder);
                        modal.bundle_preview = Some(summary);
                        if empty_name && let Some(n) = suggested {
                            modal.name_input = rune::TextEdit::new(&n);
                        }
                    }
                    Ok(Err(err)) | Err(err) => modal.error = Some(err),
                }
            });
        },
    );
}

pub(crate) fn load_modprofile_file<S: 'static>(s: &mut S, path: PathBuf, hooks: Hooks<S>) {
    let write = hooks.write;
    let Some(handle) = (hooks.handle_of)(s) else {
        return;
    };
    let catalog = (hooks.catalog_snapshot)(s);
    let Some(modal) = write(s).import_modal_mut() else {
        return;
    };
    if modal.busy {
        return;
    }
    modal.busy = true;
    modal.error = None;

    spawn_worker(
        "shiv-rune-load-modprofile",
        move || -> Result<(Option<String>, SharePreview), String> {
            let prof = migrate::read_modprofile_file(&path).map_err(|e| e.to_string())?;
            Ok((
                prof.name.clone(),
                preview_from_mp1(&prof, "modprofile", &catalog),
            ))
        },
        move |res| {
            handle.update(move |app, _| {
                let p = write(app);
                let suggested = res
                    .as_ref()
                    .ok()
                    .and_then(|r| r.as_ref().ok())
                    .and_then(|(n, _)| n.as_deref())
                    .map(|n| p.next_copy_name(n));
                let Some(modal) = p.import_modal_mut() else {
                    return;
                };
                let empty_name = modal.name_input.text.trim().is_empty();
                modal.busy = false;
                match res {
                    Ok(Ok((_, preview))) => {
                        modal.tab = ImportTab::ShareCode;
                        modal.share_preview = Some(preview);
                        if empty_name && let Some(n) = suggested {
                            modal.name_input = rune::TextEdit::new(&n);
                        }
                    }
                    Ok(Err(err)) | Err(err) => modal.error = Some(err),
                }
            });
        },
    );
}

fn safe_download_url(raw: &str) -> bool {
    raw.starts_with("https://") && !raw.chars().any(char::is_control)
}

fn safe_stage_filename(raw: &str, fallback_idx: usize) -> String {
    let trimmed = raw.trim();
    if !trimmed.is_empty() && shiv_api::is_safe_basename(trimmed) {
        return trimmed.to_owned();
    }
    format!("shared-mod-{fallback_idx}.zip")
}

/// Worker body: downloads and installs a single shared mod into `staged`.
fn install_shared_mod_blocking(
    client: &Client,
    item: &ResolvedShareMod,
    index: usize,
    staged: &Path,
    paths: &GamePaths,
    cancel: &AtomicBool,
) -> Result<(), String> {
    let (url, file_name) = if let Some(dl) = item
        .shared
        .selected_downloads
        .as_ref()
        .and_then(|list| list.first())
        .or(item.shared.selected_download.as_ref())
        .filter(|dl| safe_download_url(&dl.url))
    {
        (dl.url.clone(), safe_stage_filename(&dl.file, index))
    } else {
        let downloads = client.downloads(&item.dto.id).map_err(|e| e.to_string())?;
        let first = downloads
            .into_iter()
            .find(|f| safe_download_url(&f.url))
            .ok_or_else(|| "No download URL returned".to_owned())?;
        (first.url, safe_stage_filename(&first.name, index))
    };

    let tmp = tempfile::tempdir().map_err(|e| e.to_string())?;
    let archive_path = tmp.path().join(file_name);
    client
        .fetch_cancellable(&url, &archive_path, cancel, |_, _| {}, None)
        .map_err(|e| e.to_string())?;

    let staged_paths = GamePaths {
        addons: staged.to_path_buf(),
        ..paths.clone()
    };
    let meta = ModMeta {
        mod_id: item.dto.id.clone(),
        name: item.dto.name.clone(),
        version: item.dto.version().map(str::to_owned),
        version_label: None,
        thumbnail_url: item.dto.effective_thumbnail_url().map(str::to_owned),
        nsfw: item.dto.is_nsfw,
        hero: item.dto.hero.clone(),
        category: item.dto.category.clone(),
    };
    let guard = InstallGuard::acquire(staged).map_err(|e| e.to_string())?;
    install_with_cancel(
        &archive_path,
        meta,
        &staged_paths,
        || game::running_at(&paths.root),
        cancel,
        guard.permit(),
    )
    .map(|_| ())
    .map_err(|e| e.to_string())
}

/// Worker body: downloads and stages each resolved shared mod with progress updates.
fn download_shared_mods_blocking<S: 'static>(
    client: &Client,
    items: &[super::ResolvedShareMod],
    staged: &Path,
    paths: &GamePaths,
    cancel: &Arc<AtomicBool>,
    ui_handle: &rune::AppHandle<S>,
    write: fn(&mut S) -> &mut super::ProfilesState,
) -> Result<usize, String> {
    let total = items.len();
    let mut installed = 0usize;
    for (idx, item) in items.iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            let _ = fs::remove_dir_all(staged);
            return Err(i18n::profiles_share_cancelled().into());
        }
        let item_name = item.dto.name.clone();
        ui_handle.update(move |app, _| {
            if let Some(m) = write(app).import_modal_mut() {
                m.progress = Some((idx + 1, total, item_name));
            }
        });
        match install_shared_mod_blocking(client, item, idx, staged, paths, cancel) {
            Ok(()) => installed += 1,
            Err(_) if cancel.load(Ordering::Relaxed) => {
                let _ = fs::remove_dir_all(staged);
                return Err(i18n::profiles_share_cancelled().into());
            }
            Err(e) => {
                shiv_app::log::line(format!("Skipped shared mod {}: {e}", item.dto.name));
            }
        }
    }
    Ok(installed)
}

pub(crate) fn run_share_import<S: 'static>(s: &mut S, hooks: Hooks<S>) {
    let write = hooks.write;
    let Some(handle) = (hooks.handle_of)(s) else {
        return;
    };
    let api_url = (hooks.api_url)(s);
    let st = write(s);
    let Some(modal) = st.import_modal_mut() else {
        return;
    };
    let name = modal.name_input.text.trim().to_owned();
    let desc = modal.desc_input.text.trim().to_owned();
    if modal.busy {
        return;
    }
    let Some(preview) = modal.share_preview.clone() else {
        return;
    };
    if preview.matched.is_empty() {
        return;
    }
    if name.is_empty() {
        modal.error = Some(i18n::profiles_err_name_required().into());
        return;
    }
    let cancel = Arc::new(AtomicBool::new(false));
    modal.cancel = Arc::clone(&cancel);
    modal.busy = true;
    modal.error = None;
    let ui_handle = handle.clone();

    spawn_worker(
        "shiv-rune-import-share",
        move || -> Result<(String, usize, usize), String> {
            let paths = locate_game().map_err(|e| e.to_string())?;
            if game::running_at(&paths.root) {
                return Err(i18n::profiles_game_running_locked().into());
            }
            let clean = profiles::check_new_name(&paths, &name).map_err(|e| e.to_string())?;
            let staged = profiles::staging_dir(&paths).map_err(|e| e.to_string())?;
            let client = Client::new(&api_url);
            let installed = download_shared_mods_blocking(
                &client,
                &preview.matched,
                &staged,
                &paths,
                &cancel,
                &ui_handle,
                write,
            )?;
            let skipped = preview.missing_remote_ids.len() + (preview.matched.len() - installed);
            if installed == 0 {
                let _ = fs::remove_dir_all(&staged);
                return Err("None of the shared mods could be installed".to_owned());
            }
            let desc_opt = (!desc.is_empty()).then_some(desc.as_str());
            let created =
                profiles::commit_staged_with_description(&paths, &staged, &clean, desc_opt)
                    .map_err(|e| {
                        let _ = fs::remove_dir_all(&staged);
                        e.to_string()
                    })?;
            Ok((created.name, installed, skipped))
        },
        move |res| {
            handle.update(move |app, _| {
                let p = write(app);
                match res {
                    Ok(Ok((created_name, installed, skipped))) => {
                        p.close_modal();
                        p.banner = Some((
                            Tone::Ok,
                            i18n::profiles_share_done_banner(installed, skipped, &created_name),
                        ));
                        refresh(app, true, hooks);
                    }
                    Ok(Err(err)) | Err(err) => {
                        if let Some(m) = p.import_modal_mut() {
                            m.busy = false;
                            m.progress = None;
                            m.error = Some(err);
                        }
                    }
                }
            });
        },
    );
}

pub(crate) fn generate_share_code<S: 'static>(s: &mut S, hooks: Hooks<S>) {
    let write = hooks.write;
    let Some(handle) = (hooks.handle_of)(s) else {
        return;
    };
    let api_url = (hooks.api_url)(s);
    let Some(modal) = write(s).share_modal_mut() else {
        return;
    };
    let (mods, load_order) = modal.selected_payload();
    if modal.busy || mods.is_empty() {
        return;
    }
    let name = modal.profile_name.clone();
    modal.busy = true;
    modal.error = None;

    spawn_worker(
        "shiv-rune-share-profile",
        move || -> Result<String, String> {
            Client::new(&api_url)
                .share_profile(&name, mods, load_order)
                .map_err(|e| e.to_string())
        },
        move |res| {
            handle.update(move |app, _| {
                let Some(m) = write(app).share_modal_mut() else {
                    return;
                };
                m.busy = false;
                match res {
                    Ok(Ok(id)) => m.generated_code = Some(id),
                    Ok(Err(err)) | Err(err) => m.error = Some(err),
                }
            });
        },
    );
}

pub(crate) fn copy_share_code<S: 'static>(s: &mut S, hooks: Hooks<S>) {
    let write = hooks.write;
    let Some(code) = write(s)
        .share_modal()
        .and_then(|m| m.generated_code.clone())
    else {
        return;
    };
    let handle = (hooks.handle_of)(s);
    clipboard::copy_text(code, handle, move |app, res| {
        if let Some(m) = write(app).share_modal_mut() {
            match res {
                Ok(()) => m.copied = true,
                Err(err) => m.error = Some(err),
            }
        }
    });
}
