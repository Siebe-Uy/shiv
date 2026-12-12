//! Application shell chrome: collapsible Sidebar, `TopBar` layout, navigation, overlays, and screen router.

use std::sync::Arc;

use rune::tok::{TextStyle, radius, type_};
use rune::{Color, Cursor, Cx, El, ScrollSpec, Spring, col, el, icon, row, spacer, text};
use rune_kit::{ControlSize, IconButton, IconButtonVariant, Kit, shell};
use shiv_app::runtime::{open_system_link, spawn_open_link};
use shiv_core::settings::{AppSettings, NavLayout};
use shiv_core::steam_user::TrackerSite;

use crate::browse::{self};
use crate::i18n;
use crate::icons;
use crate::installed;
use crate::settings;
use crate::theme::{Palette, SystemThemeCtx, resolve_cached};
use crate::updater::{self, ToastHooks, UpdateStatus, UpdaterState};
use crate::{
    Screen, State, activity, activity_hooks, browse_hooks, complock, complock_hooks, config,
    config_hooks, conflict, conflict_hooks, crosshair, crosshair_hooks, installed_hooks, launch,
    launch_hooks, perf_hooks, profiles, profiles_hooks, repair, repair_hooks,
};

const BRAND_TITLE: TextStyle = TextStyle::new(19.0, 800.0).tracking(1.6);
const KICKER: TextStyle = TextStyle::new(9.5, 700.0).mono().tracking(0.8);
const BADGE_FONT: TextStyle = TextStyle::new(10.0, 700.0).mono();

fn resolved_tracker_links(s: &State) -> Vec<(TrackerSite, String)> {
    let detected = s.settings_ui.steam_accounts.first().map(|a| a.account_id);
    let Some(account_id) = s.app_settings.resolved_account_id(detected) else {
        return Vec::new();
    };
    s.app_settings
        .visible_trackers()
        .into_iter()
        .filter_map(|site| site.profile_url(account_id).map(|url| (site, url)))
        .collect()
}

fn active_screen_content(
    s: &State,
    p: &Palette,
    kit: &Kit,
    sys_theme: SystemThemeCtx<'_>,
    stage_width: f32,
    window_size: (f32, f32),
    overlay_layer: &mut Vec<El>,
) -> El {
    match s.screen {
        Screen::Browse => browse::view(
            &s.browse,
            s.launch.is_running(),
            stage_width,
            window_size,
            p,
            kit,
            browse_hooks(),
            overlay_layer,
        ),
        Screen::Installed => installed::view(
            &s.installed,
            s.browse.view_mode,
            s.launch.is_running(),
            stage_width,
            p,
            kit,
            installed_hooks(),
        ),
        Screen::Crosshair => crosshair::view(
            &s.crosshair,
            s.launch.is_running(),
            stage_width,
            p,
            kit,
            crosshair_hooks(),
        ),
        Screen::CompLock => complock::view(
            &s.complock,
            &s.perf,
            s.launch.is_running(),
            stage_width,
            p,
            kit,
            complock_hooks(),
            perf_hooks(),
        ),
        Screen::Performance => config::view(
            &s.config,
            &s.perf,
            s.launch.is_running(),
            stage_width,
            p,
            kit,
            config_hooks(),
            perf_hooks(),
        ),
        Screen::Repair => repair::view(
            &s.repair,
            s.app_settings.auto_fix_mods,
            s.launch.is_running(),
            p,
            kit,
            repair_hooks(),
        ),
        Screen::Profiles => {
            profiles::view(&s.profiles, s.launch.is_running(), p, kit, profiles_hooks())
        }
        Screen::Activity => activity::view(&s.activity, p, kit, activity_hooks()),
        Screen::Settings => settings::view(
            &settings::ViewCtx {
                p,
                kit,
                prefs: s.prefs,
                app: &s.app_settings,
                ui: &s.settings_ui,
                updater: &s.updater,
                sys_theme,
                stage_width,
                window_size,
                registries_count: s.settings_ui.saved_sources.len(),
                cache_counts: (s.browse.thumb_pixels.len(), s.complock.preview_pixels.len()),
            },
            &settings_hooks(),
            overlay_layer,
        ),
    }
}

