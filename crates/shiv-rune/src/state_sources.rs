//! Custom `dmm-source` registry loading, descriptor review/update approval, and source toggling on [`State`].

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

use rune::TextEdit;
#[cfg(not(target_arch = "wasm32"))]
use shiv_api::NativeSourceClient;
use shiv_api::{ModDto, NativeListing, is_https_or_loopback};
use shiv_app::game_locator::locate_game;
use shiv_app::runtime::spawn_worker;
use shiv_core::registry::{AddedSource, Registry, SourceDescriptorUpdate};

use crate::browse::{CatalogBundle, native_listing_to_mod_dto};
use crate::{Screen, State, i18n, installed, installed_hooks, ui_kit};

pub(crate) struct SourceLoadResult {
    pub(crate) detected: Option<PathBuf>,
    pub(crate) saved: Vec<AddedSource>,
    pub(crate) loaded: Vec<(AddedSource, Vec<ModDto>)>,
    pub(crate) raw_listings: Vec<(AddedSource, NativeListing)>,
    pub(crate) counts: BTreeMap<(String, String), usize>,
    pub(crate) pending_updates: Vec<SourceDescriptorUpdate>,
}

pub(crate) struct AppliedSourceData {
    pub(crate) detected: Option<PathBuf>,
    pub(crate) saved: Vec<AddedSource>,
    pub(crate) bundle: CatalogBundle,
    pub(crate) raw_listings: Vec<(AddedSource, NativeListing)>,
    pub(crate) counts: BTreeMap<(String, String), usize>,
    pub(crate) pending_updates: Vec<SourceDescriptorUpdate>,
}

pub(crate) struct SourceMeta {
    pub(crate) detected: Option<PathBuf>,
    pub(crate) saved: Vec<AddedSource>,
    pub(crate) raw_listings: Vec<(AddedSource, NativeListing)>,
    pub(crate) counts: BTreeMap<(String, String), usize>,
    pub(crate) pending_updates: Vec<SourceDescriptorUpdate>,
}

/// Worker body: fetches enabled native-registry descriptors and catalogs.
#[cfg(target_arch = "wasm32")]
pub(crate) fn fetch_sources_blocking() -> Result<SourceLoadResult, String> {
    Err("custom sources are unavailable in WebAssembly preview".to_owned())
}

/// Worker body: fetches enabled native-registry descriptors and catalogs.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn fetch_sources_blocking() -> Result<SourceLoadResult, String> {
    let paths = locate_game().map_err(|e| e.to_string())?;
    let detected = Some(paths.root.clone());
    let mut reg = Registry::load(&paths).map_err(|e| e.to_string())?;
    let mut saved = reg.sources().to_vec();
    let client = NativeSourceClient::new();
    let mut loaded = Vec::new();
    let mut raw_listings = Vec::new();
    let mut counts = BTreeMap::new();
    let mut pending_updates = Vec::new();
    for src in &mut saved {
        if !src.enabled {
            continue;
        }
        let Ok(desc) = client.fetch_descriptor(&src.descriptor_url) else {
            continue;
        };
        if desc.source_id == src.source_id {
            match reg.sync_safe_descriptor(
                &src.origin,
                &src.source_id,
                &desc.name,
                &desc.api_origins,
                &desc.download_origins,
            ) {
                Ok(Some(pending)) => pending_updates.push(pending),
                Ok(None) => {
                    if let Some(updated) = reg.find(&src.origin, &src.source_id) {
                        *src = updated.clone();
                    }
                }
                Err(_) => {}
            }
        }
        let Ok(listings) = client.fetch_catalog(&desc) else {
            continue;
        };
        let installables: Vec<NativeListing> = listings
            .into_iter()
            .filter(|l| !l.removed && l.installable())
            .collect();
        let dtos: Vec<ModDto> = installables
            .iter()
            .map(|l| native_listing_to_mod_dto(src, l))
            .collect();
        for l in installables {
            raw_listings.push((src.clone(), l));
        }
        counts.insert((src.origin.clone(), src.source_id.clone()), dtos.len());
        loaded.push((src.clone(), dtos));
    }
    Ok(SourceLoadResult {
        detected,
        saved: reg.sources().to_vec(),
        loaded,
        raw_listings,
        counts,
        pending_updates,
    })
}

