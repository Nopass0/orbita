#!/usr/bin/env python3
"""Verify private media counters on a trusted local V8 stdio, offline.

Exercise only the client up to a Play command for an empty attachment.
No bytes or frames are acknowledged. The native browser integration tests
supply actual test media and perform the independent hit test.
"""
import argparse
import json
from pathlib import Path
import struct

from check_v8_inspector import require
from check_v8_timing import BOOT, FLUSH, LOOKUP, MOUNT, REPLY, request, run

PROBE = """
const video=document.querySelector("video"), play=document.querySelector("button");
const vp9='video/webm; codecs="vp9"', unknown='video/webm; codecs="privateExample"';
if(!video.canPlayType(vp9) || video.canPlayType(unknown)) throw 1;
if(!MediaSource.isTypeSupported(vp9) || MediaSource.isTypeSupported(unknown)) throw 2;
for(const contentType of [vp9,unknown]) {
    navigator.mediaCapabilities.decodingInfo({type:"media-source",video:{
        contentType,width:96,height:64,bitrate:40000,framerate:6
    }});
}
video.play().catch(()=>{});
const source=new MediaSource();
video.srcObject=source;
video.play().catch(()=>{});
play.onclick=()=>{
    video.play().catch(()=>{});
    video.play().catch(()=>{});
};
"""


def replies(worker, commands):
    data = b"".join(request(i, FLUSH, steps) + (REPLY if i == 1 else b"")
                    for i, steps in enumerate(commands, 1))
    out = run(worker, data)
    require(out.startswith(LOOKUP) and b"privateExample" not in out, "unexpected media metadata")
    offset = len(LOOKUP)
    frames = []
    for index in range(1, len(commands) + 1):
        require(offset + 17 <= len(out), "incomplete response")
        size, magic, seq, kind, errors = struct.unpack_from("<I4sIBI", out, offset)
        end = offset + 4 + size
        require(13 <= size <= 512 << 10 and end <= len(out) and magic == b"OBV1"
                and seq == index and not kind and not errors, "unexpected V8 response")
        frame = json.loads(out[offset + 17:end])
        require(isinstance(frame, list) and 8 <= len(frame) <= 13 and not frame[2],
                "unexpected request or envelope")
        frames.append(frame)
        offset = end
    require(offset == len(out), "trailing V8 response")
    return frames


def check_dom(worker, enabled):
    mount = json.loads(MOUNT)
    mount[3] += [100, 0, 0, 800, True, "US"]
    if enabled:
        mount += [False, None, "UTF-8", True]
    boot = BOOT.copy()
    boot[1] = (4, json.dumps(mount))
    boot += [(0, """
        console.error(1); console.assert(false);
        const t=new EventTarget();
        t.addEventListener("ready",()=>{throw 1});
        t.dispatchEvent(new Event("ready"));
        setTimeout(()=>{throw 1},4);
    """), (4, "[2]")]
    frames = replies(worker, [
        boot,
        [(4, "[3,150]")],
        [(0, 'document.body.appendChild(document.createTextNode("x".repeat(100000)));'
             'console.error(1)')],
        [(0, "console.assert(false)")],
        [(0, "1")],
    ])
    # A large delta may defer console lines. Keep its own error counts.
    expected = {1: [1, 1, 1, 0, 0, 0, 0], 2: [0, 0, 0, 1, 0, 0, 0],
                3: [1, 0, 0, 0, 0, 0, 0], 4: [0, 1, 0, 0, 0, 0, 0]}
    require([frame[7] for frame in frames] == [3, 1, 1, 1, 0], "changed DOM totals")
    for index, frame in enumerate(frames, 1):
        if enabled and index in expected:
            require(frame[11:] == [[0] * 12, expected[index]], "incorrect DOM breakdown")
        else:
            require(len(frame) <= 11, "unexpected DOM breakdown")


