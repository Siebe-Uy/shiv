//! Release signature verification: a downloaded asset is trusted only when
//! its minisign signature verifies against a public key compiled into the
//! binary, so a compromised release page cannot vouch for its own files.

use std::fs::File;
use std::io::Read;
use std::path::Path;

use minisign_verify::{PublicKey, Signature};

use crate::error::ApiError;

const CHUNK: usize = 64 * 1024;

/// Verify that `bytes` carry a valid minisign signature (`signature_text`,
/// the contents of its `.minisig`) made by `public_key` (minisign base64).
///
/// # Errors
///
/// [`ApiError::Signature`] when the key or signature is malformed, was made
/// by another key, or does not match `bytes`.
pub fn verify_release_signature_bytes(
    public_key: &str,
    signature_text: &str,
    bytes: &[u8],
) -> Result<(), ApiError> {
    let key = PublicKey::from_base64(public_key.trim())
        .map_err(|e| ApiError::Signature(format!("update signing key: {e}")))?;
    let signature = Signature::decode(signature_text)
        .map_err(|e| ApiError::Signature(format!("release signature: {e}")))?;
    let mut verifier = key
        .verify_stream(&signature)
        .map_err(|e| ApiError::Signature(e.to_string()))?;
    verifier.update(bytes);
    verifier
        .finalize()
        .map_err(|e| ApiError::Signature(e.to_string()))
}

/// Verify that `file` carries a valid minisign signature (`signature_text`,
/// the contents of its `.minisig`) made by `public_key` (minisign base64).
///
/// # Errors
///
/// [`ApiError::Signature`] when the key or signature is malformed, was made
/// by another key, or does not match the file; [`ApiError::Io`] when the
/// file cannot be read.
pub fn verify_release_signature(
    public_key: &str,
    signature_text: &str,
    file: &Path,
) -> Result<(), ApiError> {
    let key = PublicKey::from_base64(public_key.trim())
        .map_err(|e| ApiError::Signature(format!("update signing key: {e}")))?;
    let signature = Signature::decode(signature_text)
        .map_err(|e| ApiError::Signature(format!("release signature: {e}")))?;
    let mut verifier = key
        .verify_stream(&signature)
        .map_err(|e| ApiError::Signature(e.to_string()))?;
    let mut reader = File::open(file)?;
    let mut buf = vec![0u8; CHUNK];
    loop {
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        verifier.update(&buf[..n]);
    }
    verifier
        .finalize()
        .map_err(|e| ApiError::Signature(e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    // Throwaway keypair; the signature covers `CONTENT`.
    const KEY: &str = "RWRBQkNERUZHSL9hQtXfqSYdTeuw5hXwYYvMh0GtXBWFhRLo0PBRN4OL";
    const OTHER_KEY: &str = "RWRaWlpaWlpaWk2y/CkUcMoQo6K5xELF6m17dPo0aeo3s4g9qRQmY7xZ";
    const CONTENT: &[u8] = b"shiv release bytes";
    const SIGNATURE: &str = "untrusted comment: test\n\
RURBQkNERUZHSPQOgjjbRCdPkePQAvojOk1EKgNe5UBBm2FI/zevFI89r9rVpTcLiWjctqCv7CZ01wVLFI9i6Mv+ZZmL4MTYjAA=\n\
trusted comment: timestamp:1\tfile:test\n\
ZkTa++MmhOBcrttp1QetndcVoJSEe9a4AK3lyrnjqRnMZtd1ic4dF0MJ3mZbfZEKws4rkhGtZ9gfat+hX8tRCg==\n";

    fn staged(bytes: &[u8]) -> (tempfile::TempDir, std::path::PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("asset");
        std::fs::write(&path, bytes).unwrap();
        (dir, path)
    }

    #[test]
    fn accepts_the_file_the_key_signed() {
        let (_dir, path) = staged(CONTENT);
        verify_release_signature(KEY, SIGNATURE, &path).unwrap();
    }

    #[test]
    fn refuses_a_tampered_file() {
        let (_dir, path) = staged(b"shiv release bytez");
        assert!(matches!(
            verify_release_signature(KEY, SIGNATURE, &path),
            Err(ApiError::Signature(_))
        ));
    }

    #[test]
    fn refuses_another_key() {
        let (_dir, path) = staged(CONTENT);
        assert!(matches!(
            verify_release_signature(OTHER_KEY, SIGNATURE, &path),
            Err(ApiError::Signature(_))
        ));
    }

    #[test]
    fn refuses_a_malformed_signature_or_unset_key() {
        let (_dir, path) = staged(CONTENT);
        assert!(verify_release_signature(KEY, "not a signature", &path).is_err());
        assert!(verify_release_signature("", SIGNATURE, &path).is_err());
    }

    #[test]
    fn verify_bytes_accepts_signed_and_rejects_tampered_or_wrong_key() {
        verify_release_signature_bytes(KEY, SIGNATURE, CONTENT).unwrap();
        assert!(matches!(
            verify_release_signature_bytes(KEY, SIGNATURE, b"shiv release bytez"),
            Err(ApiError::Signature(_))
        ));
        assert!(matches!(
            verify_release_signature_bytes(OTHER_KEY, SIGNATURE, CONTENT),
            Err(ApiError::Signature(_))
        ));
    }
}
