//! Metadata, descriptions, and media resolution for CompLock-sourced mods.
//!
//! Ensures every CompLock mod carries a `"CompLock "` title prefix, readable
//! game-build version strings (never raw `crc32:...` digests), and descriptions,
//! screenshots, authors, categories, and FPS impact numbers from [`PackLoad`]
//! or the Hitsound builder.

use shiv_app::describe;
use shiv_core::complock::{self, BuilderPak, Hud, PackLoad, PackOption};

use super::RowItem;
use crate::i18n;

pub(crate) struct CompLockDetail {
    pub(crate) name: String,
    pub(crate) author: Option<String>,
    pub(crate) category: Option<String>,
    pub(crate) is_audio: bool,
    pub(crate) version: Option<String>,
    pub(crate) updated: Option<String>,
    pub(crate) compact_blurb: Option<String>,
    pub(crate) full_description: Option<String>,
    pub(crate) thumb_url: Option<String>,
    pub(crate) gallery: Vec<String>,
    pub(crate) fps_avg: Option<String>,
    pub(crate) fps_low: Option<String>,
    pub(crate) source_url: Option<String>,
}

pub(crate) fn ensure_complock_prefix(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return "CompLock".to_owned();
    }
    if trimmed.len() >= 8 && trimmed[..8].eq_ignore_ascii_case("complock") {
        trimmed.to_owned()
    } else {
        format!("CompLock {trimmed}")
    }
}

fn strip_complock_prefix(raw: &str) -> &str {
    let trimmed = raw.trim();
    if trimmed.len() >= 8 && trimmed[..8].eq_ignore_ascii_case("complock") {
        trimmed[8..].trim_start()
    } else {
        trimmed
    }
}

pub(crate) fn non_complock_category(raw: Option<String>) -> Option<String> {
    raw.map(|c| c.trim().to_owned())
        .filter(|c| !c.is_empty() && !c.eq_ignore_ascii_case("complock"))
}

pub(crate) fn clean_version(raw: Option<&str>, pack: &PackLoad) -> Option<String> {
    let candidate = raw
        .map(str::trim)
        .filter(|v| !v.is_empty() && !v.to_ascii_lowercase().starts_with("crc32:"));
    if let Some(ver) = candidate {
        return Some(if ver.chars().all(|c| c.is_ascii_digit()) {
            i18n::complock_build_version(ver)
        } else {
            ver.to_owned()
        });
    }
    let game = pack.game().trim();
    (!game.is_empty()).then(|| i18n::complock_build_version(game))
}

