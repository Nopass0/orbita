"""Check real Terminal input and one successful native launch in a disposable guest."""
import os
import runpy
import subprocess
import sys
from pathlib import Path

src = Path(__file__).resolve().parent.parent
capacity = sys.argv[1:2] == ["--capacity"]
args = sys.argv[2:] if capacity else sys.argv[1:]
out = Path(args[0]).resolve()
shim = runpy.run_path(str(src / "scripts/gui-smoke.py"))
serial = out / "serial.log"
qemu = args[1:]
assert qemu and not serial.exists()
with (out / "qemu.log").open("wb") as errors:
    child = subprocess.Popen([*qemu, "-qmp", "stdio"], stdin=subprocess.PIPE,
                             stdout=subprocess.PIPE, stderr=errors)
    try:
        qmp = shim["Qmp"](child.stdout, child.stdin)
        def send(*names, hold=155):
            qmp.call("send-key", keys=[{"type": "qcode", "data": key} for key in names],
                     **{"hold-time": hold})
        shim["wait_ready"](serial, "software", 100)
        send("ctrl", "alt", "t")
        shim["wait_for_gui_cycles"](serial, count=2)
        before = serial.read_text(errors="replace")
        sync = shim["disk_sync_count"](serial)
        command = "sh /home/stdin-capacity.sh" if capacity else "sh /home/order.sh"
        shim["type_console_text"](command, send)
        shim["wait_for_gui_cycles"](serial, count=2)
        send("ret")
        try:
            shim["wait_for_disk_sync"](serial, sync, timeout=35)
            shim["wait_for_gui_cycles"](serial, count=3)
        finally:
            qmp.call("screendump", filename=str(out / "terminal.ppm"))
        complete = serial.read_text(errors="replace")
        delta = complete[len(before):]
        assert "PANIC:" not in delta and "Exception Type" not in delta
        expected_launches = 3 if capacity else 1
        assert delta.count("[app] exit ring3 code=0") == expected_launches, "unexpected count of native launches"
        if capacity:
            assert "ORB_ROOT_STDIN_UNEXPECTED_OVERSIZE_LAUNCH" not in delta
            assert delta.count("ORB_ROOT_STDIN_RUST_PASS:capacity") == 1
            assert delta.count("ORB_ROOT_STDIN_RUST_PASS:quoted") == 1
            assert delta.count("ORB_ROOT_STDIN_RUST_PASS:relative") == 1
        program = "stdin-rs" if capacity else "hello"
        assert delta.count(f"Orbita OS: app {program} exited with code 0") == expected_launches
        print("ORB_APPS_STDIN_CAPACITY_LAUNCH" if capacity
              else "ORB_APPS_REDIRECT_SINGLE_NATIVE_LAUNCH", flush=True)
    finally:
        child.terminate()
        try:
            child.wait(10)
        except subprocess.TimeoutExpired:
            child.kill()
            child.wait()
