//! Human-readable formatting helpers used across the UI and the logs.
//!
//! Sizes and speeds are rendered with decimal units (`MB`, `GB`) because that is
//! how network rates and file sizes are usually quoted. Parsing accepts both
//! decimal and binary spellings, so a number copied out of an engine's output
//! round-trips through [`parse_size`].

use std::time::Duration;

use unicode_width::UnicodeWidthStr;

const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];

/// Format a byte count, e.g. `2.62 GB`.
pub fn bytes(n: u64) -> String {
    let mut value = n as f64;
    let mut unit = 0usize;
    while value >= 1000.0 && unit + 1 < UNITS.len() {
        value /= 1000.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{n} B")
    } else if value >= 100.0 {
        format!("{value:.0} {}", UNITS[unit])
    } else if value >= 10.0 {
        format!("{value:.1} {}", UNITS[unit])
    } else {
        format!("{value:.2} {}", UNITS[unit])
    }
}

/// Format a transfer rate, e.g. `48.6 MB/s`.
pub fn speed(bytes_per_sec: f64) -> String {
    if !bytes_per_sec.is_finite() || bytes_per_sec <= 0.0 {
        return "0 B/s".to_string();
    }
    format!("{}/s", bytes(bytes_per_sec.max(0.0).round() as u64))
}

/// Format a duration as `mm:ss` or `h:mm:ss`.
pub fn duration(secs: f64) -> String {
    if !secs.is_finite() || secs < 0.0 {
        return "--:--".to_string();
    }
    let total = secs.round().min(359_999.0) as u64;
    let (h, m, s) = (total / 3600, (total % 3600) / 60, total % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m:02}:{s:02}")
    }
}

/// ETA for the remaining bytes at the given average speed.
pub fn eta(downloaded: u64, total: Option<u64>, avg_speed: f64) -> Option<f64> {
    let total = total?;
    if avg_speed <= 1.0 || total <= downloaded {
        return None;
    }
    Some((total - downloaded) as f64 / avg_speed)
}

/// Percentage in `0.0..=100.0`; `None` when the total is unknown.
pub fn percent(downloaded: u64, total: Option<u64>) -> Option<f64> {
    let total = total?;
    if total == 0 {
        return Some(100.0);
    }
    Some(((downloaded as f64 / total as f64) * 100.0).clamp(0.0, 100.0))
}

/// Clip a string to `width` display columns, appending `…` when clipped.
pub fn truncate(s: &str, width: usize) -> String {
    if width == 0 {
        return String::new();
    }
    if s.width() <= width {
        return s.to_string();
    }
    if width == 1 {
        return "…".to_string();
    }
    let mut out = String::new();
    let mut used = 0usize;
    for ch in s.chars() {
        let w = unicode_width::UnicodeWidthChar::width(ch).unwrap_or(1);
        if used + w > width - 1 {
            break;
        }
        out.push(ch);
        used += w;
    }
    out.push('…');
    out
}

/// Right-pad a string to `width` display columns.
pub fn pad_right(s: &str, width: usize) -> String {
    let clipped = truncate(s, width);
    let used = clipped.width();
    let mut out = clipped;
    out.push_str(&" ".repeat(width.saturating_sub(used)));
    out
}

/// Left-pad a string to `width` display columns.
pub fn pad_left(s: &str, width: usize) -> String {
    let clipped = truncate(s, width);
    let used = clipped.width();
    let mut out = " ".repeat(width.saturating_sub(used));
    out.push_str(&clipped);
    out
}

/// Format a speed history line for a sparkline tooltip.
pub fn history_summary(samples: &[u64]) -> String {
    if samples.is_empty() {
        return "no samples yet".to_string();
    }
    let peak = samples.iter().copied().max().unwrap_or(0);
    let last = samples.last().copied().unwrap_or(0);
    format!("last {} · peak {}", speed(last as f64), speed(peak as f64))
}

/// Parse a size written as `500k`, `10M`, `1.5G`, `2 GB`, or plain bytes.
pub fn parse_size(input: &str) -> Option<u64> {
    let s = input.trim().replace(' ', "").replace('_', "");
    if s.is_empty() {
        return None;
    }
    let split = s
        .find(|c: char| !c.is_ascii_digit() && c != '.')
        .unwrap_or(s.len());
    let (num, unit) = s.split_at(split);
    let value: f64 = num.parse().ok()?;
    if !value.is_finite() || value < 0.0 {
        return None;
    }
    let multiplier = match unit.to_ascii_lowercase().as_str() {
        "" | "b" => 1.0,
        "k" | "kb" | "kib" => 1_000.0,
        "m" | "mb" | "mib" => 1_000_000.0,
        "g" | "gb" | "gib" => 1_000_000_000.0,
        "t" | "tb" | "tib" => 1_000_000_000_000.0,
        _ => return None,
    };
    Some((value * multiplier).round() as u64)
}

/// Compact duration for log timestamps.
pub fn since(d: Duration) -> String {
    if d.as_secs() >= 3600 {
        format!("{}h{:02}m", d.as_secs() / 3600, (d.as_secs() % 3600) / 60)
    } else if d.as_secs() >= 60 {
        format!("{}m{:02}s", d.as_secs() / 60, d.as_secs() % 60)
    } else {
        format!("{}s", d.as_secs())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_bytes_with_decimal_units() {
        assert_eq!(bytes(0), "0 B");
        assert_eq!(bytes(999), "999 B");
        assert_eq!(bytes(1000), "1.00 KB");
        assert_eq!(bytes(5_000_000_000), "5.00 GB");
    }

    #[test]
    fn formats_speeds_and_eta() {
        assert_eq!(speed(0.0), "0 B/s");
        assert_eq!(speed(48_600_000.0), "48.6 MB/s");
        assert_eq!(duration(52.0), "00:52");
        assert_eq!(duration(3725.0), "1:02:05");
        assert!((eta(2_620_000_000, Some(5_000_000_000), 48_600_000.0).unwrap() - 48.97).abs() < 1.0);
    }

    #[test]
    fn parses_size_spellings() {
        assert_eq!(parse_size("500k"), Some(500_000));
        assert_eq!(parse_size("1.5 MB"), Some(1_500_000));
        assert_eq!(parse_size("2G"), Some(2_000_000_000));
        assert_eq!(parse_size("nonsense"), None);
    }

    #[test]
    fn truncates_on_display_width() {
        assert_eq!(truncate("abcdef", 4), "abc…");
        assert_eq!(truncate("abc", 4), "abc");
        assert_eq!(truncate("日本語", 4), "日…");
    }
}
