"""Static module records only, with a synthetic empty TLS template."""
from hashlib import sha256
from pathlib import Path
import struct
import tempfile
import unittest
from unittest.mock import patch

import discord_client as client
import discord_module_report as report
from test_discord_client import package


def sample(gap):
    source = bytearray(12288)
    records = [(1, 4, 0, 0, 512, 512, 4096), (1, 5, 4096, 4096, 16, 16, 4096),
               (1, 6, 8192, 8192, 128, 128, 4096), (2, 6, 8192, 8192, 64, 64, 8),
               (7, 4, 8192, 8192 - gap, 0, 16, 8)]
    struct.pack_into("<16sHHIQQQIHHH", source, 0, b"\x7fELF\x02\x01\x01", 3, 62, 1,
                     0, 64, 0, 0, 64, 56, len(records))
    for i, (code, flags, off, addr, stored, total, align) in enumerate(records):
        struct.pack_into("<II6Q", source, 64 + 56*i, code, flags, off, addr, addr, stored, total, align)
    source[4096:4104] = b"contents"
    return bytes(source)


def empty():
    """Two adjacent file ranges separated by one virtual page."""
    source = bytearray(sample(0))
    struct.pack_into("<II6Q", source, 120, 1, 5, 4096, 4096, 4096, 4096, 4096, 4096)
    for row in (2, 3):
        struct.pack_into("<QQ", source, 64 + 56*row + 16, 12288, 12288)
    return bytes(source)


