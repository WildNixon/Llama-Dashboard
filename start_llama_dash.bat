@echo off
rem Starts the dashboard (llama-dash.exe, beside this file) and opens its page.
title Llama dashboard
cd /d "%~dp0"
if not exist llama-dash.exe (
  echo llama-dash.exe is missing. It must be in the same folder as this file.
  echo Put it there, then start this file again.
  echo Where to get it: docs\guide\setup.md
  pause
  exit /b 1
)
echo Leave this window open. Closing it ends the dashboard. Loaded models go on running.
llama-dash.exe --open
if errorlevel 1 (
  echo.
  echo The dashboard did not start. The line above says why.
  echo More help: docs\guide\troubleshooting.md
  pause
)
