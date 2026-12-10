//! CompLock's pack data: the options asset's shape, the part download urls,
//! the CRC-32 the site's pack builder uses, and the piece-assembly contract
//! (a big pak's numbered pieces concatenate into one raw-DEFLATE stream).
//!
//! The expectations are derived from the asset, not hand-computed
//! (docs/code-quality.md): the shape invariants read whatever the embedded
//! asset holds, and the soundcap part fixture in `tests/data/` — fetched
//! once from the url the site declared for it, with its declared crc, size
//! and compressed size pinned beside it — proves the assembly contract
//! against recorded live bytes, offline.

use std::collections::BTreeSet;
use std::path::PathBuf;

use shiv_core::complock;

/// The content and CRC of the tiny fixture, made by the same python that
/// verified the live parts (zlib wbits=-15): 100 bytes whose CRC the
/// table-based implementation must reproduce.
const TINY_CONTENT: &[u8] = b"CompLock part fixture: the sound stack update cap writes VPK bytes whose crc the pack data declares.";
const TINY_CRC: u32 = 2_680_929_023;

/// Where the first piece of a split stream ends: any split point proves the
/// concatenation contract, because the site's pieces break mid-stream.
fn split_at_half(bytes: &[u8]) -> (&[u8], &[u8]) {
    let at = bytes.len() / 2;
    let (first, second) = bytes.split_at(at);
    assert!(!first.is_empty() && !second.is_empty());
    (first, second)
}

/// The live soundcap part, fetched once (2026-11-21, build 6860) from the
/// url the pack data declared for it: `/dl/pack/soundcap.af99a150bd.z`.
/// Its compressed size, decompressed size and CRC are pinned here as the
/// site declared them at fetch time — the fixture proves the crc32, inflate
/// and unpack contracts against recorded live bytes, while the watch
/// workflow owns keeping the embedded asset current with the site.
const SOUNDCAP_CSIZE: u64 = 7_611;
const SOUNDCAP_SIZE: u64 = 24_989;
const SOUNDCAP_CRC: u32 = 3_218_033_789;

#[test]
fn options_carry_ids_groups_and_unique_pak_urls() {
    let options = complock::options();
    assert!(!options.is_empty(), "the site's options are there");
    let ids: BTreeSet<&str> = options.iter().map(|o| o.id.as_str()).collect();
    assert_eq!(ids.len(), options.len(), "option ids are unique");
    let group_ids: BTreeSet<&str> = complock::groups().iter().map(|g| g.id.as_str()).collect();
    assert!(!group_ids.is_empty());
    for option in options {
        assert!(!option.title.is_empty(), "{} has no title", option.id);
        assert!(
            option
                .group
                .as_deref()
                .is_none_or(|g| group_ids.contains(g)),
            "{} names a group the site does not list: {:?}",
            option.id,
            option.group
        );
        let mut urls = BTreeSet::new();
        for part in option.pak.iter().flat_map(|p| &p.parts) {
            assert!(
                !part.urls.is_empty(),
                "{} has a part without urls",
                option.id
            );
            assert!(part.size > 0, "{} names no size", option.id);
            for url in &part.urls {
                assert!(
                    complock::part_url(url).is_some_and(
                        |full| full.starts_with(&format!("{}/", complock::MIRROR_SITE))
                    ),
                    "{}'s url {url} does not resolve on the mirror",
                    option.id
                );
                assert!(urls.insert(url.as_str()), "{} repeats {url}", option.id);
            }
        }
    }
}

/// Any option that carries off values addresses the lines its on values
/// write. Build 6860 has none left (ragdolls went opt-in, #37); the site may
/// bring them back on any card.
#[test]
fn convar_options_carry_matching_on_and_off_values() {
    for option in complock::options()
        .iter()
        .filter(|o| !o.off_convars.is_empty())
    {
        assert!(
            !option.convars.is_empty(),
            "{} has off values but no on values",
            option.id
        );
        let on: BTreeSet<Vec<String>> = option
            .convars
            .iter()
            .map(|e| {
                e.path
                    .iter()
                    .map(|k| k.to_ascii_lowercase())
                    .collect::<Vec<_>>()
            })
            .collect();
        let off: BTreeSet<Vec<String>> = option
            .off_convars
            .iter()
            .map(|e| {
                e.path
                    .iter()
                    .map(|k| k.to_ascii_lowercase())
                    .collect::<Vec<_>>()
            })
            .collect();
        assert_eq!(
            on, off,
            "{}'s off state must address the lines its on state writes",
            option.id
        );
        for pair in option.convars.iter().zip(&option.off_convars) {
            assert_ne!(
                pair.0.value, pair.1.value,
                "{}'s off value is its on value",
                option.id
            );
        }
    }
}

#[test]
fn choices_are_distinct_with_at_most_one_default() {
    for option in complock::options() {
        let ids: BTreeSet<&str> = option.choices.iter().map(|c| c.id.as_str()).collect();
        assert_eq!(
            ids.len(),
            option.choices.len(),
            "{} repeats a choice id",
            option.id
        );
        assert!(
            option.choices.iter().filter(|c| c.default).count() <= 1,
            "{} marks several choices default",
            option.id
        );
    }
    let hud = complock::hud().expect("the HUD++ base");
    let ids: BTreeSet<&str> = hud.choices.iter().map(|c| c.id.as_str()).collect();
    assert_eq!(ids.len(), hud.choices.len(), "the HUD choices are distinct");
    for (index, _choice) in hud.choices.iter().enumerate() {
        assert!(
            hud.pak_of_choice(index)
                .is_some_and(|p| !p.parts.is_empty()),
            "HUD choice {index} has no pak"
        );
    }
}

#[test]
fn the_fov_field_edits_a_line_their_gameinfo_sets() {
    let fov = complock::fov().expect("the gameinfo card carries the FOV field");
    assert!(!fov.cvar.is_empty());
    assert!(fov.from < fov.to);
    assert!(fov.by > 0.0);
    let published = complock::entries()
        .into_iter()
        .find(|e| e.path.len() == 2 && e.path[1].eq_ignore_ascii_case(&fov.cvar))
        .expect("their published gameinfo sets the FOV convar");
    assert_eq!(
        published.value.as_deref(),
        Some(fov.default.as_str()),
        "the slider's default is the value their gameinfo publishes"
    );
}

#[test]
fn crc32_matches_the_known_vector_and_the_independent_implementation() {
    assert_eq!(complock::crc32(b"123456789"), 0xCBF4_3926);
    assert_eq!(complock::crc32(&[]), 0);
    let mut bytes = Vec::new();
    let mut state = 5_421u64;
    for _ in 0..4096 {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1);
        bytes.push((state >> 33) as u8);
    }
    let mut crc = crc32fast::Hasher::new();
    crc.update(&bytes);
    assert_eq!(
        complock::crc32(&bytes),
        crc.finalize(),
        "the table-based crc32 agrees with crc32fast over the same bytes"
    );
}

#[test]
fn pieces_concatenate_into_one_stream_and_verify() {
    let bytes = std::fs::read(soundcap_fixture()).expect("the soundcap fixture");
    let (first, second) = split_at_half(&bytes);
    let stream = complock::assemble(&[first, second]);
    assert_eq!(stream, bytes);
    let unpacked = complock::inflate(&stream).expect("the split stream inflates");
    assert!(
        complock::verify_decompressed(&unpacked, SOUNDCAP_CRC, SOUNDCAP_SIZE),
        "the split-and-reassembled part is still the declared VPK"
    );
    assert_eq!(complock::crc32(TINY_CONTENT), TINY_CRC);
    assert!(!complock::verify_decompressed(
        &unpacked,
        SOUNDCAP_CRC ^ 1,
        SOUNDCAP_SIZE
    ));
    assert!(!complock::verify_decompressed(
        &unpacked,
        SOUNDCAP_CRC,
        SOUNDCAP_SIZE + 1
    ));
    assert!(complock::inflate(b"not a deflate stream").is_err());
}

fn soundcap_fixture() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/data/complock-soundcap-part.z")
}

#[test]
fn the_soundcap_part_unpacks_to_the_declared_vpk() {
    let bytes = std::fs::read(soundcap_fixture()).expect("the soundcap fixture");
    assert_eq!(
        bytes.len() as u64,
        SOUNDCAP_CSIZE,
        "the fixture is the bytes the site's url served"
    );
    let unpacked = complock::inflate(&bytes).expect("the part is a deflate stream");
    assert!(complock::verify_decompressed(
        &unpacked,
        SOUNDCAP_CRC,
        SOUNDCAP_SIZE
    ));
    let dir = tempfile::tempdir().expect("tempdir");
    let piece = dir.path().join("piece.z");
    std::fs::write(&piece, &bytes).expect("write the piece");
    let dest = dir.path().join("pak03_dir.vpk");
    complock::unpack_pak(
        &[piece],
        &dest,
        SOUNDCAP_CRC,
        SOUNDCAP_SIZE,
        SOUNDCAP_CSIZE,
        "/dl/pack/soundcap.af99a150bd.z",
    )
    .expect("the part unpacks");
    assert_eq!(std::fs::read(&dest).expect("the vpk"), unpacked);
}

