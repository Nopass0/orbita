#!/usr/bin/env bash
# Exercise the C11 atomics header on the host compiler builtins.
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
out="$(mktemp -d)"
trap 'rm -rf -- "$out"' EXIT
cc="${CC:-cc}"
# Link assertion diagnostics from the host, not the freestanding runtime.
"$cc" -std=c11 -O2 -fPIC -Wall -Wextra -Werror \
  -c "$root/tests/ports/assert-reference-host.c" -o "$out/assert-reference.o"
cxx="${CXX:-c++}"
flags=()
if [[ "${ORBITA_TEST_SANITIZERS:-0}" == 1 ]]; then
  flags=(-fsanitize=address,undefined -fno-sanitize-recover=all -fno-omit-frame-pointer -fno-pie -no-pie)
fi
"$cc" "${flags[@]}" -std=c11 -O2 -ffreestanding -Wall -Wextra -Werror \
  -I "$root/sdk/c/include" "$root/tests/ports/atomic-host.c" "$out/assert-reference.o" -o "$out/check"
"$out/check"
"$cxx" "${flags[@]}" -x c++ -std=c++17 -O2 -ffreestanding -Wall -Wextra -Werror \
  -I "$root/sdk/c/include" "$root/tests/ports/atomic-host.c" -x none "$out/assert-reference.o" -o "$out/check-cpp"
"$out/check-cpp"
