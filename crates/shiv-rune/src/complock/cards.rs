//! CompLock cards: pack options, HUD damage numbers, gameinfo, preview drawer, and before/after compare.

use std::sync::Arc;

use rune::tok::{radius, type_};
use rune::{Cursor, El, Link, LinkPaint, Span, SurfaceFit, col, el, icon, rich, row, spacer, text};
use rune_kit::{Button, ButtonVariant, Collapsible, ControlSize, Kit, SegmentedControl, Switch};
use shiv_app::runtime::{open_system_link, spawn_open_link};
use shiv_core::complock::{
    Choice, DISCORD_URL, GameinfoCard, HOPPCX_URL, Hud, JCSTANI_URL, KOFI_URL, PackLoad,
    PackOption, SITE_URL, site_url,
};

use super::fov_receipt::fov_studio;
use super::preview::{choice_tile, hpbars_action_bar, option_preview_drawer};
use super::{
    CARD_TITLE, CompLockLayout, CompLockSection, CompLockState, Hooks, KICKER, METRIC, MICRO_MONO,
    PAGE_TITLE,
};
use crate::i18n;
use crate::icons;
use crate::performance::{self, PerfState};
use crate::theme::Palette;
use crate::ui_kit;

pub(super) fn section_bar<S: 'static>(
    active_section: CompLockSection,
    feed_w: f32,
    p: &Palette,
    kit: &Kit,
    lens: fn(&mut S) -> &mut CompLockState,
) -> El {
    if feed_w < 540.0 {
        let mut bar = row().key("complock-sections").w_full().gap(6.0).wrap();
        for (i, &sec) in CompLockSection::ALL.iter().enumerate() {
            let active = sec == active_section;
            bar = bar.child(
                el().key(format!("cl-sec-tab-{i}"))
                    .h(28.0)
                    .px(10.0)
                    .center()
                    .cursor(Cursor::Pointer)
                    .radius(radius::SM)
                    .fill(if active { p.accent_soft } else { p.pill })
                    .border(
                        1.0,
                        if active {
                            p.accent.alpha(0.55)
                        } else {
                            p.border
                        },
                    )
                    .hover_fill(if active {
                        p.accent.alpha(0.22)
                    } else {
                        p.pill_hover
                    })
                    .child(text(sec.label()).font(type_::LABEL).color(if active {
                        p.accent
                    } else {
                        p.text_muted
                    }))
                    .on_press(move |s: &mut S| {
                        let c = lens(s);
                        c.section = sec;
                        c.sync_damage_anim();
                    }),
            );
        }
        return bar;
    }

    let labels: Vec<&'static str> = CompLockSection::ALL
        .into_iter()
        .map(CompLockSection::label)
        .collect();
    let idx = CompLockSection::ALL
        .iter()
        .position(|&sec| sec == active_section)
        .unwrap_or(0);
    el().key("complock-sections").child(
        SegmentedControl::new(&labels, Some(idx))
            .fit()
            .as_tabs()
            .on_pick(move |s: &mut S, i, _| {
                if let Some(&sec) = CompLockSection::ALL.get(i) {
                    let c = lens(s);
                    c.section = sec;
                    c.sync_damage_anim();
                }
            })
            .build(kit),
    )
}

