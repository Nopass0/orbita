#!/usr/bin/env bash
# Compare the independent SDK routines with the host C library on valid inputs.
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
out="$(mktemp -d)"
trap 'rm -rf -- "$out"' EXIT
cc="${CC:-cc}"
"$cc" -O2 -ffreestanding -Wall -Wextra -Werror -I "$root/sdk/c/include" \
  -Dmemcpy=orb_test_memcpy -Dmemmove=orb_test_memmove -Dmemset=orb_test_memset \
  -Dmemcmp=orb_test_memcmp -Dstrlen=orb_test_strlen \
  -c "$root/sdk/c/string.c" -o "$out/string.o"
"$cc" -O2 -Wall -Wextra -Werror "$root/tests/ports/string-host.c" "$out/string.o" -o "$out/check"
"$out/check"
