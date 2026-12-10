//! DMM-aligned Browse catalog header (source select, content-type tabs, toolbar, popovers,
//! active filter chips) and virtualized Grid / List scroll body.

use std::sync::Arc;
use std::sync::atomic::Ordering;

use rune::tok::{radius, type_};
use rune::{
    Cursor, El, GrowthSpec, Pixels, ScrollPos, ScrollSpec, SurfaceFit, Tx, col, el, icon, row,
    spacer, text,
};
use rune_kit::{
    Button, ButtonVariant, ControlSize, IconButton, IconButtonVariant, Kit, Placement, Popover,
    ScrollBar, SegmentedControl, Select, SelectAppearance, Switch,
};
use shiv_app::format::fmt_count;
use shiv_app::source_filter::SourceKey;

pub(super) use super::cards::install_control;
use super::cards::{GRID_ROW_PITCH, LIST_ROW_PITCH};
use super::{
    BrowseContentTab, BrowseMenu, BrowseState, BrowseViewMode, FilterMode, HERO_NONE, Hooks,
    LoadStatus, SORTS,
};
use crate::i18n;
use crate::icons;
use crate::theme::Palette;
use crate::ui_kit::{self, MICRO_MONO, PAGE_TITLE};

fn filter_trigger_button<S: 'static>(
    key: &'static str,
    leading: &'static rune::Icon,
    label: String,
    active: bool,
    open: bool,
    p: &Palette,
    on_press: impl Fn(&mut S) + 'static,
) -> El {
    let highlighted = active || open;
    let fg = if highlighted { p.accent } else { p.text };
    let border = if highlighted {
        p.accent
    } else {
        p.border_strong
    };
    let fill = if highlighted {
        p.accent_soft
    } else if p.is_dark {
        p.sunken
    } else {
        p.surface
    };

    el().key(key)
        .h(36.0)
        .px(10.0)
        .max_w(210.0)
        .cursor(Cursor::Pointer)
        .radius(radius::SM)
        .fill(fill)
        .border(1.0, border)
        .hover_fill(if highlighted {
            p.accent_soft
        } else {
            p.pill_hover
        })
        .child(
            row()
                .gap(6.0)
                .center_y()
                .child(icon(leading, 14.0).color(if highlighted { p.accent } else { p.text_muted }))
                .child(text(label).font(type_::LABEL).color(fg).shrink().truncate())
                .child(icon(&icons::CHEVRON_DOWN, 12.0).color(p.text_muted)),
        )
        .on_press(on_press)
}

fn source_selector<S: 'static>(
    state: &BrowseState,
    p: &Palette,
    kit: &Kit,
    hooks: Hooks<S>,
    overlay_layer: &mut Vec<El>,
) -> El {
    let write = hooks.write;
    let select_source = hooks.select_source;
    let opts = &state.cached_source_options;
    let mut entries: Vec<(SourceKey, String)> = Vec::with_capacity(opts.keys.len());
    for (key, fallback_label) in opts.keys.iter().zip(opts.labels.iter()) {
        let label = match key {
            SourceKey::All => format!(
                "{} ({})",
                i18n::source_all(),
                fmt_count(state.cached_source_total as u64)
            ),
            SourceKey::Catalog => format!(
                "{} ({})",
                i18n::source_gamebanana(),
                fmt_count(state.bundle.catalog_len as u64)
            ),
            SourceKey::Added { .. } => fallback_label.clone(),
        };
        entries.push((key.clone(), label));
    }

    let current_label = entries
        .iter()
        .find(|(k, _)| *k == state.active_source)
        .map_or_else(|| i18n::source_all().to_owned(), |(_, lbl)| lbl.clone());
    let labels: Vec<&str> = entries.iter().map(|(_, lbl)| lbl.as_str()).collect();

    let sel = Select::new("browse-source-select", &labels)
        .appearance(SelectAppearance::Field)
        .width(210.0)
        .menu_width(250.0)
        .current(Some(current_label.as_str()))
        .label(i18n::source_all())
        .open(state.open_menu == Some(BrowseMenu::Source))
        .on_toggle(move |s: &mut S| write(s).toggle_menu(BrowseMenu::Source))
        .on_close(move |s: &mut S| write(s).close_menus())
        .on_choose(move |s: &mut S, val: &str, tx| {
            write(s).close_menus();
            if let Some((key, _)) = entries.iter().find(|(_, lbl)| lbl == val) {
                select_source(s, key.clone());
                tx.scroll_to_y("browse-scroll", 0.0);
            }
        })
        .build(kit, overlay_layer);

    let manage_btn = IconButton::new(&icons::SETTINGS)
        .variant(IconButtonVariant::Neutral)
        .control_size(ControlSize::Regular)
        .label(i18n::browse_manage_registries())
        .help(i18n::browse_manage_registries())
        .on_press(move |s: &mut S| {
            let st = write(s);
            st.close_menus();
            st.registries_modal_open = true;
        })
        .build(kit)
        .key("manage-registries");

    row()
        .gap(8.0)
        .center_y()
        .child(el().key("browse-source-wrap").child(sel))
        .child(manage_btn)
        .child(el().w(1.0).h(0.0).fill(p.bg.alpha(0.0)))
}