pub(super) fn build_complock_intro() -> (String, Vec<(std::ops::Range<usize>, &'static str)>) {
    let sponsor = i18n::complock_sponsor_link();
    let mut sentence = String::new();
    let mut links = Vec::with_capacity(5);
    for part in rune_i18n::parts(i18n::complock_intro_template()) {
        match part {
            rune_i18n::Part::Text(literal) => sentence.push_str(literal),
            rune_i18n::Part::Arg(name) => {
                let target = match name {
                    "hoppcx" => Some(("HoppCX", HOPPCX_URL)),
                    "jcstani" => Some(("jcStani", JCSTANI_URL)),
                    "site" => Some(("deadlockconfig.com", SITE_URL)),
                    "discord" => Some(("Discord", DISCORD_URL)),
                    "sponsor" => Some((sponsor, KOFI_URL)),
                    _ => None,
                };
                if let Some((label, url)) = target {
                    let start = sentence.len();
                    sentence.push_str(label);
                    links.push((start..sentence.len(), url));
                }
            }
        }
    }
    (sentence, links)
}

pub(super) fn complock_header<S: 'static>(
    state: &CompLockState,
    p: &Palette,
    kit: &Kit,
    hooks: Hooks<S>,
) -> El {
    let pack = &state.pack;
    let mut top = row().w_full().gap(12.0).center_y().wrap().child(
        el().grow(1.0)
            .min_w(0.0)
            .child(text(i18n::complock_title()).font(PAGE_TITLE).color(p.text)),
    );
    if !pack.game().is_empty() {
        top = top.child(
            el().h(28.0)
                .px(11.0)
                .center()
                .radius(radius::SM)
                .fill(p.pill)
                .border(1.0, p.border)
                .child(
                    text(i18n::build_pill(pack.game(), pack.fetched()))
                        .font(MICRO_MONO)
                        .color(p.text_muted),
                ),
        );
    }
    let busy = state.pack_store.is_busy();
    let refresh_fn = hooks.refresh_pack;
    let mut refresh_btn = Button::new(if busy {
        i18n::updates_checking()
    } else {
        i18n::installed_check_updates()
    })
    .icon(&icons::REFRESH)
    .variant(ButtonVariant::Outline)
    .control_size(ControlSize::Regular)
    .on_press(move |s: &mut S| refresh_fn(s));
    if busy {
        refresh_btn = refresh_btn.state(rune_kit::State::Disabled);
    }
    top = top.child(el().key("complock-refresh").child(refresh_btn.build(kit)));

    let (intro_text, intro_links) = build_complock_intro();
    let spans: Vec<Span> = intro_links
        .iter()
        .map(|(range, _)| {
            Span::new(range.start, range.end)
                .color(p.accent)
                .weight(550.0)
        })
        .collect();
    let hover = LinkPaint::new().color(p.accent).underline(p.accent);
    let mut intro = rich(intro_text, spans)
        .key("complock-intro")
        .font(type_::BODY)
        .color(p.text_muted)
        .w_full()
        .wrap()
        .on_link(|_: &mut S, url, _| {
            spawn_open_link(
                "shiv-rune-link",
                url.to_owned(),
                Arc::new(open_system_link),
                |_| {},
            );
        });
    for (range, url) in intro_links {
        intro = intro.link(Link::new(range, url).href(url).hover(hover));
    }

    col().w_full().gap(5.0).child(top).child(intro)
}

#[allow(
    clippy::too_many_arguments,
    reason = "card builder passes studio state, perf state, theme, kit, and action hooks"
)]
pub(super) fn option_group<S: 'static>(
    state: &CompLockState,
    perf: &PerfState,
    pack: &Arc<PackLoad>,
    grp: &shiv_core::complock::Group,
    group_opts: &[&PackOption],
    game_running: bool,
    layout: CompLockLayout,
    p: &Palette,
    kit: &Kit,
    hooks: Hooks<S>,
    perf_hooks: performance::Hooks<S>,
) -> El {
    let lens = hooks.write;
    let group_id = grp.id.clone();
    let open = !state.collapsed_groups.contains(&group_id);
    let active_in_group = group_opts
        .iter()
        .filter(|o| state.enabled.contains(&o.id))
        .count();
    let title = i18n::group_title(&grp.id, &grp.title).into_owned();

    let cards = if open {
        let desc = i18n::group_desc(&grp.id, &grp.text).into_owned();
        let mut cards = col().w_full().gap(10.0).pt(6.0).child(
            text(desc)
                .font(type_::LABEL)
                .color(p.text_muted)
                .w_full()
                .wrap(),
        );
        for opt in group_opts {
            cards = cards.child(option_card(
                state,
                perf,
                Arc::clone(pack),
                opt,
                game_running,
                layout,
                p,
                kit,
                hooks,
                perf_hooks,
            ));
        }
        cards
    } else {
        el()
    };

    el().key(format!("group-{}", grp.id))
        .w_full()
        .pt(4.0)
        .child(
            Collapsible::new(title, open)
                .arrow_always()
                .arrow_end()
                .trailing(
                    el().px(8.0)
                        .py(2.0)
                        .radius(4.0)
                        .fill(if active_in_group > 0 {
                            p.accent_soft
                        } else {
                            p.pill
                        })
                        .border(
                            1.0,
                            if active_in_group > 0 {
                                p.accent.alpha(0.35)
                            } else {
                                p.border
                            },
                        )
                        .child(
                            text(format!("{active_in_group}/{}", group_opts.len()))
                                .font(MICRO_MONO)
                                .color(if active_in_group > 0 {
                                    p.accent
                                } else {
                                    p.text_subtle
                                }),
                        ),
                )
                .child(cards)
                .on_toggle(move |s: &mut S| {
                    lens(s).toggle_group_collapsed(&group_id);
                    (hooks.save_ui_prefs)(s);
                })
                .build(kit),
        )
}

