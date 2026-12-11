//! Autoexec.cfg tab view: searchable Premade Commands library + staged Your Commands editor.

use rune::tok::{radius, type_};
use rune::{Cursor, El, Icon, ScrollSpec, col, el, icon, row, spacer, text};
use rune_kit::{
    Button, ButtonVariant, ControlSize, IconButton, IconButtonVariant, Kit, ScrollBar,
    State as KitState,
};
use shiv_core::autoexec::{PRESET_COMMANDS, PresetCategoryId, PresetCommand};

use super::worker::{copy_autoexec, save_autoexec};
use super::{ConfigState, Hooks};
use crate::i18n;
use crate::icons;
use crate::theme::Palette;
use crate::ui_kit::{self, CARD_TITLE, MICRO_MONO, Tone};

const SPLIT_MIN_W: f32 = 900.0;
const RIGHT_PANEL_W: f32 = 440.0;

const fn category_icon(cat: PresetCategoryId) -> &'static Icon {
    match cat {
        PresetCategoryId::Performance => &icons::ZAP,
        PresetCategoryId::Network => &icons::GLOBE,
        PresetCategoryId::Hud => &icons::LAYOUT_NAV,
        PresetCategoryId::Minimap => &icons::MAP,
        PresetCategoryId::Matchmaking => &icons::USERS,
        PresetCategoryId::Mouse => &icons::MOUSE_POINTER,
    }
}

fn filtered_presets(query: &str) -> Vec<(PresetCategoryId, Vec<&'static PresetCommand>)> {
    let q = query.trim().to_ascii_lowercase();
    let mut out = Vec::new();
    for cat in PresetCategoryId::ALL {
        let items: Vec<&'static PresetCommand> = PRESET_COMMANDS
            .iter()
            .filter(|cmd| cmd.category == cat)
            .filter(|cmd| {
                if q.is_empty() {
                    return true;
                }
                i18n::autoexec_preset_name(cmd.id)
                    .to_ascii_lowercase()
                    .contains(&q)
                    || cmd.command.to_ascii_lowercase().contains(&q)
                    || i18n::autoexec_preset_desc(cmd.id)
                        .to_ascii_lowercase()
                        .contains(&q)
            })
            .collect();
        if !items.is_empty() {
            out.push((cat, items));
        }
    }
    out
}

fn preset_row<S: 'static>(
    cmd: &'static PresetCommand,
    added: bool,
    p: &Palette,
    hooks: Hooks<S>,
) -> El {
    let write = hooks.write;
    let raw_cmd = cmd.command;
    let border = if added {
        p.accent.alpha(0.35)
    } else {
        p.border
    };
    let bg = if added {
        p.accent_soft.alpha(0.35)
    } else {
        p.sunken
    };

    let info = col()
        .grow(1.0)
        .min_w(0.0)
        .gap(3.0)
        .child(
            text(i18n::autoexec_preset_name(cmd.id))
                .font(type_::LABEL)
                .color(if added { p.accent } else { p.text })
                .truncate(),
        )
        .child(
            text(i18n::autoexec_preset_desc(cmd.id))
                .font(type_::LABEL)
                .color(p.text_muted)
                .wrap(),
        )
        .child(
            el().px(6.0).py(2.0).radius(4.0).fill(p.bg).child(
                text(raw_cmd)
                    .font(MICRO_MONO)
                    .color(p.text_muted)
                    .truncate(),
            ),
        );

    let indicator = el()
        .size(24.0, 24.0)
        .center()
        .radius(radius::SM)
        .border(1.0, if added { p.accent.alpha(0.4) } else { p.border })
        .child(
            icon(if added { &icons::CHECK } else { &icons::PLUS }, 13.0).color(if added {
                p.accent
            } else {
                p.text_muted
            }),
        );

    let mut card_row = row()
        .key(format!("ax-preset-{}", cmd.id))
        .w_full()
        .padding(10.0)
        .gap(10.0)
        .center_y()
        .radius(radius::SM)
        .fill(bg)
        .border(1.0, border)
        .child(info)
        .child(indicator);

    if !added {
        card_row = card_row
            .cursor(Cursor::Pointer)
            .hover_fill(p.pill_hover)
            .on_press(move |s: &mut S| {
                let _ = write(s).autoexec.add_command(raw_cmd);
            });
    }
    card_row
}

