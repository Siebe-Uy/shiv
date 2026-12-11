//! Shared Settings layout building blocks inspired by `rex-rune`: grouped hairline-divided
//! cards, aligned rows, state chips, segmented controls with glyphs, and theme swatches.

use rune::tok::TextStyle;
use rune::{Cursor, El, Icon, Tx, col, el, icon, row, text};
use rune_kit::{Kit, State as KitState, Switch};

use crate::icons;
use crate::theme::{Palette, ThemeSwatch};

pub(super) use crate::ui_kit::{
    anchored_popover, choice_popover, popover_available_height, popup_button, popup_button_tx,
    selection_colors, tint,
};

pub(super) const PAGE_HEADER: TextStyle = TextStyle::new(17.0, 650.0);
pub(super) const SECTION_HEADING: TextStyle = TextStyle::new(13.0, 560.0);
pub(super) const ROW_LABEL: TextStyle = TextStyle::new(13.0, 450.0);
pub(super) const ROW_LABEL_MED: TextStyle = TextStyle::new(13.0, 560.0);
pub(super) const HELPER: TextStyle = TextStyle::new(11.5, 450.0);
pub(super) const GROUP_CAPS: TextStyle = TextStyle::new(10.5, 650.0).tracking(0.6);
pub(super) const CHIP_FONT: TextStyle = TextStyle::new(11.0, 560.0);
pub(super) const MONO_SMALL: TextStyle = TextStyle::new(11.5, 450.0).mono();

pub(super) const NAV_WIDTH: f32 = 212.0;
pub(super) const HEADER_H: f32 = 52.0;
pub(super) const PAGE_INSET: f32 = 24.0;
pub(super) const INSET: f32 = 12.0;
pub(super) const ROW_H: f32 = 40.0;
pub(super) const ROW_HELPER_H: f32 = 48.0;
pub(super) const CONTROL_H: f32 = 28.0;
pub(super) const CARD_RADIUS: f32 = 12.0;

/// Stacks Settings sections vertically with consistent `22 pt` rhythm.
pub(super) fn page(sections: impl IntoIterator<Item = El>) -> El {
    let mut c = col().w_full().gap(22.0);
    for s in sections {
        c = c.child(s);
    }
    c
}

/// A calm group heading followed by one or more cards and optional footnotes.
pub(super) fn section(title: &str, children: impl IntoIterator<Item = El>, p: &Palette) -> El {
    let mut body = col().w_full().gap(8.0);
    if !title.is_empty() {
        body = body.child(
            text(title.to_owned())
                .role("heading")
                .font(SECTION_HEADING)
                .color(p.text)
                .px(INSET),
        );
    }
    for child in children {
        body = body.child(child);
    }
    body
}

/// Grouped surface holding rows with automatic inset `1 pt` hairlines between every pair.
pub(super) fn card(rows: impl IntoIterator<Item = El>, p: &Palette) -> El {
    let mut c = col()
        .w_full()
        .radius(CARD_RADIUS)
        .continuous_corners()
        .fill(p.surface)
        .border(1.0, p.border.alpha(0.65));
    for (idx, row_el) in rows.into_iter().enumerate() {
        if idx > 0 {
            c = c.child(
                row()
                    .w_full()
                    .px(INSET)
                    .child(el().role("separator").grow(1.0).h(1.0).fill(tint(p, 0.07))),
            );
        }
        c = c.child(row_el);
    }
    c
}

/// Standard row frame inside a Settings [`card`].
pub(super) fn row_frame(has_helper: bool) -> El {
    row()
        .w_full()
        .min_h(if has_helper { ROW_HELPER_H } else { ROW_H })
        .px(INSET)
        .py(8.0)
        .gap(16.0)
        .center_y()
}

/// Left-hand text block of a row: primary label plus optional one-sentence helper.
pub(super) fn words(label: &str, detail: &str, p: &Palette) -> El {
    let mut block = col().grow(1.0).shrink().min_w(0.0).gap(2.0).child(
        text(label.to_owned())
            .font(ROW_LABEL)
            .color(p.text)
            .truncate(),
    );
    if !detail.is_empty() {
        block = block.child(
            text(detail.to_owned())
                .font(HELPER)
                .color(p.text_muted)
                .w_full()
                .wrap(),
        );
    }
    block
}

