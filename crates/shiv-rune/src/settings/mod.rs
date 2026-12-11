//! Settings screen: master-detail section rail with search, calm hairline-divided cards,
//! and anchored frosted popovers (including the searchable theme selector).

mod appearance;
mod discord;
mod kit;
mod sources;
mod system;
pub(crate) mod theme_picker;

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use rune::tok::TextStyle;
use rune::{Cursor, El, Icon, ScrollSpec, TextEdit, Tx, col, el, icon, row, text};
use rune_kit::{Kit, ScrollBar as _, TextInput};
use shiv_api::SourceDescriptor;
use shiv_app::rpc::RpcStatus;
use shiv_core::registry::{AddedSource, SourceDescriptorUpdate};
use shiv_core::settings::{AppSettings, HeroPortraitStyle, NavLayout, StartupScreen};
use shiv_core::steam_user::{SteamAccount, TrackerSite};

use self::kit::{
    GROUP_CAPS, HEADER_H, HELPER, INSET, NAV_WIDTH, PAGE_HEADER, PAGE_INSET, ROW_LABEL,
    ROW_LABEL_MED, search_box, selection_colors, tint,
};
use crate::i18n::{self, LangPref};
use crate::icons;
use crate::prefs::UiPrefs;
use crate::theme::{ColorMode, FontChoice, Palette, SystemThemeCtx, ThemeId};
use crate::ui_kit;
use crate::updater::UpdaterState;

pub(super) const KICKER: TextStyle = TextStyle::new(10.5, 700.0).mono().tracking(0.8);
pub(super) const CARD_TITLE: TextStyle = TextStyle::new(14.5, 650.0);
pub(super) const MICRO_MONO: TextStyle = TextStyle::new(10.5, 600.0).mono();
pub(super) const SOURCES_GUIDE_URL: &str =
    "https://github.com/baxter-society/shiv/blob/main/docs/mod-sources.md";
pub(super) const SOURCES_DOCS_URL: &str =
    "https://github.com/baxter-society/shiv/blob/main/docs/dmm-source-v1.md";

/// Primary Settings sidebar sections in display order.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum SettingsSection {
    #[default]
    Appearance,
    General,
    Game,
    Integrations,
    Updates,
}

impl SettingsSection {
    pub(crate) const ALL: [Self; 5] = [
        Self::Appearance,
        Self::General,
        Self::Game,
        Self::Integrations,
        Self::Updates,
    ];

    const fn key(self) -> &'static str {
        match self {
            Self::Appearance => "appearance",
            Self::General => "general",
            Self::Game => "game",
            Self::Integrations => "integrations",
            Self::Updates => "updates",
        }
    }

    fn title(self) -> &'static str {
        match self {
            Self::Appearance => i18n::settings_nav_appearance(),
            Self::General => i18n::settings_nav_general(),
            Self::Game => i18n::settings_nav_game(),
            Self::Integrations => i18n::settings_nav_integrations(),
            Self::Updates => i18n::settings_nav_updates(),
        }
    }

    fn subtitle(self) -> &'static str {
        match self {
            Self::Appearance => i18n::settings_subtitle_appearance(),
            Self::General => i18n::settings_subtitle_general(),
            Self::Game => i18n::settings_subtitle_game(),
            Self::Integrations => i18n::settings_subtitle_integrations(),
            Self::Updates => i18n::settings_subtitle_updates(),
        }
    }

    const fn icon(self) -> &'static Icon {
        match self {
            Self::Appearance => &icons::APPEARANCE,
            Self::General => &icons::LAYOUT_NAV,
            Self::Game => &icons::FOLDER,
            Self::Integrations => &icons::PLUG,
            Self::Updates => &icons::UPDATE_ARROW,
        }
    }

    fn group_header(self) -> Option<&'static str> {
        match self {
            Self::Appearance => Some(i18n::settings_group_app()),
            Self::Game => Some(i18n::settings_group_deadlock()),
            Self::Updates => Some(i18n::settings_group_system()),
            Self::General | Self::Integrations => None,
        }
    }
}

