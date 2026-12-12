//! Build-time `rune-i18n` message catalogs covering 8 locales and OS language detection.

use core::fmt::Display;

use rune_i18n::{I18n, Key, LocaleInfo, PluralKey, system_languages};
use shiv_api::SortKey;
use shiv_core::activity::ActivityKind;
use shiv_core::autoexec::PresetCategoryId;
use shiv_core::health::FindingKind;
use shiv_core::perf::Tier;
use shiv_core::settings::NavLayout;
use shiv_repair::{ModHealthSymptom, RepairPlanStage, RepairStatus};

use crate::theme::{ColorMode, FontChoice, ThemeId};

#[allow(
    clippy::all,
    clippy::pedantic,
    reason = "build-time generated rune-i18n catalog module"
)]
mod generated {
    include!(concat!(env!("OUT_DIR"), "/i18n.rs"));
}

/// Process-wide translator generated from `locales/` at compile time.
pub(crate) static I18N: I18n = I18n::new(&generated::CATALOG);

macro_rules! k {
    ($name:expr) => {{
        const KEY: Key = Key::named(generated::KEYS, $name);
        KEY
    }};
}

macro_rules! p_k {
    ($name:expr) => {{
        const KEY: PluralKey = PluralKey::named(generated::PLURALS, $name);
        KEY
    }};
}

/// Persisted language preference (`Auto` uses OS locale negotiation, else pins an id).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum LangPref {
    #[default]
    Auto,
    Fixed(&'static str),
}

impl LangPref {
    pub(crate) const fn encode_id(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Fixed(id) => id,
        }
    }

    pub(crate) fn decode_id(raw: &str) -> Self {
        let trimmed = raw.trim().to_ascii_lowercase();
        if trimmed.is_empty() || trimmed == "auto" || trimmed == "system" {
            return Self::Auto;
        }
        I18N.locales()
            .iter()
            .find(|info| info.id().eq_ignore_ascii_case(&trimmed))
            .map_or(Self::Auto, |info| Self::Fixed(info.id()))
    }
}

/// Applies `pref` to the global [`I18N`] translator.
pub(crate) fn apply_locale(pref: LangPref) {
    let idx = match pref {
        LangPref::Auto => {
            let sys = system_languages();
            I18N.negotiate(sys.iter().map(String::as_str))
        }
        LangPref::Fixed(id) => I18N.find_locale(id).unwrap_or(0),
    };
    let _ = I18N.set_locale(idx);
}

pub(crate) fn locales() -> &'static [LocaleInfo] {
    I18N.locales()
}

fn tr(key: Key) -> &'static str {
    I18N.text(key)
}

macro_rules! tr_fns {
    ($( $fn_name:ident => $key:literal ),* $(,)?) => {
        $(
            pub(crate) fn $fn_name() -> &'static str {
                tr(k!($key))
            }
        )*
    };
}

fn fmt(key: Key, args: &[(&str, &dyn Display)]) -> String {
    I18N.format(key, args)
}

pub(crate) fn nav_browse() -> &'static str {
    tr(k!("nav.browse"))
}

pub(crate) fn nav_installed() -> &'static str {
    tr(k!("nav.installed"))
}

pub(crate) fn nav_crosshair() -> &'static str {
    tr(k!("nav.crosshair"))
}

pub(crate) fn nav_complock() -> &'static str {
    tr(k!("nav.complock"))
}

pub(crate) fn nav_performance() -> &'static str {
    tr(k!("nav.performance"))
}

pub(crate) fn nav_repair() -> &'static str {
    tr(k!("nav.repair"))
}

pub(crate) fn nav_profiles() -> &'static str {
    tr(k!("nav.profiles"))
}

pub(crate) fn nav_activity() -> &'static str {
    tr(k!("nav.activity"))
}

pub(crate) fn nav_settings() -> &'static str {
    tr(k!("nav.settings"))
}

pub(crate) fn sidebar_collapse() -> &'static str {
    tr(k!("sidebar.collapse"))
}

pub(crate) fn sidebar_expand() -> &'static str {
    tr(k!("sidebar.expand"))
}

pub(crate) fn topbar_collapse() -> &'static str {
    tr(k!("topbar.collapse"))
}

pub(crate) fn topbar_expand() -> &'static str {
    tr(k!("topbar.expand"))
}

pub(crate) fn sidebar_trackers() -> &'static str {
    tr(k!("sidebar.trackers"))
}

pub(crate) fn theme_name(theme: ThemeId) -> &'static str {
    match theme {
        ThemeId::System => tr(k!("theme.system.name")),
        ThemeId::CompLock => tr(k!("theme.complock.name")),
        ThemeId::BrassNoir => tr(k!("theme.brass.name")),
        ThemeId::Deadchaps => tr(k!("theme.deadchaps.name")),
        ThemeId::Statlocker => tr(k!("theme.statlocker.name")),
        ThemeId::CursedJade => tr(k!("theme.jade.name")),
        ThemeId::Community(_) => theme.community().map_or("", |t| t.name),
    }
}

pub(crate) fn theme_desc(theme: ThemeId) -> &'static str {
    match theme {
        ThemeId::System => tr(k!("theme.system.desc")),
        ThemeId::CompLock => tr(k!("theme.complock.desc")),
        ThemeId::BrassNoir => tr(k!("theme.brass.desc")),
        ThemeId::Deadchaps => tr(k!("theme.deadchaps.desc")),
        ThemeId::Statlocker => tr(k!("theme.statlocker.desc")),
        ThemeId::CursedJade => tr(k!("theme.jade.desc")),
        ThemeId::Community(_) => tr(k!("theme.community.desc")),
    }
}

pub(crate) fn theme_search_placeholder() -> &'static str {
    tr(k!("theme.search_placeholder"))
}

pub(crate) fn font_name(choice: FontChoice) -> &'static str {
    choice
        .fixed_label()
        .unwrap_or_else(|| tr(k!("font.system")))
}

pub(crate) fn mode_name(mode: ColorMode) -> &'static str {
    match mode {
        ColorMode::System => tr(k!("mode.system")),
        ColorMode::Dark => tr(k!("mode.dark")),
        ColorMode::Light => tr(k!("mode.light")),
    }
}

// ---- Browse ----

pub(crate) fn browse_title() -> &'static str {
    tr(k!("browse.title"))
}

pub(crate) fn search_placeholder() -> &'static str {
    tr(k!("browse.search_placeholder"))
}

pub(crate) fn loading_catalog() -> &'static str {
    tr(k!("browse.loading"))
}

pub(crate) fn catalog_unavailable() -> &'static str {
    tr(k!("browse.unavailable"))
}

pub(crate) fn catalog_error(err: &str) -> String {
    fmt(k!("browse.catalog_error"), &[("err", &err)])
}

pub(crate) fn mod_count(n: usize) -> String {
    let count = n as u64;
    I18N.plural_format(p_k!("browse.mods_count"), count, &[])
}

pub(crate) fn retry() -> &'static str {
    tr(k!("browse.retry"))
}

pub(crate) fn clear() -> &'static str {
    tr(k!("browse.clear"))
}

pub(crate) fn empty_search() -> &'static str {
    tr(k!("browse.empty_search"))
}

pub(crate) fn sort_label(sort: SortKey) -> &'static str {
    match sort {
        SortKey::Newest => tr(k!("browse.sort.newest")),
        SortKey::Updated => tr(k!("browse.sort.updated")),
        SortKey::MostDownloaded => tr(k!("browse.sort.downloads")),
        SortKey::MostLiked => tr(k!("browse.sort.liked")),
        SortKey::Name => tr(k!("browse.sort.name")),
    }
}

pub(crate) fn source_all() -> &'static str {
    tr(k!("browse.source.all"))
}

pub(crate) fn source_gamebanana() -> &'static str {
    tr(k!("browse.source.gamebanana"))
}

pub(crate) fn unknown_author() -> &'static str {
    tr(k!("browse.unknown_author"))
}

pub(crate) fn downloads_label() -> &'static str {
    tr(k!("browse.downloads"))
}

pub(crate) fn likes_label() -> &'static str {
    tr(k!("browse.likes"))
}

pub(crate) fn back_to_browse() -> &'static str {
    tr(k!("browse.back"))
}

pub(crate) fn mod_not_found() -> &'static str {
    tr(k!("browse.not_found"))
}

pub(crate) fn no_description() -> &'static str {
    tr(k!("browse.no_description"))
}

pub(crate) fn detail_author() -> &'static str {
    tr(k!("browse.detail.author"))
}

pub(crate) fn detail_category() -> &'static str {
    tr(k!("browse.detail.category"))
}

pub(crate) fn detail_hero() -> &'static str {
    tr(k!("browse.detail.hero"))
}

pub(crate) fn all_heroes() -> &'static str {
    tr(k!("browse.detail.all_heroes"))
}

pub(crate) fn none_label() -> &'static str {
    tr(k!("browse.detail.none"))
}

pub(crate) fn detail_description() -> &'static str {
    tr(k!("browse.detail.description"))
}

pub(crate) fn detail_added() -> &'static str {
    tr(k!("browse.detail.added"))
}

pub(crate) fn detail_open_source() -> &'static str {
    tr(k!("browse.detail.open_source"))
}

// ---- CompLock Studio ----

pub(crate) fn complock_title() -> &'static str {
    tr(k!("complock.title"))
}

pub(crate) fn complock_intro_template() -> &'static str {
    tr(k!("complock.intro"))
}

pub(crate) fn complock_sponsor_link() -> &'static str {
    tr(k!("complock.sponsor_link"))
}

pub(crate) fn complock_update_shiv_title() -> &'static str {
    tr(k!("complock.update_shiv_title"))
}

pub(crate) fn complock_update_shiv_body() -> &'static str {
    tr(k!("complock.update_shiv_body"))
}

pub(crate) fn complock_offline_notice() -> &'static str {
    tr(k!("complock.offline_notice"))
}

pub(crate) fn build_pill(build: &str, date: &str) -> String {
    fmt(
        k!("complock.build_pill"),
        &[("build", &build), ("date", &date)],
    )
}

pub(crate) fn section_all() -> &'static str {
    tr(k!("complock.section.all"))
}

pub(crate) fn section_base() -> &'static str {
    tr(k!("complock.section.base"))
}

pub(crate) fn section_effects() -> &'static str {
    tr(k!("complock.section.effects"))
}

pub(crate) fn section_physics() -> &'static str {
    tr(k!("complock.section.physics"))
}

pub(crate) fn always_included() -> &'static str {
    tr(k!("complock.always_included"))
}

pub(crate) fn enabled_badge() -> &'static str {
    tr(k!("complock.active"))
}

pub(crate) fn off_badge() -> &'static str {
    tr(k!("complock.off"))
}

pub(crate) fn field_of_view() -> &'static str {
    tr(k!("complock.fov"))
}

pub(crate) fn stock_label() -> &'static str {
    tr(k!("complock.stock"))
}

pub(crate) fn stock_16_9() -> &'static str {
    tr(k!("complock.stock_16_9"))
}

pub(crate) fn complock_preset() -> &'static str {
    tr(k!("complock.preset"))
}

pub(crate) fn widest_preset() -> &'static str {
    tr(k!("complock.widest"))
}

pub(crate) fn over_stock_deg(delta: u32) -> String {
    if delta == 0 {
        stock_label().to_owned()
    } else {
        fmt(k!("complock.over_stock"), &[("deg", &delta)])
    }
}

pub(crate) fn damage_numbers() -> &'static str {
    tr(k!("complock.damage_numbers"))
}

pub(crate) fn preview_show() -> &'static str {
    tr(k!("complock.preview.show"))
}

pub(crate) fn preview_hide() -> &'static str {
    tr(k!("complock.preview.hide"))
}

pub(crate) fn hud_shots_show() -> &'static str {
    tr(k!("complock.hud_shots.show"))
}

pub(crate) fn hud_shots_hide() -> &'static str {
    tr(k!("complock.hud_shots.hide"))
}

pub(crate) fn before_label() -> &'static str {
    tr(k!("complock.before"))
}

pub(crate) fn after_label() -> &'static str {
    tr(k!("complock.after"))
}

pub(crate) fn drag_to_compare(pct: &str) -> String {
    fmt(k!("complock.drag_compare"), &[("pct", &pct)])
}

pub(crate) fn your_pack() -> &'static str {
    tr(k!("complock.your_pack"))
}

pub(crate) fn estimated_fps_gain() -> &'static str {
    tr(k!("complock.est_fps"))
}

pub(crate) fn avg_metric() -> &'static str {
    tr(k!("complock.avg"))
}

pub(crate) fn low_metric() -> &'static str {
    tr(k!("complock.low"))
}

pub(crate) fn vs_vanilla() -> &'static str {
    tr(k!("complock.vs_vanilla"))
}

pub(crate) fn pack_manifest() -> &'static str {
    tr(k!("complock.manifest"))
}

pub(crate) fn total_download() -> &'static str {
    tr(k!("complock.total_download"))
}

pub(crate) fn active_options_count(count: usize) -> String {
    I18N.plural_format(p_k!("complock.active_options"), count as u64, &[])
}

pub(crate) fn convar_count(count: usize) -> String {
    I18N.plural_format(p_k!("complock.convar_count"), count as u64, &[])
}

pub(crate) fn reset_defaults() -> &'static str {
    tr(k!("complock.reset"))
}

pub(crate) fn group_title<'a>(id: &str, fallback: &'a str) -> std::borrow::Cow<'a, str> {
    match id {
        "engine" => std::borrow::Cow::Borrowed(tr(k!("complock.group.engine.title"))),
        "effects" => std::borrow::Cow::Borrowed(tr(k!("complock.group.effects.title"))),
        "physics" => std::borrow::Cow::Borrowed(tr(k!("complock.group.physics.title"))),
        "visibility" => std::borrow::Cow::Borrowed(tr(k!("complock.group.visibility.title"))),
        _ => std::borrow::Cow::Borrowed(fallback),
    }
}

pub(crate) fn group_desc<'a>(id: &str, fallback: &'a str) -> std::borrow::Cow<'a, str> {
    match id {
        "engine" => std::borrow::Cow::Borrowed(tr(k!("complock.group.engine.desc"))),
        "effects" => std::borrow::Cow::Borrowed(tr(k!("complock.group.effects.desc"))),
        "physics" => std::borrow::Cow::Borrowed(tr(k!("complock.group.physics.desc"))),
        "visibility" => std::borrow::Cow::Borrowed(tr(k!("complock.group.visibility.desc"))),
        _ => std::borrow::Cow::Borrowed(fallback),
    }
}

// ---- Settings ----

pub(crate) fn lang_auto_label() -> &'static str {
    tr(k!("settings.lang.auto"))
}

pub(crate) fn nav_layout_name(layout: NavLayout) -> &'static str {
    match layout {
        NavLayout::Sidebar => tr(k!("settings.nav.sidebar")),
        NavLayout::TopBar => tr(k!("settings.nav.topbar")),
    }
}

pub(crate) fn compact_rail_label() -> &'static str {
    tr(k!("settings.nav.compact_rail"))
}

pub(crate) fn visibility_hint() -> &'static str {
    tr(k!("settings.visibility.hint"))
}

pub(crate) fn visibility_complock() -> &'static str {
    tr(k!("settings.visibility.complock"))
}

pub(crate) fn updates_current(ver: &str) -> String {
    fmt(k!("settings.updates.current"), &[("ver", &ver)])
}

pub(crate) fn updates_check() -> &'static str {
    tr(k!("settings.updates.check"))
}

pub(crate) fn updates_checking() -> &'static str {
    tr(k!("settings.updates.checking"))
}

pub(crate) fn updates_available(tag: &str) -> String {
    fmt(k!("settings.updates.available"), &[("tag", &tag)])
}

pub(crate) fn updates_open_release() -> &'static str {
    tr(k!("settings.updates.open_release"))
}

pub(crate) fn updates_auto_check() -> &'static str {
    tr(k!("settings.updates.auto_check"))
}

pub(crate) fn game_detected(path: &str) -> String {
    fmt(k!("settings.game.detected"), &[("path", &path)])
}

pub(crate) fn game_not_found() -> &'static str {
    tr(k!("settings.game.not_found"))
}

