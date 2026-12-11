//! Settings Appearance and Navigation pages built on `settings/kit.rs`.

use rune::{El, icon, row};
use shiv_core::settings::{NavLayout, StartupScreen};

use super::kit::{
    ChipTone, Segment, card, choice_popover, footnote, page, popup_button, popup_button_tx,
    section, segmented, setting_row, setting_row_leading, state_chip, switch_control,
    theme_swatch_el,
};
use super::theme_picker::{self, PickerCallbacks, TRIGGER_KEY as THEME_ANCHOR};
use super::{HiddenSection, Hooks, SettingsPopover, ViewCtx};
use crate::i18n::{self, LangPref};
use crate::icons;
use crate::theme::{ColorMode, FontChoice, ThemeId, theme_swatch};

const FONT_ANCHOR: &str = "settings-font-popup";
const LANG_ANCHOR: &str = "settings-lang-popup";
const STARTUP_ANCHOR: &str = "settings-startup-popup";

fn font_entries(ctx: &ViewCtx<'_>) -> Vec<(String, FontChoice)> {
    let omarchy_font = ctx.sys_theme.omarchy.and_then(|o| o.font.as_deref());
    FontChoice::ALL
        .into_iter()
        .map(|choice| {
            let label = if choice == FontChoice::System
                && let Some(name) = omarchy_font
            {
                format!("{} ({name})", i18n::font_name(choice))
            } else {
                i18n::font_name(choice).to_owned()
            };
            (label, choice)
        })
        .collect()
}

fn lang_entries() -> Vec<(String, LangPref)> {
    let mut entries = vec![(i18n::lang_auto_label().to_owned(), LangPref::Auto)];
    for loc in i18n::locales() {
        let suffix = loc.tag().to_ascii_uppercase();
        entries.push((
            format!("{} ({suffix})", loc.label()),
            LangPref::Fixed(loc.id()),
        ));
    }
    entries
}

fn push_appearance_popover<S: 'static>(
    ctx: &ViewCtx<'_>,
    hooks: &Hooks<S>,
    fonts: &[(String, FontChoice)],
    select_layer: &mut Vec<El>,
) {
    let (p, kit) = (ctx.p, ctx.kit);
    if let Some(pop) = theme_picker::popover(
        &ctx.ui.theme_picker,
        ctx.prefs.theme,
        ctx.prefs.mode,
        ctx.sys_theme,
        ctx.window_size,
        p,
        kit,
        PickerCallbacks {
            edit_query: hooks.theme_query_edit,
            query_changed: hooks.theme_query_changed,
            clear_query: hooks.theme_clear_query,
            hover_theme: hooks.theme_hover,
            commit_theme: hooks.theme_commit,
            close: hooks.close_theme_picker,
        },
    ) {
        select_layer.push(pop);
        return;
    }
    if ctx.ui.open_popover == Some(SettingsPopover::Font) {
        let on_font = hooks.font;
        select_layer.push(choice_popover(
            "settings-font-popover",
            FONT_ANCHOR,
            244.0,
            ctx.window_size,
            p,
            kit,
            fonts,
            &ctx.prefs.font,
            move |s: &mut S, choice, tx| on_font(s, choice, tx),
            hooks.close_popover,
        ));
    }
}

fn push_general_popover<S: 'static>(
    ctx: &ViewCtx<'_>,
    hooks: &Hooks<S>,
    langs: &[(String, LangPref)],
    startup_entries: &[(String, StartupScreen)],
    effective_startup: StartupScreen,
    select_layer: &mut Vec<El>,
) {
    let (p, kit) = (ctx.p, ctx.kit);
    match ctx.ui.open_popover {
        Some(SettingsPopover::Language) => {
            let on_lang = hooks.lang;
            select_layer.push(choice_popover(
                "settings-lang-popover",
                LANG_ANCHOR,
                252.0,
                ctx.window_size,
                p,
                kit,
                langs,
                &ctx.prefs.lang,
                move |s: &mut S, pref, _| on_lang(s, pref),
                hooks.close_popover,
            ));
        }
        Some(SettingsPopover::StartupScreen) => {
            let on_startup = hooks.startup_screen;
            select_layer.push(choice_popover(
                "settings-startup-popover",
                STARTUP_ANCHOR,
                232.0,
                ctx.window_size,
                p,
                kit,
                startup_entries,
                &effective_startup,
                move |s: &mut S, scr, _| on_startup(s, scr),
                hooks.close_popover,
            ));
        }
        _ => {}
    }
}

