//! Browse catalog header, filters (sources, categories, heroes, sort), and virtualized mod rows.

use std::sync::Arc;
use std::sync::atomic::Ordering;

use rune::tok::{radius, type_};
use rune::{Cursor, El, GrowthSpec, ScrollPos, ScrollSpec, col, el, icon, row, spacer, text};
use rune_kit::{Button, ButtonVariant, ControlSize, Kit, Progress, SegmentedControl, Switch};
use shiv_api::{ModDto, SortKey};
use shiv_app::describe;
use shiv_app::format::fmt_count;
use shiv_app::source_filter::{self, SourceKey};
use shiv_core::registry::AddedSource;

use super::worker::start_install;
use super::{
    BrowseState, CARD_TITLE, CategoryFilter, Hooks, LoadStatus, METRIC, PRIORITY_CATEGORIES,
    ROW_HEIGHT, SORTS, is_audio_category_name,
};
use crate::i18n;
use crate::icons;
use crate::theme::Palette;
use crate::ui_kit::{self, KICKER, MICRO_MONO, PAGE_TITLE};

pub(super) fn install_control<S: 'static>(
    state: &BrowseState,
    mod_dto: &ModDto,
    game_running: bool,
    p: &Palette,
    kit: &Kit,
    hooks: Hooks<S>,
) -> El {
    let write = hooks.write;
    if let Some(inst) = state.active_installs.get(&mod_dto.id) {
        let cid = mod_dto.id.clone();
        return col()
            .w(118.0)
            .gap(4.0)
            .child(
                row()
                    .w_full()
                    .gap(6.0)
                    .center_y()
                    .child(
                        text(if inst.installing {
                            "Installing".to_owned()
                        } else {
                            format!("{}%", inst.pct)
                        })
                        .font(MICRO_MONO)
                        .color(p.accent),
                    )
                    .child(spacer())
                    .child(
                        el().key(format!("br-cancel-{cid}"))
                            .cursor(Cursor::Pointer)
                            .child(text("Cancel").font(type_::LABEL).color(p.text_muted))
                            .on_press(move |s: &mut S| write(s).cancel_install(&cid)),
                    ),
            )
            .child(
                Progress::new((!inst.installing).then_some(f32::from(inst.pct) / 100.0)).build(kit),
            );
    }

    if state.installed_ids.contains(&mod_dto.id) {
        return ui_kit::pill("Installed", p.ok_soft, p.ok.alpha(0.45), p.ok);
    }

    if let Some(reason) = state.unavailable_reasons.get(&mod_dto.id) {
        return el().help(reason.clone()).child(ui_kit::pill(
            "No download",
            p.pill,
            p.border,
            p.text_subtle,
        ));
    }

    let mid = mod_dto.id.clone();
    let mut btn = Button::new("Install")
        .variant(ButtonVariant::Outline)
        .control_size(ControlSize::Regular)
        .on_press(move |s: &mut S| start_install(s, mid.clone(), hooks));
    if game_running {
        btn = btn.state(rune_kit::State::Disabled);
    }
    el().key(format!("br-install-{}", mod_dto.id))
        .child(btn.build(kit))
}

fn compact_blurb(raw: Option<&str>) -> Option<String> {
    let text = raw?;
    let plain = describe::to_plain_text(text);
    let collapsed: String = plain.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.is_empty() {
        None
    } else {
        Some(collapsed)
    }
}

