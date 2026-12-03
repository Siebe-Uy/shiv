//! UI views for the `Gameinfo.gi` presets/ConVar inspector screen and shared CompLock pack actions/footer.

use std::collections::BTreeSet;
use std::sync::Arc;

use rune::tok::{radius, type_};
use rune::{Cursor, El, ScrollSpec, col, el, icon, row, spacer, text};
use rune_kit::{Button, ButtonVariant, ControlSize, Kit, ScrollBar, Slider, Switch};
use shiv_app::format::fmt_size;
use shiv_core::complock::{PackLoad, Pak, revision};
use shiv_core::perf::{self, ConfigEntry, ConvarKind, ConvarMeta, Tier};

use super::worker::{PackInstallRequest, apply_pending, install_pack, refresh_disk_state};
use super::{Hooks, PerfState};
use crate::i18n;
use crate::icons;
use crate::theme::Palette;
use crate::ui_kit::{self, CARD_TITLE, KICKER, MICRO_MONO, Tone};

/// Renders the pack install/update/installed status control for `CompLock` cards.
#[allow(clippy::too_many_arguments)]
pub(crate) fn pack_action_button<S: 'static>(
    perf: &PerfState,
    mod_id: &str,
    title: &str,
    pak_def: &Pak,
    fov: &str,
    pack: Arc<PackLoad>,
    game_running: bool,
    p: &Palette,
    kit: &Kit,
    hooks: Hooks<S>,
) -> El {
    let write = hooks.write;
    if let Some(tr) = perf.pack_transfers.get(mod_id) {
        let cancel_id = mod_id.to_owned();
        return row()
            .gap(6.0)
            .center_y()
            .child(
                text(format!("{}%", tr.pct))
                    .font(MICRO_MONO)
                    .color(p.accent),
            )
            .child(
                el().key(format!("pk-cancel-{mod_id}")).child(
                    Button::new("Cancel")
                        .variant(ButtonVariant::Outline)
                        .control_size(ControlSize::Regular)
                        .on_press(move |s: &mut S| write(s).cancel_pack(&cancel_id))
                        .build(kit),
                ),
            );
    }

    let wanted_rev = revision(pak_def);
    let existing = perf.installed_packs.get(mod_id);
    let needs_update =
        existing.is_some_and(|info| info.version.as_deref() != Some(wanted_rev.as_str()));
    let installed_match = existing.is_some() && !needs_update;

    let size_bytes: u64 = pak_def.parts.iter().map(|pt| pt.csize).sum();
    let size_str = fmt_size(Some(size_bytes));
    let mid = mod_id.to_owned();
    let ttl = title.to_owned();
    let pak_cl = pak_def.clone();
    let fov_str = fov.to_owned();

    if installed_match {
        let mut reinstall = Button::new("Reinstall")
            .variant(ButtonVariant::Ghost)
            .control_size(ControlSize::Regular)
            .on_press(move |s: &mut S| {
                install_pack(
                    s,
                    PackInstallRequest {
                        mod_id: mid.clone(),
                        title: ttl.clone(),
                        pak: pak_cl.clone(),
                        auto_stage_fov: fov_str.clone(),
                        is_update: false,
                    },
                    Arc::clone(&pack),
                    hooks,
                );
            });
        if game_running {
            reinstall = reinstall.state(rune_kit::State::Disabled);
        }
        return row()
            .gap(6.0)
            .center_y()
            .child(ui_kit::pill("Installed", p.ok_soft, p.ok.alpha(0.45), p.ok))
            .child(
                el().key(format!("pk-reinst-{mod_id}"))
                    .child(reinstall.build(kit)),
            );
    }

    let label = if needs_update {
        "Update".to_owned()
    } else {
        format!("Install \u{b7} {size_str}")
    };
    let mut btn = Button::new(label)
        .variant(ButtonVariant::Submit)
        .control_size(ControlSize::Regular)
        .on_press(move |s: &mut S| {
            install_pack(
                s,
                PackInstallRequest {
                    mod_id: mid.clone(),
                    title: ttl.clone(),
                    pak: pak_cl.clone(),
                    auto_stage_fov: fov_str.clone(),
                    is_update: needs_update,
                },
                Arc::clone(&pack),
                hooks,
            );
        });
    if game_running {
        btn = btn.state(rune_kit::State::Disabled);
    }
    el().key(format!("pk-install-{mod_id}"))
        .child(btn.build(kit))
}