class Modules(unittest.TestCase):
    def setUp(self):
        self.root = Path(self.enterContext(tempfile.TemporaryDirectory()))
        self.file = self.root / "sample"

    def approval(self, source):
        self.file.write_bytes(source)
        pin = (len(source), sha256(source).hexdigest())
        self.enterContext(patch.object(report, "PIN", pin))
        return dict(role="library", executable_mode=False, bytes=pin[0], sha256=pin[1],
                    needed=sorted(report.NEEDED))

    def test_addon_is_an_independent_exact_module_without_a_changed_header(self):
        body = sample(0)
        image = self.approval(body) | dict(executable_mode=True, page_table_sha256=report.ADDON_PAGES)
        with patch.object(report, "ADDON_PIN", report.PIN), \
                patch.object(report, "mapping", return_value={"result": "declined"}) as mapping:
            self.assertEqual(report.inspect_addon(self.file, image)["result"], "declined")
            mapping.assert_called_once_with(body, body, addon=True)
            for change in (dict(executable_mode=False), dict(role="program"),
                           dict(needed=[]), dict(page_table_sha256="0"*64)):
                with self.assertRaises(ValueError):
                    report.inspect_addon(self.file, image | change)
            self.file.write_bytes(body[:-1] + b"!")
            with self.assertRaises(ValueError):
                report.inspect_addon(self.file, image)
            mapping.assert_called_once()

    def test_pinned_addon_preserves_an_entry_within_the_same_rx_load(self):
        if not report.TOOL.is_file():
            self.skipTest("requires the source_module host reader")
        source = bytearray(sample(0))
        struct.pack_into("<Q", source, 24, 4097)
        body = bytes(source)
        image = self.approval(body) | dict(executable_mode=True, page_table_sha256=report.ADDON_PAGES)
        with patch.object(report, "ADDON_PIN", report.PIN):
            result = report.inspect_addon(self.file, image)
        self.assertEqual((result["result"], result["entry"]), ("mapped", 4097))
        self.assertEqual(result["source_sha256"], image["sha256"])
        self.assertEqual(self.file.read_bytes(), body)
        self.assertNotIn("contents", str(result))
        tool = report.subprocess.run([report.TOOL, "library"], input=body, capture_output=True, check=True)
        parse = report.desktop_library_report.mappings
        with self.assertRaises(ValueError):
            parse(body, tool.stdout)
        for offset in (8, 24, 64 + 28 + 4, 4096):
            module = bytearray(tool.stdout)
            module[offset] ^= 1
            with self.subTest(offset=offset), self.assertRaises(ValueError):
                parse(body, module, addon=True)
        for entry in (1, 4112, 8192, 4097 + (1 << 32)):
            module = bytearray(tool.stdout)
            struct.pack_into("<I", module, 8, entry & 0xffffffff)
            struct.pack_into("<Q", source, 24, entry)
            with self.subTest(entry=entry), self.assertRaises(ValueError):
                parse(source, module, addon=True)

    def test_addon_location_is_relative_to_the_pinned_owner_and_has_no_path(self):
        owner = Path("files/Discord")
        for folder, group in (("", "sibling"), ("resources", "resources"),
                              ("resources/app.asar.unpacked/private", "unpacked"),
                              ("resources/private", "nested_resources"), ("private", "other")):
            member = Path("files") / folder / report.ADDON
            row = report.addon_location(owner, member)
            self.assertEqual(row["group"], group)
            self.assertEqual(row["depth"], len(Path(folder).parts))
            self.assertNotIn("private", str(row))
            self.assertEqual(row["relative_sha256"],
                             sha256(member.relative_to("files").as_posix().encode()).hexdigest())
        for bad in ("outside/updater.node", "files/../updater.node", "files/libffmpeg.so"):
            with self.assertRaises(ValueError):
                report.addon_location(owner, Path(bad))

    def test_shape_excludes_contents_and_rejects_ambiguous_directories(self):
        for gap in (0, 16):
            shape = report.tls_shape(sample(gap))
            self.assertEqual(shape, dict(flags=4, stored=0, memory=16, alignment=8,
                                         file_gap=0, address_gap=gap, alignment_residue=0))
        source = sample(0)
        for offset, value in [(32, 0), (54, 0), (56, 99), (64, 7), (64+56*4, 4)]:
            with self.assertRaises(ValueError):
                report.tls_shape(source[:offset] + bytes([value]) + source[offset+1:])

    def test_wrong_hash_mode_or_imports_stop_before_reader(self):
        image = self.approval(sample(0))
        with patch.object(report.subprocess, "run") as tool:
            for field, value in [("role", "program"), ("executable_mode", True), ("bytes", 2),
                                 ("sha256", "0"*64), ("needed", ["libc.so.6"])]:
                with self.assertRaises(ValueError):
                    report.inspect(self.file, image | {field: value})
            self.file.write_bytes(sample(16))
            with self.assertRaises(ValueError):
                report.inspect(self.file, image)
            tool.assert_not_called()

    def test_exactly_one_selected_module(self):
        source = sample(0)
        entry = ("files/" + report.NAME, source)
        with patch.object(client, "inspect_image", return_value={}), \
                patch.object(report, "inspect", return_value={"result": "declined"}) as inspect:
            info = client.inventory(package(entry), self.root, module_report=True)
            self.assertEqual(info["images"][0]["module"]["result"], "declined")
            inspect.assert_called_once()
            for name in ["not-the-library.so", "another/" + report.NAME]:
                raw = package((name, source)) if name.startswith("not") else package(entry, (name, source))
                with self.assertRaises(ValueError):
                    client.inventory(raw, self.root, module_report=True)

    def test_addon_inventory_joins_only_one_matching_reviewed_owner(self):
        body = sample(0)
        program = ("files/Discord", body)
        library = ("files/" + report.NAME, body)
        addon = ("files/resources/" + report.ADDON, body)

        def owner(_, image):
            if image["name"] == "Discord":
                image["origin_reader"] = {}

        with (patch.object(client, "inspect_image", return_value={"layout": {}}),
              patch.object(client, "private_reader", side_effect=owner),
              patch.object(client, "linkage", return_value=None),
              patch.object(report, "inspect", return_value={}),
              patch.object(report, "inspect_addon", side_effect=lambda *_: {"result": "declined"})):
            data = client.inventory(package(addon, program, library), self.root, module_report=True)
            row = data["images"][0]["addon"]
            self.assertEqual(row["placement"]["group"], "resources")
            for entries in [(library, addon), (library, program, addon, ("files/" + report.ADDON, body)),
                            (library, program, ("other/" + report.ADDON, body))]:
                with tempfile.TemporaryDirectory() as work, self.assertRaises(ValueError):
                    client.inventory(package(*entries), Path(work), module_report=True)

    def test_checked_host_tool_never_executes_the_input(self):
        if not report.TOOL.is_file():
            self.skipTest("requires the source_module host reader")
        for gap, outcome in [(0, "mapped"), (16, "declined")]:
            image = self.approval(sample(gap))
            info = report.inspect(self.file, image)
            self.assertEqual(info["result"], outcome)
            self.assertEqual(info["tls"]["address_gap"], gap)
            self.assertNotIn("contents", repr(info))
            self.assertEqual(self.file.read_bytes(), sample(gap))
            if not gap:
                self.assertEqual(len(info["records"]), 5)
                self.assertEqual(info["source_sha256"], image["sha256"])
            else:
                self.assertNotIn("records", info)

    def test_zero_fill_anchor_is_tied_to_both_loads_and_an_empty_initializer(self):
        original = empty()
        at = 64 + 56*4 + 16
        candidate = report.empty_template(original)
        self.assertEqual(candidate[:at], original[:at])
        self.assertEqual(candidate[at+16:], original[at+16:])
        self.assertEqual(struct.unpack_from("<QQ", candidate, at), (12288, 12288))
        for field in [120+32, 120+40, 176+8, 176+16, 176+24, at-12, at-8, at, at+8, at+16, at+24, at+32]:
            changed = bytearray(original)
            changed[field] ^= 1
            with self.subTest(offset=field):
                self.assertIsNone(report.empty_template(bytes(changed)))

    def test_rejected_original_and_checked_candidate_have_separate_results(self):
        if not report.TOOL.is_file():
            self.skipTest("requires the source_module host reader")
        source = empty()
        result = report.inspect(self.file, self.approval(source))
        self.assertEqual(result["result"], "declined")
        proposal = result["empty_tls"]
        self.assertEqual(proposal["result"], "mapped")
        self.assertEqual(proposal["source_sha256"], sha256(source).hexdigest())
        self.assertEqual(proposal["records"][-1], (3, 1, 8192, 12288, 0, 16, 8))
        self.assertEqual(self.file.read_bytes(), source)
