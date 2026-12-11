//! Steam `Launch Options` tab view (ported from Grimoire's `LaunchOptionsCard`).

use rune::tok::{radius, type_};
use rune::{El, col, el, icon, row, spacer, text};
use rune_kit::{Button, ButtonVariant, ControlSize, Kit, State as KitState};

use super::worker::{save_launch_options, write_launch_options_now};
use super::{ConfigState, Hooks};
use crate::i18n;
use crate::icons;
use crate::theme::Palette;
use crate::ui_kit::{self, CARD_TITLE, MICRO_MONO, Tone};

fn out_of_sync_row<S: 'static>(
    on_disk: &str,
    syncing: bool,
    steam_running: bool,
    p: &Palette,
    kit: &Kit,
    hooks: Hooks<S>,
) -> El {
    let on_disk_display = if on_disk.is_empty() {
        i18n::launch_options_empty_value().to_owned()
    } else {
        on_disk.to_owned()
    };
    let mut write_now = Button::new(if syncing {
        i18n::launch_options_writing()
    } else {
        i18n::launch_options_write_now()
    })
    .variant(ButtonVariant::Outline)
    .control_size(ControlSize::Regular)
    .on_press(move |s: &mut S| write_launch_options_now(s, hooks));
    if syncing || steam_running {
        write_now = write_now.state(KitState::Disabled);
    }

    row()
        .w_full()
        .gap(8.0)
        .center_y()
        .child(
            text(i18n::launch_options_in_steam())
                .font(type_::LABEL)
                .color(p.text_muted),
        )
        .child(
            el().px(8.0)
                .py(4.0)
                .radius(4.0)
                .fill(p.sunken)
                .grow(1.0)
                .min_w(0.0)
                .child(
                    text(on_disk_display)
                        .font(type_::LABEL.mono())
                        .color(p.text)
                        .truncate(),
                ),
        )
        .child(el().key("lo-write-now").child(write_now.build(kit)))
}

fn steam_sync_panel<S: 'static>(
    state: &ConfigState,
    p: &Palette,
    kit: &Kit,
    hooks: Hooks<S>,
) -> Option<El> {
    let lo = &state.launch_opts;
    let status = lo.status.as_ref()?;

    let mut panel = col()
        .w_full()
        .pt(12.0)
        .gap(10.0)
        .border_sides([1.0, 0.0, 0.0, 0.0], p.border);

    let Some(lookup) = &status.lookup else {
        return Some(panel.child(ui_kit::banner::<S>(
            "lo-steam-missing",
            Tone::Warn,
            i18n::launch_options_steam_missing(),
            None,
            None,
            None,
            p,
            kit,
        )));
    };

    let on_disk = lookup.current_value.as_deref().unwrap_or("");
    let in_sync = lo.saved_options == on_disk && !lo.is_dirty();

    let account_row = row()
        .w_full()
        .gap(8.0)
        .center_y()
        .child(
            text(i18n::launch_options_account(lookup.account_id))
                .font(type_::LABEL)
                .color(p.text_muted),
        )
        .child(spacer())
        .child(if in_sync {
            ui_kit::pill(
                i18n::launch_options_in_sync(),
                p.ok_soft,
                p.ok.alpha(0.45),
                p.ok,
            )
        } else {
            ui_kit::pill(
                i18n::launch_options_in_steam(),
                p.warn_soft,
                p.warn.alpha(0.45),
                p.warn,
            )
        });
    panel = panel.child(account_row);

    if !in_sync {
        panel = panel.child(out_of_sync_row(
            on_disk,
            lo.syncing,
            status.steam_running,
            p,
            kit,
            hooks,
        ));
        if lo.managed || !lo.saved_options.is_empty() {
            panel = panel.child(
                text(i18n::launch_options_will_overwrite())
                    .font(type_::LABEL)
                    .color(p.text_muted)
                    .wrap(),
            );
        }
    }

    if status.steam_running {
        panel = panel.child(ui_kit::banner::<S>(
            "lo-steam-running",
            Tone::Warn,
            i18n::launch_options_steam_running(),
            None,
            None,
            None,
            p,
            kit,
        ));
    }

    Some(panel)
}

/// Renders the `Launch Options` tab.
pub(crate) fn view<S: 'static>(state: &ConfigState, p: &Palette, kit: &Kit, hooks: Hooks<S>) -> El {
    let write = hooks.write;
    let lo = &state.launch_opts;
    let dirty = lo.is_dirty();

    let input = ui_kit::InputSpec::new(
        "lo-input",
        &lo.draft_options,
        i18n::launch_options_placeholder(),
        move |s: &mut S| &mut write(s).launch_opts.draft_options,
    )
    .on_submit(move |s: &mut S, _| save_launch_options(s, hooks))
    .build(p, kit);

    let mut save_btn = Button::new(i18n::autoexec_save())
        .variant(ButtonVariant::Submit)
        .control_size(ControlSize::Regular)
        .icon(&icons::SAVE)
        .on_press(move |s: &mut S| save_launch_options(s, hooks));
    if lo.saving || !dirty {
        save_btn = save_btn.state(KitState::Disabled);
    }

    let mut exec_chip = Button::new(i18n::launch_options_add_exec())
        .variant(ButtonVariant::Outline)
        .control_size(ControlSize::Regular)
        .icon(&icons::PLUS)
        .on_press(move |s: &mut S| write(s).launch_opts.append_exec_autoexec());
    if lo.has_exec_autoexec() {
        exec_chip = exec_chip.state(KitState::Disabled);
    }

    let mut card = col()
        .key("lo-card")
        .w_full()
        .max_w(780.0)
        .padding(18.0)
        .gap(12.0)
        .radius(radius::MD)
        .fill(p.surface)
        .border(1.0, p.border)
        .child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .child(icon(&icons::ROCKET, 16.0).color(p.accent))
                .child(
                    text(i18n::launch_options_title())
                        .font(CARD_TITLE)
                        .color(p.text),
                )
                .child(spacer())
                .child(
                    text(i18n::launch_options_add_exec())
                        .font(MICRO_MONO)
                        .color(p.text_muted),
                ),
        )
        .child(
            text(i18n::launch_options_subtitle())
                .font(type_::LABEL)
                .color(p.text_muted)
                .wrap(),
        )
        .child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .child(el().grow(1.0).min_w(0.0).child(input))
                .child(el().key("lo-exec-chip").child(exec_chip.build(kit)))
                .child(el().key("lo-save").child(save_btn.build(kit))),
        );

    if let Some((tone, msg)) = &lo.banner {
        card = card.child(ui_kit::banner(
            "lo-banner",
            *tone,
            msg.clone(),
            None,
            None,
            Some(Box::new(move |s: &mut S| {
                write(s).launch_opts.banner = None;
            })),
            p,
            kit,
        ));
    }
    if let Some(panel) = steam_sync_panel(state, p, kit, hooks) {
        card = card.child(panel);
    }

    col()
        .key("lo-tab-body")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .px(22.0)
        .pb(22.0)
        .child(card)
}
