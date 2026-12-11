//! Activity screen: live download transfers + persistent `activity.json` history.

use std::collections::HashSet;
use std::path::PathBuf;
use std::time::Instant;

use rune::tok::{radius, type_};
use rune::{El, ScrollSpec, col, el, row, spacer, text};
use rune_kit::{Button, ButtonVariant, ControlSize, Kit, Progress, ScrollBar};
use shiv_app::format::fmt_size;
use shiv_app::runtime::{SerialWriter, open_system_folder, spawn_worker};
use shiv_core::activity::{
    self, ActivityEntry, ActivityKind, MAX_ENTRIES, format_timestamp, now_secs, superseding_key,
};

use crate::i18n;
use crate::theme::Palette;
use crate::ui_kit::{self, KICKER, MICRO_MONO, Tone};

const SAMPLE_AT_EPOCH: u64 = 1_795_801_800;

/// Retryable source classification for failed or cancelled transfers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RetryTarget {
    Browse,
    CompLock,
    Link,
    None,
}

/// Phase of an active or recently failed transfer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TransferPhase {
    Downloading,
    Installing,
    Cancelling,
    Failed,
    Cancelled,
}

/// In-memory live download / install entry shown above history on Activity.
#[derive(Clone, Debug)]
pub(crate) struct ActiveTransfer {
    pub(crate) key: String,
    pub(crate) title: String,
    pub(crate) kind_label: String,
    pub(crate) source: Option<String>,
    pub(crate) phase: TransferPhase,
    pub(crate) done: u64,
    pub(crate) total: Option<u64>,
    pub(crate) speed_bps: u64,
    pub(crate) error: Option<String>,
    pub(crate) retry: RetryTarget,
    last_sample_at: Instant,
    last_sample_bytes: u64,
}

/// Complete state for the Activity screen and shared transfer tracker.
pub(crate) struct ActivityState {
    pub(crate) active: Vec<ActiveTransfer>,
    pub(crate) history: Vec<ActivityEntry>,
    superseded: Vec<bool>,
    pub(crate) path: Option<PathBuf>,
    pub(crate) banner_error: Option<String>,
    pub(crate) sample_now: Option<u64>,
    next_id: u64,
    writer: SerialWriter,
}

impl ActivityState {
    pub(crate) fn new() -> Self {
        Self {
            active: Vec::new(),
            history: Vec::new(),
            superseded: Vec::new(),
            path: None,
            banner_error: None,
            sample_now: None,
            next_id: 1,
            writer: SerialWriter::new(),
        }
    }

    fn recompute_superseded(&mut self) {
        let mut seen_keys = HashSet::new();
        self.superseded = self
            .history
            .iter()
            .map(|entry| {
                superseding_key(entry.kind, entry.target.as_deref(), &entry.title)
                    .is_some_and(|k| !seen_keys.insert(k))
            })
            .collect();
    }

    /// Populates deterministic showcase transfers + history for `--snap activity`.
    pub(crate) fn seed_showcase(&mut self) {
        self.sample_now = Some(SAMPLE_AT_EPOCH);
        self.banner_error = None;
        self.active = vec![ActiveTransfer {
            key: "comp-lowdetailmap".into(),
            title: "Low detail map".into(),
            kind_label: "Installing".into(),
            source: Some("CompLock".into()),
            phase: TransferPhase::Downloading,
            done: 8_912_896,
            total: Some(14_050_918),
            speed_bps: 4_820_000,
            error: None,
            retry: RetryTarget::CompLock,
            last_sample_at: Instant::now(),
            last_sample_bytes: 8_912_896,
        }];
        self.history = vec![
            ActivityEntry {
                id: "act-1".into(),
                timestamp: SAMPLE_AT_EPOCH - 120,
                kind: ActivityKind::Installed,
                title: "HUD++".into(),
                detail: "Installed Cumulative damage variant in slot pak01.".into(),
                from_version: None,
                to_version: Some("6860".into()),
                source: Some("CompLock".into()),
                target: Some("complock-hud".into()),
                folder: Some(
                    "/home/player/.local/share/Steam/steamapps/common/Deadlock/game/citadel/addons"
                        .into(),
                ),
            },
            ActivityEntry {
                id: "act-2".into(),
                timestamp: SAMPLE_AT_EPOCH - 3_600,
                kind: ActivityKind::Repaired,
                title: "Mod Repair Overlay".into(),
                detail: "Repaired 2 mods cleanly under citadel/shiv_repair.".into(),
                from_version: None,
                to_version: Some("rev 40".into()),
                source: Some("Repair".into()),
                target: Some("repair".into()),
                folder: None,
            },
            ActivityEntry {
                id: "act-3".into(),
                timestamp: SAMPLE_AT_EPOCH - 9_200,
                kind: ActivityKind::SettingsApplied,
                title: "gameinfo.gi".into(),
                detail: "Applied 161 CompLock ConVars cleanly.".into(),
                from_version: None,
                to_version: Some("CompLock".into()),
                source: Some("CompLock".into()),
                target: Some("gameinfo.gi".into()),
                folder: None,
            },
        ];
        self.recompute_superseded();
    }

