use std::collections::BTreeMap;
use std::fs;
use std::io::Write as _;

use flate2::Compression;
use flate2::write::GzEncoder;
use shiv_core::crosshair::{CrosshairConfig, Rgb};
use shiv_core::modprofile::{
    CustomSourceRef, DEADLOCK_GAMEBANANA_GAME_ID, DEADLOCK_STEAM_APP_ID, EncodeMode, FORMAT,
    GameIdentity, GrimoireCrosshair, GrimoireExtension, LocalBlobRef, LocalModRecord,
    LocalProfileState, MAX_AUTOEXEC_CMD_LEN, MAX_AUTOEXEC_COMMANDS, MAX_PROFILE_FILE_BYTES,
    MAX_SHARE_CODE_INFLATED_BYTES, ModHint, ModProfileDoc, ModProfileError, ModRef, PortableMod,
    ProfileMeta, SCHEMA_VERSION, SHARE_PREFIX, ShivExtension, ToolInfo, decode_share_code,
    encode_share_code, parse_json, read_file, strip_local_for_export, write_file,
};
use shiv_core::perf::ConfigEntry;
use shiv_core::profiles::{GameinfoPresetKind, ProfileGameinfo};

fn encode_base64url_nopad(bytes: &[u8]) -> String {
    const TBL: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let b0 = u32::from(chunk[0]);
        let b1 = u32::from(*chunk.get(1).unwrap_or(&0));
        let b2 = u32::from(*chunk.get(2).unwrap_or(&0));
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(TBL[((n >> 18) & 63) as usize] as char);
        out.push(TBL[((n >> 12) & 63) as usize] as char);
        if chunk.len() > 1 {
            out.push(TBL[((n >> 6) & 63) as usize] as char);
        }
        if chunk.len() > 2 {
            out.push(TBL[(n & 63) as usize] as char);
        }
    }
    out
}

#[test]
fn parses_grimoire_v1_1_document_and_preserves_unknown_extensions() {
    let raw = br#"{
      "format": "mod-profile",
      "schemaVersion": "1.1",
      "game": { "steamAppId": 1422450, "gameBananaGameId": 20948, "name": "Deadlock" },
      "exportedAt": "2026-05-15T18:22:01.000Z",
      "exportedBy": { "tool": "grimoire", "version": "1.35.1" },
      "profile": { "name": "Comp Loadout", "description": "clean", "author": "slush97" },
      "mods": [{
        "source": "gamebanana",
        "ref": { "submissionId": 123456, "fileId": 789012, "section": "Sound", "vpkStem": "skin_red", "vpkIndex": 0 },
        "enabled": false,
        "priority": 10,
        "hint": { "name": "Dragon Skin", "thumbnailUrl": "https://evil.example/x.jpg" }
      }],
      "extensions": {
        "grimoire": { "autoexecCommands": ["fps_max 240"] },
        "thirdparty": { "customFlag": 42 }
      }
    }"#;
    let doc = parse_json(raw).unwrap();
    assert_eq!(doc.profile.name, "Comp Loadout");
    assert_eq!(doc.mods.len(), 1);
    assert!(!doc.mods[0].enabled);
    assert_eq!(doc.mods[0].priority, 10);
    assert!(doc.mods[0].hint.as_ref().unwrap().thumbnail_url.is_none());
    assert_eq!(doc.extensions["thirdparty"]["customFlag"], 42);

    let code = encode_share_code(&doc, EncodeMode::Full).unwrap();
    assert!(code.starts_with(SHARE_PREFIX));
    assert!(!code.contains('='));
    let roundtrip = decode_share_code(&code).unwrap();
    assert_eq!(roundtrip.extensions["thirdparty"]["customFlag"], 42);
    assert!(!roundtrip.mods[0].enabled);
    assert_eq!(
        roundtrip.grimoire_extension().unwrap().autoexec_commands,
        vec!["fps_max 240".to_owned()]
    );
}

