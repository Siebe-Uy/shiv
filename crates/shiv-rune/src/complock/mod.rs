//! CompLock Pack Studio powered by `rune-kit` (`Slider`, `Switch`, `RollingText`, `SegmentedControl`, `Button`) and `rune-i18n`.

mod cards;
mod damage_anim;
mod fov_receipt;

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

pub(crate) use cards::builder_confirm_dialog;
use damage_anim::DamageAnimPlayer;
use rune::tok::TextStyle;
use rune::{El, ScrollSpec, col, row};
use rune_kit::{Kit, ScrollBar};
use shiv_app::builder_bridge::BuilderKind;
use shiv_app::complock_calc::{
    estimate_fps_gain as calc_fps_gain, resolve_manifest as calc_manifest,
};
pub(crate) use shiv_app::complock_calc::{
    format_signed_pct, fov_degrees, fov_stock_box_ratio, fov_stops, fov_zoom_scale,
};
use shiv_app::pack_store::PackStore;
use shiv_app::thumbs::{PixelBuffer, Shape};
use shiv_core::complock::{MOD_PREFIX, PackLoad, PackOption, Pak};

use crate::i18n;
use crate::performance::{self, PerfState};
use crate::samples;
use crate::theme::Palette;
use crate::thumbs_pool::{ThumbPixels, ThumbPool};
use crate::ui_kit::{self, Tone};

pub(super) const PREVIEW_W: f32 = 512.0;
pub(super) const PREVIEW_H: f32 = 288.0;
const PREVIEW_CACHE_CAP: usize = 8;
const PREVIEW_BUDGET: usize = 4 * 1024 * 1024;

pub(super) const KICKER: TextStyle = TextStyle::new(10.5, 700.0).mono().tracking(0.8);
pub(super) const PAGE_TITLE: TextStyle = TextStyle::new(22.0, 700.0);
pub(super) const CARD_TITLE: TextStyle = TextStyle::new(14.5, 650.0);
pub(super) const BIG_METRIC: TextStyle = TextStyle::new(24.0, 700.0).mono();
pub(super) const METRIC: TextStyle = TextStyle::new(12.5, 650.0).mono();
pub(super) const MICRO_MONO: TextStyle = TextStyle::new(10.5, 600.0).mono();

/// Host hooks wiring CompLock Studio to state, live refreshes, and Settings navigation.
pub(crate) struct Hooks<S: 'static> {
    pub(crate) write: fn(&mut S) -> &mut CompLockState,
    pub(crate) refresh_pack: fn(&mut S),
    pub(crate) open_settings: fn(&mut S),
    pub(crate) open_builder: fn(&mut S, BuilderKind),
    pub(crate) restore_builder: fn(&mut S, String, String),
}

impl<S: 'static> Clone for Hooks<S> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<S: 'static> Copy for Hooks<S> {}

/// Quick section filter bar inside CompLock Studio.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum CompLockSection {
    #[default]
    All,
    Base,
    Effects,
    Physics,
}

impl CompLockSection {
    pub(super) const ALL: [Self; 4] = [Self::All, Self::Base, Self::Effects, Self::Physics];

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::All => i18n::section_all(),
            Self::Base => i18n::section_base(),
            Self::Effects => i18n::section_effects(),
            Self::Physics => i18n::section_physics(),
        }
    }

    pub(super) fn shows_base(self) -> bool {
        matches!(self, Self::All | Self::Base)
    }

    pub(super) fn shows_group(self, group_id: &str) -> bool {
        match self {
            Self::All => true,
            Self::Base => group_id == "engine",
            Self::Effects => group_id == "effects",
            Self::Physics => matches!(group_id, "physics" | "visibility"),
        }
    }
}

/// Resolved pak/convar summary item shown in the right receipt rail.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ManifestEntry {
    pub(crate) title: String,
    pub(crate) detail: String,
}

