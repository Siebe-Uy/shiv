//! Settings Game and Updates pages built on `settings/kit.rs`.

use std::sync::{Arc, OnceLock};

use rune::{Cursor, El, col, el, icon, row, spacer, text};
use rune_kit::{Button, ButtonVariant, ControlSize, Kit, Progress, State as KitState};
use shiv_app::changelog::{ChangelogRelease, parse_keep_a_changelog, parse_release_notes};
use shiv_app::runtime::{open_system_link, spawn_open_link};

use super::kit::{
    CARD_RADIUS, ChipTone, GROUP_CAPS, HELPER, INSET, MONO_SMALL, ROW_LABEL, ROW_LABEL_MED, card,
    disclosure_row, footnote, page, row_frame, section, setting_row, setting_row_leading,
    state_chip, switch_control, tint,
};
use super::{Hooks, MICRO_MONO, ViewCtx};
use crate::i18n;
use crate::icons;
use crate::theme::Palette;
use crate::ui_kit::InputSpec;
use crate::updater::{RELEASES_URL, UpdateStatus};

const BUNDLED_CHANGELOG: &str = include_str!("../../../../CHANGELOG.md");
const DEFAULT_VISIBLE_RELEASES: usize = 3;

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
    page([
        updates_section(ctx, hooks),
        changelog_section(ctx, hooks),
        runtime_section(ctx, p),
    ])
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
        [
            card([status_row, override_col], p),
            footnote(i18n::game_override_hint(), p),
        ],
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
                    i18n::settings_game_auto_fix_desc(),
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
                    i18n::settings_game_close_on_launch_desc(),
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

fn update_actions<S: 'static>(status: &UpdateStatus, kit: &Kit, hooks: &Hooks<S>) -> El {
    let release_url = match status {
        UpdateStatus::Available { url, .. } => Some(url.clone()),
        UpdateStatus::Checking
        | UpdateStatus::Downloading { .. }
        | UpdateStatus::Verifying { .. } => None,
        _ => Some(RELEASES_URL.to_owned()),
    };
    let busy = matches!(
        status,
        UpdateStatus::Checking | UpdateStatus::Downloading { .. } | UpdateStatus::Verifying { .. }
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

    if matches!(status, UpdateStatus::Downloading { .. }) {
        let cancel_cb = hooks.cancel_update;
        actions = actions.child(
            el().key("settings-cancel-update").child(
                Button::new(i18n::cancel())
                    .variant(ButtonVariant::Ghost)
                    .control_size(ControlSize::Small)
                    .on_press(move |s: &mut S| cancel_cb(s))
                    .build(kit),
            ),
        );
    }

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

fn update_version_row<S: 'static>(ctx: &ViewCtx<'_>, hooks: &Hooks<S>) -> El {
    let (p, kit) = (ctx.p, ctx.kit);
    let status = &ctx.updater.status;

    let chip = match status {
        UpdateStatus::UpToDate(_) => Some((
            "settings-update-chip",
            i18n::settings_state_up_to_date().to_owned(),
            ChipTone::Good,
        )),
        UpdateStatus::Available { .. } => Some((
            "settings-update-chip",
            i18n::settings_state_update_available().to_owned(),
            ChipTone::Attention,
        )),
        UpdateStatus::ReadyToRestart { tag, .. } => Some((
            "settings-update-chip",
            i18n::settings_updates_staged_ready(tag),
            ChipTone::Good,
        )),
        UpdateStatus::Idle
        | UpdateStatus::Checking
        | UpdateStatus::Downloading { .. }
        | UpdateStatus::Verifying { .. }
        | UpdateStatus::Error(_) => None,
    };

    let mut title_row = row().gap(8.0).center_y().child(
        text(i18n::updates_current(env!("CARGO_PKG_VERSION")))
            .font(ROW_LABEL)
            .color(p.text),
    );
    if let Some((key, label, tone)) = chip {
        title_row = title_row.child(state_chip(key, &label, tone, p));
    }

    let subtitle = match status {
        UpdateStatus::Checking => Some(i18n::updates_checking().to_owned()),
        UpdateStatus::Available { tag, .. } => Some(i18n::updates_available(tag)),
        _ => None,
    };

    let mut words = col()
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .gap(2.0)
        .child(title_row);
    if let Some(sub) = subtitle {
        words = words.child(text(sub).font(HELPER).color(p.text_muted).w_full().wrap());
    }

    row_frame(true)
        .gap(12.0)
        .child(icons::shiv_logo(p, 24.0))
        .child(words)
        .child(update_actions(status, kit, hooks))
}