pub(crate) fn game_override_placeholder() -> &'static str {
    tr(k!("settings.game.override_placeholder"))
}

pub(crate) fn game_override_hint() -> &'static str {
    tr(k!("settings.game.override_hint"))
}

pub(crate) fn game_apply() -> &'static str {
    tr(k!("settings.game.apply"))
}

pub(crate) fn game_reset() -> &'static str {
    tr(k!("settings.game.reset"))
}

pub(crate) fn trackers_detected(account: &str) -> String {
    fmt(k!("settings.trackers.detected"), &[("account", &account)])
}

pub(crate) fn trackers_none_detected() -> &'static str {
    tr(k!("settings.trackers.none_detected"))
}

pub(crate) fn trackers_override_placeholder() -> &'static str {
    tr(k!("settings.trackers.override_placeholder"))
}

pub(crate) fn trackers_resolved(id: u32) -> String {
    fmt(k!("settings.trackers.resolved"), &[("id", &id)])
}

pub(crate) fn trackers_invalid() -> &'static str {
    tr(k!("settings.trackers.invalid"))
}

pub(crate) fn trackers_show_panel() -> &'static str {
    tr(k!("settings.trackers.show_panel"))
}

pub(crate) fn section_sources() -> &'static str {
    tr(k!("settings.section.sources"))
}

pub(crate) fn sources_gamebanana() -> &'static str {
    tr(k!("settings.sources.gamebanana"))
}

pub(crate) fn sources_add_placeholder() -> &'static str {
    tr(k!("settings.sources.add_placeholder"))
}

pub(crate) fn sources_add() -> &'static str {
    tr(k!("settings.sources.add"))
}

pub(crate) fn sources_adding() -> &'static str {
    tr(k!("settings.sources.adding"))
}

pub(crate) fn sources_remove() -> &'static str {
    tr(k!("settings.sources.remove"))
}

pub(crate) fn sources_empty() -> &'static str {
    tr(k!("settings.sources.empty"))
}

tr_fns! {
    settings_nav_appearance => "settings.nav.appearance",
    settings_nav_general => "settings.tab.general",
    settings_nav_navigation => "settings.nav.navigation",
    settings_nav_game => "settings.nav.game",
    settings_nav_integrations => "settings.nav.integrations",
    settings_nav_updates => "settings.nav.updates",
    settings_group_app => "settings.group.app",
    settings_group_deadlock => "settings.group.deadlock",
    settings_group_system => "settings.group.system",
    settings_subtitle_appearance => "settings.subtitle.appearance",
    settings_subtitle_general => "settings.subtitle.general",
    settings_subtitle_game => "settings.subtitle.game",
    settings_subtitle_integrations => "settings.subtitle.integrations",
    settings_subtitle_updates => "settings.subtitle.updates",
    settings_search_placeholder => "settings.search.placeholder",
    settings_search_no_hits => "settings.search.no_hits",
    settings_label_color_mode => "settings.label.color_mode",
    settings_label_color_mode_desc => "settings.label.color_mode_desc",
    settings_label_theme => "settings.label.theme",
    settings_label_theme_colors => "settings.label.theme_colors",
    settings_label_typography_only => "settings.label.typography_only",
    settings_label_font => "settings.label.font",
    settings_label_font_desc => "settings.label.font_desc",
    settings_label_language => "settings.label.language",
    settings_label_language_desc => "settings.label.language_desc",
    settings_label_startup_language => "settings.label.startup_language",
    settings_label_nav_layout => "settings.label.nav_layout",
    settings_label_nav_layout_desc => "settings.label.nav_layout_desc",
    settings_label_layout => "settings.label.layout",
    settings_label_compact_rail_desc => "settings.label.compact_rail_desc",
    settings_label_visible_sections => "settings.label.visible_sections",
    settings_label_tracker_links => "settings.label.tracker_links",
    settings_label_game_folder => "settings.label.game_folder",
    settings_label_launch_behavior => "settings.label.launch_behavior",
    settings_label_browser_links => "settings.label.browser_links",
    settings_label_mod_sources => "settings.label.mod_sources",
    settings_label_steam_account => "settings.label.steam_account",
    settings_label_discord_rpc => "settings.label.discord_rpc",
    settings_label_updates => "settings.label.updates",
    settings_label_runtime => "settings.label.runtime",
    settings_startup_screen_desc => "settings.startup.screen_desc",
    settings_startup_nsfw_desc => "settings.startup.nsfw_desc",
    settings_game_auto_fix_desc => "settings.game.auto_fix_desc",
    settings_game_close_on_launch_desc => "settings.game.close_on_launch_desc",
    settings_updates_auto_check_desc => "settings.updates.auto_check_desc",
    settings_updates_changelog => "settings.updates.changelog",
    settings_updates_changelog_current => "settings.updates.changelog_current",
    settings_updates_changelog_new => "settings.updates.changelog_new",
    settings_updates_changelog_show_less => "settings.updates.changelog_show_less",
    settings_updates_changelog_empty => "settings.updates.changelog_empty",
    settings_runtime_renderer_label => "settings.runtime.renderer_label",
    settings_runtime_renderer_value => "settings.runtime.renderer_value",
    settings_runtime_cache_label => "settings.runtime.cache_label",
    theme_group_curated => "theme.group.curated",
    theme_group_community => "theme.group.community",
    theme_no_matches => "theme.no_matches",
    settings_state_registered => "settings.state.registered",
    settings_state_unregistered => "settings.state.unregistered",
    settings_state_detected => "settings.state.detected",
    settings_state_not_found => "settings.state.not_found",
    settings_state_up_to_date => "settings.state.up_to_date",
    settings_state_update_available => "settings.state.update_available",
}

pub(crate) fn settings_updates_changelog_show_all(count: usize) -> String {
    let n = I18N.integer(i64::try_from(count).unwrap_or(0));
    fmt(k!("settings.updates.changelog_show_all"), &[("count", &n)])
}

pub(crate) fn settings_updates_version_tag(ver: &str) -> String {
    fmt(k!("settings.updates.version_tag"), &[("ver", &ver)])
}

pub(crate) fn settings_updates_verifying(tag: &str) -> String {
    fmt(k!("settings.updates.verifying"), &[("tag", &tag)])
}

pub(crate) fn settings_updates_whats_new_since(from: &str, to: &str) -> String {
    fmt(
        k!("settings.updates.whats_new_since"),
        &[("from", &from), ("to", &to)],
    )
}

pub(crate) fn settings_runtime_cache_value(browse_px: usize, preview_px: usize) -> String {
    let browse = I18N.integer(i64::try_from(browse_px).unwrap_or(0));
    let previews = I18N.integer(i64::try_from(preview_px).unwrap_or(0));
    fmt(
        k!("settings.runtime.cache_value"),
        &[("browse", &browse), ("previews", &previews)],
    )
}

pub(crate) fn launch_button() -> &'static str {
    tr(k!("launch.button"))
}

pub(crate) fn launch_running() -> &'static str {
    tr(k!("launch.running"))
}

pub(crate) fn launch_vanilla() -> &'static str {
    tr(k!("launch.vanilla"))
}

pub(crate) fn launch_cancel() -> &'static str {
    tr(k!("launch.cancel"))
}

pub(crate) fn launch_problems(count: usize) -> String {
    I18N.plural_format(p_k!("launch.problems"), count as u64, &[])
}

pub(crate) fn launch_review() -> &'static str {
    tr(k!("launch.review"))
}

pub(crate) fn launch_dialog_title() -> &'static str {
    tr(k!("launch.dialog_title"))
}

pub(crate) fn launch_fix_mount() -> &'static str {
    tr(k!("launch.fix_mount"))
}

pub(crate) fn launch_anyway() -> &'static str {
    tr(k!("launch.anyway"))
}

pub(crate) fn complock_damage_preview_watch_clip() -> &'static str {
    tr(k!("complock.damage_preview.watch_clip"))
}

pub(crate) fn complock_web_configurators() -> &'static str {
    tr(k!("complock.web_configurators"))
}

pub(crate) fn complock_hitsound_title() -> &'static str {
    tr(k!("complock.hitsound_title"))
}

pub(crate) fn complock_hitsound_btn() -> &'static str {
    tr(k!("complock.hitsound_btn"))
}

pub(crate) fn complock_hud_enhanced() -> &'static str {
    tr(k!("complock.hud_enhanced"))
}

pub(crate) fn complock_hud_enhanced_desc() -> &'static str {
    tr(k!("complock.hud_enhanced_desc"))
}

pub(crate) fn complock_hud_enhanced_unavailable() -> &'static str {
    tr(k!("complock.hud_enhanced_unavailable"))
}

pub(crate) fn complock_hud_enhanced_syncing() -> &'static str {
    tr(k!("complock.hud_enhanced_syncing"))
}

pub(crate) fn settings_startup_screen() -> &'static str {
    tr(k!("settings.startup.screen"))
}

pub(crate) fn settings_startup_nsfw_default() -> &'static str {
    tr(k!("settings.startup.nsfw_default"))
}

pub(crate) fn visibility_crosshair() -> &'static str {
    tr(k!("settings.visibility.crosshair"))
}

pub(crate) fn visibility_performance() -> &'static str {
    tr(k!("settings.visibility.performance"))
}

pub(crate) fn visibility_repair() -> &'static str {
    tr(k!("settings.visibility.repair"))
}

pub(crate) fn visibility_profiles() -> &'static str {
    tr(k!("settings.visibility.profiles"))
}

pub(crate) fn visibility_activity() -> &'static str {
    tr(k!("settings.visibility.activity"))
}

pub(crate) fn game_browse() -> &'static str {
    tr(k!("settings.game.browse"))
}

pub(crate) fn trackers_rescan() -> &'static str {
    tr(k!("settings.trackers.rescan"))
}

pub(crate) fn sources_guide() -> &'static str {
    tr(k!("settings.sources.guide"))
}

pub(crate) fn sources_docs() -> &'static str {
    tr(k!("settings.sources.docs"))
}

pub(crate) fn updates_restart(ver: &str) -> String {
    fmt(k!("settings.updates.restart"), &[("ver", &ver)])
}

pub(crate) fn installed_title() -> &'static str {
    tr(k!("installed.title"))
}

pub(crate) fn crosshair_title() -> &'static str {
    tr(k!("crosshair.title"))
}

pub(crate) fn activity_title() -> &'static str {
    tr(k!("activity.title"))
}

// ---- Common ----

pub(crate) fn cancel() -> &'static str {
    tr(k!("common.cancel"))
}

pub(crate) fn close_label() -> &'static str {
    tr(k!("common.close"))
}

pub(crate) fn save_label() -> &'static str {
    tr(k!("common.save"))
}

pub(crate) fn delete_label() -> &'static str {
    tr(k!("common.delete"))
}

pub(crate) fn keep_label() -> &'static str {
    tr(k!("common.keep"))
}

pub(crate) fn install_label() -> &'static str {
    tr(k!("common.install"))
}

pub(crate) fn installing_label() -> &'static str {
    tr(k!("common.installing"))
}

pub(crate) fn installing_ellipsis() -> &'static str {
    tr(k!("common.installing_ellipsis"))
}

pub(crate) fn installed_label() -> &'static str {
    tr(k!("common.installed"))
}

pub(crate) fn update_label() -> &'static str {
    tr(k!("common.update"))
}

pub(crate) fn updating_ellipsis() -> &'static str {
    tr(k!("common.updating_ellipsis"))
}

pub(crate) fn enabled_label() -> &'static str {
    tr(k!("common.enabled"))
}

pub(crate) fn disabled_label() -> &'static str {
    tr(k!("common.disabled"))
}

pub(crate) fn cancelled_label() -> &'static str {
    tr(k!("common.cancelled"))
}

pub(crate) fn nsfw_label() -> &'static str {
    tr(k!("common.nsfw"))
}

pub(crate) fn show_nsfw_label() -> &'static str {
    tr(k!("common.show_nsfw"))
}

pub(crate) fn manual_label() -> &'static str {
    tr(k!("common.manual"))
}

pub(crate) fn downloading_label() -> &'static str {
    tr(k!("common.downloading"))
}

pub(crate) fn enable_named(name: &str) -> String {
    fmt(k!("common.enable_named"), &[("name", &name)])
}

pub(crate) fn open_repair_label() -> &'static str {
    tr(k!("common.open_repair"))
}

pub(crate) fn restore_backup_label() -> &'static str {
    tr(k!("common.restore_backup"))
}

pub(crate) fn load_more_label() -> &'static str {
    tr(k!("common.load_more"))
}

pub(crate) fn previous_label() -> &'static str {
    tr(k!("common.previous"))
}

pub(crate) fn next_label() -> &'static str {
    tr(k!("common.next"))
}

pub(crate) fn dismiss_label() -> &'static str {
    tr(k!("common.dismiss"))
}

pub(crate) fn undo_label() -> &'static str {
    tr(k!("common.undo"))
}

pub(crate) fn revert_label() -> &'static str {
    tr(k!("common.revert"))
}

// ---- Browse (extra) ----

pub(crate) fn browse_no_download() -> &'static str {
    tr(k!("browse.no_download"))
}

pub(crate) fn browse_hero_count(count: usize) -> String {
    I18N.plural_format(p_k!("browse.hero_count"), count as u64, &[])
}

pub(crate) fn browse_cat_count(count: usize) -> String {
    I18N.plural_format(p_k!("browse.cat_count"), count as u64, &[])
}

pub(crate) fn browse_subtitle() -> &'static str {
    tr(k!("browse.subtitle"))
}

pub(crate) fn browse_tab_all() -> &'static str {
    tr(k!("browse.tab.all"))
}

pub(crate) fn browse_tab_mods() -> &'static str {
    tr(k!("browse.tab.mods"))
}

pub(crate) fn browse_tab_sounds() -> &'static str {
    tr(k!("browse.tab.sounds"))
}

pub(crate) fn browse_tab_maps() -> &'static str {
    tr(k!("browse.tab.maps"))
}

pub(crate) fn browse_all_heroes() -> &'static str {
    tr(k!("browse.all_heroes"))
}

pub(crate) fn browse_all_categories() -> &'static str {
    tr(k!("browse.all_categories"))
}

pub(crate) fn browse_hero_general() -> &'static str {
    tr(k!("browse.hero.general"))
}

pub(crate) fn browse_search_heroes() -> &'static str {
    tr(k!("browse.search_heroes"))
}

pub(crate) fn browse_search_categories() -> &'static str {
    tr(k!("browse.search_categories"))
}

pub(crate) fn browse_no_heroes_found() -> &'static str {
    tr(k!("browse.no_heroes_found"))
}

pub(crate) fn browse_no_categories_found() -> &'static str {
    tr(k!("browse.no_categories_found"))
}

pub(crate) fn browse_filters_btn() -> &'static str {
    tr(k!("browse.filters_btn"))
}

pub(crate) fn browse_filters_count(count: usize) -> String {
    let count = count.to_string();
    fmt(k!("browse.filters_count"), &[("count", &count)])
}

pub(crate) fn browse_filters_reset() -> &'static str {
    tr(k!("browse.filters_reset"))
}

pub(crate) fn browse_filters_match() -> &'static str {
    tr(k!("browse.filters_match"))
}

pub(crate) fn browse_filters_include() -> &'static str {
    tr(k!("browse.filters_include"))
}

pub(crate) fn browse_filters_exclude() -> &'static str {
    tr(k!("browse.filters_exclude"))
}

pub(crate) fn browse_filters_include_hint() -> &'static str {
    tr(k!("browse.filters_include_hint"))
}

pub(crate) fn browse_filters_exclude_hint() -> &'static str {
    tr(k!("browse.filters_exclude_hint"))
}

pub(crate) fn browse_filters_nsfw_only() -> &'static str {
    tr(k!("browse.filters_nsfw_only"))
}

pub(crate) fn browse_filters_hide_outdated() -> &'static str {
    tr(k!("browse.filters_hide_outdated"))
}

pub(crate) fn browse_favorites() -> &'static str {
    tr(k!("browse.favorites"))
}

pub(crate) fn browse_including_filters() -> &'static str {
    tr(k!("browse.including_filters"))
}

pub(crate) fn browse_excluding_filters() -> &'static str {
    tr(k!("browse.excluding_filters"))
}

pub(crate) fn browse_clear_all() -> &'static str {
    tr(k!("browse.clear_all"))
}

