"""Validate a finite list of synthetic hardware changes before dispatch."""
import time

if __package__:
    from . import orbita_devices as radio, orbita_nearby as link, orbita_sensors as sensors
    from .orbita_pair_profile import integer, read_json
else:
    import orbita_devices as radio
    import orbita_nearby as link
    import orbita_sensors as sensors
    from orbita_pair_profile import integer, read_json


def event(words):
    """Restrict management records to supported device commands."""
    if (not words or len(words) > 5 or any(not w or not w.isascii() or not w.isprintable()
                                         or " " in w for w in words)):
        raise ValueError("Invalid event tokens")
    action, *values = words
    text = " ".join(words)
    if len(text) > 108:
        raise ValueError("Event too long")
    if action == "battery" and len(values) == 1:
        radio.charge(values[0])
    elif action == "signal" and len(values) == 1 and values[0].isdigit():
        if int(values[0]) not in (*range(32), 99):
            raise ValueError("Expected signal 0..31 or 99")
    elif action == "sim" and len(values) == 1 and values[0] in radio.SLOTS[1:]:
        pass
    elif action == "ring" and len(values) == 1 and radio.number(values[0]):
        pass
    elif action in ("hangup", "busy") and not values:
        pass
    elif not sensors.Sensors().update(text):
        raise ValueError("Unknown event or invalid device value")
    return text


def command(item):
    if not isinstance(item, dict) or set(item) != {"at_ms", "guest", "event", "args"}:
        raise ValueError("Expected at_ms, guest, event and args")
    moment = integer(item["at_ms"], 0, 3_600_000, "at_ms")
    slot, action, args = item["guest"], item["event"], item["args"]
    if not isinstance(action, str) or not isinstance(args, list) or any(
            type(v) not in (int, str) for v in args):
        raise ValueError("Expected event name and string or integer arguments")
    if slot == "link" and action == "usb" and args in (["off"], ["on"]):
        message = "usb " + args[0]
    elif slot in link.SLOTS and action in ("connect", "disconnect") and not args:
        message = action + " " + slot
    elif slot in link.SLOTS:
        message = "event " + slot + " " + event([action, *map(str, args)])
    else:
        raise ValueError("Expected guest a, b or a link event")
    return moment, message


def load(path):
    values = read_json(path)
    if not isinstance(values, dict) or set(values) != {"version", "steps"}:
        raise ValueError("Expected scenario version and steps")
    integer(values["version"], 1, 1, "version")
    steps = values["steps"]
    if not isinstance(steps, list) or not 1 <= len(steps) <= 256:
        raise ValueError("Expected 1..256 steps")
    plan = [command(item) for item in steps]
    if any(a[0] > b[0] for a, b in zip(plan, plan[1:])):
        raise ValueError("Scenario times must be non-decreasing")
    return plan


def dispatch(root, commands, *, check=False):
    if check:
        return {"steps": len(commands), "duration_ms": commands[-1][0], "validated": True}
    start = time.monotonic()
    for step, (ms, request) in enumerate(commands, 1):
        delay = start + ms / 1000 - time.monotonic()
        if delay > 0:
            time.sleep(delay)
        result = link.control(root / "run", request)
        if "error" in result:
            raise ValueError(f"Device event {step} rejected: {result['error']}")
    return {"steps": len(commands), "completed": True}
