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

/// Outer ring and inner quadrants of the Deadlock emblem (`undeadlock-base.svg`, `viewBox 0 0 100 100`).
pub(crate) static DEADLOCK_BASE: Icon = Icon {
    name: "shiv-deadlock-base",
    view: 100.0,
    body: r#"<path d="M16.6703 17.6123C16.6703 17.6123 16.6921 17.9397 16.8231 18.0707C17.2815 18.6165 17.9365 18.8784 17.6963 19.708C17.5653 20.1446 16.4738 20.7777 16.2336 21.3016C13.9196 26.3881 10.9287 31.2126 8.92026 36.43C8.59279 37.3032 7.45758 40.0757 7.30477 40.6869C7.15195 41.4073 7.32659 42.1932 7.26109 42.9355C7.08645 44.4417 5.97307 49.5282 6.27871 50.5542C6.3442 50.8162 6.6935 50.9472 6.75899 51.362C7.28293 55.0949 7.80688 58.5878 8.85477 62.2553C10.1428 66.7742 12.6752 70.9874 15.0548 74.9387C15.7534 76.1176 18.0674 76.8598 17.1069 78.759C17.0414 78.89 15.0766 80.8547 14.9456 80.9202C13.4611 81.6625 12.9808 79.5231 11.8674 78.8682C11.5181 78.6499 11.2125 79.1301 10.8414 78.89C8.4618 77.4492 4.07378 69.11 3.2442 66.3157C1.47589 60.2469 -0.46708 50.1395 0.100526 43.9396C0.166019 43.2629 0.537142 42.9355 0.624466 42.4115C0.733621 41.6911 0.558973 40.8834 0.624466 40.1193C1.25757 33.8104 4.20476 29.357 7.28293 24.0959C8.11251 22.6987 8.68011 21.3016 9.77166 19.9699C10.5576 19.0312 11.9984 17.7214 13.221 17.5686C14.0724 17.4595 14.6618 17.7214 15.2949 17.7651C15.6224 17.7651 16.4301 17.3503 16.6266 17.5904L16.6703 17.6123Z" fill="currentColor"/><path d="M83.2314 87.4338C82.7729 87.8922 80.4807 89.857 79.9567 90.1407C79.5419 90.3591 79.018 90.3809 78.625 90.5774C73.0581 93.328 66.3997 97.5849 60.1997 98.4144C59.5447 98.5018 58.8461 98.349 58.1694 98.4144C57.2961 98.5236 56.2264 99.0694 55.3532 99.1567C54.3708 99.2658 53.2792 99.0912 52.2968 99.1567C51.4673 99.2222 50.3102 99.5933 49.4806 99.6588C46.7081 99.8771 44.3067 98.4799 41.5996 98.3708C40.3334 97.9123 38.7834 97.9342 37.5391 97.5849C37.0151 97.4321 37.2116 96.7335 36.9933 96.3406C36.8841 96.1441 36.5785 95.9913 36.4038 95.6638C36.1637 95.1836 36.0982 93.9611 35.4433 93.8082C35.2905 93.7864 34.2426 94.2885 34.0679 94.4195C33.6531 94.7688 33.6095 95.511 33.5658 95.5765C33.3693 95.773 32.9764 94.8124 32.8017 94.6815C32.1905 94.2449 30.575 93.9829 29.8109 93.5899C29.0468 93.197 27.475 92.4329 26.8419 92.0182C26.2088 91.6034 26.4489 91.4724 25.1391 90.8612C23.6764 90.1844 20.882 88.2415 19.6595 87.15C18.6989 86.2986 18.3933 85.7965 18.2623 84.4649C18.0658 82.3473 18.6553 81.0812 20.6419 80.2734C21.8644 81.3431 23.2398 82.2818 24.506 83.3079C24.9644 83.679 25.3355 84.2247 25.7722 84.5958C29.1778 87.3465 34.1334 89.4422 38.325 90.9048C41.8834 92.1491 46.5553 92.9787 50.2447 93.2625C51.9257 93.3935 53.0391 92.7386 54.6109 92.4984C56.8377 92.1491 59.8067 92.0618 61.968 91.4287C62.2299 91.3414 62.4483 90.9266 62.8194 90.752C63.8891 90.2062 65.6574 89.7915 66.9018 89.2239C70.7659 87.4556 75.0666 85.4036 78.3194 82.7839C79.4328 81.9107 80.3715 81.2121 81.7469 82.1508C82.0307 82.3473 84.2356 84.5522 84.2792 84.7268C84.4539 85.3599 83.7335 85.6219 83.4715 86.1895C83.3187 86.4951 83.4933 87.0627 83.2314 87.3465V87.4338ZM67.7095 90.7957C67.2729 90.3591 65.9194 91.2978 66.4433 91.8217C66.5961 91.9745 67.5567 91.9745 67.7095 91.8217C67.7314 91.778 67.7532 90.8393 67.7095 90.7957ZM61.3349 93.0878C61.3349 93.0878 61.706 93.1533 61.968 93.328C62.1426 93.459 62.2518 93.7428 62.5137 93.8082C64.1074 94.2885 64.7842 92.2146 63.518 92.04C63.1687 91.9963 62.3391 91.9963 62.0116 92.0836C61.706 92.171 61.1166 92.9132 61.3349 93.066V93.0878Z" fill="currentColor"/><path d="M81.9669 10.2395C82.0979 10.3924 81.9014 11.6367 82.0324 12.0951C82.2725 12.9028 83.5169 12.619 82.5127 13.9289C81.9014 14.7366 80.3077 16.2647 79.3035 16.352C78.2993 16.4394 78.0155 15.2387 77.4042 14.9331C77.0113 14.7366 76.662 14.8676 76.2908 14.7803C75.3521 14.4965 72.8197 12.75 71.5317 12.1388C69.4141 11.1128 67.1655 9.82477 64.9824 9.01704C60.1141 7.20513 53.8486 6.50656 48.7183 6.13544C46.4697 5.98263 46.0549 6.87767 44.3084 7.1178C38.4359 7.92553 35.576 8.73325 30.2929 11.462C27.5422 12.881 25.3809 13.9289 22.5647 15.2169C22.1281 15.4133 20.0542 17.0288 19.7485 16.614C19.7267 16.5703 19.7485 16.1337 19.6176 15.8499C19.2683 15.1732 17.5 14.1472 17.4345 13.4268C17.369 12.7719 18.4605 11.8113 18.9845 11.3966C23.438 7.83821 30.9478 3.34116 36.4929 2.14049C36.9295 2.05317 37.3443 2.14049 37.6936 2.075C40.4443 1.50741 44.1774 0.503214 46.8626 0.284911C49.0894 0.110268 51.5127 0.394062 53.7831 0.284911C54.307 0.284911 54.7218 -0.0207142 55.3112 0.00111618C56.4246 0.0447768 57.669 0.808839 58.6732 0.983481C62.7993 1.72571 65.9429 3.0137 69.8944 4.30169C70.9422 4.65098 72.4049 4.76013 73.3437 5.17491C76.3563 6.48473 78.9106 8.03468 81.443 10.0867C81.574 10.1959 81.8359 10.1741 81.9014 10.2395H81.9669Z" fill="currentColor"/><path d="M87.5549 16.3725C87.9697 17.2021 88.6902 17.9661 89.0831 18.7957C89.6071 19.909 91.3972 23.511 91.6373 24.3843C91.7902 24.9518 91.5064 26.5018 92.3359 26.7419C93.3183 27.0257 93.3838 26.4145 94.3444 27.5497C95.8071 29.2743 97.4662 34.8192 98.012 37.155C98.9289 41.2591 100.457 48.6378 99.8676 52.6545C99.8021 53.0911 99.1909 57.2389 99.0817 58.767C99.0381 59.5529 99.2564 60.9064 99.0817 61.5613C98.9507 62.0634 97.0514 62.2381 96.6803 62.9803C96.2 63.919 97.0078 66.364 96.8113 67.6956C96.7458 68.1104 96.069 69.5294 95.8507 70.0533C95.0211 71.9307 93.2528 75.1398 91.9648 76.6242C91.419 77.2573 90.7859 77.6939 90.3275 78.2833C89.9127 78.8291 89.2141 80.5319 88.5373 80.5974C87.9261 80.641 87.5549 80.1608 87.0092 80.0734C85.6993 79.877 84.7606 80.8593 83.931 79.5713C83.6254 79.0692 84.8261 77.8686 85.1317 77.1918C85.9176 75.4891 86.4416 73.4152 87.3366 71.7342C87.7733 70.9047 90.3493 67.6738 90.4148 67.4118C90.524 67.0407 90.4148 66.6041 90.4803 66.2112C90.8951 64.4429 91.5718 62.3035 92.0303 60.3606C92.5324 58.2213 93.362 56.453 93.5148 54.1827C93.6021 52.9383 93.5803 51.3229 93.5148 50.0786C93.4057 47.6991 92.9254 45.5597 92.7289 43.202C92.6634 42.3943 92.8162 41.4774 92.7289 40.6479C92.3359 37.1332 89.1704 30.5186 87.3366 27.4187C86.4852 25.956 84.4549 23.9258 84.1057 22.485C83.9965 22.0921 84.1056 21.6555 84.0183 21.3062C83.8218 20.5858 82.7739 20.7823 83.0359 18.9703C83.2106 17.7042 84.8916 17.2021 85.5683 16.1542C86.1796 15.8486 86.9873 16.0451 87.5549 16.3289V16.3725Z" fill="currentColor"/><path d="M63.3663 66.0554C63.4754 66.1864 63.1916 67.1906 63.4754 67.6054C63.6064 67.8018 64.043 67.8892 64.2613 68.1075C66.0078 69.6574 68.5184 72.5172 70.5923 73.5214C71.2909 73.8488 72.4043 73.958 72.9501 74.4819C73.4522 74.984 73.4958 76.0101 73.9543 76.534C74.1726 76.7959 74.762 76.9051 74.8494 77.1671C75.0895 77.9311 74.6311 77.7128 74.3691 77.9311C70.3304 81.2057 65.986 83.9563 60.9212 85.3971C58.7817 86.0083 55.5071 86.7724 53.3022 86.9689C50.8353 87.1872 51.8176 86.8816 51.9268 85.3316C52.036 83.5852 51.774 81.6859 51.9268 79.9613C52.0141 78.6515 52.5599 77.2762 52.4289 75.9009C52.2543 73.9362 52.3634 73.1721 52.4289 71.3165C52.4508 70.6398 52.2761 67.2343 52.4289 67.1033C52.6036 66.9505 54.1536 66.885 54.5465 66.7977C55.5944 66.5575 57.0353 66.0991 58.0395 65.7061C58.5198 65.5097 59.3712 64.8984 59.7423 64.8329C60.4409 64.7238 61.6634 66.5139 62.5149 66.5139C62.755 66.5139 63.3226 65.9681 63.4099 66.0773L63.3663 66.0554Z" fill="currentColor"/><path d="M41.731 66.0107C42.4077 66.6874 44.8746 66.6438 45.857 67.124C46.5993 67.4952 46.2063 68.5648 46.2718 69.2634C46.5993 72.5161 47.5599 77.1878 47.2979 80.2222C47.1669 81.6849 47.8655 83.5405 47.7563 84.763C47.7345 85.0686 47.4289 85.5052 47.3415 85.8763C47.276 86.1819 47.3415 86.9242 47.2979 86.9678C47.0577 87.2298 44.9183 86.5312 44.3725 86.7059C37.2993 85.0904 30.8591 83.0165 25.6197 77.9082C25.2267 77.5371 24.0042 77.2097 24.8556 76.3801C25.3141 75.9435 26.2528 75.4196 26.7549 74.983C29.9422 72.2323 33.1732 69.5036 36.4479 66.8184C37.1028 66.2945 37.845 65.072 38.7401 65.0283C39.1331 65.0283 39.9408 65.4649 40.1155 65.2903C40.2246 65.1811 40.2246 64.3734 40.7704 64.5481C41.3162 64.7009 41.5127 65.8361 41.7091 66.0325L41.731 66.0107ZM32.7803 79.5673C32.7803 79.5673 33.7408 79.873 33.9155 79.8293C34.7887 79.5892 34.0901 78.061 33.1732 78.3012C32.7584 78.4103 32.6711 79.4582 32.8021 79.5673H32.7803Z" fill="currentColor"/><path d="M46.5328 30.8445C46.2054 31.1719 44.9173 31.0409 44.437 31.1501C43.2363 31.4339 41.6427 32.067 40.442 32.5036C39.8307 32.7219 39.2849 33.3331 38.5645 33.1148C38.2589 33.0275 37.6039 32.1543 37.2546 31.8705C34.4603 29.4255 30.9891 27.0242 28.4349 24.3609C28.1948 24.0989 28.1074 23.7278 27.8236 23.4658C27.0595 22.7673 25.7715 22.8764 25.4441 21.5229C25.1821 20.4969 25.5532 20.8244 25.8807 20.5406C32.2772 15.3886 38.2152 13.0528 46.4237 12.245C46.6856 12.2232 46.9913 11.9612 47.1877 12.0049C47.7553 12.1141 47.6244 13.6422 47.5807 14.1661C47.2314 18.9906 47.0349 24.0771 46.5765 28.9671C46.5328 29.3818 46.642 30.7572 46.5765 30.8663L46.5328 30.8445Z" fill="currentColor"/><path d="M63.1254 14.5503C63.4529 14.2228 65.5268 15.6418 66.0071 15.8819C68.867 17.3227 70.7226 18.96 73.2332 20.379C73.9536 20.7719 74.8487 20.4445 74.2374 21.6888C74.0409 22.1036 72.9712 22.431 72.7092 22.955C72.3381 22.693 73.0804 21.9508 72.8402 21.667C72.8402 21.667 72.229 21.4923 72.2071 21.4923C71.5522 21.4705 68.9106 23.4134 70.024 24.112C70.155 24.1993 71.3994 24.2866 70.7881 24.745C70.7444 24.7669 70.417 24.7669 70.155 24.9852C69.5219 25.4873 69.6747 25.8802 69.4128 26.295C69.1945 26.6006 68.6487 26.4915 68.2557 26.6661C67.055 27.2119 66.4001 28.6308 64.9374 29.2203C64.5226 29.3731 63.824 29.2203 63.6712 29.7442C63.5839 30.0935 63.7367 30.5519 63.5402 30.8794C63.4092 31.054 62.4487 31.5561 62.143 31.7744C61.7937 32.0145 61.0733 33.0406 60.593 32.6476C60.5494 32.6258 61.1606 31.9272 60.4621 31.6216C59.8944 31.3815 59.9599 32.4948 59.829 32.6258C59.5888 32.8878 56.6416 31.6653 56.0085 31.4688C55.2881 31.2505 53.5853 31.0977 53.1923 30.7266C52.7339 30.2899 52.9958 29.1329 52.9303 28.4344C52.4937 23.8718 51.9261 19.2438 51.6423 14.6594C51.6423 14.2447 51.555 12.0616 51.6423 11.9743C51.817 11.7997 52.5156 12.1926 52.7994 12.2144C54.3712 12.3672 55.7466 12.4764 57.3184 12.8039C58.0606 12.9567 62.8635 14.1792 62.8635 14.6594C62.8635 14.7468 61.6628 15.9693 62.7325 16.3185C63.824 16.6678 63.0381 14.6158 63.1254 14.5284V14.5503Z" fill="currentColor"/><path d="M87.3591 50.9965C87.5774 51.193 87.1189 52.481 87.0971 52.8958C87.0534 53.4197 87.0316 54.4676 87.0971 54.926C87.1189 55.1661 87.4682 55.0133 87.5556 55.1006C88.2105 55.7119 87.2499 56.4759 86.9661 57.0872C85.5908 60.2089 84.8922 64.0729 83.4732 67.2383C82.5563 67.6094 82.0323 68.7664 81.7049 69.6615C81.1372 70.2509 79.3908 73.8092 78.8232 73.8311C78.7358 73.8311 77.8189 73.5909 77.6443 73.5254C75.5704 72.674 72.7978 68.8974 71.2915 67.1291C70.2218 65.8848 70.3309 66.2123 69.6541 64.706C68.7372 62.6976 67.8203 63.418 67.0126 62.6321C66.9034 62.5229 66.8816 62.2173 66.7288 62.0427C66.4887 61.7807 65.9429 61.3878 65.8119 61.1695C65.3753 60.3399 65.8556 60.4709 66.3358 60.1434C68.388 58.7026 70.3091 57.1527 72.3394 55.6901C73.3654 54.9478 77.0549 52.0226 77.8626 51.7606C79.4781 51.2367 81.6394 51.2148 83.4513 51.062C83.7133 51.062 84.7175 50.9747 84.9795 50.9529C85.3725 50.9529 87.3154 50.8656 87.4027 50.9529L87.3591 50.9965Z" fill="currentColor"/><path d="M22.0399 73.6791C22.0399 73.6791 21.1448 73.7446 21.0793 73.6791C21.0139 73.6136 21.0357 73.3735 20.9265 73.2207C17.1061 67.8504 13.3512 62.3273 12.6526 55.4726C12.5434 54.3374 12.8927 53.4642 12.9146 52.6783C12.9146 52.2854 12.5216 52.1544 12.4343 51.8924C11.9758 50.4735 13.0237 51.2594 13.7878 51.303C15.4033 51.4122 20.0096 51.2594 21.1448 51.8488C21.8216 52.1981 22.8258 53.3332 23.4808 53.3332C23.7864 53.3332 24.1357 52.8748 24.354 53.5079C24.4632 53.8353 24.3103 54.1191 24.6378 54.5121C24.9216 54.8614 25.8603 55.298 26.3188 55.6473C26.8646 56.0839 29.266 58.2014 29.6371 58.2232C30.685 58.2669 30.0737 57.8958 31.2963 58.5725C31.6237 58.7472 32.1695 58.7253 32.2786 59.1183C32.366 59.4021 32.2787 59.7732 32.3442 60.0788C32.5843 60.952 33.7195 60.4499 32.3223 62.1527C30.9251 63.8773 29.135 65.3836 27.716 66.999C25.904 69.0293 24.1357 71.0813 22.3456 73.1115C22.1491 73.3298 22.1491 73.6573 22.0617 73.7228L22.0399 73.6791Z" fill="currentColor"/><path d="M77.6666 24.2323C77.7976 24.3633 77.5574 26.4153 77.6666 26.5245C78.0159 26.8738 78.78 25.9351 79.0638 26.0224C81.1377 28.9476 83.0589 31.8729 84.4342 35.1911C85.1546 36.9157 85.8532 38.9241 86.2899 40.736C86.7046 42.5479 86.8356 44.3817 87.2504 46.1718C87.4251 46.3464 87.0976 46.6084 86.9666 46.652C86.5518 46.783 84.98 46.7175 84.4342 46.6739C83.9976 46.652 83.6265 46.4119 83.1898 46.3901C82.2074 46.3246 78.8891 46.5429 78.3215 45.9098C77.8849 45.4077 78.1469 44.6655 77.0335 44.6218C76.575 44.6218 76.2476 44.9929 75.8983 44.7746L65.9434 37.1122C66.9258 35.977 68.0173 34.9073 68.9997 33.794C71.1828 31.3053 73.4314 28.8821 75.6363 26.3935C75.8765 26.1097 77.2518 23.7738 77.6666 24.2105V24.2323ZM73.2349 31.4145C72.9511 31.48 72.056 32.0912 72.056 32.2658C72.056 32.637 73.4096 33.2919 73.9553 33.1391C74.5666 32.9862 74.7412 31.0652 73.2349 31.3926V31.4145Z" fill="currentColor"/><path d="M12.3694 46.6749C12.1729 46.4784 13.0243 42.7018 12.937 42.0032C14.5525 36.1308 16.9321 29.9965 21.0363 25.3685C21.2546 25.1283 21.8877 24.3861 22.1933 24.4953C22.3898 24.5607 23.3067 26.0889 23.5905 26.4163C25.7954 28.9486 28.2405 31.2627 30.4891 33.795C30.9912 34.3626 31.5152 35.2794 32.0173 35.847C32.4757 36.3491 33.5018 36.6548 33.2835 37.3533C33.1961 37.6808 32.3447 37.8991 32.0173 38.1392C28.5025 40.6279 25.1842 43.4222 21.6257 45.8453C19.6391 46.2819 17.587 46.2383 15.5785 46.4129C15.3166 46.4129 15.0546 46.6312 14.7926 46.653C14.3997 46.6749 12.4567 46.7404 12.3694 46.653V46.6749ZM14.4215 42.3525C14.0285 42.7236 14.7053 44.1862 15.3384 44.3609C15.9497 44.5355 16.8447 43.7714 16.9539 43.182C17.063 42.5926 15.8405 42.0032 15.3166 42.0687C15.2074 42.0687 14.4651 42.3088 14.4433 42.3525H14.4215Z" fill="currentColor"/><path d="M35.0737 56.1028C35.0737 56.1028 35.0737 56.6485 34.9427 56.8669C34.6808 57.2816 34.5934 56.9323 34.3751 56.9105C34.135 56.9105 33.5674 56.8887 33.5237 56.8669C33.3927 56.7795 33.5237 55.95 33.9167 55.8408C34.0695 55.7972 35.0082 56.0591 35.0519 56.1028H35.0737Z" fill="currentColor"/>"#,
};

