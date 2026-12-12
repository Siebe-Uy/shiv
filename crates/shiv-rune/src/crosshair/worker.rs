//! Background workers for Crosshair Studio: Steam/game config I/O, `machine_convars` import,
//! saved presets persistence, and DL. share-code encode/decode over clipboard + deadlock-api.

#[cfg(not(target_arch = "wasm32"))]
use arboard::Clipboard;
use rune::TextEdit;
use shiv_app::game_locator::locate_game;
use shiv_app::runtime::spawn_worker;
use shiv_core::complock;
use shiv_core::crosshair::{
    self, CrosshairConfig, CrosshairPreset, CrosshairPresetStore, from_share_code_values,
    is_share_code, load_presets_from, new_preset_id, presets_path, save_presets_to,
    to_share_code_params,
};
use shiv_core::game;

use super::{CrosshairFlash, Hooks, PresetRailMode};
use crate::i18n;
use crate::ui_kit::Tone;

enum LoadedOrigin {
    Steam,
    GameConvars,
    Default,
}

struct ReloadPayload {
    loaded: Option<CrosshairConfig>,
    origin: LoadedOrigin,
    themed_enabled: bool,
    hud_on: bool,
    acc_label: Option<String>,
    presets: CrosshairPresetStore,
}

/// Worker body: loads Steam/game crosshair settings and saved presets.
fn reload_blocking(account_override: Option<u32>) -> Result<ReloadPayload, String> {
    let presets = presets_path().map_or_default(|p| load_presets_from(&p));
    let paths = locate_game().map_err(|e| e.to_string())?;
    let hud_on = complock::hud_installed(&paths.addons);
    let steam = crosshair::locate_steam().map_err(|e| e.to_string())?;
    let user_dir = crosshair::user_dir_for(&steam, account_override).map_err(|e| e.to_string())?;
    let loaded_state = crosshair::load_state(&paths, &user_dir).map_err(|e| e.to_string())?;
    let acc_id = user_dir
        .parent()
        .and_then(|p| p.file_name())
        .and_then(|n| n.to_str())
        .unwrap_or_else(|| i18n::crosshair_unknown_account())
        .to_owned();

    if let Some(cfg) = loaded_state.config {
        return Ok(ReloadPayload {
            loaded: Some(cfg),
            origin: LoadedOrigin::Steam,
            themed_enabled: loaded_state.themed_enabled,
            hud_on,
            acc_label: Some(i18n::crosshair_steam_account(&acc_id)),
            presets,
        });
    }

    if let Ok(Some(cfg)) = crosshair::import_from_machine_convars(&paths) {
        return Ok(ReloadPayload {
            loaded: Some(cfg),
            origin: LoadedOrigin::GameConvars,
            themed_enabled: loaded_state.themed_enabled,
            hud_on,
            acc_label: Some(i18n::crosshair_steam_account(&acc_id)),
            presets,
        });
    }

    Ok(ReloadPayload {
        loaded: None,
        origin: LoadedOrigin::Default,
        themed_enabled: loaded_state.themed_enabled,
        hud_on,
        acc_label: Some(i18n::crosshair_steam_account(&acc_id)),
        presets,
    })
}

pub(crate) fn reload<S: 'static>(s: &mut S, force: bool, hooks: Hooks<S>) {
    let write = hooks.write;
    if !force && (write(s).loaded_once || write(s).busy) {
        return;
    }
    let Some(handle) = (hooks.handle_of)(s) else {
        return;
    };
    let account_override = (hooks.account_override)(s);
    write(s).busy = true;

    spawn_worker(
        "shiv-rune-crosshair-load",
        move || reload_blocking(account_override),
        move |res| {
            handle.update(move |app, _| {
                let c = write(app);
                c.busy = false;
                c.loaded_once = true;
                match res {
                    Ok(Ok(payload)) => {
                        c.themed_warning = payload.themed_enabled;
                        c.hud_installed = payload.hud_on;
                        c.steam_account_label = payload.acc_label;
                        c.presets = payload.presets.presets;
                        c.active_preset_id = payload.presets.active_preset_id;
                        if let Some(cfg) = payload.loaded {
                            c.config = cfg;
                            c.saved = Some(cfg);
                            c.origin_label = match payload.origin {
                                LoadedOrigin::Steam => i18n::crosshair_origin_loaded_steam().into(),
                                LoadedOrigin::GameConvars => {
                                    i18n::crosshair_origin_loaded_game().into()
                                }
                                LoadedOrigin::Default => {
                                    i18n::crosshair_origin_default_preset().into()
                                }
                            };
                        } else {
                            c.config = CrosshairConfig::default();
                            c.saved = None;
                            c.origin_label = i18n::crosshair_origin_default_preset().into();
                        }
                        c.dirty = false;
                    }
                    Ok(Err(err)) | Err(err) => {
                        c.origin_label = i18n::crosshair_origin_load_failed().into();
                        c.result_banner = Some((Tone::Warn, err, None));
                    }
                }
            });
        },
    );
}

