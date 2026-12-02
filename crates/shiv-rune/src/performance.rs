//! Shared `CompLock` & `Gameinfo.gi` deployment, `ConVar` catalog editor, presets, and sticky pending-changes drawer.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use rune::tok::{radius, type_};
use rune::{AppHandle, Cursor, El, ScrollSpec, TextEdit, col, el, icon, row, spacer, text};
use rune_kit::{Button, ButtonVariant, ControlSize, Kit, Slider, Switch};
use shiv_api::Client;
use shiv_app::format::fmt_size;
use shiv_app::game_locator::locate_game;
use shiv_app::runtime::{release_freed_memory, spawn_worker};
use shiv_core::complock::{
    self, BuilderPak, PackLoad, Pak, adopt_reused, claim_reusable, locate_reusable, part_url,
    revision, unpack_pak,
};
use shiv_core::game;
use shiv_core::install::{
    InstallError, InstallGuard, ModMeta, SlotChoice, install_files_in_slots, uninstall_with,
};
use shiv_core::perf::{
    self, Catalog, CatalogCache, ConfigEntry, ConvarKind, ConvarMeta, Tier, values_equal,
};
use shiv_core::sidecar;

use crate::activity::{ActivityState, RetryTarget};
use crate::conflict::ConflictState;
use crate::i18n;
use crate::icons;
use crate::theme::Palette;
use crate::ui_kit::{self, CARD_TITLE, KICKER, MICRO_MONO, Tone};

const API_BASE: &str = "https://api.deadlockmods.app/api";
const SHOWCASE_CATALOG_JSON: &[u8] = br#"{"schemaVersion":1,"version":"6860","generatedAt":"2026-11-27T00:00:00Z","categories":[{"id":"render","label":"Rendering","weight":1}],"convars":[{"name":"r_aspectratio","kind":"float","default":"0","min":0.0,"max":2.6,"step":0.05,"category":"render","help":"Field of view aspect scale."},{"name":"r_shadows","kind":"bool","default":"1","category":"render","help":"Enable dynamic scene shadows."},{"name":"cl_disable_ragdolls","kind":"bool","default":"false","category":"render","help":"Disable ragdoll simulation."}],"stock":[],"community":[],"presets":[{"id":"sweaty-sample","name":"Sweaty","author":"Shiv","tier":"sweaty","blurb":"Sample sweaty preset","recommended":true,"source":{"kind":"bundled"},"entries":[{"path":["ConVars","r_shadows"],"value":"0"},{"path":["ConVars","cl_disable_ragdolls"],"value":"true"}]}],"rules":{"excludedSections":[],"guardedSections":[],"denied":[]}}"#;

/// Metadata about an installed CompLock pak on disk.
#[derive(Clone, Debug)]
pub(crate) struct InstalledPackInfo {
    pub(crate) version: Option<String>,
    pub(crate) enabled: bool,
}

/// Download/install progress state for a single CompLock pack id.
#[derive(Clone, Debug)]
pub(crate) struct PackTransfer {
    pub(crate) label: String,
    pub(crate) pct: u8,
    pub(crate) cancel: Arc<AtomicBool>,
}

/// Complete state shared between `CompLock` and `Gameinfo.gi` (`Performance`) screens.
#[allow(clippy::struct_excessive_bools)]
pub(crate) struct PerfState {
    pub(crate) installed_packs: BTreeMap<String, InstalledPackInfo>,
    pub(crate) builder_hpbars: Option<BuilderPak>,
    pub(crate) builder_hitsound: bool,
    pub(crate) complock_active_on_disk: bool,
    pub(crate) has_gameinfo_backup: bool,
    pub(crate) remove_complock_confirm: bool,
    pub(crate) switch_notice: Option<String>,
    pub(crate) pack_transfers: BTreeMap<String, PackTransfer>,
    pub(crate) pack_banner: Option<(Tone, String)>,

    pub(crate) catalog: Option<Catalog>,
    pub(crate) catalog_error: Option<String>,
    pub(crate) loading_catalog: bool,
    pub(crate) current_entries: Vec<ConfigEntry>,
    pub(crate) pending: Vec<ConfigEntry>,
    pub(crate) search: TextEdit,
    pub(crate) selected_convar: Option<String>,
    pub(crate) editor_value_input: TextEdit,
    pub(crate) review_open: bool,
    pub(crate) applying: bool,
    pub(crate) apply_banner: Option<(Tone, String, Option<String>)>,
}

impl PerfState {
    pub(crate) fn new() -> Self {
        Self {
            installed_packs: BTreeMap::new(),
            builder_hpbars: None,
            builder_hitsound: false,
            complock_active_on_disk: false,
            has_gameinfo_backup: false,
            remove_complock_confirm: false,
            switch_notice: None,
            pack_transfers: BTreeMap::new(),
            pack_banner: None,
            catalog: None,
            catalog_error: None,
            loading_catalog: false,
            current_entries: Vec::new(),
            pending: Vec::new(),
            search: TextEdit::new(""),
            selected_convar: None,
            editor_value_input: TextEdit::new(""),
            review_open: false,
            applying: false,
            apply_banner: None,
        }
    }

    pub(crate) fn presets_locked(&self) -> bool {
        self.installed_packs.values().any(|p| p.enabled)
    }

    pub(crate) fn drop_heavy_caches(&mut self) {
        if self.catalog.is_some() {
            self.catalog = None;
            release_freed_memory();
        }
    }

    pub(crate) fn stage_entry(&mut self, path: Vec<String>, value: Option<String>) {
        self.apply_banner = None;
        let current = self
            .current_entries
            .iter()
            .find(|e| e.path == path)
            .and_then(|e| e.value.as_ref());
        let matches_disk = match (&current, &value) {
            (Some(a), Some(b)) => values_equal(a, b),
            _ => false,
        };
        self.pending.retain(|e| e.path != path);
        if !matches_disk {
            self.pending.push(ConfigEntry { path, value });
        }
    }

    pub(crate) fn revert_path(&mut self, path: &[String]) {
        self.pending.retain(|e| e.path != path);
    }

    pub(crate) fn discard_all(&mut self) {
        self.pending.clear();
        self.review_open = false;
    }

    pub(crate) fn stage_complock_profile(&mut self, pack: &PackLoad, fov: &str) {
        let mut seen = BTreeSet::new();
        for mut e in complock::entries() {
            if let Some(name) = e.path.last()
                && name == "r_aspectratio"
                && !fov.is_empty()
            {
                e.value = Some(fov.to_owned());
            }
            seen.insert(e.path.clone());
            self.stage_entry(e.path, e.value);
        }
        let _ = pack;
        self.apply_banner = if self.pending.is_empty() {
            Some((
                Tone::Ok,
                "gameinfo.gi already matches the CompLock profile.".to_owned(),
                Some(
                    "Your FOV and CompLock engine ConVars are already written on disk.".to_owned(),
                ),
            ))
        } else {
            Some((
                Tone::Info,
                format!(
                    "Staged {} CompLock setting(s) for gameinfo.gi.",
                    self.pending.len()
                ),
                Some(
                    "Click 'Apply' in the bar below to write gameinfo.gi (original backup is saved automatically)."
                        .to_owned(),
                ),
            ))
        };
    }

