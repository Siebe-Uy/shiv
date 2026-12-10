//! DMM-aligned Mod Card (grid) and compact List Row views for Browse, plus Detail install control.

use std::sync::atomic::Ordering;

use rune::tok::{radius, type_};
use rune::{Color, Cursor, El, Pixels, SurfaceFit, col, el, icon, row, spacer, text};
use rune_kit::{
    Button, ButtonVariant, ControlSize, IconButton, IconButtonVariant, Kit, Progress,
    State as KitState,
};
use shiv_api::ModDto;
use shiv_app::format::fmt_count;

use super::worker::{start_add_files, start_install};
use super::{BrowseState, CARD_TITLE, Hooks, METRIC, RowMeta};
use crate::i18n;
use crate::icons;
use crate::theme::Palette;
use crate::ui_kit::{self, MICRO_MONO};

pub(super) const GRID_CARD_HEIGHT: f32 = 282.0;
pub(super) const GRID_ROW_GAP: f32 = 14.0;
pub(super) const GRID_ROW_PITCH: f32 = GRID_CARD_HEIGHT + GRID_ROW_GAP;

pub(super) const LIST_ROW_HEIGHT: f32 = 64.0;
pub(super) const LIST_ROW_GAP: f32 = 8.0;
pub(super) const LIST_ROW_PITCH: f32 = LIST_ROW_HEIGHT + LIST_ROW_GAP;

/// Full install button / progress / files control used on the Mod Detail screen.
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
            files_btn = files_btn.state(KitState::Disabled);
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
        btn = btn.state(KitState::Disabled);
    }
    el().key(format!("br-install-{}", mod_dto.id))
        .child(btn.build(kit))
}

fn compact_install_control<S: 'static>(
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
            .w(88.0)
            .gap(3.0)
            .child(
                row()
                    .w_full()
                    .gap(4.0)
                    .center_y()
                    .child(
                        text(if inst.installing {
                            i18n::installing_label().to_owned()
                        } else {
                            format!("{}%", inst.pct)
                        })
                        .font(MICRO_MONO)
                        .color(p.accent)
                        .truncate(),
                    )
                    .child(spacer())
                    .child(
                        el().key(format!("br-cancel-{cid}"))
                            .cursor(Cursor::Pointer)
                            .child(icon(&icons::CLOSE, 11.0).color(p.text_muted))
                            .on_press(move |s: &mut S| write(s).cancel_install(&cid)),
                    ),
            )
            .child(
                Progress::new((!inst.installing).then_some(f32::from(inst.pct) / 100.0)).build(kit),
            );
    }

    if state.installed_ids.contains(&mod_dto.id) {
        if state.unavailable_reasons.contains_key(&mod_dto.id) {
            return el().help(i18n::installed_label()).child(
                el().size(30.0, 30.0)
                    .center()
                    .radius(radius::SM)
                    .fill(p.ok_soft)
                    .border(1.0, p.ok.alpha(0.45))
                    .child(icon(&icons::CHECK, 14.0).color(p.ok)),
            );
        }
        let mid = mod_dto.id.clone();
        let mut btn = IconButton::new(&icons::CHECK)
            .variant(IconButtonVariant::Neutral)
            .control_size(ControlSize::Regular)
            .label(i18n::browse_files_label())
            .help(i18n::browse_files_label())
            .on_press(move |s: &mut S| start_add_files(s, mid.clone(), hooks));
        if game_running {
            btn = btn.state(KitState::Disabled);
        }
        return el()
            .key(format!("br-files-{}", mod_dto.id))
            .child(btn.build(kit));
    }

    if let Some(reason) = state.unavailable_reasons.get(&mod_dto.id) {
        return el().help(reason.clone()).child(ui_kit::pill(
            i18n::browse_unavailable_short(),
            p.pill,
            p.border,
            p.text_subtle,
        ));
    }

    let mid = mod_dto.id.clone();
    let mut btn = IconButton::new(&icons::DOWNLOAD)
        .variant(IconButtonVariant::Neutral)
        .control_size(ControlSize::Regular)
        .label(i18n::install_label())
        .help(i18n::install_label())
        .on_press(move |s: &mut S| start_install(s, mid.clone(), hooks));
    if game_running {
        btn = btn.state(KitState::Disabled);
    }
    el().key(format!("br-install-{}", mod_dto.id))
        .child(btn.build(kit))
}

