//! Store-aligned Grid Card and compact List Row views for Installed Mods.

use rune::tok::type_;
use rune::{Color, Cursor, El, col, el, icon, row, spacer, text};
use rune_kit::{
    Button, ButtonVariant, ControlSize, IconButton, IconButtonVariant, Kit, Progress,
    State as KitState, Switch,
};
use shiv_app::builder_bridge::BuilderKind;
use shiv_core::complock::BuilderPak;
use shiv_core::drift::Drift;
use shiv_repair::RepairStatus;

use super::worker::{open_restore_modal, toggle_mod};
use super::{ActiveTransferBar, Hooks, InstalledState, RowItem, SourceKind};
use crate::browse::BrowseState;
use crate::i18n;
use crate::icons;
use crate::mod_cards::{
    CARD_TITLE, GRID_CARD_HEIGHT, GRID_COVER_HEIGHT, GRID_ROW_GAP, LIST_ROW_GAP, LIST_ROW_PITCH,
    LIST_THUMB_HEIGHT, LIST_THUMB_WIDTH, cover_box, grid_card_frame, hero_head_box, list_row_frame,
    selection_checkbox,
};
use crate::theme::Palette;
use crate::ui_kit::{self, MICRO_MONO};

fn installed_cover_surface(
    browse: &BrowseState,
    show_nsfw: bool,
    item: &RowItem,
    width: Option<f32>,
    height: f32,
    p: &Palette,
) -> El {
    let obscure = item.nsfw && !show_nsfw;
    let pixels = item
        .thumb_url
        .as_deref()
        .filter(|u| !u.is_empty())
        .and_then(|url| {
            let px = browse.thumb_pixels.get_display(url, obscure);
            if px.is_none() {
                browse.thumbs.request_with_blur(url, obscure);
            }
            px
        });
    cover_box(pixels, item.is_audio, width, height, p)
}

fn hero_badge(browse: &BrowseState, hero: &str, p: &Palette) -> El {
    if let Some((pixels, url)) = browse.hero_icon_for_name(hero) {
        if pixels.is_none() {
            browse.hero_icons.request(url);
        }
        return hero_head_box("inst-hero-icon", 22.0, pixels, p)
            .help(hero.to_owned())
            .label(hero.to_owned());
    }
    ui_kit::pill(hero, p.accent_soft, p.accent.alpha(0.35), p.accent)
}

fn pak_pill_overlay(item: &RowItem, p: &Palette) -> Option<El> {
    let label = item.pak_label.as_deref()?;
    let mut inner = row().gap(4.0).center_y();
    if item.position_locked {
        inner = inner.child(icon(&icons::LOCK, 10.5).color(p.warn));
    }
    inner = inner.child(text(label.to_owned()).font(MICRO_MONO).color(Color::WHITE));
    let mut pill_el = el()
        .px(7.0)
        .py(3.0)
        .radius(4.0)
        .fill(Color::BLACK.alpha(0.65))
        .border(
            1.0,
            if item.position_locked {
                p.warn.alpha(0.65)
            } else {
                Color::WHITE.alpha(0.22)
            },
        )
        .child(inner);
    if item.position_locked {
        pill_el = pill_el.help(i18n::installed_badge_locked());
    }
    Some(pill_el)
}

fn pak_pill_inline(item: &RowItem, p: &Palette) -> Option<El> {
    let label = item.pak_label.as_deref()?;
    let (fill, border, fg) = if item.position_locked {
        (p.warn_soft, p.warn.alpha(0.45), p.warn)
    } else {
        (p.pill, p.border, p.text_subtle)
    };
    let mut inner = row().gap(4.0).center_y();
    if item.position_locked {
        inner = inner.child(icon(&icons::LOCK, 10.0).color(fg));
    }
    inner = inner.child(text(label.to_owned()).font(MICRO_MONO).color(fg));
    let mut pill_el = el()
        .px(7.0)
        .py(2.5)
        .radius(4.0)
        .fill(fill)
        .border(1.0, border)
        .child(inner);
    if item.position_locked {
        pill_el = pill_el.help(i18n::installed_badge_locked());
    }
    Some(pill_el)
}

