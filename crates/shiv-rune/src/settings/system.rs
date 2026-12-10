//! Settings System, Updates, Game Folder, Steam Accounts/Trackers, and Cache Runtime cards.

use std::sync::Arc;

use rune::tok::{radius, type_};
use rune::{El, col, el, icon, row, spacer, text};
use rune_kit::{Button, ButtonVariant, ControlSize, Kit, Progress, State as KitState, Switch};
use shiv_app::runtime::{open_system_link, spawn_open_link};
use shiv_core::steam_user::parse_account_id;

use super::{CARD_TITLE, Hooks, KICKER, MICRO_MONO, SettingsUiState, ViewCtx, discord};
use crate::i18n;
use crate::icons;
use crate::theme::Palette;
use crate::ui_kit::InputSpec;
use crate::updater::{RELEASES_URL, UpdateStatus, UpdaterState};

pub(super) fn system_section<S: 'static>(
    ctx: &ViewCtx<'_>,
    hooks: &Hooks<S>,
    wide: bool,
    select_layer: &mut Vec<El>,
) -> El {
    let p = ctx.p;
    let game_panel = game_folder_section(ctx, hooks);
    let steam_panel = steam_trackers_section(ctx, hooks);
    let discord_panel = discord::discord_rpc_section(ctx, hooks, select_layer);
    let updates_panel = updates_section(ctx, hooks);
    let uri_panel = cfg!(any(target_os = "linux", windows)).then(|| uri_handler_card(ctx, hooks));
    let sources_panel = registries_shortcut_row(ctx, hooks);
    let runtime_panel = runtime_card(ctx);

    let body = if wide {
        row()
            .key("settings-bento-bottom")
            .w_full()
            .gap(16.0)
            .child(
                col()
                    .grow(1.0)
                    .min_w(0.0)
                    .shrink()
                    .gap(14.0)
                    .child(game_panel)
                    .child(steam_panel)
                    .child(discord_panel),
            )
            .child({
                let right = col()
                    .grow(1.0)
                    .min_w(0.0)
                    .shrink()
                    .gap(14.0)
                    .child(updates_panel);
                let right = if let Some(u) = uri_panel {
                    right.child(u)
                } else {
                    right
                };
                right.child(sources_panel).child(runtime_panel)
            })
    } else {
        let narrow = col()
            .w_full()
            .gap(14.0)
            .child(game_panel)
            .child(steam_panel)
            .child(discord_panel)
            .child(updates_panel);
        let narrow = if let Some(u) = uri_panel {
            narrow.child(u)
        } else {
            narrow
        };
        narrow.child(sources_panel).child(runtime_panel)
    };

    col()
        .key("settings-system-section")
        .w_full()
        .gap(10.0)
        .child(
            text(i18n::settings_section_system())
                .font(KICKER)
                .color(p.text_subtle),
        )
        .child(
            col()
                .w_full()
                .padding(16.0)
                .radius(radius::MD)
                .fill(p.surface)
                .border(1.0, p.border)
                .child(body),
        )
}

fn update_status_summary(
    updater: &UpdaterState,
    p: &Palette,
) -> Option<(String, rune::Color, Option<String>)> {
    match &updater.status {
        UpdateStatus::Idle => None,
        UpdateStatus::Checking => Some((i18n::updates_checking().to_owned(), p.text_muted, None)),
        UpdateStatus::UpToDate(v) => Some((i18n::updates_up_to_date(v), p.ok, None)),
        UpdateStatus::Available { tag, .. } => Some((
            i18n::updates_available(tag),
            p.accent,
            updater.target_note().map(str::to_owned),
        )),
        UpdateStatus::Downloading { tag, progress_pct } => Some((
            i18n::settings_updates_downloading_pct(tag, *progress_pct),
            p.accent,
            None,
        )),
        UpdateStatus::ReadyToRestart { tag, .. } => {
            Some((i18n::settings_updates_staged_ready(tag), p.ok, None))
        }
        UpdateStatus::Error(err) => Some((err.clone(), p.danger, None)),
    }
}

