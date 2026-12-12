#!/usr/bin/env bash
# Host check for the freestanding C++ STL subset.
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
out="$(mktemp -d)"
trap 'rm -rf -- "$out"' EXIT
cxx="${CXX:-c++}"
flags=()
if [[ "${ORBITA_TEST_SANITIZERS:-0}" == 1 ]]; then
  flags=(-fsanitize=address,undefined -fno-sanitize-recover=all -fno-omit-frame-pointer -fno-pie -no-pie)
fi
"$cxx" "${flags[@]}" -std=c++17 -O2 -ffreestanding -Wall -Wextra -Werror \
  -I "$root/sdk/cxx/include" -I "$root/sdk/c/include" \
  "$root/sdk/cxx/src/new.cc" "$root/tests/ports/cxx-stl-host.cc" -o "$out/check"
"$out/check"
