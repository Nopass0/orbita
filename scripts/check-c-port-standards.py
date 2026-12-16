#!/usr/bin/env python3
"""Exercise real host compiler modes and verify the emitted non-autorun packages."""

import argparse
from hashlib import sha256
import json
import os
from pathlib import Path
import runpy
import shutil
import subprocess
import sys
import tempfile


REPO = Path(__file__).resolve().parent.parent
CHECK_PACKAGE = runpy.run_path(str(REPO / "scripts/check-c-port-smoke.py"))["check_package"]
PORT_TEMPLATE = """format=1
name={name}
language={language}
source=fixture source.{extension}
source-extra=extra sources/companion.{extension}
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
    declaration = "int companion_answer(void)"
    body = declaration + ";\n" + body.replace(function + " {", function + " {\n"
        "    if (companion_answer() != 23) return 21;\n", 1)
    companions = folder / "extra sources"
    companions.mkdir()
    (companions / f"companion.{ext}").write_text(
        f"#if !defined({macro}) || {comparison}\n"
        '#error "companion detected the wrong ISO dialect"\n#endif\n'
        + declaration + " { return 23; }\n", encoding="ascii")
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


def tracing_driver(base, name, compiler, log):
    wrapper = base / name
    wrapper.write_text(
        f"#!{sys.executable}\n"
        "import json, os, sys\n"
        f"with open({str(log)!r}, 'a', encoding='utf-8') as out:\n"
        f"    json.dump([{name!r}, sys.argv[1:]], out)\n"
        "    out.write('\\n')\n"
        f"os.execv({compiler!r}, [{compiler!r}, *sys.argv[1:]])\n",
        encoding="utf-8",
    )
    wrapper.chmod(0o700)
    return str(wrapper)


def check_driver_calls(calls, root, manifest, language, standard):
    app = manifest.parent / ("fixture source.c" if language == "c" else "fixture source.cc")
    app_calls = [(driver, args) for driver, args in calls if str(app) in args]
    require(len(app_calls) == 1, f"{manifest.parent.name}: expected one app compiler")
    app_driver, app_args = app_calls[0]
    dialect = lambda args: [arg for arg in args if arg.startswith("-std=")]
    exact = standard or ("c11" if language == "c" else "c++17")
    companion = manifest.parent / "extra sources" / ("companion.c" if language == "c" else "companion.cc")
    require(sum(args.count(str(companion)) for _, args in calls) == 1
            and app_args.index(str(app)) < app_args.index(str(companion)),
            f"{manifest.parent.name}: application sources were not used once in manifest order")
    require(app_driver == ("cc" if language == "c" else "cxx")
            and dialect(app_args) == [f"-std={exact}"],
            f"{manifest.parent.name}: wrong application driver or dialect")
    if language == "c++":
        sdk = (root / "sdk/c/sources.txt").read_text().splitlines() + ["exit_handlers.c"]
        compiled = [arg for driver, args in calls if driver == "cc"
                    and dialect(args) == ["-std=c11"] and "-c" in args
                    for arg in args if arg in {str(root / "sdk/c" / unit) for unit in sdk}]
        require(sorted(compiled) == sorted(str(root / "sdk/c" / unit) for unit in sdk),
                f"{manifest.parent.name}: not all C SDK units were compiled once as C11")
        runtime = str(root / "sdk/cxx/src/new.cc")
        calls_runtime = [(driver, args) for driver, args in calls if runtime in args]
        require(len(calls_runtime) == 1 and calls_runtime[0][0] == "cxx"
                and "-c" in calls_runtime[0][1]
                and dialect(calls_runtime[0][1]) == ["-std=c++17"],
                f"{manifest.parent.name}: C++ SDK runtime did not remain C++17")
        require(len(calls) == len(sdk) + 2, "unexpected compiler invocation")
        print(f"{manifest.parent.name}: {len(sdk)} C11 SDK units, C++17 runtime, {exact} app")
    else:
        require(len(calls) == 1, "unexpected compiler invocation for C app")


def split_bundle(data):
    global_header, metadata_size, elf_size = data[:16], int.from_bytes(data[16:20], "little"), int.from_bytes(data[20:24], "little")
    end = 24 + metadata_size
    require(len(data) == end + elf_size, "incorrect ORBEXEC lengths")
    return global_header, data[24:end].splitlines(), data[end:]


def test(binary, base, cc, cxx):
    # The packer discovers its workspace from its executable location.
    root = base / "private workspace"
    (root / "target/debug").mkdir(parents=True)
    (root / "Cargo.toml").write_text("[workspace]\n", encoding="ascii")
    shutil.copytree(REPO / "sdk/c", root / "sdk/c")
    shutil.copytree(REPO / "sdk/cxx", root / "sdk/cxx")
    exe = root / "target/debug/orbita-build"
    shutil.copy2(binary, exe)
    trace = base / "compiler argv.jsonl"
    driver_c = tracing_driver(base, "cc", cc, trace)
    driver_cpp = tracing_driver(base, "cxx", cxx, trace)
    env = {"PATH": os.defpath, "LC_ALL": "C", "HOME": str(base), "TMPDIR": str(base),
           "CC": driver_c, "CXX": driver_cpp}

    def pack(path, overrides=None):
        return subprocess.run([exe, "pack-port", path], cwd=root, text=True,
                              env={**env, **(overrides or {})}, capture_output=True,
                              timeout=60, check=False)

    expected = {}
    versioned = {}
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
        trace.write_text("", encoding="utf-8")
        result = pack(manifest)
        require(result.returncode == 0, f"{name}: {result.stderr}")
        calls = [json.loads(line) for line in trace.read_text(encoding="utf-8").splitlines()]
        check_driver_calls(calls, root, manifest, lang, standard)
        path = root / "target/orbita-pkg" / f"{name}.orbpkg"
        expected[path] = path.read_bytes()
        CHECK_PACKAGE(expected[path], name.encode("ascii"))
        _, fields, _ = split_bundle(expected[path])
        require([row for row in fields if row.startswith(b"license=")] == [b"license=MIT"],
                f"{name}: package does not carry exactly one declared MIT license")
        print(f"{name}: static ELF, exact ORBEXEC metadata, auto=0, license=MIT")
        if standard is None:
            explicit = "c11" if lang == "c" else "c++17"
            original_manifest = manifest.read_bytes()
            manifest.write_bytes(original_manifest + f"standard={explicit}\n".encode("ascii"))
            trace.write_text("", encoding="utf-8")
            result = pack(manifest)
            require(result.returncode == 0, f"{name}: explicit default failed: {result.stderr}")
            check_driver_calls([json.loads(line) for line in trace.read_text().splitlines()],
                               root, manifest, lang, explicit)
            require(path.read_bytes() == expected[path], f"{name}: spelling the default changed package bytes")
            manifest.write_bytes(original_manifest)
            print(f"{name}: omitted and explicit {explicit} defaults produce the same package")

    # In both languages, change only the declared version and license and leave the
    # already-validated default fixture in place for the ordinary guest matrix.
    for name, version, license_id in (("dialect-c23", "7.24.381", "BSD-2-Clause"),
                                      ("dialect-cpp23", "10.2.4", "Apache-2.0")):
        manifest = root / name / "fixture.orbport"
        original = manifest.read_bytes()
        package = root / "target/orbita-pkg" / f"{name}.orbpkg"
        baseline = expected[package]
        manifest.write_bytes(original.replace(b"version=0.1.0", f"version={version}".encode("ascii"))
                             .replace(b"license=MIT", f"license={license_id}".encode("ascii")))
        result = pack(manifest)
        require(result.returncode == 0, f"{name}: custom version: {result.stderr}")
        candidate = package.read_bytes()
        first, rows, elf = split_bundle(baseline)
        header, got, second_elf = split_bundle(candidate)
        expected_rows = [f"version={version}".encode("ascii") if row == b"version=0.1.0" else f"license={license_id}".encode("ascii") if row == b"license=MIT" else row
                         for row in rows]
        require(header == first and elf == second_elf and got == expected_rows,
                f"{name}: version/license not retained or ELF/other manifest changed")
        versioned[package.name] = candidate
        manifest.write_bytes(original)
        package.write_bytes(baseline)
        print(f"{name}: version={version}, license={license_id} retained once; ELF and other manifest unchanged")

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

    for name, declared in (
        ("duplicate-source", "fixture source.c"),
        ("wrong-companion-extension", "extra sources/companion.cpp"),
        ("missing-companion", "extra sources/missing.c"),
    ):
        manifest = fixture(root / name, name, "c", None, False)
        original = manifest.read_text(encoding="ascii")
        manifest.write_text(original.replace("extra sources/companion.c", declared), encoding="ascii")
        trace.write_text("", encoding="utf-8")
        result = pack(manifest)
        require(result.returncode != 0 and not trace.read_bytes(),
                f"{name}: compiler ran for an invalid source list: {result.stderr}")
    manifest = fixture(root / "too-many-sources", "too-many-sources", "c", None, False)
    with manifest.open("a", encoding="ascii") as output:
        for i in range(7):
            output.write(f"source-extra=unit-{i}.c\n")
    trace.write_text("", encoding="utf-8")
    result = pack(manifest)
    require(result.returncode == 2 and "eight source files" in result.stderr and not trace.read_bytes(),
            f"oversized source list reached compilation: {result.stderr}")

    # Fixture metadata is single-valued; ambiguous declarations must not compile
    # or replace the known-good package of the same name.
    duplicate_target = fixture(root / "ambiguous-metadata", "dialect-c11", "c", None, False)
    for key, first, second in (
        ("setuid", "1234", "4321"),
        ("setgid", "1234", "4321"),
        ("caps", "0x0", "0x0"),
        ("caps_inheritable", "0x0", "0x0"),
        ("caps_effective", "0", "0"),
        ("auto", "0", "1"),
    ):
        original = duplicate_target.read_bytes()
        manifest_rows = original.decode("ascii").splitlines()
        manifest_rows.extend((f"{key}={first}", f"  {key}= {second}"))
        duplicate_target.write_bytes("\r\n".join(manifest_rows).encode("ascii"))
        trace.write_text("", encoding="utf-8")
        result = pack(duplicate_target)
        label = (f"line {len(manifest_rows)}: repeated key {key}"
                 f" (first declared at line {len(manifest_rows) - 1})")
        require(result.returncode == 2 and label in result.stderr and not trace.read_bytes(),
                f"{key}: ambiguous fixture metadata did not fail before compiling: {result.stderr}")
        duplicate_target.write_bytes(original)

    # Both would succeed if the runner silently fell back after modern compilation failed.
    for name, lang, standard in (("no-c-fallback", "c", "c23"),
                                 ("no-cpp-fallback", "c++", "c++23")):
        manifest = fixture(root / name, name, lang, standard, False)
        result = pack(manifest)
        require(result.returncode == 1 and "wrong ISO dialect" in result.stderr,
                f"{name}: wrong compiler failure or fallback: {result.stderr}")

    # Rebuilding an existing named port with a broken companion must leave the
    # last usable bundle intact. Restore the companion and prove it can build again.
    for name, extension, driver, mode in (
        ("dialect-c23", "c", "cc", "c23"),
        ("dialect-cpp23", "cc", "cxx", "c++23"),
    ):
        manifest = root / name / "fixture.orbport"
        companion = manifest.parent / "extra sources" / f"companion.{extension}"
        package = root / "target/orbita-pkg" / f"{name}.orbpkg"
        original = companion.read_bytes()
        try:
            companion.write_bytes(original + b'\n#error "fixture companion rebuild failed"\n')
            trace.write_text("", encoding="utf-8")
            result = pack(manifest)
            require(result.returncode == 1 and "fixture companion rebuild failed" in result.stderr,
                    f"{name}: failed rebuild did not report the companion compiler error")
            calls = [json.loads(line) for line in trace.read_text(encoding="utf-8").splitlines()]
            app_calls = [(kind, args) for kind, args in calls if str(companion) in args]
            require(len(app_calls) == 1 and app_calls[0][0] == driver
                    and [arg for arg in app_calls[0][1] if arg.startswith("-std=")] == [f"-std={mode}"],
                    f"{name}: failed rebuild retried or changed the compiler mode")
            require(package.read_bytes() == expected[package],
                    f"{name}: failed rebuild modified the last usable package")
        finally:
            companion.write_bytes(original)
        result = pack(manifest)
        require(result.returncode == 0 and package.read_bytes() == expected[package],
                f"{name}: restored source did not rebuild the original package")
        print(f"{name}: failed companion rebuild preserved the package; restored source is reproducible")

    require(set((root / "target/orbita-pkg").iterdir()) == set(expected),
            "a rejected build left an extra package")
    require(all(path.read_bytes() == content for path, content in expected.items()),
            "a rejected build changed an already validated package")
    return {path.name: data for path, data in expected.items()}, versioned


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path, help="trusted native host orbita-build binary")
    parser.add_argument("--output", type=Path, help="new directory for the four validated packages")
    parser.add_argument("--version-output", type=Path, help="new directory for the two versioned packages")
    args = parser.parse_args()
    cc = shutil.which("gcc")
    cxx = shutil.which("g++")
    if not cc or not cxx:
        parser.error("GCC and G++ with C23/C++23 support are required")
    binary = args.binary.resolve(strict=True)
    with tempfile.TemporaryDirectory(prefix="orbita-port-standards-") as tmp:
        root = Path(tmp)
        first = root / "source tree one"
        second = root / "второе дерево исходников"
        first.mkdir()
        second.mkdir()
        packages, versioned = test(binary, first, cc, cxx)
        repeat, repeated_versions = test(binary, second, cc, cxx)
        require(versioned == repeated_versions, "versioned packages depend on source root")
        require(packages.keys() == repeat.keys(), "independent roots emitted different package names")
        for name, content in sorted(packages.items()):
            expected_hash, actual_hash = sha256(content).hexdigest(), sha256(repeat[name]).hexdigest()
            require(content == repeat[name], f"{name}: root changed bytes: {expected_hash} != {actual_hash}")
            print(f"{name}: two independent roots agree, sha256={expected_hash}")
    for output, images in ((args.output, packages), (args.version_output, versioned)):
        if output:
            output.mkdir()
            for name, content in images.items():
                with (output / name).open("xb") as package:
                    package.write(content)


if __name__ == "__main__":
    main()