pub(crate) fn resolve_from_row(
    item: &RowItem,
    pack: &PackLoad,
    max_blurb_chars: usize,
) -> CompLockDetail {
    resolve(
        &item.id,
        &item.name,
        None,
        item.builder_pak,
        item.version.as_deref(),
        item.notes.as_deref(),
        pack,
        max_blurb_chars,
    )
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn resolve(
    id: &str,
    raw_name: &str,
    complock_title: Option<&str>,
    builder_pak: Option<BuilderPak>,
    raw_version: Option<&str>,
    notes: Option<&str>,
    pack: &PackLoad,
    max_blurb_chars: usize,
) -> CompLockDetail {
    let version = clean_version(raw_version, pack);
    let suffix = id.strip_prefix(complock::MOD_PREFIX);
    let stripped_name = strip_complock_prefix(raw_name);

    let is_hud = suffix == Some(complock::HUD_ID)
        || complock_title.is_some_and(|t| t.eq_ignore_ascii_case("HUD++"))
        || stripped_name.eq_ignore_ascii_case("HUD++");
    if is_hud && let Some(hud) = pack.hud() {
        return resolve_hud(hud, version, notes, max_blurb_chars);
    }

    let is_hitsound = builder_pak == Some(BuilderPak::Hitsound)
        || id == complock::LEGACY_HITSOUND_ID
        || id == "complock-hitsound"
        || complock_title
            .is_some_and(|t| strip_complock_prefix(t).eq_ignore_ascii_case("hitsound"))
        || stripped_name.eq_ignore_ascii_case("hitsound");
    if is_hitsound {
        return resolve_hitsound(raw_name, version, notes, max_blurb_chars);
    }

    let opt = suffix
        .and_then(|opt_id| pack.options().iter().find(|o| o.id == opt_id))
        .or_else(|| {
            matches!(builder_pak, Some(BuilderPak::HpBars { .. }))
                .then(|| pack.options().iter().find(|o| o.id == "hpbars"))
                .flatten()
        })
        .or_else(|| complock_title.and_then(|t| find_option_by_title(pack, t)))
        .or_else(|| find_option_by_title(pack, stripped_name));

    if let Some(opt) = opt {
        return resolve_option(
            opt,
            raw_name,
            builder_pak,
            version,
            notes,
            pack,
            max_blurb_chars,
        );
    }

    let full_description = join_sections(&[notes]);
    let compact_blurb = full_description
        .as_deref()
        .and_then(|t| describe::compact_blurb(t, max_blurb_chars));
    CompLockDetail {
        name: ensure_complock_prefix(raw_name),
        author: Some("CompLock".to_owned()),
        category: None,
        is_audio: stripped_name.to_ascii_lowercase().contains("sound"),
        version,
        updated: None,
        compact_blurb,
        full_description,
        thumb_url: None,
        gallery: Vec::new(),
        fps_avg: None,
        fps_low: None,
        source_url: Some(complock::SITE_URL.to_owned()),
    }
}

fn find_option_by_title<'a>(pack: &'a PackLoad, title: &str) -> Option<&'a PackOption> {
    let target = strip_complock_prefix(title);
    pack.options().iter().find(|o| {
        o.title.eq_ignore_ascii_case(title)
            || strip_complock_prefix(&o.title).eq_ignore_ascii_case(target)
    })
}

fn resolve_hud(
    hud: &Hud,
    version: Option<String>,
    notes: Option<&str>,
    max_blurb_chars: usize,
) -> CompLockDetail {
    let mut gallery = Vec::new();
    for shot in &hud.shots {
        push_site_url(&mut gallery, Some(shot.src.as_str()));
    }
    for choice in &hud.choices {
        push_site_url(&mut gallery, choice.poster.as_deref());
    }
    let thumb_url = gallery.first().cloned();
    let full_description = join_sections(&[hud.text.as_deref(), notes]);
    let compact_blurb = hud
        .text
        .as_deref()
        .or(notes)
        .and_then(|t| describe::compact_blurb(t, max_blurb_chars));

    CompLockDetail {
        name: ensure_complock_prefix(if hud.title.trim().is_empty() {
            "HUD++"
        } else {
            &hud.title
        }),
        author: hud
            .by
            .clone()
            .filter(|s| !s.trim().is_empty())
            .or_else(|| Some("CompLock".to_owned())),
        category: Some("HUD".to_owned()),
        is_audio: false,
        version,
        updated: hud.updated.clone(),
        compact_blurb,
        full_description,
        thumb_url,
        gallery,
        fps_avg: hud.avg.clone(),
        fps_low: hud.low.clone(),
        source_url: hud
            .link
            .as_deref()
            .and_then(complock::site_url)
            .or_else(|| Some(complock::SITE_URL.to_owned())),
    }
}

fn resolve_hitsound(
    raw_name: &str,
    version: Option<String>,
    notes: Option<&str>,
    max_blurb_chars: usize,
) -> CompLockDetail {
    let hint = i18n::complock_hitsound_hint();
    let base_name = if raw_name.trim().is_empty() {
        BuilderPak::Hitsound.display_name()
    } else {
        raw_name
    };
    let full_description = join_sections(&[Some(hint), notes]);
    let compact_blurb = describe::compact_blurb(hint, max_blurb_chars);
    CompLockDetail {
        name: ensure_complock_prefix(base_name),
        author: Some("CompLock".to_owned()),
        category: Some("Audio".to_owned()),
        is_audio: true,
        version,
        updated: None,
        compact_blurb,
        full_description,
        thumb_url: None,
        gallery: Vec::new(),
        fps_avg: None,
        fps_low: None,
        source_url: Some(complock::HITSOUND_BUILDER_URL.to_owned()),
    }
}