pub(super) fn row_details(mod_dto: &ModDto, p: &Palette) -> El {
    let author = mod_dto
        .author
        .as_deref()
        .unwrap_or_else(|| i18n::unknown_author());
    let mut pills = row().gap(6.0).center_y();
    if let Some(cat) = mod_dto.category.as_deref().filter(|s| !s.is_empty()) {
        pills = pills.child(ui_kit::pill(cat, p.pill, p.border, p.text_muted));
    }
    if let Some(hero) = mod_dto.hero.as_deref().filter(|s| !s.is_empty()) {
        pills = pills.child(ui_kit::pill(
            hero,
            p.accent_soft,
            p.accent.alpha(0.35),
            p.accent,
        ));
    }
    if mod_dto.is_nsfw {
        pills = pills.child(ui_kit::pill(
            "NSFW",
            p.danger_soft,
            p.danger.alpha(0.45),
            p.danger,
        ));
    }

    let mut stack = col()
        .grow(1.0)
        .min_w(0.0)
        .shrink()
        .gap(4.0)
        .child(
            text(mod_dto.name.clone())
                .font(CARD_TITLE)
                .color(p.text)
                .w_full()
                .truncate(),
        )
        .child(
            text(author.to_owned())
                .font(type_::LABEL)
                .color(p.text_muted)
                .w_full()
                .truncate(),
        );
    if let Some(blurb) = compact_blurb(mod_dto.description.as_deref()) {
        stack = stack.child(
            text(blurb)
                .font(type_::LABEL)
                .color(p.text_subtle)
                .w_full()
                .truncate(),
        );
    }
    stack.child(pills)
}

pub(super) fn row_stats(mod_dto: &ModDto, p: &Palette) -> El {
    col()
        .w(140.0)
        .gap(5.0)
        .child(
            row()
                .w_full()
                .gap(6.0)
                .center_y()
                .child(icon(&icons::DOWNLOAD, 13.0).color(p.accent))
                .child(
                    text(format!(
                        "{} {}",
                        fmt_count(mod_dto.download_count),
                        i18n::downloads_label()
                    ))
                    .font(METRIC)
                    .color(p.text)
                    .shrink()
                    .truncate(),
                ),
        )
        .child(
            row()
                .w_full()
                .gap(6.0)
                .center_y()
                .child(icon(&icons::HEART, 13.0).color(p.ok))
                .child(
                    text(format!(
                        "{} {}",
                        fmt_count(mod_dto.likes),
                        i18n::likes_label()
                    ))
                    .font(MICRO_MONO)
                    .color(p.text_subtle)
                    .shrink()
                    .truncate(),
                ),
        )
}

pub(super) fn catalog_header<S: 'static>(
    state: &BrowseState,
    p: &Palette,
    kit: &Kit,
    hooks: Hooks<S>,
) -> El {
    let write = hooks.write;
    let count_label = match &state.status {
        LoadStatus::Loading => i18n::loading_catalog().to_owned(),
        LoadStatus::Ready => i18n::mod_count(state.filtered.len()),
        LoadStatus::Error(_) => i18n::catalog_unavailable().to_owned(),
    };

    let search_bar = ui_kit::InputSpec::new(
        "search",
        &state.search,
        i18n::search_placeholder(),
        hooks.edit,
    )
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

    let toggle_nsfw = hooks.toggle_nsfw;
    let nsfw_on = state.show_nsfw;
    let mut search_row = row()
        .w_full()
        .gap(8.0)
        .center_y()
        .child(el().grow(1.0).min_w(0.0).child(search_bar))
        .child(hero_picker_trigger(state, p, kit, write))
        .child(
            el().key("browse-nsfw-sw").child(
                Switch::new(nsfw_on)
                    .label("Show NSFW")
                    .on_toggle(move |s: &mut S| toggle_nsfw(s, !nsfw_on))
                    .build(kit),
            ),
        );

    if !state.search.text.is_empty()
        || state.category != CategoryFilter::All
        || !state.selected_heroes.is_empty()
        || state.author_filter.is_some()
        || state.active_source != SourceKey::All
    {
        search_row = search_row.child(
            el().key("clear-filters").child(
                Button::new(i18n::clear())
                    .variant(ButtonVariant::Outline)
                    .control_size(ControlSize::Regular)
                    .on_press_tx(move |s: &mut S, tx| {
                        write(s).clear_filters();
                        tx.scroll_to_y("browse-scroll", 0.0);
                    })
                    .build(kit),
            ),
        );
    }

    let mut hdr = col()
        .w_full()
        .gap(10.0)
        .child(
            row()
                .w_full()
                .center_y()
                .child(text(i18n::browse_title()).font(PAGE_TITLE).color(p.text))
                .child(spacer())
                .child(
                    el().px(10.0)
                        .py(4.0)
                        .radius(4.0)
                        .fill(p.pill)
                        .border(1.0, p.border)
                        .child(text(count_label).font(MICRO_MONO).color(p.text_muted)),
                ),
        )
        .child(search_row);

    if state.hero_menu_open {
        hdr = hdr.child(hero_checklist_bar(state, p, kit, write));
    }

    hdr = hdr
        .child(source_row(state, p, kit, hooks.select_source, write))
        .child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .child(category_row(state, p, kit, write))
                .child(spacer())
                .child(sort_segmented(state.sort, kit, write)),
        );

    if state.category_menu_open {
        hdr = hdr.child(category_checklist_bar(state, p, kit, write));
    }

    hdr
}

