//! Compatibility tests for Grimoire and Deadlock Mod Manager `gameinfo.gi` layouts.

use std::fs;

use shiv_core::game::GamePaths;
use shiv_core::health::{self, FindingKind};
use shiv_core::mount;
use shiv_core::perf::{self, ConfigEntry, GameinfoState};
use shiv_core::profiles;
use tempfile::tempdir;

const STOCK_REAL_SEARCHPATHS: &str = "\"GameInfo\"\r\n{\r\n\tFileSystem\r\n\t{\r\n\t\tSearchPaths\r\n\t\t{\r\n\t\t\tGame_UILanguage\t\tcitadel_*LANGUAGE*\r\n\t\t\tGame_LowViolence\tcitadel_lv\r\n\r\n\t\t\tGame\t\t\t\tcitadel\r\n\t\t\tGame\t\t\t\tcore\r\n\t\t}\r\n\t}\r\n\tConVars\r\n\t{\r\n\t\tfps_max\t\t\"400\"\r\n\t}\r\n}\r\n";

#[test]
fn grimoire_parity_mounts_companions_and_boot_paths_without_conditionals() {
    let dir = tempdir().unwrap();
    let paths = GamePaths::from_root(dir.path().to_path_buf());
    let citadel = paths.gameinfo.parent().unwrap();
    fs::create_dir_all(&paths.addons).unwrap();
    fs::create_dir_all(citadel.join("grimoire")).unwrap();
    fs::create_dir_all(citadel.join("addons1")).unwrap();
    fs::create_dir_all(citadel.join("deadworks_addons/vpks")).unwrap();
    fs::write(&paths.gameinfo, STOCK_REAL_SEARCHPATHS).unwrap();

    assert!(mount::sync_shard_mounts(&paths).unwrap());
    assert!(!mount::sync_shard_mounts(&paths).unwrap());

    let gi = fs::read_to_string(&paths.gameinfo).unwrap();
    assert!(!gi.contains("[$"));
    let order = [
        "Game_UILanguage",
        "Game_LowViolence",
        "citadel/grimoire",
        "citadel/addons",
        "citadel/addons1",
        "citadel/deadworks_addons/vpks",
        "Mod                 citadel",
        "Write               citadel",
        "Game\t\t\t\tcitadel",
        "Mod                 core",
        "Write               core",
        "Game\t\t\t\tcore",
    ];
    let mut prev = 0;
    for needle in order {
        let pos = gi
            .find(needle)
            .unwrap_or_else(|| panic!("missing {needle} in:\n{gi}"));
        assert!(pos >= prev, "{needle} out of order in:\n{gi}");
        prev = pos + needle.len();
    }
    assert!(
        health::check(&paths).is_empty(),
        "{:?}",
        health::check(&paths)
    );

    // Removing Mod core or citadel/grimoire (when grimoire/ exists) is flagged and repaired.
    let no_mod_core = gi.replace("Mod                 core\r\n", "");
    fs::write(&paths.gameinfo, &no_mod_core).unwrap();
    assert!(
        health::check(&paths)
            .iter()
            .any(|f| f.kind == FindingKind::MissingSearchPath && f.detail.contains("Mod core"))
    );
    assert!(mount::sync_shard_mounts(&paths).unwrap());
    assert!(health::check(&paths).is_empty());

    let no_grimoire = gi.replace("Game                citadel/grimoire\r\n", "");
    fs::write(&paths.gameinfo, &no_grimoire).unwrap();
    assert!(
        health::check(&paths)
            .iter()
            .any(|f| f.kind == FindingKind::MissingSearchPath
                && f.detail.contains("citadel/grimoire"))
    );
    assert!(mount::sync_shard_mounts(&paths).unwrap());
    assert!(health::check(&paths).is_empty());
}

