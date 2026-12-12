#!/usr/bin/env bash
# Compare the SDK floating-point string conversions with the host C library.
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
out="$(mktemp -d)"
trap 'rm -rf -- "$out"' EXIT
cc="${CC:-cc}"
flags=()
if [[ "${ORBITA_TEST_SANITIZERS:-0}" == 1 ]]; then
  flags=(-fsanitize=address,undefined -fno-sanitize-recover=all -fno-omit-frame-pointer -fno-pie -no-pie)
fi
rename=()
for name in strtod strtof strtold atof wcstod wcstof wcstold; do
  rename+=("-D$name=orb_test_$name")
done
"$cc" "${flags[@]}" -std=c11 -O2 -ffreestanding -Wall -Wextra -Werror \
  -I "$root/sdk/c/include" "${rename[@]}" -c "$root/sdk/c/strtod.c" -o "$out/strtod.o"
"$cc" "${flags[@]}" -std=c11 -O2 -fno-builtin -Wall -Wextra -Werror \
  "$root/tests/ports/strtod-host.c" "$out/strtod.o" -o "$out/check"
"$out/check"