pub(crate) fn browse_chip_hero(name: &str) -> String {
    fmt(k!("browse.chip_hero"), &[("name", &name)])
}

pub(crate) fn browse_chip_category(name: &str) -> String {
    fmt(k!("browse.chip_category"), &[("name", &name)])
}

pub(crate) fn browse_by_author(author: &str) -> String {
    fmt(k!("browse.by_author"), &[("author", &author)])
}

pub(crate) fn browse_view_grid() -> &'static str {
    tr(k!("browse.view_grid"))
}

pub(crate) fn browse_view_list() -> &'static str {
    tr(k!("browse.view_list"))
}

pub(crate) fn browse_refresh() -> &'static str {
    tr(k!("browse.refresh"))
}

pub(crate) fn browse_map_badge() -> &'static str {
    tr(k!("browse.map_badge"))
}

pub(crate) fn browse_cat_skins() -> &'static str {
    tr(k!("browse.cat.skins"))
}

pub(crate) fn browse_cat_gameplay() -> &'static str {
    tr(k!("browse.cat.gameplay"))
}

pub(crate) fn browse_cat_hud() -> &'static str {
    tr(k!("browse.cat.hud"))
}

pub(crate) fn browse_cat_models() -> &'static str {
    tr(k!("browse.cat.models"))
}

pub(crate) fn browse_cat_music() -> &'static str {
    tr(k!("browse.cat.music"))
}

pub(crate) fn browse_cat_maps() -> &'static str {
    tr(k!("browse.cat.maps"))
}

pub(crate) fn browse_cat_ability_sounds() -> &'static str {
    tr(k!("browse.cat.ability_sounds"))
}

pub(crate) fn browse_cat_weapon_sounds() -> &'static str {
    tr(k!("browse.cat.weapon_sounds"))
}

pub(crate) fn browse_cat_voice_lines() -> &'static str {
    tr(k!("browse.cat.voice_lines"))
}

pub(crate) fn browse_cat_kill_sounds() -> &'static str {
    tr(k!("browse.cat.kill_sounds"))
}

pub(crate) fn browse_cat_killstreak_music() -> &'static str {
    tr(k!("browse.cat.killstreak_music"))
}

pub(crate) fn browse_cat_other() -> &'static str {
    tr(k!("browse.cat.misc"))
}

pub(crate) fn browse_manage_registries() -> &'static str {
    tr(k!("browse.manage_registries"))
}

pub(crate) fn browse_no_sources_enabled() -> &'static str {
    tr(k!("browse.no_sources_enabled"))
}

pub(crate) fn browse_showing_by_author(author: &str) -> String {
    fmt(k!("browse.showing_by_author"), &[("author", &author)])
}

pub(crate) fn browse_show_all_mods() -> &'static str {
    tr(k!("browse.show_all_mods"))
}

pub(crate) fn browse_unavailable_short() -> &'static str {
    tr(k!("browse.unavailable_short"))
}

pub(crate) fn browse_detail_version() -> &'static str {
    tr(k!("browse.detail.version"))
}

pub(crate) fn browse_detail_support_on(platform: &str) -> String {
    fmt(k!("browse.detail.support_on"), &[("platform", &platform)])
}

pub(crate) fn browse_detail_choose_file() -> &'static str {
    tr(k!("browse.detail.choose_file"))
}

pub(crate) fn browse_files_label() -> &'static str {
    tr(k!("browse.files"))
}

pub(crate) fn browse_picker_select_all() -> &'static str {
    tr(k!("browse.picker.select_all"))
}

pub(crate) fn browse_picker_mode_add() -> &'static str {
    tr(k!("browse.picker.mode_add"))
}

pub(crate) fn browse_picker_mode_replace() -> &'static str {
    tr(k!("browse.picker.mode_replace"))
}

pub(crate) fn browse_picker_available(count: usize) -> String {
    I18N.plural_format(p_k!("browse.picker.available"), count as u64, &[])
}

pub(crate) fn browse_picker_selected(count: usize) -> String {
    I18N.plural_format(p_k!("browse.picker.selected"), count as u64, &[])
}

pub(crate) fn browse_picker_install_count(count: usize) -> String {
    I18N.plural_format(p_k!("browse.picker.install"), count as u64, &[])
}

pub(crate) fn browse_picker_add_count(count: usize) -> String {
    I18N.plural_format(p_k!("browse.picker.add"), count as u64, &[])
}

pub(crate) fn browse_detail_sources_kicker() -> &'static str {
    tr(k!("browse.detail.sources_kicker"))
}

pub(crate) fn browse_err_no_downloads(name: &str) -> String {
    fmt(k!("browse.err.no_downloads"), &[("name", &name)])
}

pub(crate) fn browse_err_unavailable_from_source() -> &'static str {
    tr(k!("browse.err.unavailable_from_source"))
}

pub(crate) fn browse_err_no_release() -> &'static str {
    tr(k!("browse.err.no_release"))
}

pub(crate) fn browse_err_no_artifacts() -> &'static str {
    tr(k!("browse.err.no_artifacts"))
}

pub(crate) fn browse_err_unsafe_filename() -> &'static str {
    tr(k!("browse.err.unsafe_filename"))
}

pub(crate) fn browse_err_close_game_install() -> &'static str {
    tr(k!("browse.err.close_game_install"))
}

pub(crate) fn browse_err_spawn_catalog() -> &'static str {
    tr(k!("browse.err.spawn_catalog"))
}

pub(crate) fn browse_status_installed_unverified() -> &'static str {
    tr(k!("browse.status.installed_unverified"))
}

pub(crate) fn browse_status_installed_cleanly() -> &'static str {
    tr(k!("browse.status.installed_cleanly"))
}

// ---- Detail Tabs ----

pub(crate) fn detail_tab_description() -> &'static str {
    tr(k!("detail_tabs.tab.description"))
}

pub(crate) fn detail_tab_files() -> &'static str {
    tr(k!("detail_tabs.tab.files"))
}

pub(crate) fn detail_tab_changelog() -> &'static str {
    tr(k!("detail_tabs.tab.changelog"))
}

pub(crate) fn detail_tab_comments() -> &'static str {
    tr(k!("detail_tabs.tab.comments"))
}

pub(crate) fn detail_tab_pak_contents() -> &'static str {
    tr(k!("detail_tabs.tab.pak_contents"))
}

pub(crate) fn detail_tabs_not_installed() -> &'static str {
    tr(k!("detail_tabs.not_installed"))
}

pub(crate) fn detail_tabs_loading_files() -> &'static str {
    tr(k!("detail_tabs.loading_files"))
}

pub(crate) fn detail_tabs_no_files() -> &'static str {
    tr(k!("detail_tabs.no_files"))
}

pub(crate) fn detail_tabs_downloads_short(count: &str) -> String {
    fmt(k!("detail_tabs.downloads_short"), &[("count", &count)])
}

pub(crate) fn detail_tabs_loading_changelog() -> &'static str {
    tr(k!("detail_tabs.loading_changelog"))
}

pub(crate) fn detail_tabs_no_changelog() -> &'static str {
    tr(k!("detail_tabs.no_changelog"))
}

pub(crate) fn detail_tabs_comments_hidden() -> &'static str {
    tr(k!("detail_tabs.comments_hidden"))
}

pub(crate) fn detail_tabs_loading_comments() -> &'static str {
    tr(k!("detail_tabs.loading_comments"))
}

pub(crate) fn detail_tabs_no_comments() -> &'static str {
    tr(k!("detail_tabs.no_comments"))
}

pub(crate) fn detail_tabs_replies_count(count: u64) -> String {
    I18N.plural_format(p_k!("detail_tabs.replies_count"), count, &[])
}

pub(crate) fn detail_tabs_collapsed() -> &'static str {
    tr(k!("detail_tabs.collapsed"))
}

pub(crate) fn detail_tabs_open() -> &'static str {
    tr(k!("detail_tabs.open"))
}

pub(crate) fn detail_tabs_inspecting_vpks() -> &'static str {
    tr(k!("detail_tabs.inspecting_vpks"))
}

pub(crate) fn detail_tabs_filter_placeholder() -> &'static str {
    tr(k!("detail_tabs.filter_placeholder"))
}

pub(crate) fn detail_tabs_paks_count(count: usize) -> String {
    I18N.plural_format(p_k!("detail_tabs.paks_count"), count as u64, &[])
}

pub(crate) fn detail_tabs_files_count(count: usize) -> String {
    I18N.plural_format(p_k!("detail_tabs.files_count"), count as u64, &[])
}

// ---- Installed ----

pub(crate) fn installed_update_all(count: usize) -> String {
    I18N.plural_format(p_k!("installed.update_all_count"), count as u64, &[])
}

pub(crate) fn installed_check_updates() -> &'static str {
    tr(k!("installed.check_updates"))
}

pub(crate) fn installed_install_mod() -> &'static str {
    tr(k!("installed.install_mod"))
}

pub(crate) fn installed_subtitle_count(count: usize) -> String {
    I18N.plural_format(p_k!("installed.subtitle_count"), count as u64, &[])
}

pub(crate) fn installed_file_count(count: usize) -> String {
    I18N.plural_format(p_k!("installed.file_count"), count as u64, &[])
}

pub(crate) fn installed_game_running_locked() -> &'static str {
    tr(k!("installed.game_running_locked"))
}

pub(crate) fn installed_repair_stale_title() -> &'static str {
    tr(k!("installed.repair_stale_title"))
}

pub(crate) fn installed_repair_stale_body() -> &'static str {
    tr(k!("installed.repair_stale_body"))
}

pub(crate) fn installed_loading() -> &'static str {
    tr(k!("installed.loading"))
}

pub(crate) fn installed_empty() -> &'static str {
    tr(k!("installed.empty"))
}

pub(crate) fn installed_badge_unverified() -> &'static str {
    tr(k!("installed.badge.unverified"))
}

pub(crate) fn installed_badge_modified() -> &'static str {
    tr(k!("installed.badge.modified"))
}

pub(crate) fn installed_badge_update_available() -> &'static str {
    tr(k!("installed.badge.update_available"))
}

pub(crate) fn installed_badge_retired() -> &'static str {
    tr(k!("installed.badge.retired"))
}

pub(crate) fn installed_partly_enabled() -> &'static str {
    tr(k!("installed.partly_enabled"))
}

pub(crate) fn installed_unmanaged_vpk() -> &'static str {
    tr(k!("installed.unmanaged_vpk"))
}

pub(crate) fn installed_new_build() -> &'static str {
    tr(k!("installed.new_build"))
}

pub(crate) fn installed_update_to(ver: &str) -> String {
    fmt(k!("installed.update_to"), &[("ver", &ver)])
}

pub(crate) fn installed_restore_previous() -> &'static str {
    tr(k!("installed.restore_previous"))
}

pub(crate) fn installed_edit() -> &'static str {
    tr(k!("installed.edit"))
}

pub(crate) fn installed_adopt() -> &'static str {
    tr(k!("installed.adopt"))
}

pub(crate) fn installed_uninstall_mod() -> &'static str {
    tr(k!("installed.uninstall_mod"))
}

pub(crate) fn installed_drop_hint() -> &'static str {
    tr(k!("installed.drop_hint"))
}

pub(crate) fn installed_modal_local_title() -> &'static str {
    tr(k!("installed.modal.local_title"))
}

pub(crate) fn installed_modal_path_placeholder() -> &'static str {
    tr(k!("installed.modal.path_placeholder"))
}

pub(crate) fn installed_modal_display_name_placeholder() -> &'static str {
    tr(k!("installed.modal.display_name_placeholder"))
}

pub(crate) fn installed_modal_match_title() -> &'static str {
    tr(k!("installed.modal.match_title"))
}

pub(crate) fn installed_modal_match_body(name: &str, reason: &str) -> String {
    fmt(
        k!("installed.modal.match_body"),
        &[("name", &name), ("reason", &reason)],
    )
}

pub(crate) fn installed_modal_install_as_new() -> &'static str {
    tr(k!("installed.modal.install_as_new"))
}

pub(crate) fn installed_modal_replace_existing() -> &'static str {
    tr(k!("installed.modal.replace_existing"))
}

pub(crate) fn installed_modal_adopt_title() -> &'static str {
    tr(k!("installed.modal.adopt_title"))
}

pub(crate) fn installed_modal_edit_title() -> &'static str {
    tr(k!("installed.modal.edit_title"))
}

pub(crate) fn installed_modal_mod_name_placeholder() -> &'static str {
    tr(k!("installed.modal.mod_name_placeholder"))
}

pub(crate) fn installed_modal_pak_placeholder() -> &'static str {
    tr(k!("installed.modal.pak_placeholder"))
}

pub(crate) fn installed_modal_notes_placeholder() -> &'static str {
    tr(k!("installed.modal.notes_placeholder"))
}

pub(crate) fn installed_modal_restore_title() -> &'static str {
    tr(k!("installed.modal.restore_title"))
}

pub(crate) fn installed_modal_restore_body(current: &str, backup: &str) -> String {
    fmt(
        k!("installed.modal.restore_body"),
        &[("current", &current), ("backup", &backup)],
    )
}

pub(crate) fn installed_picker_archive_or_vpk() -> &'static str {
    tr(k!("installed.picker.archive_or_vpk"))
}

pub(crate) fn installed_err_close_game_toggle() -> &'static str {
    tr(k!("installed.err.close_game_toggle"))
}

pub(crate) fn installed_err_close_game_order() -> &'static str {
    tr(k!("installed.err.close_game_order"))
}

pub(crate) fn installed_err_mod_missing() -> &'static str {
    tr(k!("installed.err.mod_missing"))
}

pub(crate) fn installed_err_target_missing() -> &'static str {
    tr(k!("installed.err.target_missing"))
}

pub(crate) fn installed_err_choose_path_or_link() -> &'static str {
    tr(k!("installed.err.choose_path_or_link"))
}

pub(crate) fn installed_err_unrecognized_link() -> &'static str {
    tr(k!("installed.err.unrecognized_link"))
}

pub(crate) fn installed_err_unsupported_link() -> &'static str {
    tr(k!("installed.err.unsupported_link"))
}

pub(crate) fn installed_err_backup_missing() -> &'static str {
    tr(k!("installed.err.backup_missing"))
}

pub(crate) fn installed_status_uninstalled() -> &'static str {
    tr(k!("installed.status.uninstalled"))
}

pub(crate) fn installed_status_restored_named(name: &str) -> String {
    fmt(k!("installed.status.restored_named"), &[("name", &name)])
}

pub(crate) fn installed_status_restored_local() -> &'static str {
    tr(k!("installed.status.restored_local"))
}

pub(crate) fn installed_status_installed_title(name: &str) -> String {
    fmt(k!("installed.status.installed_title"), &[("name", &name)])
}

pub(crate) fn installed_status_installed_named(name: &str) -> String {
    fmt(k!("installed.status.installed_named"), &[("name", &name)])
}

pub(crate) fn installed_status_installed_local() -> &'static str {
    tr(k!("installed.status.installed_local"))
}

pub(crate) fn installed_status_updated_named(name: &str) -> String {
    fmt(k!("installed.status.updated_named"), &[("name", &name)])
}

pub(crate) fn installed_status_replaced_local() -> &'static str {
    tr(k!("installed.status.replaced_local"))
}

pub(crate) fn installed_default_downloaded_mod() -> &'static str {
    tr(k!("installed.default.downloaded_mod"))
}

pub(crate) fn installed_source_link() -> &'static str {
    tr(k!("installed.source.link"))
}

pub(crate) fn installed_clipboard_retry_title() -> &'static str {
    tr(k!("installed.clipboard.retry_title"))
}

pub(crate) fn installed_clipboard_linked_mod() -> &'static str {
    tr(k!("installed.clipboard.linked_mod"))
}

pub(crate) fn installed_clipboard_deadlocker_mod() -> &'static str {
    tr(k!("installed.clipboard.deadlocker_mod"))
}

pub(crate) fn installed_search_placeholder() -> &'static str {
    tr(k!("installed.search_placeholder"))
}

pub(crate) fn installed_filter_all(count: usize) -> String {
    fmt(k!("installed.filter.all"), &[("count", &count)])
}

