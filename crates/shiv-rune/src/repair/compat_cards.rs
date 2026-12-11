//! Compatibility mod card and detail row views for Mod Repair.

use rune::tok::{radius, type_};
use rune::{El, col, el, row, text};
use rune_kit::{
    Button, ButtonVariant, ControlSize, IconButton, IconButtonVariant, Kit, State as KitState,
};
use shiv_repair::{ModHealth, RepairStatus};

use super::worker::{copy_diagnostics, disable_mod, run_apply_single, toggle_original_files};
use super::{ConfirmAction, Hooks, RepairState};
use crate::i18n;
use crate::icons;
use crate::mod_cards::selection_checkbox;
use crate::theme::Palette;
use crate::ui_kit::{self, KICKER, MICRO_MONO};

const COLLAPSED_CHANGES_LIMIT: usize = 4;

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

pub(super) fn healthy_mod_row<S: 'static>(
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

pub(super) fn mod_card<S: 'static>(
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
