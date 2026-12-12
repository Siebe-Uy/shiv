use std::collections::BTreeSet;
use std::fs;
use std::io::Write;
use std::path::Path;

use shiv_core::addons;
use shiv_core::game::GamePaths;
#[cfg(unix)]
use shiv_core::install::InstallError;
use shiv_core::install::{self, InstallGuard, ModMeta};
use shiv_core::interchange;
use shiv_core::modprofile::{EncodeMode, ModRef, decode_share_code, encode_share_code};
#[cfg(unix)]
use shiv_core::perf::{ConfigEntry, Tier};
#[cfg(unix)]
use shiv_core::profiles::ProfileGameinfo;
use shiv_core::profiles::{
    self, GameinfoPresetKind, PortableOrigin, ProfileError, load_profile_gameinfo,
    save_active_gameinfo,
};
use shiv_core::sidecar;
use tempfile::{TempDir, tempdir};
use zip::write::SimpleFileOptions;

const MINIMAL_GAMEINFO: &str = concat!(
    "\"GameInfo\"\n{\n",
    "\tFileSystem\n\t{\n\t\tSearchPaths\n\t\t{\n",
    "\t\t\tGame\t\tcitadel\n",
    "\t\t}\n\t}\n",
    "\tConVars\n\t{\n\t\t\"r_aspectratio\"\t\t\"1.77\"\n\t}\n",
    "}\n",
);

struct Env {
    _root: TempDir,
    paths: GamePaths,
    work: std::path::PathBuf,
}

fn env() -> Env {
    let root = tempdir().unwrap();
    let paths = GamePaths::from_root(root.path().join("Deadlock"));
    fs::create_dir_all(&paths.addons).unwrap();
    fs::write(&paths.gameinfo, MINIMAL_GAMEINFO).unwrap();
    let work = root.path().join("work");
    fs::create_dir_all(&work).unwrap();
    Env {
        _root: root,
        paths,
        work,
    }
}

fn write_zip_with_vpk(zip_path: &Path, entry_name: &str, bytes: &[u8]) {
    let mut z = zip::ZipWriter::new(fs::File::create(zip_path).unwrap());
    z.start_file(entry_name, SimpleFileOptions::default())
        .unwrap();
    z.write_all(bytes).unwrap();
    z.finish().unwrap();
}

fn meta(id: &str) -> ModMeta {
    ModMeta {
        mod_id: id.into(),
        name: format!("Mod {id}"),
        version: Some("1.0".into()),
        version_label: None,
        thumbnail_url: None,
        nsfw: false,
        hero: Some("Haze".into()),
        category: Some("Skins".into()),
    }
}

fn install_test_mod(e: &Env, mod_id: &str) {
    let zip = e.work.join(format!("{mod_id}.zip"));
    write_zip_with_vpk(&zip, "pak01_dir.vpk", format!("vpk-{mod_id}").as_bytes());
    install::install(&zip, meta(mod_id), &e.paths).unwrap();
}

#[test]
fn setup_adopts_existing_mods_and_isolates_profiles_on_switch() {
    if !profiles::supported() {
        return;
    }
    let e = env();
    assert!(!profiles::is_set_up(&e.paths));
    install_test_mod(&e, "alpha");

    let initial = profiles::load(&e.paths).unwrap();
    assert!(profiles::is_set_up(&e.paths));
    assert_eq!(initial.active, profiles::DEFAULT_ID);
    assert_eq!(profiles::mod_count(&e.paths, &initial.active), 1);

    let comp = profiles::create_with_description(&e.paths, "Comp", Some(" Scrim preset ")).unwrap();
    assert_eq!(comp.name, "Comp");
    assert_eq!(comp.description.as_deref(), Some("Scrim preset"));
    assert_eq!(profiles::mod_count(&e.paths, &comp.id), 0);

    profiles::switch(&e.paths, &comp.id).unwrap();
    assert_eq!(profiles::load(&e.paths).unwrap().active, comp.id);
    assert!(sidecar::group(&e.paths.addons).is_empty());

    install_test_mod(&e, "beta");
    assert_eq!(profiles::mod_count(&e.paths, &comp.id), 1);

    profiles::switch(&e.paths, profiles::DEFAULT_ID).unwrap();
    let default_mods = sidecar::group(&e.paths.addons);
    assert_eq!(default_mods.len(), 1);
    assert_eq!(default_mods[0].sidecar.as_ref().unwrap().mod_id, "alpha");

    let default_summary = profiles::inspect_profile(&e.paths, profiles::DEFAULT_ID).unwrap();
    let comp_summary = profiles::inspect_profile(&e.paths, &comp.id).unwrap();
    let diff = profiles::diff_summaries(&default_summary, &comp_summary);
    assert_eq!(diff.removed.len(), 1);
    assert_eq!(diff.added.len(), 1);
    assert!(diff.toggled.is_empty());
}

