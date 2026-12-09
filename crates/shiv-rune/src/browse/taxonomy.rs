//! Canonical Deadlock hero roster, curated mod category taxonomy, and precomputed card metadata helpers.

use shiv_api::ModDto;

use crate::i18n;

/// Sentinel stored in `selected_heroes` for mods with no specific hero (`General/Other`).
pub(crate) const HERO_NONE: &str = "None";

/// DMM's Paint the Town cutoff (`2026-10-16T21:00:07Z`): mods last updated before this
/// timestamp are flagged as outdated unless they come from a native registry source.
const OUTDATED_CUTOFF_ISO: &str = "2026-10-16T21:00:07Z";

/// Canonical Deadlock hero roster (matching `@deadlock-mods/shared`'s `DeadlockHeroes`).
pub(crate) const DEADLOCK_HEROES: &[&str] = &[
    "Abrams",
    "Apollo",
    "Baba",
    "Bebop",
    "Billy",
    "Calico",
    "Celeste",
    "Deadman Danny",
    "Doorman",
    "Drifter",
    "Dynamo",
    "Graves",
    "Grey Talon",
    "Haze",
    "Holliday",
    "Infernus",
    "Ivy",
    "Kelvin",
    "Lady Geist",
    "Lash",
    "McGinnis",
    "Mina",
    "Mirage",
    "Mo & Krill",
    "Nurse Harrow",
    "Paige",
    "Paradox",
    "Pocket",
    "Rat King",
    "Rem",
    "Seven",
    "Shiv",
    "Silver",
    "Sinclair",
    "Solomon",
    "Venator",
    "Victor",
    "Vindicta",
    "Violet",
    "Viscous",
    "Vyper",
    "Warden",
    "Wraith",
    "Wrecker",
    "Yamato",
];

fn matches_normalized_hero(input: &str, canonical: &str) -> bool {
    let a = input
        .bytes()
        .filter(u8::is_ascii_alphanumeric)
        .map(|b| b.to_ascii_lowercase());
    let mut b = canonical
        .bytes()
        .filter(u8::is_ascii_alphanumeric)
        .map(|b| b.to_ascii_lowercase());
    a.eq(b.by_ref()) && b.next().is_none()
}

/// Normalize a raw hero string (or hero alias) into its canonical [`DEADLOCK_HEROES`] name.
pub(crate) fn normalize_hero(raw: &str) -> Option<&'static str> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    for &hero in DEADLOCK_HEROES {
        if trimmed.eq_ignore_ascii_case(hero) || matches_normalized_hero(trimmed, hero) {
            return Some(hero);
        }
    }
    let compact: String = trimmed
        .bytes()
        .filter(u8::is_ascii_alphanumeric)
        .map(|b| char::from(b.to_ascii_lowercase()))
        .collect();
    match compact.as_str() {
        "viktor" => Some("Victor"),
        "moandkrill" => Some("Mo & Krill"),
        "7" | "gigawatt" | "gigawattprisoner" => Some("Seven"),
        "deadpack" => Some("Deadman Danny"),
        "chessmaster" => Some("Solomon"),
        _ => None,
    }
}

/// Resolve a mod's canonical hero, recovering hero names accidentally placed in `ModDto::category`.
pub(crate) fn effective_hero(m: &ModDto) -> Option<&'static str> {
    m.hero
        .as_deref()
        .and_then(normalize_hero)
        .or_else(|| m.category.as_deref().and_then(normalize_hero))
}

/// Curated Deadlock mod categories matching Deadlock Mod Manager's `MOD_CATEGORY_ORDER`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum CanonicalCategory {
    Skins,
    Gameplay,
    Hud,
    Models,
    Music,
    Maps,
    AbilitySounds,
    WeaponSounds,
    VoiceLines,
    KillSounds,
    KillstreakMusic,
    #[default]
    Other,
}

impl CanonicalCategory {
    pub(crate) const ALL: [Self; 12] = [
        Self::Skins,
        Self::Gameplay,
        Self::Hud,
        Self::Models,
        Self::Music,
        Self::Maps,
        Self::AbilitySounds,
        Self::WeaponSounds,
        Self::VoiceLines,
        Self::KillSounds,
        Self::KillstreakMusic,
        Self::Other,
    ];

    pub(crate) const fn key(self) -> &'static str {
        match self {
            Self::Skins => "skins",
            Self::Gameplay => "gameplay",
            Self::Hud => "hud",
            Self::Models => "models",
            Self::Music => "music",
            Self::Maps => "maps",
            Self::AbilitySounds => "ability-sounds",
            Self::WeaponSounds => "weapon-sounds",
            Self::VoiceLines => "voice-lines",
            Self::KillSounds => "kill-sounds",
            Self::KillstreakMusic => "killstreak-music",
            Self::Other => "other",
        }
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Skins => i18n::browse_cat_skins(),
            Self::Gameplay => i18n::browse_cat_gameplay(),
            Self::Hud => i18n::browse_cat_hud(),
            Self::Models => i18n::browse_cat_models(),
            Self::Music => i18n::browse_cat_music(),
            Self::Maps => i18n::browse_cat_maps(),
            Self::AbilitySounds => i18n::browse_cat_ability_sounds(),
            Self::WeaponSounds => i18n::browse_cat_weapon_sounds(),
            Self::VoiceLines => i18n::browse_cat_voice_lines(),
            Self::KillSounds => i18n::browse_cat_kill_sounds(),
            Self::KillstreakMusic => i18n::browse_cat_killstreak_music(),
            Self::Other => i18n::browse_cat_other(),
        }
    }
}