fn pending_review_list<S: 'static>(
    state: &PerfState,
    p: &Palette,
    kit: &Kit,
    write: fn(&mut S) -> &mut PerfState,
) -> El {
    let mut list = col().w_full().gap(6.0).pr(6.0);
    for entry in &state.pending {
        let name = entry.path.last().cloned().unwrap_or_default();
        let path_undo = entry.path.clone();
        let val_text = entry
            .value
            .clone()
            .unwrap_or_else(|| "(comment out)".to_owned());
        list = list.child(
            row()
                .w_full()
                .padding(8.0)
                .gap(10.0)
                .center_y()
                .radius(radius::SM)
                .fill(p.sunken)
                .border(1.0, p.border)
                .child(
                    text(name)
                        .font(MICRO_MONO)
                        .color(p.text)
                        .w(240.0)
                        .truncate(),
                )
                .child(
                    text(val_text)
                        .font(MICRO_MONO)
                        .color(p.accent)
                        .grow(1.0)
                        .shrink()
                        .truncate(),
                )
                .child(
                    Button::new("Undo")
                        .variant(ButtonVariant::Ghost)
                        .control_size(ControlSize::Regular)
                        .on_press(move |s: &mut S| write(s).revert_path(&path_undo))
                        .build(kit),
                ),
        );
    }
    el().w_full()
        .max_h(190.0)
        .scroll(ScrollSpec::default())
        .child(list.pr(12.0))
        .scroll_bar_styled(ui_kit::scrollbar_style(p, kit))
}

/// Renders the sticky bottom Pending Changes bar and optional Review drawer shared by `CompLock` & `Gameinfo.gi`.
pub(crate) fn pending_footer<S: 'static>(
    state: &PerfState,
    game_running: bool,
    p: &Palette,
    kit: &Kit,
    hooks: Hooks<S>,
) -> Option<El> {
    if state.pending.is_empty() && state.apply_banner.is_none() && state.switch_notice.is_none() {
        return None;
    }
    let write = hooks.write;
    let mut box_el = col()
        .key("perf-pending-footer")
        .w_full()
        .gap(10.0)
        .px(20.0)
        .py(12.0)
        .fill(p.surface_raised)
        .border_sides([1.0, 0.0, 0.0, 0.0], p.border_strong);

    if let Some(notice) = state.switch_notice.as_deref() {
        box_el = box_el.child(ui_kit::banner(
            "perf-switch-notice",
            Tone::Info,
            notice,
            None,
            None,
            Some(Box::new(move |s: &mut S| write(s).switch_notice = None)),
            p,
            kit,
        ));
    }
    if let Some((tone, title, sub)) = &state.apply_banner {
        box_el = box_el.child(ui_kit::banner(
            "perf-apply-banner",
            *tone,
            title.clone(),
            sub.clone(),
            None,
            Some(Box::new(move |s: &mut S| write(s).apply_banner = None)),
            p,
            kit,
        ));
    }

    if state.pending.is_empty() {
        return Some(box_el);
    }

    if state.review_open {
        box_el = box_el.child(pending_review_list(state, p, kit, write));
    }

    let count = state.pending.len();
    let mut apply_btn = Button::new(if state.applying {
        "Applying...".to_owned()
    } else {
        format!("Apply {count} change(s)")
    })
    .variant(ButtonVariant::Submit)
    .control_size(ControlSize::Regular)
    .on_press(move |s: &mut S| apply_pending(s, hooks));
    if game_running || state.applying {
        apply_btn = apply_btn.state(rune_kit::State::Disabled);
    }

    box_el = box_el.child(
        row()
            .w_full()
            .gap(10.0)
            .center_y()
            .child(
                text(format!("{count} pending gameinfo.gi change(s)"))
                    .font(type_::LABEL)
                    .color(p.text),
            )
            .child(if game_running {
                ui_kit::pill("Game running", p.warn_soft, p.warn.alpha(0.45), p.warn)
            } else {
                el()
            })
            .child(spacer())
            .child(
                el().key("perf-review-toggle").child(
                    Button::new(if state.review_open {
                        "Hide review"
                    } else {
                        "Review"
                    })
                    .variant(ButtonVariant::Outline)
                    .control_size(ControlSize::Regular)
                    .on_press(move |s: &mut S| {
                        let p = write(s);
                        p.review_open = !p.review_open;
                    })
                    .build(kit),
                ),
            )
            .child(
                el().key("perf-discard").child(
                    Button::new("Discard all")
                        .variant(ButtonVariant::Ghost)
                        .control_size(ControlSize::Regular)
                        .on_press(move |s: &mut S| write(s).discard_all())
                        .build(kit),
                ),
            )
            .child(el().key("perf-apply-btn").child(apply_btn.build(kit))),
    );

    Some(box_el)
}

