//! Installed Mods list rows, drag-and-drop overlay, and edit/update/restore modal views.

use std::sync::atomic::Ordering;

use rune::tok::{radius, type_};
use rune::{Cursor, El, GrowthSpec, ScrollSpec, SurfaceFit, TextEdit, col, el, icon, row, text};
use rune_kit::{Button, ButtonVariant, ControlSize, Kit, Progress, ScrollBar, Switch};
use shiv_app::builder_bridge::BuilderKind;
use shiv_app::runtime::release_freed_memory;
use shiv_core::complock::BuilderPak;
use shiv_core::drift::Drift;
use shiv_core::sidecar::Move;
use shiv_repair::RepairStatus;

use super::worker::{
    browse_local_file, confirm_uninstall, move_order, open_restore_modal, process_next_drop,
    reload, run_edit_save, run_replace_local, run_restore, run_update_all, submit_local_install,
    submit_pak_slot, toggle_mod,
};
use super::{
    Hooks, InstalledState, LocalInstallModal, ModEditModal, RestoreModal, RowItem, SourceKind,
    UpdateFileModal,
};
use crate::i18n;
use crate::icons;
use crate::theme::Palette;
use crate::thumbs_pool::{ThumbPixels, ThumbPool};
use crate::ui_kit::{self, KICKER, MICRO_MONO, Tone};

const INSTALLED_ROW_PITCH: f32 = 90.0;

fn installed_header_actions<S: 'static>(
    state: &InstalledState,
    game_running: bool,
    kit: &Kit,
    hooks: Hooks<S>,
) -> El {
    let write = hooks.write;
    let updatable = state.updatable_ids().len();
    let mut actions = row().gap(8.0).center_y();
    if updatable > 0 {
        let mut all_btn = Button::new(i18n::installed_update_all(updatable))
            .variant(ButtonVariant::Submit)
            .control_size(ControlSize::Regular)
            .on_press(move |s: &mut S| run_update_all(s, hooks));
        if game_running || state.batch_running {
            all_btn = all_btn.state(rune_kit::State::Disabled);
        }
        actions = actions.child(el().key("inst-update-all").child(all_btn.build(kit)));
    }
    actions
        .child({
            let count = state.conflicts.as_ref().map_or(0, |r| r.pairs.len());
            let label = if state.conflicts.is_some() {
                i18n::installed_conflicts_button(count)
            } else {
                i18n::installed_conflicts_scan().to_owned()
            };
            let mut btn = Button::new(label)
                .variant(if count > 0 {
                    ButtonVariant::Outline
                } else {
                    ButtonVariant::Ghost
                })
                .control_size(ControlSize::Regular)
                .on_press(move |s: &mut S| {
                    let st = write(s);
                    if st.conflicts.is_some() {
                        st.conflicts_modal_open = true;
                    } else {
                        reload(s, false, hooks);
                    }
                });
            if state.loading {
                btn = btn.state(rune_kit::State::Disabled);
            }
            el().key("inst-conflicts-btn").child(btn.build(kit))
        })
        .child(
            el().key("inst-check-updates").child(
                Button::new(i18n::installed_check_updates())
                    .icon(&icons::REFRESH)
                    .variant(ButtonVariant::Outline)
                    .control_size(ControlSize::Regular)
                    .on_press(move |s: &mut S| reload(s, true, hooks))
                    .build(kit),
            ),
        )
        .child({
            let mut add_btn = Button::new(i18n::installed_install_mod())
                .variant(ButtonVariant::Submit)
                .control_size(ControlSize::Regular)
                .on_press(move |s: &mut S| write(s).open_local_modal("", ""));
            if game_running {
                add_btn = add_btn.state(rune_kit::State::Disabled);
            }
            el().key("inst-add-mod").child(add_btn.build(kit))
        })
}

