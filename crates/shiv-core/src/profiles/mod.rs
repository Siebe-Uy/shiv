//! Mod profiles: declarative `.modprofile.json` documents backed by a
//! content-addressed VPK Vault under `citadel/.shiv/blobs/`.
//!
//! `citadel/addons` (and overflow shards `addons2..=10`) are always plain
//! directories. Switching profiles captures the active directory state into
//! its `.modprofile.json` and idempotently materializes the target profile's
//! blobs via reflink/hardlink/copy.

use std::collections::{BTreeSet, HashMap};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use serde::{Deserialize, Serialize};

mod gameinfo;
pub(crate) mod materialize;
mod migrate_legacy;
mod portable;
pub(crate) mod store;
mod summary;
pub(crate) mod vault;

use crate::addons;
use crate::fs_util::{
    is_dir_link, is_plain_filename, read_regular_bytes_limited, remove_dir_all_readonly,
};
use crate::game::GamePaths;
use crate::install::{InstallGuard, InstallPermit};
use crate::interchange::{
    self, ExportReport, InterchangeCrosshair, InterchangeError, InterchangeProfile, RemoteRef,
};
use crate::modprofile::{
    LocalModRecord, LocalProfileState, ModProfileDoc, ShivExtension, ToolInfo,
};
use crate::profiles::materialize::IngestMode;
use crate::profiles::store::ProfilesStateFile;
use crate::sidecar;
use crate::timestamp::rfc3339_utc_now;

pub use gameinfo::{
    GameinfoPresetKind, ProfileGameinfo, load_profile_gameinfo, save_active_gameinfo,
};
pub use portable::{PortableOrigin, export_portable, export_portable_selected};
pub use summary::{
    ProfileDiff, ProfileModEntry, ProfileSummary, diff_summaries, inspect_profile, mod_count,
};

pub const DEFAULT_ID: &str = "default";
const MAX_NAME: usize = 40;
const MAX_DESCRIPTION: usize = 200;

#[derive(Debug, thiserror::Error)]
pub enum ProfileError {
    #[error(
        "the addons folder is a link Shiv did not create ({0}); remove it or move its target before using profiles"
    )]
    ForeignLink(PathBuf),
    #[error("the profile name {0:?} is not usable: use 1 to 40 visible characters")]
    BadName(String),
    #[error("profile description must be at most {MAX_DESCRIPTION} visible characters")]
    BadDescription,
    #[error("a profile named {0:?} already exists")]
    NameTaken(String),
    #[error("there is no such profile")]
    Unknown,
    #[error("the active profile cannot be deleted; switch to another first")]
    DeleteActive,
    #[error("mod {0:?} was not found in this profile")]
    ModNotFound(String),
    #[error(transparent)]
    Addons(Box<crate::addons::AddonsError>),
    #[error(transparent)]
    Install(Box<crate::install::InstallError>),
    #[error(transparent)]
    Perf(Box<crate::perf::PerfError>),
    #[error(transparent)]
    ModProfile(Box<crate::modprofile::ModProfileError>),
    #[error(transparent)]
    Interchange(Box<InterchangeError>),
    #[error("file error: {0}")]
    Io(#[from] io::Error),
}

impl From<crate::addons::AddonsError> for ProfileError {
    fn from(err: crate::addons::AddonsError) -> Self {
        Self::Addons(Box::new(err))
    }
}

impl From<crate::install::InstallError> for ProfileError {
    fn from(err: crate::install::InstallError) -> Self {
        Self::Install(Box::new(err))
    }
}

impl From<crate::modprofile::ModProfileError> for ProfileError {
    fn from(err: crate::modprofile::ModProfileError) -> Self {
        Self::ModProfile(Box::new(err))
    }
}

impl From<InterchangeError> for ProfileError {
    fn from(err: InterchangeError) -> Self {
        Self::Interchange(Box::new(err))
    }
}

