//! Self-updater: release checks, `PackStore` version gating, SHA-256 verification, and binary swap.

use rune::time::Instant;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use rune::tok::TextStyle;
use rune::{
    AppHandle, Color, Cursor, El, Shadow, Spring, SpringPair, Transition, col, el, icon, row, text,
};
#[cfg(not(target_arch = "wasm32"))]
use shiv_api::{
    ASSET_ORIGINS, Client, ReleaseCheck, UPDATE_PUBLIC_KEY, asset_signature, latest_release_cached,
    release_json_conditional, verify_release_signature,
};
use shiv_api::{Release, tag_is_at_least, tag_is_newer};
use shiv_app::pack_store::PackStore;
use shiv_app::runtime::{open_system_link, spawn_open_link, spawn_worker};
use shiv_app::update_target::{
    ManagedChannel, Target, asset_for, detect_target, launch_installer, launch_updated_exe,
    swap_binary_with_retries,
};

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
    Verifying {
        tag: String,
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
    last_etag: Option<String>,
    check_attempt: u64,
    apply_attempt: u64,
    cancel_download: Option<Arc<AtomicBool>>,
    last_check_at: Option<Instant>,
}

impl UpdaterState {
    pub(crate) fn new() -> Self {
        Self {
            status: UpdateStatus::Idle,
            latest_release: None,
            target: detect_target(),
            last_etag: None,
            check_attempt: 0,
            apply_attempt: 0,
            cancel_download: None,
            last_check_at: None,
        }
    }

    pub(crate) fn periodic_check_due(&self, interval: Duration) -> bool {
        !matches!(self.target, Target::Dev)
            && !matches!(
                self.status,
                UpdateStatus::Checking
                    | UpdateStatus::Downloading { .. }
                    | UpdateStatus::Verifying { .. }
                    | UpdateStatus::ReadyToRestart { .. }
            )
            && self.last_check_at.is_some_and(|t| t.elapsed() >= interval)
    }

    pub(crate) fn cancel_apply(&mut self) {
        if let Some(flag) = self.cancel_download.take() {
            flag.store(true, Ordering::Relaxed);
        }
        self.apply_attempt = self.apply_attempt.wrapping_add(1);
        if let Some(rel) = self.latest_release.as_deref()
            && tag_is_newer(&rel.tag, VERSION)
        {
            self.status = UpdateStatus::Available {
                tag: rel.tag.clone(),
                url: release_notes_url(&rel.tag),
                can_apply: self.can_self_update(),
            };
        } else {
            self.status = UpdateStatus::Idle;
        }
    }

