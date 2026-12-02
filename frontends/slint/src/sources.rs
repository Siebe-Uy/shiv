//! Mod sources: the built-in catalog plus the native registries the user
//! added. Adding a registry fetches and validates its descriptor and shows
//! it for review before it is saved; browsing merges each registry's
//! listings into the catalog view, and installing one downloads the
//! artifact of its current release, checks the published checksum, and
//! hands the file to the normal install path. Updates compare the
//! installed content revision with the current one, exactly like a
//! catalog date.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use shiv_api::{
    ApiError, NativeListing, NativeSourceClient, SourceDescriptor, is_https_or_loopback, origin_of,
};
use shiv_core::game::{GameError, GamePaths};
use shiv_core::registry::{self, AddedSource, RegistryError};
use slint::{ComponentHandle, Model as _, ModelRc, VecModel, Weak};

use crate::browse;
use crate::{App, SourceRow, SourcesState};

/// Where the game is: injectable so tests never touch the real install.
pub(crate) type Locate = Arc<dyn Fn() -> Result<GamePaths, GameError> + Send + Sync>;

thread_local! {
    static SOURCES: RefCell<Option<Rc<Sources>>> = const { RefCell::new(None) };
}

fn with_sources(f: impl FnOnce(&Rc<Sources>)) {
    if let Some(s) = SOURCES.with(|c| c.borrow().clone()) {
        f(&s);
    }
}

/// The Sources card's status line: how many mods the source's catalog
/// lists (once loaded) and how many of them cannot be installed, and, for
/// an entry an older Shiv saved without the descriptor's origins, that it
/// should be added again. Says which catalog the card stands for, so a
/// source saved from an outdated descriptor is visible as such.
pub(crate) fn source_detail(source: &AddedSource, listings: Option<&[NativeListing]>) -> String {
    let mut parts = Vec::new();
    if !source.enabled {
        parts.push("Disabled".to_owned());
    } else if let Some(listings) = listings {
        let shown: Vec<&NativeListing> = listings.iter().filter(|l| !l.removed).collect();
        let blocked = shown.iter().filter(|l| !l.installable()).count();
        parts.push(match shown.len() {
            1 => "1 mod".to_owned(),
            n => format!("{n} mods"),
        });
        if blocked > 0 {
            parts.push(format!("{blocked} cannot be installed"));
        }
    }
    if source.predates_origins() {
        parts.push("saved by an older Shiv: add its descriptor again to review it".to_owned());
    }
    parts.join(" \u{b7} ")
}

/// The banner line for the entries a loaded catalog refused, if any: each
/// one's name and why, so a refused mod is never silently missing.
pub(crate) fn refused_text(source: &AddedSource, listings: &[NativeListing]) -> Option<String> {
    let refused: Vec<String> = listings
        .iter()
        .filter(|l| !l.removed)
        .filter_map(|l| {
            let problem = l.problem.as_deref()?;
            let name = if l.title.is_empty() { &l.id } else { &l.title };
            Some(format!("{name} ({problem})"))
        })
        .collect();
    (!refused.is_empty()).then(|| {
        format!(
            "{} lists mods Shiv refused: {}",
            source.name,
            refused.join("; ")
        )
    })
}

/// One registry's catalog, as Browse shows it.
#[derive(Clone)]
struct Catalog {
    source: AddedSource,
    listings: Vec<NativeListing>,
}

type Opener = Arc<dyn Fn(&str) -> Result<(), String> + Send + Sync>;

struct Sources {
    weak: Weak<App>,
    locate: Locate,
    rows: Rc<VecModel<SourceRow>>,
    saved: RefCell<Vec<AddedSource>>,
    catalogs: RefCell<Vec<Catalog>>,
    /// A descriptor the user reviewed, waiting for the Add button.
    pending: RefCell<Option<SourceDescriptor>>,
    generation: Cell<u64>,
    gamebanana_toggled: Cell<bool>,
    overrides: RefCell<HashMap<(String, String), bool>>,
    gb_writer: crate::SerialWriter,
    registry_writer: crate::SerialWriter,
    opener: RefCell<Opener>,
}

pub fn attach(app: &App) {
    attach_with(app, Arc::new(crate::locate_game));
}

