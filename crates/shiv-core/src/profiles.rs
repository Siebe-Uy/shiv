//! Mod profiles: separate addons folders you can switch between.
//!
//! Each profile owns a whole folder under `citadel/shiv_profiles/<id>/`, and
//! the game's `citadel/addons` is a symlink to the active one. The symlink is
//! the truth about which profile is active; `profiles.json` only holds the
//! display names. Everything lives inside `citadel/`, so moves are renames on
//! one filesystem and the game, health checks and installs follow the link
//! without knowing about profiles.
//!
//! Callers must not switch while Deadlock runs (the UI checks).

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::game::GamePaths;

const DIR: &str = "shiv_profiles";
const INDEX: &str = "profiles.json";
pub const DEFAULT_ID: &str = "default";
const MAX_NAME: usize = 40;

#[derive(Debug, thiserror::Error)]
pub enum ProfileError {
    #[error("profiles need symlinks, which this platform does not support here")]
    Unsupported,
    #[error(
        "the addons folder is a link Shiv did not create ({0}); remove it or move its target before using profiles"
    )]
    ForeignLink(PathBuf),
    #[error("the profile name {0:?} is not usable: use 1 to 40 visible characters")]
    BadName(String),
    #[error("a profile named {0:?} already exists")]
    NameTaken(String),
    #[error("there is no such profile")]
    Unknown,
    #[error("the active profile cannot be deleted; switch to another first")]
    DeleteActive,
    #[error(transparent)]
    Install(#[from] crate::install::InstallError),
    #[error("file error: {0}")]
    Io(#[from] io::Error),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Profile {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Profiles {
    pub active: String,
    pub profiles: Vec<Profile>,
}

#[derive(Serialize, Deserialize, Default)]
struct Index {
    #[serde(default)]
    profiles: Vec<Profile>,
}

/// Whether this platform can use profiles.
#[must_use]
pub const fn supported() -> bool {
    cfg!(unix)
}

fn root(paths: &GamePaths) -> PathBuf {
    paths.addons.with_file_name(DIR)
}

fn is_safe_id(id: &str) -> bool {
    !id.starts_with('.') && crate::fs_util::is_plain_filename(id) && id != INDEX
}

fn folder(paths: &GamePaths, id: &str) -> PathBuf {
    root(paths).join(id)
}

fn safe_folder(paths: &GamePaths, id: &str) -> Option<PathBuf> {
    is_safe_id(id).then(|| root(paths).join(id))
}

/// Validated folder for profile `id`, or `None` when `id` is not a safe profile id.
#[must_use]
pub fn folder_of(paths: &GamePaths, id: &str) -> Option<PathBuf> {
    safe_folder(paths, id)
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

/// Create a hidden temporary staging folder under `shiv_profiles/` for
/// transactional profile imports (ignored by [`load`]).
///
/// # Errors
///
/// [`ProfileError::Unsupported`] on platforms without usable symlinks;
/// [`ProfileError::Io`] when creating the folder fails.
pub fn staging_dir(paths: &GamePaths) -> Result<PathBuf, ProfileError> {
    if !supported() {
        return Err(ProfileError::Unsupported);
    }
    let parent = root(paths);
    fs::create_dir_all(&parent)?;
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let mut n = 0usize;
    loop {
        let candidate = parent.join(format!(".import-{secs}-{n}"));
        if !candidate.exists() {
            fs::create_dir_all(&candidate)?;
            return Ok(candidate);
        }
        n += 1;
    }
}

/// Promote a staged `.import-*` folder under `shiv_profiles/` into a real
/// named profile without deleting `staged` on validation errors.
///
/// # Errors
///
/// [`ProfileError::BadName`], [`ProfileError::NameTaken`],
/// [`ProfileError::Unknown`] if `staged` is not a direct staging folder inside
/// `shiv_profiles/`, or [`ProfileError::Io`] on rename/index write failure.
pub fn commit_staged(
    paths: &GamePaths,
    staged: &Path,
    name: &str,
) -> Result<Profile, ProfileError> {
    let name = clean_name(name)?;
    let profiles = load(paths)?;
    check_free(&profiles, &name, None)?;
    let parent = root(paths);
    let valid_name = staged
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.starts_with(".import-") && crate::fs_util::is_plain_filename(n));
    let valid_dir = staged.parent() == Some(parent.as_path())
        && valid_name
        && fs::symlink_metadata(staged).is_ok_and(|m| m.is_dir() && !m.file_type().is_symlink());
    if !valid_dir {
        return Err(ProfileError::Unknown);
    }
    let id = unique_id(paths, &name);
    let dest = folder(paths, &id);
    fs::rename(staged, &dest)?;
    match add(paths, Profile { id, name }) {
        Ok(profile) => Ok(profile),
        Err(e) => {
            let _ = fs::rename(&dest, staged);
            Err(e)
        }
    }
}

fn read_index(paths: &GamePaths) -> Index {
    let mut index: Index = fs::read(root(paths).join(INDEX))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default();
    index.profiles.retain(|p| is_safe_id(&p.id));
    index
}

fn write_index(paths: &GamePaths, index: &Index) -> Result<(), ProfileError> {
    let path = root(paths).join(INDEX);
    let bytes = serde_json::to_vec_pretty(index).map_err(io::Error::other)?;
    crate::fs_util::write_atomic(&path, &bytes)?;
    Ok(())
}

#[cfg(unix)]
fn link(target: &Path, at: &Path) -> io::Result<()> {
    std::os::unix::fs::symlink(target, at)
}

#[cfg(not(unix))]
fn link(_target: &Path, _at: &Path) -> io::Result<()> {
    Err(io::Error::from(io::ErrorKind::Unsupported))
}

fn point_addons(paths: &GamePaths, id: &str) -> io::Result<()> {
    let target = Path::new(DIR).join(id);
    let tmp = paths.addons.with_file_name("addons.shiv-link");
    let _ = fs::remove_file(&tmp);
    link(&target, &tmp)?;
    fs::rename(&tmp, &paths.addons).inspect_err(|_| {
        let _ = fs::remove_file(&tmp);
    })
}

fn active_id(paths: &GamePaths) -> Option<String> {
    let target = fs::read_link(&paths.addons).ok()?;
    let target = if target.is_relative() {
        paths.addons.parent()?.join(target)
    } else {
        target
    };
    (target.parent()? == root(paths))
        .then(|| {
            target
                .file_name()?
                .to_str()
                .filter(|id| is_safe_id(id))
                .map(str::to_owned)
        })
        .flatten()
}

fn slug(name: &str) -> String {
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
    let mut n = 2;
    while folder(paths, &id).exists() {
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

/// Whether profiles are turned on: `addons` is a link to one of ours.
#[must_use]
pub fn is_set_up(paths: &GamePaths) -> bool {
    supported() && active_id(paths).is_some()
}

/// How many mods a profile holds (grouped via sidecar or unmanaged VPK).
#[must_use]
pub fn mod_count(paths: &GamePaths, id: &str) -> usize {
    let Some(dir) = safe_folder(paths, id) else {
        return 0;
    };
    crate::sidecar::group(&dir).len()
}

/// The profiles, setting profiles up on first use: a real `addons` folder
/// becomes the "Default" profile and `addons` turns into a link to it.
///
/// # Errors
///
/// [`ProfileError::Unsupported`] on a filesystem without usable symlinks;
/// [`ProfileError::ForeignLink`] when `addons` is a link Shiv did not
/// create; [`ProfileError::Io`] when the setup writes fail.
pub fn load(paths: &GamePaths) -> Result<Profiles, ProfileError> {
    if !supported() {
        return Err(ProfileError::Unsupported);
    }
    fs::create_dir_all(root(paths))?;
    let mut index = read_index(paths);
    let mut changed = false;

    let before = index.profiles.len();
    index
        .profiles
        .retain(|p| safe_folder(paths, &p.id).is_some_and(|dir| dir.is_dir()));
    changed |= index.profiles.len() != before;
    for entry in fs::read_dir(root(paths))?.flatten() {
        let Some(id) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        let is_dir = entry
            .file_type()
            .is_ok_and(|ft| ft.is_dir() || (ft.is_symlink() && entry.path().is_dir()));
        if is_safe_id(&id) && is_dir && !index.profiles.iter().any(|p| p.id == id) {
            index.profiles.push(Profile {
                name: id.clone(),
                id,
            });
            changed = true;
        }
    }

    let meta = fs::symlink_metadata(&paths.addons);
    match meta {
        Ok(m) if m.file_type().is_symlink() => {
            if active_id(paths).is_none() {
                return Err(ProfileError::ForeignLink(paths.addons.clone()));
            }
        }
        Ok(m) if m.is_dir() => {
            let _guard = crate::install::InstallGuard::acquire(&paths.addons)?;
            let (id, name) = if index.profiles.is_empty() && !folder(paths, DEFAULT_ID).exists() {
                (DEFAULT_ID.to_owned(), "Default".to_owned())
            } else {
                (unique_id(paths, "Recovered"), "Recovered".to_owned())
            };
            let dest = folder(paths, &id);
            fs::rename(&paths.addons, &dest)?;
            index.profiles.push(Profile {
                id: id.clone(),
                name,
            });
            changed = true;
            let keep_id = if index.profiles.len() == 1 {
                id
            } else {
                index
                    .profiles
                    .iter()
                    .find(|p| p.id != id)
                    .map_or(id, |p| p.id.clone())
            };
            if let Err(e) = point_addons(paths, &keep_id) {
                let _ = fs::rename(&dest, &paths.addons);
                return Err(e.into());
            }
        }
        Ok(_) => return Err(ProfileError::ForeignLink(paths.addons.clone())),
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            let id = index
                .profiles
                .first()
                .map_or(DEFAULT_ID, |p| p.id.as_str())
                .to_owned();
            let dir = folder(paths, &id);
            fs::create_dir_all(&dir)?;
            if !index.profiles.iter().any(|p| p.id == id) {
                index.profiles.push(Profile {
                    id: id.clone(),
                    name: "Default".into(),
                });
                changed = true;
            }
            point_addons(paths, &id)?;
        }
        Err(e) => return Err(e.into()),
    }

    if changed {
        write_index(paths, &index)?;
    }
    let active = active_id(paths).ok_or_else(|| ProfileError::ForeignLink(paths.addons.clone()))?;
    Ok(Profiles {
        active,
        profiles: index.profiles,
    })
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

/// A new, empty profile.
///
/// # Errors
///
/// [`ProfileError::BadName`] for an unusable name; [`ProfileError::NameTaken`]
/// when one like it exists; [`ProfileError::Io`] when the folder or index
/// write fails.
pub fn create(paths: &GamePaths, name: &str) -> Result<Profile, ProfileError> {
    let name = clean_name(name)?;
    let profiles = load(paths)?;
    check_free(&profiles, &name, None)?;
    let id = unique_id(paths, &name);
    fs::create_dir_all(folder(paths, &id))?;
    append_profile(paths, profiles.profiles, Profile { id, name })
}

fn append_profile(
    paths: &GamePaths,
    mut list: Vec<Profile>,
    profile: Profile,
) -> Result<Profile, ProfileError> {
    list.push(profile.clone());
    write_index(paths, &Index { profiles: list })?;
    Ok(profile)
}

fn add(paths: &GamePaths, profile: Profile) -> Result<Profile, ProfileError> {
    let index = read_index(paths);
    append_profile(paths, index.profiles, profile)
}

/// A new profile holding a copy of `id`'s mods. Files are copied (on
/// copy-on-write filesystems this costs no extra space) and never linked,
/// because repairs rewrite VPKs in place.
///
/// # Errors
///
/// [`ProfileError::Unknown`] when `id` matches no profile; the name and io
/// errors as for [`create`].
pub fn duplicate(paths: &GamePaths, id: &str, name: &str) -> Result<Profile, ProfileError> {
    let name = clean_name(name)?;
    let profiles = load(paths)?;
    find(&profiles, id)?;
    check_free(&profiles, &name, None)?;
    let new_id = unique_id(paths, &name);
    let dest = folder(paths, &new_id);
    if let Err(e) = copy_tree(&folder(paths, id), &dest) {
        let _ = fs::remove_dir_all(&dest);
        return Err(e.into());
    }
    append_profile(paths, profiles.profiles, Profile { id: new_id, name })
}

fn copy_tree(from: &Path, to: &Path) -> io::Result<()> {
    fs::create_dir_all(to)?;
    let inside_shiv = from.file_name().is_some_and(|n| n == ".shiv");
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        if inside_shiv
            && entry.file_name().to_str().is_some_and(|name| {
                matches!(
                    name,
                    "lock" | "tmp" | "repair-backups" | "reset-backups" | "staging"
                )
            })
        {
            continue;
        }
        let target = to.join(entry.file_name());
        let kind = entry.file_type()?;
        if kind.is_dir() {
            copy_tree(&entry.path(), &target)?;
        } else if kind.is_file() {
            fs::copy(entry.path(), &target)?;
        }
    }
    Ok(())
}

/// Rename a profile in place.
///
/// # Errors
///
/// [`ProfileError::Unknown`] when `id` matches no profile;
/// [`ProfileError::BadName`] and [`ProfileError::NameTaken`] as for
/// [`create`]; [`ProfileError::Io`] when the index write fails.
pub fn rename(paths: &GamePaths, id: &str, name: &str) -> Result<(), ProfileError> {
    let name = clean_name(name)?;
    let profiles = load(paths)?;
    find(&profiles, id)?;
    check_free(&profiles, &name, Some(id))?;
    let mut index = read_index(paths);
    if let Some(p) = index.profiles.iter_mut().find(|p| p.id == id) {
        p.name = name;
    }
    write_index(paths, &index)
}

/// Delete a profile and its mods. The active profile cannot be deleted.
///
/// # Errors
///
/// [`ProfileError::Unknown`] when `id` matches no profile;
/// [`ProfileError::DeleteActive`] when it is the active one;
/// [`ProfileError::Io`] when the removal or index write fails.
pub fn delete(paths: &GamePaths, id: &str) -> Result<(), ProfileError> {
    let profiles = load(paths)?;
    find(&profiles, id)?;
    if profiles.active == id {
        return Err(ProfileError::DeleteActive);
    }
    let dir = safe_folder(paths, id).ok_or(ProfileError::Unknown)?;
    fs::remove_dir_all(dir)?;
    let mut index = read_index(paths);
    index.profiles.retain(|p| p.id != id);
    write_index(paths, &index)
}

/// Make `id` the active profile. The game must not be running.
///
/// # Errors
///
/// [`ProfileError::Unknown`] when `id` matches no profile;
/// [`ProfileError::Io`] when the `addons` link cannot be replaced.
pub fn switch(paths: &GamePaths, id: &str) -> Result<(), ProfileError> {
    let profiles = load(paths)?;
    find(&profiles, id)?;
    if profiles.active == id {
        return Ok(());
    }
    safe_folder(paths, id).ok_or(ProfileError::Unknown)?;
    let _guard = crate::install::InstallGuard::acquire(&paths.addons)?;
    point_addons(paths, id)?;
    Ok(())
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    fn game() -> (tempfile::TempDir, GamePaths) {
        let dir = tempfile::tempdir().unwrap();
        let paths = GamePaths::from_root(dir.path().to_path_buf());
        fs::create_dir_all(paths.addons.parent().unwrap()).unwrap();
        (dir, paths)
    }

    fn touch(dir: &Path, name: &str) {
        fs::write(dir.join(name), name).unwrap();
    }

    #[test]
    fn a_plain_addons_folder_becomes_the_default_profile() {
        let (_d, paths) = game();
        fs::create_dir(&paths.addons).unwrap();
        touch(&paths.addons, "pak01_dir.vpk");
        let p = load(&paths).unwrap();
        assert_eq!(p.active, "default");
        assert_eq!(
            p.profiles,
            [Profile {
                id: "default".into(),
                name: "Default".into()
            }]
        );
        assert!(
            fs::symlink_metadata(&paths.addons)
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert!(paths.addons.join("pak01_dir.vpk").is_file());
        assert_eq!(load(&paths).unwrap(), p, "loading again changes nothing");
    }

    #[test]
    fn a_missing_addons_folder_gets_an_empty_default() {
        let (_d, paths) = game();
        assert_eq!(load(&paths).unwrap().active, "default");
        assert!(paths.addons.is_dir());
    }

    #[test]
    fn create_switch_and_isolation() {
        let (_d, paths) = game();
        load(&paths).unwrap();
        touch(&paths.addons, "pak01_dir.vpk");
        let sweaty = create(&paths, "Sweaty Setup").unwrap();
        assert_eq!(sweaty.id, "sweaty-setup");
        switch(&paths, &sweaty.id).unwrap();
        assert!(
            !paths.addons.join("pak01_dir.vpk").exists(),
            "new profile is empty"
        );
        touch(&paths.addons, "pak02_dir.vpk");
        assert_eq!(load(&paths).unwrap().active, "sweaty-setup");
        switch(&paths, "default").unwrap();
        assert!(paths.addons.join("pak01_dir.vpk").is_file());
        assert!(!paths.addons.join("pak02_dir.vpk").exists());
    }

    #[test]
    fn duplicate_copies_files_independently() {
        let (_d, paths) = game();
        load(&paths).unwrap();
        fs::create_dir(paths.addons.join(".shiv")).unwrap();
        touch(&paths.addons, "pak01_dir.vpk");
        touch(&paths.addons.join(".shiv"), "m.json");
        let copy = duplicate(&paths, "default", "Copy").unwrap();
        let copied = folder(&paths, &copy.id);
        assert!(copied.join(".shiv/m.json").is_file());
        fs::write(copied.join("pak01_dir.vpk"), "changed").unwrap();
        assert_eq!(
            fs::read_to_string(paths.addons.join("pak01_dir.vpk")).unwrap(),
            "pak01_dir.vpk"
        );
    }

    #[test]
    fn names_are_validated_and_unique() {
        let (_d, paths) = game();
        load(&paths).unwrap();
        assert!(matches!(
            create(&paths, "  "),
            Err(ProfileError::BadName(_))
        ));
        assert!(matches!(
            create(&paths, &"x".repeat(41)),
            Err(ProfileError::BadName(_))
        ));
        assert!(matches!(
            create(&paths, "default"),
            Err(ProfileError::NameTaken(_))
        ));
        create(&paths, "A/B").unwrap();
        create(&paths, "a b").unwrap(); // slug clash gets a numbered folder
        let ids: Vec<_> = load(&paths)
            .unwrap()
            .profiles
            .into_iter()
            .map(|p| p.id)
            .collect();
        assert_eq!(ids, ["default", "a-b", "a-b-2"]);
    }

    #[test]
    fn rename_and_delete() {
        let (_d, paths) = game();
        load(&paths).unwrap();
        let other = create(&paths, "Other").unwrap();
        rename(&paths, &other.id, "Renamed").unwrap();
        assert!(matches!(
            rename(&paths, &other.id, "default"),
            Err(ProfileError::NameTaken(_))
        ));
        assert!(matches!(
            delete(&paths, "default"),
            Err(ProfileError::DeleteActive)
        ));
        delete(&paths, &other.id).unwrap();
        assert!(!folder(&paths, &other.id).exists());
        assert!(matches!(delete(&paths, "nope"), Err(ProfileError::Unknown)));
    }

    #[test]
    fn a_folder_recreated_by_steam_is_kept_as_its_own_profile() {
        let (_d, paths) = game();
        load(&paths).unwrap();
        touch(&paths.addons, "mine.vpk");
        let other = create(&paths, "Other").unwrap();
        switch(&paths, &other.id).unwrap();
        // Something replaces the link with a real folder.
        fs::remove_file(&paths.addons).unwrap();
        fs::create_dir(&paths.addons).unwrap();
        touch(&paths.addons, "stray.vpk");
        let p = load(&paths).unwrap();
        assert!(p.profiles.iter().any(|x| x.name == "Recovered"));
        assert!(folder(&paths, "recovered").join("stray.vpk").is_file());
        assert!(
            fs::symlink_metadata(&paths.addons)
                .unwrap()
                .file_type()
                .is_symlink()
        );
    }

    #[test]
    fn a_link_we_did_not_make_is_refused() {
        let (dir, paths) = game();
        let elsewhere = dir.path().join("elsewhere");
        fs::create_dir(&elsewhere).unwrap();
        link(&elsewhere, &paths.addons).unwrap();
        assert!(matches!(load(&paths), Err(ProfileError::ForeignLink(_))));
    }

    #[test]
    fn relative_symlink_and_hidden_dirs_ignored() {
        let (_d, paths) = game();
        fs::create_dir(&paths.addons).unwrap();
        load(&paths).unwrap();
        assert_eq!(
            fs::read_link(&paths.addons).unwrap(),
            Path::new("shiv_profiles/default")
        );

        let hidden = root(&paths).join(".import-temp");
        fs::create_dir_all(&hidden).unwrap();
        let loaded = load(&paths).unwrap();
        assert_eq!(loaded.profiles.len(), 1);
        assert!(folder_of(&paths, ".import-temp").is_none());
        assert!(folder_of(&paths, "default").is_some());
    }

    #[test]
    fn duplicate_skips_transient_shiv_entries() {
        let (_d, paths) = game();
        load(&paths).unwrap();
        let shiv = paths.addons.join(".shiv");
        fs::create_dir_all(shiv.join("tmp")).unwrap();
        fs::create_dir_all(shiv.join("repair-backups")).unwrap();
        touch(&shiv, "lock");
        touch(&shiv, "m.json");
        touch(&shiv, "interchange.json");
        touch(&shiv.join("tmp"), "partial");
        touch(&shiv.join("repair-backups"), "snap");

        let copy = duplicate(&paths, "default", "Clean Copy").unwrap();
        let copied_shiv = folder(&paths, &copy.id).join(".shiv");
        assert!(copied_shiv.join("m.json").is_file());
        assert!(copied_shiv.join("interchange.json").is_file());
        assert!(!copied_shiv.join("lock").exists());
        assert!(!copied_shiv.join("tmp").exists());
        assert!(!copied_shiv.join("repair-backups").exists());
    }

    #[test]
    fn mod_count_uses_sidecar_groups_and_custom_vpks() {
        let (_d, paths) = game();
        load(&paths).unwrap();
        let dir = folder(&paths, "default");
        touch(&dir, "pak01_dir.vpk");
        touch(&dir, "pak02_dir.vpk");
        touch(&dir, "custom_unmanaged.vpk");
        crate::sidecar::write(
            &dir,
            &crate::sidecar::Sidecar {
                mod_id: "bundled".into(),
                name: "Multi VPK".into(),
                version: None,
                version_label: None,
                thumbnail_url: None,
                vpks: vec!["pak01_dir.vpk".into(), "pak02_dir.vpk".into()],
                nsfw: None,
                hero: None,
                category: None,
                notes: None,
                source: None,
                stamps: None,
                unverified: None,
            },
        )
        .unwrap();
        assert_eq!(mod_count(&paths, "default"), 2);
    }

    #[test]
    fn staging_commit_and_validation() {
        let (_d, paths) = game();
        load(&paths).unwrap();
        let staged = staging_dir(&paths).unwrap();
        touch(&staged, "pak01_dir.vpk");
        assert!(matches!(
            commit_staged(&paths, &staged, "default"),
            Err(ProfileError::NameTaken(_))
        ));
        assert!(staged.exists(), "failed commit keeps staged folder");
        let created = commit_staged(&paths, &staged, "Imported").unwrap();
        assert!(!staged.exists());
        assert_eq!(mod_count(&paths, &created.id), 1);
    }

    #[test]
    fn switch_refuses_when_install_lock_is_held_externally() {
        let (_d, paths) = game();
        load(&paths).unwrap();
        let alt = create(&paths, "Alt").unwrap();
        let shiv = paths.addons.join(".shiv");
        fs::create_dir_all(&shiv).unwrap();
        let lock_file = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(shiv.join("lock"))
            .unwrap();
        assert!(lock_file.try_lock().is_ok());
        assert!(matches!(
            switch(&paths, &alt.id),
            Err(ProfileError::Install(
                crate::install::InstallError::AlreadyInstalling
            ))
        ));
    }
}
