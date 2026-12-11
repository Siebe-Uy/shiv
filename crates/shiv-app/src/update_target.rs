//! Pure platform/packaging detection and release-asset resolution for self-updates.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Externally managed packaging channel that updates outside Shiv's self-updater.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ManagedChannel {
    Nix,
    Flatpak,
    Distro,
}

/// Where the running binary lives and how updates apply.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    Swap(PathBuf),
    Installer,
    Managed(ManagedChannel),
    Dev,
}

/// Release artifact kind compatible with [`Target`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Asset {
    #[cfg_attr(windows, allow(dead_code))]
    AppImage,
    #[cfg_attr(not(windows), allow(dead_code))]
    Portable,
    Setup,
}

impl Asset {
    /// Expected GitHub release asset filename for `version`.
    #[must_use]
    pub fn file_name(self, version: &str) -> String {
        match self {
            Self::AppImage => format!("Shiv-{version}-x86_64.AppImage"),
            Self::Portable => format!("Shiv-{version}-x64-portable.exe"),
            Self::Setup => format!("Shiv-{version}-x64-setup.exe"),
        }
    }
}

/// Inspects environment variables and `current_exe()` to determine update behavior.
#[must_use]
pub fn detect_target() -> Target {
    let exe = std::env::current_exe().unwrap_or_default();
    let canonical = if exe.as_os_str().is_empty() {
        exe
    } else {
        exe.canonicalize().unwrap_or(exe)
    };
    let appimage = std::env::var("APPIMAGE")
        .ok()
        .filter(|v| is_valid_appimage_env(v) && Path::new(v).is_file());
    let flatpak = std::env::var_os("FLATPAK_ID").is_some() || Path::new("/.flatpak-info").exists();
    let snap = std::env::var_os("SNAP").is_some_and(|v| !v.is_empty());
    detect_target_from_env(&canonical, appimage.as_deref(), flatpak, snap)
}

fn is_valid_appimage_env(raw: &str) -> bool {
    !raw.is_empty() && !raw.contains('\0') && (raw.starts_with('/') || Path::new(raw).is_absolute())
}

/// Pure classifier given candidate executable path, `APPIMAGE`, and `FLATPAK_ID` presence.
#[must_use]
pub fn detect_target_from(exe: &Path, appimage: Option<&str>, flatpak_id: bool) -> Target {
    detect_target_from_env(exe, appimage, flatpak_id, false)
}

/// Pure classifier given executable path, `APPIMAGE`, Flatpak, and Snap indicators.
#[must_use]
pub fn detect_target_from_env(
    exe: &Path,
    appimage: Option<&str>,
    flatpak_id: bool,
    snap: bool,
) -> Target {
    let under_target_cargo = exe.parent().is_some_and(|dir| {
        dir.file_name()
            .is_some_and(|n| n == "release" || n == "debug")
            && dir
                .parent()
                .is_some_and(|g| g.file_name().is_some_and(|n| n == "target"))
    });
    if exe.as_os_str().is_empty() || under_target_cargo {
        return Target::Dev;
    }
    if let Some(appimage) = appimage.filter(|v| is_valid_appimage_env(v)) {
        return Target::Swap(PathBuf::from(appimage));
    }
    if flatpak_id {
        return Target::Managed(ManagedChannel::Flatpak);
    }
    if snap {
        return Target::Managed(ManagedChannel::Distro);
    }
    if exe.starts_with("/nix/store") {
        return Target::Managed(ManagedChannel::Nix);
    }
    if exe.parent().is_some_and(|dir| dir == Path::new("/usr/bin")) {
        return Target::Managed(ManagedChannel::Distro);
    }
    if sibling(exe, "unins000.exe").try_exists().unwrap_or(false) {
        return Target::Installer;
    }
    Target::Swap(exe.to_path_buf())
}

fn sibling(path: &Path, name: &str) -> PathBuf {
    path.parent().unwrap_or(path).join(name)
}

