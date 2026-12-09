//! Mod Profiles views: page, expandable profile cards, Sidebar/TopBar quick-switchers,
//! and Create/Edit, Import (Interchange / DMM Share Code), and Share Code modals.

use rune::tok::{radius, type_};
use rune::{Cursor, El, ScrollSpec, col, el, icon, row, spacer, text};
use rune_kit::{
    Button, ButtonVariant, ControlSize, Kit, Progress, ScrollBar, SegmentedControl,
    State as KitState, Switch,
};
use shiv_app::format::fmt_bytes;

use super::worker::{
    copy_share_code, delete_profile, duplicate_profile, enable_profiles, export_profile_bundle,
    fetch_share_code, generate_share_code, load_detected_bundle, load_modprofile_file,
    open_profile_folder, pick_interchange_bundle, refresh, run_bundle_import, run_share_import,
    scan_detected_managers, submit_edit_modal, switch_profile,
};
use super::{
    BundleDest, Hooks, ImportModal, ImportTab, ProfileRow, ProfilesState, ShareCodeModal,
    short_date,
};
use crate::i18n;
use crate::icons;
use crate::theme::Palette;
use crate::ui_kit::{self, KICKER, MICRO_MONO, Tone};

fn profile_meta_line(row_data: &ProfileRow) -> String {
    let counts = i18n::profiles_enabled_of_total(
        row_data.summary.enabled_mods,
        row_data.summary.total_mods,
        &fmt_bytes(row_data.summary.total_bytes),
    );
    let mut parts = vec![counts];
    if let Some(used) = short_date(row_data.profile.last_used.as_deref()) {
        parts.push(i18n::profiles_last_used_date(used));
    } else if let Some(created) = short_date(row_data.profile.created_at.as_deref()) {
        parts.push(i18n::profiles_created_date(created));
    }
    parts.join("  ·  ")
}

fn header_actions<S: 'static>(
    state: &ProfilesState,
    locked: bool,
    kit: &Kit,
    hooks: Hooks<S>,
) -> El {
    let write = hooks.write;
    let mut r = row().gap(8.0).center_y();
    if state.set_up {
        let mut import_btn = Button::new(i18n::profiles_import_btn())
            .variant(ButtonVariant::Outline)
            .control_size(ControlSize::Regular)
            .icon(&icons::IMPORT)
            .on_press(move |s: &mut S| write(s).open_import_modal());
        let mut sync_btn = Button::new(i18n::profiles_sync())
            .variant(ButtonVariant::Ghost)
            .control_size(ControlSize::Regular)
            .icon(&icons::REFRESH)
            .on_press(move |s: &mut S| {
                write(s).busy = true;
                refresh(s, true, hooks);
            });
        let mut create_btn = Button::new(i18n::profiles_new_profile())
            .variant(ButtonVariant::Submit)
            .control_size(ControlSize::Regular)
            .on_press(move |s: &mut S| write(s).open_create_modal());
        if locked {
            import_btn = import_btn.state(KitState::Disabled);
            sync_btn = sync_btn.state(KitState::Disabled);
            create_btn = create_btn.state(KitState::Disabled);
        }
        r = r
            .child(el().key("profiles-import-btn").child(import_btn.build(kit)))
            .child(el().key("profiles-sync-btn").child(sync_btn.build(kit)))
            .child(el().key("profiles-create-btn").child(create_btn.build(kit)));
    }
    r
}

fn enable_card<S: 'static>(locked: bool, p: &Palette, kit: &Kit, hooks: Hooks<S>) -> El {
    let mut btn = Button::new(i18n::profiles_turn_on())
        .variant(ButtonVariant::Submit)
        .control_size(ControlSize::Regular)
        .on_press(move |s: &mut S| enable_profiles(s, hooks));
    if locked {
        btn = btn.state(KitState::Disabled);
    }
    col()
        .w_full()
        .padding(18.0)
        .gap(10.0)
        .radius(radius::MD)
        .fill(p.surface)
        .border(1.0, p.border)
        .child(
            text(i18n::profiles_enable_kicker())
                .font(KICKER)
                .color(p.text_subtle),
        )
        .child(
            text(i18n::profiles_enable_body())
                .font(type_::BODY)
                .color(p.text)
                .w_full()
                .wrap(),
        )
        .child(row().child(el().key("profiles-enable-btn").child(btn.build(kit))))
}