/// Central blinking eye of the Deadlock emblem (`undeadlock-eye.svg`, `viewBox 0 0 100 100`).
pub(crate) static DEADLOCK_EYE: Icon = Icon {
    name: "shiv-deadlock-eye",
    view: 100.0,
    body: r#"<path d="M38.6765 52.5027C38.1526 51.8478 38.0216 48.2458 38.1089 47.3071C38.9385 38.2039 51.142 33.7068 57.3857 40.5397C60.7695 44.2509 61.4899 47.5254 60.3329 52.4154C60.2674 52.6992 60.3765 53.0703 60.2892 53.3978C60.2019 53.7252 59.547 54.1182 59.3068 54.4456C58.4554 55.6026 57.8005 56.6942 56.6434 57.6329C54.3949 59.4229 52.5392 59.7941 49.7667 59.925C49.461 59.925 49.1772 60.2088 48.7406 60.187C45.6843 59.9469 41.0998 57.4364 39.7244 54.6421C39.4406 54.0745 39.5061 53.0267 39.3096 52.7647C39.1786 52.5682 38.7857 52.59 38.6984 52.4809L38.6765 52.5027ZM47.9547 38.2475L47.3216 38.8806L47.8237 39.3827L48.4568 38.7496L47.9547 38.2475ZM51.8625 42.8974C51.7096 42.7446 49.6357 42.3516 49.2209 42.3298C47.2343 42.177 44.6582 44.1417 43.8505 45.91C43.1955 47.3071 42.9991 49.5775 43.5885 51.0183C44.0688 52.1971 44.7892 51.8697 44.9857 52.0443C45.0512 52.1098 44.8984 52.721 45.2477 53.1795C46.5794 55.0132 49.9195 55.2097 51.8843 54.4456C54.3949 53.4633 56.0103 50.4943 55.7047 47.831C55.6392 47.1761 55.0279 45.3205 54.4385 45.0149C53.7836 44.6875 52.823 44.491 52.1899 43.8361C51.9934 43.6396 52.0153 43.072 51.8406 42.8974H51.8625ZM57.0146 46.674C56.6216 47.067 57.7787 47.7655 57.7787 47.067C57.7787 46.9142 57.1674 46.543 57.0146 46.674ZM57.5167 47.7001C57.0146 47.1761 56.0758 48.5514 56.4906 48.9662C56.5343 49.0099 57.473 49.0099 57.5167 48.9662C57.5604 48.9226 57.5604 47.7437 57.5167 47.6782V47.7001Z" fill="currentColor"/>"#,
};

