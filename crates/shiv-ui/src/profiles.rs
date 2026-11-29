//! Profiles screen controller and the sidebar's quick switch.
//!
//! Same threading as `installed`: this runs on the event loop, every disk
//! touch runs on a worker that posts its result back. Switching and deleting
//! are refused while Deadlock runs (the worker checks the process itself).

use std::cell::{Cell, RefCell};
use std::fmt::Write as _;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use shiv_core::game::GamePaths;
use shiv_core::interchange;
use shiv_core::profiles::{self, ProfileError};
use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel, Weak};

use crate::browse::game_error_text;
use crate::installed::{Locate, Running};
use crate::{App, LoadState, ProfileRow, ProfilesState};

const GAME_RUNNING_TEXT: &str = "Deadlock is running. Close it to change profiles.";

#[derive(Clone)]
pub(crate) struct Deps {
    pub locate: Locate,
    pub running: Running,
}

impl Deps {
    fn system() -> Self {
        Deps {
            locate: Arc::new(crate::locate_game),
            running: Arc::new(crate::game_running_here),
        }
    }
}

/// What a worker read from disk.
struct Snapshot {
    supported: bool,
    set_up: bool,
    active: String,
    /// `(id, name, detail)` tuples for each profile.
    rows: Vec<(String, String, String)>,
    running: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ReloadScope {
    None,
    ActiveMods,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ActionKind {
    Setup,
    Switch,
    Create,
    Duplicate,
    Rename,
    Delete,
}

struct ActionOutcome {
    kind: ActionKind,
    scope: ReloadScope,
}

struct ImportOutcome {
    banner: String,
    scope: ReloadScope,
}

enum ImportFail {
    KeepOpen(String),
    Fatal(String),
}

enum Action {
    Setup,
    Switch(String),
    Create(String),
    Duplicate(String),
    Rename(String, String),
    Delete(String),
}

struct Profiles {
    weak: Weak<App>,
    deps: Deps,
    rows: Rc<VecModel<ProfileRow>>,
    names: Rc<VecModel<SharedString>>,
    generation: Cell<u64>,
    busy: Cell<bool>,
    picking: Cell<bool>,
    active_id: RefCell<String>,
    import_bundle: RefCell<Option<PathBuf>>,
}

thread_local! {
    static PROFILES: RefCell<Option<Rc<Profiles>>> = const { RefCell::new(None) };
}

fn with_profiles(f: impl FnOnce(&Rc<Profiles>)) {
    if let Some(p) = PROFILES.with(|c| c.borrow().clone()) {
        f(&p);
    }
}

pub fn attach(app: &App) {
    attach_with(app, Deps::system());
}

pub(crate) fn reload() {
    with_profiles(|p| p.refresh());
}

#[cfg(all(test, unix))]
pub(crate) fn export_profile_to(id: &str, folder: PathBuf) {
    with_profiles(|p| p.export_bundle(id.to_owned(), folder));
}

#[cfg(all(test, unix))]
pub(crate) fn open_import_bundle(folder: PathBuf) {
    with_profiles(|p| p.inspect_bundle(folder));
}

pub(crate) fn attach_with(app: &App, deps: Deps) {
    let controller = Rc::new(Profiles {
        weak: app.as_weak(),
        deps,
        rows: Rc::new(VecModel::default()),
        names: Rc::new(VecModel::default()),
        generation: Cell::new(0),
        busy: Cell::new(false),
        picking: Cell::new(false),
        active_id: RefCell::new(String::new()),
        import_bundle: RefCell::new(None),
    });
    let state = app.global::<ProfilesState>();
    state.set_rows(ModelRc::from(controller.rows.clone()));
    state.set_names(ModelRc::from(controller.names.clone()));
    PROFILES.with(|c| *c.borrow_mut() = Some(controller));
    state.on_shown(|| with_profiles(|p| p.refresh()));
    state.on_setup(|| with_profiles(|p| p.act(Action::Setup)));
    state.on_switch_to(|id| with_profiles(|p| p.act(Action::Switch(id.to_string()))));
    state.on_switch_index(|i| {
        with_profiles(|p| {
            let id = usize::try_from(i)
                .ok()
                .and_then(|i| p.rows.row_data(i))
                .map(|r| r.id.to_string());
            match id {
                Some(id) => p.act(Action::Switch(id)),
                None => p.refresh(),
            }
        });
    });
    state.on_create(|name| with_profiles(|p| p.act(Action::Create(name.to_string()))));
    state.on_duplicate(|id| with_profiles(|p| p.act(Action::Duplicate(id.to_string()))));
    state.on_rename(|id, name| {
        with_profiles(|p| p.act(Action::Rename(id.to_string(), name.to_string())));
    });
    state.on_remove(|id| with_profiles(|p| p.act(Action::Delete(id.to_string()))));
    state.on_dismiss_banner(|| with_profiles(|p| p.set_banner("")));
    state.on_export_profile(|id| with_profiles(|p| p.pick_export(id.to_string())));
    state.on_pick_import(|| with_profiles(|p| p.pick_import()));
    state.on_confirm_import(|| with_profiles(|p| p.confirm_import()));
    state.on_cancel_import(|| with_profiles(|p| p.cancel_import()));
    with_profiles(|p| p.refresh());
}

/// Worker body: read the profile snapshot for `paths`.
fn read(deps: &Deps, paths: &GamePaths) -> Result<Snapshot, String> {
    let running = (deps.running)();
    if !profiles::supported() {
        return Ok(Snapshot {
            supported: false,
            set_up: false,
            active: String::new(),
            rows: Vec::new(),
            running,
        });
    }
    if !profiles::is_set_up(paths) {
        return Ok(Snapshot {
            supported: true,
            set_up: false,
            active: String::new(),
            rows: Vec::new(),
            running,
        });
    }
    // Set up already, so loading only reads (and tidies the index).
    let p = profiles::load(paths).map_err(|e| error_text(&e))?;
    Ok(Snapshot {
        supported: true,
        set_up: true,
        rows: p
            .profiles
            .iter()
            .map(|x| {
                let n = profiles::mod_count(paths, &x.id);
                let detail = format!("{n} {}", if n == 1 { "mod" } else { "mods" });
                (x.id.clone(), x.name.clone(), detail)
            })
            .collect(),
        active: p.active,
        running,
    })
}

fn error_text(e: &ProfileError) -> String {
    e.to_string()
}

impl Profiles {
    fn with_state(&self, f: impl FnOnce(&ProfilesState<'_>)) {
        if let Some(app) = self.weak.upgrade() {
            f(&app.global::<ProfilesState>());
        }
    }

    fn set_banner(&self, text: &str) {
        self.with_state(|s| s.set_banner_text(text.into()));
    }

    fn refresh(&self) {
        let generation = self.generation.get() + 1;
        self.generation.set(generation);
        let deps = self.deps.clone();
        let weak = self.weak.clone();
        let started = crate::spawn_worker(
            "shiv-profiles-read",
            move || {
                let paths = (deps.locate)().map_err(|e| game_error_text(&e))?;
                read(&deps, &paths)
            },
            move |result| {
                let result = result.and_then(|r| r);
                let _ = weak.upgrade_in_event_loop(move |_| {
                    with_profiles(|p| p.loaded(generation, result));
                });
            },
        );
        if !started {
            self.loaded(
                generation,
                Err("Could not start a background thread.".into()),
            );
        }
    }

    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_possible_wrap,
        reason = "Slint exposes i32 for the active profile index"
    )]
    fn loaded(&self, generation: u64, result: Result<Snapshot, String>) {
        if generation != self.generation.get() {
            return;
        }
        match result {
            Err(text) => self.with_state(|s| {
                s.set_error_text(text.into());
                s.set_load_state(LoadState::Failed);
            }),
            Ok(snap) => {
                self.active_id.borrow_mut().clone_from(&snap.active);
                let active_index = snap.rows.iter().position(|r| r.0 == snap.active);
                self.names.set_vec(
                    snap.rows
                        .iter()
                        .map(|r| SharedString::from(r.1.as_str()))
                        .collect::<Vec<_>>(),
                );
                self.rows.set_vec(
                    snap.rows
                        .iter()
                        .map(|r| ProfileRow {
                            id: r.0.as_str().into(),
                            name: r.1.as_str().into(),
                            detail: r.2.as_str().into(),
                            active: r.0 == snap.active,
                        })
                        .collect::<Vec<_>>(),
                );
                let busy = self.busy.get();
                self.with_state(|s| {
                    s.set_supported(snap.supported);
                    s.set_set_up(snap.set_up);
                    s.set_game_running(snap.running);
                    s.set_active_index(active_index.map_or(0, |i| i as i32));
                    s.set_busy(busy);
                    s.set_load_state(LoadState::Ready);
                });
            }
        }
    }

    /// Run a change on a worker, then re-read. Refused while the game runs.
    fn act(&self, action: Action) {
        if self.busy.get() {
            return;
        }
        self.busy.set(true);
        self.with_state(|s| {
            s.set_busy(true);
            s.set_banner_text("".into());
        });
        let deps = self.deps.clone();
        let weak = self.weak.clone();
        let started = crate::spawn_worker(
            "shiv-profiles-act",
            move || -> Result<ActionOutcome, String> {
                let paths = (deps.locate)().map_err(|e| game_error_text(&e))?;
                if (deps.running)() {
                    return Err(GAME_RUNNING_TEXT.into());
                }
                let (kind, scope, result) = match action {
                    Action::Setup => (
                        ActionKind::Setup,
                        ReloadScope::ActiveMods,
                        profiles::load(&paths).map(|_| ()),
                    ),
                    Action::Switch(id) => (
                        ActionKind::Switch,
                        ReloadScope::ActiveMods,
                        profiles::switch(&paths, &id),
                    ),
                    Action::Create(name) => (
                        ActionKind::Create,
                        ReloadScope::None,
                        profiles::create(&paths, &name).map(|_| ()),
                    ),
                    Action::Duplicate(id) => {
                        let name = profiles::load(&paths)
                            .ok()
                            .and_then(|p| {
                                p.profiles
                                    .iter()
                                    .find(|x| x.id == id)
                                    .map(|x| x.name.clone())
                            })
                            .unwrap_or_default();
                        let res = copy_name(&paths, &name)
                            .and_then(|n| profiles::duplicate(&paths, &id, &n))
                            .map(|_| ());
                        (ActionKind::Duplicate, ReloadScope::None, res)
                    }
                    Action::Rename(id, name) => (
                        ActionKind::Rename,
                        ReloadScope::None,
                        profiles::rename(&paths, &id, &name),
                    ),
                    Action::Delete(id) => (
                        ActionKind::Delete,
                        ReloadScope::None,
                        profiles::delete(&paths, &id),
                    ),
                };
                result
                    .map(|()| ActionOutcome { kind, scope })
                    .map_err(|e| error_text(&e))
            },
            move |result| {
                let result = result.and_then(|r| r);
                let _ = weak.upgrade_in_event_loop(move |_| {
                    with_profiles(|p| p.acted(result));
                });
            },
        );
        if !started {
            self.acted(Err("Could not start a background thread.".into()));
        }
    }

    fn acted(&self, result: Result<ActionOutcome, String>) {
        self.busy.set(false);
        self.with_state(|s| s.set_busy(false));
        match result {
            Err(text) => self.set_banner(&text),
            Ok(outcome) => {
                if outcome.scope == ReloadScope::ActiveMods {
                    reload_active_screens();
                }
                self.with_state(|s| {
                    s.set_confirm_id("".into());
                    match outcome.kind {
                        ActionKind::Create => s.set_create_name("".into()),
                        ActionKind::Rename => {
                            s.set_rename_id("".into());
                            s.set_rename_draft("".into());
                        }
                        ActionKind::Setup
                        | ActionKind::Switch
                        | ActionKind::Duplicate
                        | ActionKind::Delete => {}
                    }
                });
            }
        }
        self.refresh();
    }

    fn pick_export(&self, id: String) {
        if self.busy.get() || self.picking.get() {
            return;
        }
        self.picking.set(true);
        let weak = self.weak.clone();
        let started = crate::spawn_worker(
            "shiv-pick-profile-export",
            || {
                rfd::FileDialog::new()
                    .set_title("Export mods for another mod manager")
                    .pick_folder()
            },
            move |picked| {
                let folder = picked.ok().flatten();
                let _ = weak.upgrade_in_event_loop(move |_| {
                    with_profiles(|p| {
                        p.picking.set(false);
                        if let Some(folder) = folder {
                            p.export_bundle(id, folder);
                        }
                    });
                });
            },
        );
        if !started {
            self.picking.set(false);
        }
    }

    fn export_bundle(&self, id: String, folder: PathBuf) {
        if self.busy.get() {
            return;
        }
        let profile_name = if id.is_empty() {
            None
        } else {
            (0..self.rows.row_count()).find_map(|i| {
                self.rows
                    .row_data(i)
                    .filter(|r| r.id.as_str() == id)
                    .map(|r| r.name.to_string())
            })
        };
        self.busy.set(true);
        self.with_state(|s| {
            s.set_busy(true);
            s.set_banner_text("Exporting mods\u{2026}".into());
        });
        let remotes = crate::browse::catalog_remote_map();
        let deps = self.deps.clone();
        let weak = self.weak.clone();
        let started = crate::spawn_worker(
            "shiv-export-profile",
            move || -> Result<String, String> {
                let paths = (deps.locate)().map_err(|e| game_error_text(&e))?;
                let source_dir = if id.is_empty() {
                    paths.addons.clone()
                } else {
                    profiles::folder_of(&paths, &id)
                        .ok_or_else(|| "There is no such profile.".to_owned())?
                };
                let report = interchange::export_with_profile(
                    &source_dir,
                    &folder,
                    profile_name.as_deref(),
                    &|mod_id| {
                        remotes.get(mod_id).map(|(submission_id, is_audio)| {
                            interchange::RemoteRef {
                                submission_id: submission_id.clone(),
                                is_audio: *is_audio,
                            }
                        })
                    },
                )
                .map_err(|e| e.to_string())?;
                let mut text = format!(
                    "Exported {} to {}.",
                    report.exported.len(),
                    report.root.display()
                );
                for (name, why) in &report.skipped {
                    let _ = write!(text, " {name} was skipped: {why}.");
                }
                Ok(text)
            },
            move |result| {
                let result = result.and_then(|r| r);
                let _ = weak.upgrade_in_event_loop(move |_| {
                    with_profiles(|p| {
                        p.busy.set(false);
                        p.with_state(|s| s.set_busy(false));
                        match result {
                            Ok(text) | Err(text) => p.set_banner(&text),
                        }
                    });
                });
            },
        );
        if !started {
            self.busy.set(false);
            self.with_state(|s| s.set_busy(false));
            self.set_banner("Could not start a background thread.");
        }
    }

    fn pick_import(&self) {
        if self.busy.get() || self.picking.get() {
            return;
        }
        self.picking.set(true);
        let weak = self.weak.clone();
        let started = crate::spawn_worker(
            "shiv-pick-profile-import",
            || {
                rfd::FileDialog::new()
                    .set_title("Import a mod bundle")
                    .pick_folder()
            },
            move |picked| {
                let folder = picked.ok().flatten();
                let _ = weak.upgrade_in_event_loop(move |_| {
                    with_profiles(|p| {
                        p.picking.set(false);
                        if let Some(folder) = folder {
                            p.inspect_bundle(folder);
                        }
                    });
                });
            },
        );
        if !started {
            self.picking.set(false);
        }
    }

    fn inspect_bundle(&self, folder: PathBuf) {
        if self.busy.get() {
            return;
        }
        self.busy.set(true);
        self.with_state(|s| {
            s.set_busy(true);
            s.set_banner_text("".into());
        });
        let weak = self.weak.clone();
        let started = crate::spawn_worker(
            "shiv-inspect-bundle",
            move || interchange::inspect(&folder).map_err(|e| e.to_string()),
            move |result| {
                let result = result.and_then(|r| r);
                let _ = weak.upgrade_in_event_loop(move |_| {
                    with_profiles(|p| p.bundle_inspected(result));
                });
            },
        );
        if !started {
            self.busy.set(false);
            self.with_state(|s| s.set_busy(false));
            self.set_banner("Could not start a background thread.");
        }
    }

    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_possible_wrap,
        reason = "Slint exposes i32 for dropdown indices"
    )]
    fn bundle_inspected(&self, result: Result<interchange::BundlePreview, String>) {
        self.busy.set(false);
        self.with_state(|s| s.set_busy(false));
        let preview = match result {
            Ok(p) => p,
            Err(text) => {
                self.set_banner(&text);
                return;
            }
        };
        let default_name: String = preview
            .profile_name
            .as_deref()
            .or_else(|| preview.root.file_name().and_then(|n| n.to_str()))
            .unwrap_or("Imported Profile")
            .trim()
            .chars()
            .take(40)
            .collect();
        let word = if preview.mod_count == 1 {
            "mod"
        } else {
            "mods"
        };
        let mut summary = format!(
            "{} {word} ({} enabled)",
            preview.mod_count, preview.enabled_count
        );
        if !preview.manager.is_empty() {
            let _ = write!(summary, " from {}", preview.manager);
        }
        let warnings = preview.warnings.join("\n");
        let fallback_idx = (0..self.rows.row_count())
            .find(|&i| self.rows.row_data(i).is_some_and(|r| r.active))
            .unwrap_or(0) as i32;
        *self.import_bundle.borrow_mut() = Some(preview.root);
        self.with_state(|s| {
            s.set_import_summary(summary.into());
            s.set_import_warnings(warnings.into());
            s.set_import_as_new(true);
            s.set_import_new_name(default_name.into());
            s.set_import_switch_after(false);
            s.set_import_target_index(fallback_idx);
            s.set_import_error("".into());
            s.set_import_open(true);
        });
    }

    fn cancel_import(&self) {
        if self.busy.get() {
            return;
        }
        *self.import_bundle.borrow_mut() = None;
        self.with_state(|s| {
            s.set_import_open(false);
            s.set_import_error("".into());
        });
    }

    fn confirm_import(&self) {
        if self.busy.get() {
            return;
        }
        let Some(bundle) = self.import_bundle.borrow().clone() else {
            return;
        };
        let Some((set_up, as_new, new_name, switch_after, target_idx)) =
            self.weak.upgrade().map(|app| {
                let s = app.global::<ProfilesState>();
                (
                    s.get_set_up(),
                    s.get_import_as_new(),
                    s.get_import_new_name().to_string(),
                    s.get_import_switch_after(),
                    s.get_import_target_index(),
                )
            })
        else {
            return;
        };
        let target = if set_up && !as_new {
            usize::try_from(target_idx)
                .ok()
                .and_then(|i| self.rows.row_data(i))
                .map(|r| (r.id.to_string(), r.name.to_string()))
        } else {
            None
        };
        if set_up && !as_new && target.is_none() {
            self.with_state(|s| s.set_import_error("Select a target profile.".into()));
            return;
        }
        let active_id = self.active_id.borrow().clone();
        let submissions = crate::browse::catalog_submission_map();
        self.busy.set(true);
        self.with_state(|s| {
            s.set_busy(true);
            s.set_import_error("".into());
        });
        let deps = self.deps.clone();
        let weak = self.weak.clone();
        let started = crate::spawn_worker(
            "shiv-import-profile",
            move || -> Result<ImportOutcome, ImportFail> {
                import_worker(
                    &deps,
                    &bundle,
                    set_up,
                    as_new,
                    &new_name,
                    switch_after,
                    target,
                    &active_id,
                    &submissions,
                )
            },
            move |result| {
                let result = match result {
                    Ok(res) => res,
                    Err(e) => Err(ImportFail::Fatal(e)),
                };
                let _ = weak.upgrade_in_event_loop(move |_| {
                    with_profiles(|p| p.imported(result));
                });
            },
        );
        if !started {
            self.imported(Err(ImportFail::KeepOpen(
                "Could not start a background thread.".into(),
            )));
        }
    }

    fn imported(&self, result: Result<ImportOutcome, ImportFail>) {
        self.busy.set(false);
        self.with_state(|s| s.set_busy(false));
        match result {
            Ok(outcome) => {
                *self.import_bundle.borrow_mut() = None;
                self.with_state(|s| {
                    s.set_import_open(false);
                    s.set_import_error("".into());
                    s.set_banner_text(outcome.banner.into());
                });
                if outcome.scope == ReloadScope::ActiveMods {
                    reload_active_screens();
                }
                self.refresh();
            }
            Err(ImportFail::KeepOpen(text)) => {
                self.with_state(|s| s.set_import_error(text.into()));
            }
            Err(ImportFail::Fatal(text)) => {
                *self.import_bundle.borrow_mut() = None;
                self.with_state(|s| {
                    s.set_import_open(false);
                    s.set_import_error("".into());
                    s.set_banner_text(text.into());
                });
            }
        }
    }
}

