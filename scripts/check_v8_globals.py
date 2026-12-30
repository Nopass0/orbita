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


def check_late_thrown(worker, *, quota_details=False):
    """Additional numeric categories never depend on an author getter or log text."""
    def batch(seq, steps=(), *, extra=0x18, flush=True):
        data = bytearray(request(seq, FLAGS | CLUES | (FLUSH if flush else 0), steps))
        data[15] |= extra
        return bytes(data)

    def payload(errors=0, ordinal=1, category=0):
        value = DOM + kinds(others=errors) + mask(0) + clues()
        return value + (struct.pack("<IB", ordinal << 16 | category, 0xf9) if category else b"")

    prefix = batch(1, BOOT) + REPLY
    expect = LOOKUP + done(1, 0, payload())
    # Only the first Other in each reply is classified. Ordinals count
    # author commands across fragments and start over after each flush.
    stream = prefix + batch(2, [(0, "let touched=0")], flush=False)
    functions = [
        ("throw 'private string'", 3),
        ("throw 12345", 4),
        ("throw null", 2),
        ("throw {get name(){++touched}}", 5),
        ("throw new Proxy(Error('private'),{getPrototypeOf(){++touched}})", 6),
        ("throw Error('private')", 7),
        ("throw EvalError('private')", 8),
        ("throw URIError('private')", 9),
        ("throw new AggregateError([])", 10),
        ("throw new (class extends Error {})", 11),
        ("throw new DOMException('private','unlisted')", 12),
        ("throw new DOMException('private','QuotaExceededError')", 17),
        ("throw new DOMException('private','NetworkError')", 24),
        ("throw Object.defineProperty(new DOMException(), 'name', {get(){++touched}})", 12),
        ("throw new Error('private name',{cause:new Proxy({},{get(){++touched}})})", 7),
    ]
    if quota_details:
        labels = (
            "Definition limit",
            "Web storage quota exceeded",
            "Fragment limit",
            "Style sheet limit",
            "Message task limit",
            "Message queue full",
            "Clone limit",
            "History limit",
            "Canvas path limit",
            "WebSocket limit",
            "WebSocket queue limit",
            "Too many media controls",
            "Too many video callbacks",
            "Media buffer is full",
            "Random byte quota exceeded",
        )
        functions.extend((f"throw new DOMException('{label}','QuotaExceededError')", category)
                         for category, label in enumerate(labels, 25))
        functions.extend([
            ("throw Object.defineProperty(new DOMException('', 'QuotaExceededError'),"
             "'message',{get(){++touched;return 'Definition limit'}})", 17),
            ("throw Object.defineProperty(new DOMException('', 'QuotaExceededError'),"
             "'message',{value:{toString(){++touched;return 'Definition limit'}}})", 17),
            ("throw new DOMException('Definition limit ','QuotaExceededError')", 17),
            ("throw new DOMException('Definition limit','NotFoundError')", 14),
        ])
    expect += done(2)
    for n, (code, category) in enumerate(functions, 3):
        stream += batch(n, [(0, code), (0, "throw 1")])
        expect += done(n, 2, payload(2, 2 if n == 3 else 1, category))
    end = len(functions) + 3
    stream += batch(end, [(0, "if (touched) throw 1")])
    require(run(worker, stream) == expect + done(end, 0, payload()),
            "unexpected extra throw category or author callback")
    initial = batch(1, BOOT + [(0, "throw new Error('private')")]) + REPLY
    require(run(worker, initial) == LOOKUP + done(1, 1, payload(1)), "classified an initial throw")
    require(not run(worker, batch(1, BOOT, extra=0x08) + REPLY), "accepted unnegotiated throw flag")
    require(run(worker, prefix + batch(2, extra=0x10)) == LOOKUP + done(1, 0, payload()),
            "changed late throw negotiation")
    print("V8_LATE_THROW_PASS  fixed categories, no callbacks and clean batch boundaries")