const fn settings_hooks() -> settings::Hooks<State> {
    settings::Hooks {
        select_section: State::select_settings_section,
        search_edit: |st| &mut st.settings_ui.search,
        clear_search: |st| st.settings_ui.search = rune::TextEdit::new(""),
        toggle_popover: State::toggle_settings_popover,
        close_popover: State::close_settings_popover,
        mode: State::set_mode,
        font: State::set_font,
        toggle_theme_picker: State::toggle_theme_picker,
        theme_query_edit: State::theme_picker_query_edit,
        theme_query_changed: State::theme_picker_query_changed,
        theme_clear_query: State::theme_picker_clear_query,
        theme_hover: State::theme_picker_hover,
        theme_commit: State::theme_picker_commit,
        close_theme_picker: State::close_theme_picker,
        lang: State::set_lang,
        startup_screen: State::set_startup_screen,
        show_nsfw_default: State::set_show_nsfw_default,
        nav_layout: State::set_nav_layout,
        toggle_compact: State::toggle_sidebar_collapsed,
        toggle_section: State::toggle_section,
        auto_updates: State::set_auto_updates,
        check_updates: State::check_updates_manual,
        apply_update: State::apply_update,
        cancel_update: State::cancel_update,
        restart_update: State::restart_update,
        toggle_changelog_expanded: |st| {
            st.settings_ui.changelog_expanded = !st.settings_ui.changelog_expanded;
        },
        dismiss_whats_new: |st| {
            st.settings_ui.updated_from_version = None;
        },
        game_path_edit: |st| &mut st.settings_ui.game_path_input,
        browse_game_path: State::browse_game_path,
        apply_game_path: State::apply_game_path,
        reset_game_path: State::reset_game_path,
        rescan_steam: State::rescan_steam,
        steam_id_edit: |st| &mut st.settings_ui.steam_id_input,
        apply_steam_id: State::apply_steam_id,
        clear_steam_id: State::clear_steam_id,
        pick_steam_account: State::pick_steam_account,
        toggle_tracker_site: State::toggle_tracker_site,
        open_registries_in_browse: State::open_registries_in_browse,
        auto_fix_mods: State::set_auto_fix_mods,
        close_on_launch: State::set_close_on_launch,
        toggle_uri_handler: State::toggle_uri_handler,
        rpc_enabled: State::set_rpc_enabled,
        rpc_show_hero_image: State::set_rpc_show_hero_image,
        rpc_show_match_timer: State::set_rpc_show_match_timer,
        rpc_portrait_style: State::set_rpc_portrait_style,
        rpc_profile_site: State::set_rpc_profile_site,
        copy_rpc_steam_cmd: State::copy_rpc_steam_cmd,
    }
}

const fn sources_hooks() -> settings::SourcesHooks<State> {
    settings::SourcesHooks {
        gamebanana_enabled: State::set_gamebanana_enabled,
        add_source_edit: |st| &mut st.settings_ui.add_source_input,
        add_source: State::review_custom_source,
        confirm_add_source: State::confirm_custom_source,
        cancel_add_source: State::cancel_custom_source,
        toggle_source: State::toggle_custom_source,
        remove_source: State::remove_custom_source,
        review_source_update: State::open_source_update_review,
        approve_source_update: State::approve_active_source_update,
        keep_current_source_origins: State::keep_current_source_origins,
    }
}

fn active_overlay(
    s: &State,
    win_size: (f32, f32),
    sidebar_collapsed: bool,
    p: &Palette,
    kit: &Kit,
) -> Option<El> {
    if let Some(modal) = &s.pending_builder_upload {
        return Some(complock::builder_confirm_dialog(
            modal,
            s.launch.is_running(),
            p,
            kit,
            State::confirm_builder_upload,
            State::cancel_builder_upload,
        ));
    }
    if let Some(dlg) = settings::source_update_modal(&s.settings_ui, p, kit, sources_hooks()) {
        return Some(dlg);
    }
    if let Some(ov) = installed::overlay_view(
        &s.installed,
        s.launch.is_running(),
        p,
        kit,
        installed_hooks(),
    ) {
        return Some(ov);
    }
    if let Some(modal) =
        profiles::modal_view(&s.profiles, s.launch.is_running(), p, kit, profiles_hooks())
    {
        return Some(modal);
    }
    if s.profiles.show_quick_switcher()
        && (s.app_settings.nav_layout == NavLayout::TopBar || sidebar_collapsed)
    {
        let anchor_key = if s.app_settings.nav_layout == NavLayout::TopBar {
            "topbar-profile-switcher"
        } else {
            "sidebar-profile-switcher-mini"
        };
        if let Some(picker) = profiles::picker_overlay(
            &s.profiles,
            s.launch.is_running(),
            anchor_key,
            win_size,
            p,
            kit,
            profiles_hooks(),
        ) {
            return Some(picker);
        }
    }
    let launch_anchor = if s.app_settings.nav_layout == NavLayout::TopBar {
        "top-launch-btn"
    } else {
        "launch-btn"
    };
    if let Some(launch_menu) =
        launch::menu_overlay(&s.launch, launch_anchor, win_size, p, launch_hooks())
    {
        return Some(launch_menu);
    }
    if let Some(modal) = conflict::modal_view(&s.conflict, p, kit, conflict_hooks()) {
        return Some(modal);
    }
    if let Some(dlg) = launch::dialog_view(&s.launch, p, kit, launch_hooks()) {
        return Some(dlg);
    }
    if let Some(dlg) = repair::dialog_view(&s.repair, p, kit, repair_hooks()) {
        return Some(dlg);
    }
    if let Some(dlg) = config::dialog_view(&s.config, p, kit, config_hooks()) {
        return Some(dlg);
    }
    if let Some(dlg) = browse::registries_modal(
        &s.browse,
        &s.settings_ui,
        p,
        kit,
        |st| &mut st.browse,
        sources_hooks(),
    ) {
        return Some(dlg);
    }
    browse::download_picker_modal(&s.browse, p, kit, browse_hooks())
}

