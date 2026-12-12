//! Offline showcase and screenshot fixture scene loaders (never executed on the live event loop).

use shiv_api::ModDto;
use shiv_app::source_filter::SourceKey;
use shiv_app::thumbs::{DISPLAY_H, DISPLAY_W};
use shiv_app::update_target::{ManagedChannel, Target};
use shiv_core::registry::AddedSource;
use shiv_core::settings::{AppSettings, NavLayout};

use crate::browse::{BrowseState, LoadStatus, build_catalog_bundle};
use crate::complock::CompLockSection;
use crate::i18n::LangPref;
use crate::os_theme::{self, OmarchyTheme};
use crate::prefs::UiPrefs;
use crate::samples::render_mod_thumb;
use crate::theme::{ColorMode, FontChoice, ThemeId};
use crate::{BootPhase, Screen, State};

pub(crate) type SceneEntry = (&'static str, fn(&mut State));

/// Showcase/screenshot scenes registered by `--scene <name>`.
pub(crate) fn scene_table() -> &'static [SceneEntry] {
    &[
        ("sample", load_browse_dark),
        ("browse-brass", load_browse_dark),
        ("browse-light", load_browse_light),
        ("browse-deadchaps", load_browse_deadchaps),
        ("browse-statlocker", load_browse_statlocker),
        ("browse-detail", load_browse_detail),
        ("browse-detail-light", load_browse_detail_light),
        ("installed", load_installed_scene),
        ("crosshair", load_crosshair_scene),
        ("complock-dark", load_complock_dark),
        ("complock-light", load_complock_light),
        ("complock-compare", load_complock_compare),
        ("complock-de", load_complock_de),
        ("complock-ru", load_complock_ru),
        ("complock-zh", load_complock_zh),
        ("complock-ja", load_complock_ja),
        ("gameinfo", load_gameinfo_scene),
        ("repair", load_repair_scene),
        ("profiles", load_profiles_scene),
        ("profiles-share", load_profiles_share_scene),
        ("activity", load_activity_scene),
        ("settings-dark", load_settings_dark),
        ("settings-brass", load_settings_brass),
        ("settings-system", load_settings_system),
        ("settings-theme-picker", load_settings_theme_picker),
        ("browse-registries", load_browse_registries),
        ("sidebar-collapsed", load_sidebar_collapsed),
        ("topbar", load_topbar),
        ("topbar-compact", load_topbar_compact),
        ("update-toast", load_update_toast_scene),
    ]
}

pub(crate) fn seed_all_showcase_base(s: &mut State, prefs: UiPrefs, screen: Screen) {
    s.boot = BootPhase::Sample;
    s.screen = screen;
    s.apply_scene_prefs(prefs);
    s.app_settings = AppSettings::default();
    s.settings_ui.seed_showcase();
    s.profiles.seed_showcase();
}

pub(crate) fn load_browse_dark(s: &mut State) {
    seed_all_showcase_base(
        s,
        UiPrefs {
            theme: ThemeId::BrassNoir,
            mode: ColorMode::Dark,
            font: FontChoice::System,
            lang: LangPref::Fixed("en"),
            sidebar_collapsed: false,
            browse_list_view: false,
        },
        Screen::Browse,
    );
    seed_browse_samples(&mut s.browse);
}

pub(crate) fn load_browse_light(s: &mut State) {
    load_browse_dark(s);
    s.prefs.mode = ColorMode::Light;
}

pub(crate) fn load_browse_deadchaps(s: &mut State) {
    load_browse_dark(s);
    s.prefs.theme = ThemeId::Deadchaps;
}

pub(crate) fn load_browse_statlocker(s: &mut State) {
    load_browse_dark(s);
    s.prefs.theme = ThemeId::Statlocker;
}

pub(crate) fn load_browse_detail(s: &mut State) {
    load_browse_dark(s);
    s.browse.open_catalog_detail("mod-0");
}

pub(crate) fn load_browse_detail_light(s: &mut State) {
    load_browse_light(s);
    s.browse.open_catalog_detail("mod-0");
}

pub(crate) fn load_installed_scene(s: &mut State) {
    seed_all_showcase_base(
        s,
        UiPrefs {
            theme: ThemeId::BrassNoir,
            mode: ColorMode::Dark,
            font: FontChoice::System,
            lang: LangPref::Fixed("en"),
            sidebar_collapsed: false,
            browse_list_view: false,
        },
        Screen::Installed,
    );
    s.installed.seed_showcase();
}

