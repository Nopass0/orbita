#!/usr/bin/env bash
# Disposable Orbita boots. No client data is copied into the published OS.
set -euo pipefail
if [[ $# != 5 ]]; then
    echo "usage: $0 KERNEL.EFI PACKAGE.IMG OVMF_CODE OVMF_VARS NEW_OUTPUT" >&2
    exit 2
fi
for file in "$1" "$2" "$3" "$4"; do test -f "$file"; done
for program in qemu-system-x86_64 ffmpeg ffprobe; do command -v "$program"; done
accel=${ORBITA_QEMU_ACCEL:-kvm}
proof="$5"
baseline=${ORBITA_TELEGRAM_BASELINE:-}
pair_args=()
cpus=1
case "${ORBITA_TELEGRAM_BATCH:-0},${ORBITA_TELEGRAM_SERIAL:-0},${ORBITA_TELEGRAM_VECTORS:-0}" in
    0,0,0) ;;
    1,0,0) pair_args=(--batch) ;;
    batch-turn,0,0) pair_args=(--batch-turn) ;;
    budget,0,0) pair_args=(--budget) ;;
    private-fork,0,0) pair_args=(--private-fork) ;;
    private-paired,0,0) pair_args=(--private-paired); cpus=2 ;;
    pinned-rx,0,0) pair_args=(--pinned-rx) ;;
    quad,0,0) pair_args=(--quad) ;;
    parallel,0,0) pair_args=(--parallel); cpus=2 ;;
    shared-read,0,0) pair_args=(--shared-read); cpus=2 ;;
    0,1,0) pair_args=(--serial) ;;
    0,0,1) pair_args=(--vectors) ;;
    *) echo "Use BATCH=1, batch-turn, budget, quad, private-fork, private-paired, pinned-rx, shared-read or parallel, SERIAL=1 or VECTORS=1, one option at a time" >&2; exit 2 ;;
esac
if (( ${#pair_args[@]} )) && [[ -z "$baseline" ]]; then
    echo "${pair_args[0]} requires ORBITA_TELEGRAM_BASELINE" >&2
    exit 2
fi
if [[ -n "$baseline" ]]; then
    if [[ ! -f "$baseline" || "$baseline" -ef "$1" ]]; then
        echo "Expected a distinct control EFI for paired Telegram boots" >&2
        exit 2
    fi
fi
common=(telegram-desktop "$1" "$2" "$3" "$4" --cpus "$cpus" --memory 3072
        --timeout 900 --telegram-native --telegram-launcher --telegram-settings)

run_guest() {
    local name="$1" frame
    shift
    local output="$proof/$name"
    local status=0
    accel=$(bash scripts/qemu-ci-cpu.sh "$accel")
    if [[ "$name" == measure ]]; then mkdir -- "$proof"; fi
    echo "Orbita offline proof $name, accelerator=$accel"
    python3 -B scripts/qemu-elf.py "${common[@]}" --accel "$accel" --output "$output" "$@" || status=$?
    shopt -s nullglob
    for frame in "$output"/telegram-desktop-*/*.ppm; do
        ffmpeg -nostdin -loglevel error -n -i "$frame" -frames:v 1 "${frame%.ppm}.png"
    done
    return "$status"
}

# Screen recording deliberately polls the display. Start it only after
# measuring the first guest, and use a separate disk, NVRAM and process.
# Single measurements probe a short click. Keep the established input
# cadence identical on all four boots of each paired comparison.
input_args=()
if [[ -z "$baseline" ]]; then input_args=(--telegram-quick-input); fi
run_guest measure --require-cold "${input_args[@]}"
if [[ -n "$baseline" && "$accel" == kvm ]]; then
    # ABBA balances the order of the variants across the four fresh guests.
    # No screen recording or compilation between the timed samples.
    common[1]="$baseline"
    run_guest baseline1 --require-cold
    run_guest baseline2 --require-cold
    common[1]="$1"
    run_guest repeat --require-cold
    python3 -B scripts/telegram_pair.py "$proof" "${pair_args[@]}" > "$proof/pair.txt"
    printf '%s\n' "$(<"$proof/pair.txt")"
elif [[ -n "$baseline" ]]; then
    echo "Skipping the paired comparison without hardware acceleration" >&2
fi
run_guest interaction --record-click
for action in welcome settings dismiss close; do
    movies=("$proof"/interaction/telegram-desktop-*/"$action"-click.mp4)
    [[ ${#movies[@]} == 1 && -s "${movies[0]}" ]]
    ffprobe -v error -show_entries stream=codec_type,width,height,nb_frames \
        -of compact "${movies[0]}"
    ffmpeg -nostdin -loglevel error -xerror -i "${movies[0]}" -map 0:v:0 -f null -
done