    pub(crate) fn active_count(&self) -> usize {
        self.active
            .iter()
            .filter(|t| {
                matches!(
                    t.phase,
                    TransferPhase::Downloading
                        | TransferPhase::Installing
                        | TransferPhase::Cancelling
                )
            })
            .count()
    }

    pub(crate) fn load_history_data(&mut self, path: Option<PathBuf>, entries: Vec<ActivityEntry>) {
        self.path = path;
        self.history = entries;
        self.recompute_superseded();
    }

    pub(crate) fn start_transfer(
        &mut self,
        key: impl Into<String>,
        title: impl Into<String>,
        kind_label: impl Into<String>,
        source: Option<String>,
        retry: RetryTarget,
    ) {
        let key = key.into();
        let entry = ActiveTransfer {
            key: key.clone(),
            title: title.into(),
            kind_label: kind_label.into(),
            source,
            phase: TransferPhase::Downloading,
            done: 0,
            total: None,
            speed_bps: 0,
            error: None,
            retry,
            last_sample_at: Instant::now(),
            last_sample_bytes: 0,
        };
        if let Some(pos) = self.active.iter().position(|t| t.key == key) {
            self.active[pos] = entry;
        } else {
            self.active.insert(0, entry);
        }
    }

    pub(crate) fn update_progress(&mut self, key: &str, done: u64, total: Option<u64>) -> bool {
        let Some(item) = self.active.iter_mut().find(|t| t.key == key) else {
            return false;
        };
        item.done = done;
        item.total = total;
        let elapsed = item.last_sample_at.elapsed();
        if elapsed.as_millis() >= 750 {
            let delta = done.saturating_sub(item.last_sample_bytes);
            #[allow(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "non-negative throughput rate rounded to bytes/sec"
            )]
            let bps = (f64::from(u32::try_from(delta.min(u64::from(u32::MAX))).unwrap_or(u32::MAX))
                / elapsed.as_secs_f64())
            .round() as u64;
            item.speed_bps = bps;
            item.last_sample_at = Instant::now();
            item.last_sample_bytes = done;
            return true;
        }
        false
    }

    pub(crate) fn mark_installing(&mut self, key: &str) {
        if let Some(item) = self.active.iter_mut().find(|t| t.key == key) {
            item.phase = TransferPhase::Installing;
        }
    }

    pub(crate) fn mark_cancelling(&mut self, key: &str) {
        if let Some(item) = self.active.iter_mut().find(|t| t.key == key) {
            item.phase = TransferPhase::Cancelling;
        }
    }

    #[allow(
        clippy::too_many_arguments,
        reason = "matches record_entry fields for completed activity metadata"
    )]
    pub(crate) fn finish_transfer_ok(
        &mut self,
        key: &str,
        kind: ActivityKind,
        detail: impl Into<String>,
        from_version: Option<String>,
        to_version: Option<String>,
        target: Option<String>,
        folder: Option<String>,
    ) {
        let title_and_source = self.active.iter().position(|t| t.key == key).map(|idx| {
            let row = self.active.remove(idx);
            (row.title, row.source)
        });
        let (title, source) = title_and_source.unwrap_or_else(|| (key.to_owned(), None));
        self.record_entry(
            kind,
            title,
            detail,
            from_version,
            to_version,
            source,
            target,
            folder,
        );
    }

    pub(crate) fn finish_transfer_failed(
        &mut self,
        key: &str,
        cancelled: bool,
        reason: impl Into<String>,
    ) {
        let reason = reason.into();
        if let Some(item) = self.active.iter_mut().find(|t| t.key == key) {
            item.phase = if cancelled {
                TransferPhase::Cancelled
            } else {
                TransferPhase::Failed
            };
            item.error = Some(reason.clone());
        }
        let kind = if cancelled {
            ActivityKind::Cancelled
        } else {
            ActivityKind::Failed
        };
        if let Some(item) = self.active.iter().find(|t| t.key == key) {
            let title = item.title.clone();
            let source = item.source.clone();
            self.record_entry(kind, title, reason, None, None, source, None, None);
        }
    }

    pub(crate) fn remove_active(&mut self, key: &str) {
        self.active.retain(|t| t.key != key);
    }

    #[allow(
        clippy::too_many_arguments,
        reason = "activity entry builder taking optional transfer provenance fields"
    )]
    pub(crate) fn record_entry(
        &mut self,
        kind: ActivityKind,
        title: impl Into<String>,
        detail: impl Into<String>,
        from_version: Option<String>,
        to_version: Option<String>,
        source: Option<String>,
        target: Option<String>,
        folder: Option<String>,
    ) {
        let id = format!("act-{}", self.next_id);
        self.next_id = self.next_id.saturating_add(1);
        let entry = ActivityEntry {
            id,
            timestamp: self.sample_now.unwrap_or_else(now_secs),
            kind,
            title: title.into(),
            detail: detail.into(),
            from_version,
            to_version,
            source,
            target,
            folder,
        };
        self.history.insert(0, entry);
        self.history.truncate(MAX_ENTRIES);
        self.recompute_superseded();
        self.persist();
    }

    pub(crate) fn clear_history(&mut self) {
        self.history.clear();
        self.superseded.clear();
        self.persist();
    }

    fn persist(&self) {
        let Some(path) = self.path.clone() else {
            return;
        };
        let entries = self.history.clone();
        self.writer.spawn_save(
            "shiv-rune-activity",
            move || activity::save_to(&path, &entries).map_err(|e| e.to_string()),
            |_| {},
        );
    }
}