fn action_btn<S: 'static>(
    key: String,
    label: &str,
    variant: ButtonVariant,
    locked: bool,
    kit: &Kit,
    on_press: impl Fn(&mut S) + 'static,
) -> El {
    let mut b = Button::new(label)
        .variant(variant)
        .control_size(ControlSize::Small)
        .on_press(on_press);
    if locked {
        b = b.state(KitState::Disabled);
    }
    el().key(key).child(b.build(kit))
}

fn mods_drawer(entry: &ProfileRow, p: &Palette) -> El {
    let mut drawer = col()
        .w_full()
        .mt(4.0)
        .padding(10.0)
        .gap(6.0)
        .radius(radius::SM)
        .fill(p.sunken)
        .border(1.0, p.border);
    if entry.summary.mods.is_empty() {
        return drawer.child(
            text(i18n::profiles_no_mods())
                .font(type_::LABEL)
                .color(p.text_subtle),
        );
    }
    for (idx, m) in entry.summary.mods.iter().enumerate() {
        let rank = format!("#{}", idx + 1);
        let pak_pill = m
            .pak_numbers
            .first()
            .map(|pak| i18n::profiles_mod_pak(*pak));
        let mut line = row()
            .w_full()
            .gap(8.0)
            .center_y()
            .child(text(rank).font(MICRO_MONO).color(p.text_subtle))
            .child(if m.enabled {
                ui_kit::pill(
                    i18n::profiles_mod_enabled(),
                    p.ok_soft,
                    p.ok.alpha(0.4),
                    p.ok,
                )
            } else {
                ui_kit::pill(
                    i18n::profiles_mod_disabled(),
                    p.pill,
                    p.border,
                    p.text_subtle,
                )
            })
            .child(
                text(m.name.clone())
                    .font(type_::LABEL)
                    .color(if m.enabled { p.text } else { p.text_muted })
                    .grow(1.0)
                    .min_w(0.0)
                    .shrink()
                    .truncate(),
            );
        if let Some(ver) = &m.version {
            line = line.child(text(ver.clone()).font(MICRO_MONO).color(p.text_subtle));
        }
        if let Some(pak_label) = pak_pill {
            line = line.child(ui_kit::pill(&pak_label, p.pill, p.border, p.text_muted));
        }
        line = line.child(
            text(fmt_bytes(m.size_bytes))
                .font(MICRO_MONO)
                .color(p.text_subtle),
        );
        drawer = drawer.child(line);
    }
    drawer
}

#[allow(clippy::too_many_arguments)]
fn profile_card_actions<S: 'static>(
    id: &str,
    name: &str,
    is_active: bool,
    locked: bool,
    kit: &Kit,
    hooks: Hooks<S>,
) -> El {
    let write = hooks.write;
    let catalog_snapshot = hooks.catalog_snapshot;
    let mut actions = row().gap(6.0).center_y();
    if !is_active {
        let sw_id = id.to_owned();
        actions = actions.child(action_btn(
            format!("prof-switch-{id}"),
            i18n::profiles_switch(),
            ButtonVariant::Submit,
            locked,
            kit,
            move |s: &mut S| switch_profile(s, sw_id.clone(), hooks),
        ));
    }

    let edit_id = id.to_owned();
    let mut edit_btn = Button::new(i18n::profiles_edit())
        .variant(ButtonVariant::Outline)
        .control_size(ControlSize::Small)
        .icon(&icons::EDIT)
        .on_press(move |s: &mut S| write(s).open_edit_modal(&edit_id));
    if locked {
        edit_btn = edit_btn.state(KitState::Disabled);
    }

    let dup_id = id.to_owned();
    let dup_name = name.to_owned();
    let exp_id = id.to_owned();
    let exp_name = name.to_owned();
    let share_id = id.to_owned();
    let folder_id = id.to_owned();

    actions = actions
        .child(
            el().key(format!("prof-edit-{id}"))
                .child(edit_btn.build(kit)),
        )
        .child(action_btn(
            format!("prof-dup-{id}"),
            i18n::profiles_duplicate(),
            ButtonVariant::Outline,
            locked,
            kit,
            move |s: &mut S| duplicate_profile(s, dup_id.clone(), &dup_name, hooks),
        ))
        .child(action_btn(
            format!("prof-export-{id}"),
            i18n::profiles_export(),
            ButtonVariant::Ghost,
            locked,
            kit,
            move |s: &mut S| export_profile_bundle(s, exp_id.clone(), exp_name.clone(), hooks),
        ))
        .child(action_btn(
            format!("prof-share-{id}"),
            i18n::profiles_share_btn(),
            ButtonVariant::Ghost,
            locked,
            kit,
            move |s: &mut S| {
                let cat = catalog_snapshot(s);
                write(s).open_share_modal(&share_id, &cat);
            },
        ))
        .child(action_btn(
            format!("prof-folder-{id}"),
            i18n::profiles_open_folder(),
            ButtonVariant::Ghost,
            false,
            kit,
            move |s: &mut S| open_profile_folder(s, folder_id.clone(), hooks),
        ));

    if !is_active {
        let del_id = id.to_owned();
        actions = actions.child(action_btn(
            format!("prof-del-{id}"),
            i18n::delete_label(),
            ButtonVariant::Ghost,
            locked,
            kit,
            move |s: &mut S| write(s).deleting_id = Some(del_id.clone()),
        ));
    }
    actions
}

