//! Exact Deadlock Panorama crosshair geometry and software RGBA rasterizer.
//!
//! Matches `client.dll` + `element_gun.vcss`:
//! - sizes are composed in 1080p layout units, then snapped ONCE to whole device pixels (`scale`)
//! - centres are unsnapped (`center_nopixelsnap`), so leading edges round half-up
//! - float size convars truncate toward zero (`cvttss2si`) before composing
//! - outline borders paint inward from the outer box

use super::{CrosshairConfig, Rgb};

/// `cppArcDefaultOffset` in `element_gun.vcss`.
const PIP_BASE_OFFSET: f32 = 4.0;

/// Axis-aligned box in whole device px, relative to the screen centre.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CrosshairRect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

/// Complete rasterized panel layout in device pixels relative to screen centre.
#[derive(Debug, Clone, PartialEq)]
pub struct CrosshairLayout {
    pub pips: Vec<CrosshairRect>,
    pub pip_outlines: Vec<CrosshairRect>,
    pub pip_outline_border: f32,
    pub dot_size: f32,
    pub dot_outline_size: f32,
    pub dot_outline_border: f32,
}

#[inline]
fn round_half_up(v: f32) -> f32 {
    (v + 0.5).floor()
}

/// Compute whole-device-pixel layout matching Deadlock's Panorama gun HUD element.
#[must_use]
pub fn compute_layout(c: &CrosshairConfig, scale: f32) -> CrosshairLayout {
    let pip_width = c.width.trunc();
    let pip_height = c.height.trunc();
    let pip_gap = c.gap.trunc();
    let pip_outline_gap = c.pip_outline_gap.trunc();
    let pip_outline_border = c.pip_outline_border.trunc();
    let dot_size = c.dot_size.trunc();
    let dot_outline_gap = c.dot_outline_gap.trunc();
    let dot_outline_border = c.dot_outline_border.trunc();

    let dev = |v: f32| round_half_up(v * scale);
    let edge = |centre: f32, size: f32| round_half_up(centre * scale - size * 0.5);

    let d = PIP_BASE_OFFSET + pip_gap;
    let specs: [(f32, f32, f32, f32); 4] = [
        (0.0, -d, pip_width, pip_height),
        (0.0, d, pip_width, pip_height),
        (-d, 0.0, pip_height, pip_width),
        (d, 0.0, pip_height, pip_width),
    ];

    let make_box = |(cx, cy, w, h): (f32, f32, f32, f32), grow: f32| -> CrosshairRect {
        let dw = dev(w + grow);
        let dh = dev(h + grow);
        CrosshairRect {
            x: edge(cx, dw),
            y: edge(cy, dh),
            w: dw,
            h: dh,
        }
    };

    let (pips, pip_outlines) = if pip_width > 0.0 && pip_height > 0.0 {
        let pips = specs.into_iter().map(|p| make_box(p, 0.0)).collect();
        let grow = pip_outline_gap + 2.0 * pip_outline_border;
        let outlines = specs.into_iter().map(|p| make_box(p, grow)).collect();
        (pips, outlines)
    } else {
        (Vec::new(), Vec::new())
    };

    CrosshairLayout {
        pips,
        pip_outlines,
        pip_outline_border: dev(pip_outline_border),
        dot_size: dev(dot_size),
        dot_outline_size: dev(dot_size + dot_outline_gap + 2.0 * dot_outline_border),
        dot_outline_border: dev(dot_outline_border),
    }
}

/// How far from the centre the crosshair reaches in 1080p layout px (with margin).
#[must_use]
pub fn crosshair_reach(c: &CrosshairConfig) -> f32 {
    let d = (PIP_BASE_OFFSET + c.gap.trunc()).abs();
    let pip_reach = d + c.height * 0.5 + c.pip_outline_gap * 0.5 + c.pip_outline_border;
    let dot_reach = f32::midpoint(c.dot_size, c.dot_outline_gap) + c.dot_outline_border;
    pip_reach.max(dot_reach) + 4.0
}