/// Interactive state for the CompLock Pack Studio screen.
#[allow(clippy::struct_excessive_bools)]
pub(crate) struct CompLockState {
    pub(crate) pack_store: Arc<PackStore>,
    pub(crate) pack: Arc<PackLoad>,
    pub(crate) section: CompLockSection,
    pub(crate) fov_value: String,
    pub(crate) hud_choice: usize,
    pub(crate) hud_enhanced: bool,
    pub(crate) enabled: BTreeSet<String>,
    pub(crate) option_choices: BTreeMap<String, String>,
    pub(crate) collapsed_groups: BTreeSet<String>,
    pub(crate) expanded_preview: Option<String>,
    pub(crate) hud_gallery_open: bool,
    pub(crate) compare_split: f32,
    pub(crate) preview_pool: ThumbPool,
    pub(crate) preview_pixels: ThumbPixels,
    pub(crate) damage_anim: DamageAnimPlayer,
    live: bool,
    window_visible: bool,
    window_focused: bool,
    game_running: bool,
    cached_fps_gain: (f64, f64),
    cached_manifest: Vec<ManifestEntry>,
    cached_total_bytes: u64,
    cached_fov_stops: Vec<String>,
}

impl CompLockState {
    pub(crate) fn with_store(pack_store: Arc<PackStore>) -> Self {
        let pack = pack_store.current();
        let preview_pool =
            ThumbPool::with_shape("shiv-rune-preview", PREVIEW_BUDGET, 2, Shape::Fit(640, 360));
        let mut state = Self {
            pack_store,
            pack,
            section: CompLockSection::All,
            fov_value: String::new(),
            hud_choice: 0,
            hud_enhanced: false,
            enabled: BTreeSet::new(),
            option_choices: BTreeMap::new(),
            collapsed_groups: BTreeSet::new(),
            expanded_preview: None,
            hud_gallery_open: false,
            compare_split: 0.50,
            preview_pool,
            preview_pixels: ThumbPixels::new(PREVIEW_CACHE_CAP),
            damage_anim: DamageAnimPlayer::new(),
            live: false,
            window_visible: true,
            window_focused: true,
            game_running: false,
            cached_fps_gain: (0.0, 0.0),
            cached_manifest: Vec::new(),
            cached_total_bytes: 0,
            cached_fov_stops: Vec::new(),
        };
        state.reset_defaults();
        state
    }

    #[cfg(test)]
    pub(crate) fn new() -> Self {
        Self::with_store(Arc::new(PackStore::system(env!("CARGO_PKG_VERSION"))))
    }

    pub(crate) fn reset_defaults(&mut self) {
        self.pack = self.pack_store.current();
        self.section = CompLockSection::All;
        self.fov_value = self
            .pack
            .fov()
            .map_or_else(|| "2.15".to_owned(), |f| f.default.clone());
        self.hud_choice = self
            .pack
            .hud()
            .and_then(|h| h.choices.iter().position(|c| c.default))
            .unwrap_or(0);
        self.hud_enhanced = false;
        self.enabled.clear();
        self.option_choices.clear();
        self.collapsed_groups.clear();
        for opt in self.pack.options() {
            if opt.default_on {
                self.enabled.insert(opt.id.clone());
            }
            if let Some(def) = opt
                .choices
                .iter()
                .find(|c| c.default)
                .or_else(|| opt.choices.first())
            {
                self.option_choices.insert(opt.id.clone(), def.id.clone());
            }
        }
        self.expanded_preview = None;
        self.hud_gallery_open = false;
        self.compare_split = 0.50;
        self.recompute_fov_stops();
        self.recompute_derived();
        self.sync_damage_anim();
    }

