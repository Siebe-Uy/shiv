//! CompLock preview drawers, before/after comparison widget, choice tiles,
//! and web-builder configurator cards/dialogs.

use rune::tok::{radius, type_};
use rune::{El, SurfaceFit, col, el, row, spacer, text};
use rune_kit::{Button, ButtonVariant, ControlSize, Divider, Kit};
use shiv_app::builder_bridge::BuilderKind;
use shiv_app::format::fmt_bytes;
use shiv_core::complock::{BuilderPak, Choice, PackOption, site_url};

use super::cards::status_chip;
use super::{CARD_TITLE, CompLockState, Hooks, KICKER, MICRO_MONO};
use crate::i18n;
use crate::performance::PerfState;
use crate::theme::Palette;
use crate::ui_kit;

pub(super) fn web_configurators_card<S: 'static>(
    perf: &PerfState,
    game_running: bool,
    p: &Palette,
    kit: &Kit,
    hooks: Hooks<S>,
) -> El {
    let open_builder = hooks.open_builder;
    let restore_builder = hooks.restore_builder;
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
        header = header.child(status_chip(i18n::installed_label(), true, p));
    }
    header = header.child(spacer());
    if let Some(ref restore_id) = perf.builder_hitsound_restore_id {
        let rid = restore_id.clone();
        let fallback = i18n::complock_hitsound_title().to_owned();
        let mut rbtn = Button::new(i18n::installed_restore_previous())
            .variant(ButtonVariant::Outline)
            .control_size(ControlSize::Regular)
            .on_press(move |s: &mut S| restore_builder(s, rid.clone(), fallback.clone()));
        if game_running {
            rbtn = rbtn.state(rune_kit::State::Disabled);
        }
        header = header.child(el().key("cl-hitsound-restore").child(rbtn.build(kit)));
    }
    header = header.child(
        el().key("cl-hitsound-open").child(
            Button::new(i18n::complock_hitsound_btn())
                .variant(ButtonVariant::Outline)
                .control_size(ControlSize::Regular)
                .on_press(move |s: &mut S| open_builder(s, BuilderKind::Hitsound))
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
                .continuous_corners()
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
                    text(i18n::complock_hitsound_hint())
                        .font(type_::LABEL)
                        .color(p.text_muted)
                        .w_full()
                        .wrap(),
                ),
        )
}

pub(super) fn hpbars_action_bar<S: 'static>(
    perf: &PerfState,
    opt_title: &str,
    game_running: bool,
    p: &Palette,
    kit: &Kit,
    hooks: Hooks<S>,
) -> El {
    let open_builder = hooks.open_builder;
    let mut hpbars_bar = row().w_full().gap(8.0).center_y();
    if let Some(BuilderPak::HpBars { custom }) = perf.builder_hpbars {
        hpbars_bar = hpbars_bar.child(status_chip(
            if custom {
                i18n::complock_custom_build()
            } else {
                i18n::installed_label()
            },
            true,
            p,
        ));
    }
    if let Some(ref restore_id) = perf.builder_hpbars_restore_id {
        let rid = restore_id.clone();
        let fallback = opt_title.to_owned();
        let restore_builder = hooks.restore_builder;
        let mut rbtn = Button::new(i18n::installed_restore_previous())
            .variant(ButtonVariant::Outline)
            .control_size(ControlSize::Regular)
            .on_press(move |s: &mut S| restore_builder(s, rid.clone(), fallback.clone()));
        if game_running {
            rbtn = rbtn.state(rune_kit::State::Disabled);
        }
        hpbars_bar = hpbars_bar.child(el().key("cl-hpbar-restore").child(rbtn.build(kit)));
    }
    hpbars_bar.child(
        el().key("cl-hpbar-builder").child(
            Button::new(i18n::complock_open_hpbars_builder())
                .variant(ButtonVariant::Outline)
                .control_size(ControlSize::Regular)
                .on_press(move |s: &mut S| open_builder(s, BuilderKind::HpBars))
                .build(kit),
        ),
    )
}