fn library_list_body<S: 'static>(
    state: &ConfigState,
    groups: &[(PresetCategoryId, Vec<&'static PresetCommand>)],
    p: &Palette,
    kit: &Kit,
    hooks: Hooks<S>,
) -> El {
    if groups.is_empty() {
        return col()
            .w_full()
            .grow(1.0)
            .center()
            .gap(6.0)
            .padding(24.0)
            .child(icon(&icons::SEARCH, 22.0).color(p.text_muted))
            .child(
                text(i18n::autoexec_no_results())
                    .font(type_::LABEL)
                    .color(p.text),
            )
            .child(
                text(i18n::autoexec_no_results_hint())
                    .font(type_::LABEL)
                    .color(p.text_muted),
            );
    }

    let mut inner = col().w_full().gap(12.0).pr(14.0);
    for (cat, items) in groups {
        let mut section = col()
            .key(format!("ax-cat-{}", i18n::autoexec_category_name(*cat)))
            .w_full()
            .gap(6.0)
            .child(
                row()
                    .gap(6.0)
                    .center_y()
                    .child(icon(category_icon(*cat), 13.0).color(p.accent))
                    .child(
                        text(i18n::autoexec_category_name(*cat))
                            .font(ui_kit::KICKER)
                            .color(p.text_muted),
                    ),
            );
        for cmd in items {
            let added = state.autoexec.command_present(cmd.command);
            section = section.child(preset_row(cmd, added, p, hooks));
        }
        inner = inner.child(section);
    }
    col()
        .key("ax-lib-scroll")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .child(inner)
        .scroll_bar_styled(ui_kit::scrollbar_style(p, kit))
}

fn library_card<S: 'static>(state: &ConfigState, p: &Palette, kit: &Kit, hooks: Hooks<S>) -> El {
    let write = hooks.write;
    let groups = filtered_presets(&state.autoexec.search.text);
    let shown: usize = groups.iter().map(|(_, list)| list.len()).sum();

    let header = row()
        .w_full()
        .center_y()
        .gap(8.0)
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(2.0)
                .child(
                    text(i18n::autoexec_presets_title())
                        .font(CARD_TITLE)
                        .color(p.text),
                )
                .child(
                    text(i18n::autoexec_presets_subtitle())
                        .font(type_::LABEL)
                        .color(p.text_muted)
                        .wrap(),
                ),
        )
        .child(
            text(i18n::autoexec_presets_count(shown, PRESET_COMMANDS.len()))
                .font(MICRO_MONO)
                .color(p.text_muted),
        );

    let search = ui_kit::InputSpec::new(
        "ax-search",
        &state.autoexec.search,
        i18n::autoexec_search_placeholder(),
        move |s: &mut S| &mut write(s).autoexec.search,
    )
    .leading(&icons::SEARCH)
    .clear_button(true)
    .on_clear(move |s: &mut S, _| write(s).autoexec.search.text.clear())
    .build(p, kit);

    let list_body = library_list_body(state, &groups, p, kit, hooks);

    col()
        .key("ax-library-card")
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .min_h(0.0)
        .padding(16.0)
        .gap(12.0)
        .radius(radius::MD)
        .fill(p.surface)
        .border(1.0, p.border)
        .child(header)
        .child(search)
        .child(list_body)
}