fn updates_section<S: 'static>(ctx: &ViewCtx<'_>, hooks: &Hooks<S>) -> El {
    let (p, kit, app) = (ctx.p, ctx.kit, ctx.app);
    let status = &ctx.updater.status;
    let mut rows = vec![update_version_row(ctx, hooks)];

    match status {
        UpdateStatus::Available { .. } => {
            if let Some(note) = ctx.updater.target_note() {
                rows.push(
                    col()
                        .w_full()
                        .px(INSET)
                        .py(10.0)
                        .child(text(note).font(HELPER).color(p.text_muted).w_full().wrap()),
                );
            }
        }
        UpdateStatus::Downloading { tag, progress_pct } => {
            rows.push(
                col()
                    .w_full()
                    .px(INSET)
                    .py(10.0)
                    .gap(6.0)
                    .child(
                        text(i18n::settings_updates_downloading_pct(tag, *progress_pct))
                            .font(ROW_LABEL)
                            .color(p.accent)
                            .w_full()
                            .wrap(),
                    )
                    .child(
                        el().w_full().child(
                            Progress::new(Some(f32::from(*progress_pct) / 100.0)).build(kit),
                        ),
                    ),
            );
        }
        UpdateStatus::Verifying { tag } => {
            rows.push(
                col().w_full().px(INSET).py(10.0).child(
                    text(i18n::settings_updates_verifying(tag))
                        .font(ROW_LABEL)
                        .color(p.accent)
                        .w_full()
                        .wrap(),
                ),
            );
        }
        UpdateStatus::Error(err) => {
            rows.push(
                col().w_full().px(INSET).py(10.0).child(
                    text(err.clone())
                        .font(HELPER)
                        .color(p.danger)
                        .w_full()
                        .wrap(),
                ),
            );
        }
        UpdateStatus::Idle
        | UpdateStatus::Checking
        | UpdateStatus::UpToDate(_)
        | UpdateStatus::ReadyToRestart { .. } => {}
    }

    let auto_cb = hooks.auto_updates;
    let auto_val = app.auto_check_updates;
    rows.push(setting_row(
        i18n::updates_auto_check(),
        i18n::settings_updates_auto_check_desc(),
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

#[derive(Clone, Copy)]
enum ReleaseBadge {
    Current,
    Available,
}

fn bundled_changelog() -> &'static [ChangelogRelease] {
    static PARSED: OnceLock<Vec<ChangelogRelease>> = OnceLock::new();
    PARSED.get_or_init(|| parse_keep_a_changelog(BUNDLED_CHANGELOG))
}

fn changelog_heading_color(heading: &str, p: &Palette) -> rune::Color {
    if heading.eq_ignore_ascii_case("features") {
        p.accent
    } else if heading.eq_ignore_ascii_case("fixes") {
        p.ok
    } else {
        p.text_muted
    }
}

fn changelog_release_row(rel: &ChangelogRelease, badge: Option<ReleaseBadge>, p: &Palette) -> El {
    let mut header = row().w_full().gap(8.0).center_y().child(
        text(i18n::settings_updates_version_tag(&rel.version))
            .font(ROW_LABEL_MED)
            .color(p.text),
    );
    if let Some(kind) = badge {
        let (label, tone) = match kind {
            ReleaseBadge::Current => (i18n::settings_updates_changelog_current(), ChipTone::Good),
            ReleaseBadge::Available => {
                (i18n::settings_updates_changelog_new(), ChipTone::Attention)
            }
        };
        header = header.child(state_chip(
            &format!("changelog-badge-{}", rel.version),
            label,
            tone,
            p,
        ));
    }
    header = header.child(spacer());
    if let Some(date) = rel.date.as_deref() {
        header = header.child(text(date.to_owned()).font(MONO_SMALL).color(p.text_subtle));
    }

    let mut block = col().w_full().px(INSET).py(12.0).gap(8.0).child(header);
    for group in &rel.sections {
        let mut group_col = col().w_full().gap(4.0);
        if !group.heading.is_empty() {
            group_col = group_col.child(
                text(group.heading.to_ascii_uppercase())
                    .font(GROUP_CAPS)
                    .color(changelog_heading_color(&group.heading, p)),
            );
        }
        for item in &group.items {
            let mut item_row = row()
                .w_full()
                .gap(6.0)
                .pl(2.0)
                .child(text("\u{2022}").font(HELPER).color(p.text_subtle));
            if let Some(scope) = item.scope.as_deref() {
                item_row = item_row.child(
                    el().px(5.0)
                        .py(1.0)
                        .radius(4.0)
                        .fill(tint(p, 0.06))
                        .child(text(scope.to_owned()).font(MICRO_MONO).color(p.text_muted)),
                );
            }
            item_row = item_row.child(
                text(item.summary.clone())
                    .font(HELPER)
                    .color(p.text_muted)
                    .grow(1.0)
                    .min_w(0.0)
                    .shrink()
                    .wrap(),
            );
            group_col = group_col.child(item_row);
        }
        block = block.child(group_col);
    }
    block
}

fn whats_new_row<S: 'static>(
    prev: &str,
    current_ver: &str,
    p: &Palette,
    dismiss_cb: fn(&mut S),
) -> El {
    row_frame(false)
        .key("settings-whats-new-row")
        .fill(tint(p, 0.04))
        .child(icon(&icons::UPDATE_ARROW, 14.0).color(p.accent))
        .child(
            text(i18n::settings_updates_whats_new_since(prev, current_ver))
                .font(ROW_LABEL)
                .color(p.text)
                .grow(1.0)
                .min_w(0.0)
                .shrink()
                .wrap(),
        )
        .child(
            el().key("settings-whats-new-dismiss")
                .role("button")
                .label(i18n::close_label())
                .size(24.0, 24.0)
                .center()
                .radius(6.0)
                .cursor(Cursor::Pointer)
                .hover(tint(p, 0.08))
                .child(icon(&icons::CLOSE, 13.0).color(p.text_muted))
                .on_press(move |s: &mut S| dismiss_cb(s)),
        )
}

fn changelog_section<S: 'static>(ctx: &ViewCtx<'_>, hooks: &Hooks<S>) -> El {
    let p = ctx.p;
    let current_ver = env!("CARGO_PKG_VERSION");
    let live_parsed = ctx
        .updater
        .latest_release()
        .filter(|rel| shiv_api::tag_is_newer(&rel.tag, current_ver))
        .and_then(|rel| parse_release_notes(&rel.tag, &rel.notes));
    let bundled = bundled_changelog();

    let mut entries: Vec<(&ChangelogRelease, Option<ReleaseBadge>)> =
        Vec::with_capacity(bundled.len() + 1);
    if let Some(ref live) = live_parsed
        && bundled.first().is_none_or(|b| b.version != live.version)
    {
        entries.push((live, Some(ReleaseBadge::Available)));
    }
    for rel in bundled {
        let badge = (rel.version == current_ver).then_some(ReleaseBadge::Current);
        entries.push((rel, badge));
    }

    if entries.is_empty() {
        let empty = row_frame(false).child(
            text(i18n::settings_updates_changelog_empty())
                .font(HELPER)
                .color(p.text_muted),
        );
        return section(i18n::settings_updates_changelog(), [card([empty], p)], p);
    }

    let total = entries.len();
    let expanded = ctx.ui.changelog_expanded;
    let min_for_whats_new = ctx.ui.updated_from_version.as_deref().map_or(0, |prev| {
        entries
            .iter()
            .take_while(|(rel, _)| shiv_api::tag_is_newer(&rel.version, prev))
            .count()
    });
    let default_visible = DEFAULT_VISIBLE_RELEASES.max(min_for_whats_new);
    let visible = if expanded {
        total
    } else {
        total.min(default_visible)
    };

    let mut rows: Vec<El> = Vec::with_capacity(visible + 2);
    if let Some(prev) = ctx.ui.updated_from_version.as_deref() {
        rows.push(whats_new_row(prev, current_ver, p, hooks.dismiss_whats_new));
    }
    rows.extend(
        entries
            .into_iter()
            .take(visible)
            .map(|(rel, badge)| changelog_release_row(rel, badge, p)),
    );

    if total > default_visible {
        let toggle_cb = hooks.toggle_changelog_expanded;
        let label = if expanded {
            i18n::settings_updates_changelog_show_less().to_owned()
        } else {
            i18n::settings_updates_changelog_show_all(total)
        };
        rows.push(
            row_frame(false)
                .key("settings-changelog-toggle")
                .role("button")
                .label(label.clone())
                .cursor(Cursor::Pointer)
                .radius(CARD_RADIUS - 2.0)
                .continuous_corners()
                .hover(tint(p, 0.045))
                .press(tint(p, 0.08))
                .on_press(move |s: &mut S| toggle_cb(s))
                .child(text(label).font(ROW_LABEL).color(p.accent))
                .child(spacer())
                .child(
                    icon(
                        if expanded {
                            &icons::CHEVRON_DOWN
                        } else {
                            &icons::CHEVRON_RIGHT
                        },
                        14.0,
                    )
                    .color(p.text_subtle),
                ),
        );
    }

    section(i18n::settings_updates_changelog(), [card(rows, p)], p)
}

fn runtime_section(ctx: &ViewCtx<'_>, p: &Palette) -> El {
    let (browse_px, preview_px) = ctx.cache_counts;
    let rows = [
        setting_row(
            i18n::settings_runtime_renderer_label(),
            "",
            text(i18n::settings_runtime_renderer_value())
                .font(MONO_SMALL)
                .color(p.text_muted),
            p,
        ),
        setting_row(
            i18n::settings_runtime_cache_label(),
            "",
            text(i18n::settings_runtime_cache_value(browse_px, preview_px))
                .font(MONO_SMALL)
                .color(p.text_muted),
            p,
        ),
    ];
    section(i18n::settings_label_runtime(), [card(rows, p)], p)
}