#[allow(clippy::too_many_arguments)]
fn profile_card<S: 'static>(
    state: &ProfilesState,
    row_data: &ProfileRow,
    locked: bool,
    p: &Palette,
    kit: &Kit,
    hooks: Hooks<S>,
) -> El {
    let write = hooks.write;
    let id = row_data.profile.id.clone();
    let name = row_data.profile.name.clone();
    let is_active = id == state.active_id;
    let is_default = id == shiv_core::profiles::DEFAULT_ID;
    let expanded = state.expanded_ids.contains(&id);
    let mod_count = row_data.summary.total_mods;

    let mut title_row = row()
        .w_full()
        .gap(8.0)
        .center_y()
        .child(text(name.clone()).font(ui_kit::CARD_TITLE).color(p.text));
    if is_active {
        title_row = title_row.child(ui_kit::pill(
            i18n::profiles_active_badge(),
            p.accent_soft,
            p.accent.alpha(0.5),
            p.accent,
        ));
    }
    if is_default {
        title_row = title_row.child(ui_kit::pill(
            i18n::profiles_default_badge(),
            p.pill,
            p.border,
            p.text_muted,
        ));
    }

    let actions = profile_card_actions(&id, &name, is_active, locked, kit, hooks);

    let mut left_info = col()
        .grow(1.0)
        .min_w(0.0)
        .shrink()
        .gap(3.0)
        .child(title_row);
    if let Some(desc) = &row_data.profile.description {
        left_info = left_info.child(
            text(desc.clone())
                .font(type_::LABEL)
                .color(p.text_muted)
                .w_full()
                .wrap(),
        );
    }
    left_info = left_info.child(
        text(profile_meta_line(row_data))
            .font(MICRO_MONO)
            .color(p.text_subtle),
    );

    let toggle_id = id.clone();
    let toggle_label = if expanded {
        i18n::profiles_hide_mods().to_owned()
    } else {
        i18n::profiles_show_mods(mod_count)
    };
    let toggle_btn = Button::new(toggle_label)
        .variant(ButtonVariant::Ghost)
        .control_size(ControlSize::Small)
        .icon(if expanded {
            &icons::CHEVRON_DOWN
        } else {
            &icons::CHEVRON_RIGHT
        })
        .on_press(move |s: &mut S| write(s).toggle_expanded(&toggle_id))
        .build(kit);

    let mut card = col()
        .key(format!("profile-{id}"))
        .w_full()
        .padding(14.0)
        .gap(10.0)
        .radius(radius::MD)
        .fill(p.surface)
        .border(
            1.0,
            if is_active {
                p.accent.alpha(0.65)
            } else {
                p.border
            },
        )
        .child(
            row()
                .w_full()
                .gap(12.0)
                .center_y()
                .child(left_info)
                .child(actions),
        )
        .child(
            row()
                .w_full()
                .child(el().key(format!("prof-expand-{id}")).child(toggle_btn)),
        );

    if expanded {
        card = card.child(mods_drawer(row_data, p));
    }

    if state.deleting_id.as_deref() == Some(&id) {
        card = card.child(delete_confirm_bar(&id, &name, locked, p, kit, hooks));
    }

    card
}