pub(super) fn import_from_game<S: 'static>(s: &mut S, hooks: Hooks<S>) {
    let write = hooks.write;
    if write(s).busy {
        return;
    }
    let Some(handle) = (hooks.handle_of)(s) else {
        return;
    };
    let account_override = (hooks.account_override)(s);
    let st = write(s);
    st.busy = true;
    st.result_banner = None;

    spawn_worker(
        "shiv-rune-crosshair-import",
        move || -> Result<Option<CrosshairConfig>, String> {
            let paths = locate_game().map_err(|e| e.to_string())?;
            if let Some(cfg) =
                crosshair::import_from_machine_convars(&paths).map_err(|e| e.to_string())?
            {
                return Ok(Some(cfg));
            }
            let steam = crosshair::locate_steam().map_err(|e| e.to_string())?;
            let user_dir =
                crosshair::user_dir_for(&steam, account_override).map_err(|e| e.to_string())?;
            crosshair::load(&paths, &user_dir).map_err(|e| e.to_string())
        },
        move |res| {
            handle.update(move |app, tx| {
                let c = write(app);
                c.busy = false;
                match res {
                    Ok(Ok(Some(cfg))) => {
                        c.config = cfg;
                        c.mark_dirty();
                        c.set_flash(CrosshairFlash::Imported, tx);
                    }
                    Ok(Ok(None)) => {
                        c.result_banner =
                            Some((Tone::Warn, i18n::crosshair_import_none().into(), None));
                    }
                    Ok(Err(err)) | Err(err) => {
                        c.result_banner = Some((
                            Tone::Danger,
                            i18n::crosshair_import_failed().into(),
                            Some(err),
                        ));
                    }
                }
            });
        },
    );
}

pub(super) fn apply_crosshair<S: 'static>(s: &mut S, hooks: Hooks<S>) {
    let write = hooks.write;
    if write(s).busy {
        return;
    }
    let Some(handle) = (hooks.handle_of)(s) else {
        return;
    };
    let account_override = (hooks.account_override)(s);
    let st = write(s);
    let cfg = st.config;
    let on_applied = hooks.on_applied;
    st.busy = true;
    st.result_banner = None;

    spawn_worker(
        "shiv-rune-crosshair-apply",
        move || -> Result<bool, String> {
            let paths = locate_game().map_err(|e| e.to_string())?;
            let running = game::running_at(&paths.root);
            let steam = crosshair::locate_steam().map_err(|e| e.to_string())?;
            let user_dir =
                crosshair::user_dir_for(&steam, account_override).map_err(|e| e.to_string())?;
            crosshair::apply(&paths, &user_dir, &cfg).map_err(|e| e.to_string())?;
            Ok(running)
        },
        move |res| {
            handle.update(move |app, _| {
                let c = write(app);
                c.busy = false;
                match res {
                    Ok(Ok(running)) => {
                        c.saved = Some(cfg);
                        c.dirty = false;
                        c.themed_warning = false;
                        c.origin_label = i18n::crosshair_origin_applied().into();
                        let sub = if running {
                            Some(i18n::crosshair_applied_running_hint().into())
                        } else {
                            None
                        };
                        c.result_banner =
                            Some((Tone::Ok, i18n::crosshair_applied_ok().into(), sub));
                        on_applied(app);
                    }
                    Ok(Err(err)) | Err(err) => {
                        c.result_banner = Some((
                            Tone::Danger,
                            i18n::crosshair_apply_failed().into(),
                            Some(err),
                        ));
                    }
                }
            });
        },
    );
}

#[cfg(target_arch = "wasm32")]
pub(super) fn copy_share_code<S: 'static>(_s: &mut S, _hooks: Hooks<S>) {}

