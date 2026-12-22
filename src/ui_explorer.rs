use std::cmp::Ordering;
use std::collections::HashSet;
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};

use eframe::egui::{
    self, Align, Color32, CornerRadius, Margin, Pos2, Rect, RichText, Stroke, Vec2,
};
use egui_extras::{Column, TableBuilder};

use crate::registry;
use crate::scanner::{FolderScanner, FolderSizeState};
use crate::ui_setup::apply_dark_theme;
use crate::win_util::{self, SizeUnit};

// Windows 11 File Explorer dark palette
const BG_TOP_BAR: Color32 = Color32::from_rgb(32, 32, 32);
const BG_COMMAND_BAR: Color32 = Color32::from_rgb(28, 28, 28);
const BG_CONTENT: Color32 = Color32::from_rgb(25, 25, 25);
const BG_STATUS_BAR: Color32 = Color32::from_rgb(32, 32, 32);
const BG_ADDRESS_BAR: Color32 = Color32::from_rgb(43, 43, 43);
const BG_ROW_HOVER: Color32 = Color32::from_rgb(43, 43, 43);
const BG_ROW_SELECTED: Color32 = Color32::from_rgb(46, 58, 72);
const BORDER_SUBTLE: Color32 = Color32::from_rgb(46, 46, 46);
const BORDER_CONTROL: Color32 = Color32::from_rgb(58, 58, 58);
const ACCENT_BLUE: Color32 = Color32::from_rgb(96, 205, 255);
const TEXT_PRIMARY: Color32 = Color32::from_rgb(240, 240, 240);
const TEXT_SECONDARY: Color32 = Color32::from_rgb(176, 176, 176);
const TEXT_MUTED: Color32 = Color32::from_rgb(122, 122, 122);
const TEXT_DANGER: Color32 = Color32::from_rgb(255, 130, 140);
const TEXT_SUCCESS: Color32 = Color32::from_rgb(108, 203, 95);

#[derive(Clone, Copy, PartialEq, Eq)]
enum SortColumn {
    Name,
    Modified,
    Type,
    Size,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SortDirection {
    Asc,
    Desc,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ContextAction {
    Open,
    Cut,
    Copy,
    Paste,
    Rename,
    Delete { permanent: bool },
    Undo,
}

struct DeletedItemUndo {
    path: PathBuf,
    is_dir: bool,
    known_bytes: u64,
    subtree_cache: Vec<(PathBuf, u64)>,
}

struct MovedItemUndo {
    src: PathBuf,
    dst: PathBuf,
    is_dir: bool,
    known_bytes: u64,
    subtree_cache: Vec<(PathBuf, u64)>,
}

enum UndoEntry {
    Rename { old_path: PathBuf, new_path: PathBuf },
    Move { pairs: Vec<MovedItemUndo> },
    Delete { items: Vec<DeletedItemUndo> },
}

impl UndoEntry {
    fn label(&self) -> &'static str {
        match self {
            UndoEntry::Rename { .. } => "Undo Rename",
            UndoEntry::Move { .. } => "Undo Move",
            UndoEntry::Delete { .. } => "Undo Delete",
        }
    }
}

struct DeleteConfirmState {
    paths: Vec<PathBuf>,
    names_preview: Vec<String>,
    total_count: usize,
    permanent: bool,
}

struct RenameState {
    path: PathBuf,
    text: String,
    focus_pending: bool,
    base_char_len: usize,
}

struct DirEntryItem {
    path: PathBuf,
    name: String,
    name_lower: String,
    is_dir: bool,
    is_reparse: bool,
    file_size: u64,
    modified_raw: u64,
    modified_str: String,
    type_label: String,
    type_label_lower: String,
}

pub struct ExplorerApp {
    initial_root: PathBuf,
    egui_ctx: egui::Context,
    max_depth: usize,
    scanner: FolderScanner,
    current_dir: PathBuf,
    history: Vec<PathBuf>,
    entries: Vec<DirEntryItem>,
    dir_count: usize,
    file_count: usize,
    selected_paths: HashSet<PathBuf>,
    selection_anchor: Option<usize>,
    cut_paths: HashSet<PathBuf>,
    undo_stack: Vec<UndoEntry>,
    delete_confirm: Option<DeleteConfirmState>,
    renaming: Option<RenameState>,
    editing_address: bool,
    address_draft: String,
    sort_col: SortColumn,
    sort_dir: SortDirection,
    size_unit: SizeUnit,
    last_seen_revision: u64,
    last_seen_finished: bool,
    title_dirty: bool,
    load_error: Option<String>,
    status_notice: Option<(String, bool)>, // (message, is_error)
}

impl ExplorerApp {
    pub fn new(cc: &eframe::CreationContext<'_>, root: PathBuf) -> Self {
        apply_dark_theme(&cc.egui_ctx);
        let max_depth = registry::load_scan_depth();
        let scanner = FolderScanner::start(root.clone(), max_depth, cc.egui_ctx.clone());

        let mut app = Self {
            initial_root: root.clone(),
            egui_ctx: cc.egui_ctx.clone(),
            max_depth,
            scanner,
            current_dir: root,
            history: Vec::new(),
            entries: Vec::new(),
            dir_count: 0,
            file_count: 0,
            selected_paths: HashSet::new(),
            selection_anchor: None,
            cut_paths: HashSet::new(),
            undo_stack: Vec::new(),
            delete_confirm: None,
            renaming: None,
            editing_address: false,
            address_draft: String::new(),
            sort_col: SortColumn::Name,
            sort_dir: SortDirection::Asc,
            size_unit: SizeUnit::WindowsKb,
            last_seen_revision: 0,
            last_seen_finished: false,
            title_dirty: true,
            load_error: None,
            status_notice: None,
        };
        app.reload_dir();
        app
    }

    fn restart_scan_for_current_dir(&mut self) {
        self.scanner
            .refresh_from(self.current_dir.clone(), self.max_depth, &self.egui_ctx);
        self.last_seen_revision = 0;
        self.last_seen_finished = false;
    }

    fn ensure_scan_covers_current_dir(&mut self) {
        self.scanner
            .ensure_children_indexed(&self.current_dir, &self.egui_ctx);
    }

    fn navigate_to(&mut self, target: PathBuf, push_history: bool) {
        if target == self.current_dir {
            return;
        }
        if push_history {
            self.history.push(self.current_dir.clone());
        }
        self.current_dir = target;
        self.selected_paths.clear();
        self.selection_anchor = None;
        self.renaming = None;
        self.editing_address = false;
        self.title_dirty = true;
        self.status_notice = None;
        self.reload_dir();
        self.ensure_scan_covers_current_dir();
    }

    fn go_back(&mut self) {
        if let Some(prev) = self.history.pop() {
            self.current_dir = prev;
            self.selected_paths.clear();
            self.selection_anchor = None;
            self.renaming = None;
            self.editing_address = false;
            self.title_dirty = true;
            self.status_notice = None;
            self.reload_dir();
            self.ensure_scan_covers_current_dir();
        }
    }

    fn go_up(&mut self) {
        if self.current_dir == self.initial_root {
            return;
        }
        if let Some(parent) = self.current_dir.parent() {
            let parent_buf = parent.to_path_buf();
            // Clamp navigation to the initially opened folder.
            if parent_buf.starts_with(&self.initial_root) {
                self.navigate_to(parent_buf, true);
            } else {
                self.navigate_to(self.initial_root.clone(), true);
            }
        }
    }

    fn reload_dir(&mut self) {
        self.entries.clear();
        self.dir_count = 0;
        self.file_count = 0;
        self.load_error = None;

        let read = match std::fs::read_dir(&self.current_dir) {
            Ok(rd) => rd,
            Err(e) => {
                self.load_error = Some(format!("Cannot open folder: {e}"));
                return;
            }
        };

        for item in read.flatten() {
            let path = item.path();
            let name = item.file_name().to_string_lossy().into_owned();
            let name_lower = name.to_lowercase();

            let Ok(meta) = std::fs::symlink_metadata(&path) else {
                continue;
            };

            let is_dir = meta.is_dir();
            let is_reparse =
                meta.file_type().is_symlink() || win_util::is_reparse_point(meta.file_attributes());
            let file_size = if is_dir { 0 } else { meta.len() };
            let modified_raw = meta.last_write_time();
            let modified_str = win_util::format_filetime(modified_raw);

            let type_label = if is_dir {
                "File folder".to_string()
            } else {
                match path.extension().and_then(|e| e.to_str()) {
                    Some(ext) if !ext.is_empty() => format!("{} File", ext.to_ascii_uppercase()),
                    _ => "File".to_string(),
                }
            };
            let type_label_lower = type_label.to_lowercase();

            if is_dir {
                self.dir_count += 1;
            } else {
                self.file_count += 1;
            }

            self.entries.push(DirEntryItem {
                path,
                name,
                name_lower,
                is_dir,
                is_reparse,
                file_size,
                modified_raw,
                modified_str,
                type_label,
                type_label_lower,
            });
        }

        // Remove any selected paths that no longer exist in this folder.
        let existing: HashSet<&Path> = self.entries.iter().map(|e| e.path.as_path()).collect();
        self.selected_paths.retain(|p| existing.contains(p.as_path()));
        if self.selected_paths.is_empty() {
            self.selection_anchor = None;
        }

        self.sort_entries();
    }

    fn sort_entries(&mut self) {
        let sort_col = self.sort_col;
        let sort_dir = self.sort_dir;
        let scanner = &self.scanner;

        self.entries.sort_by(|a, b| {
            // Keep folders grouped above files regardless of sort column or direction.
            match (a.is_dir, b.is_dir) {
                (true, false) => return Ordering::Less,
                (false, true) => return Ordering::Greater,
                _ => {}
            }

            let ord = match sort_col {
                SortColumn::Name => a.name_lower.cmp(&b.name_lower),
                SortColumn::Modified => a
                    .modified_raw
                    .cmp(&b.modified_raw)
                    .then_with(|| a.name_lower.cmp(&b.name_lower)),
                SortColumn::Type => a
                    .type_label_lower
                    .cmp(&b.type_label_lower)
                    .then_with(|| a.name_lower.cmp(&b.name_lower)),
                SortColumn::Size => {
                    let sa = if a.is_dir {
                        if a.is_reparse {
                            None
                        } else {
                            scanner.get_size(&a.path)
                        }
                    } else {
                        Some(a.file_size)
                    };
                    let sb = if b.is_dir {
                        if b.is_reparse {
                            None
                        } else {
                            scanner.get_size(&b.path)
                        }
                    } else {
                        Some(b.file_size)
                    };
                    match (sa, sb) {
                        (Some(va), Some(vb)) => va.cmp(&vb),
                        (Some(_), None) => return Ordering::Less,
                        (None, Some(_)) => return Ordering::Greater,
                        (None, None) => return a.name_lower.cmp(&b.name_lower),
                    }
                    .then_with(|| a.name_lower.cmp(&b.name_lower))
                }
            };

            match sort_dir {
                SortDirection::Asc => ord,
                SortDirection::Desc => ord.reverse(),
            }
        });
    }

