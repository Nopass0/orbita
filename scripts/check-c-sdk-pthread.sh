#!/usr/bin/env bash
# Exercise pthread cancellation and timed waits with the C11 runtime.
set -euo pipefail
case "$(uname -s)" in
  MINGW*|MSYS*|CYGWIN*)
    echo "C pthread host test skipped on Windows: the switch follows the SysV ABI"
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
renames=()
for name in thrd_create thrd_join thrd_detach thrd_equal thrd_current thrd_exit \
  thrd_sleep thrd_yield mtx_init mtx_lock mtx_trylock mtx_unlock mtx_destroy \
  cnd_init cnd_signal cnd_broadcast cnd_wait cnd_destroy call_once \
  tss_create tss_get tss_set tss_delete; do
  renames+=("-D$name=orb_test_$name")
done
for name in pthread_attr_init pthread_attr_destroy pthread_attr_setdetachstate \
  pthread_attr_getdetachstate pthread_attr_setstacksize pthread_attr_getstacksize \
  pthread_create pthread_join pthread_detach pthread_exit pthread_self pthread_equal \
  pthread_mutex_init pthread_mutex_destroy pthread_mutex_lock pthread_mutex_trylock \
  pthread_mutex_unlock pthread_mutexattr_init pthread_mutexattr_destroy \
  pthread_mutexattr_settype pthread_mutexattr_gettype pthread_cond_init \
  pthread_cond_destroy pthread_cond_wait pthread_cond_timedwait pthread_cond_signal \
  pthread_cond_broadcast pthread_condattr_init pthread_condattr_destroy \
  pthread_condattr_setclock pthread_condattr_getclock pthread_once pthread_cancel \
  pthread_setcancelstate pthread_setcanceltype pthread_testcancel \
  __pthread_cleanup_push __pthread_cleanup_pop pthread_key_create \
  pthread_key_delete pthread_setspecific pthread_getspecific; do
  renames+=("-D$name=orb_test_$name")
done
"$cc" "${flags[@]}" -std=c11 -O2 -ffreestanding -Wall -Wextra -Werror \
  -I "$root/sdk/c/include" "${renames[@]}" -c "$root/sdk/c/threads.c" -o "$out/threads.o"
"$cc" "${flags[@]}" -std=c11 -O2 -ffreestanding -Wall -Wextra -Werror \
  -I "$root/sdk/c/include" "${renames[@]}" -Dclock_gettime=orb_test_clock_gettime \
  -c "$root/sdk/c/pthread.c" -o "$out/pthread.o"
"$cc" "${flags[@]}" -std=c11 -O2 -ffreestanding -Wall -Wextra -Werror \
  -I "$root/sdk/c/include" -c "$root/sdk/c/assert.c" -o "$out/assert.o"
"$cc" "${flags[@]}" -std=c11 -O2 -ffreestanding -Wall -Wextra -Werror \
  -I "$root/sdk/c/include" -c "$root/tests/ports/assert-platform-stub.c" \
  -o "$out/assert-platform.o"
"$cc" "${flags[@]}" -std=c11 -O2 -Wall -Wextra -Werror \
  -I "$root/sdk/c/include" "${renames[@]}" -Dclock_gettime=orb_test_clock_gettime \
  "$root/tests/ports/pthread-cancel-host.c" \
  "$out/threads.o" "$out/pthread.o" "$out/assert.o" "$out/assert-platform.o" \
  -o "$out/check"
"$out/check"
printf '%s\n' 'pthread: cancel state/type, cleanup handlers, timedwait signal and timeout'