#[cfg(target_pointer_width = "64")]
const _: () = assert!(std::mem::size_of::<ProfileError>() <= 32);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Profile {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub created_at: Option<String>,
    #[serde(default)]
    pub last_used: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Profiles {
    pub active: String,
    pub profiles: Vec<Profile>,
}

/// Declarative profiles are plain directories on every supported desktop platform.
#[must_use]
pub const fn supported() -> bool {
    true
}

/// Whether profiles have been set up (declarative `state.json` or legacy symlink).
#[must_use]
pub fn is_set_up(paths: &GamePaths) -> bool {
    store::read_state(paths).is_ok_and(|s| s.is_some()) || migrate_legacy::has_legacy_link(paths)
}

/// Path to `<id>.modprofile.json` under `citadel/.shiv/profiles/`, or `None` when `id` is unsafe.
#[must_use]
pub fn profile_manifest_path(paths: &GamePaths, id: &str) -> Option<PathBuf> {
    store::profile_file(paths, id)
}

/// Live `citadel/addons` for the active profile or `citadel/.shiv/profiles` for inactive ones;
/// `None` when `id` is not a safe profile id.
#[must_use]
pub fn folder_of(paths: &GamePaths, id: &str) -> Option<PathBuf> {
    if !store::is_safe_profile_id(id) {
        return None;
    }
    match store::read_state(paths) {
        Ok(Some(state)) if state.active == id => Some(paths.addons.clone()),
        _ => Some(store::profiles_dir(paths)),
    }
}

/// Total bytes currently held by deduplicated Vault blobs under `citadel/.shiv/blobs/`.
#[must_use]
pub fn vault_disk_bytes(paths: &GamePaths) -> u64 {
    paths.addons.parent().map_or(0, vault::disk_usage)
}

/// Validate that `name` can be used for a new profile (not blank/overlong/taken).
///
/// # Errors
///
/// [`ProfileError::BadName`] or [`ProfileError::NameTaken`], or the [`load`] errors.
pub fn check_new_name(paths: &GamePaths, name: &str) -> Result<String, ProfileError> {
    let name = clean_name(name)?;
    let profiles = load(paths)?;
    check_free(&profiles, &name, None)?;
    Ok(name)
}

pub(crate) fn slug(name: &str) -> String {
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
    let s = s
        .split('-')
        .filter(|p| !p.is_empty())
        .collect::<Vec<_>>()
        .join("-");
    if s.is_empty() { "profile".into() } else { s }
}

fn unique_id(paths: &GamePaths, name: &str) -> String {
    let base = slug(name);
    let mut id = base.clone();
    let mut n = 2usize;
    while store::profile_file(paths, &id).is_none_or(|p| p.exists()) {
        id = format!("{base}-{n}");
        n += 1;
    }
    id
}

fn clean_name(name: &str) -> Result<String, ProfileError> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > MAX_NAME || name.chars().any(char::is_control) {
        return Err(ProfileError::BadName(name.to_owned()));
    }
    Ok(name.to_owned())
}

fn clean_description(description: Option<&str>) -> Result<Option<String>, ProfileError> {
    let Some(raw) = description else {
        return Ok(None);
    };
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    if trimmed
        .chars()
        .any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
    {
        return Err(ProfileError::BadDescription);
    }
    let normalized: String = trimmed
        .chars()
        .map(|c| match c {
            '\r' | '\n' | '\t' => ' ',
            other => other,
        })
        .collect();
    if normalized.chars().count() > MAX_DESCRIPTION {
        return Err(ProfileError::BadDescription);
    }
    Ok(Some(normalized))
}

fn find<'a>(profiles: &'a Profiles, id: &str) -> Result<&'a Profile, ProfileError> {
    profiles
        .profiles
        .iter()
        .find(|p| p.id == id)
        .ok_or(ProfileError::Unknown)
}

fn check_free(profiles: &Profiles, name: &str, except: Option<&str>) -> Result<(), ProfileError> {
    let taken = profiles
        .profiles
        .iter()
        .any(|p| Some(p.id.as_str()) != except && p.name.eq_ignore_ascii_case(name));
    if taken {
        Err(ProfileError::NameTaken(name.to_owned()))
    } else {
        Ok(())
    }
}

fn stamp_last_used(paths: &GamePaths, id: &str, when: &str) -> Result<(), ProfileError> {
    let mut doc = store::read_profile_doc(paths, id)?;
    let mut ext = doc.shiv_extension().unwrap_or_default();
    let local = ext.local.get_or_insert_with(|| LocalProfileState {
        id: id.to_owned(),
        created_at: Some(when.to_owned()),
        last_used: None,
        mods: Vec::new(),
    });
    local.last_used = Some(when.to_owned());
    doc.set_shiv_extension(&ext)?;
    store::write_profile_doc(paths, id, &doc)
}

pub(crate) enum LockHold<'a> {
    Owned(InstallGuard),
    Borrowed(InstallPermit<'a>),
}

impl<'a> LockHold<'a> {
    pub(crate) fn acquire_or(
        addons: &Path,
        permit: Option<InstallPermit<'a>>,
    ) -> Result<Self, ProfileError> {
        match permit {
            Some(p) => Ok(Self::Borrowed(p)),
            None => Ok(Self::Owned(InstallGuard::acquire(addons)?)),
        }
    }

    pub(crate) fn permit(&self) -> InstallPermit<'_> {
        match self {
            Self::Owned(guard) => guard.permit(),
            Self::Borrowed(permit) => *permit,
        }
    }
}

