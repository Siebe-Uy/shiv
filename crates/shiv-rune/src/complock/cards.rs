//! CompLock cards: pack options, HUD damage numbers, gameinfo, preview drawer, and before/after compare.

use std::sync::Arc;

use rune::tok::{radius, type_};
use rune::{Cursor, El, Link, LinkPaint, Span, SurfaceFit, col, el, icon, rich, row, spacer, text};
use rune_kit::{
    Button, ButtonVariant, Collapsible, ControlSize, Divider, Kit, SegmentedControl, Switch,
};
use shiv_app::builder_bridge::BuilderKind;
use shiv_app::format::fmt_bytes;
use shiv_app::runtime::{open_system_link, spawn_open_link};
use shiv_core::complock::{
    BuilderPak, Choice, DISCORD_URL, GameinfoCard, HOPPCX_URL, Hud, JCSTANI_URL, KOFI_URL,
    PackLoad, PackOption, SITE_URL, site_url,
};

use super::fov_receipt::fov_studio;
use super::{
    CARD_TITLE, CompLockSection, CompLockState, Hooks, KICKER, METRIC, MICRO_MONO, PAGE_TITLE,
    PREVIEW_H, PREVIEW_W,
};
use crate::i18n;
use crate::icons;
use crate::performance::{self, PerfState};
use crate::theme::Palette;
use crate::ui_kit;

pub(super) fn section_bar<S: 'static>(
    active_section: CompLockSection,
    kit: &Kit,
    lens: fn(&mut S) -> &mut CompLockState,
) -> El {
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
    let mut top = row().w_full().gap(12.0).center_y().child(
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

#[allow(clippy::too_many_arguments)]
pub(super) fn option_group<S: 'static>(
    state: &CompLockState,
    perf: &PerfState,
    pack: &Arc<PackLoad>,
    grp: &shiv_core::complock::Group,
    group_opts: &[&PackOption],
    game_running: bool,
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
                .on_toggle(move |s: &mut S| lens(s).toggle_group_collapsed(&group_id))
                .build(kit),
        )
}

