//! Mod Repair screen powered by `shiv_repair`: health verdicts, non-destructive overlay building, backups, and undo.

use rune::tok::{radius, type_};
use rune::{AppHandle, El, ScrollSpec, col, el, row, spacer, text};
use rune_kit::{Button, ButtonVariant, ControlSize, Kit, ScrollBar};
use shiv_app::game_locator::{game_running_here, locate_game};
use shiv_app::runtime::{release_freed_memory, spawn_worker};
use shiv_repair::{
    ModHealth, OverlayState, RepairStatus, StateSignature, apply_with, game_build,
    remove_package_with, restore_last_with, scan, state_signature,
};

use crate::i18n;
use crate::theme::Palette;
use crate::ui_kit::{self, KICKER, MICRO_MONO, Tone};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ConfirmAction {
    Apply,
    Remove,
    Undo,
}

/// Complete state for the Mod Repair screen.
#[allow(clippy::struct_excessive_bools)]
pub(crate) struct RepairState {
    pub(crate) scanning: bool,
    pub(crate) busy: bool,
    pub(crate) mods: Vec<ModHealth>,
    pub(crate) overlay_state: OverlayState,
    pub(crate) can_undo: bool,
    pub(crate) has_package: bool,
    pub(crate) confirm: Option<ConfirmAction>,
    pub(crate) result_banner: Option<(Tone, String, Vec<String>)>,
    last_sig: Option<StateSignature>,
}

impl RepairState {
    pub(crate) fn new() -> Self {
        Self {
            scanning: false,
            busy: false,
            mods: Vec::new(),
            overlay_state: OverlayState::Absent,
            can_undo: false,
            has_package: false,
            confirm: None,
            result_banner: None,
            last_sig: None,
        }
    }

    pub(crate) fn fixable_count(&self) -> usize {
        self.mods
            .iter()
            .filter(|m| m.enabled && m.status == RepairStatus::Fixable)
            .count()
    }

    pub(crate) fn invalidate_signature(&mut self) {
        self.last_sig = None;
    }

    pub(crate) fn seed_showcase(&mut self) {
        self.scanning = false;
        self.busy = false;
        self.overlay_state = OverlayState::Current;
        self.can_undo = true;
        self.has_package = true;
        self.mods = vec![
            ModHealth {
                mod_id: "haze-crimson".into(),
                name: "Haze Crimson Coat".into(),
                files: vec!["pak08_dir.vpk".into()],
                enabled: true,
                status: RepairStatus::Fixable,
                summary: "2 outdated hero vdata references can be patched via overlay.".into(),
                changes: vec![
                    "scripts/heroes.vdata_c: restore game data the mod leaves out".into(),
                    "resource/localization/citadel_heroes_english.txt: restore 4 missing keys"
                        .into(),
                ],
                remaining: Vec::new(),
                error: None,
                detail: None,
            },
            ModHealth {
                mod_id: "complock-hud".into(),
                name: "HUD++".into(),
                files: vec!["pak01_dir.vpk".into()],
                enabled: true,
                status: RepairStatus::Works,
                summary: "Clean against current build.".into(),
                changes: Vec::new(),
                remaining: Vec::new(),
                error: None,
                detail: None,
            },
        ];
    }
}

/// Host callbacks connecting Repair to Launch/Activity notifications.
pub(crate) struct Hooks<S: 'static> {
    pub(crate) write: fn(&mut S) -> &mut RepairState,
    pub(crate) handle_of: fn(&S) -> Option<AppHandle<S>>,
    pub(crate) on_repair_changed: fn(&mut S, String, Vec<String>),
}

impl<S: 'static> Clone for Hooks<S> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<S: 'static> Copy for Hooks<S> {}

