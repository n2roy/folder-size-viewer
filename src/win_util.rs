use std::ffi::OsString;
use std::iter::once;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use windows_sys::Win32::Foundation::{FILETIME, GlobalFree, POINT, SYSTEMTIME};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_REPARSE_POINT, FileTimeToLocalFileTime,
};
use windows_sys::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, IsClipboardFormatAvailable, OpenClipboard,
    RegisterClipboardFormatW, SetClipboardData,
};
use windows_sys::Win32::System::Memory::{GHND, GlobalAlloc, GlobalLock, GlobalUnlock};
use windows_sys::Win32::System::Ole::{CF_HDROP, DROPEFFECT_COPY, DROPEFFECT_MOVE};
use windows_sys::Win32::System::Time::FileTimeToSystemTime;
use windows_sys::Win32::UI::Shell::{
    DROPFILES, DragQueryFileW, FO_COPY, FO_DELETE, FO_MOVE, FOF_ALLOWUNDO, FOF_NOCONFIRMATION,
    FOF_RENAMEONCOLLISION, FOF_WANTNUKEWARNING, SHFILEOPSTRUCTW, SHFileOperationW, ShellExecuteW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

#[inline]
pub fn is_reparse_point(file_attributes: u32) -> bool {
    (file_attributes & FILE_ATTRIBUTE_REPARSE_POINT) != 0
}

fn to_wide_null(s: &str) -> Vec<u16> {
    std::ffi::OsStr::new(s)
        .encode_wide()
        .chain(once(0))
        .collect()
}

/// Encodes one or more paths as a Windows double-null-terminated UTF-16 list.
fn encode_double_null_paths(paths: &[PathBuf]) -> Vec<u16> {
    let mut wide = Vec::new();
    for p in paths {
        wide.extend(p.as_os_str().encode_wide());
        wide.push(0);
    }
    wide.push(0);
    wide
}

/// Places selected files/folders onto the native Windows clipboard (`CF_HDROP` + `Preferred DropEffect`)
/// so Cut and Copy interoperate with Windows File Explorer.
pub fn set_clipboard_files(paths: &[PathBuf], is_cut: bool) -> Result<(), String> {
    if paths.is_empty() {
        return Ok(());
    }

    let wide_paths = encode_double_null_paths(paths);
    let header_size = std::mem::size_of::<DROPFILES>();
    let paths_bytes = wide_paths.len() * std::mem::size_of::<u16>();
    let total_bytes = header_size + paths_bytes;

    // SAFETY: Standard Win32 clipboard sequence with properly sized GlobalAlloc buffers.
    // On SetClipboardData failure we free the buffer; on success the OS takes ownership.
    unsafe {
        if OpenClipboard(std::ptr::null_mut()) == 0 {
            return Err("Could not open the Windows clipboard.".to_string());
        }

        let result = (|| -> Result<(), String> {
            if EmptyClipboard() == 0 {
                return Err("Could not clear the Windows clipboard.".to_string());
            }

            // 1. CF_HDROP payload (DROPFILES header + UTF-16 double-null path list)
            let h_drop = GlobalAlloc(GHND, total_bytes);
            if h_drop.is_null() {
                return Err("Memory allocation failed for clipboard data.".to_string());
            }
            let drop_ptr = GlobalLock(h_drop) as *mut u8;
            if drop_ptr.is_null() {
                GlobalFree(h_drop);
                return Err("Failed to lock clipboard memory.".to_string());
            }
            let df = DROPFILES {
                pFiles: header_size as u32,
                pt: POINT { x: 0, y: 0 },
                fNC: 0,
                fWide: 1,
            };
            std::ptr::write(drop_ptr as *mut DROPFILES, df);
            std::ptr::copy_nonoverlapping(
                wide_paths.as_ptr() as *const u8,
                drop_ptr.add(header_size),
                paths_bytes,
            );
            GlobalUnlock(h_drop);

            if SetClipboardData(CF_HDROP as u32, h_drop).is_null() {
                GlobalFree(h_drop);
                return Err("Failed to set clipboard file list.".to_string());
            }

            // 2. Preferred DropEffect payload (tells Explorer Copy vs Move/Cut)
            let fmt_name = to_wide_null("Preferred DropEffect");
            let drop_effect_fmt = RegisterClipboardFormatW(fmt_name.as_ptr());
            if drop_effect_fmt != 0 {
                let h_effect = GlobalAlloc(GHND, std::mem::size_of::<u32>());
                if !h_effect.is_null() {
                    let effect_ptr = GlobalLock(h_effect) as *mut u32;
                    if !effect_ptr.is_null() {
                        *effect_ptr = if is_cut {
                            DROPEFFECT_MOVE
                        } else {
                            DROPEFFECT_COPY
                        };
                        GlobalUnlock(h_effect);
                        if SetClipboardData(drop_effect_fmt, h_effect).is_null() {
                            GlobalFree(h_effect);
                        }
                    } else {
                        GlobalFree(h_effect);
                    }
                }
            }

            Ok(())
        })();

        CloseClipboard();
        result
    }
}

/// Cheap check whether the Windows clipboard currently contains files (`CF_HDROP`).
pub fn has_clipboard_files() -> bool {
    // SAFETY: No pointers passed; queries clipboard format availability.
    unsafe { IsClipboardFormatAvailable(CF_HDROP as u32) != 0 }
}

/// Reads file/folder paths and Cut vs Copy intent from the Windows clipboard.
pub fn read_clipboard_files() -> Option<(Vec<PathBuf>, bool /* is_cut */)> {
    if !has_clipboard_files() {
        return None;
    }

    // SAFETY: Opens clipboard, reads CF_HDROP via DragQueryFileW and optional Preferred DropEffect.
    unsafe {
        if OpenClipboard(std::ptr::null_mut()) == 0 {
            return None;
        }

        let result = (|| -> Option<(Vec<PathBuf>, bool)> {
            let h_drop = GetClipboardData(CF_HDROP as u32);
            if h_drop.is_null() {
                return None;
            }

            let count = DragQueryFileW(h_drop as _, u32::MAX, std::ptr::null_mut(), 0);
            if count == 0 {
                return None;
            }

            let mut paths = Vec::with_capacity(count as usize);
            for i in 0..count {
                let len = DragQueryFileW(h_drop as _, i, std::ptr::null_mut(), 0);
                if len == 0 {
                    continue;
                }
                let mut buf = vec![0u16; (len + 1) as usize];
                let written = DragQueryFileW(h_drop as _, i, buf.as_mut_ptr(), len + 1);
                if written > 0 {
                    use std::os::windows::ffi::OsStringExt;
                    let os = OsString::from_wide(&buf[..written as usize]);
                    paths.push(strip_verbatim_prefix(&PathBuf::from(os)));
                }
            }

            if paths.is_empty() {
                return None;
            }

            let mut is_cut = false;
            let fmt_name = to_wide_null("Preferred DropEffect");
            let drop_effect_fmt = RegisterClipboardFormatW(fmt_name.as_ptr());
            if drop_effect_fmt != 0 {
                let h_effect = GetClipboardData(drop_effect_fmt);
                if !h_effect.is_null() {
                    let ptr = GlobalLock(h_effect) as *const u32;
                    if !ptr.is_null() {
                        let effect = *ptr;
                        is_cut = (effect & DROPEFFECT_MOVE) != 0;
                        GlobalUnlock(h_effect);
                    }
                }
            }

            Some((paths, is_cut))
        })();

        CloseClipboard();
        result
    }
}

/// Moves or copies items into `dest_dir`. Returns `(source, destination)` pairs for moved/copied items.
pub fn transfer_paths(
    sources: &[PathBuf],
    dest_dir: &Path,
    is_move: bool,
) -> Result<Vec<(PathBuf, PathBuf)>, String> {
    let dest_clean = strip_verbatim_prefix(dest_dir);
    let mut pairs = Vec::new();

    for src_raw in sources {
        let src = strip_verbatim_prefix(src_raw);
        let Some(name) = src.file_name() else {
            continue;
        };
        if !src.exists() {
            return Err(format!("Source does not exist: {}", src.display()));
        }
        // Prevent moving/copying a folder into itself or its own descendant.
        if src.is_dir() && dest_clean.starts_with(&src) {
            return Err(format!(
                "Cannot {} '{}' into itself.",
                if is_move { "move" } else { "copy" },
                name.to_string_lossy()
            ));
        }

        let mut dst = dest_clean.join(name);
        if is_move && dst == src {
            continue;
        }

        if is_move && !dst.exists() {
            // Fast path: same-volume rename gives instant move and exact destination path.
            if std::fs::rename(&src, &dst).is_ok() {
                pairs.push((src, dst));
                continue;
            }
        }

        // Cross-volume move, copy, or collision: use Windows Shell operation.
        let wide_from = encode_double_null_paths(&[src.clone()]);
        let wide_to = encode_double_null_paths(&[dest_clean.clone()]);
        let flags = if is_move {
            (FOF_ALLOWUNDO | FOF_WANTNUKEWARNING) as u16
        } else {
            FOF_RENAMEONCOLLISION as u16
        };

        let mut op = SHFILEOPSTRUCTW {
            hwnd: std::ptr::null_mut(),
            wFunc: if is_move { FO_MOVE } else { FO_COPY },
            pFrom: wide_from.as_ptr(),
            pTo: wide_to.as_ptr(),
            fFlags: flags,
            fAnyOperationsAborted: 0,
            hNameMappings: std::ptr::null_mut(),
            lpszProgressTitle: std::ptr::null(),
        };

        // SAFETY: Both `wide_from` and `wide_to` are double-null-terminated and outlive the call.
        let rc = unsafe { SHFileOperationW(&mut op) };
        if op.fAnyOperationsAborted != 0 || rc == 1223 {
            break;
        }
        if rc != 0 {
            return Err(format!(
                "{} failed (Windows error code {rc}).",
                if is_move { "Move" } else { "Copy" }
            ));
        }

        // Note: if collision renamed on copy, dst may differ slightly; track best-known path.
        if is_move && !dst.exists() {
            dst = dest_clean.join(name);
        }
        pairs.push((src, dst));
    }

    Ok(pairs)
}

/// Moves a single path back to its original location (for undoing a move).
pub fn move_back(current_path: &Path, original_path: &Path) -> Result<(), String> {
    let cur = strip_verbatim_prefix(current_path);
    let orig = strip_verbatim_prefix(original_path);
    if !cur.exists() {
        return Err(format!("Cannot undo move: '{}' no longer exists.", cur.display()));
    }
    if orig.exists() {
        return Err(format!(
            "Cannot undo move: '{}' already exists.",
            orig.display()
        ));
    }
    if let Some(parent) = orig.parent()
        && !parent.exists()
    {
        return Err(format!(
            "Cannot undo move: original folder '{}' no longer exists.",
            parent.display()
        ));
    }

    if std::fs::rename(&cur, &orig).is_ok() {
        return Ok(());
    }

    let wide_from = encode_double_null_paths(&[cur]);
    let wide_to = encode_double_null_paths(&[orig]);
    let mut op = SHFILEOPSTRUCTW {
        hwnd: std::ptr::null_mut(),
        wFunc: FO_MOVE,
        pFrom: wide_from.as_ptr(),
        pTo: wide_to.as_ptr(),
        fFlags: FOF_ALLOWUNDO as u16,
        fAnyOperationsAborted: 0,
        hNameMappings: std::ptr::null_mut(),
        lpszProgressTitle: std::ptr::null(),
    };
    // SAFETY: Buffers are double-null-terminated and live across the call.
    let rc = unsafe { SHFileOperationW(&mut op) };
    if op.fAnyOperationsAborted != 0 || rc != 0 {
        return Err(format!("Undo move failed (Windows error code {rc})."));
    }
    Ok(())
}

/// Parses a Windows Recycle Bin `$I` metadata file (version 1 or 2) into `(deletion_filetime, original_path)`.
fn parse_recycle_info_file(bytes: &[u8]) -> Option<(i64, String)> {
    use std::os::windows::ffi::OsStringExt;

    if bytes.len() < 28 {
        return None;
    }
    let version = i64::from_le_bytes(bytes[0..8].try_into().ok()?);
    let del_time = i64::from_le_bytes(bytes[16..24].try_into().ok()?);

    let utf16_slice = if version == 2 {
        let char_count = u32::from_le_bytes(bytes[24..28].try_into().ok()?) as usize;
        let byte_end = 28usize.checked_add(char_count.checked_mul(2)?)?;
        if bytes.len() < byte_end {
            return None;
        }
        &bytes[28..byte_end]
    } else if version == 1 {
        let byte_end = 544.min(bytes.len());
        &bytes[24..byte_end]
    } else {
        return None;
    };

    let mut units = Vec::with_capacity(utf16_slice.len() / 2);
    for chunk in utf16_slice.chunks_exact(2) {
        let code = u16::from_le_bytes([chunk[0], chunk[1]]);
        if code == 0 {
            break;
        }
        units.push(code);
    }

    let path = OsString::from_wide(&units).to_string_lossy().into_owned();
    if path.is_empty() {
        None
    } else {
        Some((del_time, path))
    }
}

/// Restores a previously deleted file/folder from the Windows Recycle Bin back to `original_path`.
pub fn restore_from_recycle_bin(original_path: &Path) -> Result<(), String> {
    let orig = strip_verbatim_prefix(original_path);
    let orig_str = orig.to_string_lossy();

    if orig.exists() {
        return Err(format!(
            "Cannot undo delete: '{}' already exists.",
            orig.display()
        ));
    }

    // Extract drive root like `D:\` to inspect `D:\$Recycle.Bin\<SID>\`.
    let bytes = orig_str.as_bytes();
    if bytes.len() < 3 || !bytes[0].is_ascii_alphabetic() || bytes[1] != b':' {
        return Err("Cannot undo delete: unsupported path format.".to_string());
    }
    let recycle_root = PathBuf::from(format!(r"{}:\$Recycle.Bin", orig_str.chars().next().unwrap()));
    let sid_dirs = std::fs::read_dir(&recycle_root).map_err(|_| {
        "Cannot undo delete: Recycle Bin is unavailable on this drive.".to_string()
    })?;

    let mut best_match: Option<(i64, PathBuf, PathBuf)> = None; // (del_time, $I_path, $R_path)

    for sid_entry in sid_dirs.flatten() {
        let sid_path = sid_entry.path();
        if !sid_path.is_dir() {
            continue;
        }
        // Silently skip other users' SID folders (access denied).
        let Ok(entries) = std::fs::read_dir(&sid_path) else {
            continue;
        };
        for entry in entries.flatten() {
            let fname = entry.file_name().to_string_lossy().into_owned();
            if !fname.starts_with("$I") {
                continue;
            }
            let info_path = entry.path();
            let Ok(data) = std::fs::read(&info_path) else {
                continue;
            };
            let Some((del_time, rec_orig)) = parse_recycle_info_file(&data) else {
                continue;
            };
            if !rec_orig.eq_ignore_ascii_case(&orig_str) {
                continue;
            }
            let r_name = format!("$R{}", &fname[2..]);
            let data_path = sid_path.join(r_name);
            if !data_path.exists() {
                continue;
            }
            if best_match
                .as_ref()
                .is_none_or(|(best_t, _, _)| del_time > *best_t)
            {
                best_match = Some((del_time, info_path, data_path));
            }
        }
    }

    let Some((_, info_path, data_path)) = best_match else {
        return Err(format!(
            "Cannot undo delete: '{}' was not found in the Recycle Bin (it may have been permanently deleted).",
            orig.file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| orig.display().to_string())
        ));
    };

    if let Some(parent) = orig.parent()
        && !parent.exists()
    {
        return Err(format!(
            "Cannot undo delete: parent folder '{}' no longer exists.",
            parent.display()
        ));
    }

    std::fs::rename(&data_path, &orig)
        .map_err(|e| format!("Failed to restore from Recycle Bin: {e}"))?;
    let _ = std::fs::remove_file(&info_path);
    Ok(())
}