/// Map any raw catalog category string onto a curated [`CanonicalCategory`].
/// Hero names and stray tags fold into [`CanonicalCategory::Other`] instead of polluting the filter.
pub(crate) fn canonical_category(raw: &str) -> CanonicalCategory {
    match raw.trim().to_ascii_lowercase().as_str() {
        "skins" | "skin" => CanonicalCategory::Skins,
        "gameplay modifications"
        | "gameplay"
        | "gameplay events"
        | "movement"
        | "quality of life/fixes" => CanonicalCategory::Gameplay,
        "hud" | "huds" | "guis" | "gui" | "ui" => CanonicalCategory::Hud,
        "model replacement" | "models" | "model" | "animations" | "npcs" | "soul container" => {
            CanonicalCategory::Models
        }
        "music" | "in-game music" => CanonicalCategory::Music,
        "maps" | "map" => CanonicalCategory::Maps,
        "abilities" | "ability sounds" => CanonicalCategory::AbilitySounds,
        "weapons" | "weapon sounds" | "rifles" => CanonicalCategory::WeaponSounds,
        "vos" | "voice lines" | "vo" => CanonicalCategory::VoiceLines,
        "killsounds" | "kill sounds" => CanonicalCategory::KillSounds,
        "killstreak music" => CanonicalCategory::KillstreakMusic,
        _ => CanonicalCategory::Other,
    }
}

pub(crate) fn is_audio_category_name(name: &str) -> bool {
    matches!(
        name.trim().to_ascii_lowercase().as_str(),
        "audio"
            | "sound"
            | "sounds"
            | "sound packs"
            | "in-game music"
            | "vos"
            | "voice lines"
            | "item sounds"
            | "killsounds"
            | "kill sounds"
            | "killstreak music"
            | "music"
            | "ability sounds"
            | "weapon sounds"
    )
}

pub(crate) fn is_audio_mod(m: &ModDto) -> bool {
    m.is_audio || m.category.as_deref().is_some_and(is_audio_category_name)
}

pub(crate) fn is_map_mod(m: &ModDto) -> bool {
    m.category
        .as_deref()
        .is_some_and(|c| canonical_category(c) == CanonicalCategory::Maps)
}

pub(crate) fn mod_canonical_category(m: &ModDto) -> CanonicalCategory {
    m.category
        .as_deref()
        .map_or(CanonicalCategory::Other, canonical_category)
}

pub(crate) fn is_outdated_mod(m: &ModDto, is_native_source: bool) -> bool {
    if is_native_source {
        return false;
    }
    m.last_updated()
        .is_some_and(|ts| ts.trim() < OUTDATED_CUTOFF_ISO)
}

/// Formats an ISO-8601 date prefix (`YYYY-MM-DD...`) as `"Oct 17, 2026"`.
pub(crate) fn format_short_date(iso: &str) -> Option<String> {
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let date_part = iso.trim().get(..10)?;
    let mut parts = date_part.split('-');
    let year: u32 = parts.next()?.parse().ok()?;
    let month: usize = parts.next()?.parse().ok()?;
    let day: u32 = parts.next()?.parse().ok()?;
    if parts.next().is_some() || !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    let mon = MONTHS.get(month - 1)?;
    Some(format!("{mon} {day}, {year}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_hero_handles_exact_aliases_and_rejects_non_heroes() {
        assert_eq!(normalize_hero("Abrams"), Some("Abrams"));
        assert_eq!(normalize_hero("haze"), Some("Haze"));
        assert_eq!(normalize_hero("LadyGeist"), Some("Lady Geist"));
        assert_eq!(normalize_hero("GreyTalon"), Some("Grey Talon"));
        assert_eq!(normalize_hero("MoKrill"), Some("Mo & Krill"));
        assert_eq!(normalize_hero("Viktor"), Some("Victor"));
        assert_eq!(normalize_hero("RatKing"), Some("Rat King"));
        assert_eq!(normalize_hero("Skins"), None);
        assert_eq!(normalize_hero("Counter-Terrorist"), None);
    }

    #[test]
    fn canonical_category_absorbs_hero_names_and_stray_tags_into_other() {
        for hero_name in ["Haze", "Pocket", "Bebop", "Dynamo", "Ivy", "Paradox"] {
            assert_eq!(canonical_category(hero_name), CanonicalCategory::Other);
        }
        for stray in ["Counter-Terrorist", "Prefabs", "Request", "audio", "Mod"] {
            assert_eq!(canonical_category(stray), CanonicalCategory::Other);
        }
        assert_eq!(
            canonical_category("Model Replacement"),
            CanonicalCategory::Models
        );
        assert_eq!(canonical_category("VOs"), CanonicalCategory::VoiceLines);
        assert_eq!(
            canonical_category("In-Game Music"),
            CanonicalCategory::Music
        );
        assert_eq!(
            canonical_category("Quality of Life/Fixes"),
            CanonicalCategory::Gameplay
        );
    }

    #[test]
    fn effective_hero_recovers_misfiled_category_hero() {
        let misfiled = ModDto {
            category: Some("Pocket".into()),
            hero: None,
            ..ModDto::default()
        };
        assert_eq!(effective_hero(&misfiled), Some("Pocket"));
        assert_eq!(mod_canonical_category(&misfiled), CanonicalCategory::Other);
    }

    #[test]
    fn format_short_date_parses_iso_dates() {
        assert_eq!(
            format_short_date("2026-10-17T12:34:56Z").as_deref(),
            Some("Oct 17, 2026")
        );
        assert_eq!(
            format_short_date("2026-01-05").as_deref(),
            Some("Jan 5, 2026")
        );
        assert_eq!(format_short_date("invalid"), None);
    }
}