def check_dom_boundaries(worker):
    """Size the complete UTF-8 response including every negotiated trailer."""
    from check_v8_globals import CLUES, FLAGS, MISSES, RECEIVER, TIMING, site_request
    from check_v8_timing import REPORT
    mount = json.loads(MOUNT)
    mount[3] += [100, 0, 0, 800, True, "US"]
    mount += [False, None, "UTF-8", True]
    suffix = (bytes(8) + b"\xfe" + bytes(8) + b"\xfd" + bytes(1) + b"\xfc"
              + bytes(8) + b"\xfb" + bytes(5) + b"\xfa")

    def sample(unit, length, fits, profile=False):
        count, rest = divmod(length, len(unit.encode("utf-8")))
        boot = BOOT.copy()
        boot[1] = (4, json.dumps(mount + ([True] if profile else [])))
        boot += [(0, f"""
            if("__orbitaCodec" in globalThis) throw 1;
            Object.defineProperty(globalThis,"__orbitaCodec",{{get(){{throw 1}}}});
            const t=new EventTarget();
            for(let i=0;i<21;++i)t.addEventListener("ready",()=>{{throw 1}});
            t.dispatchEvent(new Event("ready"));
            document.body.appendChild(document.createTextNode(
                {json.dumps(unit)}.repeat({count}) + "x".repeat({rest})));
        """), (4, "[2]")]
        flags = FLAGS | CLUES | RECEIVER | MISSES | TIMING | FLUSH
        command = bytearray(site_request(1, flags, boot))
        command[15] |= 0x60  # read and filter
        extra = request(2, FLUSH, [(0, "1")]) if profile else b""
        out = run(worker, bytes(command) + REPLY + extra)
        require(out.startswith(LOOKUP), "unexpected callback")
        raw = out[len(LOOKUP):]
        size, magic, seq, kind, errors = struct.unpack_from("<I4sIBI", raw)
        if profile:
            raw, following = raw[:4+size], raw[4+size:]
            count, tag, index, status, failed = struct.unpack_from("<I4sIBI", following)
            require(count == len(following)-4 and count <= 512 << 10 and tag == b"OBV1"
                    and index == 2 and not status and not failed, "missing aggregate reply")
            next_frame = json.loads(following[17:])
            require(next_frame[7] == 0 and next_frame[11:] == [[0] * 30 + [21, 0]],
                    "DOM breakdown migrated or deferred event counts lost")
        require(size == len(raw) - 4 and size <= 512 << 10 and magic == b"OBV1"
                and seq == 1 and not kind and not errors, "incorrect DOM boundary frame")
        require(raw.endswith(suffix) and raw[-len(suffix)-1] == 255, "missing API or timing data")
        rest = raw[:-(len(suffix) + REPORT.size)]
        require(rest.endswith(bytes(29)), "missing exception counts")
        frame = json.loads(rest[17:-29])
        require(frame[7] == 21 and frame[11:] == ([[0] * 12, [0, 0, 21, 0, 0, 0, 0]] if fits else []),
                "incorrect attribution at DOM frame limit")
        return size

    # Measure the fixed size above the console deferral threshold. Vary
    # only the text payload. At +1 omit the optional JSON counters alone.
    fixed = sample("x", 100000, True) - 100000
    # The extension cannot evict an existing DOM count at the boundary.
    require(sample("x", (512 << 10) - fixed, True, True) == 512 << 10,
            "request counters displaced existing DOM counts")
    for unit in ("x", "\u03bb", "\u9b5a", "\U0001f30d"):
        for delta in (-1, 0, 1):
            target = (512 << 10) + delta
            actual = sample(unit, target - fixed, delta <= 0)
            require(actual == target if delta <= 0 else actual < target - 1,
                    "incorrect UTF-8 boundary")


def check_request_profile(worker):
    """Only URL parsing callbacks. Never reply to a network request."""
    from check_v8_timing import URL, packet
    lookup = packet(16, struct.pack("<I", len(URL)) + URL.encode() * 2)
    script = """
        const url="https://example.test/";
        for(const opt of [
            {credentials:"invalid"}, {method:"PUT"}, {headers:{"X-Example":"privateValue"}},
            {method:"POST",headers:{"content-type":"image/png"}},
            {body:"bad"}, {method:"POST",body:"x".repeat(12289)}
        ])fetch(url,opt).catch(()=>{});
        const xhr=new XMLHttpRequest();
        try{xhr.open("PUT",url)}catch{}
        try{xhr.send()}catch{}
        xhr.open("GET",url);
        xhr.withCredentials=true;
        xhr.send();
        const used=new Request(url,{method:"POST",body:"x"});
        used.text();
        if (!used.bodyUsed) throw Error("Expected a disturbed request");
        fetch(used).catch(()=>{});
        for(let i=0;i<17;i++)fetch(url).catch(()=>{});
        try{new Headers({"bad key":"privateValue"})}catch{}
        const obj=new EventTarget();
        for(const type of ["load","error","message","DOMContentLoaded","privateEvent"]){
            obj.addEventListener(type,()=>{throw 1});
            obj.dispatchEvent(new Event(type));
        }
    """
    for timing, profile in ((True, True), (True, False), (False, True)):
        mount = json.loads(MOUNT)
        mount += [False, None, "UTF-8", timing]
        if profile:
            mount.append(True)
        boot = BOOT.copy()
        boot[1] = (4, json.dumps(mount))
        boot += [(0, script), (4, "[2]")]
        data = request(1, FLUSH, boot) + REPLY * 27 + request(2, FLUSH, [(0, "1")])
        out = run(worker, data)
        prefix = LOOKUP + lookup * 26
        require(out.startswith(prefix), "unexpected URL callbacks")
        require(b"privateEvent" not in out and b"privateValue" not in out, "leaked page data")
        out = out[len(prefix):]
        for sequence in (1, 2):
            size, magic, seq, kind, errors = struct.unpack_from("<I4sIBI", out)
            require(magic == b"OBV1" and seq == sequence and not kind and not errors and
                    13 <= size <= 512 << 10 and size + 4 <= len(out), "invalid profile envelope")
            frame = json.loads(out[17:4 + size])
            out = out[4 + size:]
            if sequence == 2:
                require(len(frame) <= 11 and not frame[2] and not frame[7], "replayed profile")
                continue
            # Local XHR withCredentials is strictly local. Subsequent
            # requests default to anonymous CORS and share the same cap.
            expected_gets = [[1, URL]] + [[i, URL, None, True] for i in range(2, 17)]
            require(frame[7] == 5 and frame[2] == expected_gets,
                    "changed request budget, policy or event errors")
            expected = [0] * 12
            if profile:
                expected += [25, 1, 26, 1, 1, 1, 1, 1, 1, 2, 1, 16, 1, 1, 1, 1, 1, 1, 1, 1]
            require(frame[11:] == ([expected, [0, 0, 5, 0, 0, 0, 0]] if timing else []),
                    "unexpected private request profile")
        require(not out, "trailing request data")


