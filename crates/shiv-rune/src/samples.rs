//! Procedural 16:9 showcase textures for offline `--scene` renders and tests.

use shiv_core::complock::{Hud, PackLoad, site_url};

use crate::thumbs_pool::ThumbPixels;

/// Seeds offline CompLock FOV, HUD++, and Before/After textures into `pixels`.
pub(crate) fn seed_complock_previews(pixels: &mut ThumbPixels, pack: &PackLoad) {
    if let Some(fov) = pack.fov()
        && let Some(src) = fov.src.as_deref()
        && let Some(url) = site_url(src)
    {
        let (width, height, rgba) = render_fov_arena(640, 360);
        pixels.insert_rgba(url, width, height, rgba);
    }

    for opt in pack.options() {
        if let Some(before) = opt.before.as_deref()
            && let Some(url) = site_url(before)
        {
            let (width, height, rgba) = render_compare_scene(640, 360, false);
            pixels.insert_rgba(url, width, height, rgba);
        }
        if let Some(after) = opt.after.as_deref()
            && let Some(url) = site_url(after)
        {
            let (width, height, rgba) = render_compare_scene(640, 360, true);
            pixels.insert_rgba(url, width, height, rgba);
        }
    }

    if let Some(hud) = pack.hud() {
        seed_hud_shots(pixels, hud);
    }
}

fn seed_hud_shots(pixels: &mut ThumbPixels, hud: &Hud) {
    for (idx, shot) in hud.shots.iter().enumerate() {
        if let Some(url) = site_url(&shot.src) {
            let (width, height, rgba) = render_hud_shot(320, 180, idx);
            pixels.insert_rgba(url, width, height, rgba);
        }
    }
    for choice in &hud.choices {
        if let Some(poster) = choice.poster.as_deref()
            && let Some(url) = site_url(poster)
        {
            let (width, height, rgba) = render_damage_poster(480, 270, &choice.id);
            pixels.insert_rgba(url, width, height, rgba);
        }
    }
}

fn render_damage_poster(width: u32, height: u32, choice_id: &str) -> (u32, u32, Vec<u8>) {
    let mut out = Vec::with_capacity((width * height * 4) as usize);
    for py in 0..height {
        for px in 0..width {
            let (xf, yf) = norm(px, py, width, height);
            let (mut red, mut green, mut blue) = if yf > 0.62 {
                (20_u8, 24_u8, 30_u8)
            } else {
                (28_u8, 34_u8, 44_u8)
            };

            // Ground perspective lines in dark arena floor.
            if yf > 0.62
                && ((py % 22) == 0
                    || ((px.cast_signed() - width.cast_signed() / 2).abs() % 48) == 0)
            {
                red = red.saturating_add(12);
                green = green.saturating_add(15);
                blue = blue.saturating_add(18);
            }

            // Target silhouette + health bar above head.
            let in_body = (xf - 0.5).abs() < 0.045 && yf > 0.34 && yf < 0.64;
            let in_hp_bar = (xf - 0.5).abs() < 0.11 && yf > 0.25 && yf < 0.285;
            if in_body {
                (red, green, blue) = (212, 162, 68);
            } else if in_hp_bar {
                (red, green, blue) = if xf < 0.52 {
                    (224, 92, 86)
                } else {
                    (46, 52, 64)
                };
            }

            // Distinct visual signature per damage indicator mode (no text overlap).
            match choice_id {
                "vanilla" => {
                    for (cx, cy, c) in [
                        (0.37, 0.36, (238_u8, 128_u8, 92_u8)),
                        (0.62, 0.32, (238, 128, 92)),
                        (0.39, 0.48, (242, 198, 92)),
                        (0.60, 0.44, (238, 128, 92)),
                    ] {
                        if (xf - cx).abs() < 0.042 && (yf - cy).abs() < 0.032 {
                            (red, green, blue) = c;
                        }
                    }
                }
                "cumulative" if (xf - 0.63).abs() < 0.068 && (yf - 0.35).abs() < 0.045 => {
                    (red, green, blue) = (74, 212, 148);
                }
                _ => {}
            }

            out.extend_from_slice(&[red, green, blue, 255]);
        }
    }
    (width, height, out)
}

/// Renders a stylish Browse mod thumbnail tile (`width x height` RGBA).
pub(crate) fn render_mod_thumb(width: u32, height: u32, idx: usize) -> Vec<u8> {
    let palettes: [([u8; 3], [u8; 3]); 4] = [
        ([34, 42, 62], [218, 92, 68]),
        ([38, 32, 24], [210, 168, 78]),
        ([22, 46, 48], [52, 206, 178]),
        ([36, 26, 48], [156, 118, 244]),
    ];
    let (base, accent) = palettes[idx % palettes.len()];
    let mut out = Vec::with_capacity((width * height * 4) as usize);
    let idx_mod = u32::try_from(idx % 64).unwrap_or(0);
    for py in 0..height {
        for px in 0..width {
            let (xf, yf) = norm(px, py, width, height);
            let diag = (xf * 0.75 + yf * 0.55).clamp(0.0, 1.0);
            let stripe = f32::from(u8::from((px + py + idx_mod * 13) % 28 < 2)) * 0.08;
            let dx = xf - 0.52;
            let dy = yf - 0.48;
            let dist = (dx * dx + dy * dy).sqrt();
            let ring = if dist < 0.22 && dist > 0.16 {
                0.35
            } else {
                0.0
            };
            let t = (diag * 0.45 + stripe + ring).clamp(0.0, 1.0);
            out.push(lerp_u8(base[0], accent[0], t));
            out.push(lerp_u8(base[1], accent[1], t));
            out.push(lerp_u8(base[2], accent[2], t));
            out.push(255);
        }
    }
    out
}

