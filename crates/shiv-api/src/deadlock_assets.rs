//! Deadlock hero metadata client (`api.deadlock-api.com`) for Discord Rich Presence and Browse hero icons.

use std::fmt;
#[cfg(not(target_arch = "wasm32"))]
use std::io::Read as _;

use serde::Deserialize;
use serde::de::{SeqAccess, Visitor};

#[cfg(not(target_arch = "wasm32"))]
use crate::error::ApiError;
#[cfg(not(target_arch = "wasm32"))]
use crate::http::{encode_segment, get_with_redirects, shared_api_agent};
#[cfg(not(target_arch = "wasm32"))]
use crate::native::origin_of;

/// Production origin for the community Deadlock assets API.
pub const DEADLOCK_API_ORIGIN: &str = "https://api.deadlock-api.com";
const MAX_HERO_JSON_BYTES: u64 = 128 * 1024;
const MAX_HEROES_LIST_BYTES: u64 = 4 * 1024 * 1024;
const USER_AGENT: &str = concat!("shiv/", env!("CARGO_PKG_VERSION"));

/// Compact hero head icon entry used by Browse filters and mod cards.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeroIconEntry {
    pub name: String,
    pub class_name: String,
    pub icon_url: String,
}

/// Hero display metadata and portrait URLs fetched from the Deadlock API.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeroAsset {
    pub name: String,
    pub hideout_text: String,
    pub icon_hero_card: Option<String>,
    pub hero_card_gloat: Option<String>,
    pub hero_card_critical: Option<String>,
    pub icon_image_small: Option<String>,
}

impl HeroAsset {
    /// Offline fallback using the static display-name table when the API is unreachable.
    #[must_use]
    pub fn fallback(hero_key: &str) -> Self {
        let name = hero_display_fallback(hero_key)
            .map_or_else(|| title_case_hero_key(hero_key), str::to_owned);
        Self {
            name,
            hideout_text: String::new(),
            icon_hero_card: None,
            hero_card_gloat: None,
            hero_card_critical: None,
            icon_image_small: None,
        }
    }
}

#[derive(Deserialize)]
struct ApiHero {
    name: Option<String>,
    hideout_rich_presence: Option<String>,
    images: Option<ApiImages>,
}

#[derive(Deserialize)]
struct ApiImages {
    icon_hero_card: Option<String>,
    hero_card_gloat: Option<String>,
    hero_card_critical: Option<String>,
    icon_image_small: Option<String>,
    icon_image_small_webp: Option<String>,
    minimap_image: Option<String>,
    minimap_image_webp: Option<String>,
}

#[derive(Deserialize)]
struct ApiHeroListRow {
    name: Option<String>,
    class_name: Option<String>,
    images: Option<ApiImages>,
}

struct HeroIconsList(Vec<HeroIconEntry>);

impl<'de> Deserialize<'de> for HeroIconsList {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        struct ListVisitor;

        impl<'de> Visitor<'de> for ListVisitor {
            type Value = HeroIconsList;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a JSON array of Deadlock heroes")
            }

            fn visit_seq<A>(self, mut seq: A) -> Result<Self::Value, A::Error>
            where
                A: SeqAccess<'de>,
            {
                let mut out = Vec::with_capacity(64);
                while let Some(row) = seq.next_element::<ApiHeroListRow>()? {
                    let Some(name) = row
                        .name
                        .map(|s| s.trim().to_owned())
                        .filter(|s| !s.is_empty())
                    else {
                        continue;
                    };
                    let Some(images) = row.images else {
                        continue;
                    };
                    // Prefer the crisp 128x128 transparent hero head WebP (`icon_image_small_webp`),
                    // falling back to minimap head and PNG variants.
                    let icon_url = sanitize_https_url(images.icon_image_small_webp)
                        .or_else(|| sanitize_https_url(images.minimap_image_webp))
                        .or_else(|| sanitize_https_url(images.icon_image_small))
                        .or_else(|| sanitize_https_url(images.minimap_image));
                    if let Some(icon_url) = icon_url {
                        out.push(HeroIconEntry {
                            name,
                            class_name: row.class_name.map_or_default(|s| s.trim().to_owned()),
                            icon_url,
                        });
                    }
                }
                Ok(HeroIconsList(out))
            }
        }

        deserializer.deserialize_seq(ListVisitor)
    }
}