/// Host callbacks connecting Activity controls back to transfer runners.
pub(crate) struct Hooks<S: 'static> {
    pub(crate) write: fn(&mut S) -> &mut ActivityState,
    pub(crate) cancel_transfer: fn(&mut S, &str),
    pub(crate) retry_transfer: fn(&mut S, String, RetryTarget),
}

impl<S: 'static> Clone for Hooks<S> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<S: 'static> Copy for Hooks<S> {}

pub(crate) fn view<S: 'static>(
    state: &ActivityState,
    p: &Palette,
    kit: &Kit,
    hooks: Hooks<S>,
) -> El {
    let clear_cb = hooks.write;
    let mut clear_btn = Button::new(i18n::activity_clear_history())
        .variant(ButtonVariant::Outline)
        .control_size(ControlSize::Regular)
        .on_press(move |s: &mut S| clear_cb(s).clear_history());
    if state.history.is_empty() {
        clear_btn = clear_btn.state(rune_kit::State::Disabled);
    }

    let mut page = col()
        .key("activity-root")
        .w_full()
        .h_full()
        .padding(22.0)
        .gap(14.0)
        .child(ui_kit::page_header(
            i18n::activity_title(),
            Some(i18n::activity_subtitle()),
            p,
            el().key("activity-clear").child(clear_btn.build(kit)),
        ));

    if let Some(err) = state.banner_error.as_deref() {
        let write = hooks.write;
        page = page.child(ui_kit::banner(
            "activity-banner",
            Tone::Danger,
            err,
            None,
            None,
            Some(Box::new(move |s: &mut S| {
                write(s).banner_error = None;
            })),
            p,
            kit,
        ));
    }

    let mut body = col().w_full().gap(16.0).pr(14.0);
    if !state.active.is_empty() {
        body = body.child(active_section(state, p, kit, hooks));
    }
    body = body.child(history_section(state, p, kit, hooks));

    page.child(
        col()
            .key("activity-scroll")
            .w_full()
            .grow(1.0)
            .shrink()
            .min_h(0.0)
            .scroll(ScrollSpec {
                stick_bottom: false,
            })
            .child(body)
            .scroll_bar_styled(ui_kit::scrollbar_style(p, kit)),
    )
}

fn active_section<S: 'static>(
    state: &ActivityState,
    p: &Palette,
    kit: &Kit,
    hooks: Hooks<S>,
) -> El {
    let mut sec = col().w_full().gap(8.0).child(
        text(i18n::activity_active_transfers(state.active.len()))
            .font(KICKER)
            .color(p.text_subtle),
    );
    for item in &state.active {
        sec = sec.child(active_row(item, p, kit, hooks));
    }
    sec
}

