#!/usr/bin/env bash
# Build a disposable standard library and an ordinary Rust Cargo program.
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
[[ $# = 1 || ( $# = 2 && $2 = --serde ) ]] || {
  echo 'Usage: build.sh NEW_OUTPUT_DIRECTORY [--serde]' >&2; exit 2;
}
fixture=fixture
if [[ ${2:-} = --serde ]]; then fixture=fixture-serde; fi
mkdir "$1"
out="$(cd "$1" && pwd)"
rustc_path="$(rustup which --toolchain nightly rustc)"
cargo_path="$(rustup which --toolchain nightly cargo)"
"$rustc_path" -vV | grep -Fx 'commit-hash: 5989b83b125120725b75332ca63d15fe93c912dd'
real="$("$rustc_path" --print sysroot)"
[[ -d "$real/lib/rustlib/src/rust/library/std" ]]
sysroot="$out/sysroot"
mkdir -p "$sysroot/lib/rustlib/src/rust"
for file in "$real"/lib/*; do
  [[ "$(basename "$file")" == rustlib ]] || ln -s "$file" "$sysroot/lib/"
done
for file in "$real"/lib/rustlib/*; do
  [[ "$(basename "$file")" == src ]] || ln -s "$file" "$sysroot/lib/rustlib/"
done
cp -a "$real/lib/rustlib/src/rust/library" "$sysroot/lib/rustlib/src/rust/"
cp -R "$here/$fixture" "$out/fixture"
lib="$sysroot/lib/rustlib/src/rust/library"
"$rustc_path" -Z unstable-options --print target-spec-json --target x86_64-unknown-none > "$out/base-target.json"
python3 - "$out" "$lib" "$here" <<'PY'
import json
import pathlib
import shutil
import sys

out, lib, here = map(pathlib.Path, sys.argv[1:])
target = json.loads((out / "base-target.json").read_text())
target.update({"os": "orbita", "singlethread": True, "code-model":"small", "position-independent-executables":False, "static-position-independent-executables":False, "relocation-model":"static"})
target["metadata"] = {"description":"Experimental x86_64 Orbita native userspace","host_tools":False,"tier":3}
(out / "x86_64-orbita.json").write_text(json.dumps(target, indent=2)+"\n")
std = lib / "std" / "src" / "sys"

def add(path, needle, patch):
    text = path.read_text()
    if text.count(needle) != 1:
        raise SystemExit(f"unexpected upstream anchor in {path}")
    path.write_text(text.replace(needle, patch + needle, 1))

add(std / "alloc/mod.rs", "    target_os = \"uefi\" => {",
    '    target_os = "orbita" => {\n        mod orbita;\n        use orbita as imp;\n    }\n')
add(std / "stdio/mod.rs", '    target_os = "uefi" => {',
    '    target_os = "orbita" => {\n        mod orbita;\n        pub use orbita::*;\n    }\n')
add(std / "thread_local/mod.rs", '        target_os = "uefi",\n        target_os = "zkvm",', '        target_os = "orbita",\n')
add(std / "io/error/mod.rs", '    target_os = "uefi" => {',
    '    target_os = "orbita" => {\n        mod orbita;\n        pub use orbita::*;\n    }\n')
shutil.copyfile(here / "pal/error.rs", std / "io/error/orbita.rs")
add(std / "exit.rs", '        target_os = "hermit" => unsafe { hermit_abi::exit(code) },',
    '        target_os = "orbita" => {\n            unsafe extern "C" { fn __orbita_app_exit(code: i32) -> !; }\n            unsafe { __orbita_app_exit(code) }\n        }\n')
add(std / "random/mod.rs", '    _ => {}',
    '    target_os = "orbita" => {\n        mod orbita;\n        pub use orbita::fill_bytes;\n    }\n')
shutil.copyfile(here / "pal/random.rs", std / "random/orbita.rs")
add(std / "thread_local/mod.rs", '            target_os = "uefi",\n            target_os = "zkvm",',
    '            target_os = "orbita",\n')
shutil.copyfile(here / "pal/runtime.rs", std / "alloc/orbita.rs")
shutil.copyfile(here / "pal/stdio.rs", std / "stdio/orbita.rs")
PY
cat > "$out/rustc-orbita" <<'WRAP'
#!/usr/bin/env bash
set -euo pipefail
extra=()
if [[ "$ORBITA_STD_FIXTURE" = fixture-serde ]]; then
  # These library crates use the experimental target's restricted std.
  # Do not pass this opt-in to core/std or to host-side derive macros.
  crate=
  target=
  args=("$@")
  for ((i=0; i+1<${#args[@]}; i++)); do
    case "${args[i]}" in
      --crate-name) crate=${args[i+1]} ;;
      --target) target=${args[i+1]} ;;
    esac
  done
  if [[ "$target" = "$ORBITA_STD_TARGET" && ( "$crate" = serde || "$crate" = serde_core ) ]]; then
    extra+=('-Zcrate-attr=feature(restricted_std)')
  fi
fi
exec "$ORBITA_PINNED_RUSTC" --sysroot "$ORBITA_SYSROOT" "${extra[@]}" "$@"
WRAP
chmod +x "$out/rustc-orbita"
export ORBITA_PINNED_RUSTC="$rustc_path" ORBITA_SYSROOT="$sysroot" RUSTC="$out/rustc-orbita" CARGO_TARGET_DIR="$out/target"
unset CARGO_ENCODED_RUSTFLAGS RUSTFLAGS
cd "$out/fixture"
export ORBITA_STD_FIXTURE="$fixture" ORBITA_STD_TARGET="$out/x86_64-orbita.json"
"$cargo_path" rustc --locked --release --target "$out/x86_64-orbita.json" \
  -Z json-target-spec -Z build-std=std,panic_abort -Z build-std-features=compiler-builtins-mem \
  -- -Dwarnings -Zcrate-attr=feature\(restricted_std\) -Clink-arg=-T"$here/app.ld" -Clink-arg=-u_start
