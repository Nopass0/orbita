#!/usr/bin/env python3
"""Measure custom element registration in fresh trusted local V8 workers."""
import argparse
from hashlib import sha256
import json
from pathlib import Path
from statistics import median

from check_v8_inspector import require
from check_v8_timing import DOM, FLUSH, LOOKUP, MOUNT, REPLY, REPORT, TIMING, URL, done, request, run

NODES = 836
DEFINITIONS = 128
PROGRAM = """
let made=0;
for(let i=0;i<128;i++)
    customElements.define('x-'+i,class extends HTMLElement{constructor(){super();made++}});
if(made!==3)throw new Error('wrong upgrade count');
"""


def message(row):
    return 4, json.dumps(row, separators=(",", ":"))


def document(packed):
    # Identical preorder, with three real matches and many unrelated siblings.
    mount = json.loads(MOUNT)
    rows = mount[1]
    for key in range(4, NODES + 1):
        tag = {4: "x-0", 5: "x-96", 6: "x-127"}.get(key, "div")
        rows.append([key, 3, tag, [], ""])
    if not packed:
        return [(3, ""), message(mount), (5, URL)]

    mount[1] = None
    mount.append(True)
    shapes, ids, tags, records = [], {}, {}, []
    for key, parent, tag, attrs, _ in rows:
        if tag not in ids:
            ids[tag] = len(shapes)
            shapes.append([tag, attrs, 0])
        tags.setdefault(":" + tag, []).append(key)
        records.extend((parent, ids[tag], 0, NODES if key in (1, 3) else key))
    return [(3, ""), message(mount), message([9, 1, shapes, [""], records]),
            message([10, NODES, 2, 3, tags]), (5, URL)]


def measure(worker, packed):
    steps = document(packed) + [(0, PROGRAM)]
    raw = run(worker, request(1, TIMING | FLUSH, steps) + REPLY)
    header = LOOKUP + done(1, data=DOM + bytes(REPORT.size))[:-REPORT.size]
    require(len(raw) == len(header) + REPORT.size and raw.startswith(header),
            "unexpected DOM write, failed upgrade or missing V8 timings")
    stats = REPORT.unpack_from(raw, len(header))
    require(stats[:7] == (1, 1, 4 if packed else 2, 1, 0, 0, 1) and stats[-1] == 255,
            "wrong number of measured calls")
    return stats[10]  # Timing::Script, excluding bootstrap, mount and flush


CAPACITY = 2048
LIBRARY = """
const registry=customElements;
let ready=0, pendingFull=false, registryFull=false, newRejected=false;
for(let i=0;i<2048;i++) {
    const tag='x-'+i;
    const waiting=registry.whenDefined(tag);
    if(waiting!==registry.whenDefined(tag)) throw new Error('different promise');
    waiting.then(ctor=>{if(ctor===registry.get(tag)) ready++});
}
registry.whenDefined('x-overflow').catch(e=>{pendingFull=e.name==='QuotaExceededError'});
for(let i=0;i<2048;i++) registry.define('x-'+i,class extends HTMLElement {});
registry.whenDefined('x-2047').then(ctor=>{if(ctor===registry.get('x-2047')) ready++});
try { registry.define('x-overflow',class extends HTMLElement {}); } catch(e) { registryFull=e.name==='QuotaExceededError'; }
if(registry.get('x-overflow')) throw new Error('unexpected extra definition');
// Consumption releases all pending name slots independently of the full registry.
registry.whenDefined('x-new').catch(()=>{newRejected=true});
"""
CHECK = "if(ready!==2049 || !registryFull || !pendingFull || newRejected) throw new Error('registry');"


def check_capacity(worker, packed):
    first = request(1, FLUSH, document(packed) + [(0, LIBRARY)]) + REPLY
    response = run(worker, first + request(2, FLUSH, [(0, CHECK)]))
    require(response == LOOKUP + done(1, data=DOM) + done(2, data=DOM),
            "custom element registry capacity, promise identity or delivery failed")


def comparison(workers, pairs, packed):
    samples = []
    for i in range(pairs):
        order = reversed(workers) if i % 2 else workers
        samples.append({label: measure(workers[label], packed) for label in order})
    return dict(runs=samples, median={k: median(s[k] for s in samples) for k in workers})


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("worker", type=Path)
    parser.add_argument("--baseline", type=Path)
    parser.add_argument("--runs", type=int, default=8)
    args = parser.parse_args()
    if not 1 <= args.runs <= 64:
        parser.error("choose 1 to 64 runs")
    workers = {"original": args.baseline.resolve()} if args.baseline else {}
    workers["indexed"] = args.worker.resolve()
    hashes = {name: sha256(path.read_bytes()).hexdigest() for name, path in workers.items()}
    if len(set(hashes.values())) != len(workers):
        parser.error("the two workers must be different")
    for packed in (True, False):
        check_capacity(workers["indexed"], packed)
    sets = {name: comparison(workers, args.runs, name == "packed") for name in ("packed", "ordinary")}
    print(json.dumps(dict(scope="Synthetic document, host V8 script only, fresh process per run",
                          unit="microseconds", nodes=NODES, definitions=DEFINITIONS,
                          matched=3, capacity_verified=CAPACITY, worker_sha256=hashes, sets=sets), indent=2))


if __name__ == "__main__":
    main()
