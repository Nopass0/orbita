#!/usr/bin/env bash
# Use unique symbols so sanitizers still use host libc's file APIs.
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
out="$(mktemp -d)"
trap 'rm -rf -- "$out"' EXIT
flags=()
if [[ "${ORBITA_TEST_SANITIZERS:-0}" == 1 ]]; then
  flags=(-fsanitize=address,undefined -fno-sanitize-recover=all -fno-omit-frame-pointer -fno-pie -no-pie)
fi
"${CC:-cc}" "${flags[@]}" -std=c11 -O2 -ffreestanding -Wall -Wextra -Werror \
  -I "$root/sdk/c/include" -Dremove=orb_test_remove -Drename=orb_test_rename \
  "$root/sdk/c/path_stdio.c" "$root/tests/ports/path-stdio-host.c" -o "$out/check"
"$out/check"
