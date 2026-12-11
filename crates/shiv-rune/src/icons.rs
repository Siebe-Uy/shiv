//! Vector Shiv mark, 16pt stroke UI icons, and embedded 64x64 tracker favicons.

use std::sync::OnceLock;

use rune::{El, Icon, Pixels, SurfaceFit, el, icon};
use shiv_core::steam_user::TrackerSite;

use crate::theme::Palette;

const DEADLOCKLABS_PNG: &[u8] = include_bytes!("../assets/trackers/deadlocklabs.png");
const DEADCHAPS_PNG: &[u8] = include_bytes!("../assets/trackers/deadchaps.png");
const STATLOCKER_PNG: &[u8] = include_bytes!("../assets/trackers/statlocker.png");
const DEADLOCK_API_PNG: &[u8] = include_bytes!("../assets/trackers/deadlock-api.png");

fn decode_embedded_png(bytes: &[u8]) -> Pixels {
    if let Ok(img) = image::load_from_memory(bytes) {
        let rgba = img.to_rgba8();
        Pixels::from_rgba(rgba.width(), rgba.height(), rgba.into_raw())
    } else {
        Pixels::new()
    }
}

/// Decoded embedded 64x64 PNG favicon for `site` (cached once process-wide).
pub(crate) fn tracker_favicon(site: TrackerSite) -> &'static Pixels {
    static LABS: OnceLock<Pixels> = OnceLock::new();
    static DEADCHAPS: OnceLock<Pixels> = OnceLock::new();
    static STATLOCKER: OnceLock<Pixels> = OnceLock::new();
    static API: OnceLock<Pixels> = OnceLock::new();
    match site {
        TrackerSite::DeadlockLabs => LABS.get_or_init(|| decode_embedded_png(DEADLOCKLABS_PNG)),
        TrackerSite::Deadchaps => DEADCHAPS.get_or_init(|| decode_embedded_png(DEADCHAPS_PNG)),
        TrackerSite::Statlocker => STATLOCKER.get_or_init(|| decode_embedded_png(STATLOCKER_PNG)),
        TrackerSite::DeadlockApi => API.get_or_init(|| decode_embedded_png(DEADLOCK_API_PNG)),
    }
}

/// Renders the embedded tracker favicon inside a square `size x size` surface.
pub(crate) fn tracker_favicon_el(site: TrackerSite, edge: f32) -> El {
    el().size(edge, edge)
        .pixels_fit(tracker_favicon(site), SurfaceFit::Fit)
}

/// Primary blade facet of the rotated Shiv mark (exact `style/svg/shiv-mark.svg` geometry).
pub(crate) static SHIV_BLADE_LIGHT: Icon = Icon {
    name: "shiv-blade-light",
    view: 120.0,
    body: r#"<g transform="rotate(40 60 60)"><polygon points="58,4 70,40 67,64 51,64 50,30" fill="currentColor"/></g>"#,
};

/// Shaded bevel half of the rotated Shiv blade.
pub(crate) static SHIV_BLADE_SHADOW: Icon = Icon {
    name: "shiv-blade-shadow",
    view: 120.0,
    body: r#"<g transform="rotate(40 60 60)"><polygon points="58,4 59,64 51,64 50,30" fill="currentColor"/></g>"#,
};

/// Banded grip segments of the rotated Shiv handle (pre-masked polygons for crisp scaling).
pub(crate) static SHIV_HANDLE: Icon = Icon {
    name: "shiv-handle",
    view: 120.0,
    body: r#"<g transform="rotate(40 60 60)"><polygon points="50,69 70,69 70,72 50,77" fill="currentColor"/><polygon points="50,82 70,77 70,86 50,91" fill="currentColor"/><polygon points="50,96 70,91 70,100 50,105" fill="currentColor"/><polygon points="50,110 70,105 70,115 50,115" fill="currentColor"/></g>"#,
};

/// Renders the three-layer vector Shiv mark recolored to the active palette.
pub(crate) fn shiv_logo(p: &Palette, size: f32) -> El {
    el().size(size, size)
        .child(
            icon(&SHIV_BLADE_LIGHT, size)
                .color(p.logo_blade)
                .absolute(0.0, 0.0),
        )
        .child(
            icon(&SHIV_BLADE_SHADOW, size)
                .color(p.logo_bevel)
                .absolute(0.0, 0.0),
        )
        .child(
            icon(&SHIV_HANDLE, size)
                .color(p.logo_handle)
                .absolute(0.0, 0.0),
        )
}

