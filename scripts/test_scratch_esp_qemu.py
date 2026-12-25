"""Opt-in guest test: boot a generated scratch GPT with a bounded FAT32 ESP."""
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import time
import unittest

from test_scratch_esp_guard import (
    END, IMAGE_SIZE, START, copy_fixture_extent, hash_range,
    plan_fixture_extent, read_fixture_tables, write_fixture_gpt,
)


def checked(*args):
    return subprocess.run(args, check=True, timeout=30, capture_output=True)


@unittest.skipUnless(os.environ.get("ORBITA_SCRATCH_ESP_BOOT") == "1",
                     "requires reference QEMU, OVMF and FAT tools")
class ReferenceEspBoot(unittest.TestCase):
    def test_boot_from_fixed_scratch_gpt(self):
        required = ("QEMU_BIN", "QEMU_DATA", "OVMF_CODE", "OVMF_VARS", "ORBITA_EFI")
        qemu, data, code, vars_template, efi = (
            Path(os.environ[key]).resolve(strict=True) for key in required
        )
        immutable = (code, vars_template, efi)

        def digest(path):
            return hash_range(path, 0, path.stat().st_size)

        for path in immutable:
            self.assertTrue(path.is_file(), f"expected a regular file: {path}")
        self.assertNotIn(",", str(code), "QEMU drive syntax requires a comma-free path")
        original = {p: digest(p) for p in immutable}
        with tempfile.TemporaryDirectory(prefix="orbita-esp-boot-") as name:
            root = Path(name)
            self.assertNotIn(",", name, "QEMU drive syntax requires a comma-free path")
            disk, fat, other, vars_file, serial = (
                root / leaf for leaf in ("scratch.img", "esp.fat", "neighbor.img",
                                         "vars.fd", "serial.log")
            )
            # All writable QEMU media originate inside this private directory.
            shutil.copyfile(vars_template, vars_file)
            with other.open("xb") as f:
                f.write(b"separate test disk")
                f.truncate(16 * 1024 * 1024)
            marker = b"unchanged data partition"
            with disk.open("xb") as f:
                write_fixture_gpt(f)
                f.seek(END + 4096)
                f.write(marker)
            with disk.open("rb") as target:
                plan = plan_fixture_extent(target)
            table = read_fixture_tables(disk)
            outside = (hash_range(disk, 0, START), hash_range(disk, END, IMAGE_SIZE))
            with fat.open("xb") as f:
                f.truncate(END - START)
            checked("mkfs.fat", "-F", "32", "-i", "53435241", str(fat))
            checked("mmd", "-i", str(fat), "::/EFI", "::/EFI/BOOT")
            checked("mcopy", "-i", str(fat), str(efi), "::/EFI/BOOT/BOOTX64.EFI")
            checked("fsck.fat", "-n", str(fat))
            with disk.open("r+b") as target:
                copy_fixture_extent(target, fat.read_bytes(), plan)
            embedded = f"{disk}@@{START}"
            readback = root / "readback.efi"
            checked("mcopy", "-i", embedded, "::/EFI/BOOT/BOOTX64.EFI", str(readback))
            self.assertEqual(digest(readback), original[efi])
            self.assertEqual(read_fixture_tables(disk), table)
            self.assertEqual((hash_range(disk, 0, START), hash_range(disk, END, IMAGE_SIZE)), outside)
            before = {disk: digest(disk), other: digest(other)}
            command = [str(qemu), "-L", str(data), "-machine", "q35", "-accel", "tcg",
                       "-cpu", "qemu64", "-m", "512", "-smp", "2", "-nic", "none",
                       "-display", "none", "-monitor", "none", "-no-reboot",
                       "-serial", f"file:{serial}", "-drive",
                       f"if=pflash,format=raw,readonly=on,file={code}", "-drive",
                       f"if=pflash,format=raw,file={vars_file}", "-device", "ich9-ahci,id=ahci"]
            for n, backing in enumerate((disk, other)):
                command.extend(("-drive", f"file={backing},if=none,id=sata{n},format=raw,snapshot=on",
                                "-device", f"ide-hd,drive=sata{n},bus=ahci.{n}"))
            log = root / "qemu.log"
            with log.open("wb") as errors, subprocess.Popen(command, stderr=errors) as guest:
                try:
                    deadline = time.monotonic() + 80
                    while guest.poll() is None and time.monotonic() < deadline:
                        if serial.exists():
                            journal = serial.read_bytes()
                            if b"gui first frame (software)" in journal:
                                self.assertRegex(
                                    journal, rb'BdsDxe: starting Boot[0-9A-F]+ "[^"]*" from '
                                    rb'[^\r\n]+/Sata\(0x0,0xFFFF,0x0\)'
                                )
                                self.assertIn(b"Orbita OS: UEFI entry reached", journal)
                                break
                        time.sleep(.2)
                    else:
                        self.fail("no first frame from generated GPT ESP: " +
                                  log.read_text(errors="replace")[-1000:])
                finally:
                    if guest.poll() is None:
                        guest.terminate()
                        try:
                            guest.wait(timeout=10)
                        except subprocess.TimeoutExpired:
                            guest.kill()
                            guest.wait(timeout=10)
            self.assertEqual({p: digest(p) for p in before}, before)
            self.assertEqual({p: digest(p) for p in original}, original)
            with disk.open("rb") as f:
                f.seek(END + 4096)
                self.assertEqual(f.read(len(marker)), marker)
            print(f"guest=software-first-frame serial={digest(serial)} "
                  f"scratch={before[disk]} neighbor={before[other]}")
