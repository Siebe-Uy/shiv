//! Mod Profiles views: search & summary toolbar, clean profile cards with live diff-vs-active
//! badges, interactive per-mod enable/disable switches in drawers, and Sidebar/TopBar quick-switchers.

use rune::tok::{radius, type_};
use rune::{Cursor, El, ScrollSpec, col, el, icon, row, spacer, text};
use rune_kit::{
    Button, ButtonVariant, ControlSize, IconButton, IconButtonVariant, Kit, Progress, ScrollBar,
    SegmentedControl, State as KitState, Switch,
};
use shiv_app::format::fmt_bytes;
use shiv_core::perf::Tier;
use shiv_core::profiles::{GameinfoPresetKind, ProfileDiff};

use super::share_worker::generate_share_output;
use super::worker::{
    duplicate_profile, enable_profiles, export_profile_bundle, open_profile_folder, refresh,
    switch_profile, toggle_profile_mod,
};
use super::{DrawerTab, Hooks, ProfileRow, ProfilesState, short_date};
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
    parts.join("  \u{b7}  ")
}

fn header_actions<S: 'static>(
    state: &ProfilesState,
    locked: bool,
    kit: &Kit,
    hooks: Hooks<S>,
) -> El {
    let write = hooks.write;
    let mut r = row().gap(8.0).center_y();
    if state.availability.is_set_up() {
        let mut import_btn = Button::new(i18n::profiles_import_btn())
            .variant(ButtonVariant::Outline)
            .control_size(ControlSize::Regular)
            .icon(&icons::IMPORT)
            .on_press(move |s: &mut S| write(s).open_import_modal());
        let mut sync_btn = IconButton::new(&icons::REFRESH)
            .variant(IconButtonVariant::Neutral)
            .control_size(ControlSize::Regular)
            .label(i18n::profiles_sync())
            .help(i18n::profiles_sync())
            .on_press(move |s: &mut S| {
                write(s).availability.set_busy(true);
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
            .child(sync_btn.build(kit).key("profiles-sync-btn"))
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
        .continuous_corners()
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

fn mods_drawer_rows<S: 'static>(
    entry: &ProfileRow,
    locked: bool,
    p: &Palette,
    kit: &Kit,
    hooks: Hooks<S>,
) -> El {
    let mut list = col().w_full().gap(6.0);
    if entry.summary.mods.is_empty() {
        return list.child(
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
        let prof_id = entry.profile.id.clone();
        let mod_id = m.mod_id.clone();
        let target_enabled = !m.enabled;
        let mut sw = Switch::new(m.enabled)
            .label(i18n::enable_named(&m.name))
            .hide_label()
            .on_toggle(move |s: &mut S| {
                toggle_profile_mod(s, prof_id.clone(), mod_id.clone(), target_enabled, hooks);
            });
        if locked {
            sw = sw.state(KitState::Disabled);
        }

        let mut line = row()
            .key(format!("prof-mod-{}-{}", entry.profile.id, m.mod_id))
            .w_full()
            .gap(8.0)
            .center_y()
            .child(text(rank).font(MICRO_MONO).color(p.text_subtle))
            .child(
                el().key(format!("prof-sw-{}-{}", entry.profile.id, m.mod_id))
                    .child(sw.build(kit)),
            )
            .child(
                icon(
                    if m.is_audio {
                        &icons::MUSIC
                    } else {
                        &icons::CUBE
                    },
                    13.0,
                )
                .color(p.text_subtle),
            )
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
        list = list.child(line);
    }
    list
}

fn diff_mod_change_row(
    badge: &str,
    colors: (rune::Color, rune::Color, rune::Color),
    name: String,
    name_color: rune::Color,
    size_bytes: u64,
    subtle: rune::Color,
) -> El {
    let (bg, border, fg) = colors;
    row()
        .w_full()
        .gap(8.0)
        .center_y()
        .child(ui_kit::pill(badge, bg, border, fg))
        .child(
            text(name)
                .font(type_::LABEL)
                .color(name_color)
                .grow(1.0)
                .min_w(0.0)
                .truncate(),
        )
        .child(text(fmt_bytes(size_bytes)).font(MICRO_MONO).color(subtle))
}

fn diff_drawer_rows(diff: &ProfileDiff, p: &Palette) -> El {
    if diff.is_empty() {
        return text(i18n::profiles_diff_empty())
            .font(type_::LABEL)
            .color(p.text_muted)
            .w_full()
            .wrap();
    }
    let mut list = col().w_full().gap(5.0);
    for m in &diff.added {
        list = list.child(diff_mod_change_row(
            i18n::profiles_diff_added_badge(),
            (p.ok_soft, p.ok.alpha(0.45), p.ok),
            m.name.clone(),
            p.text,
            m.size_bytes,
            p.text_subtle,
        ));
    }
    for m in &diff.removed {
        list = list.child(diff_mod_change_row(
            i18n::profiles_diff_removed_badge(),
            (p.danger_soft, p.danger.alpha(0.45), p.danger),
            m.name.clone(),
            p.text_muted,
            m.size_bytes,
            p.text_subtle,
        ));
    }
    for (m, _was_enabled) in &diff.toggled {
        let badge = if m.enabled {
            i18n::profiles_diff_toggled_enabled()
        } else {
            i18n::profiles_diff_toggled_disabled()
        };
        list = list.child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .child(ui_kit::pill(badge, p.warn_soft, p.warn.alpha(0.45), p.warn))
                .child(
                    text(m.name.clone())
                        .font(type_::LABEL)
                        .color(p.text)
                        .grow(1.0)
                        .min_w(0.0)
                        .truncate(),
                ),
        );
    }
    if diff.gameinfo_differs {
        list = list.child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .child(icon(&icons::GAMEINFO, 13.0).color(p.warn))
                .child(
                    text(i18n::profiles_gameinfo_differs())
                        .font(type_::LABEL)
                        .color(p.text)
                        .grow(1.0)
                        .min_w(0.0)
                        .wrap(),
                ),
        );
    }
    list
}

fn profile_drawer<S: 'static>(
    state: &ProfilesState,
    entry: &ProfileRow,
    diff: Option<&ProfileDiff>,
    locked: bool,
    p: &Palette,
    kit: &Kit,
    hooks: Hooks<S>,
) -> El {
    let write = hooks.write;
    let tab = if diff.is_some() {
        state.drawer_tab_for(&entry.profile.id)
    } else {
        DrawerTab::Mods
    };

    let mut drawer = col()
        .w_full()
        .mt(4.0)
        .padding(10.0)
        .gap(8.0)
        .radius(radius::SM)
        .continuous_corners()
        .fill(p.sunken)
        .border(1.0, p.border);

    if let Some(d) = diff {
        let diff_count = d.added.len() + d.removed.len() + d.toggled.len();
        let mods_lbl = i18n::profiles_drawer_tab_mods(entry.summary.total_mods);
        let diff_lbl = i18n::profiles_drawer_tab_diff(diff_count);
        let labels = [mods_lbl.as_str(), diff_lbl.as_str()];
        let idx = usize::from(tab == DrawerTab::Diff);
        let pid = entry.profile.id.clone();
        drawer = drawer.child(
            row().w_full().child(
                SegmentedControl::new(&labels, Some(idx))
                    .fit()
                    .on_pick(move |s: &mut S, i, _tx| {
                        let next = if i == 1 {
                            DrawerTab::Diff
                        } else {
                            DrawerTab::Mods
                        };
                        write(s).set_drawer_tab(&pid, next);
                    })
                    .build(kit),
            ),
        );
    }

    let body = match (tab, diff) {
        (DrawerTab::Diff, Some(d)) => diff_drawer_rows(d, p),
        _ => mods_drawer_rows(entry, locked, p, kit, hooks),
    };
    drawer.child(body)
}

fn icon_action<S: 'static>(
    key: String,
    glyph: &'static rune::Icon,
    label: &'static str,
    disabled: bool,
    kit: &Kit,
    on_press: impl Fn(&mut S) + 'static,
) -> El {
    let mut btn = IconButton::new(glyph)
        .variant(IconButtonVariant::GhostMuted)
        .control_size(ControlSize::Small)
        .label(label)
        .help(label)
        .on_press(on_press);
    if disabled {
        btn = btn.state(KitState::Disabled);
    }
    btn.build(kit).key(key)
}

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
    let open_installed = hooks.open_installed_screen;
    let mut actions = row().gap(4.0).center_y();

    if is_active {
        actions = actions.child(
            el().key(format!("prof-manage-{id}")).child(
                Button::new(i18n::profiles_manage_mods())
                    .variant(ButtonVariant::Outline)
                    .control_size(ControlSize::Small)
                    .on_press(move |s: &mut S| open_installed(s))
                    .build(kit),
            ),
        );
    } else {
        let sw_id = id.to_owned();
        let mut sw_btn = Button::new(i18n::profiles_switch())
            .variant(ButtonVariant::Submit)
            .control_size(ControlSize::Small)
            .on_press(move |s: &mut S| switch_profile(s, sw_id.clone(), hooks));
        if locked {
            sw_btn = sw_btn.state(KitState::Disabled);
        }
        actions = actions.child(
            el().key(format!("prof-switch-{id}"))
                .child(sw_btn.build(kit)),
        );
    }

    let edit_id = id.to_owned();
    let dup_id = id.to_owned();
    let dup_name = name.to_owned();
    let share_id = id.to_owned();
    let exp_id = id.to_owned();
    let exp_name = name.to_owned();
    let folder_id = id.to_owned();

    actions = actions
        .child(icon_action(
            format!("prof-edit-{id}"),
            &icons::EDIT,
            i18n::profiles_edit(),
            locked,
            kit,
            move |s: &mut S| write(s).open_edit_modal(&edit_id),
        ))
        .child(icon_action(
            format!("prof-dup-{id}"),
            &icons::COPY,
            i18n::profiles_duplicate(),
            locked,
            kit,
            move |s: &mut S| duplicate_profile(s, dup_id.clone(), &dup_name, hooks),
        ))
        .child(icon_action(
            format!("prof-share-{id}"),
            &icons::SHARE,
            i18n::profiles_share_btn(),
            locked,
            kit,
            move |s: &mut S| {
                let cat = catalog_snapshot(s);
                write(s).open_share_modal(&share_id, &cat);
                generate_share_output(s, hooks);
            },
        ))
        .child(icon_action(
            format!("prof-export-{id}"),
            &icons::IMPORT,
            i18n::profiles_export(),
            locked,
            kit,
            move |s: &mut S| export_profile_bundle(s, exp_id.clone(), exp_name.clone(), hooks),
        ))
        .child(icon_action(
            format!("prof-folder-{id}"),
            &icons::FOLDER,
            i18n::profiles_open_folder(),
            false,
            kit,
            move |s: &mut S| open_profile_folder(s, folder_id.clone(), hooks),
        ));

    if !is_active {
        let del_id = id.to_owned();
        actions = actions.child(icon_action(
            format!("prof-del-{id}"),
            &icons::TRASH,
            i18n::delete_label(),
            locked,
            kit,
            move |s: &mut S| write(s).open_delete_modal(&del_id),
        ));
    }
    actions
}

