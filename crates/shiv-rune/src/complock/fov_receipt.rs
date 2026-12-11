//! CompLock FOV studio preview widget and right-hand resolved manifest / receipt rail.

use std::sync::Arc;

use rune::tok::{radius, type_};
use rune::{Curve, Easing, El, SurfaceFit, col, el, row, spacer, text};
use rune_kit::{Button, ButtonVariant, ControlSize, Divider, Kit, RollingText, Slider};
use shiv_app::format::fmt_size;
use shiv_core::complock::{Fov, site_url};

use super::{
    BIG_METRIC, CompLockState, KICKER, METRIC, MICRO_MONO, ManifestEntry, format_signed_pct,
    fov_degrees, fov_stock_box_ratio, fov_zoom_scale,
};
use crate::i18n;
use crate::performance::{self, PerfState};
use crate::theme::Palette;
use crate::ui_kit;

pub(super) fn fov_studio<S: 'static>(
    state: &CompLockState,
    fov: &Fov,
    preview_w: f32,
    preview_h: f32,
    p: &Palette,
    kit: &Kit,
    lens: fn(&mut S) -> &mut CompLockState,
) -> El {
    let stops = state.cached_fov_stops();
    let current = if stops.iter().any(|s| s == &state.fov_value) {
        state.fov_value.as_str()
    } else {
        fov.default.as_str()
    };
    let deg = fov_degrees(current);
    let cur_idx = stops.iter().position(|s| s == current).unwrap_or(0);
    #[allow(
        clippy::cast_precision_loss,
        reason = "discrete FOV stop count fits well within f32 mantissa"
    )]
    let max_idx = stops.len().saturating_sub(1) as f32;
    #[allow(
        clippy::cast_precision_loss,
        reason = "discrete FOV stop index fits well within f32 mantissa"
    )]
    let cur_idx_f = cur_idx as f32;

    let slider = el().key("fov-slider-box").child(
        Slider::new("fov-slider", cur_idx_f)
            .range(0.0..=max_idx.max(1.0))
            .step(1.0)
            .width(preview_w)
            .hide_label()
            .label(i18n::field_of_view())
            .value_text(format!("{deg}\u{00b0} ({current})"))
            .on_change(move |s: &mut S, val, _| lens(s).set_fov_index(val))
            .build(kit),
    );

    col()
        .w_full()
        .gap(10.0)
        .pt(8.0)
        .child(Divider::horizontal().build(kit))
        .child(
            row()
                .w_full()
                .center_y()
                .child(
                    text(i18n::field_of_view())
                        .font(KICKER)
                        .color(p.text_subtle),
                )
                .child(spacer())
                .child(
                    text(format!("{current} ({deg}\u{00b0})"))
                        .font(MICRO_MONO)
                        .color(p.text_muted),
                ),
        )
        .child(fov_viewport(state, fov, current, preview_w, preview_h, p))
        .child(slider)
        .child(fov_controls(stops, fov, current, preview_w, p, kit, lens))
}