fn cover_surface(
    state: &BrowseState,
    mod_dto: &ModDto,
    meta: Option<&RowMeta>,
    width: Option<f32>,
    height: f32,
    p: &Palette,
) -> El {
    let obscure = mod_dto.is_nsfw && !state.show_nsfw;
    let is_audio = meta.map_or(mod_dto.is_audio, |rm| rm.is_audio);
    let mut box_el = el()
        .key("thumb")
        .h(height)
        .fill(p.sunken)
        .clip_rounded(radius::SM);
    if let Some(w) = width {
        box_el = box_el.w(w);
    } else {
        box_el = box_el.w_full();
    }

    if let Some(url) = meta.and_then(|m| m.thumb_url.as_deref()) {
        if let Some(px) = state.thumb_pixels.get_display(url, obscure) {
            box_el = box_el.pixels_fit(px, SurfaceFit::Fill);
        } else {
            if state.is_scroll_settled() {
                state.thumbs.request_with_blur(url, obscure);
            } else {
                state.deferred_thumb_fetch.store(true, Ordering::Relaxed);
            }
            box_el = box_el.center().child(
                icon(
                    if is_audio {
                        &icons::MUSIC
                    } else {
                        &icons::CUBE
                    },
                    22.0,
                )
                .color(p.text_subtle),
            );
        }
    } else {
        box_el = box_el.center().child(
            icon(
                if is_audio {
                    &icons::MUSIC
                } else {
                    &icons::CUBE
                },
                24.0,
            )
            .color(p.text_subtle),
        );
    }
    box_el
}

fn favorite_overlay_button<S: 'static>(
    id: &str,
    is_fav: bool,
    p: &Palette,
    toggle_favorite: fn(&mut S, String),
) -> El {
    let fav_id = id.to_owned();
    let star_icon = if is_fav {
        &icons::STAR_FILLED
    } else {
        &icons::STAR
    };
    let fg = if is_fav { p.accent } else { Color::WHITE };
    el().key(format!("fav-{id}"))
        .size(28.0, 28.0)
        .center()
        .cursor(Cursor::Pointer)
        .radius(radius::SM)
        .fill(Color::BLACK.alpha(0.55))
        .border(
            1.0,
            if is_fav {
                p.accent.alpha(0.6)
            } else {
                Color::WHITE.alpha(0.18)
            },
        )
        .hover_fill(Color::BLACK.alpha(0.75))
        .help(i18n::browse_favorites())
        .child(icon(star_icon, 14.0).color(fg))
        .on_press(move |s: &mut S| toggle_favorite(s, fav_id.clone()))
}

fn card_cover<S: 'static>(
    state: &BrowseState,
    mod_dto: &ModDto,
    meta: Option<&RowMeta>,
    p: &Palette,
    toggle_favorite: fn(&mut S, String),
) -> El {
    let is_fav = state.favorites.contains(&mod_dto.id);
    let is_installed = state.installed_ids.contains(&mod_dto.id);
    let is_map = meta.is_some_and(|rm| rm.is_map);

    let mut overlay_col =
        col()
            .w_full()
            .h_full()
            .padding(8.0)
            .child(
                row()
                    .w_full()
                    .child(spacer())
                    .child(favorite_overlay_button(
                        &mod_dto.id,
                        is_fav,
                        p,
                        toggle_favorite,
                    )),
            );

    if is_installed || is_map || mod_dto.is_nsfw {
        let mut overlay_badges = row().gap(4.0).center_y();
        if is_installed {
            overlay_badges = overlay_badges.child(ui_kit::pill(
                i18n::installed_label(),
                p.ok_soft,
                p.ok.alpha(0.55),
                p.ok,
            ));
        }
        if is_map {
            overlay_badges = overlay_badges.child(ui_kit::pill(
                i18n::browse_map_badge(),
                Color::BLACK.alpha(0.65),
                Color::WHITE.alpha(0.2),
                Color::WHITE,
            ));
        }
        if mod_dto.is_nsfw {
            overlay_badges = overlay_badges.child(ui_kit::pill(
                i18n::nsfw_label(),
                p.danger_soft,
                p.danger.alpha(0.55),
                p.danger,
            ));
        }
        overlay_col = overlay_col
            .child(spacer())
            .child(row().w_full().child(spacer()).child(overlay_badges));
    }

    cover_surface(state, mod_dto, meta, None, 152.0, p)
        .child(el().absolute(0.0, 0.0).w_full().h(152.0).child(overlay_col))
}

