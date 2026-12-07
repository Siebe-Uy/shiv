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
