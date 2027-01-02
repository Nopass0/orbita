#!/usr/bin/env python3
"""Rebuild Orbita Han from Debian fonts-noto-cjk 1:20240730+repack1-1.

Requires Python 3 and fonttools 4.61.1. No network access. The subset
contains GB 2312 level-one ideographs, punctuation and fullwidth forms.
See assets/fonts/OFL-OrbitaHan.txt for provenance and the SIL OFL.
"""
import argparse
import hashlib
from pathlib import Path

from fontTools import subset
from fontTools.ttLib import TTFont

SOURCE = "b76b0433203017ca80401b2ee0dd69350349871c4b19d504c34dbdd80541690a"
DEST = Path(__file__).resolve().parents[1] / "assets/fonts/OrbitaHan-Regular.otf"
FAMILY = "Orbita Han"
PS = "OrbitaHan-Regular"


def repertoire():
    # Rows 16 through 55. The last row has five unassigned positions.
    chars = {ord(bytes((a, b)).decode("gb2312"))
             for a in range(0xb0, 0xd8) for b in range(0xa1, 0xff)
             if a != 0xd7 or b <= 0xf9}
    if len(chars) != 3755:
        raise ValueError("unexpected GB 2312 character set")
    return chars.union(range(0x3000, 0x3040), range(0xff01, 0xff60))


def build(source, dest):
    if hashlib.sha256(source.read_bytes()).hexdigest() != SOURCE:
        raise ValueError("unexpected NotoSansCJK-Regular.ttc")
    font = TTFont(source, fontNumber=2, recalcTimestamp=False)
    if font["name"].getDebugName(1) != "Noto Sans CJK SC" or font["head"].unitsPerEm != 1000:
        raise ValueError("expected Simplified Chinese regular face")
    options = subset.Options()
    options.hinting = False
    options.layout_features = []
    options.name_IDs = [0, 1, 2, 3, 4, 5, 6, 13, 14]
    options.drop_tables.extend(["BASE", "GDEF", "GSUB", "GPOS", "VORG", "vhea", "vmtx"])
    options.notdef_glyph = True
    sub = subset.Subsetter(options=options)
    sub.populate(unicodes=repertoire())
    sub.subset(font)
    for rec in font["name"].names:
        label = {1: FAMILY, 3: "OrbitaHan-Regular 1.0", 4: FAMILY + " Regular", 6: PS}.get(rec.nameID)
        if label:
            rec.string = label.encode(rec.getEncoding())
    cff = font["CFF "].cff
    cff.fontNames = [PS]
    top = cff.topDictIndex[0]
    top.FullName, top.FamilyName = FAMILY + " Regular", FAMILY
    for index, entry in enumerate(top.FDArray):
        entry.FontName = f"{PS}-{index}"
    font.save(dest)
    print(dest, dest.stat().st_size, hashlib.sha256(dest.read_bytes()).hexdigest())


if __name__ == "__main__":
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("source", type=Path, help="path to NotoSansCJK-Regular.ttc")
    cli.add_argument("--out", type=Path, default=DEST)
    args = cli.parse_args()
    build(args.source, args.out)
