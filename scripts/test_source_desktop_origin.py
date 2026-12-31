"""Independent profile for a four-load main and one literal private-library origin."""
from pathlib import Path
import platform
import runpy
import shutil
import struct
import tempfile
import unittest

import source_layout
import source_reader_probe as probe
from test_source_desktop_split import DIRECT, TABLE, TAGS, STRINGS, LENGTH, PREFIX, VERSIONS, GNU, split


NAMES = (*DIRECT, "libgtk-3.so.0", "libffmpeg.so")
ORIGIN = b"$ORIGIN\0"


def sample(path=ORIGIN, *, offset=LENGTH-8, tags=(15,), names=NAMES):
    """Unexecutable fixture with the original widths and a closed name set."""
    data = split(names)
    count = len(names) + len(TAGS)
    for i, code in enumerate(tags):
        struct.pack_into("<QQ", data, TABLE + (count+i) * 16, code, offset)
    width = 16 * (count + len(tags) + 1)
    struct.pack_into("<QQ", data, 64 + 6*56 + 32, width, width)
    if 0 <= offset < LENGTH:
        data[STRINGS+offset:STRINGS+offset+len(path)] = path
    return data.ljust((1 << 20) + 1, b"\0")


@unittest.skipUnless(platform.system() == "Linux" and platform.machine() == "x86_64"
                     and all(shutil.which(tool) for tool in ("as", "ld", "objcopy")),
                     "requires x64 GNU binutils")
class Origin(unittest.TestCase):
    def setUp(self):
        self.path = Path(self.enterContext(tempfile.TemporaryDirectory())) / "input"

    def inspect(self, data, *, origin=True):
        self.path.write_bytes(data)
        layout = source_layout.summarize(self.path)
        return probe.probe(self.path, layout, origin=origin)

    def test_checked_in_reader_matches_exact_reassembly(self):
        build = runpy.run_path(str(Path(__file__).with_name("build-source-plan.py")))
        binary = build["reader"](self.path.parent, desktop=True, origin=True)
        locked = Path(__file__).parent / "fixtures/source-command/origin-reader.orbimg.hex"
        self.assertEqual(locked.read_text("ascii").encode(), build["encode_hex"](binary))

    def test_standard_reader_and_private_profile_are_disjoint(self):
        for offset in (LENGTH - 8, PREFIX - 8, LENGTH - (3584 - (GNU - VERSIONS))):
            with self.subTest(offset=offset):
                data = sample(offset=offset)
                result = self.inspect(data)
                self.assertEqual(result["result"], "ranges", result)
                self.assertEqual(result["profile"], "origin")
                self.assertEqual(result["records"], 4)
                self.assertEqual(result["direct_imports"], 34)
                self.assertEqual(result["sequential_bytes"], 736)
                self.assertEqual(self.inspect(data, origin=False)["result"], "declined")
        self.assertEqual(self.inspect(sample(names=tuple(reversed(NAMES))))["result"], "ranges")

    def test_no_search_lists_aliases_directories_or_truncated_strings(self):
        for path in (b"\0", b"wrong\0", b"$ORIGIN/\0", b"$ORIGIN:/tmp\0", b"${ORIGIN}\0",
                     b"$ORIGINx\0", b"/tmp\0", b"$origin\0", b"../\0"):
            with self.subTest(path=path):
                self.assertEqual(self.inspect(sample(path, offset=PREFIX - 64))["result"], "declined")
        for offset in (0, LENGTH - 7, LENGTH, 1 << 32, LENGTH - (3585 - (GNU - VERSIONS))):
            with self.subTest(offset=offset):
                self.assertEqual(self.inspect(sample(offset=offset))["result"], "declined")
        for tags in [(), (29,), (15, 29), (15, 15), (15, 22), (15, 0x6ffffefc)]:
            with self.subTest(tags=tags):
                self.assertEqual(self.inspect(sample(tags=tags))["result"], "declined")

    def test_fixed_import_set_and_non_replayable_result(self):
        for names in (DIRECT, NAMES[:-1], NAMES[1:], (*NAMES, "libgtk-3.so.0"),
                      (*NAMES, "libfontconfig.so.1"), (*NAMES[:-1], "../libffmpeg.so")):
            with self.subTest(count=len(names)):
                self.assertEqual(self.inspect(sample(names=names))["result"], "declined")
        self.path.write_bytes(sample())
        spans = source_layout.summarize(self.path)["spans"]
        rows = b"".join(struct.pack("<5I", *(span[k] for k in ("relative", "offset", "stored", "memory", "flags")))
                        for span in spans)
        for profile, mask, origin in [(5, 1, True), (7, 0x7fffffc76f, False), (7, 0x7fffffc76e, True)]:
            header = probe.REPLY.pack(b"ORBRNG\x01\x01", 0x15020, 12, 4, profile)
            with self.assertRaises(ValueError):
                probe._reply(0, 736, header + rows + mask.to_bytes(8, "little"), 12, spans, origin=origin)

    def test_only_the_pinned_owner_receives_the_extra_static_report(self):
        from unittest.mock import patch
        from hashlib import sha256
        import discord_client as client
        import discord_client_release as bundle
        data = sample()
        self.path.write_bytes(data)
        pin = len(data), sha256(data).hexdigest()
        image = dict(name=bundle.NAME, role="program", executable_mode=True, bytes=pin[0],
                     sha256=pin[1], page_table_sha256="p"*64, layout=source_layout.summarize(self.path))
        with patch.object(bundle, "PROGRAM", pin), patch.object(bundle, "PAGE_TABLE_SHA256", "p"*64):
            for field, value in [("bytes", 42), ("role", "library"), ("executable_mode", False),
                                 ("sha256", "0"*64), ("page_table_sha256", "1"*64)]:
                with self.assertRaises(ValueError):
                    client.private_reader(self.path, image | {field: value})
            other = image | {"name": bundle.NAME.lower()}
            client.private_reader(self.path, other)
            self.assertNotIn("origin_reader", other)
            client.private_reader(self.path, image)
            self.assertEqual(image["origin_reader"]["result"], "ranges")
