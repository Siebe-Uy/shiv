//! Installed Mods header, filter toolbar, bulk-action bar, virtualized Grid/List body,
//! and overlay dialogs (Reorder, Link to GameBanana, Delete confirm, Edit, Restore, Conflicts).

use std::sync::atomic::Ordering;

use rune::tok::{radius, type_};
use rune::{El, GrowthSpec, ScrollSpec, Tx, col, el, icon, row, spacer, text};
use rune_kit::{
    Button, ButtonVariant, ControlSize, IconButton, IconButtonVariant, Kit, ScrollBar,
    SegmentedControl, State as KitState, Switch,
};
use shiv_core::sidecar::Move;

use super::cards::{CardTheme, build_grid_row, build_list_row};
use super::reorder::reorder_dialog;
use super::worker::{
    browse_local_file, move_order, process_next_drop, reload, run_bulk_set_enabled,
    run_delete_confirmed, run_edit_save, run_replace_local, run_restore, run_update_all,
    submit_link_gamebanana, submit_local_install, toggle_mod,
};
use super::{
    DeleteConfirmModal, Hooks, InstalledState, LinkGameBananaModal, LocalInstallModal,
    ModEditModal, RestoreModal, StatusFilter, UpdateFileModal,
};
use crate::browse::BrowseViewMode;
use crate::i18n;
use crate::icons;
use crate::mod_cards::{GRID_ROW_PITCH, LIST_ROW_PITCH, grid_columns, view_mode_toggle};
use crate::theme::Palette;
use crate::ui_kit::{self, KICKER, MICRO_MONO, Tone};

fn installed_header_actions<S: 'static>(
    state: &InstalledState,
    game_running: bool,
    kit: &Kit,
    hooks: Hooks<S>,
) -> El {
    let write = hooks.write;
    let updatable = state.updatable_ids().len();
    let has_movable = state.rows.iter().any(|r| !r.pak_numbers.is_empty());
    let mut actions = row().gap(8.0).center_y();

    if updatable > 0 {
        let mut all_btn = Button::new(i18n::installed_update_all(updatable))
            .variant(ButtonVariant::Submit)
            .control_size(ControlSize::Regular)
            .on_press(move |s: &mut S| run_update_all(s, hooks));
        if game_running || state.batch_running {
            all_btn = all_btn.state(KitState::Disabled);
        }
        actions = actions.child(el().key("inst-update-all").child(all_btn.build(kit)));
    }

    let mut reorder_btn = Button::new(i18n::installed_reorder_button())
        .icon(&icons::REORDER)
        .variant(ButtonVariant::Outline)
        .control_size(ControlSize::Regular)
        .on_press(move |s: &mut S| write(s).open_reorder_modal());
    if !has_movable || state.loading || state.bulk_busy {
        reorder_btn = reorder_btn.state(KitState::Disabled);
    }
    actions = actions.child(el().key("inst-reorder-btn").child(reorder_btn.build(kit)));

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
                btn = btn.state(KitState::Disabled);
            }
            el().key("inst-conflicts-btn").child(btn.build(kit))
        })
        .child(
            IconButton::new(&icons::REFRESH)
                .variant(IconButtonVariant::Neutral)
                .control_size(ControlSize::Regular)
                .label(i18n::installed_check_updates())
                .help(i18n::installed_check_updates())
                .on_press(move |s: &mut S| reload(s, true, hooks))
                .build(kit)
                .key("inst-check-updates"),
        )
        .child({
            let mut add_btn = Button::new(i18n::installed_install_mod())
                .variant(ButtonVariant::Submit)
                .control_size(ControlSize::Regular)
                .on_press(move |s: &mut S| write(s).open_local_modal("", ""));
            if game_running {
                add_btn = add_btn.state(KitState::Disabled);
            }
            el().key("inst-add-mod").child(add_btn.build(kit))
        })
}

