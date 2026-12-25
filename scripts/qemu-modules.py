#!/usr/bin/env python3
"""Build, edit, hot reload and re-open a module through real guest input.

The only host mutations are creation of an empty private test volume and
capture of screenshots. Source, executable and result files come from the
guest. Both boots have no network adapter. Use --arm for an ARM64 Image.
"""
import runpy
from pathlib import Path
import subprocess
import sys
import tempfile
import time

from gui_fixture import actions, arguments, gui, run
from orbita_disk import create

SAMPLE = Path(__file__).resolve().parents[1] / "crates/orbita-ui/src/shell/modules/sample.wat"
WAT = "Modules/thermo.wat"
WASM = "Modules/thermo.wasm"
MAGIC = b"\x00asm\x01\x00\x00\x00"


class Session:
    def __init__(self, qmp, root, verifier, out, *, mobile=None, arm=False, reboot=False, editor_actions=False):
        self.log = root / "serial.log"
        self.disk = root / ("phone.img" if arm else "disk.img")
        self.verifier = verifier
        self.mobile = mobile
        self.editor_actions = editor_actions
        self.arm = arm
        self.qmp = qmp
        key, _, capture, _ = actions(qmp, out, root, verifier, "module")
        self.key = key
        if mobile:
            def phone_frame(label):
                self.settle(2)
                mobile.frame("module-" + label)
            self.capture = phone_frame
        else:
            self.capture = capture
            gui["wait_ready"](self.log, "software", 155)
        if mobile and not reboot:
            page = runpy.run_path(str(Path(__file__).with_name("qemu-mobile.py")))
            page["developer_page"](mobile, enable=True, prefix="module-")
            mobile.tap(175, 598 if editor_actions else 298)
        else:
            key("ctrl", "alt", "t")
        self.capture("reboot" if reboot else ("sample" if editor_actions and mobile else "terminal"))

    def settle(self, count=1):
        if self.mobile:
            self.mobile.settle(count)
        else:
            gui["wait_for_gui_cycles"](self.log, count)

    def command(self, line):
        def press(*codes, hold):
            self.qmp.call("send-key", keys=[dict(type="qcode", data=k) for k in codes],
                          **{"hold-time": hold})
        gui["type_console_text"](line, press)
        self.key("ret")
        self.settle()

    def expect(self, name, expected):
        deadline = time.monotonic() + 85
        while time.monotonic() < deadline:
            state = self.log.read_text(errors="replace")
            if any(tag in state for tag in ("PANIC:", "Exception Type", "ARM64 panic", "ARM64 fault")):
                raise RuntimeError("guest stopped during module build")
            answer = subprocess.run([self.verifier, "read", self.disk, "/home/user/" + name],
                                    capture_output=True, timeout=6)
            if answer.returncode == 0:
                data = answer.stdout
                if expected(data) if callable(expected) else data == expected:
                    print("verified", name, len(data), "bytes", flush=True)
                    return data
            time.sleep(0.3)
        self.capture("missing-" + Path(name).stem)
        raise TimeoutError(f"missing or incorrect {name}, got {answer.stdout[:200]!r}")


def exercise(s):
    sample = SAMPLE.read_bytes()
    if not sample.endswith(b"i32.const 32\n    i32.add))\n"):
        raise RuntimeError("sample changed, update the key sequence")
    if s.editor_actions:
        # On mobile the sample is created directly from Developer settings.
        if not s.mobile:
            s.command("module sample")
        s.expect(WAT, sample)
        s.settle(2)
        s.key("ctrl", "shift", "ret")
    else:
        s.command("module new thermo")
        s.expect(WAT, sample)
        s.command("module watch thermo 20")
    initial = s.expect(WASM, lambda b: b.startswith(MAGIC))
    if not s.arm and "module offloaded to AP worker " not in s.log.read_text(errors="replace"):
        raise RuntimeError("expected a background CPU on x86-64")
    if not s.editor_actions:
        s.command("module eval thermo 20 > before")
        s.expect("before", "68 °F\n".encode())
        s.capture("compiled")
        s.command("module edit thermo")
    else:
        s.settle()
    s.capture("editor")
    s.key("ctrl", "end")
    s.key("up")
    s.key("up")
    s.key("end")
    s.key("backspace")
    s.key("5")
    s.settle()
    s.key("ctrl", "s")
    edited = sample.replace(b"i32.const 32", b"i32.const 35")
    s.expect(WAT, edited)
    current = s.expect(WASM, lambda b: b != initial and b.startswith(MAGIC))
    s.capture("published")
    # Invalid source may be saved, but it must never replace the executable.
    s.key("ctrl", "home")
    s.key("x")
    s.settle()
    s.key("ctrl", "ret" if s.editor_actions else "s")
    s.expect(WAT, b"x" + edited)
    s.settle(3)
    s.capture("invalid")
    s.key("ctrl", "w")
    s.settle(2)
    if s.mobile:
        s.key("ctrl", "alt", "t")
        s.settle(2)
    s.command("module eval thermo 20 > after")
    s.expect("after", "71 °F\n".encode())
    s.expect(WASM, current)
    s.command("cat after")
    s.capture("last-good")
    if s.editor_actions:
        print("MODULE_EDITOR_ACTIONS_PASS", flush=True)
    print("MODULE_HOT_RELOAD_PASS", flush=True)
    return current


def cold(s, current):
    s.expect(WASM, current)
    s.expect(WAT, lambda b: b.startswith(b"x;; Orbita"))
    s.command("module eval thermo 20 > cold")
    s.expect("cold", "71 °F\n".encode())
    s.command("cat cold")
    s.capture("restored")
    print("MODULE_COLD_BOOT_PASS", flush=True)


def x86_test():
    parser = arguments(__doc__)
    parser.add_argument("--phone", action="store_true")
    parser.add_argument("--editor-actions", action="store_true", help="Load from settings and use editor shortcuts")
    args = parser.parse_args()
    current = None

    def start(qmp, out, root, verifier):
        nonlocal current
        phone = None
        if args.phone:
            helpers = runpy.run_path(str(Path(__file__).with_name("qemu-mobile.py")))
            phone = helpers["Phone"](qmp, out, root)
        s = Session(qmp, root, verifier, out, mobile=phone, reboot=current is not None,
                    editor_actions=args.editor_actions)
        if current is None:
            current = exercise(s)
        else:
            cold(s, current)

    run(args, start, reboot=start, portrait=args.phone)


def arm_test():
    from arm_fixture import Guest, arm, arguments as arm_arguments, parse
    parser = arm_arguments(__doc__)
    parser.add_argument("--arm", action="store_true")
    parser.add_argument("--editor-actions", action="store_true", help="Load from settings and use editor shortcuts")
    args = parse(parser)
    current = None
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        create(root / "phone.img", 32)
        for boot in ("modules", "modules-cold"):
            with arm["boot"](args, root, boot) as phone:
                g = Guest(args, root, phone)
                g.phone.settle(2)
                s = Session(phone.qmp, root, g.verifier, phone.out, mobile=g.phone,
                            arm=True, reboot=current is not None, editor_actions=args.editor_actions)
                if current is None:
                    current = exercise(s)
                else:
                    cold(s, current)


if __name__ == "__main__":
    if "--arm" in sys.argv:
        arm_test()
    else:
        x86_test()