/// 4-square catalog grid icon.
pub(crate) static BROWSE: Icon = Icon {
    name: "shiv-nav-browse",
    view: 16.0,
    body: r#"<rect x="2.25" y="2.25" width="4.75" height="4.75" rx="1.1" stroke="currentColor" stroke-width="1.35" fill="none"/><rect x="9" y="2.25" width="4.75" height="4.75" rx="1.1" stroke="currentColor" stroke-width="1.35" fill="none"/><rect x="2.25" y="9" width="4.75" height="4.75" rx="1.1" stroke="currentColor" stroke-width="1.35" fill="none"/><rect x="9" y="9" width="4.75" height="4.75" rx="1.1" stroke="currentColor" stroke-width="1.35" fill="none"/>"#,
};

/// Installed mod stack icon.
pub(crate) static INSTALLED: Icon = Icon {
    name: "shiv-nav-installed",
    view: 16.0,
    body: r#"<path d="M8 2.25L13.5 5.25L8 8.25L2.5 5.25Z" stroke="currentColor" stroke-width="1.35" stroke-linejoin="round" fill="none"/><path d="M2.5 8.15L8 11.15L13.5 8.15M2.5 11.05L8 14.05L13.5 11.05" stroke="currentColor" stroke-width="1.35" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
};

/// Crosshair reticle icon.
pub(crate) static CROSSHAIR: Icon = Icon {
    name: "shiv-nav-crosshair",
    view: 16.0,
    body: r#"<circle cx="8" cy="8" r="4.5" stroke="currentColor" stroke-width="1.35" fill="none"/><path d="M8 1.5V4.25M8 11.75V14.5M1.5 8H4.25M11.75 8H14.5" stroke="currentColor" stroke-width="1.35" stroke-linecap="round"/><circle cx="8" cy="8" r="1" fill="currentColor"/>"#,
};

/// Horizontal tuning sliders icon for CompLock Studio.
pub(crate) static COMPLOCK: Icon = Icon {
    name: "shiv-nav-complock",
    view: 16.0,
    body: r#"<path d="M2.25 4.25H13.75M2.25 8H13.75M2.25 11.75H13.75" stroke="currentColor" stroke-width="1.35" stroke-linecap="round"/><circle cx="5.5" cy="4.25" r="1.4" fill="currentColor"/><circle cx="10.75" cy="8" r="1.4" fill="currentColor"/><circle cx="6.75" cy="11.75" r="1.4" fill="currentColor"/>"#,
};

/// `ConVar` terminal / code brackets icon for `Gameinfo.gi`.
pub(crate) static GAMEINFO: Icon = Icon {
    name: "shiv-nav-gameinfo",
    view: 16.0,
    body: r#"<rect x="2" y="2.5" width="12" height="11" rx="1.75" stroke="currentColor" stroke-width="1.35" fill="none"/><path d="M5 6.25L7 8L5 9.75M8.5 10.25H11" stroke="currentColor" stroke-width="1.35" stroke-linecap="round" stroke-linejoin="round"/>"#,
};

/// Wrench icon for Repair.
pub(crate) static REPAIR: Icon = Icon {
    name: "shiv-nav-repair",
    view: 16.0,
    body: r#"<path d="M10.4 2.6A3.25 3.25 0 0 0 6.55 7.45L2.75 11.25A1.2 1.2 0 0 0 4.45 12.95L8.25 9.15A3.25 3.25 0 0 0 13.1 5.3L11.2 7.2L9.55 6.45L8.8 4.8Z" stroke="currentColor" stroke-width="1.35" stroke-linejoin="round" fill="none"/>"#,
};

/// Profiles / users icon.
pub(crate) static PROFILES: Icon = Icon {
    name: "shiv-nav-profiles",
    view: 16.0,
    body: r#"<circle cx="6.25" cy="5.5" r="2.2" stroke="currentColor" stroke-width="1.35" fill="none"/><path d="M2.25 13C2.75 10.6 4.3 9.5 6.25 9.5C8.2 9.5 9.75 10.6 10.25 13" stroke="currentColor" stroke-width="1.35" stroke-linecap="round" fill="none"/><path d="M11 4.25A2 2 0 0 1 11 8M12 9.75C13.2 10.2 13.9 11.2 14.2 12.8" stroke="currentColor" stroke-width="1.35" stroke-linecap="round" fill="none"/>"#,
};