def check_late_rejections(worker):
    """An escaped page callback cannot export its message or forge another operation."""
    from check_v8_inspector import packet
    from check_v8_timing import MOUNT

    def tagged(seq, steps):
        frame = bytearray(request(seq, FLAGS | CLUES | FLUSH, steps))
        frame[15] |= 0x10
        return bytes(frame)

    # Enable optional per-request counters for the document, then break
    # iteration during a timer turn. Do not stringify the thrown payload.
    mount = MOUNT[:-1] + ',false,null,"UTF-8",true,true]'
    prefix = tagged(1, [(3, ""), (4, mount), BOOT[2]]) + REPLY
    first = run(worker, prefix)
    require(first.startswith(LOOKUP) and len(first) > len(LOOKUP) + 13, "missing settled browser")
    poison = """Map.prototype[Symbol.iterator] = function() {
        throw { secret:'not-on-wire', toString(){ throw 1 } };
    }"""
    for steps, code in [
            ([(4, "[")], 3),
            ([(4, "[999]")], 4),
            ([(0, poison), (4, "[3,234]")], 26),
            ([(0, "Map.prototype[Symbol.iterator]=()=>{throw 0x4f520011}"), (4, "[3,235]")], 26)]:
        output = run(worker, prefix + tagged(2, steps))
        require(output == first + packet(2, bytes([code]), 2),
                "wrong private rejection, nonterminal packet or exposed exception data")
    old = request(1, FLUSH, BOOT) + REPLY + request(2, FLUSH, [(4, "[999]")])
    require(run(worker, old) == LOOKUP + done(1, 0, DOM) + packet(2, b"", 2),
            "changed the ordinary terminal reply")
    print("V8_LATE_REJECTION_PASS  bounded terminal operation, legacy reply unchanged")


def check_late(worker):
    """No late script can replace the prototypes captured before bootstrap."""
    def tagged(sequence, flags, steps=()):
        frame = bytearray(request(sequence, flags, steps))
        frame[15] |= 0x10
        return bytes(frame)

    basic = FLAGS | CLUES
    prefix = tagged(1, basic | RECEIVER | FLUSH, BOOT) + REPLY
    clean = DOM + kinds() + mask(0) + clues()
    first = LOOKUP + done(1, 0, clean + bytes([0, 0xfc]))
    poison = """let touched = 0;
        Object.defineProperty(globalThis, "TypeError", {get(){ touched++; throw 1; }});
        void (void 0).appendChild"""
    stream = prefix + tagged(2, basic, [(0, poison)]) + tagged(3, basic | FLUSH, [
        (0, "throw ReferenceError('Document is not defined')"), (0, "if (touched) throw 1")])
    codes = clues(2 << 16 | 1 << 12 | 62, 1 << 16 | 3 << 12 | 332)
    seen = first + done(2, 1) + done(3, 1, DOM + kinds(1, 1) + mask(0) + codes)
    # Later counters and ordinals start at zero even after split batches.
    stream += tagged(4, basic | FLUSH, [(0, "null.privateField")])
    seen += done(4, 1, DOM + kinds(types=1) + mask(0) + clues(0, 1 << 16 | 4 << 12))
    require(run(worker, stream + tagged(5, basic | FLUSH)) == seen + done(5, 0, clean),
            "unexpected late exception code or untrusted accessor")
    for invalid in [request(2, FLUSH), tagged(2, basic | RECEIVER | FLUSH),
                    tagged(2, FLAGS | FLUSH), request(2, basic | FLUSH)]:
        require(run(worker, prefix + invalid) == first, "changed the negotiated late profile")
    old = request(1, basic | FLUSH, BOOT) + REPLY
    require(run(worker, old + tagged(2, basic | FLUSH)) == LOOKUP + done(1, 0, clean),
            "late reporting must be requested before startup")
    require(not run(worker, tagged(1, FLAGS | FLUSH, BOOT) + REPLY),
            "late profile without API clues")
    print("V8_LATE_KINDS_PASS  inert prototypes, split replies and old profiles")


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


def site_request(seq, flags, steps=()):
    # The high bit of the count is independent of inspector and timing.
    data = bytearray(request(seq, flags, steps))
    data[15] |= 0x80
    return bytes(data)


