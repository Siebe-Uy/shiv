//! Shared `CompLock` & `Gameinfo.gi` deployment, `ConVar` catalog editor, presets, and sticky pending-changes drawer.

mod view;
mod worker;

use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use rune::{AppHandle, TextEdit};
use shiv_app::pack_store::PackStore;
use shiv_app::runtime::release_freed_memory;
use shiv_core::complock::{self, BuilderPak, PackLoad};
use shiv_core::perf::{Catalog, CatalogCache, ConfigEntry, Tier, values_equal};
use shiv_core::sidecar;

use crate::activity::ActivityState;
use crate::conflict::ConflictState;
use crate::i18n;
use crate::ui_kit::Tone;

pub(super) const API_BASE: &str = "https://api.deadlockmods.app/api";
pub(super) const SHOWCASE_CATALOG_JSON: &[u8] = br#"{"schemaVersion":1,"version":"6860","generatedAt":"2026-11-27T00:00:00Z","categories":[{"id":"render","label":"Rendering","weight":1}],"convars":[{"name":"r_aspectratio","kind":"float","default":"0","min":0.0,"max":2.6,"step":0.05,"category":"render","help":"Field of view aspect scale."},{"name":"r_shadows","kind":"bool","default":"1","category":"render","help":"Enable dynamic scene shadows."},{"name":"cl_disable_ragdolls","kind":"bool","default":"false","category":"render","help":"Disable ragdoll simulation."}],"stock":[],"community":[],"presets":[{"id":"sweaty-sample","name":"Sweaty","author":"Shiv","tier":"sweaty","blurb":"Sample sweaty preset","recommended":true,"source":{"kind":"bundled"},"entries":[{"path":["ConVars","r_shadows"],"value":"0"},{"path":["ConVars","cl_disable_ragdolls"],"value":"true"}]}],"rules":{"excludedSections":[],"guardedSections":[],"denied":[]}}"#;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum CachedPending {
    Unchanged,
    Commented,
    Value,
}

impl CachedPending {
    pub(super) const fn is_pending(self) -> bool {
        !matches!(self, Self::Unchanged)
    }
}

pub(super) struct CachedConvarRow {
    pub(super) name: String,
    pub(super) help: Option<String>,
    pub(super) current: Option<String>,
    pub(super) pending_kind: CachedPending,
    pub(super) pending_value: Option<String>,
}

#[derive(Default)]
pub(super) struct ConvarListCache {
    pub(super) data_version: u64,
    pub(super) query: String,
    pub(super) rows: Vec<CachedConvarRow>,
    pub(super) build_seq: u64,
}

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
    pub(crate) builder_hpbars_restore_id: Option<String>,
    pub(crate) builder_hitsound: bool,
    pub(crate) builder_hitsound_restore_id: Option<String>,
    pub(crate) complock_active_on_disk: bool,
    pub(crate) complock_gameinfo_outdated: bool,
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
    current_map: HashMap<String, Option<String>>,
    pending_map: HashMap<String, Option<String>>,
    data_version: u64,
    selection_version: u64,
    pub(super) list_cache: RefCell<ConvarListCache>,
}

impl PerfState {
    pub(crate) fn new() -> Self {
        Self {
            installed_packs: BTreeMap::new(),
            builder_hpbars: None,
            builder_hpbars_restore_id: None,
            builder_hitsound: false,
            builder_hitsound_restore_id: None,
            complock_active_on_disk: false,
            complock_gameinfo_outdated: false,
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
            current_map: HashMap::new(),
            pending_map: HashMap::new(),
            data_version: 0,
            selection_version: 0,
            list_cache: RefCell::new(ConvarListCache::default()),
        }
    }

    pub(crate) fn presets_locked(&self) -> bool {
        self.installed_packs.values().any(|p| p.enabled)
    }

    pub(crate) fn drop_heavy_caches(&mut self) {
        let mut cache = self.list_cache.borrow_mut();
        cache.rows.clear();
        cache.rows.shrink_to_fit();
        cache.query.clear();
        drop(cache);
        if self.catalog.is_some() {
            self.catalog = None;
            self.data_version = self.data_version.wrapping_add(1);
            release_freed_memory();
        }
    }

    fn rebuild_current_map(&mut self) {
        self.current_map.clear();
        self.current_map.reserve(self.current_entries.len());
        for entry in &self.current_entries {
            if entry.path.len() == 2 && entry.path[0].eq_ignore_ascii_case("ConVars") {
                self.current_map
                    .insert(entry.path[1].clone(), entry.value.clone());
            }
        }
        self.data_version = self.data_version.wrapping_add(1);
    }

    pub(crate) fn set_current_entries(&mut self, entries: Vec<ConfigEntry>) {
        self.current_entries = entries;
        self.rebuild_current_map();
    }

    pub(crate) fn clear_pending(&mut self) {
        self.pending.clear();
        self.pending_map.clear();
        self.data_version = self.data_version.wrapping_add(1);
    }

    pub(crate) fn set_catalog(&mut self, cat: Option<Catalog>) {
        self.catalog = cat;
        self.data_version = self.data_version.wrapping_add(1);
    }