/// Renders the layered Deadlock emblem with an optional vertical blink scale on the central eye.
pub(crate) fn deadlock_mark(color: rune::Color, size: f32, eye_scale_y: f32) -> El {
    let mut eye = icon(&DEADLOCK_EYE, size).color(color).absolute(0.0, 0.0);
    if (eye_scale_y - 1.0).abs() > f32::EPSILON {
        eye = eye.scale_xy(1.0, eye_scale_y);
    }
    el().size(size, size)
        .child(icon(&DEADLOCK_BASE, size).color(color).absolute(0.0, 0.0))
        .child(eye)
}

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

/// Pin window always-on-top icon.
pub(crate) static PIN: Icon = Icon {
    name: "shiv-pin",
    view: 16.0,
    body: r#"<path d="M5.5 2.5h5M6 2.5v3.8L4.2 8.8v1.2h7.6V8.8L10 6.3V2.5M8 10v4" fill="none" stroke="currentColor" stroke-width="1.35" stroke-linecap="round" stroke-linejoin="round"/>"#,
};

/// Magnifying glass zoom-in icon.
pub(crate) static ZOOM_IN: Icon = Icon {
    name: "shiv-zoom-in",
    view: 16.0,
    body: r#"<circle cx="7" cy="7" r="4.5" fill="none" stroke="currentColor" stroke-width="1.35"/><path d="M10.4 10.4 13.5 13.5M7 5v4M5 7h4" fill="none" stroke="currentColor" stroke-width="1.35" stroke-linecap="round"/>"#,
};

