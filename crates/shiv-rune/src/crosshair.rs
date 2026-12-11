//! Crosshair Studio: live dynamic-zoom vector reticle preview, preset swatches, Steam hero settings apply, and console command export.

use std::sync::OnceLock;

use rune::tok::{radius, type_};
use rune::{
    AppHandle, Color, Cursor, Curve, El, Pixels, ScrollSpec, SurfaceFit, Tx, col, el, row, spacer,
    text,
};
use rune_kit::{
    Button, ButtonVariant, ControlSize, Kit, ScrollBar, SegmentedControl, Slider, Switch,
};
use shiv_app::game_locator::locate_game;
use shiv_app::runtime::spawn_worker;
use shiv_core::complock;
use shiv_core::crosshair::{
    self, CrosshairConfig, GAP_RANGE, OPACITY_RANGE, Rgb, SIZE_RANGE, to_commands,
};
use shiv_core::game;

use crate::i18n;
use crate::icons;
use crate::theme::Palette;
use crate::ui_kit::{self, KICKER, MICRO_MONO, Tone};

const PRESET_SWATCHES: [(Rgb, &str); 6] = [
    (
        Rgb {
            r: 255,
            g: 255,
            b: 255,
        },
        "#FFFFFF",
    ),
    (Rgb { r: 255, g: 0, b: 0 }, "#FF0000"),
    (Rgb { r: 0, g: 255, b: 0 }, "#00FF00"),
    (
        Rgb {
            r: 0,
            g: 255,
            b: 255,
        },
        "#00FFFF",
    ),
    (
        Rgb {
            r: 255,
            g: 255,
            b: 0,
        },
        "#FFFF00",
    ),
    (
        Rgb {
            r: 255,
            g: 0,
            b: 255,
        },
        "#FF00FF",
    ),
];

const STREET_BACKDROP_WEBP: &[u8] = include_bytes!("../assets/crosshair/street.webp");
const SANDBOX_BACKDROP_WEBP: &[u8] = include_bytes!("../assets/crosshair/sandbox.webp");

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum CrosshairBackdrop {
    #[default]
    Street,
    Sandbox,
    Dark,
    Light,
}

impl CrosshairBackdrop {
    const ALL: [Self; 4] = [Self::Street, Self::Sandbox, Self::Dark, Self::Light];

    fn label(self) -> &'static str {
        match self {
            Self::Street => i18n::crosshair_backdrop_street(),
            Self::Sandbox => i18n::crosshair_backdrop_sandbox(),
            Self::Dark => i18n::crosshair_dark_backdrop(),
            Self::Light => i18n::crosshair_light_backdrop(),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum CrosshairZoom {
    X1,
    #[default]
    X2,
    X4,
    X6,
}

impl CrosshairZoom {
    const ALL: [Self; 4] = [Self::X1, Self::X2, Self::X4, Self::X6];

    const fn factor(self) -> f32 {
        match self {
            Self::X1 => 1.0,
            Self::X2 => 2.0,
            Self::X4 => 4.0,
            Self::X6 => 6.0,
        }
    }

    const fn label(self) -> &'static str {
        match self {
            Self::X1 => "1\u{00d7}",
            Self::X2 => "2\u{00d7}",
            Self::X4 => "4\u{00d7}",
            Self::X6 => "6\u{00d7}",
        }
    }

    const fn factor_str(self) -> &'static str {
        match self {
            Self::X1 => "1",
            Self::X2 => "2",
            Self::X4 => "4",
            Self::X6 => "6",
        }
    }
}

fn decode_backdrop_webp(bytes: &[u8]) -> Pixels {
    if let Ok(img) = image::load_from_memory_with_format(bytes, image::ImageFormat::WebP) {
        let rgba = img.to_rgba8();
        Pixels::from_rgba(rgba.width(), rgba.height(), rgba.into_raw())
    } else {
        Pixels::new()
    }
}

