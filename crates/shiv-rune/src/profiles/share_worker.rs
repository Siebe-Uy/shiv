//! Background worker helpers for `mp1:` share codes, `.modprofile.json` export/import,
//! Vault deduplication reuse, SHA-256 integrity checks, and opt-in extension application.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use shiv_api::{Client, DownloadFile, GameBananaClient, ModDto, SharedProfileMod};
use shiv_app::game_locator::locate_game;
use shiv_app::link_target::{self, LinkTarget};
use shiv_app::runtime::spawn_worker;
use shiv_core::autoexec;
use shiv_core::crosshair;
use shiv_core::game::{self, GamePaths};
use shiv_core::install::{InstallGuard, ModMeta, install_with_cancel};
use shiv_core::migrate::{self, Mp1Profile};
use shiv_core::modprofile::{
    self, EncodeMode, LocalModRecord, ModProfileDoc, ModProfileError, ModRef,
};
use shiv_core::perf::Tier;
use shiv_core::profiles::{self, GameinfoPresetKind, PortableOrigin};
use shiv_core::sidecar;

use super::{
    Hooks, ImportApplyOptions, ImportTab, ResolveStatus, ResolvedPreviewMod, ShareFormat,
    ShareOutcome, SharePreview, refresh,
};
use crate::clipboard;
use crate::i18n;
use crate::ui_kit::Tone;

#[derive(Default)]
pub(crate) struct VaultIndex {
    pub(crate) by_sha256: BTreeMap<String, LocalModRecord>,
    pub(crate) by_mod_id: BTreeMap<String, LocalModRecord>,
}

pub(crate) struct ResolvedShareInput {
    pub(crate) name: Option<String>,
    pub(crate) description: Option<String>,
    pub(crate) preview: SharePreview,
}

pub(crate) struct ShareImportOutcome {
    pub(crate) profile_name: String,
    pub(crate) downloaded: usize,
    pub(crate) vault_reused: usize,
    pub(crate) skipped: usize,
    pub(crate) warnings: Vec<String>,
}

fn resolve_portable_origin(
    catalog: &[ModDto],
    mod_id: &str,
    files: Option<&[String]>,
) -> Option<PortableOrigin> {
    let original_file_name = files.and_then(|f| f.first()).cloned();
    if let Some(dto) = catalog.iter().find(|d| d.id == mod_id)
        && let Ok(submission_id) = dto.remote_id.trim().parse::<u64>()
        && submission_id > 0
    {
        return Some(PortableOrigin {
            submission_id,
            file_id: None,
            is_audio: dto.is_audio,
            file_label: None,
            original_file_name,
        });
    }
    let submission_id = mod_id
        .strip_prefix("gb-")
        .and_then(|s| s.parse::<u64>().ok())
        .filter(|&id| id > 0)?;
    Some(PortableOrigin {
        submission_id,
        file_id: None,
        is_audio: false,
        file_label: None,
        original_file_name,
    })
}

/// Worker body: loads `files` hints for a profile's mods so `export_portable` can infer `vpkStem`.
fn collect_profile_files(paths: &GamePaths, profile_id: &str) -> BTreeMap<String, Vec<String>> {
    let mut map = BTreeMap::new();
    if let Some(manifest) = profiles::profile_manifest_path(paths, profile_id)
        && let Ok(doc) = modprofile::read_file(&manifest)
        && let Some(local) = doc.shiv_extension().and_then(|s| s.local)
    {
        for rec in local.mods {
            if let Some(files) = rec.files {
                map.insert(rec.mod_id, files);
            }
        }
        return map;
    }
    for installed in sidecar::group_all_shards(&paths.addons) {
        if let Some(sc) = installed.sidecar
            && let Some(files) = sc.files
        {
            map.insert(sc.mod_id, files);
        }
    }
    map
}

/// Worker body: exports a portable `mp1` v1.1 document for `profile_id`.
pub(crate) fn export_portable_profile_doc(
    paths: &GamePaths,
    profile_id: &str,
    catalog: &[ModDto],
    selected_mod_ids: Option<&BTreeSet<String>>,
    include_gameinfo: bool,
    include_crosshair: bool,
) -> Result<(ModProfileDoc, Vec<String>), String> {
    let files_by_mod = collect_profile_files(paths, profile_id);
    profiles::export_portable_selected(
        paths,
        profile_id,
        &|mod_id| {
            let files = files_by_mod.get(mod_id).map(Vec::as_slice);
            resolve_portable_origin(catalog, mod_id, files)
        },
        selected_mod_ids,
        include_gameinfo,
        include_crosshair,
    )
    .map_err(|e| e.to_string())
}

