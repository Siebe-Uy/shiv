//! Crosshair share-code encoder/decoder client (`api.deadlock-api.com`).

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::io::Read as _;

use serde::Deserialize;

use crate::deadlock_assets::DEADLOCK_API_ORIGIN;
use crate::error::ApiError;
use crate::http::{encode_segment, get_with_redirects, shared_api_agent};
use crate::native::origin_of;

const MAX_CODE_JSON_BYTES: u64 = 16 * 1024;
const USER_AGENT: &str = concat!("shiv/", env!("CARGO_PKG_VERSION"));

#[derive(Deserialize)]
struct EncodeResponse {
    code: String,
}

fn fetch_json_bounded(base_origin: &str, url: &str) -> Result<Vec<u8>, ApiError> {
    let Some(origin) = origin_of(base_origin) else {
        return Err(ApiError::RedirectRefused(format!(
            "invalid crosshair API origin: {base_origin}"
        )));
    };
    let allowed = [origin];
    let agent = shared_api_agent();
    let resp = get_with_redirects(
        &agent,
        url,
        &[("User-Agent", USER_AGENT), ("Accept", "application/json")],
        Some(&allowed),
    )?;
    let mut bytes = Vec::new();
    resp.into_body()
        .into_reader()
        .take(MAX_CODE_JSON_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| ApiError::Network(e.to_string()))?;
    if bytes.len() as u64 > MAX_CODE_JSON_BYTES {
        return Err(ApiError::Network(format!(
            "crosshair share-code response exceeded {MAX_CODE_JSON_BYTES} bytes"
        )));
    }
    Ok(bytes)
}

/// Encode crosshair settings into a Deadlock `DL.` share code via `api.deadlock-api.com`.
///
/// # Errors
///
/// Returns [`ApiError`] on network, redirect, size-limit, or JSON parse failure.
pub fn encode_crosshair_code(params: &[(&str, String)]) -> Result<String, ApiError> {
    encode_crosshair_code_from(DEADLOCK_API_ORIGIN, params)
}

/// Encode crosshair settings against an explicit `base_origin` (enforcing single-origin redirects).
///
/// # Errors
///
/// Returns [`ApiError`] on invalid origin, network, redirect, size-limit, or JSON parse failure.
pub fn encode_crosshair_code_from(
    base_origin: &str,
    params: &[(&str, String)],
) -> Result<String, ApiError> {
    let mut url = format!(
        "{}/v1/crosshair/settings/code",
        base_origin.trim_end_matches('/')
    );
    for (i, (k, v)) in params.iter().enumerate() {
        let sep = if i == 0 { '?' } else { '&' };
        let ek = encode_segment(k);
        let ev = encode_segment(v);
        write!(url, "{sep}{ek}={ev}").ok();
    }
    let bytes = fetch_json_bounded(base_origin, &url)?;
    let parsed: EncodeResponse =
        serde_json::from_slice(&bytes).map_err(|e| ApiError::Parse(e.to_string()))?;
    Ok(parsed.code)
}

/// Decode a Deadlock `DL.` share code into API field/value pairs via `api.deadlock-api.com`.
///
/// # Errors
///
/// Returns [`ApiError`] on network, redirect, size-limit, or JSON parse failure.
pub fn decode_crosshair_code(code: &str) -> Result<BTreeMap<String, serde_json::Value>, ApiError> {
    decode_crosshair_code_from(DEADLOCK_API_ORIGIN, code)
}

/// Decode a share code against an explicit `base_origin` (enforcing single-origin redirects).
///
/// # Errors
///
/// Returns [`ApiError`] on invalid origin, network, redirect, size-limit, or JSON parse failure.
pub fn decode_crosshair_code_from(
    base_origin: &str,
    code: &str,
) -> Result<BTreeMap<String, serde_json::Value>, ApiError> {
    let url = format!(
        "{}/v1/crosshair/code/settings?code={}",
        base_origin.trim_end_matches('/'),
        encode_segment(code)
    );
    let bytes = fetch_json_bounded(base_origin, &url)?;
    serde_json::from_slice(&bytes).map_err(|e| ApiError::Parse(e.to_string()))
}