fn content_tabs_row<S: 'static>(
    state: &BrowseState,
    p: &Palette,
    write: fn(&mut S) -> &mut BrowseState,
) -> El {
    let tabs = [
        (
            "tab-all",
            BrowseContentTab::All,
            &icons::BROWSE,
            i18n::browse_tab_all(),
        ),
        (
            "tab-mods",
            BrowseContentTab::Mods,
            &icons::CUBE,
            i18n::browse_tab_mods(),
        ),
        (
            "tab-sounds",
            BrowseContentTab::Sounds,
            &icons::MUSIC,
            i18n::browse_tab_sounds(),
        ),
        (
            "tab-maps",
            BrowseContentTab::Maps,
            &icons::MAP,
            i18n::browse_tab_maps(),
        ),
    ];

    let mut strip = row().key("browse-tabs").w_full().gap(4.0).center_y();
    for (key, tab, glyph, label) in tabs {
        let active = state.content_tab == tab;
        strip = strip.child(
            col()
                .key(key)
                .cursor(Cursor::Pointer)
                .px(10.0)
                .pt(6.0)
                .gap(6.0)
                .radius(radius::SM)
                .hover_fill(p.surface)
                .child(
                    row()
                        .gap(6.0)
                        .center_y()
                        .child(icon(glyph, 14.0).color(if active {
                            p.accent
                        } else {
                            p.text_muted
                        }))
                        .child(text(label).font(type_::LABEL).color(if active {
                            p.text
                        } else {
                            p.text_muted
                        })),
                )
                .child(el().w_full().h(2.0).radius(1.0).fill(if active {
                    p.accent
                } else {
                    p.bg.alpha(0.0)
                }))
                .on_press(move |s: &mut S, tx: &mut Tx| {
                    write(s).set_content_tab(tab);
                    tx.scroll_to_y("browse-scroll", 0.0);
                }),
        );
    }

    col()
        .w_full()
        .child(strip)
        .child(el().w_full().h(1.0).fill(p.border))
}

fn hero_head_icon(key: impl Into<String>, edge: f32, pixels: Option<&Pixels>, p: &Palette) -> El {
    let mut box_el = el()
        .key(key.into())
        .size(edge, edge)
        .clip_rounded(radius::SM);
    if let Some(px) = pixels {
        box_el = box_el.pixels_fit(px, SurfaceFit::Fit);
    } else {
        box_el = box_el.fill(p.sunken).border(1.0, p.border);
    }
    box_el
}

fn check_row_with_leading<S: 'static>(
    key: String,
    leading: Option<El>,
    label: String,
    count: usize,
    selected: bool,
    p: &Palette,
    on_press: impl Fn(&mut S, &mut rune::Tx) + 'static,
) -> El {
    let mut checkbox = el()
        .size(15.0, 15.0)
        .center()
        .radius(3.0)
        .fill(if selected { p.accent } else { p.bg })
        .border(1.0, if selected { p.accent } else { p.border_strong });
    if selected {
        checkbox = checkbox.child(icon(&icons::CHECK, 10.0).color(p.accent_fg));
    }

    let mut r = row()
        .key(key)
        .w_full()
        .h(30.0)
        .px(8.0)
        .gap(8.0)
        .center_y()
        .cursor(Cursor::Pointer)
        .radius(radius::SM)
        .fill(if selected {
            p.accent_soft
        } else {
            p.bg.alpha(0.0)
        })
        .hover_fill(p.pill_hover)
        .child(checkbox);
    if let Some(icon_el) = leading {
        r = r.child(icon_el);
    }
    r.child(
        text(label)
            .font(type_::LABEL)
            .color(if selected { p.text } else { p.text_muted })
            .grow(1.0)
            .min_w(0.0)
            .shrink()
            .truncate(),
    )
    .child(
        text(fmt_count(count as u64))
            .font(MICRO_MONO)
            .color(p.text_subtle),
    )
    .on_press(on_press)
}

fn check_row<S: 'static>(
    key: String,
    label: String,
    count: usize,
    selected: bool,
    p: &Palette,
    on_press: impl Fn(&mut S, &mut rune::Tx) + 'static,
) -> El {
    check_row_with_leading(key, None, label, count, selected, p, on_press)
}

fn hero_display_name(raw: &str) -> &str {
    if raw == HERO_NONE {
        i18n::browse_hero_general()
    } else {
        raw
    }
}