fn backdrop_pixels(kind: CrosshairBackdrop) -> Option<&'static Pixels> {
    static STREET: OnceLock<Pixels> = OnceLock::new();
    static SANDBOX: OnceLock<Pixels> = OnceLock::new();
    match kind {
        CrosshairBackdrop::Street => {
            Some(STREET.get_or_init(|| decode_backdrop_webp(STREET_BACKDROP_WEBP)))
        }
        CrosshairBackdrop::Sandbox => {
            Some(SANDBOX.get_or_init(|| decode_backdrop_webp(SANDBOX_BACKDROP_WEBP)))
        }
        CrosshairBackdrop::Dark | CrosshairBackdrop::Light => None,
    }
}

/// Interactive state for the Crosshair Studio screen.
#[allow(
    clippy::struct_excessive_bools,
    reason = "independent UI toggle and status flags for Crosshair Studio"
)]
pub(crate) struct CrosshairState {
    pub(crate) config: CrosshairConfig,
    pub(crate) saved: Option<CrosshairConfig>,
    pub(crate) dirty: bool,
    pub(crate) busy: bool,
    pub(crate) backdrop: CrosshairBackdrop,
    pub(crate) zoom: CrosshairZoom,
    pub(crate) themed_warning: bool,
    pub(crate) hud_installed: bool,
    pub(crate) steam_account_label: Option<String>,
    pub(crate) origin_label: String,
    pub(crate) result_banner: Option<(Tone, String, Option<String>)>,
    pub(crate) copied_feedback: bool,
    loaded_once: bool,
    commands_cache: String,
}

impl CrosshairState {
    pub(crate) fn new() -> Self {
        let config = CrosshairConfig::default();
        let commands_cache = to_commands(&config);
        Self {
            config,
            saved: None,
            dirty: false,
            busy: false,
            backdrop: CrosshairBackdrop::Street,
            zoom: CrosshairZoom::default(),
            themed_warning: false,
            hud_installed: false,
            steam_account_label: None,
            origin_label: i18n::crosshair_origin_not_loaded().to_owned(),
            result_banner: None,
            copied_feedback: false,
            loaded_once: false,
            commands_cache,
        }
    }

    pub(crate) fn seed_showcase(&mut self) {
        self.loaded_once = true;
        self.config = CrosshairConfig {
            color: Rgb {
                r: 201,
                g: 164,
                b: 76,
            },
            pip_border: true,
            pip_gap_static: true,
            pip_opacity: 0.9,
            width: 3.0,
            height: 12.0,
            gap: 2.0,
            dot_opacity: 1.0,
            dot_outline_opacity: 0.85,
        };
        self.saved = Some(self.config);
        self.dirty = false;
        self.steam_account_label = Some("Steam account 64826869".to_owned());
        "Synced with Steam cloud hero settings".clone_into(&mut self.origin_label);
        self.themed_warning = false;
        self.hud_installed = true;
        self.result_banner = None;
        self.commands_cache = to_commands(&self.config);
    }

    fn mark_dirty(&mut self) {
        self.dirty = self.saved != Some(self.config);
        self.copied_feedback = false;
        self.commands_cache = to_commands(&self.config);
    }

    pub(crate) fn reset_default(&mut self) {
        self.config = CrosshairConfig::default();
        self.mark_dirty();
    }

    pub(crate) fn commands_text(&self) -> &str {
        &self.commands_cache
    }
}

/// Host hooks for Crosshair controls & background Steam I/O.
pub(crate) struct Hooks<S: 'static> {
    pub(crate) write: fn(&mut S) -> &mut CrosshairState,
    pub(crate) handle_of: fn(&S) -> Option<AppHandle<S>>,
    pub(crate) account_override: fn(&S) -> Option<u32>,
    pub(crate) on_applied: fn(&mut S),
}

impl<S: 'static> Clone for Hooks<S> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<S: 'static> Copy for Hooks<S> {}

