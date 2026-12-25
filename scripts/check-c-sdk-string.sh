#!/usr/bin/env bash
# Compare the independent SDK routines with the host C library on valid inputs.
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
out="$(mktemp -d)"
trap 'rm -rf -- "$out"' EXIT
cc="${CC:-cc}"
# Link assertion diagnostics from the host, not the freestanding runtime.
"$cc" -std=c11 -O2 -fPIC -Wall -Wextra -Werror \
  -c "$root/tests/ports/assert-reference-host.c" -o "$out/assert-reference.o"
string_flags=()
if [[ "${ORBITA_TEST_SANITIZERS:-0}" == 1 ]]; then
  string_flags=(-fsanitize=address,undefined -fno-sanitize-recover=all -fno-omit-frame-pointer -fno-pie -no-pie)
fi
"$cc" "${string_flags[@]}" -O2 -ffreestanding -Wall -Wextra -Werror -I "$root/sdk/c/include" \
  -Dmemcpy=orb_test_memcpy -Dmemccpy=orb_test_memccpy -Dmemmove=orb_test_memmove -Dmemset=orb_test_memset \
  -Dmemset_explicit=orb_test_memset_explicit -Dmemcmp=orb_test_memcmp -Dstrlen=orb_test_strlen -Dstrnlen=orb_test_strnlen \
  -Dmemchr=orb_test_memchr -Dmemrchr=orb_test_memrchr -Dstrchrnul=orb_test_strchrnul -Dstrcmp=orb_test_strcmp -Dstrncmp=orb_test_strncmp \
  -Dstrcasecmp=orb_test_strcasecmp -Dstrncasecmp=orb_test_strncasecmp \
  -Dstpcpy=orb_test_stpcpy -Dstpncpy=orb_test_stpncpy \
  -Dstrchr=orb_test_strchr -Dstrrchr=orb_test_strrchr -Dstrspn=orb_test_strspn \
  -Dstrcspn=orb_test_strcspn -Dstrpbrk=orb_test_strpbrk -Dstrstr=orb_test_strstr \
  -Dmemmem=orb_test_memmem -Dstrcasestr=orb_test_strcasestr \
  -Dstrcpy=orb_test_strcpy -Dstrncpy=orb_test_strncpy -Dstrcat=orb_test_strcat -Dstrncat=orb_test_strncat \
  -Dstrlcpy=orb_test_strlcpy -Dstrlcat=orb_test_strlcat \
  -Dstrcoll=orb_test_strcoll -Dstrxfrm=orb_test_strxfrm -Dstrtok=orb_test_strtok -Dstrtok_r=orb_test_strtok_r -Dstrsep=orb_test_strsep \
  -c "$root/sdk/c/string.c" -o "$out/string.o"
"$cc" "${string_flags[@]}" -O2 -fno-builtin -Wall -Wextra -Werror "$root/tests/ports/string-host.c" "$out/assert-reference.o" "$out/string.o" -o "$out/check"
"$out/check"

"$cc" "${string_flags[@]}" -std=c11 -O2 -fno-builtin -Wall -Wextra -Werror \
  "$root/tests/ports/byte-search-host.c" "$out/assert-reference.o" "$out/string.o" -o "$out/check-byte-search"
"$out/check-byte-search"



"$cc" "${string_flags[@]}" -std=c11 -O2 -fno-builtin -Wall -Wextra -Werror \
  "$root/tests/ports/strsep-host.c" "$out/assert-reference.o" "$out/string.o" -o "$out/check-strsep"
"$out/check-strsep"

strl_host=()
if [[ "${ORBITA_COMPARE_HOST_STRL:-0}" == 1 ]]; then
  strl_host=(-DORBITA_COMPARE_HOST_STRL)
fi
"$cc" "${string_flags[@]}" "${strl_host[@]}" -std=c11 -O2 -fno-builtin -Wall -Wextra -Werror \
  "$root/tests/ports/bounded-copy-host.c" "$out/assert-reference.o" "$out/string.o" -o "$out/check-bounded-copy"
"$out/check-bounded-copy"

"$cc" "${string_flags[@]}" -std=c11 -O2 -fno-builtin -Wall -Wextra -Werror \
  "$root/tests/ports/memccpy-host.c" "$out/assert-reference.o" "$out/string.o" -o "$out/check-memccpy"
"$out/check-memccpy"

"$cc" "${string_flags[@]}" -std=c11 -O2 -fno-builtin -Wall -Wextra -Werror \
  "$root/tests/ports/memset-explicit-host.c" "$out/assert-reference.o" "$out/string.o" -o "$out/check-memset-explicit"