impl State {
    pub(crate) fn sync_browse_pending_source_banner(&mut self) {
        self.browse.pending_source_update =
            self.settings_ui.pending_source_updates.first().map(|u| {
                (
                    u.origin.clone(),
                    u.source_id.clone(),
                    u.previous_name.clone(),
                )
            });
    }

    pub(crate) fn set_pending_source_updates(&mut self, updates: Vec<SourceDescriptorUpdate>) {
        self.settings_ui.pending_source_updates = updates
            .into_iter()
            .filter(|u| {
                !self
                    .settings_ui
                    .dismissed_source_updates
                    .contains(&(u.origin.clone(), u.source_id.clone()))
            })
            .collect();
        self.sync_browse_pending_source_banner();
    }

    pub(crate) fn open_source_update_review(&mut self, origin: &str, source_id: &str) {
        if let Some(found) = self
            .settings_ui
            .pending_source_updates
            .iter()
            .find(|u| u.origin == origin && u.source_id == source_id)
            .cloned()
        {
            self.settings_ui.active_source_update = Some(found);
        }
    }

    pub(crate) fn dismiss_source_update_banner(&mut self, origin: &str, source_id: &str) {
        self.settings_ui
            .dismissed_source_updates
            .insert((origin.to_owned(), source_id.to_owned()));
        self.settings_ui
            .pending_source_updates
            .retain(|u| !(u.origin == origin && u.source_id == source_id));
        self.sync_browse_pending_source_banner();
    }

    pub(crate) fn keep_current_source_origins(&mut self) {
        if let Some(update) = self.settings_ui.active_source_update.take() {
            self.dismiss_source_update_banner(&update.origin, &update.source_id);
        }
    }

    pub(crate) fn approve_active_source_update(&mut self) {
        let Some(update) = self.settings_ui.active_source_update.clone() else {
            return;
        };
        if self.settings_ui.add_source_busy {
            return;
        }
        let Some(handle) = self.handle.clone() else {
            return;
        };
        self.settings_ui.add_source_busy = true;
        let base_mods = self.browse.mods_arc();
        let base_meta = Arc::clone(&self.browse.bundle.row_meta);
        let catalog_len = self.browse.bundle.catalog_len;
        spawn_worker(
            "shiv-rune-approve-source",
            move || -> Result<AppliedSourceData, String> {
                let paths = locate_game().map_err(|e| e.to_string())?;
                let mut reg = Registry::load(&paths).map_err(|e| e.to_string())?;
                reg.approve_descriptor_update(&update)
                    .map_err(|e| e.to_string())?;
                let src = fetch_sources_blocking()?;
                let bundle = CatalogBundle::with_replaced_sources(
                    &base_mods,
                    &base_meta,
                    catalog_len,
                    src.loaded,
                );
                Ok(AppliedSourceData {
                    detected: src.detected,
                    saved: src.saved,
                    bundle,
                    raw_listings: src.raw_listings,
                    counts: src.counts,
                    pending_updates: src.pending_updates,
                })
            },
            move |res| {
                handle.update(move |s, _| {
                    s.settings_ui.add_source_busy = false;
                    match res {
                        Ok(Ok(data)) => {
                            s.settings_ui.active_source_update = None;
                            s.apply_source_bundle(data);
                        }
                        Ok(Err(err)) | Err(err) => {
                            s.settings_ui.active_source_update = None;
                            s.browse.banner = Some((ui_kit::Tone::Danger, err));
                        }
                    }
                });
            },
        );
    }

    pub(crate) fn apply_source_bundle(&mut self, data: AppliedSourceData) {
        self.settings_ui.detected_game_path = data.detected;
        self.settings_ui.game_path_error = None;
        self.settings_ui.saved_sources = data.saved;
        self.settings_ui.source_counts = data.counts;
        self.set_pending_source_updates(data.pending_updates);
        self.browse
            .apply_source_bundle(data.bundle, data.raw_listings);
        if self.screen == Screen::Installed || !self.installed.rows.is_empty() {
            installed::reload(self, false, installed_hooks());
        }
        self.flush_pending_clipboard();
    }

