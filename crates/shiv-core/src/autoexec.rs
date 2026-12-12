//! Deadlock `game/citadel/cfg/autoexec.cfg` parser, writer, and curated command library.

use std::collections::HashSet;
use std::fs;
use std::io;
use std::path::PathBuf;

use crate::fs_util;
use crate::game::GamePaths;

/// Section markers preserved across managed edits (compatible with DMM/Grimoire files).
pub const CROSSHAIR_START: &str = "// === CROSSHAIR SETTINGS (Mod Manager) ===";
pub const CROSSHAIR_END: &str = "// === END CROSSHAIR ===";
pub const COMMANDS_START: &str = "// === AUTOEXEC COMMANDS (Mod Manager) ===";
pub const COMMANDS_END: &str = "// === END COMMANDS ===";

const MAX_AUTOEXEC_BYTES: usize = 512 * 1024;

/// Parsed sections of `autoexec.cfg`, preserving user content around managed blocks.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AutoexecData {
    pub header: String,
    pub crosshair: Option<String>,
    pub commands: Vec<String>,
    pub other: String,
}

/// On-disk status of `game/citadel/cfg/autoexec.cfg`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AutoexecStatus {
    pub exists: bool,
    pub path: PathBuf,
    pub has_crosshair_settings: bool,
}

/// Category of curated autoexec presets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PresetCategoryId {
    Performance,
    Network,
    Hud,
    Minimap,
    Matchmaking,
    Mouse,
}

impl PresetCategoryId {
    pub const ALL: [Self; 6] = [
        Self::Performance,
        Self::Network,
        Self::Hud,
        Self::Minimap,
        Self::Matchmaking,
        Self::Mouse,
    ];
}

/// One curated Deadlock console command preset.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PresetCommand {
    pub id: &'static str,
    pub category: PresetCategoryId,
    pub command: &'static str,
}

/// All 22 curated Deadlock autoexec presets ported from Grimoire.
pub const PRESET_COMMANDS: &[PresetCommand] = &[
    PresetCommand {
        id: "uncapFps",
        category: PresetCategoryId::Performance,
        command: "fps_max 0",
    },
    PresetCommand {
        id: "capFps144",
        category: PresetCategoryId::Performance,
        command: "fps_max 144",
    },
    PresetCommand {
        id: "capFps240",
        category: PresetCategoryId::Performance,
        command: "fps_max 240",
    },
    PresetCommand {
        id: "lowLatencyNvidia",
        category: PresetCategoryId::Performance,
        command: "r_low_latency 2",
    },
    PresetCommand {
        id: "engineLowLatency",
        category: PresetCategoryId::Performance,
        command: "engine_low_latency_sleep_after_client_tick true",
    },
    PresetCommand {
        id: "maxNetworkRate",
        category: PresetCategoryId::Network,
        command: "rate 1000000",
    },
    PresetCommand {
        id: "newHealthBars",
        category: PresetCategoryId::Hud,
        command: "citadel_unit_status_use_new true",
    },
    PresetCommand {
        id: "hideHud",
        category: PresetCategoryId::Hud,
        command: "citadel_hud_visible false",
    },
    PresetCommand {
        id: "showHud",
        category: PresetCategoryId::Hud,
        command: "citadel_hud_visible true",
    },
    PresetCommand {
        id: "disablePostMatchSurvey",
        category: PresetCategoryId::Hud,
        command: "deadlock_post_match_survey_disabled true",
    },
    PresetCommand {
        id: "offscreenDamageIndicator",
        category: PresetCategoryId::Hud,
        command: "citadel_damage_offscreen_indicator_disabled false",
    },
    PresetCommand {
        id: "fasterMinimap",
        category: PresetCategoryId::Minimap,
        command: "minimap_update_rate_hz 60",
    },
    PresetCommand {
        id: "largerClickRadius",
        category: PresetCategoryId::Minimap,
        command: "citadel_minimap_unit_click_radius 200",
    },
    PresetCommand {
        id: "largerPlayerIcons",
        category: PresetCategoryId::Minimap,
        command: "citadel_minimap_player_width 6.5",
    },
    PresetCommand {
        id: "largerLocalPlayerIcon",
        category: PresetCategoryId::Minimap,
        command: "citadel_minimap_local_player_width 10.0",
    },
    PresetCommand {
        id: "thickerZiplines",
        category: PresetCategoryId::Minimap,
        command: "citadel_minimap_zip_line_thickness 2",
    },
    PresetCommand {
        id: "soloQueueOnly",
        category: PresetCategoryId::Matchmaking,
        command: "mm_prefer_solo_only 1",
    },
    PresetCommand {
        id: "naRegion",
        category: PresetCategoryId::Matchmaking,
        command: "citadel_region_override 0",
    },
    PresetCommand {
        id: "euRegion",
        category: PresetCategoryId::Matchmaking,
        command: "citadel_region_override 1",
    },
    PresetCommand {
        id: "asiaRegion",
        category: PresetCategoryId::Matchmaking,
        command: "citadel_region_override 2",
    },
    PresetCommand {
        id: "autoRegion",
        category: PresetCategoryId::Matchmaking,
        command: "citadel_region_override -1",
    },
    PresetCommand {
        id: "adsSensitivity",
        category: PresetCategoryId::Mouse,
        command: "zoom_sensitivity_ratio 0.818933027098955175",
    },
];

