//! Mod Repair views: interactive KPI strip, live stage progress, selective Compatibility tab,
//! Conflicts & Review tab, Folder Health & inspectable Backups tab, and confirmation modals.

use rune::tok::{radius, type_};
use rune::{Cursor, El, ScrollSpec, col, el, row, spacer, text};
use rune_kit::{
    Button, ButtonVariant, ControlSize, IconButton, IconButtonVariant, Kit, Progress, ScrollBar,
    SegmentedControl, State as KitState, Switch,
};
use shiv_repair::{OverlayState, RepairStatus};

use super::compat_cards::mod_card;
use super::conflicts::conflicts_tab_view;
use super::health_view::health_and_backups_tab;
use super::worker::{
    confirm_modal_action, copy_diagnostics, load_combined_review, run_apply_safe,
    run_apply_selected, run_bulk_disable, run_bulk_original_files, scan_if_needed,
};
use super::{ConfirmAction, Hooks, RepairState, RepairTab, StatusFilter};
use crate::i18n;
use crate::icons;
use crate::theme::Palette;
use crate::ui_kit::{self, KICKER, Tone};

fn header_actions<S: 'static>(
    state: &RepairState,
    game_running: bool,
    kit: &Kit,
    hooks: Hooks<S>,
) -> El {
    let write = hooks.write;
    let busy = state.phase.is_scanning_or_busy() || game_running;
    let safe_fixable = state.safe_fixable_count();
    let has_fixed = state
        .mods
        .iter()
        .any(|m| m.enabled && m.status == RepairStatus::Fixed);

    let mut row_el = row().gap(8.0).center_y();
    let copy_btn = IconButton::new(&icons::COPY)
        .variant(IconButtonVariant::GhostMuted)
        .control_size(ControlSize::Regular)
        .label(i18n::repair_copy_diagnostics())
        .help(i18n::repair_copy_diagnostics())
        .on_press(move |s: &mut S| copy_diagnostics(s, None, hooks))
        .build(kit)
        .key("repair-copy-diag");
    row_el = row_el.child(copy_btn);

    let mut scan_btn = Button::new(if state.phase.is_scanning() {
        i18n::repair_scanning()
    } else {
        i18n::repair_rescan()
    })
    .variant(ButtonVariant::Outline)
    .control_size(ControlSize::Regular)
    .icon(&icons::REFRESH)
    .on_press(move |s: &mut S| scan_if_needed(s, true, hooks));
    if busy {
        scan_btn = scan_btn.state(KitState::Disabled);
    }
    row_el = row_el.child(el().key("repair-rescan").child(scan_btn.build(kit)));

    if state.can_undo {
        let mut undo_btn = Button::new(i18n::repair_undo_last())
            .variant(ButtonVariant::Ghost)
            .control_size(ControlSize::Regular)
            .on_press(move |s: &mut S| write(s).confirm = Some(ConfirmAction::Undo));
        if busy {
            undo_btn = undo_btn.state(KitState::Disabled);
        }
        row_el = row_el.child(el().key("repair-undo").child(undo_btn.build(kit)));
    }

    if state.has_package {
        let mut rm_btn = Button::new(i18n::repair_remove_package())
            .variant(ButtonVariant::Outline)
            .control_size(ControlSize::Regular)
            .on_press(move |s: &mut S| write(s).confirm = Some(ConfirmAction::Remove));
        if busy {
            rm_btn = rm_btn.state(KitState::Disabled);
        }
        row_el = row_el.child(el().key("repair-remove").child(rm_btn.build(kit)));
    }

    if safe_fixable > 0 || (state.overlay_state == OverlayState::Stale && has_fixed) {
        let label: String = if safe_fixable > 0 {
            i18n::repair_n_mods(safe_fixable)
        } else {
            i18n::repair_reapply().to_owned()
        };
        let mut apply_btn = Button::new(label)
            .variant(ButtonVariant::Submit)
            .control_size(ControlSize::Regular)
            .on_press(move |s: &mut S| run_apply_safe(s, hooks));
        if busy {
            apply_btn = apply_btn.state(KitState::Disabled);
        }
        row_el = row_el.child(el().key("repair-apply-all").child(apply_btn.build(kit)));
    }
    row_el
}

