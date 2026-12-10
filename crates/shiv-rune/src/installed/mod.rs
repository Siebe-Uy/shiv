//! Installed Mods manager: load order, pak slot editing, enable/disable + conflict prompts,
//! drift/update detection, local & URL installs (`rfd` + `link_target`), and file drag-and-drop.

mod view;
mod worker;

use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use rune::{AppHandle, TextEdit};
use shiv_api::ModDto;
use shiv_app::builder_bridge::BuilderKind;
use shiv_app::describe;
use shiv_app::pack_store::PackStore;
use shiv_core::complock::{self, BuilderPak, PackLoad};
use shiv_core::drift::{self, Drift, Published};
use shiv_core::registry::{AddedSource, split_mod_id};
use shiv_core::reset::{Backup, latest_backup};
use shiv_core::sidecar::{self, InstalledMod};
use shiv_core::vpk_inspect::ConflictReport;
use shiv_repair::RepairStatus;

use crate::activity::ActivityState;
use crate::conflict::ConflictState;
use crate::i18n;
use crate::thumbs_pool::{ThumbPixels, ThumbPool};
use crate::ui_kit::Tone;
use worker::inspect_complock_facts;

pub(super) const MAX_BLURB_CHARS: usize = 120;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SourceKind {
    CompLock,
    GameBanana,
    Registry,
    Manual,
}

#[allow(clippy::struct_excessive_bools)]
#[derive(Clone, Debug)]
pub(crate) struct RowItem {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) version: Option<String>,
    pub(crate) notes: Option<String>,
    pub(crate) display_blurb: String,
    pub(crate) thumb_url: Option<String>,
    pub(crate) nsfw: bool,
    pub(crate) enabled: bool,
    pub(crate) source_kind: SourceKind,
    pub(crate) source_label: String,
    pub(crate) drift: Drift,
    pub(crate) unverified: bool,
    pub(crate) can_restore: bool,
    pub(crate) managed: bool,
    pub(crate) vpks: Vec<(PathBuf, bool)>,
    pub(crate) has_update: bool,
    pub(crate) update_label: Option<String>,
    pub(crate) builder_pak: Option<BuilderPak>,
}

#[derive(Clone, Default)]
pub(crate) struct LocalInstallModal {
    pub(crate) error: Option<String>,
    pub(crate) busy: bool,
    pub(crate) link_cancel: Option<Arc<AtomicBool>>,
}

#[derive(Clone)]
pub(crate) struct UpdateFileModal {
    pub(crate) file: PathBuf,
    pub(crate) target_id: String,
    pub(crate) target_name: String,
    pub(crate) reason: String,
    pub(crate) allow_new: bool,
    pub(crate) busy: bool,
    pub(crate) error: Option<String>,
}

#[derive(Clone)]
pub(crate) struct ModEditModal {
    pub(crate) mod_id: String,
    pub(crate) adopt: bool,
    pub(crate) error: Option<String>,
}

#[derive(Clone)]
pub(crate) struct RestoreModal {
    pub(crate) mod_id: String,
    pub(crate) name: String,
    pub(crate) current_ver: Option<String>,
    pub(crate) backup: Backup,
}

#[derive(Clone, Debug)]
pub(crate) struct ActiveTransferBar {
    pub(crate) pct: u8,
    pub(crate) installing: bool,
}