fn nav_presentation(
    s: &State,
    win_size: (f32, f32),
    items: &[NavSpec],
    trackers_len: usize,
) -> NavPresentation {
    let (win_w, win_h) = win_size;
    match s.app_settings.nav_layout {
        NavLayout::Sidebar => {
            let auto_collapsed = !s.prefs.sidebar_collapsed && win_w < SIDEBAR_AUTO_COLLAPSE_W;
            NavPresentation {
                icon_only: s.prefs.sidebar_collapsed || auto_collapsed,
                auto_collapsed,
                topbar_density: TopBarDensity::Full,
                win_h,
            }
        }
        NavLayout::TopBar => {
            if s.prefs.sidebar_collapsed {
                return NavPresentation {
                    icon_only: true,
                    auto_collapsed: false,
                    topbar_density: TopBarDensity::IconOnly,
                    win_h,
                };
            }
            let show_profile_switcher = shiv_core::profiles::supported()
                && !s.app_settings.hidden.profiles
                && s.profiles.show_quick_switcher();
            let profile_name =
                show_profile_switcher.then(|| s.profiles.active_name().unwrap_or("-"));
            let has_problems = s.launch.problem_count() > 0;
            let waiting = s.launch.is_waiting();
            let full_needed =
                topbar_full_width_needed(items, profile_name, trackers_len, has_problems, waiting);
            if win_w >= full_needed {
                return NavPresentation {
                    icon_only: false,
                    auto_collapsed: false,
                    topbar_density: TopBarDensity::Full,
                    win_h,
                };
            }
            let compact_chrome_needed = topbar_compact_chrome_width_needed(
                items,
                show_profile_switcher,
                trackers_len,
                has_problems,
                waiting,
            );
            if win_w >= compact_chrome_needed {
                NavPresentation {
                    icon_only: false,
                    auto_collapsed: false,
                    topbar_density: TopBarDensity::CompactChrome,
                    win_h,
                }
            } else {
                NavPresentation {
                    icon_only: true,
                    auto_collapsed: true,
                    topbar_density: TopBarDensity::IconOnly,
                    win_h,
                }
            }
        }
    }
}

fn app_shell(
    s: &State,
    p: &Palette,
    kit: &Kit,
    items: Vec<NavSpec>,
    trackers: Vec<(TrackerSite, String)>,
    nav_pres: NavPresentation,
    content: El,
) -> El {
    let stage = el()
        .key("main-stage")
        .grow(1.0)
        .shrink()
        .min_h(0.0)
        .child(content);
    if s.app_settings.nav_layout == NavLayout::TopBar {
        col()
            .key("app-shell")
            .w_full()
            .h_full()
            .fill(p.bg)
            .child(top_bar(s, p, kit, items, trackers, nav_pres))
            .child(stage.w_full())
    } else {
        row()
            .key("app-shell")
            .w_full()
            .h_full()
            .fill(p.bg)
            .child(sidebar(s, p, kit, items, trackers, nav_pres))
            .child(stage.h_full())
    }
}

pub(crate) fn view(s: &State, cx: &mut Cx<State>) -> El {
    let sys_theme = SystemThemeCtx {
        system_dark: cx.system_dark(),
        os_accent: cx.accent(),
        omarchy: s.omarchy_theme.as_ref(),
    };
    let effective_theme = s
        .settings_ui
        .theme_picker
        .preview_theme()
        .unwrap_or(s.prefs.theme);
    let (p, kit) = resolve_cached(&s.theme_cache, effective_theme, s.prefs.mode, &sys_theme);

    let (win_w, win_h) = cx.window_size();
    let items = visible_nav_items(
        &s.app_settings,
        s.repair.fixable_count(),
        s.activity.active_count(),
    );
    let trackers = resolved_tracker_links(s);
    let nav_pres = nav_presentation(s, (win_w, win_h), &items, trackers.len());
    let sidebar_w = if s.app_settings.nav_layout == NavLayout::TopBar {
        0.0
    } else if nav_pres.icon_only {
        SIDEBAR_COLLAPSED_W
    } else {
        SIDEBAR_EXPANDED_W
    };
    let stage_width = (win_w - sidebar_w).max(320.0);

    let mut overlay_layer = Vec::new();
    let content = active_screen_content(
        s,
        &p,
        &kit,
        sys_theme,
        stage_width,
        (win_w, win_h),
        &mut overlay_layer,
    );
    let shell_el = app_shell(s, &p, &kit, items, trackers, nav_pres, content);

    let mut root = el()
        .key("window-root")
        .w_full()
        .h_full()
        .accepts_files(|_| true)
        .on_drop_files(|st: &mut State, files, _| {
            st.set_screen(Screen::Installed);
            installed::enqueue_dropped_files(st, files, installed_hooks());
        })
        .child(shell_el);

    let toast_top = if s.app_settings.nav_layout == NavLayout::TopBar {
        62.0
    } else {
        14.0
    };
    if let Some(toast) = updater::toast_card(
        &s.updater,
        s.app_settings.dismissed_update_tag.as_deref(),
        toast_top,
        &p,
        ToastHooks {
            open_updates: State::open_updates_settings,
            dismiss: State::dismiss_update_toast,
        },
    ) {
        root = root.child(toast);
    }

    for layer_el in overlay_layer {
        root = root.child(layer_el);
    }

    if let Some(overlay) = active_overlay(s, (win_w, win_h), nav_pres.icon_only, &p, &kit) {
        root = root.child(overlay);
    }
    root
}