"$out/check-memset-explicit"

# Run in the same existing host CI gate; names do not interpose host libc.
flags=()
for name in isalnum isalpha isblank iscntrl isdigit isgraph islower \
  isprint ispunct isspace isupper isxdigit tolower toupper; do
  flags+=("-D${name}=orb_test_${name}")
done
"$cc" -O2 -ffreestanding -Wall -Wextra -Werror -I "$root/sdk/c/include" \
  "${flags[@]}" -c "$root/sdk/c/ctype.c" -o "$out/ctype.o"
"$cc" -O2 -Wall -Wextra -Werror "$root/tests/ports/ctype-host.c" "$out/assert-reference.o" "$out/ctype.o" -o "$out/ctype"
"$out/ctype"

# Use fake raw ABI results to test only the adapter and preserve host libc.
"$cc" -O2 -ffreestanding -Wall -Wextra -Werror -I "$root/sdk/c/include" \
  -Dstrerror=orb_test_strerror "$root/sdk/c/errno.c" "$root/sdk/c/file_errno.c" \
  "$root/tests/ports/file-errno-host.c" "$out/assert-reference.o" -o "$out/check-file-errno"
"$out/check-file-errno"
printf '%s\n' 'file errno: six statuses plus unknown, positive byte counts, success preservation and strerror'

# Stdlib sort/search uses no allocation. Rename symbols for host-only testing.
"$cc" -std=c11 -O2 -ffreestanding -Wall -Wextra -Werror -I "$root/sdk/c/include" \
  -Dqsort=orb_test_qsort -Dbsearch=orb_test_bsearch "$root/sdk/c/sort_search.c" \
  "$root/tests/ports/sort-search-host.c" "$out/assert-reference.o" -o "$out/check-sort-search"
"$out/check-sort-search"
printf '%s\n' 'stdlib sort/search: duplicates, unusual widths, exact values and guarded bounds'

# Compile independently, then link against a fixture using the host's own
# stdlib declarations. This also catches differences in structure returns.
flags=()
for name in abs labs llabs div ldiv lldiv; do
  flags+=("-D${name}=orb_test_${name}")
done
"$cc" -std=c11 -O2 -ffreestanding -Wall -Wextra -Werror -I "$root/sdk/c/include" \
  "${flags[@]}" -c "$root/sdk/c/int_arithmetic.c" -o "$out/int-arithmetic.o"
"$cc" -std=c11 -O2 -Wall -Wextra -Werror "$root/tests/ports/int-arithmetic-host.c" "$out/assert-reference.o" \
  "$out/int-arithmetic.o" -o "$out/check-int-arithmetic"
"$out/check-int-arithmetic"
printf '%s\n' 'stdlib integer arithmetic: three widths, signed remainders and representable limits'
"$cc" -std=c11 -O2 -ffreestanding -Wall -Wextra -Werror -I "$root/sdk/c/include" \
  -DORBITA_HEAP_HOST_TEST -DORBITA_HEAP_GROW_TEST -Dmalloc=orb_test_malloc -Dcalloc=orb_test_calloc \
  -Dfree=orb_test_free -Daligned_alloc=orb_test_aligned_alloc -Drealloc=orb_test_realloc \
  -Dreallocarray=orb_test_reallocarray -Dposix_memalign=orb_test_posix_memalign \
  -Dstrerror=orb_test_strerror "$root/sdk/c/heap.c" "$root/sdk/c/errno.c" \
  "$root/tests/ports/heap-host.c" "$out/assert-reference.o" -o "$out/heap"
"$out/heap"

# Compare freestanding inttypes functions against host libc without symbol
# interposition; the local errno slot lets us assert SDK error preservation.
flags=()
for name in abs labs llabs div ldiv lldiv imaxabs imaxdiv strtol strtoul strtoll strtoull strtoimax strtoumax atoi atol atoll wcstol wcstoul wcstoll wcstoull wcstoimax wcstoumax; do
  flags+=("-D${name}=orb_test_${name}")
done
for source in int_arithmetic strtoint; do
  "$cc" "${string_flags[@]}" -std=c11 -O2 -ffreestanding -Wall -Wextra -Werror \
    -I "$root/sdk/c/include" "${flags[@]}" -c "$root/sdk/c/$source.c" -o "$out/$source-imax.o"
done
"$cc" "${string_flags[@]}" -std=c11 -O2 -Wall -Wextra -Werror \
  "$root/tests/ports/intmax-host.c" "$out/assert-reference.o" "$out/int_arithmetic-imax.o" "$out/strtoint-imax.o" -o "$out/check-intmax"
