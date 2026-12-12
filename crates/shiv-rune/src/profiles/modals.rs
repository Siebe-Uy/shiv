//! Modals for Profiles: Create/Clone/Edit, Delete confirmation, Import (Bundle / Share / Detect),
//! and selective Share Code generation.

use rune::tok::{radius, type_};
use rune::{Cursor, El, ScrollSpec, col, el, icon, row, text};
use rune_kit::{
    Button, ButtonVariant, ControlSize, Kit, Progress, ScrollBar, SegmentedControl,
    State as KitState, Switch,
};
use shiv_app::format::fmt_bytes;

use super::share_worker::{
    copy_share_code, fetch_share_code, generate_share_output, load_modprofile_file,
    pick_modprofile_file, preset_label, run_share_import,
};
use super::worker::{
    delete_profile, load_detected_bundle, pick_interchange_bundle, run_bundle_import,
    scan_detected_managers, submit_edit_modal,
};
use super::{
    BundleDest, DeleteProfileModal, EditProfileModal, Hooks, ImportModal, ImportTab, ProfileModal,
    ProfilesState, ResolveStatus, ShareCodeModal, ShareFormat, ShareOutcome,
};
use crate::i18n;
use crate::icons;
use crate::mod_cards::selection_checkbox;
use crate::theme::Palette;
use crate::ui_kit::{self, KICKER, MICRO_MONO};

fn clone_source_picker<S: 'static>(
    state: &ProfilesState,
    selected_id: Option<&str>,
    p: &Palette,
    write: fn(&mut S) -> &mut ProfilesState,
) -> El {
    let mut list = col().w_full().gap(4.0);
    for entry in &state.rows {
        let id = entry.profile.id.clone();
        let active = selected_id == Some(id.as_str());
        let meta = i18n::profiles_mod_count(entry.summary.total_mods);
        list = list.child(
            row()
                .key(format!("clone-src-{id}"))
                .w_full()
                .px(10.0)
                .py(7.0)
                .gap(8.0)
                .center_y()
                .cursor(Cursor::Pointer)
                .radius(radius::SM)
                .fill(if active { p.accent_soft } else { p.sunken })
                .border(1.0, if active { p.accent } else { p.border })
                .hover_fill(if active { p.accent_soft } else { p.pill_hover })
                .child(
                    text(entry.profile.name.clone())
                        .font(type_::LABEL)
                        .color(if active { p.accent } else { p.text })
                        .grow(1.0)
                        .min_w(0.0)
                        .truncate(),
                )
                .child(text(meta).font(MICRO_MONO).color(p.text_subtle))
                .on_press(move |s: &mut S| {
                    if let Some(m) = write(s).edit_modal_mut() {
                        m.clone_from_id = Some(id.clone());
                    }
                }),
        );
    }
    col()
        .w_full()
        .gap(6.0)
        .child(
            text(i18n::profiles_create_clone_source())
                .font(KICKER)
                .color(p.text_subtle),
        )
        .child(
            col()
                .key("profile-clone-scroll")
                .w_full()
                .max_h(140.0)
                .scroll(ScrollSpec::default())
                .child(list.pr(8.0)),
        )
}

fn create_mode_controls<S: 'static>(
    state: &ProfilesState,
    modal: &EditProfileModal,
    p: &Palette,
    kit: &Kit,
    write: fn(&mut S) -> &mut ProfilesState,
) -> El {
    let labels = [
        i18n::profiles_create_mode_empty(),
        i18n::profiles_create_mode_clone(),
    ];
    let idx = usize::from(modal.clone_from_id.is_some());
    let default_clone = state
        .active_row()
        .or_else(|| state.rows.first())
        .map(|r| r.profile.id.clone());
    let mut section = col().w_full().gap(8.0).child(
        SegmentedControl::new(&labels, Some(idx))
            .fit()
            .on_pick(move |s: &mut S, i, _tx| {
                if let Some(m) = write(s).edit_modal_mut() {
                    m.clone_from_id = if i == 1 { default_clone.clone() } else { None };
                }
            })
            .build(kit),
    );
    if modal.clone_from_id.is_some() {
        section = section.child(clone_source_picker(
            state,
            modal.clone_from_id.as_deref(),
            p,
            write,
        ));
    }
    let switch_after = modal.switch_after;
    section.child(
        el().key("profile-create-switch").child(
            Switch::new(switch_after)
                .label(i18n::profiles_create_switch_after())
                .on_toggle(move |s: &mut S| {
                    if let Some(m) = write(s).edit_modal_mut() {
                        m.switch_after = !switch_after;
                    }
                })
                .build(kit),
        ),
    )
}

