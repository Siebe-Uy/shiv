//! The link classifier for the install dialog. A direct download link
//! downloads as before; a mod page from `gamebanana.com` or
//! `deadlocker.net` — or a Deadlock Mod Manager or Grimoire 1-click link —
//! names a catalog mod instead. Everything pasted is untrusted: schemes,
//! hosts, ids and slugs are validated here, before any of it resolves or
//! downloads, and every refusal carries the message the dialog shows.

/// The 1-click schemes GameBanana's buttons fire at the other managers:
/// Deadlock Mod Manager's three, Grimoire's, and generic `gb1click:`.
const MANAGER_SCHEMES: [&str; 5] = [
    "deadlock-mod-manager:",
    "deadlock-modmanager:",
    "dlmm:",
    "grimoire:",
    "gb1click:",
];

/// True when `raw` begins with a recognized 1-click mod manager URI scheme.
#[must_use]
pub fn is_manager_uri(raw: &str) -> bool {
    let trimmed = raw.trim();
    MANAGER_SCHEMES
        .iter()
        .any(|scheme| after_scheme(trimmed, scheme).is_some())
}

const NOT_A_MOD_PAGE: &str =
    "That is a GameBanana page, but not a mod or sound page. Paste the mod's page link.";
const NOT_A_DEADLOCKER_MOD: &str =
    "That is a deadlocker.net page, but not a mod page. Paste the mod's link.";
const NOT_AN_INSTALL_LINK: &str =
    "That Deadlock Mod Manager or Grimoire link does not name a mod to install.";
const NOT_A_GAMEBANANA_DOWNLOAD: &str =
    "That install link names a download outside gamebanana.com, which Shiv does not install.";

/// What the install dialog does with pasted text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LinkTarget {
    /// Download the file and install it as a local mod.
    Download { url: String },
    /// Open the catalog page of this GameBanana submission.
    GameBananaPage { audio: bool, remote_id: String },
    /// Import a GameBanana mod collection in the Profiles importer.
    GameBananaCollection { id: String },
    /// Ask deadlocker.net which GameBanana submission its page names.
    DeadlockerPage { slug: String },
    /// A DMM or Grimoire 1-click link: GameBanana's `archive,mod|sound,id`
    /// spec, the archive held to gamebanana.com as both managers check.
    ManagerInstall {
        archive_url: String,
        audio: bool,
        mod_id: Option<String>,
    },
}

/// What explicitly pasted clipboard text (`Ctrl+V` / `Cmd+V`) names. Unlike
/// the manual install dialog, plain text is ignored; only supported mod page
/// URLs, 1-click install links carrying a submission id, `.json` registry
/// descriptors, direct archive downloads, local mod files, and web URLs that
/// may match an already-loaded custom source are returned.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClipboardTarget {
    GameBananaPage {
        audio: bool,
        remote_id: String,
    },
    GameBananaCollection {
        id: String,
    },
    GrimoireShareCode {
        code: String,
    },
    DeadlockerPage {
        slug: String,
    },
    /// A custom registry descriptor URL whose path ends with `.json`.
    RegistryDescriptor {
        url: String,
    },
    /// A direct archive/VPK download URL (`.vpk`, `.zip`, `.7z`, `.rar`, `gamebanana.com/dl/...`).
    DirectDownload {
        url: String,
    },
    /// A local archive/VPK file path (`/...`, `~/...`, `file://...`, or Windows drive path).
    LocalModFile {
        path: String,
    },
    /// Any other HTTPS/loopback web URL; only acted on if it matches an
    /// already-loaded custom registry mod or saved source, otherwise ignored.
    WebUrl {
        url: String,
    },
}

/// Hard byte cap on clipboard strings inspected for URLs.
pub const MAX_CLIPBOARD_BYTES: usize = 2048;

const MOD_ARCHIVE_EXTS: [&str; 4] = [".vpk", ".zip", ".7z", ".rar"];