fn fov_viewport(
    state: &CompLockState,
    fov: &Fov,
    current: &str,
    preview_w: f32,
    preview_h: f32,
    p: &Palette,
) -> El {
    let deg = fov_degrees(current);
    let delta_deg = deg.saturating_sub(fov_degrees("0"));
    let src_at = fov.src_at.unwrap_or(2.6);
    let zoom = fov_zoom_scale(current, src_at);
    let stock_ratio = fov_stock_box_ratio(current);
    let inner_w = (preview_w - 2.0).max(160.0);
    let inner_h = (preview_h - 2.0).max(90.0);

    let mut inner_img = el()
        .key("fov-preview-img")
        .w(inner_w)
        .h(inner_h)
        .fill(p.sunken)
        .scale(zoom)
        .scale_motion(Curve::tween(0.18, Easing::EASE_OUT));

    if let Some(src) = fov.src.as_deref()
        && let Some(url) = site_url(src)
    {
        if let Some(px) = state.preview_pixels.get(&url) {
            inner_img = inner_img.pixels_fit(px, SurfaceFit::Fill);
        } else {
            state.preview_pool.request(&url);
        }
    }

    let mut inner = el().w(inner_w).h(inner_h).fill(p.sunken).child(inner_img);

    if current != "0" && stock_ratio < 0.995 {
        let box_w = inner_w * stock_ratio;
        let box_h = inner_h * stock_ratio;
        let left = (inner_w - box_w) * 0.5;
        let top = (inner_h - box_h) * 0.5;
        inner = inner.child(
            el().absolute(left, top)
                .size(box_w, box_h)
                .border(1.5, p.accent)
                .border_dash(6.0, 4.0)
                .child(
                    el().absolute(6.0, 6.0)
                        .px(6.0)
                        .py(2.0)
                        .radius(3.0)
                        .fill(p.sunken.alpha(0.86))
                        .child(text(i18n::stock_16_9()).font(MICRO_MONO).color(p.accent)),
                ),
        );
    }

    let telemetry = row()
        .absolute(10.0, (inner_h - 36.0).max(8.0))
        .max_w((inner_w - 20.0).max(120.0))
        .px(10.0)
        .py(4.0)
        .gap(8.0)
        .center_y()
        .radius(4.0)
        .fill(p.sunken.alpha(0.88))
        .border(1.0, p.border_strong)
        .child(text(format!("{deg}\u{00b0}")).font(METRIC).color(p.text))
        .child(
            text(i18n::over_stock_deg(delta_deg))
                .font(MICRO_MONO)
                .color(if delta_deg > 0 { p.ok } else { p.text_muted })
                .shrink()
                .truncate(),
        )
        .child(
            text(format!("{} {current}", fov.cvar))
                .font(MICRO_MONO)
                .color(p.accent)
                .shrink()
                .truncate(),
        );
    inner = inner.child(telemetry);

    ui_kit::framed_media(radius::MD, 1.0, p.border_strong, p.sunken, inner)
        .key("fov-viewport")
        .w(preview_w)
        .h(preview_h)
}

fn fov_controls<S: 'static>(
    stops: &[String],
    fov: &Fov,
    current: &str,
    preview_w: f32,
    p: &Palette,
    kit: &Kit,
    lens: fn(&mut S) -> &mut CompLockState,
) -> El {
    let deg = fov_degrees(current);
    let last_val = stops.last().map_or("2.60", String::as_str);
    let presets = row()
        .gap(6.0)
        .center_y()
        .wrap()
        .child(fov_preset_btn(
            "fov-stock",
            i18n::stock_label(),
            "0",
            current,
            kit,
            lens,
        ))
        .child(fov_preset_btn(
            "fov-default",
            i18n::complock_preset(),
            &fov.default,
            current,
            kit,
            lens,
        ))
        .child(fov_preset_btn(
            "fov-widest",
            i18n::widest_preset(),
            last_val,
            current,
            kit,
            lens,
        ));
    let stepper = row()
        .gap(8.0)
        .center_y()
        .child(
            el().key("fov-minus").child(
                Button::new("-")
                    .variant(ButtonVariant::Neutral)
                    .control_size(ControlSize::Regular)
                    .on_press(move |s: &mut S| lens(s).step_fov(-1))
                    .build(kit),
            ),
        )
        .child(
            RollingText::new("fov-deg-roll", format!("{deg}\u{00b0}"))
                .value(f64::from(deg))
                .font(METRIC)
                .color(p.text)
                .build(kit),
        )
        .child(
            el().key("fov-plus").child(
                Button::new("+")
                    .variant(ButtonVariant::Neutral)
                    .control_size(ControlSize::Regular)
                    .on_press(move |s: &mut S| lens(s).step_fov(1))
                    .build(kit),
            ),
        );
    if preview_w < 380.0 {
        col().w(preview_w).gap(8.0).child(presets).child(stepper)
    } else {
        row()
            .w(preview_w)
            .gap(8.0)
            .center_y()
            .child(presets)
            .child(spacer())
            .child(stepper)
    }
}

fn fov_preset_btn<S: 'static>(
    key: &'static str,
    label: &'static str,
    target: &str,
    current: &str,
    kit: &Kit,
    lens: fn(&mut S) -> &mut CompLockState,
) -> El {
    let active = current == target;
    let val = target.to_owned();
    el().key(key).child(
        Button::new(label)
            .variant(if active {
                ButtonVariant::Submit
            } else {
                ButtonVariant::Neutral
            })
            .control_size(ControlSize::Regular)
            .on_press(move |s: &mut S| lens(s).set_fov(&val))
            .build(kit),
    )
}