/// Activity pulse / download history icon.
pub(crate) static ACTIVITY: Icon = Icon {
    name: "shiv-nav-activity",
    view: 16.0,
    body: r#"<path d="M1.75 8.5H4.25L6 4L8.5 12L10.5 6.75L12 8.5H14.25" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
};

/// Settings cogwheel icon (enclosed 24pt geometry for crisp stroke parity at 15pt).
pub(crate) static SETTINGS: Icon = Icon {
    name: "shiv-nav-settings",
    view: 24.0,
    body: r#"<path d="M12.22 2h-.44a2 2 0 0 0-2 2v.18a2 2 0 0 1-1 1.73l-.43.25a2 2 0 0 1-2 0l-.15-.08a2 2 0 0 0-2.73.73l-.22.38a2 2 0 0 0 .73 2.73l.15.1a2 2 0 0 1 1 1.72v.51a2 2 0 0 1-1 1.74l-.15.09a2 2 0 0 0-.73 2.73l.22.38a2 2 0 0 0 2.73.73l.15-.08a2 2 0 0 1 2 0l.43.25a2 2 0 0 1 1 1.73V20a2 2 0 0 0 2 2h.44a2 2 0 0 0 2-2v-.18a2 2 0 0 1 1-1.73l.43-.25a2 2 0 0 1 2 0l.15.08a2 2 0 0 0 2.73-.73l.22-.39a2 2 0 0 0-.73-2.73l-.15-.08a2 2 0 0 1-1-1.74v-.5a2 2 0 0 1 1-1.74l.15-.09a2 2 0 0 0 .73-2.73l-.22-.38a2 2 0 0 0-2.73-.73l-.15.08a2 2 0 0 1-2 0l-.43-.25a2 2 0 0 1-1-1.73V4a2 2 0 0 0-2-2z" stroke="currentColor" stroke-width="2" stroke-linejoin="round" fill="none"/><circle cx="12" cy="12" r="3" stroke="currentColor" stroke-width="2" fill="none"/>"#,
};

/// Left navigation arrow icon.
pub(crate) static ARROW_LEFT: Icon = Icon {
    name: "shiv-arrow-left",
    view: 16.0,
    body: r#"<path d="M12.75 8H3.5M7.25 4L3.25 8L7.25 12" stroke="currentColor" stroke-width="1.45" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
};

/// External link launch icon.
pub(crate) static EXTERNAL: Icon = Icon {
    name: "shiv-external",
    view: 16.0,
    body: r#"<path d="M9.5 2.75H13.25V6.5M13 3L7.5 8.5M12.25 9.25V12.5A1 1 0 0 1 11.25 13.5H3.5A1 1 0 0 1 2.5 12.5V4.75A1 1 0 0 1 3.5 3.75H6.75" stroke="currentColor" stroke-width="1.35" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
};

/// Compact download count icon.
pub(crate) static DOWNLOAD: Icon = Icon {
    name: "shiv-download",
    view: 16.0,
    body: r#"<path d="M8 2.5V10.25M5 7.5L8 10.5L11 7.5M3 13H13" stroke="currentColor" stroke-width="1.35" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
};

/// Compact likes heart icon.
pub(crate) static HEART: Icon = Icon {
    name: "shiv-heart",
    view: 16.0,
    body: r#"<path d="M8 13.25C8 13.25 2.5 9.65 2.5 5.9A2.9 2.9 0 0 1 8 4.45A2.9 2.9 0 0 1 13.5 5.9C13.5 9.65 8 13.25 8 13.25Z" stroke="currentColor" stroke-width="1.3" stroke-linejoin="round" fill="none"/>"#,
};

/// Subtle chevron pointing right on clickable list rows.
pub(crate) static CHEVRON_RIGHT: Icon = Icon {
    name: "shiv-chevron-right",
    view: 16.0,
    body: r#"<path d="M6 3.75L10.25 8L6 12.25" stroke="currentColor" stroke-width="1.45" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
};

/// Refresh / update check circular arrows icon.
pub(crate) static REFRESH: Icon = Icon {
    name: "shiv-refresh",
    view: 16.0,
    body: r#"<path d="M13.25 8A5.25 5.25 0 1 1 11.7 4.25M13.25 2.75V5.5H10.5" stroke="currentColor" stroke-width="1.35" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
};

