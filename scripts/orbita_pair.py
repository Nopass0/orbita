#!/usr/bin/env python3
"""Run and control two isolated Orbita VMs on a private Unix transport."""
import argparse
import asyncio
import json
import os
from pathlib import Path
import signal
import sys
import time

if __package__:
    from . import orbita_nearby as link, orbita_pair_profile as profile
    from . import orbita_pair_qmp as qmp, orbita_pair_scenario as scenario
    from .orbita_pair_guest import Guest
else:
    import orbita_nearby as link
    import orbita_pair_profile as profile
    import orbita_pair_qmp as qmp
    import orbita_pair_scenario as scenario
    from orbita_pair_guest import Guest


class Lab(link.Broker):
    """One broker, two separate processes and no host file or command bridge."""

    def __init__(self, root, values, roles, headless):
        super().__init__(root / "run", values["usb"])
        self.guests = {slot: Guest(root, slot, roles[slot], headless) for slot in link.SLOTS}
        self.locks = {slot: asyncio.Lock() for slot in link.SLOTS}
        self.done = asyncio.Event()
        self.closed = set()

    def status(self):
        result = super().status()
        result["guests"] = {slot: ({"busy": True} if self.locks[slot].locked() else guest.status())
                            for slot, guest in self.guests.items()}
        return result

    async def start(self, slot):
        async with self.locks[slot]:
            if self.done.is_set():
                raise ValueError("VM supervisor is stopping")
            self.closed.discard(slot)
            await asyncio.to_thread(self.guests[slot].boot)

    async def stop(self, slot):
        async with self.locks[slot]:
            await asyncio.to_thread(self.guests[slot].stop)
            self.closed.add(slot)

    async def request(self, request):
        try:
            parts = request.split()
            if request == "stop all":
                self.done.set()
                return {"stopping": True}
            if len(parts) >= 2 and parts[1] in self.guests:
                op, slot, *params = parts
                guest = self.guests[slot]
                if self.locks[slot].locked():
                    raise ValueError("Guest is busy")
                if op in ("start", "stop") and not params:
                    await (self.start(slot) if op == "start" else self.stop(slot))
                    return guest.status()
                if op in ("qmp", "event"):
                    async with self.locks[slot]:
                        if not guest.active():
                            raise ValueError("Guest is not running")
                        if op == "qmp":
                            return await asyncio.to_thread(
                                qmp.execute, guest.folder, guest.profile.kind, params)
                        scenario.event(params)
                        return await asyncio.to_thread(guest.event, params)
            return self.command(request)
        except (ValueError, OSError, OverflowError, TimeoutError) as exc:
            return {"error": str(exc)}

    async def supervise(self, smoke, deadline):
        start = time.monotonic()
        try:
            boots = await asyncio.gather(*(self.start(s) for s in link.SLOTS),
                                         return_exceptions=True)
            for result in boots:
                if isinstance(result, BaseException):
                    raise result
            emit(self.status())
            while not self.done.is_set():
                for slot, guest in self.guests.items():
                    if self.locks[slot].locked() or guest.process is None or guest.active():
                        continue
                    await self.stop(slot)
                    emit({"slot": slot, "exit": guest.exit_code})
                    if smoke:
                        raise RuntimeError(f"Guest {slot} exited before smoke completion")
                if self.closed == set(link.SLOTS):
                    break
                if smoke:
                    current = self.status()
                    if all(current[s] and current["guests"][s].get("booted")
                           and current["guests"][s].get("nearby_seen")
                           and not current["guests"][s]["device_errors"] for s in link.SLOTS):
                        emit({"result": "ORBITA_PAIR_BOOT_PASS", **current})
                        return
                    if time.monotonic() - start >= deadline:
                        raise TimeoutError("Waiting for both first frames and nearby guest ports")
                try:
                    await asyncio.wait_for(self.done.wait(), timeout=0.25)
                except asyncio.TimeoutError:
                    continue
            if smoke:
                raise RuntimeError("VM pair stopped before smoke completion")
        finally:
            self.done.set()
            results = await asyncio.gather(*(self.stop(s) for s in link.SLOTS), return_exceptions=True)
            for result in results:
                if isinstance(result, BaseException):
                    raise result