fn edit_modal_view<S: 'static>(
    state: &ProfilesState,
    modal: &EditProfileModal,
    locked: bool,
    p: &Palette,
    kit: &Kit,
    hooks: Hooks<S>,
) -> El {
    let write = hooks.write;
    let is_edit = modal.profile_id.is_some();
    let title = if is_edit {
        i18n::profiles_edit_modal_edit()
    } else {
        i18n::profiles_edit_modal_create()
    };
    let name_input = ui_kit::InputSpec::new_opt(
        "profile-edit-name",
        &modal.name_input,
        i18n::profiles_name_placeholder(),
        move |s: &mut S| write(s).edit_modal_mut().map(|m| &mut m.name_input),
    )
    .on_submit(move |s: &mut S, _| submit_edit_modal(s, hooks))
    .build(p, kit);
    let desc_input = ui_kit::InputSpec::new_opt(
        "profile-edit-desc",
        &modal.desc_input,
        i18n::profiles_description_placeholder(),
        move |s: &mut S| write(s).edit_modal_mut().map(|m| &mut m.desc_input),
    )
    .on_submit(move |s: &mut S, _| submit_edit_modal(s, hooks))
    .build(p, kit);

    let mut save_btn = Button::new(if is_edit {
        i18n::save_label()
    } else {
        i18n::profiles_create()
    })
    .variant(ButtonVariant::Submit)
    .control_size(ControlSize::Regular)
    .on_press(move |s: &mut S| submit_edit_modal(s, hooks));
    if locked {
        save_btn = save_btn.state(KitState::Disabled);
    }

    let mut card = col()
        .w_full()
        .gap(12.0)
        .child(text(title).font(KICKER).color(p.text_subtle))
        .child(name_input)
        .child(desc_input);
    if !is_edit && !state.rows.is_empty() {
        card = card.child(create_mode_controls(state, modal, p, kit, write));
    }
    if let Some(err) = &modal.error {
        card = card.child(text(err.clone()).font(type_::LABEL).color(p.danger).wrap());
    }
    card = card.child(ui_kit::modal_footer(vec![
        Button::new(i18n::cancel())
            .variant(ButtonVariant::Ghost)
            .control_size(ControlSize::Regular)
            .on_press(move |s: &mut S| write(s).close_modal())
            .build(kit),
        el().key("profile-edit-submit").child(save_btn.build(kit)),
    ]));

    ui_kit::modal_backdrop(
        "profile-edit-modal",
        ui_kit::DialogSize::Normal,
        p,
        card,
        Some(Box::new(move |s: &mut S| write(s).close_modal())),
    )
}

fn delete_modal_view<S: 'static>(
    modal: &DeleteProfileModal,
    locked: bool,
    p: &Palette,
    kit: &Kit,
    hooks: Hooks<S>,
) -> El {
    let write = hooks.write;
    let id = modal.id.clone();
    let name = modal.name.clone();
    let mut del_btn = Button::new(i18n::delete_label())
        .variant(ButtonVariant::Danger)
        .control_size(ControlSize::Regular)
        .on_press(move |s: &mut S| delete_profile(s, id.clone(), name.clone(), hooks));
    if locked {
        del_btn = del_btn.state(KitState::Disabled);
    }

    let card = col()
        .w_full()
        .gap(12.0)
        .child(
            text(i18n::profiles_delete_modal_title())
                .font(KICKER)
                .color(p.danger),
        )
        .child(
            text(i18n::profiles_delete_confirm(&modal.name))
                .font(type_::BODY)
                .color(p.text)
                .w_full()
                .wrap(),
        )
        .child(
            el().w_full()
                .padding(10.0)
                .radius(radius::SM)
                .fill(p.sunken)
                .border(1.0, p.border)
                .child(
                    text(i18n::profiles_delete_modal_meta(
                        modal.total_mods,
                        &fmt_bytes(modal.total_bytes),
                    ))
                    .font(MICRO_MONO)
                    .color(p.text_muted),
                ),
        )
        .child(ui_kit::modal_footer(vec![
            Button::new(i18n::cancel())
                .variant(ButtonVariant::Outline)
                .control_size(ControlSize::Regular)
                .on_press(move |s: &mut S| write(s).close_modal())
                .build(kit),
            el().key("profile-delete-confirm").child(del_btn.build(kit)),
        ]));

    ui_kit::modal_backdrop(
        "profile-delete-modal",
        ui_kit::DialogSize::Normal,
        p,
        card,
        Some(Box::new(move |s: &mut S| write(s).close_modal())),
    )
}

fn bundle_preview_card<S: 'static>(
    mut body: El,
    modal: &ImportModal,
    summary: &shiv_core::interchange::BundlePreview,
    p: &Palette,
    kit: &Kit,
    hooks: Hooks<S>,
) -> El {
    let write = hooks.write;
    let src = summary.profile_name.as_deref().unwrap_or("-");
    let mut info = col()
        .w_full()
        .padding(10.0)
        .gap(4.0)
        .radius(radius::SM)
        .fill(p.sunken)
        .border(1.0, p.border)
        .child(
            text(i18n::profiles_import_source_summary(
                if summary.manager.is_empty() {
                    "-"
                } else {
                    &summary.manager
                },
                src,
                summary.enabled_count,
                summary.mod_count,
            ))
            .font(type_::LABEL)
            .color(p.text)
            .wrap(),
        );
    if summary.profile_count > 0 || summary.crosshair_count > 0 {
        info = info.child(
            text(i18n::profiles_import_bundle_extras(
                summary.profile_count,
                summary.crosshair_count,
            ))
            .font(type_::LABEL)
            .color(p.text_muted),
        );
    }
    if let Some(path) = &modal.bundle_path {
        info = info.child(
            text(path.display().to_string())
                .font(MICRO_MONO)
                .color(p.text_subtle)
                .truncate(),
        );
    }
    body = body.child(info);
    if summary.crosshair_count > 0 {
        let apply_val = modal.apply.crosshair;
        body = body.child(
            el().key("prof-import-apply-crosshair").child(
                Switch::new(apply_val)
                    .label(i18n::profiles_import_bundle_apply_crosshair())
                    .on_toggle(move |s: &mut S| {
                        if let Some(m) = write(s).import_modal_mut() {
                            m.apply.crosshair = !apply_val;
                        }
                    })
                    .build(kit),
            ),
        );
    }
    body
}

