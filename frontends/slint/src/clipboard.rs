//! Event-driven clipboard URL detection (issue #116).
//!
//! When the main window gains focus (`winit::event::WindowEvent::Focused(true)`
//! via `dnd.rs`), a short worker reads the system clipboard text. If the text
//! changed since the last check and names a supported mod URL (`GameBanana`,
//! `deadlocker.net`, a DMM/Grimoire 1-click link carrying a submission id, or
//! a loaded custom source's mod URL), Shiv opens that mod's detail page right
//! away so the user can inspect it and install in one click or dismiss.
//!
//! No polling loop or timer is used; each clipboard string is processed at
//! most once, and plain text or unsupported URLs are ignored silently.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

use shiv_api::DeadlockerClient;
use slint::{ComponentHandle, Weak};

use crate::link_target::{self, ClipboardTarget, MAX_CLIPBOARD_BYTES};
use crate::{
    App, BrowseState, ConflictState, LaunchState, LocalInstallState, ModEditState, ProfilesState,
    RepairConfirm, RepairState, RestoreState, Screen, UpdateFileState,
};

/// Platform clipboard read callback; injectable for headless tests.
pub(crate) type Reader = Arc<dyn Fn() -> Option<String> + Send + Sync>;

thread_local! {
    static CLIPBOARD: RefCell<Option<Rc<ClipboardWatcher>>> = const { RefCell::new(None) };
}

fn with_watcher(f: impl FnOnce(&Rc<ClipboardWatcher>)) {
    if let Some(w) = CLIPBOARD.with(|c| c.borrow().clone()) {
        f(&w);
    }
}

#[derive(Clone, Debug, PartialEq)]
enum PendingTarget {
    GameBanana {
        audio: bool,
        remote_id: String,
        from: Screen,
    },
    Registry {
        url: String,
        from: Screen,
    },
}

struct ClipboardWatcher {
    weak: Weak<App>,
    reader: Reader,
    deadlocker_base: Option<String>,
    reading: Cell<bool>,
    resolve_gen: Cell<u64>,
    last_seen: RefCell<Option<String>>,
    pending: RefCell<Option<PendingTarget>>,
}

/// Wire the focus-driven clipboard watcher to `app`.
pub(crate) fn attach(app: &App) {
    attach_with(app, Arc::new(read_system_clipboard), None);
}

/// Wire the clipboard watcher with an injectable clipboard reader and optional
/// `deadlocker.net` API base URL override for tests.
pub(crate) fn attach_with(app: &App, reader: Reader, deadlocker_base: Option<String>) {
    let watcher = Rc::new(ClipboardWatcher {
        weak: app.as_weak(),
        reader,
        deadlocker_base,
        reading: Cell::new(false),
        resolve_gen: Cell::new(0),
        last_seen: RefCell::new(None),
        pending: RefCell::new(None),
    });
    CLIPBOARD.with(|c| *c.borrow_mut() = Some(watcher));
}

/// Trigger a single event-driven clipboard check when the window gains focus.
pub(crate) fn window_focused() {
    with_watcher(|w| w.on_focus());
}

/// Retry a clipboard URL that arrived before the catalog or custom sources
/// finished loading.
pub(crate) fn on_catalog_loaded() {
    with_watcher(|w| w.retry_pending());
}

/// Worker body: read plain text from the system clipboard without blocking the
/// Slint event loop.
fn read_system_clipboard() -> Option<String> {
    let mut cb = arboard::Clipboard::new().ok()?;
    let text = cb.get_text().ok()?;
    let trimmed = text.trim();
    if trimmed.is_empty() || trimmed.len() > MAX_CLIPBOARD_BYTES {
        return None;
    }
    Some(trimmed.to_owned())
}

fn any_modal_open(app: &App) -> bool {
    app.global::<LocalInstallState>().get_open()
        || app.global::<ConflictState>().get_open()
        || app.global::<ConflictState>().get_slot_open()
        || app.global::<ModEditState>().get_open()
        || app.global::<UpdateFileState>().get_open()
        || app.global::<RestoreState>().get_open()
        || app.global::<LaunchState>().get_dialog_open()
        || app.global::<ProfilesState>().get_import_open()
        || app.global::<BrowseState>().get_picker_open()
        || app.global::<RepairState>().get_confirm() != RepairConfirm::None
}

impl ClipboardWatcher {
    fn on_focus(&self) {
        if self.reading.get() {
            return;
        }
        let Some(app) = self.weak.upgrade() else {
            return;
        };
        if any_modal_open(&app) {
            return;
        }
        self.reading.set(true);
        let reader = self.reader.clone();
        let weak = self.weak.clone();
        let started = crate::spawn_worker(
            "shiv-clipboard",
            move || reader(),
            move |result| {
                let text = result.ok().flatten();
                let _ = weak.upgrade_in_event_loop(move |_| {
                    with_watcher(|w| w.finish_read(text.as_deref()));
                });
            },
        );
        if !started {
            self.reading.set(false);
        }
    }