#[allow(clippy::too_many_arguments)]
pub(super) fn gameinfo_card<S: 'static>(
    state: &CompLockState,
    perf: &PerfState,
    gi: &GameinfoCard,
    game_running: bool,
    p: &Palette,
    kit: &Kit,
    lens: fn(&mut S) -> &mut CompLockState,
    perf_hooks: performance::Hooks<S>,
) -> El {
    let pw = perf_hooks.write;
    let pack_arc = Arc::clone(&state.pack);
    let fov_val = state.fov_value.clone();
    let stage_btn = el().key("cl-stage-gameinfo").child(
        Button::new(if perf.complock_active_on_disk {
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
    if !perf.has_gameinfo_backup || game_running || perf.applying {
        undo_btn = undo_btn.state(rune_kit::State::Disabled);
    }

    let mut actions = row().gap(6.0).center_y();
    if perf.complock_gameinfo_outdated {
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

    let mut card = col()
        .key("card-gameinfo")
        .w_full()
        .padding(18.0)
        .gap(14.0)
        .radius(radius::MD)
        .fill(p.surface)
        .border(1.0, p.border)
        .child(
            row()
                .w_full()
                .gap(12.0)
                .center_y()
                .child(el().grow(1.0).min_w(0.0).child(card_header_row(
                    &gi.title,
                    gi.text.as_deref(),
                    gi.avg.as_deref(),
                    gi.low.as_deref(),
                    Some(i18n::always_included()),
                    p,
                )))
                .child(actions),
        );

    if let Some(fov) = &gi.fov {
        card = card.child(fov_studio(state, fov, p, kit, lens));
    }

    card
}

#[allow(clippy::too_many_arguments)]
pub(super) fn hud_card<S: 'static>(
    state: &CompLockState,
    perf: &PerfState,
    pack: Arc<PackLoad>,
    hud: &Hud,
    game_running: bool,
    p: &Palette,
    kit: &Kit,
    lens: fn(&mut S) -> &mut CompLockState,
    perf_hooks: performance::Hooks<S>,
) -> El {
    let mut choices_row = row().w_full().gap(10.0);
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

    let mut card = col()
        .key("card-hud")
        .w_full()
        .padding(18.0)
        .gap(12.0)
        .radius(radius::MD)
        .fill(p.surface)
        .border(1.0, p.border)
        .child(
            row()
                .w_full()
                .gap(12.0)
                .center_y()
                .child(el().grow(1.0).min_w(0.0).child(card_header_row(
                    &hud.title,
                    hud.text.as_deref(),
                    hud.avg.as_deref(),
                    hud.low.as_deref(),
                    Some(i18n::always_included()),
                    p,
                )))
                .child(header_actions),
        )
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
            },
        ));
    }

    if shots_open && !hud.shots.is_empty() {
        card = card.child(hud_shots_strip(state, hud, p));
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
    let mut poster_box = el()
        .w_full()
        .h(116.0)
        .clip_rounded(radius::SM)
        .fill(p.sunken)
        .border(1.0, if active { p.accent } else { p.border });

    if let Some(anim_px) = state.damage_anim.pixels_for(&choice.id) {
        poster_box = poster_box.pixels_fit(anim_px, SurfaceFit::Fill);
    } else if let Some(poster) = choice.poster.as_deref()
        && let Some(url) = site_url(poster)
    {
        if let Some(px) = state.preview_pixels.get(&url) {
            poster_box = poster_box.pixels_fit(px, SurfaceFit::Fill);
        } else {
            state.preview_pool.request(&url);
        }
    }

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

fn hud_shots_strip(state: &CompLockState, hud: &Hud, p: &Palette) -> El {
    let mut rows = col().w_full().gap(10.0);
    for chunk in hud.shots.chunks(4) {
        let mut strip = row().w_full().gap(10.0);
        for shot in chunk {
            let mut img_box = el()
                .w_full()
                .h(92.0)
                .radius(radius::SM)
                .fill(p.sunken)
                .border(1.0, p.border);
            if let Some(url) = site_url(&shot.src) {
                if let Some(px) = state.preview_pixels.get(&url) {
                    img_box = img_box.pixels_fit(px, SurfaceFit::Fit);
                } else {
                    state.preview_pool.request(&url);
                }
            }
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

#[allow(clippy::too_many_arguments)]
fn option_card<S: 'static>(
    state: &CompLockState,
    perf: &PerfState,
    pack: Arc<PackLoad>,
    opt: &PackOption,
    game_running: bool,
    p: &Palette,
    kit: &Kit,
    hooks: Hooks<S>,
    perf_hooks: performance::Hooks<S>,
) -> El {
    let lens = hooks.write;
    let installed_on_disk = option_installed_on_disk(&opt.id, perf);
    let enabled = state.enabled.contains(&opt.id) || installed_on_disk;
    let has_preview = (opt.before.is_some() && opt.after.is_some()) || !opt.pics.is_empty();
    let preview_open = has_preview && state.expanded_previews.contains(&opt.id);

    let mut card = col()
        .key(format!("opt-{}", opt.id))
        .w_full()
        .padding(16.0)
        .gap(10.0)
        .radius(radius::MD)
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
        let active_choice = state.option_choices.get(&opt.id).map(String::as_str);
        let mut choice_row = row().w_full().gap(10.0);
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
        card = card.child(choice_row);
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
            move |s: &mut S| lens(s).toggle_preview(&opt_id_prev, split_default),
        ));
    }

    if preview_open {
        card = card.child(option_preview_drawer(state, opt, p, kit, lens));
    }

    card
}

#[allow(clippy::too_many_arguments)]
fn option_card_top<S: 'static>(
    state: &CompLockState,
    perf: &PerfState,
    pack: Arc<PackLoad>,
    opt: &PackOption,
    enabled: bool,
    game_running: bool,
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

    let mut top = row()
        .w_full()
        .gap(12.0)
        .center_y()
        .child(toggle)
        .child(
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
                ),
        )
        .child(metrics_column(opt.avg.as_deref(), opt.low.as_deref(), p));

    if let Some(pak) = selected_pak {
        let source = performance::PackSource::Option {
            opt_id: opt.id.clone(),
            choice_id: opt
                .pak
                .is_none()
                .then(|| active_choice.map(ToOwned::to_owned))
                .flatten(),
        };
        top = top.child(performance::pack_action_button(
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
        ));
    }

    top
}

