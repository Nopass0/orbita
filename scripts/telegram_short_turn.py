"""Compare three fresh pairs without blending host, guest or scheduler clocks."""
import argparse
from hashlib import sha256
import json
from pathlib import Path

import desktop_usb_profile as launch
import frame_timing as timing
import telegram_short_input as short
import telegram_short_public as public
import telegram_short_response as response


API = public.API
verify_loader = API["USB"]["sibling"]("make-live-usb.py")["verify_loader"]
CONTROL = "fast-short-response"
TURN = "fast-short-input-turn"
PROFILED = (CONTROL, TURN)
FRAME = (CONTROL, "fast-short-frame-turn")
PRODUCTION = ("fast-short", "fast-short-combined")


def order(pair):
    if pair not in (PROFILED, FRAME, PRODUCTION):
        raise ValueError("unknown pair of USB profiles")
    return pair, pair[::-1], pair


ORDER = order(PROFILED)


def boots(pair=PROFILED):
    for i, sequence in enumerate(order(pair), 1):
        for name in sequence:
            yield i, name, f"pair-{i}-{name}"


def check_turns(value, name):
    """Fallback is legal. Never count a missing admission as zero latency."""
    if type(value) is not dict or set(value) != set(response.ACTIONS):
        raise ValueError("missing scheduler proof")
    for edges in value.values():
        if (type(edges) is not dict or list(edges) not in ([], ["press"], ["release"], ["press", "release"])
                or (name != TURN and edges)):
            raise ValueError("unexpected button admission")
        for sample in edges.values():
            if (type(sample) is not dict or set(sample) != {"to_poll_us", "poll_us"}
                    or any(type(n) is not int or not 0 <= n < 2**64 for n in sample.values())):
                raise ValueError("unexpected scheduler measurement")
    return value


def measurements(row):
    guest = row[response.KEY]["guest"]
    times = dict(guest_start_us={k: row["guest_start"][k] for k in launch.DURATIONS},
                 host_observed_ns={**row["host_observed_ns"], **row[response.KEY]["host_observed_ns"]})
    for action in response.ACTIONS:
        data = guest[action]
        durations = {k: data[k] for k in response.FIELDS if k.endswith("_ns")}
        durations.update(read_commit_ns=data["release_commit_ns"] - data["release_read_ns"],
                         commit_accepted_ns=data["release_accepted_ns"] - data["release_commit_ns"])
        times[action + "_guest_ns"] = durations
    return times