pub(crate) fn reload<S: 'static>(s: &mut S, force: bool, hooks: Hooks<S>) {
    let write = hooks.write;
    if !force && (write(s).loaded_once || write(s).busy) {
        return;
    }
    let Some(handle) = (hooks.handle_of)(s) else {
        return;
    };
    let account_override = (hooks.account_override)(s);
    write(s).busy = true;
    spawn_worker(
        "shiv-rune-crosshair-load",
        move || -> Result<(crosshair::LoadedCrosshair, bool, String), String> {
            let paths = locate_game().map_err(|e| e.to_string())?;
            let steam = crosshair::locate_steam().map_err(|e| e.to_string())?;
            let user_dir =
                crosshair::user_dir_for(&steam, account_override).map_err(|e| e.to_string())?;
            let loaded = crosshair::load_state(&paths, &user_dir).map_err(|e| e.to_string())?;
            let hud_on = complock::hud_installed(&paths.addons);
            let acc_id = user_dir
                .parent()
                .and_then(|p| p.file_name())
                .and_then(|n| n.to_str())
                .unwrap_or_else(|| i18n::crosshair_unknown_account())
                .to_owned();
            Ok((loaded, hud_on, i18n::crosshair_steam_account(&acc_id)))
        },
        move |res| {
            handle.update(move |app, _| {
                let c = write(app);
                c.busy = false;
                c.loaded_once = true;
                match res {
                    Ok(Ok((loaded, hud_on, acc_label))) => {
                        c.themed_warning = loaded.themed_enabled;
                        c.hud_installed = hud_on;
                        c.steam_account_label = Some(acc_label);
                        if let Some(cfg) = loaded.config {
                            c.config = cfg;
                            c.saved = Some(cfg);
                            c.origin_label = i18n::crosshair_origin_loaded_steam().into();
                        } else {
                            c.config = CrosshairConfig::default();
                            c.saved = None;
                            c.origin_label = i18n::crosshair_origin_default_preset().into();
                        }
                        c.dirty = false;
                        c.commands_cache = to_commands(&c.config);
                    }
                    Ok(Err(err)) | Err(err) => {
                        c.origin_label = i18n::crosshair_origin_load_failed().into();
                        c.result_banner = Some((Tone::Warn, err, None));
                    }
                }
            });
        },
    );
}

pub(crate) fn apply_crosshair<S: 'static>(s: &mut S, hooks: Hooks<S>) {
    let write = hooks.write;
    if write(s).busy {
        return;
    }
    let Some(handle) = (hooks.handle_of)(s) else {
        return;
    };
    let account_override = (hooks.account_override)(s);
    let st = write(s);
    let cfg = st.config;
    let on_applied = hooks.on_applied;
    st.busy = true;
    st.result_banner = None;

    spawn_worker(
        "shiv-rune-crosshair-apply",
        move || -> Result<bool, String> {
            let paths = locate_game().map_err(|e| e.to_string())?;
            let running = game::running_at(&paths.root);
            let steam = crosshair::locate_steam().map_err(|e| e.to_string())?;
            let user_dir =
                crosshair::user_dir_for(&steam, account_override).map_err(|e| e.to_string())?;
            crosshair::apply(&paths, &user_dir, &cfg).map_err(|e| e.to_string())?;
            Ok(running)
        },
        move |res| {
            handle.update(move |app, _| {
                let c = write(app);
                c.busy = false;
                match res {
                    Ok(Ok(running)) => {
                        c.saved = Some(cfg);
                        c.dirty = false;
                        c.themed_warning = false;
                        c.origin_label = i18n::crosshair_origin_applied().into();
                        let sub = if running {
                            Some(i18n::crosshair_applied_running_hint().into())
                        } else {
                            None
                        };
                        c.result_banner =
                            Some((Tone::Ok, i18n::crosshair_applied_ok().into(), sub));
                        on_applied(app);
                    }
                    Ok(Err(err)) | Err(err) => {
                        c.result_banner = Some((
                            Tone::Danger,
                            i18n::crosshair_apply_failed().into(),
                            Some(err),
                        ));
                    }
                }
            });
        },
    );
}

