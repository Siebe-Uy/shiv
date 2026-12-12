//! Crosshair Studio: live 1:1 1440p stage preview with pointer aim tracking, resolution & stepped zoom,
//! tabbed editor (Lines, Dot, Color, Game), saved preset rail, `machine_convars` import, and DL. share codes.

mod controls;
mod presets;
mod stage;
mod worker;

use rune::time::Instant;
use std::cell::RefCell;
use std::collections::HashMap;
use std::time::Duration;

use rune::{AppHandle, El, Live, Pixels, ScrollSpec, TextEdit, Tx, col, el, row};
use rune_kit::{Button, ButtonVariant, ControlSize, Kit, ScrollBar};
use shiv_core::crosshair::{CrosshairConfig, CrosshairPreset, Rgb, to_commands};

use crate::i18n;
use crate::icons;
use crate::theme::Palette;
use crate::ui_kit::{self, Tone};

pub(crate) use worker::reload;

const FLASH_DURATION: Duration = Duration::from_secs(2);
const SPLIT_LAYOUT_MIN_W: f32 = 960.0;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum StageBackground {
    #[default]
    Street,
    Sandbox,
    Plain,
}

impl StageBackground {
    const ALL: [Self; 3] = [Self::Street, Self::Sandbox, Self::Plain];

