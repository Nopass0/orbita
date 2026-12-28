#!/usr/bin/env python3
"""Verify fixed Web API hints on a trusted V8 stdio worker with offline fixtures."""
import argparse
import hashlib
import mmap
from pathlib import Path
import re
import struct

from check_v8_inspector import require
from check_v8_timing import (BOOT, DOM, FLUSH, INSPECTOR, KINDS, LOOKUP, REPLY,
                             REPORT, TIMING, done, request, run)

MISSES = 0x02
RECEIVER = 0x04
CLUES = 0x08
GLOBALS = 0x10
FLAGS = GLOBALS | KINDS
LIST = Path(__file__).resolve().parent / "fixtures/elf/v8-globals.h"
ORDER = "0898af2182abb6dc448e675c99a295b7cf39ac352a78dc3d88830d4be6f4b800"


def kinds(refs=0, types=0, others=0, compile_errors=0, modules=0):
    return struct.pack("<7IB", compile_errors, modules, refs, types, 0, 0, others, 0)


def mask(bits):
    return struct.pack("<QB", bits, 0xfe)


def expect_timed(output, before, calls, *, seq=1, errors=0, data, trailer=b"", after=b""):
    expected = before + done(seq, errors, data + bytes(REPORT.size) + trailer) + after
    offset = len(expected) - len(after) - len(trailer) - REPORT.size
    require(len(output) == len(expected) and output[:offset] == expected[:offset]
            and output[offset + REPORT.size:] == expected[offset + REPORT.size:],
            "unexpected combined V8 diagnostic frame")
    timing = REPORT.unpack_from(output, offset)
    require(timing[:7] == calls and timing[-1] == 255, "wrong timing before Web API hints")


def check_order(worker):
    names = re.findall(r"^WEB_API\(([a-zA-Z][a-zA-Z0-9]*)\)$", LIST.read_text("ascii"), re.M)
    require(len(set(names)) == len(names) == 64
            and hashlib.sha256(" ".join(names).encode("ascii")).hexdigest() == ORDER,
            "REFGLOBALS1 bit order changed")
    # Test every bit and distinguish every pair of bit positions in seven runs.
    # Synthetic errors also demonstrate why the mask is only a hint.
    for selector in (0, 1, 2, 4, 8, 16, 32):
        chosen = [i for i in range(64) if selector == 0 or i & selector]
        steps = [(0, f'throw new ReferenceError("{names[i]} is not defined")') for i in chosen]
        output = run(worker, request(1, FLAGS | FLUSH, BOOT + steps) + REPLY)
        data = DOM + kinds(len(steps)) + mask(sum(1 << i for i in chosen))
        require(output == LOOKUP + done(1, len(steps), data), "incorrect Web API bit mapping")


def clues(reference=0, type_error=0):
    return struct.pack("<IIB", reference, type_error, 0xfd)


def check_clues(worker):
    vocab = LIST.with_name("v8-api-names.inc").read_text("ascii")
    names = re.findall(r'"([a-zA-Z_$][a-zA-Z0-9_$]*)"', vocab)
    digest = hashlib.sha256(" ".join(names).encode("ascii")).hexdigest()
    require(len(names) == len(set(names)) == 683
            and digest == "2bf57fd543bd4668c26432f1c00a7b30825dd4df8e2050092a34d974077039a8",
            "APICLUES001 changed wire order")
    flags = FLAGS | CLUES
    first = request(1, flags, BOOT + [(0, "1"), (0, "throw new ReferenceError('Document is not defined')")])
    second = request(2, flags | FLUSH, [(0, "void (void 0).appendChild"),
                                        (0, "void __unlistedOfflineFixture"), (0, "null.other")])
    data = DOM + kinds(2, 2) + mask(0) + clues(2 << 16 | 1 << 12 | 62, 3 << 16 | 3 << 12 | 332)
    output = run(worker, first + REPLY + second)
    require(output == LOOKUP + done(1, 1) + done(2, 3, data), "wrong first error or author step")
    trap = """let touched = false;
        throw Object.defineProperty(new TypeError(), 'message', {
            get() { touched = true; return 'Illegal invocation'; }
        });"""
    attempts = [
        (trap, "throw new ReferenceError('x'.repeat(500000))", 0, 0),
        ("null.privateName", "void __unlistedOfflineFixture", 4, 1),
        ("throw new TypeError('Illegal invocation')", "throw new ReferenceError('unknown')", 10, 0),
    ]
    for a, b, op_t, op_r in attempts:
        steps = [(0, a), (0, b), (0, "if (globalThis.touched || (typeof touched !== 'undefined' && touched)) throw 1")]
        output = run(worker, request(1, flags | FLUSH, BOOT + steps) + REPLY)
        data = DOM + kinds(1, 1) + mask(0) + clues(2 << 16 | op_r << 12, 1 << 16 | op_t << 12)
        require(output == LOOKUP + done(1, 2, data), "callback or disclosure of unlisted data")


