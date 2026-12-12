use std::fs;
use std::path::Path;

use serde_json::json;
use tempfile::tempdir;

use super::*;
use crate::addons;
use crate::complock;
use crate::fs_util::write_atomic;
use crate::install::InstallGuard;
use crate::modprofile::{
    LocalBlobRef, LocalModRecord, LocalProfileState, ModProfileDoc, ModProfileError, ModRef,
    PortableMod, ShivExtension,
};
use crate::mount;
use crate::perf::{self, ConfigEntry};
use crate::profiles::{GameinfoPresetKind, ProfileGameinfo, store, vault};
use crate::sidecar::{self, Sidecar};

const STOCK_GAMEINFO: &str = "\"GameInfo\"\n{\n\tFileSystem\n\t{\n\t\tSearchPaths\n\t\t{\n\t\t\tGame\t\t\t\tcitadel\n\t\t\tGame\t\t\t\tcore\n\t\t}\n\t}\n\tConVars\n\t{\n\t\tfps_max\t\t400\n\t\tr_shadows\t1\n\t}\n}\n";

fn setup_game() -> (tempfile::TempDir, GamePaths) {
    let dir = tempdir().unwrap();
    let paths = GamePaths::from_root(dir.path().join("Deadlock"));
    fs::create_dir_all(&paths.addons).unwrap();
    fs::create_dir_all(paths.gameinfo.parent().unwrap()).unwrap();
    fs::write(&paths.gameinfo, STOCK_GAMEINFO).unwrap();
    mount::fix_addons_mount(&paths).unwrap();
    (dir, paths)
}

fn citadel_of(paths: &GamePaths) -> PathBuf {
    paths.addons.parent().unwrap().to_path_buf()
}

fn make_sidecar(mod_id: &str, name: &str, vpks: Vec<&str>) -> Sidecar {
    Sidecar {
        mod_id: mod_id.to_owned(),
        name: name.to_owned(),
        version: Some("1.0.0".to_owned()),
        version_label: None,
        thumbnail_url: None,
        vpks: vpks.into_iter().map(str::to_owned).collect(),
        nsfw: Some(false),
        hero: Some("Haze".to_owned()),
        category: Some("Skins".to_owned()),
        notes: Some("keep note".to_owned()),
        source: Some("mod.zip".to_owned()),
        stamps: None,
        unverified: None,
        files: Some(vec!["mod.zip".to_owned()]),
        position_locked: Some(true),
    }
}

fn write_blob_bytes(citadel: &Path, work: &Path, name: &str, bytes: &[u8]) -> vault::BlobMeta {
    let tmp = work.join(name);
    fs::write(&tmp, bytes).unwrap();
    vault::ingest_copy(citadel, &tmp).unwrap()
}

fn blob_ref(
    pak: u32,
    shard: u32,
    dir: &vault::BlobMeta,
    chunks: &[&vault::BlobMeta],
) -> LocalBlobRef {
    let chunk_bytes: u64 = chunks.iter().map(|c| c.size_bytes).sum();
    LocalBlobRef {
        dir_blob: dir.sha256.clone(),
        chunk_blobs: chunks.iter().map(|c| c.sha256.clone()).collect(),
        pak_number: pak,
        shard,
        size_bytes: dir.size_bytes + chunk_bytes,
    }
}

fn local_mod(id: &str, enabled: bool, blobs: Vec<LocalBlobRef>) -> LocalModRecord {
    LocalModRecord {
        mod_id: id.to_owned(),
        name: id.to_owned(),
        enabled,
        version: Some("1.0".to_owned()),
        version_label: None,
        thumbnail_url: None,
        nsfw: None,
        hero: None,
        category: None,
        notes: None,
        source: None,
        unverified: None,
        files: None,
        position_locked: None,
        blobs,
    }
}

fn make_doc_with_local(
    id: &str,
    name: &str,
    mods: Vec<LocalModRecord>,
    gameinfo: Option<ProfileGameinfo>,
) -> ModProfileDoc {
    let mut doc = ModProfileDoc::new(name);
    doc.set_shiv_extension(&ShivExtension {
        gameinfo,
        local: Some(LocalProfileState {
            id: id.to_owned(),
            created_at: Some("2026-12-11T00:00:00Z".to_owned()),
            last_used: None,
            mods,
        }),
        ..ShivExtension::default()
    })
    .unwrap();
    doc
}