#[allow(
    clippy::too_many_arguments,
    reason = "card builder passes studio state, perf state, theme, kit, and action hooks"
)]
pub(super) fn gameinfo_card<S: 'static>(
    state: &CompLockState,
    perf: &PerfState,
    gi: &GameinfoCard,
    game_running: bool,
    layout: CompLockLayout,
    p: &Palette,
    kit: &Kit,
    lens: fn(&mut S) -> &mut CompLockState,
    perf_hooks: performance::Hooks<S>,
) -> El {
    let pw = perf_hooks.write;
    let pack_arc = Arc::clone(&state.pack);
    let fov_val = state.fov_value.clone();
    let stage_btn = el().key("cl-stage-gameinfo").child(
        Button::new(if perf.complock_disk.is_active() {
            i18n::complock_restage_gameinfo()
        } else {
            i18n::complock_stage_gameinfo()
        })
        .variant(ButtonVariant::Outline)
        .control_size(ControlSize::Regular)
        .on_press(move |s: &mut S| pw(s).stage_complock_profile(&pack_arc, &fov_val))
        .build(kit),
    );
    let mut undo_btn = Button::new(i18n::complock_undo_gameinfo())
        .variant(ButtonVariant::Ghost)
        .control_size(ControlSize::Regular)
        .on_press(move |s: &mut S| performance::restore_gameinfo(s, perf_hooks));
    if !perf.has_gameinfo_backup || game_running || perf.apply_phase.is_applying() {
        undo_btn = undo_btn.state(rune_kit::State::Disabled);
    }

    let mut actions = row().gap(6.0).center_y().wrap();
    if perf.complock_disk.is_outdated() {
        actions = actions.child(ui_kit::pill(
            i18n::installed_badge_update_available(),
            p.warn_soft,
            p.warn.alpha(0.45),
            p.warn,
        ));
    }
    actions = actions
        .child(stage_btn)
        .child(el().key("cl-undo-gameinfo").child(undo_btn.build(kit)));

    let hdr = card_header_row(
        &gi.title,
        gi.text.as_deref(),
        gi.avg.as_deref(),
        gi.low.as_deref(),
        Some(i18n::always_included()),
        p,
    );
    let header_block = if layout.card_inner_w < 520.0 {
        col().w_full().gap(10.0).child(hdr).child(actions)
    } else {
        row()
            .w_full()
            .gap(12.0)
            .center_y()
            .child(el().grow(1.0).min_w(0.0).child(hdr))
            .child(actions)
    };

    let mut card = col()
        .key("card-gameinfo")
        .w_full()
        .padding(18.0)
        .gap(14.0)
        .radius(radius::MD)
        .continuous_corners()
        .fill(p.surface)
        .border(1.0, p.border)
        .child(header_block);

    if let Some(fov) = &gi.fov {
        card = card.child(fov_studio(
            state,
            fov,
            layout.preview_w,
            layout.preview_h,
            p,
            kit,
            lens,
        ));
    }

    card
}

fn hud_choices_grid<S: 'static>(
    state: &CompLockState,
    hud: &Hud,
    card_inner_w: f32,
    p: &Palette,
    lens: fn(&mut S) -> &mut CompLockState,
) -> El {
    let mut choices_row = if card_inner_w < 460.0 {
        col().w_full().gap(8.0)
    } else {
        row().w_full().gap(10.0)
    };
    for (idx, choice) in hud.choices.iter().enumerate() {
        let active = state.hud_choice == idx;
        choices_row = choices_row.child(damage_choice_card(
            state,
            choice,
            active,
            p,
            move |s: &mut S| lens(s).select_hud_choice(idx),
        ));
    }
    choices_row
}