fn kpi_stat<S: 'static>(
    key: &'static str,
    label: &str,
    value: String,
    tone: rune::Color,
    active: bool,
    p: &Palette,
    on_press: impl Fn(&mut S) + 'static,
) -> El {
    col()
        .key(key)
        .grow(1.0)
        .min_w(110.0)
        .padding(10.0)
        .gap(2.0)
        .cursor(Cursor::Pointer)
        .radius(radius::SM)
        .fill(if active { p.accent_soft } else { p.surface })
        .border(1.0, if active { p.accent } else { p.border })
        .hover_fill(if active {
            p.accent_soft
        } else {
            p.surface_raised
        })
        .child(text(label.to_owned()).font(KICKER).color(p.text_subtle))
        .child(text(value).font(ui_kit::CARD_TITLE).color(tone))
        .on_press(on_press)
}

fn summary_strip<S: 'static>(
    state: &RepairState,
    auto_fix: bool,
    p: &Palette,
    kit: &Kit,
    hooks: Hooks<S>,
) -> El {
    let write = hooks.write;
    let set_auto_fix = hooks.set_auto_fix;
    let (ov_text, ov_color) = match state.overlay_state {
        OverlayState::Current => (i18n::repair_overlay_active(), p.ok),
        OverlayState::Stale => (i18n::repair_overlay_stale(), p.warn),
        OverlayState::Absent => (i18n::repair_overlay_absent(), p.text_muted),
    };
    let folder_issues = state.folder_issue_count();
    let folder_color = if folder_issues > 0 { p.danger } else { p.ok };

    row()
        .w_full()
        .gap(10.0)
        .center_y()
        .child(kpi_stat(
            "kpi-overlay",
            i18n::repair_kpi_overlay(),
            ov_text.to_owned(),
            ov_color,
            state.tab == RepairTab::Compatibility && state.filter == StatusFilter::All,
            p,
            move |s: &mut S| {
                let r = write(s);
                r.tab = RepairTab::Compatibility;
                r.filter = StatusFilter::All;
            },
        ))
        .child(kpi_stat(
            "kpi-fixable",
            i18n::repair_kpi_fixable(),
            state.fixable_count().to_string(),
            if state.fixable_count() > 0 {
                p.accent
            } else {
                p.text
            },
            state.tab == RepairTab::Compatibility && state.filter == StatusFilter::Fixable,
            p,
            move |s: &mut S| {
                let r = write(s);
                r.tab = RepairTab::Compatibility;
                r.filter = StatusFilter::Fixable;
            },
        ))
        .child(kpi_stat(
            "kpi-repaired",
            i18n::repair_kpi_repaired(),
            state.repaired_count().to_string(),
            p.ok,
            state.tab == RepairTab::Compatibility && state.filter == StatusFilter::Repaired,
            p,
            move |s: &mut S| {
                let r = write(s);
                r.tab = RepairTab::Compatibility;
                r.filter = StatusFilter::Repaired;
            },
        ))
        .child(kpi_stat(
            "kpi-folder",
            i18n::repair_kpi_folder(),
            folder_issues.to_string(),
            folder_color,
            state.tab == RepairTab::HealthAndBackups,
            p,
            move |s: &mut S| {
                write(s).tab = RepairTab::HealthAndBackups;
            },
        ))
        .child(
            col()
                .padding(10.0)
                .gap(4.0)
                .radius(radius::SM)
                .fill(p.surface)
                .border(1.0, p.border)
                .child(
                    el().key("repair-autofix-switch").child(
                        Switch::new(auto_fix)
                            .label(i18n::repair_auto_fix_toggle())
                            .on_toggle(move |s: &mut S| set_auto_fix(s, !auto_fix))
                            .build(kit),
                    ),
                ),
        )
}

fn filter_pill<S: 'static>(
    key: &'static str,
    label: String,
    active: bool,
    target: StatusFilter,
    p: &Palette,
    hooks: Hooks<S>,
) -> El {
    let write = hooks.write;
    el().key(key)
        .h(28.0)
        .px(10.0)
        .center()
        .cursor(Cursor::Pointer)
        .radius(radius::SM)
        .fill(if active { p.accent_soft } else { p.pill })
        .border(1.0, if active { p.accent } else { p.border })
        .hover_fill(p.pill_hover)
        .child(
            text(label)
                .font(type_::LABEL)
                .color(if active { p.accent } else { p.text_muted }),
        )
        .on_press(move |s: &mut S| write(s).filter = target)
}

