//! Conflicts & Review tab for Mod Repair: filterable localization conflicts with real text value
//! previews, compiled data conflicts, actionable file overlaps, and diagnostics.

use std::collections::BTreeMap;

use rune::tok::{radius, type_};
use rune::{Cursor, El, ScrollSpec, col, el, icon, row, spacer, text};
use rune_kit::{Button, ButtonVariant, ControlSize, Kit, ScrollBar, State as KitState};
use shiv_repair::{
    AnimationDependencyStatus, BaselineStatus, CombinedReview, CompiledDataConflict,
    HudCheckStatus, LocalizationConflict, LocalizationResolution,
};

use super::worker::{
    apply_with_resolutions, disable_mod, load_combined_review, save_and_apply_drafts,
};
use super::{ConflictFilter, Hooks, RepairState};
use crate::i18n;
use crate::icons;
use crate::theme::Palette;
use crate::ui_kit::{self, KICKER, MICRO_MONO, Tone};

fn truncate_value(raw: &str, max_chars: usize) -> String {
    let flat = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    match flat.char_indices().nth(max_chars) {
        Some((cut, _)) => format!("{}\u{2026}", &flat[..cut]),
        None => flat,
    }
}

fn choice_card<S: 'static>(
    key: String,
    title: String,
    meta: Option<String>,
    value_preview: Option<String>,
    selected: bool,
    p: &Palette,
    on_press: impl Fn(&mut S) + 'static,
) -> El {
    let mut dot = el()
        .size(14.0, 14.0)
        .center()
        .radius(7.0)
        .border(1.5, if selected { p.accent } else { p.border_strong });
    if selected {
        dot = dot.child(el().size(7.0, 7.0).radius(3.5).fill(p.accent));
    }

    let mut top = row().w_full().gap(8.0).center_y().child(dot).child(
        text(title)
            .font(type_::LABEL)
            .color(if selected { p.accent } else { p.text })
            .grow(1.0)
            .min_w(0.0)
            .truncate(),
    );
    if let Some(m) = meta {
        top = top.child(text(m).font(MICRO_MONO).color(p.text_subtle));
    }

    let mut card = col()
        .key(key)
        .w_full()
        .px(10.0)
        .py(7.0)
        .gap(4.0)
        .cursor(Cursor::Pointer)
        .radius(radius::SM)
        .fill(if selected { p.accent_soft } else { p.sunken })
        .border(1.0, if selected { p.accent } else { p.border })
        .hover_fill(if selected {
            p.accent_soft
        } else {
            p.pill_hover
        })
        .child(top);
    if let Some(val) = value_preview {
        card = card.child(
            text(format!("\"{val}\""))
                .font(MICRO_MONO)
                .color(p.text_muted)
                .w_full()
                .wrap(),
        );
    }
    card.on_press(on_press)
}

fn loc_candidate_choice<S: 'static>(
    ckey: &str,
    cand: &shiv_repair::localization_overlay::LocalizationCandidate,
    current: Option<&LocalizationResolution>,
    mod_names: &BTreeMap<String, String>,
    p: &Palette,
    write: fn(&mut S) -> &mut RepairState,
) -> El {
    let is_sel = current.is_some_and(|r| {
        !r.use_vanilla
            && r.winner_mod_id.as_deref() == Some(cand.mod_id.as_str())
            && r.winner_source_vpk.as_deref() == Some(cand.source_vpk.as_str())
    });
    let label = mod_names
        .get(&cand.mod_id)
        .cloned()
        .unwrap_or_else(|| cand.mod_id.clone());
    let meta = format!("#{} \u{b7} {}", cand.priority + 1, cand.source_vpk);
    let k = ckey.to_owned();
    let mid = cand.mod_id.clone();
    let sv = cand.source_vpk.clone();
    let val = cand.value.clone();
    choice_card(
        format!("loc-mod-{ckey}-{}", cand.mod_id),
        label,
        Some(meta),
        Some(truncate_value(&cand.value, 140)),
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
    )
}

