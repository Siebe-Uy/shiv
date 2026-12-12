//! Explicit paste-driven (`Ctrl+V` / `Cmd+V`) clipboard inspection (`arboard`) to route
//! GameBanana, Deadlocker, `.json` custom registry, direct download URLs, and local `.vpk`/archive paths.

use std::path::PathBuf;

#[cfg(not(target_arch = "wasm32"))]
use arboard::Clipboard;
use rune::{AppHandle, TextEdit};
#[cfg(not(target_arch = "wasm32"))]
use shiv_api::DeadlockerClient;
use shiv_app::link_target::{self, ClipboardTarget, LinkTarget};
use shiv_app::runtime::spawn_worker;
use shiv_app::source_filter::SourceKey;
use shiv_core::complock;

use crate::browse::LoadStatus;
use crate::{Screen, browse, browse_hooks, i18n, profiles, profiles_hooks};

/// Prevents overlapping clipboard worker reads when paste is pressed repeatedly.
#[derive(Default)]
pub(crate) struct ClipboardState {
    in_flight: bool,
}

/// Classified clipboard payload enriched with off-thread filesystem hints when applicable.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ResolvedClipboard {
    pub(crate) target: ClipboardTarget,
    pub(crate) local_suggested_name: Option<String>,
}

#[cfg(target_arch = "wasm32")]
pub(crate) fn trigger_paste<S: 'static>(
    _s: &mut S,
    _lens: fn(&mut S) -> &mut ClipboardState,
    _handle: Option<AppHandle<S>>,
    _open_target: fn(&mut S, ResolvedClipboard),
) {
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn trigger_paste<S: 'static>(
    s: &mut S,
    lens: fn(&mut S) -> &mut ClipboardState,
    handle: Option<AppHandle<S>>,
    open_target: fn(&mut S, ResolvedClipboard),
) {
    let st = lens(s);
    if st.in_flight {
        return;
    }
    let Some(handle) = handle else {
        return;
    };
    st.in_flight = true;

    spawn_worker(
        "shiv-rune-clipboard",
        move || -> Option<ResolvedClipboard> {
            let mut board = Clipboard::new().ok()?;
            let text = board.get_text().ok()?;
            let trimmed = text.trim();
            let target = crate::clipboard::link_target::classify_clipboard(trimmed)?;
            resolve_target(target)
        },
        move |res| {
            handle.update(move |app, _| {
                lens(app).in_flight = false;
                if let Ok(Some(resolved)) = res {
                    open_target(app, resolved);
                }
            });
        },
    );
}

fn expand_home(path: &str) -> PathBuf {
    if let Some(rest) = path.strip_prefix("~/")
        && let Ok(home) = std::env::var("HOME")
    {
        return PathBuf::from(home).join(rest);
    }
    PathBuf::from(path)
}

#[cfg(not(target_arch = "wasm32"))]
fn resolve_target(target: ClipboardTarget) -> Option<ResolvedClipboard> {
    match target {
        ClipboardTarget::DeadlockerPage { slug } => {
            let url = DeadlockerClient::default().mod_link(&slug).ok()?;
            let inner = crate::clipboard::link_target::classify_clipboard(&url)?;
            resolve_target(inner)
        }
        ClipboardTarget::LocalModFile { path } => {
            let expanded = expand_home(&path);
            if !expanded.is_file() {
                return None;
            }
            let suggested = if expanded
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("vpk"))
            {
                complock::detect_builder_pak(&expanded, None).map(|b| b.display_name().to_owned())
            } else {
                None
            };
            Some(ResolvedClipboard {
                target: ClipboardTarget::LocalModFile {
                    path: expanded.display().to_string(),
                },
                local_suggested_name: suggested,
            })
        }
        other => Some(ResolvedClipboard {
            target: other,
            local_suggested_name: None,
        }),
    }
}

/// Write `text` to the OS clipboard on a background worker thread.
pub(crate) fn copy_text<S: 'static>(
    text: String,
    handle: Option<AppHandle<S>>,
    on_done: impl FnOnce(&mut S, Result<(), String>) + Send + 'static,
) {
    let Some(handle) = handle else {
        return;
    };
    spawn_worker(
        "shiv-rune-clip-copy",
        move || -> Result<(), String> {
            #[cfg(target_arch = "wasm32")]
            {
                let _ = text;
                Ok(())
            }
            #[cfg(not(target_arch = "wasm32"))]
            {
                let mut board = Clipboard::new().map_err(|e| e.to_string())?;
                board.set_text(text).map_err(|e| e.to_string())
            }
        },
        move |res| {
            let flattened = match res {
                Ok(Ok(())) => Ok(()),
                Ok(Err(e)) | Err(e) => Err(e),
            };
            handle.update(move |app, _| on_done(app, flattened));
        },
    );
}

impl crate::State {
    pub(crate) fn flush_pending_clipboard(&mut self) {
        if self.browse.status == LoadStatus::Loading {
            return;
        }
        if let Some(pending) = self.pending_clipboard.take() {
            self.open_clipboard_target(pending);
        }
        if let Some(uri) = self.pending_uri.take() {
            self.handle_incoming_uri(uri);
        }
    }

