"""Check the independent desktop client profile without a network or vendor binaries."""
from hashlib import sha256
import importlib.util
import io
from pathlib import Path
import runpy
import shutil
from types import SimpleNamespace
import tarfile
import tempfile
import unittest
from unittest.mock import patch

import desktop_release as release
import discord_client as client
import discord_client_release as bundle


TRIAL = runpy.run_path(str(Path(__file__).with_name("qemu-desktop-release.py")))
PROFILE = bundle.PROFILE


def pin(body):
    return len(body), sha256(body).hexdigest()


@unittest.skipUnless(importlib.util.find_spec("brotli"), "requires python3-brotli")
class ClientDelivery(unittest.TestCase):
    def setUp(self):
        self.root = Path(self.enterContext(tempfile.TemporaryDirectory()))
        self.app = b"unexecuted test input".ljust((1 << 20) + 1, b"0")
        self.asset = b"resource"
        self.archive = ("files/" + bundle.ARCHIVE, b"nonexecuted archive", 0o644)
        self.enterContext(patch.object(bundle, "ARCHIVE_PIN", pin(self.archive[1])))
        self.main = ("files/" + bundle.NAME, self.app, 0o755)
        self.data = ("files/locales/en-US.pak", self.asset, 0o644)
        self.assets = {"locales/en-US.pak": pin(self.asset)}
        table = sha256()
        for i in range(0, len(self.app), 4096):
            table.update(sha256(self.app[i:i+4096]).digest())
        self.enterContext(patch.multiple(bundle, PROGRAM=pin(self.app),
                                         PAGE_TABLE_SHA256=table.hexdigest(), ASSETS=self.assets))
        self.enterContext(patch.dict(release.DATA, {PROFILE: {"locales/en-US.pak": len(self.asset)}}))

    def pair(self):
        library = b"example private library".ljust(4096 + 9, b"s")
        table = b"".join(sha256(library[i:i+4096]).digest() for i in range(0, len(library), 4096))
        self.enterContext(patch.multiple(bundle, LIBRARY_PIN=pin(library),
                                         LIBRARY_TABLE_SHA256=sha256(table).hexdigest()))
        return ("files/" + bundle.LIBRARY, library, 0o644), table

    def addon(self):
        body = b"unexecuted private extension".ljust(2 * 4096 + 3, b"!")
        table = b"".join(sha256(body[i:i+4096]).digest() for i in range(0, len(body), 4096))
        self.enterContext(patch.multiple(bundle, ADDON_PIN=pin(body), ADDON_TABLE_SHA256=sha256(table).hexdigest()))
        return ("files/" + bundle.ADDON, body, 0o755), table

    def reporter(self):
        body = b"unexecuted reporting fixture".ljust(4 * 4096 + 9, b"!")
        table = b"".join(sha256(body[i:i+4096]).digest() for i in range(0, len(body), 4096))
        self.enterContext(patch.multiple(bundle, REPORTER_PIN=pin(body),
                                         REPORTER_TABLE_SHA256=sha256(table).hexdigest()))
        return ("files/" + bundle.REPORTER, body, 0o755), table

    def stage(self, *entries, resources=True, extra=0, origin=False, addon=False, reporter=False):
        import brotli
        raw = io.BytesIO()
        with tarfile.open(fileobj=raw, mode="w") as archive:
            for name, value, mode in entries:
                info = tarfile.TarInfo(name)
                info.mode = mode
                if isinstance(value, bytes):
                    info.size = len(value)
                    archive.addfile(info, io.BytesIO(value))
                else:
                    info.type, info.linkname = value
                    archive.addfile(info)
        compressed = brotli.compress(raw.getvalue(), quality=1)
        size, digest = pin(compressed)

        def download(url, hosts, path, limit):
            self.assertEqual((url, hosts, limit), (client.URL, (client.HOST,), client.PACKED))
            path.write_bytes(compressed)
            return dict(host=client.HOST, bytes=size, sha256=digest)

        spec = (digest, size, bundle.NAME, len(self.app))
        with patch.object(client.upstream, "download", download), patch.object(client, "SHA256", digest), \
                patch.object(bundle, "PACKED", size + extra), patch.dict(release.PROGRAMS, {PROFILE: spec}):
            return release.download(PROFILE, self.root, resources=resources, origin=origin,
                                    addon=addon, reporter=reporter)

    def test_extension_requires_an_opt_in_and_the_sealed_pair_from_the_same_package(self):
        media, _ = self.pair()
        addon, table = self.addon()
        entries = (self.main, self.data, media, self.archive, addon)
        with self.assertRaises(ValueError):
            self.stage(*entries, addon=True)
        program = self.stage(*entries, origin=True, addon=True)
        library = self.root / (bundle.NAME + ".tools") / bundle.LIBRARY
        sibling = library.with_name(bundle.ADDON)
        self.assertEqual(sibling.read_bytes(), addon[1])
        self.assertFalse(sibling.stat().st_mode & 0o111)
        self.assertEqual((self.root / bundle.ADDON_TABLE).read_bytes(), table)
        self.assertEqual(set(library.parent.iterdir()), {sibling, library})
        self.assertEqual(bundle.binding([program], sibling, addon=True), (sibling, bundle.ADDON_PATH))
        rows = release.resources_for(PROFILE, program, origin=True)
        key = "/programs/" + bundle.NAME
        pins = {key: pin(self.app), key + ".files/locales/en-US.pak": pin(self.asset),
                bundle.LIBRARY_PATH: pin(media[1]), key + ".files/" + bundle.ARCHIVE: pin(self.archive[1]),
                bundle.ADDON_PATH: pin(addon[1])}
        verify = TRIAL["verify_inputs"]
        spec = ("", 0, bundle.NAME, len(self.app))
        with patch.dict(release.PROGRAMS, {PROFILE: spec}):
            verify(pins, PROFILE, program, rows, origin=library, addon=sibling)
            for kwargs in [dict(origin=library), dict(addon=sibling), dict(origin=library, addon=library)]:
                with self.assertRaises(ValueError):
                    verify(pins, PROFILE, program, rows, **kwargs)
            sibling.chmod(0o755)
            with self.assertRaises(ValueError):
                verify(pins, PROFILE, program, rows, origin=library, addon=sibling)
            sibling.chmod(0o644)
            wrong = addon[1][:-1] + b"?"
            sibling.write_bytes(wrong)
            with self.assertRaises(ValueError):
                verify({**pins, bundle.ADDON_PATH: pin(wrong)}, PROFILE, program, rows,
                       origin=library, addon=sibling)
            sibling.unlink()
            sibling.symlink_to(library)
            with self.assertRaises(ValueError):
                verify(pins, PROFILE, program, rows, origin=library, addon=sibling)

    def test_reporter_is_bound_to_its_original_release_and_never_executable_on_host(self):
        child, table = self.reporter()
        name, body, mode = child
        media, _ = self.pair()
        addon, _ = self.addon()
        entries = (self.main, self.data, media, self.archive, addon)
        with self.assertRaises(ValueError):
            self.stage(*entries, child, origin=True, reporter=True)
        for changed in [(), (child, child), ((name, body, 0o644),), ((name, body, 0o4755),),
                        ((name, body[:-1] + b"?", mode),), ((name.upper(), body, mode),),
                        ((bundle.REPORTER, body, mode),), ((name, (tarfile.SYMTYPE, name), mode),)]:
            with self.assertRaises(ValueError):
                self.stage(*entries, *changed, origin=True, addon=True, reporter=True)
            self.assertFalse(any(self.root.iterdir()))
        with patch.object(bundle, "REPORTER_TABLE_SHA256", "0" * 64), self.assertRaises(ValueError):
            self.stage(*entries, child, origin=True, addon=True, reporter=True)
        program = self.stage(*entries, child, origin=True, addon=True, reporter=True)
        path = self.root / (bundle.NAME + ".tools") / bundle.REPORTER
        self.assertEqual(path.read_bytes(), body)
        self.assertEqual((self.root / bundle.REPORTER_TABLE).read_bytes(), table)
        self.assertFalse(path.stat().st_mode & 0o111)
        self.assertEqual(bundle.binding([program], path, reporter=True), (path, bundle.REPORTER_PATH))
        for target in [path.with_name(bundle.ADDON), path.with_name(bundle.LIBRARY)]:
            with self.assertRaises(ValueError):
                bundle.binding([program], target, reporter=True)
        path.chmod(0o755)
        with self.assertRaises(ValueError):
            bundle.binding([program], path, reporter=True)
        path.unlink()
        path.symlink_to(path.with_name(bundle.ADDON))
        with self.assertRaises(ValueError):
            bundle.binding([program], path, reporter=True)

    def test_unchanged_addon_control_omits_reporter_even_when_present(self):
        media, _ = self.pair()
        addon, _ = self.addon()
        child, _ = self.reporter()
        self.stage(self.main, self.data, media, self.archive, addon, child, origin=True, addon=True)
        self.assertFalse((self.root / (bundle.NAME + ".tools") / bundle.REPORTER).exists())
        self.assertFalse((self.root / bundle.REPORTER_TABLE).exists())

    def test_unchanged_origin_control_omits_addon_even_when_package_contains_it(self):
        media, _ = self.pair()
        addon, _ = self.addon()
        self.stage(self.main, self.data, media, self.archive, addon, origin=True)
        self.assertFalse((self.root / bundle.ADDON_TABLE).exists())
        self.assertFalse((self.root / (bundle.NAME + ".tools") / bundle.ADDON).exists())

    def test_addon_cannot_cross_the_wrapper_or_publish_unreviewed_code(self):
        media, _ = self.pair()
        addon, _ = self.addon()
        name, body, mode = addon
        for tail in [
            [], [addon, addon], [(name.upper(), body, mode)], [(bundle.ADDON, body, mode)],
            [("files/resources/" + bundle.ADDON, body, mode)], [(name, body[:-1], mode)],
            [(name, body, 0o644)], [(name, body, 0o4755)], [(name, body[:-1] + b"?", mode)],
            [(name, (tarfile.SYMTYPE, bundle.NAME), mode)],
        ]:
            with self.subTest(names=[entry[0] for entry in tail]), self.assertRaises(ValueError):
                self.stage(self.main, self.data, media, self.archive, *tail, origin=True, addon=True)
            self.assertFalse(list(self.root.iterdir()))
        with patch.object(bundle, "ADDON_TABLE_SHA256", "0" * 64), self.assertRaises(ValueError):
            self.stage(self.main, self.data, media, self.archive, addon, origin=True, addon=True)
        self.assertFalse(list(self.root.iterdir()))

    def test_one_private_library_with_two_distinct_build_only_page_tables(self):
        sibling, table = self.pair()
        program = self.stage(self.main, self.data, sibling, ("files/other.so", b"ignored", 0o644),
                             self.archive, origin=True)
        self.assertEqual((self.root / bundle.LIBRARY_TABLE).read_bytes(), table)
        self.assertEqual(pin((self.root / bundle.OWNER_TABLE).read_bytes()),
                         (257 * 32, bundle.PAGE_TABLE_SHA256))
        library = self.root / (bundle.NAME + ".tools") / bundle.LIBRARY
        self.assertEqual(library.read_bytes(), sibling[1])
        self.assertFalse(library.stat().st_mode & 0o111)
        rows = release.resources_for(PROFILE, program, origin=True)
        key = "/programs/" + bundle.NAME
        self.assertEqual(rows[-1][1], bundle.ARCHIVE)
        self.assertEqual(rows[-1][2].name, "client-archive")
        with self.assertRaises(ValueError):
            TRIAL["BUILD"]["resource_files"]([program], rows)
        self.assertEqual(rows[-1][2].read_bytes(), self.archive[1])
        pins = {key: pin(self.app), key + ".files/locales/en-US.pak": pin(self.asset),
                bundle.LIBRARY_PATH: pin(sibling[1]), key + ".files/" + bundle.ARCHIVE: pin(self.archive[1])}
        self.assertEqual([library], list(library.parent.iterdir()))
        self.assertEqual(bundle.binding([program], library), (library, bundle.LIBRARY_PATH))
        spec = ("", 0, bundle.NAME, len(self.app))
        verify = TRIAL["verify_inputs"]
        with patch.dict(release.PROGRAMS, {PROFILE: spec}):
            verify(pins, PROFILE, program, rows, origin=library)
            with self.assertRaises(ValueError):
                verify(pins, PROFILE, program, rows)
            with self.assertRaises(ValueError):
                verify({**pins, key + ".tools/extra.so": pin(sibling[1])}, PROFILE, program, rows, origin=library)
            with self.assertRaises(ValueError):
                verify(pins, PROFILE, program, [], origin=library)
            archive = rows[-1][2]
            changed = self.archive[1][:-1] + b"!"
            archive.write_bytes(changed)
            with self.assertRaises(ValueError):
                verify({**pins, key + ".files/" + bundle.ARCHIVE: pin(changed)},
                       PROFILE, program, rows, origin=library)
            archive.write_bytes(self.archive[1])
            library.chmod(0o755)
            with self.assertRaises(ValueError):
                verify(pins, PROFILE, program, rows, origin=library)
            library.chmod(0o644)
            changed = b"!" + sibling[1][1:]
            library.write_bytes(changed)
            with self.assertRaises(ValueError):
                verify({**pins, bundle.LIBRARY_PATH: pin(changed)}, PROFILE, program, rows, origin=library)
            library.unlink()
            library.symlink_to(program)
            with self.assertRaises(ValueError):
                verify(pins, PROFILE, program, rows, origin=library)

    def test_only_the_whole_pinned_archive_can_be_published_for_the_pair(self):
        sibling, _ = self.pair()
        name, body, mode = self.archive
        for entries in [
            [], [self.archive, self.archive], [(name.upper(), body, mode)], [(name, body, 0o755)],
            [(name, (tarfile.SYMTYPE, bundle.NAME), mode)], [(name, body[:-1] + b"!", mode)],
            [(name, body[:-1], mode)], [("files/app.asar", body, mode)], [(bundle.ARCHIVE, body, mode)],
        ]:
            with self.subTest(names=[entry[0] for entry in entries]), self.assertRaises(ValueError):
                self.stage(self.main, self.data, sibling, *entries, origin=True)
            self.assertFalse(list(self.root.iterdir()))

    def test_private_alias_duplicate_changed_mode_and_wrong_digest_are_not_published(self):
        sibling, _ = self.pair()
        name, body, mode = sibling
        for entries in [
            [], [sibling, sibling], [(name.upper(), body, mode)], [(name, body, 0o755)],
            [(name, (tarfile.SYMTYPE, bundle.NAME), mode)], [(name, (tarfile.LNKTYPE, bundle.NAME), mode)],
            [(name, body[:-1], mode)], [(name, b"X" + body[1:], mode)], [(bundle.LIBRARY, body, mode)],
        ]:
            with self.subTest(names=[item[0] for item in entries]), self.assertRaises(ValueError):
                self.stage(self.main, self.data, self.archive, *entries, origin=True)
            self.assertFalse(list(self.root.iterdir()))
        with patch.object(bundle, "LIBRARY_TABLE_SHA256", "0" * 64), self.assertRaises(ValueError):
            self.stage(self.main, self.data, self.archive, sibling, origin=True)
        self.assertFalse(list(self.root.iterdir()))
        for app, options in [
            (PROFILE, {}), ("discord", dict(resources=True)), ("yandex", dict(resources=True)),
            (PROFILE, dict(resources=True, tools=True)), (PROFILE, dict(resources=True, widget=True)),
        ]:
            with patch.object(client.upstream, "download") as fetch, self.assertRaises(ValueError):
                release.download(app, self.root, origin=True, **options)
            fetch.assert_not_called()

    def test_selected_program_and_read_only_data_only(self):
        program = self.stage(self.main, self.data, ("files/chrome-sandbox", b"exec", 0o755),
                             ("files/app.node", b"plugin", 0o755), ("files/resources/app.asar", b"JS", 0o644))
        self.assertEqual(program.read_bytes(), self.app)
        self.assertFalse(program.stat().st_mode & 0o111)
        rows = release.resources_for(PROFILE, program)
        self.assertEqual(len(rows), 1)
        self.assertEqual(rows[0][2].read_bytes(), self.asset)
        self.assertEqual({p.name for p in self.root.iterdir()}, {bundle.NAME, bundle.NAME + ".files"})
        key = TRIAL["BUILD"]["program_path"](program)
        [(_, path)] = TRIAL["BUILD"]["resource_files"]([program], rows)
        pins = {key: pin(self.app), path: pin(self.asset)}
        spec = ("", 0, bundle.NAME, len(self.app))
        with patch.dict(release.PROGRAMS, {PROFILE: spec}):
            verify = TRIAL["verify_inputs"]
            verify(pins, PROFILE, program, rows)
            for changed in ({**pins, "/programs/other": pin(self.app)}, {key: pin(self.app)}):
                with self.assertRaises(ValueError):
                    verify(changed, PROFILE, program, rows)
            # A replacement cannot authorize itself by matching the FAT readback.
            for file, name in [(program, key), (rows[0][2], path)]:
                original = file.read_bytes()
                altered = bytes(len(original))
                file.write_bytes(altered)
                with self.assertRaises(ValueError):
                    verify({**pins, name: pin(altered)}, PROFILE, program, rows)
                file.write_bytes(original)

    @unittest.skipUnless(all(shutil.which(cmd) for cmd in ("mcopy", "mmd", "mkfs.fat")),
                         "needs mtools and dosfstools")
    def test_offline_boot_uses_its_own_fat_and_both_indexes(self):
        self.offline_boot(False)

    @unittest.skipUnless(all(shutil.which(cmd) for cmd in ("mcopy", "mmd", "mkfs.fat")),
                         "needs mtools and dosfstools")
    def test_usb_preserves_the_library_and_excludes_both_tables(self):
        self.offline_boot(True)

    @unittest.skipUnless(all(shutil.which(cmd) for cmd in ("mcopy", "mmd", "mkfs.fat")),
                         "needs mtools and dosfstools")
    def test_only_the_selected_extension_reaches_the_offline_fat(self):
        self.offline_boot(True, addon=True)

    @unittest.skipUnless(all(shutil.which(cmd) for cmd in ("mcopy", "mmd", "mkfs.fat")),
                         "needs mtools and dosfstools")
    def test_reporter_usb_contains_only_the_verified_siblings_and_no_network(self):
        self.offline_boot(True, addon=True, reporter=True)

    def offline_boot(self, origin, *, addon=False, reporter=False):
        from test_make_live_usb import sample_efi
        sibling, _ = self.pair()
        module, _ = self.addon()
        child, _ = self.reporter()
        program = self.stage(self.main, self.data, sibling, self.archive, module, child,
                             origin=origin, addon=addon, reporter=reporter)
        loader = self.root / "boot.efi"
        loader.write_bytes(sample_efi() + b"usb: protected BOT capacity=")
        for file, suffix in [("desktop.tar", ""), ("desktop.idx", "-index"),
                             ("extra.tar", "-extra"), ("extra.idx", "-extra-index")]:
            data = file.encode("ascii")
            (self.root / file).write_bytes(data)
            (self.root / f"source-desktop{suffix}.lock").write_text("%d %s\n" % pin(data))
        opts = SimpleNamespace(app=PROFILE, resources=True, offline_page=False, efi=loader,
                               updater_root=None, crashpad_root=None, widget=False,
                               origin_root=self.root if origin else None, origin_addon=addon,
                               origin_reporter=reporter,
                               system=self.root / "desktop.tar", index=self.root / "desktop.idx",
                               extra=self.root)
        image = self.root / "boot.img"
        build = TRIAL["BUILD"]

        def inspect(args, callback, **flags):
            self.assertIs(args, opts)
            self.assertTrue(flags["usb_boot"])
            self.assertFalse(flags["network"])
            args.pkg(image)
            with self.assertRaises(ValueError):
                args.pkg(image)
            target = "/programs/" + bundle.NAME
            self.assertEqual(build["readback"](image, target), pin(self.app))
            self.assertEqual(build["readback"](image, target + ".files/locales/en-US.pak"), pin(self.asset))
            if origin:
                self.assertEqual(build["readback"](image, bundle.LIBRARY_PATH), pin(sibling[1]))
                if addon:
                    self.assertEqual(build["readback"](image, bundle.ADDON_PATH), pin(module[1]))
                if reporter:
                    self.assertEqual(build["readback"](image, bundle.REPORTER_PATH), pin(child[1]))
                self.assertEqual(build["readback"](image, target + ".files/" + bundle.ARCHIVE),
                                 pin(self.archive[1]))
                self.assertEqual(program.read_bytes(), self.app)

        spec = ("", 0, bundle.NAME, len(self.app))
        boot = TRIAL["boot"]
        with patch.dict(boot.__globals__, run=inspect), \
                patch.dict(build["build"].__globals__, PROFILE=self.root, EXTRA_PROFILE=self.root), \
                patch.dict(release.PROGRAMS, {PROFILE: spec}):
            boot(opts, program)
        self.assertTrue(image.is_file())

    def test_program_only_and_no_launcher_tool(self):
        for extra in ({"tools": True}, {"crashpad": True}, {"widget": True}):
            with patch.object(client.upstream, "download") as fetch, self.assertRaises(ValueError):
                release.download(PROFILE, self.root, resources=True, **extra)
            fetch.assert_not_called()
        program = self.stage(self.main, self.data, resources=False)
        self.assertEqual(list(self.root.iterdir()), [program])
        self.assertEqual(program.read_bytes(), self.app)

    def test_bad_mode_alias_missing_member_or_changed_bytes_publish_nothing(self):
        a, d = self.main[0], self.data[0]
        for entries in [
                [self.main], [self.data], [self.main, self.data, self.data],
                [self.main, ("other/locales/en-US.pak", self.asset, 0o644)],
                [self.main, ("files/../locales/en-US.pak", self.asset, 0o644)],
                [(a, self.app, 0o644), self.data], [(a, self.app, 0o4755), self.data],
                [(a, (tarfile.SYMTYPE, "other"), 0o755), self.data],
                [self.main, (d, (tarfile.LNKTYPE, a), 0o644)],
                [self.main, (d, self.asset, 0o755)], [self.main, (d, b"modified", 0o644)],
                [(a, self.app[:-1] + b"x", 0o755), self.data]]:
            with self.subTest(names=[p[0] for p in entries]), self.assertRaises(ValueError):
                self.stage(*entries)
            self.assertEqual(list(self.root.iterdir()), [])

    def test_no_unapproved_table_length_or_output_alias(self):
        with patch.object(bundle, "PAGE_TABLE_SHA256", "0" * 64), self.assertRaises(ValueError):
            self.stage(self.main, self.data)
        with patch.object(client, "unpack") as unpack, self.assertRaises(ValueError):
            self.stage(self.main, self.data, extra=1)
        unpack.assert_not_called()
        self.assertEqual(list(self.root.iterdir()), [])
        target = self.root / "target"
        target.write_bytes(b"keep")
        (self.root / bundle.NAME).symlink_to(target)
        with self.assertRaises(FileExistsError):
            self.stage(self.main, resources=False)
        self.assertEqual(target.read_bytes(), b"keep")

    def test_selected_names_can_be_at_the_root_without_a_host_prefix(self):
        program = self.stage(("./" + bundle.NAME, self.app, 0o755), ("locales/en-US.pak", self.asset, 0o644))
        self.assertEqual(program.read_bytes(), self.app)


