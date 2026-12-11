@echo off
setlocal
cd /d "%~dp0"

where cargo >nul 2>nul
if errorlevel 1 (
  echo Rust toolchain not found. Install from https://rustup.rs then re-run.
  exit /b 1
)

cargo build --release
if errorlevel 1 exit /b 1

"%~dp0target\release\pynimation.exe" %*