pub(crate) fn view<S: 'static>(
    state: &InstalledState,
    game_running: bool,
    p: &Palette,
    kit: &Kit,
    hooks: Hooks<S>,
) -> El {
    let write = hooks.write;
    let open_repair = hooks.open_repair;
    let actions = installed_header_actions(state, game_running, kit, hooks);

    let sub = i18n::installed_subtitle_count(state.rows.len());
    let mut page = col()
        .key("installed-root")
        .w_full()
        .h_full()
        .padding(22.0)
        .gap(14.0)
        .child(ui_kit::page_header(
            i18n::installed_title(),
            Some(&sub),
            p,
            actions,
        ));

    if game_running {
        page = page.child(ui_kit::banner::<S>(
            "inst-running",
            Tone::Warn,
            i18n::installed_game_running_locked(),
            None,
            None,
            None,
            p,
            kit,
        ));
    }
    if state.repair_stale {
        page = page.child(ui_kit::banner(
            "inst-repair-stale",
            Tone::Warn,
            i18n::installed_repair_stale_title(),
            Some(i18n::installed_repair_stale_body().into()),
            Some((
                i18n::open_repair_label(),
                Box::new(move |s: &mut S| open_repair(s)),
            )),
            None,
            p,
            kit,
        ));
    } else if state.fixable_count() > 0 {
        let count = state.fixable_count();
        page = page.child(ui_kit::banner(
            "inst-repair-avail",
            Tone::Info,
            i18n::installed_repair_available_title(count),
            None,
            Some((
                i18n::open_repair_label(),
                Box::new(move |s: &mut S| open_repair(s)),
            )),
            None,
            p,
            kit,
        ));
    }
    if let Some((tone, msg)) = &state.banner {
        page = page.child(ui_kit::banner(
            "inst-banner",
            *tone,
            msg.clone(),
            None,
            None,
            Some(Box::new(move |s: &mut S| write(s).banner = None)),
            p,
            kit,
        ));
    }
    let _ = release_freed_memory;
    page.child(installed_list_view(state, game_running, p, kit, hooks))
}

fn installed_list_view<S: 'static>(
    state: &InstalledState,
    game_running: bool,
    p: &Palette,
    kit: &Kit,
    hooks: Hooks<S>,
) -> El {
    if state.loading && state.rows.is_empty() {
        return el().w_full().grow(1.0).center().child(
            text(i18n::installed_loading())
                .font(type_::BODY)
                .color(p.text_muted),
        );
    }
    if state.rows.is_empty() {
        return el().w_full().grow(1.0).center().child(
            text(i18n::installed_empty())
                .font(type_::BODY)
                .color(p.text_muted),
        );
    }
    let read = hooks.read;
    let read_thumbs = hooks.read_thumbs;
    let pal = *p;
    let kit_cl = kit.clone();
    col()
        .key("installed-scroll")
        .w_full()
        .grow(1.0)
        .shrink()
        .min_h(0.0)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .child(
            col()
                .w_full()
                .pr(14.0)
                .growth(GrowthSpec::default())
                .virtual_rows_version(state.view_version())
                .virtual_rows(
                    state.rows.len(),
                    INSTALLED_ROW_PITCH,
                    move |s: &S, i| read(s).row_key(i),
                    move |s: &S, i| {
                        let st = read(s);
                        let Some(item) = st.rows.get(i) else {
                            return el().h(INSTALLED_ROW_PITCH);
                        };
                        let (thumbs, thumb_pixels) = read_thumbs(s);
                        el().w_full().pb(10.0).child(mod_card(
                            st,
                            thumbs,
                            thumb_pixels,
                            item,
                            i,
                            game_running,
                            &pal,
                            &kit_cl,
                            hooks,
                        ))
                    },
                ),
        )
        .scroll_bar_styled(ui_kit::scrollbar_style(p, kit).row_pitch(INSTALLED_ROW_PITCH))
}

fn build_title_row<S: 'static>(
    item: &RowItem,
    health: Option<(RepairStatus, bool)>,
    conflict_count: usize,
    p: &Palette,
    hooks: Hooks<S>,
) -> El {
    let source_pill = match item.source_kind {
        SourceKind::CompLock => ui_kit::pill(
            &item.source_label,
            p.accent_soft,
            p.accent.alpha(0.45),
            p.accent,
        ),
        SourceKind::GameBanana => ui_kit::pill(&item.source_label, p.pill, p.border, p.text_muted),
        SourceKind::Registry => ui_kit::pill(&item.source_label, p.ok_soft, p.ok.alpha(0.45), p.ok),
        SourceKind::Manual => ui_kit::pill(&item.source_label, p.pill, p.border, p.text_subtle),
    };

    let mut title_row = row()
        .w_full()
        .gap(8.0)
        .center_y()
        .child(
            text(item.name.clone())
                .font(ui_kit::CARD_TITLE)
                .color(if item.enabled { p.text } else { p.text_muted })
                .shrink()
                .truncate(),
        )
        .child(source_pill);
    if item.nsfw {
        title_row = title_row.child(ui_kit::pill(
            i18n::nsfw_label(),
            p.danger_soft,
            p.danger.alpha(0.5),
            p.danger,
        ));
    }
    if item.unverified {
        title_row = title_row.child(ui_kit::pill(
            i18n::installed_badge_unverified(),
            p.warn_soft,
            p.warn.alpha(0.45),
            p.warn,
        ));
    }
    title_row = match item.drift {
        Drift::Modified => title_row.child(ui_kit::pill(
            i18n::installed_badge_modified(),
            p.warn_soft,
            p.warn.alpha(0.45),
            p.warn,
        )),
        Drift::UpdateAvailable => title_row.child(ui_kit::pill(
            i18n::installed_badge_update_available(),
            p.ok_soft,
            p.ok.alpha(0.45),
            p.ok,
        )),
        Drift::Retired => title_row.child(ui_kit::pill(
            i18n::installed_badge_retired(),
            p.danger_soft,
            p.danger.alpha(0.45),
            p.danger,
        )),
        Drift::Pristine | Drift::Untracked => title_row,
    };
    append_health_and_conflict_pills(title_row, health, conflict_count, p, hooks)
}

