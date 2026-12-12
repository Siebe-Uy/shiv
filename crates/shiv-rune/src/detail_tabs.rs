//! Lazy-loaded Mod Detail tabs: Description, Files, Changelog, Comments, and VPK Pak contents.

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::Arc;

use rune::tok::{radius, type_};
use rune::{AppHandle, Cursor, El, ScrollSpec, TextEdit, col, el, icon, row, spacer, text};
use rune_kit::{Button, ButtonVariant, ControlSize, Kit, ScrollBar};
use shiv_api::{ChangelogEntry, Comment, Comments, ModFile, NativeListing, Page};
#[cfg(not(target_arch = "wasm32"))]
use shiv_api::{GameBananaClient, NativeSourceClient};
use shiv_app::describe::{to_plain_text, to_plain_text_limited};
use shiv_app::format::{fmt_count, fmt_size};
use shiv_app::game_locator::locate_game;
use shiv_app::runtime::{release_freed_memory, spawn_worker};
use shiv_core::registry::AddedSource;
use shiv_core::vpk_inspect::{self, VpkPakContents};

use crate::i18n;
use crate::icons;
use crate::theme::Palette;
use crate::ui_kit::{self, KICKER, MICRO_MONO};

const MAX_BODY: usize = 3_000;

/// Active tab inside Mod Detail.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum DetailTab {
    #[default]
    Description,
    Files,
    Changelog,
    Comments,
    PakContents,
}

/// Source backing a mod's remote/local tabs.
#[derive(Clone)]
pub(crate) enum TabTarget {
    GameBanana {
        remote_id: String,
        audio: bool,
    },
    Registry {
        source: Box<AddedSource>,
        listing: Box<NativeListing>,
    },
    Local {
        vpks: Vec<(PathBuf, bool)>,
    },
}

/// Load phase for each lazy remote/local tab.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) enum TabStatus {
    #[default]
    Idle,
    Loading,
    Ready,
    Hidden,
    Failed(String),
}

enum CachedPakRow {
    Dir {
        folder_key: String,
        dir_label: String,
        collapsed: bool,
    },
    File {
        name: String,
        size: String,
    },
}

struct CachedPakGroup {
    pak_name: String,
    enabled: bool,
    summary: String,
    error: Option<String>,
    rows: Vec<CachedPakRow>,
}

#[derive(Default)]
struct PakRowsCache {
    generation: u64,
    pak_version: u64,
    query: String,
    groups: Vec<CachedPakGroup>,
    total_files: usize,
    total_bytes: u64,
}

/// Complete lazy tab state for the open Mod Detail page.
pub(crate) struct DetailTabsState {
    pub(crate) generation: u64,
    pub(crate) active: DetailTab,
    pub(crate) target: Option<TabTarget>,
    pub(crate) installed_id: Option<String>,
    pub(crate) description_plain: Option<String>,
    pub(crate) files_status: TabStatus,
    pub(crate) files: Vec<ModFile>,
    pub(crate) changes_status: TabStatus,
    pub(crate) changes: Vec<ChangelogEntry>,
    pub(crate) changes_page: u32,
    pub(crate) changes_complete: bool,
    pub(crate) comments_status: TabStatus,
    pub(crate) comments: Vec<Comment>,
    pub(crate) comments_page: u32,
    pub(crate) comments_complete: bool,
    pub(crate) pak_status: TabStatus,
    pub(crate) paks: Vec<VpkPakContents>,
    pub(crate) pak_collapsed: BTreeSet<String>,
    pub(crate) pak_filter: TextEdit,
    pak_version: u64,
    pak_rows_cache: RefCell<PakRowsCache>,
    #[cfg(not(target_arch = "wasm32"))]
    gb_client: Arc<GameBananaClient>,
}

impl DetailTabsState {
    pub(crate) fn new() -> Self {
        Self {
            generation: 0,
            active: DetailTab::Description,
            target: None,
            installed_id: None,
            description_plain: None,
            files_status: TabStatus::Idle,
            files: Vec::new(),
            changes_status: TabStatus::Idle,
            changes: Vec::new(),
            changes_page: 0,
            changes_complete: true,
            comments_status: TabStatus::Idle,
            comments: Vec::new(),
            comments_page: 0,
            comments_complete: true,
            pak_status: TabStatus::Idle,
            paks: Vec::new(),
            pak_collapsed: BTreeSet::new(),
            pak_filter: TextEdit::new(""),
            pak_version: 0,
            pak_rows_cache: RefCell::new(PakRowsCache::default()),
            #[cfg(not(target_arch = "wasm32"))]
            gb_client: Arc::new(GameBananaClient::default()),
        }
    }

