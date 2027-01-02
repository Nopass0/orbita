"""Original Discord desktop client, independent of its small Debian installer."""
from contextlib import nullcontext
from pathlib import PurePosixPath
import tempfile

import deb_command as deb
import discord_client as client
from discord_module_report import ADDON, ADDON_PIN, ADDON_PAGES as ADDON_TABLE_SHA256
import upstream_apps as upstream


PROFILE = "discord-client"
# Values for the complete 1.0.177 distribution measured by discord-client.yml.
# Recheck these exact bytes again after creating the external test volume.
SHA256 = client.SHA256
PACKED = 94231794
NAME = "Discord"
PROGRAM = (219729224, "b23ae1d15bd24670784ece5db29f3dbea333af236ac9fae83b3de344e7cf06e9")
PAGE_TABLE_SHA256 = "a1443b414d0a170d37f2d429bf45ad0d131055618c38def8a7aa9ba59bc9af70"
LIBRARY = "libffmpeg.so"
LIBRARY_PATH = "/programs/Discord.tools/" + LIBRARY
LIBRARY_PIN = (2219880, "9cb646df7e0bb1a1b7cf20e9acf55bfd273c95dd2ed71222ffd0f7d5fb3e3b1c")
LIBRARY_TABLE_SHA256 = "9e5151178190794ec38598a85da6d172fa293810234f45b266635b75ab66f363"
OWNER_TABLE = "owner.pages"
LIBRARY_TABLE = "library.pages"
ADDON_TABLE = "addon.pages"
ADDON_PATH = "/programs/Discord.tools/" + ADDON
REPORTER = "chrome_crashpad_handler"
REPORTER_PIN = (1918544, "9eaddcc00541578e009cd3216b3ece823b6694a560035184e3095e1321df4656")
REPORTER_TABLE_SHA256 = "5a05c2f3da7f3e6c223eb3e525d8e2cbdd3c3feb586d1d942bd1803df3548bae"
REPORTER_TABLE = "reporter.pages"
REPORTER_PATH = "/programs/Discord.tools/" + REPORTER
ARCHIVE = "resources/app.asar"
ARCHIVE_PIN = (4271633, "3a40b56079d7f7ec48888718f2a916a07687e9ca4acacf84f62be1b02b79b11a")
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


def assets(*, origin=False):
    """The script archive is bound only to the private executable and library."""
    return {**ASSETS, ARCHIVE: ARCHIVE_PIN} if origin else ASSETS


def fetch(root):
    package, record = client.fetch(root)
    if record["bytes"] != PACKED:
        raise ValueError("unexpected client distribution length")
    return package


def members(package, visit, *, origin=False, addon=False, reporter=False):
    """Permit a flat archive or one common wrapper, never a filesystem path."""
    if reporter and not (origin and addon):
        raise ValueError("reporter requires the complete private client")
    allowed = {NAME, *assets(origin=origin)}
    if origin:
        allowed.add(LIBRARY)
        if addon:
            allowed.add(ADDON)
        if reporter:
            allowed.add(REPORTER)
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


def origin_members(package, visit):
    members(package, visit, origin=True)


def addon_members(package, visit):
    members(package, visit, origin=True, addon=True)


def reporter_members(package, visit):
    members(package, visit, origin=True, addon=True, reporter=True)


def verify(root, manifest, *, origin=False, addon=False, reporter=False):
    """A rejected archive or changed staged file must never be published."""
    selected = [("program", PROGRAM, OWNER_TABLE, PAGE_TABLE_SHA256)]
    if addon and not origin:
        raise ValueError("addon requires the private client")
    if reporter and not addon:
        raise ValueError("reporter requires the private addon")
    checked = assets(origin=origin)
    if origin:
        if set(manifest) != checked.keys():
            raise ValueError("private library requires all reviewed client data")
        selected.append((LIBRARY, LIBRARY_PIN, LIBRARY_TABLE, LIBRARY_TABLE_SHA256))
        if addon:
            selected.append((ADDON, ADDON_PIN, ADDON_TABLE, ADDON_TABLE_SHA256))
        if reporter:
            selected.append((REPORTER, REPORTER_PIN, REPORTER_TABLE, REPORTER_TABLE_SHA256))
    for name, pin, table, table_pin in selected:
        sink = (root / table).open("xb") if origin else nullcontext()
        with sink as target, (root / name).open("rb") as source:
            identity = upstream.program_pages(source, source.read(20), pin[0], target)
        if identity["sha256"] != pin[1] or identity["page_table_sha256"] != table_pin:
            raise ValueError("unreviewed desktop client, library or page table")
    for i, name in enumerate(manifest):
        source = root / f"data-{i}"
        if (source.stat().st_size, deb.digest(source)) != checked[name]:
            raise ValueError("unreviewed desktop resource")


def publish(root, folder, *, addon=False, reporter=False):
    """Publish the raw sibling, never its native metadata or build-only tables on USB."""
    if reporter and not addon:
        raise ValueError("reporter requires the private addon")
    private = folder / (NAME + ".tools")
    private.mkdir()
    (private / LIBRARY).hardlink_to(root / LIBRARY)
    if addon:
        (private / ADDON).hardlink_to(root / ADDON)
        (folder / ADDON_TABLE).hardlink_to(root / ADDON_TABLE)
    if reporter:
        (private / REPORTER).hardlink_to(root / REPORTER)
        (folder / REPORTER_TABLE).hardlink_to(root / REPORTER_TABLE)
    for table in (OWNER_TABLE, LIBRARY_TABLE):
        (folder / table).hardlink_to(root / table)


def binding(programs, module, *, addon=False, reporter=False):
    """Nothing staged on the host has execute permission, including the reporter."""
    if reporter and addon:
        raise ValueError("ambiguous private sibling")
    if len(programs) != 1 or programs[0].name != NAME:
        raise ValueError("incorrect private library owner")
    owner = programs[0]
    folder = owner.parent / (NAME + ".tools")
    expected = REPORTER if reporter else ADDON if addon else LIBRARY
    if (module != folder / expected or folder.is_symlink() or not folder.is_dir()
            or owner.is_symlink() or not owner.is_file() or module.is_symlink()
            or not module.is_file() or module.stat().st_mode & 0o6111):
        raise ValueError("incorrect private library path or mode")
    return module, REPORTER_PATH if reporter else ADDON_PATH if addon else LIBRARY_PATH


def check_medium(expected, resources, *, origin=False, addon=False, reporter=False):
    """Exclude any other program, installer, native module or extra file."""
    path = "/programs/" + NAME
    approved = {path: PROGRAM}
    if resources:
        approved.update({path + ".files/" + name: pin for name, pin in assets(origin=origin).items()})
    if origin:
        if not resources:
            raise ValueError("private library requires client data")
        approved[LIBRARY_PATH] = LIBRARY_PIN
    if addon:
        if not origin:
            raise ValueError("addon requires the original owner and media library")
        approved[ADDON_PATH] = ADDON_PIN
    if reporter:
        if not addon:
            raise ValueError("reporter requires the private addon")
        approved[REPORTER_PATH] = REPORTER_PIN
    if expected != approved:
        raise ValueError("incorrect desktop client medium")