fn convar(name: &str, value: &str) -> ConfigEntry {
    ConfigEntry {
        path: vec!["ConVars".into(), name.into()],
        value: Some(value.into()),
    }
}

fn assert_bytes(path: &Path, expected: &[u8]) {
    assert_eq!(fs::read(path).unwrap(), expected, "{}", path.display());
}

#[test]
fn capture_live_ingests_sidecars_multichunk_disabled_overflow_and_unmanaged() {
    let (_dir, paths) = setup_game();
    let citadel = citadel_of(&paths);

    let mut initial_doc = ModProfileDoc::new("Ranked Profile");
    initial_doc.profile.description = Some("My ranked loadout".to_owned());
    initial_doc.profile.author = Some("player".to_owned());
    initial_doc.mods.push(PortableMod {
        source: "gamebanana".to_owned(),
        mod_ref: ModRef::GameBanana {
            submission_id: 4242,
            file_id: 9999,
            section: Some("Skins".to_owned()),
            vpk_index: Some(0),
            vpk_stem: Some("pak01_dir".to_owned()),
        },
        enabled: true,
        priority: 1,
        hint: None,
    });
    initial_doc
        .set_shiv_extension(&ShivExtension {
            local: Some(LocalProfileState {
                id: "ranked".to_owned(),
                created_at: Some("2026-12-01T10:00:00Z".to_owned()),
                last_used: Some("2026-12-10T12:00:00Z".to_owned()),
                mods: vec![],
            }),
            ..ShivExtension::default()
        })
        .unwrap();
    initial_doc
        .extensions
        .as_object_mut()
        .unwrap()
        .insert("thirdParty".to_owned(), json!({"flag": true}));
    store::write_profile_doc(&paths, "ranked", &initial_doc).unwrap();

    let (multi_dir, multi_c0, multi_c1) = (b"multi-dir", b"multi-c0", b"multi-c1");
    fs::write(paths.addons.join("pak01_dir.vpk"), multi_dir).unwrap();
    fs::write(paths.addons.join("pak01_000.vpk"), multi_c0).unwrap();
    fs::write(paths.addons.join("pak01_001.vpk"), multi_c1).unwrap();
    sidecar::write(
        &paths.addons,
        &make_sidecar("mod-multi", "Multi Chunk", vec!["pak01_dir.vpk"]),
    )
    .unwrap();

    fs::write(paths.addons.join("pak02_dir.vpk.disabled"), b"dis-dir").unwrap();
    fs::write(paths.addons.join("pak02_000.vpk.disabled"), b"dis-c0").unwrap();
    sidecar::write(
        &paths.addons,
        &make_sidecar("mod-dis", "Disabled Mod", vec!["pak02_dir.vpk"]),
    )
    .unwrap();

    fs::write(paths.addons.join("pak50_dir.vpk"), b"manual-pak50").unwrap();
    fs::write(paths.addons.join("manual_custom.vpk"), b"manual-custom").unwrap();

    let addons2 = addons::shard_dir(&paths.addons, 2).unwrap();
    fs::create_dir_all(&addons2).unwrap();
    fs::write(addons2.join("pak01_dir.vpk"), b"overflow-mod").unwrap();
    sidecar::write(
        &addons2,
        &make_sidecar("mod-over", "Overflow Mod", vec!["pak01_dir.vpk"]),
    )
    .unwrap();

    perf::apply(&paths, &[convar("fps_max", "240")]).unwrap();

    let guard = InstallGuard::acquire(&paths.addons).unwrap();
    let captured = capture_live_into_profile(&paths, "ranked", guard.permit()).unwrap();
    drop(guard);

    assert_eq!(captured.profile.name, "Ranked Profile");
    assert_eq!(
        captured.profile.description.as_deref(),
        Some("My ranked loadout")
    );
    assert_eq!(captured.profile.author.as_deref(), Some("player"));
    assert_eq!(captured.mods.len(), 1);
    assert_eq!(
        captured.extensions.get("thirdParty"),
        Some(&json!({"flag": true}))
    );

    let shiv = captured.shiv_extension().unwrap();
    assert!(
        shiv.gameinfo
            .as_ref()
            .unwrap()
            .entries
            .contains(&convar("fps_max", "240"))
    );

    let local = shiv.local.as_ref().unwrap();
    assert_eq!(local.id, "ranked");
    assert_eq!(local.created_at.as_deref(), Some("2026-12-01T10:00:00Z"));
    assert_eq!(local.last_used.as_deref(), Some("2026-12-10T12:00:00Z"));
    assert_eq!(local.mods.len(), 5);

    let by_id = |id: &str| local.mods.iter().find(|m| m.mod_id == id).unwrap();
    let m_multi = by_id("mod-multi");
    assert!(m_multi.enabled);
    assert_eq!(m_multi.position_locked, Some(true));
    assert_eq!(m_multi.files, Some(vec!["mod.zip".to_owned()]));
    assert_eq!(
        (m_multi.blobs[0].pak_number, m_multi.blobs[0].shard),
        (1, 1)
    );
    assert_eq!(m_multi.blobs[0].chunk_blobs.len(), 2);
    assert_eq!(
        m_multi.blobs[0].size_bytes,
        (multi_dir.len() + multi_c0.len() + multi_c1.len()) as u64
    );

    let m_dis = by_id("mod-dis");
    assert!(!m_dis.enabled);
    assert_eq!(m_dis.blobs[0].pak_number, 2);
    assert_eq!(m_dis.blobs[0].chunk_blobs.len(), 1);
    assert_eq!(by_id("file:pak50_dir.vpk").blobs[0].pak_number, 50);
    assert_eq!(by_id("file:manual_custom.vpk").blobs[0].pak_number, 0);
    assert_eq!(
        (
            by_id("mod-over").blobs[0].shard,
            by_id("mod-over").blobs[0].pak_number
        ),
        (2, 1)
    );

    for rec in &local.mods {
        for b in &rec.blobs {
            assert!(vault::blob_path(&citadel, &b.dir_blob).unwrap().is_file());
            for c in &b.chunk_blobs {
                assert!(vault::blob_path(&citadel, c).unwrap().is_file());
            }
        }
    }
    assert_bytes(
        &vault::blob_path(&citadel, &m_multi.blobs[0].chunk_blobs[1]).unwrap(),
        multi_c1,
    );
    assert_eq!(store::read_profile_doc(&paths, "ranked").unwrap(), captured);
}