fn update_action_row<S: 'static>(
    status: &UpdateStatus,
    p: &Palette,
    kit: &Kit,
    hooks: &Hooks<S>,
) -> El {
    let release_url = match status {
        UpdateStatus::Available { url, .. } => Some(url.clone()),
        UpdateStatus::Checking | UpdateStatus::Downloading { .. } => None,
        _ => Some(RELEASES_URL.to_owned()),
    };
    let busy = matches!(
        status,
        UpdateStatus::Checking | UpdateStatus::Downloading { .. }
    );
    let check_cb = hooks.check_updates;
    let mut check_btn = Button::new(if matches!(status, UpdateStatus::Checking) {
        i18n::updates_checking()
    } else {
        i18n::updates_check()
    })
    .variant(ButtonVariant::Outline)
    .control_size(ControlSize::Regular)
    .icon(&icons::REFRESH)
    .on_press(move |s: &mut S| check_cb(s));
    if busy {
        check_btn = check_btn.state(KitState::Disabled);
    }

    let mut action_row = row()
        .w_full()
        .gap(10.0)
        .center_y()
        .child(
            text(i18n::updates_current(env!("CARGO_PKG_VERSION")))
                .font(CARD_TITLE)
                .color(p.text),
        )
        .child(spacer())
        .child(
            el().key("settings-check-update")
                .child(check_btn.build(kit)),
        );

    if let UpdateStatus::Available {
        can_apply: true, ..
    } = status
    {
        let apply_cb = hooks.apply_update;
        action_row = action_row.child(
            el().key("settings-apply-update").child(
                Button::new(i18n::settings_updates_download_apply())
                    .variant(ButtonVariant::Submit)
                    .control_size(ControlSize::Regular)
                    .on_press(move |s: &mut S| apply_cb(s))
                    .build(kit),
            ),
        );
    }
    if let UpdateStatus::ReadyToRestart { tag, .. } = status {
        let restart_cb = hooks.restart_update;
        action_row = action_row.child(
            el().key("settings-restart-update").child(
                Button::new(i18n::updates_restart(tag))
                    .variant(ButtonVariant::Submit)
                    .control_size(ControlSize::Regular)
                    .on_press(move |s: &mut S| restart_cb(s))
                    .build(kit),
            ),
        );
    }
    if let Some(url) = release_url {
        action_row = action_row.child(
            el().key("settings-open-release").child(
                Button::new(i18n::updates_open_release())
                    .variant(ButtonVariant::Ghost)
                    .control_size(ControlSize::Regular)
                    .icon(&icons::EXTERNAL)
                    .on_press(move |_: &mut S| {
                        spawn_open_link(
                            "shiv-rune-release",
                            url.clone(),
                            Arc::new(open_system_link),
                            |_| {},
                        );
                    })
                    .build(kit),
            ),
        );
    }
    action_row
}

fn updates_section<S: 'static>(ctx: &ViewCtx<'_>, hooks: &Hooks<S>) -> El {
    let (p, kit, app) = (ctx.p, ctx.kit, ctx.app);
    let status = &ctx.updater.status;
    let action_row = update_action_row(status, p, kit, hooks);

    let auto_cb = hooks.auto_updates;
    let auto_val = app.auto_check_updates;
    let mut card = col()
        .w_full()
        .gap(10.0)
        .padding(14.0)
        .radius(radius::SM)
        .fill(p.sunken)
        .border(1.0, p.border)
        .child(
            text(i18n::section_updates())
                .font(KICKER)
                .color(p.text_subtle),
        )
        .child(action_row);

    if let Some((line, tone, note)) = update_status_summary(ctx.updater, p) {
        card = card.child(text(line).font(type_::LABEL).color(tone).w_full().wrap());
        if let Some(extra) = note {
            card = card.child(
                text(extra)
                    .font(type_::LABEL)
                    .color(p.text_subtle)
                    .w_full()
                    .wrap(),
            );
        }
    }
    if let UpdateStatus::Downloading { progress_pct, .. } = status {
        card = card.child(
            el().w_full()
                .child(Progress::new(Some(f32::from(*progress_pct) / 100.0)).build(kit)),
        );
    }

    card.child(
        el().key("settings-auto-updates").child(
            Switch::new(auto_val)
                .label(i18n::updates_auto_check())
                .on_toggle(move |s: &mut S| auto_cb(s, !auto_val))
                .build(kit),
        ),
    )
}