#[inline]
fn blend_pixel(buf: &mut [u8], idx: usize, rgb: Rgb, src_a: f32) {
    if src_a <= 0.0 {
        return;
    }
    let sa = src_a.clamp(0.0, 1.0);
    let sr = f32::from(rgb.r) / 255.0;
    let sg = f32::from(rgb.g) / 255.0;
    let sb = f32::from(rgb.b) / 255.0;

    let dr = f32::from(buf[idx]) / 255.0;
    let dg = f32::from(buf[idx + 1]) / 255.0;
    let db = f32::from(buf[idx + 2]) / 255.0;
    let da = f32::from(buf[idx + 3]) / 255.0;

    let out_a = sa + da * (1.0 - sa);
    if out_a <= 1e-6 {
        return;
    }
    let inv_out_a = 1.0 / out_a;
    let inv_sa = 1.0 - sa;
    let or = (sr * sa + dr * da * inv_sa) * inv_out_a;
    let og = (sg * sa + dg * da * inv_sa) * inv_out_a;
    let ob = (sb * sa + db * da * inv_sa) * inv_out_a;

    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "clamped to [0.0, 255.0]"
    )]
    {
        buf[idx] = (or * 255.0).round().clamp(0.0, 255.0) as u8;
        buf[idx + 1] = (og * 255.0).round().clamp(0.0, 255.0) as u8;
        buf[idx + 2] = (ob * 255.0).round().clamp(0.0, 255.0) as u8;
        buf[idx + 3] = (out_a * 255.0).round().clamp(0.0, 255.0) as u8;
    }
}

#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss,
    reason = "pixel coordinates are clamped to buffer bounds [0, px]"
)]
fn fill_rect(buf: &mut [u8], px: u32, rect: [f32; 4], rgb: Rgb, opacity: f32) {
    let [rx, ry, rw, rh] = rect;
    if rw <= 0.0 || rh <= 0.0 || opacity <= 0.0 {
        return;
    }
    let x0 = rx;
    let y0 = ry;
    let x1 = rx + rw;
    let y1 = ry + rh;

    let min_x = (x0.floor().max(0.0) as u32).min(px);
    let max_x = (x1.ceil().max(0.0) as u32).min(px);
    let min_y = (y0.floor().max(0.0) as u32).min(px);
    let max_y = (y1.ceil().max(0.0) as u32).min(px);

    for py in min_y..max_y {
        let cy = ((py as f32 + 1.0).min(y1) - (py as f32).max(y0)).max(0.0);
        if cy <= 0.0 {
            continue;
        }
        let row_off = (py as usize) * (px as usize) * 4;
        for px_i in min_x..max_x {
            let cx = ((px_i as f32 + 1.0).min(x1) - (px_i as f32).max(x0)).max(0.0);
            let cov = cx * cy;
            if cov > 0.0 {
                blend_pixel(buf, row_off + (px_i as usize) * 4, rgb, opacity * cov);
            }
        }
    }
}

#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss,
    clippy::too_many_arguments,
    reason = "pixel coordinates are clamped to buffer bounds [0, px]"
)]
fn fill_annulus(
    buf: &mut [u8],
    px: u32,
    center: [f32; 2],
    r_out: f32,
    r_in: f32,
    rgb: Rgb,
    opacity: f32,
) {
    // 4x4 subpixel supersampling reproduces crisp anti-aliased Panorama rounded arcs.
    const SUB: [f32; 4] = [0.125, 0.375, 0.625, 0.875];
    let [cx, cy] = center;
    if r_out <= 0.0 || opacity <= 0.0 {
        return;
    }
    let r_out_sq = r_out * r_out;
    let r_in_sq = r_in * r_in;

    let min_x = ((cx - r_out - 1.0).floor().max(0.0) as u32).min(px);
    let max_x = ((cx + r_out + 1.0).ceil().max(0.0) as u32).min(px);
    let min_y = ((cy - r_out - 1.0).floor().max(0.0) as u32).min(px);
    let max_y = ((cy + r_out + 1.0).ceil().max(0.0) as u32).min(px);

    for py in min_y..max_y {
        let row_off = (py as usize) * (px as usize) * 4;
        for px_i in min_x..max_x {
            let mut hits = 0_u32;
            for sy in SUB {
                let dy = (py as f32 + sy) - cy;
                let dy_sq = dy * dy;
                for sx in SUB {
                    let dx = (px_i as f32 + sx) - cx;
                    let d2 = dx * dx + dy_sq;
                    if d2 <= r_out_sq && (r_in <= 0.0 || d2 >= r_in_sq) {
                        hits += 1;
                    }
                }
            }
            if hits > 0 {
                let cov = (hits as f32) / 16.0;
                blend_pixel(buf, row_off + (px_i as usize) * 4, rgb, opacity * cov);
            }
        }
    }
}

