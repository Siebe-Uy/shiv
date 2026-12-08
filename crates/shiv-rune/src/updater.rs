//! Self-updater: release checks, `PackStore` version gating, SHA-256 verification, and binary swap.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use rune::tok::TextStyle;
use rune::{
    AppHandle, Color, Cursor, El, Shadow, Spring, SpringPair, Transition, col, el, icon, row, text,
};
use shiv_api::{
    ASSET_ORIGINS, Client, Release, UPDATE_PUBLIC_KEY, asset_signature, latest_release,
    release_json, tag_is_at_least, tag_is_newer, verify_release_signature,
};
use shiv_app::pack_store::PackStore;
use shiv_app::runtime::{open_system_link, spawn_open_link, spawn_worker};
use shiv_app::update_target::{ManagedChannel, Target, asset_for, detect_target};

use crate::i18n;
use crate::icons;
use crate::theme::{Palette, mix_color};

const VERSION: &str = env!("CARGO_PKG_VERSION");
const USER_AGENT: &str = concat!("shiv/", env!("CARGO_PKG_VERSION"));
pub(crate) const RELEASES_URL: &str = "https://github.com/baxter-society/shiv/releases/latest";
pub(crate) const RELEASES_TAG_BASE: &str = "https://github.com/baxter-society/shiv/releases/tag/";
const DOWNLOADS_BASE: &str = "https://github.com";

/// Builds a GitHub release notes URL for `tag`, falling back to [`RELEASES_URL`] on malformed tags.
pub(crate) fn release_notes_url(tag: &str) -> String {
    let valid = !tag.is_empty()
        && tag.len() <= 64
        && !tag.contains("..")
        && tag
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'));
    if valid {
        format!("{RELEASES_TAG_BASE}{tag}")
    } else {
        RELEASES_URL.to_owned()
    }
}

fn display_version(tag: &str) -> &str {
    tag.strip_prefix('v').unwrap_or(tag)
}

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

    pub(crate) fn target_note(&self) -> Option<&'static str> {
        match &self.target {
            Target::Managed(ManagedChannel::Nix) => Some(i18n::updater_managed_nix()),
            Target::Managed(ManagedChannel::Flatpak) => Some(i18n::updater_managed_flatpak()),
            Target::Managed(ManagedChannel::Distro) => Some(i18n::updater_managed_distro()),
            Target::Dev => Some(i18n::updater_dev_build()),
            Target::Swap(_) | Target::Installer => None,
        }
    }

    pub(crate) fn toast_summary(&self, tag: &str, can_apply: bool) -> String {
        let ver = display_version(tag);
        match (&self.target, can_apply) {
            (Target::Managed(ManagedChannel::Nix), _) => i18n::updates_toast_nix(ver),
            (Target::Managed(ManagedChannel::Flatpak), _) => i18n::updates_toast_flatpak(ver),
            (Target::Managed(ManagedChannel::Distro), _) => i18n::updates_toast_distro(ver),
            (Target::Dev, _) => i18n::updates_toast_dev(ver),
            (Target::Swap(_) | Target::Installer, true) => i18n::updates_toast_self_update(ver),
            (Target::Swap(_) | Target::Installer, false) => i18n::updates_toast_standalone(ver),
        }
    }

    pub(crate) fn seed_available_for_scene(&mut self, target: Target, tag: &str) {
        self.target = target;
        let can_apply = self.can_self_update();
        self.latest_release = None;
        self.status = UpdateStatus::Available {
            tag: tag.to_owned(),
            url: release_notes_url(tag),
            can_apply,
        };
    }
}

pub(crate) struct ToastHooks<S: 'static> {
    pub(crate) open_updates: fn(&mut S),
    pub(crate) dismiss: fn(&mut S, String),
}

impl<S: 'static> Clone for ToastHooks<S> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<S: 'static> Copy for ToastHooks<S> {}