#[test]
fn materialize_refuses_when_any_vault_blob_is_missing_and_touches_nothing() {
    let (dir, paths) = setup_game();
    let citadel = citadel_of(&paths);
    let work = dir.path().join("work");
    fs::create_dir_all(&work).unwrap();

    let existing_bytes = b"existing-active-vpk";
    fs::write(paths.addons.join("pak01_dir.vpk"), existing_bytes).unwrap();
    sidecar::write(
        &paths.addons,
        &make_sidecar("mod-keep", "Keep", vec!["pak01_dir.vpk"]),
    )
    .unwrap();
    fs::write(paths.addons.join("notes.txt"), b"user notes").unwrap();

    let valid_meta = write_blob_bytes(&citadel, &work, "valid.vpk", b"valid-blob");
    let missing = vault::BlobMeta {
        sha256: "f".repeat(64),
        size_bytes: 10,
    };
    let doc = make_doc_with_local(
        "broken",
        "Broken",
        vec![local_mod(
            "mod-broken",
            true,
            vec![blob_ref(2, 1, &valid_meta, &[&missing])],
        )],
        None,
    );
    store::write_profile_doc(&paths, "broken", &doc).unwrap();

    let guard = InstallGuard::acquire(&paths.addons).unwrap();
    let err = materialize_profile(&paths, "broken", guard.permit()).unwrap_err();
    drop(guard);
    assert!(matches!(err, ProfileError::Io(_)));

    assert_bytes(&paths.addons.join("pak01_dir.vpk"), existing_bytes);
    assert!(paths.addons.join(".shiv/mod-keep.json").is_file());
    assert_bytes(&paths.addons.join("notes.txt"), b"user notes");
    assert!(!store::switching_sentinel(&paths).exists());
}

