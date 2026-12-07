#!/usr/bin/env bash
# Exercise the real C SDK stream implementation with a counted host fd model.
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
out="$(mktemp -d)"
trap 'rm -rf -- "$out"' EXIT
cc="${CC:-cc}"
rename=()
for name in fopen fclose fread fwrite fputc fputs fgetc fgets ungetc ftell fseek fgetpos fsetpos rewind feof ferror clearerr; do
  rename+=("-D$name=orb_test_$name")
done
flags=()
if [[ "${ORBITA_TEST_SANITIZERS:-0}" == 1 ]]; then
  flags+=(-fsanitize=address,undefined -fno-omit-frame-pointer -no-pie)
fi
"$cc" -std=c11 -O2 -ffreestanding -Wall -Wextra -Werror "${flags[@]}" "${rename[@]}" \
  -I "$root/sdk/c/include" "$root/sdk/c/stdio_read.c" "$root/tests/ports/stdio-read-host.c" -o "$out/check"
"$out/check"

# Isolate the SDK symbols so the reference still calls the host libc.
"$cc" -std=c11 -O2 -ffreestanding -Wall -Wextra -Werror "${flags[@]}" \
  -Dsnprintf=orb_test_snprintf -Dvsnprintf=orb_test_vsnprintf -I "$root/sdk/c/include" \
  -c "$root/sdk/c/stdio_format.c" -o "$out/fmt.o"
"$cc" -std=c11 -O2 -Wall -Wextra -Werror "${flags[@]}" \
  "$out/fmt.o" "$root/tests/ports/stdio-format-host.c" -o "$out/fmt"
"$out/fmt"
