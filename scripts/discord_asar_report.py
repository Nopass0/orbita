"""Static byte ranges and fixed names in the pinned Electron archive. Never evaluate scripts or resolve host paths."""
from hashlib import sha256
import json
import re
import struct

import discord_asar_context


# Compare only a closed set of public names. These are byte matches in
# the packed main entry, possibly in strings, comments or unused branches.
_LITERAL_GROUPS = {
    "electron": (
        "BrowserWindow", "getAppPath", "getPath", "isReady", "loadFile", "loadURL",
        "requestSingleInstanceLock", "setPath", "showErrorBox", "showMessageBox", "whenReady",
    ),
    "events": ("did-finish-load", "ready-to-show", "second-instance", "window-all-closed"),
    "runtime": ("WebAssembly", "dlopen", "nextTick", "queueMicrotask", "setImmediate", "setTimeout"),
    "system_api": discord_asar_context.SYSTEM_API,
    "resources": ("app.asar", "build_info.json", "libffmpeg.so", "updater.node"),
    "module_files": (
        "app.asar.unpacked", "core.asar", "discord_desktop_core", "index.js", "installed.json",
        "manifest.json", "modules", "node_modules", "package.json", "updater_launcher",
    ),
    "module_api": (
        "_initPaths", "_nodeModulePaths", "_resolveFilename", "appData", "createRequire",
        "getModulePath", "getModulesPath", "globalPaths", "moduleDataPath", "moduleInstallPath",
        "modulePath", "modulesPath", "require.resolve", "resourcesPath", "userData",
    ),
    # Test only for the spelling of these public configuration names in
    # the reviewed archive. Never read a process environment or a value.
    "path_names": (
        "DISCORD_APP_PATH", "DISCORD_CONFIG_PATH", "DISCORD_MODULES_PATH",
        "DISCORD_USER_DATA_DIR", "NODE_PATH", "XDG_CONFIG_HOME", "XDG_DATA_HOME",
    ),
}


def _literals(entry):
    result = {}
    for kind, names in _LITERAL_GROUPS.items():
        # A neighboring non-ASCII byte might also belong to an identifier.
        file_like = kind in ("resources", "events", "module_files")
        word = rb"[a-zA-Z0-9_$\x80-\xff.-]" if file_like else rb"[a-zA-Z0-9_$\x80-\xff]"
        choices = b"|".join(re.escape(name.encode("ascii")) for name in names)
        pattern = rb"(?<!" + word + rb")(?:" + choices + rb")(?!" + word + rb")"
        seen = {m.group() for m in re.finditer(pattern, entry)}
        result[kind] = [name for name in names if name.encode("ascii") in seen]
    return result


def _object(raw):
    def unique(pairs):
        fields = dict(pairs)
        if len(pairs) != len(fields):
            raise ValueError("duplicate archive field")
        return fields

    try:
        value = json.loads(raw.decode("utf-8"), object_pairs_hook=unique)
    except (ValueError, RecursionError):
        raise ValueError("invalid archive metadata") from None
    if type(value) is not dict:
        raise ValueError("archive metadata must be an object")
    return value


def _component(name):
    return 0 < len(name) <= 255 and name not in (".", "..") and not any(c in name for c in "/\\\0")


def _layout(raw):
    # Two Chromium pickles. The first contains the size of the second,
    # whose payload is a length-prefixed UTF-8 string with 4-byte alignment.
    if len(raw) < 16:
        raise ValueError("truncated archive prefix")
    marker, block, payload, size = struct.unpack_from("<4I", raw)
    start = 8 + block
    if (marker != 4 or block != 4 + payload or not 0 < size <= 1 << 20
            or payload != 4 + ((size + 3) & ~3) or start > len(raw) or any(raw[16+size:start])):
        raise ValueError("invalid archive prefix")
    tree = _object(raw[16:16+size])
    pending, packed = [((), tree)], {}
    count = 0
    while pending:
        parent, node = pending.pop()
        files = node.get("files")
        if type(files) is not dict or len(parent) > 32:
            raise ValueError("invalid archive directory")
        count += len(files)
        if count > 8192:
            raise ValueError("archive index budget exceeded")
        for name, value in files.items():
            if (not _component(name) or type(value) is not dict
                    or type(value.get("unpacked", False)) is not bool):
                raise ValueError("invalid archive member")
            path = (*parent, name)
            if "files" in value:
                if any(key in value for key in ("link", "offset", "size")):
                    raise ValueError("ambiguous archive directory")
                pending.append((path, value))
                continue
            if "link" in value or value.get("unpacked") is True:
                if "offset" in value:
                    raise ValueError("ambiguous external member")
                continue
            offset, length = value.get("offset"), value.get("size")
            if (type(offset) is not str or not re.fullmatch(r"0|[1-9][0-9]{0,9}", offset)
                    or type(length) is not int or not 0 <= length <= len(raw)-start-int(offset)):
                raise ValueError("invalid packed range")
            packed[path] = (start + int(offset), length)
    end = start
    for at, length in sorted(packed.values()):
        if length:
            if at < end:
                raise ValueError("overlapping packed ranges")
            end = at + length

    # Only the literal package.json main entry. No import fallbacks, links
    # or runtime guesses. Offsets are measured from the start of app.asar.
    report = dict(prefix_bytes=start, packed_files=len(packed))
    if ("package.json",) not in packed:
        return report
    at, size = packed[("package.json",)]
    if not 0 < size <= 128 << 10:
        raise ValueError("invalid archive manifest size")
    report["manifest"] = dict(offset=at, bytes=size)
    main = _object(raw[at:at+size]).get("main")
    if isinstance(main, str) and 0 < len(main) <= 4096:
        path = tuple(main.removeprefix("./").split("/"))
        if path != ("package.json",) and all(map(_component, path)) and path in packed:
            offset, length = packed[path]
            report["main"] = dict(offset=offset, bytes=length)
            entry = memoryview(raw)[offset:offset+length]
            report["main_literals"] = _literals(entry)
            if context := discord_asar_context.nearby(entry):
                report["main_context"] = context
    return report


def inspect(stream, head, size):
    """Check the exact distribution pin before reading any internal metadata."""
    from discord_client_release import ARCHIVE_PIN

    if size != ARCHIVE_PIN[0] or len(head) != 20 or len(head) > size:
        raise ValueError("unexpected desktop archive length")
    raw = head + stream.read(size - len(head))
    digest = sha256(raw).hexdigest()
    if (len(raw), digest) != ARCHIVE_PIN or stream.read(1):
        raise ValueError("unexpected desktop archive content")
    return dict(bytes=size, sha256=digest, layout=_layout(raw))
