//! Settings screen: unified Appearance & Visibility (theme, mode, 8 languages, nav layout,
//! start section dropdown, 7 hideable section toggles), Updates, Game folder, Steam & Trackers.

mod appearance;
mod discord;
mod sources;
mod system;

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use rune::tok::{TextStyle, type_};
use rune::{El, ScrollSpec, TextEdit, col, row, text};
use rune_kit::{Kit, ScrollBar};
use shiv_api::SourceDescriptor;
use shiv_app::rpc::RpcStatus;
use shiv_core::registry::{AddedSource, SourceDescriptorUpdate};
use shiv_core::settings::{AppSettings, HeroPortraitStyle, NavLayout, StartupScreen};
use shiv_core::steam_user::{SteamAccount, TrackerSite};

use crate::i18n::{self, LangPref};
use crate::prefs::UiPrefs;
use crate::theme::{ColorMode, FontChoice, Palette, SystemThemeCtx, ThemeId};
use crate::ui_kit;
use crate::updater::UpdaterState;

pub(super) const KICKER: TextStyle = TextStyle::new(10.5, 700.0).mono().tracking(0.8);
pub(super) const PAGE_TITLE: TextStyle = TextStyle::new(22.0, 700.0);
pub(super) const CARD_TITLE: TextStyle = TextStyle::new(14.5, 650.0);
pub(super) const MICRO_MONO: TextStyle = TextStyle::new(10.5, 600.0).mono();
pub(super) const SOURCES_GUIDE_URL: &str =
    "https://github.com/baxter-society/shiv/blob/main/docs/mod-sources.md";
pub(super) const SOURCES_DOCS_URL: &str =
    "https://github.com/baxter-society/shiv/blob/main/docs/dmm-source-v1.md";

/// Optional shell/navigation sections that can be hidden in Settings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum HiddenSection {
    Crosshair,
    CompLock,
    Performance,
    Repair,
    Profiles,
    Activity,
    TrackerLinks,
}

/// Interactive state for the Settings page and Browse custom registry manager.
#[allow(clippy::struct_excessive_bools)]
pub(crate) struct SettingsUiState {
    pub(crate) startup_dropdown_open: bool,
    pub(crate) lang_dropdown_open: bool,
    pub(crate) font_dropdown_open: bool,
    pub(crate) theme_filter: TextEdit,
    pub(crate) rpc_portrait_dropdown_open: bool,
    pub(crate) rpc_profile_dropdown_open: bool,
    pub(crate) rpc_status: RpcStatus,
    pub(crate) rpc_steam_launch_cmd: String,
    pub(crate) rpc_cmd_copied: bool,
    pub(crate) detected_game_path: Option<PathBuf>,
    pub(crate) game_path_error: Option<String>,
    pub(crate) game_path_input: TextEdit,
    pub(crate) steam_accounts: Vec<SteamAccount>,
    pub(crate) steam_id_input: TextEdit,
    pub(crate) saved_sources: Vec<AddedSource>,
    pub(crate) source_counts: BTreeMap<(String, String), usize>,
    pub(crate) add_source_input: TextEdit,
    pub(crate) add_source_busy: bool,
    pub(crate) add_source_status: Option<String>,
    pub(crate) pending_source_review: Option<SourceDescriptor>,
    pub(crate) pending_source_updates: Vec<SourceDescriptorUpdate>,
    pub(crate) dismissed_source_updates: BTreeSet<(String, String)>,
    pub(crate) active_source_update: Option<SourceDescriptorUpdate>,
    pub(crate) uri_registered: bool,
    pub(crate) uri_busy: bool,
    pub(crate) uri_error: Option<String>,
}

impl SettingsUiState {
    pub(crate) fn new(app: &AppSettings) -> Self {
        Self {
            startup_dropdown_open: false,
            lang_dropdown_open: false,
            font_dropdown_open: false,
            theme_filter: TextEdit::new(""),
            rpc_portrait_dropdown_open: false,
            rpc_profile_dropdown_open: false,
            rpc_status: if app.discord_rpc.enabled {
                RpcStatus::Idle
            } else {
                RpcStatus::Disabled
            },
            rpc_steam_launch_cmd: "shiv --launch-with-command -- %command%".into(),
            rpc_cmd_copied: false,
            detected_game_path: None,
            game_path_error: None,
            game_path_input: TextEdit::new(app.game_path_override.as_deref().unwrap_or("")),
            steam_accounts: Vec::new(),
            steam_id_input: TextEdit::new(app.tracker.player_id_override.as_deref().unwrap_or("")),
            saved_sources: Vec::new(),
            source_counts: BTreeMap::new(),
            add_source_input: TextEdit::new(""),
            add_source_busy: false,
            add_source_status: None,
            pending_source_review: None,
            pending_source_updates: Vec::new(),
            dismissed_source_updates: BTreeSet::new(),
            active_source_update: None,
            uri_registered: false,
            uri_busy: false,
            uri_error: None,
        }
    }