pub(crate) fn view<S: 'static>(
    state: &CrosshairState,
    game_running: bool,
    p: &Palette,
    kit: &Kit,
    hooks: Hooks<S>,
) -> El {
    let write = hooks.write;
    let sub = if state.dirty {
        i18n::crosshair_unsaved(&state.origin_label)
    } else {
        state.origin_label.clone()
    };

    let mut apply_btn = Button::new(i18n::crosshair_apply())
        .variant(ButtonVariant::Submit)
        .control_size(ControlSize::Regular)
        .on_press(move |s: &mut S| apply_crosshair(s, hooks));
    if state.busy {
        apply_btn = apply_btn.state(rune_kit::State::Disabled);
    }

    let actions = row()
        .gap(8.0)
        .center_y()
        .child(
            el().key("xh-reset").child(
                Button::new(i18n::crosshair_reset())
                    .variant(ButtonVariant::Outline)
                    .control_size(ControlSize::Regular)
                    .on_press(move |s: &mut S| write(s).reset_default())
                    .build(kit),
            ),
        )
        .child(el().key("xh-apply").child(apply_btn.build(kit)));

    let mut page = col()
        .key("crosshair-root")
        .w_full()
        .h_full()
        .padding(22.0)
        .gap(14.0)
        .child(ui_kit::page_header(
            i18n::crosshair_title(),
            Some(&sub),
            p,
            actions,
        ));

    page = render_banners(state, game_running, p, kit, page, write);

    let left_col = preview_column(state, p, kit, write);
    let right_col = controls_column(state, p, kit, write);

    page.child(
        row()
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .gap(18.0)
            .child(left_col)
            .child(right_col),
    )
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

fn preview_column<S: 'static>(
    state: &CrosshairState,
    p: &Palette,
    kit: &Kit,
    write: fn(&mut S) -> &mut CrosshairState,
) -> El {
    let preview_size = 340.0;
    let fg = Color {
        r: f32::from(state.config.color.r) / 255.0,
        g: f32::from(state.config.color.g) / 255.0,
        b: f32::from(state.config.color.b) / 255.0,
        a: 1.0,
    };

    let reticle_box = draw_reticle_preview(
        &state.config,
        preview_size,
        state.zoom,
        state.backdrop,
        fg,
        p,
    );
    let zoom_labels = CrosshairZoom::ALL.map(CrosshairZoom::label);
    let zoom_idx = CrosshairZoom::ALL
        .iter()
        .position(|&z| z == state.zoom)
        .unwrap_or(0);
    let backdrop_labels: Vec<&'static str> = CrosshairBackdrop::ALL
        .into_iter()
        .map(CrosshairBackdrop::label)
        .collect();
    let backdrop_idx = CrosshairBackdrop::ALL
        .iter()
        .position(|&b| b == state.backdrop)
        .unwrap_or(0);

    col()
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .gap(12.0)
        .child(reticle_box)
        .child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .wrap()
                .child(
                    text(
                        state
                            .steam_account_label
                            .clone()
                            .unwrap_or_else(|| i18n::crosshair_steam_unresolved().into()),
                    )
                    .font(MICRO_MONO)
                    .color(p.text_muted),
                )
                .child(spacer())
                .child(
                    row()
                        .gap(8.0)
                        .center_y()
                        .wrap()
                        .child(
                            el().key("xh-zoom-toggle").child(
                                SegmentedControl::new(&zoom_labels, Some(zoom_idx))
                                    .fit()
                                    .on_pick(move |s: &mut S, i, _| {
                                        if let Some(&picked) = CrosshairZoom::ALL.get(i) {
                                            write(s).zoom = picked;
                                        }
                                    })
                                    .build(kit),
                            ),
                        )
                        .child(
                            el().key("xh-backdrop-toggle").child(
                                SegmentedControl::new(&backdrop_labels, Some(backdrop_idx))
                                    .fit()
                                    .on_pick(move |s: &mut S, i, _| {
                                        if let Some(&picked) = CrosshairBackdrop::ALL.get(i) {
                                            write(s).backdrop = picked;
                                        }
                                    })
                                    .build(kit),
                            ),
                        ),
                ),
        )
        .child(preview_commands_card(state, p, kit, write))
}