fn import_bundle_body<S: 'static>(
    modal: &ImportModal,
    locked: bool,
    p: &Palette,
    kit: &Kit,
    hooks: Hooks<S>,
) -> El {
    let write = hooks.write;
    let mut pick_btn = Button::new(i18n::profiles_import_choose_folder())
        .variant(ButtonVariant::Outline)
        .control_size(ControlSize::Regular)
        .icon(&icons::FOLDER)
        .on_press(move |s: &mut S| pick_interchange_bundle(s, hooks));
    if locked {
        pick_btn = pick_btn.state(KitState::Disabled);
    }

    let mut body = col().w_full().gap(10.0).child(
        row().child(
            el().key("prof-import-pick-folder")
                .child(pick_btn.build(kit)),
        ),
    );
    if let Some(summary) = &modal.bundle_preview {
        body = bundle_preview_card(body, modal, summary, p, kit, hooks);
    }

    let dest_labels = [
        i18n::profiles_import_dest_new(),
        i18n::profiles_import_dest_active(),
    ];
    let dest_idx = usize::from(modal.bundle_dest == BundleDest::ActiveProfile);
    body = body.child(
        SegmentedControl::new(&dest_labels, Some(dest_idx))
            .fit()
            .on_pick(move |s: &mut S, i, _tx| {
                if let Some(m) = write(s).import_modal_mut() {
                    m.bundle_dest = if i == 0 {
                        BundleDest::NewProfile
                    } else {
                        BundleDest::ActiveProfile
                    };
                }
            })
            .build(kit),
    );

    if modal.bundle_dest == BundleDest::NewProfile {
        let name_in = ui_kit::InputSpec::new_opt(
            "prof-import-bundle-name",
            &modal.name_input,
            i18n::profiles_name_placeholder(),
            move |s: &mut S| write(s).import_modal_mut().map(|m| &mut m.name_input),
        )
        .build(p, kit);
        let desc_in = ui_kit::InputSpec::new_opt(
            "prof-import-bundle-desc",
            &modal.desc_input,
            i18n::profiles_description_placeholder(),
            move |s: &mut S| write(s).import_modal_mut().map(|m| &mut m.desc_input),
        )
        .build(p, kit);
        body = body.child(name_in).child(desc_in);
    }
    body
}

fn resolve_status_badge(status: ResolveStatus, p: &Palette) -> El {
    let (label, fill, border, fg) = match status {
        ResolveStatus::Exact => (
            i18n::profiles_import_status_exact(),
            p.ok_soft,
            p.ok.alpha(0.45),
            p.ok,
        ),
        ResolveStatus::Upgraded => (
            i18n::profiles_import_status_upgraded(),
            p.accent_soft,
            p.accent.alpha(0.45),
            p.accent,
        ),
        ResolveStatus::AlreadyInVault => (
            i18n::profiles_import_status_vault(),
            p.ok_soft,
            p.ok.alpha(0.45),
            p.ok,
        ),
        ResolveStatus::Unresolvable => (
            i18n::profiles_import_status_unresolvable(),
            p.warn_soft,
            p.warn.alpha(0.45),
            p.warn,
        ),
    };
    ui_kit::pill(label, fill, border, fg)
}

fn share_preview_extensions<S: 'static>(
    modal: &ImportModal,
    prev: &super::SharePreview,
    p: &Palette,
    kit: &Kit,
    write: fn(&mut S) -> &mut ProfilesState,
    mut out: El,
) -> El {
    if let Some(gi) = &prev.gameinfo {
        let val = modal.apply.gameinfo;
        out = out.child(
            el().key("prof-share-apply-gameinfo").child(
                Switch::new(val)
                    .label(i18n::profiles_import_apply_gameinfo(preset_label(
                        gi.preset,
                    )))
                    .on_toggle(move |s: &mut S| {
                        if let Some(m) = write(s).import_modal_mut() {
                            m.apply.gameinfo = !val;
                        }
                    })
                    .build(kit),
            ),
        );
    }
    if prev.crosshair.is_some() {
        let val = modal.apply.crosshair;
        out = out.child(
            el().key("prof-share-apply-crosshair").child(
                Switch::new(val)
                    .label(i18n::profiles_import_apply_crosshair())
                    .on_toggle(move |s: &mut S| {
                        if let Some(m) = write(s).import_modal_mut() {
                            m.apply.crosshair = !val;
                        }
                    })
                    .build(kit),
            ),
        );
    }
    if !prev.autoexec_commands.is_empty() {
        let mut cmds = col().w_full().gap(2.0);
        for cmd in &prev.autoexec_commands {
            cmds = cmds.child(
                text(cmd.clone())
                    .font(MICRO_MONO)
                    .color(p.text_muted)
                    .w_full()
                    .truncate(),
            );
        }
        let val = modal.apply.autoexec;
        let autoexec_box = col()
            .w_full()
            .padding(10.0)
            .gap(6.0)
            .radius(radius::SM)
            .fill(p.sunken)
            .border(1.0, p.warn.alpha(0.4))
            .child(
                text(i18n::profiles_import_autoexec_title())
                    .font(KICKER)
                    .color(p.warn),
            )
            .child(
                col()
                    .key("prof-share-autoexec-scroll")
                    .w_full()
                    .max_h(80.0)
                    .scroll(ScrollSpec::default())
                    .child(cmds.pr(8.0))
                    .scroll_bar_styled(ui_kit::scrollbar_style(p, kit)),
            )
            .child(
                el().key("prof-share-apply-autoexec").child(
                    Switch::new(val)
                        .label(i18n::profiles_import_apply_autoexec(
                            prev.autoexec_commands.len(),
                        ))
                        .on_toggle(move |s: &mut S| {
                            if let Some(m) = write(s).import_modal_mut() {
                                m.apply.autoexec = !val;
                            }
                        })
                        .build(kit),
                ),
            );
        out = out.child(autoexec_box);
    }
    out
}

