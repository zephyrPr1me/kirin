//! Events delivered to the application from background work.

use url::Url;

use crate::download::metadata::RemoteMetadata;

/// Result of the asynchronous metadata probe.
#[derive(Debug)]
pub enum AppEvent {
    /// A URL was probed; the UI can now show the add overlay.
    Probed { url: Url, metadata: RemoteMetadata },
}