/// Static display-name fallback for active heroes, keyed by normalized `hero_*` key
/// (including VMDL folder keys that differ from API `class_name`).
#[must_use]
pub fn hero_display_fallback(hero_key: &str) -> Option<&'static str> {
    let name = match hero_key {
        "hero_abrams" | "hero_atlas" => "Abrams",
        "hero_fencer" => "Apollo",
        "hero_baba" => "Baba",
        "hero_bebop" => "Bebop",
        "hero_punkgoat" => "Billy",
        "hero_nano" => "Calico",
        "hero_unicorn" => "Celeste",
        "hero_deadpack" => "Deadman Danny",
        "hero_drifter" => "Drifter",
        "hero_dynamo" => "Dynamo",
        "hero_necro" => "Graves",
        "hero_archer" | "hero_orion" => "Grey Talon",
        "hero_haze" => "Haze",
        "hero_astro" => "Holliday",
        "hero_inferno" => "Infernus",
        "hero_ivy" | "hero_tengu" => "Ivy",
        "hero_kelvin" => "Kelvin",
        "hero_geist" | "hero_ghost" => "Lady Geist",
        "hero_lash" => "Lash",
        "hero_mcginnis" | "hero_forge" => "McGinnis",
        "hero_vampirebat" => "Mina",
        "hero_mirage" => "Mirage",
        "hero_digger" | "hero_krill" => "Mo & Krill",
        "hero_nurse" => "Nurse Harrow",
        "hero_bookworm" => "Paige",
        "hero_chrono" => "Paradox",
        "hero_pocket" | "hero_synth" => "Pocket",
        "hero_ratking" => "Rat King",
        "hero_familiar" => "Rem",
        "hero_gigawatt_prisoner" | "hero_gigawatt" => "Seven",
        "hero_shiv" => "Shiv",
        "hero_werewolf" => "Silver",
        "hero_magician" => "Sinclair",
        "hero_chessmaster" => "Solomon",
        "hero_doorman" => "The Doorman",
        "hero_priest" => "Venator",
        "hero_frank" => "Victor",
        "hero_hornet" => "Vindicta",
        "hero_artist" => "Violet",
        "hero_viscous" => "Viscous",
        "hero_viper" => "Vyper",
        "hero_warden" => "Warden",
        "hero_wraith" => "Wraith",
        "hero_yamato" => "Yamato",
        _ => return None,
    };
    Some(name)
}

fn title_case_hero_key(hero_key: &str) -> String {
    let raw = hero_key.strip_prefix("hero_").unwrap_or(hero_key);
    let mut out = String::with_capacity(raw.len());
    for (i, part) in raw.split('_').filter(|p| !p.is_empty()).enumerate() {
        if i > 0 {
            out.push(' ');
        }
        let mut chars = part.chars();
        if let Some(first) = chars.next() {
            out.extend(first.to_uppercase());
            out.push_str(chars.as_str());
        }
    }
    if out.is_empty() {
        hero_key.to_owned()
    } else {
        out
    }
}

fn sanitize_https_url(raw: Option<String>) -> Option<String> {
    let trimmed = raw?.trim().to_owned();
    if trimmed.is_empty()
        || trimmed.len() > 2048
        || trimmed.bytes().any(|b| b.is_ascii_control() || b == b' ')
    {
        return None;
    }
    let prefix = trimmed.get(..8)?;
    if !prefix.eq_ignore_ascii_case("https://") {
        return None;
    }
    let after_scheme = &trimmed[8..];
    let authority = after_scheme.split('/').next().unwrap_or("");
    if authority.is_empty() || authority.contains('@') {
        return None;
    }
    Some(trimmed)
}

/// Fetch hero head icon URLs for all Deadlock heroes in one streaming request.
///
/// # Errors
///
/// Returns [`ApiError`] on network, redirect, size-limit, or JSON parse failure.
#[cfg(not(target_arch = "wasm32"))]
pub fn fetch_hero_icons() -> Result<Vec<HeroIconEntry>, ApiError> {
    fetch_hero_icons_from(DEADLOCK_API_ORIGIN)
}

/// Fetch hero head icon URLs from `base_origin` with single-origin redirect enforcement
/// and a hard 4 MiB response cap.
///
/// # Errors
///
/// Returns [`ApiError`] when `base_origin` is invalid or the response cannot be read/parsed.
#[cfg(not(target_arch = "wasm32"))]
pub fn fetch_hero_icons_from(base_origin: &str) -> Result<Vec<HeroIconEntry>, ApiError> {
    let Some(origin) = origin_of(base_origin) else {
        return Err(ApiError::RedirectRefused(format!(
            "invalid hero API origin: {base_origin}"
        )));
    };
    let allowed = [origin];
    let url = format!("{}/v1/assets/heroes", base_origin.trim_end_matches('/'));
    let agent = shared_api_agent();
    let resp = get_with_redirects(
        &agent,
        &url,
        &[("User-Agent", USER_AGENT), ("Accept", "application/json")],
        Some(&allowed),
    )?;

    let mut bytes = Vec::new();
    resp.into_body()
        .into_reader()
        .take(MAX_HEROES_LIST_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| ApiError::Network(e.to_string()))?;

    if bytes.len() as u64 > MAX_HEROES_LIST_BYTES {
        return Err(ApiError::Network(format!(
            "hero icon list exceeded {MAX_HEROES_LIST_BYTES} bytes"
        )));
    }

    let parsed: HeroIconsList =
        serde_json::from_slice(&bytes).map_err(|e| ApiError::Parse(e.to_string()))?;
    Ok(parsed.0)
}