fn loc_conflict_card<S: 'static>(
    state: &RepairState,
    conflict: &LocalizationConflict,
    mod_names: &BTreeMap<String, String>,
    p: &Palette,
    hooks: Hooks<S>,
) -> El {
    let write = hooks.write;
    let ckey = conflict.key.clone();
    let current = state.draft_resolutions.get(&ckey);

    let mut choices = col().w_full().gap(5.0).child(choice_card(
        format!("loc-auto-{ckey}"),
        i18n::repair_conflict_load_order().to_owned(),
        None,
        None,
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
        choices = choices.child(choice_card(
            format!("loc-van-{ckey}"),
            i18n::repair_conflicts_vanilla_label().to_owned(),
            None,
            Some(truncate_value(vanilla, 140)),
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
        choices = choices.child(loc_candidate_choice(
            &ckey, cand, current, mod_names, p, write,
        ));
    }

    col()
        .key(format!("loc-conf-{ckey}"))
        .w_full()
        .padding(12.0)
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
                    text(conflict.token.clone())
                        .font(ui_kit::CARD_TITLE)
                        .color(p.text)
                        .grow(1.0)
                        .min_w(0.0)
                        .truncate(),
                )
                .child(
                    text(conflict.file_path.clone())
                        .font(MICRO_MONO)
                        .color(p.text_subtle),
                ),
        )
        .child(choices)
}

fn data_candidate_choice<S: 'static>(
    ckey: &str,
    cand: &shiv_repair::localization_overlay::CompiledDataCandidate,
    current: Option<&LocalizationResolution>,
    mod_names: &BTreeMap<String, String>,
    p: &Palette,
    write: fn(&mut S) -> &mut RepairState,
) -> El {
    let is_sel = current.is_some_and(|r| {
        !r.use_vanilla && r.winner_mod_id.as_deref() == Some(cand.mod_id.as_str())
    });
    let label = mod_names
        .get(&cand.mod_id)
        .cloned()
        .unwrap_or_else(|| cand.mod_id.clone());
    let meta = format!("#{} \u{b7} {}", cand.priority + 1, cand.source_vpk);
    let k = ckey.to_owned();
    let mid = cand.mod_id.clone();
    let sv = cand.source_vpk.clone();
    choice_card(
        format!("vd-mod-{ckey}-{}", cand.mod_id),
        label,
        Some(meta),
        None,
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
    )
}