/// Complete state for the Installed Mods screen, modals, and `DnD` file handling.
#[allow(clippy::struct_excessive_bools)]
pub(crate) struct InstalledState {
    pub(crate) loading: bool,
    pub(crate) error: Option<String>,
    pub(crate) repair_stale: bool,
    pub(crate) health_by_id: BTreeMap<String, (RepairStatus, bool)>,
    pub(crate) rows: Vec<RowItem>,
    pub(crate) pak_inputs: BTreeMap<String, TextEdit>,
    pub(crate) local_source_input: TextEdit,
    pub(crate) local_name_input: TextEdit,
    pub(crate) edit_name_input: TextEdit,
    pub(crate) edit_pak_input: TextEdit,
    pub(crate) edit_notes_input: TextEdit,
    pub(crate) uninstall_confirm: Option<String>,
    pub(crate) banner: Option<(Tone, String)>,
    pub(crate) conflicts: Option<ConflictReport>,
    pub(crate) conflicts_modal_open: bool,
    pub(crate) conflict_counts: BTreeMap<String, usize>,
    pub(crate) transfers: BTreeMap<String, ActiveTransferBar>,
    pub(crate) local_modal: Option<LocalInstallModal>,
    pub(crate) update_file_modal: Option<UpdateFileModal>,
    pub(crate) edit_modal: Option<ModEditModal>,
    pub(crate) restore_modal: Option<RestoreModal>,
    pub(crate) batch_queue: VecDeque<String>,
    pub(crate) batch_running: bool,
    pub(crate) drag_hovering: bool,
    pub(crate) drop_queue: VecDeque<PathBuf>,
    pub(crate) show_nsfw: bool,
    pub(crate) list_version: u64,
    id_to_index: HashMap<String, usize>,
    raw_mods: Vec<InstalledMod>,
}

impl InstalledState {
    pub(crate) fn new(show_nsfw: bool) -> Self {
        Self {
            loading: false,
            error: None,
            repair_stale: false,
            health_by_id: BTreeMap::new(),
            rows: Vec::new(),
            pak_inputs: BTreeMap::new(),
            local_source_input: TextEdit::new(""),
            local_name_input: TextEdit::new(""),
            edit_name_input: TextEdit::new(""),
            edit_pak_input: TextEdit::new(""),
            edit_notes_input: TextEdit::new(""),
            uninstall_confirm: None,
            banner: None,
            conflicts: None,
            conflicts_modal_open: false,
            conflict_counts: BTreeMap::new(),
            transfers: BTreeMap::new(),
            local_modal: None,
            update_file_modal: None,
            edit_modal: None,
            restore_modal: None,
            batch_queue: VecDeque::new(),
            batch_running: false,
            drag_hovering: false,
            drop_queue: VecDeque::new(),
            show_nsfw,
            list_version: 0,
            id_to_index: HashMap::new(),
            raw_mods: Vec::new(),
        }
    }

    pub(crate) fn bump_list_version(&mut self) {
        self.list_version = self.list_version.wrapping_add(1);
    }

    pub(crate) fn view_version(&self) -> u64 {
        self.list_version
            ^ (self.rows.len() as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15)
            ^ u64::from(self.show_nsfw)
    }

    fn rebuild_index(&mut self) {
        self.id_to_index.clear();
        self.id_to_index.reserve(self.rows.len());
        for (idx, row) in self.rows.iter().enumerate() {
            self.id_to_index.entry(row.id.clone()).or_insert(idx);
        }
    }

    pub(crate) fn set_rows(&mut self, rows: Vec<RowItem>, raw_mods: Vec<InstalledMod>) {
        self.raw_mods = raw_mods;
        self.rows = rows;
        self.rebuild_index();
        self.bump_list_version();
    }

    pub(crate) fn set_health_map(&mut self, health: BTreeMap<String, (RepairStatus, bool)>) {
        if self.health_by_id != health {
            self.health_by_id = health;
            self.bump_list_version();
        }
    }

    pub(crate) fn fixable_count(&self) -> usize {
        self.health_by_id
            .values()
            .filter(|(st, _)| matches!(st, RepairStatus::Fixable | RepairStatus::PartlyFixable))
            .count()
    }

    pub(crate) fn index_of(&self, id: &str) -> Option<usize> {
        if let Some(&idx) = self.id_to_index.get(id)
            && self.rows.get(idx).is_some_and(|r| r.id == id)
        {
            return Some(idx);
        }
        self.rows.iter().position(|r| r.id == id)
    }

