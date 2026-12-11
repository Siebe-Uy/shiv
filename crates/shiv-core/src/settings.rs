//! Persistent application settings stored in `<settings>/shiv/settings.json`.

use std::collections::BTreeSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::fs_util;
use crate::steam_user::{TrackerSite, parse_account_id};

const MAX_SETTINGS_BYTES: u64 = 64 * 1024;

/// Which main navigation screen Shiv opens on at startup.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum StartupScreen {
    #[default]
    Browse,
    Installed,
    Crosshair,
    Complock,
    Performance,
    #[serde(alias = "config")]
    // Note: keep wire name `performance` for `settings.json` compatibility.
    Repair,
    Profiles,
    Activity,
}

impl StartupScreen {
    pub const ALL: [Self; 8] = [
        Self::Browse,
        Self::Installed,
        Self::Crosshair,
        Self::Complock,
        Self::Performance,
        Self::Repair,
        Self::Profiles,
        Self::Activity,
    ];

    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Browse => "Browse",
            Self::Installed => "Installed",
            Self::Crosshair => "Crosshair",
            Self::Complock => "CompLock",
            Self::Performance => "Config",
            Self::Repair => "Repair",
            Self::Profiles => "Profiles",
            Self::Activity => "Activity",
        }
    }
}

/// Where Shiv places primary navigation and launch controls.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum NavLayout {
    #[default]
    Sidebar,
    TopBar,
}

impl NavLayout {
    pub const ALL: [Self; 2] = [Self::Sidebar, Self::TopBar];

    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Sidebar => "Sidebar",
            Self::TopBar => "Top bar",
        }
    }
}

/// Optional sidebar sections and panels that the user can hide.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
#[allow(
    clippy::struct_excessive_bools,
    reason = "persisted visibility switches map one-to-one with UI toggles"
)]
pub struct HiddenSections {
    pub crosshair: bool,
    pub complock: bool,
    pub performance: bool,
    pub repair: bool,
    pub profiles: bool,
    pub activity: bool,
    pub tracker_links: bool,
}

/// Steam tracker link preferences.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
#[allow(
    clippy::struct_excessive_bools,
    reason = "persisted per-site visibility switches map one-to-one with UI toggles"
)]
pub struct TrackerPreferences {
    /// Manual account id override (`SteamID3` string); `None` uses the detected Steam account.
    pub player_id_override: Option<String>,
    pub hide_deadlocklabs: bool,
    pub hide_deadchaps: bool,
    pub hide_statlocker: bool,
    pub hide_deadlock_api: bool,
}

impl TrackerPreferences {
    #[must_use]
    pub const fn is_site_visible(&self, site: TrackerSite) -> bool {
        match site {
            TrackerSite::DeadlockLabs => !self.hide_deadlocklabs,
            TrackerSite::Deadchaps => !self.hide_deadchaps,
            TrackerSite::Statlocker => !self.hide_statlocker,
            TrackerSite::DeadlockApi => !self.hide_deadlock_api,
        }
    }

    pub fn set_site_visible(&mut self, site: TrackerSite, visible: bool) {
        let hidden = !visible;
        match site {
            TrackerSite::DeadlockLabs => self.hide_deadlocklabs = hidden,
            TrackerSite::Deadchaps => self.hide_deadchaps = hidden,
            TrackerSite::Statlocker => self.hide_statlocker = hidden,
            TrackerSite::DeadlockApi => self.hide_deadlock_api = hidden,
        }
    }
}

const fn default_true() -> bool {
    true
}

/// Hero portrait artwork style shown in Discord Rich Presence.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum HeroPortraitStyle {
    #[default]
    Normal,
    Gloat,
    Critical,
    Icon,
    FullBody,
}

impl HeroPortraitStyle {
    pub const ALL: [Self; 5] = [
        Self::Normal,
        Self::Gloat,
        Self::Critical,
        Self::Icon,
        Self::FullBody,
    ];

    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Normal => "Normal",
            Self::Gloat => "Gloat",
            Self::Critical => "Critical",
            Self::Icon => "Icon",
            Self::FullBody => "Full Body",
        }
    }
}