    pub(crate) fn open_mod(
        &mut self,
        target: TabTarget,
        installed_id: Option<String>,
        description: Option<&str>,
        initial_tab: DetailTab,
    ) {
        self.generation = self.generation.wrapping_add(1);
        self.active = initial_tab;
        self.target = Some(target);
        self.installed_id = installed_id;
        self.description_plain = description.map(to_plain_text).filter(|s| !s.is_empty());
        self.files_status = TabStatus::Idle;
        self.files.clear();
        self.changes_status = TabStatus::Idle;
        self.changes.clear();
        self.changes_page = 0;
        self.changes_complete = true;
        self.comments_status = TabStatus::Idle;
        self.comments.clear();
        self.comments_page = 0;
        self.comments_complete = true;
        self.pak_status = TabStatus::Idle;
        self.paks.clear();
        self.pak_collapsed.clear();
        self.pak_filter.text.clear();
        self.pak_version = self.pak_version.wrapping_add(1);
    }

    pub(crate) fn close(&mut self) {
        let had_heavy = !self.files.is_empty()
            || !self.changes.is_empty()
            || !self.comments.is_empty()
            || !self.paks.is_empty()
            || !self.pak_collapsed.is_empty();
        self.generation = self.generation.wrapping_add(1);
        self.target = None;
        self.description_plain = None;
        self.files.clear();
        self.files.shrink_to_fit();
        self.changes.clear();
        self.changes.shrink_to_fit();
        self.comments.clear();
        self.comments.shrink_to_fit();
        self.paks.clear();
        self.paks.shrink_to_fit();
        self.pak_collapsed = BTreeSet::new();
        self.pak_filter.text.clear();
        self.pak_version = self.pak_version.wrapping_add(1);
        {
            let mut cache = self.pak_rows_cache.borrow_mut();
            cache.groups.clear();
            cache.groups.shrink_to_fit();
            cache.query.clear();
        }
        if had_heavy {
            release_freed_memory();
        }
    }

    pub(crate) fn has_files(&self) -> bool {
        matches!(self.target, Some(TabTarget::GameBanana { .. }))
    }

    pub(crate) fn has_changelog(&self) -> bool {
        matches!(
            self.target,
            Some(TabTarget::GameBanana { .. } | TabTarget::Registry { .. })
        )
    }

    pub(crate) fn has_comments(&self) -> bool {
        matches!(self.target, Some(TabTarget::GameBanana { .. }))
    }

    pub(crate) fn has_paks(&self) -> bool {
        self.installed_id.is_some() || matches!(self.target, Some(TabTarget::Local { .. }))
    }

    pub(crate) fn toggle_pak_folder(&mut self, key: &str) {
        if !self.pak_collapsed.remove(key) {
            self.pak_collapsed.insert(key.to_owned());
        }
        self.pak_version = self.pak_version.wrapping_add(1);
    }

    fn ensure_pak_rows(&self, query: &str) {
        let mut cache = self.pak_rows_cache.borrow_mut();
        if cache.generation == self.generation
            && cache.pak_version == self.pak_version
            && cache.query == query
        {
            return;
        }
        let mut total_files = 0usize;
        let mut total_bytes = 0u64;
        let mut groups = Vec::with_capacity(self.paks.len());
        for pak in &self.paks {
            total_files += pak.entries.len();
            total_bytes += pak.total_size;
            let summary = format!(
                "{} files  \u{b7}  {}",
                pak.entries.len(),
                fmt_size(Some(pak.total_size))
            );
            let mut rows = Vec::new();
            if pak.error.is_none() {
                let mut current_dir: Option<&str> = None;
                let mut count = 0usize;
                for entry in &pak.entries {
                    if !query.is_empty() && !entry.full_path.to_ascii_lowercase().contains(query) {
                        continue;
                    }
                    let mut folder_collapsed = false;
                    if query.is_empty() {
                        let folder_key = format!("{}/{}", pak.pak_name, entry.dir);
                        folder_collapsed = self.pak_collapsed.contains(&folder_key);
                        if current_dir != Some(entry.dir.as_str()) {
                            current_dir = Some(entry.dir.as_str());
                            let dir_label = if entry.dir.is_empty() {
                                "/".to_owned()
                            } else {
                                entry.dir.clone()
                            };
                            rows.push(CachedPakRow::Dir {
                                folder_key,
                                dir_label,
                                collapsed: folder_collapsed,
                            });
                        }
                    }
                    if !folder_collapsed {
                        rows.push(CachedPakRow::File {
                            name: entry.name.clone(),
                            size: fmt_size(Some(entry.size)),
                        });
                    }
                    count += 1;
                    if count >= 350 {
                        break;
                    }
                }
            }
            groups.push(CachedPakGroup {
                pak_name: pak.pak_name.clone(),
                enabled: pak.enabled,
                summary,
                error: pak.error.clone(),
                rows,
            });
        }
        cache.generation = self.generation;
        cache.pak_version = self.pak_version;
        query.clone_into(&mut cache.query);
        cache.groups = groups;
        cache.total_files = total_files;
        cache.total_bytes = total_bytes;
    }
}