"$out/check-intmax"

# Compare fixed C-locale wide conversions without interposing host symbols.
flags=()
for name in mblen mbtowc wctomb mbstowcs wcstombs mbsinit mbrtowc mbrlen wcrtomb mbsrtowcs wcsrtombs; do
  flags+=("-D${name}=orb_test_${name}")
done
"$cc" "${string_flags[@]}" -std=c11 -O2 -ffreestanding -Wall -Wextra -Werror \
  -I "$root/sdk/c/include" "${flags[@]}" -c "$root/sdk/c/mbascii.c" -o "$out/mbascii.o"
"$cc" "${string_flags[@]}" -std=c11 -O2 -ffreestanding -Wall -Wextra -Werror \
  -I "$root/sdk/c/include" -Dstrerror=orb_test_strerror \
  -c "$root/sdk/c/errno.c" -o "$out/mbascii-errno.o"
"$cc" "${string_flags[@]}" -std=c11 -O2 -Wall -Wextra -Werror \
  "$root/tests/ports/mbascii-host.c" "$out/assert-reference.o" "$out/mbascii.o" "$out/mbascii-errno.o" \
  -o "$out/check-mbascii"
"$out/check-mbascii"

# Compare wchar.h operations against the same C locale on the host.
flags=()
for name in btowc wctob wcslen wcscmp wcscoll wcsxfrm wcsncmp wcsspn wcscspn wcstok wcschr wcsrchr wcspbrk wcsstr wmemchr wmemcmp wcscpy wcsncpy wcscat wcsncat wmemcpy wmemmove wmemset; do
  flags+=("-D${name}=orb_test_${name}")
done
"$cc" "${string_flags[@]}" -std=c11 -O2 -ffreestanding -Wall -Wextra -Werror \
  -I "$root/sdk/c/include" "${flags[@]}" -c "$root/sdk/c/wchar.c" -o "$out/wchar.o"
"$cc" "${string_flags[@]}" -std=c11 -O2 -Wall -Wextra -Werror \
  "$root/tests/ports/wchar-host.c" "$out/assert-reference.o" "$out/wchar.o" -o "$out/check-wchar"
"$out/check-wchar"

# Wide predicates/mappings use the actual SDK byte classifier and conversion,
# not the host libc's narrow symbols. The fixture uses the host wide API.
flags=(-Dwctob=orb_test_wctob -Dstrcmp=orb_test_strcmp)
for name in alnum alpha blank cntrl digit graph lower print punct space upper xdigit; do
  flags+=("-Dis${name}=orb_test_is${name}" "-Disw${name}=orb_test_isw${name}")
done
flags+=(-Dtolower=orb_test_tolower -Dtoupper=orb_test_toupper
        -Dtowlower=orb_test_towlower -Dtowupper=orb_test_towupper
        -Dwctype=orb_test_wctype -Diswctype=orb_test_iswctype
        -Dwctrans=orb_test_wctrans -Dtowctrans=orb_test_towctrans)
"$cc" "${string_flags[@]}" -std=c11 -O2 -ffreestanding -Wall -Wextra -Werror \
  -I "$root/sdk/c/include" "${flags[@]}" -c "$root/sdk/c/wctype.c" -o "$out/wctype.o"
"$cc" "${string_flags[@]}" -std=c11 -O2 -Wall -Wextra -Werror \
  "$root/tests/ports/wctype-host.c" "$out/assert-reference.o" "$out/wctype.o" "$out/wchar.o" "$out/ctype.o" "$out/string.o" -o "$out/check-wctype"
"$out/check-wctype"

# Compare native formatting conventions without interposing the host locale API.
"$cc" "${string_flags[@]}" -std=c11 -O2 -ffreestanding -Wall -Wextra -Werror \
  -I "$root/sdk/c/include" -Dsetlocale=orb_test_setlocale -Dlocaleconv=orb_test_localeconv \
  -c "$root/sdk/c/locale.c" -o "$out/locale.o"
"$cc" "${string_flags[@]}" -std=c11 -O2 -Wall -Wextra -Werror \
  "$root/tests/ports/locale-host.c" "$out/assert-reference.o" "$out/locale.o" -o "$out/check-locale"
"$out/check-locale"

# Verify the SDK-specific deterministic sequence, not the host libc's rand.
"$cc" "${string_flags[@]}" -std=c11 -O2 -ffreestanding -Wall -Wextra -Werror \
  -I "$root/sdk/c/include" -Drand=orb_rand_host_next -Dsrand=orb_rand_host_seed \
  -c "$root/sdk/c/random.c" -o "$out/random.o"
