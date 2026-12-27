"""Tests for the opt-in port image, requiring no network or downloaded binaries."""
import hashlib
import io
from unittest.mock import patch
import runpy
import struct
import zlib
import tarfile
import tempfile
import unittest
from pathlib import Path

fixture = runpy.run_path(str(Path(__file__).with_name("elf-fixture.py")))


class PortableFixture(unittest.TestCase):
    def test_serial_status_must_be_complete(self):
        runner = runpy.run_path(str(Path(__file__).with_name("qemu-elf.py")))
        success = "Orbita OS: autorun3 elf-probe exit=0 ring3"
        for length in range(len(success)):
            self.assertFalse(runner["finished"](success[:length]))
        self.assertTrue(runner["finished"](success))
        self.assertTrue(runner["finished"](success.replace("=0", "=1")))

    def test_gui_stats_do_not_finish_before_the_elf_probe(self):
        runner = runpy.run_path(str(Path(__file__).with_name("qemu-elf.py")))
        self.assertFalse(runner["finished"]("gui stats updates_per_s=60"))
        self.assertTrue(runner["finished"](
            "gui stats updates_per_s=60\n"
            "Orbita OS: autorun3 elf-probe exit=0 ring3"))

    def test_rustc_opening_panic_runtime_is_not_a_guest_panic(self):
        runner = runpy.run_path(str(Path(__file__).with_name("qemu-elf.py")))
        trace = "[app] elf: open /usr/lib/rustlib/x86_64-alpine-linux-musl/lib/libpanic_unwind-abc.rlib flags=88000"
        for length in range(len(trace) + 1):
            self.assertFalse(runner["finished"](trace[:length]))
        for marker in ["PANIC: kernel", "Orbita OS panic", "[app] thread 'rustc' panicked at x"]:
            self.assertTrue(runner["finished"](trace + "\n" + marker))
            self.assertTrue(runner["finished"](trace + marker))

    def test_build_and_editor_require_observable_guest_results(self):
        runner = runpy.run_path(str(Path(__file__).with_name("qemu-elf.py")))
        for suite, expected in (("cargo", "Cargo build script and path dependency 42"),
                                ("zed-spec", "Zed System Specs (from CLI):")):
            marks = ["UEFI entry reached", "ring3: fault-kill ok=true",
                     "elf: x86_64 syscall FS SSE OK ticks=1", "autorun3 elf-probe exit=0 ring3",
                     "[app] Memory: 2.5 GiB", *runner["REQUIRED"][suite]]
            good = "\n".join(marks)
            runner["verify"](suite, good)
            with self.assertRaises(ValueError):
                runner["verify"](suite, good.replace(expected, ""))
            bad = (good.replace("2.5 GiB", "0 B") if suite == "zed-spec" else
                   good + "\n[app] warning: failed to save last-use data")
            with self.assertRaises(ValueError):
                runner["verify"](suite, bad)

    def test_guest_pidfd_requires_single_ordered_offline_result(self):
        suite = "process-pidfd"
        self.assertEqual(fixture["script"](suite), (["dash"], [
            ["@profile", "dash"], ["@offline", "/home/pidfd"]]))
        runner = runpy.run_path(str(Path(__file__).with_name("qemu-elf.py")))
        self.assertEqual(runner["network_devices"](suite), ["-nic", "none"])
        marks = runner["REQUIRED"][suite]
        prefix = ["UEFI entry reached", "ring3: fault-kill ok=true",
                  "elf: x86_64 syscall FS SSE OK ticks=1"]
        suffix = ["autorun3 elf-probe exit=0 ring3"]
        runner["verify"](suite, "\n".join(prefix + marks + suffix))
        for bad in (marks[:2] + marks[3:], marks[::-1], marks + [marks[2]],
                    marks + ["[app] elf: starting @offline\t/other"]):
            with self.assertRaises(ValueError):
                runner["verify"](suite, "\n".join(prefix + bad + suffix))

    def test_private_image_requires_guest_reuse_and_isolation(self):
        suite = "memory-pie"
        self.assertEqual(fixture["script"](suite), (["dash"], [
            ["@profile", "dash"], ["@offline", "/home/protect"]]))
        runner = runpy.run_path(str(Path(__file__).with_name("qemu-elf.py")))
        marks = ["UEFI entry reached", "ring3: fault-kill ok=true",
                 "elf: x86_64 syscall FS SSE OK ticks=1", "autorun3 elf-probe exit=0 ring3",
                 *runner["REQUIRED"][suite]]
        base = "\n".join(marks).replace("elapsed_us \n", "elapsed_us 1\n")
        receipt = "\n[app] elf: private image reused_bytes=16384"
        runner["verify"](suite, base + receipt)
        for line in ("", receipt * 2, receipt.replace("16384", "0"), receipt + "1",
                     receipt.replace("16384", "4096"), receipt.replace("16384", "4294967296")):
            with self.assertRaises(ValueError):
                runner["verify"](suite, base + line)
        for mark in ("fork isolation verified", "exec isolation verified", "per-thread scheduling queries verified"):
            with self.assertRaises(ValueError):
                runner["verify"](suite, base.replace(mark, "") + receipt)

    def test_memory_requires_a_live_page_after_the_child_execs(self):
        runner = runpy.run_path(str(Path(__file__).with_name("qemu-elf.py")))
        marks = ["UEFI entry reached", "ring3: fault-kill ok=true",
                 "elf: x86_64 syscall FS SSE OK ticks=1", "autorun3 elf-probe exit=0 ring3",
                 *runner["REQUIRED"]["memory"]]
        good = "\n".join(marks).replace("elapsed_us \n", "elapsed_us 1\n")
        runner["verify"]("memory", good)
        for result in ("shared mmap remap after exec verified", "shared mmap aliases and fork verified",
                       "fallocate reserve and zero extension verified", "memfd shared bytes and seals verified"):
            with self.assertRaises(ValueError):
                runner["verify"]("memory", good.replace(result, ""))

    def test_bootstrap_has_no_prepared_compiler_or_library(self):
        for name in ("bootstrap", "node-online", "bun-online"):
            profiles, commands = fixture["script"](name)
            self.assertEqual(profiles, [])
            self.assertTrue(all(cmd[0] == "@elf" for cmd in commands))

    def test_profiles_select_pinned_dependencies(self):
        for name in ("base", "node", "bun", "tcp", "compiler"):
            profiles, _ = fixture["script"](name)
            packages = list(fixture["catalog"](profiles))
            self.assertIn("musl", [p[0] for p in packages])
            self.assertEqual(len(packages), len({p[0] for p in packages}))
            self.assertTrue(all(len(p[2]) == 64 and p[1] > 0 for p in packages))
            self.assertLess(sum(p[1] for p in packages), 160 << 20)

    def test_engine_archives_use_the_unmodified_guest_installer_inputs(self):
        for name in ("chromium", "chrome", "servo", "zed"):
            profiles, commands = fixture["script"](name)
            self.assertEqual(commands[0], ["@profile", name])
            self.assertEqual(commands[1][-1], "--version")
            refs = list(fixture["catalog"](profiles))
            self.assertIn(name, {item[0] for item in refs})
            self.assertLess(sum(p[1] for p in refs), 192 << 20)
            self.assertGreater(len(refs), 10)

    def test_chrome_profile_uses_signed_google_index_pin_and_distinct_gnu_libraries(self):
        profiles, commands = fixture["script"]("chrome")
        self.assertEqual(commands, [["@profile", "chrome"], ["@offline", "/opt/google/chrome/chrome", "--version"]])
        refs = {row[0]: row for row in fixture["catalog"](profiles)}
        self.assertTrue({"deb-libc6", "deb-libnss3", "deb-fonts-dejavu-core", "chrome"} <= refs.keys())
        self.assertFalse({"chromium", "musl"} & refs.keys())
        _, length, digest, url = refs["chrome"]
        self.assertEqual(length, 151773312)
        self.assertEqual(digest, "41145cd1d7b45a1e6138cb5dd57af3ceadd500693c011638c9befc8be8cede84")
        self.assertTrue(url.endswith("/google-chrome-stable_159.0.8154.112-1_amd64.deb"))

    def test_chrome_endpoint_rejects_unversioned_or_unrelated_inputs(self):
        prefix = "https://dl.google.com/linux/chrome/deb/pool/main/g/google-chrome-stable/google-chrome-stable_"
        valid = prefix + "1.2.3.4-1_amd64.deb"
        for key, url in [
            ("chrome", prefix + "current_amd64.deb"),
            ("chrome", prefix + "1..3.4-1_amd64.deb"),
            ("chrome", prefix + "1.2.3.4-1_arm64.deb"),
            ("chrome", valid + "?file"),
            ("chrome", valid + ";f"),
            ("chrome", valid.replace("https:", "http:")),
            ("chrome", "https://dl.google.com/other.exe"),
            ("other", valid),
        ]:
            with self.subTest(url=url), patch.object(Path, "read_text", return_value=f"{key} chrome 1 sha {url}"):
                with self.assertRaises(ValueError):
                    list(fixture["catalog"](["chrome"]))

    def test_gdbus_is_a_pinned_debian_profile_without_a_network_device(self):
        runner = runpy.run_path(str(Path(__file__).with_name("qemu-elf.py")))
        fixture = runpy.run_path(str(Path(__file__).with_name("elf-fixture.py")))
        profiles, commands = fixture["script"]("gdbus")
        self.assertEqual(profiles, ["gdbus"])
        self.assertEqual(commands[-1], ["@offline", "/usr/bin/gdbus", "help"])
        pins = list(fixture["catalog"](profiles))
        self.assertEqual(len(pins), 10)
        self.assertIn("deb-libatomic1", {p[0] for p in pins})
        self.assertTrue(all(row[3].startswith("https://deb.debian.org/debian/") for row in pins))
        self.assertLess(sum(row[1] for row in pins), 6_000_000)
        self.assertEqual(runner["network_devices"]("gdbus-desktop"), ["-nic", "none"])
        with self.assertRaises(ValueError):
            runner["guest_timings"]("gdbus-desktop", "missing timings")

    def test_desktop_commands_are_fixed_and_stats_cannot_change_other_suites(self):
        from types import SimpleNamespace

        desktop = runpy.run_path(str(Path(__file__).with_name("elf_telegram.py")))
        launch = desktop["desktop_command"]
        self.assertEqual(launch("telegram"), "bg elf --bundle telegram")
        self.assertEqual(launch("telegram", direct=True), "bg telegram")
        with self.assertRaises(ValueError):
            launch("telegram", stats=True, direct=True)
        with self.assertRaises(ValueError):
            launch("gdbus", direct=True)
        self.assertEqual(launch("telegram", True), "bg elf --stats --bundle telegram")
        self.assertEqual(launch("gdbus"), "bg elf --bundle gdbus")
        for profile in ("telegram --trace", "telegram\n", "", "gdbus"):
            with self.assertRaises(ValueError):
                launch(profile, True)
        runner = runpy.run_path(str(Path(__file__).with_name("qemu-elf.py")))
        for suite in ("telegram-window", "gdbus-desktop", "tcp"):
            with self.assertRaisesRegex(ValueError, "requires telegram-desktop"):
                runner["boot"](SimpleNamespace(suite=suite, elf_stats=True))

    def test_telegram_desktop_is_offline_and_requires_a_visible_button(self):
        runner = runpy.run_path(str(Path(__file__).with_name("qemu-elf.py")))
        desktop = runpy.run_path(str(Path(__file__).with_name("elf_telegram.py")))
        self.assertEqual(runner["network_devices"]("telegram-desktop"), ["-nic", "none"])
        for frame in [(0, 0, b""), (400, 200, b"truncated"),
                      (400, 200, bytes([42, 157, 226]) * 80000),
                      (400, 200, bytes([255]) * 240000)]:
            self.assertIsNone(desktop["welcome_button"](frame))
        button = (200, 150, 110)
        self.assertTrue(desktop["past_header"](frame, button))
        self.assertFalse(desktop["past_header"]((400, 200, b""), button))
        partial = bytes([38, 160, 229]) * 400 * 45 + bytes([255]) * 400 * 155 * 3
        self.assertFalse(desktop["past_header"]((400, 200, partial), button))
        self.assertEqual(desktop["transition"](frame, frame, (200, 100, 110)), 0)
        with self.assertRaises(ValueError):
            desktop["transition"](frame, (400, 1, b""), (200, 100, 110))

    def test_offline_settings_card_needs_one_close_and_the_original_title_bar(self):
        controls = runpy.run_path(str(Path(__file__).with_name("elf_telegram.py")))
        title = ((1202,247),(1238,247),(1274,247))
        button = (933,652,294)
        width = 1920
        rgb = bytearray([128]) * (width * 1080 * 3)
        screen = width,1080,rgb

        def pixel(x,y,n=154):
            start = (width*y+x)*3
            rgb[start:start+3] = bytes([n])*3

        def bar(x,y,w,h):
            for row in range(y,y+h):
                at = (width*row+x)*3
                rgb[at:at+w*3] = bytes([255])*w*3

        def cross(x,y):
            for offset in range(-5,6):
                pixel(x+offset,y+offset)
                pixel(x+offset,y-offset)

        bar(1150,230,160,40)
        cross(1274,247)
        for d in range(-5,6):
            pixel(1202+d,251)
            pixel(1238+d,242)
            pixel(1238+d,252)
            pixel(1233,247+d)
            pixel(1243,247+d)
        self.assertEqual(controls["client_buttons"](screen),title)
        locate = controls["panel_close"]
        self.assertIsNone(locate(screen,button,title))
        bar(736,280,392,74)
        cross(1100,308)
        self.assertEqual(locate(screen,button,title),(1100,308))
        self.assertIsNone(locate(screen,button,None))
        self.assertIsNone(locate(screen,button,title[:-1]))
        # A second plausible X on the same card must prevent any click.
        cross(1090,324)
        self.assertIsNone(locate(screen,button,title))

    def test_login_requires_both_controls_and_a_nearby_complete_title(self):
        locate = runpy.run_path(str(Path(__file__).with_name("elf_telegram.py")))["login_controls"]
        before = ((1177, 211), (1214, 212), (1251, 211))
        actual = ((1179, 211), (1215, 211), (1251, 211))
        link = (1211, 250)
        button = (901, 628, 303)
        frame = object()
        with patch.dict(locate.__globals__, client_buttons=lambda f: actual,
                        settings_target=lambda f, b, t: link if t == actual else None):
            self.assertEqual(locate(frame, button, before), (link, actual[-1], actual))
            self.assertIsNone(locate(frame, button, before[:-1]))
            self.assertIsNone(locate(frame, button, ((1175, 211), *before[1:])))
            self.assertIsNone(locate(frame, button, (*before[:2], (1251, 215))))
            with patch.dict(locate.__globals__, settings_target=lambda *a: None):
                self.assertIsNone(locate(frame, button, before))
            with patch.dict(locate.__globals__, client_buttons=lambda f: None):
                self.assertIsNone(locate(frame, button, before))

    def test_client_frame_requires_minimize_maximize_and_the_close_glyph(self):
        locate = runpy.run_path(str(Path(__file__).with_name("elf_telegram.py")))["client_buttons"]
        screen = (1920, 1080, bytearray([255])*(1920*1080*3))
        self.assertIsNone(locate((1920,1080,b"")))
        self.assertIsNone(locate(screen))

        def gray(x, y):
            i = (1920*y+x)*3
            screen[2][i:i+3] = bytes([154,154,154])
        for dx in range(-5,6):
            gray(1272+dx,270+dx)
            gray(1272+dx,270-dx)
        self.assertIsNone(locate(screen))
        for dx in range(-5,6):
            gray(1236+dx,265)
            gray(1236+dx,275)
            gray(1231,270+dx)
            gray(1241,270+dx)
        self.assertIsNone(locate(screen))
        for dx in range(-5,6):
            gray(1200+dx,275)
        self.assertEqual(locate(screen), ((1200,270),(1236,270),(1272,270)))
        # A second complete row must make the position ambiguous.
        for y in range(260,280):
            i = y*1920*3
            j = (y+32)*1920*3
            screen[2][j:j+5760] = screen[2][i:i+5760]
        self.assertIsNone(locate(screen))
        self.assertIsNone(locate((1080, 1920, screen[2])))

    def test_dock_preview_requires_one_active_indicator_in_its_own_guest(self):
        from types import SimpleNamespace
        runner = runpy.run_path(str(Path(__file__).with_name("qemu-elf.py")))
        with self.assertRaisesRegex(ValueError, "requires telegram-desktop"):
            runner["boot"](SimpleNamespace(suite="gdbus-desktop", telegram_preview=True))
        locate = runpy.run_path(str(Path(__file__).with_name("elf_telegram.py")))["dock_indicator"]
        self.assertIsNone(locate((1920, 1080, b"")))
        frame = (1920, 1080, bytearray(1920 * 1080 * 3))
        self.assertIsNone(locate(frame))
        for x, answer in [(1225, (1231, 1028)), (1132, None)]:
            for y in range(1060, 1064):
                i = (1920*y+x)*3
                frame[2][i:i+42] = bytes([35,98,229])*14
            self.assertEqual(locate(frame), answer)

    def test_settings_and_recording_are_opt_in_and_require_a_visible_offline_telegram(self):
        from types import SimpleNamespace

        runner = runpy.run_path(str(Path(__file__).with_name("qemu-elf.py")))
        for option in ("record_click", "telegram_settings"):
            for suite in ("online", "gdbus-desktop", "telegram-window"):
                with self.assertRaisesRegex(ValueError, "requires telegram-desktop"):
                    runner["boot"](SimpleNamespace(suite=suite, **{option: True}))
        desktop = runpy.run_path(str(Path(__file__).with_name("elf_telegram.py")))
        button = (933, 602, 222)
        buf = bytearray(b"\xff" * (1920 * 1080 * 3))
        frame = (1920, 1080, buf)
        for control in ("close_target", "settings_target"):
            self.assertIsNone(desktop[control](frame, button))
            self.assertIsNone(desktop[control]((1920, 1080, b""), button))

        def point(x, y, color):
            start = 3 * (1920 * y + x)
            buf[start:start+3] = bytes(color)

        for row in range(8):
            for col in range(8):
                shade = 183 if col == row or col + row == 7 else 45
                point(1268 + col, 247 + row, [shade] * 3)
        for row in range(8):
            for col in range(0, 49, 2):
                point(1227 + col, 315 + row, [23, 145, 245])
        self.assertEqual(desktop["close_target"](frame, button), (1272, 251))
        self.assertEqual(desktop["settings_target"](frame, button), (1251, 318))
        # A partial cross or unrelated blue controls must not lead to a click.
        point(1268, 247, [41] * 3)
        point(1286, 345, [24, 145, 236])
        self.assertIsNone(desktop["close_target"](frame, button))
        self.assertIsNone(desktop["settings_target"](frame, button))

    def test_telegram_reuses_gnu_libraries_and_probes_have_no_network(self):
        runner = runpy.run_path(str(Path(__file__).with_name("qemu-elf.py")))
        for name, program in (
            ("telegram-link", ["/lib64/ld-linux-x86-64.so.2", "--list", "/Telegram/Telegram"]),
            ("telegram-quit", ["/Telegram/Telegram", "-quit"]),
        ):
            profiles, commands = fixture["script"](name)
            self.assertEqual(profiles, ["telegram"])
            self.assertEqual(commands, [["@profile", "telegram"], ["@offline", *program]])
            self.assertEqual(runner["network_devices"](name), ["-nic", "none"])
        self.assertIn("e1000,netdev=net", runner["network_devices"]("tcp"))
        pins = {p[0]: p[1:] for p in fixture["catalog"](["telegram"])}
        self.assertEqual(len(pins), 67)
        self.assertEqual(sum(p[0] for p in pins.values()), 113549272)
        self.assertTrue({"deb-libc6", "deb-libcairo2", "deb-libpangocairo-1_0-0",
                         "deb-libpangoft2-1_0-0", "deb-libwayland-client0",
                         "deb-libwayland-cursor0", "deb-libwayland-egl1", "deb-libwayland-server0",
                         "deb-libegl1", "deb-libglvnd0", "deb-libvulkan1", "deb-libgles2",
                         "deb-fonts-dejavu-core", "deb-libgtk-3-0t64",
                         "deb-libxkbcommon0", "deb-xkb-data", "deb-libc-bin"} <= pins.keys())
        self.assertFalse(pins.keys() & {"chrome", "chromium", "musl", "deb-dash"})
        self.assertEqual(pins["telegram"], (
            96282316, "90431460a80947853ce4b5974da3b30fadbbb8968554ae25daa5b43100d8daf9",
            "https://github.com/telegramdesktop/tdesktop/releases/download/v7.5.4/td-setup-linux-x64-7.5.4.tar.xz"))
        for suffix in ("?download=1", ";other", "#bad"):
            with patch.object(Path, "read_text", return_value="telegram telegram 1 sha " + pins["telegram"][2] + suffix):
                with self.assertRaises(ValueError):
                    list(fixture["catalog"](["telegram"]))
        for replacement in ("v7.5.3", "latest"):
            url = pins["telegram"][2].replace("v7.5.4", replacement)
            with patch.object(Path, "read_text", return_value="telegram telegram 1 sha " + url):
                with self.assertRaises(ValueError):
                    list(fixture["catalog"](["telegram"]))

    def test_window_requires_a_real_bounded_frame_during_the_offline_attempt(self):
        runner = runpy.run_path(str(Path(__file__).with_name("qemu-elf.py")))
        name = "telegram-window"
        self.assertEqual(fixture["script"](name), (["telegram"],
            [["@profile", "telegram"], ["@telegram-frame"]]))
        self.assertEqual(runner["network_devices"](name), ["-nic", "none"])
        profile, begin, end = runner["REQUIRED"][name]
        before = ["UEFI entry reached", "ring3: fault-kill ok=true",
                  "elf: x86_64 syscall FS SSE OK ticks=1", profile, begin]
        after = [end, "autorun3 elf-probe exit=0 ring3"]
        def chunk(kind, data):
            return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))
        def fixture_bytes(color):
            # This local test validates only the wire format. It is never
            # shipped with a guest or saved as application output.
            header = chunk(b"IHDR", struct.pack(">IIBBBBB", 240, 160, 8, 2, 0, 0, 0))
            content = bytes([0, color]) + bytes(719)
            return (b"\x89PNG\r\n\x1a\n" + header + chunk(b"IDAT", zlib.compress(content * 160))
                    + chunk(b"IEND", b""))
        def rows(blob):
            return ["[app] elf: Wayland surface width=240 height=160 rgb_bytes=115200",
                    f"[app] elf: telegram PNG {len(blob)} {hashlib.sha256(blob).hexdigest()}",
                    *(f"[app] elf: telegram row {p//96} {blob[p:p+96].hex()}"
                      for p in range(0, len(blob), 96))]
        png = fixture_bytes(32)
        pixels = rows(png)
        self.assertEqual(runner["verify"](name, "\n".join(before + pixels + after)), png)
        for invalid in ([], pixels * 2, rows(fixture_bytes(0)), pixels[:-1],
                        [pixels[0].replace("240", "9000"), *pixels[1:]],
                        rows(png[:-1] + bytes([255])),
                        [runner["REQUIRED"]["telegram-quit"][1]] + pixels):
            with self.assertRaises(ValueError):
                runner["verify"](name, "\n".join(before + invalid + after))

    def test_telegram_package_timings_match_the_real_profile_and_ignore_unrelated_suites(self):
        measure = runpy.run_path(str(Path(__file__).with_name("qemu-elf.py")))["guest_timings"]
        line = ("[app] elf: packages count=67 bytes=113549272 verify_us=533 "
                "unpack_us=820 prepare_us=0 slowest=telegram slowest_us=731\r\n")
        self.assertIsNone(measure("base", line))
        self.assertIsNone(measure("chrome", ""))
        for suite in ("telegram-link", "telegram-quit"):
            report = measure(suite, line)
            self.assertEqual((report["bytes"], report["slowest_us"]), (113549272, 731))
            self.assertEqual((report["slowest"], report["profile"]), ("telegram", "telegram"))
            self.assertNotIn("run_us", report)
            for bad in ("", line + line, line.replace("count=67", "count=68"),
                        line.replace("113549272", "11354927"), line.replace("731", "821"),
                        line.replace("slowest=telegram", "slowest=chrome"),
                        line + "[app] elf: browser engine=chrome run_us=19"):
                with self.assertRaises(ValueError):
                    measure(suite, bad)

    def test_telegram_link_requires_distinct_resolved_sonames_and_cannot_prove_main(self):
        runner = runpy.run_path(str(Path(__file__).with_name("qemu-elf.py")))
        marks = ["UEFI entry reached", "ring3: fault-kill ok=true",
                 "elf: x86_64 syscall FS SSE OK ticks=1", "autorun3 elf-probe exit=0 ring3",
                 *runner["REQUIRED"]["telegram-link"]]
        names = sorted(runner["TELEGRAM_LIBRARIES"])
        self.assertEqual(len(names), 41)
        lines = [f"[app] \t{lib} => /lib/x86_64-linux-gnu/{lib} (0x70f10)" for lib in names]
        def log(entries):
            return "\n".join([*marks[:-1], *entries, marks[-1]])

        runner["verify"]("telegram-link", log(lines))
        with self.assertRaises(ValueError):
            runner["verify"]("telegram-quit", log(lines))
        with self.assertRaises(ValueError):
            runner["verify"]("telegram-link", "\n".join(marks + lines))
        other = runner["REQUIRED"]["telegram-quit"][1]
        for invalid in (lines[:-1], lines + lines[:1], lines + ["other.so => not found"],
                        lines + [other], lines + [marks[-1]],
                        lines[1:] + [lines[0].replace("0x70f10", "0x0")],
                        lines[1:] + [lines[0].replace("/lib/", "/tmp/")]):
            with self.assertRaises(ValueError):
                runner["verify"]("telegram-link", log(invalid))

    def test_debian_shell_and_steam_launcher_use_only_original_offline_inputs(self):
        shell = {key for key, *_ in fixture["catalog"](["dash"])}
        self.assertEqual(shell, {"deb-libc6", "deb-coreutils", "deb-dash",
                                 "deb-libpcre2-8-0", "deb-libselinux1"})
        refs = {p[0]: p for p in fixture["catalog"](["steam-installer"])}
        self.assertEqual(set(refs), shell | {"steam-installer"})
        _, length, digest, url = refs["steam-installer"]
        self.assertEqual(length, 61644)
        self.assertEqual(digest, "f71e9406349f43fd86563e99b893d89f46a9d8d83a439aade6bc3efb60c685e4")
        self.assertTrue(url.startswith("https://deb.debian.org/debian/pool/contrib/"))
        for name in ("dash", "steam-installer"):
            profiles, commands = fixture["script"](name)
            self.assertEqual(profiles, [name])
            self.assertEqual(commands[0], ["@profile", name])
            self.assertEqual(commands[1][:3], ["@offline", "/bin/sh", "-ec"])
            self.assertEqual("/usr/games/steam" in commands[1][-1], name == "steam-installer")
            self.assertNotIn("https:", commands[1][-1])
            self.assertNotIn("Installation cancelled", commands[1][-1])

    def test_node_source_is_an_offline_build_input_without_prebuilt_node(self):
        profiles, commands = fixture["script"]("node-configure")
        refs = {p[0] for p in fixture["catalog"](profiles)}
        self.assertTrue({"linux-headers", "g++", "python3", "ninja-build", "node-source"} <= refs)
        self.assertFalse({"node", "nodejs", "v8"} & refs)
        self.assertEqual(commands[0], ["@profile", *profiles])
        self.assertTrue(all(c[0] == "@offline" for c in commands[1:]))
        self.assertEqual(commands[-1][-3:], ["-t", "query", "node"])

    def test_node_base_build_cannot_satisfy_the_node_executable_check(self):
        runner = runpy.run_path(str(Path(__file__).with_name("qemu-elf.py")))
        head = ["UEFI entry reached", "ring3: fault-kill ok=true",
                "elf: x86_64 syscall FS SSE OK ticks=1", "autorun3 elf-probe exit=0 ring3"]
        for suite, other in [("node-build", "node-base"), ("node-base", "node-build")]:
            profiles, commands = fixture["script"](suite)
            self.assertEqual(profiles, ["gcc", "python3", "node-source"])
            self.assertEqual(commands, [["@profile", *profiles], ["@" + suite]])
            good = "\n".join(head + runner["REQUIRED"][suite])
            runner["verify"](suite, good)
            with self.assertRaises(ValueError):
                runner["verify"](other, good)
            with self.assertRaises(ValueError):
                runner["verify"](suite, good.replace("[app] elf: verified", "unverified"))

    def test_native_sdk_requires_the_three_fresh_processes(self):
        runner = runpy.run_path(str(Path(__file__).with_name("qemu-elf.py")))
        profiles, commands = fixture["script"]("sdk-native")
        self.assertEqual(profiles, ["gcc", "rustc"])
        self.assertEqual(commands, [["@profile", *profiles], ["@sdk-native"]])
        self.assertLess(sum(p[1] for p in fixture["catalog"](profiles)), 335 << 20)
        head = ["UEFI entry reached", "ring3: fault-kill ok=true",
                "elf: x86_64 syscall FS SSE OK ticks=1", "autorun3 elf-probe exit=0 ring3"]
        log = "\n".join(head + runner["REQUIRED"]["sdk-native"])
        runner["verify"]("sdk-native", log)
        for name in ["proof-c", "proof-cxx", "proof-rs"]:
            bad = log.replace(name + " exit=42", name + " exit=0")
            with self.assertRaises(ValueError):
                runner["verify"]("sdk-native", bad)

    def test_component_builds_reject_prebuilt_programs_and_wrong_test_suites(self):
        runner = runpy.run_path(str(Path(__file__).with_name("qemu-elf.py")))
        head = ["UEFI entry reached", "ring3: fault-kill ok=true",
                "elf: x86_64 syscall FS SSE OK ticks=1", "autorun3 elf-probe exit=0 ring3"]
        for suite, (project, part) in fixture["COMPONENTS"].items():
            profiles, commands = fixture["script"](suite)
            self.assertEqual(commands[-1], ["@component", project, part])
            self.assertEqual(profiles, ["rustc", project + "-source"])
            refs = {p[0] for p in fixture["catalog"](profiles)}
            self.assertIn(project + "-source", refs)
            # Leave room for tar headers and the uncompressed DEFLATE blocks.
            self.assertLess(sum(p[1] for p in fixture["catalog"](profiles)), 335 << 20)
            self.assertFalse({"bun", "zed", "servo"} & refs)
            good = "\n".join(head + runner["REQUIRED"][suite])
            runner["verify"](suite, good)
            with self.assertRaises(ValueError):
                runner["verify"](suite, good.replace("upstream tests passed", "incomplete"))

    def test_native_build_checks_require_executing_new_outputs(self):
        for name, tool, target in [
            ("gcc", "/usr/bin/gcc", "/tmp/c-proof"),
            ("gcc", "/usr/bin/g++", "/tmp/cxx-proof"),
            ("rustc", "/usr/bin/rustc", "/tmp/rust-proof"),
        ]:
            profiles, commands = fixture["script"](name)
            self.assertEqual(commands[0], ["@profile", name])
            builds = [i for i, command in enumerate(commands) if command[0] == tool and target in command]
            self.assertEqual(len(builds), 1)
            self.assertGreater(commands.index([target]), builds[0])
            self.assertLess(sum(p[1] for p in fixture["catalog"](profiles)), 192 << 20)

    def test_zed_loads_the_editor_in_addition_to_the_cli(self):
        profiles, commands = fixture["script"]("zed")
        self.assertIn(["/zed.app/libexec/zed-editor", "--help"], commands)
        self.assertIn(["/zed.app/bin/zed", "--version"], commands)
        ids = {item[0] for item in fixture["catalog"](profiles)}
        self.assertTrue({"deb-libc6", "deb-libasound2t64", "zed"} <= ids)
        self.assertFalse(ids & {"servo", "chromium", "musl"})

    def test_network_cache_rejects_extra_bytes_and_never_publishes_partial_input(self):
        data = b"source" * 50000
        sha = hashlib.sha256(data).hexdigest()
        url = "https://dl-cdn.alpinelinux.org/large.apk"
        with tempfile.TemporaryDirectory() as tmp:
            for damaged in (data[:-1], data + b"1"):
                with patch("urllib.request.urlopen", return_value=io.BytesIO(damaged)):
                    with self.assertRaises(ValueError):
                        fixture["download"](Path(tmp), len(data), sha, url)
                self.assertEqual(list(Path(tmp).iterdir()), [])
            with patch("urllib.request.urlopen", return_value=io.BytesIO(data)):
                p = fixture["download"](Path(tmp), len(data), sha, url)
            self.assertEqual(p.read_bytes(), data)

    def test_online_image_only_supplies_commands(self):
        with tempfile.TemporaryDirectory() as work:
            path = Path(work) / "online.tgz"
            fixture["archive"]("online", path, Path(work), False)
            with tarfile.open(path) as tar:
                self.assertEqual(tar.getnames(), ["test.args"])
                with tar.extractfile("test.args") as script:
                    self.assertIn(b"@elf\tinstall\tqjs\n", script.read())

    def test_cached_package_mismatch_cannot_trigger_execution_or_replacement(self):
        with tempfile.TemporaryDirectory() as work:
            path = Path(work) / "sample.apk"
            path.write_bytes(b"def")
            with self.assertRaisesRegex(ValueError, "incorrect size or hash"):
                fixture["download"](path.parent, 3, hashlib.sha256(b"abc").hexdigest(),
                                    "https://dl-cdn.alpinelinux.org/sample.apk")
            self.assertEqual(path.read_bytes(), b"def")
