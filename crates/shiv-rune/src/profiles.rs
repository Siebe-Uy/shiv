//! Mod Profiles: separate `citadel/addons` folders switched cleanly on Unix.

use rune::tok::{radius, type_};
use rune::{AppHandle, Cursor, El, ScrollSpec, TextEdit, col, el, row, text};
use rune_kit::{Button, ButtonVariant, ControlSize, Kit, ScrollBar};
use shiv_app::game_locator::locate_game;
use shiv_app::runtime::spawn_worker;
use shiv_core::profiles::{self, Profile};

use crate::i18n;
use crate::theme::Palette;
use crate::ui_kit::{self, KICKER, MICRO_MONO, Tone};

#[derive(Clone, Debug)]
pub(crate) struct ProfileRow {
    pub(crate) profile: Profile,
    pub(crate) mod_count: usize,
}

/// Interactive state for Mod Profiles and the global Sidebar/TopBar quick-switcher.
#[allow(clippy::struct_excessive_bools)]
pub(crate) struct ProfilesState {
    pub(crate) supported: bool,
    pub(crate) set_up: bool,
    pub(crate) busy: bool,
    pub(crate) active_id: String,
    pub(crate) rows: Vec<ProfileRow>,
    pub(crate) create_input: TextEdit,
    pub(crate) renaming_id: Option<String>,
    pub(crate) rename_input: TextEdit,
    pub(crate) deleting_id: Option<String>,
    pub(crate) banner: Option<(Tone, String)>,
    pub(crate) picker_open: bool,
}

impl ProfilesState {
    pub(crate) fn new() -> Self {
        Self {
            supported: profiles::supported(),
            set_up: false,
            busy: false,
            active_id: String::new(),
            rows: Vec::new(),
            create_input: TextEdit::new(""),
            renaming_id: None,
            rename_input: TextEdit::new(""),
            deleting_id: None,
            banner: None,
            picker_open: false,
        }
    }

    pub(crate) fn active_name(&self) -> Option<&str> {
        self.rows
            .iter()
            .find(|r| r.profile.id == self.active_id)
            .map(|r| r.profile.name.as_str())
    }

    pub(crate) fn seed_showcase(&mut self) {
        self.supported = true;
        self.set_up = true;
        self.active_id = "default".into();
        self.rows = vec![
            ProfileRow {
                profile: Profile {
                    id: "default".into(),
                    name: "Default".into(),
                },
                mod_count: 6,
            },
            ProfileRow {
                profile: Profile {
                    id: "comp".into(),
                    name: "Competitive".into(),
                },
                mod_count: 3,
            },
            ProfileRow {
                profile: Profile {
                    id: "testing".into(),
                    name: "Skin Testing".into(),
                },
                mod_count: 11,
            },
        ];
    }
}

/// Host callbacks connecting profile switches to Installed, Browse, Repair, and Launch reloads.
pub(crate) struct Hooks<S: 'static> {
    pub(crate) write: fn(&mut S) -> &mut ProfilesState,
    pub(crate) handle_of: fn(&S) -> Option<AppHandle<S>>,
    pub(crate) on_switched: fn(&mut S),
}

impl<S: 'static> Clone for Hooks<S> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<S: 'static> Copy for Hooks<S> {}

pub(crate) fn refresh<S: 'static>(s: &mut S, auto_load_if_setup: bool, hooks: Hooks<S>) {
    let write = hooks.write;
    if !write(s).supported {
        return;
    }
    let Some(handle) = (hooks.handle_of)(s) else {
        return;
    };

    spawn_worker(
        "shiv-rune-profiles-load",
        move || -> Result<Option<(String, Vec<ProfileRow>)>, String> {
            let paths = locate_game().map_err(|e| e.to_string())?;
            if auto_load_if_setup && !profiles::is_set_up(&paths) {
                return Ok(None);
            }
            let data = profiles::load(&paths).map_err(|e| e.to_string())?;
            let rows = data
                .profiles
                .into_iter()
                .map(|p| {
                    let mod_count = profiles::mod_count(&paths, &p.id);
                    ProfileRow {
                        profile: p,
                        mod_count,
                    }
                })
                .collect();
            Ok(Some((data.active, rows)))
        },
        move |res| {
            handle.update(move |app, _| {
                let p = write(app);
                p.busy = false;
                match res {
                    Ok(Ok(Some((active, rows)))) => {
                        p.set_up = true;
                        p.active_id = active;
                        p.rows = rows;
                    }
                    Ok(Ok(None)) => p.set_up = false,
                    Ok(Err(err)) | Err(err) => p.banner = Some((Tone::Danger, err)),
                }
            });
        },
    );
}