def media(row):
    read = row["device_reads_after_selection_bytes"]
    operations = row["device_read_operations_after_selection"]
    if (type(read) is not int or type(operations) is not int or
            not API["CLIENT"]["SYSTEM"][0] <= read < 2**63 or read % 512 or
            not 0 < operations <= read // 512):
        raise ValueError("invalid device counters")
    return dict(bytes=read, operations=operations)


def compare(rows, pair=PROFILED):
    sequence = order(pair)
    control, trial = pair
    measured = pair != PRODUCTION
    if set(rows) != set(pair) or any(len(series) != len(ORDER) for series in rows.values()):
        raise ValueError("need three complete pairs")
    reports = {name: API["summary"](series, public.SETTINGS, measured, input_profile=measured)
               for name, series in rows.items()}
    if reports[control]["efi_sha256"] == reports[trial]["efi_sha256"]:
        raise ValueError("identical kernels")
    first = rows[control][0]
    deltas = {}
    for a, b in zip(rows[control], rows[trial], strict=True):
        for name, row in ((control, a), (trial, b)):
            if measured:
                check_turns(row["button_turn"], name)
            elif "button_turn" in row:
                raise ValueError("unexpected scheduler proof on ordinary kernel")
            if any(first[key] != row[key] for key in ("common_fat", "sha256", "system_files", "topology")):
                raise ValueError("different file layouts or CPU settings")
        if measured:
            base, test = measurements(a), measurements(b)
        else:
            base, test = (dict(host_observed_ns=r["host_observed_ns"], device=media(r)) for r in (a, b))
        for group, values in base.items():
            deltas.setdefault(group, []).append({k: test[group][k] - n for k, n in values.items()})
    if pair == FRAME:
        return dict(pairs=len(sequence), order=sequence, variants=reports,
                    frame_minus_control={group: short.spread(values) for group, values in deltas.items()})
    if not measured:
        return dict(pairs=len(sequence), order=sequence, variants=reports,
                    combined_minus_control={group: short.spread(values) for group, values in deltas.items()})
    receipts = [row["button_turn"] for row in rows[TURN]]
    routed = {action: sum("release" in r[action] for r in receipts) for action in response.ACTIONS}
    return dict(pairs=len(ORDER), order=ORDER, variants=reports, release_polls=routed,
                all_releases_routed=all(n == len(ORDER) for n in routed.values()),
                turn_minus_control={group: short.spread(values) for group, values in deltas.items()})


def publish(root, target, digests, pair=PROFILED):
    """Check all frames after timing. Export only the first pair, once per RGB digest."""
    target.mkdir()
    rows = {name: [] for name in pair}
    measured = pair != PRODUCTION
    files = {}
    for number, name, directory in boots(pair):
        source = root / directory
        if not public.exists(source):
            break
        done = public.exists(source / "short.json")
        filename = "short.json" if done else "short-failure.json"
        if not public.exists(source / filename):
            break
        row = public.read(source / filename)
        safe = public.public(row, done=done, measured=measured)
        if done:
            if row["efi_sha256"] != digests[name] or (response.KEY in row) != measured:
                raise ValueError("wrong kernel or missing input profile")
            if measured:
                safe["button_turn"] = check_turns(row["button_turn"], name)
            else:
                safe["device"] = media(row)
        dest = target / ("first-" + name)
        if number == 1:
            dest.mkdir()
        hashes = safe["rgb_sha256"] = {}

        def keep(key, shot):
            digest = hashes[key] = sha256(shot[2]).hexdigest()
            if number != 1 or digest in files:
                return False
            files[digest] = f"{dest.name}/{key}.png"
            return True

        public.images(source, dest, safe[timing.KEY]["events"], safe.get(response.KEY), keep=keep)
        API["write"](target, directory + ".json", safe)
        if not done:
            break
        rows[name].append(row)
    API["write"](target, "frames.json", files)
    total = sum(map(len, rows.values()))
    if total != 2 * len(ORDER):
        API["write"](target, "failed.json", dict(completed=total, requested=2*len(ORDER)))
        return None
    report = compare(rows, pair)
    API["write"](target, "summary.json", report)
    return report


def run(args):
    if getattr(args, "frame_turn", False):
        if not args.usb_profile:
            raise ValueError("frame-turn comparison needs the matched guest profiles")
        pair = FRAME
    else:
        pair = PROFILED if args.usb_profile else PRODUCTION
    paths = {pair[0]: args.efi, pair[1]: args.turn_efi}
    digests = {}
    for name, path in paths.items():
        data = path.read_bytes()
        verify_loader(data)
        digests[name] = sha256(data).hexdigest()
    if digests[pair[0]] == digests[pair[1]]:
        raise ValueError("need two different USB kernels")
    args.out.mkdir(parents=True)
    try:
        for _, name, directory in boots(pair):
            sample = argparse.Namespace(**vars(args))
            sample.efi = paths[name]
            sample.out = args.out / directory
            sample.input_profile = args.usb_profile
            row = API["trial"](sample, public.SETTINGS)
            if row["efi_sha256"] != digests[name]:
                raise ValueError("changed EFI during the comparison")
    finally:
        report = publish(args.out, args.public, digests, pair)
    if report is None:
        raise ValueError("missing completed boot")
    return report


def main():
    parser = API["arguments"](__doc__)
    parser.add_argument("--program", type=Path, required=True)
    parser.add_argument("--system", type=Path, required=True)
    parser.add_argument("--turn-efi", type=Path, required=True)
    parser.add_argument("--public", type=Path, required=True)
    kind = parser.add_mutually_exclusive_group(required=True)
    kind.add_argument("--usb-profile", action="store_true")
    kind.add_argument("--production", action="store_true",
                      help="compare uninstrumented full USB kernels with the combined candidate")
    parser.add_argument("--frame-turn", action="store_true",
                        help="measure the handoff after a committed frame instead of prioritizing input")
    args = parser.parse_args()
    if args.frame_turn and not args.usb_profile:
        parser.error("--frame-turn requires --usb-profile")
    if args.cpu_accelerator != "kvm" or args.program.name != "Telegram":
        parser.error("requires KVM and the original Telegram filename")
    client = API["CLIENT"]
    client["validate"](args.program, client["PROGRAM"])
    client["validate"](args.system, client["SYSTEM"])
    report = run(args)
    marker = "TELEGRAM_SHORT_TURN_PASS" if args.usb_profile else "TELEGRAM_SHORT_COMBINED_PASS"
    if args.frame_turn:
        marker = "TELEGRAM_SHORT_FRAME_PASS"
    print(marker, json.dumps(report), flush=True)


if __name__ == "__main__":
    main()