pub(crate) fn select_tab<S: 'static>(
    s: &mut S,
    tab: DetailTab,
    lens: fn(&mut S) -> &mut DetailTabsState,
    handle: Option<AppHandle<S>>,
) {
    let st = lens(s);
    st.active = tab;
    let should_fetch = match tab {
        DetailTab::Description => false,
        DetailTab::Files => st.files_status == TabStatus::Idle,
        DetailTab::Changelog => st.changes_status == TabStatus::Idle,
        DetailTab::Comments => st.comments_status == TabStatus::Idle,
        DetailTab::PakContents => st.pak_status == TabStatus::Idle,
    };
    if should_fetch {
        fetch_tab(s, tab, false, lens, handle);
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn fetch_changelog_blocking(
    client: &GameBananaClient,
    target: TabTarget,
    page: u32,
) -> Result<Page<ChangelogEntry>, String> {
    match target {
        TabTarget::GameBanana { remote_id, audio } => client
            .changelog(&remote_id, audio, page)
            .map_err(|e| e.to_string()),
        TabTarget::Registry { source, listing } => {
            let native = NativeSourceClient::default();
            let desc = native
                .fetch_descriptor(&source.descriptor_url)
                .map_err(|e| e.to_string())?;
            let list = native
                .fetch_release_history(&desc, &listing)
                .map_err(|e| e.to_string())?;
            let items = list
                .into_iter()
                .map(|r| ChangelogEntry {
                    title: r.version.clone().unwrap_or_else(|| r.id.clone()),
                    version: r.version,
                    added: None,
                    changes: Vec::new(),
                    text: r.changelog.unwrap_or_default(),
                })
                .collect::<Vec<_>>();
            let total = u64::try_from(items.len()).unwrap_or(0);
            Ok(Page {
                items,
                total,
                complete: true,
            })
        }
        TabTarget::Local { .. } => Ok(Page {
            items: Vec::new(),
            total: 0,
            complete: true,
        }),
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn fetch_files_tab<S: 'static>(
    st: &mut DetailTabsState,
    generation: u64,
    target: TabTarget,
    client: Arc<GameBananaClient>,
    lens: fn(&mut S) -> &mut DetailTabsState,
    handle: AppHandle<S>,
) {
    let TabTarget::GameBanana { remote_id, audio } = target else {
        return;
    };
    st.files_status = TabStatus::Loading;
    spawn_worker(
        "shiv-rune-tab-files",
        move || client.files(&remote_id, audio).map_err(|e| e.to_string()),
        move |res| {
            handle.update(move |app, _| {
                let t = lens(app);
                if t.generation != generation {
                    return;
                }
                match res {
                    Ok(Ok(list)) => {
                        t.files = list;
                        t.files_status = TabStatus::Ready;
                    }
                    Ok(Err(err)) | Err(err) => t.files_status = TabStatus::Failed(err),
                }
            });
        },
    );
}

#[cfg(not(target_arch = "wasm32"))]
fn fetch_changelog_tab<S: 'static>(
    st: &mut DetailTabsState,
    generation: u64,
    next_page: bool,
    target: TabTarget,
    client: Arc<GameBananaClient>,
    lens: fn(&mut S) -> &mut DetailTabsState,
    handle: AppHandle<S>,
) {
    let page = if next_page { st.changes_page + 1 } else { 1 };
    st.changes_status = TabStatus::Loading;
    spawn_worker(
        "shiv-rune-tab-changelog",
        move || {
            let mut pg = fetch_changelog_blocking(&client, target, page)?;
            for ch in &mut pg.items {
                if !ch.text.is_empty() {
                    ch.text = to_plain_text_limited(&ch.text, MAX_BODY);
                }
            }
            Ok::<Page<ChangelogEntry>, String>(pg)
        },
        move |res| {
            handle.update(move |app, _| {
                let t = lens(app);
                if t.generation != generation {
                    return;
                }
                match res {
                    Ok(Ok(pg)) => {
                        t.changes_page = page;
                        t.changes_complete = pg.complete;
                        if next_page {
                            t.changes.extend(pg.items);
                        } else {
                            t.changes = pg.items;
                        }
                        t.changes_status = TabStatus::Ready;
                    }
                    Ok(Err(err)) | Err(err) => t.changes_status = TabStatus::Failed(err),
                }
            });
        },
    );
}

#[cfg(not(target_arch = "wasm32"))]
fn fetch_comments_tab<S: 'static>(
    st: &mut DetailTabsState,
    generation: u64,
    next_page: bool,
    target: TabTarget,
    client: Arc<GameBananaClient>,
    lens: fn(&mut S) -> &mut DetailTabsState,
    handle: AppHandle<S>,
) {
    let TabTarget::GameBanana { remote_id, audio } = target else {
        return;
    };
    let page = if next_page { st.comments_page + 1 } else { 1 };
    st.comments_status = TabStatus::Loading;
    spawn_worker(
        "shiv-rune-tab-comments",
        move || {
            let mut comments = client
                .comments(&remote_id, audio, page)
                .map_err(|e| e.to_string())?;
            if let Comments::Page(pg) = &mut comments {
                for c in &mut pg.items {
                    if !c.text.is_empty() {
                        c.text = to_plain_text_limited(&c.text, MAX_BODY);
                    }
                }
            }
            Ok::<Comments, String>(comments)
        },
        move |res| {
            handle.update(move |app, _| {
                let t = lens(app);
                if t.generation != generation {
                    return;
                }
                match res {
                    Ok(Ok(Comments::Hidden)) => t.comments_status = TabStatus::Hidden,
                    Ok(Ok(Comments::Page(pg))) => {
                        t.comments_page = page;
                        t.comments_complete = pg.complete;
                        if next_page {
                            t.comments.extend(pg.items);
                        } else {
                            t.comments = pg.items;
                        }
                        t.comments_status = TabStatus::Ready;
                    }
                    Ok(Err(err)) | Err(err) => t.comments_status = TabStatus::Failed(err),
                }
            });
        },
    );
}

fn fetch_paks_tab<S: 'static>(
    st: &mut DetailTabsState,
    generation: u64,
    target: TabTarget,
    installed_id: Option<String>,
    lens: fn(&mut S) -> &mut DetailTabsState,
    handle: AppHandle<S>,
) {
    st.pak_status = TabStatus::Loading;
    spawn_worker(
        "shiv-rune-tab-paks",
        move || {
            if let TabTarget::Local { vpks } = target {
                Ok::<Vec<VpkPakContents>, String>(vpk_inspect::inspect_vpks(&vpks))
            } else {
                let paths = locate_game().map_err(|e| e.to_string())?;
                let id =
                    installed_id.ok_or_else(|| i18n::detail_tabs_not_installed().to_owned())?;
                Ok(vpk_inspect::inspect_mod(&paths.addons, &id))
            }
        },
        move |res| {
            handle.update(move |app, _| {
                let t = lens(app);
                if t.generation != generation {
                    return;
                }
                match res {
                    Ok(Ok(paks)) => {
                        t.paks = paks;
                        t.pak_version = t.pak_version.wrapping_add(1);
                        t.pak_status = TabStatus::Ready;
                    }
                    Ok(Err(err)) | Err(err) => t.pak_status = TabStatus::Failed(err),
                }
            });
        },
    );
}