fn preview_commands_card<S: 'static>(
    state: &CrosshairState,
    p: &Palette,
    kit: &Kit,
    write: fn(&mut S) -> &mut CrosshairState,
) -> El {
    let commands = state.commands_text().to_owned();
    let copy_cmd = commands.clone();
    col()
        .w_full()
        .padding(14.0)
        .gap(8.0)
        .radius(radius::MD)
        .continuous_corners()
        .fill(p.surface)
        .border(1.0, p.border)
        .child(
            row()
                .w_full()
                .center_y()
                .child(
                    text(i18n::crosshair_console_commands())
                        .font(KICKER)
                        .color(p.text_subtle),
                )
                .child(spacer())
                .child(
                    el().key("xh-copy-btn").child(
                        Button::new(if state.copied_feedback {
                            i18n::crosshair_copied()
                        } else {
                            i18n::crosshair_copy_commands()
                        })
                        .icon(&icons::COPY)
                        .variant(if state.copied_feedback {
                            ButtonVariant::Submit
                        } else {
                            ButtonVariant::Outline
                        })
                        .control_size(ControlSize::Regular)
                        .on_press(move |s: &mut S, tx: &mut Tx| {
                            tx.copy(copy_cmd.clone());
                            write(s).copied_feedback = true;
                        })
                        .build(kit),
                    ),
                ),
        )
        .child(
            el().w_full()
                .padding(10.0)
                .radius(radius::SM)
                .fill(p.sunken)
                .border(1.0, p.border)
                .child(
                    text(commands)
                        .font(type_::LABEL.mono())
                        .color(p.text_muted)
                        .w_full()
                        .wrap(),
                ),
        )
}

