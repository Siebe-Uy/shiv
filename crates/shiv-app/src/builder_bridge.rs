//! On-demand, token-authenticated loopback HTTP bridge allowing CompLock web
//! builders to send compiled `.vpk` packages directly into Shiv.

use std::collections::BTreeMap;
use std::collections::hash_map::RandomState;
use std::fs;
use std::hash::{BuildHasher, Hasher};
use std::io::{self, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use shiv_core::complock::{
    BuilderPak, MIRROR_HITSOUND_BUILDER_URL, MIRROR_HPBAR_BUILDER_URL, MIRROR_ORIGIN,
};
use shiv_core::game::{self, GamePaths};
use shiv_core::install::{self, InstallGuard};
use shiv_core::sidecar;

use crate::game_locator::locate_game;

const MAX_HEADER_BYTES: usize = 16 * 1024;
const MAX_BUILDER_PAK_BYTES: usize = 16 * 1024 * 1024;
const HEADER_IO_TIMEOUT: Duration = Duration::from_secs(5);
const BODY_IO_TIMEOUT: Duration = Duration::from_secs(10);
const MAX_CONCURRENT_CONNS: usize = 8;

/// Web builder flavor supported by [`BuilderBridge`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BuilderKind {
    HpBars,
    Hitsound,
}

impl BuilderKind {
    /// Wire identifier expected in the `X-Shiv-Kind` header.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::HpBars => "hpbars",
            Self::Hitsound => "hitsound",
        }
    }

    /// Parse the `X-Shiv-Kind` header value.
    #[must_use]
    pub fn from_header(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "hpbars" => Some(Self::HpBars),
            "hitsound" => Some(Self::Hitsound),
            _ => None,
        }
    }

    /// Base HTTPS URL for opening this builder on the CompLock mirror.
    #[must_use]
    pub const fn base_url(self) -> &'static str {
        match self {
            Self::HpBars => MIRROR_HPBAR_BUILDER_URL,
            Self::Hitsound => MIRROR_HITSOUND_BUILDER_URL,
        }
    }

    const fn matches_inspected(self, detected: BuilderPak) -> bool {
        matches!(
            (self, detected),
            (Self::HpBars, BuilderPak::HpBars { .. }) | (Self::Hitsound, BuilderPak::Hitsound)
        )
    }
}

/// Whether the bridge freshly installed a builder pak or replaced an existing one in place.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BuilderInstallAction {
    Installed,
    Updated,
}

/// Staged builder `.vpk` received by [`BuilderBridge`] awaiting explicit user confirmation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingBuilderUpload {
    pub kind: BuilderKind,
    pub detected: BuilderPak,
    pub staged_path: PathBuf,
    pub byte_len: usize,
    pub existing_mod_id: Option<String>,
    pub existing_name: Option<String>,
    pub existing_pak: Option<String>,
}

/// Summary emitted after a builder `.vpk` is installed or updated cleanly on disk.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BuilderInstallEvent {
    pub kind: BuilderKind,
    pub action: BuilderInstallAction,
    pub mod_id: String,
    pub name: String,
    pub pak: Option<String>,
}

type PathLocator = Arc<dyn Fn() -> Result<GamePaths, String> + Send + Sync>;
type RunningCheck = Arc<dyn Fn(&GamePaths) -> bool + Send + Sync>;
type PendingCallback = Arc<dyn Fn(PendingBuilderUpload) + Send + Sync>;

struct BridgeHooks {
    allowed_origin: String,
    token: String,
    locate_paths: PathLocator,
    is_game_running: RunningCheck,
    on_pending: PendingCallback,
}

/// Bound `127.0.0.1` HTTP bridge accepting authenticated builder `.vpk` uploads.
pub struct BuilderBridge {
    port: u16,
    token: String,
    shutdown: Arc<AtomicBool>,
}

impl BuilderBridge {
    /// Worker body: bind the loopback HTTP bridge and spawn its background accept thread.
    ///
    /// # Errors
    ///
    /// Returns [`io::Error`] if binding `127.0.0.1:0` or spawning the listener thread fails.
    pub fn start(on_pending: PendingCallback) -> io::Result<Arc<Self>> {
        Self::start_with(
            MIRROR_ORIGIN.to_owned(),
            Arc::new(|| locate_game().map_err(|e| e.to_string())),
            Arc::new(|paths| game::running_at(&paths.root)),
            on_pending,
        )
    }

    /// Worker body: start a bridge with injectable paths and running checks for tests.
    ///
    /// # Errors
    ///
    /// Returns [`io::Error`] if binding `127.0.0.1:0` or spawning the listener thread fails.
    pub fn start_with(
        allowed_origin: String,
        locate_paths: PathLocator,
        is_game_running: RunningCheck,
        on_pending: PendingCallback,
    ) -> io::Result<Arc<Self>> {
        let listener = TcpListener::bind(SocketAddr::from(([127, 0, 0, 1], 0)))?;
        let port = listener.local_addr()?.port();
        let token = generate_token();
        let shutdown = Arc::new(AtomicBool::new(false));
        let hooks = Arc::new(BridgeHooks {
            allowed_origin,
            token: token.clone(),
            locate_paths,
            is_game_running,
            on_pending,
        });
        let thread_shutdown = Arc::clone(&shutdown);
        std::thread::Builder::new()
            .name("shiv-builder-bridge".into())
            .spawn(move || accept_loop(&listener, &thread_shutdown, &hooks))?;

        Ok(Arc::new(Self {
            port,
            token,
            shutdown,
        }))
    }