fn health_pill<S: 'static>(
    status: RepairStatus,
    crash_risk: bool,
    p: &Palette,
    open_repair: fn(&mut S),
) -> El {
    let (fill, border, fg) = if crash_risk || status == RepairStatus::NeedsUpdate {
        (p.danger_soft, p.danger.alpha(0.5), p.danger)
    } else if status == RepairStatus::Fixed {
        (p.ok_soft, p.ok.alpha(0.45), p.ok)
    } else if matches!(
        status,
        RepairStatus::Fixable | RepairStatus::PartlyFixable | RepairStatus::OriginalFiles
    ) {
        (p.accent_soft, p.accent.alpha(0.45), p.accent)
    } else {
        (p.pill, p.border, p.text_subtle)
    };
    el().cursor(Cursor::Pointer)
        .child(ui_kit::pill(
            i18n::repair_status_label(status),
            fill,
            border,
            fg,
        ))
        .on_press(move |s: &mut S| open_repair(s))
}

fn compact_transfer_box(tr: &ActiveTransferBar, p: &Palette, kit: &Kit) -> El {
    if tr.installing {
        return ui_kit::pill(
            i18n::installing_ellipsis(),
            p.accent_soft,
            p.accent.alpha(0.45),
            p.accent,
        );
    }
    col()
        .w(92.0)
        .gap(3.0)
        .child(
            text(format!("{}%", tr.pct))
                .font(MICRO_MONO)
                .color(p.accent)
                .truncate(),
        )
        .child(Progress::new(Some(f32::from(tr.pct) / 100.0)).build(kit))
}

fn update_action_button<S: 'static>(
    item: &RowItem,
    game_running: bool,
    bulk_busy: bool,
    kit: &Kit,
    hooks: Hooks<S>,
) -> El {
    let upd_id = item.id.clone();
    let upd_cb = hooks.update_browse_mod;
    let tip = item.update_label.as_deref().map_or_else(
        || i18n::update_label().to_owned(),
        i18n::installed_update_to,
    );
    let mut btn = Button::new(i18n::update_label())
        .icon(&icons::DOWNLOAD)
        .variant(ButtonVariant::Submit)
        .control_size(ControlSize::Small)
        .help(tip)
        .on_press(move |s: &mut S| upd_cb(s, upd_id.clone()));
    if game_running || bulk_busy {
        btn = btn.state(KitState::Disabled);
    }
    btn.build(kit).key(format!("inst-upd-{}", item.id))
}