pub(crate) fn scan_if_needed<S: 'static>(s: &mut S, force: bool, hooks: Hooks<S>) {
    let write = hooks.write;
    if write(s).scanning || write(s).busy {
        return;
    }
    let Some(handle) = (hooks.handle_of)(s) else {
        return;
    };
    let st = write(s);
    let prev_sig = if force { None } else { st.last_sig.clone() };
    st.scanning = true;

    spawn_worker(
        "shiv-rune-repair-scan",
        move || -> Result<Option<(StateSignature, shiv_repair::ScanReport)>, String> {
            let paths = locate_game().map_err(|e| e.to_string())?;
            let sig = state_signature(&paths).map_err(|e| e.to_string())?;
            if prev_sig.as_ref() == Some(&sig) {
                return Ok(None);
            }
            let build = game_build(&paths).unwrap_or(0);
            let report = scan(&paths, build).map_err(|e| e.to_string())?;
            release_freed_memory();
            Ok(Some((sig, report)))
        },
        move |res| {
            handle.update(move |app, _| {
                let r = write(app);
                r.scanning = false;
                match res {
                    Ok(Ok(Some((sig, report)))) => {
                        r.last_sig = Some(sig);
                        r.mods = report.mods;
                        r.overlay_state = report.overlay_state;
                        r.can_undo = report.can_undo;
                        r.has_package = report.has_package;
                    }
                    Ok(Ok(None)) => {}
                    Ok(Err(err)) | Err(err) => {
                        r.result_banner =
                            Some((Tone::Danger, "Repair scan failed".into(), vec![err]));
                    }
                }
            });
        },
    );
}

pub(crate) fn run_action<S: 'static>(s: &mut S, action: ConfirmAction, hooks: Hooks<S>) {
    let write = hooks.write;
    let Some(handle) = (hooks.handle_of)(s) else {
        return;
    };
    let st = write(s);
    if st.busy || st.scanning {
        return;
    }
    st.confirm = None;
    st.busy = true;
    st.result_banner = None;

    let target_ids: Vec<String> = st
        .mods
        .iter()
        .filter(|m| m.enabled && matches!(m.status, RepairStatus::Fixable | RepairStatus::Fixed))
        .map(|m| m.mod_id.clone())
        .collect();
    let on_changed = hooks.on_repair_changed;

    spawn_worker(
        "shiv-rune-repair-act",
        move || -> Result<(String, Vec<String>), String> {
            let paths = locate_game().map_err(|e| e.to_string())?;
            let msg = match action {
                ConfirmAction::Apply => {
                    let rep = apply_with(&paths, &target_ids, game_running_here)
                        .map_err(|e| e.to_string())?;
                    (
                        "Mod repair package built.".into(),
                        vec![format!(
                            "Repaired {} mod(s), packed {} file(s).",
                            rep.fixed.len(),
                            rep.packed_files
                        )],
                    )
                }
                ConfirmAction::Undo => {
                    let rep =
                        restore_last_with(&paths, game_running_here).map_err(|e| e.to_string())?;
                    (
                        "Restored previous repair state.".into(),
                        vec![format!(
                            "Restored {} file(s), removed {} file(s).",
                            rep.restored.len(),
                            rep.removed.len()
                        )],
                    )
                }
                ConfirmAction::Remove => {
                    let rep = remove_package_with(&paths, game_running_here)
                        .map_err(|e| e.to_string())?;
                    (
                        "Removed repair overlay package.".into(),
                        vec![format!("Removed {} file(s).", rep.removed.len())],
                    )
                }
            };
            release_freed_memory();
            Ok(msg)
        },
        move |res| {
            handle.update(move |app, _| {
                let r = write(app);
                r.busy = false;
                r.invalidate_signature();
                match res {
                    Ok(Ok((title, lines))) => {
                        r.result_banner = Some((Tone::Ok, title.clone(), lines.clone()));
                        on_changed(app, title, lines);
                    }
                    Ok(Err(err)) | Err(err) => {
                        r.result_banner =
                            Some((Tone::Danger, "Repair action failed".into(), vec![err]));
                    }
                }
                scan_if_needed(app, true, hooks);
            });
        },
    );
}