    pub(crate) fn apply_tier_preset(&mut self, tier: Tier) {
        if self.presets_locked() {
            return;
        }
        let Some(cat) = &self.catalog else {
            return;
        };
        let entries = cat.preset(tier);
        let admitted = cat.admitted(&entries);
        for e in admitted.entries {
            self.stage_entry(e.path, e.value);
        }
        if admitted.skipped > 0 {
            self.apply_banner = Some((
                Tone::Info,
                format!(
                    "Staged {} preset ({} blocked convars skipped).",
                    tier.label(),
                    admitted.skipped
                ),
                None,
            ));
        }
    }

    #[allow(clippy::option_option)]
    pub(crate) fn effective_value(&self, path: &[String]) -> Option<Option<&str>> {
        if let Some(p) = self.pending.iter().find(|e| e.path == path) {
            return Some(p.value.as_deref());
        }
        self.current_entries
            .iter()
            .find(|e| e.path == path)
            .map(|e| e.value.as_deref())
    }

    pub(crate) fn select_convar(&mut self, name: String) {
        let path = vec!["ConVars".to_owned(), name.clone()];
        let val = self
            .effective_value(&path)
            .flatten()
            .unwrap_or("")
            .to_owned();
        self.selected_convar = Some(name);
        self.editor_value_input.text = val;
    }

    pub(crate) fn cancel_pack(&mut self, pack_id: &str) {
        if let Some(t) = self.pack_transfers.get(pack_id) {
            t.cancel.store(true, Ordering::Relaxed);
        }
    }

    pub(crate) fn seed_showcase(&mut self) {
        self.installed_packs.clear();
        self.installed_packs.insert(
            "complock-hud".into(),
            InstalledPackInfo {
                version: None,
                enabled: true,
            },
        );
        self.builder_hitsound = true;
        self.builder_hpbars = Some(BuilderPak::HpBars { custom: true });
        self.has_gameinfo_backup = true;
        self.remove_complock_confirm = false;
        self.current_entries = vec![
            ConfigEntry {
                path: vec!["ConVars".into(), "r_aspectratio".into()],
                value: Some("2.15".into()),
            },
            ConfigEntry {
                path: vec!["ConVars".into(), "cl_disable_ragdolls".into()],
                value: Some("true".into()),
            },
        ];
        self.pending = vec![ConfigEntry {
            path: vec!["ConVars".into(), "r_shadows".into()],
            value: Some("0".into()),
        }];
        self.catalog = CatalogCache::default_dir()
            .and_then(|d| CatalogCache::new(d).load())
            .map(|(_, c)| c)
            .or_else(|| Catalog::parse(SHOWCASE_CATALOG_JSON).ok());
        if self.selected_convar.is_none() {
            self.select_convar("r_shadows".into());
        }
    }
}

/// Host hooks wiring CompLock & `Gameinfo.gi` to Activity, Conflict/Slots, and Launch.
pub(crate) struct Hooks<S: 'static> {
    pub(crate) write: fn(&mut S) -> &mut PerfState,
    pub(crate) write_activity: fn(&mut S) -> &mut ActivityState,
    pub(crate) write_conflict: fn(&mut S) -> &mut ConflictState,
    pub(crate) handle_of: fn(&S) -> Option<AppHandle<S>>,
    pub(crate) on_installed_changed: fn(&mut S),
}

impl<S: 'static> Clone for Hooks<S> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<S: 'static> Copy for Hooks<S> {}

type DiskScanPayload = (
    BTreeMap<String, InstalledPackInfo>,
    Option<BuilderPak>,
    bool,
    bool,
    bool,
    Vec<ConfigEntry>,
    Option<Result<Catalog, String>>,
);

/// Worker body: scans installed CompLock packs and fetches the performance catalog.
fn scan_disk_blocking(load_catalog: bool) -> DiskScanPayload {
    let paths = locate_game().ok();
    let mut installed = BTreeMap::new();
    let mut hp_builder = None;
    let mut hitsound_on = false;
    let mut current = Vec::new();
    let mut complock_disk = false;
    let mut has_backup = false;

    if let Some(ref p) = paths {
        let grouped = sidecar::group(&p.addons);
        for m in &grouped {
            if let Some(ref sc) = m.sidecar
                && sc.mod_id.starts_with("complock-")
            {
                installed.insert(
                    sc.mod_id.clone(),
                    InstalledPackInfo {
                        version: sc.version.clone(),
                        enabled: m.is_enabled(),
                    },
                );
            }
            if m.is_enabled() {
                for vpk in &m.vpks {
                    if !vpk.enabled {
                        continue;
                    }
                    if let Some(kind) = complock::detect_builder_pak(&vpk.file, m.sidecar.as_ref())
                    {
                        match kind {
                            BuilderPak::HpBars { .. } => hp_builder = Some(kind),
                            BuilderPak::Hitsound => hitsound_on = true,
                        }
                    }
                }
            }
        }
        has_backup = perf::original_backup_path(p).exists()
            || p.gameinfo.with_file_name("gameinfo.gi.bak").exists();
        if let Ok(cur) = perf::read_current(p) {
            current = cur;
            complock_disk = !current.is_empty() && !installed.is_empty();
        }
    }

    let catalog_res = if load_catalog {
        let cache = CatalogCache::default_dir().map(CatalogCache::new);
        let cached = cache.as_ref().and_then(CatalogCache::load);
        let etag = cached.as_ref().and_then(|(e, _)| e.as_deref());
        let client = Client::new(API_BASE);
        match client.perf_catalog(etag) {
            Ok(Some((new_tag, bytes))) => {
                if let Some(ref c) = cache {
                    c.store(&new_tag, &bytes).map_err(|e| e.to_string())
                } else {
                    Catalog::parse(&bytes).map_err(|e| e.to_string())
                }
            }
            Ok(None) => cached
                .map(|(_, c)| c)
                .ok_or_else(|| "Performance catalog not cached.".to_owned()),
            Err(err) => cached.map(|(_, c)| c).ok_or_else(|| err.to_string()),
        }
    } else {
        Err(String::new())
    };

    (
        installed,
        hp_builder,
        hitsound_on,
        complock_disk,
        has_backup,
        current,
        load_catalog.then_some(catalog_res),
    )
}

pub(crate) fn refresh_disk_state<S: 'static>(s: &mut S, load_catalog: bool, hooks: Hooks<S>) {
    let write = hooks.write;
    let Some(handle) = (hooks.handle_of)(s) else {
        return;
    };
    let st = write(s);
    if load_catalog && !st.loading_catalog && st.catalog.is_none() {
        st.loading_catalog = true;
    }

    spawn_worker(
        "shiv-rune-perf-load",
        move || scan_disk_blocking(load_catalog),
        move |res| {
            let Ok((
                installed,
                hp_builder,
                hitsound_on,
                complock_disk,
                has_backup,
                current,
                cat_opt,
            )) = res
            else {
                return;
            };
            handle.update(move |app, _| {
                let p = write(app);
                p.installed_packs = installed;
                p.builder_hpbars = hp_builder;
                p.builder_hitsound = hitsound_on;
                p.complock_active_on_disk = complock_disk;
                p.has_gameinfo_backup = has_backup;
                p.current_entries = current;
                if let Some(cat_res) = cat_opt {
                    p.loading_catalog = false;
                    match cat_res {
                        Ok(cat) => {
                            p.catalog = Some(cat);
                            p.catalog_error = None;
                            if p.selected_convar.is_none()
                                && let Some(first) =
                                    p.catalog.as_ref().and_then(|c| c.convars().first())
                            {
                                let name = first.name.clone();
                                p.select_convar(name);
                            }
                        }
                        Err(err) => p.catalog_error = Some(err),
                    }
                }
            });
        },
    );
}

