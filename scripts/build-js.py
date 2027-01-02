#!/usr/bin/env python3
"""Rebuild the checked-in no_std QuickJS-NG reactor.

Use --check to verify the checked-in artifact with only Python, offline.
A rebuild requires the workspace Rust toolchain, Python 3.12+, clang-19, lld-19, wasi-libc and
libclang-rt-19-dev-wasm32. Pass the published .crate archive as an optional
argument to build offline. WASI_SYSROOT defaults to /usr.
"""

from hashlib import sha256
from json import dumps
from os import environ
from pathlib import Path
import subprocess
import sys
from tarfile import open as taropen
from tempfile import TemporaryDirectory
from urllib.request import urlopen
from zlib import compress

SOURCE = "rquickjs-sys-0.15.0"
SHA256 = "a0204d8d85764c3e52c58764a91cfcd962d4f3eeb7cba6f37f570e86d4c3a940"
ENGINE = Path(__file__).resolve().parent.parent / "crates/orbita-js/engine"


def add_statement_probes(core: Path) -> None:
    """Instrument the compiler, never rewrite page source or call into JS.

    One opcode layout is shared by the native bootstrap compiler and the
    reactor. Only selected page buffers get probes in the latter. The pinned
    archive above and exact splice checks keep upstream drift visible.
    """
    def insert(name, marker, snippet):
        path = core / name
        text = path.read_text(encoding="utf-8")
        if text.count(marker) != 1:
            raise SystemExit(f"unexpected QuickJS-NG layout in {name}")
        path.write_text(text.replace(marker, snippet + marker), encoding="utf-8")

    # The only callers without a bits result look for a parenthesized
    # arrow parameter list. An expression cannot be its first binding.
    # Check lexer tokens after comments, before scanning a bundle twice.
    insert("quickjs.c", "        if (level <= 1) {\n", """        if (!pbits && no_line_terminator && level == 2 && last_tok == '(' &&
            (s->token.val == '(' || s->token.val == TOK_FUNCTION ||
             s->token.val == TOK_CLASS))
            goto done;
""")
    # A DOM index consists mostly of short non-negative integers. QuickJS
    # already validated the whole JSON token, including signs and exponents.
    # Convert only decimal digits fitting exactly in a signed 32-bit int.
    # Preserve the number tag, the reviver source span and strtod for all
    # other numbers (in particular negative zero).
    insert("quickjs.c",
           "    s->token.u.num.val = js_float64(strtod((const char *)p_start, NULL));\n",
           """    if (p - p_start <= 9) {
        const uint8_t *q = p_start;
        int value = 0;
        while (q < p && is_digit(*q)) {
            value = value * 10 + (*q++ - '0');
        }
        if (q == p) {
            s->token.u.num.val = js_float64(value);
            *pp = p;
            return 0;
        }
    }
""")
    insert("quickjs-opcode.h", "DEF(            nop,",
           "DEF(   orbita_point, 9, 0, 0, u32x2)\n")
    insert("quickjs.c", '#include "quickjs.h"\n', """#ifdef ORBITA_INSPECT
#include <stdint.h>
extern const uint8_t *orbita_buffer;
extern uint32_t orbita_source;
extern int orbita_break(uint32_t source, uint32_t line);
extern void orbita_point(uint32_t source, uint32_t line, const void *rows, uint32_t count);
#endif
""")
    insert("quickjs.c", "static JSValue JS_CallInternal(JSContext *caller_ctx,",
           '#ifdef ORBITA_INSPECT\n#include "inspect.inc"\n#endif\n')
    insert("quickjs.c", "        CASE(OP_nop):\n", """        CASE(OP_orbita_point):
#ifdef ORBITA_INSPECT
            if (orbita_break(get_u32(pc), get_u32(pc + 4)))
                orbita_capture(ctx, sf, get_u32(pc), get_u32(pc + 4));
#endif
            pc += 8;
            BREAK;
""")
    insert("quickjs.c", "    /* specific label handling */\n", """#ifdef ORBITA_INSPECT
    if (orbita_buffer == s->buf_start && s->token.val != '{' && s->token.val != ';') {
        emit_op(s, OP_orbita_point);
        emit_u32(s, orbita_source);
        emit_u32(s, (uint32_t)s->token.line_num |
                    (s->token.val == TOK_DEBUGGER ? 0x80000000u : 0));
    }
#endif
""")


def add_html_entities(bootstrap: bytes) -> bytes:
    """Compile the pinned HTML5 table into small ASCII search buckets.

    The parser fast path needs no built-in JSON parser, mutable global or
    allocations for 2,231 keys. A bucket is read only on a named reference.
    """
    from html.entities import html5

    canonical = dumps(html5, sort_keys=True, separators=(",", ":")).encode("ascii")
    if sha256(canonical).hexdigest() != "6e4aa7bfe85770b63debba96312da43534a2a9aba20e83163af7be66e7508a2e":
        raise SystemExit("unexpected HTML5 character reference table")
    buckets = {}
    for name, value in sorted(html5.items()):
        points = ",".join(format(ord(char), "x") for char in value)
        buckets[name[0]] = buckets.get(name[0], "") + f"|{name}:{points}"
    table = dumps(buckets, separators=(",", ":")).encode("ascii")
    marker = b"/* HTML5 character references */{}"
    if bootstrap.count(marker) != 1:
        raise SystemExit("missing or ambiguous HTML5 table marker")
    return bootstrap.replace(marker, table)


