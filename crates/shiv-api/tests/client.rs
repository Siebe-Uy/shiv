use std::io::Read;
use std::path::Path;
use std::thread;

use shiv_api::{ApiError, Client};
use tiny_http::{Header, Response, Server};

/// Serves `n` requests with `handler`, returning the base URL.
fn stub<F>(n: usize, handler: F) -> String
where
    F: Fn(&tiny_http::Request) -> Response<std::io::Cursor<Vec<u8>>> + Send + 'static,
{
    stub_mut(n, move |req| handler(req))
}

fn stub_mut<F>(n: usize, handler: F) -> String
where
    F: Fn(&mut tiny_http::Request) -> Response<std::io::Cursor<Vec<u8>>> + Send + 'static,
{
    let server = Server::http("127.0.0.1:0").unwrap();
    let url = format!("http://{}", server.server_addr().to_ip().unwrap());
    thread::spawn(move || {
        for _ in 0..n {
            let Ok(mut req) = server.recv() else { return };
            let resp = handler(&mut req);
            let _ = req.respond(resp);
        }
    });
    url
}

/// Announces 1000 bytes, sends 10, then closes the connection.
fn truncated_server() -> std::net::SocketAddr {
    use std::io::Write;
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    thread::spawn(move || {
        if let Ok((mut sock, _)) = listener.accept() {
            let mut buf = [0u8; 4096];
            let _ = sock.read(&mut buf);
            let _ = sock.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 1000\r\n\r\n0123456789");
        }
    });
    addr
}

fn json(body: &str) -> Response<std::io::Cursor<Vec<u8>>> {
    Response::from_string(body)
        .with_header(Header::from_bytes("Content-Type", "application/json").unwrap())
}

#[test]
fn list_mods_parses_array() {
    let url = stub(1, |req| {
        assert_eq!(req.url(), "/v2/mods");
        json(
            r#"[{"id":"a","remoteId":"123","name":"Mod A","description":null,"category":"Skins",
            "author":"Amy","likes":3,"downloadCount":9,"tags":["x"],"images":["i.png"],
            "thumbnailUrl":null,"isNSFW":false,"remoteAddedAt":"2025-01-01T00:00:00.000Z",
            "someFutureField":{"a":1}},
            {"id":"b","remoteId":"124","name":"Mod B"}]"#,
        )
    });
    let mods = Client::new(&url).list_mods().unwrap();
    assert_eq!(mods.len(), 2);
    assert_eq!(mods[0].remote_id, "123");
    assert_eq!(mods[0].download_count, 9);
    assert_eq!(mods[0].category.as_deref(), Some("Skins"));
    assert_eq!(mods[1].name, "Mod B");
    assert!(mods[1].description.is_none());
}

#[test]
fn downloads_parses_files() {
    let url = stub(1, |req| {
        assert_eq!(req.url(), "/v2/mods/123/downloads");
        json(
            r#"{"count":1,"downloads":[{"url":"https://m/x.zip","size":42,"name":"x.zip",
            "description":null,"createdAt":null,"updatedAt":null,"md5Checksum":null}]}"#,
        )
    });
    let files = Client::new(&url).downloads("123").unwrap();
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].url, "https://m/x.zip");
    assert_eq!(files[0].name, "x.zip");
    assert_eq!(files[0].size, Some(42));
}

#[test]
fn perf_catalog_304_returns_none() {
    let url = stub(1, |req| {
        let inm = req
            .headers()
            .iter()
            .find(|h| h.field.equiv("If-None-Match"))
            .map(|h| h.value.to_string());
        assert_eq!(inm.as_deref(), Some("\"v1\""));
        Response::from_string("").with_status_code(304)
    });
    assert!(
        Client::new(&url)
            .perf_catalog(Some("\"v1\""))
            .unwrap()
            .is_none()
    );
}