#[allow(
    clippy::too_many_arguments,
    reason = "card builder passes studio state, perf state, layout, theme, kit, and action hooks"
)]
pub(super) fn hud_card<S: 'static>(
    state: &CompLockState,
    perf: &PerfState,
    pack: Arc<PackLoad>,
    hud: &Hud,
    game_running: bool,
    layout: CompLockLayout,
    p: &Palette,
    kit: &Kit,
    hooks: Hooks<S>,
    perf_hooks: performance::Hooks<S>,
) -> El {
    let lens = hooks.write;
    let choices_row = hud_choices_grid(state, hud, layout.card_inner_w, p, lens);

    let extra_flags = state.active_hud_flags();
    let enhanced_el = hud_enhanced_row(state, hud, &extra_flags, p, kit, lens);
    let hud_pak_action = state.selected_hud_pak().map_or_else(el, |pak| {
        let btn_title = if state.hud_enhanced {
            pak.title.as_str()
        } else {
            hud.title.as_str()
        };
        performance::pack_action_button(
            perf,
            "complock-hud",
            btn_title,
            pak,
            performance::PackSource::HudChoice {
                choice: state.hud_choice,
                enhanced: state.hud_enhanced,
                extra_flags,
            },
            &state.fov_value,
            pack,
            game_running,
            p,
            kit,
            perf_hooks,
        )
    });

    let shots_open = state.hud_gallery_open;
    let header_actions = row().gap(8.0).center_y().child(hud_pak_action);

    let hud_hdr = card_header_row(
        &hud.title,
        hud.text.as_deref(),
        hud.avg.as_deref(),
        hud.low.as_deref(),
        Some(i18n::always_included()),
        p,
    );
    let hud_header_block = if layout.card_inner_w < 520.0 {
        col()
            .w_full()
            .gap(10.0)
            .child(hud_hdr)
            .child(header_actions)
    } else {
        row()
            .w_full()
            .gap(12.0)
            .center_y()
            .child(el().grow(1.0).min_w(0.0).child(hud_hdr))
            .child(header_actions)
    };

    let mut card = col()
        .key("card-hud")
        .w_full()
        .padding(18.0)
        .gap(12.0)
        .radius(radius::MD)
        .continuous_corners()
        .fill(p.surface)
        .border(1.0, p.border)
        .child(hud_header_block)
        .child(
            text(i18n::damage_numbers())
                .font(KICKER)
                .color(p.text_subtle),
        )
        .child(choices_row)
        .child(enhanced_el);

    if !hud.shots.is_empty() {
        card = card.child(preview_toggle_bar(
            "hud-gallery-toggle".to_owned(),
            if shots_open {
                i18n::hud_shots_hide()
            } else {
                i18n::hud_shots_show()
            },
            shots_open,
            p,
            move |s: &mut S| {
                let c = lens(s);
                c.hud_gallery_open = !c.hud_gallery_open;
                (hooks.save_ui_prefs)(s);
            },
        ));
    }

    if shots_open && !hud.shots.is_empty() {
        card = card.child(hud_shots_strip(state, hud, layout.card_inner_w, p));
    }

    card
}