pub(crate) fn installed_filter_enabled(count: usize) -> String {
    fmt(k!("installed.filter.enabled"), &[("count", &count)])
}

pub(crate) fn installed_filter_disabled(count: usize) -> String {
    fmt(k!("installed.filter.disabled"), &[("count", &count)])
}

pub(crate) fn installed_empty_filtered() -> &'static str {
    tr(k!("installed.empty_filtered"))
}

pub(crate) fn installed_badge_unknown() -> &'static str {
    tr(k!("installed.badge.unknown"))
}

pub(crate) fn installed_badge_locked() -> &'static str {
    tr(k!("installed.badge.locked"))
}

pub(crate) fn installed_select_mod(name: &str) -> String {
    fmt(k!("installed.select_mod"), &[("name", &name)])
}

pub(crate) fn installed_bulk_selected(count: usize) -> String {
    I18N.plural_format(p_k!("installed.bulk.selected"), count as u64, &[])
}

pub(crate) fn installed_bulk_select_all() -> &'static str {
    tr(k!("installed.bulk.select_all"))
}

pub(crate) fn installed_bulk_clear() -> &'static str {
    tr(k!("installed.bulk.clear"))
}

pub(crate) fn installed_bulk_enable() -> &'static str {
    tr(k!("installed.bulk.enable"))
}

pub(crate) fn installed_bulk_disable() -> &'static str {
    tr(k!("installed.bulk.disable"))
}

pub(crate) fn installed_bulk_delete() -> &'static str {
    tr(k!("installed.bulk.delete"))
}

pub(crate) fn installed_bulk_confirm_title() -> &'static str {
    tr(k!("installed.bulk.confirm_title"))
}

pub(crate) fn installed_bulk_confirm_body(count: usize) -> String {
    I18N.plural_format(p_k!("installed.bulk.confirm_body"), count as u64, &[])
}

pub(crate) fn installed_bulk_enabled_done(count: usize) -> String {
    I18N.plural_format(p_k!("installed.bulk.enabled_done"), count as u64, &[])
}

pub(crate) fn installed_bulk_disabled_done(count: usize) -> String {
    I18N.plural_format(p_k!("installed.bulk.disabled_done"), count as u64, &[])
}

pub(crate) fn installed_bulk_deleted_done(count: usize) -> String {
    I18N.plural_format(p_k!("installed.bulk.deleted_done"), count as u64, &[])
}

pub(crate) fn installed_reorder_button() -> &'static str {
    tr(k!("installed.reorder.button"))
}

pub(crate) fn installed_reorder_title() -> &'static str {
    tr(k!("installed.reorder.title"))
}

pub(crate) fn installed_reorder_hint() -> &'static str {
    tr(k!("installed.reorder.hint"))
}

pub(crate) fn installed_reorder_preview_title() -> &'static str {
    tr(k!("installed.reorder.preview_title"))
}

pub(crate) fn installed_reorder_preview_empty() -> &'static str {
    tr(k!("installed.reorder.preview_empty"))
}

pub(crate) fn installed_reorder_preview_count(count: usize) -> String {
    I18N.plural_format(p_k!("installed.reorder.preview_count"), count as u64, &[])
}

pub(crate) fn installed_reorder_lock_changes(count: usize) -> String {
    I18N.plural_format(p_k!("installed.reorder.lock_changes"), count as u64, &[])
}

pub(crate) fn installed_reorder_apply() -> &'static str {
    tr(k!("installed.reorder.apply"))
}

pub(crate) fn installed_reorder_applying() -> &'static str {
    tr(k!("installed.reorder.applying"))
}

pub(crate) fn installed_reorder_reset() -> &'static str {
    tr(k!("installed.reorder.reset"))
}

pub(crate) fn installed_reorder_lock_position() -> &'static str {
    tr(k!("installed.reorder.lock_position"))
}

pub(crate) fn installed_reorder_unlock_position() -> &'static str {
    tr(k!("installed.reorder.unlock_position"))
}

pub(crate) fn installed_reorder_no_movable() -> &'static str {
    tr(k!("installed.reorder.no_movable"))
}

pub(crate) fn installed_reorder_applied_ok() -> &'static str {
    tr(k!("installed.reorder.applied_ok"))
}

pub(crate) fn installed_reorder_chunks(count: usize) -> String {
    I18N.plural_format(p_k!("installed.reorder.chunks"), count as u64, &[])
}

pub(crate) fn installed_edit_lock_position() -> &'static str {
    tr(k!("installed.edit.lock_position"))
}

pub(crate) fn installed_link_gb_action() -> &'static str {
    tr(k!("installed.link_gb.action"))
}

pub(crate) fn installed_link_gb_title() -> &'static str {
    tr(k!("installed.link_gb.title"))
}

pub(crate) fn installed_link_gb_hint() -> &'static str {
    tr(k!("installed.link_gb.hint"))
}

pub(crate) fn installed_link_gb_placeholder() -> &'static str {
    tr(k!("installed.link_gb.placeholder"))
}

pub(crate) fn installed_link_gb_submit() -> &'static str {
    tr(k!("installed.link_gb.submit"))
}

pub(crate) fn installed_link_gb_linking() -> &'static str {
    tr(k!("installed.link_gb.linking"))
}

pub(crate) fn installed_link_gb_err_empty() -> &'static str {
    tr(k!("installed.link_gb.err_empty"))
}

pub(crate) fn installed_link_gb_err_not_gb() -> &'static str {
    tr(k!("installed.link_gb.err_not_gb"))
}

pub(crate) fn installed_link_gb_linked_ok(name: &str) -> String {
    fmt(k!("installed.link_gb.linked_ok"), &[("name", &name)])
}

// ---- CompLock (extra) ----

pub(crate) fn complock_restage_gameinfo() -> &'static str {
    tr(k!("complock.restage_gameinfo"))
}

pub(crate) fn complock_stage_gameinfo() -> &'static str {
    tr(k!("complock.stage_gameinfo"))
}

pub(crate) fn complock_stage_gameinfo_profile() -> &'static str {
    tr(k!("complock.stage_gameinfo_profile"))
}

pub(crate) fn complock_undo_gameinfo() -> &'static str {
    tr(k!("complock.undo_gameinfo"))
}

pub(crate) fn complock_confirm_remove() -> &'static str {
    tr(k!("complock.confirm_remove"))
}

pub(crate) fn complock_remove_all() -> &'static str {
    tr(k!("complock.remove_all"))
}

pub(crate) fn complock_stage_hint() -> &'static str {
    tr(k!("complock.stage_hint"))
}

pub(crate) fn complock_custom_build() -> &'static str {
    tr(k!("complock.custom_build"))
}

pub(crate) fn complock_open_hpbars_builder() -> &'static str {
    tr(k!("complock.open_hpbars_builder"))
}

pub(crate) fn complock_hitsound_hint() -> &'static str {
    tr(k!("complock.hitsound_hint"))
}

pub(crate) fn complock_builder_installed(name: &str) -> String {
    fmt(k!("complock.builder_installed"), &[("name", &name)])
}

pub(crate) fn complock_builder_updated(name: &str) -> String {
    fmt(k!("complock.builder_updated"), &[("name", &name)])
}

pub(crate) fn complock_builder_open_failed(err: &str) -> String {
    fmt(k!("complock.builder_open_failed"), &[("err", &err)])
}

pub(crate) fn installed_customize_builder() -> &'static str {
    tr(k!("installed.customize_builder"))
}

// ---- Conflict ----

pub(crate) fn conflict_slot_title() -> &'static str {
    tr(k!("conflict.slot_title"))
}

pub(crate) fn conflict_slot_body() -> &'static str {
    tr(k!("conflict.slot_body"))
}

pub(crate) fn conflict_looks_like_pack(label: &str, file: &str) -> String {
    fmt(
        k!("conflict.looks_like_pack"),
        &[("label", &label), ("file", &file)],
    )
}

pub(crate) fn conflict_replace() -> &'static str {
    tr(k!("conflict.replace"))
}

pub(crate) fn conflict_keep_both() -> &'static str {
    tr(k!("conflict.keep_both"))
}

pub(crate) fn conflict_move_existing() -> &'static str {
    tr(k!("conflict.move_existing"))
}

pub(crate) fn conflict_hero_title() -> &'static str {
    tr(k!("conflict.hero_title"))
}

pub(crate) fn conflict_hero_body(name: &str) -> String {
    fmt(k!("conflict.hero_body"), &[("name", &name)])
}

pub(crate) fn conflict_enable_both() -> &'static str {
    tr(k!("conflict.enable_both"))
}

pub(crate) fn conflict_both_new_first() -> &'static str {
    tr(k!("conflict.both_new_first"))
}

pub(crate) fn conflict_swap() -> &'static str {
    tr(k!("conflict.swap"))
}

pub(crate) fn conflict_swap_for_new() -> &'static str {
    tr(k!("conflict.swap_for_new"))
}

// ---- Crosshair ----

tr_fns! {
    crosshair_origin_not_loaded => "crosshair.origin.not_loaded",
    crosshair_origin_loaded_steam => "crosshair.origin.loaded_steam",
    crosshair_origin_loaded_game => "crosshair.origin.loaded_game",
    crosshair_origin_default_preset => "crosshair.origin.default_preset",
    crosshair_origin_load_failed => "crosshair.origin.load_failed",
    crosshair_origin_applied => "crosshair.origin.applied",
    crosshair_apply => "crosshair.apply",
    crosshair_reset => "crosshair.reset",
    crosshair_import_game => "crosshair.import_game",
    crosshair_imported => "crosshair.imported",
    crosshair_import_none => "crosshair.import_none",
    crosshair_import_failed => "crosshair.import_failed",
    crosshair_pin_window => "crosshair.pin_window",
    crosshair_pinned => "crosshair.pinned",
    crosshair_copy_commands => "crosshair.copy_commands",
    crosshair_copied => "crosshair.copied",
    crosshair_paste_code => "crosshair.paste_code",
    crosshair_pasted => "crosshair.pasted",
    crosshair_copy_code => "crosshair.copy_code",
    crosshair_code_no_share_code => "crosshair.code_no_share_code",
    crosshair_code_failed => "crosshair.code_failed",
    crosshair_applied_ok => "crosshair.applied_ok",
    crosshair_applied_running_hint => "crosshair.applied_running_hint",
    crosshair_apply_failed => "crosshair.apply_failed",
    crosshair_banner_running_title => "crosshair.banner.running_title",
    crosshair_banner_running_body => "crosshair.banner.running_body",
    crosshair_banner_themed_title => "crosshair.banner.themed_title",
    crosshair_banner_themed_body => "crosshair.banner.themed_body",
    crosshair_banner_hud_title => "crosshair.banner.hud_title",
    crosshair_banner_hud_body => "crosshair.banner.hud_body",
    crosshair_backdrop_street => "crosshair.backdrop_street",
    crosshair_backdrop_sandbox => "crosshair.backdrop_sandbox",
    crosshair_backdrop_plain => "crosshair.backdrop_plain",
    crosshair_follow_hint => "crosshair.follow_hint",
    crosshair_resolution_label => "crosshair.resolution_label",
    crosshair_zoom_in => "crosshair.zoom_in",
    crosshair_zoom_out => "crosshair.zoom_out",
    crosshair_zoom_reset => "crosshair.zoom_reset",
    crosshair_tab_lines => "crosshair.tab.lines",
    crosshair_tab_dot => "crosshair.tab.dot",
    crosshair_tab_color => "crosshair.tab.color",
    crosshair_tab_game => "crosshair.tab.game",
    crosshair_tab_group => "crosshair.tab.group",
    crosshair_gap => "crosshair.gap",
    crosshair_height => "crosshair.height",
    crosshair_width => "crosshair.width",
    crosshair_opacity => "crosshair.opacity",
    crosshair_section_outline => "crosshair.section.outline",
    crosshair_outline_width => "crosshair.outline_width",
    crosshair_outline_gap => "crosshair.outline_gap",
    crosshair_outline_opacity => "crosshair.outline_opacity",
    crosshair_dot_size => "crosshair.dot_size",
    crosshair_dot_opacity => "crosshair.dot_opacity",
    crosshair_dot_hidden_hint => "crosshair.dot_hidden_hint",
    crosshair_color_label => "crosshair.color_label",
    crosshair_outline_color_label => "crosshair.outline_color_label",
    crosshair_red => "crosshair.red",
    crosshair_green => "crosshair.green",
    crosshair_blue => "crosshair.blue",
    crosshair_static_gap => "crosshair.static_gap",
    crosshair_static_gap_desc => "crosshair.static_gap_desc",
    crosshair_disable_hero => "crosshair.disable_hero",
    crosshair_disable_hero_desc => "crosshair.disable_hero_desc",
    crosshair_game_explainer => "crosshair.game_explainer",
    crosshair_presets_save_current => "crosshair.presets.save_current",
    crosshair_presets_deselect => "crosshair.presets.deselect",
    crosshair_presets_placeholder => "crosshair.presets.placeholder",
    crosshair_presets_save => "crosshair.presets.save",
    crosshair_presets_cancel => "crosshair.presets.cancel",
    crosshair_presets_empty => "crosshair.presets.empty",
    crosshair_presets_apply => "crosshair.presets.apply",
    crosshair_presets_delete => "crosshair.presets.delete",
    crosshair_presets_save_failed => "crosshair.presets.save_failed",
    crosshair_unknown_account => "crosshair.unknown_account",
}

pub(crate) fn crosshair_steam_account(id: &str) -> String {
    fmt(k!("crosshair.steam_account"), &[("id", &id)])
}

pub(crate) fn crosshair_unsaved(origin: &str) -> String {
    fmt(k!("crosshair.unsaved"), &[("origin", &origin)])
}

pub(crate) fn crosshair_zoom_factor(zoom: &str) -> String {
    fmt(k!("crosshair.zoom_factor"), &[("zoom", &zoom)])
}

pub(crate) fn crosshair_rgb_readout(r: u8, g: u8, b: u8) -> String {
    fmt(
        k!("crosshair.rgb_readout"),
        &[("r", &r), ("g", &g), ("b", &b)],
    )
}

pub(crate) fn crosshair_presets_title(count: usize) -> String {
    fmt(k!("crosshair.presets.title"), &[("count", &count)])
}

// ---- Performance ----

pub(crate) fn performance_subtitle() -> &'static str {
    tr(k!("performance.subtitle"))
}

pub(crate) fn perf_tier_label(tier: Tier) -> &'static str {
    match tier {
        Tier::Pretty => tr(k!("performance.tier.pretty")),
        Tier::Balanced => tr(k!("performance.tier.balanced")),
        Tier::Sweaty => tr(k!("performance.tier.sweaty")),
        Tier::Potato => tr(k!("performance.tier.potato")),
    }
}

pub(crate) fn performance_reinstall() -> &'static str {
    tr(k!("performance.reinstall"))
}

pub(crate) fn performance_install_with_size(size: &str) -> String {
    fmt(k!("performance.install_with_size"), &[("size", &size)])
}

pub(crate) fn performance_comment_out_val() -> &'static str {
    tr(k!("performance.comment_out_val"))
}

pub(crate) fn performance_applying() -> &'static str {
    tr(k!("performance.applying"))
}

pub(crate) fn performance_apply_changes(count: usize) -> String {
    I18N.plural_format(p_k!("performance.apply_changes"), count as u64, &[])
}

pub(crate) fn performance_pending_changes(count: usize) -> String {
    I18N.plural_format(p_k!("performance.pending_changes"), count as u64, &[])
}

pub(crate) fn performance_game_running() -> &'static str {
    tr(k!("performance.game_running"))
}

pub(crate) fn performance_hide_review() -> &'static str {
    tr(k!("performance.hide_review"))
}

pub(crate) fn performance_review() -> &'static str {
    tr(k!("performance.review"))
}

pub(crate) fn performance_discard_all() -> &'static str {
    tr(k!("performance.discard_all"))
}

pub(crate) fn performance_search_placeholder() -> &'static str {
    tr(k!("performance.search_placeholder"))
}

pub(crate) fn performance_complock_locked_title() -> &'static str {
    tr(k!("performance.complock_locked_title"))
}

pub(crate) fn performance_complock_locked_body() -> &'static str {
    tr(k!("performance.complock_locked_body"))
}

