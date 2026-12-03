//! Build-time `rune-i18n` message catalogs covering 8 locales and OS language detection.

use core::fmt::Display;

use rune_i18n::{I18n, Key, LocaleInfo, PluralKey, system_languages};
use shiv_api::SortKey;
use shiv_core::settings::NavLayout;

use crate::theme::{ColorMode, ThemeId};

#[allow(clippy::all, clippy::pedantic)]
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

#[cfg(test)]
pub(crate) fn active_id() -> &'static str {
    I18N.info().id()
}

fn tr(key: Key) -> &'static str {
    I18N.text(key)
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
    }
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

pub(crate) fn all_categories() -> &'static str {
    tr(k!("browse.cat.all"))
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

pub(crate) fn settings_title() -> &'static str {
    tr(k!("settings.title"))
}

pub(crate) fn settings_subtitle() -> &'static str {
    tr(k!("settings.subtitle"))
}

pub(crate) fn section_mode() -> &'static str {
    tr(k!("settings.section.mode"))
}

pub(crate) fn section_theme() -> &'static str {
    tr(k!("settings.section.theme"))
}

pub(crate) fn section_language() -> &'static str {
    tr(k!("settings.section.language"))
}

pub(crate) fn lang_auto_label() -> &'static str {
    tr(k!("settings.lang.auto"))
}

pub(crate) fn section_nav() -> &'static str {
    tr(k!("settings.section.nav"))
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

pub(crate) fn section_visibility() -> &'static str {
    tr(k!("settings.section.visibility"))
}

pub(crate) fn visibility_hint() -> &'static str {
    tr(k!("settings.visibility.hint"))
}

pub(crate) fn visibility_complock() -> &'static str {
    tr(k!("settings.visibility.complock"))
}

pub(crate) fn section_updates() -> &'static str {
    tr(k!("settings.section.updates"))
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

pub(crate) fn updates_up_to_date(ver: &str) -> String {
    fmt(k!("settings.updates.up_to_date"), &[("ver", &ver)])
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

pub(crate) fn section_game() -> &'static str {
    tr(k!("settings.section.game"))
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

pub(crate) fn game_apply() -> &'static str {
    tr(k!("settings.game.apply"))
}

pub(crate) fn game_reset() -> &'static str {
    tr(k!("settings.game.reset"))
}

pub(crate) fn section_trackers() -> &'static str {
    tr(k!("settings.section.trackers"))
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

pub(crate) fn section_runtime() -> &'static str {
    tr(k!("settings.section.runtime"))
}

pub(crate) fn runtime_summary(browse_px: usize, preview_px: usize) -> String {
    let browse = I18N.integer(i64::try_from(browse_px).unwrap_or(0));
    let previews = I18N.integer(i64::try_from(preview_px).unwrap_or(0));
    fmt(
        k!("settings.runtime_summary"),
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

pub(crate) fn performance_title() -> &'static str {
    tr(k!("performance.title"))
}

pub(crate) fn repair_title() -> &'static str {
    tr(k!("repair.title"))
}

pub(crate) fn profiles_title() -> &'static str {
    tr(k!("profiles.title"))
}

pub(crate) fn activity_title() -> &'static str {
    tr(k!("activity.title"))
}