    fn label(self) -> &'static str {
        match self {
            Self::Street => i18n::crosshair_backdrop_street(),
            Self::Sandbox => i18n::crosshair_backdrop_sandbox(),
            Self::Plain => i18n::crosshair_backdrop_plain(),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum ResolutionPreset {
    P1080,
    #[default]
    P1440,
    P4K,
}

impl ResolutionPreset {
    const ALL: [Self; 3] = [Self::P1080, Self::P1440, Self::P4K];

    const fn scale(self) -> f32 {
        match self {
            Self::P1080 => 1.0,
            Self::P1440 => 1440.0 / 1080.0,
            Self::P4K => 2160.0 / 1080.0,
        }
    }

    const fn label(self) -> &'static str {
        match self {
            Self::P1080 => "1080p",
            Self::P1440 => "1440p",
            Self::P4K => "4K",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum ZoomStep {
    Z050,
    Z075,
    #[default]
    Z100,
    Z150,
    Z200,
    Z300,
}

impl ZoomStep {
    const fn factor(self) -> f32 {
        match self {
            Self::Z050 => 0.5,
            Self::Z075 => 0.75,
            Self::Z100 => 1.0,
            Self::Z150 => 1.5,
            Self::Z200 => 2.0,
            Self::Z300 => 3.0,
        }
    }

    const fn label(self) -> &'static str {
        match self {
            Self::Z050 => "0.5",
            Self::Z075 => "0.75",
            Self::Z100 => "1",
            Self::Z150 => "1.5",
            Self::Z200 => "2",
            Self::Z300 => "3",
        }
    }

    const fn step_down(self) -> Option<Self> {
        match self {
            Self::Z050 => None,
            Self::Z075 => Some(Self::Z050),
            Self::Z100 => Some(Self::Z075),
            Self::Z150 => Some(Self::Z100),
            Self::Z200 => Some(Self::Z150),
            Self::Z300 => Some(Self::Z200),
        }
    }

    const fn step_up(self) -> Option<Self> {
        match self {
            Self::Z050 => Some(Self::Z075),
            Self::Z075 => Some(Self::Z100),
            Self::Z100 => Some(Self::Z150),
            Self::Z150 => Some(Self::Z200),
            Self::Z200 => Some(Self::Z300),
            Self::Z300 => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum ControlTab {
    #[default]
    Lines,
    Dot,
    Color,
    Game,
}

impl ControlTab {
    const ALL: [Self; 4] = [Self::Lines, Self::Dot, Self::Color, Self::Game];

    fn label(self) -> &'static str {
        match self {
            Self::Lines => i18n::crosshair_tab_lines(),
            Self::Dot => i18n::crosshair_tab_dot(),
            Self::Color => i18n::crosshair_tab_color(),
            Self::Game => i18n::crosshair_tab_game(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CrosshairFlash {
    CommandsCopied,
    CodeCopied,
    CodePasted,
    Imported,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum PresetRailMode {
    #[default]
    Idle,
    Naming {
        saving: bool,
    },
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct ReticleCacheKey {
    color: [u8; 3],
    outline_color: [u8; 3],
    floats: [u32; 12],
    resolution: ResolutionPreset,
    zoom: ZoomStep,
    canvas_size: u32,
}

impl ReticleCacheKey {
    fn from(
        cfg: &CrosshairConfig,
        resolution: ResolutionPreset,
        zoom: ZoomStep,
        canvas_size: u32,
    ) -> Self {
        Self {
            color: [cfg.color.r, cfg.color.g, cfg.color.b],
            outline_color: [
                cfg.outline_color.r,
                cfg.outline_color.g,
                cfg.outline_color.b,
            ],
            floats: [
                cfg.gap.to_bits(),
                cfg.width.to_bits(),
                cfg.height.to_bits(),
                cfg.pip_opacity.to_bits(),
                cfg.pip_outline_border.to_bits(),
                cfg.pip_outline_gap.to_bits(),
                cfg.pip_outline_opacity.to_bits(),
                cfg.dot_size.to_bits(),
                cfg.dot_opacity.to_bits(),
                cfg.dot_outline_border.to_bits(),
                cfg.dot_outline_gap.to_bits(),
                cfg.dot_outline_opacity.to_bits(),
            ],
            resolution,
            zoom,
            canvas_size,
        }
    }
}

#[derive(Default)]
pub(crate) struct StagePixelCache {
    active_backdrop: Option<(StageBackground, Pixels)>,
    thumb_street: Option<Pixels>,
    thumb_sandbox: Option<Pixels>,
    reticle: Option<(ReticleCacheKey, Pixels)>,
    preset_thumbs: HashMap<String, (CrosshairConfig, Pixels)>,
}

/// Interactive state for the Crosshair Studio screen.
#[allow(
    clippy::struct_excessive_bools,
    reason = "independent UI status and toggle flags for Crosshair Studio"
)]
pub(crate) struct CrosshairState {
    pub(crate) config: CrosshairConfig,
    pub(crate) saved: Option<CrosshairConfig>,
    pub(crate) dirty: bool,
    pub(crate) busy: bool,
    pub(crate) code_busy: bool,
    pub(crate) background: StageBackground,
    pub(crate) resolution: ResolutionPreset,
    pub(crate) zoom: ZoomStep,
    pub(crate) control_tab: ControlTab,
    pub(crate) always_on_top: bool,
    pub(crate) presets: Vec<CrosshairPreset>,
    pub(crate) active_preset_id: Option<String>,
    pub(crate) rail_mode: PresetRailMode,
    pub(crate) preset_name_input: TextEdit,
    pub(crate) pointer_offset: Live<[f32; 2]>,
    pub(crate) hint_opacity: Live<f32>,
    pub(crate) themed_warning: bool,
    pub(crate) hud_installed: bool,
    pub(crate) steam_account_label: Option<String>,
    pub(crate) origin_label: String,
    pub(crate) result_banner: Option<(Tone, String, Option<String>)>,
    pub(crate) flash: Option<(CrosshairFlash, Instant)>,
    loaded_once: bool,
    pixels: RefCell<StagePixelCache>,
}

impl CrosshairState {
    pub(crate) fn new() -> Self {
        Self {
            config: CrosshairConfig::default(),
            saved: None,
            dirty: false,
            busy: false,
            code_busy: false,
            background: StageBackground::Street,
            resolution: ResolutionPreset::P1440,
            zoom: ZoomStep::Z100,
            control_tab: ControlTab::Lines,
            always_on_top: false,
            presets: Vec::new(),
            active_preset_id: None,
            rail_mode: PresetRailMode::Idle,
            preset_name_input: TextEdit::new(""),
            pointer_offset: Live::new([0.0, 0.0]),
            hint_opacity: Live::new(1.0),
            themed_warning: false,
            hud_installed: false,
            steam_account_label: None,
            origin_label: i18n::crosshair_origin_not_loaded().to_owned(),
            result_banner: None,
            flash: None,
            loaded_once: false,
            pixels: RefCell::new(StagePixelCache::default()),
        }
    }

    pub(crate) fn seed_showcase(&mut self) {
        self.loaded_once = true;
        self.config = CrosshairConfig {
            color: Rgb { r: 0, g: 255, b: 0 },
            outline_color: Rgb { r: 0, g: 0, b: 0 },
            gap: 5.0,
            pip_gap_static: true,
            width: 2.0,
            height: 10.0,
            pip_opacity: 1.0,
            pip_outline_border: 1.0,
            pip_outline_gap: 0.0,
            pip_outline_opacity: 1.0,
            dot_size: 8.0,
            dot_opacity: 0.0,
            dot_outline_border: 2.0,
            dot_outline_gap: 0.0,
            dot_outline_opacity: 0.0,
            disable_hero_specific_crosshairs: false,
        };
        self.saved = Some(self.config);
        self.dirty = false;
        self.steam_account_label = Some("Steam account 64826869".to_owned());
        "Synced with Steam cloud hero settings".clone_into(&mut self.origin_label);
        self.themed_warning = false;
        self.hud_installed = true;
        self.result_banner = None;
        self.presets = vec![
            CrosshairPreset {
                id: "sample_green".to_owned(),
                name: "Precision Green".to_owned(),
                config: self.config,
                created_at: String::new(),
            },
            CrosshairPreset {
                id: "sample_cyan".to_owned(),
                name: "Dot Cyan".to_owned(),
                config: CrosshairConfig {
                    color: Rgb {
                        r: 0,
                        g: 255,
                        b: 255,
                    },
                    gap: 4.0,
                    width: 1.0,
                    height: 8.0,
                    dot_size: 4.0,
                    dot_opacity: 1.0,
                    dot_outline_opacity: 0.9,
                    ..CrosshairConfig::default()
                },
                created_at: String::new(),
            },
            CrosshairPreset {
                id: "sample_classic".to_owned(),
                name: "Classic White".to_owned(),
                config: shiv_core::crosshair::GAME_DEFAULTS,
                created_at: String::new(),
            },
        ];
        self.active_preset_id = Some("sample_green".to_owned());
    }

    pub(crate) fn mark_dirty(&mut self) {
        self.dirty = self.saved != Some(self.config);
        if self
            .flash
            .is_some_and(|(kind, _)| kind == CrosshairFlash::CommandsCopied)
        {
            self.flash = None;
        }
    }

    pub(crate) fn reset_default(&mut self) {
        self.config = CrosshairConfig::default();
        self.mark_dirty();
    }

    pub(crate) fn set_flash(&mut self, kind: CrosshairFlash, tx: &mut Tx) {
        let now = Instant::now();
        self.flash = Some((kind, now + FLASH_DURATION));
        tx.wake_after(FLASH_DURATION);
    }

    pub(crate) fn is_flashed(&self, kind: CrosshairFlash) -> bool {
        self.flash.is_some_and(|(k, _)| k == kind)
    }

    pub(crate) fn poll_flash(&mut self, now: Instant, tx: &mut Tx) -> bool {
        let Some((_, deadline)) = self.flash else {
            return false;
        };
        if now >= deadline {
            self.flash = None;
            return true;
        }
        tx.wake_after(deadline.saturating_duration_since(now));
        false
    }

    pub(crate) fn drop_backdrop_cache(&mut self) {
        let mut cache = self.pixels.borrow_mut();
        cache.active_backdrop = None;
        cache.reticle = None;
    }
}

/// Host hooks for Crosshair controls & background I/O.
pub(crate) struct Hooks<S: 'static> {
    pub(crate) write: fn(&mut S) -> &mut CrosshairState,
    pub(crate) handle_of: fn(&S) -> Option<AppHandle<S>>,
    pub(crate) account_override: fn(&S) -> Option<u32>,
    pub(crate) on_applied: fn(&mut S),
    pub(crate) toggle_always_on_top: fn(&mut S),
}

impl<S: 'static> Clone for Hooks<S> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<S: 'static> Copy for Hooks<S> {}

pub(crate) fn view<S: 'static>(
    state: &CrosshairState,
    game_running: bool,
    stage_width: f32,
    p: &Palette,
    kit: &Kit,
    hooks: Hooks<S>,
) -> El {
    let write = hooks.write;
    let base_sub = if state.dirty {
        i18n::crosshair_unsaved(&state.origin_label)
    } else {
        state.origin_label.clone()
    };
    let sub = if let Some(acc) = &state.steam_account_label {
        format!("{base_sub}  ·  {acc}")
    } else {
        base_sub
    };

    let actions = header_actions(state, kit, hooks);

    let mut page = col()
        .key("crosshair-root")
        .w_full()
        .h_full()
        .padding(20.0)
        .gap(14.0)
        .child(ui_kit::page_header(
            i18n::crosshair_title(),
            Some(&sub),
            p,
            actions,
        ));

    page = render_banners(state, game_running, p, kit, page, write);

    let stage_el = stage::view(state, p, kit, write);
    let presets_el = presets::view(state, p, kit, hooks);
    let controls_el = controls::view(state, p, kit, write);

    if stage_width >= SPLIT_LAYOUT_MIN_W {
        let left_col = col()
            .grow(1.0)
            .min_w(0.0)
            .h_full()
            .gap(14.0)
            .child(stage_el.grow(1.0).min_h(280.0))
            .child(presets_el);
        page.child(
            row()
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .gap(16.0)
                .child(left_col)
                .child(controls_el.w(360.0).h_full()),
        )
    } else {
        page.child(
            col()
                .key("xh-stacked-scroll")
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .scroll(ScrollSpec::default())
                .scroll_bar_styled(ui_kit::scrollbar_style(p, kit))
                .child(
                    col()
                        .w_full()
                        .gap(14.0)
                        .pr(10.0)
                        .child(stage_el.h(360.0))
                        .child(presets_el)
                        .child(controls_el.h(420.0)),
                ),
        )
    }
}

fn action_button<S: 'static>(
    key: &'static str,
    label: &'static str,
    ico: &'static rune::Icon,
    active: bool,
    disabled: bool,
    kit: &Kit,
    on_press: impl Fn(&mut S, &mut Tx) + 'static,
) -> El {
    let mut btn = Button::new(label)
        .icon(ico)
        .variant(if active {
            ButtonVariant::Submit
        } else {
            ButtonVariant::Outline
        })
        .control_size(ControlSize::Regular)
        .on_press(on_press);
    if disabled {
        btn = btn.state(rune_kit::State::Disabled);
    }
    el().key(key).child(btn.build(kit))
}

fn share_code_buttons<S: 'static>(state: &CrosshairState, kit: &Kit, hooks: Hooks<S>) -> (El, El) {
    let code_pasted = state.is_flashed(CrosshairFlash::CodePasted);
    let code_copied = state.is_flashed(CrosshairFlash::CodeCopied);
    let paste_code_el = action_button(
        "xh-paste-code",
        if code_pasted {
            i18n::crosshair_pasted()
        } else {
            i18n::crosshair_paste_code()
        },
        if code_pasted {
            &icons::CHECK
        } else {
            &icons::CLIPBOARD_PASTE
        },
        code_pasted,
        state.code_busy,
        kit,
        move |s: &mut S, _| worker::paste_share_code(s, hooks),
    );
    let copy_code_el = action_button(
        "xh-copy-code",
        if code_copied {
            i18n::crosshair_copied()
        } else {
            i18n::crosshair_copy_code()
        },
        if code_copied {
            &icons::CHECK
        } else {
            &icons::COPY
        },
        code_copied,
        state.code_busy,
        kit,
        move |s: &mut S, _| worker::copy_share_code(s, hooks),
    );
    (paste_code_el, copy_code_el)
}

fn header_actions<S: 'static>(state: &CrosshairState, kit: &Kit, hooks: Hooks<S>) -> El {
    let write = hooks.write;
    let toggle_pin = hooks.toggle_always_on_top;
    let imported = state.is_flashed(CrosshairFlash::Imported);
    let cmd_copied = state.is_flashed(CrosshairFlash::CommandsCopied);

    let reset_el = action_button(
        "xh-reset",
        i18n::crosshair_reset(),
        &icons::REFRESH,
        false,
        false,
        kit,
        move |s: &mut S, _| write(s).reset_default(),
    );
    let import_el = action_button(
        "xh-import",
        if imported {
            i18n::crosshair_imported()
        } else {
            i18n::crosshair_import_game()
        },
        if imported {
            &icons::CHECK
        } else {
            &icons::DOWNLOAD
        },
        imported,
        state.busy,
        kit,
        move |s: &mut S, _| worker::import_from_game(s, hooks),
    );
    let pin_el = action_button(
        "xh-pin",
        if state.always_on_top {
            i18n::crosshair_pinned()
        } else {
            i18n::crosshair_pin_window()
        },
        &icons::PIN,
        state.always_on_top,
        false,
        kit,
        move |s: &mut S, _| toggle_pin(s),
    );
    let copy_cmds_el = action_button(
        "xh-copy-cmds",
        if cmd_copied {
            i18n::crosshair_copied()
        } else {
            i18n::crosshair_copy_commands()
        },
        if cmd_copied {
            &icons::CHECK
        } else {
            &icons::TERMINAL
        },
        cmd_copied,
        false,
        kit,
        move |s: &mut S, tx: &mut Tx| {
            let cmds = to_commands(&write(s).config);
            tx.copy(cmds);
            write(s).set_flash(CrosshairFlash::CommandsCopied, tx);
        },
    );
    let (paste_code_el, copy_code_el) = share_code_buttons(state, kit, hooks);

    let mut apply_btn = Button::new(i18n::crosshair_apply())
        .variant(ButtonVariant::Submit)
        .control_size(ControlSize::Regular)
        .on_press(move |s: &mut S| worker::apply_crosshair(s, hooks));
    if state.busy {
        apply_btn = apply_btn.state(rune_kit::State::Disabled);
    }

    row()
        .gap(6.0)
        .center_y()
        .wrap()
        .child(reset_el)
        .child(import_el)
        .child(pin_el)
        .child(copy_cmds_el)
        .child(paste_code_el)
        .child(copy_code_el)
        .child(el().key("xh-apply").child(apply_btn.build(kit)))
}

fn render_banners<S: 'static>(
    state: &CrosshairState,
    game_running: bool,
    p: &Palette,
    kit: &Kit,
    mut page: El,
    write: fn(&mut S) -> &mut CrosshairState,
) -> El {
    if game_running {
        page = page.child(ui_kit::banner::<S>(
            "xh-running-banner",
            Tone::Warn,
            i18n::crosshair_banner_running_title(),
            Some(i18n::crosshair_banner_running_body().into()),
            None,
            None,
            p,
            kit,
        ));
    }
    if state.themed_warning {
        page = page.child(ui_kit::banner::<S>(
            "xh-themed-banner",
            Tone::Warn,
            i18n::crosshair_banner_themed_title(),
            Some(i18n::crosshair_banner_themed_body().into()),
            None,
            None,
            p,
            kit,
        ));
    }
    if state.hud_installed {
        page = page.child(ui_kit::banner::<S>(
            "xh-hud-banner",
            Tone::Info,
            i18n::crosshair_banner_hud_title(),
            Some(i18n::crosshair_banner_hud_body().into()),
            None,
            None,
            p,
            kit,
        ));
    }
    if let Some((tone, title, detail)) = &state.result_banner {
        page = page.child(ui_kit::banner(
            "xh-result-banner",
            *tone,
            title.clone(),
            detail.clone(),
            None,
            Some(Box::new(move |s: &mut S| write(s).result_banner = None)),
            p,
            kit,
        ));
    }
    page
}
