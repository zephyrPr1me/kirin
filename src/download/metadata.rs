//! Remote metadata probing (HEAD, with a ranged GET fallback).

use std::time::Duration;

use reqwest::header::{ACCEPT_RANGES, CONTENT_DISPOSITION, CONTENT_LENGTH, CONTENT_RANGE, CONTENT_TYPE, ETAG, LAST_MODIFIED};
use reqwest::{Client, StatusCode};
use serde::{Deserialize, Serialize};
use url::Url;

use crate::utils::validation::{filename_from_disposition, filename_from_url};

/// What the origin told us before the transfer starts.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RemoteMetadata {
    pub final_url: String,
    pub filename: String,
    pub total: Option<u64>,
    /// `Some(true)` when the server advertises byte ranges, `Some(false)` when it
    /// explicitly refuses them, `None` when the probe could not tell.
    pub accept_ranges: Option<bool>,
    pub content_type: Option<String>,
    pub etag: Option<String>,
    pub last_modified: Option<String>,
    /// Set when HEAD failed. A download may still work, so this is a warning,
    /// not a fatal error.
    pub head_error: Option<String>,
    pub warnings: Vec<String>,
}

impl RemoteMetadata {
    /// A metadata record built only from the URL, used when probing is impossible.
    pub fn from_url(url: &Url) -> Self {
        Self {
            final_url: url.to_string(),
            filename: filename_from_url(url),
            accept_ranges: None,
            ..Self::default()
        }
    }

    pub fn range_label(&self) -> &'static str {
        match self.accept_ranges {
            Some(true) => "yes",
            Some(false) => "no",
            None => "unknown",
        }
    }
}

/// Build the HTTP client used for probing. Redirects are followed; the transfer
/// itself is performed by the selected engine.
pub fn client() -> reqwest::Result<Client> {
    Client::builder()
        .user_agent(concat!("kirin/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(20))
        .redirect(reqwest::redirect::Policy::limited(10))
        .build()
}

/// Probe a URL for filename, size and range support.
///
/// A failure here never blocks adding the download: the engine may still be able
/// to fetch the file, and the spec explicitly allows servers that do not answer
/// HEAD. The reason is kept in [`RemoteMetadata::head_error`] and shown in the UI.
pub async fn probe(client: &Client, url: &Url) -> RemoteMetadata {
    let mut meta = RemoteMetadata::from_url(url);
    match head(client, url).await {
        Ok(response) => apply(&mut meta, response),
        Err(err) => {
            meta.head_error = Some(err);
            if let Ok(response) = ranged_get(client, url).await {
                apply(&mut meta, response);
            }
        }
    }
    if meta.total.is_none() {
        meta.warnings.push("server did not report the file size".into());
    }
    if meta.accept_ranges == Some(false) {
        meta.warnings
            .push("server does not support byte ranges".into());
    }
    if meta.head_error.is_some() && meta.total.is_none() {
        meta.warnings
            .push("metadata probe failed; the engine will discover the file itself".into());
    }
    meta
}

struct ProbeResponse {
    final_url: String,
    status: StatusCode,
    headers: reqwest::header::HeaderMap,
}

async fn head(client: &Client, url: &Url) -> Result<ProbeResponse, String> {
    let response = client
        .head(url.clone())
        .send()
        .await
        .map_err(describe_error)?;
    let status = response.status();
    if status == StatusCode::NOT_FOUND {
        return Err("HTTP 404 — not found".to_string());
    }
    if status == StatusCode::FORBIDDEN {
        return Err("HTTP 403 — access denied".to_string());
    }
    if status.is_client_error() || status.is_server_error() {
        return Err(format!("HTTP {}", status.as_u16()));
    }
    Ok(ProbeResponse {
        final_url: response.url().to_string(),
        status,
        headers: response.headers().clone(),
    })
}

async fn ranged_get(client: &Client, url: &Url) -> Result<ProbeResponse, String> {
    let response = client
        .get(url.clone())
        .header(reqwest::header::RANGE, "bytes=0-0")
        .send()
        .await
        .map_err(describe_error)?;
    let status = response.status();
    if !status.is_success() {
        return Err(format!("HTTP {}", status.as_u16()));
    }
    Ok(ProbeResponse {
        final_url: response.url().to_string(),
        status,
        headers: response.headers().clone(),
    })
}

fn apply(meta: &mut RemoteMetadata, response: ProbeResponse) {
    meta.final_url = response.final_url;
    meta.head_error = None;

    let headers = &response.headers;
    if let Some(name) = headers
        .get(CONTENT_DISPOSITION)
        .and_then(|v| v.to_str().ok())
        .and_then(filename_from_disposition)
    {
        let clean = crate::utils::validation::sanitize_filename(&name);
        if !clean.is_empty() {
            meta.filename = clean;
        }
    }

    let total = headers
        .get(CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.trim().parse::<u64>().ok())
        .or_else(|| {
            headers
                .get(CONTENT_RANGE)
                .and_then(|v| v.to_str().ok())
                .and_then(parse_content_range_total)
        });
    if let Some(total) = total.filter(|t| *t > 0) {
        meta.total = Some(total);
    }

    let advertises = headers
        .get(ACCEPT_RANGES)
        .and_then(|v| v.to_str().ok())
        .map(|v| v.to_ascii_lowercase().contains("bytes"));
    meta.accept_ranges = match advertises {
        Some(true) => Some(true),
        Some(false) => Some(false),
        None => {
            if response.status == StatusCode::PARTIAL_CONTENT {
                Some(true)
            } else if response.status == StatusCode::OK {
                Some(false)
            } else {
                None
            }
        }
    };

    meta.content_type = headers
        .get(CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty());
    meta.etag = headers
        .get(ETAG)
        .and_then(|v| v.to_str().ok())
        .map(|v| v.trim_matches('"').to_string());
    meta.last_modified = headers
        .get(LAST_MODIFIED)
        .and_then(|v| v.to_str().ok())
        .map(|v| v.to_string());
}

fn parse_content_range_total(value: &str) -> Option<u64> {
    // `bytes 0-0/12345` or `bytes 0-0/*`
    let (_, total) = value.rsplit_once('/')?;
    total.trim().parse::<u64>().ok()
}

fn describe_error(err: reqwest::Error) -> String {
    if err.is_timeout() {
        "connection timed out".to_string()
    } else if err.is_connect() {
        "could not connect (DNS or network error)".to_string()
    } else if err.is_redirect() {
        "too many redirects".to_string()
    } else if err.is_decode() {
        "invalid response from the server".to_string()
    } else {
        err.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_content_range_totals() {
        assert_eq!(parse_content_range_total("bytes 0-0/12345"), Some(12345));
        assert_eq!(parse_content_range_total("bytes 0-0/*"), None);
        assert_eq!(parse_content_range_total("garbage"), None);
    }

    #[test]
    fn metadata_from_url_falls_back_to_path() {
        let url = Url::parse("https://example.com/dir/file.tar.gz?token=1").unwrap();
        let meta = RemoteMetadata::from_url(&url);
        assert_eq!(meta.filename, "file.tar.gz");
        assert_eq!(meta.accept_ranges, None);
    }

    #[test]
    fn range_labels_are_honest() {
        let mut meta = RemoteMetadata::default();
        assert_eq!(meta.range_label(), "unknown");
        meta.accept_ranges = Some(true);
        assert_eq!(meta.range_label(), "yes");
        meta.accept_ranges = Some(false);
        assert_eq!(meta.range_label(), "no");
    }
}