#[test]
fn accepts_valid_gamebanana_thumbnail_and_strips_hostile_urls() {
    let cases = [
        ("https://images.gamebanana.com/img/ss/mods/6600.jpg", true),
        ("http://images.gamebanana.com/img/ss/mods/6600.jpg", false),
        ("https://images.gamebanana.com.evil.com/6600.jpg", false),
        ("https://user@images.gamebanana.com/6600.jpg", false),
        (
            "https://images.gamebanana.com/6600.jpg\nSet-Cookie: a=b",
            false,
        ),
        ("https://images.gamebanana.com/6600.jpg extra", false),
        ("https://images.gamebanana.com/", false),
    ];

    for (url, expected_kept) in cases {
        let json = serde_json::json!({
            "format": FORMAT,
            "schemaVersion": SCHEMA_VERSION,
            "game": { "steamAppId": DEADLOCK_STEAM_APP_ID, "gameBananaGameId": DEADLOCK_GAMEBANANA_GAME_ID },
            "profile": { "name": "Test" },
            "mods": [{
                "source": "gamebanana",
                "ref": { "submissionId": 1, "fileId": 2 },
                "enabled": true,
                "priority": 0,
                "hint": { "name": "Mod", "thumbnailUrl": url }
            }]
        });
        let doc = parse_json(json.to_string().as_bytes()).unwrap();
        let actual = doc.mods[0]
            .hint
            .as_ref()
            .and_then(|h| h.thumbnail_url.as_deref());
        if expected_kept {
            assert_eq!(actual, Some(url), "expected URL to be kept: {url}");
        } else {
            assert_eq!(actual, None, "expected URL to be stripped: {url}");
        }
    }
}

#[test]
fn rejects_wrong_game_unknown_major_and_gzip_bomb() {
    let wrong_steam = br#"{
      "format": "mod-profile",
      "schemaVersion": "1.1",
      "game": { "steamAppId": 730, "gameBananaGameId": 20948 },
      "profile": { "name": "Bad" },
      "mods": []
    }"#;
    assert!(matches!(
        parse_json(wrong_steam),
        Err(ModProfileError::WrongGame(_))
    ));

    let wrong_gb = br#"{
      "format": "mod-profile",
      "schemaVersion": "1.1",
      "game": { "steamAppId": 1422450, "gameBananaGameId": 99999 },
      "profile": { "name": "Bad" },
      "mods": []
    }"#;
    assert!(matches!(
        parse_json(wrong_gb),
        Err(ModProfileError::WrongGame(_))
    ));

    for bad_ver in ["2.0", "0.9", "1.", "v1.1", ""] {
        let json = serde_json::json!({
            "format": "mod-profile",
            "schemaVersion": bad_ver,
            "game": { "steamAppId": 1422450 },
            "profile": { "name": "Bad" },
            "mods": []
        });
        assert!(
            matches!(
                parse_json(json.to_string().as_bytes()),
                Err(ModProfileError::UnsupportedVersion(_))
            ),
            "version {bad_ver:?} should be rejected"
        );
    }

    for ok_ver in ["1.0", "1.1", "1.9", "1"] {
        let json = serde_json::json!({
            "format": "mod-profile",
            "schemaVersion": ok_ver,
            "game": { "steamAppId": 1422450 },
            "profile": { "name": "Ok" },
            "mods": []
        });
        assert!(parse_json(json.to_string().as_bytes()).is_ok());
    }

    let wrong_format = br#"{
      "format": "other-format",
      "schemaVersion": "1.1",
      "game": { "steamAppId": 1422450 },
      "profile": { "name": "Bad" },
      "mods": []
    }"#;
    assert!(matches!(
        parse_json(wrong_format),
        Err(ModProfileError::UnsupportedFormat(_))
    ));

    for bad_stem in ["../evil", "a..b", "sub/dir", "sub\\dir", "bad\nstem", "."] {
        let json = serde_json::json!({
            "format": "mod-profile",
            "schemaVersion": "1.1",
            "game": { "steamAppId": 1422450 },
            "profile": { "name": "Bad" },
            "mods": [{
                "source": "gamebanana",
                "ref": { "submissionId": 1, "fileId": 2, "vpkStem": bad_stem },
                "enabled": true,
                "priority": 0
            }]
        });
        assert!(
            matches!(
                parse_json(json.to_string().as_bytes()),
                Err(ModProfileError::InvalidModRef(_))
            ),
            "vpkStem {bad_stem:?} should be rejected"
        );
    }

    let mut huge = Vec::with_capacity(MAX_SHARE_CODE_INFLATED_BYTES + 2048);
    huge.extend_from_slice(br#"{"format":"mod-profile","schemaVersion":"1.1","game":{"steamAppId":1422450},"profile":{"name":"Bomb"},"mods":[],"pad":""#);
    while huge.len() <= MAX_SHARE_CODE_INFLATED_BYTES + 1024 {
        huge.push(b'A');
    }
    huge.extend_from_slice(br#""}"#);
    let mut gz = GzEncoder::new(Vec::new(), Compression::best());
    gz.write_all(&huge).unwrap();
    let bomb = format!(
        "{SHARE_PREFIX}{}",
        encode_base64url_nopad(&gz.finish().unwrap())
    );
    assert!(matches!(
        decode_share_code(&bomb),
        Err(ModProfileError::TooLarge)
    ));

    assert!(matches!(
        decode_share_code("not-mp1"),
        Err(ModProfileError::InvalidPrefix)
    ));
    assert!(matches!(
        decode_share_code("mp1:"),
        Err(ModProfileError::InvalidPrefix)
    ));
    assert!(matches!(
        decode_share_code("mp1:!!!"),
        Err(ModProfileError::BadBase64)
    ));

    let unknown_source = br#"{
      "format": "mod-profile",
      "schemaVersion": "1.1",
      "game": { "steamAppId": 1422450 },
      "profile": { "name": "Custom" },
      "mods": [{
        "source": "nexus",
        "ref": { "slug": "example-mod", "version": "1.2.3" },
        "enabled": true,
        "priority": 5
      }]
    }"#;
    let custom_doc = parse_json(unknown_source).unwrap();
    assert!(matches!(
        custom_doc.mods[0].mod_ref,
        ModRef::Raw(ref v) if v["slug"] == "example-mod"
    ));
    let roundtrip =
        decode_share_code(&encode_share_code(&custom_doc, EncodeMode::Full).unwrap()).unwrap();
    assert_eq!(roundtrip.mods[0], custom_doc.mods[0]);
}

