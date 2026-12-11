use super::*;

fn game() -> (tempfile::TempDir, GamePaths) {
    let dir = tempfile::tempdir().unwrap();
    let paths = GamePaths::from_root(dir.path().to_path_buf());
    fs::create_dir_all(paths.addons.parent().unwrap()).unwrap();
    (dir, paths)
}

fn touch(dir: &Path, name: &str) {
    fs::write(dir.join(name), name).unwrap();
}

#[test]
fn a_plain_addons_folder_becomes_the_default_profile() {
    let (_d, paths) = game();
    fs::create_dir(&paths.addons).unwrap();
    touch(&paths.addons, "pak01_dir.vpk");
    let p = load(&paths).unwrap();
    assert_eq!(p.active, "default");
    assert_eq!(p.profiles.len(), 1);
    assert_eq!(p.profiles[0].id, "default");
    assert_eq!(p.profiles[0].name, "Default");
    assert!(p.profiles[0].created_at.is_some());
    assert!(p.profiles[0].last_used.is_some());
    assert!(crate::fs_util::is_dir_link(
        &fs::symlink_metadata(&paths.addons).unwrap()
    ));
    assert!(paths.addons.join("pak01_dir.vpk").is_file());
    assert_eq!(load(&paths).unwrap(), p, "loading again changes nothing");
}

#[test]
fn a_missing_addons_folder_gets_an_empty_default() {
    let (_d, paths) = game();
    assert_eq!(load(&paths).unwrap().active, "default");
    assert!(paths.addons.is_dir());
}

#[test]
fn create_switch_and_isolation() {
    let (_d, paths) = game();
    load(&paths).unwrap();
    touch(&paths.addons, "pak01_dir.vpk");
    let sweaty = create(&paths, "Sweaty Setup").unwrap();
    assert_eq!(sweaty.id, "sweaty-setup");
    switch(&paths, &sweaty.id).unwrap();
    assert!(
        !paths.addons.join("pak01_dir.vpk").exists(),
        "new profile is empty"
    );
    touch(&paths.addons, "pak02_dir.vpk");
    assert_eq!(load(&paths).unwrap().active, "sweaty-setup");
    switch(&paths, "default").unwrap();
    assert!(paths.addons.join("pak01_dir.vpk").is_file());
    assert!(!paths.addons.join("pak02_dir.vpk").exists());
}

#[test]
fn duplicate_copies_files_independently() {
    let (_d, paths) = game();
    load(&paths).unwrap();
    fs::create_dir(paths.addons.join(".shiv")).unwrap();
    touch(&paths.addons, "pak01_dir.vpk");
    touch(&paths.addons.join(".shiv"), "m.json");
    let copy = duplicate(&paths, "default", "Copy").unwrap();
    let copied = folder(&paths, &copy.id);
    assert!(copied.join(".shiv/m.json").is_file());
    fs::write(copied.join("pak01_dir.vpk"), "changed").unwrap();
    assert_eq!(
        fs::read_to_string(paths.addons.join("pak01_dir.vpk")).unwrap(),
        "pak01_dir.vpk"
    );
}

#[test]
fn names_are_validated_and_unique() {
    let (_d, paths) = game();
    load(&paths).unwrap();
    assert!(matches!(
        create(&paths, "  "),
        Err(ProfileError::BadName(_))
    ));
    assert!(matches!(
        create(&paths, &"x".repeat(41)),
        Err(ProfileError::BadName(_))
    ));
    assert!(matches!(
        create(&paths, "default"),
        Err(ProfileError::NameTaken(_))
    ));
    create(&paths, "A/B").unwrap();
    create(&paths, "a b").unwrap(); // slug clash gets a numbered folder
    let ids: Vec<_> = load(&paths)
        .unwrap()
        .profiles
        .into_iter()
        .map(|p| p.id)
        .collect();
    assert_eq!(ids, ["default", "a-b", "a-b-2"]);
}

#[test]
fn rename_and_delete() {
    let (_d, paths) = game();
    load(&paths).unwrap();
    let other = create(&paths, "Other").unwrap();
    rename(&paths, &other.id, "Renamed").unwrap();
    assert!(matches!(
        rename(&paths, &other.id, "default"),
        Err(ProfileError::NameTaken(_))
    ));
    assert!(matches!(
        delete(&paths, "default"),
        Err(ProfileError::DeleteActive)
    ));
    delete(&paths, &other.id).unwrap();
    assert!(!folder(&paths, &other.id).exists());
    assert!(matches!(delete(&paths, "nope"), Err(ProfileError::Unknown)));
}