def check_receiver(worker):
    flags = FLAGS | CLUES | RECEIVER
    # Deliberately use a synthetic alias: this is a spelling clue only.
    tests = [
        ("const n={}; n.plugins.length", 3, 511, 37),
        ("const n={}; n.plugins[0]", 3, 0, 37),
        ("const n={}; n.implementation.createHTMLDocument('draft')", 3, 0, 63),
        ("void '😀'; let x; x.privateName", 3, 0, 1),
        ("const n={}; n.privateName.length", 3, 511, 3),
        ("const n=[]; n[495].length", 3, 511, 4),
        ("null.length", 4, 511, 0),
        ("throw new TypeError(`Cannot read properties of undefined (reading 'length')`)", 3, 511, 0),
        ("""let touched = 0;
            const test = () => { touched++; return 'length'; };
            Error.prepareStackTrace = test;
            throw Object.defineProperty(new TypeError(), 'message', {get:test})""", 0, 0, 0),
    ]
    for src, op, api, receiver in tests:
        first = request(1, flags, BOOT + [(0, src)]) + REPLY
        next_steps = [(0, "if (globalThis.touched || (typeof touched !== 'undefined' && touched)) throw 1"),
                      (0, "let y; y.length")]
        data = DOM + kinds(types=2) + mask(0) + clues(0, 1 << 16 | op << 12 | api)
        output = run(worker, first + request(2, flags | FLUSH, next_steps))
        require(output == LOOKUP + done(1, 1) + done(2, 1, data + bytes([receiver, 0xfc])),
                "wrong V8 receiver, changed first clue, or user callback")
    for previous, later in ((flags, flags ^ RECEIVER), (flags ^ RECEIVER, flags)):
        stream = request(1, previous, BOOT) + REPLY + request(2, later | FLUSH)
        require(run(worker, stream) == LOOKUP + done(1), "changed receiver flag accepted")
    # The inspected source index is separate from the diagnostic flag.
    observed = request(1, flags | INSPECTOR | FLUSH, BOOT) + REPLY
    expected = DOM + kinds() + mask(0) + clues() + bytes([0, 0xfc])
    require(run(worker, observed) == LOOKUP + done(1, data=expected), "receiver changed inspector frame")


