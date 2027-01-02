"""A known byte count does not imply that an Electron script executed."""
from hashlib import sha256
from io import BytesIO
import json
from pathlib import Path
import struct
import tempfile
import unittest
from unittest.mock import patch

import discord_asar_report as asar
import discord_client as client
import discord_client_release as bundle
from test_discord_client import package


def encode(header, body=b""):
    if isinstance(header, dict):
        header = json.dumps(header, separators=(",", ":")).encode()
    padding = bytes(-len(header) % 4)
    count = len(header) + len(padding)
    return struct.pack("<4I", 4, count + 8, count + 4, len(header)) + header + padding + body


def fixture(main="./dist/private.js"):
    manifest = json.dumps({"main": main}).encode()
    source = b"never read as code" * 65536
    tree = {"files": {
        "dist": {"files": {"private.js": {"offset": "0", "size": len(source)}}},
        "package.json": {"offset": str(len(source)), "size": len(manifest)},
        "local": {"unpacked": True, "size": 1024},
        "alias": {"link": "dist/private.js"},
    }}
    return encode(tree, source + manifest), len(source), len(manifest)


def pin(raw):
    return len(raw), sha256(raw).hexdigest()


class StaticArchive(unittest.TestCase):
    def test_context_reports_only_approved_names_and_preserves_real_word_boundaries(self):
        import discord_asar_context as context
        prefix = b"unapprovedSensitiveName getPath("
        body = b"discord_desktop_core"
        entry = (prefix + body + b")" + b" " * 96 + b"modulesPath (" + b" " * 728
                 + b"updater.node secret")
        result = context.nearby(memoryview(entry))
        seen = result["discord_desktop_core"]
        self.assertEqual(seen, dict(sites=1, clipped=False, close=["getPath"], wider=["modulesPath"]))
        self.assertNotIn("secret", json.dumps(result))
        self.assertNotIn("Sensitive", json.dumps(result))
        self.assertFalse(context.nearby(b"xglobalPaths discord_desktop_core.js \xffmodulesPath updater.node.old"))
        cut = context.nearby(body + b" " * (768 - 5) + b"startOther")
        self.assertEqual(cut["discord_desktop_core"]["wider"], [])

    def test_context_caps_sites_and_uses_utf16_for_the_reference_column(self):
        import discord_asar_context as context
        many = context.nearby(b"crashReporter.start() " * 40)["crashReporter"]
        self.assertEqual((many["clipped"], many["sites"], many["close"]), (True, 32, ["start"]))
        prefix = b"\n" * 9 + ("🙂" * 500 + " " * 13535).encode()
        entry = prefix + b'require("discord_desktop_core");' + b" " * 128 + b"getPath"
        self.assertEqual(context.nearby(entry)["reference_site"], ["discord_desktop_core", "require"])
        self.assertNotIn("reference_site", context.nearby(prefix + b"\xff discord_desktop_core"))
        self.assertNotIn("reference_site", context.nearby(b"discord_desktop_core"))

    def test_context_stays_within_the_pinned_main_entry(self):
        prefix = b"crashReporter"
        body = b'globalPaths.unshift("modules")'
        manifest = b'{"main":"main.js","value":"updater.node"}'
        files = {"other": {"offset": "0", "size": len(prefix)},
                 "main.js": {"offset": str(len(prefix)), "size": len(body)},
                 "package.json": {"offset": str(len(prefix) + len(body)), "size": len(manifest)}}
        raw = encode({"files": files}, prefix + body + manifest)
        with patch.object(bundle, "ARCHIVE_PIN", pin(raw)):
            report = asar.inspect(BytesIO(raw[20:]), raw[:20], len(raw))
        context = report["layout"]["main_context"]
        self.assertEqual(set(context), {"globalPaths"})
        self.assertEqual(context["globalPaths"]["close"], ["unshift", "modules"])

    def test_layout_uses_absolute_byte_ranges_and_handles_an_entry_larger_than_one_mib(self):
        raw, body, meta = fixture()
        prefix = len(raw) - body - meta
        with patch.object(bundle, "ARCHIVE_PIN", pin(raw)):
            result = asar.inspect(BytesIO(raw[20:]), raw[:20], len(raw))
        self.assertEqual(result, dict(bytes=len(raw), sha256=pin(raw)[1], layout=dict(
            prefix_bytes=prefix, packed_files=2, manifest=dict(offset=prefix + body, bytes=meta),
            main=dict(offset=prefix, bytes=body),
            main_literals=dict(electron=[], events=[], runtime=[], system_api=[], resources=[],
                               module_files=[], module_api=[], path_names=[]))))
        self.assertGreater(body, 1 << 20)
        for detail in ("private", "dist", "alias", "local", "never read"):
            self.assertNotIn(detail, json.dumps(result))

    def test_only_whole_fixed_names_within_the_selected_main_range(self):
        # A conflicting header name, neighboring files and metadata must
        # never contribute. The first and last bytes are both in scope.
        source = (b'BrowserWindow() app.whenReady() "ready-to-show" /* BrowserWindow */ '
                  b'process.nextTick() "/safe/updater.node" arbitrary_private_text WebAssembly')
        before, after = b"loadURL", b"getPath"
        manifest = b'{"main":"showErrorBox","other":"setImmediate"}'
        at = len(before) + len(source)
        raw = encode({"files": {
            "libffmpeg.so": {"offset": "0", "size": len(before)},
            "showErrorBox": {"offset": str(len(before)), "size": len(source)},
            "did-finish-load": {"offset": str(at), "size": len(after)},
            "package.json": {"offset": str(at+len(after)), "size": len(manifest)},
        }}, before + source + after + manifest)
        with patch.object(bundle, "ARCHIVE_PIN", pin(raw)):
            report = asar.inspect(BytesIO(raw[20:]), raw[:20], len(raw))
        self.assertEqual(report["layout"]["main_literals"], dict(
            electron=["BrowserWindow", "whenReady"], events=["ready-to-show"],
            runtime=["WebAssembly", "nextTick"], system_api=[], resources=["updater.node"],
            module_files=[], module_api=[], path_names=[]))
        for hidden in ("safe", "private", "showErrorBox", "libffmpeg.so", "loadURL", "getPath"):
            self.assertNotIn(hidden, json.dumps(report))

    def test_identifier_suffixes_file_extensions_and_non_ascii_neighbors_are_not_literals(self):
        body = (b'$BrowserWindow _getPath getAppPath0 getPath$ isReady1 app.isReadyOther '
                b'\xc3\xa9whenReady loadFile\xc3\xa9 WEBASSEMBLY WebAssemblyTest '
                b'updater.node.bak other-updater.node appXasar myapp.asar '
                b'almost-ready-to-show window-all-closed-other')
        self.assertFalse(any(asar._literals(body).values()))

    def test_fixed_names_are_reported_once_in_catalogue_order(self):
        for kind, names in asar._LITERAL_GROUPS.items():
            body = b" ".join(x.encode("ascii") for x in reversed(names))
            groups = asar._literals(body + b" " + body)
            self.assertEqual(groups[kind], list(names))
            self.assertEqual(sum(map(len, groups.values())), len(names))

    def test_module_location_matches_only_closed_names_and_reports_no_values(self):
        source = (b'process.env.NODE_PATH="private-location" module._initPaths() "userData" '
                  b'"/unused/modules/discord_desktop_core/index.js" "installed.json" '
                  b'XDG_CONFIG_HOME_EXTRA MY_DISCORD_CONFIG_PATH my-installed.json '
                  b'core.asar.bak other-node_modules requireXresolve ../node_modules-old')
        names = asar._literals(source)
        self.assertEqual(names["module_files"], ["discord_desktop_core", "index.js", "installed.json", "modules"])
        self.assertEqual(names["path_names"], ["NODE_PATH"])
        self.assertEqual(names["module_api"], ["_initPaths", "userData"])
        for hidden in ("private-location", "unused", "MY_DISCORD_CONFIG_PATH", "node_modules"):
            self.assertNotIn(hidden, json.dumps(names))

    def test_system_names_are_only_fixed_literals_and_do_not_call_the_guest(self):
        import discord_asar_context as context
        body = (b'os.networkInterfaces() privateValue os.userInfo() /* whenReady */ '
                b'prefix_cpus hostname2 $getgid process.geteuid() "cpu"')
        result = asar._literals(body)
        self.assertEqual(result["system_api"], ["networkInterfaces", "userInfo", "geteuid"])
        sites = context.nearby(body)
        self.assertEqual(set(sites), {"networkInterfaces", "userInfo", "whenReady"})
        self.assertEqual(sites["networkInterfaces"]["close"], ["userInfo", "whenReady", "geteuid"])
        self.assertNotIn("privateValue", json.dumps((sites, result)))
        self.assertEqual(len(context.WORDS), len(set(context.WORDS)))

    def test_pin_is_verified_before_any_internal_parsing(self):
        raw = fixture()[0]
        with patch.object(bundle, "ARCHIVE_PIN", pin(raw)), patch.object(asar, "_layout") as layout:
            for value, size in [(raw, len(raw)+1), (raw[:-1], len(raw)), (raw+b"!", len(raw)),
                                (raw[:-1]+b"!", len(raw))]:
                with self.assertRaises(ValueError):
                    asar.inspect(BytesIO(value[20:]), value[:20], size)
            layout.assert_not_called()

    def test_no_following_links_external_files_paths_or_import_fallbacks(self):
        for name in ("alias", "local", "../dist/private.js", "/dist/private.js", "dist/private", 42, None):
            layout = asar._layout(fixture(name)[0])
            self.assertNotIn("main", layout)
            self.assertNotIn("main_literals", layout)
        self.assertNotIn("manifest", asar._layout(encode({"files": {}})))

    def test_rejects_invalid_framing_invalid_objects_and_duplicate_keys(self):
        valid = encode({"files": {}})
        for offset in (0, 4, 8, 12):
            with self.assertRaises(ValueError):
                asar._layout(valid[:offset] + bytes(4) + valid[offset+4:])
        for raw in (valid[:15], valid[:-1], encode(b"[]"), encode(b"broken"), encode(b'{"files":1,"files":{}}'),
                    encode(b"\xff"), encode({"files": {}})[:-1]+b"!"):
            with self.assertRaises(ValueError):
                asar._layout(raw)

    def test_only_disjoint_owned_ranges_with_real_lengths_and_offsets_are_counted(self):
        ok = dict(offset="0", size=3)
        for bad in (dict(ok, size=True), dict(ok, size=-1), dict(ok, offset="01"),
                    dict(ok, offset=0), dict(ok, offset="3"), dict(ok, link="other"),
                    dict(ok, unpacked=True), dict(ok, unpacked=1), dict(ok, files={})):
            with self.assertRaises(ValueError):
                asar._layout(encode({"files": {"x": bad}}, b"abc"))
        for files in ({"x": ok, "y": ok}, {"..": ok}, {"x/y": ok}, {"x\\y": ok}, {"": ok}):
            with self.assertRaises(ValueError):
                asar._layout(encode({"files": files}, b"abc"))

    def test_manifest_tree_depth_and_padding_are_bounded(self):
        root = {"files": {}}
        for _ in range(33):
            root = {"files": {"child": root}}
        too_many = {"files": {str(i): {"offset": "0", "size": 0} for i in range(8193)}}
        too_large = {"files": {"package.json": {"offset": "0", "size": 131073}}}
        padded = encode(b'{"files":{}} ')
        for raw in (encode(root), encode(too_many), encode(too_large, bytes(131073)), padded[:-1]+b"!"):
            with self.assertRaises(ValueError):
                asar._layout(raw)

    def test_inventory_adds_the_layout_only_to_the_requested_static_report(self):
        raw = fixture()[0]
        pair = ("files/libffmpeg.so", b"\x7fELF"+bytes(32)), ("files/resources/app.asar", raw)
        with (tempfile.TemporaryDirectory() as work, patch.object(bundle, "ARCHIVE_PIN", pin(raw)),
              patch.object(client, "inspect_image", return_value={}), patch.object(client.module, "inspect")):
            baseline = client.inventory(package(*pair), Path(work))
            result = client.inventory(package(*pair), Path(work), module_report=True)
            self.assertNotIn("layout", baseline["resources"][bundle.ARCHIVE])
            self.assertEqual(result["resources"][bundle.ARCHIVE]["layout"], asar._layout(raw))
            self.assertEqual(list(Path(work).iterdir()), [])
