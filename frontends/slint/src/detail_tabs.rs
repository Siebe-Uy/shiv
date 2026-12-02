//! The detail page's Files, Changelog, Comments and Pak contents tabs.
//!
//! They load lazily when a tab is first opened (and page by page for the two
//! long remote lists), never while the page merely opens. Results that arrive
//! after the page was closed or another mod opened are dropped.

use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use shiv_api::{ChangelogEntry, Comment, Comments, GameBananaClient, ModFile, Page};
use shiv_core::vpk_inspect::{self, VpkFileEntry, VpkPakContents};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel, Weak};

use crate::browse::{fmt_count, fmt_size, now_epoch, relative_secs};
use crate::{App, BrowseState, PakContentRow, TabLoad, TextRow};

/// Longest comment or change text shown, in characters.
const MAX_BODY: usize = 3_000;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Tab {
    Files,
    Changelog,
    Comments,
    PakContents,
}

impl Tab {
    fn from_index(i: i32) -> Option<Tab> {
        match i {
            1 => Some(Tab::Files),
            2 => Some(Tab::Changelog),
            3 => Some(Tab::Comments),
            4 => Some(Tab::PakContents),
            _ => None,
        }
    }
}

enum Fetched {
    Files(Vec<ModFile>),
    Changes(Page<ChangelogEntry>),
    Comments(Comments),
}

struct Tabs {
    weak: Weak<App>,
    client: Arc<GameBananaClient>,
    /// The open mod's installed id (used to inspect its VPKs on demand).
    mod_id: RefCell<Option<String>>,
    /// Explicit `(vpk_path, enabled)` list supplied by the Installed screen.
    pak_vpks: RefCell<Option<Vec<(PathBuf, bool)>>>,
    /// The open mod: its `GameBanana` page, registry release history, or local pak.
    target: RefCell<Option<Target>>,
    generation: Cell<u64>,
    files: Rc<VecModel<TextRow>>,
    changes: Rc<VecModel<TextRow>>,
    comments: Rc<VecModel<TextRow>>,
    pak_rows: Rc<VecModel<PakContentRow>>,
    pak_data: RefCell<Vec<VpkPakContents>>,
    pak_collapsed: RefCell<HashSet<String>>,
    pak_filter: RefCell<String>,
    changes_page: Cell<u32>,
    comments_page: Cell<u32>,
}

/// What the open detail page reads its tabs from.
#[derive(Clone)]
enum Target {
    GameBanana {
        remote_id: String,
        audio: bool,
    },
    Registry {
        source: Box<shiv_core::registry::AddedSource>,
        listing: Box<shiv_api::NativeListing>,
    },
    Local {
        has_description: bool,
    },
}

impl Target {
    fn tab_flags(&self) -> (bool, bool, bool) {
        match self {
            Self::GameBanana { .. } => (true, true, true),
            Self::Registry { .. } => (true, false, true),
            Self::Local { has_description } => (*has_description, false, false),
        }
    }
}

thread_local! {
    static TABS: RefCell<Option<Rc<Tabs>>> = const { RefCell::new(None) };
}

fn with_tabs(f: impl FnOnce(&Rc<Tabs>)) {
    if let Some(t) = TABS.with(|c| c.borrow().clone()) {
        f(&t);
    }
}

/// Wire the tabs to `app`, reading `GameBanana`'s public API.
pub fn attach(app: &App) {
    attach_with(app, GameBananaClient::default());
}

pub(crate) fn attach_with(app: &App, client: GameBananaClient) {
    let pak_rows = Rc::new(VecModel::default());
    let tabs = Rc::new(Tabs {
        weak: app.as_weak(),
        client: Arc::new(client),
        mod_id: RefCell::new(None),
        pak_vpks: RefCell::new(None),
        target: RefCell::new(None),
        generation: Cell::new(0),
        files: Rc::new(VecModel::default()),
        changes: Rc::new(VecModel::default()),
        comments: Rc::new(VecModel::default()),
        pak_rows: pak_rows.clone(),
        pak_data: RefCell::new(Vec::new()),
        pak_collapsed: RefCell::new(HashSet::new()),
        pak_filter: RefCell::new(String::new()),
        changes_page: Cell::new(0),
        comments_page: Cell::new(0),
    });
    let state = app.global::<BrowseState>();
    state.set_files(ModelRc::from(tabs.files.clone()));
    state.set_changes(ModelRc::from(tabs.changes.clone()));
    state.set_comments(ModelRc::from(tabs.comments.clone()));
    state.set_pak_rows(ModelRc::from(pak_rows));
    TABS.with(|c| *c.borrow_mut() = Some(tabs));
    state.on_detail_tab_selected(|i| with_tabs(|t| t.select(i)));
    state.on_tab_more(|i| with_tabs(|t| t.fetch_next(i)));
    state.on_tab_retry(|i| with_tabs(|t| t.retry(i)));
    state.on_pak_filter_edited(|q| with_tabs(|t| t.set_pak_filter(q.as_str())));
    state.on_pak_folder_toggled(|key| with_tabs(|t| t.toggle_pak_folder(key.as_str())));
}