fn repair_actions_bar<S: 'static>(
    state: &RepairState,
    locked: bool,
    fixable: usize,
    has_fixed: bool,
    kit: &Kit,
    hooks: Hooks<S>,
) -> El {
    let write = hooks.write;
    let primary_label = if fixable > 0 {
        format!("Repair {fixable} mod(s)")
    } else if has_fixed {
        "Re-apply repairs".to_owned()
    } else if state.has_package {
        "Remove old repairs".to_owned()
    } else {
        "Repair mods".to_owned()
    };

    let mut apply_btn = Button::new(primary_label)
        .variant(ButtonVariant::Submit)
        .control_size(ControlSize::Regular)
        .on_press(move |s: &mut S| write(s).confirm = Some(ConfirmAction::Apply));
    if locked || (fixable == 0 && !has_fixed && !state.has_package) {
        apply_btn = apply_btn.state(rune_kit::State::Disabled);
    }

    let mut rescan_btn = Button::new(if state.scanning {
        "Scanning..."
    } else {
        "Re-scan"
    })
    .variant(ButtonVariant::Outline)
    .control_size(ControlSize::Regular)
    .on_press(move |s: &mut S| scan_if_needed(s, true, hooks));
    if state.scanning || state.busy {
        rescan_btn = rescan_btn.state(rune_kit::State::Disabled);
    }

    let mut undo_btn = Button::new("Undo last repair")
        .variant(ButtonVariant::Outline)
        .control_size(ControlSize::Regular)
        .on_press(move |s: &mut S| write(s).confirm = Some(ConfirmAction::Undo));
    if locked || !state.can_undo {
        undo_btn = undo_btn.state(rune_kit::State::Disabled);
    }

    let mut remove_btn = Button::new("Remove repair package")
        .variant(ButtonVariant::Ghost)
        .control_size(ControlSize::Regular)
        .on_press(move |s: &mut S| write(s).confirm = Some(ConfirmAction::Remove));
    if locked || !state.has_package {
        remove_btn = remove_btn.state(rune_kit::State::Disabled);
    }

    row()
        .gap(8.0)
        .center_y()
        .child(el().key("repair-remove").child(remove_btn.build(kit)))
        .child(el().key("repair-undo").child(undo_btn.build(kit)))
        .child(el().key("repair-rescan").child(rescan_btn.build(kit)))
        .child(el().key("repair-apply").child(apply_btn.build(kit)))
}

pub(crate) fn view<S: 'static>(
    state: &RepairState,
    game_running: bool,
    p: &Palette,
    kit: &Kit,
    hooks: Hooks<S>,
) -> El {
    let write = hooks.write;
    let locked = state.busy || state.scanning || game_running;

    let fixable = state.fixable_count();
    let has_fixed = state
        .mods
        .iter()
        .any(|m| m.enabled && m.status == RepairStatus::Fixed);
    let actions = repair_actions_bar(state, locked, fixable, has_fixed, kit, hooks);

    let mut page = col()
        .key("repair-root")
        .w_full()
        .h_full()
        .padding(22.0)
        .gap(14.0)
        .child(ui_kit::page_header(
            i18n::repair_title(),
            Some("Patches outdated mod vdata and localization into a clean overlay without modifying source VPKs."),
            p,
            actions,
        ));

    if game_running {
        page = page.child(ui_kit::banner::<S>(
            "repair-running",
            Tone::Warn,
            "Deadlock is running \u{2014} close the game before applying or removing repair overlays.",
            None,
            None,
            None,
            p,
            kit,
        ));
    }
    if state.overlay_state == OverlayState::Stale {
        page = page.child(ui_kit::banner::<S>(
            "repair-stale",
            Tone::Warn,
            "Current repair package is stale.",
            Some("Your installed mods or game build changed since the last repair.".into()),
            None,
            None,
            p,
            kit,
        ));
    }
    if let Some((tone, title, lines)) = &state.result_banner {
        page = page.child(ui_kit::banner(
            "repair-result",
            *tone,
            title.clone(),
            (!lines.is_empty()).then(|| lines.join("\n")),
            None,
            Some(Box::new(move |s: &mut S| write(s).result_banner = None)),
            p,
            kit,
        ));
    }

    let mut list = col().w_full().gap(10.0).pr(14.0);
    if state.mods.is_empty() {
        list = list.child(
            el().w_full()
                .padding(28.0)
                .center()
                .radius(radius::MD)
                .fill(p.surface)
                .border(1.0, p.border)
                .child(
                    text(if state.scanning {
                        "Scanning installed mods..."
                    } else {
                        "No installed mods found to check."
                    })
                    .font(type_::BODY)
                    .color(p.text_muted),
                ),
        );
    } else {
        for m in &state.mods {
            list = list.child(mod_card(m, p));
        }
    }

    page.child(
        col()
            .key("repair-scroll")
            .w_full()
            .grow(1.0)
            .shrink()
            .min_h(0.0)
            .scroll(ScrollSpec {
                stick_bottom: false,
            })
            .child(list)
            .scroll_bar_styled(ui_kit::scrollbar_style(p, kit)),
    )
}

