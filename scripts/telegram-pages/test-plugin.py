import json
import os
import sys
import runpy
import tempfile
import subprocess
from pathlib import Path
# Exercise only mocks. No QEMU process, user program or kernel is started.
folder = Path(__file__).resolve().parent
harness = Path(sys.argv[1]).resolve(strict=True)
plugin = Path(os.environ["ORBITA_PAGE_PLUGIN"]).resolve(strict=True)
os.environ["ORBITA_PAGE_QEMU"] = sys.executable
with tempfile.TemporaryDirectory(dir=harness.parent) as d:
    root = Path(d)
    log = root/'serial.log'
    params = ['-accel','tcg','-smp','1','-serial',f'file:{log}','-display','none']
    wrap = runpy.run_path(str(folder / 'qemu-observe'))['command']
    for a in [params+['-plugin','example'],params[2:],params+['-serial','stdio'],[x if x!='tcg' else 'kvm' for x in params]]:
        try: wrap(a)
        except ValueError: pass
        else: raise AssertionError("unsafe command")
    argv, env = wrap(params)
    assert argv[1:3] == ['-plugin',str(plugin)]
    assert argv[3:] == params
    subprocess.run([str(harness)], env=env, check=True)
    output = Path(env['ORBITA_OBSERVE_RESULT'])
    sample=json.loads(output.read_text())
    assert sample["pages"]==4 and sample["read"]==1 and sample["written"]==1 and sample["executed"]==2
    assert sample["matched_launch"] and sample["presented"] and not sample["at_exit"] and not sample["invalid"]
    assert all(type(value) is int for key,value in sample.items() if key!='suite')
    assert output.parent==root
    try: wrap(params)
    except ValueError: pass
    else: raise AssertionError('duplicate metrics file')
    print('HOST_ONLY wrapper and output schema verified')
    verify=runpy.run_path(str(folder/'check-result.py'))['check']
    previous = {
        'suite': 'telegram-desktop', 'accelerator': 'tcg', 'cpus': 1,
        'telegram_native': True, 'telegram_direct': True, 'telegram_settings_closed': True,
        'elf_stats': False, 'cold_launch': {'login_ms': 2},
        'launch_medium': {'before_menu': 1, 'before_enter': 1, 'after_read': 2},
        'guest_timings': {'frames': 1, 'enosys': 0, 'protocol_errors': 0},
    }
    verify(sample,previous)
    for change in ({'entry_page_executed':0},{'at_exit':1},{'invalid':1},{'raw':'extra'},
                   {'matched_launch':0},{'presented':0},{'in_text':500000},
                   {'unique_sector_bytes_with_table':0},{'payload_blocks':3000}):
        try: verify({**sample, **change},previous)
        except ValueError: pass
        else: raise AssertionError('bad metrics accepted')
    for change in ({'cpus':2},{'accelerator':'kvm'},{'telegram_settings_closed':False},
                   {'launch_medium':{**previous['launch_medium'],'before_enter':0}},
                   {'guest_timings':{**previous['guest_timings'],'enosys':1}}):
        try: verify(sample,{**previous, **change})
        except ValueError: pass
        else: raise AssertionError('bad application controls accepted')
    print('HOST_ONLY checker passed with synthetic metrics and rejected 14 inconsistent controls')
