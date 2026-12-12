use std::fmt::Write as _;
#[cfg(not(target_arch = "wasm32"))]
use std::sync::{Arc, OnceLock};
#[cfg(not(target_arch = "wasm32"))]
use std::time::Duration;

#[cfg(not(target_arch = "wasm32"))]
use ureq::Agent;
#[cfg(not(target_arch = "wasm32"))]
use ureq::http::Response;

#[cfg(not(target_arch = "wasm32"))]
use crate::error::ApiError;
#[cfg(not(target_arch = "wasm32"))]
use crate::native::{origin_allowed, resolve_url};

#[cfg(not(target_arch = "wasm32"))]
pub(crate) const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
#[cfg(not(target_arch = "wasm32"))]
pub(crate) const READ_TIMEOUT: Duration = Duration::from_secs(30);
#[cfg(not(target_arch = "wasm32"))]
pub(crate) const MAX_REDIRECTS: usize = 5;

#[cfg(not(target_arch = "wasm32"))]
const API_IN_BUF: usize = 16 * 1024;
#[cfg(not(target_arch = "wasm32"))]
const DOWNLOAD_IN_BUF: usize = 32 * 1024;
#[cfg(not(target_arch = "wasm32"))]
const OUT_BUF: usize = 4 * 1024;

#[cfg(not(target_arch = "wasm32"))]
fn shared_tls_config() -> ureq::tls::TlsConfig {
    static TLS: OnceLock<ureq::tls::TlsConfig> = OnceLock::new();
    TLS.get_or_init(|| {
        #[allow(
            deprecated,
            reason = "rustls 0.23.48 deprecated ring::default_provider(); kept to avoid pulling aws-lc-sys / cmake"
        )]
        ureq::tls::TlsConfig::builder()
            .unversioned_rustls_crypto_provider(Arc::new(rustls::crypto::ring::default_provider()))
            .build()
    })
    .clone()
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn build_agent(
    body_timeout: Duration,
    global_timeout: Option<Duration>,
    in_buf: usize,
    max_idle: usize,
    max_idle_per_host: usize,
) -> Agent {
    let mut cfg = Agent::config_builder()
        .tls_config(shared_tls_config())
        .max_redirects(0)
        .input_buffer_size(in_buf)
        .output_buffer_size(OUT_BUF)
        .max_idle_connections(max_idle)
        .max_idle_connections_per_host(max_idle_per_host)
        .timeout_connect(Some(CONNECT_TIMEOUT))
        .timeout_recv_response(Some(READ_TIMEOUT))
        .timeout_per_read(Some(READ_TIMEOUT))
        .timeout_recv_body(Some(body_timeout));
    if let Some(global) = global_timeout {
        cfg = cfg.timeout_global(Some(global));
    }
    cfg.build().into()
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn shared_api_agent() -> Agent {
    static AGENT: OnceLock<Agent> = OnceLock::new();
    AGENT
        .get_or_init(|| {
            build_agent(
                READ_TIMEOUT,
                Some(Duration::from_secs(60)),
                API_IN_BUF,
                4,
                2,
            )
        })
        .clone()
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn shared_download_agent() -> Agent {
    static AGENT: OnceLock<Agent> = OnceLock::new();
    AGENT
        .get_or_init(|| build_agent(Duration::from_hours(6), None, DOWNLOAD_IN_BUF, 2, 1))
        .clone()
}

#[cfg(not(target_arch = "wasm32"))]
#[cold]
#[inline(never)]
pub(crate) fn map_transport_error(e: ureq::Error, url: &str) -> ApiError {
    match e {
        ureq::Error::StatusCode(status) => ApiError::Http {
            status,
            url: url.to_owned(),
        },
        other => ApiError::Network(other.to_string()),
    }
}

pub(crate) fn encode_segment(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') {
            out.push(char::from(b));
        } else {
            write!(out, "%{b:02X}").ok();
        }
    }
    out
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn get_with_redirects(
    agent: &Agent,
    url: &str,
    headers: &[(&str, &str)],
    allowed_origins: Option<&[String]>,
) -> Result<Response<ureq::Body>, ApiError> {
    let mut current = url.to_owned();
    for hops in 0..=MAX_REDIRECTS {
        if let Some(origins) = allowed_origins
            && !origin_allowed(&current, origins)
        {
            let kind = if hops == 0 {
                "URL is outside the source's allowed origins"
            } else {
                "redirect target is outside the source's allowed origins"
            };
            return Err(ApiError::RedirectRefused(format!("{kind}: {current}")));
        }
        let mut req = agent.get(&current);
        for (name, value) in headers {
            req = req.header(*name, *value);
        }
        let resp = req.call().map_err(|e| map_transport_error(e, &current))?;
        let status = resp.status().as_u16();
        if !matches!(status, 301 | 302 | 303 | 307 | 308) {
            return Ok(resp);
        }
        if hops == MAX_REDIRECTS {
            return Err(ApiError::Network(format!("too many redirects for {url}")));
        }
        let Some(location) = resp
            .headers()
            .get("location")
            .and_then(|v| v.to_str().ok())
            .map(str::trim)
            .filter(|v| !v.is_empty())
        else {
            return Err(ApiError::Http {
                status,
                url: current,
            });
        };
        let next = resolve_url(&current, location);
        if is_https(&current) && !is_https(&next) {
            return Err(ApiError::RedirectRefused(format!(
                "downgrade from HTTPS to {next}"
            )));
        }
        current = next;
    }
    Err(ApiError::Network(format!("too many redirects for {url}")))
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn post_json_with_redirects(
    agent: &Agent,
    url: &str,
    body: &[u8],
) -> Result<Response<ureq::Body>, ApiError> {
    let mut current = url.to_owned();
    for hops in 0..=MAX_REDIRECTS {
        let resp = agent
            .post(&current)
            .header("Content-Type", "application/json")
            .send(body)
            .map_err(|e| map_transport_error(e, &current))?;
        let status = resp.status().as_u16();
        if !matches!(status, 307 | 308) {
            return Ok(resp);
        }
        if hops == MAX_REDIRECTS {
            return Err(ApiError::Network(format!("too many redirects for {url}")));
        }
        let Some(location) = resp
            .headers()
            .get("location")
            .and_then(|v| v.to_str().ok())
            .map(str::trim)
            .filter(|v| !v.is_empty())
        else {
            return Err(ApiError::Http {
                status,
                url: current,
            });
        };
        let next = resolve_url(&current, location);
        if is_https(&current) && !is_https(&next) {
            return Err(ApiError::RedirectRefused(format!(
                "downgrade from HTTPS to {next}"
            )));
        }
        current = next;
    }
    Err(ApiError::Network(format!("too many redirects for {url}")))
}

#[cfg(not(target_arch = "wasm32"))]
fn is_https(url: &str) -> bool {
    url.get(..8)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("https://"))
}

pub(crate) fn deserialize_null_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Default + serde::Deserialize<'de>,
{
    use serde::Deserialize as _;
    Ok(Option::<T>::deserialize(deserializer)?.unwrap_or_default())
}