/// Mutually exclusive anchored Settings choice popovers (the Theme picker has its own explicit
/// state machine in [`theme_picker::ThemePickerState`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SettingsPopover {
    Font,
    Language,
    StartupScreen,
    RpcPortrait,
    RpcProfile,
}

/// Optional shell/navigation sections that can be hidden in Settings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum HiddenSection {
    Crosshair,
    CompLock,
    Performance,
    Repair,
    Profiles,
    Activity,
    TrackerLinks,
}

/// Interactive state for the Settings page and Browse custom registry manager.
#[allow(
    clippy::struct_excessive_bools,
    reason = "independent UI busy, copied, and URI registration flags"
)]
pub(crate) struct SettingsUiState {
    pub(crate) active_section: SettingsSection,
    pub(crate) search: TextEdit,
    pub(crate) open_popover: Option<SettingsPopover>,
    pub(crate) theme_picker: theme_picker::ThemePickerState,
    pub(crate) rpc_status: RpcStatus,
    pub(crate) rpc_steam_launch_cmd: String,
    pub(crate) rpc_cmd_copied: bool,
    pub(crate) detected_game_path: Option<PathBuf>,
    pub(crate) game_path_error: Option<String>,
    pub(crate) game_path_input: TextEdit,
    pub(crate) steam_accounts: Vec<SteamAccount>,
    pub(crate) steam_id_input: TextEdit,
    pub(crate) saved_sources: Vec<AddedSource>,
    pub(crate) source_counts: BTreeMap<(String, String), usize>,
    pub(crate) add_source_input: TextEdit,
    pub(crate) add_source_busy: bool,
    pub(crate) add_source_status: Option<String>,
    pub(crate) pending_source_review: Option<SourceDescriptor>,
    pub(crate) pending_source_updates: Vec<SourceDescriptorUpdate>,
    pub(crate) dismissed_source_updates: BTreeSet<(String, String)>,
    pub(crate) active_source_update: Option<SourceDescriptorUpdate>,
    pub(crate) uri_registered: bool,
    pub(crate) uri_busy: bool,
    pub(crate) uri_error: Option<String>,
    pub(crate) changelog_expanded: bool,
    pub(crate) updated_from_version: Option<String>,
}

impl SettingsUiState {
    pub(crate) fn new(app: &AppSettings) -> Self {
        Self {
            active_section: SettingsSection::Appearance,
            search: TextEdit::new(""),
            open_popover: None,
            theme_picker: theme_picker::ThemePickerState::Closed,
            rpc_status: if app.discord_rpc.enabled {
                RpcStatus::Idle
            } else {
                RpcStatus::Disabled
            },
            rpc_steam_launch_cmd: "shiv --launch-with-command -- %command%".into(),
            rpc_cmd_copied: false,
            detected_game_path: None,
            game_path_error: None,
            game_path_input: TextEdit::new(app.game_path_override.as_deref().unwrap_or("")),
            steam_accounts: Vec::new(),
            steam_id_input: TextEdit::new(app.tracker.player_id_override.as_deref().unwrap_or("")),
            saved_sources: Vec::new(),
            source_counts: BTreeMap::new(),
            add_source_input: TextEdit::new(""),
            add_source_busy: false,
            add_source_status: None,
            pending_source_review: None,
            pending_source_updates: Vec::new(),
            dismissed_source_updates: BTreeSet::new(),
            active_source_update: None,
            uri_registered: false,
            uri_busy: false,
            uri_error: None,
            changelog_expanded: false,
            updated_from_version: None,
        }
    }