fn hero_picker_trigger<S: 'static>(
    state: &BrowseState,
    _p: &Palette,
    kit: &Kit,
    write: fn(&mut S) -> &mut BrowseState,
) -> El {
    let label = match state.selected_heroes.len() {
        0 => i18n::all_heroes().to_owned(),
        1 => state
            .selected_heroes
            .iter()
            .next()
            .cloned()
            .unwrap_or_else(|| i18n::all_heroes().to_owned()),
        n => format!("{n} heroes"),
    };
    let active = !state.selected_heroes.is_empty();
    let mut b = Button::new(label)
        .variant(if active || state.hero_menu_open {
            ButtonVariant::Submit
        } else {
            ButtonVariant::Outline
        })
        .control_size(ControlSize::Regular)
        .on_press(move |s: &mut S| {
            let st = write(s);
            st.hero_menu_open = !st.hero_menu_open;
            if st.hero_menu_open {
                st.category_menu_open = false;
            }
        });
    if state.heroes.is_empty() {
        b = b.state(rune_kit::State::Disabled);
    }
    el().key("browse-hero-btn").child(b.build(kit))
}

fn hero_checklist_bar<S: 'static>(
    state: &BrowseState,
    p: &Palette,
    kit: &Kit,
    write: fn(&mut S) -> &mut BrowseState,
) -> El {
    let mut wrap = col()
        .key("hero-checklist")
        .w_full()
        .padding(10.0)
        .gap(8.0)
        .radius(radius::SM)
        .fill(p.surface)
        .border(1.0, p.border_strong)
        .child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .child(text("FILTER BY HERO").font(KICKER).color(p.text_subtle))
                .child(spacer())
                .child(
                    Button::new("All heroes")
                        .variant(ButtonVariant::Ghost)
                        .control_size(ControlSize::Regular)
                        .on_press_tx(move |s: &mut S, tx| {
                            write(s).clear_heroes();
                            tx.scroll_to_y("browse-scroll", 0.0);
                        })
                        .build(kit),
                ),
        );

    for chunk in state.heroes.chunks(8) {
        let mut r = row().w_full().gap(6.0);
        for h in chunk {
            let selected = state.selected_heroes.contains(h);
            let hero_owned = h.clone();
            r = r.child(
                el().key(format!("hero-opt-{h}"))
                    .px(9.0)
                    .py(4.0)
                    .cursor(Cursor::Pointer)
                    .radius(4.0)
                    .fill(if selected { p.accent } else { p.pill })
                    .border(1.0, if selected { p.accent } else { p.border })
                    .hover_fill(if selected { p.accent } else { p.pill_hover })
                    .child(text(h.clone()).font(MICRO_MONO).color(if selected {
                        p.accent_fg
                    } else {
                        p.text_muted
                    }))
                    .on_press_tx(move |s: &mut S, tx| {
                        write(s).toggle_hero(&hero_owned);
                        tx.scroll_to_y("browse-scroll", 0.0);
                    }),
            );
        }
        wrap = wrap.child(r);
    }
    wrap
}