/// Game folder directory icon.
pub(crate) static FOLDER: Icon = Icon {
    name: "shiv-folder",
    view: 16.0,
    body: r#"<path d="M2.25 4.25A1 1 0 0 1 3.25 3.25H6.35L7.65 4.75H12.75A1 1 0 0 1 13.75 5.75V11.75A1 1 0 0 1 12.75 12.75H3.25A1 1 0 0 1 2.25 11.75Z" stroke="currentColor" stroke-width="1.35" stroke-linejoin="round" fill="none"/>"#,
};

/// Steam profile user silhouette icon.
pub(crate) static USER: Icon = Icon {
    name: "shiv-user",
    view: 16.0,
    body: r#"<circle cx="8" cy="5.5" r="2.35" stroke="currentColor" stroke-width="1.35" fill="none"/><path d="M3.25 13.25C3.75 10.65 5.6 9.5 8 9.5C10.4 9.5 12.25 10.65 12.75 13.25" stroke="currentColor" stroke-width="1.35" stroke-linecap="round" fill="none"/>"#,
};

/// Stacked database discs icon for mod sources.
pub(crate) static DATABASE: Icon = Icon {
    name: "shiv-database",
    view: 16.0,
    body: r#"<ellipse cx="8" cy="4.25" rx="4.75" ry="1.75" stroke="currentColor" stroke-width="1.35" fill="none"/><path d="M3.25 4.25V11.75C3.25 12.72 5.38 13.5 8 13.5C10.62 13.5 12.75 12.72 12.75 11.75V4.25M3.25 8C3.25 8.97 5.38 9.75 8 9.75C10.62 9.75 12.75 8.97 12.75 8" stroke="currentColor" stroke-width="1.35" fill="none"/>"#,
};

/// Alert / warning triangle icon.
pub(crate) static ALERT: Icon = Icon {
    name: "shiv-alert",
    view: 16.0,
    body: r#"<path d="M8 2.5L14 13H2Z" stroke="currentColor" stroke-width="1.35" stroke-linejoin="round" fill="none"/><path d="M8 6.5V9.5" stroke="currentColor" stroke-width="1.4" stroke-linecap="round"/><circle cx="8" cy="11.2" r="0.7" fill="currentColor"/>"#,
};

/// Dismiss cross icon.
pub(crate) static CLOSE: Icon = Icon {
    name: "shiv-close",
    view: 16.0,
    body: r#"<path d="M4 4L12 12M12 4L4 12" stroke="currentColor" stroke-width="1.45" stroke-linecap="round"/>"#,
};

/// Hollow play triangle with clean slash-shield cue for vanilla (unmodded) launch.
pub(crate) static PLAY_VANILLA: Icon = Icon {
    name: "shiv-play-vanilla",
    view: 16.0,
    body: r#"<polygon points="4.75,3.25 12.75,8 4.75,12.75" stroke="currentColor" stroke-width="1.35" stroke-linejoin="round" fill="none"/>"#,
};

/// Deadlock padlock-and-eye emblem for game launch controls.
pub(crate) static DEADLOCK_MARK: Icon = Icon {
    name: "shiv-deadlock-mark",
    view: 24.0,
    body: r#"<path d="M8.5 9.5V6.75A3.5 3.5 0 0 1 15.5 6.75V9.5" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" fill="none"/><rect x="4.5" y="9.5" width="15" height="11.5" rx="2.5" stroke="currentColor" stroke-width="1.9" fill="none"/><path d="M7.5 15.25Q12 11.75 16.5 15.25Q12 18.75 7.5 15.25Z" stroke="currentColor" stroke-width="1.6" stroke-linejoin="round" fill="none"/><circle cx="12" cy="15.25" r="1.4" fill="currentColor"/>"#,
};

/// Checkmark icon.
pub(crate) static CHECK: Icon = Icon {
    name: "shiv-check",
    view: 16.0,
    body: r#"<path d="M3 8.5L6.25 11.75L13 4.5" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
};

/// Pencil edit icon.
pub(crate) static EDIT: Icon = Icon {
    name: "shiv-edit",
    view: 16.0,
    body: r#"<path d="M11.2 2.8a1.3 1.3 0 0 1 1.84 1.84L6.2 11.5L3.25 12.25L4 9.3Z" stroke="currentColor" stroke-width="1.3" stroke-linejoin="round" fill="none"/>"#,
};