fn has_mod_archive_ext(path: &str) -> bool {
    let clean = path.split(['?', '#']).next().unwrap_or(path);
    MOD_ARCHIVE_EXTS.iter().any(|ext| {
        clean
            .get(clean.len().saturating_sub(ext.len())..)
            .is_some_and(|tail| tail.eq_ignore_ascii_case(ext))
    })
}

fn path_segment_has_suffix(url: &str, suffix: &str) -> bool {
    let Some(rest) = after_scheme(url, "https://").or_else(|| after_scheme(url, "http://")) else {
        return false;
    };
    let (_, path) = host_and_path(rest);
    let Some(segment) = path.rsplit('/').next() else {
        return false;
    };
    segment.len() > suffix.len()
        && segment
            .get(segment.len() - suffix.len()..)
            .is_some_and(|tail| tail.eq_ignore_ascii_case(suffix))
}

fn is_registry_descriptor_url(url: &str) -> bool {
    path_segment_has_suffix(url, ".json")
}

fn url_has_mod_archive_ext(url: &str) -> bool {
    MOD_ARCHIVE_EXTS
        .iter()
        .any(|ext| path_segment_has_suffix(url, ext))
}

fn is_gamebanana_download_url(url: &str) -> bool {
    let Some(rest) = after_scheme(url, "https://").or_else(|| after_scheme(url, "http://")) else {
        return false;
    };
    let (host, path) = host_and_path(rest);
    host_is(host, "gamebanana.com") && path.starts_with("/dl/")
}

fn parse_file_uri(raw: &str) -> Option<String> {
    let rest = after_scheme(raw, "file://")?;
    let raw_path = if rest.starts_with('/') {
        rest
    } else if rest
        .get(..10)
        .is_some_and(|head| head.eq_ignore_ascii_case("localhost/"))
    {
        &rest["localhost".len()..]
    } else {
        return None;
    };
    let raw_path = raw_path.split(['?', '#']).next().unwrap_or(raw_path);
    let mut bytes = Vec::with_capacity(raw_path.len());
    let raw_bytes = raw_path.as_bytes();
    let mut i = 0;
    while i < raw_bytes.len() {
        if raw_bytes[i] == b'%' {
            let hi = char::from(*raw_bytes.get(i + 1)?).to_digit(16)?;
            let lo = char::from(*raw_bytes.get(i + 2)?).to_digit(16)?;
            bytes.push(u8::try_from((hi << 4) | lo).ok()?);
            i += 3;
        } else {
            bytes.push(raw_bytes[i]);
            i += 1;
        }
    }
    let decoded = String::from_utf8(bytes).ok()?;
    if decoded.chars().any(char::is_control) {
        return None;
    }
    let d_bytes = decoded.as_bytes();
    if d_bytes.len() >= 4
        && d_bytes[0] == b'/'
        && d_bytes[1].is_ascii_alphabetic()
        && d_bytes[2] == b':'
        && (d_bytes[3] == b'/' || d_bytes[3] == b'\\')
    {
        Some(decoded[1..].to_owned())
    } else {
        Some(decoded)
    }
}

fn classify_local_mod_path(text: &str) -> Option<String> {
    let mut s = text.trim();
    if s.is_empty() || s.len() > MAX_CLIPBOARD_BYTES || s.chars().any(char::is_control) {
        return None;
    }
    if ((s.starts_with('"') && s.ends_with('"')) || (s.starts_with('\'') && s.ends_with('\'')))
        && s.len() >= 2
    {
        s = s[1..s.len() - 1].trim();
    }
    let normalized = if after_scheme(s, "file://").is_some() {
        parse_file_uri(s)?
    } else {
        s.to_owned()
    };
    let looks_local = normalized.starts_with('/')
        || normalized.starts_with("~/")
        || normalized.starts_with("~\\")
        || (normalized.len() >= 3
            && normalized.as_bytes()[0].is_ascii_alphabetic()
            && normalized.as_bytes()[1] == b':'
            && (normalized.as_bytes()[2] == b'\\' || normalized.as_bytes()[2] == b'/'));
    if looks_local && has_mod_archive_ext(&normalized) {
        Some(normalized)
    } else {
        None
    }
}