#[test]
fn a_folder_recreated_by_steam_is_kept_as_its_own_profile() {
    let (_d, paths) = game();
    load(&paths).unwrap();
    touch(&paths.addons, "mine.vpk");
    let other = create(&paths, "Other").unwrap();
    switch(&paths, &other.id).unwrap();
    // Something replaces the link with a real folder.
    crate::fs_util::remove_dir_link(&paths.addons).unwrap();
    fs::create_dir(&paths.addons).unwrap();
    touch(&paths.addons, "stray.vpk");
    let p = load(&paths).unwrap();
    assert!(p.profiles.iter().any(|x| x.name == "Recovered"));
    assert!(folder(&paths, "recovered").join("stray.vpk").is_file());
    assert!(crate::fs_util::is_dir_link(
        &fs::symlink_metadata(&paths.addons).unwrap()
    ));
}

#[test]
fn a_link_we_did_not_make_is_refused() {
    let (dir, paths) = game();
    let elsewhere = dir.path().join("elsewhere");
    fs::create_dir(&elsewhere).unwrap();
    link(&elsewhere, &paths.addons).unwrap();
    assert!(matches!(load(&paths), Err(ProfileError::ForeignLink(_))));
}

#[cfg(unix)]
#[test]
fn relative_symlink_and_hidden_dirs_ignored() {
    let (_d, paths) = game();
    fs::create_dir(&paths.addons).unwrap();
    load(&paths).unwrap();
    assert_eq!(
        fs::read_link(&paths.addons).unwrap(),
        Path::new("shiv_profiles/default")
    );

    let hidden = root(&paths).join(".import-temp");
    fs::create_dir_all(&hidden).unwrap();
    let loaded = load(&paths).unwrap();
    assert_eq!(loaded.profiles.len(), 1);
    assert!(folder_of(&paths, ".import-temp").is_none());
    assert!(folder_of(&paths, "default").is_some());
}

#[test]
fn duplicate_skips_transient_shiv_entries() {
    let (_d, paths) = game();
    load(&paths).unwrap();
    let shiv = paths.addons.join(".shiv");
    fs::create_dir_all(shiv.join("tmp")).unwrap();
    fs::create_dir_all(shiv.join("repair-backups")).unwrap();
    touch(&shiv, "lock");
    touch(&shiv, "m.json");
    touch(&shiv, "interchange.json");
    touch(&shiv.join("tmp"), "partial");
    touch(&shiv.join("repair-backups"), "snap");

    let copy = duplicate(&paths, "default", "Clean Copy").unwrap();
    let copied_shiv = folder(&paths, &copy.id).join(".shiv");
    assert!(copied_shiv.join("m.json").is_file());
    assert!(copied_shiv.join("interchange.json").is_file());
    assert!(!copied_shiv.join("lock").exists());
    assert!(!copied_shiv.join("tmp").exists());
    assert!(!copied_shiv.join("repair-backups").exists());
}