def browser_source() -> bytes:
    """One source of the DOM environment for the two guest JS probes."""
    root = ENGINE.parent.parent / "orbita-ui/src/apps/browser/script"
    # The system browser and standalone reader share one origin-clean Canvas 2D implementation.
    bootstrap = (ENGINE.parents[2] / "apps/browser/src/canvas.js").read_bytes() + b"\n"
    bootstrap += b"".join((root / (name + ".js")).read_bytes()
                         for name in ("dom", "elements", "tables", "canvas", "components", "web", "selection", "locale", "crypto", "encoding", "responsive", "streams", "messages", "browser", "performance", "sockets", "history", "observers", "viewport", "media", "capture", "fullscreen", "source", "workers", "captions", "storage", "shadow", "cssom", "scripts", "initial", "bridge"))
    return add_html_entities(bootstrap)


def reactor_manifest(bootstrap: bytes, artifact: bytes) -> str:
    """Use exactly the JS passed to the compiler, including generated entities."""
    records = {
        "browser_source()": sha256(bootstrap).hexdigest(),
        "engine.wasm.zlib": sha256(artifact).hexdigest(),
        SOURCE + ".crate": SHA256,
    }
    root = ENGINE.parents[2]
    sources = [ENGINE / name for name in
               ("bootstrap.c", "realm.c", "encoding.c", "inspect.inc", "web_random.h")]
    sources.append(root / "crates/orbita-modules/examples/prepare-js.rs")
    for path in sources:
        records[path.relative_to(root).as_posix()] = sha256(path.read_bytes()).hexdigest()
    return dumps(records, indent=2, sort_keys=True) + "\n"


def check_reactor() -> None:
    """Detect a stale bootstrap or a replaced binary without running a compiler."""
    try:
        stamp = (ENGINE / "engine.sha256.json").read_text(encoding="ascii")
        actual = reactor_manifest(browser_source(), (ENGINE / "engine.wasm.zlib").read_bytes())
    except (OSError, UnicodeError) as exc:
        raise SystemExit(f"Cannot verify the QuickJS reactor: {exc}") from exc
    if actual != stamp:
        raise SystemExit("Stale QuickJS reactor or manifest. Rebuild with "
                         f"python3 scripts/build-js.py {SOURCE}.crate and commit "
                         "engine.wasm.zlib and engine.sha256.json together.")
    print("QuickJS reactor matches the browser bootstrap and local sources")


def build(temp: Path) -> None:
    archive = Path(sys.argv[1]) if len(sys.argv) > 1 else temp / (SOURCE + ".crate")
    if len(sys.argv) < 2:
        url = "https://static.crates.io/crates/rquickjs-sys/" + archive.name
        with urlopen(url, timeout=60) as response:
            archive.write_bytes(response.read(8 * 1024 * 1024))
    if sha256(archive.read_bytes()).hexdigest() != SHA256:
        raise SystemExit("wrong QuickJS-NG archive checksum")
    with taropen(archive, "r:gz") as tar:
        tar.extractall(temp, filter="data")
    core = temp / SOURCE / "quickjs"
    add_statement_probes(core)
    # QuickJS bytecode is version-specific. The fixed browser bootstrap is
    # compiled and linked into the same private Wasm memory as its reader.
    sources = [core / f"{s}.c" for s in ("quickjs", "dtoa", "libregexp", "libunicode")]
    compiler = temp / "bootstrap"
    subprocess.run([
        environ.get("CC", "cc"), "-I" + str(core), "-DNDEBUG", "-D_GNU_SOURCE",
        ENGINE / "bootstrap.c", *sources, "-lm", "-lpthread", "-o", compiler,
    ], cwd=temp, check=True)
    bootstrap = browser_source()
    compiled = subprocess.run([compiler], input=bootstrap, stdout=subprocess.PIPE,
                              cwd=temp, check=True).stdout
    (temp / "browser.inc").write_text(",".join(map(str, compiled)), encoding="ascii")
    print("bootstrap", sha256(bootstrap).hexdigest(), len(bootstrap), len(compiled))
    wasm = temp / "engine.wasm"
    subprocess.run(
        [
            environ.get("CLANG", "clang-19"),
            "--target=wasm32-wasi",
            "--sysroot=" + environ.get("WASI_SYSROOT", "/usr"),
            "-I" + str(core), "-I" + str(temp), "-I" + str(ENGINE),
            # Use QuickJS's portable switch rather than a computed goto.
            # Let Clang select br_table for dense switches with Wasmi 2.
            "-O2", "-DNDEBUG", "-D_GNU_SOURCE", "-fno-ident", "-mbulk-memory",
            "-DEMSCRIPTEN", "-DORBITA_INSPECT",
            "-mexec-model=reactor", "-Wl,-z,stack-size=1048576",
            "-Wl,--max-memory=16777216", "-Wl,--strip-all", "-Wl,--stack-first",
            ENGINE / "realm.c",
            *sources,
            "-o", wasm,
        ],
        cwd=temp, check=True,
    )
    # Only the newly compiled, pinned QuickJS engine is transformed.
    # This host-only step does not ship a Wasm rewriter in the guest.
    metered = temp / "metered.wasm"
    subprocess.run([
        "cargo", "run", "--locked", "-p", "orbita-modules", "--example",
        "prepare-js", "--", wasm, metered,
    ], cwd=ENGINE.parents[2], check=True)
    raw = metered.read_bytes()
    artifact = compress(raw, level=9)
    (ENGINE / "engine.wasm.zlib").write_bytes(artifact)
    (ENGINE / "engine.sha256.json").write_bytes(reactor_manifest(bootstrap, artifact).encode("ascii"))
    print("wasm", sha256(raw).hexdigest(), len(raw))
    print("zlib", sha256(artifact).hexdigest(), len(artifact))


if __name__ == "__main__":
    if sys.argv[1:] == ["--check"]:
        check_reactor()
    else:
        with TemporaryDirectory(prefix="orbita-js-") as work:
            build(Path(work))
