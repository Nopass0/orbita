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
    "telegram-android": ("https://telegram.org/dl/android/apk", ("telegram.org",), None),
}
LIMIT = 512 << 20
INDEX = 8 << 20


def allowed(url, hosts):
    parsed = urlsplit(url)
    host = parsed.hostname or ""
    if (parsed.scheme != "https" or parsed.username is not None or parsed.password is not None
            or parsed.port not in (None, 443) or not re.fullmatch(r"[a-z0-9.-]+", host)
            or not any(host == base or host.endswith("." + base) for base in hosts)):
        raise ValueError("unexpected download origin")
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


def inspect_deb(path, name):
    report = {"missing_files": [], "missing_libraries": [], "library_packages": []}
    args = argparse.Namespace(deb=path, program=None, resource=[], helper=[], output=None, library_deb=[])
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
    with ZipFile(path) as apk:
        manifests = [item for item in apk.infolist() if item.filename == "AndroidManifest.xml"]
        if len(manifests) != 1 or not 0 < manifests[0].file_size <= 256 << 10:
            raise ValueError("invalid Android manifest")
        dex = [item for item in apk.infolist() if re.fullmatch(r"classes\d*\.dex", item.filename)]
        if not dex or len(dex) > 128:
            raise ValueError("unexpected DEX count")
        binary = apk.read(manifests[0])
    manifest = path.parent / "AndroidManifest.xml"
    with manifest.open("xb") as dest:
        dest.write(binary)
    result = subprocess.run([reader, "--manifest", manifest], capture_output=True, text=True,
                            timeout=30, check=True)
    if not re.search(r"^org\.telegram\.messenger(?:\.web)? ", result.stdout, re.M):
        raise ValueError("unexpected Android package")
    return dict(status="manifest_only", dex_files=len(dex), dex_bytes=sum(t.file_size for t in dex),
                manifest_bytes=len(binary), signature_verified=False)


def inspect(app, report, reader):
    url, hosts, package = OFFICIAL[app]
    with tempfile.TemporaryDirectory() as directory:
        root = Path(directory)
        if app == "yandex":
            index = root / "Packages.gz"
            report["index"] = download(url, hosts, index, INDEX)
            url, size, digest = yandex_entry(index)
        path = root / "release"
        result = report["download"] = download(url, hosts, path, LIMIT)
        if app == "yandex":
            if result["bytes"] != size or result["sha256"] != digest:
                raise ValueError("vendor index and package disagree")
            report["index_match"] = True
        if package:
            return inspect_deb(path, package)
        if app == "telegram-linux":
            return desktop(path)
        return android(path, reader)


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("app", choices=OFFICIAL)
    parser.add_argument("--report", required=True, type=Path)
    parser.add_argument("--reader", type=Path, default=Path("target/release/examples/inspect-apk"))
    args = parser.parse_args(argv)
    report = dict(app=args.app, launched=False)
    try:
        report["inspection"] = inspect(args.app, report, args.reader)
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