/// A labelled setting row: words on the left, control aligned to the trailing inset.
pub(super) fn setting_row(label: &str, detail: &str, control: El, p: &Palette) -> El {
    row_frame(!detail.is_empty())
        .child(words(label, detail, p))
        .child(control)
}

/// A setting row with a leading icon or favicon before the label.
pub(super) fn setting_row_leading(
    leading: El,
    label: &str,
    detail: &str,
    control: El,
    p: &Palette,
) -> El {
    row_frame(!detail.is_empty())
        .gap(12.0)
        .child(leading)
        .child(words(label, detail, p))
        .child(control)
}

/// Full-row clickable disclosure item with trailing value and right chevron.
pub(super) fn disclosure_row<S: 'static>(
    key: &'static str,
    leading: Option<El>,
    label: &str,
    detail: &str,
    current: &str,
    p: &Palette,
    on_press: fn(&mut S),
) -> El {
    let mut r = row_frame(!detail.is_empty())
        .key(key)
        .role("button")
        .label(label.to_owned())
        .gap(12.0)
        .cursor(Cursor::Pointer)
        .radius(CARD_RADIUS - 2.0)
        .continuous_corners()
        .hover(tint(p, 0.045))
        .press(tint(p, 0.08))
        .on_press(move |s: &mut S| on_press(s));
    if let Some(lead) = leading {
        r = r.child(lead);
    }
    r = r.child(words(label, detail, p));
    if !current.is_empty() {
        r = r.child(
            text(current.to_owned())
                .font(ROW_LABEL)
                .color(p.text_muted)
                .truncate()
                .max_w(220.0),
        );
    }
    r.child(icon(&icons::CHEVRON_RIGHT, 14.0).color(p.text_subtle))
}

/// Quiet caption placed beneath a Settings card.
pub(super) fn footnote(words: impl Into<String>, p: &Palette) -> El {
    text(words.into())
        .font(HELPER)
        .color(p.text_muted)
        .w_full()
        .wrap()
        .px(INSET)
}

/// Semantic tone for a read-only [`state_chip`].
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ChipTone {
    Good,
    Off,
    Attention,
}

/// Compact rounded-rectangle status readout (`20 pt` tall, never mistaken for a pill button).
pub(super) fn state_chip(key: &str, label: &str, tone: ChipTone, p: &Palette) -> El {
    let (fg, mut chip) = match tone {
        ChipTone::Good => (p.text, row().fill(tint(p, 0.07))),
        ChipTone::Off => (p.text_muted, row().border(1.0, tint(p, 0.12))),
        ChipTone::Attention => (p.warn, row().fill(p.warn_soft)),
    };
    chip = chip
        .key(key.to_owned())
        .role("status")
        .label(label.to_owned())
        .h(20.0)
        .px(7.0)
        .gap(4.0)
        .center()
        .radius(6.0)
        .continuous_corners();
    if tone == ChipTone::Good {
        chip = chip.child(icon(&icons::CHECK, 11.0).color(p.accent));
    }
    chip.child(text(label.to_owned()).font(CHIP_FONT).color(fg))
}

/// Trailing switch with accessible label hidden so the row's label speaks once.
pub(super) fn switch_control<S: 'static>(
    key: impl Into<String>,
    on: bool,
    a11y_label: &str,
    disabled: bool,
    kit: &Kit,
    on_toggle: impl Fn(&mut S) + 'static,
) -> El {
    let mut sw = Switch::new(on)
        .label(a11y_label.to_owned())
        .hide_label()
        .on_toggle(on_toggle);
    if disabled {
        sw = sw.state(KitState::Disabled);
    }
    el().key(key.into()).child(sw.build(kit))
}