fn initialize_fresh(
    paths: &GamePaths,
    permit: Option<InstallPermit<'_>>,
) -> Result<ProfilesStateFile, ProfileError> {
    migrate_legacy::check_no_foreign_links(paths, false)?;
    fs::create_dir_all(&paths.addons)?;
    fs::create_dir_all(store::profiles_dir(paths))?;
    let hold = LockHold::acquire_or(&paths.addons, permit)?;

    let existing_ids = store::list_profile_ids(paths);
    if existing_ids.is_empty() {
        let now = rfc3339_utc_now();
        let mut doc = ModProfileDoc::new("Default");
        doc.set_shiv_extension(&ShivExtension {
            local: Some(LocalProfileState {
                id: DEFAULT_ID.to_owned(),
                created_at: Some(now.clone()),
                last_used: Some(now),
                mods: Vec::new(),
            }),
            ..ShivExtension::default()
        })?;
        store::write_profile_doc(paths, DEFAULT_ID, &doc)?;
        materialize::capture_live_into_profile(paths, DEFAULT_ID, hold.permit())?;
        if paths.gameinfo.is_file() && !crate::vanilla::is_active(paths) {
            let _ = crate::mount::sync_shard_mounts(paths);
        }
        let state = ProfilesStateFile {
            version: 1,
            active: DEFAULT_ID.to_owned(),
            order: vec![DEFAULT_ID.to_owned()],
        };
        store::write_state(paths, &state)?;
        return Ok(state);
    }

    let mut order = existing_ids;
    if let Some(pos) = order.iter().position(|id| id == DEFAULT_ID)
        && pos > 0
    {
        let def = order.remove(pos);
        order.insert(0, def);
    }
    let active = order[0].clone();
    let state = ProfilesStateFile {
        version: 1,
        active,
        order,
    };
    store::write_state(paths, &state)?;
    Ok(state)
}

fn recover_interrupted_switch(
    paths: &GamePaths,
    mut state: ProfilesStateFile,
    permit: Option<InstallPermit<'_>>,
) -> Result<ProfilesStateFile, ProfileError> {
    let sentinel = store::switching_sentinel(paths);
    match fs::symlink_metadata(&sentinel) {
        Ok(_) => {}
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(state),
        Err(err) => return Err(err.into()),
    }

    let target = read_regular_bytes_limited(&sentinel, 4096)
        .ok()
        .and_then(|b| String::from_utf8(b).ok())
        .map(|s| s.trim().to_owned())
        .filter(|id| store::profile_file(paths, id).is_some_and(|p| p.is_file()));
    let resume_id = target.unwrap_or_else(|| state.active.clone());
    let hold = LockHold::acquire_or(&paths.addons, permit)?;
    materialize::materialize_profile(paths, &resume_id, hold.permit())?;
    let _ = stamp_last_used(paths, &resume_id, &rfc3339_utc_now());
    if state.active != resume_id {
        state.active = resume_id;
        store::write_state(paths, &state)?;
    }
    Ok(state)
}

fn profile_from_doc(id: String, doc: ModProfileDoc) -> Profile {
    let local = doc.shiv_extension().and_then(|s| s.local);
    let (created_at, last_used) = match local {
        Some(l) => (l.created_at, l.last_used),
        None => (None, None),
    };
    Profile {
        id,
        name: doc.profile.name,
        description: doc.profile.description,
        created_at,
        last_used,
    }
}

pub(crate) fn load_with_permit(
    paths: &GamePaths,
    permit: Option<InstallPermit<'_>>,
) -> Result<Profiles, ProfileError> {
    let mut state = match store::read_state(paths)? {
        Some(existing) => {
            migrate_legacy::check_no_foreign_links(paths, false)?;
            recover_interrupted_switch(paths, existing, permit)?
        }
        None if migrate_legacy::needs_migration(paths) => {
            migrate_legacy::migrate_with_permit(paths, permit)?
        }
        None => initialize_fresh(paths, permit)?,
    };

    if store::list_profile_ids(paths).is_empty() {
        state = initialize_fresh(paths, permit)?;
    }

    let disk_set: BTreeSet<String> = store::list_profile_ids(paths).into_iter().collect();
    let mut reconciled = Vec::with_capacity(disk_set.len());
    let mut seen = BTreeSet::new();
    for id in &state.order {
        if disk_set.contains(id) && seen.insert(id.clone()) {
            reconciled.push(id.clone());
        }
    }
    if disk_set.contains(DEFAULT_ID) && seen.insert(DEFAULT_ID.to_owned()) {
        reconciled.push(DEFAULT_ID.to_owned());
    }
    for id in &disk_set {
        if seen.insert(id.clone()) {
            reconciled.push(id.clone());
        }
    }

    let mut state_changed = reconciled != state.order;
    state.order = reconciled;
    if !disk_set.contains(&state.active) {
        state.active = state
            .order
            .first()
            .cloned()
            .unwrap_or_else(|| DEFAULT_ID.to_owned());
        state_changed = true;
    }
    if state_changed {
        store::write_state(paths, &state)?;
    }

    let mut profiles = Vec::with_capacity(state.order.len());
    for id in &state.order {
        let doc = store::read_profile_doc(paths, id)?;
        profiles.push(profile_from_doc(id.clone(), doc));
    }

    Ok(Profiles {
        active: state.active,
        profiles,
    })
}

