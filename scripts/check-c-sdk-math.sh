#!/usr/bin/env bash
# Compare the SDK core math routines with the host C library bit for bit.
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
for name in fabs fabsf copysign copysignf floor floorf ceil ceilf trunc truncf \
  round roundf sqrt sqrtf fmod fmodf fmin fminf fmax fmaxf hypot hypotf; do
  rename+=("-D$name=orb_test_$name")
done
"$cc" "${flags[@]}" -std=c11 -O2 -ffreestanding -Wall -Wextra -Werror \
  -I "$root/sdk/c/include" "${rename[@]}" -c "$root/sdk/c/math.c" -o "$out/math.o"
"$cc" "${flags[@]}" -std=c11 -O2 -fno-builtin -Wall -Wextra -Werror \
  "$root/tests/ports/math-host.c" "$out/math.o" -lm -o "$out/check"
"$out/check"