    pub(crate) fn row_key(&self, idx: usize) -> Cow<'_, str> {
        self.rows
            .get(idx)
            .map_or(Cow::Borrowed("missing"), |r| Cow::Borrowed(r.id.as_str()))
    }

    pub(crate) fn set_uninstall_confirm(&mut self, id: Option<String>) {
        self.uninstall_confirm = id;
        self.bump_list_version();
    }

    pub(crate) fn open_local_modal(&mut self, source: &str, name: &str) {
        source.clone_into(&mut self.local_source_input.text);
        name.clone_into(&mut self.local_name_input.text);
        self.local_modal = Some(LocalInstallModal::default());
    }

    pub(crate) fn open_edit_modal_by_id(&mut self, mod_id: &str) {
        let Some(idx) = self.index_of(mod_id) else {
            return;
        };
        let item = &self.rows[idx];
        item.name.clone_into(&mut self.edit_name_input.text);
        self.edit_pak_input.text.clear();
        item.notes
            .as_deref()
            .unwrap_or("")
            .clone_into(&mut self.edit_notes_input.text);
        self.edit_modal = Some(ModEditModal {
            mod_id: item.id.clone(),
            adopt: !item.managed,
            error: None,
        });
    }

    pub(crate) fn set_conflicts(&mut self, mut report: ConflictReport) {
        report.conflicts.clear();
        report.conflicts.shrink_to_fit();
        let mut counts = BTreeMap::new();
        for pair in &report.pairs {
            *counts.entry(pair.loser_id.clone()).or_insert(0) += pair.file_count;
        }
        self.conflict_counts = counts;
        self.conflicts = Some(report);
        self.bump_list_version();
    }

    pub(crate) fn has_modal(&self) -> bool {
        self.local_modal.is_some()
            || self.update_file_modal.is_some()
            || self.edit_modal.is_some()
            || self.restore_modal.is_some()
            || self.conflicts_modal_open
    }

    pub(crate) fn updatable_ids(&self) -> Vec<String> {
        self.rows
            .iter()
            .filter(|r| r.has_update)
            .map(|r| r.id.clone())
            .collect()
    }

    pub(crate) fn seed_showcase(&mut self) {
        self.loading = false;
        self.error = None;
        self.repair_stale = false;
        self.rows = vec![
            RowItem {
                id: "complock-hud".into(),
                name: "HUD++".into(),
                version: Some("6860".into()),
                notes: Some("Cumulative damage variant".into()),
                display_blurb: "Cumulative damage variant".into(),
                thumb_url: None,
                nsfw: false,
                enabled: true,
                source_kind: SourceKind::CompLock,
                source_label: "CompLock".into(),
                drift: Drift::Pristine,
                unverified: false,
                can_restore: false,
                managed: true,
                vpks: Vec::new(),
                has_update: false,
                update_label: None,
                builder_pak: None,
            },
            RowItem {
                id: "mod-0".into(),
                name: "Haze Crimson Coat".into(),
                version: Some("2026-11-28".into()),
                notes: None,
                display_blurb: "High-contrast crimson trenchcoat texture overhaul for Haze calibrated for clarity.".into(),
                thumb_url: None,
                nsfw: false,
                enabled: true,
                source_kind: SourceKind::GameBanana,
                source_label: "GameBanana".into(),
                drift: Drift::UpdateAvailable,
                unverified: false,
                can_restore: true,
                managed: true,
                vpks: Vec::new(),
                has_update: true,
                update_label: Some("2026-12-01".into()),
                builder_pak: None,
            },
            RowItem {
                id: "local-custom".into(),
                name: "Custom Menu Music".into(),
                version: None,
                notes: Some("Installed from local archive".into()),
                display_blurb: "Installed from local archive".into(),
                thumb_url: None,
                nsfw: false,
                enabled: false,
                source_kind: SourceKind::Manual,
                source_label: "Manual".into(),
                drift: Drift::Pristine,
                unverified: false,
                can_restore: false,
                managed: true,
                vpks: Vec::new(),
                has_update: false,
                update_label: None,
                builder_pak: None,
            },
        ];
        self.pak_inputs.clear();
        self.pak_inputs
            .insert("complock-hud".into(), TextEdit::new("1"));
        self.pak_inputs.insert("mod-0".into(), TextEdit::new("2"));
        self.pak_inputs
            .insert("local-custom".into(), TextEdit::new("3"));
        self.health_by_id.clear();
        self.health_by_id
            .insert("complock-hud".into(), (RepairStatus::Fixed, false));
        self.health_by_id
            .insert("mod-0".into(), (RepairStatus::Fixable, false));
        self.rebuild_index();
        self.bump_list_version();
    }
}

