//! CompLock Pack Studio powered by `rune-kit` (`Slider`, `Switch`, `RollingText`, `SegmentedControl`, `Button`) and `rune-i18n`.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use rune::tok::{TextStyle, radius, type_};
use rune::{Curve, Easing, El, ScrollSpec, SurfaceFit, col, el, icon, row, spacer, text};
use rune_kit::{
    Button, ButtonVariant, Collapsible, ControlSize, Divider, Kit, RollingText, SegmentedControl,
    Slider, Switch,
};
use shiv_app::format::fmt_size;
use shiv_app::pack_store::PackStore;
use shiv_app::runtime::{open_system_link, spawn_open_link};
use shiv_app::thumbs::{PixelBuffer, Shape};
use shiv_core::complock::{
    BuilderPak, Choice, Fov, GameinfoCard, HITSOUND_BUILDER_URL, HOPPCX_URL, HPBAR_BUILDER_URL,
    Hud, JCSTANI_URL, KOFI_URL, PackLoad, PackOption, SITE_URL, site_url,
};

use crate::i18n;
use crate::icons;
use crate::performance::{self, PerfState};
use crate::samples;
use crate::theme::Palette;
use crate::thumbs_pool::{ThumbPixels, ThumbPool};
use crate::ui_kit::{self};

const STOCK_ASPECT: f64 = 16.0 / 9.0;
const PREVIEW_W: f32 = 512.0;
const PREVIEW_H: f32 = 288.0;
const PREVIEW_CACHE_CAP: usize = 18;
const PREVIEW_BUDGET: usize = 4 * 1024 * 1024;

