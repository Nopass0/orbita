"""Host timings for a fixed offline typing test. Never retain key values."""
HOLD_MS = 8
GAP_MS = 12


def live(current_job, owner):
    """Do not start another burst after a window closes or changes owners."""
    if not callable(current_job):
        return False
    job = current_job()
    return (type(owner) is int and owner > 0 and type(job.get("pid")) is int
            and job["pid"] == owner and "mount_ms" in job
            and not any(k in job for k in ("exit", "failure", "window_stop")))


class Replay:
    """Measure only completed key pairs. Visual checks and receipts remain independent."""

    def __init__(self, start):
        self.start = start
        self.first = self.last = self.stopped = None
        self.sent = self.pairs = self.active = 0

    def record(self, before, after, pairs):
        if before < (self.last if self.last is not None else self.start) or after <= before or pairs not in (1, 2):
            raise ValueError("invalid typing interval")
        if self.first is None:
            self.first = before
        self.last = after
        self.sent += 1
        self.pairs += pairs
        self.active += after - before

    def summary(self, page, report):
        """A sparse checkpoint is a lower bound. Never call its unseen tail lost."""
        first = report["keyboard"]
        read = report["keyboard_first_read"]
        rows = report["keyboard_progress"]
        seen = rows[-1]["events"] if rows else int(first is not None)
        delivered = rows[-1]["delivered"] if rows else (first["delivered"] if first else 0)
        count = page["characters"]
        enter = page.get("enter_ns")
        # One shortcut, one stroke per character, then Enter. A shifted
        # character counts as one stroke and two physical key pairs.
        wanted = count + 2
        issued = int(len(page["presses"]) >= 2) + self.sent + int(enter is not None)
        confirmed = (self.stopped is None and self.sent == count and issued == wanted
                     and seen == delivered == wanted and first is not None
                     and first["delivered"] == 1 and not first["protocol"]
                     and read == dict(state="drained", focused=True)
                     and page.get("delivery_confirmed") is True and report.get("javascript_confirmed") is True)
        result = dict(confirmed=confirmed, hold_ms=HOLD_MS, gap_ms=GAP_MS,
                      characters_sent=self.sent, character_key_pairs=self.pairs,
                      expected_strokes=wanted, issued_strokes=issued,
                      last_checkpoint=seen, delivered_at_checkpoint=delivered,
                      undelivered_at_checkpoint=seen-delivered, unconfirmed_tail=max(0, issued-seen),
                      extra_at_checkpoint=max(0, seen-issued))
        if self.stopped:
            result["stopped_at"] = self.stopped
        if self.first is not None:
            result.update(first_key_ns=self.first-self.start, injection_end_ns=self.last-self.start,
                          elapsed_ns=self.last-self.first, active_ns=self.active,
                          active_characters_per_second=round(1e9*self.sent/self.active, 2))
            if enter is not None:
                if self.last-self.start > enter:
                    raise ValueError("Enter predates address input")
                result["before_enter_ns"] = enter - (self.last-self.start)
        if enter is not None and "button_confirmed_ns" in page:
            upper, second = page["page"]["upper_ns"], page["button_confirmed_ns"]
            if not enter < upper < second:
                raise ValueError("invalid post-Enter observations")
            result.update(first_page_upper_ns=upper-enter, page_confirmation_ns=second-enter)
        return result
