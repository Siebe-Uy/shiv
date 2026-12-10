//! Atomic persisted UI preferences (`theme`, `mode`, `lang`) for the Rune frontend.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use shiv_app::runtime::SerialWriter;
use shiv_core::settings::{self, AppSettings};

use crate::i18n::LangPref;
use crate::theme::{ColorMode, FontChoice, ThemeId};

const MAX_PREFS_BYTES: u64 = 4096;
const PREFS_FILE: &str = "rune-ui.prefs";
static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

fn parse_bool(raw: &str) -> bool {
    matches!(
        raw.trim().to_ascii_lowercase().as_str(),
        "1" | "true" | "yes" | "on"
    )
}

/// Persisted Rune-only visual and localization preferences for `shiv-rune`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct UiPrefs {
    pub(crate) theme: ThemeId,
    pub(crate) mode: ColorMode,
    pub(crate) font: FontChoice,
    pub(crate) lang: LangPref,
    pub(crate) sidebar_collapsed: bool,
    pub(crate) browse_list_view: bool,
}

impl UiPrefs {
    pub(crate) fn encode(self) -> String {
        format!(
            "theme={}\nmode={}\nfont={}\nlang={}\nsidebar_collapsed={}\nbrowse_list_view={}\n",
            self.theme.id(),
            self.mode.id(),
            self.font.id(),
            self.lang.encode_id(),
            u8::from(self.sidebar_collapsed),
            u8::from(self.browse_list_view),
        )
    }

    pub(crate) fn decode(raw: &str) -> Self {
        let mut out = Self::default();
        for line in raw.lines() {
            let Some((k, v)) = line.split_once('=') else {
                continue;
            };
            match k.trim() {
                "theme" => out.theme = ThemeId::from_id(v),
                "mode" => out.mode = ColorMode::from_id(v),
                "font" => out.font = FontChoice::from_id(v),
                "lang" => out.lang = LangPref::decode_id(v),
                "sidebar_collapsed" => out.sidebar_collapsed = parse_bool(v),
                "browse_list_view" => out.browse_list_view = parse_bool(v),
                _ => {}
            }
        }
        out
    }
}

/// Coalesced off-thread saver for [`AppSettings`] (`settings.json`).
pub(crate) struct AppSettingsSaver {
    enabled: bool,
    writer: SerialWriter,
}

impl AppSettingsSaver {
    pub(crate) fn new(enabled: bool) -> Self {
        Self {
            enabled,
            writer: SerialWriter::new(),
        }
    }

    pub(crate) fn schedule_save(&self, app_settings: AppSettings) {
        if !self.enabled {
            return;
        }
        self.writer.spawn_save(
            "shiv-rune-settings",
            move || settings::save(&app_settings).map_err(|e| e.to_string()),
            |_| {},
        );
    }
}

/// Default config path (`<settings>/shiv/rune-ui.prefs`).
pub(crate) fn default_path() -> Option<PathBuf> {
    shiv_core::settings_dir().map(|dir| dir.join(PREFS_FILE))
}

/// Worker body: loads preferences from `path`, falling back to defaults when missing or invalid.
pub(crate) fn load_from(path: &Path) -> UiPrefs {
    let Ok(meta) = fs::metadata(path) else {
        return UiPrefs::default();
    };
    if !meta.is_file() || meta.len() > MAX_PREFS_BYTES {
        return UiPrefs::default();
    }
    fs::read_to_string(path).map_or_else(|_| UiPrefs::default(), |s| UiPrefs::decode(&s))
}

/// Worker body: writes preferences atomically via a temporary sibling file.
fn write_prefs_atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let tmp = path.with_file_name(format!(
        ".rune-ui.{}-{}.tmp",
        std::process::id(),
        TEMP_SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    let written = (|| -> std::io::Result<()> {
        let mut file = fs::File::create(&tmp)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        Ok(())
    })();
    if let Err(err) = written {
        let _ = fs::remove_file(&tmp);
        return Err(err.to_string());
    }
    if let Err(err) = fs::rename(&tmp, path) {
        let _ = fs::remove_file(&tmp);
        return Err(err.to_string());
    }
    Ok(())
}

/// Coalesced off-thread saver for [`UiPrefs`].
pub(crate) struct PrefsSaver {
    path: Option<PathBuf>,
    writer: SerialWriter,
}

impl PrefsSaver {
    pub(crate) fn new(path: Option<PathBuf>) -> Self {
        Self {
            path,
            writer: SerialWriter::new(),
        }
    }

    pub(crate) fn schedule_save(&self, prefs: UiPrefs) {
        let Some(path) = self.path.clone() else {
            return;
        };
        let encoded = prefs.encode();
        self.writer.spawn_save(
            "shiv-rune-prefs",
            move || write_prefs_atomic(&path, encoded.as_bytes()),
            |_| {},
        );
    }
}
