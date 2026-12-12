//! Background worker actions for Config (`Autoexec.cfg` read/save/copy and Steam `Launch Options` sync).

#[cfg(not(target_arch = "wasm32"))]
use arboard::Clipboard;
use shiv_app::game_locator::locate_game;
use shiv_app::runtime::spawn_worker;
use shiv_core::autoexec::{self, AutoexecData, AutoexecStatus};
use shiv_core::launch_options::{self, LaunchOptionsStatus};

use super::Hooks;
use crate::i18n;
use crate::ui_kit::Tone;

struct AutoexecReadBundle {
    data: AutoexecData,
    status: AutoexecStatus,
}

pub(crate) fn reload_autoexec<S: 'static>(s: &mut S, force: bool, hooks: Hooks<S>) {
    let Some(handle) = (hooks.handle_of)(s) else {
        return;
    };
    let write = hooks.write;
    let st = write(s);
    if st.autoexec.loading || (!force && st.autoexec.loaded) {
        return;
    }
    st.autoexec.loading = true;

    spawn_worker(
        "shiv-rune-autoexec-read",
        || -> Result<Option<AutoexecReadBundle>, String> {
            let Ok(paths) = locate_game() else {
                return Ok(None);
            };
            let (data, status) = autoexec::read(&paths).map_err(|e| e.to_string())?;
            Ok(Some(AutoexecReadBundle { data, status }))
        },
        move |res| {
            handle.update(move |app, _| {
                let ax = &mut write(app).autoexec;
                ax.loading = false;
                ax.loaded = true;
                match res {
                    Ok(Ok(Some(bundle))) => {
                        ax.game_path_found = true;
                        ax.manual_commands = autoexec::manual_commands(&bundle.data);
                        ax.commands = bundle.data.commands;
                        ax.status = Some(bundle.status);
                        ax.has_unsaved = false;
                    }
                    Ok(Ok(None)) => {
                        ax.game_path_found = false;
                        ax.status = None;
                    }
                    Ok(Err(err)) | Err(err) => {
                        ax.banner = Some((Tone::Danger, i18n::autoexec_save_error(&err)));
                    }
                }
            });
        },
    );
}

pub(crate) fn save_autoexec<S: 'static>(s: &mut S, hooks: Hooks<S>) {
    let Some(handle) = (hooks.handle_of)(s) else {
        return;
    };
    let write = hooks.write;
    let st = write(s);
    if st.autoexec.saving || !st.autoexec.game_path_found {
        return;
    }
    let commands = st.autoexec.commands.clone();
    st.autoexec.saving = true;
    st.autoexec.banner = None;

    spawn_worker(
        "shiv-rune-autoexec-save",
        move || -> Result<AutoexecReadBundle, String> {
            let paths = locate_game().map_err(|e| e.to_string())?;
            let (data, status) =
                autoexec::save_commands(&paths, &commands).map_err(|e| e.to_string())?;
            Ok(AutoexecReadBundle { data, status })
        },
        move |res| {
            handle.update(move |app, _| {
                let ax = &mut write(app).autoexec;
                ax.saving = false;
                match res {
                    Ok(Ok(bundle)) => {
                        ax.game_path_found = true;
                        ax.manual_commands = autoexec::manual_commands(&bundle.data);
                        ax.commands = bundle.data.commands;
                        ax.status = Some(bundle.status);
                        ax.has_unsaved = false;
                        ax.banner = Some((Tone::Ok, i18n::autoexec_saved().into()));
                    }
                    Ok(Err(err)) | Err(err) => {
                        ax.banner = Some((Tone::Danger, i18n::autoexec_save_error(&err)));
                    }
                }
            });
        },
    );
}