fn reload_active_screens() {
    crate::installed::reload();
    crate::browse::refresh_installed();
    crate::repair::reload();
    crate::performance::reload();
    crate::launch::refresh();
}

/// Worker body: run interchange import directly into addons, into a new staged
/// profile, or into a chosen existing profile folder.
#[allow(
    clippy::too_many_arguments,
    reason = "worker coordinates bundle path, import mode, profile target, and catalog lookup"
)]
fn import_worker(
    deps: &Deps,
    bundle: &std::path::Path,
    set_up: bool,
    as_new: bool,
    new_name: &str,
    switch_after: bool,
    target: Option<(String, String)>,
    active_id: &str,
    submissions: &std::collections::HashMap<String, String>,
) -> Result<ImportOutcome, ImportFail> {
    let paths = (deps.locate)().map_err(|e| ImportFail::Fatal(game_error_text(&e)))?;
    if (deps.running)() {
        return Err(ImportFail::KeepOpen(GAME_RUNNING_TEXT.into()));
    }
    let running = deps.running.clone();
    let known = |key: &str| {
        key.strip_prefix("gamebanana:").and_then(|rest| {
            let (_kind, id) = rest.split_once(':')?;
            submissions.get(id).cloned()
        })
    };
    if !set_up {
        let report = interchange::import(bundle, &paths, move || running(), &known)
            .map_err(|e| ImportFail::Fatal(e.to_string()))?;
        return Ok(ImportOutcome {
            banner: format_import_banner(&report, None, false),
            scope: ReloadScope::ActiveMods,
        });
    }
    if as_new {
        let clean = profiles::check_new_name(&paths, new_name)
            .map_err(|e| ImportFail::KeepOpen(error_text(&e)))?;
        let staged =
            profiles::staging_dir(&paths).map_err(|e| ImportFail::Fatal(error_text(&e)))?;
        let report = interchange::import_into(bundle, &staged, &paths, move || running(), &known)
            .map_err(|e| {
            let _ = std::fs::remove_dir_all(&staged);
            ImportFail::Fatal(e.to_string())
        })?;
        let created = profiles::commit_staged(&paths, &staged, &clean).map_err(|e| {
            let _ = std::fs::remove_dir_all(&staged);
            ImportFail::KeepOpen(error_text(&e))
        })?;
        let mut switched = false;
        if switch_after {
            profiles::switch(&paths, &created.id).map_err(|e| ImportFail::Fatal(error_text(&e)))?;
            switched = true;
        }
        return Ok(ImportOutcome {
            banner: format_import_banner(&report, Some(&created.name), switched),
            scope: if switched {
                ReloadScope::ActiveMods
            } else {
                ReloadScope::None
            },
        });
    }
    let Some((target_id, target_name)) = target else {
        return Err(ImportFail::KeepOpen("Select a target profile.".into()));
    };
    let dir = profiles::folder_of(&paths, &target_id)
        .ok_or_else(|| ImportFail::Fatal("There is no such profile.".into()))?;
    let report = interchange::import_into(bundle, &dir, &paths, move || running(), &known)
        .map_err(|e| ImportFail::Fatal(e.to_string()))?;
    let scope = if target_id == active_id {
        ReloadScope::ActiveMods
    } else {
        ReloadScope::None
    };
    Ok(ImportOutcome {
        banner: format_import_banner(&report, Some(&target_name), false),
        scope,
    })
}

