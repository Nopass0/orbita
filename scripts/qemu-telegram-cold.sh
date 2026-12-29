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
candidate_args=()
control_args=()
combined_results=()
cold_series=0
cpus=1
case "${ORBITA_TELEGRAM_BATCH:-0},${ORBITA_TELEGRAM_SERIAL:-0},${ORBITA_TELEGRAM_VECTORS:-0}" in
    0,0,0) ;;
    1,0,0) pair_args=(--batch) ;;
    batch-turn,0,0) pair_args=(--batch-turn) ;;
    budget,0,0) pair_args=(--budget) ;;
    private-fork,0,0) pair_args=(--private-fork) ;;
    private-paired,0,0) pair_args=(--private-paired); cpus=2 ;;
    pinned-rx,0,0) pair_args=(--pinned-rx) ;;
    demand-combined,0,0|demand-combined-direct,0,0|paired-buffer,0,0|demand-stack,0,0|thread-stacks,0,0|page-gdtr,0,0|demand-libraries,0,0|demand-primary,0,0|demand-readonly,0,0|demand-cluster,0,0|demand-reuse,0,0|demand-direct,0,0|sparse-invlpg,0,0|sparse-invlpg4,0,0)
        cold_series=1
        pair_args=("--$ORBITA_TELEGRAM_BATCH")
        if [[ "$ORBITA_TELEGRAM_BATCH" == demand-stack || "$ORBITA_TELEGRAM_BATCH" == paired-buffer ||
              "$ORBITA_TELEGRAM_BATCH" == thread-stacks || "$ORBITA_TELEGRAM_BATCH" == page-gdtr ]]; then
            # The policy lives in the EFI. Keep the fast full-file
            # reader, complete verification and input cadence in both arms.
            candidate_args=()
        elif [[ "$ORBITA_TELEGRAM_BATCH" == demand-combined* ]]; then
            candidate_args=(--telegram-demand-sector --telegram-demand-block)
            if [[ "$ORBITA_TELEGRAM_BATCH" == demand-combined-direct ]]; then
                control_args=(--telegram-demand-shared-window --telegram-demand-borrow)
            fi
        elif [[ "$ORBITA_TELEGRAM_BATCH" == demand-direct || "$ORBITA_TELEGRAM_BATCH" == sparse-invlpg* ]]; then
            candidate_args=(--telegram-demand-shared-window --telegram-demand-borrow)
            if [[ "$ORBITA_TELEGRAM_BATCH" == sparse-invlpg* ]]; then
                control_args=("${candidate_args[@]}")
            fi
        else
            candidate_args=("--telegram-$ORBITA_TELEGRAM_BATCH")
        fi
        case "$accel" in
            auto|kvm) accel=kvm ;;
            *) echo "This cold comparison requires KVM" >&2; exit 2 ;;
        esac
        ;;
    quad,0,0) pair_args=(--quad) ;;
    parallel,0,0) pair_args=(--parallel); cpus=2 ;;
    shared-read,0,0) pair_args=(--shared-read); cpus=2 ;;
    0,1,0) pair_args=(--serial) ;;
    0,0,1) pair_args=(--vectors) ;;
    *) echo "Use BATCH=1, batch-turn, budget, quad, private-fork, private-paired, pinned-rx, paired-buffer, demand-combined, demand-combined-direct, demand-stack, thread-stacks, page-gdtr, demand-libraries, demand-primary, demand-readonly, demand-cluster, demand-reuse, demand-direct, sparse-invlpg, sparse-invlpg4, shared-read or parallel, SERIAL=1 or VECTORS=1, one option at a time" >&2; exit 2 ;;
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

run_guest() {
    local name="$1" frame
    shift
    local output="$proof/$name"
    local status=0
    accel=$(bash scripts/qemu-ci-cpu.sh "$accel")
    if (( cold_series )) && [[ "$accel" != kvm ]]; then
        echo "Lost KVM during the cold comparison" >&2
        exit 1
    fi
    if [[ "$name" == measure ]]; then
        if (( cold_series && cpus == cpu_counts[0] )); then mkdir -- "$root"; fi
        mkdir -- "$proof"
    fi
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
root="$proof"
cpu_counts=("$cpus")
if (( cold_series )); then
    cpu_counts=(1 2)
    # The buffer changes hands only with a live second verifier.
    if [[ "$ORBITA_TELEGRAM_BATCH" == paired-buffer ]]; then cpu_counts=(2); fi
fi
for cpus in "${cpu_counts[@]}"; do
    if (( cold_series )); then
        proof="$root/cpu-$cpus"
        pair_args=("--$ORBITA_TELEGRAM_BATCH" --cpus "$cpus")
    fi
    common=(telegram-desktop "$1" "$2" "$3" "$4" --cpus "$cpus" --memory 3072
            --timeout 900 --telegram-native --telegram-launcher --telegram-settings)
    run_guest measure --require-cold "${input_args[@]}" "${candidate_args[@]}"
    if [[ -n "$baseline" && "$accel" == kvm ]]; then
        # Keep each CPU count in its own ABBA comparison. TLB controls
        # use exactly the same cold reader as the corresponding candidates.
        common[1]="$baseline"
        run_guest baseline1 --require-cold "${control_args[@]}"
        run_guest baseline2 --require-cold "${control_args[@]}"
        common[1]="$1"
        run_guest repeat --require-cold "${candidate_args[@]}"
        # The cold-results artifact is selected by the existence of pair.txt.
        pair_output=$(python3 -B scripts/telegram_pair.py "$proof" "${pair_args[@]}")
        if [[ "${ORBITA_TELEGRAM_BATCH:-}" == demand-combined* ||
              "${ORBITA_TELEGRAM_BATCH:-}" == thread-stacks || "${ORBITA_TELEGRAM_BATCH:-}" == page-gdtr ]]; then
            combined_results[cpus]="$pair_output"
        else
            printf '%s\n' "$pair_output" > "$proof/pair.txt"
        fi
        printf '%s\n' "$pair_output"
    elif [[ -n "$baseline" ]]; then
        echo "Skipping the paired comparison without hardware acceleration" >&2
    fi
done
# The shared archive also matches result.json from a failed second series.
# Publish its selection marker only after both CPU comparisons succeeded.
for cpus in "${!combined_results[@]}"; do
    printf '%s\n' "${combined_results[cpus]}" > "$root/cpu-$cpus/pair.txt"
done
# Each CPU count has four cold boots with still frames and no recording.
if (( cold_series )); then exit 0; fi
run_guest interaction --record-click
for action in welcome settings dismiss close; do
    movies=("$proof"/interaction/telegram-desktop-*/"$action"-click.mp4)
    [[ ${#movies[@]} == 1 && -s "${movies[0]}" ]]
    ffprobe -v error -show_entries stream=codec_type,width,height,nb_frames \
        -of compact "${movies[0]}"
    ffmpeg -nostdin -loglevel error -xerror -i "${movies[0]}" -map 0:v:0 -f null -
done
