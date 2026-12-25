#!/usr/bin/env bash
# Exercise <dirent.h> against a canned directory listing.
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
out="$(mktemp -d)"
trap 'rm -rf -- "$out"' EXIT
cc="${CC:-cc}"
# Link assertion diagnostics from the host, not the freestanding runtime.
"$cc" -std=c11 -O2 -fPIC -Wall -Wextra -Werror \
  -c "$root/tests/ports/assert-reference-host.c" -o "$out/assert-reference.o"
flags=()
if [[ "${ORBITA_TEST_SANITIZERS:-0}" == 1 ]]; then
  flags=(-fsanitize=address,undefined -fno-sanitize-recover=all -fno-omit-frame-pointer -fno-pie -no-pie)
fi
rename=(-Dorb_std_list=orb_test_list -Dopendir=orb_test_opendir -Dreaddir=orb_test_readdir
        -Dclosedir=orb_test_closedir -Drewinddir=orb_test_rewinddir
        -Dscandir=orb_test_scandir -Dalphasort=orb_test_alphasort -Dtelldir=orb_test_telldir -Dseekdir=orb_test_seekdir)
"$cc" "${flags[@]}" -std=c11 -O2 -ffreestanding -Wall -Wextra -Werror \
  -I "$root/sdk/c/include" "${rename[@]}" -c "$root/sdk/c/dirent.c" -o "$out/dirent.o"
"$cc" "${flags[@]}" -std=c11 -O2 -ffreestanding -Wall -Wextra -Werror \
  -I "$root/sdk/c/include" "${rename[@]}" \
  "$root/tests/ports/dirent-host.c" "$out/assert-reference.o" "$out/dirent.o" -o "$out/check"
"$out/check"