fn data_conflict_card<S: 'static>(
    state: &RepairState,
    conflict: &CompiledDataConflict,
    mod_names: &BTreeMap<String, String>,
    p: &Palette,
    hooks: Hooks<S>,
) -> El {
    let write = hooks.write;
    let ckey = conflict.key.clone();
    let current = state.draft_resolutions.get(&ckey);

    let mut choices = col().w_full().gap(5.0).child(choice_card(
        format!("vd-auto-{ckey}"),
        i18n::repair_conflict_load_order().to_owned(),
        None,
        None,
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
        choices = choices.child(choice_card(
            format!("vd-van-{ckey}"),
            i18n::repair_conflict_keep_vanilla(),
            None,
            None,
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
        choices = choices.child(data_candidate_choice(
            &ckey, cand, current, mod_names, p, write,
        ));
    }

    col()
        .key(format!("vd-conf-{ckey}"))
        .w_full()
        .padding(12.0)
        .gap(8.0)
        .radius(radius::MD)
        .continuous_corners()
        .fill(p.surface)
        .border(1.0, p.border)
        .child(
            col()
                .w_full()
                .gap(2.0)
                .child(
                    text(format!(
                        "{} \u{b7} {}",
                        conflict.row_name, conflict.field_path
                    ))
                    .font(ui_kit::CARD_TITLE)
                    .color(p.text),
                )
                .child(
                    text(conflict.file_path.clone())
                        .font(MICRO_MONO)
                        .color(p.text_subtle),
                ),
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
    let analyzing = state.phase.is_analyzing_review();
    let mut analyze_btn = Button::new(if analyzing {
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
    if locked || analyzing {
        analyze_btn = analyze_btn.state(KitState::Disabled);
    }

    let mut toolbar = row()
        .w_full()
        .gap(8.0)
        .center_y()
        .child(el().key("repair-analyze-btn").child(analyze_btn.build(kit)));

    if !state.draft_resolutions.is_empty() {
        let mut apply_res_btn = Button::new(i18n::repair_conflicts_pending_count(
            state.draft_resolutions.len(),
        ))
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

fn conflict_filter_pill<S: 'static>(
    key: &'static str,
    label: String,
    active: bool,
    target: ConflictFilter,
    p: &Palette,
    write: fn(&mut S) -> &mut RepairState,
) -> El {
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
        .on_press(move |s: &mut S| write(s).conflict_filter = target)
}

fn diag_count(review: &CombinedReview) -> usize {
    review.hero_id_reassignments.len()
        + review
            .hud_checks
            .iter()
            .filter(|h| {
                !matches!(h.status, HudCheckStatus::Compared) || !h.missing_panels.is_empty()
            })
            .count()
        + review
            .animation_checks
            .iter()
            .filter(|a| !matches!(a.after.status, AnimationDependencyStatus::Verified))
            .count()
        + review
            .baselines
            .iter()
            .filter(|b| b.evidence.status != BaselineStatus::Matched)
            .count()
        + review.warnings.len()
}

fn conflict_filter_bar<S: 'static>(
    state: &RepairState,
    review: &CombinedReview,
    p: &Palette,
    kit: &Kit,
    write: fn(&mut S) -> &mut RepairState,
) -> El {
    let loc_n = review.localization_conflicts.len();
    let data_n = review.compiled_data_conflicts.len();
    let ov_n = review.file_overlaps.len();
    let dg_n = diag_count(review);
    let all_n = loc_n + data_n + ov_n + dg_n;

    let search_in = ui_kit::InputSpec::new(
        "repair-conflicts-search",
        &state.conflict_search,
        i18n::repair_conflicts_search_placeholder(),
        move |s: &mut S| &mut write(s).conflict_search,
    )
    .leading(&icons::SEARCH)
    .clear_button(true)
    .height(32.0)
    .on_clear(move |s: &mut S, _| write(s).conflict_search.text.clear())
    .build(p, kit);

    row()
        .w_full()
        .gap(6.0)
        .center_y()
        .child(conflict_filter_pill(
            "cf-all",
            i18n::repair_conflicts_filter_all(all_n),
            state.conflict_filter == ConflictFilter::All,
            ConflictFilter::All,
            p,
            write,
        ))
        .child(conflict_filter_pill(
            "cf-loc",
            i18n::repair_conflicts_filter_loc(loc_n),
            state.conflict_filter == ConflictFilter::Localization,
            ConflictFilter::Localization,
            p,
            write,
        ))
        .child(conflict_filter_pill(
            "cf-data",
            i18n::repair_conflicts_filter_data(data_n),
            state.conflict_filter == ConflictFilter::Data,
            ConflictFilter::Data,
            p,
            write,
        ))
        .child(conflict_filter_pill(
            "cf-ov",
            i18n::repair_conflicts_filter_overlaps(ov_n),
            state.conflict_filter == ConflictFilter::Overlaps,
            ConflictFilter::Overlaps,
            p,
            write,
        ))
        .child(conflict_filter_pill(
            "cf-diag",
            i18n::repair_conflicts_filter_diag(dg_n),
            state.conflict_filter == ConflictFilter::Diagnostics,
            ConflictFilter::Diagnostics,
            p,
            write,
        ))
        .child(spacer())
        .child(el().w(240.0).child(search_in))
}

fn overlaps_section<S: 'static>(
    mut content: El,
    overlaps: &[&shiv_repair::FileOverlap],
    locked: bool,
    p: &Palette,
    kit: &Kit,
    hooks: Hooks<S>,
) -> El {
    if overlaps.is_empty() {
        return content;
    }
    let open_installed = hooks.open_installed;
    content = content.child(
        row()
            .w_full()
            .center_y()
            .child(
                text(i18n::repair_section_file_overlaps(overlaps.len()))
                    .font(KICKER)
                    .color(p.text_subtle),
            )
            .child(spacer())
            .child(
                Button::new(i18n::repair_conflicts_manage_order())
                    .icon(&icons::REORDER)
                    .variant(ButtonVariant::Ghost)
                    .control_size(ControlSize::Small)
                    .on_press(move |s: &mut S| open_installed(s))
                    .build(kit),
            ),
    );
    for (idx, ov) in overlaps.iter().take(60).enumerate() {
        let shadowed: Vec<String> = ov
            .shadowed
            .iter()
            .map(|s| format!("{} (pak{:02})", s.name, s.pak))
            .collect();
        let mut actions = row().w_full().gap(6.0).wrap();
        for sh in &ov.shadowed {
            let dis_id = sh.mod_id.clone();
            let mut btn = Button::new(i18n::repair_conflicts_disable_shadowed(&sh.name))
                .variant(ButtonVariant::Outline)
                .control_size(ControlSize::Small)
                .on_press(move |s: &mut S| disable_mod(s, dis_id.clone(), hooks));
            if locked {
                btn = btn.state(KitState::Disabled);
            }
            actions = actions.child(
                el().key(format!("ov-dis-{idx}-{}", sh.mod_id))
                    .child(btn.build(kit)),
            );
        }
        content = content.child(
            col()
                .key(format!("ov-card-{idx}"))
                .w_full()
                .padding(10.0)
                .gap(6.0)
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
                )
                .child(actions),
        );
    }
    content
}

fn diagnostics_section(
    mut content: El,
    review: &CombinedReview,
    needle: &str,
    p: &Palette,
) -> (El, usize) {
    let mut lines: Vec<(String, rune::Color)> = Vec::new();
    for h in &review.hero_id_reassignments {
        let line = i18n::repair_diag_hero_id(&h.row_name, &h.mod_id, h.requested_id, h.assigned_id);
        if needle.is_empty() || line.to_ascii_lowercase().contains(needle) {
            lines.push((line, p.warn));
        }
    }
    for hud in &review.hud_checks {
        if !matches!(hud.status, HudCheckStatus::Compared) || !hud.missing_panels.is_empty() {
            let line = i18n::repair_diag_hud(
                &hud.file_path,
                &format!("{:?}", hud.status),
                hud.missing_panels.len(),
            );
            if needle.is_empty() || line.to_ascii_lowercase().contains(needle) {
                lines.push((line, p.text_muted));
            }
        }
    }
    for anim in &review.animation_checks {
        if !matches!(anim.after.status, AnimationDependencyStatus::Verified) {
            let line = i18n::repair_diag_animation(
                &anim.file_path,
                &format!("{:?}", anim.after.status),
                anim.after.issues.len(),
            );
            if needle.is_empty() || line.to_ascii_lowercase().contains(needle) {
                lines.push((line, p.warn));
            }
        }
    }
    for b in &review.baselines {
        if b.evidence.status != BaselineStatus::Matched {
            let line =
                i18n::repair_diag_baseline(&b.file_path, &format!("{:?}", b.evidence.status));
            if needle.is_empty() || line.to_ascii_lowercase().contains(needle) {
                lines.push((line, p.warn));
            }
        }
    }
    for w in review.warnings.iter().take(40) {
        let line = format!("[{}] {}: {}", w.category, w.file_path, w.detail);
        if needle.is_empty() || line.to_ascii_lowercase().contains(needle) {
            lines.push((line, p.text_muted));
        }
    }
    let shown = lines.len();
    if shown == 0 {
        return (content, 0);
    }
    content = content.child(
        text(i18n::repair_section_diagnostics())
            .font(KICKER)
            .color(p.text_subtle),
    );
    for (line, color) in lines {
        content = content.child(text(line).font(MICRO_MONO).color(color).w_full().wrap());
    }
    (content, shown)
}

fn loc_matches(
    c: &LocalizationConflict,
    mod_names: &BTreeMap<String, String>,
    needle: &str,
) -> bool {
    if needle.is_empty() {
        return true;
    }
    c.token.to_ascii_lowercase().contains(needle)
        || c.file_path.to_ascii_lowercase().contains(needle)
        || c.vanilla_value
            .as_deref()
            .is_some_and(|v| v.to_ascii_lowercase().contains(needle))
        || c.candidates.iter().any(|cand| {
            cand.value.to_ascii_lowercase().contains(needle)
                || cand.source_vpk.to_ascii_lowercase().contains(needle)
                || mod_names
                    .get(&cand.mod_id)
                    .is_some_and(|n| n.to_ascii_lowercase().contains(needle))
        })
}

fn data_matches(
    c: &CompiledDataConflict,
    mod_names: &BTreeMap<String, String>,
    needle: &str,
) -> bool {
    if needle.is_empty() {
        return true;
    }
    c.row_name.to_ascii_lowercase().contains(needle)
        || c.field_path.to_ascii_lowercase().contains(needle)
        || c.file_path.to_ascii_lowercase().contains(needle)
        || c.candidates.iter().any(|cand| {
            cand.source_vpk.to_ascii_lowercase().contains(needle)
                || mod_names
                    .get(&cand.mod_id)
                    .is_some_and(|n| n.to_ascii_lowercase().contains(needle))
        })
}

fn build_conflicts_sections<S: 'static>(
    state: &RepairState,
    review: &CombinedReview,
    locked: bool,
    p: &Palette,
    kit: &Kit,
    hooks: Hooks<S>,
) -> El {
    let needle = state.conflict_search.text.trim().to_ascii_lowercase();
    let f = state.conflict_filter;
    let mut content = col().w_full().pr(14.0).gap(12.0);
    let mut rendered_any = false;

    if matches!(f, ConflictFilter::All | ConflictFilter::Localization) {
        let loc_hits: Vec<&LocalizationConflict> = review
            .localization_conflicts
            .iter()
            .filter(|c| loc_matches(c, &review.mod_names, &needle))
            .collect();
        if !loc_hits.is_empty() {
            rendered_any = true;
            content = content.child(
                text(i18n::repair_section_loc_conflicts(loc_hits.len()))
                    .font(KICKER)
                    .color(p.text_subtle),
            );
            for c in loc_hits {
                content = content.child(loc_conflict_card(state, c, &review.mod_names, p, hooks));
            }
        }
    }

    if matches!(f, ConflictFilter::All | ConflictFilter::Data) {
        let data_hits: Vec<&CompiledDataConflict> = review
            .compiled_data_conflicts
            .iter()
            .filter(|c| data_matches(c, &review.mod_names, &needle))
            .collect();
        if !data_hits.is_empty() {
            rendered_any = true;
            content = content.child(
                text(i18n::repair_section_data_conflicts(data_hits.len()))
                    .font(KICKER)
                    .color(p.text_subtle),
            );
            for c in data_hits {
                content = content.child(data_conflict_card(state, c, &review.mod_names, p, hooks));
            }
        }
    }

    if matches!(f, ConflictFilter::All | ConflictFilter::Overlaps) {
        let ov_hits: Vec<&shiv_repair::FileOverlap> = review
            .file_overlaps
            .iter()
            .filter(|ov| {
                needle.is_empty()
                    || ov.path.to_ascii_lowercase().contains(&needle)
                    || ov.winner_name.to_ascii_lowercase().contains(&needle)
                    || ov
                        .shadowed
                        .iter()
                        .any(|s| s.name.to_ascii_lowercase().contains(&needle))
            })
            .collect();
        if !ov_hits.is_empty() {
            rendered_any = true;
            content = overlaps_section(content, &ov_hits, locked, p, kit, hooks);
        }
    }

    if matches!(f, ConflictFilter::All | ConflictFilter::Diagnostics) {
        let (next, shown) = diagnostics_section(content, review, &needle, p);
        content = next;
        if shown > 0 {
            rendered_any = true;
        }
    }

    if !rendered_any {
        if review.localization_conflicts.is_empty()
            && review.compiled_data_conflicts.is_empty()
            && review.file_overlaps.is_empty()
            && diag_count(review) == 0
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
        } else {
            content = content.child(
                el().w_full().py(24.0).center().child(
                    text(i18n::repair_conflicts_empty_filtered())
                        .font(type_::BODY)
                        .color(p.text_muted),
                ),
            );
        }
    }
    content
}

pub(super) fn conflicts_tab_view<S: 'static>(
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
                .gap(8.0)
                .radius(radius::MD)
                .continuous_corners()
                .fill(p.surface)
                .border(1.0, p.border)
                .child(
                    row()
                        .gap(8.0)
                        .center_y()
                        .child(icon(&icons::REPAIR, 15.0).color(p.accent))
                        .child(
                            text(i18n::repair_review_prompt())
                                .font(type_::BODY)
                                .color(p.text_muted)
                                .grow(1.0)
                                .min_w(0.0)
                                .wrap(),
                        ),
                ),
        );
    };

    col()
        .w_full()
        .grow(1.0)
        .shrink()
        .min_h(0.0)
        .gap(10.0)
        .child(toolbar)
        .child(conflict_filter_bar(state, review, p, kit, hooks.write))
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
                .child(build_conflicts_sections(
                    state, review, locked, p, kit, hooks,
                ))
                .scroll_bar_styled(ui_kit::scrollbar_style(p, kit)),
        )
}
