//! Shared UI building blocks for consistent spacing, inputs, banners, pills, and modals.

use rune::tok::{TextStyle, radius, type_};
use rune::{Color, Cursor, El, Icon, TextEdit, Tx, col, el, icon, row, spacer, text};
use rune_kit::{Button, ButtonVariant, ControlSize, Kit, ScrollBarStyle, TextInput};

use crate::icons;
use crate::theme::Palette;

pub(crate) const KICKER: TextStyle = TextStyle::new(10.5, 700.0).mono().tracking(0.8);
pub(crate) const PAGE_TITLE: TextStyle = TextStyle::new(22.0, 700.0);
pub(crate) const CARD_TITLE: TextStyle = TextStyle::new(14.5, 650.0);
pub(crate) const MICRO_MONO: TextStyle = TextStyle::new(10.5, 600.0).mono();

pub(crate) type EditCallback<S> = Box<dyn for<'r> Fn(&'r mut S) -> &'r mut TextEdit + 'static>;
pub(crate) type TxCallback<S> = Box<dyn Fn(&mut S, &mut Tx) + 'static>;
pub(crate) type VoidCallback<S> = Box<dyn Fn(&mut S) + 'static>;

/// Single-line text field configuration built on `rune_kit::TextInput` so text is vertically centered and cleanly padded.
pub(crate) struct InputSpec<'a, S: 'static> {
    pub(crate) key: &'static str,
    pub(crate) edit: &'a TextEdit,
    pub(crate) placeholder: &'a str,
    pub(crate) a11y_label: &'a str,
    pub(crate) leading: Option<&'static Icon>,
    pub(crate) clear_button: bool,
    pub(crate) invalid: bool,
    pub(crate) read_only: bool,
    pub(crate) height: f32,
    pub(crate) on_edit: EditCallback<S>,
    pub(crate) on_change: Option<TxCallback<S>>,
    pub(crate) on_submit: Option<TxCallback<S>>,
    pub(crate) on_clear: Option<TxCallback<S>>,
}

impl<'a, S: 'static> InputSpec<'a, S> {
    pub(crate) fn new(
        key: &'static str,
        edit: &'a TextEdit,
        placeholder: &'a str,
        on_edit: impl for<'r> Fn(&'r mut S) -> &'r mut TextEdit + 'static,
    ) -> Self {
        Self {
            key,
            edit,
            placeholder,
            a11y_label: placeholder,
            leading: None,
            clear_button: false,
            invalid: false,
            read_only: false,
            height: 36.0,
            on_edit: Box::new(on_edit),
            on_change: None,
            on_submit: None,
            on_clear: None,
        }
    }

    pub(crate) fn label(mut self, label: &'a str) -> Self {
        self.a11y_label = label;
        self
    }

    pub(crate) fn clear_button(mut self, on: bool) -> Self {
        self.clear_button = on;
        self
    }

    pub(crate) fn leading(mut self, icon: &'static Icon) -> Self {
        self.leading = Some(icon);
        self
    }

    pub(crate) fn invalid(mut self, invalid: bool) -> Self {
        self.invalid = invalid;
        self
    }

    pub(crate) fn read_only(mut self, read_only: bool) -> Self {
        self.read_only = read_only;
        self
    }

    pub(crate) fn height(mut self, height: f32) -> Self {
        self.height = height;
        self
    }

    pub(crate) fn on_change(mut self, f: impl Fn(&mut S, &mut Tx) + 'static) -> Self {
        self.on_change = Some(Box::new(f));
        self
    }

    pub(crate) fn on_submit(mut self, f: impl Fn(&mut S, &mut Tx) + 'static) -> Self {
        self.on_submit = Some(Box::new(f));
        self
    }

    pub(crate) fn on_clear(mut self, f: impl Fn(&mut S, &mut Tx) + 'static) -> Self {
        self.on_clear = Some(Box::new(f));
        self
    }

    pub(crate) fn build(self, p: &Palette, kit: &Kit) -> El {
        let edit_cb = self.on_edit;
        let mut field = TextInput::new(self.edit)
            .plain()
            .large()
            .height(self.height)
            .width(None)
            .text_style(type_::BODY)
            .placeholder(self.placeholder)
            .label(self.a11y_label)
            .invalid(self.invalid)
            .read_only(self.read_only)
            .on_edit(move |s: &mut S| edit_cb(s));
        if let Some(icon_ref) = self.leading {
            field = field.leading_icon(icon_ref);
        }
        if self.clear_button && !self.edit.text.is_empty() {
            field = field.clear_button();
        }
        if let Some(cb) = self.on_change {
            field = field.on_change(move |s: &mut S, tx| cb(s, tx));
        }
        if let Some(cb) = self.on_submit {
            field = field.on_submit(move |s: &mut S, tx| cb(s, tx));
        }
        if let Some(cb) = self.on_clear {
            field = field.on_action(move |s: &mut S, tx| cb(s, tx));
        }

        let border = if self.invalid {
            p.danger
        } else if self.edit.focused {
            p.accent
        } else {
            p.border_strong
        };
        let fill = if p.is_dark {
            p.sunken
        } else {
            p.surface_raised
        };

        el().key(self.key)
            .w_full()
            .h(self.height + 2.0)
            .px(4.0)
            .center_y()
            .radius(radius::SM)
            .fill(fill)
            .border(1.0, border)
            .child(field.build(kit))
    }
}