/// Deletes files/folders via Windows Shell (`SHFileOperationW`).
/// Uses the Recycle Bin by default; pass `permanent = true` for Shift+Delete.
/// Returns `Ok(true)` if completed, `Ok(false)` if the user cancelled the dialog.
pub fn delete_paths(paths: &[PathBuf], permanent: bool) -> Result<bool, String> {
    if paths.is_empty() {
        return Ok(false);
    }

    let cleaned: Vec<PathBuf> = paths.iter().map(|p| strip_verbatim_prefix(p)).collect();
    let wide_from = encode_double_null_paths(&cleaned);
    // Our app already displays its own Windows 11-style confirmation dialog before calling this,
    // so pass FOF_NOCONFIRMATION to avoid double-prompting.
    let flags = if permanent {
        FOF_NOCONFIRMATION as u16
    } else {
        (FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_WANTNUKEWARNING) as u16
    };

    let mut op = SHFILEOPSTRUCTW {
        hwnd: std::ptr::null_mut(),
        wFunc: FO_DELETE,
        pFrom: wide_from.as_ptr(),
        pTo: std::ptr::null(),
        fFlags: flags,
        fAnyOperationsAborted: 0,
        hNameMappings: std::ptr::null_mut(),
        lpszProgressTitle: std::ptr::null(),
    };

    // SAFETY: `wide_from` is double-null-terminated and outlives the synchronous call.
    let rc = unsafe { SHFileOperationW(&mut op) };
    if op.fAnyOperationsAborted != 0 {
        return Ok(false);
    }
    if rc != 0 {
        // Error code 0x7A (1223) = ERROR_CANCELLED
        if rc == 1223 {
            return Ok(false);
        }
        return Err(format!("Delete failed (Windows error code {rc})."));
    }
    Ok(true)
}

