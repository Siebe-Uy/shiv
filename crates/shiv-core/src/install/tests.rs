use std::collections::BTreeSet;
#[cfg(unix)]
use std::time::{SystemTime, UNIX_EPOCH};

use super::*;

#[cfg(unix)]
#[test]
fn the_install_lock_is_held_until_the_guard_drops() {
    use std::os::unix::io::AsRawFd;

    struct Tmp(PathBuf);
    impl Drop for Tmp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock")
        .as_nanos();
    let make = |label: &str| {
        let dir =
            std::env::temp_dir().join(format!("shiv-lock-{}-{stamp}-{label}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        Tmp(dir)
    };
    let here = make("here");
    let there = make("there");
    let guard = InstallGuard::acquire(&here.0).unwrap();
    let held = std::fs::File::options()
        .read(true)
        .write(true)
        .open(here.0.join(".shiv/lock"))
        .unwrap();
    // SAFETY: `held` is the lock file this guard already holds, and
    // LOCK_NB returns instead of waiting.
    let blocked = unsafe { super::flock(held.as_raw_fd(), super::LOCK_EX | super::LOCK_NB) };
    assert_ne!(blocked, 0);
    std::fs::create_dir_all(there.0.join(".shiv")).unwrap();
    let free = std::fs::File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(there.0.join(".shiv/lock"))
        .unwrap();
    // SAFETY: `free` is a different install's lock file, opened above.
    let other = unsafe { super::flock(free.as_raw_fd(), super::LOCK_EX | super::LOCK_NB) };
    assert_eq!(other, 0);
    // SAFETY: `free` is the descriptor locked just above.
    let _ = unsafe { super::flock(free.as_raw_fd(), super::LOCK_UN) };
    drop(guard);
    // SAFETY: `held` is still open, and the guard that locked it is gone.
    let after = unsafe { super::flock(held.as_raw_fd(), super::LOCK_EX | super::LOCK_NB) };
    assert_eq!(after, 0);
    // SAFETY: `held` is the descriptor locked just above.
    let _ = unsafe { super::flock(held.as_raw_fd(), super::LOCK_UN) };
}

#[cfg(unix)]
#[test]
fn a_second_shiv_is_told_the_install_is_already_running() {
    use std::os::unix::io::AsRawFd;

    let dir = std::env::temp_dir().join(format!(
        "shiv-lock-busy-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock")
            .as_nanos()
    ));
    std::fs::create_dir_all(dir.join(".shiv")).unwrap();
    let held = std::fs::File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(dir.join(".shiv/lock"))
        .unwrap();
    // SAFETY: `held` is the lock file just created, and LOCK_NB returns
    // if it were already taken.
    let rc = unsafe { super::flock(held.as_raw_fd(), super::LOCK_EX | super::LOCK_NB) };
    assert_eq!(rc, 0);
    let err = match InstallGuard::acquire(&dir) {
        Err(err) => err,
        Ok(_guard) => panic!("a second shiv took the lock"),
    };
    assert!(matches!(err, InstallError::AlreadyInstalling), "{err}");
    assert_eq!(err.to_string(), "already installing in another shiv");
    // SAFETY: `held` is the descriptor locked just above.
    let _ = unsafe { super::flock(held.as_raw_fd(), super::LOCK_UN) };
    let _ = std::fs::remove_dir_all(&dir);
}

fn old_vpk(file: &str, pak: Option<u32>, enabled: bool, chunks: &[&str]) -> addons::InstalledVpk {
    addons::InstalledVpk {
        file: PathBuf::from(file),
        pak,
        enabled,
        chunks: chunks.iter().map(PathBuf::from).collect(),
    }
}

fn staged_vpk(file: &str, chunks: &[&str]) -> StagedVpk {
    let parent = Path::new(file)
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_default();
    StagedVpk {
        file: PathBuf::from(file),
        original: None,
        sort_name: file.to_ascii_lowercase(),
        chunks: chunks
            .iter()
            .map(|digits| ((*digits).to_owned(), parent.join(format!("{digits}.vpk"))))
            .collect(),
    }
}

fn borrowed(owned: &[addons::InstalledVpk]) -> Vec<&addons::InstalledVpk> {
    owned.iter().collect()
}

#[test]
fn plan_replacement_keeps_the_slot_the_suffix_and_the_chunk_names() {
    let owned_old = [old_vpk(
        "/game/addons/pak02_dir.vpk.disabled",
        Some(2),
        false,
        &["/game/addons/pak02_000.vpk.disabled"],
    )];
    let old: Vec<&addons::InstalledVpk> = owned_old.iter().collect();
    let staged = vec![staged_vpk("/stage/skin.vpk", &["000"])];

    let plan = plan_replacement(&staged, &old).unwrap();

    assert_eq!(
        plan.place,
        vec![
            (
                PathBuf::from("/stage/skin.vpk"),
                PathBuf::from("/game/addons/pak02_dir.vpk.disabled"),
            ),
            (
                PathBuf::from("/stage/000.vpk"),
                PathBuf::from("/game/addons/pak02_000.vpk.disabled"),
            ),
        ],
        "the staged file and its chunks land in the old slots, disabled suffix kept"
    );
    assert_eq!(
        plan.retire,
        vec![
            PathBuf::from("/game/addons/pak02_dir.vpk.disabled"),
            PathBuf::from("/game/addons/pak02_000.vpk.disabled"),
        ],
        "the old file and its chunks retire"
    );
    assert_eq!(
        plan.dir_names,
        vec!["pak02_dir.vpk"],
        "the sidecar lists the enabled name"
    );
}

#[test]
fn plan_replacement_refuses_what_it_cannot_name_safely() {
    let old_of = |file: &str, pak: Option<u32>| vec![old_vpk(file, pak, true, &[])];

    let not_a_vpk = old_of("/game/addons/pak02_dir.txt", Some(2));
    assert!(matches!(
        plan_replacement(&[staged_vpk("/stage/skin.vpk", &[])], &borrowed(&not_a_vpk)),
        Err(InstallError::NotLocal)
    ));

    let no_pak_number = old_of("/game/addons/skin.vpk", None);
    let with_chunks = vec![staged_vpk("/stage/skin.vpk", &["001"])];
    assert!(matches!(
        plan_replacement(&with_chunks, &borrowed(&no_pak_number)),
        Err(InstallError::UnsafePath(_))
    ));

    let one_slot = old_of("/game/addons/skin.vpk", None);
    let two_staged = vec![
        staged_vpk("/stage/a.vpk", &[]),
        staged_vpk("/stage/b.vpk", &[]),
    ];
    assert!(matches!(
        plan_replacement(&two_staged, &borrowed(&one_slot)),
        Err(InstallError::VpkCountMismatch { old: 1, new: 2 })
    ));
}

/// Six of a ten-file pak sit inside a hundred-file pak. Alike (half the
/// local tree) holds; the Jaccard index does not.
#[test]
fn a_small_set_mostly_inside_a_large_one_is_a_look_alike() {
    let local: BTreeSet<String> = (0..10).map(|i| format!("a{i}")).collect();
    let incoming: BTreeSet<String> = (0..6)
        .map(|i| format!("a{i}"))
        .chain((0..94).map(|i| format!("b{i}")))
        .collect();
    assert!(alike(&local, &incoming));
    assert!(!twin(&local, &incoming));
    assert!(look_alike(&local, &incoming));
    assert!(overlap(&local, &incoming) < OVERLAP_THRESHOLD);
}

#[test]
fn uninstall_with_removes_vault_materialized_readonly_hardlinked_vpk_and_preserves_blob() {
    let dir = tempfile::tempdir().unwrap();
    let paths = GamePaths::from_root(dir.path().join("Deadlock"));
    let src_dir = dir.path().join("src");
    fs::create_dir_all(&paths.addons).unwrap();
    fs::create_dir_all(&src_dir).unwrap();

    let payload = b"vault-materialized-vpk-bytes";
    let src_vpk = src_dir.join("pak01_dir.vpk");
    fs::write(&src_vpk, payload).unwrap();

    let guard = InstallGuard::acquire(&paths.addons).unwrap();
    install_files(
        &[src_vpk],
        ModMeta {
            mod_id: "vault-mod".into(),
            name: "Vault Mod".into(),
            version: Some("1.0".into()),
            version_label: None,
            thumbnail_url: None,
            nsfw: false,
            hero: None,
            category: None,
        },
        &paths,
        || false,
        guard.permit(),
    )
    .unwrap();
    drop(guard);

    crate::profiles::load(&paths).unwrap();
    let alt = crate::profiles::create(&paths, "Alt").unwrap();
    crate::profiles::switch(&paths, &alt.id).unwrap();
    crate::profiles::switch(&paths, crate::profiles::DEFAULT_ID).unwrap();

    let citadel = paths.addons.parent().unwrap();
    let doc = crate::modprofile::read_file(
        &crate::profiles::profile_manifest_path(&paths, crate::profiles::DEFAULT_ID).unwrap(),
    )
    .unwrap();
    let blob_sha = &doc.shiv_extension().unwrap().local.unwrap().mods[0].blobs[0].dir_blob;
    let blob_path = crate::profiles::vault::blob_path(citadel, blob_sha).unwrap();
    assert!(fs::metadata(&blob_path).unwrap().permissions().readonly());

    // Ensure the installed pak is a read-only hardlink even on reflink-capable filesystems.
    let live_pak = paths.addons.join("pak01_dir.vpk");
    crate::fs_util::remove_file_readonly(&live_pak).unwrap();
    fs::hard_link(&blob_path, &live_pak).unwrap();
    assert!(fs::metadata(&live_pak).unwrap().permissions().readonly());

    let installed = sidecar::group(&paths.addons);
    assert_eq!(installed.len(), 1);
    let guard = InstallGuard::acquire(&paths.addons).unwrap();
    uninstall_with(&installed[0], || false, guard.permit()).unwrap();
    drop(guard);

    assert!(!live_pak.exists());
    assert!(!paths.addons.join(".shiv/vault-mod.json").exists());
    assert_eq!(fs::read(&blob_path).unwrap(), payload);
    assert!(fs::metadata(&blob_path).unwrap().permissions().readonly());
}