pub(crate) fn switch_profile<S: 'static>(s: &mut S, id: String, hooks: Hooks<S>) {
    let write = hooks.write;
    if write(s).busy || write(s).active_id == id {
        write(s).picker_open = false;
        return;
    }
    let Some(handle) = (hooks.handle_of)(s) else {
        return;
    };
    let st = write(s);
    st.busy = true;
    st.picker_open = false;
    st.banner = None;
    let on_switched = hooks.on_switched;

    spawn_worker(
        "shiv-rune-profile-switch",
        move || -> Result<(), String> {
            let paths = locate_game().map_err(|e| e.to_string())?;
            profiles::switch(&paths, &id).map_err(|e| e.to_string())
        },
        move |res| {
            handle.update(move |app, _| {
                write(app).busy = false;
                match res {
                    Ok(Ok(())) => {
                        on_switched(app);
                        refresh(app, false, hooks);
                    }
                    Ok(Err(err)) | Err(err) => write(app).banner = Some((Tone::Danger, err)),
                }
            });
        },
    );
}

pub(crate) fn create_profile<S: 'static>(s: &mut S, hooks: Hooks<S>) {
    let write = hooks.write;
    let name = write(s).create_input.text.trim().to_owned();
    if write(s).busy || name.is_empty() {
        return;
    }
    let Some(handle) = (hooks.handle_of)(s) else {
        return;
    };
    let st = write(s);
    st.busy = true;
    st.banner = None;

    spawn_worker(
        "shiv-rune-profile-create",
        move || -> Result<String, String> {
            let paths = locate_game().map_err(|e| e.to_string())?;
            let created = profiles::create(&paths, &name).map_err(|e| e.to_string())?;
            Ok(created.name)
        },
        move |res| {
            handle.update(move |app, _| {
                let p = write(app);
                p.busy = false;
                match res {
                    Ok(Ok(name)) => {
                        p.create_input.text.clear();
                        p.banner = Some((Tone::Ok, format!("Created profile \"{name}\".")));
                    }
                    Ok(Err(err)) | Err(err) => p.banner = Some((Tone::Danger, err)),
                }
                refresh(app, false, hooks);
            });
        },
    );
}

fn duplicate_profile<S: 'static>(s: &mut S, row_item: &ProfileRow, hooks: Hooks<S>) {
    let write = hooks.write;
    if write(s).busy {
        return;
    }
    let Some(handle) = (hooks.handle_of)(s) else {
        return;
    };
    let st = write(s);
    let copy_name = next_copy_name(&row_item.profile.name, &st.rows);
    let source_id = row_item.profile.id.clone();
    st.busy = true;
    st.banner = None;

    spawn_worker(
        "shiv-rune-profile-dup",
        move || -> Result<String, String> {
            let paths = locate_game().map_err(|e| e.to_string())?;
            let dup =
                profiles::duplicate(&paths, &source_id, &copy_name).map_err(|e| e.to_string())?;
            Ok(dup.name)
        },
        move |res| {
            handle.update(move |app, _| {
                write(app).busy = false;
                match res {
                    Ok(Ok(name)) => {
                        write(app).banner = Some((Tone::Ok, format!("Duplicated as \"{name}\".")));
                    }
                    Ok(Err(err)) | Err(err) => write(app).banner = Some((Tone::Danger, err)),
                }
                refresh(app, false, hooks);
            });
        },
    );
}

fn save_rename<S: 'static>(s: &mut S, id: String, hooks: Hooks<S>) {
    let write = hooks.write;
    let name = write(s).rename_input.text.trim().to_owned();
    if write(s).busy || name.is_empty() {
        return;
    }
    let Some(handle) = (hooks.handle_of)(s) else {
        return;
    };
    let st = write(s);
    st.busy = true;
    st.banner = None;

    spawn_worker(
        "shiv-rune-profile-rename",
        move || -> Result<(), String> {
            let paths = locate_game().map_err(|e| e.to_string())?;
            profiles::rename(&paths, &id, &name).map_err(|e| e.to_string())
        },
        move |res| {
            handle.update(move |app, _| {
                let p = write(app);
                p.busy = false;
                match res {
                    Ok(Ok(())) => {
                        p.renaming_id = None;
                        p.rename_input.text.clear();
                    }
                    Ok(Err(err)) | Err(err) => p.banner = Some((Tone::Danger, err)),
                }
                refresh(app, false, hooks);
            });
        },
    );
}

