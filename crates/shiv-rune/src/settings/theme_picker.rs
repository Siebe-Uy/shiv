//! Explicit state machine and anchored popover view for the Settings theme selector,
//! with live hover preview (180 ms warmup / 35 ms settle) and keyboard arrow navigation.

use rune::time::Instant;
use std::time::Duration;

use rune::{Cursor, El, ScrollSpec, TextCase, TextEdit, Tx, col, el, icon, row, text};
use rune_kit::{Kit, ScrollBar as _, TextInput};

use super::kit::{
    ChipTone, GROUP_CAPS, ROW_LABEL, ROW_LABEL_MED, anchored_popover, popover_available_height,
    search_box, selection_colors, state_chip, theme_swatch_el, tint,
};
use crate::i18n;
use crate::icons;
use crate::theme::{COMMUNITY_THEMES, ColorMode, Palette, SystemThemeCtx, ThemeId, theme_swatch};
use crate::ui_kit;

/// Delay before pointer hover begins live-previewing (avoids flicker when grazing rows).
const HOVER_WARMUP: Duration = Duration::from_millis(180);
/// Short settle delay when gliding across rows while preview is already active.
const HOVER_SETTLE: Duration = Duration::from_millis(35);

pub(crate) const TRIGGER_KEY: &str = "settings-theme-popup";
pub(crate) const INPUT_KEY: &str = "settings-theme-filter";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NavDir {
    Next,
    Prev,
    First,
    Last,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum ThemePreview {
    #[default]
    Idle,
    Warming {
        theme: ThemeId,
        due: Instant,
    },
    Active {
        theme: ThemeId,
        settling: Option<(ThemeId, Instant)>,
    },
}

impl ThemePreview {
    const fn next_due(self) -> Option<Instant> {
        match self {
            Self::Warming { due, .. }
            | Self::Active {
                settling: Some((_, due)),
                ..
            } => Some(due),
            Self::Idle | Self::Active { settling: None, .. } => None,
        }
    }
}

pub(crate) struct OpenState {
    query: TextEdit,
    active: Option<ThemeId>,
    preview: ThemePreview,
}

/// Explicit state machine for the floating theme picker (boxed open payload keeps closed size 8 B).
#[derive(Default)]
pub(crate) enum ThemePickerState {
    #[default]
    Closed,
    Open(Box<OpenState>),
}

#[derive(Clone, Copy)]
pub(crate) enum ThemePickerEvent {
    Opened { committed: ThemeId },
    Closed,
    QueryChanged,
    KeyboardNav(NavDir),
    PointerEntered { theme: ThemeId, now: Instant },
    Tick { now: Instant },
    Committed(ThemeId),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ThemePickerEffect {
    WakeAfter(Duration),
    CommitTheme(ThemeId),
    FocusInput,
    ScrollIntoView(ThemeId),
    InstantRedraw,
}

impl ThemePickerState {
    pub(crate) const fn is_open(&self) -> bool {
        matches!(self, Self::Open(_))
    }

    pub(crate) fn preview_theme(&self) -> Option<ThemeId> {
        match self {
            Self::Open(open) => match open.preview {
                ThemePreview::Active { theme, .. } => Some(theme),
                _ => None,
            },
            Self::Closed => None,
        }
    }

    pub(crate) fn active_theme(&self) -> Option<ThemeId> {
        match self {
            Self::Open(open) => open.active,
            Self::Closed => None,
        }
    }

    pub(crate) fn has_pending_timer(&self) -> bool {
        match self {
            Self::Open(open) => open.preview.next_due().is_some(),
            Self::Closed => false,
        }
    }

    pub(crate) fn query_empty(&self) -> bool {
        match self {
            Self::Open(open) => open.query.text.trim().is_empty(),
            Self::Closed => true,
        }
    }

    pub(crate) fn query_mut(&mut self) -> Option<&mut TextEdit> {
        match self {
            Self::Open(open) => Some(&mut open.query),
            Self::Closed => None,
        }
    }

    pub(crate) fn clear_query(&mut self) -> Vec<ThemePickerEffect> {
        if let Self::Open(open) = self {
            open.query = TextEdit::new("");
            open.query.focused = true;
            return self.step(ThemePickerEvent::QueryChanged);
        }
        Vec::new()
    }

    /// Pure state transition returning effects for the host event loop to execute.
    pub(crate) fn step(&mut self, event: ThemePickerEvent) -> Vec<ThemePickerEffect> {
        match event {
            ThemePickerEvent::Opened { committed } => {
                let mut query = TextEdit::new("");
                query.focused = true;
                *self = Self::Open(Box::new(OpenState {
                    query,
                    active: Some(committed),
                    preview: ThemePreview::Idle,
                }));
                vec![
                    ThemePickerEffect::FocusInput,
                    ThemePickerEffect::ScrollIntoView(committed),
                ]
            }
            ThemePickerEvent::Closed => {
                if !self.is_open() {
                    return Vec::new();
                }
                let had_preview = self.preview_theme().is_some();
                *self = Self::Closed;
                if had_preview {
                    vec![ThemePickerEffect::InstantRedraw]
                } else {
                    Vec::new()
                }
            }
            ThemePickerEvent::Committed(theme) => {
                *self = Self::Closed;
                vec![
                    ThemePickerEffect::CommitTheme(theme),
                    ThemePickerEffect::InstantRedraw,
                ]
            }
            ThemePickerEvent::QueryChanged => self.step_query_changed(),
            ThemePickerEvent::KeyboardNav(dir) => self.step_keyboard_nav(dir),
            ThemePickerEvent::PointerEntered { theme, now } => {
                self.step_pointer_entered(theme, now)
            }
            ThemePickerEvent::Tick { now } => self.step_tick(now),
        }
    }

    fn step_query_changed(&mut self) -> Vec<ThemePickerEffect> {
        let Self::Open(open) = self else {
            return Vec::new();
        };
        let filtered = filtered_themes(&open.query.text);
        if filtered.is_empty() {
            open.active = None;
            open.preview = ThemePreview::Idle;
            return Vec::new();
        }
        if open.active.is_none_or(|a| !filtered.contains(&a)) {
            open.active = Some(filtered[0]);
        }
        match open.preview {
            ThemePreview::Idle => {}
            ThemePreview::Warming { theme, .. } => {
                if !filtered.contains(&theme) {
                    open.preview = ThemePreview::Idle;
                }
            }
            ThemePreview::Active { theme, settling } => {
                if !filtered.contains(&theme) {
                    if let Some(a) = open.active {
                        open.preview = ThemePreview::Active {
                            theme: a,
                            settling: None,
                        };
                    } else {
                        open.preview = ThemePreview::Idle;
                    }
                } else if settling.is_some_and(|(s, _)| !filtered.contains(&s)) {
                    open.preview = ThemePreview::Active {
                        theme,
                        settling: None,
                    };
                }
            }
        }
        Vec::new()
    }

    fn step_keyboard_nav(&mut self, dir: NavDir) -> Vec<ThemePickerEffect> {
        let Self::Open(open) = self else {
            return Vec::new();
        };
        let filtered = filtered_themes(&open.query.text);
        let Some(next) = resolve_nav(dir, open.active, &filtered) else {
            return Vec::new();
        };
        open.active = Some(next);
        open.preview = ThemePreview::Active {
            theme: next,
            settling: None,
        };
        vec![
            ThemePickerEffect::ScrollIntoView(next),
            ThemePickerEffect::InstantRedraw,
        ]
    }

    fn step_pointer_entered(&mut self, theme: ThemeId, now: Instant) -> Vec<ThemePickerEffect> {
        let Self::Open(open) = self else {
            return Vec::new();
        };
        open.active = Some(theme);
        match open.preview {
            ThemePreview::Idle => {
                open.preview = ThemePreview::Warming {
                    theme,
                    due: now + HOVER_WARMUP,
                };
                vec![ThemePickerEffect::WakeAfter(HOVER_WARMUP)]
            }
            ThemePreview::Warming { theme: prev, .. } => {
                if prev == theme {
                    return Vec::new();
                }
                open.preview = ThemePreview::Warming {
                    theme,
                    due: now + HOVER_WARMUP,
                };
                vec![ThemePickerEffect::WakeAfter(HOVER_WARMUP)]
            }
            ThemePreview::Active {
                theme: cur,
                settling,
            } => {
                if settling.is_some_and(|(s, _)| s == theme) {
                    return Vec::new();
                }
                if cur == theme {
                    open.preview = ThemePreview::Active {
                        theme: cur,
                        settling: None,
                    };
                    return Vec::new();
                }
                open.preview = ThemePreview::Active {
                    theme: cur,
                    settling: Some((theme, now + HOVER_SETTLE)),
                };
                vec![ThemePickerEffect::WakeAfter(HOVER_SETTLE)]
            }
        }
    }

    fn step_tick(&mut self, now: Instant) -> Vec<ThemePickerEffect> {
        let Self::Open(open) = self else {
            return Vec::new();
        };
        match open.preview {
            ThemePreview::Warming { theme, due } if now >= due => {
                open.preview = ThemePreview::Active {
                    theme,
                    settling: None,
                };
                vec![ThemePickerEffect::InstantRedraw]
            }
            ThemePreview::Active {
                settling: Some((next, due)),
                ..
            } if now >= due => {
                open.preview = ThemePreview::Active {
                    theme: next,
                    settling: None,
                };
                vec![ThemePickerEffect::InstantRedraw]
            }
            ThemePreview::Warming { due, .. }
            | ThemePreview::Active {
                settling: Some((_, due)),
                ..
            } => {
                vec![ThemePickerEffect::WakeAfter(
                    due.saturating_duration_since(now),
                )]
            }
            _ => Vec::new(),
        }
    }
}

pub(crate) fn option_key(theme: ThemeId) -> String {
    format!("theme-{}", theme.id())
}

/// Zero-alloc ASCII substring match when both strings are ASCII, Unicode fallback otherwise.
fn contains_fold(hay: &str, needle_lower: &str) -> bool {
    if hay.is_ascii() && needle_lower.is_ascii() {
        let nb = needle_lower.as_bytes();
        return hay
            .as_bytes()
            .windows(nb.len())
            .any(|w| w.eq_ignore_ascii_case(nb));
    }
    hay.to_lowercase().contains(needle_lower)
}

pub(super) fn filtered_themes(query: &str) -> Vec<ThemeId> {
    let trimmed = query.trim().to_lowercase();
    if trimmed.is_empty() {
        return ThemeId::all_themes().collect();
    }
    ThemeId::all_themes()
        .filter(|&t| {
            contains_fold(i18n::theme_name(t), &trimmed) || contains_fold(t.id(), &trimmed)
        })
        .collect()
}

fn resolve_nav(dir: NavDir, active: Option<ThemeId>, list: &[ThemeId]) -> Option<ThemeId> {
    let len = list.len();
    if len == 0 {
        return None;
    }
    Some(match dir {
        NavDir::First => list[0],
        NavDir::Last => list[len - 1],
        NavDir::Next | NavDir::Prev => match active.and_then(|a| list.iter().position(|&x| x == a))
        {
            None => {
                if dir == NavDir::Next {
                    list[0]
                } else {
                    list[len - 1]
                }
            }
            Some(i) => {
                let next = if dir == NavDir::Next {
                    (i + 1) % len
                } else {
                    (i + len - 1) % len
                };
                list[next]
            }
        },
    })
}

/// Callbacks bridging the floating theme picker popover back to the app state machine.
pub(super) struct PickerCallbacks<S: 'static> {
    pub(super) edit_query: fn(&mut S) -> Option<&mut TextEdit>,
    pub(super) query_changed: fn(&mut S, &mut Tx),
    pub(super) clear_query: fn(&mut S, &mut Tx),
    pub(super) hover_theme: fn(&mut S, ThemeId, &mut Tx),
    pub(super) commit_theme: fn(&mut S, ThemeId, &mut Tx),
    pub(super) close: fn(&mut S),
}

impl<S: 'static> Clone for PickerCallbacks<S> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<S: 'static> Copy for PickerCallbacks<S> {}

/// Renders the anchored frosted theme picker popover when `state` is [`ThemePickerState::Open`].
#[allow(
    clippy::too_many_arguments,
    reason = "anchored theme picker overlay takes state, theme context, viewport size, palette, kit, and callbacks"
)]
pub(super) fn popover<S: 'static>(
    state: &ThemePickerState,
    committed: ThemeId,
    mode: ColorMode,
    sys_theme: SystemThemeCtx<'_>,
    win_size: (f32, f32),
    p: &Palette,
    kit: &Kit,
    cb: PickerCallbacks<S>,
) -> Option<El> {
    let ThemePickerState::Open(open) = state else {
        return None;
    };
    let query = &open.query;
    let active_row = open.active;
    let mut search_input = TextInput::new(query)
        .plain()
        .height(30.0)
        .width(None)
        .text_style(ROW_LABEL)
        .leading_icon(&icons::SEARCH)
        .leading_icon_size(14.0)
        .placeholder(i18n::theme_search_placeholder())
        .label(i18n::settings_label_theme())
        .on_edit_opt(cb.edit_query)
        .on_change(cb.query_changed);
    if !query.text.is_empty() {
        search_input = search_input.clear_button().on_action(cb.clear_query);
    }
    if let Some(target) = active_row {
        let commit = cb.commit_theme;
        search_input = search_input.on_submit(move |s: &mut S, tx| commit(s, target, tx));
    }

    let search = search_box(
        "settings-theme-filter-box",
        32.0,
        p,
        search_input.build(kit).key(INPUT_KEY),
    );
    let list = popover_list(&query.text, committed, active_row, mode, sys_theme, p, cb);
    let room = popover_available_height(TRIGGER_KEY, win_size.1);
    let max_list_h = (room - 56.0).clamp(120.0, 340.0);
    let scroller = col()
        .key("settings-theme-list")
        .w_full()
        .max_h(max_list_h)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .scroll_edge_fade(10.0)
        .child(list)
        .scroll_bar_styled(ui_kit::scrollbar_style(p, kit));

    let body = col().w_full().gap(4.0).child(search).child(scroller);
    Some(anchored_popover(
        "settings-theme-popover",
        TRIGGER_KEY,
        308.0,
        max_list_h + 52.0,
        win_size,
        p,
        body,
        cb.close,
    ))
}