pub(crate) fn acquire_and_load(
    paths: &GamePaths,
) -> Result<(InstallGuard, Profiles), ProfileError> {
    let has_state = store::read_state(paths)?.is_some();
    migrate_legacy::check_no_foreign_links(paths, !has_state)?;
    if !has_state && migrate_legacy::has_legacy_link(paths) {
        migrate_legacy::migrate(paths)?;
    }
    let guard = InstallGuard::acquire(&paths.addons)?;
    let profiles = load_with_permit(paths, Some(guard.permit()))?;
    Ok((guard, profiles))
}

/// Load all declarative profiles, migrating legacy symlink `citadel/shiv_profiles/`
/// or adopting a plain `citadel/addons` directory into `"default"` on first use.
///
/// # Errors
///
/// [`ProfileError::ForeignLink`] when `addons` (or a shard) is a link Shiv did
/// not create; [`ProfileError::ModProfile`] or [`ProfileError::Io`] on disk or
/// manifest failures.
pub fn load(paths: &GamePaths) -> Result<Profiles, ProfileError> {
    load_with_permit(paths, None)
}

/// Capture live `citadel/addons` (plus overflow shards and `gameinfo.gi`)
/// into the currently active profile's `.modprofile.json`.
///
/// # Errors
///
/// Same errors as [`load`], [`InstallGuard::acquire`], or manifest capture.
pub fn sync_active(paths: &GamePaths) -> Result<(), ProfileError> {
    let (guard, profiles) = acquire_and_load(paths)?;
    materialize::capture_live_into_profile(paths, &profiles.active, guard.permit())?;
    Ok(())
}

/// Reconcile `citadel/addons` against the currently active profile's manifest.
///
/// # Errors
///
/// Same errors as [`load`] or materialization.
pub fn materialize_active(
    paths: &GamePaths,
    permit: InstallPermit<'_>,
) -> Result<(), ProfileError> {
    let profiles = load_with_permit(paths, Some(permit))?;
    materialize::materialize_profile(paths, &profiles.active, permit)
}

/// A new, empty profile.
///
/// # Errors
///
/// [`ProfileError::BadName`], [`ProfileError::NameTaken`], or [`ProfileError::Io`].
pub fn create(paths: &GamePaths, name: &str) -> Result<Profile, ProfileError> {
    create_with_description(paths, name, None)
}

fn save_new_profile(
    paths: &GamePaths,
    id: String,
    name: String,
    description: Option<String>,
    mods: Vec<LocalModRecord>,
    gameinfo: Option<ProfileGameinfo>,
) -> Result<Profile, ProfileError> {
    let now = rfc3339_utc_now();
    let mut doc = ModProfileDoc::new(&name);
    doc.profile.description.clone_from(&description);
    doc.set_shiv_extension(&ShivExtension {
        gameinfo,
        local: Some(LocalProfileState {
            id: id.clone(),
            created_at: Some(now.clone()),
            last_used: None,
            mods,
        }),
        ..ShivExtension::default()
    })?;
    store::write_profile_doc(paths, &id, &doc)?;

    let mut state = store::read_state(paths)?.ok_or(ProfileError::Unknown)?;
    if !state.order.iter().any(|existing| existing == &id) {
        state.order.push(id.clone());
        store::write_state(paths, &state)?;
    }

    Ok(Profile {
        id,
        name,
        description,
        created_at: Some(now),
        last_used: None,
    })
}

/// A new, empty profile with an optional description.
///
/// # Errors
///
/// As [`create`], plus [`ProfileError::BadDescription`].
pub fn create_with_description(
    paths: &GamePaths,
    name: &str,
    description: Option<&str>,
) -> Result<Profile, ProfileError> {
    let name = clean_name(name)?;
    let description = clean_description(description)?;
    let (_guard, profiles) = acquire_and_load(paths)?;
    check_free(&profiles, &name, None)?;

    let id = unique_id(paths, &name);
    save_new_profile(paths, id, name, description, Vec::new(), None)
}