fn commands_toolbar<S: 'static>(
    state: &ConfigState,
    p: &Palette,
    kit: &Kit,
    hooks: Hooks<S>,
) -> El {
    let write = hooks.write;
    let ax = &state.autoexec;
    let total = ax.commands.len() + ax.manual_commands.len();
    let copied = ax.is_copied();

    let mut actions = row().gap(6.0).center_y();
    if ax.has_unsaved {
        actions = actions.child(ui_kit::pill(
            i18n::autoexec_unsaved(),
            p.warn_soft,
            p.warn.alpha(0.4),
            p.warn,
        ));
    }

    let mut clear_btn = Button::new(i18n::autoexec_clear())
        .variant(ButtonVariant::Outline)
        .control_size(ControlSize::Regular)
        .icon(&icons::REFRESH)
        .on_press(move |s: &mut S| write(s).autoexec.clear_confirm_open = true);
    if ax.commands.is_empty() {
        clear_btn = clear_btn.state(KitState::Disabled);
    }

    let mut copy_btn = Button::new(if copied {
        i18n::autoexec_copied()
    } else {
        i18n::autoexec_copy()
    })
    .variant(ButtonVariant::Outline)
    .control_size(ControlSize::Regular)
    .icon(if copied { &icons::CHECK } else { &icons::COPY })
    .on_press(move |s: &mut S| copy_autoexec(s, hooks));
    if total == 0 || ax.copy_busy {
        copy_btn = copy_btn.state(KitState::Disabled);
    }

    let mut save_btn = Button::new(i18n::autoexec_save())
        .variant(ButtonVariant::Submit)
        .control_size(ControlSize::Regular)
        .icon(&icons::SAVE)
        .on_press(move |s: &mut S| save_autoexec(s, hooks));
    if ax.saving || !ax.game_path_found {
        save_btn = save_btn.state(KitState::Disabled);
    }

    actions = actions
        .child(el().key("ax-clear").child(clear_btn.build(kit)))
        .child(el().key("ax-copy").child(copy_btn.build(kit)))
        .child(el().key("ax-save").child(save_btn.build(kit)));

    row()
        .w_full()
        .gap(8.0)
        .center_y()
        .child(icon(&icons::TERMINAL, 15.0).color(p.accent))
        .child(
            text(i18n::autoexec_commands_title(total))
                .font(CARD_TITLE)
                .color(p.text),
        )
        .child(spacer())
        .child(actions)
}

fn managed_commands_section<S: 'static>(
    commands: &[String],
    p: &Palette,
    kit: &Kit,
    write: fn(&mut S) -> &mut ConfigState,
) -> El {
    let mut managed = col().w_full().gap(6.0);
    for (idx, cmd) in commands.iter().enumerate() {
        let del = IconButton::new(&icons::TRASH)
            .variant(IconButtonVariant::GhostDanger)
            .control_size(ControlSize::Regular)
            .label(i18n::autoexec_clear())
            .on_press(move |s: &mut S| write(s).autoexec.remove_command(idx))
            .build(kit)
            .key(format!("ax-del-{idx}"));

        managed = managed.child(
            row()
                .key(format!("ax-cmd-{idx}"))
                .w_full()
                .px(10.0)
                .py(6.0)
                .gap(8.0)
                .center_y()
                .radius(radius::SM)
                .fill(p.sunken)
                .border(1.0, p.border)
                .child(
                    text(cmd.clone())
                        .font(type_::LABEL.mono())
                        .color(p.text)
                        .grow(1.0)
                        .min_w(0.0)
                        .truncate(),
                )
                .child(del),
        );
    }
    managed
}

fn manual_commands_section(lines: &[String], p: &Palette) -> El {
    let mut manual_sec = col()
        .w_full()
        .gap(6.0)
        .pt(6.0)
        .border_sides([1.0, 0.0, 0.0, 0.0], p.border)
        .child(
            text(i18n::autoexec_manual_title())
                .font(ui_kit::KICKER)
                .color(p.text_muted),
        )
        .child(
            text(i18n::autoexec_manual_desc())
                .font(type_::LABEL)
                .color(p.text_muted)
                .wrap(),
        );
    for (idx, line) in lines.iter().enumerate() {
        manual_sec = manual_sec.child(
            el().key(format!("ax-man-{idx}"))
                .w_full()
                .px(10.0)
                .py(6.0)
                .radius(radius::SM)
                .fill(p.sunken)
                .border(1.0, p.border.alpha(0.6))
                .child(
                    text(line.clone())
                        .font(type_::LABEL.mono())
                        .color(p.text_muted)
                        .truncate(),
                ),
        );
    }
    manual_sec
}

