//! Shared Store & Installed mod card / list row geometry, cover rendering, and view-mode toggle.

use rune::tok::{TextStyle, radius};
use rune::{Cursor, El, Pixels, SurfaceFit, Tx, col, el, icon, row};
use rune_kit::{ControlSize, IconButton, IconButtonVariant, Kit};

use crate::browse::BrowseViewMode;
use crate::i18n;
use crate::icons;
use crate::theme::Palette;

pub(crate) const CARD_TITLE: TextStyle = TextStyle::new(13.5, 650.0);

pub(crate) const GRID_CARD_HEIGHT: f32 = 282.0;
pub(crate) const GRID_ROW_GAP: f32 = 14.0;
pub(crate) const GRID_ROW_PITCH: f32 = GRID_CARD_HEIGHT + GRID_ROW_GAP;
pub(crate) const GRID_COVER_HEIGHT: f32 = 152.0;

pub(crate) const LIST_ROW_HEIGHT: f32 = 64.0;
pub(crate) const LIST_ROW_GAP: f32 = 8.0;
pub(crate) const LIST_ROW_PITCH: f32 = LIST_ROW_HEIGHT + LIST_ROW_GAP;
pub(crate) const LIST_THUMB_WIDTH: f32 = 86.0;
pub(crate) const LIST_THUMB_HEIGHT: f32 = 48.0;

/// Responsive grid column count shared by Browse and Installed screens.
pub(crate) fn grid_columns(stage_width: f32) -> usize {
    if stage_width >= 1480.0 {
        5
    } else if stage_width >= 1160.0 {
        4
    } else if stage_width >= 860.0 {
        3
    } else if stage_width >= 560.0 {
        2
    } else {
        1
    }
}

/// Cover image surface with rounded corners and fallback cube/music glyph.
pub(crate) fn cover_box(
    pixels: Option<&Pixels>,
    is_audio: bool,
    width: Option<f32>,
    height: f32,
    p: &Palette,
) -> El {
    let mut box_el = el().key("thumb").h(height).fill(p.sunken);
    box_el = if let Some(w) = width {
        box_el.w(w).radius(radius::SM).clip_rounded(radius::SM)
    } else {
        let top_r = (radius::MD - 1.5).max(0.0);
        box_el
            .w_full()
            .corners([top_r, top_r, 0.0, 0.0])
            .clip_corners([top_r, top_r, 0.0, 0.0])
    };
    if let Some(px) = pixels {
        box_el.pixels_fit(px, SurfaceFit::Fill)
    } else {
        let glyph = if is_audio {
            &icons::MUSIC
        } else {
            &icons::CUBE
        };
        let size = if width.is_some() { 20.0 } else { 24.0 };
        box_el
            .center()
            .child(icon(glyph, size).key("placeholder").color(p.text_subtle))
    }
}

/// Square hero head portrait box (used on cards and list rows).
pub(crate) fn hero_head_box(
    key: impl Into<String>,
    edge: f32,
    pixels: Option<&Pixels>,
    p: &Palette,
) -> El {
    let mut box_el = el()
        .key(key.into())
        .size(edge, edge)
        .radius(radius::SM)
        .clip_rounded(radius::SM);
    if let Some(px) = pixels {
        box_el = box_el.pixels_fit(px, SurfaceFit::Fit);
    } else {
        box_el = box_el.fill(p.sunken).border(1.0, p.border);
    }
    box_el
}

/// Outer card container shared between Store and Installed grid views.
pub(crate) fn grid_card_frame(key: String, selected: bool, p: &Palette) -> El {
    let border_w = if selected { 1.5 } else { 1.0 };
    col()
        .key(key)
        .grow(1.0)
        .min_w(0.0)
        .shrink()
        .h(GRID_CARD_HEIGHT)
        .cursor(Cursor::Pointer)
        .radius(radius::MD)
        .continuous_corners()
        .clip_rounded(radius::MD)
        .padding(border_w)
        .fill(if selected { p.accent_soft } else { p.surface })
        .border(border_w, if selected { p.accent } else { p.border })
        .hover_fill(if selected {
            p.accent_soft
        } else {
            p.surface_raised
        })
        .hover_border(if selected { p.accent } else { p.border_strong })
        .press_scale(0.996)
}

