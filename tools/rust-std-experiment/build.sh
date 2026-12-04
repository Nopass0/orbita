#!/usr/bin/env bash
# Build a disposable standard library and an ordinary Rust Cargo program.
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
[[ $# = 1 ]] || { echo 'Usage: build.sh NEW_OUTPUT_DIRECTORY' >&2; exit 2; }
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
cp -R "$here/fixture" "$out/fixture"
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
(out / "orbita.json").write_text(json.dumps(target, indent=2)+"\n")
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
add(std / "fs/mod.rs", '    target_os = "uefi" => {',
    '    target_os = "orbita" => {\n        mod orbita;\n        use orbita as imp;\n    }\n')
fs = std / "fs"
overlay = (fs / "unsupported.rs").read_text()
def replace_one(source, original, replacement):
    if source.count(original) != 1:
        raise SystemExit(f"unexpected upstream fs anchor: {original}")
    return source.replace(original, replacement, 1)
overlay = replace_one(overlay, 'pub struct File(!);', 'pub struct File(crate::num::NonZeroU64);')
overlay = replace_one(overlay, '    pub(super) nofollow: bool,', '''    read: bool,
    write: bool,
    append: bool,
    truncate: bool,
    create: bool,
    create_new: bool,
    pub(super) nofollow: bool,''')
overlay = replace_one(overlay, """impl Drop for File {
    fn drop(&mut self) {
        self.0
    }
}""", '''impl Drop for File {
    fn drop(&mut self) {
        // SAFETY: the opaque token is owned and is consumed exactly once.
        let _ = unsafe { __orbita_request(FD_CLOSE, self.0.get(), 0, 0) };
    }
}''')
start = overlay.index('impl OpenOptions {')
end = overlay.index('impl DirBuilder {', start)
overlay = overlay[:start] + (here / "pal/file_read.rs").read_text() + "\n" + overlay[end:]
start = overlay.index('impl fmt::Debug for File {')
end = overlay.index('pub fn readdir(', start)
second_debug = overlay.index('impl fmt::Debug for File {', start + 1)
overlay = overlay[:second_debug] + overlay[end:]
(fs / "orbita.rs").write_text(overlay)
PY
cat > "$out/rustc-orbita" <<'WRAP'
#!/usr/bin/env bash
set -euo pipefail
exec "$ORBITA_PINNED_RUSTC" --sysroot "$ORBITA_SYSROOT" "$@"
WRAP
chmod +x "$out/rustc-orbita"
export ORBITA_PINNED_RUSTC="$rustc_path" ORBITA_SYSROOT="$sysroot" RUSTC="$out/rustc-orbita" CARGO_TARGET_DIR="$out/target"
unset CARGO_ENCODED_RUSTFLAGS RUSTFLAGS
cd "$out/fixture"
"$cargo_path" rustc --locked --release --target "$out/orbita.json" \
  -Z json-target-spec -Z build-std=std,panic_abort -Z build-std-features=compiler-builtins-mem \
  -- -Dwarnings -Zcrate-attr=feature\(restricted_std\) -Clink-arg=-T"$here/app.ld" -Clink-arg=-u_start
