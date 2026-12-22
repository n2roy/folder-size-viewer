use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, RwLock};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use eframe::egui;
use walkdir::WalkDir;
use walkdir::os::windows::MetadataExt;
use windows_sys::Win32::System::Threading::{
    GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL,
};

use crate::index_store;
use crate::win_util::is_reparse_point;

const FLUSH_BATCH_SIZE: usize = 32;
/// Live partial size updates pushed to the UI while scanning large folders.
const LIVE_UPDATE_INTERVAL: Duration = Duration::from_secs(1);
/// How often the on-disk index file is persisted during an active background scan.
const INDEX_SAVE_INTERVAL: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FolderSizeState {
    Pending,
    Partial(u64),
    Final(u64),
}

/// Session-wide persistent folder size index + single background worker thread.
///
/// - On launch, loads the previous index file from `%LOCALAPPDATA%\ShowFolderSize\index\`
///   so sizes appear instantly, then immediately refreshes the index in the background.
/// - Navigating into subfolders or back to parent folders NEVER restarts or discards the cache.
/// - Only navigating deeper than the cached depth triggers a targeted merge-scan for that subtree.
pub struct FolderScanner {
    initial_root: PathBuf,
    cache_depth: usize,
    cache: Arc<RwLock<HashMap<PathBuf, u64>>>,
    /// Directories whose sizes were finalized during THIS session's refresh scan.
    finalized: Arc<RwLock<HashSet<PathBuf>>>,
    /// Directories loaded from the previous session's disk index (shown smoothly until refreshed).
    seeded: Arc<RwLock<HashSet<PathBuf>>>,
    /// Roots that have been queued/scanned down to `cache_depth` in this session.
    scanned_roots: Vec<(PathBuf, usize)>,
    folders_scanned: Arc<AtomicUsize>,
    bytes_scanned: Arc<AtomicU64>,
    revision: Arc<AtomicU64>,
    finished: Arc<AtomicBool>,
    cancelled: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
    loaded_from_disk: bool,
}

impl FolderScanner {
    pub fn start(initial_root: PathBuf, cache_depth: usize, ctx: egui::Context) -> Self {
        let initial_map = index_store::load_index(&initial_root);
        let loaded_from_disk = !initial_map.is_empty();
        let initial_seeded: HashSet<PathBuf> = initial_map.keys().cloned().collect();

        let cache = Arc::new(RwLock::new(initial_map));
        let finalized = Arc::new(RwLock::new(HashSet::new()));
        let seeded = Arc::new(RwLock::new(initial_seeded));
        let folders_scanned = Arc::new(AtomicUsize::new(0));
        let bytes_scanned = Arc::new(AtomicU64::new(0));
        let revision = Arc::new(AtomicU64::new(if loaded_from_disk { 1 } else { 0 }));
        let finished = Arc::new(AtomicBool::new(false));
        let cancelled = Arc::new(AtomicBool::new(false));

        let mut scanner = Self {
            initial_root: initial_root.clone(),
            cache_depth,
            cache,
            finalized,
            seeded,
            scanned_roots: Vec::new(),
            folders_scanned,
            bytes_scanned,
            revision,
            finished,
            cancelled,
            worker: None,
            loaded_from_disk,
        };

        scanner.spawn_scan(initial_root, cache_depth, ctx);
        scanner
    }

    fn spawn_scan(&mut self, scan_root: PathBuf, depth: usize, ctx: egui::Context) {
        // Cancel any currently running worker before starting a new one.
        self.cancel();
        let _ = self.worker.take();

        let new_cancel = Arc::new(AtomicBool::new(false));
        self.cancelled = Arc::clone(&new_cancel);
        self.finished.store(false, Ordering::Release);
        self.folders_scanned.store(0, Ordering::Relaxed);
        self.bytes_scanned.store(0, Ordering::Relaxed);

        // Remember this root + depth so revisiting any subfolder inside it won't re-scan.
        self.scanned_roots.retain(|(p, _)| p != &scan_root);
        self.scanned_roots.push((scan_root.clone(), depth));

        let index_root = self.initial_root.clone();
        let thread_cache = Arc::clone(&self.cache);
        let thread_finalized = Arc::clone(&self.finalized);
        let thread_seeded = Arc::clone(&self.seeded);
        let thread_folders = Arc::clone(&self.folders_scanned);
        let thread_bytes = Arc::clone(&self.bytes_scanned);
        let thread_revision = Arc::clone(&self.revision);
        let thread_finished = Arc::clone(&self.finished);

        self.worker = thread::Builder::new()
            .name("folder-size-scanner".to_string())
            .spawn(move || {
                // SAFETY: GetCurrentThread returns a pseudo-handle valid for this thread.
                unsafe {
                    SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
                }

                run_scan(
                    &index_root,
                    &scan_root,
                    depth,
                    &thread_cache,
                    &thread_finalized,
                    &thread_seeded,
                    &thread_folders,
                    &thread_bytes,
                    &thread_revision,
                    &thread_finished,
                    &new_cancel,
                    &ctx,
                );
            })
            .ok();

        if self.worker.is_none() {
            self.finished.store(true, Ordering::Release);
        }
    }

