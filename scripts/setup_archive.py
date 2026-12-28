"""Check the precise Orbita Setup ZIP against the media under test.

Only regular local archives produced by build-setup are inputs. No member
is extracted or executed. A digest here identifies bytes, not a signer.
"""
import hashlib
from zipfile import ZIP_DEFLATED, BadZipFile, ZipFile


IMAGE = "Orbita-Setup-x86_64.img"
FIRMWARE = ("BOOTX64.EFI", "DEMO.EFI", "SYSTEM.EFI")
BASE = {*FIRMWARE, IMAGE, "Orbita-Setup-USB.ps1", "Orbita-UsbTarget.ps1", "setup.md"}
MANIFEST = "SHA256SUMS"


def digest(path):
    """Hash one ordinary file without buffering a second copy of the image."""
    with path.open("rb") as reader:
        return hashlib.file_digest(reader, "sha256").hexdigest()


def manifest(checks):
    """Canonical SHA256SUMS bytes including an entry for the exact GPT image."""
    return "".join(f"{checks[name]}  {name}\n" for name in sorted(checks)).encode("ascii")


def verify(archive, media, *, expected=None):
    """Read back all members, then match the selected raw image and optional build digests."""
    if not all(p.is_file() and not p.is_symlink() for p in (archive, media)):
        raise ValueError("expected regular setup ZIP and image files")
    try:
        with ZipFile(archive) as bundle:
            names = bundle.namelist()
            entries = set(names)
            if len(entries) != len(names) or entries not in (BASE | {MANIFEST}, BASE | {MANIFEST, "Start.md"}):
                raise ValueError("invalid or repeated setup archive entries")
            checks = {}
            for item in bundle.infolist():
                name = item.filename
                limit = media.stat().st_size if name in (*FIRMWARE, IMAGE) else 2 * 1024**2
                if not 0 < item.file_size <= limit or item.flag_bits & 1:
                    raise ValueError(f"invalid setup member size or encoding: {name}")
                if name == MANIFEST:
                    continue
                with bundle.open(item) as reader:
                    checks[name] = hashlib.file_digest(reader, "sha256").hexdigest()
            if bundle.read(MANIFEST) != manifest(checks):
                raise ValueError("setup archive does not match SHA256SUMS")
            if expected is not None and checks != expected:
                raise ValueError("setup archive does not match the build")
            if checks[IMAGE] != digest(media):
                raise ValueError("setup archive contains a different USB image")
            return checks[IMAGE]
    except (BadZipFile, EOFError) as exc:
        raise ValueError(f"invalid setup archive: {exc}") from exc


def write(archive, files):
    """Build a new ZIP in a staging directory and check it before publication."""
    members = {path.name: path for path in files}
    if len(members) != len(files) or set(members) not in (BASE, BASE | {"Start.md"}):
        raise ValueError("incomplete or ambiguous setup kit")
    if any(path.is_symlink() or not path.is_file() for path in files):
        raise ValueError("expected regular setup components")
    checks = {name: digest(path) for name, path in members.items()}
    sums = archive.parent / MANIFEST
    with sums.open("xb") as stream:
        stream.write(manifest(checks))
    with ZipFile(archive, "x", compression=ZIP_DEFLATED, compresslevel=3) as bundle:
        for path in [*files, sums]:
            bundle.write(path, path.name)
    verify(archive, members[IMAGE], expected=checks)
    return sums