fn update_swap_siblings(exe_path: &Path) -> (PathBuf, PathBuf) {
    let parent = exe_path.parent().unwrap_or_else(|| Path::new("."));
    let stem = exe_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("shiv");
    (
        parent.join(format!("{stem}.new")),
        parent.join(format!("{stem}.old")),
    )
}

/// Worker body: sweeps leftover `.old` and `.new` binary artifacts beside `exe_path`.
pub fn sweep_stale_artifacts(exe_path: &Path) {
    let (new_path, old_path) = update_swap_siblings(exe_path);
    let _ = fs::remove_file(old_path);
    let _ = fs::remove_file(new_path);
}

/// Worker body: retries `fs::rename` briefly while scanners or exiting handles release locks.
fn rename_with_retries(from: &Path, to: &Path) -> io::Result<()> {
    const TOTAL_TRIES: u32 = 36;
    const QUICK_TRIES: u32 = 20;
    let mut last_err = None;
    for attempt in 0..TOTAL_TRIES {
        match fs::rename(from, to) {
            Ok(()) => return Ok(()),
            Err(err) => last_err = Some(err),
        }
        let delay = if attempt < QUICK_TRIES {
            Duration::from_millis(10)
        } else {
            Duration::from_millis(100)
        };
        std::thread::sleep(delay);
    }
    Err(last_err.unwrap_or_else(|| io::Error::other("rename failed")))
}

/// Worker body: replaces `exe_path` with `staged`, staging `.new`/`.old` with retry & rollback.
///
/// # Errors
///
/// Returns any copy or rename error encountered after attempting rollback of `.old`.
pub fn swap_binary_with_retries(staged: &Path, exe_path: &Path) -> io::Result<()> {
    let (new_path, old_path) = update_swap_siblings(exe_path);
    fs::copy(staged, &new_path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&new_path, fs::Permissions::from_mode(0o755));
    }
    let _ = fs::remove_file(&old_path);
    if exe_path.exists()
        && let Err(err) = rename_with_retries(exe_path, &old_path)
    {
        let _ = fs::remove_file(&new_path);
        return Err(err);
    }
    if let Err(err) = rename_with_retries(&new_path, exe_path) {
        if old_path.exists() {
            let _ = rename_with_retries(&old_path, exe_path);
        }
        let _ = fs::remove_file(&new_path);
        return Err(err);
    }
    Ok(())
}

/// Worker body: copies a verified installer binary into `temp_dir` and spawns it.
///
/// # Errors
/// Returns an I/O error if copying or spawning the installer fails.
pub fn launch_installer(staged: &Path, asset_name: &str) -> io::Result<()> {
    let keep = std::env::temp_dir().join(asset_name);
    fs::copy(staged, &keep)?;
    std::process::Command::new(&keep).spawn()?;
    Ok(())
}

/// Worker body: spawns the newly swapped executable with `--after-update`.
///
/// # Errors
/// Returns an I/O error if launching the updated binary fails.
pub fn launch_updated_exe(exe: &Path) -> io::Result<()> {
    std::process::Command::new(exe)
        .arg("--after-update")
        .spawn()?;
    Ok(())
}

/// Release asset downloadable for `target`, or `None` when managed externally.
#[must_use]
pub fn asset_for(target: &Target) -> Option<Asset> {
    match target {
        Target::Swap(path) => asset_of_swap(path),
        Target::Installer => Some(Asset::Setup),
        Target::Managed(_) | Target::Dev => None,
    }
}

#[cfg(windows)]
#[allow(
    clippy::unnecessary_wraps,
    reason = "matches #[cfg(not(windows))] asset_of_swap returning Option<Asset>"
)]
fn asset_of_swap(_path: &Path) -> Option<Asset> {
    Some(Asset::Portable)
}

