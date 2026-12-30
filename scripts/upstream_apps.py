#!/usr/bin/env python3
"""Inspect official release downloads in a disposable job, without installing them.

No package code runs here. The durable output contains identification, checksums
and the result of static inspection. It never contains the vendor download.
"""
import argparse
import gzip
import hashlib
import json
import lzma
import os
from pathlib import Path
import re
import subprocess
import sys
import tarfile
import tempfile
from urllib.error import URLError
from urllib.parse import urlsplit
from urllib.request import HTTPRedirectHandler, Request, build_opener
from zipfile import BadZipFile, ZipFile

import deb_command as deb
import yandex_inventory

BASE = "https://repo.yandex.ru/yandex-browser/deb/"
OFFICIAL = {
    "yandex": (BASE + "dists/stable/main/binary-amd64/Packages.gz",
               ("repo.yandex.ru", "cdn.yandex.net"), "yandex-browser-stable"),
    "discord": ("https://discord.com/api/download?platform=linux&format=deb",
                ("discord.com", "discordapp.com", "discordapp.net"), "discord"),
    "steam": ("https://repo.steampowered.com/steam/archive/stable/steam_latest.deb",
              ("repo.steampowered.com", "steamstatic.com", "steamcdn-a.akamaihd.net"), "steam-launcher"),
    "telegram-linux": ("https://telegram.org/dl/desktop/linux",
                       ("telegram.org", "tdesktop.com"), None),
    "telegram-android": ("https://telegram.org/dl/android/apk",
                         ("telegram.org", "t.me", "telegram-cdn.org", "cdn4.telesco.pe"), None),
}
YANDEX_SHA256 = "049a39a5e23f7203ffc3065bad5cad2d5565ad9431ad3b589da1c279d9c0c545"
YANDEX_FILES = {"yandex_browser": 307_981_736, "chrome_crashpad_handler": 1_724_304}
# Reviewed amd64 bootstrap release. A subsequent client download is not
# part of this package. Never run its maintainer scripts on the host.
DISCORD_VERSION = "1.0.177"
DISCORD_SHA256 = "fa63dab2d34a6c45060930816adb97d32d224f6d02c0e3900231fa6352b60e71"
DISCORD_SIZE = 4_646_180
DISCORD_PROGRAM = "/usr/share/discord/discord"
DISCORD_HELPER = "updater_bootstrap"
DISCORD_DATA = "launcher.conf"
# This release opens Wayland and the keyboard library outside DT_NEEDED.
# libc and libgcc cover the launcher pair. The client also needs libffi.
DISCORD_DLOPEN = ("libwayland-client.so.0", "libxkbcommon.so.0")
DISCORD_PACKAGES = frozenset({"deb-libc6", "deb-libgcc-s1", "deb-libwayland-client0", "deb-libffi8",
                              "deb-libxkbcommon0"})
DISCORD_FILES = {"discord": 398_448, DISCORD_HELPER: 9_678_384}

LIMIT = 512 << 20
INDEX = 8 << 20


def allowed(url, hosts):
    parsed = urlsplit(url)
    host = parsed.hostname or ""
    if (parsed.scheme != "https" or parsed.username is not None or parsed.password is not None
            or parsed.port not in (None, 443) or not re.fullmatch(r"[a-z0-9.-]+", host)
            or not any(host == base or (base != "cdn4.telesco.pe" and host.endswith("." + base))
                       for base in hosts)):
        where = host if len(host) <= 253 and re.fullmatch(r"[a-z0-9.-]+", host) else "invalid"
        raise ValueError("unexpected download origin " + where)
    return host


class Redirect(HTTPRedirectHandler):
    def __init__(self, hosts):
        self.hosts = hosts

    def redirect_request(self, req, fp, code, msg, headers, newurl):
        allowed(newurl, self.hosts)
        return super().redirect_request(req, fp, code, msg, headers, newurl)