const KICKER: TextStyle = TextStyle::new(10.5, 700.0).mono().tracking(0.8);
const PAGE_TITLE: TextStyle = TextStyle::new(22.0, 700.0);
const CARD_TITLE: TextStyle = TextStyle::new(14.5, 650.0);
const BIG_METRIC: TextStyle = TextStyle::new(24.0, 700.0).mono();
const METRIC: TextStyle = TextStyle::new(12.5, 650.0).mono();
const MICRO_MONO: TextStyle = TextStyle::new(10.5, 600.0).mono();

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
    const ALL: [Self; 4] = [Self::All, Self::Base, Self::Effects, Self::Physics];

    fn label(self) -> &'static str {
        match self {
            Self::All => i18n::section_all(),
            Self::Base => i18n::section_base(),
            Self::Effects => i18n::section_effects(),
            Self::Physics => i18n::section_physics(),
        }
    }

    fn shows_base(self) -> bool {
        matches!(self, Self::All | Self::Base)
    }

    fn shows_group(self, group_id: &str) -> bool {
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
pub(crate) struct CompLockState {
    pub(crate) pack_store: Arc<PackStore>,
    pub(crate) pack: Arc<PackLoad>,
    pub(crate) section: CompLockSection,
    pub(crate) fov_value: String,
    pub(crate) hud_choice: usize,
    pub(crate) enabled: BTreeSet<String>,
    pub(crate) option_choices: BTreeMap<String, String>,
    pub(crate) collapsed_groups: BTreeSet<String>,
    pub(crate) expanded_preview: Option<String>,
    pub(crate) hud_gallery_open: bool,
    pub(crate) compare_split: f32,
    pub(crate) preview_pool: ThumbPool,
    pub(crate) preview_pixels: ThumbPixels,
}

impl CompLockState {
    pub(crate) fn with_store(pack_store: Arc<PackStore>) -> Self {
        let pack = pack_store.current();
        let preview_pool =
            ThumbPool::with_shape("shiv-rune-preview", PREVIEW_BUDGET, 2, Shape::Fit(960, 540));
        let mut state = Self {
            pack_store,
            pack,
            section: CompLockSection::All,
            fov_value: String::new(),
            hud_choice: 0,
            enabled: BTreeSet::new(),
            option_choices: BTreeMap::new(),
            collapsed_groups: BTreeSet::new(),
            expanded_preview: None,
            hud_gallery_open: false,
            compare_split: 0.50,
            preview_pool,
            preview_pixels: ThumbPixels::new(PREVIEW_CACHE_CAP),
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
        self.hud_gallery_open = hud_gallery;
        self.compare_split = split.clamp(0.0, 1.0);
        samples::seed_complock_previews(&mut self.preview_pixels, &self.pack);
    }

    pub(crate) fn sync_from_store(&mut self) {
        self.pack = self.pack_store.current();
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
        self.preview_pool.clear();
        self.preview_pixels.clear_and_trim();
    }

    pub(crate) fn toggle_option(&mut self, id: &str) {
        if !self.enabled.remove(id) {
            self.enabled.insert(id.to_owned());
        }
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
    }

    pub(crate) fn set_fov_index(&mut self, index: f32) {
        let Some(fov) = self.pack.fov() else {
            return;
        };
        let stops = fov_stops(fov);
        if stops.is_empty() {
            return;
        }
        let clamped = index
            .round()
            .clamp(0.0, 64.0)
            .to_string()
            .parse::<usize>()
            .unwrap_or(0)
            .min(stops.len().saturating_sub(1));
        self.fov_value.clone_from(&stops[clamped]);
    }

    pub(crate) fn step_fov(&mut self, delta: isize) {
        let Some(fov) = self.pack.fov() else {
            return;
        };
        let stops = fov_stops(fov);
        if stops.is_empty() {
            return;
        }
        let cur = stops.iter().position(|v| v == &self.fov_value).unwrap_or(0);
        let next = cur
            .saturating_add_signed(delta)
            .min(stops.len().saturating_sub(1));
        self.fov_value.clone_from(&stops[next]);
    }
}

/// Ordered FOV discrete values (`["0", "1.85", ..., "2.60"]`).
pub(crate) fn fov_stops(fov: &Fov) -> Vec<String> {
    let mut values = vec!["0".to_owned()];
    if fov.by <= 0.0 || fov.to < fov.from {
        return values;
    }
    let mut i = 0_u32;
    loop {
        let v = fov.from + f64::from(i) * fov.by;
        if v > fov.to + 1e-6 || i > 64 {
            break;
        }
        values.push(format!("{v:.2}"));
        i += 1;
    }
    values
}

pub(crate) fn fov_ratio(value: &str) -> f64 {
    value
        .trim()
        .parse::<f64>()
        .ok()
        .filter(|&v| v > 0.0)
        .unwrap_or(STOCK_ASPECT)
}

/// Horizontal FOV in degrees given CompLock's 90 deg 4:3 base camera (`2 * atan(0.75 * ratio)`).
pub(crate) fn fov_degrees(value: &str) -> u32 {
    let deg = (2.0 * (0.75 * fov_ratio(value)).atan().to_degrees())
        .round()
        .clamp(60.0, 180.0);
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    {
        deg as u32
    }
}

/// Scale factor applied to the widest `src_at` preview image so it frames the picked FOV.
pub(crate) fn fov_zoom_scale(value: &str, src_at: f64) -> f32 {
    let scale = src_at / fov_ratio(value);
    #[allow(clippy::cast_possible_truncation)]
    (scale.clamp(1.0, 2.2) as f32)
}

/// Fraction of preview width/height corresponding to stock `16:9` inside the current FOV frame.
pub(crate) fn fov_stock_box_ratio(value: &str) -> f32 {
    let ratio = STOCK_ASPECT / fov_ratio(value);
    #[allow(clippy::cast_possible_truncation)]
    (ratio.clamp(0.45, 1.0) as f32)
}

fn parse_pct(raw: Option<&str>) -> f64 {
    let Some(s) = raw else {
        return 0.0;
    };
    let s = s.trim();
    let (sign, rest) = if let Some(r) = s.strip_prefix('+') {
        (1.0, r)
    } else if let Some(r) = s.strip_prefix('-').or_else(|| s.strip_prefix('\u{2212}')) {
        (-1.0, r)
    } else {
        (1.0, s)
    };
    let num = rest
        .strip_suffix('%')
        .unwrap_or(rest)
        .trim()
        .parse::<f64>()
        .unwrap_or(0.0);
    sign * num / 100.0
}

fn mul_factor(
    into: &mut (f64, f64),
    avg: Option<&str>,
    low: Option<&str>,
    by_avg: Option<&str>,
    by_low: Option<&str>,
) -> bool {
    let fa = (1.0 + parse_pct(avg)) / (1.0 + parse_pct(by_avg));
    let fl = (1.0 + parse_pct(low)) / (1.0 + parse_pct(by_low));
    into.0 *= fa;
    into.1 *= fl;
    (fa - 1.0).abs() > 1e-9 || (fl - 1.0).abs() > 1e-9
}

/// Estimates combined FPS gain `(avg_fraction, low_fraction)` matching deadlockconfig.com.
pub(crate) fn estimate_fps_gain(pack: &PackLoad, state: &CompLockState) -> (f64, f64) {
    let mut base = (1.0_f64, 1.0_f64);
    let mut more = (1.0_f64, 1.0_f64);
    let mut count = 0_u32;

    if let Some(hud) = pack.hud() {
        let _ = mul_factor(
            &mut base,
            hud.avg.as_deref(),
            hud.low.as_deref(),
            None,
            None,
        );
        if let Some(picked) = hud.choices.get(state.hud_choice) {
            let def = hud
                .choices
                .iter()
                .find(|c| c.default)
                .or_else(|| hud.choices.first());
            if mul_factor(
                &mut more,
                picked.est_avg.as_deref().or(picked.avg.as_deref()),
                picked.est_low.as_deref().or(picked.low.as_deref()),
                def.and_then(|d| d.est_avg.as_deref().or(d.avg.as_deref())),
                def.and_then(|d| d.est_low.as_deref().or(d.low.as_deref())),
            ) {
                count += 1;
            }
        }
    }

    if let Some(gi) = pack.gameinfo_card() {
        let _ = mul_factor(&mut base, gi.avg.as_deref(), gi.low.as_deref(), None, None);
    }

    for opt in pack.options() {
        if !state.enabled.contains(&opt.id) {
            continue;
        }
        let picked = state
            .option_choices
            .get(&opt.id)
            .and_then(|cid| opt.choices.iter().find(|c| &c.id == cid));
        let (avg, low) = if let Some(c) = picked
            && (c.avg.is_some() || c.low.is_some())
        {
            (
                c.est_avg.as_deref().or(c.avg.as_deref()),
                c.est_low.as_deref().or(c.low.as_deref()),
            )
        } else {
            (
                opt.est_avg.as_deref().or(opt.avg.as_deref()),
                opt.est_low.as_deref().or(opt.low.as_deref()),
            )
        };
        if mul_factor(&mut more, avg, low, None, None) {
            count += 1;
        }
    }

    let (pow_avg, pow_low) = if let Some(s) = pack.est_scale()
        && s.n > 1.0
    {
        let c = f64::from(count);
        let t = ((c - 1.0) / (s.n - 1.0)).clamp(0.0, 1.0);
        (1.0 + (s.avg - 1.0) * t, 1.0 + (s.low - 1.0) * t)
    } else {
        (1.0, 1.0)
    };

    (
        base.0 * more.0.powf(pow_avg) - 1.0,
        base.1 * more.1.powf(pow_low) - 1.0,
    )
}

pub(crate) fn format_signed_pct(frac: f64) -> String {
    if frac < -1e-4 {
        format!("\u{2212}{:.1}%", frac.abs() * 100.0)
    } else {
        format!("+{:.1}%", frac.abs() * 100.0)
    }
}

/// Resolves active VPK manifest + `gameinfo.gi` summary + total download bytes.
pub(crate) fn resolve_manifest(
    pack: &PackLoad,
    state: &CompLockState,
) -> (Vec<ManifestEntry>, u64) {
    let mut list = Vec::new();
    let mut total_bytes = 0_u64;

    if let Some(hud) = pack.hud()
        && let Some(pak) = hud.pak_of_choice(state.hud_choice)
    {
        let bytes = pak.download_size();
        total_bytes += bytes;
        list.push(ManifestEntry {
            title: pak.title.clone(),
            detail: fmt_size(Some(bytes)),
        });
    }

    let mut convar_count = pack.entries().len();
    for opt in pack.options() {
        if !state.enabled.contains(&opt.id) {
            continue;
        }
        let picked = state
            .option_choices
            .get(&opt.id)
            .and_then(|cid| opt.choices.iter().find(|c| &c.id == cid));
        if let Some(pak) = opt
            .pak
            .as_ref()
            .or_else(|| picked.and_then(|c| c.pak.as_ref()))
        {
            let bytes = pak.download_size();
            total_bytes += bytes;
            list.push(ManifestEntry {
                title: pak.title.clone(),
                detail: fmt_size(Some(bytes)),
            });
        }
        convar_count += opt.convars.len();
        if let Some(c) = picked {
            convar_count += c.convars.len();
        }
    }

    if let Some(fov) = pack.fov()
        && state.fov_value != fov.default
    {
        convar_count += 1;
    }

    list.push(ManifestEntry {
        title: "gameinfo.gi".to_owned(),
        detail: i18n::convar_count(convar_count),
    });

    (list, total_bytes)
}

#[allow(clippy::too_many_arguments)]
fn build_feed<S: 'static>(
    state: &CompLockState,
    perf: &PerfState,
    game_running: bool,
    p: &Palette,
    kit: &Kit,
    lens: fn(&mut S) -> &mut CompLockState,
    perf_hooks: performance::Hooks<S>,
) -> El {
    let pack = &state.pack;
    let mut feed = col().w_full().gap(16.0);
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
    if state.section.shows_base() {
        if let Some(gi) = pack.gameinfo_card() {
            feed = feed.child(gameinfo_card(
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
            feed = feed.child(hud_card(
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
            feed = feed.child(option_group(
                state,
                perf,
                pack,
                grp,
                &group_opts,
                game_running,
                p,
                kit,
                lens,
                perf_hooks,
            ));
        }
    }
    feed.child(web_configurators_card::<S>(perf, p, kit))
}

/// Renders the CompLock Pack Studio screen with real pack deployment and pending `gameinfo.gi` staging.
#[allow(clippy::too_many_arguments)]
pub(crate) fn view<S: 'static>(
    state: &CompLockState,
    perf: &PerfState,
    game_running: bool,
    p: &Palette,
    kit: &Kit,
    lens: fn(&mut S) -> &mut CompLockState,
    perf_hooks: performance::Hooks<S>,
) -> El {
    let pack = &state.pack;
    let header = complock_header::<S>(pack, p, kit);
    let sections = section_bar(state.section, kit, lens);
    let feed = build_feed(state, perf, game_running, p, kit, lens, perf_hooks);

    let scroll_pane = col()
        .key("complock-scroll")
        .grow(1.0)
        .h_full()
        .shrink()
        .min_h(0.0)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .child(feed.pb(20.0));

    let body = row()
        .w_full()
        .grow(1.0)
        .shrink()
        .min_h(0.0)
        .gap(18.0)
        .child(scroll_pane)
        .child(receipt_rail(
            state,
            perf,
            pack,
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

fn section_bar<S: 'static>(
    active_section: CompLockSection,
    kit: &Kit,
    lens: fn(&mut S) -> &mut CompLockState,
) -> El {
    let labels: Vec<&'static str> = CompLockSection::ALL
        .into_iter()
        .map(CompLockSection::label)
        .collect();
    let idx = CompLockSection::ALL
        .iter()
        .position(|&sec| sec == active_section)
        .unwrap_or(0);
    el().key("complock-sections").child(
        SegmentedControl::new(&labels, Some(idx))
            .fit()
            .as_tabs()
            .on_pick(move |s: &mut S, i, _| {
                if let Some(&sec) = CompLockSection::ALL.get(i) {
                    lens(s).section = sec;
                }
            })
            .build(kit),
    )
}

fn open_url_btn<S: 'static>(
    key: &'static str,
    label: &'static str,
    url: &'static str,
    kit: &Kit,
) -> El {
    el().key(key).child(
        Button::new(label)
            .variant(ButtonVariant::Ghost)
            .control_size(ControlSize::Regular)
            .on_press(move |_: &mut S| {
                spawn_open_link(
                    "shiv-rune-link",
                    url.to_owned(),
                    Arc::new(open_system_link),
                    |_| {},
                );
            })
            .build(kit),
    )
}

fn complock_header<S: 'static>(pack: &PackLoad, p: &Palette, kit: &Kit) -> El {
    let mut header = row().w_full().gap(8.0).center_y().child(
        col()
            .grow(1.0)
            .min_w(0.0)
            .shrink()
            .gap(3.0)
            .child(text(i18n::complock_title()).font(PAGE_TITLE).color(p.text))
            .child(
                text(i18n::complock_subtitle())
                    .font(type_::BODY)
                    .color(p.text_muted)
                    .w_full()
                    .wrap(),
            ),
    );

    header = header
        .child(open_url_btn::<S>("cl-hoppcx", "HoppCX", HOPPCX_URL, kit))
        .child(open_url_btn::<S>("cl-jcstani", "jcStani", JCSTANI_URL, kit))
        .child(open_url_btn::<S>("cl-kofi", "Sponsoring", KOFI_URL, kit));

    if !pack.game().is_empty() {
        header = header.child(
            el().h(30.0)
                .px(12.0)
                .center()
                .radius(radius::SM)
                .fill(p.pill)
                .border(1.0, p.border)
                .child(
                    text(i18n::build_pill(pack.game(), pack.fetched()))
                        .font(MICRO_MONO)
                        .color(p.text_muted),
                ),
        );
    }

    header.child(
        el().key("complock-site-link").child(
            Button::new(i18n::open_site())
                .variant(ButtonVariant::Outline)
                .control_size(ControlSize::Regular)
                .on_press(|_: &mut S| {
                    spawn_open_link(
                        "shiv-rune-link",
                        SITE_URL.to_owned(),
                        Arc::new(open_system_link),
                        |_| {},
                    );
                })
                .build(kit),
        ),
    )
}

#[allow(clippy::too_many_arguments)]
fn option_group<S: 'static>(
    state: &CompLockState,
    perf: &PerfState,
    pack: &Arc<PackLoad>,
    grp: &shiv_core::complock::Group,
    group_opts: &[&PackOption],
    game_running: bool,
    p: &Palette,
    kit: &Kit,
    lens: fn(&mut S) -> &mut CompLockState,
    perf_hooks: performance::Hooks<S>,
) -> El {
    let group_id = grp.id.clone();
    let open = !state.collapsed_groups.contains(&group_id);
    let active_in_group = group_opts
        .iter()
        .filter(|o| state.enabled.contains(&o.id))
        .count();
    let title = i18n::group_title(&grp.id, &grp.title).into_owned();
    let desc = i18n::group_desc(&grp.id, &grp.text).into_owned();

    let mut cards = col().w_full().gap(10.0).pt(6.0).child(
        text(desc)
            .font(type_::LABEL)
            .color(p.text_muted)
            .w_full()
            .wrap(),
    );
    for opt in group_opts {
        cards = cards.child(option_card(
            state,
            perf,
            Arc::clone(pack),
            opt,
            game_running,
            p,
            kit,
            lens,
            perf_hooks,
        ));
    }

    el().key(format!("group-{}", grp.id))
        .w_full()
        .pt(4.0)
        .child(
            Collapsible::new(title, open)
                .arrow_always()
                .arrow_end()
                .trailing(
                    el().px(8.0)
                        .py(2.0)
                        .radius(4.0)
                        .fill(if active_in_group > 0 {
                            p.accent_soft
                        } else {
                            p.pill
                        })
                        .border(
                            1.0,
                            if active_in_group > 0 {
                                p.accent.alpha(0.35)
                            } else {
                                p.border
                            },
                        )
                        .child(
                            text(format!("{active_in_group}/{}", group_opts.len()))
                                .font(MICRO_MONO)
                                .color(if active_in_group > 0 {
                                    p.accent
                                } else {
                                    p.text_subtle
                                }),
                        ),
                )
                .child(cards)
                .on_toggle(move |s: &mut S| lens(s).toggle_group_collapsed(&group_id))
                .build(kit),
        )
}

#[allow(clippy::too_many_arguments)]
fn gameinfo_card<S: 'static>(
    state: &CompLockState,
    perf: &PerfState,
    gi: &GameinfoCard,
    game_running: bool,
    p: &Palette,
    kit: &Kit,
    lens: fn(&mut S) -> &mut CompLockState,
    perf_hooks: performance::Hooks<S>,
) -> El {
    let pw = perf_hooks.write;
    let pack_arc = Arc::clone(&state.pack);
    let fov_val = state.fov_value.clone();
    let stage_btn = el().key("cl-stage-gameinfo").child(
        Button::new(if perf.complock_active_on_disk {
            "Re-stage gameinfo.gi"
        } else {
            "Stage gameinfo.gi"
        })
        .variant(ButtonVariant::Outline)
        .control_size(ControlSize::Regular)
        .on_press(move |s: &mut S| pw(s).stage_complock_profile(&pack_arc, &fov_val))
        .build(kit),
    );
    let mut undo_btn = Button::new("Undo gameinfo.gi")
        .variant(ButtonVariant::Ghost)
        .control_size(ControlSize::Regular)
        .on_press(move |s: &mut S| performance::restore_gameinfo(s, perf_hooks));
    if !perf.has_gameinfo_backup || game_running || perf.applying {
        undo_btn = undo_btn.state(rune_kit::State::Disabled);
    }

    let mut card = col()
        .key("card-gameinfo")
        .w_full()
        .padding(18.0)
        .gap(14.0)
        .radius(radius::MD)
        .fill(p.surface)
        .border(1.0, p.border)
        .child(
            row()
                .w_full()
                .gap(12.0)
                .center_y()
                .child(el().grow(1.0).min_w(0.0).child(card_header_row(
                    &gi.title,
                    gi.text.as_deref(),
                    gi.avg.as_deref(),
                    gi.low.as_deref(),
                    Some(i18n::always_included()),
                    p,
                )))
                .child(
                    row()
                        .gap(6.0)
                        .center_y()
                        .child(stage_btn)
                        .child(el().key("cl-undo-gameinfo").child(undo_btn.build(kit))),
                ),
        );

    if let Some(fov) = &gi.fov {
        card = card.child(fov_studio(state, fov, p, kit, lens));
    }

    card
}

fn fov_studio<S: 'static>(
    state: &CompLockState,
    fov: &Fov,
    p: &Palette,
    kit: &Kit,
    lens: fn(&mut S) -> &mut CompLockState,
) -> El {
    let stops = fov_stops(fov);
    let current = if stops.iter().any(|s| s == &state.fov_value) {
        state.fov_value.as_str()
    } else {
        fov.default.as_str()
    };
    let deg = fov_degrees(current);
    let cur_idx = stops.iter().position(|s| s == current).unwrap_or(0);
    #[allow(clippy::cast_precision_loss)]
    let max_idx = stops.len().saturating_sub(1) as f32;
    #[allow(clippy::cast_precision_loss)]
    let cur_idx_f = cur_idx as f32;

    let slider = el().key("fov-slider-box").child(
        Slider::new("fov-slider", cur_idx_f)
            .range(0.0..=max_idx.max(1.0))
            .step(1.0)
            .width(PREVIEW_W)
            .hide_label()
            .label(i18n::field_of_view())
            .value_text(format!("{deg}\u{00b0} ({current})"))
            .on_change(move |s: &mut S, val, _| lens(s).set_fov_index(val))
            .build(kit),
    );

    col()
        .w_full()
        .gap(10.0)
        .pt(8.0)
        .child(Divider::horizontal().build(kit))
        .child(
            row()
                .w_full()
                .center_y()
                .child(
                    text(i18n::field_of_view())
                        .font(KICKER)
                        .color(p.text_subtle),
                )
                .child(spacer())
                .child(
                    text(format!("{current} ({deg}\u{00b0})"))
                        .font(MICRO_MONO)
                        .color(p.text_muted),
                ),
        )
        .child(fov_viewport(state, fov, current, p))
        .child(slider)
        .child(fov_controls(&stops, fov, current, p, kit, lens))
}

fn fov_viewport(state: &CompLockState, fov: &Fov, current: &str, p: &Palette) -> El {
    let deg = fov_degrees(current);
    let delta_deg = deg.saturating_sub(fov_degrees("0"));
    let src_at = fov.src_at.unwrap_or(2.6);
    let zoom = fov_zoom_scale(current, src_at);
    let stock_ratio = fov_stock_box_ratio(current);

    let mut inner_img = el()
        .key("fov-preview-img")
        .w(PREVIEW_W)
        .h(PREVIEW_H)
        .fill(p.sunken)
        .scale(zoom)
        .scale_motion(Curve::tween(0.18, Easing::EASE_OUT));

    if let Some(src) = fov.src.as_deref()
        && let Some(url) = site_url(src)
    {
        if let Some(px) = state.preview_pixels.get(&url) {
            inner_img = inner_img.pixels_fit(px, SurfaceFit::Fill);
        } else {
            state.preview_pool.request(&url);
        }
    }

    let mut viewport = el()
        .key("fov-viewport")
        .w(PREVIEW_W)
        .h(PREVIEW_H)
        .clip_rounded(radius::SM)
        .fill(p.sunken)
        .border(1.0, p.border_strong)
        .child(inner_img);

    if current != "0" && stock_ratio < 0.995 {
        let box_w = PREVIEW_W * stock_ratio;
        let box_h = PREVIEW_H * stock_ratio;
        let left = (PREVIEW_W - box_w) * 0.5;
        let top = (PREVIEW_H - box_h) * 0.5;
        viewport = viewport.child(
            el().absolute(left, top)
                .size(box_w, box_h)
                .border(1.5, p.accent)
                .border_dash(6.0, 4.0)
                .child(
                    el().absolute(6.0, 6.0)
                        .px(6.0)
                        .py(2.0)
                        .radius(3.0)
                        .fill(p.sunken.alpha(0.86))
                        .child(text(i18n::stock_16_9()).font(MICRO_MONO).color(p.accent)),
                ),
        );
    }

    let telemetry = row()
        .absolute(10.0, PREVIEW_H - 36.0)
        .px(10.0)
        .py(4.0)
        .gap(10.0)
        .center_y()
        .radius(4.0)
        .fill(p.sunken.alpha(0.88))
        .border(1.0, p.border_strong)
        .child(text(format!("{deg}\u{00b0}")).font(METRIC).color(p.text))
        .child(
            text(i18n::over_stock_deg(delta_deg))
                .font(MICRO_MONO)
                .color(if delta_deg > 0 { p.ok } else { p.text_muted }),
        )
        .child(
            text(format!("{} {current}", fov.cvar))
                .font(MICRO_MONO)
                .color(p.accent),
        );
    viewport.child(telemetry)
}

fn fov_controls<S: 'static>(
    stops: &[String],
    fov: &Fov,
    current: &str,
    p: &Palette,
    kit: &Kit,
    lens: fn(&mut S) -> &mut CompLockState,
) -> El {
    let deg = fov_degrees(current);
    let last_val = stops.last().map_or("2.60", String::as_str);
    row()
        .w(PREVIEW_W)
        .gap(8.0)
        .center_y()
        .child(fov_preset_btn(
            "fov-stock",
            i18n::stock_label(),
            "0",
            current,
            kit,
            lens,
        ))
        .child(fov_preset_btn(
            "fov-default",
            i18n::complock_preset(),
            &fov.default,
            current,
            kit,
            lens,
        ))
        .child(fov_preset_btn(
            "fov-widest",
            i18n::widest_preset(),
            last_val,
            current,
            kit,
            lens,
        ))
        .child(spacer())
        .child(
            el().key("fov-minus").child(
                Button::new("-")
                    .variant(ButtonVariant::Neutral)
                    .control_size(ControlSize::Regular)
                    .on_press(move |s: &mut S| lens(s).step_fov(-1))
                    .build(kit),
            ),
        )
        .child(
            RollingText::new("fov-deg-roll", format!("{deg}\u{00b0}"))
                .value(f64::from(deg))
                .font(METRIC)
                .color(p.text)
                .build(kit),
        )
        .child(
            el().key("fov-plus").child(
                Button::new("+")
                    .variant(ButtonVariant::Neutral)
                    .control_size(ControlSize::Regular)
                    .on_press(move |s: &mut S| lens(s).step_fov(1))
                    .build(kit),
            ),
        )
}