pub(crate) fn attach_with(app: &App, locate: Locate) {
    let rows = Rc::new(VecModel::default());
    let controller = Rc::new(Sources {
        weak: app.as_weak(),
        locate,
        rows: rows.clone(),
        saved: RefCell::new(Vec::new()),
        catalogs: RefCell::new(Vec::new()),
        pending: RefCell::new(None),
        generation: Cell::new(0),
        gamebanana_toggled: Cell::new(false),
        overrides: RefCell::new(HashMap::new()),
        gb_writer: crate::SerialWriter::new(),
        registry_writer: crate::SerialWriter::new(),
        opener: RefCell::new(Arc::new(crate::open_system_link)),
    });
    SOURCES.with(|c| *c.borrow_mut() = Some(controller));
    let state = app.global::<SourcesState>();
    state.set_rows(ModelRc::from(rows));
    state.on_refresh(|| with_sources(|s| s.refresh()));
    state.on_add(|| with_sources(|s| s.start_review()));
    state.on_confirm_add(|| with_sources(|s| s.confirm_add()));
    state.on_cancel_add(|| with_sources(|s| s.cancel_review()));
    state.on_remove(|origin, id| {
        with_sources(|s| s.remove(origin.as_str(), id.as_str()));
    });
    state.on_toggle_gamebanana(|enabled| with_sources(|s| s.toggle_gamebanana(enabled)));
    state.on_toggle_source(|origin, id, enabled| {
        with_sources(|s| s.toggle_source(origin.as_str(), id.as_str(), enabled));
    });
    state.on_open_link(|url| with_sources(|s| s.open_link(url.as_str())));
    state.on_dismiss_banner(|| {
        with_sources(|s| {
            s.with_state(|s| s.set_banner_text("".into()));
        });
    });
}

#[cfg(test)]
pub(crate) fn set_opener(f: impl Fn(&str) -> Result<(), String> + Send + Sync + 'static) {
    with_sources(|s| *s.opener.borrow_mut() = Arc::new(f));
}

/// Load the saved sources and their catalogs (at startup).
pub(crate) fn load() {
    with_sources(|s| s.refresh());
}