fn share_preview_panel<S: 'static>(
    modal: &ImportModal,
    prev: &super::SharePreview,
    p: &Palette,
    kit: &Kit,
    write: fn(&mut S) -> &mut ProfilesState,
) -> El {
    let mut items_list = col().w_full().gap(4.0);
    for (idx, item) in prev.entries.iter().enumerate() {
        let name_color = if item.status == ResolveStatus::Unresolvable {
            p.text_subtle
        } else {
            p.text
        };
        let mut item_row = row()
            .key(format!("prof-share-prev-{idx}"))
            .w_full()
            .gap(8.0)
            .center_y()
            .child(resolve_status_badge(item.status, p))
            .child(
                text(item.display_name.clone())
                    .font(type_::LABEL)
                    .color(name_color)
                    .grow(1.0)
                    .min_w(0.0)
                    .truncate(),
            );
        if let Some(lbl) = &item.file_label {
            item_row = item_row.child(text(lbl.clone()).font(MICRO_MONO).color(p.text_subtle));
        }
        items_list = items_list.child(item_row);
    }

    let mut preview_box = col()
        .w_full()
        .padding(10.0)
        .gap(8.0)
        .radius(radius::SM)
        .fill(p.sunken)
        .border(1.0, p.border)
        .child(
            text(i18n::profiles_import_preview_counts(
                &prev.schema_version,
                prev.download_count(),
                prev.vault_count(),
                prev.unresolvable_count(),
            ))
            .font(type_::LABEL)
            .color(p.text)
            .wrap(),
        );
    if !prev.entries.is_empty() {
        preview_box = preview_box.child(
            col()
                .key("prof-share-preview-scroll")
                .w_full()
                .max_h(160.0)
                .scroll(ScrollSpec::default())
                .child(items_list.pr(10.0))
                .scroll_bar_styled(ui_kit::scrollbar_style(p, kit)),
        );
    }

    let out = share_preview_extensions(
        modal,
        prev,
        p,
        kit,
        write,
        col().w_full().gap(10.0).child(preview_box),
    );
    let name_in = ui_kit::InputSpec::new_opt(
        "prof-import-share-name",
        &modal.name_input,
        i18n::profiles_name_placeholder(),
        move |s: &mut S| write(s).import_modal_mut().map(|m| &mut m.name_input),
    )
    .build(p, kit);
    let desc_in = ui_kit::InputSpec::new_opt(
        "prof-import-share-desc",
        &modal.desc_input,
        i18n::profiles_description_placeholder(),
        move |s: &mut S| write(s).import_modal_mut().map(|m| &mut m.desc_input),
    )
    .build(p, kit);
    out.child(name_in).child(desc_in)
}

fn import_share_body<S: 'static>(
    modal: &ImportModal,
    locked: bool,
    p: &Palette,
    kit: &Kit,
    hooks: Hooks<S>,
) -> El {
    let write = hooks.write;
    let code_in = ui_kit::InputSpec::new_opt(
        "prof-import-share-code",
        &modal.share_code_input,
        i18n::profiles_share_code_placeholder(),
        move |s: &mut S| write(s).import_modal_mut().map(|m| &mut m.share_code_input),
    )
    .clear_button(true)
    .on_clear(move |s: &mut S, _| {
        if let Some(m) = write(s).import_modal_mut() {
            m.share_code_input.text.clear();
        }
    })
    .on_submit(move |s: &mut S, _| fetch_share_code(s, hooks))
    .build(p, kit);

    let mut fetch_btn = Button::new(if modal.busy && modal.progress.is_none() {
        i18n::profiles_share_fetching()
    } else {
        i18n::profiles_share_fetch()
    })
    .variant(ButtonVariant::Outline)
    .control_size(ControlSize::Regular)
    .on_press(move |s: &mut S| fetch_share_code(s, hooks));
    let mut pick_file_btn = Button::new(i18n::profiles_import_choose_file())
        .variant(ButtonVariant::Outline)
        .control_size(ControlSize::Regular)
        .icon(&icons::FOLDER)
        .on_press(move |s: &mut S| pick_modprofile_file(s, hooks));
    if locked {
        fetch_btn = fetch_btn.state(KitState::Disabled);
        pick_file_btn = pick_file_btn.state(KitState::Disabled);
    }

    let mut body = col()
        .w_full()
        .gap(10.0)
        .child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .child(el().grow(1.0).min_w(0.0).child(code_in))
                .child(
                    el().key("prof-import-fetch-share")
                        .child(fetch_btn.build(kit)),
                ),
        )
        .child(
            row().child(
                el().key("prof-import-pick-modprofile")
                    .child(pick_file_btn.build(kit)),
            ),
        );

    if let Some(prev) = &modal.share_preview {
        body = body.child(share_preview_panel(modal, prev, p, kit, write));
    }

    if let Some((done, total, current)) = &modal.progress {
        let frac = share_progress_frac(*done, *total);
        body = body
            .child(
                text(i18n::profiles_share_progress(*done, *total, current))
                    .font(type_::LABEL)
                    .color(p.accent),
            )
            .child(el().w_full().child(Progress::new(frac).build(kit)));
    }
    body
}

