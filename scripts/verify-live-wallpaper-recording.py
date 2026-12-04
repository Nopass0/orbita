#!/usr/bin/env python3
"""Match unobstructed QEMU capture pixels to distinct indexed live asset frames."""
import argparse
import json
from pathlib import Path
import runpy
import struct
import zlib


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", type=Path, help="recording output directory")
    parser.add_argument("asset", type=Path, help="the selected .owp file")
    parser.add_argument("--gui-smoke", required=True, type=Path)
    args = parser.parse_args()
    ppm = runpy.run_path(str(args.gui_smoke))["read_ppm"]
    output = args.output
    result = json.loads((output / "result.json").read_text())
    w, h = result["resolution"]
    data = args.asset.read_bytes()
    if not data.startswith(b"OWP1"):
        raise ValueError("not an OWP1 file")
    aw, ah, n, ms = struct.unpack_from("<HHHH", data, 4)
    palette = [data[p:p + 3] for p in range(12, 12 + 768, 3)]
    # Include the area previously behind Settings, so its continued presence
    # (or an overlay covering the wallpapers) cannot pass this proof.
    coords = [(x, y) for y in range(h * 13 // 100, h * 87 // 100, 23)
              for x in range(w * 24 // 100, w * 97 // 100, 31)]
    scale = max(w / aw, h / ah)
    # Cover-fit nearest source pixel at the physical pixel center.
    def axis(pixel, dest, source):
        return min(source - 1, max(0, int((pixel + 0.5 - dest * 0.5) / scale + source * 0.5)))
    asset_offsets = [axis(y, h, ah) * aw + axis(x, w, aw) for x, y in coords]
    capture_offsets = [(y * w + x) * 3 for x, y in coords]
    frame_refs = []
    pos = 12 + 768
    for _ in range(n):
        size, = struct.unpack_from("<I", data, pos)
        frame = zlib.decompress(data[pos + 4:pos + 4 + size])
        if len(frame) != aw * ah:
            raise AssertionError("wrong OWP frame size")
        pos += 4 + size
        frame_refs.append(tuple(palette[frame[i]] for i in asset_offsets))
    if pos != len(data):
        raise AssertionError("unexpected trailing OWP bytes")
    matches = []
    seen = set()
    for shot in result["screenshots"]:
        if shot["label"] != "wallpaper-motion":
            continue
        sw, sh, pixels = ppm(output / shot["name"])
        assert (sw, sh) == (w, h)
        sample = tuple(pixels[i:i + 3] for i in capture_offsets)
        if sample in seen:
            continue
        seen.add(sample)
        fit = [(sum(a == b for a, b in zip(sample, ref)), index)
               for index, ref in enumerate(frame_refs)]
        matched, index = max(fit)
        if matched >= 0.98 * len(sample):
            matches.append({"screenshot": shot["name"], "asset_frame": index,
                            "exact_sample_ratio": round(matched / len(sample), 5)})
    distinct = len({match["asset_frame"] for match in matches})
    if distinct < 3:
        raise AssertionError(f"found only {distinct} matching asset frames")
    report = {"asset": args.asset.name, "frame_duration_ms": ms,
              "unique_matched_frames": distinct, "pixel_samples_per_image": len(coords),
              "matches": matches}
    (output / "asset-match.json").write_text(json.dumps(report, indent=2) + "\n")
    print(f"QEMU frames matched {distinct} different frames from {args.asset.name} ({len(coords)} pixels sampled)")


if __name__ == "__main__":
    main()