#[test]
fn materialize_refuses_reserved_shiv_json_mod_ids_without_touching_disk() {
    let (dir, paths) = setup_game();
    let citadel = citadel_of(&paths);
    let work = dir.path().join("work");
    fs::create_dir_all(&work).unwrap();

    let valid = write_blob_bytes(&citadel, &work, "valid.vpk", b"valid-blob");
    let shiv_dir = paths.addons.join(sidecar::DIR);
    fs::create_dir_all(&shiv_dir).unwrap();
    let repair_prefs = b"{\"optedOut\":[\"mod-a\"]}";
    fs::write(shiv_dir.join("repair-prefs.json"), repair_prefs).unwrap();
    fs::write(paths.addons.join("pak01_dir.vpk"), b"existing").unwrap();

    for reserved in [
        "repair-prefs",
        "REPAIR-PREFS",
        "repair-resolutions",
        "gameinfo",
        "interchange",
    ] {
        let doc = make_doc_with_local(
            "bad",
            "Bad",
            vec![local_mod(reserved, true, vec![blob_ref(2, 1, &valid, &[])])],
            None,
        );
        store::write_profile_doc(&paths, "bad", &doc).unwrap();

        let guard = InstallGuard::acquire(&paths.addons).unwrap();
        let err = materialize_profile(&paths, "bad", guard.permit()).unwrap_err();
        drop(guard);
        assert!(
            matches!(
                err,
                ProfileError::ModProfile(ref inner)
                    if matches!(**inner, ModProfileError::InvalidModRef(_))
            ),
            "expected InvalidModRef for {reserved}, got {err:?}"
        );
    }

    assert_bytes(&shiv_dir.join("repair-prefs.json"), repair_prefs);
    assert_bytes(&paths.addons.join("pak01_dir.vpk"), b"existing");
    assert!(!store::switching_sentinel(&paths).exists());
}