fn receipt_manifest_column(manifest: &[ManifestEntry], p: &Palette) -> El {
    let mut manifest_list = col().w_full().gap(6.0);
    for item in manifest {
        manifest_list = manifest_list.child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .child(
                    text(item.title.clone())
                        .font(type_::LABEL)
                        .color(p.text)
                        .grow(1.0)
                        .min_w(0.0)
                        .shrink()
                        .truncate(),
                )
                .child(
                    text(item.detail.clone())
                        .font(MICRO_MONO)
                        .color(p.text_muted),
                ),
        );
    }
    col()
        .w_full()
        .gap(6.0)
        .child(
            text(i18n::pack_manifest())
                .font(KICKER)
                .color(p.text_subtle),
        )
        .child(manifest_list)
}

fn receipt_actions_column<S: 'static>(
    state: &CompLockState,
    perf: &PerfState,
    game_running: bool,
    p: &Palette,
    kit: &Kit,
    lens: fn(&mut S) -> &mut CompLockState,
    perf_hooks: performance::Hooks<S>,
) -> El {
    let pw = perf_hooks.write;
    let pack_stage = Arc::clone(&state.pack);
    let fov_stage = state.fov_value.clone();
    let applying = perf.apply_phase.is_applying();
    let has_any_complock = !perf.installed_packs.is_empty()
        || perf.builder_hpbars.is_some()
        || perf.builder_hitsound
        || perf.complock_disk.is_active()
        || perf.has_gameinfo_backup;

    let mut actions = col().w_full().gap(8.0).child(
        el().key("complock-stage-all").w_full().child(
            Button::new(i18n::complock_stage_gameinfo_profile())
                .variant(ButtonVariant::Submit)
                .control_size(ControlSize::Large)
                .on_press(move |s: &mut S| pw(s).stage_complock_profile(&pack_stage, &fov_stage))
                .build(kit),
        ),
    );

    if perf.has_gameinfo_backup {
        let mut undo_btn = Button::new(i18n::complock_undo_gameinfo())
            .variant(ButtonVariant::Outline)
            .control_size(ControlSize::Regular)
            .on_press(move |s: &mut S| performance::restore_gameinfo(s, perf_hooks));
        if game_running || applying {
            undo_btn = undo_btn.state(rune_kit::State::Disabled);
        }
        actions = actions.child(
            el().key("complock-undo-gameinfo")
                .w_full()
                .child(undo_btn.build(kit)),
        );
    }

    if has_any_complock {
        if perf.remove_complock_confirm {
            let mut confirm_btn = Button::new(i18n::complock_confirm_remove())
                .variant(ButtonVariant::Danger)
                .control_size(ControlSize::Regular)
                .on_press(move |s: &mut S| performance::remove_all_complock(s, perf_hooks));
            if game_running || applying {
                confirm_btn = confirm_btn.state(rune_kit::State::Disabled);
            }
            actions = actions.child(
                row()
                    .key("complock-remove-confirm")
                    .w_full()
                    .gap(6.0)
                    .child(el().grow(1.0).child(confirm_btn.build(kit)))
                    .child(
                        Button::new(i18n::cancel())
                            .variant(ButtonVariant::Ghost)
                            .control_size(ControlSize::Regular)
                            .on_press(move |s: &mut S| pw(s).remove_complock_confirm = false)
                            .build(kit),
                    ),
            );
        } else {
            let mut rm_btn = Button::new(i18n::complock_remove_all())
                .variant(ButtonVariant::Danger)
                .control_size(ControlSize::Regular)
                .on_press(move |s: &mut S| pw(s).remove_complock_confirm = true);
            if game_running || applying {
                rm_btn = rm_btn.state(rune_kit::State::Disabled);
            }
            actions = actions.child(
                el().key("complock-remove-all")
                    .w_full()
                    .child(rm_btn.build(kit)),
            );
        }
    }

    actions
        .child(
            el().key("complock-reset").w_full().child(
                Button::new(i18n::reset_defaults())
                    .variant(ButtonVariant::Ghost)
                    .control_size(ControlSize::Regular)
                    .on_press(move |s: &mut S| lens(s).reset_defaults())
                    .build(kit),
            ),
        )
        .child(
            text(i18n::complock_stage_hint())
                .font(type_::LABEL)
                .color(p.text_subtle)
                .w_full()
                .wrap(),
        )
}

