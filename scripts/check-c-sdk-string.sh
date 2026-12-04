#!/usr/bin/env bash
# Compare the independent SDK routines with the host C library on valid inputs.
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
out="$(mktemp -d)"
trap 'rm -rf -- "$out"' EXIT
cc="${CC:-cc}"
"$cc" -O2 -ffreestanding -Wall -Wextra -Werror -I "$root/sdk/c/include" \
  -Dmemcpy=orb_test_memcpy -Dmemmove=orb_test_memmove -Dmemset=orb_test_memset \
  -Dmemcmp=orb_test_memcmp -Dstrlen=orb_test_strlen \
  -Dmemchr=orb_test_memchr -Dstrcmp=orb_test_strcmp -Dstrncmp=orb_test_strncmp \
  -Dstrchr=orb_test_strchr -Dstrrchr=orb_test_strrchr -Dstrspn=orb_test_strspn \
  -Dstrcspn=orb_test_strcspn -Dstrpbrk=orb_test_strpbrk -Dstrstr=orb_test_strstr \
  -c "$root/sdk/c/string.c" -o "$out/string.o"
"$cc" -O2 -Wall -Wextra -Werror "$root/tests/ports/string-host.c" "$out/string.o" -o "$out/check"
"$out/check"
