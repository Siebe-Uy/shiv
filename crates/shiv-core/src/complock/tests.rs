use super::pack::parse_pack;
use super::types::build_meta;
use super::*;

#[test]
fn the_meta_names_a_build_and_a_fetch_date() {
    let meta = build_meta().expect("the workflow's meta parses");
    assert_eq!(meta.schema, ARTIFACT_SCHEMA);
    assert!(meta.model >= 1 && meta.model <= MODEL_LEVEL);
    assert!(game().bytes().all(|b| b.is_ascii_digit()) && !game().is_empty());
    assert_eq!(fetched().len(), 10, "a YYYY-MM-DD date");
}

#[test]
fn the_entries_are_the_convars_block_verbatim() {
    let first = entries();
    assert!(!first.is_empty(), "a CompLock gameinfo carries settings");
    for entry in &first {
        assert_eq!(entry.path.len(), 2);
        let section = entry.path[0].to_ascii_lowercase();
        assert!(
            section == "convars"
                || (section == "scenesystem"
                    && COMPLOCK_SCENE_SYSTEM_KEYS
                        .iter()
                        .any(|k| entry.path[1].eq_ignore_ascii_case(k))),
            "unexpected entry path {:?}",
            entry.path
        );
        assert!(
            entry.value.as_deref().is_some_and(|v| !v.is_empty()),
            "{} carries a value",
            entry.path[1]
        );
    }
    for key in COMPLOCK_SCENE_SYSTEM_KEYS {
        let found = first
            .iter()
            .find(|e| {
                e.path.len() == 2
                    && e.path[0].eq_ignore_ascii_case("SceneSystem")
                    && e.path[1].eq_ignore_ascii_case(key)
            })
            .unwrap_or_else(|| panic!("missing SceneSystem/{key}"));
        assert_eq!(found.value.as_deref(), Some("0"));
    }
    for stock_key in ["CSMCascadeResolution", "DefaultShadowTextureWidth"] {
        assert!(
            !first.iter().any(|e| e
                .path
                .get(1)
                .is_some_and(|k| k.eq_ignore_ascii_case(stock_key))),
            "unrelated SceneSystem/{stock_key} should not be extracted"
        );
    }
    // Re-parsing reproduces the same entries: the file is the truth.
    assert_eq!(entries(), first);
}

#[test]
fn the_asset_is_a_gameinfo_with_convars_and_search_paths() {
    assert!(GAMEINFO.contains("ConVars"));
    assert!(GAMEINFO.contains("SearchPaths"));
    assert!(
        GAMEINFO.contains("citadel/addons"),
        "their mounts are intact"
    );
}

#[test]
fn the_options_asset_parses_into_the_pack_data() {
    assert!(
        parse_pack(OPTIONS).is_some(),
        "the workflow's options asset parses"
    );
    assert!(
        !options().is_empty() && !groups().is_empty(),
        "the site's options and groups are there"
    );
    let hud = hud().expect("the HUD++ base is there");
    assert!(hud.by.is_some());
    let card = gameinfo_card().expect("the gameinfo card is there");
    assert!(card.by.is_some());
    assert!(fov().is_some(), "the gameinfo card carries the FOV field");
    let hpbars = options()
        .iter()
        .find(|o| o.id == "hpbars")
        .expect("hpbars option");
    assert!(hpbars.by.is_some());
    assert_eq!(hpbars.link.as_deref(), Some("/docs/hpbars/"));
    assert_eq!(
        site_url(hpbars.link.as_deref().unwrap_or("")).as_deref(),
        Some(HPBAR_BUILDER_URL)
    );
    assert!(hpbars.link_text.is_some());
}

#[test]
fn site_url_vets_and_resolves_links() {
    assert_eq!(
        site_url("/docs/hpbars/").as_deref(),
        Some(HPBAR_BUILDER_URL)
    );
    assert_eq!(
        site_url("/docs/hitsound/").as_deref(),
        Some(HITSOUND_BUILDER_URL)
    );
    assert_eq!(site_url(SITE).as_deref(), Some(SITE));
    for url in [
        SITE_URL,
        HPBAR_BUILDER_URL,
        HITSOUND_BUILDER_URL,
        MIRROR_HPBAR_BUILDER_URL,
        MIRROR_HITSOUND_BUILDER_URL,
        HOPPCX_URL,
        JCSTANI_URL,
        KOFI_URL,
        DISCORD_URL,
    ] {
        assert_eq!(site_url(url).as_deref(), Some(url));
    }
    assert_eq!(site_url("http://deadlockconfig.com/"), None);
    assert_eq!(site_url("javascript:alert(1)"), None);
    assert_eq!(site_url(""), None);
    assert!(BuilderPak::HpBars { custom: true }.same_kind(BuilderPak::HpBars { custom: false }));
    assert!(!BuilderPak::HpBars { custom: true }.same_kind(BuilderPak::Hitsound));
}

