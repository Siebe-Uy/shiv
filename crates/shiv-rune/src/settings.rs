//! Settings screen: unified Appearance & Visibility (theme, mode, 8 languages, nav layout,
//! start section dropdown, 7 hideable section toggles), Updates, Game folder, Steam & Trackers.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

use rune::tok::{TextStyle, radius, type_};
use rune::{Cursor, El, ScrollSpec, TextEdit, col, el, icon, row, spacer, text};
use rune_kit::{
    Button, ButtonVariant, ControlSize, Kit, Progress, SegmentedControl, Select, SelectAppearance,
    State as KitState, Switch,
};
use shiv_api::SourceDescriptor;
use shiv_app::runtime::{open_system_link, spawn_open_link};
use shiv_core::registry::AddedSource;
use shiv_core::settings::{AppSettings, NavLayout, StartupScreen};
use shiv_core::steam_user::{SteamAccount, TrackerSite, parse_account_id};

use crate::i18n::{self, LangPref};
use crate::icons;
use crate::prefs::UiPrefs;
use crate::theme::{
    ColorMode, Palette, SystemThemeCtx, ThemeId, preview_swatches, resolve_palette,
};
use crate::ui_kit::InputSpec;
use crate::updater::{RELEASES_URL, UpdateStatus, UpdaterState};

const KICKER: TextStyle = TextStyle::new(10.5, 700.0).mono().tracking(0.8);
const PAGE_TITLE: TextStyle = TextStyle::new(22.0, 700.0);
const CARD_TITLE: TextStyle = TextStyle::new(14.5, 650.0);
const MICRO_MONO: TextStyle = TextStyle::new(10.5, 600.0).mono();
const SOURCES_GUIDE_URL: &str = "https://github.com/Siebe-Uy/shiv/blob/main/docs/mod-sources.md";
const SOURCES_DOCS_URL: &str = "https://github.com/Siebe-Uy/shiv/blob/main/docs/dmm-source-v1.md";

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
#[allow(clippy::struct_excessive_bools)]
pub(crate) struct SettingsUiState {
    pub(crate) startup_dropdown_open: bool,
    pub(crate) lang_dropdown_open: bool,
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
}

impl SettingsUiState {
    pub(crate) fn new(app: &AppSettings) -> Self {
        Self {
            startup_dropdown_open: false,
            lang_dropdown_open: false,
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
        }
    }

    pub(crate) fn seed_showcase(&mut self) {
        self.startup_dropdown_open = false;
        self.lang_dropdown_open = false;
        self.detected_game_path = Some(PathBuf::from(
            "/home/luxus/.local/share/Steam/steamapps/common/Deadlock",
        ));
        self.game_path_error = None;
        self.steam_accounts = vec![SteamAccount {
            account_id: 123_456_789,
            persona_name: "Luxus".into(),
            account_name: "luxus".into(),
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
    pub(crate) mode: fn(&mut S, ColorMode, &mut rune::Tx),
    pub(crate) theme: fn(&mut S, ThemeId),
    pub(crate) lang: fn(&mut S, LangPref),
    pub(crate) toggle_lang_dropdown: fn(&mut S),
    pub(crate) close_lang_dropdown: fn(&mut S),
    pub(crate) startup_screen: fn(&mut S, StartupScreen),
    pub(crate) toggle_startup_dropdown: fn(&mut S),
    pub(crate) close_startup_dropdown: fn(&mut S),
    pub(crate) show_nsfw_default: fn(&mut S, bool),
    pub(crate) nav_layout: fn(&mut S, NavLayout),
    pub(crate) toggle_compact: fn(&mut S),
    pub(crate) toggle_section: fn(&mut S, HiddenSection, bool),
    pub(crate) auto_updates: fn(&mut S, bool),
    pub(crate) check_updates: fn(&mut S),
    pub(crate) apply_update: fn(&mut S),
    pub(crate) restart_update: fn(&mut S),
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
    pub(crate) registries_count: usize,
    pub(crate) cache_counts: (usize, usize),
}

/// Renders the scrollable, responsive Settings view (`Appearance`, `Navigation & Visibility`, `System`).
pub(crate) fn view<S: 'static>(
    ctx: &ViewCtx<'_>,
    hooks: Hooks<S>,
    select_layer: &mut Vec<El>,
) -> El {
    let p = ctx.p;
    let wide = ctx.stage_width >= 920.0;

    let header = col()
        .w_full()
        .gap(4.0)
        .child(text(i18n::settings_title()).font(PAGE_TITLE).color(p.text))
        .child(
            text(i18n::settings_subtitle())
                .font(type_::BODY)
                .color(p.text_muted)
                .w_full()
                .wrap(),
        );

    let appearance = appearance_card(ctx, hooks, select_layer);
    let nav_vis = navigation_visibility_card(ctx, hooks, select_layer);
    let system = system_section(ctx, hooks, wide);

    let mut content = col()
        .w_full()
        .max_w(1480.0)
        .padding(24.0)
        .gap(20.0)
        .child(header);

    if wide {
        content = content.child(
            row()
                .key("settings-bento-top")
                .w_full()
                .gap(18.0)
                .child(col().grow(1.15).min_w(0.0).shrink().child(appearance))
                .child(col().grow(1.0).min_w(0.0).shrink().child(nav_vis)),
        );
    } else {
        content = content.child(appearance).child(nav_vis);
    }

    content = content.child(system);

    col()
        .key("settings-scroll")
        .w_full()
        .h_full()
        .center_y()
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .child(content)
}

fn appearance_card<S: 'static>(
    ctx: &ViewCtx<'_>,
    hooks: Hooks<S>,
    select_layer: &mut Vec<El>,
) -> El {
    let p = ctx.p;
    let wide_header = ctx.stage_width >= 1040.0;
    let mode = mode_section(ctx, hooks);
    let lang = language_section(ctx, hooks, select_layer);
    let top_row = if wide_header {
        row()
            .w_full()
            .gap(14.0)
            .center_y()
            .child(mode)
            .child(spacer())
            .child(lang)
    } else {
        col().w_full().gap(12.0).child(mode).child(lang)
    };

    col()
        .key("settings-appearance")
        .w_full()
        .gap(10.0)
        .child(
            text("APPEARANCE & LANGUAGE")
                .font(KICKER)
                .color(p.text_subtle),
        )
        .child(
            col()
                .w_full()
                .gap(16.0)
                .padding(16.0)
                .radius(radius::MD)
                .fill(p.surface)
                .border(1.0, p.border)
                .child(top_row)
                .child(theme_section(ctx, hooks)),
        )
}

fn system_section<S: 'static>(ctx: &ViewCtx<'_>, hooks: Hooks<S>, wide: bool) -> El {
    let p = ctx.p;
    let game_panel = game_folder_section(ctx, hooks);
    let steam_panel = steam_trackers_section(ctx, hooks);
    let updates_panel = updates_section(ctx, hooks);
    let sources_panel = registries_shortcut_row(ctx, hooks);
    let runtime_panel = runtime_card(ctx);

    let body = if wide {
        row()
            .key("settings-bento-bottom")
            .w_full()
            .gap(16.0)
            .child(
                col()
                    .grow(1.0)
                    .min_w(0.0)
                    .shrink()
                    .gap(14.0)
                    .child(game_panel)
                    .child(steam_panel),
            )
            .child(
                col()
                    .grow(1.0)
                    .min_w(0.0)
                    .shrink()
                    .gap(14.0)
                    .child(updates_panel)
                    .child(sources_panel)
                    .child(runtime_panel),
            )
    } else {
        col()
            .w_full()
            .gap(14.0)
            .child(game_panel)
            .child(steam_panel)
            .child(updates_panel)
            .child(sources_panel)
            .child(runtime_panel)
    };

    col()
        .key("settings-system-section")
        .w_full()
        .gap(10.0)
        .child(text("SYSTEM").font(KICKER).color(p.text_subtle))
        .child(
            col()
                .w_full()
                .padding(16.0)
                .radius(radius::MD)
                .fill(p.surface)
                .border(1.0, p.border)
                .child(body),
        )
}

