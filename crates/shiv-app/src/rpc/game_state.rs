//! Deadlock gameplay phase, mode, hero, party, and Discord activity builder.

use std::collections::HashSet;
use std::time::{Duration, Instant};

use shiv_api::HeroAsset;
use shiv_core::settings::{DiscordRpcSettings, HeroPortraitStyle};

use super::ipc::{
    ActivityAssets, ActivityButton, ActivityParty, ActivityPayload, ActivityTimestamps,
};

const FALLBACK_LARGE_IMAGE: &str = "deadlock_logo";
const FALLBACK_LARGE_TOOLTIP: &str = "Deadlock";
const CORNER_IMAGE: &str = "deadlock_logo";
const CORNER_TOOLTIP: &str = "Deadlock";
const MAX_PARTY_SIZE: u8 = 6;

/// Detected Deadlock match mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MatchMode {
    Unknown,
    Standard,
    Ranked,
    StreetBrawl,
    BotMatch,
    TrainingRange,
    HeroLabs,
    Explore,
}

impl MatchMode {
    #[must_use]
    pub const fn display(self) -> &'static str {
        match self {
            Self::Unknown => "In Match",
            Self::Standard => "Standard Match",
            Self::Ranked => "Ranked Match",
            Self::StreetBrawl => "Street Brawl",
            Self::BotMatch => "Bot Match",
            Self::TrainingRange => "Sandbox Mode",
            Self::HeroLabs => "Hero Labs",
            Self::Explore => "Exploring NYC",
        }
    }
}

/// Current high-level Deadlock game phase inferred from `console.log`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GamePhase {
    NotRunning,
    MainMenu,
    Hideout,
    InQueue,
    MatchIntro,
    InMatch,
    PostMatch,
    Spectating,
}

impl GamePhase {
    /// True when the active hero portrait and name should be displayed.
    #[must_use]
    pub const fn shows_hero(self) -> bool {
        !matches!(
            self,
            Self::NotRunning | Self::MainMenu | Self::PostMatch | Self::Spectating
        )
    }
}

/// Format elapsed match duration as `MM:SS` or `H:MM:SS`.
#[must_use]
pub fn format_match_elapsed(elapsed: Duration) -> String {
    let total = elapsed.as_secs();
    let hours = total / 3600;
    let mins = (total % 3600) / 60;
    let secs = total % 60;
    if hours > 0 {
        format!("{hours}:{mins:02}:{secs:02}")
    } else {
        format!("{mins:02}:{secs:02}")
    }
}

/// Mutable state machine driven by `console.log` events.
#[derive(Debug)]
#[allow(
    clippy::struct_excessive_bools,
    reason = "distinct log-derived state machine flags"
)]
pub struct GameState {
    pub phase: GamePhase,
    pub match_mode: MatchMode,
    pub hero_key: Option<String>,
    pub map_name: Option<String>,
    pub party_size: u8,
    pub match_started_at: Option<Instant>,
    pub local_account_id: Option<u32>,

    pub(crate) hero_window_open: bool,
    pub(crate) hideout_loaded: bool,
    pub(crate) party_id: Option<u64>,
    pub(crate) party_members: HashSet<u64>,
    pub(crate) party_unknown_members: u8,
    pub(crate) pending_player_count: u32,
    pub(crate) local_server: bool,
    pub(crate) bot_match_pending: bool,
}

impl Default for GameState {
    fn default() -> Self {
        Self::new()
    }
}

impl GameState {
    #[must_use]
    pub fn new() -> Self {
        Self {
            phase: GamePhase::NotRunning,
            match_mode: MatchMode::Unknown,
            hero_key: None,
            map_name: None,
            party_size: 1,
            match_started_at: None,
            local_account_id: None,
            hero_window_open: true,
            hideout_loaded: false,
            party_id: None,
            party_members: HashSet::new(),
            party_unknown_members: 0,
            pending_player_count: 0,
            local_server: false,
            bot_match_pending: false,
        }
    }

    pub fn reset(&mut self) {
        *self = Self::new();
    }

    pub fn enter_main_menu(&mut self) {
        self.phase = GamePhase::MainMenu;
        self.match_started_at = None;
    }

    pub fn enter_hideout(&mut self) {
        self.phase = GamePhase::Hideout;
        self.match_started_at = None;
        self.hero_key = None;
        self.hero_window_open = true;
        self.hideout_loaded = false;
        self.bot_match_pending = false;
    }

    pub fn enter_queue(&mut self) {
        self.phase = GamePhase::InQueue;
        self.match_started_at = None;
    }