#[derive(Clone)]
pub(crate) struct PackInstallRequest {
    pub(crate) mod_id: String,
    pub(crate) title: String,
    pub(crate) pak: Pak,
    pub(crate) auto_stage_fov: String,
    pub(crate) is_update: bool,
}

type StagedPackParts = (Vec<PathBuf>, Vec<(usize, shiv_core::complock::Part)>);

/// Worker body: downloads and unpacks CompLock pack parts into `staging_dir`.
#[allow(clippy::too_many_arguments)]
fn download_pack_parts_blocking<S: 'static>(
    req: &PackInstallRequest,
    mod_id: &str,
    transfer_key: &str,
    total_csize: u64,
    addons_dir: &std::path::Path,
    staging_dir: &std::path::Path,
    cancel: &Arc<AtomicBool>,
    handle: &AppHandle<S>,
    hooks: Hooks<S>,
) -> Result<StagedPackParts, String> {
    let write = hooks.write;
    let write_act = hooks.write_activity;
    let client = Client::new(API_BASE);
    let mut final_paths = Vec::with_capacity(req.pak.parts.len());
    let mut reused_records = Vec::new();
    let mut base_done: u64 = 0;

    for (part_idx, part) in req.pak.parts.iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            return Err("Cancelled".to_owned());
        }
        if let Ok(Some(_)) = locate_reusable(addons_dir, part) {
            reused_records.push((part_idx, part.clone()));
            final_paths.push(staging_dir.join(&part.name));
            base_done = base_done.saturating_add(part.csize);
            continue;
        }
        let staged_vpk = staging_dir.join(&part.name);
        let mut piece_paths = Vec::with_capacity(part.urls.len());
        for (u_idx, raw_url) in part.urls.iter().enumerate() {
            let full_url =
                part_url(raw_url).ok_or_else(|| format!("Invalid piece URL: {raw_url}"))?;
            let piece_file = staging_dir.join(format!("{part_idx}_{u_idx}.z"));
            let h = handle.clone();
            let mid = mod_id.to_owned();
            let tkey = transfer_key.to_owned();
            let ttl = req.title.clone();
            client
                .fetch_cancellable(
                    &full_url,
                    &piece_file,
                    cancel,
                    move |done, _| {
                        let sum = base_done.saturating_add(done);
                        #[allow(
                            clippy::cast_possible_truncation,
                            clippy::cast_precision_loss,
                            clippy::cast_sign_loss
                        )]
                        let pct = if total_csize > 0 {
                            ((sum as f64 / total_csize as f64) * 100.0)
                                .round()
                                .clamp(0.0, 100.0) as u8
                        } else {
                            0
                        };
                        let m2 = mid.clone();
                        let tk2 = tkey.clone();
                        let tt2 = ttl.clone();
                        h.update(move |app, _| {
                            if let Some(tr) = write(app).pack_transfers.get_mut(&m2) {
                                tr.pct = pct;
                                tr.label = format!("Downloading {tt2} {pct}%");
                            }
                            write_act(app).update_progress(
                                &tk2,
                                sum,
                                (total_csize > 0).then_some(total_csize),
                            );
                        });
                    },
                    None,
                )
                .map_err(|e| e.to_string())?;
            base_done = base_done.saturating_add(fs::metadata(&piece_file).map_or(0, |m| m.len()));
            piece_paths.push(piece_file);
        }
        unpack_pak(
            &piece_paths,
            &staged_vpk,
            part.crc,
            part.size,
            part.csize,
            part.urls.first().map_or("", String::as_str),
        )?;
        final_paths.push(staged_vpk);
    }
    Ok((final_paths, reused_records))
}

/// Worker body: downloads and installs a CompLock pack under the install guard.
#[allow(clippy::too_many_arguments)]
fn download_and_install_pack_blocking<S: 'static>(
    req: &PackInstallRequest,
    pack_snapshot: &Arc<PackLoad>,
    mod_id: &str,
    transfer_key: &str,
    total_csize: u64,
    reserved_last: u32,
    cancel: &Arc<AtomicBool>,
    handle: &AppHandle<S>,
    hooks: Hooks<S>,
) -> Result<Vec<PathBuf>, String> {
    let write_act = hooks.write_activity;
    let write_conf = hooks.write_conflict;
    let paths = locate_game().map_err(|e| e.to_string())?;
    if game::running_at(&paths.root) {
        return Err("Close Deadlock before installing CompLock packs.".to_owned());
    }
    let tempdir = tempfile::tempdir().map_err(|e| e.to_string())?;
    let (final_paths, reused_records) = download_pack_parts_blocking(
        req,
        mod_id,
        transfer_key,
        total_csize,
        &paths.addons,
        tempdir.path(),
        cancel,
        handle,
        hooks,
    )?;

    let guard = InstallGuard::acquire(&paths.addons).map_err(|e| e.to_string())?;
    for (idx, part) in &reused_records {
        if let Ok(Some(claimed)) = claim_reusable(&paths.addons, part, guard.permit()) {
            let _ = fs::remove_file(&final_paths[*idx]);
            if let Err(err) = fs::rename(&claimed.path, &final_paths[*idx]) {
                let _ = fs::copy(&claimed.path, &final_paths[*idx]);
                let _ = err;
            }
        }
    }

    let h_inst = handle.clone();
    let t_inst = transfer_key.to_owned();
    h_inst.update(move |app, _| {
        write_act(app).mark_installing(&t_inst);
    });

    let meta = ModMeta {
        mod_id: mod_id.to_owned(),
        name: req.title.clone(),
        version: Some(revision(&req.pak)),
        version_label: Some(pack_snapshot.game().to_owned()),
        thumbnail_url: None,
        nsfw: false,
        hero: None,
        category: Some("CompLock".into()),
    };

    let placed = match install_files_in_slots(
        &final_paths,
        meta.clone(),
        &paths,
        || game::running_at(&paths.root),
        reserved_last,
        None,
        guard.permit(),
    ) {
        Ok(p) => p,
        Err(InstallError::NeedsChoice(occupants)) => {
            let choice: SlotChoice =
                crate::conflict::ask_slots_blocking(handle, write_conf, &occupants)
                    .ok_or_else(|| "Cancelled".to_owned())?;
            install_files_in_slots(
                &final_paths,
                meta,
                &paths,
                || game::running_at(&paths.root),
                reserved_last,
                Some(choice),
                guard.permit(),
            )
            .map_err(|e| e.to_string())?
        }
        Err(err) => return Err(err.to_string()),
    };
    let _ = (adopt_reused, placed);
    Ok(final_paths)
}