fn active_row_action<S: 'static>(item: &ActiveTransfer, kit: &Kit, hooks: Hooks<S>) -> El {
    let key = item.key.clone();
    let cancel_cb = hooks.cancel_transfer;
    let retry_cb = hooks.retry_transfer;
    let dismiss_cb = hooks.write;
    let retry_target = item.retry;
    match item.phase {
        TransferPhase::Downloading => el().key(format!("act-cancel-{key}")).child(
            Button::new(i18n::cancel())
                .variant(ButtonVariant::Outline)
                .control_size(ControlSize::Regular)
                .on_press(move |s: &mut S| cancel_cb(s, &key))
                .build(kit),
        ),
        TransferPhase::Failed | TransferPhase::Cancelled => {
            let mut row_btns = row().gap(6.0);
            if retry_target != RetryTarget::None {
                let k2 = key.clone();
                let rt = retry_target;
                row_btns = row_btns.child(
                    el().key(format!("act-retry-{key}")).child(
                        Button::new(i18n::retry())
                            .variant(ButtonVariant::Submit)
                            .control_size(ControlSize::Regular)
                            .on_press(move |s: &mut S| retry_cb(s, k2.clone(), rt))
                            .build(kit),
                    ),
                );
            }
            let k3 = key.clone();
            row_btns.child(
                el().key(format!("act-clear-{key}")).child(
                    Button::new(i18n::dismiss_label())
                        .variant(ButtonVariant::Ghost)
                        .control_size(ControlSize::Regular)
                        .on_press(move |s: &mut S| dismiss_cb(s).remove_active(&k3))
                        .build(kit),
                ),
            )
        }
        TransferPhase::Installing | TransferPhase::Cancelling => el(),
    }
}

fn active_row<S: 'static>(item: &ActiveTransfer, p: &Palette, kit: &Kit, hooks: Hooks<S>) -> El {
    #[allow(
        clippy::cast_precision_loss,
        reason = "progress bar ratio only needs approximate f32 fraction"
    )]
    let pct = item.total.filter(|&t| t > 0).map_or(0.0, |total| {
        (item.done as f32 / total as f32).clamp(0.0, 1.0)
    });
    let status_line = match item.phase {
        TransferPhase::Downloading => match item.total {
            Some(total) if total > 0 => i18n::activity_transfer_progress(
                &fmt_size(Some(item.done)),
                &fmt_size(Some(total)),
                &fmt_size(Some(item.speed_bps)),
            ),
            _ => i18n::activity_downloaded_size(&fmt_size(Some(item.done))),
        },
        TransferPhase::Installing => i18n::activity_extracting().to_owned(),
        TransferPhase::Cancelling => i18n::activity_cancelling().to_owned(),
        TransferPhase::Failed => item
            .error
            .clone()
            .unwrap_or_else(|| i18n::activity_download_failed().to_owned()),
        TransferPhase::Cancelled => i18n::cancelled_label().to_owned(),
    };

    let action = active_row_action(item, kit, hooks);

    let mut card = col()
        .key(format!("act-active-{}", item.key))
        .w_full()
        .padding(14.0)
        .gap(8.0)
        .radius(radius::MD)
        .continuous_corners()
        .fill(p.surface)
        .border(1.0, p.border_strong)
        .child(
            row()
                .w_full()
                .gap(10.0)
                .center_y()
                .child(text(item.title.clone()).font(type_::LABEL).color(p.text))
                .child(ui_kit::pill(
                    item.source.as_deref().unwrap_or(&item.kind_label),
                    p.pill,
                    p.border,
                    p.text_muted,
                ))
                .child(spacer())
                .child(text(status_line).font(MICRO_MONO).color(
                    if item.phase == TransferPhase::Failed {
                        p.danger
                    } else {
                        p.text_muted
                    },
                ))
                .child(action),
        );
    if matches!(
        item.phase,
        TransferPhase::Downloading | TransferPhase::Installing
    ) {
        let pct_opt = (item.phase == TransferPhase::Downloading).then_some(pct);
        card = card.child(Progress::new(pct_opt).build(kit));
    }
    card
}

