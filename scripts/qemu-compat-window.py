#!/usr/bin/env python3
"""Exercise a real PE32+ USER32 prompt and both return paths inside Orbita.

Use tests/examples/window.rs by default, or the verified upstream
W64DevKit launcher in --launcher mode, or the verified NSIS GUI preview in
--wizard mode. Use --direct to request the Win64 review from a literal
file command with no preliminary guest inspection or import. --document
builds a Win64 GUI reader, drops a file and checks its reply after resume.
--document-files opens that same executable directly in Files and launches
the terminal only after the reader has completed, to verify its output.
--document-utf8 opens a quoted non-ASCII filename in Files and accepts a
UTF-8 message. --document-series continues to a second UTF-16 question
with the same process, two open handles and live argv. --cancel-document
chooses Cancel in the final question and checks that no data was copied.
No host program runs guest code.
"""
from hashlib import sha256
from pathlib import Path
import os
import re
import subprocess
import time
from tempfile import TemporaryDirectory

from gui_fixture import actions, arguments, changed, gui, move_pointer, run, touch


def require(value, detail):
    if not value:
        raise RuntimeError(detail)


def button_row(frame, bounds):
    """Find the blue primary button in a bounded default-theme card."""
    width, _, rgb = frame
    x0, y0, x1, y1 = bounds
    rows = []
    for y in range(y0, y1):
        count = 0
        for x in range(x0, x1, 3):
            index = (y * width + x) * 3
            red, green, blue = rgb[index:index + 3]
            count += blue - red >= 70 and blue - green >= 22
        if count >= (x1 - x0) / 5:
            rows.append(y)
    require(30 <= len(rows) <= 65 and rows[-1] - rows[0] <= 65,
            f"expected a single active button in {bounds}, saw {len(rows)} rows")
    return rows[len(rows) // 2]


LAUNCHER = "056290d0b3959dd7e3240f8524f18b5a530afca21ee75cd9d411c01fbceac0e2"


WIZARD = "d21ac1c99bd12192a3866c35d1599f075732b36a6fb0b53115fab82e6131f53b"


def document_data(digest):
    # The expected output is derived from the actual PE after linking.
    # Only the file contains these three segments. The preview handle
    # supplies the first two, the independent main handle supplies the tail.
    preview = b"Orbita-" + digest[16:28].encode("ascii")
    continuation = b"-" + digest[28:40].encode("ascii")
    tail = b"-APPROVED-" + digest[:16].encode("ascii")
    header = preview + continuation
    return header.ljust(16384, b".") + tail, header + tail


HIDDEN = b"Hidden sibling"
UTF8_DOCUMENT = "drop/data Отчёт.txt"


def prepare_document(work, *, utf8=False, series=False):
    """Build a standalone Microsoft x64 PE. Never execute guest code here."""
    source = Path(__file__).resolve().parents[1] / "crates/orbita-compat/tests/examples/viewer.rs"
    sysroot = Path(subprocess.check_output(["rustc", "--print", "sysroot"], text=True).strip())
    lld = sysroot / "lib/rustlib/x86_64-unknown-linux-gnu/bin/rust-lld"
    rustc = sysroot / "bin/rustc"

    def build(*args):
        subprocess.run(args, cwd=work, check=True, timeout=60)

    require(not series or utf8, "a second question requires the UTF-8 reader")
    libraries = {
        "KERNEL32": "GetCommandLineW GetLastError CreateFileW CreateFileA ReadFile CloseHandle "
                    "GetStdHandle WriteFile ExitProcess",
        "USER32": "MessageBoxW",
    }
    if utf8:
        libraries["KERNEL32"] += " WideCharToMultiByte LocalFree"
        libraries["SHELL32"] = "CommandLineToArgvW"
        libraries["USER32"] = "MessageBoxA MessageBoxW" if series else "MessageBoxA"
    for name, functions in libraries.items():
        definition = f"LIBRARY {name}.dll\nEXPORTS\n" + "\n".join(functions.split()) + "\n"
        (work / (name + ".def")).write_text(definition, encoding="ascii")
        build(lld, "-flavor", "link", "/lib", "/machine:x64",
              f"/def:{name}.def", f"/out:{name}.lib")
    build(rustc, "--edition=2024", "--crate-type=lib", "--emit=obj",
          "--target", "x86_64-pc-windows-msvc", "-Cpanic=abort", "-Copt-level=s",
          "-Ccodegen-units=1", *(["--cfg", "viewer_utf8"] if utf8 else []),
          *(["--cfg", "viewer_series"] if series else []), source, "-o", "viewer.obj")
    build(lld, "-flavor", "link", "/machine:x64", "/subsystem:windows", "/nodefaultlib",
          "/entry:WinMainCRTStartup", "/Brepro", "/out:viewer.exe",
          "viewer.obj", *(name + ".lib" for name in libraries))
    binary = (work / "viewer.exe").read_bytes()
    digest = sha256(binary).hexdigest()
    document, reply = document_data(digest)
    for piece in (reply[:19], reply[19:32], reply[32:]):
        require(piece not in binary, "document fragment is present in the reader")
    (work / "drop").mkdir()
    (work / (UTF8_DOCUMENT if utf8 else "drop/source.txt")).write_bytes(document)
    (work / "drop/unshared.txt").write_bytes(HIDDEN)
    print("Win64 document reader", digest, flush=True)
    return digest


def prepare_wizard(source, work):
    if source.is_symlink() or not source.is_file() or source.stat().st_size != 7168:
        raise ValueError("expected the verified NSIS UI preview build")
    with source.open("rb") as stream:
        data = stream.read(7169)
    if len(data) != 7168 or sha256(data).hexdigest() != WIZARD:
        raise ValueError("unexpected NSIS preview build, check compiler and source revisions")
    (work / "nsis.exe").write_bytes(data)
    print("Verified NSIS preview", WIZARD, flush=True)


def prepare_launcher(source, work):
    if source.is_symlink() or not source.is_file() or source.stat().st_size != 39056:
        raise ValueError("expected w64devkit.exe from W64DevKit x64 2.12.1")
    with source.open("rb") as stream:
        data = stream.read(39057)
    if len(data) != 39056 or sha256(data).hexdigest() != LAUNCHER:
        raise ValueError("unrecognized w64devkit.exe")
    (work / "w64devkit.exe").write_bytes(data)
    print("Verified W64DevKit 2.12.1 launcher", LAUNCHER, flush=True)


def recognize(frame, area):
    # Feed only the chosen region of the guest's actual screenshot to
    # Tesseract. The PPM written by QEMU remains unchanged on disk.
    width, _, rgb = frame
    x0, y0, x1, y1 = area
    rows = (rgb[(y * width + x0) * 3:(y * width + x1) * 3] for y in range(y0, y1))
    ppm = f"P6\n{x1 - x0} {y1 - y0}\n255\n".encode() + b"".join(rows)
    text = subprocess.check_output(
        ["tesseract", "stdin", "stdout", "-l", "eng", "--psm", "6"],
        # Tiny crops do not warrant a parallel OCR pool alongside a TCG guest.
        env={**os.environ, "OMP_THREAD_LIMIT": "1"}, input=ppm, timeout=15).decode(errors="replace")
    return " ".join(text.lower().split())


def check_page(text, expected):
    require("nsis" in text and "testing" in text, "missing application title")
    require(re.search(rf"\b{expected}\b", text), "missing active RT_DIALOG identifier")


def check_dialog(log, completed, pending=False, *, x86=False):
    """Require one matched park/resume per answered native process."""
    require("compat offloaded to AP worker" not in log, "unexpected interpreter")
    events = re.findall(r"^native: Windows (dialog parked|dialog resumed|ring3) "
                        r"pid=(\d+) calls=(\d+)([^\r\n]*)", log, re.M)
    require(len(events) == 3 * len(completed) + int(pending),
            f"unexpected Windows event count {events!r}")
    pe32 = re.findall(r"^native: PE32 ring3 pid=(\d+) imports=[1-9]\d* calls=(\d+)\r?$", log, re.M)
    expected = [(pid, calls) for kind, pid, calls, _ in events if kind != "dialog resumed"]
    require(pe32 == (expected if x86 else []), f"wrong PE32 execution records {pe32!r}")
    pids = set()
    for i, status in enumerate([*completed, *([None] if pending else [])]):
        parked, pid, calls, size = events[3*i]
        require(parked == "dialog parked" and pid not in pids and int(pid) and int(calls)
                and re.fullmatch(r" saved_bytes=\d+", size), "missing initial snapshot")
        pids.add(pid)
        if status is None:
            continue
        resumed, returned = events[3*i+1:3*i+3]
        require(resumed == ("dialog resumed", pid, calls, ""), "resumed a different frame")
        require(returned[:2] == ("ring3", pid) and int(returned[2]) > int(calls)
                and returned[3].startswith(f" exit={status} ")
                and returned[3].endswith(" unknown=0"), "unexpected continuation result")


def check_wizard(log, controls, *, done):
    """Match every resume to its parked frame and offered WM_COMMAND."""
    require("compat offloaded" not in log and "native: PE32 ring3" not in log,
            "unexpected execution path for the Win64 preview")
    events = re.findall(r"^native: Windows (dialog parked|dialog resumed|ring3) "
                        r"pid=(\d+) calls=(\d+)([^\r\n]*)", log, re.M)
    commands = re.findall(r"^native: USER32 command pid=(\d+) turn=(\d+) control=(\d+)\r?$",
                          log, re.M)
    require(len(events) == 2*len(controls) + 1 and len(commands) == len(controls),
            f"unexpected callback count {events!r} {commands!r}")
    pid = events[0][1]
    require(int(pid) > 0, "missing wizard owner")
    last = 0
    for i, control in enumerate(controls):
        parked, resumed = events[2*i:2*i+2]
        require(parked[:2] == ("dialog parked", pid) and int(parked[2]) > last
                and resumed == ("dialog resumed", pid, parked[2], "")
                and commands[i] == (pid, str(i+1), str(control)), "unmatched wizard command")
        last = int(parked[2])
    kind, owner, calls, detail = events[-1]
    require(owner == pid and int(calls) > last, "wizard process did not continue")
    if done:
        require(kind == "ring3" and detail.startswith(" exit=0 ") and detail.endswith(" unknown=0"),
                f"wizard did not exit cleanly {events[-1]}")
    else:
        require(kind == "dialog parked" and re.fullmatch(r" saved_bytes=\d+", detail),
                "missing pending wizard page")


def finish_launcher(qmp, serial, capture, review):
    # Used by the source-file test and by an independently installed
    # copy opened through the desktop launcher's keyboard search.
    area = (675, 379, 1215, 724)
    check_dialog(serial.read_text(errors="replace"), [])
    touch(qmp, 1024, 755)
    prompt = capture("launcher-dialog")
    require(changed(review, prompt, area) > 0.02, "question was not drawn")
    check_dialog(serial.read_text(errors="replace"), [], pending=True)
    question = recognize(prompt, (716, 539, 1153, 620))
    print("Launcher dialog:", question, flush=True)
    require("failed to launch a login shell" in question, "launcher did not report the missing shell")
    touch(qmp, 950, button_row(prompt, (997, 532, 1101, 717)))
    result = capture("launcher-result")
    require(changed(prompt, result, area) > 0.02, "no continuation result")
    status = recognize(result, (1130, 381, 1230, 443))
    print("Launcher result:", status, flush=True)
    check_dialog(serial.read_text(errors="replace"), [2])
    require("2" in status.split(), "launcher did not return its expected failure code")
    verify_guest(serial)


def review_command(name, direct, bare=False):
    if direct:
        return ("./" if bare else "run ") + name
    return "compat open " + name


def check_source(persisted, name, expected):
    require(sha256(persisted(name)).hexdigest() == expected, "source executable changed")
    print("DIRECT_WIN64_REVIEW_PASS", name, expected, flush=True)


def check_document_files(persisted, digest, *, utf8=False, cancel=False):
    data, reply = document_data(digest)
    path = UTF8_DOCUMENT if utf8 else "drop/source.txt"
    require(persisted(path) == data, "selected document moved or changed")
    require(persisted("drop/unshared.txt") == HIDDEN, "sibling moved or changed")
    if not cancel:
        require(persisted("approved") == reply, "reply does not match the selected header and tail")
    check_source(persisted, "viewer.exe", digest)


def check_document_series(log, *, pending, cancel):
    """One PID must stop twice, with a header read between the two stops."""
    require("compat offloaded to AP worker" not in log, "unexpected interpreter")
    events = [line for line in log.splitlines() if line.startswith("native: Windows ")]
    require(len(events) == (3 if pending else 5), f"wrong event count {events!r}")
    first = re.fullmatch(r"native: Windows dialog parked pid=([1-9]\d*) calls=45 "
                         r"saved_bytes=([1-9]\d*)", events[0])
    require(first, f"missing first question {events!r}")
    pid = first[1]
    prefix = f"native: Windows dialog resumed pid={pid} calls="
    require(events[1] == prefix + "45", f"wrong first continuation {events!r}")
    second = re.fullmatch(rf"native: Windows dialog parked pid={pid} calls=47 "
                          r"saved_bytes=([1-9]\d*)", events[2])
    require(second, f"missing second question {events!r}")
    if pending:
        require(not any(line.startswith(("desktop: builtin terminal", "shell-clock:"))
                        for line in log.splitlines()), "terminal before second answer")
        return
    require(events[3] == prefix + "47", f"wrong second continuation {events!r}")
    end = "52 exit=2" if cancel else "57 exit=0"
    require(re.fullmatch(rf"native: Windows ring3 pid={pid} calls={end} "
                         r"load_ms=\d+ run_ms=\d+ peak_threads=1 unknown=0", events[4]),
            f"wrong reader result {events!r}")


def check_document_calls(log, *, pending, utf8=False, cancel=False, series=False):
    """The reader opens A after 32 reads on W, then resumes both positions."""
    require(utf8 or not (cancel or series), "cancellation and a second question require UTF-8")
    if series:
        return check_document_series(log, pending=pending, cancel=cancel)
    check_dialog(log, [] if pending else [2 if cancel else 0], pending=pending)
    calls = re.findall(r"^native: Windows (dialog parked|dialog resumed|ring3) "
                       r"pid=\d+ calls=(\d+)\b", log, re.M)
    # The UTF-8 reader also splits argv and converts the title before
    # parking, then checks the resumed argv page and calls LocalFree.
    parked = "45" if utf8 else "43"
    finished = "50" if cancel else "56" if utf8 else "52"
    expected = [("dialog parked", parked)]
    if not pending:
        expected += [("dialog resumed", parked), ("ring3", finished)]
    require(calls == expected, f"unexpected shared reader calls {calls!r}")


def check_document_boot(log):
    """This scenario seeds a separate OrbitaFS disk, not a protected Live USB."""
    require("Orbita OS: persistent disk unavailable" not in log
            and "usb: RAM only:" not in log
            and "Orbita OS: orbitafs medium=" in log,
            "document test needs the seeded OrbitaFS disk, use a desktop test-kit EFI without Live USB")


def check_files_history(log, *, copied=False, utf8=False, cancel=False, series=False):
    """There must be no terminal or other program behind a launch from Files."""
    events = [line for line in log.splitlines()
              if line.startswith(("desktop: builtin terminal", "native:", "shell-clock:"))]
    if copied or cancel:
        check_document_calls(log, pending=False, utf8=utf8, cancel=cancel, series=series)
        total = 5 if series else 3
        if cancel:
            require(not copied and len(events) == total, f"unexpected copy after cancellation {events!r}")
        else:
            require(len(events) > total and events[total].startswith("desktop: builtin terminal opened "),
                    f"terminal was not opened after the document reader {events!r}")
            events = events[:total]
        require(all(line.startswith("native: Windows ") for line in events),
                f"unexpected activity before the document reader {events!r}")
    else:
        require(not events, f"unexpected activity before approval in Files {events!r}")


def exercise(qmp, out, root, verifier, *, launcher=False, wizard=False, x86=False, direct=False,
             document=None, from_files=False, utf8=False, cancel=False, series=False,
             document_program="viewer.exe", finish_document=None):
    serial = root / "serial.log"
    key, _, capture, persisted = actions(qmp, out, root, verifier, "window")
    gui["wait_ready"](serial, "software", 120)
    if document is not None:
        check_document_boot(serial.read_text(errors="replace"))
    if from_files:
        require(document is not None and direct, "Files requires an original document reader")
        move_pointer(qmp, 1770, 120)
        key("ctrl", "shift", "n")
    else:
        key("ctrl", "alt", "t")
    gui["wait_for_gui_cycles"](serial, 2)

    def type_text(text):
        def send(*codes, hold):
            qmp.call("send-key", keys=[dict(type="qcode", data=k) for k in codes],
                     **{"hold-time": hold})
        gui["type_console_text"](text, send)

    def command(text, shot=None):
        type_text(text)
        if shot:
            capture(shot)
        key("ret")
        gui["wait_for_gui_cycles"](serial, 2)

    def open_review(name, label, bare=False):
        line = review_command(name, direct, bare)
        print("Review command:", line, flush=True)
        command(line, label + "-command" if direct else None)
        return capture(label + "-review")

    def copied_answer(label, expected):
        # The input consists only of our fixed arithmetic/cancel strings.
        # The Orbita single-line field strips line endings on paste.
        touch(qmp, 960, 755)
        gui["wait_for_gui_cycles"](serial, 1)
        key("ctrl", "w")
        gui["wait_for_gui_cycles"](serial, 2)
        type_text("echo ")
        key("ctrl", "v")
        command(" > " + label)
        require(persisted(label) == expected, "unexpected application reply")
        print(label, expected, flush=True)

    marker = "compat offloaded to AP worker"
    area = (675, 379, 1215, 724)
    if document is not None:
        def settle():
            gui["wait_for_gui_cycles"](serial, 2)

        def drag(start, end, hover=False):
            def button(down):
                qmp.call("input-send-event", events=[
                    dict(type="btn", data=dict(button="left", down=down))
                ])
                time.sleep(0.22)
            move_pointer(qmp, *start)
            button(True)
            for i in range(1, 5):
                move_pointer(qmp, *(round(a + (b - a) * i / 4) for a, b in zip(start, end)))
            if hover:
                capture("document-hover")
            button(False)
            move_pointer(qmp, 1860, 880)
            settle()

        require(direct, "the document test requires an original Win64 executable")
        if from_files:
            home = capture("document-files")
            key("ctrl", "f")
            key("ctrl", "a")
            type_text(document_program)
            selected = capture("document-selected")
            require(changed(home, selected, (682, 295, 1312, 723)) > 0.005,
                    "no selected executable in Files")
            check_files_history(serial.read_text(errors="replace"))
            key("ret")
            capture("document-review")
            check_files_history(serial.read_text(errors="replace"))
        else:
            open_review(document_program, "document")
        check_dialog(serial.read_text(errors="replace"), [])
        # The review is the second window in both cases. Place Files at
        # the same final coordinates regardless of the launch route.
        drag((932, 278), (1532, 278))
        if from_files:
            drag((614, 249), (222, 305))
            key("ctrl", "f")
            key("ctrl", "a")
            type_text("drop")
            capture("document-folder")
            key("ret")
            settle()
        else:
            touch(qmp, 760, 490)
            settle()
            command("open files /home/user/drop")
            drag((678, 305), (222, 305))
        ready = capture("document-windows")
        drag((350, 394), (1532, 546), hover=True)
        offer = capture("document-approval")
        require(changed(ready, offer, (1272, 641, 1804, 727)) > 0.002, "no document caption")
        check_dialog(serial.read_text(errors="replace"), [])
        if from_files:
            check_files_history(serial.read_text(errors="replace"))
        # A separate foreground click authorizes this single version.
        touch(qmp, 1624, 755)
        prompt = capture("document-prompt")
        if finish_document is not None:
            # The upstream reader uses the same drop and review workflow.
            # It reports its result inside the window, without stdout.
            return finish_document(qmp, serial, capture, persisted, prompt)
        log = serial.read_text(errors="replace")
        check_document_calls(log, pending=True, utf8=utf8, cancel=cancel)
        if series:
            touch(qmp, 1640, button_row(prompt, (1597, 532, 1701, 717)))
            second = capture("document-second")
            require(changed(prompt, second, (1314, 555, 1750, 623)) > 0.002,
                    "the second question did not replace the first")
            check_document_series(serial.read_text(errors="replace"), pending=True, cancel=cancel)
            prompt = second
        touch(qmp, 1425 if cancel else 1640, button_row(prompt, (1597, 532, 1701, 717)))
        result = capture("document-result")
        require(changed(prompt, result, (1275, 379, 1815, 724)) > 0.02, "no reader result")
        check_document_calls(serial.read_text(errors="replace"), pending=False,
                             utf8=utf8, cancel=cancel, series=series)
        if cancel:
            check_document_files(persisted, document, utf8=True, cancel=True)
            # Neither copying nor starting a terminal is part of Cancel.
            check_files_history(serial.read_text(errors="replace"), utf8=True, cancel=True, series=series)
            missing = subprocess.run([verifier, "read", root / "disk.img", "/home/user/approved"],
                                     capture_output=True, timeout=5)
            require(missing.returncode == 3 and not missing.stdout, "response persisted after Cancel")
            verify_guest(serial)
            print("FILES_WIN64_DOCUMENT_CANCEL_PASS", document, flush=True)
            return
        touch(qmp, 1560, 755)
        settle()
        if from_files:
            key("ctrl", "alt", "t")
            settle()
            check_files_history(serial.read_text(errors="replace"), copied=True, utf8=utf8, series=series)
        else:
            touch(qmp, 1060, 490)
            settle()
        type_text("echo ")
        key("ctrl", "v")
        command(" > approved")
        check_document_files(persisted, document, utf8=utf8)
        capture("document-verified")
        check_document_calls(serial.read_text(errors="replace"), pending=False, utf8=utf8, series=series)
        verify_guest(serial)
        if from_files:
            print("FILES_WIN64_DOCUMENT_PASS", document, flush=True)
        print("DIRECT_WIN64_DOCUMENT_PASS", document, flush=True)
        return
    if wizard:
        if not direct:
            command("compat inspect nsis.exe > report")
            report = persisted("report")
            require(all(item in report for item in (
                b"USER32", b"DialogBoxParamW", b"CreateDialogParamW", b"SetWindowTextW",
                b"requires compat open")), "unexpected dialog imports")
        review = open_review("nsis.exe", "wizard")
        log = serial.read_text(errors="replace")
        require(marker not in log and "native: Windows" not in log, "premature execution")
        touch(qmp, 1024, 755)
        previous = review
        positions = {"next": 1096, "back": 932, "cancel": 766}
        controls = []
        route = ((102, "next"), (104, "next"), (103, "back"), (104, "next"),
                 (103, "next"), (106, "next"), (107, "cancel"))
        for i, (page, action) in enumerate(route):
            frame = capture(f"wizard-{i + 1}-{page}")
            check_wizard(serial.read_text(errors="replace"), controls, done=False)
            text = recognize(frame, (680, 404, 1185, 515))
            print("Dialog", page, text, "->", action, flush=True)
            check_page(text, page)
            require(changed(previous, frame, (677, 492, 1178, 661)) > 0.013, "unchanged body")
            y = button_row(frame, (1060, 629, 1145, 766))
            controls.append({"next": 1, "cancel": 2, "back": 3}[action])
            touch(qmp, positions[action], y)
            previous = frame
        result = capture("wizard-result")
        status = recognize(result, (1130, 381, 1230, 443))
        print("NSIS preview result:", status, flush=True)
        check_wizard(serial.read_text(errors="replace"), controls, done=True)
        require(re.search(r"\b0\b", status), "unexpected preview exit status")
        verify_guest(serial)
        if direct:
            check_source(persisted, "nsis.exe", WIZARD)
        print("NSIS_WIN32_DIALOG_PASS", flush=True)
        return
    if launcher:
        if not direct:
            command("compat inspect w64devkit.exe > report")
            report = persisted("report")
            require(b"USER32" in report and b"MessageBoxW" in report and b"CreateProcessW" in report,
                    "unexpected PE profile")
        review = open_review("w64devkit.exe", "launcher")
        log = serial.read_text(errors="replace")
        require(marker not in log and "native: Windows" not in log, "premature execution")
        finish_launcher(qmp, serial, capture, review)
        if direct:
            check_source(persisted, "w64devkit.exe", LAUNCHER)
        print("W64DEVKIT_LAUNCHER_DIALOG_PASS", flush=True)
        return

    for label, accept, expected in (("accepted", True, b"6 x 7 = 42"), ("cancelled", False, b"Cancelled")):
        review = open_review("window32.exe" if x86 else "window.exe", label, bare=not accept)
        previous = [] if accept else [0]
        check_dialog(serial.read_text(errors="replace"), previous, x86=x86)
        if accept:
            require(marker not in serial.read_text(errors="replace"),
                    "review started the worker without approval")
        touch(qmp, 1024, 755)
        prompt = capture(label + "-dialog")
        require(changed(review, prompt, area) > 0.02, "no native question")
        check_dialog(serial.read_text(errors="replace"), previous, pending=True, x86=x86)
        y = button_row(prompt, (997, 532, 1101, 717))
        touch(qmp, 1040 if accept else 827, y)
        result = capture(label + "-result")
        require(changed(prompt, result, area) > 0.02, "no continuation result")
        check_dialog(serial.read_text(errors="replace"), [*previous, 0 if accept else 2], x86=x86)
        copied_answer(label, expected)
    capture("verified")
    verify_guest(serial)
    if direct:
        sample = Path(__file__).resolve().parents[1] / "crates/orbita-compat/tests/examples/window.exe"
        check_source(persisted, "window.exe", sha256(sample.read_bytes()).hexdigest())
    print("COMPAT_USER32_MESSAGEBOX_PASS", flush=True)


def verify_guest(serial):
    log = serial.read_text(errors="replace")
    require(log.count("UEFI entry reached") == 1, "unexpected reboot")
    require("PANIC:" not in log and "Exception Type" not in log, "guest fault")


if __name__ == "__main__":
    parser = arguments(__doc__)
    profile = parser.add_mutually_exclusive_group()
    profile.add_argument("--document", action="store_true",
                         help="drop a file into a direct GUI review, requires x86_64-pc-windows-msvc")
    profile.add_argument("--document-files", action="store_true",
                         help="open the Win64 document reader directly from Files before terminal use")
    profile.add_argument("--document-utf8", action="store_true",
                         help="open a quoted Unicode name through Files and resume a UTF-8 question")
    profile.add_argument("--document-series", action="store_true",
                         help="resume MessageBoxA and then MessageBoxW on one document")
    parser.add_argument("--cancel-document", action="store_true",
                        help="cancel the last UTF-8 reader question and verify no answer was written")
    profile.add_argument("--x86", action="store_true", help="use the same Rust dialog for 32-bit Windows")
    profile.add_argument("--wizard", type=Path, help="NSIS preview PE from build-compat-nsis.py")
    profile.add_argument("--launcher", type=Path, help="verified upstream w64devkit.exe, requires tesseract-ocr-eng")
    parser.add_argument("--direct", action="store_true", help="type a literal Win64 file command and approve its review")
    args = parser.parse_args()
    if args.x86 and args.direct:
        parser.error("--direct requires a Win64 image")
    utf8 = args.document_utf8 or args.document_series
    from_files = args.document_files or utf8
    if from_files and args.direct:
        parser.error("Files opens the program without a terminal command")
    if args.cancel_document and not utf8:
        parser.error("--cancel-document requires --document-utf8 or --document-series")
    if args.document or from_files:
        with TemporaryDirectory(prefix="orbita-win-document-") as temp:
            work = Path(temp).resolve()
            digest = prepare_document(work, utf8=utf8, series=args.document_series)
            seed = "seed-win-document-utf8=" if utf8 else "seed-win-document="
            run(args, lambda *a: exercise(*a, direct=True, document=digest, from_files=from_files,
                                          utf8=utf8, cancel=args.cancel_document,
                                          series=args.document_series),
                cpus=2, seed=seed + str(work))
    elif args.wizard:
        with TemporaryDirectory(prefix="orbita-nsis-") as temp:
            work = Path(temp)
            prepare_wizard(args.wizard, work)
            run(args, lambda *a: exercise(*a, wizard=True, direct=args.direct),
                cpus=2, seed="seed-wizard=" + str(work.resolve()))
    elif args.launcher:
        with TemporaryDirectory(prefix="orbita-win32-") as temp:
            work = Path(temp)
            prepare_launcher(args.launcher, work)
            run(args, lambda *a: exercise(*a, launcher=True, direct=args.direct),
                cpus=2, seed="seed-launcher=" + str(work.resolve()))
    else:
        run(args, lambda *a: exercise(*a, x86=args.x86, direct=args.direct), cpus=2, seed="seed-window")