class AddonWorkflow(unittest.TestCase):
    def test_reporter_is_an_explicit_extension_of_the_offline_addon(self):
        workflow = Path(__file__).resolve().parents[1] / ".github/workflows/desktop-release.yml"
        source = workflow.read_text()
        block = source.split("      origin_reporter:\n", 1)[1].split("      client_jitless:", 1)[0]
        self.assertIn("type: boolean", block)
        self.assertIn("default: false", block)
        check = 'if [[ "${{ inputs.origin_reporter }}" == true ]]; then'
        gate, build, mount = [part.split(" fi", 1)[0] for part in source.split(check)[1:]]
        self.assertIn('"${{ inputs.origin_addon }}" == true', gate)
        self.assertIn("mode=--with-origin-reporter", build)
        self.assertIn("features+=,desktop-usb-origin-reporter", build)
        self.assertIn('export ORBITA_ORIGIN_REPORTER_PAGES="$bin/reporter.pages"', build)
        self.assertIn("options+=(--origin-reporter)", mount)

    """The optional module must be selected together for extraction, EFI and FAT."""

    def test_longer_observation_only_follows_offline_client_with_retained_files(self):
        workflow = Path(__file__).resolve().parents[1] / ".github/workflows/desktop-release.yml"
        source = workflow.read_text()
        block = source.split("      origin_watch:\n", 1)[1].split("      origin_addon:", 1)[0]
        self.assertIn("type: boolean", block)
        self.assertIn("default: false", block)
        check = 'if [[ "${{ inputs.origin_watch }}" == true ]]; then'
        self.assertEqual(source.count(check), 2)
        gate, mount = [part.split(" fi", 1)[0] for part in source.split(check)[1:]]
        for key, expect in (("app", "discord-client"), ("resources", "true"), ("reexec", "true"),
                            ("tool_network", "false"), ("tools", "false")):
            self.assertIn('"${{ inputs.' + key + ' }}" == ' + expect, gate)
        self.assertIn('"$RETAIN_RESOURCES" == true', gate)
        self.assertIn("options+=(--origin-watch)", mount)
        self.assertEqual(source.count("--origin-watch"), 1)

    def test_offline_module_has_one_switch_and_requires_its_original_owner(self):
        workflow = Path(__file__).resolve().parents[1] / ".github/workflows/desktop-release.yml"
        source = workflow.read_text()
        block = source.split("      origin_addon:\n", 1)[1].split("      client_jitless:", 1)[0]
        self.assertIn("type: boolean", block)
        self.assertIn("default: false", block)
        check = 'if [[ "${{ inputs.origin_addon }}" == true ]]; then'
        self.assertEqual(source.count(check), 3)
        gate, build, mount = [part.split(" fi", 1)[0] for part in source.split(check)[1:]]
        for key, expect in (("app", "discord-client"), ("resources", "true"), ("reexec", "true"),
                            ("tool_network", "false"), ("tools", "false")):
            self.assertIn('"${{ inputs.' + key + ' }}" == ' + expect, gate)
        self.assertIn('"$RETAIN_RESOURCES" == true', gate)
        self.assertIn("inputs.resources && inputs.resource_table && inputs.reexec && "
                      "!inputs.reuse_pair && !inputs.resource_pair", source)
        for option in ("mode=--with-origin-addon", "origin_features+=,source-origin-addon",
                       "features+=,desktop-usb-origin-addon",
                       'export ORBITA_ORIGIN_ADDON_PAGES="$bin/addon.pages"',
                       'export ORBITA_ORIGIN_ADDON="$bin/Discord.tools/updater.node"'):
            self.assertIn(option, build)
            self.assertEqual(source.count(option), 1)
        self.assertIn("options+=(--origin-addon)", mount)
        self.assertIn('options+=(--origin-root "$RUNNER_TEMP/discord-client-release")', source)