fn compact_actions<S: 'static>(
    state: &InstalledState,
    item: &RowItem,
    game_running: bool,
    p: &Palette,
    kit: &Kit,
    hooks: Hooks<S>,
) -> El {
    let write = hooks.write;
    let id = item.id.clone();

    if let Some(tr) = state.transfers.get(&id) {
        return compact_transfer_box(tr, p, kit);
    }

    let mut strip = row().gap(2.0).center_y();

    if item.can_link_gamebanana() {
        let link_id = id.clone();
        let lbl = i18n::installed_link_gb_action();
        let mut btn = IconButton::new(&icons::LINK)
            .variant(IconButtonVariant::Neutral)
            .control_size(ControlSize::Small)
            .label(lbl)
            .help(lbl)
            .on_press(move |s: &mut S| write(s).open_link_gb_modal_by_id(&link_id));
        if game_running {
            btn = btn.state(KitState::Disabled);
        }
        strip = strip.child(btn.build(kit).key(format!("inst-link-{id}")));
    }

    if let Some(bp) = item.builder_pak {
        let kind = match bp {
            BuilderPak::HpBars { .. } => BuilderKind::HpBars,
            BuilderPak::Hitsound => BuilderKind::Hitsound,
        };
        let open_builder = hooks.open_builder;
        let lbl = i18n::installed_customize_builder();
        strip = strip.child(
            IconButton::new(&icons::COMPLOCK)
                .variant(IconButtonVariant::GhostMuted)
                .control_size(ControlSize::Small)
                .label(lbl)
                .help(lbl)
                .on_press(move |s: &mut S| open_builder(s, kind))
                .build(kit)
                .key(format!("inst-builder-{id}")),
        );
    }

    if item.can_restore {
        let res_id = id.clone();
        let lbl = i18n::installed_restore_previous();
        strip = strip.child(
            IconButton::new(&icons::REFRESH)
                .variant(IconButtonVariant::GhostMuted)
                .control_size(ControlSize::Small)
                .label(lbl)
                .help(lbl)
                .on_press(move |s: &mut S| open_restore_modal(s, res_id.clone(), hooks))
                .build(kit)
                .key(format!("inst-restore-{id}")),
        );
    }

    let ed_id = id.clone();
    let edit_lbl = if item.managed {
        i18n::installed_edit()
    } else {
        i18n::installed_adopt()
    };
    strip = strip.child(
        IconButton::new(&icons::EDIT)
            .variant(IconButtonVariant::GhostMuted)
            .control_size(ControlSize::Small)
            .label(edit_lbl)
            .help(edit_lbl)
            .on_press(move |s: &mut S| write(s).open_edit_modal_by_id(&ed_id))
            .build(kit)
            .key(format!("inst-edit-{id}")),
    );

    let del_id = id.clone();
    let del_lbl = i18n::installed_uninstall_mod();
    let mut del_btn = IconButton::new(&icons::TRASH)
        .variant(IconButtonVariant::GhostMuted)
        .control_size(ControlSize::Small)
        .label(del_lbl)
        .help(del_lbl)
        .on_press(move |s: &mut S| write(s).open_delete_confirm_single(&del_id));
    if game_running || state.bulk_busy {
        del_btn = del_btn.state(KitState::Disabled);
    }
    strip.child(del_btn.build(kit).key(format!("inst-del-{id}")))
}

fn enable_switch<S: 'static>(
    item: &RowItem,
    game_running: bool,
    bulk_busy: bool,
    kit: &Kit,
    hooks: Hooks<S>,
) -> El {
    let toggle_id = item.id.clone();
    let mut sw = Switch::new(item.enabled)
        .label(i18n::enable_named(&item.name))
        .hide_label()
        .on_toggle(move |s: &mut S| toggle_mod(s, toggle_id.clone(), hooks));
    if game_running || bulk_busy {
        sw = sw.state(KitState::Disabled);
    }
    el().key(format!("inst-sw-{}", item.id))
        .child(sw.build(kit))
}

fn open_item_detail<S: 'static>(s: &mut S, item: &RowItem, hooks: Hooks<S>) {
    if matches!(
        item.source_kind,
        SourceKind::GameBanana | SourceKind::Registry
    ) {
        (hooks.open_browse_mod)(s, &item.id);
    } else {
        (hooks.open_local_detail)(s, item);
    }
}

