#!/usr/bin/env bash
# Bound the SDK long double functions against the host C library.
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
for name in fabsl floorl ceill truncl roundl sqrtl fmodl expl exp2l logl log2l \
  log10l powl sinl cosl tanl atanl atan2l asinl acosl sinhl coshl tanhl \
  acoshl asinhl atanhl expm1l log1pl cbrtl hypotl fminl fmaxl; do
  rename+=("-D$name=orb_test_$name")
done
"$cc" "${flags[@]}" -std=c11 -O2 -ffreestanding -Wall -Wextra -Werror \
  -I "$root/sdk/c/include" "${rename[@]}" \
  -c "$root/sdk/c/math_long_double.c" -o "$out/math_long_double.o"
"$cc" "${flags[@]}" -std=c11 -O2 -Wall -Wextra -Werror \
  "$root/tests/ports/math-long-double-host.c" "$out/math_long_double.o" \
  -lm -o "$out/check"
"$out/check"