class Linkage(unittest.TestCase):
    def test_classifies_only_bounded_dynamic_strings_with_no_path_disclosure(self):
        with tempfile.TemporaryDirectory() as location:
            path = Path(location) / "image"
            strings = b"\0ld-linux-x86-64.so.2\0libc.so.6\0$ORIGIN\0/tmp/private\0"
            linker, libc = strings.index(b"ld-"), strings.index(b"libc.")
            origin, other = strings.index(b"$"), strings.index(b"/")
            span = dict(flags=4, offset=512, stored=len(strings), relative=4096)

            def probe(*tags, owner=span):
                fields = [(1, linker), (1, libc), (1, libc), (5, 4096), (10, len(strings)), *tags, (0, 0)]
                data = b"".join(client.source_layout.TAG.pack(*row) for row in fields)
                layout = dict(pie=True, spans=[owner], dynamic=dict(offset=0, bytes=len(data), needed=3))
                path.write_bytes(data.ljust(512, b"\0") + strings)
                return client.linkage(path, layout)

            self.assertEqual(probe((15, origin)), dict(needed=3, linker=1, repeated=1, rpath="origin",
                                                       flags_accepted=True, flags1_accepted=False,
                                                       runpath="absent", suffix_bytes=len(strings) - 1))
            self.assertTrue(probe((0x6FFFFFFB, 0x08000001))["flags1_accepted"])
            self.assertFalse(probe((30, 9))["flags_accepted"])
            self.assertEqual(probe((29, origin))["runpath"], "origin")
            result = probe((15, other))
            self.assertEqual(result["rpath"], "other")
            self.assertNotIn("private", repr(result))
            self.assertEqual(probe((15, len(strings)))["rpath"], "invalid")
            self.assertIsNone(probe((15, origin), (15, other)))
            self.assertIsNone(probe(owner=dict(span, flags=6)))
            self.assertIsNone(probe(owner=dict(span, stored=len(strings)-1)))