fn compat_bulk_bar<S: 'static>(
    state: &RepairState,
    locked: bool,
    p: &Palette,
    kit: &Kit,
    hooks: Hooks<S>,
) -> El {
    let write = hooks.write;
    let rep_cnt = state.selected_repairable_ids().len();
    let dis_ids = state.selected_disableable_ids();
    let dis_cnt = dis_ids.len();
    let opt_cnt = state.selected_opt_out_ids().len();

    let mut rep_btn = Button::new(i18n::repair_bulk_repair_selected(rep_cnt))
        .variant(ButtonVariant::Submit)
        .control_size(ControlSize::Small)
        .on_press(move |s: &mut S| run_apply_selected(s, hooks));
    if locked || rep_cnt == 0 {
        rep_btn = rep_btn.state(KitState::Disabled);
    }

    let mut opt_btn = Button::new(i18n::repair_bulk_original_selected())
        .variant(ButtonVariant::Outline)
        .control_size(ControlSize::Small)
        .on_press(move |s: &mut S| run_bulk_original_files(s, hooks));
    if locked || opt_cnt == 0 {
        opt_btn = opt_btn.state(KitState::Disabled);
    }

    let mut dis_btn = Button::new(i18n::repair_bulk_disable_selected())
        .variant(ButtonVariant::Outline)
        .control_size(ControlSize::Small)
        .on_press(move |s: &mut S| run_bulk_disable(s, dis_ids.clone(), hooks));
    if locked || dis_cnt == 0 {
        dis_btn = dis_btn.state(KitState::Disabled);
    }

    row()
        .key("repair-bulk-bar")
        .w_full()
        .px(12.0)
        .py(8.0)
        .gap(8.0)
        .center_y()
        .radius(radius::MD)
        .continuous_corners()
        .fill(p.accent_soft)
        .border(1.0, p.accent.alpha(0.5))
        .child(ui_kit::pill(
            &i18n::repair_bulk_selected(state.selected_mods.len()),
            p.accent,
            p.accent,
            p.accent_fg,
        ))
        .child(
            Button::new(i18n::repair_bulk_select_all())
                .variant(ButtonVariant::Ghost)
                .control_size(ControlSize::Small)
                .on_press(move |s: &mut S| write(s).select_all_visible())
                .build(kit),
        )
        .child(
            Button::new(i18n::repair_bulk_clear())
                .variant(ButtonVariant::Ghost)
                .control_size(ControlSize::Small)
                .on_press(move |s: &mut S| write(s).clear_selection())
                .build(kit),
        )
        .child(spacer())
        .child(rep_btn.build(kit))
        .child(opt_btn.build(kit))
        .child(dis_btn.build(kit))
}

fn compat_filter_bar<S: 'static>(
    state: &RepairState,
    locked: bool,
    p: &Palette,
    kit: &Kit,
    hooks: Hooks<S>,
) -> El {
    let write = hooks.write;
    let search_in = ui_kit::InputSpec::new(
        "repair-search-input",
        &state.search,
        i18n::repair_search_placeholder(),
        move |s: &mut S| &mut write(s).search,
    )
    .leading(&icons::SEARCH)
    .clear_button(true)
    .height(32.0)
    .on_clear(move |s: &mut S, _| write(s).search.text.clear())
    .build(p, kit);

    let broken_ids = state.broken_enabled_ids();
    let mut filters = row()
        .w_full()
        .gap(6.0)
        .center_y()
        .child(filter_pill(
            "filter-all",
            i18n::repair_filter_all(state.mods.len()),
            state.filter == StatusFilter::All,
            StatusFilter::All,
            p,
            hooks,
        ))
        .child(filter_pill(
            "filter-attn",
            i18n::repair_filter_attention(state.attention_count()),
            state.filter == StatusFilter::Attention,
            StatusFilter::Attention,
            p,
            hooks,
        ))
        .child(filter_pill(
            "filter-fixable",
            i18n::repair_filter_fixable(state.fixable_count()),
            state.filter == StatusFilter::Fixable,
            StatusFilter::Fixable,
            p,
            hooks,
        ))
        .child(filter_pill(
            "filter-repaired",
            i18n::repair_filter_repaired(state.repaired_count()),
            state.filter == StatusFilter::Repaired,
            StatusFilter::Repaired,
            p,
            hooks,
        ))
        .child(filter_pill(
            "filter-update",
            i18n::repair_filter_needs_update(state.needs_update_count()),
            state.filter == StatusFilter::NeedsUpdate,
            StatusFilter::NeedsUpdate,
            p,
            hooks,
        ))
        .child(filter_pill(
            "filter-works",
            i18n::repair_filter_works(state.works_count()),
            state.filter == StatusFilter::Works,
            StatusFilter::Works,
            p,
            hooks,
        ))
        .child(spacer());

    if !broken_ids.is_empty() {
        let count = broken_ids.len();
        let mut dis_broken = Button::new(i18n::repair_bulk_disable_broken(count))
            .variant(ButtonVariant::Outline)
            .control_size(ControlSize::Small)
            .on_press(move |s: &mut S| run_bulk_disable(s, broken_ids.clone(), hooks));
        if locked {
            dis_broken = dis_broken.state(KitState::Disabled);
        }
        filters = filters.child(
            el().key("repair-disable-broken")
                .child(dis_broken.build(kit)),
        );
    }

    filters.child(el().w(220.0).child(search_in))
}