fn registries_shortcut_row<S: 'static>(ctx: &ViewCtx<'_>, hooks: &Hooks<S>) -> El {
    let (p, kit, n) = (ctx.p, ctx.kit, ctx.registries_count);
    let open_cb = hooks.open_registries_in_browse;
    row()
        .w_full()
        .padding(14.0)
        .gap(12.0)
        .center_y()
        .radius(radius::SM)
        .fill(p.sunken)
        .border(1.0, p.border)
        .child(icon(&icons::DATABASE, 15.0).color(p.accent))
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(2.0)
                .child(
                    text(i18n::section_sources())
                        .font(KICKER)
                        .color(p.text_subtle),
                )
                .child(
                    text(i18n::settings_sources_configured_count(n))
                        .font(type_::LABEL)
                        .color(p.text_muted),
                ),
        )
        .child(
            el().key("settings-manage-registries").child(
                Button::new(i18n::settings_sources_manage_in_browse())
                    .variant(ButtonVariant::Outline)
                    .control_size(ControlSize::Regular)
                    .on_press(move |s: &mut S| open_cb(s))
                    .build(kit),
            ),
        )
}

fn game_folder_section<S: 'static>(ctx: &ViewCtx<'_>, hooks: &Hooks<S>) -> El {
    let (p, kit, ui, app) = (ctx.p, ctx.kit, ctx.ui, ctx.app);
    let path_line = ui.detected_game_path.as_ref().map_or_else(
        || i18n::game_not_found().to_owned(),
        |path| i18n::game_detected(&path.display().to_string()),
    );

    let browse_cb = hooks.browse_game_path;
    let apply_cb = hooks.apply_game_path;
    let reset_cb = hooks.reset_game_path;

    let input = InputSpec::new(
        "settings-game-path-input",
        &ui.game_path_input,
        i18n::game_override_placeholder(),
        hooks.game_path_edit,
    )
    .label(i18n::settings_game_folder_label())
    .invalid(ui.game_path_error.is_some())
    .on_submit(move |s: &mut S, _| apply_cb(s))
    .build(p, kit);

    let browse_btn = el().key("settings-game-browse").child(
        Button::new(i18n::game_browse())
            .variant(ButtonVariant::Outline)
            .control_size(ControlSize::Regular)
            .icon(&icons::FOLDER)
            .on_press(move |s: &mut S| browse_cb(s))
            .build(kit),
    );
    let apply_btn = el().key("settings-game-apply").child(
        Button::new(i18n::game_apply())
            .variant(ButtonVariant::Outline)
            .control_size(ControlSize::Regular)
            .on_press(move |s: &mut S| apply_cb(s))
            .build(kit),
    );
    let reset_btn = {
        let mut btn = Button::new(i18n::game_reset())
            .variant(ButtonVariant::Ghost)
            .control_size(ControlSize::Regular)
            .on_press(move |s: &mut S| reset_cb(s));
        if app.game_path_override.is_none() {
            btn = btn.state(KitState::Disabled);
        }
        el().key("settings-game-reset").child(btn.build(kit))
    };

    let mut card = col()
        .w_full()
        .gap(10.0)
        .padding(14.0)
        .radius(radius::SM)
        .fill(p.sunken)
        .border(1.0, p.border)
        .child(text(i18n::section_game()).font(KICKER).color(p.text_subtle))
        .child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .child(icon(&icons::FOLDER, 15.0).color(p.accent))
                .child(
                    text(path_line)
                        .font(type_::LABEL.mono())
                        .color(if ui.detected_game_path.is_some() {
                            p.text
                        } else {
                            p.text_muted
                        })
                        .grow(1.0)
                        .min_w(0.0)
                        .shrink()
                        .wrap(),
                ),
        )
        .child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .child(el().grow(1.0).min_w(0.0).child(input))
                .child(browse_btn)
                .child(apply_btn)
                .child(reset_btn),
        );

    if let Some(err) = &ui.game_path_error {
        card = card.child(
            text(err.clone())
                .font(type_::LABEL)
                .color(p.danger)
                .w_full()
                .wrap(),
        );
    }

    card.child(launch_switches(
        kit,
        app.auto_fix_mods,
        app.close_on_launch,
        hooks,
    ))
}