def check_read_detail(worker):
    flags = FLAGS | CLUES | RECEIVER | MISSES

    def extended(seq, bits, steps):
        data = bytearray(site_request(seq, bits, steps))
        data[15] |= 0x40
        return bytes(data)

    helpers = """function choose(){return 'XPath'+'Result'}
                 function secret(){return 'privateCase'}"""
    setup = BOOT + [(0, helpers)] + [(0, "1")] * 7
    first = extended(1, flags, setup) + REPLY
    before = DOM + kinds(types=1) + mask(0) + clues(0, 9 << 16 | 3 << 12 | 573)
    before += bytes([1, 0xfc])
    for prefix, code, stop in (
        ('const x=window[choose()];', 320, 0),
        ('const x=window[secret()];', 0, 14),
        ('const x=window[choose()+"π"];', 0, 14),
        ('const x=window[choose()];if(1)', 0, 17),
        ('for(let i=0;i<64;i++)window[choose()];const x=window[choose()];', 0, 13),
        ('for(let i=0;i<2048;i++)window[secret()];const x=window[choose()];', 0, 12),
    ):
        script = prefix + "Object.create(x.prototype)"
        expected = before + struct.pack("<4HB", code, 0, 0, 0, 0xfb)
        expected += struct.pack("<3BHB", 0 if code else 6, 0 if code else 6, stop, 0, 0xfa)
        data = run(worker, first + extended(2, flags | FLUSH, [(0, script)]))
        require(data == LOOKUP + done(1) + done(2, 1, expected),
                f"incorrect closed global-read classification {stop}")
    # No upgrade in the middle of the first series of fragments.
    require(run(worker, first + site_request(2, flags | FLUSH)) == LOOKUP + done(1),
            "accepted changed read protocol")
    malformed = bytearray(request(1, flags, BOOT))
    malformed[15] |= 0x40
    require(not run(worker, bytes(malformed) + REPLY), "read protocol without use-site")


def check_filter_detail(worker):
    flags = FLAGS | CLUES | RECEIVER | MISSES

    def extended(seq, bits, steps, mask=0x60):
        data = bytearray(site_request(seq, bits, steps))
        data[15] |= mask
        return bytes(data)

    # One extra prototype is enough to exhaust the legacy four visits.
    # Change a property after a real index read via the page's own lookup
    # of Object.create. Diagnostics must not invoke a getter or proxy trap.
    helpers = """function known(){return 'No'+'de'}
        function unknown(){return 'XPath'+'Result'}
        function add(n) {
            let p=Window.prototype;
            while(n-->0) p=Object.create(p);
            Object.setPrototypeOf(window,p)
        }
        function effect(fn) {
            const create=Object.create;
            Object.defineProperty(Object,'create',{configurable:true,get(){
                Object.defineProperty(Object,'create',{value:create,configurable:true,writable:true});
                fn();
                return create;
            }});
        }
        let touched=0;"""
    setup = BOOT + [(0, helpers)] + [(0, "1")] * 7
    before = DOM + kinds(types=1) + mask(0) + clues(0, 9 << 16 | 3 << 12 | 573)
    before += bytes([1, 0xfc])
    for prefix, key, code, stop in (
        ("", "unknown", 320, 0),
        ("add(1);", "unknown", 320, 0),
        ("add(4);", "unknown", 320, 0),
        ("add(5);", "unknown", 0, 22),
        ("add(64);", "unknown", 0, 22),
        ("delete window[known()];", "known", 0, 19),
        # Defining the property on window itself triggers a newer observation.
        ("effect(()=>Object.defineProperty(window,unknown(),{get(){++touched}}));", "unknown", 0, 16),
        ("effect(()=>Object.defineProperty(EventTarget.prototype,unknown(),{get(){++touched}}));",
         "unknown", 0, 20),
        ("effect(()=>Object.setPrototypeOf(window,new Proxy(Window.prototype,"
         "{getPrototypeOf(){++touched;throw 1}})));", "unknown", 0, 21),
    ):
        script = prefix + f"const x=window[{key}()];Object.create(x.prototype)"
        steps = [(0, script), (0, "if(touched)throw 1")]
        for option in (0x40, 0x60):
            # Without PROTOFILT01 retain the old failure category and bound.
            legacy = option == 0x40 and bool(prefix) and stop != 16
            actual_id, reason = (0, 18) if legacy else (code, stop)
            expected = before + struct.pack("<4HB", actual_id, 0, 0, 0, 0xfb)
            expected += struct.pack("<3BHB", 0 if actual_id else 6, 0 if actual_id else 6, reason, 0, 0xfa)
            first = extended(1, flags, setup, option) + REPLY
            data = run(worker, first + extended(2, flags | FLUSH, steps, option))
            require(data == LOOKUP + done(1) + done(2, 1, expected),
                    f"unexpected global-property filter result {reason}")
    # The exact bracket belongs to the helper. Only the caller reveals
    # that the key comes from an expression. A skipped absence check used
    # to look like a failed one, despite an exact read of a missing API.
    indirect = """function readKey(k){const x=window[k];Object.create(x.prototype)}
        function relay(n){readKey(n)}
        function present(){return 'undefined'}
        function privateKey(){return 'privateCase'}"""
    nested = BOOT + [(0, helpers + indirect)] + [(0, "1")] * 7
    for option, script, code, stop in (
        (0x40, "readKey(unknown())", 0, 18),
        (0x60, "readKey(unknown())", 320, 0),
        (0x60, "relay(unknown())", 320, 0),
        (0x60, "readKey(privateKey())", 0, 14),
        (0x60, "try{readKey(unknown())}catch{}readKey(present())", 0, 16),
        (0x60, "try{relay(unknown())}catch{}relay(present())", 0, 16),
        (0x60, "delete window[known()];readKey(known())", 0, 19),
        (0x60, "effect(()=>Object.defineProperty(EventTarget.prototype,unknown(),"
               "{get(){++touched}}));readKey(unknown())", 0, 20),
        (0x60, "effect(()=>Object.setPrototypeOf(window,new Proxy(Window.prototype,"
               "{getPrototypeOf(){++touched;throw 1}})));readKey(unknown())", 0, 21),
        (0x60, "add(5);readKey(unknown())", 0, 22),
    ):
        steps = [(0, script), (0, "if(touched)throw 1")]
        expected = before + struct.pack("<4HB", code, 0, 0, 0, 0xfb)
        expected += struct.pack("<3BHB", 0 if code else 6, 0 if code else 6, stop, 0, 0xfa)
        first = extended(1, flags, nested, option) + REPLY
        data = run(worker, first + extended(2, flags | FLUSH, steps, option))
        require(data == LOOKUP + done(1) + done(2, 1, expected),
                f"unexpected indirect global-property filter result {stop}")
    for start, end in ((0x40, 0x60), (0x60, 0x40)):
        data = extended(1, flags, setup, start) + REPLY + extended(2, flags | FLUSH, [], end)
        require(run(worker, data) == LOOKUP + done(1), "filter changed between fragments")
    require(not run(worker, extended(1, flags, BOOT, 0x20) + REPLY), "filter without read")
    require(not run(worker, extended(1, flags, BOOT + [(0, "1")] * 1022)), "filter relaxed step limit")