    pub(crate) fn seed_showcase(&mut self) {
        self.active_section = SettingsSection::Appearance;
        self.changelog_expanded = false;
        self.updated_from_version = None;
        self.search = TextEdit::new("");
        self.open_popover = None;
        self.theme_picker = theme_picker::ThemePickerState::Closed;
        self.rpc_status = RpcStatus::Disabled;
        self.rpc_steam_launch_cmd = "shiv --launch-with-command -- %command%".into();
        self.rpc_cmd_copied = false;
        self.detected_game_path = Some(PathBuf::from(
            "/home/player/.local/share/Steam/steamapps/common/Deadlock",
        ));
        self.game_path_error = None;
        self.steam_accounts = vec![SteamAccount {
            account_id: 123_456_789,
            persona_name: "Player".into(),
            account_name: "player".into(),
            most_recent: true,
            auto_login: true,
            timestamp: 0,
        }];
        let sample_src = AddedSource {
            descriptor_url: "https://mods.example.com/dmm-source.json".into(),
            origin: "https://mods.example.com".into(),
            source_id: "community-pack".into(),
            name: "Community Pack".into(),
            api_origins: vec!["https://mods.example.com".into()],
            download_origins: vec!["https://cdn.example.com".into()],
            enabled: true,
        };
        self.source_counts.clear();
        self.source_counts
            .insert((sample_src.origin.clone(), sample_src.source_id.clone()), 3);
        self.saved_sources = vec![sample_src];
    }
}

/// Typed host callbacks for all Settings controls.
pub(crate) struct Hooks<S: 'static> {
    pub(crate) select_section: fn(&mut S, SettingsSection),
    pub(crate) search_edit: fn(&mut S) -> &mut TextEdit,
    pub(crate) clear_search: fn(&mut S),
    pub(crate) toggle_popover: fn(&mut S, SettingsPopover),
    pub(crate) close_popover: fn(&mut S),
    pub(crate) mode: fn(&mut S, ColorMode, &mut Tx),
    pub(crate) font: fn(&mut S, FontChoice, &mut Tx),
    pub(crate) toggle_theme_picker: fn(&mut S, &mut Tx),
    pub(crate) theme_query_edit: fn(&mut S) -> Option<&mut TextEdit>,
    pub(crate) theme_query_changed: fn(&mut S, &mut Tx),
    pub(crate) theme_clear_query: fn(&mut S, &mut Tx),
    pub(crate) theme_hover: fn(&mut S, ThemeId, &mut Tx),
    pub(crate) theme_commit: fn(&mut S, ThemeId, &mut Tx),
    pub(crate) close_theme_picker: fn(&mut S),
    pub(crate) lang: fn(&mut S, LangPref),
    pub(crate) startup_screen: fn(&mut S, StartupScreen),
    pub(crate) show_nsfw_default: fn(&mut S, bool),
    pub(crate) nav_layout: fn(&mut S, NavLayout),
    pub(crate) toggle_compact: fn(&mut S),
    pub(crate) toggle_section: fn(&mut S, HiddenSection, bool),
    pub(crate) auto_updates: fn(&mut S, bool),
    pub(crate) check_updates: fn(&mut S),
    pub(crate) apply_update: fn(&mut S),
    pub(crate) cancel_update: fn(&mut S),
    pub(crate) restart_update: fn(&mut S),
    pub(crate) toggle_changelog_expanded: fn(&mut S),
    pub(crate) dismiss_whats_new: fn(&mut S),
    pub(crate) game_path_edit: fn(&mut S) -> &mut TextEdit,
    pub(crate) browse_game_path: fn(&mut S),
    pub(crate) apply_game_path: fn(&mut S),
    pub(crate) reset_game_path: fn(&mut S),
    pub(crate) rescan_steam: fn(&mut S),
    pub(crate) steam_id_edit: fn(&mut S) -> &mut TextEdit,
    pub(crate) apply_steam_id: fn(&mut S),
    pub(crate) clear_steam_id: fn(&mut S),
    pub(crate) pick_steam_account: fn(&mut S, u32),
    pub(crate) toggle_tracker_site: fn(&mut S, TrackerSite, bool),
    pub(crate) open_registries_in_browse: fn(&mut S),
    pub(crate) auto_fix_mods: fn(&mut S, bool),
    pub(crate) close_on_launch: fn(&mut S, bool),
    pub(crate) toggle_uri_handler: fn(&mut S),
    pub(crate) rpc_enabled: fn(&mut S, bool),
    pub(crate) rpc_show_hero_image: fn(&mut S, bool),
    pub(crate) rpc_show_match_timer: fn(&mut S, bool),
    pub(crate) rpc_portrait_style: fn(&mut S, HeroPortraitStyle),
    pub(crate) rpc_profile_site: fn(&mut S, Option<TrackerSite>),
    pub(crate) copy_rpc_steam_cmd: fn(&mut S),
}

