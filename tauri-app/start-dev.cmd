@echo off
cd /d "%~dp0"
start "vite-dev" cmd /c "npm run dev"
timeout /t 4 /nobreak >nul
start "" "%~dp0src-tauri\target\debug\disk-analyzer.exe"
echo started