fn delete_confirm_bar<S: 'static>(
    id: &str,
    name: &str,
    locked: bool,
    p: &Palette,
    kit: &Kit,
    hooks: Hooks<S>,
) -> El {
    let write = hooks.write;
    let confirm_id = id.to_owned();
    let confirm_name = name.to_owned();
    row()
        .w_full()
        .padding(10.0)
        .gap(8.0)
        .center_y()
        .radius(radius::SM)
        .fill(p.danger_soft)
        .border(1.0, p.danger.alpha(0.45))
        .child(
            text(i18n::profiles_delete_confirm(name))
                .font(type_::LABEL)
                .color(p.danger)
                .grow(1.0)
                .min_w(0.0)
                .shrink()
                .wrap(),
        )
        .child(
            Button::new(i18n::cancel())
                .variant(ButtonVariant::Ghost)
                .control_size(ControlSize::Small)
                .on_press(move |s: &mut S| write(s).deleting_id = None)
                .build(kit),
        )
        .child(action_btn(
            format!("prof-del-confirm-{id}"),
            i18n::delete_label(),
            ButtonVariant::Submit,
            locked,
            kit,
            move |s: &mut S| delete_profile(s, confirm_id.clone(), confirm_name.clone(), hooks),
        ))
}

/// Renders the Profiles management page.
pub(crate) fn view<S: 'static>(
    state: &ProfilesState,
    game_running: bool,
    p: &Palette,
    kit: &Kit,
    hooks: Hooks<S>,
) -> El {
    let write = hooks.write;
    let locked = state.busy || game_running;

    let mut page = col()
        .key("profiles-root")
        .w_full()
        .h_full()
        .padding(22.0)
        .gap(14.0)
        .child(ui_kit::page_header(
            i18n::nav_profiles(),
            Some(i18n::profiles_subtitle()),
            p,
            header_actions(state, locked, kit, hooks),
        ));

    if !state.supported {
        return page.child(ui_kit::banner::<S>(
            "profiles-unsupported",
            Tone::Info,
            i18n::profiles_unsupported_title(),
            Some(i18n::profiles_unsupported_body().into()),
            None,
            None,
            p,
            kit,
        ));
    }

    if game_running {
        page = page.child(ui_kit::banner::<S>(
            "profiles-running",
            Tone::Warn,
            i18n::profiles_game_running_locked(),
            None,
            None,
            None,
            p,
            kit,
        ));
    }

    if let Some((tone, msg)) = &state.banner {
        page = page.child(ui_kit::banner(
            "profiles-banner",
            *tone,
            msg.clone(),
            None,
            None,
            Some(Box::new(move |s: &mut S| write(s).banner = None)),
            p,
            kit,
        ));
    }

    if !state.set_up {
        return page.child(enable_card(locked, p, kit, hooks));
    }

    let mut list = col().w_full().pr(14.0).gap(10.0);
    for entry in &state.rows {
        list = list.child(profile_card(state, entry, locked, p, kit, hooks));
    }

    page.child(
        col()
            .key("profiles-scroll")
            .w_full()
            .grow(1.0)
            .shrink()
            .min_h(0.0)
            .scroll(ScrollSpec {
                stick_bottom: false,
            })
            .child(list)
            .scroll_bar_styled(ui_kit::scrollbar_style(p, kit)),
    )
}

