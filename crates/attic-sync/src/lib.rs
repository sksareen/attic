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

mod endpoint;
mod log;
mod watch;
mod writer;

pub use log::{log_path, read_tail};

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

/// Quiet period before a changed file is imported, and the window over which
/// a Downloads file's size must stay unchanged.
pub const QUIET: Duration = Duration::from_secs(2);
/// Largest accepted request body.
pub const MAX_BODY: usize = 20 * 1024 * 1024;

#[derive(Debug, thiserror::Error)]
pub enum SyncError {
    #[error("{0}")]
    Io(#[from] std::io::Error),
    #[error("vault: {0}")]
    Store(#[from] attic_store::StoreError),
    #[error("file watcher: {0}")]
    Watch(#[from] notify::Error),
    #[error("{0}")]
    Other(String),
}

pub type Result<T> = std::result::Result<T, SyncError>;

#[derive(Default)]
struct Inner {
    stop: AtomicBool,
    port: Mutex<Option<u16>>,
    cv: Condvar,
}

/// Handle used to stop [`run`] and to learn the port it bound (useful with port 0).
#[derive(Clone, Default)]
pub struct Shutdown(Arc<Inner>);

impl Shutdown {
    pub fn new() -> Shutdown {
        Shutdown::default()
    }
    /// Ask the daemon to stop. Safe to call from any thread or more than once.
    pub fn trigger(&self) {
        self.0.stop.store(true, Ordering::SeqCst);
        self.0.cv.notify_all();
    }
    pub fn is_triggered(&self) -> bool {
        self.0.stop.load(Ordering::SeqCst)
    }
    /// The endpoint's bound port, once [`run`] has started listening.
    pub fn bound_port(&self) -> Option<u16> {
        *self.0.port.lock().unwrap()
    }
    /// Block until the endpoint is listening (or `timeout` passes).
    pub fn wait_for_port(&self, timeout: Duration) -> Option<u16> {
        let end = Instant::now() + timeout;
        let mut g = self.0.port.lock().unwrap();
        while g.is_none() && !self.is_triggered() {
            let left = end.checked_duration_since(Instant::now())?;
            g = self.0.cv.wait_timeout(g, left).unwrap().0;
        }
        *g
    }
    fn set_port(&self, p: u16) {
        *self.0.port.lock().unwrap() = Some(p);
        self.0.cv.notify_all();
    }
    fn sleep(&self, d: Duration) {
        let g = self.0.port.lock().unwrap();
        if !self.is_triggered() {
            let _ = self.0.cv.wait_timeout(g, d);
        }
    }
}

pub fn token_path(home: &Path) -> std::path::PathBuf {
    home.join("sync-token")
}

/// Read the endpoint token, creating it (32 random bytes, hex, mode 0600) on first use.
pub fn load_or_create_token(home: &Path) -> Result<String> {
    use std::io::Write;
    let p = token_path(home);
    std::fs::create_dir_all(home)?;
    if let Ok(t) = std::fs::read_to_string(&p) {
        let t = t.trim().to_string();
        if !t.is_empty() {
            return Ok(t);
        }
    }
    let mut raw = [0u8; 32];
    getrandom::fill(&mut raw).map_err(|e| SyncError::Other(format!("no randomness: {e}")))?;
    let token: String = raw.iter().map(|b| format!("{b:02x}")).collect();
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.mode(0o600);
    }
    let mut f = o.open(&p)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        f.set_permissions(std::fs::Permissions::from_mode(0o600))?;
    }
    writeln!(f, "{token}")?;
    Ok(token)
}

/// How long `attic sync pair` keeps pairing open.
pub const PAIR_WINDOW: Duration = Duration::from_secs(10 * 60);

fn pair_open_path(home: &Path) -> std::path::PathBuf {
    home.join("pair-open")
}

fn paired_path(home: &Path) -> std::path::PathBuf {
    home.join("sync-paired")
}

/// Let a browser extension fetch the token for the next [`PAIR_WINDOW`].
pub fn open_pairing(home: &Path) -> Result<()> {
    std::fs::create_dir_all(home)?;
    std::fs::write(pair_open_path(home), b"")?;
    Ok(())
}

/// True while `pair-open` exists and is younger than [`PAIR_WINDOW`].
pub(crate) fn pairing_open(home: &Path) -> bool {
    std::fs::metadata(pair_open_path(home))
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.elapsed().ok())
        .is_some_and(|age| age < PAIR_WINDOW)
}

pub(crate) fn close_pairing(home: &Path) {
    let _ = std::fs::remove_file(pair_open_path(home));
    let _ = std::fs::write(paired_path(home), b"");
}

pub(crate) enum Job {
    /// A coding-agent folder or one history file.
    Agent(std::path::PathBuf),
    /// A file seen in Downloads.
    Download(std::path::PathBuf),
    /// A conversation posted by the browser extension.
    Extension(
        Box<attic_core::Conversation>,
        mpsc::Sender<std::result::Result<attic_store::IngestStats, String>>,
    ),
}

/// Run the daemon until `shutdown` is triggered. Blocks.
pub fn run(cfg: SyncConfig, shutdown: Shutdown) -> Result<()> {
    std::fs::create_dir_all(&cfg.home)?;
    let token = load_or_create_token(&cfg.home)?;
    // First run: let the extension pair without any copy and paste.
    if !paired_path(&cfg.home).exists() {
        open_pairing(&cfg.home)?;
    }
    let server = tiny_http::Server::http(("127.0.0.1", cfg.port))
        .map_err(|e| SyncError::Other(format!("cannot listen on 127.0.0.1:{}: {e}", cfg.port)))?;
    let port = server.server_addr().to_ip().map(|a| a.port()).unwrap_or(cfg.port);

    let (tx, rx) = mpsc::channel::<Job>();
    let (ready_tx, ready_rx) = mpsc::channel();
    let writer = {
        let home = cfg.home.clone();
        let sd = shutdown.clone();
        std::thread::spawn(move || writer::run(home, rx, ready_tx, sd))
    };
    match ready_rx.recv() {
        Ok(Ok(())) => {}
        Ok(Err(e)) => {
            shutdown.trigger();
            let _ = writer.join();
            return Err(SyncError::Other(e));
        }
        Err(_) => return Err(SyncError::Other("writer thread died".into())),
    }

    let http = {
        let tx = tx.clone();
        let sd = shutdown.clone();
        let home = cfg.home.clone();
        std::thread::spawn(move || endpoint::serve(server, port, token, home, tx, sd))
    };
    // Watchers first, so nothing changes unseen during the initial pass.
    let watcher = match watch::start(&cfg, tx.clone(), shutdown.clone()) {
        Ok(w) => Some(w),
        Err(e) => {
            shutdown.trigger();
            let _ = http.join();
            let _ = writer.join();
            return Err(e);
        }
    };
    for d in &cfg.agent_dirs {
        let _ = tx.send(Job::Agent(d.path.clone()));
    }
    shutdown.set_port(port);
    while !shutdown.is_triggered() {
        shutdown.sleep(Duration::from_millis(200));
    }
    drop(watcher);
    drop(tx);
    let _ = http.join();
    let _ = writer.join();
    Ok(())
}

/// `.jsonl` files under `dir` (bounded depth), appended to `out`.
pub(crate) fn jsonl_files(dir: &Path, out: &mut Vec<std::path::PathBuf>, depth: usize) {
    if depth > 8 {
        return;
    }
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            jsonl_files(&p, out, depth + 1);
        } else if p.extension().is_some_and(|x| x.eq_ignore_ascii_case("jsonl")) {
            out.push(p);
        }
    }
}