fn test_vpk_v1(entries: &[(&str, &str, &str, &[u8])]) -> Vec<u8> {
    let mut tree = Vec::new();
    let mut blobs = Vec::new();
    for (ext, dir, name, data) in entries {
        tree.extend_from_slice(ext.as_bytes());
        tree.push(0);
        tree.extend_from_slice(dir.as_bytes());
        tree.push(0);
        tree.extend_from_slice(name.as_bytes());
        tree.push(0);
        tree.extend_from_slice(&crc32(data).to_le_bytes());
        tree.extend_from_slice(&0u16.to_le_bytes());
        tree.extend_from_slice(&0x7fffu16.to_le_bytes());
        let off = u32::try_from(blobs.len()).expect("test blob offset");
        let len = u32::try_from(data.len()).expect("test blob length");
        tree.extend_from_slice(&off.to_le_bytes());
        tree.extend_from_slice(&len.to_le_bytes());
        tree.extend_from_slice(&0xffffu16.to_le_bytes());
        blobs.extend_from_slice(data);
        tree.push(0);
        tree.push(0);
    }
    tree.push(0);
    let mut out = Vec::new();
    out.extend_from_slice(&0x55aa_1234u32.to_le_bytes());
    out.extend_from_slice(&1u32.to_le_bytes());
    let tree_len = u32::try_from(tree.len()).expect("test tree len");
    out.extend_from_slice(&tree_len.to_le_bytes());
    out.extend_from_slice(&tree);
    out.extend_from_slice(&blobs);
    out
}

#[test]
fn detect_builder_pak_recognises_hp_bars_hitsounds_and_ignores_unrelated() {
    let dir = tempfile::tempdir().expect("tempdir");

    let custom_hp = dir.path().join("custom_hp.vpk");
    std::fs::write(
        &custom_hp,
        test_vpk_v1(&[(
            "vcss_c",
            "panorama/styles",
            "unit_status_v2",
            b"DATA/* ---- HP Bar Builder style ---- */rule{}",
        )]),
    )
    .expect("write custom hp");
    assert_eq!(
        detect_builder_pak(&custom_hp, None),
        Some(BuilderPak::HpBars { custom: true })
    );

    let preset_hp = dir.path().join("preset_hp.vpk");
    std::fs::write(
            &preset_hp,
            test_vpk_v1(&[
                ("vcss_c", "panorama/styles", "unit_status_v2", b"DATA{}"),
                (
                    "txt",
                    " ",
                    "addoninfo",
                    b"\"AddonInfo\"\n{\n\t\"addontitle\"\t\"jcStani's HP Bars - jcStani\"\n\t\"addonauthor\"\t\"jcStani\"\n}\n",
                ),
            ]),
        )
        .expect("write preset hp");
    assert_eq!(
        detect_builder_pak(&preset_hp, None),
        Some(BuilderPak::HpBars { custom: false })
    );

    let hitsound = dir.path().join("my_hitsound.vpk");
    std::fs::write(
        &hitsound,
        test_vpk_v1(&[
            ("vsndevts_c", "soundevents", "damage", b"ev"),
            (
                "vsnd_c",
                "sounds/hit_indicators",
                "damage_send_default_01",
                b"snd",
            ),
        ]),
    )
    .expect("write hitsound");
    assert_eq!(
        detect_builder_pak(&hitsound, None),
        Some(BuilderPak::Hitsound)
    );

    let unrelated_hud = dir.path().join("other_hud.vpk");
    std::fs::write(
            &unrelated_hud,
            test_vpk_v1(&[
                ("vcss_c", "panorama/styles", "unit_status_v2", b"DATA{}"),
                (
                    "txt",
                    " ",
                    "addoninfo",
                    b"\"AddonInfo\"\n{\n\t\"addontitle\"\t\"HUD++ - HoppCX, jcStani\"\n\t\"addonauthor\"\t\"HoppCX, jcStani\"\n}\n",
                ),
            ]),
        )
        .expect("write unrelated hud");
    assert_eq!(detect_builder_pak(&unrelated_hud, None), None);
}

#[test]
fn inspect_vpk_matches_identify_and_detect_builder_pak() {
    let dir = tempfile::tempdir().expect("tempdir");
    let preset_hp = dir.path().join("preset_hp.vpk");
    std::fs::write(
            &preset_hp,
            test_vpk_v1(&[
                ("vcss_c", "panorama/styles", "unit_status_v2", b"DATA{}"),
                (
                    "txt",
                    " ",
                    "addoninfo",
                    b"\"AddonInfo\"\n{\n\t\"addontitle\"\t\"jcStani's HP Bars - jcStani\"\n\t\"addonauthor\"\t\"jcStani\"\n\t\"buildDate\"\t\"2026-11-28\"\n}\n",
                ),
            ]),
        )
        .expect("write preset hp");
    let inspected = inspect_vpk(&preset_hp, None);
    assert_eq!(inspected.identity, identify(&preset_hp));
    assert_eq!(inspected.builder_pak, detect_builder_pak(&preset_hp, None));
    assert_eq!(
        inspected.builder_pak,
        Some(BuilderPak::HpBars { custom: false })
    );
}