fn commands_list_body<S: 'static>(
    state: &ConfigState,
    p: &Palette,
    kit: &Kit,
    hooks: Hooks<S>,
) -> El {
    let write = hooks.write;
    let ax = &state.autoexec;
    let total = ax.commands.len() + ax.manual_commands.len();

    if total == 0 {
        return col()
            .w_full()
            .grow(1.0)
            .center()
            .gap(6.0)
            .padding(24.0)
            .child(icon(&icons::TERMINAL, 24.0).color(p.text_muted))
            .child(
                text(i18n::autoexec_empty_title())
                    .font(type_::LABEL)
                    .color(p.text),
            )
            .child(
                text(i18n::autoexec_empty_desc())
                    .font(type_::LABEL)
                    .color(p.text_muted)
                    .wrap(),
            );
    }

    let mut inner = col().w_full().gap(10.0).pr(14.0);
    if !ax.commands.is_empty() {
        inner = inner.child(managed_commands_section(&ax.commands, p, kit, write));
    }
    if !ax.manual_commands.is_empty() {
        inner = inner.child(manual_commands_section(&ax.manual_commands, p));
    }

    col()
        .key("ax-cmd-scroll")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .child(inner)
        .scroll_bar_styled(ui_kit::scrollbar_style(p, kit))
}

fn commands_card<S: 'static>(
    state: &ConfigState,
    split: bool,
    p: &Palette,
    kit: &Kit,
    hooks: Hooks<S>,
) -> El {
    let write = hooks.write;
    let ax = &state.autoexec;

    let custom_input = ui_kit::InputSpec::new(
        "ax-custom-input",
        &ax.custom_command,
        i18n::autoexec_custom_placeholder(),
        move |s: &mut S| &mut write(s).autoexec.custom_command,
    )
    .on_submit(move |s: &mut S, _| {
        let ax = &mut write(s).autoexec;
        let cmd = ax.custom_command.text.clone();
        if ax.add_command(&cmd) {
            ax.custom_command = rune::TextEdit::new("");
        }
    })
    .build(p, kit);

    let can_add =
        !ax.custom_command.text.trim().is_empty() && !ax.command_present(&ax.custom_command.text);
    let mut add_btn = Button::new(i18n::autoexec_add())
        .variant(ButtonVariant::Outline)
        .control_size(ControlSize::Regular)
        .icon(&icons::PLUS)
        .on_press(move |s: &mut S| {
            let ax = &mut write(s).autoexec;
            let cmd = ax.custom_command.text.clone();
            if ax.add_command(&cmd) {
                ax.custom_command = rune::TextEdit::new("");
            }
        });
    if !can_add {
        add_btn = add_btn.state(KitState::Disabled);
    }

    let add_row = row()
        .w_full()
        .gap(8.0)
        .center_y()
        .child(el().grow(1.0).min_w(0.0).child(custom_input))
        .child(el().key("ax-add-custom").child(add_btn.build(kit)));

    let mut card = col()
        .key("ax-commands-card")
        .h_full()
        .min_h(0.0)
        .padding(16.0)
        .gap(12.0)
        .radius(radius::MD)
        .fill(p.surface)
        .border(1.0, p.border)
        .child(commands_toolbar(state, p, kit, hooks))
        .child(add_row);

    card = if split {
        card.w(RIGHT_PANEL_W)
    } else {
        card.w_full()
    };

    if ax.loaded && !ax.game_path_found {
        card = card.child(ui_kit::banner::<S>(
            "ax-no-game",
            Tone::Warn,
            i18n::autoexec_game_path_missing(),
            None,
            None,
            None,
            p,
            kit,
        ));
    }
    if let Some((tone, msg)) = &ax.banner {
        card = card.child(ui_kit::banner(
            "ax-status-banner",
            *tone,
            msg.clone(),
            None,
            None,
            Some(Box::new(move |s: &mut S| write(s).autoexec.banner = None)),
            p,
            kit,
        ));
    }

    card.child(commands_list_body(state, p, kit, hooks))
}

/// Renders the two-column `Autoexec.cfg` editor tab.
pub(crate) fn view<S: 'static>(
    state: &ConfigState,
    stage_width: f32,
    p: &Palette,
    kit: &Kit,
    hooks: Hooks<S>,
) -> El {
    let split = stage_width >= SPLIT_MIN_W;
    let lib = library_card(state, p, kit, hooks);
    let cmds = commands_card(state, split, p, kit, hooks);

    if split {
        row()
            .key("ax-split")
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .px(22.0)
            .pb(22.0)
            .gap(16.0)
            .child(lib)
            .child(cmds)
    } else {
        col()
            .key("ax-stack")
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .px(22.0)
            .pb(22.0)
            .gap(16.0)
            .child(lib)
            .child(cmds)
    }
}