fn navigation_visibility_card<S: 'static>(
    ctx: &ViewCtx<'_>,
    hooks: Hooks<S>,
    select_layer: &mut Vec<El>,
) -> El {
    let p = ctx.p;
    col()
        .key("settings-appearance-visibility")
        .w_full()
        .gap(10.0)
        .child(
            text("NAVIGATION & VISIBILITY")
                .font(KICKER)
                .color(p.text_subtle),
        )
        .child(
            col()
                .w_full()
                .gap(16.0)
                .padding(16.0)
                .radius(radius::MD)
                .fill(p.surface)
                .border(1.0, p.border)
                .child(nav_layout_section(ctx, hooks))
                .child(startup_section(ctx, hooks, select_layer))
                .child(visibility_section(ctx, hooks)),
        )
}

fn update_status_summary(
    status: &UpdateStatus,
    p: &Palette,
) -> Option<(String, rune::Color, Option<String>)> {
    match status {
        UpdateStatus::Idle => None,
        UpdateStatus::Checking => Some((i18n::updates_checking().to_owned(), p.text_muted, None)),
        UpdateStatus::UpToDate(v) => Some((i18n::updates_up_to_date(v), p.ok, None)),
        UpdateStatus::Available { tag, note, .. } => {
            Some((i18n::updates_available(tag), p.accent, note.clone()))
        }
        UpdateStatus::Downloading { tag, progress_pct } => Some((
            format!("Downloading {tag}... {progress_pct}%"),
            p.accent,
            None,
        )),
        UpdateStatus::ReadyToRestart { tag, .. } => {
            Some((format!("Update {tag} staged and ready."), p.ok, None))
        }
        UpdateStatus::Error(err) => Some((err.clone(), p.danger, None)),
    }
}

fn update_action_row<S: 'static>(
    status: &UpdateStatus,
    p: &Palette,
    kit: &Kit,
    hooks: Hooks<S>,
) -> El {
    let release_url = match status {
        UpdateStatus::Available { url, .. } => Some(url.clone()),
        UpdateStatus::Checking | UpdateStatus::Downloading { .. } => None,
        _ => Some(RELEASES_URL.to_owned()),
    };
    let busy = matches!(
        status,
        UpdateStatus::Checking | UpdateStatus::Downloading { .. }
    );
    let check_cb = hooks.check_updates;
    let mut check_btn = Button::new(if matches!(status, UpdateStatus::Checking) {
        i18n::updates_checking()
    } else {
        i18n::updates_check()
    })
    .variant(ButtonVariant::Outline)
    .control_size(ControlSize::Regular)
    .icon(&icons::REFRESH)
    .on_press(move |s: &mut S| check_cb(s));
    if busy {
        check_btn = check_btn.state(KitState::Disabled);
    }

    let mut action_row = row()
        .w_full()
        .gap(10.0)
        .center_y()
        .child(
            text(i18n::updates_current(env!("CARGO_PKG_VERSION")))
                .font(CARD_TITLE)
                .color(p.text),
        )
        .child(spacer())
        .child(
            el().key("settings-check-update")
                .child(check_btn.build(kit)),
        );

    if let UpdateStatus::Available {
        can_apply: true, ..
    } = status
    {
        let apply_cb = hooks.apply_update;
        action_row = action_row.child(
            el().key("settings-apply-update").child(
                Button::new("Download & apply")
                    .variant(ButtonVariant::Submit)
                    .control_size(ControlSize::Regular)
                    .on_press(move |s: &mut S| apply_cb(s))
                    .build(kit),
            ),
        );
    }
    if let UpdateStatus::ReadyToRestart { tag, .. } = status {
        let restart_cb = hooks.restart_update;
        action_row = action_row.child(
            el().key("settings-restart-update").child(
                Button::new(i18n::updates_restart(tag))
                    .variant(ButtonVariant::Submit)
                    .control_size(ControlSize::Regular)
                    .on_press(move |s: &mut S| restart_cb(s))
                    .build(kit),
            ),
        );
    }
    if let Some(url) = release_url {
        action_row = action_row.child(
            el().key("settings-open-release").child(
                Button::new(i18n::updates_open_release())
                    .variant(ButtonVariant::Ghost)
                    .control_size(ControlSize::Regular)
                    .icon(&icons::EXTERNAL)
                    .on_press(move |_: &mut S| {
                        spawn_open_link(
                            "shiv-rune-release",
                            url.clone(),
                            Arc::new(open_system_link),
                            |_| {},
                        );
                    })
                    .build(kit),
            ),
        );
    }
    action_row
}

