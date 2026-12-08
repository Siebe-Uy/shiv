//! Mod Repair views: KPI strip, live stage progress, Compatibility, Conflicts & Review,
//! Folder Health & Backups tabs, and confirmation modals.

use rune::tok::{radius, type_};
use rune::{Cursor, El, ScrollSpec, col, el, row, spacer, text};
use rune_kit::{
    Button, ButtonVariant, ControlSize, Kit, Progress, ScrollBar, SegmentedControl,
    State as KitState, Switch,
};
use shiv_app::format::fmt_bytes;
use shiv_core::health::FindingKind;
use shiv_repair::{
    AnimationDependencyStatus, BaselineStatus, CompiledDataConflict, HudCheckStatus,
    LocalizationConflict, LocalizationResolution, ModHealth, OverlayState, RepairStatus,
};

use super::worker::{
    apply_with_resolutions, clean_partials, confirm_modal_action, copy_diagnostics,
    delete_quarantined, disable_mod, fix_gameinfo_mount, load_combined_review, open_backups_folder,
    restore_quarantined, run_apply_safe, run_apply_single, save_and_apply_drafts, scan_if_needed,
    toggle_original_files,
};
use super::{ConfirmAction, Hooks, RepairState, RepairTab, StatusFilter};
use crate::i18n;
use crate::icons;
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
    let copy_btn = Button::new(i18n::repair_copy_diagnostics())
        .variant(ButtonVariant::Ghost)
        .control_size(ControlSize::Regular)
        .icon(&icons::COPY)
        .on_press(move |s: &mut S| copy_diagnostics(s, None, hooks))
        .build(kit);
    row_el = row_el.child(el().key("repair-copy-diag").child(copy_btn));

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

fn kpi_stat(label: &str, value: String, tone: rune::Color, p: &Palette) -> El {
    col()
        .grow(1.0)
        .min_w(110.0)
        .padding(10.0)
        .gap(2.0)
        .radius(radius::SM)
        .fill(p.surface)
        .border(1.0, p.border)
        .child(text(label.to_owned()).font(KICKER).color(p.text_subtle))
        .child(text(value).font(ui_kit::CARD_TITLE).color(tone))
}