pub(crate) fn copy_autoexec<S: 'static>(s: &mut S, hooks: Hooks<S>) {
    #[cfg(target_arch = "wasm32")]
    {
        let _ = (s, hooks);
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let Some(handle) = (hooks.handle_of)(s) else {
            return;
        };
        let write = hooks.write;
        let st = write(s);
        if st.autoexec.copy_busy {
            return;
        }
        let text = st.autoexec.all_commands_text();
        if text.is_empty() {
            return;
        }
        st.autoexec.copy_busy = true;

        spawn_worker(
            "shiv-rune-autoexec-copy",
            move || -> Result<(), String> {
                let mut board = Clipboard::new().map_err(|e| e.to_string())?;
                board.set_text(text).map_err(|e| e.to_string())
            },
            move |res| {
                handle.update(move |app, tx| {
                    let ax = &mut write(app).autoexec;
                    ax.copy_busy = false;
                    match res {
                        Ok(Ok(())) => ax.set_copied(tx),
                        Ok(Err(err)) | Err(err) => {
                            ax.banner = Some((Tone::Danger, err));
                        }
                    }
                });
            },
        );
    }
}

pub(crate) fn reload_launch_options<S: 'static>(s: &mut S, force: bool, hooks: Hooks<S>) {
    let Some(handle) = (hooks.handle_of)(s) else {
        return;
    };
    let account_id = (hooks.account_override)(s);
    let write = hooks.write;
    let st = write(s);
    if st.launch_opts.loading || (!force && st.launch_opts.loaded) {
        return;
    }
    st.launch_opts.loading = true;

    spawn_worker(
        "shiv-rune-launch-opts-read",
        move || -> LaunchOptionsStatus { launch_options::status(account_id) },
        move |res| {
            handle.update(move |app, _| {
                let lo = &mut write(app).launch_opts;
                lo.loading = false;
                lo.loaded = true;
                if let Ok(status) = res {
                    lo.status = Some(status);
                }
            });
        },
    );
}

pub(crate) fn save_launch_options<S: 'static>(s: &mut S, hooks: Hooks<S>) {
    let write = hooks.write;
    let st = write(s);
    if st.launch_opts.saving || !st.launch_opts.is_dirty() {
        return;
    }
    let draft = st.launch_opts.draft_options.text.clone();
    st.launch_opts.saved_options.clone_from(&draft);
    st.launch_opts.managed = true;
    st.launch_opts.banner = Some((Tone::Ok, i18n::launch_options_saved().into()));
    (hooks.save_launch_options)(s, draft, true);
    reload_launch_options(s, true, hooks);
}

pub(crate) fn write_launch_options_now<S: 'static>(s: &mut S, hooks: Hooks<S>) {
    let Some(handle) = (hooks.handle_of)(s) else {
        return;
    };
    let account_id = (hooks.account_override)(s);
    let write = hooks.write;
    let desired = {
        let st = write(s);
        if st.launch_opts.syncing {
            return;
        }
        if st.launch_opts.is_dirty() {
            let draft = st.launch_opts.draft_options.text.clone();
            st.launch_opts.saved_options.clone_from(&draft);
            st.launch_opts.managed = true;
            Some(draft)
        } else {
            None
        }
    };
    let desired = if let Some(draft) = desired {
        (hooks.save_launch_options)(s, draft.clone(), true);
        draft
    } else {
        write(s).launch_opts.saved_options.clone()
    };
    write(s).launch_opts.syncing = true;
    write(s).launch_opts.banner = None;

    spawn_worker(
        "shiv-rune-launch-opts-write",
        move || -> Result<LaunchOptionsStatus, String> {
            launch_options::write(&desired, account_id).map_err(|e| e.to_string())?;
            Ok(launch_options::status(account_id))
        },
        move |res| {
            handle.update(move |app, _| {
                let lo = &mut write(app).launch_opts;
                lo.syncing = false;
                lo.loaded = true;
                match res {
                    Ok(Ok(status)) => {
                        lo.status = Some(status);
                        lo.banner = Some((Tone::Ok, i18n::launch_options_written().into()));
                    }
                    Ok(Err(err)) | Err(err) => {
                        lo.banner = Some((Tone::Danger, err));
                    }
                }
            });
        },
    );
}
