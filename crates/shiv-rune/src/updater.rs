//! Self-updater: release checks, `PackStore` version gating, SHA-256 verification, and binary swap.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use rune::AppHandle;
use shiv_api::{
    ASSET_ORIGINS, Client, Release, asset_digest, digest_hex, latest_release, release_json,
    tag_is_at_least, tag_is_newer,
};
use shiv_app::pack_store::PackStore;
use shiv_app::runtime::{open_system_link, spawn_open_link, spawn_worker};
use shiv_core::registry::check_download;

const VERSION: &str = env!("CARGO_PKG_VERSION");
const USER_AGENT: &str = concat!("shiv/", env!("CARGO_PKG_VERSION"));
pub(crate) const RELEASES_URL: &str = "https://github.com/Siebe-Uy/shiv/releases/latest";
const DOWNLOADS_BASE: &str = "https://github.com";

/// Live release-check & self-update status shared between Sidebar/TopBar and Settings.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) enum UpdateStatus {
    #[default]
    Idle,
    Checking,
    UpToDate(String),
    Available {
        tag: String,
        url: String,
        can_apply: bool,
        note: Option<String>,
    },
    Downloading {
        tag: String,
        progress_pct: u8,
    },
    ReadyToRestart {
        tag: String,
        exe: PathBuf,
    },
    Error(String),
}