fn hud_enhanced_row<S: 'static>(
    state: &CompLockState,
    hud: &Hud,
    extra_flags: &[String],
    p: &Palette,
    kit: &Kit,
    lens: fn(&mut S) -> &mut CompLockState,
) -> El {
    let active = state.hud_enhanced;
    let refs: Vec<&str> = extra_flags.iter().map(String::as_str).collect();
    let enhanced_info = state.pack.enhanced_hud().and_then(|enh| {
        enh.pak_for_flags(hud, state.hud_choice, &refs)?;
        Some((enh, enh.matches_upstream(hud, state.hud_choice, &refs)))
    });
    let available = enhanced_info.is_some();
    let mut toggle = Switch::new(active && available)
        .label(i18n::complock_hud_enhanced())
        .hide_label()
        .on_toggle(move |s: &mut S| lens(s).toggle_hud_enhanced());
    if !available {
        toggle = toggle.state(rune_kit::State::Disabled);
    }

    let mut title_row = row().w_full().gap(8.0).center_y().child(
        text(i18n::complock_hud_enhanced())
            .font(type_::LABEL)
            .color(if active && available {
                p.accent
            } else {
                p.text
            }),
    );
    if let Some((enh, matches_upstream)) = enhanced_info {
        for item in &enh.enhancements {
            title_row = title_row.child(status_chip(&item.title, active, p));
        }
        if !matches_upstream {
            title_row = title_row.child(ui_kit::pill(
                i18n::complock_hud_enhanced_syncing(),
                p.warn_soft,
                p.warn.alpha(0.4),
                p.warn,
            ));
        }
    } else {
        title_row = title_row.child(status_chip(
            i18n::complock_hud_enhanced_unavailable(),
            false,
            p,
        ));
    }

    row()
        .key("hud-enhanced-row")
        .w_full()
        .padding(12.0)
        .gap(12.0)
        .center_y()
        .radius(radius::SM)
        .fill(if active && available {
            p.surface_raised
        } else {
            p.sunken
        })
        .border(
            1.0,
            if active && available {
                p.accent
            } else {
                p.border
            },
        )
        .child(el().key("hud-enhanced-toggle").child(toggle.build(kit)))
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .shrink()
                .gap(3.0)
                .child(title_row)
                .child(
                    text(i18n::complock_hud_enhanced_desc())
                        .font(type_::LABEL)
                        .color(p.text_muted)
                        .w_full()
                        .wrap(),
                ),
        )
}

fn damage_choice_card<S: 'static>(
    state: &CompLockState,
    choice: &Choice,
    active: bool,
    p: &Palette,
    on_pick: impl Fn(&mut S) + 'static,
) -> El {
    let mut poster_inner = el().w_full().h_full().fill(p.sunken);

    if let Some(anim_px) = state.damage_anim.pixels_for(&choice.id) {
        poster_inner = poster_inner.pixels_fit(anim_px, SurfaceFit::Fill);
    } else if let Some(poster) = choice.poster.as_deref()
        && let Some(url) = site_url(poster)
    {
        if let Some(px) = state.preview_pixels.get(&url) {
            poster_inner = poster_inner.pixels_fit(px, SurfaceFit::Fill);
        } else {
            state.preview_pool.request(&url);
        }
    }
    let poster_box = ui_kit::framed_media(
        radius::SM,
        1.0,
        if active { p.accent } else { p.border },
        p.sunken,
        poster_inner,
    )
    .w_full()
    .h(116.0);

    let gain = match (choice.avg.as_deref(), choice.low.as_deref()) {
        (Some(a), Some(l)) => Some(format!(
            "{a} {}  /  {l} {}",
            i18n::avg_metric(),
            i18n::low_metric()
        )),
        (Some(a), None) => Some(format!("{a} {}", i18n::avg_metric())),
        _ => None,
    };

    let mut title_row = row().w_full().gap(6.0).center_y().child(
        text(choice.title.clone())
            .font(type_::LABEL)
            .color(if active { p.accent } else { p.text })
            .grow(1.0)
            .min_w(0.0)
            .shrink()
            .truncate(),
    );
    if let Some(raw_clip) = choice.clip_mp4.as_deref().or(choice.clip_webm.as_deref())
        && let Some(clip_url) = site_url(raw_clip)
    {
        title_row = title_row.child(
            el().key(format!("dmg-clip-{}", choice.id))
                .size(22.0, 22.0)
                .center()
                .cursor(rune::Cursor::Pointer)
                .radius(4.0)
                .fill(p.pill)
                .border(1.0, p.border)
                .hover_fill(p.pill_hover)
                .label(i18n::complock_damage_preview_watch_clip())
                .help(i18n::complock_damage_preview_watch_clip())
                .child(icon(&icons::EXTERNAL, 11.0).color(p.text_muted))
                .on_press(move |_: &mut S| {
                    spawn_open_link(
                        "shiv-rune-clip",
                        clip_url.clone(),
                        Arc::new(open_system_link),
                        |_| {},
                    );
                }),
        );
    }

    let mut card = col()
        .key(format!("dmg-card-{}", choice.id))
        .grow(1.0)
        .min_w(0.0)
        .padding(10.0)
        .gap(8.0)
        .cursor(rune::Cursor::Pointer)
        .radius(radius::SM)
        .fill(if active { p.surface_raised } else { p.sunken })
        .border(
            if active { 1.5 } else { 1.0 },
            if active { p.accent } else { p.border },
        )
        .hover_fill(p.surface_raised)
        .child(poster_box)
        .child(title_row);

    if let Some(g) = gain {
        card = card.child(text(g).font(MICRO_MONO).color(p.ok));
    }

    card.on_press(on_pick)
}