#[test]
fn perf_catalog_200_returns_body_and_etag() {
    let url = stub(1, |req| {
        assert_eq!(req.url(), "/v2/perf-catalog");
        json(r#"{"version":"v2"}"#).with_header(Header::from_bytes("ETag", "\"v2\"").unwrap())
    });
    let (etag, body) = Client::new(&url).perf_catalog(None).unwrap().unwrap();
    assert_eq!(etag, "\"v2\"");
    assert_eq!(body, br#"{"version":"v2"}"#);
}

#[test]
fn fetch_writes_file_and_reports_progress() {
    let payload = vec![7u8; 20_000];
    let p = payload.clone();
    let url = stub(1, move |_| Response::from_data(p.clone()));
    let dir = tempfile::tempdir().unwrap();
    let dest = dir.path().join("m.zip");
    let mut last = (0, None);
    let mut calls = 0;
    Client::new(&url)
        .fetch(&format!("{url}/f"), &dest, |d, t| {
            last = (d, t);
            calls += 1;
        })
        .unwrap();
    assert_eq!(std::fs::read(&dest).unwrap(), payload);
    assert!(calls >= 1);
    assert_eq!(last, (20_000, Some(20_000)));
    assert!(!dir.path().join("m.zip.part").exists());
}

#[test]
fn fetch_removes_partial_file_on_error() {
    // Server announces 1000 bytes, sends 10, then closes: error after bytes were written.
    let addr = truncated_server();
    let dir = tempfile::tempdir().unwrap();
    let dest = dir.path().join("m.zip");
    let r = Client::new("http://unused").fetch(&format!("http://{addr}/f"), &dest, |_, _| {});
    assert!(r.is_err());
    assert!(!dest.exists());
    assert!(!dir.path().join("m.zip.part").exists());
}

#[test]
fn fetch_cancellable_stops_and_removes_partial_file() {
    use std::sync::atomic::{AtomicBool, Ordering};
    let payload = vec![7u8; 1_000_000];
    let url = stub(1, move |_| Response::from_data(payload.clone()));
    let dir = tempfile::tempdir().unwrap();
    let dest = dir.path().join("m.zip");
    let cancel = AtomicBool::new(false);
    let mut calls = 0;
    let r = Client::new(&url).fetch_cancellable(
        &format!("{url}/f"),
        &dest,
        &cancel,
        |_, _| {
            calls += 1;
            cancel.store(true, Ordering::Relaxed);
        },
        None,
    );
    assert!(matches!(r, Err(ApiError::Cancelled)), "{r:?}");
    assert_eq!(calls, 1);
    assert!(!dest.exists());
    assert!(!dir.path().join("m.zip.part").exists());
}

#[test]
fn fetch_cancellable_set_before_start_does_not_request() {
    use std::sync::atomic::AtomicBool;
    let dir = tempfile::tempdir().unwrap();
    let dest = dir.path().join("m.zip");
    let r = Client::new("http://unused").fetch_cancellable(
        "http://127.0.0.1:9/f",
        &dest,
        &AtomicBool::new(true),
        |_, _| {},
        None,
    );
    assert!(matches!(r, Err(ApiError::Cancelled)), "{r:?}");
    assert!(!dir.path().join("m.zip.part").exists());
}

/// The download-phase cancel latency, the cancellable half of the install
/// gate's cancel budget (docs/perf-results.md, issue #10): how long
/// `fetch_cancellable` takes to return `Cancelled` once the flag is set,
/// against a loopback stub. The flag is checked before every 64 KiB
/// chunk, so this measures the floor — one in-flight chunk; a real
/// network bounds the return by that chunk's arrival, not by the check.
/// Print-only like the install probe: run with `--release --nocapture`
/// on the machine being recorded. The extraction that follows a download
/// has no flag check at all; that verdict is recorded in
/// docs/perf-results.md, not measured here.
#[test]
#[ignore = "a timing probe: run with --release --nocapture, record in docs/perf-results.md"]
fn cancelled_fetch_returns_within_one_chunk() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::mpsc;
    use std::time::{Duration, Instant};

    let payload = vec![7u8; 64 * 1024 * 1024];
    let url = stub(1, move |_| Response::from_data(payload.clone()));
    let dir = tempfile::tempdir().unwrap();
    let dest = dir.path().join("m.zip");

    let cancel = Arc::new(AtomicBool::new(false));
    let first_chunk = Arc::new(AtomicBool::new(false));
    let (returned, outcome) = mpsc::channel();
    let (worker_cancel, worker_first_chunk) = (cancel.clone(), first_chunk.clone());
    thread::spawn(move || {
        let r = Client::new(&url).fetch_cancellable(
            &format!("{url}/f"),
            &dest,
            &worker_cancel,
            |_, _| worker_first_chunk.store(true, Ordering::Relaxed),
            None,
        );
        returned.send(r).unwrap();
    });
    while !first_chunk.load(Ordering::Relaxed) {
        thread::sleep(Duration::from_micros(100));
    }
    let started = Instant::now();
    cancel.store(true, Ordering::Relaxed);
    let r = outcome.recv().unwrap();
    let latency = started.elapsed();
    assert!(matches!(r, Err(ApiError::Cancelled)), "{r:?}");
    assert!(!dir.path().join("m.zip").exists());
    println!(
        "cancel → Err(Cancelled) in {latency:.3?} (loopback stub, 64 MiB body, 64 KiB chunks)"
    );
}

#[test]
fn fetch_rejects_empty_body() {
    let url = stub(1, |_| Response::from_data(Vec::new()));
    let dir = tempfile::tempdir().unwrap();
    let dest = dir.path().join("m.zip");
    let r = Client::new(&url).fetch(&format!("{url}/f"), &dest, |_, _| {});
    assert!(matches!(r, Err(ApiError::EmptyDownload)), "{r:?}");
    assert!(!dest.exists());
    assert!(!dir.path().join("m.zip.part").exists());
}

#[test]
fn fetch_rejects_short_body() {
    let addr = truncated_server();
    let dir = tempfile::tempdir().unwrap();
    let dest = dir.path().join("m.zip");
    let r = Client::new("http://unused").fetch(&format!("http://{addr}/f"), &dest, |_, _| {});
    assert!(
        matches!(
            r,
            Err(ApiError::Incomplete { .. } | ApiError::Io(_) | ApiError::Network(_))
        ),
        "{r:?}"
    );
    assert!(!Path::new(&dest).exists());
    let mut leftovers = String::new();
    for e in std::fs::read_dir(dir.path()).unwrap() {
        leftovers.push_str(&e.unwrap().file_name().to_string_lossy());
    }
    assert!(leftovers.is_empty(), "{leftovers}");
}

#[test]
fn http_error_status_is_reported() {
    let url = stub(1, |_| Response::from_string("nope").with_status_code(404));
    let r = Client::new(&url).downloads("1");
    assert!(
        matches!(r, Err(ApiError::Http { status: 404, .. })),
        "{r:?}"
    );
}

#[test]
fn list_mods_skips_rows_missing_remote_id() {
    let url = stub(1, |_| {
        json(
            r#"[{"id":"a","remoteId":"1","name":"Good"},
            {"id":"b","name":"No remote id"},
            {"id":"c","remoteId":"3","name":"Null likes","likes":null},
            {"id":"d","remoteId":"4","name":"Also good","likes":2}]"#,
        )
    });
    let mods = Client::new(&url).list_mods().unwrap();
    let names: Vec<&str> = mods.iter().map(|m| m.name.as_str()).collect();
    assert_eq!(names, ["Good", "Also good"]);
}