    pub fn leave_queue(&mut self) {
        self.phase = GamePhase::Hideout;
    }

    pub fn enter_match_intro(&mut self) {
        self.phase = GamePhase::MatchIntro;
        self.match_started_at = None;
        self.match_mode = MatchMode::Unknown;
        self.hero_key = None;
        self.hero_window_open = true;
        self.pending_player_count = 0;
    }

    pub fn start_match(&mut self) {
        if self.phase != GamePhase::InMatch || self.match_started_at.is_none() {
            self.match_started_at = Some(Instant::now());
        }
        self.phase = GamePhase::InMatch;
    }

    pub fn enter_match(&mut self) {
        if self.match_started_at.is_none() {
            self.match_started_at = Some(Instant::now());
        }
        self.phase = GamePhase::InMatch;
        self.prepare_match_hero_tracking();
        self.hideout_loaded = false;
    }

    pub fn end_match(&mut self) {
        self.phase = GamePhase::PostMatch;
        self.match_started_at = None;
    }

    pub fn enter_spectating(&mut self) {
        self.phase = GamePhase::Spectating;
        self.match_started_at = None;
    }

    pub fn prepare_match_hero_tracking(&mut self) {
        self.hero_key = None;
        self.hero_window_open = true;
    }

    #[must_use]
    pub fn match_elapsed(&self) -> Option<Duration> {
        if self.phase != GamePhase::InMatch {
            return None;
        }
        self.match_started_at.map(|started| started.elapsed())
    }

    pub(crate) fn clear_party(&mut self) {
        self.party_id = None;
        self.party_members.clear();
        self.party_unknown_members = 0;
        self.party_size = 1;
    }

    fn recompute_party_size(&mut self) {
        let known = u8::try_from(self.party_members.len().min(usize::from(MAX_PARTY_SIZE)))
            .unwrap_or(MAX_PARTY_SIZE);
        self.party_size = known
            .saturating_add(self.party_unknown_members)
            .clamp(1, MAX_PARTY_SIZE);
    }

    pub(crate) fn apply_hideout_player_count(&mut self, count: u32) {
        let clamped = u8::try_from(count.min(u32::from(MAX_PARTY_SIZE))).unwrap_or(MAX_PARTY_SIZE);
        let known = u8::try_from(self.party_members.len().min(usize::from(MAX_PARTY_SIZE)))
            .unwrap_or(MAX_PARTY_SIZE);
        self.party_unknown_members = clamped.saturating_sub(known);
        self.recompute_party_size();
    }

    pub(crate) fn apply_party_event(&mut self, party_id: u64, event_name: &str, account_id: u64) {
        let ev = event_name.to_ascii_lowercase();
        let local = self.local_account_id.map_or(u64::MAX, u64::from);

        if ev.contains("joinedparty") {
            if account_id == local {
                self.party_id = Some(party_id);
                self.party_members = std::iter::once(account_id).collect();
                self.party_unknown_members = 1;
            } else {
                if self.party_id != Some(party_id) {
                    self.party_id = Some(party_id);
                    self.party_members.clear();
                    self.party_unknown_members = 0;
                    if self.local_account_id.is_some() {
                        self.party_members.insert(local);
                    }
                }
                self.party_members.insert(account_id);
            }
            self.recompute_party_size();
        } else if ev.contains("leftparty")
            || ev.contains("removedfromparty")
            || ev.contains("kickedfromparty")
        {
            if account_id == local {
                self.clear_party();
            } else {
                if !self.party_members.remove(&account_id) {
                    self.party_unknown_members = self.party_unknown_members.saturating_sub(1);
                }
                self.recompute_party_size();
            }
        } else if ev.contains("disband") {
            self.clear_party();
        }
    }

    pub fn apply_hero_signal(&mut self, hero_key: &str) {
        if self.phase == GamePhase::Spectating {
            return;
        }
        match self.phase {
            GamePhase::MatchIntro | GamePhase::InMatch => {
                let free_swap = matches!(
                    self.match_mode,
                    MatchMode::TrainingRange | MatchMode::HeroLabs
                );
                if !free_swap {
                    if let Some(current) = self.hero_key.as_deref() {
                        if hero_key != current {
                            return;
                        }
                    } else if !self.hero_window_open {
                        return;
                    }
                }
                self.hero_key = Some(hero_key.to_owned());
                self.hero_window_open = false;
            }
            GamePhase::MainMenu | GamePhase::PostMatch => {}
            _ => {
                self.hero_key = Some(hero_key.to_owned());
            }
        }
    }
}