/// Renders the `Gameinfo.gi` (`Screen::Performance`) screen: tier presets, ranked `ConVar` search, and inspector editor.
pub(crate) fn view<S: 'static>(
    state: &PerfState,
    game_running: bool,
    p: &Palette,
    kit: &Kit,
    hooks: Hooks<S>,
) -> El {
    let write = hooks.write;
    let locked = state.presets_locked();

    let mut presets = row().gap(8.0).center_y();
    for tier in Tier::ALL {
        let mut btn = Button::new(tier.label())
            .variant(ButtonVariant::Outline)
            .control_size(ControlSize::Regular)
            .on_press(move |s: &mut S| write(s).apply_tier_preset(tier));
        if locked || state.catalog.is_none() {
            btn = btn.state(rune_kit::State::Disabled);
        }
        presets = presets.child(
            el().key(format!("preset-{}", tier.label()))
                .child(btn.build(kit)),
        );
    }

    let search_bar = ui_kit::InputSpec::new(
        "perf-search",
        &state.search,
        "Search gameinfo.gi ConVars (e.g. shadows, ragdolls, r_aspectratio)...",
        move |s: &mut S| &mut write(s).search,
    )
    .clear_button(true)
    .on_clear(move |s: &mut S, _| write(s).search.text.clear())
    .build(p, kit);

    let mut page = col().key("gameinfo-root").w_full().h_full().child(
        col()
            .w_full()
            .grow(1.0)
            .shrink()
            .min_h(0.0)
            .padding(22.0)
            .gap(14.0)
            .child(ui_kit::page_header(
                i18n::performance_title(),
                Some("Direct Deadlock gameinfo.gi ConVar presets and advanced inspector."),
                p,
                presets,
            ))
            .child_if(locked, || {
                ui_kit::banner::<S>(
                    "perf-presets-locked",
                    Tone::Info,
                    "CompLock recommends using its own engine settings.",
                    Some("Preset chips stay disabled while a CompLock pack is enabled.".into()),
                    None,
                    None,
                    p,
                    kit,
                )
            })
            .child_opt(state.catalog_error.as_deref().map(|err| {
                ui_kit::banner(
                    "perf-cat-err",
                    Tone::Warn,
                    "Performance catalog offline",
                    Some(err.to_owned()),
                    Some((
                        i18n::retry(),
                        Box::new(move |s: &mut S| refresh_disk_state(s, true, hooks)),
                    )),
                    None,
                    p,
                    kit,
                )
            }))
            .child(search_bar)
            .child(
                row()
                    .w_full()
                    .grow(1.0)
                    .shrink()
                    .min_h(0.0)
                    .gap(16.0)
                    .child(convar_list(state, p, kit, write))
                    .child(editor_panel(state, p, kit, write)),
            ),
    );

    if let Some(footer) = pending_footer(state, game_running, p, kit, hooks) {
        page = page.child(footer);
    }
    page
}

trait ColExt {
    fn child_if(self, cond: bool, f: impl FnOnce() -> El) -> Self;
    fn child_opt(self, opt: Option<El>) -> Self;
}

impl ColExt for El {
    fn child_if(self, cond: bool, f: impl FnOnce() -> El) -> Self {
        if cond { self.child(f()) } else { self }
    }

    fn child_opt(self, opt: Option<El>) -> Self {
        if let Some(c) = opt {
            self.child(c)
        } else {
            self
        }
    }
}

#[derive(Clone, Copy)]
enum PendingConvar<'a> {
    Unchanged,
    Commented,
    Value(&'a str),
}

impl<'a> PendingConvar<'a> {
    fn from_entry(entry: Option<&'a ConfigEntry>) -> Self {
        match entry {
            None => Self::Unchanged,
            Some(e) => match e.value.as_deref() {
                Some(v) => Self::Value(v),
                None => Self::Commented,
            },
        }
    }

    const fn is_pending(self) -> bool {
        !matches!(self, Self::Unchanged)
    }
}

#[derive(Clone)]
struct ConvarRowItem<'a> {
    name: &'a str,
    meta: Option<&'a ConvarMeta>,
    current: Option<&'a str>,
    pending: PendingConvar<'a>,
    score: u8,
}