/// Share nodes icon.
pub(crate) static SHARE: Icon = Icon {
    name: "shiv-share",
    view: 16.0,
    body: r#"<circle cx="11.75" cy="3.75" r="1.75" stroke="currentColor" stroke-width="1.3" fill="none"/><circle cx="4.25" cy="8" r="1.75" stroke="currentColor" stroke-width="1.3" fill="none"/><circle cx="11.75" cy="12.25" r="1.75" stroke="currentColor" stroke-width="1.3" fill="none"/><path d="M5.75 7.15L10.25 4.6M5.75 8.85L10.25 11.4" stroke="currentColor" stroke-width="1.3" stroke-linecap="round"/>"#,
};

/// Import tray icon.
pub(crate) static IMPORT: Icon = Icon {
    name: "shiv-import",
    view: 16.0,
    body: r#"<path d="M8 2.25V9.75M5.25 7L8 9.75L10.75 7M3 10.75V12.5A1 1 0 0 0 4 13.5H12A1 1 0 0 0 13 12.5V10.75" stroke="currentColor" stroke-width="1.35" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
};

/// Downward chevron for dropdowns and expandable rows.
pub(crate) static CHEVRON_DOWN: Icon = Icon {
    name: "shiv-chevron-down",
    view: 16.0,
    body: r#"<path d="M4 6.25L8 10.25L12 6.25" stroke="currentColor" stroke-width="1.45" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
};

/// Clipboard copy icon.
pub(crate) static COPY: Icon = Icon {
    name: "shiv-copy",
    view: 16.0,
    body: r#"<rect x="5.25" y="5.25" width="7.5" height="8" rx="1.2" stroke="currentColor" stroke-width="1.3" fill="none"/><path d="M10.75 5.25V3.75A1 1 0 0 0 9.75 2.75H3.75A1 1 0 0 0 2.75 3.75V9.75A1 1 0 0 0 3.75 10.75H5.25" stroke="currentColor" stroke-width="1.3" fill="none"/>"#,
};

/// Trash delete icon.
pub(crate) static TRASH: Icon = Icon {
    name: "shiv-trash",
    view: 16.0,
    body: r#"<path d="M3 4.5H13M6 4.5V3H10V4.5M4.5 4.5L5.2 12.8A1 1 0 0 0 6.2 13.7H9.8A1 1 0 0 0 10.8 12.8L11.5 4.5" stroke="currentColor" stroke-width="1.3" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
};

/// Wireframe cube fallback icon for mods without a thumbnail.
pub(crate) static CUBE: Icon = Icon {
    name: "shiv-cube",
    view: 16.0,
    body: r#"<path d="M8 2L13 4.8V11.2L8 14L3 11.2V4.8Z" stroke="currentColor" stroke-width="1.3" stroke-linejoin="round" fill="none"/><path d="M3 4.8L8 7.6L13 4.8M8 7.6V14" stroke="currentColor" stroke-width="1.2" stroke-linejoin="round" fill="none"/>"#,
};

/// Search magnifying glass icon.
pub(crate) static SEARCH: Icon = Icon {
    name: "shiv-search",
    view: 16.0,
    body: r#"<circle cx="7" cy="7" r="4.25" stroke="currentColor" stroke-width="1.35" fill="none"/><path d="M10.2 10.2L13.5 13.5" stroke="currentColor" stroke-width="1.4" stroke-linecap="round"/>"#,
};

/// Category tag icon.
pub(crate) static TAG: Icon = Icon {
    name: "shiv-tag",
    view: 16.0,
    body: r#"<path d="M2.5 8.2V3.5A1 1 0 0 1 3.5 2.5H8.2L13.5 7.8A1 1 0 0 1 13.5 9.2L9.2 13.5A1 1 0 0 1 7.8 13.5Z" stroke="currentColor" stroke-width="1.3" stroke-linejoin="round" fill="none"/><circle cx="5.5" cy="5.5" r="0.9" fill="currentColor"/>"#,
};

/// Filter funnel / bars icon.
pub(crate) static FILTER: Icon = Icon {
    name: "shiv-filter",
    view: 16.0,
    body: r#"<path d="M2.5 4H13.5M4.5 8H11.5M6.5 12H9.5" stroke="currentColor" stroke-width="1.4" stroke-linecap="round"/>"#,
};