/// Select the Discord `large_image` value for `hero_key` according to `style`.
#[must_use]
pub fn resolve_hero_image(
    hero_key: &str,
    asset: &HeroAsset,
    style: HeroPortraitStyle,
) -> Option<String> {
    match style {
        HeroPortraitStyle::Normal => asset.icon_hero_card.clone(),
        HeroPortraitStyle::Gloat => asset
            .hero_card_gloat
            .clone()
            .or_else(|| asset.icon_hero_card.clone()),
        HeroPortraitStyle::Critical => asset
            .hero_card_critical
            .clone()
            .or_else(|| asset.icon_hero_card.clone()),
        HeroPortraitStyle::Icon => asset
            .icon_image_small
            .clone()
            .or_else(|| asset.icon_hero_card.clone()),
        HeroPortraitStyle::FullBody => Some(hero_key.to_owned()),
    }
}

/// Build the Discord Rich Presence payload for the current game snapshot and settings.
#[must_use]
pub fn build_activity(
    game: &GameState,
    hero_asset: Option<&HeroAsset>,
    settings: &DiscordRpcSettings,
    session_start_epoch: i64,
    profile_account_id: Option<u32>,
) -> ActivityPayload {
    let show_hero = settings.show_hero_image && game.phase.shows_hero();
    let effective_asset = if show_hero { hero_asset } else { None };
    let hero_key = if show_hero {
        game.hero_key.as_deref()
    } else {
        None
    };

    let hero_name = effective_asset.map(|a| a.name.as_str());
    let hideout_text = effective_asset
        .map(|a| a.hideout_text.as_str())
        .filter(|s| !s.is_empty());

    let timer_text = if settings.show_match_timer {
        game.match_elapsed().map(format_match_elapsed)
    } else {
        None
    };

    let hideout_line = hideout_text.unwrap_or("In the Hideout");
    let show_party = game.phase == GamePhase::Hideout && game.party_size > 1;

    let (details, state) = match game.phase {
        GamePhase::NotRunning => ("Not Running".to_owned(), None),
        GamePhase::MainMenu => ("Browsing the Main Menu".to_owned(), None),
        GamePhase::Hideout => (
            hideout_line.to_owned(),
            show_party.then(|| "In a Party".to_owned()),
        ),
        GamePhase::InQueue => (
            hideout_line.to_owned(),
            Some("Searching for a Match...".to_owned()),
        ),
        GamePhase::MatchIntro => {
            let line = if game.match_mode == MatchMode::Unknown {
                "Loading into Match".to_owned()
            } else {
                format!("{} - Loading into Match", game.match_mode.display())
            };
            (line, None)
        }
        GamePhase::InMatch => {
            let mode_line = match timer_text.as_deref() {
                Some(clock) => format!("{} - {clock}", game.match_mode.display()),
                None => game.match_mode.display().to_owned(),
            };
            if let Some(name) = hero_name {
                (format!("Playing as {name}"), Some(mode_line))
            } else {
                (mode_line, None)
            }
        }
        GamePhase::PostMatch => ("Reviewing Match Results".to_owned(), None),
        GamePhase::Spectating => ("Spectating a Match".to_owned(), None),
    };

    let large_image = match (hero_key, effective_asset) {
        (Some(key), Some(asset)) => resolve_hero_image(key, asset, settings.hero_portrait_style)
            .unwrap_or_else(|| FALLBACK_LARGE_IMAGE.to_owned()),
        _ => FALLBACK_LARGE_IMAGE.to_owned(),
    };
    let large_text = hero_name.unwrap_or(FALLBACK_LARGE_TOOLTIP).to_owned();
    let (small_image, small_text) = if large_image == CORNER_IMAGE {
        (None, None)
    } else {
        (
            Some(CORNER_IMAGE.to_owned()),
            Some(CORNER_TOOLTIP.to_owned()),
        )
    };

    let mut buttons = Vec::new();
    if let (Some(site), Some(account_id)) = (settings.profile_button_site, profile_account_id)
        && let Some(url) = site.profile_url(account_id)
    {
        buttons.push(ActivityButton {
            label: site.rpc_button_label().to_owned(),
            url,
        });
    }

    ActivityPayload {
        details: Some(details),
        state,
        timestamps: Some(ActivityTimestamps {
            start: session_start_epoch,
        }),
        assets: Some(ActivityAssets {
            large_image,
            large_text,
            small_image,
            small_text,
        }),
        party: show_party.then_some(ActivityParty {
            size: [game.party_size, MAX_PARTY_SIZE],
        }),
        buttons,
    }
}

