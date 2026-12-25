@echo off
rem Build-pipeline stages for dm.yaml (Windows, any shell):
rem   dm-build.cmd apps       - build+pack orbita applications (.orbpkg)
rem   dm-build.cmd esp        - assemble the FAT ESP image + publish EFI + stage /pkg
rem   dm-build.cmd firmware   - stage the EDK2 firmware for QEMU pflash
setlocal
set "ROOT=%~dp0.."
pushd "%ROOT%" || exit /b 1

if "%~1"=="apps" goto :apps
if "%~1"=="esp" goto :esp
if "%~1"=="firmware" goto :firmware
echo usage: dm-build.cmd {apps^|esp^|firmware} 1>&2
popd
exit /b 1

:apps
python scripts\build_budget.py -- cargo run --locked --release -p orbita-build -- pack-all || goto :fail
popd
exit /b 0

:esp
python scripts\stage-esp.py || goto :fail
popd
exit /b 0

:firmware
if not exist target\qemu-firmware mkdir target\qemu-firmware
if "%ORBITA_QEMU_SHARE%"=="" set "ORBITA_QEMU_SHARE=C:\Program Files\qemu\share"
copy /y "%ORBITA_QEMU_SHARE%\edk2-x86_64-code.fd" target\qemu-firmware\edk2-x86_64-code.fd >nul || goto :fail
copy /y "%ORBITA_QEMU_SHARE%\edk2-i386-vars.fd" target\qemu-firmware\edk2-vars.fd >nul || goto :fail
popd
exit /b 0

:fail
popd
exit /b 1