#[cfg(target_arch = "wasm32")]
pub(crate) fn fetch_tab<S: 'static>(
    _s: &mut S,
    _tab: DetailTab,
    _next_page: bool,
    _lens: fn(&mut S) -> &mut DetailTabsState,
    _handle: Option<AppHandle<S>>,
) {
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn fetch_tab<S: 'static>(
    s: &mut S,
    tab: DetailTab,
    next_page: bool,
    lens: fn(&mut S) -> &mut DetailTabsState,
    handle: Option<AppHandle<S>>,
) {
    let Some(handle) = handle else {
        return;
    };
    let st = lens(s);
    let generation = st.generation;
    let Some(target) = st.target.clone() else {
        return;
    };
    let installed_id = st.installed_id.clone();
    let client = Arc::clone(&st.gb_client);

    match tab {
        DetailTab::Description => {}
        DetailTab::Files => fetch_files_tab(st, generation, target, client, lens, handle),
        DetailTab::Changelog => {
            fetch_changelog_tab(st, generation, next_page, target, client, lens, handle);
        }
        DetailTab::Comments => {
            fetch_comments_tab(st, generation, next_page, target, client, lens, handle);
        }
        DetailTab::PakContents => {
            fetch_paks_tab(st, generation, target, installed_id, lens, handle);
        }
    }
}