type OpenLocalDetailFn<S> = fn(&mut S, String, Vec<(PathBuf, bool)>, Option<String>);

/// Host hooks wiring Installed actions to Catalog/Browse, Activity, Conflict, CompLock, and Launch.
pub(crate) struct Hooks<S: 'static> {
    pub(crate) read: fn(&S) -> &InstalledState,
    pub(crate) write: fn(&mut S) -> &mut InstalledState,
    pub(crate) read_thumbs: fn(&S) -> (&ThumbPool, &ThumbPixels),
    pub(crate) write_activity: fn(&mut S) -> &mut ActivityState,
    pub(crate) write_conflict: fn(&mut S) -> &mut ConflictState,
    pub(crate) handle_of: fn(&S) -> Option<AppHandle<S>>,
    pub(crate) pack_store: fn(&S) -> Arc<PackStore>,
    pub(crate) catalog_snapshot: fn(&S) -> Arc<Vec<ModDto>>,
    pub(crate) open_browse_mod: fn(&mut S, &str),
    pub(crate) open_local_detail: OpenLocalDetailFn<S>,
    pub(crate) open_gb_link: fn(&mut S, bool, String),
    pub(crate) open_repair: fn(&mut S),
    pub(crate) refresh_pack: fn(&mut S, bool),
    pub(crate) update_browse_mod: fn(&mut S, String),
    pub(crate) open_builder: fn(&mut S, BuilderKind),
    pub(crate) on_mods_changed: fn(&mut S),
}

impl<S: 'static> Clone for Hooks<S> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<S: 'static> Copy for Hooks<S> {}

pub(crate) use view::{overlay_view, view};
pub(crate) use worker::{
    enqueue_dropped_files, open_restore_modal_for_id, pump_batch_queue, reload,
};

fn format_display_blurb(
    m: &InstalledMod,
    cat_match: Option<&ModDto>,
    notes: Option<&str>,
    version: Option<&str>,
) -> String {
    let raw = notes
        .filter(|n| !n.trim().is_empty())
        .map(ToOwned::to_owned)
        .or_else(|| {
            cat_match
                .and_then(|c| c.description.as_deref())
                .and_then(|d| describe::compact_blurb(d, MAX_BLURB_CHARS))
        })
        .unwrap_or_else(|| {
            let pak_nums: Vec<String> = m
                .vpks
                .iter()
                .filter_map(|v| v.pak.map(|n| format!("pak{n:02}")))
                .collect();
            let pak_summary = if pak_nums.is_empty() {
                i18n::installed_file_count(m.vpks.len())
            } else {
                pak_nums.join(", ")
            };
            let enabled_cnt = m.vpks.iter().filter(|v| v.enabled).count();
            let partly_enabled = enabled_cnt > 0 && enabled_cnt < m.vpks.len();
            let mut parts: Vec<&str> = Vec::new();
            if let Some(a) = cat_match.and_then(|c| c.author.as_deref()) {
                parts.push(a);
            }
            if let Some(v) = version {
                parts.push(v);
            }
            if partly_enabled {
                parts.push(i18n::installed_partly_enabled());
            }
            parts.push(&pak_summary);
            parts.join("  \u{b7}  ")
        });
    match raw.char_indices().nth(MAX_BLURB_CHARS) {
        Some((cut, _)) => raw[..cut].to_owned(),
        None => raw,
    }
}

