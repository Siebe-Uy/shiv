//! Drag-and-drop Load Order dialog with position locking and live pak file rename preview.

use std::collections::BTreeMap;
use std::path::Path;

use rune::tok::{radius, type_};
use rune::{Cursor, El, ScrollSpec, col, el, icon, row, spacer, text};
use rune_kit::{
    Button, ButtonVariant, ControlSize, IconButton, IconButtonVariant, Kit, ScrollBar,
    SortableDragPresentation, SortableHandle, SortableItem, SortableList, SortableMove,
    State as KitState,
};
use shiv_core::sidecar::{self, InstalledMod, PakRenamePreview};

use super::worker::apply_reorder_modal;
use super::{Hooks, InstalledState, RowItem, SourceKind};
use crate::i18n;
use crate::icons;
use crate::theme::Palette;
use crate::ui_kit::{self, KICKER, MICRO_MONO};

#[derive(Clone, Debug)]
pub(crate) struct ReorderEntry {
    pub(crate) raw_index: usize,
    pub(crate) mod_id: String,
    pub(crate) name: String,
    pub(crate) source_kind: SourceKind,
    pub(crate) enabled: bool,
    pub(crate) managed: bool,
    pub(crate) current_paks: Vec<u32>,
    pub(crate) preview_paks: Vec<u32>,
    pub(crate) locked_paks: Option<Vec<u32>>,
}

impl ReorderEntry {
    pub(crate) fn is_locked(&self) -> bool {
        self.locked_paks.is_some()
    }

    pub(crate) fn default_locked(&self) -> bool {
        self.source_kind == SourceKind::CompLock
    }

    pub(crate) fn desired_lock_pref(&self) -> Option<bool> {
        let locked = self.is_locked();
        if locked == self.default_locked() {
            None
        } else {
            Some(locked)
        }
    }
}

#[derive(Clone)]
pub(crate) struct ReorderModal {
    pub(crate) entries: Vec<ReorderEntry>,
    pub(crate) initial_entries: Vec<ReorderEntry>,
    pub(crate) previews: Vec<PakRenamePreview>,
    pub(crate) busy: bool,
    pub(crate) error: Option<String>,
}

impl ReorderModal {
    pub(crate) fn from_installed(
        addons_dir: &Path,
        rows: &[RowItem],
        raw_mods: &[InstalledMod],
    ) -> Self {
        let mut entries = Vec::new();
        for (raw_index, (row, raw)) in rows.iter().zip(raw_mods.iter()).enumerate() {
            if raw.load_position() == u32::MAX {
                continue;
            }
            let mut current_paks: Vec<u32> = raw.vpks.iter().filter_map(|v| v.pak).collect();
            current_paks.sort_unstable();
            let locked_paks = row.position_locked.then(|| current_paks.clone());
            entries.push(ReorderEntry {
                raw_index,
                mod_id: row.id.clone(),
                name: row.name.clone(),
                source_kind: row.source_kind,
                enabled: row.enabled,
                managed: row.managed,
                preview_paks: current_paks.clone(),
                current_paks,
                locked_paks,
            });
        }
        let initial_entries = entries.clone();
        let mut modal = Self {
            entries,
            initial_entries,
            previews: Vec::new(),
            busy: false,
            error: None,
        };
        modal.recompute_preview(addons_dir, raw_mods);
        modal
    }

    pub(crate) fn desired_indices(&self) -> Vec<usize> {
        self.entries.iter().map(|e| e.raw_index).collect()
    }

    pub(crate) fn pinned_paks(&self) -> BTreeMap<usize, Vec<u32>> {
        self.entries
            .iter()
            .filter_map(|e| {
                e.locked_paks
                    .as_ref()
                    .map(|paks| (e.raw_index, paks.clone()))
            })
            .collect()
    }

    pub(crate) fn lock_changes(&self) -> Vec<(String, Option<bool>)> {
        let initial_by_id: BTreeMap<&str, bool> = self
            .initial_entries
            .iter()
            .map(|e| (e.mod_id.as_str(), e.is_locked()))
            .collect();
        self.entries
            .iter()
            .filter(|e| {
                e.managed && initial_by_id.get(e.mod_id.as_str()).copied() != Some(e.is_locked())
            })
            .map(|e| (e.mod_id.clone(), e.desired_lock_pref()))
            .collect()
    }

