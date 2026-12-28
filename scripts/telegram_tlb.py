"""Cross-check fresh sparse invalidations against one cold direct-reader boot."""
import re

PREFIX = "linux: Telegram sparse tlb "
RANGES = ((1, 1), (2, 4), (5, 8), (9, 16), (17, 512))
FIELDS = ("limit", "image", "exec", "anon", "cr3", "invlpg", "invalid")
ROW = re.compile(" ".join(key + r"=([0-9]+)" for key in FIELDS)
                 + r" bins=" + ",".join([r"([0-9]+)/([0-9]+)/([0-9]+)"] * len(RANGES)))


def parse_stats(text, limit):
    """Check work and timing bins. Empty bins carry no synthetic time."""
    match = ROW.fullmatch(text)
    if not match or limit not in (0, 4, 16):
        raise ValueError("malformed sparse TLB counters or unknown threshold")
    fields = list(map(int, match.groups()))
    if any(n >= 1 << 64 for n in fields):
        raise ValueError("sparse TLB counter overflow")
    row = dict(zip(FIELDS, fields))
    if row["limit"] != limit or row["invalid"]:
        raise ValueError("unexpected sparse TLB mode or invalid target")
    row["bins"] = []
    totals = dict(calls=0, pages=0, ns=0)
    cr3 = invlpg = 0
    for i, (low, high) in enumerate(RANGES):
        p = len(FIELDS) + i * 3
        calls, pages, ns = fields[p:p + 3]
        if not low * calls <= pages <= high * calls or (not calls and ns):
            raise ValueError("impossible sparse TLB bin")
        sample = dict(calls=calls, pages=pages, ns=ns)
        row["bins"].append(sample)
        for key in totals:
            totals[key] += sample[key]
        if high <= limit:
            invlpg += pages
        else:
            cr3 += calls
    if (row["image"] + row["exec"] + row["anon"] != totals["calls"]
            or row["cr3"] != cr3 or row["invlpg"] != invlpg):
        raise ValueError("pages or decisions disagree with the sparse TLB policy")
    return dict(row, **totals)


def snapshots(log, guest, cpus, limit):
    """Bind both cumulative reports to the actual snapshots of the same job."""
    topology = re.findall(r"^Orbita OS: smp AP bring-up started_cpus=(\d+) firmware_aps=(\d+)$", log, re.M)
    if (topology != [(str(cpus), str(cpus - 1))] or log.count("UEFI entry reached") != 1
            or log.count(PREFIX) != 2 or "PANIC:" in log or "Exception Type" in log):
        raise ValueError("sparse TLB experiment requires a single complete boot")
    out = {}
    position = 0
    for phase in ("first", "stop"):
        info = guest if phase == "first" else guest["stop"]
        elapsed = info["first_frame_ms" if phase == "first" else "elapsed_ms"]
        tag = f"linux: Telegram {phase} elapsed_ms="
        marker = (rf"^{tag}{elapsed} calls={info['calls']} timers={info['timers']} enosys=0 "
                  rf"clients=[1-9][0-9]* protocol_errors=0 frames={info['frames']} ")
        launch = re.search(marker, log, re.M)
        line = re.search(rf"^{PREFIX}{phase} (.*)$", log, re.M)
        if (not launch or not line or log.count(tag) != 1
                or not position <= launch.start() < line.start()):
            raise ValueError(f"missing or mismatched {phase} sparse TLB report")
        position = line.end()
        row = parse_stats(line[1], limit)
        cost = guest["primary_costs"][phase]
        if (row["exec"] < cost["reuse"]["faults"] or row["image"] < cost["borrow"]["faults"]
                or row["pages"] < guest["primary_pages"][phase]["pages"]
                or not 0 < row["ns"] < (elapsed + 1) * 1_000_000
                or (limit and not row["invlpg"])):
            raise ValueError("sparse TLB counters inconsistent with program publications")
        out[phase] = row
    for key in ("image", "exec", "anon", "cr3", "invlpg"):
        if out["stop"][key] < out["first"][key]:
            raise ValueError("sparse TLB counters regressed")
    for (low, high), before, after in zip(RANGES, out["first"]["bins"], out["stop"]["bins"]):
        calls, pages, ns = (after[key] - before[key] for key in ("calls", "pages", "ns"))
        if calls < 0 or ns < 0 or not low * calls <= pages <= high * calls or (not calls and ns):
            raise ValueError("inconsistent sparse TLB work after first frame")
    return out


def costs(rows):
    """Pool the first-frame samples in each size bin, without averaging ratios."""
    result = {}
    for i, (low, high) in enumerate(RANGES):
        calls, pages, ns = (sum(row["first"]["bins"][i][key] for row in rows)
                            for key in ("calls", "pages", "ns"))
        result[f"{low}-{high}"] = dict(calls=calls, pages=pages, ns=ns,
                                        pages_per_call=round(pages / calls, 3) if calls else None,
                                        ns_per_call=round(ns / calls, 3) if calls else None,
                                        ns_per_page=round(ns / pages, 3) if pages else None)
    return result
