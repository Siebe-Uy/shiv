//! CompLock mod/pak inspection, slot bounds, builder-pak detection, and update drift matching.

use kv_parser::{SourceDocument, SourceKind};

use crate::perf::parse_options;

use super::types::{EnhancedHud, Hud, PackOption, Pak};
use super::{
    HUD_ID, LEGACY_HITSOUND_ID, LEGACY_HPBAR_ID, MOD_PREFIX, fetched, hud, is_legacy_generated_id,
    options,
};

/// The revision a pak's install records as its sidecar `version`: the CRCs
/// the site declares for its parts, `crc32:<hex>` joined by `+` — the site
/// changes them exactly when it changes the bytes.
#[must_use]
pub fn revision(pak: &Pak) -> String {
    pak.parts
        .iter()
        .map(|p| format!("crc32:{:08x}", p.crc))
        .collect::<Vec<_>>()
        .join("+")
}

/// What the site publishes for a Shiv-installed CompLock pak
/// (`complock-<option id>` or `complock-hud`): the revisions of every pak
/// the option or the HUD base can install (each choice is a variant), or
/// [`crate::drift::Published::Gone`] when the site no longer lists it. Any
/// other id is not CompLock's: [`crate::drift::Published::Unknown`].
#[must_use]
pub fn published(mod_id: &str) -> crate::drift::Published {
    published_in(hud(), None, options(), mod_id)
}

/// The pak a reset of `mod_id` reinstalls: the published pak whose
/// [`revision`] is `version` (the choice the user picked), else the default
/// (HUD++'s base pak, an option's own pak, else its first choice). `None`
/// when the pack no longer publishes the mod.
#[must_use]
pub fn release_for(mod_id: &str, version: Option<&str>) -> Option<&'static Pak> {
    release_for_in(hud(), None, options(), mod_id, version)
}

/// When the site stamped `mod_id` (`complock-*`) as updated, falling back
/// to the embedded pack's fetch date.
#[must_use]
pub fn updated_date(mod_id: &str) -> Option<&'static str> {
    updated_date_in(hud(), options(), fetched(), mod_id)
}

pub(super) fn published_in(
    hud: Option<&Hud>,
    enhanced: Option<&EnhancedHud>,
    options: &[PackOption],
    mod_id: &str,
) -> crate::drift::Published {
    use crate::drift::Published;
    if is_legacy_generated_id(mod_id) || !mod_id.starts_with(MOD_PREFIX) {
        return Published::Unknown;
    }
    let paks = releases_in(hud, enhanced, options, mod_id);
    if paks.is_empty() {
        return Published::Gone;
    }
    Published::Current(paks.into_iter().map(revision).collect())
}

pub(super) fn release_for_in<'a>(
    hud: Option<&'a Hud>,
    enhanced: Option<&'a EnhancedHud>,
    options: &'a [PackOption],
    mod_id: &str,
    version: Option<&str>,
) -> Option<&'a Pak> {
    let paks = releases_in(hud, enhanced, options, mod_id);
    paks.iter()
        .find(|p| version.is_some_and(|v| revision(p) == v))
        .or_else(|| paks.first())
        .copied()
}

pub(super) fn updated_date_in<'a>(
    hud: Option<&'a Hud>,
    options: &'a [PackOption],
    fetched: &'a str,
    mod_id: &str,
) -> Option<&'a str> {
    let id = mod_id.strip_prefix(MOD_PREFIX)?;
    let card_date = if id == HUD_ID {
        hud.and_then(|h| h.updated.as_deref())
    } else {
        options
            .iter()
            .find(|o| o.id == id)
            .and_then(|o| o.updated.as_deref())
    };
    card_date.filter(|d| !d.is_empty()).or_else(|| {
        (!fetched.is_empty() && !matches!(fetched, "live" | "cached")).then_some(fetched)
    })
}

/// The last pak slot the site's pack names: its paks carry their load
/// order in their part names (HUD++ `pak01_dir.vpk`, Particle Pruning
/// `pak02_dir.vpk`, ...), so slots `1..=last_slot()` belong to the pack and
/// Shiv installs each part on the slot it names.
#[must_use]
pub fn last_slot() -> u32 {
    last_slot_in(hud(), options())
}

pub(super) fn last_slot_in(hud: Option<&Hud>, options: &[PackOption]) -> u32 {
    let hud_paks = hud.into_iter().flat_map(|h| {
        h.default_pak
            .iter()
            .chain(h.variants.values())
            .chain(h.choices.iter().filter_map(|c| c.pak.as_ref()))
    });
    let option_paks = options.iter().flat_map(|o| {
        o.pak
            .iter()
            .chain(o.choices.iter().filter_map(|c| c.pak.as_ref()))
    });
    hud_paks
        .chain(option_paks)
        .flat_map(|p| &p.parts)
        .filter_map(|part| slot_of(&part.name))
        .max()
        .unwrap_or(0)
}