fn popover_list<S: 'static>(
    query: &str,
    committed: ThemeId,
    active: Option<ThemeId>,
    mode: ColorMode,
    sys_theme: SystemThemeCtx<'_>,
    p: &Palette,
    cb: PickerCallbacks<S>,
) -> El {
    let mut list = col().w_full().gap(1.0).pr(8.0);
    if query.trim().is_empty() {
        list = list.child(group_heading(i18n::theme_group_curated(), true, p));
        for t in ThemeId::CURATED {
            list = list.child(option_row(t, committed, active, mode, sys_theme, p, cb));
        }
        list = list
            .child(
                el().role("separator")
                    .w_full()
                    .h(9.0)
                    .px(8.0)
                    .center_y()
                    .child(el().w_full().h(1.0).fill(tint(p, 0.08))),
            )
            .child(group_heading(i18n::theme_group_community(), false, p));
        for idx in 0..COMMUNITY_THEMES.len() {
            if let Ok(i) = u8::try_from(idx) {
                list = list.child(option_row(
                    ThemeId::Community(i),
                    committed,
                    active,
                    mode,
                    sys_theme,
                    p,
                    cb,
                ));
            }
        }
        return list;
    }

    let matches = filtered_themes(query);
    if matches.is_empty() {
        return list.child(
            row().w_full().px(10.0).py(14.0).child(
                text(i18n::theme_no_matches())
                    .font(ROW_LABEL)
                    .color(p.text_muted),
            ),
        );
    }
    for t in matches {
        list = list.child(option_row(t, committed, active, mode, sys_theme, p, cb));
    }
    list
}

