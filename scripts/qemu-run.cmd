@echo off
rem Build all packages and the UEFI kernel once, then boot QEMU.
rem ORBITA_DISK may point to an existing test disk.
rem ORBITA_CPU=max enables RDRAND for TLS in the browser.
setlocal
cd /d "%~dp0.." || exit /b 1

if not "%ORBITA_SKIP_BUILD%"=="1" (
  call dm build || exit /b 1
)

if not exist target\orbita-pkg.img exit /b 1
if not exist target\orbita-esp\EFI\BOOT\BOOTX64.EFI exit /b 1
rem Создать только новый образ OrbitaFS. Существующий диск не переименовывать.
if not defined ORBITA_DISK if not exist target\orbita-disk.img (
  cargo run --locked --release -p orbita-vm -- new-orbitafs target\orbita-disk.img 10240 || exit /b 1
)
if not defined ORBITA_DISK set "ORBITA_DISK=target\orbita-disk.img"
if not exist "%ORBITA_DISK%" exit /b 1

set "QEMU=qemu-system-x86_64"
where %QEMU% >nul 2>nul || set "QEMU=C:\Program Files\qemu\qemu-system-x86_64.exe"
if "%ORBITA_DISPLAY%"=="" set "ORBITA_DISPLAY=gtk,gl=on,show-menubar=off"
rem Explicit accelerators remain strict. Auto prefers WHPX when compiled in.
if /i "%ORBITA_ACCEL%"=="auto" set "ORBITA_ACCEL="
set "ACCEL_ARGS=-accel tcg"
if defined ORBITA_ACCEL (
  set "ACCEL_ARGS=-accel %ORBITA_ACCEL%"
) else (
  "%QEMU%" -accel help 2>nul | findstr /i /x "whpx" >nul
  if not errorlevel 1 set "ACCEL_ARGS=-accel whpx,kernel-irqchip=off -accel tcg"
)
if not defined ORBITA_RES set "ORBITA_RES=1280x720"
python scripts\stage-esp.py --qemu-mode || exit /b 1
echo QEMU %ACCEL_ARGS%
if "%ORBITA_MEM%"=="" set "ORBITA_MEM=2G"
if "%ORBITA_CPUS%"=="" set "ORBITA_CPUS=4"
for /f "tokens=1,2 delims=x" %%a in ("%ORBITA_RES%") do (
  set "RES_X=%%a"
  set "RES_Y=%%b"
)

if "%ORBITA_AUDIO%"=="" set "ORBITA_AUDIO=dsound"
if not defined ORBITA_CPU set "ORBITA_CPU=max"
set "GRAPHICS=-vga none -device virtio-vga-gl,xres=%RES_X%,yres=%RES_Y%"
if /i "%ORBITA_DISPLAY%"=="none" set "GRAPHICS=-vga none -device VGA,vgamem_mb=64,xres=%RES_X%,yres=%RES_Y% -fw_cfg opt/ovmf/XResolution,string=%RES_X% -fw_cfg opt/ovmf/YResolution,string=%RES_Y%"
"%QEMU%" -name "Orbita OS" -machine q35,pcspk-audiodev=chord -audiodev %ORBITA_AUDIO%,id=chord %ACCEL_ARGS% -cpu %ORBITA_CPU% -m %ORBITA_MEM% -smp %ORBITA_CPUS% ^
  -rtc base=utc ^
  %GRAPHICS% -display %ORBITA_DISPLAY% ^
  -device virtio-tablet-pci -device AC97,audiodev=chord ^
  -drive "file=%ORBITA_DISK%,format=raw,if=none,id=orbitadisk" ^
  -device ich9-ahci,id=orbita_ahci ^
  -device ide-hd,drive=orbitadisk,bus=orbita_ahci.0 ^
  -drive format=raw,if=none,id=orbitapkg,file=target/orbita-pkg.img ^
  -device ide-hd,drive=orbitapkg,bus=orbita_ahci.1 ^
  -drive if=pflash,format=raw,readonly=on,file=target/qemu-firmware/edk2-x86_64-code.fd ^
  -drive if=pflash,format=raw,file=target/qemu-firmware/edk2-vars.fd ^
  -drive format=raw,file=fat:rw:target/orbita-esp ^
  -netdev user,id=orbitanet ^
  -device e1000,netdev=orbitanet -device virtio-rng-pci ^
  -serial stdio %ORBITA_QEMU_EXTRA%
exit /b %ERRORLEVEL%