/// Renders a compact bordered badge pill.
pub(crate) fn pill(label: &str, fill: Color, border: Color, fg: Color) -> El {
    el().px(8.0)
        .py(3.0)
        .radius(4.0)
        .fill(fill)
        .border(1.0, border)
        .child(text(label.to_owned()).font(MICRO_MONO).color(fg))
}

/// Semantic tone for inline notification banners.
#[derive(Clone, Copy)]
pub(crate) enum Tone {
    Info,
    Warn,
    Danger,
    Ok,
}

/// Renders a dismissible or persistent inline status banner.
#[allow(clippy::too_many_arguments)]
pub(crate) fn banner<S: 'static>(
    key: &'static str,
    tone: Tone,
    title: impl Into<String>,
    detail: Option<String>,
    action: Option<(&'static str, VoidCallback<S>)>,
    on_dismiss: Option<VoidCallback<S>>,
    p: &Palette,
    kit: &Kit,
) -> El {
    let (fill, border, fg) = match tone {
        Tone::Info => (p.accent_soft, p.accent.alpha(0.45), p.accent),
        Tone::Warn => (p.warn_soft, p.warn.alpha(0.45), p.warn),
        Tone::Danger => (p.danger_soft, p.danger.alpha(0.5), p.danger),
        Tone::Ok => (p.ok_soft, p.ok.alpha(0.45), p.ok),
    };

    let mut body = col().grow(1.0).min_w(0.0).shrink().gap(3.0).child(
        text(title.into())
            .font(type_::LABEL)
            .color(fg)
            .w_full()
            .wrap(),
    );
    if let Some(sub) = detail.filter(|s| !s.is_empty()) {
        body = body.child(
            text(sub)
                .font(type_::LABEL)
                .color(p.text_muted)
                .w_full()
                .wrap(),
        );
    }

    let mut content = row()
        .w_full()
        .gap(10.0)
        .center_y()
        .child(icon(&icons::ALERT, 15.0).color(fg))
        .child(body);

    if let Some((btn_label, cb)) = action {
        content = content.child(
            el().key(format!("{key}-act")).child(
                Button::new(btn_label)
                    .variant(ButtonVariant::Outline)
                    .control_size(ControlSize::Regular)
                    .on_press(move |s: &mut S| cb(s))
                    .build(kit),
            ),
        );
    }

    if let Some(dismiss) = on_dismiss {
        content = content.child(
            el().key(format!("{key}-dismiss"))
                .size(26.0, 26.0)
                .center()
                .cursor(Cursor::Pointer)
                .radius(radius::SM)
                .hover_fill(p.pill_hover)
                .child(icon(&icons::CLOSE, 14.0).color(p.text_muted))
                .on_press(move |s: &mut S| dismiss(s)),
        );
    }

    el().key(key)
        .w_full()
        .px(14.0)
        .py(10.0)
        .radius(radius::MD)
        .fill(fill)
        .border(1.0, border)
        .child(content)
}

/// Full-window translucent backdrop holding a centered modal card.
pub(crate) fn modal_backdrop<S: 'static>(
    key: &'static str,
    width: f32,
    p: &Palette,
    card_content: El,
    on_close: Option<VoidCallback<S>>,
) -> El {
    let mut overlay = el()
        .key(key)
        .absolute(0.0, 0.0)
        .w_full()
        .h_full()
        .center()
        .fill(Color::BLACK.alpha(if p.is_dark { 0.68 } else { 0.44 }));

    if let Some(close) = on_close {
        overlay = overlay.on_press(move |s: &mut S| close(s));
    }

    let card = el()
        .key(format!("{key}-card"))
        .w(width)
        .padding(20.0)
        .radius(radius::MD)
        .fill(p.surface_raised)
        .border(1.0, p.border_strong)
        .on_press(|_: &mut S| {})
        .child(card_content);

    overlay.child(card)
}

/// Consistent section header strip (`title`, optional `subtitle`, right-aligned action cluster).
pub(crate) fn page_header(title: &str, subtitle: Option<&str>, p: &Palette, trailing: El) -> El {
    let mut left = col()
        .grow(1.0)
        .min_w(0.0)
        .shrink()
        .gap(4.0)
        .child(text(title.to_owned()).font(PAGE_TITLE).color(p.text));
    if let Some(sub) = subtitle {
        left = left.child(
            text(sub.to_owned())
                .font(type_::LABEL)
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
        .child(trailing)
}

/// Wraps modal footer action buttons aligned to the right.
pub(crate) fn modal_footer(actions: Vec<El>) -> El {
    let mut r = row().w_full().gap(8.0).center_y().child(spacer());
    for act in actions {
        r = r.child(act);
    }
    r
}

/// Shared vertical scroll bar style for Shiv viewports: always shown while
/// content overflows so mouse-only users without a scroll wheel can drag or
/// page every scrollable area, and hidden automatically when content fits.
pub(crate) fn scrollbar_style(p: &Palette, kit: &Kit) -> ScrollBarStyle {
    ScrollBarStyle::from_kit(kit)
        .always_visible()
        .thumb(p.border_strong)
        .thumb_hover(p.text_muted)
        .track_hover(p.sunken.alpha(0.6))
}