fn group_heading(title: &str, first: bool, p: &Palette) -> El {
    row()
        .w_full()
        .h(if first { 22.0 } else { 26.0 })
        .pt(if first { 0.0 } else { 4.0 })
        .px(10.0)
        .center_y()
        .child(
            text(title.to_owned())
                .role("heading")
                .font(GROUP_CAPS)
                .text_case(TextCase::Uppercase)
                .color(p.text_subtle),
        )
}

fn option_row<S: 'static>(
    t: ThemeId,
    committed: ThemeId,
    active: Option<ThemeId>,
    mode: ColorMode,
    sys_theme: SystemThemeCtx<'_>,
    p: &Palette,
    cb: PickerCallbacks<S>,
) -> El {
    let is_committed = t == committed;
    let is_active = active == Some(t);
    let (sel_fill, sel_border) = selection_colors(p);
    let swatch = theme_swatch(t, mode, &sys_theme);
    let on_hover = cb.hover_theme;
    let on_commit = cb.commit_theme;
    let mut r = row()
        .key(option_key(t))
        .role("menuitem")
        .label(i18n::theme_name(t))
        .w_full()
        .h(32.0)
        .px(8.0)
        .gap(8.0)
        .center_y()
        .radius(7.0)
        .continuous_corners()
        .cursor(Cursor::Pointer)
        .on_hover_change(move |s: &mut S, entered: bool, tx: &mut Tx| {
            if entered {
                on_hover(s, t, tx);
            }
        })
        .on_press(move |s: &mut S, tx: &mut Tx| on_commit(s, t, tx));
    if is_active {
        r = r.fill(sel_fill).border(1.0, sel_border);
    } else {
        r = r.hover(tint(p, 0.06)).press(tint(p, 0.10));
    }
    r = r
        .child(el().w(14.0).center().child(if is_committed {
            icon(&icons::CHECK, 13.0).color(p.accent)
        } else {
            el()
        }))
        .child(theme_swatch_el(p, swatch))
        .child(
            text(i18n::theme_name(t))
                .font(if is_active || is_committed {
                    ROW_LABEL_MED
                } else {
                    ROW_LABEL
                })
                .color(p.text)
                .grow(1.0)
                .min_w(0.0)
                .truncate(),
        );
    if t == ThemeId::System
        && let Some(name) = sys_theme
            .omarchy
            .and_then(|o| o.name.as_deref())
            .filter(|n| !n.is_empty())
    {
        r = r.child(state_chip("theme-omarchy-chip", name, ChipTone::Good, p));
    }
    r
}