fn updates_section<S: 'static>(ctx: &ViewCtx<'_>, hooks: Hooks<S>) -> El {
    let (p, kit, app) = (ctx.p, ctx.kit, ctx.app);
    let status = &ctx.updater.status;
    let action_row = update_action_row(status, p, kit, hooks);

    let auto_cb = hooks.auto_updates;
    let auto_val = app.auto_check_updates;
    let mut card = col()
        .w_full()
        .gap(10.0)
        .padding(14.0)
        .radius(radius::SM)
        .fill(p.sunken)
        .border(1.0, p.border)
        .child(
            text(i18n::section_updates())
                .font(KICKER)
                .color(p.text_subtle),
        )
        .child(action_row);

    if let Some((line, tone, note)) = update_status_summary(status, p) {
        card = card.child(text(line).font(type_::LABEL).color(tone).w_full().wrap());
        if let Some(extra) = note {
            card = card.child(
                text(extra)
                    .font(type_::LABEL)
                    .color(p.text_subtle)
                    .w_full()
                    .wrap(),
            );
        }
    }
    if let UpdateStatus::Downloading { progress_pct, .. } = status {
        card = card.child(
            el().w_full()
                .child(Progress::new(Some(f32::from(*progress_pct) / 100.0)).build(kit)),
        );
    }

    card.child(
        el().key("settings-auto-updates").child(
            Switch::new(auto_val)
                .label(i18n::updates_auto_check())
                .on_toggle(move |s: &mut S| auto_cb(s, !auto_val))
                .build(kit),
        ),
    )
}

fn mode_section<S: 'static>(ctx: &ViewCtx<'_>, hooks: Hooks<S>) -> El {
    let labels: Vec<&'static str> = ColorMode::ALL.into_iter().map(i18n::mode_name).collect();
    let selected = ColorMode::ALL
        .iter()
        .position(|&m| m == ctx.prefs.mode)
        .unwrap_or(0);
    let on_mode = hooks.mode;
    col()
        .gap(8.0)
        .child(
            text(i18n::section_mode())
                .font(KICKER)
                .color(ctx.p.text_subtle),
        )
        .child(
            el().key("settings-modes").child(
                SegmentedControl::new(&labels, Some(selected))
                    .fit()
                    .on_pick(move |s: &mut S, idx, tx| {
                        if let Some(&m) = ColorMode::ALL.get(idx) {
                            on_mode(s, m, tx);
                        }
                    })
                    .build(ctx.kit),
            ),
        )
}

fn theme_card<S: 'static>(t: ThemeId, ctx: &ViewCtx<'_>, on_theme: fn(&mut S, ThemeId)) -> El {
    let p = ctx.p;
    let active = t == ctx.prefs.theme;
    let preview_pal = resolve_palette(t, ctx.prefs.mode, &ctx.sys_theme);
    let swatches = preview_swatches(t, ctx.prefs.mode, &ctx.sys_theme);
    let mut swatch_row = row().gap(5.0).center_y();
    for color in swatches {
        swatch_row = swatch_row.child(
            el().size(15.0, 15.0)
                .radius(4.0)
                .fill(color)
                .border(1.0, p.border_strong),
        );
    }
    let omarchy_pill = if t == ThemeId::System
        && let Some(name) = ctx
            .sys_theme
            .omarchy
            .and_then(|o| o.name.as_deref())
            .filter(|n| !n.is_empty())
    {
        Some(
            el().px(6.0)
                .py(2.0)
                .radius(4.0)
                .fill(p.accent_soft)
                .border(1.0, p.accent.alpha(0.35))
                .child(
                    text(format!("Omarchy: {name}"))
                        .font(MICRO_MONO)
                        .color(p.accent)
                        .shrink()
                        .truncate(),
                ),
        )
    } else {
        None
    };

    let mut card = col()
        .key(format!("theme-{}", t.id()))
        .grow(1.0)
        .min_w(0.0)
        .shrink()
        .padding(14.0)
        .gap(8.0)
        .radius(radius::MD)
        .fill(if active { p.surface_raised } else { p.sunken })
        .border(
            if active { 1.5 } else { 1.0 },
            if active { p.accent } else { p.border },
        )
        .hover_fill(p.surface_raised)
        .press_scale(0.99)
        .child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .child(icons::shiv_logo(&preview_pal, 24.0))
                .child(
                    text(i18n::theme_name(t))
                        .font(CARD_TITLE)
                        .color(p.text)
                        .grow(1.0)
                        .min_w(0.0)
                        .shrink()
                        .truncate(),
                ),
        )
        .child(
            text(i18n::theme_desc(t))
                .font(type_::LABEL)
                .color(p.text_muted)
                .w_full()
                .wrap(),
        )
        .child(swatch_row);

    if let Some(pill) = omarchy_pill {
        card = card.child(pill);
    }

    card.on_press(move |s: &mut S| on_theme(s, t))
}

fn theme_section<S: 'static>(ctx: &ViewCtx<'_>, hooks: Hooks<S>) -> El {
    let cols = if ctx.stage_width >= 1000.0 { 3 } else { 2 };
    let mut grid = col().w_full().gap(10.0);
    for chunk in ThemeId::ALL.chunks(cols) {
        let mut r = row().w_full().gap(10.0);
        for &t in chunk {
            r = r.child(theme_card(t, ctx, hooks.theme));
        }
        for _ in chunk.len()..cols {
            r = r.child(el().grow(1.0).min_w(0.0));
        }
        grid = grid.child(r);
    }

    col()
        .w_full()
        .gap(10.0)
        .child(
            text(i18n::section_theme())
                .font(KICKER)
                .color(ctx.p.text_subtle),
        )
        .child(grid)
}