/// Concise one-line presence summary for Shiv's Settings status indicator.
#[must_use]
pub fn summary_line(activity: &ActivityPayload) -> String {
    match (activity.details.as_deref(), activity.state.as_deref()) {
        (Some(d), Some(s)) => format!("{d} — {s}"),
        (Some(d), None) => d.to_owned(),
        (None, Some(s)) => s.to_owned(),
        (None, None) => "Deadlock".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use shiv_core::steam_user::TrackerSite;

    fn shiv_asset() -> HeroAsset {
        HeroAsset {
            name: "Shiv".into(),
            hideout_text: "Sharpening knives in the Hideout".into(),
            icon_hero_card: Some("https://assets.deadlock-api.com/shiv_card.png".into()),
            hero_card_gloat: Some("https://assets.deadlock-api.com/shiv_gloat.png".into()),
            hero_card_critical: None,
            icon_image_small: Some("https://assets.deadlock-api.com/shiv_icon.png".into()),
        }
    }

    #[test]
    fn match_clock_lifecycle_and_formatting() {
        let mut gs = GameState::new();
        gs.enter_hideout();
        assert!(gs.match_elapsed().is_none());

        gs.enter_match_intro();
        assert!(gs.match_elapsed().is_none());

        gs.start_match();
        let started = gs.match_started_at;
        assert!(started.is_some());

        gs.start_match();
        assert_eq!(gs.match_started_at, started);

        gs.end_match();
        assert!(gs.match_elapsed().is_none());

        assert_eq!(format_match_elapsed(Duration::from_secs(462)), "07:42");
        assert_eq!(format_match_elapsed(Duration::from_secs(4062)), "1:07:42");
    }

    #[test]
    fn build_activity_honors_portrait_style_timer_and_all_tracker_buttons() {
        let mut gs = GameState::new();
        gs.enter_match();
        gs.match_mode = MatchMode::Standard;
        gs.apply_hero_signal("hero_shiv");
        let asset = shiv_asset();

        for site in TrackerSite::ALL {
            let cfg = DiscordRpcSettings {
                enabled: true,
                show_hero_image: true,
                show_match_timer: true,
                hero_portrait_style: HeroPortraitStyle::Gloat,
                profile_button_site: Some(site),
            };
            let payload = build_activity(&gs, Some(&asset), &cfg, 1_700_000_000, Some(64_826_869));
            assert_eq!(payload.details.as_deref(), Some("Playing as Shiv"));
            assert!(
                payload
                    .state
                    .as_deref()
                    .is_some_and(|s| s.starts_with("Standard Match - "))
            );
            assert_eq!(
                payload.assets.as_ref().map(|a| a.large_image.as_str()),
                Some("https://assets.deadlock-api.com/shiv_gloat.png")
            );
            assert_eq!(
                payload
                    .assets
                    .as_ref()
                    .and_then(|a| a.small_image.as_deref()),
                Some(CORNER_IMAGE)
            );
            assert_eq!(payload.buttons.len(), 1);
            assert_eq!(payload.buttons[0].label, site.rpc_button_label());
            assert_eq!(
                payload.buttons[0].url,
                site.profile_url(64_826_869).unwrap()
            );
        }

        // Critical falls back to normal card when critical URL is missing; FullBody uses hero_key.
        assert_eq!(
            resolve_hero_image("hero_shiv", &asset, HeroPortraitStyle::Critical).as_deref(),
            Some("https://assets.deadlock-api.com/shiv_card.png")
        );
        assert_eq!(
            resolve_hero_image("hero_shiv", &asset, HeroPortraitStyle::FullBody).as_deref(),
            Some("hero_shiv")
        );

        // When profile_button_site is None, no button is attached.
        let no_btn_cfg = DiscordRpcSettings {
            enabled: true,
            show_hero_image: false,
            show_match_timer: false,
            hero_portrait_style: HeroPortraitStyle::Normal,
            profile_button_site: None,
        };
        let no_btn = build_activity(
            &gs,
            Some(&asset),
            &no_btn_cfg,
            1_700_000_000,
            Some(64_826_869),
        );
        assert!(no_btn.buttons.is_empty());
        assert_eq!(no_btn.details.as_deref(), Some("Standard Match"));
        assert_eq!(no_btn.state, None);
        assert_eq!(
            no_btn
                .assets
                .as_ref()
                .and_then(|a| a.small_image.as_deref()),
            None
        );
    }
}