#[test]
fn hud_installed_detects_enabled_managed_or_unmanaged_hudpp() {
    let dir = tempfile::tempdir().expect("tempdir");
    let addons = dir.path().join("addons");
    assert!(!hud_installed(&addons));
    std::fs::create_dir_all(&addons).expect("addons");
    assert!(!hud_installed(&addons));

    let unrelated = addons.join("pak02_dir.vpk");
    std::fs::write(
        &unrelated,
        test_vpk_v1(&[(
            "txt",
            " ",
            "addoninfo",
            b"\"AddonInfo\" { \"addontitle\" \"Other Mod\" }",
        )]),
    )
    .expect("write unrelated");
    assert!(!hud_installed(&addons));

    // Managed complock-hud sidecar with enabled VPK -> detected.
    let managed_vpk = addons.join("pak01_dir.vpk");
    std::fs::write(&managed_vpk, b"vpk").expect("write managed vpk");
    crate::sidecar::write(
        &addons,
        &crate::sidecar::Sidecar {
            mod_id: "complock-hud".into(),
            name: "CompLock HUD++".into(),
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
    .expect("write sidecar");
    assert!(hud_installed(&addons));

    // Disabling the managed VPK clears detection.
    let disabled_managed = addons.join("pak01_dir.vpk.disabled");
    std::fs::rename(&managed_vpk, &disabled_managed).expect("disable managed");
    assert!(!hud_installed(&addons));
    std::fs::remove_file(&disabled_managed).expect("remove disabled");
    std::fs::remove_file(addons.join(".shiv/complock-hud.json")).expect("remove sidecar");

    // Unmanaged VPK with HUD++ addoninfo -> detected while enabled.
    let unmanaged_hud = addons.join("pak03_dir.vpk");
    std::fs::write(
            &unmanaged_hud,
            test_vpk_v1(&[(
                "txt",
                " ",
                "addoninfo",
                b"\"AddonInfo\"\n{\n\t\"addontitle\"\t\"HUD++ - HoppCX, jcStani\"\n\t\"addonauthor\"\t\"HoppCX, jcStani\"\n}\n",
            )]),
        )
        .expect("write hud");
    assert!(hud_installed(&addons));
    std::fs::rename(&unmanaged_hud, addons.join("pak03_dir.vpk.disabled")).expect("disable");
    assert!(!hud_installed(&addons));
}

#[test]
fn an_enabled_complock_mod_counts_and_a_disabled_one_does_not() {
    let dir = tempfile::tempdir().expect("tempdir");
    let addons = dir.path().join("addons");
    std::fs::create_dir_all(&addons).expect("addons");
    assert!(!any_enabled(&addons));
    std::fs::write(addons.join("pak08_dir.vpk"), b"vpk").expect("vpk");
    crate::sidecar::write(
        &addons,
        &crate::sidecar::Sidecar {
            mod_id: "complock-soundcap".into(),
            name: "Sound cap".into(),
            version: None,
            version_label: None,
            thumbnail_url: None,
            vpks: vec!["pak08_dir.vpk".into()],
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
    .expect("sidecar");
    assert!(any_enabled(&addons));
    std::fs::rename(
        addons.join("pak08_dir.vpk"),
        addons.join("pak08_dir.vpk.disabled"),
    )
    .expect("disable");
    assert!(!any_enabled(&addons));
}

#[test]
fn baked_pack_exposes_preview_metadata_and_est_scale() {
    let pack = baked_pack();
    let fov = pack.fov().expect("baked fov");
    assert!(
        fov.src
            .as_deref()
            .is_some_and(|s| s.starts_with("/docs/img/pack/fov-fight.webp")),
        "unexpected fov.src: {:?}",
        fov.src
    );
    assert_eq!(fov.src_at, Some(2.6));

    let hud = pack.hud().expect("baked hud");
    assert!(!hud.shots.is_empty(), "expected HUD++ shots");
    assert!(
        hud.shots
            .iter()
            .all(|s| site_url(&s.src).is_some_and(|u| u.starts_with(SITE)))
    );

    for id in ["particles", "lowdetailmap", "brighterlighting", "cloth"] {
        let opt = pack
            .options()
            .iter()
            .find(|o| o.id == id)
            .unwrap_or_else(|| panic!("missing option {id}"));
        let before = opt.before.as_deref().expect("before preview");
        let after = opt.after.as_deref().expect("after preview");
        assert!(site_url(before).is_some_and(|u| u.starts_with(SITE)));
        assert!(site_url(after).is_some_and(|u| u.starts_with(SITE)));
    }

    let scale = pack.est_scale().expect("baked est_scale");
    assert!(scale.n > 1.0);
}
