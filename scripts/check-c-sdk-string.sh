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

# Run in the same existing host CI gate; names do not interpose host libc.
flags=()
for name in isalnum isalpha isblank iscntrl isdigit isgraph islower \
  isprint ispunct isspace isupper isxdigit tolower toupper; do
  flags+=("-D${name}=orb_test_${name}")
done
"$cc" -O2 -ffreestanding -Wall -Wextra -Werror -I "$root/sdk/c/include" \
  "${flags[@]}" -c "$root/sdk/c/ctype.c" -o "$out/ctype.o"
"$cc" -O2 -Wall -Wextra -Werror "$root/tests/ports/ctype-host.c" "$out/ctype.o" -o "$out/ctype"
"$out/ctype"

# Use fake raw ABI results to test only the adapter and preserve host libc.
"$cc" -O2 -ffreestanding -Wall -Wextra -Werror -I "$root/sdk/c/include" \
  -Dstrerror=orb_test_strerror "$root/sdk/c/errno.c" "$root/sdk/c/file_errno.c" \
  "$root/tests/ports/file-errno-host.c" -o "$out/check-file-errno"
"$out/check-file-errno"
printf '%s\n' 'file errno: six statuses plus unknown, positive byte counts, success preservation and strerror'

"$cc" -O2 -ffreestanding -Wall -Wextra -Werror -I "$root/sdk/c/include" \
  -Dstrtol=orb_test_strtol -Dstrtoul=orb_test_strtoul -Disspace=orb_test_isspace \
  -c "$root/sdk/c/stdlib.c" -o "$out/stdlib.o"
"$cc" -O2 -Wall -Wextra -Werror "$root/tests/ports/stdlib-host.c" \
  -Dstrerror=orb_test_strerror "$root/sdk/c/errno.c" "$out/stdlib.o" "$out/ctype.o" -o "$out/stdlib"
"$out/stdlib"
"$cc" -std=c11 -O2 -ffreestanding -Wall -Wextra -Werror -I "$root/sdk/c/include" \
  -DORBITA_HEAP_HOST_TEST -Dmalloc=orb_test_malloc -Dcalloc=orb_test_calloc \
  -Dfree=orb_test_free -Daligned_alloc=orb_test_aligned_alloc -Drealloc=orb_test_realloc \
  -Dstrerror=orb_test_strerror "$root/sdk/c/heap.c" "$root/sdk/c/errno.c" \
  "$root/tests/ports/heap-host.c" -o "$out/heap"
"$out/heap"