fn confirm_delete<S: 'static>(s: &mut S, id: String, hooks: Hooks<S>) {
    let write = hooks.write;
    if write(s).busy {
        return;
    }
    let Some(handle) = (hooks.handle_of)(s) else {
        return;
    };
    let st = write(s);
    st.busy = true;
    st.banner = None;

    spawn_worker(
        "shiv-rune-profile-del",
        move || -> Result<(), String> {
            let paths = locate_game().map_err(|e| e.to_string())?;
            profiles::delete(&paths, &id).map_err(|e| e.to_string())
        },
        move |res| {
            handle.update(move |app, _| {
                let p = write(app);
                p.busy = false;
                p.deleting_id = None;
                if let Err(err) = res {
                    p.banner = Some((Tone::Danger, err));
                }
                refresh(app, false, hooks);
            });
        },
    );
}

fn next_copy_name(base: &str, existing: &[ProfileRow]) -> String {
    let taken = |cand: &str| {
        existing
            .iter()
            .any(|r| r.profile.name.eq_ignore_ascii_case(cand))
    };
    let stem: String = base.chars().take(31).collect();
    let first = format!("{stem} copy");
    if !taken(&first) {
        return first;
    }
    for n in 2..99 {
        let stem: String = base.chars().take(28).collect();
        let cand = format!("{stem} copy {n}");
        if !taken(&cand) {
            return cand;
        }
    }
    first
}

/// Compact profile quick-switcher widget rendered in Sidebar & Top Bar when `set_up`.
pub(crate) fn quick_switcher<S: 'static>(
    state: &ProfilesState,
    game_running: bool,
    p: &Palette,
    hooks: Hooks<S>,
) -> El {
    let Some(active) = state.active_name() else {
        return el();
    };
    let write = hooks.write;
    let trigger = row()
        .key("profile-quick-btn")
        .w_full()
        .h(32.0)
        .px(10.0)
        .gap(6.0)
        .center_y()
        .cursor(Cursor::Pointer)
        .radius(radius::SM)
        .fill(p.pill)
        .border(
            1.0,
            if state.picker_open {
                p.accent
            } else {
                p.border
            },
        )
        .hover_fill(p.pill_hover)
        .child(
            text(active.to_owned())
                .font(type_::LABEL)
                .color(p.text)
                .grow(1.0)
                .min_w(0.0)
                .shrink()
                .truncate(),
        )
        .child(text("\u{25be}").font(MICRO_MONO).color(p.text_subtle))
        .on_press(move |s: &mut S| {
            let st = write(s);
            st.picker_open = !st.picker_open;
        });

    if !state.picker_open || game_running || state.busy {
        return trigger;
    }

    let mut menu = col()
        .w_full()
        .padding(4.0)
        .gap(2.0)
        .radius(radius::SM)
        .fill(p.surface_raised)
        .border(1.0, p.border_strong);
    for r in &state.rows {
        let id = r.profile.id.clone();
        let selected = id == state.active_id;
        menu = menu.child(
            row()
                .key(format!("pquick-{id}"))
                .w_full()
                .px(8.0)
                .py(6.0)
                .radius(4.0)
                .cursor(Cursor::Pointer)
                .fill(if selected {
                    p.accent_soft
                } else {
                    rune::Color::TRANSPARENT
                })
                .hover_fill(p.pill_hover)
                .child(
                    text(r.profile.name.clone())
                        .font(type_::LABEL)
                        .color(if selected { p.accent } else { p.text }),
                )
                .on_press(move |s: &mut S| switch_profile(s, id.clone(), hooks)),
        );
    }

    col().w_full().gap(4.0).child(trigger).child(menu)
}

fn profiles_setup_card<S: 'static>(locked: bool, p: &Palette, kit: &Kit, hooks: Hooks<S>) -> El {
    let mut setup_btn = Button::new("Turn on profiles")
        .variant(ButtonVariant::Submit)
        .control_size(ControlSize::Regular)
        .on_press(move |s: &mut S| refresh(s, false, hooks));
    if locked {
        setup_btn = setup_btn.state(rune_kit::State::Disabled);
    }
    col()
        .w_full()
        .padding(22.0)
        .gap(12.0)
        .radius(radius::MD)
        .fill(p.surface)
        .border(1.0, p.border)
        .child(text("ENABLE MOD PROFILES").font(KICKER).color(p.text_subtle))
        .child(
            text("Moves your current addons folder into a \"Default\" profile without modifying any mods.")
                .font(type_::BODY)
                .color(p.text)
                .w_full()
                .wrap(),
        )
        .child(row().child(el().key("profiles-setup-btn").child(setup_btn.build(kit))))
}

