@echo off
chcp 65001 >nul
"%~dp0图片高速压缩.exe" %* --output-dir "%~dp0压缩结果"
pause