/// Classify clipboard text for automatic mod-detail or install opening. Returns
/// `None` for empty, oversized, multiline, plain-text, or refused clipboard content.
#[must_use]
pub fn classify_clipboard(text: &str) -> Option<ClipboardTarget> {
    if let Some(path) = classify_local_mod_path(text) {
        return Some(ClipboardTarget::LocalModFile { path });
    }
    let t = text.trim();
    if t.is_empty()
        || t.len() > MAX_CLIPBOARD_BYTES
        || t.chars().any(|c| c.is_control() || c.is_whitespace())
    {
        return None;
    }
    if let Some(rest) = after_scheme(t, "mp1:")
        && !rest.is_empty()
    {
        return Some(ClipboardTarget::GrimoireShareCode { code: t.to_owned() });
    }
    match classify(t).ok()?? {
        LinkTarget::GameBananaPage { audio, remote_id } => {
            Some(ClipboardTarget::GameBananaPage { audio, remote_id })
        }
        LinkTarget::GameBananaCollection { id } => {
            Some(ClipboardTarget::GameBananaCollection { id })
        }
        LinkTarget::DeadlockerPage { slug } => Some(ClipboardTarget::DeadlockerPage { slug }),
        LinkTarget::ManagerInstall {
            audio,
            mod_id: Some(remote_id),
            ..
        } => Some(ClipboardTarget::GameBananaPage { audio, remote_id }),
        LinkTarget::Download { url } if shiv_api::is_https_or_loopback(&url) => {
            if is_registry_descriptor_url(&url) {
                Some(ClipboardTarget::RegistryDescriptor { url })
            } else if url_has_mod_archive_ext(&url) || is_gamebanana_download_url(&url) {
                Some(ClipboardTarget::DirectDownload { url })
            } else {
                Some(ClipboardTarget::WebUrl { url })
            }
        }
        LinkTarget::ManagerInstall { mod_id: None, .. } | LinkTarget::Download { .. } => None,
    }
}

/// What the pasted text names. `Ok(None)` is a local path; `Err` is a link
/// Shiv refuses, carrying the message the dialog shows.
///
/// # Errors
/// Returns a user-facing refusal message when `text` is a recognized mod
/// host or 1-click scheme that fails validation.
pub fn classify(text: &str) -> Result<Option<LinkTarget>, String> {
    let t = text.trim();
    if let Some(rest) = after_scheme(t, "https://").or_else(|| after_scheme(t, "http://")) {
        return web_target(t, rest).map(Some);
    }
    for scheme in MANAGER_SCHEMES {
        if let Some(rest) = after_scheme(t, scheme) {
            return manager_target(rest).map(Some);
        }
    }
    Ok(None)
}

/// The `(is a Sound, submission id)` the gamebanana.com URL `answer` names.
/// The answer of another site is untrusted, so it is validated here before
/// anything resolves it.
///
/// # Errors
/// Returns a user-facing refusal message when `answer` is not an `https://`
/// `gamebanana.com` mod or sound page URL.
pub fn gamebanana_submission(answer: &str) -> Result<(bool, String), String> {
    let t = answer.trim();
    let rest = after_scheme(t, "https://").ok_or_else(|| NOT_A_MOD_PAGE.to_owned())?;
    let (host, path) = host_and_path(rest);
    if !host_is(host, "gamebanana.com") {
        return Err(NOT_A_MOD_PAGE.into());
    }
    submission_of(path).ok_or_else(|| NOT_A_MOD_PAGE.to_owned())
}