fn language_section<S: 'static>(
    ctx: &ViewCtx<'_>,
    hooks: Hooks<S>,
    select_layer: &mut Vec<El>,
) -> El {
    let (p, kit, ui, pref) = (ctx.p, ctx.kit, ctx.ui, ctx.prefs.lang);
    let on_lang = hooks.lang;
    let on_toggle_dd = hooks.toggle_lang_dropdown;
    let on_close_dd = hooks.close_lang_dropdown;

    let mut entries: Vec<(String, LangPref)> =
        vec![(i18n::lang_auto_label().to_owned(), LangPref::Auto)];
    for loc in i18n::locales() {
        let suffix = loc.tag().to_ascii_uppercase();
        entries.push((
            format!("{} ({suffix})", loc.label()),
            LangPref::Fixed(loc.id()),
        ));
    }
    let current_label = entries
        .iter()
        .find(|(_, entry_pref)| *entry_pref == pref)
        .map_or_else(
            || i18n::lang_auto_label().to_owned(),
            |(lbl, _)| lbl.clone(),
        );
    let labels: Vec<&str> = entries.iter().map(|(lbl, _)| lbl.as_str()).collect();

    let lang_select = Select::new("settings-lang-select-dd", &labels)
        .appearance(SelectAppearance::Field)
        .width(230.0)
        .current(Some(current_label.as_str()))
        .label(i18n::section_language())
        .open(ui.lang_dropdown_open)
        .on_toggle(move |s: &mut S| on_toggle_dd(s))
        .on_close(move |s: &mut S| on_close_dd(s))
        .on_choose(move |s: &mut S, val: &str, _| {
            on_close_dd(s);
            if let Some((_, next_pref)) = entries.iter().find(|(lbl, _)| lbl == val) {
                on_lang(s, *next_pref);
            }
        })
        .build(kit, select_layer);

    col()
        .gap(8.0)
        .child(
            text(i18n::section_language())
                .font(KICKER)
                .color(p.text_subtle),
        )
        .child(el().key("settings-lang-select").child(lang_select))
}

fn startup_screen_label(screen: StartupScreen) -> &'static str {
    match screen {
        StartupScreen::Browse => i18n::nav_browse(),
        StartupScreen::Installed => i18n::nav_installed(),
        StartupScreen::Crosshair => i18n::nav_crosshair(),
        StartupScreen::Complock => i18n::nav_complock(),
        StartupScreen::Performance => i18n::nav_performance(),
        StartupScreen::Repair => i18n::nav_repair(),
        StartupScreen::Profiles => i18n::nav_profiles(),
        StartupScreen::Activity => i18n::nav_activity(),
    }
}

fn startup_section<S: 'static>(
    ctx: &ViewCtx<'_>,
    hooks: Hooks<S>,
    select_layer: &mut Vec<El>,
) -> El {
    let (p, kit, ui, app) = (ctx.p, ctx.kit, ctx.ui, ctx.app);
    let visible = app.visible_startup_screens();
    let effective = app.effective_startup_screen();
    let labels: Vec<&'static str> = visible.iter().copied().map(startup_screen_label).collect();
    let pairs: Vec<(&'static str, StartupScreen)> = labels
        .iter()
        .copied()
        .zip(visible.iter().copied())
        .collect();
    let on_startup = hooks.startup_screen;
    let on_toggle_dd = hooks.toggle_startup_dropdown;
    let on_close_dd = hooks.close_startup_dropdown;
    let on_nsfw = hooks.show_nsfw_default;
    let nsfw_default = app.show_nsfw_by_default;

    let startup_select = Select::new("settings-startup-select", &labels)
        .appearance(SelectAppearance::Field)
        .width(220.0)
        .current(Some(startup_screen_label(effective)))
        .label(i18n::settings_startup_screen())
        .open(ui.startup_dropdown_open)
        .on_toggle(move |s: &mut S| on_toggle_dd(s))
        .on_close(move |s: &mut S| on_close_dd(s))
        .on_choose(move |s: &mut S, val: &str, _| {
            on_close_dd(s);
            if let Some((_, scr)) = pairs.iter().find(|(lbl, _)| *lbl == val) {
                on_startup(s, *scr);
            }
        })
        .build(kit, select_layer);

    col()
        .w_full()
        .gap(12.0)
        .padding(14.0)
        .radius(radius::SM)
        .fill(p.sunken)
        .border(1.0, p.border)
        .child(
            row()
                .w_full()
                .gap(12.0)
                .center_y()
                .child(
                    text(i18n::settings_startup_screen())
                        .font(type_::LABEL)
                        .color(p.text),
                )
                .child(spacer())
                .child(el().key("settings-startup-screen").child(startup_select)),
        )
        .child(
            el().key("settings-startup-nsfw").child(
                Switch::new(nsfw_default)
                    .label(i18n::settings_startup_nsfw_default())
                    .on_toggle(move |s: &mut S| on_nsfw(s, !nsfw_default))
                    .build(kit),
            ),
        )
}

fn nav_layout_section<S: 'static>(ctx: &ViewCtx<'_>, hooks: Hooks<S>) -> El {
    let (p, kit, app, prefs) = (ctx.p, ctx.kit, ctx.app, ctx.prefs);
    let labels: Vec<&'static str> = NavLayout::ALL
        .into_iter()
        .map(i18n::nav_layout_name)
        .collect();
    let selected = NavLayout::ALL
        .iter()
        .position(|&l| l == app.nav_layout)
        .unwrap_or(0);
    let on_nav = hooks.nav_layout;
    let on_compact = hooks.toggle_compact;
    let is_sidebar = app.nav_layout == NavLayout::Sidebar;

    let mut compact_switch = Switch::new(prefs.sidebar_collapsed)
        .label(i18n::compact_rail_label())
        .on_toggle(move |s: &mut S| on_compact(s));
    if !is_sidebar {
        compact_switch = compact_switch.state(KitState::Disabled);
    }

    col()
        .w_full()
        .gap(8.0)
        .child(text(i18n::section_nav()).font(KICKER).color(p.text_subtle))
        .child(
            row()
                .w_full()
                .gap(16.0)
                .center_y()
                .padding(12.0)
                .radius(radius::SM)
                .fill(p.sunken)
                .border(1.0, p.border)
                .child(
                    el().key("settings-nav-layout").child(
                        SegmentedControl::new(&labels, Some(selected))
                            .fit()
                            .on_pick(move |s: &mut S, idx, _| {
                                if let Some(&layout) = NavLayout::ALL.get(idx) {
                                    on_nav(s, layout);
                                }
                            })
                            .build(kit),
                    ),
                )
                .child(spacer())
                .child(
                    el().key("settings-compact-rail")
                        .child(compact_switch.build(kit)),
                ),
        )
}