pub(super) fn build_row_item(
    m: &InstalledMod,
    _idx: usize,
    addons_dir: &Path,
    catalog: &[ModDto],
    reg_sources: &[AddedSource],
    pack: &PackLoad,
) -> RowItem {
    let sc = m.sidecar.as_ref();
    let id = sc.map_or_else(
        || {
            m.vpks
                .first()
                .and_then(|v| v.file.file_name())
                .and_then(|n| n.to_str())
                .map_or_else(|| "unmanaged".to_owned(), |n| format!("file:{n}"))
        },
        |s| s.mod_id.clone(),
    );
    let (complock_title, builder_pak) = inspect_complock_facts(m, sc);
    let is_complock_vpk = complock_title.is_some() || builder_pak.is_some();

    let name = sc.map_or_else(
        || {
            builder_pak
                .map(|b| b.display_name().to_owned())
                .or_else(|| complock_title.clone())
                .unwrap_or_else(|| {
                    m.vpks
                        .first()
                        .and_then(|v| v.file.file_stem())
                        .and_then(|n| n.to_str())
                        .unwrap_or_else(|| i18n::installed_unmanaged_vpk())
                        .to_owned()
                })
        },
        |s| s.name.clone(),
    );
    let cat_match = sc.and_then(|s| catalog.iter().find(|c| c.id == s.mod_id));
    let (source_kind, source_label) = classify_source(sc, reg_sources, is_complock_vpk);
    let published = published_for_mod(
        &id,
        sc,
        cat_match,
        complock_title.as_deref(),
        builder_pak.is_some(),
        pack,
    );
    let drift_state = drift::state(
        drift::files_untouched(m),
        sc.and_then(|s| s.version.as_deref()),
        &published,
    );
    let (has_update, update_label) =
        compute_update_info(sc, cat_match, Some(&published), drift_state);
    let can_restore = sc.is_some() && latest_backup(addons_dir, &id).is_some();
    let version = sc.and_then(|s| s.version_label.clone().or_else(|| s.version.clone()));
    let notes = sc.and_then(|s| s.notes.clone());
    let display_blurb = format_display_blurb(m, cat_match, notes.as_deref(), version.as_deref());
    let thumb_url = sc
        .and_then(|s| s.thumbnail_url.clone())
        .or_else(|| {
            cat_match
                .and_then(shiv_api::ModDto::effective_thumbnail_url)
                .map(ToOwned::to_owned)
        })
        .or_else(|| complock_thumb_url(&id, complock_title.as_deref(), pack));

    RowItem {
        id,
        name,
        version,
        notes,
        display_blurb,
        thumb_url,
        nsfw: sc
            .and_then(|s| s.nsfw)
            .or_else(|| cat_match.map(|c| c.is_nsfw))
            .unwrap_or(false),
        enabled: m.is_enabled(),
        source_kind,
        source_label,
        drift: drift_state,
        unverified: sc.is_some_and(|s| s.unverified == Some(true)),
        can_restore,
        managed: sc.is_some(),
        vpks: m.vpks.iter().map(|v| (v.file.clone(), v.enabled)).collect(),
        has_update,
        update_label,
        builder_pak,
    }
}

pub(super) fn complock_thumb_url(
    id: &str,
    complock_title: Option<&str>,
    pack: &PackLoad,
) -> Option<String> {
    let suffix = id.strip_prefix(complock::MOD_PREFIX);
    let is_hud = suffix == Some(complock::HUD_ID)
        || complock_title.is_some_and(|t| t.eq_ignore_ascii_case("HUD++"));
    if is_hud {
        return pack
            .hud()?
            .shots
            .first()
            .and_then(|shot| complock::site_url(&shot.src));
    }
    let opt = suffix
        .and_then(|opt_id| pack.options().iter().find(|o| o.id == opt_id))
        .or_else(|| {
            complock_title.and_then(|title| {
                pack.options()
                    .iter()
                    .find(|o| o.title.eq_ignore_ascii_case(title))
            })
        })?;
    opt.after
        .as_deref()
        .or_else(|| opt.pics.first().map(|p| p.src.as_str()))
        .or(opt.before.as_deref())
        .and_then(complock::site_url)
}