fn hud_shots_strip(state: &CompLockState, hud: &Hud, card_inner_w: f32, p: &Palette) -> El {
    let cols = if card_inner_w < 420.0 { 2 } else { 4 };
    let mut rows = col().w_full().gap(10.0);
    for chunk in hud.shots.chunks(cols) {
        let mut strip = row().w_full().gap(10.0);
        for shot in chunk {
            let mut img_inner = el().w_full().h_full().fill(p.sunken);
            if let Some(url) = site_url(&shot.src) {
                if let Some(px) = state.preview_pixels.get(&url) {
                    img_inner = img_inner.pixels_fit(px, SurfaceFit::Fit);
                } else {
                    state.preview_pool.request(&url);
                }
            }
            let img_box = ui_kit::framed_media(radius::SM, 1.0, p.border, p.sunken, img_inner)
                .w_full()
                .h(92.0);
            strip = strip.child(
                col()
                    .grow(1.0)
                    .min_w(0.0)
                    .shrink()
                    .gap(5.0)
                    .child(img_box)
                    .child(
                        text(shot.title.clone())
                            .font(type_::LABEL)
                            .color(p.text)
                            .w_full()
                            .truncate(),
                    )
                    .child(
                        text(shot.caption.clone())
                            .font(MICRO_MONO)
                            .color(p.text_muted)
                            .w_full()
                            .wrap(),
                    ),
            );
        }
        rows = rows.child(strip);
    }
    rows
}

fn option_installed_on_disk(opt_id: &str, perf: &PerfState) -> bool {
    if opt_id == "hpbars" && perf.builder_hpbars.is_some() {
        return true;
    }
    perf.installed_packs
        .get(&format!("complock-{opt_id}"))
        .is_some_and(|info| info.enabled)
}

fn preview_toggle_bar<S: 'static>(
    key: String,
    label: &'static str,
    open: bool,
    p: &Palette,
    on_press: impl Fn(&mut S) + 'static,
) -> El {
    let chevron = if open {
        &icons::CHEVRON_DOWN
    } else {
        &icons::CHEVRON_RIGHT
    };
    row()
        .key(key)
        .w_full()
        .gap(8.0)
        .px(12.0)
        .py(8.0)
        .center_y()
        .cursor(Cursor::Pointer)
        .radius(radius::SM)
        .fill(if open {
            p.surface_raised
        } else {
            p.accent_soft
        })
        .border(
            1.0,
            if open {
                p.border_strong
            } else {
                p.accent.alpha(0.55)
            },
        )
        .hover_fill(if open {
            p.pill_hover
        } else {
            p.accent.alpha(0.22)
        })
        .press_scale(0.995)
        .child(icon(chevron, 13.0).color(p.accent))
        .child(
            text(label)
                .font(type_::LABEL)
                .color(if open { p.text } else { p.accent }),
        )
        .child(spacer())
        .on_press(on_press)
}

fn option_choices_row<S: 'static>(
    state: &CompLockState,
    opt: &PackOption,
    enabled: bool,
    card_inner_w: f32,
    p: &Palette,
    lens: fn(&mut S) -> &mut CompLockState,
) -> El {
    let active_choice = state.option_choices.get(&opt.id).map(String::as_str);
    let mut choice_row = if card_inner_w < 460.0 {
        col().w_full().gap(8.0)
    } else {
        row().w_full().gap(10.0)
    };
    for c in &opt.choices {
        let selected = enabled && active_choice == Some(c.id.as_str());
        let oid = opt.id.clone();
        let cid = c.id.clone();
        choice_row = choice_row.child(choice_tile(
            format!("opt-choice-{}-{}", opt.id, c.id),
            c,
            selected,
            p,
            move |s: &mut S| lens(s).select_option_choice(&oid, &cid),
        ));
    }
    choice_row
}

