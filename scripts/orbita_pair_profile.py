"""Strict v1 lab profile, immutable guest roles and private persistent volumes."""
from dataclasses import asdict, dataclass
import json
import os
from pathlib import Path
import stat
import struct

if __package__:
    from . import orbita_devices as radio, orbita_disk as disk, orbita_sensors as sensors
    from .orbita_nearby import SLOTS, _private
else:
    import orbita_devices as radio
    import orbita_disk as disk
    import orbita_sensors as sensors
    from orbita_nearby import SLOTS, _private

ROOT = Path(__file__).resolve().parent.parent
MIB = 1 << 20
KINDS = ("arm64", "phone", "desktop")
EFI = "x86_64-orbita-uefi/release/orbita-kernel.efi"
DEFAULT_IMAGES = {
    "arm64": ROOT / "target/orbita-phone-arm64.Image",
    "phone": ROOT / "target/orbita-vm-phone" / EFI,
    "desktop": ROOT / "target" / EFI,
}


def regular(path):
    meta = path.lstat()
    if (not stat.S_ISREG(meta.st_mode) or meta.st_nlink != 1
            or meta.st_uid != os.getuid()):
        raise ValueError(f"Expected a private regular file: {path}")
    return meta


def unique(pairs):
    data = {}
    for key, value in pairs:
        if key in data:
            raise ValueError("Duplicate JSON property")
        data[key] = value
    return data


def read_json(path):
    info = path.lstat()
    if not stat.S_ISREG(info.st_mode) or info.st_size > 64 * 1024:
        raise ValueError("Expected a regular JSON document no larger than 64 KiB")
    with path.open("rb") as source:
        body = source.read(64 * 1024 + 1)
    if len(body) != info.st_size:
        raise ValueError("The JSON document changed during read")
    return json.loads(body.decode("utf-8"), object_pairs_hook=unique)


def integer(value, low, high, name):
    if type(value) is not int or not low <= value <= high:
        raise ValueError(f"{name} must be {low}..{high}")
    return value


@dataclass(frozen=True)
class GuestProfile:
    kind: str
    image: str
    cpus: int
    ram_mib: int
    disk_mib: int
    battery: str
    sim: str
    signal: int
    sensors: str
    camera: bool

    def validate(self):
        if self.kind not in KINDS:
            raise ValueError("Choose arm64, phone or desktop")
        if (not isinstance(self.image, str) or not self.image or len(self.image) > 4096
                or not self.image.isprintable() or not Path(self.image).is_absolute()):
            raise ValueError("Expected an absolute guest Image or EFI path")
        integer(self.cpus, 1, 4, "cpus")
        integer(self.ram_mib, 384, 1024, "ram_mib")
        integer(self.disk_mib, 16, 256, "disk_mib")
        if not isinstance(self.battery, str) or not isinstance(self.sim, str):
            raise ValueError("Expected battery and sim strings")
        integer(self.signal, 0, 99, "signal")
        radio.Modem(self.battery, self.sim, self.signal)
        if (not isinstance(self.sensors, str) or self.sensors not in sensors.POSES
                or type(self.camera) is not bool):
            raise ValueError("Unknown sensor pose or bad camera flag")
        return self


def validate_profile(values):
    if not isinstance(values, dict) or set(values) != {"version", "usb", *SLOTS}:
        raise ValueError("Expected a pair profile with version, usb, a and b")
    integer(values["version"], 1, 1, "version")
    if type(values["usb"]) is not bool:
        raise ValueError("usb must be true or false")
    result = {}
    for slot in SLOTS:
        data = values[slot]
        if not isinstance(data, dict) or set(data) != set(GuestProfile.__annotations__):
            raise ValueError(f"Missing or unknown settings for guest {slot}")
        result[slot] = GuestProfile(**data).validate()
    return result


def settings(args):
    if args.profile:
        values = read_json(args.profile)
        if not isinstance(values, dict):
            raise ValueError("Expected a pair profile")
        for slot in SLOTS:
            data = values.get(slot)
            if not isinstance(data, dict) or data.get("kind") not in KINDS:
                raise ValueError("Expected roles for both VMs")
            if data.get("image", "") is None:
                data["image"] = str(DEFAULT_IMAGES[data["kind"]])
        validate_profile(values)
    else:
        values = {"version": 1, "usb": True}
        for slot in SLOTS:
            kind = getattr(args, slot) or "arm64"
            mobile = kind != "desktop"
            values[slot] = asdict(GuestProfile(
                kind, str(DEFAULT_IMAGES[kind]), 1, 512, 64,
                ("87" if slot == "a" else "61+") if mobile else "none",
                "4g" if mobile else "none", 18 if slot == "a" else 23,
                "portrait", False,
            ))
    if args.usb:
        values["usb"] = args.usb == "on"
    for slot in SLOTS:
        data = values[slot]
        if getattr(args, slot) not in (None, data["kind"]):
            raise ValueError("Role differs from the selected profile")
        image = getattr(args, slot + "_image")
        if image:
            data["image"] = str(image.absolute())
        if getattr(args, slot + "_camera"):
            data["camera"] = True
        for field, value in (("cpus", args.cpus), ("ram_mib", args.ram), ("disk_mib", args.disk)):
            if value is not None:
                data[field] = value
    validate_profile(values)
    return values


def directory(root):
    _private(root)
    # The deepest AF_UNIX path belongs to a private per-boot sensor socket.
    if len(os.fsencode(root.absolute() / "a/vm-01234567/sensors.sock")) >= 100:
        raise ValueError("Choose a shorter directory for the VM pair")


def provision(root, values):
    profiles = validate_profile(values)
    root.mkdir(mode=0o700, exist_ok=True)
    directory(root)
    if any(root.iterdir()):
        raise ValueError("Use a new empty directory. Existing disks are never reformatted.")
    for slot, profile in profiles.items():
        folder = root / slot
        folder.mkdir(mode=0o700)
        path = folder / "disk.img"
        disk.create(path, profile.disk_mib)
        path.chmod(0o600)
    with (root / "pair.json").open("x", encoding="utf-8") as out:
        json.dump(values, out, ensure_ascii=False, indent=2)
        out.write("\n")
    (root / "pair.json").chmod(0o600)


def check_disk(folder, profile):
    _private(folder)
    path = folder / "disk.img"
    info = regular(path)
    if info.st_size != profile.disk_mib * MIB or info.st_mode & 0o077:
        raise ValueError(f"Unexpected disk size or mode: {path}")
    with path.open("rb") as stream:
        header = stream.read(36)
    magic, version, sectors = struct.unpack_from("<8sII", header)
    checksum, = struct.unpack_from("<I", header, 32)
    if ((magic, version, sectors) != (b"ORBFS1\0\0", 1, profile.disk_mib * 2048)
            or checksum != sum(header[:32])):
        raise ValueError(f"Unrecognized OrbitaFS volume: {path}")
    return path


def load(root):
    directory(root)
    regular(root / "pair.json")
    values = read_json(root / "pair.json")
    profiles = validate_profile(values)
    for slot, profile in profiles.items():
        check_disk(root / slot, profile)
    return values, profiles