#[test]
fn unpack_pak_refuses_mismatched_parts_and_leaves_nothing_behind() {
    let dir = tempfile::tempdir().expect("tempdir");
    let piece = dir.path().join("piece.z");
    let dest = dir.path().join("part.vpk");
    let mut head = [0x34, 0x12, 0xaa, 0x55].to_vec();
    head.extend_from_slice(TINY_CONTENT);
    use std::io::Write as _;
    let mut encoder = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::new(9));
    encoder.write_all(&head).expect("compress");
    let stream = encoder.finish().expect("finish");
    std::fs::write(&piece, &stream).expect("write the vpk piece");
    let crc = complock::crc32(&head);
    let csize = stream.len() as u64;
    complock::unpack_pak(
        std::slice::from_ref(&piece),
        &dest,
        crc,
        head.len() as u64,
        csize,
        "piece.z",
    )
    .expect("a VPK-shaped part unpacks");
    assert_eq!(std::fs::read(&dest).expect("the vpk"), head);
    for (crc, size) in [(crc ^ 1, head.len() as u64), (crc, head.len() as u64 - 1)] {
        assert!(
            complock::unpack_pak(
                std::slice::from_ref(&piece),
                &dest,
                crc,
                size,
                csize,
                "piece.z"
            )
            .is_err(),
            "a wrong crc or size is refused"
        );
        assert!(!dest.exists(), "the refusal left no partial file");
    }
    let mut plain = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::new(9));
    plain.write_all(TINY_CONTENT).expect("compress");
    let plain_bytes = plain.finish().expect("finish");
    let plain_csize = plain_bytes.len() as u64;
    std::fs::write(&piece, &plain_bytes).expect("write the plain piece");
    assert!(
        complock::unpack_pak(
            &[piece],
            &dest,
            TINY_CRC,
            TINY_CONTENT.len() as u64,
            plain_csize,
            "piece.z",
        )
        .is_err(),
        "content without the VPK signature is refused"
    );
    assert!(!dest.exists());
}

/// Output past the declared size stops before that chunk is kept. A compressed
/// length other than `csize`, or a SHA-256 prefix in the url that the
/// decompressed bytes do not have, removes the partial file. The soundcap
/// fixture's own url prefix is accepted by
/// `the_soundcap_part_unpacks_to_the_declared_vpk`.
#[test]
fn unpack_pak_stops_when_the_output_or_the_download_does_not_match() {
    let dir = tempfile::tempdir().expect("tempdir");
    let piece = dir.path().join("piece.z");
    let dest = dir.path().join("part.vpk");
    let mut head = [0x34, 0x12, 0xaa, 0x55].to_vec();
    head.extend_from_slice(TINY_CONTENT);
    use std::io::Write as _;
    let mut encoder = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::new(9));
    encoder.write_all(&head).expect("compress");
    let stream = encoder.finish().expect("finish");
    std::fs::write(&piece, &stream).expect("write the vpk piece");
    let crc = complock::crc32(&head);
    let size = head.len() as u64;
    let csize = stream.len() as u64;
    let too_big = complock::unpack_pak(
        std::slice::from_ref(&piece),
        &dest,
        crc,
        size - 1,
        csize,
        "piece.z",
    )
    .expect_err("output past size");
    assert!(too_big.contains("larger than the site says"), "{too_big}");
    assert!(!dest.exists(), "the oversized part left nothing");
    let bad_csize = complock::unpack_pak(
        std::slice::from_ref(&piece),
        &dest,
        crc,
        size,
        csize + 1,
        "piece.z",
    )
    .expect_err("compressed size");
    assert!(bad_csize.contains("compressed"), "{bad_csize}");
    assert!(!dest.exists());
    let bad_sha = complock::unpack_pak(
        std::slice::from_ref(&piece),
        &dest,
        crc,
        size,
        csize,
        "part.0000000000.z",
    )
    .expect_err("sha prefix");
    assert!(bad_sha.contains("SHA-256"), "{bad_sha}");
    assert!(!dest.exists());
    complock::unpack_pak(
        std::slice::from_ref(&piece),
        &dest,
        crc,
        size,
        csize,
        "piece.z",
    )
    .expect("a url without a hash suffix still unpacks");
    assert_eq!(std::fs::read(&dest).expect("kept"), head);
}

#[test]
fn part_urls_resolve_on_mirror_and_compute_github_release_fallback() {
    assert_eq!(
        complock::part_url("/dl/pack/hud.z").as_deref(),
        Some("https://complock-mirror.luxus-1e2.workers.dev/dl/pack/hud.z")
    );
    assert_eq!(
        complock::part_url("https://example.com/x.z").as_deref(),
        Some("https://example.com/x.z")
    );
    assert_eq!(
        complock::part_url("http://127.0.0.1:8080/x.z").as_deref(),
        Some("http://127.0.0.1:8080/x.z")
    );
    assert_eq!(complock::part_url("http://example.com/x.z"), None);
    assert_eq!(complock::part_url("http://127.0.0.1@evil.com/x.z"), None);
    assert_eq!(complock::part_url("//evil.com/x.z"), None);
    assert_eq!(complock::part_url("dl/pack/hud.z"), None);
    assert_eq!(complock::part_url(""), None);

    assert_eq!(
        complock::part_fallback_url("/dl/pack/hud.24feaf7f4a.z", Some("packs-b6860-2ed68946"))
            .as_deref(),
        Some(
            "https://github.com/baxter-society/complock/releases/download/packs-b6860-2ed68946/hud.24feaf7f4a.z"
        )
    );
    assert_eq!(
        complock::part_fallback_url(
            "https://complock-mirror.luxus-1e2.workers.dev/dl/pack/hud_enhanced.c16279b7b3.z",
            Some("packs-b6860-2ed68946")
        )
        .as_deref(),
        Some(
            "https://github.com/baxter-society/complock/releases/download/packs-b6860-2ed68946/hud_enhanced.c16279b7b3.z"
        )
    );
    assert_eq!(
        complock::part_fallback_url("/dl/pack/hud.24feaf7f4a.z", None).as_deref(),
        Some(
            "https://github.com/baxter-society/complock/releases/latest/download/hud.24feaf7f4a.z"
        )
    );
    assert_eq!(
        complock::part_fallback_url("/dl/pack/hud.24feaf7f4a.z", Some("../evil")).as_deref(),
        Some(
            "https://github.com/baxter-society/complock/releases/latest/download/hud.24feaf7f4a.z"
        )
    );
    assert_eq!(
        complock::part_fallback_url("/dl/pack/../secret.z", None),
        None
    );
    assert_eq!(
        complock::part_fallback_url("http://127.0.0.1:8080/x.z", None),
        None
    );
}

/// Every pak the embedded pack data names: the options', their choices',
/// and the HUD base's default and variants.
fn every_pak() -> Vec<&'static complock::Pak> {
    let options = complock::options().iter().flat_map(|o| {
        o.pak
            .iter()
            .chain(o.choices.iter().filter_map(|c| c.pak.as_ref()))
    });
    let hud = complock::hud().into_iter().flat_map(|h| {
        h.default_pak
            .iter()
            .chain(h.variants.values())
            .chain(h.choices.iter().filter_map(|c| c.pak.as_ref()))
    });
    options.chain(hud).collect()
}

/// The live parts against the embedded pack data: every part of every pak,
/// downloaded beforehand into `SHIV_COMPLOCK_PARTS` under its url's file
/// name (`curl -o parts/$(basename url) https://deadlockconfig.com$url`),
/// unpacks through [`complock::unpack_pak`] to the declared size and CRC —
/// the multi-piece paks (nocloth) included. The suite stays offline; this
/// is the proof run that the embedded asset still describes the site's
/// bytes.
#[test]
#[ignore = "needs the live parts downloaded into SHIV_COMPLOCK_PARTS"]
fn live_parts_unpack_to_the_declared_vpks() {
    let dir = PathBuf::from(std::env::var("SHIV_COMPLOCK_PARTS").expect("SHIV_COMPLOCK_PARTS"));
    let out = tempfile::tempdir().expect("tempdir");
    let mut checked = BTreeSet::new();
    for pak in every_pak() {
        for part in &pak.parts {
            let pieces: Vec<PathBuf> = part
                .urls
                .iter()
                .map(|url| dir.join(url.rsplit('/').next().expect("a file name")))
                .collect();
            let key = pieces.clone();
            if !checked.insert(key) {
                continue;
            }
            let dest = out.path().join(&part.name);
            complock::unpack_pak(
                &pieces,
                &dest,
                part.crc,
                part.size,
                part.csize,
                part.urls.first().map(String::as_str).unwrap_or(""),
            )
            .unwrap_or_else(|e| panic!("{} ({:?}): {e}", pak.title, part.urls));
            println!(
                "{} {} pieces={} size={} crc={}",
                pak.title,
                part.name,
                pieces.len(),
                part.size,
                part.crc
            );
            std::fs::remove_file(&dest).expect("the unpacked part");
        }
    }
    assert!(
        checked.iter().any(|pieces| pieces.len() > 1),
        "the data names a multi-piece part"
    );
    println!("{} parts unpacked and CRC-verified", checked.len());
}