pub(crate) fn performance_catalog_offline() -> &'static str {
    tr(k!("performance.catalog_offline"))
}

pub(crate) fn performance_catalog_not_cached() -> &'static str {
    tr(k!("performance.catalog_not_cached"))
}

pub(crate) fn performance_pending() -> &'static str {
    tr(k!("performance.pending"))
}

pub(crate) fn performance_inspector_kicker() -> &'static str {
    tr(k!("performance.inspector_kicker"))
}

pub(crate) fn performance_default_val(val: &str) -> String {
    fmt(k!("performance.default_val"), &[("val", &val)])
}

pub(crate) fn performance_current_on_disk(val: &str) -> String {
    fmt(k!("performance.current_on_disk"), &[("val", &val)])
}

pub(crate) fn performance_unset() -> &'static str {
    tr(k!("performance.unset"))
}

pub(crate) fn performance_select_convar() -> &'static str {
    tr(k!("performance.select_convar"))
}

pub(crate) fn performance_locked_safety() -> &'static str {
    tr(k!("performance.locked_safety"))
}

pub(crate) fn performance_comment_out() -> &'static str {
    tr(k!("performance.comment_out"))
}

pub(crate) fn performance_value_placeholder() -> &'static str {
    tr(k!("performance.value_placeholder"))
}

pub(crate) fn performance_stage() -> &'static str {
    tr(k!("performance.stage"))
}

pub(crate) fn performance_already_matches_title() -> &'static str {
    tr(k!("performance.already_matches_title"))
}

pub(crate) fn performance_already_matches_body() -> &'static str {
    tr(k!("performance.already_matches_body"))
}

pub(crate) fn performance_staged_complock(count: usize) -> String {
    I18N.plural_format(p_k!("performance.staged_complock"), count as u64, &[])
}

pub(crate) fn performance_staged_apply_hint() -> &'static str {
    tr(k!("performance.staged_apply_hint"))
}

pub(crate) fn performance_staged_preset(tier: Tier, skipped: usize) -> String {
    let tier_label = perf_tier_label(tier);
    fmt(
        k!("performance.staged_preset"),
        &[("tier", &tier_label), ("skipped", &skipped)],
    )
}

pub(crate) fn performance_invalid_piece_url(url: &str) -> String {
    fmt(k!("performance.invalid_piece_url"), &[("url", &url)])
}

pub(crate) fn performance_downloading_pct(title: &str, pct: u8) -> String {
    fmt(
        k!("performance.downloading_pct"),
        &[("title", &title), ("pct", &pct)],
    )
}

pub(crate) fn performance_downloading_ellipsis(title: &str) -> String {
    fmt(k!("performance.downloading_ellipsis"), &[("title", &title)])
}

pub(crate) fn performance_err_close_game_packs() -> &'static str {
    tr(k!("performance.err.close_game_packs"))
}

pub(crate) fn performance_staged_to_match_pack() -> &'static str {
    tr(k!("performance.staged_to_match_pack"))
}

pub(crate) fn performance_installed_slot(title: &str) -> String {
    fmt(k!("performance.installed_slot"), &[("title", &title)])
}

pub(crate) fn performance_installed_cleanly(title: &str) -> String {
    fmt(k!("performance.installed_cleanly"), &[("title", &title)])
}

pub(crate) fn performance_complock_pack_label() -> &'static str {
    tr(k!("performance.complock_pack_label"))
}

pub(crate) fn performance_err_close_game_write() -> &'static str {
    tr(k!("performance.err.close_game_write"))
}

pub(crate) fn performance_applied_gameinfo(count: usize) -> String {
    I18N.plural_format(p_k!("performance.applied_gameinfo"), count as u64, &[])
}

pub(crate) fn performance_backup_saved() -> &'static str {
    tr(k!("performance.backup_saved"))
}

pub(crate) fn performance_applied_convars(count: usize) -> String {
    I18N.plural_format(p_k!("performance.applied_convars"), count as u64, &[])
}

pub(crate) fn performance_err_apply_gameinfo() -> &'static str {
    tr(k!("performance.err.apply_gameinfo"))
}

pub(crate) fn performance_err_close_game_restore() -> &'static str {
    tr(k!("performance.err.close_game_restore"))
}

pub(crate) fn performance_restored_gameinfo() -> &'static str {
    tr(k!("performance.restored_gameinfo"))
}

pub(crate) fn performance_restored_gameinfo_body() -> &'static str {
    tr(k!("performance.restored_gameinfo_body"))
}

pub(crate) fn performance_err_no_gameinfo_backup() -> &'static str {
    tr(k!("performance.err.no_gameinfo_backup"))
}

pub(crate) fn performance_err_no_gameinfo_backup_hint() -> &'static str {
    tr(k!("performance.err.no_gameinfo_backup_hint"))
}

pub(crate) fn performance_err_restore_gameinfo() -> &'static str {
    tr(k!("performance.err.restore_gameinfo"))
}

pub(crate) fn performance_err_close_game_remove() -> &'static str {
    tr(k!("performance.err.close_game_remove"))
}

pub(crate) fn performance_restored_mods_mount_kept() -> &'static str {
    tr(k!("performance.restored_mods_mount_kept"))
}

pub(crate) fn performance_removed_packs_and_gameinfo(count: usize) -> String {
    I18N.plural_format(
        p_k!("performance.removed_packs_and_gameinfo"),
        count as u64,
        &[],
    )
}

pub(crate) fn performance_removed_packs(count: usize) -> String {
    I18N.plural_format(p_k!("performance.removed_packs"), count as u64, &[])
}

pub(crate) fn performance_complock_removed() -> &'static str {
    tr(k!("performance.complock_removed"))
}

pub(crate) fn performance_addons_and_gameinfo() -> &'static str {
    tr(k!("performance.addons_and_gameinfo"))
}

pub(crate) fn performance_err_remove_complock() -> &'static str {
    tr(k!("performance.err.remove_complock"))
}

// ---- Profiles ----

tr_fns! {
    profiles_subtitle => "profiles.subtitle",
    profiles_turn_on => "profiles.turn_on",
    profiles_enable_kicker => "profiles.enable_kicker",
    profiles_enable_body => "profiles.enable_body",
    profiles_unsupported_title => "profiles.unsupported_title",
    profiles_unsupported_body => "profiles.unsupported_body",
    profiles_game_running_locked => "profiles.game_running_locked",
    profiles_create => "profiles.create",
    profiles_switch => "profiles.switch",
    profiles_duplicate => "profiles.duplicate",
    profiles_name_placeholder => "profiles.name_placeholder",
    profiles_new_profile => "profiles.new_profile",
    profiles_edit => "profiles.edit",
    profiles_edit_modal_create => "profiles.edit_modal_create",
    profiles_edit_modal_edit => "profiles.edit_modal_edit",
    profiles_description_placeholder => "profiles.description_placeholder",
    profiles_hide_mods => "profiles.hide_mods",
    profiles_no_mods => "profiles.no_mods",
    profiles_open_folder => "profiles.open_folder",
    profiles_export => "profiles.export",
    profiles_sync => "profiles.sync",
    profiles_manage_link => "profiles.manage_link",
    profiles_active_badge => "profiles.active_badge",
    profiles_default_badge => "profiles.default_badge",
    profiles_import_btn => "profiles.import_btn",
    profiles_import_title => "profiles.import_title",
    profiles_import_tab_bundle => "profiles.import_tab_bundle",
    profiles_import_tab_share => "profiles.import_tab_share",
    profiles_import_choose_folder => "profiles.import_choose_folder",
    profiles_import_dest_new => "profiles.import_dest_new",
    profiles_import_dest_active => "profiles.import_dest_active",
    profiles_import_run => "profiles.import_run",
    profiles_share_code_placeholder => "profiles.share_code_placeholder",
    profiles_share_fetch => "profiles.share_fetch",
    profiles_share_fetching => "profiles.share_fetching",
    profiles_share_cancelled => "profiles.share_cancelled",
    profiles_share_btn => "profiles.share_btn",
    profiles_share_modal_title => "profiles.share_modal_title",
    profiles_share_none_eligible => "profiles.share_none_eligible",
    profiles_share_generate => "profiles.share_generate",
    profiles_share_generating => "profiles.share_generating",
    profiles_share_copy => "profiles.share_copy",
    profiles_share_copied => "profiles.share_copied",
    profiles_err_name_required => "profiles.err_name_required",
    profiles_share_format_mp1 => "profiles.share.format_mp1",
    profiles_share_format_file => "profiles.share.format_file",
    profiles_share_format_dmm => "profiles.share.format_dmm",
    profiles_share_include_gameinfo => "profiles.share.include_gameinfo",
    profiles_share_include_crosshair => "profiles.share.include_crosshair",
    profiles_share_save_file => "profiles.share.save_file",
    profiles_share_saving => "profiles.share.saving",
    profiles_share_upload_dmm => "profiles.share.upload_dmm",
    profiles_import_choose_file => "profiles.import.choose_file",
    profiles_import_status_exact => "profiles.import.status_exact",
    profiles_import_status_upgraded => "profiles.import.status_upgraded",
    profiles_import_status_vault => "profiles.import.status_vault",
    profiles_import_status_unresolvable => "profiles.import.status_unresolvable",
    profiles_import_apply_crosshair => "profiles.import.apply_crosshair",
    profiles_import_autoexec_title => "profiles.import.autoexec_title",
    profiles_import_submit => "profiles.import.submit",
    profiles_import_err_none_installed => "profiles.import.err_none_installed",
}

pub(crate) fn profiles_mod_count(count: usize) -> String {
    I18N.plural_format(p_k!("profiles.mod_count"), count as u64, &[])
}

pub(crate) fn profiles_delete_confirm(name: &str) -> String {
    fmt(k!("profiles.delete_confirm"), &[("name", &name)])
}

pub(crate) fn profiles_created_banner(name: &str) -> String {
    fmt(k!("profiles.created_banner"), &[("name", &name)])
}

pub(crate) fn profiles_duplicated_banner(name: &str) -> String {
    fmt(k!("profiles.duplicated_banner"), &[("name", &name)])
}

pub(crate) fn profiles_updated_banner(name: &str) -> String {
    fmt(k!("profiles.updated_banner"), &[("name", &name)])
}

pub(crate) fn profiles_switched_banner(name: &str) -> String {
    fmt(k!("profiles.switched_banner"), &[("name", &name)])
}

pub(crate) fn profiles_deleted_banner(name: &str) -> String {
    fmt(k!("profiles.deleted_banner"), &[("name", &name)])
}

pub(crate) fn profiles_enabled_of_total(enabled: usize, total: usize, size: &str) -> String {
    fmt(
        k!("profiles.enabled_of_total"),
        &[("enabled", &enabled), ("total", &total), ("size", &size)],
    )
}

pub(crate) fn profiles_created_date(date: &str) -> String {
    fmt(k!("profiles.created_date"), &[("date", &date)])
}

pub(crate) fn profiles_last_used_date(date: &str) -> String {
    fmt(k!("profiles.last_used_date"), &[("date", &date)])
}

pub(crate) fn profiles_show_mods(count: usize) -> String {
    I18N.plural_format(p_k!("profiles.show_mods"), count as u64, &[])
}

pub(crate) fn profiles_exported_banner(count: usize, path: &str) -> String {
    I18N.plural_format(
        p_k!("profiles.exported_banner"),
        count as u64,
        &[("path", &path)],
    )
}

pub(crate) fn profiles_mod_pak(pak: u32) -> String {
    let padded = format!("{pak:02}");
    fmt(k!("profiles.mod_pak"), &[("pak", &padded)])
}

pub(crate) fn profiles_import_source_summary(
    manager: &str,
    name: &str,
    enabled: usize,
    total: usize,
) -> String {
    fmt(
        k!("profiles.import_source_summary"),
        &[
            ("manager", &manager),
            ("name", &name),
            ("enabled", &enabled),
            ("total", &total),
        ],
    )
}

pub(crate) fn profiles_import_bundle_done(
    imported: usize,
    adopted: usize,
    skipped: usize,
) -> String {
    fmt(
        k!("profiles.import_bundle_done"),
        &[
            ("imported", &imported),
            ("adopted", &adopted),
            ("skipped", &skipped),
        ],
    )
}

pub(crate) fn profiles_share_download_import(count: usize) -> String {
    I18N.plural_format(p_k!("profiles.share_download_import"), count as u64, &[])
}

pub(crate) fn profiles_share_progress(done: usize, total: usize, name: &str) -> String {
    fmt(
        k!("profiles.share_progress"),
        &[("done", &done), ("total", &total), ("name", &name)],
    )
}

pub(crate) fn profiles_share_excluded(count: usize) -> String {
    I18N.plural_format(p_k!("profiles.share_excluded"), count as u64, &[])
}

pub(crate) fn profiles_share_code_ready(code: &str) -> String {
    fmt(k!("profiles.share_code_ready"), &[("code", &code)])
}

pub(crate) fn profiles_vault_disk(size: &str) -> String {
    fmt(k!("profiles.vault_disk"), &[("size", &size)])
}

pub(crate) fn profiles_share_file_saved(path: &str) -> String {
    fmt(k!("profiles.share.file_saved"), &[("path", &path)])
}

pub(crate) fn profiles_share_discord_ready(chars: usize) -> String {
    fmt(k!("profiles.share.discord_ready"), &[("chars", &chars)])
}

pub(crate) fn profiles_share_discord_over(chars: usize) -> String {
    fmt(k!("profiles.share.discord_over"), &[("chars", &chars)])
}

pub(crate) fn profiles_import_preview_counts(
    schema: &str,
    download: usize,
    vault: usize,
    unresolvable: usize,
) -> String {
    fmt(
        k!("profiles.import.preview_counts"),
        &[
            ("schema", &schema),
            ("download", &download),
            ("vault", &vault),
            ("unresolvable", &unresolvable),
        ],
    )
}

pub(crate) fn profiles_import_apply_gameinfo(preset: &str) -> String {
    fmt(k!("profiles.import.apply_gameinfo"), &[("preset", &preset)])
}

pub(crate) fn profiles_import_apply_autoexec(count: usize) -> String {
    fmt(k!("profiles.import.apply_autoexec"), &[("count", &count)])
}

pub(crate) fn profiles_import_done_vault_banner(
    name: &str,
    downloaded: usize,
    vault: usize,
    skipped: usize,
) -> String {
    fmt(
        k!("profiles.import.done_vault_banner"),
        &[
            ("name", &name),
            ("downloaded", &downloaded),
            ("vault", &vault),
            ("skipped", &skipped),
        ],
    )
}

pub(crate) fn profiles_import_integrity_warning(details: &str) -> String {
    fmt(
        k!("profiles.import.integrity_warning"),
        &[("details", &details)],
    )
}

// ---- Repair ----

pub(crate) fn repair_subtitle() -> &'static str {
    tr(k!("repair.subtitle"))
}

pub(crate) fn repair_game_running_locked() -> &'static str {
    tr(k!("repair.game_running_locked"))
}

pub(crate) fn repair_stale_title() -> &'static str {
    tr(k!("repair.stale_title"))
}

pub(crate) fn repair_stale_body() -> &'static str {
    tr(k!("repair.stale_body"))
}

pub(crate) fn repair_scanning_mods() -> &'static str {
    tr(k!("repair.scanning_mods"))
}

pub(crate) fn repair_no_mods() -> &'static str {
    tr(k!("repair.no_mods"))
}

pub(crate) fn repair_scanning() -> &'static str {
    tr(k!("repair.scanning"))
}

pub(crate) fn repair_rescan() -> &'static str {
    tr(k!("repair.rescan"))
}

pub(crate) fn repair_undo_last() -> &'static str {
    tr(k!("repair.undo_last"))
}

pub(crate) fn repair_remove_package() -> &'static str {
    tr(k!("repair.remove_package"))
}

pub(crate) fn repair_n_mods(count: usize) -> String {
    I18N.plural_format(p_k!("repair.repair_n_mods"), count as u64, &[])
}

pub(crate) fn repair_reapply() -> &'static str {
    tr(k!("repair.reapply"))
}

pub(crate) fn repair_confirm_kicker() -> &'static str {
    tr(k!("repair.confirm_kicker"))
}

pub(crate) fn repair_confirm_undo_title() -> &'static str {
    tr(k!("repair.confirm.undo_title"))
}