#[test]
fn switch_a_to_b_dedups_shared_cleans_empty_overflow_and_restores_gameinfo() {
    let (dir, paths) = setup_game();
    let citadel = citadel_of(&paths);
    let work = dir.path().join("work");
    fs::create_dir_all(&work).unwrap();

    let shared_dir = write_blob_bytes(&citadel, &work, "shared_dir.vpk", b"shared-dir");
    let shared_c0 = write_blob_bytes(&citadel, &work, "shared_000.vpk", b"shared-c0");
    let a_only = write_blob_bytes(&citadel, &work, "a_only.vpk", b"a-only");
    let a_over = write_blob_bytes(&citadel, &work, "a_over.vpk", b"a-overflow");
    let b_only = write_blob_bytes(&citadel, &work, "b_only.vpk", b"b-only");
    let b_only_c0 = write_blob_bytes(&citadel, &work, "b_only_c0.vpk", b"b-only-c0");
    let b_unslotted = write_blob_bytes(&citadel, &work, "b_unslotted.vpk", b"b-unslotted");

    let doc_a = make_doc_with_local(
        "a",
        "Profile A",
        vec![
            local_mod(
                "mod-shared",
                true,
                vec![blob_ref(1, 1, &shared_dir, &[&shared_c0])],
            ),
            local_mod("mod-a", true, vec![blob_ref(4, 1, &a_only, &[])]),
            local_mod("mod-a-over", true, vec![blob_ref(1, 2, &a_over, &[])]),
        ],
        Some(ProfileGameinfo {
            preset: GameinfoPresetKind::CompLock,
            entries: vec![convar("fps_max", "240")],
        }),
    );
    let doc_b = make_doc_with_local(
        "b",
        "Profile B",
        vec![
            local_mod(
                "mod-shared",
                true,
                vec![blob_ref(1, 1, &shared_dir, &[&shared_c0])],
            ),
            local_mod("mod-b", false, vec![blob_ref(3, 1, &b_only, &[&b_only_c0])]),
            local_mod(
                "mod-b-unslotted",
                true,
                vec![blob_ref(0, 1, &b_unslotted, &[])],
            ),
        ],
        Some(ProfileGameinfo {
            preset: GameinfoPresetKind::Sweaty,
            entries: vec![convar("r_shadows", "0")],
        }),
    );
    store::write_profile_doc(&paths, "a", &doc_a).unwrap();
    store::write_profile_doc(&paths, "b", &doc_b).unwrap();

    fs::write(paths.addons.join("user_notes.txt"), b"keep-me").unwrap();
    fs::create_dir_all(paths.addons.join(".shiv/tmp")).unwrap();
    fs::write(paths.addons.join(".shiv/tmp/keep"), b"tmp").unwrap();
    fs::write(paths.addons.join(".shiv/repair-prefs.json"), b"{}").unwrap();

    let guard = InstallGuard::acquire(&paths.addons).unwrap();
    materialize_profile(&paths, "a", guard.permit()).unwrap();
    drop(guard);

    let addons2 = addons::shard_dir(&paths.addons, 2).unwrap();
    assert!(paths.addons.join("pak04_dir.vpk").is_file());
    assert!(addons2.join("pak01_dir.vpk").is_file());
    assert!(addons2.join(".shiv/mod-a-over.json").is_file());
    assert!(
        fs::read_to_string(&paths.gameinfo)
            .unwrap()
            .contains("citadel/addons2")
    );

    let vault_bytes_before = vault::disk_usage(&citadel);
    #[cfg(unix)]
    let (shared_was_hardlinked, shared_ino_before) = {
        use std::os::unix::fs::MetadataExt;
        let shared_blob_path = vault::blob_path(&citadel, &shared_dir.sha256).unwrap();
        let pak_path = paths.addons.join("pak01_dir.vpk");
        (
            crate::fs_util::same_file_identity(&shared_blob_path, &pak_path),
            fs::symlink_metadata(&pak_path).unwrap().ino(),
        )
    };

    let guard = InstallGuard::acquire(&paths.addons).unwrap();
    materialize_profile(&paths, "b", guard.permit()).unwrap();
    drop(guard);

    assert_eq!(vault::disk_usage(&citadel), vault_bytes_before);
    #[cfg(unix)]
    if shared_was_hardlinked {
        use std::os::unix::fs::MetadataExt;
        assert_eq!(
            fs::symlink_metadata(paths.addons.join("pak01_dir.vpk"))
                .unwrap()
                .ino(),
            shared_ino_before
        );
    }

    assert!(!paths.addons.join("pak04_dir.vpk").exists());
    assert!(!paths.addons.join(".shiv/mod-a.json").exists());
    assert!(!addons2.exists());
    assert!(paths.addons.join("pak03_dir.vpk.disabled").is_file());
    assert!(paths.addons.join("pak03_000.vpk.disabled").is_file());
    let sc_b = sidecar::read(&paths.addons, "mod-b").unwrap().unwrap();
    assert_eq!(sc_b.vpks, ["pak03_dir.vpk"]);
    assert_eq!(
        sc_b.stamps.unwrap()[0].size,
        (b"b-only".len() + b"b-only-c0".len()) as u64
    );
    assert_bytes(&paths.addons.join("pak02_dir.vpk"), b"b-unslotted");
    assert!(paths.addons.join(".shiv/mod-b-unslotted.json").is_file());
    assert_bytes(&paths.addons.join("user_notes.txt"), b"keep-me");
    assert_bytes(&paths.addons.join(".shiv/tmp/keep"), b"tmp");
    assert_bytes(&paths.addons.join(".shiv/repair-prefs.json"), b"{}");

    let gi_text = fs::read_to_string(&paths.gameinfo).unwrap();
    assert!(!gi_text.contains("citadel/addons2"));
    let current = perf::read_current(&paths).unwrap();
    assert!(current.contains(&convar("fps_max", "400")));
    assert!(current.contains(&convar("r_shadows", "0")));
    assert!(!store::switching_sentinel(&paths).exists());
}

