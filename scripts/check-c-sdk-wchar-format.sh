#!/usr/bin/env bash
# Compare the SDK wide formatter with the host C library.
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
out="$(mktemp -d)"
trap 'rm -rf -- "$out"' EXIT
cc="${CC:-cc}"
flags=()
if [[ "${ORBITA_TEST_SANITIZERS:-0}" == 1 ]]; then
  flags=(-fsanitize=address,undefined -fno-sanitize-recover=all -fno-omit-frame-pointer -fno-pie -no-pie)
fi
rename=(-Dswprintf=orb_test_swprintf -Dvswprintf=orb_test_vswprintf
        -Dwprintf=orb_test_wprintf -Dvwprintf=orb_test_vwprintf
        -Dfwprintf=orb_test_fwprintf -Dvfwprintf=orb_test_vfwprintf
        -Dsnprintf=orb_wfmt_snprintf -Dvsnprintf=orb_wfmt_vsnprintf
        -Dstdout=orb_fake_stdout -Dfwrite=orb_wfmt_fwrite -Dwcrtomb=orb_wfmt_wcrtomb)
"$cc" "${flags[@]}" -std=c11 -O2 -ffreestanding -Wall -Wextra -Werror \
  -I "$root/sdk/c/include" "${rename[@]}" \
  -c "$root/sdk/c/wchar_format.c" -o "$out/wchar_format.o"
"$cc" "${flags[@]}" -std=c11 -O2 -ffreestanding -Wall -Wextra -Werror \
  -I "$root/sdk/c/include" -Dsnprintf=orb_wfmt_snprintf -Dvsnprintf=orb_wfmt_vsnprintf \
  -Dfabsl=orb_test_fabsl -Dfrexpl=orb_test_frexpl -Dldexpl=orb_test_ldexpl \
  -c "$root/sdk/c/stdio_format.c" -o "$out/stdio_format.o"
"$cc" "${flags[@]}" -std=c11 -O2 -Wall -Wextra -Werror -D_CRT_SECURE_NO_WARNINGS -D_CRT_STDIO_ISO_WIDE_SPECIFIERS \
  "$root/tests/ports/wchar-format-host.c" \
  "$out/wchar_format.o" "$out/stdio_format.o" -o "$out/check"
"$out/check"