fn apply_pack_install_result<S: 'static>(
    app: &mut S,
    req_done: &PackInstallRequest,
    pack_done: &PackLoad,
    res: Result<Result<Vec<PathBuf>, String>, String>,
    hooks: Hooks<S>,
) {
    let write = hooks.write;
    let write_act = hooks.write_activity;
    let on_changed = hooks.on_installed_changed;
    let p = write(app);
    p.pack_transfers.remove(&req_done.mod_id);
    match res {
        Ok(Ok(_)) => {
            let rev = revision(&req_done.pak);
            p.installed_packs.insert(
                req_done.mod_id.clone(),
                InstalledPackInfo {
                    version: Some(rev),
                    enabled: true,
                },
            );
            if p.pending.is_empty() && !p.complock_active_on_disk {
                p.stage_complock_profile(pack_done, &req_done.auto_stage_fov);
                p.switch_notice =
                    Some("Staged CompLock gameinfo.gi profile to match installed pack.".to_owned());
            }
            write_act(app).finish_transfer_ok(
                &req_done.mod_id,
                if req_done.is_update {
                    shiv_core::activity::ActivityKind::Updated
                } else {
                    shiv_core::activity::ActivityKind::Installed
                },
                format!("Installed {} into reserved CompLock slot.", req_done.title),
                None,
                Some(pack_done.game().to_owned()),
                Some(req_done.mod_id.clone()),
                None,
            );
            write(app).pack_banner =
                Some((Tone::Ok, format!("{} installed cleanly.", req_done.title)));
            on_changed(app);
            refresh_disk_state(app, false, hooks);
        }
        Ok(Err(err)) | Err(err) => {
            let cancelled = err == "Cancelled";
            write_act(app).finish_transfer_failed(&req_done.mod_id, cancelled, err.clone());
            if !cancelled {
                write(app).pack_banner = Some((Tone::Danger, err));
            }
        }
    }
}

pub(crate) fn install_pack<S: 'static>(
    s: &mut S,
    req: PackInstallRequest,
    pack_snapshot: Arc<PackLoad>,
    hooks: Hooks<S>,
) {
    let Some(handle) = (hooks.handle_of)(s) else {
        return;
    };
    let cancel = Arc::new(AtomicBool::new(false));
    let mod_id = req.mod_id.clone();
    let transfer_key = mod_id.clone();
    let write = hooks.write;
    let write_act = hooks.write_activity;
    let total_csize: u64 = req.pak.parts.iter().map(|p| p.csize).sum();
    let reserved_last = pack_snapshot.last_slot();
    let ui_handle = handle.clone();
    let req_work = req.clone();
    let req_done = req;
    let pack_work = Arc::clone(&pack_snapshot);
    let pack_done = pack_snapshot;

    write(s).pack_transfers.insert(
        mod_id.clone(),
        PackTransfer {
            label: format!("Downloading {}...", req_work.title),
            pct: 0,
            cancel: Arc::clone(&cancel),
        },
    );
    write_act(s).start_transfer(
        transfer_key.clone(),
        req_work.title.clone(),
        "CompLock pack",
        Some("CompLock".to_owned()),
        RetryTarget::CompLock,
    );

    spawn_worker(
        "shiv-rune-complock-install",
        move || {
            download_and_install_pack_blocking(
                &req_work,
                &pack_work,
                &mod_id,
                &transfer_key,
                total_csize,
                reserved_last,
                &cancel,
                &handle,
                hooks,
            )
        },
        move |res| {
            ui_handle.update(move |app, _| {
                apply_pack_install_result(app, &req_done, &pack_done, res, hooks);
            });
        },
    );
}

pub(crate) fn apply_pending<S: 'static>(s: &mut S, hooks: Hooks<S>) {
    let write = hooks.write;
    let write_act = hooks.write_activity;
    if write(s).applying || write(s).pending.is_empty() {
        return;
    }
    let Some(handle) = (hooks.handle_of)(s) else {
        return;
    };
    let st = write(s);
    st.applying = true;
    st.apply_banner = None;
    let entries = st.pending.clone();
    let count = entries.len();
    let on_changed = hooks.on_installed_changed;

    spawn_worker(
        "shiv-rune-perf-apply",
        move || -> Result<(), String> {
            let paths = locate_game().map_err(|e| e.to_string())?;
            if game::running_at(&paths.root) {
                return Err("Close Deadlock before writing gameinfo.gi.".to_owned());
            }
            perf::apply(&paths, &entries).map_err(|e| e.to_string())?;
            Ok(())
        },
        move |res| {
            handle.update(move |app, _| {
                let p = write(app);
                p.applying = false;
                match res {
                    Ok(Ok(())) => {
                        p.pending.clear();
                        p.review_open = false;
                        p.switch_notice = None;
                        p.apply_banner = Some((
                            Tone::Ok,
                            format!("Applied {count} ConVar change(s) to gameinfo.gi."),
                            Some("Backup saved alongside gameinfo.gi.bak.".into()),
                        ));
                        write_act(app).record_entry(
                            shiv_core::activity::ActivityKind::SettingsApplied,
                            "gameinfo.gi",
                            format!("Applied {count} ConVar change(s)."),
                            None,
                            None,
                            Some("Performance".into()),
                            Some("gameinfo.gi".into()),
                            None,
                        );
                        on_changed(app);
                        refresh_disk_state(app, false, hooks);
                    }
                    Ok(Err(err)) | Err(err) => {
                        p.apply_banner = Some((
                            Tone::Danger,
                            "Failed to apply gameinfo.gi".into(),
                            Some(err),
                        ));
                    }
                }
            });
        },
    );
}

/// Restores `gameinfo.gi` from `.shiv-orig` (or `.bak`) while keeping the addons mount.
pub(crate) fn restore_gameinfo<S: 'static>(s: &mut S, hooks: Hooks<S>) {
    let write = hooks.write;
    let write_act = hooks.write_activity;
    if write(s).applying {
        return;
    }
    let Some(handle) = (hooks.handle_of)(s) else {
        return;
    };
    let st = write(s);
    st.applying = true;
    st.apply_banner = None;
    let on_changed = hooks.on_installed_changed;

    spawn_worker(
        "shiv-rune-perf-restore",
        move || -> Result<bool, String> {
            let paths = locate_game().map_err(|e| e.to_string())?;
            if game::running_at(&paths.root) {
                return Err("Close Deadlock before restoring gameinfo.gi.".to_owned());
            }
            perf::restore_original(&paths).map_err(|e| e.to_string())
        },
        move |res| {
            handle.update(move |app, _| {
                let p = write(app);
                p.applying = false;
                match res {
                    Ok(Ok(true)) => {
                        p.pending.clear();
                        p.review_open = false;
                        p.switch_notice = None;
                        p.apply_banner = Some((
                            Tone::Ok,
                            "Restored original gameinfo.gi.".into(),
                            Some(
                                "CompLock engine tweaks were undone while keeping your mods mount."
                                    .into(),
                            ),
                        ));
                        write_act(app).record_entry(
                            shiv_core::activity::ActivityKind::Restored,
                            "gameinfo.gi",
                            "Restored original gameinfo.gi.",
                            None,
                            None,
                            Some("Performance".into()),
                            Some("gameinfo.gi".into()),
                            None,
                        );
                        on_changed(app);
                        refresh_disk_state(app, false, hooks);
                    }
                    Ok(Ok(false)) => {
                        p.apply_banner = Some((
                            Tone::Warn,
                            "No gameinfo.gi backup found.".into(),
                            Some(
                                "Use Steam -> Verify integrity of game files to restore stock gameinfo.gi."
                                    .into(),
                            ),
                        ));
                    }
                    Ok(Err(err)) | Err(err) => {
                        p.apply_banner = Some((
                            Tone::Danger,
                            "Failed to restore gameinfo.gi".into(),
                            Some(err),
                        ));
                    }
                }
            });
        },
    );
}

fn is_complock_or_builder_mod(m: &sidecar::InstalledMod) -> bool {
    if let Some(sc) = m.sidecar.as_ref() {
        if sc.mod_id.starts_with("complock-") || complock::is_legacy_generated_id(&sc.mod_id) {
            return true;
        }
        // Registry / GameBanana / catalog-managed mods keep their own ownership even if their VPK
        // contains an older CompLock addoninfo.txt or web-builder signature.
        if shiv_core::registry::split_mod_id(&sc.mod_id).is_some() || !sidecar::is_local(&sc.mod_id)
        {
            return false;
        }
    }
    m.vpks
        .iter()
        .any(|v| complock::detect_builder_pak(&v.file, m.sidecar.as_ref()).is_some())
}