#[allow(
    clippy::cast_precision_loss,
    reason = "progress bar ratio only needs approximate f32 fraction"
)]
fn share_progress_frac(done: usize, total: usize) -> Option<f32> {
    (total > 0).then(|| (done as f32 / total as f32).clamp(0.0, 1.0))
}

fn import_detect_body<S: 'static>(
    modal: &ImportModal,
    locked: bool,
    p: &Palette,
    kit: &Kit,
    hooks: Hooks<S>,
) -> El {
    let mut scan_btn = Button::new(if modal.busy {
        i18n::profiles_detect_scanning()
    } else {
        i18n::profiles_detect_rescan()
    })
    .variant(ButtonVariant::Outline)
    .control_size(ControlSize::Regular)
    .on_press(move |s: &mut S| scan_detected_managers(s, hooks));
    if locked {
        scan_btn = scan_btn.state(KitState::Disabled);
    }

    let mut body = col()
        .w_full()
        .gap(10.0)
        .child(row().child(el().key("prof-detect-scan").child(scan_btn.build(kit))));

    if modal.detect_ran && modal.detected_managers.is_empty() {
        return body.child(
            text(i18n::profiles_detect_empty())
                .font(type_::LABEL)
                .color(p.text_muted)
                .wrap(),
        );
    }

    for (idx, mgr) in modal.detected_managers.iter().enumerate() {
        let mut card = col()
            .w_full()
            .padding(10.0)
            .gap(6.0)
            .radius(radius::SM)
            .fill(p.sunken)
            .border(1.0, p.border)
            .child(text(mgr.name).font(type_::LABEL).color(p.text))
            .child(
                text(mgr.root.display().to_string())
                    .font(MICRO_MONO)
                    .color(p.text_subtle)
                    .truncate(),
            )
            .child(
                text(i18n::profiles_detect_summary(
                    mgr.bundle_paths.len(),
                    mgr.modprofile_paths.len(),
                    mgr.mod_count,
                ))
                .font(type_::LABEL)
                .color(p.text_muted),
            );
        let mut actions = row().w_full().gap(6.0).wrap();
        for (b_idx, bundle) in mgr.bundle_paths.iter().take(4).enumerate() {
            let bundle_clone = bundle.clone();
            let mut bbtn = Button::new(i18n::profiles_detect_import_bundle())
                .variant(ButtonVariant::Outline)
                .control_size(ControlSize::Small)
                .on_press(move |s: &mut S| load_detected_bundle(s, bundle_clone.clone(), hooks));
            if locked {
                bbtn = bbtn.state(KitState::Disabled);
            }
            actions = actions.child(
                el().key(format!("prof-detect-bundle-{idx}-{b_idx}"))
                    .child(bbtn.build(kit)),
            );
        }
        for (mp_idx, mp) in mgr.modprofile_paths.iter().take(4).enumerate() {
            let mp_clone = mp.clone();
            let mp_name = mp.file_stem().map_or_else(
                || "profile".to_owned(),
                |s| s.to_string_lossy().into_owned(),
            );
            let mut mbtn = Button::new(i18n::profiles_detect_load_profile(&mp_name))
                .variant(ButtonVariant::Outline)
                .control_size(ControlSize::Small)
                .on_press(move |s: &mut S| load_modprofile_file(s, mp_clone.clone(), hooks));
            if locked {
                mbtn = mbtn.state(KitState::Disabled);
            }
            actions = actions.child(
                el().key(format!("prof-detect-mp-{idx}-{mp_idx}"))
                    .child(mbtn.build(kit)),
            );
        }
        card = card.child(actions);
        body = body.child(card);
    }
    body
}

fn import_modal_footer<S: 'static>(
    modal: &ImportModal,
    locked: bool,
    kit: &Kit,
    hooks: Hooks<S>,
) -> El {
    let write = hooks.write;
    let mut footer_btns = vec![
        Button::new(i18n::cancel())
            .variant(ButtonVariant::Ghost)
            .control_size(ControlSize::Regular)
            .on_press(move |s: &mut S| write(s).close_modals())
            .build(kit),
    ];
    match modal.tab {
        ImportTab::Bundle => {
            let mut btn = Button::new(i18n::profiles_import_run())
                .variant(ButtonVariant::Submit)
                .control_size(ControlSize::Regular)
                .on_press(move |s: &mut S| run_bundle_import(s, hooks));
            if locked || modal.bundle_path.is_none() {
                btn = btn.state(KitState::Disabled);
            }
            footer_btns.push(el().key("prof-import-submit").child(btn.build(kit)));
        }
        ImportTab::ShareCode => {
            if let Some(prev) = &modal.share_preview {
                let dl_count = prev.download_count();
                let label = if dl_count > 0 {
                    i18n::profiles_share_download_import(dl_count)
                } else {
                    i18n::profiles_import_submit().to_owned()
                };
                let mut btn = Button::new(label)
                    .variant(ButtonVariant::Submit)
                    .control_size(ControlSize::Regular)
                    .on_press(move |s: &mut S| run_share_import(s, hooks));
                let can_import = prev.importable_count() > 0
                    || prev.has_opted_in_extensions(
                        modal.apply.gameinfo,
                        modal.apply.crosshair,
                        modal.apply.autoexec,
                    );
                if locked || !can_import {
                    btn = btn.state(KitState::Disabled);
                }
                footer_btns.push(el().key("prof-share-import-submit").child(btn.build(kit)));
            }
        }
        ImportTab::Detect => {}
    }
    ui_kit::modal_footer(footer_btns)
}