fn grid_card_cover<S: 'static>(
    state: &InstalledState,
    browse: &BrowseState,
    item: &RowItem,
    selected: bool,
    p: &Palette,
    hooks: Hooks<S>,
) -> El {
    let write = hooks.write;
    let sel_id = item.id.clone();
    let checkbox = selection_checkbox(
        format!("inst-sel-{}", item.id),
        selected,
        i18n::installed_select_mod(&item.name),
        true,
        p,
        move |s: &mut S| write(s).toggle_select(&sel_id),
    );

    let mut top_row = row().w_full().center_y().child(checkbox).child(spacer());
    if let Some(pak_pill) = pak_pill_overlay(item, p) {
        top_row = top_row.child(pak_pill);
    }

    let conflict_count = state.conflict_counts.get(&item.id).copied().unwrap_or(0);
    let health = state.health_by_id.get(&item.id).copied();

    let mut bottom_badges = row().gap(4.0).center_y();
    let mut has_bottom = false;
    if !item.enabled {
        bottom_badges = bottom_badges.child(ui_kit::pill(
            i18n::disabled_label(),
            Color::BLACK.alpha(0.72),
            Color::WHITE.alpha(0.22),
            Color::WHITE.alpha(0.85),
        ));
        has_bottom = true;
    }
    if !item.managed {
        bottom_badges = bottom_badges.child(ui_kit::pill(
            i18n::installed_badge_unknown(),
            Color::BLACK.alpha(0.72),
            p.warn.alpha(0.55),
            p.warn,
        ));
        has_bottom = true;
    }
    if item.has_update {
        bottom_badges = bottom_badges.child(ui_kit::pill(
            i18n::installed_badge_update_available(),
            p.ok_soft,
            p.ok.alpha(0.55),
            p.ok,
        ));
        has_bottom = true;
    }
    if item.nsfw {
        bottom_badges = bottom_badges.child(ui_kit::pill(
            i18n::nsfw_label(),
            p.danger_soft,
            p.danger.alpha(0.55),
            p.danger,
        ));
        has_bottom = true;
    }
    if conflict_count > 0 {
        let badge = i18n::installed_conflicts_row_badge(conflict_count);
        bottom_badges = bottom_badges.child(
            el().cursor(Cursor::Pointer)
                .child(ui_kit::pill(
                    &badge,
                    p.warn_soft,
                    p.warn.alpha(0.55),
                    p.warn,
                ))
                .on_press(move |s: &mut S| {
                    write(s).open_conflicts_modal();
                }),
        );
        has_bottom = true;
    }
    if let Some((status, crash_risk)) = health
        && (crash_risk
            || matches!(
                status,
                RepairStatus::NeedsUpdate | RepairStatus::Fixable | RepairStatus::PartlyFixable
            ))
    {
        bottom_badges = bottom_badges.child(health_pill(status, crash_risk, p, hooks.open_repair));
        has_bottom = true;
    }

    let mut overlay_col = col().w_full().h_full().padding(8.0).child(top_row);
    if has_bottom {
        overlay_col = overlay_col
            .child(spacer())
            .child(row().w_full().child(spacer()).child(bottom_badges));
    }

    installed_cover_surface(browse, state.show_nsfw, item, None, GRID_COVER_HEIGHT, p).child(
        el().absolute(0.0, 0.0)
            .w_full()
            .h(GRID_COVER_HEIGHT)
            .child(overlay_col),
    )
}

fn grid_mod_card<S: 'static>(
    state: &InstalledState,
    browse: &BrowseState,
    row_idx: usize,
    game_running: bool,
    p: &Palette,
    kit: &Kit,
    hooks: Hooks<S>,
) -> El {
    let Some(item) = state.rows.get(row_idx) else {
        return el().grow(1.0).min_w(0.0).h(GRID_CARD_HEIGHT);
    };
    let selected = state.selected_ids.contains(&item.id);
    let cover = grid_card_cover(state, browse, item, selected, p, hooks);

    let sub_text = item
        .author
        .as_deref()
        .map_or_else(|| item.source_label.clone(), i18n::browse_by_author);
    let mut subtitle = row().w_full().gap(6.0).center_y().child(
        text(sub_text)
            .font(type_::LABEL)
            .color(p.text_muted)
            .grow(1.0)
            .min_w(0.0)
            .shrink()
            .truncate(),
    );
    if let Some(hero) = item.hero.as_deref() {
        subtitle = subtitle.child(hero_badge(browse, hero, p));
    }

    let mut footer = row()
        .w_full()
        .gap(6.0)
        .center_y()
        .child(enable_switch(
            item,
            game_running,
            state.bulk_busy,
            kit,
            hooks,
        ))
        .child(spacer());
    if item.has_update && !state.transfers.contains_key(&item.id) {
        footer = footer.child(update_action_button(
            item,
            game_running,
            state.bulk_busy,
            kit,
            hooks,
        ));
    }
    let footer = footer.child(compact_actions(state, item, game_running, p, kit, hooks));

    let item_open = item.clone();
    grid_card_frame(format!("inst-card-{}", item.id), selected, p)
        .child(cover)
        .child(
            col()
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .padding(12.0)
                .gap(5.0)
                .child(
                    text(item.name.clone())
                        .font(CARD_TITLE)
                        .color(if item.enabled { p.text } else { p.text_muted })
                        .w_full()
                        .truncate(),
                )
                .child(subtitle)
                .child(spacer())
                .child(footer),
        )
        .on_press(move |s: &mut S| open_item_detail(s, &item_open, hooks))
}

