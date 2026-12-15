#!/usr/bin/env bash
# Host check for the C file-capability facade.
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
out="$(mktemp -d)"
trap 'rm -rf -- "$out"' EXIT
cc="${CC:-cc}"
rename=()
for name in cap_get_file cap_set_file cap_get_proc cap_set_proc cap_get_flag cap_set_flag cap_clear cap_free \
  cap_get_bound cap_drop_bound cap_get_ambient cap_set_ambient cap_reset_ambient capget capset prctl; do
  rename+=("-D$name=orb_test_$name")
done
"$cc" -std=c11 -O2 -ffreestanding -Wall -Wextra -Werror \
  -I "$root/sdk/c/include" -c "$root/sdk/c/assert.c" -o "$out/assert.o"
"$cc" -std=c11 -O2 -ffreestanding -Wall -Wextra -Werror \
  -I "$root/sdk/c/include" -c "$root/tests/ports/assert-platform-stub.c" \
  -o "$out/assert-platform.o"
"$cc" -std=c11 -O2 -ffreestanding -Wall -Wextra -Werror \
  -I "$root/sdk/c/include" "${rename[@]}" \
  "$root/sdk/c/cap.c" "$root/sdk/c/prctl.c" "$root/tests/ports/cap-host.c" \
  "$out/assert.o" "$out/assert-platform.o" -o "$out/check"
"$out/check"