fn append_health_and_conflict_pills<S: 'static>(
    mut title_row: El,
    health: Option<(RepairStatus, bool)>,
    conflict_count: usize,
    p: &Palette,
    hooks: Hooks<S>,
) -> El {
    let write = hooks.write;
    let open_repair = hooks.open_repair;
    if let Some((status, crash_risk)) = health {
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
        title_row = title_row.child(
            el().cursor(Cursor::Pointer)
                .child(ui_kit::pill(
                    i18n::repair_status_label(status),
                    fill,
                    border,
                    fg,
                ))
                .on_press(move |s: &mut S| open_repair(s)),
        );
    }
    if conflict_count > 0 {
        let badge = i18n::installed_conflicts_row_badge(conflict_count);
        title_row = title_row.child(
            el().cursor(Cursor::Pointer)
                .child(ui_kit::pill(
                    &badge,
                    p.warn_soft,
                    p.warn.alpha(0.45),
                    p.warn,
                ))
                .on_press(move |s: &mut S| {
                    write(s).conflicts_modal_open = true;
                }),
        );
    }
    title_row
}

#[allow(clippy::too_many_arguments)]
fn mod_card<S: 'static>(
    state: &InstalledState,
    thumbs: &ThumbPool,
    thumb_pixels: &ThumbPixels,
    item: &RowItem,
    idx: usize,
    game_running: bool,
    p: &Palette,
    kit: &Kit,
    hooks: Hooks<S>,
) -> El {
    let id = item.id.clone();
    let thumb = build_thumb_slot(thumbs, thumb_pixels, state.show_nsfw, item, p);
    let slot_controls = build_slot_controls(state, item, idx, game_running, p, kit, hooks);
    let title_row = build_title_row(
        item,
        state.health_by_id.get(&item.id).copied(),
        state.conflict_counts.get(&item.id).copied().unwrap_or(0),
        p,
        hooks,
    );

    let open_id = item.id.clone();
    let open_name = item.name.clone();
    let open_vpks = item.vpks.clone();
    let open_ver = item.version.clone();
    let open_kind = item.source_kind;
    let open_browse = hooks.open_browse_mod;
    let open_local = hooks.open_local_detail;

    let info_col = col()
        .grow(1.0)
        .min_w(0.0)
        .shrink()
        .gap(5.0)
        .cursor(Cursor::Pointer)
        .child(title_row)
        .child(
            text(item.display_blurb.clone())
                .font(type_::LABEL)
                .color(p.text_muted)
                .w_full()
                .truncate(),
        )
        .on_press(move |s: &mut S| {
            if matches!(open_kind, SourceKind::GameBanana | SourceKind::Registry) {
                open_browse(s, &open_id);
            } else {
                open_local(s, open_name.clone(), open_vpks.clone(), open_ver.clone());
            }
        });

    let actions = build_card_actions(state, item, game_running, p, kit, hooks);

    let toggle_id = id.clone();
    let mut toggle = Switch::new(item.enabled)
        .label(i18n::enable_named(&item.name))
        .hide_label()
        .on_toggle(move |s: &mut S| toggle_mod(s, toggle_id.clone(), hooks));
    if game_running {
        toggle = toggle.state(rune_kit::State::Disabled);
    }

    row()
        .key(format!("inst-row-{id}"))
        .w_full()
        .h(INSTALLED_ROW_PITCH - 10.0)
        .padding(12.0)
        .gap(12.0)
        .center_y()
        .radius(radius::MD)
        .fill(p.surface)
        .border(1.0, p.border)
        .hover_fill(p.surface_raised)
        .child(slot_controls)
        .child(el().key(format!("inst-sw-{id}")).child(toggle.build(kit)))
        .child(thumb)
        .child(info_col)
        .child(actions)
}