#[test]
fn crash_recovery_with_switching_sentinel_converges_to_target_profile() {
    let (dir, paths) = setup_game();
    let citadel = citadel_of(&paths);
    let work = dir.path().join("work");
    fs::create_dir_all(&work).unwrap();

    let b1 = write_blob_bytes(&citadel, &work, "b1.vpk", b"mod-1");
    let b2 = write_blob_bytes(&citadel, &work, "b2.vpk", b"mod-2");
    let b2_c0 = write_blob_bytes(&citadel, &work, "b2_c0.vpk", b"mod-2-chunk");

    let doc = make_doc_with_local(
        "target",
        "Target",
        vec![
            local_mod("m1", true, vec![blob_ref(1, 1, &b1, &[])]),
            local_mod("m2", true, vec![blob_ref(2, 1, &b2, &[&b2_c0])]),
        ],
        None,
    );
    store::write_profile_doc(&paths, "target", &doc).unwrap();

    let guard = InstallGuard::acquire(&paths.addons).unwrap();
    materialize_profile(&paths, "target", guard.permit()).unwrap();

    write_atomic(&store::switching_sentinel(&paths), b"target").unwrap();
    crate::fs_util::remove_file_readonly(&paths.addons.join("pak02_dir.vpk")).unwrap();
    crate::fs_util::remove_file_readonly(&paths.addons.join("pak02_000.vpk")).unwrap();
    fs::remove_file(paths.addons.join(".shiv/m1.json")).unwrap();
    fs::write(paths.addons.join("pak99_dir.vpk"), b"stray").unwrap();
    sidecar::write(
        &paths.addons,
        &make_sidecar("stray-mod", "Stray", vec!["pak99_dir.vpk"]),
    )
    .unwrap();

    materialize_profile(&paths, "target", guard.permit()).unwrap();
    drop(guard);

    assert!(!store::switching_sentinel(&paths).exists());
    assert!(!paths.addons.join("pak99_dir.vpk").exists());
    assert!(!paths.addons.join(".shiv/stray-mod.json").exists());
    assert_bytes(&paths.addons.join("pak01_dir.vpk"), b"mod-1");
    assert_bytes(&paths.addons.join("pak02_dir.vpk"), b"mod-2");
    assert_bytes(&paths.addons.join("pak02_000.vpk"), b"mod-2-chunk");
    assert!(paths.addons.join(".shiv/m1.json").is_file());
    assert!(paths.addons.join(".shiv/m2.json").is_file());
}

#[test]
fn hardlink_cow_isolation_protects_vault_and_other_profiles_after_atomic_rewrite() {
    let (dir, paths) = setup_game();
    let citadel = citadel_of(&paths);
    let work = dir.path().join("work");
    fs::create_dir_all(&work).unwrap();

    let orig = b"original-unrepaired-vpk-bytes";
    let orig_meta = write_blob_bytes(&citadel, &work, "shared.vpk", orig);
    let make_shared = |id: &str| {
        make_doc_with_local(
            id,
            id,
            vec![local_mod(
                "mod-shared",
                true,
                vec![blob_ref(1, 1, &orig_meta, &[])],
            )],
            None,
        )
    };
    store::write_profile_doc(&paths, "a", &make_shared("a")).unwrap();
    store::write_profile_doc(&paths, "b", &make_shared("b")).unwrap();

    let guard = InstallGuard::acquire(&paths.addons).unwrap();
    materialize_profile(&paths, "a", guard.permit()).unwrap();

    let repaired = b"repaired-bytes-inside-profile-a";
    write_atomic(&paths.addons.join("pak01_dir.vpk"), repaired).unwrap();
    assert_bytes(
        &vault::blob_path(&citadel, &orig_meta.sha256).unwrap(),
        orig,
    );

    capture_live_into_profile(&paths, "a", guard.permit()).unwrap();
    materialize_profile(&paths, "b", guard.permit()).unwrap();
    assert_bytes(&paths.addons.join("pak01_dir.vpk"), orig);

    materialize_profile(&paths, "a", guard.permit()).unwrap();
    assert_bytes(&paths.addons.join("pak01_dir.vpk"), repaired);
    drop(guard);
}