/// Outline star icon for favorites.
pub(crate) static STAR: Icon = Icon {
    name: "shiv-star",
    view: 16.0,
    body: r#"<path d="M8 2.25L9.75 5.85L13.75 6.4L10.85 9.2L11.55 13.2L8 11.3L4.45 13.2L5.15 9.2L2.25 6.4L6.25 5.85Z" stroke="currentColor" stroke-width="1.3" stroke-linejoin="round" fill="none"/>"#,
};

/// Filled star icon for active favorites.
pub(crate) static STAR_FILLED: Icon = Icon {
    name: "shiv-star-filled",
    view: 16.0,
    body: r#"<path d="M8 2.25L9.75 5.85L13.75 6.4L10.85 9.2L11.55 13.2L8 11.3L4.45 13.2L5.15 9.2L2.25 6.4L6.25 5.85Z" stroke="currentColor" stroke-width="1.3" stroke-linejoin="round" fill="currentColor"/>"#,
};

/// Compact list rows icon.
pub(crate) static LIST: Icon = Icon {
    name: "shiv-list",
    view: 16.0,
    body: r#"<path d="M3 4.25H13M3 8H13M3 11.75H13" stroke="currentColor" stroke-width="1.4" stroke-linecap="round"/>"#,
};

/// Calendar date icon.
pub(crate) static CALENDAR: Icon = Icon {
    name: "shiv-calendar",
    view: 16.0,
    body: r#"<rect x="2.5" y="3.5" width="11" height="10" rx="1.4" stroke="currentColor" stroke-width="1.3" fill="none"/><path d="M5.5 2V4.5M10.5 2V4.5M2.5 6.75H13.5" stroke="currentColor" stroke-width="1.3" stroke-linecap="round"/>"#,
};

/// Musical note icon for sound mods.
pub(crate) static MUSIC: Icon = Icon {
    name: "shiv-music",
    view: 16.0,
    body: r#"<path d="M6.5 11.75V4L12.75 2.75V10.5" stroke="currentColor" stroke-width="1.3" stroke-linecap="round" stroke-linejoin="round" fill="none"/><circle cx="4.75" cy="11.75" r="1.75" stroke="currentColor" stroke-width="1.3" fill="none"/><circle cx="11" cy="10.5" r="1.75" stroke="currentColor" stroke-width="1.3" fill="none"/>"#,
};

/// Folded map icon for map mods.
pub(crate) static MAP: Icon = Icon {
    name: "shiv-map",
    view: 16.0,
    body: r#"<path d="M2.25 3.75L6 2.5L10 3.75L13.75 2.5V12.25L10 13.5L6 12.25L2.25 13.5Z" stroke="currentColor" stroke-width="1.3" stroke-linejoin="round" fill="none"/><path d="M6 2.5V12.25M10 3.75V13.5" stroke="currentColor" stroke-width="1.2" stroke-linecap="round"/>"#,
};

/// Closed padlock icon for locked load-order positions.
pub(crate) static LOCK: Icon = Icon {
    name: "shiv-lock",
    view: 16.0,
    body: r#"<rect x="3.25" y="7.25" width="9.5" height="6.5" rx="1.4" stroke="currentColor" stroke-width="1.35" fill="none"/><path d="M5.5 7.25V5.25A2.5 2.5 0 0 1 10.5 5.25V7.25" stroke="currentColor" stroke-width="1.35" stroke-linecap="round" fill="none"/>"#,
};

/// Open padlock icon for unlocked load-order positions.
pub(crate) static UNLOCK: Icon = Icon {
    name: "shiv-unlock",
    view: 16.0,
    body: r#"<rect x="3.25" y="7.25" width="9.5" height="6.5" rx="1.4" stroke="currentColor" stroke-width="1.35" fill="none"/><path d="M5.5 7.25V5.25A2.5 2.5 0 0 1 10.2 4.1" stroke="currentColor" stroke-width="1.35" stroke-linecap="round" fill="none"/>"#,
};

/// Six-dot vertical drag grip icon for sortable rows.
pub(crate) static GRIP: Icon = Icon {
    name: "shiv-grip",
    view: 16.0,
    body: r#"<circle cx="5.75" cy="4.25" r="1.05" fill="currentColor"/><circle cx="10.25" cy="4.25" r="1.05" fill="currentColor"/><circle cx="5.75" cy="8" r="1.05" fill="currentColor"/><circle cx="10.25" cy="8" r="1.05" fill="currentColor"/><circle cx="5.75" cy="11.75" r="1.05" fill="currentColor"/><circle cx="10.25" cy="11.75" r="1.05" fill="currentColor"/>"#,
};