#[test]
fn without_grimoire_dir_does_not_mount_grimoire() {
    let dir = tempdir().unwrap();
    let paths = GamePaths::from_root(dir.path().to_path_buf());
    fs::create_dir_all(&paths.addons).unwrap();
    fs::write(&paths.gameinfo, STOCK_REAL_SEARCHPATHS).unwrap();

    assert!(mount::sync_shard_mounts(&paths).unwrap());
    let gi = fs::read_to_string(&paths.gameinfo).unwrap();
    assert!(!gi.contains("citadel/grimoire"));
    assert!(health::check(&paths).is_empty());
}

#[test]
fn upgrades_legacy_shiv_gameinfo_without_duplicating_citadel_mounts() {
    let dir = tempdir().unwrap();
    let paths = GamePaths::from_root(dir.path().to_path_buf());
    let citadel = paths.gameinfo.parent().unwrap();
    fs::create_dir_all(&paths.addons).unwrap();
    fs::create_dir_all(citadel.join("grimoire")).unwrap();
    let legacy = "\"GameInfo\"\r\n{\r\n\tFileSystem\r\n\t{\r\n\t\tSearchPaths\r\n\t\t{\r\n\t\t\tGame                citadel/addons\r\n\t\t\tMod                 citadel\r\n\t\t\tWrite               citadel\r\n\t\t\tGame                citadel\r\n\t\t\tGame                core\r\n\t\t}\r\n\t}\r\n}\r\n";
    fs::write(&paths.gameinfo, legacy).unwrap();

    assert!(mount::sync_shard_mounts(&paths).unwrap());
    let gi = fs::read_to_string(&paths.gameinfo).unwrap();
    assert_eq!(gi.matches("citadel/grimoire").count(), 1, "{gi}");
    assert_eq!(gi.matches("citadel/addons").count(), 1, "{gi}");
    assert_eq!(gi.matches("Mod                 citadel").count(), 1, "{gi}");
    assert_eq!(gi.matches("Write               citadel").count(), 1, "{gi}");
    assert_eq!(gi.matches("Mod                 core").count(), 1, "{gi}");
    assert_eq!(gi.matches("Write               core").count(), 1, "{gi}");
    assert!(gi.contains("Game_UILanguage"));
    assert!(gi.contains("Game_LowViolence"));
    assert!(gi.find("citadel/grimoire").unwrap() < gi.find("citadel/addons").unwrap());
    assert!(
        health::check(&paths).is_empty(),
        "{:?}",
        health::check(&paths)
    );
}

#[test]
fn dmm_v2_fenced_search_paths_are_preserved_and_recognized() {
    let dir = tempdir().unwrap();
    let paths = GamePaths::from_root(dir.path().to_path_buf());
    let citadel = paths.gameinfo.parent().unwrap();
    fs::create_dir_all(&paths.addons).unwrap();
    fs::create_dir_all(citadel.join("grimoire")).unwrap();

    let dmm_block = "\t\t\t// Deadlock Mod Manager - Start (SearchPaths v2)\r\n\t\t\tGame\t\tcitadel/addons // dmm-search-path\r\n\t\t\tGame\t\tcitadel/addons2 // dmm-search-path\r\n\t\t\tMod\t\t\"citadel\" // dmm-search-path\r\n\t\t\tWrite\t\t\"citadel\" // dmm-search-path\r\n\t\t\t// Deadlock Mod Manager (SearchPaths v2) - End\r\n";
    let dmm_gi = format!(
        "\"GameInfo\"\r\n{{\r\n\tFileSystem\r\n\t{{\r\n\t\tSearchPaths\r\n\t\t{{\r\n\t\t\tGame_UILanguage\t\tcitadel_*LANGUAGE*\r\n\t\t\tGame_LowViolence\tcitadel_lv\r\n{dmm_block}\t\t\tGame\t\t\t\tcitadel\r\n\t\t\tGame\t\t\t\tcore\r\n\t\t}}\r\n\t}}\r\n\tConVars\r\n\t{{\r\n\t\tfps_max\t\t\"400\"\r\n\t}}\r\n}}\r\n"
    );
    fs::write(&paths.gameinfo, &dmm_gi).unwrap();

    assert!(mount::sync_shard_mounts(&paths).unwrap());
    let updated = fs::read_to_string(&paths.gameinfo).unwrap();
    assert!(
        updated.contains(dmm_block),
        "DMM fenced block altered:\n{updated}"
    );
    assert!(
        updated.find("citadel/grimoire").unwrap()
            < updated
                .find("// Deadlock Mod Manager - Start (SearchPaths v2)")
                .unwrap()
    );
    assert!(updated.contains("citadel/addons2 // dmm-search-path"));
    assert!(updated.contains("Mod                 core"));
    assert!(updated.contains("Write               core"));

    // classify_gameinfo treats Grimoire/DMM SearchPaths rewrites (including quoting) as Ok.
    let quoted_sp = updated.replace("\t\tSearchPaths\r\n", "\t\t\"SearchPaths\"\r\n");
    assert_eq!(
        perf::classify_gameinfo(&quoted_sp, &updated, None),
        GameinfoState::Ok
    );

    // DMM named profile mounts classify as Edited, not Reset, when ConVars differ.
    let dmm_profile = dmm_gi
        .replace(
            "citadel/addons // dmm-search-path",
            "citadel/addons/profile_ranked // dmm-search-path",
        )
        .replace("\"400\"", "\"240\"");
    assert_eq!(
        perf::classify_gameinfo(&dmm_profile, &updated, None),
        GameinfoState::Edited
    );
}