/// Modal asking the user to confirm before installing or overwriting a builder `.vpk` sent from the browser.
pub(crate) fn builder_confirm_dialog<S: 'static>(
    modal: &crate::PendingBuilderModal,
    game_running: bool,
    p: &Palette,
    kit: &Kit,
    on_confirm: fn(&mut S),
    on_cancel: fn(&mut S),
) -> El {
    let upload = &modal.upload;
    let busy = modal.busy;
    let error = modal.error.as_deref();
    let kind_label = match upload.kind {
        BuilderKind::Hitsound => i18n::complock_builder_kind_hitsound(),
        BuilderKind::HpBars => i18n::complock_builder_kind_hpbars(),
    };
    let size_label = fmt_bytes(upload.byte_len as u64);
    let is_replace = upload.existing_name.is_some() || upload.existing_pak.is_some();

    let (title, body, confirm_label) = if is_replace {
        let name = upload
            .existing_name
            .as_deref()
            .unwrap_or_else(|| upload.detected.display_name());
        let pak = upload.existing_pak.as_deref().unwrap_or("pakXX_dir.vpk");
        (
            i18n::complock_builder_confirm_replace_title(kind_label),
            i18n::complock_builder_confirm_replace_body(name, pak, &size_label),
            if busy {
                i18n::updating_ellipsis()
            } else {
                i18n::complock_builder_confirm_replace_btn()
            },
        )
    } else {
        (
            i18n::complock_builder_confirm_install_title(kind_label),
            i18n::complock_builder_confirm_install_body(kind_label, &size_label),
            if busy {
                i18n::installing_ellipsis()
            } else {
                i18n::complock_builder_confirm_install_btn()
            },
        )
    };

    let mut cancel_btn = Button::new(i18n::cancel())
        .variant(ButtonVariant::Ghost)
        .control_size(ControlSize::Regular)
        .on_press(move |s: &mut S| on_cancel(s));
    if busy {
        cancel_btn = cancel_btn.state(rune_kit::State::Disabled);
    }

    let mut apply_btn = Button::new(confirm_label)
        .variant(ButtonVariant::Submit)
        .control_size(ControlSize::Regular)
        .on_press(move |s: &mut S| on_confirm(s));
    if busy || game_running {
        apply_btn = apply_btn.state(rune_kit::State::Disabled);
    }

    let mut card = col()
        .w_full()
        .gap(12.0)
        .child(
            text(i18n::complock_builder_confirm_kicker())
                .font(KICKER)
                .color(p.text_subtle),
        )
        .child(text(title).font(CARD_TITLE).color(p.text))
        .child(
            text(body)
                .font(type_::LABEL)
                .color(p.text_muted)
                .w_full()
                .wrap(),
        );
    if let Some(err) = error {
        card = card.child(
            text(err.to_owned())
                .font(type_::LABEL)
                .color(p.danger)
                .w_full()
                .wrap(),
        );
    }
    card = card.child(ui_kit::modal_footer(vec![
        cancel_btn.build(kit).key("builder-confirm-cancel"),
        apply_btn.build(kit).key("builder-confirm-apply"),
    ]));

    let dismiss: Option<ui_kit::VoidCallback<S>> = if busy {
        None
    } else {
        Some(Box::new(move |s: &mut S| on_cancel(s)))
    };
    ui_kit::modal_backdrop(
        "builder-confirm-dlg",
        ui_kit::DialogSize::Normal,
        p,
        card,
        dismiss,
    )
}