fn toast_header_row<S: 'static>(
    summary: String,
    dismiss_tag: String,
    dismiss_cb: fn(&mut S, String),
    p: &Palette,
) -> El {
    row()
        .w_full()
        .gap(10.0)
        .center_y()
        .child(
            el().size(7.0, 7.0)
                .radius(3.5)
                .fill(p.accent)
                .box_shadow(Shadow {
                    x: 0.0,
                    y: 0.0,
                    blur: 8.0,
                    spread: 0.0,
                    color: p.accent.alpha(0.6),
                    inset: false,
                }),
        )
        .child(
            text(summary)
                .font(TextStyle::new(12.5, 500.0))
                .color(p.text)
                .wrap()
                .grow(1.0)
                .min_w(0.0)
                .shrink(),
        )
        .child(
            el().key("toast-update-dismiss")
                .role("button")
                .label(i18n::updates_toast_dismiss())
                .help(i18n::updates_toast_dismiss())
                .size(24.0, 24.0)
                .center()
                .radius(8.0)
                .cursor(Cursor::Pointer)
                .hover_fill(p.pill_hover)
                .preserve_focus_on_press(true)
                .child(icon(&icons::CLOSE, 13.0).color(p.text_muted))
                .on_press(move |s: &mut S| dismiss_cb(s, dismiss_tag.clone())),
        )
}

fn toast_action_row<S: 'static>(notes_url: String, open_cb: fn(&mut S), p: &Palette) -> El {
    let accent_hi = mix_color(p.accent, Color::WHITE, if p.is_dark { 0.16 } else { 0.08 });
    row()
        .pl(17.0)
        .gap(8.0)
        .center_y()
        .child(
            row()
                .key("toast-update-whats-new")
                .role("button")
                .label(i18n::updates_toast_whats_new())
                .h(28.0)
                .px(14.0)
                .center()
                .radius(14.0)
                .continuous_corners()
                .cursor(Cursor::Pointer)
                .preserve_focus_on_press(true)
                .linear_gradient(1.9, [(0.0, accent_hi), (1.0, p.accent)])
                .hover_fill(accent_hi)
                .box_shadow(Shadow {
                    x: 0.0,
                    y: 4.0,
                    blur: 14.0,
                    spread: 0.0,
                    color: p.accent.alpha(0.30),
                    inset: false,
                })
                .box_shadow(Shadow {
                    x: 0.0,
                    y: 1.0,
                    blur: 0.0,
                    spread: 0.0,
                    color: Color::WHITE.alpha(0.28),
                    inset: true,
                })
                .child(
                    text(i18n::updates_toast_whats_new())
                        .font(TextStyle::new(12.0, 600.0))
                        .color(p.accent_fg),
                )
                .on_press(move |_: &mut S| {
                    spawn_open_link(
                        "shiv-rune-whats-new",
                        notes_url.clone(),
                        Arc::new(open_system_link),
                        |_| {},
                    );
                }),
        )
        .child(
            row()
                .key("toast-update-open")
                .role("button")
                .label(i18n::updates_toast_open_updates())
                .h(28.0)
                .px(14.0)
                .center()
                .radius(14.0)
                .continuous_corners()
                .cursor(Cursor::Pointer)
                .preserve_focus_on_press(true)
                .fill(p.pill)
                .border(1.0, p.border_strong.alpha(0.75))
                .hover_fill(p.pill_hover)
                .child(
                    text(i18n::updates_toast_open_updates())
                        .font(TextStyle::new(12.0, 600.0))
                        .color(p.text),
                )
                .on_press(move |s: &mut S| open_cb(s)),
        )
}