fn theme_control<S: 'static>(ctx: &ViewCtx<'_>, hooks: &Hooks<S>) -> El {
    let p = ctx.p;
    let shown_theme = ctx
        .ui
        .theme_picker
        .preview_theme()
        .unwrap_or(ctx.prefs.theme);
    let active_swatch = theme_swatch(shown_theme, ctx.prefs.mode, &ctx.sys_theme);
    let mut ctrl = row().gap(8.0).center_y();
    if shown_theme == ThemeId::System
        && let Some(name) = ctx
            .sys_theme
            .omarchy
            .and_then(|o| o.name.as_deref())
            .filter(|n| !n.is_empty())
    {
        ctrl = ctrl.child(state_chip(
            "settings-omarchy-active",
            &i18n::settings_omarchy_active(name),
            ChipTone::Good,
            p,
        ));
    }
    ctrl.child(popup_button_tx(
        THEME_ANCHOR,
        i18n::theme_name(shown_theme),
        Some(theme_swatch_el(p, active_swatch)),
        p,
        hooks.toggle_theme_picker,
    ))
}

pub(super) fn appearance_page<S: 'static>(
    ctx: &ViewCtx<'_>,
    hooks: &Hooks<S>,
    select_layer: &mut Vec<El>,
) -> El {
    let p = ctx.p;
    let mode_segments: Vec<Segment<'static>> = ColorMode::ALL
        .into_iter()
        .map(|m| Segment::new(i18n::mode_name(m)))
        .collect();
    let mode_idx = ColorMode::ALL
        .iter()
        .position(|&m| m == ctx.prefs.mode)
        .unwrap_or(0);
    let on_mode = hooks.mode;
    let mode_control = segmented(
        "settings-modes",
        84.0,
        &mode_segments,
        Some(mode_idx),
        p,
        ctx.kit,
        move |s: &mut S, idx, tx| {
            if let Some(&m) = ColorMode::ALL.get(idx) {
                on_mode(s, m, tx);
            }
        },
    );

    let toggle_pop = hooks.toggle_popover;
    let fonts = font_entries(ctx);
    let current_font_label = fonts
        .iter()
        .find(|(_, c)| *c == ctx.prefs.font)
        .map_or_else(
            || i18n::font_name(FontChoice::System).to_owned(),
            |(l, _)| l.clone(),
        );
    let font_control = popup_button(
        FONT_ANCHOR,
        &current_font_label,
        None,
        p,
        move |s: &mut S| toggle_pop(s, SettingsPopover::Font),
    );

    push_appearance_popover(ctx, hooks, &fonts, select_layer);

    page([
        section(
            i18n::settings_label_theme_colors(),
            [card(
                [
                    setting_row(
                        i18n::settings_label_color_mode(),
                        i18n::settings_label_color_mode_desc(),
                        mode_control,
                        p,
                    ),
                    setting_row(
                        i18n::settings_label_theme(),
                        i18n::theme_desc(ctx.prefs.theme),
                        theme_control(ctx, hooks),
                        p,
                    ),
                ],
                p,
            )],
            p,
        ),
        section(
            i18n::settings_label_typography_only(),
            [card(
                [setting_row(
                    i18n::settings_label_font(),
                    i18n::settings_label_font_desc(),
                    font_control,
                    p,
                )],
                p,
            )],
            p,
        ),
    ])
}