/// Removes all installed CompLock & web-builder packs and restores `gameinfo.gi` if backed up.
pub(crate) fn remove_all_complock<S: 'static>(s: &mut S, hooks: Hooks<S>) {
    let write = hooks.write;
    let write_act = hooks.write_activity;
    if write(s).applying {
        return;
    }
    let Some(handle) = (hooks.handle_of)(s) else {
        return;
    };
    let st = write(s);
    st.applying = true;
    st.remove_complock_confirm = false;
    st.apply_banner = None;
    let on_changed = hooks.on_installed_changed;

    spawn_worker(
        "shiv-rune-complock-remove",
        move || -> Result<(usize, bool), String> {
            let paths = locate_game().map_err(|e| e.to_string())?;
            if game::running_at(&paths.root) {
                return Err("Close Deadlock before removing CompLock.".to_owned());
            }
            let guard = InstallGuard::acquire(&paths.addons).map_err(|e| e.to_string())?;
            let mut removed = 0_usize;
            for m in sidecar::group(&paths.addons) {
                if is_complock_or_builder_mod(&m) {
                    uninstall_with(&m, || game::running_at(&paths.root), guard.permit())
                        .map_err(|e| e.to_string())?;
                    removed += 1;
                }
            }
            drop(guard);
            let restored = perf::restore_original(&paths).map_err(|e| e.to_string())?;
            Ok((removed, restored))
        },
        move |res| {
            handle.update(move |app, _| {
                let p = write(app);
                p.applying = false;
                match res {
                    Ok(Ok((removed, restored))) => {
                        p.pending.clear();
                        p.review_open = false;
                        p.switch_notice = None;
                        let detail = match (removed, restored) {
                            (0, true) => "Restored original gameinfo.gi (mods mount kept).".into(),
                            (n, true) => format!(
                                "Removed {n} CompLock pack(s) and restored original gameinfo.gi."
                            ),
                            (n, false) => format!("Removed {n} CompLock pack(s) from addons."),
                        };
                        p.apply_banner =
                            Some((Tone::Ok, "CompLock removed".into(), Some(detail.clone())));
                        write_act(app).record_entry(
                            shiv_core::activity::ActivityKind::Removed,
                            "CompLock",
                            detail,
                            None,
                            None,
                            Some("CompLock".into()),
                            Some("addons + gameinfo.gi".into()),
                            None,
                        );
                        on_changed(app);
                        refresh_disk_state(app, false, hooks);
                    }
                    Ok(Err(err)) | Err(err) => {
                        p.apply_banner =
                            Some((Tone::Danger, "Failed to remove CompLock".into(), Some(err)));
                    }
                }
            });
        },
    );
}

/// Renders the pack install/update/installed status control for `CompLock` cards.
#[allow(clippy::too_many_arguments)]
pub(crate) fn pack_action_button<S: 'static>(
    perf: &PerfState,
    mod_id: &str,
    title: &str,
    pak_def: &Pak,
    fov: &str,
    pack: Arc<PackLoad>,
    game_running: bool,
    p: &Palette,
    kit: &Kit,
    hooks: Hooks<S>,
) -> El {
    let write = hooks.write;
    if let Some(tr) = perf.pack_transfers.get(mod_id) {
        let cancel_id = mod_id.to_owned();
        return row()
            .gap(6.0)
            .center_y()
            .child(
                text(format!("{}%", tr.pct))
                    .font(MICRO_MONO)
                    .color(p.accent),
            )
            .child(
                el().key(format!("pk-cancel-{mod_id}")).child(
                    Button::new("Cancel")
                        .variant(ButtonVariant::Outline)
                        .control_size(ControlSize::Regular)
                        .on_press(move |s: &mut S| write(s).cancel_pack(&cancel_id))
                        .build(kit),
                ),
            );
    }

    let wanted_rev = revision(pak_def);
    let existing = perf.installed_packs.get(mod_id);
    let needs_update =
        existing.is_some_and(|info| info.version.as_deref() != Some(wanted_rev.as_str()));
    let installed_match = existing.is_some() && !needs_update;

    let size_bytes: u64 = pak_def.parts.iter().map(|pt| pt.csize).sum();
    let size_str = fmt_size(Some(size_bytes));
    let mid = mod_id.to_owned();
    let ttl = title.to_owned();
    let pak_cl = pak_def.clone();
    let fov_str = fov.to_owned();

    if installed_match {
        let mut reinstall = Button::new("Reinstall")
            .variant(ButtonVariant::Ghost)
            .control_size(ControlSize::Regular)
            .on_press(move |s: &mut S| {
                install_pack(
                    s,
                    PackInstallRequest {
                        mod_id: mid.clone(),
                        title: ttl.clone(),
                        pak: pak_cl.clone(),
                        auto_stage_fov: fov_str.clone(),
                        is_update: false,
                    },
                    Arc::clone(&pack),
                    hooks,
                );
            });
        if game_running {
            reinstall = reinstall.state(rune_kit::State::Disabled);
        }
        return row()
            .gap(6.0)
            .center_y()
            .child(ui_kit::pill("Installed", p.ok_soft, p.ok.alpha(0.45), p.ok))
            .child(
                el().key(format!("pk-reinst-{mod_id}"))
                    .child(reinstall.build(kit)),
            );
    }

    let label = if needs_update {
        "Update".to_owned()
    } else {
        format!("Install \u{b7} {size_str}")
    };
    let mut btn = Button::new(label)
        .variant(ButtonVariant::Submit)
        .control_size(ControlSize::Regular)
        .on_press(move |s: &mut S| {
            install_pack(
                s,
                PackInstallRequest {
                    mod_id: mid.clone(),
                    title: ttl.clone(),
                    pak: pak_cl.clone(),
                    auto_stage_fov: fov_str.clone(),
                    is_update: needs_update,
                },
                Arc::clone(&pack),
                hooks,
            );
        });
    if game_running {
        btn = btn.state(rune_kit::State::Disabled);
    }
    el().key(format!("pk-install-{mod_id}"))
        .child(btn.build(kit))
}

fn pending_review_list<S: 'static>(
    state: &PerfState,
    p: &Palette,
    kit: &Kit,
    write: fn(&mut S) -> &mut PerfState,
) -> El {
    let mut list = col().w_full().gap(6.0).pr(6.0);
    for entry in &state.pending {
        let name = entry.path.last().cloned().unwrap_or_default();
        let path_undo = entry.path.clone();
        let val_text = entry
            .value
            .clone()
            .unwrap_or_else(|| "(comment out)".to_owned());
        list = list.child(
            row()
                .w_full()
                .padding(8.0)
                .gap(10.0)
                .center_y()
                .radius(radius::SM)
                .fill(p.sunken)
                .border(1.0, p.border)
                .child(
                    text(name)
                        .font(MICRO_MONO)
                        .color(p.text)
                        .w(240.0)
                        .truncate(),
                )
                .child(
                    text(val_text)
                        .font(MICRO_MONO)
                        .color(p.accent)
                        .grow(1.0)
                        .shrink()
                        .truncate(),
                )
                .child(
                    Button::new("Undo")
                        .variant(ButtonVariant::Ghost)
                        .control_size(ControlSize::Regular)
                        .on_press(move |s: &mut S| write(s).revert_path(&path_undo))
                        .build(kit),
                ),
        );
    }
    el().w_full()
        .max_h(190.0)
        .scroll(ScrollSpec::default())
        .child(list)
}