    pub(crate) fn seed_showcase(
        &mut self,
        section: CompLockSection,
        fov: &str,
        expanded_option: Option<&str>,
        hud_gallery: bool,
        split: f32,
    ) {
        self.reset_defaults();
        self.section = section;
        fov.clone_into(&mut self.fov_value);
        self.enabled.insert("lowdetailmap".to_owned());
        self.expanded_preview = expanded_option.map(ToOwned::to_owned);
        self.live = false;
        self.damage_anim.set_active(false);
        self.hud_gallery_open = hud_gallery;
        self.compare_split = split.clamp(0.0, 1.0);
        self.recompute_derived();
        samples::seed_complock_previews(&mut self.preview_pixels, &self.pack);
    }

    pub(crate) fn enter_live(&mut self) {
        self.live = true;
        self.sync_damage_anim();
    }

    pub(crate) fn set_window_visible(&mut self, visible: bool) {
        self.window_visible = visible;
        self.sync_damage_anim();
    }

    pub(crate) fn set_window_focused(&mut self, focused: bool) {
        self.window_focused = focused;
        self.sync_damage_anim();
    }

    pub(crate) fn set_game_running(&mut self, running: bool) {
        self.game_running = running;
        self.sync_damage_anim();
    }

    pub(crate) fn sync_damage_anim(&self) {
        self.damage_anim.set_active(
            self.live
                && self.window_visible
                && self.window_focused
                && !self.game_running
                && self.section.shows_base(),
        );
    }

    pub(crate) fn sync_from_store(&mut self) -> bool {
        let next = self.pack_store.current();
        let changed = self.pack.source_sha256() != next.source_sha256()
            || self.pack.game() != next.game()
            || self.pack.too_old() != next.too_old()
            || self.pack.waiting() != next.waiting()
            || self.pack.origin() != next.origin()
            || self.pack.enhanced_hud() != next.enhanced_hud();
        self.pack = next;
        self.recompute_fov_stops();
        self.recompute_derived();
        changed
    }

    pub(crate) fn active_hud_flags(&self) -> Vec<String> {
        let mut flags = Vec::new();
        for opt in self.pack.options() {
            if !self.enabled.contains(&opt.id) {
                continue;
            }
            if let Some(f) = opt.flag.as_deref() {
                flags.push(f.to_owned());
            }
            if let Some(f) = self
                .option_choices
                .get(&opt.id)
                .and_then(|cid| opt.choices.iter().find(|c| &c.id == cid))
                .and_then(|c| c.flag.as_deref())
            {
                flags.push(f.to_owned());
            }
        }
        flags
    }

    pub(crate) fn selected_hud_pak(&self) -> Option<&Pak> {
        let hud = self.pack.hud()?;
        let flags = self.active_hud_flags();
        let refs: Vec<&str> = flags.iter().map(String::as_str).collect();
        self.hud_enhanced
            .then(|| {
                self.pack
                    .enhanced_hud()
                    .and_then(|enh| enh.pak_for_flags(hud, self.hud_choice, &refs))
            })
            .flatten()
            .or_else(|| hud.pak_for_flags(self.hud_choice, &refs))
    }

    pub(crate) fn selected_pak_for(&self, mod_id: &str) -> Option<(String, Pak)> {
        if mod_id == "complock-hud" {
            let hud = self.pack.hud()?;
            let pak = self.selected_hud_pak()?;
            let title = if self.hud_enhanced {
                pak.title.clone()
            } else {
                hud.title.clone()
            };
            return Some((title, pak.clone()));
        }
        let opt_id = mod_id.strip_prefix(MOD_PREFIX)?;
        let opt = self.pack.options().iter().find(|o| o.id == opt_id)?;
        let pak = self
            .option_choices
            .get(opt_id)
            .and_then(|cid| opt.choices.iter().find(|c| &c.id == cid))
            .and_then(|c| c.pak.as_ref())
            .or(opt.pak.as_ref())?;
        Some((opt.title.clone(), pak.clone()))
    }

    pub(crate) fn drain_completed(&mut self) -> bool {
        let items = self.preview_pool.drain_completed();
        if items.is_empty() {
            return false;
        }
        for (url, img, _) in items {
            let (w, h) = (img.width(), img.height());
            self.preview_pixels.insert_rgba(url, w, h, img.into_rgba());
        }
        true
    }