fn is_valid_sha256_hex(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn vault_blob_exists(citadel: &Path, sha256: &str) -> bool {
    is_valid_sha256_hex(sha256)
        && citadel
            .join(".shiv")
            .join("blobs")
            .join(&sha256[..2])
            .join(format!("{sha256}.blob"))
            .is_file()
}

fn record_blobs_in_vault(citadel: &Path, rec: &LocalModRecord) -> bool {
    !rec.blobs.is_empty()
        && rec.blobs.iter().all(|b| {
            vault_blob_exists(citadel, &b.dir_blob)
                && b.chunk_blobs.iter().all(|c| vault_blob_exists(citadel, c))
        })
}

/// Worker body: indexes all verified Vault-backed mod records across local profiles.
pub(crate) fn index_vault_records(paths: &GamePaths) -> VaultIndex {
    let mut index = VaultIndex::default();
    let Some(citadel) = paths.addons.parent() else {
        return index;
    };
    if !profiles::is_set_up(paths) {
        return index;
    }
    let _ = profiles::sync_active(paths);
    let Ok(loaded) = profiles::load(paths) else {
        return index;
    };
    for prof in &loaded.profiles {
        let Some(manifest_path) = profiles::profile_manifest_path(paths, &prof.id) else {
            continue;
        };
        let Ok(doc) = modprofile::read_file(&manifest_path) else {
            continue;
        };
        let Some(local) = doc.shiv_extension().and_then(|s| s.local) else {
            continue;
        };
        for rec in local.mods {
            if !record_blobs_in_vault(citadel, &rec) {
                continue;
            }
            if let Some(primary) = rec.blobs.first() {
                index
                    .by_sha256
                    .entry(primary.dir_blob.clone())
                    .or_insert_with(|| rec.clone());
            }
            index.by_mod_id.entry(rec.mod_id.clone()).or_insert(rec);
        }
    }
    index
}

fn find_catalog_dto<'a>(
    catalog: &'a [ModDto],
    remote_id: &str,
    want_audio: Option<bool>,
) -> Option<&'a ModDto> {
    catalog
        .iter()
        .find(|c| c.remote_id == remote_id && want_audio.is_none_or(|a| c.is_audio == a))
}

fn find_vault_record(
    vault: &VaultIndex,
    expected_sha256: Option<&str>,
    file_id: Option<u64>,
    dto: Option<&ModDto>,
    remote_id: &str,
) -> Option<LocalModRecord> {
    if let Some(sha) = expected_sha256 {
        return vault.by_sha256.get(sha).cloned();
    }
    if file_id.is_some() {
        return None;
    }
    if let Some(d) = dto
        && let Some(rec) = vault.by_mod_id.get(&d.id)
    {
        return Some(rec.clone());
    }
    vault.by_mod_id.get(&format!("gb-{remote_id}")).cloned()
}

fn preview_from_modprofile_doc(
    doc: &ModProfileDoc,
    catalog: &[ModDto],
    vault: &VaultIndex,
) -> SharePreview {
    let shiv_ext = doc.shiv_extension().unwrap_or_default();
    let grim_ext = doc.grimoire_extension().unwrap_or_default();
    let mut entries = Vec::with_capacity(doc.mods.len());

    for m in &doc.mods {
        let hint_name = m
            .hint
            .as_ref()
            .and_then(|h| h.name.as_deref())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let file_label = m
            .hint
            .as_ref()
            .and_then(|h| h.file_label.as_deref())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);

        match &m.mod_ref {
            ModRef::GameBanana {
                submission_id,
                file_id,
                section,
                ..
            } if m.source.eq_ignore_ascii_case("gamebanana") => {
                let remote_id = submission_id.to_string();
                let want_audio = section.as_deref().map(|s| s.eq_ignore_ascii_case("sound"));
                let dto = find_catalog_dto(catalog, &remote_id, want_audio).cloned();
                let file_id = (*file_id > 0).then_some(*file_id);
                let expected_sha256 = shiv_ext.integrity.get(&remote_id).cloned();
                let vault_rec = find_vault_record(
                    vault,
                    expected_sha256.as_deref(),
                    file_id,
                    dto.as_ref(),
                    &remote_id,
                );

                let (status, display_name) = if let Some(ref rec) = vault_rec {
                    let name = dto
                        .as_ref()
                        .map(|d| d.name.clone())
                        .or(hint_name)
                        .unwrap_or_else(|| rec.name.clone());
                    (ResolveStatus::AlreadyInVault, name)
                } else if let Some(ref d) = dto {
                    let st = if file_id.is_some() {
                        ResolveStatus::Exact
                    } else {
                        ResolveStatus::Upgraded
                    };
                    (st, d.name.clone())
                } else {
                    (
                        ResolveStatus::Unresolvable,
                        hint_name.unwrap_or_else(|| format!("GameBanana #{remote_id}")),
                    )
                };

                entries.push(ResolvedPreviewMod {
                    display_name,
                    status,
                    enabled: m.enabled,
                    dto,
                    shared: None,
                    file_id,
                    file_label,
                    expected_sha256,
                    vault_record: vault_rec,
                });
            }
            ModRef::GameBanana { .. } | ModRef::Raw(_) => {
                entries.push(ResolvedPreviewMod {
                    display_name: hint_name.unwrap_or_else(|| m.source.clone()),
                    status: ResolveStatus::Unresolvable,
                    enabled: m.enabled,
                    dto: None,
                    shared: None,
                    file_id: None,
                    file_label,
                    expected_sha256: None,
                    vault_record: None,
                });
            }
        }
    }

    SharePreview {
        schema_version: format!("mp1 v{}", doc.schema_version),
        entries,
        gameinfo: shiv_ext.gameinfo,
        crosshair: grim_ext.crosshair,
        autoexec_commands: grim_ext.autoexec_commands,
    }
}