pub(crate) fn repair_confirm_undo_body() -> &'static str {
    tr(k!("repair.confirm.undo_body"))
}

pub(crate) fn repair_confirm_remove_title() -> &'static str {
    tr(k!("repair.confirm.remove_title"))
}

pub(crate) fn repair_confirm_remove_body() -> &'static str {
    tr(k!("repair.confirm.remove_body"))
}

pub(crate) fn repair_confirm_remove_btn() -> &'static str {
    tr(k!("repair.confirm.remove_btn"))
}

pub(crate) fn repair_status_label(status: RepairStatus) -> &'static str {
    match status {
        RepairStatus::Works => tr(k!("repair.status.works")),
        RepairStatus::Fixable => tr(k!("repair.status.fixable")),
        RepairStatus::PartlyFixable => tr(k!("repair.status.partly_fixable")),
        RepairStatus::NeedsUpdate => tr(k!("repair.status.needs_update")),
        RepairStatus::Fixed => tr(k!("repair.status.repaired")),
        RepairStatus::OriginalFiles => tr(k!("repair.status.original_files")),
        RepairStatus::NotChecked => tr(k!("repair.status.not_checked")),
    }
}

pub(crate) fn repair_symptom_label(symptom: ModHealthSymptom) -> &'static str {
    match symptom {
        ModHealthSymptom::CameraAim => tr(k!("repair.symptom.camera_aim")),
        ModHealthSymptom::Animations => tr(k!("repair.symptom.animations")),
        ModHealthSymptom::Appearance => tr(k!("repair.symptom.appearance")),
        ModHealthSymptom::Model => tr(k!("repair.symptom.model")),
        ModHealthSymptom::GameData => tr(k!("repair.symptom.game_data")),
        ModHealthSymptom::CrashRisk => tr(k!("repair.symptom.crash_risk")),
    }
}

pub(crate) fn repair_stage_label(stage: RepairPlanStage, checked: u32, total: u32) -> String {
    match stage {
        RepairPlanStage::ReadingGame => tr(k!("repair.stage.reading_game")).to_owned(),
        RepairPlanStage::CheckingMods => fmt(
            k!("repair.stage.checking_mods"),
            &[("checked", &checked), ("total", &total)],
        ),
        RepairPlanStage::MergingData => tr(k!("repair.stage.merging_data")).to_owned(),
        RepairPlanStage::CheckingAnimations => {
            tr(k!("repair.stage.checking_animations")).to_owned()
        }
        RepairPlanStage::RepairingModels => tr(k!("repair.stage.repairing_models")).to_owned(),
        RepairPlanStage::CheckingProblems => tr(k!("repair.stage.checking_problems")).to_owned(),
        RepairPlanStage::WritingPackage => tr(k!("repair.stage.writing_package")).to_owned(),
    }
}

pub(crate) fn repair_subtitle_with_build(build: u64) -> String {
    fmt(k!("repair.subtitle_build"), &[("build", &build)])
}

pub(crate) fn repair_progress_checking(checked: usize, total: usize) -> String {
    fmt(
        k!("repair.progress.checking"),
        &[("checked", &checked), ("total", &total)],
    )
}

pub(crate) fn repair_progress_starting() -> &'static str {
    tr(k!("repair.progress.starting"))
}

pub(crate) fn repair_copy_diagnostics() -> &'static str {
    tr(k!("repair.copy_diagnostics"))
}

pub(crate) fn repair_copy_mod_diag() -> &'static str {
    tr(k!("repair.copy_mod_diag"))
}

pub(crate) fn repair_diagnostics_copied() -> &'static str {
    tr(k!("repair.diagnostics_copied"))
}

pub(crate) fn repair_overlay_active() -> &'static str {
    tr(k!("repair.overlay.active"))
}

pub(crate) fn repair_overlay_stale() -> &'static str {
    tr(k!("repair.overlay.stale"))
}

pub(crate) fn repair_overlay_absent() -> &'static str {
    tr(k!("repair.overlay.absent"))
}

pub(crate) fn repair_kpi_overlay() -> &'static str {
    tr(k!("repair.kpi.overlay"))
}

pub(crate) fn repair_kpi_fixable() -> &'static str {
    tr(k!("repair.kpi.fixable"))
}

pub(crate) fn repair_kpi_repaired() -> &'static str {
    tr(k!("repair.kpi.repaired"))
}

pub(crate) fn repair_kpi_folder() -> &'static str {
    tr(k!("repair.kpi.folder"))
}

pub(crate) fn repair_auto_fix_toggle() -> &'static str {
    tr(k!("repair.auto_fix_toggle"))
}

pub(crate) fn repair_fixes_kicker() -> &'static str {
    tr(k!("repair.fixes_kicker"))
}

pub(crate) fn repair_fixed_kicker() -> &'static str {
    tr(k!("repair.fixed_kicker"))
}

pub(crate) fn repair_remaining_kicker() -> &'static str {
    tr(k!("repair.remaining_kicker"))
}

pub(crate) fn repair_single_mod() -> &'static str {
    tr(k!("repair.single_mod"))
}

pub(crate) fn repair_use_original_files() -> &'static str {
    tr(k!("repair.use_original_files"))
}

pub(crate) fn repair_reenable_repair() -> &'static str {
    tr(k!("repair.reenable_repair"))
}

pub(crate) fn repair_disable_mod() -> &'static str {
    tr(k!("repair.disable_mod"))
}

pub(crate) fn repair_result_opt_updated() -> &'static str {
    tr(k!("repair.result.opt_updated"))
}

pub(crate) fn repair_mod_disabled_banner() -> &'static str {
    tr(k!("repair.mod_disabled_banner"))
}

pub(crate) fn repair_show_fewer() -> &'static str {
    tr(k!("repair.show_fewer"))
}

pub(crate) fn repair_show_all_changes(count: usize) -> String {
    I18N.plural_format(p_k!("repair.show_all_changes"), count as u64, &[])
}

pub(crate) fn repair_search_placeholder() -> &'static str {
    tr(k!("repair.search_placeholder"))
}

pub(crate) fn repair_filter_all(count: usize) -> String {
    fmt(k!("repair.filter.all"), &[("count", &count)])
}

pub(crate) fn repair_filter_attention(count: usize) -> String {
    fmt(k!("repair.filter.attention"), &[("count", &count)])
}

pub(crate) fn repair_filter_fixable(count: usize) -> String {
    fmt(k!("repair.filter.fixable"), &[("count", &count)])
}

pub(crate) fn repair_filter_repaired(count: usize) -> String {
    fmt(k!("repair.filter.repaired"), &[("count", &count)])
}

pub(crate) fn repair_filter_needs_update(count: usize) -> String {
    fmt(k!("repair.filter.needs_update"), &[("count", &count)])
}

pub(crate) fn repair_filter_works(count: usize) -> String {
    fmt(k!("repair.filter.works"), &[("count", &count)])
}

pub(crate) fn repair_tab_compat(count: usize) -> String {
    fmt(k!("repair.tab.compat"), &[("count", &count)])
}

pub(crate) fn repair_tab_conflicts(count: usize) -> String {
    fmt(k!("repair.tab.conflicts"), &[("count", &count)])
}

pub(crate) fn repair_tab_health(count: usize) -> String {
    fmt(k!("repair.tab.health"), &[("count", &count)])
}

pub(crate) fn repair_analyze_conflicts() -> &'static str {
    tr(k!("repair.analyze_conflicts"))
}

pub(crate) fn repair_analyzing_conflicts() -> &'static str {
    tr(k!("repair.analyzing_conflicts"))
}

pub(crate) fn repair_reanalyze_conflicts() -> &'static str {
    tr(k!("repair.reanalyze_conflicts"))
}

pub(crate) fn repair_reset_choices() -> &'static str {
    tr(k!("repair.reset_choices"))
}

pub(crate) fn repair_review_prompt() -> &'static str {
    tr(k!("repair.review_prompt"))
}

pub(crate) fn repair_conflict_load_order() -> &'static str {
    tr(k!("repair.conflict.load_order"))
}

pub(crate) fn repair_conflict_keep_vanilla() -> String {
    tr(k!("repair.conflict.keep_vanilla")).to_owned()
}

pub(crate) fn repair_section_loc_conflicts(count: usize) -> String {
    fmt(k!("repair.section.loc_conflicts"), &[("count", &count)])
}

pub(crate) fn repair_section_data_conflicts(count: usize) -> String {
    fmt(k!("repair.section.data_conflicts"), &[("count", &count)])
}

pub(crate) fn repair_section_file_overlaps(count: usize) -> String {
    fmt(k!("repair.section.file_overlaps"), &[("count", &count)])
}

pub(crate) fn repair_overlap_detail(winner: &str, pak: u32, shadowed: &str) -> String {
    let pak_str = format!("{pak:02}");
    fmt(
        k!("repair.overlap_detail"),
        &[
            ("winner", &winner),
            ("pak", &pak_str),
            ("shadowed", &shadowed),
        ],
    )
}

pub(crate) fn repair_section_diagnostics() -> &'static str {
    tr(k!("repair.section.diagnostics"))
}

pub(crate) fn repair_no_conflicts_found() -> &'static str {
    tr(k!("repair.no_conflicts_found"))
}

pub(crate) fn repair_health_folder_kicker() -> &'static str {
    tr(k!("repair.health.folder_kicker"))
}

pub(crate) fn repair_health_clean_partials_btn(count: usize) -> String {
    I18N.plural_format(p_k!("repair.health.clean_partials_btn"), count as u64, &[])
}

pub(crate) fn repair_health_quarantine_btn(count: usize) -> String {
    I18N.plural_format(p_k!("repair.health.quarantine_btn"), count as u64, &[])
}

pub(crate) fn repair_health_quarantine_kicker(count: usize) -> String {
    fmt(k!("repair.health.quarantine_kicker"), &[("count", &count)])
}

pub(crate) fn repair_health_quarantine_confirm_btn() -> &'static str {
    tr(k!("repair.health.quarantine_confirm_btn"))
}

pub(crate) fn repair_health_mount_fixed() -> &'static str {
    tr(k!("repair.health.mount_fixed"))
}

pub(crate) fn repair_health_cleaned_partials(count: usize) -> String {
    I18N.plural_format(p_k!("repair.health.cleaned_partials"), count as u64, &[])
}

pub(crate) fn repair_health_quarantined_count(count: usize) -> String {
    I18N.plural_format(p_k!("repair.health.quarantined_count"), count as u64, &[])
}

pub(crate) fn repair_health_restored_file(name: &str) -> String {
    fmt(k!("repair.health.restored_file"), &[("name", &name)])
}

pub(crate) fn repair_health_deleted_file(name: &str) -> String {
    fmt(k!("repair.health.deleted_file"), &[("name", &name)])
}

pub(crate) fn repair_restore_btn() -> &'static str {
    tr(k!("repair.restore_btn"))
}

pub(crate) fn repair_backups_kicker(count: usize) -> String {
    fmt(k!("repair.backups_kicker"), &[("count", &count)])
}

pub(crate) fn repair_backups_empty() -> &'static str {
    tr(k!("repair.backups_empty"))
}

pub(crate) fn repair_backup_meta(count: usize, size: &str) -> String {
    I18N.plural_format(p_k!("repair.backup_meta"), count as u64, &[("size", &size)])
}

pub(crate) fn repair_confirm_crash_title() -> &'static str {
    tr(k!("repair.confirm.crash_title"))
}

pub(crate) fn repair_confirm_crash_body() -> &'static str {
    tr(k!("repair.confirm.crash_body"))
}

pub(crate) fn repair_confirm_restore_backup_title() -> &'static str {
    tr(k!("repair.confirm.restore_backup_title"))
}

pub(crate) fn repair_confirm_restore_backup_body(name: &str) -> String {
    fmt(k!("repair.confirm.restore_backup_body"), &[("name", &name)])
}

pub(crate) fn repair_confirm_delete_backup_title() -> &'static str {
    tr(k!("repair.confirm.delete_backup_title"))
}

pub(crate) fn repair_confirm_delete_backup_body(name: &str) -> String {
    fmt(k!("repair.confirm.delete_backup_body"), &[("name", &name)])
}

pub(crate) fn repair_confirm_quarantine_title() -> &'static str {
    tr(k!("repair.confirm.quarantine_title"))
}

pub(crate) fn repair_confirm_quarantine_body() -> &'static str {
    tr(k!("repair.confirm.quarantine_body"))
}

pub(crate) fn installed_repair_available_title(count: usize) -> String {
    I18N.plural_format(p_k!("installed.repair_available_title"), count as u64, &[])
}

pub(crate) fn launch_fixable_title(count: usize) -> String {
    I18N.plural_format(p_k!("launch.fixable_title"), count as u64, &[])
}

pub(crate) fn launch_repair_and_launch() -> &'static str {
    tr(k!("launch.repair_and_launch"))
}

pub(crate) fn launch_status_auto_repairing() -> &'static str {
    tr(k!("launch.status.auto_repairing"))
}

pub(crate) fn repair_disabled_hint() -> &'static str {
    tr(k!("repair.disabled_hint"))
}

pub(crate) fn repair_result_scan_failed() -> &'static str {
    tr(k!("repair.result.scan_failed"))
}

pub(crate) fn repair_result_action_failed() -> &'static str {
    tr(k!("repair.result.action_failed"))
}

pub(crate) fn repair_result_built() -> &'static str {
    tr(k!("repair.result.built"))
}

pub(crate) fn repair_result_restored() -> &'static str {
    tr(k!("repair.result.restored"))
}

pub(crate) fn repair_result_removed() -> &'static str {
    tr(k!("repair.result.removed"))
}

pub(crate) fn repair_result_removed_files(count: usize) -> String {
    I18N.plural_format(p_k!("repair.result.removed_files"), count as u64, &[])
}

pub(crate) fn repair_result_applied_summary(mods: usize, files: usize) -> String {
    let first = I18N.plural_format(p_k!("repair.result.repaired_mods_part"), mods as u64, &[]);
    let second = I18N.plural_format(p_k!("repair.result.packed_files_part"), files as u64, &[]);
    fmt(
        k!("repair.result.pair_summary"),
        &[("first", &first), ("second", &second)],
    )
}

pub(crate) fn repair_result_restored_summary(restored: usize, removed: usize) -> String {
    let first = I18N.plural_format(
        p_k!("repair.result.restored_files_part"),
        restored as u64,
        &[],
    );
    let second = I18N.plural_format(
        p_k!("repair.result.removed_files_part"),
        removed as u64,
        &[],
    );
    fmt(
        k!("repair.result.pair_summary"),
        &[("first", &first), ("second", &second)],
    )
}

pub(crate) fn repair_overlay_title() -> &'static str {
    tr(k!("repair.overlay_title"))
}

pub(crate) fn repair_overlay_source() -> &'static str {
    tr(k!("repair.overlay_source"))
}

// ---- Activity ----

pub(crate) fn activity_subtitle() -> &'static str {
    tr(k!("activity.subtitle"))
}

pub(crate) fn activity_clear_history() -> &'static str {
    tr(k!("activity.clear_history"))
}

pub(crate) fn activity_active_transfers(count: usize) -> String {
    fmt(k!("activity.active_transfers"), &[("count", &count)])
}

pub(crate) fn activity_history_header(count: usize) -> String {
    fmt(k!("activity.history_header"), &[("count", &count)])
}

pub(crate) fn activity_empty() -> &'static str {
    tr(k!("activity.empty"))
}

pub(crate) fn activity_superseded() -> &'static str {
    tr(k!("activity.superseded"))
}

pub(crate) fn activity_open_folder() -> &'static str {
    tr(k!("activity.open_folder"))
}

pub(crate) fn activity_transfer_progress(done: &str, total: &str, speed: &str) -> String {
    fmt(
        k!("activity.transfer_progress"),
        &[("done", &done), ("total", &total), ("speed", &speed)],
    )
}

pub(crate) fn activity_downloaded_size(done: &str) -> String {
    fmt(k!("activity.downloaded_size"), &[("done", &done)])
}

pub(crate) fn activity_extracting() -> &'static str {
    tr(k!("activity.extracting"))
}

pub(crate) fn activity_cancelling() -> &'static str {
    tr(k!("activity.cancelling"))
}