    pub(crate) fn trim_previews(&mut self) {
        self.live = false;
        self.damage_anim.set_active(false);
        self.preview_pool.clear();
        self.preview_pixels.clear_and_trim();
    }

    pub(crate) fn toggle_option(&mut self, id: &str) {
        if !self.enabled.remove(id) {
            self.enabled.insert(id.to_owned());
        }
        self.recompute_derived();
    }

    pub(crate) fn toggle_group_collapsed(&mut self, group_id: &str) {
        if !self.collapsed_groups.remove(group_id) {
            self.collapsed_groups.insert(group_id.to_owned());
        }
    }

    pub(crate) fn select_option_choice(&mut self, option_id: &str, choice_id: &str) {
        self.enabled.insert(option_id.to_owned());
        self.option_choices
            .insert(option_id.to_owned(), choice_id.to_owned());
        self.recompute_derived();
    }

    pub(crate) fn select_hud_choice(&mut self, idx: usize) {
        if self.hud_choice != idx {
            self.hud_choice = idx;
            self.recompute_derived();
        }
    }

    pub(crate) fn toggle_hud_enhanced(&mut self) {
        self.hud_enhanced = !self.hud_enhanced;
        self.recompute_derived();
    }

    pub(crate) fn toggle_preview(&mut self, option_id: &str, default_split: u8) {
        if self.expanded_preview.as_deref() == Some(option_id) {
            self.expanded_preview = None;
        } else {
            self.expanded_preview = Some(option_id.to_owned());
            self.compare_split = (f32::from(default_split) / 100.0).clamp(0.1, 0.9);
        }
    }

    pub(crate) fn set_fov(&mut self, value: &str) {
        value.clone_into(&mut self.fov_value);
        self.recompute_derived();
    }

    pub(crate) fn set_fov_index(&mut self, index: f32) {
        if self.cached_fov_stops.is_empty() {
            return;
        }
        let clamped = index
            .round()
            .clamp(0.0, 64.0)
            .to_string()
            .parse::<usize>()
            .unwrap_or(0)
            .min(self.cached_fov_stops.len().saturating_sub(1));
        self.fov_value.clone_from(&self.cached_fov_stops[clamped]);
        self.recompute_derived();
    }

    pub(crate) fn step_fov(&mut self, delta: isize) {
        if self.cached_fov_stops.is_empty() {
            return;
        }
        let cur = self
            .cached_fov_stops
            .iter()
            .position(|v| v == &self.fov_value)
            .unwrap_or(0);
        let next = cur
            .saturating_add_signed(delta)
            .min(self.cached_fov_stops.len().saturating_sub(1));
        self.fov_value.clone_from(&self.cached_fov_stops[next]);
        self.recompute_derived();
    }

    pub(super) fn cached_fov_stops(&self) -> &[String] {
        &self.cached_fov_stops
    }

    pub(super) const fn cached_fps_gain(&self) -> (f64, f64) {
        self.cached_fps_gain
    }

    pub(super) fn cached_manifest(&self) -> &[ManifestEntry] {
        &self.cached_manifest
    }

    pub(super) const fn cached_total_bytes(&self) -> u64 {
        self.cached_total_bytes
    }

    fn recompute_fov_stops(&mut self) {
        self.cached_fov_stops = self.pack.fov().map_or_else(Vec::new, fov_stops);
    }

    fn recompute_derived(&mut self) {
        self.cached_fps_gain = estimate_fps_gain(&self.pack, self);
        let (manifest, total_bytes) = resolve_manifest(&self.pack, self);
        self.cached_manifest = manifest;
        self.cached_total_bytes = total_bytes;
    }
}

/// Estimates combined FPS gain `(avg_fraction, low_fraction)` matching deadlockconfig.com.
pub(crate) fn estimate_fps_gain(pack: &PackLoad, state: &CompLockState) -> (f64, f64) {
    calc_fps_gain(
        pack,
        state.hud_choice,
        &state.enabled,
        &state.option_choices,
    )
}