    /// Ensures the immediate children of `dir` are covered by at least one scan this session.
    /// Does NOTHING (instant navigation!) if `dir` is already within an already-scanned depth.
    pub fn ensure_children_indexed(&mut self, dir: &Path, ctx: &egui::Context) {
        let already_covered = self.scanned_roots.iter().any(|(root, depth)| {
            if let Ok(rel) = dir.strip_prefix(root) {
                rel.components().count() < *depth
            } else {
                false
            }
        });
        if !already_covered {
            self.spawn_scan(dir.to_path_buf(), self.cache_depth, ctx.clone());
        }
    }

    /// Forces a fresh refresh scan of `dir` with `new_depth`, merging into the existing index
    /// so previously displayed values stay visible seamlessly while refreshing.
    pub fn refresh_from(&mut self, dir: PathBuf, new_depth: usize, ctx: &egui::Context) {
        let depth_changed = new_depth != self.cache_depth;
        self.cache_depth = new_depth;
        if depth_changed {
            self.scanned_roots.clear();
        }
        // Mark current entries under `dir` as seeded (not yet finalized in the new refresh)
        // while keeping their numeric values visible so the table never flashes back to "...".
        if let Ok(mut f_guard) = self.finalized.write()
            && let Ok(mut s_guard) = self.seeded.write()
        {
            let moving: Vec<PathBuf> = f_guard
                .iter()
                .filter(|p| p.starts_with(&dir))
                .cloned()
                .collect();
            for p in moving {
                f_guard.remove(&p);
                s_guard.insert(p);
            }
        }
        self.spawn_scan(dir, new_depth, ctx.clone());
    }

    pub fn loaded_from_disk(&self) -> bool {
        self.loaded_from_disk
    }

    pub fn get_size(&self, path: &Path) -> Option<u64> {
        self.cache.read().ok()?.get(path).copied()
    }

    pub fn get_size_state(&self, path: &Path) -> FolderSizeState {
        let Some(bytes) = self.cache.read().ok().and_then(|g| g.get(path).copied()) else {
            return FolderSizeState::Pending;
        };
        let is_final = self
            .finalized
            .read()
            .ok()
            .is_some_and(|g| g.contains(path))
            || self.is_finished();
        if is_final {
            FolderSizeState::Final(bytes)
        } else {
            let is_seeded = self.seeded.read().ok().is_some_and(|g| g.contains(path));
            if is_seeded {
                // Previous session's cached index value — show cleanly while refresh runs.
                FolderSizeState::Final(bytes)
            } else {
                FolderSizeState::Partial(bytes)
            }
        }
    }

    pub fn folders_scanned(&self) -> usize {
        self.folders_scanned.load(Ordering::Relaxed)
    }

    pub fn bytes_scanned(&self) -> u64 {
        self.bytes_scanned.load(Ordering::Relaxed)
    }

    pub fn revision(&self) -> u64 {
        self.revision.load(Ordering::Relaxed)
    }

