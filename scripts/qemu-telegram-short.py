#!/usr/bin/env python3
"""Optional offline USB trial of three short clicks in a fresh Telegram session."""
import argparse
from contextlib import nullcontext
import json
from pathlib import Path
import runpy

import desktop_usb
import desktop_usb_index as index
import desktop_usb_pairs as pairs
import desktop_usb_profile as profile
import telegram_short_input as short
import telegram_short_record as video
import telegram_short_response as response
import telegram_short_work as work
from gui_fixture import actions, arguments, run


USB = runpy.run_path(str(Path(__file__).with_name("qemu-desktop-usb.py")))
CLIENT, BUILD = USB["CLIENT"], USB["BUILD"]


def write(out, name, row):
    (out / name).write_text(json.dumps(row, indent=2) + "\n")


def exercise(qmp, out, root, verifier, settings, digest, measured, record=False, *, input_profile=False, input_work=False):
    serial = root / "serial.log"
    key, _, capture, _ = actions(qmp, out, root, verifier, "short")
    before, target = USB["select"](qmp, serial, key, capture, run_button=True)
    baseline, first_op = CLIENT["media_stats"](qmp, operations=True)

    def current():
        text = serial.read_text(errors="replace")
        USB["boot_state"](text)
        if not text.startswith(before):
            raise ValueError("USB session changed during click sequence")
        return text

    probe = (response.Probe if input_profile else short.Probe)(qmp, out, capture, current, settings)
    try:
        with video.record(root, out) if record else nullcontext():
            changed = probe.run(target, USB["cold"], USB["WINDOW"])
        final, last_op = CLIENT["media_stats"](qmp, operations=True)
        after = current()
        reads, count = final - baseline, last_op - first_op
        if not 0 < count <= reads // 512 or reads % 512 or reads < CLIENT["SYSTEM"][0]:
            raise ValueError("inconsistent read-only USB activity")
        row = USB["result"](before, after, changed, reads, run_button=True,
                            full_system=True, usb_profile=measured, usb_input=input_profile, usb_action=input_work)
        volume = desktop_usb.partition(root / "packages.img")
        CLIENT["check_media"](volume, indexed=False)
        BUILD["require_archive_only"](volume)
        row.update(probe.report(), topology=pairs.confirm(before, after, 1), efi_sha256=digest,
                   settings_clicks=1, system_files=index.metadata(CLIENT, False),
                   common_fat=index.allocation(root / "packages.img", CLIENT),
                   device_read_operations_after_selection=count)
        short.check(row)
        if input_profile:
            row[response.KEY] = probe.response(after, row["pid"])
            response.check(row)
            if input_work:
                row[work.KEY] = work.parse(probe.first, probe.second, after, row["pid"])
            if measured:
                row["button_turn"] = response.turns(probe.first, probe.second, after, row["pid"])
        write(out, "short.json", row)
    except Exception:
        write(out, "short-failure.json", probe.report())
        raise


def trial(args, settings, *, record=False):
    files = {}

    def media(path):
        if files:
            raise ValueError("USB image reused")
        info = BUILD["build"](path, args.efi, args.system, None, [args.program],
                              first=index.inputs(CLIENT))
        files.update(info["files"])
        index.check_files(CLIENT, files, BUILD["LOADER"], False)

    def scenario(qmp, out, root, verifier):
        exercise(qmp, out, root, verifier, settings, files[BUILD["LOADER"]]["sha256"],
                 args.usb_profile, record=record, input_profile=args.input_profile,
                 input_work=getattr(args, "input_work", False))

    args.pkg = media
    run(args, scenario, network=False, cpus=1, memory_mib=3072, usb_boot=True, record_usb=record)
    return json.loads((args.out / "short.json").read_text())