    fn toggle_sort(&mut self, col: SortColumn) {
        if self.sort_col == col {
            self.sort_dir = match self.sort_dir {
                SortDirection::Asc => SortDirection::Desc,
                SortDirection::Desc => SortDirection::Asc,
            };
        } else {
            self.sort_col = col;
            self.sort_dir = match col {
                SortColumn::Size | SortColumn::Modified => SortDirection::Desc,
                SortColumn::Name | SortColumn::Type => SortDirection::Asc,
            };
        }
        self.sort_entries();
    }

    fn selected_items_ordered(&self) -> Vec<PathBuf> {
        self.entries
            .iter()
            .filter(|e| self.selected_paths.contains(&e.path))
            .map(|e| e.path.clone())
            .collect()
    }

    fn selected_total_size(&self) -> (Option<u64>, bool) {
        let mut total = 0u64;
        let mut any_pending = false;
        for e in &self.entries {
            if !self.selected_paths.contains(&e.path) {
                continue;
            }
            if e.is_dir {
                if !e.is_reparse {
                    if let Some(sz) = self.scanner.get_size(&e.path) {
                        total = total.saturating_add(sz);
                    } else if !self.scanner.is_finished() {
                        any_pending = true;
                    }
                }
            } else {
                total = total.saturating_add(e.file_size);
            }
        }
        (Some(total), any_pending)
    }

    fn handle_row_click(&mut self, idx: usize, modifiers: egui::Modifiers) {
        let path = self.entries[idx].path.clone();
        if modifiers.shift {
            let anchor = self.selection_anchor.unwrap_or(idx).min(self.entries.len() - 1);
            let (start, end) = if anchor <= idx {
                (anchor, idx)
            } else {
                (idx, anchor)
            };
            if !modifiers.ctrl && !modifiers.command {
                self.selected_paths.clear();
            }
            for item in &self.entries[start..=end] {
                self.selected_paths.insert(item.path.clone());
            }
        } else if modifiers.ctrl || modifiers.command {
            if !self.selected_paths.remove(&path) {
                self.selected_paths.insert(path);
            }
            self.selection_anchor = Some(idx);
        } else {
            self.selected_paths.clear();
            self.selected_paths.insert(path);
            self.selection_anchor = Some(idx);
        }
    }

    fn ensure_right_click_selection(&mut self, idx: usize) {
        let path = self.entries[idx].path.clone();
        if !self.selected_paths.contains(&path) {
            self.selected_paths.clear();
            self.selected_paths.insert(path);
            self.selection_anchor = Some(idx);
        }
    }

    fn begin_rename(&mut self) {
        if self.selected_paths.len() != 1 {
            return;
        }
        let Some(target) = self.selected_paths.iter().next().cloned() else {
            return;
        };
        let Some(item) = self.entries.iter().find(|e| e.path == target) else {
            return;
        };
        let base_char_len = if !item.is_dir {
            match item.name.rfind('.') {
                Some(pos) if pos > 0 => item.name[..pos].chars().count(),
                _ => item.name.chars().count(),
            }
        } else {
            item.name.chars().count()
        };
        self.renaming = Some(RenameState {
            path: item.path.clone(),
            text: item.name.clone(),
            focus_pending: true,
            base_char_len,
        });
    }

    fn commit_rename(&mut self) {
        let Some(state) = self.renaming.take() else {
            return;
        };
        match win_util::rename_entry(&state.path, &state.text) {
            Ok(new_path) => {
                if new_path != state.path {
                    self.scanner.rename_path(&state.path, &new_path);
                    self.undo_stack.push(UndoEntry::Rename {
                        old_path: state.path.clone(),
                        new_path: new_path.clone(),
                    });
                    self.cut_paths.remove(&state.path);
                    self.selected_paths.clear();
                    self.selected_paths.insert(new_path);
                    self.reload_dir();
                    self.status_notice = None;
                }
            }
            Err(e) => {
                self.status_notice = Some((e, true));
            }
        }
    }

    fn perform_cut(&mut self) {
        let paths = self.selected_items_ordered();
        if paths.is_empty() {
            return;
        }
        match win_util::set_clipboard_files(&paths, true) {
            Ok(()) => {
                let count = paths.len();
                self.cut_paths = paths.into_iter().collect();
                let label = if count == 1 {
                    "Cut 1 item to clipboard".to_string()
                } else {
                    format!("Cut {count} items to clipboard")
                };
                self.status_notice = Some((label, false));
            }
            Err(e) => self.status_notice = Some((e, true)),
        }
    }

    fn perform_copy(&mut self) {
        let paths = self.selected_items_ordered();
        if paths.is_empty() {
            return;
        }
        match win_util::set_clipboard_files(&paths, false) {
            Ok(()) => {
                let count = paths.len();
                self.cut_paths.clear();
                let label = if count == 1 {
                    "Copied 1 item to clipboard".to_string()
                } else {
                    format!("Copied {count} items to clipboard")
                };
                self.status_notice = Some((label, false));
            }
            Err(e) => self.status_notice = Some((e, true)),
        }
    }

    fn perform_paste(&mut self) {
        let Some((sources, is_move)) = win_util::read_clipboard_files() else {
            return;
        };
        if sources.is_empty() {
            return;
        }

        // Snapshot metadata/subtree caches for any sources inside the scanned root before transferring.
        let mut snapshots: Vec<(PathBuf, bool, u64, Vec<(PathBuf, u64)>)> =
            Vec::with_capacity(sources.len());
        for src in &sources {
            let is_dir = src.is_dir();
            let known_bytes = if is_dir {
                self.scanner.get_size(src).unwrap_or(0)
            } else {
                std::fs::symlink_metadata(src).map(|m| m.len()).unwrap_or(0)
            };
            let subtree = if is_dir && src.starts_with(&self.initial_root) {
                self.scanner.snapshot_subtree(src)
            } else {
                Vec::new()
            };
            snapshots.push((src.clone(), is_dir, known_bytes, subtree));
        }

        let dest = self.current_dir.clone();
        match win_util::transfer_paths(&sources, &dest, is_move) {
            Ok(pairs) => {
                if pairs.is_empty() {
                    return;
                }
                let mut undo_pairs = Vec::new();
                self.selected_paths.clear();
                for (src, dst) in pairs {
                    let snap = snapshots.iter().find(|(p, _, _, _)| p == &src);
                    let (is_dir, known_bytes, subtree) = snap
                        .map(|(_, d, b, s)| (*d, *b, s.clone()))
                        .unwrap_or_else(|| (dst.is_dir(), 0, Vec::new()));

                    if is_move {
                        self.scanner.remove_path_and_subtract(&src, known_bytes);
                        self.scanner
                            .restore_path_and_add(&dst, is_dir, known_bytes, subtree.clone());
                        undo_pairs.push(MovedItemUndo {
                            src,
                            dst: dst.clone(),
                            is_dir,
                            known_bytes,
                            subtree_cache: subtree,
                        });
                    } else {
                        self.scanner
                            .restore_path_and_add(&dst, is_dir, known_bytes, Vec::new());
                    }
                    self.selected_paths.insert(dst);
                }

                if is_move {
                    self.cut_paths.clear();
                    let count = undo_pairs.len();
                    self.undo_stack.push(UndoEntry::Move { pairs: undo_pairs });
                    self.status_notice = Some((
                        if count == 1 {
                            "Moved 1 item".to_string()
                        } else {
                            format!("Moved {count} items")
                        },
                        false,
                    ));
                } else {
                    self.status_notice = Some(("Pasted copied item(s)".to_string(), false));
                }
                self.reload_dir();
            }
            Err(e) => {
                self.status_notice = Some((e, true));
            }
        }
    }

    fn request_delete(&mut self, permanent: bool) {
        let paths = self.selected_items_ordered();
        if paths.is_empty() {
            return;
        }
        let total_count = paths.len();
        let names_preview: Vec<String> = paths
            .iter()
            .take(5)
            .map(|p| {
                p.file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| p.display().to_string())
            })
            .collect();
        self.delete_confirm = Some(DeleteConfirmState {
            paths,
            names_preview,
            total_count,
            permanent,
        });
    }

    fn execute_delete(&mut self, paths: Vec<PathBuf>, permanent: bool) {
        if paths.is_empty() {
            return;
        }

        // Capture known sizes & subtree cache before invoking Shell delete so Undo restores everything cleanly.
        let snapshots: Vec<DeletedItemUndo> = paths
            .iter()
            .map(|p| {
                let (is_dir, sz) = self
                    .entries
                    .iter()
                    .find(|e| &e.path == p)
                    .map(|e| {
                        let bytes = if e.is_dir {
                            self.scanner.get_size(p).unwrap_or(0)
                        } else {
                            e.file_size
                        };
                        (e.is_dir, bytes)
                    })
                    .unwrap_or((p.is_dir(), 0));
                let subtree_cache = if is_dir {
                    self.scanner.snapshot_subtree(p)
                } else {
                    Vec::new()
                };
                DeletedItemUndo {
                    path: p.clone(),
                    is_dir,
                    known_bytes: sz,
                    subtree_cache,
                }
            })
            .collect();

        match win_util::delete_paths(&paths, permanent) {
            Ok(true) => {
                for item in &snapshots {
                    self.scanner
                        .remove_path_and_subtract(&item.path, item.known_bytes);
                    self.cut_paths.remove(&item.path);
                }
                if !permanent {
                    self.undo_stack.push(UndoEntry::Delete { items: snapshots });
                    self.status_notice = Some(("Moved to Recycle Bin".to_string(), false));
                } else {
                    self.status_notice = Some(("Permanently deleted".to_string(), false));
                }
                self.selected_paths.clear();
                self.selection_anchor = None;
                self.reload_dir();
            }
            Ok(false) => {
                // User cancelled Windows warning dialog.
            }
            Err(e) => {
                self.status_notice = Some((e, true));
            }
        }
    }