/// Renders the tab strip and the active tab body inside Mod Detail.
pub(crate) fn tabs_panel<S: 'static>(
    tabs: &DetailTabsState,
    p: &Palette,
    kit: &Kit,
    read_tabs: fn(&S) -> &DetailTabsState,
    write_tabs: fn(&mut S) -> &mut DetailTabsState,
    handle_of: fn(&S) -> Option<AppHandle<S>>,
) -> El {
    let mut tab_bar = row().key("detail-tabs").w_full().gap(6.0).center_y();
    let candidates = [
        (
            DetailTab::Description,
            "Description",
            i18n::detail_tab_description(),
            true,
        ),
        (
            DetailTab::Files,
            "Files",
            i18n::detail_tab_files(),
            tabs.has_files(),
        ),
        (
            DetailTab::Changelog,
            "Changelog",
            i18n::detail_tab_changelog(),
            tabs.has_changelog(),
        ),
        (
            DetailTab::Comments,
            "Comments",
            i18n::detail_tab_comments(),
            tabs.has_comments(),
        ),
        (
            DetailTab::PakContents,
            "Pak contents",
            i18n::detail_tab_pak_contents(),
            tabs.has_paks(),
        ),
    ];
    for (tab, key_suffix, label, enabled) in candidates {
        if !enabled {
            continue;
        }
        let active = tabs.active == tab;
        tab_bar = tab_bar.child(
            el().key(format!("detail-tab-{key_suffix}"))
                .px(12.0)
                .py(6.0)
                .cursor(Cursor::Pointer)
                .radius(radius::SM)
                .fill(if active { p.accent } else { p.pill })
                .border(1.0, if active { p.accent } else { p.border })
                .hover_fill(if active { p.accent } else { p.pill_hover })
                .child(text(label).font(type_::LABEL).color(if active {
                    p.accent_fg
                } else {
                    p.text_muted
                }))
                .on_press(move |s: &mut S| select_tab(s, tab, write_tabs, handle_of(s))),
        );
    }

    let body = match tabs.active {
        DetailTab::Description => description_body(tabs, p, kit),
        DetailTab::Files => files_body(tabs, p, kit, write_tabs, handle_of),
        DetailTab::Changelog => changelog_body(tabs, p, kit, write_tabs, handle_of),
        DetailTab::Comments => comments_body(tabs, p, kit, write_tabs, handle_of),
        DetailTab::PakContents => pak_contents_body(tabs, p, kit, read_tabs, write_tabs, handle_of),
    };

    col()
        .w_full()
        .grow(1.0)
        .shrink()
        .min_h(0.0)
        .gap(12.0)
        .padding(18.0)
        .radius(radius::MD)
        .continuous_corners()
        .fill(p.surface)
        .border(1.0, p.border)
        .child(tab_bar)
        .child(body)
}

fn description_body(tabs: &DetailTabsState, p: &Palette, kit: &Kit) -> El {
    let body = tabs
        .description_plain
        .as_deref()
        .unwrap_or_else(|| i18n::no_description());

    col()
        .w_full()
        .grow(1.0)
        .shrink()
        .min_h(0.0)
        .gap(8.0)
        .child(
            text(i18n::detail_description())
                .font(KICKER)
                .color(p.text_subtle),
        )
        .child(
            col()
                .key("detail-desc-scroll")
                .w_full()
                .grow(1.0)
                .shrink()
                .min_h(0.0)
                .scroll(ScrollSpec {
                    stick_bottom: false,
                })
                .child(
                    el().w_full().pr(14.0).child(
                        text(body.to_owned())
                            .font(type_::BODY)
                            .color(p.text)
                            .w_full()
                            .wrap(),
                    ),
                )
                .scroll_bar_styled(ui_kit::scrollbar_style(p, kit)),
        )
}