/// Complete state for self-update checks and execution.
pub(crate) struct UpdaterState {
    pub(crate) status: UpdateStatus,
    latest_release: Option<Arc<Release>>,
    target: Target,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Target {
    Swap(PathBuf),
    Installer,
    Managed(&'static str),
    Dev,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Asset {
    #[cfg_attr(windows, allow(dead_code))]
    AppImage,
    #[cfg_attr(not(windows), allow(dead_code))]
    Portable,
    Setup,
}

impl Asset {
    fn file_name(self, version: &str) -> String {
        match self {
            Self::AppImage => format!("Shiv-{version}-x86_64.AppImage"),
            Self::Portable => format!("Shiv-{version}-x64-portable.exe"),
            Self::Setup => format!("Shiv-{version}-x64-setup.exe"),
        }
    }
}

impl UpdaterState {
    pub(crate) fn new() -> Self {
        Self {
            status: UpdateStatus::Idle,
            latest_release: None,
            target: detect_target(),
        }
    }

    pub(crate) fn can_self_update(&self) -> bool {
        asset_for(&self.target).is_some()
    }
}

fn detect_target() -> Target {
    let exe = std::env::current_exe().unwrap_or_default();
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
    if let Some(appimage) = std::env::var("APPIMAGE").ok().filter(|v| !v.is_empty()) {
        return Target::Swap(PathBuf::from(appimage));
    }
    if std::env::var("FLATPAK_ID").is_ok() {
        return Target::Managed("Flatpak installs update through `flatpak update`.");
    }
    if exe.starts_with("/nix/store") {
        return Target::Managed("Nix installs update through the shiv flake input.");
    }
    if exe.parent().is_some_and(|dir| dir == Path::new("/usr/bin")) {
        return Target::Managed("A distro package updates through your package manager.");
    }
    if sibling(&exe, "unins000.exe").try_exists().unwrap_or(false) {
        return Target::Installer;
    }
    Target::Swap(exe)
}

fn sibling(path: &Path, name: &str) -> PathBuf {
    path.parent().unwrap_or(path).join(name)
}

fn asset_for(target: &Target) -> Option<Asset> {
    match target {
        Target::Swap(path) => asset_of_swap(path),
        Target::Installer => Some(Asset::Setup),
        Target::Managed(_) | Target::Dev => None,
    }
}

#[cfg(windows)]
#[allow(clippy::unnecessary_wraps)]
fn asset_of_swap(_path: &Path) -> Option<Asset> {
    Some(Asset::Portable)
}

#[cfg(not(windows))]
fn asset_of_swap(path: &Path) -> Option<Asset> {
    path.extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("AppImage"))
        .then_some(Asset::AppImage)
}

pub(crate) fn check_for_updates<S: 'static>(
    s: &mut S,
    silent: bool,
    pack_store: Arc<PackStore>,
    lens: fn(&mut S) -> &mut UpdaterState,
    handle: Option<AppHandle<S>>,
) {
    let st = lens(s);
    if matches!(
        st.status,
        UpdateStatus::Checking | UpdateStatus::Downloading { .. }
    ) {
        return;
    }
    if matches!(st.target, Target::Dev) && silent {
        return;
    }
    if !silent {
        st.status = UpdateStatus::Checking;
    }
    let Some(handle) = handle else {
        return;
    };
    let can_apply = st.can_self_update();
    let note = match &st.target {
        Target::Managed(msg) => Some((*msg).to_owned()),
        Target::Dev => Some("Cargo development build.".to_owned()),
        _ => None,
    };

    spawn_worker(
        "shiv-rune-update",
        move || {
            let rel =
                latest_release(|url| release_json(url, USER_AGENT)).map_err(|e| e.to_string())?;
            Ok::<Release, String>(rel)
        },
        move |res| {
            handle.update(move |app, _| {
                let up = lens(app);
                match res {
                    Ok(Ok(rel)) => {
                        pack_store.set_latest_release(Some(rel.tag.clone()));
                        let _ = tag_is_at_least(VERSION, VERSION);
                        if tag_is_newer(&rel.tag, VERSION) {
                            up.status = UpdateStatus::Available {
                                tag: rel.tag.clone(),
                                url: RELEASES_URL.to_owned(),
                                can_apply,
                                note,
                            };
                            up.latest_release = Some(Arc::new(rel));
                        } else if !silent {
                            up.status = UpdateStatus::UpToDate(VERSION.to_owned());
                        } else {
                            up.status = UpdateStatus::Idle;
                        }
                    }
                    Ok(Err(err)) | Err(err) if !silent => up.status = UpdateStatus::Error(err),
                    Ok(Err(_)) | Err(_) => {}
                }
            });
        },
    );
}

/// Worker body: swaps in or launches a staged self-update binary.
fn install_staged_update(
    staged: &Path,
    asset_name: &str,
    target: Target,
) -> Result<Option<PathBuf>, String> {
    match target {
        Target::Swap(exe_path) => {
            let parent = exe_path.parent().unwrap_or_else(|| Path::new("."));
            let stem = exe_path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("shiv");
            let new_path = parent.join(format!("{stem}.new"));
            let old_path = parent.join(format!("{stem}.old"));
            fs::copy(staged, &new_path).map_err(|e| e.to_string())?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = fs::set_permissions(&new_path, fs::Permissions::from_mode(0o755));
            }
            let _ = fs::remove_file(&old_path);
            if exe_path.exists() {
                fs::rename(&exe_path, &old_path).map_err(|e| e.to_string())?;
            }
            if let Err(err) = fs::rename(&new_path, &exe_path) {
                if old_path.exists() {
                    let _ = fs::rename(&old_path, &exe_path);
                }
                return Err(err.to_string());
            }
            Ok(Some(exe_path))
        }
        Target::Installer => {
            let keep = std::env::temp_dir().join(asset_name);
            fs::copy(staged, &keep).map_err(|e| e.to_string())?;
            Command::new(&keep).spawn().map_err(|e| e.to_string())?;
            std::process::exit(0);
        }
        Target::Managed(_) | Target::Dev => Ok(None),
    }
}