    /// Worker body: install or replace a confirmed [`PendingBuilderUpload`] using the
    /// default game locator and running-process check.
    ///
    /// # Errors
    ///
    /// Returns an error description if Deadlock cannot be located, is running, or
    /// installing/replacing the `.vpk` fails.
    pub fn apply_pending(upload: &PendingBuilderUpload) -> Result<BuilderInstallEvent, String> {
        Self::apply_pending_with(
            upload,
            &|| locate_game().map_err(|e| e.to_string()),
            &|paths| game::running_at(&paths.root),
        )
    }

    /// Worker body: install or replace a confirmed [`PendingBuilderUpload`] with injectable
    /// path lookup and game-running check.
    ///
    /// # Errors
    ///
    /// Returns an error description if validation, locking, or file installation fails.
    pub fn apply_pending_with(
        upload: &PendingBuilderUpload,
        locate_paths: &dyn Fn() -> Result<GamePaths, String>,
        is_game_running: &dyn Fn(&GamePaths) -> bool,
    ) -> Result<BuilderInstallEvent, String> {
        let event = install_staged_vpk(upload, locate_paths, is_game_running)?;
        let _ = fs::remove_file(&upload.staged_path);
        Ok(event)
    }

    /// Worker body: remove the temporary staged file for a cancelled builder upload.
    pub fn discard_pending(upload: &PendingBuilderUpload) {
        let _ = fs::remove_file(&upload.staged_path);
    }

    /// Ephemeral loopback TCP port the bridge is listening on.
    #[must_use]
    pub const fn port(&self) -> u16 {
        self.port
    }

    /// Per-session bearer token paired with `shiv_port` when opening the web builder.
    #[must_use]
    pub fn token(&self) -> &str {
        &self.token
    }

    /// Full mirror URL carrying `?shiv_port=...&shiv_token=...` for one-click `Send to Shiv`.
    #[must_use]
    pub fn builder_url(&self, kind: BuilderKind) -> String {
        format!(
            "{}?shiv_port={}&shiv_token={}",
            kind.base_url(),
            self.port,
            self.token
        )
    }

    /// Worker body: signal the bridge accept thread to exit and wake `accept()`.
    pub fn shutdown(&self) {
        self.shutdown.store(true, Ordering::Release);
        let addr = SocketAddr::from(([127, 0, 0, 1], self.port));
        let _ = TcpStream::connect_timeout(&addr, Duration::from_millis(250));
    }
}

struct ConnSlotGuard(Arc<AtomicUsize>);

impl Drop for ConnSlotGuard {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

fn try_acquire_conn_slot(active: &AtomicUsize) -> bool {
    active
        .try_update(Ordering::AcqRel, Ordering::Acquire, |cur| {
            (cur < MAX_CONCURRENT_CONNS).then_some(cur + 1)
        })
        .is_ok()
}

/// Worker body: accept incoming loopback connections until `shutdown` is set.
fn accept_loop(listener: &TcpListener, shutdown: &AtomicBool, hooks: &Arc<BridgeHooks>) {
    let active = Arc::new(AtomicUsize::new(0));
    for stream in listener.incoming() {
        if shutdown.load(Ordering::Acquire) {
            break;
        }
        let Ok(mut sock) = stream else {
            continue;
        };
        if shutdown.load(Ordering::Acquire) {
            break;
        }
        if try_acquire_conn_slot(&active) {
            let conn_hooks = Arc::clone(hooks);
            let conn_active = Arc::clone(&active);
            let spawn_res = std::thread::Builder::new()
                .name("shiv-builder-conn".into())
                .spawn(move || {
                    let _guard = ConnSlotGuard(conn_active);
                    let _ = sock.set_read_timeout(Some(HEADER_IO_TIMEOUT));
                    let _ = sock.set_write_timeout(Some(HEADER_IO_TIMEOUT));
                    handle_connection(&mut sock, &conn_hooks);
                });
            if spawn_res.is_err() {
                active.fetch_sub(1, Ordering::AcqRel);
            }
        } else {
            let _ = sock.set_write_timeout(Some(Duration::from_millis(500)));
            send_json(
                &mut sock,
                503,
                "Service Unavailable",
                None,
                &error_json("Bridge busy; try again."),
            );
        }
    }
}

/// Worker body: generate a 64-hex-char per-session bearer token.
fn generate_token() -> String {
    let mut bytes = [0_u8; 32];
    #[cfg(unix)]
    let filled = fs::File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut bytes))
        .is_ok();
    #[cfg(not(unix))]
    let filled = false;

    if !filled {
        for chunk in bytes.as_chunks_mut::<8>().0 {
            let mut h = RandomState::new().build_hasher();
            h.write_u64(0x9e37_79b9_7f4a_7c15);
            chunk.copy_from_slice(&h.finish().to_le_bytes());
        }
    }

    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        use std::fmt::Write as _;
        let _ = write!(out, "{b:02x}");
    }
    out
}

fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0_u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

struct ParsedHeader {
    method: String,
    path: String,
    headers: BTreeMap<String, String>,
    body_prefix: Vec<u8>,
}

enum HeaderError {
    BadRequest(&'static str),
    TooLarge,
}

/// Worker body: read HTTP request line and headers up to `MAX_HEADER_BYTES`.
fn read_header(stream: &mut TcpStream) -> Result<ParsedHeader, HeaderError> {
    let mut buf = Vec::with_capacity(2048);
    let mut chunk = [0_u8; 2048];
    let header_end = loop {
        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break pos;
        }
        if buf.len() >= MAX_HEADER_BYTES {
            return Err(HeaderError::TooLarge);
        }
        let n = stream
            .read(&mut chunk)
            .map_err(|_| HeaderError::BadRequest("Failed reading request."))?;
        if n == 0 {
            return Err(HeaderError::BadRequest("Unexpected end of request."));
        }
        let remaining = MAX_HEADER_BYTES.saturating_sub(buf.len());
        let take = n.min(remaining);
        buf.extend_from_slice(&chunk[..take]);
        if n > remaining && buf.windows(4).position(|w| w == b"\r\n\r\n").is_none() {
            return Err(HeaderError::TooLarge);
        }
    };

    let head_bytes = &buf[..header_end];
    let body_prefix = buf[header_end + 4..].to_vec();
    let head_str = std::str::from_utf8(head_bytes)
        .map_err(|_| HeaderError::BadRequest("Invalid UTF-8 headers."))?;
    let mut lines = head_str.split("\r\n");
    let req_line = lines
        .next()
        .ok_or(HeaderError::BadRequest("Missing request line."))?;
    let mut parts = req_line.split_whitespace();
    let method = parts
        .next()
        .ok_or(HeaderError::BadRequest("Missing HTTP method."))?
        .to_ascii_uppercase();
    let target = parts
        .next()
        .ok_or(HeaderError::BadRequest("Missing request path."))?;
    let path = target.split('?').next().unwrap_or(target).to_owned();

    let mut headers = BTreeMap::new();
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_owned());
        }
    }

    Ok(ParsedHeader {
        method,
        path,
        headers,
        body_prefix,
    })
}

/// Worker body: route and respond to a single HTTP/1.1 connection.
fn handle_connection(stream: &mut TcpStream, hooks: &BridgeHooks) {
    let req = match read_header(stream) {
        Ok(r) => r,
        Err(HeaderError::TooLarge) => {
            send_json(
                stream,
                431,
                "Request Header Fields Too Large",
                None,
                &error_json("Headers too large."),
            );
            return;
        }
        Err(HeaderError::BadRequest(msg)) => {
            send_json(stream, 400, "Bad Request", None, &error_json(msg));
            return;
        }
    };

    let origin_ok = req
        .headers
        .get("origin")
        .is_some_and(|orig| orig == &hooks.allowed_origin);
    let cors_origin = origin_ok.then_some(hooks.allowed_origin.as_str());

    if !origin_ok {
        send_json(
            stream,
            403,
            "Forbidden",
            None,
            &error_json("Origin not allowed."),
        );
        return;
    }

    match (req.method.as_str(), req.path.as_str()) {
        ("OPTIONS", "/v1/health" | "/v1/builder-pak") => {
            send_empty(stream, 204, "No Content", cors_origin);
        }
        ("GET", "/v1/health") => {
            if !auth_ok(&req.headers, &hooks.token) {
                send_json(
                    stream,
                    401,
                    "Unauthorized",
                    cors_origin,
                    &error_json("Unauthorized."),
                );
                return;
            }
            send_json(
                stream,
                200,
                "OK",
                cors_origin,
                r#"{"ok":true,"service":"shiv"}"#,
            );
        }
        ("POST", "/v1/builder-pak") => {
            handle_builder_post(stream, &req, cors_origin, hooks);
        }
        (_, "/v1/health" | "/v1/builder-pak") => {
            send_json(
                stream,
                405,
                "Method Not Allowed",
                cors_origin,
                &error_json("Method not allowed."),
            );
        }
        _ => {
            send_json(
                stream,
                404,
                "Not Found",
                cors_origin,
                &error_json("Not found."),
            );
        }
    }
}

fn auth_ok(headers: &BTreeMap<String, String>, expected: &str) -> bool {
    let Some(val) = headers.get("authorization") else {
        return false;
    };
    let Some(token) = val
        .strip_prefix("Bearer ")
        .or_else(|| val.strip_prefix("bearer "))
    else {
        return false;
    };
    ct_eq(token.trim().as_bytes(), expected.as_bytes())
}