#[test]
fn create_rename_duplicate_update_delete_and_validation_refusals() {
    if !profiles::supported() {
        return;
    }
    let e = env();
    install_test_mod(&e, "alpha");
    let _ = profiles::load(&e.paths).unwrap();

    assert!(matches!(
        profiles::check_new_name(&e.paths, "   "),
        Err(ProfileError::BadName(_))
    ));
    assert!(matches!(
        profiles::check_new_name(&e.paths, "a\nb"),
        Err(ProfileError::BadName(_))
    ));
    assert!(matches!(
        profiles::check_new_name(&e.paths, &"x".repeat(41)),
        Err(ProfileError::BadName(_))
    ));
    assert!(matches!(
        profiles::check_new_name(&e.paths, "Default"),
        Err(ProfileError::NameTaken(_))
    ));

    let p1 = profiles::create(&e.paths, "Casual").unwrap();
    let p2 = profiles::duplicate(&e.paths, profiles::DEFAULT_ID, "Clone").unwrap();
    assert_eq!(profiles::mod_count(&e.paths, &p2.id), 1);

    profiles::rename(&e.paths, &p1.id, "Turbo").unwrap();
    profiles::update(&e.paths, &p1.id, "Turbo Updated", Some("Fast modes")).unwrap();
    assert!(matches!(
        profiles::update(&e.paths, &p1.id, "Turbo Updated", Some(&"d".repeat(201))),
        Err(ProfileError::BadDescription)
    ));
    assert!(matches!(
        profiles::rename(&e.paths, &p1.id, "Clone"),
        Err(ProfileError::NameTaken(_))
    ));

    // Active profile cannot be deleted; non-active profiles delete cleanly.
    assert!(matches!(
        profiles::delete(&e.paths, profiles::DEFAULT_ID),
        Err(ProfileError::DeleteActive)
    ));
    assert!(profiles::folder_of(&e.paths, "../escape").is_none());
    assert!(profiles::folder_of(&e.paths, ".hidden").is_none());
    assert!(matches!(
        profiles::switch(&e.paths, "../escape"),
        Err(ProfileError::Unknown)
    ));

    profiles::delete(&e.paths, &p2.id).unwrap();
    let after = profiles::load(&e.paths).unwrap();
    assert!(!after.profiles.iter().any(|p| p.id == p2.id));
}

#[test]
fn set_mod_enabled_and_overflow_shards_inside_profile() {
    if !profiles::supported() {
        return;
    }
    let e = env();
    install_test_mod(&e, "togglable");
    let _ = profiles::load(&e.paths).unwrap();

    profiles::set_mod_enabled(&e.paths, profiles::DEFAULT_ID, "togglable", false).unwrap();
    let mods_disabled = sidecar::group(&e.paths.addons);
    assert!(!mods_disabled[0].is_enabled());

    profiles::set_mod_enabled(&e.paths, profiles::DEFAULT_ID, "togglable", true).unwrap();
    let mods_enabled = sidecar::group(&e.paths.addons);
    assert!(mods_enabled[0].is_enabled());

    assert!(matches!(
        profiles::set_mod_enabled(&e.paths, profiles::DEFAULT_ID, "missing-mod", true),
        Err(ProfileError::ModNotFound(_))
    ));

    // Unmanaged VPK placed into an overflow shard (`addons2`) of the profile is counted and toggleable.
    let profile_dir = profiles::folder_of(&e.paths, profiles::DEFAULT_ID).unwrap();
    let shard2 = addons::shard_dir(&profile_dir, 2).unwrap();
    fs::create_dir_all(&shard2).unwrap();
    fs::write(shard2.join("pak01_dir.vpk"), b"overflow-vpk").unwrap();

    let summary = profiles::inspect_profile(&e.paths, profiles::DEFAULT_ID).unwrap();
    assert_eq!(summary.mods.len(), 2);
    profiles::set_mod_enabled(&e.paths, profiles::DEFAULT_ID, "file:pak01_dir.vpk", false).unwrap();
    assert!(shard2.join("pak01_dir.vpk.disabled").is_file());
}

#[test]
fn switch_preserves_per_profile_gameinfo_snapshot() {
    if !profiles::supported() {
        return;
    }
    let e = env();
    let _ = profiles::load(&e.paths).unwrap();
    save_active_gameinfo(&e.paths, Some(GameinfoPresetKind::Stock)).unwrap();

    let high = profiles::create(&e.paths, "CompLock").unwrap();
    profiles::switch(&e.paths, &high.id).unwrap();

    let edited_gameinfo = MINIMAL_GAMEINFO.replace("\"1.77\"", "\"2.15\"");
    fs::write(&e.paths.gameinfo, &edited_gameinfo).unwrap();
    save_active_gameinfo(&e.paths, Some(GameinfoPresetKind::CompLock)).unwrap();

    // Switching back to default restores stock r_aspectratio; switching back to CompLock restores 2.15.
    profiles::switch(&e.paths, profiles::DEFAULT_ID).unwrap();
    assert!(
        fs::read_to_string(&e.paths.gameinfo)
            .unwrap()
            .contains("\"1.77\"")
    );
    assert_eq!(
        load_profile_gameinfo(&e.paths, &high.id).map(|s| s.preset),
        Some(GameinfoPresetKind::CompLock)
    );

    profiles::switch(&e.paths, &high.id).unwrap();
    assert!(
        fs::read_to_string(&e.paths.gameinfo)
            .unwrap()
            .contains("\"2.15\"")
    );
}