def check_misses(worker):
    plain = FLAGS | CLUES | RECEIVER
    flags = plain | MISSES

    def tail(*ids):
        return struct.pack("<4HB", *ids, *([0] * (4 - len(ids))), 0xfb)

    # Fixed offline DOM fixture. XPathResult is intentionally absent.
    # Distinguish an actual missing own/inherited property from an accessor,
    # explicit undefined, a deleted built-in, and text in a comment.
    tests = [
        ("const a=window.XPathResult;a.prototype", 1, [320]),
        ("const alias=globalThis['XPathResult'];alias.prototype", 2, [320]),
        ("function f(a){return a.prototype} f(globalThis.XPathResult)", 1, [320]),
        ("function f(v,a){return a.prototype} f(Math.min(1,2),window.XPathResult)", 1, [320]),
        ("function f(v,a){return a.prototype} f({},window.XPathResult)", 1, [320]),
        ("const k='XPathResult', a=window[k]; a.prototype", 1, [320]),
        ("let k='XPathResult'; k='private'; const a=window[k]; a.prototype", 1, []),
        ("function f(k){var x=self[k]; x.prototype} f('XPathResult')", 1, [320]),
        ("function f(n,a){var x=window[a]; x.prototype} f(Math.min(1,2),'XPathResult')", 1, [320]),
        ("function f(n,a){var x=window[a]; x.prototype} f('XPathResult','private')", 1, []),
        ("function f(a){let x; x.prototype} f('XPathResult')", 1, []),
        ("function f(k){const x=window[k]; x.prototype} f('XPathResult'+'X')", 1, []),
        ("function f(a){a.prototype}function g(b){f(b)}g(self.XPathResult)", 1, [320]),
        ("function f(a){a.prototype}function g(k){f(self[k])}g('XPathResult')", 1, [320]),
        ("function f(a){a.prototype} const k='XPathResult'; f(window[k])", 1, [320]),
        ("function f(a){a.prototype}function g(b){f(b)}function h(c){g(c)}h(self.XPathResult)", 1, []),
        ("function f(a){a.prototype} Error.stackTraceLimit=0; f(self.XPathResult)", 1, [320]),
        ("let a=window.AudioWorklet; void window.AudioData;void window.RTCDataChannel;"
         "void window.WebGLTexture;void window.XPathResult;a.prototype", 1, [320, 302, 230, 12]),
        ("void window.AudioContext; void window.XPathResult; let a=self.AudioContext;a.prototype",
         1, [11, 320]),
        ("delete window.HTMLElement;const a=window.HTMLElement;a.prototype", 1, []),
        ("window.XPathResult=undefined;const a=window.XPathResult;a.prototype", 1, []),
        ("Object.getPrototypeOf(window).XPathResult=undefined; const a=window.XPathResult;a.prototype",
         1, []),
        ("const a=window.privateFixtureName;a.prototype", 1, []),
        ("const a=window.XPathResultX;a.prototype", 1, []),
        ("const a=window['XPathResult'+'x'];a.prototype", 1, []),
        ("const a=window['XPathResult\\x00'];a.prototype", 1, []),
        ("let a;void 'window.XPathResult '; /* window.XPathResult */ a.prototype", 1, []),
        ("let a; // window.XPathResult\na.prototype", 1, []),
        ("let a; a.prototype; window.XPathResult", 1, []),
        ("throw new TypeError(\"Cannot read properties of undefined (reading 'prototype')\")", 0, []),
        ("""let touched=0;
            const trap=()=>{touched++;};
            Object.defineProperty(window, 'XPathResult',{get:trap});
            Error.prepareStackTrace=trap;
            let a=window.XPathResult; touched--; a.prototype""", 1, []),
        ("""let touched=0; const trap=()=>{touched++;};
            const handler={getOwnPropertyDescriptor:trap,has:trap,getPrototypeOf:trap};
            Object.setPrototypeOf(globalThis,new Proxy({},handler));
            let a; 0&&window.XPathResult; a.prototype""", 1, []),
    ]
    # The short look-back sees none of the declarations in these cases.
    # Only the binding of the failed receiver qualifies for a second pass.
    gap = 'void 0;' * 126
    tests.extend([
        ("const n=16/2; const C=self.XPathResult;" + gap + "C.prototype", 1, [320]),
        ("const n=16; const d=n/2; const C=self.XPathResult;" + gap + "C.prototype", 1, [320]),
        ("const p=/[a-z/]+/i; const C=window.XPathResult;" + gap + "C.prototype", 1, [320]),
        (r"const p=/a\/b/g; const C=window.XPathResult;" + gap + "C.prototype", 1, [320]),
        ("const p=`not a declaration`; const C=window.XPathResult;" + gap + "C.prototype", 1, [320]),
        ("function f(){return /foo/} const C=window.XPathResult;" + gap + "C.prototype", 1, [320]),
        ("const C=window.XPathResult;" + gap + "if(true){C.prototype}", 1, [320]),
        ("const C=window.XPathResult;" + gap + "if(false){}else{C.prototype}", 1, [320]),
        ("const C=window.XPathResult;" + gap + "if(1){if(true){C.prototype}}", 1, [320]),
        ("function f(C){if(true){C.prototype}} const v=window.XPathResult;" + gap + "f(v)", 1, [320]),
        ("function f(C){C.prototype} const p=/x/; const v=window.XPathResult;" + gap + "f(v)", 1, [320]),
        ("const C=window.XPathResult;" + gap + "if(!0){C.prototype}", 1, [320]),
        ("let C=self.XPathResult;const of=4;of/(C=void 0)/2;" + gap + "C.prototype", 1, []),
        ("let C=self.XPathResult;const obj={return:4};obj.return/(C=void 0)/2;" + gap + "C.prototype", 1, []),
        ("const C=self.XPathResult;" + gap + "if(true){let C;C.prototype}", 1, []),
        ("const C=self.XPathResult;" + gap + "function f(C){C.prototype}f()", 1, []),
        ("const C=self.XPathResult;" + gap + "try{throw undefined}catch(C){C.prototype}", 1, []),
        ("const C=self.XPathResult;" + gap + "for(let C of [undefined]){C.prototype}", 1, []),
        ("let C;const p=/;const C=window.XPathResult;/;" + gap + "C.prototype", 1, []),
        ("let C;function p(){return /;var C=window.XPathResult;/}" + gap + "C.prototype", 1, []),
        ("let C;const p=`;const C=window.XPathResult;`;" + gap + "C.prototype", 1, []),
        ("let C=window.XPathResult;const m=`${C=void 0}`;" + gap + "C.prototype", 1, []),
        ("let C=window.XPathResult;const m=2/(C=void 0);" + gap + "C.prototype", 1, []),
        ("const n=8/2;const C=self.privateName;" + gap + "C.prototype", 1, []),
        ("let touched=0;const n=8/2;const C=self.XPathResult;Object.defineProperty(window,'XPathResult',"
         "{get:()=>touched++});" + gap + "C.prototype", 1, []),
        ("var t=0,w=self,C=w.XPathResult;" + gap + "C.prototype", 1, [320]),
        ("const t=Math.min(1,2),C=window.XPathResult;" + gap + "C.prototype", 1, [320]),
        ("let t=0,k='XPathResult',C=window[k];" + gap + "C.prototype", 1, [320]),
        ("function f(w){var t=0,C=w.XPathResult;" + gap + "C.prototype}f(window)", 1, [320]),
        ("function f(C){C.prototype}var t=0,z=window.XPathResult;" + gap + "f(z)", 1, [320]),
        ("let C;var t=0;t=1,C=window.XPathResult;" + gap + "C.prototype", 1, []),
        ("let C;var t=Math.min(1,C=window.XPathResult);" + gap + "C.prototype", 1, []),
        ("let t=0,C=window.XPathResult;C=undefined;" + gap + "C.prototype", 1, []),
        ("let t=0,w={},C=w.XPathResult;" + gap + "C.prototype", 1, []),
        ("let t=0,C=self.notAStandardInterface;" + gap + "C.prototype", 1, []),
        ("let t=0,C=self.XPathResult;self.XPathResult=undefined;" + gap + "C.prototype", 1, []),
        ("const z=globalThis.XPathResult;" + gap + "function f(a,b){b.prototype}f(0,z)", 1, [320]),
        ("const w=window;let a=w.XPathResult;" + gap + "a.prototype", 1, [320]),
        ("const w={};let a=w.XPathResult;" + gap + "a.prototype", 1, []),
        ("let a=window.XPathResult; if(true) {a=undefined;}" + gap + "a.prototype", 1, []),
        ("const a = window.XPathResult;" + gap + "a.prototype", 1, [320]),
        ("const k = 'XPathResult';" + gap + "const a=self[k];" + gap + "a.prototype", 1, [320]),
        ("const x=window['XPathResult'];" + gap + "let alias=x;alias.prototype", 2, [320]),
        ("function f(a,b){b.prototype} const z=globalThis.XPathResult;" + gap + "f({},z)", 1, [320]),
        ("function f(b){b.prototype} function g(q){f(q)} const z=self.XPathResult;" + gap + "g(z)",
         1, [320]),
        ("function f(q){const a=self[q];" + gap + "a.prototype} f('XPathResult')", 1, [320]),
        ("function f(w,k){const C=w[k];" + gap + "C.prototype}f(window,'XPathResult')", 1, [320]),
        ("function f(k,v,w){const C=w[k];" + gap +
         "C.prototype}f('XPathResult',Math.min(1,2),self)", 1, [320]),
        ("function f(w){const C=w.XPathResult;" + gap + "C.prototype}f(globalThis)", 1, [320]),
        ("function f(w){const C=w['XPathResult'];" + gap + "C.prototype}f(window)", 1, [320]),
        ("const w=self;const C=w['XPathResult'];" + gap + "C.prototype", 1, [320]),
        ("function f(w,k){const C=w[k];" + gap + "C.prototype}f({},'XPathResult')", 1, []),
        ("function f(w,k){w={};const C=w[k];" + gap + "C.prototype}f(window,'XPathResult')", 1, []),
        ("function f(a,w,k){const C=w[k];" + gap + "C.prototype}f(...[0,{}],window,'XPathResult')", 1, []),
        ("function f(w,k){const C=w[k];" + gap + "C.prototype}f(window,'private')", 1, []),
        ("function f(w){const C=w['XPathResult'];" + gap + "C.prototype}f({})", 1, []),
        ("const a=window.privateFixtureName;" + gap + "a.prototype", 1, []),
        ("let a=window.XPathResult; a=undefined;" + gap + "a.prototype", 1, []),
        ("const a=self.XPathResult; window.XPathResult=undefined;" + gap + "a.prototype", 1, []),
        ("let a; /* const a=self.XPathResult; */" + gap + "a.prototype", 1, []),
        ("let a; void 'const a=self.XPathResult;';" + gap + "a.prototype", 1, []),
        ("const a=window.XPathResult;" + 'void 0;' * 600 + "a.prototype", 1, []),
        ("let touched=0;const a=window.XPathResult;Object.defineProperty(window,'XPathResult',"
         "{get:()=>touched++});" + gap + "a.prototype", 1, []),
    ])
    for index, (src, receiver, ids) in enumerate(tests):
        first = request(1, flags, BOOT + [(0, "1")] * 8) + REPLY
        second = request(2, flags, [(0, src)])
        after = [(0, "if (typeof touched !== 'undefined' && touched) throw 1"),
                 (0, "let later=window.WebGLTexture;later.prototype")]
        data = DOM + kinds(types=2) + mask(0) + clues(0, 9 << 16 | 3 << 12 | 573)
        data += bytes([receiver, 0xfc]) + tail(*ids)
        output = run(worker, first + second + request(3, flags | FLUSH, after))
        require(output == LOOKUP + done(1) + done(2, 1) + done(3, 1, data),
                f"wrong fixed interface hints or callback in offline case {index}")

    for initial, final in ((plain, flags), (flags, plain)):
        stream = request(1, initial, BOOT) + REPLY + request(2, final | FLUSH)
        require(run(worker, stream) == LOOKUP + done(1), "candidate flag changed mid-batch")
    for invalid in (MISSES, FLAGS | CLUES | MISSES):
        require(not run(worker, request(1, invalid | FLUSH, BOOT)), "unguarded candidate request")

    # A global interceptor would change Object.preventExtensions/seal/freeze.
    # Compare the page-visible outcomes byte-for-byte with tracing disabled.
    for expression in (
        "Reflect.ownKeys(window).map(String).sort().join(',')",
        "JSON.stringify([typeof XPathResult,'XPathResult' in window,Object.hasOwn(window,'XPathResult'),"
        "Reflect.getOwnPropertyDescriptor(window,'XPathResult')])",
        "Reflect.preventExtensions(window)", "Object.seal(window)===window",
        "Object.freeze(window)===window",
        "(()=>{Error.stackTraceLimit=0;return new Error().stack})()",
    ):
        steps = BOOT + [(0, "document.body.textContent=String(" + expression + ")")]
        regular = run(worker, request(1, FLUSH, steps) + REPLY)
        probed = run(worker, request(1, flags | FLUSH, steps) + REPLY)
        trailer = kinds() + mask(0) + clues() + bytes([0, 0xfc]) + tail()
        skip = len(LOOKUP) + 4
        require(regular.startswith(LOOKUP) and probed.startswith(LOOKUP)
                and probed[skip:] == regular[skip:] + trailer,
                "opt-in diagnostics changed visible global properties or stack behavior")

    # Later batches, a different failed property, and a preceding failed
    # module must not supply extra hints for the original script.
    first = request(1, flags | FLUSH, BOOT + [(0, "let a=window.XPathResult;a.length")]) + REPLY
    later = request(2, FLUSH, [(0, "let b=window.XPathResult;b.prototype")])
    data = DOM + kinds(types=1) + mask(0) + clues(0, 1 << 16 | 3 << 12 | 511)
    data += bytes([1, 0xfc]) + tail()
    require(run(worker, first + later) == LOOKUP + done(1, 1, data) + done(2, 1, DOM),
            "wrong property or hints outside the first batch")
    first = request(1, flags | INSPECTOR | FLUSH, BOOT + [(6, "throw new TypeError()")]) + REPLY
    expected = DOM + kinds(modules=1) + mask(0) + clues() + bytes([0, 0xfc]) + tail()
    require(run(worker, first) == LOOKUP + done(1, 1, expected), "module confused with classic script")


