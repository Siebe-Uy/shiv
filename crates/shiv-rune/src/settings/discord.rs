//! Settings Integrations page: Steam Account and Discord Rich Presence built on `settings/kit.rs`.

use rune::tok::radius;
use rune::{Cursor, El, col, el, icon, row, text};
use rune_kit::{Button, ButtonVariant, ControlSize, Kit, State as KitState};
use shiv_app::rpc::RpcStatus;
use shiv_core::settings::HeroPortraitStyle;
use shiv_core::steam_user::{TrackerSite, parse_account_id};

use super::kit::{
    HELPER, INSET, MONO_SMALL, ROW_LABEL, card, choice_popover, footnote, page, popup_button,
    row_frame, section, setting_row, setting_row_leading, switch_control,
};
use super::{HiddenSection, Hooks, MICRO_MONO, SettingsPopover, SettingsUiState, ViewCtx};
use crate::i18n;
use crate::icons;
use crate::theme::Palette;
use crate::ui_kit::InputSpec;

const PORTRAIT_ANCHOR: &str = "settings-rpc-portrait-popup";
const PROFILE_ANCHOR: &str = "settings-rpc-profile-popup";

pub(super) fn integrations_page<S: 'static>(
    ctx: &ViewCtx<'_>,
    hooks: &Hooks<S>,
    select_layer: &mut Vec<El>,
) -> El {
    page([
        steam_account_section(ctx, hooks),
        tracker_links_section(ctx, hooks),
        discord_rpc_section(ctx, hooks, select_layer),
    ])
}

fn tracker_links_section<S: 'static>(ctx: &ViewCtx<'_>, hooks: &Hooks<S>) -> El {
    let (p, kit, app) = (ctx.p, ctx.kit, ctx.app);
    let on_toggle_master = hooks.toggle_section;
    let shown = !app.hidden.tracker_links;
    let mut rows = vec![setting_row_leading(
        icon(&icons::EXTERNAL, 15.0).color(if shown { p.accent } else { p.text_subtle }),
        i18n::trackers_show_panel(),
        "",
        switch_control(
            "settings-show-trackers",
            shown,
            i18n::trackers_show_panel(),
            false,
            kit,
            move |s: &mut S| on_toggle_master(s, HiddenSection::TrackerLinks, !shown),
        ),
        p,
    )];

    if shown {
        let toggle_site = hooks.toggle_tracker_site;
        for site in TrackerSite::ALL {
            let on = app.tracker.is_site_visible(site);
            rows.push(setting_row_leading(
                icons::tracker_favicon_el(site, 17.0),
                site.label(),
                "",
                switch_control(
                    format!("tracker-toggle-{}", site.id()),
                    on,
                    site.label(),
                    false,
                    kit,
                    move |s: &mut S| toggle_site(s, site, !on),
                ),
                p,
            ));
        }
    }

    section(i18n::settings_label_tracker_links(), [card(rows, p)], p)
}

fn steam_account_section<S: 'static>(ctx: &ViewCtx<'_>, hooks: &Hooks<S>) -> El {
    let (p, kit, ui, app) = (ctx.p, ctx.kit, ctx.ui, ctx.app);
    let detected = ui.steam_accounts.first().map(|a| a.account_id);
    let resolved = app.resolved_account_id(detected);

    let raw_input = ui.steam_id_input.text.trim();
    let input_valid = raw_input.is_empty() || parse_account_id(raw_input).is_some();

    let detected_line = ui.steam_accounts.first().map_or_else(
        || i18n::trackers_none_detected().to_owned(),
        |acc| i18n::trackers_detected(&acc.display_label()),
    );
    let rescan_cb = hooks.rescan_steam;
    let rescan_btn = el().key("settings-steam-rescan").child(
        Button::new(i18n::trackers_rescan())
            .variant(ButtonVariant::Ghost)
            .control_size(ControlSize::Small)
            .icon(&icons::REFRESH)
            .on_press(move |s: &mut S| rescan_cb(s))
            .build(kit),
    );
    let status_row = setting_row_leading(
        icon(&icons::USER, 15.0).color(p.accent),
        i18n::settings_label_steam_account(),
        &detected_line,
        rescan_btn,
        p,
    );

    let mut rows = vec![status_row];
    if !ui.steam_accounts.is_empty() {
        rows.push(steam_accounts_strip(
            p,
            ui,
            resolved,
            hooks.pick_steam_account,
        ));
    }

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
    .height(32.0)
    .on_submit(move |s: &mut S, _| apply_cb(s))
    .build(p, kit);

    let mut clear_btn = Button::new(i18n::game_reset())
        .variant(ButtonVariant::Ghost)
        .control_size(ControlSize::Small)
        .on_press(move |s: &mut S| clear_cb(s));
    if app.tracker.player_id_override.is_none() {
        clear_btn = clear_btn.state(KitState::Disabled);
    }

    let mut override_block = col().w_full().gap(8.0).px(INSET).py(10.0).child(
        row()
            .w_full()
            .gap(8.0)
            .center_y()
            .child(el().grow(1.0).min_w(0.0).child(input))
            .child(
                el().key("settings-steam-apply").child(
                    Button::new(i18n::game_apply())
                        .variant(ButtonVariant::Outline)
                        .control_size(ControlSize::Small)
                        .on_press(move |s: &mut S| apply_cb(s))
                        .build(kit),
                ),
            )
            .child(el().key("settings-steam-clear").child(clear_btn.build(kit))),
    );
    if !input_valid {
        override_block = override_block.child(
            text(i18n::trackers_invalid())
                .font(HELPER)
                .color(p.danger)
                .w_full()
                .wrap(),
        );
    } else if let Some(id) = resolved {
        override_block = override_block.child(
            text(i18n::trackers_resolved(id))
                .font(MONO_SMALL)
                .color(p.ok),
        );
    }
    rows.push(override_block);

    section(i18n::settings_label_steam_account(), [card(rows, p)], p)
}

