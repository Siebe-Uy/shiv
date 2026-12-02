//! Focus- and paste-driven (`Ctrl+V` / `Cmd+V`) clipboard inspection (`arboard`) to route
//! GameBanana, Deadlocker, custom registry, direct download URLs, and local `.vpk`/archive paths.

use std::path::PathBuf;

use arboard::Clipboard;
use rune::AppHandle;
use shiv_api::DeadlockerClient;
use shiv_app::link_target::{self, ClipboardTarget};
use shiv_app::runtime::spawn_worker;
use shiv_core::complock;

/// Tracks last seen clipboard text so regaining focus doesn't re-open the same item repeatedly.
#[derive(Default)]
pub(crate) struct ClipboardState {
    last_checked: Option<String>,
    in_flight: bool,
}

/// Classified clipboard payload enriched with off-thread filesystem hints when applicable.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ResolvedClipboard {
    pub(crate) target: ClipboardTarget,
    pub(crate) local_suggested_name: Option<String>,
}

pub(crate) fn on_window_focus<S: 'static>(
    s: &mut S,
    focused: bool,
    modal_open: bool,
    lens: fn(&mut S) -> &mut ClipboardState,
    handle: Option<AppHandle<S>>,
    open_target: fn(&mut S, ResolvedClipboard),
) {
    if !focused || modal_open {
        return;
    }
    inspect_clipboard(s, true, lens, handle, open_target);
}

pub(crate) fn trigger_paste<S: 'static>(
    s: &mut S,
    modal_open: bool,
    lens: fn(&mut S) -> &mut ClipboardState,
    handle: Option<AppHandle<S>>,
    open_target: fn(&mut S, ResolvedClipboard),
) {
    if modal_open {
        return;
    }
    inspect_clipboard(s, false, lens, handle, open_target);
}

fn inspect_clipboard<S: 'static>(
    s: &mut S,
    dedupe: bool,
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
    let last_seen = dedupe.then(|| st.last_checked.clone()).flatten();
    st.in_flight = true;

    spawn_worker(
        "shiv-rune-clipboard",
        move || -> Option<(String, ResolvedClipboard)> {
            let mut board = Clipboard::new().ok()?;
            let text = board.get_text().ok()?;
            let trimmed = text.trim().to_owned();
            if last_seen.as_deref() == Some(trimmed.as_str()) {
                return None;
            }
            let target = link_target::classify_clipboard(&trimmed)?;
            resolve_target(target).map(|resolved| (trimmed, resolved))
        },
        move |res| {
            handle.update(move |app, _| {
                let st = lens(app);
                st.in_flight = false;
                if let Ok(Some((raw, resolved))) = res {
                    st.last_checked = Some(raw);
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