fn option_card_info(opt: &PackOption, enabled: bool, p: &Palette) -> El {
    col()
        .grow(1.0)
        .min_w(0.0)
        .shrink()
        .gap(3.0)
        .child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .wrap()
                .child(text(opt.title.clone()).font(CARD_TITLE).color(p.text))
                .child(status_chip(
                    if enabled {
                        i18n::enabled_badge()
                    } else {
                        i18n::off_badge()
                    },
                    enabled,
                    p,
                )),
        )
        .child(
            text(opt.text.clone().unwrap_or_default())
                .font(type_::BODY)
                .color(p.text_muted)
                .w_full()
                .wrap(),
        )
}

#[allow(
    clippy::too_many_arguments,
    reason = "card builder passes studio state, perf state, layout, theme, kit, and action hooks"
)]
fn option_card<S: 'static>(
    state: &CompLockState,
    perf: &PerfState,
    pack: Arc<PackLoad>,
    opt: &PackOption,
    game_running: bool,
    layout: CompLockLayout,
    p: &Palette,
    kit: &Kit,
    hooks: Hooks<S>,
    perf_hooks: performance::Hooks<S>,
) -> El {
    let lens = hooks.write;
    let installed_on_disk = option_installed_on_disk(&opt.id, perf);
    let enabled = state.enabled.contains(&opt.id) || installed_on_disk;
    let has_preview = (opt.before.is_some() && opt.after.is_some()) || !opt.pics.is_empty();
    let preview_open = has_preview && !state.collapsed_previews.contains(&opt.id);

    let mut card = col()
        .key(format!("opt-{}", opt.id))
        .w_full()
        .padding(16.0)
        .gap(10.0)
        .radius(radius::MD)
        .continuous_corners()
        .fill(if enabled { p.surface_raised } else { p.surface })
        .border_sides(
            [1.0, 1.0, 1.0, if enabled { 3.0 } else { 1.0 }],
            if enabled { p.accent } else { p.border },
        )
        .child(option_card_top(
            state,
            perf,
            pack,
            opt,
            enabled,
            game_running,
            layout.card_inner_w,
            p,
            kit,
            lens,
            perf_hooks,
        ));

    if opt.id == "hpbars" {
        card = card.child(hpbars_action_bar(
            perf,
            &opt.title,
            game_running,
            p,
            kit,
            hooks,
        ));
    }

    if let Some(warn) = opt.warn.as_deref() {
        card = card.child(
            el().w_full()
                .px(10.0)
                .py(7.0)
                .radius(radius::SM)
                .fill(p.warn_soft)
                .border(1.0, p.warn.alpha(0.35))
                .child(
                    text(warn.to_owned())
                        .font(type_::LABEL)
                        .color(p.warn)
                        .w_full()
                        .wrap(),
                ),
        );
    }

    if !opt.choices.is_empty() {
        card = card.child(option_choices_row(
            state,
            opt,
            enabled,
            layout.card_inner_w,
            p,
            lens,
        ));
    }

    if has_preview {
        let opt_id_prev = opt.id.clone();
        let split_default = opt.split.unwrap_or(50);
        card = card.child(preview_toggle_bar(
            format!("opt-preview-btn-{}", opt.id),
            if preview_open {
                i18n::preview_hide()
            } else {
                i18n::preview_show()
            },
            preview_open,
            p,
            move |s: &mut S| {
                lens(s).toggle_preview(&opt_id_prev, split_default);
                (hooks.save_ui_prefs)(s);
            },
        ));
    }

    if preview_open {
        card = card.child(option_preview_drawer(
            state,
            opt,
            layout.preview_w,
            layout.preview_h,
            p,
            kit,
            lens,
        ));
    }

    card
}