/// Discord Rich Presence preferences for Deadlock gameplay.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DiscordRpcSettings {
    pub enabled: bool,
    #[serde(default = "default_true")]
    pub show_hero_image: bool,
    pub show_match_timer: bool,
    pub hero_portrait_style: HeroPortraitStyle,
    /// Optional tracker profile button shown on the Discord presence card.
    pub profile_button_site: Option<TrackerSite>,
}

impl Default for DiscordRpcSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            show_hero_image: default_true(),
            show_match_timer: false,
            hero_portrait_style: HeroPortraitStyle::default(),
            profile_button_site: None,
        }
    }
}

/// Persisted UI collapse state for CompLock Studio previews and option groups.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct CompLockPreferences {
    pub collapsed_previews: BTreeSet<String>,
    pub hud_gallery_collapsed: bool,
    pub collapsed_groups: BTreeSet<String>,
}

/// Top-level application preferences saved in `settings.json`.
#[allow(
    clippy::struct_excessive_bools,
    reason = "independent persisted user preferences"
)]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppSettings {
    pub startup_screen: StartupScreen,
    pub nav_layout: NavLayout,
    pub hidden: HiddenSections,
    pub tracker: TrackerPreferences,
    pub complock: CompLockPreferences,
    pub show_nsfw_by_default: bool,
    pub game_path_override: Option<String>,
    #[serde(default = "default_true")]
    pub auto_check_updates: bool,
    pub auto_fix_mods: bool,
    pub close_on_launch: bool,
    pub dismissed_update_tag: Option<String>,
    pub last_seen_version: Option<String>,
    pub favorite_mods: BTreeSet<String>,
    pub discord_rpc: DiscordRpcSettings,
    pub steam_launch_options: String,
    pub steam_launch_options_managed: bool,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            startup_screen: StartupScreen::default(),
            nav_layout: NavLayout::default(),
            hidden: HiddenSections::default(),
            tracker: TrackerPreferences::default(),
            complock: CompLockPreferences::default(),
            show_nsfw_by_default: false,
            game_path_override: None,
            auto_check_updates: default_true(),
            auto_fix_mods: false,
            close_on_launch: false,
            dismissed_update_tag: None,
            last_seen_version: None,
            favorite_mods: BTreeSet::new(),
            discord_rpc: DiscordRpcSettings::default(),
            steam_launch_options: String::new(),
            steam_launch_options_managed: false,
        }
    }
}

impl AppSettings {
    /// True when `screen` is visible in the sidebar (`Browse` and `Installed`
    /// cannot be hidden).
    #[must_use]
    pub const fn is_screen_visible(&self, screen: StartupScreen) -> bool {
        match screen {
            StartupScreen::Browse | StartupScreen::Installed => true,
            StartupScreen::Crosshair => !self.hidden.crosshair,
            StartupScreen::Complock => !self.hidden.complock,
            StartupScreen::Performance => !self.hidden.performance,
            StartupScreen::Repair => !self.hidden.repair,
            // Profiles use symlinks on Unix and NTFS junctions on Windows.
            StartupScreen::Profiles => crate::profiles::supported() && !self.hidden.profiles,
            StartupScreen::Activity => !self.hidden.activity,
        }
    }

    /// Startup screen after falling back to `Browse` if the configured screen
    /// is currently hidden.
    #[must_use]
    pub const fn effective_startup_screen(&self) -> StartupScreen {
        if self.is_screen_visible(self.startup_screen) {
            self.startup_screen
        } else {
            StartupScreen::Browse
        }
    }

    /// Visible sections offered in the startup dropdown.
    #[must_use]
    pub fn visible_startup_screens(&self) -> Vec<StartupScreen> {
        StartupScreen::ALL
            .into_iter()
            .filter(|&screen| self.is_screen_visible(screen))
            .collect()
    }