/// Resolves active VPK manifest + `gameinfo.gi` summary + total download bytes.
pub(crate) fn resolve_manifest(
    pack: &PackLoad,
    state: &CompLockState,
) -> (Vec<ManifestEntry>, u64) {
    let resolved = calc_manifest(
        pack,
        state.hud_choice,
        state.hud_enhanced,
        &state.fov_value,
        &state.enabled,
        &state.option_choices,
    );
    let mut list: Vec<ManifestEntry> = resolved
        .paks
        .into_iter()
        .map(|p| ManifestEntry {
            title: p.title,
            detail: p.detail,
        })
        .collect();
    list.push(ManifestEntry {
        title: "gameinfo.gi".to_owned(),
        detail: i18n::convar_count(resolved.convar_count),
    });
    (list, resolved.total_bytes)
}

#[allow(clippy::too_many_arguments)]
fn build_feed_banners<S: 'static>(
    state: &CompLockState,
    perf: &PerfState,
    p: &Palette,
    kit: &Kit,
    hooks: Hooks<S>,
    perf_hooks: performance::Hooks<S>,
) -> El {
    let mut feed = col().w_full().gap(16.0);
    if state.pack.too_old() || state.pack_store.needs_update(&state.pack) {
        let open_settings = hooks.open_settings;
        feed = feed.child(ui_kit::banner(
            "complock-update-shiv",
            Tone::Warn,
            i18n::complock_update_shiv_title(),
            Some(i18n::complock_update_shiv_body().to_owned()),
            Some((
                i18n::update_label(),
                Box::new(move |s: &mut S| open_settings(s)),
            )),
            None,
            p,
            kit,
        ));
    } else if state.pack_store.is_offline() {
        feed = feed.child(ui_kit::banner::<S>(
            "complock-offline-banner",
            Tone::Info,
            i18n::complock_offline_notice(),
            None,
            None,
            None,
            p,
            kit,
        ));
    }
    if let Some((tone, msg)) = &perf.pack_banner {
        let pw = perf_hooks.write;
        feed = feed.child(ui_kit::banner(
            "complock-pack-banner",
            *tone,
            msg.clone(),
            None,
            None,
            Some(Box::new(move |s: &mut S| pw(s).pack_banner = None)),
            p,
            kit,
        ));
    }
    feed
}

fn build_feed<S: 'static>(
    state: &CompLockState,
    perf: &PerfState,
    game_running: bool,
    p: &Palette,
    kit: &Kit,
    hooks: Hooks<S>,
    perf_hooks: performance::Hooks<S>,
) -> El {
    let lens = hooks.write;
    let pack = &state.pack;
    let mut feed = build_feed_banners(state, perf, p, kit, hooks, perf_hooks);
    if state.section.shows_base() {
        if let Some(gi) = pack.gameinfo_card() {
            feed = feed.child(cards::gameinfo_card(
                state,
                perf,
                gi,
                game_running,
                p,
                kit,
                lens,
                perf_hooks,
            ));
        }
        if let Some(hud) = pack.hud() {
            feed = feed.child(cards::hud_card(
                state,
                perf,
                Arc::clone(pack),
                hud,
                game_running,
                p,
                kit,
                lens,
                perf_hooks,
            ));
        }
    }
    for grp in pack.groups() {
        if !state.section.shows_group(&grp.id) {
            continue;
        }
        let group_opts: Vec<&PackOption> = pack
            .options()
            .iter()
            .filter(|o| o.group.as_deref() == Some(grp.id.as_str()))
            .collect();
        if !group_opts.is_empty() {
            feed = feed.child(cards::option_group(
                state,
                perf,
                pack,
                grp,
                &group_opts,
                game_running,
                p,
                kit,
                hooks,
                perf_hooks,
            ));
        }
    }
    feed.child(cards::web_configurators_card::<S>(
        perf,
        game_running,
        p,
        kit,
        hooks,
    ))
}

