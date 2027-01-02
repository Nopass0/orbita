"""Pinned, offline Desktop Core experiment for one specific Linux reference."""
from hashlib import sha256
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


def members(raw):
    result = {}

    def read(key, item, archive):
        if key == PurePosixPath("delta_manifest.json"):
            return
        if (len(key.parts) != 2 or key.parts[0] != "files"
                or key.name not in ("index.js", "core.asar", "manifest.json", "package.json")
                or not 0 < item.size <= UNPACKED):
            raise ValueError("unreviewed Desktop Core layout")
        with archive.extractfile(item) as stream:
            data = stream.read(item.size)
        if len(data) != item.size or data.startswith((b"\x7fELF", b"MZ", b"#!")):
            raise ValueError("unexpected Desktop Core member")
        result[MODULE + "/" + key.name] = data

    counts = client.archive_members(raw, read)
    if (counts["links"] or counts["bytes"] > UNPACKED or
            not {MODULE + "/index.js", MODULE + "/core.asar"} <= result.keys()):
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
