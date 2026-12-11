//! Interactive crosshair preview stage: 2560x1440 1:1 WebP scene crop scaled only by zoom,
//! Panorama-exact device-pixel reticle rasterization, pointer aim tracking, and floating scene/zoom chips.

use rune::tok::{TextStyle, radius};
use rune::{Color, Cursor, El, Pixels, SurfaceFit, Tx, el, icon, row, text};
use rune_kit::{Kit, SegmentedControl};
use shiv_core::crosshair::{crosshair_reach, render_rgba};

use super::{CrosshairState, ResolutionPreset, ReticleCacheKey, StageBackground};
use crate::i18n;
use crate::icons;
use crate::theme::Palette;

const STREET_BACKDROP_WEBP: &[u8] = include_bytes!("../../assets/crosshair/street.webp");
const SANDBOX_BACKDROP_WEBP: &[u8] = include_bytes!("../../assets/crosshair/sandbox.webp");

const STAGE_CAPTURE_W: f32 = 2560.0;
const STAGE_CAPTURE_H: f32 = 1440.0;
const RETICLE_DPR: f32 = 2.0;

const HINT_FONT: TextStyle = TextStyle::new(11.0, 500.0);
const PLAIN_TILE_FONT: TextStyle = TextStyle::new(9.0, 700.0).tracking(0.6);
const ZOOM_CHIP_FONT: TextStyle = TextStyle::new(11.5, 600.0).mono();

fn decode_backdrop(bytes: &[u8]) -> Pixels {
    if let Ok(img) = image::load_from_memory_with_format(bytes, image::ImageFormat::WebP) {
        let rgba = img.to_rgba8();
        Pixels::from_rgba(rgba.width(), rgba.height(), rgba.into_raw())
    } else {
        Pixels::new()
    }
}

fn decode_thumbnail(bytes: &[u8]) -> Pixels {
    if let Ok(img) = image::load_from_memory_with_format(bytes, image::ImageFormat::WebP) {
        let thumb = img
            .resize_to_fill(96, 54, image::imageops::FilterType::Triangle)
            .to_rgba8();
        Pixels::from_rgba(thumb.width(), thumb.height(), thumb.into_raw())
    } else {
        Pixels::new()
    }
}

fn active_backdrop_pixels(state: &CrosshairState, bg: StageBackground) -> Option<Pixels> {
    if bg == StageBackground::Plain {
        return None;
    }
    let mut cache = state.pixels.borrow_mut();
    if let Some((cached_bg, ref px)) = cache.active_backdrop
        && cached_bg == bg
    {
        return Some(px.clone());
    }
    let bytes = match bg {
        StageBackground::Street => STREET_BACKDROP_WEBP,
        StageBackground::Sandbox => SANDBOX_BACKDROP_WEBP,
        StageBackground::Plain => return None,
    };
    let px = decode_backdrop(bytes);
    cache.active_backdrop = Some((bg, px.clone()));
    Some(px)
}

fn picker_thumbnail(state: &CrosshairState, bg: StageBackground) -> Option<Pixels> {
    let mut cache = state.pixels.borrow_mut();
    match bg {
        StageBackground::Street => Some(
            cache
                .thumb_street
                .get_or_insert_with(|| decode_thumbnail(STREET_BACKDROP_WEBP))
                .clone(),
        ),
        StageBackground::Sandbox => Some(
            cache
                .thumb_sandbox
                .get_or_insert_with(|| decode_thumbnail(SANDBOX_BACKDROP_WEBP))
                .clone(),
        ),
        StageBackground::Plain => None,
    }
}

#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "canvas size is explicitly clamped to [120, 1400] and forced even"
)]
fn reticle_canvas_pixels(state: &CrosshairState, scale: f32, device_to_css: f32) -> (u32, Pixels) {
    let reach = crosshair_reach(&state.config);
    let raw = (2.0 * (reach * scale * device_to_css).ceil()).clamp(120.0, 1400.0) as u32;
    let canvas_size = raw + (raw % 2);
    let key = ReticleCacheKey::from(&state.config, state.resolution, state.zoom, canvas_size);

    let mut cache = state.pixels.borrow_mut();
    if let Some((cached_key, ref px)) = cache.reticle
        && cached_key == key
    {
        return (canvas_size, px.clone());
    }
    let (w, h, rgba) = render_rgba(
        &state.config,
        canvas_size,
        scale,
        device_to_css,
        RETICLE_DPR,
    );
    let px = Pixels::from_rgba(w, h, rgba);
    cache.reticle = Some((key, px.clone()));
    (canvas_size, px)
}