#[test]
fn perf_restore_and_profile_switch_preserve_live_search_paths() {
    let dir = tempdir().unwrap();
    let paths = GamePaths::from_root(dir.path().to_path_buf());
    let citadel = paths.gameinfo.parent().unwrap();
    fs::create_dir_all(&paths.addons).unwrap();
    fs::create_dir_all(citadel.join("grimoire")).unwrap();
    fs::create_dir_all(citadel.join("deadworks_addons/vpks")).unwrap();
    fs::write(&paths.gameinfo, STOCK_REAL_SEARCHPATHS).unwrap();

    // First apply records stock `.shiv-orig`, then add companion/DMM/repair SearchPaths.
    perf::apply(
        &paths,
        &[ConfigEntry {
            path: vec!["ConVars".into(), "fps_max".into()],
            value: Some("240".into()),
        }],
    )
    .unwrap();
    mount::sync_shard_mounts(&paths).unwrap();
    let live_with_repair = fs::read_to_string(&paths.gameinfo).unwrap().replace(
        "Game                citadel/addons",
        "Game                citadel/shiv_repair\r\n\t\t\tGame                citadel/addons",
    );
    fs::write(&paths.gameinfo, &live_with_repair).unwrap();

    let live_sp_slice = |text: &str| -> String {
        let start = text.find("SearchPaths").unwrap();
        let open = text[start..].find('{').unwrap() + start;
        let close = text[open..].find('}').unwrap() + open;
        text[open..=close].to_owned()
    };
    let expected_sp = live_sp_slice(&live_with_repair);

    // Restoring original ConVars keeps all live SearchPaths intact.
    assert!(perf::restore_original(&paths).unwrap());
    let after_restore = fs::read_to_string(&paths.gameinfo).unwrap();
    assert!(after_restore.contains("\"400\""), "{after_restore}");
    assert_eq!(live_sp_slice(&after_restore), expected_sp);

    // Profile switch uses `apply_from_original` and must also preserve live SearchPaths.
    profiles::load(&paths).unwrap();
    perf::apply(
        &paths,
        &[ConfigEntry {
            path: vec!["ConVars".into(), "fps_max".into()],
            value: Some("180".into()),
        }],
    )
    .unwrap();
    profiles::save_active_gameinfo(&paths, Some(profiles::GameinfoPresetKind::Custom)).unwrap();
    let second = profiles::create(&paths, "Clean").unwrap();
    profiles::switch(&paths, &second.id).unwrap();
    let after_switch = fs::read_to_string(&paths.gameinfo).unwrap();
    assert!(after_switch.contains("\"400\""), "{after_switch}");
    assert_eq!(live_sp_slice(&after_switch), expected_sp);
}