def check_observed_read(worker):
    # The same anonymous script-9 failure as in the browser. Define the key
    # suppliers in a different script so no literal is near the throw.
    flags = FLAGS | CLUES | RECEIVER | MISSES
    helpers = """function choose(){return 'XPath'+'Result'}
        function other(){return 'Web'+'GLTexture'}
        function secret(){return 'privateCase'}
        function node(){return 'No'+'de'}
        function present(){return 'undefined'}"""
    setup = BOOT + [(0, helpers)] + [(0, "1")] * 7
    first = site_request(1, flags, setup) + REPLY
    before = DOM + kinds(types=1) + mask(0) + clues(0, 9 << 16 | 3 << 12 | 573)
    before += bytes([1, 0xfc])
    for source, code in (
        ('const x=window[choose()];', 320),
        ('const x=window[choose()],y=', 320),
        ('function C(){};const x=window[choose()];C.prototype=', 320),
        ('const x=self [other(1,2)];', 302),
        ('const x=globalThis[["HTML","FrameSet","Element"].join("")];', 106),
        ('let n=0;const x=window[{toString(){++n;return choose()}}];', 320),
        ('let n=0;Object.defineProperty(window,choose(),{get(){++n}});const x=window[choose()];', 0),
        ('const x=window[choose()];Object.defineProperty(window,choose(),{value:1});', 0),
        ('delete window[node()];const x=window[node()];', 0),
        ('const x=window[choose()+"private"];', 0),
        ('const x=window[choose()+"π"];', 0),
        ('const x=window[choose()+"\\0"];', 0),
        ('const x=window[choose().repeat(10)];', 0),
        ('const x=window[window[choose()]];', 0),
        ('const x=window[choose()]||undefined;', 0),
        ('const x=window[secret()];window[choose()];', 0),
        ('window[choose()];const x=window[secret()];', 0),
        ('const x=window[choose()];window[other()];', 0),
        ('for(let i=0;i<64;i++)window[choose()];const x=window[choose()];', 0),
        ('for(let i=0;i<2048;i++)window[secret()];const x=window[choose()];', 0),
    ):
        steps = [(0, source + "Object.create(x.prototype)")]
        if source.startswith("let n=0;"):
            steps.append((0, "if(n!==1)throw 1"))
        expected = before + struct.pack("<4HB", code, 0, 0, 0, 0xfb)
        expected += struct.pack("<3BHB", 0 if code else 6, 0 if code else 6, 0 if code else 4, 0, 0xfa)
        observed = run(worker, first + site_request(2, flags | FLUSH, steps))
        require(observed == LOOKUP + done(1) + done(2, 1, expected), "incorrect global read hint")
    # The same bracket can run twice in one script. A missing value on a
    # previous branch or at a different call site is not the failed read.
    helper = "function get(k){const x=window[k()];return Object.create(x.prototype)}"
    for script, code in (
        (helper + "get(choose)", 320),
        (helper + "try{get(choose)}catch{}get(present)", 0),
        ("function get(k,t){const x=window[k()];if(t)Object.create(x.prototype)}"
         "get(choose,false);get(present,true)", 0),
        ("for(const k of [choose,present]){const x=window[k()];"
         "if(k===present)Object.create(x.prototype)}", 0),
    ):
        expected = before + struct.pack("<4HB", code, 0, 0, 0, 0xfb)
        expected += struct.pack("<3BHB", 0 if code else 6, 0 if code else 6, 0 if code else 4, 0, 0xfa)
        observed = run(worker, first + site_request(2, flags | FLUSH, [(0, script)]))
        require(observed == LOOKUP + done(1) + done(2, 1, expected), "stale global read")
    # A matching position within a different V8 script must be ignored.
    caller = "function caller(){const x=window[present()];Object.create(x.prototype)}"
    wrong = " " * (caller.index("[") - len("window")) + "window[choose()];caller()"
    old = site_request(1, flags, BOOT + [(0, helpers), (0, caller)] + [(0, "1")] * 6) + REPLY
    miss = before + bytes(8) + bytes([0xfb, 6, 6, 4, 0, 0, 0xfa])
    require(run(worker, old + site_request(2, flags | FLUSH, [(0, wrong)]))
            == LOOKUP + done(1) + done(2, 1, miss), "script identity lost")
    # Without the site request the computed lookup yields no additional code.
    fail = [(0, "const x=window[choose()];Object.create(x.prototype)")]
    plain = request(1, flags, setup) + REPLY + request(2, flags | FLUSH, fail)
    require(run(worker, plain) == LOOKUP + done(1) + done(2, 1, before + bytes(8) + bytes([0xfb])),
            "global read observation without site request")
    # Neither a synthetic property nor a change to JS lookup semantics.
    operations = """const key=choose();
        if (window[key] !== undefined || key in window || Reflect.has(window,key)
            || Object.getOwnPropertyDescriptor(window,key) || Reflect.ownKeys(window).includes(key))
            throw 1;
        window[key]=37;
        if (window[key]!==37 || !(key in window) || !delete window[key]) throw 2;
        if (typeof unknownFixture!=='undefined') throw 3;
        let caught=0;
        try { unknownFixture } catch(e) { if(e instanceof ReferenceError) ++caught }
        if(caught!==1 || window[Symbol()]!==undefined) throw 4;"""
    data = DOM + kinds() + mask(0) + clues() + bytes([0, 0xfc]) + bytes(8) + bytes([0xfb])
    data += bytes(5) + bytes([0xfa])
    require(run(worker, first + site_request(2, flags | FLUSH, [(0, operations)]))
            == LOOKUP + done(1) + done(2, data=data), "global lookup semantics changed")


