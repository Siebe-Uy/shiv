//! Pure UI-agnostic CompLock FPS estimation, FOV math, and manifest resolution.

use std::collections::{BTreeMap, BTreeSet};

use shiv_core::complock::{Fov, PackLoad};

use crate::format::fmt_size;

pub const STOCK_ASPECT: f64 = 16.0 / 9.0;

/// Single VPK item resolved from selected CompLock pack options.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ManifestPak {
    pub title: String,
    pub detail: String,
}

/// Complete non-localized CompLock manifest summary.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResolvedManifest {
    pub paks: Vec<ManifestPak>,
    pub convar_count: usize,
    pub total_bytes: u64,
}

/// Ordered FOV discrete values (`["0", "1.85", ..., "2.60"]`).
#[must_use]
pub fn fov_stops(fov: &Fov) -> Vec<String> {
    let mut values = vec!["0".to_owned()];
    if fov.by <= 0.0 || fov.to < fov.from {
        return values;
    }
    let mut i = 0_u32;
    loop {
        let v = fov.from + f64::from(i) * fov.by;
        if v > fov.to + 1e-6 || i > 64 {
            break;
        }
        values.push(format!("{v:.2}"));
        i += 1;
    }
    values
}

/// Parses an FOV aspect-ratio override string, falling back to `16:9`.
#[must_use]
pub fn fov_ratio(value: &str) -> f64 {
    value
        .trim()
        .parse::<f64>()
        .ok()
        .filter(|&v| v > 0.0)
        .unwrap_or(STOCK_ASPECT)
}

/// Horizontal FOV in degrees given CompLock's 90 deg 4:3 base camera (`2 * atan(0.75 * ratio)`).
#[must_use]
pub fn fov_degrees(value: &str) -> u32 {
    let deg = (2.0 * (0.75 * fov_ratio(value)).atan().to_degrees())
        .round()
        .clamp(60.0, 180.0);
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "rounded and clamped to 60.0..=180.0"
    )]
    {
        deg as u32
    }
}

/// Scale factor applied to the widest `src_at` preview image so it frames the picked FOV.
#[must_use]
pub fn fov_zoom_scale(value: &str, src_at: f64) -> f32 {
    let scale = src_at / fov_ratio(value);
    #[allow(
        clippy::cast_possible_truncation,
        reason = "zoom scale clamped to 1.0..=2.2 only needs f32 precision for UI"
    )]
    (scale.clamp(1.0, 2.2) as f32)
}

/// Fraction of preview width/height corresponding to stock `16:9` inside the current FOV frame.
#[must_use]
pub fn fov_stock_box_ratio(value: &str) -> f32 {
    let ratio = STOCK_ASPECT / fov_ratio(value);
    #[allow(
        clippy::cast_possible_truncation,
        reason = "aspect ratio clamped to 0.45..=1.0 only needs f32 precision for UI"
    )]
    (ratio.clamp(0.45, 1.0) as f32)
}

fn parse_pct(raw: Option<&str>) -> f64 {
    let Some(s) = raw else {
        return 0.0;
    };
    let s = s.trim();
    let (sign, rest) = if let Some(r) = s.strip_prefix('+') {
        (1.0, r)
    } else if let Some(r) = s.strip_prefix('-').or_else(|| s.strip_prefix('\u{2212}')) {
        (-1.0, r)
    } else {
        (1.0, s)
    };
    let num = rest
        .strip_suffix('%')
        .unwrap_or(rest)
        .trim()
        .parse::<f64>()
        .unwrap_or(0.0);
    sign * num / 100.0
}

fn mul_factor(
    into: &mut (f64, f64),
    avg: Option<&str>,
    low: Option<&str>,
    by_avg: Option<&str>,
    by_low: Option<&str>,
) -> bool {
    let fa = (1.0 + parse_pct(avg)) / (1.0 + parse_pct(by_avg));
    let fl = (1.0 + parse_pct(low)) / (1.0 + parse_pct(by_low));
    into.0 *= fa;
    into.1 *= fl;
    (fa - 1.0).abs() > 1e-9 || (fl - 1.0).abs() > 1e-9
}