const OPTIONS_ASSET: &str = include_str!("../assets/complock-options.json");
const GAMEINFO_ASSET: &str = include_str!("../assets/complock-gameinfo.gi");

/// The embedded options asset as a JSON value to mutate.
fn asset_value() -> serde_json::Value {
    serde_json::from_str(OPTIONS_ASSET).expect("the asset parses")
}

/// The watch's data checks of a mutated asset against the embedded one.
fn check_mutated(mutate: impl FnOnce(&mut serde_json::Value)) -> Vec<complock::PackProblem> {
    let mut fresh = asset_value();
    mutate(&mut fresh);
    complock::check_pack(&fresh.to_string(), GAMEINFO_ASSET, OPTIONS_ASSET)
}

#[test]
fn the_embedded_data_checks_clean_against_itself() {
    assert_eq!(
        complock::check_pack(OPTIONS_ASSET, GAMEINFO_ASSET, OPTIONS_ASSET),
        []
    );
}

#[test]
fn a_new_key_is_reported_with_its_section() {
    let problems = check_mutated(|v| {
        v["option"][0]["renamed_gains"] = serde_json::json!("+5%");
    });
    assert_eq!(
        problems,
        [complock::PackProblem::NewKey {
            section: "option",
            key: "renamed_gains".into()
        }]
    );
}

#[test]
fn a_pak_missing_from_files_is_reported_with_its_card() {
    let (card, pak) = {
        let v = asset_value();
        let option = v["option"]
            .as_array()
            .expect("options")
            .iter()
            .find(|o| o.get("pak").is_some())
            .expect("an option with a pak")
            .clone();
        (
            option["id"].as_str().expect("id").to_owned(),
            option["pak"].as_str().expect("pak").to_owned(),
        )
    };
    let gone = pak.clone();
    let problems = check_mutated(move |v| {
        v["files"].as_object_mut().expect("files").remove(&gone);
    });
    assert!(
        problems.contains(&complock::PackProblem::MissingPak { card, pak }),
        "{problems:?}"
    );
}

#[test]
fn a_retired_option_and_an_unparsable_doc_are_reported() {
    let retired = asset_value()["option"][0]["id"]
        .as_str()
        .expect("id")
        .to_owned();
    let id = retired.clone();
    let problems = check_mutated(move |v| {
        v["option"]
            .as_array_mut()
            .expect("options")
            .retain(|o| o["id"] != id.as_str());
    });
    assert!(
        problems.contains(&complock::PackProblem::GoneOption(retired)),
        "{problems:?}"
    );
    assert!(matches!(
        complock::check_pack("{\"option\": 3}", GAMEINFO_ASSET, OPTIONS_ASSET).as_slice(),
        [complock::PackProblem::Unparsed(_)]
    ));
    assert_eq!(
        complock::check_pack(OPTIONS_ASSET, "GameInfo\n{\n}\n", OPTIONS_ASSET),
        [complock::PackProblem::GameinfoUnmapped]
    );
}

#[test]
fn the_part_check_proves_the_bytes_and_names_a_bad_crc_or_a_failed_download() {
    let url = "/dl/pack/soundcap.af99a150bd.z";
    let doc = |crc: u32| {
        serde_json::json!({
            "option": [{"id": "soundcap", "pak": "soundcap.vpk"}],
            "files": {"soundcap.vpk": {"title": "Sound stack update cap", "parts": [
                {"name": "pak03_dir.vpk", "size": SOUNDCAP_SIZE, "crc": crc,
                 "csize": SOUNDCAP_CSIZE, "url": url}
            ]}}
        })
        .to_string()
    };
    let dir = tempfile::tempdir().expect("tempdir");
    std::fs::copy(soundcap_fixture(), dir.path().join("soundcap.af99a150bd.z"))
        .expect("the fixture");
    assert_eq!(complock::check_parts(&doc(SOUNDCAP_CRC), dir.path()), []);
    let bad_crc = complock::check_parts(&doc(SOUNDCAP_CRC ^ 1), dir.path());
    assert!(
        matches!(bad_crc.as_slice(), [complock::PackProblem::PartFailed { reason, .. }] if reason.contains("CRC")),
        "{bad_crc:?}"
    );
    std::fs::remove_file(dir.path().join("soundcap.af99a150bd.z")).expect("remove");
    let missing = complock::check_parts(&doc(SOUNDCAP_CRC), dir.path());
    assert!(
        matches!(missing.as_slice(), [complock::PackProblem::PartFailed { reason, .. }] if reason.contains("did not download")),
        "{missing:?}"
    );
}

/// Artifact delivery (`meta.json` + `pack-data.json`), cache, and baked fallback.
/// The fetcher is injected: this test never opens a socket.
#[test]
fn live_pack_data_uses_the_artifact_then_the_cache_then_the_baked_copy() {
    let asset = std::fs::read_to_string(manifest("assets/complock-options.json")).expect("asset");
    let gameinfo =
        std::fs::read_to_string(manifest("assets/complock-gameinfo.gi")).expect("gameinfo");
    let mut live: serde_json::Value = serde_json::from_str(&asset).expect("asset json");
    live["gameinfo"] = serde_json::Value::String(gameinfo);
    live["app_min"] = serde_json::json!(complock::PACK_APP_VERSION);
    let live_pack = live.to_string();
    let live_meta = artifact_meta(
        complock::ARTIFACT_SCHEMA,
        complock::MODEL_LEVEL,
        None,
        "6860",
        "2026-12-01",
        &live_pack,
    );
    let baked_ids: BTreeSet<String> = complock::options().iter().map(|o| o.id.clone()).collect();

    let dir = tempfile::tempdir().expect("tempdir");
    let mut requested = Vec::new();
    let loaded = complock::load_pack(
        |url| {
            requested.push(url.to_owned());
            if url == complock::MIRROR_META_URL {
                Err("worker offline".into())
            } else if url == complock::ARTIFACT_META_URL {
                Ok(live_meta.clone())
            } else if url == complock::ARTIFACT_PACK_URL {
                Ok(live_pack.clone())
            } else {
                Err(format!("unexpected url {url}"))
            }
        },
        Some(dir.path()),
    );
    assert_eq!(
        requested,
        [
            complock::MIRROR_META_URL,
            complock::ARTIFACT_META_URL,
            complock::ARTIFACT_PACK_URL
        ]
    );
    assert_eq!(loaded.origin(), complock::PackOrigin::Live);
    assert!(!loaded.too_old());
    assert!(!loaded.waiting());
    assert_eq!(loaded.game(), "6860");
    assert_eq!(loaded.fetched(), "2026-12-01");
    assert_eq!(
        loaded
            .options()
            .iter()
            .map(|o| o.id.as_str())
            .collect::<BTreeSet<_>>(),
        baked_ids
            .iter()
            .map(String::as_str)
            .collect::<BTreeSet<_>>()
    );
    assert!(
        !loaded.entries().is_empty(),
        "the artifact's gameinfo has ConVars"
    );
    let cached =
        std::fs::read_to_string(dir.path().join(complock::PACK_CACHE_FILE)).expect("cache");
    assert_eq!(cached, live_pack);
    let cached_meta =
        std::fs::read_to_string(dir.path().join(complock::PACK_META_CACHE_FILE)).expect("meta");
    assert_eq!(cached_meta, live_meta);

    // Same source_sha256: only meta.json is fetched; pack-data.json comes from cache.
    let mut hit_urls = Vec::new();
    let cached_hit = complock::load_pack(
        |url| {
            hit_urls.push(url.to_owned());
            if url == complock::MIRROR_META_URL {
                Err("worker offline".into())
            } else {
                assert_eq!(url, complock::ARTIFACT_META_URL);
                Ok(live_meta.clone())
            }
        },
        Some(dir.path()),
    );
    assert_eq!(
        hit_urls,
        [complock::MIRROR_META_URL, complock::ARTIFACT_META_URL]
    );
    assert_eq!(cached_hit.origin(), complock::PackOrigin::Live);
    assert_eq!(cached_hit.fetched(), "2026-12-01");

    let from_cache = complock::load_pack(|_| Err("offline".into()), Some(dir.path()));
    assert_eq!(from_cache.origin(), complock::PackOrigin::Cache);
    assert!(!from_cache.too_old());
    assert!(!from_cache.waiting());
    assert_eq!(from_cache.game(), "6860");
    assert_eq!(from_cache.fetched(), "2026-12-01");

    std::fs::write(dir.path().join(complock::PACK_CACHE_FILE), "{").expect("corrupt");
    let baked = complock::load_pack(|_| Err("offline".into()), Some(dir.path()));
    assert_eq!(baked.origin(), complock::PackOrigin::Baked);
    assert!(!baked.too_old());
    assert!(!baked.waiting());
    assert_eq!(
        baked
            .options()
            .iter()
            .map(|o| o.id.as_str())
            .collect::<BTreeSet<_>>(),
        baked_ids
            .iter()
            .map(String::as_str)
            .collect::<BTreeSet<_>>()
    );

    let now = std::time::Instant::now();
    assert!(complock::pack_refresh_due(None, now));
    assert!(!complock::pack_refresh_due(Some(now), now));
    assert!(!complock::pack_refresh_due(
        Some(now),
        now + std::time::Duration::from_secs(1)
    ));
    assert!(complock::pack_refresh_due(
        Some(now),
        now + complock::PACK_REFRESH
    ));
}

