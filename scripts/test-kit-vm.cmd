@echo off
rem Distribution entry point. Copy to Start-Orbita.cmd next to bin and EFI.
setlocal EnableExtensions DisableDelayedExpansion
set "VM=%~dp0bin\orbita-vm.exe"
set "EFI=%~dp0EFI\BOOT\BOOTX64.EFI"
set "NET=--network"
if not "%~2"=="" goto usage
if "%~1"=="" goto start
if /I not "%~1"=="--offline" goto usage
set "NET="
:start
if not exist "%VM%" goto missing
if not exist "%EFI%" goto missing
if not defined LOCALAPPDATA goto profile_error
set "PROFILE=%LOCALAPPDATA%\Orbita\test-kit"
if not exist "%PROFILE%\" mkdir "%PROFILE%"
if not exist "%PROFILE%\" goto profile_error
"%VM%" boot "%EFI%" "%PROFILE%\user.img" --window --accel=auto %NET%
if errorlevel 1 goto failed
exit /b 0

:missing
echo Extract the full Windows x64 Orbita VM archive before launching.
goto failed
:profile_error
echo Unable to open the Orbita folder in your local profile.
goto failed
:usage
echo Usage: Start-Orbita.cmd [--offline]
exit /b 2
:failed
echo See the message above. A Vulkan driver and a supported virtual CPU are required.
pause
exit /b 1
