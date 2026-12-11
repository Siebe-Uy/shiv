//! Pure platform/packaging detection and release-asset resolution for self-updates.

use std::path::{Path, PathBuf};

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
    let appimage = std::env::var("APPIMAGE").ok().filter(|v| !v.is_empty());
    let flatpak = std::env::var("FLATPAK_ID").is_ok();
    detect_target_from(&exe, appimage.as_deref(), flatpak)
}

/// Pure classifier given candidate executable path, `APPIMAGE`, and `FLATPAK_ID` presence.
#[must_use]
pub fn detect_target_from(exe: &Path, appimage: Option<&str>, flatpak_id: bool) -> Target {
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
    if let Some(appimage) = appimage.filter(|v| !v.is_empty()) {
        return Target::Swap(PathBuf::from(appimage));
    }
    if flatpak_id {
        return Target::Managed(ManagedChannel::Flatpak);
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
}
