#!/usr/bin/env bash
# Exercise <unistd.h> against a counted descriptor model.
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
for name in read write close lseek access getpid isatty _exit sleep \
  ftruncate fsync fdatasync fstat fchmod fchown; do
  rename+=("-D$name=orb_test_$name")
done
"$cc" "${flags[@]}" -std=c11 -O2 -ffreestanding -Wall -Wextra -Werror \
  -I "$root/sdk/c/include" "${rename[@]}" -c "$root/sdk/c/unistd.c" -o "$out/unistd.o"
"$cc" "${flags[@]}" -std=c11 -O2 -ffreestanding -Wall -Wextra -Werror \
  -I "$root/sdk/c/include" "${rename[@]}" \
  "$root/tests/ports/unistd-host.c" "$out/unistd.o" -o "$out/check"
"$out/check"