/// Clone profile `id` as a new profile with zero Vault blob duplication.
///
/// # Errors
///
/// [`ProfileError::Unknown`] when `id` matches no profile; otherwise as [`create`].
pub fn duplicate(paths: &GamePaths, id: &str, name: &str) -> Result<Profile, ProfileError> {
    let name = clean_name(name)?;
    let (guard, profiles) = acquire_and_load(paths)?;
    let source = find(&profiles, id)?;
    check_free(&profiles, &name, None)?;

    if profiles.active == id {
        materialize::capture_live_into_profile(paths, id, guard.permit())?;
    }

    let mut doc = store::read_profile_doc(paths, id)?;
    let new_id = unique_id(paths, &name);
    let now = rfc3339_utc_now();

    doc.profile.name.clone_from(&name);
    doc.exported_at = Some(now.clone());
    doc.exported_by = Some(ToolInfo::shiv());

    let mut ext = doc.shiv_extension().unwrap_or_default();
    let mut local = ext.local.unwrap_or_default();
    local.id.clone_from(&new_id);
    local.created_at = Some(now.clone());
    local.last_used = None;
    ext.local = Some(local);
    doc.set_shiv_extension(&ext)?;

    store::write_profile_doc(paths, &new_id, &doc)?;
    let mut state = store::read_state(paths)?.ok_or(ProfileError::Unknown)?;
    state.order.push(new_id.clone());
    store::write_state(paths, &state)?;

    Ok(Profile {
        id: new_id,
        name,
        description: source.description.clone(),
        created_at: Some(now),
        last_used: None,
    })
}

#[derive(Clone, Copy)]
enum DescriptionUpdate<'a> {
    Keep,
    Set(Option<&'a str>),
}

fn update_inner(
    paths: &GamePaths,
    id: &str,
    name: &str,
    description_override: DescriptionUpdate<'_>,
) -> Result<Profile, ProfileError> {
    let name = clean_name(name)?;
    let new_desc = match description_override {
        DescriptionUpdate::Set(raw) => Some(clean_description(raw)?),
        DescriptionUpdate::Keep => None,
    };
    let (_guard, profiles) = acquire_and_load(paths)?;
    let current = find(&profiles, id)?;
    check_free(&profiles, &name, Some(id))?;

    let mut doc = store::read_profile_doc(paths, id)?;
    doc.profile.name.clone_from(&name);
    if let Some(desc) = new_desc {
        doc.profile.description = desc;
    }
    store::write_profile_doc(paths, id, &doc)?;

    Ok(Profile {
        id: id.to_owned(),
        name,
        description: doc.profile.description,
        created_at: current.created_at.clone(),
        last_used: current.last_used.clone(),
    })
}

/// Rename a profile in place.
///
/// # Errors
///
/// [`ProfileError::Unknown`], [`ProfileError::BadName`], [`ProfileError::NameTaken`],
/// or [`ProfileError::Io`].
pub fn rename(paths: &GamePaths, id: &str, name: &str) -> Result<(), ProfileError> {
    update_inner(paths, id, name, DescriptionUpdate::Keep)?;
    Ok(())
}

/// Update a profile's display name and optional description in place.
///
/// # Errors
///
/// [`ProfileError::Unknown`], [`ProfileError::BadName`],
/// [`ProfileError::BadDescription`], [`ProfileError::NameTaken`], or [`ProfileError::Io`].
pub fn update(
    paths: &GamePaths,
    id: &str,
    name: &str,
    description: Option<&str>,
) -> Result<Profile, ProfileError> {
    update_inner(paths, id, name, DescriptionUpdate::Set(description))
}

/// Delete an inactive profile's manifest and reclaim unreferenced Vault blobs.
///
/// # Errors
///
/// [`ProfileError::Unknown`], [`ProfileError::DeleteActive`], or [`ProfileError::Io`].
pub fn delete(paths: &GamePaths, id: &str) -> Result<(), ProfileError> {
    let (_guard, profiles) = acquire_and_load(paths)?;
    find(&profiles, id)?;
    if profiles.active == id {
        return Err(ProfileError::DeleteActive);
    }

    let manifest_path = store::profile_file(paths, id).ok_or(ProfileError::Unknown)?;
    match crate::fs_util::remove_file_readonly(&manifest_path) {
        Ok(()) => {}
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Err(ProfileError::Unknown),
        Err(err) => return Err(err.into()),
    }

    let mut state = store::read_state(paths)?.ok_or(ProfileError::Unknown)?;
    state.order.retain(|item| item != id);
    store::write_state(paths, &state)?;

    if let Ok(referenced) = store::collect_all_referenced_blobs(paths)
        && let Some(citadel) = paths.addons.parent()
    {
        vault::gc(citadel, &referenced)?;
    }
    Ok(())
}

/// Make `id` the active profile. The game must not be running.
///
/// # Errors
///
/// [`ProfileError::Unknown`], [`ProfileError::Install`], [`ProfileError::Perf`],
/// or [`ProfileError::Io`].
pub fn switch(paths: &GamePaths, id: &str) -> Result<(), ProfileError> {
    let (guard, profiles) = acquire_and_load(paths)?;
    find(&profiles, id)?;
    if profiles.active == id {
        return Ok(());
    }
    switch_loaded_with_permit(paths, &profiles, id, guard.permit())
}