/// Magnifying glass zoom-out icon.
pub(crate) static ZOOM_OUT: Icon = Icon {
    name: "shiv-zoom-out",
    view: 16.0,
    body: r#"<circle cx="7" cy="7" r="4.5" fill="none" stroke="currentColor" stroke-width="1.35"/><path d="M10.4 10.4 13.5 13.5M5 7h4" fill="none" stroke="currentColor" stroke-width="1.35" stroke-linecap="round"/>"#,
};

/// Console terminal prompt icon.
pub(crate) static TERMINAL: Icon = Icon {
    name: "shiv-terminal",
    view: 16.0,
    body: r#"<rect x="2" y="3" width="12" height="10" rx="1.6" fill="none" stroke="currentColor" stroke-width="1.3"/><path d="M4.75 6.25 6.75 8l-2 1.75M8.25 10h3" fill="none" stroke="currentColor" stroke-width="1.3" stroke-linecap="round" stroke-linejoin="round"/>"#,
};

/// Clipboard paste icon.
pub(crate) static CLIPBOARD_PASTE: Icon = Icon {
    name: "shiv-clipboard-paste",
    view: 16.0,
    body: r#"<rect x="5.75" y="2" width="4.5" height="2.5" rx="0.8" fill="none" stroke="currentColor" stroke-width="1.3"/><path d="M5.75 3.25H4a1 1 0 0 0-1 1v8.75a1 1 0 0 0 1 1h8a1 1 0 0 0 1-1V4.25a1 1 0 0 0-1-1h-1.75" fill="none" stroke="currentColor" stroke-width="1.3" stroke-linecap="round"/><path d="M6 8.25h4M8 6.25v4" fill="none" stroke="currentColor" stroke-width="1.3" stroke-linecap="round"/>"#,
};

