#!/usr/bin/env python3
"""Check three buffered-file contracts on one disposable OrbitaFS QEMU guest."""

import argparse
from pathlib import Path
import shutil
import runpy
import subprocess
import time
import hashlib

parser = argparse.ArgumentParser(description=__doc__)
for name in ("qemu", "esp", "pkg", "code", "vars", "verifier", "output"):
    parser.add_argument(f"--{name}", required=True, type=Path)
parser.add_argument("--qemu-data", type=Path)
args = parser.parse_args()
out = args.output.resolve()
out.mkdir()
gui = runpy.run_path(str(Path(__file__).with_name("gui-smoke.py")))
qemu = args.qemu.resolve()
efi = args.esp.resolve() / "EFI/BOOT/BOOTX64.EFI"
pkg = args.pkg.resolve()
code, orig_vars = args.code.resolve(), args.vars.resolve()
marks = (efi, pkg, code, orig_vars)
def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()
before = list(map(digest, marks))
serial, disk, pkcopy, vars_copy = [out / n for n in ["serial.log","disk.img","delivery.img","vars.fd"]]
shutil.copyfile(pkg, pkcopy)
shutil.copytree(args.esp, out / "esp")
shutil.copyfile(orig_vars, vars_copy)
verifier = args.verifier.resolve()
subprocess.run([verifier, "seed", disk], check=True)
cmd = [str(qemu)]
if args.qemu_data:
    cmd += ["-L", str(args.qemu_data.resolve())]
cmd += ["-machine", "q35", "-cpu", "qemu64", "-m", "512M", "-smp", "4",
    "-net", "none", "-device", "virtio-tablet-pci",
    "-drive",f"file={disk},format=raw,if=none,id=orbitadisk","-device","ich9-ahci,id=orbita_ahci",
    "-device","ide-hd,drive=orbitadisk,bus=orbita_ahci.0",
    "-drive",f"file={pkcopy},format=raw,if=none,id=orbitapkg","-device","ide-hd,drive=orbitapkg,bus=orbita_ahci.1",
    "-drive",f"if=pflash,format=raw,readonly=on,file={code}","-drive",f"if=pflash,format=raw,file={vars_copy}",
    "-drive",f"format=raw,file=fat:rw:{out / 'esp'}","-fw_cfg","opt/ovmf/XResolution,string=1920",
    "-fw_cfg","opt/ovmf/YResolution,string=1080","-display","none","-serial",f"file:{serial}","-no-reboot","-qmp","stdio"]
def log():
    return serial.read_text(errors="replace") if serial.exists() else ""
def await_any(predicate, timeout=55):
    end=time.monotonic()+timeout
    while time.monotonic()<end:
        value=log()
        if "PANIC:" in value or "Exception Type" in value:
            raise RuntimeError(value[-1800:])
        if predicate(value): return value
        time.sleep(.17)
    raise RuntimeError(log()[-3600:])
with subprocess.Popen(cmd, stdin=subprocess.PIPE, stdout=subprocess.PIPE) as vm:
    try:
        qmp=gui["Qmp"](vm.stdout,vm.stdin)
        gui["wait_ready"](serial,"software",95)
        await_any(lambda x:"pointer = virtio-tablet" in x)
        def frame():
            gui["wait_for_gui_cycles"](serial,count=1)
        def send(*names,hold=155):
            qmp.call("send-key",keys=[{"type":"qcode","data":n} for n in names],**{"hold-time":hold})
        def click(x,y):
            qmp.call("input-send-event",events=[{"type":"abs","data":{"axis":a,"value":round(v*32767/l)}} for a,v,l in [("x",x,1920),("y",y,1080)]])
            for down in [True,False]:
                qmp.call("input-send-event",events=[{"type":"btn","data":{"button":"left","down":down}}])
                time.sleep(.15)
        frame();click(934,1033);frame()
        def command(line):
            sym={"-":("minus",),"=":("equal",)," ":("spc",)}
            for c in line:
                send(*sym.get(c,("shift",c.lower()) if c.isupper() else (c,)))
                time.sleep(.45)
            frame()
            send("ret")
            frame()
        before_writes = gui["disk_sync_count"](serial)
        command("pkg install std-buffered-file")
        start = len(log())
        command("run std-buffered-file")
        expected = ("ORB_STD_BUFFERED_FILE_SEEK_OK", "ORB_STD_BUFFERED_FILE_LINES_OK",
            "ORB_STD_BUFFERED_FILE_SPLIT_OK", "app std-buffered-file exited with code 0")
        detail = await_any(lambda value: "app std-buffered-file exited with code " in value[start:])[start:]
        assert all(item in detail for item in expected), detail
        assert [detail.index(item) for item in expected] == sorted(detail.index(item) for item in expected)
        await_any(lambda value: value.count("vfs sync wrote ") > before_writes and "vfs sync wrote " in value[start:])
        print("Exact three ordered process markers and clean exit verified", flush=True)
        qmp.call("screendump",filename=str(out/"terminal.ppm"))
        assert gui["read_ppm"](out/"terminal.ppm")[:2] == (1920,1080)
        qmp.call("quit")
        assert vm.wait(timeout=12)==0
    finally:
        if vm.poll() is None:
            vm.kill();vm.wait(timeout=12)
subprocess.run([verifier, "verify-std-buffered", disk],check=True)
assert before==list(map(digest,marks))
print("ORB_STD_GROUPED_BUFFERED_FILES_PASS", before)