    fn perform_undo(&mut self) {
        let Some(entry) = self.undo_stack.pop() else {
            return;
        };

        match entry {
            UndoEntry::Rename { old_path, new_path } => {
                match std::fs::rename(&new_path, &old_path) {
                    Ok(()) => {
                        self.scanner.rename_path(&new_path, &old_path);
                        self.selected_paths.clear();
                        self.selected_paths.insert(old_path);
                        self.reload_dir();
                        self.status_notice = Some(("Undid rename".to_string(), false));
                    }
                    Err(e) => {
                        self.status_notice = Some((format!("Undo rename failed: {e}"), true));
                    }
                }
            }
            UndoEntry::Move { pairs } => {
                let mut undone = 0usize;
                let mut last_err: Option<String> = None;
                self.selected_paths.clear();
                for pair in pairs.into_iter().rev() {
                    match win_util::move_back(&pair.dst, &pair.src) {
                        Ok(()) => {
                            self.scanner
                                .remove_path_and_subtract(&pair.dst, pair.known_bytes);
                            self.scanner.restore_path_and_add(
                                &pair.src,
                                pair.is_dir,
                                pair.known_bytes,
                                pair.subtree_cache,
                            );
                            if pair.src.parent() == Some(self.current_dir.as_path()) {
                                self.selected_paths.insert(pair.src);
                            }
                            undone += 1;
                        }
                        Err(e) => last_err = Some(e),
                    }
                }
                self.reload_dir();
                if let Some(err) = last_err {
                    self.status_notice = Some((err, true));
                } else {
                    self.status_notice = Some((
                        if undone == 1 {
                            "Undid move (1 item)".to_string()
                        } else {
                            format!("Undid move ({undone} items)")
                        },
                        false,
                    ));
                }
            }
            UndoEntry::Delete { items } => {
                let mut restored = 0usize;
                let mut last_err: Option<String> = None;
                self.selected_paths.clear();
                for item in items.into_iter().rev() {
                    match win_util::restore_from_recycle_bin(&item.path) {
                        Ok(()) => {
                            self.scanner.restore_path_and_add(
                                &item.path,
                                item.is_dir,
                                item.known_bytes,
                                item.subtree_cache,
                            );
                            if item.path.parent() == Some(self.current_dir.as_path()) {
                                self.selected_paths.insert(item.path);
                            }
                            restored += 1;
                        }
                        Err(e) => last_err = Some(e),
                    }
                }
                self.reload_dir();
                if let Some(err) = last_err {
                    self.status_notice = Some((err, true));
                } else {
                    self.status_notice = Some((
                        if restored == 1 {
                            "Restored 1 item from Recycle Bin".to_string()
                        } else {
                            format!("Restored {restored} items from Recycle Bin")
                        },
                        false,
                    ));
                }
            }
        }
    }

    fn execute_action(&mut self, action: ContextAction) {
        match action {
            ContextAction::Open => {
                if self.selected_paths.len() == 1
                    && let Some(target) = self.selected_paths.iter().next().cloned()
                    && let Some(item) = self.entries.iter().find(|e| e.path == target)
                {
                    let is_dir = item.is_dir;
                    self.activate_path(target, is_dir);
                }
            }
            ContextAction::Cut => self.perform_cut(),
            ContextAction::Copy => self.perform_copy(),
            ContextAction::Paste => self.perform_paste(),
            ContextAction::Rename => self.begin_rename(),
            ContextAction::Delete { permanent } => self.request_delete(permanent),
            ContextAction::Undo => self.perform_undo(),
        }
    }

    fn activate_path(&mut self, path: PathBuf, is_dir: bool) {
        if is_dir {
            self.navigate_to(path, true);
        } else if let Err(e) = win_util::open_with_shell(&path) {
            self.status_notice = Some((e, true));
        } else {
            self.status_notice = None;
        }
    }

    fn handle_shortcuts(&mut self, ctx: &egui::Context) {
        // Don't hijack typing keys while renaming, editing the address bar, or confirming delete.
        if self.renaming.is_some()
            || self.editing_address
            || self.delete_confirm.is_some()
            || ctx.egui_wants_keyboard_input()
        {
            return;
        }

        let (back, up, refresh, open_selected, select_all, cut, copy, paste, undo, rename, delete, esc) =
            ctx.input(|i| {
                let ctrl = i.modifiers.ctrl || i.modifiers.command;
                let back = i.key_pressed(egui::Key::Backspace)
                    || (i.modifiers.alt && i.key_pressed(egui::Key::ArrowLeft));
                let up = i.modifiers.alt && i.key_pressed(egui::Key::ArrowUp);
                let refresh = i.key_pressed(egui::Key::F5);
                let open_selected = i.key_pressed(egui::Key::Enter);
                let select_all = ctrl && i.key_pressed(egui::Key::A);
                let mut cut = ctrl && i.key_pressed(egui::Key::X);
                let mut copy = ctrl && i.key_pressed(egui::Key::C);
                let mut paste = ctrl && i.key_pressed(egui::Key::V);
                let undo = ctrl && i.key_pressed(egui::Key::Z);
                let rename = i.key_pressed(egui::Key::F2);
                let mut delete = if i.key_pressed(egui::Key::Delete) {
                    Some(i.modifiers.shift)
                } else {
                    None
                };
                for ev in &i.events {
                    match ev {
                        // On Windows, egui-winit translates Shift+Delete into Event::Cut
                        // and suppresses Key::Delete; distinguish via `shift && !ctrl`.
                        egui::Event::Cut => {
                            if i.modifiers.shift && !ctrl {
                                delete = Some(true);
                            } else {
                                cut = true;
                            }
                        }
                        egui::Event::Copy => copy = true,
                        egui::Event::Paste(_) => paste = true,
                        _ => {}
                    }
                }
                let esc = i.key_pressed(egui::Key::Escape);
                (
                    back,
                    up,
                    refresh,
                    open_selected,
                    select_all,
                    cut,
                    copy,
                    paste,
                    undo,
                    rename,
                    delete,
                    esc,
                )
            });

        if esc {
            self.selected_paths.clear();
            self.selection_anchor = None;
            self.cut_paths.clear();
        } else if undo {
            self.perform_undo();
        } else if select_all {
            self.selected_paths = self.entries.iter().map(|e| e.path.clone()).collect();
            self.selection_anchor = (!self.entries.is_empty()).then_some(0);
        } else if cut {
            self.perform_cut();
        } else if copy {
            self.perform_copy();
        } else if paste {
            self.perform_paste();
        } else if rename {
            self.begin_rename();
        } else if let Some(permanent) = delete {
            self.request_delete(permanent);
        } else if back {
            self.go_back();
        } else if up {
            self.go_up();
        } else if refresh {
            self.reload_dir();
            self.restart_scan_for_current_dir();
        } else if open_selected && self.selected_paths.len() == 1 {
            if let Some(selected) = self.selected_paths.iter().next().cloned()
                && let Some(item) = self.entries.iter().find(|e| e.path == selected)
            {
                let is_dir = item.is_dir;
                self.activate_path(selected, is_dir);
            }
        }
    }

    fn breadcrumb_segments(&self) -> Vec<(String, PathBuf)> {
        let root = &self.initial_root;
        let root_label = root
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| root.to_string_lossy().into_owned());

        let mut segments = vec![(root_label, root.to_path_buf())];
        if let Ok(rel) = self.current_dir.strip_prefix(root) {
            let mut acc = root.to_path_buf();
            for comp in rel.components() {
                acc.push(comp.as_os_str());
                segments.push((comp.as_os_str().to_string_lossy().into_owned(), acc.clone()));
            }
        }
        segments
    }
}