/// Plus icon.
pub(crate) static PLUS: Icon = Icon {
    name: "shiv-plus",
    view: 16.0,
    body: r#"<path d="M8 3.25v9.5M3.25 8h9.5" fill="none" stroke="currentColor" stroke-width="1.45" stroke-linecap="round"/>"#,
};

/// Circle-close / clear-active icon.
pub(crate) static X_CIRCLE: Icon = Icon {
    name: "shiv-x-circle",
    view: 16.0,
    body: r#"<circle cx="8" cy="8" r="5.75" fill="none" stroke="currentColor" stroke-width="1.3"/><path d="m6 6 4 4m0-4-4 4" fill="none" stroke="currentColor" stroke-width="1.3" stroke-linecap="round"/>"#,
};

/// Rocket launch-arguments icon.
pub(crate) static ROCKET: Icon = Icon {
    name: "shiv-rocket",
    view: 16.0,
    body: r#"<path d="M9.75 2.25c2.25 0 4 1.75 4 4-1.35 2.75-3.4 4.8-6.15 6.15-1.25-.4-2.6-1.75-3-3C5.95 6.65 8 4.6 9.75 2.25Z" fill="none" stroke="currentColor" stroke-width="1.25" stroke-linejoin="round"/><circle cx="10.25" cy="5.75" r="1" fill="currentColor"/><path d="M6.25 6.25 3.25 7.25l1.5 2M9.75 9.75l-1 3-2-1.5M3 13l1.75-1.75" fill="none" stroke="currentColor" stroke-width="1.25" stroke-linecap="round" stroke-linejoin="round"/>"#,
};