    pub(crate) fn has_changes(&self) -> bool {
        !self.previews.is_empty() || !self.lock_changes().is_empty()
    }

    pub(crate) fn reset(&mut self, addons_dir: &Path, raw_mods: &[InstalledMod]) {
        self.entries.clone_from(&self.initial_entries);
        self.error = None;
        self.recompute_preview(addons_dir, raw_mods);
    }

    pub(crate) fn toggle_lock(
        &mut self,
        mod_id: &str,
        addons_dir: &Path,
        raw_mods: &[InstalledMod],
    ) {
        let Some(entry) = self.entries.iter_mut().find(|e| e.mod_id == mod_id) else {
            return;
        };
        if entry.locked_paks.is_some() {
            entry.locked_paks = None;
        } else {
            entry.locked_paks = Some(entry.preview_paks.clone());
        }
        self.error = None;
        self.recompute_preview(addons_dir, raw_mods);
    }

    pub(crate) fn apply_drag_move(
        &mut self,
        mv: &SortableMove,
        addons_dir: &Path,
        raw_mods: &[InstalledMod],
    ) {
        if mv.is_noop()
            || mv.from_index >= self.entries.len()
            || mv.to_index >= self.entries.len()
            || self.entries[mv.from_index].is_locked()
        {
            return;
        }
        let pinned_slots: Vec<bool> = self.entries.iter().map(ReorderEntry::is_locked).collect();
        let mut tmp = self.entries.clone();
        let moved = tmp.remove(mv.from_index);
        tmp.insert(mv.to_index, moved);
        let mut unlocked_iter = tmp.into_iter().filter(|e| !e.is_locked());
        for (slot, is_pinned) in pinned_slots.into_iter().enumerate() {
            if !is_pinned && let Some(next) = unlocked_iter.next() {
                self.entries[slot] = next;
            }
        }
        self.error = None;
        self.recompute_preview(addons_dir, raw_mods);
    }

    pub(crate) fn recompute_preview(&mut self, addons_dir: &Path, raw_mods: &[InstalledMod]) {
        if self.entries.is_empty() {
            self.previews.clear();
            return;
        }
        let desired = self.desired_indices();
        let pinned = self.pinned_paks();
        match sidecar::plan_reorder_mods(addons_dir, raw_mods, &desired, &pinned) {
            Ok(previews) => {
                let mut renamed_by_mod: BTreeMap<usize, BTreeMap<u32, u32>> = BTreeMap::new();
                for p in &previews {
                    renamed_by_mod
                        .entry(p.mod_index)
                        .or_default()
                        .insert(p.from_pak, p.to_pak);
                }
                for entry in &mut self.entries {
                    let map = renamed_by_mod.get(&entry.raw_index);
                    let mut next_paks: Vec<u32> = entry
                        .current_paks
                        .iter()
                        .map(|&old| map.and_then(|m| m.get(&old).copied()).unwrap_or(old))
                        .collect();
                    next_paks.sort_unstable();
                    entry.preview_paks = next_paks;
                }
                self.previews = previews;
                self.error = None;
            }
            Err(err) => {
                self.previews.clear();
                self.error = Some(err.to_string());
            }
        }
    }
}

fn format_pak_range(paks: &[u32]) -> String {
    let Some(&first) = paks.first() else {
        return "--".to_owned();
    };
    if paks.len() == 1 {
        format!("pak{first:02}")
    } else {
        format!("pak{first:02}+{}", paks.len() - 1)
    }
}

fn reorder_row_badge(entry: &ReorderEntry, changed: bool, p: &Palette) -> El {
    let cur_lbl = format_pak_range(&entry.current_paks);
    let next_lbl = format_pak_range(&entry.preview_paks);
    if changed {
        ui_kit::pill(
            &format!("{cur_lbl} -> {next_lbl}"),
            p.accent_soft,
            p.accent.alpha(0.5),
            p.accent,
        )
    } else if entry.is_locked() {
        ui_kit::pill(&cur_lbl, p.warn_soft, p.warn.alpha(0.45), p.warn)
    } else {
        ui_kit::pill(&cur_lbl, p.pill, p.border, p.text_muted)
    }
}