#[allow(
    clippy::too_many_arguments,
    reason = "receipt rail passes studio state, perf state, responsive stacked flag, theme, kit, and hooks"
)]
pub(super) fn receipt_rail<S: 'static>(
    state: &CompLockState,
    perf: &PerfState,
    game_running: bool,
    stacked: bool,
    p: &Palette,
    kit: &Kit,
    lens: fn(&mut S) -> &mut CompLockState,
    perf_hooks: performance::Hooks<S>,
) -> El {
    let (avg_gain, low_gain) = state.cached_fps_gain();
    let manifest = state.cached_manifest();
    let total_bytes = state.cached_total_bytes();
    let deg = fov_degrees(&state.fov_value);

    let rail_body = col()
        .w_full()
        .padding(16.0)
        .gap(10.0)
        .child(
            row()
                .w_full()
                .center_y()
                .child(text(i18n::your_pack()).font(KICKER).color(p.accent))
                .child(spacer())
                .child(
                    text(format!("{deg}\u{00b0} FOV"))
                        .font(MICRO_MONO)
                        .color(p.text_muted),
                ),
        )
        .child(receipt_fps_box(avg_gain, low_gain, p, kit))
        .child(
            text(i18n::active_options_count(state.enabled.len()))
                .font(type_::LABEL)
                .color(p.text_muted),
        )
        .child(Divider::horizontal().build(kit))
        .child(receipt_manifest_column(manifest, p))
        .child(Divider::horizontal().build(kit))
        .child(
            row()
                .w_full()
                .center_y()
                .child(
                    text(i18n::total_download())
                        .font(type_::LABEL)
                        .color(p.text_muted)
                        .grow(1.0),
                )
                .child(text(fmt_size(Some(total_bytes))).font(METRIC).color(p.text)),
        )
        .child(receipt_actions_column(
            state,
            perf,
            game_running,
            p,
            kit,
            lens,
            perf_hooks,
        ));

    let rail = col().key("complock-receipt");
    let rail = if stacked {
        rail.w_full()
    } else {
        rail.w(276.0)
    };
    rail.radius(radius::MD)
        .clip_rounded(radius::MD)
        .fill(p.surface_raised)
        .border(1.0, p.border_strong)
        .child(el().w_full().h(3.0).fill(p.accent))
        .child(rail_body)
}

fn receipt_fps_box(avg_gain: f64, low_gain: f64, p: &Palette, kit: &Kit) -> El {
    col()
        .w_full()
        .padding(12.0)
        .gap(6.0)
        .radius(radius::SM)
        .fill(p.sunken)
        .border(1.0, p.border)
        .child(
            text(i18n::estimated_fps_gain())
                .font(KICKER)
                .color(p.text_subtle),
        )
        .child(
            row()
                .w_full()
                .gap(12.0)
                .center_y()
                .child(
                    col()
                        .child(
                            RollingText::new("receipt-avg", format_signed_pct(avg_gain))
                                .value(avg_gain * 100.0)
                                .font(BIG_METRIC)
                                .color(p.ok)
                                .build(kit),
                        )
                        .child(
                            text(i18n::avg_metric())
                                .font(MICRO_MONO)
                                .color(p.text_muted),
                        ),
                )
                .child(
                    col()
                        .child(
                            RollingText::new("receipt-low", format_signed_pct(low_gain))
                                .value(low_gain * 100.0)
                                .font(BIG_METRIC)
                                .color(p.ok)
                                .build(kit),
                        )
                        .child(
                            text(i18n::low_metric())
                                .font(MICRO_MONO)
                                .color(p.text_muted),
                        ),
                ),
        )
        .child(
            text(i18n::vs_vanilla())
                .font(MICRO_MONO)
                .color(p.text_subtle),
        )
}
