#!/usr/bin/env bash
# Two disposable Orbita boots. No client data is copied into the published OS.
set -euo pipefail
if [[ $# != 5 ]]; then
    echo "usage: $0 KERNEL.EFI PACKAGE.IMG OVMF_CODE OVMF_VARS NEW_OUTPUT" >&2
    exit 2
fi
for file in "$1" "$2" "$3" "$4"; do test -f "$file"; done
for program in qemu-system-x86_64 ffmpeg ffprobe; do command -v "$program"; done
accel=${ORBITA_QEMU_ACCEL:-kvm}
case "$accel" in
    kvm)
        [[ -c /dev/kvm && -r /dev/kvm && -w /dev/kvm ]] ||
            { echo "KVM is required for this measurement" >&2; exit 1; }
        ;;
    tcg) echo "Software emulation. Do not compare these timings to hardware." >&2 ;;
    *) echo "Unsupported CPU accelerator: $accel" >&2; exit 2 ;;
esac
echo "Orbita offline proof, accelerator=$accel"
proof="$5"
mkdir -- "$proof"
common=(telegram-desktop "$1" "$2" "$3" "$4" --cpus 1 --memory 3072 --accel "$accel"
        --timeout 900 --telegram-native --telegram-launcher --telegram-settings)

run_guest() {
    local name="$1" frame
    shift
    local output="$proof/$name"
    local status=0
    python3 -B scripts/qemu-elf.py "${common[@]}" --output "$output" "$@" || status=$?
    shopt -s nullglob
    for frame in "$output"/telegram-desktop-*/*.ppm; do
        ffmpeg -nostdin -loglevel error -n -i "$frame" -frames:v 1 "${frame%.ppm}.png"
    done
    return "$status"
}

# Screen recording deliberately polls the display. Start it only after
# measuring the first guest, and use a separate disk, NVRAM and process.
run_guest measure --require-cold
run_guest interaction --record-click
for action in welcome settings dismiss close; do
    movies=("$proof"/interaction/telegram-desktop-*/"$action"-click.mp4)
    [[ ${#movies[@]} == 1 && -s "${movies[0]}" ]]
    ffprobe -v error -show_entries stream=codec_type,width,height,nb_frames \
        -of compact "${movies[0]}"
    ffmpeg -nostdin -loglevel error -xerror -i "${movies[0]}" -map 0:v:0 -f null -
done
