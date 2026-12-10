//! Settings card for Deadlock Discord Rich Presence.

use rune::tok::{radius, type_};
use rune::{El, col, el, row, spacer, text};
use rune_kit::{Button, ButtonVariant, ControlSize, Select, SelectAppearance, Switch};
use shiv_app::rpc::RpcStatus;
use shiv_core::settings::HeroPortraitStyle;
use shiv_core::steam_user::TrackerSite;

use super::{Hooks, KICKER, MICRO_MONO, ViewCtx};
use crate::i18n;
use crate::icons;
use crate::theme::Palette;

fn rpc_status_line(status: &RpcStatus, p: &Palette) -> (String, rune::Color) {
    match status {
        RpcStatus::Disabled => (i18n::settings_rpc_off().to_owned(), p.text_subtle),
        RpcStatus::Idle => (i18n::settings_rpc_status_idle().to_owned(), p.text_muted),
        RpcStatus::WaitingForLog => (i18n::settings_rpc_status_waiting_log().to_owned(), p.accent),
        RpcStatus::ConnectingDiscord { summary } => {
            (i18n::settings_rpc_status_connecting(summary), p.text_muted)
        }
        RpcStatus::Connected { summary } => (i18n::settings_rpc_status_connected(summary), p.ok),
    }
}

pub(super) fn discord_rpc_section<S: 'static>(
    ctx: &ViewCtx<'_>,
    hooks: &Hooks<S>,
    select_layer: &mut Vec<El>,
) -> El {
    let (p, kit, ui, app) = (ctx.p, ctx.kit, ctx.ui, ctx.app);
    let rpc = &app.discord_rpc;
    let (status_text, status_color) = rpc_status_line(&ui.rpc_status, p);

    let on_enabled = hooks.rpc_enabled;
    let enabled = rpc.enabled;
    let on_hero_img = hooks.rpc_show_hero_image;
    let show_hero = rpc.show_hero_image;
    let on_timer = hooks.rpc_show_match_timer;
    let show_timer = rpc.show_match_timer;

    col()
        .key("settings-discord-rpc")
        .w_full()
        .gap(10.0)
        .padding(14.0)
        .radius(radius::SM)
        .fill(p.sunken)
        .border(1.0, p.border)
        .child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .child(
                    text(i18n::settings_rpc_kicker())
                        .font(KICKER)
                        .color(p.text_subtle),
                )
                .child(spacer())
                .child(
                    text(status_text)
                        .font(MICRO_MONO)
                        .color(status_color)
                        .shrink()
                        .truncate(),
                ),
        )
        .child(
            el().key("settings-rpc-enabled").child(
                Switch::new(enabled)
                    .label(i18n::settings_rpc_enable())
                    .on_toggle(move |s: &mut S| on_enabled(s, !enabled))
                    .build(kit),
            ),
        )
        .child(
            row()
                .w_full()
                .gap(16.0)
                .center_y()
                .child(
                    el().key("settings-rpc-hero").child(
                        Switch::new(show_hero)
                            .label(i18n::settings_rpc_show_hero())
                            .on_toggle(move |s: &mut S| on_hero_img(s, !show_hero))
                            .build(kit),
                    ),
                )
                .child(
                    el().key("settings-rpc-timer").child(
                        Switch::new(show_timer)
                            .label(i18n::settings_rpc_show_timer())
                            .on_toggle(move |s: &mut S| on_timer(s, !show_timer))
                            .build(kit),
                    ),
                ),
        )
        .child(portrait_style_row(ctx, hooks, select_layer))
        .child(profile_button_row(ctx, hooks, select_layer))
        .child(steam_launch_hint_box(ctx, hooks))
}