fn card_stats_col(mod_dto: &ModDto, date_label: Option<&str>, p: &Palette) -> El {
    let mut stats_col = col().grow(1.0).min_w(0.0).gap(3.0).child(
        row()
            .w_full()
            .gap(10.0)
            .center_y()
            .child(
                row()
                    .gap(4.0)
                    .center_y()
                    .child(icon(&icons::DOWNLOAD, 12.0).color(p.text_subtle))
                    .child(
                        text(fmt_count(mod_dto.download_count))
                            .font(METRIC)
                            .color(p.text_muted),
                    ),
            )
            .child(
                row()
                    .gap(4.0)
                    .center_y()
                    .child(icon(&icons::HEART, 12.0).color(p.text_subtle))
                    .child(
                        text(fmt_count(mod_dto.likes))
                            .font(METRIC)
                            .color(p.text_muted),
                    ),
            ),
    );
    if let Some(dt) = date_label {
        stats_col = stats_col.child(
            row()
                .gap(4.0)
                .center_y()
                .child(icon(&icons::CALENDAR, 11.5).color(p.text_subtle))
                .child(
                    text(dt.to_owned())
                        .font(MICRO_MONO)
                        .color(p.text_subtle)
                        .truncate(),
                ),
        );
    }
    stats_col
}

fn hero_head_box(key: impl Into<String>, edge: f32, pixels: Option<&Pixels>, p: &Palette) -> El {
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

fn hero_card_badge(state: &BrowseState, hero: &str, p: &Palette) -> El {
    if let Some((pixels, url)) = state.hero_icon_for_name(hero) {
        if pixels.is_none() {
            if state.is_scroll_settled() {
                state.hero_icons.request(url);
            } else {
                state.deferred_thumb_fetch.store(true, Ordering::Relaxed);
            }
        }
        return hero_head_box("row-hero-icon", 22.0, pixels, p)
            .help(hero.to_owned())
            .label(hero.to_owned());
    }
    ui_kit::pill(hero, p.accent_soft, p.accent.alpha(0.35), p.accent)
}

fn mod_card<S: 'static>(
    state: &BrowseState,
    idx: usize,
    game_running: bool,
    p: &Palette,
    kit: &Kit,
    hooks: Hooks<S>,
) -> El {
    let Some(mod_dto) = state.bundle.mods.get(idx) else {
        return el().grow(1.0).min_w(0.0).h(GRID_CARD_HEIGHT);
    };
    let meta = state.bundle.row_meta.get(idx);
    let id = mod_dto.id.clone();
    let write = hooks.write;
    let hero_label = meta.and_then(|rm| rm.canonical_hero);
    let date_label = meta.and_then(|rm| rm.date_label.as_deref());
    let author = mod_dto
        .author
        .as_deref()
        .filter(|a| !a.trim().is_empty())
        .unwrap_or_else(|| i18n::unknown_author());

    let cover = card_cover(state, mod_dto, meta, p, hooks.toggle_favorite);

    let mut subtitle = row().w_full().gap(6.0).center_y().child(
        text(i18n::browse_by_author(author))
            .font(type_::LABEL)
            .color(p.text_muted)
            .grow(1.0)
            .min_w(0.0)
            .shrink()
            .truncate(),
    );
    if let Some(hero) = hero_label {
        subtitle = subtitle.child(hero_card_badge(state, hero, p));
    }

    let footer = row()
        .w_full()
        .gap(8.0)
        .center_y()
        .child(card_stats_col(mod_dto, date_label, p))
        .child(compact_install_control(
            state,
            mod_dto,
            game_running,
            p,
            kit,
            hooks,
        ));

    col()
        .key(mod_dto.id.clone())
        .grow(1.0)
        .min_w(0.0)
        .shrink()
        .h(GRID_CARD_HEIGHT)
        .cursor(Cursor::Pointer)
        .radius(radius::MD)
        .fill(p.surface)
        .border(1.0, p.border)
        .hover_fill(p.surface_raised)
        .hover_border(p.border_strong)
        .press_scale(0.996)
        .child(cover)
        .child(
            col()
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .padding(12.0)
                .gap(5.0)
                .child(
                    text(mod_dto.name.clone())
                        .font(CARD_TITLE)
                        .color(p.text)
                        .w_full()
                        .truncate(),
                )
                .child(subtitle)
                .child(spacer())
                .child(footer),
        )
        .on_press(move |s: &mut S| write(s).open_catalog_detail(&id))
}