fn hero_popover_rows<S: 'static>(
    state: &BrowseState,
    p: &Palette,
    write: fn(&mut S) -> &mut BrowseState,
) -> El {
    let needle = state.hero_search.text.trim().to_ascii_lowercase();
    let mut rows_col = col().w_full().gap(2.0);
    let mut shown = 0_usize;
    for (hero, count) in &state.hero_counts {
        let display = hero_display_name(hero);
        if !needle.is_empty()
            && !display.to_ascii_lowercase().contains(&needle)
            && !hero.to_ascii_lowercase().contains(&needle)
        {
            continue;
        }
        shown += 1;
        let selected = state.selected_heroes.contains(hero);
        let hero_owned = hero.clone();
        let leading = if hero != HERO_NONE
            && let Some((px, url)) = state.hero_icon_for_name(hero)
        {
            if px.is_none() {
                state.hero_icons.request(url);
            }
            Some(hero_head_icon(format!("hero-opt-icon-{hero}"), 20.0, px, p))
        } else {
            None
        };
        rows_col = rows_col.child(check_row_with_leading(
            format!("hero-opt-{hero}"),
            leading,
            display.to_owned(),
            *count,
            selected,
            p,
            move |s: &mut S, tx| {
                write(s).toggle_hero(&hero_owned);
                tx.scroll_to_y("browse-scroll", 0.0);
            },
        ));
    }
    if shown == 0 {
        rows_col = rows_col.child(
            el().w_full().py(16.0).center().child(
                text(i18n::browse_no_heroes_found())
                    .font(type_::LABEL)
                    .color(p.text_muted),
            ),
        );
    }
    rows_col
}

fn hero_popover_trigger<S: 'static>(
    state: &BrowseState,
    label: String,
    active: bool,
    open: bool,
    p: &Palette,
    write: fn(&mut S) -> &mut BrowseState,
) -> El {
    let selected_heads: Vec<(&str, &Pixels)> = state
        .selected_heroes
        .iter()
        .filter(|h| h.as_str() != HERO_NONE)
        .take(3)
        .filter_map(|h| {
            let (px, url) = state.hero_icon_for_name(h)?;
            if px.is_none() {
                state.hero_icons.request(url);
            }
            px.map(|p| (h.as_str(), p))
        })
        .collect();
    if selected_heads.is_empty() {
        return filter_trigger_button(
            "browse-hero-btn",
            &icons::USER,
            label,
            active,
            open,
            p,
            move |s: &mut S| write(s).toggle_menu(BrowseMenu::Hero),
        );
    }

    let mut content = row().gap(6.0).center_y();
    for (hero, px) in selected_heads {
        content = content.child(hero_head_icon(
            format!("browse-hero-trigger-icon-{hero}"),
            18.0,
            Some(px),
            p,
        ));
    }
    content = content
        .child(
            text(label)
                .font(type_::LABEL)
                .color(p.accent)
                .shrink()
                .truncate(),
        )
        .child(icon(&icons::CHEVRON_DOWN, 12.0).color(p.text_muted));
    el().key("browse-hero-btn")
        .h(36.0)
        .px(10.0)
        .max_w(230.0)
        .cursor(Cursor::Pointer)
        .radius(radius::SM)
        .fill(p.accent_soft)
        .border(1.0, p.accent)
        .hover_fill(p.accent_soft)
        .child(content)
        .on_press(move |s: &mut S| write(s).toggle_menu(BrowseMenu::Hero))
}

fn hero_popover<S: 'static>(
    state: &BrowseState,
    p: &Palette,
    kit: &Kit,
    hooks: Hooks<S>,
    overlay_layer: &mut Vec<El>,
) -> El {
    let write = hooks.write;
    let label = match state.selected_heroes.len() {
        0 => i18n::browse_all_heroes().to_owned(),
        1 => state.selected_heroes.iter().next().map_or_else(
            || i18n::browse_all_heroes().to_owned(),
            |h| hero_display_name(h).to_owned(),
        ),
        n => i18n::browse_hero_count(n),
    };
    let active = !state.selected_heroes.is_empty();
    let open = state.open_menu == Some(BrowseMenu::Hero);
    let trigger = hero_popover_trigger(state, label, active, open, p, write);

    let search_input = ui_kit::InputSpec::new(
        "browse-hero-search",
        &state.hero_search,
        i18n::browse_search_heroes(),
        hooks.edit_hero_search,
    )
    .leading(&icons::SEARCH)
    .clear_button(true)
    .height(32.0)
    .on_clear(move |s: &mut S, _| write(s).hero_search.text.clear())
    .build(p, kit);

    let mut body = col()
        .w(260.0)
        .padding(8.0)
        .gap(6.0)
        .child(search_input)
        .child(
            col()
                .key("hero-checklist-scroll")
                .w_full()
                .max_h(260.0)
                .shrink()
                .min_h(0.0)
                .scroll(ScrollSpec::default())
                .child(hero_popover_rows(state, p, write).pr(8.0))
                .scroll_bar_styled(ui_kit::scrollbar_style(p, kit)),
        );

    if active {
        body = body.child(el().w_full().h(1.0).fill(p.border)).child(
            el().key("hero-clear-all").w_full().child(
                Button::new(i18n::browse_clear_all())
                    .variant(ButtonVariant::Ghost)
                    .control_size(ControlSize::Small)
                    .on_press(move |s: &mut S, tx: &mut Tx| {
                        write(s).clear_heroes();
                        tx.scroll_to_y("browse-scroll", 0.0);
                    })
                    .build(kit),
            ),
        );
    }

    Popover::new("browse-hero-pop")
        .trigger(trigger)
        .label(i18n::browse_all_heroes())
        .placement(Placement::BottomStart)
        .padding(0.0)
        .open(open)
        .on_close(move |s: &mut S| write(s).close_menus())
        .child(body)
        .build(kit, overlay_layer)
}