fn history_section<S: 'static>(
    state: &ActivityState,
    p: &Palette,
    kit: &Kit,
    hooks: Hooks<S>,
) -> El {
    let mut sec = col().w_full().gap(8.0).child(
        text(i18n::activity_history_header(state.history.len()))
            .font(KICKER)
            .color(p.text_subtle),
    );
    if state.history.is_empty() {
        return sec.child(
            el().w_full()
                .padding(24.0)
                .center()
                .radius(radius::MD)
                .continuous_corners()
                .fill(p.surface)
                .border(1.0, p.border)
                .child(
                    text(i18n::activity_empty())
                        .font(type_::BODY)
                        .color(p.text_muted),
                ),
        );
    }

    let now = state.sample_now.unwrap_or_else(now_secs);
    for (idx, entry) in state.history.iter().enumerate() {
        let superseded = state.superseded.get(idx).copied().unwrap_or(false);
        sec = sec.child(history_row(entry, now, superseded, p, kit, hooks));
    }
    sec
}

fn history_row<S: 'static>(
    entry: &ActivityEntry,
    now: u64,
    superseded: bool,
    p: &Palette,
    kit: &Kit,
    _hooks: Hooks<S>,
) -> El {
    let (bg_fill, pill_border, fg_col) = match entry.kind {
        ActivityKind::Installed | ActivityKind::Repaired => (p.ok_soft, p.ok.alpha(0.45), p.ok),
        ActivityKind::Failed => (p.danger_soft, p.danger.alpha(0.45), p.danger),
        ActivityKind::Updated | ActivityKind::Replaced | ActivityKind::Reset => {
            (p.accent_soft, p.accent.alpha(0.45), p.accent)
        }
        _ => (p.pill, p.border, p.text_muted),
    };

    let mut top = row()
        .w_full()
        .gap(8.0)
        .center_y()
        .child(ui_kit::pill(
            i18n::activity_kind_label(entry.kind),
            bg_fill,
            pill_border,
            fg_col,
        ))
        .child(
            text(entry.title.clone())
                .font(type_::LABEL)
                .color(if superseded { p.text_muted } else { p.text })
                .shrink()
                .truncate(),
        );
    if let Some(src) = entry.source.as_deref() {
        top = top.child(ui_kit::pill(src, p.pill, p.border, p.text_muted));
    }
    if superseded {
        top = top.child(ui_kit::pill(
            i18n::activity_superseded(),
            p.pill,
            p.border,
            p.text_subtle,
        ));
    }
    top = top.child(spacer()).child(
        text(format_timestamp(entry.timestamp, now))
            .font(MICRO_MONO)
            .color(p.text_subtle),
    );

    let mut card = col()
        .key(format!("hist-{}", entry.id))
        .w_full()
        .padding(14.0)
        .gap(6.0)
        .radius(radius::MD)
        .continuous_corners()
        .fill(if superseded { p.sunken } else { p.surface })
        .border(
            1.0,
            if superseded {
                p.border.alpha(0.65)
            } else {
                p.border
            },
        )
        .child(top);

    let ver_line = match (&entry.from_version, &entry.to_version) {
        (Some(from), Some(to)) => Some(format!("{from} \u{2192} {to}")),
        (None, Some(to)) => Some(i18n::activity_version_to(to)),
        (Some(from), None) => Some(i18n::activity_version_from(from)),
        (None, None) => None,
    };
    if let Some(v) = ver_line {
        card = card.child(text(v).font(MICRO_MONO).color(if superseded {
            p.text_subtle
        } else {
            p.accent
        }));
    }

    let mut bottom = row().w_full().gap(10.0).center_y().child(
        text(entry.detail.clone())
            .font(type_::LABEL)
            .color(if superseded {
                p.text_subtle
            } else {
                p.text_muted
            })
            .grow(1.0)
            .min_w(0.0)
            .shrink()
            .wrap(),
    );

    if let Some(folder) = entry.folder.as_deref() {
        bottom = bottom.child(history_folder_btn::<S>(&entry.id, folder, kit));
    }

    card.child(bottom)
}

fn history_folder_btn<S: 'static>(id: &str, folder: &str, kit: &Kit) -> El {
    let folder_tip = folder.to_owned();
    let folder_open = folder_tip.clone();
    el().key(format!("hist-dir-{id}")).help(folder_tip).child(
        Button::new(i18n::activity_open_folder())
            .variant(ButtonVariant::Ghost)
            .control_size(ControlSize::Regular)
            .on_press(move |_: &mut S| {
                let path = PathBuf::from(&folder_open);
                spawn_worker(
                    "shiv-rune-open-dir",
                    move || {
                        let _ = open_system_folder(&path);
                    },
                    |_| {},
                );
            })
            .build(kit),
    )
}
