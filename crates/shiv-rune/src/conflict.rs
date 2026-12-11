//! Window-wide Conflict & CompLock Pak Slot modals shared by Browse, Installed, and CompLock.

use std::collections::VecDeque;
use std::sync::{Arc, Condvar, Mutex};

use rune::tok::{radius, type_};
use rune::{AppHandle, El, col, el, text};
use rune_kit::{Button, ButtonVariant, ControlSize, Kit};
use shiv_app::game_locator::locate_game;
use shiv_app::runtime::spawn_worker;
use shiv_core::addons;
use shiv_core::install::{InstallGuard, SlotChoice, SlotOccupant};
use shiv_core::sidecar::{self, Move};

use crate::i18n;
use crate::theme::Palette;
use crate::ui_kit::{self, KICKER};

/// One queued same-hero conflict prompt.
#[derive(Clone, Debug)]
pub(crate) struct ConflictOffer {
    pub(crate) new_id: String,
    pub(crate) new_name: String,
    /// Present when triggered while enabling an installed mod; `None` right after a fresh install.
    pub(crate) enable_id: Option<String>,
    /// `(mod_id, name)` of already-enabled conflicting mods.
    pub(crate) conflicts: Vec<(String, String)>,
}

#[derive(Clone, Copy)]
pub(crate) enum SlotReply {
    Pending,
    Cancelled,
    Chosen(SlotChoice),
}

/// Blocking worker answer slot for pak-number collisions.
pub(crate) struct SlotPrompt {
    pub(crate) text: String,
    pub(crate) look_alike: bool,
    reply: Arc<(Mutex<SlotReply>, Condvar)>,
}

/// State backing both window-wide conflict modals.
#[derive(Default)]
pub(crate) struct ConflictState {
    pub(crate) offers: VecDeque<ConflictOffer>,
    pub(crate) swapping: bool,
    pub(crate) slot_prompt: Option<SlotPrompt>,
}

impl ConflictState {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    pub(crate) fn has_modal(&self) -> bool {
        !self.offers.is_empty() || self.slot_prompt.is_some()
    }

    pub(crate) fn queue_offer(&mut self, offer: ConflictOffer) {
        if offer.conflicts.is_empty() {
            return;
        }
        self.offers.push_back(offer);
    }

    pub(crate) fn answer_slot(&mut self, choice: Option<SlotChoice>) {
        if let Some(prompt) = self.slot_prompt.take() {
            let mut guard = prompt
                .reply
                .0
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            *guard = choice.map_or(SlotReply::Cancelled, SlotReply::Chosen);
            prompt.reply.1.notify_all();
        }
    }
}

/// Blocks the calling worker thread until the user answers the slot collision modal on the UI thread.
pub(crate) fn ask_slots_blocking<S: 'static>(
    handle: &AppHandle<S>,
    lens: fn(&mut S) -> &mut ConflictState,
    occupants: &[SlotOccupant],
) -> Option<SlotChoice> {
    let alikes: Vec<_> = occupants.iter().filter(|o| o.look_alike).cloned().collect();
    let plain: Vec<_> = occupants
        .iter()
        .filter(|o| !o.look_alike)
        .cloned()
        .collect();

    let mut replace = false;
    if !alikes.is_empty() {
        match prompt_slots_one(handle, lens, &alikes, true)? {
            SlotChoice::Replace => replace = true,
            SlotChoice::Move => {}
        }
    }
    if !plain.is_empty() {
        prompt_slots_one(handle, lens, &plain, false)?;
    }
    Some(if replace {
        SlotChoice::Replace
    } else {
        SlotChoice::Move
    })
}

fn prompt_slots_one<S: 'static>(
    handle: &AppHandle<S>,
    lens: fn(&mut S) -> &mut ConflictState,
    occupants: &[SlotOccupant],
    look_alike: bool,
) -> Option<SlotChoice> {
    let lines = occupants
        .iter()
        .map(|o| {
            if o.look_alike {
                i18n::conflict_looks_like_pack(&o.label, &o.file)
            } else {
                format!("{} ({})", o.label, o.file)
            }
        })
        .collect::<Vec<_>>()
        .join("\n");

    let shared = Arc::new((Mutex::new(SlotReply::Pending), Condvar::new()));
    let ui_shared = Arc::clone(&shared);
    handle.update(move |s, _| {
        lens(s).slot_prompt = Some(SlotPrompt {
            text: lines,
            look_alike,
            reply: ui_shared,
        });
    });

    let mut guard = shared
        .0
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    loop {
        match *guard {
            SlotReply::Chosen(c) => return Some(c),
            SlotReply::Cancelled => return None,
            SlotReply::Pending => {}
        }
        guard = shared
            .1
            .wait(guard)
            .unwrap_or_else(std::sync::PoisonError::into_inner);
    }
}