#[cfg(not(target_arch = "wasm32"))]
pub(super) fn copy_share_code<S: 'static>(s: &mut S, hooks: Hooks<S>) {
    let write = hooks.write;
    if write(s).code_busy {
        return;
    }
    let Some(handle) = (hooks.handle_of)(s) else {
        return;
    };
    let st = write(s);
    let cfg = st.config;
    st.code_busy = true;
    st.result_banner = None;

    spawn_worker(
        "shiv-rune-crosshair-encode",
        move || -> Result<(), String> {
            let params = to_share_code_params(&cfg);
            let code = shiv_api::encode_crosshair_code(&params).map_err(|e| e.to_string())?;
            let mut board = Clipboard::new().map_err(|e| e.to_string())?;
            board.set_text(code).map_err(|e| e.to_string())
        },
        move |res| {
            handle.update(move |app, tx| {
                let c = write(app);
                c.code_busy = false;
                match res {
                    Ok(Ok(())) => c.set_flash(CrosshairFlash::CodeCopied, tx),
                    Ok(Err(err)) | Err(err) => {
                        c.result_banner = Some((
                            Tone::Danger,
                            i18n::crosshair_code_failed().into(),
                            Some(err),
                        ));
                    }
                }
            });
        },
    );
}

#[cfg(not(target_arch = "wasm32"))]
enum PasteCodeOutcome {
    Decoded(CrosshairConfig),
    NotAShareCode,
}

#[cfg(target_arch = "wasm32")]
pub(super) fn paste_share_code<S: 'static>(_s: &mut S, _hooks: Hooks<S>) {}

#[cfg(not(target_arch = "wasm32"))]
pub(super) fn paste_share_code<S: 'static>(s: &mut S, hooks: Hooks<S>) {
    let write = hooks.write;
    if write(s).code_busy {
        return;
    }
    let Some(handle) = (hooks.handle_of)(s) else {
        return;
    };
    let st = write(s);
    let current = st.config;
    st.code_busy = true;
    st.result_banner = None;

    spawn_worker(
        "shiv-rune-crosshair-decode",
        move || -> Result<PasteCodeOutcome, String> {
            let mut board = Clipboard::new().map_err(|e| e.to_string())?;
            let raw = board.get_text().map_err(|e| e.to_string())?;
            let trimmed = raw.trim();
            if !is_share_code(trimmed) {
                return Ok(PasteCodeOutcome::NotAShareCode);
            }
            let map = shiv_api::decode_crosshair_code(trimmed).map_err(|e| e.to_string())?;
            Ok(PasteCodeOutcome::Decoded(from_share_code_values(
                &map, &current,
            )))
        },
        move |res| {
            handle.update(move |app, tx| {
                let c = write(app);
                c.code_busy = false;
                match res {
                    Ok(Ok(PasteCodeOutcome::Decoded(decoded))) => {
                        c.config = decoded;
                        c.mark_dirty();
                        c.set_flash(CrosshairFlash::CodePasted, tx);
                    }
                    Ok(Ok(PasteCodeOutcome::NotAShareCode)) => {
                        c.result_banner = Some((
                            Tone::Warn,
                            i18n::crosshair_code_no_share_code().into(),
                            None,
                        ));
                    }
                    Ok(Err(err)) | Err(err) => {
                        c.result_banner = Some((
                            Tone::Danger,
                            i18n::crosshair_code_failed().into(),
                            Some(err),
                        ));
                    }
                }
            });
        },
    );
}

pub(super) fn save_preset<S: 'static>(s: &mut S, hooks: Hooks<S>) {
    let write = hooks.write;
    let Some(handle) = (hooks.handle_of)(s) else {
        return;
    };
    let st = write(s);
    let name = st.preset_name_input.text.trim().to_owned();
    if name.is_empty() || matches!(st.rail_mode, PresetRailMode::Naming { saving: true }) {
        return;
    }
    let cfg = st.config;
    st.rail_mode = PresetRailMode::Naming { saving: true };

    spawn_worker(
        "shiv-rune-crosshair-preset-save",
        move || -> Result<CrosshairPresetStore, String> {
            let Some(path) = presets_path() else {
                return Err("settings directory unavailable".to_owned());
            };
            let mut store = load_presets_from(&path);
            store.presets.push(CrosshairPreset {
                id: new_preset_id(),
                name,
                config: cfg,
                created_at: String::new(),
            });
            save_presets_to(&path, &store).map_err(|e| e.to_string())?;
            Ok(store)
        },
        move |res| {
            handle.update(move |app, _| {
                let c = write(app);
                match res {
                    Ok(Ok(store)) => {
                        c.presets = store.presets;
                        c.active_preset_id = store.active_preset_id;
                        c.rail_mode = PresetRailMode::Idle;
                        c.preset_name_input = TextEdit::new("");
                    }
                    Ok(Err(err)) | Err(err) => {
                        c.rail_mode = PresetRailMode::Naming { saving: false };
                        c.result_banner = Some((
                            Tone::Danger,
                            i18n::crosshair_presets_save_failed().into(),
                            Some(err),
                        ));
                    }
                }
            });
        },
    );
}

