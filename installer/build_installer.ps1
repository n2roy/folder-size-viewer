$ErrorActionPreference = "Stop"

$repoRoot = Split-Path -Parent $PSScriptRoot
Set-Location $repoRoot

Write-Host "Building release binary..." -ForegroundColor Cyan
cargo build --release
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

$iscc = Get-Command iscc.exe -ErrorAction SilentlyContinue | Select-Object -ExpandProperty Source
if (-not $iscc) {
    $candidates = @(
        "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe",
        "$env:ProgramFiles\Inno Setup 6\ISCC.exe",
        "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe"
    )
    $iscc = $candidates | Where-Object { Test-Path $_ } | Select-Object -First 1
}

if (-not $iscc) {
    Write-Host ""
    Write-Host "Inno Setup 6 (ISCC.exe) was not found." -ForegroundColor Yellow
    Write-Host "Install it with:" -ForegroundColor Yellow
    Write-Host "  winget install JRSoftware.InnoSetup" -ForegroundColor White
    Write-Host "Then re-run:" -ForegroundColor Yellow
    Write-Host "  .\installer\build_installer.ps1" -ForegroundColor White
    exit 1
}

Write-Host "Compiling Windows installer with Inno Setup..." -ForegroundColor Cyan
$tmpOut = Join-Path $env:TEMP "show_folder_size_dist"
New-Item -ItemType Directory -Force -Path $tmpOut | Out-Null
& $iscc "/O$tmpOut" (Join-Path $PSScriptRoot "show_folder_size.iss")
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

$distDir = Join-Path $repoRoot "dist"
New-Item -ItemType Directory -Force -Path $distDir | Out-Null
Copy-Item (Join-Path $tmpOut "ShowFolderSize-Setup-*.exe") $distDir -Force

Write-Host ""
Write-Host "Installer built successfully:" -ForegroundColor Green
Get-Item (Join-Path $repoRoot "dist\ShowFolderSize-Setup-*.exe") | Select-Object FullName, Length, LastWriteTime
