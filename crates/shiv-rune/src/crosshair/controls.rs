//! Tabbed Crosshair Studio controls: Lines, Dot, Color, and Game settings.

use rune::tok::{radius, type_};
use rune::{Color, Cursor, El, ScrollSpec, col, el, row, spacer, text};
use rune_kit::{Kit, ScrollBar, SegmentedControl, Slider, Switch};
use shiv_core::crosshair::{CrosshairConfig, OPACITY_RANGE, Rgb};

use super::{ControlTab, CrosshairState};
use crate::i18n;
use crate::theme::Palette;
use crate::ui_kit::{self, KICKER, MICRO_MONO};

const QUICK_COLORS: [Rgb; 6] = [
    Rgb {
        r: 255,
        g: 255,
        b: 255,
    },
    Rgb { r: 0, g: 255, b: 0 },
    Rgb {
        r: 0,
        g: 255,
        b: 255,
    },
    Rgb {
        r: 255,
        g: 255,
        b: 0,
    },
    Rgb { r: 255, g: 0, b: 0 },
    Rgb {
        r: 255,
        g: 0,
        b: 255,
    },
];

const QUICK_OUTLINE_COLORS: [Rgb; 6] = [
    Rgb { r: 0, g: 0, b: 0 },
    Rgb {
        r: 255,
        g: 255,
        b: 255,
    },
    Rgb { r: 0, g: 255, b: 0 },
    Rgb {
        r: 0,
        g: 255,
        b: 255,
    },
    Rgb {
        r: 255,
        g: 255,
        b: 0,
    },
    Rgb { r: 255, g: 0, b: 0 },
];

pub(super) fn view<S: 'static>(
    state: &CrosshairState,
    p: &Palette,
    kit: &Kit,
    write: fn(&mut S) -> &mut CrosshairState,
) -> El {
    let tab_labels: Vec<&'static str> =
        ControlTab::ALL.into_iter().map(ControlTab::label).collect();
    let tab_idx = ControlTab::ALL
        .iter()
        .position(|&t| t == state.control_tab)
        .unwrap_or(0);

    let cfg = state.config;
    let body = match state.control_tab {
        ControlTab::Lines => lines_tab(cfg, p, kit, write),
        ControlTab::Dot => dot_tab(cfg, p, kit, write),
        ControlTab::Color => color_tab(cfg, p, kit, write),
        ControlTab::Game => game_tab(cfg, p, kit, write),
    };

    col()
        .key("xh-controls-card")
        .radius(radius::MD)
        .continuous_corners()
        .fill(p.surface)
        .border(1.0, p.border)
        .child(
            el().w_full()
                .padding(12.0)
                .border_sides([0.0, 0.0, 1.0, 0.0], p.border)
                .child(
                    el().key("xh-controls-tabs").w_full().child(
                        SegmentedControl::new(&tab_labels, Some(tab_idx))
                            .width(None)
                            .label(i18n::crosshair_tab_group())
                            .on_pick(move |s: &mut S, i, _| {
                                if let Some(&picked) = ControlTab::ALL.get(i) {
                                    write(s).control_tab = picked;
                                }
                            })
                            .build(kit),
                    ),
                ),
        )
        .child(
            col()
                .key("xh-controls-scroll")
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .scroll(ScrollSpec::default())
                .scroll_bar_styled(ui_kit::scrollbar_style(p, kit))
                .child(el().w_full().padding(16.0).child(body)),
        )
}

fn sub_group(title: &str, p: &Palette, content: El) -> El {
    col()
        .w_full()
        .pt(14.0)
        .gap(12.0)
        .border_sides([1.0, 0.0, 0.0, 0.0], p.border)
        .child(text(title.to_owned()).font(KICKER).color(p.text_subtle))
        .child(content)
}