pub(super) fn view<S: 'static>(
    state: &CrosshairState,
    p: &Palette,
    kit: &Kit,
    write: fn(&mut S) -> &mut CrosshairState,
) -> El {
    let scale = state.resolution.scale();
    let zoom = state.zoom.factor();
    // Same formula as Grimoire CrosshairStage: the simulated capture screen is
    // 1440 capture px tall shown at `zoom` logical px each, regardless of selected resolution.
    let device_to_css = (STAGE_CAPTURE_H * zoom) / (1080.0 * scale);
    let (canvas_size, reticle_px) = reticle_canvas_pixels(state, scale, device_to_css);
    #[allow(
        clippy::cast_precision_loss,
        reason = "canvas_size <= 1400 fits exact precision in f32"
    )]
    let cs = canvas_size as f32;

    let bg_w = STAGE_CAPTURE_W * zoom;
    let bg_h = STAGE_CAPTURE_H * zoom;

    let mut center_anchor = el().size(0.0, 0.0);
    if let Some(bg_px) = active_backdrop_pixels(state, state.background) {
        center_anchor = center_anchor.child(
            el().key("xh-backdrop-img")
                .absolute(-bg_w * 0.5, -bg_h * 0.5)
                .size(bg_w, bg_h)
                .pixels_fit(&bg_px, SurfaceFit::Stretch),
        );
    }
    center_anchor = center_anchor.child(
        el().key("xh-reticle-img")
            .absolute(-cs * 0.5, -cs * 0.5)
            .size(cs, cs)
            .live_offset(&state.pointer_offset)
            .pixels_fit(&reticle_px, SurfaceFit::Stretch),
    );

    let follow_hint = row()
        .key("xh-follow-hint")
        .pin(Some(0.0), None, Some(0.0), Some(12.0))
        .center()
        .live_opacity(&state.hint_opacity)
        .child(
            el().px(12.0)
                .py(5.0)
                .radius(999.0)
                .fill(Color::BLACK.alpha(0.62))
                .border(1.0, Color::WHITE.alpha(0.14))
                .child(
                    text(i18n::crosshair_follow_hint())
                        .font(HINT_FONT)
                        .color(Color::WHITE.alpha(0.82)),
                ),
        );

    let hit_layer = el()
        .key("xh-stage-hit")
        .absolute(0.0, 0.0)
        .w_full()
        .h_full()
        .hit()
        .cursor(Cursor::Hidden)
        .on_pointer_move_local(move |s: &mut S, ev, tx: &mut Tx| {
            write(s)
                .pointer_offset
                .set([ev.x - ev.w * 0.5, ev.y - ev.h * 0.5]);
            tx.live_only();
        })
        .on_hover_change(move |s: &mut S, inside, tx: &mut Tx| {
            let c = write(s);
            if inside {
                c.hint_opacity.set(0.0);
            } else {
                c.pointer_offset.set([0.0, 0.0]);
                c.hint_opacity.set(1.0);
            }
            tx.live_only();
        })
        .child(el().w_full().h_full().center().child(center_anchor))
        .child(follow_hint);

    let stage_dark = Color {
        r: 0.09,
        g: 0.11,
        b: 0.14,
        a: 1.0,
    };

    el().key("xh-stage-frame")
        .w_full()
        .radius(radius::MD)
        .continuous_corners()
        .clip_rounded(radius::MD)
        .fill(stage_dark)
        .border(1.0, p.border_strong)
        .child(hit_layer)
        .child(scene_picker_pill(state, p, write))
        .child(resolution_zoom_pill(state, kit, write))
}