const SIDEBAR_EXPANDED_W: f32 = 224.0;
const SIDEBAR_COLLAPSED_W: f32 = 64.0;
const SIDEBAR_AUTO_COLLAPSE_W: f32 = 1000.0;
const NAV_ROW_H: f32 = 34.0;
const NAV_PITCH: f32 = 37.0;

const TOPBAR_PAD_X: f32 = if cfg!(target_os = "macos") {
    92.0
} else {
    24.0
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum TopBarDensity {
    Full,
    CompactChrome,
    IconOnly,
}

#[derive(Clone, Copy)]
struct NavPresentation {
    icon_only: bool,
    auto_collapsed: bool,
    topbar_density: TopBarDensity,
    win_h: f32,
}

fn est_label_width(label: &str) -> f32 {
    label.chars().fold(0.0_f32, |w, ch| {
        w + match ch {
            'i' | 'l' | 'I' | 'j' | 't' | 'f' | 'r' | '1' | '.' | ',' | ' ' => 4.2,
            'm' | 'w' | 'M' | 'W' => 9.2,
            _ if ch.is_ascii_uppercase() => 7.5,
            _ if ch.is_ascii() => 6.5,
            _ if ch >= '\u{2E80}' => 12.0,
            _ => 7.0,
        }
    })
}

#[allow(
    clippy::cast_precision_loss,
    reason = "tracker count fit exact precision in f32"
)]
fn topbar_full_width_needed(
    items: &[NavSpec],
    profile_name: Option<&str>,
    tracker_count: usize,
    has_launch_problems: bool,
    launch_waiting: bool,
) -> f32 {
    let tabs_w: f32 = items.iter().fold(0.0, |acc, spec| {
        let badge_w = if spec.badge > 0 { 24.0 } else { 0.0 };
        acc + 37.0 + est_label_width(spec.label) + badge_w + 3.0
    });
    let profile_w = profile_name.map_or(0.0, |name| 59.0 + est_label_width(name).min(140.0));
    let trackers_w = (tracker_count as f32) * 37.0;
    let launch_w = 132.0
        + if has_launch_problems { 116.0 } else { 0.0 }
        + if launch_waiting { 68.0 } else { 0.0 };
    TOPBAR_PAD_X + 168.0 + tabs_w + profile_w + trackers_w + launch_w + 16.0
}

#[allow(
    clippy::cast_precision_loss,
    reason = "tracker count fit exact precision in f32"
)]
fn topbar_compact_chrome_width_needed(
    items: &[NavSpec],
    show_profile_switcher: bool,
    tracker_count: usize,
    has_launch_problems: bool,
    launch_waiting: bool,
) -> f32 {
    let tabs_w: f32 = items.iter().fold(0.0, |acc, spec| {
        let badge_w = if spec.badge > 0 { 24.0 } else { 0.0 };
        acc + 32.0 + est_label_width(spec.label) + badge_w + 2.0
    });
    let profile_w = if show_profile_switcher { 37.0 } else { 0.0 };
    let trackers_w = (tracker_count as f32) * 37.0;
    let launch_w = 132.0
        + if has_launch_problems { 40.0 } else { 0.0 }
        + if launch_waiting { 40.0 } else { 0.0 };
    TOPBAR_PAD_X + 97.0 + tabs_w + profile_w + trackers_w + launch_w + 16.0
}

#[derive(Clone, Copy)]
struct NavSpec {
    target: Screen,
    key: &'static str,
    label: &'static str,
    glyph: &'static rune::Icon,
    badge: usize,
}