fn section_chip<S: 'static>(
    key: &'static str,
    section: HiddenSection,
    glyph: &'static rune::Icon,
    label: &'static str,
    shown: bool,
    p: &Palette,
    on_toggle: fn(&mut S, HiddenSection, bool),
) -> El {
    let fg = if shown { p.text } else { p.text_subtle };
    let ico_col = if shown { p.accent } else { p.text_subtle };
    let mut chip = row()
        .key(key)
        .grow(1.0)
        .min_w(0.0)
        .gap(8.0)
        .px(11.0)
        .py(8.0)
        .center_y()
        .cursor(Cursor::Pointer)
        .radius(radius::SM)
        .fill(if shown { p.accent_soft } else { p.sunken })
        .border(
            1.0,
            if shown {
                p.accent.alpha(0.55)
            } else {
                p.border
            },
        )
        .hover_fill(if shown { p.accent.alpha(0.22) } else { p.pill })
        .press_scale(0.985)
        .child(icon(glyph, 14.0).color(ico_col))
        .child(
            text(label)
                .font(type_::LABEL)
                .color(fg)
                .grow(1.0)
                .min_w(0.0)
                .shrink()
                .truncate(),
        )
        .on_press(move |s: &mut S| on_toggle(s, section, !shown));
    if !shown {
        chip = chip.opacity(0.55);
    }
    chip
}

fn tracker_chip<S: 'static>(
    site: TrackerSite,
    on: bool,
    master_hidden: bool,
    p: &Palette,
    toggle_site: fn(&mut S, TrackerSite, bool),
) -> El {
    let active = on && !master_hidden;
    let mut chip = row()
        .key(format!("tracker-toggle-{}", site.id()))
        .grow(1.0)
        .min_w(0.0)
        .gap(8.0)
        .center_y()
        .px(11.0)
        .py(8.0)
        .cursor(Cursor::Pointer)
        .radius(radius::SM)
        .fill(if active { p.accent_soft } else { p.sunken })
        .border(
            1.0,
            if active {
                p.accent.alpha(0.55)
            } else {
                p.border
            },
        )
        .hover_fill(if active { p.accent.alpha(0.22) } else { p.pill })
        .press_scale(0.985)
        .child(icons::tracker_favicon_el(site, 17.0))
        .child(
            text(site.label())
                .font(type_::LABEL)
                .color(if active { p.text } else { p.text_subtle })
                .grow(1.0)
                .min_w(0.0)
                .shrink()
                .truncate(),
        )
        .on_press(move |s: &mut S| toggle_site(s, site, !on));
    if !active {
        chip = chip.opacity(0.45);
    }
    chip
}

fn section_chips_grid<S: 'static>(ctx: &ViewCtx<'_>, hooks: Hooks<S>) -> El {
    let (p, app) = (ctx.p, ctx.app);
    let on_toggle = hooks.toggle_section;
    let mut items: Vec<(
        &'static str,
        HiddenSection,
        &'static rune::Icon,
        &'static str,
        bool,
    )> = vec![
        (
            "settings-show-crosshair",
            HiddenSection::Crosshair,
            &icons::CROSSHAIR,
            i18n::visibility_crosshair(),
            !app.hidden.crosshair,
        ),
        (
            "settings-show-complock",
            HiddenSection::CompLock,
            &icons::COMPLOCK,
            i18n::visibility_complock(),
            !app.hidden.complock,
        ),
        (
            "settings-show-perf",
            HiddenSection::Performance,
            &icons::GAMEINFO,
            i18n::visibility_performance(),
            !app.hidden.performance,
        ),
        (
            "settings-show-repair",
            HiddenSection::Repair,
            &icons::REPAIR,
            i18n::visibility_repair(),
            !app.hidden.repair,
        ),
    ];
    if shiv_core::profiles::supported() {
        items.push((
            "settings-show-profiles",
            HiddenSection::Profiles,
            &icons::PROFILES,
            i18n::visibility_profiles(),
            !app.hidden.profiles,
        ));
    }
    items.push((
        "settings-show-activity",
        HiddenSection::Activity,
        &icons::ACTIVITY,
        i18n::visibility_activity(),
        !app.hidden.activity,
    ));
    items.push((
        "settings-show-trackers",
        HiddenSection::TrackerLinks,
        &icons::EXTERNAL,
        i18n::trackers_show_panel(),
        !app.hidden.tracker_links,
    ));

    let mut sec_grid = col().w_full().gap(8.0);
    for chunk in items.chunks(2) {
        let mut r = row().w_full().gap(8.0).center_y();
        for &(key, section, glyph, label, shown) in chunk {
            r = r.child(section_chip(
                key, section, glyph, label, shown, p, on_toggle,
            ));
        }
        sec_grid = sec_grid.child(r);
    }
    sec_grid
}

fn tracker_chips_grid<S: 'static>(ctx: &ViewCtx<'_>, hooks: Hooks<S>) -> El {
    let (p, app) = (ctx.p, ctx.app);
    let toggle_site = hooks.toggle_tracker_site;
    let mut tracker_grid = col().w_full().gap(8.0);
    for chunk in TrackerSite::ALL.chunks(2) {
        let mut r = row().w_full().gap(8.0).center_y();
        for &site in chunk {
            let on = app.tracker.is_site_visible(site);
            r = r.child(tracker_chip(
                site,
                on,
                app.hidden.tracker_links,
                p,
                toggle_site,
            ));
        }
        tracker_grid = tracker_grid.child(r);
    }
    tracker_grid
}

fn visibility_section<S: 'static>(ctx: &ViewCtx<'_>, hooks: Hooks<S>) -> El {
    let p = ctx.p;
    col()
        .w_full()
        .gap(10.0)
        .child(
            col()
                .w_full()
                .gap(3.0)
                .child(
                    text(i18n::section_visibility())
                        .font(KICKER)
                        .color(p.text_subtle),
                )
                .child(
                    text(i18n::visibility_hint())
                        .font(type_::LABEL)
                        .color(p.text_muted)
                        .w_full()
                        .wrap(),
                ),
        )
        .child(section_chips_grid(ctx, hooks))
        .child(
            col()
                .w_full()
                .gap(8.0)
                .pt(4.0)
                .child(
                    text(i18n::section_trackers())
                        .font(KICKER)
                        .color(p.text_subtle),
                )
                .child(tracker_chips_grid(ctx, hooks)),
        )
}

