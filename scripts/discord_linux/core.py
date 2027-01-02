"""Pinned, offline Desktop Core experiment for one specific Linux reference."""
from collections import Counter
from hashlib import sha256
import re
from pathlib import PurePosixPath
import tempfile

import discord_client as client
import upstream_apps


# linux-stable in 4evy/nixcord@001a75c1bc6b5ed128498a854ad1b14690dc8474
# pins these exact host and module URLs. The module digest agrees with
# flathub/com.discordapp.Discord@287f45fc496ac3a5df84f336abdfa19d66311d2f.
HOST_VERSION = "1.0.177"
OWNER = "8034713ee1e280a1bd2bef1f6a6402f15c8df55ba7312bddfe5e9e0242381ef0"
HOST = "stable.dl2.discordapp.net"
MODULE = "discord_desktop_core"
URL = f"https://{HOST}/distro/app/stable/linux/x64/{HOST_VERSION}/{MODULE}/1/full.distro"
SHA256 = "ac5383bda08a130c325b06f719a0b4a333cb4a3e55b790eab283bcf6dce35ce1"
INDEX = b'{"discord_desktop_core":{"installedVersion":1}}\n'
DIRECTORY = PurePosixPath("home/.config/discord/1.0.177/modules")
PACKED = 2 << 20
UNPACKED = 32 << 20


# The reviewed, hash-pinned package contains 152 nested resources in addition
# to the three module files and the distribution manifest. Never flatten names.
INVENTORY = dict(regular=156, bytes=2_450_792, links=0, directories=0)
ROOT_FILES = {"core.asar": 2_171_168, "index.js": 41, "package.json": 91}
RESOURCES = {"png": 139, "svg": 2, "resource": 11}


def category(key, size):
    if key == PurePosixPath("delta_manifest.json") and size == 21_008:
        return "manifest"
    if (key.parts[0] == "files" and all(re.fullmatch(r"[A-Za-z0-9_@.+ ()-]{1,128}", part)
                                        for part in key.parts[1:])):
        if len(key.parts) == 2 and ROOT_FILES.get(key.name) == size:
            return "module"
        if len(key.parts) == 6 and key.suffix == ".png" and 153 <= size <= 3881:
            return "png"
        if len(key.parts) == 4 and key.suffix == ".svg" and size in (1081, 2403):
            return "svg"
        if (len(key.parts) == 5 and size == 15_086
                and key.suffix.lower() not in (".js", ".json", ".node", ".asar", ".so", ".sh", ".exe")):
            return "resource"
    raise ValueError("unreviewed Desktop Core layout")


def members(raw):
    result = {}
    resources = Counter()

    def read(key, item, archive):
        kind = category(key, item.size)
        if kind == "manifest":
            return
        if kind != "module":
            resources[kind] += 1
        with archive.extractfile(item) as stream:
            data = stream.read(item.size)
        if (len(data) != item.size or data.startswith((b"\x7fELF", b"MZ", b"#!"))
                or kind == "png" and not data.startswith(b"\x89PNG\r\n\x1a\n")):
            raise ValueError("unexpected Desktop Core member")
        result[str(PurePosixPath(MODULE) / key.relative_to("files"))] = data

    counts = client.archive_members(raw, read)
    if (counts != INVENTORY or resources != RESOURCES
            or not all(MODULE + "/" + name in result for name in ROOT_FILES)
            or any(str(parent) in result for path in result for parent in PurePosixPath(path).parents)):
        raise ValueError("missing or linked Desktop Core files")
    # This installation record describes only the module actually present.
    result["installed.json"] = INDEX
    return result


def checked(work, inspect):
    if (client.VERSION, client.SHA256, client.HOST) != (HOST_VERSION, OWNER, HOST):
        raise ValueError("Desktop Core is bound to a different release")
    path = work / "core-distribution"
    receipt = upstream_apps.download(URL, (HOST,), path, PACKED)
    if (receipt["host"] != HOST or receipt["sha256"] != SHA256
            or not 0 < path.stat().st_size == receipt["bytes"] <= PACKED
            or sha256(path.read_bytes()).hexdigest() != SHA256):
        raise ValueError("unreviewed Desktop Core distribution")
    with tempfile.TemporaryFile(dir=work) as raw:
        if client.unpack(path, raw) > UNPACKED:
            raise ValueError("oversized Desktop Core distribution")
        return inspect(raw)


def fetch(work):
    return checked(work, members)
