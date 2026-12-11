//! Mod Repair views: interactive KPI strip, live stage progress, selective Compatibility tab,
//! Conflicts & Review tab, Folder Health & inspectable Backups tab, and confirmation modals.

use rune::tok::{radius, type_};
use rune::{Cursor, El, ScrollSpec, col, el, row, spacer, text};
use rune_kit::{
    Button, ButtonVariant, ControlSize, IconButton, IconButtonVariant, Kit, Progress, ScrollBar,
    SegmentedControl, State as KitState, Switch,
};
use shiv_app::format::fmt_bytes;
use shiv_core::health::FindingKind;
use shiv_repair::{ModHealth, OverlayState, RepairStatus};

use super::conflicts::conflicts_tab_view;
use super::worker::{
    clean_partials, confirm_modal_action, copy_diagnostics, delete_quarantined, disable_mod,
    fix_all_safe_health, fix_gameinfo_mount, load_combined_review, open_backups_folder,
    restore_quarantined, run_apply_safe, run_apply_selected, run_apply_single, run_bulk_disable,
    run_bulk_original_files, scan_if_needed, toggle_original_files,
};
use super::{ConfirmAction, Hooks, RepairState, RepairTab, StatusFilter};
use crate::i18n;
use crate::icons;
use crate::mod_cards::selection_checkbox;
use crate::theme::Palette;
use crate::ui_kit::{self, KICKER, MICRO_MONO, Tone};

const COLLAPSED_CHANGES_LIMIT: usize = 4;