    pub fn is_finished(&self) -> bool {
        self.finished.load(Ordering::Acquire)
    }

    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Release);
    }

    /// Saves the current in-memory index to disk immediately (e.g. on exit).
    pub fn persist_now(&self) {
        if let Ok(guard) = self.cache.read()
            && !guard.is_empty()
        {
            index_store::save_index(&self.initial_root, &guard);
        }
    }

    /// Updates cached keys when a file or folder is renamed inside the viewer,
    /// preserving instant subfolder sizes without re-scanning.
    pub fn rename_path(&self, old_path: &Path, new_path: &Path) {
        if let Ok(mut guard) = self.cache.write() {
            let to_update: Vec<(PathBuf, u64)> = guard
                .iter()
                .filter(|(p, _)| p.starts_with(old_path))
                .map(|(p, &size)| (p.clone(), size))
                .collect();

            for (p, size) in to_update {
                guard.remove(&p);
                if let Ok(rel) = p.strip_prefix(old_path) {
                    let updated = if rel.as_os_str().is_empty() {
                        new_path.to_path_buf()
                    } else {
                        new_path.join(rel)
                    };
                    guard.insert(updated, size);
                }
            }
        }

        for set_lock in [&self.finalized, &self.seeded] {
            if let Ok(mut s_guard) = set_lock.write() {
                let to_move: Vec<PathBuf> = s_guard
                    .iter()
                    .filter(|p| p.starts_with(old_path))
                    .cloned()
                    .collect();
                for p in to_move {
                    s_guard.remove(&p);
                    if let Ok(rel) = p.strip_prefix(old_path) {
                        let updated = if rel.as_os_str().is_empty() {
                            new_path.to_path_buf()
                        } else {
                            new_path.join(rel)
                        };
                        s_guard.insert(updated);
                    }
                }
            }
        }
    }

    /// Snapshots cached entries for `target` and its nested subfolders before delete/move.
    pub fn snapshot_subtree(&self, target: &Path) -> Vec<(PathBuf, u64)> {
        let Ok(guard) = self.cache.read() else {
            return Vec::new();
        };
        guard
            .iter()
            .filter(|(p, _)| p.starts_with(target))
            .map(|(p, &s)| (p.clone(), s))
            .collect()
    }

    /// Removes a deleted path (and descendants) from the cache and subtracts its known size
    /// from ancestor folders up to `initial_root`.
    pub fn remove_path_and_subtract(&self, target: &Path, known_bytes: u64) {
        if let Ok(mut guard) = self.cache.write() {
            let removed = guard.get(target).copied().unwrap_or(known_bytes);
            guard.retain(|p, _| !p.starts_with(target));

            let mut cursor = target.parent();
            while let Some(anc) = cursor {
                if let Some(size) = guard.get_mut(anc) {
                    *size = size.saturating_sub(removed);
                }
                if anc == self.initial_root {
                    break;
                }
                cursor = anc.parent();
            }
        }

        for set_lock in [&self.finalized, &self.seeded] {
            if let Ok(mut s_guard) = set_lock.write() {
                s_guard.retain(|p| !p.starts_with(target));
            }
        }
    }

    /// Restores a deleted/moved-back path's cached subtree and adds its size back to ancestors.
    pub fn restore_path_and_add(
        &self,
        target: &Path,
        is_dir: bool,
        known_bytes: u64,
        subtree_cache: Vec<(PathBuf, u64)>,
    ) {
        let mut restored_dirs = Vec::new();
        if let Ok(mut guard) = self.cache.write() {
            if is_dir && target.starts_with(&self.initial_root) {
                if subtree_cache.is_empty() {
                    guard.insert(target.to_path_buf(), known_bytes);
                    restored_dirs.push(target.to_path_buf());
                } else {
                    for (p, s) in subtree_cache {
                        if p.starts_with(&self.initial_root) {
                            guard.insert(p.clone(), s);
                            restored_dirs.push(p);
                        }
                    }
                }
            }

            let mut cursor = target.parent();
            while let Some(anc) = cursor {
                if !anc.starts_with(&self.initial_root) {
                    break;
                }
                if let Some(size) = guard.get_mut(anc) {
                    *size = size.saturating_add(known_bytes);
                }
                if anc == self.initial_root {
                    break;
                }
                cursor = anc.parent();
            }
        }

        if !restored_dirs.is_empty()
            && let Ok(mut f_guard) = self.finalized.write()
        {
            for p in restored_dirs {
                f_guard.insert(p);
            }
        }
    }
}

impl Drop for FolderScanner {
    fn drop(&mut self) {
        self.cancel();
        self.persist_now();
        let _ = self.worker.take();
    }
}