#[test]
fn list_mods_all_valid_unchanged() {
    let url = stub(1, |_| {
        json(
            r#"[{"id":"a","remoteId":"1","name":"A","likes":1,"downloadCount":5},
            {"id":"b","remoteId":"2","name":"B","description":null}]"#,
        )
    });
    let mods = Client::new(&url).list_mods().unwrap();
    assert_eq!(mods.len(), 2);
    assert_eq!(
        (mods[0].id.as_str(), mods[0].likes, mods[0].download_count),
        ("a", 1, 5)
    );
    assert_eq!(mods[1].remote_id, "2");
}

mod gamebanana {
    use super::{json, stub};
    use shiv_api::{Comments, GameBananaClient};

    #[test]
    fn files_skip_archived_and_sort_newest_first() {
        let url = stub(1, |req| {
            assert_eq!(req.url(), "/Mod/42/ProfilePage");
            json(
                r#"{"_aFiles":[
                {"_sFile":"old.zip","_nFilesize":10,"_tsDateAdded":100,"_nDownloadCount":5},
                {"_sFile":"new.zip","_nFilesize":20,"_tsDateAdded":200,"_nDownloadCount":7},
                {"_sFile":"gone.zip","_bIsArchived":true},{"_nFilesize":1}]}"#,
            )
        });
        let files = GameBananaClient::new(&url).files("42", false).unwrap();
        let names: Vec<_> = files.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, ["new.zip", "old.zip"]);
        assert_eq!((files[0].size, files[0].downloads), (20, 7));
    }

    #[test]
    fn changelog_reads_versions_and_change_lists() {
        let url = stub(1, |req| {
            assert_eq!(req.url(), "/Sound/9/Updates?_nPage=2&_nPerpage=15");
            json(
                r#"{"_aMetadata":{"_nRecordCount":31,"_bIsComplete":false},"_aRecords":[
                {"_sName":"Fix","_sVersion":"1.2","_tsDateAdded":5,"_sText":"",
                 "_aChangeLog":[{"cat":"Bugfix","text":"Fixed it"},{"cat":"x","text":""}]},
                {"_sName":"Secret","_bIsPrivate":true}]}"#,
            )
        });
        let page = GameBananaClient::new(&url).changelog("9", true, 2).unwrap();
        assert_eq!(
            (page.total, page.complete, page.items.len()),
            (31, false, 1)
        );
        let e = &page.items[0];
        assert_eq!(e.version.as_deref(), Some("1.2"));
        assert_eq!(e.changes, [("Bugfix".to_owned(), "Fixed it".to_owned())]);
    }

    #[test]
    fn comments_skip_trashed_and_report_hidden() {
        let url = stub(2, |req| {
            if req.url().starts_with("/Mod/1/") {
                json(
                    r#"{"_aMetadata":{"_nRecordCount":2,"_bIsComplete":true},"_aRecords":[
                    {"_nStatus":"0","_sText":"<p>Nice</p>","_nReplyCount":1,"_aPoster":{"_sName":"Ann"}},
                    {"_nStatus":"3","_sText":"[trashed]"}]}"#,
                )
            } else {
                json(r#"{"_sErrorCode":"COMMENT_MODE_HIDDEN","_sErrorMessage":"hidden"}"#)
            }
        });
        let client = GameBananaClient::new(&url);
        let Comments::Page(page) = client.comments("1", false, 1).unwrap() else {
            panic!("expected comments");
        };
        assert_eq!(page.items.len(), 1);
        assert_eq!(page.items[0].author, "Ann");
        assert_eq!(page.items[0].replies, 1);
        assert_eq!(client.comments("2", false, 1).unwrap(), Comments::Hidden);
    }

    #[test]
    fn ids_must_be_digits() {
        let client = GameBananaClient::new("http://127.0.0.1:1");
        assert!(client.files("../x", false).is_err());
        assert!(client.comments("", false, 1).is_err());
    }

    #[test]
    fn non_hidden_error_code_is_reported_as_parse_error() {
        let url = stub(1, |_| {
            json(r#"{"_sErrorCode":"RATE_LIMITED","_aRecords":null,"_aMetadata":null}"#)
        });
        let err = GameBananaClient::new(&url)
            .comments("1", false, 1)
            .expect_err("non-hidden error code must fail");
        assert!(matches!(err, super::ApiError::Parse(msg) if msg.contains("RATE_LIMITED")));
    }

    #[test]
    fn list_deadlock_mods_and_download_files_parse_subfeed_and_profile_page() {
        let url = stub(3, |req| match req.url() {
            "/Game/20948/Subfeed?_nPage=1&_sSort=default" => json(
                r#"{"_aMetadata":{"_nRecordCount":1,"_bIsComplete":true},"_aRecords":[
                {"_idRow":777,"_sModelName":"Mod","_sName":"Clean HUD",
                 "_sProfileUrl":"https://gamebanana.com/mods/777",
                 "_aRootCategory":{"_sName":"HUD"},
                 "_aSubmitter":{"_sName":"Lux"},
                 "_nLikeCount":42,"_nViewCount":1200,"_bHasFiles":true,"_bIsNsfw":false,
                 "_aPreviewMedia":{"_aImages":[{"_sBaseUrl":"https://images.gamebanana.com/img","_sFile":"a.jpg"}]},
                 "_tsDateAdded":1700000000,"_tsDateModified":1700000100},
                {"_idRow":777,"_sModelName":"Mod","_sName":"Duplicate"}
                ]}"#,
            ),
            "/Mod/777/ProfilePage" => json(
                r#"{"_aFiles":[
                {"_sFile":"hud.zip","_nFilesize":512,"_tsDateAdded":200,"_sDownloadUrl":"https://gamebanana.com/dl/99","_sMd5Checksum":"abc"},
                {"_sFile":"old.zip","_nFilesize":256,"_tsDateAdded":100,"_sDownloadUrl":"https://gamebanana.com/dl/98","_bIsArchived":true}
                ]}"#,
            ),
            _ => super::Response::from_string("").with_status_code(404),
        });
        let gb = GameBananaClient::new(&url);
        let mods = gb.list_deadlock_mods(3).unwrap();
        assert_eq!(mods.len(), 1);
        assert_eq!(mods[0].remote_id, "777");
        assert_eq!(mods[0].name, "Clean HUD");
        assert_eq!(mods[0].category.as_deref(), Some("HUD"));
        assert_eq!(mods[0].author.as_deref(), Some("Lux"));
        assert_eq!(
            mods[0].thumbnail_url.as_deref(),
            Some("https://images.gamebanana.com/img/a.jpg")
        );
        assert!(
            mods[0]
                .remote_added_at
                .as_deref()
                .is_some_and(|s| s.ends_with('Z'))
        );

        let files = gb.download_files("777", false).unwrap();
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].name, "hud.zip");
        assert_eq!(files[0].url, "https://gamebanana.com/dl/99");
        assert_eq!(files[0].md5_checksum.as_deref(), Some("abc"));
    }
}

