"""Local proof: Settings produces a burst, and DND clears visible popups immediately."""
import json, runpy, shutil, subprocess, sys, time
from pathlib import Path
root, image, qemu, qdata, code, vars = map(Path,sys.argv[1:])
root.mkdir()
esp=root/"esp"; dest=esp/"EFI"/"BOOT"; dest.mkdir(parents=True)
shutil.copyfile(image,dest/"BOOTX64.EFI")
(esp/"startup.nsh").write_text("fs0:\\EFI\\BOOT\\BOOTX64.EFI\n")
scratch=root/"vars.fd"; shutil.copyfile(vars,scratch)
serial=root/"serial.log"
h=runpy.run_path("scripts/gui-smoke.py")
cmd=[str(qemu),"-L",str(qdata),"-machine","q35","-accel","tcg","-cpu","qemu64","-smp","4","-m","768",
     "-drive",f"if=pflash,format=raw,readonly=on,file={code}","-drive",f"if=pflash,format=raw,file={scratch}",
     "-drive",f"format=raw,file=fat:rw:{esp}","-device","virtio-tablet-pci","-display","none","-monitor","none",
     "-qmp","stdio","-no-reboot","-net","none","-serial",f"file:{serial}"]
with (root/"qemu.log").open("wb") as log, subprocess.Popen(cmd,stdin=subprocess.PIPE,stdout=subprocess.PIPE,stderr=log) as proc:
 try:
  q=h["Qmp"](proc.stdout,proc.stdin)
  h["wait_ready"](serial,"software",70)
  boot=serial.read_text(errors="replace")
  for marker in ("paging: cr3 switched", "smp AP bring-up started_cpus=4", "frame allocator ready"):
   if marker not in boot:
    raise RuntimeError(f"diskless boot missing {marker}")
  def click(x,y, settle=.9):
   q.call("input-send-event",events=[{"type":"abs","data":{"axis":"x","value":round(x*32767/1920)}},
                                      {"type":"abs","data":{"axis":"y","value":round(y*32767/1080)}}])
   time.sleep(.65)
   for down in (True,False):
    q.call("input-send-event",events=[{"type":"btn","data":{"button":"left","down":down}}])
    time.sleep(.75)
   time.sleep(settle)
  def shot(name):
   path=root/(name+".ppm")
   q.call("screendump",filename=str(path))
   w,hgt,pixels=h["read_ppm"](path)
   assert (w,hgt)==(1920,1080)
   return pixels
  time.sleep(8)
  click(1198,1034,1.3)
  click(538,411,1.2)
  base=shot("notice-settings")
  # Each press posts one notice. Five rapid clicks exceed the four slots.
  q.call("input-send-event",events=[{"type":"abs","data":{"axis":"x","value":round(1269*32767/1920)}},
                                     {"type":"abs","data":{"axis":"y","value":round(408*32767/1080)}}])
  time.sleep(.2)
  for _ in range(5):
   for down in (True,False):
    q.call("input-send-event",events=[{"type":"btn","data":{"button":"left","down":down}}])
    time.sleep(.1)
  time.sleep(1.2)
  visible=shot("four-active-notices")
  before_quiet=time.monotonic()
  click(1284,344,.7)
  quiet=shot("quiet-existing-notices-cleared")
  assert time.monotonic()-before_quiet < 4.5, "popup lifetime could expire before the assertion"
  click(1269,408,.65)
  more=shot("quiet-new-notices-suppressed")
  click(1284,344,.7)
  again=shot("unmute-without-replay")
  def difference(a,b,y0,y1):
   points=[(y*1920+x)*3 for y in range(y0,y1,4) for x in range(1580,1882,9)]
   return sum(sum(abs(a[i+c]-b[i+c]) for c in range(3))>30 for i in points)/len(points)
  active=[difference(base,visible,60+82*i,109+82*i) for i in range(4)] + [difference(base,visible,442,467)]
  hidden={name:difference(base,img,55,365) for name,img in [("quiet",quiet),("new quiet",more),("unmute",again)]}
  result={"five_slot_differences":active,"silent_differences":hidden}
  print(json.dumps(result),flush=True)
  assert min(active[:4])>.25 and active[4]<.02, result
  assert max(hidden.values())<.02, result
  q.call("quit"); assert proc.wait(timeout=8)==0
 finally:
  if proc.poll() is None:
   proc.kill(); proc.wait(timeout=5)