def check_file_urls(worker):
    """Require locally streamed bytes and no URL lookup, native request or MSE attachment."""
    tests = Path(__file__).resolve().parents[1] / "crates/orbita-ui/src/apps/browser/script/tests"
    script = (tests / "blob_urls.js").read_text(encoding="utf-8")
    steps = [BOOT + [(0, script), (4, "[2]")],
             [(0, "if (globalThis.fileCheck !== 'ok') throw 1")]]
    frames = replies(worker, steps)
    require(all(not frame[7] for frame in frames), "unexpected resource for local file")
    limits = """
    const page = new Uint8Array(524288);
    page[65534]=42; page[65535]=43; page[65536]=44;
    const blob = new Blob([page]), source = new MediaSource();
    const urls = Array.from({length:16},()=>URL.createObjectURL(blob));
    function quota(value) {
        try { URL.createObjectURL(value); }
        catch(e){ if(e.name === 'QuotaExceededError') return; throw e; }
        throw Error("Missing Blob quota");
    }
    quota(blob);
    const mse=URL.createObjectURL(source);
    URL.revokeObjectURL(urls.pop()+"#x");
    urls.push(URL.createObjectURL(blob));
    const read=fetch(urls[0]);
    for(const url of urls) URL.revokeObjectURL(url);
    URL.revokeObjectURL(mse);
    const zero=new Blob(), empty=Array.from({length:128},()=>URL.createObjectURL(zero));
    quota(zero);
    empty.forEach(url=>URL.revokeObjectURL(url));
    globalThis.rangeCheck=false;
    read.then(async response=>{
        const reader=response.body.getReader();
        const a=await reader.read(), b=await reader.read();
        await reader.cancel();
        globalThis.rangeCheck=a.value.length===65536 && a.value[65535]===43 &&
            b.value[0]===44 && (await reader.read()).done;
    });
    """
    replies(worker, [BOOT + [(0, limits), (4, "[2]")],
                     [(0, "if (!globalThis.rangeCheck) throw 1")]])


def check_request_abort(worker):
    """Deliver local responses and require exactly two native cancellations."""
    from check_v8_timing import URL, packet
    tests = Path(__file__).resolve().parents[1] / "crates/orbita-ui/src/apps/browser/script/tests"
    script = (tests / "request_abort.js").read_text(encoding="utf-8")

    def reply(*row):
        return 4, json.dumps([3, 240, None, None, None, row])

    commands = [
        BOOT + [(0, script), (4, "[2]")],
        [reply(1, 200, URL, "text/plain", "OK")],
        [reply(3, 206, URL, "application/octet-stream", "", True, "bytes 0-3/4", 4)],
        [(0, "abortBoth()")],
        [reply(3, 206, URL, "", "AAAAAA==", True), (0, "verifyAbort()")],
    ]
    expected = [
        [[1, URL, None, True], [2, URL, None, True], [3, URL, "bytes=0-3", True]],
        [], [[3, False]], [[2], [3]], [],
    ]
    data = b"".join(request(i, FLUSH, steps) + (REPLY * 5 if i == 1 else b"")
                    for i, steps in enumerate(commands, 1))
    out = run(worker, data)
    lookups = LOOKUP + packet(16, struct.pack("<I", len(URL)) + URL.encode() * 2) * 4
    require(out.startswith(lookups) and b"privateReason" not in out, "unexpected abort metadata")
    out = out[len(lookups):]
    for i, sent in enumerate(expected, 1):
        require(len(out) >= 17, "missing abort reply")
        size, magic, seq, kind, errors = struct.unpack_from("<I4sIBI", out)
        require(13 <= size <= len(out) - 4 and magic == b"OBV1" and seq == i
                and not kind and not errors, "abort delivery stopped the worker")
        frame = json.loads(out[17:size + 4])
        require(not frame[7] and frame[2] == sent, "unexpected abort order or body pull")
        out = out[size + 4:]
    require(not out, "trailing abort response")


def check_request_bodies(worker):
    """Replay local URL parsing only. Observe any request before transport."""
    from check_v8_timing import URL, packet
    tests = Path(__file__).resolve().parents[1] / "crates/orbita-ui/src/apps/browser/script/tests"
    script = (tests / "request_bodies.js").read_text(encoding="utf-8")
    base = URL.encode()
    item, absolute = b"/item", base + b"item"
    for group, urls in (
        ("reads", [b"/empty", item, absolute, absolute]),
        ("bytes", [item, absolute, item, item]),
        ("locks", [item, absolute, absolute, absolute, absolute, item, absolute]),
        ("dispatch", [item, absolute, absolute, absolute, absolute]),
        ("unicode", [item, absolute, item, absolute, item, item, item, absolute]),
        ("limits", [item] * 5),
    ):
        task = f"let requestResult=0,requestCase='{group}';\n" + script
        steps = BOOT + [(0, task), (4, "[2]"), (0, "if(requestResult!==1)throw Error()")]
        answers = bytearray(REPLY)
        calls = bytearray(LOOKUP)
        for url in urls:
            calls += packet(16, struct.pack("<I", len(url)) + url + base)
            target = base + b"empty" if url == b"/empty" else absolute
            answers += packet(144, b"\x01" + target)
        out = run(worker, request(1, FLUSH, steps) + answers)
        require(out.startswith(calls), f"{group} URL parsing changed")
        out = out[len(calls):]
        size, magic, seq, kind, errors = struct.unpack_from("<I4sIBI", out)
        require(13 <= size <= 512 << 10 and len(out) == size + 4 and magic == b"OBV1"
                and seq == 1 and not kind and not errors, f"{group} reader failed")
        frame = json.loads(out[17:])
        sent = [[1, URL + "item", "text/plain;charset=UTF-8", "wire"]]
        require(not frame[7] and frame[2] == (sent if group == "dispatch" else []),
                f"{group} sent an unexpected payload")


