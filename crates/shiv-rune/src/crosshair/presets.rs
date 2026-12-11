//! Horizontal saved crosshair preset rail below the stage.

use rune::tok::{TextStyle, radius, type_};
use rune::{Color, Cursor, El, Pixels, SurfaceFit, TextEdit, col, el, icon, row, spacer, text};
use rune_kit::{Button, ButtonVariant, ControlSize, Kit, ScrollBar};
use shiv_core::crosshair::{CrosshairPreset, render_rgba};

use super::{CrosshairState, Hooks, PresetRailMode, worker};
use crate::i18n;
use crate::icons;
use crate::theme::Palette;
use crate::ui_kit::{self, CARD_TITLE};

const PRESET_TILE_PX: u32 = 72;
const PRESET_SCALE_1440: f32 = 1440.0 / 1080.0;
const PRESET_NAME_FONT: TextStyle = TextStyle::new(10.0, 600.0);

fn preset_thumb(state: &CrosshairState, preset: &CrosshairPreset) -> Pixels {
    let mut cache = state.pixels.borrow_mut();
    if let Some((cached_cfg, px)) = cache.preset_thumbs.get(&preset.id)
        && *cached_cfg == preset.config
    {
        return px.clone();
    }
    let (w, h, rgba) = render_rgba(&preset.config, PRESET_TILE_PX, PRESET_SCALE_1440, 1.0, 2.0);
    let px = Pixels::from_rgba(w, h, rgba);
    cache
        .preset_thumbs
        .insert(preset.id.clone(), (preset.config, px.clone()));
    px
}

fn rail_header_controls<S: 'static>(
    state: &CrosshairState,
    p: &Palette,
    kit: &Kit,
    hooks: Hooks<S>,
) -> El {
    let write = hooks.write;
    let mut header_right = row().gap(8.0).center_y();
    if state.active_preset_id.is_some() {
        header_right = header_right.child(
            el().key("xh-preset-clear-active").child(
                Button::new(i18n::crosshair_presets_deselect())
                    .icon(&icons::X_CIRCLE)
                    .variant(ButtonVariant::Outline)
                    .control_size(ControlSize::Regular)
                    .on_press(move |s: &mut S| worker::clear_active_preset(s, hooks))
                    .build(kit),
            ),
        );
    }

    match state.rail_mode {
        PresetRailMode::Idle => header_right.child(
            el().key("xh-preset-new").child(
                Button::new(i18n::crosshair_presets_save_current())
                    .icon(&icons::PLUS)
                    .variant(ButtonVariant::Outline)
                    .control_size(ControlSize::Regular)
                    .on_press(move |s: &mut S| {
                        let c = write(s);
                        c.rail_mode = PresetRailMode::Naming { saving: false };
                        c.preset_name_input = TextEdit::new("");
                    })
                    .build(kit),
            ),
        ),
        PresetRailMode::Naming { saving } => {
            let can_save = !saving && !state.preset_name_input.text.trim().is_empty();
            let input_el = ui_kit::InputSpec::new(
                "xh-preset-name-input",
                &state.preset_name_input,
                i18n::crosshair_presets_placeholder(),
                move |s: &mut S| &mut write(s).preset_name_input,
            )
            .label(i18n::crosshair_presets_placeholder())
            .height(28.0)
            .on_submit(move |s: &mut S, _| worker::save_preset(s, hooks))
            .build(p, kit)
            .w(168.0);

            let mut save_btn = Button::new(i18n::crosshair_presets_save())
                .variant(ButtonVariant::Submit)
                .control_size(ControlSize::Regular)
                .on_press(move |s: &mut S| worker::save_preset(s, hooks));
            if !can_save {
                save_btn = save_btn.state(rune_kit::State::Disabled);
            }

            let cancel_btn = el()
                .key("xh-preset-cancel")
                .size(28.0, 28.0)
                .center()
                .radius(radius::SM)
                .cursor(Cursor::Pointer)
                .hover_fill(p.pill_hover)
                .label(i18n::crosshair_presets_cancel())
                .help(i18n::crosshair_presets_cancel())
                .child(icon(&icons::CLOSE, 14.0).color(p.text_muted))
                .on_press(move |s: &mut S| {
                    let c = write(s);
                    c.rail_mode = PresetRailMode::Idle;
                    c.preset_name_input = TextEdit::new("");
                });

            header_right
                .child(input_el)
                .child(el().key("xh-preset-save").child(save_btn.build(kit)))
                .child(cancel_btn)
        }
    }
}

