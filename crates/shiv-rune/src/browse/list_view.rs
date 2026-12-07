//! Browse catalog header, filters (sources, categories, heroes, sort), and virtualized mod rows.

use std::sync::Arc;
use std::sync::atomic::Ordering;

use rune::tok::{radius, type_};
use rune::{Cursor, El, GrowthSpec, ScrollPos, ScrollSpec, col, el, icon, row, spacer, text};
use rune_kit::{
    Button, ButtonVariant, ControlSize, Kit, Progress, ScrollBar, SegmentedControl, Switch,
};
use shiv_api::{ModDto, SortKey};
use shiv_app::format::{fmt_count, fmt_count_with_suffix};
use shiv_app::source_filter::SourceKey;

use super::worker::{start_add_files, start_install};
use super::{
    BrowseState, CARD_TITLE, CategoryFilter, Hooks, LoadStatus, METRIC, ROW_HEIGHT, SORTS,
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
                            i18n::installing_label().to_owned()
                        } else if let Some((cur, total)) = inst.file_step {
                            format!("{cur}/{total} · {}%", inst.pct)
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
                            .child(text(i18n::cancel()).font(type_::LABEL).color(p.text_muted))
                            .on_press(move |s: &mut S| write(s).cancel_install(&cid)),
                    ),
            )
            .child(
                Progress::new((!inst.installing).then_some(f32::from(inst.pct) / 100.0)).build(kit),
            );
    }

    if state.installed_ids.contains(&mod_dto.id) {
        let badge = ui_kit::pill(i18n::installed_label(), p.ok_soft, p.ok.alpha(0.45), p.ok);
        if state.unavailable_reasons.contains_key(&mod_dto.id) {
            return badge;
        }
        let mid = mod_dto.id.clone();
        let mut files_btn = Button::new(i18n::browse_files_label())
            .variant(ButtonVariant::Outline)
            .control_size(ControlSize::Small)
            .on_press(move |s: &mut S| start_add_files(s, mid.clone(), hooks));
        if game_running {
            files_btn = files_btn.state(rune_kit::State::Disabled);
        }
        return row().gap(6.0).center_y().child(badge).child(
            el().key(format!("br-files-{}", mod_dto.id))
                .child(files_btn.build(kit)),
        );
    }

    if let Some(reason) = state.unavailable_reasons.get(&mod_dto.id) {
        return el().help(reason.clone()).child(ui_kit::pill(
            i18n::browse_no_download(),
            p.pill,
            p.border,
            p.text_subtle,
        ));
    }

    let mid = mod_dto.id.clone();
    let mut btn = Button::new(i18n::install_label())
        .variant(ButtonVariant::Outline)
        .control_size(ControlSize::Regular)
        .on_press(move |s: &mut S| start_install(s, mid.clone(), hooks));
    if game_running {
        btn = btn.state(rune_kit::State::Disabled);
    }
    el().key(format!("br-install-{}", mod_dto.id))
        .child(btn.build(kit))
}

pub(super) fn row_details(mod_dto: &ModDto, blurb: Option<&str>, p: &Palette) -> El {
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
            i18n::nsfw_label(),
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
    if let Some(blurb) = blurb {
        stack = stack.child(
            text(blurb.to_owned())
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
                    text(fmt_count_with_suffix(
                        mod_dto.download_count,
                        i18n::downloads_label(),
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
                    text(fmt_count_with_suffix(mod_dto.likes, i18n::likes_label()))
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
                    .label(i18n::show_nsfw_label())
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
        n => i18n::browse_hero_count(n),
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
                .child(
                    text(i18n::browse_filter_hero())
                        .font(KICKER)
                        .color(p.text_subtle),
                )
                .child(spacer())
                .child(
                    Button::new(i18n::browse_all_heroes_btn())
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
    let total = state.cached_source_total;
    let opts = &state.cached_source_options;

    let mut r = row()
        .key("source-row")
        .w_full()
        .gap(6.0)
        .center_y()
        .child(icon(&icons::DATABASE, 13.0).color(p.text_subtle));
    for (i, (key, fallback_label)) in opts.keys.iter().zip(opts.labels.iter()).enumerate() {
        let active = state.active_source == *key;
        let label = match key {
            SourceKey::All => format!("{} ({})", i18n::source_all(), fmt_count(total as u64)),
            SourceKey::Catalog => format!(
                "{} ({})",
                i18n::source_gamebanana(),
                fmt_count(state.bundle.catalog_len as u64)
            ),
            SourceKey::Added { .. } => fallback_label.clone(),
        };
        let key_tag = match key {
            SourceKey::All => "src-all".to_owned(),
            SourceKey::Catalog => "src-catalog".to_owned(),
            SourceKey::Added { source_id, .. } => format!("src-{i}-{source_id}"),
        };
        let key_cl = key.clone();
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
                    select_source(s, key_cl.clone());
                    tx.scroll_to_y("browse-scroll", 0.0);
                }),
        );
    }
    r.child(spacer()).child(
        el().key("manage-registries").child(
            Button::new(i18n::browse_manage_registries())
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
    let mut r = row().key("cat-row").gap(6.0).center_y();
    let mut active_in_quick = false;
    for pill in &state.cached_quick_categories {
        let active = state.category == pill.filter;
        active_in_quick |= active;
        let label = pill
            .label
            .as_deref()
            .unwrap_or_else(|| i18n::all_categories())
            .to_owned();
        r = r.child(category_pill_el(
            pill.key.as_ref().to_owned(),
            label,
            pill.filter.clone(),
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
        let more_label = extra_active.unwrap_or_else(|| i18n::browse_more());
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
            format!("{} ({})", i18n::browse_cat_sounds(), state.audio_count),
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
                .child(
                    text(i18n::browse_categories())
                        .font(KICKER)
                        .color(p.text_subtle),
                )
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
            col()
                .key("category-checklist-scroll")
                .w_full()
                .shrink()
                .min_h(0.0)
                .max_h(220.0)
                .scroll(ScrollSpec::default())
                .child(list.pr(12.0))
                .scroll_bar_styled(ui_kit::scrollbar_style(p, kit)),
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
                        .pr(14.0)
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
                .scroll_bar_styled(ui_kit::scrollbar_style(p, kit).row_pitch(ROW_HEIGHT))
        }
    }
}