fn header_actions<S: 'static>(
    state: &RepairState,
    game_running: bool,
    kit: &Kit,
    hooks: Hooks<S>,
) -> El {
    let write = hooks.write;
    let busy = state.scanning || state.busy || game_running;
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

    let mut scan_btn = Button::new(if state.scanning {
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

fn symptom_chips(
    label: &str,
    items: &[shiv_repair::ModHealthSymptom],
    fill: rune::Color,
    border: rune::Color,
    fg: rune::Color,
    p: &Palette,
) -> El {
    let mut r = row()
        .w_full()
        .gap(6.0)
        .center_y()
        .child(text(label.to_owned()).font(KICKER).color(p.text_subtle));
    for s in items {
        r = r.child(ui_kit::pill(
            i18n::repair_symptom_label(*s),
            fill,
            border,
            fg,
        ));
    }
    r
}

fn mod_card_actions<S: 'static>(m: &ModHealth, locked: bool, kit: &Kit, hooks: Hooks<S>) -> El {
    let write = hooks.write;
    let id = m.mod_id.clone();
    let mut actions = row().gap(6.0).center_y();

    if m.enabled && m.is_repairable() {
        let rep_id = id.clone();
        let crash = m.has_crash_risk();
        let mut rep_btn = Button::new(i18n::repair_single_mod())
            .variant(ButtonVariant::Submit)
            .control_size(ControlSize::Small)
            .on_press(move |s: &mut S| {
                if crash {
                    write(s).confirm = Some(ConfirmAction::RepairCrashRisk(rep_id.clone()));
                } else {
                    run_apply_single(s, rep_id.clone(), hooks);
                }
            });
        if locked {
            rep_btn = rep_btn.state(KitState::Disabled);
        }
        actions = actions.child(
            el().key(format!("repair-one-{id}"))
                .child(rep_btn.build(kit)),
        );
    }

    if m.enabled && (m.is_repairable() || m.status == RepairStatus::Fixed) {
        let opt_id = id.clone();
        let was_fixed = m.status == RepairStatus::Fixed;
        let mut opt_btn = Button::new(i18n::repair_use_original_files())
            .variant(ButtonVariant::Ghost)
            .control_size(ControlSize::Small)
            .on_press(move |s: &mut S| {
                toggle_original_files(s, opt_id.clone(), true, was_fixed, hooks);
            });
        if locked {
            opt_btn = opt_btn.state(KitState::Disabled);
        }
        actions = actions.child(
            el().key(format!("repair-opt-{id}"))
                .child(opt_btn.build(kit)),
        );
    } else if m.enabled && m.status == RepairStatus::OriginalFiles {
        let opt_id = id.clone();
        let mut re_btn = Button::new(i18n::repair_reenable_repair())
            .variant(ButtonVariant::Outline)
            .control_size(ControlSize::Small)
            .on_press(move |s: &mut S| {
                toggle_original_files(s, opt_id.clone(), false, false, hooks);
            });
        if locked {
            re_btn = re_btn.state(KitState::Disabled);
        }
        actions = actions.child(el().key(format!("repair-re-{id}")).child(re_btn.build(kit)));
    }

    if m.enabled && (m.status == RepairStatus::NeedsUpdate || m.has_crash_risk()) {
        let dis_id = id.clone();
        let mut dis_btn = Button::new(i18n::repair_disable_mod())
            .variant(ButtonVariant::Outline)
            .control_size(ControlSize::Small)
            .on_press(move |s: &mut S| disable_mod(s, dis_id.clone(), hooks));
        if locked {
            dis_btn = dis_btn.state(KitState::Disabled);
        }
        actions = actions.child(
            el().key(format!("repair-dis-{id}"))
                .child(dis_btn.build(kit)),
        );
    }

    let copy_id = id.clone();
    actions.child(
        IconButton::new(&icons::COPY)
            .variant(IconButtonVariant::GhostMuted)
            .control_size(ControlSize::Small)
            .label(i18n::repair_copy_mod_diag())
            .help(i18n::repair_copy_mod_diag())
            .on_press(move |s: &mut S| copy_diagnostics(s, Some(&copy_id), hooks))
            .build(kit)
            .key(format!("repair-copy-{id}")),
    )
}

fn append_mod_details<S: 'static>(
    mut card: El,
    state: &RepairState,
    m: &ModHealth,
    p: &Palette,
    kit: &Kit,
    hooks: Hooks<S>,
) -> El {
    let write = hooks.write;
    let fix_sym = m.fix_symptoms();
    if !fix_sym.is_empty() {
        let (kicker, fill, border, fg) = if m.status == RepairStatus::Fixed {
            (
                i18n::repair_fixed_kicker(),
                p.ok_soft,
                p.ok.alpha(0.4),
                p.ok,
            )
        } else {
            (
                i18n::repair_fixes_kicker(),
                p.accent_soft,
                p.accent.alpha(0.4),
                p.accent,
            )
        };
        card = card.child(symptom_chips(kicker, fix_sym, fill, border, fg, p));
    }
    let rem_sym = m.remaining_symptoms();
    if !rem_sym.is_empty() {
        card = card.child(symptom_chips(
            i18n::repair_remaining_kicker(),
            rem_sym,
            p.danger_soft,
            p.danger.alpha(0.45),
            p.danger,
            p,
        ));
    }
    if let Some(err) = &m.error {
        card = card.child(
            text(err.clone())
                .font(type_::LABEL)
                .color(p.danger)
                .w_full()
                .wrap(),
        );
    }

    let id = &m.mod_id;
    let expanded = state.expanded_mods.contains(id);
    let shown = if expanded {
        m.changes.len()
    } else {
        COLLAPSED_CHANGES_LIMIT
    };
    for line in m.changes.iter().take(shown) {
        card = card.child(
            text(line.clone())
                .font(MICRO_MONO)
                .color(p.text_muted)
                .w_full()
                .wrap(),
        );
    }
    if m.changes.len() > COLLAPSED_CHANGES_LIMIT {
        let toggle_id = id.clone();
        let label = if expanded {
            i18n::repair_show_fewer().to_owned()
        } else {
            i18n::repair_show_all_changes(m.changes.len())
        };
        card = card.child(
            row().child(
                el().key(format!("repair-expand-{id}")).child(
                    Button::new(label)
                        .variant(ButtonVariant::Ghost)
                        .control_size(ControlSize::Small)
                        .on_press(move |s: &mut S| write(s).toggle_expanded_mod(&toggle_id))
                        .build(kit),
                ),
            ),
        );
    }
    for rem in &m.remaining {
        card = card.child(
            text(rem.clone())
                .font(type_::LABEL)
                .color(p.warn)
                .w_full()
                .wrap(),
        );
    }
    if !m.enabled && m.is_repairable() {
        card = card.child(
            text(i18n::repair_disabled_hint())
                .font(type_::LABEL)
                .color(p.text_subtle),
        );
    }
    card
}

fn healthy_mod_row<S: 'static>(
    state: &RepairState,
    m: &ModHealth,
    p: &Palette,
    kit: &Kit,
    hooks: Hooks<S>,
) -> El {
    let write = hooks.write;
    let id = m.mod_id.clone();
    let expanded = state.expanded_mods.contains(&id);
    let selected = state.selected_mods.contains(&id);
    let sel_id = id.clone();
    let exp_id = id.clone();
    let copy_id = id.clone();

    let mut card = col()
        .key(format!("repair-mod-{id}"))
        .w_full()
        .px(12.0)
        .py(8.0)
        .gap(6.0)
        .radius(radius::SM)
        .fill(if selected { p.accent_soft } else { p.surface })
        .border(1.0, if selected { p.accent } else { p.border })
        .child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .child(selection_checkbox(
                    format!("rep-sel-{id}"),
                    selected,
                    m.name.clone(),
                    false,
                    p,
                    move |s: &mut S| write(s).toggle_select_mod(&sel_id),
                ))
                .child(
                    text(m.name.clone())
                        .font(type_::LABEL)
                        .color(if m.enabled { p.text } else { p.text_muted })
                        .grow(1.0)
                        .min_w(0.0)
                        .truncate(),
                )
                .child(ui_kit::pill(
                    i18n::repair_status_label(m.status),
                    p.pill,
                    p.border,
                    p.text_muted,
                ))
                .child(
                    text(m.files.join(", "))
                        .font(MICRO_MONO)
                        .color(p.text_subtle),
                )
                .child(
                    Button::new(if expanded {
                        i18n::repair_row_hide_details()
                    } else {
                        i18n::repair_row_expand_details()
                    })
                    .variant(ButtonVariant::Ghost)
                    .control_size(ControlSize::Small)
                    .on_press(move |s: &mut S| write(s).toggle_expanded_mod(&exp_id))
                    .build(kit),
                ),
        );

    if expanded {
        card = card.child(
            row()
                .w_full()
                .pl(36.0)
                .gap(8.0)
                .center_y()
                .child(
                    text(i18n::repair_row_healthy_hint())
                        .font(type_::LABEL)
                        .color(p.text_muted)
                        .grow(1.0)
                        .min_w(0.0),
                )
                .child(
                    Button::new(i18n::repair_copy_mod_diag())
                        .icon(&icons::COPY)
                        .variant(ButtonVariant::Ghost)
                        .control_size(ControlSize::Small)
                        .on_press(move |s: &mut S| copy_diagnostics(s, Some(&copy_id), hooks))
                        .build(kit),
                ),
        );
    }
    card
}

