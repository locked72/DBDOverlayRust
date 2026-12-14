@echo off
setlocal
set "APP_DIR=%~dp0"
set "APP_EXE=%~dp0DBDOverlaySuite.exe"
powershell -NoProfile -Command "Start-Process -FilePath $env:APP_EXE -WorkingDirectory $env:APP_DIR -Verb RunAs"