fn diff_badge_pill<S: 'static>(
    id: &str,
    diff: &ProfileDiff,
    p: &Palette,
    write: fn(&mut S) -> &mut ProfilesState,
) -> El {
    let pid = id.to_owned();
    let (label, fill, border, fg) = if diff.is_empty() {
        (
            i18n::profiles_diff_matches_active().to_owned(),
            p.pill,
            p.border,
            p.text_subtle,
        )
    } else {
        (
            i18n::profiles_diff_summary(diff.added.len(), diff.removed.len(), diff.toggled.len()),
            p.accent_soft,
            p.accent.alpha(0.45),
            p.accent,
        )
    };
    el().cursor(Cursor::Pointer)
        .child(ui_kit::pill(&label, fill, border, fg))
        .on_press(move |s: &mut S| write(s).set_drawer_tab(&pid, DrawerTab::Diff))
}

fn profile_info_block<S: 'static>(
    row_data: &ProfileRow,
    is_active: bool,
    diff: Option<&ProfileDiff>,
    p: &Palette,
    write: fn(&mut S) -> &mut ProfilesState,
) -> El {
    let id = &row_data.profile.id;
    let is_default = id == shiv_core::profiles::DEFAULT_ID;
    let mut title_row = row().w_full().gap(8.0).center_y().child(
        text(row_data.profile.name.clone())
            .font(ui_kit::CARD_TITLE)
            .color(p.text),
    );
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
    if let Some(d) = diff {
        title_row = title_row.child(diff_badge_pill(id, d, p, write));
    }
    if let Some(gi) = &row_data.summary.gameinfo {
        let preset_lbl = match gi.preset {
            GameinfoPresetKind::Stock if gi.entries.is_empty() => None,
            GameinfoPresetKind::Stock | GameinfoPresetKind::Custom => {
                Some(i18n::profiles_gameinfo_custom())
            }
            GameinfoPresetKind::CompLock => Some(i18n::complock_title()),
            GameinfoPresetKind::Pretty => Some(i18n::perf_tier_label(Tier::Pretty)),
            GameinfoPresetKind::Balanced => Some(i18n::perf_tier_label(Tier::Balanced)),
            GameinfoPresetKind::Sweaty => Some(i18n::perf_tier_label(Tier::Sweaty)),
            GameinfoPresetKind::Potato => Some(i18n::perf_tier_label(Tier::Potato)),
        };
        if let Some(lbl) = preset_lbl {
            let badge = i18n::profiles_gameinfo_badge(lbl);
            title_row = title_row.child(ui_kit::pill(
                &badge,
                p.accent_soft,
                p.accent.alpha(0.35),
                p.accent,
            ));
        }
    }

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
    left_info.child(
        text(profile_meta_line(row_data))
            .font(MICRO_MONO)
            .color(p.text_subtle),
    )
}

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
    let expanded = state.expanded_ids.contains(&id);
    let diff = state.diff_against_active(row_data);
    let left_info = profile_info_block(row_data, is_active, diff.as_ref(), p, write);

    let toggle_id = id.clone();
    let toggle_label = if expanded {
        i18n::profiles_hide_mods().to_owned()
    } else {
        i18n::profiles_show_mods(row_data.summary.total_mods)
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

    let mut card =
        col()
            .key(format!("profile-{id}"))
            .w_full()
            .padding(14.0)
            .gap(10.0)
            .radius(radius::MD)
            .continuous_corners()
            .fill(p.surface)
            .border(
                if is_active { 1.5 } else { 1.0 },
                if is_active {
                    p.accent.alpha(0.75)
                } else {
                    p.border
                },
            )
            .child(row().w_full().gap(12.0).center_y().child(left_info).child(
                profile_card_actions(&id, &name, is_active, locked, kit, hooks),
            ))
            .child(
                row()
                    .w_full()
                    .child(el().key(format!("prof-expand-{id}")).child(toggle_btn)),
            );

    if expanded {
        card = card.child(profile_drawer(
            state,
            row_data,
            diff.as_ref(),
            locked,
            p,
            kit,
            hooks,
        ));
    }
    card
}