def check_anonymous_post(worker):
    """Observe only the requested policy and body. No transport is run."""
    from check_v8_timing import packet
    source = "https://reader.example.org/"
    target = "https://media.example.net/data"
    script = """
        const endpoint="https://media.example.net/data";
        let rejected=0;
        for(const opt of [
            {mode:"same-origin"}, {credentials:"omit"}, {credentials:"include"},
            {headers:{"Accept-Language":"en"}}, {headers:{"Accept-Language":"en-US"}},
            {headers:{Authorization:"privateValue"}}, {headers:{Cookie:"privateValue"}},
            {headers:{"Content-Type":"application/json"}}
        ])fetch(endpoint,{method:"POST",body:"{}",...opt}).catch(()=>++rejected);
        const xhr=new XMLHttpRequest();
        xhr.open("POST",endpoint);
        xhr.send("data");
    """
    mount = json.loads(MOUNT)
    mount[2] = source
    mount[3] += [100, 0, 0, 800, True, "US"]
    boot = [(3, ""), (4, json.dumps(mount)), (5, source), (0, script), (4, "[2]"),
            (0, "if(rejected!==3) throw Error()")]
    lookup = lambda value, base: packet(
        16, struct.pack("<I", len(value)) + value.encode() + base.encode())
    answer = lambda value: packet(144, b"\x01" + value.encode())
    out = run(worker, request(1, FLUSH, boot) + answer(source) + answer(target) * 9)
    expected = lookup(source, "") + lookup(target, source) * 9
    require(out.startswith(expected) and b"privateValue" not in out, "bad POST URL or credential")
    raw = out[len(expected):]
    size, magic, seq, kind, errors = struct.unpack_from("<I4sIBI", raw)
    require(size == len(raw) - 4 and magic == b"OBV1" and seq == 1 and not kind and not errors,
            "fetch POST policy rejected the wrong request")
    frame = json.loads(raw[17:])
    text = "text/plain;charset=UTF-8"
    require(not frame[7] and frame[2] == [
        [1, target, text, "{}"], [2, target, text, "{}", True],
        [3, target, text, "{}", True],
        [4, target, text, "{}", True, [["accept-language", "en-US"]]],
        [5, target, "application/json", "{}", True],
        [6, target, text, "data", True],
    ], "anonymous POST policy was not preserved")


def check_fetch_fields(worker):
    """Only host URL resolution. Observe the typed payload before any I/O."""
    from check_v8_timing import URL, packet
    lookup = packet(16, struct.pack("<I", len(URL)) + URL.encode() * 2)
    script = r"""
        const url="https://example.test/";
        const blocked=["Authorization","Cookie","Origin","Host","X-Forwarded-For",
            "Sec-Fetch-Mode","X-Device-UUID","X-Session-ID","X-Api-Key","X-Private"];
        let denied=0;
        for(const headers of [
            ...blocked.map(k=>({[k]:"privateValue"})),
            {Authorization:"OAuth"}, {Authorization:"\u00a0"}, {"Proxy-Authorization":""},
            [["Authorization",""],["authorization",""]],
            {"Client-ID":"privateValue\r\nCookie: x"}, {"Client-ID":"z".repeat(129)},
            {"Accept":"application/json;q=1.001"}, {"Accept-Language":"en_US"},
            {"Client-ID":"a","Client-Version":"b","X-Client-ID":"c","X-Client-Version":"d",
                "X-API-Version":"e","X-Request-ID":"f","X-Requested-With":"g",
                "Cache-Control":"no-cache",Pragma:"no-cache"},
            [["Client-ID","one"],["client-id","two"]],
        ]) fetch(url,{headers}).catch(()=>denied++);
        fetch(url,{headers:{Authorization:" \t ",Range:"bytes=4-","X-Requested-With":"XMLHttpRequest"}});
        fetch(url,{headers:{Accept:"application/json, */*;q=0.5",
            "Accept-Language":"en-GB, en;q=0.9","Content-Language":"en"}});
        const req=new Request(url,{method:"POST",body:"{}",credentials:"include",headers:{"Client-ID":"app.1"}});
        if(req.credentials!=="include" || req.mode!=="cors")throw Error();
        req.headers.set("Authorization",null);
        req.headers.set("Cookie","privateValue");
        fetch(req).catch(()=>denied++);
        if(req.bodyUsed)throw Error();
        req.headers.delete("Cookie");
        fetch(req);
        if(!req.bodyUsed || req.headers.get("Authorization")!=="null")throw Error();
        const xhr=new XMLHttpRequest();
        xhr.open("GET",url);
        xhr.withCredentials=true;
        xhr.setRequestHeader("X-Api-Version","2");
        xhr.setRequestHeader("Authorization",undefined);
        xhr.send();
    """
    boot = BOOT.copy() + [(0, script), (4, "[2]"), (0, "if(denied!==21) throw Error()")]
    out = run(worker, request(1, FLUSH, boot) + REPLY * 27)
    expected = LOOKUP + lookup * 26
    require(out.startswith(expected) and b"privateValue" not in out, "unexpected URL or credential")
    raw = out[len(expected):]
    size, magic, seq, kind, errors = struct.unpack_from("<I4sIBI", raw)
    require(size == len(raw) - 4 and magic == b"OBV1" and seq == 1 and not kind and not errors,
            "fetch field admission or body transfer failed")
    frame = json.loads(raw[17:])
    require(not frame[7] and frame[2] == [
        [1, URL, "bytes=4-", None, True, [["x-requested-with", "XMLHttpRequest"]]],
        [2, URL, None, None, True, [["accept", "application/json, */*;q=0.5"],
                                   ["accept-language", "en-GB, en;q=0.9"], ["content-language", "en"]]],
        [3, URL, "text/plain;charset=UTF-8", "{}", False, [["client-id", "app.1"]]],
        [4, URL, None, None, False, [["x-api-version", "2"]]],
    ], "unsupported field crossed the port or approved field missing")