    /// Active 32-bit Steam account id: valid manual override first, else `detected`.
    #[must_use]
    pub fn resolved_account_id(&self, detected: Option<u32>) -> Option<u32> {
        self.tracker
            .player_id_override
            .as_deref()
            .and_then(parse_account_id)
            .or(detected)
    }

    /// Enabled tracker sites, or empty when the tracker links panel is hidden.
    #[must_use]
    pub fn visible_trackers(&self) -> Vec<TrackerSite> {
        if self.hidden.tracker_links {
            return Vec::new();
        }
        TrackerSite::ALL
            .into_iter()
            .filter(|&site| self.tracker.is_site_visible(site))
            .collect()
    }
}

/// Default location of `settings.json` inside Shiv's config folder.
#[must_use]
pub fn default_path() -> Option<PathBuf> {
    crate::settings_dir().map(|dir| dir.join("settings.json"))
}

/// Load settings from `path`, falling back to defaults when missing, oversized,
/// or malformed.
#[must_use]
pub fn load_from(path: &Path) -> AppSettings {
    let Ok(meta) = fs::metadata(path) else {
        return AppSettings::default();
    };
    if !meta.is_file() || meta.len() > MAX_SETTINGS_BYTES {
        return AppSettings::default();
    }
    let Ok(bytes) = fs::read(path) else {
        return AppSettings::default();
    };
    serde_json::from_slice::<AppSettings>(&bytes).unwrap_or_default()
}

/// Persist `settings` atomically to `path`, creating parent directories.
///
/// # Errors
///
/// Returns any serialization or filesystem error encountered while writing.
pub fn save_to(path: &Path, settings: &AppSettings) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let json = serde_json::to_vec_pretty(settings).map_err(io::Error::other)?;
    fs_util::write_atomic(path, &json)
}

/// Load settings from [`default_path`], or return defaults if unavailable.
#[must_use]
pub fn load() -> AppSettings {
    default_path().map_or_else(AppSettings::default, |path| load_from(&path))
}