impl eframe::App for ExplorerApp {
    fn on_exit(&mut self) {
        self.scanner.cancel();
        self.scanner.persist_now();
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.handle_shortcuts(&ctx);

        let folders_scanned = self.scanner.folders_scanned();
        let bytes_scanned = self.scanner.bytes_scanned();
        let revision = self.scanner.revision();
        let finished = self.scanner.is_finished();
        let cache_changed =
            revision != self.last_seen_revision || finished != self.last_seen_finished;

        if cache_changed {
            self.last_seen_revision = revision;
            self.last_seen_finished = finished;
            if self.sort_col == SortColumn::Size {
                self.sort_entries();
            }
        }

        if self.title_dirty {
            self.title_dirty = false;
            let title = self
                .current_dir
                .file_name()
                .map(|n| format!("{} — Show Folder Size", n.to_string_lossy()))
                .unwrap_or_else(|| format!("{} — Show Folder Size", self.current_dir.display()));
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title));
        }

        let mut pending_activate: Option<(PathBuf, bool)> = None;
        let mut pending_action: Option<ContextAction> = None;
        let mut pending_nav: Option<PathBuf> = None;
        let mut commit_rename_now = false;
        let mut cancel_rename_now = false;

        let can_go_back = !self.history.is_empty();
        let can_go_up = self.current_dir != self.initial_root;
        let sel_count = self.selected_paths.len();
        let has_selection = sel_count > 0;
        let can_rename = sel_count == 1;
        let can_paste = win_util::has_clipboard_files();
        let can_undo = !self.undo_stack.is_empty();
        let undo_tip = self
            .undo_stack
            .last()
            .map(|e| format!("{} (Ctrl+Z)", e.label()))
            .unwrap_or_else(|| "Undo (Ctrl+Z) — nothing to undo".to_string());
        let shift_held = ctx.input(|i| i.modifiers.shift);

        // 1. Navigation & Address Bar (Windows 11 style top strip)
        let nav_frame = egui::Frame::new()
            .fill(BG_TOP_BAR)
            .stroke(Stroke::new(1.0, BORDER_SUBTLE))
            .inner_margin(Margin::symmetric(10, 7));

        egui::Panel::top("nav_bar")
            .frame(nav_frame)
            .show_separator_line(false)
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(4.0, 0.0);

                    if icon_nav_button(ui, can_go_back, "Back (Backspace / Alt+Left)", paint_back_arrow)
                        .clicked()
                    {
                        self.go_back();
                    }
                    if icon_nav_button(
                        ui,
                        can_go_up,
                        "Up one level (clamped to scanned root)",
                        paint_up_arrow,
                    )
                    .clicked()
                    {
                        self.go_up();
                    }
                    if icon_nav_button(ui, true, "Refresh (F5)", paint_refresh_icon).clicked() {
                        self.reload_dir();
                        self.restart_scan_for_current_dir();
                    }

                    ui.add_space(4.0);

                    // Address bar pill
                    let status_reserve = if finished { 72.0 } else { 268.0 };
                    let addr_w = (ui.available_width() - status_reserve - 8.0).max(160.0);

                    let addr_frame = egui::Frame::new()
                        .fill(BG_ADDRESS_BAR)
                        .stroke(Stroke::new(1.0, BORDER_CONTROL))
                        .corner_radius(CornerRadius::same(5))
                        .inner_margin(Margin::symmetric(8, 3));

                    addr_frame.show(ui, |ui| {
                        ui.set_width(addr_w - 16.0);
                        ui.set_height(22.0);
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing = Vec2::new(2.0, 0.0);

                            let (f_rect, _) =
                                ui.allocate_exact_size(Vec2::new(16.0, 14.0), egui::Sense::hover());
                            paint_folder_icon(ui.painter(), f_rect, false, false);
                            ui.add_space(4.0);

                            if self.editing_address {
                                let resp = ui.add_sized(
                                    Vec2::new((ui.available_width() - 4.0).max(80.0), 20.0),
                                    egui::TextEdit::singleline(&mut self.address_draft)
                                        .frame(egui::Frame::NONE)
                                        .font(egui::FontId::proportional(12.5)),
                                );
                                if resp.lost_focus()
                                    || ui.input(|i| i.key_pressed(egui::Key::Escape))
                                {
                                    self.editing_address = false;
                                }
                            } else {
                                let segments = self.breadcrumb_segments();
                                let last_idx = segments.len().saturating_sub(1);
                                for (i, (label, path)) in segments.into_iter().enumerate() {
                                    let is_last = i == last_idx;
                                    let btn_resp = ui.add(
                                        egui::Button::new(
                                            RichText::new(label).size(12.5).color(if is_last {
                                                TEXT_PRIMARY
                                            } else {
                                                TEXT_SECONDARY
                                            }),
                                        )
                                        .fill(Color32::TRANSPARENT)
                                        .stroke(Stroke::NONE)
                                        .corner_radius(CornerRadius::same(3))
                                        .small(),
                                    );
                                    if btn_resp.clicked() && !is_last {
                                        pending_nav = Some(path);
                                    }
                                    if !is_last {
                                        let (c_rect, _) = ui.allocate_exact_size(
                                            Vec2::new(10.0, 14.0),
                                            egui::Sense::hover(),
                                        );
                                        paint_chevron_right(ui.painter(), c_rect.center());
                                    }
                                }

                                // Clicking remaining blank space in address bar toggles copyable full path.
                                let rem_w = ui.available_width().max(0.0);
                                if rem_w > 12.0 {
                                    let (_, blank_resp) = ui.allocate_exact_size(
                                        Vec2::new(rem_w, 20.0),
                                        egui::Sense::click(),
                                    );
                                    if blank_resp.on_hover_text("Click to view/copy full path").clicked()
                                    {
                                        self.address_draft =
                                            self.current_dir.to_string_lossy().into_owned();
                                        self.editing_address = true;
                                    }
                                }
                            }
                        });
                    });

                    // Subtle status indicator on right
                    ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                        if finished {
                            ui.label(RichText::new("Ready").size(12.0).color(TEXT_SUCCESS));
                            let (dot, _) =
                                ui.allocate_exact_size(Vec2::splat(8.0), egui::Sense::hover());
                            ui.painter().circle_filled(dot.center(), 3.5, TEXT_SUCCESS);
                        } else {
                            let label = if self.scanner.loaded_from_disk() {
                                format!(
                                    "Updating index... ({} • {})",
                                    win_util::format_with_commas(folders_scanned as u64),
                                    win_util::format_size(bytes_scanned, SizeUnit::Auto),
                                )
                            } else {
                                format!(
                                    "Indexing... ({} • {})",
                                    win_util::format_with_commas(folders_scanned as u64),
                                    win_util::format_size(bytes_scanned, SizeUnit::Auto),
                                )
                            };
                            ui.label(RichText::new(label).size(11.5).color(TEXT_SECONDARY));
                            ui.spinner();
                        }
                    });
                });
            });

        // 2. Command Bar (Windows 11 File Explorer action bar)
        let cmd_frame = egui::Frame::new()
            .fill(BG_COMMAND_BAR)
            .stroke(Stroke::new(1.0, BORDER_SUBTLE))
            .inner_margin(Margin::symmetric(10, 5));

        egui::Panel::top("command_bar")
            .frame(cmd_frame)
            .show_separator_line(false)
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(4.0, 0.0);

                    if cmd_action_button(ui, "Cut", has_selection, "Cut (Ctrl+X)", paint_cut_icon)
                        .clicked()
                    {
                        pending_action = Some(ContextAction::Cut);
                    }
                    if cmd_action_button(
                        ui,
                        "Copy",
                        has_selection,
                        "Copy (Ctrl+C)",
                        paint_copy_icon,
                    )
                    .clicked()
                    {
                        pending_action = Some(ContextAction::Copy);
                    }
                    if cmd_action_button(
                        ui,
                        "Paste",
                        can_paste,
                        "Paste (Ctrl+V)",
                        paint_paste_icon,
                    )
                    .clicked()
                    {
                        pending_action = Some(ContextAction::Paste);
                    }
                    let rename_tip = if sel_count > 1 {
                        "Rename is disabled when multiple items are selected"
                    } else {
                        "Rename (F2)"
                    };
                    if cmd_action_button(ui, "Rename", can_rename, rename_tip, paint_rename_icon)
                        .clicked()
                    {
                        pending_action = Some(ContextAction::Rename);
                    }
                    if cmd_action_button(
                        ui,
                        "Delete",
                        has_selection,
                        "Move to Recycle Bin (Del)  •  Shift+Del permanently deletes",
                        paint_delete_icon,
                    )
                    .clicked()
                    {
                        pending_action = Some(ContextAction::Delete {
                            permanent: shift_held,
                        });
                    }

                    ui.add_space(4.0);
                    ui.separator();
                    ui.add_space(4.0);

                    if cmd_action_button(ui, "Undo", can_undo, &undo_tip, paint_undo_icon).clicked()
                    {
                        pending_action = Some(ContextAction::Undo);
                    }

                    ui.add_space(6.0);
                    ui.separator();
                    ui.add_space(6.0);

                    if ui
                        .add(
                            egui::Button::new(
                                RichText::new("Open in File Explorer")
                                    .size(12.0)
                                    .color(TEXT_PRIMARY),
                            )
                            .fill(Color32::TRANSPARENT)
                            .stroke(Stroke::NONE)
                            .corner_radius(CornerRadius::same(4))
                            .min_size(Vec2::new(0.0, 26.0)),
                        )
                        .clicked()
                    {
                        if let Err(e) = win_util::open_with_shell(&self.current_dir) {
                            self.status_notice = Some((e, true));
                        } else {
                            self.status_notice = None;
                        }
                    }

                    // Right-aligned unit segmented toggle
                    ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing = Vec2::new(2.0, 0.0);
                        let is_kb = self.size_unit == SizeUnit::WindowsKb;

                        let auto_btn = egui::Button::new(
                            RichText::new("Auto").size(11.5).color(if !is_kb {
                                Color32::from_rgb(12, 12, 12)
                            } else {
                                TEXT_SECONDARY
                            }),
                        )
                        .fill(if !is_kb {
                            ACCENT_BLUE
                        } else {
                            Color32::from_rgb(40, 40, 40)
                        })
                        .stroke(Stroke::NONE)
                        .corner_radius(CornerRadius::same(4))
                        .min_size(Vec2::new(46.0, 22.0));

                        if ui.add(auto_btn).on_hover_text("Auto (KB/MB/GB)").clicked() {
                            self.size_unit = SizeUnit::Auto;
                        }

                        let kb_btn = egui::Button::new(
                            RichText::new("Windows KB").size(11.5).color(if is_kb {
                                Color32::from_rgb(12, 12, 12)
                            } else {
                                TEXT_SECONDARY
                            }),
                        )
                        .fill(if is_kb {
                            ACCENT_BLUE
                        } else {
                            Color32::from_rgb(40, 40, 40)
                        })
                        .stroke(Stroke::NONE)
                        .corner_radius(CornerRadius::same(4))
                        .min_size(Vec2::new(82.0, 22.0));

                        if ui.add(kb_btn).clicked() {
                            self.size_unit = SizeUnit::WindowsKb;
                        }

                        ui.add_space(10.0);

                        // Depth selector (1..=10)
                        let prev_depth = self.max_depth;
                        egui::ComboBox::from_id_salt("explorer_depth_combo")
                            .selected_text(format!("{}", self.max_depth))
                            .width(44.0)
                            .height(220.0)
                            .show_ui(ui, |ui| {
                                for d in registry::MIN_SCAN_DEPTH..=registry::MAX_SCAN_DEPTH {
                                    ui.selectable_value(&mut self.max_depth, d, format!("{d}"));
                                }
                            });
                        ui.label(RichText::new("Depth:").size(11.5).color(TEXT_SECONDARY))
                            .on_hover_text(
                                "Cache individual subfolder sizes up to N levels deep (1–10) for instant browsing. Folder totals always include all deeper files like Windows Properties.",
                            );
                        if self.max_depth != prev_depth {
                            registry::save_scan_depth(self.max_depth);
                            self.scanner.refresh_from(
                                self.initial_root.clone(),
                                self.max_depth,
                                &self.egui_ctx,
                            );
                            self.last_seen_revision = 0;
                            self.last_seen_finished = false;
                        }
                    });
                });
            });

        // 3. Bottom status bar (Windows 11 File Explorer style)
        let bottom_frame = egui::Frame::new()
            .fill(BG_STATUS_BAR)
            .stroke(Stroke::new(1.0, BORDER_SUBTLE))
            .inner_margin(Margin::symmetric(14, 5));

        egui::Panel::bottom("status_bar")
            .frame(bottom_frame)
            .show_separator_line(false)
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    let total_items = self.dir_count + self.file_count;
                    let summary = if total_items == 1 {
                        "1 item".to_string()
                    } else {
                        format!("{} items", win_util::format_with_commas(total_items as u64))
                    };
                    ui.label(RichText::new(summary).size(11.5).color(TEXT_SECONDARY));

                    if sel_count > 0 {
                        ui.separator();
                        let (sel_bytes, pending) = self.selected_total_size();
                        let sel_label = if sel_count == 1 {
                            "1 item selected".to_string()
                        } else {
                            format!("{sel_count} items selected")
                        };
                        let sel_text = match sel_bytes {
                            Some(b) if !pending => {
                                format!(
                                    "{sel_label}  ({})",
                                    win_util::format_size(b, self.size_unit)
                                )
                            }
                            _ => format!("{sel_label}  (...)"),
                        };
                        ui.label(RichText::new(sel_text).size(11.5).color(TEXT_PRIMARY));
                    }

                    ui.separator();

                    let total_text = match self.scanner.get_size_state(&self.current_dir) {
                        FolderSizeState::Final(bytes) => format!(
                            "Folder total: {}",
                            win_util::format_size(bytes, self.size_unit)
                        ),
                        FolderSizeState::Partial(bytes) => format!(
                            "Folder total: {} (calculating...)",
                            win_util::format_size(bytes, self.size_unit)
                        ),
                        FolderSizeState::Pending if finished => "Folder total: 0 KB".to_string(),
                        FolderSizeState::Pending => format!(
                            "Folder total: calculating ({})...",
                            win_util::format_size(bytes_scanned, SizeUnit::Auto)
                        ),
                    };
                    ui.label(RichText::new(total_text).size(11.5).color(TEXT_SECONDARY));

                    ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                        if let Some((msg, is_err)) = &self.status_notice {
                            ui.label(RichText::new(msg).size(11.5).color(if *is_err {
                                TEXT_DANGER
                            } else {
                                TEXT_PRIMARY
                            }));
                        } else if finished {
                            ui.label(
                                RichText::new(format!(
                                    "Scanned {} folders (cache depth {})",
                                    win_util::format_with_commas(folders_scanned as u64),
                                    self.max_depth
                                ))
                                .size(11.5)
                                .color(TEXT_MUTED),
                            );
                        }
                    });
                });
            });

        // 4. Main Explorer Details Table
        let central_frame = egui::Frame::central_panel(ui.style())
            .fill(BG_CONTENT)
            .inner_margin(Margin::symmetric(6, 4));

        egui::CentralPanel::default()
            .frame(central_frame)
            .show(ui, |ui| {
                if let Some(err) = &self.load_error {
                    ui.centered_and_justified(|ui| {
                        ui.label(RichText::new(err).size(13.5).color(TEXT_DANGER));
                    });
                    return;
                }

                // Windows 11 Explorer Details table styling: flat canvas, no zebra stripes, subtle dividers
                {
                    let table_style = &mut ui.visuals_mut().table;
                    table_style.cell_margin = Margin::symmetric(10, 4);
                    table_style.header_fill = BG_CONTENT;
                    table_style.header_stroke = Stroke::new(1.0, BORDER_SUBTLE);
                    table_style.row_stroke = Stroke::NONE;
                    table_style.column_stroke = Stroke::new(1.0, Color32::from_rgb(38, 38, 38));
                    table_style.stripe_fill = None;
                    table_style.hovered_row_fill = Some(BG_ROW_HOVER);
                    table_style.selected_row_fill = Some(BG_ROW_SELECTED);
                    table_style.outer_stroke = Stroke::NONE;
                    table_style.corner_radius = CornerRadius::ZERO;
                }

                let row_height = 22.0; // + 8px vertical margin = 30px crisp Win11 Explorer row height
                let num_rows = self.entries.len();

                let table_builder = TableBuilder::new(ui)
                    .id_salt("details_table")
                    .striped(false)
                    .resizable(true)
                    .sense(egui::Sense::click())
                    .cell_layout(egui::Layout::left_to_right(Align::Center))
                    .column(
                        Column::initial(420.0)
                            .at_least(180.0)
                            .clip(true)
                            .resizable(true),
                    )
                    .column(
                        Column::initial(150.0)
                            .at_least(115.0)
                            .clip(true)
                            .resizable(true),
                    )
                    .column(
                        Column::initial(135.0)
                            .at_least(85.0)
                            .clip(true)
                            .resizable(true),
                    )
                    .column(Column::remainder().at_least(110.0).clip(true));

                let mut header_click: Option<SortColumn> = None;
                let mut row_click: Option<(usize, egui::Modifiers)> = None;
                let mut row_right_click: Option<usize> = None;
                let sort_col = self.sort_col;
                let sort_dir = self.sort_dir;
                let current_sel_count = self.selected_paths.len();

                table_builder
                    .header(26.0, |mut header| {
                        let cols = [
                            ("Name", SortColumn::Name, false),
                            ("Date modified", SortColumn::Modified, false),
                            ("Type", SortColumn::Type, false),
                            ("Size", SortColumn::Size, true),
                        ];
                        for (label, col, right_align) in cols {
                            header.col(|ui| {
                                let is_active = sort_col == col;
                                let layout = if right_align {
                                    egui::Layout::right_to_left(Align::Center)
                                } else {
                                    egui::Layout::left_to_right(Align::Center)
                                };
                                let resp = ui
                                    .with_layout(layout, |ui| {
                                        let text = RichText::new(label).size(12.0).color(
                                            if is_active {
                                                TEXT_PRIMARY
                                            } else {
                                                TEXT_SECONDARY
                                            },
                                        );
                                        let r = ui.add(
                                            egui::Label::new(text)
                                                .selectable(false)
                                                .sense(egui::Sense::click()),
                                        );
                                        if is_active {
                                            let (tri_rect, _) = ui.allocate_exact_size(
                                                Vec2::new(10.0, 10.0),
                                                egui::Sense::hover(),
                                            );
                                            paint_sort_arrow(
                                                ui.painter(),
                                                tri_rect.center(),
                                                sort_dir,
                                            );
                                        }
                                        r
                                    })
                                    .inner;
                                let cell_resp = ui.interact(
                                    ui.max_rect(),
                                    ui.scope_id().with(("hdr_cell", label)),
                                    egui::Sense::click(),
                                );
                                if resp.clicked() || cell_resp.clicked() {
                                    header_click = Some(col);
                                }
                                if resp.hovered() || cell_resp.hovered() {
                                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                                }
                            });
                        }
                    })
                    .body(|body| {
                        body.rows(row_height, num_rows, |mut row| {
                            let idx = row.index();
                            let item = &self.entries[idx];
                            let is_selected = self.selected_paths.contains(&item.path);
                            let is_cut = self.cut_paths.contains(&item.path);
                            let is_renaming = self
                                .renaming
                                .as_ref()
                                .is_some_and(|r| r.path == item.path);
                            row.set_selected(is_selected);

                            // Column 1: Name with Windows 11 folder/file icon or inline rename box
                            row.col(|ui| {
                                let (icon_rect, _) = ui.allocate_exact_size(
                                    Vec2::new(18.0, 16.0),
                                    egui::Sense::hover(),
                                );
                                if item.is_dir {
                                    paint_folder_icon(
                                        ui.painter(),
                                        icon_rect,
                                        item.is_reparse,
                                        is_cut,
                                    );
                                } else {
                                    paint_file_icon(
                                        ui.painter(),
                                        icon_rect,
                                        item.is_reparse,
                                        is_cut,
                                    );
                                }

                                if is_renaming {
                                    if let Some(state) = self.renaming.as_mut() {
                                        let id = ui.scope_id().with("inline_rename_edit");
                                        let edit_w = (ui.available_width() - 4.0).max(80.0);
                                        let te = egui::TextEdit::singleline(&mut state.text)
                                            .id(id)
                                            .desired_width(edit_w)
                                            .margin(Margin::symmetric(4, 1))
                                            .font(egui::FontId::proportional(12.5));
                                        let resp = te.show(ui).response;
                                        if state.focus_pending {
                                            state.focus_pending = false;
                                            resp.request_focus();
                                            // Select base filename (excluding extension) like Windows Explorer.
                                            if let Some(mut edit_state) =
                                                egui::TextEdit::load_state(ui.ctx(), id)
                                            {
                                                let range = egui::text::CCursorRange::two(
                                                    egui::text::CCursor::new(0),
                                                    egui::text::CCursor::new(state.base_char_len),
                                                );
                                                edit_state.cursor.set_char_range(Some(range));
                                                edit_state.store(ui.ctx(), id);
                                            }
                                        }
                                        if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                                            cancel_rename_now = true;
                                        } else if ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                                            commit_rename_now = true;
                                        } else if resp.lost_focus() {
                                            commit_rename_now = true;
                                        }
                                    }
                                } else {
                                    let mut text_color = if item.is_dir {
                                        TEXT_PRIMARY
                                    } else {
                                        Color32::from_rgb(228, 228, 228)
                                    };
                                    if is_cut {
                                        text_color = Color32::from_rgba_unmultiplied(
                                            text_color.r(),
                                            text_color.g(),
                                            text_color.b(),
                                            115,
                                        );
                                    }
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(&item.name)
                                                .size(12.5)
                                                .color(text_color),
                                        )
                                        .selectable(false)
                                        .truncate(),
                                    );
                                }
                            });

                            // Column 2: Date modified
                            row.col(|ui| {
                                let c = if is_cut {
                                    Color32::from_rgba_unmultiplied(166, 166, 166, 115)
                                } else {
                                    TEXT_SECONDARY
                                };
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(&item.modified_str).size(12.0).color(c),
                                    )
                                    .selectable(false)
                                    .truncate(),
                                );
                            });

                            // Column 3: Type
                            row.col(|ui| {
                                let c = if is_cut {
                                    Color32::from_rgba_unmultiplied(166, 166, 166, 115)
                                } else {
                                    TEXT_SECONDARY
                                };
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(&item.type_label).size(12.0).color(c),
                                    )
                                    .selectable(false)
                                    .truncate(),
                                );
                            });

                            // Column 4: Size (right-aligned)
                            row.col(|ui| {
                                let (size_text, mut size_color, tooltip) = if item.is_dir {
                                    if item.is_reparse {
                                        (
                                            "—".to_string(),
                                            TEXT_MUTED,
                                            Some("Skipped (reparse point / link)"),
                                        )
                                    } else {
                                        match self.scanner.get_size_state(&item.path) {
                                            FolderSizeState::Final(bytes) => (
                                                win_util::format_size(bytes, self.size_unit),
                                                Color32::from_rgb(228, 228, 228),
                                                None,
                                            ),
                                            FolderSizeState::Partial(bytes) => (
                                                win_util::format_size(bytes, self.size_unit),
                                                ACCENT_BLUE,
                                                Some("Calculating... (live size updated every 1s)"),
                                            ),
                                            FolderSizeState::Pending if finished => (
                                                win_util::format_size(0, self.size_unit),
                                                TEXT_SECONDARY,
                                                None,
                                            ),
                                            FolderSizeState::Pending => (
                                                "...".to_string(),
                                                TEXT_MUTED,
                                                Some("Queued for calculation..."),
                                            ),
                                        }
                                    }
                                } else {
                                    (
                                        win_util::format_size(item.file_size, self.size_unit),
                                        Color32::from_rgb(212, 212, 212),
                                        None,
                                    )
                                };
                                if is_cut {
                                    size_color = Color32::from_rgba_unmultiplied(
                                        size_color.r(),
                                        size_color.g(),
                                        size_color.b(),
                                        115,
                                    );
                                }

                                ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                                    let lbl = ui.add(
                                        egui::Label::new(
                                            RichText::new(size_text)
                                                .size(12.0)
                                                .color(size_color),
                                        )
                                        .selectable(false),
                                    );
                                    if let Some(tip) = tooltip {
                                        lbl.on_hover_text(tip);
                                    }
                                });
                            });

                            let resp = row.response();
                            if !is_renaming {
                                if resp.clicked() {
                                    let mods = ctx.input(|i| i.modifiers);
                                    row_click = Some((idx, mods));
                                }
                                if resp.double_clicked() {
                                    pending_activate = Some((item.path.clone(), item.is_dir));
                                }
                                if resp.secondary_clicked() {
                                    row_right_click = Some(idx);
                                }

                                // Determine selection count as it will be once right-click applies.
                                let menu_sel_count = if is_selected { current_sel_count } else { 1 };
                                let menu_rename_enabled = menu_sel_count == 1;
                                let menu_width = if shift_held { 228.0 } else { 176.0 };

                                let menu_frame = egui::Frame::new()
                                    .fill(Color32::from_rgb(44, 44, 44))
                                    .stroke(Stroke::new(1.0, Color32::from_rgb(66, 66, 66)))
                                    .corner_radius(CornerRadius::same(7))
                                    .inner_margin(Margin::same(4))
                                    .shadow(ctx.global_style().visuals.popup_shadow);

                                egui::Popup::context_menu(&resp)
                                    .width(menu_width)
                                    .frame(menu_frame)
                                    .show(|ui| {
                                        ui.spacing_mut().item_spacing = Vec2::new(0.0, 1.0);

                                        if menu_sel_count == 1 {
                                            if context_menu_item(
                                                ui,
                                                menu_width,
                                                "Open",
                                                "Enter",
                                                true,
                                                false,
                                                paint_open_icon,
                                            ) {
                                                pending_action = Some(ContextAction::Open);
                                                ui.close();
                                            }
                                            menu_separator(ui, menu_width);
                                        }

                                        if context_menu_item(
                                            ui,
                                            menu_width,
                                            "Cut",
                                            "Ctrl+X",
                                            true,
                                            false,
                                            paint_cut_icon,
                                        ) {
                                            pending_action = Some(ContextAction::Cut);
                                            ui.close();
                                        }

                                        if context_menu_item(
                                            ui,
                                            menu_width,
                                            "Copy",
                                            "Ctrl+C",
                                            true,
                                            false,
                                            paint_copy_icon,
                                        ) {
                                            pending_action = Some(ContextAction::Copy);
                                            ui.close();
                                        }

                                        if context_menu_item(
                                            ui,
                                            menu_width,
                                            "Rename",
                                            "F2",
                                            menu_rename_enabled,
                                            false,
                                            paint_rename_icon,
                                        ) {
                                            pending_action = Some(ContextAction::Rename);
                                            ui.close();
                                        }

                                        menu_separator(ui, menu_width);

                                        if context_menu_item(
                                            ui,
                                            menu_width,
                                            if shift_held {
                                                "Delete permanently"
                                            } else {
                                                "Delete"
                                            },
                                            if shift_held { "Shift+Del" } else { "Del" },
                                            true,
                                            true,
                                            paint_delete_icon,
                                        ) {
                                            pending_action = Some(ContextAction::Delete {
                                                permanent: shift_held,
                                            });
                                            ui.close();
                                        }
                                    });
                            }
                        });
                    });

                // Click blank area below table rows to clear selection; right-click for Paste/Undo.
                if ui.available_height() > 8.0 {
                    let (_, empty_resp) = ui.allocate_exact_size(
                        Vec2::new(ui.available_width(), ui.available_height()),
                        egui::Sense::click(),
                    );
                    if empty_resp.clicked() && self.renaming.is_none() {
                        self.selected_paths.clear();
                        self.selection_anchor = None;
                    }
                    let bg_menu_frame = egui::Frame::new()
                        .fill(Color32::from_rgb(44, 44, 44))
                        .stroke(Stroke::new(1.0, Color32::from_rgb(66, 66, 66)))
                        .corner_radius(CornerRadius::same(7))
                        .inner_margin(Margin::same(4))
                        .shadow(ctx.global_style().visuals.popup_shadow);

                    egui::Popup::context_menu(&empty_resp)
                        .width(176.0)
                        .frame(bg_menu_frame)
                        .show(|ui| {
                            ui.spacing_mut().item_spacing = Vec2::new(0.0, 1.0);
                            if context_menu_item(
                                ui,
                                176.0,
                                "Paste",
                                "Ctrl+V",
                                can_paste,
                                false,
                                paint_paste_icon,
                            ) {
                                pending_action = Some(ContextAction::Paste);
                                ui.close();
                            }
                            if context_menu_item(
                                ui,
                                176.0,
                                "Undo",
                                "Ctrl+Z",
                                can_undo,
                                false,
                                paint_undo_icon,
                            ) {
                                pending_action = Some(ContextAction::Undo);
                                ui.close();
                            }
                        });
                }

                if self.entries.is_empty() {
                    ui.centered_and_justified(|ui| {
                        ui.label(
                            RichText::new("This folder is empty.")
                                .size(13.0)
                                .color(TEXT_MUTED),
                        );
                    });
                }

                if let Some(col) = header_click {
                    self.toggle_sort(col);
                }
                if let Some((idx, mods)) = row_click {
                    self.handle_row_click(idx, mods);
                }
                if let Some(idx) = row_right_click {
                    self.ensure_right_click_selection(idx);
                }
            });

        if cancel_rename_now {
            self.renaming = None;
        } else if commit_rename_now {
            self.commit_rename();
        }
        if let Some(path) = pending_nav {
            self.navigate_to(path, true);
        }
        if let Some(action) = pending_action {
            self.execute_action(action);
        }
        if let Some((path, is_dir)) = pending_activate {
            self.activate_path(path, is_dir);
        }

        // Delete / Permanent Delete confirmation modal
        let mut confirm_decision: Option<bool> = None;
        if let Some(state) = &self.delete_confirm {
            let modal_frame = egui::Frame::new()
                .fill(Color32::from_rgb(44, 44, 44))
                .stroke(Stroke::new(1.0, Color32::from_rgb(72, 72, 72)))
                .corner_radius(CornerRadius::same(8))
                .inner_margin(Margin::same(18))
                .shadow(ctx.global_style().visuals.popup_shadow);

            let modal_resp = egui::Modal::new(egui::Id::unique("delete_confirm_modal"))
                .frame(modal_frame)
                .show(&ctx, |ui| {
                    ui.set_width(360.0);
                    ui.spacing_mut().item_spacing = Vec2::new(8.0, 10.0);

                    let title = if state.permanent {
                        "Delete Permanently?"
                    } else {
                        "Move to Recycle Bin?"
                    };
                    ui.horizontal(|ui| {
                        let (icon_r, _) =
                            ui.allocate_exact_size(Vec2::splat(16.0), egui::Sense::hover());
                        let icon_color = if state.permanent {
                            TEXT_DANGER
                        } else {
                            ACCENT_BLUE
                        };
                        paint_delete_icon(ui.painter(), icon_r, icon_color);
                        ui.label(RichText::new(title).size(15.5).strong().color(TEXT_PRIMARY));
                    });

                    let body = if state.total_count == 1 {
                        let name = state.names_preview.first().map(String::as_str).unwrap_or("");
                        if state.permanent {
                            format!(
                                "Are you sure you want to permanently delete \"{name}\"?\nThis action cannot be undone."
                            )
                        } else {
                            format!("Are you sure you want to move \"{name}\" to the Recycle Bin?")
                        }
                    } else if state.permanent {
                        format!(
                            "Are you sure you want to permanently delete these {} items?\nThis action cannot be undone.",
                            state.total_count
                        )
                    } else {
                        format!(
                            "Are you sure you want to move these {} items to the Recycle Bin?",
                            state.total_count
                        )
                    };
                    ui.label(RichText::new(body).size(12.5).color(Color32::from_rgb(218, 218, 218)));

                    if state.total_count > 1 {
                        let mut preview = state.names_preview.join("\n");
                        let remaining = state.total_count.saturating_sub(state.names_preview.len());
                        if remaining > 0 {
                            preview.push_str(&format!("\n... and {remaining} more"));
                        }
                        egui::Frame::new()
                            .fill(Color32::from_rgb(34, 34, 34))
                            .stroke(Stroke::new(1.0, BORDER_CONTROL))
                            .corner_radius(CornerRadius::same(5))
                            .inner_margin(Margin::symmetric(10, 6))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.label(RichText::new(preview).size(11.5).color(TEXT_SECONDARY));
                            });
                    }

                    ui.add_space(4.0);
                    ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                        let (confirm_label, confirm_fill, confirm_stroke, confirm_fg) =
                            if state.permanent {
                                (
                                    "Delete Permanently",
                                    Color32::from_rgb(196, 43, 28),
                                    Color32::from_rgb(224, 72, 58),
                                    Color32::WHITE,
                                )
                            } else {
                                (
                                    "Move to Recycle Bin",
                                    ACCENT_BLUE,
                                    Color32::from_rgb(130, 216, 255),
                                    Color32::from_rgb(12, 12, 12),
                                )
                            };

                        let confirm_btn = egui::Button::new(
                            RichText::new(confirm_label)
                                .size(12.0)
                                .strong()
                                .color(confirm_fg),
                        )
                        .fill(confirm_fill)
                        .stroke(Stroke::new(1.0, confirm_stroke))
                        .corner_radius(CornerRadius::same(5))
                        .min_size(Vec2::new(136.0, 28.0));

                        if ui.add(confirm_btn).clicked() {
                            confirm_decision = Some(true);
                        }

                        let cancel_btn = egui::Button::new(
                            RichText::new("Cancel").size(12.0).color(TEXT_PRIMARY),
                        )
                        .fill(Color32::from_rgb(56, 56, 56))
                        .stroke(Stroke::new(1.0, Color32::from_rgb(76, 76, 76)))
                        .corner_radius(CornerRadius::same(5))
                        .min_size(Vec2::new(76.0, 28.0));

                        if ui.add(cancel_btn).clicked() {
                            confirm_decision = Some(false);
                        }
                    });
                });

            if modal_resp.should_close() && confirm_decision.is_none() {
                confirm_decision = Some(false);
            }
        }

        if let Some(confirmed) = confirm_decision
            && let Some(state) = self.delete_confirm.take()
            && confirmed
        {
            self.execute_delete(state.paths, state.permanent);
        }
    }
}

