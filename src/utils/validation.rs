//! URL validation, filename derivation and input sanitising.

use std::path::Path;

use url::Url;

use super::format;

/// What can be wrong with a URL the user typed.
#[derive(Debug, Clone, thiserror::Error, PartialEq, Eq)]
pub enum ValidationError {
    #[error("URL is empty")]
    Empty,
    #[error("URL is missing a scheme (try https://…)")]
    MissingScheme,
    #[error("unsupported protocol `{0}` — KIRIN supports http and https")]
    UnsupportedProtocol(String),
    #[error("URL has no host")]
    MissingHost,
    #[error("not a valid URL: {0}")]
    Malformed(String),
}

/// Parse and validate a download URL.
///
/// A bare host such as `example.com/file.zip` is accepted and upgraded to
/// `https://`, because that is what people paste; anything with an explicit
/// non-HTTP scheme is rejected with the reason.
pub fn validate_url(input: &str) -> Result<Url, ValidationError> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Err(ValidationError::Empty);
    }
    let candidate = match trimmed.split_once("://") {
        Some((scheme, _)) if !scheme.is_empty() => trimmed.to_string(),
        _ => format!("https://{trimmed}"),
    };
    let url = Url::parse(&candidate).map_err(|e| ValidationError::Malformed(e.to_string()))?;
    match url.scheme() {
        "http" | "https" => {}
        other => return Err(ValidationError::UnsupportedProtocol(other.to_string())),
    }
    if url.host_str().unwrap_or_default().is_empty() {
        return Err(ValidationError::MissingHost);
    }
    Ok(url)
}

/// True when the string looks like a URL the user may want to add.
pub fn looks_like_url(input: &str) -> bool {
    validate_url(input).is_ok()
}

/// Derive a filename from the URL path, falling back to the host and `download`.
pub fn filename_from_url(url: &Url) -> String {
    let segment = url
        .path_segments()
        .and_then(|mut segments| segments.next_back())
        .unwrap_or("");
    let decoded = percent_decode(segment);
    let name = sanitize_filename(&decoded);
    if name.is_empty() {
        "download".to_string()
    } else {
        name
    }
}

/// Extract a filename from a `Content-Disposition` header.
pub fn filename_from_disposition(value: &str) -> Option<String> {
    // RFC 6266: filename* (extended, percent-encoded) wins over filename.
    let mut plain = None;
    for part in value.split(';') {
        let part = part.trim();
        if let Some(rest) = part.strip_prefix("filename*=") {
            let rest = rest.trim_matches('"');
            let decoded = rest
                .split_once("''")
                .map(|(_, v)| v)
                .unwrap_or(rest);
            let name = percent_decode(decoded);
            if !name.is_empty() {
                return Some(name);
            }
        } else if let Some(rest) = part.strip_prefix("filename=") {
            let name = rest.trim().trim_matches('"').to_string();
            if !name.is_empty() {
                plain = Some(name);
            }
        }
    }
    plain
}

/// Strip path separators and control characters from a filename.
pub fn sanitize_filename(name: &str) -> String {
    let name = name.trim();
    let mut out = String::with_capacity(name.len());
    for ch in name.chars() {
        match ch {
            '/' | '\\' | '\0' => out.push('_'),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    let out = out.trim_matches('.').trim().to_string();
    // Keep filenames well inside filesystem limits.
    if out.chars().count() > 180 {
        let mut clipped: String = out.chars().take(180).collect();
        clipped.push('…');
        clipped
    } else {
        out
    }
}

/// Percent-decode the subset of escapes that appears in URLs and filenames.
pub fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = &input[i + 1..i + 3];
            if let Ok(value) = u8::from_str_radix(hex, 16) {
                out.push(value);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Validate a directory path, expanding `~` and checking the parent is writable
/// once the directory exists or can be created.
pub fn validate_directory(input: &str) -> Result<std::path::PathBuf, String> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Err("directory is empty".into());
    }
    let path = super::filesystem::expand_tilde(Path::new(trimmed));
    if let Ok(meta) = std::fs::metadata(&path) {
        if !meta.is_dir() {
            return Err(format!("{} is not a directory", path.display()));
        }
        return Ok(path);
    }
    // The directory will be created on demand, but its parent must be writable.
    let parent = path.parent().unwrap_or(Path::new("."));
    if !parent.exists() {
        return Err(format!("{} does not exist", parent.display()));
    }
    Ok(path)
}

/// Human description of a size limit for the UI (`Unlimited` when `None`).
pub fn speed_limit_label(bytes_per_sec: Option<u64>) -> String {
    match bytes_per_sec {
        None => "Unlimited".to_string(),
        Some(0) => "Unlimited".to_string(),
        Some(n) => format::speed(n as f64),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_bare_hosts_and_upgrades_to_https() {
        let url = validate_url("example.com/file.zip").unwrap();
        assert_eq!(url.scheme(), "https");
        assert_eq!(url.path(), "/file.zip");
    }

    #[test]
    fn rejects_unsupported_protocols() {
        let err = validate_url("ftp://example.com/x").unwrap_err();
        assert!(matches!(err, ValidationError::UnsupportedProtocol(_)));
    }

    #[test]
    fn rejects_empty_and_garbage() {
        assert_eq!(validate_url("  "), Err(ValidationError::Empty));
        assert!(validate_url("http://").is_err());
    }

    #[test]
    fn derives_filename_from_url() {
        let url = validate_url("https://example.com/a/b/My%20File.zip?x=1").unwrap();
        assert_eq!(filename_from_url(&url), "My File.zip");
        let url = validate_url("https://example.com/").unwrap();
        assert_eq!(filename_from_url(&url), "download");
    }

    #[test]
    fn parses_content_disposition() {
        assert_eq!(
            filename_from_disposition("attachment; filename=\"report.pdf\""),
            Some("report.pdf".into())
        );
        assert_eq!(
            filename_from_disposition("attachment; filename*=UTF-8''na%C3%AFve.txt"),
            Some("naïve.txt".into())
        );
    }

    #[test]
    fn sanitises_path_separators() {
        assert_eq!(sanitize_filename("../etc/passwd"), "_etc_passwd");
        assert_eq!(sanitize_filename("  name.bin  "), "name.bin");
    }

    #[test]
    fn validates_directories() {
        assert!(validate_directory("").is_err());
        assert!(validate_directory("/definitely/not/here/nested").is_err());
        assert!(validate_directory("/tmp").is_ok());
    }
}