    pub(crate) fn stage_entry(&mut self, path: Vec<String>, value: Option<String>) {
        self.apply_banner = None;
        let current = if path.len() == 2 && path[0].eq_ignore_ascii_case("ConVars") {
            self.current_map.get(&path[1]).and_then(Option::as_ref)
        } else {
            self.current_entries
                .iter()
                .find(|e| path_eq(&e.path, &path))
                .and_then(|e| e.value.as_ref())
        };
        let matches_disk = match (&current, &value) {
            (Some(a), Some(b)) => values_equal(a, b),
            _ => false,
        };
        self.pending.retain(|e| !path_eq(&e.path, &path));
        let is_convar = path.len() == 2 && path[0].eq_ignore_ascii_case("ConVars");
        if matches_disk {
            if is_convar {
                self.pending_map.remove(&path[1]);
            }
        } else {
            if is_convar {
                self.pending_map.insert(path[1].clone(), value.clone());
            }
            self.pending.push(ConfigEntry { path, value });
        }
        self.data_version = self.data_version.wrapping_add(1);
    }

    pub(crate) fn revert_path(&mut self, path: &[String]) {
        self.pending.retain(|e| !path_eq(&e.path, path));
        if path.len() == 2 && path[0].eq_ignore_ascii_case("ConVars") {
            self.pending_map.remove(&path[1]);
        }
        self.data_version = self.data_version.wrapping_add(1);
    }

    pub(crate) fn discard_all(&mut self) {
        self.clear_pending();
        self.review_open = false;
    }

    pub(crate) fn stage_complock_profile(&mut self, pack: &PackLoad, fov: &str) {
        for e in pack.entries_slice() {
            let mut value = e.value.clone();
            if e.path.len() == 2
                && e.path[0].eq_ignore_ascii_case("ConVars")
                && e.path[1].eq_ignore_ascii_case("r_aspectratio")
                && !fov.is_empty()
            {
                value = Some(fov.to_owned());
            }
            self.stage_entry(e.path.clone(), value);
        }
        self.apply_banner = if self.pending.is_empty() {
            Some((
                Tone::Ok,
                i18n::performance_already_matches_title().to_owned(),
                Some(i18n::performance_already_matches_body().to_owned()),
            ))
        } else {
            Some((
                Tone::Info,
                i18n::performance_staged_complock(self.pending.len()),
                Some(i18n::performance_staged_apply_hint().to_owned()),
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
                i18n::performance_staged_preset(tier, admitted.skipped),
                None,
            ));
        }
    }

    #[allow(clippy::option_option)]
    pub(super) fn convar_state(&self, name: &str) -> (Option<&str>, Option<Option<&str>>) {
        let current = self.current_map.get(name).and_then(Option::as_deref);
        let pending = self.pending_map.get(name).map(Option::as_deref);
        (current, pending)
    }

    pub(crate) fn select_convar(&mut self, name: String) {
        let (cur, pend) = self.convar_state(&name);
        let val = pend.flatten().or(cur).unwrap_or("").to_owned();
        self.selected_convar = Some(name);
        self.editor_value_input.text = val;
        self.selection_version = self.selection_version.wrapping_add(1);
    }

    pub(super) fn prepare_convar_rows(&self) -> (usize, u64) {
        let q = self.search.text.trim().to_ascii_lowercase();
        let mut cache = self.list_cache.borrow_mut();
        if cache.data_version != self.data_version || cache.query != q {
            let mut scored: Vec<(u8, CachedConvarRow)> = Vec::new();
            let mut known_names = std::collections::HashSet::new();
            if let Some(cat) = &self.catalog {
                scored.reserve(cat.convars().len());
                for meta in cat.convars() {
                    known_names.insert(meta.name.as_str());
                    if let Some(score) = match_convar_score(&q, &meta.name, meta.help_text()) {
                        let (cur, pend) = self.convar_state(&meta.name);
                        let (pending_kind, pending_value) = match pend {
                            None => (CachedPending::Unchanged, None),
                            Some(Some(v)) => (CachedPending::Value, Some(v.to_owned())),
                            Some(None) => (CachedPending::Commented, None),
                        };
                        scored.push((
                            score,
                            CachedConvarRow {
                                name: meta.name.clone(),
                                help: meta.help_text().map(ToOwned::to_owned),
                                current: cur.map(ToOwned::to_owned),
                                pending_kind,
                                pending_value,
                            },
                        ));
                    }
                }
            }
            for cur in &self.current_entries {
                if cur.path.len() == 2
                    && cur.path[0].eq_ignore_ascii_case("ConVars")
                    && !known_names.contains(cur.path[1].as_str())
                    && let Some(score) = match_convar_score(&q, &cur.path[1], None)
                {
                    let name = &cur.path[1];
                    let pend = self.pending_map.get(name).map(Option::as_deref);
                    let (pending_kind, pending_value) = match pend {
                        None => (CachedPending::Unchanged, None),
                        Some(Some(v)) => (CachedPending::Value, Some(v.to_owned())),
                        Some(None) => (CachedPending::Commented, None),
                    };
                    scored.push((
                        score,
                        CachedConvarRow {
                            name: name.clone(),
                            help: None,
                            current: cur.value.clone(),
                            pending_kind,
                            pending_value,
                        },
                    ));
                }
            }
            scored.sort_by(|(sa, a), (sb, b)| {
                if q.is_empty() {
                    let a_active = a.pending_kind.is_pending() || a.current.is_some();
                    let b_active = b.pending_kind.is_pending() || b.current.is_some();
                    b_active.cmp(&a_active).then_with(|| a.name.cmp(&b.name))
                } else {
                    sb.cmp(sa).then_with(|| a.name.cmp(&b.name))
                }
            });
            cache.rows = scored.into_iter().map(|(_, r)| r).collect();
            cache.data_version = self.data_version;
            cache.query = q;
            cache.build_seq = cache.build_seq.wrapping_add(1);
        }
        (cache.rows.len(), cache.build_seq ^ self.selection_version)
    }