fn launch_switches<S: 'static>(kit: &Kit, af_val: bool, col_val: bool, hooks: &Hooks<S>) -> El {
    let af_cb = hooks.auto_fix_mods;
    let col_cb = hooks.close_on_launch;
    col()
        .w_full()
        .gap(8.0)
        .child(
            el().key("settings-auto-fix-mods").child(
                Switch::new(af_val)
                    .label(i18n::repair_auto_fix_toggle())
                    .on_toggle(move |s: &mut S| af_cb(s, !af_val))
                    .build(kit),
            ),
        )
        .child(
            el().key("settings-close-on-launch").child(
                Switch::new(col_val)
                    .label(i18n::settings_close_on_launch())
                    .on_toggle(move |s: &mut S| col_cb(s, !col_val))
                    .build(kit),
            ),
        )
}

fn steam_trackers_section<S: 'static>(ctx: &ViewCtx<'_>, hooks: &Hooks<S>) -> El {
    let (p, kit, ui, app) = (ctx.p, ctx.kit, ctx.ui, ctx.app);
    let detected = ui.steam_accounts.first().map(|a| a.account_id);
    let resolved = app.resolved_account_id(detected);

    let raw_input = ui.steam_id_input.text.trim();
    let input_valid = raw_input.is_empty() || parse_account_id(raw_input).is_some();
    let status_el = if !input_valid {
        text(i18n::trackers_invalid())
            .font(type_::LABEL)
            .color(p.danger)
    } else if let Some(id) = resolved {
        text(i18n::trackers_resolved(id))
            .font(MICRO_MONO)
            .color(p.ok)
    } else {
        text(i18n::trackers_none_detected())
            .font(type_::LABEL)
            .color(p.text_muted)
    };

    let apply_cb = hooks.apply_steam_id;
    let clear_cb = hooks.clear_steam_id;

    let input = InputSpec::new(
        "settings-steam-id-input",
        &ui.steam_id_input,
        i18n::trackers_override_placeholder(),
        hooks.steam_id_edit,
    )
    .label(i18n::settings_trackers_override_label())
    .invalid(!input_valid)
    .on_submit(move |s: &mut S, _| apply_cb(s))
    .build(p, kit);

    col()
        .w_full()
        .gap(10.0)
        .padding(14.0)
        .radius(radius::SM)
        .fill(p.sunken)
        .border(1.0, p.border)
        .child(
            text(i18n::settings_section_steam_account())
                .font(KICKER)
                .color(p.text_subtle),
        )
        .child(steam_account_row(
            p,
            kit,
            ui,
            resolved,
            hooks.rescan_steam,
            hooks.pick_steam_account,
        ))
        .child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .child(el().grow(1.0).min_w(0.0).child(input))
                .child(
                    el().key("settings-steam-apply").child(
                        Button::new(i18n::game_apply())
                            .variant(ButtonVariant::Outline)
                            .control_size(ControlSize::Regular)
                            .on_press(move |s: &mut S| apply_cb(s))
                            .build(kit),
                    ),
                )
                .child({
                    let mut btn = Button::new(i18n::game_reset())
                        .variant(ButtonVariant::Ghost)
                        .control_size(ControlSize::Regular)
                        .on_press(move |s: &mut S| clear_cb(s));
                    if app.tracker.player_id_override.is_none() {
                        btn = btn.state(KitState::Disabled);
                    }
                    el().key("settings-steam-clear").child(btn.build(kit))
                }),
        )
        .child(status_el)
}