fn preview_from_legacy_mp1(
    prof: &Mp1Profile,
    label: &str,
    catalog: &[ModDto],
    vault: &VaultIndex,
) -> SharePreview {
    let mut entries = Vec::with_capacity(prof.mods.len());
    for m in &prof.mods {
        let dto = find_catalog_dto(catalog, &m.remote_id, Some(m.is_audio)).cloned();
        let file_id = m.file_id.filter(|&fid| fid > 0);
        let vault_rec = find_vault_record(vault, None, file_id, dto.as_ref(), &m.remote_id);
        let hint_name = m
            .name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let (status, display_name) = if let Some(ref rec) = vault_rec {
            (
                ResolveStatus::AlreadyInVault,
                dto.as_ref()
                    .map(|d| d.name.clone())
                    .or(hint_name)
                    .unwrap_or_else(|| rec.name.clone()),
            )
        } else if let Some(ref d) = dto {
            let st = if m.file_id.is_some_and(|fid| fid > 0) {
                ResolveStatus::Exact
            } else {
                ResolveStatus::Upgraded
            };
            (st, d.name.clone())
        } else {
            (
                ResolveStatus::Unresolvable,
                hint_name.unwrap_or_else(|| format!("GameBanana #{}", m.remote_id)),
            )
        };
        entries.push(ResolvedPreviewMod {
            display_name,
            status,
            enabled: m.enabled,
            dto,
            shared: None,
            file_id: m.file_id.filter(|&fid| fid > 0),
            file_label: None,
            expected_sha256: None,
            vault_record: vault_rec,
        });
    }

    SharePreview {
        schema_version: label.to_owned(),
        entries,
        gameinfo: None,
        crosshair: None,
        autoexec_commands: Vec::new(),
    }
}

fn preview_from_shared_mods(
    mods: &[SharedProfileMod],
    load_order: &[String],
    schema_version: String,
    catalog: &[ModDto],
    vault: &VaultIndex,
) -> SharePreview {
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

    let mut entries = Vec::with_capacity(ordered_refs.len());
    for shared in ordered_refs {
        let want_audio = shared
            .submission_type
            .as_deref()
            .map(|t| t.eq_ignore_ascii_case("sound"));
        let dto = find_catalog_dto(catalog, &shared.remote_id, want_audio).cloned();
        let has_pinned_dl = shared.selected_download.is_some()
            || shared
                .selected_downloads
                .as_ref()
                .is_some_and(|l| !l.is_empty());
        let vault_rec = if has_pinned_dl {
            None
        } else {
            find_vault_record(vault, None, None, dto.as_ref(), &shared.remote_id)
        };

        let (status, display_name) = if let Some(ref rec) = vault_rec {
            (
                ResolveStatus::AlreadyInVault,
                dto.as_ref()
                    .map_or_else(|| rec.name.clone(), |d| d.name.clone()),
            )
        } else if let Some(ref d) = dto {
            let st = if has_pinned_dl {
                ResolveStatus::Exact
            } else {
                ResolveStatus::Upgraded
            };
            (st, d.name.clone())
        } else {
            (
                ResolveStatus::Unresolvable,
                format!("GameBanana #{}", shared.remote_id),
            )
        };
        entries.push(ResolvedPreviewMod {
            display_name,
            status,
            enabled: true,
            dto,
            shared: Some(shared.clone()),
            file_id: None,
            file_label: None,
            expected_sha256: None,
            vault_record: vault_rec,
        });
    }

    SharePreview {
        schema_version,
        entries,
        gameinfo: None,
        crosshair: None,
        autoexec_commands: Vec::new(),
    }
}

/// Worker body: resolves an `mp1:` code, raw `.modprofile.json` text, GameBanana collection URL,
/// or DMM Share ID into a unified [`SharePreview`].
pub(crate) fn resolve_share_input(
    paths: &GamePaths,
    api_url: &str,
    input: &str,
    catalog: &[ModDto],
) -> Result<ResolvedShareInput, String> {
    let trimmed = input.trim();
    let vault = index_vault_records(paths);

    if trimmed
        .get(..4)
        .is_some_and(|p| p.eq_ignore_ascii_case("mp1:"))
    {
        match modprofile::decode_share_code(trimmed) {
            Ok(doc) => {
                return Ok(ResolvedShareInput {
                    name: Some(doc.profile.name.clone()),
                    description: doc.profile.description.clone(),
                    preview: preview_from_modprofile_doc(&doc, catalog, &vault),
                });
            }
            Err(
                err @ (ModProfileError::InvalidPrefix
                | ModProfileError::TooLarge
                | ModProfileError::BadBase64
                | ModProfileError::UnsupportedFormat(_)
                | ModProfileError::UnsupportedVersion(_)
                | ModProfileError::WrongGame(_)
                | ModProfileError::InvalidModRef(_)),
            ) => return Err(err.to_string()),
            Err(
                ModProfileError::Compress(_)
                | ModProfileError::Decompress(_)
                | ModProfileError::BadJson(_)
                | ModProfileError::Io { .. },
            ) => {}
        }
        let prof = migrate::decode_mp1_code(trimmed).map_err(|e| e.to_string())?;
        return Ok(ResolvedShareInput {
            name: prof.name.clone(),
            description: None,
            preview: preview_from_legacy_mp1(&prof, "mp1 (legacy)", catalog, &vault),
        });
    }

    if trimmed.starts_with('{') {
        let doc = modprofile::parse_json(trimmed.as_bytes()).map_err(|e| e.to_string())?;
        return Ok(ResolvedShareInput {
            name: Some(doc.profile.name.clone()),
            description: doc.profile.description.clone(),
            preview: preview_from_modprofile_doc(&doc, catalog, &vault),
        });
    }

    if let Ok(Some(LinkTarget::GameBananaCollection { id })) = link_target::classify(trimmed) {
        let col = GameBananaClient::default()
            .collection(&id)
            .map_err(|e| e.to_string())?;
        let mut seen = BTreeSet::new();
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
        let preview = preview_from_shared_mods(
            &shared_mods,
            &[],
            format!("GameBanana #{}", col.id),
            catalog,
            &vault,
        );
        return Ok(ResolvedShareInput {
            name: Some(col.name),
            description: None,
            preview,
        });
    }

    let shared = Client::new(api_url)
        .get_profile(trimmed)
        .map_err(|e| e.to_string())?;
    let preview = preview_from_shared_mods(
        &shared.payload.mods,
        &shared.payload.load_order,
        shared.version,
        catalog,
        &vault,
    );
    Ok(ResolvedShareInput {
        name: None,
        description: None,
        preview,
    })
}