fn mod_card<S: 'static>(
    state: &RepairState,
    m: &ModHealth,
    locked: bool,
    p: &Palette,
    kit: &Kit,
    hooks: Hooks<S>,
) -> El {
    if m.status == RepairStatus::Works && m.error.is_none() && m.remaining.is_empty() {
        return healthy_mod_row(state, m, p, kit, hooks);
    }
    let write = hooks.write;
    let id = &m.mod_id;
    let selected = state.selected_mods.contains(id);
    let sel_id = id.clone();
    let (badge_fill, badge_border, badge_color) = match m.status {
        RepairStatus::Works => (p.pill, p.border, p.text_muted),
        RepairStatus::Fixable => (p.accent_soft, p.accent.alpha(0.45), p.accent),
        RepairStatus::PartlyFixable | RepairStatus::OriginalFiles => {
            (p.warn_soft, p.warn.alpha(0.45), p.warn)
        }
        RepairStatus::NeedsUpdate => (p.danger_soft, p.danger.alpha(0.5), p.danger),
        RepairStatus::Fixed => (p.ok_soft, p.ok.alpha(0.45), p.ok),
        RepairStatus::NotChecked => (p.pill, p.border, p.text_subtle),
    };

    let mut header = row()
        .w_full()
        .gap(8.0)
        .center_y()
        .child(selection_checkbox(
            format!("rep-sel-{id}"),
            selected,
            m.name.clone(),
            false,
            p,
            move |s: &mut S| write(s).toggle_select_mod(&sel_id),
        ))
        .child(
            text(m.name.clone())
                .font(ui_kit::CARD_TITLE)
                .color(if m.enabled { p.text } else { p.text_muted })
                .grow(1.0)
                .min_w(0.0)
                .shrink()
                .truncate(),
        )
        .child(ui_kit::pill(
            i18n::repair_status_label(m.status),
            badge_fill,
            badge_border,
            badge_color,
        ));
    if m.has_crash_risk() {
        header = header.child(ui_kit::pill(
            i18n::repair_symptom_label(shiv_repair::ModHealthSymptom::CrashRisk),
            p.danger_soft,
            p.danger.alpha(0.55),
            p.danger,
        ));
    }

    let files_str = m.files.join(", ");
    let card = col()
        .key(format!("repair-mod-{id}"))
        .w_full()
        .padding(14.0)
        .gap(8.0)
        .radius(radius::MD)
        .continuous_corners()
        .fill(if selected { p.accent_soft } else { p.surface })
        .border(
            if selected { 1.5 } else { 1.0 },
            if selected { p.accent } else { p.border },
        )
        .child(header)
        .child(
            row()
                .w_full()
                .gap(10.0)
                .center_y()
                .child(
                    text(m.summary.clone())
                        .font(type_::LABEL)
                        .color(if m.status == RepairStatus::Works {
                            p.text_muted
                        } else {
                            badge_color
                        })
                        .grow(1.0)
                        .min_w(0.0)
                        .wrap(),
                )
                .child(text(files_str).font(MICRO_MONO).color(p.text_subtle)),
        );

    append_mod_details(card, state, m, p, kit, hooks).child(mod_card_actions(m, locked, kit, hooks))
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
    if items.is_empty() && !state.scanning {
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

fn folder_health_actions<S: 'static>(
    state: &RepairState,
    locked: bool,
    kit: &Kit,
    hooks: Hooks<S>,
) -> El {
    let write = hooks.write;
    let has_missing_mount = state.folder_findings.iter().any(|f| {
        matches!(
            f.kind,
            FindingKind::MissingSearchPath | FindingKind::GameinfoReset
        )
    });
    let partials_count = state
        .folder_findings
        .iter()
        .filter(|f| f.kind == FindingKind::PartialDownload)
        .count();
    let broken_vpk_count = state
        .folder_findings
        .iter()
        .filter(|f| {
            matches!(
                f.kind,
                FindingKind::UnreadableVpk | FindingKind::TruncatedVpk | FindingKind::ZeroByte
            )
        })
        .count();

    let mut folder_actions = row().gap(8.0).center_y();
    if has_missing_mount && partials_count > 0 {
        let mut all_btn = Button::new(i18n::repair_health_fix_all_btn())
            .variant(ButtonVariant::Submit)
            .control_size(ControlSize::Small)
            .on_press(move |s: &mut S| fix_all_safe_health(s, hooks));
        if locked {
            all_btn = all_btn.state(KitState::Disabled);
        }
        folder_actions = folder_actions.child(el().key("health-fix-all").child(all_btn.build(kit)));
    } else if has_missing_mount {
        let mut btn = Button::new(i18n::launch_fix_mount())
            .variant(ButtonVariant::Submit)
            .control_size(ControlSize::Small)
            .on_press(move |s: &mut S| fix_gameinfo_mount(s, hooks));
        if locked {
            btn = btn.state(KitState::Disabled);
        }
        folder_actions = folder_actions.child(el().key("health-fix-mount").child(btn.build(kit)));
    } else if partials_count > 0 {
        let mut btn = Button::new(i18n::repair_health_clean_partials_btn(partials_count))
            .variant(ButtonVariant::Outline)
            .control_size(ControlSize::Small)
            .on_press(move |s: &mut S| clean_partials(s, hooks));
        if locked {
            btn = btn.state(KitState::Disabled);
        }
        folder_actions = folder_actions.child(el().key("health-clean-part").child(btn.build(kit)));
    }
    if broken_vpk_count > 0 {
        let mut btn = Button::new(i18n::repair_health_quarantine_btn(broken_vpk_count))
            .variant(ButtonVariant::Outline)
            .control_size(ControlSize::Small)
            .on_press(move |s: &mut S| {
                write(s).confirm = Some(ConfirmAction::QuarantineBroken);
            });
        if locked {
            btn = btn.state(KitState::Disabled);
        }
        folder_actions = folder_actions.child(el().key("health-quarantine").child(btn.build(kit)));
    }
    folder_actions
}

fn folder_health_card<S: 'static>(
    state: &RepairState,
    locked: bool,
    p: &Palette,
    kit: &Kit,
    hooks: Hooks<S>,
) -> El {
    let folder_actions = folder_health_actions(state, locked, kit, hooks);

    let mut health_card = col()
        .w_full()
        .padding(14.0)
        .gap(8.0)
        .radius(radius::MD)
        .continuous_corners()
        .fill(p.surface)
        .border(1.0, p.border)
        .child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .child(
                    text(i18n::repair_health_folder_kicker())
                        .font(KICKER)
                        .color(p.text_subtle),
                )
                .child(spacer())
                .child(folder_actions),
        );

    if state.folder_findings.is_empty() {
        health_card = health_card.child(
            text(i18n::launch_all_passed())
                .font(type_::LABEL)
                .color(p.ok),
        );
    } else {
        for (i, finding) in state.folder_findings.iter().enumerate() {
            let mut item = col()
                .key(format!("health-find-{i}"))
                .w_full()
                .padding(8.0)
                .gap(2.0)
                .radius(radius::SM)
                .fill(p.sunken)
                .border(1.0, p.border)
                .child(
                    text(i18n::launch_finding_title(finding.kind))
                        .font(type_::LABEL)
                        .color(p.danger),
                );
            if let Some(file) = &finding.file {
                item = item.child(
                    text(file.display().to_string())
                        .font(MICRO_MONO)
                        .color(p.text)
                        .w_full()
                        .truncate(),
                );
            }
            item = item.child(
                text(finding.detail.clone())
                    .font(MICRO_MONO)
                    .color(p.text_muted)
                    .wrap(),
            );
            health_card = health_card.child(item);
        }
    }

    if !state.quarantined.is_empty() {
        health_card = append_quarantine_rows(health_card, state, locked, p, kit, hooks);
    }
    health_card
}