fn installed_toolbar<S: 'static>(
    state: &InstalledState,
    view_mode: BrowseViewMode,
    stage_width: f32,
    p: &Palette,
    kit: &Kit,
    hooks: Hooks<S>,
) -> El {
    let write = hooks.write;
    let search_bar = ui_kit::InputSpec::new(
        "inst-search",
        &state.search,
        i18n::installed_search_placeholder(),
        move |s: &mut S| &mut write(s).search,
    )
    .leading(&icons::SEARCH)
    .clear_button(true)
    .on_change(move |s: &mut S, tx| {
        write(s).apply_filter();
        tx.scroll_to_y("installed-scroll", 0.0);
    })
    .on_clear(move |s: &mut S, tx| {
        let st = write(s);
        st.search.text.clear();
        st.apply_filter();
        tx.scroll_to_y("installed-scroll", 0.0);
    })
    .build(p, kit);

    let (enabled_cnt, disabled_cnt) = state.enabled_disabled_counts();
    let all_lbl = i18n::installed_filter_all(state.rows.len());
    let enabled_lbl = i18n::installed_filter_enabled(enabled_cnt);
    let disabled_lbl = i18n::installed_filter_disabled(disabled_cnt);
    let filter_labels = [
        all_lbl.as_str(),
        enabled_lbl.as_str(),
        disabled_lbl.as_str(),
    ];
    let filter_idx = match state.status_filter {
        StatusFilter::All => 0,
        StatusFilter::Enabled => 1,
        StatusFilter::Disabled => 2,
    };
    let status_seg = el().key("inst-status-filter").child(
        SegmentedControl::new(&filter_labels, Some(filter_idx))
            .fit()
            .on_pick(move |s: &mut S, idx, tx: &mut Tx| {
                let next = match idx {
                    1 => StatusFilter::Enabled,
                    2 => StatusFilter::Disabled,
                    _ => StatusFilter::All,
                };
                write(s).set_status_filter(next);
                tx.scroll_to_y("installed-scroll", 0.0);
            })
            .build(kit),
    );

    let select_all_btn = (!state.filtered.is_empty()).then(|| {
        el().key("inst-select-all").child(
            Button::new(i18n::installed_bulk_select_all())
                .variant(ButtonVariant::Ghost)
                .control_size(ControlSize::Regular)
                .on_press(move |s: &mut S| write(s).select_all_visible())
                .build(kit),
        )
    });

    let view_toggle = view_mode_toggle(view_mode, "installed-scroll", p, kit, hooks.set_view_mode);

    if stage_width >= 960.0 {
        let mut r = row()
            .w_full()
            .gap(10.0)
            .center_y()
            .child(el().grow(1.0).min_w(180.0).max_w(320.0).child(search_bar))
            .child(status_seg)
            .child(spacer());
        if let Some(btn) = select_all_btn {
            r = r.child(btn);
        }
        r.child(view_toggle)
    } else {
        let mut second = row()
            .w_full()
            .gap(8.0)
            .center_y()
            .child(status_seg)
            .child(spacer());
        if let Some(btn) = select_all_btn {
            second = second.child(btn);
        }
        col()
            .w_full()
            .gap(8.0)
            .child(
                row()
                    .w_full()
                    .gap(8.0)
                    .center_y()
                    .child(el().grow(1.0).min_w(0.0).child(search_bar))
                    .child(view_toggle),
            )
            .child(second)
    }
}