fn fov_preset_btn<S: 'static>(
    key: &'static str,
    label: &'static str,
    target: &str,
    current: &str,
    kit: &Kit,
    lens: fn(&mut S) -> &mut CompLockState,
) -> El {
    let active = current == target;
    let val = target.to_owned();
    el().key(key).child(
        Button::new(label)
            .variant(if active {
                ButtonVariant::Submit
            } else {
                ButtonVariant::Neutral
            })
            .control_size(ControlSize::Regular)
            .on_press(move |s: &mut S| lens(s).set_fov(&val))
            .build(kit),
    )
}

#[allow(clippy::too_many_arguments)]
fn hud_card<S: 'static>(
    state: &CompLockState,
    perf: &PerfState,
    pack: Arc<PackLoad>,
    hud: &Hud,
    game_running: bool,
    p: &Palette,
    kit: &Kit,
    lens: fn(&mut S) -> &mut CompLockState,
    perf_hooks: performance::Hooks<S>,
) -> El {
    let mut choices_row = row().w_full().gap(10.0);
    for (idx, choice) in hud.choices.iter().enumerate() {
        let active = state.hud_choice == idx;
        choices_row = choices_row.child(damage_choice_card(
            state,
            choice,
            active,
            p,
            move |s: &mut S| lens(s).hud_choice = idx,
        ));
    }

    let hud_pak_action = hud.pak_of_choice(state.hud_choice).map_or_else(el, |pak| {
        performance::pack_action_button(
            perf,
            "complock-hud",
            &hud.title,
            pak,
            &state.fov_value,
            pack,
            game_running,
            p,
            kit,
            perf_hooks,
        )
    });

    let shots_open = state.hud_gallery_open;
    let mut header_actions = row().gap(8.0).center_y();
    if !hud.shots.is_empty() {
        header_actions = header_actions.child(
            el().key("hud-gallery-toggle").child(
                Button::new(if shots_open {
                    i18n::hud_shots_hide()
                } else {
                    i18n::hud_shots_show()
                })
                .variant(if shots_open {
                    ButtonVariant::Outline
                } else {
                    ButtonVariant::Neutral
                })
                .control_size(ControlSize::Regular)
                .on_press(move |s: &mut S| {
                    let c = lens(s);
                    c.hud_gallery_open = !c.hud_gallery_open;
                })
                .build(kit),
            ),
        );
    }
    header_actions = header_actions.child(hud_pak_action);

    let mut card = col()
        .key("card-hud")
        .w_full()
        .padding(18.0)
        .gap(12.0)
        .radius(radius::MD)
        .fill(p.surface)
        .border(1.0, p.border)
        .child(
            row()
                .w_full()
                .gap(12.0)
                .center_y()
                .child(el().grow(1.0).min_w(0.0).child(card_header_row(
                    &hud.title,
                    hud.text.as_deref(),
                    hud.avg.as_deref(),
                    hud.low.as_deref(),
                    Some(i18n::always_included()),
                    p,
                )))
                .child(header_actions),
        )
        .child(
            text(i18n::damage_numbers())
                .font(KICKER)
                .color(p.text_subtle),
        )
        .child(choices_row);

    if shots_open && !hud.shots.is_empty() {
        card = card.child(hud_shots_strip(state, hud, p));
    }

    card
}