/// `app_min` at [`complock::PACK_APP_VERSION`] is this build. One above
/// refuses to adopt, does not clobber the cache, and asks for an update.
#[test]
fn app_min_above_the_pack_app_version_asks_for_an_update() {
    let pack = |app_min: serde_json::Value| {
        serde_json::json!({
            "files": {},
            "base": [],
            "option": [],
            "gameinfo": "GameInfo { }",
            "app_min": app_min,
        })
        .to_string()
    };
    let current_pack = pack(serde_json::json!(complock::PACK_APP_VERSION));
    let current_meta = artifact_meta(
        complock::ARTIFACT_SCHEMA,
        complock::MODEL_LEVEL,
        None,
        "6860",
        "2026-12-01",
        &current_pack,
    );
    let newer_pack = pack(serde_json::json!(complock::PACK_APP_VERSION + 1));
    let newer_meta = artifact_meta(
        complock::ARTIFACT_SCHEMA,
        complock::MODEL_LEVEL,
        None,
        "6861",
        "2026-12-02",
        &newer_pack,
    );
    let dir = tempfile::tempdir().expect("tempdir");
    let loaded = complock::load_pack(
        serve_artifact(&current_meta, &current_pack),
        Some(dir.path()),
    );
    assert!(!loaded.too_old());
    assert_eq!(loaded.origin(), complock::PackOrigin::Live);

    let ahead = complock::load_pack(serve_artifact(&newer_meta, &newer_pack), Some(dir.path()));
    assert!(ahead.too_old());
    assert!(ahead.needs_update(|_| false));
    assert_eq!(ahead.origin(), complock::PackOrigin::Cache);
    assert_eq!(ahead.game(), "6860");
    assert_eq!(
        std::fs::read_to_string(dir.path().join(complock::PACK_CACHE_FILE)).expect("cache"),
        current_pack
    );
    assert!(complock::app_requires_newer_shiv(&newer_pack));
    assert!(!complock::app_requires_newer_shiv(&current_pack));
    assert!(!complock::app_requires_newer_shiv(&pack(
        serde_json::json!(0)
    )));
    assert!(!complock::app_requires_newer_shiv(&pack(
        serde_json::json!("0.3.5")
    )));
}

/// Newer `model` or `schema` never fetches `pack-data.json`, never overwrites
/// the cache, stays on cached/baked data, and exposes `waiting`/`requires_shiv`
/// and `needs_update` accurately.
#[test]
fn newer_model_or_schema_refuses_without_clobbering_cache() {
    let dir = tempfile::tempdir().expect("tempdir");
    let mut base_doc = asset_value();
    let gameinfo =
        std::fs::read_to_string(manifest("assets/complock-gameinfo.gi")).expect("gameinfo");
    base_doc["gameinfo"] = serde_json::Value::String(gameinfo);
    let base_pack = base_doc.to_string();
    let base_meta = artifact_meta(
        complock::ARTIFACT_SCHEMA,
        complock::MODEL_LEVEL,
        None,
        "6860",
        "2026-12-01",
        &base_pack,
    );
    let primed = complock::load_pack(serve_artifact(&base_meta, &base_pack), Some(dir.path()));
    assert_eq!(primed.origin(), complock::PackOrigin::Live);

    let cached_pack_bytes =
        std::fs::read(dir.path().join(complock::PACK_CACHE_FILE)).expect("pack cache");
    let cached_meta_bytes =
        std::fs::read(dir.path().join(complock::PACK_META_CACHE_FILE)).expect("meta cache");

    // 1. model > MODEL_LEVEL with requires_shiv: null -> silent waiting.
    let unreleased_meta = artifact_meta(
        complock::ARTIFACT_SCHEMA,
        complock::MODEL_LEVEL + 1,
        None,
        "6865",
        "2026-12-05",
        "{}",
    );
    let unreleased = complock::load_pack(
        |url| {
            if url == complock::MIRROR_META_URL {
                return Err("worker offline".into());
            }
            assert_eq!(
                url,
                complock::ARTIFACT_META_URL,
                "pack-data.json must not be fetched when model is unsupported"
            );
            Ok(unreleased_meta.clone())
        },
        Some(dir.path()),
    );
    assert_eq!(unreleased.origin(), complock::PackOrigin::Cache);
    assert_eq!(unreleased.game(), "6860");
    assert!(unreleased.waiting());
    assert!(!unreleased.too_old());
    assert_eq!(unreleased.requires_shiv(), None);
    assert!(!unreleased.needs_update(|_| true));
    assert_eq!(
        std::fs::read(dir.path().join(complock::PACK_CACHE_FILE)).expect("pack cache"),
        cached_pack_bytes
    );
    assert_eq!(
        std::fs::read(dir.path().join(complock::PACK_META_CACHE_FILE)).expect("meta cache"),
        cached_meta_bytes
    );

    // 2. model > MODEL_LEVEL with requires_shiv: "0.8.0" -> prompt only once >= 0.8.0 exists.
    let released_meta = artifact_meta(
        complock::ARTIFACT_SCHEMA,
        complock::MODEL_LEVEL + 1,
        Some("0.8.0"),
        "6865",
        "2026-12-05",
        "{}",
    );
    let waiting = complock::load_pack(
        |url| {
            if url == complock::MIRROR_META_URL {
                return Err("worker offline".into());
            }
            assert_eq!(url, complock::ARTIFACT_META_URL);
            Ok(released_meta.clone())
        },
        Some(dir.path()),
    );
    assert_eq!(waiting.origin(), complock::PackOrigin::Cache);
    assert!(waiting.waiting());
    assert_eq!(waiting.requires_shiv(), Some("0.8.0"));
    assert!(!waiting.needs_update(|min| min <= "0.7.0"));
    assert!(waiting.needs_update(|min| min == "0.8.0"));
    assert_eq!(
        std::fs::read(dir.path().join(complock::PACK_CACHE_FILE)).expect("pack cache"),
        cached_pack_bytes
    );
    assert_eq!(
        std::fs::read(dir.path().join(complock::PACK_META_CACHE_FILE)).expect("meta cache"),
        cached_meta_bytes
    );

    // 3. schema > ARTIFACT_SCHEMA -> always waiting, never fetches pack-data.json.
    let newer_schema_meta = artifact_meta(
        complock::ARTIFACT_SCHEMA + 1,
        complock::MODEL_LEVEL,
        Some("1.0.0"),
        "6900",
        "2026-12-10",
        "{}",
    );
    let schema_wait = complock::load_pack(
        |url| {
            if url == complock::MIRROR_META_URL {
                return Err("worker offline".into());
            }
            assert_eq!(url, complock::ARTIFACT_META_URL);
            Ok(newer_schema_meta.clone())
        },
        Some(dir.path()),
    );
    assert_eq!(schema_wait.origin(), complock::PackOrigin::Cache);
    assert!(schema_wait.waiting());
    assert_eq!(schema_wait.requires_shiv(), Some("1.0.0"));
    assert_eq!(
        std::fs::read(dir.path().join(complock::PACK_META_CACHE_FILE)).expect("meta cache"),
        cached_meta_bytes
    );
}