struct HttpErr {
    status: u16,
    reason: &'static str,
    message: String,
}

impl HttpErr {
    fn new(status: u16, reason: &'static str, message: impl Into<String>) -> Self {
        Self {
            status,
            reason,
            message: message.into(),
        }
    }
}

/// Worker body: validate upload request headers and read exact bounded VPK body.
fn read_post_upload(
    stream: &mut TcpStream,
    req: &ParsedHeader,
    hooks: &BridgeHooks,
) -> Result<(BuilderKind, Vec<u8>), HttpErr> {
    if !auth_ok(&req.headers, &hooks.token) {
        return Err(HttpErr::new(401, "Unauthorized", "Unauthorized."));
    }
    let kind = req
        .headers
        .get("x-shiv-kind")
        .and_then(|v| BuilderKind::from_header(v))
        .ok_or_else(|| HttpErr::new(400, "Bad Request", "Missing or invalid X-Shiv-Kind."))?;
    if req.headers.contains_key("transfer-encoding") {
        return Err(HttpErr::new(
            400,
            "Bad Request",
            "Chunked encoding not supported.",
        ));
    }
    let content_length = req
        .headers
        .get("content-length")
        .and_then(|v| v.parse::<usize>().ok())
        .ok_or_else(|| HttpErr::new(400, "Bad Request", "Missing Content-Length."))?;
    if content_length == 0 {
        return Err(HttpErr::new(400, "Bad Request", "Empty VPK body."));
    }
    if content_length > MAX_BUILDER_PAK_BYTES {
        return Err(HttpErr::new(
            413,
            "Payload Too Large",
            "Uploaded VPK exceeds 16 MiB limit.",
        ));
    }

    let _ = stream.set_read_timeout(Some(BODY_IO_TIMEOUT));
    let mut body = vec![0_u8; content_length];
    let pre = req.body_prefix.len().min(content_length);
    body[..pre].copy_from_slice(&req.body_prefix[..pre]);
    if pre < content_length && stream.read_exact(&mut body[pre..]).is_err() {
        return Err(HttpErr::new(400, "Bad Request", "Incomplete upload body."));
    }
    Ok((kind, body))
}

/// Worker body: verify uploaded VPK bytes, resolve any existing target, and hand off staged path.
fn stage_builder_vpk(
    kind: BuilderKind,
    body: &[u8],
    hooks: &BridgeHooks,
) -> Result<PendingBuilderUpload, HttpErr> {
    let tmp_guard = write_temp_vpk(body)
        .map_err(|err| HttpErr::new(500, "Internal Server Error", err.to_string()))?;
    let paths = (hooks.locate_paths)().map_err(|_| {
        HttpErr::new(
            503,
            "Service Unavailable",
            "Deadlock installation not found. Open Shiv Settings to set the game path.",
        )
    })?;
    let insp = install::inspect(tmp_guard.path(), &paths)
        .map_err(|_| HttpErr::new(400, "Bad Request", "Uploaded file is not a valid VPK."))?;
    let detected = insp.builder_pak.ok_or_else(|| {
        HttpErr::new(
            400,
            "Bad Request",
            "Uploaded VPK is not a recognized HP Bar or Hitsound builder pak.",
        )
    })?;
    if !kind.matches_inspected(detected) {
        return Err(HttpErr::new(
            400,
            "Bad Request",
            "Uploaded VPK does not match declared X-Shiv-Kind.",
        ));
    }
    if (hooks.is_game_running)(&paths) {
        return Err(HttpErr::new(
            409,
            "Conflict",
            "Close Deadlock before updating paks.",
        ));
    }

    let mods = sidecar::group(&paths.addons);
    let (existing_mod_id, existing_name, existing_pak) = if let Some(um) =
        install::find_update_target(&mods, &insp)
        && let Some(target) = mods.get(um.index)
    {
        let mod_id = target.sidecar.as_ref().map(|sc| sc.mod_id.clone());
        let name = target
            .sidecar
            .as_ref()
            .map_or_else(|| detected.display_name().to_owned(), |sc| sc.name.clone());
        let pak = target.vpks.first().and_then(|v| {
            v.file
                .file_name()
                .and_then(|n| n.to_str())
                .map(str::to_owned)
        });
        (mod_id, Some(name), pak)
    } else {
        (None, None, None)
    };

    Ok(PendingBuilderUpload {
        kind,
        detected,
        staged_path: tmp_guard.keep(),
        byte_len: body.len(),
        existing_mod_id,
        existing_name,
        existing_pak,
    })
}