    pub(super) fn convar_row_key(&self, idx: usize) -> Cow<'_, str> {
        self.list_cache
            .borrow()
            .rows
            .get(idx)
            .map_or(Cow::Borrowed("cv-missing"), |r| {
                Cow::Owned(format!("cv-{}", r.name))
            })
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
        self.rebuild_current_map();
        self.clear_pending();
        self.stage_entry(vec!["ConVars".into(), "r_shadows".into()], Some("0".into()));
        let cat = CatalogCache::default_dir()
            .and_then(|d| CatalogCache::new(d).load())
            .map(|(_, c)| c)
            .or_else(|| Catalog::parse(SHOWCASE_CATALOG_JSON).ok());
        self.set_catalog(cat);
        if self.selected_convar.is_none() {
            self.select_convar("r_shadows".into());
        }
    }
}

fn path_eq(a: &[String], b: &[String]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| x.eq_ignore_ascii_case(y))
}

fn match_convar_score(query: &str, name: &str, help: Option<&str>) -> Option<u8> {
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

/// Host hooks wiring CompLock & `Gameinfo.gi` to Activity, Conflict/Slots, and Launch.
pub(crate) struct Hooks<S: 'static> {
    pub(crate) read: fn(&S) -> &PerfState,
    pub(crate) write: fn(&mut S) -> &mut PerfState,
    pub(crate) write_activity: fn(&mut S) -> &mut ActivityState,
    pub(crate) write_conflict: fn(&mut S) -> &mut ConflictState,
    pub(crate) handle_of: fn(&S) -> Option<AppHandle<S>>,
    pub(crate) pack_store: fn(&S) -> Arc<PackStore>,
    pub(crate) on_installed_changed: fn(&mut S),
}

impl<S: 'static> Clone for Hooks<S> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<S: 'static> Copy for Hooks<S> {}

pub(crate) use view::{PackSource, pack_action_button, pending_footer, view};
pub(crate) use worker::{
    PackInstallRequest, install_pack, refresh_disk_state, remove_all_complock, restore_gameinfo,
};

pub(super) fn is_complock_or_builder_mod(m: &sidecar::InstalledMod) -> bool {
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
                files: None,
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

    #[test]
    fn stage_complock_profile_stages_and_deduplicates_scene_system_fog_entries() {
        let mut perf = PerfState::new();
        perf.set_current_entries(vec![
            ConfigEntry {
                path: vec!["SceneSystem".into(), "volumetricfog".into()],
                value: Some("1".into()),
            },
            ConfigEntry {
                path: vec!["SceneSystem".into(), "CubemapFog".into()],
                value: Some("1".into()),
            },
            ConfigEntry {
                path: vec!["SceneSystem".into(), "NonTexturedGradientFog".into()],
                value: Some("0".into()),
            },
        ]);

        let pack = complock::baked_pack();
        perf.stage_complock_profile(&pack, "2.15");

        let has_pending = |pending: &[ConfigEntry], section: &str, key: &str, expected: &str| {
            pending.iter().any(|e| {
                e.path.len() == 2
                    && e.path[0].eq_ignore_ascii_case(section)
                    && e.path[1].eq_ignore_ascii_case(key)
                    && e.value.as_deref() == Some(expected)
            })
        };
        assert!(has_pending(
            &perf.pending,
            "SceneSystem",
            "VolumetricFog",
            "0"
        ));
        assert!(has_pending(&perf.pending, "SceneSystem", "CubemapFog", "0"));
        assert!(!perf.pending.iter().any(|e| {
            e.path.len() == 2
                && e.path[0].eq_ignore_ascii_case("SceneSystem")
                && e.path[1].eq_ignore_ascii_case("NonTexturedGradientFog")
        }));

        perf.revert_path(&["scenesystem".into(), "volumetricfog".into()]);
        assert!(!has_pending(
            &perf.pending,
            "SceneSystem",
            "VolumetricFog",
            "0"
        ));
        assert!(has_pending(&perf.pending, "SceneSystem", "CubemapFog", "0"));
    }
}