impl<S: 'static> Clone for Hooks<S> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<S: 'static> Copy for Hooks<S> {}

/// Typed host callbacks for managing registries (rendered in Browse modal).
pub(crate) struct SourcesHooks<S: 'static> {
    pub(crate) gamebanana_enabled: fn(&mut S, bool),
    pub(crate) add_source_edit: fn(&mut S) -> &mut TextEdit,
    pub(crate) add_source: fn(&mut S),
    pub(crate) confirm_add_source: fn(&mut S),
    pub(crate) cancel_add_source: fn(&mut S),
    pub(crate) toggle_source: fn(&mut S, String, String, bool),
    pub(crate) remove_source: fn(&mut S, String, String),
    pub(crate) review_source_update: fn(&mut S, &str, &str),
    pub(crate) approve_source_update: fn(&mut S),
    pub(crate) keep_current_source_origins: fn(&mut S),
}

impl<S: 'static> Clone for SourcesHooks<S> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<S: 'static> Copy for SourcesHooks<S> {}

/// Bundled immutable snapshot handed to Settings view builders.
pub(crate) struct ViewCtx<'a> {
    pub(crate) p: &'a Palette,
    pub(crate) kit: &'a Kit,
    pub(crate) prefs: UiPrefs,
    pub(crate) app: &'a AppSettings,
    pub(crate) ui: &'a SettingsUiState,
    pub(crate) updater: &'a UpdaterState,
    pub(crate) sys_theme: SystemThemeCtx<'a>,
    pub(crate) stage_width: f32,
    pub(crate) window_size: (f32, f32),
    pub(crate) registries_count: usize,
    pub(crate) cache_counts: (usize, usize),
}

struct SearchHit {
    section: SettingsSection,
    label: &'static str,
    is_page: bool,
}

struct SearchEntry {
    section: SettingsSection,
    label: fn() -> &'static str,
    keywords: &'static str,
    is_page: bool,
}

const fn entry(
    section: SettingsSection,
    label: fn() -> &'static str,
    keywords: &'static str,
    is_page: bool,
) -> SearchEntry {
    SearchEntry {
        section,
        label,
        keywords,
        is_page,
    }
}