/// Estimates combined FPS gain `(avg_fraction, low_fraction)` matching deadlockconfig.com.
#[must_use]
pub fn estimate_fps_gain(
    pack: &PackLoad,
    hud_choice: usize,
    enabled: &BTreeSet<String>,
    option_choices: &BTreeMap<String, String>,
) -> (f64, f64) {
    let mut base = (1.0_f64, 1.0_f64);
    let mut more = (1.0_f64, 1.0_f64);
    let mut count = 0_u32;

    if let Some(hud) = pack.hud() {
        let _ = mul_factor(
            &mut base,
            hud.avg.as_deref(),
            hud.low.as_deref(),
            None,
            None,
        );
        if let Some(picked) = hud.choices.get(hud_choice) {
            let def = hud
                .choices
                .iter()
                .find(|c| c.default)
                .or_else(|| hud.choices.first());
            if mul_factor(
                &mut more,
                picked.est_avg.as_deref().or(picked.avg.as_deref()),
                picked.est_low.as_deref().or(picked.low.as_deref()),
                def.and_then(|d| d.est_avg.as_deref().or(d.avg.as_deref())),
                def.and_then(|d| d.est_low.as_deref().or(d.low.as_deref())),
            ) {
                count += 1;
            }
        }
    }

    if let Some(gi) = pack.gameinfo_card() {
        let _ = mul_factor(&mut base, gi.avg.as_deref(), gi.low.as_deref(), None, None);
    }

    for opt in pack.options() {
        if !enabled.contains(&opt.id) {
            continue;
        }
        let picked = option_choices
            .get(&opt.id)
            .and_then(|cid| opt.choices.iter().find(|c| &c.id == cid));
        let (avg, low) = if let Some(c) = picked
            && (c.avg.is_some() || c.low.is_some())
        {
            (
                c.est_avg.as_deref().or(c.avg.as_deref()),
                c.est_low.as_deref().or(c.low.as_deref()),
            )
        } else {
            (
                opt.est_avg.as_deref().or(opt.avg.as_deref()),
                opt.est_low.as_deref().or(opt.low.as_deref()),
            )
        };
        if mul_factor(&mut more, avg, low, None, None) {
            count += 1;
        }
    }

    let (pow_avg, pow_low) = if let Some(s) = pack.est_scale()
        && s.n > 1.0
    {
        let c = f64::from(count);
        let t = ((c - 1.0) / (s.n - 1.0)).clamp(0.0, 1.0);
        (1.0 + (s.avg - 1.0) * t, 1.0 + (s.low - 1.0) * t)
    } else {
        (1.0, 1.0)
    };

    (
        base.0 * more.0.powf(pow_avg) - 1.0,
        base.1 * more.1.powf(pow_low) - 1.0,
    )
}

/// Formats a fractional FPS delta (`0.123` -> `"+12.3%"`, negative uses Unicode minus).
#[must_use]
pub fn format_signed_pct(frac: f64) -> String {
    if frac < -1e-4 {
        format!("\u{2212}{:.1}%", frac.abs() * 100.0)
    } else {
        format!("+{:.1}%", frac.abs() * 100.0)
    }
}

/// Resolves active VPK manifest + `gameinfo.gi` `ConVar` count + total download bytes.
#[must_use]
pub fn resolve_manifest(
    pack: &PackLoad,
    hud_choice: usize,
    hud_enhanced: bool,
    fov_value: &str,
    enabled: &BTreeSet<String>,
    option_choices: &BTreeMap<String, String>,
) -> ResolvedManifest {
    let mut paks = Vec::new();
    let mut total_bytes = 0_u64;

    let mut extra_flags: Vec<&str> = Vec::new();
    for opt in pack.options() {
        if !enabled.contains(&opt.id) {
            continue;
        }
        if let Some(f) = opt.flag.as_deref() {
            extra_flags.push(f);
        }
        if let Some(f) = option_choices
            .get(&opt.id)
            .and_then(|cid| opt.choices.iter().find(|c| &c.id == cid))
            .and_then(|c| c.flag.as_deref())
        {
            extra_flags.push(f);
        }
    }

    if let Some(hud) = pack.hud()
        && let Some(pak) = hud_enhanced
            .then(|| {
                pack.enhanced_hud()
                    .and_then(|enh| enh.pak_for_flags(hud, hud_choice, &extra_flags))
            })
            .flatten()
            .or_else(|| hud.pak_for_flags(hud_choice, &extra_flags))
    {
        let bytes = pak.download_size();
        total_bytes += bytes;
        paks.push(ManifestPak {
            title: pak.title.clone(),
            detail: fmt_size(Some(bytes)),
        });
    }

    let mut convar_count = pack.entry_count();
    for opt in pack.options() {
        let picked = option_choices
            .get(&opt.id)
            .and_then(|cid| opt.choices.iter().find(|c| &c.id == cid));
        if !enabled.contains(&opt.id) {
            convar_count += opt.off_convars.len() + opt.off_comment_convars.len();
            if let Some(c) = picked {
                convar_count += c.off_convars.len();
            }
            continue;
        }
        if let Some(pak) = opt
            .pak
            .as_ref()
            .or_else(|| picked.and_then(|c| c.pak.as_ref()))
        {
            let bytes = pak.download_size();
            total_bytes += bytes;
            paks.push(ManifestPak {
                title: pak.title.clone(),
                detail: fmt_size(Some(bytes)),
            });
        }
        convar_count += opt.convars.len();
        if let Some(c) = picked {
            convar_count += c.convars.len();
        }
    }

    if let Some(fov) = pack.fov()
        && fov_value != fov.default
    {
        convar_count += 1;
    }

    ResolvedManifest {
        paks,
        convar_count,
        total_bytes,
    }
}