fn picker_rows<S: 'static>(
    state: &ProfilesState,
    game_running: bool,
    p: &Palette,
    hooks: Hooks<S>,
) -> El {
    let write = hooks.write;
    let open_mgr = hooks.open_profiles_screen;
    let locked = state.busy || game_running;
    let mut dropdown = col()
        .w_full()
        .mt(4.0)
        .padding(4.0)
        .gap(2.0)
        .radius(radius::SM)
        .fill(p.surface_raised)
        .border(1.0, p.border_strong);

    for entry in &state.rows {
        let id = entry.profile.id.clone();
        let active = id == state.active_id;
        let count_text = i18n::profiles_mod_count(entry.summary.total_mods);
        let mut opt = row()
            .key(format!("qs-opt-{id}"))
            .w_full()
            .px(8.0)
            .py(6.0)
            .gap(6.0)
            .center_y()
            .radius(4.0)
            .fill(if active {
                p.accent_soft
            } else {
                rune::Color::TRANSPARENT
            })
            .hover_fill(if active { p.accent_soft } else { p.pill_hover })
            .child(
                text(entry.profile.name.clone())
                    .font(type_::LABEL)
                    .color(if active { p.accent } else { p.text })
                    .grow(1.0)
                    .min_w(0.0)
                    .shrink()
                    .truncate(),
            )
            .child(text(count_text).font(MICRO_MONO).color(p.text_subtle));
        if !locked || active {
            opt = opt.cursor(Cursor::Pointer).on_press(move |s: &mut S| {
                write(s).picker_open = false;
                if !active {
                    switch_profile(s, id.clone(), hooks);
                }
            });
        }
        dropdown = dropdown.child(opt);
    }

    dropdown = dropdown.child(
        el().key("qs-manage")
            .w_full()
            .mt(2.0)
            .pt(6.0)
            .px(8.0)
            .pb(4.0)
            .border_sides([1.0, 0.0, 0.0, 0.0], p.border)
            .cursor(Cursor::Pointer)
            .hover_fill(p.pill_hover)
            .child(
                text(i18n::profiles_manage_link())
                    .font(type_::LABEL)
                    .color(p.accent),
            )
            .on_press(move |s: &mut S| {
                write(s).picker_open = false;
                open_mgr(s);
            }),
    );

    dropdown
}

/// Sidebar quick-switcher widget rendered when Profiles is active.
pub(crate) fn quick_switcher<S: 'static>(
    state: &ProfilesState,
    game_running: bool,
    p: &Palette,
    hooks: Hooks<S>,
) -> El {
    let write = hooks.write;
    let active_name = state.active_name().unwrap_or("-");
    let count_badge = i18n::profiles_mod_count(state.active_mod_count());

    let trigger = row()
        .key("sidebar-profile-trigger")
        .w_full()
        .px(10.0)
        .py(7.0)
        .gap(8.0)
        .center_y()
        .cursor(Cursor::Pointer)
        .radius(radius::SM)
        .fill(p.pill)
        .border(
            1.0,
            if state.picker_open {
                p.accent
            } else {
                p.border
            },
        )
        .hover_fill(p.pill_hover)
        .child(icon(&icons::PROFILES, 14.0).color(p.accent))
        .child(
            text(active_name.to_owned())
                .font(type_::LABEL)
                .color(p.text)
                .grow(1.0)
                .min_w(0.0)
                .shrink()
                .truncate(),
        )
        .child(text(count_badge).font(MICRO_MONO).color(p.text_subtle))
        .child(
            icon(
                if state.picker_open {
                    &icons::CHEVRON_DOWN
                } else {
                    &icons::CHEVRON_RIGHT
                },
                12.0,
            )
            .color(p.text_muted),
        )
        .on_press(move |s: &mut S| {
            let cur = write(s).picker_open;
            write(s).picker_open = !cur;
        });

    let mut wrap = col()
        .key("sidebar-profile-switcher")
        .w_full()
        .child(trigger);
    if state.picker_open {
        wrap = wrap.child(picker_rows(state, game_running, p, hooks));
    }
    wrap
}

