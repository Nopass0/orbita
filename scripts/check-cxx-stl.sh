#!/usr/bin/env bash
# Host check for the freestanding C++ STL subset.
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
out="$(mktemp -d)"
trap 'rm -rf -- "$out"' EXIT
cxx="${CXX:-c++}"
cc="${CC:-cc}"
flags=()
if [[ "${ORBITA_TEST_SANITIZERS:-0}" == 1 ]]; then
  flags=(-fsanitize=address,undefined -fno-sanitize-recover=all -fno-omit-frame-pointer -fno-pie -no-pie)
fi
# The C math runtime is compiled as C and linked into the C++ checks; assert.c
# and the platform stub provide orb_assert_fail for the C assert macro.
for unit in math math_extra math_transcendental math_long_double errno assert; do
  "$cc" "${flags[@]}" -std=c11 -O2 -ffreestanding -Wall -Wextra -Werror \
    -I "$root/sdk/c/include" -c "$root/sdk/c/$unit.c" -o "$out/$unit.o"
done
"$cc" "${flags[@]}" -std=c11 -O2 -ffreestanding -Wall -Wextra -Werror \
  -I "$root/sdk/c/include" -c "$root/tests/ports/assert-platform-stub.c" \
  -o "$out/assert-platform.o"

# Export no freestanding std::* aliases to the host libstdc++ destructor.
"$cxx" "${flags[@]}" -fvisibility=hidden -std=c++17 -O2 -ffreestanding -Wall -Wextra -Werror \
  -I "$root/sdk/cxx/include" -I "$root/sdk/c/include" \
  "$root/sdk/cxx/src/new.cc" "$root/tests/ports/cxx-stl-host.cc" \
  "$out"/math.o "$out"/math_extra.o "$out"/math_transcendental.o \
  "$out"/math_long_double.o "$out"/assert.o \
  "$out"/assert-platform.o -o "$out/check"
"$out/check"

"$cxx" "${flags[@]}" -fvisibility=hidden -std=c++17 -O2 -ffreestanding -Wall -Wextra -Werror \
  -I "$root/sdk/cxx/include" -I "$root/sdk/c/include" \
  "$root/tests/ports/cxx-random-host.cc" -o "$out/random"
"$out/random"

# The C++ wrappers around the C headers must compile and expose std:: names.
"$cxx" "${flags[@]}" -fvisibility=hidden -std=c++17 -O2 -ffreestanding -Wall -Wextra -Werror \
  -I "$root/sdk/cxx/include" -I "$root/sdk/c/include" \
  "$root/tests/ports/cxx-c-headers-host.cc" -o "$out/headers"
"$out/headers"

# <cmath> overloads and the classification/comparison functions.
"$cxx" "${flags[@]}" -fvisibility=hidden -std=c++17 -O2 -ffreestanding -Wall -Wextra -Werror \
  -I "$root/sdk/cxx/include" -I "$root/sdk/c/include" \
  "$root/tests/ports/cxx-cmath-host.cc" \
  "$out"/math.o "$out"/math_extra.o "$out"/math_transcendental.o \
  "$out"/math_long_double.o "$out"/errno.o "$out"/assert.o \
  "$out"/assert-platform.o -o "$out/cmath"
"$out/cmath"