fn compat_tab_view<S: 'static>(
    state: &RepairState,
    locked: bool,
    p: &Palette,
    kit: &Kit,
    hooks: Hooks<S>,
) -> El {
    let items = state.filtered_sorted_mods();
    let mut body = col().w_full().pr(14.0).gap(8.0);
    if items.is_empty() && !state.phase.is_scanning() {
        body = body.child(
            el().w_full().py(32.0).center().child(
                text(i18n::repair_no_mods())
                    .font(type_::BODY)
                    .color(p.text_muted),
            ),
        );
    } else {
        for m in items {
            body = body.child(mod_card(state, m, locked, p, kit, hooks));
        }
    }

    let mut out = col()
        .w_full()
        .grow(1.0)
        .shrink()
        .min_h(0.0)
        .gap(10.0)
        .child(compat_filter_bar(state, locked, p, kit, hooks));
    if !state.selected_mods.is_empty() {
        out = out.child(compat_bulk_bar(state, locked, p, kit, hooks));
    }
    out.child(
        col()
            .key("repair-compat-scroll")
            .w_full()
            .grow(1.0)
            .shrink()
            .min_h(0.0)
            .scroll(ScrollSpec {
                stick_bottom: false,
            })
            .child(body)
            .scroll_bar_styled(ui_kit::scrollbar_style(p, kit)),
    )
}

fn status_banners<S: 'static>(
    mut page: El,
    state: &RepairState,
    game_running: bool,
    p: &Palette,
    kit: &Kit,
    hooks: Hooks<S>,
) -> El {
    let write = hooks.write;
    if let Some(prog) = &state.progress {
        page = page.child(
            col()
                .w_full()
                .padding(10.0)
                .gap(6.0)
                .radius(radius::SM)
                .fill(p.surface)
                .border(1.0, p.border)
                .child(text(prog.label.clone()).font(type_::LABEL).color(p.accent))
                .child(el().w_full().child(Progress::new(prog.fraction).build(kit))),
        );
    }

    if game_running {
        page = page.child(ui_kit::banner::<S>(
            "repair-running",
            Tone::Warn,
            i18n::repair_game_running_locked(),
            None,
            None,
            None,
            p,
            kit,
        ));
    }

    if state.overlay_state == OverlayState::Stale {
        page = page.child(ui_kit::banner::<S>(
            "repair-stale",
            Tone::Warn,
            i18n::repair_stale_title(),
            Some(i18n::repair_stale_body().into()),
            None,
            None,
            p,
            kit,
        ));
    }

    if let Some((tone, msg, details)) = &state.result_banner {
        let joined = (!details.is_empty()).then(|| details.join("\n"));
        page = page.child(ui_kit::banner(
            "repair-result",
            *tone,
            msg.clone(),
            joined,
            None,
            Some(Box::new(move |s: &mut S| write(s).result_banner = None)),
            p,
            kit,
        ));
    }
    page
}

