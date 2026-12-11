#!/usr/bin/env bash
# Exercise the cooperative C11 thread subset with renamed SDK symbols.
set -euo pipefail
case "$(uname -s)" in
  MINGW*|MSYS*|CYGWIN*)
    echo "C threads host test skipped on Windows: the switch follows the SysV ABI"
    exit 0
    ;;
esac
root="$(cd "$(dirname "$0")/.." && pwd)"
out="$(mktemp -d)"
trap 'rm -rf -- "$out"' EXIT
cc="${CC:-cc}"
flags=()
if [[ "${ORBITA_TEST_SANITIZERS:-0}" == 1 ]]; then
  flags=(-fsanitize=address,undefined -fno-sanitize-recover=all -fno-omit-frame-pointer -fno-pie -no-pie)
fi
rename=()
for name in thrd_create thrd_join thrd_detach thrd_equal thrd_current thrd_exit \
  thrd_sleep thrd_yield mtx_init mtx_lock mtx_trylock mtx_unlock mtx_destroy \
  cnd_init cnd_signal cnd_broadcast cnd_wait cnd_destroy call_once \
  tss_create tss_get tss_set tss_delete; do
  rename+=("-D$name=orb_test_$name")
done
"$cc" "${flags[@]}" -std=c11 -O2 -ffreestanding -Wall -Wextra -Werror \
  -I "$root/sdk/c/include" "${rename[@]}" -c "$root/sdk/c/threads.c" -o "$out/threads.o"
"$cc" "${flags[@]}" -std=c11 -O2 -Wall -Wextra -Werror \
  "$root/tests/ports/threads-host.c" "$out/threads.o" -o "$out/check"
"$out/check"