fn profiles_toolbar<S: 'static>(
    state: &ProfilesState,
    p: &Palette,
    kit: &Kit,
    write: fn(&mut S) -> &mut ProfilesState,
) -> El {
    let search_bar = ui_kit::InputSpec::new(
        "profiles-search",
        &state.search,
        i18n::profiles_search_placeholder(),
        move |s: &mut S| &mut write(s).search,
    )
    .leading(&icons::SEARCH)
    .clear_button(true)
    .on_clear(move |s: &mut S, _| write(s).search.text.clear())
    .build(p, kit);

    let logical_bytes = state.total_disk_bytes();
    let total_pill = ui_kit::pill(
        &i18n::profiles_total_summary(state.rows.len(), &fmt_bytes(logical_bytes)),
        p.pill,
        p.border,
        p.text_muted,
    );
    let vault_saved = state.vault_bytes < logical_bytes;
    let vault_pill = ui_kit::pill(
        &i18n::profiles_vault_disk(&fmt_bytes(state.vault_bytes)),
        if vault_saved { p.ok_soft } else { p.pill },
        if vault_saved {
            p.ok.alpha(0.35)
        } else {
            p.border
        },
        if vault_saved { p.ok } else { p.text_muted },
    );
    row()
        .w_full()
        .gap(10.0)
        .center_y()
        .child(el().grow(1.0).min_w(180.0).max_w(340.0).child(search_bar))
        .child(spacer())
        .child(
            row()
                .gap(6.0)
                .center_y()
                .child(total_pill)
                .child(vault_pill),
        )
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
    let locked = state.availability.is_busy() || game_running;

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

    if !state.availability.is_supported() {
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

    if !state.availability.is_set_up() {
        return page.child(enable_card(locked, p, kit, hooks));
    }

    page = page.child(profiles_toolbar(state, p, kit, write));

    let visible = state.filtered_rows();
    if visible.is_empty() {
        return page.child(
            el().w_full().grow(1.0).center().child(
                text(i18n::profiles_empty_filtered())
                    .font(type_::BODY)
                    .color(p.text_muted),
            ),
        );
    }

    let mut list = col().w_full().pr(14.0).gap(10.0);
    for entry in visible {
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

fn picker_rows_inner<S: 'static>(
    state: &ProfilesState,
    game_running: bool,
    p: &Palette,
    hooks: Hooks<S>,
) -> El {
    let write = hooks.write;
    let open_mgr = hooks.open_profiles_screen;
    let locked = state.availability.is_busy() || game_running;
    let (sel_fill, sel_border) = ui_kit::selection_colors(p);
    let mut dropdown = col().w_full().gap(2.0);

    for entry in &state.rows {
        let id = entry.profile.id.clone();
        let active = id == state.active_id;
        let count_text = i18n::profiles_mod_count(entry.summary.total_mods);
        let mut opt = row()
            .key(format!("qs-opt-{id}"))
            .role("menuitem")
            .label(entry.profile.name.clone())
            .w_full()
            .h(32.0)
            .px(8.0)
            .gap(8.0)
            .center_y()
            .radius(7.0)
            .continuous_corners()
            .child(el().w(14.0).center().child(if active {
                icon(&icons::CHECK, 13.0).color(p.accent)
            } else {
                el()
            }))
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
        if active {
            opt = opt.fill(sel_fill).border(1.0, sel_border);
        } else {
            opt = opt
                .hover(ui_kit::tint(p, 0.06))
                .press(ui_kit::tint(p, 0.10));
        }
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

    dropdown
        .child(el().w_full().h(1.0).my(3.0).fill(p.border))
        .child(
            row()
                .key("qs-manage")
                .role("menuitem")
                .w_full()
                .h(30.0)
                .px(8.0)
                .gap(8.0)
                .center_y()
                .radius(7.0)
                .continuous_corners()
                .cursor(Cursor::Pointer)
                .hover(ui_kit::tint(p, 0.06))
                .press(ui_kit::tint(p, 0.10))
                .child(el().w(14.0))
                .child(
                    text(i18n::profiles_manage_link())
                        .font(type_::LABEL)
                        .color(p.accent),
                )
                .on_press(move |s: &mut S| {
                    write(s).picker_open = false;
                    open_mgr(s);
                }),
        )
}

fn picker_rows<S: 'static>(
    state: &ProfilesState,
    game_running: bool,
    p: &Palette,
    hooks: Hooks<S>,
) -> El {
    el().w_full()
        .mt(4.0)
        .padding(4.0)
        .radius(8.0)
        .continuous_corners()
        .fill(p.surface_raised)
        .border(1.0, p.border_strong)
        .child(picker_rows_inner(state, game_running, p, hooks))
}

/// Sidebar quick-switcher widget rendered when Profiles is active.
pub(crate) fn quick_switcher<S: 'static>(
    state: &ProfilesState,
    game_running: bool,
    p: &Palette,
    kit: &Kit,
    hooks: Hooks<S>,
) -> El {
    let write = hooks.write;
    let switching = state.switching_to.as_deref();
    let display_name = switching.unwrap_or_else(|| state.active_name().unwrap_or("-"));
    let count_badge = i18n::profiles_mod_count(state.active_mod_count());

    let mut header = row()
        .key("sidebar-profile-trigger-row")
        .w_full()
        .gap(8.0)
        .center_y()
        .child(icon(&icons::PROFILES, 14.0).color(p.accent))
        .child(
            text(display_name.to_owned())
                .font(type_::LABEL)
                .color(if switching.is_some() {
                    p.text_muted
                } else {
                    p.text
                })
                .grow(1.0)
                .min_w(0.0)
                .shrink()
                .truncate(),
        );
    if switching.is_none() {
        header = header
            .child(
                text(count_badge)
                    .key("sidebar-profile-count")
                    .font(MICRO_MONO)
                    .color(p.text_subtle),
            )
            .child(
                icon(
                    if state.picker_open {
                        &icons::CHEVRON_DOWN
                    } else {
                        &icons::CHEVRON_RIGHT
                    },
                    12.0,
                )
                .key("sidebar-profile-chevron")
                .color(p.text_muted),
            );
    }

    let mut trigger = col()
        .key("sidebar-profile-trigger")
        .w_full()
        .px(10.0)
        .py(7.0)
        .gap(6.0)
        .radius(radius::SM)
        .fill(p.pill)
        .border(
            1.0,
            if state.picker_open || switching.is_some() {
                p.accent
            } else {
                p.border
            },
        )
        .child(header);
    if switching.is_some() {
        trigger = trigger.child(
            el().key("sidebar-profile-progress")
                .w_full()
                .child(Progress::new(None).build(kit)),
        );
    } else {
        trigger = trigger
            .cursor(Cursor::Pointer)
            .hover_fill(p.pill_hover)
            .on_press(move |s: &mut S| {
                let cur = write(s).picker_open;
                write(s).picker_open = !cur;
            });
    }

    let mut wrap = col()
        .key("sidebar-profile-switcher")
        .w_full()
        .child(trigger);
    if state.picker_open && switching.is_none() {
        wrap = wrap.child(picker_rows(state, game_running, p, hooks));
    }
    wrap
}

/// Compact profile quick-switcher pill shown in `TopBar` layout.
pub(crate) fn topbar_switcher<S: 'static>(
    state: &ProfilesState,
    compact: bool,
    p: &Palette,
    hooks: Hooks<S>,
) -> El {
    let write = hooks.write;
    let switching = state.switching_to.as_deref();
    let active_name = switching.unwrap_or_else(|| state.active_name().unwrap_or("-"));
    let fill = if state.picker_open {
        p.surface_raised
    } else {
        p.pill
    };
    let border = if state.picker_open || switching.is_some() {
        p.accent
    } else {
        p.border
    };
    if compact {
        let mut btn = el()
            .key("topbar-profile-switcher")
            .size(32.0, 32.0)
            .center()
            .radius(radius::SM)
            .fill(fill)
            .border(1.0, border)
            .label(active_name.to_owned())
            .help(active_name.to_owned())
            .child(icon(&icons::PROFILES, 15.0).color(p.accent));
        if switching.is_none() {
            btn = btn
                .cursor(Cursor::Pointer)
                .hover_fill(p.pill_hover)
                .on_press(move |s: &mut S| {
                    let cur = write(s).picker_open;
                    write(s).picker_open = !cur;
                });
        }
        return btn;
    }
    let mut btn = el()
        .key("topbar-profile-switcher")
        .h(32.0)
        .px(10.0)
        .radius(radius::SM)
        .fill(fill)
        .border(1.0, border)
        .child(
            row()
                .h_full()
                .gap(6.0)
                .center_y()
                .child(icon(&icons::PROFILES, 14.0).color(p.accent))
                .child(text(active_name.to_owned()).font(type_::LABEL).color(
                    if switching.is_some() {
                        p.text_muted
                    } else {
                        p.text
                    },
                ))
                .child(icon(&icons::CHEVRON_DOWN, 12.0).color(p.text_muted)),
        );
    if switching.is_none() {
        btn = btn
            .cursor(Cursor::Pointer)
            .hover_fill(p.pill_hover)
            .on_press(move |s: &mut S| {
                let cur = write(s).picker_open;
                write(s).picker_open = !cur;
            });
    }
    btn
}