/// Validates and renames a file or folder inside its parent directory.
pub fn rename_entry(old_path: &Path, new_name: &str) -> Result<PathBuf, String> {
    let trimmed = new_name.trim();
    if trimmed.is_empty() {
        return Err("Name cannot be empty.".to_string());
    }
    if trimmed == "." || trimmed == ".." {
        return Err("Invalid name.".to_string());
    }
    if trimmed
        .chars()
        .any(|c| matches!(c, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|'))
    {
        return Err("Name cannot contain \\ / : * ? \" < > |".to_string());
    }

    let Some(parent) = old_path.parent() else {
        return Err("Cannot rename a root path.".to_string());
    };
    let new_path = parent.join(trimmed);

    if new_path == old_path {
        return Ok(new_path);
    }

    // Allow case-only renames on Windows NTFS (where `new_path.exists()` returns true for self).
    let same_case_insensitive = old_path
        .file_name()
        .is_some_and(|n| n.to_string_lossy().eq_ignore_ascii_case(trimmed));
    if !same_case_insensitive && new_path.exists() {
        return Err(format!("An item named '{trimmed}' already exists."));
    }

    std::fs::rename(old_path, &new_path).map_err(|e| format!("Rename failed: {e}"))?;
    Ok(new_path)
}

/// Opens a file with its default Windows application, or opens a folder in File Explorer.
pub fn open_with_shell(path: &Path) -> Result<(), String> {
    let wide_op = to_wide_null("open");
    let wide_path: Vec<u16> = path.as_os_str().encode_wide().chain(once(0)).collect();

    // SAFETY: Both strings are valid null-terminated UTF-16 buffers that outlive the call.
    let result = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            wide_op.as_ptr(),
            wide_path.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        )
    };

    if (result as isize) <= 32 {
        Err(format!(
            "Windows could not open '{}' (error code {}).",
            path.display(),
            result as isize
        ))
    } else {
        Ok(())
    }
}

