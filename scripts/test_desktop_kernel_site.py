import hashlib
import json
from pathlib import Path
import struct
import tempfile
import unittest

import desktop_kernel_site as site


MAP = """Address  Size     Align Out     In      Symbol
00001000 00000060  4096 .text
00001000 0000001a    16         /private/orbita.rcgu.o:(.text)
00001000 00000000     0                 orbita_kernel::start
00001020 00000020    16         /private/owner.rcgu.o:(.text)
00001020 00000000     0                 <orbita_mm::Heap>::grow
00001033 00000000     0                 orbita_irq
00001040 00000020    16         /private/owner.rcgu.o:(.text)
00001040 00000000     0                 _RNvCshAlmfA9yhE3_13orbita_kernel10next_probe
00002000 00001000  4096 .rdata
"""
STOP = dict(kind="cpu", vector=6)


def image():
    data = bytearray(1024)
    data[:2] = b"MZ"
    struct.pack_into("<I", data, 60, 128)
    struct.pack_into("<4sHH12xH2xH66xH", data, 128, b"PE\0\0", 0x8664, 1, 240, 0x20b, 10)
    struct.pack_into("<8sIIII12xI", data, 392, b".text", 96, 0x1000, 512, 512, 0x60000020)
    data[544:546] = b"\x0f\x0b"
    return data


def log(rva="1020", live=True):
    row = "Orbita OS FAULT: #UD invalid opcode rip=0xcafe err=0x0 cs=0x8 rsp=0xabcd"
    if rva:
        row += " rva=0x"+rva
    if live:
        row += " code=0f 0b "+"40 "*14
    return "boot\r\n"+row+"\r\nstack=private data\r\n"


