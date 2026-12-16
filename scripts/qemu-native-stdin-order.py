"""Check real Terminal input and one successful native launch in a disposable guest."""
import os
import runpy
import subprocess
import sys
from pathlib import Path

src = Path(__file__).resolve().parent.parent
out = Path(sys.argv[1]).resolve()
shim = runpy.run_path(str(src / "scripts/gui-smoke.py"))
serial = out / "serial.log"
qemu = sys.argv[2:]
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
        shim["type_console_text"]("sh /home/order.sh", send)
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
        assert delta.count("[app] exit ring3 code=0") == 1, "unexpected count of native launches"
        assert delta.count("Orbita OS: app hello exited with code 0") == 1
        print("ORB_APPS_REDIRECT_SINGLE_NATIVE_LAUNCH", flush=True)
    finally:
        child.terminate()
        try:
            child.wait(10)
        except subprocess.TimeoutExpired:
            child.kill()
            child.wait()
