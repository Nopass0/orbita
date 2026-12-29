"""Diagnostic names for one pinned, offline application build.

Never dereference, import or execute a member here. The table describes what
the supplier shipped, independently of the files admitted into the image.
"""
from pathlib import PurePosixPath
import re

import deb_command as deb


DIRECTORY = PurePosixPath("opt/yandex/browser")
NAME = "yandex_browser"
PROGRAM = "/" + str(DIRECTORY / NAME)
# Store::mount_command maps the executable beside the selected resources
# and helpers. The vendor's absolute archive path is never a guest alias.
MOUNTED_PROGRAM = f"/opt/{NAME}/{NAME}"
MAX_LIBRARIES = 64


def library(name):
    return bool(re.fullmatch(r".+\.so(?:\..+)?", name))


def safe_name(name):
    return (0 < len(name) <= 255 and all(deb.label(piece) for piece in name.split("/")))


class Delivery:
    def __init__(self):
        self.members = {}

    def observe(self, key, item):
        if not key.is_relative_to(DIRECTORY):
            return
        name = key.relative_to(DIRECTORY).as_posix()
        if not library(key.name) and key.suffix not in (".pak", ".bin", ".dat", ".json"):
            return
        if not safe_name(name) or name in self.members or len(self.members) >= 1024:
            raise ValueError("ambiguous or excessive diagnostic member list")
        # Do not retain a link target. Mode is the mode in the archive, not
        # an instruction to reproduce it in the private filesystem.
        kind = ("symlink" if item.issym() else "hardlink" if item.islnk() else
                "regular" if item.isreg() and not item.issparse() else "other")
        self.members[name] = dict(name=name, kind=kind, mode=f"{item.mode & 0o7777:04o}",
                                  bytes=item.size)

    def report(self):
        out = {"libraries": [], "resources": []}
        for name, row in sorted(self.members.items()):
            key = "libraries" if library(PurePosixPath(name).name) else "resources"
            out[key].append(row)
        if len(out["libraries"]) > MAX_LIBRARIES:
            raise ValueError("excessive diagnostic library list")
        return out


def probe_index(report, pin):
    """Construct one private rustc environment value after image verification."""
    image = report.get("inspection", {})
    info = image.get("package", {})
    rows = image.get("inventory", {}).get("yandex_delivery", {}).get("libraries")
    if (report.get("app") != "yandex" or report.get("index_match") is not True
            or report.get("download", {}).get("sha256") != pin
            or info.get("Package") != "yandex-browser-stable" or info.get("sha256") != pin
            or image.get("program") != PROGRAM or image.get("status") != "verified_image"
            or not isinstance(rows, list) or len(rows) > MAX_LIBRARIES):
        raise ValueError("diagnostic index requires a verified browser image")
    helpers = image.get("requested_helpers")
    resources = image.get("requested_resources")
    if (not isinstance(helpers, list) or not isinstance(resources, list)
            or not (helpers or resources)
            or not all(isinstance(name, str) and safe_name(name) for name in helpers + resources)):
        raise ValueError("diagnostic index requires a private application directory")
    names = [row.get("name") if isinstance(row, dict) else None for row in rows]
    if (not all(isinstance(name, str) and safe_name(name)
                and library(PurePosixPath(name).name) for name in names)
            or sorted(set(names)) != names):
        raise ValueError("invalid diagnostic library index")
    # The executable field also makes an empty but complete inventory
    # distinguishable from builds that omit this optional observation.
    return ":".join([MOUNTED_PROGRAM, *names])