fn format_import_banner(
    report: &interchange::ImportReport,
    profile_name: Option<&str>,
    switched: bool,
) -> String {
    let mut text = match profile_name {
        Some(name) if switched => format!(
            "Imported {} mods ({} already on disk) into profile {name} and switched to it.",
            report.installed.len(),
            report.adopted.len(),
        ),
        Some(name) => format!(
            "Imported {} mods ({} already on disk) into profile {name}.",
            report.installed.len(),
            report.adopted.len(),
        ),
        None => format!(
            "Imported {} mods ({} already on disk).",
            report.installed.len(),
            report.adopted.len(),
        ),
    };
    for (name, why) in &report.skipped {
        let _ = write!(text, " {name}: {why}.");
    }
    text
}

/// Worker body: "Name copy", "Name copy 2", ... the first one no profile uses, within 40 chars.
fn copy_name(paths: &GamePaths, name: &str) -> Result<String, ProfileError> {
    const MAX_LEN: usize = 40;
    let existing = profiles::load(paths)?;
    let base = if name.is_empty() { "Profile" } else { name };
    let fit = |suffix: &str| -> String {
        let keep = MAX_LEN.saturating_sub(suffix.chars().count());
        let prefix: String = base.chars().take(keep).collect();
        format!("{}{suffix}", prefix.trim_end())
    };
    let mut candidate = fit(" copy");
    let mut n = 2usize;
    while existing
        .profiles
        .iter()
        .any(|p| p.name.eq_ignore_ascii_case(&candidate))
    {
        candidate = fit(&format!(" copy {n}"));
        n += 1;
    }
    Ok(candidate)
}