fn build_thumb_slot(
    thumbs: &ThumbPool,
    thumb_pixels: &ThumbPixels,
    show_nsfw: bool,
    item: &RowItem,
    p: &Palette,
) -> El {
    let obscure = item.nsfw && !show_nsfw;
    let mut box_el = el()
        .size(96.0, 54.0)
        .clip_rounded(radius::SM)
        .fill(p.sunken)
        .border(1.0, p.border)
        .center();
    if let Some(url) = item.thumb_url.as_deref().filter(|u| !u.is_empty()) {
        if let Some(px) = thumb_pixels.get_display(url, obscure) {
            box_el = box_el.pixels_fit(px, SurfaceFit::Fill);
        } else {
            thumbs.request_with_blur(url, obscure);
            box_el = box_el.child(icon(&icons::CUBE, 18.0).color(p.text_subtle));
        }
    } else {
        box_el = box_el.child(icon(&icons::CUBE, 18.0).color(p.text_subtle));
    }
    box_el
}

fn build_slot_controls<S: 'static>(
    state: &InstalledState,
    item: &RowItem,
    idx: usize,
    game_running: bool,
    p: &Palette,
    kit: &Kit,
    hooks: Hooks<S>,
) -> El {
    let write = hooks.write;
    let id_sub = item.id.clone();
    let id_ed = item.id.clone();
    let id_up = item.id.clone();
    let id_dn = item.id.clone();
    let fallback;
    let edit_ref = if let Some(edit) = state.pak_inputs.get(&item.id) {
        edit
    } else {
        fallback = TextEdit::new(format!("{}", idx + 1));
        &fallback
    };

    let slot_input = el().w(44.0).child(
        ui_kit::InputSpec::new("slot-in", edit_ref, "#", move |s: &mut S| {
            write(s)
                .pak_inputs
                .entry(id_ed.clone())
                .or_insert_with(|| TextEdit::new(""))
        })
        .height(28.0)
        .read_only(game_running)
        .on_submit(move |s: &mut S, _| submit_pak_slot(s, &id_sub, hooks))
        .build(p, kit),
    );

    row().gap(4.0).center_y().child(slot_input).child(
        col()
            .gap(2.0)
            .child(
                el().size(20.0, 14.0)
                    .center()
                    .cursor(Cursor::Pointer)
                    .radius(3.0)
                    .hover_fill(p.pill_hover)
                    .child(icon(&icons::ARROW_UP, 10.0).color(p.text_muted))
                    .on_press(move |s: &mut S| {
                        if !game_running {
                            move_order(s, &id_up, Move::Up, hooks);
                        }
                    }),
            )
            .child(
                el().size(20.0, 14.0)
                    .center()
                    .cursor(Cursor::Pointer)
                    .radius(3.0)
                    .hover_fill(p.pill_hover)
                    .child(icon(&icons::ARROW_DOWN, 10.0).color(p.text_muted))
                    .on_press(move |s: &mut S| {
                        if !game_running {
                            move_order(s, &id_dn, Move::Down, hooks);
                        }
                    }),
            ),
    )
}