def check_fragments(worker):
    flags = FLAGS | INSPECTOR | TIMING
    # Force ordinary V8 lookup failures even after these globals are implemented.
    a = (0, "delete globalThis.IntersectionObserver; void IntersectionObserver")
    b = (0, "delete globalThis.Blob; void Blob")
    first = request(1, flags, BOOT + [a]) + REPLY
    second = request(2, flags | FLUSH, [a, b])
    later = request(3, FLUSH, [b])
    output = run(worker, first + second + later + request(4, FLAGS | FLUSH))
    expect_timed(output, LOOKUP + done(1, 1), (1, 1, 2, 3, 0, 0, 1),
                 seq=2, errors=2, data=DOM + kinds(3), trailer=mask((1 << 9) | (1 << 32)),
                 after=done(3, 1, DOM))

    for flags, data in ((0, DOM), (KINDS, DOM + kinds(1))):
        output = run(worker, request(1, flags | FLUSH, BOOT + [a]) + REPLY)
        require(output == LOOKUP + done(1, 1, data), "unsolicited Web API mask")
    for flags in (GLOBALS, GLOBALS | TIMING, FLAGS | 2, FLAGS | 4, KINDS | 8, 8):
        require(not run(worker, request(1, flags | FLUSH, BOOT)), "invalid flags accepted")
    for initial, final in ((KINDS, FLAGS), (FLAGS, KINDS), (0, FLAGS), (FLAGS, 0),
                           (FLAGS | CLUES, FLAGS), (FLAGS, FLAGS | CLUES)):
        stream = request(1, initial, BOOT) + REPLY + request(2, final | FLUSH)
        require(run(worker, stream) == LOOKUP + done(1), "changed flags accepted")