pub(crate) fn activity_download_failed() -> &'static str {
    tr(k!("activity.download_failed"))
}

pub(crate) fn activity_version_to(to: &str) -> String {
    fmt(k!("activity.version_to"), &[("to", &to)])
}

pub(crate) fn activity_version_from(from: &str) -> String {
    fmt(k!("activity.version_from"), &[("from", &from)])
}

pub(crate) fn activity_kind_label(kind: ActivityKind) -> &'static str {
    match kind {
        ActivityKind::Installed => tr(k!("activity.kind.installed")),
        ActivityKind::Updated => tr(k!("activity.kind.updated")),
        ActivityKind::Replaced => tr(k!("activity.kind.replaced")),
        ActivityKind::Removed => tr(k!("activity.kind.removed")),
        ActivityKind::Reset => tr(k!("activity.kind.reset")),
        ActivityKind::Restored => tr(k!("activity.kind.restored")),
        ActivityKind::Repaired => tr(k!("activity.kind.repaired")),
        ActivityKind::SettingsApplied => tr(k!("activity.kind.settings")),
        ActivityKind::Failed => tr(k!("activity.kind.failed")),
        ActivityKind::Cancelled => tr(k!("activity.kind.cancelled")),
    }
}

// ---- Launch ----

pub(crate) fn launch_pre_check_kicker() -> &'static str {
    tr(k!("launch.pre_check_kicker"))
}

pub(crate) fn launch_all_passed() -> &'static str {
    tr(k!("launch.all_passed"))
}

pub(crate) fn launch_repair_stale_title() -> &'static str {
    tr(k!("launch.repair_stale_title"))
}

pub(crate) fn launch_repair_stale_body() -> &'static str {
    tr(k!("launch.repair_stale_body"))
}

pub(crate) fn launch_status_cancelled() -> &'static str {
    tr(k!("launch.status.cancelled"))
}

pub(crate) fn launch_status_preparing_vanilla() -> &'static str {
    tr(k!("launch.status.preparing_vanilla"))
}

pub(crate) fn launch_status_launching() -> &'static str {
    tr(k!("launch.status.launching"))
}

pub(crate) fn launch_status_waiting_window() -> &'static str {
    tr(k!("launch.status.waiting_window"))
}

pub(crate) fn launch_status_sent_steam() -> &'static str {
    tr(k!("launch.status.sent_steam"))
}

pub(crate) fn launch_status_running() -> &'static str {
    tr(k!("launch.status.running"))
}

pub(crate) fn launch_status_closed() -> &'static str {
    tr(k!("launch.status.closed"))
}

pub(crate) fn launch_finding_title(kind: FindingKind) -> &'static str {
    match kind {
        FindingKind::UnreadableVpk => tr(k!("launch.finding.unreadable_vpk")),
        FindingKind::TruncatedVpk => tr(k!("launch.finding.truncated_vpk")),
        FindingKind::ZeroByte => tr(k!("launch.finding.zero_byte")),
        FindingKind::PartialDownload => tr(k!("launch.finding.partial_download")),
        FindingKind::DuplicatePak => tr(k!("launch.finding.duplicate_pak")),
        FindingKind::MissingSearchPath => tr(k!("launch.finding.missing_search_path")),
        FindingKind::GameinfoUnwritable => tr(k!("launch.finding.gameinfo_unwritable")),
        FindingKind::GameinfoOutdated => tr(k!("launch.finding.gameinfo_outdated")),
        FindingKind::GameinfoReset => tr(k!("launch.finding.gameinfo_reset")),
        FindingKind::GameinfoEdited => tr(k!("launch.finding.gameinfo_edited")),
    }
}

// ---- Settings / Shell / Updater (extra) ----

pub(crate) fn settings_omarchy_active(name: &str) -> String {
    fmt(k!("settings.omarchy_active"), &[("name", &name)])
}

pub(crate) fn settings_sources_built_in() -> &'static str {
    tr(k!("settings.sources.built_in"))
}

pub(crate) fn settings_sources_gb_subtitle() -> &'static str {
    tr(k!("settings.sources.gb_subtitle"))
}

pub(crate) fn settings_sources_add_kicker() -> &'static str {
    tr(k!("settings.sources.add_kicker"))
}

pub(crate) fn settings_sources_review_kicker() -> &'static str {
    tr(k!("settings.sources.review_kicker"))
}

pub(crate) fn settings_sources_origins(origins: &str) -> String {
    fmt(k!("settings.sources.origins"), &[("origins", &origins)])
}

pub(crate) fn settings_sources_configured_count(count: usize) -> String {
    I18N.plural_format(p_k!("settings.sources.configured_count"), count as u64, &[])
}

pub(crate) fn settings_sources_manage_in_browse() -> &'static str {
    tr(k!("settings.sources.manage_in_browse"))
}

pub(crate) fn settings_sources_err_https() -> &'static str {
    tr(k!("settings.sources.err_https"))
}

pub(crate) fn settings_sources_err_spawn() -> &'static str {
    tr(k!("settings.sources.err_spawn"))
}

pub(crate) fn settings_sources_update_banner(name: &str) -> String {
    fmt(k!("settings.sources.update_banner"), &[("name", &name)])
}

pub(crate) fn settings_sources_review_update_btn() -> &'static str {
    tr(k!("settings.sources.review_update_btn"))
}

pub(crate) fn settings_sources_update_modal_title() -> &'static str {
    tr(k!("settings.sources.update_modal_title"))
}

pub(crate) fn settings_sources_update_modal_body() -> &'static str {
    tr(k!("settings.sources.update_modal_body"))
}

pub(crate) fn settings_sources_update_added_kicker() -> &'static str {
    tr(k!("settings.sources.update_added_kicker"))
}

pub(crate) fn settings_sources_update_previous_kicker() -> &'static str {
    tr(k!("settings.sources.update_previous_kicker"))
}

pub(crate) fn settings_sources_update_approve() -> &'static str {
    tr(k!("settings.sources.update_approve"))
}

pub(crate) fn settings_sources_update_keep() -> &'static str {
    tr(k!("settings.sources.update_keep"))
}

pub(crate) fn settings_game_folder_label() -> &'static str {
    tr(k!("settings.game.folder_label"))
}

pub(crate) fn settings_trackers_override_label() -> &'static str {
    tr(k!("settings.trackers.override_label"))
}

pub(crate) fn settings_updates_downloading_pct(tag: &str, pct: u8) -> String {
    fmt(
        k!("settings.updates.downloading_pct"),
        &[("tag", &tag), ("pct", &pct)],
    )
}

pub(crate) fn settings_updates_staged_ready(tag: &str) -> String {
    fmt(k!("settings.updates.staged_ready"), &[("tag", &tag)])
}

pub(crate) fn settings_updates_download_apply() -> &'static str {
    tr(k!("settings.updates.download_apply"))
}

pub(crate) fn settings_updates_badge_short(tag: &str) -> String {
    fmt(k!("settings.updates.badge_short"), &[("tag", &tag)])
}

pub(crate) fn updater_dev_build() -> &'static str {
    tr(k!("updater.dev_build"))
}

pub(crate) fn updater_signature_invalid(reason: &str) -> String {
    fmt(k!("updater.signature_invalid"), &[("reason", &reason)])
}

pub(crate) fn updater_asset_missing(asset: &str) -> String {
    fmt(k!("updater.asset_missing"), &[("asset", &asset)])
}

pub(crate) fn updater_signature_missing(sig: &str) -> String {
    fmt(k!("updater.signature_missing"), &[("sig", &sig)])
}

pub(crate) fn installed_modal_current_fallback() -> &'static str {
    tr(k!("installed.modal.current_fallback"))
}

pub(crate) fn installed_modal_backup_fallback() -> &'static str {
    tr(k!("installed.modal.backup_fallback"))
}

pub(crate) fn performance_commented() -> &'static str {
    tr(k!("performance.commented"))
}

pub(crate) fn repair_diag_hero_id(
    row: &str,
    mod_id: &str,
    requested: i64,
    assigned: i64,
) -> String {
    fmt(
        k!("repair.diag.hero_id"),
        &[
            ("row", &row),
            ("mod_id", &mod_id),
            ("requested", &requested),
            ("assigned", &assigned),
        ],
    )
}

pub(crate) fn repair_diag_hud(path: &str, status: &str, count: usize) -> String {
    fmt(
        k!("repair.diag.hud"),
        &[("path", &path), ("status", &status), ("count", &count)],
    )
}

pub(crate) fn repair_diag_animation(path: &str, status: &str, count: usize) -> String {
    fmt(
        k!("repair.diag.animation"),
        &[("path", &path), ("status", &status), ("count", &count)],
    )
}

pub(crate) fn repair_diag_baseline(path: &str, status: &str) -> String {
    fmt(
        k!("repair.diag.baseline"),
        &[("path", &path), ("status", &status)],
    )
}

pub(crate) fn updates_toast_whats_new() -> &'static str {
    tr(k!("updates.toast.whats_new"))
}

pub(crate) fn updates_toast_open_updates() -> &'static str {
    tr(k!("updates.toast.open_updates"))
}

pub(crate) fn updates_toast_dismiss() -> &'static str {
    tr(k!("updates.toast.dismiss"))
}

pub(crate) fn updates_toast_nix(ver: &str) -> String {
    fmt(k!("updates.toast.nix"), &[("ver", &ver)])
}

pub(crate) fn updates_toast_flatpak(ver: &str) -> String {
    fmt(k!("updates.toast.flatpak"), &[("ver", &ver)])
}

pub(crate) fn updates_toast_distro(ver: &str) -> String {
    fmt(k!("updates.toast.distro"), &[("ver", &ver)])
}

pub(crate) fn updates_toast_self_update(ver: &str) -> String {
    fmt(k!("updates.toast.self_update"), &[("ver", &ver)])
}

pub(crate) fn updates_toast_standalone(ver: &str) -> String {
    fmt(k!("updates.toast.standalone"), &[("ver", &ver)])
}

pub(crate) fn updates_toast_dev(ver: &str) -> String {
    fmt(k!("updates.toast.dev"), &[("ver", &ver)])
}

pub(crate) fn updater_managed_nix() -> &'static str {
    tr(k!("updater.managed_nix"))
}

pub(crate) fn updater_managed_flatpak() -> &'static str {
    tr(k!("updater.managed_flatpak"))
}

pub(crate) fn updater_managed_distro() -> &'static str {
    tr(k!("updater.managed_distro"))
}

pub(crate) fn installed_conflicts_button(count: usize) -> String {
    fmt(k!("installed.conflicts.button"), &[("count", &count)])
}

pub(crate) fn installed_conflicts_scan() -> &'static str {
    tr(k!("installed.conflicts.scan"))
}

pub(crate) fn installed_conflicts_modal_title() -> &'static str {
    tr(k!("installed.conflicts.modal_title"))
}

pub(crate) fn installed_conflicts_none(count: usize) -> String {
    fmt(k!("installed.conflicts.none"), &[("count", &count)])
}

pub(crate) fn installed_conflicts_summary(winner: &str, loser: &str) -> String {
    fmt(
        k!("installed.conflicts.summary"),
        &[("winner", &winner), ("loser", &loser)],
    )
}

pub(crate) fn installed_conflicts_files(count: usize) -> String {
    I18N.plural_format(p_k!("installed.conflicts.files"), count as u64, &[])
}

pub(crate) fn installed_conflicts_move_above() -> &'static str {
    tr(k!("installed.conflicts.move_above"))
}

pub(crate) fn installed_conflicts_disable_loser() -> &'static str {
    tr(k!("installed.conflicts.disable_loser"))
}

pub(crate) fn installed_conflicts_row_badge(count: usize) -> String {
    I18N.plural_format(p_k!("installed.conflicts.row_badge"), count as u64, &[])
}

pub(crate) fn settings_uri_registered() -> &'static str {
    tr(k!("settings.uri.registered"))
}

pub(crate) fn settings_uri_unregistered() -> &'static str {
    tr(k!("settings.uri.unregistered"))
}

pub(crate) fn settings_uri_register_btn() -> &'static str {
    tr(k!("settings.uri.register_btn"))
}

pub(crate) fn settings_uri_unregister_btn() -> &'static str {
    tr(k!("settings.uri.unregister_btn"))
}

pub(crate) fn settings_close_on_launch() -> &'static str {
    tr(k!("settings.close_on_launch"))
}

pub(crate) fn profiles_import_tab_detect() -> &'static str {
    tr(k!("profiles.import.tab.detect"))
}

pub(crate) fn profiles_import_bundle_extras(profiles: usize, crosshairs: usize) -> String {
    fmt(
        k!("profiles.import.bundle.extras"),
        &[("profiles", &profiles), ("crosshairs", &crosshairs)],
    )
}

pub(crate) fn profiles_import_bundle_apply_crosshair() -> &'static str {
    tr(k!("profiles.import.bundle.apply_crosshair"))
}

pub(crate) fn profiles_detect_rescan() -> &'static str {
    tr(k!("profiles.detect.rescan"))
}

pub(crate) fn profiles_detect_scanning() -> &'static str {
    tr(k!("profiles.detect.scanning"))
}

pub(crate) fn profiles_detect_empty() -> &'static str {
    tr(k!("profiles.detect.empty"))
}

pub(crate) fn profiles_detect_summary(bundles: usize, profiles: usize, vpks: usize) -> String {
    fmt(
        k!("profiles.detect.summary"),
        &[
            ("bundles", &bundles),
            ("profiles", &profiles),
            ("vpks", &vpks),
        ],
    )
}

pub(crate) fn profiles_detect_import_bundle() -> &'static str {
    tr(k!("profiles.detect.import_bundle"))
}

pub(crate) fn profiles_detect_load_profile(name: &str) -> String {
    fmt(k!("profiles.detect.load_profile"), &[("name", &name)])
}

pub(crate) fn complock_builder_confirm_kicker() -> &'static str {
    tr(k!("complock.builder_confirm_kicker"))
}

pub(crate) fn complock_builder_confirm_replace_title(kind: &str) -> String {
    fmt(
        k!("complock.builder_confirm_replace_title"),
        &[("kind", &kind)],
    )
}

pub(crate) fn complock_builder_confirm_install_title(kind: &str) -> String {
    fmt(
        k!("complock.builder_confirm_install_title"),
        &[("kind", &kind)],
    )
}

pub(crate) fn complock_builder_confirm_replace_body(name: &str, pak: &str, size: &str) -> String {
    fmt(
        k!("complock.builder_confirm_replace_body"),
        &[("name", &name), ("pak", &pak), ("size", &size)],
    )
}

pub(crate) fn complock_builder_confirm_install_body(kind: &str, size: &str) -> String {
    fmt(
        k!("complock.builder_confirm_install_body"),
        &[("kind", &kind), ("size", &size)],
    )
}

pub(crate) fn complock_builder_confirm_replace_btn() -> &'static str {
    tr(k!("complock.builder_confirm_replace_btn"))
}

pub(crate) fn complock_builder_confirm_install_btn() -> &'static str {
    tr(k!("complock.builder_confirm_install_btn"))
}

pub(crate) fn complock_builder_kind_hitsound() -> &'static str {
    tr(k!("complock.builder_kind_hitsound"))
}

pub(crate) fn complock_builder_kind_hpbars() -> &'static str {
    tr(k!("complock.builder_kind_hpbars"))
}

pub(crate) fn settings_rpc_enable() -> &'static str {
    tr(k!("settings.rpc.enable"))
}

pub(crate) fn settings_rpc_show_hero() -> &'static str {
    tr(k!("settings.rpc.show_hero"))
}

pub(crate) fn settings_rpc_show_timer() -> &'static str {
    tr(k!("settings.rpc.show_timer"))
}

pub(crate) fn settings_rpc_portrait_style() -> &'static str {
    tr(k!("settings.rpc.portrait_style"))
}

pub(crate) fn settings_rpc_profile_button() -> &'static str {
    tr(k!("settings.rpc.profile_button"))
}

pub(crate) fn settings_rpc_off() -> &'static str {
    tr(k!("settings.rpc.off"))
}

pub(crate) fn settings_rpc_copy() -> &'static str {
    tr(k!("settings.rpc.copy"))
}

pub(crate) fn settings_rpc_copied() -> &'static str {
    tr(k!("settings.rpc.copied"))
}