def check_site(worker):
    flags = FLAGS | CLUES | RECEIVER | MISSES
    tests = [
        ("const a=undefined;a.prototype", 1, 2, 2, 0),
        ('let a;Object.getOwnPropertyDescriptor(a.prototype,"parentNode")', 7, 0, 4, 559),
        ('const a=globalThis.privateConstructor;a.prototype.removeChild', 2, 4, 4, 591),
        ('const key="private";const a=window[key];a.prototype[method]', 3, 6, 4, 0),
        ('function fn(a){return a.prototype;}fn(undefined)', 12, 1, 2, 0),
        ('function fn(a){return Object.create(a.prototype);}fn(undefined)', 6, 1, 2, 0),
        ('let a=void 0;Object.defineProperty(a.prototype,"appendChild",{})', 8, 8, 4, 332),
        ('let a=void 0;Object.keys(a.prototype)', 9, 8, 4, 0),
        ('let a=void 0;function b(){};b.prototype=a.prototype', 5, 8, 4, 0),
        ('let a=void 0;a.prototype["parentNode"]', 2, 8, 4, 559),
        ('let a=void 0;a.prototype["privateKey"]', 3, 8, 4, 0),
        ('let a=void 0;a["prototype"].parentNode', 2, 8, 4, 559),
        ('let a=void 0;a.prototype===null', 13, 8, 4, 0),
        ('let a;for (let f in a.prototype) {}', 11, 0, 4, 0),
        ('let fn=()=>void 0;const a=fn();a.prototype.customHidden', 2, 7, 4, 0),
        ('let a=globalThis.Node;a=undefined;a.prototype["removeChild"]', 2, 0, 3, 591),
        ('const obj={};const a=obj.noop;a.prototype.parentNode', 2, 3, 4, 559),
        ('let a=void 0;Reflect.getOwnPropertyDescriptor(a.prototype,"constructor")', 7, 8, 4, 378),
        ('let a=void 0;Object.getOwnPropertyDescriptor(a.prototype,"parentNode"+extra)', 7, 8, 4, 0),
        ('let a=void 0;a.prototype.parentNodeExtra', 2, 8, 4, 0),
        ('let a=void 0;a.prototype.parentNodeπ', 2, 8, 4, 0),
        ('let a=void 0;a.prototype.' + ' ' * 182 + 'parentNodeX', 2, 8, 4, 0),
        ('let a=void 0;pass(a.prototype)', 10, 8, 4, 0),
    ]
    for index, (source, access, binding, stop, member) in enumerate(tests):
        first = site_request(1, flags, BOOT + [(0, "function pass(){}")] + [(0, "1")] * 7) + REPLY
        second = site_request(2, flags, [(0, source)])
        later = [(0, "let later=window.WebGLTexture;later.prototype")]
        old = DOM + kinds(types=2) + mask(0) + clues(0, 9 << 16 | 3 << 12 | 573)
        old += bytes([1, 0xfc]) + bytes(8) + bytes([0xfb])
        tail = struct.pack("<3BHB", access, binding, stop, member, 0xfa)
        out = run(worker, first + second + site_request(3, flags | FLUSH, later))
        require(out == LOOKUP + done(1) + done(2, 1) + done(3, 1, old + tail),
                f"wrong prototype use or exposed field in offline case {index}")
    # An array callback receives the element, not the source of its body.
    # Check the complete reply, including no accessor invocation by V8 probes.
    body = "const x=window[k];return Object.create(x.prototype);"
    for prefix, suffix, ids, stop in (
        ('["Node","XPathResult","WebGLTexture"].map((k)=>{', '})', [320, 302], 0),
        ('["XPathResult","XPathResult"].forEach(function(k){', '})', [320], 0),
        ('["UnknownFixture","XPathResult"].forEach(k=>{', '})', [], 4),
        ('["XPathResult"+"X"].forEach(k=>{', '})', [], 4),
        ('const names=["XPathResult"];names.forEach(k=>{', '})', [], 2),
        ('window.XPathResult=undefined;["XPathResult"].forEach(k=>{', '})', [], 7),
        ('let n=0;Object.defineProperty(window,"XPathResult",{get(){++n}});'
         '["XPathResult"].forEach(k=>{', '})', [], 7),
        ('[' + ','.join(['"XPathResult"'] * 17) + '].forEach(k=>{', '})', [], 8),
        ('function f(k){', '}f(...["XPathResult"])', [], 4),
        ('function f(k){', '}f("' + 'x' * 210 + '")', [], 9),
        ('function f(k){', '}f()', [], 6),
    ):
        steps = [(0, prefix + body + suffix)]
        if prefix.startswith("let n=0;"):
            steps.append((0, "if(n!==1)throw 1"))
        first = site_request(1, flags, BOOT + [(0, "1")] * 8) + REPLY
        expected = DOM + kinds(types=1) + mask(0) + clues(0, 9 << 16 | 3 << 12 | 573)
        expected += bytes([1, 0xfc]) + struct.pack("<4HB", *(ids + [0] * (4 - len(ids))), 0xfb)
        expected += struct.pack("<3BHB", 0 if ids else 6, 0 if ids else 6, stop, 0, 0xfa)
        observed = run(worker, first + site_request(2, flags | FLUSH, steps))
        require(observed == LOOKUP + done(1) + done(2, 1, expected), "incorrect array callback hint")
    # Only the existing dictionary code crosses the wire. Do not inspect
    # values, run a page getter twice or guess at an unknown expression.
    computed = 'const x=window["HTML"+k+"Element"];Object.create(x.prototype);'
    for source, ids, stop in (
        ('const k="Frame";' + computed, [105], 0),
        ('function f(k){' + computed + '}f("Frame")', [105], 0),
        ('["Frame","FrameSet"].forEach(k=>{' + computed + '})', [105, 106], 0),
        ('["Frame","PrivateFixture"].map(k=>{' + computed + '})', [], 4),
        ('const k="PrivateFixture";' + computed, [], 4),
        ('let k="Frame";k="FrameSet";' + computed, [], 3),
        ('let n=0;Object.defineProperty(window,"HTMLFrameElement",{get(){++n}});'
         'const k="Frame";' + computed, [], 7),
    ):
        steps = [(0, source)]
        if source.startswith("let n=0;"):
            steps.append((0, "if(n!==1)throw 1"))
        first = site_request(1, flags, BOOT + [(0, "1")] * 8) + REPLY
        data = DOM + kinds(types=1) + mask(0) + clues(0, 9 << 16 | 3 << 12 | 573)
        data += bytes([1, 0xfc]) + struct.pack("<4HB", *(ids + [0] * (4 - len(ids))), 0xfb)
        data += struct.pack("<3BHB", 0 if ids else 6, 0 if ids else 6, stop, 0, 0xfa)
        observed = run(worker, first + site_request(2, flags | FLUSH, steps))
        require(observed == LOOKUP + done(1) + done(2, 1, data), "incorrect computed HTML hint")
    # A computed key can be a local literal list indexed by an ordinal or
    # an adjacent counted loop. The receiver's current value is never read.
    indexed = 'const x=window[n[i]];Object.create(x.prototype);'
    for src, ids, stop in (
        ('const n=["Node","XPathResult"];const x=window[n[1]];Object.create(x.prototype)', [320], 0),
        ('const n=["XPathResult","WebGLTexture"],x=self[n[1]];Object.create(x.prototype)', [302], 0),
        ('const n=["Node","XPathResult","WebGLTexture"];for(let i=0;i<n.length;++i){'
         + indexed + '}', [320, 302], 0),
        ('const n=["PrivateFixture","XPathResult"];for(let i=0;i<n.length;i++){'
         + indexed + '}', [], 4),
        ('let n=["XPathResult"];n[0]="PrivateFixture";const x=window[n[0]];'
         'Object.create(x.prototype)', [], 4),
        ('let t=0;Object.defineProperty(window,"XPathResult",{get(){++t}});'
         'var n=["XPathResult"];for(var i=0;i<n.length;i++){' + indexed + '}', [], 7),
        ('let t=0;const n=["XPathResult"];const x=window[n[t++]];'
         'Object.create(x.prototype)', [320], 0),
    ):
        steps = [(0, src)]
        if src.startswith("let t=0;"):
            steps.append((0, "if(t!==1)throw 1"))
        first = site_request(1, flags, BOOT + [(0, "1")] * 8) + REPLY
        data = DOM + kinds(types=1) + mask(0) + clues(0, 9 << 16 | 3 << 12 | 573)
        data += bytes([1, 0xfc]) + struct.pack("<4HB", *(ids + [0] * (4 - len(ids))), 0xfb)
        data += struct.pack("<3BHB", 0 if ids else 6, 0 if ids else 6, stop, 0, 0xfa)
        observed = run(worker, first + site_request(2, flags | FLUSH, steps))
        require(observed == LOOKUP + done(1) + done(2, 1, data), "incorrect indexed interface hint")
    # No secondary hints for hits, another operation or a different receiver.
    for src in ("let x=window.XPathResult;x.prototype", "let x;x.prototype=1",
                "let x;x.querySelector", "window.privateMissing.prototype", "1"):
        steps = BOOT + [(0, src)]
        old = run(worker, request(1, flags | FLUSH, steps) + REPLY)
        new = run(worker, site_request(1, flags | FLUSH, steps) + REPLY)
        tail = old[len(LOOKUP) + 4:]
        enlarged = struct.pack("<I", len(tail) + 6)
        require(old.startswith(LOOKUP) and new == LOOKUP + enlarged + tail + bytes(5) + bytes([0xfa]),
                "site changed a prior field")
    for start, final in ((site_request, request), (request, site_request)):
        stream = start(1, flags, BOOT) + REPLY + final(2, flags | FLUSH)
        require(run(worker, stream) == LOOKUP + done(1), "changed site request accepted")
    require(not run(worker, site_request(1, (flags ^ MISSES) | FLUSH, BOOT)), "site without misses")
    too_many = BOOT + [(0, "1")] * 1022
    require(not run(worker, site_request(1, flags | FLUSH, too_many)), "site relaxed count limit")
    output = run(worker, site_request(1, flags | INSPECTOR | FLUSH, BOOT) + REPLY)
    empty = DOM + kinds() + mask(0) + clues() + bytes([0, 0xfc]) + bytes(8) + bytes([0xfb])
    require(output == LOOKUP + done(1, data=empty + bytes(5) + bytes([0xfa])), "site inspector")