fn import_modal_view<S: 'static>(
    modal: &ImportModal,
    game_running: bool,
    p: &Palette,
    kit: &Kit,
    hooks: Hooks<S>,
) -> El {
    let write = hooks.write;
    let locked = modal.busy || game_running;

    let tabs = [
        i18n::profiles_import_tab_bundle(),
        i18n::profiles_import_tab_share(),
        i18n::profiles_import_tab_detect(),
    ];
    let tab_idx = match modal.tab {
        ImportTab::Bundle => 0,
        ImportTab::ShareCode => 1,
        ImportTab::Detect => 2,
    };
    let switcher = SegmentedControl::new(&tabs, Some(tab_idx))
        .fit()
        .on_pick(move |s: &mut S, i, _tx| {
            let mut scan = false;
            if let Some(m) = write(s).import_modal_mut()
                && !m.busy
            {
                m.tab = match i {
                    0 => ImportTab::Bundle,
                    1 => ImportTab::ShareCode,
                    _ => {
                        scan = !m.detect_ran;
                        ImportTab::Detect
                    }
                };
                m.error = None;
            }
            if scan {
                scan_detected_managers(s, hooks);
            }
        })
        .build(kit);

    let body = match modal.tab {
        ImportTab::Bundle => import_bundle_body(modal, locked, p, kit, hooks),
        ImportTab::ShareCode => import_share_body(modal, locked, p, kit, hooks),
        ImportTab::Detect => import_detect_body(modal, locked, p, kit, hooks),
    };

    let mut card = col()
        .w_full()
        .gap(12.0)
        .child(
            text(i18n::profiles_import_title())
                .font(KICKER)
                .color(p.text_subtle),
        )
        .child(switcher)
        .child(body);
    if let Some(err) = &modal.error {
        card = card.child(text(err.clone()).font(type_::LABEL).color(p.danger).wrap());
    }
    card = card.child(import_modal_footer(modal, locked, kit, hooks));

    ui_kit::modal_backdrop(
        "profile-import-modal",
        ui_kit::DialogSize::Large,
        p,
        card,
        Some(Box::new(move |s: &mut S| {
            if !write(s).import_modal().is_some_and(|m| m.busy) {
                write(s).close_modals();
            }
        })),
    )
}

fn share_excluded_box(excluded: &[String], p: &Palette, kit: &Kit) -> El {
    let mut items = col().w_full().gap(2.0);
    for name in excluded {
        items = items.child(
            text(name.clone())
                .font(MICRO_MONO)
                .color(p.text_muted)
                .truncate(),
        );
    }
    col()
        .w_full()
        .padding(10.0)
        .gap(4.0)
        .radius(radius::SM)
        .fill(p.sunken)
        .border(1.0, p.border)
        .child(
            text(i18n::profiles_share_excluded(excluded.len()))
                .font(type_::LABEL)
                .color(p.warn)
                .w_full()
                .wrap(),
        )
        .child(
            col()
                .key("prof-share-excl-scroll")
                .w_full()
                .max_h(96.0)
                .scroll(ScrollSpec::default())
                .child(items.pr(8.0))
                .scroll_bar_styled(ui_kit::scrollbar_style(p, kit)),
        )
}

fn share_checklist<S: 'static>(
    modal: &ShareCodeModal,
    p: &Palette,
    kit: &Kit,
    write: fn(&mut S) -> &mut ProfilesState,
) -> El {
    let mut list = col().w_full().gap(3.0);
    for (idx, item) in modal.shareable_items.iter().enumerate() {
        let checked = modal.selected_indices.contains(&idx);
        let name_lbl = item.name.clone();
        list = list.child(
            row()
                .key(format!("share-item-{idx}"))
                .w_full()
                .px(6.0)
                .py(4.0)
                .gap(8.0)
                .center_y()
                .radius(radius::SM)
                .fill(if checked { p.accent_soft } else { p.surface })
                .cursor(Cursor::Pointer)
                .child(selection_checkbox(
                    format!("share-chk-{idx}"),
                    checked,
                    name_lbl.clone(),
                    false,
                    p,
                    move |s: &mut S| {
                        if let Some(m) = write(s).share_modal_mut()
                            && !m.busy
                        {
                            m.toggle_item(idx);
                        }
                    },
                ))
                .child(
                    text(name_lbl)
                        .font(type_::LABEL)
                        .color(if checked { p.text } else { p.text_muted })
                        .grow(1.0)
                        .min_w(0.0)
                        .truncate(),
                )
                .on_press(move |s: &mut S| {
                    if let Some(m) = write(s).share_modal_mut()
                        && !m.busy
                    {
                        m.toggle_item(idx);
                    }
                }),
        );
    }

    col()
        .w_full()
        .padding(8.0)
        .gap(6.0)
        .radius(radius::SM)
        .fill(p.sunken)
        .border(1.0, p.border)
        .child(
            text(i18n::profiles_share_selected_count(
                modal.selected_indices.len(),
                modal.shareable_items.len(),
            ))
            .font(type_::LABEL)
            .color(p.ok),
        )
        .child(
            col()
                .key("prof-share-list-scroll")
                .w_full()
                .max_h(160.0)
                .scroll(ScrollSpec::default())
                .child(list.pr(8.0))
                .scroll_bar_styled(ui_kit::scrollbar_style(p, kit)),
        )
}