/// Worker body: reads and resolves a `.modprofile.json` or `.modprofile` file from disk.
pub(crate) fn resolve_modprofile_file(
    paths: &GamePaths,
    file_path: &Path,
    catalog: &[ModDto],
) -> Result<ResolvedShareInput, String> {
    let vault = index_vault_records(paths);
    match migrate::read_modprofile_document(file_path) {
        Ok(doc) => {
            return Ok(ResolvedShareInput {
                name: Some(doc.profile.name.clone()),
                description: doc.profile.description.clone(),
                preview: preview_from_modprofile_doc(&doc, catalog, &vault),
            });
        }
        Err(migrate::MigrateError::BadJson(_)) => {}
        Err(err) => return Err(err.to_string()),
    }
    let prof = migrate::read_modprofile_file(file_path).map_err(|e| e.to_string())?;
    Ok(ResolvedShareInput {
        name: prof.name.clone(),
        description: None,
        preview: preview_from_legacy_mp1(&prof, "modprofile (legacy)", catalog, &vault),
    })
}

fn share_allowed_origins(url: &str) -> Vec<String> {
    const KNOWN: &[&str] = &[
        "https://gamebanana.com",
        "https://files.gamebanana.com",
        "https://cdn.gamebanana.com",
        "https://deadlockmods.app",
        "https://api.deadlockmods.app",
        "https://cdn.deadlockmods.app",
        "https://files.deadlockmods.app",
    ];
    let mut origins: Vec<String> = KNOWN.iter().map(|s| (*s).to_owned()).collect();
    if let Some(origin) = shiv_api::origin_of(url)
        && !origins.iter().any(|o| o.eq_ignore_ascii_case(&origin))
    {
        origins.push(origin);
    }
    origins
}

fn safe_stage_filename(raw: &str, fallback_idx: usize) -> String {
    let trimmed = raw.trim();
    if !trimmed.is_empty() && shiv_api::is_safe_basename(trimmed) {
        return trimmed.to_owned();
    }
    format!("shared-mod-{fallback_idx}.zip")
}

fn pick_download_file(
    downloads: Vec<DownloadFile>,
    file_id: Option<u64>,
    file_label: Option<&str>,
) -> Option<DownloadFile> {
    let safe: Vec<DownloadFile> = downloads
        .into_iter()
        .filter(|f| shiv_api::is_trusted_share_download_url(&f.url))
        .collect();
    if let Some(fid) = file_id {
        let needle = format!("/{fid}");
        if let Some(found) = safe
            .iter()
            .find(|f| f.url.ends_with(&needle) || f.url.contains(&format!("{needle}?")))
        {
            return Some(found.clone());
        }
    }
    if let Some(label) = file_label
        && let Some(found) = safe.iter().find(|f| f.name.trim() == label.trim())
    {
        return Some(found.clone());
    }
    safe.into_iter().next()
}

/// Worker body: downloads and stages a single resolved mod into `staged`.
fn install_resolved_mod_blocking(
    client: &Client,
    item: &ResolvedPreviewMod,
    index: usize,
    staged: &Path,
    paths: &GamePaths,
    cancel: &AtomicBool,
) -> Result<String, String> {
    let dto = item
        .dto
        .as_ref()
        .ok_or_else(|| "Missing catalog entry".to_owned())?;
    let (url, file_name) = if let Some(dl) = item
        .shared
        .as_ref()
        .and_then(|sh| {
            sh.selected_downloads
                .as_ref()
                .and_then(|list| list.first())
                .or(sh.selected_download.as_ref())
        })
        .filter(|dl| shiv_api::is_trusted_share_download_url(&dl.url))
    {
        (dl.url.clone(), safe_stage_filename(&dl.file, index))
    } else {
        let downloads = match client.downloads(&dto.remote_id) {
            Ok(list) if !list.is_empty() => list,
            _ => GameBananaClient::default()
                .download_files(&dto.remote_id, dto.is_audio)
                .map_err(|e| e.to_string())?,
        };
        let picked = pick_download_file(downloads, item.file_id, item.file_label.as_deref())
            .ok_or_else(|| "No download URL returned".to_owned())?;
        (picked.url, safe_stage_filename(&picked.name, index))
    };

    if !shiv_api::is_trusted_share_download_url(&url) {
        return Err("Refused untrusted download URL".to_owned());
    }
    let allowed_origins = share_allowed_origins(&url);

    let tmp = tempfile::tempdir().map_err(|e| e.to_string())?;
    let archive_path = tmp.path().join(file_name);
    client
        .fetch_cancellable(
            &url,
            &archive_path,
            cancel,
            |_, _| {},
            Some(&allowed_origins),
        )
        .map_err(|e| e.to_string())?;

    let staged_paths = GamePaths {
        addons: staged.to_path_buf(),
        ..paths.clone()
    };
    let meta = ModMeta {
        mod_id: dto.id.clone(),
        name: dto.name.clone(),
        version: dto.version().map(str::to_owned),
        version_label: None,
        thumbnail_url: dto.effective_thumbnail_url().map(str::to_owned),
        nsfw: dto.is_nsfw,
        hero: dto.hero.clone(),
        category: dto.category.clone(),
    };
    let guard = InstallGuard::acquire(staged).map_err(|e| e.to_string())?;
    let sc = install_with_cancel(
        &archive_path,
        meta,
        &staged_paths,
        || game::running_at(&paths.root),
        cancel,
        guard.permit(),
    )
    .map_err(|e| e.to_string())?;
    Ok(sc.mod_id)
}