#[test]
fn fetch_follows_one_redirect_with_exact_request_count() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    let hits = Arc::new(AtomicUsize::new(0));
    let hits_for_server = hits.clone();
    let url = stub(2, move |req| {
        hits_for_server.fetch_add(1, Ordering::SeqCst);
        if req.url() == "/start" {
            Response::from_string("")
                .with_status_code(302)
                .with_header(Header::from_bytes("Location", "/final").unwrap())
        } else {
            assert_eq!(req.url(), "/final");
            Response::from_data(b"payload-bytes".to_vec())
        }
    });
    let dir = tempfile::tempdir().unwrap();
    let dest = dir.path().join("out.vpk");
    Client::new(&url)
        .fetch(&format!("{url}/start"), &dest, |_, _| {})
        .unwrap();
    assert_eq!(std::fs::read(&dest).unwrap(), b"payload-bytes");
    assert_eq!(hits.load(Ordering::SeqCst), 2);
}

#[test]
fn transport_errors_are_reported_as_network_not_file_io() {
    let err = Client::new("http://127.0.0.1:1")
        .list_mods()
        .expect_err("closed port must fail");
    assert!(
        matches!(err, ApiError::Network(_)),
        "expected ApiError::Network, got {err:?}"
    );
    assert!(!err.to_string().contains("file error"), "{err}");
}