#[test]
fn staging_and_interchange_round_trip_into_profile() {
    if !profiles::supported() {
        return;
    }
    let e = env();
    install_test_mod(&e, "portable");
    let _ = profiles::load(&e.paths).unwrap();

    let bundle_root = e.work.join("exports");
    fs::create_dir_all(&bundle_root).unwrap();
    let exported = interchange::export_into_with_profile(
        &e.paths.addons,
        &bundle_root,
        Some("Portable Profile"),
        &|_| None,
    )
    .unwrap();
    assert!(exported.root.is_dir());

    let staged = profiles::staging_dir(&e.paths).unwrap();
    interchange::import_into(&exported.root, &staged, &e.paths, || false, &|_| None).unwrap();

    // Invalid name refuses without deleting staged dir, so caller can retry.
    assert!(matches!(
        profiles::commit_staged(&e.paths, &staged, ""),
        Err(ProfileError::BadName(_))
    ));
    assert!(staged.is_dir());

    // Arbitrary non-staging folder cannot be promoted as staged.
    let outside = e.work.join("not-staged");
    fs::create_dir_all(&outside).unwrap();
    assert!(matches!(
        profiles::commit_staged(&e.paths, &outside, "BadSource"),
        Err(ProfileError::Unknown)
    ));

    let committed = profiles::commit_staged_with_description(
        &e.paths,
        &staged,
        "Imported",
        Some("From bundle"),
    )
    .unwrap();
    assert!(!staged.exists());
    assert_eq!(committed.name, "Imported");
    assert_eq!(profiles::mod_count(&e.paths, &committed.id), 1);
}

#[test]
fn declarative_setup_keeps_addons_plain_and_duplicate_is_zero_copy() {
    let e = env();
    install_test_mod(&e, "alpha");

    let loaded = profiles::load(&e.paths).unwrap();
    assert_eq!(loaded.active, profiles::DEFAULT_ID);

    let meta = fs::symlink_metadata(&e.paths.addons).unwrap();
    assert!(meta.is_dir());
    assert!(!meta.file_type().is_symlink());
    assert!(
        e.paths
            .addons
            .with_file_name(".shiv")
            .join("profiles/state.json")
            .is_file()
    );
    assert!(
        profiles::profile_manifest_path(&e.paths, profiles::DEFAULT_ID)
            .unwrap()
            .is_file()
    );

    let vault_before = profiles::vault_disk_bytes(&e.paths);
    assert!(vault_before > 0);

    let copy = profiles::duplicate(&e.paths, profiles::DEFAULT_ID, "Zero Copy").unwrap();
    assert_eq!(profiles::vault_disk_bytes(&e.paths), vault_before);
    assert_eq!(profiles::mod_count(&e.paths, &copy.id), 1);
}

#[test]
fn delete_reclaims_unreferenced_blobs_while_preserving_shared_blobs() {
    let e = env();
    install_test_mod(&e, "shared");
    let _ = profiles::load(&e.paths).unwrap();
    let shared_bytes = profiles::vault_disk_bytes(&e.paths);
    assert!(shared_bytes > 0);

    let extra = profiles::create(&e.paths, "Extra").unwrap();
    profiles::switch(&e.paths, &extra.id).unwrap();
    install_test_mod(&e, "exclusive");
    profiles::sync_active(&e.paths).unwrap();

    let with_exclusive = profiles::vault_disk_bytes(&e.paths);
    assert!(with_exclusive > shared_bytes);

    profiles::switch(&e.paths, profiles::DEFAULT_ID).unwrap();
    profiles::delete(&e.paths, &extra.id).unwrap();

    assert_eq!(profiles::vault_disk_bytes(&e.paths), shared_bytes);
    assert!(e.paths.addons.join("pak01_dir.vpk").is_file());
    assert!(
        !profiles::profile_manifest_path(&e.paths, &extra.id)
            .unwrap()
            .exists()
    );
}

#[test]
fn set_mod_enabled_on_inactive_profile_updates_manifest_and_takes_effect_on_switch() {
    let e = env();
    install_test_mod(&e, "alpha");
    let _ = profiles::load(&e.paths).unwrap();

    let alt = profiles::create(&e.paths, "Alt").unwrap();
    profiles::switch(&e.paths, &alt.id).unwrap();
    install_test_mod(&e, "beta");
    profiles::switch(&e.paths, profiles::DEFAULT_ID).unwrap();

    // Active default profile keeps alpha enabled while inactive alt flips beta off.
    profiles::set_mod_enabled(&e.paths, &alt.id, "beta", false).unwrap();
    assert!(e.paths.addons.join("pak01_dir.vpk").is_file());
    let alt_summary = profiles::inspect_profile(&e.paths, &alt.id).unwrap();
    assert_eq!(alt_summary.enabled_mods, 0);

    profiles::switch(&e.paths, &alt.id).unwrap();
    assert!(e.paths.addons.join("pak01_dir.vpk.disabled").is_file());
    assert!(!e.paths.addons.join("pak01_dir.vpk").exists());

    // Flip back to enabled while inactive, then switch back to verify re-enable.
    profiles::switch(&e.paths, profiles::DEFAULT_ID).unwrap();
    profiles::set_mod_enabled(&e.paths, &alt.id, "beta", true).unwrap();
    profiles::switch(&e.paths, &alt.id).unwrap();
    assert!(e.paths.addons.join("pak01_dir.vpk").is_file());
}

