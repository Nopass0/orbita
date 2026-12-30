"""Original Discord desktop client, independent of its small Debian installer."""
from pathlib import PurePosixPath
import tempfile

import deb_command as deb
import discord_client as client
import upstream_apps as upstream


PROFILE = "discord-client"
# Values for the complete 1.0.177 distribution measured by discord-client.yml.
# Recheck these exact bytes again after creating the external test volume.
SHA256 = client.SHA256
PACKED = 94231794
NAME = "Discord"
PROGRAM = (219729224, "b23ae1d15bd24670784ece5db29f3dbea333af236ac9fae83b3de344e7cf06e9")
PAGE_TABLE_SHA256 = "a1443b414d0a170d37f2d429bf45ad0d131055618c38def8a7aa9ba59bc9af70"
ASSETS = {
    "chrome_100_percent.pak": (719609, "e3139b2946b1259efd6043a08e89b5320e8435b9f094ddc5959a588c94de43d7"),
    "icudtl.dat": (10824576, "e1ed8f674bb8449731b79cae956042da59f9ecbd37c8d3f86586a22b4836e5b2"),
    "locales/en-US.pak": (106969, "e37db76f0a15a4b2a3cbd365bd4f06b0d8dc91fb9a83c03b7cd38503c23c044b"),
    "locales/ru.pak": (207665, "b011f8c753fa33f9aa91732590ca13a791824a7fd94a8f35c41330fe346de11a"),
    "resources.pak": (12449190, "087ae4870a98bfe7add2b28ffc0fc46fc8fed0a94018608ab66caab7dca3ae90"),
    "resources/build_info.json": (171, "a7d3e030aecc7aae42c9a8b097384bb5686cfb25c252f15b59b2d410b20eed5c"),
    "snapshot_blob.bin": (369488, "f784d4841b5adbd6b544607470673fbea9207de84792bb176aab7561590ef797"),
    "v8_context_snapshot.bin": (742904, "e014c952e997080006dba8440ea8cf102fd32457301f17e2ed3ef105624d2d70"),
}


def fetch(root):
    package, record = client.fetch(root)
    if record["bytes"] != PACKED:
        raise ValueError("unexpected client distribution length")
    return package


def members(package, visit):
    """Permit a flat archive or one common wrapper, never a filesystem path."""
    allowed = {NAME, *ASSETS}
    parent = None

    def selected(key, item, stream):
        nonlocal parent
        wrapper, name = "", key
        if name.as_posix() not in allowed:
            wrapper, name = key.parts[0], PurePosixPath(*key.parts[1:])
            if name.as_posix() not in allowed:
                return
        if parent is None:
            parent = wrapper
        if wrapper != parent:
            raise ValueError("inconsistent distribution directory")
        visit(name, item, stream)

    with tempfile.TemporaryFile(dir=package.parent) as raw:
        client.unpack(package, raw)
        client.archive_members(raw, selected)


def verify(root, manifest):
    """A rejected archive or changed staged file must never be published."""
    program = root / "program"
    with program.open("rb") as source:
        identity = upstream.program_pages(source, source.read(20), PROGRAM[0])
    if identity["sha256"] != PROGRAM[1] or identity["page_table_sha256"] != PAGE_TABLE_SHA256:
        raise ValueError("unreviewed desktop client or page table")
    for i, name in enumerate(manifest):
        source = root / f"data-{i}"
        if (source.stat().st_size, deb.digest(source)) != ASSETS[name]:
            raise ValueError("unreviewed desktop resource")


def check_medium(expected, resources):
    """Exclude any other program, installer, native module or extra file."""
    path = "/programs/" + NAME
    approved = {path: PROGRAM}
    if resources:
        approved.update({path + ".files/" + name: pin for name, pin in ASSETS.items()})
    if expected != approved:
        raise ValueError("incorrect desktop client medium")