// -----------------------------------------------------------------------------
// Custom Windows 11-style widgets & crisp vector icons (zero emoji fallbacks)
// -----------------------------------------------------------------------------

fn icon_nav_button(
    ui: &mut egui::Ui,
    enabled: bool,
    tooltip: &str,
    paint_fn: fn(&egui::Painter, Rect, Color32),
) -> egui::Response {
    let size = Vec2::splat(28.0);
    let (rect, resp) = ui.allocate_exact_size(size, egui::Sense::click());
    let bg = if enabled && resp.is_pointer_button_down_on() {
        Color32::from_rgb(60, 60, 60)
    } else if enabled && resp.hovered() {
        Color32::from_rgb(48, 48, 48)
    } else {
        Color32::TRANSPARENT
    };
    ui.painter().rect_filled(rect, CornerRadius::same(4), bg);
    let fg = if enabled {
        TEXT_PRIMARY
    } else {
        Color32::from_rgb(90, 90, 90)
    };
    paint_fn(ui.painter(), rect.shrink(7.0), fg);
    if enabled && resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp.on_hover_text(tooltip)
}

fn cmd_action_button(
    ui: &mut egui::Ui,
    label: &str,
    enabled: bool,
    tooltip: &str,
    paint_fn: fn(&egui::Painter, Rect, Color32),
) -> egui::Response {
    let font_id = egui::FontId::proportional(12.0);
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_string(), font_id, TEXT_PRIMARY);
    let desired = Vec2::new(galley.size().x + 34.0, 26.0);
    let (rect, resp) = ui.allocate_exact_size(
        desired,
        if enabled {
            egui::Sense::click()
        } else {
            egui::Sense::hover()
        },
    );

    let bg = if enabled && resp.is_pointer_button_down_on() {
        Color32::from_rgb(56, 56, 56)
    } else if enabled && resp.hovered() {
        Color32::from_rgb(46, 46, 46)
    } else {
        Color32::TRANSPARENT
    };
    ui.painter().rect_filled(rect, CornerRadius::same(4), bg);

    let fg = if enabled {
        TEXT_PRIMARY
    } else {
        Color32::from_rgb(95, 95, 95)
    };
    let icon_rect = Rect::from_min_size(
        Pos2::new(rect.left() + 8.0, rect.center().y - 7.0),
        Vec2::splat(14.0),
    );
    paint_fn(ui.painter(), icon_rect, fg);

    let text_pos = Pos2::new(rect.left() + 27.0, rect.center().y - galley.size().y * 0.5);
    let text_galley = ui
        .painter()
        .layout_no_wrap(label.to_string(), egui::FontId::proportional(12.0), fg);
    ui.painter().galley(text_pos, text_galley, fg);

    if enabled && resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp.on_hover_text(tooltip)
}