fn damage_choice_card<S: 'static>(
    state: &CompLockState,
    choice: &Choice,
    active: bool,
    p: &Palette,
    on_pick: impl Fn(&mut S) + 'static,
) -> El {
    let mut poster_box = el()
        .w_full()
        .h(116.0)
        .clip_rounded(radius::SM)
        .fill(p.sunken)
        .border(1.0, if active { p.accent } else { p.border });

    if let Some(poster) = choice.poster.as_deref()
        && let Some(url) = site_url(poster)
    {
        if let Some(px) = state.preview_pixels.get(&url) {
            poster_box = poster_box.pixels_fit(px, SurfaceFit::Fill);
        } else {
            state.preview_pool.request(&url);
        }
    }

    let gain = match (choice.avg.as_deref(), choice.low.as_deref()) {
        (Some(a), Some(l)) => Some(format!("{a} avg  /  {l} 1% low")),
        (Some(a), None) => Some(format!("{a} avg")),
        _ => None,
    };

    let mut title_row = row().w_full().gap(6.0).center_y().child(
        text(choice.title.clone())
            .font(type_::LABEL)
            .color(if active { p.accent } else { p.text })
            .grow(1.0)
            .min_w(0.0)
            .shrink()
            .truncate(),
    );
    if let Some(raw_clip) = choice.clip_mp4.as_deref().or(choice.clip_webm.as_deref())
        && let Some(clip_url) = site_url(raw_clip)
    {
        title_row = title_row.child(
            el().key(format!("dmg-clip-{}", choice.id))
                .size(22.0, 22.0)
                .center()
                .cursor(rune::Cursor::Pointer)
                .radius(4.0)
                .fill(p.pill)
                .border(1.0, p.border)
                .hover_fill(p.pill_hover)
                .label(i18n::complock_damage_preview_watch_clip())
                .help(i18n::complock_damage_preview_watch_clip())
                .child(icon(&icons::EXTERNAL, 11.0).color(p.text_muted))
                .on_press(move |_: &mut S| {
                    spawn_open_link(
                        "shiv-rune-clip",
                        clip_url.clone(),
                        Arc::new(open_system_link),
                        |_| {},
                    );
                }),
        );
    }

    let mut card = col()
        .key(format!("dmg-card-{}", choice.id))
        .grow(1.0)
        .min_w(0.0)
        .padding(10.0)
        .gap(8.0)
        .cursor(rune::Cursor::Pointer)
        .radius(radius::SM)
        .fill(if active { p.surface_raised } else { p.sunken })
        .border(
            if active { 1.5 } else { 1.0 },
            if active { p.accent } else { p.border },
        )
        .hover_fill(p.surface_raised)
        .child(poster_box)
        .child(title_row);

    if let Some(g) = gain {
        card = card.child(text(g).font(MICRO_MONO).color(p.ok));
    }

    card.on_press(on_pick)
}

