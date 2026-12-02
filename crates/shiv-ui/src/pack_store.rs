//! Slint event-loop bridge for [`shiv_app::pack_store::PackStore`].

use std::sync::Arc;

use crate::App;

pub(crate) use shiv_app::pack_store::{PackStore, pack_needs_update};

/// Refresh from the published artifact if `PACK_REFRESH` has elapsed,
/// notifying Installed and Performance screens on the Slint event loop.
pub(crate) fn refresh_if_due(weak: &slint::Weak<App>, store: &Arc<PackStore>) {
    let weak_done = weak.clone();
    PackStore::refresh_if_due(store, move || {
        let _ = weak_done.upgrade_in_event_loop(|_| {
            crate::installed::pack_changed();
            crate::performance::pack_changed();
        });
    });
}

/// Start a background artifact refresh unless offline or already running,
/// notifying Installed and Performance screens on the Slint event loop.
pub(crate) fn refresh(weak: &slint::Weak<App>, store: &Arc<PackStore>) {
    let weak_done = weak.clone();
    PackStore::refresh(store, move || {
        let _ = weak_done.upgrade_in_event_loop(|_| {
            crate::installed::pack_changed();
            crate::performance::pack_changed();
        });
    });
}