pub(crate) fn load_crosshair_scene(s: &mut State) {
    seed_all_showcase_base(
        s,
        UiPrefs {
            theme: ThemeId::BrassNoir,
            mode: ColorMode::Dark,
            font: FontChoice::System,
            lang: LangPref::Fixed("en"),
            sidebar_collapsed: false,
            browse_list_view: false,
        },
        Screen::Crosshair,
    );
    s.crosshair.seed_showcase();
}

pub(crate) fn load_complock_dark(s: &mut State) {
    seed_all_showcase_base(
        s,
        UiPrefs {
            theme: ThemeId::CompLock,
            mode: ColorMode::Dark,
            font: FontChoice::System,
            lang: LangPref::Fixed("en"),
            sidebar_collapsed: false,
            browse_list_view: false,
        },
        Screen::CompLock,
    );
    s.complock
        .seed_showcase(CompLockSection::All, "2.15", Some("particles"), false, 0.50);
}

pub(crate) fn load_complock_light(s: &mut State) {
    seed_all_showcase_base(
        s,
        UiPrefs {
            theme: ThemeId::CompLock,
            mode: ColorMode::Light,
            font: FontChoice::System,
            lang: LangPref::Fixed("en"),
            sidebar_collapsed: false,
            browse_list_view: false,
        },
        Screen::CompLock,
    );
    s.complock
        .seed_showcase(CompLockSection::All, "2.45", Some("particles"), false, 0.62);
}

pub(crate) fn load_complock_compare(s: &mut State) {
    seed_all_showcase_base(
        s,
        UiPrefs {
            theme: ThemeId::CompLock,
            mode: ColorMode::Dark,
            font: FontChoice::System,
            lang: LangPref::Fixed("en"),
            sidebar_collapsed: false,
            browse_list_view: false,
        },
        Screen::CompLock,
    );
    s.complock.seed_showcase(
        CompLockSection::Effects,
        "2.15",
        Some("particles"),
        false,
        0.54,
    );
}

pub(crate) fn load_gameinfo_scene(s: &mut State) {
    seed_all_showcase_base(
        s,
        UiPrefs {
            theme: ThemeId::BrassNoir,
            mode: ColorMode::Dark,
            font: FontChoice::System,
            lang: LangPref::Fixed("en"),
            sidebar_collapsed: false,
            browse_list_view: false,
        },
        Screen::Performance,
    );
    s.perf.seed_showcase();
}

pub(crate) fn load_repair_scene(s: &mut State) {
    seed_all_showcase_base(
        s,
        UiPrefs {
            theme: ThemeId::BrassNoir,
            mode: ColorMode::Dark,
            font: FontChoice::System,
            lang: LangPref::Fixed("en"),
            sidebar_collapsed: false,
            browse_list_view: false,
        },
        Screen::Repair,
    );
    s.repair.seed_showcase();
}

pub(crate) fn load_profiles_scene(s: &mut State) {
    seed_all_showcase_base(
        s,
        UiPrefs {
            theme: ThemeId::BrassNoir,
            mode: ColorMode::Dark,
            font: FontChoice::System,
            lang: LangPref::Fixed("en"),
            sidebar_collapsed: false,
            browse_list_view: false,
        },
        Screen::Profiles,
    );
    s.profiles.seed_showcase();
}

pub(crate) fn load_profiles_share_scene(s: &mut State) {
    load_profiles_scene(s);
    seed_browse_samples(&mut s.browse);
    s.profiles
        .open_share_modal("default", &s.browse.bundle.mods);
    if let Some(m) = s.profiles.share_modal_mut() {
        let code = "mp1:eJzLSM3JyVcozy_KSQEAG4AEbQ".to_owned();
        m.include.gameinfo = true;
        m.include.crosshair = true;
        m.outcome = Some(crate::profiles::ShareOutcome::Mp1Code {
            char_count: code.len(),
            code,
        });
    }
}

pub(crate) fn load_activity_scene(s: &mut State) {
    seed_all_showcase_base(
        s,
        UiPrefs {
            theme: ThemeId::BrassNoir,
            mode: ColorMode::Dark,
            font: FontChoice::System,
            lang: LangPref::Fixed("en"),
            sidebar_collapsed: false,
            browse_list_view: false,
        },
        Screen::Activity,
    );
    s.activity.seed_showcase();
}

pub(crate) fn load_sidebar_collapsed(s: &mut State) {
    seed_all_showcase_base(
        s,
        UiPrefs {
            theme: ThemeId::BrassNoir,
            mode: ColorMode::Dark,
            font: FontChoice::System,
            lang: LangPref::Fixed("en"),
            sidebar_collapsed: true,
            browse_list_view: false,
        },
        Screen::CompLock,
    );
    s.launch.can_launch_vanilla = true;
    s.complock
        .seed_showcase(CompLockSection::All, "2.15", Some("particles"), false, 0.50);
}

