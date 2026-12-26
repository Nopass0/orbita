"""Validate an offline V8 run. Report duration counters only."""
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


def timings(log):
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
    return dict(engine="V8", init_us=setup, compile_us=compile_us, run_us=run)