fn registries_shortcut_row<S: 'static>(ctx: &ViewCtx<'_>, hooks: Hooks<S>) -> El {
    let (p, kit, n) = (ctx.p, ctx.kit, ctx.registries_count);
    let open_cb = hooks.open_registries_in_browse;
    row()
        .w_full()
        .padding(14.0)
        .gap(12.0)
        .center_y()
        .radius(radius::SM)
        .fill(p.sunken)
        .border(1.0, p.border)
        .child(icon(&icons::DATABASE, 15.0).color(p.accent))
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(2.0)
                .child(
                    text(i18n::section_sources())
                        .font(KICKER)
                        .color(p.text_subtle),
                )
                .child(
                    text(format!("{n} custom registry source(s) configured"))
                        .font(type_::LABEL)
                        .color(p.text_muted),
                ),
        )
        .child(
            el().key("settings-manage-registries").child(
                Button::new("Manage in Browse")
                    .variant(ButtonVariant::Outline)
                    .control_size(ControlSize::Regular)
                    .on_press(move |s: &mut S| open_cb(s))
                    .build(kit),
            ),
        )
}

fn game_folder_section<S: 'static>(ctx: &ViewCtx<'_>, hooks: Hooks<S>) -> El {
    let (p, kit, ui, app) = (ctx.p, ctx.kit, ctx.ui, ctx.app);
    let path_line = ui.detected_game_path.as_ref().map_or_else(
        || i18n::game_not_found().to_owned(),
        |path| i18n::game_detected(&path.display().to_string()),
    );

    let browse_cb = hooks.browse_game_path;
    let apply_cb = hooks.apply_game_path;
    let reset_cb = hooks.reset_game_path;

    let input = InputSpec::new(
        "settings-game-path-input",
        &ui.game_path_input,
        i18n::game_override_placeholder(),
        hooks.game_path_edit,
    )
    .label("Deadlock folder path")
    .invalid(ui.game_path_error.is_some())
    .on_submit(move |s: &mut S, _| apply_cb(s))
    .build(p, kit);

    let mut card = col()
        .w_full()
        .gap(10.0)
        .padding(14.0)
        .radius(radius::SM)
        .fill(p.sunken)
        .border(1.0, p.border)
        .child(text(i18n::section_game()).font(KICKER).color(p.text_subtle))
        .child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .child(icon(&icons::FOLDER, 15.0).color(p.accent))
                .child(
                    text(path_line)
                        .font(type_::LABEL.mono())
                        .color(if ui.detected_game_path.is_some() {
                            p.text
                        } else {
                            p.text_muted
                        })
                        .grow(1.0)
                        .min_w(0.0)
                        .shrink()
                        .wrap(),
                ),
        )
        .child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .child(el().grow(1.0).min_w(0.0).child(input))
                .child(
                    el().key("settings-game-browse").child(
                        Button::new(i18n::game_browse())
                            .variant(ButtonVariant::Outline)
                            .control_size(ControlSize::Regular)
                            .icon(&icons::FOLDER)
                            .on_press(move |s: &mut S| browse_cb(s))
                            .build(kit),
                    ),
                )
                .child(
                    el().key("settings-game-apply").child(
                        Button::new(i18n::game_apply())
                            .variant(ButtonVariant::Outline)
                            .control_size(ControlSize::Regular)
                            .on_press(move |s: &mut S| apply_cb(s))
                            .build(kit),
                    ),
                )
                .child({
                    let mut btn = Button::new(i18n::game_reset())
                        .variant(ButtonVariant::Ghost)
                        .control_size(ControlSize::Regular)
                        .on_press(move |s: &mut S| reset_cb(s));
                    if app.game_path_override.is_none() {
                        btn = btn.state(KitState::Disabled);
                    }
                    el().key("settings-game-reset").child(btn.build(kit))
                }),
        );

    if let Some(err) = &ui.game_path_error {
        card = card.child(
            text(err.clone())
                .font(type_::LABEL)
                .color(p.danger)
                .w_full()
                .wrap(),
        );
    }

    card
}

fn steam_trackers_section<S: 'static>(ctx: &ViewCtx<'_>, hooks: Hooks<S>) -> El {
    let (p, kit, ui, app) = (ctx.p, ctx.kit, ctx.ui, ctx.app);
    let detected = ui.steam_accounts.first().map(|a| a.account_id);
    let resolved = app.resolved_account_id(detected);

    let raw_input = ui.steam_id_input.text.trim();
    let input_valid = raw_input.is_empty() || parse_account_id(raw_input).is_some();
    let status_el = if !input_valid {
        text(i18n::trackers_invalid())
            .font(type_::LABEL)
            .color(p.danger)
    } else if let Some(id) = resolved {
        text(i18n::trackers_resolved(id))
            .font(MICRO_MONO)
            .color(p.ok)
    } else {
        text(i18n::trackers_none_detected())
            .font(type_::LABEL)
            .color(p.text_muted)
    };

    let apply_cb = hooks.apply_steam_id;
    let clear_cb = hooks.clear_steam_id;

    let input = InputSpec::new(
        "settings-steam-id-input",
        &ui.steam_id_input,
        i18n::trackers_override_placeholder(),
        hooks.steam_id_edit,
    )
    .label("Steam account override")
    .invalid(!input_valid)
    .on_submit(move |s: &mut S, _| apply_cb(s))
    .build(p, kit);

    col()
        .w_full()
        .gap(10.0)
        .padding(14.0)
        .radius(radius::SM)
        .fill(p.sunken)
        .border(1.0, p.border)
        .child(text("STEAM ACCOUNT").font(KICKER).color(p.text_subtle))
        .child(steam_account_row(
            p,
            kit,
            ui,
            resolved,
            hooks.rescan_steam,
            hooks.pick_steam_account,
        ))
        .child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .child(el().grow(1.0).min_w(0.0).child(input))
                .child(
                    el().key("settings-steam-apply").child(
                        Button::new(i18n::game_apply())
                            .variant(ButtonVariant::Outline)
                            .control_size(ControlSize::Regular)
                            .on_press(move |s: &mut S| apply_cb(s))
                            .build(kit),
                    ),
                )
                .child({
                    let mut btn = Button::new(i18n::game_reset())
                        .variant(ButtonVariant::Ghost)
                        .control_size(ControlSize::Regular)
                        .on_press(move |s: &mut S| clear_cb(s));
                    if app.tracker.player_id_override.is_none() {
                        btn = btn.state(KitState::Disabled);
                    }
                    el().key("settings-steam-clear").child(btn.build(kit))
                }),
        )
        .child(status_el)
}