fn draw_reticle_preview(
    cfg: &CrosshairConfig,
    box_h: f32,
    zoom: CrosshairZoom,
    backdrop_kind: CrosshairBackdrop,
    fg: Color,
    p: &Palette,
) -> El {
    let zoom_f = zoom.factor();
    let backdrop_fill = if backdrop_kind == CrosshairBackdrop::Light {
        Color {
            r: 0.86,
            g: 0.85,
            b: 0.81,
            a: 1.0,
        }
    } else {
        Color {
            r: 0.08,
            g: 0.10,
            b: 0.13,
            a: 1.0,
        }
    };
    let mut inner = el().w_full().h_full().fill(backdrop_fill).center();
    if let Some(px) = backdrop_pixels(backdrop_kind) {
        inner = inner.child(
            el().key("xh-backdrop-img")
                .absolute(0.0, 0.0)
                .w_full()
                .h_full()
                .pixels_fit(px, SurfaceFit::Fill)
                .scale(zoom_f)
                .scale_motion(Curve::Instant),
        );
    }

    let pip_fg = fg.alpha(cfg.pip_opacity.clamp(0.0, 1.0));
    let pip_w = (cfg.width * zoom_f).max(0.0);
    let pip_h = (cfg.height * zoom_f).max(0.0);
    let gap = cfg.gap_px() * zoom_f;

    let stage_size = 320.0;
    let cx = stage_size * 0.5;
    let cy = stage_size * 0.5;
    let mut reticle = el().size(stage_size, stage_size);

    if cfg.pip_opacity > 0.01 && (pip_w > 0.0 || pip_h > 0.0) {
        let positions = [
            (cx - gap - pip_h, cy - pip_w * 0.5, pip_h, pip_w),
            (cx + gap, cy - pip_w * 0.5, pip_h, pip_w),
            (cx - pip_w * 0.5, cy - gap - pip_h, pip_w, pip_h),
            (cx - pip_w * 0.5, cy + gap, pip_w, pip_h),
        ];
        for (x, y, w, h) in positions {
            let mut pip = el()
                .absolute(x, y)
                .size(w.max(1.0), h.max(1.0))
                .fill(pip_fg);
            if cfg.pip_border {
                pip = pip.border(1.0, Color::BLACK.alpha(cfg.pip_opacity.clamp(0.0, 1.0)));
            }
            reticle = reticle.child(pip);
        }
    }

    let dot_size = (2.0 * zoom_f).max(2.0);
    if cfg.dot_outline_opacity > 0.01 {
        let out_size = dot_size + zoom_f * 1.5;
        reticle = reticle.child(
            el().absolute(cx - out_size * 0.5, cy - out_size * 0.5)
                .size(out_size, out_size)
                .radius(out_size * 0.5)
                .border(
                    (1.5 * (zoom_f / 3.0)).max(1.0),
                    Color::BLACK.alpha(cfg.dot_outline_opacity.clamp(0.0, 1.0)),
                ),
        );
    }
    if cfg.dot_opacity > 0.01 {
        reticle = reticle.child(
            el().absolute(cx - dot_size * 0.5, cy - dot_size * 0.5)
                .size(dot_size, dot_size)
                .radius(1.0)
                .fill(fg.alpha(cfg.dot_opacity.clamp(0.0, 1.0))),
        );
    }

    inner = inner.child(reticle).child(
        el().absolute(12.0, 12.0)
            .px(8.0)
            .py(3.0)
            .radius(4.0)
            .fill(p.sunken.alpha(0.78))
            .border(1.0, p.border)
            .child(
                text(i18n::crosshair_zoom(zoom.factor_str()))
                    .font(MICRO_MONO)
                    .color(p.text_muted),
            ),
    );
    ui_kit::framed_media(radius::MD, 1.0, p.border_strong, backdrop_fill, inner)
        .key("xh-preview-canvas")
        .w_full()
        .h(box_h)
}

fn controls_column<S: 'static>(
    state: &CrosshairState,
    p: &Palette,
    kit: &Kit,
    write: fn(&mut S) -> &mut CrosshairState,
) -> El {
    let cfg = state.config;
    let color_card = crosshair_color_card(cfg, p, kit, write);
    let pips_card = crosshair_pips_card(cfg, p, kit, write);
    let dot_card = crosshair_dot_card(cfg, p, kit, write);

    col()
        .key("crosshair-controls-scroll")
        .w(380.0)
        .h_full()
        .shrink()
        .min_h(0.0)
        .scroll(ScrollSpec::default())
        .child(
            col()
                .w_full()
                .gap(12.0)
                .pr(14.0)
                .child(color_card)
                .child(pips_card)
                .child(dot_card),
        )
        .scroll_bar_styled(ui_kit::scrollbar_style(p, kit))
}

