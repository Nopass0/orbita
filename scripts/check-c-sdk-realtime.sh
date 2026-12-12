#!/usr/bin/env bash
# Link only the precise ISO C wall-clock adapter, not the host's time().
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
out="$(mktemp -d)"
trap 'rm -rf -- "$out"' EXIT
flags=()
if [[ "${ORBITA_TEST_SANITIZERS:-0}" == 1 ]]; then
  flags=(-fsanitize=address,undefined -fno-sanitize-recover=all -fno-omit-frame-pointer -fno-pie -no-pie)
fi
"${CC:-cc}" "${flags[@]}" -std=c11 -O2 -ffreestanding -Wall -Wextra -Werror \
  -I "$root/sdk/c/include" -Dtime=orb_test_time -Dtimespec_get=orb_test_timespec_get \
  "$root/sdk/c/time_realtime.c" "$root/tests/ports/time-realtime-host.c" -o "$out/check"
"$out/check"
