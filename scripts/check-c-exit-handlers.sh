#!/usr/bin/env bash
set -euo pipefail
scratch=$(mktemp -d)
trap 'rm -rf -- "$scratch"' EXIT
cc -std=c11 -O2 -ffreestanding -Wall -Wextra -Werror -fsanitize=undefined -I sdk/c/include \
  -Datexit=test_atexit -D_Exit=test__Exit -Dexit=test_exit -c sdk/c/exit_handlers.c -o "$scratch/handlers.o"
cc -std=c11 -O2 -Wall -Wextra -Werror -fsanitize=undefined tests/ports/exit-handlers-host.c "$scratch/handlers.o" -o "$scratch/test"
"$scratch/test"
cc -std=c11 -ffreestanding -Wall -Wextra -Werror -I sdk/c/include -c sdk/c/runtime.c -o "$scratch/legacy.o"
cc -std=c11 -ffreestanding -Wall -Wextra -Werror -I sdk/c/include -DORBITA_C_START_ATEXIT -c sdk/c/runtime.c -o "$scratch/c-app.o"
if nm -u "$scratch/legacy.o" | grep -q orb_c_drain_exit_handlers; then exit 1; fi
nm -u "$scratch/c-app.o" | grep 'U orb_c_drain_exit_handlers'
printf '#include <stdlib.h>\nint f() { return atexit(nullptr); }\n' | c++ -std=c++17 -ffreestanding -Wall -Wextra -Werror -I sdk/c/include -x c++ -fsyntax-only -
echo PORTS_332_HOST_PASS