#[test]
fn malformed_or_oversized_artifacts_are_refused_without_touching_cache() {
    let dir = tempfile::tempdir().expect("tempdir");
    let mut base_doc = asset_value();
    let gameinfo =
        std::fs::read_to_string(manifest("assets/complock-gameinfo.gi")).expect("gameinfo");
    base_doc["gameinfo"] = serde_json::Value::String(gameinfo);
    let base_pack = base_doc.to_string();
    let base_meta = artifact_meta(
        complock::ARTIFACT_SCHEMA,
        complock::MODEL_LEVEL,
        None,
        "6860",
        "2026-12-01",
        &base_pack,
    );
    assert_eq!(
        complock::load_pack(serve_artifact(&base_meta, &base_pack), Some(dir.path())).origin(),
        complock::PackOrigin::Live
    );
    let cached_pack_bytes =
        std::fs::read(dir.path().join(complock::PACK_CACHE_FILE)).expect("pack cache");
    let cached_meta_bytes =
        std::fs::read(dir.path().join(complock::PACK_META_CACHE_FILE)).expect("meta cache");

    let huge_meta = format!(
        "{},\"pad\":\"{}\"}}",
        base_meta.trim_end_matches('}'),
        "a".repeat(complock::MAX_META_BYTES)
    );
    assert!(huge_meta.len() > complock::MAX_META_BYTES);

    let bad_shape_pack = r#"{"wrong":true}"#;
    let bad_shape_meta = artifact_meta(
        complock::ARTIFACT_SCHEMA,
        complock::MODEL_LEVEL,
        None,
        "6861",
        "2026-12-02",
        bad_shape_pack,
    );
    let huge_pack = format!(
        r#"{{"files":{{}},"base":[],"option":[],"gameinfo":"{}"}}"#,
        "x".repeat(complock::MAX_PACK_BYTES)
    );
    let huge_pack_meta = artifact_meta(
        complock::ARTIFACT_SCHEMA,
        complock::MODEL_LEVEL,
        None,
        "6861",
        "2026-12-02",
        &huge_pack,
    );
    let wrong_hash_meta = artifact_meta(
        complock::ARTIFACT_SCHEMA,
        complock::MODEL_LEVEL,
        None,
        "6861",
        "2026-12-02",
        "{\"different\":true}",
    );
    let empty_req_meta = artifact_meta(
        complock::ARTIFACT_SCHEMA,
        complock::MODEL_LEVEL,
        Some(""),
        "6861",
        "2026-12-02",
        &base_pack,
    );

    let bad_cases: [(&str, &str); 8] = [
        ("{not json", &base_pack),
        (&huge_meta, &base_pack),
        (
            r#"{"schema":1,"model":1,"game":"abc","fetched":"2026-12-01","source_sha256":"0000"}"#,
            &base_pack,
        ),
        (
            r#"{"schema":1,"model":1,"game":"6861","fetched":"not-a-date","source_sha256":"0000000000000000000000000000000000000000000000000000000000000000"}"#,
            &base_pack,
        ),
        (&empty_req_meta, &base_pack),
        (&huge_pack_meta, &huge_pack),
        (&wrong_hash_meta, &base_pack),
        (&bad_shape_meta, bad_shape_pack),
    ];

    for (meta, pack) in bad_cases {
        let with_cache = complock::load_pack(serve_artifact(meta, pack), Some(dir.path()));
        assert_eq!(with_cache.origin(), complock::PackOrigin::Cache);
        assert!(!with_cache.waiting());
        assert!(!with_cache.too_old());
        assert_eq!(
            std::fs::read(dir.path().join(complock::PACK_CACHE_FILE)).expect("pack cache"),
            cached_pack_bytes
        );
        assert_eq!(
            std::fs::read(dir.path().join(complock::PACK_META_CACHE_FILE)).expect("meta cache"),
            cached_meta_bytes
        );

        let no_cache = complock::load_pack(serve_artifact(meta, pack), None);
        assert_eq!(no_cache.origin(), complock::PackOrigin::Baked);
    }
}

#[test]
fn pack_problem_classifies_model_changes_separately_from_hard_failures() {
    assert!(
        complock::PackProblem::NewKey {
            section: "option",
            key: "k".into(),
        }
        .is_model_change()
    );
    assert!(
        complock::PackProblem::GoneKey {
            section: "choice",
            key: "k".into(),
        }
        .is_model_change()
    );
    assert!(complock::PackProblem::NewOption("opt".into()).is_model_change());
    assert!(complock::PackProblem::GoneOption("opt".into()).is_model_change());

    assert!(!complock::PackProblem::Unparsed("bad".into()).is_model_change());
    assert!(!complock::PackProblem::GameinfoUnmapped.is_model_change());
    assert!(
        !complock::PackProblem::MissingPak {
            card: "c".into(),
            pak: "p".into(),
        }
        .is_model_change()
    );
    assert!(
        !complock::PackProblem::IncompletePart {
            pak: "p".into(),
            part: "x".into(),
        }
        .is_model_change()
    );
    assert!(
        !complock::PackProblem::PartFailed {
            pak: "p".into(),
            part: "x".into(),
            reason: "crc".into(),
        }
        .is_model_change()
    );
}

/// A browser install left the part's bytes under another pak number, with no
/// sidecar. The part is renamed onto its own number (its chunk follows) and
/// a sidecar is written. A different file already on that number is left
/// alone and the match stays where it was.
#[test]
fn a_pak_with_the_parts_bytes_is_reused_under_any_number() {
    let root = tempfile::tempdir().expect("tempdir");
    let addons = root.path().join("addons");
    std::fs::create_dir(&addons).expect("addons");
    let bytes = b"browser install of a pack pak";
    let part = complock::Part {
        name: "pak01_dir.vpk".into(),
        size: bytes.len() as u64,
        crc: complock::crc32(bytes),
        csize: 1,
        urls: vec!["/x".into()],
    };
    std::fs::write(addons.join("pak12_dir.vpk"), bytes).expect("pak12");
    std::fs::write(addons.join("pak12_000.vpk"), b"chunk").expect("chunk");
    let guard = shiv_core::install::InstallGuard::acquire(&addons).expect("install guard");
    let reused = complock::claim_reusable(&addons, &part, guard.permit())
        .expect("scan")
        .expect("the bytes are on disk");
    assert_eq!(reused.moved_from.as_deref(), Some("pak12_dir.vpk"));
    assert_eq!(std::fs::read(&reused.path).expect("read"), bytes);
    assert!(!addons.join("pak12_dir.vpk").exists());
    assert_eq!(
        std::fs::read(addons.join("pak01_000.vpk")).expect("chunk moved"),
        b"chunk"
    );
    let meta = shiv_core::install::ModMeta {
        mod_id: "complock-hud".into(),
        name: "HUD++".into(),
        version: Some("1".into()),
        version_label: None,
        thumbnail_url: None,
        nsfw: false,
        hero: None,
        category: None,
    };
    complock::adopt_reused(&addons, &meta, std::slice::from_ref(&part.name)).expect("sidecar");
    let side = shiv_core::sidecar::read(&addons, "complock-hud")
        .expect("read")
        .expect("written");
    assert_eq!(side.vpks.as_slice(), std::slice::from_ref(&part.name));
    assert!(side.stamps.is_none());

    std::fs::write(addons.join(&part.name), b"someone else").expect("occupant");
    std::fs::write(addons.join("pak03_dir.vpk"), bytes).expect("other number");
    std::fs::write(addons.join("pak03_000.vpk"), b"other chunk").expect("other chunk");
    let blocked = complock::claim_reusable(&addons, &part, guard.permit())
        .expect("scan")
        .expect("the bytes are still on disk");
    assert!(blocked.moved_from.is_none());
    assert_eq!(blocked.path, addons.join("pak03_dir.vpk"));
    assert_eq!(blocked.chunks.len(), 1);
    assert_eq!(blocked.chunks[0].path, addons.join("pak03_000.vpk"));
    assert_eq!(blocked.chunks[0].name, "pak01_000.vpk");
    assert_eq!(
        std::fs::read(addons.join(&part.name)).expect("occupant stays"),
        b"someone else"
    );
    assert_eq!(
        std::fs::read(addons.join("pak03_000.vpk")).expect("chunk stays"),
        b"other chunk"
    );

    // Unsafe traversal part.name is refused before touching disk.
    let evil = complock::Part {
        name: "../escape.vpk".into(),
        ..part.clone()
    };
    assert_eq!(
        complock::locate_reusable(&addons, &evil)
            .expect_err("traversal part.name refused")
            .kind(),
        std::io::ErrorKind::InvalidInput
    );

    // A VPK owned by an existing sidecar is never silently renamed.
    std::fs::remove_file(addons.join(&part.name)).expect("free pak01");
    std::fs::remove_file(addons.join("pak01_000.vpk")).expect("free pak01 chunk");
    shiv_core::sidecar::remove(&addons, "complock-hud").expect("remove old sidecar");
    shiv_core::sidecar::write(
        &addons,
        &shiv_core::sidecar::Sidecar {
            mod_id: "owner".into(),
            name: "Owner".into(),
            version: None,
            version_label: None,
            thumbnail_url: None,
            vpks: vec!["pak03_dir.vpk".into()],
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
    .expect("write owner sidecar");
    let owned = complock::claim_reusable(&addons, &part, guard.permit())
        .expect("scan")
        .expect("still found");
    assert!(
        owned.moved_from.is_none(),
        "a VPK owned by a sidecar must not be renamed"
    );
    assert!(addons.join("pak03_dir.vpk").is_file());
    assert!(!addons.join(&part.name).exists());
}

fn manifest(rel: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(rel)
}

fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn artifact_meta(
    schema: u64,
    model: u64,
    requires_shiv: Option<&str>,
    game: &str,
    fetched: &str,
    pack_json: &str,
) -> String {
    serde_json::json!({
        "schema": schema,
        "model": model,
        "requires_shiv": requires_shiv,
        "game": game,
        "fetched": fetched,
        "source": "https://deadlockconfig.com/",
        "source_sha256": sha256_hex(pack_json.as_bytes()),
    })
    .to_string()
}

fn serve_mirror<'a>(
    meta: &'a str,
    pack: &'a str,
) -> impl FnMut(&str) -> Result<String, String> + 'a {
    move |url| match url {
        u if u == complock::MIRROR_META_URL => Ok(meta.to_owned()),
        u if u == complock::MIRROR_PACK_URL => Ok(pack.to_owned()),
        other => Err(format!("unexpected url {other}")),
    }
}

fn serve_artifact<'a>(
    meta: &'a str,
    pack: &'a str,
) -> impl FnMut(&str) -> Result<String, String> + 'a {
    move |url| match url {
        u if u == complock::MIRROR_META_URL => Err("worker offline".into()),
        u if u == complock::ARTIFACT_META_URL => Ok(meta.to_owned()),
        u if u == complock::ARTIFACT_PACK_URL => Ok(pack.to_owned()),
        other => Err(format!("unexpected url {other}")),
    }
}