/// Compact icon-only profile switcher button for the icon-only collapsed sidebar rail.
pub(crate) fn collapsed_switcher<S: 'static>(
    state: &ProfilesState,
    p: &Palette,
    hooks: Hooks<S>,
) -> El {
    let write = hooks.write;
    let active_name = state.active_name().unwrap_or("-");
    el().key("sidebar-profile-switcher-mini")
        .w_full()
        .h(34.0)
        .center()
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
        .label(active_name.to_owned())
        .help(active_name.to_owned())
        .child(icon(&icons::PROFILES, 15.0).color(p.accent))
        .on_press(move |s: &mut S| {
            let cur = write(s).picker_open;
            write(s).picker_open = !cur;
        })
}

/// Anchored profile quick-switcher popover rendered on the overlay layer.
pub(crate) fn picker_overlay<S: 'static>(
    state: &ProfilesState,
    game_running: bool,
    anchor_key: &str,
    win_size: (f32, f32),
    p: &Palette,
    kit: &Kit,
    hooks: Hooks<S>,
) -> Option<El> {
    if !state.picker_open {
        return None;
    }
    let write = hooks.write;
    let rows_shown = u8::try_from(state.rows.len().min(8)).unwrap_or(8);
    let estimated_h = f32::from(rows_shown) * 34.0 + 48.0;
    let inner = picker_rows_inner(state, game_running, p, hooks);
    let body = if state.rows.len() > 8 {
        el().w_full()
            .max_h((win_size.1 - 120.0).clamp(160.0, 320.0))
            .scroll(ScrollSpec::default())
            .scroll_bar_styled(ui_kit::scrollbar_style(p, kit))
            .child(inner)
    } else {
        inner
    };
    Some(ui_kit::anchored_popover(
        "profile-picker-popover",
        anchor_key,
        260.0,
        estimated_h,
        win_size,
        p,
        body,
        move |s: &mut S| write(s).picker_open = false,
    ))
}