fn files_body<S: 'static>(
    tabs: &DetailTabsState,
    p: &Palette,
    kit: &Kit,
    write_tabs: fn(&mut S) -> &mut DetailTabsState,
    handle_of: fn(&S) -> Option<AppHandle<S>>,
) -> El {
    match &tabs.files_status {
        TabStatus::Idle | TabStatus::Loading => loading_box(i18n::detail_tabs_loading_files(), p),
        TabStatus::Failed(err) => error_box(err, DetailTab::Files, p, kit, write_tabs, handle_of),
        TabStatus::Hidden | TabStatus::Ready => {
            if tabs.files.is_empty() {
                return empty_box(i18n::detail_tabs_no_files(), p);
            }
            let mut list = col().w_full().gap(8.0).pr(14.0);
            for (idx, f) in tabs.files.iter().enumerate() {
                list = list.child(
                    row()
                        .key(format!("file-{idx}"))
                        .w_full()
                        .padding(12.0)
                        .gap(12.0)
                        .center_y()
                        .radius(radius::SM)
                        .fill(p.sunken)
                        .border(1.0, p.border)
                        .child(
                            text(f.name.clone())
                                .font(type_::LABEL)
                                .color(p.text)
                                .grow(1.0)
                                .min_w(0.0)
                                .shrink()
                                .truncate(),
                        )
                        .child(
                            text(fmt_size(Some(f.size)))
                                .font(MICRO_MONO)
                                .color(p.accent),
                        )
                        .child(
                            text(i18n::detail_tabs_downloads_short(&fmt_count(f.downloads)))
                                .font(MICRO_MONO)
                                .color(p.text_muted),
                        ),
                );
            }
            col()
                .w_full()
                .grow(1.0)
                .shrink()
                .min_h(0.0)
                .scroll(ScrollSpec {
                    stick_bottom: false,
                })
                .child(list)
                .scroll_bar_styled(ui_kit::scrollbar_style(p, kit))
        }
    }
}

fn changelog_body<S: 'static>(
    tabs: &DetailTabsState,
    p: &Palette,
    kit: &Kit,
    write_tabs: fn(&mut S) -> &mut DetailTabsState,
    handle_of: fn(&S) -> Option<AppHandle<S>>,
) -> El {
    if matches!(tabs.changes_status, TabStatus::Idle | TabStatus::Loading)
        && tabs.changes.is_empty()
    {
        return loading_box(i18n::detail_tabs_loading_changelog(), p);
    }
    if let TabStatus::Failed(err) = &tabs.changes_status
        && tabs.changes.is_empty()
    {
        return error_box(err, DetailTab::Changelog, p, kit, write_tabs, handle_of);
    }
    if tabs.changes.is_empty() {
        return empty_box(i18n::detail_tabs_no_changelog(), p);
    }
    let mut list = col().w_full().gap(10.0).pr(14.0);
    for (idx, ch) in tabs.changes.iter().enumerate() {
        let mut items = col().w_full().gap(4.0);
        for (cat, txt) in &ch.changes {
            items = items.child(
                text(format!("[{cat}] {txt}"))
                    .font(type_::LABEL)
                    .color(p.text_muted)
                    .w_full()
                    .wrap(),
            );
        }
        if !ch.text.is_empty() {
            items = items.child(
                text(ch.text.clone())
                    .font(type_::LABEL)
                    .color(p.text)
                    .w_full()
                    .wrap(),
            );
        }
        list = list.child(
            col()
                .key(format!("chg-{idx}"))
                .w_full()
                .padding(12.0)
                .gap(6.0)
                .radius(radius::SM)
                .fill(p.sunken)
                .border(1.0, p.border)
                .child(
                    row()
                        .w_full()
                        .gap(8.0)
                        .center_y()
                        .child(text(ch.title.clone()).font(type_::LABEL).color(p.text))
                        .child(spacer())
                        .child(
                            text(ch.version.clone().unwrap_or_default())
                                .font(MICRO_MONO)
                                .color(p.accent),
                        ),
                )
                .child(items),
        );
    }
    if !tabs.changes_complete {
        list = list.child(
            el().key("chg-more").child(
                Button::new(i18n::load_more_label())
                    .variant(ButtonVariant::Outline)
                    .control_size(ControlSize::Regular)
                    .on_press(move |s: &mut S| {
                        fetch_tab(s, DetailTab::Changelog, true, write_tabs, handle_of(s));
                    })
                    .build(kit),
            ),
        );
    }
    col()
        .w_full()
        .grow(1.0)
        .shrink()
        .min_h(0.0)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .child(list)
        .scroll_bar_styled(ui_kit::scrollbar_style(p, kit))
}