/// Switch active profile using a caller-held [`InstallPermit`].
///
/// # Errors
///
/// Same errors as [`switch`].
pub fn switch_with_permit(
    paths: &GamePaths,
    id: &str,
    permit: InstallPermit<'_>,
) -> Result<(), ProfileError> {
    let profiles = load_with_permit(paths, Some(permit))?;
    find(&profiles, id)?;
    if profiles.active == id {
        return Ok(());
    }
    switch_loaded_with_permit(paths, &profiles, id, permit)
}

fn switch_loaded_with_permit(
    paths: &GamePaths,
    profiles: &Profiles,
    target_id: &str,
    permit: InstallPermit<'_>,
) -> Result<(), ProfileError> {
    materialize::capture_live_into_profile(paths, &profiles.active, permit)?;

    if let Err(err) = materialize::materialize_profile(paths, target_id, permit) {
        if store::switching_sentinel(paths).exists() {
            let _ = materialize::materialize_profile(paths, &profiles.active, permit);
        }
        return Err(err);
    }

    let _ = stamp_last_used(paths, target_id, &rfc3339_utc_now());
    let mut state = store::read_state(paths)?.ok_or(ProfileError::Unknown)?;
    target_id.clone_into(&mut state.active);
    store::write_state(paths, &state)?;
    Ok(())
}

fn live_mod_id(installed: &sidecar::InstalledMod) -> Option<String> {
    if let Some(sc) = &installed.sidecar {
        return Some(sc.mod_id.clone());
    }
    let first = installed.vpks.first()?;
    let name = first.file.file_name()?.to_str()?;
    let stem = name.strip_suffix(".disabled").unwrap_or(name);
    Some(format!("file:{stem}"))
}

/// Enable or disable `mod_id` inside profile `profile_id` (live toggle if active,
/// manifest update if inactive).
///
/// # Errors
///
/// [`ProfileError::Unknown`], [`ProfileError::ModNotFound`], [`ProfileError::Addons`],
/// or [`ProfileError::Io`].
pub fn set_mod_enabled(
    paths: &GamePaths,
    profile_id: &str,
    mod_id: &str,
    enabled: bool,
) -> Result<(), ProfileError> {
    let (_guard, profiles) = acquire_and_load(paths)?;
    find(&profiles, profile_id)?;

    if profiles.active == profile_id {
        let mut found = false;
        for (_shard, dir) in addons::existing_shards(&paths.addons) {
            for m in sidecar::group(&dir) {
                if live_mod_id(&m).as_deref() == Some(mod_id) {
                    for vpk in &m.vpks {
                        addons::set_enabled(vpk, enabled)?;
                    }
                    found = true;
                }
            }
        }
        if !found {
            return Err(ProfileError::ModNotFound(mod_id.to_owned()));
        }
        if let Ok(mut doc) = store::read_profile_doc(paths, profile_id) {
            let mut ext = doc.shiv_extension().unwrap_or_default();
            if let Some(local) = &mut ext.local
                && let Some(rec) = local.mods.iter_mut().find(|r| r.mod_id == mod_id)
            {
                rec.enabled = enabled;
                if doc.set_shiv_extension(&ext).is_ok() {
                    let _ = store::write_profile_doc(paths, profile_id, &doc);
                }
            }
        }
        return Ok(());
    }

    let mut doc = store::read_profile_doc(paths, profile_id)?;
    let mut ext = doc.shiv_extension().unwrap_or_default();
    let Some(local) = &mut ext.local else {
        return Err(ProfileError::ModNotFound(mod_id.to_owned()));
    };
    let Some(rec) = local.mods.iter_mut().find(|r| r.mod_id == mod_id) else {
        return Err(ProfileError::ModNotFound(mod_id.to_owned()));
    };
    rec.enabled = enabled;
    doc.set_shiv_extension(&ext)?;
    store::write_profile_doc(paths, profile_id, &doc)
}

/// Create a hidden temporary staging folder under `citadel/.shiv/profiles/`
/// for transactional profile imports.
///
/// # Errors
///
/// [`ProfileError::Io`] when creating the staging folder fails.
pub fn staging_dir(paths: &GamePaths) -> Result<PathBuf, ProfileError> {
    static STAGING_SEQ: AtomicU64 = AtomicU64::new(0);
    let parent = store::profiles_dir(paths);
    fs::create_dir_all(&parent)?;
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let pid = std::process::id();
    for _ in 0..256 {
        let seq = STAGING_SEQ.fetch_add(1, Ordering::Relaxed);
        let candidate = parent.join(format!(".import-{secs}-{pid}-{seq}"));
        match fs::create_dir(&candidate) {
            Ok(()) => return Ok(candidate),
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {}
            Err(err) => return Err(err.into()),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "could not allocate unique staging directory",
    )
    .into())
}