fn append_quarantine_rows<S: 'static>(
    mut health_card: El,
    state: &RepairState,
    locked: bool,
    p: &Palette,
    kit: &Kit,
    hooks: Hooks<S>,
) -> El {
    health_card = health_card.child(
        text(i18n::repair_health_quarantine_kicker(
            state.quarantined.len(),
        ))
        .font(KICKER)
        .color(p.text_subtle),
    );
    for q in &state.quarantined {
        let r_name = q.name.clone();
        let d_name = q.name.clone();
        let mut res_btn = Button::new(i18n::repair_restore_btn())
            .variant(ButtonVariant::Outline)
            .control_size(ControlSize::Small)
            .on_press(move |s: &mut S| restore_quarantined(s, r_name.clone(), hooks));
        let mut del_btn = Button::new(i18n::delete_label())
            .variant(ButtonVariant::Ghost)
            .control_size(ControlSize::Small)
            .on_press(move |s: &mut S| delete_quarantined(s, d_name.clone(), hooks));
        if locked {
            res_btn = res_btn.state(KitState::Disabled);
            del_btn = del_btn.state(KitState::Disabled);
        }
        health_card = health_card.child(
            row()
                .w_full()
                .padding(8.0)
                .gap(8.0)
                .center_y()
                .radius(radius::SM)
                .fill(p.sunken)
                .border(1.0, p.border)
                .child(
                    text(q.name.clone())
                        .font(MICRO_MONO)
                        .color(p.text)
                        .grow(1.0)
                        .min_w(0.0)
                        .truncate(),
                )
                .child(
                    text(fmt_bytes(q.size_bytes))
                        .font(MICRO_MONO)
                        .color(p.text_subtle),
                )
                .child(res_btn.build(kit))
                .child(del_btn.build(kit)),
        );
    }
    health_card
}