#[cfg(unix)]
#[test]
fn legacy_symlink_profiles_migrate_transparently_with_dedup_shards_and_gameinfo() {
    let root = tempdir().unwrap();
    let paths = GamePaths::from_root(root.path().join("Deadlock"));
    let citadel = paths.addons.parent().unwrap();
    fs::create_dir_all(citadel.join("cfg")).unwrap();
    fs::write(&paths.gameinfo, MINIMAL_GAMEINFO).unwrap();

    let legacy_root = citadel.join("shiv_profiles");
    let def_dir = legacy_root.join("default");
    let comp_dir = legacy_root.join("comp");
    let def_shard2 = def_dir.join(".shards").join("addons2");
    fs::create_dir_all(def_dir.join(".shiv")).unwrap();
    fs::create_dir_all(def_shard2.join(".shiv")).unwrap();
    fs::create_dir_all(comp_dir.join(".shiv")).unwrap();

    let shared_payload = b"shared-vpk-payload-for-dedup-test";
    let overflow_payload = b"overflow-shard-vpk-payload";
    let comp_only_payload = b"comp-exclusive-vpk-payload";

    fs::write(def_dir.join("pak01_dir.vpk"), shared_payload).unwrap();
    sidecar::write(
        &def_dir,
        &sidecar::Sidecar {
            mod_id: "mod-shared".into(),
            name: "Shared Mod".into(),
            version: Some("1.0".into()),
            version_label: None,
            thumbnail_url: None,
            vpks: vec!["pak01_dir.vpk".into()],
            nsfw: None,
            hero: None,
            category: None,
            notes: None,
            source: None,
            stamps: None,
            unverified: None,
            files: None,
            position_locked: None,
        },
    )
    .unwrap();

    fs::write(def_shard2.join("pak01_dir.vpk"), overflow_payload).unwrap();
    sidecar::write(
        &def_shard2,
        &sidecar::Sidecar {
            mod_id: "mod-overflow".into(),
            name: "Overflow Mod".into(),
            version: None,
            version_label: None,
            thumbnail_url: None,
            vpks: vec!["pak01_dir.vpk".into()],
            nsfw: None,
            hero: None,
            category: None,
            notes: None,
            source: None,
            stamps: None,
            unverified: None,
            files: None,
            position_locked: None,
        },
    )
    .unwrap();

    fs::write(comp_dir.join("pak01_dir.vpk"), shared_payload).unwrap();
    fs::write(comp_dir.join("pak02_dir.vpk"), comp_only_payload).unwrap();
    sidecar::write(
        &comp_dir,
        &sidecar::Sidecar {
            mod_id: "mod-shared".into(),
            name: "Shared Mod".into(),
            version: Some("1.0".into()),
            version_label: None,
            thumbnail_url: None,
            vpks: vec!["pak01_dir.vpk".into()],
            nsfw: None,
            hero: None,
            category: None,
            notes: None,
            source: None,
            stamps: None,
            unverified: None,
            files: None,
            position_locked: None,
        },
    )
    .unwrap();

    let def_gi = ProfileGameinfo {
        preset: GameinfoPresetKind::from(Tier::Pretty),
        entries: vec![ConfigEntry {
            path: vec!["ConVars".into(), "r_aspectratio".into()],
            value: Some("1.77".into()),
        }],
    };
    let comp_gi = ProfileGameinfo {
        preset: GameinfoPresetKind::CompLock,
        entries: vec![ConfigEntry {
            path: vec!["ConVars".into(), "r_aspectratio".into()],
            value: Some("2.15".into()),
        }],
    };
    fs::create_dir_all(
        def_dir
            .join(".shiv")
            .join("backup")
            .join("reset")
            .join("mod-shared")
            .join("1"),
    )
    .unwrap();
    fs::write(
        def_dir
            .join(".shiv")
            .join("backup")
            .join("reset")
            .join("mod-shared")
            .join("1")
            .join("pak01_dir.vpk"),
        b"reset-backup-vpk",
    )
    .unwrap();
    fs::write(
        def_dir.join(".shiv").join("gameinfo.json"),
        br#"{"preset":"pretty"}"#,
    )
    .unwrap();

    fs::write(
        def_dir.join(".shiv").join("gameinfo-profile.json"),
        serde_json::to_vec(&def_gi).unwrap(),
    )
    .unwrap();
    fs::write(
        comp_dir.join(".shiv").join("gameinfo-profile.json"),
        serde_json::to_vec(&comp_gi).unwrap(),
    )
    .unwrap();

    fs::write(
        legacy_root.join("profiles.json"),
        br#"{"profiles":[{"id":"default","name":"Default","description":"Main"},{"id":"comp","name":"Comp","description":"Tourney"}]}"#,
    )
    .unwrap();

    std::os::unix::fs::symlink(Path::new("shiv_profiles/default"), &paths.addons).unwrap();
    std::os::unix::fs::symlink(
        Path::new("shiv_profiles/default/.shards/addons2"),
        addons::shard_dir(&paths.addons, 2).unwrap(),
    )
    .unwrap();

    let loaded = profiles::load(&paths).unwrap();
    assert_eq!(loaded.active, "default");
    assert_eq!(loaded.profiles.len(), 2);
    assert_eq!(loaded.profiles[0].description.as_deref(), Some("Main"));
    assert_eq!(loaded.profiles[1].description.as_deref(), Some("Tourney"));

    let addons_meta = fs::symlink_metadata(&paths.addons).unwrap();
    assert!(addons_meta.is_dir());
    assert!(!addons_meta.file_type().is_symlink());
    let addons2 = addons::shard_dir(&paths.addons, 2).unwrap();
    let addons2_meta = fs::symlink_metadata(&addons2).unwrap();
    assert!(addons2_meta.is_dir());
    assert!(!addons2_meta.file_type().is_symlink());
    assert!(addons2.join("pak01_dir.vpk").is_file());

    assert!(!legacy_root.exists());
    assert!(
        profiles::profile_manifest_path(&paths, "default")
            .unwrap()
            .is_file()
    );
    assert!(
        profiles::profile_manifest_path(&paths, "comp")
            .unwrap()
            .is_file()
    );

    let expected_unique_bytes =
        (shared_payload.len() + overflow_payload.len() + comp_only_payload.len()) as u64;
    assert_eq!(profiles::vault_disk_bytes(&paths), expected_unique_bytes);

    let blobs_root = citadel.join(".shiv").join("blobs");
    let mut blob_count = 0usize;
    for prefix in fs::read_dir(&blobs_root).unwrap().flatten() {
        if prefix.file_type().unwrap().is_dir() {
            blob_count += fs::read_dir(prefix.path()).unwrap().count();
        }
    }
    assert_eq!(blob_count, 3);

    assert_eq!(load_profile_gameinfo(&paths, "default"), Some(def_gi));
    assert_eq!(load_profile_gameinfo(&paths, "comp"), Some(comp_gi));

    assert_eq!(
        fs::read(
            paths
                .addons
                .join(".shiv")
                .join("backup")
                .join("reset")
                .join("mod-shared")
                .join("1")
                .join("pak01_dir.vpk")
        )
        .unwrap(),
        b"reset-backup-vpk"
    );
    assert_eq!(
        fs::read(paths.addons.join(".shiv").join("gameinfo.json")).unwrap(),
        br#"{"preset":"pretty"}"#
    );

    profiles::switch(&paths, "comp").unwrap();
    assert_eq!(profiles::mod_count(&paths, "comp"), 2);
    assert!(
        fs::read_to_string(&paths.gameinfo)
            .unwrap()
            .contains("\"2.15\"")
    );
    assert!(!addons2.exists());
}

