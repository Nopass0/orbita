#!/usr/bin/env python3
"""Check Files snapshot recovery twice in a new, disposable QEMU fixture."""
import argparse
import hashlib
import os
from pathlib import Path
import runpy
import shutil
import subprocess
from time import monotonic, sleep

parser = argparse.ArgumentParser(description=__doc__)
for name in ("efi", "packages", "ovmf_code", "ovmf_vars", "verifier", "output"):
    parser.add_argument(name, type=Path)
parser.add_argument("--invalid-snapshot", action="store_true", help="check valid raw CSS when the persisted snapshot cannot compile")
args = parser.parse_args()
base = args.output.resolve()
sources = [p.resolve(strict=True) for p in (args.efi, args.packages, args.ovmf_code, args.ovmf_vars)]
assert all(p.is_file() for p in sources), sources
_, _, code, vars = sources
verifier = args.verifier.resolve(strict=True)
assert verifier.is_file()
g = runpy.run_path(str(Path(__file__).with_name("gui-smoke.py")))
base.mkdir()
def checksum(path):
    with path.open("rb") as data:
        return hashlib.file_digest(data, "sha256").hexdigest()

before = [checksum(p) for p in sources]
disk = base / "restart.img"
subprocess.run([str(verifier), "seed-invalid-restart" if args.invalid_snapshot else "seed-restart", str(disk)], check=True)
qemu = [os.environ.get("QEMU_BIN", "qemu-system-x86_64")]
if data := os.environ.get("QEMU_DATA"):
    qemu.extend(("-L", data))
for n in [1,2]:
    dest=base/f'guest-{n}'
    esp=dest/'esp'
    boot=esp/'EFI/BOOT'
    boot.mkdir(parents=True)
    shutil.copyfile(sources[0],boot/'BOOTX64.EFI')
    (esp/'startup.nsh').write_text('fs0:\\EFI\\BOOT\\BOOTX64.EFI\n',encoding='ascii')
    shutil.copyfile(vars,dest/'vars.fd')
    serial=dest/'serial.log'
    q=[*qemu,'-machine','q35',
       '-accel','tcg','-cpu','qemu64','-m','512','-smp','4','-device','virtio-tablet-pci',
       '-drive',f'file={disk},format=raw,if=none,id=system','-device','ich9-ahci,id=ahci',
       '-device','ide-hd,drive=system,bus=ahci.0',
       '-drive',f'file={sources[1]},format=raw,snapshot=on,if=none,id=pkg',
       '-device','ide-hd,drive=pkg,bus=ahci.1',
       '-drive',f'if=pflash,format=raw,readonly=on,file={code}',
       '-drive',f'if=pflash,format=raw,file={dest/"vars.fd"}',
       '-drive',f'format=raw,file=fat:rw:{esp}','-net','none','-display','none',
       '-monitor','none','-qmp','stdio','-no-reboot','-serial',f'file:{serial}']
    with (dest/'qemu.log').open('wb') as log, subprocess.Popen(q,stdin=subprocess.PIPE,stdout=subprocess.PIPE,stderr=log) as proc:
        try:
            ctl=g['Qmp'](proc.stdout,proc.stdin)
            g['wait_ready'](serial,'software',80)
            def send(*keys, hold=120):
                ctl.call('send-key',keys=[{'type':'qcode','data':k} for k in keys],**{'hold-time':hold})
            def tick():
                g['wait_for_gui_cycles'](serial,count=1,timeout=50)
            send('ctrl','shift','n')
            tick()
            good=bytes.fromhex('214563')
            stale=bytes.fromhex('862443')
            frame=dest/'restored.ppm'
            deadline=monotonic()+14
            while True:
                ctl.call('screendump',filename=str(frame))
                w,h,pixels=g['read_ppm'](frame)
                assert (w,h)==(1920,1080)
                crop=b''.join(pixels[(y*w+780)*3:(y*w+1320)*3] for y in range(397,700))
                counts=[sum(crop[i:i+3]==c for i in range(0,len(crop),3)) for c in (good,stale)]
                if counts[0]>=1000:
                    assert counts[1]==0,counts
                    break
                assert monotonic()<deadline,counts
                sleep(.3)
            print(f'guest {n}: sampled visible last-good/stale counts {counts}',flush=True)
            send('ctrl','alt','t')
            tick()
            g['type_console_text'](f'cat /system/ui/apps/files/dark.css > /home/user/view{n}',send)
            tick()
            sync=g['disk_sync_count'](serial)
            send('ret')
            g['wait_for_disk_sync'](serial,sync,timeout=60)
            mode = 'restart-one' if n == 1 else 'restart-two'
            if args.invalid_snapshot:
                mode = f'invalid-{mode}'
            subprocess.run([str(verifier), mode, str(disk)], check=True)
            assert not any(t in serial.read_text(errors='replace') for t in ('PANIC:', 'Exception Type','Orbita OS panic'))
            ctl.call('quit')
            assert proc.wait(timeout=8)==0
        finally:
            if proc.poll() is None:
                proc.kill()
                proc.wait(timeout=5)
assert [checksum(p) for p in sources]==before
print('FILES_DESIGN_RESTART_PASS',before,flush=True)