/// Expected `game/citadel/cfg/autoexec.cfg` path inside a Deadlock install.
#[must_use]
pub fn autoexec_path(paths: &GamePaths) -> PathBuf {
    paths.autoexec.clone()
}

/// Strip a `//` comment that starts a line or follows ASCII whitespace,
/// keeping `//` inside tokens (such as URLs in `echo`) intact.
#[must_use]
pub fn executable_line(line: &str) -> &str {
    let bytes = line.as_bytes();
    for i in 0..bytes.len().saturating_sub(1) {
        if bytes[i] == b'/'
            && bytes[i + 1] == b'/'
            && (i == 0 || bytes[i - 1].is_ascii_whitespace())
        {
            return line[..i].trim();
        }
    }
    line.trim()
}

/// Parse an `autoexec.cfg` string into header, managed commands, crosshair, and trailing sections.
#[must_use]
pub fn parse(content: &str) -> AutoexecData {
    #[derive(Clone, Copy)]
    enum Section {
        Header,
        Crosshair,
        Commands,
        Other,
    }

    let mut header = Vec::<&str>::new();
    let mut crosshair = Vec::<&str>::new();
    let mut commands = Vec::<String>::new();
    let mut other = Vec::<&str>::new();
    let mut section = Section::Header;

    for raw_line in content.lines() {
        let trimmed = raw_line.trim();
        if trimmed == CROSSHAIR_START {
            section = Section::Crosshair;
            continue;
        }
        if trimmed == CROSSHAIR_END {
            section = Section::Other;
            continue;
        }
        if trimmed == COMMANDS_START {
            section = Section::Commands;
            continue;
        }
        if trimmed == COMMANDS_END {
            section = Section::Other;
            continue;
        }

        match section {
            Section::Header => {
                if trimmed.starts_with("citadel_crosshair_") || trimmed.starts_with("// Preset:") {
                    crosshair.push(raw_line);
                } else if !raw_line.contains("Mod Manager") && !raw_line.contains("Managed by Shiv")
                {
                    header.push(raw_line);
                }
            }
            Section::Crosshair => crosshair.push(raw_line),
            Section::Commands => {
                let cmd = executable_line(raw_line);
                if !cmd.is_empty() {
                    commands.push(cmd.to_owned());
                }
            }
            Section::Other => {
                if trimmed.starts_with("citadel_crosshair_") {
                    crosshair.push(raw_line);
                } else if !raw_line.contains("Crosshair settings from Deadlock Mod Manager")
                    && !raw_line.contains("// Preset:")
                {
                    other.push(raw_line);
                }
            }
        }
    }

    let crosshair_joined = crosshair.join("\n");
    let crosshair_trimmed = crosshair_joined.trim();
    AutoexecData {
        header: header.join("\n").trim().to_owned(),
        crosshair: (!crosshair_trimmed.is_empty()).then(|| crosshair_trimmed.to_owned()),
        commands,
        other: other.join("\n").trim().to_owned(),
    }
}