#[allow(
    clippy::too_many_arguments,
    reason = "card header builder passes studio state, perf state, width, theme, kit, and action hooks"
)]
fn option_card_top<S: 'static>(
    state: &CompLockState,
    perf: &PerfState,
    pack: Arc<PackLoad>,
    opt: &PackOption,
    enabled: bool,
    game_running: bool,
    card_inner_w: f32,
    p: &Palette,
    kit: &Kit,
    lens: fn(&mut S) -> &mut CompLockState,
    perf_hooks: performance::Hooks<S>,
) -> El {
    let opt_id = opt.id.clone();
    let toggle = el().key(format!("opt-toggle-{}", opt.id)).child(
        Switch::new(enabled)
            .label(opt.title.clone())
            .hide_label()
            .on_toggle(move |s: &mut S| lens(s).toggle_option(&opt_id))
            .build(kit),
    );

    let active_choice = state.option_choices.get(&opt.id).map(String::as_str);
    let selected_pak = opt.pak.as_ref().or_else(|| {
        active_choice.and_then(|cid| {
            opt.choices
                .iter()
                .find(|c| c.id == cid)
                .and_then(|c| c.pak.as_ref())
        })
    });

    let info_col = option_card_info(opt, enabled, p);
    let action_btn = selected_pak.map(|pak| {
        let source = performance::PackSource::Option {
            opt_id: opt.id.clone(),
            choice_id: opt
                .pak
                .is_none()
                .then(|| active_choice.map(ToOwned::to_owned))
                .flatten(),
        };
        performance::pack_action_button(
            perf,
            &format!("complock-{}", opt.id),
            &opt.title,
            pak,
            source,
            &state.fov_value,
            pack,
            game_running,
            p,
            kit,
            perf_hooks,
        )
    });

    if card_inner_w < 460.0 {
        let mut right_row = row().w_full().gap(10.0).center_y().pl(40.0);
        if let Some(btn) = action_btn {
            right_row = right_row.child(btn);
        }
        right_row = right_row.child(spacer()).child(metrics_column(
            opt.avg.as_deref(),
            opt.low.as_deref(),
            p,
        ));
        col()
            .w_full()
            .gap(8.0)
            .child(
                row()
                    .w_full()
                    .gap(12.0)
                    .center_y()
                    .child(toggle)
                    .child(info_col),
            )
            .child(right_row)
    } else {
        let mut top = row()
            .w_full()
            .gap(12.0)
            .center_y()
            .child(toggle)
            .child(info_col)
            .child(metrics_column(opt.avg.as_deref(), opt.low.as_deref(), p));

        if let Some(btn) = action_btn {
            top = top.child(btn);
        }

        top
    }
}

pub(super) fn card_header_row(
    title: &str,
    subtitle: Option<&str>,
    avg: Option<&str>,
    low: Option<&str>,
    badge: Option<&str>,
    p: &Palette,
) -> El {
    let mut title_row = row()
        .w_full()
        .gap(8.0)
        .center_y()
        .child(text(title.to_owned()).font(CARD_TITLE).color(p.text));
    if let Some(b) = badge {
        title_row = title_row.child(status_chip(b, true, p));
    }

    let mut left = col()
        .grow(1.0)
        .min_w(0.0)
        .shrink()
        .gap(3.0)
        .child(title_row);
    if let Some(sub) = subtitle {
        left = left.child(
            text(sub.to_owned())
                .font(type_::BODY)
                .color(p.text_muted)
                .w_full()
                .wrap(),
        );
    }

    row()
        .w_full()
        .gap(12.0)
        .center_y()
        .child(left)
        .child(metrics_column(avg, low, p))
}

pub(super) fn status_chip(label: &str, active: bool, p: &Palette) -> El {
    el().px(7.0)
        .py(2.0)
        .radius(4.0)
        .fill(if active { p.ok_soft } else { p.pill })
        .border(1.0, if active { p.ok.alpha(0.45) } else { p.border })
        .child(text(label.to_owned()).font(MICRO_MONO).color(if active {
            p.ok
        } else {
            p.text_subtle
        }))
}

pub(super) fn metrics_column(avg: Option<&str>, low: Option<&str>, p: &Palette) -> El {
    let mut c = col().gap(2.0);
    if let Some(v) = avg {
        c = c.child(
            text(format!("{v} {}", i18n::avg_metric()))
                .font(METRIC)
                .color(metric_color(v, p)),
        );
    }
    if let Some(v) = low {
        c = c.child(
            text(format!("{v} {}", i18n::low_metric()))
                .font(MICRO_MONO)
                .color(metric_color(v, p)),
        );
    }
    c
}

fn metric_color(v: &str, p: &Palette) -> rune::Color {
    if v.starts_with('+') {
        p.ok
    } else if v.starts_with('\u{00b1}') {
        p.text_muted
    } else {
        p.danger
    }
}