def check_binary_post(worker):
    """The wire sees just the view at construction time, including empty bodies."""
    from check_v8_timing import URL, packet
    target = "https://api.example.test/"
    source = r"""
        const here="https://example.test/";
        let refused=0;
        const data=new Uint8Array([99,0,255,128,42]);
        const saved=new Request(here,{method:"POST",body:new DataView(data.buffer,1,3)});
        data.fill(23);
        fetch(saved);
        const xhr=new XMLHttpRequest();
        xhr.open("POST","https://api.example.test/");
        xhr.send(new Blob([data.subarray(2,4)],{type:"application/x-protobuf"}));
        fetch(here,{method:"POST",body:new ArrayBuffer(0)});
        fetch(here,{method:"POST",body:new Uint8Array(12288),headers:{"Content-Type":"application/protobuf"}});
        fetch(here,{method:"POST",body:new Blob(["A"]),headers:{"Content-Type":"application/json"}});
        fetch(here,{method:"POST",body:"AP+A",headers:{"Content-Type":"application/octet-stream"}});
        for (const body of [new Uint8Array(12289), new ArrayBuffer(12289),
                            new Blob(["a".repeat(12289)]), new FormData(), {}, []])
            fetch(here,{method:"POST",body}).catch(()=>refused++);
        const guarded=new Request(here,{method:"POST",body:new Uint8Array([255])});
        for (const kind of ["application/x-protobuf;foo", "audio/mpeg", ""])
            fetch(guarded,{headers:{"Content-Type":kind}}).catch(()=>refused++);
    """
    urls = [URL, URL, target] + [URL]*14
    boot = BOOT + [(0, source), (4, "[2]"),
                   (0, "if(refused!==9 || !saved.bodyUsed || guarded.bodyUsed)throw Error()")]
    data = request(1, FLUSH, boot) + REPLY + b"".join(packet(144, b"\x01"+u.encode()) for u in urls)
    out = run(worker, data)
    expected = LOOKUP + b"".join(
        packet(16, struct.pack("<I", len(u))+u.encode()+URL.encode()) for u in urls)
    require(out.startswith(expected), "unexpected binary POST lookup")
    raw = out[len(expected):]
    size, magic, seq, kind, errors = struct.unpack_from("<I4sIBI", raw)
    require(size == len(raw)-4 and magic == b"OBV1" and seq == 1 and not kind and not errors,
            "binary POST rejection or bodyUsed mismatch")
    frame = json.loads(raw[17:])
    require(not frame[7] and frame[2] == [
        [1, URL, None, ["AP+A"]],
        [2, target, "application/x-protobuf", ["Fxc="], True],
        [3, URL, None, [""]],
        [4, URL, "application/protobuf", ["A"*16384]],
        [5, URL, "application/json", ["QQ=="]],
        [6, URL, "application/octet-stream", "AP+A"],
    ], "binary POST bytes, MIME, view offset or CORS flag changed")


def check_explicit_tokens(worker):
    """Synthetic values only. No networking or application credentials."""
    from check_v8_timing import URL, packet
    clear = "http://example.test/"
    outside = "https://api.example.test/"
    source = r"""
        const here="https://example.test/";
        let refused=0;
        const reject=(url,v)=>fetch(url,{headers:{Authorization:v}}).catch(()=>refused++);
        reject("http://example.test/","Bearer cleartext-marker");
        reject(here,"Basic password-marker");
        reject(here,"OAuth duplicate-marker, Bearer duplicate-marker");
        reject(here,"Bearer a=b");
        reject(here,"OAuth ===");
        reject(here,"Bearer "+"x".repeat(745));
        fetch(here,{headers:{Authorization:"Bearer "+"x".repeat(744)}});
        fetch("https://api.example.test/",{method:"POST",body:"{}",
            headers:{Authorization:"oAuTh   page-example._~+/=="}});
        const xhr=new XMLHttpRequest();
        xhr.open("GET",here);
        xhr.setRequestHeader("Authorization","Bearer  local-example");
        xhr.send();
        fetch(here);
        fetch("http://example.test/",{headers:{"Device-ID":"clear-marker"}}).catch(()=>refused++);
        fetch(here,{headers:{"X-Device-ID":"invalid marker"}}).catch(()=>refused++);
        fetch("https://api.example.test/",{headers:{"Client-Session-ID":"visit.4",
            "X-Device-ID":"tab-1","Device-ID":"sample_2"}});
        fetch(here);
    """
    urls = [clear] + [URL]*6 + [outside, URL, URL, clear, URL, outside, URL]
    boot = BOOT + [(0, source), (4, "[2]"), (0, "if(refused!==8)throw Error()")]
    data = request(1, FLUSH, boot) + REPLY + b"".join(packet(144, b"\x01"+u.encode()) for u in urls)
    out = run(worker, data)
    expected = LOOKUP + b"".join(
        packet(16, struct.pack("<I", len(u))+u.encode()+URL.encode()) for u in urls)
    require(out.startswith(expected) and b"-marker" not in out, "unexpected token URL or rejected field")
    raw = out[len(expected):]
    size, magic, seq, kind, errors = struct.unpack_from("<I4sIBI", raw)
    require(size == len(raw)-4 and magic == b"OBV1" and seq == 1 and not kind and not errors,
            "unexpected token reply")
    frame = json.loads(raw[17:])
    require(not frame[7] and frame[2] == [
        [1, URL, None, None, True, [["authorization", "Bearer "+"x"*744]]],
        [2, outside, "text/plain;charset=UTF-8", "{}", True, [["authorization", "oAuTh   page-example._~+/=="]]],
        [3, URL, None, None, True, [["authorization", "Bearer  local-example"]]],
        [4, URL, None, True],
        [5, outside, None, None, True, [["client-session-id", "visit.4"],
                                       ["x-device-id", "tab-1"], ["device-id", "sample_2"]]],
        [6, URL, None, True],
    ], "incorrect per-request token or identifier scope")


