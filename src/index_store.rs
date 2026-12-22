use std::collections::HashMap;
use std::path::{Path, PathBuf};

const INDEX_MAGIC: &[u8; 8] = b"SFSIDX01";
const MAX_INDEX_FILE_BYTES: u64 = 128 * 1024 * 1024; // 128 MB safety cap

fn fnv1a_64(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf29ce484222325;
    for &b in bytes {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
}

fn index_dir() -> Option<PathBuf> {
    let base = std::env::var_os("LOCALAPPDATA")?;
    Some(PathBuf::from(base).join("ShowFolderSize").join("index"))
}

pub fn index_path_for_root(root: &Path) -> Option<PathBuf> {
    let key = root.to_string_lossy().to_ascii_lowercase();
    let hash = fnv1a_64(key.as_bytes());
    Some(index_dir()?.join(format!("{hash:016x}.idx")))
}

/// Loads previously indexed folder sizes for `root` from disk, if available and valid.
pub fn load_index(root: &Path) -> HashMap<PathBuf, u64> {
    let Some(file_path) = index_path_for_root(root) else {
        return HashMap::new();
    };
    let Ok(meta) = std::fs::metadata(&file_path) else {
        return HashMap::new();
    };
    if meta.len() > MAX_INDEX_FILE_BYTES {
        return HashMap::new();
    }
    let Ok(bytes) = std::fs::read(&file_path) else {
        return HashMap::new();
    };

    parse_index(&bytes, root).unwrap_or_default()
}

fn read_u32(data: &[u8], cursor: &mut usize) -> Option<u32> {
    let end = cursor.checked_add(4)?;
    let slice = data.get(*cursor..end)?;
    *cursor = end;
    Some(u32::from_le_bytes(slice.try_into().ok()?))
}

fn read_u64(data: &[u8], cursor: &mut usize) -> Option<u64> {
    let end = cursor.checked_add(8)?;
    let slice = data.get(*cursor..end)?;
    *cursor = end;
    Some(u64::from_le_bytes(slice.try_into().ok()?))
}

fn read_str<'a>(data: &'a [u8], cursor: &mut usize) -> Option<&'a str> {
    let len = read_u32(data, cursor)? as usize;
    let end = cursor.checked_add(len)?;
    let slice = data.get(*cursor..end)?;
    *cursor = end;
    std::str::from_utf8(slice).ok()
}

fn parse_index(data: &[u8], expected_root: &Path) -> Option<HashMap<PathBuf, u64>> {
    if data.get(0..8)? != INDEX_MAGIC {
        return None;
    }
    let mut cursor = 8usize;

    let stored_root = read_str(data, &mut cursor)?;
    let expected_str = expected_root.to_string_lossy();
    if !stored_root.eq_ignore_ascii_case(&expected_str) {
        return None;
    }

    let count = read_u32(data, &mut cursor)? as usize;
    let mut map = HashMap::with_capacity(count.min(200_000));
    for _ in 0..count {
        let p = read_str(data, &mut cursor)?;
        let size = read_u64(data, &mut cursor)?;
        map.insert(PathBuf::from(p), size);
    }
    Some(map)
}

/// Atomically writes the current folder size cache to disk (`temp` -> `rename`).
pub fn save_index(root: &Path, entries: &HashMap<PathBuf, u64>) {
    let Some(file_path) = index_path_for_root(root) else {
        return;
    };
    let Some(dir) = file_path.parent() else {
        return;
    };
    if std::fs::create_dir_all(dir).is_err() {
        return;
    }

    let root_str = root.to_string_lossy();
    let mut buf = Vec::with_capacity(16 + root_str.len() + entries.len() * 64);
    buf.extend_from_slice(INDEX_MAGIC);
    buf.extend_from_slice(&(root_str.len() as u32).to_le_bytes());
    buf.extend_from_slice(root_str.as_bytes());
    buf.extend_from_slice(&(entries.len().min(u32::MAX as usize) as u32).to_le_bytes());

    for (path, &size) in entries.iter().take(u32::MAX as usize) {
        let s = path.to_string_lossy();
        let bytes = s.as_bytes();
        if let Ok(len) = u32::try_from(bytes.len()) {
            buf.extend_from_slice(&len.to_le_bytes());
            buf.extend_from_slice(bytes);
            buf.extend_from_slice(&size.to_le_bytes());
        }
    }

    let tmp_path = file_path.with_extension("idx.tmp");
    if std::fs::write(&tmp_path, &buf).is_ok() {
        let _ = std::fs::rename(&tmp_path, &file_path);
    } else {
        let _ = std::fs::remove_file(&tmp_path);
    }
}