fn category_popover_rows<S: 'static>(
    state: &BrowseState,
    p: &Palette,
    write: fn(&mut S) -> &mut BrowseState,
) -> El {
    let needle = state.category_search.text.trim().to_ascii_lowercase();
    let mut rows_col = col().w_full().gap(2.0);
    let mut shown = 0_usize;
    for &(cat, count) in &state.category_counts {
        let lbl = cat.label();
        if !needle.is_empty() && !lbl.to_ascii_lowercase().contains(&needle) {
            continue;
        }
        shown += 1;
        let selected = state.selected_categories.contains(&cat);
        rows_col = rows_col.child(check_row(
            format!("cat-opt-{}", cat.key()),
            lbl.to_owned(),
            count,
            selected,
            p,
            move |s: &mut S, tx| {
                write(s).toggle_category(cat);
                tx.scroll_to_y("browse-scroll", 0.0);
            },
        ));
    }
    if shown == 0 {
        rows_col = rows_col.child(
            el().w_full().py(16.0).center().child(
                text(i18n::browse_no_categories_found())
                    .font(type_::LABEL)
                    .color(p.text_muted),
            ),
        );
    }
    rows_col
}

fn category_popover<S: 'static>(
    state: &BrowseState,
    p: &Palette,
    kit: &Kit,
    hooks: Hooks<S>,
    overlay_layer: &mut Vec<El>,
) -> El {
    let write = hooks.write;
    let label = match state.selected_categories.len() {
        0 => i18n::browse_all_categories().to_owned(),
        1 => state.selected_categories.iter().next().map_or_else(
            || i18n::browse_all_categories().to_owned(),
            |c| c.label().to_owned(),
        ),
        n => i18n::browse_cat_count(n),
    };
    let active = !state.selected_categories.is_empty();
    let open = state.open_menu == Some(BrowseMenu::Category);
    let trigger = filter_trigger_button(
        "browse-cat-btn",
        &icons::TAG,
        label,
        active,
        open,
        p,
        move |s: &mut S| write(s).toggle_menu(BrowseMenu::Category),
    );

    let search_input = ui_kit::InputSpec::new(
        "browse-cat-search",
        &state.category_search,
        i18n::browse_search_categories(),
        hooks.edit_category_search,
    )
    .leading(&icons::SEARCH)
    .clear_button(true)
    .height(32.0)
    .on_clear(move |s: &mut S, _| write(s).category_search.text.clear())
    .build(p, kit);

    let mut body = col()
        .w(268.0)
        .padding(8.0)
        .gap(6.0)
        .child(search_input)
        .child(
            col()
                .key("cat-checklist-scroll")
                .w_full()
                .max_h(260.0)
                .shrink()
                .min_h(0.0)
                .scroll(ScrollSpec::default())
                .child(category_popover_rows(state, p, write).pr(8.0))
                .scroll_bar_styled(ui_kit::scrollbar_style(p, kit)),
        );

    if active {
        body = body.child(el().w_full().h(1.0).fill(p.border)).child(
            el().key("cat-clear-all").w_full().child(
                Button::new(i18n::browse_clear_all())
                    .variant(ButtonVariant::Ghost)
                    .control_size(ControlSize::Small)
                    .on_press(move |s: &mut S, tx: &mut Tx| {
                        write(s).clear_categories();
                        tx.scroll_to_y("browse-scroll", 0.0);
                    })
                    .build(kit),
            ),
        );
    }

    Popover::new("browse-cat-pop")
        .trigger(trigger)
        .label(i18n::browse_all_categories())
        .placement(Placement::BottomStart)
        .padding(0.0)
        .open(open)
        .on_close(move |s: &mut S| write(s).close_menus())
        .child(body)
        .build(kit, overlay_layer)
}

fn filters_match_section<S: 'static>(
    filter_mode: FilterMode,
    p: &Palette,
    kit: &Kit,
    write: fn(&mut S) -> &mut BrowseState,
) -> El {
    let mode_labels = [
        i18n::browse_filters_include(),
        i18n::browse_filters_exclude(),
    ];
    let mode_idx = match filter_mode {
        FilterMode::Include => 0,
        FilterMode::Exclude => 1,
    };
    col()
        .w_full()
        .gap(6.0)
        .child(
            row()
                .w_full()
                .center_y()
                .child(
                    text(i18n::browse_filters_match())
                        .font(type_::LABEL)
                        .color(p.text_muted),
                )
                .child(spacer())
                .child(
                    SegmentedControl::new(&mode_labels, Some(mode_idx))
                        .fit()
                        .on_pick(move |s: &mut S, idx, tx| {
                            let mode = if idx == 1 {
                                FilterMode::Exclude
                            } else {
                                FilterMode::Include
                            };
                            write(s).set_filter_mode(mode);
                            tx.scroll_to_y("browse-scroll", 0.0);
                        })
                        .build(kit),
                ),
        )
        .child(
            text(if filter_mode == FilterMode::Include {
                i18n::browse_filters_include_hint()
            } else {
                i18n::browse_filters_exclude_hint()
            })
            .font(type_::LABEL)
            .color(p.text_subtle)
            .w_full()
            .wrap(),
        )
}

