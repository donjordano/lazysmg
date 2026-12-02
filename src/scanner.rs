use std::{
    collections::HashMap,
    error::Error,
    io,
    path::Path,
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};
use jwalk::{Parallelism, WalkDir};
use tokio::sync::mpsc::Sender;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileEntry {
    pub name: String,
    pub path: String,
    pub size: u64,
}

pub type ScanError = Box<dyn Error + Send + 'static>;

/// A finished directory listing, tagged with the mount it was made for so a late
/// result for a device that is no longer selected can be ignored.
pub type ListingMsg = (String, Result<Vec<FileEntry>, ScanError>);

/// Every file under `path`, walked in parallel. Entries that cannot be read are skipped.
pub fn walk_files(path: &str) -> impl Iterator<Item = FileEntry> {
    WalkDir::new(path)
        .parallelism(Parallelism::RayonDefaultPool {
            busy_timeout: Duration::from_millis(100),
        })
        .into_iter()
        .filter_map(|e| e.ok())
        .filter_map(|entry| {
            if !entry.file_type().is_file() {
                return None;
            }
            let size = entry.metadata().ok()?.len();
            let path = entry.path();
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.to_string_lossy().into_owned());
            Some(FileEntry { name, path: path.to_string_lossy().into_owned(), size })
        })
}

/// Recursive scan, files sorted by descending size.
pub fn scan_files(start_path: &str) -> Result<Vec<FileEntry>, ScanError> {
    let mut files: Vec<FileEntry> = walk_files(start_path).collect();
    files.sort_by(|a, b| b.size.cmp(&a.size));
    Ok(files)
}

/// Lists the contents of the directory at `start_path` (non-recursively), sorted by name.
pub fn list_directory(start_path: &str) -> Result<Vec<FileEntry>, ScanError> {
    let mut entries = Vec::new();

    for entry in WalkDir::new(start_path)
        .max_depth(1)
        .parallelism(Parallelism::Serial)
        .into_iter()
        .filter_map(|e| e.ok())
    {
        // Skip the directory itself.
        if entry.path() == Path::new(start_path) {
            continue;
        }

        let metadata = entry.metadata().map_err(|_| {
            Box::new(io::Error::new(
                io::ErrorKind::Other,
                format!("Failed to get metadata for {:?}", entry.path()),
            )) as ScanError
        })?;
        let ft = entry.file_type();
        if ft.is_file() || ft.is_dir() {
            entries.push(FileEntry {
                name: entry
                    .path()
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default(),
                path: entry.path().to_string_lossy().into_owned(),
                size: metadata.len(),
            });
        }
    }

    entries.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(entries)
}

/// Runs a directory listing (or a recursive scan) in the background and sends the result,
/// tagged with `mount`, on `tx`.
pub fn spawn_listing(tx: Sender<ListingMsg>, mount: String, recursive: bool) {
    tokio::spawn(async move {
        let path = mount.clone();
        let result = tokio::task::spawn_blocking(move || {
            if recursive { scan_files(&path) } else { list_directory(&path) }
        })
        .await
        .unwrap_or_else(|e| Err(Box::new(e) as ScanError));
        let _ = tx.send((mount, result)).await;
    });
}

static NEXT_SCAN_ID: AtomicU64 = AtomicU64::new(1);

/// State shared between the UI and one background scan. The scan updates the
/// counters; the UI reads them. Setting `cancel` stops the scan.
#[derive(Debug)]
pub struct ScanShared {
    pub id: u64,
    pub cancel: AtomicBool,
    pub bytes: AtomicU64,
    pub files: AtomicU64,
    pub current: Mutex<Option<String>>,
}

impl ScanShared {
    pub fn new() -> Arc<Self> {
        Arc::new(ScanShared {
            id: NEXT_SCAN_ID.fetch_add(1, Ordering::Relaxed),
            cancel: AtomicBool::new(false),
            bytes: AtomicU64::new(0),
            files: AtomicU64::new(0),
            current: Mutex::new(None),
        })
    }

    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

/// Sent once when a scan finishes. A cancelled scan sends nothing.
#[derive(Debug)]
pub struct ScanComplete {
    pub id: u64,
    pub results: Vec<FileEntry>,
    /// (folder, total size, file count); only set for junk scans.
    pub folders: Option<Vec<(String, u64, usize)>>,
}

/// Scans every path in `paths`, updating `shared` as it goes. Blocking: run it with
/// `spawn_blocking`. Returns `None` if the scan was cancelled.
pub fn scan_paths(paths: &[String], shared: &ScanShared) -> Option<Vec<FileEntry>> {
    let mut files = Vec::new();
    for base in paths {
        for entry in walk_files(base) {
            if shared.cancel.load(Ordering::Relaxed) {
                return None;
            }
            shared.bytes.fetch_add(entry.size, Ordering::Relaxed);
            // Publishing the current path costs a lock and a copy, so only do it now and then.
            if shared.files.fetch_add(1, Ordering::Relaxed) % 64 == 0 {
                if let Ok(mut cur) = shared.current.lock() {
                    *cur = Some(entry.path.clone());
                }
            }
            files.push(entry);
        }
    }
    files.sort_by(|a, b| b.size.cmp(&a.size));
    Some(files)
}

/// Totals per parent folder, largest first.
pub fn folder_totals(files: &[FileEntry]) -> Vec<(String, u64, usize)> {
    let mut map: HashMap<String, (u64, usize)> = HashMap::new();
    for f in files {
        let parent = Path::new(&f.path)
            .parent()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_else(|| f.path.clone());
        let e = map.entry(parent).or_default();
        e.0 += f.size;
        e.1 += 1;
    }
    let mut v: Vec<_> = map.into_iter().map(|(p, (s, c))| (p, s, c)).collect();
    v.sort_by(|a, b| b.1.cmp(&a.1));
    v
}

/// Runs a full or junk scan and sends the result on `tx`. Blocking.
pub fn run_scan(paths: Vec<String>, shared: Arc<ScanShared>, tx: Sender<ScanComplete>, junk: bool) {
    if let Some(results) = scan_paths(&paths, &shared) {
        let folders = junk.then(|| folder_totals(&results));
        // The app may already have quit; nothing to do then.
        let _ = tx.blocking_send(ScanComplete { id: shared.id, results, folders });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folder_totals_groups_by_parent_and_sorts_by_size() {
        let f = |p: &str, s| FileEntry { name: "x".into(), path: p.into(), size: s };
        let t = folder_totals(&[f("/a/1", 5), f("/b/1", 100), f("/a/2", 7)]);
        assert_eq!(t, vec![("/b".into(), 100, 1), ("/a".into(), 12, 2)]);
    }
}