/// Worker body: install or replace an already staged and confirmed builder VPK.
fn install_staged_vpk(
    upload: &PendingBuilderUpload,
    locate_paths: &dyn Fn() -> Result<GamePaths, String>,
    is_game_running: &dyn Fn(&GamePaths) -> bool,
) -> Result<BuilderInstallEvent, String> {
    let paths = locate_paths().map_err(|_| {
        "Deadlock installation not found. Open Shiv Settings to set the game path.".to_owned()
    })?;
    let insp = install::inspect(&upload.staged_path, &paths)
        .map_err(|err| format!("Staged builder package is invalid: {err}"))?;
    let detected = insp.builder_pak.ok_or_else(|| {
        "Staged VPK is not a recognized HP Bar or Hitsound builder pak.".to_owned()
    })?;
    if !upload.kind.matches_inspected(detected) {
        return Err("Staged VPK does not match builder kind.".to_owned());
    }
    if is_game_running(&paths) {
        return Err("Close Deadlock before updating paks.".to_owned());
    }

    let guard = InstallGuard::acquire(&paths.addons)
        .map_err(|_| "Could not acquire addons install lock.".to_owned())?;

    let mods = sidecar::group(&paths.addons);
    let (action, mod_id, name, pak) = if let Some(um) = install::find_update_target(&mods, &insp)
        && let Some(target) = mods.get(um.index)
    {
        install::replace_local_with(
            &upload.staged_path,
            target,
            &paths,
            || is_game_running(&paths),
            guard.permit(),
        )
        .map(|replaced| {
            (
                BuilderInstallAction::Updated,
                replaced.sidecar.mod_id,
                replaced.sidecar.name,
                replaced.sidecar.vpks.into_iter().next(),
            )
        })
    } else {
        let cancel = AtomicBool::new(false);
        install::install_local_with_cancel(
            &upload.staged_path,
            detected.display_name(),
            &paths,
            || is_game_running(&paths),
            &cancel,
            guard.permit(),
        )
        .map(|sc| {
            (
                BuilderInstallAction::Installed,
                sc.mod_id,
                sc.name,
                sc.vpks.into_iter().next(),
            )
        })
    }
    .map_err(|err| err.to_string())?;

    Ok(BuilderInstallEvent {
        kind: upload.kind,
        action,
        mod_id,
        name,
        pak,
    })
}

/// Worker body: read, inspect, and stage an uploaded builder VPK for in-app confirmation.
fn handle_builder_post(
    stream: &mut TcpStream,
    req: &ParsedHeader,
    cors_origin: Option<&str>,
    hooks: &BridgeHooks,
) {
    let outcome = read_post_upload(stream, req, hooks)
        .and_then(|(kind, body)| stage_builder_vpk(kind, &body, hooks));
    match outcome {
        Ok(upload) => {
            let name = upload
                .existing_name
                .as_deref()
                .unwrap_or_else(|| upload.detected.display_name())
                .to_owned();
            let pak = upload.existing_pak.clone();
            (hooks.on_pending)(upload);
            let payload = pending_json(&name, pak.as_deref());
            send_json(stream, 202, "Accepted", cors_origin, &payload);
        }
        Err(err) => {
            send_json(
                stream,
                err.status,
                err.reason,
                cors_origin,
                &error_json(&err.message),
            );
        }
    }
}

struct TempFileGuard {
    path: Option<PathBuf>,
}

impl TempFileGuard {
    fn path(&self) -> &Path {
        self.path.as_deref().unwrap_or_else(|| Path::new(""))
    }

    fn keep(mut self) -> PathBuf {
        self.path.take().unwrap_or_default()
    }
}

impl Drop for TempFileGuard {
    /// Worker body: delete temporary uploaded `.vpk` file when handle drops.
    fn drop(&mut self) {
        if let Some(p) = self.path.take() {
            let _ = fs::remove_file(p);
        }
    }
}

/// Worker body: write uploaded VPK bytes to a unique temporary file.
fn write_temp_vpk(bytes: &[u8]) -> io::Result<TempFileGuard> {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let mut h = RandomState::new().build_hasher();
    h.write_u128(stamp);
    let path = std::env::temp_dir().join(format!("shiv-builder-{stamp}-{:x}.vpk", h.finish()));
    fs::write(&path, bytes)?;
    Ok(TempFileGuard { path: Some(path) })
}

fn cors_headers(origin: Option<&str>) -> String {
    let Some(orig) = origin else {
        return "Vary: Origin\r\n".to_owned();
    };
    format!(
        "Access-Control-Allow-Origin: {orig}\r\n\
         Access-Control-Allow-Methods: GET, POST, OPTIONS\r\n\
         Access-Control-Allow-Headers: Authorization, Content-Type, X-Shiv-Kind\r\n\
         Access-Control-Allow-Private-Network: true\r\n\
         Access-Control-Max-Age: 600\r\n\
         Vary: Origin\r\n"
    )
}

/// Worker body: write a `204 No Content` HTTP response.
fn send_empty(stream: &mut TcpStream, status: u16, reason: &str, origin: Option<&str>) {
    let head = format!(
        "HTTP/1.1 {status} {reason}\r\n\
         Content-Length: 0\r\n\
         Connection: close\r\n\
         {}\r\n",
        cors_headers(origin)
    );
    let _ = stream.write_all(head.as_bytes());
    let _ = stream.flush();
}