fn steam_account_row<S: 'static>(
    p: &Palette,
    kit: &Kit,
    ui: &SettingsUiState,
    resolved: Option<u32>,
    rescan_cb: fn(&mut S),
    pick_cb: fn(&mut S, u32),
) -> El {
    let detected_line = ui.steam_accounts.first().map_or_else(
        || i18n::trackers_none_detected().to_owned(),
        |acc| i18n::trackers_detected(&acc.display_label()),
    );
    let mut acc_row = row().w_full().gap(8.0).center_y().child(
        row()
            .gap(8.0)
            .center_y()
            .grow(1.0)
            .min_w(0.0)
            .shrink()
            .child(icon(&icons::USER, 15.0).color(p.accent))
            .child(
                text(detected_line)
                    .font(type_::LABEL)
                    .color(p.text)
                    .shrink()
                    .truncate(),
            ),
    );
    for acc in ui.steam_accounts.iter().take(4) {
        let aid = acc.account_id;
        let selected = resolved == Some(aid);
        acc_row = acc_row.child(
            el().key(format!("steam-acc-{aid}"))
                .h(26.0)
                .px(10.0)
                .center()
                .radius(radius::SM)
                .fill(if selected { p.accent_soft } else { p.pill })
                .border(1.0, if selected { p.accent } else { p.border })
                .hover_fill(p.pill_hover)
                .child(
                    text(acc.display_label())
                        .font(MICRO_MONO)
                        .color(if selected { p.accent } else { p.text_muted }),
                )
                .on_press(move |s: &mut S| pick_cb(s, aid)),
        );
    }
    acc_row.child(
        el().key("settings-steam-rescan").child(
            Button::new(i18n::trackers_rescan())
                .variant(ButtonVariant::Ghost)
                .control_size(ControlSize::Small)
                .icon(&icons::REFRESH)
                .on_press(move |s: &mut S| rescan_cb(s))
                .build(kit),
        ),
    )
}

fn uri_handler_card<S: 'static>(ctx: &ViewCtx<'_>, hooks: &Hooks<S>) -> El {
    let (p, kit, ui) = (ctx.p, ctx.kit, ctx.ui);
    let toggle_cb = hooks.toggle_uri_handler;
    let status_text = if ui.uri_registered {
        i18n::settings_uri_registered()
    } else {
        i18n::settings_uri_unregistered()
    };
    let btn_label = if ui.uri_registered {
        i18n::settings_uri_unregister_btn()
    } else {
        i18n::settings_uri_register_btn()
    };
    let mut btn = Button::new(btn_label)
        .variant(if ui.uri_registered {
            ButtonVariant::Ghost
        } else {
            ButtonVariant::Outline
        })
        .control_size(ControlSize::Regular)
        .on_press(move |s: &mut S| toggle_cb(s));
    if ui.uri_busy {
        btn = btn.state(KitState::Disabled);
    }

    let mut card = col()
        .w_full()
        .gap(8.0)
        .padding(14.0)
        .radius(radius::SM)
        .fill(p.sunken)
        .border(1.0, p.border)
        .child(
            row()
                .w_full()
                .gap(12.0)
                .center_y()
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(2.0)
                        .child(
                            text(i18n::settings_uri_kicker())
                                .font(KICKER)
                                .color(p.text_subtle),
                        )
                        .child(
                            text(status_text)
                                .font(type_::LABEL)
                                .color(if ui.uri_registered {
                                    p.ok
                                } else {
                                    p.text_muted
                                })
                                .w_full()
                                .wrap(),
                        ),
                )
                .child(el().key("settings-uri-toggle").child(btn.build(kit))),
        );
    if let Some(err) = &ui.uri_error {
        card = card.child(
            text(err.clone())
                .font(type_::LABEL)
                .color(p.danger)
                .w_full()
                .wrap(),
        );
    }
    card
}

fn runtime_card(ctx: &ViewCtx<'_>) -> El {
    let (browse_px, preview_px) = ctx.cache_counts;
    let p = ctx.p;
    col()
        .w_full()
        .gap(6.0)
        .padding(14.0)
        .radius(radius::SM)
        .fill(p.sunken)
        .border(1.0, p.border)
        .child(
            text(i18n::section_runtime())
                .font(KICKER)
                .color(p.text_subtle),
        )
        .child(
            text(i18n::runtime_summary(browse_px, preview_px))
                .font(type_::BODY.mono())
                .color(p.text_muted)
                .w_full()
                .wrap(),
        )
}