/// The slot a part's file name names: `pakNN_dir.vpk` → NN.
#[must_use]
pub fn slot_of(name: &str) -> Option<u32> {
    let digits = name.strip_prefix("pak")?.strip_suffix("_dir.vpk")?;
    (digits.len() == 2).then(|| digits.parse().ok()).flatten()
}

fn releases_in<'a>(
    hud: Option<&'a Hud>,
    enhanced: Option<&'a EnhancedHud>,
    options: &'a [PackOption],
    mod_id: &str,
) -> Vec<&'a Pak> {
    let Some(id) = mod_id.strip_prefix(MOD_PREFIX) else {
        return Vec::new();
    };
    if id == HUD_ID {
        let mut out: Vec<&'a Pak> = hud.map_or_else(Vec::new, |h| {
            h.default_pak
                .iter()
                .chain(h.variants.values())
                .chain(h.choices.iter().filter_map(|c| c.pak.as_ref()))
                .collect()
        });
        if let Some(enh) = enhanced {
            out.extend(enh.all_paks());
        }
        out
    } else {
        options
            .iter()
            .find(|o| o.id == id)
            .map_or_else(Vec::new, |o| {
                o.pak
                    .iter()
                    .chain(o.choices.iter().filter_map(|c| c.pak.as_ref()))
                    .collect()
            })
    }
}

/// A pak the site built, recognised from the `addoninfo.txt` inside its VPK:
/// the title before the authors (`"HUD++ - HoppCX, jcStani"` → `HUD++`),
/// when the authors are CompLock's.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Identity {
    pub title: String,
    pub authors: String,
    pub build_date: Option<String>,
}

const AUTHORS: [&str; 2] = ["HoppCX", "jcStani"];

/// The CompLock identity of a dir VPK, from the `addoninfo.txt` the site's
/// pack builder writes into every pak; `None` for anything else, or a VPK
/// that cannot be read.
#[must_use]
pub fn identify(vpk: &std::path::Path) -> Option<Identity> {
    let text = addoninfo_text(vpk)?;
    parse_identity(&text)
}

pub(super) fn parse_identity(text: &str) -> Option<Identity> {
    let doc = SourceDocument::parse(text, parse_options()).ok()?;
    let value = |key: &str| {
        doc.sites.iter().find_map(|site| {
            let SourceKind::Scalar { value, .. } = &site.kind else {
                return None;
            };
            site.path
                .last()
                .is_some_and(|k| k.eq_ignore_ascii_case(key))
                .then(|| value.clone())
        })
    };
    let authors = value("addonauthor")?;
    if !AUTHORS.iter().any(|a| authors.contains(a)) {
        return None;
    }
    let full = value("addontitle")?;
    let title = full
        .rsplit_once(" - ")
        .map_or(full.as_str(), |(title, _)| title)
        .trim()
        .to_owned();
    Some(Identity {
        title,
        authors,
        build_date: value("buildDate"),
    })
}

/// What CompLock web-builder pak an installed VPK represents, if any.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BuilderPak {
    /// Custom (`hp_hpbars.js` output) or preset `hpbars.vpk`.
    HpBars { custom: bool },
    /// Hitsound Builder VPK (`hit_builder.js` or compatible compiled hitsound pack).
    Hitsound,
}

impl BuilderPak {
    /// Whether `self` and `other` replace the same game feature (HP bars or hitsounds).
    #[must_use]
    pub const fn same_kind(self, other: Self) -> bool {
        matches!(
            (self, other),
            (Self::HpBars { .. }, Self::HpBars { .. }) | (Self::Hitsound, Self::Hitsound)
        )
    }

    /// Default display name when installing a detected builder pak from a local file.
    #[must_use]
    pub const fn display_name(self) -> &'static str {
        match self {
            Self::HpBars { custom: true } => "CompLock Custom HP Bars",
            Self::HpBars { custom: false } => "CompLock HP Bars",
            Self::Hitsound => "CompLock Hitsound",
        }
    }
}

/// Combined metadata extracted from a single VPK directory parse.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct VpkInspection {
    pub identity: Option<Identity>,
    pub builder_pak: Option<BuilderPak>,
}

/// True when `installed` is an enabled mod whose id starts with [`MOD_PREFIX`].
/// A disabled pak does not count: CompLock is not driving the game.
#[must_use]
pub fn is_enabled_mod(installed: &crate::sidecar::InstalledMod) -> bool {
    installed
        .sidecar
        .as_ref()
        .is_some_and(|sidecar| sidecar.mod_id.starts_with(MOD_PREFIX))
        && installed.vpks.iter().any(|vpk| vpk.enabled)
}