    pub(crate) fn latest_release(&self) -> Option<&Release> {
        self.latest_release.as_deref()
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

fn apply_release_result(
    up: &mut UpdaterState,
    rel: &Release,
    can_apply: bool,
    silent: bool,
) -> Option<String> {
    let _ = tag_is_at_least(VERSION, VERSION);
    if tag_is_newer(&rel.tag, VERSION) {
        up.status = UpdateStatus::Available {
            url: release_notes_url(&rel.tag),
            tag: rel.tag.clone(),
            can_apply,
        };
        Some(rel.tag.clone())
    } else if !silent {
        up.status = UpdateStatus::UpToDate(VERSION.to_owned());
        None
    } else {
        up.status = UpdateStatus::Idle;
        None
    }
}

#[cfg(target_arch = "wasm32")]
pub(crate) fn check_for_updates<S: 'static>(
    _s: &mut S,
    _silent: bool,
    _pack_store: Arc<PackStore>,
    _lens: fn(&mut S) -> &mut UpdaterState,
    _on_manual_available: Option<fn(&mut S, &str)>,
    _handle: Option<AppHandle<S>>,
) {
}

#[cfg(not(target_arch = "wasm32"))]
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
        UpdateStatus::Checking | UpdateStatus::Downloading { .. } | UpdateStatus::Verifying { .. }
    ) {
        return;
    }
    if matches!(st.target, Target::Dev) && silent {
        return;
    }
    st.check_attempt = st.check_attempt.wrapping_add(1);
    st.last_check_at = Some(Instant::now());
    let attempt = st.check_attempt;
    let etag = st.last_etag.clone();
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
            latest_release_cached(etag.as_deref(), |url, et| {
                release_json_conditional(url, USER_AGENT, et)
            })
            .map_err(|e| e.to_string())
        },
        move |res| {
            handle.update(move |app, _| {
                let mut available_tag = None;
                {
                    let up = lens(app);
                    if up.check_attempt != attempt {
                        return;
                    }
                    match res {
                        Ok(Ok(ReleaseCheck::Modified { release, etag })) => {
                            pack_store.set_latest_release(Some(release.tag.clone()));
                            up.last_etag = etag;
                            available_tag = apply_release_result(up, &release, can_apply, silent);
                            up.latest_release = Some(Arc::new(release));
                        }
                        Ok(Ok(ReleaseCheck::NotModified)) => {
                            if let Some(rel) = up.latest_release.clone() {
                                available_tag = apply_release_result(up, &rel, can_apply, silent);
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
            swap_binary_with_retries(staged, &exe_path).map_err(|e| e.to_string())?;
            Ok(Some(exe_path))
        }
        Target::Installer => {
            launch_installer(staged, asset_name).map_err(|e| e.to_string())?;
            rune::shutdown_gpu();
            std::process::exit(0);
        }
        Target::Managed(_) | Target::Dev => Ok(None),
    }
}

/// Worker body: downloads, verifies, and applies a self-update in the background.
#[allow(
    clippy::too_many_arguments,
    reason = "update worker carries asset metadata, target, cancellation flag, attempt fence, and UI handle"
)]
#[cfg(not(target_arch = "wasm32"))]
fn apply_self_update_blocking<S: 'static>(
    tag: &str,
    asset_name: &str,
    bin_url: &str,
    sig_url: &str,
    target: Target,
    cancel: &Arc<AtomicBool>,
    attempt: u64,
    lens: fn(&mut S) -> &mut UpdaterState,
    handle: &AppHandle<S>,
) -> Result<Option<PathBuf>, String> {
    let signature = asset_signature(sig_url).map_err(|e| e.to_string())?;
    let client = Client::new(DOWNLOADS_BASE);
    let allowed: Vec<String> = ASSET_ORIGINS.iter().map(|s| (*s).to_owned()).collect();
    let temp_dir = tempfile::tempdir().map_err(|e| e.to_string())?;
    let staged = temp_dir.path().join(asset_name);

    let prog_handle = handle.clone();
    let prog_cancel = Arc::clone(cancel);
    let mut last_pct: Option<u8> = None;
    let mut last_emit: Option<Instant> = None;
    client
        .fetch_cancellable(
            bin_url,
            &staged,
            cancel.as_ref(),
            move |done, total| {
                if prog_cancel.load(Ordering::Relaxed) {
                    return;
                }
                if let Some(tot) = total
                    && tot > 0
                {
                    #[allow(
                        clippy::cast_possible_truncation,
                        clippy::cast_precision_loss,
                        clippy::cast_sign_loss,
                        reason = "update download progress percentage rounded and clamped to 0.0..=100.0"
                    )]
                    let pct = ((done as f64 / tot as f64) * 100.0)
                        .round()
                        .clamp(0.0, 100.0) as u8;
                    if last_pct == Some(pct)
                        && done < tot
                        && last_emit.is_some_and(|t| t.elapsed() < Duration::from_millis(100))
                    {
                        return;
                    }
                    last_pct = Some(pct);
                    last_emit = Some(Instant::now());
                    prog_handle.update(move |app, _| {
                        let up = lens(app);
                        if up.apply_attempt == attempt
                            && let UpdateStatus::Downloading { progress_pct, .. } = &mut up.status
                        {
                            *progress_pct = pct;
                        }
                    });
                }
            },
            Some(&allowed),
        )
        .map_err(|e| e.to_string())?;

    if cancel.load(Ordering::Relaxed) {
        return Ok(None);
    }

    let verify_handle = handle.clone();
    let verify_tag = tag.to_owned();
    verify_handle.update(move |app, _| {
        let up = lens(app);
        if up.apply_attempt == attempt {
            up.status = UpdateStatus::Verifying { tag: verify_tag };
        }
    });

    verify_release_signature(UPDATE_PUBLIC_KEY, &signature, &staged)
        .map_err(|e| i18n::updater_signature_invalid(&e.to_string()))?;
    install_staged_update(&staged, asset_name, target)
}

#[cfg(target_arch = "wasm32")]
pub(crate) fn start_apply<S: 'static>(
    _s: &mut S,
    _lens: fn(&mut S) -> &mut UpdaterState,
    _handle: Option<AppHandle<S>>,
) {
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn start_apply<S: 'static>(
    s: &mut S,
    lens: fn(&mut S) -> &mut UpdaterState,
    handle: Option<AppHandle<S>>,
) {
    let st = lens(s);
    if matches!(
        st.status,
        UpdateStatus::Downloading { .. } | UpdateStatus::Verifying { .. }
    ) {
        return;
    }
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
    let cancel = Arc::new(AtomicBool::new(false));
    let worker_cancel = Arc::clone(&cancel);
    st.apply_attempt = st.apply_attempt.wrapping_add(1);
    let attempt = st.apply_attempt;
    st.cancel_download = Some(cancel);
    st.status = UpdateStatus::Downloading {
        tag: done_tag.clone(),
        progress_pct: 0,
    };

    spawn_worker(
        "shiv-rune-self-update",
        move || {
            apply_self_update_blocking(
                &done_tag,
                &asset_name,
                &bin_url,
                &sig_url,
                target,
                &worker_cancel,
                attempt,
                lens,
                &handle,
            )
        },
        move |res| {
            let finish_tag = rel.tag.clone();
            ui_handle.update(move |app, _| {
                let up = lens(app);
                if up.apply_attempt != attempt {
                    return;
                }
                up.cancel_download = None;
                match res {
                    Ok(Ok(Some(exe))) => {
                        up.status = UpdateStatus::ReadyToRestart {
                            tag: finish_tag,
                            exe,
                        };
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
            let _ = launch_updated_exe(&exe);
            rune::shutdown_gpu();
            std::process::exit(0);
        },
        |_| {},
    );
}