fn bulk_action_bar<S: 'static>(
    state: &InstalledState,
    game_running: bool,
    p: &Palette,
    kit: &Kit,
    hooks: Hooks<S>,
) -> El {
    let write = hooks.write;
    let count = state.selected_ids.len();
    let (can_enable, can_disable) = state.selected_enable_disable_counts();
    let disabled = game_running || state.bulk_busy;

    let mut en_btn = Button::new(i18n::installed_bulk_enable())
        .variant(ButtonVariant::Outline)
        .control_size(ControlSize::Small)
        .on_press(move |s: &mut S| run_bulk_set_enabled(s, true, hooks));
    if disabled || can_enable == 0 {
        en_btn = en_btn.state(KitState::Disabled);
    }

    let mut dis_btn = Button::new(i18n::installed_bulk_disable())
        .variant(ButtonVariant::Outline)
        .control_size(ControlSize::Small)
        .on_press(move |s: &mut S| run_bulk_set_enabled(s, false, hooks));
    if disabled || can_disable == 0 {
        dis_btn = dis_btn.state(KitState::Disabled);
    }

    let mut del_btn = Button::new(i18n::installed_bulk_delete())
        .icon(&icons::TRASH)
        .variant(ButtonVariant::Danger)
        .control_size(ControlSize::Small)
        .on_press(move |s: &mut S| write(s).open_delete_confirm_selected());
    if disabled {
        del_btn = del_btn.state(KitState::Disabled);
    }

    row()
        .key("inst-bulk-bar")
        .w_full()
        .px(12.0)
        .py(8.0)
        .gap(8.0)
        .center_y()
        .radius(radius::MD)
        .fill(p.accent_soft)
        .border(1.0, p.accent.alpha(0.5))
        .child(ui_kit::pill(
            &i18n::installed_bulk_selected(count),
            p.accent,
            p.accent,
            p.accent_fg,
        ))
        .child(
            Button::new(i18n::installed_bulk_select_all())
                .variant(ButtonVariant::Ghost)
                .control_size(ControlSize::Small)
                .on_press(move |s: &mut S| write(s).select_all_visible())
                .build(kit),
        )
        .child(
            Button::new(i18n::installed_bulk_clear())
                .variant(ButtonVariant::Ghost)
                .control_size(ControlSize::Small)
                .on_press(move |s: &mut S| write(s).clear_selection())
                .build(kit),
        )
        .child(spacer())
        .child(en_btn.build(kit))
        .child(dis_btn.build(kit))
        .child(del_btn.build(kit))
}

pub(crate) fn view<S: 'static>(
    state: &InstalledState,
    view_mode: BrowseViewMode,
    game_running: bool,
    stage_width: f32,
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
        .gap(12.0)
        .child(ui_kit::page_header(
            i18n::installed_title(),
            Some(&sub),
            p,
            actions,
        ))
        .child(installed_toolbar(
            state,
            view_mode,
            stage_width,
            p,
            kit,
            hooks,
        ));

    if !state.selected_ids.is_empty() {
        page = page.child(bulk_action_bar(state, game_running, p, kit, hooks));
    }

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
    page.child(installed_list_view(
        state,
        view_mode,
        game_running,
        stage_width,
        p,
        kit,
        hooks,
    ))
}