    pub(crate) fn reload_game_and_sources(&mut self) {
        if self.boot.is_sample() {
            return;
        }
        let Some(handle) = self.handle.clone() else {
            return;
        };
        let base_mods = self.browse.mods_arc();
        let base_meta = Arc::clone(&self.browse.bundle.row_meta);
        let catalog_len = self.browse.bundle.catalog_len;
        spawn_worker(
            "shiv-rune-sources",
            move || -> Result<AppliedSourceData, String> {
                let src = fetch_sources_blocking()?;
                let bundle = CatalogBundle::with_replaced_sources(
                    &base_mods,
                    &base_meta,
                    catalog_len,
                    src.loaded,
                );
                Ok(AppliedSourceData {
                    detected: src.detected,
                    saved: src.saved,
                    bundle,
                    raw_listings: src.raw_listings,
                    counts: src.counts,
                    pending_updates: src.pending_updates,
                })
            },
            move |res| {
                handle.update(move |s, _| match res {
                    Ok(Ok(data)) => s.apply_source_bundle(data),
                    Ok(Err(err)) | Err(err) => {
                        s.settings_ui.detected_game_path = None;
                        s.settings_ui.game_path_error = Some(err);
                    }
                });
            },
        );
    }

    pub(crate) fn review_custom_source(&mut self) {
        let url = self.settings_ui.add_source_input.text.trim().to_owned();
        if url.is_empty() || self.settings_ui.add_source_busy {
            return;
        }
        if !is_https_or_loopback(&url) {
            self.settings_ui.add_source_status = Some(i18n::settings_sources_err_https().into());
            return;
        }
        let Some(handle) = self.handle.clone() else {
            return;
        };
        self.settings_ui.add_source_busy = true;
        self.settings_ui.pending_source_review = None;
        self.settings_ui.add_source_status = Some(i18n::sources_adding().to_owned());
        let started = spawn_worker(
            "shiv-rune-review-source",
            move || {
                #[cfg(target_arch = "wasm32")]
                {
                    let _ = url;
                    Err("custom sources are unavailable in WebAssembly preview".to_owned())
                }
                #[cfg(not(target_arch = "wasm32"))]
                {
                    let client = NativeSourceClient::new();
                    client.fetch_descriptor(&url).map_err(|e| e.to_string())
                }
            },
            move |res| {
                handle.update(move |s, _| {
                    s.settings_ui.add_source_busy = false;
                    match res {
                        Ok(Ok(desc)) => {
                            s.settings_ui.add_source_status = None;
                            s.settings_ui.pending_source_review = Some(desc);
                        }
                        Ok(Err(err)) | Err(err) => {
                            s.settings_ui.add_source_status = Some(err);
                        }
                    }
                });
            },
        );
        if !started {
            self.settings_ui.add_source_busy = false;
            self.settings_ui.add_source_status = Some(i18n::settings_sources_err_spawn().into());
        }
    }

    pub(crate) fn confirm_custom_source(&mut self) {
        let Some(desc) = self.settings_ui.pending_source_review.take() else {
            return;
        };
        let Some(handle) = self.handle.clone() else {
            return;
        };
        self.settings_ui.add_source_busy = true;
        let base_mods = self.browse.mods_arc();
        let base_meta = Arc::clone(&self.browse.bundle.row_meta);
        let catalog_len = self.browse.bundle.catalog_len;
        spawn_worker(
            "shiv-rune-confirm-source",
            move || -> Result<AppliedSourceData, String> {
                let paths = locate_game().map_err(|e| e.to_string())?;
                let origin = shiv_api::origin_of(&desc.descriptor_url).unwrap_or_default();
                let added = AddedSource {
                    descriptor_url: desc.descriptor_url,
                    origin,
                    source_id: desc.source_id,
                    name: desc.name,
                    api_origins: desc.api_origins,
                    download_origins: desc.download_origins,
                    enabled: true,
                };
                let mut reg = Registry::load(&paths).map_err(|e| e.to_string())?;
                reg.add(added).map_err(|e| e.to_string())?;
                let src = fetch_sources_blocking()?;
                let bundle = CatalogBundle::with_replaced_sources(
                    &base_mods,
                    &base_meta,
                    catalog_len,
                    src.loaded,
                );
                Ok(AppliedSourceData {
                    detected: src.detected,
                    saved: src.saved,
                    bundle,
                    raw_listings: src.raw_listings,
                    counts: src.counts,
                    pending_updates: src.pending_updates,
                })
            },
            move |res| {
                handle.update(move |s, _| {
                    s.settings_ui.add_source_busy = false;
                    match res {
                        Ok(Ok(data)) => {
                            s.settings_ui.add_source_input = TextEdit::new("");
                            s.settings_ui.add_source_status = None;
                            s.apply_source_bundle(data);
                        }
                        Ok(Err(err)) | Err(err) => {
                            s.settings_ui.add_source_status = Some(err);
                        }
                    }
                });
            },
        );
    }