pub(super) struct CardTheme<'a> {
    pub(super) p: &'a Palette,
    pub(super) kit: &'a Kit,
    pub(super) game_running: bool,
}

pub(super) fn build_grid_row<S: 'static>(
    state: &InstalledState,
    browse: &BrowseState,
    row_idx: usize,
    cols: usize,
    theme: &CardTheme<'_>,
    hooks: Hooks<S>,
) -> El {
    let cols = cols.max(1);
    let start = row_idx.saturating_mul(cols);
    let mut r = row().w_full().gap(GRID_ROW_GAP).pb(GRID_ROW_GAP);
    for col_idx in 0..cols {
        if let Some(&idx) = state.filtered.get(start + col_idx) {
            r = r.child(grid_mod_card(
                state,
                browse,
                idx,
                theme.game_running,
                theme.p,
                theme.kit,
                hooks,
            ));
        } else {
            r = r.child(el().grow(1.0).min_w(0.0).h(GRID_CARD_HEIGHT));
        }
    }
    r
}

fn source_pill(item: &RowItem, p: &Palette) -> El {
    match item.source_kind {
        SourceKind::CompLock => ui_kit::pill(
            &item.source_label,
            p.accent_soft,
            p.accent.alpha(0.45),
            p.accent,
        ),
        SourceKind::GameBanana => ui_kit::pill(&item.source_label, p.pill, p.border, p.text_muted),
        SourceKind::Registry => ui_kit::pill(&item.source_label, p.ok_soft, p.ok.alpha(0.45), p.ok),
        SourceKind::Manual => ui_kit::pill(
            if item.managed {
                item.source_label.as_str()
            } else {
                i18n::installed_badge_unknown()
            },
            if item.managed { p.pill } else { p.warn_soft },
            if item.managed {
                p.border
            } else {
                p.warn.alpha(0.45)
            },
            if item.managed { p.text_subtle } else { p.warn },
        ),
    }
}

fn list_row_title_line<S: 'static>(
    state: &InstalledState,
    item: &RowItem,
    p: &Palette,
    hooks: Hooks<S>,
) -> El {
    let write = hooks.write;
    let mut title_line = row()
        .w_full()
        .gap(6.0)
        .center_y()
        .child(
            text(item.name.clone())
                .font(CARD_TITLE)
                .color(if item.enabled { p.text } else { p.text_muted })
                .shrink()
                .truncate(),
        )
        .child(source_pill(item, p));

    if let Some(pak_el) = pak_pill_inline(item, p) {
        title_line = title_line.child(pak_el);
    }
    if !item.enabled {
        title_line = title_line.child(ui_kit::pill(
            i18n::disabled_label(),
            p.pill,
            p.border,
            p.text_subtle,
        ));
    }
    if item.nsfw {
        title_line = title_line.child(ui_kit::pill(
            i18n::nsfw_label(),
            p.danger_soft,
            p.danger.alpha(0.45),
            p.danger,
        ));
    }
    if item.unverified {
        title_line = title_line.child(ui_kit::pill(
            i18n::installed_badge_unverified(),
            p.warn_soft,
            p.warn.alpha(0.45),
            p.warn,
        ));
    }
    title_line = match item.drift {
        Drift::Modified => title_line.child(ui_kit::pill(
            i18n::installed_badge_modified(),
            p.warn_soft,
            p.warn.alpha(0.45),
            p.warn,
        )),
        Drift::UpdateAvailable => title_line.child(ui_kit::pill(
            i18n::installed_badge_update_available(),
            p.ok_soft,
            p.ok.alpha(0.45),
            p.ok,
        )),
        Drift::Retired => title_line.child(ui_kit::pill(
            i18n::installed_badge_retired(),
            p.danger_soft,
            p.danger.alpha(0.45),
            p.danger,
        )),
        Drift::Pristine | Drift::Untracked => title_line,
    };
    if let Some((status, crash_risk)) = state.health_by_id.get(&item.id).copied() {
        title_line = title_line.child(health_pill(status, crash_risk, p, hooks.open_repair));
    }
    let conflict_count = state.conflict_counts.get(&item.id).copied().unwrap_or(0);
    if conflict_count > 0 {
        let badge = i18n::installed_conflicts_row_badge(conflict_count);
        title_line = title_line.child(
            el().cursor(Cursor::Pointer)
                .child(ui_kit::pill(
                    &badge,
                    p.warn_soft,
                    p.warn.alpha(0.45),
                    p.warn,
                ))
                .on_press(move |s: &mut S| {
                    write(s).open_conflicts_modal();
                }),
        );
    }
    title_line
}

