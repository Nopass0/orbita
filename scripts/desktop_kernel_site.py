"""Identify a fatal BSP fault in the private EFI and LLD map from this link."""
import hashlib
import json
from pathlib import Path
import re
import struct
import sys

import desktop_failure


def text_section(image):
    """Check x64 PE32+ EFI. Do not treat alignment padding as linked code."""
    if len(image) < 64 or image[:2] != b"MZ":
        raise ValueError("missing EFI header")
    pe = int.from_bytes(image[60:64], "little")
    if pe + 96 > len(image) or image[pe:pe+6] != b"PE\0\0\x64\x86":
        raise ValueError("invalid EFI machine")
    count = int.from_bytes(image[pe+6:pe+8], "little")
    size = int.from_bytes(image[pe+20:pe+22], "little")
    start = pe + 24 + size
    if (size < 72 or not 1 <= count <= 96 or start + count*40 > len(image)
            or image[pe+24:pe+26] != b"\x0b\x02" or image[pe+92:pe+94] != b"\x0a\x00"):
        raise ValueError("invalid EFI image")
    section = None
    for pos in range(start, start + count*40, 40):
        if image[pos:pos+8] != b".text\0\0\0":
            continue
        length, rva, stored, offset, flags = struct.unpack_from("<IIII12xI", image, pos+8)
        if (section or not rva or rva % 4096 or not 0 < length <= stored or offset < start+count*40
                or offset+stored > len(image) or flags & 0x20000020 != 0x20000020):
            raise ValueError("invalid EFI code section")
        section = rva, length, offset
    if section is None:
        raise ValueError("missing EFI code")
    return section


def function(raw):
    # LLD demangles Rust v0. Exclude generic arguments, implementation
    # details, object names, hashes, closure ordinals and source locations.
    if raw in ("memcpy", "memset", "memcmp", "memmove", "efi_main"):
        return raw
    if re.fullmatch(r"orbita_[a-zA-Z_][a-zA-Z_0-9]{1,79}", raw) and not re.search(r"[0-9a-f]{16}", raw):
        return raw
    if len(raw) > 4096 or "/" in raw or "\\" in raw:
        return None
    raw = re.sub(r"(?:\.llvm\.[0-9]+|::h[0-9a-f]{16})$", "", raw)
    raw = re.sub(r"::\{+closure(?:#[0-9]+)?\}+$", "", raw)
    if raw.startswith("<") and ">::" in raw:
        outer, method = raw[1:].rsplit(">::", 1)
        raw = outer.split(" as ", 1)[0] + "::" + method
    for _ in range(16):
        if "<" not in raw:
            break
        raw = re.sub(r"<[^<>]*>", "", raw)
    raw = raw.removesuffix("::")
    if (len(raw) <= 220 and re.fullmatch(
            r"(?:orbita_[a-z0-9_]+|core|alloc|compiler_builtins|uefi|spin)(?:::[A-Za-z_][A-Za-z0-9_]*){1,16}",
            raw) and not re.search(r"[0-9a-f]{16}", raw)):
        return raw
    return None


ROW = re.compile(r"([0-9a-fA-F]{8}) +([0-9a-fA-F]{8}) +([0-9]+) +(.+)")


def linked_function(lines, code, target):
    # /lldmap gives each input chunk a size. Symbol rows have size and
    # alignment zero. Never resolve into the gap following a function.
    start, length, _ = code
    header = selected = False
    best = chunk = None
    names = set()
    for line in lines:
        match = ROW.fullmatch(line.rstrip("\r\n"))
        if not match:
            continue
        addr, size, align, name = int(match[1], 16), int(match[2], 16), int(match[3]), match[4]
        if name == ".text":
            if header or (addr, size) != (start, length):
                raise ValueError("EFI and linker code ranges disagree")
            header = True
        elif header and addr >= start+length:
            break
        elif header and align:
            selected = (start <= addr <= target < addr+size <= start+length and ":(.text" in name)
            if selected:
                if chunk is not None:
                    raise ValueError("ambiguous linker chunk")
                chunk = addr
        elif selected and size == 0 and chunk <= addr <= target:
            if best is None or addr > best:
                best = addr
                names.clear()
            if best == addr:
                names.add(function(name))
    if not header:
        raise ValueError("missing linker code range")
    return names.pop() if len(names) == 1 else None


