#!/usr/bin/env bash
# Three fresh disks, one CPU accelerator for the whole Paint and Office proof.
set -euo pipefail
if [[ $# != 2 ]]; then
    echo "usage: $0 PACKAGE.IMG NEW_OUTPUT" >&2
    exit 2
fi
pkg=$1
proof=$2
test -f "$pkg"
accel=auto

run_guest() {
    local name=$1 app=$2
    shift 2
    accel=$(bash scripts/qemu-ci-cpu.sh "$accel")
    if [[ "$name" == layers ]]; then
        mkdir -- "$proof"
        echo "$accel" > "$proof/accelerator.txt"
    fi
    echo "Orbita $name, accelerator=$accel"
    python3 -B "scripts/qemu-$app.py" --pkg "$pkg" --cpu-accelerator "$accel" "$@" --out "$proof/$name"
}

run_guest layers paint
run_guest shortcuts paint --shortcuts
run_guest office office
