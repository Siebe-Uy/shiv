use std::fs;
use std::io::Write;
use std::path::Path;

use shiv_core::addons;
use shiv_core::game::GamePaths;
use shiv_core::install::{self, ModMeta};
use shiv_core::interchange;
use shiv_core::profiles::{
    self, GameinfoPresetKind, ProfileError, load_profile_gameinfo, save_active_gameinfo,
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