fn visible_nav_items(
    app: &AppSettings,
    repair_count: usize,
    activity_count: usize,
) -> Vec<NavSpec> {
    let mut items = vec![
        NavSpec {
            target: Screen::Browse,
            key: "nav-browse",
            label: i18n::nav_browse(),
            glyph: &icons::BROWSE,
            badge: 0,
        },
        NavSpec {
            target: Screen::Installed,
            key: "nav-installed",
            label: i18n::nav_installed(),
            glyph: &icons::INSTALLED,
            badge: 0,
        },
    ];
    if !app.hidden.crosshair {
        items.push(NavSpec {
            target: Screen::Crosshair,
            key: "nav-crosshair",
            label: i18n::nav_crosshair(),
            glyph: &icons::CROSSHAIR,
            badge: 0,
        });
    }
    if !app.hidden.complock {
        items.push(NavSpec {
            target: Screen::CompLock,
            key: "nav-complock",
            label: i18n::nav_complock(),
            glyph: &icons::COMPLOCK,
            badge: 0,
        });
    }
    if !app.hidden.performance {
        items.push(NavSpec {
            target: Screen::Performance,
            key: "nav-performance",
            label: i18n::nav_performance(),
            glyph: &icons::GAMEINFO,
            badge: 0,
        });
    }
    if !app.hidden.repair {
        items.push(NavSpec {
            target: Screen::Repair,
            key: "nav-repair",
            label: i18n::nav_repair(),
            glyph: &icons::REPAIR,
            badge: repair_count,
        });
    }
    if shiv_core::profiles::supported() && !app.hidden.profiles {
        items.push(NavSpec {
            target: Screen::Profiles,
            key: "nav-profiles",
            label: i18n::nav_profiles(),
            glyph: &icons::PROFILES,
            badge: 0,
        });
    }
    if !app.hidden.activity {
        items.push(NavSpec {
            target: Screen::Activity,
            key: "nav-activity",
            label: i18n::nav_activity(),
            glyph: &icons::ACTIVITY,
            badge: activity_count,
        });
    }
    items.push(NavSpec {
        target: Screen::Settings,
        key: "nav-settings",
        label: i18n::nav_settings(),
        glyph: &icons::SETTINGS,
        badge: 0,
    });
    items
}

fn sidebar_brand(p: &Palette, kit: &Kit, nav_pres: NavPresentation) -> El {
    let collapsed = nav_pres.icon_only;
    let toggle_label = if collapsed {
        i18n::sidebar_expand()
    } else {
        i18n::sidebar_collapse()
    };
    let collapse_btn = IconButton::new(&shell::SIDEBAR)
        .variant(IconButtonVariant::GhostMuted)
        .control_size(ControlSize::Regular)
        .expanded(!collapsed)
        .disabled(nav_pres.auto_collapsed)
        .label(toggle_label)
        .help(toggle_label)
        .on_press(|st: &mut State| st.toggle_sidebar_collapsed())
        .build(kit)
        .key("sidebar-toggle");
    let brand_logo = el()
        .key("brand-logo")
        .size(36.0, 36.0)
        .child(icons::shiv_logo(p, 36.0));
    if collapsed {
        col()
            .w_full()
            .gap(8.0)
            .pb(10.0)
            .center_y()
            .border_sides([0.0, 0.0, 1.0, 0.0], p.border)
            .child(brand_logo)
            .child(collapse_btn)
    } else {
        row()
            .w_full()
            .gap(10.0)
            .pb(12.0)
            .center_y()
            .border_sides([0.0, 0.0, 1.0, 0.0], p.border)
            .child(brand_logo)
            .child(text("SHIV").font(BRAND_TITLE).color(p.text))
            .child(spacer())
            .child(collapse_btn)
    }
}