fn crosshair_color_card<S: 'static>(
    cfg: CrosshairConfig,
    p: &Palette,
    kit: &Kit,
    write: fn(&mut S) -> &mut CrosshairState,
) -> El {
    let hex = format!("#{:02X}{:02X}{:02X}", cfg.color.r, cfg.color.g, cfg.color.b);
    let preview_swatch = Color {
        r: f32::from(cfg.color.r) / 255.0,
        g: f32::from(cfg.color.g) / 255.0,
        b: f32::from(cfg.color.b) / 255.0,
        a: 1.0,
    };
    let mut swatches = row().gap(6.0).center_y();
    for (rgb, label) in PRESET_SWATCHES {
        let active = cfg.color == rgb;
        let fill = Color {
            r: f32::from(rgb.r) / 255.0,
            g: f32::from(rgb.g) / 255.0,
            b: f32::from(rgb.b) / 255.0,
            a: 1.0,
        };
        swatches = swatches.child(
            el().key(format!("xh-swatch-{label}"))
                .size(26.0, 26.0)
                .cursor(Cursor::Pointer)
                .radius(radius::SM)
                .fill(fill)
                .border(
                    if active { 2.0 } else { 1.0 },
                    if active { p.accent } else { p.border_strong },
                )
                .on_press(move |s: &mut S| {
                    let c = write(s);
                    c.config.color = rgb;
                    c.mark_dirty();
                }),
        );
    }

    section_box(
        i18n::crosshair_section_colour(),
        p,
        col()
            .w_full()
            .gap(10.0)
            .child(
                row()
                    .w_full()
                    .gap(10.0)
                    .center_y()
                    .child(
                        el().size(28.0, 28.0)
                            .radius(radius::SM)
                            .fill(preview_swatch)
                            .border(1.0, p.border_strong),
                    )
                    .child(text(hex).font(MICRO_MONO).color(p.text))
                    .child(spacer())
                    .child(swatches),
            )
            .child(rgb_slider(
                "Red",
                i18n::crosshair_red(),
                cfg.color.r,
                p,
                kit,
                write,
                |c, v| {
                    c.color.r = v;
                },
            ))
            .child(rgb_slider(
                "Green",
                i18n::crosshair_green(),
                cfg.color.g,
                p,
                kit,
                write,
                |c, v| {
                    c.color.g = v;
                },
            ))
            .child(rgb_slider(
                "Blue",
                i18n::crosshair_blue(),
                cfg.color.b,
                p,
                kit,
                write,
                |c, v| {
                    c.color.b = v;
                },
            )),
    )
}

fn crosshair_pips_card<S: 'static>(
    cfg: CrosshairConfig,
    p: &Palette,
    kit: &Kit,
    write: fn(&mut S) -> &mut CrosshairState,
) -> El {
    section_box(
        i18n::crosshair_section_pips(),
        p,
        col()
            .w_full()
            .gap(10.0)
            .child(float_slider(
                "xh-length",
                i18n::crosshair_length(),
                cfg.height,
                SIZE_RANGE.0..=SIZE_RANGE.1,
                0.5,
                false,
                p,
                kit,
                write,
                |c, v| c.height = v,
            ))
            .child(float_slider(
                "xh-width",
                i18n::crosshair_thickness(),
                cfg.width,
                SIZE_RANGE.0..=SIZE_RANGE.1,
                0.5,
                false,
                p,
                kit,
                write,
                |c, v| c.width = v,
            ))
            .child(float_slider(
                "xh-gap",
                i18n::crosshair_gap(),
                cfg.gap,
                GAP_RANGE.0..=GAP_RANGE.1,
                1.0,
                false,
                p,
                kit,
                write,
                |c, v| c.gap = v,
            ))
            .child(float_slider(
                "xh-pip-op",
                i18n::crosshair_opacity(),
                cfg.pip_opacity,
                OPACITY_RANGE.0..=OPACITY_RANGE.1,
                0.05,
                true,
                p,
                kit,
                write,
                |c, v| c.pip_opacity = v,
            ))
            .child(
                row()
                    .w_full()
                    .gap(18.0)
                    .center_y()
                    .child(
                        el().key("xh-outline-sw").child(
                            Switch::new(cfg.pip_border)
                                .label(i18n::crosshair_pip_outline())
                                .on_toggle(move |s: &mut S| {
                                    let c = write(s);
                                    c.config.pip_border = !c.config.pip_border;
                                    c.mark_dirty();
                                })
                                .build(kit),
                        ),
                    )
                    .child(
                        el().key("xh-static-sw").child(
                            Switch::new(cfg.pip_gap_static)
                                .label(i18n::crosshair_static_gap())
                                .on_toggle(move |s: &mut S| {
                                    let c = write(s);
                                    c.config.pip_gap_static = !c.config.pip_gap_static;
                                    c.mark_dirty();
                                })
                                .build(kit),
                        ),
                    ),
            ),
    )
}