pub(crate) fn load_topbar(s: &mut State) {
    load_browse_dark(s);
    s.app_settings.nav_layout = NavLayout::TopBar;
}

pub(crate) fn load_topbar_compact(s: &mut State) {
    load_topbar(s);
    s.prefs.sidebar_collapsed = true;
}

pub(crate) fn load_update_toast_scene(s: &mut State) {
    load_browse_dark(s);
    s.updater
        .seed_available_for_scene(Target::Managed(ManagedChannel::Nix), "v0.19.0");
}

pub(crate) fn load_complock_de(s: &mut State) {
    load_complock_locale(s, "de", ThemeId::BrassNoir, ColorMode::Dark, true);
}

pub(crate) fn load_complock_ru(s: &mut State) {
    load_complock_locale(s, "ru", ThemeId::CompLock, ColorMode::Dark, false);
}

pub(crate) fn load_complock_zh(s: &mut State) {
    load_complock_locale(s, "zh-hans", ThemeId::CursedJade, ColorMode::Dark, false);
}

pub(crate) fn load_complock_ja(s: &mut State) {
    load_complock_locale(s, "ja", ThemeId::CompLock, ColorMode::Light, false);
}

fn load_complock_locale(
    s: &mut State,
    locale_id: &'static str,
    theme: ThemeId,
    mode: ColorMode,
    hud_gallery: bool,
) {
    seed_all_showcase_base(
        s,
        UiPrefs {
            theme,
            mode,
            font: FontChoice::System,
            lang: LangPref::Fixed(locale_id),
            sidebar_collapsed: false,
            browse_list_view: false,
        },
        Screen::CompLock,
    );
    s.complock
        .seed_showcase(CompLockSection::All, "2.15", None, hud_gallery, 0.50);
}

pub(crate) fn load_settings_dark(s: &mut State) {
    seed_all_showcase_base(
        s,
        UiPrefs {
            theme: ThemeId::CursedJade,
            mode: ColorMode::Dark,
            font: FontChoice::System,
            lang: LangPref::Fixed("en"),
            sidebar_collapsed: false,
            browse_list_view: false,
        },
        Screen::Settings,
    );
}

pub(crate) fn showcase_omarchy() -> Option<OmarchyTheme> {
    os_theme::parse_omarchy_colors(
        "mode = \"dark\"\naccent = \"#7aa2f7\"\nselection = \"#292e42\"\nmuted = \"#414868\"\nbackground = \"#1a1b26\"\ndark_background = \"#13141c\"\ndarker_background = \"#0e0e14\"\nlighter_background = \"#24283b\"\nforeground = \"#a9b1d6\"\ndark_foreground = \"#565f89\"\nbright_foreground = \"#c0caf5\"\nred = \"#f7768e\"\nyellow = \"#e0af68\"\ngreen = \"#9ece6a\"\n",
        Some("tokyo-night".into()),
        Some("showcase".into()),
    )
}

pub(crate) fn load_settings_brass(s: &mut State) {
    seed_all_showcase_base(
        s,
        UiPrefs {
            theme: ThemeId::BrassNoir,
            mode: ColorMode::Dark,
            font: FontChoice::System,
            lang: LangPref::Fixed("en"),
            sidebar_collapsed: false,
            browse_list_view: false,
        },
        Screen::Settings,
    );
    s.omarchy_theme = showcase_omarchy();
}

pub(crate) fn load_settings_system(s: &mut State) {
    seed_all_showcase_base(
        s,
        UiPrefs {
            theme: ThemeId::System,
            mode: ColorMode::System,
            font: FontChoice::System,
            lang: LangPref::Fixed("en"),
            sidebar_collapsed: false,
            browse_list_view: false,
        },
        Screen::Settings,
    );
    s.omarchy_theme = showcase_omarchy();
}

pub(crate) fn load_settings_theme_picker(s: &mut State) {
    load_settings_brass(s);
    let _ =
        s.settings_ui
            .theme_picker
            .step(crate::settings::theme_picker::ThemePickerEvent::Opened {
                committed: s.prefs.theme,
            });
}

pub(crate) fn load_browse_registries(s: &mut State) {
    load_browse_dark(s);
    s.browse.open_registries();
}