def emit(obj):
    print(json.dumps(obj, ensure_ascii=False, sort_keys=True), flush=True)


async def run(args):
    values, roles = profile.load(args.root)
    async with Lab(args.root, values, roles, args.headless or args.smoke) as lab:
        for sig in (signal.SIGINT, signal.SIGTERM):
            asyncio.get_running_loop().add_signal_handler(sig, lab.done.set)
        await lab.supervise(args.smoke, args.timeout)


def parse(arguments):
    parser = argparse.ArgumentParser(
        description=__doc__, epilog="Examples: pair init DIR --a arm64 --b phone | pair run DIR")
    actions = parser.add_subparsers(dest="op", required=True)
    for op in ("init", "show", "run", "status", "stats", "usb", "disconnect", "connect",
               "start", "stop", "event", "qmp", "scenario"):
        sub = actions.add_parser(op)
        sub.add_argument("root", type=Path, help="private directory containing pair.json")
        if op == "init":
            sub.add_argument("--profile", type=Path, help="version 1 JSON template for both guests")
            for slot in link.SLOTS:
                sub.add_argument("--" + slot, choices=profile.KINDS)
                sub.add_argument("--" + slot + "-image", type=Path, help="ARM64 Image or x86-64 EFI")
                sub.add_argument("--" + slot + "-camera", action="store_true",
                                 help="attach a synthetic camera using the bundled clip")
            sub.add_argument("--usb", choices=("on", "off"))
            sub.add_argument("--cpus", type=int)
            sub.add_argument("--ram", type=int, help="MiB per VM")
            sub.add_argument("--disk", type=int, help="MiB per private OrbitaFS volume")
        if op == "run":
            sub.add_argument("--headless", action="store_true")
            sub.add_argument("--smoke", action="store_true", help="exit after both guest boot markers")
            sub.add_argument("--timeout", type=int, default=180, help="smoke timeout in seconds")
        if op == "usb":
            sub.add_argument("slot", choices=("on", "off"))
        if op in ("start", "stop", "connect", "disconnect", "event", "qmp"):
            sub.add_argument("slot", choices=(*link.SLOTS, "all") if op == "stop" else link.SLOTS)
        if op in ("event", "qmp"):
            sub.add_argument("words", nargs=argparse.REMAINDER,
                             help="device command or QMP action (status, pause, resume, key, tap, hold, swipe, screenshot)")
        if op == "scenario":
            sub.add_argument("file", type=Path, help="validated version 1 JSON scenario")
            sub.add_argument("--check", action="store_true", help="validate without sending events")
    parsed = parser.parse_args(arguments)
    parsed.root = parsed.root.absolute()
    return parsed


def main(arguments=None):
    args = parse(arguments)
    if args.op == "init":
        values = profile.settings(args)
        profile.provision(args.root, values)
        emit(values)
    elif args.op == "show":
        emit(profile.load(args.root)[0])
    elif args.op == "run":
        profile.integer(args.timeout, 5, 1800, "timeout")
        asyncio.run(run(args))
    elif args.op == "scenario":
        profile.directory(args.root)
        emit(scenario.dispatch(args.root, scenario.load(args.file), check=args.check))
    else:
        profile.directory(args.root)
        words = getattr(args, "words", [])
        if args.op == "event":
            scenario.event(words)
        request = " ".join([args.op, *([args.slot] if hasattr(args, "slot") else []), *words])
        result = link.control(args.root / "run", request, timeout=35)
        if "error" in result:
            raise ValueError(result["error"])
        emit(result)


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError, RuntimeError, OverflowError) as problem:
        print(f"orbita-vm pair: {problem}", file=sys.stderr)
        raise SystemExit(1)