/// Renders the CompLock Pack Studio screen with real pack deployment and pending `gameinfo.gi` staging.
#[allow(clippy::too_many_arguments)]
pub(crate) fn view<S: 'static>(
    state: &CompLockState,
    perf: &PerfState,
    game_running: bool,
    p: &Palette,
    kit: &Kit,
    hooks: Hooks<S>,
    perf_hooks: performance::Hooks<S>,
) -> El {
    let lens = hooks.write;
    let header = cards::complock_header::<S>(state, p, kit, hooks);
    let sections = cards::section_bar(state.section, kit, lens);
    let feed = build_feed(state, perf, game_running, p, kit, hooks, perf_hooks);

    let scroll_pane = col()
        .key("complock-scroll")
        .grow(1.0)
        .h_full()
        .shrink()
        .min_h(0.0)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .child(feed.pr(14.0).pb(20.0))
        .scroll_bar_styled(ui_kit::scrollbar_style(p, kit));

    let body = row()
        .w_full()
        .grow(1.0)
        .shrink()
        .min_h(0.0)
        .gap(18.0)
        .child(scroll_pane)
        .child(fov_receipt::receipt_rail(
            state,
            perf,
            game_running,
            p,
            kit,
            lens,
            perf_hooks,
        ));

    let mut root = col().key("complock-root").w_full().h_full().child(
        col()
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .padding(22.0)
            .gap(14.0)
            .child(header)
            .child(sections)
            .child(body),
    );
    if let Some(footer) = performance::pending_footer(perf, game_running, p, kit, perf_hooks) {
        root = root.child(footer);
    }
    root
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn damage_anim_tracks_live_section_reset_and_window_visibility() {
        let mut state = CompLockState::new();
        assert!(state.damage_anim.pixels_for("vanilla").is_none());

        state.enter_live();
        assert!(state.damage_anim.pixels_for("vanilla").is_some());

        state.section = CompLockSection::Effects;
        state.sync_damage_anim();
        assert!(state.damage_anim.pixels_for("vanilla").is_none());

        state.reset_defaults();
        assert_eq!(state.section, CompLockSection::All);
        assert!(state.damage_anim.pixels_for("vanilla").is_some());

        state.set_window_visible(false);
        assert!(state.damage_anim.pixels_for("vanilla").is_none());

        state.set_window_visible(true);
        assert!(state.damage_anim.pixels_for("vanilla").is_some());
    }

    #[test]
    fn complock_intro_sentence_has_all_five_links_across_all_locales() {
        let _i18n_guard = crate::tests::lock_i18n();
        let expected_urls = [
            shiv_core::complock::HOPPCX_URL,
            shiv_core::complock::JCSTANI_URL,
            shiv_core::complock::SITE_URL,
            shiv_core::complock::DISCORD_URL,
            shiv_core::complock::KOFI_URL,
        ];
        for locale in i18n::locales() {
            let id = locale.id();
            i18n::apply_locale(crate::i18n::LangPref::Fixed(id));
            let (sentence, links) = cards::build_complock_intro();
            assert!(!sentence.is_empty(), "empty sentence for locale {id}");
            assert!(
                !sentence.contains("{{") && !sentence.contains("}}"),
                "unexpanded placeholder in locale {id}: {sentence}"
            );
            assert_eq!(links.len(), 5, "expected 5 links in locale {id}");
            for url in expected_urls {
                assert!(
                    links.iter().any(|(_, u)| *u == url),
                    "missing {url} in locale {id}"
                );
            }
            for (range, url) in &links {
                assert!(
                    sentence.is_char_boundary(range.start),
                    "start boundary {id}"
                );
                assert!(sentence.is_char_boundary(range.end), "end boundary {id}");
                assert!(
                    !sentence[range.clone()].is_empty(),
                    "empty label for {url} in {id}"
                );
            }
        }
    }
}