    pub(crate) fn cancel_custom_source(&mut self) {
        self.settings_ui.pending_source_review = None;
        self.settings_ui.add_source_status = None;
    }

    pub(crate) fn toggle_custom_source(
        &mut self,
        origin: String,
        source_id: String,
        enabled: bool,
    ) {
        if let Some(src) = self
            .settings_ui
            .saved_sources
            .iter_mut()
            .find(|s| s.origin == origin && s.source_id == source_id)
        {
            src.enabled = enabled;
        }
        if self.boot.is_sample() {
            for span in &mut self.browse.bundle.source_spans {
                if span.source.origin == origin && span.source.source_id == source_id {
                    span.source.enabled = enabled;
                }
            }
            self.browse.refresh_active_sources();
            return;
        }
        let Some(handle) = self.handle.clone() else {
            return;
        };
        let base_mods = self.browse.mods_arc();
        let base_meta = Arc::clone(&self.browse.bundle.row_meta);
        let catalog_len = self.browse.bundle.catalog_len;
        spawn_worker(
            "shiv-rune-toggle-source",
            move || -> Result<AppliedSourceData, String> {
                let paths = locate_game().map_err(|e| e.to_string())?;
                let mut reg = Registry::load(&paths).map_err(|e| e.to_string())?;
                reg.set_enabled(&origin, &source_id, enabled)
                    .map_err(|e| e.to_string())?;
                let src = fetch_sources_blocking()?;
                let bundle = CatalogBundle::with_replaced_sources(
                    &base_mods,
                    &base_meta,
                    catalog_len,
                    src.loaded,
                );
                Ok(AppliedSourceData {
                    detected: src.detected,
                    saved: src.saved,
                    bundle,
                    raw_listings: src.raw_listings,
                    counts: src.counts,
                    pending_updates: src.pending_updates,
                })
            },
            move |res| {
                handle.update(move |s, _| {
                    if let Ok(Ok(data)) = res {
                        s.apply_source_bundle(data);
                    }
                });
            },
        );
    }

    pub(crate) fn remove_custom_source(&mut self, origin: String, source_id: String) {
        if self.boot.is_sample() {
            self.settings_ui
                .saved_sources
                .retain(|s| !(s.origin == origin && s.source_id == source_id));
            self.browse.bundle.source_spans.retain(|span| {
                !(span.source.origin == origin && span.source.source_id == source_id)
            });
            self.browse.refresh_active_sources();
            return;
        }
        let Some(handle) = self.handle.clone() else {
            return;
        };
        let base_mods = self.browse.mods_arc();
        let base_meta = Arc::clone(&self.browse.bundle.row_meta);
        let catalog_len = self.browse.bundle.catalog_len;
        spawn_worker(
            "shiv-rune-remove-source",
            move || -> Result<AppliedSourceData, String> {
                let paths = locate_game().map_err(|e| e.to_string())?;
                let mut reg = Registry::load(&paths).map_err(|e| e.to_string())?;
                reg.remove(&origin, &source_id).map_err(|e| e.to_string())?;
                let src = fetch_sources_blocking()?;
                let bundle = CatalogBundle::with_replaced_sources(
                    &base_mods,
                    &base_meta,
                    catalog_len,
                    src.loaded,
                );
                Ok(AppliedSourceData {
                    detected: src.detected,
                    saved: src.saved,
                    bundle,
                    raw_listings: src.raw_listings,
                    counts: src.counts,
                    pending_updates: src.pending_updates,
                })
            },
            move |res| {
                handle.update(move |s, _| {
                    if let Ok(Ok(data)) = res {
                        s.apply_source_bundle(data);
                    }
                });
            },
        );
    }
}