fn hud_shots_strip(state: &CompLockState, hud: &Hud, p: &Palette) -> El {
    let mut rows = col().w_full().gap(10.0);
    for chunk in hud.shots.chunks(4) {
        let mut strip = row().w_full().gap(10.0);
        for shot in chunk {
            let mut img_box = el()
                .w_full()
                .h(92.0)
                .radius(radius::SM)
                .fill(p.sunken)
                .border(1.0, p.border);
            if let Some(url) = site_url(&shot.src) {
                if let Some(px) = state.preview_pixels.get(&url) {
                    img_box = img_box.pixels_fit(px, SurfaceFit::Fit);
                } else {
                    state.preview_pool.request(&url);
                }
            }
            strip = strip.child(
                col()
                    .grow(1.0)
                    .min_w(0.0)
                    .shrink()
                    .gap(5.0)
                    .child(img_box)
                    .child(
                        text(shot.title.clone())
                            .font(type_::LABEL)
                            .color(p.text)
                            .w_full()
                            .truncate(),
                    )
                    .child(
                        text(shot.caption.clone())
                            .font(MICRO_MONO)
                            .color(p.text_muted)
                            .w_full()
                            .wrap(),
                    ),
            );
        }
        rows = rows.child(strip);
    }
    rows
}

fn option_installed_on_disk(opt_id: &str, perf: &PerfState) -> bool {
    if opt_id == "hpbars" && perf.builder_hpbars.is_some() {
        return true;
    }
    perf.installed_packs
        .get(&format!("complock-{opt_id}"))
        .is_some_and(|info| info.enabled)
}

#[allow(clippy::too_many_arguments)]
fn option_card<S: 'static>(
    state: &CompLockState,
    perf: &PerfState,
    pack: Arc<PackLoad>,
    opt: &PackOption,
    game_running: bool,
    p: &Palette,
    kit: &Kit,
    lens: fn(&mut S) -> &mut CompLockState,
    perf_hooks: performance::Hooks<S>,
) -> El {
    let installed_on_disk = option_installed_on_disk(&opt.id, perf);
    let enabled = state.enabled.contains(&opt.id) || installed_on_disk;
    let preview_open = state.expanded_preview.as_deref() == Some(opt.id.as_str());

    let mut card = col()
        .key(format!("opt-{}", opt.id))
        .w_full()
        .padding(16.0)
        .gap(10.0)
        .radius(radius::MD)
        .fill(if enabled { p.surface_raised } else { p.surface })
        .border_sides(
            [1.0, 1.0, 1.0, if enabled { 3.0 } else { 1.0 }],
            if enabled { p.accent } else { p.border },
        )
        .child(option_card_top(
            state,
            perf,
            pack,
            opt,
            enabled,
            preview_open,
            game_running,
            p,
            kit,
            lens,
            perf_hooks,
        ));

    if opt.id == "hpbars" {
        let mut hpbars_bar = row().w_full().gap(8.0).center_y();
        if let Some(BuilderPak::HpBars { custom }) = perf.builder_hpbars {
            hpbars_bar = hpbars_bar.child(status_chip(
                if custom { "Custom build" } else { "Installed" },
                true,
                p,
            ));
        }
        hpbars_bar = hpbars_bar.child(open_url_btn::<S>(
            "cl-hpbar-builder",
            "Open HP Bars Builder",
            HPBAR_BUILDER_URL,
            kit,
        ));
        card = card.child(hpbars_bar);
    }

    if let Some(warn) = opt.warn.as_deref() {
        card = card.child(
            el().w_full()
                .px(10.0)
                .py(7.0)
                .radius(radius::SM)
                .fill(p.warn_soft)
                .border(1.0, p.warn.alpha(0.35))
                .child(
                    text(warn.to_owned())
                        .font(type_::LABEL)
                        .color(p.warn)
                        .w_full()
                        .wrap(),
                ),
        );
    }

    if !opt.choices.is_empty() {
        let active_choice = state.option_choices.get(&opt.id).map(String::as_str);
        let mut choice_row = row().w_full().gap(10.0);
        for c in &opt.choices {
            let selected = enabled && active_choice == Some(c.id.as_str());
            let oid = opt.id.clone();
            let cid = c.id.clone();
            choice_row = choice_row.child(choice_tile(
                format!("opt-choice-{}-{}", opt.id, c.id),
                c,
                selected,
                p,
                move |s: &mut S| lens(s).select_option_choice(&oid, &cid),
            ));
        }
        card = card.child(choice_row);
    }

    if preview_open {
        card = card.child(option_preview_drawer(state, opt, p, kit, lens));
    }

    card
}

