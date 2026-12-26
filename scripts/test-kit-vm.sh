#!/bin/sh
# Distribution entry point. Copy to Start-Orbita.sh next to bin/ and EFI/.
set -eu
umask 077
root=$(CDPATH= cd -P "$(dirname "$0")" && pwd)
vm="$root/bin/orbita-vm"
efi="$root/EFI/BOOT/BOOTX64.EFI"
case "$#:$*" in
    0:) set -- --network ;;
    1:--offline) set -- ;;
    *) echo "Usage: sh Start-Orbita.sh [--offline]" >&2; exit 2 ;;
esac
if [ ! -f "$efi" ] || [ ! -f "$vm" ]; then
    echo "Extract the full Linux x86-64 Orbita VM archive before launching." >&2
    exit 1
fi
if [ ! -x "$vm" ]; then
    echo "Run chmod +x \"${vm}\" then try again." >&2
    exit 1
fi
profile="${XDG_DATA_HOME:-$HOME/.local/share}/orbita/test-kit"
case "$profile" in
    /*) ;;
    *) echo "The data directory must be an absolute path." >&2; exit 1 ;;
esac
mkdir -p "$profile"
exec "$vm" boot "$efi" "$profile/user.img" --window --accel=auto "$@"