/// A `GameBanana` mod's page opened: start from Description with nothing loaded.
pub(crate) fn open(mod_id: &str, remote_id: &str, audio: bool, installed: bool) {
    with_tabs(|t| {
        t.reset(
            Some(mod_id.to_owned()),
            None,
            Some(Target::GameBanana {
                remote_id: remote_id.to_owned(),
                audio,
            }),
            installed,
        );
    });
}

/// A registry mod's page opened: its Changelog tab reads the release
/// history its registry publishes; Files and Comments do not apply.
pub(crate) fn open_registry(
    mod_id: &str,
    source: shiv_core::registry::AddedSource,
    listing: shiv_api::NativeListing,
    installed: bool,
) {
    with_tabs(|t| {
        t.reset(
            Some(mod_id.to_owned()),
            None,
            Some(Target::Registry {
                source: Box::new(source),
                listing: Box::new(listing),
            }),
            installed,
        );
    });
}

/// A local, CompLock, unmanaged or offline mod's page opened directly on its
/// Pak contents tab.
pub(crate) fn open_local(mod_id: &str, vpks: Vec<(PathBuf, bool)>, has_description: bool) {
    with_tabs(|t| {
        t.reset(
            Some(mod_id.to_owned()),
            Some(vpks),
            Some(Target::Local { has_description }),
            true,
        );
        t.select(4);
    });
}

/// Update whether the open mod is installed on disk (e.g. after install finishes).
pub(crate) fn set_installed_state(mod_id: &str, installed: bool) {
    with_tabs(|t| {
        if t.mod_id.borrow().as_deref() != Some(mod_id) {
            return;
        }
        t.with_state(|s| {
            s.set_detail_installed(installed);
            if !installed && s.get_detail_tab() == 4 {
                s.set_detail_tab(0);
            }
        });
    });
}

/// Developer probe: switch the open page to a tab.
#[cfg(any(debug_assertions, feature = "dev-probe"))]
pub(crate) fn select_for_probe(index: i32) {
    with_tabs(|t| t.select(index));
}

/// The page closed: drop everything it loaded.
pub(crate) fn close() {
    with_tabs(|t| t.reset(None, None, None, false));
}