fn comments_body<S: 'static>(
    tabs: &DetailTabsState,
    p: &Palette,
    kit: &Kit,
    write_tabs: fn(&mut S) -> &mut DetailTabsState,
    handle_of: fn(&S) -> Option<AppHandle<S>>,
) -> El {
    if tabs.comments_status == TabStatus::Hidden {
        return empty_box(i18n::detail_tabs_comments_hidden(), p);
    }
    if matches!(tabs.comments_status, TabStatus::Idle | TabStatus::Loading)
        && tabs.comments.is_empty()
    {
        return loading_box(i18n::detail_tabs_loading_comments(), p);
    }
    if let TabStatus::Failed(err) = &tabs.comments_status
        && tabs.comments.is_empty()
    {
        return error_box(err, DetailTab::Comments, p, kit, write_tabs, handle_of);
    }
    if tabs.comments.is_empty() {
        return empty_box(i18n::detail_tabs_no_comments(), p);
    }
    let mut list = col().w_full().gap(10.0).pr(14.0);
    for (idx, c) in tabs.comments.iter().enumerate() {
        list = list.child(
            col()
                .key(format!("cmt-{idx}"))
                .w_full()
                .padding(12.0)
                .gap(6.0)
                .radius(radius::SM)
                .fill(p.sunken)
                .border(1.0, p.border)
                .child(
                    row()
                        .w_full()
                        .gap(8.0)
                        .center_y()
                        .child(text(c.author.clone()).font(type_::LABEL).color(p.accent))
                        .child(spacer())
                        .child(
                            text(if c.replies > 0 {
                                i18n::detail_tabs_replies_count(c.replies)
                            } else {
                                String::new()
                            })
                            .font(MICRO_MONO)
                            .color(p.text_subtle),
                        ),
                )
                .child(
                    text(c.text.clone())
                        .font(type_::LABEL)
                        .color(p.text)
                        .w_full()
                        .wrap(),
                ),
        );
    }
    if !tabs.comments_complete {
        list = list.child(
            el().key("cmt-more").child(
                Button::new(i18n::load_more_label())
                    .variant(ButtonVariant::Outline)
                    .control_size(ControlSize::Regular)
                    .on_press(move |s: &mut S| {
                        fetch_tab(s, DetailTab::Comments, true, write_tabs, handle_of(s));
                    })
                    .build(kit),
            ),
        );
    }
    col()
        .w_full()
        .grow(1.0)
        .shrink()
        .min_h(0.0)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .child(list)
        .scroll_bar_styled(ui_kit::scrollbar_style(p, kit))
}

fn pak_group_rows<S: 'static>(
    group: &CachedPakGroup,
    p: &Palette,
    write_tabs: fn(&mut S) -> &mut DetailTabsState,
) -> Vec<El> {
    let header = row()
        .w_full()
        .padding(10.0)
        .gap(8.0)
        .center_y()
        .radius(radius::SM)
        .fill(p.surface_raised)
        .border(1.0, p.border_strong)
        .child(
            text(group.pak_name.clone())
                .font(MICRO_MONO)
                .color(p.accent),
        )
        .child(ui_kit::pill(
            if group.enabled {
                i18n::enabled_label()
            } else {
                i18n::disabled_label()
            },
            if group.enabled { p.ok_soft } else { p.pill },
            p.border,
            if group.enabled { p.ok } else { p.text_muted },
        ))
        .child(spacer())
        .child(
            text(group.summary.clone())
                .font(MICRO_MONO)
                .color(p.text_muted),
        );
    let mut out = Vec::with_capacity(group.rows.len() + 2);
    out.push(header);
    if let Some(err) = group.error.as_deref() {
        out.push(text(err.to_owned()).font(type_::LABEL).color(p.danger));
        return out;
    }
    for row_item in &group.rows {
        match row_item {
            CachedPakRow::Dir {
                folder_key,
                dir_label,
                collapsed,
            } => {
                let fk = folder_key.clone();
                out.push(
                    row()
                        .key(format!("pdir-{folder_key}"))
                        .w_full()
                        .px(8.0)
                        .py(4.0)
                        .gap(6.0)
                        .center_y()
                        .cursor(Cursor::Pointer)
                        .hover_fill(p.pill)
                        .radius(4.0)
                        .child(icon(&icons::FOLDER, 12.0).color(p.accent))
                        .child(text(dir_label.clone()).font(MICRO_MONO).color(p.text))
                        .child(spacer())
                        .child(
                            text(if *collapsed {
                                i18n::detail_tabs_collapsed()
                            } else {
                                i18n::detail_tabs_open()
                            })
                            .font(type_::LABEL)
                            .color(p.text_subtle),
                        )
                        .on_press(move |s: &mut S| write_tabs(s).toggle_pak_folder(&fk)),
                );
            }
            CachedPakRow::File { name, size } => {
                out.push(
                    row()
                        .w_full()
                        .px(16.0)
                        .py(2.0)
                        .gap(8.0)
                        .center_y()
                        .child(
                            text(name.clone())
                                .font(type_::LABEL.mono())
                                .color(p.text_muted)
                                .grow(1.0)
                                .min_w(0.0)
                                .shrink()
                                .truncate(),
                        )
                        .child(text(size.clone()).font(MICRO_MONO).color(p.text_subtle)),
                );
            }
        }
    }
    out
}