def summary(rows, settings, measured, *, input_profile=False):
    values, guest = [], []
    for row in rows:
        if (row["settings"] != settings or row["program"] != CLIENT["MAIN"]
                or row["sha256"] != CLIENT["PROGRAM"][1]
                or row["system_files"] != index.metadata(CLIENT, False)
                or row["efi_sha256"] != rows[0]["efi_sha256"]
                or row["common_fat"] != rows[0]["common_fat"]
                or row["device_writes"] != 0 or row["network"] is not False
                or row["system_index"] is not False or row["double_clicks"] != 0
                or (row["run_clicks"], row["welcome_clicks"], row["settings_clicks"]) != (1, 1, 1)
                or ("guest_start" in row) != measured or (response.KEY in row) != input_profile):
            raise ValueError("different USB startup or input conditions")
        pairs.check_evidence(row["topology"], 1)
        index.checked(row["common_fat"], CLIENT)
        values.append(short.check(row))
        if measured:
            launch = profile.check(row["guest_start"], row["pid"], 1, CLIENT["SYSTEM"][0])
            guest.append({key: launch[key] for key in ("accepted_us", "submitted_us")})
    return dict(runs=len(rows), settings=settings, efi_sha256=rows[0]["efi_sha256"],
                host_observed_ns=short.spread(values),
                **({response.KEY: response.aggregate(rows)} if input_profile else {}),
                **work.aggregate(rows, input_profile),
                **({"guest_start": short.spread(guest)} if guest else {}))


def main():
    parser = arguments(__doc__)
    parser.add_argument("--program", type=Path, required=True)
    parser.add_argument("--system", type=Path, required=True)
    parser.add_argument("--click-ms", type=int, default=65, help="40 to 100, default 65")
    parser.add_argument("--hover-ms", type=int, default=25, help="10 to 150, default 25")
    parser.add_argument("--stable-ms", type=int, default=80, help="60 to 250, default 80")
    parser.add_argument("--runs", type=int, choices=range(1, 8), default=3)
    parser.add_argument("--usb-profile", action="store_true", help="require desktop-usb-profile EFI")
    parser.add_argument("--input-profile", action="store_true", help="require desktop-usb-input EFI")
    parser.add_argument("--input-work", action="store_true", help="require a matching desktop-input-work report")
    parser.add_argument("--record", action="store_true",
                        help="record a separate fresh boot outside all timing samples")
    args = parser.parse_args()
    if args.input_work and not args.input_profile:
        parser.error("--input-work requires --input-profile")
    if args.input_profile and (args.usb_profile or args.record):
        parser.error("--input-profile requires its own three-click trial")
    if args.cpu_accelerator != "kvm" or args.program.name != "Telegram":
        parser.error("requires --cpu-accelerator kvm and the original Telegram filename")
    try:
        settings = short.config(args.click_ms, args.hover_ms, args.stable_ms)
    except ValueError as error:
        parser.error(str(error))
    CLIENT["validate"](args.program, CLIENT["PROGRAM"])
    CLIENT["validate"](args.system, CLIENT["SYSTEM"])
    args.out.mkdir(parents=True)
    rows = []
    for n in range(1, args.runs + 1):
        sample = argparse.Namespace(**vars(args))
        sample.out = args.out / f"run-{n}"
        try:
            rows.append(trial(sample, settings))
        except Exception as error:
            write(args.out, "failed.json", dict(completed=n-1, failed_run=n, requested=args.runs,
                                                settings=settings, error=type(error).__name__))
            raise
    report = summary(rows, settings, args.usb_profile, input_profile=args.input_profile)
    write(args.out, "summary.json", report)
    if args.record:
        # A fourth cold boot for video only. A longer confirmation window
        # keeps each verified control visible to the independent recorder.
        sample = argparse.Namespace(**vars(args))
        sample.out = args.out / "video"
        replay = trial(sample, dict(settings, stable_ms=250), record=True)
        if any(replay[k] != rows[0][k] for k in ("efi_sha256", "sha256", "system_files", "common_fat")):
            raise ValueError("recording must use the same boot image and client")
        video.verify(sample.out)
        (sample.out / "capture.mp4").rename(sample.out / "telegram.mp4")
    print("TELEGRAM_SHORT_PASS", json.dumps(report), flush=True)


if __name__ == "__main__":
    main()
