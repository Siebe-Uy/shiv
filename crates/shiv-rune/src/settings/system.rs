//! Settings Game and Updates pages built on `settings/kit.rs`.

use std::sync::Arc;

use rune::{El, col, el, icon, row, text};
use rune_kit::{Button, ButtonVariant, ControlSize, Kit, Progress, State as KitState};
use shiv_app::runtime::{open_system_link, spawn_open_link};

use super::kit::{
    ChipTone, HELPER, INSET, MONO_SMALL, ROW_LABEL, card, disclosure_row, page, row_frame, section,
    setting_row, setting_row_leading, state_chip, switch_control,
};
use super::{Hooks, ViewCtx};
use crate::i18n;
use crate::icons;
use crate::theme::Palette;
use crate::ui_kit::InputSpec;
use crate::updater::{RELEASES_URL, UpdateStatus, UpdaterState};

pub(super) fn game_page<S: 'static>(ctx: &ViewCtx<'_>, hooks: &Hooks<S>) -> El {
    let p = ctx.p;
    let mut sections = vec![
        game_folder_section(ctx, hooks),
        launch_behavior_section(ctx, hooks),
    ];

    let mut browser_rows = Vec::new();
    if cfg!(any(target_os = "linux", windows)) {
        browser_rows.push(uri_handler_row(ctx, hooks));
        if let Some(err) = &ctx.ui.uri_error {
            browser_rows.push(
                row_frame(false).child(
                    text(err.clone())
                        .font(HELPER)
                        .color(p.danger)
                        .w_full()
                        .wrap(),
                ),
            );
        }
    }
    browser_rows.push(registries_disclosure_row(ctx, hooks));
    sections.push(section(
        i18n::settings_label_mod_sources(),
        [card(browser_rows, p)],
        p,
    ));

    page(sections)
}

pub(super) fn updates_page<S: 'static>(ctx: &ViewCtx<'_>, hooks: &Hooks<S>) -> El {
    let p = ctx.p;
    page([updates_section(ctx, hooks), runtime_section(ctx, p)])
}

fn game_folder_section<S: 'static>(ctx: &ViewCtx<'_>, hooks: &Hooks<S>) -> El {
    let (p, kit, ui, app) = (ctx.p, ctx.kit, ctx.ui, ctx.app);
    let path_line = ui.detected_game_path.as_ref().map_or_else(
        || i18n::game_not_found().to_owned(),
        |path| i18n::game_detected(&path.display().to_string()),
    );
    let (chip_label, chip_tone) = if ui.detected_game_path.is_some() {
        (i18n::settings_state_detected(), ChipTone::Good)
    } else {
        (i18n::settings_state_not_found(), ChipTone::Attention)
    };

    let status_row = setting_row_leading(
        icon(&icons::FOLDER, 15.0).color(p.accent),
        i18n::settings_game_folder_label(),
        &path_line,
        state_chip("settings-game-status", chip_label, chip_tone, p),
        p,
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
    .height(32.0)
    .on_submit(move |s: &mut S, _| apply_cb(s))
    .build(p, kit);

    let browse_btn = el().key("settings-game-browse").child(
        Button::new(i18n::game_browse())
            .variant(ButtonVariant::Outline)
            .control_size(ControlSize::Small)
            .icon(&icons::FOLDER)
            .on_press(move |s: &mut S| browse_cb(s))
            .build(kit),
    );
    let apply_btn = el().key("settings-game-apply").child(
        Button::new(i18n::game_apply())
            .variant(ButtonVariant::Outline)
            .control_size(ControlSize::Small)
            .on_press(move |s: &mut S| apply_cb(s))
            .build(kit),
    );
    let reset_btn = {
        let mut btn = Button::new(i18n::game_reset())
            .variant(ButtonVariant::Ghost)
            .control_size(ControlSize::Small)
            .on_press(move |s: &mut S| reset_cb(s));
        if app.game_path_override.is_none() {
            btn = btn.state(KitState::Disabled);
        }
        el().key("settings-game-reset").child(btn.build(kit))
    };

    let mut override_col = col().w_full().gap(8.0).px(INSET).py(10.0).child(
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
        override_col = override_col.child(
            text(err.clone())
                .font(HELPER)
                .color(p.danger)
                .w_full()
                .wrap(),
        );
    }

    section(
        i18n::settings_label_game_folder(),
        [card([status_row, override_col], p)],
        p,
    )
}

fn launch_behavior_section<S: 'static>(ctx: &ViewCtx<'_>, hooks: &Hooks<S>) -> El {
    let (p, kit, app) = (ctx.p, ctx.kit, ctx.app);
    let af_cb = hooks.auto_fix_mods;
    let af_val = app.auto_fix_mods;
    let col_cb = hooks.close_on_launch;
    let col_val = app.close_on_launch;

    section(
        i18n::settings_label_launch_behavior(),
        [card(
            [
                setting_row(
                    i18n::repair_auto_fix_toggle(),
                    "",
                    switch_control(
                        "settings-auto-fix-mods",
                        af_val,
                        i18n::repair_auto_fix_toggle(),
                        false,
                        kit,
                        move |s: &mut S| af_cb(s, !af_val),
                    ),
                    p,
                ),
                setting_row(
                    i18n::settings_close_on_launch(),
                    "",
                    switch_control(
                        "settings-close-on-launch",
                        col_val,
                        i18n::settings_close_on_launch(),
                        false,
                        kit,
                        move |s: &mut S| col_cb(s, !col_val),
                    ),
                    p,
                ),
            ],
            p,
        )],
        p,
    )
}