fn startup_language_section<S: 'static>(
    ctx: &ViewCtx<'_>,
    hooks: &Hooks<S>,
    select_layer: &mut Vec<El>,
) -> El {
    let (p, kit, app) = (ctx.p, ctx.kit, ctx.app);
    let toggle_pop = hooks.toggle_popover;

    let langs = lang_entries();
    let current_lang_label = langs
        .iter()
        .find(|(_, pref)| *pref == ctx.prefs.lang)
        .map_or_else(|| i18n::lang_auto_label().to_owned(), |(l, _)| l.clone());
    let lang_control = popup_button(
        LANG_ANCHOR,
        &current_lang_label,
        None,
        p,
        move |s: &mut S| toggle_pop(s, SettingsPopover::Language),
    );

    let visible = app.visible_startup_screens();
    let effective = app.effective_startup_screen();
    let startup_entries: Vec<(String, StartupScreen)> = visible
        .iter()
        .copied()
        .map(|scr| (startup_screen_label(scr).to_owned(), scr))
        .collect();
    let startup_control = popup_button(
        STARTUP_ANCHOR,
        startup_screen_label(effective),
        None,
        p,
        move |s: &mut S| toggle_pop(s, SettingsPopover::StartupScreen),
    );

    let on_nsfw = hooks.show_nsfw_default;
    let nsfw_default = app.show_nsfw_by_default;
    let nsfw_control = switch_control(
        "settings-startup-nsfw",
        nsfw_default,
        i18n::settings_startup_nsfw_default(),
        false,
        kit,
        move |s: &mut S| on_nsfw(s, !nsfw_default),
    );

    push_general_popover(
        ctx,
        hooks,
        &langs,
        &startup_entries,
        effective,
        select_layer,
    );

    section(
        i18n::settings_label_startup_language(),
        [card(
            [
                setting_row(
                    i18n::settings_label_language(),
                    i18n::settings_label_language_desc(),
                    lang_control,
                    p,
                ),
                setting_row(
                    i18n::settings_startup_screen(),
                    i18n::settings_startup_screen_desc(),
                    startup_control,
                    p,
                ),
                setting_row(
                    i18n::settings_startup_nsfw_default(),
                    i18n::settings_startup_nsfw_desc(),
                    nsfw_control,
                    p,
                ),
            ],
            p,
        )],
        p,
    )
}

pub(super) fn general_page<S: 'static>(
    ctx: &ViewCtx<'_>,
    hooks: &Hooks<S>,
    select_layer: &mut Vec<El>,
) -> El {
    let (p, kit, app, prefs) = (ctx.p, ctx.kit, ctx.app, ctx.prefs);
    let nav_segments = [
        Segment::new(i18n::nav_layout_name(NavLayout::Sidebar)).icon(&icons::SIDEBAR_LAYOUT),
        Segment::new(i18n::nav_layout_name(NavLayout::TopBar)).icon(&icons::TOPBAR_LAYOUT),
    ];
    let nav_idx = NavLayout::ALL
        .iter()
        .position(|&l| l == app.nav_layout)
        .unwrap_or(0);
    let on_nav = hooks.nav_layout;
    let nav_control = segmented(
        "settings-nav-layout",
        112.0,
        &nav_segments,
        Some(nav_idx),
        p,
        kit,
        move |s: &mut S, idx, _| {
            if let Some(&layout) = NavLayout::ALL.get(idx) {
                on_nav(s, layout);
            }
        },
    );

    let on_compact = hooks.toggle_compact;
    let compact_control = switch_control(
        "settings-compact-rail",
        prefs.sidebar_collapsed,
        i18n::compact_rail_label(),
        app.nav_layout != NavLayout::Sidebar,
        kit,
        move |s: &mut S| on_compact(s),
    );

    page([
        startup_language_section(ctx, hooks, select_layer),
        section(
            i18n::settings_nav_navigation(),
            [card(
                [
                    setting_row(
                        i18n::settings_label_layout(),
                        i18n::settings_label_nav_layout_desc(),
                        nav_control,
                        p,
                    ),
                    setting_row(
                        i18n::compact_rail_label(),
                        i18n::settings_label_compact_rail_desc(),
                        compact_control,
                        p,
                    ),
                ],
                p,
            )],
            p,
        ),
        section(
            i18n::settings_label_visible_sections(),
            [
                card(visible_section_rows(ctx, hooks), p),
                footnote(i18n::visibility_hint(), p),
            ],
            p,
        ),
    ])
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

fn visible_section_rows<S: 'static>(ctx: &ViewCtx<'_>, hooks: &Hooks<S>) -> Vec<El> {
    let (p, kit, app) = (ctx.p, ctx.kit, ctx.app);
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

    items
        .into_iter()
        .map(|(key, sec, glyph, label, shown)| {
            let lead = icon(glyph, 15.0).color(if shown { p.accent } else { p.text_subtle });
            let sw = switch_control(key, shown, label, false, kit, move |s: &mut S| {
                on_toggle(s, sec, !shown);
            });
            setting_row_leading(lead, label, "", sw, p)
        })
        .collect()
}