fn build_card_actions<S: 'static>(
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
        return transfer_progress_box(tr, p, kit);
    }

    if state.uninstall_confirm.as_deref() == Some(id.as_str()) {
        return uninstall_confirm_row(&id, p, kit, hooks);
    }

    let mut r = row().gap(6.0).center_y();
    if item.has_update {
        let upd_id = id.clone();
        let upd_cb = hooks.update_browse_mod;
        let mut ubtn = Button::new(item.update_label.as_deref().map_or_else(
            || i18n::update_label().to_owned(),
            i18n::installed_update_to,
        ))
        .variant(ButtonVariant::Submit)
        .control_size(ControlSize::Regular)
        .on_press(move |s: &mut S| upd_cb(s, upd_id.clone()));
        if game_running {
            ubtn = ubtn.state(rune_kit::State::Disabled);
        }
        r = r.child(ubtn.build(kit));
    }
    if let Some(bp) = item.builder_pak {
        r = r.child(customize_builder_button(bp, kit, hooks));
    }
    if item.can_restore {
        let res_id = id.clone();
        r = r.child(
            Button::new(i18n::installed_restore_previous())
                .variant(ButtonVariant::Outline)
                .control_size(ControlSize::Regular)
                .on_press(move |s: &mut S| open_restore_modal(s, res_id.clone(), hooks))
                .build(kit),
        );
    }
    let ed_id = id.clone();
    r = r
        .child(
            Button::new(if item.managed {
                i18n::installed_edit()
            } else {
                i18n::installed_adopt()
            })
            .variant(ButtonVariant::Ghost)
            .control_size(ControlSize::Regular)
            .on_press(move |s: &mut S| write(s).open_edit_modal_by_id(&ed_id))
            .build(kit),
        )
        .child({
            let un_id = id.clone();
            let mut dbtn = Button::new("")
                .icon(&icons::TRASH)
                .variant(ButtonVariant::Ghost)
                .control_size(ControlSize::Regular)
                .on_press(move |s: &mut S| write(s).set_uninstall_confirm(Some(un_id.clone())));
            if game_running {
                dbtn = dbtn.state(rune_kit::State::Disabled);
            }
            let uninstall_lbl = i18n::installed_uninstall_mod();
            dbtn.build(kit).label(uninstall_lbl).help(uninstall_lbl)
        });
    r
}

fn transfer_progress_box(tr: &super::ActiveTransferBar, p: &Palette, kit: &Kit) -> El {
    col()
        .w(160.0)
        .gap(4.0)
        .child(
            text(if tr.installing {
                i18n::installing_ellipsis().to_owned()
            } else {
                i18n::installed_downloading_pct(tr.pct)
            })
            .font(MICRO_MONO)
            .color(p.accent),
        )
        .child(Progress::new((!tr.installing).then_some(f32::from(tr.pct) / 100.0)).build(kit))
}

fn uninstall_confirm_row<S: 'static>(mod_id: &str, p: &Palette, kit: &Kit, hooks: Hooks<S>) -> El {
    let keep_cb = hooks.write;
    let del_id = mod_id.to_owned();
    row()
        .gap(6.0)
        .center_y()
        .child(
            text(i18n::installed_delete_files_confirm())
                .font(type_::LABEL)
                .color(p.danger),
        )
        .child(
            Button::new(i18n::keep_label())
                .variant(ButtonVariant::Outline)
                .control_size(ControlSize::Regular)
                .on_press(move |s: &mut S| keep_cb(s).set_uninstall_confirm(None))
                .build(kit),
        )
        .child(
            Button::new(i18n::delete_label())
                .variant(ButtonVariant::Danger)
                .control_size(ControlSize::Regular)
                .on_press(move |s: &mut S| confirm_uninstall(s, del_id.clone(), hooks))
                .build(kit),
        )
}

fn customize_builder_button<S: 'static>(bp: BuilderPak, kit: &Kit, hooks: Hooks<S>) -> El {
    let kind = match bp {
        BuilderPak::HpBars { .. } => BuilderKind::HpBars,
        BuilderPak::Hitsound => BuilderKind::Hitsound,
    };
    let open_builder = hooks.open_builder;
    Button::new(i18n::installed_customize_builder())
        .variant(ButtonVariant::Outline)
        .control_size(ControlSize::Regular)
        .on_press(move |s: &mut S| open_builder(s, kind))
        .build(kit)
}

/// Renders active Installed modals or drag-and-drop overlay over the entire window.
pub(crate) fn overlay_view<S: 'static>(
    state: &InstalledState,
    game_running: bool,
    p: &Palette,
    kit: &Kit,
    hooks: Hooks<S>,
) -> Option<El> {
    if state.drag_hovering {
        return Some(drop_overlay(p));
    }
    if let Some(m) = &state.local_modal {
        return Some(local_install_dialog(state, m, p, kit, hooks));
    }
    if let Some(m) = &state.update_file_modal {
        return Some(update_file_dialog(m, p, kit, hooks));
    }
    if let Some(m) = &state.edit_modal {
        return Some(edit_mod_dialog(state, m, p, kit, hooks));
    }
    if let Some(m) = &state.restore_modal {
        return Some(restore_dialog(m, p, kit, hooks));
    }
    if state.conflicts_modal_open {
        return Some(conflicts_dialog(state, game_running, p, kit, hooks));
    }
    None
}