pub(crate) fn dialog_view<S: 'static>(
    state: &RepairState,
    p: &Palette,
    kit: &Kit,
    hooks: Hooks<S>,
) -> Option<El> {
    let action = state.confirm?;
    let write = hooks.write;
    let (title, body, confirm_label) = match action {
        ConfirmAction::Apply => (
            "Build repair overlay?",
            "Builds citadel/shiv_repair/pak01_dir.vpk and updates gameinfo.gi ahead of addons (with automatic backup).",
            "Build & apply",
        ),
        ConfirmAction::Undo => (
            "Undo last repair?",
            "Restores the previous repair overlay backup and reverts the citadel/shiv_repair search path.",
            "Restore backup",
        ),
        ConfirmAction::Remove => (
            "Remove repair package?",
            "Deletes citadel/shiv_repair overlay files and removes its gameinfo.gi search path (with backup).",
            "Remove package",
        ),
    };

    let card = col()
        .w_full()
        .gap(12.0)
        .child(
            text("CONFIRM REPAIR ACTION")
                .font(KICKER)
                .color(p.text_subtle),
        )
        .child(text(title).font(ui_kit::CARD_TITLE).color(p.text))
        .child(
            text(body)
                .font(type_::LABEL)
                .color(p.text_muted)
                .w_full()
                .wrap(),
        )
        .child(ui_kit::modal_footer(vec![
            el().key("repair-dlg-cancel").child(
                Button::new("Cancel")
                    .variant(ButtonVariant::Ghost)
                    .control_size(ControlSize::Regular)
                    .on_press(move |s: &mut S| write(s).confirm = None)
                    .build(kit),
            ),
            el().key("repair-dlg-confirm").child(
                Button::new(confirm_label)
                    .variant(ButtonVariant::Submit)
                    .control_size(ControlSize::Regular)
                    .on_press(move |s: &mut S| run_action(s, action, hooks))
                    .build(kit),
            ),
        ]));

    Some(ui_kit::modal_backdrop(
        "repair-dialog",
        460.0,
        p,
        card,
        Some(Box::new(move |s: &mut S| write(s).confirm = None)),
    ))
}

fn mod_card(m: &ModHealth, p: &Palette) -> El {
    let (tag_label, bg, border, fg) = match m.status {
        RepairStatus::Works => ("Works", p.pill, p.border, p.text_muted),
        RepairStatus::Fixable => ("Fixable", p.accent_soft, p.accent.alpha(0.45), p.accent),
        RepairStatus::NeedsUpdate => ("Needs update", p.danger_soft, p.danger.alpha(0.5), p.danger),
        RepairStatus::Fixed => ("Repaired", p.ok_soft, p.ok.alpha(0.45), p.ok),
        RepairStatus::NotChecked => ("Not checked", p.pill, p.border, p.text_subtle),
    };

    let mut card = col()
        .key(format!("rep-{}", m.mod_id))
        .w_full()
        .padding(14.0)
        .gap(6.0)
        .radius(radius::MD)
        .fill(p.surface)
        .border(1.0, p.border)
        .child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .child(text(m.name.clone()).font(type_::LABEL).color(if m.enabled {
                    p.text
                } else {
                    p.text_muted
                }))
                .child(
                    text(m.files.join(", "))
                        .font(MICRO_MONO)
                        .color(p.text_subtle)
                        .shrink()
                        .truncate(),
                )
                .child(spacer())
                .child(if m.status == RepairStatus::Works {
                    el()
                } else {
                    ui_kit::pill(tag_label, bg, border, fg)
                }),
        );

    let has_status_note = m.status != RepairStatus::Works;
    if has_status_note && !m.summary.is_empty() {
        card = card.child(
            text(m.summary.clone())
                .font(type_::LABEL)
                .color(p.text_muted)
                .w_full()
                .wrap(),
        );
    }
    for line in m.changes.iter().take(6) {
        card = card.child(
            text(format!("\u{2022} {line}"))
                .font(type_::LABEL)
                .color(p.text)
                .w_full()
                .wrap(),
        );
    }
    if m.changes.len() > 6 {
        card = card.child(
            text(format!("...and {} more change(s)", m.changes.len() - 6))
                .font(MICRO_MONO)
                .color(p.text_subtle),
        );
    }
    for line in &m.remaining {
        card = card.child(
            text(format!("! {line}"))
                .font(type_::LABEL)
                .color(p.warn)
                .w_full()
                .wrap(),
        );
    }
    if !m.enabled && m.status == RepairStatus::Fixable {
        card = card.child(
            text("Disabled: enable it to include it in a repair.")
                .font(type_::LABEL)
                .color(p.text_subtle),
        );
    }
    card
}