/// Non-blocking floating update toast inspired by `rex-rune`, dismissed per release tag.
pub(crate) fn toast_card<S: 'static>(
    updater: &UpdaterState,
    dismissed_tag: Option<&str>,
    top_offset: f32,
    p: &Palette,
    hooks: ToastHooks<S>,
) -> Option<El> {
    let UpdateStatus::Available {
        tag,
        url,
        can_apply,
    } = &updater.status
    else {
        return None;
    };
    if dismissed_tag == Some(tag.as_str()) {
        return None;
    }

    let summary = updater.toast_summary(tag, *can_apply);
    let (border_top, border_bottom) = if p.is_dark {
        (Color::WHITE.alpha(0.14), Color::WHITE.alpha(0.05))
    } else {
        (p.border_strong.alpha(0.85), p.border.alpha(0.75))
    };

    Some(
        col()
            .key("toast-update")
            .role("status")
            .w(356.0)
            .pin(None, Some(top_offset), Some(14.0), None)
            .pl(14.0)
            .pr(10.0)
            .py(12.0)
            .gap(10.0)
            .radius(14.0)
            .continuous_corners()
            .fill(p.surface_raised.alpha(if p.is_dark { 0.96 } else { 0.98 }))
            .border_gradient(1.0, border_top, border_bottom)
            .box_shadow(Shadow {
                x: 0.0,
                y: 18.0,
                blur: 44.0,
                spread: 0.0,
                color: Color::BLACK.alpha(if p.is_dark { 0.55 } else { 0.18 }),
                inset: false,
            })
            .box_shadow(Shadow {
                x: 0.0,
                y: 2.0,
                blur: 8.0,
                spread: 0.0,
                color: Color::BLACK.alpha(if p.is_dark { 0.32 } else { 0.08 }),
                inset: false,
            })
            .transition(Transition::scale(0.96).springs(SpringPair::new(
                Spring::new(0.18, 0.12),
                Spring::new(0.12, 0.0),
            )))
            .preserve_focus_on_press(true)
            .child(toast_header_row(summary, tag.clone(), hooks.dismiss, p))
            .child(toast_action_row(url.clone(), hooks.open_updates, p)),
    )
}