fn crosshair_dot_card<S: 'static>(
    cfg: CrosshairConfig,
    p: &Palette,
    kit: &Kit,
    write: fn(&mut S) -> &mut CrosshairState,
) -> El {
    section_box(
        i18n::crosshair_section_centre_dot(),
        p,
        col()
            .w_full()
            .gap(10.0)
            .child(float_slider(
                "xh-dot-op",
                i18n::crosshair_dot_opacity(),
                cfg.dot_opacity,
                OPACITY_RANGE.0..=OPACITY_RANGE.1,
                0.05,
                true,
                p,
                kit,
                write,
                |c, v| c.dot_opacity = v,
            ))
            .child(float_slider(
                "xh-dot-out-op",
                i18n::crosshair_outline_opacity(),
                cfg.dot_outline_opacity,
                OPACITY_RANGE.0..=OPACITY_RANGE.1,
                0.05,
                true,
                p,
                kit,
                write,
                |c, v| c.dot_outline_opacity = v,
            )),
    )
}

fn section_box(title: &str, p: &Palette, content: El) -> El {
    col()
        .w_full()
        .padding(16.0)
        .gap(10.0)
        .radius(radius::MD)
        .continuous_corners()
        .fill(p.surface)
        .border(1.0, p.border)
        .child(text(title.to_owned()).font(KICKER).color(p.text_subtle))
        .child(content)
}

fn rgb_slider<S: 'static>(
    key: &'static str,
    label: &'static str,
    val: u8,
    p: &Palette,
    kit: &Kit,
    write: fn(&mut S) -> &mut CrosshairState,
    assign: fn(&mut CrosshairConfig, u8),
) -> El {
    row()
        .w_full()
        .gap(10.0)
        .center_y()
        .child(text(label).font(type_::LABEL).color(p.text_muted).w(52.0))
        .child(
            el().grow(1.0).child(
                Slider::new(format!("xh-rgb-{key}"), f32::from(val))
                    .range(0.0..=255.0)
                    .step(1.0)
                    .width(210.0)
                    .hide_label()
                    .label(label)
                    .on_change(move |s: &mut S, v, _| {
                        #[allow(
                            clippy::cast_possible_truncation,
                            clippy::cast_sign_loss,
                            reason = "rounded and clamped to 0.0..=255.0 RGB channel range"
                        )]
                        let byte = v.round().clamp(0.0, 255.0) as u8;
                        let st = write(s);
                        assign(&mut st.config, byte);
                        st.mark_dirty();
                    })
                    .build(kit),
            ),
        )
        .child(
            text(format!("{val}"))
                .font(MICRO_MONO)
                .color(p.text)
                .w(34.0),
        )
}

#[allow(
    clippy::too_many_arguments,
    reason = "reusable studio slider widget takes key, bounds, theme, kit, and write/assign callbacks"
)]
fn float_slider<S: 'static>(
    key: &'static str,
    label: &'static str,
    val: f32,
    range: std::ops::RangeInclusive<f32>,
    step: f32,
    percent: bool,
    p: &Palette,
    kit: &Kit,
    write: fn(&mut S) -> &mut CrosshairState,
    assign: fn(&mut CrosshairConfig, f32),
) -> El {
    let val_str = if percent {
        format!("{:.0}%", val * 100.0)
    } else if (step - 1.0).abs() < f32::EPSILON {
        format!("{val:.0}")
    } else {
        format!("{val:.1}")
    };
    row()
        .w_full()
        .gap(10.0)
        .center_y()
        .child(text(label).font(type_::LABEL).color(p.text_muted).w(96.0))
        .child(
            el().grow(1.0).child(
                Slider::new(key, val)
                    .range(range)
                    .step(step)
                    .width(170.0)
                    .hide_label()
                    .label(label)
                    .on_change(move |s: &mut S, v, _| {
                        let st = write(s);
                        assign(&mut st.config, (v * 10.0).round() / 10.0);
                        st.mark_dirty();
                    })
                    .build(kit),
            ),
        )
        .child(text(val_str).font(MICRO_MONO).color(p.text).w(44.0))
}
