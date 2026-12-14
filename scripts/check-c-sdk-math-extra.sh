#!/usr/bin/env bash
# Compare the second half of the C99 math surface with the host C library.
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
for name in signgam frexp frexpf ldexp ldexpf scalbn scalbnf scalbln scalblnf \
  modf modff logb logbf ilogb ilogbf nextafter nextafterf nexttoward nexttowardf \
  rint rintf nearbyint nearbyintf lrint lrintf llrint llrintf lround lroundf \
  llround llroundf remainder remainderf remquo remquof fdim fdimf fma fmaf nan nanf \
  erf erff erfc erfcf tgamma tgammaf lgamma lgammaf lgamma_r lgammaf_r \
  copysignl frexpl ldexpl scalbnl scalblnl modfl logbl ilogbl nextafterl nexttowardl \
  rintl nearbyintl lrintl llrintl lroundl llroundl remainderl remquol fdiml fmal \
  nanl erfl erfcl tgammal lgammal lgammal_r fabsl; do
  rename+=("-D$name=orb_test_$name")
done
"$cc" "${flags[@]}" -std=c11 -O2 -ffreestanding -Wall -Wextra -Werror \
  -I "$root/sdk/c/include" "${rename[@]}" -c "$root/sdk/c/math_extra.c" -o "$out/math_extra.o"
"$cc" "${flags[@]}" -std=c11 -O2 -fno-builtin -Wall -Wextra -Werror \
  "$root/tests/ports/math-extra-host.c" "$out/math_extra.o" -lm -o "$out/check"
"$out/check"