/// Host callbacks when a conflict resolution completes on a worker.
pub(crate) struct Hooks<S: 'static> {
    pub(crate) write: fn(&mut S) -> &mut ConflictState,
    pub(crate) handle_of: fn(&S) -> Option<AppHandle<S>>,
    pub(crate) on_resolved: fn(&mut S),
}

impl<S: 'static> Clone for Hooks<S> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<S: 'static> Copy for Hooks<S> {}

/// Renders any active Conflict or Pak Slot modal over the window.
pub(crate) fn modal_view<S: 'static>(
    state: &ConflictState,
    p: &Palette,
    kit: &Kit,
    hooks: Hooks<S>,
) -> Option<El> {
    if let Some(prompt) = &state.slot_prompt {
        return Some(slot_modal(prompt, p, kit, hooks.write));
    }
    let offer = state.offers.front()?;
    Some(conflict_modal(offer, state.swapping, p, kit, hooks))
}

fn slot_modal<S: 'static>(
    prompt: &SlotPrompt,
    p: &Palette,
    kit: &Kit,
    write: fn(&mut S) -> &mut ConflictState,
) -> El {
    let mut actions = vec![
        el().key("slot-cancel").child(
            Button::new(i18n::cancel())
                .variant(ButtonVariant::Ghost)
                .control_size(ControlSize::Regular)
                .on_press(move |s: &mut S| write(s).answer_slot(None))
                .build(kit),
        ),
    ];
    if prompt.look_alike {
        actions.push(
            el().key("slot-replace").child(
                Button::new(i18n::conflict_replace())
                    .variant(ButtonVariant::Outline)
                    .control_size(ControlSize::Regular)
                    .on_press(move |s: &mut S| write(s).answer_slot(Some(SlotChoice::Replace)))
                    .build(kit),
            ),
        );
    }
    actions.push(
        el().key("slot-move").child(
            Button::new(if prompt.look_alike {
                i18n::conflict_keep_both()
            } else {
                i18n::conflict_move_existing()
            })
            .variant(ButtonVariant::Submit)
            .control_size(ControlSize::Regular)
            .on_press(move |s: &mut S| write(s).answer_slot(Some(SlotChoice::Move)))
            .build(kit),
        ),
    );

    let card = col()
        .w_full()
        .gap(12.0)
        .child(
            text(i18n::conflict_slot_title())
                .font(KICKER)
                .color(p.text_subtle),
        )
        .child(
            text(i18n::conflict_slot_body())
                .font(type_::LABEL)
                .color(p.text)
                .w_full()
                .wrap(),
        )
        .child(
            el().w_full()
                .padding(12.0)
                .radius(radius::SM)
                .fill(p.sunken)
                .border(1.0, p.border)
                .child(
                    text(prompt.text.clone())
                        .font(type_::LABEL.mono())
                        .color(p.text_muted)
                        .w_full()
                        .wrap(),
                ),
        )
        .child(ui_kit::modal_footer(actions));

    ui_kit::modal_backdrop(
        "slot-dialog",
        ui_kit::DialogSize::Normal,
        p,
        card,
        Some(Box::new(move |s: &mut S| write(s).answer_slot(None))),
    )
}