/// Chain link icon for linking local/unmanaged mods to `GameBanana`.
pub(crate) static LINK: Icon = Icon {
    name: "shiv-link",
    view: 16.0,
    body: r#"<path d="M6.75 9.25L9.25 6.75M5.5 10.5L4.25 11.75A2.25 2.25 0 0 1 1.07 8.57L3.25 6.39A2.25 2.25 0 0 1 6.43 6.39M10.5 5.5L11.75 4.25A2.25 2.25 0 0 1 14.93 7.43L12.75 9.61A2.25 2.25 0 0 1 9.57 9.61" stroke="currentColor" stroke-width="1.35" stroke-linecap="round" fill="none"/>"#,
};

/// Vertical reorder arrows icon.
pub(crate) static REORDER: Icon = Icon {
    name: "shiv-reorder",
    view: 16.0,
    body: r#"<path d="M5.25 3.25V12.75M2.75 5.75L5.25 3.25L7.75 5.75M10.75 12.75V3.25M8.25 10.25L10.75 12.75L13.25 10.25" stroke="currentColor" stroke-width="1.35" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
};

/// Up-and-down chevron badge icon for Settings popup buttons.
pub(crate) static UPDOWN: Icon = Icon {
    name: "shiv-updown",
    view: 20.0,
    body: r#"<path d="m7 8 3-3 3 3" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"/><path d="m7 12 3 3 3-3" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"/>"#,
};

/// Appearance swatch/circle icon for Settings navigation.
pub(crate) static APPEARANCE: Icon = Icon {
    name: "shiv-settings-appearance",
    view: 20.0,
    body: r#"<circle cx="10" cy="10" r="6.5" fill="none" stroke="currentColor" stroke-width="1.5"/><path d="M10 3.5A6.5 6.5 0 0 1 10 16.5Z" fill="currentColor"/>"#,
};

/// Window layout icon for Settings navigation.
pub(crate) static LAYOUT_NAV: Icon = Icon {
    name: "shiv-settings-layout",
    view: 20.0,
    body: r#"<rect x="3" y="4" width="14" height="12" rx="3" fill="none" stroke="currentColor" stroke-width="1.5"/><path d="M3 8h14" fill="none" stroke="currentColor" stroke-width="1.5"/><path d="M8 8v8" fill="none" stroke="currentColor" stroke-width="1.5"/>"#,
};

/// Sidebar layout glyph for segmented control.
pub(crate) static SIDEBAR_LAYOUT: Icon = Icon {
    name: "shiv-layout-sidebar",
    view: 20.0,
    body: r#"<rect x="3" y="4" width="14" height="12" rx="3" fill="none" stroke="currentColor" stroke-width="1.5"/><path d="M8 4v12" fill="none" stroke="currentColor" stroke-width="1.5"/>"#,
};

/// Top bar layout glyph for segmented control.
pub(crate) static TOPBAR_LAYOUT: Icon = Icon {
    name: "shiv-layout-topbar",
    view: 20.0,
    body: r#"<rect x="3" y="4" width="14" height="12" rx="3" fill="none" stroke="currentColor" stroke-width="1.5"/><path d="M3 8h14" fill="none" stroke="currentColor" stroke-width="1.5"/>"#,
};

/// Plug icon for Settings Integrations navigation.
pub(crate) static PLUG: Icon = Icon {
    name: "shiv-settings-integrations",
    view: 20.0,
    body: r#"<path d="M7.5 3.5V7" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"/><path d="M12.5 3.5V7" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"/><path d="M5.5 7h9v2.5a4.5 4.5 0 0 1-9 0Z" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linejoin="round"/><path d="M10 14v2.5" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"/>"#,
};

/// Download-to-line icon for Settings Updates navigation.
pub(crate) static UPDATE_ARROW: Icon = Icon {
    name: "shiv-settings-updates",
    view: 20.0,
    body: r#"<path d="M10 3.5V12" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"/><path d="m6.5 8.5 3.5 3.5 3.5-3.5" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"/><path d="M4.5 15.5h11" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"/>"#,
};
