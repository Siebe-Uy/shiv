//! Screen hook bundles and window-level key/focus handlers for [`State`].

use std::sync::Arc;
use std::sync::atomic::Ordering;

use rune::{Key, TextEdit, Tx};
use shiv_app::runtime::{open_system_link, spawn_open_link};
use shiv_core::activity::ActivityKind;

use crate::probe::ActiveProbe;
use crate::settings::theme_picker::{NavDir as ThemeNavDir, ThemePickerEvent};
use crate::{
    Screen, State, activity, browse, clipboard, complock, config, conflict, crosshair, i18n,
    installed, launch, performance, profiles, repair,
};

pub(crate) fn browse_hooks() -> browse::Hooks<State> {
    browse::Hooks {
        read: |s| &s.browse,
        write: |s| &mut s.browse,
        read_tabs: |s| &s.browse.detail_tabs,
        write_tabs: |s| &mut s.browse.detail_tabs,
        edit: |s| &mut s.browse.search,
        edit_hero_search: |s| &mut s.browse.hero_search,
        edit_category_search: |s| &mut s.browse.category_search,
        write_activity: |s| &mut s.activity,
        write_conflict: |s| &mut s.conflict,
        handle_of: |s| s.handle.clone(),
        api_url: |s| s.api_url.clone(),
        retry: State::retry_load,
        select_source: State::set_browse_source,
        toggle_nsfw: State::set_browse_nsfw,
        toggle_favorite: State::toggle_browse_favorite,
        set_view_mode: State::set_browse_view_mode,
        on_installed_changed: State::on_mods_changed,
        review_source_update: State::open_source_update_review,
        dismiss_source_update_banner: State::dismiss_source_update_banner,
        close_detail: State::close_browse_detail,
        open_complock: |s| s.set_screen(Screen::CompLock),
        open_builder: State::open_builder,
        update_mod: State::update_installed_mod,
    }
}

pub(crate) fn installed_hooks() -> installed::Hooks<State> {
    installed::Hooks {
        read: |s| &s.installed,
        write: |s| &mut s.installed,
        read_browse: |s| &s.browse,
        set_view_mode: State::set_browse_view_mode,
        write_activity: |s| &mut s.activity,
        write_conflict: |s| &mut s.conflict,
        handle_of: |s| s.handle.clone(),
        pack_store: |s| Arc::clone(&s.pack_store),
        catalog_snapshot: |s| s.browse.mods_arc(),
        open_browse_mod: |s, id| s.open_browse_mod_from(id, browse::DetailOrigin::Installed),
        open_local_detail: State::open_installed_detail,
        open_gb_link: |_, audio, id| {
            let segment = if audio { "sounds" } else { "mods" };
            let url = format!("https://gamebanana.com/{segment}/{id}");
            spawn_open_link("shiv-gb-link", url, Arc::new(open_system_link), |_| {});
        },
        open_repair: |s| s.set_screen(Screen::Repair),
        refresh_pack: State::refresh_complock_pack,
        update_browse_mod: State::update_installed_mod,
        open_builder: State::open_builder,
        on_mods_changed: State::on_mods_changed,
    }
}

pub(crate) fn complock_hooks() -> complock::Hooks<State> {
    complock::Hooks {
        write: |s| &mut s.complock,
        refresh_pack: |s| s.refresh_complock_pack(true),
        open_settings: |s| s.set_screen(Screen::Settings),
        open_builder: State::open_builder,
        restore_builder: State::open_builder_restore_modal,
        save_ui_prefs: State::save_complock_ui_prefs,
    }
}

pub(crate) fn perf_hooks() -> performance::Hooks<State> {
    performance::Hooks {
        read: |s| &s.perf,
        write: |s| &mut s.perf,
        write_activity: |s| &mut s.activity,
        write_conflict: |s| &mut s.conflict,
        handle_of: |s| s.handle.clone(),
        pack_store: |s| Arc::clone(&s.pack_store),
        on_installed_changed: State::on_mods_changed,
    }
}

pub(crate) fn config_hooks() -> config::Hooks<State> {
    config::Hooks {
        write: |s| &mut s.config,
        handle_of: |s| s.handle.clone(),
        account_override: |s| {
            let detected = s.settings_ui.steam_accounts.first().map(|a| a.account_id);
            s.app_settings.resolved_account_id(detected)
        },
        save_launch_options: State::set_steam_launch_options,
    }
}

pub(crate) fn crosshair_hooks() -> crosshair::Hooks<State> {
    crosshair::Hooks {
        write: |s| &mut s.crosshair,
        handle_of: |s| s.handle.clone(),
        account_override: |s| {
            let detected = s.settings_ui.steam_accounts.first().map(|a| a.account_id);
            s.app_settings.resolved_account_id(detected)
        },
        on_applied: State::on_mods_changed,
        toggle_always_on_top: State::toggle_always_on_top,
    }
}

