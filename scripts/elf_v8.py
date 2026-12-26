"""Validate an offline V8 run. Report duration counters only."""
import json
import re

REQUIRED = [
    "[app] elf: starting @offline\t/home/v8",
    "[app] v8: engine=11.3.244.8-node.38",
    "[app] v8: platform ready",
    "[app] v8: isolate ready",
    "[app] v8: async result=42 no-node",
    "[app] v8: disposed",
    "[app] elf: @offline exit=0",
]
COSTS = re.compile(r"\[app\] v8: init_us=(\d{1,12}) compile_us=(\d{1,12}) run_us=(\d{1,12})")


def timings(log, dom=False):
    observed = [line for line in log.splitlines()
                if line.startswith(("[app] v8:", "[app] elf: starting ", "[app] elf: @offline "))]
    if len(observed) != len(REQUIRED) + 1:
        raise ValueError("expected a single V8 fixture and cost report")
    match = COSTS.fullmatch(observed.pop(4))
    if not match or observed != REQUIRED:
        raise ValueError("unexpected sequence of V8 calls or script result")
    setup, compile_us, run = map(int, match.groups())
    if setup + compile_us + run == 0:
        raise ValueError("no guest monotonic clock readings")
    result = dict(engine="V8", init_us=setup, compile_us=compile_us, run_us=run)
    if dom:
        if not log.index(REQUIRED[4]) < log.find(DOM_PREFIX) <= log.rfind(DOM_PREFIX) < log.index(REQUIRED[5]):
            raise ValueError("V8 browser packets outside the active isolate")
        extra, _ = dom_results(log)
        result.update(extra)
    elif DOM_PREFIX in log:
        raise ValueError("unexpected DOM, expected standalone V8")
    return result


DOM_PREFIX = "[app] v8.dom: "
CHUNK = re.compile(r"(41|42) ([0-9]{1,5}) ((?:[0-9a-f]{2}){1,80})")
DOM_COSTS = re.compile(
    r"dom_us=([0-9]{1,12}) vue_us=([0-9]{1,12}) "
    r"mount_us=([0-9]{1,12}) click_us=([0-9]{1,12})")


def packet(data, state):
    try:
        value = json.loads(data.decode("utf-8"))
        if (not isinstance(value, list) or len(value) not in (8, 10)
                or value[1:3] != [[], []] or value[5:8] != [None, None, 0]
                or value[4] is not (state == 42)):
            raise ValueError("unexpected response or network activity")
        rows = value[0]
        output, = [key for key, _, tag, attrs, _ in rows
                   if tag == "output" and ["id", "value"] in attrs]
        counter, = [text for _, parent, tag, _, text in rows
                    if tag == "#text" and parent == output]
        progress, = [attrs for _, _, tag, attrs, _ in rows
                     if tag == "div" and ["class", "bar"] in attrs]
        if (len(rows) != 20 or counter != str(state)
                or ["style", f"width: {2 * state}%;"] not in progress
                or not any(tag == "button" and ["id", "add"] in attrs
                           for _, _, tag, attrs, _ in rows)
                or not any(tag == "#text" and text == "Vue 3.5.13"
                           for _, _, tag, _, text in rows)):
            raise ValueError("missing Vue counter or stylesheet update")
    except (TypeError, RecursionError, ValueError) as error:
        raise ValueError("invalid V8 browser response") from error


def dom_results(log):
    """Recover the two bounded DOM replies. Only this fixed fixture uses serial transport."""
    lines = [line[len(DOM_PREFIX):] for line in log.splitlines() if line.startswith(DOM_PREFIX)]
    if not lines or not (costs := DOM_COSTS.fullmatch(lines.pop())):
        raise ValueError("missing V8 browser timings")
    elapsed = dict(zip(("dom_us", "vue_us", "mount_us", "click_us"), map(int, costs.groups())))
    if not sum(elapsed.values()):
        raise ValueError("missing guest timings")
    packets = {41: bytearray(), 42: bytearray()}
    current = 41
    for line in lines:
        match = CHUNK.fullmatch(line)
        if not match:
            raise ValueError("invalid V8 browser reply chunk")
        state = int(match[1])
        data = packets[state]
        if state < current or int(match[2]) != len(data) or len(data) % 80:
            raise ValueError("out of order V8 browser reply")
        current = state
        data.extend(bytes.fromhex(match[3]))
        if len(data) > 16384:
            raise ValueError("excessive V8 browser reply")
    for state, data in packets.items():
        packet(data, state)
    return elapsed, packets