pub(super) fn web_configurators_card<S: 'static>(
    perf: &PerfState,
    game_running: bool,
    p: &Palette,
    kit: &Kit,
    hooks: Hooks<S>,
) -> El {
    let open_builder = hooks.open_builder;
    let restore_builder = hooks.restore_builder;
    let installed = perf.builder_hitsound;
    let mut header = row()
        .w_full()
        .gap(8.0)
        .center_y()
        .child(
            text(i18n::complock_hitsound_title())
                .font(CARD_TITLE)
                .color(p.text),
        )
        .child(status_chip(
            if installed {
                i18n::enabled_badge()
            } else {
                i18n::off_badge()
            },
            installed,
            p,
        ));
    if installed {
        header = header.child(status_chip(i18n::installed_label(), true, p));
    }
    header = header.child(spacer());
    if let Some(ref restore_id) = perf.builder_hitsound_restore_id {
        let rid = restore_id.clone();
        let fallback = i18n::complock_hitsound_title().to_owned();
        let mut rbtn = Button::new(i18n::installed_restore_previous())
            .variant(ButtonVariant::Outline)
            .control_size(ControlSize::Regular)
            .on_press(move |s: &mut S| restore_builder(s, rid.clone(), fallback.clone()));
        if game_running {
            rbtn = rbtn.state(rune_kit::State::Disabled);
        }
        header = header.child(el().key("cl-hitsound-restore").child(rbtn.build(kit)));
    }
    header = header.child(
        el().key("cl-hitsound-open").child(
            Button::new(i18n::complock_hitsound_btn())
                .variant(ButtonVariant::Outline)
                .control_size(ControlSize::Regular)
                .on_press(move |s: &mut S| open_builder(s, BuilderKind::Hitsound))
                .build(kit),
        ),
    );

    col()
        .w_full()
        .gap(8.0)
        .pt(6.0)
        .child(
            text(i18n::complock_web_configurators())
                .font(KICKER)
                .color(p.text_subtle),
        )
        .child(
            col()
                .key("card-web-hitsound")
                .w_full()
                .padding(16.0)
                .gap(6.0)
                .radius(radius::MD)
                .fill(if installed {
                    p.surface_raised
                } else {
                    p.surface
                })
                .border_sides(
                    [1.0, 1.0, 1.0, if installed { 3.0 } else { 1.0 }],
                    if installed { p.accent } else { p.border },
                )
                .child(header)
                .child(
                    text(i18n::complock_hitsound_hint())
                        .font(type_::LABEL)
                        .color(p.text_muted)
                        .w_full()
                        .wrap(),
                ),
        )
}

fn hpbars_action_bar<S: 'static>(
    perf: &PerfState,
    opt_title: &str,
    game_running: bool,
    p: &Palette,
    kit: &Kit,
    hooks: Hooks<S>,
) -> El {
    let open_builder = hooks.open_builder;
    let mut hpbars_bar = row().w_full().gap(8.0).center_y();
    if let Some(BuilderPak::HpBars { custom }) = perf.builder_hpbars {
        hpbars_bar = hpbars_bar.child(status_chip(
            if custom {
                i18n::complock_custom_build()
            } else {
                i18n::installed_label()
            },
            true,
            p,
        ));
    }
    if let Some(ref restore_id) = perf.builder_hpbars_restore_id {
        let rid = restore_id.clone();
        let fallback = opt_title.to_owned();
        let restore_builder = hooks.restore_builder;
        let mut rbtn = Button::new(i18n::installed_restore_previous())
            .variant(ButtonVariant::Outline)
            .control_size(ControlSize::Regular)
            .on_press(move |s: &mut S| restore_builder(s, rid.clone(), fallback.clone()));
        if game_running {
            rbtn = rbtn.state(rune_kit::State::Disabled);
        }
        hpbars_bar = hpbars_bar.child(el().key("cl-hpbar-restore").child(rbtn.build(kit)));
    }
    hpbars_bar.child(
        el().key("cl-hpbar-builder").child(
            Button::new(i18n::complock_open_hpbars_builder())
                .variant(ButtonVariant::Outline)
                .control_size(ControlSize::Regular)
                .on_press(move |s: &mut S| open_builder(s, BuilderKind::HpBars))
                .build(kit),
        ),
    )
}