/// Rasterize the crosshair into a transparent RGBA8 buffer (`width, height, rgba`).
///
/// `logical_size` is the canvas size in CSS/logical points, `scale` is `resolution_h / 1080.0`,
/// `zoom` is the CSS-px-per-device-px factor (`deviceToCss`), and `dpr` is the backing store density.
#[must_use]
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss,
    reason = "canvas dimensions are explicitly clamped to [1, 2800]"
)]
pub fn render_rgba(
    cfg: &CrosshairConfig,
    logical_size: u32,
    scale: f32,
    zoom: f32,
    dpr: f32,
) -> (u32, u32, Vec<u8>) {
    let px = ((logical_size as f32) * dpr).round().clamp(1.0, 2800.0) as u32;
    let mut buf = vec![0_u8; (px as usize) * (px as usize) * 4];
    let center = (px as f32) * 0.5;
    let mul = zoom * dpr;
    let layout = compute_layout(cfg, scale);

    // 1. Pip outlines (inward border strips so the interior remains punched out).
    if layout.pip_outline_border > 0.0 && cfg.pip_outline_opacity > 0.0 {
        let border = layout.pip_outline_border * mul;
        for outline in &layout.pip_outlines {
            let ox = center + outline.x * mul;
            let oy = center + outline.y * mul;
            let ow = outline.w * mul;
            let oh = outline.h * mul;
            if ow > 2.0 * border && oh > 2.0 * border {
                fill_rect(
                    &mut buf,
                    px,
                    [ox, oy, ow, border],
                    cfg.outline_color,
                    cfg.pip_outline_opacity,
                );
                fill_rect(
                    &mut buf,
                    px,
                    [ox, oy + oh - border, ow, border],
                    cfg.outline_color,
                    cfg.pip_outline_opacity,
                );
                fill_rect(
                    &mut buf,
                    px,
                    [ox, oy + border, border, oh - 2.0 * border],
                    cfg.outline_color,
                    cfg.pip_outline_opacity,
                );
                fill_rect(
                    &mut buf,
                    px,
                    [ox + ow - border, oy + border, border, oh - 2.0 * border],
                    cfg.outline_color,
                    cfg.pip_outline_opacity,
                );
            } else {
                fill_rect(
                    &mut buf,
                    px,
                    [ox, oy, ow, oh],
                    cfg.outline_color,
                    cfg.pip_outline_opacity,
                );
            }
        }
    }

    // 2. Dot outline annulus.
    if layout.dot_outline_border > 0.0
        && cfg.dot_outline_opacity > 0.0
        && layout.dot_outline_size > 0.0
    {
        let r_out = (layout.dot_outline_size * 0.5) * mul;
        let r_in = (r_out - layout.dot_outline_border * mul).max(0.0);
        fill_annulus(
            &mut buf,
            px,
            [center, center],
            r_out,
            r_in,
            cfg.outline_color,
            cfg.dot_outline_opacity,
        );
    }

    // 3. Pips.
    if cfg.pip_opacity > 0.0 {
        for pip in &layout.pips {
            fill_rect(
                &mut buf,
                px,
                [
                    center + pip.x * mul,
                    center + pip.y * mul,
                    pip.w * mul,
                    pip.h * mul,
                ],
                cfg.color,
                cfg.pip_opacity,
            );
        }
    }

    // 4. Center dot.
    if cfg.dot_opacity > 0.0 && layout.dot_size > 0.0 {
        fill_annulus(
            &mut buf,
            px,
            [center, center],
            (layout.dot_size * 0.5) * mul,
            0.0,
            cfg.color,
            cfg.dot_opacity,
        );
    }

    (px, px, buf)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCALE_1440: f32 = 1440.0 / 1080.0;

    #[test]
    fn keeps_1px_pip_exactly_one_device_pixel_at_1440p() {
        let cfg = CrosshairConfig {
            width: 1.0,
            height: 6.0,
            ..CrosshairConfig::default()
        };
        let layout = compute_layout(&cfg, SCALE_1440);
        assert_eq!(layout.pips[0].w, 1.0);
    }

    #[test]
    fn composes_sizes_in_layout_units_and_snaps_once() {
        let cfg = CrosshairConfig {
            width: 1.0,
            height: 6.0,
            pip_outline_gap: 0.0,
            pip_outline_border: 1.0,
            ..CrosshairConfig::default()
        };
        let layout = compute_layout(&cfg, SCALE_1440);
        assert_eq!(layout.pip_outlines[0].w, 4.0);
    }

    #[test]
    fn truncates_float_convars_toward_zero_before_use() {
        let cfg = CrosshairConfig {
            dot_size: 8.301_266,
            ..CrosshairConfig::default()
        };
        let layout = compute_layout(&cfg, 1.0);
        assert_eq!(layout.dot_size, 8.0);
    }

    #[test]
    fn places_pip_centres_at_4_plus_pip_gap() {
        let cfg = CrosshairConfig {
            gap: 4.0,
            width: 2.0,
            height: 16.0,
            ..CrosshairConfig::default()
        };
        let layout = compute_layout(&cfg, 1.0);
        assert_eq!(layout.pips[0].y, -16.0);
        assert_eq!(layout.pips[0].h, 16.0);
    }

    #[test]
    fn rounds_unsnapped_leading_edge_half_up() {
        let cfg = CrosshairConfig {
            gap: 1.0,
            width: 1.0,
            height: 6.0,
            pip_outline_gap: 0.0,
            pip_outline_border: 1.0,
            ..CrosshairConfig::default()
        };
        let layout = compute_layout(&cfg, SCALE_1440);
        let top = layout.pip_outlines[0];
        let bottom = layout.pip_outlines[1];
        assert_eq!(top.h, 11.0);
        assert_eq!(top.y, -12.0);
        assert_eq!(bottom.y + bottom.h, 12.0);
    }

    #[test]
    fn swaps_width_and_height_for_left_right_pair() {
        let cfg = CrosshairConfig {
            width: 2.0,
            height: 16.0,
            ..CrosshairConfig::default()
        };
        let layout = compute_layout(&cfg, 1.0);
        let left = layout.pips[2];
        assert_eq!(left.w, 16.0);
        assert_eq!(left.h, 2.0);
    }

    #[test]
    fn hides_pips_entirely_when_dimension_truncates_to_zero() {
        let cfg = CrosshairConfig {
            width: 0.9,
            height: 16.0,
            ..CrosshairConfig::default()
        };
        let layout = compute_layout(&cfg, 1.0);
        assert!(layout.pips.is_empty());
        assert!(layout.pip_outlines.is_empty());
    }

    #[test]
    fn render_rgba_paints_crisp_1px_pip_at_1440p() {
        let cfg = CrosshairConfig {
            color: Rgb {
                r: 5,
                g: 254,
                b: 254,
            },
            width: 1.0,
            height: 6.0,
            gap: 4.0,
            pip_opacity: 1.0,
            pip_outline_border: 0.0,
            pip_outline_opacity: 0.0,
            dot_opacity: 0.0,
            dot_outline_opacity: 0.0,
            ..CrosshairConfig::default()
        };
        let size = 64_u32;
        let (w, h, rgba) = render_rgba(&cfg, size, SCALE_1440, 1.0, 1.0);
        assert_eq!((w, h), (64, 64));
        // Top pip at scale=4/3, D=8 -> cy = -10.667, dh = 8 -> edge = round(-10.667 - 4) = -15
        // So top pip covers y in (32 - 15)..(32 - 7) = 17..25, x in 32..33 (1px wide).
        let row = 20_usize;
        let idx_left = (row * 64 + 31) * 4;
        let idx_mid = (row * 64 + 32) * 4;
        let idx_right = (row * 64 + 33) * 4;
        assert_eq!(rgba[idx_left + 3], 0);
        assert_eq!(&rgba[idx_mid..idx_mid + 4], &[5, 254, 254, 255]);
        assert_eq!(rgba[idx_right + 3], 0);
    }
}
