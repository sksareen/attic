//! The one thread that owns the `Store`.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, UNIX_EPOCH};

use attic_core::SourceKind;
use attic_store::{HashEmbedder, Store};

use crate::{log, Job, Shutdown};

pub(crate) fn run(home: PathBuf, rx: Receiver<Job>, ready: Sender<Result<(), String>>, shutdown: Shutdown) {
    let store =
        Store::open(home.join("vault.db")).map(|s| s.with_embedder(Box::new(HashEmbedder::default())));
    let mut store = match store {
        Ok(s) => {
            let _ = ready.send(Ok(()));
            s
        }
        Err(e) => {
            let _ = ready.send(Err(format!("opening vault: {e}")));
            return;
        }
    };
    loop {
        match rx.recv_timeout(Duration::from_millis(100)) {
            Ok(job) => handle(&home, &mut store, job),
            Err(RecvTimeoutError::Timeout) => {
                if shutdown.is_triggered() {
                    break;
                }
            }
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }
}

fn handle(home: &Path, store: &mut Store, job: Job) {
    match job {
        Job::Agent(p) => {
            let mut found = Vec::new();
            if p.is_dir() {
                crate::jsonl_files(&p, &mut found, 0);
            }
            // An empty folder has nothing to import (and is not an error).
            if p.is_file() || !found.is_empty() || attic_import::detect(&p).is_ok() {
                import_path(home, store, "agent", &p, None);
            }
        }
        Job::Download(p) => download(home, store, &p),
        Job::Extension(conv, reply) => {
            let r = store.ingest(&conv).map_err(|e| e.to_string());
            match &r {
                Ok(s) => log::ingest_line(
                    home,
                    "extension",
                    conv.source.as_str(),
                    &conv.external_id,
                    &conv.title,
                    s.conversations_new,
                    s.messages_added,
                ),
                Err(e) => log::error_line(home, "extension", &conv.external_id, e),
            }
            let _ = reply.send(r);
        }
    }
}

/// Import one path; logs the outcome. Returns true if it imported.
fn import_path(home: &Path, store: &mut Store, input: &str, p: &Path, seen: Option<(&str, &str)>) -> bool {
    let shown = p.display().to_string();
    let mut src = match attic_import::open(p) {
        Ok(s) => s,
        Err(e) => {
            log::error_line(home, input, &shown, &e.to_string());
            return false;
        }
    };
    let kind = src.kind();
    match store.ingest_source(src.as_mut()) {
        Ok(s) => {
            if let Some((k, v)) = seen {
                let _ = store.meta_set(k, v);
            }
            if s.conversations_new > 0 || s.messages_added > 0 {
                let name = p.file_name().map(|n| n.to_string_lossy().into_owned());
                log::ingest_line(
                    home,
                    input,
                    kind.as_str(),
                    &shown,
                    name.as_deref().unwrap_or(&shown),
                    s.conversations_new,
                    s.messages_added,
                );
            }
            true
        }
        Err(e) => {
            log::error_line(home, input, &shown, &e.to_string());
            false
        }
    }
}

fn download(home: &Path, store: &mut Store, p: &Path) {
    let Ok(meta) = std::fs::metadata(p) else { return };
    if !meta.is_file() {
        return;
    }
    let mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let key = format!("sync.seen:{}", p.display());
    let val = format!("{}:{}", meta.len(), mtime);
    if store.meta_get(&key).ok().flatten().as_deref() == Some(val.as_str()) {
        return;
    }
    // Unrecognised files are ignored silently.
    let Ok(d) = attic_import::detect(p) else { return };
    if !matches!(
        d.kind,
        SourceKind::Chatgpt | SourceKind::Claude | SourceKind::Gemini
    ) {
        return;
    }
    import_path(home, store, "downloads", p, Some((&key, &val)));
}