fn share_outcome_view<S: 'static>(
    outcome: &ShareOutcome,
    copied: bool,
    p: &Palette,
    kit: &Kit,
    hooks: Hooks<S>,
) -> El {
    match outcome {
        ShareOutcome::Mp1Code { code, char_count } => {
            let discord_ok = *char_count <= 2000;
            let discord_badge = ui_kit::pill(
                &if discord_ok {
                    i18n::profiles_share_discord_ready(*char_count)
                } else {
                    i18n::profiles_share_discord_over(*char_count)
                },
                if discord_ok { p.ok_soft } else { p.warn_soft },
                if discord_ok {
                    p.ok.alpha(0.45)
                } else {
                    p.warn.alpha(0.45)
                },
                if discord_ok { p.ok } else { p.warn },
            );
            col()
                .w_full()
                .padding(10.0)
                .gap(8.0)
                .radius(radius::SM)
                .fill(p.ok_soft)
                .border(1.0, p.ok.alpha(0.45))
                .child(
                    row()
                        .w_full()
                        .gap(8.0)
                        .center_y()
                        .child(discord_badge)
                        .child(el().grow(1.0))
                        .child(
                            Button::new(if copied {
                                i18n::profiles_share_copied()
                            } else {
                                i18n::profiles_share_copy()
                            })
                            .variant(ButtonVariant::Outline)
                            .control_size(ControlSize::Small)
                            .icon(if copied { &icons::CHECK } else { &icons::COPY })
                            .on_press(move |s: &mut S| copy_share_code(s, hooks))
                            .build(kit),
                        ),
                )
                .child(
                    text(code.clone())
                        .font(MICRO_MONO)
                        .color(p.text)
                        .w_full()
                        .truncate(),
                )
        }
        ShareOutcome::ModProfileSaved { path } => row()
            .w_full()
            .padding(10.0)
            .gap(8.0)
            .center_y()
            .radius(radius::SM)
            .fill(p.ok_soft)
            .border(1.0, p.ok.alpha(0.45))
            .child(icon(&icons::CHECK, 14.0).color(p.ok))
            .child(
                text(i18n::profiles_share_file_saved(&path.display().to_string()))
                    .font(MICRO_MONO)
                    .color(p.ok)
                    .grow(1.0)
                    .min_w(0.0)
                    .wrap(),
            ),
        ShareOutcome::DmmCode { code } => row()
            .w_full()
            .padding(10.0)
            .gap(8.0)
            .center_y()
            .radius(radius::SM)
            .fill(p.ok_soft)
            .border(1.0, p.ok.alpha(0.45))
            .child(
                text(i18n::profiles_share_code_ready(code))
                    .font(MICRO_MONO)
                    .color(p.ok)
                    .grow(1.0)
                    .min_w(0.0),
            )
            .child(
                Button::new(if copied {
                    i18n::profiles_share_copied()
                } else {
                    i18n::profiles_share_copy()
                })
                .variant(ButtonVariant::Outline)
                .control_size(ControlSize::Small)
                .icon(if copied { &icons::CHECK } else { &icons::COPY })
                .on_press(move |s: &mut S| copy_share_code(s, hooks))
                .build(kit),
            ),
    }
}

fn share_modal_toggles<S: 'static>(
    modal: &ShareCodeModal,
    kit: &Kit,
    write: fn(&mut S) -> &mut ProfilesState,
    card: El,
) -> El {
    let inc_gi = modal.include.gameinfo;
    let inc_xh = modal.include.crosshair;
    card.child(
        el().key("prof-share-inc-gameinfo").child(
            Switch::new(inc_gi)
                .label(i18n::profiles_share_include_gameinfo())
                .on_toggle(move |s: &mut S| {
                    if let Some(m) = write(s).share_modal_mut()
                        && !m.busy
                    {
                        m.include.gameinfo = !inc_gi;
                        m.outcome = None;
                        m.copied = false;
                        m.error = None;
                    }
                })
                .build(kit),
        ),
    )
    .child(
        el().key("prof-share-inc-crosshair").child(
            Switch::new(inc_xh)
                .label(i18n::profiles_share_include_crosshair())
                .on_toggle(move |s: &mut S| {
                    if let Some(m) = write(s).share_modal_mut()
                        && !m.busy
                    {
                        m.include.crosshair = !inc_xh;
                        m.outcome = None;
                        m.copied = false;
                        m.error = None;
                    }
                })
                .build(kit),
        ),
    )
}