/// True when an enabled mod whose id starts with [`MOD_PREFIX`] is in `addons`.
/// A disabled pak does not count: CompLock is not driving the game.
#[must_use]
pub fn any_enabled(addons: &std::path::Path) -> bool {
    crate::sidecar::group(addons).iter().any(is_enabled_mod)
}

/// True when an enabled CompLock HUD++ pak is present in `addons`
/// (either managed by Shiv as `complock-hud` or detected via VPK `addoninfo`).
#[must_use]
pub fn hud_installed(addons: &std::path::Path) -> bool {
    let hud_mod_id = format!("{MOD_PREFIX}{HUD_ID}");
    let mods = crate::sidecar::group(addons);
    if mods.iter().any(|m| {
        m.vpks.iter().any(|v| v.enabled)
            && m.sidecar.as_ref().is_some_and(|s| s.mod_id == hud_mod_id)
    }) {
        return true;
    }
    mods.iter().any(|m| {
        m.sidecar.as_ref().is_none_or(|s| s.mod_id != hud_mod_id)
            && m.vpks.iter().filter(|v| v.enabled).any(|v| {
                inspect_vpk(&v.file, m.sidecar.as_ref())
                    .identity
                    .is_some_and(|id| id.title.to_ascii_lowercase().contains("hud++"))
            })
    })
}

type OpenVpk = (
    std::fs::File,
    vpk_parser::VpkHeader,
    Vec<(vpk_parser::VpkEntry, u64)>,
);

fn open_and_parse_vpk(vpk: &std::path::Path) -> Option<OpenVpk> {
    let mut file = std::fs::File::open(vpk).ok()?;
    let (header, entries) =
        vpk_parser::VpkParser::parse_header_and_preload_offsets_from_open_file(&mut file).ok()?;
    Some((file, header, entries))
}

/// Inspect a dir VPK once for both CompLock identity (`addoninfo.txt`) and
/// HP Bars / Hitsound builder signatures.
#[must_use]
pub fn inspect_vpk(
    vpk: &std::path::Path,
    sidecar: Option<&crate::sidecar::Sidecar>,
) -> VpkInspection {
    let legacy_builder = legacy_builder_from_sidecar(sidecar);
    let Some((mut file, header, entries)) = open_and_parse_vpk(vpk) else {
        return VpkInspection {
            identity: None,
            builder_pak: legacy_builder,
        };
    };
    let identity = addoninfo_from_open_vpk(&mut file, &header, &entries)
        .as_deref()
        .and_then(parse_identity);
    let builder_pak = legacy_builder.or_else(|| {
        detect_builder_from_open_vpk(&mut file, &header, &entries, sidecar, |_| identity.clone())
    });
    VpkInspection {
        identity,
        builder_pak,
    }
}

fn legacy_builder_from_sidecar(sidecar: Option<&crate::sidecar::Sidecar>) -> Option<BuilderPak> {
    let sc = sidecar?;
    if sc.mod_id == LEGACY_HITSOUND_ID {
        return Some(BuilderPak::Hitsound);
    }
    if sc.mod_id == LEGACY_HPBAR_ID {
        return Some(BuilderPak::HpBars { custom: true });
    }
    None
}

fn detect_builder_from_open_vpk(
    file: &mut std::fs::File,
    header: &vpk_parser::VpkHeader,
    entries: &[(vpk_parser::VpkEntry, u64)],
    sidecar: Option<&crate::sidecar::Sidecar>,
    mut lazy_identity: impl FnMut(&mut std::fs::File) -> Option<Identity>,
) -> Option<BuilderPak> {
    if let Some((sheet_entry, sheet_preload_off)) = entries.iter().find(|(e, _)| {
        e.full_path
            .eq_ignore_ascii_case("panorama/styles/unit_status_v2.vcss_c")
    }) {
        const HPBAR_STYLE_MARK: &[u8] = b"/* ---- HP Bar Builder style ---- */";
        const MAX_CSS_BYTES: u32 = 4 * 1024 * 1024;
        let has_custom = vpk_parser::VpkParser::read_entry_from_open_file(
            file,
            header,
            sheet_entry,
            *sheet_preload_off,
            Some(MAX_CSS_BYTES),
        )
        .ok()
        .flatten()
        .is_some_and(|bytes| {
            bytes
                .windows(HPBAR_STYLE_MARK.len())
                .any(|w| w == HPBAR_STYLE_MARK)
        });
        if has_custom {
            return Some(BuilderPak::HpBars { custom: true });
        }
        let is_complock_hpbars = sidecar.is_some_and(|s| s.mod_id == "complock-hpbars")
            || lazy_identity(file)
                .is_some_and(|id| id.title.to_ascii_lowercase().contains("hp bars"));
        if is_complock_hpbars {
            return Some(BuilderPak::HpBars { custom: false });
        }
    }
    let has_events = entries.iter().any(|(e, _)| {
        e.full_path
            .eq_ignore_ascii_case("soundevents/damage.vsndevts_c")
    });
    let has_default_hit = entries.iter().any(|(e, _)| {
        e.full_path
            .eq_ignore_ascii_case("sounds/hit_indicators/damage_send_default_01.vsnd_c")
    });
    (has_events && has_default_hit).then_some(BuilderPak::Hitsound)
}

