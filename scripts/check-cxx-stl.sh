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
"$cc" "${flags[@]}" -std=c11 -O2 -ffreestanding -Wall -Wextra -Werror \
  -I "$root/sdk/c/include" -c "$root/sdk/c/math_long_double.c" \
  -o "$out/math_long_double.o"
# Export no freestanding std::* aliases to the host libstdc++ destructor.
"$cxx" "${flags[@]}" -fvisibility=hidden -std=c++17 -O2 -ffreestanding -Wall -Wextra -Werror \
  -I "$root/sdk/cxx/include" -I "$root/sdk/c/include" \
  "$root/sdk/cxx/src/new.cc" "$root/tests/ports/cxx-stl-host.cc" \
  "$out/math_long_double.o" -o "$out/check"
"$out/check"

# The C++ wrappers around the C headers must compile and expose std:: names.
"$cxx" "${flags[@]}" -fvisibility=hidden -std=c++17 -O2 -ffreestanding -Wall -Wextra -Werror \
  -I "$root/sdk/cxx/include" -I "$root/sdk/c/include" \
  "$root/tests/ports/cxx-c-headers-host.cc" -o "$out/headers"
"$out/headers"
