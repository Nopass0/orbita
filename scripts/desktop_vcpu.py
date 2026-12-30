"""Post-timeout samples of one private test CPU. Never retain monitor text."""
import re
import time


# QEMU x86, both 32- and 64-bit modes. Only use the interrupt-enable bit
# and the privilege/halt flags. Do not parse a PC, address or stack.
STATE = re.compile(r"\b[ER]FL=([0-9a-fA-F]{8,16})\b[^\r\n]*?\bCPL=([0-3])\b[^\r\n]*?\bHLT=([01])\b")
COUNTERS = ("exits", "halt_exits", "halt_wakeup", "irq_injections", "irq_exits",
            "signal_exits", "pf_guest", "io_exits")


def flags(text):
    matches = STATE.findall(text) if type(text) is str else []
    if len(matches) != 1:
        raise ValueError("unrecognized CPU flags")
    bits, privilege, halted = matches[0]
    mode = {"0": "kernel", "3": "user"}.get(privilege, "other")
    return dict(mode=mode, halted=halted == "1", interrupts=bool(int(bits, 16) & 512))


def _state(qmp):
    status = qmp.call("query-status")
    if not isinstance(status, dict) or type(status.get("running")) is not bool:
        raise ValueError("invalid CPU run state")
    sampled = flags(qmp.call("human-monitor-command", **{"command-line": "info registers", "cpu-index": 0}))
    return dict(running=status["running"], **sampled)


def _counters(qmp):
    rows = qmp.call("query-stats", target="vcpu", providers=[dict(provider="kvm", names=list(COUNTERS))])
    if rows == []:
        return None
    if (type(rows) is not list or len(rows) != 1 or not isinstance(rows[0], dict)
            or rows[0].get("provider") != "kvm" or type(rows[0].get("stats")) is not list):
        raise ValueError("unexpected CPU statistics provider")
    counters = {}
    for item in rows[0]["stats"]:
        if (not isinstance(item, dict) or item.get("name") not in COUNTERS or item["name"] in counters
                or type(item.get("value")) is not int or not 0 <= item["value"] < 1 << 64):
            raise ValueError("invalid CPU statistic")
        counters[item["name"]] = item["value"]
    return counters or None


def _interval(qmp, kvm):
    # Send no monitor request between the two independent counter reads.
    start = time.monotonic_ns()
    # Some KVM hosts cannot supply binary vCPU counters. Keep the
    # privilege samples and distinguish an unsuccessful query from zero.
    unavailable = False
    try:
        before = _counters(qmp) if kvm else None
    except RuntimeError:
        unavailable, before = True, None
    time.sleep(.125)
    try:
        after = _counters(qmp) if kvm and not unavailable else None
    except RuntimeError:
        unavailable, before, after = True, None, None
    elapsed = time.monotonic_ns() - start
    if (elapsed <= 0 or (before or {}).keys() != (after or {}).keys()
            or before and any(after[k] < v for k, v in before.items())):
        raise ValueError("CPU counters changed or decreased")
    delta = {key: after[key]-v for key, v in before.items()} if before else None
    return dict(elapsed_ns=elapsed, kvm_delta=delta, counter_error=unavailable)


def sample(qmp):
    """Observe only after the last capture. Never pause or resume the guest."""
    kvm = qmp.call("query-kvm")
    if not isinstance(kvm, dict) or type(kvm.get("enabled")) is not bool:
        raise ValueError("invalid accelerator state")
    states, intervals = [_state(qmp)], []
    for _ in range(2):
        intervals.append(_interval(qmp, kvm["enabled"]))
        states.append(_state(qmp))
    return dict(kvm=kvm["enabled"], states=states, intervals=intervals)