pub(crate) fn repair_hooks() -> repair::Hooks<State> {
    repair::Hooks {
        write: |s| &mut s.repair,
        handle_of: |s| s.handle.clone(),
        set_auto_fix: State::set_auto_fix_mods,
        on_repair_changed: |s, summary, pkgs| {
            let detail = if pkgs.is_empty() {
                summary
            } else {
                format!("{summary} ({})", pkgs.join(", "))
            };
            s.activity.record_entry(
                ActivityKind::Repaired,
                i18n::repair_overlay_title(),
                detail,
                None,
                None,
                Some(i18n::repair_overlay_source().into()),
                Some("repair".into()),
                None,
            );
            s.on_mods_changed();
        },
        on_scan_updated: |s| {
            s.installed.set_health_map(s.repair.health_map());
            s.launch.fixable_mods = s.repair.safe_fixable_count();
        },
        open_installed: |s| s.set_screen(Screen::Installed),
    }
}

pub(crate) fn profiles_hooks() -> profiles::Hooks<State> {
    profiles::Hooks {
        write: |s| &mut s.profiles,
        handle_of: |s| s.handle.clone(),
        api_url: |s| s.api_url.clone(),
        catalog_snapshot: |s| s.browse.mods_arc(),
        on_switched: State::on_profiles_switched,
        open_profiles_screen: |s| s.set_screen(Screen::Profiles),
        open_installed_screen: |s| s.set_screen(Screen::Installed),
    }
}

pub(crate) fn launch_hooks() -> launch::Hooks<State> {
    launch::Hooks {
        write: |s| &mut s.launch,
        handle_of: |s| s.handle.clone(),
        auto_fix_enabled: |s| s.app_settings.auto_fix_mods,
        close_on_launch: |s| s.app_settings.close_on_launch,
        open_repair: |s| s.set_screen(Screen::Repair),
        on_repair_finished: |s| {
            s.repair.invalidate_signature();
            repair::scan_if_needed(s, true, repair_hooks());
        },
        on_game_toggled: |s| {
            s.complock.set_game_running(s.launch.is_running());
            s.sync_discord_rpc();
            launch::check_health(s, true, launch_hooks());
        },
        use_condebug: |s| s.app_settings.discord_rpc.enabled,
        steam_launch_options: |s| {
            let detected = s.settings_ui.steam_accounts.first().map(|a| a.account_id);
            (
                s.app_settings.steam_launch_options.clone(),
                s.app_settings.steam_launch_options_managed,
                s.app_settings.resolved_account_id(detected),
            )
        },
    }
}

pub(crate) fn activity_hooks() -> activity::Hooks<State> {
    activity::Hooks {
        write: |s| &mut s.activity,
        cancel_transfer: State::cancel_transfer,
        retry_transfer: State::retry_transfer,
    }
}

pub(crate) fn conflict_hooks() -> conflict::Hooks<State> {
    conflict::Hooks {
        write: |s| &mut s.conflict,
        handle_of: |s| s.handle.clone(),
        on_resolved: State::on_mods_changed,
    }
}

fn handle_theme_picker_key(st: &mut State, ev: &rune::KeyEvent, tx: &mut Tx) -> bool {
    let no_mod = !(ev.mods.shift || ev.mods.ctrl || ev.mods.alt || ev.mods.cmd);
    if !no_mod {
        return false;
    }
    let dir = match ev.key {
        Key::Down => Some(ThemeNavDir::Next),
        Key::Up => Some(ThemeNavDir::Prev),
        Key::Home if st.settings_ui.theme_picker.query_empty() => Some(ThemeNavDir::First),
        Key::End if st.settings_ui.theme_picker.query_empty() => Some(ThemeNavDir::Last),
        _ => None,
    };
    if let Some(nav) = dir {
        let _ = st.dispatch_theme_picker(ThemePickerEvent::KeyboardNav(nav), tx);
        return true;
    }
    if ev.key == Key::Enter {
        if let Some(theme) = st.settings_ui.theme_picker.active_theme() {
            let _ = st.dispatch_theme_picker(ThemePickerEvent::Committed(theme), tx);
        }
        return true;
    }
    false
}