def check_capacity(worker, misses=False, site=False):
    flat = (b'[[[1,0,"html",[],""],[2,1,"head",[],""],[3,1,"body",[],""],'
            b'[4,3,"#text",[],"!"]],[],[],null,false,null,null,0]')
    for timing, boundaries in ((0, (0, 9, 28, 29, 37, 38, 46, 47)), (TIMING, (38, 85, 86, 94, 95, 103, 104))):
        extra = RECEIVER | MISSES if misses else 0
        if misses:
            boundaries = (105, 106, 114, 115) if timing else (48, 49, 57, 58)
        if site:
            boundaries = (120, 121) if timing else (63, 64)
        for free in boundaries:
            size = (512 << 10) - 13 - len(flat) + 1 - free
            steps = BOOT + [(0, f'document.body.textContent="x".repeat({size})')]
            encode = site_request if site else request
            output = run(worker, encode(1, FLAGS | CLUES | extra | timing | FLUSH, steps) + REPLY)
            data = flat.replace(b"!", b"x" * size) + (kinds() if free >= 29 else b"")
            trailer = mask(0) if free >= (95 if timing else 38) else b""
            if free >= (104 if timing else 47):
                trailer += clues()
            if misses and free >= (106 if timing else 49):
                trailer += bytes([0, 0xfc])
            if misses and free >= (115 if timing else 58):
                trailer += bytes(8) + bytes([0xfb])
            if site and free >= (121 if timing else 64):
                trailer += bytes(5) + bytes([0xfa])
            if timing and free >= 86:
                expect_timed(output, LOOKUP, (1, 1, 2, 1, 0, 0, 1), data=data, trailer=trailer)
            else:
                require(output == LOOKUP + done(1, data=data + trailer), "Web API trailer priority")