    pub(crate) fn handle_incoming_uri(&mut self, uri: String) {
        if !self.boot.is_sample() && self.browse.status == LoadStatus::Loading {
            self.pending_uri = Some(uri);
            return;
        }
        match link_target::classify(&uri) {
            Ok(Some(LinkTarget::ManagerInstall {
                archive_url,
                audio,
                mod_id,
            })) => {
                if let Some(ref remote_id) = mod_id
                    && let Some(id) = self
                        .browse
                        .bundle
                        .mods
                        .iter()
                        .find(|m| m.remote_id == *remote_id && m.is_audio == audio)
                        .map(|m| m.id.clone())
                {
                    self.open_browse_mod(&id);
                    browse::start_install(self, id, browse_hooks());
                    return;
                }
                self.installed.open_local_modal(&archive_url, "");
                self.set_screen(Screen::Installed);
            }
            Ok(Some(LinkTarget::GameBananaPage { audio, remote_id })) => {
                self.open_clipboard_target(ResolvedClipboard {
                    target: ClipboardTarget::GameBananaPage { audio, remote_id },
                    local_suggested_name: None,
                });
            }
            Ok(Some(LinkTarget::GameBananaCollection { id })) => {
                self.open_clipboard_target(ResolvedClipboard {
                    target: ClipboardTarget::GameBananaCollection { id },
                    local_suggested_name: None,
                });
            }
            Ok(Some(LinkTarget::DeadlockerPage { slug })) => {
                self.open_clipboard_target(ResolvedClipboard {
                    target: ClipboardTarget::DeadlockerPage { slug },
                    local_suggested_name: None,
                });
            }
            Ok(Some(LinkTarget::Download { url })) => {
                self.installed.open_local_modal(&url, "");
                self.set_screen(Screen::Installed);
            }
            Ok(None) | Err(_) => {}
        }
    }

    fn open_profiles_share_import(&mut self, input: &str) {
        self.set_screen(Screen::Profiles);
        self.profiles.open_import_modal();
        if let Some(m) = self.profiles.import_modal_mut() {
            m.tab = profiles::ImportTab::ShareCode;
            m.share_code_input = TextEdit::new(input);
        }
        profiles::worker::fetch_share_code(self, profiles_hooks());
    }

    pub(crate) fn open_clipboard_target(&mut self, resolved: ResolvedClipboard) {
        let ResolvedClipboard {
            target,
            local_suggested_name,
        } = resolved;
        match target {
            ClipboardTarget::GameBananaPage { audio, remote_id } => {
                if let Some(id) = self
                    .browse
                    .bundle
                    .mods
                    .iter()
                    .find(|m| m.remote_id == remote_id && m.is_audio == audio)
                    .map(|m| m.id.clone())
                {
                    self.open_browse_mod(&id);
                } else if !self.boot.is_sample() && self.browse.status == LoadStatus::Loading {
                    self.pending_clipboard = Some(ResolvedClipboard {
                        target: ClipboardTarget::GameBananaPage { audio, remote_id },
                        local_suggested_name,
                    });
                } else {
                    let seg = if audio { "sounds" } else { "mods" };
                    let url = format!("https://gamebanana.com/{seg}/{remote_id}");
                    self.installed
                        .open_local_modal(&url, i18n::installed_clipboard_linked_mod());
                    self.set_screen(Screen::Installed);
                }
            }
            ClipboardTarget::DeadlockerPage { slug } => {
                let url = format!("https://deadlocker.net/mods/{slug}");
                self.installed
                    .open_local_modal(&url, i18n::installed_clipboard_deadlocker_mod());
                self.set_screen(Screen::Installed);
            }
            ClipboardTarget::RegistryDescriptor { url } => {
                self.browse.close_detail();
                self.browse.open_registries();
                self.settings_ui.add_source_input = TextEdit::new(&url);
                self.set_screen(Screen::Browse);
                self.review_custom_source();
            }
            ClipboardTarget::DirectDownload { url } => {
                self.installed.open_local_modal(&url, "");
                self.set_screen(Screen::Installed);
            }
            ClipboardTarget::LocalModFile { path } => {
                self.installed
                    .open_local_modal(&path, local_suggested_name.as_deref().unwrap_or(""));
                self.set_screen(Screen::Installed);
            }
            ClipboardTarget::GameBananaCollection { id } => {
                let url = format!("https://gamebanana.com/collections/{id}");
                self.open_profiles_share_import(&url);
            }
            ClipboardTarget::GrimoireShareCode { code } => {
                self.open_profiles_share_import(&code);
            }
            ClipboardTarget::WebUrl { url } => {
                let needle = url.trim().trim_end_matches('/');
                if let Some(id) = self
                    .browse
                    .bundle
                    .mods
                    .iter()
                    .find(|m| {
                        m.remote_url
                            .as_deref()
                            .is_some_and(|r| r.trim().trim_end_matches('/') == needle)
                    })
                    .map(|m| m.id.clone())
                {
                    self.open_browse_mod(&id);
                    return;
                }
                let url_origin = shiv_api::origin_of(&url);
                if let Some(src) = self.settings_ui.saved_sources.iter().find(|src| {
                    src.descriptor_url.trim().trim_end_matches('/') == needle
                        || url_origin.as_deref() == Some(src.origin.trim().trim_end_matches('/'))
                }) {
                    let key = SourceKey::Added {
                        origin: src.origin.clone(),
                        source_id: src.source_id.clone(),
                    };
                    self.set_browse_source(key);
                    self.browse.close_detail();
                    self.set_screen(Screen::Browse);
                    return;
                }
                if !self.boot.is_sample() && self.browse.status == LoadStatus::Loading {
                    self.pending_clipboard = Some(ResolvedClipboard {
                        target: ClipboardTarget::WebUrl { url },
                        local_suggested_name,
                    });
                }
            }
        }
    }
}