pub(crate) fn view<S: 'static>(
    state: &ProfilesState,
    game_running: bool,
    p: &Palette,
    kit: &Kit,
    hooks: Hooks<S>,
) -> El {
    let write = hooks.write;
    let locked = state.busy || game_running;

    let mut page = col()
        .key("profiles-root")
        .w_full()
        .h_full()
        .padding(22.0)
        .gap(14.0)
        .child(ui_kit::page_header(
            i18n::profiles_title(),
            Some("Manage separate citadel/addons folders switched cleanly via symlinks."),
            p,
            el(),
        ));

    if !state.supported {
        return page.child(ui_kit::banner::<S>(
            "profiles-unsupported",
            Tone::Info,
            "Profiles are not available on this platform yet.",
            Some("Switching separate addons folders relies on directory symlinks.".into()),
            None,
            None,
            p,
            kit,
        ));
    }

    if game_running {
        page = page.child(ui_kit::banner::<S>(
            "profiles-running",
            Tone::Warn,
            "Deadlock is running \u{2014} profile changes are locked until it closes.",
            None,
            None,
            None,
            p,
            kit,
        ));
    }

    if let Some((tone, msg)) = &state.banner {
        page = page.child(ui_kit::banner(
            "profiles-banner",
            *tone,
            msg.clone(),
            None,
            None,
            Some(Box::new(move |s: &mut S| write(s).banner = None)),
            p,
            kit,
        ));
    }

    if !state.set_up {
        return page.child(profiles_setup_card(locked, p, kit, hooks));
    }

    let create_input = ui_kit::InputSpec::new(
        "profiles-create-input",
        &state.create_input,
        "New profile name...",
        move |s: &mut S| &mut write(s).create_input,
    )
    .on_submit(move |s: &mut S, _| create_profile(s, hooks))
    .build(p, kit);

    let mut create_btn = Button::new("Create")
        .variant(ButtonVariant::Submit)
        .control_size(ControlSize::Regular)
        .on_press(move |s: &mut S| create_profile(s, hooks));
    if locked || state.create_input.text.trim().is_empty() {
        create_btn = create_btn.state(rune_kit::State::Disabled);
    }

    let create_bar = row()
        .w_full()
        .gap(8.0)
        .center_y()
        .child(el().grow(1.0).min_w(0.0).child(create_input))
        .child(el().key("profiles-create-btn").child(create_btn.build(kit)));

    let mut list = col().w_full().gap(10.0).pr(14.0);
    for row_item in &state.rows {
        list = list.child(profile_card(state, row_item, locked, p, kit, hooks));
    }

    page.child(create_bar).child(
        col()
            .key("profiles-scroll")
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

fn profile_normal_row<S: 'static>(
    item: &ProfileRow,
    is_active: bool,
    locked: bool,
    p: &Palette,
    kit: &Kit,
    hooks: Hooks<S>,
) -> El {
    let write = hooks.write;
    let id = item.profile.id.clone();
    let info = col()
        .grow(1.0)
        .min_w(0.0)
        .gap(4.0)
        .child(
            row()
                .gap(8.0)
                .center_y()
                .child(
                    text(item.profile.name.clone())
                        .font(type_::LABEL)
                        .color(p.text),
                )
                .child(if is_active {
                    ui_kit::pill("Active", p.ok_soft, p.ok.alpha(0.45), p.ok)
                } else {
                    el()
                }),
        )
        .child(
            text(format!("{} mod(s)", item.mod_count))
                .font(MICRO_MONO)
                .color(p.text_muted),
        );

    let rename_id = id.clone();
    let rename_seed = item.profile.name.clone();
    let dup_item = item.clone();
    let del_id = id.clone();
    let switch_id = id.clone();

    let mut btns = row().gap(6.0).center_y();
    if !is_active {
        let mut sw_btn = Button::new("Switch")
            .variant(ButtonVariant::Submit)
            .control_size(ControlSize::Regular)
            .on_press(move |s: &mut S| switch_profile(s, switch_id.clone(), hooks));
        if locked {
            sw_btn = sw_btn.state(rune_kit::State::Disabled);
        }
        btns = btns.child(el().key(format!("prof-sw-{id}")).child(sw_btn.build(kit)));
    }
    btns = btns
        .child(
            el().key(format!("prof-ren-{id}")).child(
                Button::new("Rename")
                    .variant(ButtonVariant::Outline)
                    .control_size(ControlSize::Regular)
                    .on_press(move |s: &mut S| {
                        let p = write(s);
                        p.renaming_id = Some(rename_id.clone());
                        p.deleting_id = None;
                        rename_seed.clone_into(&mut p.rename_input.text);
                    })
                    .build(kit),
            ),
        )
        .child(
            el().key(format!("prof-dup-{id}")).child(
                Button::new("Duplicate")
                    .variant(ButtonVariant::Outline)
                    .control_size(ControlSize::Regular)
                    .on_press(move |s: &mut S| duplicate_profile(s, &dup_item, hooks))
                    .build(kit),
            ),
        );
    if !is_active {
        btns = btns.child(
            el().key(format!("prof-del-{id}")).child(
                Button::new("Delete")
                    .variant(ButtonVariant::Ghost)
                    .control_size(ControlSize::Regular)
                    .on_press(move |s: &mut S| {
                        let p = write(s);
                        p.deleting_id = Some(del_id.clone());
                        p.renaming_id = None;
                    })
                    .build(kit),
            ),
        );
    }
    row().w_full().gap(10.0).center_y().child(info).child(btns)
}

fn profile_card<S: 'static>(
    state: &ProfilesState,
    item: &ProfileRow,
    locked: bool,
    p: &Palette,
    kit: &Kit,
    hooks: Hooks<S>,
) -> El {
    let write = hooks.write;
    let id = item.profile.id.clone();
    let is_active = state.active_id == id;
    let is_renaming = state.renaming_id.as_deref() == Some(id.as_str());
    let is_deleting = state.deleting_id.as_deref() == Some(id.as_str());

    let row_el = if is_renaming {
        let save_id = id.clone();
        let save_id_submit = id.clone();
        row()
            .w_full()
            .gap(10.0)
            .center_y()
            .child(
                el().grow(1.0).min_w(0.0).child(
                    ui_kit::InputSpec::new(
                        "profiles-rename-input",
                        &state.rename_input,
                        "Profile name",
                        move |s: &mut S| &mut write(s).rename_input,
                    )
                    .on_submit(move |s: &mut S, _| save_rename(s, save_id_submit.clone(), hooks))
                    .build(p, kit),
                ),
            )
            .child(
                el().key("prof-rename-save").child(
                    Button::new("Save")
                        .variant(ButtonVariant::Submit)
                        .control_size(ControlSize::Regular)
                        .on_press(move |s: &mut S| save_rename(s, save_id.clone(), hooks))
                        .build(kit),
                ),
            )
            .child(
                el().key("prof-rename-cancel").child(
                    Button::new("Cancel")
                        .variant(ButtonVariant::Ghost)
                        .control_size(ControlSize::Regular)
                        .on_press(move |s: &mut S| write(s).renaming_id = None)
                        .build(kit),
                ),
            )
    } else if is_deleting {
        let del_id = id.clone();
        row()
            .w_full()
            .gap(10.0)
            .center_y()
            .child(
                text(format!(
                    "Delete \"{}\" and all of its mods?",
                    item.profile.name
                ))
                .font(type_::LABEL)
                .color(p.danger)
                .grow(1.0),
            )
            .child(
                el().key("prof-del-keep").child(
                    Button::new("Keep")
                        .variant(ButtonVariant::Outline)
                        .control_size(ControlSize::Regular)
                        .on_press(move |s: &mut S| write(s).deleting_id = None)
                        .build(kit),
                ),
            )
            .child(
                el().key("prof-del-yes").child(
                    Button::new("Delete")
                        .variant(ButtonVariant::Danger)
                        .control_size(ControlSize::Regular)
                        .on_press(move |s: &mut S| confirm_delete(s, del_id.clone(), hooks))
                        .build(kit),
                ),
            )
    } else {
        profile_normal_row(item, is_active, locked, p, kit, hooks)
    };

    el().key(format!("profile-row-{id}"))
        .w_full()
        .padding(14.0)
        .radius(radius::MD)
        .fill(if is_active {
            p.surface_raised
        } else {
            p.surface
        })
        .border_sides(
            [1.0, 1.0, 1.0, if is_active { 3.0 } else { 1.0 }],
            if is_active { p.accent } else { p.border },
        )
        .child(row_el)
}