fn summary_strip<S: 'static>(
    state: &RepairState,
    auto_fix: bool,
    p: &Palette,
    kit: &Kit,
    hooks: Hooks<S>,
) -> El {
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
            i18n::repair_kpi_overlay(),
            ov_text.to_owned(),
            ov_color,
            p,
        ))
        .child(kpi_stat(
            i18n::repair_kpi_fixable(),
            state.fixable_count().to_string(),
            if state.fixable_count() > 0 {
                p.accent
            } else {
                p.text
            },
            p,
        ))
        .child(kpi_stat(
            i18n::repair_kpi_repaired(),
            state.repaired_count().to_string(),
            p.ok,
            p,
        ))
        .child(kpi_stat(
            i18n::repair_kpi_folder(),
            folder_issues.to_string(),
            folder_color,
            p,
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
        el().key(format!("repair-copy-{id}")).child(
            Button::new(i18n::repair_copy_mod_diag())
                .variant(ButtonVariant::Ghost)
                .control_size(ControlSize::Small)
                .icon(&icons::COPY)
                .on_press(move |s: &mut S| copy_diagnostics(s, Some(&copy_id), hooks))
                .build(kit),
        ),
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

fn mod_card<S: 'static>(
    state: &RepairState,
    m: &ModHealth,
    locked: bool,
    p: &Palette,
    kit: &Kit,
    hooks: Hooks<S>,
) -> El {
    let id = &m.mod_id;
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
        .fill(p.surface)
        .border(1.0, p.border)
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

fn compat_tab_view<S: 'static>(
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
    .clear_button(true)
    .height(32.0)
    .build(p, kit);

    let filters = row()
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
        .child(spacer())
        .child(el().w(240.0).child(search_in));

    let items = state.filtered_sorted_mods();
    let mut body = col().w_full().pr(14.0).gap(10.0);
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

    col()
        .w_full()
        .grow(1.0)
        .shrink()
        .min_h(0.0)
        .gap(10.0)
        .child(filters)
        .child(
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

fn winner_chip<S: 'static>(
    key: String,
    label: String,
    selected: bool,
    p: &Palette,
    on_press: impl Fn(&mut S) + 'static,
) -> El {
    el().key(key)
        .h(26.0)
        .px(10.0)
        .center()
        .cursor(Cursor::Pointer)
        .radius(radius::SM)
        .fill(if selected { p.accent_soft } else { p.pill })
        .border(1.0, if selected { p.accent } else { p.border })
        .hover_fill(p.pill_hover)
        .child(
            text(label)
                .font(type_::LABEL)
                .color(if selected { p.accent } else { p.text_muted }),
        )
        .on_press(on_press)
}

fn loc_conflict_card<S: 'static>(
    state: &RepairState,
    conflict: &LocalizationConflict,
    mod_names: &std::collections::BTreeMap<String, String>,
    p: &Palette,
    hooks: Hooks<S>,
) -> El {
    let write = hooks.write;
    let ckey = conflict.key.clone();
    let current = state.draft_resolutions.get(&ckey);

    let mut choices = row().w_full().gap(6.0).center_y().child(winner_chip(
        format!("loc-auto-{ckey}"),
        i18n::repair_conflict_load_order().to_owned(),
        current.is_none(),
        p,
        {
            let k = ckey.clone();
            move |s: &mut S| {
                write(s).draft_resolutions.remove(&k);
            }
        },
    ));

    if let Some(vanilla) = &conflict.vanilla_value {
        let is_van = current.is_some_and(|r| r.use_vanilla);
        let k = ckey.clone();
        let val = vanilla.clone();
        choices = choices.child(winner_chip(
            format!("loc-van-{ckey}"),
            i18n::repair_conflict_keep_vanilla(),
            is_van,
            p,
            move |s: &mut S| {
                write(s).draft_resolutions.insert(
                    k.clone(),
                    LocalizationResolution {
                        conflict_key: k.clone(),
                        winner_mod_id: None,
                        winner_value: Some(val.clone()),
                        winner_source_vpk: None,
                        use_vanilla: true,
                    },
                );
            },
        ));
    }

    for cand in &conflict.candidates {
        let is_sel = current.is_some_and(|r| {
            !r.use_vanilla
                && r.winner_mod_id.as_deref() == Some(cand.mod_id.as_str())
                && r.winner_source_vpk.as_deref() == Some(cand.source_vpk.as_str())
        });
        let label = mod_names
            .get(&cand.mod_id)
            .cloned()
            .unwrap_or_else(|| cand.mod_id.clone());
        let k = ckey.clone();
        let mid = cand.mod_id.clone();
        let sv = cand.source_vpk.clone();
        let val = cand.value.clone();
        choices = choices.child(winner_chip(
            format!("loc-mod-{ckey}-{}", cand.mod_id),
            label,
            is_sel,
            p,
            move |s: &mut S| {
                write(s).draft_resolutions.insert(
                    k.clone(),
                    LocalizationResolution {
                        conflict_key: k.clone(),
                        winner_mod_id: Some(mid.clone()),
                        winner_value: Some(val.clone()),
                        winner_source_vpk: Some(sv.clone()),
                        use_vanilla: false,
                    },
                );
            },
        ));
    }

    col()
        .key(format!("loc-conf-{ckey}"))
        .w_full()
        .padding(12.0)
        .gap(6.0)
        .radius(radius::SM)
        .fill(p.surface)
        .border(1.0, p.border)
        .child(
            text(format!("{} · {}", conflict.file_path, conflict.token))
                .font(MICRO_MONO)
                .color(p.text),
        )
        .child(choices)
}

fn data_conflict_card<S: 'static>(
    state: &RepairState,
    conflict: &CompiledDataConflict,
    mod_names: &std::collections::BTreeMap<String, String>,
    p: &Palette,
    hooks: Hooks<S>,
) -> El {
    let write = hooks.write;
    let ckey = conflict.key.clone();
    let current = state.draft_resolutions.get(&ckey);

    let mut choices = row().w_full().gap(6.0).center_y().child(winner_chip(
        format!("vd-auto-{ckey}"),
        i18n::repair_conflict_load_order().to_owned(),
        current.is_none(),
        p,
        {
            let k = ckey.clone();
            move |s: &mut S| {
                write(s).draft_resolutions.remove(&k);
            }
        },
    ));

    if conflict.existed_in_vanilla {
        let is_van = current.is_some_and(|r| r.use_vanilla);
        let k = ckey.clone();
        choices = choices.child(winner_chip(
            format!("vd-van-{ckey}"),
            i18n::repair_conflict_keep_vanilla(),
            is_van,
            p,
            move |s: &mut S| {
                write(s).draft_resolutions.insert(
                    k.clone(),
                    LocalizationResolution {
                        conflict_key: k.clone(),
                        winner_mod_id: None,
                        winner_value: None,
                        winner_source_vpk: None,
                        use_vanilla: true,
                    },
                );
            },
        ));
    }

    for cand in &conflict.candidates {
        let is_sel = current.is_some_and(|r| {
            !r.use_vanilla && r.winner_mod_id.as_deref() == Some(cand.mod_id.as_str())
        });
        let label = mod_names
            .get(&cand.mod_id)
            .cloned()
            .unwrap_or_else(|| cand.mod_id.clone());
        let k = ckey.clone();
        let mid = cand.mod_id.clone();
        let sv = cand.source_vpk.clone();
        choices = choices.child(winner_chip(
            format!("vd-mod-{ckey}-{}", cand.mod_id),
            label,
            is_sel,
            p,
            move |s: &mut S| {
                write(s).draft_resolutions.insert(
                    k.clone(),
                    LocalizationResolution {
                        conflict_key: k.clone(),
                        winner_mod_id: Some(mid.clone()),
                        winner_value: None,
                        winner_source_vpk: Some(sv.clone()),
                        use_vanilla: false,
                    },
                );
            },
        ));
    }

    col()
        .key(format!("vd-conf-{ckey}"))
        .w_full()
        .padding(12.0)
        .gap(6.0)
        .radius(radius::SM)
        .fill(p.surface)
        .border(1.0, p.border)
        .child(
            text(format!(
                "{} · {} · {}",
                conflict.file_path, conflict.row_name, conflict.field_path
            ))
            .font(MICRO_MONO)
            .color(p.text),
        )
        .child(choices)
}

