<p align="center">
  <img src="assets/icon.png" alt="Show Folder Size Icon" width="112" />
</p>

<h1 align="center">Folder Size Viewer
</h1>

<p align="center">
  A fast, lightweight, portable Windows 10/11 desktop app written in Rust that adds a <strong>"Show Folder Size"</strong> option to the File Explorer right-click menu and opens a dark-mode Explorer-style Details view showing both file and subfolder sizes.
</p>

---
## Screenshots

### Right-Click Context Menu
![Right-Click Context Menu](Screenshot3.jpg)

### Setup Mode
![Setup Mode](Screenshot2.jpg)

### Explorer Details View
![Explorer Details View](Screenshot.jpg)



## Features

- **Single Portable Executable (No Console Window)**
  - Runs as a native Windows GUI app (`#![windows_subsystem = "windows"]`).
  - No background service, no whole-drive indexing, and no Administrator rights required.
- **Two Execution Modes**
  - **Setup Mode** (launched without arguments): Register/unregister `"Show Folder Size"` in the per-user (`HKCU`) right-click menu and configure default scan depth.
  - **Explorer Details Mode** (launched from a folder's right-click menu or CLI path argument): Scans only that folder and shows file/subfolder sizes immediately.
- **Scoped, Configurable Depth Scanner (1–10)**
  - Runs on a single below-normal-priority background thread (`THREAD_PRIORITY_BELOW_NORMAL`).
  - Skips symlinks, junctions, and Windows reparse points (`FILE_ATTRIBUTE_REPARSE_POINT`) to avoid loops and double-counting, and silently skips access-denied entries.
  - Lets you pick **cache depth from 1 to 10** (default **5**), persisted in `HKCU\Software\ShowFolderSize`.
  - Folder sizes **always reflect the true full recursive total** across all nested subfolders (just like Windows Folder Properties), even for large files 20+ levels deep.
  - Depth controls how many subfolder levels are cached individually in RAM for instant navigation (restarting automatically when you browse deeper).
- **Windows 11 File Explorer-Style Dark UI**
  - Uses native `Segoe UI`, custom vector icons, clickable breadcrumb address bar, and virtualized sortable Details table (`Name`, `Date modified`, `Type`, `Size`) keeping folders grouped above files.
  - Toggle between **Windows KB** (1 KB = 1,024 B, non-zero files rounded up to at least `1 KB`, comma separators) and **Auto** (`B / KB / MB / GB / TB`).
- **Multi-Selection & File Operations**
  - Single-click, `Ctrl+Click`, `Shift+Click`, and `Ctrl+A` multi-selection with live selected-size summary.
  - Compact Windows 11-style right-click menu and command bar: **Open**, **Cut** (`Ctrl+X`), **Copy** (`Ctrl+C`), **Paste** (`Ctrl+V`), **Rename** (`F2`, disabled when multiple items are selected), **Delete** (`Del` → Recycle Bin, `Shift+Del` → permanent delete), and **Undo** (`Ctrl+Z`).
  - Native Windows clipboard (`CF_HDROP` + `Preferred DropEffect`) for seamless interoperability with File Explorer.
  - In-app confirmation dialogs before moving items to the Recycle Bin or permanently deleting them.
  - Undo supports **Rename**, **Move**, and **Recycle Bin Delete** (restoring directly from `$Recycle.Bin` while preserving cached subfolder sizes).

## Installation

### Option 1: Windows Installer (Recommended)
Run `ShowFolderSize-Setup-0.1.0.exe` (from Releases, or built via `installer\build_installer.ps1`):
- Installs per-user into `%LOCALAPPDATA%\Programs\Show Folder Size` (no admin prompt).
- Optionally creates a Desktop shortcut and registers the right-click context menu automatically.
- Cleanly removes all registry keys on uninstall.

<p align="center">
  <a href="https://github.com/n2roy/folder-size-viewer/raw/main/dist/ShowFolderSize-Setup-0.1.0.exe">
    <img src="https://img.shields.io/badge/Download-ShowFolderSize--Setup--0.1.0.exe-blue?style=for-the-badge&logo=windows" alt="Download Windows Installer" />
  </a>
</p>


### Option 2: Portable Mode
1. Download or build `show_folder_size.exe`.
2. Double-click `show_folder_size.exe` to open Setup Mode.
3. Click **Add 'Show Folder Size' to Right-Click Menu**.
4. *(If you move the `.exe` later, launch it again and click Add to update the path.)*

> **Windows 11 note:** On Windows 11, classic context menu items appear under **Show more options** (or press **Shift + Right-Click** on a folder or folder background).

## Keyboard Shortcuts

| Shortcut | Action |
| --- | --- |
| `Enter` | Open selected folder or file |
| `Double-click` | Open subfolder in-place, or open file with default app |
| `Backspace` / `Alt+Left` | Back |
| `Alt+Up` | Up one level (clamped to initially opened folder) |
| `F5` | Refresh current folder and restart depth scan |
| `Ctrl+A` | Select all items |
| `Ctrl+X` / `Ctrl+C` / `Ctrl+V` | Cut / Copy / Paste (native Windows clipboard) |
| `F2` | Inline rename (single item only) |
| `Del` | Move selected items to Recycle Bin (with confirmation) |
| `Shift+Del` | Permanently delete selected items (with confirmation) |
| `Ctrl+Z` | Undo last Rename, Move, or Recycle Bin Delete |
| `Esc` | Cancel rename / close modal / clear selection |

## Building from Source

### Prerequisites
- Windows 10 or 11 (x64)
- Rust toolchain (MSVC): https://rustup.rs/
- *(Optional, for building the installer)* Inno Setup 6: `winget install JRSoftware.InnoSetup`

### Build the Portable Executable
```powershell
cargo build --release
```
Output: `target\release\show_folder_size.exe`

### Build the Windows Installer
```powershell
.\installer\build_installer.ps1
```
Output: `dist\ShowFolderSize-Setup-0.1.0.exe`

## Registry Keys Used (Per-User, No Admin)
- `HKCU\Software\Classes\Directory\shell\ShowFolderSize`
- `HKCU\Software\Classes\Directory\Background\shell\ShowFolderSize`
- `HKCU\Software\ShowFolderSize` (`ScanDepth` DWORD)

## Tech Stack
- [`eframe`](https://crates.io/crates/eframe) / `egui` & [`egui_extras`](https://crates.io/crates/egui_extras) (`0.38.1`)
- [`walkdir`](https://crates.io/crates/walkdir) (`3.1.1`)
- [`winreg`](https://crates.io/crates/winreg) (`0.56.0`)
- [`windows-sys`](https://crates.io/crates/windows-sys) (`0.101.0`)
- [`winresource`](https://crates.io/crates/winresource) (`0.1.34`, build dependency for embedding the `.ico` and PE metadata)

See [docs/INSTALLER_AND_RELEASE.md](docs/INSTALLER_AND_RELEASE.md) for packaging and GitHub release steps.

## License
Released under the [MIT License](LICENSE).