/// Save settings to [`default_path`].
///
/// # Errors
///
/// Returns [`io::ErrorKind::NotFound`] when no config directory exists, or any
/// I/O error from [`save_to`].
pub fn save(settings: &AppSettings) -> io::Result<()> {
    let Some(path) = default_path() else {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            "no settings directory available",
        ));
    };
    save_to(&path, settings)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_preserves_every_field_including_booleans() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nested").join("settings.json");

        let custom = AppSettings {
            startup_screen: StartupScreen::Performance,
            nav_layout: NavLayout::TopBar,
            hidden: HiddenSections {
                crosshair: true,
                complock: false,
                performance: false,
                repair: true,
                profiles: false,
                activity: true,
                tracker_links: true,
            },
            tracker: TrackerPreferences {
                player_id_override: Some("64826869".into()),
                hide_deadlocklabs: true,
                hide_deadchaps: false,
                hide_statlocker: true,
                hide_deadlock_api: false,
            },
            complock: CompLockPreferences {
                collapsed_previews: BTreeSet::from(["lowdetailmap".into(), "noparticles".into()]),
                hud_gallery_collapsed: true,
                collapsed_groups: BTreeSet::from(["effects".into()]),
            },
            show_nsfw_by_default: true,
            game_path_override: Some("/games/Deadlock".into()),
            auto_check_updates: false,
            auto_fix_mods: true,
            close_on_launch: true,
            dismissed_update_tag: Some("v0.19.0".into()),
            last_seen_version: Some("0.25.0".into()),
            favorite_mods: BTreeSet::from(["mod-1".into(), "mod-42".into()]),
            discord_rpc: DiscordRpcSettings {
                enabled: true,
                show_hero_image: false,
                show_match_timer: true,
                hero_portrait_style: HeroPortraitStyle::Critical,
                profile_button_site: Some(TrackerSite::Deadchaps),
            },
            steam_launch_options: "-high -nojoy +exec autoexec".into(),
            steam_launch_options_managed: true,
        };
        save_to(&path, &custom).unwrap();
        assert_eq!(load_from(&path), custom);

        let all_false = AppSettings::default();
        assert!(all_false.auto_check_updates);
        assert!(!all_false.auto_fix_mods);
        assert!(!all_false.close_on_launch);
        assert_eq!(all_false.dismissed_update_tag, None);
        assert_eq!(all_false.last_seen_version, None);
        assert!(!all_false.discord_rpc.enabled);
        assert!(all_false.discord_rpc.show_hero_image);
        assert_eq!(all_false.discord_rpc.profile_button_site, None);
        assert_eq!(all_false.steam_launch_options, "");
        assert!(!all_false.steam_launch_options_managed);
        save_to(&path, &all_false).unwrap();
        assert_eq!(load_from(&path), all_false);

        let legacy_path = dir.path().join("legacy.json");
        fs::write(&legacy_path, b"{}").unwrap();
        let legacy = load_from(&legacy_path);
        assert!(legacy.auto_check_updates);
        assert_eq!(legacy.discord_rpc, DiscordRpcSettings::default());
        assert!(!legacy.auto_fix_mods);
        assert!(!legacy.close_on_launch);
        assert_eq!(legacy.dismissed_update_tag, None);
        assert_eq!(legacy.nav_layout, NavLayout::Sidebar);
        assert_eq!(legacy.steam_launch_options, "");
        assert!(!legacy.steam_launch_options_managed);
    }

    #[test]
    fn missing_corrupt_and_oversized_settings_return_defaults() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(
            load_from(&dir.path().join("missing.json")),
            AppSettings::default()
        );

        let corrupt = dir.path().join("corrupt.json");
        fs::write(&corrupt, b"{not json").unwrap();
        assert_eq!(load_from(&corrupt), AppSettings::default());

        let huge = dir.path().join("huge.json");
        fs::write(&huge, vec![b' '; (MAX_SETTINGS_BYTES + 1) as usize]).unwrap();
        assert_eq!(load_from(&huge), AppSettings::default());
    }

    #[test]
    fn profiles_follow_symlink_support() {
        let settings = AppSettings::default();
        assert_eq!(
            settings.is_screen_visible(StartupScreen::Profiles),
            crate::profiles::supported()
        );
    }

    #[test]
    fn effective_startup_falls_back_to_browse_when_hidden() {
        let mut settings = AppSettings {
            startup_screen: StartupScreen::Crosshair,
            ..AppSettings::default()
        };
        assert_eq!(
            settings.effective_startup_screen(),
            StartupScreen::Crosshair
        );
        settings.hidden.crosshair = true;
        assert_eq!(settings.effective_startup_screen(), StartupScreen::Browse);
        assert!(
            !settings
                .visible_startup_screens()
                .contains(&StartupScreen::Crosshair)
        );
    }

    #[test]
    fn resolved_account_id_and_visible_trackers_follow_preferences() {
        let mut settings = AppSettings::default();
        assert_eq!(
            settings.resolved_account_id(Some(64_826_869)),
            Some(64_826_869)
        );
        assert_eq!(settings.resolved_account_id(None), None);

        settings.tracker.player_id_override = Some("76561198025092597".into());
        assert_eq!(settings.resolved_account_id(Some(123)), Some(64_826_869));

        settings.tracker.player_id_override = Some("invalid".into());
        assert_eq!(settings.resolved_account_id(Some(123)), Some(123));

        assert_eq!(settings.visible_trackers().len(), 4);
        settings
            .tracker
            .set_site_visible(TrackerSite::Deadchaps, false);
        assert_eq!(
            settings.visible_trackers(),
            vec![
                TrackerSite::DeadlockLabs,
                TrackerSite::Statlocker,
                TrackerSite::DeadlockApi,
            ]
        );
        settings.hidden.tracker_links = true;
        assert!(settings.visible_trackers().is_empty());
    }
}