fn list_row_center<S: 'static>(
    state: &InstalledState,
    browse: &BrowseState,
    item: &RowItem,
    p: &Palette,
    hooks: Hooks<S>,
) -> El {
    let title_line = list_row_title_line(state, item, p, hooks);

    let mut meta_line = row().w_full().gap(6.0).center_y().child(
        text(item.display_blurb.clone())
            .font(type_::LABEL)
            .color(p.text_muted)
            .shrink()
            .truncate(),
    );
    if let Some(cat) = item.category.as_deref()
        && !(item.source_kind == SourceKind::CompLock && cat.eq_ignore_ascii_case("CompLock"))
    {
        meta_line = meta_line.child(ui_kit::pill(cat, p.pill, p.border, p.text_subtle));
    }
    if let Some(hero) = item.hero.as_deref() {
        meta_line = meta_line.child(hero_badge(browse, hero, p));
    }

    col()
        .grow(1.0)
        .min_w(0.0)
        .shrink()
        .gap(4.0)
        .child(title_line)
        .child(meta_line)
}

pub(super) fn build_list_row<S: 'static>(
    state: &InstalledState,
    browse: &BrowseState,
    filtered_idx: usize,
    p: &Palette,
    kit: &Kit,
    game_running: bool,
    hooks: Hooks<S>,
) -> El {
    let Some(&idx) = state.filtered.get(filtered_idx) else {
        return el().h(LIST_ROW_PITCH);
    };
    let Some(item) = state.rows.get(idx) else {
        return el().h(LIST_ROW_PITCH);
    };
    let write = hooks.write;
    let selected = state.selected_ids.contains(&item.id);
    let sel_id = item.id.clone();
    let checkbox = selection_checkbox(
        format!("inst-sel-{}", item.id),
        selected,
        i18n::installed_select_mod(&item.name),
        false,
        p,
        move |s: &mut S| write(s).toggle_select(&sel_id),
    );
    let thumb = installed_cover_surface(
        browse,
        state.show_nsfw,
        item,
        Some(LIST_THUMB_WIDTH),
        LIST_THUMB_HEIGHT,
        p,
    );
    let item_open = item.clone();
    let mut row_el = list_row_frame(format!("inst-row-{}", item.id), selected, p)
        .child(checkbox)
        .child(enable_switch(
            item,
            game_running,
            state.bulk_busy,
            kit,
            hooks,
        ))
        .child(thumb);
    if item.has_update && !state.transfers.contains_key(&item.id) {
        row_el = row_el.child(update_action_button(
            item,
            game_running,
            state.bulk_busy,
            kit,
            hooks,
        ));
    }
    el().w_full().pb(LIST_ROW_GAP).child(
        row_el
            .child(list_row_center(state, browse, item, p, hooks))
            .child(compact_actions(state, item, game_running, p, kit, hooks))
            .on_press(move |s: &mut S| open_item_detail(s, &item_open, hooks)),
    )
}