/// Compact profile quick-switcher pill shown in `TopBar` layout.
pub(crate) fn topbar_switcher<S: 'static>(
    state: &ProfilesState,
    p: &Palette,
    hooks: Hooks<S>,
) -> El {
    let write = hooks.write;
    let active_name = state.active_name().unwrap_or("-");
    el().key("topbar-profile-switcher")
        .h(32.0)
        .px(10.0)
        .cursor(Cursor::Pointer)
        .radius(radius::SM)
        .fill(if state.picker_open {
            p.surface_raised
        } else {
            p.pill
        })
        .border(
            1.0,
            if state.picker_open {
                p.accent
            } else {
                p.border
            },
        )
        .hover_fill(p.pill_hover)
        .child(
            row()
                .h_full()
                .gap(6.0)
                .center_y()
                .child(icon(&icons::PROFILES, 14.0).color(p.accent))
                .child(
                    text(active_name.to_owned())
                        .font(type_::LABEL)
                        .color(p.text),
                )
                .child(icon(&icons::CHEVRON_DOWN, 12.0).color(p.text_muted)),
        )
        .on_press(move |s: &mut S| {
            let cur = write(s).picker_open;
            write(s).picker_open = !cur;
        })
}

/// Top-right floating profile picker popover rendered in overlay layer for `TopBar` layout.
pub(crate) fn topbar_picker_overlay<S: 'static>(
    state: &ProfilesState,
    game_running: bool,
    p: &Palette,
    hooks: Hooks<S>,
) -> Option<El> {
    if !state.picker_open {
        return None;
    }
    let write = hooks.write;
    let menu = el()
        .key("topbar-profile-popover")
        .w(260.0)
        .on_press(|_: &mut S| {})
        .child(picker_rows(state, game_running, p, hooks));
    Some(
        el().key("topbar-profile-backdrop")
            .absolute(0.0, 0.0)
            .w_full()
            .h_full()
            .pt(56.0)
            .pr(14.0)
            .on_press(move |s: &mut S| write(s).picker_open = false)
            .child(row().w_full().child(spacer()).child(menu)),
    )
}

fn edit_modal_view<S: 'static>(
    state: &ProfilesState,
    locked: bool,
    p: &Palette,
    kit: &Kit,
    hooks: Hooks<S>,
) -> Option<El> {
    let modal = state.edit_modal.as_ref()?;
    let write = hooks.write;
    let title = if modal.profile_id.is_some() {
        i18n::profiles_edit_modal_edit()
    } else {
        i18n::profiles_edit_modal_create()
    };
    let name_input = ui_kit::InputSpec::new(
        "profile-edit-name",
        &state.edit_name_input,
        i18n::profiles_name_placeholder(),
        move |s: &mut S| &mut write(s).edit_name_input,
    )
    .on_submit(move |s: &mut S, _| submit_edit_modal(s, hooks))
    .build(p, kit);
    let desc_input = ui_kit::InputSpec::new(
        "profile-edit-desc",
        &state.edit_desc_input,
        i18n::profiles_description_placeholder(),
        move |s: &mut S| &mut write(s).edit_desc_input,
    )
    .on_submit(move |s: &mut S, _| submit_edit_modal(s, hooks))
    .build(p, kit);

    let mut save_btn = Button::new(if modal.profile_id.is_some() {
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
    if let Some(err) = &modal.error {
        card = card.child(text(err.clone()).font(type_::LABEL).color(p.danger).wrap());
    }
    card = card.child(ui_kit::modal_footer(vec![
        Button::new(i18n::cancel())
            .variant(ButtonVariant::Ghost)
            .control_size(ControlSize::Regular)
            .on_press(move |s: &mut S| write(s).edit_modal = None)
            .build(kit),
        el().key("profile-edit-submit").child(save_btn.build(kit)),
    ]));

    Some(ui_kit::modal_backdrop(
        "profile-edit-modal",
        460.0,
        p,
        card,
        Some(Box::new(move |s: &mut S| write(s).edit_modal = None)),
    ))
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
        let apply_val = modal.apply_crosshair;
        body = body.child(
            el().key("prof-import-apply-crosshair").child(
                Switch::new(apply_val)
                    .label(i18n::profiles_import_bundle_apply_crosshair())
                    .on_toggle(move |s: &mut S| {
                        if let Some(m) = write(s).import_modal.as_mut() {
                            m.apply_crosshair = !apply_val;
                        }
                    })
                    .build(kit),
            ),
        );
    }
    body
}

fn import_bundle_body<S: 'static>(
    state: &ProfilesState,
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
                if let Some(m) = write(s).import_modal.as_mut() {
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
        let name_in = ui_kit::InputSpec::new(
            "prof-import-bundle-name",
            &state.import_name_input,
            i18n::profiles_name_placeholder(),
            move |s: &mut S| &mut write(s).import_name_input,
        )
        .build(p, kit);
        let desc_in = ui_kit::InputSpec::new(
            "prof-import-bundle-desc",
            &state.import_desc_input,
            i18n::profiles_description_placeholder(),
            move |s: &mut S| &mut write(s).import_desc_input,
        )
        .build(p, kit);
        body = body.child(name_in).child(desc_in);
    }
    body
}

