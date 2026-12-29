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

    def sample(unit, length, fits):
        count, rest = divmod(length, len(unit.encode("utf-8")))
        boot = BOOT.copy()
        boot[1] = (4, json.dumps(mount))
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
        out = run(worker, bytes(command) + REPLY)
        require(out.startswith(LOOKUP), "unexpected callback")
        raw = out[len(LOOKUP):]
        size, magic, seq, kind, errors = struct.unpack_from("<I4sIBI", raw)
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
    for unit in ("x", "\u03bb", "\u9b5a", "\U0001f30d"):
        for delta in (-1, 0, 1):
            target = (512 << 10) + delta
            actual = sample(unit, target - fixed, delta <= 0)
            require(actual == target if delta <= 0 else actual < target - 1,
                    "incorrect UTF-8 boundary")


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
    print("V8_PLAYBACK_PASS  opt-in, codecs, attachment, play, pause and deferred delivery")