/// Format [`AutoexecData`] back into an `autoexec.cfg` file ending with `\n`.
#[must_use]
pub fn build(data: &AutoexecData) -> String {
    let mut parts = Vec::<String>::new();
    if data.header.trim().is_empty() {
        parts.push("// Deadlock autoexec.cfg".to_owned());
        parts.push("// Managed by Shiv".to_owned());
        parts.push("// Add +exec autoexec to Steam launch options".to_owned());
    } else {
        parts.push(data.header.trim().to_owned());
    }

    if !data.commands.is_empty() {
        parts.push(String::new());
        parts.push(COMMANDS_START.to_owned());
        parts.extend(data.commands.iter().cloned());
        parts.push(COMMANDS_END.to_owned());
    }

    if let Some(crosshair) = data
        .crosshair
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        parts.push(String::new());
        parts.push(CROSSHAIR_START.to_owned());
        parts.push(crosshair.to_owned());
        parts.push(CROSSHAIR_END.to_owned());
    }

    if !data.other.trim().is_empty() {
        parts.push(String::new());
        parts.push(data.other.trim().to_owned());
    }

    let mut out = parts.join("\n");
    out.push('\n');
    out
}

/// Extract non-empty executable lines from user-managed `header` and `other` sections.
#[must_use]
pub fn manual_commands(data: &AutoexecData) -> Vec<String> {
    data.header
        .lines()
        .chain(data.other.lines())
        .map(executable_line)
        .filter(|line| !line.is_empty())
        .map(str::to_owned)
        .collect()
}

/// Read `game/citadel/cfg/autoexec.cfg` and report its parsed sections and status.
/// Missing files succeed cleanly with empty [`AutoexecData`] and `exists: false`.
///
/// # Errors
///
/// Returns an [`io::Error`] when an existing file fails security/size validation
/// or contains invalid UTF-8.
pub fn read(paths: &GamePaths) -> io::Result<(AutoexecData, AutoexecStatus)> {
    let path = autoexec_path(paths);
    let bytes = match fs_util::read_regular_bytes_limited(&path, MAX_AUTOEXEC_BYTES) {
        Ok(bytes) => bytes,
        Err(err) if err.kind() == io::ErrorKind::NotFound => {
            return Ok((
                AutoexecData::default(),
                AutoexecStatus {
                    exists: false,
                    path,
                    has_crosshair_settings: false,
                },
            ));
        }
        Err(err) => return Err(err),
    };
    let content =
        String::from_utf8(bytes).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    let has_crosshair_settings = content.contains("citadel_crosshair_");
    let data = parse(&content);
    Ok((
        data,
        AutoexecStatus {
            exists: true,
            path,
            has_crosshair_settings,
        },
    ))
}