fn pak_contents_body<S: 'static>(
    tabs: &DetailTabsState,
    p: &Palette,
    kit: &Kit,
    read_tabs: fn(&S) -> &DetailTabsState,
    write_tabs: fn(&mut S) -> &mut DetailTabsState,
    handle_of: fn(&S) -> Option<AppHandle<S>>,
) -> El {
    match &tabs.pak_status {
        TabStatus::Idle | TabStatus::Loading => {
            return loading_box(i18n::detail_tabs_inspecting_vpks(), p);
        }
        TabStatus::Failed(err) => {
            return error_box(err, DetailTab::PakContents, p, kit, write_tabs, handle_of);
        }
        TabStatus::Hidden | TabStatus::Ready => {}
    }

    let query = tabs.pak_filter.text.trim().to_ascii_lowercase();
    tabs.ensure_pak_rows(&query);
    let cache = tabs.pak_rows_cache.borrow();
    let total_paks = cache.groups.len();
    let total_files = cache.total_files;
    let total_bytes = cache.total_bytes;

    let filter_box = ui_kit::InputSpec::new(
        "pak-filter-input",
        &tabs.pak_filter,
        i18n::detail_tabs_filter_placeholder(),
        move |s: &mut S| &mut write_tabs(s).pak_filter,
    )
    .clear_button(true)
    .on_clear(move |s: &mut S, _| {
        write_tabs(s).pak_filter.text.clear();
    })
    .build(p, kit);

    let mut list = col().w_full().gap(8.0).pr(14.0);
    for group in &cache.groups {
        list = list.children(pak_group_rows(group, p, write_tabs));
    }
    drop(cache);

    let _ = read_tabs;
    col()
        .w_full()
        .grow(1.0)
        .shrink()
        .min_h(0.0)
        .gap(8.0)
        .child(
            row()
                .w_full()
                .gap(10.0)
                .center_y()
                .child(el().grow(1.0).min_w(0.0).child(filter_box))
                .child(
                    text(format!(
                        "{} \u{b7} {} \u{b7} {}",
                        i18n::detail_tabs_paks_count(total_paks),
                        i18n::detail_tabs_files_count(total_files),
                        fmt_size(Some(total_bytes))
                    ))
                    .font(MICRO_MONO)
                    .color(p.text_muted),
                ),
        )
        .child(
            col()
                .w_full()
                .grow(1.0)
                .shrink()
                .min_h(0.0)
                .scroll(ScrollSpec {
                    stick_bottom: false,
                })
                .child(list)
                .scroll_bar_styled(ui_kit::scrollbar_style(p, kit)),
        )
}

fn loading_box(msg: &str, p: &Palette) -> El {
    el().w_full()
        .grow(1.0)
        .center()
        .child(text(msg.to_owned()).font(type_::LABEL).color(p.text_muted))
}

fn empty_box(msg: &str, p: &Palette) -> El {
    el().w_full()
        .grow(1.0)
        .center()
        .child(text(msg.to_owned()).font(type_::LABEL).color(p.text_muted))
}

fn error_box<S: 'static>(
    err: &str,
    tab: DetailTab,
    p: &Palette,
    kit: &Kit,
    write_tabs: fn(&mut S) -> &mut DetailTabsState,
    handle_of: fn(&S) -> Option<AppHandle<S>>,
) -> El {
    col()
        .w_full()
        .grow(1.0)
        .center()
        .gap(10.0)
        .child(
            text(err.to_owned())
                .font(type_::LABEL)
                .color(p.danger)
                .wrap(),
        )
        .child(
            el().key("tab-retry").child(
                Button::new(i18n::retry())
                    .variant(ButtonVariant::Outline)
                    .control_size(ControlSize::Regular)
                    .on_press(move |s: &mut S| fetch_tab(s, tab, false, write_tabs, handle_of(s)))
                    .build(kit),
            ),
        )
}
