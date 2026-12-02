//! Shared `CompLock` & `Gameinfo.gi` deployment, `ConVar` catalog editor, presets, and sticky pending-changes drawer.

mod view;
mod worker;

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use rune::{AppHandle, TextEdit};
use shiv_app::runtime::release_freed_memory;
use shiv_core::complock::{self, BuilderPak, PackLoad};
use shiv_core::perf::{Catalog, CatalogCache, ConfigEntry, Tier, values_equal};
use shiv_core::sidecar;

use crate::activity::ActivityState;
use crate::conflict::ConflictState;
use crate::ui_kit::Tone;

pub(super) const API_BASE: &str = "https://api.deadlockmods.app/api";
pub(super) const SHOWCASE_CATALOG_JSON: &[u8] = br#"{"schemaVersion":1,"version":"6860","generatedAt":"2026-11-27T00:00:00Z","categories":[{"id":"render","label":"Rendering","weight":1}],"convars":[{"name":"r_aspectratio","kind":"float","default":"0","min":0.0,"max":2.6,"step":0.05,"category":"render","help":"Field of view aspect scale."},{"name":"r_shadows","kind":"bool","default":"1","category":"render","help":"Enable dynamic scene shadows."},{"name":"cl_disable_ragdolls","kind":"bool","default":"false","category":"render","help":"Disable ragdoll simulation."}],"stock":[],"community":[],"presets":[{"id":"sweaty-sample","name":"Sweaty","author":"Shiv","tier":"sweaty","blurb":"Sample sweaty preset","recommended":true,"source":{"kind":"bundled"},"entries":[{"path":["ConVars","r_shadows"],"value":"0"},{"path":["ConVars","cl_disable_ragdolls"],"value":"true"}]}],"rules":{"excludedSections":[],"guardedSections":[],"denied":[]}}"#;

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

pub(crate) use view::{pack_action_button, pending_footer, view};
pub(crate) use worker::{refresh_disk_state, remove_all_complock, restore_gameinfo};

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