#[allow(
    clippy::cast_precision_loss,
    reason = "sidebar nav item count and index (< 20) fit exactly in f32"
)]
fn sidebar(
    s: &State,
    p: &Palette,
    kit: &Kit,
    items: Vec<NavSpec>,
    trackers: Vec<(TrackerSite, String)>,
    nav_pres: NavPresentation,
) -> El {
    let collapsed = nav_pres.icon_only;
    let bar_w = if collapsed {
        SIDEBAR_COLLAPSED_W
    } else {
        SIDEBAR_EXPANDED_W
    };
    let inner_w = bar_w - if collapsed { 20.0 } else { 28.0 };
    let brand = sidebar_brand(p, kit, nav_pres);

    let active_idx = items.iter().position(|item| item.target == s.screen);
    let nav_h = (items.len() as f32) * NAV_PITCH - (NAV_PITCH - NAV_ROW_H);

    let mut nav = el().key("sidebar-nav").w(inner_w).h(nav_h);
    if let Some(idx) = active_idx {
        // Distinct key per collapsed state prevents horizontal stretch artifacts while keeping
        // smooth vertical tab gliding.
        let sel_key = if collapsed {
            "nav-sel-mini"
        } else {
            "nav-sel-full"
        };
        nav = nav.child(
            el().key(sel_key)
                .absolute(0.0, (idx as f32) * NAV_PITCH)
                .size(inner_w, NAV_ROW_H)
                .radius(radius::SM)
                .fill(p.surface_raised)
                .border(1.0, p.accent.alpha(0.75))
                .lead(Spring::new(0.08, 0.0), Spring::new(0.11, 0.0)),
        );
    }
    for (idx, item) in items.into_iter().enumerate() {
        let active = item.target == s.screen;
        nav = nav.child(
            nav_item(item, active, collapsed, inner_w, p).absolute(0.0, (idx as f32) * NAV_PITCH),
        );
    }

    let mut bar = col()
        .key("sidebar")
        .w(bar_w)
        .h_full()
        .clip_rounded(0.0)
        .px(if collapsed { 10.0 } else { 14.0 })
        .pt(if cfg!(target_os = "macos") {
            36.0
        } else {
            14.0
        })
        .pb(14.0)
        .gap(12.0)
        .fill(p.sidebar)
        .border_sides([0.0, 1.0, 0.0, 0.0], p.border)
        .child(brand);

    if shiv_core::profiles::supported()
        && !s.app_settings.hidden.profiles
        && s.profiles.show_quick_switcher()
    {
        if collapsed {
            bar = bar.child(profiles::collapsed_switcher(
                &s.profiles,
                p,
                profiles_hooks(),
            ));
        } else {
            bar = bar.child(profiles::quick_switcher(
                &s.profiles,
                s.launch.is_running(),
                p,
                kit,
                profiles_hooks(),
            ));
        }
    }

    bar.child(
        el().key("sidebar-nav-scroll")
            .grow(1.0)
            .shrink()
            .w_full()
            .min_h(0.0)
            .scroll(ScrollSpec {
                stick_bottom: false,
            })
            .scroll_edge_fade(8.0)
            .child(nav),
    )
    .child(sidebar_footer(s, p, collapsed, trackers, nav_pres.win_h))
}

fn tracker_icon_button_sized(
    site: TrackerSite,
    url: String,
    btn_px: f32,
    icon_px: f32,
    p: &Palette,
) -> El {
    el().key(format!("tracker-{}", site.id()))
        .size(btn_px, btn_px)
        .center()
        .cursor(Cursor::Pointer)
        .radius(radius::SM)
        .fill(p.pill)
        .border(1.0, p.border)
        .hover_fill(p.pill_hover)
        .label(site.label())
        .help(site.label())
        .child(icons::tracker_favicon_el(site, icon_px))
        .on_press(move |_: &mut State| {
            spawn_open_link(
                "shiv-rune-tracker",
                url.clone(),
                Arc::new(open_system_link),
                |_| {},
            );
        })
}

fn tracker_icon_button(site: TrackerSite, url: String, icon_px: f32, p: &Palette) -> El {
    tracker_icon_button_sized(site, url, 32.0, icon_px, p)
}

fn update_notice_data(updater: &UpdaterState, p: &Palette) -> Option<(String, Color, Color, bool)> {
    match &updater.status {
        UpdateStatus::Available { tag, .. } => Some((
            i18n::settings_updates_badge_short(tag),
            p.accent_soft,
            p.accent,
            false,
        )),
        UpdateStatus::ReadyToRestart { tag, .. } => {
            Some((i18n::updates_restart(tag), p.ok.alpha(0.18), p.ok, true))
        }
        _ => None,
    }
}

fn update_notice_pill(updater: &UpdaterState, p: &Palette) -> Option<El> {
    let (label, bg_fill, fg_col, ready) = update_notice_data(updater, p)?;
    Some(
        el().key("sidebar-update-pill")
            .w_full()
            .h(28.0)
            .px(10.0)
            .cursor(Cursor::Pointer)
            .radius(radius::SM)
            .fill(bg_fill)
            .border(1.0, fg_col.alpha(0.5))
            .hover_fill(bg_fill)
            .child(
                row()
                    .w_full()
                    .h_full()
                    .gap(6.0)
                    .center_y()
                    .child(icon(&icons::ALERT, 12.0).color(fg_col))
                    .child(
                        text(label)
                            .font(type_::LABEL)
                            .color(fg_col)
                            .grow(1.0)
                            .min_w(0.0)
                            .truncate(),
                    ),
            )
            .on_press(move |s: &mut State| {
                if ready {
                    s.restart_update();
                } else {
                    s.open_updates_settings();
                }
            }),
    )
}

fn update_notice_icon_btn(updater: &UpdaterState, p: &Palette) -> Option<El> {
    let (label, bg_fill, fg_col, ready) = update_notice_data(updater, p)?;
    Some(
        el().key("sidebar-update-pill")
            .size(32.0, 32.0)
            .center()
            .cursor(Cursor::Pointer)
            .radius(radius::SM)
            .fill(bg_fill)
            .border(1.0, fg_col.alpha(0.5))
            .hover_fill(bg_fill)
            .label(label.clone())
            .help(label)
            .child(icon(&icons::ALERT, 15.0).color(fg_col))
            .on_press(move |s: &mut State| {
                if ready {
                    s.restart_update();
                } else {
                    s.open_updates_settings();
                }
            }),
    )
}

