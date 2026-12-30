"""Build an ordinary Rust binary with Orbita's native, upstream Rust sysroot."""
import argparse
import hashlib
import os
from pathlib import Path
import shutil
import struct
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parents[1]
PORT = ROOT / "sdk/rust-std"
TARGET = ROOT / "targets/x86_64-unknown-orbita.json"
REVISION = "064405c5f7fbc7d41aa30b45da1e45a85777bd58"


def start_tool(operation, command, *, stage, **kwargs):
    """Run a tool without a shell and identify it if process creation fails."""
    try:
        return operation(command, **kwargs)
    except FileNotFoundError as error:
        raise ValueError(f"{stage}: cannot start {os.fspath(command[0])!r}: {error}") from error


def resolve_compiler(env, platform, *, which=shutil.which, is_file=Path.is_file):
    """Resolve the compiler without changing the caller's PATH or installing tools."""
    override = env.get("ORBITA_CC")
    windows = platform == "win32"
    default = "clang.exe" if windows else "clang" if platform == "darwin" else "cc"
    compiler = which(default if override is None else override) if override != "" else None
    if compiler:
        return compiler
    if override is not None:
        raise ValueError(
            f"ORBITA_CC={override!r} is not a usable executable; "
            "set it to a compiler executable (not a command line), or unset it"
        )
    if windows:
        # LLVM's Windows installer can leave clang out of PATH. Prefer the
        # native Program Files directory when Python is a 32-bit process.
        for root in dict.fromkeys(env.get(name) for name in
                                  ("ProgramW6432", "ProgramFiles", "ProgramFiles(x86)")):
            if root:
                candidate = Path(root) / "LLVM" / "bin" / "clang.exe"
                if candidate.is_absolute() and is_file(candidate):
                    return os.fspath(candidate)
        raise ValueError(
            "C compiler 'clang.exe' was not found in PATH or Program Files/LLVM/bin. "
            "Install LLVM for Windows or set ORBITA_CC to the full path to clang.exe."
        )
    raise ValueError(f"C compiler {default!r} was not found in PATH; install it or set ORBITA_CC")


def sources(cache):
    version = start_tool(subprocess.check_output, ["rustc", "-vV"],
                         stage="check pinned Rust compiler", text=True)
    if f"commit-hash: {REVISION}" not in version.splitlines():
        raise ValueError("this rust-src port requires nightly-2026-12-03; select that toolchain with rustup")
    # A checkout may have converted this textual patch to CRLF. The
    # pinned rust-src archive uses LF; apply and cache the canonical bytes.
    patch = (PORT / "platform.patch").read_bytes().replace(b"\r\n", b"\n")
    key = hashlib.sha256(REVISION.encode() + patch).hexdigest()[:20]
    source = cache / ("library-" + key)
    if source.is_dir():
        return source
    sysroot = start_tool(subprocess.check_output, ["rustc", "--print", "sysroot"],
                         stage="locate rust-src", text=True).strip()
    original = Path(sysroot) / "lib/rustlib/src/rust/library"
    if not (original / "Cargo.lock").is_file():
        raise ValueError("install rust-src for the selected toolchain")
    with tempfile.TemporaryDirectory(dir=cache) as tmp:
        staged = Path(tmp) / "library"
        shutil.copytree(original, staged)
        # A private git directory makes paths relative to the copied source even
        # when the destination lives in another Git working tree.
        start_tool(subprocess.run, ["git", "init", "-q"], stage="prepare a private rust-src tree",
                   cwd=staged, check=True)
        start_tool(
            subprocess.run, ["git", "-c", "core.autocrlf=false", "apply", "--whitespace=nowarn", "-"],
            stage="patch rust-src for Orbita", input=patch, cwd=staged, check=True,
        )
        shutil.rmtree(staged / ".git")
        try:
            staged.rename(source)
        except OSError:
            if not source.is_dir():  # another builder may have just published it
                raise
    return source