/// Modal asking the user to confirm before installing or overwriting a builder `.vpk` sent from the browser.
pub(crate) fn builder_confirm_dialog<S: 'static>(
    modal: &crate::PendingBuilderModal,
    game_running: bool,
    p: &Palette,
    kit: &Kit,
    on_confirm: fn(&mut S),
    on_cancel: fn(&mut S),
) -> El {
    let upload = &modal.upload;
    let busy = modal.busy;
    let error = modal.error.as_deref();
    let kind_label = match upload.kind {
        BuilderKind::Hitsound => i18n::complock_builder_kind_hitsound(),
        BuilderKind::HpBars => i18n::complock_builder_kind_hpbars(),
    };
    let size_label = fmt_bytes(upload.byte_len as u64);
    let is_replace = upload.existing_name.is_some() || upload.existing_pak.is_some();

    let (title, body, confirm_label) = if is_replace {
        let name = upload
            .existing_name
            .as_deref()
            .unwrap_or_else(|| upload.detected.display_name());
        let pak = upload.existing_pak.as_deref().unwrap_or("pakXX_dir.vpk");
        (
            i18n::complock_builder_confirm_replace_title(kind_label),
            i18n::complock_builder_confirm_replace_body(name, pak, &size_label),
            if busy {
                i18n::updating_ellipsis()
            } else {
                i18n::complock_builder_confirm_replace_btn()
            },
        )
    } else {
        (
            i18n::complock_builder_confirm_install_title(kind_label),
            i18n::complock_builder_confirm_install_body(kind_label, &size_label),
            if busy {
                i18n::installing_ellipsis()
            } else {
                i18n::complock_builder_confirm_install_btn()
            },
        )
    };

    let mut cancel_btn = Button::new(i18n::cancel())
        .variant(ButtonVariant::Ghost)
        .control_size(ControlSize::Regular)
        .on_press(move |s: &mut S| on_cancel(s));
    if busy {
        cancel_btn = cancel_btn.state(rune_kit::State::Disabled);
    }

    let mut apply_btn = Button::new(confirm_label)
        .variant(ButtonVariant::Submit)
        .control_size(ControlSize::Regular)
        .on_press(move |s: &mut S| on_confirm(s));
    if busy || game_running {
        apply_btn = apply_btn.state(rune_kit::State::Disabled);
    }

    let mut card = col()
        .w_full()
        .gap(12.0)
        .child(
            text(i18n::complock_builder_confirm_kicker())
                .font(KICKER)
                .color(p.text_subtle),
        )
        .child(text(title).font(CARD_TITLE).color(p.text))
        .child(
            text(body)
                .font(type_::LABEL)
                .color(p.text_muted)
                .w_full()
                .wrap(),
        );
    if let Some(err) = error {
        card = card.child(
            text(err.to_owned())
                .font(type_::LABEL)
                .color(p.danger)
                .w_full()
                .wrap(),
        );
    }
    card = card.child(ui_kit::modal_footer(vec![
        cancel_btn.build(kit).key("builder-confirm-cancel"),
        apply_btn.build(kit).key("builder-confirm-apply"),
    ]));

    let dismiss: Option<ui_kit::VoidCallback<S>> = if busy {
        None
    } else {
        Some(Box::new(move |s: &mut S| on_cancel(s)))
    };
    ui_kit::modal_backdrop("builder-confirm-dlg", 500.0, p, card, dismiss)
}