fn sidebar_footer(
    s: &State,
    p: &Palette,
    collapsed: bool,
    trackers: Vec<(TrackerSite, String)>,
    win_h: f32,
) -> El {
    if collapsed {
        return sidebar_footer_collapsed(s, p, trackers, win_h);
    }

    let mut footer = col()
        .w_full()
        .gap(8.0)
        .pt(10.0)
        .border_sides([1.0, 0.0, 0.0, 0.0], p.border);

    if !trackers.is_empty() {
        let mut icon_row = row().w_full().gap(6.0).center_y();
        for (site, url) in trackers {
            icon_row = icon_row.child(tracker_icon_button(site, url, 20.0, p));
        }
        footer = footer.child(
            col()
                .key("sidebar-trackers")
                .w_full()
                .gap(5.0)
                .child(
                    text(i18n::sidebar_trackers())
                        .font(KICKER)
                        .color(p.text_subtle),
                )
                .child(icon_row),
        );
    }

    if let Some(pill) = update_notice_pill(&s.updater, p) {
        footer = footer.child(pill);
    }

    footer.child(launch::sidebar_panel(&s.launch, p, launch_hooks()))
}

fn sidebar_footer_collapsed(
    s: &State,
    p: &Palette,
    trackers: Vec<(TrackerSite, String)>,
    win_h: f32,
) -> El {
    let mut footer = col()
        .w_full()
        .gap(6.0)
        .pt(10.0)
        .center_y()
        .border_sides([1.0, 0.0, 0.0, 0.0], p.border);
    if win_h < 760.0 && trackers.len() > 1 {
        let mut grid = col().gap(4.0).center_y();
        let mut it = trackers.into_iter();
        while let Some((site_a, url_a)) = it.next() {
            let mut pair = row()
                .gap(4.0)
                .center_y()
                .child(tracker_icon_button_sized(site_a, url_a, 20.0, 13.0, p));
            if let Some((site_b, url_b)) = it.next() {
                pair = pair.child(tracker_icon_button_sized(site_b, url_b, 20.0, 13.0, p));
            }
            grid = grid.child(pair);
        }
        footer = footer.child(grid);
    } else {
        for (site, url) in trackers {
            footer = footer.child(tracker_icon_button(site, url, 18.0, p));
        }
    }
    if let Some(pill) = update_notice_icon_btn(&s.updater, p) {
        footer = footer.child(pill);
    }
    footer.child(launch::sidebar_panel_collapsed(
        &s.launch,
        p,
        launch_hooks(),
    ))
}

fn nav_item(spec: NavSpec, active: bool, collapsed: bool, width: f32, p: &Palette) -> El {
    let icon_key = if collapsed {
        format!("{}-ico-m", spec.key)
    } else {
        format!("{}-ico", spec.key)
    };
    let icon_el =
        icon(spec.glyph, 15.0)
            .key(icon_key)
            .color(if active { p.accent } else { p.text_muted });
    let inner = if collapsed {
        row().w_full().h_full().center().child(icon_el)
    } else {
        let mut r = row()
            .w_full()
            .h_full()
            .gap(9.0)
            .center_y()
            .child(el().w(3.0).h(16.0).radius(1.5).fill(if active {
                p.accent
            } else {
                Color::TRANSPARENT
            }))
            .child(icon_el)
            .child(
                text(spec.label)
                    .font(if active { type_::LABEL } else { type_::BODY })
                    .color(if active { p.text } else { p.text_muted })
                    .grow(1.0)
                    .min_w(0.0)
                    .shrink()
                    .truncate(),
            );
        if spec.badge > 0 {
            r = r.child(
                el().px(5.0).py(1.0).radius(4.0).fill(p.accent_soft).child(
                    text(spec.badge.to_string())
                        .font(BADGE_FONT)
                        .color(p.accent),
                ),
            );
        }
        r
    };

    let target = spec.target;
    let mut item_el = el()
        .key(spec.key)
        .label(spec.label)
        .size(width, NAV_ROW_H)
        .px(if collapsed { 0.0 } else { 8.0 })
        .cursor(Cursor::Pointer)
        .radius(radius::SM)
        .fill(Color::TRANSPARENT)
        .hover_fill(if active {
            Color::TRANSPARENT
        } else {
            p.pill.alpha(0.65)
        })
        .press_scale(0.985)
        .child(inner)
        .on_press(move |s: &mut State| s.set_screen(target));
    if collapsed {
        item_el = item_el.help(spec.label);
        if spec.badge > 0 {
            item_el = item_el.child(
                el().absolute(width - 10.0, 5.0)
                    .size(6.0, 6.0)
                    .radius(3.0)
                    .fill(p.accent),
            );
        }
    }
    item_el
}

