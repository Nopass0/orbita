#!/usr/bin/env bash
# Compare the SDK's sscanf subset with the host C library.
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
for name in scanf vscanf fscanf vfscanf sscanf vsscanf; do
  rename+=("-D$name=orb_test_$name")
done
# Keep UCRT's inline stdio wrappers out of the way on Windows hosts.
"$cc" "${flags[@]}" -std=c11 -O2 -Wall -Wextra -Werror -D_NO_CRT_STDIO_INLINE \
  "${rename[@]}" -c "$root/sdk/c/scanf.c" -o "$out/scanf.o"
"$cc" "${flags[@]}" -std=c11 -O2 -Wall -Wextra -Werror -D_CRT_SECURE_NO_WARNINGS \
  "$root/tests/ports/scanf-host.c" "$out/scanf.o" -o "$out/check"
"$out/check"