const SEARCH_ENTRIES: &[SearchEntry] = &[
    entry(
        SettingsSection::Appearance,
        i18n::settings_nav_appearance,
        "appearance theme dark light color mode omarchy palette font typography",
        true,
    ),
    entry(
        SettingsSection::Appearance,
        i18n::settings_label_color_mode,
        "dark light system color mode appearance",
        false,
    ),
    entry(
        SettingsSection::Appearance,
        i18n::settings_label_theme,
        "theme palette swatch brass complock deadchaps statlocker jade omarchy catppuccin nord dracula tokyo",
        false,
    ),
    entry(
        SettingsSection::Appearance,
        i18n::settings_label_font,
        "font typography inter geist plex jetbrains commit mono",
        false,
    ),
    entry(
        SettingsSection::General,
        i18n::settings_nav_general,
        "general language locale startup navigation sidebar topbar layout compact nsfw visibility sections",
        true,
    ),
    entry(
        SettingsSection::General,
        i18n::settings_label_language,
        "language locale i18n translation auto",
        false,
    ),
    entry(
        SettingsSection::General,
        i18n::settings_startup_screen,
        "startup start section default nsfw",
        false,
    ),
    entry(
        SettingsSection::General,
        i18n::settings_label_nav_layout,
        "sidebar top bar layout compact icon rail",
        false,
    ),
    entry(
        SettingsSection::General,
        i18n::settings_label_visible_sections,
        "hide show crosshair complock gameinfo repair profiles activity",
        false,
    ),
    entry(
        SettingsSection::Game,
        i18n::settings_nav_game,
        "game deadlock folder path launch auto-fix close browser 1-click uri links mod sources registries",
        true,
    ),
    entry(
        SettingsSection::Game,
        i18n::settings_label_game_folder,
        "deadlock path folder override browse detect",
        false,
    ),
    entry(
        SettingsSection::Game,
        i18n::settings_label_launch_behavior,
        "launch auto-fix repair close automatically",
        false,
    ),
    entry(
        SettingsSection::Game,
        i18n::settings_label_browser_links,
        "1-click uri protocol handler gamebanana dlmm grimoire",
        false,
    ),
    entry(
        SettingsSection::Game,
        i18n::settings_label_mod_sources,
        "mod sources registries custom dmm-source gamebanana",
        false,
    ),
    entry(
        SettingsSection::Integrations,
        i18n::settings_nav_integrations,
        "integrations steam account id tracker links discord rich presence rpc portrait timer condebug",
        true,
    ),
    entry(
        SettingsSection::Integrations,
        i18n::settings_label_steam_account,
        "steam account id3 id64 rescan override tracker",
        false,
    ),
    entry(
        SettingsSection::Integrations,
        i18n::settings_label_tracker_links,
        "deadlock labs deadchaps statlocker deadlock api tracker links",
        false,
    ),
    entry(
        SettingsSection::Integrations,
        i18n::settings_label_discord_rpc,
        "discord rich presence rpc hero portrait timer launch command condebug",
        false,
    ),
    entry(
        SettingsSection::Updates,
        i18n::settings_nav_updates,
        "updates version release upgrade check changelog notes history runtime memory gpu cache",
        true,
    ),
    entry(
        SettingsSection::Updates,
        i18n::settings_label_updates,
        "version release check auto update download restart",
        false,
    ),
    entry(
        SettingsSection::Updates,
        i18n::settings_updates_changelog,
        "changelog release notes whats new history version features fixes",
        false,
    ),
    entry(
        SettingsSection::Updates,
        i18n::settings_label_runtime,
        "runtime memory renderer gpu textures cache",
        false,
    ),
];

fn settings_search_hits(query: &str) -> Vec<SearchHit> {
    let q = query.trim().to_ascii_lowercase();
    if q.is_empty() {
        return Vec::new();
    }
    let words: Vec<&str> = q.split_whitespace().collect();
    let matches_all = |haystack: &str| {
        let lower = haystack.to_ascii_lowercase();
        words.iter().all(|w| lower.contains(w))
    };

    SEARCH_ENTRIES
        .iter()
        .filter_map(|item| {
            let label = (item.label)();
            let hit = matches_all(label)
                || matches_all(item.section.title())
                || matches_all(&format!(
                    "{label} {} {}",
                    item.section.title(),
                    item.keywords
                ));
            hit.then_some(SearchHit {
                section: item.section,
                label,
                is_page: item.is_page,
            })
        })
        .collect()
}

fn section_tile(sec: SettingsSection, active: bool, p: &Palette) -> El {
    let (fill, fg) = if active {
        (selection_colors(p).0, p.accent)
    } else {
        (tint(p, 0.07), p.text_muted)
    };
    el().size(22.0, 22.0)
        .radius(6.0)
        .continuous_corners()
        .fill(fill)
        .center()
        .child(icon(sec.icon(), 14.0).color(fg))
}

fn search_field<S: 'static>(ctx: &ViewCtx<'_>, hooks: &Hooks<S>) -> El {
    let (p, kit, ui) = (ctx.p, ctx.kit, ctx.ui);
    let clear_cb = hooks.clear_search;
    let mut input = TextInput::new(&ui.search)
        .plain()
        .height(30.0)
        .width(None)
        .text_style(ROW_LABEL)
        .leading_icon(&icons::SEARCH)
        .leading_icon_size(14.0)
        .placeholder(i18n::settings_search_placeholder())
        .label(i18n::settings_search_placeholder())
        .on_edit(hooks.search_edit);
    if !ui.search.text.is_empty() {
        input = input
            .clear_button()
            .on_action(move |s: &mut S, _| clear_cb(s));
    }
    let hits = settings_search_hits(&ui.search.text);
    if let Some(first) = hits.first() {
        let target = first.section;
        let select = hooks.select_section;
        input = input.on_submit(move |s: &mut S, _| select(s, target));
    }
    search_box(
        "settings-search-box",
        30.0,
        p,
        input.build(kit).key("settings-search"),
    )
}