fn menu_separator(ui: &mut egui::Ui, width: f32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, 7.0), egui::Sense::hover());
    let y = rect.center().y;
    ui.painter().line_segment(
        [Pos2::new(rect.left() + 6.0, y), Pos2::new(rect.right() - 6.0, y)],
        Stroke::new(1.0, Color32::from_rgb(66, 66, 66)),
    );
}

fn context_menu_item(
    ui: &mut egui::Ui,
    width: f32,
    label: &str,
    shortcut: &str,
    enabled: bool,
    danger: bool,
    paint_fn: fn(&egui::Painter, Rect, Color32),
) -> bool {
    let desired = Vec2::new(width, 24.0);
    let (rect, resp) = ui.allocate_exact_size(
        desired,
        if enabled {
            egui::Sense::click()
        } else {
            egui::Sense::hover()
        },
    );

    if enabled && resp.hovered() {
        ui.painter()
            .rect_filled(rect, CornerRadius::same(4), Color32::from_rgb(60, 60, 60));
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }

    let fg = if !enabled {
        Color32::from_rgb(108, 108, 108)
    } else if danger && resp.hovered() {
        TEXT_DANGER
    } else {
        TEXT_PRIMARY
    };
    let icon_rect = Rect::from_min_size(
        Pos2::new(rect.left() + 7.0, rect.center().y - 6.5),
        Vec2::splat(13.0),
    );
    paint_fn(ui.painter(), icon_rect, fg);

    let label_galley = ui.painter().layout_no_wrap(
        label.to_string(),
        egui::FontId::proportional(12.0),
        fg,
    );
    ui.painter().galley(
        Pos2::new(
            rect.left() + 27.0,
            rect.center().y - label_galley.size().y * 0.5,
        ),
        label_galley,
        fg,
    );

    let sc_color = if enabled {
        TEXT_MUTED
    } else {
        Color32::from_rgb(86, 86, 86)
    };
    let sc_galley = ui.painter().layout_no_wrap(
        shortcut.to_string(),
        egui::FontId::proportional(10.5),
        sc_color,
    );
    ui.painter().galley(
        Pos2::new(
            rect.right() - sc_galley.size().x - 8.0,
            rect.center().y - sc_galley.size().y * 0.5,
        ),
        sc_galley,
        sc_color,
    );

    enabled && resp.clicked()
}