fn drop_overlay(p: &Palette) -> El {
    el().key("drop-overlay")
        .absolute(0.0, 0.0)
        .w_full()
        .h_full()
        .center()
        .fill(p.sunken.alpha(0.84))
        .child(
            col()
                .padding(32.0)
                .gap(10.0)
                .center_y()
                .radius(radius::MD)
                .fill(p.surface_raised)
                .border(2.0, p.accent)
                .child(icon(&icons::FOLDER, 32.0).color(p.accent))
                .child(
                    text(i18n::installed_drop_hint())
                        .font(ui_kit::CARD_TITLE)
                        .color(p.text),
                ),
        )
}

fn local_install_dialog<S: 'static>(
    state: &InstalledState,
    modal: &LocalInstallModal,
    p: &Palette,
    kit: &Kit,
    hooks: Hooks<S>,
) -> El {
    let write = hooks.write;
    let card = col()
        .w_full()
        .gap(12.0)
        .child(
            text(i18n::installed_modal_local_title())
                .font(KICKER)
                .color(p.text_subtle),
        )
        .child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .child(
                    el().grow(1.0).min_w(0.0).child(
                        ui_kit::InputSpec::new(
                            "local-src-in",
                            &state.local_source_input,
                            i18n::installed_modal_path_placeholder(),
                            move |s: &mut S| &mut write(s).local_source_input,
                        )
                        .on_submit(move |s: &mut S, _| submit_local_install(s, hooks))
                        .build(p, kit),
                    ),
                )
                .child(
                    Button::new(i18n::game_browse())
                        .variant(ButtonVariant::Outline)
                        .control_size(ControlSize::Regular)
                        .on_press(move |s: &mut S| browse_local_file(s, hooks))
                        .build(kit),
                ),
        )
        .child(
            ui_kit::InputSpec::new(
                "local-name-in",
                &state.local_name_input,
                i18n::installed_modal_display_name_placeholder(),
                move |s: &mut S| &mut write(s).local_name_input,
            )
            .build(p, kit),
        );

    let card = if let Some(err) = &modal.error {
        card.child(
            text(err.clone())
                .font(type_::LABEL)
                .color(p.danger)
                .w_full()
                .wrap(),
        )
    } else {
        card
    };

    let card = card.child(ui_kit::modal_footer(vec![
        Button::new(i18n::cancel())
            .variant(ButtonVariant::Ghost)
            .control_size(ControlSize::Regular)
            .on_press(move |s: &mut S| {
                if let Some(m) = write(s).local_modal.take()
                    && let Some(c) = m.link_cancel
                {
                    c.store(true, Ordering::Relaxed);
                }
            })
            .build(kit),
        {
            let mut b = Button::new(if modal.busy {
                i18n::installing_ellipsis()
            } else {
                i18n::install_label()
            })
            .variant(ButtonVariant::Submit)
            .control_size(ControlSize::Regular)
            .on_press(move |s: &mut S| submit_local_install(s, hooks));
            if modal.busy {
                b = b.state(rune_kit::State::Disabled);
            }
            b.build(kit)
        },
    ]));

    ui_kit::modal_backdrop(
        "local-install-dlg",
        520.0,
        p,
        card,
        Some(Box::new(move |s: &mut S| {
            write(s).local_modal = None;
        })),
    )
}

fn update_file_dialog<S: 'static>(
    modal: &UpdateFileModal,
    p: &Palette,
    kit: &Kit,
    hooks: Hooks<S>,
) -> El {
    let write = hooks.write;
    let file_as_new = modal.file.clone();
    let mut actions = vec![
        Button::new(i18n::cancel())
            .variant(ButtonVariant::Ghost)
            .control_size(ControlSize::Regular)
            .on_press(move |s: &mut S| {
                write(s).update_file_modal = None;
                process_next_drop(s, hooks);
            })
            .build(kit),
    ];
    if modal.allow_new {
        actions.push(
            Button::new(i18n::installed_modal_install_as_new())
                .variant(ButtonVariant::Outline)
                .control_size(ControlSize::Regular)
                .on_press(move |s: &mut S| {
                    let st = write(s);
                    st.update_file_modal = None;
                    st.open_local_modal(&file_as_new.display().to_string(), "");
                })
                .build(kit),
        );
    }
    actions.push(
        Button::new(if modal.busy {
            i18n::updating_ellipsis()
        } else {
            i18n::installed_modal_replace_existing()
        })
        .variant(ButtonVariant::Submit)
        .control_size(ControlSize::Regular)
        .on_press(move |s: &mut S| run_replace_local(s, hooks))
        .build(kit),
    );

    let mut card = col()
        .w_full()
        .gap(12.0)
        .child(
            text(i18n::installed_modal_match_title())
                .font(KICKER)
                .color(p.text_subtle),
        )
        .child(
            text(modal.target_name.clone())
                .font(ui_kit::CARD_TITLE)
                .color(p.text),
        )
        .child(
            text(i18n::installed_modal_match_body(
                &modal.file.display().to_string(),
                &modal.reason,
            ))
            .font(type_::LABEL)
            .color(p.text_muted)
            .w_full()
            .wrap(),
        );
    if let Some(err) = &modal.error {
        card = card.child(
            text(err.clone())
                .font(type_::LABEL)
                .color(p.danger)
                .w_full()
                .wrap(),
        );
    }
    card = card.child(ui_kit::modal_footer(actions));

    ui_kit::modal_backdrop::<S>("update-file-dlg", 500.0, p, card, None)
}