fn backup_row_card<S: 'static>(
    b: &shiv_repair::BackupSummary,
    expanded: bool,
    locked: bool,
    p: &Palette,
    kit: &Kit,
    write: fn(&mut S) -> &mut RepairState,
) -> El {
    let toggle_name = b.name.clone();
    let r_name = b.name.clone();
    let d_name = b.name.clone();
    let mut restore_btn = Button::new(i18n::repair_restore_btn())
        .variant(ButtonVariant::Outline)
        .control_size(ControlSize::Small)
        .on_press(move |s: &mut S| {
            write(s).confirm = Some(ConfirmAction::RestoreBackup(r_name.clone()));
        });
    let mut delete_btn = Button::new(i18n::delete_label())
        .variant(ButtonVariant::Ghost)
        .control_size(ControlSize::Small)
        .on_press(move |s: &mut S| {
            write(s).confirm = Some(ConfirmAction::DeleteBackup(d_name.clone()));
        });
    if locked {
        restore_btn = restore_btn.state(KitState::Disabled);
        delete_btn = delete_btn.state(KitState::Disabled);
    }

    let mut top = row().w_full().gap(10.0).center_y().child(
        col()
            .grow(1.0)
            .min_w(0.0)
            .gap(2.0)
            .child(
                text(b.created_label.clone())
                    .font(type_::LABEL)
                    .color(p.text),
            )
            .child(
                text(i18n::repair_backup_meta(
                    b.file_count,
                    &fmt_bytes(b.total_bytes),
                ))
                .font(MICRO_MONO)
                .color(p.text_subtle),
            ),
    );
    if !b.files.is_empty() {
        let lbl = if expanded {
            i18n::repair_backup_hide_files().to_owned()
        } else {
            i18n::repair_backup_show_files(b.files.len())
        };
        top = top.child(
            Button::new(lbl)
                .variant(ButtonVariant::Ghost)
                .control_size(ControlSize::Small)
                .on_press(move |s: &mut S| write(s).toggle_expanded_backup(&toggle_name))
                .build(kit),
        );
    }
    top = top
        .child(restore_btn.build(kit))
        .child(delete_btn.build(kit));

    let mut bk_card = col()
        .key(format!("backup-{}", b.name))
        .w_full()
        .padding(10.0)
        .gap(6.0)
        .radius(radius::SM)
        .fill(p.sunken)
        .border(1.0, p.border)
        .child(top);
    if expanded && !b.files.is_empty() {
        let mut flist = col()
            .w_full()
            .pt(6.0)
            .gap(2.0)
            .border_sides([1.0, 0.0, 0.0, 0.0], p.border);
        for f in &b.files {
            flist = flist.child(
                text(f.clone())
                    .font(MICRO_MONO)
                    .color(p.text_muted)
                    .w_full()
                    .truncate(),
            );
        }
        bk_card = bk_card.child(flist);
    }
    bk_card
}