fn paint_back_arrow(p: &egui::Painter, r: Rect, c: Color32) {
    let s = Stroke::new(1.5, c);
    let cy = r.center().y;
    p.line_segment([Pos2::new(r.right(), cy), Pos2::new(r.left() + 1.0, cy)], s);
    p.line_segment(
        [Pos2::new(r.left() + 5.0, cy - 4.5), Pos2::new(r.left() + 0.5, cy)],
        s,
    );
    p.line_segment(
        [Pos2::new(r.left() + 5.0, cy + 4.5), Pos2::new(r.left() + 0.5, cy)],
        s,
    );
}

fn paint_up_arrow(p: &egui::Painter, r: Rect, c: Color32) {
    let s = Stroke::new(1.5, c);
    let cx = r.center().x;
    p.line_segment([Pos2::new(cx, r.bottom()), Pos2::new(cx, r.top() + 1.0)], s);
    p.line_segment(
        [Pos2::new(cx - 4.5, r.top() + 5.0), Pos2::new(cx, r.top() + 0.5)],
        s,
    );
    p.line_segment(
        [Pos2::new(cx + 4.5, r.top() + 5.0), Pos2::new(cx, r.top() + 0.5)],
        s,
    );
}

fn paint_refresh_icon(p: &egui::Painter, r: Rect, c: Color32) {
    let s = Stroke::new(1.4, c);
    let center = r.center();
    let rad = r.width().min(r.height()) * 0.44;
    let pts: Vec<Pos2> = (0..=16)
        .map(|i| {
            let angle = -0.3 + (i as f32 / 16.0) * std::f32::consts::PI * 1.65;
            Pos2::new(center.x + rad * angle.cos(), center.y + rad * angle.sin())
        })
        .collect();
    p.add(egui::Shape::line(pts, s));
    let tip = Pos2::new(center.x + rad * (-0.3_f32).cos(), center.y + rad * (-0.3_f32).sin());
    p.line_segment([tip, Pos2::new(tip.x - 4.0, tip.y - 1.0)], s);
    p.line_segment([tip, Pos2::new(tip.x - 0.5, tip.y - 4.2)], s);
}

fn paint_chevron_right(p: &egui::Painter, center: Pos2) {
    let s = Stroke::new(1.2, TEXT_MUTED);
    p.line_segment(
        [
            Pos2::new(center.x - 2.0, center.y - 3.5),
            Pos2::new(center.x + 1.5, center.y),
        ],
        s,
    );
    p.line_segment(
        [
            Pos2::new(center.x + 1.5, center.y),
            Pos2::new(center.x - 2.0, center.y + 3.5),
        ],
        s,
    );
}

fn paint_open_icon(p: &egui::Painter, r: Rect, c: Color32) {
    let s = Stroke::new(1.2, c);
    let box_r = Rect::from_min_max(Pos2::new(r.left() + 1.0, r.top() + 3.0), Pos2::new(r.right() - 3.0, r.bottom() - 1.0));
    p.rect_stroke(box_r, CornerRadius::same(1), s, egui::StrokeKind::Inside);
    p.line_segment([Pos2::new(r.center().x, r.center().y), Pos2::new(r.right() - 1.0, r.top() + 1.0)], s);
    p.line_segment([Pos2::new(r.right() - 5.0, r.top() + 1.0), Pos2::new(r.right() - 1.0, r.top() + 1.0)], s);
    p.line_segment([Pos2::new(r.right() - 1.0, r.top() + 1.0), Pos2::new(r.right() - 1.0, r.top() + 5.0)], s);
}