fn collect_convar_rows<'a>(state: &'a PerfState, q: &str) -> Vec<ConvarRowItem<'a>> {
    let mut rows: Vec<ConvarRowItem<'_>> = Vec::new();
    let mut known_names = BTreeSet::new();
    if let Some(cat) = &state.catalog {
        for meta in cat.convars() {
            known_names.insert(meta.name.as_str());
            if let Some(score) = match_score(q, &meta.name, meta.help_text()) {
                let path = ["ConVars".to_owned(), meta.name.clone()];
                let current = state
                    .current_entries
                    .iter()
                    .find(|e| e.path == path)
                    .and_then(|e| e.value.as_deref());
                let pending =
                    PendingConvar::from_entry(state.pending.iter().find(|e| e.path == path));
                rows.push(ConvarRowItem {
                    name: &meta.name,
                    meta: Some(meta),
                    current,
                    pending,
                    score,
                });
            }
        }
    }
    for cur in &state.current_entries {
        if cur.path.len() == 2
            && cur.path[0].eq_ignore_ascii_case("ConVars")
            && !known_names.contains(cur.path[1].as_str())
            && let Some(score) = match_score(q, &cur.path[1], None)
        {
            let name = &cur.path[1];
            let pending =
                PendingConvar::from_entry(state.pending.iter().find(|e| e.path == cur.path));
            rows.push(ConvarRowItem {
                name,
                meta: None,
                current: cur.value.as_deref(),
                pending,
                score,
            });
        }
    }
    rows.sort_by(|a, b| {
        if q.is_empty() {
            let a_active = a.pending.is_pending() || a.current.is_some();
            let b_active = b.pending.is_pending() || b.current.is_some();
            b_active.cmp(&a_active).then_with(|| a.name.cmp(b.name))
        } else {
            b.score.cmp(&a.score).then_with(|| a.name.cmp(b.name))
        }
    });
    rows
}

fn convar_list<S: 'static>(
    state: &PerfState,
    p: &Palette,
    kit: &Kit,
    write: fn(&mut S) -> &mut PerfState,
) -> El {
    let q = state.search.text.trim().to_ascii_lowercase();
    let rows = collect_convar_rows(state, &q);

    let mut list = col().w_full().gap(6.0).pr(14.0);
    for item in rows.into_iter().take(250) {
        let selected = state.selected_convar.as_deref() == Some(item.name);
        let name_owned = item.name.to_owned();
        let val_display = match item.pending {
            PendingConvar::Value(v) => Some((v.to_owned(), p.accent)),
            PendingConvar::Commented => Some(("(commented)".to_owned(), p.warn)),
            PendingConvar::Unchanged => item.current.map(|v| (v.to_owned(), p.text_muted)),
        };

        let mut r = row()
            .key(format!("cv-{}", item.name))
            .w_full()
            .padding(10.0)
            .gap(10.0)
            .center_y()
            .cursor(Cursor::Pointer)
            .radius(radius::SM)
            .fill(if selected {
                p.surface_raised
            } else {
                p.surface
            })
            .border(1.0, if selected { p.accent } else { p.border })
            .hover_fill(p.surface_raised)
            .child(
                col()
                    .grow(1.0)
                    .min_w(0.0)
                    .gap(2.0)
                    .child(text(item.name.to_owned()).font(MICRO_MONO).color(p.text))
                    .child_opt(item.meta.and_then(|m| m.help_text()).map(|h| {
                        text(h.to_owned())
                            .font(type_::LABEL)
                            .color(p.text_subtle)
                            .w_full()
                            .truncate()
                    })),
            );
        if item.pending.is_pending() {
            r = r.child(ui_kit::pill(
                "Pending",
                p.accent_soft,
                p.accent.alpha(0.4),
                p.accent,
            ));
        }
        if let Some((v, colr)) = val_display {
            r = r.child(text(v).font(MICRO_MONO).color(colr));
        }
        list = list.child(r.on_press(move |s: &mut S| write(s).select_convar(name_owned.clone())));
    }

    col()
        .key("perf-convar-scroll")
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .h_full()
        .min_h(0.0)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .child(list)
        .scroll_bar_styled(ui_kit::scrollbar_style(p, kit))
}

fn match_score(query: &str, name: &str, help: Option<&str>) -> Option<u8> {
    if query.is_empty() {
        return Some(1);
    }
    let lower = name.to_ascii_lowercase();
    if lower == query {
        Some(5)
    } else if lower.starts_with(query) {
        Some(4)
    } else if lower.contains(query) {
        Some(3)
    } else if help.is_some_and(|h| h.to_ascii_lowercase().contains(query)) {
        Some(2)
    } else {
        None
    }
}