/// Floppy save icon.
pub(crate) static SAVE: Icon = Icon {
    name: "shiv-save",
    view: 16.0,
    body: r#"<path d="M3 2.5h8l2.5 2.5v8.5a1 1 0 0 1-1 1h-9a1 1 0 0 1-1-1v-10a1 1 0 0 1 1-1Z" fill="none" stroke="currentColor" stroke-width="1.3" stroke-linejoin="round"/><path d="M5.5 2.5v3.25h4.5V2.5M5 13.5V9.25h6v4.25" fill="none" stroke="currentColor" stroke-width="1.2" stroke-linejoin="round"/>"#,
};

/// Lightning performance preset icon.
pub(crate) static ZAP: Icon = Icon {
    name: "shiv-zap",
    view: 16.0,
    body: r#"<path d="M9 1.75 3.5 9h4.25L7 14.25 12.5 7H8.25L9 1.75Z" fill="none" stroke="currentColor" stroke-width="1.3" stroke-linejoin="round"/>"#,
};

/// Globe network preset icon.
pub(crate) static GLOBE: Icon = Icon {
    name: "shiv-globe",
    view: 16.0,
    body: r#"<circle cx="8" cy="8" r="5.75" fill="none" stroke="currentColor" stroke-width="1.25"/><ellipse cx="8" cy="8" rx="2.6" ry="5.75" fill="none" stroke="currentColor" stroke-width="1.15"/><path d="M2.5 8h11" fill="none" stroke="currentColor" stroke-width="1.15"/>"#,
};

/// Users matchmaking preset icon.
pub(crate) static USERS: Icon = Icon {
    name: "shiv-users",
    view: 16.0,
    body: r#"<circle cx="6.25" cy="5.5" r="2.25" fill="none" stroke="currentColor" stroke-width="1.25"/><path d="M2.5 13c0-2 1.65-3.25 3.75-3.25S10 11 10 13" fill="none" stroke="currentColor" stroke-width="1.25" stroke-linecap="round"/><path d="M10.75 3.75a2 2 0 0 1 0 3.75M11.5 9.75c1.25.4 2.25 1.4 2.25 3.25" fill="none" stroke="currentColor" stroke-width="1.25" stroke-linecap="round"/>"#,
};

/// Mouse cursor sensitivity icon.
pub(crate) static MOUSE_POINTER: Icon = Icon {
    name: "shiv-mouse-pointer",
    view: 16.0,
    body: r#"<path d="m3.25 2.5 4 10.5 1.65-3.65L12.55 7.7 3.25 2.5Z" fill="none" stroke="currentColor" stroke-width="1.3" stroke-linejoin="round"/><path d="m8.9 9.35 3.35 3.35" fill="none" stroke="currentColor" stroke-width="1.3" stroke-linecap="round"/>"#,
};