pub(super) fn view<S: 'static>(
    state: &CrosshairState,
    p: &Palette,
    kit: &Kit,
    hooks: Hooks<S>,
) -> El {
    let title = i18n::crosshair_presets_title(state.presets.len());
    let header_right = rail_header_controls(state, p, kit, hooks);

    let body = if state.presets.is_empty() {
        el().w_full().px(16.0).py(18.0).center().child(
            text(i18n::crosshair_presets_empty())
                .font(type_::LABEL)
                .color(p.text_muted),
        )
    } else {
        let mut strip = row().gap(10.0).px(12.0).py(12.0).center_y();
        for preset in &state.presets {
            strip = strip.child(preset_tile(state, preset, p, hooks));
        }
        el().key("xh-preset-strip-scroll")
            .w_full()
            .scroll_x()
            .scroll_x_wheel(true)
            .scroll_bar_styled(ui_kit::scrollbar_style(p, kit))
            .child(strip)
    };

    col()
        .key("xh-presets-rail")
        .w_full()
        .radius(radius::MD)
        .continuous_corners()
        .fill(p.surface)
        .border(1.0, p.border)
        .child(
            row()
                .w_full()
                .px(14.0)
                .py(10.0)
                .gap(10.0)
                .center_y()
                .wrap()
                .border_sides([0.0, 0.0, 1.0, 0.0], p.border)
                .child(text(title).font(CARD_TITLE).color(p.text))
                .child(spacer())
                .child(header_right),
        )
        .child(body)
}

fn preset_tile<S: 'static>(
    state: &CrosshairState,
    preset: &CrosshairPreset,
    p: &Palette,
    hooks: Hooks<S>,
) -> El {
    let write = hooks.write;
    let active = state.active_preset_id.as_deref() == Some(preset.id.as_str());
    let thumb_px = preset_thumb(state, preset);
    let load_cfg = preset.config;
    let apply_id = preset.id.clone();
    let delete_id = preset.id.clone();

    let tile_bg = Color {
        r: 0.14,
        g: 0.16,
        b: 0.20,
        a: 1.0,
    };

    // Sibling layering: load surface underneath, apply/delete action buttons pinned above
    // so clicking Apply or Delete never triggers the preset-load press.
    let load_surface = el()
        .key(format!("xh-preset-load-{}", preset.id))
        .w_full()
        .h_full()
        .cursor(Cursor::Pointer)
        .label(preset.name.clone())
        .help(preset.name.clone())
        .child(
            el().w_full().h_full().center().child(
                el().size(72.0, 72.0)
                    .pixels_fit(&thumb_px, SurfaceFit::Stretch),
            ),
        )
        .child(
            el().pin(Some(0.0), None, Some(0.0), Some(0.0))
                .px(6.0)
                .py(4.0)
                .fill(Color::BLACK.alpha(0.72))
                .child(
                    text(preset.name.clone())
                        .font(PRESET_NAME_FONT)
                        .color(Color::WHITE.alpha(0.92))
                        .w_full()
                        .truncate(),
                ),
        )
        .on_press(move |s: &mut S| {
            let c = write(s);
            c.config = load_cfg;
            c.mark_dirty();
        });

    let apply_btn = el()
        .key(format!("xh-preset-apply-{}", preset.id))
        .size(22.0, 22.0)
        .center()
        .radius(4.0)
        .cursor(Cursor::Pointer)
        .fill(Color::BLACK.alpha(0.65))
        .border(1.0, p.accent.alpha(0.45))
        .hover_fill(p.accent.alpha(0.28))
        .label(i18n::crosshair_presets_apply())
        .help(i18n::crosshair_presets_apply())
        .child(icon(&icons::PLAY_VANILLA, 11.0).color(p.accent))
        .on_press(move |s: &mut S| worker::apply_preset(s, apply_id.clone(), hooks));

    let delete_btn = el()
        .key(format!("xh-preset-del-{}", preset.id))
        .size(22.0, 22.0)
        .center()
        .radius(4.0)
        .cursor(Cursor::Pointer)
        .fill(Color::BLACK.alpha(0.65))
        .border(1.0, p.danger.alpha(0.45))
        .hover_fill(p.danger.alpha(0.28))
        .label(i18n::crosshair_presets_delete())
        .help(i18n::crosshair_presets_delete())
        .child(icon(&icons::TRASH, 11.0).color(p.danger))
        .on_press(move |s: &mut S| worker::delete_preset(s, delete_id.clone(), hooks));

    el().key(format!("xh-preset-{}", preset.id))
        .size(96.0, 96.0)
        .shrink()
        .radius(radius::SM)
        .clip_rounded(radius::SM)
        .fill(tile_bg)
        .border(
            if active { 2.0 } else { 1.0 },
            if active { p.accent } else { p.border_strong },
        )
        .child(load_surface)
        .child(
            row()
                .pin(None, Some(4.0), Some(4.0), None)
                .gap(4.0)
                .child(apply_btn)
                .child(delete_btn),
        )
}
