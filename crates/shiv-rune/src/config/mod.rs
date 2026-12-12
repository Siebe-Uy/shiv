//! Unified Config screen state and hooks: `Gameinfo.gi`, `Autoexec.cfg`, and `Launch Options`.

mod autoexec_view;
mod launch_options_view;
mod view;
pub(crate) mod worker;

use rune::time::Instant;
use std::time::Duration;

use rune::{AppHandle, TextEdit, Tx};
use shiv_core::autoexec::AutoexecStatus;
use shiv_core::launch_options::LaunchOptionsStatus;
use shiv_core::settings::AppSettings;

use crate::ui_kit::Tone;

pub(crate) use view::{dialog_view, view};
pub(crate) use worker::{reload_autoexec, reload_launch_options};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum ConfigTab {
    #[default]
    Gameinfo,
    Autoexec,
    LaunchOptions,
}

#[derive(Default)]
#[allow(
    clippy::struct_excessive_bools,
    reason = "orthogonal autoexec load/save/unsaved/modal flags match the UI state directly"
)]
pub(crate) struct AutoexecState {
    pub(crate) search: TextEdit,
    pub(crate) custom_command: TextEdit,
    pub(crate) commands: Vec<String>,
    pub(crate) manual_commands: Vec<String>,
    pub(crate) status: Option<AutoexecStatus>,
    pub(crate) loaded: bool,
    pub(crate) game_path_found: bool,
    pub(crate) has_unsaved: bool,
    pub(crate) loading: bool,
    pub(crate) saving: bool,
    pub(crate) copy_busy: bool,
    pub(crate) banner: Option<(Tone, String)>,
    pub(crate) copied_until: Option<Instant>,
    pub(crate) clear_confirm_open: bool,
}

impl AutoexecState {
    pub(crate) fn is_copied(&self) -> bool {
        self.copied_until.is_some_and(|t| Instant::now() < t)
    }

    pub(crate) fn set_copied(&mut self, tx: &mut Tx) {
        let wait = Duration::from_secs(2);
        self.copied_until = Some(Instant::now() + wait);
        tx.wake_after(wait);
    }

    pub(crate) fn poll_flash(&mut self, now: Instant, tx: &mut Tx) -> bool {
        let Some(until) = self.copied_until else {
            return false;
        };
        if now >= until {
            self.copied_until = None;
            true
        } else {
            tx.wake_after(until.saturating_duration_since(now));
            false
        }
    }

    pub(crate) fn command_present(&self, cmd: &str) -> bool {
        let trimmed = cmd.trim();
        !trimmed.is_empty()
            && (self.commands.iter().any(|c| c == trimmed)
                || self.manual_commands.iter().any(|c| c == trimmed))
    }

    pub(crate) fn add_command(&mut self, raw: &str) -> bool {
        let trimmed = raw.trim();
        if trimmed.is_empty() || self.command_present(trimmed) {
            return false;
        }
        self.commands.push(trimmed.to_owned());
        self.has_unsaved = true;
        true
    }

    pub(crate) fn remove_command(&mut self, idx: usize) {
        if idx < self.commands.len() {
            self.commands.remove(idx);
            self.has_unsaved = true;
        }
    }

    pub(crate) fn clear_commands(&mut self) {
        if !self.commands.is_empty() {
            self.commands.clear();
            self.has_unsaved = true;
        }
        self.clear_confirm_open = false;
    }

    pub(crate) fn all_commands_text(&self) -> String {
        let mut all = self.commands.clone();
        all.extend(self.manual_commands.iter().cloned());
        all.join("\n")
    }
}

#[derive(Default)]
#[allow(
    clippy::struct_excessive_bools,
    reason = "orthogonal launch-options persistence/loading/sync flags match the UI card"
)]
pub(crate) struct LaunchOptsState {
    pub(crate) saved_options: String,
    pub(crate) managed: bool,
    pub(crate) draft_options: TextEdit,
    pub(crate) status: Option<LaunchOptionsStatus>,
    pub(crate) loaded: bool,
    pub(crate) loading: bool,
    pub(crate) saving: bool,
    pub(crate) syncing: bool,
    pub(crate) banner: Option<(Tone, String)>,
}

impl LaunchOptsState {
    pub(crate) fn hydrate(&mut self, settings: &AppSettings) {
        self.saved_options
            .clone_from(&settings.steam_launch_options);
        self.managed = settings.steam_launch_options_managed;
        self.draft_options = TextEdit::new(&settings.steam_launch_options);
    }

    pub(crate) fn is_dirty(&self) -> bool {
        self.draft_options.text != self.saved_options
    }

    pub(crate) fn has_exec_autoexec(&self) -> bool {
        let lower = self.draft_options.text.to_ascii_lowercase();
        lower.contains("+exec autoexec")
    }

    pub(crate) fn append_exec_autoexec(&mut self) {
        if self.has_exec_autoexec() {
            return;
        }
        let current = self.draft_options.text.trim_end();
        let next = if current.is_empty() {
            "+exec autoexec".to_owned()
        } else {
            format!("{current} +exec autoexec")
        };
        self.draft_options = TextEdit::new(&next);
    }
}

#[derive(Default)]
pub(crate) struct ConfigState {
    pub(crate) tab: ConfigTab,
    pub(crate) autoexec: AutoexecState,
    pub(crate) launch_opts: LaunchOptsState,
}

impl ConfigState {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    pub(crate) fn hydrate_from_settings(&mut self, settings: &AppSettings) {
        self.launch_opts.hydrate(settings);
    }

    pub(crate) fn has_modal(&self) -> bool {
        self.tab == ConfigTab::Autoexec && self.autoexec.clear_confirm_open
    }

    pub(crate) fn poll_flash(&mut self, now: Instant, tx: &mut Tx) -> bool {
        self.autoexec.poll_flash(now, tx)
    }
}

/// Host hooks wiring Config screen tabs (`Autoexec.cfg` and `Launch Options`) to [`State`].
pub(crate) struct Hooks<S: 'static> {
    pub(crate) write: fn(&mut S) -> &mut ConfigState,
    pub(crate) handle_of: fn(&S) -> Option<AppHandle<S>>,
    pub(crate) account_override: fn(&S) -> Option<u32>,
    pub(crate) save_launch_options: fn(&mut S, String, bool),
}

impl<S: 'static> Clone for Hooks<S> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<S: 'static> Copy for Hooks<S> {}