#[allow(clippy::too_many_arguments)]
fn option_card_top<S: 'static>(
    state: &CompLockState,
    perf: &PerfState,
    pack: Arc<PackLoad>,
    opt: &PackOption,
    enabled: bool,
    preview_open: bool,
    game_running: bool,
    p: &Palette,
    kit: &Kit,
    lens: fn(&mut S) -> &mut CompLockState,
    perf_hooks: performance::Hooks<S>,
) -> El {
    let opt_id = opt.id.clone();
    let toggle = el().key(format!("opt-toggle-{}", opt.id)).child(
        Switch::new(enabled)
            .label(opt.title.clone())
            .hide_label()
            .on_toggle(move |s: &mut S| lens(s).toggle_option(&opt_id))
            .build(kit),
    );

    let active_choice = state.option_choices.get(&opt.id).map(String::as_str);
    let selected_pak = opt.pak.as_ref().or_else(|| {
        active_choice.and_then(|cid| {
            opt.choices
                .iter()
                .find(|c| c.id == cid)
                .and_then(|c| c.pak.as_ref())
        })
    });

    let has_preview = (opt.before.is_some() && opt.after.is_some()) || !opt.pics.is_empty();
    let mut top = row()
        .w_full()
        .gap(12.0)
        .center_y()
        .child(toggle)
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .shrink()
                .gap(3.0)
                .child(
                    row()
                        .w_full()
                        .gap(8.0)
                        .center_y()
                        .child(text(opt.title.clone()).font(CARD_TITLE).color(p.text))
                        .child(status_chip(
                            if enabled {
                                i18n::enabled_badge()
                            } else {
                                i18n::off_badge()
                            },
                            enabled,
                            p,
                        )),
                )
                .child(
                    text(opt.text.clone().unwrap_or_default())
                        .font(type_::BODY)
                        .color(p.text_muted)
                        .w_full()
                        .wrap(),
                ),
        )
        .child(metrics_column(opt.avg.as_deref(), opt.low.as_deref(), p));

    if let Some(pak) = selected_pak {
        top = top.child(performance::pack_action_button(
            perf,
            &format!("complock-{}", opt.id),
            &opt.title,
            pak,
            &state.fov_value,
            pack,
            game_running,
            p,
            kit,
            perf_hooks,
        ));
    }

    if has_preview {
        let opt_id_prev = opt.id.clone();
        let split_default = opt.split.unwrap_or(50);
        top = top.child(
            el().key(format!("opt-preview-btn-{}", opt.id)).child(
                Button::new(if preview_open {
                    i18n::preview_hide()
                } else {
                    i18n::preview_show()
                })
                .variant(if preview_open {
                    ButtonVariant::Outline
                } else {
                    ButtonVariant::Neutral
                })
                .control_size(ControlSize::Regular)
                .on_press(move |s: &mut S| lens(s).toggle_preview(&opt_id_prev, split_default))
                .build(kit),
            ),
        );
    }

    top
}

fn web_configurators_card<S: 'static>(perf: &PerfState, p: &Palette, kit: &Kit) -> El {
    let installed = perf.builder_hitsound;
    let mut header = row()
        .w_full()
        .gap(8.0)
        .center_y()
        .child(
            text(i18n::complock_hitsound_title())
                .font(CARD_TITLE)
                .color(p.text),
        )
        .child(status_chip(
            if installed {
                i18n::enabled_badge()
            } else {
                i18n::off_badge()
            },
            installed,
            p,
        ));
    if installed {
        header = header.child(status_chip("Installed", true, p));
    }
    header = header.child(spacer()).child(
        el().key("cl-hitsound-open").child(
            Button::new(i18n::complock_hitsound_btn())
                .variant(ButtonVariant::Outline)
                .control_size(ControlSize::Regular)
                .on_press(|_: &mut S| {
                    spawn_open_link(
                        "shiv-rune-hitsound",
                        HITSOUND_BUILDER_URL.to_owned(),
                        Arc::new(open_system_link),
                        |_| {},
                    );
                })
                .build(kit),
        ),
    );

    col()
        .w_full()
        .gap(8.0)
        .pt(6.0)
        .child(
            text(i18n::complock_web_configurators())
                .font(KICKER)
                .color(p.text_subtle),
        )
        .child(
            col()
                .key("card-web-hitsound")
                .w_full()
                .padding(16.0)
                .gap(6.0)
                .radius(radius::MD)
                .fill(if installed {
                    p.surface_raised
                } else {
                    p.surface
                })
                .border_sides(
                    [1.0, 1.0, 1.0, if installed { 3.0 } else { 1.0 }],
                    if installed { p.accent } else { p.border },
                )
                .child(header)
                .child(
                    text("Build a custom hit/kill sound VPK on deadlockconfig.com and drop it onto Shiv Installed.")
                        .font(type_::LABEL)
                        .color(p.text_muted)
                        .w_full()
                        .wrap(),
                ),
        )
}

fn option_preview_drawer<S: 'static>(
    state: &CompLockState,
    opt: &PackOption,
    p: &Palette,
    kit: &Kit,
    lens: fn(&mut S) -> &mut CompLockState,
) -> El {
    let mut drawer = col()
        .w_full()
        .gap(10.0)
        .pt(8.0)
        .child(Divider::horizontal().build(kit));

    if let Some(how) = opt.how.as_deref() {
        drawer = drawer.child(
            text(how.to_owned())
                .font(type_::BODY)
                .color(p.text_muted)
                .w_full()
                .wrap(),
        );
    }

    if let (Some(before_path), Some(after_path)) = (opt.before.as_deref(), opt.after.as_deref()) {
        drawer = drawer.child(before_after_widget(
            state,
            opt,
            before_path,
            after_path,
            p,
            lens,
        ));
    } else if !opt.pics.is_empty() {
        let mut pic_row = row().w_full().gap(10.0);
        for pic in &opt.pics {
            let mut box_el = el()
                .w(260.0)
                .h(220.0)
                .radius(radius::SM)
                .fill(p.sunken)
                .border(1.0, p.border);
            if let Some(url) = site_url(&pic.src) {
                if let Some(px) = state.preview_pixels.get(&url) {
                    box_el = box_el.pixels_fit(px, SurfaceFit::Fit);
                } else {
                    state.preview_pool.request(&url);
                }
            }
            pic_row = pic_row.child(
                col().gap(4.0).child(box_el).child(
                    text(pic.caption.clone())
                        .font(MICRO_MONO)
                        .color(p.text_muted)
                        .w_full()
                        .wrap(),
                ),
            );
        }
        drawer = drawer.child(pic_row);
    }

    drawer
}