fn conflicts_toolbar<S: 'static>(
    state: &RepairState,
    locked: bool,
    kit: &Kit,
    hooks: Hooks<S>,
) -> El {
    let write = hooks.write;
    let mut analyze_btn = Button::new(if state.analyzing_review {
        i18n::repair_analyzing_conflicts()
    } else if state.review.is_some() {
        i18n::repair_reanalyze_conflicts()
    } else {
        i18n::repair_analyze_conflicts()
    })
    .variant(ButtonVariant::Outline)
    .control_size(ControlSize::Regular)
    .icon(&icons::REFRESH)
    .on_press(move |s: &mut S| load_combined_review(s, hooks));
    if locked || state.analyzing_review {
        analyze_btn = analyze_btn.state(KitState::Disabled);
    }

    let mut toolbar = row()
        .w_full()
        .gap(8.0)
        .center_y()
        .child(el().key("repair-analyze-btn").child(analyze_btn.build(kit)));

    if !state.draft_resolutions.is_empty() {
        let mut apply_res_btn = Button::new(i18n::repair_apply_resolutions())
            .variant(ButtonVariant::Submit)
            .control_size(ControlSize::Regular)
            .on_press(move |s: &mut S| save_and_apply_drafts(s, hooks));
        if locked {
            apply_res_btn = apply_res_btn.state(KitState::Disabled);
        }
        let reset_btn = Button::new(i18n::repair_reset_choices())
            .variant(ButtonVariant::Ghost)
            .control_size(ControlSize::Regular)
            .on_press(move |s: &mut S| write(s).draft_resolutions.clear())
            .build(kit);
        toolbar = toolbar
            .child(
                el().key("repair-apply-res-btn")
                    .child(apply_res_btn.build(kit)),
            )
            .child(el().key("repair-reset-res-btn").child(reset_btn));
    } else if state.review.is_some() {
        let mut apply_clean_btn = Button::new(i18n::repair_reapply())
            .variant(ButtonVariant::Ghost)
            .control_size(ControlSize::Regular)
            .on_press(move |s: &mut S| apply_with_resolutions(s, hooks));
        if locked {
            apply_clean_btn = apply_clean_btn.state(KitState::Disabled);
        }
        toolbar = toolbar.child(
            el().key("repair-reapply-res")
                .child(apply_clean_btn.build(kit)),
        );
    }
    toolbar
}