def check_untrusted(worker):
    hostile = """
        const R = ReferenceError, exact = "window is not defined";
        let touched = 0;
        const trap = () => { touched++; return exact; };
        const handler = {get:trap, getPrototypeOf:trap, getOwnPropertyDescriptor:trap, has:trap};
        const sample = new R(exact), indirect = new R();
        const boxed = new Proxy(new String(exact), handler);
        const inherited = new R(), revoked = Proxy.revocable(new R(exact), handler);
        revoked.revoke();
        Object.defineProperty(indirect, "message", {value:boxed});
        for (const key of ["stack","message","name","constructor","toString",Symbol.toPrimitive])
            Object.defineProperty(sample, key, {get:trap});
        Object.defineProperty(R.prototype, "message", {value:exact});
        Object.defineProperty(globalThis, "ReferenceError", {get:trap});
        Error.prepareStackTrace = trap;
        throw sample;
    """
    refs = [
        hostile, "throw indirect", "throw inherited",
        "throw new R('x'+exact)", "throw new R(exact+'\\x00')",
        "throw new R(exact+'\\n')", "throw new R(exact.toUpperCase())",
        "throw new R('x'.repeat(500000))", "void __unlistedOfflineFixture",
    ]
    others = [
        "throw new Proxy(new R(exact),handler)", "throw revoked.proxy",
        "throw Object.setPrototypeOf(new R(exact),new Proxy({},handler))",
        "throw Object.create(R.prototype,{message:{value:exact}})", "throw exact",
    ]
    steps = [(0, src) for src in refs + others + ["throw new TypeError(exact)"]]
    steps += [(0, "("), (6, "throw new R(exact)"), (0, "if (touched) throw 1")]
    output = run(worker, request(1, FLAGS | FLUSH, BOOT + steps) + REPLY)
    counters = kinds(len(refs), 1, len(others), 1, 1)
    require(output == LOOKUP + done(1, len(steps) - 1, DOM + counters + mask(0)),
            "unexpected Web API hint, callback or error count")