#[test]
fn compact_mode_fits_80_mods_under_discord_2000_char_limit() {
    let mut mods = Vec::with_capacity(80);
    for i in 0..80u64 {
        mods.push(PortableMod {
            source: "gamebanana".to_owned(),
            mod_ref: ModRef::GameBanana {
                submission_id: 100_000 + i,
                file_id: 200_000 + i,
                section: Some("Mod".to_owned()),
                vpk_index: Some(0),
                vpk_stem: Some(format!("pak_mod_{i}")),
            },
            enabled: !i.is_multiple_of(5),
            priority: u32::try_from(i).unwrap(),
            hint: Some(ModHint {
                name: Some(format!("Competitive HUD & Skin Pack #{i:02}")),
                author: Some("AuthorWithVeryLongDisplayName".to_owned()),
                category: Some("Gameplay & Visuals".to_owned()),
                hero: Some("Seven".to_owned()),
                thumbnail_url: Some(format!(
                    "https://images.gamebanana.com/img/ss/mods/6600{i:04}_long_preview_image.jpg"
                )),
                file_label: None,
            }),
        });
    }

    let doc = ModProfileDoc {
        format: FORMAT.to_owned(),
        schema_version: SCHEMA_VERSION.to_owned(),
        game: GameIdentity {
            steam_app_id: DEADLOCK_STEAM_APP_ID,
            game_banana_game_id: Some(DEADLOCK_GAMEBANANA_GAME_ID),
            name: Some("Deadlock".to_owned()),
        },
        exported_at: Some("2026-12-11T18:00:00.000000000Z".to_owned()),
        exported_by: Some(ToolInfo {
            tool: "shiv".to_owned(),
            version: Some("0.29.1".to_owned()),
        }),
        profile: ProfileMeta {
            name: "80-Mod Tournament Loadout".to_owned(),
            description: Some("Long description that should be trimmed in compact mode".to_owned()),
            author: Some("player".to_owned()),
        },
        mods,
        extensions: serde_json::json!({}),
    };

    let compact = encode_share_code(&doc, EncodeMode::Compact).unwrap();
    assert!(
        compact.len() <= 2000,
        "expected <= 2000 chars, got {}",
        compact.len()
    );
    assert!(compact.starts_with(SHARE_PREFIX));
    assert!(!compact.contains('='));

    let decoded = decode_share_code(&compact).unwrap();
    assert_eq!(decoded.mods.len(), 80);
    for (i, m) in decoded.mods.iter().enumerate() {
        let idx = i as u64;
        match &m.mod_ref {
            ModRef::GameBanana {
                submission_id,
                file_id,
                ..
            } => {
                assert_eq!(*submission_id, 100_000 + idx);
                assert_eq!(*file_id, 200_000 + idx);
            }
            ModRef::Raw(_) => panic!("expected GameBanana ref"),
        }
        assert_eq!(m.priority, u32::try_from(idx).unwrap());
        assert_eq!(m.enabled, !idx.is_multiple_of(5));
        let hint = m.hint.as_ref().unwrap();
        assert_eq!(
            hint.name.as_deref(),
            Some(format!("Competitive HUD & Skin Pack #{idx:02}").as_str())
        );
        assert!(hint.thumbnail_url.is_none());
        assert!(hint.author.is_none());
    }

    let portable = encode_share_code(&doc, EncodeMode::PortableShare).unwrap();
    assert!(
        portable.len() <= 2000,
        "expected PortableShare to switch to Compact (<= 2000), got {}",
        portable.len()
    );
}

