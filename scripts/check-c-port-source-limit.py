#!/usr/bin/env python3
"""Check the eight-source C23/C++23 pack-port contract using GCC/G++ on Linux."""
import argparse
from hashlib import sha256
import json
import os
from pathlib import Path
import runpy
import shutil
import subprocess
import tempfile


REPO = Path(__file__).resolve().parent.parent
SUPPORT = runpy.run_path(str(REPO / "scripts/check-c-port-standards.py"))
require = SUPPORT["require"]
check_package = SUPPORT["CHECK_PACKAGE"]


def fixture(root, name, language, standard, extension, same_basename):
    folder = root / name
    units_dir = folder / "части пакета"
    units_dir.mkdir(parents=True)
    main = folder / (f"shared.{extension}" if same_basename else f"entry point.{extension}")
    macro = "__STDC_VERSION__" if language == "c" else "__cplusplus"
    minimum = "202000L" if language == "c" else "202100L"
    dialect = f"#if !defined({macro}) || {macro} < {minimum}\n#error wrong ISO mode\n#endif\n"
    entry = 'extern "C" int orb_app_main(void)' if language == "c++" else "int orb_app_main(void)"
    main.write_text(dialect + f"int unit_1(void);\n{entry} {{ return unit_1() == 28 ? 0 : 19; }}\n",
                    encoding="ascii")
    units = [main]
    for i in range(1, 8):
        unit_dir = units_dir / f"модуль {i}" if same_basename else units_dir
        unit_dir.mkdir(exist_ok=True)
        path = unit_dir / (main.name if same_basename else f"unit {i}.{extension}")
        # Every extra source supplies a required cross-unit reference.
        decl, result = (f"int unit_{i + 1}(void);\n", f"{i} + unit_{i + 1}()") if i < 7 else ("", "7")
        path.write_text(dialect + decl + f"int unit_{i}(void) {{ return {result}; }}\n", encoding="ascii")
        units.append(path)
    manifest = folder / "source list.orbport"
    rows = ["format=1", f"name={name}", f"language={language}", f"source={main.name}",
            *(f"source-extra={p.relative_to(folder).as_posix()}" for p in units[1:]),
            "version=0.1.0", "target=x86_64-orbita", "license=MIT", "permissions=none", f"standard={standard}"]
    manifest.write_bytes(("\r\n".join(rows) + "\r\n").encode("utf-8"))
    return manifest, units


def check(binary, base, compilers, same_basename):
    base.mkdir()
    root = base / "private workspace"
    (root / "target/debug").mkdir(parents=True)
    (root / "Cargo.toml").write_text("[workspace]\n", encoding="ascii")
    for sdk in ("c", "cxx"):
        shutil.copytree(REPO / "sdk" / sdk, root / "sdk" / sdk)
    exe = root / "target/debug/orbita-build"
    shutil.copy2(binary, exe)
    trace = base / "actual compiler argv.jsonl"
    env = {"PATH": os.defpath, "LC_ALL": "C", "HOME": str(base), "TMPDIR": str(base)}
    for var, tag in (("CC", "cc"), ("CXX", "cxx")):
        env[var] = SUPPORT["tracing_driver"](base, tag, compilers[tag], trace)
    def pack(path):
        return subprocess.run([exe, "pack-port", path], cwd=root, env=env,
                              capture_output=True, timeout=60, check=False)

    packaged = {}
    for name, lang, mode, extension, compiler in (
        ("eight-c23", "c", "c23", "c", "cc"), ("eight-cpp23", "c++", "c++23", "cc", "cxx"),
    ):
        manifest, units = fixture(root, name, lang, mode, extension, same_basename)
        if same_basename:
            require(len({p.name for p in units}) == 1 and len({p.parent for p in units}) == 8,
                    "expected identical basenames in eight distinct directories")
        trace.write_bytes(b"")
        result = pack(manifest)
        require(result.returncode == 0, f"{name}: {result.stderr!r}")
        paths = list(map(str, units))
        all_calls = [json.loads(row) for row in trace.read_text().splitlines()]
        calls = [(driver, args) for driver, args in all_calls if any(path in args for path in paths)]
        require(len(calls) == 1, f"{name}: application sources reached more than one driver call")
        driver, args = calls[0]
        require(driver == compiler and [a for a in args if a.startswith("-std=")] == [f"-std={mode}"],
                f"{name}: wrong driver or language mode")
        require([a for a in args if a in paths] == paths, f"{name}: omitted, repeated or reordered source")
        pkg = root / "target/orbita-pkg" / f"{name}.orbpkg"
        prior = pkg.read_bytes()
        check_package(prior, name.encode("ascii"))
        packaged[pkg.name] = prior
        original = manifest.read_bytes()
        ninth = manifest.parent / f"ordinary ninth.{extension}"
        ninth.write_text("int unused_fixture(void) { return 0; }\n", encoding="ascii")
        manifest.write_bytes(original + f"source-extra={ninth.name}\r\n".encode("ascii"))
        trace.write_bytes(b"")
        result = pack(manifest)
        require(result.returncode == 2 and b"eight source files" in result.stderr and not trace.read_bytes(),
                f"{name}: ninth file did not stop before compilation")
        require(pkg.read_bytes() == prior, f"{name}: rejected build changed the previous package")
        print(f"{name}: all eight in order; real ninth file rejected, previous bundle unchanged")
    return packaged


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("--output", type=Path, help="new directory for validated auto=0 test packages")
    parser.add_argument("--same-basename", action="store_true",
                        help="use the same source basename in eight distinct directories")
    args = parser.parse_args()
    compilers = {"cc": shutil.which("gcc"), "cxx": shutil.which("g++")}
    if not all(compilers.values()):
        parser.error("GCC and G++ with C23/C++23 support are required")
    binary = args.binary.resolve(strict=True)
    with tempfile.TemporaryDirectory(prefix="orbita-port-sources-") as d:
        a = check(binary, Path(d) / "source tree one", compilers, args.same_basename)
        b = check(binary, Path(d) / "второе дерево", compilers, args.same_basename)
        require(a == b, "two independent roots emitted different package bytes")
    if args.output:
        args.output.mkdir()
    for name, data in a.items():
        print(f"{name}: reproducible SHA256 {sha256(data).hexdigest()}")
        if args.output:
            with (args.output / name).open("xb") as file:
                file.write(data)


if __name__ == "__main__":
    main()
