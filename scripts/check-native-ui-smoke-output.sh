#!/usr/bin/env bash
# Host-only check that a rejected output collision does not start QEMU.
set -euo pipefail
repo="$(cd "$(dirname "$0")/.." && pwd)"
tmp="$(mktemp -d)"
trap 'rm -rf -- "$tmp"' EXIT
mkdir -- "$tmp/old run"
printf 'existing output\r\n' > "$tmp/old run/proof.txt"
printf 'existing file\r\n' > "$tmp/old file"
printf 'placeholder required before output validation\n' > "$tmp/input"
cat > "$tmp/qemu" <<'QEMU'
#!/usr/bin/env bash
touch "$0.started"
exit 77
QEMU
chmod +x "$tmp/qemu"

for out in "$tmp/old run" "$tmp/old file"; do
  rc=0
  bash "$repo/scripts/qemu-native-ui-smoke.sh" about \
    "$tmp/input" "$tmp/input" "$tmp/qemu" "$tmp/input" "$tmp/input" "$out" \
    >"$tmp/stdout" 2>"$tmp/stderr" || rc=$?
  [[ "$rc" == 2 ]]
  grep -Fq "Cannot create a fresh output directory: $out" "$tmp/stderr"
  [[ ! -e "$tmp/qemu.started" ]]
done
cmp "$tmp/old run/proof.txt" <(printf 'existing output\r\n')
cmp "$tmp/old file" <(printf 'existing file\r\n')
[[ ! -e "$tmp/old run/esp" ]]
echo ORBITA_NATIVE_UI_OUTPUT_COLLISION_PASS