#[allow(clippy::too_many_arguments)]
fn flush_snapshot(
    index_root: &Path,
    cache: &Arc<RwLock<HashMap<PathBuf, u64>>>,
    finalized: &Arc<RwLock<HashSet<PathBuf>>>,
    seeded: &Arc<RwLock<HashSet<PathBuf>>>,
    final_batch: &mut Vec<(PathBuf, u64)>,
    pending: &HashMap<PathBuf, u64>,
    live_dir: Option<(&Path, u64, &[PathBuf])>,
    revision: &Arc<AtomicU64>,
    last_save: &mut Instant,
    force_save: bool,
    ctx: &egui::Context,
) {
    let has_final = !final_batch.is_empty();
    let has_live = !pending.is_empty() || live_dir.is_some();
    if !has_final && !has_live && !force_save {
        return;
    }

    if let Ok(mut guard) = cache.write() {
        // 1. Write finalized folders first.
        if has_final {
            let mut f_guard = finalized.write().ok();
            let mut s_guard = seeded.write().ok();
            for (path, size) in final_batch.drain(..) {
                guard.insert(path.clone(), size);
                if let Some(sg) = s_guard.as_deref_mut() {
                    sg.remove(&path);
                }
                if let Some(fg) = f_guard.as_deref_mut() {
                    fg.insert(path);
                }
            }
        }

        // 2. Write live running totals for still-open folders in `pending`,
        //    removing them from `seeded` so the user sees live blue updates.
        if has_live {
            let mut f_guard = finalized.write().ok();
            let mut s_guard = seeded.write().ok();
            for (path, &size) in pending {
                guard.insert(path.clone(), size);
                if let Some(sg) = s_guard.as_deref_mut() {
                    sg.remove(path);
                }
                if let Some(fg) = f_guard.as_deref_mut() {
                    fg.remove(path);
                }
            }

            if let Some((dir_path, dir_total, ancestors)) = live_dir {
                guard.insert(dir_path.to_path_buf(), dir_total);
                if let Some(sg) = s_guard.as_deref_mut() {
                    sg.remove(dir_path);
                }
                if let Some(fg) = f_guard.as_deref_mut() {
                    fg.remove(dir_path);
                }
                for anc in ancestors {
                    let base = pending.get(anc).copied().unwrap_or(0);
                    guard.insert(anc.clone(), base.saturating_add(dir_total));
                    if let Some(sg) = s_guard.as_deref_mut() {
                        sg.remove(anc);
                    }
                    if let Some(fg) = f_guard.as_deref_mut() {
                        fg.remove(anc);
                    }
                }
            }
        }
    } else {
        final_batch.clear();
    }

    if force_save || last_save.elapsed() >= INDEX_SAVE_INTERVAL {
        if let Ok(guard) = cache.read() {
            index_store::save_index(index_root, &guard);
        }
        *last_save = Instant::now();
    }

    revision.fetch_add(1, Ordering::Relaxed);
    ctx.request_repaint();
}

#[allow(clippy::too_many_arguments)]
fn sum_subtree_bytes(
    index_root: &Path,
    scan_root: &Path,
    dir: &Path,
    cache: &Arc<RwLock<HashMap<PathBuf, u64>>>,
    finalized: &Arc<RwLock<HashSet<PathBuf>>>,
    seeded: &Arc<RwLock<HashSet<PathBuf>>>,
    final_batch: &mut Vec<(PathBuf, u64)>,
    pending: &HashMap<PathBuf, u64>,
    folders_scanned: &Arc<AtomicUsize>,
    bytes_scanned: &Arc<AtomicU64>,
    revision: &Arc<AtomicU64>,
    cancelled: &Arc<AtomicBool>,
    last_flush: &mut Instant,
    last_save: &mut Instant,
    ctx: &egui::Context,
) -> u64 {
    let mut total: u64 = 0;

    let mut ancestors = Vec::new();
    let mut cur = dir.parent();
    while let Some(anc) = cur {
        ancestors.push(anc.to_path_buf());
        if anc == scan_root {
            break;
        }
        cur = anc.parent();
    }

    let walker = WalkDir::new(dir)
        .min_depth(1)
        .follow_links(false)
        .into_iter()
        .filter_entry(|entry| {
            if cancelled.load(Ordering::Relaxed) {
                return false;
            }
            let Ok(meta) = entry.metadata() else {
                return false;
            };
            !(meta.file_type().is_symlink() || is_reparse_point(meta.file_attributes()))
        });

    for item in walker {
        if cancelled.load(Ordering::Relaxed) {
            return total;
        }
        let Ok(entry) = item else {
            continue;
        };
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if meta.file_type().is_symlink() || is_reparse_point(meta.file_attributes()) {
            continue;
        }
        if meta.is_file() {
            let len = meta.len();
            total = total.saturating_add(len);
            bytes_scanned.fetch_add(len, Ordering::Relaxed);
        } else if meta.is_dir() {
            folders_scanned.fetch_add(1, Ordering::Relaxed);
        }

        if last_flush.elapsed() >= LIVE_UPDATE_INTERVAL {
            flush_snapshot(
                index_root,
                cache,
                finalized,
                seeded,
                final_batch,
                pending,
                Some((dir, total, &ancestors)),
                revision,
                last_save,
                false,
                ctx,
            );
            *last_flush = Instant::now();
        }
    }

    total
}

