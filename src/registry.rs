use std::io::ErrorKind;
use std::path::PathBuf;

use winreg::RegKey;
use winreg::enums::HKEY_CURRENT_USER;

const DIRECTORY_KEY: &str = r"Software\Classes\Directory\shell\ShowFolderSize";
const BACKGROUND_KEY: &str = r"Software\Classes\Directory\Background\shell\ShowFolderSize";
const SETTINGS_KEY: &str = r"Software\ShowFolderSize";
const SCAN_DEPTH_VALUE: &str = "ScanDepth";
const MENU_LABEL: &str = "Show Folder Size";

pub const MIN_SCAN_DEPTH: usize = 1;
pub const MAX_SCAN_DEPTH: usize = 10;
pub const DEFAULT_SCAN_DEPTH: usize = 5;

pub fn load_scan_depth() -> usize {
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let raw: Option<u32> = hkcu
        .open_subkey(SETTINGS_KEY)
        .ok()
        .and_then(|k| k.get_value(SCAN_DEPTH_VALUE).ok());
    raw.map(|v| (v as usize).clamp(MIN_SCAN_DEPTH, MAX_SCAN_DEPTH))
        .unwrap_or(DEFAULT_SCAN_DEPTH)
}

pub fn save_scan_depth(depth: usize) {
    let clamped = depth.clamp(MIN_SCAN_DEPTH, MAX_SCAN_DEPTH) as u32;
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    if let Ok((key, _)) = hkcu.create_subkey(SETTINGS_KEY) {
        let _ = key.set_value(SCAN_DEPTH_VALUE, &clamped);
    }
}

#[derive(Debug, Clone)]
pub struct RegistrationStatus {
    pub directory_registered: bool,
    pub background_registered: bool,
    pub registered_dir_exe: Option<String>,
    pub registered_bg_exe: Option<String>,
    pub current_exe: String,
    pub current_exe_error: Option<String>,
}

impl RegistrationStatus {
    pub fn is_fully_registered(&self) -> bool {
        self.directory_registered && self.background_registered
    }

    pub fn is_partially_registered(&self) -> bool {
        self.directory_registered != self.background_registered
    }

    pub fn matches_current_exe(&self) -> bool {
        if !self.is_fully_registered() {
            return false;
        }
        let dir_ok = self
            .registered_dir_exe
            .as_deref()
            .is_some_and(|p| p.eq_ignore_ascii_case(&self.current_exe));
        let bg_ok = self
            .registered_bg_exe
            .as_deref()
            .is_some_and(|p| p.eq_ignore_ascii_case(&self.current_exe));
        dir_ok && bg_ok
    }
}

pub fn current_exe_path() -> Result<PathBuf, String> {
    std::env::current_exe().map_err(|e| format!("Failed to locate executable path: {e}"))
}

fn extract_exe_from_command(cmd: &str) -> Option<String> {
    let trimmed = cmd.trim();
    if let Some(rest) = trimmed.strip_prefix('"') {
        let end = rest.find('"')?;
        Some(rest[..end].to_string())
    } else {
        trimmed.split_whitespace().next().map(str::to_string)
    }
}

fn read_command_exe(hkcu: &RegKey, base_key: &str) -> Option<String> {
    let cmd_key = hkcu.open_subkey(format!(r"{base_key}\command")).ok()?;
    let cmd: String = cmd_key.get_value("").ok()?;
    extract_exe_from_command(&cmd)
}

pub fn query_status() -> RegistrationStatus {
    let (current_exe, current_exe_error) = match current_exe_path() {
        Ok(p) => (p.to_string_lossy().into_owned(), None),
        Err(e) => (String::new(), Some(e)),
    };

    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let registered_dir_exe = read_command_exe(&hkcu, DIRECTORY_KEY);
    let registered_bg_exe = read_command_exe(&hkcu, BACKGROUND_KEY);

    RegistrationStatus {
        directory_registered: registered_dir_exe.is_some(),
        background_registered: registered_bg_exe.is_some(),
        registered_dir_exe,
        registered_bg_exe,
        current_exe,
        current_exe_error,
    }
}

pub fn register() -> Result<(), String> {
    let exe_path = current_exe_path()?;
    let exe = exe_path.to_string_lossy();
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);

    // HKCU\Software\Classes\Directory\shell\ShowFolderSize
    let (dir_key, _) = hkcu
        .create_subkey(DIRECTORY_KEY)
        .map_err(|e| format!("Failed to create Directory registry key: {e}"))?;
    dir_key
        .set_value("", &MENU_LABEL)
        .map_err(|e| format!("Failed to set menu label: {e}"))?;
    dir_key
        .set_value("Icon", &exe.as_ref())
        .map_err(|e| format!("Failed to set menu icon: {e}"))?;

    let (dir_cmd, _) = dir_key
        .create_subkey("command")
        .map_err(|e| format!("Failed to create Directory command key: {e}"))?;
    dir_cmd
        .set_value("", &format!("\"{exe}\" \"%1\""))
        .map_err(|e| format!("Failed to set Directory command: {e}"))?;

    // HKCU\Software\Classes\Directory\Background\shell\ShowFolderSize
    let (bg_key, _) = hkcu
        .create_subkey(BACKGROUND_KEY)
        .map_err(|e| format!("Failed to create Background registry key: {e}"))?;
    bg_key
        .set_value("", &MENU_LABEL)
        .map_err(|e| format!("Failed to set Background menu label: {e}"))?;

    let (bg_cmd, _) = bg_key
        .create_subkey("command")
        .map_err(|e| format!("Failed to create Background command key: {e}"))?;
    bg_cmd
        .set_value("", &format!("\"{exe}\" \"%V\""))
        .map_err(|e| format!("Failed to set Background command: {e}"))?;

    Ok(())
}

pub fn unregister() -> Result<(), String> {
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);

    for key in [DIRECTORY_KEY, BACKGROUND_KEY] {
        match hkcu.delete_subkey_all(key) {
            Ok(()) => {}
            Err(e) if e.kind() == ErrorKind::NotFound => {}
            Err(e) => return Err(format!("Failed to remove registry key {key}: {e}")),
        }
    }

    Ok(())
}