    pub(crate) fn seed_showcase(&mut self) {
        self.startup_dropdown_open = false;
        self.lang_dropdown_open = false;
        self.rpc_portrait_dropdown_open = false;
        self.rpc_profile_dropdown_open = false;
        self.rpc_status = RpcStatus::Disabled;
        self.rpc_steam_launch_cmd = "shiv --launch-with-command -- %command%".into();
        self.rpc_cmd_copied = false;
        self.detected_game_path = Some(PathBuf::from(
            "/home/luxus/.local/share/Steam/steamapps/common/Deadlock",
        ));
        self.game_path_error = None;
        self.steam_accounts = vec![SteamAccount {
            account_id: 123_456_789,
            persona_name: "Luxus".into(),
            account_name: "luxus".into(),
            most_recent: true,
            auto_login: true,
            timestamp: 0,
        }];
        let sample_src = AddedSource {
            descriptor_url: "https://mods.example.com/dmm-source.json".into(),
            origin: "https://mods.example.com".into(),
            source_id: "community-pack".into(),
            name: "Community Pack".into(),
            api_origins: vec!["https://mods.example.com".into()],
            download_origins: vec!["https://cdn.example.com".into()],
            enabled: true,
        };
        self.source_counts.clear();
        self.source_counts
            .insert((sample_src.origin.clone(), sample_src.source_id.clone()), 3);
        self.saved_sources = vec![sample_src];
    }
}

/// Typed host callbacks for all Settings controls.
pub(crate) struct Hooks<S: 'static> {
    pub(crate) mode: fn(&mut S, ColorMode, &mut rune::Tx),
    pub(crate) font: fn(&mut S, FontChoice, &mut rune::Tx),
    pub(crate) toggle_font_dropdown: fn(&mut S),
    pub(crate) close_font_dropdown: fn(&mut S),
    pub(crate) theme: fn(&mut S, ThemeId),
    pub(crate) theme_filter_edit: fn(&mut S) -> &mut TextEdit,
    pub(crate) clear_theme_filter: fn(&mut S),
    pub(crate) lang: fn(&mut S, LangPref),
    pub(crate) toggle_lang_dropdown: fn(&mut S),
    pub(crate) close_lang_dropdown: fn(&mut S),
    pub(crate) startup_screen: fn(&mut S, StartupScreen),
    pub(crate) toggle_startup_dropdown: fn(&mut S),
    pub(crate) close_startup_dropdown: fn(&mut S),
    pub(crate) show_nsfw_default: fn(&mut S, bool),
    pub(crate) nav_layout: fn(&mut S, NavLayout),
    pub(crate) toggle_compact: fn(&mut S),
    pub(crate) toggle_section: fn(&mut S, HiddenSection, bool),
    pub(crate) auto_updates: fn(&mut S, bool),
    pub(crate) check_updates: fn(&mut S),
    pub(crate) apply_update: fn(&mut S),
    pub(crate) restart_update: fn(&mut S),
    pub(crate) game_path_edit: fn(&mut S) -> &mut TextEdit,
    pub(crate) browse_game_path: fn(&mut S),
    pub(crate) apply_game_path: fn(&mut S),
    pub(crate) reset_game_path: fn(&mut S),
    pub(crate) rescan_steam: fn(&mut S),
    pub(crate) steam_id_edit: fn(&mut S) -> &mut TextEdit,
    pub(crate) apply_steam_id: fn(&mut S),
    pub(crate) clear_steam_id: fn(&mut S),
    pub(crate) pick_steam_account: fn(&mut S, u32),
    pub(crate) toggle_tracker_site: fn(&mut S, TrackerSite, bool),
    pub(crate) open_registries_in_browse: fn(&mut S),
    pub(crate) auto_fix_mods: fn(&mut S, bool),
    pub(crate) close_on_launch: fn(&mut S, bool),
    pub(crate) toggle_uri_handler: fn(&mut S),
    pub(crate) rpc_enabled: fn(&mut S, bool),
    pub(crate) rpc_show_hero_image: fn(&mut S, bool),
    pub(crate) rpc_show_match_timer: fn(&mut S, bool),
    pub(crate) rpc_portrait_style: fn(&mut S, HeroPortraitStyle),
    pub(crate) toggle_rpc_portrait_dropdown: fn(&mut S),
    pub(crate) close_rpc_portrait_dropdown: fn(&mut S),
    pub(crate) rpc_profile_site: fn(&mut S, Option<TrackerSite>),
    pub(crate) toggle_rpc_profile_dropdown: fn(&mut S),
    pub(crate) close_rpc_profile_dropdown: fn(&mut S),
    pub(crate) copy_rpc_steam_cmd: fn(&mut S),
}