/// Worker body: write a JSON HTTP response.
fn send_json(stream: &mut TcpStream, status: u16, reason: &str, origin: Option<&str>, body: &str) {
    let len = body.len();
    let head = format!(
        "HTTP/1.1 {status} {reason}\r\n\
         Content-Type: application/json; charset=utf-8\r\n\
         Content-Length: {len}\r\n\
         Connection: close\r\n\
         {}\r\n\
         {body}",
        cors_headers(origin)
    );
    let _ = stream.write_all(head.as_bytes());
    let _ = stream.flush();
}

fn json_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 4);
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() => {
                use std::fmt::Write as _;
                let _ = write!(out, "\\u{:04x}", u32::from(c));
            }
            c => out.push(c),
        }
    }
    out
}

fn error_json(message: &str) -> String {
    format!(r#"{{"ok":false,"error":"{}"}}"#, json_escape(message))
}

fn pending_json(name: &str, pak: Option<&str>) -> String {
    let pak_field = pak.map_or_else(|| "null".to_owned(), |p| format!("\"{}\"", json_escape(p)));
    format!(
        r#"{{"ok":true,"action":"pending","name":"{}","pak":{}}}"#,
        json_escape(name),
        pak_field
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;
    use std::sync::Mutex;
    use tempfile::tempdir;

    type VpkGroups<'a> = BTreeMap<String, BTreeMap<String, Vec<(String, &'a [u8])>>>;

    fn pack_entries(out: &Path, entries: &[(&str, &[u8])]) {
        let mut groups: VpkGroups<'_> = BTreeMap::new();
        for &(full_path, body) in entries {
            let (dir, filename) = full_path.rsplit_once('/').unwrap_or((" ", full_path));
            let (name, ext) = filename.rsplit_once('.').unwrap_or((filename, ""));
            groups
                .entry(ext.to_owned())
                .or_default()
                .entry(dir.to_owned())
                .or_default()
                .push((name.to_owned(), body));
        }

        let mut tree = Vec::new();
        let mut blobs = Vec::new();
        let mut offset = 0_u32;
        for (ext, dirs) in groups {
            tree.extend_from_slice(ext.as_bytes());
            tree.push(0);
            for (dir, mut files) in dirs {
                tree.extend_from_slice(dir.as_bytes());
                tree.push(0);
                files.sort_by(|a, b| a.0.cmp(&b.0));
                for (name, data) in files {
                    tree.extend_from_slice(name.as_bytes());
                    tree.push(0);
                    let crc = shiv_core::complock::crc32(data);
                    let len = u32::try_from(data.len()).unwrap();
                    tree.extend_from_slice(&crc.to_le_bytes());
                    tree.extend_from_slice(&0_u16.to_le_bytes());
                    tree.extend_from_slice(&0x7fff_u16.to_le_bytes());
                    tree.extend_from_slice(&offset.to_le_bytes());
                    tree.extend_from_slice(&len.to_le_bytes());
                    tree.extend_from_slice(&0xffff_u16.to_le_bytes());
                    blobs.extend_from_slice(data);
                    offset += len;
                }
                tree.push(0);
            }
            tree.push(0);
        }
        tree.push(0);

        let mut vpk = Vec::with_capacity(12 + tree.len() + blobs.len());
        vpk.extend_from_slice(&0x55aa_1234_u32.to_le_bytes());
        vpk.extend_from_slice(&1_u32.to_le_bytes());
        vpk.extend_from_slice(&u32::try_from(tree.len()).unwrap().to_le_bytes());
        vpk.extend_from_slice(&tree);
        vpk.extend_from_slice(&blobs);
        fs::write(out, vpk).unwrap();
    }

    fn make_hpbars_vpk(path: &Path, marker: &str) {
        pack_entries(
            path,
            &[("panorama/styles/unit_status_v2.vcss_c", marker.as_bytes())],
        );
    }

    fn make_hitsound_vpk(path: &Path) {
        pack_entries(
            path,
            &[
                ("soundevents/damage.vsndevts_c", b"events"),
                (
                    "sounds/hit_indicators/damage_send_default_01.vsnd_c",
                    b"vsnd",
                ),
            ],
        );
    }

    fn raw_http(port: u16, req: &[u8]) -> String {
        let mut sock = TcpStream::connect(("127.0.0.1", port)).unwrap();
        sock.write_all(req).unwrap();
        sock.flush().unwrap();
        let mut resp = Vec::new();
        sock.read_to_end(&mut resp).unwrap();
        String::from_utf8_lossy(&resp).into_owned()
    }

    fn test_paths(root: &Path) -> GamePaths {
        let addons = root.join("game/citadel/addons");
        fs::create_dir_all(&addons).unwrap();
        GamePaths::from_root(root.to_path_buf())
    }

    #[test]
    fn cors_and_health_enforce_origin_and_token() {
        let dir = tempdir().unwrap();
        let paths = test_paths(dir.path());
        let bridge = BuilderBridge::start_with(
            MIRROR_ORIGIN.to_owned(),
            Arc::new(move || Ok(paths.clone())),
            Arc::new(|_| false),
            Arc::new(|_| {}),
        )
        .unwrap();

        let bad_opt = raw_http(
            bridge.port(),
            b"OPTIONS /v1/builder-pak HTTP/1.1\r\nHost: 127.0.0.1\r\nOrigin: https://evil.example\r\n\r\n",
        );
        assert!(bad_opt.starts_with("HTTP/1.1 403"));
        assert!(!bad_opt.contains("Access-Control-Allow-Origin"));

        let good_opt = raw_http(
            bridge.port(),
            format!(
                "OPTIONS /v1/builder-pak HTTP/1.1\r\nHost: 127.0.0.1\r\nOrigin: {MIRROR_ORIGIN}\r\n\r\n"
            )
            .as_bytes(),
        );
        assert!(good_opt.starts_with("HTTP/1.1 204"));
        assert!(good_opt.contains("Access-Control-Allow-Private-Network: true"));
        assert!(good_opt.contains(&format!("Access-Control-Allow-Origin: {MIRROR_ORIGIN}")));

        let bad_auth = raw_http(
            bridge.port(),
            format!(
                "GET /v1/health HTTP/1.1\r\nHost: 127.0.0.1\r\nOrigin: {MIRROR_ORIGIN}\r\nAuthorization: Bearer wrong\r\n\r\n"
            )
            .as_bytes(),
        );
        assert!(bad_auth.starts_with("HTTP/1.1 401"));

        let good_health = raw_http(
            bridge.port(),
            format!(
                "GET /v1/health HTTP/1.1\r\nHost: 127.0.0.1\r\nOrigin: {MIRROR_ORIGIN}\r\nAuthorization: Bearer {}\r\n\r\n",
                bridge.token()
            )
            .as_bytes(),
        );
        assert!(good_health.starts_with("HTTP/1.1 200"));
        assert!(good_health.contains(r#""service":"shiv""#));
        assert!(
            bridge
                .builder_url(BuilderKind::HpBars)
                .contains(&format!("shiv_port={}", bridge.port()))
        );

        bridge.shutdown();
    }

    #[test]
    fn idle_preconnect_does_not_block_health_or_upload() {
        let dir = tempdir().unwrap();
        let paths = test_paths(dir.path());
        let bridge = BuilderBridge::start_with(
            MIRROR_ORIGIN.to_owned(),
            Arc::new(move || Ok(paths.clone())),
            Arc::new(|_| false),
            Arc::new(|_| {}),
        )
        .unwrap();

        // Simulate Chrome holding open idle TCP sockets without sending bytes.
        let _idle1 = TcpStream::connect(("127.0.0.1", bridge.port())).unwrap();
        let _idle2 = TcpStream::connect(("127.0.0.1", bridge.port())).unwrap();

        let t0 = std::time::Instant::now();
        let health = raw_http(
            bridge.port(),
            format!(
                "GET /v1/health HTTP/1.1\r\nHost: 127.0.0.1\r\nOrigin: {MIRROR_ORIGIN}\r\nAuthorization: Bearer {}\r\n\r\n",
                bridge.token()
            )
            .as_bytes(),
        );
        assert!(health.starts_with("HTTP/1.1 200"));
        assert!(
            t0.elapsed() < Duration::from_secs(2),
            "idle preconnect sockets stalled health check: {:?}",
            t0.elapsed()
        );

        bridge.shutdown();
    }

    #[test]
    fn post_stages_pending_then_applies_discards_and_backs_up() {
        let dir = tempdir().unwrap();
        let paths = test_paths(dir.path());

        let running = Arc::new(AtomicBool::new(false));
        let running_ref = Arc::clone(&running);
        let staged: Arc<Mutex<Vec<PendingBuilderUpload>>> = Arc::new(Mutex::new(Vec::new()));
        let staged_ref = Arc::clone(&staged);

        let locate_paths: PathLocator = {
            let paths = paths.clone();
            Arc::new(move || Ok(paths.clone()))
        };
        let is_running = {
            let running = Arc::clone(&running);
            move |_: &GamePaths| running.load(Ordering::Acquire)
        };

        let bridge = BuilderBridge::start_with(
            MIRROR_ORIGIN.to_owned(),
            Arc::clone(&locate_paths),
            Arc::new(move |_| running_ref.load(Ordering::Acquire)),
            Arc::new(move |up| {
                staged_ref.lock().unwrap().push(up);
            }),
        )
        .unwrap();

        let hp_vpk_path = dir.path().join("hp.vpk");
        make_hpbars_vpk(&hp_vpk_path, "DATA/* ---- HP Bar Builder style ---- */a{}");
        let hp_bytes = fs::read(&hp_vpk_path).unwrap();

        // 1. Fresh upload returns 202 Accepted and stages without modifying addons yet
        let mut req1 = format!(
            "POST /v1/builder-pak HTTP/1.1\r\nHost: 127.0.0.1\r\nOrigin: {MIRROR_ORIGIN}\r\nAuthorization: Bearer {}\r\nX-Shiv-Kind: hpbars\r\nContent-Length: {}\r\n\r\n",
            bridge.token(),
            hp_bytes.len()
        )
        .into_bytes();
        req1.extend_from_slice(&hp_bytes);
        let res1 = raw_http(bridge.port(), &req1);
        assert!(res1.starts_with("HTTP/1.1 202"), "{res1}");
        assert!(res1.contains(r#""action":"pending""#), "{res1}");
        assert!(sidecar::group(&paths.addons).is_empty());

        let up1 = staged.lock().unwrap()[0].clone();
        assert!(up1.staged_path.exists());
        assert_eq!(up1.existing_name, None);
        let ev1 = BuilderBridge::apply_pending_with(&up1, &|| Ok(paths.clone()), &is_running)
            .expect("apply 1");
        assert_eq!(ev1.action, BuilderInstallAction::Installed);
        assert!(!up1.staged_path.exists());

        // 2. Second upload recognises existing mod and replaces on apply with a restorable backup
        let hp_vpk2 = dir.path().join("hp2.vpk");
        make_hpbars_vpk(&hp_vpk2, "DATA/* ---- HP Bar Builder style ---- */b{}");
        let hp2_bytes = fs::read(&hp_vpk2).unwrap();
        let mut req2 = format!(
            "POST /v1/builder-pak HTTP/1.1\r\nHost: 127.0.0.1\r\nOrigin: {MIRROR_ORIGIN}\r\nAuthorization: Bearer {}\r\nX-Shiv-Kind: hpbars\r\nContent-Length: {}\r\n\r\n",
            bridge.token(),
            hp2_bytes.len()
        )
        .into_bytes();
        req2.extend_from_slice(&hp2_bytes);
        let res2 = raw_http(bridge.port(), &req2);
        assert!(res2.starts_with("HTTP/1.1 202"), "{res2}");

        let up2 = staged.lock().unwrap()[1].clone();
        assert_eq!(
            up2.existing_name.as_deref(),
            Some("CompLock Custom HP Bars")
        );
        assert_eq!(up2.existing_pak, ev1.pak);
        let ev2 = BuilderBridge::apply_pending_with(&up2, &|| Ok(paths.clone()), &is_running)
            .expect("apply 2");
        assert_eq!(ev2.action, BuilderInstallAction::Updated);
        assert_eq!(ev2.pak, ev1.pak);
        assert!(
            shiv_core::reset::latest_backup(&paths.addons, &ev2.mod_id).is_some(),
            "builder overwrite must keep a restorable backup"
        );

        // 3. Kind mismatch rejected cleanly
        let mut mismatch = format!(
            "POST /v1/builder-pak HTTP/1.1\r\nHost: 127.0.0.1\r\nOrigin: {MIRROR_ORIGIN}\r\nAuthorization: Bearer {}\r\nX-Shiv-Kind: hitsound\r\nContent-Length: {}\r\n\r\n",
            bridge.token(),
            hp2_bytes.len()
        )
        .into_bytes();
        mismatch.extend_from_slice(&hp2_bytes);
        let res_mismatch = raw_http(bridge.port(), &mismatch);
        assert!(res_mismatch.starts_with("HTTP/1.1 400"), "{res_mismatch}");

        // 4. Oversized Content-Length rejected with 413 without allocating
        let big = format!(
            "POST /v1/builder-pak HTTP/1.1\r\nHost: 127.0.0.1\r\nOrigin: {MIRROR_ORIGIN}\r\nAuthorization: Bearer {}\r\nX-Shiv-Kind: hitsound\r\nContent-Length: {}\r\n\r\n",
            bridge.token(),
            MAX_BUILDER_PAK_BYTES + 1
        );
        let res_big = raw_http(bridge.port(), big.as_bytes());
        assert!(res_big.starts_with("HTTP/1.1 413"), "{res_big}");

        // 5. Game running returns 409 Conflict
        let hs_vpk = dir.path().join("hs.vpk");
        make_hitsound_vpk(&hs_vpk);
        let hs_bytes = fs::read(&hs_vpk).unwrap();
        running.store(true, Ordering::Release);
        let mut req_hs = format!(
            "POST /v1/builder-pak HTTP/1.1\r\nHost: 127.0.0.1\r\nOrigin: {MIRROR_ORIGIN}\r\nAuthorization: Bearer {}\r\nX-Shiv-Kind: hitsound\r\nContent-Length: {}\r\n\r\n",
            bridge.token(),
            hs_bytes.len()
        )
        .into_bytes();
        req_hs.extend_from_slice(&hs_bytes);
        let res_run = raw_http(bridge.port(), &req_hs);
        assert!(res_run.starts_with("HTTP/1.1 409"), "{res_run}");

        // 6. Discard deletes temp file cleanly without installing
        running.store(false, Ordering::Release);
        let res_hs = raw_http(bridge.port(), &req_hs);
        assert!(res_hs.starts_with("HTTP/1.1 202"), "{res_hs}");
        let up_hs = staged.lock().unwrap()[2].clone();
        assert!(up_hs.staged_path.exists());
        BuilderBridge::discard_pending(&up_hs);
        assert!(!up_hs.staged_path.exists());

        bridge.shutdown();
    }
}