def check_layout(image):
    """Validate a direct ORBIMG v1 with the three regions emitted by app.ld."""
    if len(image) < 64 or image[:8] != b"ORBIMG\x01\x01":
        raise ValueError("expected a native x86-64 ORBIMG")
    entry, count = struct.unpack_from("<II", image, 8)
    code, initialized, code_size, rx = struct.unpack_from("<4I", image, 16)
    data, stored, memory, rw = struct.unpack_from("<4I", image, 32)
    heap, backed, size, heap_flags = struct.unpack_from("<4I", image, 48)
    if count != 3 or code or initialized != code_size or rx != 5 or entry >= initialized:
        raise ValueError("invalid executable region or entry point")
    if (data != code_size or data % 4096 or rw != 6 or not 0 < stored <= memory
            or len(image) != 64 + initialized + stored):
        raise ValueError("invalid data region or file length")
    if (backed or heap_flags != 6 or heap % 0x100000 or not 0x300000 <= heap <= 0xe00000
            or (heap + size != 0xf00000 and (heap, size) != (0x300000, 0x400000))):
        raise ValueError("invalid initial heap")
    if data + memory > heap:
        raise ValueError("application image overlaps reserved memory")


def image_link_args(script):
    """Cargo does not watch scripts passed to the linker. Key the final link by the script bytes."""
    digest = hashlib.sha256(script.read_bytes()).hexdigest()
    return ["-Clink-arg=--oformat=binary", "-Clink-arg=--defsym=__orb_layout_" + digest + "=1",
            "-Clink-arg=-T" + str(script)]


def runtime_objects(cache, cc, units, headers):
    """Share immutable C objects between apps, including concurrent packers."""
    # The linker script puts these objects before __orb_preempt_start. If the
    # timer thunk itself is preemptible, the kernel rejects its registration.
    names = [f"{index}-{unit.stem}.orbita-sdk.o" for index, unit in enumerate(units)]
    digest = hashlib.sha256()
    for arg in [*cc, *names]:
        digest.update(os.fsencode(arg) + b"\0")
    compiler = Path(cc[0]).stat()
    digest.update(f"{compiler.st_mtime_ns}:{compiler.st_size}".encode())
    for item in [*units, *sorted(headers)]:
        digest.update(os.fsencode(item) + b"\0")
        digest.update(hashlib.sha256(item.read_bytes()).digest())
    output = cache / ("runtime-" + digest.hexdigest()[:24])
    if not output.is_dir():
        with tempfile.TemporaryDirectory(dir=cache) as tmp:
            staged = Path(tmp) / "objects"
            staged.mkdir()
            for unit, name in zip(units, names):
                start_tool(subprocess.run, [*cc, unit, "-o", staged / name],
                           stage=f"compile C unit {unit.name}", check=True)
            try:
                staged.rename(output)
            except OSError:
                if not output.is_dir():
                    raise
    return [output / name for name in names]


def application_env(parent, library, *, require_kernel_rng=False):
    """Cargo gives either RUSTFLAGS variable precedence over target config."""
    env = dict(parent, __CARGO_TESTS_ONLY_SRC_ROOT=str(library))
    encoded = "CARGO_ENCODED_RUSTFLAGS"
    if require_kernel_rng or encoded in env or "RUSTFLAGS" in env:
        # Keep each encoded argument intact, including paths containing spaces.
        if encoded in env:
            flags = env[encoded].split("\x1f") if env[encoded] else []
        else:
            flags = env.get("RUSTFLAGS", "").split()
        backend = 'getrandom_backend="custom"'
        selected = [arg.removeprefix("--cfg=") for arg in flags
                    if arg.removeprefix("--cfg=").startswith("getrandom_backend=")]
        if require_kernel_rng and any(arg != backend for arg in selected):
            raise ValueError("this application requires the Orbita kernel getrandom backend")
        if not selected:
            flags.extend(["--cfg", backend])
        env[encoded] = "\x1f".join(flags)
    return env