/// The site's ragdolls card as build 6860 serves it (22 Nov 2026): an
/// opt-in option with no `gameinfo_else`, fetched verbatim (#37).
const RAGDOLLS_6860: &str = include_str!("data/complock-6860-ragdolls.json");

/// The embedded asset with its ragdolls card swapped for `card`.
fn with_ragdolls(card: serde_json::Value) -> serde_json::Value {
    let mut doc = asset_value();
    let slot = doc["option"]
        .as_array_mut()
        .expect("options")
        .iter_mut()
        .find(|o| o["id"] == "ragdolls")
        .expect("the asset carries ragdolls");
    *slot = card;
    doc
}

#[test]
fn an_off_state_key_coming_or_going_is_not_a_schema_change() {
    let upstream: serde_json::Value = serde_json::from_str(RAGDOLLS_6860).expect("fixture");
    assert!(upstream.get("gameinfo_else").is_none());
    let mut before = upstream.clone();
    before["gameinfo_else"] = serde_json::json!({"cl_disable_ragdolls": "false"});
    let (now, then) = (
        with_ragdolls(upstream).to_string(),
        with_ragdolls(before).to_string(),
    );
    assert_eq!(complock::check_pack(&now, GAMEINFO_ASSET, &then), []);
    assert_eq!(complock::check_pack(&then, GAMEINFO_ASSET, &now), []);
}

#[test]
fn an_option_without_gameinfo_else_turns_off_by_leaving_its_line_out() {
    let mut live = with_ragdolls(serde_json::from_str(RAGDOLLS_6860).expect("fixture"));
    live["gameinfo"] = serde_json::Value::String(GAMEINFO_ASSET.to_owned());
    let live_pack = live.to_string();
    let live_meta = artifact_meta(
        complock::ARTIFACT_SCHEMA,
        complock::MODEL_LEVEL,
        None,
        "6860",
        "2026-12-01",
        &live_pack,
    );
    let loaded = complock::load_pack(serve_artifact(&live_meta, &live_pack), None);
    assert_eq!(loaded.origin(), complock::PackOrigin::Live);
    let ragdolls = loaded
        .options()
        .iter()
        .find(|o| o.id == "ragdolls")
        .expect("ragdolls");
    assert_eq!(
        ragdolls
            .convars
            .iter()
            .map(|e| (e.path.last().cloned(), e.value.clone()))
            .collect::<Vec<_>>(),
        [(
            Some("cl_disable_ragdolls".to_owned()),
            Some("true".to_owned())
        )]
    );
    assert!(ragdolls.off_convars.is_empty());
}

#[test]
fn pack_load_exposes_card_updated_dates_and_releases() {
    let expected_hud_date = complock::hud()
        .and_then(|h| h.updated.as_deref())
        .filter(|d| !d.is_empty())
        .or_else(|| (!complock::fetched().is_empty()).then_some(complock::fetched()));
    assert!(expected_hud_date.is_some());
    assert_eq!(complock::updated_date("complock-hud"), expected_hud_date);
    assert!(complock::updated_date("other").is_none());
    let loaded = complock::baked_pack();
    assert_eq!(loaded.updated_date("complock-hud"), expected_hud_date);
    assert!(loaded.release_for("complock-soundcap", None).is_some());
    assert!(matches!(
        loaded.published("complock-soundcap"),
        shiv_core::drift::Published::Current(_)
    ));
    assert_eq!(
        loaded.published_for_title("Sound stack update cap"),
        shiv_core::drift::Published::Unknown
    );
    assert_eq!(
        loaded.published_for_title("Retired Nonexistent Pack"),
        shiv_core::drift::Published::Gone
    );
    assert_eq!(loaded.last_slot(), complock::last_slot());
}

fn mirror_meta_without_model(
    game: &str,
    fetched: &str,
    release_tag: &str,
    pack_json: &str,
) -> String {
    serde_json::json!({
        "schema": complock::ARTIFACT_SCHEMA,
        "game": game,
        "fetched": fetched,
        "source": "https://deadlockconfig.com/",
        "source_sha256": sha256_hex(pack_json.as_bytes()),
        "mirror_repo": complock::MIRROR_REPO,
        "release_tag": release_tag,
    })
    .to_string()
}

fn live_mirror_pack_json(game: &str, option_date: &str) -> String {
    let mut doc = asset_value();
    let gameinfo =
        std::fs::read_to_string(manifest("assets/complock-gameinfo.gi")).expect("gameinfo");
    doc["game"] = serde_json::json!(game);
    doc["gameinfo"] = serde_json::Value::String(gameinfo);
    doc["option"][0]["updated"]["date"] = serde_json::json!(option_date);
    doc.to_string()
}

#[test]
fn live_pack_data_loads_from_mirror_worker_caches_and_skips_rewrite_when_unchanged() {
    let dir = tempfile::tempdir().expect("tempdir");
    let pack_json = live_mirror_pack_json("6865", "2026-12-03");
    let meta_json =
        mirror_meta_without_model("6865", "2026-12-03", "packs-b6865-abcdef12", &pack_json);
    let expected_sha = sha256_hex(pack_json.as_bytes());

    let mut urls = Vec::new();
    let loaded = complock::load_pack(
        |url| {
            urls.push(url.to_owned());
            if url == complock::MIRROR_META_URL {
                Ok(meta_json.clone())
            } else if url == complock::MIRROR_PACK_URL {
                Ok(pack_json.clone())
            } else {
                Err(format!("unexpected url {url}"))
            }
        },
        Some(dir.path()),
    );
    assert_eq!(urls, [complock::MIRROR_META_URL, complock::MIRROR_PACK_URL]);
    assert_eq!(loaded.origin(), complock::PackOrigin::Live);
    assert_eq!(loaded.game(), "6865");
    assert_eq!(loaded.fetched(), "2026-12-03");
    assert_eq!(loaded.source_sha256(), expected_sha);
    assert_eq!(loaded.release_tag(), Some("packs-b6865-abcdef12"));
    assert!(!loaded.too_old());
    assert!(!loaded.waiting());

    let cache_path = dir.path().join(complock::PACK_CACHE_FILE);
    let meta_path = dir.path().join(complock::PACK_META_CACHE_FILE);
    assert_eq!(std::fs::read_to_string(&cache_path).unwrap(), pack_json);
    let meta_val: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&meta_path).unwrap()).unwrap();
    assert_eq!(meta_val["source_sha256"], expected_sha);
    assert_eq!(meta_val["game"], "6865");
    assert_eq!(meta_val["release_tag"], "packs-b6865-abcdef12");

    // Re-loading the identical mirror payload only fetches meta.json and skips cache rewrites.
    let pack_mtime_before = std::fs::metadata(&cache_path).unwrap().modified().unwrap();
    let meta_mtime_before = std::fs::metadata(&meta_path).unwrap().modified().unwrap();
    std::thread::sleep(std::time::Duration::from_millis(20));
    let mut second_urls = Vec::new();
    let second = complock::load_pack(
        |url| {
            second_urls.push(url.to_owned());
            assert_eq!(url, complock::MIRROR_META_URL);
            Ok(meta_json.clone())
        },
        Some(dir.path()),
    );
    assert_eq!(second_urls, [complock::MIRROR_META_URL]);
    assert_eq!(second.origin(), complock::PackOrigin::Live);
    assert_eq!(second.release_tag(), Some("packs-b6865-abcdef12"));
    assert_eq!(
        std::fs::metadata(&cache_path).unwrap().modified().unwrap(),
        pack_mtime_before
    );
    assert_eq!(
        std::fs::metadata(&meta_path).unwrap().modified().unwrap(),
        meta_mtime_before
    );
}

#[test]
fn mirror_app_min_above_pack_app_version_refuses_without_clobbering_cache() {
    let dir = tempfile::tempdir().expect("tempdir");
    let valid_json = live_mirror_pack_json("6860", "2026-12-01");
    let valid_meta =
        mirror_meta_without_model("6860", "2026-12-01", "packs-b6860-11111111", &valid_json);
    let primed = complock::load_pack(serve_mirror(&valid_meta, &valid_json), Some(dir.path()));
    assert_eq!(primed.origin(), complock::PackOrigin::Live);

    let mut newer_doc: serde_json::Value = serde_json::from_str(&valid_json).unwrap();
    newer_doc["game"] = serde_json::json!("6900");
    newer_doc["app_min"] = serde_json::json!(complock::PACK_APP_VERSION + 1);
    let newer_json = newer_doc.to_string();
    let newer_meta =
        mirror_meta_without_model("6900", "2026-12-10", "packs-b6900-22222222", &newer_json);

    let loaded = complock::load_pack(serve_mirror(&newer_meta, &newer_json), Some(dir.path()));
    assert!(loaded.too_old());
    assert!(loaded.needs_update(|_| false));
    assert_eq!(loaded.origin(), complock::PackOrigin::Cache);
    assert_eq!(loaded.game(), "6860");
    assert_eq!(
        std::fs::read_to_string(dir.path().join(complock::PACK_CACHE_FILE)).unwrap(),
        valid_json
    );
}