/// Formats a Windows FILETIME (100-ns intervals since 1601-01-01 UTC) as `YYYY-MM-DD HH:MM`
/// in local time.
pub fn format_filetime(filetime_u64: u64) -> String {
    if filetime_u64 == 0 {
        return String::new();
    }

    let utc = FILETIME {
        dwLowDateTime: filetime_u64 as u32,
        dwHighDateTime: (filetime_u64 >> 32) as u32,
    };
    let mut local = FILETIME {
        dwLowDateTime: 0,
        dwHighDateTime: 0,
    };
    let mut sys = SYSTEMTIME {
        wYear: 0,
        wMonth: 0,
        wDayOfWeek: 0,
        wDay: 0,
        wHour: 0,
        wMinute: 0,
        wSecond: 0,
        wMilliseconds: 0,
    };

    // SAFETY: Valid stack pointers passed to Win32 time conversion functions.
    let ok = unsafe {
        FileTimeToLocalFileTime(&utc, &mut local) != 0
            && FileTimeToSystemTime(&local, &mut sys) != 0
    };

    if ok {
        format!(
            "{:04}-{:02}-{:02} {:02}:{:02}",
            sys.wYear, sys.wMonth, sys.wDay, sys.wHour, sys.wMinute
        )
    } else {
        String::new()
    }
}