fn steam_account_row<S: 'static>(
    p: &Palette,
    kit: &Kit,
    ui: &SettingsUiState,
    resolved: Option<u32>,
    rescan_cb: fn(&mut S),
    pick_cb: fn(&mut S, u32),
) -> El {
    let detected_line = ui.steam_accounts.first().map_or_else(
        || i18n::trackers_none_detected().to_owned(),
        |acc| i18n::trackers_detected(&acc.display_label()),
    );
    let mut acc_row = row().w_full().gap(8.0).center_y().child(
        row()
            .gap(8.0)
            .center_y()
            .grow(1.0)
            .min_w(0.0)
            .shrink()
            .child(icon(&icons::USER, 15.0).color(p.accent))
            .child(
                text(detected_line)
                    .font(type_::LABEL)
                    .color(p.text)
                    .shrink()
                    .truncate(),
            ),
    );
    for acc in ui.steam_accounts.iter().take(4) {
        let aid = acc.account_id;
        let selected = resolved == Some(aid);
        acc_row = acc_row.child(
            el().key(format!("steam-acc-{aid}"))
                .h(26.0)
                .px(10.0)
                .center()
                .radius(radius::SM)
                .fill(if selected { p.accent_soft } else { p.pill })
                .border(1.0, if selected { p.accent } else { p.border })
                .hover_fill(p.pill_hover)
                .child(
                    text(acc.display_label())
                        .font(MICRO_MONO)
                        .color(if selected { p.accent } else { p.text_muted }),
                )
                .on_press(move |s: &mut S| pick_cb(s, aid)),
        );
    }
    acc_row.child(
        el().key("settings-steam-rescan").child(
            Button::new(i18n::trackers_rescan())
                .variant(ButtonVariant::Ghost)
                .control_size(ControlSize::Small)
                .icon(&icons::REFRESH)
                .on_press(move |s: &mut S| rescan_cb(s))
                .build(kit),
        ),
    )
}

fn sources_docs_bar<S: 'static>(p: &Palette, kit: &Kit) -> El {
    row()
        .w_full()
        .gap(8.0)
        .center_y()
        .child(
            text(i18n::section_sources())
                .font(KICKER)
                .color(p.text_subtle),
        )
        .child(spacer())
        .child(
            Button::new(i18n::sources_guide())
                .variant(ButtonVariant::Ghost)
                .control_size(ControlSize::Small)
                .icon(&icons::EXTERNAL)
                .on_press(|_: &mut S| {
                    spawn_open_link(
                        "shiv-sources-guide",
                        SOURCES_GUIDE_URL.to_owned(),
                        Arc::new(open_system_link),
                        |_| {},
                    );
                })
                .build(kit),
        )
        .child(
            Button::new(i18n::sources_docs())
                .variant(ButtonVariant::Ghost)
                .control_size(ControlSize::Small)
                .icon(&icons::EXTERNAL)
                .on_press(|_: &mut S| {
                    spawn_open_link(
                        "shiv-sources-docs",
                        SOURCES_DOCS_URL.to_owned(),
                        Arc::new(open_system_link),
                        |_| {},
                    );
                })
                .build(kit),
        )
}

struct SourceRowSpec<S: 'static> {
    row_key: String,
    switch_key: String,
    glyph: &'static rune::Icon,
    title: String,
    subtitle: String,
    count: usize,
    enabled: bool,
    on_toggle: Box<dyn Fn(&mut S) + 'static>,
    action_slot: El,
}

fn source_list_row<S: 'static>(p: &Palette, kit: &Kit, spec: SourceRowSpec<S>) -> El {
    let switch_label = format!("Enable {}", spec.title);
    let mut info = row()
        .grow(1.0)
        .min_w(0.0)
        .shrink()
        .gap(12.0)
        .center_y()
        .child(
            el().w(30.0)
                .h(30.0)
                .center()
                .radius(6.0)
                .fill(if spec.enabled { p.accent_soft } else { p.pill })
                .border(1.0, if spec.enabled { p.accent } else { p.border })
                .child(icon(spec.glyph, 15.0).color(if spec.enabled {
                    p.accent
                } else {
                    p.text_subtle
                })),
        )
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .shrink()
                .gap(2.0)
                .child(
                    text(spec.title)
                        .font(CARD_TITLE)
                        .color(if spec.enabled { p.text } else { p.text_muted })
                        .w_full()
                        .truncate(),
                )
                .child(
                    text(spec.subtitle)
                        .font(MICRO_MONO)
                        .color(p.text_subtle)
                        .w_full()
                        .truncate(),
                ),
        );
    if !spec.enabled {
        info = info.opacity(0.65);
    }

    let toggle = spec.on_toggle;
    row()
        .key(spec.row_key)
        .w_full()
        .gap(12.0)
        .center_y()
        .padding(12.0)
        .radius(radius::SM)
        .fill(p.sunken)
        .border(1.0, p.border)
        .child(info)
        .child(
            el().w(78.0)
                .h(24.0)
                .center()
                .radius(4.0)
                .fill(p.pill)
                .border(1.0, p.border)
                .child(
                    text(i18n::mod_count(spec.count))
                        .font(MICRO_MONO)
                        .color(p.text_muted),
                ),
        )
        .child(
            el().key(spec.switch_key).child(
                Switch::new(spec.enabled)
                    .label(switch_label)
                    .hide_label()
                    .on_toggle(move |s: &mut S| toggle(s))
                    .build(kit),
            ),
        )
        .child(el().w(78.0).center().child(spec.action_slot))
}