pub(super) fn published_for_mod(
    id: &str,
    sc: Option<&sidecar::Sidecar>,
    cat_match: Option<&ModDto>,
    complock_title: Option<&str>,
    is_builder: bool,
    pack: &PackLoad,
) -> Published {
    if complock::is_legacy_generated_id(id) {
        return Published::Unknown;
    }
    if id.starts_with(complock::MOD_PREFIX) {
        return pack.published(id);
    }
    if split_mod_id(id).is_some() {
        return cat_match
            .and_then(ModDto::version)
            .map_or(Published::Unknown, |ver| {
                Published::Current(std::iter::once(ver.to_owned()).collect())
            });
    }
    if sc.is_some_and(|s| !sidecar::is_local(&s.mod_id)) || is_builder {
        return Published::Unknown;
    }
    complock_title.map_or(Published::Unknown, |t| pack.published_for_title(t))
}

pub(super) fn classify_source(
    sc: Option<&sidecar::Sidecar>,
    reg_sources: &[AddedSource],
    is_complock_vpk: bool,
) -> (SourceKind, String) {
    let Some(s) = sc else {
        return if is_complock_vpk {
            (SourceKind::CompLock, "CompLock".into())
        } else {
            (SourceKind::Manual, i18n::manual_label().into())
        };
    };
    if s.mod_id.starts_with(complock::MOD_PREFIX) || complock::is_legacy_generated_id(&s.mod_id) {
        return (SourceKind::CompLock, "CompLock".into());
    }
    if let Some((source_id, _)) = split_mod_id(&s.mod_id) {
        let label = reg_sources
            .iter()
            .find(|src| src.source_id == source_id)
            .map_or(source_id, |src| src.name.clone());
        return (SourceKind::Registry, label);
    }
    if sidecar::is_local(&s.mod_id) {
        return if is_complock_vpk {
            (SourceKind::CompLock, "CompLock".into())
        } else {
            (SourceKind::Manual, i18n::manual_label().into())
        };
    }
    (SourceKind::GameBanana, "GameBanana".into())
}