fn handle_download_picker_key(
    picker: &browse::DownloadPickerModal,
    ev: &rune::KeyEvent,
    tx: &mut Tx,
) -> bool {
    const PICKER_KEY_STEP: f32 = 48.0;
    if tx.text_focused() || ev.mods.cmd || ev.mods.ctrl || ev.mods.alt || ev.mods.shift {
        return false;
    }
    let cur = f32::from_bits(picker.scroll_y_bits.load(Ordering::Relaxed));
    let max = f32::from_bits(picker.max_scroll_bits.load(Ordering::Relaxed));
    match ev.key {
        Key::Down => {
            let raw = cur + PICKER_KEY_STEP;
            let next = if max > 0.0 { raw.min(max) } else { raw };
            picker
                .scroll_y_bits
                .store(next.to_bits(), Ordering::Relaxed);
            tx.scroll_to_y("download-picker-scroll", next);
            true
        }
        Key::Up => {
            let next = (cur - PICKER_KEY_STEP).max(0.0);
            picker
                .scroll_y_bits
                .store(next.to_bits(), Ordering::Relaxed);
            tx.scroll_to_y("download-picker-scroll", next);
            true
        }
        Key::PageDown => {
            tx.scroll_page("download-picker-scroll", 1);
            true
        }
        Key::PageUp => {
            tx.scroll_page("download-picker-scroll", -1);
            true
        }
        Key::Home => {
            picker
                .scroll_y_bits
                .store(0.0_f32.to_bits(), Ordering::Relaxed);
            tx.scroll_to_y("download-picker-scroll", 0.0);
            true
        }
        Key::End => {
            if max > 0.0 {
                picker.scroll_y_bits.store(max.to_bits(), Ordering::Relaxed);
            }
            tx.scroll_to_bottom_instant("download-picker-scroll");
            true
        }
        _ => false,
    }
}

pub(crate) fn on_key_capture_event(st: &mut State, ev: &rune::KeyEvent, tx: &mut Tx) -> bool {
    if ev.key == Key::Escape {
        if let Some(modal) = st.pending_builder_upload.as_ref() {
            if !modal.busy {
                st.cancel_builder_upload();
            }
            return true;
        }
        if st.settings_ui.active_source_update.is_some() {
            if !st.settings_ui.add_source_busy {
                st.settings_ui.active_source_update = None;
            }
            return true;
        }
        if st.browse.has_modal() {
            st.browse.close_modal();
            return true;
        }
        if st.settings_ui.theme_picker.is_open() {
            if st.settings_ui.theme_picker.query_empty() {
                let _ = st.dispatch_theme_picker(ThemePickerEvent::Closed, tx);
            } else {
                st.theme_picker_clear_query(tx);
            }
            return true;
        }
        if st.settings_ui.open_popover.is_some() {
            st.close_settings_popover();
            return true;
        }
        if st.screen == Screen::Settings && !st.settings_ui.search.text.is_empty() {
            st.settings_ui.search = TextEdit::new("");
            return true;
        }
        if st.browse.open_menu.is_some() {
            st.browse.close_menus();
            return true;
        }
        if st.launch.overlay.is_menu() {
            st.launch.overlay.close_menu();
            return true;
        }
        if st.profiles.picker_open || st.profiles.has_modal() {
            st.profiles.close_modals();
            return true;
        }
        if st.repair.confirm.is_some() {
            st.repair.confirm = None;
            return true;
        }
        if st.config.has_modal() {
            st.config.autoexec.clear_confirm_open = false;
            return true;
        }
        if st.installed.close_active_modal() {
            return true;
        }
        if !tx.text_focused() && st.screen == Screen::Browse && st.browse.selected_id.is_some() {
            st.close_browse_detail();
            return true;
        }
    }
    if st.settings_ui.theme_picker.is_open() && handle_theme_picker_key(st, ev, tx) {
        return true;
    }
    if let Some(picker) = st.browse.download_picker()
        && handle_download_picker_key(picker, ev, tx)
    {
        return true;
    }
    if !tx.text_focused()
        && !st.boot.is_sample()
        && !st.has_active_modal()
        && ev.is_command('v')
        && !ev.mods.shift
        && !ev.mods.alt
    {
        let handle = st.handle.clone();
        clipboard::trigger_paste(
            st,
            |s| &mut s.clipboard,
            handle,
            State::open_clipboard_target,
        );
        return true;
    }
    false
}

pub(crate) fn on_window_focus(st: &mut State, focused: bool, tx: &mut Tx) {
    st.window_focused = focused;
    if st.boot.is_sample() {
        return;
    }
    st.complock.set_window_focused(focused);
    if !focused {
        return;
    }
    tx.request_poll();
    #[cfg(target_os = "linux")]
    st.refresh_omarchy_theme();
    if st.boot.is_live() && matches!(st.probe, ActiveProbe::None) {
        st.refresh_complock_pack(false);
        if matches!(st.screen, Screen::CompLock | Screen::Performance) {
            performance::refresh_disk_state(st, false, perf_hooks());
        } else if st.screen == Screen::Installed {
            installed::reload(st, false, installed_hooks());
        }
        if st.app_settings.discord_rpc.enabled && !st.launch.is_running() {
            launch::check_health(st, false, launch_hooks());
        }
    }
}