fn filters_popover<S: 'static>(
    state: &BrowseState,
    p: &Palette,
    kit: &Kit,
    hooks: Hooks<S>,
    overlay_layer: &mut Vec<El>,
) -> El {
    let write = hooks.write;
    let toggle_nsfw = hooks.toggle_nsfw;
    let count = state.secondary_filter_count();
    let label = if count > 0 {
        i18n::browse_filters_count(count)
    } else {
        i18n::browse_filters_btn().to_owned()
    };
    let open = state.open_menu == Some(BrowseMenu::Filters);
    let active = count > 0 || state.filter_mode == FilterMode::Exclude;
    let trigger = filter_trigger_button(
        "browse-filters-btn",
        &icons::FILTER,
        label,
        active,
        open,
        p,
        move |s: &mut S| write(s).toggle_menu(BrowseMenu::Filters),
    );

    let nsfw_on = state.show_nsfw;
    let nsfw_only_on = state.nsfw_only;
    let hide_outdated_on = state.hide_outdated;

    let mut body = col()
        .w(284.0)
        .padding(12.0)
        .gap(12.0)
        .child(
            row()
                .w_full()
                .center_y()
                .child(
                    text(i18n::browse_filters_btn())
                        .font(type_::LABEL)
                        .color(p.text),
                )
                .child(spacer())
                .child(
                    el().key("browse-filters-reset").child(
                        Button::new(i18n::browse_filters_reset())
                            .variant(ButtonVariant::Ghost)
                            .control_size(ControlSize::Small)
                            .on_press(move |s: &mut S, tx: &mut Tx| {
                                write(s).reset_secondary_filters();
                                tx.scroll_to_y("browse-scroll", 0.0);
                            })
                            .build(kit),
                    ),
                ),
        )
        .child(el().w_full().h(1.0).fill(p.border))
        .child(filters_match_section(state.filter_mode, p, kit, write))
        .child(el().w_full().h(1.0).fill(p.border))
        .child(
            el().key("browse-nsfw-sw").w_full().child(
                Switch::new(nsfw_on)
                    .label(i18n::show_nsfw_label())
                    .on_toggle(move |s: &mut S| toggle_nsfw(s, !nsfw_on))
                    .build(kit),
            ),
        );

    if nsfw_on {
        body = body.child(
            el().key("browse-nsfw-only-sw").w_full().child(
                Switch::new(nsfw_only_on)
                    .label(i18n::browse_filters_nsfw_only())
                    .on_toggle(move |s: &mut S| write(s).set_nsfw_only(!nsfw_only_on))
                    .build(kit),
            ),
        );
    }

    body = body.child(
        el().key("browse-hide-outdated-sw").w_full().child(
            Switch::new(hide_outdated_on)
                .label(i18n::browse_filters_hide_outdated())
                .on_toggle(move |s: &mut S| write(s).set_hide_outdated(!hide_outdated_on))
                .build(kit),
        ),
    );

    Popover::new("browse-filters-pop")
        .trigger(trigger)
        .label(i18n::browse_filters_btn())
        .placement(Placement::BottomStart)
        .padding(0.0)
        .open(open)
        .on_close(move |s: &mut S| write(s).close_menus())
        .child(body)
        .build(kit, overlay_layer)
}

fn sort_select<S: 'static>(
    state: &BrowseState,
    kit: &Kit,
    write: fn(&mut S) -> &mut BrowseState,
    overlay_layer: &mut Vec<El>,
) -> El {
    let labels: Vec<&'static str> = SORTS.into_iter().map(i18n::sort_label).collect();
    let current = i18n::sort_label(state.sort);

    el().key("sort-row").child(
        Select::new("browse-sort-select", &labels)
            .appearance(SelectAppearance::Field)
            .width(152.0)
            .current(Some(current))
            .label(i18n::sort_label(state.sort))
            .open(state.open_menu == Some(BrowseMenu::Sort))
            .on_toggle(move |s: &mut S| write(s).toggle_menu(BrowseMenu::Sort))
            .on_close(move |s: &mut S| write(s).close_menus())
            .on_choose(move |s: &mut S, val: &str, tx| {
                write(s).close_menus();
                if let Some(&key) = SORTS.iter().find(|&&k| i18n::sort_label(k) == val) {
                    write(s).set_sort(key);
                    tx.scroll_to_y("browse-scroll", 0.0);
                }
            })
            .build(kit, overlay_layer),
    )
}