    fn finish_read(&self, text: Option<&str>) {
        self.reading.set(false);
        let Some(app) = self.weak.upgrade() else {
            return;
        };
        if any_modal_open(&app) {
            return;
        }
        let Some(trimmed) = text.map(str::trim).filter(|s| !s.is_empty()) else {
            *self.last_seen.borrow_mut() = None;
            return;
        };
        if self.last_seen.borrow().as_deref() == Some(trimmed) {
            return;
        }
        *self.last_seen.borrow_mut() = Some(trimmed.to_owned());
        *self.pending.borrow_mut() = None;

        let Some(target) = link_target::classify_clipboard(trimmed) else {
            return;
        };
        let from = app.get_screen();
        match target {
            ClipboardTarget::GameBananaPage { audio, remote_id } => {
                self.open_gamebanana(&remote_id, audio, from);
            }
            ClipboardTarget::DeadlockerPage { slug } => {
                self.resolve_deadlocker(&slug, from);
            }
            ClipboardTarget::RegistryUrl { url } | ClipboardTarget::RegistryDescriptor { url } => {
                self.open_registry_url(&url, from);
            }
            ClipboardTarget::DirectDownload { .. } | ClipboardTarget::LocalModFile { .. } => {}
        }
    }

    fn open_gamebanana(&self, remote_id: &str, audio: bool, from: Screen) {
        if !crate::browse::gamebanana_enabled() {
            return;
        }
        if crate::browse::show_detail_for_submission(remote_id, audio, from) {
            *self.pending.borrow_mut() = None;
            return;
        }
        if !crate::browse::catalog_loaded() {
            *self.pending.borrow_mut() = Some(PendingTarget::GameBanana {
                audio,
                remote_id: remote_id.to_owned(),
                from,
            });
        }
    }

    fn open_registry_url(&self, url: &str, from: Screen) {
        if crate::browse::show_detail_for_registry_url(url, from) {
            *self.pending.borrow_mut() = None;
            return;
        }
        if !crate::browse::catalog_loaded() {
            *self.pending.borrow_mut() = Some(PendingTarget::Registry {
                url: url.to_owned(),
                from,
            });
        }
    }

    fn resolve_deadlocker(&self, slug: &str, from: Screen) {
        if !crate::browse::gamebanana_enabled() {
            return;
        }
        let next_gen = self.resolve_gen.get().wrapping_add(1);
        self.resolve_gen.set(next_gen);
        let slug = slug.to_owned();
        let base = self.deadlocker_base.clone();
        let weak = self.weak.clone();
        let _ = crate::spawn_worker(
            "shiv-clipboard-resolve",
            move || {
                let client = base
                    .as_deref()
                    .map_or_else(DeadlockerClient::default, DeadlockerClient::new);
                client.mod_link(&slug).ok()
            },
            move |result| {
                let link = result.ok().flatten();
                let _ = weak.upgrade_in_event_loop(move |_| {
                    with_watcher(|w| w.finish_deadlocker(next_gen, link, from));
                });
            },
        );
    }

    fn finish_deadlocker(&self, generation: u64, link: Option<String>, from: Screen) {
        if generation != self.resolve_gen.get() {
            return;
        }
        let Some(app) = self.weak.upgrade() else {
            return;
        };
        if any_modal_open(&app) {
            return;
        }
        let Some(link) = link else {
            return;
        };
        let Ok((audio, remote_id)) = link_target::gamebanana_submission(&link) else {
            return;
        };
        self.open_gamebanana(&remote_id, audio, from);
    }

    fn retry_pending(&self) {
        let Some(pending) = self.pending.borrow().clone() else {
            return;
        };
        let Some(app) = self.weak.upgrade() else {
            return;
        };
        if any_modal_open(&app) || app.global::<BrowseState>().get_detail_open() {
            *self.pending.borrow_mut() = None;
            return;
        }
        match pending {
            PendingTarget::GameBanana {
                audio,
                remote_id,
                from,
            } => {
                if !crate::browse::gamebanana_enabled() {
                    *self.pending.borrow_mut() = None;
                    return;
                }
                if crate::browse::show_detail_for_submission(&remote_id, audio, from)
                    || crate::browse::catalog_loaded()
                {
                    *self.pending.borrow_mut() = None;
                }
            }
            PendingTarget::Registry { url, from } => {
                if crate::browse::show_detail_for_registry_url(&url, from) {
                    *self.pending.borrow_mut() = None;
                }
            }
        }
    }
}