class FaultSite(unittest.TestCase):
    def test_demangled_name_is_bounded_and_anonymous(self):
        for raw, expected in [
            ("<orbita_mm::Heap<T> as core::ops::Drop>::drop", "orbita_mm::Heap::drop"),
            ("<orbita_mm::Heap>::grow", "orbita_mm::Heap::grow"),
            ("orbita_kernel::gui::poll::{closure#4}", "orbita_kernel::gui::poll"),
            ("core::ptr::drop_in_place::<alloc::vec::Vec<u8>>", "core::ptr::drop_in_place"),
            ("orbita_mm::alloc::h0011223344556677", "orbita_mm::alloc"),
            ("orbita_x86_64_syscall_entry", "orbita_x86_64_syscall_entry"),
        ]:
            self.assertEqual(site.function(raw), expected)
        for raw in ("private.dll", "/tmp/abc", "orbita_mm::owner/a", "orbita_mm::grow\r",
                    "orbita_mm::grow::0x123", "orbita_mm::id_aabbeeff11223344", "orbita_0123456789abcdef",
                    "orbita_mm::" + "x"*221, "orbita_mm::" + "<"*10000):
            self.assertIsNone(site.function(raw))

    def test_only_within_code_and_input_chunk(self):
        code = site.text_section(image())
        self.assertEqual(code, (0x1000, 96, 512))
        lookup = lambda n: site.linked_function(MAP.splitlines(), code, n)
        for n, name in [(0, "orbita_kernel::start"), (25, "orbita_kernel::start"), (26, None), (31, None),
                        (32, "orbita_mm::Heap::grow"), (50, "orbita_mm::Heap::grow"),
                        (51, "orbita_irq"), (63, "orbita_irq"), (64, None), (95, None)]:
            self.assertEqual(lookup(0x1000+n), name)
        extra = "00001020 00000000     0                 orbita_other\n"
        alias = MAP.replace("00001033", extra+"00001033")
        self.assertIsNone(site.linked_function(alias.splitlines(), code, 0x1021))
        for bad in ("", MAP.replace("00000060", "00000070"), MAP.replace("0000001a", "00000030")):
            with self.assertRaises(ValueError):
                site.linked_function(bad.splitlines(), code, 0x1021)

    def test_invalid_pe_never_selects_a_name(self):
        for index in (0, 60, 128, 132, 134, 148, 152, 220, 392, 404, 413, 431):
            data = image()
            data[index] ^= 255
            with self.subTest(index=index), self.assertRaises(ValueError):
                site.text_section(data)
        for n in (0, 63, 126, 210, 391, 430, 1023):
            with self.assertRaises(ValueError):
                site.text_section(image()[:n])

    def test_kernel_only_comparison_and_missing_instruction_bytes(self):
        run = lambda row: site.locate(row, STOP, image(), MAP.splitlines())
        self.assertEqual(run(log()), dict(region="text", function="orbita_mm::Heap::grow", ud2=True,
                                         image_match=False))
        self.assertTrue(run(log().replace("40 ", "00 "))["image_match"])
        self.assertIsNone(run(log(live=False))["ud2"])
        self.assertIsNone(run(log("1056"))["image_match"])
        self.assertEqual(run(log("1060")), dict(region="outside_text"))
        self.assertEqual(run(log("")), dict(region="unavailable"))
        for row in (log().replace("cs=0x8", "cs=0x2b"), "PANIC:\n"+log(), "Orbita OS FAULT: private user task"):
            with self.assertRaises(ValueError):
                run(row)

    def test_page_fault_reports_categories_only_even_without_a_code_dump(self):
        def locate(suffix, flags="10", page="cafe"):
            first = (f"Orbita OS FAULT: #PF page fault rip=0xcafe cr2=0x{page} err=0x{flags} "
                     "cs=0x8 rsp=0xabcd")
            return site.locate(first+suffix+"\r\n", dict(kind="cpu", vector=14), image(), MAP.splitlines())
        self.assertEqual(locate(" rva=below syscall_stack=edge"), dict(
            region="below_image", syscall_stack="edge", access="execute", cause="absent",
            same_code_page=True, near_stack=False))
        first = locate(" rva=0x1020 syscall_stack=inside", "3", "b000")
        self.assertEqual(first, dict(region="text", function="orbita_mm::Heap::grow", image_match=None,
                                     ud2=None, syscall_stack="inside", access="write",
                                     cause="protection", same_code_page=False, near_stack=True))
        self.assertEqual(locate("", "8")["cause"], "reserved")
        self.assertEqual(locate("", "0")["access"], "read")
        self.assertEqual(locate(" rva=below syscall_stack=0xcafe")["region"], "unavailable")
        self.assertNotIn("0x", json.dumps(first))
        self.assertNotIn("syscall_stack", locate(" syscall_stack=below"))
        self.assertEqual(locate(" rva=0x1060 syscall_stack=other")["region"], "outside_text")

    def test_dedicated_stack_exports_only_closed_categories(self):
        binary = image()
        binary[546:560] = bytes([0x40]) * 14
        struct.pack_into("<I", binary, 128 + 80, 0x5000)
        suffix = " syscall_stack=other boot_stack=inside gate_stack=other"

        def inspect(value, tags=suffix):
            return site.locate(log(value).replace(" code=", tags+" code="),
                               STOP, binary, MAP.splitlines())

        site_data = inspect("1020")
        self.assertTrue(site_data["image_match"])
        self.assertEqual(site_data["boot_stack"], "inside")
        self.assertEqual(site_data["gate_stack"], "other")
        self.assertNotIn("0x", json.dumps(site_data))
        self.assertEqual(inspect("4fff")["image_area"], "noncode")
        self.assertEqual(inspect("5000")["image_area"], "above")
        self.assertNotIn("image_area", inspect("5000", " syscall_stack=other"))
        for area in ("edge", "below", "other"):
            for gate in ("ist1", "ist2", "ist3", "ring0"):
                out = inspect("5010", f" syscall_stack=inside boot_stack={area} gate_stack={gate}")
                self.assertEqual((out["boot_stack"], out["gate_stack"]), (area, gate))
        for bad in (suffix+"0", suffix.replace("inside", "0xfeed"), suffix.rsplit(" ", 1)[0]):
            self.assertEqual(inspect("5001", bad), dict(region="unavailable"))

    def test_rechecks_boot_image_and_keeps_failed_status_without_exporting_private_log(self):
        with tempfile.TemporaryDirectory() as temp:
            proof = Path(temp)
            efi, link = proof/"boot.efi", proof/"private.lldmap"
            efi.write_bytes(image())
            link.write_text(MAP)
            (proof/"serial.log").write_text(log())
            output = proof/"results.json"
            pin = [1024, hashlib.sha256(image()).hexdigest()]
            report = dict(result="kernel_stopped", kernel_stop=STOP, media={"/EFI/BOOT/BOOTX64.EFI": pin})
            output.write_text(json.dumps(report))
            site.annotate(proof, efi, link)
            saved = output.read_text()
            self.assertEqual(json.loads(saved)["result"], "kernel_stopped")
            self.assertIn("orbita_mm::Heap::grow", saved)
            for private in ("0xcafe", "0xabcd", " rva=", " code=", "private", "stack=", "owner.rcgu", "0x1020"):
                self.assertNotIn(private, saved)
            efi.write_bytes(bytes(1024))
            with self.assertRaisesRegex(ValueError, "differs"):
                site.annotate(proof, efi, link)
            self.assertEqual(output.read_text(), saved)