fn is_valid_staged_dir(paths: &GamePaths, staged: &Path) -> bool {
    let parent = store::profiles_dir(paths);
    let valid_name = staged
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.starts_with(".import-") && is_plain_filename(n));
    staged.parent() == Some(parent.as_path())
        && valid_name
        && fs::symlink_metadata(staged).is_ok_and(|m| m.is_dir() && !is_dir_link(&m))
}

/// Remove a staged `.import-*` folder created by [`staging_dir`], clearing any
/// read-only file attributes.
///
/// # Errors
///
/// Returns [`io::ErrorKind::InvalidInput`] if `staged` is not a direct `.import-*`
/// directory under `citadel/.shiv/profiles/`, or an I/O error on failure.
pub fn discard_staged(paths: &GamePaths, staged: &Path) -> io::Result<()> {
    if !is_valid_staged_dir(paths, staged) {
        if fs::symlink_metadata(staged).is_err() {
            return Ok(());
        }
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "refusing to discard non-staging directory",
        ));
    }
    remove_dir_all_readonly(staged)
}

/// Promote a staged `.import-*` folder into a declarative Vault-backed profile
/// without deleting `staged` on validation errors.
///
/// # Errors
///
/// [`ProfileError::BadName`], [`ProfileError::NameTaken`], [`ProfileError::Unknown`],
/// or [`ProfileError::Io`].
pub fn commit_staged(
    paths: &GamePaths,
    staged: &Path,
    name: &str,
) -> Result<Profile, ProfileError> {
    commit_staged_with_description(paths, staged, name, None)
}

/// Like [`commit_staged`], attaching an optional validated description.
///
/// # Errors
///
/// As [`commit_staged`], plus [`ProfileError::BadDescription`].
pub fn commit_staged_with_description(
    paths: &GamePaths,
    staged: &Path,
    name: &str,
    description: Option<&str>,
) -> Result<Profile, ProfileError> {
    let name = clean_name(name)?;
    let description = clean_description(description)?;
    let (_guard, profiles) = acquire_and_load(paths)?;
    check_free(&profiles, &name, None)?;

    if !is_valid_staged_dir(paths, staged) {
        return Err(ProfileError::Unknown);
    }

    let citadel = materialize::citadel_dir(paths)?;
    let id = unique_id(paths, &name);
    let shards = addons::existing_shards(staged);
    let mods = materialize::ingest_shards_into_records(citadel, &shards, IngestMode::Move)?;
    let profile = save_new_profile(paths, id, name, description, mods, None)?;
    remove_dir_all_readonly(staged)?;
    Ok(profile)
}

/// One ordered entry passed to [`commit_imported_profile`].
#[derive(Debug, Clone)]
pub enum ImportedProfileEntry {
    /// Mod downloaded and installed into the temporary `staged` directory.
    Staged {
        mod_id: String,
        display_name: String,
        enabled: bool,
        expected_sha256: Option<String>,
    },
    /// Mod reused from the local Vault without re-downloading.
    Vault {
        record: LocalModRecord,
        enabled: bool,
    },
}

fn short_digest(raw: &str) -> String {
    raw.chars().take(12).collect()
}

fn verify_vault_record_blobs(citadel: &Path, rec: &LocalModRecord) -> bool {
    !rec.blobs.is_empty()
        && rec.blobs.iter().all(|b| {
            vault::blob_path(citadel, &b.dir_blob).is_some_and(|p| p.is_file())
                && b.chunk_blobs
                    .iter()
                    .all(|c| vault::blob_path(citadel, c).is_some_and(|p| p.is_file()))
        })
}

