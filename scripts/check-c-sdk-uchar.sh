#!/usr/bin/env bash
# Exercise the SDK's UTF-16/32 conversions against exact ASCII expectations.
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
out="$(mktemp -d)"
trap 'rm -rf -- "$out"' EXIT
cc="${CC:-cc}"
flags=()
if [[ "${ORBITA_TEST_SANITIZERS:-0}" == 1 ]]; then
  flags=(-fsanitize=address,undefined -fno-sanitize-recover=all -fno-omit-frame-pointer -fno-pie -no-pie)
fi
"$cc" "${flags[@]}" -std=c11 -O2 -ffreestanding -Wall -Wextra -Werror \
  -I "$root/sdk/c/include" \
  -Dmbrtoc16=orb_test_mbrtoc16 -Dmbrtoc32=orb_test_mbrtoc32 \
  -Dc16rtomb=orb_test_c16rtomb -Dc32rtomb=orb_test_c32rtomb \
  -Dmbrtowc=orb_test_mbrtowc -Dwcrtomb=orb_test_wcrtomb \
  -c "$root/sdk/c/uchar.c" -o "$out/uchar.o"
wide=()
for name in mblen mbtowc wctomb mbstowcs wcstombs mbsinit mbrtowc mbrlen wcrtomb mbsrtowcs wcsrtombs; do
  wide+=("-D$name=orb_test_$name")
done
"$cc" "${flags[@]}" -std=c11 -O2 -ffreestanding -Wall -Wextra -Werror \
  -I "$root/sdk/c/include" "${wide[@]}" -c "$root/sdk/c/mbascii.c" -o "$out/mbascii.o"
"$cc" "${flags[@]}" -std=c11 -O2 -Wall -Wextra -Werror \
  "$root/tests/ports/uchar-host.c" "$out/uchar.o" "$out/mbascii.o" -o "$out/check"
"$out/check"