/// Worker body: applies opted-in `crosshair` and `autoexecCommands` extensions.
fn apply_imported_extensions(
    paths: &GamePaths,
    preview: &SharePreview,
    apply: ImportApplyOptions,
    warnings: &mut Vec<String>,
) {
    if apply.crosshair
        && let Some(grim_xhair) = preview.crosshair
    {
        let cfg = grim_xhair.to_crosshair_config();
        let res = crosshair::locate_steam()
            .and_then(|steam| crosshair::user_dir(&steam))
            .and_then(|user_dir| crosshair::apply(paths, &user_dir, &cfg));
        if let Err(err) = res {
            warnings.push(format!("Crosshair: {err}"));
        }
    }

    if apply.autoexec && !preview.autoexec_commands.is_empty() {
        match autoexec::read(paths) {
            Ok((data, _)) => {
                let mut merged = data.commands;
                for cmd in &preview.autoexec_commands {
                    if !merged.iter().any(|c| c == cmd) {
                        merged.push(cmd.clone());
                    }
                }
                if let Err(err) = autoexec::save_commands(paths, &merged) {
                    warnings.push(format!("autoexec.cfg: {err}"));
                }
            }
            Err(err) => warnings.push(format!("autoexec.cfg: {err}")),
        }
    }
}

struct StagedImportPlan {
    entries: Vec<profiles::ImportedProfileEntry>,
    downloaded: usize,
    vault_candidates: usize,
    download_failed: usize,
}

/// Worker body: downloads and stages entries while keeping Vault entries in source order.
fn stage_import_entries(
    paths: &GamePaths,
    client: &Client,
    preview: &SharePreview,
    staged: &Path,
    cancel: &AtomicBool,
    mut on_progress: impl FnMut(usize, usize, String),
) -> Result<StagedImportPlan, String> {
    let total_dl = preview.download_count();
    let mut entries = Vec::with_capacity(preview.entries.len());
    let mut downloaded = 0usize;
    let mut vault_candidates = 0usize;
    let mut download_failed = 0usize;
    let mut dl_idx = 0usize;

    for item in &preview.entries {
        match item.status {
            ResolveStatus::AlreadyInVault => {
                if let Some(ref rec) = item.vault_record {
                    vault_candidates += 1;
                    entries.push(profiles::ImportedProfileEntry::Vault {
                        record: rec.clone(),
                        enabled: item.enabled,
                    });
                }
            }
            ResolveStatus::Exact | ResolveStatus::Upgraded => {
                if cancel.load(Ordering::Relaxed) {
                    return Err(i18n::profiles_share_cancelled().into());
                }
                dl_idx += 1;
                on_progress(dl_idx, total_dl, item.display_name.clone());
                match install_resolved_mod_blocking(client, item, dl_idx - 1, staged, paths, cancel)
                {
                    Ok(mod_id) => {
                        downloaded += 1;
                        entries.push(profiles::ImportedProfileEntry::Staged {
                            mod_id,
                            display_name: item.display_name.clone(),
                            enabled: item.enabled,
                            expected_sha256: item.expected_sha256.clone(),
                        });
                    }
                    Err(_) if cancel.load(Ordering::Relaxed) => {
                        return Err(i18n::profiles_share_cancelled().into());
                    }
                    Err(err) => {
                        download_failed += 1;
                        shiv_app::log::line(format!(
                            "Skipped shared mod {}: {err}",
                            item.display_name
                        ));
                    }
                }
            }
            ResolveStatus::Unresolvable => {}
        }
    }

    Ok(StagedImportPlan {
        entries,
        downloaded,
        vault_candidates,
        download_failed,
    })
}

