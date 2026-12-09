//! Overflow shard integration tests (`addons2`..=`addons10` beyond 99 paks).

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use shiv_core::addons;
use shiv_core::game::GamePaths;
use shiv_core::health::{self, FindingKind};
use shiv_core::install::{InstallGuard, ModMeta, install_with, uninstall_with};
use shiv_core::mount;
use shiv_core::sidecar;
use shiv_core::vanilla;
use tempfile::tempdir;
use zip::write::SimpleFileOptions;

const STOCK_GAMEINFO: &str = "\"GameInfo\"\n{\n\tFileSystem\n\t{\n\t\tSearchPaths\n\t\t{\n\t\t\tGame\t\t\t\tcitadel\n\t\t\tGame\t\t\t\tcore\n\t\t}\n\t}\n}\n";

fn write_vpk_zip(path: &Path, inner_name: &str, payload: &[u8]) {
    let mut z = zip::ZipWriter::new(fs::File::create(path).unwrap());
    z.start_file(inner_name, SimpleFileOptions::default())
        .unwrap();
    z.write_all(payload).unwrap();
    z.finish().unwrap();
}

fn minimal_vpk() -> &'static [u8] {
    b"\x34\x12\xaa\x55\x02\x00\x00\x00payload"
}

fn meta(id: &str) -> ModMeta {
    ModMeta {
        mod_id: id.into(),
        name: format!("Mod {id}"),
        version: Some("1.0".into()),
        version_label: None,
        thumbnail_url: None,
        nsfw: false,
        hero: None,
        category: None,
    }
}

#[test]
fn overflow_install_spills_to_addons2_mounts_gameinfo_groups_and_supports_vanilla_and_uninstall() {
    let tmp = tempdir().unwrap();
    let root = tmp.path().join("Deadlock");
    let paths = GamePaths::from_root(root);
    fs::create_dir_all(&paths.addons).unwrap();
    fs::create_dir_all(paths.gameinfo.parent().unwrap()).unwrap();
    fs::write(&paths.gameinfo, STOCK_GAMEINFO).unwrap();
    mount::fix_addons_mount(&paths).unwrap();

    // Fill shard 1 (`addons`) to full capacity (99 paks).
    for n in 1..=addons::PAK_CAPACITY {
        fs::write(
            paths.addons.join(format!("pak{n:02}_dir.vpk")),
            minimal_vpk(),
        )
        .unwrap();
    }

    let work = tmp.path().join("work");
    fs::create_dir_all(&work).unwrap();
    let zip100 = work.join("m100.zip");
    let zip101 = work.join("m101.zip");
    write_vpk_zip(&zip100, "hero.vpk", minimal_vpk());
    write_vpk_zip(&zip101, "hud.vpk", minimal_vpk());

    let guard = InstallGuard::acquire(&paths.addons).unwrap();
    let sc100 = install_with(&zip100, meta("m100"), &paths, || false, guard.permit()).unwrap();
    let sc101 = install_with(&zip101, meta("m101"), &paths, || false, guard.permit()).unwrap();
    drop(guard);

    assert_eq!(sc100.vpks, ["pak01_dir.vpk"]);
    assert_eq!(sc101.vpks, ["pak02_dir.vpk"]);

    let addons2: PathBuf = addons::shard_dir(&paths.addons, 2).unwrap();
    assert!(addons2.join("pak01_dir.vpk").is_file());
    assert!(addons2.join("pak02_dir.vpk").is_file());
    assert!(addons2.join(".shiv/m100.json").is_file());
    assert!(addons2.join(".shiv/m101.json").is_file());

    let gi = fs::read_to_string(&paths.gameinfo).unwrap();
    assert!(
        gi.contains("citadel/addons2"),
        "gameinfo missing addons2:\n{gi}"
    );

    let all = sidecar::group_all_shards(&paths.addons);
    assert_eq!(all.len(), 101);
    assert_eq!(all[99].sidecar.as_ref().unwrap().mod_id, "m100");
    assert_eq!(all[100].sidecar.as_ref().unwrap().mod_id, "m101");

    // Health check passes when mounted, and flags MissingSearchPath when addons2 mount is removed.
    let findings = health::check(&paths);
    assert!(
        !findings
            .iter()
            .any(|f| f.kind == FindingKind::MissingSearchPath),
        "unexpected missing search path: {findings:?}"
    );

    vanilla::enable(&paths).unwrap();
    let gi_vanilla = fs::read_to_string(&paths.gameinfo).unwrap();
    assert!(!gi_vanilla.contains("citadel/addons"));
    assert!(!gi_vanilla.contains("citadel/addons2"));
    vanilla::restore(&paths).unwrap();
    let gi_restored = fs::read_to_string(&paths.gameinfo).unwrap();
    assert!(gi_restored.contains("citadel/addons2"));

    // Strip addons2 mount manually -> health check detects missing citadel/addons2 mount.
    fs::write(
        &paths.gameinfo,
        gi_restored.replace("Game                citadel/addons2\n", ""),
    )
    .unwrap();
    let missing = health::check(&paths);
    assert!(
        missing
            .iter()
            .any(|f| f.kind == FindingKind::MissingSearchPath
                && f.detail.contains("citadel/addons2")),
        "expected missing addons2 finding: {missing:?}"
    );
    assert!(mount::sync_shard_mounts(&paths).unwrap());

    // Uninstall m100 from shard 2 leaves m101 intact and cleans up m100's files & sidecar.
    let guard = InstallGuard::acquire(&paths.addons).unwrap();
    uninstall_with(&all[99], || false, guard.permit()).unwrap();
    drop(guard);
    assert!(!addons2.join("pak01_dir.vpk").exists());
    assert!(!addons2.join(".shiv/m100.json").exists());
    assert!(addons2.join("pak02_dir.vpk").is_file());
}