fn installed_list_view<S: 'static>(
    state: &InstalledState,
    view_mode: BrowseViewMode,
    game_running: bool,
    stage_width: f32,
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
    if state.filtered.is_empty() {
        return el().w_full().grow(1.0).center().child(
            text(i18n::installed_empty_filtered())
                .font(type_::BODY)
                .color(p.text_muted),
        );
    }

    let read = hooks.read;
    let read_browse = hooks.read_browse;
    let pal = *p;
    let kit_cl = kit.clone();
    let cols = grid_columns(stage_width);

    let (pitch, list_el) = match view_mode {
        BrowseViewMode::Grid => {
            let count = state.filtered.len().div_ceil(cols);
            let grid = col()
                .key("installed-rows")
                .w_full()
                .pr(14.0)
                .growth(GrowthSpec::default())
                .virtual_rows_version(state.virtual_version(view_mode, cols))
                .virtual_rows(
                    count,
                    GRID_ROW_PITCH,
                    move |s: &S, i| read(s).grid_row_key(i, cols),
                    move |s: &S, i| {
                        let theme = CardTheme {
                            p: &pal,
                            kit: &kit_cl,
                            game_running,
                        };
                        build_grid_row(read(s), read_browse(s), i, cols, &theme, hooks)
                    },
                );
            (GRID_ROW_PITCH, grid)
        }
        BrowseViewMode::List => {
            let count = state.filtered.len();
            let list = col()
                .key("installed-rows")
                .w_full()
                .pr(14.0)
                .growth(GrowthSpec::default())
                .virtual_rows_version(state.virtual_version(view_mode, cols))
                .virtual_rows(
                    count,
                    LIST_ROW_PITCH,
                    move |s: &S, i| read(s).filtered_row_key(i),
                    move |s: &S, i| {
                        build_list_row(
                            read(s),
                            read_browse(s),
                            i,
                            &pal,
                            &kit_cl,
                            game_running,
                            hooks,
                        )
                    },
                );
            (LIST_ROW_PITCH, list)
        }
    };

    col()
        .key("installed-scroll")
        .w_full()
        .grow(1.0)
        .shrink()
        .min_h(0.0)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .child(list_el)
        .scroll_bar_styled(ui_kit::scrollbar_style(p, kit).row_pitch(pitch))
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
    if let Some(m) = &state.reorder_modal {
        return Some(reorder_dialog(state, m, game_running, p, kit, hooks));
    }
    if let Some(m) = &state.link_gb_modal {
        return Some(link_gb_dialog(state, m, p, kit, hooks));
    }
    if let Some(m) = &state.delete_confirm_modal {
        return Some(delete_confirm_dialog(m, game_running, p, kit, hooks));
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

fn link_gb_dialog<S: 'static>(
    state: &InstalledState,
    modal: &LinkGameBananaModal,
    p: &Palette,
    kit: &Kit,
    hooks: Hooks<S>,
) -> El {
    let write = hooks.write;
    let mut card = col()
        .w_full()
        .gap(12.0)
        .child(
            text(i18n::installed_link_gb_title())
                .font(KICKER)
                .color(p.text_subtle),
        )
        .child(
            col()
                .w_full()
                .gap(3.0)
                .child(
                    text(modal.mod_name.clone())
                        .font(ui_kit::CARD_TITLE)
                        .color(p.text),
                )
                .child(
                    text(modal.vpk_summary.clone())
                        .font(MICRO_MONO)
                        .color(p.text_subtle)
                        .w_full()
                        .truncate(),
                ),
        )
        .child(
            text(i18n::installed_link_gb_hint())
                .font(type_::LABEL)
                .color(p.text_muted)
                .w_full()
                .wrap(),
        )
        .child(
            ui_kit::InputSpec::new(
                "link-gb-url",
                &state.link_gb_input,
                i18n::installed_link_gb_placeholder(),
                move |s: &mut S| &mut write(s).link_gb_input,
            )
            .leading(&icons::LINK)
            .clear_button(true)
            .on_clear(move |s: &mut S, _| write(s).link_gb_input.text.clear())
            .on_submit(move |s: &mut S, _| submit_link_gamebanana(s, hooks))
            .build(p, kit),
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

    let mut submit_btn = Button::new(if modal.busy {
        i18n::installed_link_gb_linking()
    } else {
        i18n::installed_link_gb_submit()
    })
    .variant(ButtonVariant::Submit)
    .control_size(ControlSize::Regular)
    .on_press(move |s: &mut S| submit_link_gamebanana(s, hooks));
    if modal.busy {
        submit_btn = submit_btn.state(KitState::Disabled);
    }

    card = card.child(ui_kit::modal_footer(vec![
        Button::new(i18n::cancel())
            .variant(ButtonVariant::Ghost)
            .control_size(ControlSize::Regular)
            .on_press(move |s: &mut S| write(s).link_gb_modal = None)
            .build(kit),
        submit_btn.build(kit),
    ]));

    ui_kit::modal_backdrop(
        "link-gb-dlg",
        500.0,
        p,
        card,
        Some(Box::new(move |s: &mut S| {
            let st = write(s);
            if st.link_gb_modal.as_ref().is_none_or(|m| !m.busy) {
                st.link_gb_modal = None;
            }
        })),
    )
}

fn delete_confirm_dialog<S: 'static>(
    modal: &DeleteConfirmModal,
    game_running: bool,
    p: &Palette,
    kit: &Kit,
    hooks: Hooks<S>,
) -> El {
    let write = hooks.write;
    let mut names = col().w_full().gap(4.0);
    for (_, name) in modal.targets.iter().take(8) {
        names = names.child(
            text(format!("\u{2022} {name}"))
                .font(type_::LABEL)
                .color(p.text)
                .w_full()
                .truncate(),
        );
    }
    if modal.targets.len() > 8 {
        names = names.child(
            text(format!("+{}", modal.targets.len() - 8))
                .font(MICRO_MONO)
                .color(p.text_subtle),
        );
    }

    let mut del_btn = Button::new(i18n::delete_label())
        .variant(ButtonVariant::Danger)
        .control_size(ControlSize::Regular)
        .on_press(move |s: &mut S| run_delete_confirmed(s, hooks));
    if modal.busy || game_running {
        del_btn = del_btn.state(KitState::Disabled);
    }

    let card = col()
        .w_full()
        .gap(12.0)
        .child(
            text(i18n::installed_bulk_confirm_title())
                .font(KICKER)
                .color(p.danger),
        )
        .child(
            text(i18n::installed_bulk_confirm_body(modal.targets.len()))
                .font(type_::BODY)
                .color(p.text_muted)
                .w_full()
                .wrap(),
        )
        .child(
            el().w_full()
                .padding(10.0)
                .radius(radius::SM)
                .fill(p.sunken)
                .border(1.0, p.border)
                .child(names),
        )
        .child(ui_kit::modal_footer(vec![
            Button::new(i18n::keep_label())
                .variant(ButtonVariant::Outline)
                .control_size(ControlSize::Regular)
                .on_press(move |s: &mut S| write(s).delete_confirm_modal = None)
                .build(kit),
            del_btn.build(kit),
        ]));

    ui_kit::modal_backdrop(
        "delete-confirm-dlg",
        460.0,
        p,
        card,
        Some(Box::new(move |s: &mut S| {
            let st = write(s);
            if st.delete_confirm_modal.as_ref().is_none_or(|m| !m.busy) {
                st.delete_confirm_modal = None;
            }
        })),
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
                b = b.state(KitState::Disabled);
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
    let locked = modal.position_locked;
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
        )
        .child(
            el().key("edit-lock-pos").w_full().child(
                Switch::new(locked)
                    .label(i18n::installed_edit_lock_position())
                    .on_toggle(move |s: &mut S| {
                        if let Some(m) = &mut write(s).edit_modal {
                            m.position_locked = !m.position_locked;
                        }
                    })
                    .build(kit),
            ),
        );

    if let Some(err) = &modal.error {
        card = card.child(text(err.clone()).font(type_::LABEL).color(p.danger));
    }

    let mut footer_actions = Vec::new();
    if modal.can_link_gb() {
        let link_id = modal.mod_id.clone();
        footer_actions.push(
            Button::new(i18n::installed_link_gb_action())
                .icon(&icons::LINK)
                .variant(ButtonVariant::Outline)
                .control_size(ControlSize::Regular)
                .on_press(move |s: &mut S| write(s).open_link_gb_modal_by_id(&link_id))
                .build(kit),
        );
    }
    footer_actions.push(
        Button::new(i18n::cancel())
            .variant(ButtonVariant::Ghost)
            .control_size(ControlSize::Regular)
            .on_press(move |s: &mut S| write(s).edit_modal = None)
            .build(kit),
    );
    footer_actions.push(
        Button::new(if modal.adopt {
            i18n::installed_adopt()
        } else {
            i18n::save_label()
        })
        .variant(ButtonVariant::Submit)
        .control_size(ControlSize::Regular)
        .on_press(move |s: &mut S| run_edit_save(s, hooks))
        .build(kit),
    );
    card = card.child(ui_kit::modal_footer(footer_actions));

    ui_kit::modal_backdrop(
        "edit-mod-dlg",
        480.0,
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
        move_btn = move_btn.state(KitState::Disabled);
    }
    if game_running {
        disable_btn = disable_btn.state(KitState::Disabled);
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