/// Worker body: executes a full share/modprofile import with Vault reuse, SHA-256 verification,
/// and strictly opt-in `gameinfo`, `crosshair`, and `autoexecCommands` application.
#[allow(
    clippy::too_many_arguments,
    reason = "worker orchestration threads paths, preview, user opt-ins, cancel flag, and progress callback"
)]
pub(crate) fn execute_share_import(
    paths: &GamePaths,
    api_url: &str,
    preview: &SharePreview,
    name: &str,
    desc: &str,
    apply: ImportApplyOptions,
    cancel: &AtomicBool,
    on_progress: impl FnMut(usize, usize, String),
) -> Result<ShareImportOutcome, String> {
    if game::running_at(&paths.root) {
        return Err(i18n::profiles_game_running_locked().into());
    }
    let clean = profiles::check_new_name(paths, name).map_err(|e| e.to_string())?;
    let staged = profiles::staging_dir(paths).map_err(|e| e.to_string())?;
    let client = Client::new(api_url);

    let unresolvable_count = preview.unresolvable_count();
    let plan = match stage_import_entries(paths, &client, preview, &staged, cancel, on_progress) {
        Ok(plan) => plan,
        Err(err) => {
            let _ = profiles::discard_staged(paths, &staged);
            return Err(err);
        }
    };

    if plan.downloaded == 0
        && plan.vault_candidates == 0
        && !preview.has_opted_in_extensions(apply.gameinfo, apply.crosshair, apply.autoexec)
    {
        let _ = profiles::discard_staged(paths, &staged);
        return Err(i18n::profiles_import_err_none_installed().into());
    }

    let desc_opt = (!desc.trim().is_empty()).then_some(desc.trim());
    let opt_gameinfo = apply.gameinfo.then(|| preview.gameinfo.clone()).flatten();
    let (created, mut warnings) = profiles::commit_imported_profile(
        paths,
        &staged,
        &clean,
        desc_opt,
        &plan.entries,
        opt_gameinfo,
    )
    .map_err(|e| {
        let _ = profiles::discard_staged(paths, &staged);
        e.to_string()
    })?;
    for w in &warnings {
        shiv_app::log::line(format!("Import warning: {w}"));
    }
    let skipped_vault = warnings
        .iter()
        .filter(|w| w.ends_with("skipped (Vault blob missing)"))
        .count();
    let vault_reused = plan.vault_candidates.saturating_sub(skipped_vault);
    apply_imported_extensions(paths, preview, apply, &mut warnings);

    Ok(ShareImportOutcome {
        profile_name: created.name,
        downloaded: plan.downloaded,
        vault_reused,
        skipped: unresolvable_count + plan.download_failed + skipped_vault,
        warnings,
    })
}

fn apply_resolved_to_modal(
    p: &mut super::ProfilesState,
    req_gen: u64,
    res: Result<Option<ResolvedShareInput>, String>,
    fallback_name: Option<String>,
    write_tab_share: bool,
) {
    let suggest_fallback = fallback_name.map(|f| p.next_copy_name(&f));
    let resolved = res.as_ref().ok().and_then(|o| o.as_ref());
    let suggest_custom = resolved
        .and_then(|r| r.name.as_deref())
        .map(|n| p.next_copy_name(n));
    let suggested_desc = resolved.and_then(|r| r.description.clone());
    let Some(modal) = p.import_modal_mut() else {
        return;
    };
    if modal.request_gen != req_gen {
        return;
    }
    let empty_name = modal.name_input.text.trim().is_empty();
    let empty_desc = modal.desc_input.text.trim().is_empty();
    modal.busy = false;
    modal.apply.autoexec = false;
    match res {
        Ok(Some(resolved)) => {
            if write_tab_share {
                modal.tab = ImportTab::ShareCode;
            }
            if empty_name && let Some(suggested) = suggest_custom.or(suggest_fallback) {
                modal.name_input = rune::TextEdit::new(&suggested);
            }
            if empty_desc && let Some(d) = suggested_desc {
                modal.desc_input = rune::TextEdit::new(&d);
            }
            modal.apply.gameinfo = resolved.preview.gameinfo.is_some();
            modal.share_preview = Some(resolved.preview);
        }
        Ok(None) => {}
        Err(err) => modal.error = Some(err),
    }
}

pub(crate) fn fetch_share_code<S: 'static>(s: &mut S, hooks: Hooks<S>) {
    let write = hooks.write;
    let Some(handle) = (hooks.handle_of)(s) else {
        return;
    };
    let api_url = (hooks.api_url)(s);
    let catalog = (hooks.catalog_snapshot)(s);
    let st = write(s);
    if st.import_modal().is_none_or(|m| m.busy) {
        return;
    }
    let req_gen = st.bump_modal_gen();
    let Some(modal) = st.import_modal_mut() else {
        return;
    };
    let code = modal.share_code_input.text.trim().to_owned();
    if code.is_empty() {
        modal.error = Some(i18n::profiles_share_code_placeholder().into());
        return;
    }
    modal.request_gen = req_gen;
    modal.busy = true;
    modal.error = None;
    modal.share_preview = None;
    modal.apply.autoexec = false;

    let code_for_ui = code.clone();
    spawn_worker(
        "shiv-rune-fetch-share",
        move || -> Result<Option<ResolvedShareInput>, String> {
            let paths = locate_game().map_err(|e| e.to_string())?;
            resolve_share_input(&paths, &api_url, &code, &catalog).map(Some)
        },
        move |res| {
            handle.update(move |app, _| {
                let fallback_label = if code_for_ui.len() > 24 {
                    "Imported Profile".to_owned()
                } else {
                    format!("Shared {code_for_ui}")
                };
                apply_resolved_to_modal(
                    write(app),
                    req_gen,
                    res.and_then(|inner| inner),
                    Some(fallback_label),
                    false,
                );
            });
        },
    );
}

