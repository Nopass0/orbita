"""Observe a normal Phone build without accepting test-kit or terminal output."""
from hashlib import sha256
import time

import arm_fixture
import check_android_native as x86

require = arm_fixture.require

# Approved dark 480 x 1040 card. Verify the provider count, the entered
# Application.onCreate method and the warning that Activity was not reached.
# The pending dependency is checked by the diagnostic, outside this crop.
# These rectangles exclude action buttons, clocks and pointers.
INSTALLED = "772def9fc085e6d1254a00d1c0ed45f0f1b64bcc0eb36ce4f37af699ff34133b"
COMPLETE = "8609b031883646b8ece9ec70d860fb0be1268662b399706b42c36254f27cb82f"
ENTERED = "00418c951a243d495e3af4bae8ff1f76c4c7bd742c1ccb44e5c35f3857b10335"
STOPPED = "ed211ecbc498e8f05f1f9429af77743ebc29a8b84dea8e94c8334a0a4db9be27"


def matches(frame, expected, bounds=(26, 225, 234, 287)):
    """An intermediate drawing or any other stop must fail."""
    if len(frame) != 480 * 1040 * 3:
        return False
    data = sha256()
    left, top, right, bottom = bounds
    for y in range(top, bottom):
        data.update(frame[3*(480*y+left):3*(480*y+right)])
    return data.hexdigest() == expected


def completed(frame):
    return (matches(frame, COMPLETE, (26, 225, 268, 287))
            and matches(frame, ENTERED, (26, 298, 219, 328))
            and matches(frame, STOPPED, (24, 860, 250, 908)))


def boot(text, arm, totals, openings):
    """Retail x86 has no ring-3 trace. Retail ARM logs actual EL0 entries."""
    first, other = ("Orbita Phone ARM64 EL1", "UEFI entry reached")
    if not arm:
        first, other = other, first
    require(text.count(first) == 1 and other not in text, "unexpected or missing release boot")
    for item in ("APK prologue ", "APK stream ", "APK input linked ", x86.PREFIX, "PANIC:",
                 "Exception Type", "panicked at", "ARM64 panic", "ARM64 fault", "disk error",
                 "flushed=false", "android offloaded to AP worker"):
        require(item not in text, "wrong build, dispatch path or guest error")
    ready, seen = False, 0
    for line in text.splitlines():
        if "ARM64 APK " not in line:
            continue
        require(arm, "foreign EL0 event")
        if line == arm_fixture.READY:
            require(not ready, "duplicate EL0 boot")
            ready = True
            continue
        event = arm_fixture.EVENT.fullmatch(line)
        require(ready and event and tuple(map(int, event.groups())) == totals,
                "unexpected native EL0 event")
        seen += 1
    require(ready == arm and seen == (openings if arm else 0), "wrong number of release events")


class Observations:
    """Include the tap and host capture overhead. Never estimate missing guest time."""
    def __init__(self, arm, totals):
        self.arm, self.totals = arm, totals
        self.samples = []

    def check(self, phone, count):
        boot(phone.log.read_text(errors="replace"), self.arm, self.totals, count)

    def observed(self, phone, start):
        self.samples.append(time.monotonic_ns() - start)
        self.check(phone, min(2, len(self.samples) - 1))

    def report(self, apk, cert, size):
        require(len(self.samples) == 4 and all(t > 0 for t in self.samples),
                "incomplete release observations")
        report = dict(architecture="aarch64" if self.arm else "x86_64",
                      file_sha256=apk[2], certificate_sha256=cert, apk_bytes=apk[1],
                      reference_bytes=size, completed_label=COMPLETE, stopped_label=STOPPED,
                      initialized_providers=4, pending_providers=0,
                      entered_label=ENTERED, application_callback=[1, 9446],
                      application_on_create_entered=True, application_on_create_returned=False,
                      application_on_create=False, activity=False,
                      host_tap_to_frame_ns=dict(install=self.samples[0], open=self.samples[1:3],
                                                unlink=self.samples[3]))
        if self.arm:
            report["el0"] = dict(zip(("code_bytes", "calls", "steps"), self.totals))
        return report