fn reorder_lock_button<S: 'static>(
    entry: &ReorderEntry,
    busy: bool,
    kit: &Kit,
    write: fn(&mut S) -> &mut InstalledState,
) -> El {
    let lock_id = entry.mod_id.clone();
    let locked = entry.is_locked();
    let lock_label = if locked {
        i18n::installed_reorder_unlock_position()
    } else {
        i18n::installed_reorder_lock_position()
    };
    let mut lock_btn = IconButton::new(if locked { &icons::LOCK } else { &icons::UNLOCK })
        .variant(if locked {
            IconButtonVariant::Neutral
        } else {
            IconButtonVariant::GhostMuted
        })
        .control_size(ControlSize::Small)
        .label(lock_label)
        .help(lock_label)
        .on_press(move |s: &mut S| {
            let st = write(s);
            let addons = st.addons_dir.clone();
            let raw_mods = st.raw_mods.clone();
            if let Some(m) = st.reorder_modal_mut() {
                m.toggle_lock(&lock_id, &addons, &raw_mods);
            }
        });
    if busy {
        lock_btn = lock_btn.state(KitState::Disabled);
    }
    el().key(format!("reorder-lock-{}", entry.mod_id))
        .child(lock_btn.build(kit))
}

fn reorder_row<S: 'static>(
    entry: &ReorderEntry,
    busy: bool,
    p: &Palette,
    kit: &Kit,
    hooks: Hooks<S>,
) -> SortableItem {
    let changed = entry.preview_paks != entry.current_paks;
    let locked = entry.is_locked();
    let pak_badge = reorder_row_badge(entry, changed, p);
    let grip_or_lock = if locked {
        el().size(20.0, 20.0)
            .center()
            .child(icon(&icons::LOCK, 13.0).color(p.warn))
    } else {
        el().size(20.0, 20.0)
            .center()
            .cursor(Cursor::Grab)
            .child(icon(&icons::GRIP, 13.0).color(p.text_subtle))
    };

    let mut meta_row = row().gap(6.0).center_y().child(
        text(entry.name.clone())
            .font(type_::LABEL)
            .color(if entry.enabled { p.text } else { p.text_muted })
            .shrink()
            .truncate(),
    );
    if entry.source_kind == SourceKind::CompLock {
        meta_row = meta_row.child(ui_kit::pill(
            "CompLock",
            p.accent_soft,
            p.accent.alpha(0.4),
            p.accent,
        ));
    }
    if !entry.enabled {
        meta_row = meta_row.child(ui_kit::pill(
            i18n::disabled_label(),
            p.pill,
            p.border,
            p.text_subtle,
        ));
    }

    let fill_col = if locked { p.sunken } else { p.surface };
    let border_col = if changed {
        p.accent.alpha(0.55)
    } else if locked {
        p.warn.alpha(0.35)
    } else {
        p.border
    };
    let hover_col = if locked { p.sunken } else { p.surface_raised };
    let lock_btn = reorder_lock_button(entry, busy, kit, hooks.write);

    let build_row = move |leading: El| {
        row()
            .w_full()
            .h(44.0)
            .px(10.0)
            .gap(8.0)
            .center_y()
            .radius(radius::SM)
            .fill(fill_col)
            .border(1.0, border_col)
            .hover_fill(hover_col)
            .child(leading)
            .child(pak_badge)
            .child(el().grow(1.0).min_w(0.0).shrink().child(meta_row))
            .child(lock_btn)
    };

    if locked || busy {
        SortableItem::new(
            entry.mod_id.clone(),
            entry.name.clone(),
            build_row(grip_or_lock),
        )
        .draggable(false)
    } else {
        SortableItem::with_handle(
            entry.mod_id.clone(),
            entry.name.clone(),
            move |handle: SortableHandle| build_row(handle.bind(grip_or_lock)),
        )
    }
}