#[allow(clippy::too_many_arguments)]
fn run_scan(
    index_root: &Path,
    scan_root: &Path,
    cache_depth: usize,
    cache: &Arc<RwLock<HashMap<PathBuf, u64>>>,
    finalized: &Arc<RwLock<HashSet<PathBuf>>>,
    seeded: &Arc<RwLock<HashSet<PathBuf>>>,
    folders_scanned: &Arc<AtomicUsize>,
    bytes_scanned: &Arc<AtomicU64>,
    revision: &Arc<AtomicU64>,
    finished: &Arc<AtomicBool>,
    cancelled: &Arc<AtomicBool>,
    ctx: &egui::Context,
) {
    let mut pending: HashMap<PathBuf, u64> = HashMap::new();
    let mut batch: Vec<(PathBuf, u64)> = Vec::with_capacity(FLUSH_BATCH_SIZE);
    let mut last_flush = Instant::now();
    let mut last_save = Instant::now();

    let walker = WalkDir::new(scan_root)
        .max_depth(cache_depth)
        .follow_links(false)
        .contents_first(true)
        .into_iter()
        .filter_entry(|entry| {
            if cancelled.load(Ordering::Relaxed) {
                return false;
            }
            if entry.depth() == 0 {
                return true;
            }
            let Ok(meta) = entry.metadata() else {
                return false;
            };
            if meta.file_type().is_symlink() || is_reparse_point(meta.file_attributes()) {
                return false;
            }
            true
        });

    for item in walker {
        if cancelled.load(Ordering::Relaxed) {
            return;
        }

        let Ok(entry) = item else {
            continue;
        };

        let Ok(meta) = entry.metadata() else {
            continue;
        };

        if entry.depth() > 0
            && (meta.file_type().is_symlink() || is_reparse_point(meta.file_attributes()))
        {
            continue;
        }

        if meta.is_dir() {
            let dir_path = entry.path();
            let total = if entry.depth() == cache_depth {
                sum_subtree_bytes(
                    index_root,
                    scan_root,
                    dir_path,
                    cache,
                    finalized,
                    seeded,
                    &mut batch,
                    &pending,
                    folders_scanned,
                    bytes_scanned,
                    revision,
                    cancelled,
                    &mut last_flush,
                    &mut last_save,
                    ctx,
                )
            } else {
                pending.remove(dir_path).unwrap_or(0)
            };

            if cancelled.load(Ordering::Relaxed) {
                return;
            }

            if entry.depth() > 0
                && let Some(parent) = dir_path.parent()
            {
                let slot = pending.entry(parent.to_path_buf()).or_insert(0);
                *slot = slot.saturating_add(total);
            }

            batch.push((dir_path.to_path_buf(), total));
            folders_scanned.fetch_add(1, Ordering::Relaxed);

            if entry.depth() <= 1
                || batch.len() >= FLUSH_BATCH_SIZE
                || last_flush.elapsed() >= LIVE_UPDATE_INTERVAL
            {
                flush_snapshot(
                    index_root,
                    cache,
                    finalized,
                    seeded,
                    &mut batch,
                    &pending,
                    None,
                    revision,
                    &mut last_save,
                    false,
                    ctx,
                );
                last_flush = Instant::now();
            }
        } else if meta.is_file()
            && let Some(parent) = entry.path().parent()
        {
            let len = meta.len();
            let slot = pending.entry(parent.to_path_buf()).or_insert(0);
            *slot = slot.saturating_add(len);
            bytes_scanned.fetch_add(len, Ordering::Relaxed);

            if last_flush.elapsed() >= LIVE_UPDATE_INTERVAL {
                flush_snapshot(
                    index_root,
                    cache,
                    finalized,
                    seeded,
                    &mut batch,
                    &pending,
                    None,
                    revision,
                    &mut last_save,
                    false,
                    ctx,
                );
                last_flush = Instant::now();
            }
        }
    }

    if !cancelled.load(Ordering::Relaxed) {
        flush_snapshot(
            index_root,
            cache,
            finalized,
            seeded,
            &mut batch,
            &pending,
            None,
            revision,
            &mut last_save,
            true,
            ctx,
        );
        finished.store(true, Ordering::Release);
        revision.fetch_add(1, Ordering::Relaxed);
        ctx.request_repaint();
    }
}
