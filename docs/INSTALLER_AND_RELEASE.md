# Installer & GitHub Release Guide

## 1. Build the Windows Installer Locally

1. Install **Inno Setup 6** (one-time):
   ```powershell
   winget install JRSoftware.InnoSetup
   ```
2. Build the release binary and compile the installer:
   ```powershell
   .\installer\build_installer.ps1
   ```
3. The installer is created at:
   ```
   dist\ShowFolderSize-Setup-0.1.0.exe
   ```

To bump the version later, update:
- `version = "..."` in `Cargo.toml`
- `#define MyAppVersion "..."` in `installer/show_folder_size.iss`

## 2. Regenerating Icons from `assets/icon.png`

If you replace `assets/icon.png`, regenerate the multi-size `.ico` and embedded window icon RGBA buffer:

```python
from PIL import Image

im = Image.open("assets/icon.png").convert("RGBA")
im.save(
    "assets/icon.ico",
    format="ICO",
    sizes=[(256, 256), (128, 128), (64, 64), (48, 48), (32, 32), (16, 16)],
)
with open("assets/icon_64x64.rgba", "wb") as f:
    f.write(im.resize((64, 64), Image.Resampling.LANCZOS).tobytes())
```

## 3. Publishing a GitHub Release

1. After pushing your code and tag (e.g. `v0.1.0`):
   ```powershell
   git tag v0.1.0
   git push origin v0.1.0
   ```
2. Open your repository on GitHub → **Releases** → **Draft a new release**.
3. Choose tag `v0.1.0`, add release notes, and attach:
   - `dist\ShowFolderSize-Setup-0.1.0.exe` (Windows installer)
   - `target\release\show_folder_size.exe` (portable single-file executable)
4. Click **Publish release**.