pub(super) fn build_grid_row<S: 'static>(
    state: &BrowseState,
    row_idx: usize,
    cols: usize,
    p: &Palette,
    kit: &Kit,
    game_running: bool,
    hooks: Hooks<S>,
) -> El {
    let cols = cols.max(1);
    let start = row_idx.saturating_mul(cols);
    let mut r = row().w_full().gap(GRID_ROW_GAP).pb(GRID_ROW_GAP);
    for col_idx in 0..cols {
        if let Some(&idx) = state.filtered.get(start + col_idx) {
            r = r.child(mod_card(state, idx, game_running, p, kit, hooks));
        } else {
            r = r.child(el().grow(1.0).min_w(0.0).h(GRID_CARD_HEIGHT));
        }
    }
    r
}

fn list_row_center(
    state: &BrowseState,
    mod_dto: &ModDto,
    meta: Option<&RowMeta>,
    is_installed: bool,
    p: &Palette,
) -> El {
    let is_map = meta.is_some_and(|rm| rm.is_map);
    let hero_label = meta.and_then(|rm| rm.canonical_hero);
    let cat_label = meta.map(|rm| rm.canonical_category.label());
    let author = mod_dto
        .author
        .as_deref()
        .filter(|a| !a.trim().is_empty())
        .unwrap_or_else(|| i18n::unknown_author());

    let mut title_line = row().w_full().gap(6.0).center_y().child(
        text(mod_dto.name.clone())
            .font(CARD_TITLE)
            .color(p.text)
            .shrink()
            .truncate(),
    );
    if is_installed {
        title_line = title_line.child(ui_kit::pill(
            i18n::installed_label(),
            p.ok_soft,
            p.ok.alpha(0.45),
            p.ok,
        ));
    }
    if is_map {
        title_line = title_line.child(ui_kit::pill(
            i18n::browse_map_badge(),
            p.pill,
            p.border,
            p.text_muted,
        ));
    }
    if mod_dto.is_nsfw {
        title_line = title_line.child(ui_kit::pill(
            i18n::nsfw_label(),
            p.danger_soft,
            p.danger.alpha(0.45),
            p.danger,
        ));
    }

    let mut meta_line = row().w_full().gap(6.0).center_y().child(
        text(i18n::browse_by_author(author))
            .font(type_::LABEL)
            .color(p.text_muted)
            .shrink()
            .truncate(),
    );
    if let Some(cat) = cat_label {
        meta_line = meta_line.child(ui_kit::pill(cat, p.pill, p.border, p.text_subtle));
    }
    if let Some(hero) = hero_label {
        meta_line = meta_line.child(hero_card_badge(state, hero, p));
    }

    col()
        .grow(1.0)
        .min_w(0.0)
        .shrink()
        .gap(4.0)
        .child(title_line)
        .child(meta_line)
}