"$cc" "${string_flags[@]}" -std=c11 -O2 -Wall -Wextra -Werror \
  "$root/tests/ports/rand-host.c" "$out/assert-reference.o" "$out/random.o" -o "$out/check-rand"
"$out/check-rand"

# Private names keep the fake kernel replies out of the host libc and ASan.
"$cc" "${string_flags[@]}" -std=c11 -O2 -ffreestanding -Wall -Wextra -Werror \
  -I "$root/sdk/c/include" -Dgetrandom=orb_test_getrandom -Dgetentropy=orb_test_getentropy \
  "$root/sdk/c/entropy.c" "$root/tests/ports/entropy-host.c" -o "$out/check-entropy"
"$out/check-entropy"

# Compare only the strftime contract. The adjacent strptime documentation
# has its own independent directive set.
LC_ALL=C sed -n '/Format the Orbita C-locale subset into out/,/^size_t strftime/p' "$root/sdk/c/include/time.h" \
  | LC_ALL=C sed -n '/Supported: /,/Bytes exclude NUL/p' \
  | LC_ALL=C grep -o '%[A-Za-z%]' | cut -c2 | LC_ALL=C sort > "$out/date-header-directives"
LC_ALL=C grep -o "case '[A-Za-z%]':" "$root/sdk/c/time_format.c" \
  | cut -c7 | LC_ALL=C sort > "$out/date-source-directives"
diff -u "$out/date-header-directives" "$out/date-source-directives"
# The public UTC ABI is independent of the host's extended struct tm.
"$cc" "${string_flags[@]}" -std=c11 -O2 -ffreestanding -Wall -Wextra -Werror \
  -I "$root/sdk/c/include" -Dtm=orb_c_tm -Dgmtime=orb_host_gmtime \
  -Dgmtime_r=orb_host_gmtime_r -Ddifftime=orb_host_difftime -Dtimegm=orb_host_timegm \
  -Dasctime=orb_host_asctime -Dasctime_r=orb_host_asctime_r \
  -c "$root/sdk/c/time_utc.c" -o "$out/time-utc.o"
"$cc" "${string_flags[@]}" -std=c11 -O2 -ffreestanding -Wall -Wextra -Werror \
  -I "$root/sdk/c/include" -Dtm=orb_c_tm -Dstrftime=orb_host_strftime \
  -c "$root/sdk/c/time_format.c" -o "$out/time-format.o"
"$cc" "${string_flags[@]}" -std=c11 -O2 -Wall -Wextra -Werror \
  "$root/tests/ports/time-host.c" "$out/assert-reference.o" "$out/time-utc.o" "$out/time-format.o" -o "$out/check-time"
"$out/check-time"

# Check the C SDK adapter, not the host libc's clock_gettime symbol.
"$cc" "${string_flags[@]}" -std=c11 -O2 -ffreestanding -Wall -Wextra -Werror \
  -I "$root/sdk/c/include" -Dclock_gettime=orb_test_clock_gettime -Dtimespec_get=orb_test_timespec_get \
  -c "$root/sdk/c/time_monotonic.c" -o "$out/time-monotonic.o"
"$cc" "${string_flags[@]}" -std=c11 -O2 -Wall -Wextra -Werror \
  -I "$root/sdk/c/include" -Dclock_gettime=orb_test_clock_gettime -Dtimespec_get=orb_test_timespec_get \
  -Dtime=orb_test_time -Dclock_getres=orb_test_clock_getres \
  "$root/tests/ports/time-monotonic-host.c" "$out/assert-reference.o" "$out/time-monotonic.o" \
  "$root/sdk/c/time_realtime.c" -o "$out/check-time-monotonic"
"$out/check-time-monotonic"

# Compare owned C strings without interposing on the host allocator.
"$cc" "${string_flags[@]}" -std=c11 -O2 -ffreestanding -Wall -Wextra -Werror \
  -I "$root/sdk/c/include" -Dstrdup=orb_host_strdup -Dstrndup=orb_host_strndup \
  -Dmalloc=orb_host_alloc -c "$root/sdk/c/string_alloc.c" -o "$out/string-alloc.o"
"$cc" "${string_flags[@]}" -std=c11 -O2 -fno-builtin -Wall -Wextra -Werror \
  "$root/tests/ports/string-alloc-host.c" "$out/assert-reference.o" "$out/string-alloc.o" -o "$out/check-owned-strings"
"$out/check-owned-strings"
