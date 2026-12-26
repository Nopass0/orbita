"""Run actual focus changes over an isolated Orbita GOP guest."""
from pathlib import Path
import json
import runpy
import subprocess
import sys

if len(sys.argv) < 4:
    raise SystemExit('usage: python3 scripts/qemu-overlap-focus.py OUTPUT GUI_SMOKE QEMU_ARGS...')
out=Path(sys.argv[1])
out.mkdir(parents=True, exist_ok=True)
serial=out / 'serial.log'
if serial.exists():
    raise SystemExit('use a fresh output directory')
helper=runpy.run_path(sys.argv[2])
cmd=[a.replace('{serial}',str(serial)) for a in sys.argv[3:]]
with (out/'qemu.log').open('wb') as log:
    with subprocess.Popen([*cmd,'-qmp','stdio'],stdin=subprocess.PIPE,stdout=subprocess.PIPE,stderr=log) as proc:
        try:
            q=helper['Qmp'](proc.stdout,proc.stdin)
            helper['wait_ready'](serial,'software',90)
            def send(*keys):
                q.call('send-key',keys=[{'type':'qcode','data':k} for k in keys], **{'hold-time':130})
                helper['wait_for_gui_cycles'](serial,count=2,timeout=35)
            def shot(name):
                p=out/(name+'.ppm')
                q.call('screendump',filename=str(p))
                w,h,raw=helper['read_ppm'](p)
                assert (w,h)==(1920,1080)
                return b''.join(raw[(y*w+720)*3:(y*w+1150)*3] for y in range(516,704,3))
            send('ctrl','shift','n')
            shot('files-initial')
            send('ctrl','alt','t')
            terminal=shot('terminal-top')
            send('alt','tab')
            files=shot('files-top')
            send('alt','tab')
            back=shot('terminal-restored')
            fraction=lambda a,b:sum(x!=y for x,y in zip(a,b))/len(a)
            result={'changed':fraction(terminal,files),'restored_diff':fraction(terminal,back)}
            assert result['changed']>.20 and result['restored_diff']<.006,result
            assert 'PANIC:' not in serial.read_text(errors='replace')
            (out/'result.json').write_text(json.dumps(result,indent=2)+'\n')
            print('BUG1708_LIVE_ALTTAB_PASS',result,flush=True)
        finally:
            proc.terminate()
            try: proc.wait(timeout=8)
            except subprocess.TimeoutExpired: proc.kill(); proc.wait()