fn preview_item_card(item: &PakRenamePreview, p: &Palette) -> El {
    let mut line = col()
        .w_full()
        .px(10.0)
        .py(7.0)
        .gap(3.0)
        .radius(radius::SM)
        .fill(p.surface)
        .border(1.0, p.border)
        .child(
            text(item.mod_name.clone())
                .font(type_::LABEL)
                .color(p.text)
                .w_full()
                .truncate(),
        )
        .child(
            row()
                .w_full()
                .gap(6.0)
                .center_y()
                .child(
                    text(item.from_name.clone())
                        .font(MICRO_MONO)
                        .color(p.text_muted)
                        .shrink()
                        .truncate(),
                )
                .child(icon(&icons::CHEVRON_RIGHT, 11.0).color(p.accent))
                .child(
                    text(item.to_name.clone())
                        .font(MICRO_MONO)
                        .color(p.accent)
                        .shrink()
                        .truncate(),
                ),
        );
    if item.chunk_count > 0 {
        line = line.child(
            text(i18n::installed_reorder_chunks(item.chunk_count))
                .font(MICRO_MONO)
                .color(p.text_subtle),
        );
    }
    line
}

fn preview_pane(modal: &ReorderModal, p: &Palette, kit: &Kit) -> El {
    let lock_change_count = modal.lock_changes().len();
    let mut header = row()
        .w_full()
        .gap(6.0)
        .center_y()
        .child(
            text(i18n::installed_reorder_preview_title())
                .font(KICKER)
                .color(p.text_subtle),
        )
        .child(spacer());
    if !modal.previews.is_empty() {
        header = header.child(ui_kit::pill(
            &i18n::installed_reorder_preview_count(modal.previews.len()),
            p.accent_soft,
            p.accent.alpha(0.45),
            p.accent,
        ));
    }

    let mut body = col().w_full().gap(6.0);
    if modal.previews.is_empty() {
        body = body.child(
            el().w_full().py(24.0).px(10.0).center().child(
                text(i18n::installed_reorder_preview_empty())
                    .font(type_::LABEL)
                    .color(p.text_muted)
                    .w_full()
                    .wrap(),
            ),
        );
    } else {
        for item in &modal.previews {
            body = body.child(preview_item_card(item, p));
        }
    }

    let mut pane = col()
        .w(312.0)
        .h(410.0)
        .padding(12.0)
        .gap(10.0)
        .radius(radius::MD)
        .continuous_corners()
        .fill(p.sunken)
        .border(1.0, p.border)
        .child(header)
        .child(
            col()
                .key("reorder-preview-scroll")
                .w_full()
                .grow(1.0)
                .shrink()
                .min_h(0.0)
                .scroll(ScrollSpec::default())
                .child(body.pr(10.0))
                .scroll_bar_styled(ui_kit::scrollbar_style(p, kit)),
        );

    if lock_change_count > 0 {
        pane = pane.child(
            el().w_full()
                .pt(6.0)
                .border_sides([1.0, 0.0, 0.0, 0.0], p.border)
                .child(
                    text(i18n::installed_reorder_lock_changes(lock_change_count))
                        .font(MICRO_MONO)
                        .color(p.warn),
                ),
        );
    }
    pane
}

fn reorder_list_pane<S: 'static>(
    state: &InstalledState,
    modal: &ReorderModal,
    game_running: bool,
    p: &Palette,
    kit: &Kit,
    hooks: Hooks<S>,
) -> El {
    let write = hooks.write;
    let items: Vec<SortableItem> = modal
        .entries
        .iter()
        .map(|e| reorder_row(e, modal.busy || game_running, p, kit, hooks))
        .collect();
    if items.is_empty() {
        return el()
            .grow(1.0)
            .min_w(0.0)
            .h(410.0)
            .center()
            .radius(radius::MD)
            .continuous_corners()
            .fill(p.sunken)
            .border(1.0, p.border)
            .child(
                text(i18n::installed_reorder_no_movable())
                    .font(type_::BODY)
                    .color(p.text_muted),
            );
    }
    let pal = *p;
    let kit_scroll = kit.clone();
    el().grow(1.0)
        .min_w(0.0)
        .h(410.0)
        .padding(8.0)
        .radius(radius::MD)
        .continuous_corners()
        .fill(p.sunken)
        .border(1.0, p.border)
        .child(
            SortableList::<S>::new("installed-reorder-list")
                .label(i18n::installed_reorder_title())
                .gap(6.0)
                .scrollable(true)
                .drag_presentation(SortableDragPresentation::Lift)
                .decorate_scroll_viewport(move |vp| {
                    vp.w_full()
                        .h_full()
                        .pr(10.0)
                        .scroll_bar_styled(ui_kit::scrollbar_style(&pal, &kit_scroll))
                })
                .state(&state.reorder_sortable, move |s: &mut S| {
                    &mut write(s).reorder_sortable
                })
                .items(items)
                .on_move(move |s: &mut S, mv: SortableMove| {
                    let st = write(s);
                    let addons = st.addons_dir.clone();
                    let raw_mods = st.raw_mods.clone();
                    if let Some(m) = st.reorder_modal_mut() {
                        m.apply_drag_move(&mv, &addons, &raw_mods);
                    }
                })
                .build(kit),
        )
}