#[test]
fn mod_count_uses_sidecar_groups_and_custom_vpks() {
    let (_d, paths) = game();
    load(&paths).unwrap();
    let dir = folder(&paths, "default");
    touch(&dir, "pak01_dir.vpk");
    touch(&dir, "pak02_dir.vpk");
    touch(&dir, "custom_unmanaged.vpk");
    crate::sidecar::write(
        &dir,
        &crate::sidecar::Sidecar {
            mod_id: "bundled".into(),
            name: "Multi VPK".into(),
            version: None,
            version_label: None,
            thumbnail_url: None,
            vpks: vec!["pak01_dir.vpk".into(), "pak02_dir.vpk".into()],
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
    assert_eq!(mod_count(&paths, "default"), 2);
}

#[test]
fn staging_commit_and_validation() {
    let (_d, paths) = game();
    load(&paths).unwrap();
    let staged = staging_dir(&paths).unwrap();
    touch(&staged, "pak01_dir.vpk");
    assert!(matches!(
        commit_staged(&paths, &staged, "default"),
        Err(ProfileError::NameTaken(_))
    ));
    assert!(staged.exists(), "failed commit keeps staged folder");
    let created = commit_staged(&paths, &staged, "Imported").unwrap();
    assert!(!staged.exists());
    assert_eq!(mod_count(&paths, &created.id), 1);
}

#[test]
fn switch_refuses_when_install_lock_is_held_externally() {
    let (_d, paths) = game();
    load(&paths).unwrap();
    let alt = create(&paths, "Alt").unwrap();
    let shiv = paths.addons.join(".shiv");
    fs::create_dir_all(&shiv).unwrap();
    let lock_file = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(shiv.join("lock"))
        .unwrap();
    assert!(lock_file.try_lock().is_ok());
    assert!(matches!(
        switch(&paths, &alt.id),
        Err(ProfileError::Install(inner))
            if matches!(*inner, crate::install::InstallError::AlreadyInstalling)
    ));
}

#[test]
fn metadata_legacy_migration_update_and_inspect_profile() {
    let (_d, paths) = game();
    load(&paths).unwrap();

    // Legacy index without description / timestamps loads cleanly.
    fs::write(
        root(&paths).join(INDEX),
        br#"{"profiles":[{"id":"default","name":"Default"}]}"#,
    )
    .unwrap();
    let loaded = load(&paths).unwrap();
    assert_eq!(loaded.profiles[0].description, None);
    assert_eq!(loaded.profiles[0].created_at, None);

    let extra = create_with_description(&paths, "Ranked", Some("  Zero\tFX  \n")).unwrap();
    assert_eq!(extra.description.as_deref(), Some("Zero FX"));
    assert!(extra.created_at.is_some());

    assert!(matches!(
        create_with_description(&paths, "Bad", Some(&"a".repeat(201))),
        Err(ProfileError::BadDescription)
    ));
    assert!(matches!(
        create_with_description(&paths, "BadCtrl", Some("hi\u{0007}")),
        Err(ProfileError::BadDescription)
    ));

    let updated = update(&paths, &extra.id, "Ranked Clean", Some("Minimal loadout")).unwrap();
    assert_eq!(updated.name, "Ranked Clean");
    assert_eq!(updated.description.as_deref(), Some("Minimal loadout"));

    switch(&paths, &extra.id).unwrap();
    let reloaded = load(&paths).unwrap();
    let switched_row = reloaded.profiles.iter().find(|p| p.id == extra.id).unwrap();
    assert!(switched_row.last_used.is_some());

    // Inspect orders enabled lowest pak first, disabled last, with byte totals.
    let dir = folder(&paths, &extra.id);
    fs::write(dir.join("pak05_dir.vpk"), vec![1u8; 10]).unwrap();
    fs::write(dir.join("pak02_dir.vpk"), vec![2u8; 20]).unwrap();
    fs::write(dir.join("pak01_dir.vpk.disabled"), vec![3u8; 30]).unwrap();
    let summary = inspect_profile(&paths, &extra.id).unwrap();
    assert_eq!(summary.total_mods, 3);
    assert_eq!(summary.enabled_mods, 2);
    assert_eq!(summary.total_bytes, 60);
    let ordered: Vec<&str> = summary.mods.iter().map(|m| m.name.as_str()).collect();
    assert_eq!(ordered, ["pak02_dir.vpk", "pak05_dir.vpk", "pak01_dir.vpk"]);
}

#[test]
fn diff_summaries_reports_added_removed_and_toggled_mods() {
    let entry = |id: &str, enabled: bool| ProfileModEntry {
        mod_id: id.into(),
        name: id.into(),
        version: None,
        enabled,
        pak_numbers: vec![1],
        size_bytes: 10,
        source_name: None,
        is_audio: false,
    };
    let base = ProfileSummary {
        total_mods: 3,
        enabled_mods: 2,
        total_bytes: 30,
        mods: vec![
            entry("same", true),
            entry("flipped", true),
            entry("only-base", false),
        ],
        gameinfo: None,
    };
    let target = ProfileSummary {
        total_mods: 3,
        enabled_mods: 2,
        total_bytes: 30,
        mods: vec![
            entry("same", true),
            entry("flipped", false),
            entry("only-target", true),
        ],
        gameinfo: None,
    };
    let diff = diff_summaries(&base, &target);
    assert!(!diff.is_empty());
    assert_eq!(diff.added.len(), 1);
    assert_eq!(diff.added[0].mod_id, "only-target");
    assert_eq!(diff.removed.len(), 1);
    assert_eq!(diff.removed[0].mod_id, "only-base");
    assert_eq!(diff.toggled.len(), 1);
    assert_eq!(diff.toggled[0].0.mod_id, "flipped");
    assert!(!diff.toggled[0].0.enabled);
    assert!(diff.toggled[0].1);

    assert!(diff_summaries(&base, &base).is_empty());
}

#[test]
fn set_mod_enabled_toggles_mods_in_active_and_inactive_profiles() {
    let (_d, paths) = game();
    load(&paths).unwrap();
    let alt = create(&paths, "Alt").unwrap();
    let alt_dir = folder(&paths, &alt.id);
    touch(&alt_dir, "pak01_dir.vpk");
    crate::sidecar::write(
        &alt_dir,
        &crate::sidecar::Sidecar {
            mod_id: "m1".into(),
            name: "Mod One".into(),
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
    touch(&alt_dir, "pak02_dir.vpk");

    // Toggle managed mod in inactive profile.
    set_mod_enabled(&paths, &alt.id, "m1", false).unwrap();
    assert!(alt_dir.join("pak01_dir.vpk.disabled").is_file());
    set_mod_enabled(&paths, &alt.id, "m1", true).unwrap();
    assert!(alt_dir.join("pak01_dir.vpk").is_file());

    // Toggle unmanaged mod via `file:<stem>` id.
    set_mod_enabled(&paths, &alt.id, "file:pak02_dir.vpk", false).unwrap();
    assert!(alt_dir.join("pak02_dir.vpk.disabled").is_file());

    // Missing mod returns ModNotFound; unknown profile returns Unknown.
    assert!(matches!(
        set_mod_enabled(&paths, &alt.id, "nope", false),
        Err(ProfileError::ModNotFound(_))
    ));
    assert!(matches!(
        set_mod_enabled(&paths, "nonexistent", "m1", false),
        Err(ProfileError::Unknown)
    ));
}