pub(super) fn delete_preset<S: 'static>(s: &mut S, id: String, hooks: Hooks<S>) {
    let write = hooks.write;
    let Some(handle) = (hooks.handle_of)(s) else {
        return;
    };
    spawn_worker(
        "shiv-rune-crosshair-preset-del",
        move || -> Result<CrosshairPresetStore, String> {
            let Some(path) = presets_path() else {
                return Err("settings directory unavailable".to_owned());
            };
            let mut store = load_presets_from(&path);
            store.presets.retain(|p| p.id != id);
            if store.active_preset_id.as_deref() == Some(id.as_str()) {
                store.active_preset_id = None;
            }
            save_presets_to(&path, &store).map_err(|e| e.to_string())?;
            Ok(store)
        },
        move |res| {
            handle.update(move |app, _| {
                let c = write(app);
                if let Ok(Ok(store)) = res {
                    c.presets = store.presets;
                    c.active_preset_id = store.active_preset_id;
                }
            });
        },
    );
}

pub(super) fn apply_preset<S: 'static>(s: &mut S, id: String, hooks: Hooks<S>) {
    let write = hooks.write;
    if write(s).busy {
        return;
    }
    let Some(handle) = (hooks.handle_of)(s) else {
        return;
    };
    let account_override = (hooks.account_override)(s);
    let on_applied = hooks.on_applied;
    let local_cfg = write(s)
        .presets
        .iter()
        .find(|p| p.id == id)
        .map(|p| p.config);
    let Some(cfg) = local_cfg else {
        return;
    };
    write(s).busy = true;
    write(s).result_banner = None;

    spawn_worker(
        "shiv-rune-crosshair-preset-apply",
        move || -> Result<(bool, Option<String>), String> {
            let paths = locate_game().map_err(|e| e.to_string())?;
            let running = game::running_at(&paths.root);
            let steam = crosshair::locate_steam().map_err(|e| e.to_string())?;
            let user_dir =
                crosshair::user_dir_for(&steam, account_override).map_err(|e| e.to_string())?;
            crosshair::apply(&paths, &user_dir, &cfg).map_err(|e| e.to_string())?;
            let active = if let Some(path) = presets_path() {
                let mut store = load_presets_from(&path);
                store.active_preset_id = Some(id.clone());
                save_presets_to(&path, &store).map_err(|e| e.to_string())?;
                store.active_preset_id
            } else {
                Some(id)
            };
            Ok((running, active))
        },
        move |res| {
            handle.update(move |app, _| {
                let c = write(app);
                c.busy = false;
                match res {
                    Ok(Ok((running, active))) => {
                        c.config = cfg;
                        c.saved = Some(cfg);
                        c.dirty = false;
                        c.active_preset_id = active;
                        c.themed_warning = false;
                        c.origin_label = i18n::crosshair_origin_applied().into();
                        let sub = if running {
                            Some(i18n::crosshair_applied_running_hint().into())
                        } else {
                            None
                        };
                        c.result_banner =
                            Some((Tone::Ok, i18n::crosshair_applied_ok().into(), sub));
                        on_applied(app);
                    }
                    Ok(Err(err)) | Err(err) => {
                        c.result_banner = Some((
                            Tone::Danger,
                            i18n::crosshair_apply_failed().into(),
                            Some(err),
                        ));
                    }
                }
            });
        },
    );
}

pub(super) fn clear_active_preset<S: 'static>(s: &mut S, hooks: Hooks<S>) {
    let write = hooks.write;
    let Some(handle) = (hooks.handle_of)(s) else {
        return;
    };
    spawn_worker(
        "shiv-rune-crosshair-preset-clear",
        move || -> Result<(), String> {
            let Some(path) = presets_path() else {
                return Ok(());
            };
            let mut store = load_presets_from(&path);
            store.active_preset_id = None;
            save_presets_to(&path, &store).map_err(|e| e.to_string())
        },
        move |res| {
            handle.update(move |app, _| {
                if let Ok(Ok(())) = res {
                    write(app).active_preset_id = None;
                }
            });
        },
    );
}