#[test]
fn github_fallback_does_not_downgrade_newer_cache_and_overrides_stale_mirror() {
    let dir = tempfile::tempdir().expect("tempdir");
    let newer_pack = live_mirror_pack_json("6865", "2026-12-03");
    let newer_meta =
        mirror_meta_without_model("6865", "2026-12-03", "packs-b6865-33333333", &newer_pack);
    let primed = complock::load_pack(serve_mirror(&newer_meta, &newer_pack), Some(dir.path()));
    assert_eq!(primed.origin(), complock::PackOrigin::Live);
    assert_eq!(primed.game(), "6865");

    let older_pack = live_mirror_pack_json("6860", "2026-12-01");
    let older_meta = artifact_meta(
        complock::ARTIFACT_SCHEMA,
        complock::MODEL_LEVEL,
        None,
        "6860",
        "2026-12-01",
        &older_pack,
    );
    let fallback = complock::load_pack(serve_artifact(&older_meta, &older_pack), Some(dir.path()));
    assert_eq!(fallback.origin(), complock::PackOrigin::Cache);
    assert_eq!(fallback.game(), "6865");
    assert_eq!(fallback.fetched(), "2026-12-03");
    assert_eq!(
        std::fs::read_to_string(dir.path().join(complock::PACK_CACHE_FILE)).unwrap(),
        newer_pack
    );

    // When the mirror worker lags behind cache but GitHub Releases has a newer build, GitHub wins.
    let newest_pack = live_mirror_pack_json("6870", "2026-12-10");
    let newest_meta =
        mirror_meta_without_model("6870", "2026-12-10", "packs-b6870-44444444", &newest_pack);
    let upgraded = complock::load_pack(
        |url| match url {
            u if u == complock::MIRROR_META_URL => Ok(older_meta.clone()),
            u if u == complock::ARTIFACT_META_URL => Ok(newest_meta.clone()),
            u if u == complock::ARTIFACT_PACK_URL => Ok(newest_pack.clone()),
            other => Err(format!("unexpected url {other}")),
        },
        Some(dir.path()),
    );
    assert_eq!(upgraded.origin(), complock::PackOrigin::Live);
    assert_eq!(upgraded.game(), "6870");
    assert_eq!(upgraded.release_tag(), Some("packs-b6870-44444444"));
}

#[test]
fn malformed_mirror_payload_falls_back_without_clobbering_cache() {
    let dir = tempfile::tempdir().expect("tempdir");
    let valid_json = live_mirror_pack_json("6860", "2026-12-01");
    let valid_meta =
        mirror_meta_without_model("6860", "2026-12-01", "packs-b6860-11111111", &valid_json);
    let primed = complock::load_pack(serve_mirror(&valid_meta, &valid_json), Some(dir.path()));
    assert_eq!(primed.origin(), complock::PackOrigin::Live);

    let fallback = complock::load_pack(
        |url| {
            if url == complock::MIRROR_META_URL {
                Ok("<html><body>502 Bad Gateway</body></html>".into())
            } else {
                Err("artifact offline".into())
            }
        },
        Some(dir.path()),
    );
    assert_eq!(fallback.origin(), complock::PackOrigin::Cache);
    assert_eq!(fallback.game(), "6860");
    assert_eq!(
        std::fs::read_to_string(dir.path().join(complock::PACK_CACHE_FILE)).unwrap(),
        valid_json
    );
}

#[test]
fn v3_pack_fields_paks_multi_flag_variants_and_included_parse_cleanly() {
    let pack_json = serde_json::json!({
        "game": "6865",
        "gameinfo": "GameInfo { ConVars { \"fps_max\" \"1\" } }",
        "files": {
            "hud.vpk": {"title": "HUD++", "parts": [{"name": "pak01_dir.vpk", "size": 10, "crc": 1, "csize": 5, "url": ["/dl/hud.z"]}]},
            "hud_a.vpk": {"title": "HUD++ A", "parts": [{"name": "pak01_dir.vpk", "size": 11, "crc": 2, "csize": 6, "url": ["/dl/hud_a.z"]}]},
            "hud_ab.vpk": {"title": "HUD++ AB", "parts": [{"name": "pak01_dir.vpk", "size": 12, "crc": 3, "csize": 7, "url": ["/dl/hud_ab.z"]}]},
            "extra1.vpk": {"title": "Extra 1", "parts": [{"name": "pak04_dir.vpk", "size": 20, "crc": 4, "csize": 8, "url": ["/dl/e1.z"]}]},
            "extra2.vpk": {"title": "Extra 2", "parts": [{"name": "pak05_dir.vpk", "size": 30, "crc": 5, "csize": 9, "url": ["/dl/e2.z"]}]}
        },
        "base": [{
            "id": "hud",
            "title": "HUD++",
            "pak": "hud.vpk",
            "variants": {"a": "hud_a.vpk", "a+b": "hud_ab.vpk"},
            "choice": [
                {"id": "def", "title": "Default", "default": true},
                {"id": "alt", "title": "Alt", "flag": "a"}
            ]
        }],
        "option": [
            {
                "id": "opt_b",
                "title": "Option B",
                "flag": "b",
                "paks": ["extra1.vpk", "extra2.vpk"],
                "gameinfo_off": {"r_shadows": "0"}
            },
            {
                "id": "opt_sub",
                "title": "Sub Option",
                "included": "opt_b",
                "pak": "extra1.vpk"
            }
        ]
    })
    .to_string();
    let meta_json =
        mirror_meta_without_model("6865", "2026-12-03", "packs-b6865-55555555", &pack_json);
    let loaded = complock::load_pack(serve_mirror(&meta_json, &pack_json), None);
    assert_eq!(loaded.origin(), complock::PackOrigin::Live);
    let hud = loaded.hud().expect("hud");
    assert_eq!(hud.pak_for_flags(1, &[]).unwrap().title, "HUD++ A");
    assert_eq!(hud.pak_for_flags(1, &["b"]).unwrap().title, "HUD++ AB");

    let opt_b = loaded.options().iter().find(|o| o.id == "opt_b").unwrap();
    assert_eq!(opt_b.flag.as_deref(), Some("b"));
    assert_eq!(opt_b.off_comment_convars.len(), 1);
    assert_eq!(opt_b.pak.as_ref().unwrap().parts.len(), 2);

    let opt_sub = loaded.options().iter().find(|o| o.id == "opt_sub").unwrap();
    assert_eq!(opt_sub.included.as_deref(), Some("opt_b"));
}

#[test]
fn gameinfo_matches_pack_detects_reset_and_ignores_user_fov() {
    let pack = complock::baked_pack();
    let mut entries = pack.entries();
    assert!(complock::gameinfo_matches_pack(&entries, &pack));

    // User-customized FOV (r_aspectratio) still counts as matching the pack.
    if let Some(fov) = entries
        .iter_mut()
        .find(|e| e.path.last().is_some_and(|n| n == "r_aspectratio"))
    {
        fov.value = Some("2.45".into());
    }
    assert!(complock::gameinfo_matches_pack(&entries, &pack));

    // Resetting/removing another baseline ConVar marks gameinfo as outdated.
    let target_idx = entries
        .iter()
        .position(|e| e.path.last().is_some_and(|n| n != "r_aspectratio"))
        .expect("non-fov convar");
    entries.remove(target_idx);
    assert!(!complock::gameinfo_matches_pack(&entries, &pack));
}