#[test]
fn overflow_supports_cross_shard_updates_reorder_and_profiles_without_corrupting_sidecars() {
    use shiv_core::profiles;
    use shiv_core::sidecar::Move;

    let tmp = tempdir().unwrap();
    let root = tmp.path().join("Deadlock");
    let paths = GamePaths::from_root(root);
    fs::create_dir_all(&paths.addons).unwrap();
    fs::create_dir_all(paths.gameinfo.parent().unwrap()).unwrap();
    fs::write(&paths.gameinfo, STOCK_GAMEINFO).unwrap();
    mount::fix_addons_mount(&paths).unwrap();

    let work = tmp.path().join("work");
    fs::create_dir_all(&work).unwrap();
    let base_zip = work.join("base.zip");
    write_vpk_zip(&base_zip, "base.vpk", minimal_vpk());

    // Install mod `updateme` in shard 1, then fill remaining 98 slots in shard 1.
    let guard = InstallGuard::acquire(&paths.addons).unwrap();
    let first = install_with(
        &base_zip,
        meta("updateme"),
        &paths,
        || false,
        guard.permit(),
    )
    .unwrap();
    drop(guard);
    assert_eq!(first.vpks, ["pak01_dir.vpk"]);
    for n in 2..=addons::PAK_CAPACITY {
        fs::write(
            paths.addons.join(format!("pak{n:02}_dir.vpk")),
            minimal_vpk(),
        )
        .unwrap();
    }

    // Install two overflow mods into addons2, then update `updateme` -> spills to addons2
    // and must remove old `pak01_dir.vpk` + `.shiv/updateme.json` from shard 1.
    let zip_b = work.join("b.zip");
    let zip_c = work.join("c.zip");
    write_vpk_zip(&zip_b, "b.vpk", minimal_vpk());
    write_vpk_zip(&zip_c, "c.vpk", minimal_vpk());
    let guard = InstallGuard::acquire(&paths.addons).unwrap();
    install_with(&zip_b, meta("shard2a"), &paths, || false, guard.permit()).unwrap();
    install_with(&zip_c, meta("shard2b"), &paths, || false, guard.permit()).unwrap();
    let updated = install_with(&zip_b, meta("updateme"), &paths, || false, guard.permit()).unwrap();
    drop(guard);

    let addons2 = addons::shard_dir(&paths.addons, 2).unwrap();
    assert_eq!(updated.vpks, ["pak03_dir.vpk"]);
    assert!(!paths.addons.join("pak01_dir.vpk").exists());
    assert!(!paths.addons.join(".shiv/updateme.json").exists());
    assert!(addons2.join("pak03_dir.vpk").is_file());
    assert!(addons2.join(".shiv/updateme.json").is_file());

    // Reorder `updateme` in shard 2 to Top -> sidecar update must land in `addons2/.shiv`, never `addons/.shiv`.
    let all = sidecar::group_all_shards(&paths.addons);
    let idx = all
        .iter()
        .position(|m| m.sidecar.as_ref().is_some_and(|s| s.mod_id == "updateme"))
        .unwrap();
    let guard = InstallGuard::acquire(&paths.addons).unwrap();
    sidecar::move_mod(&paths.addons, &all, idx, Move::Top, guard.permit()).unwrap();
    drop(guard);
    assert!(!paths.addons.join(".shiv/updateme.json").exists());
    assert_eq!(
        sidecar::read(&addons2, "updateme").unwrap().unwrap().vpks,
        ["pak01_dir.vpk"]
    );

    // Profiles: inspect, duplicate, create/switch, and staged overflow import keep `.shards` clean.
    let loaded = profiles::load(&paths).unwrap();
    assert_eq!(loaded.profiles.len(), 1);
    assert_eq!(profiles::mod_count(&paths, &loaded.active), 101);
    let summary = profiles::inspect_profile(&paths, &loaded.active).unwrap();
    assert_eq!(summary.total_mods, 101);

    let dup = profiles::duplicate(&paths, &loaded.active, "Backup").unwrap();
    assert_eq!(profiles::mod_count(&paths, &dup.id), 101);

    // Switching to an empty profile unlinks addons2 & updates gameinfo; switching back restores both.
    let empty = profiles::create(&paths, "VanillaIsh").unwrap();
    profiles::switch(&paths, &empty.id).unwrap();
    assert!(!addons2.exists());
    assert!(
        !fs::read_to_string(&paths.gameinfo)
            .unwrap()
            .contains("citadel/addons2")
    );
    profiles::switch(&paths, &dup.id).unwrap();
    assert!(addons2.is_dir());
    assert!(
        fs::read_to_string(&paths.gameinfo)
            .unwrap()
            .contains("citadel/addons2")
    );

    // Staged New Profile install with >99 VPKs must never create `shiv_profiles/addons2`.
    let staged = profiles::staging_dir(&paths).unwrap();
    for n in 1..=addons::PAK_CAPACITY {
        fs::write(staged.join(format!("pak{n:02}_dir.vpk")), minimal_vpk()).unwrap();
    }
    let staged_paths = GamePaths {
        addons: staged.clone(),
        ..paths.clone()
    };
    let guard = InstallGuard::acquire(&staged).unwrap();
    install_with(
        &zip_b,
        meta("over99"),
        &staged_paths,
        || false,
        guard.permit(),
    )
    .unwrap();
    drop(guard);
    assert!(!staged.with_file_name("addons2").exists());
    assert!(staged.join(".shards/addons2/pak01_dir.vpk").is_file());
    let committed =
        profiles::commit_staged_with_description(&paths, &staged, "Stage100", None).unwrap();
    assert_eq!(profiles::mod_count(&paths, &committed.id), 100);
    assert!(
        profiles::load(&paths)
            .unwrap()
            .profiles
            .iter()
            .all(|p| p.id != "addons2")
    );
}