fn portrait_style_row<S: 'static>(
    ctx: &ViewCtx<'_>,
    hooks: &Hooks<S>,
    select_layer: &mut Vec<El>,
) -> El {
    let (p, kit, ui, rpc) = (ctx.p, ctx.kit, ctx.ui, &ctx.app.discord_rpc);
    let portrait_labels: Vec<&'static str> = HeroPortraitStyle::ALL
        .into_iter()
        .map(HeroPortraitStyle::label)
        .collect();
    let on_portrait = hooks.rpc_portrait_style;
    let on_toggle_portrait = hooks.toggle_rpc_portrait_dropdown;
    let on_close_portrait = hooks.close_rpc_portrait_dropdown;

    let portrait_select = Select::new("settings-rpc-portrait-dd", &portrait_labels)
        .appearance(SelectAppearance::Field)
        .width(180.0)
        .current(Some(rpc.hero_portrait_style.label()))
        .label(i18n::settings_rpc_portrait_style())
        .open(ui.rpc_portrait_dropdown_open)
        .on_toggle(move |s: &mut S| on_toggle_portrait(s))
        .on_close(move |s: &mut S| on_close_portrait(s))
        .on_choose(move |s: &mut S, val: &str, _| {
            on_close_portrait(s);
            if let Some(&style) = HeroPortraitStyle::ALL.iter().find(|s| s.label() == val) {
                on_portrait(s, style);
            }
        })
        .build(kit, select_layer);

    row()
        .w_full()
        .gap(12.0)
        .center_y()
        .child(
            text(i18n::settings_rpc_portrait_style())
                .font(type_::LABEL)
                .color(p.text),
        )
        .child(spacer())
        .child(el().key("settings-rpc-portrait").child(portrait_select))
}

fn profile_button_row<S: 'static>(
    ctx: &ViewCtx<'_>,
    hooks: &Hooks<S>,
    select_layer: &mut Vec<El>,
) -> El {
    let (p, kit, ui, rpc) = (ctx.p, ctx.kit, ctx.ui, &ctx.app.discord_rpc);
    let off_label = i18n::settings_rpc_off();
    let mut profile_entries: Vec<(&'static str, Option<TrackerSite>)> =
        Vec::with_capacity(TrackerSite::ALL.len() + 1);
    profile_entries.push((off_label, None));
    for site in TrackerSite::ALL {
        profile_entries.push((site.label(), Some(site)));
    }
    let profile_labels: Vec<&'static str> = profile_entries.iter().map(|(l, _)| *l).collect();
    let current_profile_label = rpc
        .profile_button_site
        .map_or(off_label, TrackerSite::label);
    let on_profile_site = hooks.rpc_profile_site;
    let on_toggle_profile = hooks.toggle_rpc_profile_dropdown;
    let on_close_profile = hooks.close_rpc_profile_dropdown;

    let profile_select = Select::new("settings-rpc-profile-dd", &profile_labels)
        .appearance(SelectAppearance::Field)
        .width(180.0)
        .current(Some(current_profile_label))
        .label(i18n::settings_rpc_profile_button())
        .open(ui.rpc_profile_dropdown_open)
        .on_toggle(move |s: &mut S| on_toggle_profile(s))
        .on_close(move |s: &mut S| on_close_profile(s))
        .on_choose(move |s: &mut S, val: &str, _| {
            on_close_profile(s);
            if let Some((_, site)) = profile_entries.iter().find(|(lbl, _)| *lbl == val) {
                on_profile_site(s, *site);
            }
        })
        .build(kit, select_layer);

    row()
        .w_full()
        .gap(12.0)
        .center_y()
        .child(
            text(i18n::settings_rpc_profile_button())
                .font(type_::LABEL)
                .color(p.text),
        )
        .child(spacer())
        .child(el().key("settings-rpc-profile").child(profile_select))
}

fn steam_launch_hint_box<S: 'static>(ctx: &ViewCtx<'_>, hooks: &Hooks<S>) -> El {
    let (p, kit, ui) = (ctx.p, ctx.kit, ctx.ui);
    let copy_cb = hooks.copy_rpc_steam_cmd;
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

    col()
        .w_full()
        .gap(6.0)
        .padding(10.0)
        .radius(radius::SM)
        .fill(p.surface)
        .border(1.0, p.border)
        .child(
            text(i18n::settings_rpc_steam_hint())
                .font(type_::LABEL)
                .color(p.text_muted)
                .w_full()
                .wrap(),
        )
        .child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .child(
                    text(ui.rpc_steam_launch_cmd.clone())
                        .font(MICRO_MONO)
                        .color(p.text)
                        .grow(1.0)
                        .min_w(0.0)
                        .shrink()
                        .wrap(),
                )
                .child(el().key("settings-rpc-copy-cmd").child(copy_btn)),
        )
}
