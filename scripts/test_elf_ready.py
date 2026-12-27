"""Prepared ELF profile format, validation and timing with synthetic packages."""
import gzip
from hashlib import sha256
import io
import lzma
from pathlib import Path
import runpy
import tarfile
import unittest

ROOT = Path(__file__).resolve().parent
ready = runpy.run_path(str(ROOT / "elf_ready.py"))


def bundle(entries):
    target = io.BytesIO()
    with tarfile.open(fileobj=target, mode="w:gz") as stream:
        for name, data in entries:
            member = tarfile.TarInfo(name)
            member.size = len(data)
            stream.addfile(member, io.BytesIO(data))
    return target.getvalue()


def deb(data):
    def member(name, body):
        return (f"{name:<16}{'':32}{len(body):<10}`\n".encode("ascii")
                + body + (b"\n" if len(body) % 2 else b""))
    return (b"!<arch>\n" + member("debian-binary", b"2.0\n")
            + member("control.tar.gz", b"skip this")
            + member("data.tar.xz", lzma.compress(data)))


class Prepared(unittest.TestCase):
    def test_output_depends_on_catalog_order_and_authenticated_bodies_only(self):
        a = b"a" * 512
        b = b"b" * ready["CHUNK"]
        data = [("telegram", lzma.compress(a), "file.tar.xz"), ("deb", deb(b), "file.deb")]
        packages = [(name, len(raw), sha256(raw).hexdigest(), url) for name, raw, url in data]
        entries = [(f"archives/{name}", raw) for name, raw, _ in data]
        source = bundle([("test.args", b"outside"), *reversed(entries)])
        header, body = ready["prepare"](io.BytesIO(source), packages)
        self.assertEqual(header[:8], b"ORBRDY01")
        self.assertEqual(body, a+b)
        self.assertEqual(header[48:80], sha256(body[:ready["CHUNK"]]).digest())
        self.assertEqual(header[80:], sha256(body[ready["CHUNK"]:]).digest())
        pin = f"{len(body)} {sha256(header).hexdigest()}"
        stream = io.BytesIO()
        ready["write_image"](io.BytesIO(bundle(entries)), stream, packages, pin)
        self.assertEqual(stream.getvalue(), header + body)
        for invalid in [bundle(entries[:1]), bundle(entries * 2),
                        bundle([*entries, ("autorun", b"x")]),
                        bundle([(entries[0][0], bytes(len(entries[0][1]))), entries[1]])]:
            with self.assertRaises(ValueError):
                ready["prepare"](io.BytesIO(invalid), packages)
        stream = io.BytesIO()
        with self.assertRaises(ValueError):
            ready["write_image"](io.BytesIO(source), stream, packages, "stale pin")
        self.assertEqual(stream.getvalue(), b"")

    def test_no_other_debian_member_is_a_tar_input(self):
        for invalid in (b"", b"!<arch>\n", deb(b"")[:-9],
                        deb(b"x").replace(b"data.tar.xz", b"postinst.sh")):
            with self.assertRaises(ValueError):
                ready["deb_data"](invalid)
        with self.assertRaises(ValueError):
            ready["append_tar"](bytearray(), gzip.compress(b"unaligned"), "data.tar.gz")

    def test_measure_the_prepared_mount_only_in_its_desktop_profile(self):
        costs = runpy.run_path(str(ROOT / "qemu-elf.py"))["guest_timings"]
        msg = "[app] elf: ready profile=telegram count=67 bytes=354961776 mount_us=82311\r\n"
        self.assertEqual(costs("telegram-desktop", msg), dict(
            profile="telegram", prepared=True, count=67, bytes=354961776, mount_us=82311))
        for bad in (msg+msg, msg.replace("count=67", "count=66"), msg.replace("1776", "1777"),
                    msg + "[app] elf: packages count=0", msg + "[app] elf: browser engine=x"):
            with self.assertRaises(ValueError):
                costs("telegram-desktop", bad)
        with self.assertRaises(ValueError):
            costs("telegram-window", msg)

    def test_native_measurements_require_the_kernel_window_and_matching_exit(self):
        module = runpy.run_path(str(ROOT / "elf_telegram.py"))
        collect = module["native_measurements"]
        log = "\n".join(module["NATIVE_CHECKS"]).replace(
            "verified profile=telegram ", "verified profile=telegram files=1019 mount_ms=305")
        log += ("\nlinux: Telegram first elapsed_ms=1390 calls=1579 timers=20 enosys=0 "
                "clients=2 protocol_errors=0 frames=1 releases=0 notices=0 last=none\n")
        self.assertEqual(collect(log, False)["calls"], 1579)
        with self.assertRaises(ValueError):
            collect(log, True)
        log += ("linux: Telegram stop elapsed_ms=5200 calls=8945 timers=50 enosys=0 "
                "clients=2 protocol_errors=0 frames=22 releases=4 notices=0 last=none\n")
        log += "desktop job telegram exit=0 slices=320 pid=1\n"
        self.assertEqual(collect(log, True)["stop"]["calls"], 8945)
        self.assertEqual(collect(log, True)["files"], 1019)
        launched = "desktop: launcher requested telegram\n" + log
        self.assertEqual(collect(launched, True, True)["files"], 1019)
        for bad in (log, launched + "desktop: load terminal pid=1",
                    launched + "desktop: builtin terminal opened window=1"):
            with self.assertRaises(ValueError):
                collect(bad, True, True)
        for bad in (log.replace("clients=2", "clients=0"), log.replace("calls=1579", "calls=0"),
                    log.replace("sdk=0", "sdk=1"), log.replace("exit=0", "exit=139"),
                    log + "[app] elf:", log + "desktop: load elf pid=7",
                    log.replace("libraries=384", "libraries=383"), log.replace("source_files=0", "source_files=1"),
                    log.replace("enosys=0", "enosys=1", 1), log.replace("releases=4", "releases=3"),
                    log.replace("timers=50 enosys=0", "timers=50 enosys=1"),
                    log.replace("calls=8945", "calls=50"), log.replace("frames=22", "frames=1"),
                    log.replace("Telegram stop", "Telegram running"), log + log,
                    log.replace("errors=0", "errors=3"), log.replace("mount_ms=305", "mount_ms=1500")):
            with self.assertRaises(ValueError):
                collect(bad, True)
