//! Portable `mp1` v1.1 export for profiles.

use std::collections::{BTreeMap, BTreeSet};

use crate::game::GamePaths;
use crate::modprofile::{
    self, GrimoireCrosshair, LocalModRecord, ModHint, ModProfileDoc, ModRef, PortableMod, ToolInfo,
};
use crate::profiles::{ProfileError, acquire_and_load, find, materialize, store};
use crate::timestamp::rfc3339_utc_now;

/// `GameBanana` provenance supplied by the caller when exporting a portable `mp1` document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PortableOrigin {
    pub submission_id: u64,
    pub file_id: Option<u64>,
    pub is_audio: bool,
    pub file_label: Option<String>,
    pub original_file_name: Option<String>,
}

fn safe_vpk_stem_from(candidate: &str) -> Option<String> {
    let trimmed = candidate.trim();
    let stem = trimmed
        .strip_suffix(".vpk")
        .or_else(|| trimmed.strip_suffix(".VPK"))?;
    let valid = !stem.is_empty()
        && stem != "."
        && !stem.contains("..")
        && !stem.contains(['/', '\\', '\0'])
        && !stem.chars().any(char::is_control);
    valid.then(|| stem.to_owned())
}

fn infer_vpk_stem(rec: &LocalModRecord, origin: &PortableOrigin) -> Option<String> {
    if let Some(orig_name) = origin.original_file_name.as_deref()
        && let Some(stem) = safe_vpk_stem_from(orig_name)
    {
        return Some(stem);
    }
    rec.files
        .as_ref()?
        .iter()
        .find_map(|f| safe_vpk_stem_from(f))
}

fn sort_local_mods_for_export(local_mods: &mut [LocalModRecord]) {
    local_mods.sort_by_key(|rec| {
        let shard = rec
            .blobs
            .iter()
            .map(|b| if b.shard == 0 { 1 } else { b.shard })
            .min()
            .unwrap_or(u32::MAX);
        let pak = rec
            .blobs
            .iter()
            .map(|b| {
                if b.pak_number == 0 {
                    u32::MAX
                } else {
                    b.pak_number
                }
            })
            .min()
            .unwrap_or(u32::MAX);
        (shard, pak, rec.name.to_ascii_lowercase())
    });
}

fn build_portable_entries(
    mut local_mods: Vec<LocalModRecord>,
    remote_of: &dyn Fn(&str) -> Option<PortableOrigin>,
) -> (Vec<PortableMod>, BTreeMap<String, String>, Vec<String>) {
    sort_local_mods_for_export(&mut local_mods);
    let mut portable_mods = Vec::new();
    let mut warnings = Vec::new();
    let mut integrity: BTreeMap<String, String> = BTreeMap::new();

    for rec in local_mods {
        let Some(origin) = remote_of(&rec.mod_id).filter(|o| o.submission_id > 0) else {
            warnings.push(format!(
                "{}: omitted (local or non-GameBanana mod)",
                rec.name
            ));
            continue;
        };
        if let Some(primary) = rec.blobs.first() {
            integrity.insert(origin.submission_id.to_string(), primary.dir_blob.clone());
        }
        let vpk_stem = infer_vpk_stem(&rec, &origin);
        let vpk_index = vpk_stem.as_ref().map(|_| 0);
        let priority = u32::try_from(portable_mods.len()).unwrap_or(u32::MAX);
        portable_mods.push(PortableMod {
            source: "gamebanana".to_owned(),
            mod_ref: ModRef::GameBanana {
                submission_id: origin.submission_id,
                file_id: origin.file_id.unwrap_or(0),
                section: Some(if origin.is_audio { "Sound" } else { "Mod" }.to_owned()),
                vpk_index,
                vpk_stem,
            },
            enabled: rec.enabled,
            priority,
            hint: Some(ModHint {
                name: Some(rec.name),
                author: None,
                category: rec.category,
                hero: rec.hero,
                thumbnail_url: rec.thumbnail_url,
                file_label: origin.file_label,
            }),
        });
    }

    (portable_mods, integrity, warnings)
}

/// Export profile `id` as a portable `mp1` v1.1 document with local Vault refs
/// stripped, optional `gameinfo` / `crosshair` extensions, and SHA-256 integrity
/// digests for `GameBanana`-backed mods.
///
/// # Errors
///
/// [`ProfileError::Unknown`] when `id` is missing, or the capture/read errors.
pub fn export_portable(
    paths: &GamePaths,
    id: &str,
    remote_of: &dyn Fn(&str) -> Option<PortableOrigin>,
    include_gameinfo: bool,
    include_crosshair: bool,
) -> Result<(ModProfileDoc, Vec<String>), ProfileError> {
    export_portable_selected(
        paths,
        id,
        remote_of,
        None,
        include_gameinfo,
        include_crosshair,
    )
}

/// Like [`export_portable`], optionally restricting the exported mods to
/// `selected_mod_ids` by exact local `mod_id` before computing `mp1` entries
/// and `integrity` hashes.
///
/// # Errors
///
/// [`ProfileError::Unknown`] when `id` is missing, or the capture/read errors.
pub fn export_portable_selected(
    paths: &GamePaths,
    id: &str,
    remote_of: &dyn Fn(&str) -> Option<PortableOrigin>,
    selected_mod_ids: Option<&BTreeSet<String>>,
    include_gameinfo: bool,
    include_crosshair: bool,
) -> Result<(ModProfileDoc, Vec<String>), ProfileError> {
    let (guard, profiles) = acquire_and_load(paths)?;
    find(&profiles, id)?;
    if profiles.active == id {
        materialize::capture_live_into_profile(paths, id, guard.permit())?;
    }

    let source_doc = store::read_profile_doc(paths, id)?;
    drop(guard);
    let mut out = source_doc.clone();
    modprofile::FORMAT.clone_into(&mut out.format);
    modprofile::SCHEMA_VERSION.clone_into(&mut out.schema_version);
    out.game = modprofile::GameIdentity::deadlock();
    out.exported_at = Some(rfc3339_utc_now());
    out.exported_by = Some(ToolInfo::shiv());

    let mut shiv_ext = source_doc.shiv_extension().unwrap_or_default();
    let mut local_mods = shiv_ext.local.take().map_or_default(|l| l.mods);
    if let Some(allowed) = selected_mod_ids {
        local_mods.retain(|rec| allowed.contains(&rec.mod_id));
    }
    let (portable_mods, integrity, warnings) = build_portable_entries(local_mods, remote_of);
    out.mods = portable_mods;
    shiv_ext.integrity = integrity;
    out.set_shiv_extension(&shiv_ext)?;

    if include_crosshair
        && profiles.active == id
        && let Ok(steam) = crate::crosshair::locate_steam()
        && let Ok(user_dir) = crate::crosshair::user_dir(&steam)
        && let Ok(Some(cfg)) = crate::crosshair::load(paths, &user_dir)
    {
        let mut grim = out.grimoire_extension().unwrap_or_default();
        grim.crosshair = Some(GrimoireCrosshair::from(&cfg));
        out.set_grimoire_extension(&grim)?;
    }

    Ok((
        modprofile::strip_local_for_export(&out, include_gameinfo, include_crosshair),
        warnings,
    ))
}