fn backups_section<S: 'static>(
    state: &RepairState,
    locked: bool,
    p: &Palette,
    kit: &Kit,
    hooks: Hooks<S>,
) -> El {
    let write = hooks.write;
    let mut backups_card = col()
        .w_full()
        .padding(14.0)
        .gap(8.0)
        .radius(radius::MD)
        .continuous_corners()
        .fill(p.surface)
        .border(1.0, p.border)
        .child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .child(
                    text(i18n::repair_backups_kicker(state.backups.len()))
                        .font(KICKER)
                        .color(p.text_subtle),
                )
                .child(spacer())
                .child(
                    Button::new(i18n::activity_open_folder())
                        .variant(ButtonVariant::Ghost)
                        .control_size(ControlSize::Small)
                        .icon(&icons::FOLDER)
                        .on_press(move |s: &mut S| open_backups_folder(s, hooks))
                        .build(kit),
                ),
        );

    if state.backups.is_empty() {
        backups_card = backups_card.child(
            text(i18n::repair_backups_empty())
                .font(type_::LABEL)
                .color(p.text_muted),
        );
    } else {
        for b in &state.backups {
            let expanded = state.expanded_backups.contains(&b.name);
            backups_card = backups_card.child(backup_row_card(b, expanded, locked, p, kit, write));
        }
    }
    backups_card
}

fn health_and_backups_tab<S: 'static>(
    state: &RepairState,
    locked: bool,
    p: &Palette,
    kit: &Kit,
    hooks: Hooks<S>,
) -> El {
    let health_card = folder_health_card(state, locked, p, kit, hooks);
    let backups_card = backups_section(state, locked, p, kit, hooks);

    col()
        .key("repair-health-scroll")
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
                .gap(12.0)
                .child(health_card)
                .child(backups_card),
        )
        .scroll_bar_styled(ui_kit::scrollbar_style(p, kit))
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
    let locked = state.scanning || state.busy || game_running;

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
                            && !r.analyzing_review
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
