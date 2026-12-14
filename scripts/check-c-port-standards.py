#!/usr/bin/env python3
"""Exercise real host compiler modes and verify the emitted non-autorun packages."""

import argparse
import os
from pathlib import Path
import runpy
import shutil
import subprocess
import tempfile


REPO = Path(__file__).resolve().parent.parent
CHECK_PACKAGE = runpy.run_path(str(REPO / "scripts/check-c-port-smoke.py"))["check_package"]
PORT_TEMPLATE = """format=1
name={name}
language={language}
source=fixture source.{extension}
version=0.1.0
target=x86_64-orbita
license=MIT
permissions=none
"""


def require(condition, message):
    if not condition:
        raise RuntimeError(message)


def fixture(folder, name, language, standard, expects_modern):
    folder.mkdir()
    ext = "c" if language == "c" else "cc"
    macro, current, newer, function = (
        ("__STDC_VERSION__", "201112L", "202000L", "int orb_app_main(void)")
        if language == "c"
        else ("__cplusplus", "201703L", "202100L", 'extern "C" int orb_app_main(void)')
    )
    comparison = f"{macro} < {newer}" if expects_modern else f"{macro} != {current}"
    body = f"{function} {{ return 0; }}\n"
    if expects_modern and language == "c":
        body = (
            "#include <errno.h>\n"
            "#include <limits.h>\n"
            "#include <stdlib.h>\n"
            "constexpr int fixture_answer = 42;\n"
            "static_assert(fixture_answer == 42);\n"
            f"{function} {{\n"
            "    const char input[] = \"+42!\";\n"
            "    char *end = nullptr;\n"
            "    errno = 0;\n"
            "    if (strtol(input, &end, 10) != fixture_answer || end != input + 3 || errno) return 1;\n"
            "    const char bad[] = \"abc\";\n"
            "    if (strtol(bad, &end, 10) != 0 || end != bad || errno) return 2;\n"
            "    if (strtol(input, nullptr, 10) != fixture_answer || errno) return 3;\n"
            "    const char high[] = \"999999999999999999999999999999!\";\n"
            "    const char low[] = \"-999999999999999999999999999999!\";\n"
            "    if (strtol(high, &end, 10) != LONG_MAX || end != high + sizeof(high) - 2 || errno != ERANGE) return 4;\n"
            "    errno = 0;\n"
            "    if (strtol(low, &end, 10) != LONG_MIN || end != low + sizeof(low) - 2 || errno != ERANGE) return 5;\n"
            "    errno = 0;\n"
            "    return strtol(input, nullptr, 10) == fixture_answer && errno == 0 ? 0 : 6;\n"
            "}\n"
        )
    elif expects_modern:
        body = (
            "#include <new>\n"
            "constexpr int fixture_mode(int number) {\n"
            "    if consteval { return number + 1; }\n"
            "    else { return number - 1; }\n"
            "}\n"
            "static_assert(fixture_mode(41) == 42);\n"
            "static volatile unsigned drop_order;\n"
            "struct Tracked {\n"
            "    unsigned value = 0;\n"
            "    ~Tracked() noexcept { drop_order = drop_order * 10 + value; }\n"
            "};\n"
            f"{function} {{\n"
            "    volatile int input = 43;\n"
            "    auto *value = new (std::nothrow) int(fixture_mode(input));\n"
            "    if (!value) return 2;\n"
            "    const bool correct = *value == 42;\n"
            "    delete value;\n"
            "    if (!correct) return 1;\n"
            "    auto *elements = new (std::nothrow) Tracked[3];\n"
            "    if (!elements) return 3;\n"
            "    if (elements[0].value || elements[1].value || elements[2].value) return 4;\n"
            "    for (unsigned i = 0; i < 3; ++i) elements[i].value = i + 1;\n"
            "    delete[] elements;\n"
            "    return drop_order == 321 ? 0 : 5;\n"
            "}\n"
        )
    (folder / f"fixture source.{ext}").write_text(
        f"#if !defined({macro}) || {comparison}\n"
        f'#error "fixture detected the wrong ISO dialect"\n#endif\n'
        + body,
        encoding="ascii",
    )
    path = folder / "fixture.orbport"
    body = PORT_TEMPLATE.format(name=name, language=language, extension=ext)
    if standard is not None:
        body += f"standard={standard}\n"
    path.write_text(body, encoding="ascii")
    return path