fn view_mode_toggle<S: 'static>(
    state: &BrowseState,
    p: &Palette,
    kit: &Kit,
    set_view_mode: fn(&mut S, BrowseViewMode),
) -> El {
    let is_grid = state.view_mode == BrowseViewMode::Grid;
    let grid_btn = IconButton::new(&icons::BROWSE)
        .variant(if is_grid {
            IconButtonVariant::Submit
        } else {
            IconButtonVariant::GhostMuted
        })
        .control_size(ControlSize::Regular)
        .label(i18n::browse_view_grid())
        .help(i18n::browse_view_grid())
        .on_press(move |s: &mut S, tx: &mut Tx| {
            set_view_mode(s, BrowseViewMode::Grid);
            tx.scroll_to_y("browse-scroll", 0.0);
        })
        .build(kit)
        .key("browse-view-grid");
    let list_btn = IconButton::new(&icons::LIST)
        .variant(if is_grid {
            IconButtonVariant::GhostMuted
        } else {
            IconButtonVariant::Submit
        })
        .control_size(ControlSize::Regular)
        .label(i18n::browse_view_list())
        .help(i18n::browse_view_list())
        .on_press(move |s: &mut S, tx: &mut Tx| {
            set_view_mode(s, BrowseViewMode::List);
            tx.scroll_to_y("browse-scroll", 0.0);
        })
        .build(kit)
        .key("browse-view-list");

    row()
        .gap(2.0)
        .padding(2.0)
        .radius(radius::SM)
        .fill(if p.is_dark { p.sunken } else { p.surface })
        .border(1.0, p.border_strong)
        .child(grid_btn)
        .child(list_btn)
}

fn active_filter_chip<S: 'static>(
    key: String,
    label: String,
    p: &Palette,
    on_remove: impl Fn(&mut S, &mut rune::Tx) + 'static,
) -> El {
    el().key(key)
        .h(24.0)
        .px(8.0)
        .center()
        .cursor(Cursor::Pointer)
        .radius(radius::SM)
        .fill(p.pill)
        .border(1.0, p.border_strong)
        .hover_fill(p.pill_hover)
        .child(
            row()
                .gap(5.0)
                .center_y()
                .child(text(label).font(MICRO_MONO).color(p.text))
                .child(icon(&icons::CLOSE, 10.0).color(p.text_muted)),
        )
        .on_press(on_remove)
}

fn active_chips_strip<S: 'static>(
    state: &BrowseState,
    p: &Palette,
    kit: &Kit,
    write: fn(&mut S) -> &mut BrowseState,
) -> El {
    let prefix = if state.filter_mode == FilterMode::Include {
        i18n::browse_including_filters()
    } else {
        i18n::browse_excluding_filters()
    };

    let mut chips = row()
        .w_full()
        .gap(6.0)
        .center_y()
        .child(text(prefix).font(type_::LABEL).color(p.text_muted));

    for hero in &state.selected_heroes {
        let hero_owned = hero.clone();
        let display = hero_display_name(hero);
        chips = chips.child(active_filter_chip(
            format!("chip-hero-{hero}"),
            i18n::browse_chip_hero(display),
            p,
            move |s: &mut S, tx| {
                write(s).toggle_hero(&hero_owned);
                tx.scroll_to_y("browse-scroll", 0.0);
            },
        ));
    }

    for &cat in &state.selected_categories {
        chips = chips.child(active_filter_chip(
            format!("chip-cat-{}", cat.key()),
            i18n::browse_chip_category(cat.label()),
            p,
            move |s: &mut S, tx| {
                write(s).toggle_category(cat);
                tx.scroll_to_y("browse-scroll", 0.0);
            },
        ));
    }

    if state.favorites_only {
        chips = chips.child(active_filter_chip(
            "chip-favorites".to_owned(),
            i18n::browse_favorites().to_owned(),
            p,
            move |s: &mut S, tx| {
                write(s).set_favorites_only(false);
                tx.scroll_to_y("browse-scroll", 0.0);
            },
        ));
    }

    if state.show_nsfw && state.nsfw_only {
        chips = chips.child(active_filter_chip(
            "chip-nsfw-only".to_owned(),
            i18n::browse_filters_nsfw_only().to_owned(),
            p,
            move |s: &mut S, tx| {
                write(s).set_nsfw_only(false);
                tx.scroll_to_y("browse-scroll", 0.0);
            },
        ));
    }

    if state.hide_outdated {
        chips = chips.child(active_filter_chip(
            "chip-hide-outdated".to_owned(),
            i18n::browse_filters_hide_outdated().to_owned(),
            p,
            move |s: &mut S, tx| {
                write(s).set_hide_outdated(false);
                tx.scroll_to_y("browse-scroll", 0.0);
            },
        ));
    }

    if let Some(author) = state.author_filter.as_deref() {
        chips = chips.child(active_filter_chip(
            "chip-author".to_owned(),
            author.to_owned(),
            p,
            move |s: &mut S, tx| {
                let st = write(s);
                st.author_filter = None;
                st.apply_filter();
                tx.scroll_to_y("browse-scroll", 0.0);
            },
        ));
    }

    chips.child(
        el().key("clear-filters").child(
            Button::new(i18n::browse_clear_all())
                .variant(ButtonVariant::Ghost)
                .control_size(ControlSize::Small)
                .on_press(move |s: &mut S, tx: &mut Tx| {
                    write(s).clear_filters();
                    tx.scroll_to_y("browse-scroll", 0.0);
                })
                .build(kit),
        ),
    )
}