def check_capacity(worker, misses=False):
    flat = (b'[[[1,0,"html",[],""],[2,1,"head",[],""],[3,1,"body",[],""],'
            b'[4,3,"#text",[],"!"]],[],[],null,false,null,null,0]')
    for timing, boundaries in ((0, (0, 9, 28, 29, 37, 38, 46, 47)), (TIMING, (38, 85, 86, 94, 95, 103, 104))):
        extra = RECEIVER | MISSES if misses else 0
        if misses:
            boundaries = (105, 106, 114, 115) if timing else (48, 49, 57, 58)
        for free in boundaries:
            size = (512 << 10) - 13 - len(flat) + 1 - free
            steps = BOOT + [(0, f'document.body.textContent="x".repeat({size})')]
            output = run(worker, request(1, FLAGS | CLUES | extra | timing | FLUSH, steps) + REPLY)
            data = flat.replace(b"!", b"x" * size) + (kinds() if free >= 29 else b"")
            trailer = mask(0) if free >= (95 if timing else 38) else b""
            if free >= (104 if timing else 47):
                trailer += clues()
            if misses and free >= (106 if timing else 49):
                trailer += bytes([0, 0xfc])
            if misses and free >= (115 if timing else 58):
                trailer += bytes(8) + bytes([0xfb])
            if timing and free >= 86:
                expect_timed(output, LOOKUP, (1, 1, 2, 1, 0, 0, 1), data=data, trailer=trailer)
            else:
                require(output == LOOKUP + done(1, data=data + trailer), "Web API trailer priority")


def check(worker):
    with Path(worker).open("rb") as source, mmap.mmap(source.fileno(), 0, access=mmap.ACCESS_READ) as image:
        require(image.find(b"OBV1:REFGLOBALS1") % 16 == 0, "missing aligned Web API capability")
        require(image.find(b"OBV1:APICLUES001") % 16 == 0, "missing aligned API clues capability")
        if image.find(b"OBV1:RECEIVER001") % 16 == 0:
            check_receiver(worker)
        if image.find(b"OBV1:APIMISS0001") % 16 == 0:
            check_misses(worker)
            check_capacity(worker, misses=True)
    check_order(worker)
    check_clues(worker)
    check_fragments(worker)
    check_untrusted(worker)
    check_capacity(worker)
    print("V8_GLOBALS_PASS  64 globals, 683 API names, inert errors, opt-in and trailer priority")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("worker", type=Path)
    check(parser.parse_args().worker.resolve(strict=True))