pub(super) fn option_preview_drawer<S: 'static>(
    state: &CompLockState,
    opt: &PackOption,
    preview_w: f32,
    preview_h: f32,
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
            preview_w,
            preview_h,
            p,
            lens,
        ));
    } else if !opt.pics.is_empty() {
        let pic_w = preview_w.min(260.0);
        let pic_h = (pic_w * 220.0 / 260.0).round().max(130.0);
        let mut pic_row = row().w_full().gap(10.0).wrap();
        for pic in &opt.pics {
            let mut pic_inner = el().w_full().h_full().fill(p.sunken);
            if let Some(url) = site_url(&pic.src) {
                if let Some(px) = state.preview_pixels.get(&url) {
                    pic_inner = pic_inner.pixels_fit(px, SurfaceFit::Fit);
                } else {
                    state.preview_pool.request(&url);
                }
            }
            let box_el = ui_kit::framed_media(radius::SM, 1.0, p.border, p.sunken, pic_inner)
                .w(pic_w)
                .h(pic_h);
            pic_row = pic_row.child(
                col().w(pic_w).gap(4.0).child(box_el).child(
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

#[allow(
    clippy::too_many_arguments,
    reason = "before/after comparison takes option metadata, responsive dimensions, palette, and lens"
)]
fn before_after_widget<S: 'static>(
    state: &CompLockState,
    opt: &PackOption,
    before_path: &str,
    after_path: &str,
    preview_w: f32,
    preview_h: f32,
    p: &Palette,
    lens: fn(&mut S) -> &mut CompLockState,
) -> El {
    let split = state.compare_split_for(&opt.id, opt.split.unwrap_or(50));
    let inner_w = (preview_w - 2.0).max(160.0);
    let inner_h = (preview_h - 2.0).max(90.0);
    let split_x = inner_w * split;

    let mut before_el = el().w(inner_w).h(inner_h).fill(p.sunken);
    if let Some(url) = site_url(before_path) {
        if let Some(px) = state.preview_pixels.get(&url) {
            before_el = before_el.pixels_fit(px, SurfaceFit::Fill);
        } else {
            state.preview_pool.request(&url);
        }
    }

    let mut after_inner = el()
        .absolute(0.0, 0.0)
        .size(inner_w, inner_h)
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
        .size(split_x, inner_h)
        .clip_rounded(0.0)
        .child(after_inner);

    let divider = el()
        .absolute((split_x - 1.0).max(0.0), 0.0)
        .size(2.0, inner_h)
        .fill(p.accent);
    let knob = el()
        .absolute(
            (split_x - 13.0).clamp(0.0, (inner_w - 26.0).max(0.0)),
            inner_h * 0.5 - 13.0,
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

    let stage_inner = el()
        .w(inner_w)
        .h(inner_h)
        .fill(p.sunken)
        .child(before_el)
        .child(after_clip)
        .child(divider)
        .child(knob)
        .child(badge_after)
        .child(badge_before);

    let drag_opt_id = opt.id.clone();
    let wipe_box = ui_kit::framed_media(radius::MD, 1.0, p.border_strong, p.sunken, stage_inner)
        .key(format!("compare-stage-{}", opt.id))
        .w(preview_w)
        .h(preview_h)
        .on_drag(move |s: &mut S, drag, _| {
            let ratio = (drag.x / drag.w.max(1.0)).clamp(0.05, 0.95);
            lens(s).set_compare_split(&drag_opt_id, ratio);
        });

    col()
        .w(preview_w)
        .gap(8.0)
        .child(wipe_box)
        .child(before_after_presets(&opt.id, split, preview_w, p, lens))
}

fn before_after_presets<S: 'static>(
    opt_id: &str,
    split: f32,
    preview_w: f32,
    p: &Palette,
    lens: fn(&mut S) -> &mut CompLockState,
) -> El {
    let pct_display = format!("{:.0}", split * 100.0);
    let mut chips = row().gap(6.0).center_y().wrap();
    for pct in [15_u8, 35, 50, 65, 85] {
        let ratio = f32::from(pct) / 100.0;
        let active = (split - ratio).abs() < 0.08;
        let id = opt_id.to_owned();
        chips = chips.child(
            el().key(format!("split-preset-{opt_id}-{pct}"))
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
                .on_press(move |s: &mut S| lens(s).set_compare_split(&id, ratio)),
        );
    }
    let hint = text(i18n::drag_to_compare(&pct_display))
        .font(MICRO_MONO)
        .color(p.text_subtle);
    if preview_w < 380.0 {
        col().w(preview_w).gap(6.0).child(hint).child(chips)
    } else {
        row()
            .w(preview_w)
            .gap(6.0)
            .center_y()
            .child(hint)
            .child(spacer())
            .child(chips)
    }
}

pub(super) fn choice_tile<S: 'static>(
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