fn paint_cut_icon(p: &egui::Painter, r: Rect, c: Color32) {
    let s = Stroke::new(1.2, c);
    // Scissors rings
    p.circle_stroke(Pos2::new(r.left() + 3.5, r.bottom() - 3.0), 2.2, s);
    p.circle_stroke(Pos2::new(r.right() - 3.5, r.bottom() - 3.0), 2.2, s);
    // Blades crossing up
    p.line_segment(
        [Pos2::new(r.left() + 4.8, r.bottom() - 4.8), Pos2::new(r.right() - 3.0, r.top() + 1.5)],
        s,
    );
    p.line_segment(
        [Pos2::new(r.right() - 4.8, r.bottom() - 4.8), Pos2::new(r.left() + 3.0, r.top() + 1.5)],
        s,
    );
}

fn paint_copy_icon(p: &egui::Painter, r: Rect, c: Color32) {
    let s = Stroke::new(1.2, c);
    let back = Rect::from_min_max(
        Pos2::new(r.left() + 1.5, r.top() + 1.0),
        Pos2::new(r.right() - 4.0, r.bottom() - 3.5),
    );
    let front = Rect::from_min_max(
        Pos2::new(r.left() + 4.2, r.top() + 3.8),
        Pos2::new(r.right() - 1.2, r.bottom() - 0.8),
    );
    p.rect_stroke(back, CornerRadius::same(1), s, egui::StrokeKind::Inside);
    p.rect_filled(front, CornerRadius::same(1), BG_COMMAND_BAR);
    p.rect_stroke(front, CornerRadius::same(1), s, egui::StrokeKind::Inside);
}

fn paint_paste_icon(p: &egui::Painter, r: Rect, c: Color32) {
    let s = Stroke::new(1.2, c);
    let board = Rect::from_min_max(
        Pos2::new(r.left() + 2.0, r.top() + 2.5),
        Pos2::new(r.right() - 2.0, r.bottom() - 1.0),
    );
    p.rect_stroke(board, CornerRadius::same(1), s, egui::StrokeKind::Inside);
    let clip = Rect::from_min_max(
        Pos2::new(r.center().x - 2.5, r.top() + 1.0),
        Pos2::new(r.center().x + 2.5, r.top() + 4.0),
    );
    p.rect_filled(clip, CornerRadius::same(1), c);
}

fn paint_undo_icon(p: &egui::Painter, r: Rect, c: Color32) {
    let s = Stroke::new(1.3, c);
    let cy = r.top() + 4.5;
    // Left-pointing arrowhead at top-left
    p.line_segment([Pos2::new(r.left() + 4.5, cy - 3.2), Pos2::new(r.left() + 1.2, cy)], s);
    p.line_segment([Pos2::new(r.left() + 4.5, cy + 3.2), Pos2::new(r.left() + 1.2, cy)], s);
    // Curved arc across top and around right side
    p.line_segment([Pos2::new(r.left() + 1.5, cy), Pos2::new(r.right() - 4.5, cy)], s);
    let arc_c = Pos2::new(r.right() - 4.5, cy + 3.5);
    let pts: Vec<Pos2> = (0..=8)
        .map(|i| {
            let a = -std::f32::consts::FRAC_PI_2 + (i as f32 / 8.0) * std::f32::consts::PI;
            Pos2::new(arc_c.x + 3.5 * a.cos(), arc_c.y + 3.5 * a.sin())
        })
        .collect();
    p.add(egui::Shape::line(pts, s));
    p.line_segment(
        [Pos2::new(r.right() - 4.5, cy + 7.0), Pos2::new(r.left() + 4.0, cy + 7.0)],
        s,
    );
}

fn paint_rename_icon(p: &egui::Painter, r: Rect, c: Color32) {
    let s = Stroke::new(1.2, c);
    let box_r = Rect::from_min_max(
        Pos2::new(r.left() + 1.0, r.top() + 3.5),
        Pos2::new(r.right() - 1.0, r.bottom() - 3.5),
    );
    p.rect_stroke(box_r, CornerRadius::same(1), s, egui::StrokeKind::Inside);
    // Text cursor bar on right side
    let cx = r.right() - 4.2;
    p.line_segment([Pos2::new(cx, r.top() + 1.5), Pos2::new(cx, r.bottom() - 1.5)], s);
    p.line_segment([Pos2::new(cx - 1.8, r.top() + 1.5), Pos2::new(cx + 1.8, r.top() + 1.5)], s);
    p.line_segment([Pos2::new(cx - 1.8, r.bottom() - 1.5), Pos2::new(cx + 1.8, r.bottom() - 1.5)], s);
}

fn paint_delete_icon(p: &egui::Painter, r: Rect, c: Color32) {
    let s = Stroke::new(1.2, c);
    // Lid
    p.line_segment([Pos2::new(r.left() + 1.5, r.top() + 3.5), Pos2::new(r.right() - 1.5, r.top() + 3.5)], s);
    p.line_segment([Pos2::new(r.left() + 5.0, r.top() + 1.5), Pos2::new(r.right() - 5.0, r.top() + 1.5)], s);
    // Bin body
    let body = Rect::from_min_max(
        Pos2::new(r.left() + 3.0, r.top() + 4.5),
        Pos2::new(r.right() - 3.0, r.bottom() - 1.0),
    );
    p.rect_stroke(body, CornerRadius::same(1), s, egui::StrokeKind::Inside);
    // Inner lines
    p.line_segment([Pos2::new(r.center().x - 1.5, body.top() + 2.0), Pos2::new(r.center().x - 1.5, body.bottom() - 2.0)], s);
    p.line_segment([Pos2::new(r.center().x + 1.5, body.top() + 2.0), Pos2::new(r.center().x + 1.5, body.bottom() - 2.0)], s);
}

fn paint_sort_arrow(painter: &egui::Painter, center: Pos2, dir: SortDirection) {
    let color = ACCENT_BLUE;
    let s = Stroke::new(1.4, color);
    match dir {
        SortDirection::Asc => {
            painter.line_segment(
                [Pos2::new(center.x - 3.5, center.y + 1.8), Pos2::new(center.x, center.y - 2.0)],
                s,
            );
            painter.line_segment(
                [Pos2::new(center.x, center.y - 2.0), Pos2::new(center.x + 3.5, center.y + 1.8)],
                s,
            );
        }
        SortDirection::Desc => {
            painter.line_segment(
                [Pos2::new(center.x - 3.5, center.y - 1.8), Pos2::new(center.x, center.y + 2.0)],
                s,
            );
            painter.line_segment(
                [Pos2::new(center.x, center.y + 2.0), Pos2::new(center.x + 3.5, center.y - 1.8)],
                s,
            );
        }
    }
}

fn paint_folder_icon(painter: &egui::Painter, rect: Rect, is_reparse: bool, is_cut: bool) {
    let alpha = if is_cut { 115 } else { 255 };
    let (tab_fill, body_fill, highlight) = if is_reparse {
        (
            Color32::from_rgba_unmultiplied(110, 122, 136, alpha),
            Color32::from_rgba_unmultiplied(148, 160, 174, alpha),
            Color32::from_rgba_unmultiplied(178, 190, 204, alpha),
        )
    } else {
        // Windows 11 layered amber folder colors
        (
            Color32::from_rgba_unmultiplied(212, 148, 18, alpha),
            Color32::from_rgba_unmultiplied(245, 202, 74, alpha),
            Color32::from_rgba_unmultiplied(253, 224, 125, alpha),
        )
    };

    let tab = Rect::from_min_size(
        Pos2::new(rect.left() + 1.0, rect.top() + 1.5),
        Vec2::new(7.0, 4.0),
    );
    let back = Rect::from_min_max(
        Pos2::new(rect.left() + 1.0, rect.top() + 3.2),
        Pos2::new(rect.right() - 1.0, rect.bottom() - 1.0),
    );
    let front = Rect::from_min_max(
        Pos2::new(rect.left() + 1.0, rect.top() + 5.2),
        Pos2::new(rect.right() - 1.0, rect.bottom() - 1.0),
    );
    painter.rect_filled(tab, CornerRadius::same(1), tab_fill);
    painter.rect_filled(back, CornerRadius::same(2), tab_fill);
    painter.rect_filled(front, CornerRadius::same(2), body_fill);
    painter.line_segment(
        [
            Pos2::new(front.left() + 1.5, front.top() + 0.6),
            Pos2::new(front.right() - 1.5, front.top() + 0.6),
        ],
        Stroke::new(1.0, highlight),
    );
}

fn paint_file_icon(painter: &egui::Painter, rect: Rect, is_reparse: bool, is_cut: bool) {
    let alpha = if is_cut { 115 } else { 255 };
    let stroke_color = if is_reparse {
        Color32::from_rgba_unmultiplied(128, 128, 128, alpha)
    } else {
        Color32::from_rgba_unmultiplied(186, 186, 194, alpha)
    };
    let fill_color = Color32::from_rgba_unmultiplied(46, 46, 52, alpha);
    let inner = Rect::from_min_max(
        Pos2::new(rect.left() + 3.0, rect.top() + 1.0),
        Pos2::new(rect.right() - 3.0, rect.bottom() - 1.0),
    );
    painter.rect_filled(inner, CornerRadius::same(1), fill_color);
    painter.rect_stroke(
        inner,
        CornerRadius::same(1),
        Stroke::new(1.1, stroke_color),
        egui::StrokeKind::Inside,
    );
    // Tiny Windows 11-style folded corner line
    let fold = 3.2;
    let tr = inner.right_top();
    painter.line_segment(
        [Pos2::new(tr.x - fold, tr.y), Pos2::new(tr.x, tr.y + fold)],
        Stroke::new(1.0, stroke_color),
    );
    // Horizontal content lines
    let x0 = inner.left() + 2.2;
    let x1 = inner.right() - 2.2;
    for frac in [0.46, 0.66, 0.82] {
        let y = inner.top() + inner.height() * frac;
        painter.line_segment(
            [Pos2::new(x0, y), Pos2::new(x1, y)],
            Stroke::new(0.9, Color32::from_rgba_unmultiplied(140, 140, 150, alpha)),
        );
    }
}