#[test]
fn strip_local_for_export_and_typed_extension_adapters() {
    let mut doc = ModProfileDoc::new("Comp");
    let gi = ProfileGameinfo {
        preset: GameinfoPresetKind::CompLock,
        entries: vec![ConfigEntry {
            path: vec!["ConVars".into(), "r_shadows".into()],
            value: Some("0".into()),
        }],
    };
    let shiv_ext = ShivExtension {
        gameinfo: Some(gi.clone()),
        complock: Some(serde_json::json!({ "preset": "sweaty" })),
        integrity: BTreeMap::from([("123456".into(), "a".repeat(64))]),
        custom_sources: vec![CustomSourceRef {
            source_id: "custom-src".into(),
            listing_id: "mod-1".into(),
            descriptor_url: Some("https://example.invalid/source.json".into()),
            name: Some("Custom Mod".into()),
            enabled: true,
            priority: 1,
        }],
        local: Some(LocalProfileState {
            id: "comp".into(),
            created_at: Some("2026-12-11T10:00:00Z".into()),
            last_used: None,
            mods: vec![LocalModRecord {
                mod_id: "123456".into(),
                name: "Skin".into(),
                enabled: true,
                version: Some("1.0".into()),
                version_label: None,
                thumbnail_url: None,
                nsfw: Some(false),
                hero: Some("Haze".into()),
                category: None,
                notes: None,
                source: None,
                unverified: None,
                files: None,
                position_locked: None,
                blobs: vec![LocalBlobRef {
                    dir_blob: "b".repeat(64),
                    chunk_blobs: vec!["c".repeat(64)],
                    pak_number: 1,
                    shard: 1,
                    size_bytes: 1024,
                }],
            }],
        }),
    };
    doc.set_shiv_extension(&shiv_ext).unwrap();

    let cfg = CrosshairConfig {
        color: Rgb {
            r: 10,
            g: 200,
            b: 30,
        },
        gap: -5.0,
        width: 3.0,
        disable_hero_specific_crosshairs: true,
        ..CrosshairConfig::default()
    };
    let grimoire_ext = GrimoireExtension {
        crosshair: Some(GrimoireCrosshair::from(&cfg)),
        autoexec_commands: vec!["fps_max 240".into()],
    };
    doc.set_grimoire_extension(&grimoire_ext).unwrap();
    doc.extensions["otherTool"] = serde_json::json!({ "keep": true });

    let roundtrip_cfg: CrosshairConfig =
        doc.grimoire_extension().unwrap().crosshair.unwrap().into();
    assert_eq!(roundtrip_cfg, cfg);

    let clamped: CrosshairConfig = GrimoireCrosshair {
        gap: 999.0,
        pip_opacity: f32::NAN,
        ..GrimoireCrosshair::default()
    }
    .into();
    assert_eq!(clamped.gap, 50.0);
    assert_eq!(clamped.pip_opacity, CrosshairConfig::default().pip_opacity);

    let stripped_minimal = strip_local_for_export(&doc, false, false);
    let shiv_out = stripped_minimal.shiv_extension().unwrap();
    assert!(shiv_out.local.is_none());
    assert!(shiv_out.gameinfo.is_none());
    assert_eq!(shiv_out.integrity.len(), 1);
    assert_eq!(shiv_out.custom_sources.len(), 1);
    let grim_out = stripped_minimal.grimoire_extension().unwrap();
    assert!(grim_out.crosshair.is_none());
    assert_eq!(grim_out.autoexec_commands, vec!["fps_max 240".to_owned()]);
    assert_eq!(stripped_minimal.extensions["otherTool"]["keep"], true);

    let stripped_full = strip_local_for_export(&doc, true, true);
    let shiv_full = stripped_full.shiv_extension().unwrap();
    assert!(shiv_full.local.is_none());
    assert_eq!(shiv_full.gameinfo, Some(gi));
    assert!(
        stripped_full
            .grimoire_extension()
            .unwrap()
            .crosshair
            .is_some()
    );
}