fn lines_tab<S: 'static>(
    cfg: CrosshairConfig,
    p: &Palette,
    kit: &Kit,
    write: fn(&mut S) -> &mut CrosshairState,
) -> El {
    col()
        .w_full()
        .gap(14.0)
        .child(float_slider(
            "xh-gap",
            i18n::crosshair_gap(),
            cfg.gap,
            -10.0..=50.0,
            1.0,
            false,
            p,
            kit,
            write,
            |c, v| c.gap = v,
        ))
        .child(float_slider(
            "xh-height",
            i18n::crosshair_height(),
            cfg.height,
            0.0..=50.0,
            1.0,
            false,
            p,
            kit,
            write,
            |c, v| c.height = v,
        ))
        .child(float_slider(
            "xh-width",
            i18n::crosshair_width(),
            cfg.width,
            0.0..=10.0,
            1.0,
            false,
            p,
            kit,
            write,
            |c, v| c.width = v,
        ))
        .child(float_slider(
            "xh-pip-op",
            i18n::crosshair_opacity(),
            cfg.pip_opacity,
            OPACITY_RANGE.0..=OPACITY_RANGE.1,
            0.05,
            true,
            p,
            kit,
            write,
            |c, v| c.pip_opacity = v,
        ))
        .child(sub_group(
            i18n::crosshair_section_outline(),
            p,
            col()
                .w_full()
                .gap(14.0)
                .child(float_slider(
                    "xh-pip-out-w",
                    i18n::crosshair_outline_width(),
                    cfg.pip_outline_border,
                    0.0..=5.0,
                    1.0,
                    false,
                    p,
                    kit,
                    write,
                    |c, v| c.pip_outline_border = v,
                ))
                .child(float_slider(
                    "xh-pip-out-gap",
                    i18n::crosshair_outline_gap(),
                    cfg.pip_outline_gap,
                    0.0..=10.0,
                    1.0,
                    false,
                    p,
                    kit,
                    write,
                    |c, v| c.pip_outline_gap = v,
                ))
                .child(float_slider(
                    "xh-pip-out-op",
                    i18n::crosshair_outline_opacity(),
                    cfg.pip_outline_opacity,
                    OPACITY_RANGE.0..=OPACITY_RANGE.1,
                    0.05,
                    true,
                    p,
                    kit,
                    write,
                    |c, v| c.pip_outline_opacity = v,
                )),
        ))
}

fn dot_tab<S: 'static>(
    cfg: CrosshairConfig,
    p: &Palette,
    kit: &Kit,
    write: fn(&mut S) -> &mut CrosshairState,
) -> El {
    let mut c = col()
        .w_full()
        .gap(14.0)
        .child(float_slider(
            "xh-dot-size",
            i18n::crosshair_dot_size(),
            cfg.dot_size,
            0.0..=20.0,
            1.0,
            false,
            p,
            kit,
            write,
            |c, v| c.dot_size = v,
        ))
        .child(float_slider(
            "xh-dot-op",
            i18n::crosshair_dot_opacity(),
            cfg.dot_opacity,
            OPACITY_RANGE.0..=OPACITY_RANGE.1,
            0.05,
            true,
            p,
            kit,
            write,
            |c, v| c.dot_opacity = v,
        ));

    if cfg.dot_opacity <= 0.001 {
        c = c.child(
            el().w_full()
                .px(10.0)
                .py(8.0)
                .radius(radius::SM)
                .fill(p.sunken)
                .border(1.0, p.border)
                .child(
                    text(i18n::crosshair_dot_hidden_hint())
                        .font(type_::LABEL)
                        .color(p.text_muted)
                        .w_full()
                        .wrap(),
                ),
        );
    }

    c.child(sub_group(
        i18n::crosshair_section_outline(),
        p,
        col()
            .w_full()
            .gap(14.0)
            .child(float_slider(
                "xh-dot-out-w",
                i18n::crosshair_outline_width(),
                cfg.dot_outline_border,
                0.0..=5.0,
                1.0,
                false,
                p,
                kit,
                write,
                |c, v| c.dot_outline_border = v,
            ))
            .child(float_slider(
                "xh-dot-out-gap",
                i18n::crosshair_outline_gap(),
                cfg.dot_outline_gap,
                0.0..=10.0,
                1.0,
                false,
                p,
                kit,
                write,
                |c, v| c.dot_outline_gap = v,
            ))
            .child(float_slider(
                "xh-dot-out-op",
                i18n::crosshair_outline_opacity(),
                cfg.dot_outline_opacity,
                OPACITY_RANGE.0..=OPACITY_RANGE.1,
                0.05,
                true,
                p,
                kit,
                write,
                |c, v| c.dot_outline_opacity = v,
            )),
    ))
}

