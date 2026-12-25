#!/usr/bin/env bash
# Exercise the real C SDK stream implementation with a counted host fd model.
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
out="$(mktemp -d)"
trap 'rm -rf -- "$out"' EXIT
cc="${CC:-cc}"
# Link assertion diagnostics from the host, not the freestanding runtime.
"$cc" -std=c11 -O2 -fPIC -Wall -Wextra -Werror \
  -c "$root/tests/ports/assert-reference-host.c" -o "$out/assert-reference.o"
rename=()
for name in stdin stdout stderr fopen fclose fread fwrite fputc fputs fgetc fgets ungetc ftell fseek fgetpos fsetpos rewind feof ferror clearerr fflush fabsl frexpl ldexpl; do
  rename+=("-D$name=orb_test_$name")
done
flags=()
if [[ "${ORBITA_TEST_SANITIZERS:-0}" == 1 ]]; then
  flags+=(-fsanitize=address,undefined -fno-omit-frame-pointer -no-pie)
fi
"$cc" -std=c11 -O2 -ffreestanding -Wall -Wextra -Werror "${flags[@]}" "${rename[@]}" \
  -I "$root/sdk/c/include" "$root/sdk/c/stdio_read.c" "$root/tests/ports/stdio-read-host.c" "$out/assert-reference.o" -o "$out/check"
# The host libc and its sanitizers must retain their own FILE handles.
check_stdio_symbols() {
  local symbols leaks
  symbols="$(nm -g --defined-only "$1")"
  leaks="$(printf '%s\n' "$symbols" | awk '$NF ~ /^(stdin|stdout|stderr|vfprintf|vprintf)$/ { print $NF }')"
  if [[ -n "$leaks" ]]; then
    printf 'Unprefixed host stdio symbols in %s:\n%s\n' "$1" "$leaks" >&2
    return 1
  fi
}
check_stdio_symbols "$out/check"
"$out/check"

# Isolate the SDK symbols so the reference still calls the host libc.
"$cc" -std=c11 -O2 -ffreestanding -Wall -Wextra -Werror "${flags[@]}" \
  -Dsnprintf=orb_test_snprintf -Dvsnprintf=orb_test_vsnprintf \
  -Dfabsl=orb_test_fabsl -Dfrexpl=orb_test_frexpl -Dldexpl=orb_test_ldexpl \
  -I "$root/sdk/c/include" \
  -c "$root/sdk/c/stdio_format.c" -o "$out/fmt.o"
"$cc" -std=c11 -O2 -Wall -Wextra -Werror "${flags[@]}" \
  "$out/fmt.o" "$root/tests/ports/stdio-format-host.c" "$out/assert-reference.o" -o "$out/fmt"
"$out/fmt"

# The console adapters use a fake stream and the SDK formatter.
rename=(-Dstdin=orb_test_stdin -Dstdout=orb_test_stdout -Dstderr=orb_test_stderr
        -Dprintf=orb_test_printf -Dvprintf=orb_test_vprintf
        -Dfprintf=orb_test_fprintf -Dvfprintf=orb_test_vfprintf -Dsprintf=orb_test_sprintf
        -Dvsprintf=orb_test_vsprintf -Dputs=orb_test_puts -Dputchar=orb_test_putchar
        -Dgetchar=orb_test_getchar -Dperror=orb_test_perror
        -Dfwrite=orb_test_fwrite -Dfputc=orb_test_fputc -Dfputs=orb_test_fputs
        -Dfgetc=orb_test_fgetc -Dsnprintf=orb_test_snprintf -Dvsnprintf=orb_test_vsnprintf
        -Dfabsl=orb_test_fabsl -Dfrexpl=orb_test_frexpl -Dldexpl=orb_test_ldexpl)
"$cc" -std=c11 -O2 -fno-builtin -Wall -Wextra -Werror "${flags[@]}" "${rename[@]}" \
  -I "$root/sdk/c/include" "$root/sdk/c/stdio_print.c" "$root/sdk/c/stdio_format.c" \
  "$root/tests/ports/stdio-print-host.c" "$out/assert-reference.o" -o "$out/print"
check_stdio_symbols "$out/print"
"$out/print"
