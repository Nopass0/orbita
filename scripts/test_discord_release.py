"""Offline checks of the Discord launcher profile. No vendor binaries are used."""
import contextlib
import hashlib
import io
import json
from pathlib import Path
import shutil
import tempfile
import unittest
from unittest.mock import patch

from test_deb_command import CODE, deb, record
import upstream_apps as apps


class Launcher(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.output = self.root / "discord.orbimg"
        self.package = self.root / "launcher.deb"
        self.result = dict(host="stable.dl2.discordapp.net", bytes=apps.DISCORD_SIZE,
                           sha256=apps.DISCORD_SHA256)

    def test_discord_uses_only_five_pinned_runtime_packages_and_two_explicit_roots(self):
        lock = Path(__file__).resolve().parents[1] / "tests/linux-packages/ports.lock"
        entries = list(apps.pinned_libraries(lock, apps.DISCORD_PACKAGES))
        self.assertEqual({url.rsplit("/", 1)[-1].split("_")[0] for _, _, url in entries},
                         {"libc6", "libgcc-s1", "libffi8", "libwayland-client0", "libxkbcommon0"})
        self.assertEqual(apps.DISCORD_DLOPEN, ("libwayland-client.so.0", "libxkbcommon.so.0"))
        self.assertFalse(any("/wayland/" in row[2] for row in apps.pinned_libraries(lock)))
        with self.assertRaisesRegex(ValueError, "missing"):
            list(apps.pinned_libraries(lock, apps.DISCORD_PACKAGES | {"deb-not-pinned"}))

    def test_changed_release_or_destination_is_rejected_before_parsing(self):
        with patch.object(apps, "inspect_deb") as inspect:
            for result, cache, output in [
                (dict(self.result, sha256="0" * 64), self.root, self.output),
                (dict(self.result, bytes=apps.DISCORD_SIZE - 1), self.root, self.output),
                (self.result, self.root, self.root / "yandex_browser.orbimg"),
                (self.result, self.root, self.root / "Discord.orbimg"),
                (self.result, None, self.output),
            ]:
                with patch.object(apps, "download", return_value=result), self.assertRaises(ValueError):
                    apps.inspect("discord", {}, None, cache, output)
            inspect.assert_not_called()
        self.assertFalse(self.output.exists())

    def test_changed_disk_bytes_stop_before_debian_tools_or_dependencies(self):
        def download(url, hosts, destination, limit):
            self.assertEqual((url, hosts), apps.OFFICIAL["discord"][:2])
            self.assertEqual(limit, apps.DISCORD_SIZE)
            with destination.open("xb") as dest:
                dest.truncate(limit)
            return self.result

        with patch.object(apps, "download", download), patch.object(apps.deb, "control") as metadata, \
                patch.object(apps, "libraries") as libraries, self.assertRaisesRegex(ValueError, "Discord package"):
            apps.inspect("discord", {}, None, self.root, self.output)
        metadata.assert_not_called()
        libraries.assert_not_called()
        self.assertFalse(self.output.exists())

    def test_installer_script_links_aliases_and_other_executables_are_never_selected(self):
        def catalog():
            rows = [dict(path="/usr/share/discord/" + name, format="x86-64", privileged=False,
                         bytes=size) for name, size in apps.DISCORD_FILES.items()]
            rows += [dict(path="/usr/bin/discord", format="link"),
                     dict(path="/usr/share/discord/postinst.sh", format="script", privileged=False)]
            return dict(entries=rows, candidates=3, discord_data=[dict(name="launcher.conf", bytes=20)])

        self.assertEqual(apps.discord_selection(catalog()), (["launcher.conf"], ["updater_bootstrap"]))
        for index in (0, 1):
            for update in [dict(privileged=True), dict(bytes=1), dict(format="script"),
                           dict(format="link"), dict(path="/other/file")]:
                sample = catalog()
                sample["entries"][index].update(update)
                with self.assertRaises(ValueError):
                    apps.discord_selection(sample)
            sample = catalog()
            sample["entries"].append(sample["entries"][index])
            with self.assertRaises(ValueError):
                apps.discord_selection(sample)
        sample = catalog()
        sample["discord_data"] = []
        with self.assertRaisesRegex(ValueError, "configuration"):
            apps.discord_selection(sample)

    @unittest.skipUnless(shutil.which("dpkg-deb"), "Debian host tool")
    def test_configuration_must_be_a_single_small_non_executable_regular_file(self):
        name = "./usr/share/discord/launcher.conf"
        for i, items in enumerate(([record(name, link="postinst.sh")],
                                   [record(name, b"content", 0o755)],
                                   [record(name, b"")], [record(name, bytes(65537))],
                                   [record(name, b"one"), record(name, b"two")])):
            sample = self.root / f"bad{i}.deb"
            deb(sample, *items)
            with self.assertRaisesRegex(ValueError, "configuration"):
                apps.inventory(sample)

    @unittest.skipUnless(shutil.which("dpkg-deb"), "Debian host tool")
    def test_final_partial_program_page_uses_only_source_bytes(self):
        for size in (20, 4095, 4096, 4097, 8192, 8283):
            raw = CODE + bytes(size-len(CODE))
            out = io.BytesIO()
            table = b"".join(hashlib.sha256(raw[i:i+4096]).digest() for i in range(0, size, 4096))
            row = apps.program_pages(io.BytesIO(raw[20:]), raw[:20], len(raw), out)
            self.assertEqual(out.getvalue(), table)
            self.assertEqual(row, dict(pages=len(table)//32, sha256=hashlib.sha256(raw).hexdigest(),
                                       page_table_sha256=hashlib.sha256(table).hexdigest()))
        for size in (0, 18, len(raw)-1, len(raw)+1):
            with self.assertRaises(ValueError):
                apps.program_pages(io.BytesIO(raw[20:]), raw[:20], size)

    def test_inventory_hashes_only_reviewed_names_and_complete_exact_sizes(self):
        root = "./usr/share/discord/"
        launcher, helper = CODE + b"x", CODE + bytes((1 << 20) + 1) + b"y"
        deb(self.package, record(root+"discord", launcher, 0o755),
            record(root+"updater_bootstrap", helper, 0o755),
            record("./usr/lib/updater_bootstrap", helper, 0o755),
            record(root+"other", launcher, 0o755))
        with patch.object(apps, "DISCORD_FILES", {"discord": len(launcher), "updater_bootstrap": len(helper)}):
            rows = apps.inventory(self.package)["entries"]
        hashed = {row["path"]: row["sha256"] for row in rows if "sha256" in row}
        self.assertEqual(hashed, {
            "/usr/share/discord/discord": hashlib.sha256(launcher).hexdigest(),
            "/usr/share/discord/updater_bootstrap": hashlib.sha256(helper).hexdigest()})
        self.assertFalse(any("sha256" in row for row in apps.inventory(self.package)["entries"]))

    def test_pinned_deb_chooses_only_the_reviewed_inputs(self):
        root = "./usr/share/discord/"
        deb(self.package, record(root + "discord", CODE, 0o755),
            record(root + "updater_bootstrap", CODE, 0o755),
            record(root + "launcher.conf", b"sample config"),
            record(root + "postinst.sh", b"#!/bin/sh\nexit 1\n", 0o755),
            record("./usr/bin/discord", link="/usr/share/discord/discord"))
        size, digest = self.package.stat().st_size, apps.deb.digest(self.package)
        files = {name: len(CODE) for name in apps.DISCORD_FILES}
        wayland = self.root / "wayland.deb"
        deb(wayland, record("./usr/lib/libwayland-client.so.0", CODE), name="libwayland-client0")
        keyboard = self.root / "keyboard.deb"
        deb(keyboard, record("./usr/lib/libxkbcommon.so.0", CODE), name="libxkbcommon0")

        def download(url, hosts, destination, limit):
            self.assertEqual(limit, size)
            shutil.copyfile(self.package, destination)
            return dict(self.result, bytes=size, sha256=digest)

        def verify(selection, libraries, builder, output):
            self.assertEqual(selection.entry.as_posix(), "usr/share/discord/discord")
            self.assertEqual({key.name: value for key, value in selection.wanted.items()},
                             {"discord": "program", "updater_bootstrap": "helper", "launcher.conf": "data"})
            self.assertEqual(set(selection.members) - set(selection.wanted),
                             {Path("usr/lib/libwayland-client.so.0"), Path("usr/lib/libxkbcommon.so.0")})
            self.assertEqual(selection.dlopen, ("libwayland-client.so.0", "libxkbcommon.so.0"))
            self.assertEqual(set(libraries), {"libwayland-client.so.0", "libxkbcommon.so.0"})
            self.assertEqual(output, self.output)
            return dict(file=str(output))

        with patch.multiple(apps, DISCORD_SIZE=size, DISCORD_SHA256=digest, DISCORD_FILES=files), \
                patch.object(apps, "download", download), patch.object(apps, "libraries", return_value=[keyboard, wayland]), \
                patch.object(apps.deb, "needed", return_value=set()), \
                patch.object(apps.deb, "convert", side_effect=verify) as convert:
            with self.assertRaisesRegex(ValueError, "metadata"):
                apps.inspect("discord", {}, None, self.root, self.output)
            convert.assert_not_called()
            with patch.object(apps, "DISCORD_VERSION", "1.2.3"):
                report = self.root / "result.json"
                with contextlib.redirect_stdout(io.StringIO()):
                    self.assertEqual(apps.main(["discord", "--report", str(report), "--libraries",
                                                str(self.root), "--output", str(self.output)]), 0)
                row = json.loads(report.read_text())
                self.assertIs(row["launched"], False)
                self.assertEqual(row["inspection"]["scope"], "launcher")
                self.assertEqual(row["inspection"]["helper_programs"]["updater_bootstrap"]["dependencies"], [])
                self.assertEqual(row["inspection"]["requested_helpers"], ["updater_bootstrap"])
                self.assertEqual(row["inspection"]["requested_resources"], ["launcher.conf"])
                self.assertEqual(row["inspection"]["requested_dlopen"], ["libwayland-client.so.0", "libxkbcommon.so.0"])
                convert.assert_called_once()