pub(crate) fn pick_modprofile_file<S: 'static>(s: &mut S, hooks: Hooks<S>) {
    let write = hooks.write;
    let Some(handle) = (hooks.handle_of)(s) else {
        return;
    };
    let catalog = (hooks.catalog_snapshot)(s);
    let st = write(s);
    if st.import_modal().is_none_or(|m| m.busy) {
        return;
    }
    let req_gen = st.bump_modal_gen();
    let Some(modal) = st.import_modal_mut() else {
        return;
    };
    modal.request_gen = req_gen;
    modal.busy = true;
    modal.error = None;

    spawn_worker(
        "shiv-rune-pick-modprofile",
        move || -> Result<Option<ResolvedShareInput>, String> {
            let Some(file_path) = rfd::FileDialog::new()
                .add_filter("Mod Profile", &["modprofile", "json"])
                .pick_file()
            else {
                return Ok(None);
            };
            let paths = locate_game().map_err(|e| e.to_string())?;
            resolve_modprofile_file(&paths, &file_path, &catalog).map(Some)
        },
        move |res| {
            handle.update(move |app, _| {
                apply_resolved_to_modal(
                    write(app),
                    req_gen,
                    res.and_then(|inner| inner),
                    None,
                    true,
                );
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
    let st = write(s);
    if st.import_modal().is_none_or(|m| m.busy) {
        return;
    }
    let req_gen = st.bump_modal_gen();
    let Some(modal) = st.import_modal_mut() else {
        return;
    };
    modal.request_gen = req_gen;
    modal.busy = true;
    modal.error = None;
    modal.apply.autoexec = false;

    spawn_worker(
        "shiv-rune-load-modprofile",
        move || -> Result<Option<ResolvedShareInput>, String> {
            let paths = locate_game().map_err(|e| e.to_string())?;
            resolve_modprofile_file(&paths, &path, &catalog).map(Some)
        },
        move |res| {
            handle.update(move |app, _| {
                apply_resolved_to_modal(
                    write(app),
                    req_gen,
                    res.and_then(|inner| inner),
                    None,
                    true,
                );
            });
        },
    );
}

pub(crate) fn run_share_import<S: 'static>(s: &mut S, hooks: Hooks<S>) {
    let write = hooks.write;
    let Some(handle) = (hooks.handle_of)(s) else {
        return;
    };
    let api_url = (hooks.api_url)(s);
    let st = write(s);
    let Some(modal_ref) = st.import_modal() else {
        return;
    };
    if modal_ref.busy {
        return;
    }
    let name = modal_ref.name_input.text.trim().to_owned();
    let desc = modal_ref.desc_input.text.trim().to_owned();
    let Some(preview) = modal_ref.share_preview.clone() else {
        return;
    };
    let apply = modal_ref.apply;
    if preview.importable_count() == 0
        && !preview.has_opted_in_extensions(apply.gameinfo, apply.crosshair, apply.autoexec)
    {
        return;
    }
    if name.is_empty() {
        if let Some(modal) = st.import_modal_mut() {
            modal.error = Some(i18n::profiles_err_name_required().into());
        }
        return;
    }
    let req_gen = st.bump_modal_gen();
    let Some(modal) = st.import_modal_mut() else {
        return;
    };
    let cancel = Arc::new(AtomicBool::new(false));
    modal.request_gen = req_gen;
    modal.cancel = Arc::clone(&cancel);
    modal.busy = true;
    modal.error = None;
    let ui_handle = handle.clone();

    spawn_worker(
        "shiv-rune-import-share",
        move || -> Result<ShareImportOutcome, String> {
            let paths = locate_game().map_err(|e| e.to_string())?;
            execute_share_import(
                &paths,
                &api_url,
                &preview,
                &name,
                &desc,
                apply,
                &cancel,
                |done, total, item_name| {
                    ui_handle.update(move |app, _| {
                        if let Some(m) = write(app).import_modal_mut()
                            && m.request_gen == req_gen
                        {
                            m.progress = Some((done, total, item_name));
                        }
                    });
                },
            )
        },
        move |res| {
            handle.update(move |app, _| {
                let p = write(app);
                if p.import_modal().is_none_or(|m| m.request_gen != req_gen) {
                    return;
                }
                match res {
                    Ok(Ok(outcome)) => {
                        p.close_modal();
                        let mut msg = i18n::profiles_import_done_vault_banner(
                            &outcome.profile_name,
                            outcome.downloaded,
                            outcome.vault_reused,
                            outcome.skipped,
                        );
                        let tone = if outcome.warnings.is_empty() {
                            Tone::Ok
                        } else {
                            let details = outcome.warnings.join("; ");
                            msg.push_str("  (");
                            msg.push_str(&i18n::profiles_import_integrity_warning(&details));
                            msg.push(')');
                            Tone::Warn
                        };
                        p.banner = Some((tone, msg));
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

fn safe_file_slug(name: &str) -> String {
    let s: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect();
    let trimmed = s
        .split('-')
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("-");
    if trimmed.is_empty() {
        "profile".to_owned()
    } else {
        trimmed
    }
}

struct ShareExportJob {
    format: ShareFormat,
    profile_id: String,
    profile_name: String,
    include: super::ShareIncludeOptions,
    selected_ids: BTreeSet<String>,
    dmm_mods: Vec<SharedProfileMod>,
    dmm_order: Vec<String>,
    api_url: String,
    catalog: Arc<Vec<ModDto>>,
}

/// Worker body: executes share code generation, `.modprofile.json` save, or DMM upload.
fn run_share_export_job(job: ShareExportJob) -> Result<Option<ShareOutcome>, String> {
    match job.format {
        ShareFormat::Mp1Code => {
            let paths = locate_game().map_err(|e| e.to_string())?;
            let (doc, _) = export_portable_profile_doc(
                &paths,
                &job.profile_id,
                &job.catalog,
                Some(&job.selected_ids),
                job.include.gameinfo,
                job.include.crosshair,
            )?;
            let code = modprofile::encode_share_code(&doc, EncodeMode::PortableShare)
                .map_err(|e| e.to_string())?;
            let char_count = code.chars().count();
            Ok(Some(ShareOutcome::Mp1Code { code, char_count }))
        }
        ShareFormat::ModProfileFile => {
            let default_name = format!("{}.modprofile.json", safe_file_slug(&job.profile_name));
            let Some(dest) = rfd::FileDialog::new()
                .set_file_name(&default_name)
                .add_filter("Mod Profile JSON", &["modprofile.json", "json"])
                .save_file()
            else {
                return Ok(None);
            };
            let paths = locate_game().map_err(|e| e.to_string())?;
            let (doc, _) = export_portable_profile_doc(
                &paths,
                &job.profile_id,
                &job.catalog,
                Some(&job.selected_ids),
                job.include.gameinfo,
                job.include.crosshair,
            )?;
            modprofile::write_file(&dest, &doc).map_err(|e| e.to_string())?;
            Ok(Some(ShareOutcome::ModProfileSaved { path: dest }))
        }
        ShareFormat::DmmHosted => {
            let id = Client::new(&job.api_url)
                .share_profile(&job.profile_name, job.dmm_mods, job.dmm_order)
                .map_err(|e| e.to_string())?;
            Ok(Some(ShareOutcome::DmmCode { code: id }))
        }
    }
}

pub(crate) fn generate_share_output<S: 'static>(s: &mut S, hooks: Hooks<S>) {
    let write = hooks.write;
    let Some(handle) = (hooks.handle_of)(s) else {
        return;
    };
    let api_url = (hooks.api_url)(s);
    let catalog = (hooks.catalog_snapshot)(s);
    let st = write(s);
    let Some(modal_ref) = st.share_modal() else {
        return;
    };
    if modal_ref.busy {
        return;
    }
    let format = modal_ref.format;
    let profile_id = modal_ref.profile_id.clone();
    let profile_name = modal_ref.profile_name.clone();
    let include = modal_ref.include;
    let selected_ids = modal_ref.selected_mod_ids();
    let (dmm_mods, dmm_order) = modal_ref.selected_payload();

    match format {
        ShareFormat::Mp1Code | ShareFormat::ModProfileFile => {
            if selected_ids.is_empty() && !include.gameinfo && !include.crosshair {
                return;
            }
        }
        ShareFormat::DmmHosted => {
            if dmm_mods.is_empty() {
                return;
            }
        }
    }

    let req_gen = st.bump_modal_gen();
    let Some(modal) = st.share_modal_mut() else {
        return;
    };
    modal.request_gen = req_gen;
    modal.busy = true;
    modal.error = None;
    modal.copied = false;

    let job = ShareExportJob {
        format,
        profile_id,
        profile_name,
        include,
        selected_ids,
        dmm_mods,
        dmm_order,
        api_url,
        catalog,
    };

    spawn_worker(
        "shiv-rune-share-profile",
        move || run_share_export_job(job),
        move |res| {
            handle.update(move |app, _| {
                let Some(m) = write(app).share_modal_mut() else {
                    return;
                };
                if m.request_gen != req_gen {
                    return;
                }
                m.busy = false;
                match res {
                    Ok(Ok(Some(outcome))) => m.outcome = Some(outcome),
                    Ok(Ok(None)) => {}
                    Ok(Err(err)) | Err(err) => m.error = Some(err),
                }
            });
        },
    );
}

pub(crate) fn copy_share_code<S: 'static>(s: &mut S, hooks: Hooks<S>) {
    let write = hooks.write;
    let Some((req_gen, code)) = write(s).share_modal().and_then(|m| match &m.outcome {
        Some(ShareOutcome::Mp1Code { code, .. } | ShareOutcome::DmmCode { code }) => {
            Some((m.request_gen, code.clone()))
        }
        Some(ShareOutcome::ModProfileSaved { .. }) | None => None,
    }) else {
        return;
    };
    let handle = (hooks.handle_of)(s);
    clipboard::copy_text(code, handle, move |app, res| {
        if let Some(m) = write(app).share_modal_mut()
            && m.request_gen == req_gen
        {
            match res {
                Ok(()) => m.copied = true,
                Err(err) => m.error = Some(err),
            }
        }
    });
}

pub(crate) fn preset_label(preset: GameinfoPresetKind) -> &'static str {
    match preset {
        GameinfoPresetKind::Stock | GameinfoPresetKind::Custom => i18n::profiles_gameinfo_custom(),
        GameinfoPresetKind::CompLock => i18n::complock_title(),
        GameinfoPresetKind::Pretty => i18n::perf_tier_label(Tier::Pretty),
        GameinfoPresetKind::Balanced => i18n::perf_tier_label(Tier::Balanced),
        GameinfoPresetKind::Sweaty => i18n::perf_tier_label(Tier::Sweaty),
        GameinfoPresetKind::Potato => i18n::perf_tier_label(Tier::Potato),
    }
}
