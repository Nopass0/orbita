#!/usr/bin/env bash
# Pass the first selection back before each subsequent guest. A recreated
# device may have lost its ACL. Never switch an existing run from KVM to TCG.
set -euo pipefail
accel=${1-auto}
if (( $# > 1 )) || [[ "$accel" != auto && "$accel" != kvm && "$accel" != tcg ]]; then
    echo "usage: $0 [auto|kvm|tcg]" >&2
    exit 2
fi

if [[ "$accel" == auto ]] && ! test -e /dev/kvm && ! test -L /dev/kvm; then
    echo "No /dev/kvm on this runner." >&2
    accel=tcg
fi
if [[ "$accel" == tcg ]]; then
    echo "Using TCG for functional testing only. Do not compare timings to hardware." >&2
    echo tcg
    exit 0
fi
if ! test -c /dev/kvm || test -L /dev/kvm; then
    echo "KVM requires a /dev/kvm character device" >&2
    exit 1
fi
if ! test -r /dev/kvm || ! test -w /dev/kvm; then
    if [[ ${GITHUB_ACTIONS:-} != true || ${RUNNER_ENVIRONMENT:-} != github-hosted ]]; then
        echo "KVM access denied. Read and write access to /dev/kvm is required." >&2
        exit 1
    fi
    uid=$(id -u)
    sudo -n setfacl -m "u:$uid:rw" /dev/kvm >&2
fi
# Verify the same O_RDWR open QEMU needs, including any device restrictions.
python3 -c 'import os; os.close(os.open("/dev/kvm", os.O_RDWR | os.O_NOFOLLOW))'
echo kvm