def download(url, hosts, path, limit):
    allowed(url, hosts)
    opener = build_opener(Redirect(hosts))
    req = Request(url, headers={"User-Agent": "Orbita-release-check/1", "Accept-Encoding": "identity"})
    total = 0
    checksum = hashlib.sha256()
    with opener.open(req, timeout=60) as response:
        host = allowed(response.geturl(), hosts)
        size = response.headers.get("Content-Length")
        if (response.status != 200 or response.headers.get("Content-Encoding", "identity") != "identity"
                or (size is not None and not 0 < int(size) <= limit)):
            raise ValueError("unexpected release response")
        with path.open("xb") as dest:
            while data := response.read(min(1 << 20, limit - total + 1)):
                total += len(data)
                if total > limit:
                    raise ValueError("release exceeds transfer budget")
                dest.write(data)
                checksum.update(data)
    if not total or (size is not None and total != int(size)):
        raise ValueError("incomplete release")
    return dict(host=host, bytes=total, sha256=checksum.hexdigest())


def yandex_entry(index):
    with gzip.open(index, "rb") as stream:
        data = stream.read(INDEX + 1)
    if len(data) > INDEX:
        raise ValueError("repository index too large")
    for group in data.decode("utf-8").split("\n\n"):
        fields = {}
        for line in group.splitlines():
            if line.startswith((" ", "\t")):
                continue
            key, sep, value = line.partition(": ")
            if not sep or key in fields:
                raise ValueError("incomplete repository record")
            fields[key] = value
        if fields.get("Package") != OFFICIAL["yandex"][2] or fields.get("Architecture") != "amd64":
            continue
        path = fields.get("Filename", "").removeprefix("./")
        size = int(fields.get("Size", "0"))
        digest = fields.get("SHA256", "")
        if (not re.fullmatch(r"pool/[a-zA-Z0-9/._~+-]+\.deb", path)
                or any(x in ("", ".", "..") for x in path.split("/"))
                or not 0 < size <= LIMIT or not re.fullmatch("[0-9a-f]{64}", digest)):
            raise ValueError("invalid vendor file record")
        return BASE + path, size, digest
    raise ValueError("missing stable amd64 entry")


# Only reviewed, non-executable, private files next to the pinned program.
YANDEX_DATA = frozenset((
    "icudtl.dat", "resources.pak", "snapshot_blob.bin", "v8_context_snapshot.bin",
    "browser_100_percent.pak", "browser_200_percent.pak",
    "yandex_100_percent.pak", "yandex_200_percent.pak",
    "chrome_100_percent.pak", "chrome_200_percent.pak", "locales/en-US.pak", "locales/ru.pak",
))