#[test]
fn fetch_cancellable_follows_allowed_cross_origin_redirect_and_refuses_disallowed() {
    use std::sync::atomic::AtomicBool;

    let cdn = stub(1, |req| {
        assert_eq!(req.url(), "/asset.exe");
        Response::from_data(b"binary-bytes".to_vec())
    });
    let cdn_for_origin = cdn.clone();
    let origin = stub(2, move |req| match req.url() {
        "/allowed" => Response::from_string("").with_status_code(302).with_header(
            Header::from_bytes("Location", format!("{cdn_for_origin}/asset.exe")).unwrap(),
        ),
        "/disallowed" => Response::from_string("")
            .with_status_code(302)
            .with_header(Header::from_bytes("Location", "https://evil.example/asset.exe").unwrap()),
        _ => Response::from_string("").with_status_code(404),
    });

    let dir = tempfile::tempdir().unwrap();
    let cancel = AtomicBool::new(false);
    let origins = vec![origin.clone(), cdn];

    let ok_dest = dir.path().join("ok.exe");
    Client::new(&origin)
        .fetch_cancellable(
            &format!("{origin}/allowed"),
            &ok_dest,
            &cancel,
            |_, _| {},
            Some(&origins),
        )
        .unwrap();
    assert_eq!(std::fs::read(&ok_dest).unwrap(), b"binary-bytes");

    let bad_dest = dir.path().join("bad.exe");
    let err = Client::new(&origin)
        .fetch_cancellable(
            &format!("{origin}/disallowed"),
            &bad_dest,
            &cancel,
            |_, _| {},
            Some(&origins),
        )
        .expect_err("disallowed redirect origin must be refused");
    assert!(matches!(err, ApiError::RedirectRefused(_)), "{err:?}");
    assert!(!err.to_string().contains("could not parse"), "{err}");
    assert!(!bad_dest.exists());
}

