#!/usr/bin/env bash
# The UI runner grants access to the runner user before the first guest.
# The device can disappear or be recreated between job steps. Report the
# actual selection to the caller, without retrying a failed guest under TCG.
set -euo pipefail
if [[ -c /dev/kvm ]]; then
    ls -l /dev/kvm >&2
    if [[ ! -r /dev/kvm || ! -w /dev/kvm ]]; then
        sudo setfacl -m "u:$(id -un):rw" /dev/kvm
    fi
    [[ -r /dev/kvm && -w /dev/kvm ]] || { echo "KVM access denied" >&2; exit 1; }
    echo kvm
else
    echo "No /dev/kvm on this runner. Using TCG for functional testing only." >&2
    echo tcg
fi