fn source_row<S: 'static>(
    state: &BrowseState,
    p: &Palette,
    kit: &Kit,
    select_source: fn(&mut S, SourceKey),
    write: fn(&mut S) -> &mut BrowseState,
) -> El {
    let counts: Vec<(AddedSource, usize)> = state
        .bundle
        .source_spans
        .iter()
        .filter(|span| span.source.enabled)
        .map(|span| (span.source.clone(), span.range.len()))
        .collect();
    let opts = source_filter::Options::new(
        state.bundle.catalog_len,
        &counts,
        &state.active_source,
        state.gamebanana_enabled,
    );
    let shown_catalog = if state.gamebanana_enabled {
        state.bundle.catalog_len
    } else {
        0
    };
    let total = shown_catalog + counts.iter().map(|(_, n)| n).sum::<usize>();

    let mut r = row()
        .key("source-row")
        .w_full()
        .gap(6.0)
        .center_y()
        .child(icon(&icons::DATABASE, 13.0).color(p.text_subtle));
    for (i, (key, fallback_label)) in opts.keys.into_iter().zip(opts.labels).enumerate() {
        let active = state.active_source == key;
        let label = match &key {
            SourceKey::All => format!("{} ({})", i18n::source_all(), fmt_count(total as u64)),
            SourceKey::Catalog => format!(
                "{} ({})",
                i18n::source_gamebanana(),
                fmt_count(state.bundle.catalog_len as u64)
            ),
            SourceKey::Added { .. } => fallback_label,
        };
        let key_tag = match &key {
            SourceKey::All => "src-all".to_owned(),
            SourceKey::Catalog => "src-catalog".to_owned(),
            SourceKey::Added { source_id, .. } => format!("src-{i}-{source_id}"),
        };
        r = r.child(
            el().key(key_tag)
                .h(26.0)
                .px(10.0)
                .center()
                .cursor(Cursor::Pointer)
                .radius(radius::SM)
                .fill(if active { p.accent_soft } else { p.pill })
                .border(1.0, if active { p.accent } else { p.border })
                .hover_fill(if active { p.accent_soft } else { p.pill_hover })
                .child(text(label).font(MICRO_MONO).color(if active {
                    p.accent
                } else {
                    p.text_muted
                }))
                .on_press_tx(move |s: &mut S, tx| {
                    select_source(s, key.clone());
                    tx.scroll_to_y("browse-scroll", 0.0);
                }),
        );
    }
    r.child(spacer()).child(
        el().key("manage-registries").child(
            Button::new("Manage registries")
                .variant(ButtonVariant::Outline)
                .control_size(ControlSize::Small)
                .icon(&icons::SETTINGS)
                .on_press(move |s: &mut S| {
                    write(s).registries_modal_open = true;
                })
                .build(kit),
        ),
    )
}