fn option_preview_drawer<S: 'static>(
    state: &CompLockState,
    opt: &PackOption,
    p: &Palette,
    kit: &Kit,
    lens: fn(&mut S) -> &mut CompLockState,
) -> El {
    let mut drawer = col()
        .w_full()
        .gap(10.0)
        .pt(8.0)
        .child(Divider::horizontal().build(kit));

    if let Some(how) = opt.how.as_deref() {
        drawer = drawer.child(
            text(how.to_owned())
                .font(type_::BODY)
                .color(p.text_muted)
                .w_full()
                .wrap(),
        );
    }

    if let (Some(before_path), Some(after_path)) = (opt.before.as_deref(), opt.after.as_deref()) {
        drawer = drawer.child(before_after_widget(
            state,
            opt,
            before_path,
            after_path,
            p,
            lens,
        ));
    } else if !opt.pics.is_empty() {
        let mut pic_row = row().w_full().gap(10.0);
        for pic in &opt.pics {
            let mut box_el = el()
                .w(260.0)
                .h(220.0)
                .radius(radius::SM)
                .fill(p.sunken)
                .border(1.0, p.border);
            if let Some(url) = site_url(&pic.src) {
                if let Some(px) = state.preview_pixels.get(&url) {
                    box_el = box_el.pixels_fit(px, SurfaceFit::Fit);
                } else {
                    state.preview_pool.request(&url);
                }
            }
            pic_row = pic_row.child(
                col().gap(4.0).child(box_el).child(
                    text(pic.caption.clone())
                        .font(MICRO_MONO)
                        .color(p.text_muted)
                        .w_full()
                        .wrap(),
                ),
            );
        }
        drawer = drawer.child(pic_row);
    }

    drawer
}

fn before_after_widget<S: 'static>(
    state: &CompLockState,
    opt: &PackOption,
    before_path: &str,
    after_path: &str,
    p: &Palette,
    lens: fn(&mut S) -> &mut CompLockState,
) -> El {
    let split = state.compare_split_for(&opt.id, opt.split.unwrap_or(50));
    let split_x = PREVIEW_W * split;

    let mut before_el = el().w(PREVIEW_W).h(PREVIEW_H).fill(p.sunken);
    if let Some(url) = site_url(before_path) {
        if let Some(px) = state.preview_pixels.get(&url) {
            before_el = before_el.pixels_fit(px, SurfaceFit::Fill);
        } else {
            state.preview_pool.request(&url);
        }
    }

    let mut after_inner = el()
        .absolute(0.0, 0.0)
        .size(PREVIEW_W, PREVIEW_H)
        .fill(p.sunken);
    if let Some(url) = site_url(after_path) {
        if let Some(px) = state.preview_pixels.get(&url) {
            after_inner = after_inner.pixels_fit(px, SurfaceFit::Fill);
        } else {
            state.preview_pool.request(&url);
        }
    }

    let after_clip = el()
        .absolute(0.0, 0.0)
        .size(split_x, PREVIEW_H)
        .clip_rounded(0.0)
        .child(after_inner);

    let divider = el()
        .absolute((split_x - 1.0).max(0.0), 0.0)
        .size(2.0, PREVIEW_H)
        .fill(p.accent);
    let knob = el()
        .absolute(
            (split_x - 13.0).clamp(0.0, PREVIEW_W - 26.0),
            PREVIEW_H * 0.5 - 13.0,
        )
        .size(26.0, 26.0)
        .center()
        .radius(13.0)
        .fill(p.accent)
        .border(2.0, p.surface)
        .child(text("<>").font(MICRO_MONO).color(p.accent_fg));

    let before_lbl = opt
        .before_label
        .as_deref()
        .unwrap_or_else(|| i18n::before_label());
    let after_lbl = opt
        .after_label
        .as_deref()
        .unwrap_or_else(|| i18n::after_label());

    let badge_after = el()
        .absolute(10.0, 10.0)
        .px(8.0)
        .py(3.0)
        .radius(4.0)
        .fill(p.sunken.alpha(0.86))
        .border(1.0, p.accent.alpha(0.6))
        .child(text(after_lbl.to_owned()).font(MICRO_MONO).color(p.accent));

    let badge_before = el()
        .pin(None, Some(10.0), Some(10.0), None)
        .px(8.0)
        .py(3.0)
        .radius(4.0)
        .fill(p.sunken.alpha(0.86))
        .border(1.0, p.border_strong)
        .child(text(before_lbl.to_owned()).font(MICRO_MONO).color(p.text));

    let drag_opt_id = opt.id.clone();
    let wipe_box = el()
        .key(format!("compare-stage-{}", opt.id))
        .w(PREVIEW_W)
        .h(PREVIEW_H)
        .clip_rounded(radius::SM)
        .border(1.0, p.border_strong)
        .child(before_el)
        .child(after_clip)
        .child(divider)
        .child(knob)
        .child(badge_after)
        .child(badge_before)
        .on_drag(move |s: &mut S, drag, _| {
            let ratio = (drag.x / drag.w.max(1.0)).clamp(0.05, 0.95);
            lens(s).set_compare_split(&drag_opt_id, ratio);
        });

    col()
        .w(PREVIEW_W)
        .gap(8.0)
        .child(wipe_box)
        .child(before_after_presets(&opt.id, split, p, lens))
}