fn before_after_widget<S: 'static>(
    state: &CompLockState,
    opt: &PackOption,
    before_path: &str,
    after_path: &str,
    p: &Palette,
    lens: fn(&mut S) -> &mut CompLockState,
) -> El {
    let split = state.compare_split.clamp(0.05, 0.95);
    let split_x = PREVIEW_W * split;

    let mut before_el = el().w(PREVIEW_W).h(PREVIEW_H).fill(p.sunken);
    if let Some(url) = site_url(before_path) {
        if let Some(px) = state.preview_pixels.get(&url) {
            before_el = before_el.pixels_fit(px, SurfaceFit::Fill);
        } else {
            state.preview_pool.request(&url);
        }
    }

    let mut after_inner = el()
        .absolute(0.0, 0.0)
        .size(PREVIEW_W, PREVIEW_H)
        .fill(p.sunken);
    if let Some(url) = site_url(after_path) {
        if let Some(px) = state.preview_pixels.get(&url) {
            after_inner = after_inner.pixels_fit(px, SurfaceFit::Fill);
        } else {
            state.preview_pool.request(&url);
        }
    }

    let after_clip = el()
        .absolute(0.0, 0.0)
        .size(split_x, PREVIEW_H)
        .clip_rounded(0.0)
        .child(after_inner);

    let divider = el()
        .absolute((split_x - 1.0).max(0.0), 0.0)
        .size(2.0, PREVIEW_H)
        .fill(p.accent);
    let knob = el()
        .absolute(
            (split_x - 13.0).clamp(0.0, PREVIEW_W - 26.0),
            PREVIEW_H * 0.5 - 13.0,
        )
        .size(26.0, 26.0)
        .center()
        .radius(13.0)
        .fill(p.accent)
        .border(2.0, p.surface)
        .child(text("<>").font(MICRO_MONO).color(p.accent_fg));

    let before_lbl = opt
        .before_label
        .as_deref()
        .unwrap_or_else(|| i18n::before_label());
    let after_lbl = opt
        .after_label
        .as_deref()
        .unwrap_or_else(|| i18n::after_label());

    let badge_after = el()
        .absolute(10.0, 10.0)
        .px(8.0)
        .py(3.0)
        .radius(4.0)
        .fill(p.sunken.alpha(0.86))
        .border(1.0, p.accent.alpha(0.6))
        .child(text(after_lbl.to_owned()).font(MICRO_MONO).color(p.accent));

    let badge_before = el()
        .pin(None, Some(10.0), Some(10.0), None)
        .px(8.0)
        .py(3.0)
        .radius(4.0)
        .fill(p.sunken.alpha(0.86))
        .border(1.0, p.border_strong)
        .child(text(before_lbl.to_owned()).font(MICRO_MONO).color(p.text));

    let wipe_box = el()
        .key(format!("compare-stage-{}", opt.id))
        .w(PREVIEW_W)
        .h(PREVIEW_H)
        .clip_rounded(radius::SM)
        .border(1.0, p.border_strong)
        .child(before_el)
        .child(after_clip)
        .child(divider)
        .child(knob)
        .child(badge_after)
        .child(badge_before)
        .on_drag(move |s: &mut S, drag, _| {
            let ratio = (drag.x / drag.w.max(1.0)).clamp(0.05, 0.95);
            lens(s).compare_split = ratio;
        });

    col()
        .w(PREVIEW_W)
        .gap(8.0)
        .child(wipe_box)
        .child(before_after_presets(split, p, lens))
}

fn before_after_presets<S: 'static>(
    split: f32,
    p: &Palette,
    lens: fn(&mut S) -> &mut CompLockState,
) -> El {
    let pct_display = format!("{:.0}", split * 100.0);
    let mut stops = row().w(PREVIEW_W).gap(6.0).center_y().child(
        text(i18n::drag_to_compare(&pct_display))
            .font(MICRO_MONO)
            .color(p.text_subtle),
    );
    stops = stops.child(spacer());
    for pct in [15_u8, 35, 50, 65, 85] {
        let ratio = f32::from(pct) / 100.0;
        let active = (split - ratio).abs() < 0.08;
        stops = stops.child(
            el().key(format!("split-preset-{pct}"))
                .h(24.0)
                .px(8.0)
                .center()
                .radius(4.0)
                .fill(if active { p.accent_soft } else { p.pill })
                .border(1.0, if active { p.accent } else { p.border })
                .child(text(format!("{pct}%")).font(MICRO_MONO).color(if active {
                    p.accent
                } else {
                    p.text_muted
                }))
                .on_press(move |s: &mut S| lens(s).compare_split = ratio),
        );
    }
    stops
}

fn choice_tile<S: 'static>(
    key: String,
    choice: &Choice,
    selected: bool,
    p: &Palette,
    on_select: impl Fn(&mut S) + 'static,
) -> El {
    let mut tile = col()
        .key(key)
        .grow(1.0)
        .min_w(0.0)
        .shrink()
        .padding(12.0)
        .gap(5.0)
        .radius(radius::SM)
        .fill(if selected { p.accent_soft } else { p.pill })
        .border(
            if selected { 1.5 } else { 1.0 },
            if selected { p.accent } else { p.border },
        )
        .hover_fill(if selected {
            p.accent_soft
        } else {
            p.pill_hover
        })
        .press_scale(0.99)
        .child(
            text(choice.title.clone())
                .font(type_::TITLE)
                .color(if selected { p.accent } else { p.text }),
        );

    if let Some(avg) = choice.avg.as_deref() {
        tile = tile.child(
            text(format!(
                "{avg} {}  /  {} {}",
                i18n::avg_metric(),
                choice.low.as_deref().unwrap_or("—"),
                i18n::low_metric()
            ))
            .font(MICRO_MONO)
            .color(if avg.starts_with('+') {
                p.ok
            } else {
                p.text_muted
            }),
        );
    }

    if let Some(txt) = choice.text.as_deref() {
        tile = tile.child(
            text(txt.to_owned())
                .font(type_::LABEL)
                .color(p.text_muted)
                .w_full()
                .wrap(),
        );
    }

    tile.on_press(on_select)
}

fn card_header_row(
    title: &str,
    subtitle: Option<&str>,
    avg: Option<&str>,
    low: Option<&str>,
    badge: Option<&str>,
    p: &Palette,
) -> El {
    let mut title_row = row()
        .w_full()
        .gap(8.0)
        .center_y()
        .child(text(title.to_owned()).font(CARD_TITLE).color(p.text));
    if let Some(b) = badge {
        title_row = title_row.child(status_chip(b, true, p));
    }

    let mut left = col()
        .grow(1.0)
        .min_w(0.0)
        .shrink()
        .gap(3.0)
        .child(title_row);
    if let Some(sub) = subtitle {
        left = left.child(
            text(sub.to_owned())
                .font(type_::BODY)
                .color(p.text_muted)
                .w_full()
                .wrap(),
        );
    }

    row()
        .w_full()
        .gap(12.0)
        .center_y()
        .child(left)
        .child(metrics_column(avg, low, p))
}

fn status_chip(label: &str, active: bool, p: &Palette) -> El {
    el().px(7.0)
        .py(2.0)
        .radius(4.0)
        .fill(if active { p.ok_soft } else { p.pill })
        .border(1.0, if active { p.ok.alpha(0.45) } else { p.border })
        .child(text(label.to_owned()).font(MICRO_MONO).color(if active {
            p.ok
        } else {
            p.text_subtle
        }))
}

fn metrics_column(avg: Option<&str>, low: Option<&str>, p: &Palette) -> El {
    let mut c = col().gap(2.0);
    if let Some(v) = avg {
        c = c.child(
            text(format!("{v} {}", i18n::avg_metric()))
                .font(METRIC)
                .color(metric_color(v, p)),
        );
    }
    if let Some(v) = low {
        c = c.child(
            text(format!("{v} {}", i18n::low_metric()))
                .font(MICRO_MONO)
                .color(metric_color(v, p)),
        );
    }
    c
}

fn metric_color(v: &str, p: &Palette) -> rune::Color {
    if v.starts_with('+') {
        p.ok
    } else if v.starts_with('\u{00b1}') {
        p.text_muted
    } else {
        p.danger
    }
}