fn scene_picker_pill<S: 'static>(
    state: &CrosshairState,
    p: &Palette,
    write: fn(&mut S) -> &mut CrosshairState,
) -> El {
    let mut strip = row()
        .key("xh-scene-picker")
        .absolute(12.0, 12.0)
        .gap(6.0)
        .padding(5.0)
        .center_y()
        .radius(radius::SM)
        .fill(Color::BLACK.alpha(0.58))
        .border(1.0, Color::WHITE.alpha(0.14));

    for bg in StageBackground::ALL {
        let active = state.background == bg;
        let tip = bg.label();
        let mut tile = el()
            .key(match bg {
                StageBackground::Street => "xh-bg-street",
                StageBackground::Sandbox => "xh-bg-sandbox",
                StageBackground::Plain => "xh-bg-plain",
            })
            .size(48.0, 32.0)
            .radius(4.0)
            .clip_rounded(4.0)
            .cursor(Cursor::Pointer)
            .fill(Color {
                r: 0.12,
                g: 0.14,
                b: 0.17,
                a: 1.0,
            })
            .border(
                if active { 2.0 } else { 1.0 },
                if active {
                    p.accent
                } else {
                    Color::WHITE.alpha(0.18)
                },
            )
            .label(tip)
            .help(tip)
            .on_press(move |s: &mut S| write(s).background = bg);

        if let Some(thumb_px) = picker_thumbnail(state, bg) {
            tile = tile.child(
                el().w_full()
                    .h_full()
                    .pixels_fit(&thumb_px, SurfaceFit::Fill),
            );
        } else {
            tile = tile.center().child(
                text(tip)
                    .font(PLAIN_TILE_FONT)
                    .color(Color::WHITE.alpha(0.75)),
            );
        }
        strip = strip.child(tile);
    }
    strip
}

fn zoom_step_button<S: 'static>(
    key: &'static str,
    ico: &'static rune::Icon,
    label: &'static str,
    enabled: bool,
    on_press: impl Fn(&mut S) + 'static,
) -> El {
    let mut btn = el()
        .key(key)
        .size(26.0, 26.0)
        .center()
        .radius(4.0)
        .label(label)
        .help(label)
        .child(icon(ico, 14.0).color(if enabled {
            Color::WHITE.alpha(0.85)
        } else {
            Color::WHITE.alpha(0.32)
        }));
    if enabled {
        btn = btn
            .cursor(Cursor::Pointer)
            .hover_fill(Color::WHITE.alpha(0.12))
            .on_press(on_press);
    }
    btn
}

fn resolution_zoom_pill<S: 'static>(
    state: &CrosshairState,
    kit: &Kit,
    write: fn(&mut S) -> &mut CrosshairState,
) -> El {
    let res_labels = ResolutionPreset::ALL.map(ResolutionPreset::label);
    let res_idx = ResolutionPreset::ALL
        .iter()
        .position(|&r| r == state.resolution)
        .unwrap_or(1);

    let zoom_out = zoom_step_button(
        "xh-zoom-out",
        &icons::ZOOM_OUT,
        i18n::crosshair_zoom_out(),
        state.zoom.step_down().is_some(),
        move |s: &mut S| {
            let c = write(s);
            if let Some(next) = c.zoom.step_down() {
                c.zoom = next;
            }
        },
    );

    let zoom_label = i18n::crosshair_zoom_factor(state.zoom.label());
    let zoom_reset = el()
        .key("xh-zoom-reset")
        .w(42.0)
        .h(26.0)
        .center()
        .radius(4.0)
        .cursor(Cursor::Pointer)
        .hover_fill(Color::WHITE.alpha(0.12))
        .label(i18n::crosshair_zoom_reset())
        .help(i18n::crosshair_zoom_reset())
        .child(
            text(zoom_label)
                .font(ZOOM_CHIP_FONT)
                .color(Color::WHITE.alpha(0.95)),
        )
        .on_press(move |s: &mut S| write(s).zoom = super::ZoomStep::Z100);

    let zoom_in = zoom_step_button(
        "xh-zoom-in",
        &icons::ZOOM_IN,
        i18n::crosshair_zoom_in(),
        state.zoom.step_up().is_some(),
        move |s: &mut S| {
            let c = write(s);
            if let Some(next) = c.zoom.step_up() {
                c.zoom = next;
            }
        },
    );

    row()
        .key("xh-stage-controls")
        .pin(None, Some(12.0), Some(12.0), None)
        .gap(8.0)
        .px(8.0)
        .py(5.0)
        .center_y()
        .radius(radius::SM)
        .fill(Color::BLACK.alpha(0.58))
        .border(1.0, Color::WHITE.alpha(0.14))
        .child(
            el().key("xh-res-seg").child(
                SegmentedControl::new(&res_labels, Some(res_idx))
                    .fit()
                    .label(i18n::crosshair_resolution_label())
                    .on_pick(move |s: &mut S, i, _| {
                        if let Some(&picked) = ResolutionPreset::ALL.get(i) {
                            write(s).resolution = picked;
                        }
                    })
                    .build(kit),
            ),
        )
        .child(el().w(1.0).h(18.0).fill(Color::WHITE.alpha(0.16)))
        .child(
            row()
                .gap(2.0)
                .center_y()
                .child(zoom_out)
                .child(zoom_reset)
                .child(zoom_in),
        )
}