/// Worker body: downloads, verifies, and applies a self-update in the background.
fn apply_self_update_blocking<S: 'static>(
    asset_name: &str,
    bin_url: &str,
    sha_url: &str,
    target: Target,
    lens: fn(&mut S) -> &mut UpdaterState,
    handle: &AppHandle<S>,
) -> Result<Option<PathBuf>, String> {
    let digest_text = asset_digest(sha_url).map_err(|e| e.to_string())?;
    let expected =
        digest_hex(&digest_text).ok_or_else(|| "Malformed .sha256 file in release.".to_owned())?;
    let client = Client::new(DOWNLOADS_BASE);
    let cancel = AtomicBool::new(false);
    let allowed: Vec<String> = ASSET_ORIGINS.iter().map(|s| (*s).to_owned()).collect();
    let temp_dir = tempfile::tempdir().map_err(|e| e.to_string())?;
    let staged = temp_dir.path().join(asset_name);

    let prog_handle = handle.clone();
    client
        .fetch_cancellable(
            bin_url,
            &staged,
            &cancel,
            move |done, total| {
                if let Some(tot) = total
                    && tot > 0
                {
                    #[allow(
                        clippy::cast_possible_truncation,
                        clippy::cast_precision_loss,
                        clippy::cast_sign_loss
                    )]
                    let pct = ((done as f64 / tot as f64) * 100.0).round() as u8;
                    prog_handle.update(move |app, _| {
                        if let UpdateStatus::Downloading { progress_pct, .. } =
                            &mut lens(app).status
                        {
                            *progress_pct = pct;
                        }
                    });
                }
            },
            Some(&allowed),
        )
        .map_err(|e| e.to_string())?;

    check_download(&staged, Some(expected), None).map_err(|e| e.to_string())?;
    install_staged_update(&staged, asset_name, target)
}

pub(crate) fn start_apply<S: 'static>(
    s: &mut S,
    lens: fn(&mut S) -> &mut UpdaterState,
    handle: Option<AppHandle<S>>,
) {
    let st = lens(s);
    let Some(rel) = st.latest_release.clone() else {
        spawn_open_link(
            "shiv-rune-rel-open",
            RELEASES_URL.to_owned(),
            Arc::new(open_system_link),
            |_| {},
        );
        return;
    };
    let Some(asset_kind) = asset_for(&st.target) else {
        spawn_open_link(
            "shiv-rune-rel-open",
            RELEASES_URL.to_owned(),
            Arc::new(open_system_link),
            |_| {},
        );
        return;
    };
    let Some(handle) = handle else {
        return;
    };

    let version = rel.tag.trim_start_matches('v').to_owned();
    let asset_name = asset_kind.file_name(&version);
    let sha_name = format!("{asset_name}.sha256");
    let Some(bin_asset) = rel.asset(&asset_name) else {
        st.status = UpdateStatus::Error(format!("Release asset {asset_name} not found."));
        return;
    };
    let Some(sha_asset) = rel.asset(&sha_name) else {
        st.status = UpdateStatus::Error(format!("Checksum {sha_name} not found."));
        return;
    };

    let bin_url = bin_asset.url.clone();
    let sha_url = sha_asset.url.clone();
    let target = st.target.clone();
    let done_tag = rel.tag.clone();
    let ui_handle = handle.clone();
    st.status = UpdateStatus::Downloading {
        tag: done_tag.clone(),
        progress_pct: 0,
    };

    spawn_worker(
        "shiv-rune-self-update",
        move || apply_self_update_blocking(&asset_name, &bin_url, &sha_url, target, lens, &handle),
        move |res| {
            ui_handle.update(move |app, _| {
                let up = lens(app);
                match res {
                    Ok(Ok(Some(exe))) => {
                        up.status = UpdateStatus::ReadyToRestart { tag: done_tag, exe };
                    }
                    Ok(Ok(None)) => up.status = UpdateStatus::UpToDate(VERSION.to_owned()),
                    Ok(Err(err)) | Err(err) => up.status = UpdateStatus::Error(err),
                }
            });
        },
    );
}

pub(crate) fn restart_if_ready<S: 'static>(s: &mut S, lens: fn(&mut S) -> &mut UpdaterState) {
    let exe = match &lens(s).status {
        UpdateStatus::ReadyToRestart { exe, .. } => exe.clone(),
        _ => return,
    };
    spawn_worker(
        "shiv-rune-restart",
        move || {
            let _ = Command::new(&exe).spawn();
            std::process::exit(0);
        },
        |_| {},
    );
}
