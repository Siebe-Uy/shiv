//! Settings Appearance, Theme, Language, Startup Screen, Navigation Layout, and Visibility cards.

use rune::tok::{radius, type_};
use rune::{Cursor, El, ScrollSpec, col, el, icon, row, spacer, text};
use rune_kit::{
    Button, ButtonVariant, ControlSize, ScrollBar as _, SegmentedControl, Select, SelectAppearance,
    State as KitState, Switch,
};
use shiv_core::settings::{NavLayout, StartupScreen};
use shiv_core::steam_user::TrackerSite;

use super::{CARD_TITLE, HiddenSection, Hooks, KICKER, MICRO_MONO, ViewCtx};
use crate::i18n::{self, LangPref};
use crate::icons;
use crate::theme::{
    ColorMode, FontChoice, Palette, ThemeId, ThemeSwatch, resolve_palette, theme_swatch,
};
use crate::ui_kit::{self, InputSpec};

pub(super) fn appearance_card<S: 'static>(
    ctx: &ViewCtx<'_>,
    hooks: &Hooks<S>,
    select_layer: &mut Vec<El>,
) -> El {
    let p = ctx.p;
    let wide_header = ctx.stage_width >= 1040.0;
    let mode = mode_section(ctx, hooks);
    let font = font_section(ctx, hooks, select_layer);
    let lang = language_section(ctx, hooks, select_layer);
    let top_row = if wide_header {
        row()
            .w_full()
            .gap(14.0)
            .center_y()
            .child(mode)
            .child(spacer())
            .child(font)
            .child(lang)
    } else {
        col()
            .w_full()
            .gap(12.0)
            .child(mode)
            .child(row().w_full().gap(12.0).center_y().child(font).child(lang))
    };

    col()
        .key("settings-appearance")
        .w_full()
        .gap(10.0)
        .child(
            text(i18n::settings_section_appearance_language())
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

pub(super) fn navigation_visibility_card<S: 'static>(
    ctx: &ViewCtx<'_>,
    hooks: &Hooks<S>,
    select_layer: &mut Vec<El>,
) -> El {
    let p = ctx.p;
    col()
        .key("settings-appearance-visibility")
        .w_full()
        .gap(10.0)
        .child(
            text(i18n::settings_section_nav_visibility())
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

fn mode_section<S: 'static>(ctx: &ViewCtx<'_>, hooks: &Hooks<S>) -> El {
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

fn swatch_view(p: &Palette, s: ThemeSwatch) -> El {
    row()
        .size(60.0, 12.0)
        .radius(3.0)
        .border(1.0, p.border_strong)
        .border_layout()
        .clip_rounded(3.0)
        .child(
            el().w(13.0)
                .h_full()
                .fill(s.sidebar)
                .border_sides([0.0, 1.0, 0.0, 0.0], p.border),
        )
        .child(el().grow(1.0).h_full().fill(s.stage))
        .child(el().w(8.0).h_full().fill(s.surface))
        .child(el().w(6.0).h_full().fill(s.primary))
        .child(el().w(4.0).h_full().fill(s.accent))
}

fn active_theme_banner(ctx: &ViewCtx<'_>) -> El {
    let p = ctx.p;
    let active = ctx.prefs.theme;
    let active_pal = resolve_palette(active, ctx.prefs.mode, &ctx.sys_theme);
    let active_swatch = theme_swatch(active, ctx.prefs.mode, &ctx.sys_theme);

    let mut title_row = row().w_full().gap(8.0).center_y().child(
        text(i18n::theme_name(active))
            .font(CARD_TITLE)
            .color(p.text)
            .shrink()
            .truncate(),
    );
    if active == ThemeId::System
        && let Some(name) = ctx
            .sys_theme
            .omarchy
            .and_then(|o| o.name.as_deref())
            .filter(|n| !n.is_empty())
    {
        title_row = title_row.child(
            el().px(6.0)
                .py(2.0)
                .radius(4.0)
                .fill(p.accent_soft)
                .border(1.0, p.accent.alpha(0.35))
                .child(
                    text(i18n::settings_omarchy_active(name))
                        .font(MICRO_MONO)
                        .color(p.accent)
                        .shrink()
                        .truncate(),
                ),
        );
    }
    title_row = title_row
        .child(spacer())
        .child(swatch_view(p, active_swatch));

    row()
        .key("settings-active-theme")
        .w_full()
        .gap(12.0)
        .center_y()
        .padding(12.0)
        .radius(radius::MD)
        .fill(p.surface_raised)
        .border(1.0, p.accent.alpha(0.55))
        .child(icons::shiv_logo(&active_pal, 28.0))
        .child(
            col().grow(1.0).min_w(0.0).gap(3.0).child(title_row).child(
                text(i18n::theme_desc(active))
                    .font(type_::LABEL)
                    .color(p.text_muted)
                    .w_full()
                    .wrap(),
            ),
        )
}

fn theme_option<S: 'static>(t: ThemeId, ctx: &ViewCtx<'_>, on_theme: fn(&mut S, ThemeId)) -> El {
    let p = ctx.p;
    let active = t == ctx.prefs.theme;
    let swatch = theme_swatch(t, ctx.prefs.mode, &ctx.sys_theme);
    row()
        .key(format!("theme-{}", t.id()))
        .grow(1.0)
        .min_w(0.0)
        .shrink()
        .gap(8.0)
        .px(10.0)
        .py(8.0)
        .center_y()
        .cursor(Cursor::Pointer)
        .radius(radius::SM)
        .fill(if active { p.surface_raised } else { p.sunken })
        .border(
            if active { 1.5 } else { 1.0 },
            if active { p.accent } else { p.border },
        )
        .hover_fill(p.surface_raised)
        .press_scale(0.99)
        .child(
            text(i18n::theme_name(t))
                .font(type_::LABEL)
                .color(if active { p.text } else { p.text_muted })
                .grow(1.0)
                .min_w(0.0)
                .shrink()
                .truncate(),
        )
        .child(swatch_view(p, swatch))
        .on_press(move |s: &mut S| on_theme(s, t))
}

fn theme_section<S: 'static>(ctx: &ViewCtx<'_>, hooks: &Hooks<S>) -> El {
    let (p, kit, ui) = (ctx.p, ctx.kit, ctx.ui);
    let query = ui.theme_filter.text.trim().to_ascii_lowercase();
    let filtered: Vec<ThemeId> = ThemeId::all_themes()
        .filter(|&t| {
            query.is_empty()
                || i18n::theme_name(t).to_ascii_lowercase().contains(&query)
                || t.id().contains(&query)
        })
        .collect();

    let clear_cb = hooks.clear_theme_filter;
    let search_input = InputSpec::new(
        "settings-theme-filter",
        &ui.theme_filter,
        i18n::theme_search_placeholder(),
        hooks.theme_filter_edit,
    )
    .label(i18n::section_theme())
    .build(p, kit);

    let mut filter_row = row().w_full().gap(8.0).center_y().child(search_input);
    if !query.is_empty() {
        filter_row = filter_row.child(
            el().key("settings-theme-filter-clear").child(
                Button::new(i18n::browse_clear_all())
                    .variant(ButtonVariant::Ghost)
                    .control_size(ControlSize::Small)
                    .on_press(move |s: &mut S| clear_cb(s))
                    .build(kit),
            ),
        );
    }

    let cols = if ctx.stage_width >= 1000.0 { 3 } else { 2 };
    let mut grid = col().w_full().gap(6.0).pr(10.0);
    for chunk in filtered.chunks(cols) {
        let mut r = row().w_full().gap(6.0);
        for &t in chunk {
            r = r.child(theme_option(t, ctx, hooks.theme));
        }
        for _ in chunk.len()..cols {
            r = r.child(el().grow(1.0).min_w(0.0));
        }
        grid = grid.child(r);
    }

    let picker_list = el()
        .key("settings-theme-list")
        .w_full()
        .h(256.0)
        .padding(8.0)
        .radius(radius::SM)
        .fill(p.bg)
        .border(1.0, p.border)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .child(grid)
        .scroll_bar_styled(ui_kit::scrollbar_style(p, kit));

    col()
        .w_full()
        .gap(10.0)
        .child(
            text(i18n::section_theme())
                .font(KICKER)
                .color(p.text_subtle),
        )
        .child(active_theme_banner(ctx))
        .child(filter_row)
        .child(picker_list)
}

fn font_section<S: 'static>(ctx: &ViewCtx<'_>, hooks: &Hooks<S>, select_layer: &mut Vec<El>) -> El {
    let (p, kit, ui, pref) = (ctx.p, ctx.kit, ctx.ui, ctx.prefs.font);
    let on_font = hooks.font;
    let on_toggle_dd = hooks.toggle_font_dropdown;
    let on_close_dd = hooks.close_font_dropdown;

    let omarchy_font = ctx.sys_theme.omarchy.and_then(|o| o.font.as_deref());
    let entries: Vec<(String, FontChoice)> = FontChoice::ALL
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
        .collect();
    let current_label = entries.iter().find(|(_, c)| *c == pref).map_or_else(
        || i18n::font_name(FontChoice::System).to_owned(),
        |(l, _)| l.clone(),
    );
    let labels: Vec<&str> = entries.iter().map(|(l, _)| l.as_str()).collect();

    let font_select = Select::new("settings-font-select-dd", &labels)
        .appearance(SelectAppearance::Field)
        .width(210.0)
        .current(Some(current_label.as_str()))
        .label(i18n::section_font())
        .open(ui.font_dropdown_open)
        .on_toggle(move |s: &mut S| on_toggle_dd(s))
        .on_close(move |s: &mut S| on_close_dd(s))
        .on_choose(move |s: &mut S, val: &str, tx| {
            on_close_dd(s);
            if let Some((_, next_font)) = entries.iter().find(|(l, _)| l == val) {
                on_font(s, *next_font, tx);
            }
        })
        .build(kit, select_layer);

    col()
        .gap(8.0)
        .child(text(i18n::section_font()).font(KICKER).color(p.text_subtle))
        .child(el().key("settings-font-select").child(font_select))
}

fn language_section<S: 'static>(
    ctx: &ViewCtx<'_>,
    hooks: &Hooks<S>,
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
    hooks: &Hooks<S>,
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

fn nav_layout_section<S: 'static>(ctx: &ViewCtx<'_>, hooks: &Hooks<S>) -> El {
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
    row()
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
                p.border.alpha(0.7)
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
        .on_press(move |s: &mut S| on_toggle(s, section, !shown))
}

fn tracker_chip<S: 'static>(
    site: TrackerSite,
    on: bool,
    master_hidden: bool,
    p: &Palette,
    toggle_site: fn(&mut S, TrackerSite, bool),
) -> El {
    let active = on && !master_hidden;
    row()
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
                p.border.alpha(0.7)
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
        .on_press(move |s: &mut S| toggle_site(s, site, !on))
}

fn section_chips_grid<S: 'static>(ctx: &ViewCtx<'_>, hooks: &Hooks<S>) -> El {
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

fn tracker_chips_grid<S: 'static>(ctx: &ViewCtx<'_>, hooks: &Hooks<S>) -> El {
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

pub(super) fn visibility_section<S: 'static>(ctx: &ViewCtx<'_>, hooks: &Hooks<S>) -> El {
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