fn settings_sidebar<S: 'static>(ctx: &ViewCtx<'_>, hooks: &Hooks<S>) -> El {
    let query = ctx.ui.search.text.trim();
    let list_body = if query.is_empty() {
        section_list(ctx, hooks)
    } else {
        search_results_list(query, ctx, hooks)
    };

    col()
        .key("settings-sidebar")
        .w(NAV_WIDTH)
        .h_full()
        .px(10.0)
        .pt((HEADER_H - 30.0) * 0.5)
        .pb(12.0)
        .gap(12.0)
        .child(search_field(ctx, hooks))
        .child(
            col()
                .key("settings-sections-scroll")
                .grow(1.0)
                .min_h(0.0)
                .w_full()
                .scroll(ScrollSpec {
                    stick_bottom: false,
                })
                .scroll_edge_fade(10.0)
                .child(list_body),
        )
}

fn section_list<S: 'static>(ctx: &ViewCtx<'_>, hooks: &Hooks<S>) -> El {
    let p = ctx.p;
    let on_select = hooks.select_section;
    let mut list = col().key("settings-sections").role("tablist").gap(2.0);
    for (idx, sec) in SettingsSection::ALL.into_iter().enumerate() {
        if let Some(group) = sec.group_header() {
            let mut hdr = text(group)
                .font(GROUP_CAPS)
                .color(p.text_subtle)
                .px(8.0)
                .pb(4.0);
            if idx > 0 {
                hdr = hdr.pt(12.0);
            }
            list = list.child(hdr);
        }
        let selected = ctx.ui.active_section == sec;
        let mut item = row()
            .key(format!("settings-section-{}", sec.key()))
            .role("tab")
            .label(sec.title())
            .w_full()
            .h(32.0)
            .px(6.0)
            .gap(9.0)
            .center_y()
            .radius(8.0)
            .continuous_corners()
            .cursor(Cursor::Pointer)
            .on_press(move |s: &mut S| on_select(s, sec))
            .child(section_tile(sec, selected, p))
            .child(
                text(sec.title())
                    .font(if selected { ROW_LABEL_MED } else { ROW_LABEL })
                    .color(if selected { p.text } else { p.text_muted })
                    .truncate(),
            );
        item = if selected {
            item.fill(tint(p, 0.09))
        } else {
            item.hover(tint(p, 0.05))
        };
        list = list.child(item);
    }
    list
}

fn search_results_list<S: 'static>(query: &str, ctx: &ViewCtx<'_>, hooks: &Hooks<S>) -> El {
    let p = ctx.p;
    let hits = settings_search_hits(query);
    if hits.is_empty() {
        return text(i18n::settings_search_no_hits())
            .key("settings-no-hits")
            .font(HELPER)
            .color(p.text_muted)
            .px(6.0)
            .pt(6.0);
    }
    let on_select = hooks.select_section;
    let mut list = col().key("settings-hits").w_full().gap(2.0);
    for (idx, hit) in hits.into_iter().enumerate() {
        let sec = hit.section;
        let mut words = col()
            .grow(1.0)
            .shrink()
            .min_w(0.0)
            .child(text(hit.label).font(ROW_LABEL).color(p.text).truncate());
        if !hit.is_page {
            words = words.child(
                text(sec.title())
                    .font(HELPER)
                    .color(p.text_muted)
                    .truncate(),
            );
        }
        let item = row()
            .key(format!("settings-hit-{idx}"))
            .role("button")
            .label(hit.label)
            .w_full()
            .min_h(if hit.is_page { 32.0 } else { 42.0 })
            .px(6.0)
            .py(4.0)
            .gap(9.0)
            .center_y()
            .radius(8.0)
            .continuous_corners()
            .cursor(Cursor::Pointer)
            .hover(tint(p, 0.06))
            .press(tint(p, 0.10))
            .on_press(move |s: &mut S| on_select(s, sec))
            .child(section_tile(sec, false, p))
            .child(words);
        list = list.child(item);
    }
    list
}