#[cfg(unix)]
#[test]
fn foreign_symlink_addons_is_refused_without_touching_disk() {
    let root = tempdir().unwrap();
    let paths = GamePaths::from_root(root.path().join("Deadlock"));
    let citadel = paths.addons.parent().unwrap();
    fs::create_dir_all(citadel).unwrap();
    let external = root.path().join("external_mods");
    fs::create_dir_all(&external).unwrap();
    fs::write(external.join("pak01_dir.vpk"), b"keep-external").unwrap();

    std::os::unix::fs::symlink(&external, &paths.addons).unwrap();
    let err = profiles::load(&paths).unwrap_err();
    assert!(matches!(err, ProfileError::ForeignLink(p) if p == paths.addons));
    assert!(
        fs::symlink_metadata(&paths.addons)
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert_eq!(
        fs::read(external.join("pak01_dir.vpk")).unwrap(),
        b"keep-external"
    );
    assert!(!citadel.join(".shiv/profiles/state.json").exists());
}

#[test]
fn export_portable_strips_local_records_integrity_and_warns_on_non_gb_mods() {
    let e = env();
    install_test_mod(&e, "gb-exact");
    install_test_mod(&e, "gb-legacy");
    install_test_mod(&e, "local-mod");
    let _ = profiles::load(&e.paths).unwrap();

    let edited_gameinfo = MINIMAL_GAMEINFO.replace("\"1.77\"", "\"2.15\"");
    fs::write(&e.paths.gameinfo, &edited_gameinfo).unwrap();
    save_active_gameinfo(&e.paths, Some(GameinfoPresetKind::CompLock)).unwrap();

    let (doc, warnings) = profiles::export_portable(
        &e.paths,
        profiles::DEFAULT_ID,
        &|mod_id| match mod_id {
            "gb-exact" => Some(PortableOrigin {
                submission_id: 111_222,
                file_id: Some(333_444),
                is_audio: false,
                file_label: Some("Main".into()),
                original_file_name: Some("skin_red.vpk".into()),
            }),
            "gb-legacy" => Some(PortableOrigin {
                submission_id: 555_666,
                file_id: None,
                is_audio: true,
                file_label: None,
                original_file_name: None,
            }),
            _ => None,
        },
        true,
        false,
    )
    .unwrap();

    assert_eq!(warnings.len(), 1);
    assert!(warnings[0].contains("Mod local-mod"));
    assert_eq!(doc.mods.len(), 2);

    assert!(matches!(
        &doc.mods[0].mod_ref,
        ModRef::GameBanana {
            submission_id: 111_222,
            file_id: 333_444,
            section: Some(s),
            vpk_index: Some(0),
            vpk_stem: Some(stem),
        } if s == "Mod" && stem == "skin_red"
    ));
    assert!(matches!(
        &doc.mods[1].mod_ref,
        ModRef::GameBanana {
            submission_id: 555_666,
            file_id: 0,
            section: Some(s),
            ..
        } if s == "Sound"
    ));

    let shiv_ext = doc.shiv_extension().unwrap();
    assert!(shiv_ext.local.is_none());
    assert_eq!(
        shiv_ext.gameinfo.as_ref().map(|g| g.preset),
        Some(GameinfoPresetKind::CompLock)
    );
    let keys: BTreeSet<&str> = shiv_ext.integrity.keys().map(String::as_str).collect();
    assert_eq!(keys, BTreeSet::from(["111222", "555666"]));
    assert!(shiv_ext.integrity.values().all(|h| h.len() == 64));

    assert_eq!(
        doc.mods[0]
            .hint
            .as_ref()
            .and_then(|h| h.file_label.as_deref()),
        Some("Main")
    );
    assert_eq!(
        doc.mods[1]
            .hint
            .as_ref()
            .and_then(|h| h.file_label.as_deref()),
        None
    );

    let code = encode_share_code(&doc, EncodeMode::PortableShare).unwrap();
    let decoded = decode_share_code(&code).unwrap();
    assert_eq!(decoded.mods.len(), 2);
}

#[test]
fn switch_with_permit_and_materialize_active_do_not_deadlock_under_held_guard() {
    let e = env();
    install_test_mod(&e, "alpha");

    // Uninitialized fresh directory + held InstallGuard -> materialize_active reuses caller permit.
    {
        let guard = InstallGuard::acquire(&e.paths.addons).unwrap();
        profiles::materialize_active(&e.paths, guard.permit()).unwrap();
    }
    assert_eq!(profiles::mod_count(&e.paths, profiles::DEFAULT_ID), 1);

    let alt = profiles::create(&e.paths, "Alt").unwrap();
    profiles::switch(&e.paths, &alt.id).unwrap();
    install_test_mod(&e, "beta");
    profiles::switch(&e.paths, profiles::DEFAULT_ID).unwrap();

    // Initialized normal state + held InstallGuard -> materialize_active & switch_with_permit succeed.
    {
        let guard = InstallGuard::acquire(&e.paths.addons).unwrap();
        profiles::materialize_active(&e.paths, guard.permit()).unwrap();
        profiles::switch_with_permit(&e.paths, &alt.id, guard.permit()).unwrap();
    }

    assert_eq!(profiles::load(&e.paths).unwrap().active, alt.id);
    let live = sidecar::group(&e.paths.addons);
    assert_eq!(live.len(), 1);
    assert_eq!(live[0].sidecar.as_ref().unwrap().mod_id, "beta");
}

#[test]
fn switch_with_permit_and_materialize_active_recover_switching_sentinel_under_held_guard() {
    let e = env();
    install_test_mod(&e, "alpha");
    let _ = profiles::load(&e.paths).unwrap();

    let alt = profiles::create(&e.paths, "Alt").unwrap();
    profiles::switch(&e.paths, &alt.id).unwrap();
    install_test_mod(&e, "beta");

    let third = profiles::create(&e.paths, "Third").unwrap();
    profiles::switch(&e.paths, &third.id).unwrap();
    install_test_mod(&e, "gamma");
    profiles::switch(&e.paths, profiles::DEFAULT_ID).unwrap();

    let sentinel = e
        .paths
        .addons
        .with_file_name(".shiv")
        .join("profiles")
        .join(".switching");

    // Crash mid-switch toward `alt` while caller holds InstallGuard -> materialize_active recovers.
    fs::write(e.paths.addons.join("pak99_dir.vpk"), b"stray-mid-switch").unwrap();
    fs::write(&sentinel, alt.id.as_bytes()).unwrap();
    {
        let guard = InstallGuard::acquire(&e.paths.addons).unwrap();
        profiles::materialize_active(&e.paths, guard.permit()).unwrap();
    }
    assert!(!sentinel.exists());
    assert!(!e.paths.addons.join("pak99_dir.vpk").exists());
    assert_eq!(profiles::load(&e.paths).unwrap().active, alt.id);

    // Crash mid-switch toward `third`, then caller holds InstallGuard and calls switch_with_permit -> recovers & switches to default.
    fs::write(e.paths.addons.join("pak98_dir.vpk"), b"stray-mid-switch-2").unwrap();
    fs::write(&sentinel, third.id.as_bytes()).unwrap();
    {
        let guard = InstallGuard::acquire(&e.paths.addons).unwrap();
        profiles::switch_with_permit(&e.paths, profiles::DEFAULT_ID, guard.permit()).unwrap();
    }
    assert!(!sentinel.exists());
    assert!(!e.paths.addons.join("pak98_dir.vpk").exists());
    assert_eq!(
        profiles::load(&e.paths).unwrap().active,
        profiles::DEFAULT_ID
    );
    let live = sidecar::group(&e.paths.addons);
    assert_eq!(live.len(), 1);
    assert_eq!(live[0].sidecar.as_ref().unwrap().mod_id, "alpha");
}

#[cfg(unix)]
#[test]
fn permit_entrypoints_fail_fast_on_live_legacy_symlink_instead_of_deadlocking() {
    let root = tempdir().unwrap();
    let paths = GamePaths::from_root(root.path().join("Deadlock"));
    let citadel = paths.addons.parent().unwrap();
    let legacy_root = citadel.join("shiv_profiles");
    let def_dir = legacy_root.join("default");
    let comp_dir = legacy_root.join("comp");
    fs::create_dir_all(def_dir.join(".shiv")).unwrap();
    fs::create_dir_all(comp_dir.join(".shiv")).unwrap();
    std::os::unix::fs::symlink(Path::new("shiv_profiles/default"), &paths.addons).unwrap();

    {
        let guard = InstallGuard::acquire(&paths.addons).unwrap();
        let err1 = profiles::materialize_active(&paths, guard.permit()).unwrap_err();
        assert!(matches!(
            err1,
            ProfileError::Install(inner) if matches!(*inner, InstallError::AlreadyInstalling)
        ));
        let err2 = profiles::switch_with_permit(&paths, "comp", guard.permit()).unwrap_err();
        assert!(matches!(
            err2,
            ProfileError::Install(inner) if matches!(*inner, InstallError::AlreadyInstalling)
        ));
    }

    assert!(
        fs::symlink_metadata(&paths.addons)
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert!(legacy_root.is_dir());
}

#[test]
fn export_interchange_profile_exports_inactive_profile_without_switching() {
    let e = env();
    install_test_mod(&e, "alpha");
    let _ = profiles::load(&e.paths).unwrap();

    let alt = profiles::create(&e.paths, "Alt Loadout").unwrap();
    profiles::switch(&e.paths, &alt.id).unwrap();

    // Multi-chunk VPK mod on shard 1, disabled mod on shard 1, and overflow mod on shard 2.
    let beta_zip = e.work.join("beta.zip");
    let beta_dir_bytes = b"beta-dir-vpk-payload";
    let beta_chunk_bytes = b"beta-chunk-000-payload";
    {
        let mut z = zip::ZipWriter::new(fs::File::create(&beta_zip).unwrap());
        z.start_file("pak01_dir.vpk", SimpleFileOptions::default())
            .unwrap();
        z.write_all(beta_dir_bytes).unwrap();
        z.start_file("pak01_000.vpk", SimpleFileOptions::default())
            .unwrap();
        z.write_all(beta_chunk_bytes).unwrap();
        z.finish().unwrap();
    }
    install::install(&beta_zip, meta("beta"), &e.paths).unwrap();

    let gamma_bytes = b"vpk-gamma";
    install_test_mod(&e, "gamma");
    profiles::set_mod_enabled(&e.paths, &alt.id, "gamma", false).unwrap();

    let shard2 = addons::shard_dir(&e.paths.addons, 2).unwrap();
    fs::create_dir_all(&shard2).unwrap();
    let delta_bytes = b"delta-overflow-shard-vpk";
    fs::write(shard2.join("pak01_dir.vpk"), delta_bytes).unwrap();
    sidecar::write(
        &shard2,
        &sidecar::Sidecar {
            mod_id: "delta".into(),
            name: "Mod delta".into(),
            version: None,
            version_label: None,
            thumbnail_url: None,
            vpks: vec!["pak01_dir.vpk".into()],
            nsfw: None,
            hero: None,
            category: None,
            notes: None,
            source: None,
            stamps: None,
            unverified: None,
            files: None,
            position_locked: None,
        },
    )
    .unwrap();

    // Switch back to default so `alt` is inactive and live addons only holds `alpha`.
    profiles::switch(&e.paths, profiles::DEFAULT_ID).unwrap();
    assert_eq!(
        profiles::load(&e.paths).unwrap().active,
        profiles::DEFAULT_ID
    );
    assert!(!shard2.exists());

    let bundle_dest = e.work.join("inactive-bundle");
    fs::create_dir_all(&bundle_dest).unwrap();
    let report = profiles::export_interchange_profile(
        &e.paths,
        &alt.id,
        &bundle_dest,
        Some(&alt.name),
        vec![interchange::InterchangeProfile {
            key: alt.id.clone(),
            name: alt.name.clone(),
            active: true,
            description: None,
            mods: Vec::new(),
            crosshair_key: None,
            autoexec: None,
        }],
        Vec::new(),
        &|mod_id| {
            (mod_id == "beta").then(|| interchange::RemoteRef {
                submission_id: "9001".into(),
                is_audio: false,
            })
        },
    )
    .unwrap();

    // Active profile and live addons remain completely untouched.
    assert_eq!(
        profiles::load(&e.paths).unwrap().active,
        profiles::DEFAULT_ID
    );
    let live = sidecar::group_all_shards(&e.paths.addons);
    assert_eq!(live.len(), 1);
    assert_eq!(live[0].sidecar.as_ref().unwrap().mod_id, "alpha");
    assert!(!shard2.exists());

    assert_eq!(report.exported.len(), 3);
    assert!(report.skipped.is_empty());

    let (_dir, manifest) = interchange::read_manifest(&bundle_dest).unwrap();
    assert_eq!(manifest.mods.len(), 3);
    assert_eq!(manifest.profiles.len(), 1);
    assert_eq!(manifest.profiles[0].mods.len(), 3);
    assert_eq!(
        manifest
            .source
            .as_ref()
            .and_then(|s| s.profile_name.as_deref()),
        Some("Alt Loadout")
    );

    let beta_entry = manifest.mods.iter().find(|m| m.name == "Mod beta").unwrap();
    assert!(beta_entry.enabled);
    assert_eq!(beta_entry.key, "gamebanana:mod:9001");
    assert_eq!(beta_entry.files.len(), 2);
    for file_ref in &beta_entry.files {
        let on_disk = interchange::bundle_file(&bundle_dest, &file_ref.path).unwrap();
        let bytes = fs::read(&on_disk).unwrap();
        if file_ref.name.ends_with("_dir.vpk") {
            assert_eq!(bytes, beta_dir_bytes);
        } else {
            assert_eq!(bytes, beta_chunk_bytes);
        }
    }

    let gamma_entry = manifest
        .mods
        .iter()
        .find(|m| m.name == "Mod gamma")
        .unwrap();
    assert!(!gamma_entry.enabled);
    let gamma_path = interchange::bundle_file(&bundle_dest, &gamma_entry.files[0].path).unwrap();
    assert_eq!(fs::read(&gamma_path).unwrap(), gamma_bytes);

    let delta_entry = manifest
        .mods
        .iter()
        .find(|m| m.name == "Mod delta")
        .unwrap();
    assert!(delta_entry.enabled);
    let delta_path = interchange::bundle_file(&bundle_dest, &delta_entry.files[0].path).unwrap();
    assert_eq!(fs::read(&delta_path).unwrap(), delta_bytes);

    let preview = interchange::inspect(&bundle_dest).unwrap();
    assert_eq!(preview.mod_count, 3);
    assert_eq!(preview.enabled_count, 2);
}

#[test]
fn commit_imported_profile_preserves_order_checks_sha256_and_skips_missing_vault_blobs() {
    let e = env();
    install_test_mod(&e, "vault-mod");
    let _ = profiles::load(&e.paths).unwrap();
    profiles::sync_active(&e.paths).unwrap();

    let default_manifest = profiles::profile_manifest_path(&e.paths, profiles::DEFAULT_ID).unwrap();
    let default_doc = shiv_core::modprofile::read_file(&default_manifest).unwrap();
    let vault_rec = default_doc
        .shiv_extension()
        .and_then(|s| s.local)
        .unwrap()
        .mods
        .into_iter()
        .find(|m| m.mod_id == "vault-mod")
        .unwrap();

    let staged = profiles::staging_dir(&e.paths).unwrap();
    let staged_paths = GamePaths {
        addons: staged.clone(),
        ..e.paths.clone()
    };
    let dl_src = e.work.join("dl-mod.vpk");
    fs::write(&dl_src, b"downloaded-mod-vpk").unwrap();
    {
        let guard = InstallGuard::acquire(&staged).unwrap();
        install::install_files(
            &[dl_src],
            ModMeta {
                mod_id: "dl-mod".into(),
                name: "Downloaded Mod".into(),
                version: Some("1.0".into()),
                version_label: None,
                thumbnail_url: None,
                nsfw: false,
                hero: None,
                category: None,
            },
            &staged_paths,
            || false,
            guard.permit(),
        )
        .unwrap();
    }

    let mut missing_vault_rec = vault_rec.clone();
    missing_vault_rec.mod_id = "missing-vault-mod".into();
    missing_vault_rec.name = "Missing Vault Mod".into();
    missing_vault_rec.blobs[0].dir_blob = "0".repeat(64);

    let entries = vec![
        profiles::ImportedProfileEntry::Vault {
            record: vault_rec,
            enabled: false,
        },
        profiles::ImportedProfileEntry::Staged {
            mod_id: "dl-mod".into(),
            display_name: "Downloaded Mod".into(),
            enabled: true,
            expected_sha256: Some("f".repeat(64)),
        },
        profiles::ImportedProfileEntry::Vault {
            record: missing_vault_rec,
            enabled: true,
        },
    ];

    let gi = profiles::ProfileGameinfo {
        preset: GameinfoPresetKind::CompLock,
        entries: vec![],
    };
    let (created, warnings) = profiles::commit_imported_profile(
        &e.paths,
        &staged,
        "Imported Mix",
        Some("ordered"),
        &entries,
        Some(gi),
    )
    .unwrap();

    assert!(!staged.exists());
    assert_eq!(warnings.len(), 2);
    assert!(warnings[0].contains("Downloaded Mod"));
    assert!(warnings[1].contains("Missing Vault Mod"));

    let created_manifest = profiles::profile_manifest_path(&e.paths, &created.id).unwrap();
    let doc = shiv_core::modprofile::read_file(&created_manifest).unwrap();
    let local_mods = doc.shiv_extension().unwrap().local.unwrap().mods;
    let ids: Vec<&str> = local_mods.iter().map(|m| m.mod_id.as_str()).collect();
    assert_eq!(ids, vec!["vault-mod", "dl-mod"]);
    assert!(!local_mods[0].enabled);
    assert!(local_mods[1].enabled);

    // discard_staged cleans up read-only files in a staged directory.
    let to_discard = profiles::staging_dir(&e.paths).unwrap();
    let ro_file = to_discard.join("pak01_dir.vpk");
    fs::write(&ro_file, b"ro").unwrap();
    let mut perms = fs::metadata(&ro_file).unwrap().permissions();
    perms.set_readonly(true);
    fs::set_permissions(&ro_file, perms).unwrap();
    profiles::discard_staged(&e.paths, &to_discard).unwrap();
    assert!(!to_discard.exists());
}
