#!/usr/bin/env bash
# Exercise socket/bind/connect/listen/accept and sockaddr_in over ABI mocks.
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
out="$(mktemp -d)"
trap 'rm -rf -- "$out"' EXIT
cc="${CC:-cc}"
flags=()
if [[ "${ORBITA_TEST_SANITIZERS:-0}" == 1 ]]; then
  flags=(-fsanitize=address,undefined -fno-sanitize-recover=all -fno-omit-frame-pointer -fno-pie -no-pie)
fi
rename=(-Dsocket=orb_test_socket -Dbind=orb_test_bind -Dconnect=orb_test_connect
        -Dlisten=orb_test_listen -Daccept=orb_test_accept
        -Dgetsockname=orb_test_getsockname -Dgetpeername=orb_test_getpeername
        -Dshutdown=orb_test_shutdown -Dinet_addr=orb_test_inet_addr
        -Dinet_aton=orb_test_inet_aton -Dinet_ntoa=orb_test_inet_ntoa)
"$cc" "${flags[@]}" -std=c11 -O2 -ffreestanding -Wall -Wextra -Werror \
  -I "$root/sdk/c/include" "${rename[@]}" -c "$root/sdk/c/socket.c" -o "$out/socket.o"
"$cc" "${flags[@]}" -std=c11 -O2 -ffreestanding -Wall -Wextra -Werror \
  -I "$root/sdk/c/include" "${rename[@]}" -c "$root/sdk/c/socket6.c" -o "$out/socket6.o"
"$cc" "${flags[@]}" -std=c11 -O2 -ffreestanding -Wall -Wextra -Werror \
  -I "$root/sdk/c/include" "${rename[@]}" -c "$root/sdk/c/inet.c" -o "$out/inet.o"
"$cc" "${flags[@]}" -std=c11 -O2 -fno-builtin -Wall -Wextra -Werror \
  -I "$root/sdk/c/include" "${rename[@]}" \
  "$root/tests/ports/socket-host.c" "$out/socket.o" "$out/socket6.o" "$out/inet.o" \
  -o "$out/check"
"$out/check"