fn editor_header(name: &str, meta: Option<&ConvarMeta>, current: Option<&str>, p: &Palette) -> El {
    let mut card = col()
        .key("perf-editor")
        .w(350.0)
        .h_full()
        .padding(18.0)
        .gap(12.0)
        .radius(radius::MD)
        .fill(p.surface)
        .border(1.0, p.border)
        .child(text("CONVAR INSPECTOR").font(KICKER).color(p.text_subtle))
        .child(text(name.to_owned()).font(CARD_TITLE).color(p.text));

    if let Some(m) = meta {
        if let Some(help) = m.help_text() {
            card = card.child(
                text(help.to_owned())
                    .font(type_::LABEL)
                    .color(p.text_muted)
                    .w_full()
                    .wrap(),
            );
        }
        if let Some(def) = m.default.as_deref() {
            card = card.child(
                text(format!("Default: {def}"))
                    .font(MICRO_MONO)
                    .color(p.text_subtle),
            );
        }
    }
    card.child(
        text(format!("Current on disk: {}", current.unwrap_or("(unset)")))
            .font(MICRO_MONO)
            .color(p.text_muted),
    )
}

fn editor_panel<S: 'static>(
    state: &PerfState,
    p: &Palette,
    kit: &Kit,
    write: fn(&mut S) -> &mut PerfState,
) -> El {
    let Some(name) = state.selected_convar.as_deref() else {
        return col()
            .w(350.0)
            .h_full()
            .padding(18.0)
            .center()
            .radius(radius::MD)
            .fill(p.surface)
            .border(1.0, p.border)
            .child(
                text("Select a ConVar to inspect and stage edits.")
                    .font(type_::LABEL)
                    .color(p.text_muted),
            );
    };

    let path = vec!["ConVars".to_owned(), name.to_owned()];
    let meta = state.catalog.as_ref().and_then(|c| c.convar(name));
    let denied = state.catalog.as_ref().and_then(|c| c.denied_reason(&path));
    let current = state
        .current_entries
        .iter()
        .find(|e| e.path == path)
        .and_then(|e| e.value.as_deref());
    let pending = state
        .pending
        .iter()
        .find(|e| e.path == path)
        .map(|e| e.value.as_deref());
    let eff = pending.flatten().or(current);

    let mut card = editor_header(name, meta, current, p);

    if let Some(reason) = denied {
        card = card.child(ui_kit::banner::<S>(
            "perf-cv-denied",
            Tone::Danger,
            "Locked by safety rules",
            Some(reason.to_owned()),
            None,
            None,
            p,
            kit,
        ));
    } else {
        card = card.child(editor_controls(name, meta, eff, state, p, kit, write));
    }

    let path_rev = path.clone();
    let path_comment = path;
    card = card.child(spacer()).child(
        row()
            .w_full()
            .gap(8.0)
            .child(
                el().key("perf-cv-comment").child(
                    Button::new("Comment out")
                        .variant(ButtonVariant::Outline)
                        .control_size(ControlSize::Regular)
                        .on_press(move |s: &mut S| {
                            write(s).stage_entry(path_comment.clone(), None);
                        })
                        .build(kit),
                ),
            )
            .child(spacer())
            .child({
                let mut rev = Button::new("Revert")
                    .variant(ButtonVariant::Ghost)
                    .control_size(ControlSize::Regular)
                    .on_press(move |s: &mut S| write(s).revert_path(&path_rev));
                if pending.is_none() {
                    rev = rev.state(rune_kit::State::Disabled);
                }
                el().key("perf-cv-revert").child(rev.build(kit))
            }),
    );

    let _ = icon(&icons::GAMEINFO, 14.0);
    card
}