/// Renders the sticky bottom Pending Changes bar and optional Review drawer shared by `CompLock` & `Gameinfo.gi`.
pub(crate) fn pending_footer<S: 'static>(
    state: &PerfState,
    game_running: bool,
    p: &Palette,
    kit: &Kit,
    hooks: Hooks<S>,
) -> Option<El> {
    if state.pending.is_empty() && state.apply_banner.is_none() && state.switch_notice.is_none() {
        return None;
    }
    let write = hooks.write;
    let mut box_el = col()
        .key("perf-pending-footer")
        .w_full()
        .gap(10.0)
        .px(20.0)
        .py(12.0)
        .fill(p.surface_raised)
        .border_sides([1.0, 0.0, 0.0, 0.0], p.border_strong);

    if let Some(notice) = state.switch_notice.as_deref() {
        box_el = box_el.child(ui_kit::banner(
            "perf-switch-notice",
            Tone::Info,
            notice,
            None,
            None,
            Some(Box::new(move |s: &mut S| write(s).switch_notice = None)),
            p,
            kit,
        ));
    }
    if let Some((tone, title, sub)) = &state.apply_banner {
        box_el = box_el.child(ui_kit::banner(
            "perf-apply-banner",
            *tone,
            title.clone(),
            sub.clone(),
            None,
            Some(Box::new(move |s: &mut S| write(s).apply_banner = None)),
            p,
            kit,
        ));
    }

    if state.pending.is_empty() {
        return Some(box_el);
    }

    if state.review_open {
        box_el = box_el.child(pending_review_list(state, p, kit, write));
    }

    let count = state.pending.len();
    let mut apply_btn = Button::new(if state.applying {
        "Applying...".to_owned()
    } else {
        format!("Apply {count} change(s)")
    })
    .variant(ButtonVariant::Submit)
    .control_size(ControlSize::Regular)
    .on_press(move |s: &mut S| apply_pending(s, hooks));
    if game_running || state.applying {
        apply_btn = apply_btn.state(rune_kit::State::Disabled);
    }

    box_el = box_el.child(
        row()
            .w_full()
            .gap(10.0)
            .center_y()
            .child(
                text(format!("{count} pending gameinfo.gi change(s)"))
                    .font(type_::LABEL)
                    .color(p.text),
            )
            .child(if game_running {
                ui_kit::pill("Game running", p.warn_soft, p.warn.alpha(0.45), p.warn)
            } else {
                el()
            })
            .child(spacer())
            .child(
                el().key("perf-review-toggle").child(
                    Button::new(if state.review_open {
                        "Hide review"
                    } else {
                        "Review"
                    })
                    .variant(ButtonVariant::Outline)
                    .control_size(ControlSize::Regular)
                    .on_press(move |s: &mut S| {
                        let p = write(s);
                        p.review_open = !p.review_open;
                    })
                    .build(kit),
                ),
            )
            .child(
                el().key("perf-discard").child(
                    Button::new("Discard all")
                        .variant(ButtonVariant::Ghost)
                        .control_size(ControlSize::Regular)
                        .on_press(move |s: &mut S| write(s).discard_all())
                        .build(kit),
                ),
            )
            .child(el().key("perf-apply-btn").child(apply_btn.build(kit))),
    );

    Some(box_el)
}

/// Renders the `Gameinfo.gi` (`Screen::Performance`) screen: tier presets, ranked `ConVar` search, and inspector editor.
pub(crate) fn view<S: 'static>(
    state: &PerfState,
    game_running: bool,
    p: &Palette,
    kit: &Kit,
    hooks: Hooks<S>,
) -> El {
    let write = hooks.write;
    let locked = state.presets_locked();

    let mut presets = row().gap(8.0).center_y();
    for tier in Tier::ALL {
        let mut btn = Button::new(tier.label())
            .variant(ButtonVariant::Outline)
            .control_size(ControlSize::Regular)
            .on_press(move |s: &mut S| write(s).apply_tier_preset(tier));
        if locked || state.catalog.is_none() {
            btn = btn.state(rune_kit::State::Disabled);
        }
        presets = presets.child(
            el().key(format!("preset-{}", tier.label()))
                .child(btn.build(kit)),
        );
    }

    let search_bar = ui_kit::InputSpec::new(
        "perf-search",
        &state.search,
        "Search gameinfo.gi ConVars (e.g. shadows, ragdolls, r_aspectratio)...",
        move |s: &mut S| &mut write(s).search,
    )
    .clear_button(true)
    .on_clear(move |s: &mut S, _| write(s).search.text.clear())
    .build(p, kit);

    let mut page = col().key("gameinfo-root").w_full().h_full().child(
        col()
            .w_full()
            .grow(1.0)
            .shrink()
            .min_h(0.0)
            .padding(22.0)
            .gap(14.0)
            .child(ui_kit::page_header(
                i18n::performance_title(),
                Some("Direct Deadlock gameinfo.gi ConVar presets and advanced inspector."),
                p,
                presets,
            ))
            .child_if(locked, || {
                ui_kit::banner::<S>(
                    "perf-presets-locked",
                    Tone::Info,
                    "CompLock recommends using its own engine settings.",
                    Some("Preset chips stay disabled while a CompLock pack is enabled.".into()),
                    None,
                    None,
                    p,
                    kit,
                )
            })
            .child_opt(state.catalog_error.as_deref().map(|err| {
                ui_kit::banner(
                    "perf-cat-err",
                    Tone::Warn,
                    "Performance catalog offline",
                    Some(err.to_owned()),
                    Some((
                        i18n::retry(),
                        Box::new(move |s: &mut S| refresh_disk_state(s, true, hooks)),
                    )),
                    None,
                    p,
                    kit,
                )
            }))
            .child(search_bar)
            .child(
                row()
                    .w_full()
                    .grow(1.0)
                    .shrink()
                    .min_h(0.0)
                    .gap(16.0)
                    .child(convar_list(state, p, write))
                    .child(editor_panel(state, p, kit, write)),
            ),
    );

    if let Some(footer) = pending_footer(state, game_running, p, kit, hooks) {
        page = page.child(footer);
    }
    page
}

trait ColExt {
    fn child_if(self, cond: bool, f: impl FnOnce() -> El) -> Self;
    fn child_opt(self, opt: Option<El>) -> Self;
}

impl ColExt for El {
    fn child_if(self, cond: bool, f: impl FnOnce() -> El) -> Self {
        if cond { self.child(f()) } else { self }
    }

    fn child_opt(self, opt: Option<El>) -> Self {
        if let Some(c) = opt {
            self.child(c)
        } else {
            self
        }
    }
}

#[derive(Clone, Copy)]
enum PendingConvar<'a> {
    Unchanged,
    Commented,
    Value(&'a str),
}

impl<'a> PendingConvar<'a> {
    fn from_entry(entry: Option<&'a ConfigEntry>) -> Self {
        match entry {
            None => Self::Unchanged,
            Some(e) => match e.value.as_deref() {
                Some(v) => Self::Value(v),
                None => Self::Commented,
            },
        }
    }

    const fn is_pending(self) -> bool {
        !matches!(self, Self::Unchanged)
    }
}