def check(worker):
    with Path(worker).open("rb") as source, mmap.mmap(source.fileno(), 0, access=mmap.ACCESS_READ) as image:
        require(image.find(b"OBV1:REFGLOBALS1") % 16 == 0, "missing aligned Web API capability")
        require(image.find(b"OBV1:APICLUES001") % 16 == 0, "missing aligned API clues capability")
        if image.find(b"OBV1:LATEKINDS01") % 16 == 0:
            check_late(worker)
            check_late_rejections(worker)
        if image.find(b"OBV1:LATETHROW02") % 16 == 0:
            check_late_thrown(worker, quota_details=True)
        elif image.find(b"OBV1:LATETHROW01") % 16 == 0:
            check_late_thrown(worker)
        if image.find(b"OBV1:RECEIVER001") % 16 == 0:
            check_receiver(worker)
        if image.find(b"OBV1:APIMISS0001") % 16 == 0:
            check_misses(worker)
            check_capacity(worker, misses=True)
        if image.find(b"OBV1:PROTOSITE01") % 16 == 0:
            check_site(worker)
            check_observed_read(worker)
            check_capacity(worker, misses=True, site=True)
            if image.find(b"OBV1:PROTOREAD01") % 16 == 0:
                check_read_detail(worker)
                if image.find(b"OBV1:PROTOFILT01") % 16 == 0:
                    check_filter_detail(worker)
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