impl Sources {
    fn with_state(&self, f: impl FnOnce(&SourcesState<'_>)) {
        if let Some(app) = self.weak.upgrade() {
            f(&app.global::<SourcesState>());
        }
    }

    fn toggle_gamebanana(&self, enabled: bool) {
        self.gamebanana_toggled.set(true);
        self.with_state(|s| s.set_gamebanana_enabled(enabled));
        browse::set_gamebanana_enabled(enabled);
        self.gb_writer.spawn_save(
            "shiv-save-gamebanana",
            move || {
                crate::source_filter::save_gamebanana_enabled(enabled);
                Ok(())
            },
            |_| {},
        );
    }

    fn toggle_source(&self, origin: &str, source_id: &str, enabled: bool) {
        let mut changed = false;
        {
            let mut saved = self.saved.borrow_mut();
            if let Some(source) = saved
                .iter_mut()
                .find(|s| s.origin == origin && s.source_id == source_id)
            {
                if source.enabled == enabled {
                    return;
                }
                source.enabled = enabled;
                changed = true;
            }
        }
        if !changed {
            return;
        }
        self.overrides
            .borrow_mut()
            .insert((origin.to_owned(), source_id.to_owned()), enabled);
        let needs_fetch = {
            let saved = self.saved.borrow();
            let catalogs = self.catalogs.borrow();
            saved.iter().any(|s| {
                s.enabled
                    && !catalogs
                        .iter()
                        .any(|c| c.source.origin == s.origin && c.source.source_id == s.source_id)
            })
        };
        let states: Vec<(String, String, bool)> = self
            .saved
            .borrow()
            .iter()
            .map(|s| (s.origin.clone(), s.source_id.clone(), s.enabled))
            .collect();
        self.sync_rows();
        browse::refresh_sources();
        crate::installed::catalogs_ready();

        let locate = self.locate.clone();
        let weak_ok = self.weak.clone();
        let weak_err = self.weak.clone();
        let started = self.registry_writer.spawn_save(
            "shiv-save-sources",
            move || {
                load_registry(&locate)
                    .and_then(|mut r| r.apply_enabled(&states))
                    .map_err(|e| e.to_string())?;
                if needs_fetch {
                    let _ = weak_ok.upgrade_in_event_loop(|_| with_sources(|s| s.refresh()));
                }
                Ok(())
            },
            move |err| {
                let _ = weak_err.upgrade_in_event_loop(move |_| {
                    with_sources(|s| s.with_state(|st| st.set_banner_text(err.into())));
                });
            },
        );
        if !started {
            self.with_state(|s| {
                s.set_banner_text("Could not start a background thread.".into());
            });
        }
    }

    fn sync_rows(&self) {
        let saved = self.saved.borrow();
        let catalogs = self.catalogs.borrow();
        let rows: Vec<SourceRow> = saved
            .iter()
            .map(|s| {
                let loaded = s.enabled.then(|| {
                    catalogs
                        .iter()
                        .find(|c| c.source.origin == s.origin && c.source.source_id == s.source_id)
                });
                let listings = loaded.flatten().map(|c| c.listings.as_slice());
                SourceRow {
                    origin: s.origin.as_str().into(),
                    id: s.source_id.as_str().into(),
                    name: s.name.as_str().into(),
                    descriptor: s.descriptor_url.as_str().into(),
                    detail: source_detail(s, listings).into(),
                    enabled: s.enabled,
                }
            })
            .collect();
        if self.rows.row_count() == rows.len() {
            for (idx, row) in rows.into_iter().enumerate() {
                if self.rows.row_data(idx).as_ref() != Some(&row) {
                    self.rows.set_row_data(idx, row);
                }
            }
        } else {
            self.rows.set_vec(rows);
        }
    }

    fn open_link(&self, url: &str) {
        let opener = self.opener.borrow().clone();
        let weak = self.weak.clone();
        let started =
            crate::spawn_open_link("shiv-sources-link", url.to_owned(), opener, move |text| {
                let _ = weak.upgrade_in_event_loop(move |_| {
                    with_sources(|s| {
                        s.with_state(|st| {
                            st.set_banner_text(format!("Could not open link: {text}").into());
                        });
                    });
                });
            });
        if !started {
            self.with_state(|s| {
                s.set_banner_text("Could not start a background thread.".into());
            });
        }
    }

    /// Show the saved sources and load every registry's catalog.
    fn refresh(&self) {
        let generation = self.generation.get() + 1;
        self.generation.set(generation);
        let locate = self.locate.clone();
        let weak = self.weak.clone();
        let started = crate::spawn_worker(
            "shiv-load-sources",
            move || -> Result<(Vec<AddedSource>, Vec<CatalogOutcome>, bool), String> {
                let saved = load_registry(&locate)
                    .map(|r| r.sources().to_vec())
                    .unwrap_or_default();
                let loaded = fetch_catalogs(&saved);
                let gb_enabled = crate::source_filter::load_gamebanana_enabled();
                Ok((saved, loaded, gb_enabled))
            },
            move |result| {
                let result = result.and_then(|r| r);
                let _ = weak.upgrade_in_event_loop(move |_| {
                    with_sources(|s| s.catalogs_loaded(generation, result));
                });
            },
        );
        if !started {
            self.with_state(|s| {
                s.set_banner_text("Could not start a background thread.".into());
            });
        }
    }

    fn catalogs_loaded(
        &self,
        generation: u64,
        result: Result<(Vec<AddedSource>, Vec<CatalogOutcome>, bool), String>,
    ) {
        if generation != self.generation.get() {
            return;
        }
        let was_empty = self.saved.borrow().is_empty() && self.catalogs.borrow().is_empty();
        let prev_gb = self
            .weak
            .upgrade()
            .is_none_or(|app| app.global::<SourcesState>().get_gamebanana_enabled());
        let mut gb_changed = false;
        let mut banners = Vec::new();
        let mut catalogs = Vec::new();
        let mut saved = Vec::new();
        match result {
            Ok((mut sources, loaded, gb_enabled)) => {
                if !self.gamebanana_toggled.get() {
                    gb_changed = gb_enabled != prev_gb;
                    if gb_changed {
                        self.with_state(|s| s.set_gamebanana_enabled(gb_enabled));
                    }
                }
                let overrides = self.overrides.borrow();
                for source in &mut sources {
                    if let Some(&enabled) =
                        overrides.get(&(source.origin.clone(), source.source_id.clone()))
                    {
                        source.enabled = enabled;
                    }
                }
                saved = sources;
                for (source, outcome) in loaded {
                    if !saved.iter().any(|s| {
                        s.origin == source.origin && s.source_id == source.source_id && s.enabled
                    }) {
                        continue;
                    }
                    match outcome {
                        Ok(listings) => catalogs.push(Catalog { source, listings }),
                        Err(e) => banners.push(format!(
                            "Could not load {}: {}",
                            source.name,
                            browse::catalog_error_text(&e)
                        )),
                    }
                }
            }
            Err(text) => banners.push(text),
        }
        for catalog in &catalogs {
            banners.extend(refused_text(&catalog.source, &catalog.listings));
        }
        self.with_state(|s| s.set_banner_text(banners.join("\n").into()));
        let now_empty = saved.is_empty() && catalogs.is_empty();
        *self.saved.borrow_mut() = saved;
        *self.catalogs.borrow_mut() = catalogs;
        if was_empty && now_empty && !gb_changed {
            return;
        }
        self.sync_rows();
        browse::refresh_sources();
        crate::installed::catalogs_ready();
    }

    fn start_review(&self) {
        let Some(app) = self.weak.upgrade() else {
            return;
        };
        let state = app.global::<SourcesState>();
        if state.get_add_busy() {
            return;
        }
        let url = state.get_add_url().to_string();
        if url.trim().is_empty() {
            state.set_add_error("Paste the URL of a dmm-source.json descriptor.".into());
            return;
        }
        if !is_https_or_loopback(&url) {
            state.set_add_error(
                "The descriptor must be a public HTTPS URL (loopback for development).".into(),
            );
            return;
        }
        state.set_add_busy(true);
        state.set_add_error("".into());
        let locate = self.locate.clone();
        let weak = self.weak.clone();
        let started = crate::spawn_worker(
            "shiv-review-source",
            move || -> Result<(SourceDescriptor, String), String> {
                let descriptor = NativeSourceClient::new()
                    .fetch_descriptor(url.trim())
                    .map_err(|e| browse::catalog_error_text(&e))?;
                let Some(origin) = origin_of(&descriptor.descriptor_url) else {
                    return Err("The descriptor URL has no usable origin.".into());
                };
                if let Some(existing) = load_registry(&locate)
                    .ok()
                    .and_then(|r| r.find(&origin, &descriptor.source_id).cloned())
                    .filter(|existing| !existing.predates_origins())
                {
                    return Err(format!(
                        "{} is already added from {}",
                        existing.name, existing.descriptor_url
                    ));
                }
                Ok((descriptor, origin))
            },
            move |result| {
                let result = result.and_then(|r| r);
                let _ = weak.upgrade_in_event_loop(move |_| {
                    with_sources(|s| s.reviewed(result));
                });
            },
        );
        if !started {
            state.set_add_busy(false);
            state.set_add_error("Could not start a background thread.".into());
        }
    }

    /// A fetched descriptor is offered for review: the name and the one
    /// origin its downloads may come from, before anything is saved.
    fn reviewed(&self, result: Result<(SourceDescriptor, String), String>) {
        self.with_state(|s| s.set_add_busy(false));
        let Some(app) = self.weak.upgrade() else {
            return;
        };
        let state = app.global::<SourcesState>();
        match result {
            Err(text) => state.set_add_error(text.into()),
            Ok((descriptor, origin)) => {
                state.set_review_name(descriptor.name.clone().into());
                state.set_review_origin(origin.into());
                state.set_review_id(descriptor.source_id.clone().into());
                state.set_review_descriptor(descriptor.descriptor_url.clone().into());
                state.set_review_open(true);
                *self.pending.borrow_mut() = Some(descriptor);
            }
        }
    }

    fn confirm_add(&self) {
        let Some(app) = self.weak.upgrade() else {
            return;
        };
        let state = app.global::<SourcesState>();
        if state.get_add_busy() {
            return;
        }
        let Some(descriptor) = self.pending.borrow().clone() else {
            state.set_review_open(false);
            return;
        };
        let origin = origin_of(&descriptor.descriptor_url).unwrap_or_default();
        self.overrides
            .borrow_mut()
            .remove(&(origin.clone(), descriptor.source_id.clone()));
        let source = AddedSource {
            descriptor_url: descriptor.descriptor_url,
            origin,
            source_id: descriptor.source_id,
            name: descriptor.name,
            api_origins: descriptor.api_origins,
            download_origins: descriptor.download_origins,
            enabled: true,
        };
        state.set_add_busy(true);
        let locate = self.locate.clone();
        let weak = self.weak.clone();
        let started = crate::spawn_worker(
            "shiv-add-source",
            move || {
                load_registry(&locate)
                    .and_then(|mut r| r.add(source))
                    .map_err(|e| e.to_string())
            },
            move |result| {
                let result = result.and_then(|r| r);
                let _ = weak.upgrade_in_event_loop(move |_| {
                    with_sources(|s| s.added(result));
                });
            },
        );
        if !started {
            self.added(Err("Could not start a background thread.".into()));
        }
    }

    fn added(&self, outcome: Result<(), String>) {
        let Some(app) = self.weak.upgrade() else {
            return;
        };
        let state = app.global::<SourcesState>();
        state.set_add_busy(false);
        match outcome {
            Ok(()) => {
                state.set_review_open(false);
                state.set_add_url("".into());
                state.set_add_error("".into());
                *self.pending.borrow_mut() = None;
                self.refresh();
            }
            Err(e) => state.set_add_error(e.into()),
        }
    }

    fn cancel_review(&self) {
        self.with_state(|s| s.set_review_open(false));
        *self.pending.borrow_mut() = None;
    }

    fn remove(&self, origin: &str, source_id: &str) {
        self.overrides
            .borrow_mut()
            .remove(&(origin.to_owned(), source_id.to_owned()));
        let origin = origin.to_owned();
        let source_id = source_id.to_owned();
        let locate = self.locate.clone();
        let weak = self.weak.clone();
        let started = crate::spawn_worker(
            "shiv-remove-source",
            move || {
                load_registry(&locate)
                    .and_then(|mut r| r.remove(&origin, &source_id))
                    .map_err(|e| e.to_string())
            },
            move |result| {
                let result = result.and_then(|r| r);
                let _ = weak.upgrade_in_event_loop(move |_| {
                    with_sources(|s| match result {
                        Ok(()) => s.refresh(),
                        Err(e) => s.with_state(|st| st.set_banner_text(e.into())),
                    });
                });
            },
        );
        if !started {
            self.with_state(|s| {
                s.set_banner_text("Could not start a background thread.".into());
            });
        }
    }
}

/// Worker body: load the saved sources registry for the located game.
fn load_registry(locate: &Locate) -> Result<registry::Registry, RegistryError> {
    let paths = locate().map_err(|e| RegistryError::Refused(e.to_string()))?;
    registry::Registry::load(&paths)
}

/// One registry's catalog, as Browse shows it — or why it did not load.
type CatalogOutcome = (AddedSource, Result<Vec<NativeListing>, ApiError>);

/// Every enabled added registry's catalog. A failed registry never takes the
/// others down: its slot says why.
pub(crate) fn fetch_catalogs(saved: &[AddedSource]) -> Vec<CatalogOutcome> {
    let client = NativeSourceClient::new();
    saved
        .iter()
        .filter(|source| source.enabled)
        .map(|source| {
            let outcome = client
                .fetch_descriptor(&source.descriptor_url)
                .and_then(|descriptor| client.fetch_catalog(&descriptor));
            (source.clone(), outcome)
        })
        .collect()
}

/// The enabled catalogs Browse merges into its list: `(source, listings)` pairs.
pub(crate) fn catalogs() -> Vec<(AddedSource, Vec<NativeListing>)> {
    SOURCES.with(|cell| {
        cell.borrow()
            .as_ref()
            .map(|s| {
                let saved = s.saved.borrow();
                s.catalogs
                    .borrow()
                    .iter()
                    .filter(|c| {
                        saved.iter().any(|src| {
                            src.origin == c.source.origin
                                && src.source_id == c.source.source_id
                                && src.enabled
                        })
                    })
                    .map(|c| (c.source.clone(), c.listings.clone()))
                    .collect()
            })
            .unwrap_or_default()
    })
}

/// Whether `(origin, source_id)` is currently saved and toggled off.
pub(crate) fn is_source_disabled(origin: &str, source_id: &str) -> bool {
    SOURCES.with(|cell| {
        cell.borrow().as_ref().is_some_and(|s| {
            s.saved
                .borrow()
                .iter()
                .any(|src| src.origin == origin && src.source_id == source_id && !src.enabled)
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_source(enabled: bool, api_origins: Vec<String>) -> AddedSource {
        AddedSource {
            descriptor_url: "http://127.0.0.1:9/d.json".into(),
            origin: "http://127.0.0.1:9".into(),
            source_id: "sample".into(),
            name: "Sample".into(),
            api_origins,
            download_origins: Vec::new(),
            enabled,
        }
    }

    #[test]
    fn source_detail_reports_disabled_without_listing_count() {
        let disabled = sample_source(false, vec!["http://127.0.0.1:9".into()]);
        assert_eq!(source_detail(&disabled, None), "Disabled");

        let legacy_disabled = sample_source(false, Vec::new());
        assert_eq!(
            source_detail(&legacy_disabled, None),
            "Disabled · saved by an older Shiv: add its descriptor again to review it"
        );
    }

    #[test]
    fn fetch_catalogs_skips_disabled_sources() {
        let disabled = sample_source(false, vec!["http://127.0.0.1:9".into()]);
        assert!(fetch_catalogs(&[disabled]).is_empty());
    }
}
