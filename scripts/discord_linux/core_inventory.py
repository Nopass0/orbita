"""Fixed classifications for the pinned Core package, without installing it."""
import json
from pathlib import Path
import tempfile

import discord_client as client
from . import core


NAMES = ("delta_manifest.json", "files", "discord_desktop_core", "core.asar", "index.js",
         "package.json", "manifest.json", "core.asar.unpacked", "node_modules", "core.js",
         "discord_desktop_core.node", "desktop_core.node", "main.js", "bootstrap.js", "app.asar")
SUFFIXES = (".js", ".json", ".asar", ".node", ".so", ".png", ".svg", ".dat", ".bin", ".map", ".xml")


def inventory(raw):
    entries = []

    def visit(key, item, archive):
        # archive_members applies the release cap to every header, including
        # directories and links. Nested resources count against that same cap.
        with archive.extractfile(item) as stream:
            head = stream.read(8)
        kind = ("native" if head.startswith(b"\x7fELF") else "pe" if head.startswith(b"MZ")
                else "script" if head.startswith(b"#!") else "data")
        shape = [part if part in NAMES else "other" for part in key.parts[:8]]
        suffix = key.suffix if key.suffix in SUFFIXES else "other"
        entries.append(dict(shape=shape, depth=len(key.parts), suffix=suffix, bytes=item.size, kind=kind))

    counts = client.archive_members(raw, visit)
    return dict(scope="static_only", launched=False, version=core.HOST_VERSION,
                sha256=core.SHA256, counts=counts, entries=entries)


def main():
    with tempfile.TemporaryDirectory() as root:
        report = core.checked(Path(root), inventory)
    Path("target/core-inventory.json").write_text(json.dumps(report, indent=2) + "\n")


if __name__ == "__main__":
    main()