def locate(log, stop, image, lines):
    prefix, fatal = desktop_failure.kernel_stop(log)
    fault = desktop_failure._CPU.match(log, len(prefix))
    if fatal != stop or not fault or stop.get("kind") != "cpu":
        raise ValueError("inconsistent kernel fault")
    row = log[fault.end():].partition("\n")[0].rstrip("\r")
    match = re.fullmatch(
        r"(?: rva=(0x[0-9a-f]{1,16}|below))?(?: syscall_stack=(inside|edge|below|other))?"
        r"(?: boot_stack=(inside|edge|below|other) gate_stack=(ring0|ist1|ist2|ist3|other))?"
        r"(?: code=((?:[0-9a-f]{2} ){16}))?", row)
    extra = {}
    if stop["vector"] == 14:
        words = re.search(r" rip=(0x[0-9a-f]+) cr2=(0x[0-9a-f]+) err=(0x[0-9a-f]+)"
                          r" cs=0x8 rsp=(0x[0-9a-f]+)$", fault[0])
        if words:
            ip, page, flags, stack = (int(v, 16) for v in words.groups())
            extra.update(access="execute" if flags & 16 else "write" if flags & 2 else "read",
                         cause="reserved" if flags & 8 else "protection" if flags & 1 else "absent",
                         same_code_page=page >> 12 == ip >> 12,
                         near_stack=abs((page >> 12) - (stack >> 12)) <= 1)
    if not match or not match[1]:
        return dict(region="unavailable", **extra)
    if match[2]:
        extra["syscall_stack"] = match[2]
        if match[3]:
            extra.update(boot_stack=match[3], gate_stack=match[4])
    if match[1] == "below":
        return dict(region="below_image", **extra)
    target = int(match[1], 16)
    code = text_section(image)
    start, size, offset = code
    if not start <= target < start+size:
        # Report a coarse PE relation only for the private stack experiment.
        # Do not publish an RVA, a stack pointer, or the contents of a frame.
        if "boot_stack" in extra:
            pe = int.from_bytes(image[60:64], "little")
            loaded = int.from_bytes(image[pe+80:pe+84], "little")
            if loaded >= start + size and loaded % 4096 == 0:
                extra["image_area"] = "above" if target >= loaded else "noncode"
        return dict(region="outside_text", **extra)
    pos = target-start+offset
    live = bytes.fromhex(match[5]) if match[5] else None
    return dict(region="text", function=linked_function(lines, code, target),
                image_match=live == image[pos:pos+16] if live and target+16 <= start+size else None,
                ud2=live.startswith(b"\x0f\x0b") if live else None, **extra)


def annotate(proof, efi, link):
    result = proof / "results.json"
    report = json.loads(result.read_text())
    stop = report.get("kernel_stop", {})
    if report.get("result") != "kernel_stopped" or stop.get("kind") != "cpu":
        return
    image = efi.read_bytes()
    if report["media"]["/EFI/BOOT/BOOTX64.EFI"] != [len(image), hashlib.sha256(image).hexdigest()]:
        raise ValueError("EFI differs from boot medium")
    log = (proof / "serial.log").read_text(errors="replace")
    with link.open(errors="replace") as stream:
        stop["site"] = locate(log, stop, image, stream)
    temp = proof / "results-site.tmp"
    with temp.open("x") as out:
        json.dump(report, out, indent=2)
        out.write("\n")
    temp.replace(result)


if __name__ == "__main__":
    annotate(*map(Path, sys.argv[1:]))