/// Fetch hero metadata from `api.deadlock-api.com`, trying the normalized `hero_*`
/// key, the stripped key, and the static display name fallback in order.
///
/// # Errors
///
/// Returns the last [`ApiError`] if none of the candidate names resolve.
#[cfg(not(target_arch = "wasm32"))]
pub fn fetch_hero_asset(hero_key: &str) -> Result<HeroAsset, ApiError> {
    fetch_hero_asset_from(DEADLOCK_API_ORIGIN, hero_key)
}

/// Fetch hero metadata from `base_origin` (enforcing single-origin redirect bounds
/// and a hard 128 KiB response cap).
///
/// # Errors
///
/// Returns [`ApiError`] when `base_origin` is invalid or all lookup candidates fail.
#[cfg(not(target_arch = "wasm32"))]
pub fn fetch_hero_asset_from(base_origin: &str, hero_key: &str) -> Result<HeroAsset, ApiError> {
    let Some(origin) = origin_of(base_origin) else {
        return Err(ApiError::RedirectRefused(format!(
            "invalid hero API origin: {base_origin}"
        )));
    };
    let allowed = [origin];
    let base = base_origin.trim_end_matches('/');
    let stripped = hero_key.strip_prefix("hero_").unwrap_or(hero_key);
    let fallback = hero_display_fallback(hero_key);

    let mut candidates = Vec::with_capacity(3);
    candidates.push(hero_key);
    if stripped != hero_key {
        candidates.push(stripped);
    }
    if let Some(name) = fallback
        && !candidates.contains(&name)
    {
        candidates.push(name);
    }

    let mut last_err = ApiError::Network(format!("unknown hero: {hero_key}"));
    for candidate in candidates {
        match fetch_candidate(base, &allowed, hero_key, candidate) {
            Ok(asset) => return Ok(asset),
            Err(err) => last_err = err,
        }
    }
    Err(last_err)
}