fn share_modal_footer<S: 'static>(modal: &ShareCodeModal, kit: &Kit, hooks: Hooks<S>) -> El {
    let write = hooks.write;
    let mut actions = vec![
        Button::new(i18n::close_label())
            .variant(ButtonVariant::Ghost)
            .control_size(ControlSize::Regular)
            .on_press(move |s: &mut S| write(s).close_modal())
            .build(kit),
    ];
    let has_portable_content =
        !modal.selected_indices.is_empty() || modal.include.gameinfo || modal.include.crosshair;
    match modal.format {
        ShareFormat::Mp1Code => {
            if modal.outcome.is_none() {
                let mut gen_btn = Button::new(if modal.busy {
                    i18n::profiles_share_generating()
                } else {
                    i18n::profiles_share_generate()
                })
                .variant(ButtonVariant::Submit)
                .control_size(ControlSize::Regular)
                .icon(&icons::SHARE)
                .on_press(move |s: &mut S| generate_share_output(s, hooks));
                if modal.busy || !has_portable_content {
                    gen_btn = gen_btn.state(KitState::Disabled);
                }
                actions.push(el().key("prof-share-generate").child(gen_btn.build(kit)));
            }
        }
        ShareFormat::ModProfileFile => {
            let mut save_btn = Button::new(if modal.busy {
                i18n::profiles_share_saving()
            } else {
                i18n::profiles_share_save_file()
            })
            .variant(ButtonVariant::Submit)
            .control_size(ControlSize::Regular)
            .icon(&icons::IMPORT)
            .on_press(move |s: &mut S| generate_share_output(s, hooks));
            if modal.busy || !has_portable_content {
                save_btn = save_btn.state(KitState::Disabled);
            }
            actions.push(el().key("prof-share-save-file").child(save_btn.build(kit)));
        }
        ShareFormat::DmmHosted => {
            if modal.outcome.is_none() {
                let mut gen_btn = Button::new(if modal.busy {
                    i18n::profiles_share_generating()
                } else {
                    i18n::profiles_share_upload_dmm()
                })
                .variant(ButtonVariant::Submit)
                .control_size(ControlSize::Regular)
                .icon(&icons::SHARE)
                .on_press(move |s: &mut S| generate_share_output(s, hooks));
                if modal.busy || modal.selected_indices.is_empty() {
                    gen_btn = gen_btn.state(KitState::Disabled);
                }
                actions.push(el().key("prof-share-upload-dmm").child(gen_btn.build(kit)));
            }
        }
    }
    ui_kit::modal_footer(actions)
}

fn share_modal_view<S: 'static>(
    modal: &ShareCodeModal,
    p: &Palette,
    kit: &Kit,
    hooks: Hooks<S>,
) -> El {
    let write = hooks.write;
    let formats = [
        i18n::profiles_share_format_mp1(),
        i18n::profiles_share_format_file(),
        i18n::profiles_share_format_dmm(),
    ];
    let format_idx = match modal.format {
        ShareFormat::Mp1Code => 0,
        ShareFormat::ModProfileFile => 1,
        ShareFormat::DmmHosted => 2,
    };
    let format_switcher = SegmentedControl::new(&formats, Some(format_idx))
        .fit()
        .on_pick(move |s: &mut S, i, _tx| {
            let mut auto_gen = false;
            if let Some(m) = write(s).share_modal_mut()
                && !m.busy
            {
                m.format = match i {
                    0 => {
                        auto_gen = true;
                        ShareFormat::Mp1Code
                    }
                    1 => ShareFormat::ModProfileFile,
                    _ => ShareFormat::DmmHosted,
                };
                m.outcome = None;
                m.copied = false;
                m.error = None;
            }
            if auto_gen {
                generate_share_output(s, hooks);
            }
        })
        .build(kit);

    let mut card = col()
        .w_full()
        .gap(12.0)
        .child(
            text(i18n::profiles_share_modal_title())
                .font(KICKER)
                .color(p.text_subtle),
        )
        .child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .child(icon(&icons::SHARE, 15.0).color(p.accent))
                .child(
                    text(modal.profile_name.clone())
                        .font(ui_kit::CARD_TITLE)
                        .color(p.text),
                ),
        )
        .child(format_switcher);

    if modal.shareable_items.is_empty() {
        card = card.child(
            text(i18n::profiles_share_none_eligible())
                .font(type_::LABEL)
                .color(p.warn)
                .w_full()
                .wrap(),
        );
    } else {
        card = card.child(share_checklist(modal, p, kit, write));
    }

    if !modal.excluded_names.is_empty() {
        card = card.child(share_excluded_box(&modal.excluded_names, p, kit));
    }

    if modal.format != ShareFormat::DmmHosted {
        card = share_modal_toggles(modal, kit, write, card);
    }

    if let Some(outcome) = &modal.outcome {
        card = card.child(share_outcome_view(outcome, modal.copied, p, kit, hooks));
    }

    if let Some(err) = &modal.error {
        card = card.child(text(err.clone()).font(type_::LABEL).color(p.danger).wrap());
    }

    card = card.child(share_modal_footer(modal, kit, hooks));

    ui_kit::modal_backdrop(
        "profile-share-modal",
        ui_kit::DialogSize::Large,
        p,
        card,
        Some(Box::new(move |s: &mut S| write(s).close_modal())),
    )
}

/// Renders active Profiles modal (`Create`/`Edit`, `Delete`, `Import`, or `Share Code`) if open.
pub(crate) fn modal_view<S: 'static>(
    state: &ProfilesState,
    game_running: bool,
    p: &Palette,
    kit: &Kit,
    hooks: Hooks<S>,
) -> Option<El> {
    let locked = state.availability.is_busy() || game_running;
    match state.modal.as_deref()? {
        ProfileModal::Edit(m) => Some(edit_modal_view(state, m, locked, p, kit, hooks)),
        ProfileModal::Delete(m) => Some(delete_modal_view(m, locked, p, kit, hooks)),
        ProfileModal::Import(m) => Some(import_modal_view(m, game_running, p, kit, hooks)),
        ProfileModal::Share(m) => Some(share_modal_view(m, p, kit, hooks)),
    }
}