fn favorites_toggle_button<S: 'static>(
    fav_on: bool,
    p: &Palette,
    write: fn(&mut S) -> &mut BrowseState,
) -> El {
    el().key("browse-favorites-btn")
        .h(36.0)
        .px(10.0)
        .cursor(Cursor::Pointer)
        .radius(radius::SM)
        .fill(if fav_on {
            p.accent_soft
        } else if p.is_dark {
            p.sunken
        } else {
            p.surface
        })
        .border(1.0, if fav_on { p.accent } else { p.border_strong })
        .hover_fill(if fav_on { p.accent_soft } else { p.pill_hover })
        .child(
            row()
                .gap(6.0)
                .center_y()
                .child(
                    icon(
                        if fav_on {
                            &icons::STAR_FILLED
                        } else {
                            &icons::STAR
                        },
                        14.0,
                    )
                    .color(if fav_on { p.accent } else { p.text_muted }),
                )
                .child(
                    text(i18n::browse_favorites())
                        .font(type_::LABEL)
                        .color(if fav_on { p.accent } else { p.text }),
                ),
        )
        .on_press(move |s: &mut S, tx: &mut Tx| {
            write(s).set_favorites_only(!fav_on);
            tx.scroll_to_y("browse-scroll", 0.0);
        })
}

fn build_toolbar<S: 'static>(
    state: &BrowseState,
    stage_width: f32,
    p: &Palette,
    kit: &Kit,
    hooks: Hooks<S>,
    overlay_layer: &mut Vec<El>,
) -> El {
    let write = hooks.write;
    let search_bar = ui_kit::InputSpec::new(
        "search",
        &state.search,
        i18n::search_placeholder(),
        hooks.edit,
    )
    .leading(&icons::SEARCH)
    .clear_button(true)
    .on_change(move |s: &mut S, tx| {
        write(s).apply_filter();
        tx.scroll_to_y("browse-scroll", 0.0);
    })
    .on_clear(move |s: &mut S, tx| {
        write(s).search.text.clear();
        write(s).apply_filter();
        tx.scroll_to_y("browse-scroll", 0.0);
    })
    .build(p, kit);

    let hero_pop = hero_popover(state, p, kit, hooks, overlay_layer);
    let cat_pop = category_popover(state, p, kit, hooks, overlay_layer);
    let filters_pop = filters_popover(state, p, kit, hooks, overlay_layer);
    let fav_btn = favorites_toggle_button(state.favorites_only, p, write);
    let sort_el = sort_select(state, kit, write, overlay_layer);
    let view_toggle = view_mode_toggle(state, p, kit, hooks.set_view_mode);
    let refresh_btn = IconButton::new(&icons::REFRESH)
        .variant(IconButtonVariant::Neutral)
        .control_size(ControlSize::Regular)
        .label(i18n::browse_refresh())
        .help(i18n::browse_refresh())
        .on_press(hooks.retry)
        .build(kit)
        .key("browse-refresh-btn");

    if stage_width >= 1060.0 {
        row()
            .w_full()
            .gap(8.0)
            .center_y()
            .child(el().grow(1.0).min_w(180.0).max_w(320.0).child(search_bar))
            .child(hero_pop)
            .child(cat_pop)
            .child(filters_pop)
            .child(fav_btn)
            .child(spacer())
            .child(sort_el)
            .child(view_toggle)
            .child(refresh_btn)
    } else {
        col()
            .w_full()
            .gap(8.0)
            .child(
                row()
                    .w_full()
                    .gap(8.0)
                    .center_y()
                    .child(el().grow(1.0).min_w(0.0).child(search_bar))
                    .child(sort_el)
                    .child(view_toggle)
                    .child(refresh_btn),
            )
            .child(
                row()
                    .w_full()
                    .gap(8.0)
                    .center_y()
                    .child(hero_pop)
                    .child(cat_pop)
                    .child(filters_pop)
                    .child(fav_btn),
            )
    }
}

pub(super) fn catalog_header<S: 'static>(
    state: &BrowseState,
    stage_width: f32,
    p: &Palette,
    kit: &Kit,
    hooks: Hooks<S>,
    overlay_layer: &mut Vec<El>,
) -> El {
    let write = hooks.write;
    let count_label = match &state.status {
        LoadStatus::Loading => i18n::loading_catalog().to_owned(),
        LoadStatus::Ready => i18n::mod_count(state.filtered.len()),
        LoadStatus::Error(_) => i18n::catalog_unavailable().to_owned(),
    };

    let title_block = col()
        .grow(1.0)
        .min_w(0.0)
        .shrink()
        .gap(3.0)
        .child(
            row()
                .gap(10.0)
                .center_y()
                .child(text(i18n::browse_title()).font(PAGE_TITLE).color(p.text))
                .child(
                    el().px(8.0)
                        .py(3.0)
                        .radius(4.0)
                        .fill(p.pill)
                        .border(1.0, p.border)
                        .child(text(count_label).font(MICRO_MONO).color(p.text_muted)),
                ),
        )
        .child(
            text(i18n::browse_subtitle())
                .font(type_::LABEL)
                .color(p.text_muted)
                .w_full()
                .truncate(),
        );

    let top_row = row()
        .w_full()
        .gap(12.0)
        .center_y()
        .child(title_block)
        .child(source_selector(state, p, kit, hooks, overlay_layer));

    let mut hdr = col()
        .w_full()
        .gap(10.0)
        .child(top_row)
        .child(content_tabs_row(state, p, write))
        .child(build_toolbar(
            state,
            stage_width,
            p,
            kit,
            hooks,
            overlay_layer,
        ));

    if state.has_active_chips() {
        hdr = hdr.child(active_chips_strip(state, p, kit, write));
    }

    hdr
}