fn top_bar_tab(spec: NavSpec, active: bool, density: TopBarDensity, p: &Palette) -> El {
    let mut base = el()
        .key(spec.key)
        .h(32.0)
        .cursor(Cursor::Pointer)
        .radius(radius::SM)
        .fill(if active {
            p.surface_raised
        } else {
            Color::TRANSPARENT
        })
        .border_sides(
            [0.0, 0.0, if active { 2.0 } else { 0.0 }, 0.0],
            if active { p.accent } else { Color::TRANSPARENT },
        )
        .hover_fill(if active { p.surface_raised } else { p.pill })
        .label(spec.label)
        .on_press(move |st: &mut State| st.set_screen(spec.target));
    if density == TopBarDensity::IconOnly {
        base = base
            .w(32.0)
            .center()
            .help(spec.label)
            .child(icon(spec.glyph, 15.0).color(if active { p.accent } else { p.text_muted }));
        if spec.badge > 0 {
            base = base.child(
                el().absolute(23.0, 4.0)
                    .size(6.0, 6.0)
                    .radius(3.0)
                    .fill(p.accent),
            );
        }
        return base;
    }
    let (tab_px, tab_gap) = match density {
        TopBarDensity::Full => (9.0, 5.0),
        TopBarDensity::CompactChrome | TopBarDensity::IconOnly => (7.0, 4.0),
    };
    let mut tab_row = row()
        .h_full()
        .gap(tab_gap)
        .center_y()
        .child(icon(spec.glyph, 14.0).color(if active { p.accent } else { p.text_muted }))
        .child(text(spec.label).font(type_::LABEL).color(if active {
            p.text
        } else {
            p.text_muted
        }));
    if spec.badge > 0 {
        tab_row = tab_row.child(
            el().px(5.0).py(1.0).radius(4.0).fill(p.accent_soft).child(
                text(spec.badge.to_string())
                    .font(BADGE_FONT)
                    .color(p.accent),
            ),
        );
    }
    base.px(tab_px).child(tab_row)
}

fn top_bar(
    s: &State,
    p: &Palette,
    kit: &Kit,
    items: Vec<NavSpec>,
    trackers: Vec<(TrackerSite, String)>,
    nav_pres: NavPresentation,
) -> El {
    let density = nav_pres.topbar_density;
    let icon_only = density == TopBarDensity::IconOnly;
    let compact_controls = density != TopBarDensity::Full;
    let toggle_label = if icon_only {
        i18n::topbar_expand()
    } else {
        i18n::topbar_collapse()
    };
    let toggle_btn = IconButton::new(&icons::TOPBAR_LAYOUT)
        .variant(IconButtonVariant::GhostMuted)
        .control_size(ControlSize::Regular)
        .expanded(!icon_only)
        .disabled(nav_pres.auto_collapsed)
        .label(toggle_label)
        .help(toggle_label)
        .on_press(|st: &mut State| st.toggle_sidebar_collapsed())
        .build(kit)
        .key("topbar-toggle");

    let mut brand = row().gap(8.0).center_y().child(
        el().key("brand-logo")
            .size(28.0, 28.0)
            .child(icons::shiv_logo(p, 28.0)),
    );
    if density == TopBarDensity::Full {
        brand = brand.child(text("SHIV").font(BRAND_TITLE).color(p.text));
    }
    brand = brand.child(toggle_btn);

    let tabs_gap = if density == TopBarDensity::Full {
        3.0
    } else {
        2.0
    };
    let mut tabs = row().key("top-nav-tabs").gap(tabs_gap).center_y();
    for spec in items {
        let active = spec.target == s.screen;
        tabs = tabs.child(top_bar_tab(spec, active, density, p));
    }

    row()
        .key("topbar")
        .w_full()
        .h(52.0)
        .pl(if cfg!(target_os = "macos") {
            80.0
        } else {
            12.0
        })
        .pr(12.0)
        .gap(if density == TopBarDensity::Full {
            10.0
        } else {
            8.0
        })
        .center_y()
        .fill(p.sidebar)
        .border_sides([0.0, 0.0, 1.0, 0.0], p.border)
        .child(brand)
        .child(el().w(1.0).h(20.0).fill(p.border))
        .child(tabs)
        .child(spacer())
        .child(top_bar_controls(s, p, compact_controls, trackers))
}

fn top_bar_controls(
    s: &State,
    p: &Palette,
    compact: bool,
    trackers: Vec<(TrackerSite, String)>,
) -> El {
    let mut strip = row().gap(5.0).center_y();
    if shiv_core::profiles::supported()
        && !s.app_settings.hidden.profiles
        && s.profiles.show_quick_switcher()
    {
        strip = strip.child(profiles::topbar_switcher(
            &s.profiles,
            compact,
            p,
            profiles_hooks(),
        ));
    }
    for (site, url) in trackers {
        strip = strip.child(tracker_icon_button(site, url, 18.0, p));
    }
    strip.child(launch::topbar_controls(
        &s.launch,
        compact,
        p,
        launch_hooks(),
    ))
}