#[test]
fn read_file_and_write_file_enforce_regular_files_and_size_caps() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("nested").join("comp.modprofile.json");

    let mut doc = ModProfileDoc::new("Comp");
    doc.mods.push(PortableMod {
        source: "gamebanana".into(),
        mod_ref: ModRef::GameBanana {
            submission_id: 42,
            file_id: 99,
            section: None,
            vpk_index: None,
            vpk_stem: Some("mod_a".into()),
        },
        enabled: true,
        priority: 0,
        hint: Some(ModHint {
            name: Some("Mod A".into()),
            ..ModHint::default()
        }),
    });

    write_file(&path, &doc).unwrap();
    let loaded = read_file(&path).unwrap();
    assert_eq!(loaded, doc);

    let oversized = dir.path().join("huge.modprofile.json");
    let big_bytes = vec![b' '; MAX_PROFILE_FILE_BYTES + 1];
    fs::write(&oversized, big_bytes).unwrap();
    assert!(matches!(
        read_file(&oversized),
        Err(ModProfileError::TooLarge)
    ));

    #[cfg(unix)]
    {
        let link = dir.path().join("link.modprofile.json");
        std::os::unix::fs::symlink(&path, &link).unwrap();
        assert!(matches!(read_file(&link), Err(ModProfileError::Io { .. })));
    }
}

#[test]
fn parse_json_rejects_multiline_control_and_oversized_autoexec_commands() {
    for bad in [
        "fps_max 0\nsay pwned",
        "fps_max 0\r\nsay pwned",
        "fps_max 0\0",
        "fps_max\t0",
    ] {
        let mut doc = ModProfileDoc::new("Inject");
        doc.set_grimoire_extension(&GrimoireExtension {
            crosshair: None,
            autoexec_commands: vec![bad.to_owned()],
        })
        .unwrap();
        let bytes = serde_json::to_vec(&doc).unwrap();
        assert!(
            matches!(parse_json(&bytes), Err(ModProfileError::BadJson(_))),
            "expected control/newline rejection for {bad:?}"
        );
    }

    let mut too_long = ModProfileDoc::new("TooLong");
    too_long
        .set_grimoire_extension(&GrimoireExtension {
            crosshair: None,
            autoexec_commands: vec!["a".repeat(MAX_AUTOEXEC_CMD_LEN + 1)],
        })
        .unwrap();
    assert!(matches!(
        parse_json(&serde_json::to_vec(&too_long).unwrap()),
        Err(ModProfileError::TooLarge)
    ));

    let mut too_many = ModProfileDoc::new("TooMany");
    too_many
        .set_grimoire_extension(&GrimoireExtension {
            crosshair: None,
            autoexec_commands: (0..=MAX_AUTOEXEC_COMMANDS)
                .map(|i| format!("echo {i}"))
                .collect(),
        })
        .unwrap();
    assert!(matches!(
        parse_json(&serde_json::to_vec(&too_many).unwrap()),
        Err(ModProfileError::TooLarge)
    ));
}
