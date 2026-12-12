#!/usr/bin/env bash
# Bound the SDK complex core against independent formulas on the host.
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
for name in creal cimag conj cabs carg cadd csub cmul cdiv cexp clog csqrt cpow \
  csin ccos ctan csinh ccosh ctanh casin cacos catan casinh cacosh catanh cproj; do
  rename+=("-D$name=orb_test_$name")
done
"$cc" "${flags[@]}" -std=c11 -O2 -ffreestanding -Wall -Wextra -Werror \
  -I "$root/sdk/c/include" "${rename[@]}" -c "$root/sdk/c/complex.c" -o "$out/complex.o"
"$cc" "${flags[@]}" -std=c11 -O2 -Wall -Wextra -Werror \
  "$root/tests/ports/complex-host.c" "$out/complex.o" -lm -o "$out/check"
"$out/check"
