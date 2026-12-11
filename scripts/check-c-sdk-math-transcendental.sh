#!/usr/bin/env bash
# Bound the SDK transcendental functions against the host C library.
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
  round roundf sqrt sqrtf fmod fmodf fmin fminf fmax fmaxf \
  exp expf exp2 exp2f log logf log2 log2f log10 log10f pow powf \
  sin sinf cos cosf tan tanf atan atanf atan2 atan2f asin asinf acos acosf \
  sinh sinhf cosh coshf tanh tanhf; do
  rename+=("-D$name=orb_test_$name")
done
"$cc" "${flags[@]}" -std=c11 -O2 -ffreestanding -Wall -Wextra -Werror \
  -I "$root/sdk/c/include" "${rename[@]}" -c "$root/sdk/c/math.c" -o "$out/math.o"
"$cc" "${flags[@]}" -std=c11 -O2 -ffreestanding -Wall -Wextra -Werror \
  -I "$root/sdk/c/include" "${rename[@]}" -c "$root/sdk/c/math_transcendental.c" \
  -o "$out/math_transcendental.o"
"$cc" "${flags[@]}" -std=c11 -O2 -Wall -Wextra -Werror \
  "$root/tests/ports/math-transcendental-host.c" \
  "$out/math.o" "$out/math_transcendental.o" -lm -o "$out/check"
"$out/check"