fn color_tab<S: 'static>(
    cfg: CrosshairConfig,
    p: &Palette,
    kit: &Kit,
    write: fn(&mut S) -> &mut CrosshairState,
) -> El {
    let fg_block = color_editor_block(
        "xh-fg",
        cfg.color,
        &QUICK_COLORS,
        p,
        kit,
        write,
        |c, rgb| c.color = rgb,
        |c, v| c.color.r = v,
        |c, v| c.color.g = v,
        |c, v| c.color.b = v,
    );
    let outline_block = color_editor_block(
        "xh-out",
        cfg.outline_color,
        &QUICK_OUTLINE_COLORS,
        p,
        kit,
        write,
        |c, rgb| c.outline_color = rgb,
        |c, v| c.outline_color.r = v,
        |c, v| c.outline_color.g = v,
        |c, v| c.outline_color.b = v,
    );

    col()
        .w_full()
        .gap(16.0)
        .child(
            col()
                .w_full()
                .gap(12.0)
                .child(
                    text(i18n::crosshair_color_label().to_owned())
                        .font(KICKER)
                        .color(p.text_subtle),
                )
                .child(fg_block),
        )
        .child(sub_group(
            i18n::crosshair_outline_color_label(),
            p,
            outline_block,
        ))
}

#[allow(
    clippy::too_many_arguments,
    reason = "shared RGB editor block for foreground and outline crosshair colours"
)]
fn color_editor_block<S: 'static>(
    prefix: &'static str,
    rgb: Rgb,
    presets: &[Rgb; 6],
    p: &Palette,
    kit: &Kit,
    write: fn(&mut S) -> &mut CrosshairState,
    assign_all: fn(&mut CrosshairConfig, Rgb),
    assign_r: fn(&mut CrosshairConfig, u8),
    assign_g: fn(&mut CrosshairConfig, u8),
    assign_b: fn(&mut CrosshairConfig, u8),
) -> El {
    let swatch = Color {
        r: f32::from(rgb.r) / 255.0,
        g: f32::from(rgb.g) / 255.0,
        b: f32::from(rgb.b) / 255.0,
        a: 1.0,
    };
    let hex = format!("#{:02X}{:02X}{:02X}", rgb.r, rgb.g, rgb.b);
    let rgb_text = i18n::crosshair_rgb_readout(rgb.r, rgb.g, rgb.b);

    let mut swatches = row().gap(6.0).center_y().wrap();
    for (idx, &preset_rgb) in presets.iter().enumerate() {
        let active = rgb == preset_rgb;
        let fill = Color {
            r: f32::from(preset_rgb.r) / 255.0,
            g: f32::from(preset_rgb.g) / 255.0,
            b: f32::from(preset_rgb.b) / 255.0,
            a: 1.0,
        };
        swatches = swatches.child(
            el().key(format!("{prefix}-sw-{idx}"))
                .size(26.0, 26.0)
                .cursor(Cursor::Pointer)
                .radius(radius::SM)
                .fill(fill)
                .border(
                    if active { 2.0 } else { 1.0 },
                    if active { p.accent } else { p.border_strong },
                )
                .on_press(move |s: &mut S| {
                    let c = write(s);
                    assign_all(&mut c.config, preset_rgb);
                    c.mark_dirty();
                }),
        );
    }

    col()
        .w_full()
        .gap(12.0)
        .child(
            row()
                .w_full()
                .gap(10.0)
                .padding(10.0)
                .center_y()
                .radius(radius::SM)
                .fill(p.sunken)
                .border(1.0, p.border)
                .child(
                    el().size(28.0, 28.0)
                        .radius(radius::SM)
                        .fill(swatch)
                        .border(1.0, p.border_strong),
                )
                .child(
                    col()
                        .gap(2.0)
                        .child(text(hex).font(MICRO_MONO).color(p.text))
                        .child(text(rgb_text).font(MICRO_MONO).color(p.text_muted)),
                ),
        )
        .child(swatches)
        .child(rgb_slider(
            prefix,
            "r",
            i18n::crosshair_red(),
            rgb.r,
            p,
            kit,
            write,
            assign_r,
        ))
        .child(rgb_slider(
            prefix,
            "g",
            i18n::crosshair_green(),
            rgb.g,
            p,
            kit,
            write,
            assign_g,
        ))
        .child(rgb_slider(
            prefix,
            "b",
            i18n::crosshair_blue(),
            rgb.b,
            p,
            kit,
            write,
            assign_b,
        ))
}