/// A web URL: a mod page under a known host, else a direct download, as
/// any pasted link was before.
fn web_target(url: &str, rest: &str) -> Result<LinkTarget, String> {
    let (host, path) = host_and_path(rest);
    if host_is(host, "gamebanana.com") {
        if let Some(id) = collection_of(path) {
            return Ok(LinkTarget::GameBananaCollection { id });
        }
        return match submission_of(path) {
            Some((audio, remote_id)) => Ok(LinkTarget::GameBananaPage { audio, remote_id }),
            // A GameBanana file link (`/dl/<id>`) is a download like any other.
            None if path.starts_with("/dl/") => Ok(LinkTarget::Download {
                url: url.to_owned(),
            }),
            None => Err(NOT_A_MOD_PAGE.into()),
        };
    }
    if host_is(host, "deadlocker.net") {
        let mut parts = path.trim_start_matches('/').split('/');
        let kind = parts.next();
        let slug = parts.next().unwrap_or("");
        if kind == Some("mod") && parts.next().is_none() && valid_slug(slug) {
            return Ok(LinkTarget::DeadlockerPage {
                slug: slug.to_owned(),
            });
        }
        return Err(NOT_A_DEADLOCKER_MOD.into());
    }
    Ok(LinkTarget::Download {
        url: url.to_owned(),
    })
}

/// A DMM or Grimoire 1-click payload after the scheme. Only a GameBanana
/// archive passes, as both managers enforce on their own links.
fn manager_target(payload: &str) -> Result<LinkTarget, String> {
    let parts: Vec<&str> = payload.split(',').collect();
    if parts.len() > 3 {
        return Err(NOT_AN_INSTALL_LINK.into());
    }
    let raw_archive = parts
        .first()
        .map(|p| p.trim())
        .filter(|p| !p.is_empty())
        .ok_or_else(|| NOT_AN_INSTALL_LINK.to_owned())?;
    let archive = raw_archive
        .strip_prefix("//")
        .filter(|rest| after_scheme(rest, "https://").is_some())
        .unwrap_or(raw_archive);
    let (host, _) = host_and_path(
        after_scheme(archive, "https://").ok_or_else(|| NOT_A_GAMEBANANA_DOWNLOAD.to_owned())?,
    );
    if !host_is(host, "gamebanana.com") {
        return Err(NOT_A_GAMEBANANA_DOWNLOAD.into());
    }
    let audio = match parts.get(1).map(|p| p.trim()) {
        None | Some("") => false,
        Some(t) if t.eq_ignore_ascii_case("mod") => false,
        Some(t) if t.eq_ignore_ascii_case("sound") => true,
        Some(_) => return Err(NOT_AN_INSTALL_LINK.into()),
    };
    let mod_id = match parts.get(2).map(|p| p.trim()) {
        None | Some("") => None,
        Some(id) if valid_id(id) => Some(id.to_owned()),
        Some(_) => return Err(NOT_AN_INSTALL_LINK.into()),
    };
    Ok(LinkTarget::ManagerInstall {
        archive_url: archive.to_owned(),
        audio,
        mod_id,
    })
}

/// The text after `scheme`, when `text` starts with it. Browsers lowercase
/// schemes; pasted text may not.
fn after_scheme<'a>(text: &'a str, scheme: &str) -> Option<&'a str> {
    text.get(..scheme.len())
        .filter(|head| head.eq_ignore_ascii_case(scheme))
        .map(|_| &text[scheme.len()..])
}

/// `(host, path)` of the text after a scheme: the path stops at the first
/// `?` or `#`.
fn host_and_path(rest: &str) -> (&str, &str) {
    let cut = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (host, tail) = rest.split_at(cut);
    let path = match tail.find(['?', '#']) {
        Some(i) => &tail[..i],
        None => tail,
    };
    (host, path)
}

/// `host` equals `domain` or is a subdomain of it, case-insensitively; the
/// dot keeps `evilgamebanana.com` out. Byte slicing stays inside the guard.
fn host_is(host: &str, domain: &str) -> bool {
    if host.eq_ignore_ascii_case(domain) {
        return true;
    }
    let h = host.as_bytes();
    let d = domain.as_bytes();
    h.len() > d.len() + 1
        && h[h.len() - d.len()..].eq_ignore_ascii_case(d)
        && h[h.len() - d.len() - 1] == b'.'
}