#[cfg(test)]
mod tests {
    use shiv_core::complock;

    use super::*;

    #[test]
    fn fov_math_and_percentage_formatting_hold() {
        assert_eq!(fov_degrees("0"), 106);
        assert_eq!(fov_degrees("2.25"), 119);
        assert!(fov_zoom_scale("0", 2.60) > 1.4);
        assert_eq!(fov_stock_box_ratio("0"), 1.0);
        assert!(fov_stock_box_ratio("2.25") < 0.85);
        assert_eq!(format_signed_pct(0.1234), "+12.3%");
        assert_eq!(format_signed_pct(-0.05), "\u{2212}5.0%");
    }

    #[test]
    fn estimate_fps_gain_and_manifest_use_baked_pack() {
        let pack = complock::baked_pack();
        let enabled: BTreeSet<String> = pack
            .options()
            .iter()
            .take(2)
            .map(|o| o.id.clone())
            .collect();
        let (avg, low) = estimate_fps_gain(&pack, 0, &enabled, &BTreeMap::new());
        assert!(avg.is_finite() && avg > 0.0);
        assert!(low.is_finite() && low > 0.0);

        let manifest = resolve_manifest(&pack, 0, false, "2.25", &enabled, &BTreeMap::new());
        assert!(manifest.convar_count > pack.entries().len());
    }

    #[test]
    fn resolve_manifest_applies_active_option_flags_to_hud_variant() {
        let pack_json = r#"{
          "game": "6865",
          "gameinfo": "GameInfo { ConVars { \"r_a\" \"1\" } }",
          "files": {
            "hud_a.vpk": {"title": "HUD A", "parts": [{"name": "pak01_dir.vpk", "size": 100, "crc": 1, "csize": 50, "url": ["/dl/a.z"]}]},
            "hud_ao.vpk": {"title": "HUD A+Opt", "parts": [{"name": "pak01_dir.vpk", "size": 250, "crc": 2, "csize": 120, "url": ["/dl/ao.z"]}]}
          },
          "base": [{
            "id": "hudpp",
            "title": "HUD++",
            "variants": {"a": "hud_a.vpk", "a+opt": "hud_ao.vpk"},
            "choice": [
              {"id": "a", "title": "A", "flag": "a", "default": true},
              {"id": "none", "title": "Off"}
            ]
          }],
          "option": [
            {"id": "opt1", "group": "g", "title": "Opt 1", "flag": "opt"}
          ]
        }"#;
        let meta_json = r#"{"schema":1,"game":"6865","fetched":"2026-12-10","source":"https://deadlockconfig.com/","source_sha256":"25c7e583c9d839aaf9535b69b1929e0e336f8417c2bbb2d05820e48064010276"}"#;
        let pack = complock::load_pack(
            |url| {
                if url == complock::MIRROR_META_URL {
                    Ok(meta_json.to_owned())
                } else if url == complock::MIRROR_PACK_URL {
                    Ok(pack_json.to_owned())
                } else {
                    Err(format!("unexpected {url}"))
                }
            },
            None,
        );
        assert_eq!(pack.origin(), complock::PackOrigin::Live);
        let without_opt =
            resolve_manifest(&pack, 0, false, "0", &BTreeSet::new(), &BTreeMap::new());
        assert_eq!(without_opt.paks[0].title, "HUD A");
        assert_eq!(without_opt.total_bytes, 50);

        let enabled = BTreeSet::from(["opt1".to_owned()]);
        let with_opt = resolve_manifest(&pack, 0, false, "0", &enabled, &BTreeMap::new());
        assert_eq!(with_opt.paks[0].title, "HUD A+Opt");
        assert_eq!(with_opt.total_bytes, 120);
    }
}