fn reorder_footer_actions<S: 'static>(
    modal: &ReorderModal,
    game_running: bool,
    kit: &Kit,
    hooks: Hooks<S>,
) -> Vec<El> {
    let write = hooks.write;
    let dirty = modal.has_changes();
    let mut actions = Vec::new();
    if dirty && !modal.busy {
        actions.push(
            Button::new(i18n::installed_reorder_reset())
                .variant(ButtonVariant::Outline)
                .control_size(ControlSize::Regular)
                .on_press(move |s: &mut S| {
                    let st = write(s);
                    let addons = st.addons_dir.clone();
                    let raw_mods = st.raw_mods.clone();
                    if let Some(m) = st.reorder_modal_mut() {
                        m.reset(&addons, &raw_mods);
                    }
                })
                .build(kit),
        );
    }
    actions.push(
        Button::new(i18n::cancel())
            .variant(ButtonVariant::Ghost)
            .control_size(ControlSize::Regular)
            .on_press(move |s: &mut S| write(s).close_modal())
            .build(kit),
    );
    let mut apply_btn = Button::new(if modal.busy {
        i18n::installed_reorder_applying()
    } else {
        i18n::installed_reorder_apply()
    })
    .variant(ButtonVariant::Submit)
    .control_size(ControlSize::Regular)
    .on_press(move |s: &mut S| apply_reorder_modal(s, hooks));
    if !dirty || modal.busy || game_running {
        apply_btn = apply_btn.state(KitState::Disabled);
    }
    actions.push(apply_btn.build(kit));
    actions
}

pub(super) fn reorder_dialog<S: 'static>(
    state: &InstalledState,
    modal: &ReorderModal,
    game_running: bool,
    p: &Palette,
    kit: &Kit,
    hooks: Hooks<S>,
) -> El {
    let write = hooks.write;
    let mut card = col()
        .w_full()
        .gap(12.0)
        .child(
            col()
                .w_full()
                .gap(4.0)
                .child(
                    text(i18n::installed_reorder_title())
                        .font(KICKER)
                        .color(p.text_subtle),
                )
                .child(
                    text(i18n::installed_reorder_hint())
                        .font(type_::LABEL)
                        .color(p.text_muted)
                        .w_full()
                        .wrap(),
                ),
        )
        .child(
            row()
                .w_full()
                .gap(14.0)
                .child(reorder_list_pane(state, modal, game_running, p, kit, hooks))
                .child(preview_pane(modal, p, kit)),
        );

    if let Some(err) = &modal.error {
        card = card.child(
            text(err.clone())
                .font(type_::LABEL)
                .color(p.danger)
                .w_full()
                .wrap(),
        );
    }
    card = card.child(ui_kit::modal_footer(reorder_footer_actions(
        modal,
        game_running,
        kit,
        hooks,
    )));

    ui_kit::modal_backdrop(
        "installed-reorder-dlg",
        ui_kit::DialogSize::XLarge,
        p,
        card,
        Some(Box::new(move |s: &mut S| {
            let st = write(s);
            if st.reorder_modal().is_none_or(|m| !m.busy) {
                st.close_modal();
            }
        })),
    )
}