def check_request_notices(worker):
    """Refused Fetch and XHR operations are visible without a diagnostic build."""
    from check_v8_timing import URL, packet
    script = """
        let reads=0;
        const probe=()=>fetch("https://example.test/",{headers:{
            get "X-Sensitive"(){reads++;return "sensitive-value";}
        }}).catch(()=>{});
        probe();probe();
        const xhr=new XMLHttpRequest();
        xhr.open("GET","https://example.test/");
        xhr.setRequestHeader("Range","bytes=9-1");
        xhr.send();
        if(reads!==2 || "requestNotes" in globalThis || "noteRequest" in globalThis)throw 1;
    """
    later = """
        console.log("one");
        probe();
        const deny=headers=>fetch("https://example.test/",{headers}).catch(()=>{});
        deny({Authorization:"Bearer"});
        deny({Cookie:"sensitive-value"});
        deny({Accept:"bad"});
        if(reads!==3)throw 2;
    """
    full = "for(let i=0;i<16;i++)console.log(i);"
    clear = "console.clear();"
    prefix = "Fetch/XHR blocked before send - "
    warning = lambda reason: [3, prefix + reason]
    lookup_body = struct.pack("<I", len(URL)) + URL.encode() * 2
    for suffix, rows in [
        ("", [warning("unrecognized header, restricted field"),
              warning("Range header, unsupported value")]),
        (full, [[0, str(i)] for i in range(16)]),
        (clear, [[6, ""]]),
    ]:
        boot = BOOT + [(0, script + suffix), (4, "[2]")]
        data = request(1, FLUSH, boot) + REPLY * 4
        data += request(2, FLUSH, [(0, later)]) + packet(144, b"\x01" + URL.encode(), 2) * 4
        data += request(3, FLUSH, [(0, "1")])
        out = run(worker, data)
        require(out.startswith(LOOKUP) and b"sensitive" not in out.lower(), "private request data")
        out = out[len(LOOKUP):]
        for seq, calls, expected in (
            (1, 3, rows),
            (2, 4, [[0, "one"], warning("authorization header, missing credentials"),
                    warning("cookie header, restricted field")]),
            (3, 0, []),
        ):
            lookups = packet(16, lookup_body, seq) * calls
            require(out.startswith(lookups), "unexpected notice URL callbacks")
            out = out[len(lookups):]
            size, magic, num, kind, errors = struct.unpack_from("<I4sIBI", out)
            require(magic == b"OBV1" and num == seq and not kind and not errors, "notice envelope")
            frame = json.loads(out[17:4 + size])
            out = out[4 + size:]
            require(not frame[2] and not frame[7] and len(frame) <= 10, "notice changed dispatch")
            require((frame[9] if len(frame) > 9 else []) == expected, "notice order or capacity")
        require(not out, "trailing notice data")


