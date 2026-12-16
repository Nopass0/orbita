"""Boot graphical and headless EFI images with no VGA in disposable QEMU."""
import hashlib
from pathlib import Path
import runpy
import shutil
import subprocess
import sys
import time

root, emulator, data, code, vars, seed, desktop, headless = map(Path, sys.argv[1:])
root.mkdir()
pcap_count = runpy.run_path("scripts/qemu-vm-static-link.py")["dhcp_discoveries"]

def sha(path):
    with path.open("rb") as f:
        return hashlib.file_digest(f, "sha256").hexdigest()

def boot(name, efi, expect):
    out = root / name
    esp = out / "esp"
    (esp / "EFI" / "BOOT").mkdir(parents=True)
    shutil.copyfile(efi, esp / "EFI" / "BOOT" / "BOOTX64.EFI")
    (esp / "startup.nsh").write_text("fs0:\\EFI\\BOOT\\BOOTX64.EFI\r\n")
    blank = out / "disk.img"
    subprocess.run([seed, blank, "server"], check=True, timeout=10)
    saved = out / "vars.fd"
    shutil.copyfile(vars,saved)
    serial, trace = out / "serial.log", out / "link.pcap"
    source_sha = {p: sha(p) for p in (efi, code, vars, blank)}
    with (out / "runner.log").open("xb") as log:
        p = subprocess.Popen([emulator, "-L", data, "-machine", "q35", "-accel", "tcg", "-cpu", "qemu64",
            "-m", "512", "-smp", "1", "-vga", "none", "-display", "none", "-monitor", "none",
            "-no-reboot", "-serial", f"file:{serial}",
            "-drive", f"if=pflash,format=raw,readonly=on,file={code}",
            "-drive", f"if=pflash,format=raw,file={saved}",
            "-drive", f"format=raw,file=fat:rw:{esp}",
            "-drive", f"format=raw,if=none,id=disk,snapshot=on,file={blank}",
            "-device", "ich9-ahci,id=orbita_ahci", "-device", "ide-hd,drive=disk,bus=orbita_ahci.0",
            "-netdev", "user,id=link,restrict=on", "-device", "e1000,netdev=link,mac=52:54:00:77:00:01",
            "-object", f"filter-dump,id=trace,netdev=link,file={trace},maxlen=2048"], stdout=log, stderr=log)
        try:
            limit = time.monotonic() + 65
            while time.monotonic() < limit:
                assert p.poll() is None, f"{name} QEMU exited early"
                raw = serial.read_text(errors="replace") if serial.exists() else ""
                if expect in raw:
                    break
                time.sleep(0.20)
            else:
                raise TimeoutError(name)
            time.sleep(3)
            assert p.poll() is None, f"{name} QEMU stopped after milestone"
        finally:
            if p.poll() is None:
                p.terminate()
            try: p.wait(timeout=8)
            except subprocess.TimeoutExpired:
                p.kill()
                p.wait(timeout=5)
    raw = serial.read_text(errors="replace")
    assert "PANIC:" not in raw and "Exception Type" not in raw
    assert "gui first frame" not in raw and "framebuffer scene ready" not in raw
    assert all(sha(x) == y for x,y in source_sha.items()), "protected source modified"
    print(f"{name}: {expect}")
    return raw, trace

raw, _ = boot("desktop-negative", desktop, "Orbita OS: GOP unavailable")
assert "boot services exited" not in raw
raw, trace = boot("headless-server", headless, "Orbita OS: headless runtime ready (no framebuffer)")
assert "Orbita OS: headless profile skips UEFI GOP" in raw
assert "Orbita OS: boot services exited" in raw
assert "Orbita OS: VM link role=server ip=10.77.0.1/24 gateway=none dhcp=off" in raw
assert "mac=52:54:00:77:00:01 " in raw
assert "vfs bridge up" in raw
assert "GOP unavailable" not in raw
assert pcap_count(trace) == 0
print("No-GOP opt-in boot, exact server address, disk bridge, no DHCP; protected inputs unchanged")
