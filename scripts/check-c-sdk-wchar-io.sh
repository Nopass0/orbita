#!/usr/bin/env bash
# Exercise wide character I/O over mock byte streams.
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
out="$(mktemp -d)"
trap 'rm -rf -- "$out"' EXIT
cc="${CC:-cc}"
flags=()
if [[ "${ORBITA_TEST_SANITIZERS:-0}" == 1 ]]; then
  flags=(-fsanitize=address,undefined -fno-sanitize-recover=all -fno-omit-frame-pointer -fno-pie -no-pie)
fi
rename=(-Dfgetc=orb_wio_fgetc -Dungetc=orb_wio_ungetc -Dfwrite=orb_wio_fwrite
        -Dmbrtowc=orb_wio_mbrtowc -Dwcrtomb=orb_wio_wcrtomb
        -Dfgetwc=orb_test_fgetwc -Dfputwc=orb_test_fputwc -Dungetwc=orb_test_ungetwc
        -Dfgetws=orb_test_fgetws -Dfputws=orb_test_fputws -Dgetwc=orb_test_getwc
        -Dputwc=orb_test_putwc -Dgetwchar=orb_test_getwchar -Dputwchar=orb_test_putwchar
        -Dfwide=orb_test_fwide)
"$cc" "${flags[@]}" -std=c11 -O2 -ffreestanding -Wall -Wextra -Werror \
  -I "$root/sdk/c/include" "${rename[@]}" -c "$root/sdk/c/wchar_io.c" -o "$out/wchar_io.o"
"$cc" "${flags[@]}" -std=c11 -O2 -Wall -Wextra -Werror \
  "$root/tests/ports/wchar-io-host.c" "$out/wchar_io.o" -o "$out/check"
"$out/check"