#[test]
fn external_drop_is_preserved_across_profile_switch_round_trip() {
    let (_dir, paths) = setup_game();
    store::write_profile_doc(&paths, "a", &ModProfileDoc::new("A")).unwrap();
    store::write_profile_doc(&paths, "b", &ModProfileDoc::new("B")).unwrap();

    let guard = InstallGuard::acquire(&paths.addons).unwrap();
    materialize_profile(&paths, "a", guard.permit()).unwrap();

    let dropped_pak50 = b"manually-dropped-pak50-payload";
    let dropped_custom = b"manually-dropped-custom-payload";
    fs::write(paths.addons.join("pak50_dir.vpk"), dropped_pak50).unwrap();
    fs::write(paths.addons.join("custom_skin.vpk"), dropped_custom).unwrap();

    capture_live_into_profile(&paths, "a", guard.permit()).unwrap();
    materialize_profile(&paths, "b", guard.permit()).unwrap();
    assert!(!paths.addons.join("pak50_dir.vpk").exists());
    assert!(!paths.addons.join("custom_skin.vpk").exists());

    materialize_profile(&paths, "a", guard.permit()).unwrap();
    drop(guard);

    assert_bytes(&paths.addons.join("pak50_dir.vpk"), dropped_pak50);
    assert_bytes(&paths.addons.join("custom_skin.vpk"), dropped_custom);
    assert!(!paths.addons.join(".shiv/file:pak50_dir.vpk.json").exists());
    assert!(
        !paths
            .addons
            .join(".shiv/file:custom_skin.vpk.json")
            .exists()
    );
}

#[test]
fn colliding_and_unslotted_entries_respect_complock_reserved_slots() {
    let (dir, paths) = setup_game();
    let citadel = citadel_of(&paths);
    let work = dir.path().join("work");
    fs::create_dir_all(&work).unwrap();

    let hud = write_blob_bytes(&citadel, &work, "hud.vpk", b"complock-hud");
    let extra = write_blob_bytes(&citadel, &work, "extra.vpk", b"colliding-mod");
    let complock_id = format!("{}hud", complock::MOD_PREFIX);
    let doc = make_doc_with_local(
        "comp",
        "Comp",
        vec![
            local_mod(&complock_id, true, vec![blob_ref(1, 1, &hud, &[])]),
            local_mod("mod-collide", true, vec![blob_ref(1, 1, &extra, &[])]),
        ],
        None,
    );
    store::write_profile_doc(&paths, "comp", &doc).unwrap();

    let guard = InstallGuard::acquire(&paths.addons).unwrap();
    materialize_profile(&paths, "comp", guard.permit()).unwrap();
    drop(guard);

    assert_bytes(&paths.addons.join("pak01_dir.vpk"), b"complock-hud");
    let expected_name = pak_dir_name(complock::last_slot() + 1);
    assert_bytes(&paths.addons.join(&expected_name), b"colliding-mod");
    assert_eq!(
        sidecar::read(&paths.addons, "mod-collide")
            .unwrap()
            .unwrap()
            .vpks,
        [expected_name]
    );
}

#[test]
fn unslotted_complock_mod_still_protects_reserved_slots_from_earlier_unslotted_mods() {
    let (dir, paths) = setup_game();
    let citadel = citadel_of(&paths);
    let work = dir.path().join("work");
    fs::create_dir_all(&work).unwrap();

    let other = write_blob_bytes(&citadel, &work, "other.vpk", b"non-complock-unslotted");
    let hud = write_blob_bytes(&citadel, &work, "hud.vpk", b"complock-unslotted-hud");
    let complock_id = format!("{}hud", complock::MOD_PREFIX);

    // Put non-CompLock unslotted mod BEFORE unslotted CompLock mod.
    let doc = make_doc_with_local(
        "comp-unslotted",
        "Comp Unslotted",
        vec![
            local_mod("mod-other", true, vec![blob_ref(0, 1, &other, &[])]),
            local_mod(&complock_id, true, vec![blob_ref(0, 1, &hud, &[])]),
        ],
        None,
    );
    store::write_profile_doc(&paths, "comp-unslotted", &doc).unwrap();

    let guard = InstallGuard::acquire(&paths.addons).unwrap();
    materialize_profile(&paths, "comp-unslotted", guard.permit()).unwrap();
    drop(guard);

    assert_bytes(
        &paths.addons.join("pak01_dir.vpk"),
        b"complock-unslotted-hud",
    );
    assert!(
        paths
            .addons
            .join(format!(".shiv/{complock_id}.json"))
            .is_file()
    );

    let expected_other = pak_dir_name(complock::last_slot() + 1);
    assert_bytes(
        &paths.addons.join(&expected_other),
        b"non-complock-unslotted",
    );
    assert_eq!(
        sidecar::read(&paths.addons, "mod-other")
            .unwrap()
            .unwrap()
            .vpks,
        [expected_other]
    );
    for slot in 2..=complock::last_slot() {
        assert!(!paths.addons.join(pak_dir_name(slot)).exists());
    }
}