fn norm(px: u32, py: u32, width: u32, height: u32) -> (f32, f32) {
    #[allow(
        clippy::cast_precision_loss,
        reason = "synthetic preview coordinates <= 640px fit exactly in f32"
    )]
    let wf = width.max(1) as f32;
    #[allow(
        clippy::cast_precision_loss,
        reason = "synthetic preview coordinates <= 360px fit exactly in f32"
    )]
    let hf = height.max(1) as f32;
    #[allow(
        clippy::cast_precision_loss,
        reason = "synthetic preview pixel coordinates <= 640 fit exactly in f32"
    )]
    ((px as f32) / wf, (py as f32) / hf)
}

/// Renders a synthetic perspective lane scene with peripheral targets to demonstrate FOV zoom.
fn render_fov_arena(width: u32, height: u32) -> (u32, u32, Vec<u8>) {
    let mut out = Vec::with_capacity((width * height * 4) as usize);
    for py in 0..height {
        for px in 0..width {
            let (xf, yf) = norm(px, py, width, height);
            let (mut red, mut green, mut blue) = (
                lerp_u8(20, 44, (1.0 - yf).clamp(0.0, 1.0)),
                lerp_u8(26, 62, (1.0 - yf).clamp(0.0, 1.0)),
                lerp_u8(38, 92, (1.0 - yf).clamp(0.0, 1.0)),
            );

            if yf > 0.56 {
                let ground_t = ((yf - 0.56) / 0.44).clamp(0.0, 1.0);
                let vanish_dx = (xf - 0.5) / (0.18 + ground_t * 0.85);
                let lane_grid =
                    ((vanish_dx * 6.0).fract().abs() < 0.06) || ((ground_t * 8.0).fract() < 0.06);
                red = lerp_u8(24, 48, ground_t * 0.5);
                green = lerp_u8(28, 52, ground_t * 0.5);
                blue = lerp_u8(34, 62, ground_t * 0.5);
                if lane_grid {
                    red = red.saturating_add(18);
                    green = green.saturating_add(24);
                    blue = blue.saturating_add(34);
                }
            }

            if (xf - 0.88).abs() < 0.028 && yf > 0.34 && yf < 0.66 {
                (red, green, blue) = (235, 94, 64);
            } else if (xf - 0.12).abs() < 0.028 && yf > 0.36 && yf < 0.66 {
                (red, green, blue) = (64, 198, 235);
            } else if ((xf - 0.42).abs() < 0.022 || (xf - 0.58).abs() < 0.022)
                && yf > 0.40
                && yf < 0.64
            {
                (red, green, blue) = (232, 178, 76);
            }

            out.extend_from_slice(&[red, green, blue, 255]);
        }
    }
    (width, height, out)
}

/// Renders a synthetic Before (dense bloom/particles) vs After (pruned clarity) pair.
fn render_compare_scene(width: u32, height: u32, clean: bool) -> (u32, u32, Vec<u8>) {
    let mut out = Vec::with_capacity((width * height * 4) as usize);
    for py in 0..height {
        for px in 0..width {
            let (xf, yf) = norm(px, py, width, height);
            let (mut red, mut green, mut blue) = if yf > 0.55 {
                (38_u8, 42_u8, 50_u8)
            } else {
                (24_u8, 30_u8, 40_u8)
            };

            if (xf - 0.5).abs() < 0.04 && yf > 0.34 && yf < 0.68 {
                (red, green, blue) = (228, 172, 72);
            }

            let dx = xf - 0.5;
            let dy = yf - 0.52;
            let ring_d = (dx * dx + dy * dy).sqrt();
            if (ring_d - 0.19).abs() < 0.012 {
                (red, green, blue) = (76, 212, 242);
            }

            if !clean {
                let haze = (1.0 - (ring_d / 0.36).min(1.0)).powf(1.5);
                let spark = ((px * 31 + py * 17) % 197) == 0 && ring_d < 0.34;
                red = lerp_u8(red, 232, haze * 0.68);
                green = lerp_u8(green, 146, haze * 0.58);
                blue = lerp_u8(blue, 98, haze * 0.45);
                if spark {
                    (red, green, blue) = (255, 236, 170);
                }
            }

            out.extend_from_slice(&[red, green, blue, 255]);
        }
    }
    (width, height, out)
}

fn render_hud_shot(width: u32, height: u32, idx: usize) -> (u32, u32, Vec<u8>) {
    let mut rgba = render_mod_thumb(width, height, idx + 2);
    let band_y0 = if idx.is_multiple_of(2) {
        height / 8
    } else {
        height * 2 / 3
    };
    let band_y1 = (band_y0 + height / 6).min(height);
    for py in band_y0..band_y1 {
        for px in (width / 10)..(width * 9 / 10) {
            let offset = ((py * width + px) * 4) as usize;
            rgba[offset] = 18;
            rgba[offset + 1] = 24;
            rgba[offset + 2] = 32;
        }
    }
    (width, height, rgba)
}

fn lerp_u8(a: u8, b: u8, t: f32) -> u8 {
    let clamped = t.clamp(0.0, 1.0);
    let val = (f32::from(a) + (f32::from(b) - f32::from(a)) * clamped)
        .round()
        .clamp(0.0, 255.0);
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "rounded and clamped to 0.0..=255.0 RGBA channel range"
    )]
    {
        val as u8
    }
}