#[derive(Clone)]
struct ConvarRowItem<'a> {
    name: &'a str,
    meta: Option<&'a ConvarMeta>,
    current: Option<&'a str>,
    pending: PendingConvar<'a>,
    score: u8,
}

fn collect_convar_rows<'a>(state: &'a PerfState, q: &str) -> Vec<ConvarRowItem<'a>> {
    let mut rows: Vec<ConvarRowItem<'_>> = Vec::new();
    let mut known_names = BTreeSet::new();
    if let Some(cat) = &state.catalog {
        for meta in cat.convars() {
            known_names.insert(meta.name.as_str());
            if let Some(score) = match_score(q, &meta.name, meta.help_text()) {
                let path = ["ConVars".to_owned(), meta.name.clone()];
                let current = state
                    .current_entries
                    .iter()
                    .find(|e| e.path == path)
                    .and_then(|e| e.value.as_deref());
                let pending =
                    PendingConvar::from_entry(state.pending.iter().find(|e| e.path == path));
                rows.push(ConvarRowItem {
                    name: &meta.name,
                    meta: Some(meta),
                    current,
                    pending,
                    score,
                });
            }
        }
    }
    for cur in &state.current_entries {
        if cur.path.len() == 2
            && cur.path[0].eq_ignore_ascii_case("ConVars")
            && !known_names.contains(cur.path[1].as_str())
            && let Some(score) = match_score(q, &cur.path[1], None)
        {
            let name = &cur.path[1];
            let pending =
                PendingConvar::from_entry(state.pending.iter().find(|e| e.path == cur.path));
            rows.push(ConvarRowItem {
                name,
                meta: None,
                current: cur.value.as_deref(),
                pending,
                score,
            });
        }
    }
    rows.sort_by(|a, b| {
        if q.is_empty() {
            let a_active = a.pending.is_pending() || a.current.is_some();
            let b_active = b.pending.is_pending() || b.current.is_some();
            b_active.cmp(&a_active).then_with(|| a.name.cmp(b.name))
        } else {
            b.score.cmp(&a.score).then_with(|| a.name.cmp(b.name))
        }
    });
    rows
}

fn convar_list<S: 'static>(
    state: &PerfState,
    p: &Palette,
    write: fn(&mut S) -> &mut PerfState,
) -> El {
    let q = state.search.text.trim().to_ascii_lowercase();
    let rows = collect_convar_rows(state, &q);

    let mut list = col().w_full().gap(6.0).pr(6.0);
    for item in rows.into_iter().take(250) {
        let selected = state.selected_convar.as_deref() == Some(item.name);
        let name_owned = item.name.to_owned();
        let val_display = match item.pending {
            PendingConvar::Value(v) => Some((v.to_owned(), p.accent)),
            PendingConvar::Commented => Some(("(commented)".to_owned(), p.warn)),
            PendingConvar::Unchanged => item.current.map(|v| (v.to_owned(), p.text_muted)),
        };

        let mut r = row()
            .key(format!("cv-{}", item.name))
            .w_full()
            .padding(10.0)
            .gap(10.0)
            .center_y()
            .cursor(Cursor::Pointer)
            .radius(radius::SM)
            .fill(if selected {
                p.surface_raised
            } else {
                p.surface
            })
            .border(1.0, if selected { p.accent } else { p.border })
            .hover_fill(p.surface_raised)
            .child(
                col()
                    .grow(1.0)
                    .min_w(0.0)
                    .gap(2.0)
                    .child(text(item.name.to_owned()).font(MICRO_MONO).color(p.text))
                    .child_opt(item.meta.and_then(|m| m.help_text()).map(|h| {
                        text(h.to_owned())
                            .font(type_::LABEL)
                            .color(p.text_subtle)
                            .w_full()
                            .truncate()
                    })),
            );
        if item.pending.is_pending() {
            r = r.child(ui_kit::pill(
                "Pending",
                p.accent_soft,
                p.accent.alpha(0.4),
                p.accent,
            ));
        }
        if let Some((v, colr)) = val_display {
            r = r.child(text(v).font(MICRO_MONO).color(colr));
        }
        list = list.child(r.on_press(move |s: &mut S| write(s).select_convar(name_owned.clone())));
    }

    col()
        .key("perf-convar-scroll")
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .h_full()
        .min_h(0.0)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .child(list)
}

fn match_score(query: &str, name: &str, help: Option<&str>) -> Option<u8> {
    if query.is_empty() {
        return Some(1);
    }
    let lower = name.to_ascii_lowercase();
    if lower == query {
        Some(5)
    } else if lower.starts_with(query) {
        Some(4)
    } else if lower.contains(query) {
        Some(3)
    } else if help.is_some_and(|h| h.to_ascii_lowercase().contains(query)) {
        Some(2)
    } else {
        None
    }
}

fn editor_header(name: &str, meta: Option<&ConvarMeta>, current: Option<&str>, p: &Palette) -> El {
    let mut card = col()
        .key("perf-editor")
        .w(350.0)
        .h_full()
        .padding(18.0)
        .gap(12.0)
        .radius(radius::MD)
        .fill(p.surface)
        .border(1.0, p.border)
        .child(text("CONVAR INSPECTOR").font(KICKER).color(p.text_subtle))
        .child(text(name.to_owned()).font(CARD_TITLE).color(p.text));

    if let Some(m) = meta {
        if let Some(help) = m.help_text() {
            card = card.child(
                text(help.to_owned())
                    .font(type_::LABEL)
                    .color(p.text_muted)
                    .w_full()
                    .wrap(),
            );
        }
        if let Some(def) = m.default.as_deref() {
            card = card.child(
                text(format!("Default: {def}"))
                    .font(MICRO_MONO)
                    .color(p.text_subtle),
            );
        }
    }
    card.child(
        text(format!("Current on disk: {}", current.unwrap_or("(unset)")))
            .font(MICRO_MONO)
            .color(p.text_muted),
    )
}

fn editor_panel<S: 'static>(
    state: &PerfState,
    p: &Palette,
    kit: &Kit,
    write: fn(&mut S) -> &mut PerfState,
) -> El {
    let Some(name) = state.selected_convar.as_deref() else {
        return col()
            .w(350.0)
            .h_full()
            .padding(18.0)
            .center()
            .radius(radius::MD)
            .fill(p.surface)
            .border(1.0, p.border)
            .child(
                text("Select a ConVar to inspect and stage edits.")
                    .font(type_::LABEL)
                    .color(p.text_muted),
            );
    };

    let path = vec!["ConVars".to_owned(), name.to_owned()];
    let meta = state.catalog.as_ref().and_then(|c| c.convar(name));
    let denied = state.catalog.as_ref().and_then(|c| c.denied_reason(&path));
    let current = state
        .current_entries
        .iter()
        .find(|e| e.path == path)
        .and_then(|e| e.value.as_deref());
    let pending = state
        .pending
        .iter()
        .find(|e| e.path == path)
        .map(|e| e.value.as_deref());
    let eff = pending.flatten().or(current);

    let mut card = editor_header(name, meta, current, p);

    if let Some(reason) = denied {
        card = card.child(ui_kit::banner::<S>(
            "perf-cv-denied",
            Tone::Danger,
            "Locked by safety rules",
            Some(reason.to_owned()),
            None,
            None,
            p,
            kit,
        ));
    } else {
        card = card.child(editor_controls(name, meta, eff, state, p, kit, write));
    }

    let path_rev = path.clone();
    let path_comment = path;
    card = card.child(spacer()).child(
        row()
            .w_full()
            .gap(8.0)
            .child(
                el().key("perf-cv-comment").child(
                    Button::new("Comment out")
                        .variant(ButtonVariant::Outline)
                        .control_size(ControlSize::Regular)
                        .on_press(move |s: &mut S| {
                            write(s).stage_entry(path_comment.clone(), None);
                        })
                        .build(kit),
                ),
            )
            .child(spacer())
            .child({
                let mut rev = Button::new("Revert")
                    .variant(ButtonVariant::Ghost)
                    .control_size(ControlSize::Regular)
                    .on_press(move |s: &mut S| write(s).revert_path(&path_rev));
                if pending.is_none() {
                    rev = rev.state(rune_kit::State::Disabled);
                }
                el().key("perf-cv-revert").child(rev.build(kit))
            }),
    );

    let _ = icon(&icons::GAMEINFO, 14.0);
    card
}

