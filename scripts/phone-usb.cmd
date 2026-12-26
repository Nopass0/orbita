@echo off
setlocal
chcp 65001 >nul
cd /d "%~dp0" || exit /b 1
set "report=Phone-USB-%RANDOM%-%RANDOM%.html"
"%~dp0orbita-phone-usb.exe" scan --html "%report%"
if errorlevel 1 (
    echo.
    echo Set ANDROID_HOME to the official Android SDK or open README.md for instructions.
    pause
    exit /b 1
)
echo.
echo Local report: "%CD%\%report%"
pause