impl Tabs {
    fn with_state(&self, f: impl FnOnce(&BrowseState<'_>)) {
        if let Some(app) = self.weak.upgrade() {
            f(&app.global::<BrowseState>());
        }
    }

    fn reset(
        &self,
        mod_id: Option<String>,
        pak_vpks: Option<Vec<(PathBuf, bool)>>,
        target: Option<Target>,
        installed: bool,
    ) {
        let (has_description, has_remote_tabs, has_changelog) = target
            .as_ref()
            .map_or((true, true, true), Target::tab_flags);
        self.generation.set(self.generation.get() + 1);
        *self.mod_id.borrow_mut() = mod_id;
        *self.pak_vpks.borrow_mut() = pak_vpks;
        *self.target.borrow_mut() = target;
        self.files.set_vec(Vec::new());
        self.changes.set_vec(Vec::new());
        self.comments.set_vec(Vec::new());
        self.pak_rows.set_vec(Vec::new());
        self.pak_data.borrow_mut().clear();
        self.pak_collapsed.borrow_mut().clear();
        self.pak_filter.borrow_mut().clear();
        self.changes_page.set(0);
        self.comments_page.set(0);
        self.with_state(|s| {
            s.set_detail_tab(0);
            s.set_detail_installed(installed);
            s.set_detail_has_description(has_description);
            s.set_detail_has_remote_tabs(has_remote_tabs);
            s.set_detail_has_changelog(has_changelog);
            s.set_files_load(TabLoad::Idle);
            s.set_changes_load(TabLoad::Idle);
            s.set_comments_load(TabLoad::Idle);
            s.set_pak_load(TabLoad::Idle);
            s.set_pak_summary(SharedString::new());
            s.set_pak_error(SharedString::new());
            s.set_pak_filter(SharedString::new());
            s.set_changes_more(false);
            s.set_comments_more(false);
        });
    }

    /// A registry mod's Changelog tab: the release history its registry
    /// publishes, newest first, with no pages to load beyond it. The Files
    /// and Comments tabs stay empty — a registry offers no such extras.
    fn fetch_registry_changelog(&self, target: &Target) {
        let Target::Registry { source, listing } = target else {
            return;
        };
        let (source, listing) = ((**source).clone(), (**listing).clone());
        self.set_load(Tab::Changelog, TabLoad::Loading);
        let generation = self.generation.get();
        let weak = self.weak.clone();
        let source = source.clone();
        let listing = listing.clone();
        let started = crate::spawn_worker(
            "shiv-registry-history",
            move || -> Result<Vec<TextRow>, String> {
                let client = shiv_api::NativeSourceClient::new();
                let descriptor = client
                    .fetch_descriptor(&source.descriptor_url)
                    .map_err(|e| e.to_string())?;
                let releases = client
                    .fetch_release_history(&descriptor, &listing)
                    .map_err(|e| e.to_string())?;
                Ok(releases
                    .into_iter()
                    .map(|release| {
                        let heading = match &release.version {
                            Some(version) if !version.trim().is_empty() => {
                                format!("Version {version}")
                            }
                            _ => format!("Release {}", release.id),
                        };
                        let mut body = release.changelog.clone().unwrap_or_default();
                        let published = release
                            .published_at
                            .as_deref()
                            .and_then(|at| crate::browse::short_date(at))
                            .map(|date| format!(" {date}"))
                            .unwrap_or_default();
                        if body.len() > MAX_BODY {
                            let mut cut = MAX_BODY;
                            while cut > 0 && !body.is_char_boundary(cut) {
                                cut -= 1;
                            }
                            body.truncate(cut);
                        }
                        TextRow {
                            title: format!("{heading}{published}").into(),
                            body: body.into(),
                            ..TextRow::default()
                        }
                    })
                    .collect())
            },
            move |result| {
                let result = result.and_then(|r| r);
                let _ = weak.upgrade_in_event_loop(move |_| {
                    with_tabs(|t| t.registry_history_loaded(generation, result));
                });
            },
        );
        if !started {
            self.registry_history_loaded(
                generation,
                Err("Could not start a background thread.".into()),
            );
        }
    }

    fn registry_history_loaded(&self, generation: u64, result: Result<Vec<TextRow>, String>) {
        if generation != self.generation.get() {
            return;
        }
        match result {
            Ok(rows) => {
                self.changes.set_vec(rows);
                self.changes_page.set(u32::MAX);
                self.with_state(|s| {
                    s.set_changes_load(TabLoad::Ready);
                    s.set_changes_more(false);
                });
            }
            Err(_) => {
                self.with_state(|s| s.set_changes_load(TabLoad::Failed));
            }
        }
    }

    fn load_state(&self, tab: Tab) -> TabLoad {
        self.weak.upgrade().map_or(TabLoad::Idle, |app| {
            let s = app.global::<BrowseState>();
            match tab {
                Tab::Files => s.get_files_load(),
                Tab::Changelog => s.get_changes_load(),
                Tab::Comments => s.get_comments_load(),
                Tab::PakContents => s.get_pak_load(),
            }
        })
    }

    fn set_load(&self, tab: Tab, load: TabLoad) {
        self.with_state(|s| match tab {
            Tab::Files => s.set_files_load(load),
            Tab::Changelog => s.set_changes_load(load),
            Tab::Comments => s.set_comments_load(load),
            Tab::PakContents => s.set_pak_load(load),
        });
    }

    fn select(&self, index: i32) {
        self.with_state(|s| s.set_detail_tab(index));
        if let Some(tab) = Tab::from_index(index)
            && self.load_state(tab) == TabLoad::Idle
        {
            self.fetch(tab, 1);
        }
    }

    fn fetch_next(&self, index: i32) {
        let Some(tab) = Tab::from_index(index) else {
            return;
        };
        if self.load_state(tab) == TabLoad::Loading {
            return;
        }
        match tab {
            Tab::Changelog => self.fetch(tab, self.changes_page.get() + 1),
            Tab::Comments => self.fetch(tab, self.comments_page.get() + 1),
            Tab::Files | Tab::PakContents => {}
        }
    }

    /// Try again after a failure: the page that failed.
    fn retry(&self, index: i32) {
        let Some(tab) = Tab::from_index(index) else {
            return;
        };
        let page = match tab {
            Tab::Files | Tab::PakContents => 1,
            Tab::Changelog => self.changes_page.get() + 1,
            Tab::Comments => self.comments_page.get() + 1,
        };
        self.fetch(tab, page);
    }

    fn fetch(&self, tab: Tab, page: u32) {
        if tab == Tab::PakContents {
            self.fetch_pak_contents();
            return;
        }
        let Some(target) = self.target.borrow().clone() else {
            return;
        };
        if matches!(target, Target::Registry { .. }) {
            if tab == Tab::Changelog {
                self.fetch_registry_changelog(&target);
            }
            return;
        }
        let Target::GameBanana { remote_id, audio } = target else {
            return;
        };
        self.set_load(tab, TabLoad::Loading);
        let generation = self.generation.get();
        let client = self.client.clone();
        let weak = self.weak.clone();
        let started = crate::spawn_worker(
            "shiv-detail-tab",
            move || -> Result<Fetched, String> {
                let err = |e: shiv_api::ApiError| e.to_string();
                match tab {
                    Tab::Files => client
                        .files(&remote_id, audio)
                        .map(Fetched::Files)
                        .map_err(err),
                    Tab::Changelog => client
                        .changelog(&remote_id, audio, page)
                        .map(Fetched::Changes)
                        .map_err(err),
                    Tab::Comments => client
                        .comments(&remote_id, audio, page)
                        .map(Fetched::Comments)
                        .map_err(err),
                    Tab::PakContents => unreachable!("handled before remote fetch"),
                }
            },
            move |result| {
                let result = result.and_then(|r| r);
                let _ = weak.upgrade_in_event_loop(move |_| {
                    with_tabs(|t| t.loaded(generation, tab, page, result));
                });
            },
        );
        if !started {
            self.set_load(tab, TabLoad::Failed);
        }
    }

    fn fetch_pak_contents(&self) {
        let Some(mod_id) = self.mod_id.borrow().clone() else {
            return;
        };
        let explicit_vpks = self.pak_vpks.borrow().clone();
        self.set_load(Tab::PakContents, TabLoad::Loading);
        self.with_state(|s| s.set_pak_error(SharedString::new()));
        let generation = self.generation.get();
        let weak = self.weak.clone();
        let started = crate::spawn_worker(
            "shiv-pak-inspect",
            move || -> Result<Vec<VpkPakContents>, String> {
                if let Some(vpks) = explicit_vpks {
                    return Ok(vpk_inspect::inspect_vpks(&vpks));
                }
                let paths = crate::locate_game().map_err(|e| crate::browse::game_error_text(&e))?;
                Ok(vpk_inspect::inspect_mod(&paths.addons, &mod_id))
            },
            move |result| {
                let result = result.and_then(|r| r);
                let _ = weak.upgrade_in_event_loop(move |_| {
                    with_tabs(|t| t.pak_contents_loaded(generation, result));
                });
            },
        );
        if !started {
            self.pak_contents_loaded(
                generation,
                Err("Could not start a background thread.".to_owned()),
            );
        }
    }

    fn pak_contents_loaded(&self, generation: u64, result: Result<Vec<VpkPakContents>, String>) {
        if generation != self.generation.get() {
            return;
        }
        match result {
            Ok(paks) => {
                *self.pak_data.borrow_mut() = paks;
                self.rebuild_pak_rows();
                self.set_load(Tab::PakContents, TabLoad::Ready);
            }
            Err(err) => {
                self.with_state(|s| s.set_pak_error(err.into()));
                self.set_load(Tab::PakContents, TabLoad::Failed);
            }
        }
    }

    fn set_pak_filter(&self, filter: &str) {
        filter.clone_into(&mut self.pak_filter.borrow_mut());
        self.rebuild_pak_rows();
    }

    fn toggle_pak_folder(&self, key: &str) {
        if key.is_empty() {
            return;
        }
        {
            let mut collapsed = self.pak_collapsed.borrow_mut();
            if !collapsed.remove(key) {
                collapsed.insert(key.to_owned());
            }
        }
        self.rebuild_pak_rows();
    }

    fn rebuild_pak_rows(&self) {
        let data = self.pak_data.borrow();
        let filter = self.pak_filter.borrow();
        let collapsed = self.pak_collapsed.borrow();
        let (rows, summary) = build_pak_rows(&data, &filter, &collapsed);
        self.pak_rows.set_vec(rows);
        self.with_state(|s| s.set_pak_summary(summary.into()));
    }

    fn loaded(&self, generation: u64, tab: Tab, page: u32, result: Result<Fetched, String>) {
        if generation != self.generation.get() {
            return;
        }
        let now = now_epoch();
        let Ok(fetched) = result else {
            return self.set_load(tab, TabLoad::Failed);
        };
        match fetched {
            Fetched::Files(files) => self.files.set_vec(file_rows(&files, now)),
            Fetched::Changes(p) => {
                append(&self.changes, change_rows(&p.items, now), page == 1);
                self.changes_page.set(page);
                self.with_state(|s| s.set_changes_more(!p.complete && !p.items.is_empty()));
            }
            Fetched::Comments(Comments::Hidden) => {
                return self.set_load(Tab::Comments, TabLoad::Hidden);
            }
            Fetched::Comments(Comments::Page(p)) => {
                append(&self.comments, comment_rows(&p.items, now), page == 1);
                self.comments_page.set(page);
                self.with_state(|s| s.set_comments_more(!p.complete && !p.items.is_empty()));
            }
        }
        self.set_load(tab, TabLoad::Ready);
    }
}

fn plural_count(n: usize, singular: &str, plural: &str) -> String {
    if n == 1 {
        format!("1 {singular}")
    } else {
        format!("{n} {plural}")
    }
}

fn build_pak_rows(
    paks: &[VpkPakContents],
    filter: &str,
    collapsed: &HashSet<String>,
) -> (Vec<PakContentRow>, String) {
    let needle = filter.trim().to_ascii_lowercase();
    let filtering = !needle.is_empty();
    let mut rows = Vec::new();
    let mut total_files = 0usize;
    let mut total_bytes = 0u64;
    let mut shown_files = 0usize;

    for (pak_idx, pak) in paks.iter().enumerate() {
        total_files += pak.entries.len();
        total_bytes = total_bytes.saturating_add(pak.total_size);
        let matched: Vec<&VpkFileEntry> = pak
            .entries
            .iter()
            .filter(|e| !filtering || e.full_path.to_ascii_lowercase().contains(&needle))
            .collect();
        if filtering && matched.is_empty() && pak.error.is_none() {
            continue;
        }
        shown_files += matched.len();

        let status_suffix = if pak.enabled { "" } else { " (disabled)" };
        let pak_meta = if let Some(err) = &pak.error {
            format!("Unreadable: {err}")
        } else {
            format!(
                "{} \u{b7} {}",
                plural_count(matched.len(), "file", "files"),
                fmt_size(Some(pak.total_size))
            )
        };
        rows.push(PakContentRow {
            is_header: true,
            is_pak: true,
            folder_key: SharedString::new(),
            collapsed: false,
            label: format!("{}{status_suffix}", pak.pak_name).into(),
            meta: pak_meta.into(),
            indent: 0,
        });

        let mut i = 0;
        while i < matched.len() {
            let dir = matched[i].dir.as_str();
            let mut end = i + 1;
            while end < matched.len() && matched[end].dir == dir {
                end += 1;
            }
            let group = &matched[i..end];
            if dir.is_empty() {
                for entry in group {
                    rows.push(PakContentRow {
                        is_header: false,
                        is_pak: false,
                        folder_key: SharedString::new(),
                        collapsed: false,
                        label: entry.name.as_str().into(),
                        meta: fmt_size(Some(entry.size)).into(),
                        indent: 1,
                    });
                }
            } else {
                let folder_key = format!("{pak_idx}:{dir}");
                let is_collapsed = !filtering && collapsed.contains(&folder_key);
                rows.push(PakContentRow {
                    is_header: true,
                    is_pak: false,
                    folder_key: folder_key.into(),
                    collapsed: is_collapsed,
                    label: dir.into(),
                    meta: plural_count(group.len(), "file", "files").into(),
                    indent: 1,
                });
                if !is_collapsed {
                    for entry in group {
                        rows.push(PakContentRow {
                            is_header: false,
                            is_pak: false,
                            folder_key: SharedString::new(),
                            collapsed: false,
                            label: entry.name.as_str().into(),
                            meta: fmt_size(Some(entry.size)).into(),
                            indent: 2,
                        });
                    }
                }
            }
            i = end;
        }
    }

    let summary = if filtering {
        format!("Showing {shown_files} of {total_files} files")
    } else {
        format!(
            "{} \u{b7} {} \u{b7} {}",
            plural_count(paks.len(), "pak", "paks"),
            plural_count(total_files, "file", "files"),
            fmt_size(Some(total_bytes))
        )
    };
    (rows, summary)
}

fn append(model: &VecModel<TextRow>, rows: Vec<TextRow>, replace: bool) {
    if replace {
        model.set_vec(rows);
    } else {
        for row in rows {
            model.push(row);
        }
    }
}

fn when(secs: Option<i64>, now: i64) -> Option<String> {
    secs.map(|s| relative_secs(s, now))
}

fn join(parts: impl IntoIterator<Item = Option<String>>) -> String {
    parts
        .into_iter()
        .flatten()
        .filter(|p| !p.is_empty())
        .collect::<Vec<_>>()
        .join(" \u{b7} ")
}

fn plain(html: &str) -> String {
    let text = crate::describe::to_plain_text(html);
    match text.char_indices().nth(MAX_BODY) {
        Some((cut, _)) => format!("{}\u{2026}", text[..cut].trim_end()),
        None => text,
    }
}

fn file_rows(files: &[ModFile], now: i64) -> Vec<TextRow> {
    files
        .iter()
        .map(|f| TextRow {
            title: f.name.as_str().into(),
            meta: join([
                Some(fmt_size(Some(f.size))),
                Some(format!("{} downloads", fmt_count(f.downloads))),
                when(f.added, now),
            ])
            .into(),
            body: SharedString::default(),
        })
        .collect()
}

fn change_rows(entries: &[ChangelogEntry], now: i64) -> Vec<TextRow> {
    entries
        .iter()
        .map(|e| {
            let title = match (e.title.trim(), e.version.as_deref()) {
                ("", Some(v)) => format!("Version {v}"),
                ("", None) => "Update".to_owned(),
                (t, _) => t.to_owned(),
            };
            let version = e
                .version
                .as_deref()
                .filter(|_| !e.title.trim().is_empty())
                .map(|v| format!("Version {v}"));
            let mut body: Vec<String> = e
                .changes
                .iter()
                .map(|(cat, text)| {
                    if cat.is_empty() {
                        format!("\u{2022} {text}")
                    } else {
                        format!("\u{2022} {cat}: {text}")
                    }
                })
                .collect();
            let text = plain(&e.text);
            if !text.is_empty() {
                body.push(text);
            }
            TextRow {
                title: title.into(),
                meta: join([version, when(e.added, now)]).into(),
                body: body.join("\n").into(),
            }
        })
        .collect()
}

fn comment_rows(comments: &[Comment], now: i64) -> Vec<TextRow> {
    comments
        .iter()
        .map(|c| {
            let author = if c.author.trim().is_empty() {
                "Anonymous"
            } else {
                c.author.trim()
            };
            TextRow {
                title: author.into(),
                meta: join([
                    c.pinned.then(|| "Pinned".to_owned()),
                    when(c.added, now),
                    (c.replies > 0).then(|| {
                        format!(
                            "{} {}",
                            c.replies,
                            if c.replies == 1 { "reply" } else { "replies" }
                        )
                    }),
                ])
                .into(),
                body: plain(&c.text).into(),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_show_size_downloads_and_age() {
        let rows = file_rows(
            &[ModFile {
                name: "a.zip".into(),
                size: 2_500_000,
                added: Some(1_000),
                downloads: 1_234,
            }],
            1_000 + 5 * 86_400,
        );
        assert_eq!(rows[0].title.as_str(), "a.zip");
        assert_eq!(
            rows[0].meta.as_str(),
            "2.5 MB \u{b7} 1,234 downloads \u{b7} 5 days ago"
        );
    }

    #[test]
    fn changelog_lists_changes_and_versions() {
        let e = ChangelogEntry {
            title: "Fix".into(),
            version: Some("1.2".into()),
            added: Some(0),
            changes: vec![
                ("Bugfix".into(), "Fixed it".into()),
                (String::new(), "Plain".into()),
            ],
            text: "<p>More <b>words</b></p>".into(),
        };
        let rows = change_rows(&[e], 120);
        assert_eq!(rows[0].title.as_str(), "Fix");
        assert_eq!(rows[0].meta.as_str(), "Version 1.2 \u{b7} 2 minutes ago");
        assert_eq!(
            rows[0].body.as_str(),
            "\u{2022} Bugfix: Fixed it\n\u{2022} Plain\nMore words"
        );
        let bare = ChangelogEntry {
            title: String::new(),
            version: Some("2".into()),
            added: None,
            changes: vec![],
            text: String::new(),
        };
        assert_eq!(change_rows(&[bare], 0)[0].title.as_str(), "Version 2");
    }

    #[test]
    fn comments_are_plain_text_with_author_and_replies() {
        let c = |author: &str, replies: u64, pinned: bool| Comment {
            author: author.into(),
            added: Some(0),
            replies,
            pinned,
            text: "<p>Hi<br>there &amp; <script>x()</script>bye</p>".into(),
        };
        let rows = comment_rows(&[c("Ann", 1, true), c(" ", 3, false)], 86_400);
        assert_eq!(rows[0].title.as_str(), "Ann");
        assert_eq!(
            rows[0].meta.as_str(),
            "Pinned \u{b7} 1 day ago \u{b7} 1 reply"
        );
        assert_eq!(rows[1].title.as_str(), "Anonymous");
        assert!(rows[1].meta.ends_with("3 replies"));
        assert!(!rows[0].body.contains('<') && rows[0].body.contains("there & "));
        assert!(!rows[0].body.contains("x()"));
    }

    #[test]
    fn long_bodies_are_cut() {
        let long = "word ".repeat(2_000);
        let out = plain(&long);
        assert!(out.chars().count() <= MAX_BODY + 1);
        assert!(out.ends_with('\u{2026}'));
    }

    #[test]
    fn pak_rows_group_folders_support_collapse_and_filter() {
        let paks = vec![VpkPakContents {
            pak_name: "pak01_dir.vpk".into(),
            enabled: true,
            total_size: 1_536,
            error: None,
            entries: vec![
                VpkFileEntry {
                    dir: String::new(),
                    name: "addoninfo.txt".into(),
                    full_path: "addoninfo.txt".into(),
                    size: 512,
                },
                VpkFileEntry {
                    dir: "scripts".into(),
                    name: "heroes.vdata_c".into(),
                    full_path: "scripts/heroes.vdata_c".into(),
                    size: 1_024,
                },
            ],
        }];

        let (rows, summary) = build_pak_rows(&paks, "", &HashSet::new());
        assert_eq!(summary, "1 pak \u{b7} 2 files \u{b7} 2 KB");
        assert_eq!(rows.len(), 4);
        assert!(rows[0].is_pak && rows[0].label == "pak01_dir.vpk");
        assert!(!rows[1].is_header && rows[1].label == "addoninfo.txt");
        assert!(rows[2].is_header && !rows[2].is_pak && rows[2].label == "scripts");
        assert!(!rows[3].is_header && rows[3].label == "heroes.vdata_c" && rows[3].indent == 2);

        let mut collapsed = HashSet::new();
        collapsed.insert("0:scripts".to_owned());
        let (rows_collapsed, _) = build_pak_rows(&paks, "", &collapsed);
        assert_eq!(rows_collapsed.len(), 3);
        assert!(rows_collapsed[2].collapsed);

        // Filtering auto-expands collapsed matching folders and hides non-matching entries.
        let (rows_filtered, filter_summary) = build_pak_rows(&paks, "vdata", &collapsed);
        assert_eq!(filter_summary, "Showing 1 of 2 files");
        assert_eq!(rows_filtered.len(), 3);
        assert_eq!(rows_filtered[2].label.as_str(), "heroes.vdata_c");
    }
}