fn steam_accounts_strip<S: 'static>(
    p: &Palette,
    ui: &SettingsUiState,
    resolved: Option<u32>,
    pick_cb: fn(&mut S, u32),
) -> El {
    let mut strip = row().w_full().px(INSET).py(8.0).gap(6.0).center_y();
    for acc in ui.steam_accounts.iter().take(4) {
        let aid = acc.account_id;
        let selected = resolved == Some(aid);
        strip = strip.child(
            el().key(format!("steam-acc-{aid}"))
                .h(26.0)
                .px(10.0)
                .center()
                .cursor(Cursor::Pointer)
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
    strip
}

fn rpc_status_line(status: &RpcStatus, p: &Palette) -> (String, rune::Color) {
    match status {
        RpcStatus::Disabled => (i18n::settings_rpc_off().to_owned(), p.text_subtle),
        RpcStatus::Idle => (i18n::settings_rpc_status_idle().to_owned(), p.text_muted),
        RpcStatus::WaitingForLog => (i18n::settings_rpc_status_waiting_log().to_owned(), p.warn),
        RpcStatus::ConnectingDiscord { summary } => {
            (i18n::settings_rpc_status_connecting(summary), p.warn)
        }
        RpcStatus::Connected { summary } => (i18n::settings_rpc_status_connected(summary), p.ok),
    }
}

fn push_rpc_popover<S: 'static>(
    ctx: &ViewCtx<'_>,
    hooks: &Hooks<S>,
    off_label: &str,
    select_layer: &mut Vec<El>,
) {
    let (p, kit, rpc) = (ctx.p, ctx.kit, &ctx.app.discord_rpc);
    match ctx.ui.open_popover {
        Some(SettingsPopover::RpcPortrait) => {
            let entries: Vec<(String, HeroPortraitStyle)> = HeroPortraitStyle::ALL
                .into_iter()
                .map(|s| (s.label().to_owned(), s))
                .collect();
            let on_portrait = hooks.rpc_portrait_style;
            select_layer.push(choice_popover(
                "settings-rpc-portrait-popover",
                PORTRAIT_ANCHOR,
                216.0,
                ctx.window_size,
                p,
                kit,
                &entries,
                &rpc.hero_portrait_style,
                move |s: &mut S, style, _| on_portrait(s, style),
                hooks.close_popover,
            ));
        }
        Some(SettingsPopover::RpcProfile) => {
            let mut entries: Vec<(String, Option<TrackerSite>)> =
                Vec::with_capacity(TrackerSite::ALL.len() + 1);
            entries.push((off_label.to_owned(), None));
            for site in TrackerSite::ALL {
                entries.push((site.label().to_owned(), Some(site)));
            }
            let on_site = hooks.rpc_profile_site;
            select_layer.push(choice_popover(
                "settings-rpc-profile-popover",
                PROFILE_ANCHOR,
                216.0,
                ctx.window_size,
                p,
                kit,
                &entries,
                &rpc.profile_button_site,
                move |s: &mut S, site, _| on_site(s, site),
                hooks.close_popover,
            ));
        }
        _ => {}
    }
}

fn rpc_enable_row<S: 'static>(ctx: &ViewCtx<'_>, hooks: &Hooks<S>) -> El {
    let (p, kit, ui, enabled) = (ctx.p, ctx.kit, ctx.ui, ctx.app.discord_rpc.enabled);
    let on_enabled = hooks.rpc_enabled;
    let (status_text, status_color) = rpc_status_line(&ui.rpc_status, p);
    row_frame(true)
        .child(
            col()
                .grow(1.0)
                .shrink()
                .min_w(0.0)
                .gap(2.0)
                .child(
                    text(i18n::settings_rpc_enable())
                        .font(ROW_LABEL)
                        .color(p.text)
                        .w_full()
                        .wrap(),
                )
                .child(
                    text(status_text)
                        .font(HELPER)
                        .color(status_color)
                        .w_full()
                        .wrap(),
                ),
        )
        .child(switch_control(
            "settings-rpc-enabled",
            enabled,
            i18n::settings_rpc_enable(),
            false,
            kit,
            move |s: &mut S| on_enabled(s, !enabled),
        ))
}