/// Strips Windows verbatim prefix (`\\?\` or `\\?\UNC\`) for cleaner display and matching.
pub fn strip_verbatim_prefix(path: &Path) -> PathBuf {
    let s = path.to_string_lossy();
    if let Some(rest) = s.strip_prefix(r"\\?\UNC\") {
        PathBuf::from(format!(r"\\{rest}"))
    } else if let Some(rest) = s.strip_prefix(r"\\?\") {
        PathBuf::from(rest)
    } else {
        path.to_path_buf()
    }
}

/// Cleans up a folder path received from the Windows shell context menu (`%1` or `%V`).
/// In particular, `"C:\"` can arrive as `C:"` due to trailing backslash quote escaping.
pub fn normalize_cli_path(raw: OsString) -> Option<PathBuf> {
    let text = raw.to_string_lossy();
    let cleaned = text.trim().trim_matches('"').trim();
    if cleaned.is_empty() {
        return None;
    }

    let candidate = if cleaned.len() == 2
        && cleaned.as_bytes()[0].is_ascii_alphabetic()
        && cleaned.as_bytes()[1] == b':'
    {
        PathBuf::from(format!(r"{cleaned}\"))
    } else {
        PathBuf::from(cleaned)
    };

    let resolved = std::fs::canonicalize(&candidate)
        .map(|p| strip_verbatim_prefix(&p))
        .unwrap_or_else(|_| strip_verbatim_prefix(&candidate));

    // Remove redundant trailing backslash except on drive roots like `C:\`.
    let s = resolved.to_string_lossy();
    let trimmed = if s.len() > 3 && s.ends_with('\\') {
        PathBuf::from(s.trim_end_matches('\\'))
    } else {
        resolved
    };

    Some(trimmed)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SizeUnit {
    WindowsKb,
    Auto,
}

pub fn format_with_commas(n: u64) -> String {
    let digits = n.to_string();
    let len = digits.len();
    let mut out = String::with_capacity(len + len / 3);
    for (i, ch) in digits.chars().enumerate() {
        if i > 0 && (len - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

pub fn format_f64_with_commas(value: f64, decimals: usize) -> String {
    let formatted = format!("{value:.decimals$}");
    if let Some((int_part, frac_part)) = formatted.split_once('.') {
        let int_val = int_part.parse::<u64>().unwrap_or(0);
        format!("{}.{frac_part}", format_with_commas(int_val))
    } else {
        let int_val = formatted.parse::<u64>().unwrap_or(0);
        format_with_commas(int_val)
    }
}

pub fn format_size(bytes: u64, unit: SizeUnit) -> String {
    match unit {
        SizeUnit::WindowsKb => {
            let kb = if bytes == 0 {
                0
            } else {
                bytes.div_ceil(1024).max(1)
            };
            format!("{} KB", format_with_commas(kb))
        }
        SizeUnit::Auto => {
            const KB: f64 = 1024.0;
            const MB: f64 = KB * 1024.0;
            const GB: f64 = MB * 1024.0;
            const TB: f64 = GB * 1024.0;

            let b = bytes as f64;
            if bytes < 1024 {
                format!("{} B", format_with_commas(bytes))
            } else if b < MB {
                let v = b / KB;
                let d = if v < 10.0 { 2 } else { 1 };
                format!("{} KB", format_f64_with_commas(v, d))
            } else if b < GB {
                let v = b / MB;
                let d = if v < 10.0 { 2 } else { 1 };
                format!("{} MB", format_f64_with_commas(v, d))
            } else if b < TB {
                format!("{} GB", format_f64_with_commas(b / GB, 2))
            } else {
                format!("{} TB", format_f64_with_commas(b / TB, 2))
            }
        }
    }
}