#[test]
fn foreign_symlink_addons_and_vanilla_active_are_handled_safely() {
    let (dir, paths) = setup_game();
    let _ = &dir;
    let before_gi = fs::read_to_string(&paths.gameinfo).unwrap();

    let gi_snap = ProfileGameinfo {
        preset: GameinfoPresetKind::CompLock,
        entries: vec![convar("fps_max", "240")],
    };
    let doc = make_doc_with_local("v", "VanillaTest", vec![], Some(gi_snap.clone()));
    store::write_profile_doc(&paths, "v", &doc).unwrap();

    fs::write(crate::vanilla::backup_path(&paths), &before_gi).unwrap();
    let guard = InstallGuard::acquire(&paths.addons).unwrap();
    let captured = capture_live_into_profile(&paths, "v", guard.permit()).unwrap();
    assert_eq!(captured.shiv_extension().unwrap().gameinfo, Some(gi_snap));
    materialize_profile(&paths, "v", guard.permit()).unwrap();
    drop(guard);
    assert_eq!(fs::read_to_string(&paths.gameinfo).unwrap(), before_gi);

    #[cfg(unix)]
    {
        fs::remove_dir_all(&paths.addons).unwrap();
        let external = dir.path().join("external_addons");
        fs::create_dir_all(&external).unwrap();
        std::os::unix::fs::symlink(&external, &paths.addons).unwrap();

        let ext_guard = InstallGuard::acquire(&external).unwrap();
        assert!(matches!(
            capture_live_into_profile(&paths, "v", ext_guard.permit()),
            Err(ProfileError::ForeignLink(_))
        ));
        assert!(matches!(
            materialize_profile(&paths, "v", ext_guard.permit()),
            Err(ProfileError::ForeignLink(_))
        ));
    }
}

#[cfg(unix)]
#[test]
fn foreign_symlink_overflow_shard_is_refused_without_touching_target() {
    let (dir, paths) = setup_game();
    let citadel = citadel_of(&paths);
    let work = dir.path().join("work");
    fs::create_dir_all(&work).unwrap();

    let external_shard = dir.path().join("external_addons2");
    fs::create_dir_all(&external_shard).unwrap();
    let keep_vpk = external_shard.join("pak01_dir.vpk");
    fs::write(&keep_vpk, b"external-target-vpk").unwrap();

    let addons2 = addons::shard_dir(&paths.addons, 2).unwrap();
    std::os::unix::fs::symlink(&external_shard, &addons2).unwrap();

    let b1 = write_blob_bytes(&citadel, &work, "b1.vpk", b"profile-vpk");
    let doc = make_doc_with_local(
        "target",
        "Target",
        vec![local_mod("m1", true, vec![blob_ref(1, 1, &b1, &[])])],
        None,
    );
    store::write_profile_doc(&paths, "target", &doc).unwrap();

    let guard = InstallGuard::acquire(&paths.addons).unwrap();
    let err_mat = materialize_profile(&paths, "target", guard.permit()).unwrap_err();
    let err_cap = capture_live_into_profile(&paths, "target", guard.permit()).unwrap_err();
    drop(guard);

    assert!(matches!(err_mat, ProfileError::ForeignLink(p) if p == addons2));
    assert!(matches!(err_cap, ProfileError::ForeignLink(p) if p == addons2));
    assert_bytes(&keep_vpk, b"external-target-vpk");
    assert!(
        fs::symlink_metadata(&addons2)
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert!(!store::switching_sentinel(&paths).exists());
}