fn narrow_section_bar<S: 'static>(ctx: &ViewCtx<'_>, hooks: &Hooks<S>) -> El {
    let p = ctx.p;
    let on_select = hooks.select_section;
    let mut tabs = row().w_full().gap(4.0).center_y();
    for sec in SettingsSection::ALL {
        let selected = ctx.ui.active_section == sec;
        let mut btn = row()
            .key(format!("settings-tab-{}", sec.key()))
            .role("tab")
            .label(sec.title())
            .h(30.0)
            .px(8.0)
            .gap(6.0)
            .center_y()
            .radius(8.0)
            .continuous_corners()
            .cursor(Cursor::Pointer)
            .on_press(move |s: &mut S| on_select(s, sec))
            .child(icon(sec.icon(), 14.0).color(if selected { p.accent } else { p.text_muted }))
            .child(
                text(sec.title())
                    .font(if selected { ROW_LABEL_MED } else { ROW_LABEL })
                    .color(if selected { p.text } else { p.text_muted }),
            );
        btn = if selected {
            btn.fill(tint(p, 0.09))
        } else {
            btn.hover(tint(p, 0.05))
        };
        tabs = tabs.child(btn);
    }
    col()
        .w_full()
        .px(16.0)
        .py(10.0)
        .gap(8.0)
        .border_sides([0.0, 0.0, 1.0, 0.0], tint(p, 0.08))
        .child(tabs)
}

fn active_page<S: 'static>(ctx: &ViewCtx<'_>, hooks: &Hooks<S>, select_layer: &mut Vec<El>) -> El {
    match ctx.ui.active_section {
        SettingsSection::Appearance => appearance::appearance_page(ctx, hooks, select_layer),
        SettingsSection::General => appearance::general_page(ctx, hooks, select_layer),
        SettingsSection::Game => system::game_page(ctx, hooks),
        SettingsSection::Integrations => discord::integrations_page(ctx, hooks, select_layer),
        SettingsSection::Updates => system::updates_page(ctx, hooks),
    }
}

/// Renders the Settings screen with a left section rail and a calm single-column active page.
pub(crate) fn view<S: 'static>(
    ctx: &ViewCtx<'_>,
    hooks: &Hooks<S>,
    select_layer: &mut Vec<El>,
) -> El {
    let p = ctx.p;
    let active = ctx.ui.active_section;
    let page_body = active_page(ctx, hooks, select_layer);

    let scroller = col()
        .key(format!("settings-scroll-{}", active.key()))
        .grow(1.0)
        .min_h(0.0)
        .w_full()
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .scroll_edge_fade(16.0)
        .child(
            col()
                .w_full()
                .max_w(740.0)
                .px(PAGE_INSET)
                .pt(16.0)
                .pb(28.0)
                .child(page_body),
        )
        .scroll_bar_styled(ui_kit::scrollbar_style(p, ctx.kit));

    let header = col()
        .key("settings-header")
        .w_full()
        .px(PAGE_INSET + INSET)
        .py(12.0)
        .gap(2.0)
        .border_sides([0.0, 0.0, 1.0, 0.0], tint(p, 0.08))
        .child(
            text(active.title())
                .key("settings-title")
                .font(PAGE_HEADER)
                .color(p.text),
        )
        .child(
            text(active.subtitle())
                .font(HELPER)
                .color(p.text_muted)
                .w_full()
                .wrap(),
        );

    let right_pane = col()
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .child(header)
        .child(scroller);

    if ctx.stage_width >= 680.0 {
        row()
            .key("settings-frame")
            .w_full()
            .h_full()
            .child(settings_sidebar(ctx, hooks))
            .child(el().w(1.0).h_full().fill(tint(p, 0.08)))
            .child(right_pane)
    } else {
        col()
            .key("settings-frame")
            .w_full()
            .h_full()
            .child(narrow_section_bar(ctx, hooks))
            .child(right_pane)
    }
}

pub(crate) use sources::{registries_manager_body, source_update_modal};