fn edit_mod_dialog<S: 'static>(
    state: &InstalledState,
    modal: &ModEditModal,
    p: &Palette,
    kit: &Kit,
    hooks: Hooks<S>,
) -> El {
    let write = hooks.write;
    let mut card = col()
        .w_full()
        .gap(12.0)
        .child(
            text(if modal.adopt {
                i18n::installed_modal_adopt_title()
            } else {
                i18n::installed_modal_edit_title()
            })
            .font(KICKER)
            .color(p.text_subtle),
        )
        .child(
            ui_kit::InputSpec::new(
                "edit-mod-name",
                &state.edit_name_input,
                i18n::installed_modal_mod_name_placeholder(),
                move |s: &mut S| &mut write(s).edit_name_input,
            )
            .build(p, kit),
        )
        .child(
            ui_kit::InputSpec::new(
                "edit-mod-pak",
                &state.edit_pak_input,
                i18n::installed_modal_pak_placeholder(),
                move |s: &mut S| &mut write(s).edit_pak_input,
            )
            .build(p, kit),
        )
        .child(
            ui_kit::InputSpec::new(
                "edit-mod-notes",
                &state.edit_notes_input,
                i18n::installed_modal_notes_placeholder(),
                move |s: &mut S| &mut write(s).edit_notes_input,
            )
            .build(p, kit),
        );
    if let Some(err) = &modal.error {
        card = card.child(text(err.clone()).font(type_::LABEL).color(p.danger));
    }
    card = card.child(ui_kit::modal_footer(vec![
        Button::new(i18n::cancel())
            .variant(ButtonVariant::Ghost)
            .control_size(ControlSize::Regular)
            .on_press(move |s: &mut S| write(s).edit_modal = None)
            .build(kit),
        Button::new(if modal.adopt {
            i18n::installed_adopt()
        } else {
            i18n::save_label()
        })
        .variant(ButtonVariant::Submit)
        .control_size(ControlSize::Regular)
        .on_press(move |s: &mut S| run_edit_save(s, hooks))
        .build(kit),
    ]));

    ui_kit::modal_backdrop(
        "edit-mod-dlg",
        460.0,
        p,
        card,
        Some(Box::new(move |s: &mut S| write(s).edit_modal = None)),
    )
}

fn restore_dialog<S: 'static>(modal: &RestoreModal, p: &Palette, kit: &Kit, hooks: Hooks<S>) -> El {
    let write = hooks.write;
    let id = modal.mod_id.clone();
    let card = col()
        .w_full()
        .gap(12.0)
        .child(
            text(i18n::installed_modal_restore_title())
                .font(KICKER)
                .color(p.text_subtle),
        )
        .child(
            text(modal.name.clone())
                .font(ui_kit::CARD_TITLE)
                .color(p.text),
        )
        .child(
            text(i18n::installed_modal_restore_body(
                modal
                    .current_ver
                    .as_deref()
                    .unwrap_or_else(|| i18n::installed_modal_current_fallback()),
                modal
                    .backup
                    .sidecar
                    .version_label
                    .as_deref()
                    .unwrap_or_else(|| i18n::installed_modal_backup_fallback()),
            ))
            .font(type_::LABEL)
            .color(p.text_muted)
            .w_full()
            .wrap(),
        )
        .child(ui_kit::modal_footer(vec![
            Button::new(i18n::cancel())
                .variant(ButtonVariant::Ghost)
                .control_size(ControlSize::Regular)
                .on_press(move |s: &mut S| write(s).restore_modal = None)
                .build(kit),
            Button::new(i18n::restore_backup_label())
                .variant(ButtonVariant::Submit)
                .control_size(ControlSize::Regular)
                .on_press(move |s: &mut S| run_restore(s, id.clone(), hooks))
                .build(kit),
        ]));

    ui_kit::modal_backdrop(
        "restore-dlg",
        460.0,
        p,
        card,
        Some(Box::new(move |s: &mut S| write(s).restore_modal = None)),
    )
}

