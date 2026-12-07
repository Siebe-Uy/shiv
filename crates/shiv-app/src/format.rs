//! Human-readable count and byte-size formatting for UI labels.

/// Format `n` with ASCII comma thousands separators (`1234567` -> `1,234,567`).
#[must_use]
pub fn fmt_count(n: u64) -> String {
    let mut out = String::new();
    push_fmt_count(&mut out, n);
    out
}

/// Format `n` followed by a single space and `suffix` in one allocation.
#[must_use]
pub fn fmt_count_with_suffix(n: u64, suffix: &str) -> String {
    let mut out = String::with_capacity(12 + suffix.len());
    push_fmt_count(&mut out, n);
    out.push(' ');
    out.push_str(suffix);
    out
}

fn push_fmt_count(out: &mut String, mut n: u64) {
    if n == 0 {
        out.push('0');
        return;
    }
    let mut buf = [0u8; 26];
    let mut pos = buf.len();
    let mut group = 0u8;
    while n > 0 {
        if group == 3 {
            pos -= 1;
            buf[pos] = b',';
            group = 0;
        }
        pos -= 1;
        buf[pos] = b'0' + u8::try_from(n % 10).unwrap_or(0);
        n /= 10;
        group += 1;
    }
    // SAFETY: `buf[pos..]` contains only ASCII digits and commas.
    let formatted = unsafe { std::str::from_utf8_unchecked(&buf[pos..]) };
    out.push_str(formatted);
}

/// Format `bytes` in decimal megabytes with one fractional digit.
#[must_use]
#[allow(
    clippy::cast_precision_loss,
    reason = "one decimal of megabytes cannot distinguish past 2^53 bytes"
)]
pub fn fmt_mb(bytes: u64) -> String {
    format!("{:.1} MB", bytes as f64 / 1_000_000.0)
}

/// Format a download's size for UI labels; `None` or `0` reports unknown size.
#[must_use]
pub fn fmt_size(bytes: Option<u64>) -> String {
    match bytes {
        None | Some(0) => "Size unknown".into(),
        Some(b) if b < 1_000_000 => format!("{} KB", b.div_ceil(1000)),
        Some(b) => fmt_mb(b),
    }
}

/// Format an exact byte count (for installed mods, backups, and profiles).
#[must_use]
pub fn fmt_bytes(bytes: u64) -> String {
    if bytes == 0 {
        "0 B".into()
    } else if bytes < 1_000_000 {
        format!("{} KB", bytes.div_ceil(1000))
    } else {
        fmt_mb(bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_and_sizes_format_consistently() {
        assert_eq!(fmt_count(0), "0");
        assert_eq!(fmt_count(999), "999");
        assert_eq!(fmt_count(1_234_567), "1,234,567");
        assert_eq!(
            fmt_count_with_suffix(1_234_567, "downloads"),
            "1,234,567 downloads"
        );
        assert_eq!(fmt_mb(1_500_000), "1.5 MB");
        assert_eq!(fmt_size(None), "Size unknown");
        assert_eq!(fmt_size(Some(0)), "Size unknown");
        assert_eq!(fmt_size(Some(1_001)), "2 KB");
        assert_eq!(fmt_size(Some(2_500_000)), "2.5 MB");
        assert_eq!(fmt_bytes(0), "0 B");
        assert_eq!(fmt_bytes(1_001), "2 KB");
        assert_eq!(fmt_bytes(2_500_000), "2.5 MB");
    }
}