pub(crate) fn seed_browse_samples(browse: &mut BrowseState) {
    browse.status = LoadStatus::Ready;
    browse.gamebanana_enabled = true;
    browse.active_source = SourceKey::All;
    let catalog: Vec<ModDto> = (0..40)
        .map(|i| {
            let thumb = format!("sample://thumb/{i}");
            let rgba = render_mod_thumb(DISPLAY_W, DISPLAY_H, i);
            browse
                .thumb_pixels
                .insert_rgba(thumb.clone(), DISPLAY_W, DISPLAY_H, rgba);
            browse.thumb_pixels.ensure_obscured(&thumb);
            sample_mod_dto(i, thumb)
        })
        .collect();
    let community_src = AddedSource {
        descriptor_url: "https://mods.example.com/dmm-source.json".into(),
        origin: "https://mods.example.com".into(),
        source_id: "community-pack".into(),
        name: "Community Pack".into(),
        api_origins: vec!["https://mods.example.com".into()],
        download_origins: vec!["https://cdn.example.com".into()],
        enabled: true,
    };
    let community_mods = (0..3)
        .map(|j| {
            let thumb = format!("sample://thumb/{}", j + 1);
            let mut dto = sample_mod_dto(40 + j, thumb);
            dto.id = format!("src-community-pack-item-{j}");
            dto.name = match j {
                0 => "Clean Crosshair HUD Pack".into(),
                1 => "Obsidian Healthbars".into(),
                _ => "Brass Announcer Voiceover".into(),
            };
            dto.category = Some("HUD".into());
            dto.hero = None;
            dto.download_count = u64::try_from(8_400 - j * 900).unwrap_or(0);
            dto.likes = u64::try_from(410 - j * 45).unwrap_or(0);
            dto
        })
        .collect();
    browse.installed_ids.insert("mod-0".into());
    browse.bundle = build_catalog_bundle(catalog, vec![(community_src, community_mods)]);
    browse.status = LoadStatus::Ready;
    browse.refresh_active_sources();
}

fn sample_mod_dto(i: usize, thumb: String) -> ModDto {
    let (category, is_audio) = match i % 8 {
        0 => ("Skins", false),
        1 => ("In-Game Music", true),
        2 => ("HUD", false),
        3 => ("Model Replacement", false),
        4 => ("VOs", true),
        5 => ("Maps", false),
        6 => ("Abilities", true),
        _ => ("Quality of Life/Fixes", false),
    };
    ModDto {
        id: format!("mod-{i}"),
        remote_id: format!("{}", 1000 + i),
        name: match i {
            0 => "Haze Crimson Coat".into(),
            1 => "Bebop Brass Overhaul".into(),
            2 => "Seven Storm FX".into(),
            3 => "Dynamo Chrono Visor".into(),
            4 => "Lash Ringmaster Audio".into(),
            _ => format!("Deadlock Mod #{i:02}"),
        },
        author: Some(format!("creator_{}", i % 7)),
        category: Some(category.into()),
        is_audio,
        hero: Some(
            match i % 4 {
                0 => "Haze",
                1 => "Bebop",
                2 => "Seven",
                _ => "Dynamo",
            }
            .into(),
        ),
        download_count: u64::try_from(40_usize.saturating_sub(i)).unwrap_or(0) * 1_250,
        likes: u64::try_from(40_usize.saturating_sub(i)).unwrap_or(0) * 85,
        description: Some(if i == 0 {
            "<h1>Haze Crimson Coat</h1><p>High-contrast crimson trenchcoat texture overhaul for <strong>Haze</strong>, calibrated for visual clarity during smoke and teamfights without sacrificing Source 2 material response.</p><ul><li>Clean single-VPK install via numbered pak slot allocation</li><li>Zero <code>gameinfo.gi</code> conflicts with CompLock engine packs</li><li>Custom silhouette rim contrast for medium and long sightlines</li></ul><p>Includes optional matte leather gloves and brass magazine trim matching Shiv's Brass Noir palette.</p>".into()
        } else {
            format!(
                "<h1>Mod #{i}</h1><p>Sample description with [b]BBCode[/b] and <a href=\"https://example.com\">links</a>.</p><ul><li>Clean VPK install</li><li>Zero gameinfo conflicts</li></ul>"
            )
        }),
        thumbnail_url: Some(thumb),
        remote_url: Some(format!("https://gamebanana.com/mods/{}", 500_000 + i)),
        is_nsfw: i == 5,
        remote_added_at: Some(format!(
            "2026-{:02}-{:02}T12:00:00Z",
            12 - (i / 28),
            28 - (i % 28)
        )),
        ..ModDto::default()
    }
}
