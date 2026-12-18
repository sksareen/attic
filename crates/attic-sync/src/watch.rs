//! Agent-folder and Downloads watchers with a quiet-period debounce.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

use notify::{EventKind, RecursiveMode, Watcher};

use crate::{Job, Result, Shutdown, SyncConfig, QUIET};

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Agent,
    Download,
}

struct Pending {
    kind: Kind,
    last: Instant,
    size: Option<u64>,
}

struct Roots {
    agent: Vec<PathBuf>,
    downloads: Option<PathBuf>,
}

/// Both the path as given and its canonical form (macOS reports `/private/var/...`).
fn with_canonical(p: &Path) -> Vec<PathBuf> {
    let mut v = vec![p.to_path_buf()];
    if let Ok(c) = p.canonicalize() {
        if c != p {
            v.push(c);
        }
    }
    v
}

impl Roots {
    /// The kind of change and the path to act on (for agent files, the file to re-import).
    fn classify(&self, p: &Path) -> Option<(Kind, PathBuf)> {
        if self.agent.iter().any(|r| p.starts_with(r)) {
            return attic_import::reimport_target(p).map(|t| (Kind::Agent, t));
        }
        let ext = p.extension()?.to_string_lossy().to_ascii_lowercase();
        if (ext == "zip" || ext == "json") && self.downloads.is_some() {
            let parent = p.parent()?;
            let d = self.downloads.as_ref()?;
            let canon = d.canonicalize().ok();
            if parent == d || Some(parent) == canon.as_deref() {
                return Some((Kind::Download, p.to_path_buf()));
            }
        }
        None
    }
}

/// Keeps the OS watcher alive; dropping it stops watching.
pub(crate) struct Handle {
    _watcher: notify::RecommendedWatcher,
}

pub(crate) fn start(cfg: &SyncConfig, jobs: Sender<Job>, shutdown: Shutdown) -> Result<Handle> {
    let (tx, rx) = mpsc::channel();
    let mut watcher = notify::recommended_watcher(move |ev| {
        let _ = tx.send(ev);
    })?;
    let mut roots = Roots {
        agent: Vec::new(),
        downloads: None,
    };
    for d in &cfg.agent_dirs {
        if d.path.is_dir() {
            watcher.watch(&d.path, RecursiveMode::Recursive)?;
            roots.agent.extend(with_canonical(&d.path));
        }
    }
    if let Some(d) = &cfg.downloads {
        if d.is_dir() {
            watcher.watch(d, RecursiveMode::NonRecursive)?;
            roots.downloads = Some(d.clone());
        }
    }
    std::thread::spawn(move || debounce(rx, roots, jobs, shutdown));
    Ok(Handle { _watcher: watcher })
}

fn debounce(
    rx: mpsc::Receiver<notify::Result<notify::Event>>,
    roots: Roots,
    jobs: Sender<Job>,
    shutdown: Shutdown,
) {
    let mut pending: HashMap<PathBuf, Pending> = HashMap::new();
    while !shutdown.is_triggered() {
        match rx.recv_timeout(Duration::from_millis(100)) {
            Ok(Ok(ev)) => {
                if matches!(ev.kind, EventKind::Access(_) | EventKind::Remove(_)) {
                    continue;
                }
                let mut paths = Vec::new();
                for p in ev.paths {
                    // A new folder may already hold files created before it was watched.
                    if p.is_dir() && roots.agent.iter().any(|r| p.starts_with(r)) {
                        crate::jsonl_files(&p, &mut paths, 0);
                    } else {
                        paths.push(p);
                    }
                }
                for p in paths {
                    if let Some((kind, p)) = roots.classify(&p) {
                        let size = std::fs::metadata(&p).ok().map(|m| m.len());
                        pending.insert(
                            p,
                            Pending {
                                kind,
                                last: Instant::now(),
                                size,
                            },
                        );
                    }
                }
            }
            Ok(Err(e)) => eprintln!("attic sync: watcher: {e}"),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
        let due: Vec<PathBuf> = pending
            .iter()
            .filter(|(_, p)| p.last.elapsed() >= QUIET)
            .map(|(k, _)| k.clone())
            .collect();
        for path in due {
            let Some(mut p) = pending.remove(&path) else {
                continue;
            };
            let Ok(meta) = std::fs::metadata(&path) else {
                continue;
            };
            if !meta.is_file() {
                continue;
            }
            if p.kind == Kind::Download && p.size != Some(meta.len()) {
                // Still growing: wait another quiet period.
                p.size = Some(meta.len());
                p.last = Instant::now();
                pending.insert(path, p);
                continue;
            }
            let job = match p.kind {
                Kind::Agent => Job::Agent(path),
                Kind::Download => Job::Download(path),
            };
            if jobs.send(job).is_err() {
                return;
            }
        }
    }
}