def program_pages(file, header, length, output=None):
    """Measure complete bytes and a sequence of 4-KiB page digests without padding."""
    whole = hashlib.sha256()
    table = hashlib.sha256()
    remaining = length
    if not 0 < len(header) <= min(4096, length):
        raise ValueError("invalid program prefix")
    while remaining:
        count = min(remaining, 4096)
        chunk = header + file.read(count - len(header))
        if len(chunk) != count:
            raise ValueError("short program in package")
        value = hashlib.sha256(chunk).digest()
        whole.update(chunk)
        table.update(value)
        if output is not None and output.write(value) != len(value):
            raise ValueError("incomplete program page table")
        remaining -= count
        header = b""
    if file.read(1):
        raise ValueError("unexpected program length")
    return dict(sha256=whole.hexdigest(), pages=(length + 4095) // 4096, page_table_sha256=table.hexdigest())


def inventory(path, *, delivery=False):
    """List executable candidates by header. Never resolve links or run launcher scripts."""
    if delivery and deb.digest(path) != YANDEX_SHA256:
        raise ValueError("diagnostic inventory requires the reviewed release")
    supplied = yandex_inventory.Delivery() if delivery else None
    rows = []
    data = []
    other_packs = []
    launcher = []
    counts = {"regular": 0, "links": 0, "candidates": 0}

    def visit(key, item, stream):
        if supplied is not None:
            supplied.observe(key, item)
        if key.as_posix() == "usr/share/discord/" + DISCORD_DATA:
            if (launcher or not item.isreg() or item.issparse() or item.mode & 0o6111
                    or not 0 < item.size <= 64 << 10):
                raise ValueError("invalid or duplicate Discord launcher configuration")
            launcher.append(dict(name=DISCORD_DATA, bytes=item.size))
        if item.issym() or item.islnk():
            counts["links"] += 1
            if (len(rows) < 96 and (key.parent.as_posix() == "usr/bin" or key.name in
                                    ("Discord", "discord", "yandex_browser", "steam"))):
                rows.append(dict(path="/" + str(key), format="link"))
            return
        if not item.isreg():
            return
        counts["regular"] += 1
        if (not item.mode & 0o6111 and not item.issparse() and 0 < item.size <= deb.MAX_DATA
                and key.is_relative_to("opt/yandex/browser")):
            relative = key.relative_to("opt/yandex/browser").as_posix()
            if (relative not in YANDEX_DATA and len(other_packs) < 16
                    and re.fullmatch(r"[A-Za-z0-9_-]{1,64}\.pak", relative)):
                # Diagnostic names only. Never add unreviewed packs to a guest.
                other_packs.append(dict(name=relative, bytes=item.size))
            if relative in YANDEX_DATA:
                if any(row["name"] == relative for row in data):
                    raise ValueError("ambiguous Yandex resource")
                data.append(dict(name=relative, bytes=item.size))
        if not item.mode & 0o111 or ".so" in key.name or item.size < 2:
            return
        # A pipe is walked once, and never seeks based on package paths.
        identity = {}
        with stream.extractfile(item) as file:
            header = file.read(20)
            # Only the two reviewed executable pairs. Include the prefix
            # already consumed by the classifier in the first page.
            sizes = {"usr/share/discord": DISCORD_FILES,
                     "opt/yandex/browser": YANDEX_FILES}.get(key.parent.as_posix(), {})
            if (len(rows) < 96 and sizes.get(key.name) == item.size
                    and not item.mode & 0o6000 and not item.issparse()):
                identity = program_pages(file, header, item.size)
        if header.startswith(b"#!"):
            kind = "script"
        elif (len(header) == 20 and header.startswith(b"\x7fELF\x02\x01\x01")
              and header[16:18] in (b"\x02\0", b"\x03\0") and header[18:20] == b"\x3e\0"):
            kind = "x86-64"
        elif header.startswith(b"\x7fELF\x01"):
            kind = "elf32"
        else:
            kind = "other"
        counts["candidates"] += 1
        if len(rows) < 96:
            rows.append(dict(path="/" + str(key), bytes=item.size, format=kind,
                             privileged=bool(item.mode & 0o6000), **identity))

    deb.archive_members(path, visit)
    if supplied is not None:
        if deb.digest(path) != YANDEX_SHA256:
            raise ValueError("package changed during diagnostic inventory")
        counts["yandex_delivery"] = supplied.report()
    return dict(counts, entries=rows, yandex_data=data, other_packs=other_packs, discord_data=launcher)


def unique_program(catalog, package):
    """Permit a single known basename for static inspection, never an executable symlink."""
    names = {"discord": {"Discord", "discord", "discord-launcher", "DiscordLauncher"},
             "yandex-browser-stable": {"yandex_browser"},
             "steam-launcher": {"steam", "steam-launcher"}}
    if catalog["candidates"] >= 96 or len(catalog["entries"]) >= 96:
        return None
    found = [item["path"] for item in catalog["entries"]
             if item["format"] == "x86-64" and not item["privileged"]
             and item["path"].startswith(("/usr/", "/opt/"))
             and item["path"].rsplit("/", 1)[-1] in names.get(package, ())]
    return found[0] if len(found) == 1 else None


def pinned_libraries(lock, only=None):
    """Reuse the existing SHA-256 pins without fetching the Chrome package or SDK."""
    seen, selected = set(), set()
    for line in lock.read_text(encoding="utf-8").splitlines():
        if not line.startswith("deb-"):
            continue
        key, profiles, length, digest, url = line.split()
        if only is not None:
            if key not in only:
                continue
            if key in selected:
                raise ValueError("duplicate dependency pin")
        elif "chrome" not in profiles.split(",") and key != "deb-libstdc++6":
            continue
        if not url.endswith("_amd64.deb"):
            continue
        name = url.rsplit("/", 1)[-1]
        if (not url.startswith("https://deb.debian.org/debian/pool/main/")
                or not re.fullmatch(r"[a-zA-Z0-9.+_~/-]+", url.split("/pool/")[1])
                or ".." in url.split("/") or name in seen
                or not 0 < int(length) <= (64 << 20) or not re.fullmatch("[0-9a-f]{64}", digest)):
            raise ValueError("invalid dependency pin")
        selected.add(key)
        seen.add(name)
        yield int(length), digest, url
    if only is not None and selected != set(only):
        raise ValueError("missing required dependency pin")
    if not seen:
        raise ValueError("no pinned desktop libraries")


def libraries(cache, only=None):
    from concurrent.futures import ThreadPoolExecutor
    from locked_download import download as pinned_download
    lock = Path(__file__).resolve().parents[1] / "tests/linux-packages/ports.lock"
    cache.mkdir(parents=True, exist_ok=True)
    pins = list(pinned_libraries(lock, only))
    with ThreadPoolExecutor(max_workers=4) as pool:
        items = list(pool.map(lambda row: pinned_download(cache, *row), pins))
    return items


def browser_helpers(catalog):
    """The same reviewed package must supply exactly one unprivileged local crash handler."""
    name = "chrome_crashpad_handler"
    entries = [item for item in catalog["entries"] if item["path"] == "/opt/yandex/browser/" + name]
    if (len(entries) != 1 or entries[0]["format"] != "x86-64"
            or entries[0].get("privileged") is not False or entries[0].get("bytes") != 1_724_304):
        raise ValueError("unexpected Yandex crash handler")
    return [name]


def browser_libraries(catalog):
    """Require the exact nested module from the pinned, checked primary release."""
    name = "widgets/common.so"
    rows = catalog["yandex_delivery"]["libraries"]
    hits = [row for row in rows if row["name"] == name]
    if hits != [dict(name=name, kind="regular", mode="0644", bytes=9_585_568)]:
        raise ValueError("unexpected Yandex private library")
    return [name]


def discord_release(path):
    """Pin the bytes on disk before inspecting any Debian metadata."""
    path = deb.regular(path)
    if path.stat().st_size != DISCORD_SIZE or deb.digest(path) != DISCORD_SHA256:
        raise ValueError("review this Discord package version before importing its code")
    info = deb.control(path)
    if (info.get("Package"), info.get("Version"), info.get("Architecture"), info.get("sha256")) != (
            "discord", DISCORD_VERSION, "amd64", DISCORD_SHA256):
        raise ValueError("unexpected Discord release metadata")


def discord_selection(catalog):
    """Only the adjacent configuration and updater are in this image."""
    if unique_program(catalog, "discord") != DISCORD_PROGRAM:
        raise ValueError("unexpected Discord launcher path")
    for name, size in DISCORD_FILES.items():
        path = "/usr/share/discord/" + name
        hits = [entry for entry in catalog["entries"] if entry["path"] == path]
        if (len(hits) != 1 or hits[0]["format"] != "x86-64"
                or hits[0].get("privileged") is not False or hits[0].get("bytes") != size):
            raise ValueError("unexpected Discord executable " + name)
    if [row["name"] for row in catalog["discord_data"]] != [DISCORD_DATA]:
        raise ValueError("missing Discord launcher configuration")
    return [DISCORD_DATA], [DISCORD_HELPER]


def inspect_deb(path, name, cache=None, output=None, builder=None):
    verified_launcher = (name == "discord" and (output is not None
                         or (path.stat().st_size == DISCORD_SIZE and deb.digest(path) == DISCORD_SHA256)))
    if verified_launcher:
        discord_release(path)
    catalog = inventory(path, delivery=bool(output and name == "yandex-browser-stable"))
    alternative = unique_program(catalog, name)
    report = {"missing_files": [], "missing_libraries": [], "library_packages": [],
              "inventory": catalog}
    resources, helpers, private = [], [], []
    if verified_launcher:
        resources, helpers = discord_selection(catalog)
        report["scope"] = "launcher"
    elif output:
        if name != "yandex-browser-stable" or alternative != "/opt/yandex/browser/yandex_browser":
            raise ValueError("unexpected browser program path")
        resources = sorted(row["name"] for row in catalog["yandex_data"])
        helpers = browser_helpers(catalog)
        private = browser_libraries(catalog)
    elif (name == "yandex-browser-stable" and alternative == "/opt/yandex/browser/yandex_browser"
          and deb.digest(path) == YANDEX_SHA256):
        # Inspect only. Do not authorize a new executable based on this report.
        helpers = browser_helpers(catalog)
        report["scope"] = "browser_and_crash_handler"
    launcher = output is not None and name == "discord"
    inputs = libraries(cache, DISCORD_PACKAGES if launcher else None) if cache else []
    args = argparse.Namespace(deb=path, program=alternative, resource=resources, helper=helpers,
                              dlopen=DISCORD_DLOPEN if launcher else (), private_library=private,
                              output=output, builder=builder, library_deb=inputs)
    try:
        deb.run(args, report)
    except ValueError as error:
        report.update(status="blocked", reason=str(error))
    if "package" in report and report["package"].get("Package") != name:
        raise ValueError("vendor package name mismatch")
    return report


def desktop(path):
    with tarfile.open(path, "r|xz") as archive:
        for n, entry in enumerate(archive):
            if n > 128 or archive.offset > (1 << 30):
                raise ValueError("unexpected desktop archive layout")
            if entry.name.removeprefix("./") != "Telegram/Telegram":
                continue
            if not entry.isreg() or not 0 < entry.size <= LIMIT:
                raise ValueError("invalid Telegram member")
            with archive.extractfile(entry) as member:
                header = member.read(20)
                if not header.startswith(b"\x7fELF\x02\x01") or header[18:20] != b"\x3e\x00":
                    raise ValueError("expected a 64-bit x86 Telegram executable")
                digest = hashlib.sha256(header)
                count = len(header)
                while chunk := member.read(1 << 20):
                    count += len(chunk)
                    digest.update(chunk)
            if count != entry.size:
                raise ValueError("truncated Telegram executable")
            return dict(status="identified", format="ELF64 x86-64", bytes=count,
                        executable_sha256=digest.hexdigest())
    raise ValueError("Telegram executable absent")


def android(path, reader):
    # Limit the central directory before allowing a second independent reader to open it.
    result = subprocess.run([reader, "--manifest-at", path], capture_output=True, text=True,
                            timeout=30, check=True)
    summary = re.match(r"(org\.telegram\.messenger(?:\.web)?) [^\r\n]* \(([0-9]{1,20})\) · ([0-9]+) bytes\r?\n"
                       r"DEX ([0-9]+) · ABI (-|[A-Za-z0-9_.-]+(?:, [A-Za-z0-9_.-]+)*)\r?\n", result.stdout)
    if not summary or int(summary[3]) != path.stat().st_size:
        raise ValueError("unexpected Android package or size")
    with ZipFile(path) as apk:
        manifests = [item for item in apk.infolist() if item.filename == "AndroidManifest.xml"]
        if len(manifests) != 1 or not 0 < manifests[0].file_size <= 256 << 10:
            raise ValueError("invalid Android manifest")
        dex = [item for item in apk.infolist() if re.fullmatch(r"classes\d*\.dex", item.filename)]
        if not 1 <= len(dex) <= 128 or len(dex) != int(summary[4]):
            raise ValueError("unexpected DEX count")
        abis = {name.split("/")[1] for name in apk.namelist()
                if re.fullmatch(r"lib/[^/]+/[^/]+\.so", name)}
        if abis != (set() if summary[5] == "-" else set(summary[5].split(", "))):
            raise ValueError("unexpected Android ABI list")
    return dict(status="manifest_only", package_id=summary[1], version_code=int(summary[2]),
                abis=sorted(abis), dex_files=len(dex), dex_bytes=sum(t.file_size for t in dex),
                manifest_bytes=manifests[0].file_size, signature_verified=False)


def android_rejection(stderr):
    """Only retain known diagnostic codes. Unverified fields are not signer metadata."""
    size = re.fullmatch(r'Error: "APK v2 unverified, RSA ([1-9]\d{0,4}) bits outside the 2048–4096 policy"\n?', stderr)
    if size:
        return dict(reason_code="key_policy", claimed_rsa_bits=int(size[1]))
    rejected = re.fullmatch(r'Error: "APK v2 unverified, (Invalid|Unsupported|NoV2)"\n?', stderr)
    if rejected:
        return dict(reason_code={"Invalid": "inconsistent", "Unsupported": "unsupported",
                                 "NoV2": "missing_v2"}[rejected[1]])
    return {}


def verify_android(path, reader, sha256):
    """Check the complete v2 signature, independent of the earlier manifest-only report."""
    result = subprocess.run([reader, "--signature-at", path], capture_output=True, text=True,
                            timeout=120, check=False)
    if result.returncode == 1 and not result.stdout:
        return dict(signature_verified=False, signature_status="not_accepted",
                    **android_rejection(result.stderr))
    match = re.fullmatch(r"APK v2 verified · Certificate SHA-256 ([a-f0-9]{64})\n"
                         r"File SHA-256 ([a-f0-9]{64})\n", result.stdout)
    if result.returncode or result.stderr or not match or match[2] != sha256:
        raise ValueError("APK v2 verification did not match the downloaded file")
    return dict(signature_verified=True, signature_status="v2", certificate_sha256=match[1])


def android_reference(path, apksigner, inspected):
    """Independent Android SDK reference, only for diagnostics in the host job.

    Do not treat the SDK result as permission to import or run a package.
    Reject ambiguous output, including duplicate lines in a certificate name.
    """
    result = subprocess.run([apksigner, "verify", "--verbose", "--print-certs", path],
                            capture_output=True, text=True, encoding="utf-8", errors="replace",
                            timeout=120, check=False)
    if result.returncode:
        return {"status": "not_verified"}

    lines = result.stdout.splitlines()
    def single(pattern):
        values = [m[1] for line in lines if (m := re.fullmatch(pattern, line))]
        if len(values) != 1:
            raise ValueError("unexpected Android SDK signature report")
        return values[0]

    if lines.count("Verifies") != 1 or single(r"Number of signers: ([1-9]\d*)") != "1":
        raise ValueError("expected one signer in the Android SDK report")
    v2 = single(r"Verified using v2 scheme \(APK Signature Scheme v2\): (true|false)") == "true"
    digest = single(r"Signer #1 certificate SHA-256 digest: ([a-fA-F0-9]{64})").lower()
    algorithm = single(r"Signer #1 key algorithm: (RSA|EC|DSA)")
    bits = int(single(r"Signer #1 key size \(bits\): ([1-9]\d{0,4})"))
    summary = dict(status="verified", v2=v2, algorithm=algorithm, bits=bits)
    if inspected["signature_verified"]:
        summary["certificate_match"] = digest == inspected["certificate_sha256"]
    return summary


# The shortest encoding in each reported DEX opcode family. The host
# reader checks the exact width without copying any application operand.
CREATE_NEXT = {
    "absent": 0, "unknown": 0,
    "nop": 1, "move": 1, "result": 1, "exception": 1, "return": 1,
    "const": 1, "const_wide": 2, "const_string": 2, "const_class": 2,
    "monitor_enter": 1, "monitor_exit": 1, "check_cast": 2, "instance_of": 2,
    "array_length": 1, "new_instance": 2, "new_array": 2, "filled_array": 3,
    "fill_array_data": 3, "throw": 1, "branch": 1, "compare": 2,
    "array_read": 2, "array_write": 2, "field_read": 2, "field_write": 2,
    "static_read": 2, "static_write": 2, "invoke": 3, "unary": 1,
    "binary": 1, "invoke_polymorphic": 4, "invoke_custom": 3,
    "method_handle": 2, "method_type": 2, "other": 1,
}


def android_attachment(path, reader, digest, files):
    """Fixed vocabulary only. This static reference grants no permissions."""
    result = subprocess.run([reader, "--attachment-reference", digest, path],
                            capture_output=True, text=True, timeout=120, check=False)
    match = re.fullmatch(
        r"Static APK reference only: min=(\d{1,10}) dex=(\d{1,2}) "
        r"attach=(inherited|other|super_only|super_(?:androidx|support)_(?:self|context)) "
        r"file=(\d{1,2}) units=(\d{1,8}) create_file=(\d{1,2}) create_units=(\d{1,8}) "
        r"detail=([a-z_]{4,20}) create_start=([a-z_]{5,22}) create_prefix=(0|2|3|11|13) "
        r"create_next=([a-z_]{3,20})\n",
        result.stdout, re.ASCII)
    if result.returncode or result.stderr or not match:
        raise ValueError("unexpected Android attachment reference")
    minimum, count, body, slot, units, create, size, detail, start, prefix, following = match.groups()
    minimum, count, slot, units, create, size = map(int, (minimum, count, slot, units, create, size))
    if (minimum >= 1 << 32 or not 1 <= count == files <= 32 or max(slot, create) > count
            or (not slot) != (body == "inherited") or not slot and units or not create and size
            or max(units, size) > 8 << 20
            or body.startswith("super_") and units != (4 if body == "super_only" else 7)):
        raise ValueError("inconsistent Android attachment reference")
    # No source symbol or arbitrary detail can enter the report. Check
    # consistency with the observed code width and the recognized hook.
    if body.startswith("super_"):
        valid = detail in {"application", "context_wrapper", "local_parent"}
    elif body == "inherited":
        valid = detail == "absent"
    else:
        valid = (detail in {"multiple", "access"}
                 or detail == "no_code" and units == 0
                 or detail == "width" and units not in {4, 7}
                 or detail == "installer" and units == 7
                 or units in {4, 7} and detail in {
                     "parameters", "tries", "tail", "dispatch", "registers", "member", "owner"})
    if not valid:
        raise ValueError("inconsistent Android attachment detail")
    widths = {"inherited": 0, "other": 0, "receiver": 2, "super": 3,
              "receiver_context_super": 11, "receiver_catch_super": 13}
    prefix = int(prefix)
    if (widths.get(start) != prefix or (not create) != (start == "inherited")
            or (following == "absent") != (not create) or following == "unknown" and start != "other"
            or following not in CREATE_NEXT or size - prefix < CREATE_NEXT[following]
            or prefix and size < 4):
        raise ValueError("inconsistent Android creation reference")
    return dict(min_sdk=minimum or None, dex_files=count, hook=body, hook_detail=detail, hook_dex=slot or None,
                hook_units=units, on_create_dex=create or None, on_create_units=size,
                on_create_start=start, on_create_prefix=prefix, on_create_next=following)


def inspect(app, report, reader, cache=None, output=None, builder=None, apksigner=None,
            attachment_reference=False):
    url, hosts, package = OFFICIAL[app]
    with tempfile.TemporaryDirectory() as directory:
        root = Path(directory)
        if app == "yandex":
            index = root / "Packages.gz"
            report["index"] = download(url, hosts, index, INDEX)
            url, size, digest = yandex_entry(index)
        path = root / "release"
        limit = DISCORD_SIZE if output and app == "discord" else LIMIT
        result = report["download"] = download(url, hosts, path, limit)
        if app == "yandex":
            if result["bytes"] != size or result["sha256"] != digest:
                raise ValueError("vendor index and package disagree")
            report["index_match"] = True
            if os.environ.get("ORBITA_QA_WIDGET_MAPPING") == "1":
                import desktop_library_report
                report["widget"] = desktop_library_report.inspect(
                    path, YANDEX_SHA256, Path("target/release/examples/source_module"))
        if package:
            if output:
                profiles = {"yandex": ("yandex_browser.orbimg", YANDEX_SHA256),
                            "discord": ("discord.orbimg", DISCORD_SHA256)}
                if app not in profiles or not cache or output.name != profiles[app][0]:
                    raise ValueError("invalid private image profile")
                if result["sha256"] != profiles[app][1] or (app == "discord" and result["bytes"] != DISCORD_SIZE):
                    raise ValueError("review this package version before importing its code")
            return inspect_deb(path, package, cache, output, builder)
        if app == "telegram-linux":
            return desktop(path)
        inspected = android(path, reader)
        inspected.update(verify_android(path, reader, result["sha256"]))
        if inspected["signature_verified"]:
            inspected["status"] = "verified_v2"
        if apksigner is not None:
            # Keep Orbita's result even if an unavailable SDK or an unexpected
            # tool report causes this diagnostic job to fail.
            report["inspection"] = inspected
            sdk = inspected["android_sdk"] = android_reference(path, apksigner, inspected)
            attachment = None
            if (attachment_reference and sdk.get("status") == "verified" and sdk.get("v2")
                    and (not inspected["signature_verified"] or sdk.get("certificate_match"))):
                # The host reader checks SHA-256 of its private snapshot before
                # inspecting any DEX. Keep its report outside Orbita's verdict.
                attachment = android_attachment(path, reader, result["sha256"], inspected["dex_files"])
            with path.open("rb") as stream:
                if hashlib.file_digest(stream, "sha256").hexdigest() != result["sha256"]:
                    raise ValueError("APK changed during reference verification")
            if attachment is not None:
                inspected["attachment_reference"] = attachment
        return inspected


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("app", choices=OFFICIAL)
    parser.add_argument("--report", required=True, type=Path)
    parser.add_argument("--probe-index", type=Path,
                        help="private list of shipped .so names for an offline Yandex diagnostic kernel")
    parser.add_argument("--reader", type=Path, default=Path("target/release/examples/inspect-apk"))
    parser.add_argument("--apksigner", type=Path,
                        help="absolute path to Android SDK apksigner for independent verification")
    parser.add_argument("--attachment-reference", action="store_true",
                        help="inspect the manifest Application hook after Android SDK v2 verification")
    parser.add_argument("--libraries", type=Path, help="folder for pinned amd64 desktop libraries")
    parser.add_argument("--output", type=Path, help="new yandex_browser.orbimg or discord.orbimg for a private test disk")
    parser.add_argument("--builder", type=Path, default=Path("target/release/orbita-build"))
    args = parser.parse_args(argv)
    if args.probe_index is not None and (args.app != "yandex" or not args.output):
        parser.error("--probe-index requires yandex and --output")
    if args.apksigner is not None and (args.app != "telegram-android" or not args.apksigner.is_absolute()):
        parser.error("--apksigner requires telegram-android and an absolute path")
    if args.attachment_reference and args.apksigner is None:
        parser.error("--attachment-reference requires --apksigner")
    if args.libraries and args.app not in ("yandex", "discord"):
        parser.error("--libraries requires yandex or discord")
    if args.output and (args.app not in ("yandex", "discord") or not args.libraries):
        parser.error("--output requires yandex or discord with --libraries")
    report = dict(app=args.app, launched=False)
    try:
        report["inspection"] = inspect(args.app, report, args.reader, args.libraries, args.output,
                                       args.builder, args.apksigner, args.attachment_reference)
        if args.app == "telegram-android" and not report["inspection"].get("signature_verified"):
            raise ValueError("APK v2 signature was not accepted")
        if args.apksigner is not None:
            sdk = report["inspection"]["android_sdk"]
            if not sdk.get("v2") or not sdk.get("certificate_match"):
                raise ValueError("Android SDK did not confirm the same v2 signer")
        if args.output and report["inspection"].get("status") != "verified_image":
            raise ValueError("unable to build the verified private image")
        if args.probe_index is not None:
            value = yandex_inventory.probe_index(report, YANDEX_SHA256)
            with args.probe_index.open("x", encoding="ascii") as out:
                out.write(value)
    except (OSError, ValueError, URLError, EOFError, lzma.LZMAError, BadZipFile, tarfile.TarError,
            subprocess.SubprocessError) as error:
        report["failure"] = type(error).__name__
        if isinstance(error, ValueError):
            report["reason"] = str(error)[:160]
        if hasattr(error, "code"):
            report["status"] = error.code
    with args.report.open("x", encoding="utf-8") as out:
        json.dump(report, out, indent=2, ensure_ascii=True)
        out.write("\n")
    print(args.app, "static inspection" if "inspection" in report else "unavailable")
    return int("failure" in report)


if __name__ == "__main__":
    sys.exit(main())