impl<S: 'static> Clone for Hooks<S> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<S: 'static> Copy for Hooks<S> {}

/// Typed host callbacks for managing registries (rendered in Browse modal).
pub(crate) struct SourcesHooks<S: 'static> {
    pub(crate) gamebanana_enabled: fn(&mut S, bool),
    pub(crate) add_source_edit: fn(&mut S) -> &mut TextEdit,
    pub(crate) add_source: fn(&mut S),
    pub(crate) confirm_add_source: fn(&mut S),
    pub(crate) cancel_add_source: fn(&mut S),
    pub(crate) toggle_source: fn(&mut S, String, String, bool),
    pub(crate) remove_source: fn(&mut S, String, String),
    pub(crate) review_source_update: fn(&mut S, &str, &str),
    pub(crate) approve_source_update: fn(&mut S),
    pub(crate) keep_current_source_origins: fn(&mut S),
}

impl<S: 'static> Clone for SourcesHooks<S> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<S: 'static> Copy for SourcesHooks<S> {}

/// Bundled immutable snapshot handed to Settings view builders.
pub(crate) struct ViewCtx<'a> {
    pub(crate) p: &'a Palette,
    pub(crate) kit: &'a Kit,
    pub(crate) prefs: UiPrefs,
    pub(crate) app: &'a AppSettings,
    pub(crate) ui: &'a SettingsUiState,
    pub(crate) updater: &'a UpdaterState,
    pub(crate) sys_theme: SystemThemeCtx<'a>,
    pub(crate) stage_width: f32,
    pub(crate) registries_count: usize,
    pub(crate) cache_counts: (usize, usize),
}

/// Renders the scrollable, responsive Settings view (`Appearance`, `Navigation & Visibility`, `System`).
pub(crate) fn view<S: 'static>(
    ctx: &ViewCtx<'_>,
    hooks: &Hooks<S>,
    select_layer: &mut Vec<El>,
) -> El {
    let p = ctx.p;
    let wide = ctx.stage_width >= 920.0;

    let header = col()
        .w_full()
        .gap(4.0)
        .child(text(i18n::settings_title()).font(PAGE_TITLE).color(p.text))
        .child(
            text(i18n::settings_subtitle())
                .font(type_::BODY)
                .color(p.text_muted)
                .w_full()
                .wrap(),
        );

    let appearance = appearance::appearance_card(ctx, hooks, select_layer);
    let nav_vis = appearance::navigation_visibility_card(ctx, hooks, select_layer);
    let system = system::system_section(ctx, hooks, wide, select_layer);

    let mut content = col()
        .w_full()
        .max_w(1480.0)
        .padding(24.0)
        .gap(20.0)
        .child(header);

    if wide {
        content = content.child(
            row()
                .key("settings-bento-top")
                .w_full()
                .gap(18.0)
                .child(col().grow(1.15).min_w(0.0).shrink().child(appearance))
                .child(col().grow(1.0).min_w(0.0).shrink().child(nav_vis)),
        );
    } else {
        content = content.child(appearance).child(nav_vis);
    }

    content = content.child(system);

    col()
        .key("settings-scroll")
        .w_full()
        .h_full()
        .center_y()
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .child(content)
        .scroll_bar_styled(ui_kit::scrollbar_style(p, ctx.kit))
}

pub(crate) use sources::{registries_manager_body, source_update_modal};