fn conflict_modal<S: 'static>(
    offer: &ConflictOffer,
    swapping: bool,
    p: &Palette,
    kit: &Kit,
    hooks: Hooks<S>,
) -> El {
    let conflict_names = offer
        .conflicts
        .iter()
        .map(|(_, name)| format!("\u{2022} {name}"))
        .collect::<Vec<_>>()
        .join("\n");

    let write = hooks.write;
    let mut actions = Vec::new();
    if offer.enable_id.is_some() {
        actions.push(
            el().key("conflict-cancel").child(
                Button::new(i18n::cancel())
                    .variant(ButtonVariant::Ghost)
                    .control_size(ControlSize::Regular)
                    .on_press(move |s: &mut S| {
                        write(s).offers.pop_front();
                    })
                    .build(kit),
            ),
        );
    }

    actions.push(
        el().key("conflict-keep-both").child(
            Button::new(i18n::conflict_enable_both())
                .variant(ButtonVariant::Outline)
                .control_size(ControlSize::Regular)
                .on_press(move |s: &mut S| resolve_offer(s, hooks, Resolution::KeepBoth))
                .build(kit),
        ),
    );
    actions.push(
        el().key("conflict-load-first").child(
            Button::new(i18n::conflict_both_new_first())
                .variant(ButtonVariant::Outline)
                .control_size(ControlSize::Regular)
                .on_press(move |s: &mut S| resolve_offer(s, hooks, Resolution::NewFirst))
                .build(kit),
        ),
    );
    let swap_label = if offer.enable_id.is_some() {
        i18n::conflict_swap()
    } else {
        i18n::conflict_swap_for_new()
    };
    let mut swap_btn = Button::new(swap_label)
        .variant(ButtonVariant::Submit)
        .control_size(ControlSize::Regular)
        .on_press(move |s: &mut S| resolve_offer(s, hooks, Resolution::Swap));
    if swapping {
        swap_btn = swap_btn.state(rune_kit::State::Disabled);
    }
    actions.push(el().key("conflict-swap").child(swap_btn.build(kit)));

    let card = col()
        .w_full()
        .gap(12.0)
        .child(text(i18n::conflict_hero_title()).font(KICKER).color(p.warn))
        .child(
            text(i18n::conflict_hero_body(&offer.new_name))
                .font(type_::LABEL)
                .color(p.text)
                .w_full()
                .wrap(),
        )
        .child(
            el().w_full()
                .padding(12.0)
                .radius(radius::SM)
                .fill(p.sunken)
                .border(1.0, p.border)
                .child(
                    text(conflict_names)
                        .font(type_::LABEL)
                        .color(p.text_muted)
                        .w_full()
                        .wrap(),
                ),
        )
        .child(ui_kit::modal_footer(actions));

    ui_kit::modal_backdrop::<S>("conflict-dialog", ui_kit::DialogSize::Normal, p, card, None)
}

#[derive(Clone, Copy)]
enum Resolution {
    KeepBoth,
    NewFirst,
    Swap,
}

fn resolve_offer<S: 'static>(s: &mut S, hooks: Hooks<S>, mode: Resolution) {
    let write = hooks.write;
    let Some(offer) = write(s).offers.pop_front() else {
        return;
    };
    if matches!(mode, Resolution::KeepBoth) && offer.enable_id.is_none() {
        return;
    }
    let Some(handle) = (hooks.handle_of)(s) else {
        return;
    };
    write(s).swapping = true;
    let on_resolved = hooks.on_resolved;
    spawn_worker(
        "shiv-rune-conflict",
        move || -> Result<(), String> {
            let paths = locate_game().map_err(|e| e.to_string())?;
            let grouped = sidecar::group(&paths.addons);
            if let Some(enable_id) = offer.enable_id.as_deref()
                && let Some(target) = grouped
                    .iter()
                    .find(|m| m.sidecar.as_ref().is_some_and(|sc| sc.mod_id == enable_id))
            {
                for vpk in &target.vpks {
                    let _ = addons::set_enabled(vpk, true);
                }
            }
            match mode {
                Resolution::KeepBoth => {}
                Resolution::NewFirst => {
                    if let Some(pos) = grouped.iter().position(|m| {
                        m.sidecar
                            .as_ref()
                            .is_some_and(|sc| sc.mod_id == offer.new_id)
                    }) && let Ok(guard) = InstallGuard::acquire(&paths.addons)
                    {
                        let _ = sidecar::move_mod(
                            &paths.addons,
                            &grouped,
                            pos,
                            Move::Top,
                            guard.permit(),
                        );
                    }
                }
                Resolution::Swap => {
                    for (cid, _) in &offer.conflicts {
                        if let Some(target) = grouped
                            .iter()
                            .find(|m| m.sidecar.as_ref().is_some_and(|sc| sc.mod_id == *cid))
                        {
                            for vpk in &target.vpks {
                                let _ = addons::set_enabled(vpk, false);
                            }
                        }
                    }
                }
            }
            Ok(())
        },
        move |_| {
            handle.update(move |st, _| {
                write(st).swapping = false;
                on_resolved(st);
            });
        },
    );
}