fn receipt_manifest_column(manifest: Vec<ManifestEntry>, p: &Palette) -> El {
    let mut manifest_list = col().w_full().gap(6.0);
    for item in manifest {
        manifest_list = manifest_list.child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .child(
                    text(item.title)
                        .font(type_::LABEL)
                        .color(p.text)
                        .grow(1.0)
                        .min_w(0.0)
                        .shrink()
                        .truncate(),
                )
                .child(text(item.detail).font(MICRO_MONO).color(p.text_muted)),
        );
    }
    col()
        .w_full()
        .gap(6.0)
        .child(
            text(i18n::pack_manifest())
                .font(KICKER)
                .color(p.text_subtle),
        )
        .child(manifest_list)
}

#[allow(clippy::too_many_arguments)]
fn receipt_actions_column<S: 'static>(
    state: &CompLockState,
    perf: &PerfState,
    game_running: bool,
    p: &Palette,
    kit: &Kit,
    lens: fn(&mut S) -> &mut CompLockState,
    perf_hooks: performance::Hooks<S>,
) -> El {
    let pw = perf_hooks.write;
    let pack_stage = Arc::clone(&state.pack);
    let fov_stage = state.fov_value.clone();
    let has_any_complock = !perf.installed_packs.is_empty()
        || perf.builder_hpbars.is_some()
        || perf.builder_hitsound
        || perf.complock_active_on_disk
        || perf.has_gameinfo_backup;

    let mut actions = col().w_full().gap(8.0).child(
        el().key("complock-stage-all").w_full().child(
            Button::new("Stage gameinfo.gi profile")
                .variant(ButtonVariant::Submit)
                .control_size(ControlSize::Large)
                .on_press(move |s: &mut S| pw(s).stage_complock_profile(&pack_stage, &fov_stage))
                .build(kit),
        ),
    );

    if perf.has_gameinfo_backup {
        let mut undo_btn = Button::new("Undo gameinfo.gi")
            .variant(ButtonVariant::Outline)
            .control_size(ControlSize::Regular)
            .on_press(move |s: &mut S| performance::restore_gameinfo(s, perf_hooks));
        if game_running || perf.applying {
            undo_btn = undo_btn.state(rune_kit::State::Disabled);
        }
        actions = actions.child(
            el().key("complock-undo-gameinfo")
                .w_full()
                .child(undo_btn.build(kit)),
        );
    }

    if has_any_complock {
        if perf.remove_complock_confirm {
            let mut confirm_btn = Button::new("Confirm remove")
                .variant(ButtonVariant::Danger)
                .control_size(ControlSize::Regular)
                .on_press(move |s: &mut S| performance::remove_all_complock(s, perf_hooks));
            if game_running || perf.applying {
                confirm_btn = confirm_btn.state(rune_kit::State::Disabled);
            }
            actions = actions.child(
                row()
                    .key("complock-remove-confirm")
                    .w_full()
                    .gap(6.0)
                    .child(el().grow(1.0).child(confirm_btn.build(kit)))
                    .child(
                        Button::new("Cancel")
                            .variant(ButtonVariant::Ghost)
                            .control_size(ControlSize::Regular)
                            .on_press(move |s: &mut S| pw(s).remove_complock_confirm = false)
                            .build(kit),
                    ),
            );
        } else {
            let mut rm_btn = Button::new("Remove CompLock")
                .variant(ButtonVariant::Danger)
                .control_size(ControlSize::Regular)
                .on_press(move |s: &mut S| pw(s).remove_complock_confirm = true);
            if game_running || perf.applying {
                rm_btn = rm_btn.state(rune_kit::State::Disabled);
            }
            actions = actions.child(
                el().key("complock-remove-all")
                    .w_full()
                    .child(rm_btn.build(kit)),
            );
        }
    }

    actions
        .child(
            el().key("complock-reset").w_full().child(
                Button::new(i18n::reset_defaults())
                    .variant(ButtonVariant::Ghost)
                    .control_size(ControlSize::Regular)
                    .on_press(move |s: &mut S| lens(s).reset_defaults())
                    .build(kit),
            ),
        )
        .child(
            text("Stage updates pending ConVars (click Apply in the bar below). Use Undo gameinfo.gi or Remove CompLock to revert.")
                .font(type_::LABEL)
                .color(p.text_subtle)
                .w_full()
                .wrap(),
        )
}

#[allow(clippy::too_many_arguments)]
fn receipt_rail<S: 'static>(
    state: &CompLockState,
    perf: &PerfState,
    pack: &PackLoad,
    game_running: bool,
    p: &Palette,
    kit: &Kit,
    lens: fn(&mut S) -> &mut CompLockState,
    perf_hooks: performance::Hooks<S>,
) -> El {
    let (avg_gain, low_gain) = estimate_fps_gain(pack, state);
    let (manifest, total_bytes) = resolve_manifest(pack, state);
    let deg = fov_degrees(&state.fov_value);

    let rail_body = col()
        .w_full()
        .padding(16.0)
        .gap(10.0)
        .child(
            row()
                .w_full()
                .center_y()
                .child(text(i18n::your_pack()).font(KICKER).color(p.accent))
                .child(spacer())
                .child(
                    text(format!("{deg}\u{00b0} FOV"))
                        .font(MICRO_MONO)
                        .color(p.text_muted),
                ),
        )
        .child(receipt_fps_box(avg_gain, low_gain, p, kit))
        .child(
            text(i18n::active_options_count(state.enabled.len()))
                .font(type_::LABEL)
                .color(p.text_muted),
        )
        .child(Divider::horizontal().build(kit))
        .child(receipt_manifest_column(manifest, p))
        .child(Divider::horizontal().build(kit))
        .child(
            row()
                .w_full()
                .center_y()
                .child(
                    text(i18n::total_download())
                        .font(type_::LABEL)
                        .color(p.text_muted)
                        .grow(1.0),
                )
                .child(text(fmt_size(Some(total_bytes))).font(METRIC).color(p.text)),
        )
        .child(receipt_actions_column(
            state,
            perf,
            game_running,
            p,
            kit,
            lens,
            perf_hooks,
        ));

    col()
        .key("complock-receipt")
        .w(276.0)
        .clip_rounded(radius::MD)
        .fill(p.surface_raised)
        .border(1.0, p.border_strong)
        .child(el().w_full().h(3.0).fill(p.accent))
        .child(rail_body)
}

fn receipt_fps_box(avg_gain: f64, low_gain: f64, p: &Palette, kit: &Kit) -> El {
    col()
        .w_full()
        .padding(12.0)
        .gap(6.0)
        .radius(radius::SM)
        .fill(p.sunken)
        .border(1.0, p.border)
        .child(
            text(i18n::estimated_fps_gain())
                .font(KICKER)
                .color(p.text_subtle),
        )
        .child(
            row()
                .w_full()
                .gap(12.0)
                .center_y()
                .child(
                    col()
                        .child(
                            RollingText::new("receipt-avg", format_signed_pct(avg_gain))
                                .value(avg_gain * 100.0)
                                .font(BIG_METRIC)
                                .color(p.ok)
                                .build(kit),
                        )
                        .child(
                            text(i18n::avg_metric())
                                .font(MICRO_MONO)
                                .color(p.text_muted),
                        ),
                )
                .child(
                    col()
                        .child(
                            RollingText::new("receipt-low", format_signed_pct(low_gain))
                                .value(low_gain * 100.0)
                                .font(BIG_METRIC)
                                .color(p.ok)
                                .build(kit),
                        )
                        .child(
                            text(i18n::low_metric())
                                .font(MICRO_MONO)
                                .color(p.text_muted),
                        ),
                ),
        )
        .child(
            text(i18n::vs_vanilla())
                .font(MICRO_MONO)
                .color(p.text_subtle),
        )
}