#[test]
fn get_profile_parses_v1_to_v3_and_rejects_bad_ids() {
    let client_bad = Client::new("http://127.0.0.1:1");
    assert!(matches!(
        client_bad.get_profile("  "),
        Err(ApiError::Parse(_))
    ));
    assert!(matches!(
        client_bad.get_profile("../evil"),
        Err(ApiError::Parse(_))
    ));

    let url = stub(2, |req| match req.url() {
        "/v2/profiles/abc-123" => json(
            r#"{"version":"3","payload":{"mods":[{"remoteId":"123","submissionType":"mod"}],"loadOrder":["123"]}}"#,
        ),
        "/v2/profiles/v99" => json(r#"{"version":"99","payload":{"mods":[]}}"#),
        _ => Response::from_string("not found").with_status_code(404),
    });

    let profile = Client::new(&url).get_profile("abc-123").unwrap();
    assert_eq!(profile.version, "3");
    assert_eq!(profile.payload.mods.len(), 1);
    assert_eq!(profile.payload.mods[0].remote_id, "123");
    assert_eq!(
        profile.payload.mods[0].submission_type.as_deref(),
        Some("mod")
    );
    assert_eq!(profile.payload.load_order, ["123"]);

    assert!(matches!(
        Client::new(&url).get_profile("v99"),
        Err(ApiError::Parse(_))
    ));
}

#[test]
fn share_profile_posts_v3_payload_with_zero_telemetry_hardware_id() {
    use shiv_api::SharedProfileMod;
    let url = stub_mut(2, |req| {
        assert_eq!(req.url(), "/v2/profiles");
        assert_eq!(req.method().as_str(), "POST");
        let body = req.as_reader();
        let val: serde_json::Value = serde_json::from_reader(body).unwrap();
        assert_eq!(val["hardwareId"], "shiv");
        assert_eq!(val["version"], "3");
        if val["name"] == "Fail" {
            json(r#"{"id":null,"status":"error","error":"rate limited"}"#)
        } else {
            assert_eq!(val["profile"]["version"], "3");
            assert_eq!(val["profile"]["payload"]["mods"][0]["remoteId"], "42");
            json(r#"{"id":"share-xyz","status":"success"}"#)
        }
    });
    let client = Client::new(&url);
    let mods = vec![SharedProfileMod {
        remote_id: "42".into(),
        submission_type: Some("mod".into()),
        selected_download: None,
        selected_downloads: None,
        file_tree: None,
    }];
    let id = client
        .share_profile("Ranked", mods.clone(), vec!["42".into()])
        .unwrap();
    assert_eq!(id, "share-xyz");

    let err = client
        .share_profile("Fail", mods, vec!["42".into()])
        .expect_err("server error status must fail");
    assert!(err.to_string().contains("rate limited"), "{err}");
}

#[test]
fn fetch_resumes_truncated_download_via_range() {
    use std::io::Write;
    let payload: Vec<u8> = (0..10_000)
        .map(|i| u8::try_from(i % 251).unwrap())
        .collect();
    let split = 4_096usize;
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let p_clone = payload.clone();

    thread::spawn(move || {
        // First connection sends the first `split` bytes with ETag then drops.
        if let Ok((mut sock, _)) = listener.accept() {
            let mut req_buf = [0u8; 4096];
            let _ = sock.read(&mut req_buf);
            let hdr = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nETag: \"v1\"\r\nConnection: close\r\n\r\n",
                p_clone.len()
            );
            let _ = sock.write_all(hdr.as_bytes());
            let _ = sock.write_all(&p_clone[..split]);
        }
        // Second connection asserts Range + If-Range and sends 206 with the rest.
        if let Ok((mut sock, _)) = listener.accept() {
            let mut req_buf = [0u8; 4096];
            let n = sock.read(&mut req_buf).unwrap_or(0);
            let req_str = String::from_utf8_lossy(&req_buf[..n]).to_ascii_lowercase();
            assert!(
                req_str.contains(&format!("range: bytes={split}-")),
                "missing Range header:\n{req_str}"
            );
            assert!(
                req_str.contains("if-range: \"v1\""),
                "missing If-Range header:\n{req_str}"
            );
            let hdr = format!(
                "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {}-{}/{}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                split,
                p_clone.len() - 1,
                p_clone.len(),
                p_clone.len() - split
            );
            let _ = sock.write_all(hdr.as_bytes());
            let _ = sock.write_all(&p_clone[split..]);
        }
    });

    let dir = tempfile::tempdir().unwrap();
    let dest = dir.path().join("mod.zip");
    let mut progress_points = Vec::new();
    Client::new("http://unused")
        .fetch(&format!("http://{addr}/mod.zip"), &dest, |done, total| {
            progress_points.push((done, total));
        })
        .unwrap();

    assert_eq!(std::fs::read(&dest).unwrap(), payload);
    assert!(!dir.path().join("mod.zip.part").exists());
    assert!(!dir.path().join("mod.zip.part.meta").exists());
    assert_eq!(
        progress_points.last().copied(),
        Some((10_000, Some(10_000)))
    );
    assert!(
        progress_points.windows(2).all(|w| w[0].0 <= w[1].0),
        "progress must stay monotonic across resume: {progress_points:?}"
    );
}

#[test]
fn fetch_retries_transient_503_and_succeeds() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    let hits = Arc::new(AtomicUsize::new(0));
    let hits_srv = hits.clone();
    let url = stub(2, move |_| {
        if hits_srv.fetch_add(1, Ordering::SeqCst) == 0 {
            Response::from_string("busy").with_status_code(503)
        } else {
            Response::from_data(b"ok-after-retry".to_vec())
        }
    });
    let dir = tempfile::tempdir().unwrap();
    let dest = dir.path().join("m.zip");
    Client::new(&url)
        .fetch(&format!("{url}/f"), &dest, |_, _| {})
        .unwrap();
    assert_eq!(std::fs::read(&dest).unwrap(), b"ok-after-retry");
    assert_eq!(hits.load(Ordering::SeqCst), 2);
}

#[test]
fn fetch_does_not_retry_404() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    let hits = Arc::new(AtomicUsize::new(0));
    let hits_srv = hits.clone();
    let url = stub(2, move |_| {
        hits_srv.fetch_add(1, Ordering::SeqCst);
        Response::from_string("missing").with_status_code(404)
    });
    let dir = tempfile::tempdir().unwrap();
    let dest = dir.path().join("m.zip");
    let err = Client::new(&url)
        .fetch(&format!("{url}/f"), &dest, |_, _| {})
        .unwrap_err();
    assert!(matches!(err, ApiError::Http { status: 404, .. }), "{err:?}");
    assert_eq!(hits.load(Ordering::SeqCst), 1);
}