/// Detect whether `vpk` (and optional Shiv `sidecar`) is an HP Bars or
/// Hitsound pak created by CompLock or its web builders.
#[must_use]
pub fn detect_builder_pak(
    vpk: &std::path::Path,
    sidecar: Option<&crate::sidecar::Sidecar>,
) -> Option<BuilderPak> {
    if let Some(legacy) = legacy_builder_from_sidecar(sidecar) {
        return Some(legacy);
    }
    let (mut file, header, entries) = open_and_parse_vpk(vpk)?;
    detect_builder_from_open_vpk(&mut file, &header, &entries, sidecar, |f| {
        addoninfo_from_open_vpk(f, &header, &entries)
            .as_deref()
            .and_then(parse_identity)
    })
}

/// Inspect a dir VPK in a single open for both its lowercase inner paths and
/// CompLock builder-pak signature (`HP Bars` / `Hitsound`).
pub(crate) fn inspect_vpk_paths_and_builder(
    vpk: &std::path::Path,
) -> Option<(std::collections::BTreeSet<String>, Option<BuilderPak>)> {
    let (mut file, header, entries) = open_and_parse_vpk(vpk)?;
    let paths = entries
        .iter()
        .map(|(e, _)| e.full_path.to_ascii_lowercase())
        .collect();
    let builder = detect_builder_from_open_vpk(&mut file, &header, &entries, None, |f| {
        addoninfo_from_open_vpk(f, &header, &entries)
            .as_deref()
            .and_then(parse_identity)
    });
    Some((paths, builder))
}

/// What the site publishes for a CompLock pak Shiv did not install, known
/// only by its title: [`crate::drift::Published::Gone`] when no pak, option
/// or base the site lists today carries that title (its parenthesised
/// variant set aside, so an older "Particle Pruning (stock tracers and
/// hits)" still matches today's), else
/// [`crate::drift::Published::Unknown`] — the site still has it, but which
/// revision is on disk cannot be told from the title.
#[must_use]
pub fn published_for_title(title: &str) -> crate::drift::Published {
    published_for_title_in(hud(), None, options(), title)
}

pub(super) fn published_for_title_in(
    hud: Option<&Hud>,
    enhanced: Option<&EnhancedHud>,
    options: &[PackOption],
    title: &str,
) -> crate::drift::Published {
    use crate::drift::Published;
    let key = |t: &str| t.split('(').next().unwrap_or(t).trim().to_ascii_lowercase();
    let wanted = key(title);
    let paks = options
        .iter()
        .flat_map(|o| {
            std::iter::once(o.title.as_str())
                .chain(o.pak.iter().map(|p| p.title.as_str()))
                .chain(
                    o.choices
                        .iter()
                        .filter_map(|c| c.pak.as_ref())
                        .map(|p| p.title.as_str()),
                )
        })
        .chain(hud.into_iter().flat_map(|h| {
            std::iter::once(h.title.as_str())
                .chain(h.default_pak.iter().map(|p| p.title.as_str()))
                .chain(h.variants.values().map(|p| p.title.as_str()))
        }))
        .chain(
            enhanced
                .into_iter()
                .flat_map(|e| e.all_paks().map(|p| p.title.as_str())),
        )
        .any(|t| key(t) == wanted);
    if paks {
        Published::Unknown
    } else {
        Published::Gone
    }
}

/// The text of `addoninfo.txt` in a dir VPK: its preload bytes and, when
/// the entry lives in the dir file itself (archive index 0x7fff), the
/// bytes after the tree.
pub(super) fn addoninfo_text(vpk: &std::path::Path) -> Option<String> {
    let (mut file, header, entries) = open_and_parse_vpk(vpk)?;
    addoninfo_from_open_vpk(&mut file, &header, &entries)
}

fn addoninfo_from_open_vpk(
    file: &mut std::fs::File,
    header: &vpk_parser::VpkHeader,
    entries: &[(vpk_parser::VpkEntry, u64)],
) -> Option<String> {
    const MAX_ADDONINFO: u32 = 64 * 1024;
    let (entry, preload_off) = entries
        .iter()
        .find(|(e, _)| e.filename.eq_ignore_ascii_case("addoninfo") && e.ext == "txt")?;
    let bytes = vpk_parser::VpkParser::read_entry_from_open_file(
        file,
        header,
        entry,
        *preload_off,
        Some(MAX_ADDONINFO),
    )
    .ok()??;
    String::from_utf8(bytes).ok()
}