/// Renders the Mod Repair page.
pub(crate) fn view<S: 'static>(
    state: &RepairState,
    auto_fix: bool,
    game_running: bool,
    p: &Palette,
    kit: &Kit,
    hooks: Hooks<S>,
) -> El {
    let write = hooks.write;
    let locked = state.phase.is_scanning_or_busy() || game_running;

    let sub = state.game_build.map_or_else(
        || i18n::repair_subtitle().to_owned(),
        i18n::repair_subtitle_with_build,
    );
    let mut page = col()
        .key("repair-root")
        .w_full()
        .h_full()
        .padding(22.0)
        .gap(12.0)
        .child(ui_kit::page_header(
            i18n::nav_repair(),
            Some(&sub),
            p,
            header_actions(state, game_running, kit, hooks),
        ));

    page = status_banners(page, state, game_running, p, kit, hooks);
    page = page.child(summary_strip(state, auto_fix, p, kit, hooks));

    let review_badge = state.review_badge_count();
    let health_badge = state.folder_issue_count();
    let tabs = [
        i18n::repair_tab_compat(state.mods.len()),
        i18n::repair_tab_conflicts(review_badge),
        i18n::repair_tab_health(health_badge),
    ];
    let active_tab = match state.tab {
        RepairTab::Compatibility => 0,
        RepairTab::Conflicts => 1,
        RepairTab::HealthAndBackups => 2,
    };
    let tab_bar = row().w_full().child(
        el().key("repair-tabs").child(
            SegmentedControl::new(&tabs, Some(active_tab))
                .fit()
                .on_pick(move |s: &mut S, i, _tx| {
                    let next = match i {
                        0 => RepairTab::Compatibility,
                        1 => RepairTab::Conflicts,
                        _ => RepairTab::HealthAndBackups,
                    };
                    let should_analyze = {
                        let r = write(s);
                        r.tab = next;
                        next == RepairTab::Conflicts
                            && r.review.is_none()
                            && !r.phase.is_analyzing_review()
                            && !r.mods.is_empty()
                    };
                    if should_analyze {
                        load_combined_review(s, hooks);
                    }
                })
                .build(kit),
        ),
    );
    page = page.child(tab_bar);

    let body = match state.tab {
        RepairTab::Compatibility => compat_tab_view(state, locked, p, kit, hooks),
        RepairTab::Conflicts => conflicts_tab_view(state, locked, p, kit, hooks),
        RepairTab::HealthAndBackups => health_and_backups_tab(state, locked, p, kit, hooks),
    };
    page.child(body)
}

/// Confirmation modal for destructive / risky Repair & Folder Health operations.
pub(crate) fn dialog_view<S: 'static>(
    state: &RepairState,
    p: &Palette,
    kit: &Kit,
    hooks: Hooks<S>,
) -> Option<El> {
    let action = state.confirm.as_ref()?;
    let write = hooks.write;
    let (title, body, btn_label) = match action {
        ConfirmAction::Undo => (
            i18n::repair_confirm_undo_title().to_owned(),
            i18n::repair_confirm_undo_body().to_owned(),
            i18n::repair_undo_last().to_owned(),
        ),
        ConfirmAction::Remove => (
            i18n::repair_confirm_remove_title().to_owned(),
            i18n::repair_confirm_remove_body().to_owned(),
            i18n::repair_confirm_remove_btn().to_owned(),
        ),
        ConfirmAction::RepairCrashRisk(_) => (
            i18n::repair_confirm_crash_title().to_owned(),
            i18n::repair_confirm_crash_body().to_owned(),
            i18n::repair_single_mod().to_owned(),
        ),
        ConfirmAction::RestoreBackup(name) => (
            i18n::repair_confirm_restore_backup_title().to_owned(),
            i18n::repair_confirm_restore_backup_body(name),
            i18n::repair_restore_btn().to_owned(),
        ),
        ConfirmAction::DeleteBackup(name) => (
            i18n::repair_confirm_delete_backup_title().to_owned(),
            i18n::repair_confirm_delete_backup_body(name),
            i18n::delete_label().to_owned(),
        ),
        ConfirmAction::QuarantineBroken => (
            i18n::repair_confirm_quarantine_title().to_owned(),
            i18n::repair_confirm_quarantine_body().to_owned(),
            i18n::repair_health_quarantine_confirm_btn().to_owned(),
        ),
    };

    let card = col()
        .w_full()
        .gap(10.0)
        .child(
            text(i18n::repair_confirm_kicker())
                .font(KICKER)
                .color(p.text_subtle),
        )
        .child(text(title).font(ui_kit::CARD_TITLE).color(p.text))
        .child(
            text(body)
                .font(type_::BODY)
                .color(p.text_muted)
                .w_full()
                .wrap(),
        )
        .child(ui_kit::modal_footer(vec![
            Button::new(i18n::cancel())
                .variant(ButtonVariant::Ghost)
                .control_size(ControlSize::Regular)
                .on_press(move |s: &mut S| write(s).confirm = None)
                .build(kit),
            el().key("repair-dlg-confirm").child(
                Button::new(btn_label)
                    .variant(ButtonVariant::Submit)
                    .control_size(ControlSize::Regular)
                    .on_press(move |s: &mut S| confirm_modal_action(s, hooks))
                    .build(kit),
            ),
        ]));

    Some(ui_kit::modal_backdrop(
        "repair-confirm-modal",
        ui_kit::DialogSize::Normal,
        p,
        card,
        Some(Box::new(move |s: &mut S| write(s).confirm = None)),
    ))
}
