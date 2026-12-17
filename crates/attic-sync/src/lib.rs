//! Live sync. See `docs/sync-protocol.md` for the contract this crate implements.

use std::path::PathBuf;

/// Default loopback port for the browser-extension endpoint.
pub const DEFAULT_PORT: u16 = 47823;

/// Options for [`run`].
#[derive(Debug, Clone)]
pub struct SyncConfig {
    /// `$ATTIC_HOME`: holds `vault.db`, `sync-token` and `sync.log`.
    pub home: PathBuf,
    /// Folder watched for export zips; `None` disables the Downloads watcher.
    pub downloads: Option<PathBuf>,
    /// Agent history folders to watch (normally `attic_import::default_agent_dirs()`).
    pub agent_dirs: Vec<attic_import::Detected>,
    pub port: u16,
}