fn catalog_scroll_view<S: 'static>(
    state: &BrowseState,
    game_running: bool,
    stage_width: f32,
    p: &Palette,
    kit: &Kit,
    hooks: Hooks<S>,
) -> El {
    let max_scroll = Arc::clone(&state.max_scroll_bits);
    let scroll_epoch = state.scroll_epoch;
    let last_ms = Arc::clone(&state.last_scroll_ms);
    let read = hooks.read;
    let pal = *p;
    let kit_cl = kit.clone();
    let cols = BrowseState::grid_columns(stage_width);
    let (pitch, list_el) = match state.view_mode {
        BrowseViewMode::Grid => {
            let count = state.filtered.len().div_ceil(cols);
            let grid = col()
                .key("browse-rows")
                .w_full()
                .pr(14.0)
                .growth(GrowthSpec::default())
                .virtual_rows_version(state.virtual_version(cols))
                .virtual_rows(
                    count,
                    GRID_ROW_PITCH,
                    move |s: &S, i| read(s).grid_row_key(i, cols),
                    move |s: &S, i| {
                        read(s).build_grid_row(i, cols, &pal, &kit_cl, game_running, hooks)
                    },
                );
            (GRID_ROW_PITCH, grid)
        }
        BrowseViewMode::List => {
            let count = state.filtered.len();
            let list = col()
                .key("browse-rows")
                .w_full()
                .pr(14.0)
                .growth(GrowthSpec::default())
                .virtual_rows_version(state.virtual_version(cols))
                .virtual_rows(
                    count,
                    LIST_ROW_PITCH,
                    move |s: &S, i| read(s).row_key(i),
                    move |s: &S, i| {
                        read(s).build_list_row(i, stage_width, &pal, &kit_cl, game_running, hooks)
                    },
                );
            (LIST_ROW_PITCH, list)
        }
    };

    col()
        .key("browse-scroll")
        .w_full()
        .grow(1.0)
        .shrink()
        .min_h(0.0)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .on_scroll_offset(move |pos: ScrollPos| {
            max_scroll.store(pos.max[1].to_bits(), Ordering::Relaxed);
            let ms = u64::try_from(scroll_epoch.elapsed().as_millis()).unwrap_or(0);
            last_ms.store(ms, Ordering::Relaxed);
        })
        .child(list_el)
        .scroll_bar_styled(ui_kit::scrollbar_style(p, kit).row_pitch(pitch))
}

pub(super) fn catalog_body<S: 'static>(
    state: &BrowseState,
    game_running: bool,
    stage_width: f32,
    p: &Palette,
    kit: &Kit,
    hooks: Hooks<S>,
) -> El {
    match &state.status {
        LoadStatus::Loading => el().w_full().grow(1.0).center().child(
            text(i18n::loading_catalog())
                .font(type_::BODY)
                .color(p.text_muted),
        ),
        LoadStatus::Error(err) => col()
            .w_full()
            .grow(1.0)
            .center()
            .gap(12.0)
            .child(
                text(i18n::catalog_error(err))
                    .font(type_::BODY)
                    .color(p.danger),
            )
            .child(
                el().key("retry").child(
                    Button::new(i18n::retry())
                        .variant(ButtonVariant::Submit)
                        .control_size(ControlSize::Large)
                        .on_press(hooks.retry)
                        .build(kit),
                ),
            ),
        LoadStatus::Ready if !state.gamebanana_enabled && state.bundle.source_spans.is_empty() => {
            col()
                .w_full()
                .grow(1.0)
                .center()
                .gap(12.0)
                .child(
                    text(i18n::browse_no_sources_enabled())
                        .font(type_::BODY)
                        .color(p.text_muted),
                )
                .child(
                    Button::new(i18n::browse_manage_registries())
                        .variant(ButtonVariant::Outline)
                        .control_size(ControlSize::Regular)
                        .icon(&icons::SETTINGS)
                        .on_press(move |s: &mut S| {
                            (hooks.write)(s).registries_modal_open = true;
                        })
                        .build(kit),
                )
        }
        LoadStatus::Ready if state.filtered.is_empty() => {
            col().w_full().grow(1.0).center().gap(10.0).child(
                text(i18n::empty_search())
                    .font(type_::BODY)
                    .color(p.text_muted),
            )
        }
        LoadStatus::Ready => catalog_scroll_view(state, game_running, stage_width, p, kit, hooks),
    }
}