fn quick_category_pills(state: &BrowseState) -> Vec<(String, String, CategoryFilter)> {
    let mut out = vec![(
        "All".to_owned(),
        i18n::all_categories().to_owned(),
        CategoryFilter::All,
    )];
    let find_cat = |target: &str| {
        state
            .categories
            .iter()
            .find(|(c, _)| c.eq_ignore_ascii_case(target))
            .map(|(c, _)| c.clone())
    };
    let mut quick_names: Vec<String> = Vec::new();
    for target in PRIORITY_CATEGORIES {
        if quick_names.len() >= 4 {
            break;
        }
        if let Some(canon) = find_cat(target) {
            quick_names.push(canon);
        }
    }
    if quick_names.len() < 4 {
        for (cat, _) in &state.categories {
            if quick_names.len() >= 4 {
                break;
            }
            if state.audio_count > 0 && is_audio_category_name(cat) {
                continue;
            }
            if !quick_names.iter().any(|q| q.eq_ignore_ascii_case(cat)) {
                quick_names.push(cat.clone());
            }
        }
    }

    let mut sounds_inserted = false;
    for cat in &quick_names {
        if !cat.eq_ignore_ascii_case("Skins") && state.audio_count > 0 && !sounds_inserted {
            out.push((
                "Sounds".to_owned(),
                "Sounds".to_owned(),
                CategoryFilter::Sounds,
            ));
            sounds_inserted = true;
        }
        out.push((
            cat.clone(),
            cat.clone(),
            CategoryFilter::Category(cat.clone()),
        ));
        if cat.eq_ignore_ascii_case("Skins") && state.audio_count > 0 && !sounds_inserted {
            out.push((
                "Sounds".to_owned(),
                "Sounds".to_owned(),
                CategoryFilter::Sounds,
            ));
            sounds_inserted = true;
        }
    }
    if state.audio_count > 0 && !sounds_inserted {
        out.push((
            "Sounds".to_owned(),
            "Sounds".to_owned(),
            CategoryFilter::Sounds,
        ));
    }
    out
}

fn category_pill_el<S: 'static>(
    key: String,
    label: String,
    filter: CategoryFilter,
    active: bool,
    p: &Palette,
    write: fn(&mut S) -> &mut BrowseState,
) -> El {
    el().key(key)
        .h(30.0)
        .px(11.0)
        .center()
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
        .on_press_tx(move |s: &mut S, tx| {
            let st = write(s);
            st.set_category(filter.clone());
            st.category_menu_open = false;
            tx.scroll_to_y("browse-scroll", 0.0);
        })
}

fn category_row<S: 'static>(
    state: &BrowseState,
    p: &Palette,
    kit: &Kit,
    write: fn(&mut S) -> &mut BrowseState,
) -> El {
    let pills = quick_category_pills(state);
    let mut r = row().key("cat-row").gap(6.0).center_y();
    let mut active_in_quick = false;
    for (suffix, label, filter) in pills {
        let active = state.category == filter;
        active_in_quick |= active;
        r = r.child(category_pill_el(
            format!("cat-{suffix}"),
            label,
            filter,
            active,
            p,
            write,
        ));
    }

    let extra_active = match &state.category {
        CategoryFilter::Category(c) if !active_in_quick => Some(c.as_str()),
        _ => None,
    };
    let has_extra = state.categories.len() > 4 || extra_active.is_some();
    if has_extra {
        let more_label = extra_active.unwrap_or("More");
        r = r.child(
            el().key("cat-more-btn").child(
                Button::new(more_label)
                    .variant(if extra_active.is_some() || state.category_menu_open {
                        ButtonVariant::Submit
                    } else {
                        ButtonVariant::Outline
                    })
                    .control_size(ControlSize::Small)
                    .on_press(move |s: &mut S| {
                        let st = write(s);
                        st.category_menu_open = !st.category_menu_open;
                        if st.category_menu_open {
                            st.hero_menu_open = false;
                        }
                    })
                    .build(kit),
            ),
        );
    }
    r
}