fn discord_rpc_section<S: 'static>(
    ctx: &ViewCtx<'_>,
    hooks: &Hooks<S>,
    select_layer: &mut Vec<El>,
) -> El {
    let (p, kit, ui, app) = (ctx.p, ctx.kit, ctx.ui, ctx.app);
    let rpc = &app.discord_rpc;
    let mut rows = vec![rpc_enable_row(ctx, hooks)];
    if !rpc.enabled {
        return section(i18n::settings_label_discord_rpc(), [card(rows, p)], p);
    }

    let on_hero_img = hooks.rpc_show_hero_image;
    let show_hero = rpc.show_hero_image;
    let on_timer = hooks.rpc_show_match_timer;
    let show_timer = rpc.show_match_timer;

    let toggle_pop = hooks.toggle_popover;
    let portrait_btn = popup_button(
        PORTRAIT_ANCHOR,
        rpc.hero_portrait_style.label(),
        None,
        p,
        move |s: &mut S| toggle_pop(s, SettingsPopover::RpcPortrait),
    );

    let off_label = i18n::settings_rpc_off();
    let current_profile_label = rpc
        .profile_button_site
        .map_or(off_label, TrackerSite::label);
    let profile_btn = popup_button(
        PROFILE_ANCHOR,
        current_profile_label,
        None,
        p,
        move |s: &mut S| toggle_pop(s, SettingsPopover::RpcProfile),
    );

    push_rpc_popover(ctx, hooks, off_label, select_layer);

    rows.extend([
        setting_row(
            i18n::settings_rpc_show_hero(),
            "",
            switch_control(
                "settings-rpc-hero",
                show_hero,
                i18n::settings_rpc_show_hero(),
                false,
                kit,
                move |s: &mut S| on_hero_img(s, !show_hero),
            ),
            p,
        ),
        setting_row(
            i18n::settings_rpc_show_timer(),
            "",
            switch_control(
                "settings-rpc-timer",
                show_timer,
                i18n::settings_rpc_show_timer(),
                false,
                kit,
                move |s: &mut S| on_timer(s, !show_timer),
            ),
            p,
        ),
        setting_row(i18n::settings_rpc_portrait_style(), "", portrait_btn, p),
        setting_row(i18n::settings_rpc_profile_button(), "", profile_btn, p),
        steam_launch_cmd_row(p, kit, ui, hooks.copy_rpc_steam_cmd),
    ]);

    section(
        i18n::settings_label_discord_rpc(),
        [card(rows, p), footnote(i18n::settings_rpc_steam_hint(), p)],
        p,
    )
}

fn steam_launch_cmd_row<S: 'static>(
    p: &Palette,
    kit: &Kit,
    ui: &SettingsUiState,
    copy_cb: fn(&mut S),
) -> El {
    let copy_btn = Button::new(if ui.rpc_cmd_copied {
        i18n::settings_rpc_copied()
    } else {
        i18n::settings_rpc_copy()
    })
    .variant(ButtonVariant::Outline)
    .control_size(ControlSize::Small)
    .icon(if ui.rpc_cmd_copied {
        &icons::CHECK
    } else {
        &icons::COPY
    })
    .on_press(move |s: &mut S| copy_cb(s))
    .build(kit);

    row()
        .w_full()
        .px(INSET)
        .py(8.0)
        .gap(10.0)
        .center_y()
        .child(
            text(ui.rpc_steam_launch_cmd.clone())
                .font(MONO_SMALL)
                .color(p.text_muted)
                .grow(1.0)
                .min_w(0.0)
                .shrink()
                .wrap(),
        )
        .child(el().key("settings-rpc-copy-cmd").child(copy_btn))
}