pub(crate) fn settings_rpc_steam_hint() -> &'static str {
    tr(k!("settings.rpc.steam_hint"))
}

pub(crate) fn settings_rpc_status_idle() -> &'static str {
    tr(k!("settings.rpc.status.idle"))
}

pub(crate) fn settings_rpc_status_waiting_log() -> &'static str {
    tr(k!("settings.rpc.status.waiting_log"))
}

pub(crate) fn settings_rpc_status_connecting(summary: &str) -> String {
    fmt(
        k!("settings.rpc.status.connecting"),
        &[("summary", &summary)],
    )
}

pub(crate) fn settings_rpc_status_connected(summary: &str) -> String {
    fmt(
        k!("settings.rpc.status.connected"),
        &[("summary", &summary)],
    )
}

// ---- Profiles (extra) ----

pub(crate) fn profiles_search_placeholder() -> &'static str {
    tr(k!("profiles.search_placeholder"))
}

pub(crate) fn profiles_total_summary(count: usize, size: &str) -> String {
    I18N.plural_format(
        p_k!("profiles.total_summary"),
        count as u64,
        &[("size", &size)],
    )
}

pub(crate) fn profiles_empty_filtered() -> &'static str {
    tr(k!("profiles.empty_filtered"))
}

pub(crate) fn profiles_manage_mods() -> &'static str {
    tr(k!("profiles.manage_mods"))
}

pub(crate) fn profiles_diff_matches_active() -> &'static str {
    tr(k!("profiles.diff.matches_active"))
}

pub(crate) fn profiles_diff_summary(added: usize, removed: usize, toggled: usize) -> String {
    if toggled > 0 {
        fmt(
            k!("profiles.diff.summary_toggled"),
            &[
                ("added", &added),
                ("removed", &removed),
                ("toggled", &toggled),
            ],
        )
    } else {
        fmt(
            k!("profiles.diff.summary"),
            &[("added", &added), ("removed", &removed)],
        )
    }
}

pub(crate) fn profiles_drawer_tab_mods(count: usize) -> String {
    fmt(k!("profiles.drawer.tab_mods"), &[("count", &count)])
}

pub(crate) fn profiles_drawer_tab_diff(count: usize) -> String {
    fmt(k!("profiles.drawer.tab_diff"), &[("count", &count)])
}

pub(crate) fn profiles_diff_empty() -> &'static str {
    tr(k!("profiles.diff.empty"))
}

pub(crate) fn profiles_diff_added_badge() -> &'static str {
    tr(k!("profiles.diff.added_badge"))
}

pub(crate) fn profiles_diff_removed_badge() -> &'static str {
    tr(k!("profiles.diff.removed_badge"))
}

pub(crate) fn profiles_diff_toggled_enabled() -> &'static str {
    tr(k!("profiles.diff.toggled_enabled"))
}

pub(crate) fn profiles_diff_toggled_disabled() -> &'static str {
    tr(k!("profiles.diff.toggled_disabled"))
}

pub(crate) fn profiles_create_mode_empty() -> &'static str {
    tr(k!("profiles.create.mode_empty"))
}

pub(crate) fn profiles_create_mode_clone() -> &'static str {
    tr(k!("profiles.create.mode_clone"))
}

pub(crate) fn profiles_create_clone_source() -> &'static str {
    tr(k!("profiles.create.clone_source"))
}

pub(crate) fn profiles_create_switch_after() -> &'static str {
    tr(k!("profiles.create.switch_after"))
}

pub(crate) fn profiles_delete_modal_title() -> &'static str {
    tr(k!("profiles.delete.modal_title"))
}

pub(crate) fn profiles_delete_modal_meta(mods: usize, size: &str) -> String {
    fmt(
        k!("profiles.delete.modal_meta"),
        &[("mods", &mods), ("size", &size)],
    )
}

pub(crate) fn profiles_share_selected_count(selected: usize, total: usize) -> String {
    fmt(
        k!("profiles.share.selected_count"),
        &[("selected", &selected), ("total", &total)],
    )
}

// ---- Repair (extra) ----

pub(crate) fn repair_bulk_selected(count: usize) -> String {
    I18N.plural_format(p_k!("repair.bulk.selected"), count as u64, &[])
}

pub(crate) fn repair_bulk_select_all() -> &'static str {
    tr(k!("repair.bulk.select_all"))
}

pub(crate) fn repair_bulk_clear() -> &'static str {
    tr(k!("repair.bulk.clear"))
}

pub(crate) fn repair_bulk_repair_selected(count: usize) -> String {
    I18N.plural_format(p_k!("repair.bulk.repair_selected"), count as u64, &[])
}

pub(crate) fn repair_bulk_disable_selected() -> &'static str {
    tr(k!("repair.bulk.disable_selected"))
}

pub(crate) fn repair_bulk_original_selected() -> &'static str {
    tr(k!("repair.bulk.original_selected"))
}

pub(crate) fn repair_bulk_disable_broken(count: usize) -> String {
    I18N.plural_format(p_k!("repair.bulk.disable_broken"), count as u64, &[])
}

pub(crate) fn repair_bulk_disabled_done(count: usize) -> String {
    I18N.plural_format(p_k!("repair.bulk.disabled_done"), count as u64, &[])
}

pub(crate) fn repair_row_expand_details() -> &'static str {
    tr(k!("repair.row.expand_details"))
}

pub(crate) fn repair_row_hide_details() -> &'static str {
    tr(k!("repair.row.hide_details"))
}

pub(crate) fn repair_row_healthy_hint() -> &'static str {
    tr(k!("repair.row.healthy_hint"))
}

pub(crate) fn repair_conflicts_search_placeholder() -> &'static str {
    tr(k!("repair.conflicts.search_placeholder"))
}

pub(crate) fn repair_conflicts_filter_all(count: usize) -> String {
    fmt(k!("repair.conflicts.filter_all"), &[("count", &count)])
}

pub(crate) fn repair_conflicts_filter_loc(count: usize) -> String {
    fmt(k!("repair.conflicts.filter_loc"), &[("count", &count)])
}

pub(crate) fn repair_conflicts_filter_data(count: usize) -> String {
    fmt(k!("repair.conflicts.filter_data"), &[("count", &count)])
}

pub(crate) fn repair_conflicts_filter_overlaps(count: usize) -> String {
    fmt(k!("repair.conflicts.filter_overlaps"), &[("count", &count)])
}

pub(crate) fn repair_conflicts_filter_diag(count: usize) -> String {
    fmt(k!("repair.conflicts.filter_diag"), &[("count", &count)])
}

pub(crate) fn repair_conflicts_pending_count(count: usize) -> String {
    I18N.plural_format(p_k!("repair.conflicts.pending_count"), count as u64, &[])
}

pub(crate) fn repair_conflicts_disable_shadowed(name: &str) -> String {
    fmt(k!("repair.conflicts.disable_shadowed"), &[("name", &name)])
}

pub(crate) fn repair_health_fixed_all_banner(count: usize) -> String {
    fmt(k!("repair.health.fixed_all_banner"), &[("count", &count)])
}

pub(crate) fn repair_backup_show_files(count: usize) -> String {
    I18N.plural_format(p_k!("repair.backup.show_files"), count as u64, &[])
}

pub(crate) fn complock_build_version(ver: &str) -> String {
    fmt(k!("complock.build_version"), &[("ver", &ver)])
}

pub(crate) fn profiles_gameinfo_badge(preset: &str) -> String {
    fmt(k!("profiles.gameinfo_badge"), &[("preset", &preset)])
}

tr_fns! {
    repair_conflicts_vanilla_label => "repair.conflicts.vanilla_label",
    repair_conflicts_manage_order => "repair.conflicts.manage_order",
    repair_conflicts_empty_filtered => "repair.conflicts.empty_filtered",
    repair_health_fix_all_btn => "repair.health.fix_all_btn",
    repair_backup_hide_files => "repair.backup.hide_files",
    back_to_installed => "detail.back_to_installed",
    detail_fps_avg => "detail.fps_avg",
    detail_fps_low => "detail.fps_low",
    complock_open_studio => "complock.open_studio",
    profiles_gameinfo_custom => "profiles.gameinfo_custom",
    profiles_gameinfo_differs => "profiles.gameinfo_differs",
    launch_options => "launch.options",
    config_subtitle => "config.subtitle",
    config_tab_gameinfo => "config.tab.gameinfo",
    config_tab_autoexec => "config.tab.autoexec",
    config_tab_launch_options => "config.tab.launch_options",
    config_tab_group => "config.tab.group",
    config_refresh => "config.refresh",
    autoexec_status_active => "autoexec.status.active",
    autoexec_status_missing => "autoexec.status.missing",
    autoexec_game_path_missing => "autoexec.status.game_path_missing",
    autoexec_saved => "autoexec.status.saved",
    autoexec_unsaved => "autoexec.status.unsaved",
    autoexec_presets_title => "autoexec.presets.title",
    autoexec_presets_subtitle => "autoexec.presets.subtitle",
    autoexec_search_placeholder => "autoexec.presets.search_placeholder",
    autoexec_no_results => "autoexec.presets.no_results",
    autoexec_no_results_hint => "autoexec.presets.no_results_hint",
    autoexec_clear => "autoexec.commands.clear",
    autoexec_copy => "autoexec.commands.copy",
    autoexec_copied => "autoexec.commands.copied",
    autoexec_save => "autoexec.commands.save",
    autoexec_add => "autoexec.commands.add",
    autoexec_custom_placeholder => "autoexec.commands.custom_placeholder",
    autoexec_empty_title => "autoexec.commands.empty_title",
    autoexec_empty_desc => "autoexec.commands.empty_desc",
    autoexec_manual_title => "autoexec.commands.manual_title",
    autoexec_manual_desc => "autoexec.commands.manual_desc",
    autoexec_clear_title => "autoexec.confirm.clear_title",
    launch_options_title => "launch_options.title",
    launch_options_subtitle => "launch_options.subtitle",
    launch_options_placeholder => "launch_options.placeholder",
    launch_options_add_exec => "launch_options.add_exec_autoexec",
    launch_options_saved => "launch_options.saved",
    launch_options_written => "launch_options.written_to_steam",
    launch_options_steam_missing => "launch_options.steam_missing",
    launch_options_in_steam => "launch_options.in_steam_now",
    launch_options_empty_value => "launch_options.empty_value",
    launch_options_in_sync => "launch_options.in_sync",
    launch_options_will_overwrite => "launch_options.will_overwrite",
    launch_options_write_now => "launch_options.write_now",
    launch_options_writing => "launch_options.writing",
    launch_options_steam_running => "launch_options.steam_running",
}

pub(crate) fn autoexec_presets_count(shown: usize, total: usize) -> String {
    fmt(
        k!("autoexec.presets.count"),
        &[("shown", &shown), ("total", &total)],
    )
}

pub(crate) fn autoexec_commands_title(count: usize) -> String {
    fmt(k!("autoexec.commands.title"), &[("count", &count)])
}

pub(crate) fn autoexec_confirm_clear_body(count: usize) -> String {
    fmt(k!("autoexec.confirm.clear_body"), &[("count", &count)])
}

pub(crate) fn autoexec_save_error(err: &str) -> String {
    fmt(k!("autoexec.status.save_failed"), &[("err", &err)])
}

pub(crate) fn launch_options_account(id: u32) -> String {
    fmt(k!("launch_options.account"), &[("id", &id)])
}

pub(crate) fn autoexec_category_name(cat: PresetCategoryId) -> &'static str {
    match cat {
        PresetCategoryId::Performance => tr(k!("autoexec.cat.performance")),
        PresetCategoryId::Network => tr(k!("autoexec.cat.network")),
        PresetCategoryId::Hud => tr(k!("autoexec.cat.hud")),
        PresetCategoryId::Minimap => tr(k!("autoexec.cat.minimap")),
        PresetCategoryId::Matchmaking => tr(k!("autoexec.cat.matchmaking")),
        PresetCategoryId::Mouse => tr(k!("autoexec.cat.mouse")),
    }
}

pub(crate) fn autoexec_preset_name(id: &str) -> &'static str {
    match id {
        "uncapFps" => tr(k!("autoexec.preset.uncapFps.name")),
        "capFps144" => tr(k!("autoexec.preset.capFps144.name")),
        "capFps240" => tr(k!("autoexec.preset.capFps240.name")),
        "lowLatencyNvidia" => tr(k!("autoexec.preset.lowLatencyNvidia.name")),
        "engineLowLatency" => tr(k!("autoexec.preset.engineLowLatency.name")),
        "maxNetworkRate" => tr(k!("autoexec.preset.maxNetworkRate.name")),
        "newHealthBars" => tr(k!("autoexec.preset.newHealthBars.name")),
        "hideHud" => tr(k!("autoexec.preset.hideHud.name")),
        "showHud" => tr(k!("autoexec.preset.showHud.name")),
        "disablePostMatchSurvey" => tr(k!("autoexec.preset.disablePostMatchSurvey.name")),
        "offscreenDamageIndicator" => tr(k!("autoexec.preset.offscreenDamageIndicator.name")),
        "fasterMinimap" => tr(k!("autoexec.preset.fasterMinimap.name")),
        "largerClickRadius" => tr(k!("autoexec.preset.largerClickRadius.name")),
        "largerPlayerIcons" => tr(k!("autoexec.preset.largerPlayerIcons.name")),
        "largerLocalPlayerIcon" => tr(k!("autoexec.preset.largerLocalPlayerIcon.name")),
        "thickerZiplines" => tr(k!("autoexec.preset.thickerZiplines.name")),
        "soloQueueOnly" => tr(k!("autoexec.preset.soloQueueOnly.name")),
        "naRegion" => tr(k!("autoexec.preset.naRegion.name")),
        "euRegion" => tr(k!("autoexec.preset.euRegion.name")),
        "asiaRegion" => tr(k!("autoexec.preset.asiaRegion.name")),
        "autoRegion" => tr(k!("autoexec.preset.autoRegion.name")),
        "adsSensitivity" => tr(k!("autoexec.preset.adsSensitivity.name")),
        _ => "",
    }
}

pub(crate) fn autoexec_preset_desc(id: &str) -> &'static str {
    match id {
        "uncapFps" => tr(k!("autoexec.preset.uncapFps.desc")),
        "capFps144" => tr(k!("autoexec.preset.capFps144.desc")),
        "capFps240" => tr(k!("autoexec.preset.capFps240.desc")),
        "lowLatencyNvidia" => tr(k!("autoexec.preset.lowLatencyNvidia.desc")),
        "engineLowLatency" => tr(k!("autoexec.preset.engineLowLatency.desc")),
        "maxNetworkRate" => tr(k!("autoexec.preset.maxNetworkRate.desc")),
        "newHealthBars" => tr(k!("autoexec.preset.newHealthBars.desc")),
        "hideHud" => tr(k!("autoexec.preset.hideHud.desc")),
        "showHud" => tr(k!("autoexec.preset.showHud.desc")),
        "disablePostMatchSurvey" => tr(k!("autoexec.preset.disablePostMatchSurvey.desc")),
        "offscreenDamageIndicator" => tr(k!("autoexec.preset.offscreenDamageIndicator.desc")),
        "fasterMinimap" => tr(k!("autoexec.preset.fasterMinimap.desc")),
        "largerClickRadius" => tr(k!("autoexec.preset.largerClickRadius.desc")),
        "largerPlayerIcons" => tr(k!("autoexec.preset.largerPlayerIcons.desc")),
        "largerLocalPlayerIcon" => tr(k!("autoexec.preset.largerLocalPlayerIcon.desc")),
        "thickerZiplines" => tr(k!("autoexec.preset.thickerZiplines.desc")),
        "soloQueueOnly" => tr(k!("autoexec.preset.soloQueueOnly.desc")),
        "naRegion" => tr(k!("autoexec.preset.naRegion.desc")),
        "euRegion" => tr(k!("autoexec.preset.euRegion.desc")),
        "asiaRegion" => tr(k!("autoexec.preset.asiaRegion.desc")),
        "autoRegion" => tr(k!("autoexec.preset.autoRegion.desc")),
        "adsSensitivity" => tr(k!("autoexec.preset.adsSensitivity.desc")),
        _ => "",
    }
}