fn category_checklist_bar<S: 'static>(
    state: &BrowseState,
    p: &Palette,
    kit: &Kit,
    write: fn(&mut S) -> &mut BrowseState,
) -> El {
    let mut opts: Vec<(String, String, CategoryFilter)> = Vec::new();
    if state.audio_count > 0 {
        opts.push((
            "cat-opt-Sounds".to_owned(),
            format!("Sounds ({})", state.audio_count),
            CategoryFilter::Sounds,
        ));
    }
    for (cat, count) in &state.categories {
        opts.push((
            format!("cat-opt-{cat}"),
            format!("{cat} ({count})"),
            CategoryFilter::Category(cat.clone()),
        ));
    }

    let mut list = col().w_full().gap(6.0);
    for chunk in opts.chunks(5) {
        let mut r = row().w_full().gap(6.0);
        for (key, label, filter) in chunk {
            let selected = state.category == *filter;
            let filter_owned = filter.clone();
            r = r.child(
                el().key(key.clone())
                    .px(9.0)
                    .py(5.0)
                    .cursor(Cursor::Pointer)
                    .radius(4.0)
                    .fill(if selected { p.accent } else { p.pill })
                    .border(1.0, if selected { p.accent } else { p.border })
                    .hover_fill(if selected { p.accent } else { p.pill_hover })
                    .child(text(label.clone()).font(MICRO_MONO).color(if selected {
                        p.accent_fg
                    } else {
                        p.text_muted
                    }))
                    .on_press_tx(move |s: &mut S, tx| {
                        let st = write(s);
                        st.set_category(filter_owned.clone());
                        st.category_menu_open = false;
                        tx.scroll_to_y("browse-scroll", 0.0);
                    }),
            );
        }
        list = list.child(r);
    }

    col()
        .key("category-checklist")
        .w_full()
        .padding(10.0)
        .gap(8.0)
        .radius(radius::SM)
        .fill(p.surface)
        .border(1.0, p.border_strong)
        .child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .child(text("CATEGORIES").font(KICKER).color(p.text_subtle))
                .child(spacer())
                .child(
                    Button::new(i18n::all_categories())
                        .variant(ButtonVariant::Ghost)
                        .control_size(ControlSize::Regular)
                        .on_press_tx(move |s: &mut S, tx| {
                            let st = write(s);
                            st.set_category(CategoryFilter::All);
                            st.category_menu_open = false;
                            tx.scroll_to_y("browse-scroll", 0.0);
                        })
                        .build(kit),
                ),
        )
        .child(
            el().w_full()
                .max_h(220.0)
                .scroll(ScrollSpec::default())
                .child(list),
        )
}

fn sort_segmented<S: 'static>(
    active_sort: SortKey,
    kit: &Kit,
    write: fn(&mut S) -> &mut BrowseState,
) -> El {
    let labels: Vec<&'static str> = SORTS.into_iter().map(i18n::sort_label).collect();
    let idx = SORTS.iter().position(|&k| k == active_sort).unwrap_or(0);
    el().key("sort-row").child(
        SegmentedControl::new(&labels, Some(idx))
            .fit()
            .on_pick(move |s: &mut S, i, tx| {
                if let Some(&key) = SORTS.get(i) {
                    write(s).set_sort(key);
                    tx.scroll_to_y("browse-scroll", 0.0);
                }
            })
            .build(kit),
    )
}

pub(super) fn catalog_body<S: 'static>(
    state: &BrowseState,
    game_running: bool,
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
        LoadStatus::Ready
            if !state.gamebanana_enabled && state.bundle.source_spans.is_empty() =>
        {
            col()
            .w_full()
            .grow(1.0)
            .center()
            .gap(12.0)
            .child(
                text("No mod sources enabled. Re-enable GameBanana or add a dmm-source registry.")
                    .font(type_::BODY)
                    .color(p.text_muted),
            )
            .child(
                Button::new("Manage registries")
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
        LoadStatus::Ready => {
            let max_scroll = Arc::clone(&state.max_scroll_bits);
            let scroll_epoch = state.scroll_epoch;
            let last_ms = Arc::clone(&state.last_scroll_ms);
            let read = hooks.read;
            let pal = *p;
            let kit_cl = kit.clone();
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
                .child(
                    col()
                        .key("browse-rows")
                        .w_full()
                        .growth(GrowthSpec::default())
                        .virtual_rows_version(state.list_version)
                        .virtual_rows(
                            state.filtered.len(),
                            ROW_HEIGHT,
                            move |s: &S, i| read(s).row_key(i),
                            move |s: &S, i| {
                                read(s).build_row(i, &pal, &kit_cl, game_running, hooks)
                            },
                        ),
                )
        }
    }
}