#[test]
fn fetch_falls_back_to_full_body_when_server_ignores_range() {
    use std::io::Write;
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let full = b"0123456789abcdefghij".to_vec();
    let full_srv = full.clone();

    thread::spawn(move || {
        if let Ok((mut sock, _)) = listener.accept() {
            let mut req_buf = [0u8; 4096];
            let _ = sock.read(&mut req_buf);
            let hdr = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                full_srv.len()
            );
            let _ = sock.write_all(hdr.as_bytes());
            let _ = sock.write_all(&full_srv[..5]);
        }
        if let Ok((mut sock, _)) = listener.accept() {
            let mut req_buf = [0u8; 4096];
            let _ = sock.read(&mut req_buf);
            let hdr = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                full_srv.len()
            );
            let _ = sock.write_all(hdr.as_bytes());
            let _ = sock.write_all(&full_srv);
        }
    });

    let dir = tempfile::tempdir().unwrap();
    let dest = dir.path().join("m.zip");
    Client::new("http://unused")
        .fetch(&format!("http://{addr}/f"), &dest, |_, _| {})
        .unwrap();
    assert_eq!(std::fs::read(&dest).unwrap(), full);
}

#[test]
fn list_mods_conditional_handles_304_and_etag() {
    let url = stub(2, |req| {
        assert_eq!(req.url(), "/v2/mods");
        let inm = req
            .headers()
            .iter()
            .find(|h| h.field.equiv("If-None-Match"))
            .map(|h| h.value.to_string());
        if inm.as_deref() == Some("\"cat-v1\"") {
            Response::from_string("").with_status_code(304)
        } else {
            json(r#"[{"id":"a","remoteId":"1","name":"A"}]"#)
                .with_header(Header::from_bytes("ETag", "\"cat-v1\"").unwrap())
        }
    });
    let client = Client::new(&url);
    let resp = client.list_mods_conditional(None).unwrap().unwrap();
    assert_eq!(resp.etag.as_deref(), Some("\"cat-v1\""));
    assert_eq!(resp.mods.len(), 1);
    assert!(
        client
            .list_mods_conditional(Some("\"cat-v1\""))
            .unwrap()
            .is_none()
    );
}

#[test]
fn fetch_rejects_mismatched_content_range() {
    use std::io::Write;
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();

    thread::spawn(move || {
        if let Ok((mut sock, _)) = listener.accept() {
            let mut req_buf = [0u8; 4096];
            let _ = sock.read(&mut req_buf);
            let _ = sock.write_all(
                b"HTTP/1.1 200 OK\r\nContent-Length: 20\r\nConnection: close\r\n\r\n0123456789",
            );
        }
        if let Ok((mut sock, _)) = listener.accept() {
            let mut req_buf = [0u8; 4096];
            let _ = sock.read(&mut req_buf);
            let _ = sock.write_all(
                b"HTTP/1.1 206 Partial Content\r\nContent-Range: bytes 0-19/20\r\nContent-Length: 20\r\nConnection: close\r\n\r\n01234567890123456789",
            );
        }
    });

    let dir = tempfile::tempdir().unwrap();
    let dest = dir.path().join("m.zip");
    let err = Client::new("http://unused")
        .fetch(&format!("http://{addr}/f"), &dest, |_, _| {})
        .unwrap_err();
    assert!(matches!(err, ApiError::Parse(_)), "{err:?}");
    assert!(!dest.exists());
    assert!(!dir.path().join("m.zip.part").exists());
    assert!(!dir.path().join("m.zip.part.meta").exists());
}

#[test]
fn fetch_rejects_unexpected_206_without_range_and_changed_etag_or_total() {
    use std::io::Write;

    let url = stub(1, |_| {
        Response::from_data(b"partial".to_vec()).with_status_code(206)
    });
    let dir = tempfile::tempdir().unwrap();
    let err = Client::new(&url)
        .fetch(&format!("{url}/f"), &dir.path().join("a.zip"), |_, _| {})
        .unwrap_err();
    assert!(matches!(err, ApiError::Parse(_)), "{err:?}");

    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    thread::spawn(move || {
        if let Ok((mut sock, _)) = listener.accept() {
            let mut req_buf = [0u8; 4096];
            let _ = sock.read(&mut req_buf);
            let _ = sock.write_all(
                b"HTTP/1.1 200 OK\r\nETag: \"v1\"\r\nContent-Length: 20\r\nConnection: close\r\n\r\n0123456789",
            );
        }
        if let Ok((mut sock, _)) = listener.accept() {
            let mut req_buf = [0u8; 4096];
            let _ = sock.read(&mut req_buf);
            let _ = sock.write_all(
                b"HTTP/1.1 206 Partial Content\r\nETag: \"v2\"\r\nContent-Range: bytes 10-19/20\r\nContent-Length: 10\r\nConnection: close\r\n\r\n0123456789",
            );
        }
    });
    let err2 = Client::new("http://unused")
        .fetch(
            &format!("http://{addr}/g"),
            &dir.path().join("b.zip"),
            |_, _| {},
        )
        .unwrap_err();
    assert!(matches!(err2, ApiError::Parse(_)), "{err2:?}");

    let listener2 = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr2 = listener2.local_addr().unwrap();
    thread::spawn(move || {
        if let Ok((mut sock, _)) = listener2.accept() {
            let mut req_buf = [0u8; 4096];
            let _ = sock.read(&mut req_buf);
            let _ = sock.write_all(
                b"HTTP/1.1 200 OK\r\nETag: W/\"weak\"\r\nContent-Length: 20\r\nConnection: close\r\n\r\n0123456789",
            );
        }
        if let Ok((mut sock, _)) = listener2.accept() {
            let mut req_buf = [0u8; 4096];
            let n = sock.read(&mut req_buf).unwrap_or(0);
            let req_str = String::from_utf8_lossy(&req_buf[..n]).to_ascii_lowercase();
            assert!(!req_str.contains("if-range: w/"));
            assert!(!req_str.contains("range: bytes=10-"));
            let _ = sock.write_all(
                b"HTTP/1.1 200 OK\r\nContent-Length: 20\r\nConnection: close\r\n\r\n01234567890123456789",
            );
        }
    });
    let out = dir.path().join("c.zip");
    Client::new("http://unused")
        .fetch(&format!("http://{addr2}/h"), &out, |_, _| {})
        .unwrap();
    assert_eq!(std::fs::read(&out).unwrap(), b"01234567890123456789");
}

#[test]
fn gamebanana_collection_parses_profile_page_items() {
    use shiv_api::GameBananaClient;

    let body = r#"{
        "_sName": "Comp HUDs",
        "_aCollectionItems": [
            {
                "_aItem": {
                    "_idRow": 55110,
                    "_sModelName": "Mod",
                    "_sName": "Minimal HUD",
                    "_sProfileUrl": "https://gamebanana.com/mods/55110"
                }
            },
            {
                "_idRow": 77220,
                "_sModelName": "Sound",
                "_sName": "Crisp Hit",
                "_sProfileUrl": "https://gamebanana.com/sounds/77220"
            }
        ]
    }"#;
    let url = stub(1, move |req| {
        assert_eq!(req.url(), "/Collection/4242/ProfilePage");
        json(body)
    });
    let gb = GameBananaClient::new(&url);
    let col = gb.collection("4242").unwrap();
    assert_eq!(col.id, "4242");
    assert_eq!(col.name, "Comp HUDs");
    assert_eq!(col.items.len(), 2);
    assert_eq!(col.items[0].id, "55110");
    assert_eq!(col.items[0].model_name, "Mod");
    assert_eq!(col.items[1].id, "77220");
    assert_eq!(col.items[1].model_name, "Sound");
}

