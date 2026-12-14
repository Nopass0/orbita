#!/usr/bin/env bash
# Exercise open/openat/fcntl, poll and select over a counted token model.
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
out="$(mktemp -d)"
trap 'rm -rf -- "$out"' EXIT
cc="${CC:-cc}"
flags=()
if [[ "${ORBITA_TEST_SANITIZERS:-0}" == 1 ]]; then
  flags=(-fsanitize=address,undefined -fno-sanitize-recover=all -fno-omit-frame-pointer -fno-pie -no-pie)
fi
rename=(-Dopen=orb_test_open -Dopenat=orb_test_openat -Dfcntl=orb_test_fcntl
        -Dpoll=orb_test_poll -Dselect=orb_test_select)
"$cc" "${flags[@]}" -std=c11 -O2 -ffreestanding -Wall -Wextra -Werror \
  -I "$root/sdk/c/include" "${rename[@]}" -c "$root/sdk/c/open.c" -o "$out/open.o"
"$cc" "${flags[@]}" -std=c11 -O2 -ffreestanding -Wall -Wextra -Werror \
  -I "$root/sdk/c/include" "${rename[@]}" -c "$root/sdk/c/poll.c" -o "$out/poll.o"
"$cc" "${flags[@]}" -std=c11 -O2 -ffreestanding -Wall -Wextra -Werror \
  -I "$root/sdk/c/include" "${rename[@]}" -c "$root/sdk/c/select.c" -o "$out/select.o"
"$cc" "${flags[@]}" -std=c11 -O2 -ffreestanding -Wall -Wextra -Werror \
  -I "$root/sdk/c/include" -c "$root/tests/ports/pipe-platform-stub.c" \
  -o "$out/pipe-stub.o"
"$cc" "${flags[@]}" -std=c11 -O2 -fno-builtin -Wall -Wextra -Werror \
  -I "$root/sdk/c/include" -I "$root/sdk/c" "${rename[@]}" \
  "$root/tests/ports/open-host.c" "$out/open.o" "$out/poll.o" "$out/select.o" \
  "$out/pipe-stub.o" -o "$out/check"
"$out/check"