#[cfg(not(windows))]
fn asset_of_swap(path: &Path) -> Option<Asset> {
    path.extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("AppImage"))
        .then_some(Asset::AppImage)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn target_classification_covers_dev_nix_flatpak_distro_and_appimage() {
        assert_eq!(
            detect_target_from(Path::new("/repo/target/release/shiv"), None, false),
            Target::Dev
        );
        assert_eq!(
            detect_target_from(Path::new("/nix/store/abc-shiv/bin/shiv"), None, false),
            Target::Managed(ManagedChannel::Nix)
        );
        assert_eq!(
            detect_target_from(Path::new("/app/bin/shiv"), None, true),
            Target::Managed(ManagedChannel::Flatpak)
        );
        assert_eq!(
            detect_target_from(Path::new("/usr/bin/shiv"), None, false),
            Target::Managed(ManagedChannel::Distro)
        );
        assert_eq!(
            detect_target_from(
                Path::new("/tmp/.mount_Shiv/usr/bin/shiv"),
                Some("/home/u/Applications/Shiv.AppImage"),
                false
            ),
            Target::Swap(PathBuf::from("/home/u/Applications/Shiv.AppImage"))
        );
    }

    #[test]
    fn asset_for_respects_managed_and_filenames() {
        assert_eq!(asset_for(&Target::Dev), None);
        assert_eq!(asset_for(&Target::Managed(ManagedChannel::Nix)), None);
        assert_eq!(asset_for(&Target::Managed(ManagedChannel::Flatpak)), None);
        assert_eq!(asset_for(&Target::Managed(ManagedChannel::Distro)), None);
        assert_eq!(asset_for(&Target::Installer), Some(Asset::Setup));
        assert_eq!(
            Asset::Setup.file_name("0.13.0"),
            "Shiv-0.13.0-x64-setup.exe"
        );
        assert_eq!(
            Asset::AppImage.file_name("0.13.0"),
            "Shiv-0.13.0-x86_64.AppImage"
        );
        #[cfg(not(windows))]
        {
            let appimage = Target::Swap(PathBuf::from("/opt/Shiv.AppImage"));
            assert_eq!(asset_for(&appimage), Some(Asset::AppImage));
            let loose = Target::Swap(PathBuf::from("/opt/shiv"));
            assert_eq!(asset_for(&loose), None);
        }
    }

    #[test]
    fn env_validation_rejects_bad_appimage_and_detects_snap() {
        assert_eq!(
            detect_target_from_env(
                Path::new("/opt/shiv"),
                Some("relative/Shiv.AppImage"),
                false,
                false
            ),
            Target::Swap(PathBuf::from("/opt/shiv"))
        );
        assert_eq!(
            detect_target_from_env(
                Path::new("/opt/shiv"),
                Some("/opt/Shiv\0.AppImage"),
                false,
                false
            ),
            Target::Swap(PathBuf::from("/opt/shiv"))
        );
        assert_eq!(
            detect_target_from_env(Path::new("/snap/shiv/1/bin/shiv"), None, false, true),
            Target::Managed(ManagedChannel::Distro)
        );
    }

    #[test]
    fn swap_binary_and_sweep_clean_up_siblings() {
        let dir = tempfile::tempdir().unwrap();
        let exe = dir.path().join("Shiv.AppImage");
        let staged = dir.path().join("staged.AppImage");
        fs::write(&exe, b"old-binary").unwrap();
        fs::write(&staged, b"new-binary").unwrap();

        swap_binary_with_retries(&staged, &exe).unwrap();
        assert_eq!(fs::read(&exe).unwrap(), b"new-binary");
        let old = dir.path().join("Shiv.AppImage.old");
        assert_eq!(fs::read(&old).unwrap(), b"old-binary");
        assert!(!dir.path().join("Shiv.AppImage.new").exists());

        sweep_stale_artifacts(&exe);
        assert!(!old.exists());
        assert!(exe.exists());
    }
}