fn append_list_row_metrics(
    mut row_el: El,
    mod_dto: &ModDto,
    date_label: Option<&str>,
    stage_width: f32,
    p: &Palette,
) -> El {
    if stage_width >= 720.0 {
        row_el = row_el
            .child(
                row()
                    .w(76.0)
                    .gap(5.0)
                    .center_y()
                    .child(icon(&icons::DOWNLOAD, 12.0).color(p.text_subtle))
                    .child(
                        text(fmt_count(mod_dto.download_count))
                            .font(METRIC)
                            .color(p.text_muted)
                            .truncate(),
                    ),
            )
            .child(
                row()
                    .w(60.0)
                    .gap(5.0)
                    .center_y()
                    .child(icon(&icons::HEART, 12.0).color(p.text_subtle))
                    .child(
                        text(fmt_count(mod_dto.likes))
                            .font(METRIC)
                            .color(p.text_muted)
                            .truncate(),
                    ),
            );
    }

    if stage_width >= 960.0 {
        let dt_el = if let Some(dt) = date_label {
            row()
                .w(104.0)
                .gap(5.0)
                .center_y()
                .child(icon(&icons::CALENDAR, 12.0).color(p.text_subtle))
                .child(
                    text(dt.to_owned())
                        .font(MICRO_MONO)
                        .color(p.text_subtle)
                        .truncate(),
                )
        } else {
            row().w(104.0)
        };
        row_el = row_el.child(dt_el);
    }
    row_el
}

pub(super) fn build_list_row<S: 'static>(
    state: &BrowseState,
    row_idx: usize,
    stage_width: f32,
    p: &Palette,
    kit: &Kit,
    game_running: bool,
    hooks: Hooks<S>,
) -> El {
    let Some(&idx) = state.filtered.get(row_idx) else {
        return el().h(LIST_ROW_PITCH);
    };
    let Some(mod_dto) = state.bundle.mods.get(idx) else {
        return el().h(LIST_ROW_PITCH);
    };
    let meta = state.bundle.row_meta.get(idx);
    let id = mod_dto.id.clone();
    let fav_id = mod_dto.id.clone();
    let write = hooks.write;
    let toggle_favorite = hooks.toggle_favorite;
    let is_fav = state.favorites.contains(&mod_dto.id);
    let is_installed = state.installed_ids.contains(&mod_dto.id);
    let date_label = meta.and_then(|rm| rm.date_label.as_deref());

    let thumb = cover_surface(state, mod_dto, meta, Some(102.0), LIST_ROW_HEIGHT, p);
    let row_el = row()
        .key(mod_dto.id.clone())
        .w_full()
        .h(LIST_ROW_HEIGHT)
        .pr(10.0)
        .gap(12.0)
        .center_y()
        .cursor(Cursor::Pointer)
        .radius(radius::MD)
        .fill(p.surface)
        .border(1.0, p.border)
        .hover_fill(p.surface_raised)
        .hover_border(p.border_strong)
        .press_scale(0.997)
        .child(thumb)
        .child(list_row_center(state, mod_dto, meta, is_installed, p));

    let row_el = append_list_row_metrics(row_el, mod_dto, date_label, stage_width, p);

    let fav_btn = IconButton::new(if is_fav {
        &icons::STAR_FILLED
    } else {
        &icons::STAR
    })
    .variant(IconButtonVariant::Ghost)
    .control_size(ControlSize::Regular)
    .label(i18n::browse_favorites())
    .help(i18n::browse_favorites())
    .on_press(move |s: &mut S| toggle_favorite(s, fav_id.clone()))
    .build(kit)
    .key(format!("fav-{}", mod_dto.id));

    el().w_full().pb(LIST_ROW_GAP).child(
        row_el
            .child(fav_btn)
            .child(compact_install_control(
                state,
                mod_dto,
                game_running,
                p,
                kit,
                hooks,
            ))
            .on_press(move |s: &mut S| write(s).open_catalog_detail(&id)),
    )
}