pub(super) fn compute_update_info(
    sc: Option<&sidecar::Sidecar>,
    cat_match: Option<&ModDto>,
    published: Option<&Published>,
    drift_state: Drift,
) -> (bool, Option<String>) {
    if published.is_some() && drift_state == Drift::UpdateAvailable {
        return (true, Some(i18n::installed_new_build().into()));
    }
    if let (Some(s), Some(dto)) = (sc, cat_match)
        && let (Some(inst_v), Some(cat_v)) = (s.version.as_deref(), dto.version())
        && cat_v != inst_v
    {
        return (true, Some(cat_v.to_owned()));
    }
    (false, None)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_vpk_v1(entries: &[(&str, &str, &str, &[u8])]) -> Vec<u8> {
        let mut tree = Vec::new();
        let mut blobs = Vec::new();
        for (ext, dir, name, data) in entries {
            tree.extend_from_slice(ext.as_bytes());
            tree.push(0);
            tree.extend_from_slice(dir.as_bytes());
            tree.push(0);
            tree.extend_from_slice(name.as_bytes());
            tree.push(0);
            tree.extend_from_slice(&complock::crc32(data).to_le_bytes());
            tree.extend_from_slice(&0u16.to_le_bytes());
            tree.extend_from_slice(&0x7fffu16.to_le_bytes());
            let off = u32::try_from(blobs.len()).expect("test blob offset");
            let len = u32::try_from(data.len()).expect("test blob length");
            tree.extend_from_slice(&off.to_le_bytes());
            tree.extend_from_slice(&len.to_le_bytes());
            tree.extend_from_slice(&0xffffu16.to_le_bytes());
            blobs.extend_from_slice(data);
            tree.push(0);
            tree.push(0);
        }
        tree.push(0);
        let mut out = Vec::new();
        out.extend_from_slice(&0x55aa_1234u32.to_le_bytes());
        out.extend_from_slice(&1u32.to_le_bytes());
        let tree_len = u32::try_from(tree.len()).expect("test tree len");
        out.extend_from_slice(&tree_len.to_le_bytes());
        out.extend_from_slice(&tree);
        out.extend_from_slice(&blobs);
        out
    }

    fn dummy_sidecar(addons: &Path, mod_id: &str, name: &str, vpk_name: &str) -> sidecar::Sidecar {
        let vpk_path = addons.join(vpk_name);
        let stamp = sidecar::Stamp::of_files([vpk_path.as_path()]).expect("stamp vpk");
        sidecar::Sidecar {
            mod_id: mod_id.into(),
            name: name.into(),
            version: Some("rev-1".into()),
            version_label: Some("1.0".into()),
            thumbnail_url: None,
            vpks: vec![vpk_name.into()],
            nsfw: None,
            hero: None,
            category: None,
            notes: None,
            source: None,
            stamps: Some(vec![stamp]),
            unverified: None,
            files: None,
        }
    }

    #[test]
    fn custom_registry_and_catalog_mods_with_complock_addoninfo_keep_their_source_and_are_not_retired()
     {
        let dir = tempfile::tempdir().expect("tempdir");
        let addons = dir.path();
        let retired_addoninfo = b"\"AddonInfo\"\n{\n\t\"addontitle\"\t\"No Sound - jcStani\"\n\t\"addonauthor\"\t\"jcStani\"\n}\n";
        let vpk_bytes = test_vpk_v1(&[("txt", " ", "addoninfo", retired_addoninfo)]);

        let reg_src = AddedSource {
            descriptor_url: "https://mods.example.com/dmm-source.json".into(),
            origin: "https://mods.example.com".into(),
            source_id: "luxus-packs".into(),
            name: "Luxus Registry".into(),
            api_origins: vec!["https://mods.example.com".into()],
            download_origins: vec!["https://mods.example.com".into()],
            enabled: true,
        };
        let reg_mod_id = reg_src.mod_id_of("no-sound");
        std::fs::write(addons.join("pak10_dir.vpk"), &vpk_bytes).expect("write reg vpk");
        sidecar::write(
            addons,
            &dummy_sidecar(addons, &reg_mod_id, "No Sound", "pak10_dir.vpk"),
        )
        .expect("write reg sidecar");

        std::fs::write(addons.join("pak11_dir.vpk"), &vpk_bytes).expect("write gb vpk");
        sidecar::write(
            addons,
            &dummy_sidecar(addons, "gb-9999", "Thicker Outlines", "pak11_dir.vpk"),
        )
        .expect("write gb sidecar");

        std::fs::write(addons.join("pak12_dir.vpk"), &vpk_bytes).expect("write unmanaged vpk");

        let grouped = sidecar::group(addons);
        let pack = complock::baked_pack();
        let sources = [reg_src];

        let reg_mod = grouped
            .iter()
            .find(|m| m.sidecar.as_ref().is_some_and(|s| s.mod_id == reg_mod_id))
            .expect("registry mod grouped");
        let reg_row = build_row_item(reg_mod, 0, addons, &[], &sources, &pack);
        assert_eq!(reg_row.source_kind, SourceKind::Registry);
        assert_eq!(reg_row.source_label, "Luxus Registry");
        assert_eq!(reg_row.drift, Drift::Pristine);

        let gb_mod = grouped
            .iter()
            .find(|m| m.sidecar.as_ref().is_some_and(|s| s.mod_id == "gb-9999"))
            .expect("gb mod grouped");
        let gb_row = build_row_item(gb_mod, 1, addons, &[], &sources, &pack);
        assert_eq!(gb_row.source_kind, SourceKind::GameBanana);
        assert_eq!(gb_row.drift, Drift::Pristine);

        let manual_mod = grouped
            .iter()
            .find(|m| m.sidecar.is_none())
            .expect("unmanaged mod grouped");
        let manual_row = build_row_item(manual_mod, 2, addons, &[], &sources, &pack);
        assert_eq!(manual_row.source_kind, SourceKind::CompLock);
        assert_eq!(manual_row.drift, Drift::Retired);
    }
}