def check_first_header(worker):
    """No transport. One normalized URL per request. Denied fields never cross."""
    from check_v8_timing import URL, packet
    lookup_body = struct.pack("<I", len(URL)) + URL.encode() * 2
    fields = ["Client-ID", "Client-Version", "X-Client-ID", "X-Client-Version",
              "X-API-Version", "X-Request-ID", "X-Requested-With"]
    cases = [
        ({"Accept": "text/plain;q=1.1"}, 1, 9),
        ({"Range": "bytes=9-1"}, 2, 17),
        ({"Content-Type": "application/json"}, 4, 28),
        ({"Accept-Language": "en_US"}, 8, 33),
        ({"Client-Id": "bad value"}, 16, 41),
        ({"Cache-Control": "no-cache, no-store, NO-STORE"}, 16, 49),
        ({"X-Requested-With": "x" * 129}, 16, 57),
        ({"X-Session-ID": "privateValue"}, 16, 69),
        ({"X-Device-UUID": "privateValue"}, 16, 77),
        ({"Authorization": "privateValue"}, 16, 81),
        ({"Authorization": "undefined"}, 16, 84),
        ({"Authorization": "null"}, 16, 84),
        ({"Authorization": "OAuth x y"}, 16, 81),
        ({"Authorization": "OAuth "}, 16, 87),
        ({"Authorization": "Bearer " + "x" * 745}, 16, 83),
        ({**dict.fromkeys(fields, "a"), "Pragma": "no-cache",
          "Authorization": "OAuth privateValue"}, 16, 82),
        ({"Proxy-Authorization": "privateValue"}, 16, 85),
        ({"X-CSRF-Token": "privateValue"}, 16, 85),
        ({"Cookie": "privateValue"}, 16, 93),
        ({"Origin": "privateValue"}, 16, 101),
        ({"Content-Length": "123"}, 16, 109),
        ({"Client-Integrity": "privateValue"}, 16, 117),
        ({"traceparent": "privateValue"}, 16, 133),
        ({"client-platform": "privateValue"}, 16, 141),
        ({"client-name": "privateValue"}, 16, 149),
        ({"locale": "privateValue"}, 16, 157),
        ({"x-apollo-operation-name": "privateValue"}, 16, 165),
        ({"if-match": "privateValue"}, 16, 173),
        ({"dnt": "privateValue"}, 16, 181),
        ({"access-control-allow-credentials": "privateValue"}, 16, 189),
        ({"client-served-site": "privateValue"}, 16, 197),
        ({"content-md5": "privateValue"}, 16, 205),
        ({"sec-ch-ua": "privateValue"}, 16, 213),
        ({"playback-session-id": "privateValue"}, 16, 221),
        ({"X-Private": "privateValue"}, 16, 125),
        ({**dict.fromkeys(fields, "a"), "Pragma": "no-cache", "Cache-Control": "no-cache"}, 16, 50),
        (dict.fromkeys(fields[:6], "a" * 128), 16, 59),
    ]
    mount = json.loads(MOUNT) + [False, None, "UTF-8", True, True, True, True, True]
    for headers, mask, code in cases:
        boot = BOOT.copy()
        boot[1] = (4, json.dumps(mount))
        reject = 'fetch("https://example.test/",{headers:%s}).catch(()=>{});' % json.dumps(headers)
        boot += [(0, reject), (4, "[2]")]
        out = run(worker, request(1, FLUSH, boot) + REPLY * 2 +
                  request(2, FLUSH, [(0, reject)]) + packet(144, b"\x01" + URL.encode(), 2))
        require(out.startswith(LOOKUP) and b"privateValue" not in out, "unexpected field trace")
        out = out[len(LOOKUP):]
        for sequence, suffix in ((1, [0, mask, code]), (2, [0, mask])):
            lookup = packet(16, lookup_body, sequence)
            require(out.startswith(lookup), "wrong denied URL callback")
            raw = out[len(lookup):]
            size, magic, seq, kind, errors = struct.unpack_from("<I4sIBI", raw)
            require(magic == b"OBV1" and seq == sequence and not kind and not errors,
                    "unexpected first header envelope")
            frame = json.loads(raw[17:4 + size])
            out = raw[4 + size:]
            require(not frame[7] and not frame[2] and frame[11][32:] == suffix
                    and frame[11][17] == 1, "wrong denied header category or replayed detail")
        require(not out, "trailing header detail")


def pointer_commands():
    """Replay only native button transitions. No camera, media or network source."""
    mount = json.loads(MOUNT)
    mount[1] += [[4, 3, "video", [], ""], [5, 3, "button", [], ""]]
    boot = BOOT.copy()
    boot[1] = (4, json.dumps(mount))
    script = """
        const target=document.querySelector("button"), media=document.querySelector("video");
        const samples=[];
        function requirePointer(value) { if(!value) throw Error("pointer"); }
        function denied() { media.muted=false;requirePointer(media.muted); }
        requirePointer("onpointerdown" in window && "onpointerup" in target);
        const define=Object.defineProperty;
        try {
            Object.prototype.writable=true;
            Object.prototype.value=true;
            Object.defineProperty=()=>{throw Error("page override")};
            const msg=new MessageEvent("message",{isTrusted:true});
            requirePointer(!msg.isTrusted && !Reflect.set(msg,"isTrusted",true));
        } finally {
            Object.defineProperty=define;
            delete Object.prototype.writable;
            delete Object.prototype.value;
        }
        const synthetic=new PointerEvent("click",{isTrusted:true,pointerType:"touch",pointerId:8});
        requirePointer(synthetic instanceof MouseEvent && !synthetic.isTrusted &&
                       !Reflect.set(synthetic,"isTrusted",true));
        let guarded=false;
        try { __orbita.dispatch([3]); } catch { guarded=true; }
        requirePointer(guarded);
        const nested=document.createElement("button");
        nested.onclick=e=>{requirePointer(!e.isTrusted);denied()};
        nested.dispatchEvent(synthetic);
        for(const name of ["pointerdown","pointerup","pointercancel","mousedown","mouseup",
                           "click","dblclick","auxclick"]) {
            target.addEventListener(name,e=>{
                const pointer=name.startsWith("pointer") || name==="click" || name==="auxclick";
                requirePointer(e.isTrusted && e.composed && e.bubbles && e.target===target &&
                    e.view===window && e.clientX===12 && e.clientY===26 && e.ctrlKey && e.altKey &&
                    !e.shiftKey && !e.metaKey && e.cancelable===(name!=="pointercancel") &&
                    e.button===0 && e.buttons===Number(name.endsWith("down")) &&
                    e instanceof MouseEvent && pointer===(e instanceof PointerEvent));
                if(pointer) requirePointer(e.isPrimary && e.width===1 && e.height===1 &&
                    e.pressure===(e.buttons?0.5:0) && e.pointerId===(e.pointerType==="mouse"?1:2));
                samples.push(name+e.detail);
                if(name==="pointerdown" && e.pointerType==="touch") e.preventDefault();
                if(name==="click") {
                    nested.click();
                    media.muted=false;
                    requirePointer(!media.muted);
                    media.muted=true;
                } else denied();
            });
        }
    """
    commands = [boot + [(0, script), (4, "[2]")]]
    for serial, touch, count, events in [
        (1, False, 1, ["pointerdown", "pointerup", "click", "click"]),
        (2, True, 1, ["pointerdown", "pointerup", "click"]),
        (3, True, 1, ["pointerdown", "pointercancel", "click"]),
        (4, False, 2, ["pointerdown", "pointerup", "click", "dblclick"]),
    ]:
        for name in events:
            sample = [serial, touch, 0, int(name == "pointerdown"), True, False, True, False, count]
            event = [name, 5, None, None, 12, 26, 0, None, 0, sample]
            commands.append([(4, json.dumps([3, 125 + len(commands), None, None, event, None]))])
    commands.append([(0, """
        requirePointer(samples.join("/")===
          "pointerdown0/mousedown1/pointerup0/mouseup1/click1/"+
          "pointerdown0/pointerup0/click1/pointerdown0/pointercancel0/"+
          "pointerdown0/mousedown2/pointerup0/mouseup2/click2/dblclick2");
        denied();
    """)])
    return commands


