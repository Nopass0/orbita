#!/usr/bin/env bash
# Exercise process-local cwd and the POSIX path helpers against a fake tree.
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
out="$(mktemp -d)"
trap 'rm -rf -- "$out"' EXIT
cc="${CC:-cc}"
# Link assertion diagnostics from the host, not the freestanding runtime.
"$cc" -std=c11 -O2 -fPIC -Wall -Wextra -Werror \
  -c "$root/tests/ports/assert-reference-host.c" -o "$out/assert-reference.o"
flags=()
if [[ "${ORBITA_TEST_SANITIZERS:-0}" == 1 ]]; then
  flags=(-fsanitize=address,undefined -fno-sanitize-recover=all -fno-omit-frame-pointer -fno-pie -no-pie)
fi
rename=()
for name in getcwd chdir mkdir unlink rmdir stat lstat chmod remove rename access \
  symlink readlink truncate ftruncate fsync fdatasync mkdirat unlinkat renameat \
  fstatat faccessat symlinkat readlinkat link linkat fchmodat fchownat \
  chown lchown _exit sleep getpid isatty; do
  rename+=("-D$name=orb_test_$name")
done
"$cc" "${flags[@]}" -std=c11 -O2 -ffreestanding -Wall -Wextra -Werror \
  -I "$root/sdk/c/include" "${rename[@]}" -c "$root/sdk/c/cwd.c" -o "$out/cwd.o"
"$cc" "${flags[@]}" -std=c11 -O2 -ffreestanding -Wall -Wextra -Werror \
  -I "$root/sdk/c/include" "${rename[@]}" -c "$root/sdk/c/paths.c" -o "$out/paths.o"
"$cc" "${flags[@]}" -std=c11 -O2 -ffreestanding -Wall -Wextra -Werror \
  -I "$root/sdk/c/include" "${rename[@]}" -c "$root/sdk/c/unistd.c" -o "$out/unistd.o"
"$cc" "${flags[@]}" -std=c11 -O2 -ffreestanding -Wall -Wextra -Werror \
  -I "$root/sdk/c/include" "${rename[@]}" -c "$root/sdk/c/at_paths.c" -o "$out/at_paths.o"
"$cc" "${flags[@]}" -std=c11 -O2 -Wall -Wextra -Werror \
  -I "$root/sdk/c/include" -I "$root/sdk/c" "${rename[@]}" \
  "$root/tests/ports/cwd-host.c" "$out/assert-reference.o" "$out/cwd.o" "$out/paths.o" "$out/unistd.o" \
  "$out/at_paths.o" -o "$out/check"
"$out/check"
