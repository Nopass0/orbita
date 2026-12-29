#!/usr/bin/env bash
# A hosted runner may recreate /dev/kvm after the previous guest closes.
# Recheck right before exec, with stdout reserved for the QMP transport.
set -euo pipefail
bash "$(dirname -- "${BASH_SOURCE[0]}")/qemu-ci-cpu.sh" kvm >/dev/null
exec /usr/bin/qemu-system-x86_64 "$@"
