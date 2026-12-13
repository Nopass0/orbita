#!/usr/bin/env bash
# Exercise the freestanding setjmp/longjmp and signal/raise subset on the host.
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
out="$(mktemp -d)"
trap 'rm -rf -- "$out"' EXIT
cc="${CC:-cc}"

flags=()
if [[ "${ORBITA_TEST_SANITIZERS:-0}" == 1 ]]; then
  flags=(-fsanitize=address,undefined -fno-sanitize-recover=all -fno-omit-frame-pointer -fno-pie -no-pie)
fi

# The host fixture keeps the public names, so rename the SDK definitions it
# links against instead of interposing on the host C library.
renames=(-Dsetjmp=orb_test_setjmp -Dlongjmp=orb_test_longjmp
         -Dsignal=orb_test_signal -Draise=orb_test_raise
         -Dgetpid=orb_test_getpid -Dabort=orb_test_abort
         -Dthrd_sleep=orb_test_thrd_sleep)

"$cc" "${flags[@]}" -std=c11 -O2 -ffreestanding -Wall -Wextra -Werror \
  -I "$root/sdk/c/include" "${renames[@]}" -c "$root/sdk/c/setjmp.c" -o "$out/setjmp.o"
"$cc" "${flags[@]}" -std=c11 -O2 -ffreestanding -Wall -Wextra -Werror \
  -I "$root/sdk/c/include" "${renames[@]}" -c "$root/sdk/c/signal.c" -o "$out/signal.o"
"$cc" "${flags[@]}" -std=c11 -O2 -ffreestanding -Wall -Wextra -Werror \
  -I "$root/sdk/c/include" -c "$root/sdk/c/errno.c" -o "$out/errno.o"
"$cc" "${flags[@]}" -std=c11 -O2 -ffreestanding -Wall -Wextra -Werror \
  -I "$root/sdk/c/include" "${renames[@]}" -c "$root/sdk/c/assert.c" -o "$out/assert.o"
"$cc" "${flags[@]}" -std=c11 -O2 -ffreestanding -Wall -Wextra -Werror \
  -I "$root/sdk/c/include" -c "$root/tests/ports/assert-platform-stub.c" \
  -o "$out/assert-platform.o"
"$cc" "${flags[@]}" -std=c11 -O2 -Wall -Wextra -Werror \
  -I "$root/sdk/c/include" "$root/tests/ports/setjmp-host.c" \
  "$out/setjmp.o" "$out/signal.o" "$out/errno.o" "$out/assert.o" \
  "$out/assert-platform.o" -o "$out/check-setjmp"
"$out/check-setjmp"
printf '%s\n' 'setjmp/signal: round trips, zero to one, nested jumps, volatile locals, deep frames, handlers, ignore and invalid signals'
