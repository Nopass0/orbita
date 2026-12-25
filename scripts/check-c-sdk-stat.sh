#!/usr/bin/env bash
# Test the freestanding stat adapters without replacing the host libc symbols.
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
out="$(mktemp -d)"
trap 'rm -rf -- "$out"' EXIT
flags=()
if [[ "${ORBITA_TEST_SANITIZERS:-0}" == 1 ]]; then
  flags=(-fsanitize=address,undefined -fno-sanitize-recover=all -fno-omit-frame-pointer -fno-pie -no-pie)
fi
"${CC:-cc}" "${flags[@]}" -std=c11 -O2 -ffreestanding -Wall -Wextra -Werror \
  -I "$root/sdk/c/include" -Dstat=orb_test_stat -Dchmod=orb_test_chmod \
  -Dlstat=orb_test_lstat \
  "$root/sdk/c/stat.c" "$root/tests/ports/stat-host.c" -o "$out/check"
"$out/check"