pub(crate) fn check_for_updates<S: 'static>(
    s: &mut S,
    silent: bool,
    pack_store: Arc<PackStore>,
    lens: fn(&mut S) -> &mut UpdaterState,
    on_manual_available: Option<fn(&mut S, &str)>,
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

    spawn_worker(
        "shiv-rune-update",
        move || {
            let rel =
                latest_release(|url| release_json(url, USER_AGENT)).map_err(|e| e.to_string())?;
            Ok::<Release, String>(rel)
        },
        move |res| {
            handle.update(move |app, _| {
                let mut available_tag = None;
                {
                    let up = lens(app);
                    match res {
                        Ok(Ok(rel)) => {
                            pack_store.set_latest_release(Some(rel.tag.clone()));
                            let _ = tag_is_at_least(VERSION, VERSION);
                            if tag_is_newer(&rel.tag, VERSION) {
                                available_tag = Some(rel.tag.clone());
                                up.status = UpdateStatus::Available {
                                    url: release_notes_url(&rel.tag),
                                    tag: rel.tag.clone(),
                                    can_apply,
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
                }
                if !silent
                    && let Some(tag) = available_tag
                    && let Some(cb) = on_manual_available
                {
                    cb(app, &tag);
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
            rune::shutdown_gpu();
            std::process::exit(0);
        }
        Target::Managed(_) | Target::Dev => Ok(None),
    }
}

/// Worker body: downloads, verifies, and applies a self-update in the background.
fn apply_self_update_blocking<S: 'static>(
    asset_name: &str,
    bin_url: &str,
    sig_url: &str,
    target: Target,
    lens: fn(&mut S) -> &mut UpdaterState,
    handle: &AppHandle<S>,
) -> Result<Option<PathBuf>, String> {
    let signature = asset_signature(sig_url).map_err(|e| e.to_string())?;
    let client = Client::new(DOWNLOADS_BASE);
    let cancel = AtomicBool::new(false);
    let allowed: Vec<String> = ASSET_ORIGINS.iter().map(|s| (*s).to_owned()).collect();
    let temp_dir = tempfile::tempdir().map_err(|e| e.to_string())?;
    let staged = temp_dir.path().join(asset_name);

    let prog_handle = handle.clone();
    let mut last_pct: Option<u8> = None;
    let mut last_emit: Option<Instant> = None;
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
                    if last_pct == Some(pct)
                        && done < tot
                        && last_emit.is_some_and(|t| t.elapsed() < Duration::from_millis(100))
                    {
                        return;
                    }
                    last_pct = Some(pct);
                    last_emit = Some(Instant::now());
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

    verify_release_signature(UPDATE_PUBLIC_KEY, &signature, &staged)
        .map_err(|e| i18n::updater_signature_invalid(&e.to_string()))?;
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
    let sig_name = format!("{asset_name}.minisig");
    let Some(bin_asset) = rel.asset(&asset_name) else {
        st.status = UpdateStatus::Error(i18n::updater_asset_missing(&asset_name));
        return;
    };
    let Some(sig_asset) = rel.asset(&sig_name) else {
        st.status = UpdateStatus::Error(i18n::updater_signature_missing(&sig_name));
        return;
    };

    let bin_url = bin_asset.url.clone();
    let sig_url = sig_asset.url.clone();
    let target = st.target.clone();
    let done_tag = rel.tag.clone();
    let ui_handle = handle.clone();
    st.status = UpdateStatus::Downloading {
        tag: done_tag.clone(),
        progress_pct: 0,
    };

    spawn_worker(
        "shiv-rune-self-update",
        move || apply_self_update_blocking(&asset_name, &bin_url, &sig_url, target, lens, &handle),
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
            rune::shutdown_gpu();
            std::process::exit(0);
        },
        |_| {},
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn release_notes_url_accepts_valid_tags_and_rejects_malformed() {
        assert_eq!(
            release_notes_url("v0.19.0"),
            "https://github.com/baxter-society/shiv/releases/tag/v0.19.0"
        );
        assert_eq!(
            release_notes_url("0.19.0"),
            "https://github.com/baxter-society/shiv/releases/tag/0.19.0"
        );
        assert_eq!(
            release_notes_url("v1.2.3-rc_1"),
            "https://github.com/baxter-society/shiv/releases/tag/v1.2.3-rc_1"
        );

        let long_tag = "v".to_owned() + &"1".repeat(64);
        for bad in [
            "",
            "../evil",
            "v1?a=b",
            "v1#frag",
            "v1/x",
            "v1 2",
            long_tag.as_str(),
        ] {
            assert_eq!(release_notes_url(bad), RELEASES_URL, "bad tag: {bad:?}");
        }
    }

    #[test]
    fn toast_summary_and_target_note_cover_every_channel() {
        let _i18n_guard = crate::tests::lock_i18n();
        i18n::apply_locale(i18n::LangPref::Fixed("en"));

        let mut st = UpdaterState::new();
        for (target, expected_note, expected_substr) in [
            (
                Target::Managed(ManagedChannel::Nix),
                Some(i18n::updater_managed_nix()),
                "nix flake update shiv",
            ),
            (
                Target::Managed(ManagedChannel::Flatpak),
                Some(i18n::updater_managed_flatpak()),
                "flatpak update",
            ),
            (
                Target::Managed(ManagedChannel::Distro),
                Some(i18n::updater_managed_distro()),
                "package manager",
            ),
            (Target::Dev, Some(i18n::updater_dev_build()), "cargo"),
        ] {
            st.seed_available_for_scene(target, "v0.19.0");
            assert_eq!(st.target_note(), expected_note);
            let summary = st.toast_summary("v0.19.0", false);
            assert!(summary.contains("0.19.0"));
            assert!(!summary.contains("{{"));
            assert!(summary.contains(expected_substr), "{summary}");
        }

        let appimage_swap = Target::Swap(PathBuf::from("/opt/Shiv.AppImage"));
        st.seed_available_for_scene(appimage_swap, "v0.19.0");
        assert_eq!(st.target_note(), None);
        let summary_apply = st.toast_summary("v0.19.0", st.can_self_update());
        assert!(summary_apply.contains("0.19.0"));
        assert!(!summary_apply.contains("{{"));

        let loose_swap = Target::Swap(PathBuf::from("/opt/shiv"));
        st.seed_available_for_scene(loose_swap, "v0.19.0");
        assert_eq!(st.target_note(), None);
        let summary_standalone = st.toast_summary("v0.19.0", false);
        assert!(summary_standalone.contains("0.19.0"));
        assert!(!summary_standalone.contains("{{"));

        st.seed_available_for_scene(Target::Installer, "v0.19.0");
        assert_eq!(st.target_note(), None);
        let summary_installer = st.toast_summary("v0.19.0", true);
        assert!(summary_installer.contains("0.19.0"));
        assert!(summary_installer.contains("Settings"));
    }
}
