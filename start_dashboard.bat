@echo off
rem Starts the llama dashboard launcher (if it is not already running) and opens the page.
cd /d "%~dp0"
where python >nul 2>nul
if errorlevel 1 (
  echo Python was not found on PATH.
  pause
  exit /b 1
)
start "Llama dashboard" /min python "%~dp0launcher.py" --open