#[test]
fn gamebanana_mod_summary_parses_profile_and_rejects_bad_ids() {
    use shiv_api::GameBananaClient;

    let body = r#"{
        "_sName": "Crimson Haze",
        "_sProfileUrl": "https://gamebanana.com/mods/723598",
        "_aCategory": { "_sName": "Skins" },
        "_aSubmitter": { "_sName": "Artist" },
        "_nLikeCount": 42,
        "_nDownloadCount": 1337,
        "_bIsNsfw": true,
        "_aPreviewMedia": {
            "_aImages": [
                { "_sBaseUrl": "https://images.gamebanana.com/img/ss/mods", "_sFile": "hero.jpg" }
            ]
        },
        "_tsDateModified": 1735689600,
        "_aFiles": [
            { "_sFile": "haze.zip", "_sDownloadUrl": "https://gamebanana.com/dl/1", "_bIsArchived": false }
        ]
    }"#;
    let url = stub(1, move |req| {
        assert_eq!(req.url(), "/Mod/723598/ProfilePage");
        json(body)
    });
    let gb = GameBananaClient::new(&url);
    let dto = gb.mod_summary("723598", false).unwrap();
    assert_eq!(dto.id, "gb-723598");
    assert_eq!(dto.remote_id, "723598");
    assert_eq!(dto.name, "Crimson Haze");
    assert_eq!(dto.author.as_deref(), Some("Artist"));
    assert_eq!(dto.category.as_deref(), Some("Skins"));
    assert_eq!(
        dto.thumbnail_url.as_deref(),
        Some("https://images.gamebanana.com/img/ss/mods/hero.jpg")
    );
    assert!(dto.is_nsfw);
    assert!(dto.downloadable);
    assert!(!dto.is_audio);

    assert!(matches!(
        gb.mod_summary("not-a-number", false),
        Err(ApiError::Parse(_))
    ));
}