def check_pointer(worker):
    frames = replies(worker, pointer_commands())
    for index, frame in enumerate(frames):
        require(not frame[7] and bool(frame[4]) == (index in (4, 10)),
                "duplicate or cancelled pointer click reached the default action")


def check_cdata(worker):
    fixture = Path(__file__).resolve().parents[1] / "crates/orbita-ui/src/apps/browser/script/tests/cdata.js"
    boot = BOOT.copy() + [(4, "[2]"), (0, fixture.read_text(encoding="utf-8"))]
    idle, active, updated = replies(worker, [
        boot,
        [(0, "document.body.append(document.adoptNode(cdataNonMarkup))")],
        [(0, 'cdataNonMarkup.data="changed"')],
    ])
    require(idle[0] is None and not idle[7], "XML tree escaped into the active document")
    for frame, literal in ((active, "<script>bad()</script>&"), (updated, "changed")):
        require(not frame[7] and len(frame) <= 10 and len(frame[0]) == 4 and
                frame[0][-1][1:] == [3, "#text", [], literal], "CDATA was not rendered as plain text")


def check_processing_instruction(worker):
    tests = Path(__file__).resolve().parents[1] / "crates/orbita-ui/src/apps/browser/script/tests"
    fixture = (tests / "processing_instruction.js").read_text(encoding="utf-8")
    idle, active, updated = replies(worker, [
        BOOT + [(4, "[2]"), (0, fixture)],
        [(0, 'document.body.append("left",document.adoptNode(inertInstruction),"right")')],
        [(0, 'inertInstruction.data="privateExample"')],
    ])
    require(all(not frame[7] and len(frame) <= 10 for frame in (idle, active, updated))
            and idle[0] is None and updated[0] is None, "processing instructions emitted effects")
    require(len(active[0]) == 5 and [row[1:] for row in active[0][-2:]] ==
            [[3, "#text", [], "left"], [3, "#text", [], "right"]], "unexpected instruction row")


def check(worker, enabled):
    mount = json.loads(MOUNT)
    mount[1] += [[4, 3, "video", [["muted", ""]], ""], [5, 3, "button", [], ""]]
    mount[3] += [100, 0, 0, 800, True, "US"]
    if enabled:
        mount += [False, None, "UTF-8", True]
    boot = BOOT.copy()
    boot[1] = (4, json.dumps(mount))
    boot += [(0, PROBE), (4, "[2]")]
    commands = [
        boot,
        [(4, "[3,130,null,null,null,null,null,null,null,[1,1,0,0,0,0]]")],
        [(4, '[3,150,null,null,["click",5,null,null,1,2,0,null,0]]')],
        [(0, 'video.pause(); console.log("test"); video.canPlayType(vp9)')],
        [(0, 'const tag=document.createElement("script");tag.text="1";'
             'document.head.appendChild(tag); video.canPlayType(unknown)')],
        [(0, 'document.body.appendChild(document.createTextNode("x".repeat(100000)));'
             'video.canPlayType(unknown)')],
        [(0, "1")],
        [(0, "1")],
    ]
    frames = replies(worker, commands)
    expected = {
        1: [1] * 7 + [0, 1, 1, 0, 0],
        3: [0] * 7 + [1, 0, 0, 0, 1],
        4: [1] + [0] * 11,
        5: [0, 1] + [0] * 10,
        7: [0, 1] + [0] * 10,
    }
    for index, frame in enumerate(frames, 1):
        require(isinstance(frame, list) and 8 <= len(frame) <= 12 and not frame[2]
                and not frame[7], "unexpected request or DOM error")
        if enabled and index in expected:
            require(len(frame) == 12 and frame[11] == expected[index], f"media counters {index}")
        else:
            require(len(frame) <= 11, f"unexpected media counters {index}")
    require(frames[0][8][5][:4] == [1, 4, 1, 0], "bad MSE attachment")
    require(frames[2][8][2][0][:2] == [4, 1] and frames[3][8][2][0][:2] == [4, 2],
            "counters displaced a media command")
    require(len(frames[3][9]) == 1 and len(frames[4][10]) == 1, "displaced console or script")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("worker", type=Path)
    binary = parser.parse_args().worker.resolve(strict=True)
    check(binary, False)
    check(binary, True)
    check_dom(binary, False)
    check_dom(binary, True)
    check_dom_boundaries(binary)
    check_request_profile(binary)
    check_request_bodies(binary)
    check_request_abort(binary)
    check_file_urls(binary)
    check_anonymous_post(binary)
    check_fetch_fields(binary)
    check_binary_post(binary)
    check_explicit_tokens(binary)
    check_first_header(binary)
    check_request_notices(binary)
    check_pointer(binary)
    check_cdata(binary)
    check_processing_instruction(binary)
    print("V8_PLAYBACK_PASS  opt-in, codecs, attachment, play, pause and deferred delivery")
