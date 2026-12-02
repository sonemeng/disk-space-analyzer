# P4 Electron Editor Cache Expansion — Test Launcher

$ErrorActionPreference = 'Stop'

$root    = Split-Path $MyInvocation.MyCommand.Path
$appExe  = Join-Path $root 'dist\磁盘空间分析器.exe'
$npmDir  = Join-Path $root 'tauri-app'
$wsCheck = Join-Path $root 'tauri-app\node_modules\ws\package.json'

Write-Host ""
Write-Host "===================================================="
Write-Host "  P4 Electron Cache Expansion Test (0.4.0-p4)"
Write-Host "  New vendors: Windsurf / Qoder / Trae / Void / ..."
Write-Host "===================================================="
Write-Host ""

if (-not (Test-Path $appExe)) {
    Write-Host "[ERROR] App not found: $appExe"
    Read-Host "Press Enter to exit"
    exit 1
}

try { $null = & node --version 2>&1 } catch {
    Write-Host "[ERROR] node.exe not found. Please install Node.js."
    Read-Host "Press Enter to exit"
    exit 1
}

if (-not (Test-Path $wsCheck)) {
    Write-Host "[INFO] Installing ws module..."
    Push-Location $npmDir
    & npm install ws --save-dev
    Pop-Location
}

Write-Host "[1/4] Stopping any running app instance..."
Get-Process -ErrorAction SilentlyContinue | Where-Object { $_.Path -eq $appExe } | Stop-Process -Force
Start-Sleep -Seconds 2

Write-Host "[2/4] Launching app with --remote-debugging-port=9222 ..."
Start-Process -FilePath $appExe -ArgumentList '--remote-debugging-port=9222'
Write-Host "      Waiting 15 seconds for startup..."
Start-Sleep -Seconds 15

Write-Host ""
Write-Host "===================================================="
Write-Host "[3/4] Please do the following in the app window:"
Write-Host ""
Write-Host "   1. Select a disk  (C: recommended)"
Write-Host "   2. Click Full Scan and wait until complete"
Write-Host "   3. Click 'Cleanup Center' in the left sidebar"
Write-Host "   4. Verify the 'Tool/AI Cache' group is visible"
Write-Host ""
Write-Host "   Tips for P4 verification:"
Write-Host "   - If Windsurf / Qoder / Trae is installed, its"
Write-Host "     Cache subfolders should appear in the list"
Write-Host "   - Each row path should end with: Cache, Code Cache,"
Write-Host "     GPUCache, ShaderCache, GrShaderCache, logs, or Crashpad"
Write-Host ""
Write-Host "   Press Enter here when ready..."
Write-Host "===================================================="
Read-Host

Write-Host ""
Write-Host "[4/4] Running test_p4_ui.js ..."
Write-Host ""
Push-Location $npmDir
& node test_p4_ui.js --host 127.0.0.1 --port 9222
$exitCode = $LASTEXITCODE
Pop-Location

Write-Host ""
if ($exitCode -eq 0) {
    Write-Host "===================================================="
    Write-Host "  Done!  Results saved to:"
    Write-Host "    docs\TEST_P4_UI_RESULT.md"
    Write-Host "    docs\screenshots\p4\"
    Write-Host "===================================================="
} else {
    Write-Host "===================================================="
    Write-Host "  Tests finished with exit code $exitCode"
    Write-Host "  Check the output above for details."
    Write-Host "===================================================="
}

Write-Host ""
Read-Host "Press Enter to close"