/// Update managed `commands` in `game/citadel/cfg/autoexec.cfg` atomically while
/// preserving existing manual sections and crosshair settings.
///
/// # Errors
///
/// Propagates read, directory creation, and atomic write I/O failures.
pub fn save_commands(
    paths: &GamePaths,
    commands: &[String],
) -> io::Result<(AutoexecData, AutoexecStatus)> {
    let (mut data, _) = read(paths)?;
    let mut seen = HashSet::new();
    let mut cleaned = Vec::with_capacity(commands.len());
    for raw in commands {
        if raw.chars().any(char::is_control) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "autoexec command must not contain control characters",
            ));
        }
        let trimmed = raw.trim();
        if !trimmed.is_empty() && seen.insert(trimmed.to_owned()) {
            cleaned.push(trimmed.to_owned());
        }
    }
    data.commands = cleaned;

    let path = autoexec_path(paths);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let content = build(&data);
    fs_util::write_atomic(&path, content.as_bytes())?;
    read(paths)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_paths(dir: &tempfile::TempDir) -> GamePaths {
        GamePaths::from_root(dir.path().to_path_buf())
    }

    #[test]
    fn executable_line_strips_comments_but_keeps_urls() {
        assert_eq!(executable_line("// full comment"), "");
        assert_eq!(executable_line("   // indented comment"), "");
        assert_eq!(
            executable_line("fps_max 0 // uncap frame rate"),
            "fps_max 0"
        );
        assert_eq!(
            executable_line("echo https://deadlock.wiki // site"),
            "echo https://deadlock.wiki"
        );
        assert_eq!(executable_line("rate 1000000"), "rate 1000000");
    }

    #[test]
    fn parse_and_build_preserve_manual_sections_and_rescue_legacy_crosshair() {
        let input = "\
// My manual header
bind f1 \"say glhf\" // greeting
// Legacy crosshair import
citadel_crosshair_pip_gap -2
// === AUTOEXEC COMMANDS (Mod Manager) ===
fps_max 0
// comment inside managed
rate 1000000
// === END COMMANDS ===
// Trailing manual section
echo https://example.com
";
        let data = parse(input);
        assert_eq!(
            data.header,
            "// My manual header\nbind f1 \"say glhf\" // greeting\n// Legacy crosshair import"
        );
        assert_eq!(data.commands, vec!["fps_max 0", "rate 1000000"]);
        assert_eq!(
            data.crosshair.as_deref(),
            Some("citadel_crosshair_pip_gap -2")
        );
        assert_eq!(
            data.other,
            "// Trailing manual section\necho https://example.com"
        );
        assert_eq!(
            manual_commands(&data),
            vec!["bind f1 \"say glhf\"", "echo https://example.com"]
        );

        let rebuilt = build(&data);
        let reparsed = parse(&rebuilt);
        assert_eq!(reparsed, data);
    }

    #[test]
    fn read_missing_and_save_commands_round_trip_atomically() {
        let dir = tempfile::tempdir().unwrap();
        let paths = test_paths(&dir);

        let (empty, status) = read(&paths).unwrap();
        assert!(!status.exists);
        assert!(!status.has_crosshair_settings);
        assert!(empty.commands.is_empty());

        let (saved, status) = save_commands(
            &paths,
            &[
                " fps_max 0 ".into(),
                "".into(),
                "rate 1000000".into(),
                "fps_max 0".into(),
            ],
        )
        .unwrap();
        assert!(status.exists);
        assert_eq!(saved.commands, vec!["fps_max 0", "rate 1000000"]);

        // Saving again with empty list clears managed block while preserving file.
        let (cleared, status) = save_commands(&paths, &[]).unwrap();
        assert!(status.exists);
        assert!(cleared.commands.is_empty());
    }

    #[test]
    fn save_commands_rejects_control_characters_and_newlines() {
        let dir = tempfile::tempdir().unwrap();
        let paths = test_paths(&dir);

        for bad in ["fps_max 0\nsay injected", "fps_max 0\rsay x", "bind f1\0"] {
            let err = save_commands(&paths, &[bad.to_owned()]).unwrap_err();
            assert_eq!(err.kind(), io::ErrorKind::InvalidInput);
        }
        assert!(!autoexec_path(&paths).exists());
    }

    #[test]
    fn preset_catalog_has_expected_22_unique_commands() {
        assert_eq!(PRESET_COMMANDS.len(), 22);
        let mut cmds = HashSet::new();
        let mut ids = HashSet::new();
        for p in PRESET_COMMANDS {
            assert!(cmds.insert(p.command), "duplicate command: {}", p.command);
            assert!(ids.insert(p.id), "duplicate id: {}", p.id);
        }
    }
}