pub(crate) fn registries_manager_body<S: 'static>(
    ui: &SettingsUiState,
    gamebanana_on: bool,
    catalog_count: usize,
    p: &Palette,
    kit: &Kit,
    hooks: SourcesHooks<S>,
) -> El {
    let gb_cb = hooks.gamebanana_enabled;
    let add_cb = hooks.add_source;
    let docs_bar = sources_docs_bar::<S>(p, kit);

    let gb_badge = el()
        .px(8.0)
        .py(3.0)
        .radius(4.0)
        .fill(p.pill)
        .border(1.0, p.border)
        .child(text("Built-in").font(MICRO_MONO).color(p.text_subtle));

    let gb_row = source_list_row(
        p,
        kit,
        SourceRowSpec {
            row_key: "src-card-gamebanana".into(),
            switch_key: "settings-gb-switch".into(),
            glyph: &icons::DATABASE,
            title: i18n::sources_gamebanana().to_owned(),
            subtitle: "api.deadlockmods.app · Official GameBanana catalog".into(),
            count: catalog_count,
            enabled: gamebanana_on,
            on_toggle: Box::new(move |s: &mut S| gb_cb(s, !gamebanana_on)),
            action_slot: gb_badge,
        },
    );

    let mut card = col().w_full().gap(10.0).child(gb_row);

    if ui.saved_sources.is_empty() {
        card = card.child(
            el().px(4.0).py(4.0).child(
                text(i18n::sources_empty())
                    .font(type_::LABEL)
                    .color(p.text_muted),
            ),
        );
    } else {
        for src in &ui.saved_sources {
            let count = ui
                .source_counts
                .get(&(src.origin.clone(), src.source_id.clone()))
                .copied()
                .unwrap_or(0);
            card = card.child(source_registry_row(p, kit, src, count, hooks));
        }
    }

    let input = InputSpec::new(
        "settings-add-source-input",
        &ui.add_source_input,
        i18n::sources_add_placeholder(),
        hooks.add_source_edit,
    )
    .on_submit(move |s: &mut S, _| add_cb(s))
    .build(p, kit);

    let mut add_btn = Button::new(if ui.add_source_busy {
        i18n::sources_adding()
    } else {
        i18n::sources_add()
    })
    .variant(ButtonVariant::Outline)
    .control_size(ControlSize::Regular)
    .on_press(move |s: &mut S| add_cb(s));
    if ui.add_source_busy {
        add_btn = add_btn.state(KitState::Disabled);
    }

    card = card
        .child(el().w_full().h(1.0).fill(p.border).my(4.0))
        .child(
            col()
                .w_full()
                .gap(8.0)
                .child(text("ADD CUSTOM SOURCE").font(KICKER).color(p.text_subtle))
                .child(
                    row()
                        .w_full()
                        .gap(8.0)
                        .center_y()
                        .child(el().grow(1.0).min_w(0.0).child(input))
                        .child(
                            el().key("settings-add-source-btn")
                                .child(add_btn.build(kit)),
                        ),
                ),
        );

    if let Some(desc) = &ui.pending_source_review {
        card = card.child(source_review_card(p, kit, desc, hooks));
    }

    if let Some(msg) = &ui.add_source_status {
        card = card.child(
            text(msg.clone())
                .font(type_::LABEL)
                .color(p.text_muted)
                .w_full()
                .wrap(),
        );
    }

    col().w_full().gap(10.0).child(docs_bar).child(card)
}

fn source_review_card<S: 'static>(
    p: &Palette,
    kit: &Kit,
    desc: &SourceDescriptor,
    hooks: SourcesHooks<S>,
) -> El {
    let confirm = hooks.confirm_add_source;
    let cancel = hooks.cancel_add_source;
    let origins = if desc.download_origins.is_empty() {
        desc.api_origins.join(", ")
    } else {
        desc.download_origins.join(", ")
    };

    col()
        .key("source-review-card")
        .w_full()
        .gap(8.0)
        .padding(12.0)
        .radius(radius::SM)
        .fill(p.surface_raised)
        .border(1.5, p.accent)
        .child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .child(text("REVIEW SOURCE").font(KICKER).color(p.accent))
                .child(text(desc.name.clone()).font(CARD_TITLE).color(p.text))
                .child(
                    text(format!("({})", desc.source_id))
                        .font(MICRO_MONO)
                        .color(p.text_muted),
                ),
        )
        .child(
            text(format!("Download & API origins: {origins}"))
                .font(MICRO_MONO)
                .color(p.text_muted)
                .w_full()
                .wrap(),
        )
        .child(
            row()
                .w_full()
                .gap(8.0)
                .child(spacer())
                .child(
                    Button::new("Cancel")
                        .variant(ButtonVariant::Ghost)
                        .control_size(ControlSize::Regular)
                        .on_press(move |s: &mut S| cancel(s))
                        .build(kit),
                )
                .child(
                    Button::new(i18n::sources_add())
                        .variant(ButtonVariant::Submit)
                        .control_size(ControlSize::Regular)
                        .on_press(move |s: &mut S| confirm(s))
                        .build(kit),
                ),
        )
}

fn source_registry_row<S: 'static>(
    p: &Palette,
    kit: &Kit,
    src: &AddedSource,
    count: usize,
    hooks: SourcesHooks<S>,
) -> El {
    let (origin, sid, enabled) = (src.origin.clone(), src.source_id.clone(), src.enabled);
    let (origin2, sid2) = (src.origin.clone(), src.source_id.clone());
    let toggle_cb = hooks.toggle_source;
    let remove_cb = hooks.remove_source;
    let remove_btn = Button::new(i18n::sources_remove())
        .variant(ButtonVariant::Ghost)
        .control_size(ControlSize::Small)
        .on_press(move |s: &mut S| remove_cb(s, origin2.clone(), sid2.clone()))
        .build(kit);

    source_list_row(
        p,
        kit,
        SourceRowSpec {
            row_key: format!("src-card-{}", src.source_id),
            switch_key: format!("src-toggle-{}", src.source_id),
            glyph: &icons::EXTERNAL,
            title: src.name.clone(),
            subtitle: src.descriptor_url.clone(),
            count,
            enabled,
            on_toggle: Box::new(move |s: &mut S| {
                toggle_cb(s, origin.clone(), sid.clone(), !enabled);
            }),
            action_slot: remove_btn,
        },
    )
}

fn runtime_card(ctx: &ViewCtx<'_>) -> El {
    let (browse_px, preview_px) = ctx.cache_counts;
    let p = ctx.p;
    col()
        .w_full()
        .gap(6.0)
        .padding(14.0)
        .radius(radius::SM)
        .fill(p.sunken)
        .border(1.0, p.border)
        .child(
            text(i18n::section_runtime())
                .font(KICKER)
                .color(p.text_subtle),
        )
        .child(
            text(i18n::runtime_summary(browse_px, preview_px))
                .font(type_::BODY.mono())
                .color(p.text_muted)
                .w_full()
                .wrap(),
        )
}