fn resolve_option(
    opt: &PackOption,
    raw_name: &str,
    builder_pak: Option<BuilderPak>,
    version: Option<String>,
    notes: Option<&str>,
    pack: &PackLoad,
    max_blurb_chars: usize,
) -> CompLockDetail {
    let base_name = if matches!(builder_pak, Some(BuilderPak::HpBars { custom: true })) {
        BuilderPak::HpBars { custom: true }.display_name()
    } else if !opt.title.trim().is_empty() {
        &opt.title
    } else {
        raw_name
    };

    let group_title = opt.group.as_deref().and_then(|gid| {
        pack.groups()
            .iter()
            .find(|g| g.id == gid)
            .map(|g| g.title.clone())
    });
    let category = non_complock_category(group_title)
        .or_else(|| (opt.id == "hpbars").then(|| "HUD".to_owned()));
    let is_audio = opt.group.as_deref() == Some("audio")
        || opt.id.to_ascii_lowercase().contains("sound")
        || category.as_deref().is_some_and(|c| {
            let low = c.to_ascii_lowercase();
            low.contains("sound") || low.contains("audio")
        });

    let mut gallery = Vec::new();
    push_site_url(&mut gallery, opt.after.as_deref());
    for pic in &opt.pics {
        push_site_url(&mut gallery, Some(pic.src.as_str()));
    }
    push_site_url(&mut gallery, opt.before.as_deref());
    for choice in &opt.choices {
        push_site_url(&mut gallery, choice.poster.as_deref());
    }
    let thumb_url = gallery.first().cloned();

    let full_description = join_sections(&[
        opt.text.as_deref(),
        opt.how.as_deref(),
        opt.warn.as_deref(),
        notes,
    ]);
    let compact_blurb = opt
        .text
        .as_deref()
        .or(opt.how.as_deref())
        .or(notes)
        .and_then(|t| describe::compact_blurb(t, max_blurb_chars));

    let source_url = opt
        .link
        .as_deref()
        .and_then(complock::site_url)
        .or_else(|| {
            matches!(builder_pak, Some(BuilderPak::HpBars { .. }))
                .then(|| complock::HPBAR_BUILDER_URL.to_owned())
        })
        .or_else(|| Some(complock::SITE_URL.to_owned()));

    CompLockDetail {
        name: ensure_complock_prefix(base_name),
        author: opt
            .by
            .clone()
            .filter(|s| !s.trim().is_empty())
            .or_else(|| Some("CompLock".to_owned())),
        category,
        is_audio,
        version,
        updated: opt.updated.clone(),
        compact_blurb,
        full_description,
        thumb_url,
        gallery,
        fps_avg: opt.avg.clone().or_else(|| opt.est_avg.clone()),
        fps_low: opt.low.clone().or_else(|| opt.est_low.clone()),
        source_url,
    }
}

fn push_site_url(dst: &mut Vec<String>, raw: Option<&str>) {
    if let Some(url) = raw.and_then(complock::site_url)
        && !dst.iter().any(|existing| existing == &url)
    {
        dst.push(url);
    }
}

fn join_sections(parts: &[Option<&str>]) -> Option<String> {
    let mut out = Vec::new();
    for part in parts.iter().flatten() {
        let cleaned = describe::to_plain_text(part);
        let trimmed = cleaned.trim();
        if trimmed.is_empty() {
            continue;
        }
        if out
            .iter()
            .any(|prev: &String| prev.eq_ignore_ascii_case(trimmed) || prev.contains(trimmed))
        {
            continue;
        }
        out.push(trimmed.to_owned());
    }
    (!out.is_empty()).then(|| out.join("\n\n"))
}