def build(manifest, name, output, *, native_browser=False):
    if native_browser and (name != "browser" or manifest != (ROOT / "apps/browser/Cargo.toml").resolve()):
        raise ValueError("--native-browser selects only the in-tree browser")
    compiler = resolve_compiler(os.environ, sys.platform)
    cache = ROOT / "target/orbita-std"
    cache.mkdir(parents=True, exist_ok=True)
    library = sources(cache)
    env = application_env(os.environ, library, require_kernel_rng=name in ("browser", "std-demo"))
    cc = [compiler]
    if "clang" in Path(compiler).stem.lower():
        cc.append("--target=x86_64-unknown-none-elf")
    # The C CRT and SDK must use the guest target's x86-64 baseline.
    # AVX is optional in the guest. The thread switch checks for it at runtime.
    cc += ["-m64", "-march=x86-64", "-mtune=generic", "-mno-red-zone",
           "-O2", "-DORBITA_STD_HEAP", "-ffreestanding", "-fno-stack-protector",
           "-ffunction-sections", "-fdata-sections", "-fno-pic", "-fno-pie",
           "-I", ROOT / "sdk/c/include", "-c"]
    with tempfile.TemporaryDirectory(dir=cache) as tmp:
        work = Path(tmp)
        sdk = ROOT / "sdk/c"
        units = [sdk / source for source in (sdk / "sources.txt").read_text().splitlines()]
        units.extend([sdk / "exit_handlers.c", PORT / "crt.c"])
        headers = [p for p in sdk.rglob("*") if p.suffix in (".h", ".inc")]
        objects = ["-Clink-arg=" + str(obj) for obj in runtime_objects(cache, cc, units, headers)]
        # Use the build graph of this app, including its dependency lockfile.
        # Cargo's pinned nightly accepts a private source root for build-std.
        target_dir = cache / "cargo"
        command = ["cargo", "rustc", "--locked", "--release", "--manifest-path", manifest,
                   "--bin", name, "--target", TARGET, "--target-dir", target_dir,
                   "-Zjson-target-spec", "-Zbuild-std=std,panic_abort",
                   "-Zbuild-std-features=compiler-builtins-mem", "--",
                   "-Crelocation-model=static", "-Cstrip=symbols", *image_link_args(PORT / "app.ld"),
                   "-Clink-arg=-eorb_main", *objects]
        if native_browser:
            command.insert(command.index("--"), "--no-default-features")
        if name in ("video", "browser", "explorer", "images", "paint", "office"):
            command.insert(command.index("-Clink-arg=-T" + str(PORT / "app.ld")),
                           "-Clink-arg=--defsym=__orb_large_heap=1")
        # JSON events identify the artifact for this invocation even when other
        # packages share its binary name. Keep the final executable private.
        command.insert(command.index("--"), "--message-format=json-render-diagnostics")
        import json
        image = None
        with start_tool(subprocess.Popen, command, stage="build the Rust application",
                        env=env, stdout=subprocess.PIPE, text=True) as child:
            for line in child.stdout:
                event = json.loads(line)
                if event.get("reason") == "compiler-artifact" and event.get("executable") and event["target"]["name"] == name:
                    image = Path(event["executable"])
            if child.wait():
                raise ValueError("Cargo could not build the application")
        if not image:
            raise ValueError("Cargo did not report a binary")
        payload = image.read_bytes()
        check_layout(payload)
        output.write_bytes(payload)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("manifest", type=Path)
    parser.add_argument("bin")
    parser.add_argument("output", type=Path)
    parser.add_argument("--native-browser", action="store_true",
                        help="omit the optional Servo ABI dependency from a native browser disk")
    args = parser.parse_args()
    try:
        build(args.manifest.resolve(), args.bin, args.output, native_browser=args.native_browser)
    except (OSError, ValueError, subprocess.CalledProcessError) as error:
        parser.exit(1, f"Orbita Rust std: {error}\n")