fn game_tab<S: 'static>(
    cfg: CrosshairConfig,
    p: &Palette,
    kit: &Kit,
    write: fn(&mut S) -> &mut CrosshairState,
) -> El {
    col()
        .w_full()
        .gap(14.0)
        .child(
            el().key("xh-static-sw").w_full().child(
                Switch::new(cfg.pip_gap_static)
                    .label(i18n::crosshair_static_gap())
                    .description(i18n::crosshair_static_gap_desc())
                    .on_toggle(move |s: &mut S| {
                        let c = write(s);
                        c.config.pip_gap_static = !c.config.pip_gap_static;
                        c.mark_dirty();
                    })
                    .build(kit),
            ),
        )
        .child(
            el().key("xh-hero-sw").w_full().child(
                Switch::new(cfg.disable_hero_specific_crosshairs)
                    .label(i18n::crosshair_disable_hero())
                    .description(i18n::crosshair_disable_hero_desc())
                    .on_toggle(move |s: &mut S| {
                        let c = write(s);
                        c.config.disable_hero_specific_crosshairs =
                            !c.config.disable_hero_specific_crosshairs;
                        c.mark_dirty();
                    })
                    .build(kit),
            ),
        )
        .child(
            el().w_full()
                .pt(12.0)
                .border_sides([1.0, 0.0, 0.0, 0.0], p.border)
                .child(
                    text(i18n::crosshair_game_explainer())
                        .font(type_::LABEL)
                        .color(p.text_muted)
                        .w_full()
                        .wrap(),
                ),
        )
}

#[allow(
    clippy::too_many_arguments,
    reason = "reusable RGB channel slider for foreground and outline color blocks"
)]
fn rgb_slider<S: 'static>(
    prefix: &'static str,
    channel: &'static str,
    label: &'static str,
    val: u8,
    p: &Palette,
    kit: &Kit,
    write: fn(&mut S) -> &mut CrosshairState,
    assign: fn(&mut CrosshairConfig, u8),
) -> El {
    col()
        .w_full()
        .gap(4.0)
        .child(
            row()
                .w_full()
                .center_y()
                .child(text(label).font(type_::LABEL).color(p.text_muted))
                .child(spacer())
                .child(text(format!("{val}")).font(MICRO_MONO).color(p.text)),
        )
        .child(
            Slider::new(format!("{prefix}-rgb-{channel}"), f32::from(val))
                .range(0.0..=255.0)
                .step(1.0)
                .fill()
                .hide_label()
                .label(label)
                .on_change(move |s: &mut S, v, _| {
                    #[allow(
                        clippy::cast_possible_truncation,
                        clippy::cast_sign_loss,
                        reason = "rounded and clamped to 0.0..=255.0 RGB channel range"
                    )]
                    let byte = v.round().clamp(0.0, 255.0) as u8;
                    let st = write(s);
                    assign(&mut st.config, byte);
                    st.mark_dirty();
                })
                .build(kit),
        )
}

#[allow(
    clippy::too_many_arguments,
    reason = "reusable studio slider widget takes key, bounds, theme, kit, and write/assign callbacks"
)]
fn float_slider<S: 'static>(
    key: &'static str,
    label: &'static str,
    val: f32,
    range: std::ops::RangeInclusive<f32>,
    step: f32,
    percent: bool,
    p: &Palette,
    kit: &Kit,
    write: fn(&mut S) -> &mut CrosshairState,
    assign: fn(&mut CrosshairConfig, f32),
) -> El {
    let val_str = if percent {
        format!("{:.0}%", val * 100.0)
    } else if (step - 1.0).abs() < f32::EPSILON {
        format!("{val:.0}")
    } else {
        format!("{val:.1}")
    };
    col()
        .w_full()
        .gap(4.0)
        .child(
            row()
                .w_full()
                .center_y()
                .child(text(label).font(type_::LABEL).color(p.text_muted))
                .child(spacer())
                .child(text(val_str).font(MICRO_MONO).color(p.text)),
        )
        .child(
            Slider::new(key, val)
                .range(range)
                .step(step)
                .fill()
                .hide_label()
                .label(label)
                .on_change(move |s: &mut S, v, _| {
                    let st = write(s);
                    let next = if (step - 1.0).abs() < f32::EPSILON {
                        v.round()
                    } else {
                        (v * 100.0).round() / 100.0
                    };
                    assign(&mut st.config, next);
                    st.mark_dirty();
                })
                .build(kit),
        )
}