/// The `(is a Sound, submission id)` of a gamebanana.com page path:
/// `mods/<id>` or `sounds/<id>`, nothing deeper.
fn submission_of(path: &str) -> Option<(bool, String)> {
    let mut parts = path.trim_start_matches('/').split('/');
    let kind = parts.next()?;
    let id = parts.next()?;
    if parts.next().is_some() {
        return None;
    }
    let audio = match kind {
        "mods" => false,
        "sounds" => true,
        _ => return None,
    };
    valid_id(id).then(|| (audio, id.to_owned()))
}

/// Extract a numeric collection id from a `gamebanana.com/collections/<id>` path.
#[must_use]
pub fn collection_of(path: &str) -> Option<String> {
    let mut parts = path.trim_matches('/').split('/');
    let kind = parts.next()?;
    let id = parts.next()?;
    if parts.next().is_some() {
        return None;
    }
    (kind == "collections" && valid_id(id)).then(|| id.to_owned())
}

/// A GameBanana submission id: digits, at most ten.
fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 10 && id.bytes().all(|b| b.is_ascii_digit())
}

/// A deadlocker.net mod page slug is one URL segment: letters, digits, `_`,
/// `-` or `.`; `.` and `..` never name a page.
fn valid_slug(slug: &str) -> bool {
    !slug.is_empty()
        && slug.len() <= 64
        && slug != "."
        && slug != ".."
        && slug
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn download(url: &str) -> LinkTarget {
        LinkTarget::Download {
            url: url.to_owned(),
        }
    }

    #[test]
    fn gb1click_and_is_manager_uri_work() {
        assert!(is_manager_uri(
            "gb1click:https://gamebanana.com/dl/9,Mod,650634"
        ));
        assert!(is_manager_uri(
            "  DEADLOCK-MOD-MANAGER:https://gamebanana.com/dl/9,Mod,650634  "
        ));
        assert!(!is_manager_uri("https://gamebanana.com/mods/650634"));
        assert_eq!(
            classify("gb1click:https://gamebanana.com/dl/9,Mod,650634"),
            Ok(Some(LinkTarget::ManagerInstall {
                archive_url: "https://gamebanana.com/dl/9".into(),
                audio: false,
                mod_id: Some("650634".into()),
            }))
        );
    }

    #[test]
    fn plain_paths_are_not_links() {
        for path in [
            "/home/kai/Haze Skin.vpk",
            "file:///tmp/a.vpk",
            "",
            "mod.vpk",
        ] {
            assert_eq!(classify(path), Ok(None), "{path:?}");
        }
    }

    #[test]
    fn direct_download_links_download_as_before() {
        assert_eq!(
            classify("https://host/Haze Skin.vpk"),
            Ok(Some(download("https://host/Haze Skin.vpk")))
        );
        assert_eq!(
            classify(" http://host/mod.zip "),
            Ok(Some(download("http://host/mod.zip")))
        );
        assert_eq!(
            classify("https://files.gamebanana.com/dl/x.zip"),
            Ok(Some(download("https://files.gamebanana.com/dl/x.zip")))
        );
        assert_eq!(
            classify("https://notgamebanana.com/mods/1"),
            Ok(Some(download("https://notgamebanana.com/mods/1")))
        );
    }

    #[test]
    fn gamebanana_pages_carry_their_submission() {
        assert_eq!(
            classify("https://gamebanana.com/mods/723598"),
            Ok(Some(LinkTarget::GameBananaPage {
                audio: false,
                remote_id: "723598".into()
            }))
        );
        assert_eq!(
            classify("https://www.gamebanana.com/sounds/95493?x=1#top"),
            Ok(Some(LinkTarget::GameBananaPage {
                audio: true,
                remote_id: "95493".into()
            }))
        );
        assert_eq!(
            classify("https://GAMEBANANA.com/mods/1"),
            Ok(Some(LinkTarget::GameBananaPage {
                audio: false,
                remote_id: "1".into()
            }))
        );
    }

    #[test]
    fn other_gamebanana_pages_refuse_instead_of_downloading() {
        for page in [
            "https://gamebanana.com/tools/22583",
            "https://gamebanana.com/mods/1/extra",
            "https://gamebanana.com/mods/1a",
            "https://gamebanana.com/mods/12345678901",
            "https://gamebanana.com/mods",
            "https://gamebanana.com/",
        ] {
            let refused = classify(page);
            assert!(
                matches!(&refused, Err(refusal) if refusal.contains("not a mod")),
                "{page} was not refused: {refused:?}"
            );
        }
    }

    #[test]
    fn a_gamebanana_file_link_still_downloads() {
        assert_eq!(
            classify("https://gamebanana.com/dl/12345"),
            Ok(Some(download("https://gamebanana.com/dl/12345")))
        );
    }

    #[test]
    fn host_lookalikes_never_pass_for_pages() {
        // A userinfo or backslash trick stays a download at worst, never a
        // trusted page.
        for lookalike in [
            "https://evil.com@gamebanana.com/mods/1",
            "https://gamebanana.com@evil.com/mods/1",
            "https://gamebanana.com\\@evil.com/mods/1",
            "https://evilgamebanana.com/mods/1",
            "https://gamebanana.com.evil.test/mods/1",
        ] {
            assert_eq!(
                classify(lookalike),
                Ok(Some(download(lookalike))),
                "{lookalike} reached the page rules"
            );
        }
    }

    #[test]
    fn deadlocker_pages_carry_their_slug() {
        assert_eq!(
            classify("https://deadlocker.net/mod/mod_1770149787580"),
            Ok(Some(LinkTarget::DeadlockerPage {
                slug: "mod_1770149787580".into()
            }))
        );
        assert_eq!(
            classify("https://www.deadlocker.net/mod/mod-1"),
            Ok(Some(LinkTarget::DeadlockerPage {
                slug: "mod-1".into()
            }))
        );
    }

    #[test]
    fn other_deadlocker_pages_refuse() {
        for page in [
            "https://deadlocker.net/character/haze",
            "https://deadlocker.net/mod/",
            "https://deadlocker.net/mod/../x",
            "https://deadlocker.net/mod/a b",
            "https://deadlocker.net/mod/..",
            "https://deadlocker.net/mod",
            "https://deadlocker.net/mod/mod_1/extra",
        ] {
            let refused = classify(page);
            assert!(
                matches!(&refused, Err(refusal) if refusal.contains("deadlocker.net")),
                "{page} was not refused: {refused:?}"
            );
        }
    }

    #[test]
    fn manager_links_parse_gamebananas_one_click_payload() {
        for scheme in MANAGER_SCHEMES {
            let link = format!("{scheme}https://gamebanana.com/dl/1234,mod,723598");
            assert_eq!(
                classify(&link),
                Ok(Some(LinkTarget::ManagerInstall {
                    archive_url: "https://gamebanana.com/dl/1234".into(),
                    audio: false,
                    mod_id: Some("723598".into())
                })),
                "{scheme}"
            );
        }
        assert_eq!(
            classify("deadlock-mod-manager:https://www.gamebanana.com/dl/9,Sound,650634"),
            Ok(Some(LinkTarget::ManagerInstall {
                archive_url: "https://www.gamebanana.com/dl/9".into(),
                audio: true,
                mod_id: Some("650634".into())
            }))
        );
        // Grimoire accepts a bare archive; the id is then unknown.
        assert_eq!(
            classify("grimoire:https://files.gamebanana.com/x.zip"),
            Ok(Some(LinkTarget::ManagerInstall {
                archive_url: "https://files.gamebanana.com/x.zip".into(),
                audio: false,
                mod_id: None
            }))
        );
        // Scheme case is the browser's, not the payload's.
        assert_eq!(
            classify("DLMM:https://gamebanana.com/dl/1,mod,2"),
            Ok(Some(LinkTarget::ManagerInstall {
                archive_url: "https://gamebanana.com/dl/1".into(),
                audio: false,
                mod_id: Some("2".into())
            }))
        );
    }

    #[test]
    fn manager_links_outside_the_install_spec_refuse() {
        for link in [
            "grimoire:forge/launch",
            "dlmm://forge/launch",
            "dlmm://auth/callback?code=x",
            "deadlock-mod-manager:registerKey,1,secret",
            "dlmm:",
            "dlmm:https://evil.com/x,mod,1",
            "dlmm:http://gamebanana.com/x,mod,1",
            "dlmm:https://gamebanana.com/x,skin,1",
            "dlmm:https://gamebanana.com/x,mod,12a7",
            "dlmm:https://gamebanana.com/x,mod,1,extra",
        ] {
            let refused = classify(link);
            assert!(refused.is_err(), "{link} was not refused: {refused:?}");
        }
    }

    #[test]
    fn submission_answers_are_validated_before_use() {
        assert_eq!(
            gamebanana_submission("https://gamebanana.com/mods/650634"),
            Ok((false, "650634".into()))
        );
        assert_eq!(
            gamebanana_submission(" https://gamebanana.com/sounds/1 "),
            Ok((true, "1".into()))
        );
        for refused in [
            "https://evil.test/mods/1",
            "http://gamebanana.com/mods/1",
            "https://gamebanana.com/tools/1",
            "not a link",
            "",
        ] {
            assert!(
                matches!(gamebanana_submission(refused), Err(refusal) if refusal.contains("not a mod")),
                "{refused:?} passed as a submission"
            );
        }
    }

    #[test]
    fn classify_clipboard_recognizes_supported_mod_urls_and_ignores_plain_text() {
        assert_eq!(
            classify_clipboard("  https://gamebanana.com/mods/723598  "),
            Some(ClipboardTarget::GameBananaPage {
                audio: false,
                remote_id: "723598".into(),
            })
        );
        assert_eq!(
            classify_clipboard("https://www.gamebanana.com/sounds/95493"),
            Some(ClipboardTarget::GameBananaPage {
                audio: true,
                remote_id: "95493".into(),
            })
        );
        assert_eq!(
            classify_clipboard("https://deadlocker.net/mod/mod_1770149787580"),
            Some(ClipboardTarget::DeadlockerPage {
                slug: "mod_1770149787580".into(),
            })
        );
        assert_eq!(
            classify_clipboard("dlmm:https://gamebanana.com/dl/9,mod,723598"),
            Some(ClipboardTarget::GameBananaPage {
                audio: false,
                remote_id: "723598".into(),
            })
        );
        assert_eq!(
            classify_clipboard("https://mods.example.org/files/haze.vpk"),
            Some(ClipboardTarget::DirectDownload {
                url: "https://mods.example.org/files/haze.vpk".into(),
            })
        );
        assert_eq!(
            classify_clipboard("https://gamebanana.com/dl/12345"),
            Some(ClipboardTarget::DirectDownload {
                url: "https://gamebanana.com/dl/12345".into(),
            })
        );
        for descriptor_url in [
            "https://luxus.github.io/deadlock-mods/dmm-source.json",
            "https://example.org/custom-registry.json",
            "https://example.org/FEED.JSON?v=2",
            "http://127.0.0.1:8080/source.json#top",
        ] {
            assert_eq!(
                classify_clipboard(descriptor_url),
                Some(ClipboardTarget::RegistryDescriptor {
                    url: descriptor_url.into(),
                }),
                "expected registry descriptor for {descriptor_url:?}"
            );
        }
        for web_url in [
            "https://luxus.github.io/deadlock-mods/#improved-quickbuy",
            "https://youtube.com/watch?v=123",
            "https://example.json",
            "https://example.json/",
            "https://example.com/.json",
            "https://example.com/dmm-source.json/",
            "https://example.com/dmm-source.json/extra",
            "https://example.com/?file=dmm-source.json",
            "https://example.com/ü.jsn",
            "https://evil.test/?q=gamebanana.com/dl/9",
            "https://mods.zip",
        ] {
            assert_eq!(
                classify_clipboard(web_url),
                Some(ClipboardTarget::WebUrl {
                    url: web_url.into(),
                }),
                "expected WebUrl for {web_url:?}"
            );
        }
        assert_eq!(
            classify_clipboard("  /home/kai/Downloads/My Mod.vpk  "),
            Some(ClipboardTarget::LocalModFile {
                path: "/home/kai/Downloads/My Mod.vpk".into(),
            })
        );
        assert_eq!(
            classify_clipboard("\"~/Downloads/hitsound.zip\""),
            Some(ClipboardTarget::LocalModFile {
                path: "~/Downloads/hitsound.zip".into(),
            })
        );
        assert_eq!(
            classify_clipboard("file:///tmp/test.7z"),
            Some(ClipboardTarget::LocalModFile {
                path: "/tmp/test.7z".into(),
            })
        );
        assert_eq!(
            classify_clipboard("file:///tmp/my%20mod.vpk"),
            Some(ClipboardTarget::LocalModFile {
                path: "/tmp/my mod.vpk".into(),
            })
        );
        assert_eq!(
            classify_clipboard("file://LOCALHOST/tmp/my%20mod.zip"),
            Some(ClipboardTarget::LocalModFile {
                path: "/tmp/my mod.zip".into(),
            })
        );
        assert_eq!(
            classify_clipboard("file:///C:/Users/Alice/my%20mod.vpk"),
            Some(ClipboardTarget::LocalModFile {
                path: "C:/Users/Alice/my mod.vpk".into(),
            })
        );

        let oversized = format!(
            "https://gamebanana.com/mods/{}",
            "1".repeat(MAX_CLIPBOARD_BYTES)
        );
        for ignored in [
            "",
            "   ",
            "just some plain text",
            "/home/kai/notes.txt",
            "https://gamebanana.com/mods/1\nhttps://gamebanana.com/mods/2",
            "https://gamebanana.com/tools/22583",
            "https://deadlocker.net/character/haze",
            "grimoire:https://files.gamebanana.com/x.zip",
            "dlmm:https://evil.com/x,mod,1",
            "http://mods.example.org/files/haze.vpk",
            "file://evil.example/tmp/mod.vpk",
            "file:///tmp/mod%2.vpk",
            "file:///tmp/mod%zz.vpk",
            "file:///tmp/mod%00.vpk",
            "file:///tmp/mod%0a.vpk",
            oversized.as_str(),
        ] {
            assert_eq!(
                classify_clipboard(ignored),
                None,
                "expected ignored clipboard text: {ignored:?}"
            );
        }

        assert_eq!(
            classify("https://gamebanana.com/collections/4242"),
            Ok(Some(LinkTarget::GameBananaCollection { id: "4242".into() }))
        );
        assert_eq!(
            classify_clipboard("https://gamebanana.com/collections/4242"),
            Some(ClipboardTarget::GameBananaCollection { id: "4242".into() })
        );
        assert_eq!(
            classify_clipboard("mp1:abc123XYZ"),
            Some(ClipboardTarget::GrimoireShareCode {
                code: "mp1:abc123XYZ".into()
            })
        );
        assert_eq!(
            classify("gb1click://https://files.gamebanana.com/mods/mod.zip,Mod,42"),
            Ok(Some(LinkTarget::ManagerInstall {
                archive_url: "https://files.gamebanana.com/mods/mod.zip".into(),
                audio: false,
                mod_id: Some("42".into()),
            }))
        );
    }
}