fn editor_numeric_controls<S: 'static>(
    name: &str,
    meta: Option<&ConvarMeta>,
    eff: Option<&str>,
    state: &PerfState,
    p: &Palette,
    kit: &Kit,
    write: fn(&mut S) -> &mut PerfState,
) -> El {
    let path = vec!["ConVars".to_owned(), name.to_owned()];
    let mut box_el = col().w_full().gap(8.0);
    if let Some(m) = meta
        && let (Some(min), Some(max)) = (m.min, m.max)
        && min.is_finite()
        && max.is_finite()
        && max > min
    {
        let cur_f = eff.and_then(|v| v.parse::<f64>().ok()).unwrap_or(min);
        let step = m
            .step
            .unwrap_or(if m.kind == ConvarKind::Int { 1.0 } else { 0.05 });
        let is_int = m.kind == ConvarKind::Int;
        let path_s = path.clone();
        #[allow(clippy::cast_possible_truncation)]
        let slider = Slider::new(format!("perf-sl-{name}"), cur_f as f32)
            .range((min as f32)..=(max as f32))
            .step(step as f32)
            .width(300.0)
            .hide_label()
            .label(name)
            .on_change(move |s: &mut S, v, _| {
                let s_val = if is_int {
                    format!("{:.0}", v.round())
                } else {
                    format!("{v:.2}")
                };
                let st = write(s);
                s_val.clone_into(&mut st.editor_value_input.text);
                st.stage_entry(path_s.clone(), Some(s_val));
            })
            .build(kit);
        box_el = box_el.child(slider);
    }

    let path_in = path.clone();
    let path_btn = path;
    box_el.child(
        row()
            .w_full()
            .gap(8.0)
            .center_y()
            .child(
                el().grow(1.0).min_w(0.0).child(
                    ui_kit::InputSpec::new(
                        "perf-val-input",
                        &state.editor_value_input,
                        "ConVar value...",
                        move |s: &mut S| &mut write(s).editor_value_input,
                    )
                    .on_submit(move |s: &mut S, _| {
                        let st = write(s);
                        let v = st.editor_value_input.text.trim().to_owned();
                        if perf::is_writable_value(&v) {
                            st.stage_entry(path_in.clone(), Some(v));
                        }
                    })
                    .build(p, kit),
                ),
            )
            .child(
                el().key("perf-val-stage").child(
                    Button::new("Stage")
                        .variant(ButtonVariant::Outline)
                        .control_size(ControlSize::Regular)
                        .on_press(move |s: &mut S| {
                            let st = write(s);
                            let v = st.editor_value_input.text.trim().to_owned();
                            if perf::is_writable_value(&v) {
                                st.stage_entry(path_btn.clone(), Some(v));
                            }
                        })
                        .build(kit),
                ),
            ),
    )
}

fn editor_controls<S: 'static>(
    name: &str,
    meta: Option<&ConvarMeta>,
    eff: Option<&str>,
    state: &PerfState,
    p: &Palette,
    kit: &Kit,
    write: fn(&mut S) -> &mut PerfState,
) -> El {
    let path = vec!["ConVars".to_owned(), name.to_owned()];
    match meta.map(|m| m.kind) {
        Some(ConvarKind::Bool) => {
            let on = eff.is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("true"));
            let uses_bool = eff
                .is_some_and(|v| v.eq_ignore_ascii_case("true") || v.eq_ignore_ascii_case("false"));
            el().key("perf-ctrl-bool").child(
                Switch::new(on)
                    .label(if on { "Enabled" } else { "Disabled" })
                    .on_toggle(move |s: &mut S| {
                        let next = match (!on, uses_bool) {
                            (true, true) => "true",
                            (false, true) => "false",
                            (true, false) => "1",
                            (false, false) => "0",
                        };
                        let st = write(s);
                        next.clone_into(&mut st.editor_value_input.text);
                        st.stage_entry(path.clone(), Some(next.to_owned()));
                    })
                    .build(kit),
            )
        }
        Some(ConvarKind::Enum) if meta.is_some_and(|m| !m.enum_values.is_empty()) => {
            let mut choices = col().w_full().gap(6.0);
            if let Some(m) = meta {
                for ev in &m.enum_values {
                    let active = eff.is_some_and(|v| v == ev.value);
                    let path_c = path.clone();
                    let val = ev.value.clone();
                    choices = choices.child(
                        row()
                            .w_full()
                            .padding(8.0)
                            .gap(8.0)
                            .center_y()
                            .cursor(Cursor::Pointer)
                            .radius(radius::SM)
                            .fill(if active { p.accent_soft } else { p.sunken })
                            .border(1.0, if active { p.accent } else { p.border })
                            .child(
                                text(format!("{} ({})", ev.label, ev.value))
                                    .font(type_::LABEL)
                                    .color(if active { p.accent } else { p.text }),
                            )
                            .on_press(move |s: &mut S| {
                                let st = write(s);
                                val.clone_into(&mut st.editor_value_input.text);
                                st.stage_entry(path_c.clone(), Some(val.clone()));
                            }),
                    );
                }
            }
            choices
        }
        _ => editor_numeric_controls(name, meta, eff, state, p, kit, write),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remove_all_complock_skips_registry_and_gamebanana_owned_mods() {
        let dir = tempfile::tempdir().expect("tempdir");
        let addons = dir.path();
        std::fs::write(addons.join("pak10_dir.vpk"), b"dummy").expect("write dummy");

        let reg = sidecar::InstalledMod {
            sidecar: Some(sidecar::Sidecar {
                mod_id: "src-luxus-no_sound".into(),
                name: "No Sound".into(),
                version: Some("1".into()),
                version_label: None,
                thumbnail_url: None,
                vpks: vec!["pak10_dir.vpk".into()],
                nsfw: None,
                hero: None,
                category: None,
                notes: None,
                source: None,
                stamps: None,
                unverified: None,
            }),
            vpks: Vec::new(),
        };
        assert!(!is_complock_or_builder_mod(&reg));

        let complock = sidecar::InstalledMod {
            sidecar: Some(sidecar::Sidecar {
                mod_id: "complock-hud".into(),
                ..reg.sidecar.clone().expect("sidecar")
            }),
            vpks: Vec::new(),
        };
        assert!(is_complock_or_builder_mod(&complock));
    }

    #[test]
    fn showcase_catalog_json_parses_and_populates_sweaty_preset() {
        let cat = Catalog::parse(SHOWCASE_CATALOG_JSON).expect("showcase catalog parses");
        let entries = cat.preset(Tier::Sweaty);
        assert!(!entries.is_empty(), "sweaty tier preset should exist");
    }
}