fn uri_handler_row<S: 'static>(ctx: &ViewCtx<'_>, hooks: &Hooks<S>) -> El {
    let (p, kit, ui) = (ctx.p, ctx.kit, ctx.ui);
    let toggle_cb = hooks.toggle_uri_handler;
    let status_text = if ui.uri_registered {
        i18n::settings_uri_registered()
    } else {
        i18n::settings_uri_unregistered()
    };
    let (chip_label, chip_tone) = if ui.uri_registered {
        (i18n::settings_state_registered(), ChipTone::Good)
    } else {
        (i18n::settings_state_unregistered(), ChipTone::Off)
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
        .control_size(ControlSize::Small)
        .on_press(move |s: &mut S| toggle_cb(s));
    if ui.uri_busy {
        btn = btn.state(KitState::Disabled);
    }

    let trailing = row()
        .gap(8.0)
        .center_y()
        .child(state_chip("settings-uri-state", chip_label, chip_tone, p))
        .child(el().key("settings-uri-toggle").child(btn.build(kit)));

    setting_row_leading(
        icon(&icons::LINK, 15.0).color(p.accent),
        i18n::settings_label_browser_links(),
        status_text,
        trailing,
        p,
    )
}

fn registries_disclosure_row<S: 'static>(ctx: &ViewCtx<'_>, hooks: &Hooks<S>) -> El {
    let p = ctx.p;
    disclosure_row(
        "settings-manage-registries",
        Some(icon(&icons::DATABASE, 15.0).color(p.accent)),
        i18n::settings_label_mod_sources(),
        &i18n::settings_sources_configured_count(ctx.registries_count),
        i18n::settings_sources_manage_in_browse(),
        p,
        hooks.open_registries_in_browse,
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

fn update_actions<S: 'static>(status: &UpdateStatus, kit: &Kit, hooks: &Hooks<S>) -> El {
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
    .control_size(ControlSize::Small)
    .icon(&icons::REFRESH)
    .on_press(move |s: &mut S| check_cb(s));
    if busy {
        check_btn = check_btn.state(KitState::Disabled);
    }

    let mut actions = row().gap(8.0).center_y().child(
        el().key("settings-check-update")
            .child(check_btn.build(kit)),
    );

    if let UpdateStatus::Available {
        can_apply: true, ..
    } = status
    {
        let apply_cb = hooks.apply_update;
        actions = actions.child(
            el().key("settings-apply-update").child(
                Button::new(i18n::settings_updates_download_apply())
                    .variant(ButtonVariant::Submit)
                    .control_size(ControlSize::Small)
                    .on_press(move |s: &mut S| apply_cb(s))
                    .build(kit),
            ),
        );
    }
    if let UpdateStatus::ReadyToRestart { tag, .. } = status {
        let restart_cb = hooks.restart_update;
        actions = actions.child(
            el().key("settings-restart-update").child(
                Button::new(i18n::updates_restart(tag))
                    .variant(ButtonVariant::Submit)
                    .control_size(ControlSize::Small)
                    .on_press(move |s: &mut S| restart_cb(s))
                    .build(kit),
            ),
        );
    }
    if let Some(url) = release_url {
        actions = actions.child(
            el().key("settings-open-release").child(
                Button::new(i18n::updates_open_release())
                    .variant(ButtonVariant::Ghost)
                    .control_size(ControlSize::Small)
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
    actions
}

fn updates_section<S: 'static>(ctx: &ViewCtx<'_>, hooks: &Hooks<S>) -> El {
    let (p, kit, app) = (ctx.p, ctx.kit, ctx.app);
    let status = &ctx.updater.status;
    let mut rows = vec![setting_row_leading(
        icons::shiv_logo(p, 24.0),
        &i18n::updates_current(env!("CARGO_PKG_VERSION")),
        "",
        update_actions(status, kit, hooks),
        p,
    )];

    if let Some((line, tone, note)) = update_status_summary(ctx.updater, p) {
        let mut status_block = col()
            .w_full()
            .px(INSET)
            .py(10.0)
            .gap(6.0)
            .child(text(line).font(ROW_LABEL).color(tone).w_full().wrap());
        if let Some(extra) = note {
            status_block =
                status_block.child(text(extra).font(HELPER).color(p.text_muted).w_full().wrap());
        }
        if let UpdateStatus::Downloading { progress_pct, .. } = status {
            status_block = status_block.child(
                el().w_full()
                    .child(Progress::new(Some(f32::from(*progress_pct) / 100.0)).build(kit)),
            );
        }
        rows.push(status_block);
    }

    let auto_cb = hooks.auto_updates;
    let auto_val = app.auto_check_updates;
    rows.push(setting_row(
        i18n::updates_auto_check(),
        "",
        switch_control(
            "settings-auto-updates",
            auto_val,
            i18n::updates_auto_check(),
            false,
            kit,
            move |s: &mut S| auto_cb(s, !auto_val),
        ),
        p,
    ));

    section(i18n::settings_label_updates(), [card(rows, p)], p)
}

fn runtime_section(ctx: &ViewCtx<'_>, p: &Palette) -> El {
    let (browse_px, preview_px) = ctx.cache_counts;
    let body = col().w_full().px(INSET).py(10.0).child(
        text(i18n::runtime_summary(browse_px, preview_px))
            .font(MONO_SMALL)
            .color(p.text_muted)
            .w_full()
            .wrap(),
    );
    section(i18n::settings_label_runtime(), [card([body], p)], p)
}
