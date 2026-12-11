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
# The SDK's stdio declarations must not inherit the host CRT's attributes
# or implementation redirects. Keep the host reference in its own unit.
"$cc" "${flags[@]}" -std=c11 -O2 -ffreestanding -Wall -Wextra -Werror \
  -I "$root/sdk/c/include" "${rename[@]}" \
  -Dstrtod=orb_scan_strtod -Dstdin=orb_scan_stdin -Dfgetc=orb_scan_fgetc -Dungetc=orb_scan_ungetc \
  -c "$root/sdk/c/scanf.c" -o "$out/scanf.o"
# Floating directives must exercise the SDK conversion, not host strtod.
"$cc" "${flags[@]}" -std=c11 -O2 -ffreestanding -Wall -Wextra -Werror \
  -I "$root/sdk/c/include" -Dstrtod=orb_scan_strtod -Dstrtof=orb_scan_strtof \
  -Dstrtold=orb_scan_strtold -Datof=orb_scan_atof \
  -c "$root/sdk/c/strtod.c" -o "$out/strtod.o"
defined="$(nm -g --defined-only "$out/scanf.o" | awk '{print $NF}')"
if printf '%s\n' "$defined" | grep -Eq '^(stdin|stdout|stderr|(__isoc(99|23)_)?(scanf|vscanf|fscanf|vfscanf|sscanf|vsscanf))$'; then
  echo 'SDK scanf object defines a host stdio symbol' >&2
  exit 1
fi
"$cc" "${flags[@]}" -std=c11 -O2 -Wall -Wextra -Werror -D_CRT_SECURE_NO_WARNINGS \
  "$root/tests/ports/scanf-host.c" "$out/scanf.o" "$out/strtod.o" -o "$out/check"
"$out/check"