def test(binary, base, cc, cxx):
    # The packer discovers its workspace from its executable location.
    root = base / "private workspace"
    (root / "target/debug").mkdir(parents=True)
    (root / "Cargo.toml").write_text("[workspace]\n", encoding="ascii")
    shutil.copytree(REPO / "sdk/c", root / "sdk/c")
    shutil.copytree(REPO / "sdk/cxx", root / "sdk/cxx")
    exe = root / "target/debug/orbita-build"
    shutil.copy2(binary, exe)
    env = {"PATH": os.defpath, "LC_ALL": "C", "HOME": str(base), "TMPDIR": str(base),
           "CC": cc, "CXX": cxx}

    def pack(path, overrides=None):
        return subprocess.run([exe, "pack-port", path], cwd=root, text=True,
                              env={**env, **(overrides or {})}, capture_output=True,
                              timeout=60, check=False)

    expected = {}
    for name, lang, standard, modern in (
        ("dialect-c11", "c", None, False),
        ("dialect-c23", "c", "c23", True),
        ("dialect-cpp17", "c++", None, False),
        ("dialect-cpp23", "c++", "c++23", True),
    ):
        manifest = fixture(root / name, name, lang, standard, modern)
        if name == "dialect-cpp23":
            with manifest.open("a", encoding="ascii") as output:
                output.write("auto=1\n")
        result = pack(manifest)
        require(result.returncode == 0, f"{name}: {result.stderr}")
        path = root / "target/orbita-pkg" / f"{name}.orbpkg"
        expected[path] = path.read_bytes()
        CHECK_PACKAGE(expected[path], name.encode("ascii"))
        print(f"{name}: static ELF, exact ORBEXEC metadata, auto=0")

    for name, lang, standard in (
        ("invalid-c", "c", "c++23"),
        ("invalid-cpp", "c++", "c23"),
        ("invalid-flags", "c", "c23 -O0"),
    ):
        manifest = fixture(root / name, name, lang, standard, True)
        missing = str(root / "compiler-must-not-be-run")
        result = pack(manifest, {"CC": missing, "CXX": missing})
        require(result.returncode == 2 and "standard must be" in result.stderr,
                f"{name}: not rejected by the manifest before compiling: {result.stderr}")

    # Both would succeed if the runner silently fell back after modern compilation failed.
    for name, lang, standard in (("no-c-fallback", "c", "c23"),
                                 ("no-cpp-fallback", "c++", "c++23")):
        manifest = fixture(root / name, name, lang, standard, False)
        result = pack(manifest)
        require(result.returncode == 1 and "wrong ISO dialect" in result.stderr,
                f"{name}: wrong compiler failure or fallback: {result.stderr}")

    require(set((root / "target/orbita-pkg").iterdir()) == set(expected),
            "a rejected build left an extra package")
    require(all(path.read_bytes() == content for path, content in expected.items()),
            "a rejected build changed an already validated package")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path, help="trusted native host orbita-build binary")
    args = parser.parse_args()
    cc = shutil.which("gcc")
    cxx = shutil.which("g++")
    if not cc or not cxx:
        parser.error("GCC and G++ with C23/C++23 support are required")
    with tempfile.TemporaryDirectory(prefix="orbita-port-standards-") as tmp:
        test(args.binary.resolve(strict=True), Path(tmp), cc, cxx)


if __name__ == "__main__":
    main()