fn editor_numeric_controls<S: 'static>(
    name: &str,
    meta: Option<&ConvarMeta>,
    eff: Option<&str>,
    state: &PerfState,
    p: &Palette,
    kit: &Kit,
    write: fn(&mut S) -> &mut PerfState,
) -> El {
    let path = vec!["ConVars".to_owned(), name.to_owned()];
    let mut box_el = col().w_full().gap(8.0);
    if let Some(m) = meta
        && let (Some(min), Some(max)) = (m.min, m.max)
        && min.is_finite()
        && max.is_finite()
        && max > min
    {
        let cur_f = eff.and_then(|v| v.parse::<f64>().ok()).unwrap_or(min);
        let step = m
            .step
            .unwrap_or(if m.kind == ConvarKind::Int { 1.0 } else { 0.05 });
        let is_int = m.kind == ConvarKind::Int;
        let path_s = path.clone();
        #[allow(clippy::cast_possible_truncation)]
        let slider = Slider::new(format!("perf-sl-{name}"), cur_f as f32)
            .range((min as f32)..=(max as f32))
            .step(step as f32)
            .width(300.0)
            .hide_label()
            .label(name)
            .on_change(move |s: &mut S, v, _| {
                let s_val = if is_int {
                    format!("{:.0}", v.round())
                } else {
                    format!("{v:.2}")
                };
                let st = write(s);
                s_val.clone_into(&mut st.editor_value_input.text);
                st.stage_entry(path_s.clone(), Some(s_val));
            })
            .build(kit);
        box_el = box_el.child(slider);
    }

    let path_in = path.clone();
    let path_btn = path;
    box_el.child(
        row()
            .w_full()
            .gap(8.0)
            .center_y()
            .child(
                el().grow(1.0).min_w(0.0).child(
                    ui_kit::InputSpec::new(
                        "perf-val-input",
                        &state.editor_value_input,
                        "ConVar value...",
                        move |s: &mut S| &mut write(s).editor_value_input,
                    )
                    .on_submit(move |s: &mut S, _| {
                        let st = write(s);
                        let v = st.editor_value_input.text.trim().to_owned();
                        if perf::is_writable_value(&v) {
                            st.stage_entry(path_in.clone(), Some(v));
                        }
                    })
                    .build(p, kit),
                ),
            )
            .child(
                el().key("perf-val-stage").child(
                    Button::new("Stage")
                        .variant(ButtonVariant::Outline)
                        .control_size(ControlSize::Regular)
                        .on_press(move |s: &mut S| {
                            let st = write(s);
                            let v = st.editor_value_input.text.trim().to_owned();
                            if perf::is_writable_value(&v) {
                                st.stage_entry(path_btn.clone(), Some(v));
                            }
                        })
                        .build(kit),
                ),
            ),
    )
}

fn editor_controls<S: 'static>(
    name: &str,
    meta: Option<&ConvarMeta>,
    eff: Option<&str>,
    state: &PerfState,
    p: &Palette,
    kit: &Kit,
    write: fn(&mut S) -> &mut PerfState,
) -> El {
    let path = vec!["ConVars".to_owned(), name.to_owned()];
    match meta.map(|m| m.kind) {
        Some(ConvarKind::Bool) => {
            let on = eff.is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("true"));
            let uses_bool = eff
                .is_some_and(|v| v.eq_ignore_ascii_case("true") || v.eq_ignore_ascii_case("false"));
            el().key("perf-ctrl-bool").child(
                Switch::new(on)
                    .label(if on { "Enabled" } else { "Disabled" })
                    .on_toggle(move |s: &mut S| {
                        let next = match (!on, uses_bool) {
                            (true, true) => "true",
                            (false, true) => "false",
                            (true, false) => "1",
                            (false, false) => "0",
                        };
                        let st = write(s);
                        next.clone_into(&mut st.editor_value_input.text);
                        st.stage_entry(path.clone(), Some(next.to_owned()));
                    })
                    .build(kit),
            )
        }
        Some(ConvarKind::Enum) if meta.is_some_and(|m| !m.enum_values.is_empty()) => {
            let mut choices = col().w_full().gap(6.0);
            if let Some(m) = meta {
                for ev in &m.enum_values {
                    let active = eff.is_some_and(|v| v == ev.value);
                    let path_c = path.clone();
                    let val = ev.value.clone();
                    choices = choices.child(
                        row()
                            .w_full()
                            .padding(8.0)
                            .gap(8.0)
                            .center_y()
                            .cursor(Cursor::Pointer)
                            .radius(radius::SM)
                            .fill(if active { p.accent_soft } else { p.sunken })
                            .border(1.0, if active { p.accent } else { p.border })
                            .child(
                                text(format!("{} ({})", ev.label, ev.value))
                                    .font(type_::LABEL)
                                    .color(if active { p.accent } else { p.text }),
                            )
                            .on_press(move |s: &mut S| {
                                let st = write(s);
                                val.clone_into(&mut st.editor_value_input.text);
                                st.stage_entry(path_c.clone(), Some(val.clone()));
                            }),
                    );
                }
            }
            choices
        }
        _ => editor_numeric_controls(name, meta, eff, state, p, kit, write),
    }
}
