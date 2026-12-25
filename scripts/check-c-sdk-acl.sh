#!/usr/bin/env bash
# Host check for the C access-ACL facade.
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
out="$(mktemp -d)"
trap 'rm -rf -- "$out"' EXIT
cc="${CC:-cc}"
# Keep the SDK assertion diagnostic active in this host-only fixture.
"$cc" -std=c11 -O2 -Wall -Wextra -Werror \
  -c "$root/tests/ports/assert-reference-host.c" -o "$out/assert-reference.o"
rename=()
for name in acl_init acl_create_entry acl_get_entry acl_get_tag_type acl_set_tag_type \
  acl_get_qualifier acl_set_qualifier acl_get_permset acl_set_permset acl_add_perm \
  acl_clear_perms acl_free acl_get_file acl_set_file; do
  rename+=("-D$name=orb_test_$name")
done
"$cc" -std=c11 -O2 -ffreestanding -Wall -Wextra -Werror \
  -I "$root/sdk/c/include" "${rename[@]}" \
  "$root/sdk/c/acl.c" "$root/tests/ports/acl-host.c" \
  "$out/assert-reference.o" -o "$out/check"
"$out/check"