fn overlaps_section(content: El, review: &shiv_repair::CombinedReview, p: &Palette) -> El {
    if review.file_overlaps.is_empty() {
        return content;
    }
    let mut out = content.child(
        text(i18n::repair_section_file_overlaps(
            review.file_overlaps.len(),
        ))
        .font(KICKER)
        .color(p.text_subtle),
    );
    for ov in review.file_overlaps.iter().take(60) {
        let shadowed: Vec<String> = ov
            .shadowed
            .iter()
            .map(|s| format!("{} (pak{:02})", s.name, s.pak))
            .collect();
        out = out.child(
            col()
                .w_full()
                .padding(10.0)
                .gap(3.0)
                .radius(radius::SM)
                .fill(p.surface)
                .border(1.0, p.border)
                .child(text(ov.path.clone()).font(MICRO_MONO).color(p.text))
                .child(
                    text(i18n::repair_overlap_detail(
                        &ov.winner_name,
                        ov.winner_pak,
                        &shadowed.join(", "),
                    ))
                    .font(type_::LABEL)
                    .color(p.text_muted)
                    .wrap(),
                ),
        );
    }
    out
}

fn diagnostics_section(mut content: El, review: &shiv_repair::CombinedReview, p: &Palette) -> El {
    let any = !review.warnings.is_empty()
        || !review.hud_checks.is_empty()
        || !review.animation_checks.is_empty()
        || !review.hero_id_reassignments.is_empty()
        || !review.baselines.is_empty();
    if !any {
        return content;
    }
    content = content.child(
        text(i18n::repair_section_diagnostics())
            .font(KICKER)
            .color(p.text_subtle),
    );
    for h in &review.hero_id_reassignments {
        content = content.child(
            text(i18n::repair_diag_hero_id(
                &h.row_name,
                &h.mod_id,
                h.requested_id,
                h.assigned_id,
            ))
            .font(MICRO_MONO)
            .color(p.warn),
        );
    }
    for hud in &review.hud_checks {
        if !matches!(hud.status, HudCheckStatus::Compared) || !hud.missing_panels.is_empty() {
            content = content.child(
                text(i18n::repair_diag_hud(
                    &hud.file_path,
                    &format!("{:?}", hud.status),
                    hud.missing_panels.len(),
                ))
                .font(MICRO_MONO)
                .color(p.text_muted),
            );
        }
    }
    for anim in &review.animation_checks {
        if !matches!(anim.after.status, AnimationDependencyStatus::Verified) {
            content = content.child(
                text(i18n::repair_diag_animation(
                    &anim.file_path,
                    &format!("{:?}", anim.after.status),
                    anim.after.issues.len(),
                ))
                .font(MICRO_MONO)
                .color(p.warn),
            );
        }
    }
    for b in &review.baselines {
        if b.evidence.status != BaselineStatus::Matched {
            content = content.child(
                text(i18n::repair_diag_baseline(
                    &b.file_path,
                    &format!("{:?}", b.evidence.status),
                ))
                .font(MICRO_MONO)
                .color(p.warn),
            );
        }
    }
    for w in review.warnings.iter().take(40) {
        content = content.child(
            text(format!("[{}] {}: {}", w.category, w.file_path, w.detail))
                .font(MICRO_MONO)
                .color(p.text_muted)
                .wrap(),
        );
    }
    content
}