fn import_share_body<S: 'static>(
    state: &ProfilesState,
    modal: &ImportModal,
    locked: bool,
    p: &Palette,
    kit: &Kit,
    hooks: Hooks<S>,
) -> El {
    let write = hooks.write;
    let code_in = ui_kit::InputSpec::new(
        "prof-import-share-code",
        &state.import_share_code_input,
        i18n::profiles_share_code_placeholder(),
        move |s: &mut S| &mut write(s).import_share_code_input,
    )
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
    if locked {
        fetch_btn = fetch_btn.state(KitState::Disabled);
    }

    let mut body = col().w_full().gap(10.0).child(
        row()
            .w_full()
            .gap(8.0)
            .center_y()
            .child(el().grow(1.0).min_w(0.0).child(code_in))
            .child(
                el().key("prof-import-fetch-share")
                    .child(fetch_btn.build(kit)),
            ),
    );

    if let Some(prev) = &modal.share_preview {
        let mut preview_box = col()
            .w_full()
            .padding(10.0)
            .gap(6.0)
            .radius(radius::SM)
            .fill(p.sunken)
            .border(1.0, p.border)
            .child(
                text(i18n::profiles_share_preview_summary(
                    &prev.schema_version,
                    prev.matched.len(),
                    prev.total_mods,
                ))
                .font(type_::LABEL)
                .color(p.text),
            );
        for item in prev.matched.iter().take(6) {
            preview_box = preview_box.child(
                text(item.dto.name.clone())
                    .font(type_::LABEL)
                    .color(p.text_muted)
                    .truncate(),
            );
        }
        if !prev.missing_remote_ids.is_empty() {
            preview_box = preview_box.child(
                text(i18n::profiles_share_missing_header(
                    prev.missing_remote_ids.len(),
                ))
                .font(type_::LABEL)
                .color(p.warn)
                .wrap(),
            );
        }
        body = body.child(preview_box);

        let name_in = ui_kit::InputSpec::new(
            "prof-import-share-name",
            &state.import_name_input,
            i18n::profiles_name_placeholder(),
            move |s: &mut S| &mut write(s).import_name_input,
        )
        .build(p, kit);
        let desc_in = ui_kit::InputSpec::new(
            "prof-import-share-desc",
            &state.import_desc_input,
            i18n::profiles_description_placeholder(),
            move |s: &mut S| &mut write(s).import_desc_input,
        )
        .build(p, kit);
        body = body.child(name_in).child(desc_in);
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

#[allow(clippy::cast_precision_loss)]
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
        for (b_idx, bundle) in mgr.bundle_paths.iter().take(3).enumerate() {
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
        for (mp_idx, mp) in mgr.modprofile_paths.iter().take(3).enumerate() {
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

fn import_modal_view<S: 'static>(
    state: &ProfilesState,
    game_running: bool,
    p: &Palette,
    kit: &Kit,
    hooks: Hooks<S>,
) -> Option<El> {
    let modal = state.import_modal.as_ref()?;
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
            if let Some(m) = write(s).import_modal.as_mut()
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
        ImportTab::Bundle => import_bundle_body(state, modal, locked, p, kit, hooks),
        ImportTab::ShareCode => import_share_body(state, modal, locked, p, kit, hooks),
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
                let mut btn = Button::new(i18n::profiles_share_download_import(prev.matched.len()))
                    .variant(ButtonVariant::Submit)
                    .control_size(ControlSize::Regular)
                    .on_press(move |s: &mut S| run_share_import(s, hooks));
                if locked || prev.matched.is_empty() {
                    btn = btn.state(KitState::Disabled);
                }
                footer_btns.push(el().key("prof-share-import-submit").child(btn.build(kit)));
            }
        }
        ImportTab::Detect => {}
    }
    card = card.child(ui_kit::modal_footer(footer_btns));

    Some(ui_kit::modal_backdrop(
        "profile-import-modal",
        520.0,
        p,
        card,
        Some(Box::new(move |s: &mut S| {
            if !write(s).import_modal.as_ref().is_some_and(|m| m.busy) {
                write(s).close_modals();
            }
        })),
    ))
}