fn conflict_pair_card<S: 'static>(
    state: &InstalledState,
    pair: &shiv_core::vpk_inspect::ConflictPairSummary,
    game_running: bool,
    p: &Palette,
    kit: &Kit,
    hooks: Hooks<S>,
) -> El {
    let mut card = col()
        .w_full()
        .padding(12.0)
        .gap(6.0)
        .radius(radius::SM)
        .fill(p.sunken)
        .border(1.0, p.border)
        .child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .child(
                    text(i18n::installed_conflicts_summary(
                        &pair.winner_name,
                        &pair.loser_name,
                    ))
                    .font(ui_kit::CARD_TITLE)
                    .color(p.text)
                    .grow(1.0)
                    .min_w(0.0)
                    .wrap(),
                )
                .child(ui_kit::pill(
                    &i18n::installed_conflicts_files(pair.file_count),
                    p.warn_soft,
                    p.warn.alpha(0.45),
                    p.warn,
                )),
        );
    for sample in &pair.sample_paths {
        card = card.child(
            text(sample.clone())
                .font(MICRO_MONO)
                .color(p.text_subtle)
                .w_full()
                .truncate(),
        );
    }
    let winner_idx = state.index_of(&pair.winner_id);
    let loser_id_move = pair.loser_id.clone();
    let loser_id_disable = pair.loser_id.clone();
    let mut move_btn = Button::new(i18n::installed_conflicts_move_above())
        .variant(ButtonVariant::Outline)
        .control_size(ControlSize::Regular)
        .on_press(move |s: &mut S| {
            if let Some(target_idx) = winner_idx {
                move_order(s, &loser_id_move, Move::To(target_idx), hooks);
            }
        });
    let mut disable_btn = Button::new(i18n::installed_conflicts_disable_loser())
        .variant(ButtonVariant::Ghost)
        .control_size(ControlSize::Regular)
        .on_press(move |s: &mut S| toggle_mod(s, loser_id_disable.clone(), hooks));
    if game_running || winner_idx.is_none() {
        move_btn = move_btn.state(rune_kit::State::Disabled);
    }
    if game_running {
        disable_btn = disable_btn.state(rune_kit::State::Disabled);
    }
    card.child(
        row()
            .w_full()
            .gap(8.0)
            .child(move_btn.build(kit))
            .child(disable_btn.build(kit)),
    )
}

fn conflicts_dialog<S: 'static>(
    state: &InstalledState,
    game_running: bool,
    p: &Palette,
    kit: &Kit,
    hooks: Hooks<S>,
) -> El {
    let write = hooks.write;
    let report = state.conflicts.as_ref();
    let pairs = report.map_or(&[][..], |r| r.pairs.as_slice());
    let scanned_mods = report.map_or(0, |r| r.scanned_mods);

    let mut body = col().w_full().gap(10.0);
    if pairs.is_empty() {
        body = body.child(
            text(i18n::installed_conflicts_none(scanned_mods))
                .font(type_::BODY)
                .color(p.text_muted)
                .w_full()
                .wrap(),
        );
    } else {
        let mut list = col().w_full().gap(10.0);
        for pair in pairs {
            list = list.child(conflict_pair_card(state, pair, game_running, p, kit, hooks));
        }
        body = body.child(
            col()
                .key("conflicts-modal-scroll")
                .w_full()
                .max_h(420.0)
                .scroll(ScrollSpec {
                    stick_bottom: false,
                })
                .child(list.pr(12.0))
                .scroll_bar_styled(ui_kit::scrollbar_style(p, kit)),
        );
    }

    let card = col()
        .w_full()
        .gap(12.0)
        .child(
            text(i18n::installed_conflicts_modal_title())
                .font(KICKER)
                .color(p.text_subtle),
        )
        .child(body)
        .child(ui_kit::modal_footer(vec![
            Button::new(i18n::close_label())
                .variant(ButtonVariant::Ghost)
                .control_size(ControlSize::Regular)
                .on_press(move |s: &mut S| write(s).conflicts_modal_open = false)
                .build(kit),
        ]));

    ui_kit::modal_backdrop(
        "installed-conflicts-dlg",
        600.0,
        p,
        card,
        Some(Box::new(move |s: &mut S| {
            write(s).conflicts_modal_open = false;
        })),
    )
}