/// Atomically commit an imported share/`.modprofile.json` profile under [`InstallGuard`].
///
/// Ingests downloaded mods from `staged`, re-verifies every reused Vault blob
/// still exists on disk, preserves the source `entries` order (`priority`),
/// verifies any expected SHA-256 digests, attaches optional `gameinfo`, writes
/// `<id>.modprofile.json` and `state.json`, and removes `staged`.
///
/// # Errors
///
/// [`ProfileError::BadName`], [`ProfileError::NameTaken`], [`ProfileError::Unknown`],
/// [`ProfileError::Install`], [`ProfileError::ModProfile`], or [`ProfileError::Io`].
pub fn commit_imported_profile(
    paths: &GamePaths,
    staged: &Path,
    name: &str,
    description: Option<&str>,
    entries: &[ImportedProfileEntry],
    gameinfo: Option<ProfileGameinfo>,
) -> Result<(Profile, Vec<String>), ProfileError> {
    let name = clean_name(name)?;
    let description = clean_description(description)?;
    let (_guard, profiles) = acquire_and_load(paths)?;
    check_free(&profiles, &name, None)?;
    if !is_valid_staged_dir(paths, staged) {
        return Err(ProfileError::Unknown);
    }

    let citadel = materialize::citadel_dir(paths)?;
    let id = unique_id(paths, &name);
    let shards = addons::existing_shards(staged);
    let staged_records =
        materialize::ingest_shards_into_records(citadel, &shards, IngestMode::Move)?;

    let mut staged_by_id: HashMap<String, LocalModRecord> = staged_records
        .into_iter()
        .map(|rec| (rec.mod_id.clone(), rec))
        .collect();
    let mut final_mods = Vec::with_capacity(entries.len());
    let mut seen_ids = BTreeSet::new();
    let mut warnings = Vec::new();

    for entry in entries {
        match entry {
            ImportedProfileEntry::Staged {
                mod_id,
                display_name,
                enabled,
                expected_sha256,
            } => {
                if let Some(mut rec) = staged_by_id.remove(mod_id)
                    && seen_ids.insert(rec.mod_id.clone())
                {
                    rec.enabled = *enabled;
                    if let Some(expected) = expected_sha256.as_deref() {
                        let actual = rec.blobs.first().map_or("", |b| b.dir_blob.as_str());
                        if !actual.eq_ignore_ascii_case(expected) {
                            warnings.push(format!(
                                "{display_name} (expected {}, got {})",
                                short_digest(expected),
                                short_digest(actual),
                            ));
                        }
                    }
                    final_mods.push(rec);
                }
            }
            ImportedProfileEntry::Vault { record, enabled } => {
                if !verify_vault_record_blobs(citadel, record) {
                    warnings.push(format!("{}: skipped (Vault blob missing)", record.name));
                    continue;
                }
                if seen_ids.insert(record.mod_id.clone()) {
                    let mut rec = record.clone();
                    rec.enabled = *enabled;
                    for b in &mut rec.blobs {
                        b.pak_number = 0;
                        b.shard = 1;
                    }
                    final_mods.push(rec);
                }
            }
        }
    }

    let profile = save_new_profile(paths, id, name, description, final_mods, gameinfo)?;
    remove_dir_all_readonly(staged)?;
    Ok((profile, warnings))
}

/// Export profile `id` as a Deadlock Mod Interchange v1 bundle inside `dest`.
///
/// Exports live `citadel/addons` when `id` is the active profile (or when
/// profiles are not set up and `id` is [`DEFAULT_ID`]); for an inactive
/// profile, materializes its Vault blobs and sidecars into a temporary folder
/// without modifying `citadel/addons` or changing the active profile.
///
/// # Errors
///
/// [`ProfileError::Unknown`] when `id` does not exist;
/// [`ProfileError::Interchange`] when creating the Interchange bundle fails;
/// [`ProfileError::ModProfile`] or [`ProfileError::Io`] on read or
/// materialization failures.
pub fn export_interchange_profile(
    paths: &GamePaths,
    id: &str,
    dest: &Path,
    profile_name: Option<&str>,
    profiles: Vec<InterchangeProfile>,
    crosshairs: Vec<InterchangeCrosshair>,
    remote_of: &dyn Fn(&str) -> Option<RemoteRef>,
) -> Result<ExportReport, ProfileError> {
    if dest.join(interchange::MANIFEST).exists() {
        return Err(InterchangeError::DestinationExists(dest.to_path_buf()).into());
    }
    let state = match store::read_state(paths)? {
        Some(state) => Some(state),
        None if migrate_legacy::needs_migration(paths) => {
            let _ = load(paths)?;
            store::read_state(paths)?
        }
        None => None,
    };
    let Some(state) = state else {
        if id == DEFAULT_ID {
            return interchange::export_into_with_extras(
                &paths.addons,
                dest,
                profile_name,
                profiles,
                crosshairs,
                remote_of,
            )
            .map_err(ProfileError::from);
        }
        return Err(ProfileError::Unknown);
    };

    let doc = store::read_profile_doc(paths, id)?;
    if state.active == id {
        return interchange::export_into_with_extras(
            &paths.addons,
            dest,
            profile_name,
            profiles,
            crosshairs,
            remote_of,
        )
        .map_err(ProfileError::from);
    }

    let citadel = materialize::citadel_dir(paths)?;
    let temp = materialize::materialize_doc_into_temp(citadel, &doc)?;
    interchange::export_into_with_extras(
        temp.path(),
        dest,
        profile_name,
        profiles,
        crosshairs,
        remote_of,
    )
    .map_err(ProfileError::from)
}

#[cfg(all(test, any(unix, windows)))]
mod tests;