#[cfg(not(target_arch = "wasm32"))]
fn fetch_candidate(
    base: &str,
    allowed_origins: &[String],
    hero_key: &str,
    name: &str,
) -> Result<HeroAsset, ApiError> {
    let encoded = encode_segment(name);
    let url = format!("{base}/v1/assets/heroes/by-name/{encoded}");
    let agent = shared_api_agent();
    let resp = get_with_redirects(
        &agent,
        &url,
        &[("User-Agent", USER_AGENT), ("Accept", "application/json")],
        Some(allowed_origins),
    )?;

    let mut bytes = Vec::new();
    resp.into_body()
        .into_reader()
        .take(MAX_HERO_JSON_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| ApiError::Network(e.to_string()))?;

    if bytes.len() as u64 > MAX_HERO_JSON_BYTES {
        return Err(ApiError::Network(format!(
            "hero metadata response exceeded {MAX_HERO_JSON_BYTES} bytes"
        )));
    }

    let parsed: ApiHero =
        serde_json::from_slice(&bytes).map_err(|e| ApiError::Parse(e.to_string()))?;
    let images = parsed.images;
    let display_name = parsed
        .name
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| HeroAsset::fallback(hero_key).name);

    Ok(HeroAsset {
        name: display_name,
        hideout_text: parsed
            .hideout_rich_presence
            .map_or_default(|s| s.trim().to_owned()),
        icon_hero_card: images
            .as_ref()
            .and_then(|img| sanitize_https_url(img.icon_hero_card.clone())),
        hero_card_gloat: images
            .as_ref()
            .and_then(|img| sanitize_https_url(img.hero_card_gloat.clone())),
        hero_card_critical: images
            .as_ref()
            .and_then(|img| sanitize_https_url(img.hero_card_critical.clone())),
        icon_image_small: images
            .as_ref()
            .and_then(|img| sanitize_https_url(img.icon_image_small.clone())),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fallback_resolves_known_aliases_and_unknown_keys() {
        assert_eq!(HeroAsset::fallback("hero_hornet").name, "Vindicta");
        assert_eq!(HeroAsset::fallback("hero_digger").name, "Mo & Krill");
        assert_eq!(HeroAsset::fallback("hero_shiv").name, "Shiv");
        assert_eq!(HeroAsset::fallback("hero_new_mystery").name, "New Mystery");
    }

    #[test]
    fn sanitize_https_url_rejects_non_https_userinfo_and_control_chars() {
        assert_eq!(
            sanitize_https_url(Some("https://assets.deadlock-api.com/hero.png".into())),
            Some("https://assets.deadlock-api.com/hero.png".into())
        );
        assert_eq!(
            sanitize_https_url(Some("http://assets.deadlock-api.com/hero.png".into())),
            None
        );
        assert_eq!(
            sanitize_https_url(Some("https://user@assets.deadlock-api.com/hero.png".into())),
            None
        );
        assert_eq!(
            sanitize_https_url(Some("https://assets.deadlock-api.com/hero\n.png".into())),
            None
        );
        assert_eq!(sanitize_https_url(Some("   ".into())), None);
    }

    #[test]
    fn fetch_from_local_stub_parses_and_enforces_size_cap() {
        let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let addr = server.server_addr().to_ip().unwrap();
        let origin = format!("http://{addr}");

        let handle = std::thread::spawn(move || {
            for _ in 0..3 {
                let req = server.recv().unwrap();
                let url = req.url().to_owned();
                if url == "/v1/assets/heroes/by-name/Mo%20%26%20Krill" {
                    let body = r#"{
                        "name": "Mo & Krill",
                        "hideout_rich_presence": "Tunneling in the Hideout",
                        "images": {
                            "icon_hero_card": "https://assets.deadlock-api.com/card.png",
                            "hero_card_gloat": "http://insecure.example/gloat.png",
                            "hero_card_critical": "https://assets.deadlock-api.com/crit.png",
                            "icon_image_small": "https://assets.deadlock-api.com/icon.png"
                        }
                    }"#;
                    let _ = req.respond(tiny_http::Response::from_string(body));
                } else {
                    let _ = req.respond(tiny_http::Response::empty(404));
                }
            }
            // Oversized response test (covers both `hero_oversize` and stripped `oversize` candidates)
            let huge = "x".repeat((MAX_HERO_JSON_BYTES + 16) as usize);
            for _ in 0..2 {
                let req = server.recv().unwrap();
                let _ = req.respond(tiny_http::Response::from_string(huge.clone()));
            }
        });

        let asset = fetch_hero_asset_from(&origin, "hero_digger").unwrap();
        assert_eq!(asset.name, "Mo & Krill");
        assert_eq!(asset.hideout_text, "Tunneling in the Hideout");
        assert_eq!(
            asset.icon_hero_card.as_deref(),
            Some("https://assets.deadlock-api.com/card.png")
        );
        // Non-HTTPS URL was stripped.
        assert_eq!(asset.hero_card_gloat, None);
        assert_eq!(
            asset.hero_card_critical.as_deref(),
            Some("https://assets.deadlock-api.com/crit.png")
        );

        let err = fetch_hero_asset_from(&origin, "hero_oversize").unwrap_err();
        assert!(err.to_string().contains("exceeded"), "{err}");

        handle.join().unwrap();
    }

    #[test]
    fn fetch_hero_icons_streams_list_prefers_small_webp_and_skips_insecure() {
        let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let addr = server.server_addr().to_ip().unwrap();
        let origin = format!("http://{addr}");

        let handle = std::thread::spawn(move || {
            let req = server.recv().unwrap();
            assert_eq!(req.url(), "/v1/assets/heroes");
            let body = r#"[
                {
                    "name": "Infernus",
                    "class_name": "hero_inferno",
                    "popular_items": {"huge": [1, 2, 3]},
                    "images": {
                        "icon_image_small_webp": "https://assets-bucket.deadlock-api.com/inferno_sm.webp",
                        "minimap_image_webp": "https://assets-bucket.deadlock-api.com/inferno_mm.webp"
                    }
                },
                {
                    "name": "Shiv",
                    "class_name": "hero_shiv",
                    "images": {
                        "icon_image_small_webp": "http://insecure.example/shiv.webp",
                        "minimap_image_webp": "https://assets-bucket.deadlock-api.com/shiv_mm.webp"
                    }
                },
                {
                    "name": "Broken",
                    "class_name": "hero_broken",
                    "images": {}
                }
            ]"#;
            let _ = req.respond(tiny_http::Response::from_string(body));
        });

        let icons = fetch_hero_icons_from(&origin).unwrap();
        assert_eq!(icons.len(), 2);
        assert_eq!(icons[0].name, "Infernus");
        assert_eq!(
            icons[0].icon_url,
            "https://assets-bucket.deadlock-api.com/inferno_sm.webp"
        );
        assert_eq!(icons[1].name, "Shiv");
        assert_eq!(
            icons[1].icon_url,
            "https://assets-bucket.deadlock-api.com/shiv_mm.webp"
        );
        handle.join().unwrap();
    }
}