fn before_after_presets<S: 'static>(
    opt_id: &str,
    split: f32,
    p: &Palette,
    lens: fn(&mut S) -> &mut CompLockState,
) -> El {
    let pct_display = format!("{:.0}", split * 100.0);
    let mut stops = row().w(PREVIEW_W).gap(6.0).center_y().child(
        text(i18n::drag_to_compare(&pct_display))
            .font(MICRO_MONO)
            .color(p.text_subtle),
    );
    stops = stops.child(spacer());
    for pct in [15_u8, 35, 50, 65, 85] {
        let ratio = f32::from(pct) / 100.0;
        let active = (split - ratio).abs() < 0.08;
        let id = opt_id.to_owned();
        stops = stops.child(
            el().key(format!("split-preset-{opt_id}-{pct}"))
                .h(24.0)
                .px(8.0)
                .center()
                .radius(4.0)
                .fill(if active { p.accent_soft } else { p.pill })
                .border(1.0, if active { p.accent } else { p.border })
                .child(text(format!("{pct}%")).font(MICRO_MONO).color(if active {
                    p.accent
                } else {
                    p.text_muted
                }))
                .on_press(move |s: &mut S| lens(s).set_compare_split(&id, ratio)),
        );
    }
    stops
}

fn choice_tile<S: 'static>(
    key: String,
    choice: &Choice,
    selected: bool,
    p: &Palette,
    on_select: impl Fn(&mut S) + 'static,
) -> El {
    let mut tile = col()
        .key(key)
        .grow(1.0)
        .min_w(0.0)
        .shrink()
        .padding(12.0)
        .gap(5.0)
        .radius(radius::SM)
        .fill(if selected { p.accent_soft } else { p.pill })
        .border(
            if selected { 1.5 } else { 1.0 },
            if selected { p.accent } else { p.border },
        )
        .hover_fill(if selected {
            p.accent_soft
        } else {
            p.pill_hover
        })
        .press_scale(0.99)
        .child(
            text(choice.title.clone())
                .font(type_::TITLE)
                .color(if selected { p.accent } else { p.text }),
        );

    if let Some(avg) = choice.avg.as_deref() {
        tile = tile.child(
            text(format!(
                "{avg} {}  /  {} {}",
                i18n::avg_metric(),
                choice.low.as_deref().unwrap_or("—"),
                i18n::low_metric()
            ))
            .font(MICRO_MONO)
            .color(if avg.starts_with('+') {
                p.ok
            } else {
                p.text_muted
            }),
        );
    }

    if let Some(txt) = choice.text.as_deref() {
        tile = tile.child(
            text(txt.to_owned())
                .font(type_::LABEL)
                .color(p.text_muted)
                .w_full()
                .wrap(),
        );
    }

    tile.on_press(on_select)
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