/// One choice in a [`segmented`] control, with an optional leading icon.
#[derive(Clone, Copy)]
pub(super) struct Segment<'a> {
    pub(super) label: &'a str,
    pub(super) icon: Option<&'static Icon>,
}

impl<'a> Segment<'a> {
    pub(super) const fn new(label: &'a str) -> Self {
        Self { label, icon: None }
    }

    pub(super) const fn icon(mut self, glyph: &'static Icon) -> Self {
        self.icon = Some(glyph);
        self
    }
}

/// Equal-width segmented control with a gliding selection surface and optional leading glyphs.
#[allow(clippy::cast_precision_loss, reason = "segment count is at most 4")]
pub(super) fn segmented<S: 'static>(
    key: &'static str,
    seg_width: f32,
    segments: &[Segment<'_>],
    selected: Option<usize>,
    p: &Palette,
    kit: &Kit,
    on_pick: impl Fn(&mut S, usize, &mut Tx) + Clone + 'static,
) -> El {
    let count = segments.len().max(1);
    let total_w = seg_width * (count as f32);
    let mut root = row()
        .key(key)
        .role("radiogroup")
        .w(total_w)
        .h(CONTROL_H)
        .center_y()
        .radius(8.0)
        .continuous_corners()
        .fill(if p.is_dark { p.sunken } else { p.pill })
        .border(1.0, p.border);

    if let Some(idx) = selected {
        root = root.child(
            el().key(format!("{key}-ind"))
                .absolute((idx as f32) * seg_width + 1.0, 1.0)
                .size(seg_width - 2.0, CONTROL_H - 2.0)
                .radius(7.0)
                .continuous_corners()
                .fill(p.surface_raised)
                .border(1.0, p.border_strong.alpha(0.75))
                .motion(kit.motion.control),
        );
    }

    for (idx, seg) in segments.iter().enumerate() {
        let on = selected == Some(idx);
        let fg = if on { p.text } else { p.text_muted };
        let cb = on_pick.clone();
        let mut cell = row()
            .key(format!("{key}-seg-{idx}"))
            .role("radio")
            .label(seg.label.to_owned())
            .w(seg_width)
            .h(CONTROL_H)
            .px(8.0)
            .gap(6.0)
            .center()
            .radius(7.0)
            .continuous_corners()
            .on_press(move |s: &mut S, tx: &mut Tx| cb(s, idx, tx));
        if !on {
            cell = cell
                .cursor(Cursor::Pointer)
                .hover(tint(p, 0.05))
                .press(tint(p, 0.09));
        }
        if let Some(glyph) = seg.icon {
            cell = cell.child(icon(glyph, 14.0).color(if on { p.accent } else { fg }));
        }
        cell = cell.child(
            text(seg.label.to_owned())
                .font(if on { ROW_LABEL_MED } else { ROW_LABEL })
                .color(fg)
                .truncate(),
        );
        root = root.child(cell);
    }
    root
}

/// Crisp `32×16` rounded palette swatch shared by the Theme row and the Theme picker list.
pub(super) fn theme_swatch_el(p: &Palette, s: ThemeSwatch) -> El {
    row()
        .size(32.0, 16.0)
        .clip_rounded(4.5)
        .child(el().size(11.0, 16.0).fill(s.stage))
        .child(el().size(6.0, 16.0).fill(s.surface))
        .child(el().size(10.0, 16.0).fill(s.primary))
        .child(el().size(5.0, 16.0).fill(s.accent))
        .child(
            el().pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                .radius(4.5)
                .border(1.0, tint(p, 0.24)),
        )
}

/// Recessed `Search settings` / popover filter box sharing one height, radius, and focus ring.
pub(super) fn search_box(key: &'static str, height: f32, p: &Palette, input: El) -> El {
    row()
        .key(key)
        .w_full()
        .h(height)
        .px(4.0)
        .center_y()
        .radius(8.0)
        .continuous_corners()
        .fill(tint(p, 0.055))
        .border(1.0, tint(p, 0.08))
        .focus_within_ring(1.5, 0.0, p.accent.alpha(0.75))
        .child(input.w_full())
}