#[test]
fn enhanced_hud_parses_resolves_caches_and_integrates_with_pack_load() {
    let pack = complock::baked_pack();
    let hud = pack.hud().expect("baked hud");
    let def_crc = hud
        .pak_of_choice(1)
        .and_then(|p| p.parts.first())
        .map(|pt| pt.crc)
        .expect("default hud crc");
    let nodamage_idx = hud
        .choices
        .iter()
        .position(|c| c.flag.as_deref() == Some("nodamage"))
        .expect("nodamage choice");
    let nodamage_crc = hud
        .pak_of_choice(nodamage_idx)
        .and_then(|p| p.parts.first())
        .map(|pt| pt.crc)
        .expect("nodamage crc");

    let enhanced_json = serde_json::json!({
        "schema": 1,
        "game": "6860",
        "fetched": "2026-12-06",
        "release_tag": "packs-b6860-2ed68946",
        "patches_sha256": "abc123",
        "enhancements": [
            {"id": "noZiplineBuff", "title": "Hide Zipline Boost Buff", "desc": "Hides boost buff."}
        ],
        "hud": {
            "default": {
                "title": "HUD++ (Enhanced)",
                "upstream_crc": def_crc,
                "parts": [{
                    "name": "pak01_dir.vpk",
                    "size": 1000,
                    "crc": 0x11223344u32,
                    "csize": 500,
                    "url": "/dl/pack/hud_enhanced.1234567890.z"
                }]
            },
            "variants": {
                "nodamage": {
                    "title": "HUD++ with hidden damage numbers (Enhanced)",
                    "upstream_crc": nodamage_crc,
                    "parts": [{
                        "name": "pak01_dir.vpk",
                        "size": 1001,
                        "crc": 0x55667788u32,
                        "csize": 501,
                        "url": "/dl/pack/hud_nodamage_enhanced.abcdef1234.z"
                    }]
                }
            }
        }
    })
    .to_string();

    let parsed = complock::EnhancedHud::parse(&enhanced_json).expect("parse enhanced");
    assert_eq!(parsed.enhancements.len(), 1);
    let def_pak = parsed.pak_for_flags(hud, 1, &[]).expect("enhanced def");
    assert_eq!(
        def_pak.parts[0].urls[0],
        format!(
            "{}/dl/pack/hud_enhanced.1234567890.z",
            complock::MIRROR_SITE
        )
    );
    assert!(parsed.matches_upstream(hud, 1, &[]));
    assert!(parsed.matches_upstream(hud, nodamage_idx, &[]));
    assert_eq!(
        parsed
            .pak_for_flags(hud, nodamage_idx, &[])
            .expect("enhanced nodamage")
            .parts[0]
            .crc,
        0x55667788
    );

    // Reject path traversal and oversized payloads.
    let traversal =
        enhanced_json.replace("/dl/pack/hud_enhanced.1234567890.z", "/dl/pack/../secret.z");
    assert!(complock::EnhancedHud::parse(&traversal).is_none());
    let oversized = " ".repeat(complock::MAX_ENHANCED_BYTES + 1);
    assert!(complock::EnhancedHud::parse(&oversized).is_none());

    // Live load caches to disk (with GitHub Releases fallback), then offline fallback reads cache.
    let dir = tempfile::tempdir().expect("tempdir");
    let mut enh_urls = Vec::new();
    let loaded_live = complock::load_enhanced_hud(
        |url| {
            enh_urls.push(url.to_owned());
            if url == complock::ENHANCED_HUD_URL {
                Err("worker offline".into())
            } else if url == complock::ARTIFACT_ENHANCED_HUD_URL {
                Ok(enhanced_json.clone())
            } else {
                Err(format!("unexpected url {url}"))
            }
        },
        Some(dir.path()),
    )
    .expect("live enhanced via github fallback");
    assert_eq!(
        enh_urls,
        [
            complock::ENHANCED_HUD_URL,
            complock::ARTIFACT_ENHANCED_HUD_URL
        ]
    );
    assert_eq!(loaded_live, parsed);
    assert_eq!(
        loaded_live.release_tag.as_deref(),
        Some("packs-b6860-2ed68946")
    );
    assert!(dir.path().join(complock::ENHANCED_CACHE_FILE).is_file());

    let loaded_cached = complock::load_enhanced_hud(|_| Err("offline".into()), Some(dir.path()))
        .expect("cached enhanced");
    assert_eq!(loaded_cached, parsed);

    // PackLoad integrates enhanced revisions into published() and release_for().
    let enh_rev = complock::revision(def_pak);
    let pack_with_enh = pack.with_enhanced_hud(Some(parsed));
    match pack_with_enh.published("complock-hud") {
        shiv_core::drift::Published::Current(revs) => {
            assert!(revs.contains(&enh_rev), "missing enhanced rev {enh_rev}");
        }
        other => panic!("expected Published::Current, got {other:?}"),
    }
    assert_eq!(
        pack_with_enh
            .release_for("complock-hud", Some(&enh_rev))
            .map(|p| p.title.as_str()),
        Some("HUD++ (Enhanced)")
    );
}

#[test]
fn complock_entries_disable_scene_system_fog_in_stock_gameinfo() {
    let stock_gi = concat!(
        "\"GameInfo\"\n",
        "{\n",
        "\tgame\t\"citadel\"\n",
        "\tFileSystem\n",
        "\t{\n",
        "\t\tSearchPaths\n",
        "\t\t{\n",
        "\t\t\tGame\tcitadel/addons\n",
        "\t\t\tGame\tcitadel\n",
        "\t\t}\n",
        "\t}\n",
        "\tSceneSystem\n",
        "\t{\n",
        "\t\tCSMCascadeResolution\t2048\n",
        "\t\t\"NonTexturedGradientFog\"\t\"1\"\n",
        "\t\t\"CubemapFog\"\t\"1\"\n",
        "\t\t\"VolumetricFog\"\t\"1\"\n",
        "\t\tTonemapping\t0\n",
        "\t}\n",
        "\tConVars\n",
        "\t{\n",
        "\t\t\"r_aspectratio\"\t\"0\"\n",
        "\t\t\"fps_max\"\t\"400\"\n",
        "\t}\n",
        "}\n",
    );
    let dir = tempfile::tempdir().expect("tempdir");
    let paths = shiv_core::game::GamePaths::from_root(dir.path().join("Deadlock"));
    std::fs::create_dir_all(paths.gameinfo.parent().expect("citadel dir")).expect("mkdir");
    std::fs::write(&paths.gameinfo, stock_gi).expect("write stock gameinfo");

    let pack = complock::baked_pack();
    let before = shiv_core::perf::read_current(&paths).expect("read before");
    assert!(!complock::gameinfo_matches_pack(&before, &pack));

    shiv_core::perf::apply(&paths, pack.entries_slice()).expect("apply complock entries");

    let mut after = shiv_core::perf::read_current(&paths).expect("read after");
    let val_of = |entries: &[shiv_core::perf::ConfigEntry], section: &str, key: &str| {
        entries
            .iter()
            .find(|e| {
                e.path.len() == 2
                    && e.path[0].eq_ignore_ascii_case(section)
                    && e.path[1].eq_ignore_ascii_case(key)
            })
            .and_then(|e| e.value.as_deref())
            .map(str::to_owned)
    };
    assert_eq!(
        val_of(&after, "SceneSystem", "NonTexturedGradientFog").as_deref(),
        Some("0")
    );
    assert_eq!(
        val_of(&after, "SceneSystem", "CubemapFog").as_deref(),
        Some("0")
    );
    assert_eq!(
        val_of(&after, "SceneSystem", "VolumetricFog").as_deref(),
        Some("0")
    );
    assert_eq!(
        val_of(&after, "SceneSystem", "CSMCascadeResolution").as_deref(),
        Some("2048")
    );
    assert!(complock::gameinfo_matches_pack(&after, &pack));

    if let Some(vfog) = after
        .iter_mut()
        .find(|e| e.path.len() == 2 && e.path[1].eq_ignore_ascii_case("VolumetricFog"))
    {
        vfog.value = Some("1".into());
    }
    assert!(!complock::gameinfo_matches_pack(&after, &pack));
}

#[test]
fn check_pack_still_rejects_gameinfo_with_only_scene_system_and_no_convars() {
    let only_scene = "\"GameInfo\"\n{\n\tSceneSystem\n\t{\n\t\t\"VolumetricFog\"\t\"0\"\n\t}\n}\n";
    assert_eq!(
        complock::check_pack(OPTIONS_ASSET, only_scene, OPTIONS_ASSET),
        [complock::PackProblem::GameinfoUnmapped]
    );
}

#[test]
fn check_gameinfo_unmapped_changes_flags_unmapped_rendering_edits() {
    assert_eq!(
        complock::check_gameinfo_unmapped_changes(GAMEINFO_ASSET, GAMEINFO_ASSET),
        []
    );

    // Changes to mapped keys (SceneSystem fog or ConVars) and unmonitored metadata are allowed.
    let allowed = GAMEINFO_ASSET
        .replace("\"VolumetricFog\"\t\"0\"", "\"VolumetricFog\"\t\"1\"")
        .replace("\"fps_max\"\t\t\"400\"", "\"fps_max\"\t\t\"300\"")
        .replace(
            "48C04ECAFC6448F8D3F41F0AA3A15D065501751CF45FBE32DF6CB951BC4F7F6E",
            "0000",
        );
    assert_eq!(
        complock::check_gameinfo_unmapped_changes(&allowed, GAMEINFO_ASSET),
        []
    );

    // Unmapped rendering/engine changes fail closed without masquerading as model changes.
    let changed = GAMEINFO_ASSET
        .replace("Tonemapping 0", "Tonemapping 1")
        .replace(
            "GrassCastsShadows\t\t\t\t1",
            "GrassCastsShadows\t\t\t\t0\n\t\tNewRenderFlag\t\t\t\t1",
        );
    let problems = complock::check_gameinfo_unmapped_changes(&changed, GAMEINFO_ASSET);
    assert_eq!(problems.len(), 3, "{problems:?}");
    for p in &problems {
        assert!(!p.is_model_change(), "{p:?}");
    }
    assert!(
        problems.contains(&complock::PackProblem::UnmappedGameinfoChange {
            path: "SceneSystem/Tonemapping".into(),
            before: Some("0".into()),
            after: Some("1".into()),
        })
    );
    assert!(
        problems.contains(&complock::PackProblem::UnmappedGameinfoChange {
            path: "WorldRenderer/GrassCastsShadows".into(),
            before: Some("1".into()),
            after: Some("0".into()),
        })
    );
    assert!(
        problems.contains(&complock::PackProblem::UnmappedGameinfoChange {
            path: "WorldRenderer/NewRenderFlag".into(),
            before: None,
            after: Some("1".into()),
        })
    );

    assert!(matches!(
        complock::check_gameinfo_unmapped_changes("GameInfo { unclosed", GAMEINFO_ASSET).as_slice(),
        [complock::PackProblem::Unparsed(_)]
    ));
}