fn conflicts_tab_view<S: 'static>(
    state: &RepairState,
    locked: bool,
    p: &Palette,
    kit: &Kit,
    hooks: Hooks<S>,
) -> El {
    let toolbar = conflicts_toolbar(state, locked, kit, hooks);

    let Some(review) = &state.review else {
        return col().w_full().grow(1.0).gap(12.0).child(toolbar).child(
            col()
                .w_full()
                .padding(24.0)
                .gap(6.0)
                .radius(radius::MD)
                .fill(p.surface)
                .border(1.0, p.border)
                .child(
                    text(i18n::repair_review_prompt())
                        .font(type_::BODY)
                        .color(p.text_muted)
                        .wrap(),
                ),
        );
    };

    let mut content = col().w_full().pr(14.0).gap(12.0);
    if !review.localization_conflicts.is_empty() {
        content = content.child(
            text(i18n::repair_section_loc_conflicts(
                review.localization_conflicts.len(),
            ))
            .font(KICKER)
            .color(p.text_subtle),
        );
        for c in &review.localization_conflicts {
            content = content.child(loc_conflict_card(state, c, &review.mod_names, p, hooks));
        }
    }

    if !review.compiled_data_conflicts.is_empty() {
        content = content.child(
            text(i18n::repair_section_data_conflicts(
                review.compiled_data_conflicts.len(),
            ))
            .font(KICKER)
            .color(p.text_subtle),
        );
        for c in &review.compiled_data_conflicts {
            content = content.child(data_conflict_card(state, c, &review.mod_names, p, hooks));
        }
    }

    content = overlaps_section(content, review, p);
    content = diagnostics_section(content, review, p);

    if review.localization_conflicts.is_empty()
        && review.compiled_data_conflicts.is_empty()
        && review.file_overlaps.is_empty()
        && review.warnings.is_empty()
    {
        content = content.child(ui_kit::banner::<S>(
            "repair-no-conflicts",
            Tone::Ok,
            i18n::repair_no_conflicts_found(),
            None,
            None,
            None,
            p,
            kit,
        ));
    }

    col()
        .w_full()
        .grow(1.0)
        .shrink()
        .min_h(0.0)
        .gap(10.0)
        .child(toolbar)
        .child(
            col()
                .key("repair-conflicts-scroll")
                .w_full()
                .grow(1.0)
                .shrink()
                .min_h(0.0)
                .scroll(ScrollSpec {
                    stick_bottom: false,
                })
                .child(content)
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

    let mut folder_actions = row().w_full().gap(8.0).center_y();
    if has_missing_mount {
        let mut btn = Button::new(i18n::launch_fix_mount())
            .variant(ButtonVariant::Submit)
            .control_size(ControlSize::Small)
            .on_press(move |s: &mut S| fix_gameinfo_mount(s, hooks));
        if locked {
            btn = btn.state(KitState::Disabled);
        }
        folder_actions = folder_actions.child(el().key("health-fix-mount").child(btn.build(kit)));
    }
    if partials_count > 0 {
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
            health_card = health_card.child(
                col()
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
                    )
                    .child(
                        text(finding.detail.clone())
                            .font(MICRO_MONO)
                            .color(p.text_muted)
                            .wrap(),
                    ),
            );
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
            backups_card = backups_card.child(
                row()
                    .key(format!("backup-{}", b.name))
                    .w_full()
                    .padding(10.0)
                    .gap(10.0)
                    .center_y()
                    .radius(radius::SM)
                    .fill(p.sunken)
                    .border(1.0, p.border)
                    .child(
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
                    )
                    .child(restore_btn.build(kit))
                    .child(delete_btn.build(kit)),
            );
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
                    write(s).tab = next;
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
        440.0,
        p,
        card,
        Some(Box::new(move |s: &mut S| write(s).confirm = None)),
    ))
}