fn share_excluded_box(excluded: &[String], p: &Palette) -> El {
    let mut ex_box = col()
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
        );
    for name in excluded.iter().take(5) {
        ex_box = ex_box.child(text(name.clone()).font(MICRO_MONO).color(p.text_muted));
    }
    ex_box
}

fn share_code_ready_row<S: 'static>(
    code: &str,
    copied: bool,
    p: &Palette,
    kit: &Kit,
    hooks: Hooks<S>,
) -> El {
    row()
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
        )
}

fn share_modal_view<S: 'static>(
    modal: &ShareCodeModal,
    p: &Palette,
    kit: &Kit,
    hooks: Hooks<S>,
) -> El {
    let write = hooks.write;
    let mut card = col()
        .w_full()
        .gap(12.0)
        .child(
            text(i18n::profiles_share_modal_title())
                .font(KICKER)
                .color(p.text_subtle),
        )
        .child(
            text(modal.profile_name.clone())
                .font(ui_kit::CARD_TITLE)
                .color(p.text),
        );

    if modal.shareable_mods.is_empty() {
        card = card.child(
            text(i18n::profiles_share_none_eligible())
                .font(type_::LABEL)
                .color(p.warn)
                .w_full()
                .wrap(),
        );
    } else {
        card = card.child(
            text(i18n::profiles_share_eligible(modal.shareable_mods.len()))
                .font(type_::LABEL)
                .color(p.ok),
        );
    }

    if !modal.excluded_names.is_empty() {
        card = card.child(share_excluded_box(&modal.excluded_names, p));
    }

    if let Some(code) = &modal.generated_code {
        card = card.child(share_code_ready_row(code, modal.copied, p, kit, hooks));
    }

    if let Some(err) = &modal.error {
        card = card.child(text(err.clone()).font(type_::LABEL).color(p.danger).wrap());
    }

    let mut actions = vec![
        Button::new(i18n::close_label())
            .variant(ButtonVariant::Ghost)
            .control_size(ControlSize::Regular)
            .on_press(move |s: &mut S| write(s).share_modal = None)
            .build(kit),
    ];
    if !modal.shareable_mods.is_empty() && modal.generated_code.is_none() {
        let mut gen_btn = Button::new(if modal.busy {
            i18n::profiles_share_generating()
        } else {
            i18n::profiles_share_generate()
        })
        .variant(ButtonVariant::Submit)
        .control_size(ControlSize::Regular)
        .icon(&icons::SHARE)
        .on_press(move |s: &mut S| generate_share_code(s, hooks));
        if modal.busy {
            gen_btn = gen_btn.state(KitState::Disabled);
        }
        actions.push(el().key("prof-share-generate").child(gen_btn.build(kit)));
    }
    card = card.child(ui_kit::modal_footer(actions));

    ui_kit::modal_backdrop(
        "profile-share-modal",
        480.0,
        p,
        card,
        Some(Box::new(move |s: &mut S| write(s).share_modal = None)),
    )
}

/// Renders active Profiles modal (`Create`/`Edit`, `Import`, or `Share Code`) if open.
pub(crate) fn modal_view<S: 'static>(
    state: &ProfilesState,
    game_running: bool,
    p: &Palette,
    kit: &Kit,
    hooks: Hooks<S>,
) -> Option<El> {
    if let Some(ov) = edit_modal_view(state, state.busy || game_running, p, kit, hooks) {
        return Some(ov);
    }
    if let Some(ov) = import_modal_view(state, game_running, p, kit, hooks) {
        return Some(ov);
    }
    state
        .share_modal
        .as_ref()
        .map(|m| share_modal_view(m, p, kit, hooks))
}