/// Outer row container shared between Store and Installed list views.
pub(crate) fn list_row_frame(key: String, selected: bool, p: &Palette) -> El {
    row()
        .key(key)
        .w_full()
        .h(LIST_ROW_HEIGHT)
        .px(10.0)
        .gap(12.0)
        .center_y()
        .cursor(Cursor::Pointer)
        .radius(radius::MD)
        .continuous_corners()
        .clip_rounded(radius::MD)
        .fill(if selected { p.accent_soft } else { p.surface })
        .border(
            if selected { 1.5 } else { 1.0 },
            if selected { p.accent } else { p.border },
        )
        .hover_fill(if selected {
            p.accent_soft
        } else {
            p.surface_raised
        })
        .hover_border(if selected { p.accent } else { p.border_strong })
        .press_scale(0.997)
}

/// Compact Grid / List mode toggle button pair shared across Browse and Installed toolbars.
pub(crate) fn view_mode_toggle<S: 'static>(
    view_mode: BrowseViewMode,
    scroll_key: &'static str,
    p: &Palette,
    kit: &Kit,
    set_view_mode: fn(&mut S, BrowseViewMode),
) -> El {
    let is_grid = view_mode == BrowseViewMode::Grid;
    let grid_btn = IconButton::new(&icons::BROWSE)
        .variant(if is_grid {
            IconButtonVariant::Submit
        } else {
            IconButtonVariant::GhostMuted
        })
        .control_size(ControlSize::Regular)
        .label(i18n::browse_view_grid())
        .help(i18n::browse_view_grid())
        .on_press(move |s: &mut S, tx: &mut Tx| {
            set_view_mode(s, BrowseViewMode::Grid);
            tx.scroll_to_y(scroll_key, 0.0);
        })
        .build(kit)
        .key(format!("{scroll_key}-view-grid"));
    let list_btn = IconButton::new(&icons::LIST)
        .variant(if is_grid {
            IconButtonVariant::GhostMuted
        } else {
            IconButtonVariant::Submit
        })
        .control_size(ControlSize::Regular)
        .label(i18n::browse_view_list())
        .help(i18n::browse_view_list())
        .on_press(move |s: &mut S, tx: &mut Tx| {
            set_view_mode(s, BrowseViewMode::List);
            tx.scroll_to_y(scroll_key, 0.0);
        })
        .build(kit)
        .key(format!("{scroll_key}-view-list"));

    row()
        .gap(2.0)
        .padding(2.0)
        .radius(radius::SM)
        .fill(if p.is_dark { p.sunken } else { p.surface })
        .border(1.0, p.border_strong)
        .child(grid_btn)
        .child(list_btn)
}

/// Clickable checkbox control for multi-select cards and list rows.
pub(crate) fn selection_checkbox<S: 'static>(
    key: String,
    selected: bool,
    a11y_label: String,
    on_cover: bool,
    p: &Palette,
    on_toggle: impl Fn(&mut S) + 'static,
) -> El {
    let mut box_el = el()
        .size(20.0, 20.0)
        .center()
        .radius(4.0)
        .fill(if selected {
            p.accent
        } else if on_cover {
            rune::Color::BLACK.alpha(0.55)
        } else {
            p.sunken
        })
        .border(
            1.5,
            if selected {
                p.accent
            } else if on_cover {
                rune::Color::WHITE.alpha(0.45)
            } else {
                p.border_strong
            },
        );
    if selected {
        box_el = box_el.child(icon(&icons::CHECK, 12.0).color(p.accent_fg));
    }
    el().key(key)
        .size(28.0, 28.0)
        .center()
        .cursor(Cursor::Pointer)
        .radius(radius::SM)
        .hover_fill(if on_cover {
            rune::Color::BLACK.alpha(0.25)
        } else {
            p.pill_hover
        })
        .label(a11y_label.clone())
        .help(a11y_label)
        .child(box_el)
        .on_press(move |s: &mut S| on_toggle(s))
}
