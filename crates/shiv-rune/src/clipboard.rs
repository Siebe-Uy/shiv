//! Explicit paste-driven (`Ctrl+V` / `Cmd+V`) clipboard inspection (`arboard`) to route
//! GameBanana, Deadlocker, `.json` custom registry, direct download URLs, and local `.vpk`/archive paths.

use std::path::PathBuf;

use arboard::Clipboard;
use rune::AppHandle;
use shiv_api::DeadlockerClient;
use shiv_app::link_target::{self, ClipboardTarget};
use shiv_app::runtime::spawn_worker;
use shiv_core::complock;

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
            let target = link_target::classify_clipboard(trimmed)?;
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

fn resolve_target(target: ClipboardTarget) -> Option<ResolvedClipboard> {
    match target {
        ClipboardTarget::DeadlockerPage { slug } => {
            let url = DeadlockerClient::default().mod_link(&slug).ok()?;
            let inner = link_target::classify_clipboard(&url)?;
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
            let mut board = Clipboard::new().map_err(|e| e.to_string())?;
            board.set_text(text).map_err(|e| e.to_string())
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
